//! Isolated GC2 dealer plan acceptance and its proven unactivated terminal.
//! Selected authenticated duties endorse a separate GC2 plan. A sponsor's
//! signature authorizes locking only its already funded native outputs.

use super::{
    PalwBlockContextV2, PalwBondKeyV2, PalwChainStateV2, PalwStateV2Error, TransitionBuilder, bmr1,
    gc2_dealer_fold::CAPACITY_RESERVATION_PREFIX,
    gc2_dealer_funding::{FUNDING_KEY, FundingRecord, FundingTerms, check_capacity_schedule, selected_profile},
    gc2_shared_calendar::{PENDING_FUNDING, PendingFunding, fee_lock_key},
    qf1_terminal_court::TABLE,
};
use crate::{
    Hash64,
    api::ConsensusApi,
    config::params::Params,
    mldsa87_primitives::{MLDSA87_PUBKEY_LEN, p2pkh_mldsa87_payload},
    palw_native_carriage_v22::NativeCarriageMassParamsV22,
    palw_tb1::{common_keys::channel_commitment, common_role::RoleSource},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{TransactionOutpoint, UtxoEntry, VerifiableTransaction},
};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_hashes::blake2b_512_address_payload;
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use sha3::{Digest, Sha3_512};
use std::{collections::BTreeSet, io};

pub mod event_stages;
pub mod plan2;
pub use event_stages::Gc2EventStageState;
pub mod selected_history;
pub(in crate::palw_state_v2) mod selected_slots;
pub use selected_slots::{ClaimQuotaProof, Gc2IdleOpportunity};
pub(super) mod conditional;
pub mod plan2_history;
pub(in crate::palw_state_v2) mod shared_supply;
pub(in crate::palw_state_v2) mod shared_units;
pub(super) mod source_parent;
use crate::palw_native_resource_v1::NativeRetainedV1;
pub use plan2::is_plan_payload;
use std::sync::Arc;

pub const TAG: &[u8; 8] = b"GC2PLAN1";
pub const SIGNATURE_DOMAIN: &[u8] = b"MISAKA/PALW/GC2/TB1/dealer-plan-consent/v1";
pub(super) const SLOT_USE: &[u8] = b"gc2/native-dealer-plan-used/v1/";
pub(super) const PLAN_COUNT: &[u8] = b"gc2/native-dealer-plan-count/v1";
pub(super) const UNACTIVATED_DUE: &[u8] = b"gc2/native-dealer-unactivated-due/v1/";
pub(super) const TERMINAL_RECEIPT: &[u8] = b"gc2/native-dealer-terminal/v1/";

#[derive(Clone, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize)]
pub struct DealerPlan {
    pub funding: PendingFunding,
    pub terms: FundingTerms,
    pub sponsor: [u8; MLDSA87_PUBKEY_LEN],
}

impl DealerPlan {
    pub fn payment_budget_id(&self) -> io::Result<Hash64> {
        digest(
            b"MISAKA/PALW/GC2/TB1/dealer-service-budget/v1",
            &(self.funding.grant.round.genesis, self.funding.grant.round.slot, &self.funding.fee_inputs, self.sponsor),
        )
    }

    pub fn message(&self) -> io::Result<Hash64> {
        digest(SIGNATURE_DOMAIN, self)
    }
}

/// A transient input sealed by the native signed carrier verifier.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AcceptedDealerPlan {
    context: PalwBlockContextV2,
    plan: Arc<NativeRetainedV1<DealerPlan>>,
    count: u32,
    authorization: Option<plan2::PlanAuthorizationV2>,
    conditional: Option<conditional::ConditionalBooking>,
    shared_units: Option<shared_units::BookedUnits>,
    selected: Option<selected_slots::SelectedBooking>,
    selected_parent: Option<selected_history::CheckedParent>,
}

#[allow(clippy::too_many_arguments)]
pub fn verify_dealer_plan(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    parent: Hash64,
    source: Hash64,
    context: &PalwBlockContextV2,
    carrier: &impl VerifiableTransaction,
    mut available: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
) -> io::Result<AcceptedDealerPlan> {
    if carrier.tx().subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
        return Err(invalid("invalid GC2 dealer plan carrier"));
    }
    let parsed = plan2::parse(&carrier.tx().payload)?;
    let plan = &*parsed.plan;
    let pending = &plan.funding;
    let terms = &plan.terms;
    let grant = &pending.grant;
    let (state_params, profile) = selected_profile(params, context.daa_score, &pending.policy)?;
    if let Some(full) = parsed.profile {
        let adopted =
            params.isolated_gc2_profile_at(context.daa_score).ok_or_else(|| invalid("PLAN2 requires an active full GC2 profile"))?;
        if adopted.id() != full || adopted.dealer_id() != profile.id {
            return Err(invalid("PLAN2 full and dealer scopes differ from the adopted profile"));
        }
        plan2::check_publication_capacity(&pending.policy)?;
    }
    if params.isolated_gc2_profile_at(context.daa_score).is_some() {
        pending.policy.check_freeze_consent_capacity()?;
    }
    let parent_point = state
        .last_point()
        .filter(|point| point.block == parent)
        .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "GC2 dealer plan parent unavailable"))?;
    let descriptor = params.isolated_gc2_dealer_descriptor().ok_or_else(|| invalid("GC2 plan has no isolated configuration"))?;
    grant.validate(profile, grant.round.slot.as_byte_slice())?;
    let original_end = grant
        .round
        .deadline_exclusive_daa
        .checked_add(pending.policy.retention_after_certificate_daa)
        .ok_or_else(|| invalid("GC2 original retention deadline overflows"))?;
    selected_history::check_version(
        params,
        native,
        state,
        source,
        terms.parent,
        context.daa_score,
        parsed.assignment.map(|s| s.version),
    )?;
    source_parent::verify(native, parsed.conditional, source, terms.parent, parent)?;
    crate::palw_gc2::shared_court_schedule::check_plan_source(
        params,
        native,
        terms.parent,
        parsed.conditional,
        terms.capacity_policy,
        context.daa_score,
    )?;
    if params
        .isolated_gc2_profile()
        .and_then(|p| p.capacity())
        .is_some_and(|capacity| capacity.funding_policy_id == terms.capacity_policy)
        && parsed.assignment.is_none_or(|a| a.version != plan2::EVENT_VERSION)
    {
        return Err(invalid("prospective capacity requires the signed PLAN6 event contract"));
    }
    if parsed.conditional {
        source_parent::check_original_bonds(native, source, state, &terms.bonds)?;
    }
    if terms.grant != grant.round.authorization
        || terms.reservation != terms.reservation_id(profile.genesis, grant.round.slot)?
        || terms.reservation != grant.reserved_capacity
        || terms.payment_budget != pending.payment_budget
        || terms.capacity_policy != pending.policy.id()?
        || pending.payment_budget != plan.fee_budget_for_assignment(parsed.conditional, parsed.assignment)?
        || pending.until_daa != original_end
        || terms.until_daa != original_end
        || context.blue_score >= grant.exchange_from_blue
        || context.daa_score >= grant.round.release_from_daa
        || !(1..=64).contains(&pending.fee_inputs.len())
        || pending.fee_inputs.windows(2).any(|pair| (pair[0].transaction_id, pair[0].index) >= (pair[1].transaction_id, pair[1].index))
    {
        return Err(invalid("GC2 dealer plan differs from the signed original assignment or fee budget"));
    }

    let check_cohort = |cohort_state: &PalwChainStateV2, at| -> io::Result<()> {
        let Some(RoleSource::Common(epoch)) = RoleSource::selected(cohort_state)? else {
            return Err(invalid("GC2 dealer plan requires the selected authenticated cohort"));
        };
        if let Some(capacity) = cohort_state.gc2_capacity()? {
            let new_cohort = epoch.epoch_number > capacity.rules.predecessor_generation;
            if (new_cohort
                && (terms.capacity_policy != capacity.funding_policy_id
                    || parsed.assignment.is_none_or(|a| a.version != plan2::EVENT_VERSION)))
                || (!new_cohort && terms.capacity_policy == capacity.funding_policy_id)
                || (epoch.epoch_number == capacity.rules.predecessor_generation + 1
                    && epoch.assignment != capacity.rules.first_assignment)
            {
                return Err(invalid("PLAN6 capacity policy differs from its original cohort contract"));
            }
        }
        if !epoch.authenticated_at(native, at)?
            || grant.authority_anchor != epoch.activated_at
            || grant.holder_keys != epoch.keys
            || grant.channel_keys.iter().any(|key| epoch.channels.iter().flatten().any(|old| *old == channel_commitment(key)))
        {
            return Err(invalid("GC2 plan uses a different cohort or another purpose's channel binding"));
        }
        Ok(())
    };
    check_cohort(state, parent)?;
    if parsed.conditional {
        native.palw_gc2_read_parent_state_v1(source, source, &mut |original| check_cohort(original, terms.parent))?;
    }
    let route = state.kernel_route.as_ref().ok_or_else(|| invalid("native GC2 plan storage unavailable"))?;
    let count: u32 = route.aux.get(&(TABLE, PLAN_COUNT.to_vec())).map(|row| borsh::from_slice(row)).transpose()?.unwrap_or(0);
    if count >= descriptor.max_trials || plan2::slot_reservation(route, grant.round.slot)?.is_some() {
        return Err(invalid("GC2 dealer slot already enrolled or isolated trial budget exhausted"));
    }
    let principal_inputs: BTreeSet<_> = terms.bonds.iter().copied().collect();
    let sponsor = MLDSA87VerificationKey::new(plan.sponsor);
    let payee = blake2b_512_address_payload(sponsor.as_slice());
    let fees = pending.fee_inputs.iter().try_fold(0u64, |sum, outpoint| {
        let entry = available(outpoint).ok_or_else(|| invalid("GC2 planned service funding is unavailable"))?;
        if principal_inputs.contains(&PalwBondKeyV2(*outpoint))
            || route.aux.contains_key(&(TABLE, fee_lock_key(outpoint)?))
            || p2pkh_mldsa87_payload(&entry.script_public_key) != Some(payee)
            || entry.is_coinbase
                && entry.block_daa_score.checked_add(params.coinbase_maturity()).is_none_or(|mature| mature > context.daa_score)
        {
            return Err(invalid("GC2 planned service funding is not mature unreserved sponsor property"));
        }
        sum.checked_add(entry.amount).ok_or_else(|| invalid("GC2 planned fees overflow"))
    })?;
    if principal_inputs.len() != terms.bonds.len() {
        return Err(invalid("GC2 plan repeats a dealer responsibility outpoint"));
    }
    for bond in &terms.bonds {
        let row = state.bond(bond).ok_or_else(|| invalid("GC2 planned dealer bond unavailable"))?;
        if !super::palw_bond_may_take_work_v2(row, state_params.min_collateral_sompi)
            || available(&bond.0).is_none_or(|entry| entry.amount < row.collateral)
        {
            return Err(invalid("GC2 planned dealer principal unavailable"));
        }
    }
    super::gc2_dealer_funding::check_admission_fee(
        carrier,
        route,
        &terms.bonds,
        &pending.fee_inputs,
        parsed.profile.is_some(),
        pending.policy.minimum_admission_fee,
    )?;
    NativeCarriageMassParamsV22::from_consensus_params(params)
        .check_transaction(&pending.policy.admission, carrier)
        .map_err(io::Error::other)?;
    let calendar = parsed
        .assignment
        .map(|signed| selected_history::check_plan(params, native, state, plan, context.daa_score, signed))
        .transpose()?;
    plan2::verify_assignment_signatures(plan, parsed.profile, parsed.conditional, parsed.assignment, parsed.signatures)?;
    let authorization = parsed
        .profile
        .map(|full| plan2::PlanAuthorizationV2::from_accepted(full, plan, carrier.id(), context, &carrier.tx().payload))
        .transpose()?;
    let (conditional, shared_units) = if parsed.conditional {
        let opening = authorization.as_ref().ok_or_else(|| invalid("PLAN3 lacks full profile consent"))?;
        let (booking, units) = conditional::ConditionalBooking::for_plan(params, state, context, plan, opening, fees)?;
        (Some(booking), units)
    } else {
        let prepared =
            NativeRetainedV1::try_from_clone_v1(pending).map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why.to_string()))?;
        let calendar = state.project_gc2_native_calendar(params, parent, prepared, fees)?;
        let extra = if parsed.profile.is_some() { plan2::PlanAuthorizationV2::RETAINED_BYTES } else { 0 };
        check_capacity_schedule(params, parent_point.daa_score, context, grant, terms, &pending.policy, &calendar.selected(), extra)?;
        (None, None)
    };
    let selected = calendar
        .as_ref()
        .map(|(allocation, _, parent_edge)| {
            let counts = std::array::from_fn(|i| pending.policy.stage[i].units);
            selected_slots::SelectedBooking::new(
                allocation,
                terms.reservation,
                allocation.commitment()?,
                counts,
                parent_edge.checked_add(1).ok_or_else(|| invalid("GC2 accepting edge overflows"))?,
                plan.fee_budget(true)?,
            )
        })
        .transpose()?;
    Ok(AcceptedDealerPlan {
        context: *context,
        plan: Arc::new(parsed.plan),
        count,
        authorization,
        conditional,
        shared_units,
        selected,
        selected_parent: calendar
            .map(|(layout, origin, edges)| {
                selected_history::CheckedParent::new(params, context.daa_score, origin, edges, layout.version)
            })
            .transpose()?,
    })
}

pub(super) fn fold_dealer_plan(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    plan: &AcceptedDealerPlan,
) -> Result<(), PalwStateV2Error> {
    let err = PalwStateV2Error::DeltaMismatch("GC2 dealer plan is stale or conflicts with selected funding");
    let pending = &plan.plan.funding;
    let slot = pending.grant.round.slot;
    let reservation = pending.grant.reserved_capacity;
    let route = builder.state.kernel_route.as_ref().ok_or_else(|| err.clone())?;
    let count: u32 = route
        .aux
        .get(&(TABLE, PLAN_COUNT.to_vec()))
        .map(|raw| borsh::from_slice(raw))
        .transpose()
        .map_err(|_| err.clone())?
        .unwrap_or(0);
    let shared =
        crate::palw_gc2::shared_court_schedule::is_shared_id_for_state(&builder.state, pending.policy.id().map_err(|_| err.clone())?)
            .map_err(|_| err.clone())?;
    if &plan.context != point
        || shared != (plan.shared_units.is_some() || plan.selected.is_some())
        || plan.selected.is_some() != plan.authorization.is_some_and(|a| plan2::uses_selected_funding(a.version))
        || plan.selected.is_some() != plan.selected_parent.is_some()
        || plan.selected.is_some() && plan.shared_units.is_some()
        || shared && plan.conditional.is_none()
        || route.aux.contains_key(&(TABLE, key(shared_units::PREFIX, reservation)))
        || count != plan.count
        || plan2::slot_reservation(route, slot).map_err(|_| err.clone())?.is_some()
        || route.aux.contains_key(&(TABLE, key(PENDING_FUNDING, reservation)))
    {
        return Err(err);
    }
    for outpoint in &pending.fee_inputs {
        if route.aux.contains_key(&(TABLE, fee_lock_key(outpoint).map_err(|_| err.clone())?)) {
            return Err(err);
        }
    }
    if let Some(authorization) = &plan.authorization {
        if authorization.accepted_block != point.block
            || authorization.accepted_daa != point.daa_score
            || authorization.reservation != reservation
            || authorization.grant != pending.grant.round.authorization
            || route.aux.contains_key(&(TABLE, key(plan2::AUTHORIZATION_KEY, reservation)))
        {
            return Err(err.clone());
        }
    }
    if let Some(units) = &plan.shared_units {
        let b = plan.conditional.as_ref().ok_or_else(|| err.clone())?;
        shared_supply::agreed_windows(&builder.state, point.daa_score, &pending.policy, b.stages(), b.retained_bytes(), None, units)
            .map_err(|_| err.clone())?;
    }
    if let (Some(selected), Some(parent)) = (&plan.selected, &plan.selected_parent) {
        let booking = plan.conditional.as_ref().ok_or_else(|| err.clone())?;
        let layout = selected.allocation().map_err(|_| err.clone())?;
        parent
            .recheck(
                &builder.state,
                point.daa_score,
                &pending.grant,
                &pending.policy,
                booking,
                selected.commitment(),
                None,
                Some(&layout),
            )
            .map_err(|_| err.clone())?;
    }
    if let Some(booking) = &plan.conditional {
        if !plan.authorization.is_some_and(|a| plan2::uses_conditional_funding(a.version))
            || route.aux.contains_key(&(TABLE, key(conditional::PREFIX, reservation)))
        {
            return Err(err.clone());
        }
        builder.write_kernel_row_encoded_v1(TABLE, &key(conditional::PREFIX, reservation), Some(booking))?;
    }
    if let Some(row) = &plan.selected {
        selected_slots::fold(builder, row)?;
    }
    if let Some(units) = &plan.shared_units {
        let unit_key = key(shared_units::PREFIX, reservation);
        builder.write_kernel_row_encoded_v1(TABLE, &unit_key, Some(units))?;
    }
    for outpoint in &pending.fee_inputs {
        builder.write_kernel_row_encoded_v1(
            TABLE,
            &fee_lock_key(outpoint).map_err(|_| err.clone())?,
            Some(&pending.payment_budget),
        )?;
    }
    if let Some(authorization) = &plan.authorization {
        builder.write_kernel_row_encoded_v1(TABLE, &key(plan2::AUTHORIZATION_KEY, reservation), Some(authorization))?;
    }
    builder.write_kernel_row_encoded_v1(TABLE, PLAN_COUNT, Some(&count.checked_add(1).ok_or(err)?))?;
    let prefix = if plan.authorization.is_some() { plan2::SLOT_USE_V2 } else { SLOT_USE };
    builder.write_kernel_row_encoded_v1(TABLE, &key(prefix, slot), Some(&reservation))?;
    builder.write_kernel_row_encoded_v1(TABLE, &key(PENDING_FUNDING, reservation), Some(pending))?;
    builder.write_kernel_row_encoded_v1(TABLE, &due_key(pending.until_daa, reservation), Some(&reservation))
}

/// An activated dealer is owned by the GC2 Court lifecycle. Remove it from
/// the unactivated-expiry queue before making the native active grant visible.
pub(super) fn mark_activated(
    builder: &mut TransitionBuilder<'_>,
    grant: &super::gc2_dealer_reader::DealerGrant,
) -> Result<(), PalwStateV2Error> {
    let err = PalwStateV2Error::DeltaMismatch("GC2 activated dealer has no accepted plan");
    let route = builder.state.kernel_route.as_ref().ok_or_else(|| err.clone())?;
    let pending: PendingFunding = route.aux_row(TABLE, &key(PENDING_FUNDING, grant.reserved_capacity)).ok_or_else(|| err.clone())?;
    let opening = plan2::opening(route, &pending).map_err(|_| err.clone())?;
    let due = due_key(pending.until_daa, grant.reserved_capacity);
    if pending.grant != *grant || !route.aux.contains_key(&(TABLE, due.clone())) {
        return Err(err);
    }
    if opening.is_some_and(|a| a.version == plan2::EVENT_VERSION)
        && builder.state.gc2_selected_service_status(grant.reserved_capacity).map_err(|_| err.clone())? != Some(true)
    {
        return Err(err);
    }
    if opening.is_some_and(|a| plan2::uses_conditional_funding(a.version)) {
        super::gc2_dealer_publication::fee_release::start(builder, &pending)?;
    }
    builder.write_kernel_row_encoded_v1::<Hash64>(TABLE, &due, None)
}

/// After the signed evidence deadline, prove that no active dealer duty was
/// ever accepted on this branch. Only this native terminal permits releasing
/// its untouched principal and unlocking its original future fee inputs.
pub(super) fn settle_unactivated(builder: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2) -> Result<(), PalwStateV2Error> {
    let err = PalwStateV2Error::DeltaMismatch("invalid GC2 unactivated terminal");
    let Some(route) = &builder.state.kernel_route else { return Ok(()) };
    // The existing TB1 cleanup budget admits one four-seat cohort per
    // transition. Advance the oldest deadline first and leave later locks.
    let Some(((_, due), raw)) = route
        .aux
        .range((TABLE, UNACTIVATED_DUE.to_vec())..)
        .next()
        .filter(|((table, key), _)| *table == TABLE && key.starts_with(UNACTIVATED_DUE))
    else {
        return Ok(());
    };
    let (deadline, identity) = due[UNACTIVATED_DUE.len()..].split_first_chunk::<8>().ok_or_else(|| err.clone())?;
    let deadline = u64::from_be_bytes(*deadline);
    if deadline >= point.daa_score {
        return Ok(());
    }
    let reservation: Hash64 = borsh::from_slice(raw).map_err(|_| err.clone())?;
    if identity != reservation.as_byte_slice() {
        return Err(err);
    }
    {
        let route = builder.state.kernel_route.as_ref().ok_or_else(|| err.clone())?;
        let pending_key = key(PENDING_FUNDING, reservation);
        let terminal_key = key(TERMINAL_RECEIPT, reservation);
        let funded_key = key(FUNDING_KEY, reservation);
        let pending: PendingFunding = route.aux_row(TABLE, &pending_key).ok_or_else(|| err.clone())?;
        let plan2_opening = plan2::opening(route, &pending).map_err(|_| err.clone())?;
        if pending.until_daa != deadline
            || pending.grant.reserved_capacity != reservation
            || builder.state.gc2_dealer_slot_was_activated(pending.grant.round.slot)
            || route.aux.contains_key(&(TABLE, terminal_key.clone()))
        {
            return Err(err);
        }
        for outpoint in &pending.fee_inputs {
            let lock = fee_lock_key(outpoint).map_err(|_| err.clone())?;
            if route.aux_row::<Hash64>(TABLE, &lock) != Some(pending.payment_budget) {
                return Err(err);
            }
        }
        let funded: Option<FundingRecord> =
            route.aux.get(&(TABLE, funded_key.clone())).map(|raw| borsh::from_slice(raw)).transpose().map_err(|_| err.clone())?;
        if funded.is_some() != route.aux.contains_key(&(TABLE, key(CAPACITY_RESERVATION_PREFIX, reservation))) {
            return Err(err);
        }
        if let Some(funded) = funded {
            if funded.terms.reservation != reservation || funded.terms.until_daa != deadline {
                return Err(err);
            }
            let clean = std::array::from_fn(|_| Vec::new());
            let lots = builder.state.audit_gc2_dealer_recoveries(reservation, point.daa_score, &clean).map_err(|_| err.clone())?;
            for seat in lots {
                bmr1::common_tb1::release_service_seat(builder, reservation, seat.owner, seat.bond, seat.remaining)?;
            }
            builder.write_kernel_row_encoded_v1::<FundingRecord>(TABLE, &funded_key, None)?;
            builder.write_kernel_row_encoded_v1::<super::gc2_dealer_funding::FreezeFundingAuthorization>(
                TABLE,
                &key(super::gc2_dealer_funding::consent::AUTHORIZATION_KEY, reservation),
                None,
            )?;
            builder.write_kernel_row_encoded_v1::<super::gc2_dealer_fold::DealerCapacityReservation>(
                TABLE,
                &key(CAPACITY_RESERVATION_PREFIX, reservation),
                None,
            )?;
        }
        for outpoint in &pending.fee_inputs {
            builder.write_kernel_row_encoded_v1::<Hash64>(TABLE, &fee_lock_key(outpoint).map_err(|_| err.clone())?, None)?;
        }
        if plan2_opening.is_some_and(|a| plan2::uses_selected_funding(a.version)) {
            selected_slots::remove(builder, reservation)?;
        } else if crate::palw_gc2::shared_court_schedule::is_shared_id_for_state(
            &builder.state,
            pending.policy.id().map_err(|_| err.clone())?,
        )
        .map_err(|_| err.clone())?
        {
            builder.write_kernel_row_encoded_v1::<shared_units::BookedUnits>(TABLE, &key(shared_units::PREFIX, reservation), None)?;
        }
        if plan2_opening.is_some_and(|a| plan2::uses_conditional_funding(a.version)) {
            builder.write_kernel_row_encoded_v1::<conditional::ConditionalBooking>(
                TABLE,
                &key(conditional::PREFIX, reservation),
                None,
            )?;
        }
        if plan2_opening.is_some() {
            builder.write_kernel_row_encoded_v1::<plan2::PlanAuthorizationV2>(
                TABLE,
                &key(plan2::AUTHORIZATION_KEY, reservation),
                None,
            )?;
        }
        builder.write_kernel_row_encoded_v1::<PendingFunding>(TABLE, &pending_key, None)?;
        builder.write_kernel_row_encoded_v1::<Hash64>(TABLE, &due_key(deadline, reservation), None)?;
        builder.write_kernel_row_encoded_v1(TABLE, &terminal_key, Some(&(deadline, point.daa_score, pending.payment_budget)))?;
    }
    Ok(())
}

fn due_key(deadline: u64, reservation: Hash64) -> Vec<u8> {
    [UNACTIVATED_DUE, &deadline.to_be_bytes(), reservation.as_byte_slice()].concat()
}

fn key(prefix: &[u8], id: Hash64) -> Vec<u8> {
    [prefix, id.as_byte_slice()].concat()
}

fn digest(domain: &[u8], body: &impl BorshSerialize) -> io::Result<Hash64> {
    Ok(Hash64::from_bytes(Sha3_512::new().chain_update(domain).chain_update(borsh::to_vec(body)?).finalize().into()))
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

crate::palw_native_resource_v1::native_struct!(DealerPlan; funding, terms, sponsor);
crate::palw_native_resource_v1::native_struct!(AcceptedDealerPlan; context, plan, count, authorization, conditional, shared_units, selected, selected_parent);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expiry_order_and_replay_identity_are_independent() {
        let a = Hash64::from_u64_word(1);
        let b = Hash64::from_u64_word(2);
        assert!(due_key(19, b) < due_key(20, a));
        assert_ne!(key(SLOT_USE, a), key(TERMINAL_RECEIPT, a));
        assert_ne!(due_key(19, a), due_key(19, b));
    }
}
