//! Integration tests for placing orders (`advance_order`, the `create_order` endpoint and the order
//! relay), against a real Postgres and TigerBeetle with a fake engine in place of the router.
//! Run them against a throwaway stack like the consumer tests (see consumer/GROUND_TRUTH.md section
//! 13), plus a redis for `AppState` (REDIS_URL, default port 6380 like scripts/integration-test.sh).
//! Every test seeds its own ledgers, users and orders with fresh ids.

mod common;

use axum::Router;
use axum::middleware::from_fn_with_state;
use axum::routing::{delete, get, patch, post};
use backend::auth::extract::require_origin;
use backend::auth::policy::Role;
use backend::auth::session::session_layer;
use backend::domain::Submission;
use backend::service::EngineClient;
use backend::v1::{self, AppState, advance_order};
use cn_tigerbeetle as tb;
use common::auth::mint_session_in;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::OnceCell;
use tonic::codegen::tokio_stream::wrappers::TcpListenerStream;
use tonic::{Request, Response, Status};
use tower_sessions::MemoryStore;
use uuid::Uuid;

// --- helpers ----------------------------------------------------------------

static MIGRATED: OnceCell<()> = OnceCell::const_new();

fn database_url() -> String {
    std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://postgres:postgres@127.0.0.1:5433/backend".to_string())
}

async fn pool() -> PgPool {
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

fn tb_client() -> Arc<tb::Client> {
    let cluster = std::env::var("TB_CLUSTER_ID")
        .map(|v| v.parse().unwrap())
        .unwrap_or(0);
    let addresses =
        std::env::var("TB_IP_ADRESSES").unwrap_or_else(|_| "127.0.0.1:3000".to_string());
    Arc::new(tb::Client::new(cluster, &addresses).expect("tigerbeetle client"))
}

async fn redis() -> redis::aio::ConnectionManager {
    let url = std::env::var("REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1:6380".to_string());
    redis::aio::ConnectionManager::new(redis::Client::open(url).expect("redis url"))
        .await
        .expect("connect to redis")
}

fn unique_symbol(prefix: &str) -> String {
    format!("{prefix}{}", &Uuid::new_v4().simple().to_string()[..10]).to_uppercase()
}

const MUST_NOT_OVERDRAW: tb::AccountFlags = tb::AccountFlags::DebitsMustNotExceedCredits;

async fn balance(c: &tb::Client, id: u128) -> (u128, u128) {
    let a = c.lookup_accounts(&[id]).await.expect("lookup").remove(0);
    (a.debits_posted, a.credits_posted)
}

async fn tb_create(c: &tb::Client, account: tb::Account) {
    let r = c.create_accounts(&[account]).await.expect("create account");
    assert!(
        r.is_empty(),
        "account rejected: {:?}",
        r.first().map(|x| &x.result)
    );
}

async fn tb_move(c: &tb::Client, debit: u128, credit: u128, amount: u128, ledger: u32) {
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

struct World {
    market_id: i32,
    symbol: String,
    base_ledger: i32,
    quote_ledger: i32,
    // tigerbeetle accounts that fund the users of each ledger
    base_source: u128,
    quote_source: u128,
}

/// Two ledgers (their `ledger_id` is also the TigerBeetle ledger) with the given decimals, and
/// the fee account of the quote one.
///
/// Returns `(base ledger, quote ledger, fee account)`.
async fn ledgers_with_fee(
    pool: &PgPool,
    base_decimals: i16,
    quote_decimals: i16,
) -> (i32, i32, Uuid) {
    let ledger = |tag: &'static str, decimals: i16| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, i32>(
                "INSERT INTO ledgers (symbol, name, decimals) VALUES ($1, $1, $2) RETURNING ledger_id",
            )
            .bind(unique_symbol(tag))
            .bind(decimals)
            .fetch_one(&pool)
            .await
            .expect("insert ledger")
        }
    };
    let base_ledger = ledger("B", base_decimals).await;
    let quote_ledger = ledger("Q", quote_decimals).await;

    let system_user = Uuid::new_v4();
    sqlx::query("INSERT INTO users (user_id, user_name) VALUES ($1, 'fees')")
        .bind(system_user)
        .execute(pool)
        .await
        .expect("insert fee user");
    let fee_account = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO accounts (account_id, account_name, account_ledger_id, account_code_type, account_user_id, account_status) \
         VALUES ($1, 'fee', $2, 2, $3, 'active')",
    )
    .bind(fee_account)
    .bind(quote_ledger)
    .bind(system_user)
    .execute(pool)
    .await
    .expect("insert fee account");
    (base_ledger, quote_ledger, fee_account)
}

/// Two ledgers, a fee account and a trading market.
async fn world(pool: &PgPool, c: &tb::Client) -> World {
    let (base_ledger, quote_ledger, fee_account) = ledgers_with_fee(pool, 2, 2).await;

    let symbol = unique_symbol("M");
    let market_id = sqlx::query_scalar::<_, i32>(
        "INSERT INTO markets (symbol, base_ledger_id, quote_ledger_id, price_decimals, fee_account_id, \
         status, min_base_quantity, min_quote_quantity, maker_fee_bps, taker_fee_bps) \
         VALUES ($1, $2, $3, 2, $4, 'trading', 1, 1, 10, 30) RETURNING market_id",
    )
    .bind(&symbol)
    .bind(base_ledger)
    .bind(quote_ledger)
    .bind(fee_account)
    .fetch_one(pool)
    .await
    .expect("insert market");

    let (base_source, quote_source) = (tb::id(), tb::id());
    for (id, l) in [(base_source, base_ledger), (quote_source, quote_ledger)] {
        tb_create(
            c,
            tb::Account {
                id,
                ledger: l as u32,
                code: 3,
                ..Default::default()
            },
        )
        .await;
    }
    World {
        market_id,
        symbol,
        base_ledger,
        quote_ledger,
        base_source,
        quote_source,
    }
}

struct Party {
    user: Uuid,
    base: Uuid,
    quote: Uuid,
}

const FUNDS: u128 = 1_000_000;

/// A user with an active account on each ledger, in Postgres and in TigerBeetle, with [`FUNDS`]
/// in each.
async fn party(pool: &PgPool, c: &tb::Client, w: &World) -> Party {
    let user = Uuid::new_v4();
    sqlx::query("INSERT INTO users (user_id, user_name) VALUES ($1, $2)")
        .bind(user)
        .bind(format!("user-{user}"))
        .execute(pool)
        .await
        .expect("insert user");
    let mut accounts = [Uuid::new_v4(), Uuid::new_v4()];
    let sources = [w.base_source, w.quote_source];
    for ((account, ledger), source) in accounts
        .iter_mut()
        .zip([w.base_ledger, w.quote_ledger])
        .zip(sources)
    {
        sqlx::query(
            "INSERT INTO accounts (account_id, account_name, account_ledger_id, account_code_type, account_user_id, account_status) \
             VALUES ($1, 'user', $2, 1, $3, 'active')",
        )
        .bind(*account)
        .bind(ledger)
        .bind(user)
        .execute(pool)
        .await
        .expect("insert account");
        tb_create(
            c,
            tb::Account {
                id: account.as_u128(),
                ledger: ledger as u32,
                code: 1,
                user_data_128: user.as_u128(),
                flags: MUST_NOT_OVERDRAW,
                ..Default::default()
            },
        )
        .await;
        tb_move(c, source, account.as_u128(), FUNDS, ledger as u32).await;
    }
    Party {
        user,
        base: accounts[0],
        quote: accounts[1],
    }
}

/// A limit order for 1000 base at 1000, in the state the handler leaves it in after its first
/// transaction: `reserving`, with its outbox row.
///
/// `reserved` is what it has to reserve.
async fn insert_order(pool: &PgPool, w: &World, p: &Party, buyer: bool, reserved: u128) -> Uuid {
    let order_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO orders (order_id, idempotency_key, command_id, user_id, market_id, base_account_id, \
         quote_account_id, side, order_type, time_in_force, base_quantity, limit_price, maker_fee_bps, \
         taker_fee_bps, reserved_amount) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 1, 1, 1000, 1000, 10, 30, $9::numeric)",
    )
    .bind(order_id)
    .bind(Uuid::new_v4())
    .bind(Uuid::new_v4())
    .bind(p.user)
    .bind(w.market_id)
    .bind(p.base)
    .bind(p.quote)
    .bind(if buyer { 1i16 } else { 2i16 })
    .bind(reserved.to_string())
    .execute(pool)
    .await
    .expect("insert order");
    sqlx::query("INSERT INTO order_outbox (order_id) VALUES ($1)")
        .bind(order_id)
        .execute(pool)
        .await
        .expect("insert outbox row");
    order_id
}

/// Returns `(submission, reject_reason, reject_detail, status)`.
async fn order_state(
    pool: &PgPool,
    id: Uuid,
) -> (String, Option<i16>, Option<String>, Option<i16>) {
    sqlx::query_as(
        "SELECT submission::text, reject_reason, reject_detail, status FROM orders WHERE order_id = $1",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .expect("read order")
}

async fn command_id_of(pool: &PgPool, id: Uuid) -> Uuid {
    sqlx::query_scalar("SELECT command_id FROM orders WHERE order_id = $1")
        .bind(id)
        .fetch_one(pool)
        .await
        .expect("read command id")
}

// --- a fake engine ---------------------------------------------------------------

use proto::trading_engine_server::{TradingEngine, TradingEngineServer};

/// What the fake engine does with the next [`PlaceOrder`](EngineClient::place_order) it gets.
enum Script {
    Reply(proto::PlaceOrderResponse),
    Fail(Status),
    Slow(Duration), // answers accepted, after a while
    Hang,           // never answers, the caller's timeout has to give up
}

type Calls = Arc<Mutex<Vec<proto::PlaceOrderRequest>>>;

/// What the fake engine does with the next [`SetMarket`](EngineClient::set_market) it gets. With
/// nothing scripted, it's accepted.
enum MarketScript {
    Reply(i32), // the reject_reason to answer with
    Fail(Status),
    Hang,
}

type MarketCalls = Arc<Mutex<Vec<proto::SetMarketRequest>>>;

/// What the fake engine does with the next [`CancelOrder`](EngineClient::cancel_order) it gets.
/// With nothing scripted, it's accepted.
enum CancelScript {
    Reply(i32), // the reject_reason to answer with
    Fail(Status),
    Hang,
}

type CancelCalls = Arc<Mutex<Vec<proto::CancelOrderRequest>>>;

#[derive(Default)]
struct FakeEngine {
    scripts: Mutex<VecDeque<Script>>,
    calls: Calls,
    market_scripts: Mutex<VecDeque<MarketScript>>,
    market_calls: MarketCalls,
    cancel_scripts: Mutex<VecDeque<CancelScript>>,
    cancel_calls: CancelCalls,
}

#[tonic::async_trait]
impl TradingEngine for FakeEngine {
    async fn set_market(
        &self,
        request: Request<proto::SetMarketRequest>,
    ) -> Result<Response<proto::SetMarketResponse>, Status> {
        self.market_calls.lock().unwrap().push(request.into_inner());
        let script = self.market_scripts.lock().unwrap().pop_front();
        match script {
            None => Ok(Response::new(proto::SetMarketResponse::default())),
            Some(MarketScript::Reply(reject_reason)) => {
                Ok(Response::new(proto::SetMarketResponse {
                    reject_reason,
                    ..Default::default()
                }))
            }
            Some(MarketScript::Fail(status)) => Err(status),
            Some(MarketScript::Hang) => {
                tokio::time::sleep(Duration::from_secs(60)).await;
                Err(Status::unavailable("gave up waiting"))
            }
        }
    }
    async fn place_order(
        &self,
        request: Request<proto::PlaceOrderRequest>,
    ) -> Result<Response<proto::PlaceOrderResponse>, Status> {
        self.calls.lock().unwrap().push(request.into_inner());
        // with nothing scripted the order is accepted
        let script = self.scripts.lock().unwrap().pop_front();
        match script {
            None => Ok(Response::new(accepted())),
            Some(Script::Reply(r)) => Ok(Response::new(r)),
            Some(Script::Fail(status)) => Err(status),
            Some(Script::Slow(wait)) => {
                tokio::time::sleep(wait).await;
                Ok(Response::new(accepted()))
            }
            Some(Script::Hang) => {
                tokio::time::sleep(Duration::from_secs(60)).await;
                Err(Status::unavailable("gave up waiting"))
            }
        }
    }
    async fn cancel_order(
        &self,
        request: Request<proto::CancelOrderRequest>,
    ) -> Result<Response<proto::CancelOrderResponse>, Status> {
        self.cancel_calls.lock().unwrap().push(request.into_inner());
        let script = self.cancel_scripts.lock().unwrap().pop_front();
        match script {
            None => Ok(Response::new(proto::CancelOrderResponse::default())),
            Some(CancelScript::Reply(reject_reason)) => {
                Ok(Response::new(proto::CancelOrderResponse {
                    reject_reason,
                    ..Default::default()
                }))
            }
            Some(CancelScript::Fail(status)) => Err(status),
            Some(CancelScript::Hang) => {
                tokio::time::sleep(Duration::from_secs(60)).await;
                Err(Status::unavailable("gave up waiting"))
            }
        }
    }
    async fn cancel_orders(
        &self,
        _: Request<proto::CancelOrdersRequest>,
    ) -> Result<Response<proto::CancelOrdersResponse>, Status> {
        Err(Status::unimplemented("fake"))
    }
    async fn modify_order(
        &self,
        _: Request<proto::ModifyOrderRequest>,
    ) -> Result<Response<proto::ModifyOrderResponse>, Status> {
        Err(Status::unimplemented("fake"))
    }
}

fn accepted() -> proto::PlaceOrderResponse {
    proto::PlaceOrderResponse {
        status: proto::OrderStatus::New as i32,
        ..Default::default()
    }
}

fn rejected(reason: i32) -> proto::PlaceOrderResponse {
    proto::PlaceOrderResponse {
        reject_reason: reason,
        ..Default::default()
    }
}

/// Serves the scripted answers (the n-th `PlaceOrder` gets the n-th script) and gives the client
/// for it.
async fn engine(scripts: Vec<Script>) -> (EngineClient, Calls) {
    let calls: Calls = Arc::new(Mutex::new(Vec::new()));
    let fake = FakeEngine {
        scripts: Mutex::new(scripts.into()),
        calls: calls.clone(),
        ..Default::default()
    };
    (serve(fake).await, calls)
}

/// The same as [`engine`], for the `CancelOrder` that the cancel endpoint sends.
async fn cancel_engine(scripts: Vec<CancelScript>) -> (EngineClient, CancelCalls) {
    let cancel_calls: CancelCalls = Arc::new(Mutex::new(Vec::new()));
    let fake = FakeEngine {
        cancel_scripts: Mutex::new(scripts.into()),
        cancel_calls: cancel_calls.clone(),
        ..Default::default()
    };
    (serve(fake).await, cancel_calls)
}

/// The same as [`engine`], for the `SetMarket` that the market endpoint sends.
async fn market_engine(scripts: Vec<MarketScript>) -> (EngineClient, MarketCalls) {
    let market_calls: MarketCalls = Arc::new(Mutex::new(Vec::new()));
    let fake = FakeEngine {
        market_scripts: Mutex::new(scripts.into()),
        market_calls: market_calls.clone(),
        ..Default::default()
    };
    (serve(fake).await, market_calls)
}

async fn serve(fake: FakeEngine) -> EngineClient {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(
        tonic::transport::Server::builder()
            .add_service(TradingEngineServer::new(fake))
            .serve_with_incoming(TcpListenerStream::new(listener)),
    );
    EngineClient::new(&url).expect("engine url")
}

/// The `Origin` the test app accepts, set in [`app`].
const ORIGIN: &str = "http://localhost:3000";

/// Wraps a router that already has its state with the session layer and the Origin check, like
/// `main.rs` does. Returns the wrapped router and the session store, so tests can mint sessions.
fn with_auth(router: Router, state: &AppState) -> (Router, MemoryStore) {
    let store = MemoryStore::default();
    let router = router
        .layer(from_fn_with_state(state.auth.clone(), require_origin))
        .layer(session_layer(&state.auth.config, store.clone()));
    (router, store)
}

/// A client that acts as `user` with `role`: it sends a fresh session cookie and the allowed
/// `Origin` on every request.
async fn acting_as(store: &MemoryStore, user: Uuid, role: Role) -> reqwest::Client {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        "Cookie",
        mint_session_in(store, user, role).await.parse().unwrap(),
    );
    headers.insert("Origin", ORIGIN.parse().unwrap());
    reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .default_headers(headers)
        .build()
        .unwrap()
}

async fn app(pool: &PgPool, c: &Arc<tb::Client>, engine: EngineClient) -> AppState {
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

// --- advance_order -----------------------------------------------------------------

const RESERVED_BUY: u128 = 10_030; // 1000 base at 1000 is 10_000 quote, plus the 30 bps fee

#[tokio::test]
async fn happy_path_reserves_then_accepts() {
    let (pool, c) = (pool().await, tb_client());
    let w = world(&pool, &c).await;
    let p = party(&pool, &c, &w).await;
    let order = insert_order(&pool, &w, &p, true, RESERVED_BUY).await;
    let (eng, calls) = engine(vec![]).await;
    let state = app(&pool, &c, eng).await;

    let adv = advance_order(&state, order, 1).await.expect("advance");

    assert_eq!(adv.submission, Submission::Accepted);
    assert!(adv.finished);
    assert!(adv.answer.is_some());
    assert_eq!(order_state(&pool, order).await.0, "accepted");
    // the money moved from the user's quote account into the order's hold account
    assert_eq!(balance(&c, order.as_u128()).await, (0, RESERVED_BUY));
    assert_eq!(balance(&c, p.quote.as_u128()).await, (RESERVED_BUY, FUNDS));
    let command_id = command_id_of(&pool, order).await.as_u128();
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].command_id, Some(proto::Id::from(command_id)));
}

#[tokio::test]
async fn a_sell_reserves_from_the_base_account() {
    let (pool, c) = (pool().await, tb_client());
    let w = world(&pool, &c).await;
    let p = party(&pool, &c, &w).await;
    let order = insert_order(&pool, &w, &p, false, 1000).await;
    let (eng, _) = engine(vec![]).await;
    let state = app(&pool, &c, eng).await;

    advance_order(&state, order, 1).await.expect("advance");

    assert_eq!(balance(&c, order.as_u128()).await, (0, 1000));
    assert_eq!(balance(&c, p.base.as_u128()).await, (1000, FUNDS));
    assert_eq!(balance(&c, p.quote.as_u128()).await, (0, FUNDS));
}

#[tokio::test]
async fn insufficient_funds_rejects_without_calling_the_engine() {
    let (pool, c) = (pool().await, tb_client());
    let w = world(&pool, &c).await;
    let p = party(&pool, &c, &w).await;
    let order = insert_order(&pool, &w, &p, true, FUNDS + 1).await;
    let (eng, calls) = engine(vec![]).await;
    let state = app(&pool, &c, eng).await;

    let adv = advance_order(&state, order, 1).await.expect("advance");

    assert_eq!(adv.submission, Submission::Rejected);
    assert!(adv.finished); // nothing moved, so nothing is owed back
    let (submission, reason, detail, _) = order_state(&pool, order).await;
    assert_eq!(submission, "rejected");
    assert_eq!(reason, None); // the engine never saw it
    assert!(detail.unwrap_or_default().contains("insufficient funds"));
    assert_eq!(calls.lock().unwrap().len(), 0);
    assert_eq!(balance(&c, p.quote.as_u128()).await, (0, FUNDS));
    assert_eq!(balance(&c, order.as_u128()).await, (0, 0));
}

#[tokio::test]
async fn a_closed_user_account_rejects_instead_of_getting_stuck() {
    let (pool, c) = (pool().await, tb_client());
    let w = world(&pool, &c).await;
    let p = party(&pool, &c, &w).await;
    // close the quote account the way close_account does
    let r = c
        .create_transfers(&[tb::Transfer {
            id: tb::id(),
            debit_account_id: p.quote.as_u128(),
            credit_account_id: w.quote_source,
            amount: 0,
            ledger: w.quote_ledger as u32,
            code: 5,
            flags: tb::TransferFlags::Pending | tb::TransferFlags::ClosingDebit,
            ..Default::default()
        }])
        .await
        .expect("close");
    assert!(r.is_empty(), "{:?}", r.first().map(|x| &x.result));
    let order = insert_order(&pool, &w, &p, true, RESERVED_BUY).await;
    let (eng, calls) = engine(vec![]).await;
    let state = app(&pool, &c, eng).await;

    let adv = advance_order(&state, order, 1).await.expect("advance");

    assert_eq!(adv.submission, Submission::Rejected);
    assert!(adv.finished);
    assert_eq!(order_state(&pool, order).await.0, "rejected");
    assert_eq!(calls.lock().unwrap().len(), 0);
}

#[tokio::test]
async fn an_engine_rejection_is_recorded_then_refunded() {
    let (pool, c) = (pool().await, tb_client());
    let w = world(&pool, &c).await;
    let p = party(&pool, &c, &w).await;
    let order = insert_order(&pool, &w, &p, true, RESERVED_BUY).await;
    let (eng, _) = engine(vec![Script::Reply(rejected(1))]).await; // UNKNOWN_MARKET
    let state = app(&pool, &c, eng).await;

    let adv = advance_order(&state, order, 1).await.expect("advance");

    assert_eq!(adv.submission, Submission::Rejected);
    assert!(adv.finished);
    let (submission, reason, _, status) = order_state(&pool, order).await;
    assert_eq!((submission.as_str(), reason), ("rejected", Some(1)));
    assert_eq!(status, None); // only the consumer writes the engine's status
    // everything is back with the user, the hold is empty
    assert_eq!(
        balance(&c, p.quote.as_u128()).await,
        (RESERVED_BUY, FUNDS + RESERVED_BUY)
    );
    assert_eq!(
        balance(&c, order.as_u128()).await,
        (RESERVED_BUY, RESERVED_BUY)
    );
}

#[tokio::test]
async fn a_timeout_leaves_the_order_sent_and_unrefunded() {
    let (pool, c) = (pool().await, tb_client());
    let w = world(&pool, &c).await;
    let p = party(&pool, &c, &w).await;
    let order = insert_order(&pool, &w, &p, true, RESERVED_BUY).await;
    let (eng, calls) = engine(vec![Script::Hang]).await;
    let state = app(&pool, &c, eng).await;

    let adv = advance_order(&state, order, 1).await.expect("advance");

    assert_eq!(adv.submission, Submission::Sent);
    assert!(!adv.finished);
    assert_eq!(order_state(&pool, order).await.0, "sent");
    assert_eq!(balance(&c, order.as_u128()).await, (0, RESERVED_BUY)); // still reserved
    assert_eq!(calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn retries_send_the_same_request_and_finish_when_the_engine_answers() {
    let (pool, c) = (pool().await, tb_client());
    let w = world(&pool, &c).await;
    let p = party(&pool, &c, &w).await;
    let order = insert_order(&pool, &w, &p, true, RESERVED_BUY).await;
    let (eng, calls) = engine(vec![
        Script::Fail(Status::unavailable("restarting")),
        Script::Fail(Status::unavailable("restarting")),
    ])
    .await;
    let state = app(&pool, &c, eng).await;

    // two attempts inside one call, both fail
    let first = advance_order(&state, order, 2).await.expect("advance");
    assert_eq!(first.submission, Submission::Sent);
    assert!(!first.finished);
    // a later call (the relay's next tick) gets an answer
    let second = advance_order(&state, order, 1).await.expect("advance");
    assert_eq!(second.submission, Submission::Accepted);
    assert!(second.finished);

    // the money was reserved once
    assert_eq!(balance(&c, order.as_u128()).await, (0, RESERVED_BUY));
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 3);
    assert_eq!(calls[0], calls[1]);
    assert_eq!(calls[1], calls[2]); // same command_id and the same sent_at every time
}

#[tokio::test]
async fn an_unknown_reject_number_changes_nothing() {
    let (pool, c) = (pool().await, tb_client());
    let w = world(&pool, &c).await;
    let p = party(&pool, &c, &w).await;
    let order = insert_order(&pool, &w, &p, true, RESERVED_BUY).await;
    let (eng, _) = engine(vec![Script::Reply(rejected(99))]).await;
    let state = app(&pool, &c, eng).await;

    let adv = advance_order(&state, order, 1).await.expect("advance");

    // not accepted (the number is not 0) and not refunded
    assert_eq!(adv.submission, Submission::Sent);
    assert!(!adv.finished);
    assert_eq!(order_state(&pool, order).await.0, "sent");
    assert_eq!(balance(&c, order.as_u128()).await, (0, RESERVED_BUY));
}

#[tokio::test]
async fn duplicate_command_changes_nothing() {
    let (pool, c) = (pool().await, tb_client());
    let w = world(&pool, &c).await;
    let p = party(&pool, &c, &w).await;
    let order = insert_order(&pool, &w, &p, true, RESERVED_BUY).await;
    let (eng, _) = engine(vec![Script::Reply(rejected(8))]).await;
    let state = app(&pool, &c, eng).await;

    let adv = advance_order(&state, order, 1).await.expect("advance");

    assert_eq!(adv.submission, Submission::Sent);
    assert!(!adv.finished);
    assert_eq!(balance(&c, order.as_u128()).await, (0, RESERVED_BUY));
}

#[tokio::test]
async fn it_resumes_after_a_crash_between_the_hold_account_and_the_reservation() {
    let (pool, c) = (pool().await, tb_client());
    let w = world(&pool, &c).await;
    let p = party(&pool, &c, &w).await;
    let order = insert_order(&pool, &w, &p, true, RESERVED_BUY).await;
    // what a crashed run left behind: the hold account exists, nothing is in it
    tb_create(
        &c,
        tb::Account {
            id: order.as_u128(),
            ledger: w.quote_ledger as u32,
            code: 4,
            user_data_128: p.user.as_u128(),
            flags: MUST_NOT_OVERDRAW,
            ..Default::default()
        },
    )
    .await;
    let (eng, _) = engine(vec![]).await;
    let state = app(&pool, &c, eng).await;

    let adv = advance_order(&state, order, 1).await.expect("advance");

    assert_eq!(adv.submission, Submission::Accepted);
    assert_eq!(balance(&c, order.as_u128()).await, (0, RESERVED_BUY));
}

#[tokio::test]
async fn advancing_twice_moves_money_once() {
    let (pool, c) = (pool().await, tb_client());
    let w = world(&pool, &c).await;
    let p = party(&pool, &c, &w).await;
    let order = insert_order(&pool, &w, &p, true, RESERVED_BUY).await;
    let (eng, calls) = engine(vec![]).await;
    let state = app(&pool, &c, eng).await;

    advance_order(&state, order, 1).await.expect("advance");
    let again = advance_order(&state, order, 1).await.expect("advance");

    assert_eq!(again.submission, Submission::Accepted);
    assert!(again.finished);
    assert_eq!(balance(&c, p.quote.as_u128()).await, (RESERVED_BUY, FUNDS));
    assert_eq!(calls.lock().unwrap().len(), 1); // an accepted order is never sent again
}

#[tokio::test]
async fn two_workers_on_one_order_apply_one_reservation_and_one_verdict() {
    let (pool, c) = (pool().await, tb_client());
    let w = world(&pool, &c).await;
    let p = party(&pool, &c, &w).await;
    let order = insert_order(&pool, &w, &p, true, RESERVED_BUY).await;
    let (eng, _) = engine(vec![]).await;
    let state = app(&pool, &c, eng).await;

    let (a, b) = tokio::join!(
        advance_order(&state, order, 1),
        advance_order(&state, order, 1)
    );

    assert!(a.expect("first").finished);
    assert!(b.expect("second").finished);
    assert_eq!(order_state(&pool, order).await.0, "accepted");
    assert_eq!(balance(&c, order.as_u128()).await, (0, RESERVED_BUY));
    assert_eq!(balance(&c, p.quote.as_u128()).await, (RESERVED_BUY, FUNDS));
}

// --- POST /users/{user_id}/orders ----------------------------------------------------

/// Everything a request test needs: a seeded market and user, a fake engine, and the handler
/// served on a local port.
struct Env {
    pool: PgPool,
    c: Arc<tb::Client>,
    w: World,
    p: Party,
    url: String,
    store: MemoryStore,
    calls: Calls,
}

async fn env(scripts: Vec<Script>) -> Env {
    let (pool, c) = (pool().await, tb_client());
    let w = world(&pool, &c).await;
    let p = party(&pool, &c, &w).await;
    let (eng, calls) = engine(scripts).await;
    let state = app(&pool, &c, eng).await;
    let router = Router::new()
        .route("/users/{user_id}/orders", post(v1::create_order))
        .route("/orders/{order_id}", get(v1::fetch_order))
        .with_state(state.clone());
    let (router, store) = with_auth(router, &state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    Env {
        pool,
        c,
        w,
        p,
        url,
        store,
        calls,
    }
}

/// 10.00 base at 10.00 (all with 2 decimals): worth 100.00 quote, plus the 30 bps fee = 100.30.
fn limit_buy(e: &Env, key: Uuid) -> Value {
    json!({
        "idempotency_key": key.to_string(),
        "market": e.w.symbol,
        "base_account_id": e.p.base.to_string(),
        "quote_account_id": e.p.quote.to_string(),
        "side": "buy",
        "order_type": "limit",
        "time_in_force": "gtc",
        "base_quantity": "10.00",
        "limit_price": "10.00",
    })
}

async fn post_order(e: &Env, user: Uuid, body: &Value) -> (u16, Value) {
    let res = acting_as(&e.store, user, Role::User)
        .await
        .post(format!("{}/users/{user}/orders", e.url))
        .json(body)
        .send()
        .await
        .expect("send order");
    let status = res.status().as_u16();
    (status, res.json().await.unwrap_or(Value::Null))
}

async fn get_order(e: &Env, order_id: &str) -> Value {
    acting_as(&e.store, Uuid::new_v4(), Role::Admin)
        .await
        .get(format!("{}/orders/{order_id}", e.url))
        .send()
        .await
        .expect("get order")
        .json()
        .await
        .expect("order json")
}

async fn order_id_for_key(pool: &PgPool, key: Uuid) -> Option<Uuid> {
    sqlx::query_scalar("SELECT order_id FROM orders WHERE idempotency_key = $1")
        .bind(key)
        .fetch_optional(pool)
        .await
        .expect("find order")
}

#[tokio::test]
async fn a_limit_buy_returns_201_with_the_reserved_amount() {
    let e = env(vec![]).await;
    let (status, body) = post_order(&e, e.p.user, &limit_buy(&e, Uuid::new_v4())).await;

    assert_eq!(status, 201, "{body}");
    assert_eq!(body["submission"], "accepted");
    assert_eq!(body["reserved_amount"], "100.30");
    assert_eq!(body["status"], "new"); // what the engine answered, not stored
    let order = body["order_id"].as_str().unwrap().parse::<Uuid>().unwrap();
    assert_eq!(balance(&e.c, order.as_u128()).await, (0, 10_030));
    assert_eq!(balance(&e.c, e.p.quote.as_u128()).await, (10_030, FUNDS));
}

#[tokio::test]
async fn a_market_buy_reserves_the_quote_quantity_plus_fee() {
    let e = env(vec![]).await;
    let mut body = limit_buy(&e, Uuid::new_v4());
    body["order_type"] = json!("market");
    body["time_in_force"] = json!("ioc");
    body.as_object_mut().unwrap().remove("base_quantity");
    body.as_object_mut().unwrap().remove("limit_price");
    body["quote_quantity"] = json!("100.00");

    let (status, resp) = post_order(&e, e.p.user, &body).await;

    assert_eq!(status, 201, "{resp}");
    assert_eq!(resp["reserved_amount"], "100.30");
}

#[tokio::test]
async fn a_sell_reserves_only_the_base_quantity() {
    let e = env(vec![]).await;
    let mut body = limit_buy(&e, Uuid::new_v4());
    body["side"] = json!("sell");

    let (status, resp) = post_order(&e, e.p.user, &body).await;

    assert_eq!(status, 201, "{resp}");
    assert_eq!(resp["reserved_amount"], "10.00");
    assert_eq!(balance(&e.c, e.p.base.as_u128()).await, (1000, FUNDS));
}

#[tokio::test]
async fn retrying_an_accepted_order_returns_200_and_the_same_order() {
    let e = env(vec![]).await;
    let body = limit_buy(&e, Uuid::new_v4());
    let (first_status, first) = post_order(&e, e.p.user, &body).await;
    let (second_status, second) = post_order(&e, e.p.user, &body).await;

    assert_eq!((first_status, second_status), (201, 200));
    assert_eq!(first["order_id"], second["order_id"]);
    assert_eq!(e.calls.lock().unwrap().len(), 1);
    assert_eq!(balance(&e.c, e.p.quote.as_u128()).await, (10_030, FUNDS));
}

#[tokio::test]
async fn retrying_an_unfinished_order_returns_202_and_reserves_once() {
    // the engine can't be reached for the two attempts of the first request
    let e = env(vec![
        Script::Fail(Status::unavailable("down")),
        Script::Fail(Status::unavailable("down")),
    ])
    .await;
    let body = limit_buy(&e, Uuid::new_v4());
    let (first_status, first) = post_order(&e, e.p.user, &body).await;
    let (second_status, second) = post_order(&e, e.p.user, &body).await;

    assert_eq!(
        (first_status, second_status),
        (202, 202),
        "{first} {second}"
    );
    assert_eq!(first["order_id"], second["order_id"]);
    assert_eq!(second["submission"], "sent");
    // the retry only looked the order up: no second reservation, no third PlaceOrder
    assert_eq!(e.calls.lock().unwrap().len(), 2);
    assert_eq!(balance(&e.c, e.p.quote.as_u128()).await, (10_030, FUNDS));
}

#[tokio::test]
async fn reusing_a_key_with_a_different_order_returns_409() {
    let e = env(vec![]).await;
    let key = Uuid::new_v4();
    let (first, _) = post_order(&e, e.p.user, &limit_buy(&e, key)).await;
    let mut other = limit_buy(&e, key);
    other["limit_price"] = json!("11.00");
    let (second, _) = post_order(&e, e.p.user, &other).await;

    assert_eq!((first, second), (201, 409));
    assert_eq!(balance(&e.c, e.p.quote.as_u128()).await, (10_030, FUNDS));
}

#[tokio::test]
async fn not_enough_funds_returns_409_and_the_order_shows_as_rejected() {
    let e = env(vec![]).await;
    let key = Uuid::new_v4();
    let mut body = limit_buy(&e, key);
    body["limit_price"] = json!("10000.00"); // 100_000.00 quote, the user has 10_000.00

    let (status, _) = post_order(&e, e.p.user, &body).await;

    assert_eq!(status, 409);
    let order = order_id_for_key(&e.pool, key).await.expect("order saved");
    let shown = get_order(&e, &order.to_string()).await;
    assert_eq!(shown["submission"], "rejected");
    assert_eq!(shown["reject_detail"], "insufficient funds");
    assert_eq!(e.calls.lock().unwrap().len(), 0);
    assert_eq!(balance(&e.c, e.p.quote.as_u128()).await, (0, FUNDS));
}

#[tokio::test]
async fn an_engine_rejection_returns_its_code_and_gives_the_money_back() {
    let e = env(vec![Script::Reply(rejected(1))]).await; // UNKNOWN_MARKET
    let (status, _) = post_order(&e, e.p.user, &limit_buy(&e, Uuid::new_v4())).await;

    assert_eq!(status, 404);
    assert_eq!(
        balance(&e.c, e.p.quote.as_u128()).await,
        (10_030, FUNDS + 10_030)
    );
}

#[tokio::test]
async fn the_engine_being_down_returns_202_with_the_order_still_sent() {
    let e = env(vec![
        Script::Fail(Status::unavailable("down")),
        Script::Fail(Status::unavailable("down")),
    ])
    .await;
    let (status, body) = post_order(&e, e.p.user, &limit_buy(&e, Uuid::new_v4())).await;

    assert_eq!(status, 202, "{body}");
    assert_eq!(body["submission"], "sent");
    let order = body["order_id"].as_str().unwrap().parse::<Uuid>().unwrap();
    assert_eq!(balance(&e.c, order.as_u128()).await, (0, 10_030)); // reserved, not refunded
}

#[tokio::test]
async fn a_market_that_is_not_trading_returns_409_and_reserves_nothing() {
    let e = env(vec![]).await;
    sqlx::query("UPDATE markets SET status = 'halted' WHERE market_id = $1")
        .bind(e.w.market_id)
        .execute(&e.pool)
        .await
        .unwrap();
    let key = Uuid::new_v4();

    let (status, _) = post_order(&e, e.p.user, &limit_buy(&e, key)).await;

    assert_eq!(status, 409);
    assert_eq!(order_id_for_key(&e.pool, key).await, None);
    assert_eq!(balance(&e.c, e.p.quote.as_u128()).await, (0, FUNDS));
}

#[tokio::test]
async fn unknown_user_market_and_account_return_404() {
    let e = env(vec![]).await;
    let (status, _) = post_order(&e, Uuid::new_v4(), &limit_buy(&e, Uuid::new_v4())).await;
    assert_eq!(status, 404, "unknown user");

    let mut body = limit_buy(&e, Uuid::new_v4());
    body["market"] = json!("NOPE-NOPE");
    let (status, _) = post_order(&e, e.p.user, &body).await;
    assert_eq!(status, 404, "unknown market");

    let mut body = limit_buy(&e, Uuid::new_v4());
    body["quote_account_id"] = json!(Uuid::new_v4().to_string());
    let (status, _) = post_order(&e, e.p.user, &body).await;
    assert_eq!(status, 404, "unknown account");
}

#[tokio::test]
async fn someone_elses_account_returns_403() {
    let e = env(vec![]).await;
    let other = party(&e.pool, &e.c, &e.w).await;
    let mut body = limit_buy(&e, Uuid::new_v4());
    body["quote_account_id"] = json!(other.quote.to_string());

    let (status, _) = post_order(&e, e.p.user, &body).await;

    assert_eq!(status, 403);
    assert_eq!(balance(&e.c, other.quote.as_u128()).await, (0, FUNDS));
}

#[tokio::test]
async fn an_account_that_is_not_active_returns_409() {
    let e = env(vec![]).await;
    sqlx::query("UPDATE accounts SET account_status = 'processing' WHERE account_id = $1")
        .bind(e.p.quote)
        .execute(&e.pool)
        .await
        .unwrap();

    let (status, _) = post_order(&e, e.p.user, &limit_buy(&e, Uuid::new_v4())).await;

    assert_eq!(status, 409);
}

#[tokio::test]
async fn an_account_on_the_wrong_ledger_returns_400() {
    let e = env(vec![]).await;
    let mut body = limit_buy(&e, Uuid::new_v4());
    // the base account where the quote account goes
    body["quote_account_id"] = json!(e.p.base.to_string());

    let (status, _) = post_order(&e, e.p.user, &body).await;

    assert_eq!(status, 400);
}

/// A fresh limit buy with one field changed. Returns the status it gets.
async fn status_with(e: &Env, field: &str, value: &str) -> u16 {
    let mut body = limit_buy(e, Uuid::new_v4());
    body[field] = json!(value);
    post_order(e, e.p.user, &body).await.0
}

#[tokio::test]
async fn amounts_that_cannot_be_traded_return_400() {
    let e = env(vec![]).await;
    // more decimals than the ledger has
    assert_eq!(status_with(&e, "base_quantity", "10.001").await, 400);
    // doesn't fit anywhere
    assert_eq!(
        status_with(&e, "base_quantity", "79228162514264337593543950335").await,
        400
    );
    // zero and negative
    assert_eq!(status_with(&e, "base_quantity", "0").await, 400);
    assert_eq!(status_with(&e, "limit_price", "-1.00").await, 400);

    // 0.01 base at 0.01 is worth less than the smallest quote unit
    let mut tiny = limit_buy(&e, Uuid::new_v4());
    tiny["base_quantity"] = json!("0.01");
    tiny["limit_price"] = json!("0.01");
    assert_eq!(post_order(&e, e.p.user, &tiny).await.0, 400);

    // nothing was reserved by any of them
    assert_eq!(balance(&e.c, e.p.quote.as_u128()).await, (0, FUNDS));
}

#[tokio::test]
async fn a_wrong_combination_of_fields_returns_400() {
    let e = env(vec![]).await;
    let mut body = limit_buy(&e, Uuid::new_v4());
    body.as_object_mut().unwrap().remove("limit_price"); // a limit order needs one

    let (status, _) = post_order(&e, e.p.user, &body).await;

    assert_eq!(status, 400);
}

#[tokio::test]
async fn a_past_or_malformed_expire_time_returns_400() {
    let e = env(vec![]).await;
    for expire in ["2000-01-01T00:00:00Z", "not a date"] {
        let mut body = limit_buy(&e, Uuid::new_v4());
        body["time_in_force"] = json!("gtd");
        body["expire_time"] = json!(expire);
        let (status, _) = post_order(&e, e.p.user, &body).await;
        assert_eq!(status, 400, "{expire}");
    }
    assert_eq!(balance(&e.c, e.p.quote.as_u128()).await, (0, FUNDS));
}

#[tokio::test]
async fn a_gtd_order_in_the_future_is_sent_with_its_expiry() {
    let e = env(vec![]).await;
    let mut body = limit_buy(&e, Uuid::new_v4());
    body["time_in_force"] = json!("gtd");
    body["expire_time"] = json!("2999-01-01T00:00:00Z");

    let (status, resp) = post_order(&e, e.p.user, &body).await;

    assert_eq!(status, 201, "{resp}");
    let calls = e.calls.lock().unwrap();
    let expire = calls[0].expire_time.as_ref().expect("expire_time sent");
    assert_eq!(expire.seconds, 32_472_144_000); // 2999-01-01T00:00:00Z
}

// --- the order relay ------------------------------------------------------------------

use backend::relay::order_relay_tick;

/// The relay works on every pending order there is, so the relay tests take turns, and each
/// starts with an empty queue.
static RELAY_TESTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn relay_turn(pool: &PgPool) -> tokio::sync::MutexGuard<'static, ()> {
    let turn = RELAY_TESTS.lock().await;
    sqlx::query("UPDATE order_outbox SET processed_at = now() WHERE processed_at IS NULL")
        .execute(pool)
        .await
        .expect("empty the queue");
    turn
}

/// Makes the order's outbox row old enough for the relay (it leaves a grace period for the
/// handler).
async fn age_outbox(pool: &PgPool, order: Uuid) {
    sqlx::query(
        "UPDATE order_outbox SET created_at = now() - interval '1 minute' WHERE order_id = $1",
    )
    .bind(order)
    .execute(pool)
    .await
    .expect("age outbox row");
}

async fn outbox_done(pool: &PgPool, order: Uuid) -> bool {
    sqlx::query_scalar("SELECT processed_at IS NOT NULL FROM order_outbox WHERE order_id = $1")
        .bind(order)
        .fetch_one(pool)
        .await
        .expect("read outbox row")
}

#[tokio::test]
async fn the_relay_finishes_an_order_left_in_reserving() {
    let (pool, c) = (pool().await, tb_client());
    let _turn = relay_turn(&pool).await;
    let w = world(&pool, &c).await;
    let p = party(&pool, &c, &w).await;
    let order = insert_order(&pool, &w, &p, true, RESERVED_BUY).await;
    age_outbox(&pool, order).await;
    let (eng, _) = engine(vec![]).await;
    let state = app(&pool, &c, eng).await;

    order_relay_tick(&state).await;

    assert_eq!(order_state(&pool, order).await.0, "accepted");
    assert!(outbox_done(&pool, order).await);
    assert_eq!(balance(&c, order.as_u128()).await, (0, RESERVED_BUY));
}

#[tokio::test]
async fn the_relay_leaves_orders_inside_the_grace_period_to_the_handler() {
    let (pool, c) = (pool().await, tb_client());
    let _turn = relay_turn(&pool).await;
    let w = world(&pool, &c).await;
    let p = party(&pool, &c, &w).await;
    let order = insert_order(&pool, &w, &p, true, RESERVED_BUY).await; // just created
    let (eng, calls) = engine(vec![]).await;
    let state = app(&pool, &c, eng).await;

    order_relay_tick(&state).await;

    assert_eq!(order_state(&pool, order).await.0, "reserving");
    assert!(!outbox_done(&pool, order).await);
    assert_eq!(calls.lock().unwrap().len(), 0);
    assert_eq!(balance(&c, p.quote.as_u128()).await, (0, FUNDS));
}

#[tokio::test]
async fn the_relay_gives_back_the_money_of_a_rejection_that_was_only_recorded() {
    let (pool, c) = (pool().await, tb_client());
    let _turn = relay_turn(&pool).await;
    let w = world(&pool, &c).await;
    let p = party(&pool, &c, &w).await;
    let order = insert_order(&pool, &w, &p, true, RESERVED_BUY).await;
    // reserve it, with the engine unreachable
    let (eng, _) = engine(vec![Script::Fail(Status::unavailable("down"))]).await;
    let state = app(&pool, &c, eng).await;
    let adv = advance_order(&state, order, 1).await.expect("advance");
    assert_eq!(adv.submission, Submission::Sent);
    // what a crash right after the engine's rejection was saved leaves behind
    sqlx::query("UPDATE orders SET submission = 'rejected', reject_reason = 1 WHERE order_id = $1")
        .bind(order)
        .execute(&pool)
        .await
        .unwrap();
    age_outbox(&pool, order).await;

    order_relay_tick(&state).await;

    assert!(outbox_done(&pool, order).await);
    assert_eq!(
        balance(&c, p.quote.as_u128()).await,
        (RESERVED_BUY, FUNDS + RESERVED_BUY)
    );
}

#[tokio::test]
async fn the_relay_keeps_retrying_an_order_the_engine_never_answers() {
    let (pool, c) = (pool().await, tb_client());
    let _turn = relay_turn(&pool).await;
    let w = world(&pool, &c).await;
    let p = party(&pool, &c, &w).await;
    let order = insert_order(&pool, &w, &p, true, RESERVED_BUY).await;
    let down = || Script::Fail(Status::unavailable("down"));
    let (eng, calls) = engine(vec![down(), down(), down()]).await;
    let state = app(&pool, &c, eng).await;

    for _ in 0..3 {
        age_outbox(&pool, order).await;
        order_relay_tick(&state).await;
    }

    // still waiting, one attempt per tick, and the money was never given back
    assert_eq!(order_state(&pool, order).await.0, "sent");
    assert!(!outbox_done(&pool, order).await);
    assert_eq!(calls.lock().unwrap().len(), 3);
    assert_eq!(balance(&c, order.as_u128()).await, (0, RESERVED_BUY));

    // and when the engine is back the next tick finishes it
    order_relay_tick(&state).await;
    assert_eq!(order_state(&pool, order).await.0, "accepted");
    assert!(outbox_done(&pool, order).await);
}

#[tokio::test]
async fn two_relays_do_not_apply_an_order_twice() {
    let (pool, c) = (pool().await, tb_client());
    let _turn = relay_turn(&pool).await;
    let w = world(&pool, &c).await;
    let p = party(&pool, &c, &w).await;
    let order = insert_order(&pool, &w, &p, true, RESERVED_BUY).await;
    age_outbox(&pool, order).await;
    let (eng, calls) = engine(vec![]).await;
    let state = app(&pool, &c, eng).await;

    tokio::join!(order_relay_tick(&state), order_relay_tick(&state));

    assert_eq!(order_state(&pool, order).await.0, "accepted");
    assert!(outbox_done(&pool, order).await);
    assert_eq!(balance(&c, order.as_u128()).await, (0, RESERVED_BUY));
    assert_eq!(calls.lock().unwrap().len(), 1); // the second relay skipped the locked row
}

#[tokio::test]
async fn stuck_orders_do_not_starve_the_ones_behind_them() {
    let (pool, c) = (pool().await, tb_client());
    let _turn = relay_turn(&pool).await;
    let w = world(&pool, &c).await;
    let p = party(&pool, &c, &w).await;
    // three orders the engine answers with a number nobody knows: they never finish, so the relay
    // tries them on every pass. A fourth order comes after them
    let mut stuck = Vec::new();
    for _ in 0..3 {
        stuck.push(insert_order(&pool, &w, &p, true, RESERVED_BUY).await);
    }
    let good = insert_order(&pool, &w, &p, true, RESERVED_BUY).await;
    for order in stuck.iter().chain([&good]) {
        age_outbox(&pool, *order).await;
    }
    let scripts = (0..3).map(|_| Script::Reply(rejected(99))).collect();
    let (eng, _) = engine(scripts).await;
    let state = app(&pool, &c, eng).await;

    order_relay_tick(&state).await; // takes the three oldest, none of them finishes
    assert_eq!(order_state(&pool, stuck[0]).await.0, "sent");
    assert_eq!(order_state(&pool, good).await.0, "reserving"); // not reached yet

    order_relay_tick(&state).await; // has to move on to the one it hasn't tried yet
    assert_eq!(order_state(&pool, good).await.0, "accepted");
    assert!(outbox_done(&pool, good).await);
}

#[tokio::test]
async fn the_relay_takes_a_few_orders_per_pass() {
    let (pool, c) = (pool().await, tb_client());
    let _turn = relay_turn(&pool).await;
    let w = world(&pool, &c).await;
    let p = party(&pool, &c, &w).await;
    let mut orders = Vec::new();
    for _ in 0..5 {
        let order = insert_order(&pool, &w, &p, true, RESERVED_BUY).await;
        age_outbox(&pool, order).await;
        orders.push(order);
    }
    let down = || Script::Fail(Status::unavailable("down"));
    let (eng, calls) = engine((0..5).map(|_| down()).collect()).await;
    let state = app(&pool, &c, eng).await;

    order_relay_tick(&state).await;

    // a pass holds a database connection while it waits on the network, so it stays short
    let tried: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM order_outbox WHERE order_id = ANY($1) AND last_attempt_at IS NOT NULL",
    )
    .bind(&orders)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(tried, 3);
    assert_eq!(calls.lock().unwrap().len(), 3);
}

// --- fixes from the final review ----------------------------------------------------------

#[tokio::test]
async fn a_reservation_too_big_to_be_read_back_returns_400() {
    let e = env(vec![]).await;
    let key = Uuid::new_v4();
    // 1e15 base at 1e13 is worth 1e30 smallest quote units: fits a u128 and the database, but not
    // the decimal type the order is read back with, which would break reading the order lists
    let mut body = limit_buy(&e, key);
    body["base_quantity"] = json!("1000000000000000.00");
    body["limit_price"] = json!("10000000000000.00");

    let (status, _) = post_order(&e, e.p.user, &body).await;

    assert_eq!(status, 400);
    assert_eq!(order_id_for_key(&e.pool, key).await, None);
    assert_eq!(balance(&e.c, e.p.quote.as_u128()).await, (0, FUNDS));
}

#[tokio::test]
async fn expire_times_postgres_reads_but_we_cannot_use_return_400() {
    let e = env(vec![]).await;
    for expire in ["infinity", "294276-01-01T00:00:00Z", "\u{0}"] {
        let key = Uuid::new_v4();
        let mut body = limit_buy(&e, key);
        body["time_in_force"] = json!("gtd");
        body["expire_time"] = json!(expire);
        let (status, _) = post_order(&e, e.p.user, &body).await;
        assert_eq!(status, 400, "{expire:?}");
        assert_eq!(order_id_for_key(&e.pool, key).await, None, "{expire:?}");
    }
    assert_eq!(balance(&e.c, e.p.quote.as_u128()).await, (0, FUNDS));
}

#[tokio::test]
async fn a_retry_after_the_market_was_halted_still_returns_the_order() {
    let e = env(vec![]).await;
    let body = limit_buy(&e, Uuid::new_v4());
    let (first_status, first) = post_order(&e, e.p.user, &body).await;
    sqlx::query("UPDATE markets SET status = 'halted' WHERE market_id = $1")
        .bind(e.w.market_id)
        .execute(&e.pool)
        .await
        .unwrap();

    let (retry_status, retry) = post_order(&e, e.p.user, &body).await;
    let mut other = body.clone();
    other["limit_price"] = json!("11.00");
    let (other_status, _) = post_order(&e, e.p.user, &other).await;

    assert_eq!((first_status, retry_status), (201, 200));
    assert_eq!(first["order_id"], retry["order_id"]);
    assert_eq!(other_status, 409); // a different order under the key is still a mistake
    // a new order on the halted market is still refused
    let (new_status, _) = post_order(&e, e.p.user, &limit_buy(&e, Uuid::new_v4())).await;
    assert_eq!(new_status, 409);
}

#[tokio::test]
async fn a_negative_fee_rate_is_refused_before_anything_is_reserved() {
    let e = env(vec![]).await;
    sqlx::query("UPDATE markets SET maker_fee_bps = -1 WHERE market_id = $1")
        .bind(e.w.market_id)
        .execute(&e.pool)
        .await
        .unwrap();
    let key = Uuid::new_v4();

    let (status, _) = post_order(&e, e.p.user, &limit_buy(&e, key)).await;

    assert_eq!(status, 500); // the market is broken, the request is fine
    assert_eq!(order_id_for_key(&e.pool, key).await, None);
    assert_eq!(balance(&e.c, e.p.quote.as_u128()).await, (0, FUNDS));
}

#[tokio::test]
async fn two_simultaneous_requests_with_one_key_place_one_order() {
    // the engine takes a while, so the second request arrives while the first is still working
    let e = env(vec![Script::Slow(Duration::from_millis(500))]).await;
    let key = Uuid::new_v4();
    let body = limit_buy(&e, key);

    let ((status_a, a), (status_b, b)) = tokio::join!(
        post_order(&e, e.p.user, &body),
        post_order(&e, e.p.user, &body)
    );

    assert!(
        [status_a, status_b]
            .iter()
            .all(|s| [200, 201, 202].contains(s))
    );
    assert_eq!(a["order_id"], b["order_id"]);
    let orders: i64 = sqlx::query_scalar("SELECT count(*) FROM orders WHERE idempotency_key = $1")
        .bind(key)
        .fetch_one(&e.pool)
        .await
        .unwrap();
    assert_eq!(orders, 1);
    assert_eq!(balance(&e.c, e.p.quote.as_u128()).await, (10_030, FUNDS));
    assert_eq!(e.calls.lock().unwrap().len(), 1);
}

// --- create_market -----------------------------------------------------------------

struct MarketEnv {
    pool: PgPool,
    state: AppState,
    url: String,
    store: MemoryStore,
    calls: MarketCalls,
    base_symbol: String,
    quote_symbol: String,
    quote_ledger: i32,
    fee_account: Uuid,
}

/// Two ledgers (base with 3 decimals, quote with 2) with the quote one's fee account, and the
/// endpoint served with a fake engine that answers `SetMarket` as scripted.
async fn market_env(scripts: Vec<MarketScript>) -> MarketEnv {
    let (pool, c) = (pool().await, tb_client());
    let (base_ledger, quote_ledger, fee_account) = ledgers_with_fee(&pool, 3, 2).await;
    let symbol_of = |id: i32| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, String>("SELECT symbol FROM ledgers WHERE ledger_id = $1")
                .bind(id)
                .fetch_one(&pool)
                .await
                .expect("ledger symbol")
        }
    };
    let (base_symbol, quote_symbol) = (symbol_of(base_ledger).await, symbol_of(quote_ledger).await);
    let (eng, calls) = market_engine(scripts).await;
    let state = app(&pool, &c, eng).await;
    let router = Router::new()
        .route("/markets", post(v1::create_market))
        .route("/markets/{symbol}", patch(v1::update_market))
        .with_state(state.clone());
    let (router, store) = with_auth(router, &state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    MarketEnv {
        pool,
        state,
        url,
        store,
        calls,
        base_symbol,
        quote_symbol,
        quote_ledger,
        fee_account,
    }
}

/// Base has 3 decimals and quote 2: the minimum 0.005 base is 5, the minimum 1.50 quote is 150,
/// and both steps are 5.
fn market_body(e: &MarketEnv, symbol: &str) -> Value {
    json!({
        "symbol": symbol,
        "base_ledger_symbol": e.base_symbol,
        "quote_ledger_symbol": e.quote_symbol,
        "price_decimals": 4,
        "min_base_quantity": "0.005",
        "min_quote_quantity": "1.50",
        "quantity_step": "0.005",
        "price_step": "0.0005",
        "maker_fee_bps": 10,
        "taker_fee_bps": 30,
    })
}

async fn post_market(e: &MarketEnv, body: &Value) -> (u16, Value) {
    let res = acting_as(&e.store, Uuid::new_v4(), Role::Admin)
        .await
        .post(format!("{}/markets", e.url))
        .json(body)
        .send()
        .await
        .expect("send market");
    let status = res.status().as_u16();
    (status, res.json().await.unwrap_or(Value::Null))
}

async fn count_where(pool: &PgPool, sql: &'static str, symbol: &str) -> i64 {
    sqlx::query_scalar(sql)
        .bind(symbol)
        .fetch_one(pool)
        .await
        .expect("count")
}

const MARKETS_WITH_SYMBOL: &str = "SELECT count(*) FROM markets WHERE symbol = $1";
const PENDING_OUTBOX_OF_SYMBOL: &str = "SELECT count(*) FROM market_outbox o \
     JOIN markets m ON m.market_id = o.market_id WHERE m.symbol = $1 AND o.processed_at IS NULL";

#[tokio::test]
async fn create_market_inserts_a_halted_market_and_a_pending_outbox_row() {
    // the engine can't be reached, so nothing but the insert has happened
    let e = market_env(vec![MarketScript::Fail(Status::unavailable("down"))]).await;
    let symbol = unique_symbol("M");

    let (status, body) = post_market(&e, &market_body(&e, &symbol)).await;

    assert_eq!(status, 202);
    assert_eq!(body["status"], "halted");
    assert_eq!(body["symbol"], symbol.as_str());
    let raw: (String, String, String, String, i32, i32) = sqlx::query_as(
        "SELECT min_base_quantity::text, min_quote_quantity::text, quantity_step::text, \
                price_step::text, maker_fee_bps, taker_fee_bps FROM markets WHERE symbol = $1",
    )
    .bind(&symbol)
    .fetch_one(&e.pool)
    .await
    .expect("stored market");
    assert_eq!(
        raw,
        ("5".into(), "150".into(), "5".into(), "5".into(), 10, 30)
    );
    assert_eq!(
        count_where(&e.pool, PENDING_OUTBOX_OF_SYMBOL, &symbol).await,
        1
    );
}

#[tokio::test]
async fn create_market_rejects_bad_requests_with_the_right_status() {
    let e = market_env(vec![]).await;
    let symbol = unique_symbol("M");
    let with = |key: &str, value: Value| {
        let mut body = market_body(&e, &symbol);
        body[key] = value;
        body
    };
    let cases = [
        (with("base_ledger_symbol", json!("NOPE")), 404),
        (with("quote_ledger_symbol", json!("NOPE")), 404),
        (with("quote_ledger_symbol", json!(e.base_symbol)), 400),
        (with("symbol", json!("")), 400),
        (with("symbol", json!("   ")), 400),
        (with("min_base_quantity", json!("0")), 400),
        (with("min_base_quantity", json!("-1")), 400),
        (with("min_base_quantity", json!("0.0005")), 400), // finer than the 3 decimals of base
        (with("min_quote_quantity", json!("0")), 400),
        (with("quantity_step", json!("0")), 400),
        (with("price_step", json!("0")), 400),
        (with("price_decimals", json!(-1)), 400),
        (with("price_decimals", json!(19)), 400),
        (with("maker_fee_bps", json!(-1)), 400),
        (with("taker_fee_bps", json!(10001)), 400),
    ];
    for (body, expected) in cases {
        let (status, _) = post_market(&e, &body).await;
        assert_eq!(status, expected, "body: {body}");
    }

    sqlx::query("UPDATE ledgers SET enabled = false WHERE ledger_id = $1")
        .bind(e.quote_ledger)
        .execute(&e.pool)
        .await
        .expect("disable the ledger");
    let (status, _) = post_market(&e, &market_body(&e, &symbol)).await;
    assert_eq!(status, 400, "disabled ledger");

    assert_eq!(count_where(&e.pool, MARKETS_WITH_SYMBOL, &symbol).await, 0);
    assert!(e.calls.lock().unwrap().is_empty(), "the engine was called");
}

#[tokio::test]
async fn create_market_conflicts_on_duplicate_symbol_or_pair() {
    let e = market_env(vec![MarketScript::Fail(Status::unavailable("down"))]).await;
    let symbol = unique_symbol("M");
    let body = market_body(&e, &symbol);

    assert_eq!(post_market(&e, &body).await.0, 202);
    // re-posting after a 202 is a conflict, nothing is duplicated
    assert_eq!(post_market(&e, &body).await.0, 409);
    // another symbol for the same ledger pair
    let (status, _) = post_market(&e, &market_body(&e, &unique_symbol("N"))).await;
    assert_eq!(status, 409);

    assert_eq!(count_where(&e.pool, MARKETS_WITH_SYMBOL, &symbol).await, 1);
    assert_eq!(
        count_where(&e.pool, PENDING_OUTBOX_OF_SYMBOL, &symbol).await,
        1
    );
}

async fn market_state(e: &MarketEnv, symbol: &str) -> (String, bool) {
    sqlx::query_as(
        "SELECT m.status::text, o.processed_at IS NOT NULL FROM markets m \
         JOIN market_outbox o ON o.market_id = m.market_id WHERE m.symbol = $1",
    )
    .bind(symbol)
    .fetch_one(&e.pool)
    .await
    .expect("market state")
}

#[tokio::test]
async fn create_market_activates_when_the_engine_accepts() {
    let e = market_env(vec![]).await;
    let symbol = unique_symbol("M");

    let (status, body) = post_market(&e, &market_body(&e, &symbol)).await;

    assert_eq!(status, 201);
    assert_eq!(body["status"], "trading");
    assert_eq!(
        market_state(&e, &symbol).await,
        ("trading".to_string(), true)
    );
    let calls = e.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    let sent = calls[0].market.as_ref().expect("market in the request");
    assert_eq!(sent.symbol, symbol);
    assert_eq!(
        (sent.base_decimals, sent.quote_decimals, sent.price_decimals),
        (3, 2, 4)
    );
    assert_eq!(sent.fee_account, Some(e.fee_account.as_u128().into()));
}

#[tokio::test]
async fn create_market_stays_halted_when_the_engine_cannot_be_reached() {
    for script in [
        MarketScript::Fail(Status::unavailable("down")),
        MarketScript::Hang,
    ] {
        let e = market_env(vec![script]).await;
        let symbol = unique_symbol("M");

        let (status, body) = post_market(&e, &market_body(&e, &symbol)).await;

        assert_eq!(status, 202);
        assert_eq!(body["status"], "halted");
        assert_eq!(
            market_state(&e, &symbol).await,
            ("halted".to_string(), false)
        );
        assert_eq!(e.calls.lock().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn create_market_refused_by_the_engine_is_removed() {
    let e = market_env(vec![MarketScript::Reply(1)]).await; // BAD_DEFINITION
    let symbol = unique_symbol("M");

    let (status, _) = post_market(&e, &market_body(&e, &symbol)).await;

    assert_eq!(status, 400);
    assert_eq!(count_where(&e.pool, MARKETS_WITH_SYMBOL, &symbol).await, 0);
    // nothing is left behind, the same symbol can be created again
    assert_eq!(post_market(&e, &market_body(&e, &symbol)).await.0, 201);
}

#[tokio::test]
async fn create_market_answers_that_are_not_accepted_never_activate() {
    // HAS_OPEN_ORDERS and a number this backend doesn't know
    for reason in [2, 99] {
        let e = market_env(vec![MarketScript::Reply(reason)]).await;
        let symbol = unique_symbol("M");

        let (status, body) = post_market(&e, &market_body(&e, &symbol)).await;

        assert_eq!(status, 202);
        assert_eq!(body["status"], "halted");
        assert_eq!(
            market_state(&e, &symbol).await,
            ("halted".to_string(), false)
        );
    }
}

#[tokio::test]
async fn activate_market_does_nothing_for_a_finished_row() {
    let e = market_env(vec![]).await;
    let symbol = unique_symbol("M");
    assert_eq!(post_market(&e, &market_body(&e, &symbol)).await.0, 201);
    // someone halts it afterwards; a repeat of the activation must not turn it back on
    sqlx::query("UPDATE markets SET status = 'halted' WHERE symbol = $1")
        .bind(&symbol)
        .execute(&e.pool)
        .await
        .expect("halt");
    let market_id: i32 = sqlx::query_scalar("SELECT market_id FROM markets WHERE symbol = $1")
        .bind(&symbol)
        .fetch_one(&e.pool)
        .await
        .expect("market id");

    v1::activate_market(&e.pool, market_id)
        .await
        .expect("activate");

    assert_eq!(
        market_state(&e, &symbol).await,
        ("halted".to_string(), true)
    );
}

// --- the market relay ---------------------------------------------------------------

use backend::relay::market_relay_tick;

/// Like [`relay_turn`]: the relay works on every aged pending market there is, so these tests
/// take turns, and each starts without leftovers (only the old ones; the fresh rows belong to
/// tests that are still running).
async fn market_relay_turn(pool: &PgPool) -> tokio::sync::MutexGuard<'static, ()> {
    let turn = RELAY_TESTS.lock().await;
    sqlx::query(
        "UPDATE market_outbox SET processed_at = now() \
         WHERE processed_at IS NULL AND created_at < now() - interval '15 seconds'",
    )
    .execute(pool)
    .await
    .expect("empty the queue");
    turn
}

/// Makes the outbox row old enough for the relay (it leaves a grace period for the handler).
async fn age_market_outbox(pool: &PgPool, symbol: &str) {
    sqlx::query(
        "UPDATE market_outbox SET created_at = now() - interval '1 minute' \
         WHERE market_id = (SELECT market_id FROM markets WHERE symbol = $1)",
    )
    .bind(symbol)
    .execute(pool)
    .await
    .expect("age outbox row");
}

#[tokio::test]
async fn the_market_relay_finishes_a_market_the_handler_could_not() {
    let e = market_env(vec![MarketScript::Fail(Status::unavailable("down"))]).await;
    let _turn = market_relay_turn(&e.pool).await;
    let symbol = unique_symbol("M");
    assert_eq!(post_market(&e, &market_body(&e, &symbol)).await.0, 202);
    age_market_outbox(&e.pool, &symbol).await;

    market_relay_tick(&e.state).await;

    assert_eq!(
        market_state(&e, &symbol).await,
        ("trading".to_string(), true)
    );
    assert_eq!(e.calls.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn the_market_relay_leaves_markets_inside_the_grace_period_to_the_handler() {
    let e = market_env(vec![MarketScript::Fail(Status::unavailable("down"))]).await;
    let _turn = market_relay_turn(&e.pool).await;
    let symbol = unique_symbol("M");
    assert_eq!(post_market(&e, &market_body(&e, &symbol)).await.0, 202);

    market_relay_tick(&e.state).await;

    assert_eq!(
        market_state(&e, &symbol).await,
        ("halted".to_string(), false)
    );
    assert_eq!(e.calls.lock().unwrap().len(), 1);
}

/// A halted market with its own ledger pair and an old, pending outbox row. Returns its
/// `market_id`.
async fn pending_market(pool: &PgPool) -> i32 {
    let (base_ledger, quote_ledger, fee_account) = ledgers_with_fee(pool, 2, 2).await;
    sqlx::query_scalar::<_, i32>(
        "WITH m AS ( \
             INSERT INTO markets (symbol, base_ledger_id, quote_ledger_id, price_decimals, \
                                  fee_account_id, min_base_quantity, min_quote_quantity, \
                                  maker_fee_bps, taker_fee_bps) \
             VALUES ($1, $2, $3, 2, $4, 1, 1, 10, 30) RETURNING market_id \
         ), o AS ( \
             INSERT INTO market_outbox (market_id, created_at) \
             SELECT market_id, now() - interval '1 minute' FROM m \
         ) SELECT market_id FROM m",
    )
    .bind(unique_symbol("M"))
    .bind(base_ledger)
    .bind(quote_ledger)
    .bind(fee_account)
    .fetch_one(pool)
    .await
    .expect("pending market")
}

#[tokio::test]
async fn the_market_relay_goes_round_the_pending_markets() {
    let pool = pool().await;
    let _turn = market_relay_turn(&pool).await;
    // the first three attempts fail, so those three stay pending
    let down = || MarketScript::Fail(Status::unavailable("down"));
    let (eng, calls) = market_engine(vec![down(), down(), down()]).await;
    let state = app(&pool, &tb_client(), eng).await;
    let mut markets = Vec::new();
    for _ in 0..4 {
        markets.push(pending_market(&pool).await);
    }
    let trading = |id: i32| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, bool>(
                "SELECT status = 'trading' FROM markets WHERE market_id = $1",
            )
            .bind(id)
            .fetch_one(&pool)
            .await
            .expect("market status")
        }
    };

    market_relay_tick(&state).await;
    assert_eq!(calls.lock().unwrap().len(), 3);
    for id in &markets {
        assert!(!trading(*id).await);
    }

    // the one that was never tried goes first, before the three that just failed
    market_relay_tick(&state).await;
    assert!(trading(markets[3]).await);
}

#[tokio::test]
async fn the_market_relay_removes_a_market_the_engine_refuses() {
    let pool = pool().await;
    let _turn = market_relay_turn(&pool).await;
    let (eng, calls) = market_engine(vec![MarketScript::Reply(1)]).await; // BAD_DEFINITION
    let state = app(&pool, &tb_client(), eng).await;
    let market_id = pending_market(&pool).await;

    market_relay_tick(&state).await;

    let left: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM markets WHERE market_id = $1) \
              + (SELECT count(*) FROM market_outbox WHERE market_id = $1)",
    )
    .bind(market_id)
    .fetch_one(&pool)
    .await
    .expect("count");
    assert_eq!(left, 0);
    // and it is not asked again
    market_relay_tick(&state).await;
    assert_eq!(calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn create_market_rejects_decimals_that_cannot_price_an_order() {
    let e = market_env(vec![]).await;
    let symbol = unique_symbol("M");
    // the quote of an order is price * base / 10^(price_decimals + base_decimals - quote_decimals):
    // with base 3 and price 4 decimals, a quote ledger with 9 gives a negative exponent
    sqlx::query("UPDATE ledgers SET decimals = 9 WHERE ledger_id = $1")
        .bind(e.quote_ledger)
        .execute(&e.pool)
        .await
        .expect("change decimals");

    let (status, _) = post_market(&e, &market_body(&e, &symbol)).await;

    assert_eq!(status, 400);
    assert_eq!(count_where(&e.pool, MARKETS_WITH_SYMBOL, &symbol).await, 0);
    assert!(e.calls.lock().unwrap().is_empty());
}

// --- DELETE /users/{user_id}/orders/{order_id} ---------------------------------------

/// A seeded user with an order, a fake engine that answers `CancelOrder` as scripted, and the
/// handler served on a local port.
struct CancelEnv {
    pool: PgPool,
    c: Arc<tb::Client>,
    w: World,
    p: Party,
    url: String,
    store: MemoryStore,
    calls: CancelCalls,
}

async fn cancel_env(scripts: Vec<CancelScript>) -> CancelEnv {
    let (pool, c) = (pool().await, tb_client());
    let w = world(&pool, &c).await;
    let p = party(&pool, &c, &w).await;
    let (eng, calls) = cancel_engine(scripts).await;
    let state = app(&pool, &c, eng).await;
    let router = Router::new()
        .route(
            "/users/{user_id}/orders/{order_id}",
            delete(v1::cancel_order),
        )
        .with_state(state.clone());
    let (router, store) = with_auth(router, &state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    CancelEnv {
        pool,
        c,
        w,
        p,
        url,
        store,
        calls,
    }
}

/// An order the engine already accepted.
async fn accepted_order(e: &CancelEnv) -> Uuid {
    let order = insert_order(&e.pool, &e.w, &e.p, true, RESERVED_BUY).await;
    set_order(&e.pool, order, "accepted", None).await;
    order
}

async fn set_order(pool: &PgPool, order: Uuid, submission: &'static str, status: Option<i16>) {
    sqlx::query(
        "UPDATE orders SET submission = $2::order_submission, status = $3 WHERE order_id = $1",
    )
    .bind(order)
    .bind(submission)
    .bind(status)
    .execute(pool)
    .await
    .expect("set the order state");
}

async fn delete_order(e: &CancelEnv, user: Uuid, order: Uuid) -> u16 {
    acting_as(&e.store, user, Role::User)
        .await
        .delete(format!("{}/users/{user}/orders/{order}", e.url))
        .send()
        .await
        .expect("send cancel")
        .status()
        .as_u16()
}

#[tokio::test]
async fn cancelling_an_accepted_order_returns_202_and_sends_the_cancel() {
    let e = cancel_env(vec![]).await;
    let order = accepted_order(&e).await;

    assert_eq!(delete_order(&e, e.p.user, order).await, 202);

    let calls = e.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].market_symbol, e.w.symbol);
    assert_eq!(calls[0].order_id, Some(order.as_u128().into()));
    assert_eq!(calls[0].account_holder, Some(e.p.user.as_u128().into()));
    assert!(calls[0].command_id.is_some());
}

#[tokio::test]
async fn a_cancel_changes_neither_the_order_nor_the_money() {
    let e = cancel_env(vec![]).await;
    let order = accepted_order(&e).await;
    let before = balance(&e.c, e.p.quote.as_u128()).await;

    assert_eq!(delete_order(&e, e.p.user, order).await, 202);

    // the status and the refund come from the consumer, when the engine's report arrives
    assert_eq!(order_state(&e.pool, order).await.0, "accepted");
    assert_eq!(order_state(&e.pool, order).await.3, None);
    assert_eq!(balance(&e.c, e.p.quote.as_u128()).await, before);
}

#[tokio::test]
async fn a_cancel_works_in_every_market_status() {
    for status in ["cancel_only", "halted"] {
        let e = cancel_env(vec![]).await;
        let order = accepted_order(&e).await;
        sqlx::query("UPDATE markets SET status = $2::market_status WHERE market_id = $1")
            .bind(e.w.market_id)
            .bind(status)
            .execute(&e.pool)
            .await
            .expect("set the market status");

        assert_eq!(delete_order(&e, e.p.user, order).await, 202, "{status}");
    }
}

#[tokio::test]
async fn an_order_that_is_not_working_is_a_conflict_and_never_reaches_the_engine() {
    let e = cancel_env(vec![]).await;
    // not accepted by the engine (yet), or ended
    let cases = [
        ("reserving", None),
        ("sent", None),
        ("rejected", None),
        ("accepted", Some(3)), // filled
        ("accepted", Some(4)), // cancelled
        ("accepted", Some(5)), // expired
    ];
    for (submission, status) in cases {
        let order = insert_order(&e.pool, &e.w, &e.p, true, RESERVED_BUY).await;
        set_order(&e.pool, order, submission, status).await;
        let code = delete_order(&e, e.p.user, order).await;
        assert_eq!(code, 409, "{submission} {status:?}");
    }
    assert!(e.calls.lock().unwrap().is_empty(), "the engine was called");
}

#[tokio::test]
async fn a_working_order_with_every_working_status_can_be_cancelled() {
    let e = cancel_env(vec![]).await;
    for status in [None, Some(1), Some(2), Some(6)] {
        let order = insert_order(&e.pool, &e.w, &e.p, true, RESERVED_BUY).await;
        set_order(&e.pool, order, "accepted", status).await;
        assert_eq!(delete_order(&e, e.p.user, order).await, 202, "{status:?}");
    }
}

#[tokio::test]
async fn cancelling_someone_elses_or_an_unknown_order_is_refused() {
    let e = cancel_env(vec![]).await;
    let order = accepted_order(&e).await;
    let other = party(&e.pool, &e.c, &e.w).await;

    assert_eq!(delete_order(&e, other.user, order).await, 403);
    assert_eq!(delete_order(&e, e.p.user, Uuid::new_v4()).await, 404);
    assert!(e.calls.lock().unwrap().is_empty(), "the engine was called");
}

#[tokio::test]
async fn the_engines_rejections_of_a_cancel_map_to_statuses() {
    let cases = [
        (proto::RejectReason::UnknownOrder as i32, 409),
        (proto::RejectReason::OrderNotWorking as i32, 409),
        (proto::RejectReason::NotOrderOwner as i32, 403),
        (proto::RejectReason::UnknownMarket as i32, 404),
        (proto::RejectReason::InternalError as i32, 503),
    ];
    for (reason, expected) in cases {
        let e = cancel_env(vec![CancelScript::Reply(reason)]).await;
        let order = accepted_order(&e).await;
        assert_eq!(
            delete_order(&e, e.p.user, order).await,
            expected,
            "{reason}"
        );
        assert_eq!(order_state(&e.pool, order).await.0, "accepted");
    }
}

#[tokio::test]
async fn a_cancel_the_engine_cannot_take_returns_an_error_status() {
    let e = cancel_env(vec![CancelScript::Fail(Status::unavailable("down"))]).await;
    let order = accepted_order(&e).await;
    assert_eq!(delete_order(&e, e.p.user, order).await, 502);

    let e = cancel_env(vec![CancelScript::Hang]).await;
    let order = accepted_order(&e).await;
    assert_eq!(delete_order(&e, e.p.user, order).await, 504);
}

// --- PATCH /markets/{symbol} -------------------------------------------------------------

async fn patch_market(e: &MarketEnv, symbol: &str, body: &Value) -> (u16, Value) {
    let res = acting_as(&e.store, Uuid::new_v4(), Role::Admin)
        .await
        .patch(format!("{}/markets/{symbol}", e.url))
        .json(body)
        .send()
        .await
        .expect("send patch");
    let status = res.status().as_u16();
    (status, res.json().await.unwrap_or(Value::Null))
}

/// A market the engine accepted, so it's trading.
async fn trading_market(e: &MarketEnv) -> String {
    let symbol = unique_symbol("M");
    assert_eq!(post_market(e, &market_body(e, &symbol)).await.0, 201);
    symbol
}

#[tokio::test]
async fn patching_a_market_changes_what_is_sent_and_returns_it() {
    let e = market_env(vec![]).await;
    let symbol = trading_market(&e).await;

    let (status, body) = patch_market(
        &e,
        &symbol,
        &json!({
            "status": "cancel_only",
            "min_base_quantity": "0.010",
            "min_quote_quantity": "2.50",
            "quantity_step": "0.010",
            "price_step": "0.0010",
            "maker_fee_bps": 5,
            "taker_fee_bps": 25,
        }),
    )
    .await;

    assert_eq!(status, 200);
    assert_eq!(body["symbol"], symbol);
    assert_eq!(body["status"], "cancel_only");
    assert_eq!(body["maker_fee_bps"], 5);
    assert_eq!(body["taker_fee_bps"], 25);
    let row = sqlx::query_as::<_, (String, String, String, String, String)>(
        "SELECT status::text, min_base_quantity::text, min_quote_quantity::text, \
                quantity_step::text, price_step::text FROM markets WHERE symbol = $1",
    )
    .bind(&symbol)
    .fetch_one(&e.pool)
    .await
    .expect("read market");
    // base has 3 decimals and quote 2, and the price has 4
    let expected = ["cancel_only", "10", "250", "10", "10"].map(String::from);
    assert_eq!(row, expected.into());
    // the engine isn't told: it was only sent the SetMarket of the creation
    assert_eq!(e.calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn patching_one_field_leaves_the_others_alone() {
    let e = market_env(vec![]).await;
    let symbol = trading_market(&e).await;

    let (status, body) = patch_market(&e, &symbol, &json!({ "taker_fee_bps": 40 })).await;

    assert_eq!(status, 200);
    assert_eq!(body["status"], "trading");
    assert_eq!(body["maker_fee_bps"], 10);
    assert_eq!(body["taker_fee_bps"], 40);
    assert_eq!(body["min_base_quantity"], "0.005");
    assert_eq!(body["price_step"], "0.0005");
}

#[tokio::test]
async fn patching_a_market_rejects_bad_requests_with_the_right_status() {
    let e = market_env(vec![]).await;
    let symbol = trading_market(&e).await;
    let cases = [
        (json!({}), 400),
        (json!({ "min_base_quantity": "0" }), 400),
        (json!({ "min_base_quantity": "-1" }), 400),
        (json!({ "min_base_quantity": "0.0005" }), 400), // finer than the 3 decimals of base
        (json!({ "min_quote_quantity": "0" }), 400),
        (json!({ "quantity_step": "0" }), 400),
        (json!({ "price_step": "0" }), 400),
        (json!({ "maker_fee_bps": -1 }), 400),
        (json!({ "taker_fee_bps": 10001 }), 400),
        // the fields that can't change
        (json!({ "price_decimals": 5 }), 422),
        (json!({ "symbol": "OTHER" }), 422),
        (json!({ "base_ledger_symbol": "X" }), 422),
        (json!({ "status": "closed" }), 422),
    ];
    for (body, expected) in cases {
        let (status, _) = patch_market(&e, &symbol, &body).await;
        assert_eq!(status, expected, "body: {body}");
    }
    let (status, _) = patch_market(&e, "NOPE", &json!({ "taker_fee_bps": 40 })).await;
    assert_eq!(status, 404);

    // nothing changed
    let (status, body) = patch_market(&e, &symbol, &json!({ "maker_fee_bps": 10 })).await;
    assert_eq!(status, 200);
    assert_eq!(body["taker_fee_bps"], 30);
    assert_eq!(body["status"], "trading");
}

#[tokio::test]
async fn the_status_of_a_market_the_engine_has_not_confirmed_cannot_change() {
    let e = market_env(vec![MarketScript::Fail(Status::unavailable("down"))]).await;
    let symbol = unique_symbol("M");
    assert_eq!(post_market(&e, &market_body(&e, &symbol)).await.0, 202);

    for status in ["trading", "cancel_only", "halted"] {
        let (code, _) = patch_market(&e, &symbol, &json!({ "status": status })).await;
        assert_eq!(code, 409, "{status}");
    }
    assert_eq!(
        market_state(&e, &symbol).await,
        ("halted".to_string(), false)
    );

    // the rest of the settings can still change
    let (code, body) = patch_market(&e, &symbol, &json!({ "taker_fee_bps": 40 })).await;
    assert_eq!(code, 200);
    assert_eq!(body["taker_fee_bps"], 40);
    assert_eq!(body["status"], "halted");
}

// --- account close, account list, trade history, order book --------------------------------

/// A seeded market and user, with the account and read endpoints served on a local port. The fake
/// engine answers `CancelOrders` with `unimplemented`, like the router.
struct ReadEnv {
    pool: PgPool,
    c: Arc<tb::Client>,
    w: World,
    p: Party,
    url: String,
    store: MemoryStore,
}

async fn read_env() -> ReadEnv {
    let (pool, c) = (pool().await, tb_client());
    let w = world(&pool, &c).await;
    let p = party(&pool, &c, &w).await;
    let (eng, _) = engine(vec![]).await;
    let state = app(&pool, &c, eng).await;
    let router = Router::new()
        .route("/accounts/{account_id}/close", post(v1::close_account))
        .route("/users/{user_id}/accounts", get(v1::list_user_accounts))
        .route("/users/{user_id}/trades", get(v1::list_user_trades))
        .route("/markets/{symbol}/book", get(v1::fetch_market_book))
        .with_state(state.clone());
    let (router, store) = with_auth(router, &state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    ReadEnv {
        pool,
        c,
        w,
        p,
        url,
        store,
    }
}

async fn close(e: &ReadEnv, user: Uuid, role: Role, account: Uuid) -> u16 {
    acting_as(&e.store, user, role)
        .await
        .post(format!("{}/accounts/{account}/close", e.url))
        .send()
        .await
        .expect("send close")
        .status()
        .as_u16()
}

async fn is_closed(e: &ReadEnv, account: Uuid) -> bool {
    let found = e.c.lookup_accounts(&[account.as_u128()]).await.unwrap();
    found[0].flags.contains(tb::AccountFlags::Closed)
}

#[tokio::test]
async fn closing_an_account_with_an_open_order_is_409() {
    // not reported yet, new, partially filled, pending trigger
    for status in [None, Some(1), Some(2), Some(6)] {
        let e = read_env().await;
        let order = insert_order(&e.pool, &e.w, &e.p, true, RESERVED_BUY).await;
        set_order(&e.pool, order, "accepted", status).await;

        for account in [e.p.base, e.p.quote] {
            assert_eq!(
                close(&e, e.p.user, Role::User, account).await,
                409,
                "{status:?}"
            );
            assert!(!is_closed(&e, account).await, "{status:?}");
        }
    }
}

#[tokio::test]
async fn closing_an_account_whose_orders_ended_is_204() {
    let e = read_env().await;
    // filled, cancelled, expired
    for status in [3, 4, 5] {
        let order = insert_order(&e.pool, &e.w, &e.p, true, RESERVED_BUY).await;
        set_order(&e.pool, order, "accepted", Some(status)).await;
    }
    let rejected = insert_order(&e.pool, &e.w, &e.p, true, RESERVED_BUY).await;
    set_order(&e.pool, rejected, "rejected", None).await;

    assert_eq!(close(&e, e.p.user, Role::User, e.p.quote).await, 204);
    assert!(is_closed(&e, e.p.quote).await);
}

#[tokio::test]
async fn an_admin_cannot_close_someone_elses_account() {
    let e = read_env().await;

    assert_eq!(close(&e, Uuid::new_v4(), Role::Admin, e.p.quote).await, 404);
    assert!(!is_closed(&e, e.p.quote).await);
}

/// GETs `path` as `user`, and returns the status and the body.
async fn read(e: &ReadEnv, user: Uuid, role: Role, path: &str) -> (u16, Value) {
    let res = acting_as(&e.store, user, role)
        .await
        .get(format!("{}{path}", e.url))
        .send()
        .await
        .expect("send read");
    let status = res.status().as_u16();
    (status, res.json().await.unwrap_or(Value::Null))
}

#[tokio::test]
async fn accounts_are_listed_oldest_first_in_pages() {
    let e = read_env().await;
    // party() inserts the base account first
    let path = format!("/users/{}/accounts?limit=1", e.p.user);

    let (status, first) = read(&e, e.p.user, Role::User, &path).await;
    assert_eq!(status, 200, "{first}");
    assert_eq!(first["items"].as_array().unwrap().len(), 1);
    assert_eq!(first["items"][0]["account_id"], e.p.base.to_string());
    assert_eq!(first["items"][0]["account_user_id"], e.p.user.to_string());

    let cursor = first["next_cursor"].as_str().expect("a second page");
    let (_, second) = read(&e, e.p.user, Role::User, &format!("{path}&cursor={cursor}")).await;
    assert_eq!(second["items"][0]["account_id"], e.p.quote.to_string());
    assert_eq!(second["next_cursor"], Value::Null);
}

#[tokio::test]
async fn the_account_list_checks_its_input_and_the_caller() {
    let e = read_env().await;
    let path = format!("/users/{}/accounts", e.p.user);
    let admin = Uuid::new_v4();

    assert_eq!(read(&e, admin, Role::Admin, &path).await.0, 200);
    assert_eq!(read(&e, Uuid::new_v4(), Role::User, &path).await.0, 403);
    let unknown = format!("/users/{}/accounts", Uuid::new_v4());
    assert_eq!(read(&e, admin, Role::Admin, &unknown).await.0, 404);
    for bad in [
        "limit=0",
        "cursor=nonsense",
        &format!("cursor=nonsense_{admin}"),
    ] {
        let (status, _) = read(&e, e.p.user, Role::User, &format!("{path}?{bad}")).await;
        assert_eq!(status, 400, "{bad}");
    }
}

/// A trade of 2.00 base at 10.00 where the seller was the taker. The buyer paid a fee of 0.02 and
/// the seller 0.06.
async fn insert_trade(e: &ReadEnv, buy: Uuid, sell: Uuid) -> Uuid {
    let trade = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO trades (trade_id, market_id, buyer_order_id, seller_order_id, price, \
         base_quantity, quote_quantity, buyer_fee, seller_fee, taker_side, engine_time) \
         VALUES ($1, $2, $3, $4, 1000, 200, 2000, 2, 6, 2, now())",
    )
    .bind(trade)
    .bind(e.w.market_id)
    .bind(buy)
    .bind(sell)
    .execute(&e.pool)
    .await
    .expect("insert trade");
    trade
}

#[tokio::test]
async fn each_party_sees_its_own_side_of_a_trade() {
    let e = read_env().await;
    let other = party(&e.pool, &e.c, &e.w).await;
    let buy = insert_order(&e.pool, &e.w, &e.p, true, RESERVED_BUY).await;
    let sell = insert_order(&e.pool, &e.w, &other, false, 1000).await;
    let trade = insert_trade(&e, buy, sell).await;

    let cases = [
        (e.p.user, buy, "buy", "0.02", false),
        (other.user, sell, "sell", "0.06", true),
    ];
    for (user, order, side, fee, is_taker) in cases {
        let (status, body) = read(&e, user, Role::User, &format!("/users/{user}/trades")).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["next_cursor"], Value::Null);
        let items = body["items"].as_array().unwrap();
        assert_eq!(items.len(), 1, "{side}");
        let t = &items[0];
        assert_eq!(t["trade_id"], trade.to_string());
        assert_eq!(t["market"], e.w.symbol.as_str());
        assert_eq!(t["order_id"], order.to_string());
        assert_eq!(t["side"], side);
        assert_eq!(t["fee"], fee);
        assert_eq!(t["is_taker"], is_taker);
        assert_eq!(t["price"], "10.00");
        assert_eq!(t["base_quantity"], "2.00");
        assert_eq!(t["quote_quantity"], "20.00");
        assert!(t["engine_time"].is_string());
    }
}

#[tokio::test]
async fn a_trade_with_yourself_shows_both_sides_across_pages() {
    let e = read_env().await;
    let buy = insert_order(&e.pool, &e.w, &e.p, true, RESERVED_BUY).await;
    let sell = insert_order(&e.pool, &e.w, &e.p, false, 1000).await;
    insert_trade(&e, buy, sell).await;
    let path = format!("/users/{}/trades?limit=1", e.p.user);

    let (_, first) = read(&e, e.p.user, Role::User, &path).await;
    let cursor = first["next_cursor"].as_str().expect("a second page");
    let (_, second) = read(&e, e.p.user, Role::User, &format!("{path}&cursor={cursor}")).await;

    let mut sides = [&first, &second].map(|page| page["items"][0]["side"].to_string());
    sides.sort();
    assert_eq!(sides, ["\"buy\"", "\"sell\""]);
    assert_eq!(second["next_cursor"], Value::Null);
}

#[tokio::test]
async fn trades_come_newest_first_and_filter_by_market() {
    let e = read_env().await;
    let other = party(&e.pool, &e.c, &e.w).await;
    let buy = insert_order(&e.pool, &e.w, &e.p, true, RESERVED_BUY).await;
    let sell = insert_order(&e.pool, &e.w, &other, false, 1000).await;
    let older = insert_trade(&e, buy, sell).await;
    let newer = insert_trade(&e, buy, sell).await;
    let path = format!("/users/{}/trades", e.p.user);

    let (_, all) = read(
        &e,
        e.p.user,
        Role::User,
        &format!("{path}?market={}", e.w.symbol),
    )
    .await;
    assert_eq!(all["items"][0]["trade_id"], newer.to_string());
    assert_eq!(all["items"][1]["trade_id"], older.to_string());

    let elsewhere = world(&e.pool, &e.c).await;
    let query = format!("{path}?market={}", elsewhere.symbol);
    let (status, none) = read(&e, e.p.user, Role::User, &query).await;
    assert_eq!(status, 200);
    assert_eq!(none["items"], json!([]));
}

#[tokio::test]
async fn the_trade_history_checks_its_input_and_the_caller() {
    let e = read_env().await;
    let path = format!("/users/{}/trades", e.p.user);
    let admin = Uuid::new_v4();

    assert_eq!(read(&e, admin, Role::Admin, &path).await.0, 200);
    assert_eq!(read(&e, Uuid::new_v4(), Role::User, &path).await.0, 403);
    let unknown = format!("/users/{}/trades", Uuid::new_v4());
    assert_eq!(read(&e, admin, Role::Admin, &unknown).await.0, 404);
    let query = format!("{path}?market=NOPE");
    assert_eq!(read(&e, e.p.user, Role::User, &query).await.0, 404);
    let bad_cursors = [
        "limit=0".to_string(),
        "cursor=nonsense".to_string(),
        format!("cursor=2026-01-01T00:00:00Z_{admin}"),
        format!("cursor=nonsense_{admin}_{admin}"),
    ];
    for bad in bad_cursors {
        let (status, _) = read(&e, e.p.user, Role::User, &format!("{path}?{bad}")).await;
        assert_eq!(status, 400, "{bad}");
    }
}

/// An order resting on the book: good till cancelled, new, with `price` and `quantity` in raw
/// units. `change` is SQL that then turns it into something else.
async fn on_book(e: &ReadEnv, buyer: bool, price: i64, quantity: i64, change: &str) {
    let order = insert_order(&e.pool, &e.w, &e.p, buyer, RESERVED_BUY).await;
    sqlx::query(
        "UPDATE orders SET submission = 'accepted', status = 1, limit_price = $2, \
         base_quantity = $3 WHERE order_id = $1",
    )
    .bind(order)
    .bind(price)
    .bind(quantity)
    .execute(&e.pool)
    .await
    .expect("rest the order");
    if !change.is_empty() {
        let sql = format!("UPDATE orders SET {change} WHERE order_id = $1");
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(order)
            .execute(&e.pool)
            .await
            .expect("change the order");
    }
}

/// The book, asked for without logging in.
async fn book(e: &ReadEnv, query: &str) -> (u16, Value) {
    let url = format!("{}/markets/{}/book{query}", e.url, e.w.symbol);
    let res = reqwest::get(url).await.expect("send book");
    let status = res.status().as_u16();
    (status, res.json().await.unwrap_or(Value::Null))
}

fn level(price: &str, quantity: &str) -> Value {
    json!({ "price": price, "quantity": quantity })
}

#[tokio::test]
async fn the_book_adds_up_what_is_left_at_each_price_best_first() {
    let e = read_env().await;
    on_book(&e, true, 900, 100, "").await;
    on_book(&e, true, 1000, 300, "").await;
    // partially filled: 150 of 200 is left
    on_book(&e, true, 1000, 200, "status = 2, filled_base_quantity = 50").await;
    on_book(&e, false, 1200, 400, "").await;
    // a stop limit that already triggered, and a good till date order still in time
    on_book(&e, false, 1100, 100, "order_type = 3").await;
    on_book(
        &e,
        false,
        1100,
        100,
        "time_in_force = 2, expire_time = now() + interval '1 hour'",
    )
    .await;

    let (status, body) = book(&e, "").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["market"], e.w.symbol.as_str());
    assert_eq!(
        body["bids"],
        json!([level("10.00", "4.50"), level("9.00", "1.00")])
    );
    assert_eq!(
        body["asks"],
        json!([level("11.00", "2.00"), level("12.00", "4.00")])
    );

    let (_, top) = book(&e, "?depth=1").await;
    assert_eq!(top["bids"], json!([level("10.00", "4.50")]));
    assert_eq!(top["asks"], json!([level("11.00", "2.00")]));
}

#[tokio::test]
async fn orders_that_do_not_rest_are_not_in_the_book() {
    let e = read_env().await;
    for change in [
        "submission = 'rejected'",
        "status = NULL",     // the engine has not reported on it
        "status = 3",        // filled
        "status = 4",        // cancelled
        "status = 5",        // expired
        "status = 6",        // pending trigger
        "order_type = 2",    // market
        "order_type = 4",    // stop market
        "time_in_force = 3", // immediate or cancel
        "time_in_force = 4", // fill or kill
        "time_in_force = 2, expire_time = now() - interval '1 second'",
        "status = 2, filled_base_quantity = 100", // nothing left
    ] {
        on_book(&e, true, 1000, 100, change).await;
    }

    let (status, body) = book(&e, "").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["bids"], json!([]));
    assert_eq!(body["asks"], json!([]));
}

#[tokio::test]
async fn the_book_checks_its_input() {
    let e = read_env().await;

    assert_eq!(book(&e, "?depth=0").await.0, 400);
    let unknown = reqwest::get(format!("{}/markets/NOPE/book", e.url))
        .await
        .unwrap();
    assert_eq!(unknown.status().as_u16(), 404);
}
