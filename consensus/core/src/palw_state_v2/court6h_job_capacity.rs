//! Prior funded job offers own their ms Court service before EXEC exists.
//! Rekeying preserves the same allocation; no DAA reservation is reinterpreted.
use super::*;
#[path = "court6h_scope_review.rs"]
mod scope_review;
#[path = "court6h_shared_stock.rs"]
mod shared_stock;
use crate::palw_tb1::common_role::handover::generation::shared_job_capacity_at;
use crate::palw_fast_final600::offer::JobOfferV1;
use crate::palw_state_v2::fast_jobs::{ClaimCapacityHold, JobPhaseV1};
use crate::palw_tb1::winner_capacity::{ServiceVector, fast_court::FastCourtPolicyV1};

pub(super) const BOOK: &[u8] = b"fast600/job-court-book/v1/";
pub(super) const ACTIVE: &[u8] = b"fast600/job-court-active/v1/";
pub(super) const END: &[u8] = b"fast600/job-court-end/v1/";
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
struct Book {
    version: u16,
    offer: Hash64,
    lease: Hash64,
    profile: Hash64,
    sequence: u64,
    accepted: Hash64,
    start_ms: u64,
    phase: u16,
    policy: FastCourtPolicyV1,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
enum End {
    Rebound { claim: Hash64, block: Hash64 },
    Unused { block: Hash64 },
}
fn book(state: &PalwChainStateV2, id: Hash64) -> io::Result<Option<Book>> {
    let Some(route) = state.kernel_route.as_ref() else { return Ok(None) };
    let Some(b) = read::<Book>(route, BOOK, id)? else { return Ok(None) };
    let offer = state.fast_cycle_offer(id)?.ok_or_else(invalid)?;
    let lease = state.fast_cycle_lease(b.lease)?.ok_or_else(invalid)?;
    if b.version != 1
        || b.offer != id
        || b.lease != offer.offer.lease
        || b.profile != offer.offer.profile
        || b.sequence != offer.offer.cycle_sequence
        || b.accepted != offer.accepted.block
        || b.policy != lease.profile.court
        || b.start_ms != lease.profile.cycle_start(b.sequence).map_err(|_| invalid())?
        || b.phase >= b.policy.max_active_claims
    {
        return Err(invalid());
    }
    Ok(Some(b))
}
pub(super) fn pending_load(state: &PalwChainStateV2) -> io::Result<(usize, ServiceVector)> {
    let Some(route) = state.kernel_route.as_ref() else { return Ok((0, ServiceVector::default())) };
    let mut count = 0usize;
    let mut used = ServiceVector::default();
    for ((_, k), raw) in route.aux.range((TABLE, ACTIVE.to_vec())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(ACTIVE)) {
        if k.len() != ACTIVE.len() + 64 || !borsh::from_slice::<bool>(raw)? {
            return Err(invalid());
        }
        let id = Hash64::from_bytes(k[ACTIVE.len()..].try_into().map_err(|_| invalid())?);
        let b = book(state, id)?.ok_or_else(invalid)?;
        if read::<End>(route, END, id)?.is_some() {
            return Err(invalid());
        }
        count = count.checked_add(1).ok_or_else(invalid)?;
        if count > usize::from(b.policy.max_active_claims) || count > 256 {
            return Err(invalid());
        }
        used = add_service(used, b.policy.per_turn)?;
        if !fits_service(used, b.policy.aggregate_per_interval) {
            return Err(invalid());
        }
    }
    Ok((count, used))
}
fn free_phase(state: &PalwChainStateV2, policy: FastCourtPolicyV1) -> io::Result<u16> {
    let mut used = std::collections::BTreeSet::new();
    if let Some(route) = state.kernel_route.as_ref() {
        for ((_, k), _) in route.aux.range((TABLE, ACTIVE.to_vec())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(ACTIVE)) {
            let id = Hash64::from_bytes(k[ACTIVE.len()..].try_into().map_err(|_| invalid())?);
            let b = book(state, id)?.ok_or_else(invalid)?;
            if !used.insert(b.phase) {
                return Err(invalid());
            }
        }
        for ((_, k), _) in
            route.aux.range((TABLE, ACTIVE_SERVICE.to_vec())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(ACTIVE_SERVICE))
        {
            let claim = Hash64::from_bytes(k[ACTIVE_SERVICE.len()..].try_into().map_err(|_| invalid())?);
            let c = checked_contract(route, claim)?.ok_or_else(invalid)?;
            if !used.insert(c.service_phase) {
                return Err(invalid());
            }
        }
    }
    (0..policy.max_active_claims).find(|p| !used.contains(p)).ok_or_else(invalid)
}
pub(super) fn booked_phase(state: &PalwChainStateV2, terms: &CycleTermsV1) -> io::Result<u16> {
    let offer = state.fast_cycle_offer_for_terms(terms)?.ok_or_else(invalid)?;
    Ok(book(state, offer.id())?.ok_or_else(invalid)?.phase)
}
fn prospective_book(state:&PalwChainStateV2,point:&PalwBlockContextV2,offer:&JobOfferV1)->io::Result<Book> {
    let lease=state.fast_cycle_lease(offer.lease)?.ok_or_else(invalid)?;
    offer.validate(&lease.profile).map_err(|_|invalid())?;
    let policy=lease.profile.court;
    policy.check_native_terms(offer.job.court,offer.job.local,offer.job.split,policy.per_turn).map_err(|_|invalid())?;
    Ok(Book{version:1,offer:offer.id(),lease:offer.lease,profile:offer.profile,sequence:offer.cycle_sequence,
        accepted:point.block,start_ms:lease.profile.cycle_start(offer.cycle_sequence).map_err(|_|invalid())?,
        phase:free_phase(state,policy)?,policy})
}
/// The same concrete Book and ACTIVE rows as native reservation, including
/// kernel framing. Existing bytes are subtracted; this is no service authority.
pub(in crate::palw_state_v2) fn job_capacity_row_growth(state:&PalwChainStateV2,point:&PalwBlockContextV2,offer:&JobOfferV1)
    ->io::Result<u64> {
    let record=prospective_book(state,point,offer)?;
    let mut growth=0i128;
    for (k,n) in [(key(BOOK,offer.id()),borsh::object_length(&record)?),(key(ACTIVE,offer.id()),borsh::object_length(&true)?)] {
        let next=9usize.checked_add(k.len()).and_then(|v|v.checked_add(n)).ok_or_else(invalid)?;
        let old=state.kernel_route.as_ref().and_then(|r|r.aux.get(&(TABLE,k.clone())))
            .map(|raw|9usize.checked_add(k.len()).and_then(|v|v.checked_add(raw.len())).ok_or_else(invalid)).transpose()?.unwrap_or(0);
        growth=growth.checked_add(next as i128-old as i128).ok_or_else(invalid)?;
    }
    u64::try_from(growth.max(0)).map_err(|_|invalid())
}
/// Shared read-only capacity gate for unsigned preparation and native booking.
/// The signed owner/point and row mutation remain exclusive to the fold below.
/// `native` comes from the same configured Court slice in both callers; no TB1
/// or ordinary protected supply is added by this projection.
pub(in crate::palw_state_v2) fn job_capacity_hold(
    state: &PalwChainStateV2,
    daa: u64,
    policy: FastCourtPolicyV1,
    native: ServiceVector,
) -> Result<Option<ClaimCapacityHold>, PalwStateV2Error> {
    projected_hold(state, daa, policy, native, 1)
}

// A batch preview shares all existing owners and legacy reservations.
// Admission still calls this with exactly one Job per ordered transition.
fn projected_hold(
    state: &PalwChainStateV2, daa: u64, policy: FastCourtPolicyV1, native: ServiceVector, jobs: usize,
) -> Result<Option<ClaimCapacityHold>, PalwStateV2Error> {
    projected_hold_at(state, daa, policy, native, jobs, false)
}

fn projected_hold_at(
    state: &PalwChainStateV2, daa: u64, policy: FastCourtPolicyV1, native: ServiceVector, jobs: usize, shared: bool,
) -> Result<Option<ClaimCapacityHold>, PalwStateV2Error> {
    if jobs == 0 || jobs > MAX_ACTIVE_SCAN { return Err(bad("invalid Job projection size")); }
    policy.validate().map_err(bad)?;
    let (count, used) = state.fast_court_reserved_service().map_err(bad)?;
    let (legacy, marker) = state.fast_court_legacy_service(daa).map_err(bad)?;
    let mut after = used;
    for _ in 0..jobs {
        after = add_service(after, policy.per_turn).map_err(bad)?;
    }
    if marker { return Ok(Some(ClaimCapacityHold::Legacy)); }
    if jobs > usize::from(policy.max_active_claims).saturating_sub(count) {
        return Ok(Some(ClaimCapacityHold::Count { used: count, limit: policy.max_active_claims }));
    }
    for (name, demand, limit) in [
        ("Court interval",after,policy.aggregate_per_interval),
        ("shared native service",add_service(legacy,after).map_err(bad)?,native),
    ] {
        if !fits_service(demand,limit) {
            return Ok(Some(ClaimCapacityHold::Service {
                scope: name,
                compute: demand.compute_mass.saturating_sub(limit.compute_mass),
                transient: demand.transient_mass.saturating_sub(limit.transient_mass),
                verification: demand.verification_units.saturating_sub(limit.verification_units),
            }));
        }
    }
    if shared {
        return shared_stock::material_hold(
            state.winner_work_material_totals(daa).map_err(bad)?,
            state.fast_job_shared_stock(daa).map_err(bad)?,
            policy.work_material_cap().map_err(bad)?,
            policy.network_stock_bytes,
            jobs,
        );
    }
    let bytes = state.winner_material_shortfall(
        daa, std::iter::repeat_n(policy.work_material_cap().map_err(bad)?, jobs), Some(policy.network_stock_bytes),
    ).map_err(bad)?;
    Ok((bytes != 0).then_some(ClaimCapacityHold::Material { bytes }))
}

pub(in crate::palw_state_v2) fn check_job_capacity(
    state: &PalwChainStateV2, daa: u64, policy: FastCourtPolicyV1, native: ServiceVector,
) -> Result<(), PalwStateV2Error> {
    match job_capacity_hold(state, daa, policy, native)? {
        Some(ClaimCapacityHold::Material { .. }) => Err(bad("insufficient winner material stock")),
        Some(hold) => Err(bad(hold)),
        None => Ok(()),
    }
}

pub(in crate::palw_state_v2) fn reserve_job_capacity(
    b: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    offer: &JobOfferV1,
    shared: bool,
) -> Result<(), PalwStateV2Error> {
    let accepted =
        b.state.fast_cycle_offer(offer.id()).map_err(bad)?.ok_or_else(|| bad("Court capacity needs accepted signed offer"))?;
    if &accepted.offer != offer || &accepted.accepted != point {
        return Err(bad("Court capacity offer is not this accepting native edge"));
    }
    let lease = b.state.fast_cycle_lease(offer.lease).map_err(bad)?.ok_or_else(|| bad("Court capacity lease missing"))?;
    offer.validate(&lease.profile).map_err(bad)?;
    let policy = lease.profile.court;
    policy.check_native_terms(offer.job.court, offer.job.local, offer.job.split, policy.per_turn).map_err(bad)?;
    let native = b.extras.winner_service_capacity.ok_or_else(|| bad("missing actual native Court supply"))?;
    // Re-evaluate on this ordered prefix, immediately before inserting
    // the one ACTIVE record. A parent preview is never a capacity grant.
    if shared {
        if let Some(hold) = projected_hold_at(&b.state, point.daa_score, policy, native, 1, true)? {
            return Err(bad(hold));
        }
    } else {
        super::check_job_capacity(&b.state, point.daa_score, policy, native)?;
    }
    let record=prospective_book(&b.state,point,offer).map_err(bad)?;
    let route = b.state.kernel_route.as_ref().ok_or_else(|| bad("missing route"))?;
    if read::<Book>(route, BOOK, offer.id()).map_err(bad)?.is_some() {
        return Err(bad("duplicate prior Court allocation"));
    }
    let stock_start = b.entries.len();
    b.write_kernel_row_encoded_v1(TABLE, &key(BOOK, offer.id()), Some(&record))?;
    b.write_kernel_row_encoded_v1(TABLE, &key(ACTIVE, offer.id()), Some(&true))?;
    super::super::fast_cycle::charge_retained_rows(b, offer.lease, stock_start)
}
pub(super) fn rekey(b: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2, c: &Contract) -> Result<(), PalwStateV2Error> {
    let offer = b
        .state
        .fast_cycle_offer_for_terms(&c.terms)
        .map_err(bad)?
        .ok_or_else(|| bad("Original has no authenticated prior Court offer"))?;
    let id = offer.id();
    let booked = book(&b.state, id).map_err(bad)?.ok_or_else(|| bad("Original lost its prior Court allocation"))?;
    if booked.policy != c.court
        || booked.profile != c.terms.profile
        || booked.start_ms != c.terms.cycle_start_ms
        || booked.phase != c.service_phase
        || !matches!(offer.phase,JobPhaseV1::ExecBound{close,reservation,..} if close==c.accepted_anchor&&reservation==c.accepted_reservation)
    {
        return Err(bad("Original does not consume its actual prior/native Court capacity"));
    }
    let route = b.state.kernel_route.as_ref().ok_or_else(|| bad("missing route"))?;
    if read::<bool>(route, ACTIVE, id).map_err(bad)? != Some(true) || read::<End>(route, END, id).map_err(bad)?.is_some() {
        return Err(bad("Court offer capacity already consumed or released"));
    }
    let stock_start = b.entries.len();
    b.write_kernel_row(TABLE, key(ACTIVE, id), None)?;
    b.write_kernel_row_encoded_v1(TABLE, &key(END, id), Some(&End::Rebound { claim: c.claim, block: point.block }))?;
    b.write_kernel_row_encoded_v1(TABLE, &key(ACTIVE_SERVICE, c.claim), Some(&true))?;
    b.write_kernel_row_encoded_v1(TABLE, &key(ACTIVE_STOCK, c.claim), Some(&true))?;
    super::super::fast_cycle::charge_retained_rows(b, booked.lease, stock_start)
}
/// Call after writing the native unexecuted/unused offer result. It can never
/// refund a rebound claim or an Original whose fee was actually accepted.
pub(in crate::palw_state_v2) fn release_job_capacity(
    b: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    offer: &JobOfferV1,
) -> Result<(), PalwStateV2Error> {
    let id = offer.id();
    let accepted = b.state.fast_cycle_offer(id).map_err(bad)?.ok_or_else(|| bad("missing unused Court offer"))?;
    let booked = book(&b.state, id).map_err(bad)?.ok_or_else(|| bad("missing unused Court booking"))?;
    if accepted.original_fee_paid.is_some()
        || !(matches!(accepted.phase, JobPhaseV1::Unexecuted { .. }) || accepted.original_fee_released)
    {
        return Err(bad("Court capacity remains owned by a funded live job"));
    }
    let route = b.state.kernel_route.as_ref().ok_or_else(|| bad("missing route"))?;
    if let Some(end) = read::<End>(route, END, id).map_err(bad)? {
        return if matches!(end, End::Unused { .. }) { Ok(()) } else { Err(bad("cannot release an executed Court allocation")) };
    }
    if read::<bool>(route, ACTIVE, id).map_err(bad)? != Some(true) {
        return Err(bad("missing unused Court capacity owner"));
    }
    let stock_start = b.entries.len();
    b.write_kernel_row(TABLE, key(ACTIVE, id), None)?;
    b.write_kernel_row_encoded_v1(TABLE, &key(END, id), Some(&End::Unused { block: point.block }))?;
    super::super::fast_cycle::charge_retained_rows(b, booked.lease, stock_start)
}
impl PalwChainStateV2 {
    /// Read-only common service and material projection at the committed
    /// parent. Individual lease stock, timing, collateral and fees still
    /// require the exact live offer checks at signing and native admission.
    pub fn check_parallel_job_room(
        &self, params: &crate::config::params::Params, profile_id: Hash64, sequence: u64, jobs: usize,
    ) -> io::Result<usize> {
        let daa = self.last_point().ok_or(io::ErrorKind::WouldBlock)?.daa_score;
        let profile = params.palw_fast_final600_at(daa).filter(|p| p.id() == profile_id && p.review.is_some())
            .ok_or_else(|| io::Error::other("parallel Job profile not active at selected parent"))?;
        let limit = usize::try_from(profile.max_jobs_per_cycle).map_err(io::Error::other)?;
        let used = self.fast_cycle_profile_occupancy(&profile, sequence, limit)?.len();
        if jobs > limit.saturating_sub(used) {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, format!("cycle occupancy {used}/{limit}, requested {jobs}")));
        }
        let native = params.palw_winner_service_capacity_at(daa).ok_or_else(invalid)?;
        match projected_hold_at(self, daa, profile.court, native, jobs, shared_job_capacity_at(params, daa))
            .map_err(io::Error::other)? {
            None => Ok(used),
            Some(ClaimCapacityHold::Count { used, limit }) => Err(io::Error::new(io::ErrorKind::WouldBlock,
                format!("Court phases {used}/{limit}, requested {jobs}"))),
            Some(other) => Err(other.into_error()),
        }
    }

    /// Validate the original Job booking before Original, or its immutable
    /// transfer to this exact Claim afterwards. The returned bool distinguishes
    /// an actual Claim owner from an unconsumed prior Job booking.
    pub fn check_fast_job_court_owner(&self,offer:Hash64,reservation:Hash64,claim:Hash64)->io::Result<bool> {
        let booked=book(self,offer)?.ok_or_else(invalid)?;
        let accepted=self.fast_cycle_offer(offer)?.ok_or_else(invalid)?;
        let JobPhaseV1::ExecBound{close,reservation:held,..}=accepted.phase else{return Err(invalid())};
        if held!=reservation || claim==Hash64::default(){return Err(invalid())}
        let route=self.kernel_route.as_ref().ok_or_else(invalid)?;
        match read::<End>(route,END,offer)? {
            None if read::<bool>(route,ACTIVE,offer)?==Some(true)
                && !accepted.original_fee_released && accepted.original_fee_paid.is_none()=>Ok(false),
            Some(End::Rebound{claim:owner,block}) if owner==claim=>{
                let c=checked_contract(route,claim)?.ok_or_else(invalid)?;
                if read::<bool>(route,ACTIVE,offer)?.is_some() || c.accepted_reservation!=reservation
                    || c.accepted_anchor!=close || c.terms.funding_reservation!=accepted.reward_reservation
                    || c.terms.profile!=booked.profile || c.service_phase!=booked.phase
                    || block==Hash64::default() {return Err(invalid())}
                Ok(true)
            }
            _=>Err(invalid()),
        }
    }

    pub(crate) fn fast_court_reserved_stock(&self) -> io::Result<(u128, u128)> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok((0, 0)) };
        let mut pending = 0u128;
        let mut held = 0u128;
        let mut count = 0usize;
        for ((_, k), _) in route.aux.range((TABLE, ACTIVE.to_vec())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(ACTIVE)) {
            count += 1;
            if count > 256 {
                return Err(invalid());
            }
            let id = Hash64::from_bytes(k[ACTIVE.len()..].try_into().map_err(|_| invalid())?);
            pending = pending
                .checked_add(u128::from(book(self, id)?.ok_or_else(invalid)?.policy.work_material_cap().map_err(|_| invalid())?))
                .ok_or_else(invalid)?;
        }
        for ((_, k), raw) in
            route.aux.range((TABLE, ACTIVE_STOCK.to_vec())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(ACTIVE_STOCK))
        {
            count += 1;
            if count > 256 || !borsh::from_slice::<bool>(raw)? {
                return Err(invalid());
            }
            let claim = Hash64::from_bytes(k[ACTIVE_STOCK.len()..].try_into().map_err(|_| invalid())?);
            let c = checked_contract(route, claim)?.ok_or_else(invalid)?;
            if read::<PayloadReleaseReceiptV1>(route, RELEASE, claim)?.is_some() {
                return Err(invalid());
            }
            held = held.checked_add(u128::from(c.court.work_material_cap().map_err(|_| invalid())?)).ok_or_else(invalid)?;
        }
        Ok((pending, held))
    }
    pub(crate) fn fast_court_native_demand_fits(
        &self,
        terms: &CycleTermsV1,
        material: u64,
        service: ServiceVector,
    ) -> io::Result<bool> {
        let Some(offer) = self.fast_cycle_offer_for_terms(terms)? else { return Ok(false) };
        let b = book(self, offer.id())?.ok_or_else(invalid)?;
        Ok(material > 0
            && material <= b.policy.work_material_cap().map_err(|_| invalid())?
            && fits_service(service, b.policy.per_turn))
    }

    pub(crate) fn fast_court_owns_reservation(&self, reservation: Hash64) -> io::Result<bool> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(false) };
        for ((_, k), _) in
            route.aux.range((TABLE, ACTIVE.to_vec())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(ACTIVE)).take(257)
        {
            let id = Hash64::from_bytes(k[ACTIVE.len()..].try_into().map_err(|_| invalid())?);
            book(self, id)?.ok_or_else(invalid)?;
            let offer = self.fast_cycle_offer(id)?.ok_or_else(invalid)?;
            if matches!(offer.phase,JobPhaseV1::ExecBound{reservation:r,..}if r==reservation) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
pub(super) fn owns(k: &[u8]) -> bool {
    [BOOK, ACTIVE, END].iter().any(|p| k.starts_with(p))
}
pub(super) fn check_delta(k: &[u8], old: &Option<Vec<u8>>, new: &Option<Vec<u8>>) -> Result<(), PalwStateV2Error> {
    let prefix = [BOOK, ACTIVE, END].into_iter().find(|p| k.starts_with(p)).ok_or_else(|| bad("unknown prior Court capacity key"))?;
    if k.len() != prefix.len() + 64 || if prefix == ACTIVE { old.is_some() == new.is_some() } else { old.is_some() || new.is_none() } {
        return Err(bad("invalid immutable prior Court capacity transition"));
    }
    Ok(())
}
pub(super) fn validate_snapshot(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    for ((_, k), raw) in route.aux.range((TABLE, BOOK.to_vec())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(BOOK)) {
        let id = Hash64::from_bytes(k[BOOK.len()..].try_into().map_err(|_| invalid())?);
        let b: Book = borsh::from_slice(raw)?;
        b.policy.validate().map_err(|_| invalid())?;
        let offer = super::super::fast_jobs::offer_from_route(route, id)?.ok_or_else(invalid)?;
        let lease = super::super::fast_cycle::lease_from_route(route, b.lease)?.ok_or_else(invalid)?;
        if b.version != 1
            || b.offer != id
            || b.accepted != offer.accepted.block
            || b.lease != offer.offer.lease
            || b.profile != offer.offer.profile
            || b.sequence != offer.offer.cycle_sequence
            || b.policy != lease.profile.court
            || b.phase >= b.policy.max_active_claims
            || b.start_ms != lease.profile.cycle_start(b.sequence).map_err(|_| invalid())?
        {
            return Err(invalid());
        }
        let active = read::<bool>(route, ACTIVE, id)?;
        let end = read::<End>(route, END, id)?;
        if active != end.is_none().then_some(true) {
            return Err(invalid());
        }
        if let Some(End::Unused { block }) = end {
            if block == Hash64::default()
                || offer.original_fee_paid.is_some()
                || !(matches!(offer.phase, JobPhaseV1::Unexecuted { .. }) || offer.original_fee_released)
            {
                return Err(invalid());
            }
        }
        if let Some(End::Rebound { claim, block }) = end {
            let c = checked_contract(route, claim)?.ok_or_else(invalid)?;
            if block != c.original_block
                || b.profile != c.terms.profile
                || b.sequence != c.terms.cycle_sequence
                || b.start_ms != c.terms.cycle_start_ms
                || b.policy != c.court
                || b.phase != c.service_phase
            {
                return Err(invalid());
            }
        }
    }
    for p in [ACTIVE, END] {
        for ((_, k), _) in route.aux.range((TABLE, p.to_vec())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(p)) {
            let id = Hash64::from_bytes(k[p.len()..].try_into().map_err(|_| invalid())?);
            if read::<Book>(route, BOOK, id)?.is_none() {
                return Err(invalid());
            }
        }
    }
    Ok(())
}
pub(super) fn finish_delta(state: &PalwChainStateV2, delta: &PalwStateDeltaV2) -> io::Result<()> {
    let Some(route) = state.kernel_route.as_ref() else { return Ok(()) };
    let mut touched = std::collections::BTreeSet::new();
    for entry in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, .. } = entry else { continue };
        let Some(prefix) = [BOOK, ACTIVE, END].into_iter().find(|p| k.starts_with(p)) else { continue };
        touched.insert(Hash64::from_bytes(k[prefix.len()..].try_into().map_err(|_| invalid())?));
    }
    for id in touched {
        if let Some(b) = book(state, id)? {
            let end = read::<End>(route, END, id)?;
            if read::<bool>(route, ACTIVE, id)? != end.is_none().then_some(true) {
                return Err(invalid());
            }
            if let Some(End::Rebound { claim, block }) = end {
                let c = checked_contract(route, claim)?.ok_or_else(invalid)?;
                if c.original_block != block || c.terms.profile != b.profile || c.service_phase != b.phase {
                    return Err(invalid());
                }
            }
            if matches!(end, Some(End::Unused { .. })) {
                let offer = state.fast_cycle_offer(id)?.ok_or_else(invalid)?;
                if offer.original_fee_paid.is_some()
                    || !(matches!(offer.phase, JobPhaseV1::Unexecuted { .. }) || offer.original_fee_released)
                {
                    return Err(invalid());
                }
            }
        } else if read::<bool>(route, ACTIVE, id)?.is_some() || read::<End>(route, END, id)?.is_some() {
            return Err(invalid());
        }
    }
    Ok(())
}
pub(super) fn scan<R: io::Read>(
    k: &[u8],
    r: &mut crate::palw_native_resource_v1::NativeWireReaderV1<R>,
) -> io::Result<crate::palw_native_resource_v1::NativeWireShapeV1> {
    let p = [BOOK, ACTIVE, END].into_iter().find(|p| k.starts_with(p)).ok_or_else(invalid)?;
    let n = r.remaining();
    if k.len() != p.len() + 64 || n == 0 || n > 4096 || p == ACTIVE && n != 1 {
        return Err(invalid());
    }
    r.skip(n).map(|_| Default::default())
}

#[cfg(test)]
mod capacity_preflight_tests {
    use super::*;
    use crate::palw_kernel_route_v1::{palw_kernel_route_policy_v1, PalwKernelRouteStateV1};
    use crate::palw_state_v2::palw_court_capacity_fold_v1::{WINNER_MATERIAL_BYTES, WINNER_SERVICE_WINDOW};

    // Retained native-row fixture only. It grants no Job, lease or admission
    // authority and uses the same legacy service/stock codecs as their owner.
    fn legacy_window(first: u64, last: u64, deadline: u64, bytes: u64) -> PalwChainStateV2 {
        let h = Hash64::from_u64_word;
        let reservation = h(501);
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(41), h(42)), None, Default::default());
        let window = [WINNER_SERVICE_WINDOW.as_slice(), &deadline.to_be_bytes(), reservation.as_byte_slice()].concat();
        let material = [WINNER_MATERIAL_BYTES.as_slice(), reservation.as_byte_slice()].concat();
        route.aux.insert((TABLE, window), borsh::to_vec(&(first, last)).unwrap());
        route.aux.insert((TABLE, material), borsh::to_vec(&bytes).unwrap());
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(route);
        state
    }

    #[test]
    fn selected_batch_respects_inherited_shared_limit_and_releases_only_after_deadline() {
        let policy = crate::palw_tb1::winner_capacity::fast_court::test_policy();
        let native = policy.aggregate_per_interval;
        let bytes = policy.work_material_cap().unwrap();
        let limit = crate::palw_gc2::shared_court_schedule::SHARED_SUPPLY.retained_bytes;
        // The old service window elapsed, but its material still owns all
        // except one share under the smaller shared ceiling.
        assert!(limit + bytes <= policy.network_stock_bytes);
        let mut state = legacy_window(5, 9, 18, limit - bytes);
        assert!(projected_hold_at(&state, 10, policy, native, 1, true).is_err());
        assert_eq!(projected_hold(&state, 10, policy, native, 2).unwrap(), None);
        state.last_point = Some(PalwBlockContextV2 { block: Hash64::from_u64_word(3), blue_score: 9, daa_score: 10, subsidy: 0 });
        let before = state.kernel_route.clone();
        assert_eq!(projected_hold_at(&state, 10, policy, native, 1, true).unwrap(), None);
        assert_eq!(projected_hold_at(&state, 18, policy, native, 2, true).unwrap(),
            Some(ClaimCapacityHold::SharedMaterial { bytes: bytes.into() }));
        assert_eq!(projected_hold_at(&state, 19, policy, native, 2, true).unwrap(), None);
        assert_eq!(state.kernel_route, before);
    }

    #[test]
    fn parallel_jobs_share_all_native_axes_and_cannot_reuse_the_last_material_slot() {
        let mut policy = crate::palw_tb1::winner_capacity::fast_court::test_policy();
        let state = PalwChainStateV2::genesis();
        let native = policy.aggregate_per_interval;
        assert!(projected_hold(&state, 10, policy, native, 0).is_err());
        assert_eq!(projected_hold(&state, 10, policy, native, 2).unwrap(), None);
        for axis in 0..3 {
            let mut one = native;
            match axis {
                0 => one.compute_mass = policy.per_turn.compute_mass,
                1 => one.transient_mass = policy.per_turn.transient_mass,
                _ => one.verification_units = policy.per_turn.verification_units,
            }
            assert_eq!(job_capacity_hold(&state, 10, policy, one).unwrap(), None);
            assert!(matches!(projected_hold(&state, 10, policy, one, 2).unwrap(),
                Some(ClaimCapacityHold::Service { scope: "shared native service", .. })));
        }
        let cap = policy.work_material_cap().unwrap();
        let retained = legacy_window(5, 9, 18, policy.network_stock_bytes - cap);
        let before = retained.kernel_route.clone();
        assert_eq!(job_capacity_hold(&retained, 10, policy, native).unwrap(), None);
        assert_eq!(projected_hold(&retained, 10, policy, native, 2).unwrap(),
            Some(ClaimCapacityHold::Material { bytes: cap.into() }));
        assert_eq!(retained.kernel_route, before);
        policy.max_active_claims = 1;
        assert_eq!(projected_hold(&state, 10, policy, native, 2).unwrap(), Some(ClaimCapacityHold::Count { used: 0, limit: 1 }));
    }

    #[test]
    fn unsigned_capacity_preserves_unquantified_legacy_service_and_original_cutoff() {
        let policy = crate::palw_tb1::winner_capacity::fast_court::test_policy();
        let state = legacy_window(5, 12, 18, 1);
        let before = state.kernel_route.clone();
        assert_eq!(state.fast_court_legacy_service(12).unwrap().1, true);
        assert_eq!(job_capacity_hold(&state, 12, policy, policy.aggregate_per_interval).unwrap(), Some(ClaimCapacityHold::Legacy));
        assert!(check_job_capacity(&state, 12, policy, policy.aggregate_per_interval).is_err());
        assert_eq!(state.fast_court_legacy_service(13).unwrap().1, false);
        check_job_capacity(&state, 13, policy, policy.aggregate_per_interval).unwrap();
        assert_eq!(state.kernel_route, before, "capacity preview must preserve the original legacy rows");
    }

    #[test]
    fn unsigned_capacity_keeps_elapsed_service_stock_until_its_funded_deadline() {
        let policy = crate::palw_tb1::winner_capacity::fast_court::test_policy();
        let state = legacy_window(5, 9, 18, policy.network_stock_bytes);
        let before = state.kernel_route.clone();
        assert_eq!(state.fast_court_legacy_service(10).unwrap().1, false);
        assert_eq!(state.winner_work_material_totals(10).unwrap(), (u128::from(policy.network_stock_bytes), 0));
        let shortage = ClaimCapacityHold::Material { bytes: u128::from(policy.work_material_cap().unwrap()) };
        assert_eq!(job_capacity_hold(&state, 10, policy, policy.aggregate_per_interval).unwrap(), Some(shortage));
        assert_eq!(job_capacity_hold(&state, 19, policy, policy.aggregate_per_interval).unwrap(), None);
        let error = check_job_capacity(&state, 10, policy, policy.aggregate_per_interval).unwrap_err();
        assert!(error.to_string().contains("insufficient winner material stock"));
        assert!(check_job_capacity(&state, 18, policy, policy.aggregate_per_interval).is_err());
        check_job_capacity(&state, 19, policy, policy.aggregate_per_interval).unwrap();
        assert_eq!(state.kernel_route, before, "elapsed service must not release the separate material reservation");
    }

    #[test]
    fn unsigned_capacity_rejects_exhaustion_of_each_actual_native_service_axis() {
        let policy = crate::palw_tb1::winner_capacity::fast_court::test_policy();
        let state = PalwChainStateV2::genesis();
        check_job_capacity(&state, 10, policy, policy.per_turn).unwrap();
        for axis in 0..3 {
            let mut native = policy.per_turn;
            match axis {
                0 => native.compute_mass -= 1,
                1 => native.transient_mass -= 1,
                _ => native.verification_units -= 1,
            }
            assert_eq!(job_capacity_hold(&state, 10, policy, native).unwrap(), Some(ClaimCapacityHold::Service {
                scope: "shared native service", compute: u64::from(axis == 0),
                transient: u64::from(axis == 1), verification: u64::from(axis == 2),
            }));
            assert!(check_job_capacity(&state, 10, policy, native).is_err(), "native axis {axis}");
        }
        assert!(state.kernel_route.is_none(), "a read-only check cannot install a reservation table");
    }

    #[test]
    fn unsigned_capacity_counts_current_minimal_owners_against_count_and_aggregate() {
        let (state, retained) = super::super::tests::fixture(0);
        let policy = retained.court;
        let before = state.kernel_route.clone();
        assert_eq!(state.fast_court_reserved_service().unwrap().0, 1);
        check_job_capacity(&state, 30, policy, policy.aggregate_per_interval).unwrap();
        let mut bounded = policy;
        bounded.max_active_claims = 1;
        assert_eq!(job_capacity_hold(&state, 30, bounded, policy.aggregate_per_interval).unwrap(),
            Some(ClaimCapacityHold::Count { used: 1, limit: 1 }));
        assert!(check_job_capacity(&state, 30, bounded, policy.aggregate_per_interval).is_err());
        for axis in 0..3 {
            let mut bounded = policy;
            match axis {
                0 => bounded.aggregate_per_interval.compute_mass = policy.per_turn.compute_mass,
                1 => bounded.aggregate_per_interval.transient_mass = policy.per_turn.transient_mass,
                _ => bounded.aggregate_per_interval.verification_units = policy.per_turn.verification_units,
            }
            bounded.validate().unwrap();
            assert!(check_job_capacity(&state, 30, bounded, policy.aggregate_per_interval).is_err(), "aggregate axis {axis}");
        }
        assert_eq!(state.kernel_route, before, "native current-owner accounting is read-only");
    }
}
