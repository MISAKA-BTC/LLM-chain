//! Actual accepted PLAN2 recovery. Callers retain bounded acceptance/source
//! owners, check UTXO-valid status, and bind the original parent wrapped root.
use super::plan2::{self, PlanAuthorizationV2};
use crate::{
    Hash64,
    acceptance_data::AcceptanceData,
    api::ConsensusApi,
    block::Block,
    palw_native_resource_v1::{NativeDecodeErrorV1, NativeRetainedV1},
    palw_state_v2::{
        PalwChainStateV2,
        gc2_dealer_publication::{FundingSource, Gc2DealerContext},
    },
    palw_tb1::{common_keys::channel_commitment, common_role::RoleSource, verify_accepted_body},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
};
use std::io;

/// Signed original plan material, still awaiting its native parent/cohort check.
/// No serializer or constructor from a retained authorization row exists.
pub struct PlanOrigin {
    selected: Hash64,
    authorization: PlanAuthorizationV2,
    source: FundingSource,
    plan: NativeRetainedV1<super::DealerPlan>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VerifiedPlanOrigin {
    sponsor: Hash64,
    authorization: PlanAuthorizationV2,
    source: FundingSource,
}
impl VerifiedPlanOrigin {
    pub fn sponsor(&self) -> Hash64 {
        self.sponsor
    }
    pub fn authorization(&self) -> &PlanAuthorizationV2 {
        &self.authorization
    }
    pub fn source(&self) -> FundingSource {
        self.source
    }
}
impl PlanOrigin {
    pub fn original_parent(&self) -> Hash64 {
        self.plan.terms.parent
    }
    pub fn authorization(&self) -> &PlanAuthorizationV2 {
        &self.authorization
    }

    /// The native owner checks status and the wrapped root before calling.
    /// Historical input ownership/spending is vouched for by actual native
    /// UTXO acceptance, not by this explicit dealer/sponsor consent alone.
    pub fn verify(&self, native: &dyn ConsensusApi, original: &PalwChainStateV2) -> io::Result<VerifiedPlanOrigin> {
        let parent = native.get_selected_parent_hash(self.authorization.accepted_block).map_err(|why| pending(why.to_string()))?;
        if original.last_point().map(|point| point.block) != Some(parent) {
            return Err(pending("PLAN2 original parent state is unavailable"));
        }
        let accepted = self.authorization.accepted_block;
        let header = native.get_header(accepted).map_err(|why| pending(why.to_string()))?;
        let grant = &self.plan.funding.grant;
        if header.hash != accepted
            || crate::hashing::header::hash(&header) != accepted
            || header.daa_score != self.authorization.accepted_daa
            || header.blue_score >= grant.exchange_from_blue
            || header.daa_score >= grant.round.release_from_daa
        {
            return Err(invalid("PLAN2 actual acceptance header differs from its signed window"));
        }
        let conditional = plan2::uses_conditional_funding(self.authorization.version);
        super::source_parent::verify(native, conditional, self.source.source_block, self.original_parent(), parent)?;
        if conditional {
            super::source_parent::check_original_bonds(native, self.source.source_block, original, &self.plan.terms.bonds)?;
        }
        if !native.is_chain_ancestor_of(accepted, self.selected).map_err(|why| pending(why.to_string()))? {
            return Err(invalid("PLAN2 lies outside its original semantic history"));
        }
        let Some(RoleSource::Common(epoch)) = RoleSource::selected(original)? else {
            return Err(invalid("PLAN2 original parent lacks the authenticated common cohort"));
        };
        if !epoch.authenticated_at(native, parent)?
            || grant.authority_anchor != epoch.activated_at
            || grant.holder_keys != epoch.keys
            || grant.channel_keys.iter().any(|key| epoch.channels.iter().flatten().any(|old| *old == channel_commitment(key)))
        {
            return Err(invalid("PLAN2 roster or channel binding differs from its original native cohort"));
        }
        Ok(VerifiedPlanOrigin {
            sponsor: kaspa_hashes::blake2b_512_address_payload(&self.plan.sponsor),
            authorization: self.authorization,
            source: self.source,
        })
    }
}

impl Gc2DealerContext {
    /// Locate only through the actual accepting block's bounded index.
    pub fn plan_source(&self, acceptance: &AcceptanceData) -> io::Result<Option<FundingSource>> {
        self.plan_authorization()
            .map(|opening| FundingSource::accepted(acceptance, opening.transaction, self.profile().manifest().history))
            .transpose()
    }
    pub fn read_plan_origin(&self, acceptance: &AcceptanceData, source: &Block) -> io::Result<Option<PlanOrigin>> {
        let Some(authorization) = self.plan_authorization().copied() else { return Ok(None) };
        let location = self.plan_source(acceptance)?.ok_or_else(|| invalid("PLAN2 source lost its original opening"))?;
        verify_accepted_body(source, location.source_block).map_err(|why| match why {
            NativeDecodeErrorV1::Decode(()) => invalid("PLAN2 source body commitment differs"),
            NativeDecodeErrorV1::Resource(why) => pending(why.to_string()),
        })?;
        let tx = source
            .transactions
            .get(location.transaction_index as usize)
            .filter(|tx| tx.id_is_current() && tx.id() == authorization.transaction)
            .ok_or_else(|| invalid("PLAN2 actual accepted transaction index differs"))?;
        if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
            || tx.inputs.is_empty()
            || super::digest(plan2::packet_domain(&tx.payload), &tx.payload)? != authorization.packet_commitment
        {
            return Err(invalid("PLAN2 source is not its original paid carrier"));
        }
        let parsed = plan2::parse(&tx.payload)?;
        let plan = &*parsed.plan;
        if parsed.conditional != plan2::uses_conditional_funding(authorization.version)
            || parsed.assignment.map(|s| s.version)
                != plan2::uses_selected_funding(authorization.version).then_some(authorization.version)
            || parsed.profile != Some(self.profile().id())
            || authorization.protocol_profile != self.profile().id()
            || plan.funding.grant != *self.grant()
            || plan.funding.policy != *self.policy()
            || plan.funding.fee_inputs.as_slice() != self.original_fee_inputs()
            || plan.funding.payment_budget != self.terms().payment_budget
            || plan.funding.payment_budget != plan.fee_budget_for_assignment(parsed.conditional, parsed.assignment)?
            || plan.funding.until_daa != self.terms().until_daa
            || plan.terms.grant != self.terms().grant
            || plan.terms.reservation != self.terms().reservation
            || plan.terms.capacity_policy != self.terms().capacity_policy
            || plan.terms.payment_budget != self.terms().payment_budget
            || plan.terms.bonds != self.terms().bonds
            || plan.terms.until_daa != self.terms().until_daa
            || plan.terms.stages != self.terms().stages
            || plan.terms.reservation_id(self.grant().round.genesis, self.grant().round.slot)? != self.terms().reservation
            || plan.terms.parent == Hash64::default()
        {
            return Err(invalid("PLAN2 original signed contract differs from the selected funded plan"));
        }
        plan2::verify_assignment_signatures(plan, parsed.profile, parsed.conditional, parsed.assignment, parsed.signatures)?;
        Ok(Some(PlanOrigin { selected: self.parent(), authorization, source: location, plan: parsed.plan }))
    }
}
fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}
fn pending(reason: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, reason)
}
