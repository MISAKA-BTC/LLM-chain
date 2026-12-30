//! Native ROLE release for assignments accepted under the V2 rule only.
//! The immutable binding remains after release. A live seat is either queued
//! on its original evidence deadline or withheld by its own pending case.
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1 as Route;
use crate::palw_state_v2::qf1_terminal_court::COMMON_CONFLICT_FILING;
use crate::palw_tb1::release_batch_carrier::common_conflict::{MAX_PAYLOAD, TAG, offence_id};
use sha3::{Digest, Sha3_512};

pub(in crate::palw_state_v2) const VERSION_V2: &[u8] = b"TB1/common-service-version/v2/";
pub(in crate::palw_state_v2) const DUE_V2: &[u8] = b"TB1/common-service-due/v2/";
type Version = (u64, [u64; 4], Hash64);
type Checked<T> = Result<T, PalwStateV2Error>;

fn version_key(id: Hash64) -> Vec<u8> {
    [VERSION_V2, id.as_byte_slice()].concat()
}

fn commitment(id: Hash64, accepted: u64, indices: [u64; 4], duty: &CommonServiceDuty) -> Checked<Hash64> {
    let body = borsh::to_vec(&(id, accepted, indices, duty)).map_err(|_| INVALID)?;
    Ok(Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(b"MISAKA/TB1/common-service-release/v2")
            .chain_update(body)
            .finalize()
            .into(),
    ))
}

fn id_from(bytes: &[u8]) -> Checked<Hash64> {
    Ok(Hash64::from_bytes(bytes.try_into().map_err(|_| INVALID)?))
}

fn read<T: borsh::BorshDeserialize>(route: &Route, key: Vec<u8>) -> Checked<Option<T>> {
    route
        .aux
        .get(&(TABLE, key))
        .map(|raw| borsh::from_slice(raw).map_err(|_| INVALID))
        .transpose()
}

fn present(route: &Route, id: Hash64) -> bool {
    route.aux.contains_key(&(TABLE, version_key(id)))
}

pub(super) fn record(builder: &mut TransitionBuilder<'_>, id: Hash64, accepted: u64, duty: &CommonServiceDuty) -> Checked<()> {
    let route = builder.state.kernel_route.as_ref().ok_or(INVALID)?;
    if present(route, id) {
        return Err(INVALID);
    }
    let mut indices = [0; 4];
    for (seat, &(_, bond)) in duty.seats.iter().enumerate() {
        let lot = builder.state.gc2_held_service_lot(id, bond).ok_or(INVALID)?;
        if lot.remaining != duty.exposure_sompi
            || lot.liability_until.is_some()
            || [false, true].iter().any(|&v| {
                route
                    .aux
                    .contains_key(&(TABLE, due(v, duty.evidence_until_exclusive, id, seat as u8)))
            })
        {
            return Err(INVALID);
        }
        indices[seat] = lot.index;
    }
    let row: Version = (accepted, indices, commitment(id, accepted, indices, duty)?);
    builder.write_kernel_row_encoded_v1(TABLE, &version_key(id), Some(&row))
}

struct Binding {
    id: Hash64,
    accepted: u64,
    indices: [u64; 4],
    duty: CommonServiceDuty,
}

fn binding(route: &Route, id: Hash64) -> Checked<Option<Binding>> {
    let Some((accepted, indices, hash)) = read::<Version>(route, version_key(id))? else {
        return Ok(None);
    };
    let duty: CommonServiceDuty = read(route, [ASSIGNMENT, id.as_byte_slice()].concat())?.ok_or(INVALID)?;
    if id == Hash64::default()
        || accepted >= duty.service_until_exclusive
        || duty.service_until_exclusive > duty.evidence_until_exclusive
        || duty.exposure_sompi == 0
        || indices.contains(&0)
        || hash != commitment(id, accepted, indices, &duty)?
        || duty
            .seats
            .iter()
            .enumerate()
            .any(|(n, &(owner, bond))| owner == Hash64::default() || duty.seats[..n].iter().any(|&(o, b)| owner == o || bond == b))
    {
        return Err(INVALID);
    }
    Ok(Some(Binding {
        id,
        accepted,
        indices,
        duty,
    }))
}

impl PalwChainStateV2 {
    /// Missing on legacy duties. A malformed version never falls back to V1.
    pub fn tb1_common_service_release_v2(&self, id: Hash64) -> Result<Option<(u64, [u64; 4])>, PalwStateV2Error> {
        let Some(route) = self.kernel_route.as_ref() else {
            return Ok(None);
        };
        Ok(binding(route, id)?.map(|b| (b.accepted, b.indices)))
    }
}

fn pending(route: &Route, id: Hash64, seat: u8) -> bool {
    let prefix = [OPEN_CASE, id.as_byte_slice(), &[seat]].concat();
    route
        .aux
        .range((TABLE, prefix.clone())..)
        .next()
        .is_some_and(|((t, k), _)| *t == TABLE && k.starts_with(&prefix))
}

fn indexed(route: &Route, id: Hash64, seat: u8, end: u64, v2: bool) -> Checked<bool> {
    if route.aux.contains_key(&(TABLE, due(!v2, end, id, seat))) {
        return Err(INVALID);
    }
    match read::<(Hash64, u8)>(route, due(v2, end, id, seat))? {
        Some(pair) if pair == (id, seat) => Ok(true),
        Some(_) => Err(INVALID),
        None => Ok(false),
    }
}

/// Determine the seat's index from the original binding, even when a V1
/// dispute ends long after the admission of the first V2 assignment.
pub(super) fn case_namespace(route: &Route, id: Hash64, seat: u8, end: u64, active: bool) -> Checked<bool> {
    let v2 = binding(route, id)?.is_some();
    if v2 && !active {
        return Err(INVALID);
    }
    if active && indexed(route, id, seat, end, v2)? == pending(route, id, seat) {
        return Err(INVALID);
    }
    Ok(v2)
}

/// Bind the exact principal already collected by Court. The recovery row
/// decoder distinguishes a malformed receipt from absence. Do not borrow
/// any part of another service's reservation against the same source.
fn verify_seat(route: &Route, b: &Binding, seat: u8, now: Option<u64>) -> Checked<(Lot, bool)> {
    let id = b.id;
    let n = usize::from(seat);
    let &(owner, bond) = b.duty.seats.get(n).ok_or(INVALID)?;
    let index = b.indices[n];
    let end = b.duty.evidence_until_exclusive;
    let queued = indexed(route, id, seat, end, true)?;
    let open = pending(route, id, seat);
    let lot: Lot = read(route, lot_key(bond, index))?.ok_or(INVALID)?;
    let key = Duty::CommonService.key(id, bond);
    let ptr: Option<(PalwBondKeyV2, u64)> = read(route, key)?;
    if lot.index != index
        || lot.funding != bond
        || lot.owner != owner
        || lot.model != id
        || lot.purpose != Purpose::CommonService
        || lot.liability_until.is_some()
        || ptr != lot.held.then_some((bond, index))
        || route.duty_lot_owners.get(&(bond, index)).copied() != lot.held.then_some((Duty::CommonService.tag(), id))
        || (open && queued)
        || lot.held != (open || queued)
        || now.is_some_and(|daa| daa < b.accepted || (!lot.held && daa < end))
    {
        return Err(INVALID);
    }
    let suffix = [id.as_byte_slice().as_slice(), &[seat][..]].concat();
    let conflict: Option<Hash64> = read(route, [b"TB1/common-release-conflict/v1/".as_slice(), &suffix].concat())?;
    let filing: Option<(Hash64, Vec<u8>)> = read(route, [COMMON_CONFLICT_FILING, &suffix].concat())?;
    let receipt = super::super::qf1::recovery_from_route(route, offence_id(id, seat)).map_err(|_| INVALID)?;
    if let Some((_, payload)) = &filing {
        if conflict.is_none()
            || (lot.held && (!payload.starts_with(TAG) || payload.len() > MAX_PAYLOAD))
            || (!lot.held && !payload.is_empty())
            || (receipt.is_none() && !open)
        {
            return Err(INVALID);
        }
    }
    // Legacy conflict records without an adjudication must never prove release.
    let unadjudicated = conflict.is_some() && receipt.is_none();
    if unadjudicated && !lot.held {
        return Err(INVALID);
    }
    let debit = match receipt {
        Some(r)
            if r.claim == id
                && r.funding == bond
                && r.lot == index
                && r.cap == b.duty.exposure_sompi
                && r.filing_daa >= b.accepted
                && r.filing_daa < end
                && conflict == Some(r.case)
                && r.decision == r.case
                && r.evidence_case == r.case
                && filing.is_some() =>
        {
            r.principal_debit
        }
        Some(_) => return Err(INVALID),
        None => 0,
    };
    let residual = b.duty.exposure_sompi.checked_sub(debit).ok_or(INVALID)?;
    if lot.held {
        let source: Source = read(route, source_key(bond))?.ok_or(INVALID)?;
        let held: u64 = read(route, holder_lease_balance_key(bond))?.unwrap_or(0);
        if lot.remaining != residual
            || source.funding != bond
            || source.owner != owner
            || source.sequence < index
            || source.reserved < lot.remaining
            || held < lot.remaining
        {
            return Err(INVALID);
        }
    } else if lot.remaining != 0 {
        return Err(INVALID);
    }
    Ok((lot, unadjudicated))
}

pub(super) fn release_amount(state: &PalwChainStateV2, id: Hash64, seat: u8, daa: u64) -> Checked<Option<u64>> {
    let route = state.kernel_route.as_ref().ok_or(INVALID)?;
    let b = binding(route, id)?.ok_or(INVALID)?;
    let (lot, unadjudicated) = verify_seat(route, &b, seat, Some(daa))?;
    if !lot.held || pending(route, id, seat) || daa < b.duty.evidence_until_exclusive {
        return Err(INVALID);
    }
    if unadjudicated || state.court_service_holds_claim_v1(&id) || state.qf1_unresolved_post_final_duty_checked(id)? {
        return Ok(None);
    }
    Ok(Some(lot.remaining))
}

fn verify_assignment(route: &Route, id: Hash64, now: Option<u64>) -> Checked<()> {
    let b = binding(route, id)?.ok_or(INVALID)?;
    for seat in 0..4 {
        verify_seat(route, &b, seat, now)?;
    }
    Ok(())
}

fn due_identity(key: &[u8], raw: &[u8]) -> Checked<(u64, Hash64, u8)> {
    let suffix = key.strip_prefix(DUE_V2).filter(|s| s.len() == 73).ok_or(INVALID)?;
    let end = u64::from_be_bytes(suffix[..8].try_into().map_err(|_| INVALID)?);
    let (id, seat): (Hash64, u8) = borsh::from_slice(raw).map_err(|_| INVALID)?;
    if seat >= 4 || key != due(true, end, id, seat).as_slice() {
        return Err(INVALID);
    }
    Ok((end, id, seat))
}

fn restored_rows(route: &Route, now: Option<u64>) -> Checked<()> {
    let rows = |prefix: &'static [u8]| {
        route
            .aux
            .range((TABLE, prefix.to_vec())..)
            .take_while(move |((t, k), _)| *t == TABLE && k.starts_with(prefix))
    };
    for ((_, k), _) in rows(VERSION_V2) {
        verify_assignment(route, id_from(&k[VERSION_V2.len()..])?, now)?;
    }
    if now.is_some() {
        return Ok(());
    }
    for ((_, k), raw) in rows(DUE_V2) {
        let (end, id, _) = due_identity(k, raw)?;
        let duty: CommonServiceDuty = read(route, [ASSIGNMENT, id.as_byte_slice()].concat())?.ok_or(INVALID)?;
        if !present(route, id) || duty.evidence_until_exclusive != end {
            return Err(INVALID);
        }
    }
    if rows(VERSION_V2).next().is_some() {
        for ((_, k), _) in rows(DUE) {
            if k.len() == DUE.len() + 73 && present(route, id_from(&k[DUE.len() + 8..DUE.len() + 72])?) {
                return Err(INVALID);
            }
        }
        for ((_, k), raw) in rows(OPEN_CASE) {
            let suffix = &k[OPEN_CASE.len()..];
            if suffix.len() != 129 || !present(route, id_from(&suffix[..64])?) {
                continue;
            }
            let case: Hash64 = borsh::from_slice(raw).map_err(|_| INVALID)?;
            if suffix[64] >= 4 || case == Hash64::default() || &suffix[65..] != case.as_byte_slice() {
                return Err(INVALID);
            }
        }
    }
    Ok(())
}

/// Both typed and byte-stream kernel checkpoints pass this check.
pub(in crate::palw_state_v2) fn validate_snapshot(route: &Route) -> std::io::Result<()> {
    restored_rows(route, None).map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "inconsistent common ROLE v2 rows"))
}

/// The selected DAA is available only after the enclosing carriage is rebuilt.
pub(in crate::palw_state_v2) fn validate_restored_state(state: &PalwChainStateV2) -> Checked<()> {
    if let Some(route) = &state.kernel_route {
        let any = route
            .aux
            .range((TABLE, VERSION_V2.to_vec())..)
            .next()
            .is_some_and(|((t, k), _)| *t == TABLE && k.starts_with(VERSION_V2));
        if any {
            restored_rows(route, Some(state.last_point().ok_or(INVALID)?.daa_score))?;
        }
    }
    Ok(())
}

/// Check only changed duties on block and delta paths. The forward journal
/// is immutable even during undo. Validate after the whole transition, not
/// while a Court write is temporarily between its open and terminal rows.
pub(in crate::palw_state_v2) fn finish_delta(state: &PalwChainStateV2, delta: &PalwStateDeltaV2, revert: bool) -> Checked<()> {
    let route = state.kernel_route.as_ref();
    let any = route.is_some_and(|r| {
        r.aux
            .range((TABLE, VERSION_V2.to_vec())..)
            .next()
            .is_some_and(|((t, k), _)| *t == TABLE && k.starts_with(VERSION_V2))
    });
    if !any
        && !delta.entries.iter().any(|e| {
            matches!(e,PalwDeltaEntryV2::KernelRouteRow{
        table:TABLE,key,..} if key.starts_with(VERSION_V2) || key.starts_with(DUE_V2))
        })
    {
        return Ok(());
    }
    let mut changed = std::collections::BTreeSet::new();
    let mut released = 0usize;
    for entry in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow {
            table: TABLE,
            key,
            old,
            new,
        } = entry
        else {
            continue;
        };
        let mut require_v2 = false;
        let id = if let Some(suffix) = key.strip_prefix(VERSION_V2) {
            let id = id_from(suffix)?;
            let (accepted, _, _): Version = borsh::from_slice(new.as_deref().ok_or(INVALID)?).map_err(|_| INVALID)?;
            let assignment = [ASSIGNMENT, id.as_byte_slice()].concat();
            if old.is_some()
                || accepted != delta.point.daa_score
                || !delta.entries.iter().any(|e| {
                    matches!(e,PalwDeltaEntryV2::KernelRouteRow{
                    table:TABLE,key:k,old:None,new:Some(_)} if k==&assignment)
                })
            {
                return Err(INVALID);
            }
            require_v2 = true;
            id
        } else if key.starts_with(DUE_V2) {
            if old.is_some() == new.is_some() {
                return Err(INVALID);
            }
            let (end, id, _) = due_identity(key, old.as_deref().or(new.as_deref()).ok_or(INVALID)?)?;
            if old.is_some() && delta.point.daa_score >= end {
                released += 1;
                if released > 4 {
                    return Err(INVALID);
                }
            }
            if let Some(route) = route.filter(|r| present(r, id)) {
                let duty: CommonServiceDuty = read(route, [ASSIGNMENT, id.as_byte_slice()].concat())?.ok_or(INVALID)?;
                if duty.evidence_until_exclusive != end {
                    return Err(INVALID);
                }
            }
            require_v2 = true;
            id
        } else if let Some(suffix) = key.strip_prefix(ASSIGNMENT) {
            if suffix.len() != 64 {
                continue;
            }
            let id = id_from(suffix)?;
            if route.is_some_and(|r| present(r, id)) && (old.is_some() || new.is_none()) {
                return Err(INVALID);
            }
            id
        } else if let Some(suffix) = key.strip_prefix(DUE) {
            if suffix.len() == 73 {
                let id = id_from(&suffix[8..72])?;
                if route.is_some_and(|r| present(r, id)) {
                    return Err(INVALID);
                }
            }
            continue;
        } else if let Some(suffix) = key.strip_prefix(OPEN_CASE) {
            if suffix.len() != 129 {
                continue;
            }
            let id = id_from(&suffix[..64])?;
            if route.is_some_and(|r| present(r, id)) {
                let case: Hash64 = borsh::from_slice(old.as_deref().or(new.as_deref()).ok_or(INVALID)?).map_err(|_| INVALID)?;
                if old.is_some() == new.is_some()
                    || suffix[64] >= 4
                    || case == Hash64::default()
                    || &suffix[65..] != case.as_byte_slice()
                {
                    return Err(INVALID);
                }
            }
            id
        } else if crate::palw_bmr1::is_duty_pointer(TABLE, key) && key[1] == Duty::CommonService.tag() {
            id_from(&key[2..66])?
        } else if crate::palw_bmr1::is_lot_row(TABLE, key) {
            for bytes in [old.as_deref(), new.as_deref()].into_iter().flatten() {
                let lot: Lot = borsh::from_slice(bytes).map_err(|_| INVALID)?;
                if lot.purpose == Purpose::CommonService && route.is_some_and(|r| present(r, lot.model)) {
                    changed.insert(lot.model);
                }
            }
            continue;
        } else {
            continue;
        };
        if route.is_some_and(|r| present(r, id)) {
            changed.insert(id);
        } else if require_v2 {
            // Undoing the original acceptance removes both marker and duty.
            if !revert
                || route.is_some_and(|r| r.aux.contains_key(&(TABLE, [ASSIGNMENT, id.as_byte_slice()].concat())))
                || !delta.entries.iter().any(|e| {
                    matches!(e,PalwDeltaEntryV2::KernelRouteRow{
                    table:TABLE,key:k,old:None,new:Some(_)} if k==&version_key(id))
                })
            {
                return Err(INVALID);
            }
        }
    }
    for id in changed {
        verify_assignment(route.ok_or(INVALID)?, id, Some(state.last_point().ok_or(INVALID)?.daa_score))?;
    }
    Ok(())
}
