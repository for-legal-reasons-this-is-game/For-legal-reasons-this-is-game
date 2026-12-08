//! End-to-end tests that drive the real HTTP API against a real Postgres and a
//! real (single-replica, development-mode) TigerBeetle.
//!
//! The suite expects the backend to already be listening. Use
//! `scripts/integration-test.sh` (also what CI runs) to bring up Postgres +
//! TigerBeetle + the backend and then run `cargo test --test integration_test`.
//! Point the tests at a different host with `BACKEND_URL`.

mod common;

use backend::auth::policy::Role;
use cn_tigerbeetle as tb;
use common::auth::mint_session;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::time::Duration;
use uuid::Uuid;

// --- helpers ----------------------------------------------------------------

fn base() -> String {
    std::env::var("BACKEND_URL").unwrap_or_else(|_| "http://127.0.0.1:8000".to_string()) + "/api/v1"
}

/// The `Origin` the backend under test accepts on state-changing requests.
fn allowed_origin() -> String {
    std::env::var("ALLOWED_ORIGIN").unwrap_or_else(|_| "http://localhost:3000".to_string())
}

/// A client logged in as an admin: its requests carry a fresh admin session cookie and the
/// allowed `Origin`. Admins can read everything and manage ledgers, markets and deposits; use
/// [`user_client`] for actions that belong to one user.
async fn client() -> reqwest::Client {
    client_with_cookie(&mint_session(&redis_url(), Uuid::new_v4(), Role::Admin).await)
}

/// A client logged in as the regular user `user_id` (an id; the user need not exist).
async fn user_client(user_id: &str) -> reqwest::Client {
    let id = Uuid::parse_str(user_id).expect("user id");
    client_with_cookie(&mint_session(&redis_url(), id, Role::User).await)
}

/// A client that sends `cookie` and the allowed `Origin` on every request.
fn client_with_cookie(cookie: &str) -> reqwest::Client {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("Cookie", cookie.parse().expect("cookie header"));
    headers.insert("Origin", allowed_origin().parse().expect("origin header"));
    reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .default_headers(headers)
        .build()
        .expect("build client")
}

/// A value unlikely to collide across parallel tests or repeated CI runs.
fn unique(prefix: &str) -> String {
    format!("{prefix}-{}", Uuid::new_v4())
}

/// A fresh ledger symbol (`TEXT UNIQUE` in Postgres, so it must differ per run).
fn unique_symbol() -> String {
    format!("T{}", &Uuid::new_v4().simple().to_string()[..10]).to_uppercase()
}

/// Asserts the status code, then returns the parsed body (or `Value::Null` when
/// the response has no body). On mismatch the panic message carries the body,
/// which is where the handlers put their diagnostics.
async fn expect_status(res: reqwest::Response, want: u16) -> Value {
    let got = res.status().as_u16();
    let text = res.text().await.unwrap_or_default();
    assert_eq!(got, want, "expected {want}, got {got}; body: {text}");
    if text.is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&text).unwrap_or(Value::Null)
    }
}

/// Inserts a user straight into Postgres (users now come from Keycloak, so the API cannot create
/// them) and returns its id.
async fn create_user() -> String {
    sqlx::query_scalar::<_, Uuid>("INSERT INTO users (user_name) VALUES ($1) RETURNING user_id")
        .bind(unique("user"))
        .fetch_one(&pg().await)
        .await
        .expect("insert user")
        .to_string()
}

/// Creates a ledger and returns its symbol.
async fn create_ledger(c: &reqwest::Client, decimals: i64) -> String {
    let symbol = unique_symbol();
    expect_status(
        c.post(format!("{}/ledgers", base()))
            .json(&json!({ "symbol": symbol, "name": unique("ledger"), "decimals": decimals }))
            .send()
            .await
            .expect("send create ledger"),
        201,
    )
    .await;
    symbol
}

async fn set_ledger_enabled(c: &reqwest::Client, symbol: &str, enabled: bool) {
    expect_status(
        c.patch(format!("{}/ledgers/{symbol}", base()))
            .json(&json!({ "enabled": enabled }))
            .send()
            .await
            .expect("send patch ledger"),
        200,
    )
    .await;
}

/// POSTs an account and returns `(status, body)`. The handler answers 201 when
/// it manages to create the TigerBeetle account inline (within its 500ms
/// budget) and 202 when it defers to the relay, so callers must accept both.
async fn create_account(user_id: &str, ledger_symbol: &str) -> (u16, Value) {
    let res = user_client(user_id)
        .await
        .post(format!("{}/users/{user_id}/accounts", base()))
        .json(&json!({
            "name": unique("account"),
            "ledger_symbol": ledger_symbol,
        }))
        .send()
        .await
        .expect("send create account");
    let status = res.status().as_u16();
    let body: Value = res.json().await.unwrap_or(Value::Null);
    (status, body)
}

/// Polls `GET /accounts/{id}` until the outbox relay (or the inline path) has
/// flipped the account to `active`. The relay only picks rows up after a 5s
/// grace period, so this can legitimately take several seconds.
async fn wait_for_active(c: &reqwest::Client, account_id: &str) -> Value {
    for _ in 0..60 {
        let res = c
            .get(format!("{}/accounts/{account_id}", base()))
            .send()
            .await
            .expect("send fetch account");
        if res.status().as_u16() == 200 {
            let body: Value = res.json().await.expect("account json");
            if body["account_status"] == "active" {
                return body;
            }
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    panic!("account {account_id} never became active");
}

// --- users ----------------------------------------------------------------

#[tokio::test]
async fn fetch_user_returns_created_user() {
    let c = client().await;
    let id = create_user().await;

    let body = expect_status(
        c.get(format!("{}/users/{id}", base()))
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert_eq!(body["user_id"], id);
}

#[tokio::test]
async fn list_users_includes_created_user() {
    let c = client().await;
    let id = create_user().await;

    let body = expect_status(
        c.get(format!("{}/users", base())).send().await.unwrap(),
        200,
    )
    .await;
    let found = body.as_array().unwrap().iter().any(|u| u["user_id"] == id);
    assert!(found, "created user {id} missing from list");
}

#[tokio::test]
async fn fetch_unknown_user_returns_404() {
    let c = client().await;
    let res = c
        .get(format!("{}/users/{}", base(), Uuid::new_v4()))
        .send()
        .await
        .unwrap();
    expect_status(res, 404).await;
}

#[tokio::test]
async fn fetch_user_with_malformed_uuid_returns_400() {
    let c = client().await;
    let res = c
        .get(format!("{}/users/not-a-uuid", base()))
        .send()
        .await
        .unwrap();
    expect_status(res, 400).await;
}

#[tokio::test]
async fn list_ledgers_includes_seeded_ledgers() {
    let c = client().await;
    let body = expect_status(
        c.get(format!("{}/ledgers", base())).send().await.unwrap(),
        200,
    )
    .await;
    let ledgers = body.as_array().unwrap();

    let usd = ledgers
        .iter()
        .find(|l| l["symbol"] == "USD")
        .expect("USD ledger");
    assert_eq!(usd["decimals"], 2);
    assert_eq!(usd["enabled"], true);
    assert!(ledgers.iter().any(|l| l["symbol"] == "EUR"));
    let btc = ledgers
        .iter()
        .find(|l| l["symbol"] == "BTC")
        .expect("BTC ledger");
    assert_eq!(btc["decimals"], 8);
}

#[tokio::test]
async fn fetch_ledger_by_symbol_returns_it() {
    let c = client().await;
    let body = expect_status(
        c.get(format!("{}/ledgers/USD", base()))
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert_eq!(body["symbol"], "USD");
    assert_eq!(body["decimals"], 2);
}

#[tokio::test]
async fn fetch_unknown_ledger_returns_404() {
    let c = client().await;
    let res = c
        .get(format!("{}/ledgers/{}", base(), unique_symbol()))
        .send()
        .await
        .unwrap();
    expect_status(res, 404).await;
}

#[tokio::test]
async fn create_ledger_returns_201_and_is_visible() {
    let c = client().await;
    let symbol = unique_symbol();
    let name = unique("ledger");

    let created = expect_status(
        c.post(format!("{}/ledgers", base()))
            .json(&json!({ "symbol": symbol, "name": name, "decimals": 4 }))
            .send()
            .await
            .unwrap(),
        201,
    )
    .await;
    assert_eq!(created["symbol"], symbol);
    assert_eq!(created["name"], name);
    assert_eq!(created["decimals"], 4);
    assert_eq!(created["enabled"], true);
    assert!(created["ledger_id"].is_number());

    // it should now be served from the in-memory cache too
    let fetched = expect_status(
        c.get(format!("{}/ledgers/{symbol}", base()))
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert_eq!(fetched["ledger_id"], created["ledger_id"]);
}

#[tokio::test]
async fn create_ledger_with_duplicate_symbol_returns_409() {
    let c = client().await;
    let symbol = create_ledger(&c, 2).await;

    let res = c
        .post(format!("{}/ledgers", base()))
        .json(&json!({ "symbol": symbol, "name": unique("dup"), "decimals": 2 }))
        .send()
        .await
        .unwrap();
    expect_status(res, 409).await;
}

#[tokio::test]
async fn create_ledger_with_decimals_out_of_range_returns_400() {
    let c = client().await;
    let res = c
        .post(format!("{}/ledgers", base()))
        .json(&json!({ "symbol": unique_symbol(), "name": unique("bad"), "decimals": 25 }))
        .send()
        .await
        .unwrap();
    expect_status(res, 400).await;
}

#[tokio::test]
async fn create_ledger_missing_field_returns_422() {
    let c = client().await;
    let res = c
        .post(format!("{}/ledgers", base()))
        .json(&json!({ "symbol": unique_symbol() }))
        .send()
        .await
        .unwrap();
    expect_status(res, 422).await;
}

#[tokio::test]
async fn set_ledger_enabled_toggles_flag() {
    let c = client().await;
    let symbol = create_ledger(&c, 2).await;

    let disabled = expect_status(
        c.patch(format!("{}/ledgers/{symbol}", base()))
            .json(&json!({ "enabled": false }))
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert_eq!(disabled["enabled"], false);

    let fetched = expect_status(
        c.get(format!("{}/ledgers/{symbol}", base()))
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert_eq!(fetched["enabled"], false);

    let reenabled = expect_status(
        c.patch(format!("{}/ledgers/{symbol}", base()))
            .json(&json!({ "enabled": true }))
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert_eq!(reenabled["enabled"], true);
}

#[tokio::test]
async fn set_enabled_on_unknown_ledger_returns_404() {
    let c = client().await;
    let res = c
        .patch(format!("{}/ledgers/{}", base(), unique_symbol()))
        .json(&json!({ "enabled": false }))
        .send()
        .await
        .unwrap();
    expect_status(res, 404).await;
}

// --- accounts (exercise the Postgres -> outbox -> relay -> TigerBeetle path) --

#[tokio::test]
async fn create_account_eventually_activates() {
    let c = client().await;
    let user_id = create_user().await;
    let symbol = create_ledger(&c, 2).await;

    let (status, body) = create_account(&user_id, &symbol).await;
    assert!(
        status == 201 || status == 202,
        "unexpected status {status}; body {body}"
    );
    assert_eq!(body["account_user_id"], user_id);
    assert_eq!(body["account_code_type"], 1);
    assert!(body["account_ledger_id"].is_number());
    let account_id = body["account_id"].as_str().expect("account_id").to_string();

    let active = wait_for_active(&c, &account_id).await;
    assert_eq!(active["account_status"], "active");
    assert_eq!(active["account_id"], account_id);
}

#[tokio::test]
async fn create_account_with_unknown_ledger_returns_404() {
    let user_id = create_user().await;
    let (status, _) = create_account(&user_id, &unique_symbol()).await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn create_account_on_disabled_ledger_returns_400() {
    let c = client().await;
    let user_id = create_user().await;
    let symbol = create_ledger(&c, 2).await;
    set_ledger_enabled(&c, &symbol, false).await;

    let (status, _) = create_account(&user_id, &symbol).await;
    assert_eq!(status, 400);
}

#[tokio::test]
async fn create_account_for_unknown_user_returns_404() {
    // USD is seeded and enabled; the failure must come from the user FK.
    let (status, _) = create_account(&Uuid::new_v4().to_string(), "USD").await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn create_account_ignores_client_code_type() {
    let user_id = create_user().await;
    let res = user_client(&user_id)
        .await
        .post(format!("{}/users/{user_id}/accounts", base()))
        .json(&json!({ "name": unique("acc"), "ledger_symbol": "USD", "code_type": 3 }))
        .send()
        .await
        .unwrap();
    let status = res.status().as_u16();
    let body: Value = res.json().await.unwrap_or(Value::Null);
    assert!(
        status == 201 || status == 202,
        "unexpected status {status}; body {body}"
    );
    assert_eq!(body["account_code_type"], 1);
}

#[tokio::test]
async fn create_account_missing_field_returns_422() {
    let c = client().await;
    let user_id = create_user().await;
    let res = c
        .post(format!("{}/users/{user_id}/accounts", base()))
        .json(&json!({ "name": unique("acc") }))
        .send()
        .await
        .unwrap();
    expect_status(res, 422).await;
}

#[tokio::test]
async fn fetch_account_returns_it() {
    let c = client().await;
    let user_id = create_user().await;
    let symbol = create_ledger(&c, 2).await;
    let (_, body) = create_account(&user_id, &symbol).await;
    let account_id = body["account_id"].as_str().unwrap().to_string();

    let fetched = expect_status(
        c.get(format!("{}/accounts/{account_id}", base()))
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert_eq!(fetched["account_id"], account_id);
    assert_eq!(fetched["account_code_type"], 1);
    assert_eq!(fetched["account_user_id"], user_id);
}

#[tokio::test]
async fn fetch_unknown_account_returns_404() {
    let c = client().await;
    let res = c
        .get(format!("{}/accounts/{}", base(), Uuid::new_v4()))
        .send()
        .await
        .unwrap();
    expect_status(res, 404).await;
}

#[tokio::test]
async fn fetch_account_with_malformed_uuid_returns_400() {
    let c = client().await;
    let res = c
        .get(format!("{}/accounts/nope", base()))
        .send()
        .await
        .unwrap();
    expect_status(res, 400).await;
}

// --- account position (reads balances back out of TigerBeetle) --------------

#[tokio::test]
async fn fetch_position_of_fresh_account_is_all_zero() {
    let c = client().await;
    let user_id = create_user().await;
    let symbol = create_ledger(&c, 2).await;
    let (_, body) = create_account(&user_id, &symbol).await;
    let account_id = body["account_id"].as_str().unwrap().to_string();

    wait_for_active(&c, &account_id).await;

    let pos = expect_status(
        c.get(format!("{}/accounts/{account_id}/position", base()))
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;

    assert_eq!(pos["account_id"], account_id);
    assert_eq!(pos["symbol"], symbol);
    assert_eq!(pos["decimals"], 2);
    assert_eq!(pos["account_status"], "active");
    // rust_decimal is serialized as a string, scaled to the ledger's decimals
    for field in [
        "debits_posted",
        "credits_posted",
        "debits_pending",
        "credits_pending",
        "net_posted",
    ] {
        assert_eq!(pos[field], "0.00", "{field} should be zero");
    }
}

#[tokio::test]
async fn fetch_position_of_unknown_account_returns_404() {
    let c = client().await;
    let res = c
        .get(format!("{}/accounts/{}/position", base(), Uuid::new_v4()))
        .send()
        .await
        .unwrap();
    expect_status(res, 404).await;
}

#[tokio::test]
async fn fetch_position_with_malformed_uuid_returns_400() {
    let c = client().await;
    let res = c
        .get(format!("{}/accounts/xyz/position", base()))
        .send()
        .await
        .unwrap();
    expect_status(res, 400).await;
}

async fn pg() -> PgPool {
    let url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://postgres:postgres@127.0.0.1:5433/backend".to_string());
    PgPool::connect(&url).await.expect("connect to postgres")
}

fn tb_client() -> tb::Client {
    let cluster_id = std::env::var("TB_CLUSTER_ID")
        .unwrap_or_else(|_| "0".to_string())
        .parse()
        .expect("parse TB_CLUSTER_ID");
    let addresses =
        std::env::var("TB_IP_ADRESSES").unwrap_or_else(|_| "127.0.0.1:3000".to_string());
    tb::Client::new(cluster_id, &addresses).expect("create tigerbeetle client")
}

async fn system_accounts(pool: &PgPool, symbol: &str) -> Vec<(i16, String, Uuid)> {
    sqlx::query_as::<_, (i16, String, Uuid)>(
        "SELECT a.account_code_type, a.account_status::text, a.account_id FROM accounts a \
         JOIN ledgers l ON l.ledger_id = a.account_ledger_id \
         WHERE l.symbol = $1 AND a.account_code_type IN (2, 3) \
         ORDER BY a.account_code_type",
    )
    .bind(symbol)
    .fetch_all(pool)
    .await
    .expect("query system accounts")
}

async fn system_account_id(pool: &PgPool, symbol: &str, code: i16) -> u128 {
    system_accounts(pool, symbol)
        .await
        .into_iter()
        .find(|(c, _, _)| *c == code)
        .map(|(_, _, id)| id.as_u128())
        .unwrap_or_else(|| panic!("ledger {symbol} has no system account with code {code}"))
}

async fn assert_system_accounts_ready(pool: &PgPool, tb: &tb::Client, symbol: &str) {
    let accounts = system_accounts(pool, symbol).await;
    let summary: Vec<(i16, &str)> = accounts.iter().map(|(c, s, _)| (*c, s.as_str())).collect();
    assert_eq!(
        summary,
        vec![(2, "active"), (3, "active")],
        "system accounts of {symbol}"
    );

    let ids: Vec<u128> = accounts.iter().map(|(_, _, id)| id.as_u128()).collect();
    let found = tb
        .lookup_accounts(&ids)
        .await
        .expect("lookup system accounts");
    assert_eq!(
        found.len(),
        2,
        "system accounts of {symbol} missing in tigerbeetle"
    );
    for account in found {
        match account.code {
            2 => assert_eq!(
                account.flags,
                tb::AccountFlags::DebitsMustNotExceedCredits,
                "fee account of {symbol}"
            ),
            3 => assert!(account.flags.is_empty(), "source account of {symbol}"),
            other => panic!("unexpected code {other} on a system account of {symbol}"),
        }
    }
}

async fn create_active_account(c: &reqwest::Client, symbol: &str) -> (u128, u32) {
    let user_id = create_user().await;
    let (_, body) = create_account(&user_id, symbol).await;
    let account_id = body["account_id"].as_str().expect("account_id").to_string();
    let ledger_id = body["account_ledger_id"]
        .as_u64()
        .expect("account_ledger_id") as u32;
    wait_for_active(c, &account_id).await;
    (Uuid::parse_str(&account_id).unwrap().as_u128(), ledger_id)
}

#[tokio::test]
async fn exactly_one_system_user_exists() {
    let pool = pg().await;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM users WHERE is_system")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn seeded_ledgers_have_system_accounts() {
    let pool = pg().await;
    let tb = tb_client();
    for symbol in ["USD", "EUR", "BTC"] {
        assert_system_accounts_ready(&pool, &tb, symbol).await;
    }
}

#[tokio::test]
async fn create_ledger_creates_system_accounts() {
    let c = client().await;
    let pool = pg().await;
    let tb = tb_client();
    let symbol = create_ledger(&c, 2).await;
    assert_system_accounts_ready(&pool, &tb, &symbol).await;
}

#[tokio::test]
async fn create_ledger_marks_system_outbox_rows_processed() {
    let c = client().await;
    let pool = pg().await;
    let symbol = create_ledger(&c, 2).await;
    let processed: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM tb_outbox o \
         JOIN accounts a ON a.account_id = o.aggregate_id \
         JOIN ledgers l ON l.ledger_id = a.account_ledger_id \
         WHERE l.symbol = $1 AND a.account_code_type IN (2, 3) AND o.processed_at IS NOT NULL",
    )
    .bind(&symbol)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(processed, 2);
}

#[tokio::test]
async fn user_account_cannot_overdraw() {
    let c = client().await;
    let pool = pg().await;
    let tb = tb_client();
    let symbol = create_ledger(&c, 2).await;
    let (user_account, ledger) = create_active_account(&c, &symbol).await;
    let fee_account = system_account_id(&pool, &symbol, 2).await;

    let results = tb
        .create_transfers(&[tb::Transfer {
            id: tb::id(),
            debit_account_id: user_account,
            credit_account_id: fee_account,
            amount: 1,
            ledger,
            code: 1,
            ..Default::default()
        }])
        .await
        .expect("send transfer");

    assert_eq!(results.len(), 1, "overdraft transfer should be rejected");
    assert!(
        matches!(results[0].result, tb::CreateTransferResult::ExceedsCredits),
        "unexpected result {:?}",
        results[0].result
    );
}

#[tokio::test]
async fn source_account_funds_user_and_goes_negative() {
    let c = client().await;
    let pool = pg().await;
    let tb = tb_client();
    let symbol = create_ledger(&c, 2).await;
    let (user_account, ledger) = create_active_account(&c, &symbol).await;
    let source_account = system_account_id(&pool, &symbol, 3).await;

    let results = tb
        .create_transfers(&[tb::Transfer {
            id: tb::id(),
            debit_account_id: source_account,
            credit_account_id: user_account,
            amount: 100,
            ledger,
            code: 1,
            ..Default::default()
        }])
        .await
        .expect("send transfer");
    assert!(
        results.is_empty(),
        "deposit rejected: {:?}",
        results[0].result
    );

    let accounts = tb
        .lookup_accounts(&[source_account, user_account])
        .await
        .expect("lookup accounts");
    let source = accounts
        .iter()
        .find(|a| a.id == source_account)
        .expect("source account");
    let user = accounts
        .iter()
        .find(|a| a.id == user_account)
        .expect("user account");
    assert_eq!((source.debits_posted, source.credits_posted), (100, 0));
    assert_eq!((user.debits_posted, user.credits_posted), (0, 100));

    let pos = expect_status(
        c.get(format!(
            "{}/accounts/{}/position",
            base(),
            Uuid::from_u128(user_account)
        ))
        .send()
        .await
        .unwrap(),
        200,
    )
    .await;
    assert_eq!(pos["net_posted"], "1.00");
}

// --- deposits, transfers, close / reopen ------------------------------------

/// Appends a query string. The values used in these tests (numbers, symbols,
/// timestamps and uuids) never need percent-encoding.
fn with_query(url: String, query: &[(&str, &str)]) -> String {
    if query.is_empty() {
        return url;
    }
    let pairs: Vec<String> = query.iter().map(|(k, v)| format!("{k}={v}")).collect();
    format!("{url}?{}", pairs.join("&"))
}

fn account_url(account: u128, suffix: &str) -> String {
    format!("{}/accounts/{}{suffix}", base(), Uuid::from_u128(account))
}

async fn post_deposit(
    c: &reqwest::Client,
    account: u128,
    key: Uuid,
    amount: &str,
) -> reqwest::Response {
    c.post(account_url(account, "/deposit"))
        .json(&json!({ "idempotency_key": key, "amount": amount }))
        .send()
        .await
        .expect("send deposit")
}

/// A fresh 2-decimal ledger with one active user account on it.
async fn funded_ledger_account(c: &reqwest::Client) -> (String, u128) {
    let symbol = create_ledger(c, 2).await;
    let (account, _) = create_active_account(c, &symbol).await;
    (symbol, account)
}

#[tokio::test]
async fn deposit_credits_account_and_shows_in_position() {
    let c = client().await;
    let (_, account) = funded_ledger_account(&c).await;

    let body = expect_status(
        post_deposit(&c, account, Uuid::new_v4(), "12.34").await,
        201,
    )
    .await;
    assert_eq!(body["kind"], "deposit");
    assert_eq!(body["direction"], "in");
    assert_eq!(body["amount"], "12.34");

    let pos = expect_status(
        c.get(account_url(account, "/position"))
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert_eq!(pos["net_posted"], "12.34");
    assert_eq!(pos["credits_posted"], "12.34");
}

#[tokio::test]
async fn deposit_retry_with_same_key_returns_200_and_credits_once() {
    let c = client().await;
    let (_, account) = funded_ledger_account(&c).await;
    let key = Uuid::new_v4();

    let first = expect_status(post_deposit(&c, account, key, "5.00").await, 201).await;
    let retry = expect_status(post_deposit(&c, account, key, "5.00").await, 200).await;
    assert_eq!(first["transfer_id"], retry["transfer_id"]);

    let pos = expect_status(
        c.get(account_url(account, "/position"))
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert_eq!(pos["net_posted"], "5.00");
}

#[tokio::test]
async fn deposit_with_reused_key_and_different_amount_returns_409() {
    let c = client().await;
    let (_, account) = funded_ledger_account(&c).await;
    let key = Uuid::new_v4();

    expect_status(post_deposit(&c, account, key, "5.00").await, 201).await;
    expect_status(post_deposit(&c, account, key, "6.00").await, 409).await;
}

#[tokio::test]
async fn deposit_with_invalid_key_or_amount_returns_400() {
    let c = client().await;
    let (_, account) = funded_ledger_account(&c).await;

    expect_status(post_deposit(&c, account, Uuid::nil(), "1.00").await, 400).await;
    for amount in ["0", "-1.00", "1.234"] {
        expect_status(post_deposit(&c, account, Uuid::new_v4(), amount).await, 400).await;
    }
}

#[tokio::test]
async fn deposit_missing_amount_returns_422() {
    let c = client().await;
    let (_, account) = funded_ledger_account(&c).await;
    let res = c
        .post(account_url(account, "/deposit"))
        .json(&json!({ "idempotency_key": Uuid::new_v4() }))
        .send()
        .await
        .unwrap();
    expect_status(res, 422).await;
}

#[tokio::test]
async fn deposit_into_unknown_account_returns_404() {
    let c = client().await;
    let res = post_deposit(&c, Uuid::new_v4().as_u128(), Uuid::new_v4(), "1.00").await;
    expect_status(res, 404).await;
}

#[tokio::test]
async fn deposit_into_system_account_returns_403() {
    let c = client().await;
    let pool = pg().await;
    let symbol = create_ledger(&c, 2).await;
    let source = system_account_id(&pool, &symbol, 3).await;
    expect_status(post_deposit(&c, source, Uuid::new_v4(), "1.00").await, 403).await;
}

#[tokio::test]
async fn deposit_into_disabled_ledger_returns_400() {
    let c = client().await;
    let (symbol, account) = funded_ledger_account(&c).await;
    set_ledger_enabled(&c, &symbol, false).await;
    expect_status(post_deposit(&c, account, Uuid::new_v4(), "1.00").await, 400).await;
}

#[tokio::test]
async fn transfers_of_fresh_account_are_empty() {
    let c = client().await;
    let (_, account) = funded_ledger_account(&c).await;
    let body = expect_status(
        c.get(account_url(account, "/transfers"))
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert_eq!(body["items"], json!([]));
    assert!(body["next_cursor"].is_null());
}

#[tokio::test]
async fn transfers_list_deposits_newest_first() {
    let c = client().await;
    let (_, account) = funded_ledger_account(&c).await;
    expect_status(post_deposit(&c, account, Uuid::new_v4(), "1.00").await, 201).await;
    expect_status(post_deposit(&c, account, Uuid::new_v4(), "2.00").await, 201).await;

    let body = expect_status(
        c.get(account_url(account, "/transfers"))
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    let items = body["items"].as_array().expect("items");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["amount"], "2.00");
    assert_eq!(items[1]["amount"], "1.00");
    for item in items {
        assert_eq!(item["kind"], "deposit");
        assert_eq!(item["direction"], "in");
    }
    assert!(body["next_cursor"].is_null());
}

#[tokio::test]
async fn transfers_paginate_with_cursor() {
    let c = client().await;
    let (_, account) = funded_ledger_account(&c).await;
    for amount in ["1.00", "2.00", "3.00"] {
        expect_status(post_deposit(&c, account, Uuid::new_v4(), amount).await, 201).await;
    }

    let page1 = expect_status(
        c.get(with_query(
            account_url(account, "/transfers"),
            &[("limit", "2")],
        ))
        .send()
        .await
        .unwrap(),
        200,
    )
    .await;
    assert_eq!(page1["items"].as_array().unwrap().len(), 2);
    assert_eq!(page1["items"][0]["amount"], "3.00");
    let cursor = page1["next_cursor"]
        .as_str()
        .expect("next_cursor")
        .to_string();

    let page2 = expect_status(
        c.get(with_query(
            account_url(account, "/transfers"),
            &[("limit", "2"), ("cursor", cursor.as_str())],
        ))
        .send()
        .await
        .unwrap(),
        200,
    )
    .await;
    assert_eq!(page2["items"].as_array().unwrap().len(), 1);
    assert_eq!(page2["items"][0]["amount"], "1.00");
    assert!(page2["next_cursor"].is_null());
}

#[tokio::test]
async fn transfers_reject_bad_limit_cursor_and_unknown_account() {
    let c = client().await;
    let (_, account) = funded_ledger_account(&c).await;

    let res = c
        .get(with_query(
            account_url(account, "/transfers"),
            &[("limit", "0")],
        ))
        .send()
        .await
        .unwrap();
    expect_status(res, 400).await;

    let res = c
        .get(with_query(
            account_url(account, "/transfers"),
            &[("cursor", "not-a-number")],
        ))
        .send()
        .await
        .unwrap();
    expect_status(res, 400).await;

    let res = c
        .get(account_url(Uuid::new_v4().as_u128(), "/transfers"))
        .send()
        .await
        .unwrap();
    expect_status(res, 404).await;
}

/// POSTs `/accounts/{id}/{action}` as the account's owner (a made-up user when the account does
/// not exist).
async fn post_account_action(account: u128, action: &str) -> reqwest::Response {
    let owner: Option<Uuid> =
        sqlx::query_scalar("SELECT account_user_id FROM accounts WHERE account_id = $1")
            .bind(Uuid::from_u128(account))
            .fetch_optional(&pg().await)
            .await
            .expect("look up account owner");
    let owner = owner.unwrap_or_else(Uuid::new_v4).to_string();
    user_client(&owner)
        .await
        .post(account_url(account, &format!("/{action}")))
        .send()
        .await
        .expect("send account action")
}

#[tokio::test]
async fn close_account_blocks_deposits_until_reopened() {
    let c = client().await;
    let tb = tb_client();
    let (_, account) = funded_ledger_account(&c).await;

    expect_status(post_account_action(account, "close").await, 204).await;
    let found = tb
        .lookup_accounts(&[account])
        .await
        .expect("lookup account");
    assert!(
        found[0].flags.contains(tb::AccountFlags::Closed),
        "account should be closed in tigerbeetle"
    );
    expect_status(post_deposit(&c, account, Uuid::new_v4(), "1.00").await, 409).await;

    expect_status(post_account_action(account, "reopen").await, 204).await;
    let found = tb
        .lookup_accounts(&[account])
        .await
        .expect("lookup account");
    assert!(!found[0].flags.contains(tb::AccountFlags::Closed));
    expect_status(post_deposit(&c, account, Uuid::new_v4(), "1.00").await, 201).await;
}

#[tokio::test]
async fn close_and_reopen_are_idempotent() {
    let c = client().await;
    let (_, account) = funded_ledger_account(&c).await;

    // reopening an account that is already open is a no-op
    expect_status(post_account_action(account, "reopen").await, 204).await;
    expect_status(post_account_action(account, "close").await, 204).await;
    expect_status(post_account_action(account, "close").await, 204).await;
    expect_status(post_account_action(account, "reopen").await, 204).await;
    expect_status(post_account_action(account, "reopen").await, 204).await;
}

#[tokio::test]
async fn close_and_reopen_unknown_account_return_404() {
    let unknown = Uuid::new_v4().as_u128();
    expect_status(post_account_action(unknown, "close").await, 404).await;
    expect_status(post_account_action(unknown, "reopen").await, 404).await;
}

#[tokio::test]
async fn close_and_reopen_system_account_return_403() {
    let c = client().await;
    let pool = pg().await;
    let symbol = create_ledger(&c, 2).await;
    let fee = system_account_id(&pool, &symbol, 2).await;
    expect_status(post_account_action(fee, "close").await, 403).await;
    expect_status(post_account_action(fee, "reopen").await, 403).await;
}

// --- markets, orders, trades, ticker -------------------------------------------
//
// The engine can't create markets, orders or trades through the API yet, so
// only the paths reachable without them are covered here. Add tests that place
// orders once the engine has endpoints.

async fn get_json(c: &reqwest::Client, path: &str, query: &[(&str, &str)], want: u16) -> Value {
    let res = c
        .get(with_query(format!("{}{path}", base()), query))
        .send()
        .await
        .expect("send get");
    expect_status(res, want).await
}

#[tokio::test]
async fn list_markets_returns_an_array() {
    let c = client().await;
    let body = get_json(&c, "/markets", &[], 200).await;
    assert!(body.is_array());
}

#[tokio::test]
async fn unknown_market_returns_404_on_every_market_route() {
    let c = client().await;
    for suffix in ["", "/orders", "/trades", "/ticker"] {
        get_json(&c, &format!("/markets/NOPE-NOPE{suffix}"), &[], 404).await;
    }
}

#[tokio::test]
async fn fetch_order_unknown_and_malformed() {
    let c = client().await;
    get_json(&c, &format!("/orders/{}", Uuid::new_v4()), &[], 404).await;
    get_json(&c, "/orders/not-a-uuid", &[], 400).await;
}

#[tokio::test]
async fn order_trades_of_unknown_order_returns_404() {
    let c = client().await;
    get_json(&c, &format!("/orders/{}/trades", Uuid::new_v4()), &[], 404).await;
}

#[tokio::test]
async fn user_without_orders_gets_an_empty_page() {
    let c = client().await;
    let user_id = create_user().await;
    let page = get_json(&c, &format!("/users/{user_id}/orders"), &[], 200).await;
    assert_eq!(page["items"], json!([]));
    assert!(page["next_cursor"].is_null());
}

#[tokio::test]
async fn user_orders_validate_inputs() {
    let c = client().await;
    let user_id = create_user().await;
    let path = format!("/users/{user_id}/orders");

    get_json(&c, &path, &[("limit", "0")], 400).await;
    get_json(&c, &path, &[("status", "bogus")], 400).await;
    get_json(&c, &path, &[("cursor", "no-underscore")], 400).await;
    get_json(&c, &path, &[("market", "NOPE-NOPE")], 404).await;
    get_json(&c, &format!("/users/{}/orders", Uuid::new_v4()), &[], 404).await;
    get_json(&c, "/users/not-a-uuid/orders", &[], 400).await;
}

fn redis_url() -> String {
    std::env::var("REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1:6379".to_string())
}

#[tokio::test]
async fn redis_is_reachable_and_roundtrips_values() {
    let client = redis::Client::open(redis_url()).expect("parse REDIS_URL");
    let mut conn = redis::aio::ConnectionManager::new(client)
        .await
        .expect("connect to redis");

    let pong: String = redis::cmd("PING")
        .query_async(&mut conn)
        .await
        .expect("PING");
    assert_eq!(pong, "PONG");

    let key = unique("it:redis");
    let _: () = redis::cmd("SET")
        .arg(&key)
        .arg("hello")
        .arg("EX")
        .arg(60)
        .query_async(&mut conn)
        .await
        .expect("SET");
    let got: Option<String> = redis::cmd("GET")
        .arg(&key)
        .query_async(&mut conn)
        .await
        .expect("GET");
    assert_eq!(got.as_deref(), Some("hello"));
    let _: i64 = redis::cmd("DEL")
        .arg(&key)
        .query_async(&mut conn)
        .await
        .expect("DEL");
}

/// Creates a market directly in Postgres and returns its symbol.
async fn seed_market_row(pool: &PgPool) -> String {
    let tag = Uuid::new_v4().simple().to_string()[..10].to_uppercase();
    let mut ledgers = Vec::new();
    for side in ["B", "Q"] {
        ledgers.push(
            sqlx::query_scalar::<_, i32>(
                "INSERT INTO ledgers (symbol, name, decimals) VALUES ($1, $1, 2) RETURNING ledger_id",
            )
            .bind(format!("{side}{tag}"))
            .fetch_one(pool)
            .await
            .unwrap(),
        );
    }
    let user = Uuid::new_v4();
    sqlx::query("INSERT INTO users (user_id, user_name) VALUES ($1, 'ws-fees')")
        .bind(user)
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
    .bind(user)
    .execute(pool)
    .await
    .unwrap();
    let symbol = format!("M{tag}");
    sqlx::query(
        "INSERT INTO markets (symbol, base_ledger_id, quote_ledger_id, price_decimals, \
         fee_account_id, min_base_quantity, min_quote_quantity, maker_fee_bps, taker_fee_bps) \
         VALUES ($1, $2, $3, 2, $4, 1, 1, 10, 30)",
    )
    .bind(&symbol)
    .bind(ledgers[0])
    .bind(ledgers[1])
    .bind(fee_account)
    .execute(pool)
    .await
    .unwrap();
    symbol
}

fn upgrade(req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    req.header("Connection", "Upgrade")
        .header("Upgrade", "websocket")
        .header("Sec-WebSocket-Version", "13")
        .header("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ==")
}

#[tokio::test]
async fn ws_unknown_market_is_404() {
    let url = format!("{}/markets/{}/ws", base(), unique("nope"));
    let res = upgrade(client().await.get(url)).send().await.unwrap();
    expect_status(res, 404).await;
}

#[tokio::test]
async fn ws_known_market_gets_its_trades_and_not_other_markets() {
    use futures_util::StreamExt;
    let pool = pg().await;
    let (mine, other) = (seed_market_row(&pool).await, seed_market_row(&pool).await);
    let url = format!("{}/markets/{mine}/ws", base().replacen("http", "ws", 1));
    let (mut ws, _) = tokio_tungstenite::connect_async(url).await.unwrap();

    let announce = |market: &str, price: &str| {
        let payload = format!(r#"{{"type":"trade","market":"{market}","price":"{price}"}}"#);
        let pool = pool.clone();
        async move {
            sqlx::query("SELECT pg_notify('trades', $1)")
                .bind(payload)
                .execute(&pool)
                .await
                .unwrap();
        }
    };
    for _ in 0..50 {
        announce(&other, "1.00").await;
        announce(&mine, "2.00").await;
        if let Ok(Some(Ok(frame))) =
            tokio::time::timeout(Duration::from_millis(200), ws.next()).await
        {
            let text = frame.into_text().unwrap();
            let json: Value = serde_json::from_str(text.as_str()).unwrap();
            assert_eq!(json["market"], mine.as_str());
            assert_eq!(json["price"], "2.00");
            return;
        }
    }
    panic!("no trade reached the WebSocket");
}

// --- welcome bonus ----------------------------------------------------------

async fn posted_balance(c: &reqwest::Client, account_id: &str) -> Value {
    let pos = expect_status(
        c.get(format!("{}/accounts/{account_id}/position", base()))
            .send()
            .await
            .expect("send fetch position"),
        200,
    )
    .await;
    pos["net_posted"].clone()
}

#[tokio::test]
async fn first_eur_account_gets_500_once() {
    let c = client().await;
    let user_id = create_user().await;

    let (_, body) = create_account(&user_id, "EUR").await;
    let first = body["account_id"].as_str().expect("account_id").to_string();
    wait_for_active(&c, &first).await;
    assert_eq!(posted_balance(&c, &first).await, "500.00");

    let (_, body) = create_account(&user_id, "EUR").await;
    let second = body["account_id"].as_str().expect("account_id").to_string();
    wait_for_active(&c, &second).await;
    assert_eq!(posted_balance(&c, &second).await, "0.00");
    assert_eq!(posted_balance(&c, &first).await, "500.00");
}

#[tokio::test]
async fn relay_activated_eur_account_gets_the_bonus() {
    let c = client().await;
    let pool = pg().await;
    let user_id = Uuid::parse_str(&create_user().await).expect("user id");
    let account_id = Uuid::from_u128(tb::id());

    // the rows `create_account` leaves behind when it can't reach TigerBeetle
    let mut tx = pool.begin().await.expect("begin");
    let ledger_id: i32 = sqlx::query_scalar(
        "INSERT INTO accounts (account_id, account_name, account_ledger_id, account_code_type, account_user_id) \
         SELECT $1, 'relay only', ledger_id, 1, $2 FROM ledgers WHERE symbol = 'EUR' \
         RETURNING account_ledger_id",
    )
    .bind(account_id)
    .bind(user_id)
    .fetch_one(&mut *tx)
    .await
    .expect("insert account");
    sqlx::query(
        "INSERT INTO tb_outbox(aggregate_id, ledger, code, user_id) VALUES ($1, $2, 1, $3)",
    )
    .bind(account_id)
    .bind(ledger_id)
    .bind(user_id)
    .execute(&mut *tx)
    .await
    .expect("insert outbox row");
    tx.commit().await.expect("commit");

    let account_id = account_id.to_string();
    wait_for_active(&c, &account_id).await;
    assert_eq!(posted_balance(&c, &account_id).await, "500.00");
}

// --- daily rewards ----------------------------------------------------------

async fn read_json(c: &reqwest::Client, path: &str) -> Value {
    let res = c
        .get(format!("{}{path}", base()))
        .send()
        .await
        .expect("send");
    expect_status(res, 200).await
}

async fn status_of(req: reqwest::RequestBuilder) -> u16 {
    req.send().await.expect("send").status().as_u16()
}

/// Days 1 and 2 of the streak. Every test sets the same values, as the table is shared.
async fn configure_daily_rewards() {
    let admin = client().await;
    for (day, amount) in [(1, "5"), (2, "10")] {
        let res = admin
            .put(format!("{}/daily-rewards/{day}", base()))
            .json(&json!({ "asset": "EUR", "amount": amount }))
            .send()
            .await
            .expect("send set daily reward");
        expect_status(res, 200).await;
    }
}

/// A user with an active EUR account (which holds the 500 welcome bonus).
async fn eur_player() -> (String, String) {
    let user_id = create_user().await;
    let (_, body) = create_account(&user_id, "EUR").await;
    let account = body["account_id"].as_str().expect("account_id").to_string();
    wait_for_active(&client().await, &account).await;
    (user_id, account)
}

fn claim_daily(c: &reqwest::Client, user_id: &str) -> reqwest::RequestBuilder {
    c.post(format!("{}/users/{user_id}/daily-reward/claim", base()))
}

#[tokio::test]
async fn daily_reward_config_is_admin_only_and_validated() {
    configure_daily_rewards().await;
    let admin = client().await;
    let player = user_client(&create_user().await).await;
    let put = |c: &reqwest::Client, day: i32, asset: &str, amount: &str| {
        c.put(format!("{}/daily-rewards/{day}", base()))
            .json(&json!({ "asset": asset, "amount": amount }))
    };

    assert_eq!(status_of(put(&player, 1, "EUR", "5")).await, 403);
    assert_eq!(status_of(put(&admin, 3, "EUR", "0")).await, 400);
    assert_eq!(status_of(put(&admin, 3, "EUR", "0.001")).await, 400);
    assert_eq!(status_of(put(&admin, 8, "EUR", "5")).await, 400);
    assert_eq!(status_of(put(&admin, 0, "EUR", "5")).await, 400);
    assert_eq!(status_of(put(&admin, 3, "NOPE", "5")).await, 404);

    let days = read_json(&player, "/daily-rewards").await;
    let first = days
        .as_array()
        .expect("array")
        .iter()
        .find(|d| d["day"] == 1)
        .expect("day 1");
    assert_eq!(first["asset"], "EUR");
    assert_eq!(first["amount"], "5.00");
}

#[tokio::test]
async fn daily_reward_is_claimed_once() {
    configure_daily_rewards().await;
    let (user_id, account) = eur_player().await;
    let c = user_client(&user_id).await;
    let path = format!("/users/{user_id}/daily-reward");

    let before = read_json(&c, &path).await;
    assert_eq!(before["day"], 1);
    assert_eq!(before["claimable"], true);

    let paid = expect_status(claim_daily(&c, &user_id).send().await.unwrap(), 201).await;
    assert_eq!(paid["amount"], "5.00");
    assert_eq!(posted_balance(&c, &account).await, "505.00");
    assert_eq!(status_of(claim_daily(&c, &user_id)).await, 409);
    assert_eq!(posted_balance(&c, &account).await, "505.00");

    let after = read_json(&c, &path).await;
    assert_eq!(after["claimable"], false);
    assert_eq!(after["claimed_today"], true);

    let history = read_json(&c, &format!("/accounts/{account}/transfers")).await;
    assert_eq!(history["items"][0]["kind"], "reward");

    // nobody claims for someone else
    assert_eq!(status_of(claim_daily(&client().await, &user_id)).await, 403);
}

#[tokio::test]
async fn parallel_daily_claims_pay_once() {
    configure_daily_rewards().await;
    let (user_id, account) = eur_player().await;
    let c = user_client(&user_id).await;

    let (a, b, d) = tokio::join!(
        status_of(claim_daily(&c, &user_id)),
        status_of(claim_daily(&c, &user_id)),
        status_of(claim_daily(&c, &user_id)),
    );
    let mut got = [a, b, d];
    got.sort();
    assert_eq!(got, [201, 409, 409]);
    assert_eq!(posted_balance(&c, &account).await, "505.00");
}

#[tokio::test]
async fn daily_reward_needs_an_open_wallet() {
    configure_daily_rewards().await;
    let nobody = create_user().await;
    let c = user_client(&nobody).await;
    assert_eq!(status_of(claim_daily(&c, &nobody)).await, 409);
    let status = read_json(&c, &format!("/users/{nobody}/daily-reward")).await;
    assert_eq!(status["needs_wallet"], true);
    assert_eq!(status["claimable"], false);

    let (user_id, account) = eur_player().await;
    let c = user_client(&user_id).await;
    let close = c.post(format!("{}/accounts/{account}/close", base()));
    assert_eq!(status_of(close).await, 204);
    assert_eq!(status_of(claim_daily(&c, &user_id)).await, 409);
    let reopen = c.post(format!("{}/accounts/{account}/reopen", base()));
    assert_eq!(status_of(reopen).await, 204);
    assert_eq!(status_of(claim_daily(&c, &user_id)).await, 201);
}

#[tokio::test]
async fn daily_streak_advances_and_resets() {
    configure_daily_rewards().await;
    let (user_id, account) = eur_player().await;
    let c = user_client(&user_id).await;
    let pool = pg().await;
    let age_claims = async |days: i32| {
        sqlx::query("UPDATE daily_claims SET claim_date = claim_date - $2 WHERE user_id = $1")
            .bind(Uuid::parse_str(&user_id).unwrap())
            .bind(days)
            .execute(&pool)
            .await
            .expect("age claims");
    };

    assert_eq!(status_of(claim_daily(&c, &user_id)).await, 201);
    age_claims(1).await;
    let second = expect_status(claim_daily(&c, &user_id).send().await.unwrap(), 201).await;
    assert_eq!(second["day"], 2);
    assert_eq!(posted_balance(&c, &account).await, "515.00");

    // a day missed
    age_claims(2).await;
    let status = read_json(&c, &format!("/users/{user_id}/daily-reward")).await;
    assert_eq!(status["day"], 1);
}

/// Many requests at once must not leave the server waiting on its own database connections.
#[tokio::test]
async fn many_daily_requests_at_once_are_all_answered() {
    configure_daily_rewards().await;
    let (user_id, account) = eur_player().await;
    let c = user_client(&user_id).await;

    let mut reads = tokio::task::JoinSet::new();
    for _ in 0..40 {
        let url = format!("{}/users/{user_id}/daily-reward", base());
        reads.spawn(status_of(c.get(url)));
    }
    assert!(reads.join_all().await.iter().all(|s| *s == 200));

    let mut claims = tokio::task::JoinSet::new();
    for _ in 0..40 {
        claims.spawn(status_of(claim_daily(&c, &user_id)));
    }
    let got = claims.join_all().await;
    assert_eq!(got.iter().filter(|s| **s == 201).count(), 1, "{got:?}");
    assert_eq!(got.iter().filter(|s| **s == 409).count(), 39, "{got:?}");
    assert_eq!(posted_balance(&c, &account).await, "505.00");
}

// --- quests -----------------------------------------------------------------

async fn quest_board(c: &reqwest::Client, user_id: &str) -> Value {
    read_json(c, &format!("/users/{user_id}/quests")).await
}

fn claim_quest(c: &reqwest::Client, user_id: &str, quest_id: &str) -> reqwest::RequestBuilder {
    c.post(format!(
        "{}/users/{user_id}/quests/{quest_id}/claim",
        base()
    ))
}

#[tokio::test]
async fn new_player_gets_the_wallet_quest_and_is_paid_once() {
    let user_id = create_user().await;
    let c = user_client(&user_id).await;

    let board = quest_board(&c, &user_id).await;
    let quest = &board["current"];
    assert_eq!(quest["title"], "Open a wallet for an asset you don't have");
    assert_eq!(quest["reward_eur"], "2");
    assert_eq!(quest["completed"], false);
    let id = quest["quest_id"].as_str().expect("quest_id").to_string();
    assert_eq!(status_of(claim_quest(&c, &user_id, &id)).await, 409);

    let (_, body) = create_account(&user_id, "EUR").await;
    let account = body["account_id"].as_str().expect("account_id").to_string();
    wait_for_active(&c, &account).await;
    let board = quest_board(&c, &user_id).await;
    assert_eq!(board["current"]["completed"], true);
    assert_eq!(board["claimable"][0]["quest_id"], id.as_str());

    let (a, b) = tokio::join!(
        status_of(claim_quest(&c, &user_id, &id)),
        status_of(claim_quest(&c, &user_id, &id)),
    );
    let mut got = [a, b];
    got.sort();
    assert_eq!(got, [201, 409]);
    assert_eq!(posted_balance(&c, &account).await, "502.00");
    let board = quest_board(&c, &user_id).await;
    assert_eq!(board["current"]["claimed"], true);
    assert_eq!(board["claimable"].as_array().expect("array").len(), 0);
}

#[tokio::test]
async fn quest_is_replaced_after_five_minutes() {
    let user_id = create_user().await;
    let c = user_client(&user_id).await;
    let first = quest_board(&c, &user_id).await["current"]["quest_id"].clone();
    assert_eq!(
        quest_board(&c, &user_id).await["current"]["quest_id"],
        first
    );

    sqlx::query(
        "UPDATE quests SET assigned_at = assigned_at - interval '6 minutes' WHERE user_id = $1",
    )
    .bind(Uuid::parse_str(&user_id).unwrap())
    .execute(&pg().await)
    .await
    .expect("age quest");
    let second = quest_board(&c, &user_id).await["current"]["quest_id"].clone();
    assert_ne!(first, second);

    // someone else's quest can't be claimed, and admins don't read quests
    let other = create_user().await;
    let o = user_client(&other).await;
    let claim = claim_quest(&o, &other, first.as_str().expect("id"));
    assert_eq!(status_of(claim).await, 404);
    let admin = client().await;
    let read = admin.get(format!("{}/users/{user_id}/quests", base()));
    assert_eq!(status_of(read).await, 403);
}

#[tokio::test]
async fn unanswered_orders_complete_nothing() {
    let (user_id, eur_account) = eur_player().await;
    let c = user_client(&user_id).await;
    let pool = pg().await;
    let user = Uuid::parse_str(&user_id).unwrap();
    let id = quest_board(&c, &user_id).await["current"]["quest_id"]
        .as_str()
        .expect("quest_id")
        .to_string();
    sqlx::query("UPDATE quests SET quest_key = 'place_buy' WHERE user_id = $1")
        .bind(user)
        .execute(&pool)
        .await
        .expect("force quest");

    // a EUR market for a new asset, straight into Postgres
    let admin = client().await;
    let symbol = create_ledger(&admin, 2).await;
    let (_, body) = create_account(&user_id, &symbol).await;
    let base_account = body["account_id"].as_str().expect("account_id").to_string();
    wait_for_active(&c, &base_account).await;
    let market: i32 = sqlx::query_scalar(
        "INSERT INTO markets (symbol, base_ledger_id, quote_ledger_id, price_decimals, \
         fee_account_id, min_base_quantity, min_quote_quantity, maker_fee_bps, taker_fee_bps) \
         SELECT $1 || '-EUR', b.ledger_id, q.ledger_id, 2, f.account_id, 1, 1, 10, 30 \
         FROM ledgers b, ledgers q \
         JOIN accounts f ON f.account_ledger_id = q.ledger_id AND f.account_code_type = 2 \
         WHERE b.symbol = $1 AND q.symbol = 'EUR' RETURNING market_id",
    )
    .bind(&symbol)
    .fetch_one(&pool)
    .await
    .expect("insert market");
    let order: Uuid = sqlx::query_scalar(
        "INSERT INTO orders (order_id, idempotency_key, command_id, user_id, market_id, \
         base_account_id, quote_account_id, side, order_type, time_in_force, base_quantity, \
         limit_price, maker_fee_bps, taker_fee_bps, reserved_amount, submission) \
         VALUES (gen_random_uuid(), gen_random_uuid(), gen_random_uuid(), $1, $2, $3, $4, 1, 1, 1, \
         100, 100, 10, 30, 100, 'accepted') RETURNING order_id",
    )
    .bind(user)
    .bind(market)
    .bind(Uuid::parse_str(&base_account).unwrap())
    .bind(Uuid::parse_str(&eur_account).unwrap())
    .fetch_one(&pool)
    .await
    .expect("insert order");

    assert_eq!(
        quest_board(&c, &user_id).await["current"]["completed"],
        false
    );
    assert_eq!(status_of(claim_quest(&c, &user_id, &id)).await, 409);

    // filled amounts are read in cents: 19.99 EUR is not 20
    let filled = async |key: &str, cents: i32| {
        sqlx::query("UPDATE quests SET quest_key = $2 WHERE user_id = $1")
            .bind(user)
            .bind(key)
            .execute(&pool)
            .await
            .expect("force quest");
        sqlx::query("UPDATE orders SET status = 3, filled_quote_quantity = $2 WHERE order_id = $1")
            .bind(order)
            .bind(cents)
            .execute(&pool)
            .await
            .expect("engine answers");
    };
    filled("buy_20", 1999).await;
    assert_eq!(status_of(claim_quest(&c, &user_id, &id)).await, 409);
    filled("buy_20", 2000).await;
    // claiming checks progress itself, without reading the board first
    assert_eq!(status_of(claim_quest(&c, &user_id, &id)).await, 201);
}
