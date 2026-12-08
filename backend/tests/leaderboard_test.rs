//! The leaderboard against a real Postgres and TigerBeetle. Needs the same throwaway stack as
//! `order_test.rs`. `compute` is called directly, so the cache never makes it stale.

mod common;

use backend::leaderboard::compute;
use backend::service::EngineClient;
use cn_tigerbeetle as tb;
use sqlx::PgPool;
use std::sync::Arc;
use uuid::Uuid;

use common::stack::{app, pool, tb_client, tb_create, tb_move, unique_symbol};

// --- helpers ------------------------------------------------------------------

async fn user(pool: &PgPool, name: &str, is_house: bool) -> Uuid {
    sqlx::query_scalar("INSERT INTO users (user_name, is_house) VALUES ($1, $2) RETURNING user_id")
        .bind(name)
        .bind(is_house)
        .fetch_one(pool)
        .await
        .expect("insert user")
}

async fn account_row(pool: &PgPool, user: Uuid, ledger: i32, status: &str) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO accounts (account_id, account_name, account_ledger_id, account_code_type, \
         account_user_id, account_status) VALUES ($1, 'w', $2, 1, $3, $4::account_status)",
    )
    .bind(id)
    .bind(ledger)
    .bind(user)
    .bind(status)
    .execute(pool)
    .await
    .expect("insert account");
    id
}

/// A TigerBeetle account that may go negative, used as the money source of a ledger.
async fn source(c: &tb::Client, ledger: i32) -> u128 {
    let id = tb::id();
    let account = tb::Account {
        id,
        ledger: ledger as u32,
        code: 3,
        ..Default::default()
    };
    tb_create(c, account).await;
    id
}

/// A TigerBeetle account with `units` in it.
async fn funded(c: &tb::Client, id: u128, ledger: i32, source: u128, units: u128) {
    let account = tb::Account {
        id,
        ledger: ledger as u32,
        code: 1,
        ..Default::default()
    };
    tb_create(c, account).await;
    tb_move(c, source, id, units, ledger as u32).await;
}

/// An active wallet in Postgres and TigerBeetle.
async fn wallet(
    pool: &PgPool,
    c: &tb::Client,
    user: Uuid,
    ledger: i32,
    source: u128,
    units: u128,
) -> Uuid {
    let id = account_row(pool, user, ledger, "active").await;
    funded(c, id.as_u128(), ledger, source, units).await;
    id
}

async fn order(
    pool: &PgPool,
    user: Uuid,
    market: i32,
    (base, quote): (Uuid, Uuid),
    side: i16,
    status: i16,
) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO orders (order_id, idempotency_key, command_id, user_id, market_id, \
         base_account_id, quote_account_id, side, order_type, time_in_force, base_quantity, \
         limit_price, maker_fee_bps, taker_fee_bps, reserved_amount, submission, status) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 1, 1, 1, 1, 0, 0, 1, 'accepted', $9)",
    )
    .bind(id)
    .bind(Uuid::new_v4())
    .bind(Uuid::new_v4())
    .bind(user)
    .bind(market)
    .bind(base)
    .bind(quote)
    .bind(side)
    .bind(status)
    .execute(pool)
    .await
    .expect("insert order");
    id
}

async fn new_ledger(pool: &PgPool) -> i32 {
    sqlx::query_scalar(
        "INSERT INTO ledgers (symbol, name, decimals) VALUES ($1, $1, 4) RETURNING ledger_id",
    )
    .bind(unique_symbol("L"))
    .fetch_one(pool)
    .await
    .expect("insert ledger")
}

// --- compute ------------------------------------------------------------------

#[tokio::test]
async fn compute_counts_wallets_holds_and_prices_and_hides_the_house() {
    let (pool, c) = (pool().await, tb_client());
    let engine = EngineClient::new("http://127.0.0.1:9").expect("engine url");
    let state = app(&pool, &c, engine).await;

    let eur: i32 = sqlx::query_scalar("SELECT ledger_id FROM ledgers WHERE symbol = 'EUR'")
        .fetch_one(&pool)
        .await
        .expect("the EUR ledger");
    let mut conn = pool.acquire().await.expect("connection");
    backend::bootstrap::insert_system_accounts(&mut conn, eur)
        .await
        .expect("system accounts");
    let fee: Uuid = sqlx::query_scalar(
        "SELECT account_id FROM accounts WHERE account_ledger_id = $1 AND account_code_type = 2",
    )
    .bind(eur)
    .fetch_one(&pool)
    .await
    .expect("fee account");

    // X trades against EUR, Y has no market
    let (x, y) = (new_ledger(&pool).await, new_ledger(&pool).await);
    let market: i32 = sqlx::query_scalar(
        "INSERT INTO markets (symbol, base_ledger_id, quote_ledger_id, price_decimals, \
         fee_account_id, status, min_base_quantity, min_quote_quantity, maker_fee_bps, \
         taker_fee_bps) VALUES ($1, $2, $3, 2, $4, 'halted', 1, 1, 0, 0) RETURNING market_id",
    )
    .bind(unique_symbol("M"))
    .bind(x)
    .bind(eur)
    .bind(fee)
    .fetch_one(&pool)
    .await
    .expect("insert market");

    let (eur_source, x_source, y_source) = (
        source(&c, eur).await,
        source(&c, x).await,
        source(&c, y).await,
    );

    let alice = user(&pool, "alice", false).await;
    let alice_eur = wallet(&pool, &c, alice, eur, eur_source, 10_000).await;
    wallet(&pool, &c, alice, eur, eur_source, 100).await;
    let alice_x = wallet(&pool, &c, alice, x, x_source, 20_000).await;
    wallet(&pool, &c, alice, y, y_source, 50_000).await;
    account_row(&pool, alice, eur, "processing").await;

    // two trades, the older one at the higher price
    let accounts = (alice_x, alice_eur);
    for (price, age) in [(9_900i64, "1 day"), (2_000, "0 seconds")] {
        let buy = order(&pool, alice, market, accounts, 1, 3).await;
        let sell = order(&pool, alice, market, accounts, 2, 3).await;
        sqlx::query(
            "INSERT INTO trades (trade_id, market_id, buyer_order_id, seller_order_id, price, \
             base_quantity, quote_quantity, buyer_fee, seller_fee, taker_side, engine_time) \
             VALUES ($1, $2, $3, $4, $5, 1, 1, 0, 0, 1, now() - $6::interval)",
        )
        .bind(Uuid::new_v4())
        .bind(market)
        .bind(buy)
        .bind(sell)
        .bind(price)
        .bind(age)
        .execute(&pool)
        .await
        .expect("insert trade");
    }

    // an open buy holds 30.00 EUR, a stop sell waiting for its trigger holds 1 X
    let buy = order(&pool, alice, market, accounts, 1, 1).await;
    funded(&c, buy.as_u128(), eur, eur_source, 3_000).await;
    let sell = order(&pool, alice, market, accounts, 2, 6).await;
    funded(&c, sell.as_u128(), x, x_source, 10_000).await;

    let bob = user(&pool, "bob", false).await;
    let carol = user(&pool, "carol", true).await;
    wallet(&pool, &c, carol, eur, eur_source, 100_000).await;
    // more accounts than fit in one TigerBeetle request
    let dave = user(&pool, "dave", false).await;
    for _ in 0..260 {
        wallet(&pool, &c, dave, eur, eur_source, 1).await;
    }

    let board = compute(&state).await.expect("compute");
    let total = |id| {
        board
            .iter()
            .find(|e| e.user_id == id)
            .map(|e| e.total_eur.to_string())
    };
    // 100 + 1 + 2 X at 20 + 30 held + 1 held X at 20
    assert_eq!(total(alice).as_deref(), Some("191.00"));
    assert_eq!(total(bob).as_deref(), Some("0.00"));
    assert_eq!(total(carol), None);
    assert_eq!(total(dave).as_deref(), Some("2.60"));
    assert!(board.iter().all(|e| e.user_name != "system"));

    // the cached board is reused, not computed again
    let first = state.leaderboard.board(&state).await.expect("board");
    let second = state.leaderboard.board(&state).await.expect("board");
    assert!(Arc::ptr_eq(&first, &second));
}
