//! Producer policy for the common ROLE transitions that require exactly one
//! lifecycle transaction. Consensus still checks each block independently.
use kaspa_consensus_core::{
    Hash64,
    palw_state_v2::{PalwChainStateV2, tb1_booking_carrier as booking},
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
    Authorize(Hash64),
    Activate(Hash64),
}

impl PaidAction {
    fn history_allows(self, unpaid_joint: Option<Hash64>) -> bool {
        match self {
            Self::Joint(id) => unpaid_joint == Some(id),
            Self::Binding(..) | Self::Initial | Self::ShortFreeze(_) | Self::Authorize(_) | Self::Activate(_) => true,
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
            Self::Authorize(opening) => {
                // Multiple fee owners and different 3-of-4 subsets can carry one
                // certificate. The selected predecessor owns just one receipt.
                use kaspa_consensus_core::palw_tb1::common_role::RoleSource;
                let Some(source) = RoleSource::selected(parent)? else { return Ok(false) };
                let Some(authority) = parent.tb1_cohort_authority(source.plan_id())? else { return Ok(false) };
                let Some(next) = parent.tb1_common_role_assignment(source.round())? else { return Ok(false) };
                if let Some(decision) = parent.tb1_generation_decision(next.freeze)? {
                    if decision.opening()?.commitment() != opening {
                        return Ok(false);
                    }
                }
                parent.tb1_cohort_successor(authority)?.is_none() && parent.tb1_cohort_authority(next.freeze)?.is_none()
            }
            Self::Activate(round) => {
                use kaspa_consensus_core::palw_tb1::common_role::RoleSource;
                RoleSource::selected(parent)?.is_some_and(|source| source.round() == round)
                    && parent.tb1_common_role_assignment(round)?.is_some()
            }
        })
    }
}

#[derive(Default)]
pub(super) struct RoleSelection {
    active: bool,
    has_lifecycle: bool,
    enrollment: Option<kaspa_consensus_core::palw_state_v2::t12_expired::NativeEnrollment>,
    exclusive: bool,
    booking_parent: Option<Hash64>,
    freeze: Option<FreezeWindow>,
    selected_joint: Option<Hash64>,
    release: Option<super::role_release::Window>,
}

const FREEZE_TAG: &[u8; 8] = b"TB1CRF01";

#[derive(Clone, Copy)]
pub(super) struct FreezeWindow {
    cut: Hash64,
    policy: Hash64,
}

impl FreezeWindow {
    // Called before locking the virtual store. No branch-local result is
    // reused after the candidate generation changes.
    pub(super) fn selected(
        params: &kaspa_consensus_core::config::params::Params,
        state: &PalwChainStateV2,
        tip: Hash64,
        blue: u64,
        daa: u64,
        history: &dyn kaspa_consensus_core::api::ConsensusApi,
    ) -> Option<Self> {
        use kaspa_consensus_core::palw_tb1::common_role::RoleSource;
        let source = RoleSource::selected(state).ok()??;
        let schedule = source.schedule();
        use kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::anchor::role_lock;
        if role_lock::applies(params, state, &source).ok()? {
            let cut = role_lock::template_cut(params, state, history, tip, blue, daa).ok()?;
            return Some(Self { cut, policy: schedule.freeze_policy });
        }
        if !schedule.accepts_role_freeze_at(blue, daa)
            || state.tb1_common_role_freeze(source.round()).ok()?.is_some()
            || state.tb1_common_role_assignment(source.round()).ok()?.is_some()
        {
            return None;
        }
        let scores = schedule.vss_and_freeze_blue;
        let mut cut = tip;
        let mut score = history.get_header_blue_score(tip).ok()?;
        if score >= blue {
            return None;
        }
        while score > scores[4] {
            cut = history.get_selected_parent_hash(cut).ok()?;
            let prior = history.get_header_blue_score(cut).ok()?;
            if prior >= score {
                return None;
            }
            score = prior;
        }
        if score != scores[4] {
            return None;
        }
        let ready = source.read_ready(history, tip, cut, scores[4].checked_sub(scores[0])?).ok()?;
        if ready.round != source.round() || ready.qualified_dealers().count() < 3 {
            return None;
        }
        Some(Self { cut, policy: schedule.freeze_policy })
    }

    fn matches(self, body: &[u8]) -> bool {
        use kaspa_consensus_core::palw_tb1::common_role::CommonRoleTerms;
        body.strip_prefix(self.cut.as_byte_slice())
            .is_some_and(|terms| borsh::from_slice::<CommonRoleTerms>(terms).is_ok_and(|t| t.policy_root() == self.policy))
    }
}

impl RoleSelection {
    pub(super) fn with_release(mut self, window: Option<super::role_release::Window>) -> Self {
        self.release = window;
        self
    }

    pub(super) fn with_freeze(mut self, window: Option<FreezeWindow>) -> Self {
        self.freeze = window;
        self
    }

    pub(super) fn new(active: bool) -> Self {
        Self { active, ..Self::default() }
    }

    pub(super) fn has_exclusive(&self) -> bool {
        self.exclusive
    }

    pub(super) fn with_selected_joint(mut self, digest: Option<Hash64>) -> Self {
        self.selected_joint = digest;
        self
    }

    pub(super) fn with_booking(mut self, parent: Option<Hash64>) -> Self {
        self.booking_parent = parent;
        self
    }

    pub(super) fn with_enrollment(mut self, rule: Option<kaspa_consensus_core::palw_state_v2::t12_expired::NativeEnrollment>) -> Self {
        self.enrollment = rule;
        self
    }

    // The registration checks include check_local_relay. For Joint the warm
    // check also established two qualified cuts and an unused receipt.
    pub(super) fn prefer_control<E>(
        &self,
        rows: &mut [Transaction],
        results: &mut [Result<u64, E>],
        parent: &PalwChainStateV2,
        qualified: Option<Hash64>,
        routine: impl Fn(&Transaction) -> bool,
    ) {
        let Some(rule) = self.enrollment.as_ref() else { return };
        if !self.active || self.has_lifecycle || self.exclusive {
            return;
        }
        super::t12_priority::prefer(
            rows,
            results,
            |tx| {
                tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
                    && (rule.recognizes(tx)
                        || qualified.is_some_and(|id| tx.payload.strip_prefix(COMMON_JOINT_TAG) == Some(id.as_byte_slice())))
                    && !self.deferred_at(tx, Some(parent), qualified)
            },
            routine,
        );
    }

    fn requires_singleton(&self, tx: &Transaction) -> bool {
        if self.enrollment.as_ref().is_some_and(|rule| rule.recognizes(tx)) {
            return true;
        }
        if self.booking_parent.is_some() && tx.payload.starts_with(booking::TAG) {
            return true;
        }
        common_keys::is_binding(&tx.payload)
            || [
                common_rebootstrap::TAG,
                common_rebootstrap::KEY_BOUND_TAG,
                handover::authorization::TAG,
                handover::TAG,
                short_freeze::TAG,
                COMMON_JOINT_TAG,
                kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::anchor::observed_joint::TAG,
                FREEZE_TAG,
                b"TB1CRA01",
                // successor_batch_template_marker accepts exactly one
                // batch, even when different quorums carry the same duty.
                kaspa_consensus_core::palw_tb1::release_batch_carrier::COMMON_BATCH_TAG,
            ]
            .iter()
            .any(|tag| tx.payload.starts_with(*tag))
    }

    /// A scheduled packet may still be waiting for its first member. Do not
    /// preempt it, even when the KEY arrived first in the selector's batch.
    pub(super) fn conflicts(&self, tx: &Transaction, packet_booked: bool) -> bool {
        self.active
            && tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
            && (self.exclusive || ((self.has_lifecycle || packet_booked) && self.requires_singleton(tx)))
    }

    /// Apply on the first selection and every refill. A missing or
    /// unreadable parent defers the control without evicting it on reorg.
    pub(super) fn deferred_at(&self, tx: &Transaction, parent: Option<&PalwChainStateV2>, unpaid_joint: Option<Hash64>) -> bool {
        if let Some(rule) = self.enrollment.as_ref()
            && rule.recognizes(tx)
        {
            return !self.active || !rule.selectable(tx, parent);
        }
        if let Some(tip) = self.booking_parent
            && tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
            && let Some(body) = tx.payload.strip_prefix(booking::TAG)
        {
            return !self.active
                || !body.starts_with(tip.as_byte_slice())
                || parent.and_then(|p| p.last_point()).map(|p| p.block) != Some(tip);
        }
        if self.active && tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && super::role_release::defer(tx, parent, self.release) {
            return true;
        }
        self.defer_paid(tx, |action| {
            action.history_allows(unpaid_joint) && parent.is_some_and(|p| action.unused_at(p).unwrap_or(false))
        })
    }

    fn defer_paid(&self, tx: &Transaction, unused: impl FnOnce(PaidAction) -> bool) -> bool {
        if !self.active || tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
            return false;
        }
        let payload = tx.payload.as_slice();
        if let Some(body) = payload.strip_prefix(handover::authorization::TAG) {
            if payload.len() != handover::authorization::CERTIFICATE_BYTES {
                return true;
            }
            let Ok(opening) = borsh::from_slice::<handover::ScheduleOpening>(&body[..handover::authorization::OPENING_BYTES]) else {
                return true;
            };
            return !unused(PaidAction::Authorize(opening.commitment()));
        }
        if let Some(body) = payload.strip_prefix(handover::TAG) {
            let Some((round, opening)) = body.split_first_chunk::<64>() else { return true };
            return opening.len() != handover::authorization::OPENING_BYTES
                || !unused(PaidAction::Activate(Hash64::from_bytes(*round)));
        }
        if let Some(body) = payload.strip_prefix(FREEZE_TAG) {
            return !self.freeze.is_some_and(|window| window.matches(body));
        }
        if let Some(id) = payload.strip_prefix(
            kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::anchor::observed_joint::TAG,
        ) {
            return !self.selected_joint.is_some_and(|digest| id == digest.as_byte_slice());
        }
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
            self.exclusive |= self.requires_singleton(tx);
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
    fn booking_excludes_other_lifecycle_rows_across_refills_only_when_enabled() {
        let tip = Hash64::from_bytes([3; 64]);
        let book = carrier(&[booking::TAG.as_slice(), tip.as_byte_slice()].concat(), 1);
        let other = carrier(b"TB1VSP03", 2);
        let fresh = || RoleSelection::new(true).with_booking(Some(tip));
        let mut first = fresh();
        assert!(first.deferred_at(&book, None, None));
        assert!(first.conflicts(&book, true));
        assert!(!first.conflicts(&book, false));
        first.kept(&book);
        assert!(first.conflicts(&other, false));
        assert!(first.conflicts(&book, false));
        let mut reverse = fresh();
        reverse.kept(&other);
        assert!(reverse.conflicts(&book, false));
        let mut dormant = RoleSelection::new(true);
        dormant.kept(&book);
        assert!(!dormant.conflicts(&other, false));
    }

    #[test]
    fn freeze_selects_one_of_four_fees_and_defers_stale_rows_on_refill() {
        use kaspa_consensus_core::palw_tb1::common_role::CommonRoleTerms;
        let cut = Hash64::from_bytes([3; 64]);
        let terms = CommonRoleTerms {
            next_suite: cut,
            next_schedule: cut,
            service_from_daa: 500,
            service_until_exclusive: 600,
            evidence_until_exclusive: 700,
            exposure_sompi: 1,
            max_candidates: 24,
        };
        let window = FreezeWindow { cut, policy: terms.policy_root() };
        let payload = [FREEZE_TAG.as_slice(), cut.as_byte_slice(), &borsh::to_vec(&terms).unwrap()].concat();
        let mut selection = RoleSelection::new(true).with_freeze(Some(window));
        for nonce in 0..4 {
            let tx = carrier(&payload, nonce);
            assert!(RoleSelection::new(true).deferred_at(&tx, None, None));
            assert!(!selection.deferred_at(&tx, None, None));
            assert_eq!(selection.conflicts(&tx, false), nonce != 0);
            if nonce == 0 {
                selection.kept(&tx);
            }
        }
        let next = RoleSelection::new(true).with_freeze(Some(window));
        for offset in [8, 72] {
            let mut changed = payload.clone();
            changed[offset] ^= 1;
            assert!(next.deferred_at(&carrier(&changed, 1), None, None));
        }
        assert!(next.deferred_at(&carrier(FREEZE_TAG, 1), None, None));
        assert!(next.conflicts(&carrier(&payload, 1), true));
        assert!(!next.conflicts(&carrier(&payload, 1), false));
        assert!(!RoleSelection::new(false).deferred_at(&carrier(&payload, 1), None, None));
    }

    #[test]
    fn different_quorums_cannot_share_a_batch_marker_or_refill_slot() {
        use kaspa_consensus_core::palw_tb1::release_batch_carrier::COMMON_BATCH_TAG;
        let mut choice = RoleSelection::new(true);
        let first = carrier(&[COMMON_BATCH_TAG.as_slice(), &[0, 1, 2]].concat(), 1);
        let other = carrier(&[COMMON_BATCH_TAG.as_slice(), &[0, 1, 3]].concat(), 2);
        assert!(choice.conflicts(&first, true));
        assert!(!choice.conflicts(&other, false));
        choice.kept(&other);
        assert!(choice.conflicts(&first, false));
        assert!(choice.conflicts(&other, false));
        assert!(choice.conflicts(&carrier(b"TB1CRA01", 3), false));
        let mut inactive = RoleSelection::new(false);
        inactive.kept(&other);
        assert!(!inactive.conflicts(&first, false));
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
    fn quorum_variants_and_alternate_payers_share_one_branch_receipt() {
        use handover::authorization::{CERTIFICATE_BYTES, OPENING_BYTES, TAG};
        let selection = RoleSelection::new(true);
        let mut packet = vec![0; CERTIFICATE_BYTES];
        packet[..TAG.len()].copy_from_slice(TAG);
        let opening: handover::ScheduleOpening = borsh::from_slice(&[0; OPENING_BYTES]).unwrap();
        let action = PaidAction::Authorize(opening.commitment());
        for payer in 0..4 {
            packet[TAG.len() + OPENING_BYTES] = payer;
            let tx = carrier(&packet, payer.into());
            assert!(selection.defer_paid(&tx, |a| a != action));
            assert!(!selection.defer_paid(&tx, |a| a == action));
            assert!(selection.deferred_at(&tx, None, None));
            assert!(!selection.has_exclusive());
        }
        let round = Hash64::from_bytes([7; 64]);
        let start = carrier(&[handover::TAG.as_slice(), round.as_byte_slice(), &[0; OPENING_BYTES]].concat(), 1);
        assert!(selection.defer_paid(&start, |a| a != PaidAction::Activate(round)));
        assert!(!selection.defer_paid(&start, |a| a == PaidAction::Activate(round)));
        for tag in [TAG, handover::TAG] {
            assert!(selection.defer_paid(&carrier(tag, 1), |_| panic!("truncated")));
        }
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
