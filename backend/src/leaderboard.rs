//! The leaderboard: players ranked by what everything they own is worth in EUR.

use axum::{
    extract::{Json, State},
    http::StatusCode,
};
use rust_decimal::{Decimal, RoundingStrategy};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;
use tokio::time::timeout;
use ts_rs::TS;
use uuid::Uuid;

use crate::{
    auth::policy::AuthUser,
    domain::{AccountCodeType, to_decimal},
    v1::{AppState, fetch_ledger_by_symbol},
};

/// How many rows everyone sees.
const TOP: usize = 100;
/// How long a computed board is reused.
const FRESH_FOR: Duration = Duration::from_secs(10);
/// How many accounts go in one TigerBeetle lookup. With `--development` a request and its answer
/// are limited to 32 KiB, and an account is 128 bytes.
const MAX_ACCOUNTS_PER_LOOKUP: usize = 250;
const TB_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Serialize, TS, Clone, Debug)]
#[ts(export)]
pub struct LeaderboardEntry {
    pub rank: u32,
    pub user_id: Uuid,
    pub user_name: String,
    #[ts(type = "string")]
    pub total_eur: Decimal,
}

#[derive(Serialize, TS, Clone, Debug)]
#[ts(export)]
pub struct Leaderboard {
    pub entries: Vec<LeaderboardEntry>,
    /// The caller's own row. `None` for the house, and for a player newer than the cached board.
    pub me: Option<LeaderboardEntry>,
}

/// What `units` of an asset with `decimals` are worth at `price` per whole one. Whatever does not
/// fit is `Decimal::MAX`, so one absurdly rich player cannot break the board.
pub fn value(units: u128, decimals: i16, price: Decimal) -> Decimal {
    i128::try_from(units)
        .ok()
        .and_then(|u| Decimal::try_from_i128_with_scale(u, decimals as u32).ok())
        .and_then(|amount| amount.checked_mul(price))
        .unwrap_or(Decimal::MAX)
}

/// Richest first, from `(user_id, user_name, total)`. Totals are rounded down to EUR's decimals
/// first, so two that print the same are a tie, which the name and then the id settle.
pub fn rank(players: Vec<(Uuid, String, Decimal)>, eur_decimals: u32) -> Vec<LeaderboardEntry> {
    let mut players: Vec<_> = players
        .into_iter()
        .map(|(user_id, user_name, total)| {
            let mut total = total.round_dp_with_strategy(eur_decimals, RoundingStrategy::ToZero);
            total.rescale(eur_decimals);
            (user_id, user_name, total)
        })
        .collect();
    players.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| (&a.1, a.0).cmp(&(&b.1, b.0))));
    players
        .into_iter()
        .zip(1..)
        .map(|((user_id, user_name, total_eur), rank)| LeaderboardEntry {
            rank,
            user_id,
            user_name,
            total_eur,
        })
        .collect()
}

/// What one caller sees of the full board.
pub fn view(board: &[LeaderboardEntry], caller: Uuid) -> Leaderboard {
    Leaderboard {
        entries: board.iter().take(TOP).cloned().collect(),
        me: board.iter().find(|e| e.user_id == caller).cloned(),
    }
}

fn internal<E>(_: E) -> StatusCode {
    StatusCode::INTERNAL_SERVER_ERROR
}

/// What each of these TigerBeetle accounts holds. Ids TigerBeetle does not have are left out.
async fn balances(state: &AppState, ids: &[u128]) -> Result<HashMap<u128, u128>, StatusCode> {
    let mut found = HashMap::with_capacity(ids.len());
    for chunk in ids.chunks(MAX_ACCOUNTS_PER_LOOKUP) {
        let accounts = timeout(TB_TIMEOUT, state.tb_client.lookup_accounts(chunk))
            .await
            .map_err(|_| StatusCode::GATEWAY_TIMEOUT)?
            .map_err(|_| StatusCode::BAD_GATEWAY)?;
        found.extend(
            accounts
                .iter()
                .map(|a| (a.id, a.credits_posted.saturating_sub(a.debits_posted))),
        );
    }
    Ok(found)
}

/// Ranks every player, from what is in Postgres and TigerBeetle right now.
///
/// A player owns what is in their wallets and in the hold accounts of their open orders. EUR counts
/// as it is, any other asset at the last trade of its market against EUR, and nothing without one.
pub async fn compute(state: &AppState) -> Result<Vec<LeaderboardEntry>, StatusCode> {
    let pool = &state.pg_connections;
    let eur = fetch_ledger_by_symbol(pool, "EUR")
        .await
        .map_err(internal)?
        .ok_or(StatusCode::INTERNAL_SERVER_ERROR)?;

    let players = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT user_id, user_name FROM users WHERE NOT is_system AND NOT is_house",
    )
    .fetch_all(pool)
    .await
    .map_err(internal)?;

    // (TigerBeetle account, owner, ledger): the wallets, then the hold accounts of open orders,
    // whose id is the order's. A buy (side 1) holds the quote asset, a sell the base one.
    let owned = sqlx::query_as::<_, (Uuid, Uuid, i32)>(
        "SELECT account_id, account_user_id, account_ledger_id FROM accounts \
         WHERE account_code_type = $1 AND account_status = 'active' \
         UNION ALL \
         SELECT o.order_id, o.user_id, a.account_ledger_id FROM orders o \
         JOIN accounts a ON a.account_id = \
             CASE WHEN o.side = 1 THEN o.quote_account_id ELSE o.base_account_id END \
         WHERE o.submission <> 'rejected' AND (o.status IS NULL OR o.status IN (1, 2, 6))",
    )
    .bind(AccountCodeType::User)
    .fetch_all(pool)
    .await
    .map_err(internal)?;

    // the last trade of every market quoted in EUR
    let mut prices: HashMap<i32, Decimal> = HashMap::new();
    let last_trades = sqlx::query_as::<_, (i32, i16, Decimal)>(
        "SELECT m.base_ledger_id, m.price_decimals, t.price FROM markets m \
         JOIN LATERAL (SELECT price FROM trades WHERE market_id = m.market_id \
                       ORDER BY engine_time DESC, trade_id DESC LIMIT 1) t ON TRUE \
         WHERE m.quote_ledger_id = $1",
    )
    .bind(eur.ledger_id)
    .fetch_all(pool)
    .await
    .map_err(internal)?;
    for (ledger_id, price_decimals, price) in last_trades {
        let price = i128::try_from(price).map_err(internal)?;
        prices.insert(ledger_id, to_decimal(price, price_decimals)?);
    }
    prices.insert(eur.ledger_id, Decimal::ONE);

    let decimals: HashMap<i32, i16> =
        sqlx::query_as::<_, (i32, i16)>("SELECT ledger_id, decimals FROM ledgers")
            .fetch_all(pool)
            .await
            .map_err(internal)?
            .into_iter()
            .collect();

    let mut totals: HashMap<Uuid, Decimal> =
        players.iter().map(|(id, _)| (*id, Decimal::ZERO)).collect();
    // only what a player owns and has a price needs looking up
    let counted: Vec<_> = owned
        .into_iter()
        .filter(|(_, owner, ledger)| totals.contains_key(owner) && prices.contains_key(ledger))
        .collect();
    let ids: Vec<u128> = counted.iter().map(|(id, _, _)| id.as_u128()).collect();
    let balances = balances(state, &ids).await?;
    for (id, owner, ledger) in counted {
        let (Some(units), Some(total)) = (balances.get(&id.as_u128()), totals.get_mut(&owner))
        else {
            continue;
        };
        let worth = value(*units, decimals[&ledger], prices[&ledger]);
        *total = total.checked_add(worth).unwrap_or(Decimal::MAX);
    }

    let players = players
        .into_iter()
        .map(|(id, name)| (id, name, totals[&id]))
        .collect();
    Ok(rank(players, eur.decimals as u32))
}

/// A computed board and when it was made.
type Computed = (Instant, Arc<Vec<LeaderboardEntry>>);

/// The last computed board, shared by all requests.
#[derive(Clone, Default)]
pub struct Cache(Arc<Mutex<Option<Computed>>>);

impl Cache {
    /// The board, computed again once it is [`FRESH_FOR`] old. The lock is held meanwhile, so
    /// requests that arrive together compute it once. A failure caches nothing.
    pub async fn board(&self, state: &AppState) -> Result<Arc<Vec<LeaderboardEntry>>, StatusCode> {
        let mut cached = self.0.lock().await;
        if let Some((at, board)) = cached.as_ref()
            && at.elapsed() < FRESH_FOR
        {
            return Ok(board.clone());
        }
        let board = Arc::new(compute(state).await?);
        *cached = Some((Instant::now(), board.clone()));
        Ok(board)
    }
}

/// The richest players, and where the caller stands.
pub async fn fetch_leaderboard(
    State(state): State<AppState>,
    who: AuthUser,
) -> Result<Json<Leaderboard>, StatusCode> {
    let board = state.leaderboard.board(&state).await?;
    Ok(Json(view(&board, who.user_id)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_scales_by_decimals_and_saturates() {
        assert_eq!(
            value(150_000_000, 8, Decimal::from(40_000)),
            Decimal::from(60_000)
        );
        assert_eq!(value(u128::MAX, 0, Decimal::ONE), Decimal::MAX);
        assert_eq!(
            value(10u128.pow(20), 0, Decimal::from(10u64.pow(12))),
            Decimal::MAX
        );
    }

    #[test]
    fn rank_orders_by_total_then_name_then_id_and_rounds_down() {
        let [a, b, c, d] = [1, 2, 3, 4].map(Uuid::from_u128);
        let board = rank(
            vec![
                (d, "zed".into(), Decimal::new(5, 0)),
                (c, "amy".into(), Decimal::new(5, 0)),
                (b, "amy".into(), Decimal::new(5, 0)),
                (a, "low".into(), Decimal::new(9999, 3)), // 9.999
            ],
            2,
        );
        let ids: Vec<_> = board.iter().map(|e| e.user_id).collect();
        assert_eq!(ids, [a, b, c, d]);
        let ranks: Vec<_> = board.iter().map(|e| e.rank).collect();
        assert_eq!(ranks, [1, 2, 3, 4]);
        assert_eq!(board[0].total_eur.to_string(), "9.99");
        assert_eq!(board[1].total_eur.to_string(), "5.00");
    }

    #[test]
    fn view_gives_the_top_100_and_the_callers_row() {
        let players = (1..=150u64)
            .map(|i| {
                let id = Uuid::from_u128(i.into());
                (id, format!("p{i}"), Decimal::from(1000 - i))
            })
            .collect();
        let board = rank(players, 2);
        let shown = view(&board, Uuid::from_u128(140));
        assert_eq!(shown.entries.len(), 100);
        assert_eq!(shown.me.unwrap().rank, 140);
        assert!(view(&board, Uuid::from_u128(999)).me.is_none());
    }
}
