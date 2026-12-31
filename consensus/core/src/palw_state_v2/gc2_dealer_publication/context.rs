//! Open the original funded GC2 contract at an exact native point.
//! These owned rows are evidence inputs, not signing capabilities.
use super::super::{
    PalwChainStateV2,
    gc2_dealer_fold::{CAPACITY_RESERVATION_PREFIX, DealerCapacityReservation, USED_RESERVATION_PREFIX, USED_SLOT_PREFIX},
    gc2_dealer_funding::consent::AUTHORIZATION_KEY,
    gc2_dealer_funding::{FUNDING_KEY, FUNDING_USE, FreezeFundingAuthorization, FundingPolicy, FundingRecord, FundingTerms},
    gc2_dealer_lifecycle::plan2,
    gc2_dealer_reader::{DealerGrant, DealerProfile, PROFILE_KEY},
    gc2_shared_calendar::PendingFunding,
    qf1_terminal_court::TABLE,
};
use crate::{
    Hash64,
    config::params::Params,
    palw_gc2::profile::Gc2Profile,
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    palw_native_resource_v1::{
        NativeDecodeErrorV1, NativeDemandLeaseV1, NativeRetainedV1, NativeWireScanV1, preflight_native_value_v1,
        reserve_native_pending_requests_v1, retain_native_value_decode_classified_v1,
    },
    palw_tb1::{publication::gc2::freeze_consent::FREEZE_CONSENT_VERSION, winner_capacity::gc2_budget::ReservedStage},
    tx::TransactionOutpoint,
};
use borsh::BorshDeserialize;
use std::io;

pub struct Gc2DealerContext {
    parent: Hash64,
    profile: Gc2Profile,
    prepared: NativeRetainedV1<PendingFunding>,
    funded: NativeRetainedV1<FundingRecord>,
    authorization: FreezeFundingAuthorization,
    plan_authorization: Option<plan2::PlanAuthorizationV2>,
    _scratch: Option<NativeDemandLeaseV1>,
}
impl Gc2DealerContext {
    pub fn event_calendar(&self) -> bool {
        self.plan_authorization().is_some_and(|p| p.version == plan2::EVENT_VERSION)
    }

    pub fn public_vss_stage(
        &self,
        state: &PalwChainStateV2,
        blue: u64,
        daa: u64,
    ) -> io::Result<Option<crate::palw_tb1::vss_public::gc2::Gc2VssStage>> {
        use crate::palw_tb1::vss_public::gc2::Gc2VssStage;
        if !self.event_calendar() {
            return Ok(Gc2VssStage::public_at(self.grant(), self.terms(), blue, daa));
        }
        let events = state.gc2_event_stage_state(self.terms().reservation)?.ok_or_else(|| invalid("missing event calendar"))?;
        if blue < self.grant().exchange_until_blue || daa >= self.grant().round.release_from_daa {
            return Ok(None);
        }
        let phases = [Gc2VssStage::Complaint, Gc2VssStage::Reveal, Gc2VssStage::Consistent, Gc2VssStage::Ready];
        Ok(events
            .next_stage
            .and_then(|i| phases.get(i as usize).copied().filter(|_| daa <= self.terms().stages[i as usize].deadline_daa)))
    }

    pub fn read_vss(
        &self,
        native: &dyn crate::api::ConsensusApi,
        state: &PalwChainStateV2,
        parent: Hash64,
        stage: crate::palw_tb1::vss_public::gc2::Gc2VssStage,
        limits: crate::palw_tb1::vss_public::gc2::Gc2VssLimits,
    ) -> Result<crate::palw_tb1::vss_public::gc2::Gc2VssHistory, NativeDecodeErrorV1<io::Error>> {
        use crate::palw_tb1::vss_public::gc2::Gc2VssHistory;
        let events = if self.event_calendar() {
            Some(
                state
                    .gc2_event_stage_state(self.terms().reservation)
                    .map_err(NativeDecodeErrorV1::Decode)?
                    .ok_or_else(|| NativeDecodeErrorV1::Decode(invalid("missing authenticated VSS event calendar")))?,
            )
        } else {
            None
        };
        Gc2VssHistory::read_with_events(native, parent, self.grant(), self.terms(), stage, limits, events.as_ref())
    }

    pub fn parent(&self) -> Hash64 {
        self.parent
    }
    pub fn profile(&self) -> Gc2Profile {
        self.profile
    }
    pub fn grant(&self) -> &DealerGrant {
        &self.prepared.grant
    }
    pub fn policy(&self) -> &FundingPolicy {
        &self.prepared.policy
    }
    pub fn terms(&self) -> &FundingTerms {
        &self.funded.terms
    }
    pub fn positions(&self) -> &[ReservedStage] {
        &self.funded.positions
    }
    pub fn original_fee_inputs(&self) -> &[TransactionOutpoint] {
        &self.prepared.fee_inputs
    }
    pub fn authorization(&self) -> &FreezeFundingAuthorization {
        &self.authorization
    }
    pub fn plan_authorization(&self) -> Option<&plan2::PlanAuthorizationV2> {
        self.plan_authorization.as_ref()
    }
}
fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}
fn pending(reason: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, reason)
}
fn key(prefix: &[u8], id: Hash64) -> Vec<u8> {
    [prefix, id.as_byte_slice()].concat()
}
fn row<'a>(route: &'a PalwKernelRouteStateV1, prefix: &[u8], id: Hash64) -> Option<&'a [u8]> {
    route.aux.get(&(TABLE, key(prefix, id))).map(Vec::as_slice)
}
fn fixed_hash(raw: &[u8]) -> io::Result<Hash64> {
    Ok(Hash64::from_bytes(raw.try_into().map_err(|_| invalid("invalid fixed GC2 index width"))?))
}
fn decoded<T: BorshDeserialize + NativeWireScanV1>(raw: &[u8]) -> io::Result<NativeRetainedV1<T>> {
    // The owner schema is always checked before an allocating decode.
    preflight_native_value_v1::<T>(raw, raw.len() as u64)?;
    retain_native_value_decode_classified_v1(raw, || borsh::from_slice(raw)).map_err(|why| match why {
        NativeDecodeErrorV1::Resource(why) => pending(why.to_string()),
        NativeDecodeErrorV1::Decode(why) => why,
    })
}
impl PalwChainStateV2 {
    /// Historical openings remain readable after a deadline. A prospective
    /// action separately authenticates its source body and original window.
    pub fn gc2_publication_context(&self, params: &Params, parent: Hash64, slot: Hash64) -> io::Result<Option<Gc2DealerContext>> {
        let point = self
            .last_point()
            .filter(|point| point.block == parent)
            .ok_or_else(|| pending("GC2 publication state differs from its pinned point"))?;
        let Some(profile) = params.isolated_gc2_profile_at(point.daa_score) else { return Ok(None) };
        let Some(route) = &self.kernel_route else { return Ok(None) };
        let scratch = reserve_native_pending_requests_v1(8192).map_err(|why| pending(why.to_string()))?;
        let Some(used) = row(route, USED_SLOT_PREFIX, slot).map(fixed_hash).transpose()? else { return Ok(None) };
        let (reservation, _) =
            plan2::slot_reservation(route, slot)?.ok_or_else(|| invalid("GC2 activated slot lost its original plan index"))?;
        // Legacy activations have no full-profile consent and cannot publish.
        let Some(raw) = row(route, AUTHORIZATION_KEY, reservation) else { return Ok(None) };
        if raw.len() != FreezeFundingAuthorization::WIRE_BYTES {
            return Err(invalid("GC2 funding authority width differs"));
        }
        let authorization: FreezeFundingAuthorization = borsh::from_slice(raw)?;
        if authorization.version != FREEZE_CONSENT_VERSION
            || authorization.protocol_profile != profile.id()
            || authorization.reservation != reservation
            || authorization.grant != used
            || authorization.accepted_daa > point.daa_score
            || !profile.active_at(authorization.accepted_daa)
            || [authorization.transaction, authorization.accepted_block, authorization.packet_commitment].contains(&Hash64::default())
        {
            return Err(invalid("GC2 publication lacks original full-profile funding consent"));
        }
        let manifest = self.gc2_protocol_manifest()?.ok_or_else(|| pending("GC2 protocol checkpoint unavailable"))?;
        if manifest.contract_id().map_err(|_| invalid("invalid retained GC2 protocol"))? != profile.id() {
            return Err(invalid("GC2 publication changes its retained full protocol"));
        }
        let descriptor = params.isolated_gc2_dealer_descriptor().ok_or_else(|| invalid("GC2 dealer descriptor absent"))?;
        let expected_profile = descriptor.profile(profile.manifest().genesis, profile.manifest().network)?;
        let dealer_profile: DealerProfile = borsh::from_slice(
            route.aux.get(&(TABLE, PROFILE_KEY.to_vec())).ok_or_else(|| pending("GC2 activation checkpoint unavailable"))?,
        )?;
        if dealer_profile != expected_profile || dealer_profile.id != profile.dealer_id() {
            return Err(invalid("GC2 retained dealer and full scopes disagree"));
        }
        let prepared = plan2::read_pending(route, reservation)?.ok_or_else(|| pending("GC2 original dealer plan unavailable"))?;
        let plan_authorization = plan2::opening(route, &prepared)?;
        if plan_authorization
            .is_some_and(|opening| opening.protocol_profile != profile.id() || opening.accepted_daa > authorization.accepted_daa)
        {
            return Err(invalid("PLAN2 opening differs from the original full-profile funding"));
        }
        let funded = decoded::<FundingRecord>(
            row(route, FUNDING_KEY, reservation).ok_or_else(|| pending("GC2 original dealer funding unavailable"))?,
        )?;
        let capacity: DealerCapacityReservation = borsh::from_slice(
            row(route, CAPACITY_RESERVATION_PREFIX, reservation).ok_or_else(|| pending("GC2 original capacity unavailable"))?,
        )?;
        let grant = &prepared.grant;
        let terms = &funded.terms;
        grant.validate(expected_profile, slot.as_byte_slice())?;
        prepared.policy.check_freeze_consent_capacity()?;
        if grant.reserved_capacity != reservation
            || grant.round.authorization != authorization.grant
            || terms.grant != authorization.grant
            || terms.reservation != reservation
            || funded.transaction != authorization.transaction
            || terms.reservation_id(profile.manifest().genesis, slot)? != reservation
            || terms.capacity_policy != prepared.policy.id()?
            || !crate::palw_gc2::shared_court_schedule::retained_policy_matches(
                params,
                descriptor.capacity_policy,
                terms.capacity_policy,
                plan_authorization,
            )
            || terms.payment_budget != prepared.payment_budget
            || terms.until_daa != prepared.until_daa
            || prepared.until_daa
                != grant
                    .round
                    .deadline_exclusive_daa
                    .checked_add(prepared.policy.retention_after_certificate_daa)
                    .ok_or_else(|| invalid("GC2 original retention overflow"))?
            || prepared.fee_inputs.is_empty()
            || prepared.fee_inputs.len() > 64
            || prepared.fee_inputs.windows(2).any(|p| (p[0].transaction_id, p[0].index) >= (p[1].transaction_id, p[1].index))
            || capacity.reservation != reservation
            || capacity.authorization != authorization.grant
            || capacity.capacity_policy != terms.capacity_policy
            || capacity.slot != slot
            || capacity.until_daa != terms.until_daa
            || row(route, USED_RESERVATION_PREFIX, reservation).map(fixed_hash).transpose()? != Some(slot)
            || row(route, FUNDING_USE, terms.payment_budget).map(fixed_hash).transpose()? != Some(reservation)
        {
            return Err(invalid("GC2 retained plan, funding, activation and capacity disagree"));
        }
        if let Some(owner) = &scratch {
            owner.materialized_v1();
        }
        Ok(Some(Gc2DealerContext { parent, profile, prepared, funded, authorization, plan_authorization, _scratch: scratch }))
    }

    /// Restart discovery reads the bounded native index, never local folder
    /// names or peer claims. Retain the allocation ticket through iteration.
    pub fn gc2_publication_slots(&self, params: &Params, parent: Hash64) -> io::Result<NativeRetainedV1<Vec<Hash64>>> {
        let point = self
            .last_point()
            .filter(|point| point.block == parent)
            .ok_or_else(|| pending("GC2 publication discovery point unavailable"))?;
        if params.isolated_gc2_profile_at(point.daa_score).is_none() {
            return Ok(NativeRetainedV1::from_owner_reserved_v1(Vec::new(), None));
        }
        let descriptor = params.isolated_gc2_dealer_descriptor().ok_or_else(|| invalid("GC2 descriptor unavailable"))?;
        let limit = descriptor.max_trials as usize;
        let bytes = limit
            .checked_mul(size_of::<Hash64>())
            .and_then(|n| n.checked_add(8192))
            .ok_or_else(|| pending("GC2 slot reservation overflow"))?;
        let lease = reserve_native_pending_requests_v1(bytes as u64).map_err(|why| pending(why.to_string()))?;
        let mut slots = Vec::new();
        slots.try_reserve_exact(limit).map_err(|_| pending("GC2 slot allocation unavailable"))?;
        if let Some(route) = &self.kernel_route {
            for (index, ((_, key), _)) in route
                .aux
                .range((TABLE, USED_SLOT_PREFIX.to_vec())..)
                .take_while(|((table, key), _)| *table == TABLE && key.starts_with(USED_SLOT_PREFIX))
                .enumerate()
            {
                if index >= limit {
                    return Err(invalid("GC2 activated slot index exceeds its original trial bound"));
                }
                let slot = fixed_hash(&key[USED_SLOT_PREFIX.len()..])?;
                if let Some(context) = self.gc2_publication_context(params, parent, slot)?
                    && point.daa_score <= context.terms().until_daa
                {
                    slots.push(slot);
                }
            }
        }
        Ok(NativeRetainedV1::from_owner_reserved_v1(slots, lease))
    }
}
