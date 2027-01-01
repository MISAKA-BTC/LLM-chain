//! Cold restore and selected-branch replay use the original QF1 receipt.
//! Neither today's eligibility nor a later STOP can identify that receipt
//! or discharge an earlier material request or Court case.
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1 as Route;
use std::{collections::BTreeMap, io};

mod anchors;
mod cases;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "inconsistent QF1 Original, replay duty or pending obligation")
}

// The same table holds longer keys beginning with these single letters.
fn rows<'a>(route: &'a Route, prefix: &'a [u8], len: usize) -> impl Iterator<Item = (&'a [u8], &'a [u8])> {
    route
        .aux
        .range((TABLE, prefix.to_vec())..)
        .take_while(move |((t, k), _)| *t == TABLE && k.starts_with(prefix))
        .filter(move |((_, k), _)| k.len() == len)
        .map(|((_, k), v)| (k.as_slice(), v.as_slice()))
}

fn id(bytes: &[u8]) -> io::Result<Hash64> {
    Ok(Hash64::from_bytes(bytes.try_into().map_err(|_| invalid())?))
}

fn original(route: &Route, claim: Hash64) -> io::Result<(Hash64, u64)> {
    route.aux_row(TABLE, &key(b'R', &claim.as_bytes())).ok_or_else(invalid)
}

fn check_draw(route: &Route, claim: Hash64, draw: &PanelReplayDuty) -> io::Result<()> {
    if draw.original != claim
        || (draw.original_block, draw.deadline) != original(route, claim)?
        || draw.selected.is_empty()
        || draw.certificate == Hash64::default()
    {
        return Err(invalid());
    }
    // The original exclusion marker selects the single-seat generation.
    // Historical duties without that contract can have multiple seats.
    if let Some(raw) = route.aux.get(&(TABLE, public_key(G14_EXCLUDED_ACTORS, claim))) {
        let (executor, producer): (Hash64, Option<Hash64>) = borsh::from_slice(raw)?;
        if draw.selected.len() != 1 || draw.selected[0] == executor || Some(draw.selected[0]) == producer {
            return Err(invalid());
        }
    }
    Ok(())
}

// Certified cases use the accepted hard end. A legacy stand-alone
// case can predate the Original index and keeps its own signed terms.
fn check_case(route: &Route, ruling: &Qf1TerminalRuling) -> io::Result<()> {
    if let Some(raw) = route.aux.get(&(TABLE, public_key(CLOCKS, ruling.original))) {
        let clock: Deadlines = borsh::from_slice(raw)?;
        let (_, end) = original(route, ruling.original)?;
        if clock.hard_until >= end || clock.hard_until.checked_add(1) != Some(ruling.deadline) {
            return Err(invalid());
        }
    } else if let Some(raw) = route.aux.get(&(TABLE, key(b'R', &ruling.original.as_bytes()))) {
        let (_, deadline): (Hash64, u64) = borsh::from_slice(raw)?;
        if deadline != ruling.deadline {
            return Err(invalid());
        }
    }
    Ok(())
}

fn material_pending(raw: &[u8]) -> io::Result<bool> {
    if raw.len() == 80 {
        // Only a fulfilled request can be compacted.
        let _: (Hash64, u64, u64) = borsh::from_slice(raw)?;
        return Ok(false);
    }
    Ok(borsh::from_slice::<PanelMaterialCase>(raw)?.pending)
}

fn material_change(before: Option<&[u8]>, after: &[u8], daa: u64) -> io::Result<i128> {
    let Some(prior) = before else {
        if after.len() == 80 {
            return Err(invalid());
        }
        return Ok(i128::from(material_pending(after)?));
    };
    let mut case: PanelMaterialCase = borsh::from_slice(prior)?;
    if case.pending {
        // The answer can flip only the pending bit. In particular it
        // cannot move the original request, opening root or deadline.
        case.pending = false;
        if borsh::to_vec(&case)?.as_slice() != after {
            return Err(invalid());
        }
        Ok(-1)
    } else {
        let compact: (Hash64, u64, u64) = borsh::from_slice(after)?;
        if daa <= case.deadline || compact != (case.request, case.count.checked_sub(case.index).ok_or_else(invalid)?, case.deadline) {
            return Err(invalid());
        }
        Ok(0)
    }
}

pub(super) fn validate_snapshot(route: &Route) -> io::Result<()> {
    let mut previous = None;
    for (k, raw) in rows(route, b"I", 137) {
        let intake: Qf1PanelOriginal = borsh::from_slice(raw)?;
        let claim = id(&k[73..])?;
        // A slot has a single Original even across several blocks at one DAA.
        if previous.replace(&k[..73]) == Some(&k[..73]) || original(route, claim)? != (intake.original_block, intake.deadline) {
            return Err(invalid());
        }
    }
    for (k, raw) in rows(route, PUBLIC_ORIGINAL, 72) {
        if original(route, id(&k[8..])?)?.0 != borsh::from_slice::<Hash64>(raw)? {
            return Err(invalid());
        }
    }
    for (k, raw) in rows(route, b"D", 65) {
        check_draw(route, id(&k[1..])?, &borsh::from_slice(raw)?)?;
    }
    for (k, raw) in rows(route, b"A", 65) {
        if borsh::from_slice::<Hash64>(raw)? == Hash64::default()
            || !route.aux.contains_key(&(TABLE, key(b'D', &id(&k[1..])?.as_bytes())))
        {
            return Err(invalid());
        }
    }

    // Pending verdicts are indexed by verdict marker rather than Original.
    // Check both directions without scanning the full map for every claim.
    let mut open = BTreeMap::<Hash64, u32>::new();
    for (k, raw) in rows(route, b"V", 65) {
        let ruling: Qf1TerminalRuling = borsh::from_slice(raw)?;
        if ruling.verdict.as_slice() != &k[1..] {
            return Err(invalid());
        }
        check_case(route, &ruling)?;
        let count = open.entry(ruling.original).or_default();
        *count = count.checked_add(1).ok_or_else(invalid)?;
    }
    for (k, raw) in rows(route, b"X", 65) {
        cases::relation(raw)?;
        let marker = id(&k[1..])?;
        let ruling = route.aux_row::<Qf1TerminalRuling>(TABLE, &key(b'V', &marker.as_bytes())).ok_or_else(invalid)?;
        original(route, ruling.original)?;
    }
    for (k, raw) in rows(route, b"K", 65) {
        let _: Qf1FilingSource = borsh::from_slice(raw)?;
        let marker = id(&k[1..])?;
        let ruling = route.aux_row::<Qf1TerminalRuling>(TABLE, &key(b'V', &marker.as_bytes())).ok_or_else(invalid)?;
        if !ruling.refuted {
            return Err(invalid());
        }
    }
    for (k, raw) in rows(route, b"O", 65) {
        let status: CourtStatus = borsh::from_slice(raw)?;
        if status.pending != open.remove(&id(&k[1..])?).unwrap_or_default() {
            return Err(invalid());
        }
    }
    if !open.is_empty() {
        return Err(invalid());
    }
    // A historical refutation need not have a paid filing. If a receipt
    // exists the Original must not restart in a non-refuted state.
    for (k, _) in rows(route, b"F", 65) {
        checked_first_refutation(route, id(&k[1..])?).map_err(|_| invalid())?.ok_or_else(invalid)?;
    }
    // Old contracts without a counter continue to read the coordinates.
    for (k, raw) in rows(route, MATERIAL_PENDING, 72) {
        let prefix = key(b'M', &id(&k[8..])?.as_bytes());
        let mut count = 0u64;
        for (_, bytes) in rows(route, &prefix, 129) {
            count = count.checked_add(u64::from(material_pending(bytes)?)).ok_or_else(invalid)?;
        }
        if borsh::from_slice::<u64>(raw)? != count {
            return Err(invalid());
        }
    }
    anchors::snapshot(route)
}

#[derive(Default)]
struct Change {
    admitted_until: Option<u64>,
    intake_until: Option<u64>,
    needs_admission: bool,
    cases: i64,
    material: i128,
    indexed: bool,
    receipt: bool,
    refuted: bool,
}

/// A delta always carries the forward old/new pair. Undo reads the child,
/// redo reads the parent. The previously accepted Original and draw must
/// be identical on both sides when a later approval is introduced.
pub(in crate::palw_state_v2) fn check_delta(
    state: &PalwChainStateV2,
    delta: &PalwStateDeltaV2,
    revert: bool,
) -> Result<(), PalwStateV2Error> {
    minimal_expiry::check_delta(state, delta, revert)?;
    if revert { selected_v3::check_child(state, delta)?; }
    replay(state.kernel_route.as_ref(), delta)
        .and_then(|journal| journal.check(state, &delta.point, revert))
        .map_err(|_| PalwStateV2Error::DeltaMismatch("QF1 replay differs from selected Original or pending obligations"))
}

/// Reopen the other end after all row swaps, including an undo to the
/// original live Job. A retained prefix receives only its applied entries.
pub(in crate::palw_state_v2) fn finish_minimal_expiry(
    state: &PalwChainStateV2, delta: &PalwStateDeltaV2, revert: bool,
) -> Result<(), PalwStateV2Error> {
    minimal_expiry::check_delta(state, delta, !revert)
}

pub(in crate::palw_state_v2) fn check_minimal_expiry_prefix(
    parent: &PalwChainStateV2, child: &PalwChainStateV2, point: PalwBlockContextV2,
    entries: &[PalwDeltaEntryV2],
) -> Result<(), PalwStateV2Error> {
    minimal_expiry::check_entries(parent, point, entries, false)?;
    minimal_expiry::check_entries(child, point, entries, true)
}

fn replay(route: Option<&Route>, delta: &PalwStateDeltaV2) -> io::Result<anchors::Journal> {
    let mut anchors = anchors::Journal::default();
    let mut cases = cases::Journal::default();
    let mut uploads = split_cases::replay::Journal::default();
    let mut changes = BTreeMap::<Hash64, Change>::new();
    let point = &delta.point;
    for (position, entry) in delta.entries.iter().enumerate() {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = entry else { continue };
        let before = old.as_deref();
        let after = new.as_deref();
        anchors.record(k, before, after)?;
        cases.record(k, before, after)?;
        uploads.record(route, delta, position, k, before, after)?;
        match (k.first().copied(), k.len()) {
            (Some(kind @ (b'R' | b'D' | b'A' | b'F')), 65) => {
                if before.is_some() {
                    return Err(invalid());
                }
                let bytes = after.ok_or_else(invalid)?;
                let claim = id(&k[1..])?;
                let (block, deadline) = match kind {
                    b'R' => {
                        let receipt: (Hash64, u64) = borsh::from_slice(bytes)?;
                        changes.entry(claim).or_default().admitted_until = Some(receipt.1);
                        receipt
                    }
                    b'D' => {
                        let draw: PanelReplayDuty = borsh::from_slice(bytes)?;
                        check_draw(route.ok_or_else(invalid)?, claim, &draw)?;
                        (draw.certificate, draw.deadline)
                    }
                    b'A' => {
                        let route = route.ok_or_else(invalid)?;
                        let draw: PanelReplayDuty = route.aux_row(TABLE, &key(b'D', &claim.as_bytes())).ok_or_else(invalid)?;
                        check_draw(route, claim, &draw)?;
                        (borsh::from_slice::<Hash64>(bytes)?, draw.deadline)
                    }
                    _ => {
                        // Fast Court deadlines are not a legacy DAA clock.
                        let receipt: Qf1RefutationReceipt = borsh::from_slice(bytes)?;
                        if receipt.decision != point.block {
                            return Err(invalid());
                        }
                        changes.entry(claim).or_default().receipt = true;
                        continue;
                    }
                };
                if block != point.block || point.daa_score >= deadline {
                    return Err(invalid());
                }
            }
            (Some(b'I'), 137) => {
                let claim = id(&k[73..])?;
                let intake: Qf1PanelOriginal = borsh::from_slice(after.ok_or_else(invalid)?)?;
                let change = changes.entry(claim).or_default();
                if before.is_some() || intake.original_block != point.block || change.intake_until.replace(intake.deadline).is_some() {
                    return Err(invalid());
                }
            }
            (_, 72) if k.starts_with(G14_EXCLUDED_ACTORS) || k.starts_with(PUBLIC_ORIGINAL) => {
                let bytes = after.ok_or_else(invalid)?;
                if before.is_some() || (k.starts_with(PUBLIC_ORIGINAL) && id(bytes)? != point.block) {
                    return Err(invalid());
                }
                changes.entry(id(&k[8..])?).or_default().needs_admission = true;
            }
            (Some(b'V'), 65) => {
                if before.is_some() == after.is_some() {
                    return Err(invalid());
                }
                let ruling: Qf1TerminalRuling = borsh::from_slice(after.or(before).ok_or_else(invalid)?)?;
                if ruling.verdict.as_slice() != &k[1..] || (after.is_some() != (ruling.case == point.block)) {
                    return Err(invalid());
                }
                if let Some(r) = route {
                    check_case(r, &ruling)?;
                }
                changes.entry(ruling.original).or_default().cases += if after.is_some() { 1 } else { -1 };
            }
            (Some(b'O'), 65) => {
                let previous = before.map(borsh::from_slice::<CourtStatus>).transpose()?.unwrap_or_default();
                let next = after.map(borsh::from_slice::<CourtStatus>).transpose()?.unwrap_or_default();
                if previous.refuted && !next.refuted {
                    return Err(invalid());
                }
                let change = changes.entry(id(&k[1..])?).or_default();
                change.cases += i64::from(previous.pending) - i64::from(next.pending);
                change.refuted |= next.refuted;
            }
            (Some(b'M'), 129) => {
                let count = material_change(before, after.ok_or_else(invalid)?, point.daa_score)?;
                if count != 0 {
                    changes.entry(id(&k[1..65])?).or_default().material += count;
                }
            }
            (_, 72) if k.starts_with(MATERIAL_PENDING) => {
                let was = before.map(borsh::from_slice::<u64>).transpose()?.unwrap_or_default();
                let now = borsh::from_slice::<u64>(after.ok_or_else(invalid)?)?;
                let change = changes.entry(id(&k[8..])?).or_default();
                change.indexed = true;
                change.needs_admission |= before.is_none();
                change.material += i128::from(was) - i128::from(now);
            }
            _ => {}
        }
    }
    for (claim, change) in changes {
        if (change.needs_admission && change.admitted_until.is_none())
            || (change.intake_until.is_some() && change.intake_until != change.admitted_until)
            || change.cases != 0
            || (change.receipt && !change.refuted)
            || (change.material != 0
                && (change.indexed || route.is_some_and(|r| r.aux.contains_key(&(TABLE, public_key(MATERIAL_PENDING, claim))))))
        {
            return Err(invalid());
        }
    }
    uploads.finish(route, delta)?;
    cases.check(route, point)?;
    Ok(anchors)
}

#[cfg(test)]
mod tests;
