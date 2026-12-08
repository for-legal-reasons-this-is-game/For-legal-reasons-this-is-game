//! The real Postgres, TigerBeetle and Redis the integration tests run against, and the helpers to
//! reach them. See `order_test.rs` for how to start them.

// not every test file that includes `common` uses all of this
#![allow(dead_code)]

use backend::service::EngineClient;
use backend::v1::AppState;
use cn_tigerbeetle as tb;
use sqlx::PgPool;
use std::sync::Arc;
use tokio::sync::OnceCell;
use uuid::Uuid;

static MIGRATED: OnceCell<()> = OnceCell::const_new();

pub fn database_url() -> String {
    std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://postgres:postgres@127.0.0.1:5433/backend".to_string())
}

pub async fn pool() -> PgPool {
    let pool = PgPool::connect(&database_url())
        .await
        .expect("connect to postgres");
    MIGRATED
        .get_or_init(|| async {
            sqlx::migrate!("./migrations")
                .run(&pool)
                .await
                .expect("migrations");
        })
        .await;
    pool
}

pub fn tb_client() -> Arc<tb::Client> {
    let cluster = std::env::var("TB_CLUSTER_ID")
        .map(|v| v.parse().unwrap())
        .unwrap_or(0);
    let addresses =
        std::env::var("TB_IP_ADRESSES").unwrap_or_else(|_| "127.0.0.1:3000".to_string());
    Arc::new(tb::Client::new(cluster, &addresses).expect("tigerbeetle client"))
}

pub async fn redis() -> redis::aio::ConnectionManager {
    let url = std::env::var("REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1:6380".to_string());
    redis::aio::ConnectionManager::new(redis::Client::open(url).expect("redis url"))
        .await
        .expect("connect to redis")
}

pub fn unique_symbol(prefix: &str) -> String {
    format!("{prefix}{}", &Uuid::new_v4().simple().to_string()[..10]).to_uppercase()
}

pub async fn tb_create(c: &tb::Client, account: tb::Account) {
    let r = c.create_accounts(&[account]).await.expect("create account");
    assert!(
        r.is_empty(),
        "account rejected: {:?}",
        r.first().map(|x| &x.result)
    );
}

pub async fn tb_move(c: &tb::Client, debit: u128, credit: u128, amount: u128, ledger: u32) {
    let r = c
        .create_transfers(&[tb::Transfer {
            id: tb::id(),
            debit_account_id: debit,
            credit_account_id: credit,
            amount,
            ledger,
            code: 3,
            ..Default::default()
        }])
        .await
        .expect("create transfer");
    assert!(
        r.is_empty(),
        "transfer rejected: {:?}",
        r.first().map(|x| &x.result)
    );
}

/// The backend's state over these, with `engine` in place of the router.
pub async fn app(pool: &PgPool, c: &Arc<tb::Client>, engine: EngineClient) -> AppState {
    AppState {
        pg_connections: pool.clone(),
        tb_client: c.clone(),
        redis: redis().await,
        engine_client: engine,
        auth: Arc::new(backend::auth::AuthState::new(
            backend::auth::config::AuthConfig {
                issuer_url: "http://127.0.0.1:9/realms/none".into(),
                client_id: "test".into(),
                client_secret: "test".into(),
                redirect_url: "http://localhost:3000/api/v1/auth/callback".into(),
                frontend_url: "http://localhost:3000/".into(),
                allowed_origin: "http://localhost:3000".into(),
                cookie_secure: false,
                session_idle: std::time::Duration::from_secs(1800),
                session_max: std::time::Duration::from_secs(8 * 3600),
                ca_file: None,
            },
        )),
        live_trades: backend::live_trades::LiveTrades::new(16),
        leaderboard: Default::default(),
    }
}
