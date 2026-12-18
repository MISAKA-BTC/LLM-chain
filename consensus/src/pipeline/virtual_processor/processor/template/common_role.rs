//! Producer policy for the common ROLE transitions that require exactly one
//! lifecycle transaction. Consensus still checks each block independently.
use kaspa_consensus_core::{
    palw_tb1::{common_keys, common_rebootstrap, common_role::handover, short_freeze, vss_public::successor_ready::COMMON_JOINT_TAG},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};

#[derive(Default)]
pub(super) struct RoleSelection {
    active: bool,
    has_lifecycle: bool,
    exclusive: bool,
}

impl RoleSelection {
    pub(super) fn new(active: bool) -> Self {
        Self { active, ..Self::default() }
    }

    pub(super) fn has_exclusive(&self) -> bool {
        self.exclusive
    }

    fn requires_singleton(tx: &Transaction) -> bool {
        common_keys::is_binding(&tx.payload)
            || [
                common_rebootstrap::TAG,
                common_rebootstrap::KEY_BOUND_TAG,
                handover::authorization::TAG,
                handover::TAG,
                short_freeze::TAG,
                COMMON_JOINT_TAG,
            ]
            .iter()
            .any(|tag| tx.payload.starts_with(*tag))
    }

    /// A scheduled packet may still be waiting for its first member. Do not
    /// preempt it, even when the KEY arrived first in the selector's batch.
    pub(super) fn conflicts(&self, tx: &Transaction, packet_booked: bool) -> bool {
        self.active
            && tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
            && (self.exclusive || ((self.has_lifecycle || packet_booked) && Self::requires_singleton(tx)))
    }

    /// Only call after every other gate admitted the row and its fee.
    pub(super) fn kept(&mut self, tx: &Transaction) {
        if self.active && tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE {
            self.has_lifecycle = true;
            self.exclusive |= Self::requires_singleton(tx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::subnets::SUBNETWORK_ID_NATIVE;

    fn carrier(tag: &[u8], nonce: u64) -> Transaction {
        Transaction::new(0, vec![], vec![], nonce, SUBNETWORK_ID_PALW_LIFECYCLE, 0, tag.to_vec())
    }

    #[test]
    fn concurrent_duty_keys_remain_eligible_across_refill_and_new_blocks() {
        // The failed run transported seats 3, 0, 1 together, then seat 2.
        let mut pending = vec![3, 0, 1, 2];
        for expected in [3, 0, 1, 2] {
            let mut choice = RoleSelection::new(true);
            let mut kept = Vec::new();
            pending.retain(|&seat| {
                let tx = carrier(common_keys::TAG, seat);
                if choice.conflicts(&tx, false) {
                    return true;
                }
                choice.kept(&tx);
                kept.push(seat);
                false
            });
            assert_eq!(kept, [expected]);
            assert!(choice.conflicts(&carrier(common_keys::TAG, 9), false));
        }
        assert!(pending.is_empty());
    }

    #[test]
    fn all_duty_key_versions_and_handover_exclude_other_lifecycle_in_either_order() {
        let other = carrier(b"ordinary", 0);
        let payment = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_NATIVE, 0, common_keys::TAG.to_vec());
        for tag in [
            common_keys::TAG,
            common_keys::SPLIT_TAG,
            common_keys::EVENT_TAG,
            common_keys::SCHEDULE_TAG,
            handover::authorization::TAG,
            handover::TAG,
            short_freeze::TAG,
            COMMON_JOINT_TAG,
        ] {
            let tx = carrier(tag, 1);
            let mut first = RoleSelection::new(true);
            first.kept(&payment);
            assert!(!first.conflicts(&tx, false));
            first.kept(&tx);
            assert!(first.conflicts(&other, false));
            assert!(!first.conflicts(&payment, false));
            let mut last = RoleSelection::new(true);
            last.kept(&other);
            assert!(last.conflicts(&tx, false));
            assert!(!last.conflicts(&other, false));
        }
    }

    #[test]
    fn common_recovery_needs_the_only_lifecycle_slot_even_on_refill() {
        let other = carrier(b"ordinary", 0);
        let payment = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_NATIVE, 0, vec![]);
        for tag in [common_rebootstrap::TAG, common_rebootstrap::KEY_BOUND_TAG] {
            let recovery = carrier(tag, 1);
            let mut first = RoleSelection::new(true);
            first.kept(&payment);
            assert!(!first.conflicts(&recovery, false));
            first.kept(&recovery);
            assert!(first.has_exclusive());
            assert!(first.conflicts(&other, false));
            assert!(first.conflicts(&recovery, false));
            assert!(!first.conflicts(&payment, false));

            let mut refill = RoleSelection::new(true);
            assert!(refill.conflicts(&recovery, true));
            refill.kept(&other);
            assert!(refill.conflicts(&recovery, false));
            let mut inactive = RoleSelection::new(false);
            inactive.kept(&recovery);
            assert!(!inactive.conflicts(&other, false));
            assert!(!inactive.conflicts(&recovery, true));
        }
    }

    #[test]
    fn booked_packets_and_skipped_candidates_do_not_consume_a_slot() {
        let key = carrier(common_keys::TAG, 1);
        let other = carrier(b"ordinary", 2);
        let choice = RoleSelection::new(true);
        assert!(choice.conflicts(&key, true));
        assert!(!choice.conflicts(&other, true));
        assert!(!choice.conflicts(&key, false));
        assert!(!choice.conflicts(&other, false));
        let mut inactive = RoleSelection::new(false);
        inactive.kept(&key);
        assert!(!inactive.conflicts(&key, true));
        assert!(!inactive.conflicts(&other, false));
    }
}
