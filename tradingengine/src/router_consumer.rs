use std::time::Duration;

use prost::Message;
use proto::{EngineCommand, EventItem, engine_command::Body};
use redis::{
    AsyncCommands,
    aio::{ConnectionManager, ConnectionManagerConfig},
};
use tokio::time::{self, Instant};

use crate::{engine::Engine, engine::State, event_sender::NewEvents, redis_store::RedisStore};

/// How much time the instance waits for a command from router before exiting
const POP_TIMEOUT: f64 = 5.0;
/// This time-to-live is how long an answer (that reached redis, but
/// the router hasn't read yet) stays in redis before it gets deleted,
/// and in that case it's a timeout in backend so it retries. the
/// router will need to have a timeout that is smaller than this (will
/// likely be 5-10 secs), because if it didn't, the answer could be
/// deleted before the router reads it.
const ANSWER_TTL_SECONDS: i64 = 60;

const ACTIVE_PODS: &str = "task:active";
const PENDING_EVENTS: &str = "task:pending";
const TO_BE_CREATED_PODS: &str = "task:to_be_created";
/// How long [`claim_instance`] waits for a market to show up in `TO_BE_CREATED_PODS`.
const CLAIM_TIMEOUT: f64 = 10.0;

/// Takes the market this engine will serve from the router's `TO_BE_CREATED_PODS` list, where
/// the router puts a market that has no engine (and KEDA starts a pod for it). The pop is
/// atomic, so two engines starting together never get the same market.
///
/// Waits up to `CLAIM_TIMEOUT` seconds. Returns `None` if no market showed up, for example when
/// another engine took it first.
pub async fn claim_instance(router_url: &str) -> redis::RedisResult<Option<String>> {
    let client = redis::Client::open(router_url)?;
    let config = ConnectionManagerConfig::new()
        .set_response_timeout(Some(Duration::from_secs_f64(CLAIM_TIMEOUT + 2.5)));
    let mut connection = ConnectionManager::new_with_config(client, config).await?;
    let claimed: Option<(String, String)> =
        connection.blpop(TO_BE_CREATED_PODS, CLAIM_TIMEOUT).await?;
    Ok(claimed.map(|(_, market)| market))
}

pub struct RouterConsumer {
    connection: ConnectionManager,
    commands_key: String,
    state: State,
    /// where the events of each command go after the state is saved. `None` drops them
    new_events: Option<NewEvents>,
    pub start_time: time::Instant,
    instance: String,
}

impl RouterConsumer {
    /// Connects to `Redis` at `url`.
    /// Returns (`ConnectionManager`, `commands_key` made from `instance`).
    async fn connect(url: &str, instance: &str) -> redis::RedisResult<(ConnectionManager, String)> {
        let client = redis::Client::open(url)?;
        let config = ConnectionManagerConfig::new()
            .set_response_timeout(Some(Duration::from_secs_f64(POP_TIMEOUT + 2.5)));
        let mut connection = ConnectionManager::new_with_config(client, config).await?;

        let _: String = redis::cmd("PING").query_async(&mut connection).await?;
        let _: () = redis::pipe()
            .atomic()
            .sadd(ACTIVE_PODS, instance)
            .ignore()
            .lrem(TO_BE_CREATED_PODS, 0, instance)
            .ignore()
            .query_async(&mut connection)
            .await?;
        Ok((connection, format!("{PENDING_EVENTS}:{instance}")))
    }

    pub fn stop_sending_events(&mut self) {
        self.new_events = None;
    }

    /// Removes the `Engine` instance from redis' `ACTIVE_PODS` and adds it to
    ///   `TO_BE_CREATED_PODS` if there was any commands left in queue.
    pub async fn disconnect(&mut self) -> redis::RedisResult<()> {
        let _: () = self.connection.srem(ACTIVE_PODS, &self.instance).await?;
        let commands_left: usize = self.connection.llen(&self.commands_key).await?;
        if commands_left > 0 {
            let to_be_created: Vec<String> =
                self.connection.lrange(TO_BE_CREATED_PODS, 0, -1).await?;
            if !to_be_created.contains(&self.instance) {
                let _: () = self
                    .connection
                    .rpush(TO_BE_CREATED_PODS, &self.instance)
                    .await?;
            }
        }
        Ok(())
    }

    pub async fn new(
        engine: Engine,
        store: Option<RedisStore>,
        router_url: &str,
        instance: &str,
    ) -> redis::RedisResult<Self> {
        let (connection, commands_key) = RouterConsumer::connect(router_url, instance).await?;
        Ok(RouterConsumer {
            connection,
            commands_key,
            state: State { engine, store },
            new_events: None,
            start_time: Instant::now(),
            instance: instance.to_string(),
        })
    }

    /// sends the events of every command to `new_events`, see
    /// [`EventSender`](crate::event_sender::EventSender)
    pub fn send_events_to(&mut self, new_events: NewEvents) {
        self.new_events = Some(new_events);
    }

    /// Pops next encoded [`EngineCommand`] from `redis`.
    async fn pop(&mut self) -> redis::RedisResult<Option<Vec<u8>>> {
        let popped: Option<(String, Vec<u8>)> = self
            .connection
            .blpop(&self.commands_key, POP_TIMEOUT)
            .await?;
        Ok(popped.map(|(_, bytes)| bytes))
    }

    /// Decodes command's bytes.
    /// Returns decoded [`EngineCommand`] object.
    fn decode(bytes: Vec<u8>) -> Option<EngineCommand> {
        match EngineCommand::decode(bytes.as_slice()) {
            Ok(command) => Some(command),
            Err(error) => {
                eprintln!(
                    "couldn't decode `EngineCommand`'s bytes from the router, skipping it. error: {error}"
                );
                None
            }
        }
    }

    /// Runs the command.
    /// Returns the encoded answer and the events the command made
    fn run(&mut self, body: Option<Body>) -> Option<(Vec<u8>, Vec<EventItem>)> {
        let Some(body) = body else {
            eprintln!("error in router consumer: empty body, continuing...");
            return None;
        };
        let engine = &mut self.state.engine;
        let answer = match body {
            Body::SetMarket(request) => (engine.set_market(request).encode_to_vec(), Vec::new()),
            Body::PlaceOrder(request) => {
                let (response, events) = engine.place_order_with_events(request);
                (response.encode_to_vec(), events)
            }
            Body::CancelOrder(request) => {
                let (response, events) = engine.cancel_order_with_events(request);
                (response.encode_to_vec(), events)
            }
        };
        Some(answer)
    }

    /// Pushes response (`answer`) back to `redis` with a `ANSWER_TTL_SECONDS` timeout
    async fn answer(&mut self, reply_to: String, answer: Vec<u8>) -> redis::RedisResult<()> {
        redis::pipe()
            .atomic()
            .rpush(&reply_to, answer)
            .ignore()
            .expire(reply_to, ANSWER_TTL_SECONDS)
            .ignore()
            .query_async(&mut self.connection)
            .await
    }

    /// Returns true if `POP_TIMEOUT` (5.0 secs) got exceeded in a [`RouterConsumer::pop`] operation
    pub async fn handle_next(&mut self) -> redis::RedisResult<bool> {
        let Some(bytes) = self.pop().await? else {
            return Ok(true);
        };
        let Some(EngineCommand { body, reply_to }) = RouterConsumer::decode(bytes) else {
            return Ok(false);
        };
        let Some((answer, events)) = self.run(body) else {
            return Ok(false);
        };
        // saved first so an event that went out is never lost in a restart
        self.state.save_engine_changes().await;
        if let Some(new_events) = &self.new_events
            && !events.is_empty()
        {
            // only fails when the sender is gone. the events are in the saved
            // history, so they go out after a restart
            let _ = new_events.send(events);
        }
        self.answer(reply_to, answer).await?;
        Ok(false)
    }
}
