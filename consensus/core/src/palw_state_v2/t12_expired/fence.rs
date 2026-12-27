//! Immutable, prospective T12 profile. Never derive the policy or keys from
//! the first enrollment transaction. No shipped Params installs this profile.
use super::*;
use crate::{
    api::ConsensusApi,
    block::Block,
    palw_state_v2::{PalwBlockContextV2, PalwTransitionExtrasV1, Qf1TerminalUpdate},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    utxo::utxo_view::UtxoView,
};
use std::sync::Arc;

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
                .chain_update(b"MISAKA/T12/expired-keys/native-enrollment/v1")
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
        let checked = ReviewContract::decode(Self::rule_id(), fence, id, bytes)?;
        let draft = &checked.draft;
        let blue = draft.terms.plan.rounds[0].vss_and_freeze_blue[0].checked_sub(135).ok_or_else(invalid)?;
        let start =
            PalwBlockContextV2 { block: Hash64::default(), daa_score: draft.terms.valid_from_daa, blue_score: blue, subsidy: 0 };
        if draft.check(&incident, Self::rule_id(), &start)? != id {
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

    pub fn has_candidate(&self, block: &Block) -> bool {
        block.transactions.iter().any(|tx| {
            tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
                && (tx.payload.starts_with(transport::PART) || tx.payload.starts_with(transport::CLOSE))
        })
    }

    /// Called by block validation and by the actual candidate template, not
    /// by mempool previews. Invalid active carriers must reject the block;
    /// missing local evidence must remain a retryable local error.
    pub fn resolve(
        &self,
        history: &dyn ConsensusApi,
        params: &Params,
        state: &PalwChainStateV2,
        parent: Hash64,
        at: &PalwBlockContextV2,
        block: &Block,
        extras: &PalwTransitionExtrasV1,
        inputs: &impl UtxoView,
    ) -> io::Result<Option<Qf1TerminalUpdate>> {
        if params.palw_t12_enrollment.as_deref().map(Self::id) != Some(self.id()) {
            return Err(invalid());
        }
        if at.daa_score < self.activation() || !self.has_candidate(block) {
            return Ok(None);
        }
        use crate::coinbase::{coinbase_payload_extra_data, palw_coinbase_marker};
        if block.transactions.first().and_then(|tx| coinbase_payload_extra_data(&tx.payload)).and_then(palw_coinbase_marker).is_some()
        {
            return Err(invalid());
        }
        let draft = &self.checked.draft;
        if !extras.testnet_common_tb1
            || !params.palw_tb1_common_roles_active_at(at.daa_score)
            || extras.common_role_release_v2 != params.palw_common_role_release_v2_active_at(at.daa_score)
            || !(draft.terms.valid_from_daa..draft.enrollment_end).contains(&at.daa_score)
            || block.hash() != at.block
            || block.header.daa_score != at.daa_score
        {
            return Err(invalid());
        }
        let (_, checked) = self.checked.checked_block(history, params, state, parent, at, block, extras, inputs)?;
        Ok(Some(Qf1TerminalUpdate::T12Enrollment(checked)))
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
