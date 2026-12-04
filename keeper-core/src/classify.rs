//! Classification of charge results.
//!
//! Every attempt to charge a subscription ends in one of four classes, and what
//! the keeper does next depends only on the class: record the charge, retry in
//! the same period, stop trying for this period, or stop charging the
//! subscription altogether.

use num_traits::FromPrimitive;
use solana_instruction_error::InstructionError;
use solana_rpc_client_api::client_error::Error as ClientError;
use solana_transaction_error::TransactionError;
use subscriptions::SubscriptionsError;

/// Custom error codes below this value come from the token program, raised
/// through the Subscriptions program's transfer CPI. The Subscriptions program's
/// own codes start at 100.
const FIRST_PROGRAM_ERROR: u32 = 100;

/// The class of a charge attempt. Stored as text in `charge_outcome.class`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChargeClass {
    /// The period is collected.
    Success,
    /// Worth retrying in the same period.
    Transient,
    /// Will not succeed by retrying now; needs the subscriber or operator to act.
    Hard,
    /// The subscription can no longer be charged.
    Terminal,
}

impl ChargeClass {
    /// The value stored in the database.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Transient => "transient",
            Self::Hard => "hard",
            Self::Terminal => "terminal",
        }
    }
}

/// Classify a failed send or confirmation.
///
/// Errors without a transaction error (connection failures, timeouts, malformed
/// RPC responses) are transient. A timeout while confirming does not mean the
/// transaction failed: it may still land, so a retry must first check the chain.
pub fn classify_client_error(err: &ClientError) -> ChargeClass {
    match err.get_transaction_error() {
        Some(tx_err) => classify_transaction_error(&tx_err),
        None => ChargeClass::Transient,
    }
}

/// Classify the error a charge transaction failed with, whether in preflight
/// simulation or on-chain.
pub fn classify_transaction_error(err: &TransactionError) -> ChargeClass {
    match err {
        TransactionError::InstructionError(_, InstructionError::Custom(code)) => {
            classify_custom_error(*code)
        }
        // Any other instruction failure means the transaction itself is wrong;
        // resending it unchanged will fail the same way.
        TransactionError::InstructionError(..) => ChargeClass::Hard,

        // Network and cluster conditions that clear on their own.
        TransactionError::BlockhashNotFound
        | TransactionError::AlreadyProcessed
        | TransactionError::ClusterMaintenance
        | TransactionError::WouldExceedMaxBlockCostLimit
        | TransactionError::WouldExceedMaxAccountCostLimit
        | TransactionError::WouldExceedAccountDataBlockLimit
        | TransactionError::WouldExceedAccountDataTotalLimit
        | TransactionError::WouldExceedMaxVoteCostLimit
        | TransactionError::TooManyAccountLocks
        | TransactionError::AccountInUse => ChargeClass::Transient,

        // Includes the keeper's own fee payer being missing or out of SOL.
        _ => ChargeClass::Hard,
    }
}

/// Classify a custom error code, from either the Subscriptions program or the
/// token program it calls.
fn classify_custom_error(code: u32) -> ChargeClass {
    // Token program failures on the subscriber's account: insufficient funds,
    // account frozen, approval revoked (owner mismatch), and the like.
    if code < FIRST_PROGRAM_ERROR {
        return ChargeClass::Hard;
    }

    let Some(err) = SubscriptionsError::from_u32(code) else {
        return ChargeClass::Hard;
    };

    match err {
        // The period's full amount has already been pulled.
        SubscriptionsError::AmountExceedsPeriodLimit => ChargeClass::Success,

        // Chargeable later in the same window.
        SubscriptionsError::PeriodNotElapsed | SubscriptionsError::DelegationNotStarted => {
            ChargeClass::Transient
        }

        // The subscription, or the plan behind it, has ended.
        SubscriptionsError::SubscriptionCancelled
        | SubscriptionsError::DelegationExpired
        | SubscriptionsError::PlanExpired
        | SubscriptionsError::PlanClosed
        | SubscriptionsError::PlanSunset
        | SubscriptionsError::StaleSubscriptionAuthority => ChargeClass::Terminal,

        // Everything else is an invalid account, PDA or instruction, or the
        // keeper not being an authorized puller. Retrying the same transaction
        // cannot fix any of them.
        _ => ChargeClass::Hard,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A transaction that failed in its first instruction with `code`.
    fn custom(code: u32) -> TransactionError {
        TransactionError::InstructionError(0, InstructionError::Custom(code))
    }

    fn program(err: SubscriptionsError) -> TransactionError {
        custom(err as u32)
    }

    // SPL Token and Token-2022 share these codes.
    const TOKEN_INSUFFICIENT_FUNDS: u32 = 1;
    const TOKEN_OWNER_MISMATCH: u32 = 4;
    const TOKEN_ACCOUNT_FROZEN: u32 = 17;

    #[test]
    fn already_collected_period_is_success() {
        assert_eq!(
            classify_transaction_error(&program(SubscriptionsError::AmountExceedsPeriodLimit)),
            ChargeClass::Success
        );
    }

    #[test]
    fn subscriber_token_account_problems_are_hard() {
        for code in [
            TOKEN_INSUFFICIENT_FUNDS,
            TOKEN_OWNER_MISMATCH,
            TOKEN_ACCOUNT_FROZEN,
        ] {
            assert_eq!(
                classify_transaction_error(&custom(code)),
                ChargeClass::Hard,
                "token error {code}"
            );
        }
    }

    #[test]
    fn ended_subscriptions_are_terminal() {
        for err in [
            SubscriptionsError::SubscriptionCancelled,
            SubscriptionsError::DelegationExpired,
            SubscriptionsError::PlanExpired,
            SubscriptionsError::PlanClosed,
            SubscriptionsError::PlanSunset,
            SubscriptionsError::StaleSubscriptionAuthority,
        ] {
            assert_eq!(
                classify_transaction_error(&program(err.clone())),
                ChargeClass::Terminal,
                "{err:?}"
            );
        }
    }

    #[test]
    fn not_yet_chargeable_is_transient() {
        for err in [
            SubscriptionsError::PeriodNotElapsed,
            SubscriptionsError::DelegationNotStarted,
        ] {
            assert_eq!(
                classify_transaction_error(&program(err.clone())),
                ChargeClass::Transient,
                "{err:?}"
            );
        }
    }

    #[test]
    fn invalid_transactions_and_unauthorized_pullers_are_hard() {
        for err in [
            SubscriptionsError::Unauthorized,
            SubscriptionsError::UnauthorizedDestination,
            SubscriptionsError::InvalidSubscriptionAuthorityPda,
            SubscriptionsError::InvalidTokenProgram,
        ] {
            assert_eq!(
                classify_transaction_error(&program(err.clone())),
                ChargeClass::Hard,
                "{err:?}"
            );
        }
        assert_eq!(
            classify_transaction_error(&TransactionError::InstructionError(
                0,
                InstructionError::InvalidAccountData
            )),
            ChargeClass::Hard
        );
    }

    #[test]
    fn unknown_program_code_is_hard() {
        assert_eq!(
            classify_transaction_error(&custom(9_999)),
            ChargeClass::Hard
        );
    }

    #[test]
    fn network_conditions_are_transient() {
        for err in [
            TransactionError::BlockhashNotFound,
            TransactionError::AccountInUse,
            TransactionError::WouldExceedMaxBlockCostLimit,
        ] {
            assert_eq!(
                classify_transaction_error(&err),
                ChargeClass::Transient,
                "{err:?}"
            );
        }
    }

    #[test]
    fn fee_payer_out_of_sol_is_hard() {
        assert_eq!(
            classify_transaction_error(&TransactionError::InsufficientFundsForFee),
            ChargeClass::Hard
        );
    }

    #[test]
    fn client_errors_use_the_transaction_error_when_present() {
        let with_tx = ClientError::from(program(SubscriptionsError::SubscriptionCancelled));
        assert_eq!(classify_client_error(&with_tx), ChargeClass::Terminal);

        let io = ClientError::from(std::io::Error::other("connection reset"));
        assert_eq!(classify_client_error(&io), ChargeClass::Transient);
    }

    #[test]
    fn classes_match_the_database_values() {
        let stored: Vec<_> = [
            ChargeClass::Success,
            ChargeClass::Transient,
            ChargeClass::Hard,
            ChargeClass::Terminal,
        ]
        .map(ChargeClass::as_str)
        .into();
        assert_eq!(stored, ["success", "transient", "hard", "terminal"]);
    }
}
