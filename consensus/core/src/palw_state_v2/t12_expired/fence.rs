//! Immutable, prospective T12 profile. Never derive the policy or keys from
//! the first enrollment transaction. Only an explicit overlay selects the reviewed release.
use super::*;
use crate::palw_state_v2::PalwBlockContextV2;
use std::sync::Arc;
mod release;
pub(crate) use release::apply_release;

pub struct EnrollmentFence {
    contract: Hash64,
    checked: ReviewContract,
}
impl std::fmt::Debug for EnrollmentFence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EnrollmentFence").field("activation", &self.activation()).field("contract", &self.contract).finish()
    }
}

impl EnrollmentFence {
    // Independent of the elected contract and keys. A different set of
    // resource charges or a new acceptance rule requires a new version.
    pub fn rule_id() -> Hash64 {
        Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/T12/expired-keys/native-enrollment/v2")
                .chain_update(PRIOR_PARAMS)
                .chain_update(PRIOR_SCHEDULE)
                .chain_update(INCIDENT)
                .chain_update(proposal::anchor().as_byte_slice())
                .chain_update(transport::PART)
                .chain_update(transport::CLOSE)
                .finalize()
                .into(),
        )
    }
    pub fn activation(&self) -> u64 {
        self.checked.draft.fence
    }
    pub fn id(&self) -> Hash64 {
        self.contract
    }

    /// Prepare a distinct local network configuration for review. Requires
    /// the exact prior profile, the selected incident and an independent pin.
    /// No file/environment/CLI discovery and no mutation of the running node.
    pub fn candidate(prior: &Params, state: &PalwChainStateV2, fence: u64, id: Hash64, bytes: &[u8]) -> io::Result<Params> {
        if prior.palw_t12_enrollment.is_some() || !profile(prior) {
            return Err(invalid());
        }
        let incident = selected(prior, state)?.ok_or_else(invalid)?;
        Self::from_calendar(prior, (&incident).into(), fence, id, bytes)
    }

    fn from_calendar(prior: &Params, calendar: proposal::Calendar<'_>, fence: u64, id: Hash64, bytes: &[u8]) -> io::Result<Params> {
        let checked = ReviewContract::decode(Self::rule_id(), fence, id, bytes)?;
        let draft = &checked.draft;
        let blue = draft.terms.plan.rounds[0].vss_and_freeze_blue[0].checked_sub(135).ok_or_else(invalid)?;
        let start =
            PalwBlockContextV2 { block: Hash64::default(), daa_score: draft.terms.valid_from_daa, blue_score: blue, subsidy: 0 };
        if draft.check_calendar(calendar, Self::rule_id(), &start)? != id {
            return Err(invalid());
        }
        crate::palw_tb1::common_rebootstrap::review_edge_calendar(&draft.terms, prior, blue).map_err(io::Error::other)?;
        let mut params = prior.clone();
        params.palw_t12_enrollment = Some(Arc::new(Self { contract: id, checked }));
        params.validate_palw_v2().map_err(|_| invalid())?;
        Ok(params)
    }

    pub(crate) fn valid_prior(&self, prior: &Params) -> bool {
        prior.palw_t12_enrollment.is_none()
            && profile(prior)
            && self.checked.rule == Self::rule_id()
            && self.checked.draft.id().ok() == Some(self.contract)
    }

    /// This assignment was not certified by an ordinary predecessor.
    /// Enter the signed fixed calendar only after the selected child of
    /// the fifth transaction, and check live backing outside state callbacks.
    pub(crate) fn verify_live_service(&self, params: &Params, native: &dyn crate::api::ConsensusApi, tip: Hash64) -> io::Result<()> {
        use crate::palw_tb1::common_role::handover::generation::edge_contract::anchor::initial;
        if params.palw_t12_enrollment.as_ref().is_none_or(|pin| pin.id() != self.id()) || !profile(params) {
            return Err(invalid());
        }
        let generation = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
        proposal::pinned_tip(native, tip, || {
            let epoch = initial::at(native, tip, tip, |s| {
                let point = s.last_point().ok_or_else(invalid)?;
                if point.daa_score < self.activation()
                    || point.daa_score >= self.checked.draft.terms.terms.service_until_exclusive
                    || s.tb1_current_common_handover()?.is_some()
                {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                selected_epoch(s, None)?.ok_or_else(invalid)
            })?;
            if epoch.assignment != self.id() || epoch.activated_at == tip {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            let service = review_selected_start(native, params, tip, self.checked.rule, &self.checked.draft)?;
            if service.assignment != epoch.assignment
                || service.activation != epoch.activated_at
                || service.key_blocks != epoch.key_blocks
                || Some(service.authority) != epoch.authority_id
                || !epoch.authenticated_at(native, tip)?
                || !native.palw_schedule_service_backed(tip, self.id())?
            {
                return Err(invalid());
            }
            if native.palw_producer_read_generation_v1() != Some(generation) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            Ok(())
        })
    }

    pub(super) fn terms(&self) -> &ReviewContract {
        &self.checked
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{params, public_rows};
    use super::*;

    #[test]
    fn only_the_pinned_incident_changes_both_identities_and_preserves_old_rows() {
        let old = params();
        let state = public_rows();
        let incident = selected(&old, &state).unwrap().unwrap();
        let build = |n| {
            Draft::derive(
                &incident,
                EnrollmentFence::rule_id(),
                40000,
                40001,
                150000,
                proposal::anchor(),
                [1, 2, 3, n].map(Hash64::from_u64_word),
            )
            .unwrap()
        };
        let a = build(4);
        let b = build(5);
        let bind = |prior: &Params, expected: &Draft, body: &Draft| {
            EnrollmentFence::candidate(prior, &state, 40000, expected.id().unwrap(), &borsh::to_vec(body).unwrap())
        };
        assert!(bind(&old, &a, &b).is_err());
        let mut wrong = a.clone();
        wrong.terms.terms.service_until_exclusive += 1;
        assert!(bind(&old, &wrong, &wrong).is_err());
        let next = bind(&old, &a, &a).unwrap();
        let alt = bind(&old, &b, &b).unwrap();
        assert!(bind(&next, &b, &b).is_err());
        assert!(old.palw_t12_enrollment.is_none());
        assert_eq!(next.consensus_params_id_at_role_cut(39999), old.consensus_params_id());
        assert_eq!(next.consensus_params_id_at_role_cut(40000), next.consensus_params_id());
        assert_ne!(old.consensus_params_id(), next.consensus_params_id());
        assert_ne!(old.consensus_schedule_id(), next.consensus_schedule_id());
        assert_ne!(alt.consensus_params_id(), next.consensus_params_id());
        assert_ne!(alt.consensus_schedule_id(), next.consensus_schedule_id());
        assert_eq!(selected(&next, &state).unwrap().unwrap().id(), incident.id());
        assert!(next.palw_fences_v1().iter().any(|(k, f)| *k == "palw_t12_enrollment" && f.is_some()));
        let mut foreign = crate::config::params::palw_t12_shipped_params();
        foreign.palw_t12_enrollment = next.palw_t12_enrollment.clone();
        assert!(!profile(&foreign));
        assert!(foreign.validate_palw_v2().is_err());
    }
}
