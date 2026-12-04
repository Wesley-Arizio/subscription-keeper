//! Billing-period arithmetic, mirroring how the program tracks periods.
//!
//! The program keeps `current_period_start_ts` on the subscription but only
//! moves it forward when a charge succeeds. Any value it holds is a period
//! boundary, so the period open now is that value advanced by whole period
//! lengths.

use subscriptions::SubscriptionDelegation;

/// Length of one billing period of `sub`, in seconds.
pub fn period_seconds(sub: &SubscriptionDelegation) -> i64 {
    sub.terms.period_hours as i64 * 3600
}

/// Start (unix seconds) of the period that contains `now`.
///
/// `anchor` is any period boundary, such as the on-chain
/// `current_period_start_ts`. A `now` before the anchor yields the anchor.
pub fn period_start_at(anchor: i64, period_secs: i64, now: i64) -> i64 {
    if now <= anchor {
        return anchor;
    }
    anchor + (now - anchor) / period_secs * period_secs
}

/// The period of `sub` open at `now`.
pub fn current_period_start(sub: &SubscriptionDelegation, now: i64) -> i64 {
    period_start_at(sub.current_period_start_ts, period_seconds(sub), now)
}

/// Whether the chain shows the period starting at `period_start` fully collected.
///
/// A successful charge moves `current_period_start_ts` to the period it paid
/// for, so the period is collected only when the chain points at it and its
/// pulled amount reaches the plan amount.
pub fn is_collected(sub: &SubscriptionDelegation, period_start: i64) -> bool {
    sub.current_period_start_ts == period_start && sub.amount_pulled_in_period >= sub.terms.amount
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3600;

    const SUBSCRIPTION_BYTES: &[u8] = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/subscription_delegation.bin"
    ));

    fn fixture() -> SubscriptionDelegation {
        SubscriptionDelegation::from_bytes(SUBSCRIPTION_BYTES).unwrap()
    }

    #[test]
    fn period_start_within_the_anchor_period_is_the_anchor() {
        assert_eq!(period_start_at(1_000, HOUR, 1_000), 1_000);
        assert_eq!(period_start_at(1_000, HOUR, 1_000 + HOUR - 1), 1_000);
    }

    #[test]
    fn period_start_advances_by_whole_periods() {
        assert_eq!(period_start_at(1_000, HOUR, 1_000 + HOUR), 1_000 + HOUR);
        // Ten periods missed: the open period is the eleventh, not the second.
        assert_eq!(
            period_start_at(1_000, HOUR, 1_000 + 10 * HOUR + 5),
            1_000 + 10 * HOUR
        );
    }

    #[test]
    fn period_start_before_the_anchor_is_the_anchor() {
        assert_eq!(period_start_at(1_000, HOUR, 10), 1_000);
    }

    #[test]
    fn collected_only_when_chain_points_at_the_period_and_amount_is_reached() {
        let mut sub = fixture();
        let start = sub.current_period_start_ts;

        sub.amount_pulled_in_period = sub.terms.amount;
        assert!(is_collected(&sub, start));

        // Same amount, but the chain still points at an earlier period.
        assert!(!is_collected(&sub, start + period_seconds(&sub)));

        sub.amount_pulled_in_period = 0;
        assert!(!is_collected(&sub, start));
    }
}
