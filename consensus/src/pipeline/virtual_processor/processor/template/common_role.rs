//! Producer policy for the common ROLE transitions that require exactly one
//! lifecycle transaction. Consensus still checks each block independently.
use kaspa_consensus_core::{
    Hash64,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{common_keys, common_rebootstrap, common_role::handover, short_freeze, vss_public::successor_ready::COMMON_JOINT_TAG},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};

/// Different fee inputs can pay for the same transition. Its receipt is
/// branch-local, so never remember this decision across template parents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PaidAction {
    Initial,
    Binding(Hash64, u8),
    Joint(Hash64),
    ShortFreeze(Hash64),
}

impl PaidAction {
    fn history_allows(self, unpaid_joint: Option<Hash64>) -> bool {
        match self {
            Self::Joint(id) => unpaid_joint == Some(id),
            Self::Binding(..) | Self::Initial | Self::ShortFreeze(_) => true,
        }
    }

    fn unused_at(self, parent: &PalwChainStateV2) -> std::io::Result<bool> {
        Ok(match self {
            Self::Initial => parent.tb1_initial_recovery()?.is_none() && parent.tb1_common_initial_recovery()?.is_none(),
            Self::Binding(assignment, seat) => {
                parent.tb1_common_key_point(assignment, seat)?.is_none() && parent.tb1_common_duty_keys(assignment, seat)?.is_none()
            }
            Self::Joint(assignment) => parent.tb1_common_joint_ready(assignment)?.is_none(),
            Self::ShortFreeze(round) => parent.tb1_short_freeze(round)?.is_none(),
        })
    }
}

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

    /// Apply on the first selection and every refill. A missing or
    /// unreadable parent defers the control without evicting it on reorg.
    pub(super) fn deferred_at(&self, tx: &Transaction, parent: Option<&PalwChainStateV2>, unpaid_joint: Option<Hash64>) -> bool {
        self.defer_paid(tx, |action| {
            action.history_allows(unpaid_joint) && parent.is_some_and(|p| action.unused_at(p).unwrap_or(false))
        })
    }

    fn defer_paid(&self, tx: &Transaction, unused: impl FnOnce(PaidAction) -> bool) -> bool {
        if !self.active || tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
            return false;
        }
        let payload = tx.payload.as_slice();
        if let Some(id) = payload.strip_prefix(COMMON_JOINT_TAG) {
            let Ok(id) = id.try_into() else { return true };
            return !unused(PaidAction::Joint(Hash64::from_bytes(id)));
        }
        if let Some(body) = payload.strip_prefix(short_freeze::TAG) {
            // ShortFreeze::message encodes network, ruleset, assignment and
            // purpose before the round. The fee input and the three votes may
            // differ. Only the round keys the selected certificate receipt.
            if payload.len() != short_freeze::CERTIFICATE_BYTES {
                return true;
            }
            let Some((round, _)) = body.get(3 * 64 + 1..).and_then(|tail| tail.split_first_chunk::<64>()) else {
                return true;
            };
            return !unused(PaidAction::ShortFreeze(Hash64::from_bytes(*round)));
        }
        if payload.starts_with(common_rebootstrap::TAG) || payload.starts_with(common_rebootstrap::KEY_BOUND_TAG) {
            return !unused(PaidAction::Initial);
        }
        if common_keys::is_binding(payload) {
            let Some(body) = payload.get(common_keys::TAG.len()..common_keys::TAG.len() + common_keys::BODY_LEN) else {
                return true;
            };
            let Ok(binding) = borsh::from_slice::<common_keys::CommonDutyKeyBinding>(body) else { return true };
            return binding.seat >= 4 || !unused(PaidAction::Binding(binding.assignment, binding.seat));
        }
        false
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
    fn joint_payment_tracks_assignment_not_fee_input_and_reopens_after_reorg() {
        let assignment = Hash64::from_bytes([7; 64]);
        let payload = [COMMON_JOINT_TAG.as_slice(), assignment.as_byte_slice()].concat();
        let first = carrier(&payload, 1);
        let other = carrier(&payload, 2);
        let selection = RoleSelection::new(true);
        for tx in [&first, &other] {
            assert!(selection.defer_paid(tx, |a| a != PaidAction::Joint(assignment)));
            assert!(selection.deferred_at(tx, None, None));
            assert!(!selection.defer_paid(tx, |a| a == PaidAction::Joint(assignment)));
            assert!(!RoleSelection::new(false).deferred_at(tx, None, None));
        }
        assert!(selection.defer_paid(&carrier(COMMON_JOINT_TAG, 3), |_| panic!("short assignment")));
        assert!(!selection.defer_paid(&carrier(b"TB1RDY03", 4), |_| panic!("individual Ready")));
        let mut ordinary = first;
        ordinary.subnetwork_id = SUBNETWORK_ID_NATIVE;
        assert!(!selection.deferred_at(&ordinary, None, None));
    }

    #[test]
    fn short_freeze_receipt_follows_round_across_payers_vote_sets_and_refill() {
        use kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose;
        let selection = RoleSelection::new(true);
        let hash = |n| Hash64::from_bytes([n; 64]);
        for purpose in RecoveryPurpose::ORDERED {
            let statement = short_freeze::ShortFreeze {
                network: hash(1),
                ruleset: hash(2),
                assignment: hash(3),
                purpose,
                round: hash(4 + purpose.ordinal() as u8),
                close: hash(7),
                freeze_id: hash(8),
            };
            for payer in [1, 2] {
                let mut payload = [short_freeze::TAG.as_slice(), &statement.message()].concat();
                payload.resize(short_freeze::CERTIFICATE_BYTES, payer);
                let tx = carrier(&payload, payer.into());
                assert!(selection.defer_paid(&tx, |a| a != PaidAction::ShortFreeze(statement.round)));
                assert!(!selection.defer_paid(&tx, |a| a != PaidAction::ShortFreeze(statement.close)));
                assert!(selection.deferred_at(&tx, None, None));
                assert!(!RoleSelection::new(false).deferred_at(&tx, None, None));
                assert!(!selection.has_exclusive());
                payload.pop();
                assert!(selection.defer_paid(&carrier(&payload, 0), |_| panic!("truncated certificate")));
            }
        }
    }

    #[test]
    fn missing_or_different_history_holds_both_candidate_passes_without_charging_the_slot() {
        let id = Hash64::from_bytes([8; 64]);
        let payload = [COMMON_JOINT_TAG.as_slice(), id.as_byte_slice()].concat();
        let selection = RoleSelection::new(true);
        for nonce in [1, 2] {
            let tx = carrier(&payload, nonce);
            assert!(selection.defer_paid(&tx, |a| a.history_allows(None)));
            assert!(selection.defer_paid(&tx, |a| a.history_allows(Some(Hash64::default()))));
            assert!(!selection.defer_paid(&tx, |a| a.history_allows(Some(id))));
            assert!(!selection.has_exclusive());
        }
        assert!(PaidAction::Initial.history_allows(None));
        assert!(PaidAction::Binding(id, 0).history_allows(None));
    }

    #[test]
    fn paid_initial_and_binding_use_independent_receipt_keys() {
        let selection = RoleSelection::new(true);
        for tag in [common_rebootstrap::TAG, common_rebootstrap::KEY_BOUND_TAG] {
            assert!(selection.defer_paid(&carrier(tag, 1), |a| a != PaidAction::Initial));
        }
        let mut body = [0; common_keys::BODY_LEN];
        body[64..128].fill(7);
        body[64 * 3 + 68] = 2;
        for tag in [common_keys::TAG, common_keys::SPLIT_TAG, common_keys::EVENT_TAG, common_keys::SCHEDULE_TAG] {
            let tx = carrier(&[tag.as_slice(), &body].concat(), 2);
            let id = Hash64::from_bytes([7; 64]);
            assert!(selection.defer_paid(&tx, |a| a != PaidAction::Binding(id, 2)));
            assert!(!selection.defer_paid(&tx, |a| a != PaidAction::Binding(id, 1)));
            assert!(selection.deferred_at(&tx, None, None));
        }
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
