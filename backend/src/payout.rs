//! Paying a reward: finding the wallet it goes to, and moving the money exactly once.

use axum::http::StatusCode;
use cn_tigerbeetle::{self as tb, CreateTransferResult};
use sqlx::PgConnection;
use tokio::time::{Duration, timeout};
use uuid::Uuid;

use crate::{
    domain::{AccountCodeType, TransferCodeType},
    v1::AppState,
};

const TB_TIMEOUT: Duration = Duration::from_secs(2);

/// What became of a transfer.
pub enum Payment {
    /// The money has moved, now or on an earlier try.
    Paid,
    /// TigerBeetle said no. It remembers that, so the next try needs a new transfer id.
    Refused,
    /// No answer. Sending the same transfer again is safe.
    Unknown(StatusCode),
}

/// The user's active accounts that aren't closed, oldest first, with their balances.
pub async fn open_wallets(
    state: &AppState,
    conn: &mut PgConnection,
    user_id: Uuid,
) -> Result<Vec<tb::Account>, StatusCode> {
    let ids: Vec<u128> = sqlx::query_scalar::<_, Uuid>(
        "SELECT account_id FROM accounts \
         WHERE account_user_id = $1 AND account_code_type = $2 AND account_status = 'active' \
         ORDER BY created_at, account_id",
    )
    .bind(user_id)
    .bind(AccountCodeType::User)
    .fetch_all(conn)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .into_iter()
    .map(|id| id.as_u128())
    .collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let found = timeout(TB_TIMEOUT, state.tb_client.lookup_accounts(&ids))
        .await
        .map_err(|_| StatusCode::GATEWAY_TIMEOUT)?
        .map_err(|_| StatusCode::BAD_GATEWAY)?;
    Ok(ids
        .iter()
        .filter_map(|id| found.iter().find(|a| a.id == *id))
        .filter(|a| !a.flags.contains(tb::AccountFlags::Closed))
        .copied()
        .collect())
}

/// The account a reward in this asset is paid into: the oldest open one.
pub async fn wallet(
    state: &AppState,
    conn: &mut PgConnection,
    user_id: Uuid,
    ledger_id: i32,
) -> Result<Option<Uuid>, StatusCode> {
    Ok(open_wallets(state, conn, user_id)
        .await?
        .iter()
        .find(|a| a.ledger == ledger_id as u32)
        .map(|a| Uuid::from_u128(a.id)))
}

/// Moves `amount` from the ledger's source account to `account_id`.
pub async fn pay(
    state: &AppState,
    transfer_id: Uuid,
    account_id: Uuid,
    ledger_id: i32,
    amount: u128,
) -> Payment {
    let source = sqlx::query_scalar::<_, Uuid>(
        "SELECT account_id FROM accounts WHERE account_ledger_id = $1 AND account_code_type = $2",
    )
    .bind(ledger_id)
    .bind(AccountCodeType::Source)
    .fetch_one(&state.pg_connections)
    .await;
    let Ok(source) = source else {
        return Payment::Unknown(StatusCode::INTERNAL_SERVER_ERROR);
    };
    let transfer = tb::Transfer {
        id: transfer_id.as_u128(),
        debit_account_id: source.as_u128(),
        credit_account_id: account_id.as_u128(),
        amount,
        ledger: ledger_id as u32,
        code: TransferCodeType::Reward as u16,
        ..Default::default()
    };
    match timeout(TB_TIMEOUT, state.tb_client.create_transfers(&[transfer])).await {
        Ok(Ok(results)) => match results.first().map(|r| &r.result) {
            None | Some(CreateTransferResult::Ok | CreateTransferResult::Exists) => Payment::Paid,
            Some(other) => {
                println!("REWARD: tigerbeetle refused transfer {transfer_id}: {other:?}");
                Payment::Refused
            }
        },
        Ok(Err(e)) => {
            println!("REWARD: connection to tigerbeetle failed: {e}");
            Payment::Unknown(StatusCode::BAD_GATEWAY)
        }
        Err(_) => Payment::Unknown(StatusCode::GATEWAY_TIMEOUT),
    }
}
