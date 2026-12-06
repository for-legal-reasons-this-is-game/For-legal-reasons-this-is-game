use axum::Router;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::get;
use backend::live_trades::{LiveTrades, serve_socket};
use futures_util::StreamExt;
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

type Client =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn ws_handler(
    ws: WebSocketUpgrade,
    Path(symbol): Path<String>,
    State(live): State<LiveTrades>,
) -> Response {
    let rx = live.subscribe();
    ws.on_upgrade(move |socket| serve_socket(socket, symbol, rx))
}

/// Starts a test server with the route `/ws/{symbol}` and returns its port.
async fn serve(live: &LiveTrades) -> u16 {
    let app = Router::new()
        .route("/ws/{symbol}", get(ws_handler))
        .with_state(live.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    port
}

async fn connect(port: u16, symbol: &str) -> Client {
    let (client, _) =
        tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/ws/{symbol}"))
            .await
            .unwrap();
    client
}

/// Returns the next text message, or `None` if the connection ended or nothing arrived in 2
/// seconds.
async fn next_text(client: &mut Client) -> Option<String> {
    loop {
        match tokio::time::timeout(Duration::from_secs(2), client.next()).await {
            Ok(Some(Ok(Message::Text(text)))) => return Some(text.to_string()),
            Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => continue,
            _ => return None,
        }
    }
}

fn payload(market: &str, price: &str) -> String {
    format!(r#"{{"type":"trade","market":"{market}","price":"{price}"}}"#)
}

#[tokio::test]
async fn a_client_gets_only_its_markets_trades() {
    let live = LiveTrades::new(16);
    let port = serve(&live).await;
    let mut client = connect(port, "btc-usd").await;

    assert!(live.publish_payload(&payload("eth-usd", "1.00")));
    assert!(live.publish_payload(&payload("btc-usd", "2.00")));

    assert_eq!(
        next_text(&mut client).await.unwrap(),
        payload("btc-usd", "2.00")
    );
}

#[tokio::test]
async fn garbage_payloads_are_ignored() {
    let live = LiveTrades::new(16);
    let port = serve(&live).await;
    let mut client = connect(port, "btc-usd").await;

    assert!(!live.publish_payload("not json"));
    assert!(!live.publish_payload("{}"));
    assert!(!live.publish_payload(r#"{"market":5}"#));
    assert!(live.publish_payload(&payload("btc-usd", "3.00")));

    assert_eq!(
        next_text(&mut client).await.unwrap(),
        payload("btc-usd", "3.00")
    );
}

#[tokio::test]
async fn resync_reaches_every_client() {
    let live = LiveTrades::new(16);
    let port = serve(&live).await;
    let mut btc = connect(port, "btc-usd").await;
    let mut eth = connect(port, "eth-usd").await;

    live.publish_resync();

    assert_eq!(next_text(&mut btc).await.unwrap(), r#"{"type":"resync"}"#);
    assert_eq!(next_text(&mut eth).await.unwrap(), r#"{"type":"resync"}"#);
}

#[tokio::test]
async fn a_lagging_client_is_closed_and_the_hub_keeps_working() {
    let live = LiveTrades::new(2);
    let port = serve(&live).await;
    let mut slow = connect(port, "btc-usd").await;

    for i in 0..10 {
        live.publish_payload(&payload("btc-usd", &i.to_string()));
    }
    let mut closed = false;
    while let Ok(next) = tokio::time::timeout(Duration::from_secs(2), slow.next()).await {
        match next {
            Some(Ok(Message::Text(_) | Message::Ping(_) | Message::Pong(_))) => continue,
            _ => {
                closed = true;
                break;
            }
        }
    }
    assert!(closed, "the lagging client was never closed");

    let mut fresh = connect(port, "btc-usd").await;
    live.publish_payload(&payload("btc-usd", "99"));
    assert_eq!(
        next_text(&mut fresh).await.unwrap(),
        payload("btc-usd", "99")
    );
}

#[tokio::test]
async fn a_client_that_stops_reading_is_dropped_after_the_send_timeout() {
    use backend::live_trades::serve_socket_with;
    let live = LiveTrades::new(1000);
    let (done_tx, mut done_rx) = tokio::sync::mpsc::unbounded_channel::<()>();
    let app = Router::new()
        .route(
            "/ws/{symbol}",
            get(
                |ws: WebSocketUpgrade,
                 Path(symbol): Path<String>,
                 State((live, done)): State<(
                    LiveTrades,
                    tokio::sync::mpsc::UnboundedSender<()>,
                )>| async move {
                    let rx = live.subscribe();
                    ws.on_upgrade(move |socket| async move {
                        serve_socket_with(socket, symbol, rx, Duration::from_millis(300)).await;
                        let _ = done.send(());
                    })
                },
            ),
        )
        .with_state((live.clone(), done_tx));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let _stuck = connect(port, "btc-usd").await;
    let padding = "x".repeat(512 * 1024);
    for _ in 0..200 {
        live.publish_payload(&format!(
            r#"{{"type":"trade","market":"btc-usd","pad":"{padding}"}}"#
        ));
        tokio::task::yield_now().await;
    }
    tokio::time::timeout(Duration::from_secs(10), done_rx.recv())
        .await
        .expect("the socket task should end by its send timeout")
        .unwrap();
}

mod listener {
    use super::*;
    use backend::live_trades::{LiveEvent, run_listener};
    use sqlx::PgPool;
    use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
    use std::str::FromStr;
    use tokio::sync::broadcast::Receiver;

    /// Creates a pool whose connections have their own name, so a test can stop only its own.
    async fn pool(app_name: &str) -> PgPool {
        let url = std::env::var("DATABASE_URL")
            .unwrap_or_else(|_| "postgres://postgres:postgres@127.0.0.1:5433/backend".to_string());
        PgPoolOptions::new()
            .max_connections(4)
            .connect_with(
                PgConnectOptions::from_str(&url)
                    .unwrap()
                    .application_name(app_name),
            )
            .await
            .unwrap()
    }

    async fn notify(pool: &PgPool, payload: &str) {
        sqlx::query("SELECT pg_notify('trades', $1)")
            .bind(payload)
            .execute(pool)
            .await
            .unwrap();
    }

    async fn next_event(rx: &mut Receiver<LiveEvent>, secs: u64) -> Option<LiveEvent> {
        tokio::time::timeout(Duration::from_secs(secs), rx.recv())
            .await
            .ok()?
            .ok()
    }

    /// Starts the listener and waits until it is really listening.
    async fn start(app_name: &str) -> (PgPool, LiveTrades, Receiver<LiveEvent>) {
        let pool = pool(app_name).await;
        let live = LiveTrades::new(64);
        let mut rx = live.subscribe();
        tokio::spawn(run_listener(pool.clone(), live.clone()));
        let probe = payload("probe", "0");
        for _ in 0..50 {
            notify(&pool, &probe).await;
            if let Some(LiveEvent::Trade { market, .. }) = next_event(&mut rx, 1).await
                && market == "probe"
            {
                while next_event(&mut rx, 1).await.is_some() {}
                return (pool, live, rx);
            }
        }
        panic!("the listener never came up");
    }

    #[tokio::test]
    async fn listener_forwards_pg_notify_to_subscribers() {
        let (pool, _live, mut rx) = start("lt-forward").await;
        notify(&pool, &payload("m1", "5.00")).await;
        match next_event(&mut rx, 5).await {
            Some(LiveEvent::Trade { market, json }) => {
                assert_eq!(market, "m1");
                assert_eq!(&*json, payload("m1", "5.00"));
            }
            other => panic!("expected the trade, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn listener_ignores_bad_payloads() {
        let (pool, _live, mut rx) = start("lt-bad").await;
        notify(&pool, "garbage").await;
        notify(&pool, "{}").await;
        notify(&pool, &payload("m2", "6.00")).await;
        let mut got = None;
        while let Some(event) = next_event(&mut rx, 5).await {
            if let LiveEvent::Trade { market, json } = event
                && market == "m2"
            {
                got = Some(json);
                break;
            }
        }
        assert_eq!(&*got.expect("the valid trade"), payload("m2", "6.00"));
    }

    #[tokio::test]
    async fn listener_sends_resync_after_its_connection_is_lost() {
        let (pool, _live, mut rx) = start("lt-resync").await;
        sqlx::query(
            "SELECT pg_terminate_backend(pid) FROM pg_stat_activity \
             WHERE application_name = 'lt-resync' AND query ILIKE 'listen%' \
             AND pid <> pg_backend_pid()",
        )
        .execute(&pool)
        .await
        .unwrap();
        let mut saw_resync = false;
        for _ in 0..15 {
            if matches!(next_event(&mut rx, 1).await, Some(LiveEvent::Resync)) {
                saw_resync = true;
                break;
            }
        }
        assert!(
            saw_resync,
            "no resync after the listener lost its connection"
        );
    }

    struct Proxy {
        port: u16,
        generation: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    impl Proxy {
        /// Starts the proxy in front of `target`.
        async fn start(target: String) -> Proxy {
            use std::sync::atomic::{AtomicUsize, Ordering};
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let generation = std::sync::Arc::new(AtomicUsize::new(0));
            let current = generation.clone();
            tokio::spawn(async move {
                loop {
                    let (client, _) = listener.accept().await.unwrap();
                    let server = tokio::net::TcpStream::connect(&target).await.unwrap();
                    let born = current.load(Ordering::SeqCst);
                    let (mut cr, mut cw) = client.into_split();
                    let (mut sr, mut sw) = server.into_split();
                    let (c1, c2) = (current.clone(), current.clone());
                    tokio::spawn(async move {
                        let mut buf = vec![0u8; 8192];
                        while let Ok(n) = cr.read(&mut buf).await {
                            if n == 0 || c1.load(Ordering::SeqCst) != born {
                                break;
                            }
                            if sw.write_all(&buf[..n]).await.is_err() {
                                break;
                            }
                        }
                        std::future::pending::<()>().await;
                    });
                    tokio::spawn(async move {
                        let mut buf = vec![0u8; 8192];
                        while let Ok(n) = sr.read(&mut buf).await {
                            if n == 0 || c2.load(Ordering::SeqCst) != born {
                                break;
                            }
                            if cw.write_all(&buf[..n]).await.is_err() {
                                break;
                            }
                        }
                        std::future::pending::<()>().await;
                    });
                }
            });
            Proxy { port, generation }
        }

        /// Makes every connection opened so far go silent, without closing it.
        fn blackhole(&self) {
            self.generation
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn a_silent_listener_connection_is_replaced_and_clients_resync() {
        use backend::live_trades::run_listener_with;
        let url = std::env::var("DATABASE_URL")
            .unwrap_or_else(|_| "postgres://postgres:postgres@127.0.0.1:5433/backend".to_string());
        let direct = PgConnectOptions::from_str(&url).unwrap();
        let proxy = Proxy::start(format!("{}:{}", direct.get_host(), direct.get_port())).await;
        let through_proxy = direct.clone().host("127.0.0.1").port(proxy.port);
        let pool = PgPoolOptions::new()
            .max_connections(4)
            .acquire_timeout(Duration::from_secs(2))
            .connect_with(through_proxy)
            .await
            .unwrap();
        let live = LiveTrades::new(64);
        let mut rx = live.subscribe();
        tokio::spawn(run_listener_with(
            pool.clone(),
            live.clone(),
            Duration::from_millis(200),
        ));
        tokio::time::sleep(Duration::from_millis(800)).await;
        while rx.try_recv().is_ok() {}

        proxy.blackhole();

        let mut saw_resync = false;
        for _ in 0..20 {
            if matches!(next_event(&mut rx, 1).await, Some(LiveEvent::Resync)) {
                saw_resync = true;
                break;
            }
        }
        assert!(saw_resync, "the silent connection was never replaced");
    }
}
