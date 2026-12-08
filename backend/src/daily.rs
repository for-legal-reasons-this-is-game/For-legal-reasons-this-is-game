//! The daily reward: a 7-day streak, one claim per UTC day. Admins set what each day pays.

use axum::{
    extract::{Json, Path, State},
    http::StatusCode,
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use ts_rs::TS;
use uuid::Uuid;

use crate::{
    auth::{
        extract::AdminUser,
        policy::{AuthUser, check_user_path},
    },
    domain::{Ledger, to_decimal},
    payout::{self, Payment},
    v1::{AppState, fetch_ledger_by_symbol, to_units},
};

#[derive(Serialize, TS)]
#[ts(export)]
pub struct DailyReward {
    day: i16,
    asset: String,
    #[ts(type = "string")]
    amount: Decimal,
}

#[derive(Deserialize, TS)]
#[ts(export)]
pub struct DailyRewardPayload {
    asset: String,
    #[ts(type = "string")]
    amount: Decimal,
}

#[derive(Serialize, TS)]
#[ts(export)]
pub struct DailyStatus {
    /// The day of the streak that today is.
    day: i16,
    /// `None` when admins haven't set this day.
    asset: Option<String>,
    #[ts(type = "string | null")]
    amount: Option<Decimal>,
    claimable: bool,
    claimed_today: bool,
    /// The user has no open account of the asset to be paid into.
    needs_wallet: bool,
    /// When the next UTC day starts.
    next_claim_at: String,
}

#[derive(sqlx::FromRow)]
struct ClaimRow {
    claim_date: String,
    streak_day: i16,
    ledger_id: i32,
    amount: String,
    account_id: Uuid,
    transfer_id: Uuid,
    paid: bool,
}

/// Today's streak day, from the last earlier claim as `(days ago, its streak day)`.
fn streak_day(last: Option<(i32, i16)>) -> i16 {
    match last {
        Some((1, day)) => day % 7 + 1,
        _ => 1,
    }
}

fn internal<E>(_: E) -> StatusCode {
    StatusCode::INTERNAL_SERVER_ERROR
}

fn units(text: &str) -> Result<u128, StatusCode> {
    text.parse().map_err(internal)
}

fn reward_of(day: i16, ledger: &Ledger, amount: u128) -> Result<DailyReward, StatusCode> {
    Ok(DailyReward {
        day,
        asset: ledger.symbol.clone(),
        amount: to_decimal(i128::try_from(amount).map_err(internal)?, ledger.decimals)?,
    })
}

/// Takes the caller's connection: holding one while asking the pool for another can use up the
/// pool and stall every request.
async fn ledger(conn: &mut PgConnection, ledger_id: i32) -> Result<Ledger, StatusCode> {
    sqlx::query_as::<_, Ledger>(
        "SELECT ledger_id, symbol, name, decimals, enabled FROM ledgers WHERE ledger_id = $1",
    )
    .bind(ledger_id)
    .fetch_one(conn)
    .await
    .map_err(internal)
}

/// `(ledger, amount)` set for a day, if any.
async fn configured(conn: &mut PgConnection, day: i16) -> Result<Option<(i32, u128)>, StatusCode> {
    sqlx::query_as::<_, (i32, String)>(
        "SELECT ledger_id, amount::text FROM daily_rewards WHERE day = $1",
    )
    .bind(day)
    .fetch_optional(conn)
    .await
    .map_err(internal)?
    .map(|(ledger_id, amount)| Ok((ledger_id, units(&amount)?)))
    .transpose()
}

/// Today (UTC) and the start of tomorrow, read once so a request can't straddle midnight.
async fn clock(conn: &mut PgConnection) -> Result<(String, String), StatusCode> {
    sqlx::query_as::<_, (String, String)>(
        "SELECT d::text, to_char(d + 1, 'YYYY-MM-DD\"T00:00:00Z\"') \
         FROM (SELECT (now() AT TIME ZONE 'UTC')::date AS d) t",
    )
    .fetch_one(conn)
    .await
    .map_err(internal)
}

async fn claim_on(
    conn: &mut PgConnection,
    user_id: Uuid,
    date: &str,
) -> Result<Option<ClaimRow>, StatusCode> {
    sqlx::query_as::<_, ClaimRow>(
        "SELECT claim_date::text, streak_day, ledger_id, amount::text, account_id, transfer_id, \
                paid_at IS NOT NULL AS paid \
         FROM daily_claims WHERE user_id = $1 AND claim_date = $2::date",
    )
    .bind(user_id)
    .bind(date)
    .fetch_optional(conn)
    .await
    .map_err(internal)
}

async fn day_for(conn: &mut PgConnection, user_id: Uuid, today: &str) -> Result<i16, StatusCode> {
    let last = sqlx::query_as::<_, (i32, i16)>(
        "SELECT $2::date - claim_date, streak_day FROM daily_claims \
         WHERE user_id = $1 AND claim_date < $2::date ORDER BY claim_date DESC LIMIT 1",
    )
    .bind(user_id)
    .bind(today)
    .fetch_optional(conn)
    .await
    .map_err(internal)?;
    Ok(streak_day(last))
}

/// Sends a saved claim's money. `Ok(true)` only if the money moved and this call is the one that
/// marked the claim paid.
async fn settle(state: &AppState, user_id: Uuid, claim: &ClaimRow) -> Result<bool, StatusCode> {
    let amount = units(&claim.amount)?;
    let (query, paid) = match payout::pay(
        state,
        claim.transfer_id,
        claim.account_id,
        claim.ledger_id,
        amount,
    )
    .await
    {
        Payment::Paid => (
            "UPDATE daily_claims SET paid_at = now() \
             WHERE user_id = $1 AND transfer_id = $2 AND paid_at IS NULL",
            true,
        ),
        // nothing moved: forget the claim, so the day isn't used up
        Payment::Refused => (
            "DELETE FROM daily_claims WHERE user_id = $1 AND transfer_id = $2 AND paid_at IS NULL",
            false,
        ),
        Payment::Unknown(code) => return Err(code),
    };
    let changed = sqlx::query(query)
        .bind(user_id)
        .bind(claim.transfer_id)
        .execute(&state.pg_connections)
        .await
        .map_err(internal)?
        .rows_affected();
    Ok(paid && changed == 1)
}

/// The configured days of the streak.
pub async fn list_daily_rewards(
    State(state): State<AppState>,
    _who: AuthUser,
) -> Result<Json<Vec<DailyReward>>, StatusCode> {
    let rows = sqlx::query_as::<_, (i16, i32, String)>(
        "SELECT day, ledger_id, amount::text FROM daily_rewards ORDER BY day",
    )
    .fetch_all(&state.pg_connections)
    .await
    .map_err(internal)?;
    let mut conn = state.pg_connections.acquire().await.map_err(internal)?;
    let mut rewards = Vec::with_capacity(rows.len());
    for (day, ledger_id, amount) in rows {
        let ledger = ledger(&mut conn, ledger_id).await?;
        rewards.push(reward_of(day, &ledger, units(&amount)?)?);
    }
    Ok(Json(rewards))
}

/// Sets what a day of the streak pays. Admin only.
pub async fn set_daily_reward(
    State(state): State<AppState>,
    AdminUser(_): AdminUser,
    Path(day): Path<i16>,
    Json(payload): Json<DailyRewardPayload>,
) -> Result<Json<DailyReward>, StatusCode> {
    if !(1..=7).contains(&day) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let ledger = fetch_ledger_by_symbol(&state.pg_connections, &payload.asset)
        .await
        .map_err(internal)?
        .ok_or(StatusCode::NOT_FOUND)?;
    if !ledger.enabled {
        return Err(StatusCode::BAD_REQUEST);
    }
    let amount = to_units(payload.amount, ledger.decimals as u32)?;
    // read back as a Decimal, which holds less than the column does
    let reward = reward_of(day, &ledger, amount).map_err(|_| StatusCode::BAD_REQUEST)?;
    sqlx::query(
        "INSERT INTO daily_rewards (day, ledger_id, amount) VALUES ($1, $2, $3::numeric) \
         ON CONFLICT (day) DO UPDATE SET ledger_id = EXCLUDED.ledger_id, amount = EXCLUDED.amount",
    )
    .bind(day)
    .bind(ledger.ledger_id)
    .bind(amount.to_string())
    .execute(&state.pg_connections)
    .await
    .map_err(internal)?;
    Ok(Json(reward))
}

/// What the user can claim today.
pub async fn fetch_daily_status(
    State(state): State<AppState>,
    who: AuthUser,
    Path(user_id): Path<Uuid>,
) -> Result<Json<DailyStatus>, StatusCode> {
    check_user_path(&who, user_id, true)?;
    let mut conn = state.pg_connections.acquire().await.map_err(internal)?;
    let (today, next_claim_at) = clock(&mut conn).await?;
    let claim = claim_on(&mut conn, user_id, &today).await?;
    let (day, reward) = match &claim {
        Some(c) => (c.streak_day, Some((c.ledger_id, units(&c.amount)?))),
        None => {
            let day = day_for(&mut conn, user_id, &today).await?;
            (day, configured(&mut conn, day).await?)
        }
    };
    let claimed_today = claim.as_ref().is_some_and(|c| c.paid);

    let mut status = DailyStatus {
        day,
        asset: None,
        amount: None,
        // a claim that was saved but not paid can be tried again
        claimable: claim.as_ref().is_some_and(|c| !c.paid),
        claimed_today,
        needs_wallet: false,
        next_claim_at,
    };
    if let Some((ledger_id, amount)) = reward {
        let ledger = ledger(&mut conn, ledger_id).await?;
        let shown = reward_of(day, &ledger, amount)?;
        status.asset = Some(shown.asset);
        status.amount = Some(shown.amount);
        if claim.is_none() {
            let wallet = payout::wallet(&state, &mut conn, user_id, ledger_id).await?;
            status.needs_wallet = wallet.is_none();
            status.claimable = ledger.enabled && wallet.is_some();
        }
    }
    Ok(Json(status))
}

/// Pays today's reward. 409 if it was already claimed, or can't be paid right now.
pub async fn claim_daily_reward(
    State(state): State<AppState>,
    who: AuthUser,
    Path(user_id): Path<Uuid>,
) -> Result<(StatusCode, Json<DailyReward>), StatusCode> {
    check_user_path(&who, user_id, true)?;
    let mut conn = state.pg_connections.acquire().await.map_err(internal)?;
    let (today, _) = clock(&mut conn).await?;

    // claims from earlier days that never got an answer
    let unpaid = sqlx::query_as::<_, ClaimRow>(
        "SELECT claim_date::text, streak_day, ledger_id, amount::text, account_id, transfer_id, \
                FALSE AS paid \
         FROM daily_claims WHERE user_id = $1 AND claim_date < $2::date AND paid_at IS NULL",
    )
    .bind(user_id)
    .bind(&today)
    .fetch_all(&mut *conn)
    .await
    .map_err(internal)?;
    // settle() takes its own connections
    drop(conn);
    for claim in &unpaid {
        println!(
            "REWARD: resending the claim of user {user_id} from {}",
            claim.claim_date
        );
        settle(&state, user_id, claim).await?;
    }

    let mut conn = state.pg_connections.acquire().await.map_err(internal)?;
    if claim_on(&mut conn, user_id, &today).await?.is_none() {
        let day = day_for(&mut conn, user_id, &today).await?;
        let (ledger_id, amount) = configured(&mut conn, day)
            .await?
            .ok_or(StatusCode::CONFLICT)?;
        if !ledger(&mut conn, ledger_id).await?.enabled {
            return Err(StatusCode::CONFLICT);
        }
        let account = payout::wallet(&state, &mut conn, user_id, ledger_id)
            .await?
            .ok_or(StatusCode::CONFLICT)?;
        // requests at the same moment: one row wins, and they all pay that one
        sqlx::query(
            "INSERT INTO daily_claims \
             (user_id, claim_date, streak_day, ledger_id, amount, account_id, transfer_id) \
             VALUES ($1, $2::date, $3, $4, $5::numeric, $6, $7) \
             ON CONFLICT (user_id, claim_date) DO NOTHING",
        )
        .bind(user_id)
        .bind(&today)
        .bind(day)
        .bind(ledger_id)
        .bind(amount.to_string())
        .bind(account)
        .bind(Uuid::from_u128(cn_tigerbeetle::id()))
        .execute(&mut *conn)
        .await
        .map_err(internal)?;
    }

    let claim = claim_on(&mut conn, user_id, &today)
        .await?
        .ok_or(StatusCode::CONFLICT)?;
    drop(conn);
    if claim.paid || !settle(&state, user_id, &claim).await? {
        return Err(StatusCode::CONFLICT);
    }
    let mut conn = state.pg_connections.acquire().await.map_err(internal)?;
    let ledger = ledger(&mut conn, claim.ledger_id).await?;
    let reward = reward_of(claim.streak_day, &ledger, units(&claim.amount)?)?;
    Ok((StatusCode::CREATED, Json(reward)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_streak_grows_wraps_and_resets() {
        assert_eq!(streak_day(None), 1);
        assert_eq!(streak_day(Some((1, 1))), 2);
        assert_eq!(streak_day(Some((1, 7))), 1);
        assert_eq!(streak_day(Some((2, 4))), 1);
    }
}
