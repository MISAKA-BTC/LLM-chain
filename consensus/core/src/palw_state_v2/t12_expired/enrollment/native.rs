//! The one-term T12 exception has no operator override. Both template
//! selection and strict replay derive routing from the same compiled release.
use super::*;
use crate::{
    api::ConsensusApi,
    block::Block,
    coinbase::{coinbase_payload_extra_data, palw_coinbase_marker, private_moe2_award_marker},
    palw_native_resource_v1::NativeCoverageV1,
    palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1,
    palw_state_v2::PalwStateV2Error,
    utxo::utxo_view::UtxoView,
};

#[derive(Clone)]
pub struct NativeEnrollment(std::sync::Arc<super::super::EnrollmentFence>, u64);

/// Only validated network configurations supply the pinned contract.
/// Nothing is inferred from a transaction, database or local wall clock.
pub fn native_enrollment(params: &Params, daa: u64) -> Option<NativeEnrollment> {
    let r = params.palw_t12_enrollment.as_ref()?;
    (daa >= r.activation()
        && params.palw_common_recovery_active_at(daa)
        && params.palw_tb1_common_roles_active_at(daa)
        && params.isolated_gc2_profile_at(daa).is_none())
    .then(|| NativeEnrollment(r.clone(), daa))
}

#[derive(Debug)]
pub enum EnrollmentFault {
    Refused,
    Context(PalwSourceBootstrapContextFaultV1),
    Resource(NativeCoverageV1),
}

fn missing() -> EnrollmentFault {
    EnrollmentFault::Context(PalwSourceBootstrapContextFaultV1::HistoryUnavailable)
}

fn fault(e: io::Error) -> EnrollmentFault {
    if let Some(inner) = e.get_ref() {
        if let Some(r) = inner.downcast_ref::<NativeCoverageV1>() {
            return EnrollmentFault::Resource(r.clone());
        }
        match inner.downcast_ref::<PalwStateV2Error>() {
            Some(PalwStateV2Error::NativeResource(r)) => return EnrollmentFault::Resource(r.clone()),
            Some(PalwStateV2Error::NativeContextUnavailable(c)) => return EnrollmentFault::Context(c.clone()),
            _ => {}
        }
        if inner.is::<std::collections::TryReserveError>() {
            return EnrollmentFault::Resource(NativeCoverageV1::unsupported::<TransactionOutpoint>(
                "T12 enrollment",
                "input index allocation",
            ));
        }
    }
    match e.kind() {
        io::ErrorKind::NotConnected => missing(),
        io::ErrorKind::OutOfMemory => {
            EnrollmentFault::Resource(NativeCoverageV1::unsupported::<Transaction>("T12 enrollment", "allocation"))
        }
        _ => EnrollmentFault::Refused,
    }
}

pub(super) fn tagged(tx: &Transaction) -> bool {
    tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && (tx.payload.starts_with(PART) || tx.payload.starts_with(CLOSE))
}

fn sized(payload: &[u8]) -> bool {
    payload.strip_prefix(PART).is_some_and(|p| p.len() == PACKET)
        || payload.strip_prefix(CLOSE).is_some_and(|p| p.len() == DRAFT + 320)
}

impl NativeEnrollment {
    pub fn recognizes(&self, tx: &Transaction) -> bool {
        tagged(tx)
    }

    /// Cheap prefilter only. The native verifier still authenticates the
    /// body, receipts, selected parent and pre-spend UTXOs.
    pub fn selectable(&self, tx: &Transaction, parent: Option<&PalwChainStateV2>) -> bool {
        if !tagged(tx) || !sized(&tx.payload) {
            return false;
        }
        let Some(state) = parent else { return false };
        let Some(point) = state.last_point() else { return false };
        if point.daa_score < self.0.activation() || point.daa_score > self.1 {
            return false;
        }
        let contract = self.0.terms();
        let draft = &contract.draft;
        if !(draft.terms.valid_from_daa..draft.enrollment_end).contains(&self.1) {
            return false;
        }
        // Do not hash four entire receipt rows for every mempool candidate.
        let Some(route) = state.kernel_route.as_ref() else { return false };
        if rows::check(state, draft, None).is_err() {
            return false;
        }
        let occupied = |seat| route.aux.contains_key(&(TABLE, key(draft.incident, seat)));
        if let Some(body) = tx.payload.strip_prefix(PART) {
            let Ok(binding) = borsh::from_slice::<CommonDutyKeyBinding>(&body[..BODY_LEN]) else { return false };
            binding.assignment == self.0.id() && binding.seat < 4 && !occupied(binding.seat)
        } else {
            (0..4u8).all(occupied) && borsh::to_vec(draft).is_ok_and(|bytes| tx.payload[CLOSE.len()..].starts_with(&bytes))
        }
    }

    /// A recognized prefix occupies the only lifecycle slot, even when
    /// malformed. Never retry it as a different terminal update.
    pub fn verify(
        self,
        history: &dyn ConsensusApi,
        params: &Params,
        state: &PalwChainStateV2,
        selected_parent: Hash64,
        at: &PalwBlockContextV2,
        block: &Block,
        extras: &PalwTransitionExtrasV1,
        inputs: &impl UtxoView,
    ) -> Result<Option<CheckedEnrollment>, EnrollmentFault> {
        if !block.transactions.iter().any(tagged) {
            return Ok(None);
        }
        if !extras.testnet_common_tb1
            || self.1 != at.daa_score
            || native_enrollment(params, at.daa_score).is_none_or(|other| other.0.id() != self.0.id())
            || extras.common_role_release_v2 != params.palw_common_role_release_v2_active_at(at.daa_score)
            || state.last_point().map(|p| p.block) != Some(selected_parent)
        {
            return Err(missing());
        }
        let contract = self.0.terms();
        if !(contract.draft.terms.valid_from_daa..contract.draft.enrollment_end).contains(&at.daa_score)
            || block.hash() != at.block
            || block.header.daa_score != at.daa_score
        {
            return Err(EnrollmentFault::Refused);
        }
        verify_pinned(contract, history, params, state, selected_parent, at, block, extras, inputs).map(Some)
    }
}

// Only the release path above can expose a checked update outside enrollment.
pub(super) fn verify_pinned(
    contract: &ReviewContract,
    history: &dyn ConsensusApi,
    params: &Params,
    state: &PalwChainStateV2,
    selected_parent: Hash64,
    at: &PalwBlockContextV2,
    block: &Block,
    extras: &PalwTransitionExtrasV1,
    inputs: &impl UtxoView,
) -> Result<CheckedEnrollment, EnrollmentFault> {
    let extra = block.transactions.first().and_then(|tx| coinbase_payload_extra_data(&tx.payload)).ok_or(EnrollmentFault::Refused)?;
    if palw_coinbase_marker(extra).is_some() || !matches!(private_moe2_award_marker(extra), Ok(None)) {
        return Err(EnrollmentFault::Refused);
    }
    contract
        .checked_block(history, params, state, selected_parent, at, block, extras, inputs)
        .map(|(_, checked)| checked)
        .map_err(fault)
}

// An error in a history read, including InvalidData from a local store,
// is not a negative answer about the candidate's selected ancestry.
pub(super) fn history_error(error: io::Error) -> io::Error {
    io::Error::new(io::ErrorKind::NotConnected, error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lower_bound_and_later_scores_do_not_activate_the_shipped_profile() {
        let p = super::super::super::tests::params();
        for daa in [36_536, 36_851, 36_852, 40_000, u64::MAX] {
            assert!(native_enrollment(&p, daa).is_none());
        }
        assert!(p.palw_t12_enrollment.is_none());
    }

    #[test]
    fn corrupt_local_history_and_negative_ancestry_have_distinct_results() {
        assert!(matches!(fault(history_error(invalid())), EnrollmentFault::Context(_)));
        assert!(matches!(fault(invalid()), EnrollmentFault::Refused));
        let limit = NativeCoverageV1::overflow::<Transaction>("input index");
        assert!(matches!(fault(io::Error::other(limit.clone())), EnrollmentFault::Resource(r) if r == limit));
        assert!(matches!(fault(io::Error::other(PalwStateV2Error::NativeResource(limit))), EnrollmentFault::Resource(_)));
    }

    #[test]
    fn malformed_frame_is_recognized_but_not_selectable() {
        for (tag, len) in [(PART, PACKET), (CLOSE, DRAFT + 320)] {
            let mut tx = Transaction::new(TX_VERSION, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE.clone(), 0, tag.to_vec());
            assert!(tagged(&tx));
            assert!(!sized(&tx.payload));
            tx.payload.resize(tag.len() + len, 0);
            assert!(sized(&tx.payload));
            tx.payload.push(0);
            assert!(tagged(&tx));
            assert!(!sized(&tx.payload));
            tx.subnetwork_id = crate::subnets::SUBNETWORK_ID_COINBASE.clone();
            assert!(!tagged(&tx));
        }
    }
}
