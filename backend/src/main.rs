use axum::{
    Router,
    routing::{delete, get, patch, post, put},
};

use axum::middleware::from_fn_with_state;
use backend::{
    auth::{
        AuthState, config::AuthConfig, extract::require_origin, session::connect_session_store,
        session::session_layer,
    },
    bootstrap, daily, leaderboard, live_trades, quests, relay,
    service::EngineClient,
    v1::{self, AppState},
};
use sqlx::postgres::PgPoolOptions;
use std::sync::Arc;
use tokio::signal::unix::{SignalKind, signal};

use cn_tigerbeetle as tb;

use std::env;

/// How the API is structured: `/api/{version: String}/*`.
#[tokio::main]
async fn main() {
    // TB_CLUSTER_ID / TB_IP_ADRESSES come from the process environment
    // (e.g. a K8s Secret via envFrom).
    let tb_client = Arc::new(
        tb::Client::new(
            env::var("TB_CLUSTER_ID")
                .expect("TB_CLUSTER_ID not set")
                .parse()
                .expect("Failed to parse TB_CLUSTER_ID"),
            env::var("TB_IP_ADRESSES")
                .expect("TB_ADRESSES not set")
                .as_str(),
        )
        .expect("Tiger Beetle client couldn't be started"),
    );
    let db_url = env::var("DATABASE_URL").expect("DATABASE_URL must be set");
    let pg_connections = PgPoolOptions::new()
        .max_connections(10)
        .connect(&db_url)
        .await
        .expect("Failed to connect to DB");

    sqlx::migrate!()
        .run(&pg_connections)
        .await
        .expect("Migration failed");

    let redis_url = env::var("REDIS_URL").expect("REDIS_URL must be set");
    // Maybe unused, as we use fred for auth?
    let redis = connect_redis(&redis_url)
        .await
        .expect("Failed to connect to Redis");

    let engine_url =
        env::var("ENGINE_URL").unwrap_or_else(|_| "http://tradingengine:50051".to_string());
    let engine_client = EngineClient::new(&engine_url).expect("Invalid ENGINE_URL");

    // Login settings come from the environment. A missing one stops startup with its name.
    let auth_config = AuthConfig::from_env().unwrap_or_else(|e| {
        eprintln!("Auth configuration error: {e}");
        std::process::exit(1);
    });
    let session_store = connect_session_store(&redis_url)
        .await
        .expect("Failed to connect session Redis");
    let auth = Arc::new(AuthState::new(auth_config));

    let state = AppState {
        pg_connections,
        tb_client,
        redis,
        engine_client,
        auth: auth.clone(),
        live_trades: live_trades::LiveTrades::new(1024),
        leaderboard: Default::default(),
    };

    bootstrap::run(&state)
        .await
        .expect("Failed to bootstrap system accounts");

    // the task loops forever, but we will need to join it on ctrl c
    tokio::task::spawn(relay::relay_loop(state.clone()));
    tokio::task::spawn(relay::order_relay_loop(state.clone()));
    tokio::task::spawn(relay::market_relay_loop(state.clone()));
    tokio::task::spawn(live_trades::run_listener(
        state.pg_connections.clone(),
        state.live_trades.clone(),
    ));

    let v1 = Router::new()
        .nest("/auth", backend::auth::handlers::router())
        .route("/users", get(v1::list_users))
        .route("/leaderboard", get(leaderboard::fetch_leaderboard))
        .route("/users/{user_id}/accounts", get(v1::list_user_accounts))
        .route("/users/{user_id}/accounts", post(v1::create_account))
        .route("/users/{user_id}", get(v1::fetch_user))
        .route("/users/{user_id}/orders", get(v1::list_user_orders))
        .route("/users/{user_id}/orders", post(v1::create_order))
        .route("/users/{user_id}/trades", get(v1::list_user_trades))
        .route(
            "/users/{user_id}/orders/{order_id}",
            delete(v1::cancel_order),
        )
        .route("/accounts/{account_id}", get(v1::fetch_account))
        .route("/accounts/{account_id}/close", post(v1::close_account))
        .route("/accounts/{account_id}/reopen", post(v1::reopen_account))
        .route("/accounts/{account_id}/deposit", post(v1::create_deposit))
        .route(
            "/accounts/{account_id}/transfers",
            get(v1::list_account_transfers),
        )
        .route(
            "/accounts/{account_id}/position",
            get(v1::fetch_account_position),
        )
        .route("/ledgers", get(v1::list_ledgers))
        .route("/ledgers", post(v1::create_ledger))
        .route("/ledgers/{symbol}", patch(v1::set_ledger_enabled))
        .route("/ledgers/{symbol}", get(v1::fetch_ledger))
        .route("/markets", get(v1::list_markets))
        .route("/markets", post(v1::create_market))
        .route("/markets/{symbol}", get(v1::fetch_market))
        .route("/markets/{symbol}", patch(v1::update_market))
        .route("/markets/{symbol}/orders", get(v1::list_market_orders))
        .route("/markets/{symbol}/trades", get(v1::list_market_trades))
        .route("/markets/{symbol}/ticker", get(v1::fetch_market_ticker))
        .route("/markets/{symbol}/book", get(v1::fetch_market_book))
        .route("/markets/{symbol}/ws", get(live_trades::market_ws))
        .route("/daily-rewards", get(daily::list_daily_rewards))
        .route("/daily-rewards/{day}", put(daily::set_daily_reward))
        .route(
            "/users/{user_id}/daily-reward",
            get(daily::fetch_daily_status),
        )
        .route(
            "/users/{user_id}/daily-reward/claim",
            post(daily::claim_daily_reward),
        )
        .route("/users/{user_id}/quests", get(quests::fetch_quests))
        .route(
            "/users/{user_id}/quests/{quest_id}/claim",
            post(quests::claim_quest),
        )
        .route("/orders/{order_id}", get(v1::fetch_order))
        .route("/orders/{order_id}/trades", get(v1::list_order_trades))
        .with_state(state);

    let router = Router::<()>::new()
        .nest("/api/v1", v1)
        .layer(from_fn_with_state(auth.clone(), require_origin))
        .layer(session_layer(&auth.config, session_store));
    let listener = tokio::net::TcpListener::bind("0.0.0.0:8000").await.unwrap();
    println!("Server running on 0.0.0.0:8000");
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .unwrap();
}

async fn connect_redis(url: &str) -> redis::RedisResult<redis::aio::ConnectionManager> {
    let client = redis::Client::open(url)?;
    let mut conn = redis::aio::ConnectionManager::new(client).await?;
    let _pong: String = redis::cmd("PING").query_async(&mut conn).await?;
    //println!("Redis connected: {pong}");
    Ok(conn)
}

async fn shutdown_signal() {
    let mut sigterm = signal(SignalKind::terminate()).expect("Failed to install SIGTERM handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = sigterm.recv() => {}
    }
}
