use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use sqlx::PgPool;
use sqlx::postgres::PgListener;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast::{self, error::RecvError};

use crate::consumer::store::TRADES_CHANNEL;
use crate::consumer::stream::{Backoff, clock_jitter};
use crate::v1::{AppState, fetch_market_by_symbol};

const PING_EVERY: Duration = Duration::from_secs(30);
const SEND_TIMEOUT: Duration = Duration::from_secs(10);
const HEARTBEAT_EVERY: Duration = Duration::from_secs(30);

#[derive(Clone, Debug)]
pub enum LiveEvent {
    Trade { market: String, json: Arc<str> },
    Resync,
}

#[derive(Clone)]
pub struct LiveTrades {
    tx: broadcast::Sender<LiveEvent>,
}

impl LiveTrades {
    /// Creates the hub. `capacity` is how many messages a client can fall behind before it is
    /// disconnected.
    pub fn new(capacity: usize) -> LiveTrades {
        LiveTrades {
            tx: broadcast::channel(capacity).0,
        }
    }

    /// Returns a new receiver for the messages the hub sends.
    pub fn subscribe(&self) -> broadcast::Receiver<LiveEvent> {
        self.tx.subscribe()
    }

    /// Sends a trade announcement to everyone listening. Returns false and sends nothing if the
    /// text is not a JSON object with a `market`.
    pub fn publish_payload(&self, payload: &str) -> bool {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(payload) else {
            return false;
        };
        let Some(market) = value.get("market").and_then(|m| m.as_str()) else {
            return false;
        };
        let _ = self.tx.send(LiveEvent::Trade {
            market: market.to_string(),
            json: Arc::from(payload),
        });
        true
    }

    /// Tells every connected client to read the recent trades again.
    pub fn publish_resync(&self) {
        let _ = self.tx.send(LiveEvent::Resync);
    }
}

/// Keeps one WebSocket open: sends it the trades of its market and every resync message, until
/// it closes. A client that falls too far behind is disconnected.
pub async fn serve_socket(socket: WebSocket, symbol: String, rx: broadcast::Receiver<LiveEvent>) {
    serve_socket_with(socket, symbol, rx, SEND_TIMEOUT).await
}

/// Same as `serve_socket`, but you choose how long one send to the client may take. A client
/// that takes longer is disconnected.
pub async fn serve_socket_with(
    mut socket: WebSocket,
    symbol: String,
    mut rx: broadcast::Receiver<LiveEvent>,
    send_timeout: Duration,
) {
    let mut ping = tokio::time::interval(PING_EVERY);
    ping.tick().await;
    loop {
        tokio::select! {
            event = rx.recv() => {
                let text = match event {
                    Ok(LiveEvent::Trade { market, json }) if market == symbol => json.to_string(),
                    Ok(LiveEvent::Trade { .. }) => continue,
                    Ok(LiveEvent::Resync) => r#"{"type":"resync"}"#.to_string(),
                    Err(RecvError::Lagged(_)) => {
                        let _ = send(&mut socket, Message::Close(None), send_timeout).await;
                        return;
                    }
                    Err(RecvError::Closed) => return,
                };
                if !send(&mut socket, Message::Text(text.into()), send_timeout).await {
                    return;
                }
            }
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return,
                Some(Ok(_)) => {}
            },
            _ = ping.tick() => {
                if !send(&mut socket, Message::Ping(Vec::new().into()), send_timeout).await {
                    return;
                }
            }
        }
    }
}

/// Sends one message to the client. Returns false if it failed or took longer than `timeout`.
async fn send(socket: &mut WebSocket, message: Message, timeout: Duration) -> bool {
    matches!(
        tokio::time::timeout(timeout, socket.send(message)).await,
        Ok(Ok(()))
    )
}

/// Listens to Postgres for new trade announcements and passes each one on, for ever. When the
/// connection breaks and comes back, it tells the clients to read the recent trades again,
/// because they may have missed some.
pub async fn run_listener(pool: PgPool, live: LiveTrades) {
    run_listener_with(pool, live, HEARTBEAT_EVERY).await
}

/// Same as `run_listener`, but you choose the heartbeat interval. Every heartbeat it sends itself
/// a message through Postgres. If nothing at all arrives for three heartbeats, the connection is
/// dropped and a new one is made.
pub async fn run_listener_with(pool: PgPool, live: LiveTrades, heartbeat: Duration) {
    tokio::select! {
        () = listen_forever(&pool, &live, heartbeat) => {}
        () = send_heartbeats(&pool, heartbeat) => {}
    }
}

/// Sends a small message through Postgres every `every`, so the listener can tell that its
/// connection still works. The message has no market, so the clients never see it.
async fn send_heartbeats(pool: &PgPool, every: Duration) {
    loop {
        tokio::time::sleep(every).await;
        let _ = tokio::time::timeout(
            every,
            sqlx::query("SELECT pg_notify($1, $2)")
                .bind(TRADES_CHANNEL)
                .bind(r#"{"type":"heartbeat"}"#)
                .execute(pool),
        )
        .await;
    }
}

/// Connects to Postgres and passes the announcements on. Reconnects when the connection fails
/// or goes quiet, and tells the clients to read the recent trades again after it does.
async fn listen_forever(pool: &PgPool, live: &LiveTrades, heartbeat: Duration) {
    let mut backoff = Backoff::new(Duration::from_millis(500), Duration::from_secs(10));
    let mut failed = false;
    loop {
        let connected = async {
            let mut listener = PgListener::connect_with(pool).await?;
            listener.listen(TRADES_CHANNEL).await?;
            Ok::<_, sqlx::Error>(listener)
        }
        .await;
        match connected {
            Ok(mut listener) => {
                backoff.reset();
                if failed {
                    live.publish_resync();
                }
                loop {
                    match tokio::time::timeout(heartbeat * 3, listener.try_recv()).await {
                        Ok(Ok(Some(note))) => {
                            live.publish_payload(note.payload());
                        }
                        Ok(Ok(None)) => live.publish_resync(),
                        Ok(Err(e)) => {
                            eprintln!("LIVE TRADES: listener failed, reconnecting: {e}");
                            failed = true;
                            break;
                        }
                        Err(_) => {
                            eprintln!("LIVE TRADES: listener went silent, reconnecting");
                            failed = true;
                            break;
                        }
                    }
                }
            }
            Err(e) => {
                eprintln!("LIVE TRADES: can't listen, trying again: {e}");
                failed = true;
            }
        }
        tokio::time::sleep(backoff.next_delay(clock_jitter())).await;
    }
}

/// Handles `GET /markets/{symbol}/ws`: opens a WebSocket that receives every new trade of that
/// market. Answers 404 if the market does not exist.
pub async fn market_ws(
    ws: WebSocketUpgrade,
    Path(symbol): Path<String>,
    State(state): State<AppState>,
) -> Result<Response, StatusCode> {
    fetch_market_by_symbol(&state.pg_connections, &symbol)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::NOT_FOUND)?;
    let rx = state.live_trades.subscribe();
    Ok(ws.on_upgrade(move |socket| serve_socket(socket, symbol, rx)))
}
