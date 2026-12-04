//! Collecting the current period of one subscription, at most once.
//!
//! The intent is stored before anything is sent, and the signed transaction's
//! signature before it goes out. Whether the period is already paid is read
//! from the chain on every run, so re-running after a crash at any point
//! finishes the period without charging it twice.

use anyhow::Result;
use solana_keypair::Keypair;
use solana_pubkey::Pubkey;
use sqlx::PgPool;

use crate::chain::ChainClient;
use crate::charge;
use crate::classify::{classify_client_error, ChargeClass};
use crate::intent::{self, Outcome};
use crate::period;

/// What a collection run did.
#[derive(Debug)]
pub enum Collection {
    /// This run's transaction collected the period.
    Collected {
        period_start: i64,
        signature: String,
    },
    /// The period was already paid, nothing was sent.
    AlreadyCollected { period_start: i64 },
    /// The keeper previously gave up on this period, nothing was sent.
    Halted { period_start: i64 },
    /// This run's attempt failed.
    Failed {
        period_start: i64,
        class: ChargeClass,
        error: String,
    },
}

/// Charge the period of `subscription` open now, unless it is already paid
/// or the keeper has given up on it.
pub async fn collect(
    chain: &ChainClient,
    pool: &PgPool,
    keypair: &Keypair,
    subscription: &Pubkey,
) -> Result<Collection> {
    let accounts = charge::load_accounts(chain, subscription).await?;
    let sub = &accounts.subscription;
    let now = chain.unix_timestamp().await?;
    let period_start = period::current_period_start(sub, now);

    let intent = intent::ensure(
        pool,
        &subscription.to_string(),
        period_start,
        sub.terms.amount,
    )
    .await?;

    match intent.status.as_str() {
        "confirmed" => return Ok(Collection::AlreadyCollected { period_start }),
        "failed" => return Ok(Collection::Halted { period_start }),
        _ => {}
    }

    // A previous run may have landed its transaction and then crashed, or
    // timed out while confirming.
    if period::is_collected(sub, period_start) {
        let outcome = Outcome {
            class: ChargeClass::Success,
            program_error: None,
            signature: intent.signature.as_deref(),
            confirmed_amount: Some(sub.amount_pulled_in_period),
        };
        intent::record_outcome(pool, intent.id, &outcome).await?;
        return Ok(Collection::AlreadyCollected { period_start });
    }

    let transaction = charge::sign_charge(chain, keypair, subscription, &accounts).await?;
    let signature = transaction.signatures[0].to_string();
    intent::mark_sent(pool, intent.id, &signature).await?;

    let failure = chain
        .rpc()
        .send_and_confirm_transaction(&transaction)
        .await
        .err()
        .map(|err| (classify_client_error(&err), err.to_string()));

    let outcome = match &failure {
        None => Outcome {
            class: ChargeClass::Success,
            program_error: None,
            signature: Some(&signature),
            confirmed_amount: Some(sub.terms.amount),
        },
        Some((class, error)) => Outcome {
            class: *class,
            program_error: Some(error),
            signature: Some(&signature),
            confirmed_amount: None,
        },
    };
    intent::record_outcome(pool, intent.id, &outcome).await?;

    Ok(match failure {
        None => Collection::Collected {
            period_start,
            signature,
        },
        Some((class, error)) => Collection::Failed {
            period_start,
            class,
            error,
        },
    })
}
