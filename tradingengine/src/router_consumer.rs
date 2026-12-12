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

const PENDING_EVENTS: &str = "task:pending";
const TO_BE_CREATED_PODS: &str = "task:to_be_created";
/// `task:alive:{market}` holds the lease of the engine serving that market. The router reads it
/// to know whether a market has an engine (see `trading_engine_router/src/redis_input.rs`).
pub const ALIVE_PREFIX: &str = "task:alive";
/// How long a lease lasts without being renewed. The engine renews it before every wait for a
/// command (at most [`POP_TIMEOUT`] apart), so it only runs out when the engine is gone: killed,
/// crashed, or cut off. Then the router sees the market has no engine and asks for a new one.
pub const LEASE_SECONDS: u64 = 15;
/// How long [`claim_instance`] waits for a market to show up in `TO_BE_CREATED_PODS`.
const CLAIM_TIMEOUT: f64 = 10.0;

/// Renews the lease only if this engine still holds it.
const RENEW_SCRIPT: &str = r"
if redis.call('GET', KEYS[1]) == ARGV[1] then
  return redis.call('EXPIRE', KEYS[1], ARGV[2])
end
return 0";
/// Gives the lease back only if this engine still holds it, so a late engine can't free a
/// market that another engine took over.
const RELEASE_SCRIPT: &str = r"
if redis.call('GET', KEYS[1]) == ARGV[1] then
  return redis.call('DEL', KEYS[1])
end
return 0";

pub fn alive_key(market: &str) -> String {
    format!("{ALIVE_PREFIX}:{market}")
}

/// A market this engine holds the lease of. Only the holder takes commands from the market's
/// list, so two engines never run the same market, even if the market was asked for twice.
#[derive(Debug)]
pub struct Claim {
    pub market: String,
    token: String,
}

impl Claim {
    /// Takes the lease of `market` if nobody holds it. Returns `None` if another engine does.
    pub async fn take(
        connection: &mut ConnectionManager,
        market: &str,
    ) -> redis::RedisResult<Option<Claim>> {
        let token = uuid::Uuid::now_v7().to_string();
        let taken: Option<String> = redis::cmd("SET")
            .arg(alive_key(market))
            .arg(&token)
            .arg("NX")
            .arg("EX")
            .arg(LEASE_SECONDS)
            .query_async(connection)
            .await?;
        Ok(taken.map(|_| Claim {
            market: market.to_string(),
            token,
        }))
    }
}

/// Takes the market this engine will serve from the router's `TO_BE_CREATED_PODS` list, where
/// the router puts a market that has no engine (and KEDA starts a pod for it), and takes its
/// lease right away, before anything is loaded. A market whose lease another engine holds is
/// already served, so it is dropped and the wait goes on.
///
/// Waits up to `CLAIM_TIMEOUT` seconds. Returns `None` if no market showed up, for example when
/// another engine took it first.
pub async fn claim_instance(router_url: &str) -> redis::RedisResult<Option<Claim>> {
    let client = redis::Client::open(router_url)?;
    let config = ConnectionManagerConfig::new()
        .set_response_timeout(Some(Duration::from_secs_f64(CLAIM_TIMEOUT + 2.5)));
    let mut connection = ConnectionManager::new_with_config(client, config).await?;
    let deadline = Instant::now() + Duration::from_secs_f64(CLAIM_TIMEOUT);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(None);
        }
        // BLPOP's timeout is in seconds; 0 would mean "forever"
        let wait = left.as_secs_f64().max(0.1);
        let popped: Option<(String, String)> = connection.blpop(TO_BE_CREATED_PODS, wait).await?;
        let Some((_, market)) = popped else {
            return Ok(None);
        };
        match Claim::take(&mut connection, &market).await? {
            Some(claim) => return Ok(Some(claim)),
            None => println!("ENGINE: {market} already has an engine, not taking it"),
        }
    }
}

pub struct RouterConsumer {
    connection: ConnectionManager,
    commands_key: String,
    state: State,
    /// where the events of each command go after the state is saved. `None` drops them
    new_events: Option<NewEvents>,
    pub start_time: time::Instant,
    claim: Claim,
}

impl RouterConsumer {
    /// Connects to `Redis` at `url`.
    /// Returns (`ConnectionManager`, `commands_key` made from `instance`).
    async fn connect(url: &str) -> redis::RedisResult<ConnectionManager> {
        let client = redis::Client::open(url)?;
        let config = ConnectionManagerConfig::new()
            .set_response_timeout(Some(Duration::from_secs_f64(POP_TIMEOUT + 2.5)));
        let mut connection = ConnectionManager::new_with_config(client, config).await?;
        let _: String = redis::cmd("PING").query_async(&mut connection).await?;
        Ok(connection)
    }

    /// Renews the lease. Returns `false` if this engine doesn't hold it anymore: it ran out
    /// (the engine was stuck for longer than [`LEASE_SECONDS`]) and another engine may have
    /// the market now.
    async fn renew(&mut self) -> redis::RedisResult<bool> {
        let renewed: i64 = redis::Script::new(RENEW_SCRIPT)
            .key(alive_key(&self.claim.market))
            .arg(&self.claim.token)
            .arg(LEASE_SECONDS)
            .invoke_async(&mut self.connection)
            .await?;
        Ok(renewed == 1)
    }

    pub fn stop_sending_events(&mut self) {
        self.new_events = None;
    }

    /// Gives the market back: releases the lease, and if commands are still waiting, asks for
    /// an engine for them.
    ///
    /// The lease goes first and the list is read after it. The router adds a command first
    /// and reads the lease after it. So for a command that comes in meanwhile, either this
    /// sees it, or the router sees no lease: one of the two always asks for an engine.
    pub async fn disconnect(&mut self) -> redis::RedisResult<()> {
        let _: i64 = redis::Script::new(RELEASE_SCRIPT)
            .key(alive_key(&self.claim.market))
            .arg(&self.claim.token)
            .invoke_async(&mut self.connection)
            .await?;
        let commands_left: usize = self.connection.llen(&self.commands_key).await?;
        if commands_left > 0 {
            let to_be_created: Vec<String> =
                self.connection.lrange(TO_BE_CREATED_PODS, 0, -1).await?;
            if !to_be_created.contains(&self.claim.market) {
                let _: () = self
                    .connection
                    .rpush(TO_BE_CREATED_PODS, &self.claim.market)
                    .await?;
            }
        }
        Ok(())
    }

    /// The engine for a market it has the [`Claim`] of.
    pub async fn new(
        engine: Engine,
        store: Option<RedisStore>,
        router_url: &str,
        claim: Claim,
    ) -> redis::RedisResult<Self> {
        let mut connection = RouterConsumer::connect(router_url).await?;
        // the market was asked for twice, and the other request is still in the list
        let _: () = connection
            .lrem(TO_BE_CREATED_PODS, 0, &claim.market)
            .await?;
        Ok(RouterConsumer {
            connection,
            commands_key: format!("{PENDING_EVENTS}:{}", claim.market),
            state: State { engine, store },
            new_events: None,
            start_time: Instant::now(),
            claim,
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

    /// Renews the lease, then waits for the next command and runs it.
    ///
    /// Returns `true` when the engine should stop serving this market: nothing came within
    /// `POP_TIMEOUT` (5.0 secs), or the lease was lost.
    pub async fn handle_next(&mut self) -> redis::RedisResult<bool> {
        if !self.renew().await? {
            eprintln!(
                "ENGINE: lost the lease of {}, another engine may serve it now; stopping",
                self.claim.market
            );
            return Ok(true);
        }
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
