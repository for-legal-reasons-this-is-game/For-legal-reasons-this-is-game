use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::signal::unix::{SignalKind, signal};
use tokio::task::JoinHandle;
use tonic_health::ServingStatus;
use tonic_health::server::HealthReporter;
use tradingengine::command_cache::DEFAULT_CACHE_CAPACITY;
use tradingengine::engine::Engine;
use tradingengine::event_sender::{EventSender, NewEvents};
use tradingengine::redis_store::RedisStore;
use tradingengine::router_consumer::{Claim, RouterConsumer, claim_instance};

/// How long the engine serves one market before it gives it back and takes whichever market
/// waits next. A market with commands left is asked for again, so it is served again soon.
const ENGINE_LIFETIME: Duration = Duration::from_secs(30);
const HEALTH_SERVICE: &str = "trading.v1.TradingEngine";

type Error = Box<dyn std::error::Error>;

struct Settings {
    router_url: String,
    store_url: String,
    consumer_url: String,
}

/// The engine runs until Kubernetes (or compose, or Ctrl-C) asks it to stop. In the meantime it
/// serves one market at a time: it takes a waiting market, serves it until it is idle or has had
/// it for [`ENGINE_LIFETIME`], gives it back, and waits for the next.
///
/// It doesn't exit between markets: an exit would be counted as a crash, and every restart
/// would be held back longer than the one before (up to 5 minutes in Kubernetes).
#[tokio::main]
async fn main() -> Result<(), Error> {
    let settings = Settings {
        router_url: env("ROUTER_REDIS_URL")?,
        store_url: env("REDIS_URL")?,
        consumer_url: env("CONSUMER_URL")?,
    };
    let stop = stop_requested();
    let health = spawn_health_service().await?;

    while !stop.load(Ordering::SeqCst) {
        let Some(claim) = claim_instance(&settings.router_url).await? else {
            continue; // nothing is waiting
        };
        health
            .set_service_status(HEALTH_SERVICE, ServingStatus::Serving)
            .await;
        let served = serve(&settings, claim, &stop).await;
        health
            .set_service_status(HEALTH_SERVICE, ServingStatus::NotServing)
            .await;
        // a Redis error ends the process (and Kubernetes restarts it), but only after the
        // market was given back
        served?;
    }
    println!("ENGINE: stopped");
    Ok(())
}

/// Serves the claimed market until it is idle, its time is up, or a stop is asked for. Gives
/// the market back in every case where the process is still running, errors included.
async fn serve(settings: &Settings, claim: Claim, stop: &AtomicBool) -> Result<(), Error> {
    let market = claim.market.clone();
    println!("ENGINE: serving market {market}");
    let (mut consumer, sender_task) = create_consumer(settings, claim).await?;

    let served = loop {
        if stop.load(Ordering::SeqCst) || consumer.start_time.elapsed() > ENGINE_LIFETIME {
            break Ok(());
        }
        match consumer.handle_next().await {
            Ok(false) => {}
            Ok(true) => break Ok(()),
            Err(error) => break Err(error),
        }
    };

    consumer.stop_sending_events();
    let _ = tokio::time::timeout(Duration::from_secs(5), sender_task).await;
    let given_back = consumer.disconnect().await;
    match &given_back {
        Ok(()) => println!("ENGINE: gave market {market} back"),
        Err(error) => eprintln!("ENGINE: couldn't give market {market} back: {error}"),
    }
    served?;
    given_back?;
    Ok(())
}

/// Set when SIGTERM (Kubernetes stopping the pod) or Ctrl-C comes. The engine finishes the
/// command it is running and gives its market back, instead of dying in the middle.
fn stop_requested() -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    tokio::spawn(async move {
        let mut sigterm = signal(SignalKind::terminate()).expect("a SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = sigterm.recv() => {}
        }
        println!("ENGINE: asked to stop, finishing the current command");
        flag.store(true, Ordering::SeqCst);
    });
    stop
}

fn env(name: &str) -> Result<String, Error> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("{name} is not set or empty!").into())
}

/// The health service reports SERVING only while the engine holds a market.
async fn spawn_health_service() -> Result<HealthReporter, Error> {
    // health reporter is for setting status of server (at the moment only docker checks it, so dont change it), health server is a service for advertising
    // health so we can actually start the backend after this is ready.
    let (health_reporter, health_server) = tonic_health::server::health_reporter();
    let grpc_addr = "0.0.0.0:50051".parse()?;
    health_reporter
        .set_service_status(HEALTH_SERVICE, ServingStatus::NotServing)
        .await;
    tokio::spawn(
        tonic::transport::Server::builder()
            .add_service(health_server)
            .serve(grpc_addr),
    );
    Ok(health_reporter)
}

async fn create_consumer(
    settings: &Settings,
    claim: Claim,
) -> Result<(RouterConsumer, JoinHandle<()>), Error> {
    let mut store = RedisStore::connect(&settings.store_url, &claim.market).await?;
    // everything the engine saved before it stopped. on the first start redis has
    // nothing, and that loads as an empty engine
    let state = store.load_engine_state().await?;
    let engine = Engine::new_from_state(state, DEFAULT_CACHE_CAPACITY)?;
    let (new_events, sender_task) = spawn_event_sender(&settings.consumer_url, &engine)?;
    let mut consumer =
        RouterConsumer::new(engine, Some(store), &settings.router_url, claim).await?;
    consumer.send_events_to(new_events);
    Ok((consumer, sender_task))
}

/// starts the task that pushes the events to the consumer. it begins with the history
/// loaded from redis, so a restart sends the kept events again
fn spawn_event_sender(
    consumer_url: &str,
    engine: &Engine,
) -> Result<(NewEvents, JoinHandle<()>), Error> {
    let (sender, new_events) =
        EventSender::new(consumer_url, engine.event_history().iter().cloned())?;
    let sender_task = tokio::spawn(sender.run());
    Ok((new_events, sender_task))
}
