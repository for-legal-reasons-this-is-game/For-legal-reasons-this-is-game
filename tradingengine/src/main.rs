use std::time::Duration;

use tokio::task::JoinHandle;
use tokio::time::Instant;
use tradingengine::command_cache::DEFAULT_CACHE_CAPACITY;
use tradingengine::engine::Engine;
use tradingengine::event_sender::{EventSender, NewEvents};
use tradingengine::redis_store::RedisStore;
use tradingengine::router_consumer::{RouterConsumer, claim_instance};

const ENGINE_LIFETIME: f64 = 30.0;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (mut consumer, sender_task) = create_consumer().await?;

    spawn_health_service().await?;

    loop {
        if Instant::now() > consumer.start_time + Duration::from_secs_f64(ENGINE_LIFETIME)
            || consumer.handle_next().await?
        {
            break;
        }
    }
    consumer.stop_sending_events();
    let _ = tokio::time::timeout(Duration::from_secs(5), sender_task).await;
    consumer.disconnect().await?;
    Ok(())
}

async fn spawn_health_service() -> Result<(), Box<dyn std::error::Error>> {
    // health reporter is for setting status of server (at the moment only docker checks it, so dont change it), health server is a service for advertising
    // health so we can actually start the backend after this is ready.
    let (health_reporter, health_server) = tonic_health::server::health_reporter();
    let grpc_addr = "0.0.0.0:50051".parse()?;
    health_reporter
        .set_service_status(
            "trading.v1.TradingEngine",
            tonic_health::ServingStatus::Serving,
        )
        .await;
    tokio::spawn(
        tonic::transport::Server::builder()
            .add_service(health_server)
            .serve(grpc_addr),
    );
    Ok(())
}

async fn create_consumer() -> Result<(RouterConsumer, JoinHandle<()>), Box<dyn std::error::Error>> {
    let router_url = std::env::var("ROUTER_REDIS_URL")
        .ok()
        .filter(|router_url| !router_url.is_empty())
        .ok_or("ROUTER_REDIS_URL is not set!")?;
    // the market this engine serves: the router leaves it in redis for the engine to take
    let instance = claim_instance(&router_url)
        .await?
        .ok_or("no market is waiting for an engine in redis")?;
    println!("ENGINE: serving market {instance}");
    let store_url = std::env::var("REDIS_URL")
        .ok()
        .filter(|store_url| !store_url.is_empty())
        .ok_or("REDIS_URL is not set or empty!")?;
    let mut store = RedisStore::connect(&store_url, &instance).await?;
    // everything the engine saved before it stopped. on the first start redis has
    // nothing, and that loads as an empty engine
    let state = store.load_engine_state().await?;
    let engine = Engine::new_from_state(state, DEFAULT_CACHE_CAPACITY)?;
    let (new_events, sender_task) = spawn_event_sender(&engine)?;
    let mut consumer = RouterConsumer::new(engine, Some(store), &router_url, &instance).await?;
    consumer.send_events_to(new_events);
    Ok((consumer, sender_task))
}

/// starts the task that pushes the events to the consumer. it begins with the history
/// loaded from redis, so a restart sends the kept events again
fn spawn_event_sender(
    engine: &Engine,
) -> Result<(NewEvents, JoinHandle<()>), Box<dyn std::error::Error>> {
    let consumer_url = std::env::var("CONSUMER_URL")
        .ok()
        .filter(|consumer_url| !consumer_url.is_empty())
        .expect("CONSUMER_URL is not set or empty!");
    let (sender, new_events) =
        EventSender::new(&consumer_url, engine.event_history().iter().cloned())?;
    let sender_task = tokio::spawn(sender.run());
    Ok((new_events, sender_task))
}
