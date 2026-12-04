//! Storage for charge intents and their outcomes.

use anyhow::{Context, Result};
use sqlx::PgPool;

use crate::classify::ChargeClass;

/// The stored state of one (subscription, period) charge.
#[derive(Debug, sqlx::FromRow)]
pub struct Intent {
    pub id: i64,
    pub status: String,
    pub signature: Option<String>,
}

/// Return the intent for this subscription and period, creating it as
/// `pending` if none exists yet.
pub async fn ensure(
    pool: &PgPool,
    subscription: &str,
    period_start: i64,
    amount: u64,
) -> Result<Intent> {
    let amount = i64::try_from(amount).context("amount exceeds BIGINT")?;
    sqlx::query(
        "INSERT INTO charge_intent (subscription, period_start, amount)
         VALUES ($1, $2, $3)
         ON CONFLICT (subscription, period_start) DO NOTHING",
    )
    .bind(subscription)
    .bind(period_start)
    .bind(amount)
    .execute(pool)
    .await
    .context("insert charge_intent")?;

    sqlx::query_as(
        "SELECT id, status, signature FROM charge_intent
         WHERE subscription = $1 AND period_start = $2",
    )
    .bind(subscription)
    .bind(period_start)
    .fetch_one(pool)
    .await
    .context("select charge_intent")
}

/// Record that a signed transaction is about to be sent. Called before sending,
/// so a crash afterwards still leaves the signature to look up.
pub async fn mark_sent(pool: &PgPool, intent_id: i64, signature: &str) -> Result<()> {
    sqlx::query(
        "UPDATE charge_intent
         SET status = 'sent', signature = $2, attempts = attempts + 1, updated_at = now()
         WHERE id = $1",
    )
    .bind(intent_id)
    .bind(signature)
    .execute(pool)
    .await
    .context("mark charge_intent sent")?;
    Ok(())
}

/// A classified attempt to store against an intent.
pub struct Outcome<'a> {
    pub class: ChargeClass,
    pub program_error: Option<&'a str>,
    pub signature: Option<&'a str>,
    pub confirmed_amount: Option<u64>,
}

/// Store an outcome and move the intent to the status its class implies:
/// success confirms it, transient returns it to `pending` for a retry, and hard
/// or terminal fail it so the keeper stops trying for this period.
pub async fn record_outcome(pool: &PgPool, intent_id: i64, outcome: &Outcome<'_>) -> Result<()> {
    let status = match outcome.class {
        ChargeClass::Success => "confirmed",
        ChargeClass::Transient => "pending",
        ChargeClass::Hard | ChargeClass::Terminal => "failed",
    };
    let confirmed_amount = outcome
        .confirmed_amount
        .map(i64::try_from)
        .transpose()
        .context("amount exceeds BIGINT")?;

    let mut tx = pool.begin().await.context("begin")?;
    sqlx::query(
        "INSERT INTO charge_outcome (intent_id, class, program_error, confirmed_amount, signature)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(intent_id)
    .bind(outcome.class.as_str())
    .bind(outcome.program_error)
    .bind(confirmed_amount)
    .bind(outcome.signature)
    .execute(&mut *tx)
    .await
    .context("insert charge_outcome")?;
    sqlx::query("UPDATE charge_intent SET status = $2, updated_at = now() WHERE id = $1")
        .bind(intent_id)
        .bind(status)
        .execute(&mut *tx)
        .await
        .context("update charge_intent status")?;
    tx.commit().await.context("commit")?;
    Ok(())
}
