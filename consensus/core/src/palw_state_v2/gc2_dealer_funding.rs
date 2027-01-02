//! Scoped native admission for the isolated GC2 dealer reservation. Bond
//! ownership, the ordinary paid transaction, and the shared native calendar
//! are checked before the state builder takes any lots.

use super::{
    PalwBlockContextV2, PalwBondKeyV2, PalwChainStateV2, PalwRcoreGateV1, PalwStateV2Error, TransitionBuilder, bmr1,
    gc2_dealer_fold::{CAPACITY_RESERVATION_PREFIX, DealerCapacityReservation},
    gc2_dealer_reader::DealerGrant,
    palw_bond_headroom_v1, palw_bond_may_take_work_v2,
    qf1_terminal_court::TABLE,
};
use crate::{
    Hash64,
    api::ConsensusApi,
    config::params::Params,
    mldsa87_primitives::{MLDSA87_SIGNATURE_LEN, p2pkh_mldsa87_payload},
    palw_mode_v2::PalwConsensusMode,
    palw_native_carriage_v22::{NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22},
    palw_tb1::winner_capacity::gc2_budget::{CarrierStage, ReservedStage, SelectedCalendar, allocate},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{TransactionOutpoint, UtxoEntry, VerifiableTransaction},
};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_hashes::blake2b_512_address_payload;
#[cfg(test)]
use libcrux_ml_dsa::ml_dsa_87;
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};
use sha3::{Digest, Sha3_512};
use std::{collections::BTreeSet, io};

pub mod consent;
pub use consent::{CONSENT_DOMAIN_V2, FreezeFundingAuthorization, TAG_V2, is_funding_payload};
pub const TAG: &[u8; 8] = b"GC2DEAL1";
pub const CONSENT_DOMAIN: &[u8] = b"MISAKA/PALW/GC2/TB1/dealer-funding-consent/v1";
pub(super) const FUNDING_KEY: &[u8] = b"gc2/dealer-funded-positions/v1/";
pub(super) const FUNDING_USE: &[u8] = b"gc2/dealer-fee-use/v1/";
const STAGES: usize = 7;

/// Isolated policy opening. All costs and widths are subject to the
/// manifest's capacity ID. There is no default policy or public fence.
#[derive(Clone, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize)]
pub struct FundingPolicy {
    pub dealer_principal: u64,
    pub retention_after_certificate_daa: u64,
    pub retained_extra_bytes: u64,
    pub minimum_admission_fee: u64,
    pub fees_per_service_unit: u64,
    pub admission: NativeCarrierEnvelopeV22,
    pub shared: super::gc2_shared_calendar::SharedSupply,
    /// Complaint, reveal, consistency, Ready, freeze, release and certificate.
    pub stage: [StagePolicy; STAGES],
}

#[derive(Clone, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize)]
pub struct StagePolicy {
    pub envelope: NativeCarrierEnvelopeV22,
    pub units: u16,
    pub after_previous_daa: u64,
    pub verification_units: u64,
    pub io_bytes: u64,
    pub transport_bytes: u64,
}

impl FundingPolicy {
    pub fn id(&self) -> io::Result<Hash64> {
        commitment(b"MISAKA/PALW/GC2/TB1/dealer-capacity-policy/v1", self)
    }

    /// Static original fees and retained bytes, using the admission owner's
    /// wire minima and checked arithmetic. This is not selected funding or
    /// calendar authority; the native carrier verifier still checks both.
    pub fn original_service_quote(&self) -> io::Result<(u64, u64)> {
        self.quote()
    }

    fn quote(&self) -> io::Result<(u64, u64)> {
        let native_minima = crate::palw_tb1::stage_capacity::gc2_dealer_carrier_minima();
        if self.dealer_principal == 0
            || self.retention_after_certificate_daa == 0
            || self.retained_extra_bytes == 0
            || self.minimum_admission_fee == 0
            || self.fees_per_service_unit == 0
            || self.stage.iter().zip(native_minima).any(|(stage, (units, payload_bytes, checks))| {
                stage.units < units || stage.envelope.max_payload_bytes < payload_bytes || stage.verification_units < checks
            })
        {
            return Err(invalid("GC2 funding or VSS phase capacity is unspecified"));
        }
        let stock = self
            .stage
            .iter()
            .try_fold(self.retained_extra_bytes, |stock, stage| {
                stock.checked_add(u64::from(stage.units).checked_mul(stage.envelope.max_payload_bytes)?)
            })
            .ok_or_else(|| invalid("GC2 resource totals overflow"))?;
        let (fees, _) = self.service_fee_reserves()?;
        Ok((fees, stock))
    }

    /// Admission reserves the signed service price for each stage's units.
    /// These amounts do not identify a spender, a change output or an actual fee.
    pub fn service_fee_reserves(&self) -> io::Result<(u64, [u64; STAGES])> {
        let mut fees = [0u64; STAGES];
        let mut total = 0u64;
        for (fee, stage) in fees.iter_mut().zip(&self.stage) {
            *fee = self
                .fees_per_service_unit
                .checked_mul(u64::from(stage.units))
                .ok_or_else(|| invalid("GC2 stage service fee reserve overflows"))?;
            total = total.checked_add(*fee).ok_or_else(|| invalid("GC2 future fees overflow"))?;
        }
        Ok((total, fees))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize)]
pub struct StageWindow {
    pub earliest_daa: u64,
    pub deadline_daa: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize)]
pub struct FundingTerms {
    pub parent: Hash64,
    pub grant: Hash64,
    pub reservation: Hash64,
    pub capacity_policy: Hash64,
    pub payment_budget: Hash64,
    pub bonds: [PalwBondKeyV2; 4],
    pub until_daa: u64,
    pub stages: [StageWindow; STAGES],
}

impl FundingTerms {
    pub fn from_payload(payload: &[u8]) -> io::Result<Self> {
        let (_, mut body) = consent::split(payload)?;
        Self::deserialize(&mut body).map_err(|_| invalid("invalid GC2 funding terms"))
    }

    /// The grant itself commits the reservation. Excluding the grant's ID
    /// and the later carrier's selected parent avoids self-references. Each
    /// consent still signs both identities and its exact acceptance parent.
    pub fn reservation_id(&self, genesis: Hash64, slot: Hash64) -> io::Result<Hash64> {
        commitment(
            b"MISAKA/PALW/GC2/TB1/dealer-reservation/v1",
            &(genesis, slot, self.capacity_policy, self.payment_budget, self.bonds, self.until_daa, self.stages),
        )
    }

    pub fn consent_message(&self, seat: usize, dealer: &MLDSA87VerificationKey, owner: &MLDSA87VerificationKey) -> io::Result<Hash64> {
        let seat = u8::try_from(seat).map_err(io::Error::other)?;
        commitment(CONSENT_DOMAIN, &(self, seat, dealer.as_slice(), owner.as_slice()))
    }
}

#[derive(Clone, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize)]
pub(super) struct FundingRecord {
    pub(super) transaction: Hash64,
    pub(super) terms: FundingTerms,
    pub(super) positions: Vec<ReservedStage>,
    pub(super) principal_per_seat: u64,
    pub(super) retained_bytes: u64,
}

/// Only the candidate owner's native acceptance can construct this handoff.
/// It must pass a validated, funded transaction with the projected selected
/// UTXOs after ordinary spends, together with the native shared calendar.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AcceptedDealerFunding {
    parent: Hash64,
    context: PalwBlockContextV2,
    capacity: DealerCapacityReservation,
    record: FundingRecord,
    freeze_authorization: Option<FreezeFundingAuthorization>,
    selected_parent: Option<super::gc2_dealer_lifecycle::selected_history::CheckedParent>,
}

#[allow(clippy::too_many_arguments)]
pub fn verify_dealer_funding(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    parent: Hash64,
    source: Hash64,
    context: &PalwBlockContextV2,
    grant: &DealerGrant,
    policy: &FundingPolicy,
    calendar: &SelectedCalendar<'_>,
    carrier: &impl VerifiableTransaction,
    mut unspent: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
) -> io::Result<AcceptedDealerFunding> {
    let (state_params, profile) = selected_profile(params, context.daa_score, policy)?;
    let point = state
        .last_point()
        .filter(|point| point.block == parent)
        .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "selected GC2 funding parent differs"))?;
    grant.validate(profile, grant.round.slot.as_byte_slice())?;
    if calendar.parent != parent
        || calendar.funded_service == Hash64::default()
        || context.blue_score >= grant.exchange_from_blue
        || context.daa_score >= grant.round.release_from_daa
        || !native.is_chain_ancestor_of(grant.authority_anchor, parent).map_err(io::Error::other)?
    {
        return Err(invalid("GC2 funding differs from its selected authorization or window"));
    }
    if carrier.tx().subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
        return Err(invalid("invalid GC2 funding subnetwork"));
    }
    let (full_profile, body) = consent::split(&carrier.tx().payload)?;
    if let Some(full_profile) = full_profile {
        let adopted = params
            .isolated_gc2_profile_at(context.daa_score)
            .ok_or_else(|| invalid("GC2 freeze consent requires the active independent contract"))?;
        if adopted.id() != full_profile || adopted.dealer_id() != profile.id {
            return Err(invalid("GC2 freeze funding changes full or dealer scope"));
        }
        policy.check_freeze_consent_capacity()?;
    }
    let mut rest = body;
    let terms = FundingTerms::deserialize(&mut rest).map_err(|_| invalid("invalid GC2 funding terms"))?;
    let reservation = terms.reservation_id(profile.genesis, grant.round.slot)?;
    let route = state.kernel_route.as_ref().ok_or_else(|| invalid("GC2 native funding state unavailable"))?;
    let plan_opening = super::gc2_dealer_lifecycle::plan2::opening_for_funding(route, grant)?;
    let descriptor = params.isolated_gc2_dealer_descriptor().ok_or_else(|| invalid("GC2 funding descriptor missing"))?;
    if !crate::palw_gc2::shared_court_schedule::retained_policy_matches(params, descriptor.capacity_policy, policy.id()?, plan_opening)
    {
        return Err(invalid("GC2 funding changes its signed original capacity policy"));
    }
    let conditional = plan_opening.is_some_and(|p| super::gc2_dealer_lifecycle::plan2::uses_conditional_funding(p.version));
    super::gc2_dealer_lifecycle::source_parent::verify(native, conditional, source, terms.parent, parent)?;
    if let Some(plan) = plan_opening.filter(|_| conditional) {
        if !native.palw_gc2_checked_ancestor_v1(plan.accepted_block, terms.parent)? {
            return Err(invalid("GC2DEAL2 source precedes its original accepted PLAN3"));
        }
        super::gc2_dealer_lifecycle::source_parent::check_original_bonds(native, source, state, &terms.bonds)?;
    }
    if terms.grant != grant.round.authorization
        || terms.capacity_policy != policy.id()?
        || terms.reservation != reservation
        || grant.reserved_capacity != reservation
        || terms.payment_budget != calendar.funded_service
        || terms.until_daa
            != grant
                .round
                .deadline_exclusive_daa
                .checked_add(policy.retention_after_certificate_daa)
                .ok_or_else(|| invalid("GC2 evidence deadline overflows"))?
        || rest.len() != 8 * MLDSA87_SIGNATURE_LEN
        || route.aux.contains_key(&(TABLE, row_key(CAPACITY_RESERVATION_PREFIX, reservation)))
        || route.aux.contains_key(&(TABLE, row_key(FUNDING_USE, terms.payment_budget)))
    {
        return Err(invalid("GC2 funding is duplicate or differs from the pinned grant"));
    }

    if let Some(opening) = plan_opening
        && (full_profile != Some(opening.protocol_profile)
            || opening.accepted_daa > context.daa_score
            || opening.grant != grant.round.authorization)
    {
        return Err(invalid("PLAN2 requires its own full-profile DEAL2 funding consent"));
    }
    check_admission_fee(carrier, route, &terms.bonds, &[], full_profile.is_some(), policy.minimum_admission_fee)?;
    let mass = NativeCarriageMassParamsV22::from_consensus_params(params);
    mass.check_transaction(&policy.admission, carrier).map_err(io::Error::other)?;

    let mut owners = BTreeSet::new();
    let mut funding = BTreeSet::new();
    let keys = grant.holder_verification_keys();
    for (index, (bond, dealer)) in terms.bonds.iter().zip(&keys).enumerate() {
        let row = state.bond(bond).ok_or_else(|| invalid("GC2 dealer responsibility bond missing"))?;
        let owner = MLDSA87VerificationKey::new(row.pubkey.as_slice().try_into().map_err(|_| invalid("invalid GC2 bond owner key"))?);
        let held = unspent(&bond.0).ok_or_else(|| invalid("GC2 dealer bond outpoint unavailable"))?;
        if !funding.insert(*bond)
            || !owners.insert(row.operator_id)
            || row.operator_id == Hash64::default()
            || !palw_bond_may_take_work_v2(row, state_params.min_collateral_sompi)
            || held.amount < row.collateral
            || p2pkh_mldsa87_payload(&held.script_public_key) != Some(blake2b_512_address_payload(owner.as_slice()))
            || held.is_coinbase
                && held.block_daa_score.checked_add(params.coinbase_maturity()).is_none_or(|matures| matures > context.daa_score)
            || palw_bond_headroom_v1(state, state_params, bond, context.daa_score, None) < u128::from(policy.dealer_principal)
        {
            return Err(invalid("GC2 dealer collateral missing, conflicting or already obligated"));
        }
        let (message, domain) = match full_profile {
            Some(full) => (terms.consent_message_v2(full, index, dealer, &owner)?, CONSENT_DOMAIN_V2),
            None => (terms.consent_message(index, dealer, &owner)?, CONSENT_DOMAIN),
        };
        for key in [dealer, &owner] {
            let (signature, remaining) =
                rest.split_first_chunk::<MLDSA87_SIGNATURE_LEN>().ok_or_else(|| invalid("short GC2 funding consent"))?;
            rest = remaining;
            misaka_pq_auth::ml87::verify_portable(key, message.as_byte_slice(), domain, &MLDSA87Signature::new(*signature))
                .map_err(|_| invalid("invalid GC2 owner or dealer funding consent"))?;
        }
    }
    let mut selected_parent = None;
    let (positions, retained_bytes) = if conditional {
        let booking = super::gc2_dealer_lifecycle::conditional::read(route, reservation)?
            .ok_or_else(|| invalid("PLAN3 lost its original conditional booking"))?;
        if let Some(opening) = plan_opening.filter(|a| super::gc2_dealer_lifecycle::plan2::uses_selected_funding(a.version)) {
            use super::gc2_dealer_lifecycle::{plan2, selected_history, selected_slots};
            let booked = selected_slots::read(route, reservation)?.ok_or_else(|| invalid("missing selected calendar at funding"))?;
            if booked.version != opening.version {
                return Err(invalid("funding calendar has a different signed version"));
            }
            let checked = if booked.version == plan2::EVENT_VERSION {
                selected_history::event_funding_parent(
                    params,
                    native,
                    state,
                    parent,
                    context.daa_score,
                    &booking,
                    &booked,
                    grant,
                    policy,
                )?
            } else {
                let (fresh, origin, edges) = selected_history::quote(
                    params,
                    native,
                    state,
                    booked.origin,
                    context.daa_score,
                    grant,
                    policy,
                    &terms.stages,
                    Some(reservation),
                    booked.version,
                )?;
                if fresh != booked {
                    return Err(invalid("funding changed the original selected allocation"));
                }
                selected_history::CheckedParent::new(params, context.daa_score, origin, edges, booked.version)?
            };
            selected_parent = Some(checked);
        }
        booking.check_funding(params, state, context, &terms, policy, calendar.service_fee_budget)?;
        // PLAN3 stores its DAA windows separately. PLAN4 retains its signed
        // selected-parent positions in the reservation created at PLAN admission.
        (Vec::new(), booking.retained_bytes())
    } else {
        check_capacity_schedule(
            params,
            point.daa_score,
            context,
            grant,
            &terms,
            policy,
            calendar,
            plan_opening.map_or(0, |_| super::gc2_dealer_lifecycle::plan2::PlanAuthorizationV2::RETAINED_BYTES),
        )?
    };
    let capacity = DealerCapacityReservation {
        reservation,
        authorization: grant.round.authorization,
        capacity_policy: terms.capacity_policy,
        slot: grant.round.slot,
        until_daa: terms.until_daa,
    };
    let record =
        FundingRecord { transaction: carrier.id(), terms, positions, principal_per_seat: policy.dealer_principal, retained_bytes };
    let freeze_authorization = full_profile
        .map(|protocol_profile| -> io::Result<_> {
            let row = FreezeFundingAuthorization {
                version: crate::palw_tb1::publication::gc2::freeze_consent::FREEZE_CONSENT_VERSION,
                protocol_profile,
                reservation: record.terms.reservation,
                grant: record.terms.grant,
                transaction: carrier.id(),
                accepted_block: context.block,
                accepted_daa: context.daa_score,
                packet_commitment: commitment(b"MISAKA/PALW/GC2/TB1/dealer-funding-packet/v2", &carrier.tx().payload)?,
            };
            row.validate()?;
            Ok(row)
        })
        .transpose()?;
    Ok(AcceptedDealerFunding { parent, context: *context, capacity, record, freeze_authorization, selected_parent })
}

/// PLAN and DEAL admission are paid separately from deferred service. A new
/// full-profile admission cannot use a previously locked service input (even
/// one owned by the same sponsor). Legacy admission retains its original checks.
pub(super) fn check_admission_fee(
    carrier: &impl VerifiableTransaction,
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    principal: &[PalwBondKeyV2],
    future_inputs: &[TransactionOutpoint],
    full_profile: bool,
    minimum: u64,
) -> io::Result<()> {
    let mut seen = BTreeSet::new();
    let mut paid = 0u64;
    for (index, input) in carrier.inputs().iter().enumerate() {
        let outpoint = input.previous_outpoint;
        if !seen.insert(PalwBondKeyV2(outpoint)) || principal.contains(&PalwBondKeyV2(outpoint)) || future_inputs.contains(&outpoint) {
            return Err(invalid("GC2 admission repeats or spends a principal or future service input"));
        }
        if full_profile && route.aux.contains_key(&(TABLE, super::gc2_shared_calendar::fee_lock_key(&outpoint)?)) {
            return Err(invalid("GC2 admission spends an input reserved for service"));
        }
        let entry = carrier.utxo(index).ok_or_else(|| invalid("GC2 admission payment input is unavailable"))?;
        paid = paid.checked_add(entry.amount).ok_or_else(|| invalid("GC2 admission input sum overflows"))?;
    }
    let output_total = carrier
        .outputs()
        .iter()
        .try_fold(0u64, |sum, output| sum.checked_add(output.value))
        .ok_or_else(|| invalid("GC2 admission output sum overflows"))?;
    if paid.checked_sub(output_total).is_none_or(|fee| fee < minimum) {
        return Err(invalid("GC2 admission does not pay its original fee"));
    }
    Ok(())
}

pub(super) fn check_capacity_schedule(
    params: &Params,
    parent_daa: u64,
    context: &PalwBlockContextV2,
    grant: &DealerGrant,
    terms: &FundingTerms,
    policy: &FundingPolicy,
    calendar: &SelectedCalendar<'_>,
    extra_retained_bytes: u64,
) -> io::Result<(Vec<ReservedStage>, u64)> {
    let (future_fees, retained_bytes) = policy.quote()?;
    let retained_bytes =
        retained_bytes.checked_add(extra_retained_bytes).ok_or_else(|| invalid("GC2 original metadata retention overflows"))?;
    if future_fees > calendar.service_fee_budget {
        return Err(invalid("GC2 funded service budget cannot cover its future carrier units"));
    }
    let mut stages = Vec::with_capacity(STAGES);
    for (index, (window, bounds)) in terms.stages.iter().zip(&policy.stage).enumerate() {
        if window.earliest_daa <= context.daa_score
            || window.earliest_daa > window.deadline_daa
            || (index < 5 && window.deadline_daa >= grant.round.release_from_daa)
            || (index >= 5
                && (window.earliest_daa < grant.round.release_from_daa || window.deadline_daa >= grant.round.deadline_exclusive_daa))
        {
            return Err(invalid("GC2 dealer stages lie outside pre-share and certificate windows"));
        }
        stages.push(CarrierStage {
            envelope: &bounds.envelope,
            earliest_daa: window.earliest_daa,
            deadline_daa: window.deadline_daa,
            after_previous_daa: bounds.after_previous_daa,
            units: bounds.units,
            verification: bounds.verification_units,
            io: bounds.io_bytes,
            transport: bounds.transport_bytes,
        });
    }

    let positions = allocate(params, parent_daa, grant.round.slot, calendar, &stages, retained_bytes)?;
    Ok((positions, retained_bytes))
}

pub(super) fn selected_profile<'a>(
    params: &'a Params,
    daa: u64,
    policy: &FundingPolicy,
) -> io::Result<(&'a super::PalwStateParamsV2, super::gc2_dealer_reader::DealerProfile)> {
    let descriptor = params.isolated_gc2_dealer_descriptor();
    let descriptor = descriptor
        .filter(|d| (d.from_daa..d.enroll_until_daa).contains(&daa))
        .ok_or_else(|| invalid("GC2 dealer funding requires a pinned isolated profile"))?;
    let id = policy.id()?;
    let capacity = params
        .isolated_gc2_profile_at(daa)
        .filter(|profile| &profile.manifest().dealer == descriptor)
        .and_then(|profile| profile.capacity_at(daa))
        .filter(|capacity| capacity.funding_policy_id == id);
    if let Some(capacity) = capacity {
        // This only admits the exact active policy opening. The ordinary PLAN
        // and DEAL paths still authenticate its source, cohort and consent.
        if policy.shared != capacity.rules.shared {
            return Err(invalid("capacity funding policy differs from the adopted shared supply"));
        }
        policy.original_service_quote()?;
    } else if descriptor.capacity_policy != id
        && !(crate::palw_gc2::shared_court_schedule::selected(params, daa)
            && descriptor.capacity_policy == crate::palw_gc2::shared_court_schedule::predecessor_id()
            && crate::palw_gc2::shared_court_schedule::is_shared_id(id))
    {
        return Err(invalid("unadopted GC2 capacity policy opening"));
    }
    if let Some(activation) = params.isolated_gc2_profile_at(daa).and_then(|p| p.public_activation()) {
        if descriptor.capacity_policy != id || policy.shared != activation.rules.shared {
            return Err(invalid("public funding policy differs from the adopted descriptor or shared supply"));
        }
        policy.original_service_quote()?;
    }
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
        return Err(invalid("GC2 requires native ConsensusV2 funding"));
    };
    let genesis = params.genesis.hash;
    let network = crate::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(genesis));
    Ok((&bundle.state, descriptor.profile(genesis, network)?))
}

/// The native transition charges the exact same source accounting used by
/// legacy TB1 services, with a distinct GC2 reservation ID. This function
/// does not open an automatic refund or release at the active dealer cutoff.
pub(super) fn fold_dealer_funding(
    builder: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    point: &PalwBlockContextV2,
    funding: &AcceptedDealerFunding,
) -> Result<(), PalwStateV2Error> {
    let invalid = PalwStateV2Error::DeltaMismatch("GC2 dealer funding no longer matches its native transition");
    if &funding.context != point
        || parent.last_point().is_none_or(|ctx| ctx.block != funding.parent)
        || builder.state.kernel_route.as_ref().is_none_or(|route| {
            route.aux.contains_key(&(TABLE, row_key(CAPACITY_RESERVATION_PREFIX, funding.capacity.reservation)))
                || route.aux.contains_key(&(TABLE, row_key(FUNDING_USE, funding.record.terms.payment_budget)))
        })
    {
        return Err(invalid);
    }
    if let Some(checked) = &funding.selected_parent {
        use super::gc2_dealer_lifecycle::{conditional, plan2, selected_slots};
        let route = builder.state.kernel_route.as_ref().ok_or_else(|| invalid.clone())?;
        let id = funding.capacity.reservation;
        let pending = plan2::read_pending(route, id).map_err(|_| invalid.clone())?.ok_or_else(|| invalid.clone())?;
        let booking = conditional::read(route, id).map_err(|_| invalid.clone())?.ok_or_else(|| invalid.clone())?;
        let allocation = selected_slots::read(route, id).map_err(|_| invalid.clone())?.ok_or_else(|| invalid.clone())?;
        let signed = allocation.commitment().map_err(|_| invalid.clone())?;
        checked
            .recheck(&builder.state, point.daa_score, &pending.grant, &pending.policy, &booking, signed, Some(id), None)
            .map_err(|_| invalid.clone())?;
    }
    let principal = funding.record.principal_per_seat;
    for &bond in &funding.record.terms.bonds {
        if !builder.state.bond(&bond).is_some_and(|row| palw_bond_may_take_work_v2(row, builder.params.min_collateral_sompi))
            || builder.gate_room(&bond, point.daa_score, PalwRcoreGateV1::Work)? < u128::from(principal)
        {
            return Err(invalid);
        }
    }
    for &bond in &funding.record.terms.bonds {
        bmr1::common_tb1::reserve_service_seat(builder, funding.capacity.reservation, bond, principal)?;
    }
    if let Some(authorization) = &funding.freeze_authorization {
        if authorization.accepted_block != point.block
            || authorization.accepted_daa != point.daa_score
            || authorization.reservation != funding.capacity.reservation
            || authorization.transaction != funding.record.transaction
            || builder
                .state
                .kernel_route
                .as_ref()
                .is_none_or(|route| route.aux.contains_key(&(TABLE, row_key(consent::AUTHORIZATION_KEY, authorization.reservation))))
        {
            return Err(invalid);
        }
        builder.write_kernel_row_encoded_v1(
            TABLE,
            &row_key(consent::AUTHORIZATION_KEY, authorization.reservation),
            Some(authorization),
        )?;
    }
    bmr1::qf1::bind_service(builder, funding.capacity.reservation, point.daa_score)?;
    super::gc2_dealer_economic::bind_original_dealer_lots(builder, &funding.record)?;
    builder.write_kernel_row_encoded_v1(
        TABLE,
        &row_key(CAPACITY_RESERVATION_PREFIX, funding.capacity.reservation),
        Some(&funding.capacity),
    )?;
    builder.write_kernel_row_encoded_v1(TABLE, &row_key(FUNDING_KEY, funding.capacity.reservation), Some(&funding.record))?;
    builder.write_kernel_row_encoded_v1(
        TABLE,
        &row_key(FUNDING_USE, funding.record.terms.payment_budget),
        Some(&funding.capacity.reservation),
    )
}

fn row_key(prefix: &[u8], id: Hash64) -> Vec<u8> {
    [prefix, id.as_byte_slice()].concat()
}

fn commitment(domain: &[u8], value: &impl BorshSerialize) -> io::Result<Hash64> {
    Ok(Hash64::from_bytes(Sha3_512::new().chain_update(domain).chain_update(borsh::to_vec(value)?).finalize().into()))
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tx::TransactionOutpoint;

    #[test]
    fn reservation_identity_has_no_grant_cycle_and_consent_binds_both_roles() {
        let id = Hash64::from_u64_word;
        let mut terms = FundingTerms {
            parent: id(1),
            grant: Hash64::default(),
            reservation: Hash64::default(),
            capacity_policy: id(2),
            payment_budget: id(3),
            bonds: [4, 5, 6, 7].map(|n| PalwBondKeyV2(TransactionOutpoint::new(id(n), 0))),
            until_daa: 90,
            stages: [StageWindow { earliest_daa: 30, deadline_daa: 55 }; STAGES],
        };
        terms.reservation = terms.reservation_id(id(8), id(9)).unwrap();
        let first = terms.reservation;
        terms.grant = id(10);
        assert_eq!(terms.reservation_id(id(8), id(9)).unwrap(), first);
        let dealer = ml_dsa_87::generate_key_pair([1; 32]);
        let owner = ml_dsa_87::generate_key_pair([2; 32]);
        let message = terms.consent_message(0, &dealer.verification_key, &owner.verification_key).unwrap();
        let signature = ml_dsa_87::sign(&owner.signing_key, message.as_byte_slice(), CONSENT_DOMAIN, [3; 32]).unwrap();
        let wrong_role = terms.consent_message(1, &dealer.verification_key, &owner.verification_key).unwrap();
        assert!(ml_dsa_87::portable::verify(&owner.verification_key, wrong_role.as_byte_slice(), CONSENT_DOMAIN, &signature).is_err());
        // PLAN and funding can land on different selected parents. The stable
        // reservation survives that transition, but the original consent does not.
        let previous_parent = terms.parent;
        terms.parent = id(11);
        assert_eq!(terms.reservation_id(id(8), id(9)).unwrap(), first);
        let other_parent = terms.consent_message(0, &dealer.verification_key, &owner.verification_key).unwrap();
        assert!(
            ml_dsa_87::portable::verify(&owner.verification_key, other_parent.as_byte_slice(), CONSENT_DOMAIN, &signature).is_err()
        );
        terms.parent = previous_parent;
        terms.until_daa += 1;
        assert_ne!(terms.reservation_id(id(8), id(9)).unwrap(), first);
        let wrong_deadline = terms.consent_message(0, &dealer.verification_key, &owner.verification_key).unwrap();
        assert!(
            ml_dsa_87::portable::verify(&owner.verification_key, wrong_deadline.as_byte_slice(), CONSENT_DOMAIN, &signature).is_err()
        );
    }
}

crate::palw_native_resource_v1::native_struct!(AcceptedDealerFunding; parent, context, capacity, record, freeze_authorization, selected_parent);
crate::palw_native_resource_v1::native_struct!(FundingRecord; transaction, terms, positions, principal_per_seat, retained_bytes);
crate::palw_native_resource_v1::native_struct!(FundingTerms; parent, grant, reservation, capacity_policy, payment_budget, bonds, until_daa, stages);
crate::palw_native_resource_v1::native_struct!(StageWindow; earliest_daa, deadline_daa);

crate::palw_native_resource_v1::native_struct!(FundingPolicy; dealer_principal, retention_after_certificate_daa, retained_extra_bytes, minimum_admission_fee, fees_per_service_unit, admission, shared, stage);
crate::palw_native_resource_v1::native_struct!(StagePolicy; envelope, units, after_previous_daa, verification_units, io_bytes, transport_bytes);

#[cfg(all(test, feature = "private-integration-config"))]
mod capacity_admission_tests;
