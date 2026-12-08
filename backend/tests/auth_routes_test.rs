//! What each role may do on the real API, checked against a running backend: anonymous callers
//! get 401, users only touch their own data, admins manage ledgers and markets but cannot act for
//! a user. Needs the whole stack (see `scripts/integration-test.sh`): it calls the server at
//! `BACKEND_URL` and shares its Redis (`REDIS_URL`) to mint sessions, and uses `DATABASE_URL` to
//! seed rows.

mod common;

use backend::auth::policy::Role;
use common::auth::mint_session;
use reqwest::{Method, RequestBuilder};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

/// The `Origin` the backend under test accepts, when `ALLOWED_ORIGIN` is not set.
const ORIGIN: &str = "http://localhost:3000";

/// Connects to the test database.
async fn pool() -> PgPool {
    let url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://postgres:postgres@127.0.0.1:5433/backend".to_string());
    PgPool::connect(&url).await.expect("connect to postgres")
}

/// Base URL of the backend under test, including `/api/v1`.
fn base() -> String {
    std::env::var("BACKEND_URL").unwrap_or_else(|_| "http://127.0.0.1:8000".to_string()) + "/api/v1"
}

/// The `Origin` the backend under test accepts.
fn allowed_origin() -> String {
    std::env::var("ALLOWED_ORIGIN").unwrap_or_else(|_| ORIGIN.to_string())
}

/// The Redis the backend under test stores sessions in.
fn redis_url() -> String {
    std::env::var("REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1:6380".to_string())
}

/// Builds a request to `path` (under `/api/v1`), with the session cookie when given and always
/// with the allowed `Origin`, so state-changing calls pass the CSRF check.
fn call(method: Method, path: &str, cookie: Option<&str>) -> RequestBuilder {
    let mut req = reqwest::Client::new()
        .request(method, format!("{}{path}", base()))
        .header("Origin", allowed_origin());
    if let Some(c) = cookie {
        req = req.header("Cookie", c);
    }
    req
}

/// Inserts a user row and returns its id plus a logged-in cookie for them.
async fn user_with_cookie(pool: &PgPool, role: Role) -> (Uuid, String) {
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO users (user_id, user_name) VALUES ($1, $2)")
        .bind(id)
        .bind(format!("user-{id}"))
        .execute(pool)
        .await
        .unwrap();
    (id, mint_session(&redis_url(), id, role).await)
}

/// What the ownership tests need in the database: two ledgers, a fee account and a market.
struct Seed {
    market_id: i32,
    market_symbol: String,
    base_ledger: i32,
    quote_ledger: i32,
}

/// Inserts two ledgers, a fee account and a trading market, straight into Postgres.
async fn seed_market(pool: &PgPool) -> Seed {
    let tag = Uuid::new_v4().simple().to_string().to_uppercase();
    let mut ledgers = Vec::new();
    for (i, kind) in ["B", "Q"].iter().enumerate() {
        let symbol = format!("{kind}{}", &tag[i * 8..i * 8 + 8]);
        let id: i32 = sqlx::query_scalar(
            "INSERT INTO ledgers (symbol, name, decimals) VALUES ($1, $1, 2) RETURNING ledger_id",
        )
        .bind(symbol)
        .fetch_one(pool)
        .await
        .unwrap();
        ledgers.push(id);
    }
    let fee_user = Uuid::new_v4();
    sqlx::query("INSERT INTO users (user_id, user_name) VALUES ($1, 'fees')")
        .bind(fee_user)
        .execute(pool)
        .await
        .unwrap();
    let fee_account = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO accounts (account_id, account_name, account_ledger_id, account_code_type, \
         account_user_id, account_status) VALUES ($1, 'fee', $2, 2, $3, 'active')",
    )
    .bind(fee_account)
    .bind(ledgers[1])
    .bind(fee_user)
    .execute(pool)
    .await
    .unwrap();
    let market_symbol = format!("M{}", &tag[16..24]);
    let market_id: i32 = sqlx::query_scalar(
        "INSERT INTO markets (symbol, base_ledger_id, quote_ledger_id, price_decimals, \
         fee_account_id, status, min_base_quantity, min_quote_quantity, maker_fee_bps, \
         taker_fee_bps) VALUES ($1, $2, $3, 2, $4, 'trading', 1, 1, 10, 30) RETURNING market_id",
    )
    .bind(&market_symbol)
    .bind(ledgers[0])
    .bind(ledgers[1])
    .bind(fee_account)
    .fetch_one(pool)
    .await
    .unwrap();
    Seed {
        market_id,
        market_symbol,
        base_ledger: ledgers[0],
        quote_ledger: ledgers[1],
    }
}

/// Inserts an active user account on `ledger` for `user` and returns its id.
async fn seed_account(pool: &PgPool, user: Uuid, ledger: i32) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO accounts (account_id, account_name, account_ledger_id, account_code_type, \
         account_user_id, account_status) VALUES ($1, 'acc', $2, 1, $3, 'active')",
    )
    .bind(id)
    .bind(ledger)
    .bind(user)
    .execute(pool)
    .await
    .unwrap();
    id
}

/// Inserts an order owned by `user` (with its own two accounts) and returns the order id and the
/// id of the user's base account.
async fn seed_order(pool: &PgPool, seed: &Seed, user: Uuid) -> (Uuid, Uuid) {
    let base = seed_account(pool, user, seed.base_ledger).await;
    let quote = seed_account(pool, user, seed.quote_ledger).await;
    let order_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO orders (order_id, idempotency_key, command_id, user_id, market_id, \
         base_account_id, quote_account_id, side, order_type, time_in_force, base_quantity, \
         limit_price, maker_fee_bps, taker_fee_bps, reserved_amount) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, 1, 1, 1, 1000, 1000, 10, 30, 10030::numeric)",
    )
    .bind(order_id)
    .bind(Uuid::new_v4())
    .bind(Uuid::new_v4())
    .bind(user)
    .bind(seed.market_id)
    .bind(base)
    .bind(quote)
    .execute(pool)
    .await
    .unwrap();
    (order_id, base)
}

/// A request body that passes JSON parsing for `POST /users/{id}/orders`, so tests reach the
/// permission check instead of failing with 422.
fn order_body() -> serde_json::Value {
    json!({
        "idempotency_key": Uuid::new_v4().to_string(),
        "market": "ANY",
        "base_account_id": Uuid::new_v4().to_string(),
        "quote_account_id": Uuid::new_v4().to_string(),
        "side": "buy",
        "order_type": "limit",
        "time_in_force": "gtc",
        "base_quantity": "1.00",
        "limit_price": "1.00",
    })
}

/// Every route that needs a login, as (method, path, body).
fn protected_routes() -> Vec<(Method, String, Option<serde_json::Value>)> {
    let (u, a, o) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    vec![
        (Method::GET, "/auth/me".into(), None),
        (Method::GET, "/users".into(), None),
        (Method::GET, "/leaderboard".into(), None),
        (Method::GET, format!("/users/{u}"), None),
        (Method::GET, format!("/users/{u}/orders"), None),
        (Method::GET, format!("/users/{u}/accounts"), None),
        (Method::GET, format!("/users/{u}/trades"), None),
        (
            Method::POST,
            format!("/users/{u}/orders"),
            Some(order_body()),
        ),
        (Method::DELETE, format!("/users/{u}/orders/{o}"), None),
        (
            Method::POST,
            format!("/users/{u}/accounts"),
            Some(json!({"name": "n", "ledger_symbol": "X"})),
        ),
        (Method::GET, format!("/accounts/{a}"), None),
        (Method::GET, format!("/accounts/{a}/position"), None),
        (Method::GET, format!("/accounts/{a}/transfers"), None),
        (Method::POST, format!("/accounts/{a}/close"), None),
        (Method::POST, format!("/accounts/{a}/reopen"), None),
        (
            Method::POST,
            format!("/accounts/{a}/deposit"),
            Some(json!({})),
        ),
        (Method::GET, format!("/orders/{o}"), None),
        (Method::GET, format!("/orders/{o}/trades"), None),
        (Method::POST, "/ledgers".into(), Some(json!({}))),
        (Method::PATCH, "/ledgers/X".into(), Some(json!({}))),
        (Method::POST, "/markets".into(), Some(json!({}))),
        (Method::PATCH, "/markets/X".into(), Some(json!({}))),
        (Method::GET, "/markets/X/orders".into(), None),
    ]
}

/// Sends a request and returns its status code.
async fn status_of(
    method: Method,
    path: &str,
    body: Option<serde_json::Value>,
    cookie: Option<&str>,
) -> u16 {
    let mut req = call(method, path, cookie);
    if let Some(b) = body {
        req = req.json(&b);
    }
    req.send().await.unwrap().status().as_u16()
}

#[tokio::test]
async fn anonymous_gets_401_on_protected_routes() {
    for (method, path, body) in protected_routes() {
        let got = status_of(method.clone(), &path, body, None).await;
        assert_eq!(got, 401, "{method} {path} without a session");
    }
}

#[tokio::test]
async fn public_routes_work_without_login() {
    for path in ["/markets", "/ledgers"] {
        assert_eq!(
            status_of(Method::GET, path, None, None).await,
            200,
            "{path}"
        );
    }
    for path in [
        "/markets/NOPE",
        "/markets/NOPE/ticker",
        "/markets/NOPE/trades",
        "/markets/NOPE/book",
        "/ledgers/NOPE",
    ] {
        assert_eq!(
            status_of(Method::GET, path, None, None).await,
            404,
            "{path}"
        );
    }
}

#[tokio::test]
async fn user_cannot_use_admin_routes() {
    let pool = pool().await;
    let (_, cookie) = user_with_cookie(&pool, Role::User).await;
    let a = Uuid::new_v4();
    let admin_routes = [
        (Method::GET, "/users".to_string(), None),
        (Method::POST, "/ledgers".to_string(), Some(json!({}))),
        (Method::PATCH, "/ledgers/X".to_string(), Some(json!({}))),
        (Method::POST, "/markets".to_string(), Some(json!({}))),
        (Method::PATCH, "/markets/X".to_string(), Some(json!({}))),
        (
            Method::POST,
            format!("/accounts/{a}/deposit"),
            Some(json!({})),
        ),
        (Method::GET, "/markets/X/orders".to_string(), None),
    ];
    for (method, path, body) in admin_routes {
        let got = status_of(method.clone(), &path, body, Some(&cookie)).await;
        assert_eq!(got, 403, "{method} {path} as a plain user");
    }
}

#[tokio::test]
async fn admin_passes_the_admin_guard() {
    let pool = pool().await;
    let (_, cookie) = user_with_cookie(&pool, Role::Admin).await;
    assert_eq!(
        status_of(Method::GET, "/users", None, Some(&cookie)).await,
        200
    );
    assert_eq!(
        status_of(Method::GET, "/markets/NOPE/orders", None, Some(&cookie)).await,
        404
    );
}

#[tokio::test]
async fn post_users_route_is_gone() {
    let pool = pool().await;
    let (_, cookie) = user_with_cookie(&pool, Role::Admin).await;
    let got = status_of(
        Method::POST,
        "/users",
        Some(json!({"name": "x"})),
        Some(&cookie),
    )
    .await;
    assert!(
        got == 404 || got == 405,
        "POST /users should not exist, got {got}"
    );
}

#[tokio::test]
async fn path_user_mismatch_is_403() {
    let pool = pool().await;
    let (_, cookie_a) = user_with_cookie(&pool, Role::User).await;
    let (b, _) = user_with_cookie(&pool, Role::User).await;
    let o = Uuid::new_v4();
    let cases = [
        (Method::GET, format!("/users/{b}"), None),
        (Method::GET, format!("/users/{b}/orders"), None),
        (Method::GET, format!("/users/{b}/accounts"), None),
        (Method::GET, format!("/users/{b}/trades"), None),
        (
            Method::POST,
            format!("/users/{b}/orders"),
            Some(order_body()),
        ),
        (Method::DELETE, format!("/users/{b}/orders/{o}"), None),
        (
            Method::POST,
            format!("/users/{b}/accounts"),
            Some(json!({"name": "n", "ledger_symbol": "X"})),
        ),
    ];
    for (method, path, body) in cases {
        let got = status_of(method.clone(), &path, body, Some(&cookie_a)).await;
        assert_eq!(got, 403, "{method} {path} as another user");
    }
}

#[tokio::test]
async fn user_reads_own_resources() {
    let pool = pool().await;
    let seed = seed_market(&pool).await;
    let (a, cookie) = user_with_cookie(&pool, Role::User).await;
    let (order, account) = seed_order(&pool, &seed, a).await;
    assert_eq!(
        status_of(Method::GET, &format!("/users/{a}"), None, Some(&cookie)).await,
        200
    );
    assert_eq!(
        status_of(
            Method::GET,
            &format!("/users/{a}/orders"),
            None,
            Some(&cookie)
        )
        .await,
        200
    );
    assert_eq!(
        status_of(
            Method::GET,
            &format!("/accounts/{account}"),
            None,
            Some(&cookie)
        )
        .await,
        200
    );
    assert_eq!(
        status_of(
            Method::GET,
            &format!("/orders/{order}"),
            None,
            Some(&cookie)
        )
        .await,
        200
    );
    assert_eq!(
        status_of(
            Method::GET,
            &format!("/orders/{order}/trades"),
            None,
            Some(&cookie)
        )
        .await,
        200
    );
    let board = call(Method::GET, "/leaderboard", Some(&cookie))
        .send()
        .await
        .expect("request");
    assert_eq!(board.status(), 200);
    let board: serde_json::Value = board.json().await.expect("json");
    assert!(board["entries"].is_array());
}

#[tokio::test]
async fn user_cannot_see_other_users_account_or_order() {
    let pool = pool().await;
    let seed = seed_market(&pool).await;
    let (_, cookie_a) = user_with_cookie(&pool, Role::User).await;
    let (b, _) = user_with_cookie(&pool, Role::User).await;
    let (order, account) = seed_order(&pool, &seed, b).await;
    let cases = [
        (Method::GET, format!("/accounts/{account}")),
        (Method::GET, format!("/accounts/{account}/position")),
        (Method::GET, format!("/accounts/{account}/transfers")),
        (Method::POST, format!("/accounts/{account}/close")),
        (Method::POST, format!("/accounts/{account}/reopen")),
        (Method::GET, format!("/orders/{order}")),
        (Method::GET, format!("/orders/{order}/trades")),
    ];
    for (method, path) in cases {
        let got = status_of(method.clone(), &path, None, Some(&cookie_a)).await;
        assert_eq!(got, 404, "{method} {path} as a non-owner");
    }
}

#[tokio::test]
async fn admin_can_read_user_data() {
    let pool = pool().await;
    let seed = seed_market(&pool).await;
    let (_, admin) = user_with_cookie(&pool, Role::Admin).await;
    let (a, _) = user_with_cookie(&pool, Role::User).await;
    let (order, account) = seed_order(&pool, &seed, a).await;
    assert_eq!(
        status_of(Method::GET, &format!("/users/{a}"), None, Some(&admin)).await,
        200
    );
    assert_eq!(
        status_of(
            Method::GET,
            &format!("/users/{a}/orders"),
            None,
            Some(&admin)
        )
        .await,
        200
    );
    assert_eq!(
        status_of(
            Method::GET,
            &format!("/accounts/{account}"),
            None,
            Some(&admin)
        )
        .await,
        200
    );
    assert_eq!(
        status_of(Method::GET, &format!("/orders/{order}"), None, Some(&admin)).await,
        200
    );
    let market_orders = format!("/markets/{}/orders", seed.market_symbol);
    assert_eq!(
        status_of(Method::GET, &market_orders, None, Some(&admin)).await,
        200
    );
}

#[tokio::test]
async fn admin_cannot_act_for_a_user() {
    let pool = pool().await;
    let seed = seed_market(&pool).await;
    let (_, admin) = user_with_cookie(&pool, Role::Admin).await;
    let (a, _) = user_with_cookie(&pool, Role::User).await;
    let (order, account) = seed_order(&pool, &seed, a).await;
    assert_eq!(
        status_of(
            Method::POST,
            &format!("/users/{a}/orders"),
            Some(order_body()),
            Some(&admin)
        )
        .await,
        403
    );
    assert_eq!(
        status_of(
            Method::DELETE,
            &format!("/users/{a}/orders/{order}"),
            None,
            Some(&admin)
        )
        .await,
        403
    );
    let body = json!({"name": "n", "ledger_symbol": "X"});
    assert_eq!(
        status_of(
            Method::POST,
            &format!("/users/{a}/accounts"),
            Some(body),
            Some(&admin)
        )
        .await,
        403
    );
    for action in ["close", "reopen"] {
        let path = format!("/accounts/{account}/{action}");
        assert_eq!(
            status_of(Method::POST, &path, None, Some(&admin)).await,
            404,
            "{path}"
        );
    }
}
