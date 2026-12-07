//! Every user gets 500 EUR, once.
//!
//! The transfer's id is the user's id, and TigerBeetle never takes an id twice. So paying again,
//! for a retry or for another EUR account, does nothing.

use cn_tigerbeetle::{self as tb, CreateTransferResult};
use tokio::time::{Duration, timeout};
use uuid::Uuid;

use crate::{
    domain::{AccountCodeType, TransferCodeType},
    v1::AppState,
};

const BONUS_EUR: u128 = 500;

/// Pays the bonus into a user account that TigerBeetle already has, if it is a EUR one.
///
/// Returns whether the account may be marked active. On `false` it must stay pending, so that the
/// [relay](crate::relay::relay_loop) tries again.
pub async fn pay(state: &AppState, account_id: Uuid, ledger_id: i32, user_id: Uuid) -> bool {
    // no row means this isn't the EUR ledger
    let found = sqlx::query_as::<_, (i16, Uuid)>(
        "SELECT l.decimals, a.account_id FROM ledgers l \
         JOIN accounts a ON a.account_ledger_id = l.ledger_id AND a.account_code_type = $2 \
         WHERE l.ledger_id = $1 AND l.symbol = 'EUR'",
    )
    .bind(ledger_id)
    .bind(AccountCodeType::Source)
    .fetch_optional(&state.pg_connections)
    .await;
    let (decimals, source_id) = match found {
        Ok(Some(row)) => row,
        Ok(None) => return true,
        Err(e) => {
            println!("BONUS: couldn't look up the EUR ledger: {e}");
            return false;
        }
    };

    let transfer = tb::Transfer {
        id: user_id.as_u128(),
        debit_account_id: source_id.as_u128(),
        credit_account_id: account_id.as_u128(),
        amount: BONUS_EUR * 10u128.pow(decimals as u32),
        ledger: ledger_id as u32,
        code: TransferCodeType::ProvisioningFromSource as u16,
        ..Default::default()
    };
    match timeout(
        Duration::from_secs(2),
        state.tb_client.create_transfers(&[transfer]),
    )
    .await
    {
        Ok(Ok(results)) => {
            let result = results.first().map(|r| &r.result);
            // TigerBeetle will never accept this id again, so waiting would leave the account
            // pending forever
            if matches!(result, Some(CreateTransferResult::IdAlreadyFailed)) {
                println!("BONUS: user {user_id} can't be paid, their transfer id already failed");
            }
            if !settled(result) {
                println!("BONUS: tigerbeetle refused the bonus of user {user_id}: {result:?}");
            }
            settled(result)
        }
        Ok(Err(e)) => {
            println!("BONUS: connection to tigerbeetle failed: {e}");
            false
        }
        Err(_) => {
            println!("BONUS: tigerbeetle timed out");
            false
        }
    }
}

/// Whether TigerBeetle's answer means there is nothing left to pay.
fn settled(result: Option<&CreateTransferResult>) -> bool {
    use CreateTransferResult as R;
    matches!(
        result,
        None | Some(
            R::Ok
                | R::Exists
                | R::ExistsWithDifferentFlags
                | R::ExistsWithDifferentPendingId
                | R::ExistsWithDifferentTimeout
                | R::ExistsWithDifferentDebitAccountId
                | R::ExistsWithDifferentCreditAccountId
                | R::ExistsWithDifferentAmount
                | R::ExistsWithDifferentUserData128
                | R::ExistsWithDifferentUserData64
                | R::ExistsWithDifferentUserData32
                | R::ExistsWithDifferentLedger
                | R::ExistsWithDifferentCode
                | R::IdAlreadyFailed
        )
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use CreateTransferResult as R;

    #[test]
    fn paid_or_already_paid_is_settled() {
        assert!(settled(None));
        for result in [
            R::Ok,
            R::Exists,
            R::ExistsWithDifferentCreditAccountId,
            R::ExistsWithDifferentAmount,
            R::IdAlreadyFailed,
        ] {
            assert!(settled(Some(&result)), "{result:?}");
        }
    }

    #[test]
    fn a_missing_account_is_not_settled() {
        for result in [R::DebitAccountNotFound, R::CreditAccountNotFound] {
            assert!(!settled(Some(&result)), "{result:?}");
        }
    }
}
