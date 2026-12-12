use prost::Message;
use proto::EngineCommand;
use redis::{Commands, Connection, RedisResult};

const PENDING_EVENTS: &str = "task:pending";
const TO_BE_CREATED_PODS: &str = "task:to_be_created";
/// `task:alive:{market}` exists while an engine serves the market. The engine renews it every
/// few seconds and it expires on its own when the engine is gone, so a killed engine can't
/// leave its market looking served (see `tradingengine/src/router_consumer.rs`).
const ALIVE_PREFIX: &str = "task:alive";

/// This service only writes to Redis; the engine pod pops and computes.
pub struct Redis {
    inner: Connection,
}

impl Redis {
    pub fn new(inner: Connection) -> Self {
        Redis { inner }
    }

    fn pending_key(market_symbol: &str) -> String {
        format!("{PENDING_EVENTS}:{market_symbol}")
    }

    fn is_active(&mut self, market_symbol: &str) -> RedisResult<bool> {
        self.inner.exists(format!("{ALIVE_PREFIX}:{market_symbol}"))
    }

    /// Ask for a pod for `market_name` (KEDA watches this list). No-op if already waiting.
    pub fn add_to_be_created_pod(&mut self, market_name: &str) -> RedisResult<()> {
        let waiting: Vec<String> = self.inner.lrange(TO_BE_CREATED_PODS, 0, -1)?;
        if !waiting.iter().any(|m| m == market_name) {
            let _: () = self.inner.rpush(TO_BE_CREATED_PODS, market_name)?;
        }
        Ok(())
    }

    /// Push a command for the engine to compute. Always queued; if the market has
    /// no pod yet, one is requested. Returns `true` if a pod was already active.
    ///
    /// The command goes in first and the engine is checked after: an engine that is giving
    /// the market back does it the other way round, so one of the two always asks for a pod.
    pub fn push_command(
        &mut self,
        market_symbol: &str,
        command: EngineCommand,
    ) -> RedisResult<bool> {
        let _: () = self
            .inner
            .rpush(Self::pending_key(market_symbol), command.encode_to_vec())?;
        let active = self.is_active(market_symbol)?;
        if !active {
            self.add_to_be_created_pod(market_symbol)?;
        }
        Ok(active)
    }

    /// Finds markets with commands waiting and no engine, and asks for an engine for each.
    /// Returns the markets it asked for.
    ///
    /// This happens when an engine stops without giving its market back (killed, crashed,
    /// or its node went away): commands that came in while its lease was still running
    /// were left for an engine that is gone.
    pub fn request_engines_for_orphans(&mut self) -> RedisResult<Vec<String>> {
        let pending: Vec<String> = self
            .inner
            .scan_match::<_, String>(format!("{PENDING_EVENTS}:*"))?
            .collect::<RedisResult<_>>()?;
        let mut asked = Vec::new();
        for key in pending {
            let Some(market) = key.strip_prefix(&format!("{PENDING_EVENTS}:")) else {
                continue;
            };
            let waiting: usize = self.inner.llen(&key)?;
            if waiting == 0 || self.is_active(market)? {
                continue;
            }
            let requested: Vec<String> = self.inner.lrange(TO_BE_CREATED_PODS, 0, -1)?;
            if requested.iter().any(|m| m == market) {
                continue;
            }
            self.add_to_be_created_pod(market)?;
            asked.push(market.to_string());
        }
        Ok(asked)
    }
}
