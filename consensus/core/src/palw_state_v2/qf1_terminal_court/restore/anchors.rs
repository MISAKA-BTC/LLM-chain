//! The selected Final owns its Work, its contract-specific attempt and,
//! for deferred non-minimal contracts, one position in the G14 log.
//! Current eligibility is intentionally not part of this historical check.
use super::*;
use crate::palw_state_v2::gc2_original_receipt::{FINAL_ATTEMPT, read_source};

fn public_origin(route: &Route, receipt: &PublicFinalReceipt, minimal: bool) -> io::Result<()> {
    let claim = receipt.claim;
    let (block, _) = original(route, claim)?;
    if route.aux_row(TABLE, &public_key(PUBLIC_ORIGINAL, claim)) != Some(block)
        || route.aux_row(TABLE, &key(b'b', claim.as_byte_slice())) != Some(receipt.miner)
    {
        return Err(invalid());
    }
    // Minimal contracts keep their dual native approvals in the Court
    // contract. A D/A pair from an older version is not their authority.
    if minimal {
        if crate::palw_state_v2::court6h::cycle_terms_from_route(route, claim)?.is_none() {
            return Err(invalid());
        }
    } else {
        let draw: PanelReplayDuty = route.aux_row(TABLE, &key(b'D', claim.as_byte_slice())).ok_or_else(invalid)?;
        check_draw(route, claim, &draw)?;
        if draw.selected.as_slice() != [receipt.actor]
            || draw.duty != receipt.duty
            || route.aux_row(TABLE, &key(b'A', claim.as_byte_slice())) != Some(receipt.approval)
        {
            return Err(invalid());
        }
    }
    Ok(())
}

fn work_owner(raw: &[u8]) -> io::Result<Hash64> {
    if raw.len() == 64 {
        return id(raw);
    } // carried pre-clock Final
    Ok(borsh::from_slice::<(Hash64, u64)>(raw)?.0)
}

// The reverse lookup by subject is transient. Check the selected Public
// Final -> marker direction too: dropping a marker and BOTH G14 indexes
// would otherwise make a certified contract look like a pending one.
pub(super) fn snapshot(route: &Route) -> io::Result<()> {
    // PUBLIC_FINAL rows are already ordered by their fixed-width subject
    // suffix. Borrow the bytes and reserve one compact slot per receipt.
    type Slot<'a> = (&'a [u8], bool, Option<bool>);
    let count = rows(route, PUBLIC_FINAL, 72).count();
    if count == 0 {
        return Ok(());
    }
    let bytes = count.checked_mul(std::mem::size_of::<Slot<'_>>()).ok_or_else(invalid)?;
    let lease = crate::palw_native_resource_v1::reserve_native_pending_requests_v1(bytes as u64)
        .map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e))?;
    let mut owners: Vec<Slot<'_>> = Vec::new();
    owners.try_reserve_exact(count).map_err(|e| io::Error::new(io::ErrorKind::OutOfMemory, e))?;
    for (k, raw) in rows(route, PUBLIC_FINAL, 72) {
        let receipt: PublicFinalReceipt = borsh::from_slice(raw)?;
        let subject = id(&k[8..])?;
        let claim = receipt.claim;
        let post = route.aux.contains_key(&(TABLE, public_key(POST_FINAL_CONTRACT, claim)));
        if post && route.aux_row(TABLE, &public_key(POST_FINAL_SUBJECT, claim)) != Some(subject) {
            return Err(invalid());
        }
        let source = read_source(route, claim)?;
        let minimal = source.as_ref().is_some_and(|s| s.version == crate::palw_gc2::registration::MINIMAL_REVIEW_VERSION);
        public_origin(route, &receipt, minimal)?;
        // Full-width ownership is checked against source and W by
        // gc2_original_receipt::final_owner::validate_snapshot.
        owners.push((&k[8..], false, source.is_none().then_some(false)));
    }
    if let Some(ticket) = &lease {
        ticket.materialized_v1();
    }
    for (_, raw) in rows(route, b"W", 65) {
        let subject = work_owner(raw)?;
        if let Ok(i) = owners.binary_search_by(|slot| slot.0.cmp(subject.as_byte_slice())) {
            if std::mem::replace(&mut owners[i].1, true) {
                return Err(invalid());
            }
        }
    }
    for (k, raw) in rows(route, b"T", 33) {
        if k == TB1_RECOVERY_KEY {
            continue;
        }
        if let Ok(i) = owners.binary_search_by(|slot| slot.0.cmp(raw)) {
            if let Some(has_attempt) = &mut owners[i].2 {
                if std::mem::replace(has_attempt, true) {
                    return Err(invalid());
                }
            }
        }
    }
    if owners.iter().any(|&(_, work, attempt)| !work || attempt == Some(false)) {
        return Err(invalid());
    }
    Ok(())
}

/// A block carries at most one Qf1TerminalUpdate. Builder entries retain
/// the same forward orientation for connect and disconnect.
#[derive(Default)]
pub(super) struct Journal {
    public: Option<(Hash64, PublicFinalReceipt)>,
    clock: Option<(Hash64, Deadlines, Deadlines)>,
    subject: Option<(Hash64, Hash64)>,
    anchor: Option<(u64, G14Anchor)>,
    reverse: Option<(Hash64, u64)>,
    work: Option<(Hash64, Hash64)>,
    attempt: Option<(Hash64, Option<(Hash64, Hash64)>)>,
}

fn once<T>(slot: &mut Option<T>, value: T) -> io::Result<()> {
    if slot.replace(value).is_some() {
        return Err(invalid());
    }
    Ok(())
}

impl Journal {
    pub(super) fn record(&mut self, k: &[u8], old: Option<&[u8]>, new: Option<&[u8]>) -> io::Result<()> {
        let added = || if old.is_none() { new.ok_or_else(invalid) } else { Err(invalid()) };
        match (k.first(), k.len()) {
            (_, 72) if k.starts_with(CLOCKS) && old.is_some() => {
                let before = borsh::from_slice(old.ok_or_else(invalid)?)?;
                let after = borsh::from_slice(new.ok_or_else(invalid)?)?;
                once(&mut self.clock, (id(&k[8..])?, before, after))
            }
            (_, 72) if k.starts_with(PUBLIC_FINAL) => once(&mut self.public, (id(&k[8..])?, borsh::from_slice(added()?)?)),
            (_, 72) if k.starts_with(POST_FINAL_SUBJECT) => once(&mut self.subject, (id(&k[8..])?, id(added()?)?)),
            (_, 72) if k.starts_with(G14_CLAIM_ANCHOR) => once(&mut self.reverse, (id(&k[8..])?, borsh::from_slice(added()?)?)),
            (_, 16) if k.starts_with(G14_ANCHOR) => {
                let n = u64::from_be_bytes(k[8..].try_into().map_err(|_| invalid())?);
                once(&mut self.anchor, (n, borsh::from_slice(added()?)?))
            }
            (Some(b'W'), 65) => once(&mut self.work, (id(&k[1..])?, work_owner(added()?)?)),
            (Some(b'T'), 33) if k != TB1_RECOVERY_KEY => once(&mut self.attempt, (id(added()?)?, None)),
            _ if k.len() == FINAL_ATTEMPT.len() + 64 && k.starts_with(FINAL_ATTEMPT) => {
                let (claim, subject) = borsh::from_slice(added()?)?;
                once(&mut self.attempt, (subject, Some((claim, id(&k[FINAL_ATTEMPT.len()..])?))))
            }
            _ => Ok(()),
        }
    }

    pub(super) fn check(self, state: &PalwChainStateV2, point: &PalwBlockContextV2, revert: bool) -> io::Result<()> {
        let indexed = self.anchor.is_some() || self.reverse.is_some();
        if self.clock.is_some() && self.public.is_none() {
            return Err(invalid());
        }
        if self.public.is_none() && self.subject.is_none() && !indexed && self.work.is_none() && self.attempt.is_none() {
            return Ok(());
        }
        let route = state.kernel_route.as_ref().ok_or_else(invalid)?;
        let (work, owner) = self.work.ok_or_else(invalid)?;
        let (trial, canonical) = self.attempt.ok_or_else(invalid)?;
        if trial != owner {
            return Err(invalid());
        }
        let Some((subject, receipt)) = self.public else {
            // Gate C has no public G14 Final, marker or anchor.
            if indexed || self.subject.is_some() {
                return Err(invalid());
            }
            if let Some((claim, attempt)) = canonical {
                let source = read_source(route, claim)?.ok_or_else(invalid)?;
                if (source.subject.work_key, source.subject.attempt) != (work, attempt)
                    || route.aux.contains_key(&(TABLE, public_key(PUBLIC_ORIGINAL, claim)))
                {
                    return Err(invalid());
                }
            }
            return Ok(());
        };
        let claim = receipt.claim;
        let source = read_source(route, claim)?;
        if owner != subject
            || receipt.final_daa != point.daa_score
            || canonical != source.as_ref().map(|s| (claim, s.subject.attempt))
            || source.as_ref().is_some_and(|s| s.subject.work_key != work)
        {
            return Err(invalid());
        }
        let minimal = source.is_some_and(|s| s.version == crate::palw_gc2::registration::MINIMAL_REVIEW_VERSION);
        public_origin(route, &receipt, minimal)?;
        let post = route.aux.contains_key(&(TABLE, public_key(POST_FINAL_CONTRACT, claim)));
        if self.subject != post.then_some((claim, subject)) {
            return Err(invalid());
        }
        // Final may shorten only the notice window of a non-minimal
        // contract. Undo restores the original signed width, including
        // when the unchanged clock was omitted from the row journal.
        if post {
            let (terms, registration): (PostFinalTerms, Hash64) =
                route.aux_row(TABLE, &public_key(POST_FINAL_CONTRACT, claim)).ok_or_else(invalid)?;
            let (policy, signed): (crate::palw_tb1::winner_clock::Policy, Hash64) =
                route.aux_row(TABLE, &public_key(LOCAL_SIGNED_REGISTRATION, claim)).ok_or_else(invalid)?;
            let current: Deadlines = route.aux_row(TABLE, &public_key(CLOCKS, claim)).ok_or_else(invalid)?;
            let (owner, before, after) = self.clock.unwrap_or((claim, current, current));
            let schedule = if minimal { RestoredFinalSchedule::MinimalOriginal } else { RestoredFinalSchedule::Legacy };
            let notice = schedule.notice(terms, before.accepted, policy.notice, Some(receipt.final_daa)).ok_or_else(invalid)?;
            if owner != claim
                || signed != registration
                || (minimal && self.clock.is_some())
                || before.accepted.checked_add(policy.notice) != Some(before.notice_until)
                || notice > before.notice_until
                || after != (Deadlines { notice_until: notice, ..before })
                || current != if revert { after } else { before }
            {
                return Err(invalid());
            }
        } else if self.clock.is_some() {
            return Err(invalid());
        }
        let deferred = route.aux.contains_key(&(TABLE, public_key(DEFERRED_AWARD_CONTRACT, claim)));
        if deferred && (!post || deferred_award_contract(route, claim).is_none_or(|terms| terms.economic_depth == 0)) {
            return Err(invalid());
        }
        if minimal || !deferred {
            return if indexed { Err(invalid()) } else { Ok(()) };
        }
        let (n, anchor) = self.anchor.ok_or_else(invalid)?;
        if !post
            || n == 0
            || point.block == Hash64::default()
            || anchor != (claim, subject, point.block, point.daa_score, point.blue_score)
            || self.reverse != Some((claim, n))
        {
            return Err(invalid());
        }
        if !revert {
            if state.qf1_next_anchor(claim, *point).map_err(|_| invalid())? != n {
                return Err(invalid());
            }
            return Ok(());
        }
        let tip = route.aux.range((TABLE, G14_ANCHOR.to_vec())..=(TABLE, g14_anchor_key(u64::MAX))).next_back();
        let ((_, k), raw) = tip.ok_or_else(invalid)?;
        if *k != g14_anchor_key(n) || borsh::from_slice::<G14Anchor>(raw)? != anchor {
            return Err(invalid());
        }
        state.qf1_check_anchor_owner(&EconomicAnchorRow::decode(n, raw).map_err(|_| invalid())?).map_err(|_| invalid())?;
        if n > 1 {
            let prior = route.aux.get(&(TABLE, g14_anchor_key(n - 1))).ok_or_else(invalid)?;
            let previous = EconomicAnchorRow::decode(n - 1, prior).map_err(|_| invalid())?;
            state.qf1_check_anchor_owner(&previous).map_err(|_| invalid())?;
            if previous.daa > point.daa_score || previous.blue >= point.blue_score || previous.block == point.block {
                return Err(invalid());
            }
        }
        Ok(())
    }
}
