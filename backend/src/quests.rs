//! A new quest every 5 minutes. Nothing runs in the background: reading the quests hands one out
//! and checks what the user has done.

use axum::{
    extract::{Json, Path, State},
    http::StatusCode,
};
use rust_decimal::Decimal;
use serde::Serialize;
use sqlx::PgConnection;
use ts_rs::TS;
use uuid::Uuid;

use crate::{
    auth::policy::{AuthUser, check_user_path},
    domain::{CancelReason, MarketStatus, OrderStatus, Side, to_decimal},
    payout::{self, Payment},
    quest_rules::{self, MarketView, OrderFact, PlayerView, QUESTS},
    v1::AppState,
};

#[derive(Serialize, TS)]
#[ts(export)]
pub struct UserQuest {
    quest_id: Uuid,
    title: String,
    reward_eur: String,
    assigned_at: String,
    /// Only what is done before this counts.
    expires_at: String,
    completed: bool,
    claimed: bool,
}

#[derive(Serialize, TS)]
#[ts(export)]
pub struct QuestBoard {
    /// `None` when there is nothing the user could do right now.
    current: Option<UserQuest>,
    /// Finished and not yet claimed, newest first.
    claimable: Vec<UserQuest>,
    next_quest_at: Option<String>,
}

#[derive(sqlx::FromRow)]
struct QuestRow {
    quest_id: Uuid,
    quest_key: String,
    reward_eur: i16,
    assigned_at: String,
    expires_at: String,
    fresh: bool,
    completed: bool,
    claimed: bool,
}

impl From<&QuestRow> for UserQuest {
    fn from(row: &QuestRow) -> Self {
        UserQuest {
            quest_id: row.quest_id,
            title: quest_rules::find(&row.quest_key)
                .map_or(row.quest_key.as_str(), |q| q.title)
                .to_string(),
            reward_eur: row.reward_eur.to_string(),
            assigned_at: row.assigned_at.clone(),
            expires_at: row.expires_at.clone(),
            completed: row.completed,
            claimed: row.claimed,
        }
    }
}

fn internal<E>(_: E) -> StatusCode {
    StatusCode::INTERNAL_SERVER_ERROR
}

fn decimal(text: &str, decimals: i16) -> Result<Decimal, StatusCode> {
    to_decimal(text.parse::<i128>().map_err(internal)?, decimals)
}

/// Makes reads and claims of one user take turns, so two reads can't both hand out a quest.
async fn lock_user(conn: &mut PgConnection, user_id: Uuid) -> Result<(), StatusCode> {
    sqlx::query("SELECT 1 FROM users WHERE user_id = $1 FOR NO KEY UPDATE")
        .bind(user_id)
        .fetch_optional(conn)
        .await
        .map_err(internal)?
        .map(|_| ())
        .ok_or(StatusCode::NOT_FOUND)
}

/// The user's quests, newest first: the latest one, and those waiting to be claimed.
async fn load_quests(conn: &mut PgConnection, user_id: Uuid) -> Result<Vec<QuestRow>, StatusCode> {
    sqlx::query_as::<_, QuestRow>(
        "SELECT quest_id, quest_key, reward_eur, \
                to_char(assigned_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS assigned_at, \
                to_char((assigned_at + interval '5 minutes') AT TIME ZONE 'UTC', \
                        'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS expires_at, \
                assigned_at > now() - interval '5 minutes' AS fresh, \
                completed_at IS NOT NULL AS completed, paid_at IS NOT NULL AS claimed \
         FROM quests q \
         WHERE user_id = $1 AND ( \
             (completed_at IS NOT NULL AND paid_at IS NULL) \
             OR quest_id = (SELECT quest_id FROM quests WHERE user_id = $1 \
                            ORDER BY assigned_at DESC LIMIT 1)) \
         ORDER BY q.assigned_at DESC LIMIT 50",
    )
    .bind(user_id)
    .fetch_all(conn)
    .await
    .map_err(internal)
}

#[derive(sqlx::FromRow)]
struct FactRow {
    base: String,
    side: Side,
    status: OrderStatus,
    cancel_reason: Option<i16>,
    filled_quote: String,
    quote_decimals: i16,
}

/// Looks at what the user did during the quest's 5 minutes, and marks it completed if that was
/// enough. Gives whether it is done.
async fn check_progress(
    conn: &mut PgConnection,
    quest_id: Uuid,
    key: &str,
) -> Result<bool, StatusCode> {
    // only orders the engine answered (status set): some order kinds are accepted and then
    // silently dropped
    let rows = sqlx::query_as::<_, FactRow>(
        "SELECT b.symbol AS base, o.side, o.status, o.cancel_reason, \
                o.filled_quote_quantity::text AS filled_quote, e.decimals AS quote_decimals \
         FROM quests t \
         JOIN orders o ON o.user_id = t.user_id AND o.created_at >= t.assigned_at \
              AND o.created_at < t.assigned_at + interval '5 minutes' \
         JOIN markets m ON m.market_id = o.market_id \
         JOIN ledgers b ON b.ledger_id = m.base_ledger_id \
         JOIN ledgers e ON e.ledger_id = m.quote_ledger_id AND e.symbol = 'EUR' \
         WHERE t.quest_id = $1 AND o.status IS NOT NULL \
               AND o.order_type = 1 AND o.time_in_force = 1 \
         ORDER BY o.created_at, o.order_id",
    )
    .bind(quest_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(internal)?;
    let mut orders = Vec::with_capacity(rows.len());
    for row in rows {
        orders.push(OrderFact {
            filled_eur: decimal(&row.filled_quote, row.quote_decimals)?,
            user_cancelled: row.status == OrderStatus::Cancelled
                && row.cancel_reason == Some(CancelReason::UserRequest as i16),
            base: row.base,
            side: row.side,
            status: row.status,
        });
    }
    // an account for an asset the user had none of before
    let opened_wallet = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS ( \
             SELECT 1 FROM quests t \
             JOIN accounts a ON a.account_user_id = t.user_id AND a.created_at >= t.assigned_at \
                  AND a.created_at < t.assigned_at + interval '5 minutes' \
             WHERE t.quest_id = $1 AND a.account_code_type = 1 AND a.account_status = 'active' \
               AND NOT EXISTS (SELECT 1 FROM accounts e \
                   WHERE e.account_user_id = a.account_user_id \
                     AND e.account_ledger_id = a.account_ledger_id \
                     AND e.created_at < a.created_at))",
    )
    .bind(quest_id)
    .fetch_one(&mut *conn)
    .await
    .map_err(internal)?;

    let done = quest_rules::is_done(key, &orders, opened_wallet);
    if done {
        sqlx::query(
            "UPDATE quests SET completed_at = now() WHERE quest_id = $1 AND completed_at IS NULL",
        )
        .bind(quest_id)
        .execute(conn)
        .await
        .map_err(internal)?;
    }
    Ok(done)
}

#[derive(sqlx::FromRow)]
struct MarketRow {
    market_id: i32,
    base: String,
    base_ledger_id: i32,
    base_decimals: i16,
    price_decimals: i16,
    min_base_quantity: String,
    min_quote_quantity: String,
}

/// What the user has and what is on offer, to pick a quest they can finish.
async fn player_view(
    state: &AppState,
    conn: &mut PgConnection,
    user_id: Uuid,
) -> Result<PlayerView, StatusCode> {
    let (eur_ledger, eur_decimals) = sqlx::query_as::<_, (i32, i16)>(
        "SELECT ledger_id, decimals FROM ledgers WHERE symbol = 'EUR'",
    )
    .fetch_one(&mut *conn)
    .await
    .map_err(internal)?;
    let wallets = payout::open_wallets(state, &mut *conn, user_id).await?;
    // what the oldest open account of an asset can still spend
    let free = |ledger_id: i32| {
        wallets
            .iter()
            .find(|a| a.ledger == ledger_id as u32)
            .map(|a| {
                a.credits_posted
                    .saturating_sub(a.debits_posted)
                    .saturating_sub(a.debits_pending)
            })
    };

    let unopened_asset = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM ledgers l WHERE l.enabled AND NOT EXISTS ( \
             SELECT 1 FROM accounts a \
             WHERE a.account_ledger_id = l.ledger_id AND a.account_user_id = $1))",
    )
    .bind(user_id)
    .fetch_one(&mut *conn)
    .await
    .map_err(internal)?;

    let markets = sqlx::query_as::<_, MarketRow>(
        "SELECT m.market_id, b.symbol AS base, b.ledger_id AS base_ledger_id, \
                b.decimals AS base_decimals, m.price_decimals, \
                m.min_base_quantity::text, m.min_quote_quantity::text \
         FROM markets m \
         JOIN ledgers b ON b.ledger_id = m.base_ledger_id AND b.enabled \
         JOIN ledgers e ON e.ledger_id = m.quote_ledger_id AND e.enabled AND e.symbol = 'EUR' \
         WHERE m.status = $1",
    )
    .bind(MarketStatus::Trading)
    .fetch_all(&mut *conn)
    .await
    .map_err(internal)?;

    // the best price of each side of each market, from other people's resting orders
    let book = sqlx::query_as::<_, (i32, Side, String)>(
        "SELECT market_id, side, \
                (CASE WHEN side = 1 THEN max(limit_price) ELSE min(limit_price) END)::text \
         FROM orders \
         WHERE user_id <> $1 AND submission <> 'rejected' AND status IN (1, 2) \
               AND order_type = 1 AND time_in_force = 1 \
         GROUP BY market_id, side",
    )
    .bind(user_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(internal)?;

    let mut views = Vec::with_capacity(markets.len());
    for market in markets {
        let best = |side: Side| {
            book.iter()
                .find(|(id, s, _)| *id == market.market_id && *s == side)
                .map(|(_, _, price)| decimal(price, market.price_decimals))
                .transpose()
        };
        let (bid, ask) = (best(Side::Buy)?, best(Side::Sell)?);
        let held = to_decimal(
            i128::try_from(free(market.base_ledger_id).unwrap_or(0)).map_err(internal)?,
            market.base_decimals,
        )?;
        let price = bid.or(ask).unwrap_or_default();
        views.push(MarketView {
            base: market.base,
            has_asks: ask.is_some(),
            has_bids: bid.is_some(),
            held_eur: held.checked_mul(price).unwrap_or(Decimal::MAX),
            // the market has a minimum amount of the asset and a minimum value: both apply
            min_order_eur: decimal(&market.min_base_quantity, market.base_decimals)?
                .checked_mul(price)
                .unwrap_or(Decimal::MAX)
                .max(decimal(&market.min_quote_quantity, eur_decimals)?),
        });
    }

    let eur = free(eur_ledger);
    Ok(PlayerView {
        has_eur_wallet: eur.is_some(),
        free_eur: to_decimal(
            i128::try_from(eur.unwrap_or(0)).map_err(internal)?,
            eur_decimals,
        )?,
        unopened_asset,
        markets: views,
    })
}

/// Picks a quest the user can do and saves it. The previous one is only repeated if nothing else
/// fits.
async fn hand_out(
    state: &AppState,
    conn: &mut PgConnection,
    user_id: Uuid,
) -> Result<(), StatusCode> {
    let view = player_view(state, &mut *conn, user_id).await?;
    let previous = sqlx::query_scalar::<_, String>(
        "SELECT quest_key FROM quests WHERE user_id = $1 ORDER BY assigned_at DESC LIMIT 1",
    )
    .bind(user_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(internal)?;
    let mut choices: Vec<_> = QUESTS
        .iter()
        .filter(|q| quest_rules::can_offer(q.key, &view))
        .collect();
    if choices.len() > 1 {
        choices.retain(|q| previous.as_deref() != Some(q.key));
    }
    if choices.is_empty() {
        return Ok(());
    }
    // the low bits of a TigerBeetle id are random
    let quest = choices[(cn_tigerbeetle::id() % choices.len() as u128) as usize];
    sqlx::query(
        "INSERT INTO quests (quest_id, user_id, quest_key, reward_eur) VALUES ($1, $2, $3, $4)",
    )
    .bind(Uuid::from_u128(cn_tigerbeetle::id()))
    .bind(user_id)
    .bind(quest.key)
    .bind(quest.reward_eur as i16)
    .execute(conn)
    .await
    .map_err(internal)?;
    Ok(())
}

/// The user's quests. Hands out a new one if the latest is 5 minutes old.
pub async fn fetch_quests(
    State(state): State<AppState>,
    who: AuthUser,
    Path(user_id): Path<Uuid>,
) -> Result<Json<QuestBoard>, StatusCode> {
    // write access: this changes data, so admins can't do it for someone else
    check_user_path(&who, user_id, true)?;
    let mut tx = state.pg_connections.begin().await.map_err(internal)?;
    lock_user(&mut tx, user_id).await?;

    // the newest three: an order can fill after its quest was replaced
    let unfinished = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT quest_id, quest_key FROM quests \
         WHERE user_id = $1 AND completed_at IS NULL ORDER BY assigned_at DESC LIMIT 3",
    )
    .bind(user_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(internal)?;
    for (quest_id, key) in unfinished {
        check_progress(&mut tx, quest_id, &key).await?;
    }

    let mut rows = load_quests(&mut tx, user_id).await?;
    if !rows.iter().any(|r| r.fresh) {
        hand_out(&state, &mut tx, user_id).await?;
        rows = load_quests(&mut tx, user_id).await?;
    }
    tx.commit().await.map_err(internal)?;

    // newest first, so only the first can be the current one
    let current = rows.first().filter(|r| r.fresh).map(UserQuest::from);
    Ok(Json(QuestBoard {
        next_quest_at: current.as_ref().map(|q| q.expires_at.clone()),
        claimable: rows
            .iter()
            .filter(|r| r.completed && !r.claimed)
            .map(UserQuest::from)
            .collect(),
        current,
    }))
}

#[derive(sqlx::FromRow)]
struct ClaimRow {
    quest_key: String,
    reward_eur: i16,
    completed: bool,
    claimed: bool,
    account_id: Option<Uuid>,
    transfer_id: Option<Uuid>,
}

/// Pays a finished quest into the user's EUR account. 409 if it isn't finished, was already
/// claimed, or there is no open EUR account.
pub async fn claim_quest(
    State(state): State<AppState>,
    who: AuthUser,
    Path((user_id, quest_id)): Path<(Uuid, Uuid)>,
) -> Result<(StatusCode, Json<UserQuest>), StatusCode> {
    check_user_path(&who, user_id, true)?;
    let mut tx = state.pg_connections.begin().await.map_err(internal)?;
    lock_user(&mut tx, user_id).await?;
    let quest = sqlx::query_as::<_, ClaimRow>(
        "SELECT quest_key, reward_eur, completed_at IS NOT NULL AS completed, \
                paid_at IS NOT NULL AS claimed, account_id, transfer_id \
         FROM quests WHERE quest_id = $1 AND user_id = $2",
    )
    .bind(quest_id)
    .bind(user_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(internal)?
    .ok_or(StatusCode::NOT_FOUND)?;
    if quest.claimed {
        return Err(StatusCode::CONFLICT);
    }
    if !quest.completed && !check_progress(&mut tx, quest_id, &quest.quest_key).await? {
        return Err(StatusCode::CONFLICT);
    }

    let (eur_ledger, eur_decimals) = sqlx::query_as::<_, (i32, i16)>(
        "SELECT ledger_id, decimals FROM ledgers WHERE symbol = 'EUR'",
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(internal)?;
    // saved before paying, so a retry sends the very same transfer
    let (account_id, transfer_id) = match (quest.account_id, quest.transfer_id) {
        (Some(account), Some(transfer)) => (account, transfer),
        _ => {
            let account = payout::wallet(&state, &mut tx, user_id, eur_ledger)
                .await?
                .ok_or(StatusCode::CONFLICT)?;
            let transfer = Uuid::from_u128(cn_tigerbeetle::id());
            sqlx::query("UPDATE quests SET account_id = $2, transfer_id = $3 WHERE quest_id = $1")
                .bind(quest_id)
                .bind(account)
                .bind(transfer)
                .execute(&mut *tx)
                .await
                .map_err(internal)?;
            (account, transfer)
        }
    };
    tx.commit().await.map_err(internal)?;

    let amount = quest.reward_eur as u128 * 10u128.pow(eur_decimals as u32);
    match payout::pay(&state, transfer_id, account_id, eur_ledger, amount).await {
        Payment::Paid => {}
        Payment::Refused => {
            sqlx::query(
                "UPDATE quests SET account_id = NULL, transfer_id = NULL \
                 WHERE quest_id = $1 AND transfer_id = $2 AND paid_at IS NULL",
            )
            .bind(quest_id)
            .bind(transfer_id)
            .execute(&state.pg_connections)
            .await
            .map_err(internal)?;
            return Err(StatusCode::CONFLICT);
        }
        Payment::Unknown(code) => return Err(code),
    }
    let marked = sqlx::query(
        "UPDATE quests SET paid_at = now() \
         WHERE quest_id = $1 AND transfer_id = $2 AND paid_at IS NULL",
    )
    .bind(quest_id)
    .bind(transfer_id)
    .execute(&state.pg_connections)
    .await
    .map_err(internal)?
    .rows_affected();
    // another request for the same quest got there first
    if marked == 0 {
        return Err(StatusCode::CONFLICT);
    }
    let mut conn = state.pg_connections.acquire().await.map_err(internal)?;
    let paid = sqlx::query_as::<_, QuestRow>(
        "SELECT quest_id, quest_key, reward_eur, \
                to_char(assigned_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS assigned_at, \
                to_char((assigned_at + interval '5 minutes') AT TIME ZONE 'UTC', \
                        'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS expires_at, \
                assigned_at > now() - interval '5 minutes' AS fresh, \
                TRUE AS completed, TRUE AS claimed \
         FROM quests WHERE quest_id = $1",
    )
    .bind(quest_id)
    .fetch_one(&mut *conn)
    .await
    .map_err(internal)?;
    Ok((StatusCode::CREATED, Json(UserQuest::from(&paid))))
}
