//! A split update appends one paid part, advances its case and accounts for
//! the opening or ruling in one forward delta. Undo authenticates the same
//! record. Release removes the exact ordered prefix before compacting it.
use super::*;
use crate::palw_state_v2::court6h;
use std::{collections::BTreeMap, io};

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "split Court journal differs from its accepted part or payment")
}

#[derive(Default)]
pub(in crate::palw_state_v2::qf1_terminal_court) struct Journal<'a> {
    appended: bool,
    paid: Option<(Hash64, Hash64, u32, &'a [u8])>,
    completed: Option<(Header, SplitFilingPolicy, &'a [u8])>,
    removed: Option<(Hash64, Hash64, u32)>,
    released: Option<Hash64>,
    abandoned_early: Option<Hash64>,
    changes: BTreeMap<Hash64, (i64, i64)>,
    expected: Option<(Hash64, Qf1RefutationReceipt)>,
    actual: Option<(Hash64, Qf1RefutationReceipt)>,
}

impl<'a> Journal<'a> {
    pub(in crate::palw_state_v2::qf1_terminal_court) fn record(
        &mut self,
        route: Option<&PalwKernelRouteStateV1>,
        delta: &PalwStateDeltaV2,
        position: usize,
        k: &[u8],
        before: Option<&[u8]>,
        after: Option<&'a [u8]>,
    ) -> io::Result<()> {
        let id = |bytes: &[u8]| -> io::Result<Hash64> { Ok(Hash64::from_bytes(bytes.try_into().map_err(|_| invalid())?)) };
        if let Some(claim) = court6h::split_release_owner(k, after, delta.point.block)? {
            self.released = Some(claim);
        }
        if k.len() == 65 && k.first() == Some(&b'F') {
            let claim = id(&k[1..])?;
            // V3 validates its own ordered set of paid disclosures.
            if !route.is_some_and(|r| selected_v3::protected_route(r, claim)) {
                self.actual = Some((claim, borsh::from_slice(after.ok_or_else(invalid)?)?));
            }
        }
        if ![CASE, CHUNK, COUNTS].iter().any(|prefix| k.starts_with(*prefix)) {
            return Ok(());
        }
        let route = route.ok_or_else(invalid)?;
        let claim = id(k.get(8..72).ok_or_else(invalid)?)?;
        if selected_v3::protected_route(route, claim) { return Err(invalid()); }
        if k.starts_with(COUNTS) {
            let (used, active) = before.map(borsh::from_slice::<(u32, u32)>).transpose()?.unwrap_or_default();
            let (next, live): (u32, u32) = borsh::from_slice(after.ok_or_else(invalid)?)?;
            let policy = split_filing_policy(route, claim).ok_or_else(invalid)?;
            if k.len() != 72 || used > next || active > used || live > next || next > policy.cases_per_claim {
                return Err(invalid());
            }
            let change = self.changes.entry(claim).or_default();
            change.0 += i64::from(used) - i64::from(next);
            change.1 += i64::from(active) - i64::from(live);
            return Ok(());
        }
        let case = id(k.get(72..136).ok_or_else(invalid)?)?;
        if k.starts_with(CHUNK) {
            let index = u32::from_be_bytes(k[136..].try_into().map_err(|_| invalid())?);
            match (before, after) {
                (None, Some(raw)) if !self.appended => {
                    self.paid = Some((claim, case, index, raw));
                    self.appended = true;
                }
                (Some(_), None) => {
                    if self.removed.unwrap_or((claim, case, 0)) != (claim, case, index) {
                        return Err(invalid());
                    }
                    self.removed = Some((claim, case, index.checked_add(1).ok_or_else(invalid)?));
                }
                _ => return Err(invalid()),
            }
            return Ok(());
        }

        let h: Header = borsh::from_slice(after.ok_or_else(invalid)?)?;
        let m = &h.manifest;
        let point = &delta.point;
        let policy = split_filing_policy(route, claim).ok_or_else(invalid)?;
        let clock: Deadlines = route.aux_row(TABLE, &public_key(CLOCKS, claim)).ok_or_else(invalid)?;
        let (original, _): (Hash64, u64) = route.aux_row(TABLE, &key(b'R', claim.as_byte_slice())).ok_or_else(invalid)?;
        if k.len() != 136
            || m.case(&h.chain) != case
            || m.claim != claim
            || m.original != original
            || m.hard_until != clock.hard_until
            || !shape(m, policy)
            || h.next == 0
            || h.next > m.parts
            || Qf1TerminalRelation::from_code(m.relation) != Some(Qf1TerminalRelation::TirLane)
            || h.opened_daa < clock.accepted
            || h.last_daa < h.opened_daa
            || h.last_daa > point.daa_score
        {
            return Err(invalid());
        }
        let fast = court6h::split_uses_rate_clock(route, claim);
        let prior = before.map(borsh::from_slice::<Header>).transpose()?;
        let change = self.changes.entry(claim).or_default();
        if h.released_daa != 0 {
            let mut old = prior.ok_or_else(invalid)?;
            if h.released_daa != point.daa_score
                || old.released_daa != 0
                || !(matches!(old.status, ABANDONED | REFUTED | DISMISSED))
                || (fast && self.released != Some(claim))
                || (!fast && (point.daa_score <= clock.material_until || point.daa_score <= clock.hard_until))
                || self.removed.take() != Some((claim, case, h.next))
            {
                return Err(invalid());
            }
            // release() emits the ordered removals immediately before its
            // compact header. On undo the selected side has no raw parts.
            let start = position.checked_sub(h.next as usize).ok_or_else(invalid)?;
            let receipt = self
                .actual
                .filter(|(id, _)| *id == claim)
                .map(|(_, r)| r)
                .or_else(|| route.aux_row(TABLE, &key(b'F', &claim.as_bytes())));
            let evidence = validate_parts(&h, policy, receipt, |n| match &delta.entries[start + n as usize] {
                PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new: None } if *key == piece_key(claim, case, n) => {
                    old.as_deref()
                }
                _ => None,
            })?;
            check_evidence(route, &h, evidence, Some(delta))?;
            // The last filing can close and release in the same fast
            // sweep. The deleted stream above is then the only undo copy.
            if self.completed.as_ref().is_some_and(|(done, _, _)| *done == old) {
                self.completed = None;
            }
            old.released_daa = point.daa_score;
            return if old == h { Ok(()) } else { Err(invalid()) };
        }
        if h.status == ABANDONED {
            let mut old = prior.ok_or_else(invalid)?;
            if old.status != OPEN || h.next >= m.parts {
                return Err(invalid());
            }
            if (fast || point.daa_score <= clock.hard_until) && self.abandoned_early.replace(claim).is_some_and(|id| id != claim) {
                return Err(invalid());
            }
            old.status = ABANDONED;
            change.1 -= 1;
            return if old == h { Ok(()) } else { Err(invalid()) };
        }
        let (owner, target, index, raw) = self.paid.take().ok_or_else(invalid)?;
        let ((block, daa, paid, reference), data) = decode_part(raw).map_err(|_| invalid())?;
        if (owner, target) != (claim, case)
            || index.checked_add(1) != Some(h.next)
            || (block, daa) != (point.block, point.daa_score)
            || (h.last, h.last_daa) != (block, daa)
            || part_size(m, policy, index) != Some(data.len())
            || paid.payer != m.payer
            || reference.payer != m.payer
            || paid.input == reference.input
            || paid.transaction == reference.transaction
            || paid.fee < m.min_fee
            || reference.fee == 0
        {
            return Err(invalid());
        }
        let fast = court6h::split_replay_clock(route, claim, delta, index == 0)?;
        if !fast && (h.opened_daa > clock.notice_until || daa > clock.hard_until) {
            return Err(invalid());
        }
        let mut expected = if let Some(old) = prior {
            if old.next == 0 || old.next != index || old.status != OPEN || old.last_daa > daa || old.opened == block {
                return Err(invalid());
            }
            // A fast sweep may compact the stream in this same delta.
            // On undo only the ordered removals still contain that prefix.
            let previous_key = piece_key(claim, case, index - 1);
            let raw = route
                .aux
                .get(&(TABLE, previous_key.clone()))
                .or_else(|| {
                    delta.entries[position + 1..].iter().find_map(|entry| match entry {
                        PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old: Some(raw), new: None } if *key == previous_key => {
                            Some(raw)
                        }
                        _ => None,
                    })
                })
                .ok_or_else(invalid)?;
            let (previous, _) = decode_part(raw).map_err(|_| invalid())?;
            if (previous.0, previous.1) != (old.last, old.last_daa) || !new_payment_pair(previous, block, paid, reference) {
                return Err(invalid());
            }
            old
        } else {
            if index != 0 || (h.opened, h.opened_daa) != (block, daa) {
                return Err(invalid());
            }
            change.0 += 1;
            change.1 += 1;
            Header { fees: 0, ..h.clone() }
        };
        expected.last = block;
        expected.last_daa = daa;
        expected.next = h.next;
        expected.fees = expected.fees.checked_add(u128::from(paid.fee) + u128::from(reference.fee)).ok_or_else(invalid)?;
        if h.next == m.parts {
            if !matches!(h.status, DISMISSED | REFUTED) {
                return Err(invalid());
            }
            self.completed = Some((h.clone(), policy, raw));
            expected.status = h.status;
            change.1 -= 1;
            if h.status == REFUTED {
                self.expected = Some((
                    claim,
                    Qf1RefutationReceipt {
                        case: block,
                        decision: block,
                        verdict_marker: m.verdict(&h.chain, block),
                        filing: Qf1FilingSource { transaction: paid.transaction, funding: Some((paid.input, paid.payer)) },
                    },
                ));
            }
        } else if h.status != OPEN {
            return Err(invalid());
        }
        if expected != h {
            return Err(invalid());
        }
        Ok(())
    }

    pub(in crate::palw_state_v2::qf1_terminal_court) fn finish(
        self,
        route: Option<&PalwKernelRouteStateV1>,
        delta: &PalwStateDeltaV2,
    ) -> io::Result<()> {
        if self.paid.is_some()
            || self.removed.is_some()
            || self.abandoned_early.is_some_and(|claim| self.actual.is_none_or(|(id, _)| id != claim))
            || (self.appended && self.actual != self.expected)
            || self.changes.values().any(|v| *v != (0, 0))
        {
            return Err(invalid());
        }
        if let Some((h, policy, raw)) = self.completed {
            let route = route.ok_or_else(invalid)?;
            let case = h.manifest.case(&h.chain);
            let evidence = validate_parts(&h, policy, self.actual.map(|(_, r)| r), |n| {
                if n == h.next - 1 {
                    return Some(raw);
                }
                route.aux.get(&(TABLE, piece_key(h.manifest.claim, case, n))).map(Vec::as_slice)
            })?;
            check_evidence(route, &h, evidence, Some(delta))?;
        }
        Ok(())
    }
}
