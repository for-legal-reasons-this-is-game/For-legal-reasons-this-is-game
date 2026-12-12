use proto::{trading, trading_engine_server::TradingEngineServer};
use std::env;
use std::time::Duration;
use tonic::transport::Server;

mod events_handeling;
mod redis_input;

use events_handeling::EventHandler;
use redis_input::Redis;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let redis_url = env::var("REDIS_URL").expect("REDIS_URL is not set");
    let client = redis::Client::open(redis_url)?;
    let conn = client.get_connection()?;
    let handler = EventHandler::new(Redis::new(conn));
    spawn_orphan_check(client);

    // health reporter lets the backend wait until the router is ready
    let (health_reporter, health_server) = tonic_health::server::health_reporter();
    health_reporter
        .set_serving::<TradingEngineServer<EventHandler>>()
        .await;

    // reflection, so grpcurl/grpcui can list the services
    let reflection = tonic_reflection::server::Builder::configure()
        .register_encoded_file_descriptor_set(trading::v1::FILE_DESCRIPTOR_SET)
        .register_encoded_file_descriptor_set(tonic_health::pb::FILE_DESCRIPTOR_SET)
        .build_v1()?;

    let addr = env::var("LISTEN_ADDR")
        .unwrap_or_else(|_| "0.0.0.0:50051".to_string())
        .parse()?;

    Server::builder()
        .add_service(reflection)
        .add_service(health_server)
        .add_service(TradingEngineServer::new(handler))
        .serve(addr)
        .await?;

    Ok(())
}

/// How often the router looks for commands that wait for an engine that is gone. A gone
/// engine's lease runs out after 15 s, so such commands are picked up within about 20 s.
const ORPHAN_CHECK_EVERY: Duration = Duration::from_secs(5);

/// Runs [`Redis::request_engines_for_orphans`] every [`ORPHAN_CHECK_EVERY`], on its own
/// thread and connection, so it never holds up a command.
fn spawn_orphan_check(client: redis::Client) {
    std::thread::spawn(move || {
        let mut redis: Option<Redis> = None;
        loop {
            std::thread::sleep(ORPHAN_CHECK_EVERY);
            if redis.is_none() {
                match client.get_connection() {
                    Ok(conn) => redis = Some(Redis::new(conn)),
                    Err(e) => {
                        eprintln!("ROUTER: orphan check can't connect to redis: {e}");
                        continue;
                    }
                }
            }
            let Some(r) = redis.as_mut() else { continue };
            match r.request_engines_for_orphans() {
                Ok(asked) => {
                    for market in asked {
                        println!(
                            "ROUTER: {market} had commands waiting and no engine (the last one \
                             stopped without giving it back), asked for a new one"
                        );
                    }
                }
                Err(e) => {
                    eprintln!("ROUTER: orphan check failed: {e}");
                    redis = None; // connect again next time
                }
            }
        }
    });
}
