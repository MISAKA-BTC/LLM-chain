//! The ordinary QF1 supplier fold can retain one empty original turn and
//! optionally its two available response inputs. A retry, a skipped DAA
//! or a missing observation never establishes performance or default.
use super::*;
use crate::palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_pending_requests_v1};
use crate::palw_state_v2::qf1_terminal_court::{
    COVERED_MATERIAL_SERVICE, MATERIAL_EMPTY_BLOCK, MATERIAL_FUNDED_BLOCK, MATERIAL_FUNDED_INPUTS, MATERIAL_TURN_DUE, REQUEST_RETRY,
    REQUEST_TURN, SUPPLIER_DEFAULT_DUE, supplier_turn,
};

const TAGS: [&[u8; 8]; 3] = [MATERIAL_EMPTY_BLOCK, MATERIAL_FUNDED_INPUTS, MATERIAL_FUNDED_BLOCK];

fn scoped(tag: &[u8; 8], claim: Hash64, actor: Hash64) -> Vec<u8> {
    [tag.as_slice(), claim.as_byte_slice(), actor.as_byte_slice()].concat()
}

// The empty observation can be unfunded. A funded observation always
// records both values and their ordered input pair on the very same edge.
type Stock = (Pair, [u64; 2]);

fn read_turn(
    route: &Route,
    claim: Hash64,
    actor: Hash64,
    requested: Observed,
    end: u64,
    reply: Option<Observed>,
    grant: SupplierFunding,
) -> io::Result<Option<(Hash64, u64, Option<Stock>)>> {
    let empty: Option<(Hash64, u64)> = get(route, scoped(MATERIAL_EMPTY_BLOCK, claim, actor))?;
    let inputs: Option<(Hash64, Pair)> = get(route, scoped(MATERIAL_FUNDED_INPUTS, claim, actor))?;
    let values: Option<(Hash64, u64, u64)> = get(route, scoped(MATERIAL_FUNDED_BLOCK, claim, actor))?;
    let turn: Option<(u64, u64)> = get(route, scoped(REQUEST_TURN, claim, actor))?;
    let assessment = [SUPPLIER_DEFAULT_DUE.as_slice(), &end.to_be_bytes(), claim.as_byte_slice(), actor.as_byte_slice()].concat();
    let due: Option<Hash64> = get(route, assessment)?;
    if turn.is_some_and(|(assigned, last)| assigned <= requested.daa || assigned > last || last >= end) {
        return Err(invalid());
    }
    let Some((block, daa)) = empty else {
        return if inputs.is_none() && values.is_none() && due.is_none() { Ok(None) } else { Err(invalid()) };
    };
    if turn.is_none_or(|(assigned, _)| assigned != daa)
        || block == Hash64::default()
        || block == requested.block
        || reply.is_some_and(|at| at.daa < daa || at.block == block)
        || route.aux.contains_key(&(TABLE, public_key(MATERIAL_PAYMENT, block)))
        || route.aux.contains_key(&(TABLE, public_key(REFERENCE_PAYMENT, block)))
    {
        return Err(invalid());
    }
    let pair = match (inputs, values) {
        (None, None) => None,
        (Some((from, pair)), Some((at, main, reference)))
            if from == block && at == block && pair[0] != pair[1] && main > grant.fees[0] && reference > grant.fees[1] =>
        {
            Some((pair, [main, reference]))
        }
        _ => return Err(invalid()),
    };
    // The native calendar can omit a shared turn. A present reminder
    // must point to a funded opportunity under this original deadline.
    if let Some(id) = due
        && (id != block || pair.is_none() || daa.checked_add(grant.attribution.inclusion_delay_daa).is_none_or(|n| n >= end))
    {
        return Err(invalid());
    }
    Ok(Some((block, daa, pair)))
}

// Read only the slots referenced by this Claim, after the completed
// sweep. The caller may be restoring an archived calendar. Its DAA is
// independent of the publication clock and of when a bond was released.
pub(in crate::palw_state_v2::qf1_terminal_court::selected_v3) fn check_calendar(
    route: &Route,
    claim: Hash64,
    account: &court::MaterialAccount,
    daa: u64,
) -> io::Result<()> {
    let covered = route.aux.contains_key(&(TABLE, public_key(COVERED_MATERIAL_SERVICE, claim)));
    let booking = |at: u64| {
        let k = [MATERIAL_TURN_DUE.as_slice(), &at.to_be_bytes()].concat();
        route.aux.get(&(TABLE, k)).map(|v| supplier_turn::due_booking(v)).transpose()
    };
    for (&actor, duty) in &account.duties {
        let end = duty.deadline_exclusive_daa;
        if daa >= end {
            let due = [SUPPLIER_DEFAULT_DUE.as_slice(), &end.to_be_bytes(), claim.as_byte_slice(), actor.as_byte_slice()].concat();
            if route.aux.contains_key(&(TABLE, due)) {
                return Err(invalid());
            }
        }
        let retry = get::<u64>(route, scoped(REQUEST_RETRY, claim, actor))?;
        let Some((first, through)) = get::<(u64, u64)>(route, scoped(REQUEST_TURN, claim, actor))? else {
            if retry.is_some() {
                return Err(invalid());
            }
            continue;
        };
        // A nominal interval may have collided with another Claim. A
        // covered original, however, remains its own untagged booking
        // until a timely reply or the first sweep at or past that DAA.
        let owner = (claim, actor);
        let original = booking(first)?;
        if covered && daa < first && duty.reply.is_none() {
            if original != Some((owner, false)) {
                return Err(invalid());
            }
        } else if (daa >= first || covered) && original.is_some_and(|(pair, _)| pair == owner) {
            return Err(invalid());
        }
        // A catch-up opportunity can only follow the consumed original.
        // It never replaces the original observation or moves the deadline.
        if let Some(next) = retry
            && (duty.reply.is_some() || daa < first || next <= daa || next > through || booking(next)? != Some((owner, true)))
        {
            return Err(invalid());
        }
    }
    Ok(())
}

struct Assessment {
    claim: Hash64,
    actor: Hash64,
    block: Hash64,
    daa: u64,
    end: u64,
}

// A scheduled DAA assessment is not a finding under the GC2 ms clock.
// Reopen its own original pair even after a later reply rotated change.
fn assessment(route: &Route, k: &[u8], raw: &[u8]) -> io::Result<Option<Assessment>> {
    let k: &[u8; 144] = k.try_into().map_err(|_| invalid())?;
    let claim = Hash64::from_bytes(k[16..80].try_into().map_err(|_| invalid())?);
    if !route.aux.contains_key(&(TABLE, key(RESPONSE, claim))) {
        return Ok(None);
    }
    let actor = Hash64::from_bytes(k[80..].try_into().map_err(|_| invalid())?);
    let end = u64::from_be_bytes(k[8..16].try_into().map_err(|_| invalid())?);
    let duty: Duty = get(route, index(claim, actor))?.ok_or_else(invalid)?;
    let (_, _, terms, grant): Frozen = read(route, RESPONSE, claim)?.ok_or_else(invalid)?;
    let Some((block, daa, Some(_))) = read_turn(route, claim, actor, duty.request, duty.deadline, duty.reply.map(|v| v.0), grant)?
    else {
        return Err(invalid());
    };
    if duty.deadline != end
        || (duty.owner.1, duty.owner.2) != (terms.bond, terms.lot)
        || borsh::from_slice::<Hash64>(raw)? != block
        || daa.checked_add(grant.attribution.inclusion_delay_daa).is_none_or(|n| n >= end)
    {
        return Err(invalid());
    }
    Ok(Some(Assessment { claim, actor, block, daa, end }))
}

// The reverse direction matters as well. A second marker at another
// DAA must not reserve an unrelated turn for the same coordinate.
fn original_booking(route: &Route, k: &[u8], raw: &[u8]) -> io::Result<Option<(u64, Hash64, Duty)>> {
    if raw.len() != 128 {
        return Ok(None); // tagged retries have their own reverse index
    }
    let (claim, actor): (Hash64, Hash64) = borsh::from_slice(raw)?;
    if !tracks_supplier(route, claim) {
        return Ok(None);
    }
    let daa = u64::from_be_bytes(k[8..].try_into().map_err(|_| invalid())?);
    let duty: Duty = get(route, index(claim, actor))?.ok_or_else(invalid)?;
    let (first, _): (u64, u64) = get(route, scoped(REQUEST_TURN, claim, actor))?.ok_or_else(invalid)?;
    if first != daa {
        return Err(invalid());
    }
    Ok(Some((daa, claim, duty)))
}

pub(in crate::palw_state_v2::qf1_terminal_court::selected_v3) fn check_assessments(route: &Route) -> io::Result<()> {
    for ((_, k), raw) in route
        .aux
        .range((TABLE, MATERIAL_TURN_DUE.to_vec())..)
        .take_while(|((t, k), _)| *t == TABLE && k.starts_with(MATERIAL_TURN_DUE))
    {
        original_booking(route, k, raw)?;
    }
    // The native key starts with the deadline. Scan the index once per
    // snapshot, not once per claim, to catch a substituted deadline.
    for ((_, k), raw) in route
        .aux
        .range((TABLE, SUPPLIER_DEFAULT_DUE.to_vec())..)
        .take_while(|((t, k), _)| *t == TABLE && k.starts_with(SUPPLIER_DEFAULT_DUE))
    {
        assessment(route, k, raw)?;
    }
    Ok(())
}

impl State {
    /// Reopen physical balances separately from the selected snapshot.
    /// Use the signer frozen at Original even after the bond, assignments
    /// or material cache were released. Other QF1 contracts share these
    /// row tags but have no GC2CRT03 response registration.
    pub fn visit_gc2_funded_turns_v3(
        &self,
        mut visit: impl FnMut(Hash64, u64, Hash64, [TransactionOutpoint; 2], [u64; 2]) -> io::Result<()>,
    ) -> io::Result<()> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(()) };
        // Most restores have no funded empty turn at all.
        let mut funded = route.aux.range((TABLE, MATERIAL_FUNDED_BLOCK.to_vec())..);
        if !funded.next().is_some_and(|((t, k), _)| *t == TABLE && k.starts_with(MATERIAL_FUNDED_BLOCK)) {
            return Ok(());
        }
        for (claim, raw) in rows(route, RESPONSE) {
            visit_claim(route, claim, raw, &mut visit)?;
        }
        Ok(())
    }

    /// A payment query only opens its own response registration and
    /// observations. Do not enumerate registrations for unrelated Claims.
    pub fn visit_gc2_claim_funded_turns_v3(
        &self,
        claim: Hash64,
        mut visit: impl FnMut(Hash64, u64, Hash64, [TransactionOutpoint; 2], [u64; 2]) -> io::Result<()>,
    ) -> io::Result<()> {
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        let raw = route.aux.get(&(TABLE, key(RESPONSE, claim))).ok_or_else(invalid)?;
        visit_claim(route, claim, raw, &mut visit)
    }
}

fn visit_claim(
    route: &Route,
    claim: Hash64,
    raw: &[u8],
    visit: &mut impl FnMut(Hash64, u64, Hash64, [TransactionOutpoint; 2], [u64; 2]) -> io::Result<()>,
) -> io::Result<()> {
    let prefix = public_key(MATERIAL_FUNDED_BLOCK, claim);
    let mut signer = None;
    for ((_, k), _) in route.aux.range((TABLE, prefix.clone())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(&prefix)) {
        let actor = Hash64::from_bytes(k[prefix.len()..].try_into().map_err(|_| invalid())?);
        let (payer, grant) = match signer {
            Some(verified) => verified,
            None => {
                let (_, key, _, grant): Frozen = borsh::from_slice(raw)?;
                let owner = kaspa_hashes::blake2b_512_address_payload(&key);
                signer = Some((owner, grant));
                (owner, grant)
            }
        };
        let duty: Duty = get(route, index(claim, actor))?.ok_or_else(invalid)?;
        let Some((block, daa, Some((points, gross)))) =
            read_turn(route, claim, actor, duty.request, duty.deadline, duty.reply.map(|v| v.0), grant)?
        else {
            return Err(invalid());
        };
        visit(block, daa, payer, points, gross)?;
    }
    Ok(())
}

// A quiet turn cannot rotate response change or consume the allowance.
// Compare at its own edge only: the current owner after a later payment
// or release is not the historical one.
fn check_pair(route: &Route, claim: Hash64, grant: SupplierFunding, pair: Pair) -> io::Result<()> {
    let current = get::<Pair>(route, public_key(SUPPLIER_CHANGE, claim))?.unwrap_or(grant.inputs);
    let available: u64 = get(route, public_key(SUPPLIER_FEE_REMAINING, claim))?.ok_or_else(invalid)?;
    if current != pair || grant.total_fee().is_none_or(|fee| fee > available) {
        return Err(invalid());
    }
    Ok(())
}

// Build once, only for a funded observation after a handoff. Adjacent
// responses can have the same DAA. Index both ordered output identities
// reached from the frozen pair, independently of the order of IBD pages.
struct Handoffs {
    pairs: Vec<[Hash64; 2]>,
    _lease: Option<NativeDemandLeaseV1>,
}

impl Handoffs {
    fn collect(account: &Account, payer: Hash64, grant: SupplierFunding) -> io::Result<Self> {
        let count = account.inputs.len() / 2;
        if count == 0 {
            return Err(invalid());
        }
        let size = count.checked_mul(std::mem::size_of::<[Hash64; 2]>()).ok_or_else(invalid)?;
        let lease = reserve_native_pending_requests_v1(size as u64).map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why))?;
        let mut pairs = Vec::new();
        pairs.try_reserve_exact(count).map_err(|_| io::ErrorKind::OutOfMemory)?;
        if let Some(lease) = &lease {
            lease.materialized_v1();
        }
        account.handoffs(payer, grant, None, |ids| pairs.push(ids))?;
        pairs.sort_unstable();
        Ok(Self { pairs, _lease: lease })
    }
}

fn check_history(
    account: &Account,
    payer: Hash64,
    grant: SupplierFunding,
    pair: Pair,
    daa: u64,
    changes: &mut Option<Handoffs>,
) -> io::Result<()> {
    if pair.iter().any(|p| account.by_input(*p).is_some_and(|(_, spend)| spend.daa < daa)) {
        return Err(invalid());
    }
    if pair == grant.inputs {
        return Ok(());
    }
    if !grant.reuse_response_change || pair.iter().any(|p| p.index != 0) {
        return Err(invalid());
    }
    let ids = pair.map(|p| p.transaction_id);
    if account.receipts.charges.get(&ids[0]).is_none_or(|main| main.daa > daa) {
        return Err(invalid());
    }
    let history = match changes {
        Some(found) => found,
        None => changes.insert(Handoffs::collect(account, payer, grant)?),
    };
    if history.pairs.binary_search(&ids).is_err() {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn check(
    route: &Route,
    claim: Hash64,
    grant: SupplierFunding,
    account: &Account,
    payer: Hash64,
    point: Option<Observed>,
) -> io::Result<Option<u64>> {
    if point.is_none() {
        let prefix = public_key(SUPPLIER_DEFAULT, claim);
        if route.aux.range((TABLE, prefix.clone())..).next().is_some_and(|((t, k), _)| *t == TABLE && k.starts_with(&prefix)) {
            return Err(invalid());
        }
        // A cold snapshot has no creation edge. Check the reverse index
        // before accepting any observation without a retained duty.
        for tag in TAGS {
            let prefix = public_key(tag, claim);
            for ((_, key), _) in
                route.aux.range((TABLE, prefix.clone())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(&prefix))
            {
                let actor = Hash64::from_bytes(key[prefix.len()..].try_into().map_err(|_| invalid())?);
                if !account.receipts.duties.contains_key(&actor) {
                    return Err(invalid());
                }
            }
        }
    }
    let mut changes = None;
    let mut last_funded = None;
    for (&actor, duty) in &account.receipts.duties {
        let Some((block, daa, pair)) = read_turn(route, claim, actor, duty.requested, duty.deadline_exclusive_daa, duty.reply, grant)?
        else {
            continue;
        };
        if let Some((pair, _)) = pair {
            check_history(account, payer, grant, pair, daa, &mut changes)?;
            last_funded = Some(daa.max(last_funded.unwrap_or(daa)));
        }
        if let Some(at) = point {
            if at.daa < daa || block == at.block && daa != at.daa {
                return Err(invalid());
            }
            if block == at.block
                && let Some((pair, _)) = pair
            {
                check_pair(route, claim, grant, pair)?;
            }
        }
    }
    Ok(last_funded)
}

impl court::MaterialAccount {
    // The paired change chain already checked by Account::derive is
    // ordered even across a DAA plateau. Walk it backwards once. Fees
    // creating the observed outputs precede the turn and those consuming
    // them follow it. Independent payments have no such ordering.
    pub(super) fn needs_order(&self, grant: SupplierFunding, daa: u64, observed: Pair) -> io::Result<bool> {
        let funding = self.responses.ok_or_else(invalid)?;
        let fee = grant.total_fee().ok_or_else(invalid)?;
        let mut left = funding.maximum.checked_sub(fee).ok_or_else(invalid)?;
        let mut tied = 0u64;
        for charge in self.charges.values().filter(|p| p.response && p.payer == funding.payer) {
            if charge.daa < daa {
                left = left.checked_sub(charge.amount).ok_or_else(invalid)?;
            } else if charge.daa == daa {
                tied = tied.checked_add(charge.amount).ok_or_else(invalid)?;
            }
        }
        if tied <= left {
            return Ok(false);
        }
        let mut current = funding.current;
        let mut before = false;
        let mut remaining = self.charges.len() / 2;
        while current != funding.original {
            remaining = remaining.checked_sub(1).ok_or_else(invalid)?;
            before |= current == observed;
            let [a, b] = current.map(|p| self.charges.get(&p.transaction_id).copied());
            let (a, b) = (a.ok_or_else(invalid)?, b.ok_or_else(invalid)?);
            if !response_handoff(grant, funding.payer, a, b) || before && a.daa > daa || !before && a.daa < daa {
                return Err(invalid());
            }
            if a.daa == daa {
                let amount = a.amount.checked_add(b.amount).ok_or_else(invalid)?;
                tied = tied.checked_sub(amount).ok_or_else(invalid)?;
                if before {
                    left = left.checked_sub(amount).ok_or_else(invalid)?;
                }
            }
            current = [a.input, b.input];
        }
        if !before && observed != funding.original {
            return Err(invalid());
        }
        Ok(tied > left)
    }

    /// After custody release, ask for the exact selected order only if
    /// independent payments can change the last funded turn's eligibility.
    pub fn released_funded_tie_v3(&self, state: &State, claim: Hash64) -> io::Result<Option<(Hash64, u64)>> {
        let route = state.kernel_route.as_ref().ok_or_else(invalid)?;
        let grant: SupplierFunding = get(route, public_key(SUPPLIER_FUNDING, claim))?.ok_or_else(invalid)?;
        let funding = self.responses.ok_or_else(invalid)?;
        if funding.original != grant.inputs {
            return Err(invalid());
        }
        if funding.remaining >= grant.total_fee().ok_or_else(invalid)? {
            return Ok(None);
        }
        let mut last = None;
        for &actor in self.duties.keys() {
            let Some((block, pair)) = get::<(Hash64, Pair)>(route, scoped(MATERIAL_FUNDED_INPUTS, claim, actor))? else {
                continue;
            };
            let (empty, daa) = state.qf1_material_empty_block(claim, actor).ok_or_else(invalid)?;
            if block != empty {
                return Err(invalid());
            }
            if last.is_none_or(|(_, prior, _)| daa > prior) {
                last = Some((block, daa, pair));
            }
        }
        let Some((block, daa, pair)) = last else { return Ok(None) };
        Ok(self.needs_order(grant, daa, pair)?.then_some((block, daa)))
    }

    /// The signed allowance never increases. Only the last funded turn
    /// needs a prefix sum. A voluntary response from another input still
    /// spends the signer's allowance, including its separately paid leg.
    pub fn check_funded_response_allowance_v3(
        &self,
        grant: SupplierFunding,
        daa: u64,
        mut tied_before: impl FnMut(Hash64) -> io::Result<bool>,
    ) -> io::Result<()> {
        let funding = self.responses.ok_or_else(invalid)?;
        let fee = grant.total_fee().ok_or_else(invalid)?;
        if funding.remaining >= fee {
            return Ok(());
        }
        let mut available = funding.maximum.checked_sub(fee).ok_or_else(invalid)?;
        for charge in self.charges.values().filter(|c| c.response && c.payer == funding.payer) {
            if charge.daa < daa || charge.daa == daa && tied_before(charge.block)? {
                available = available.checked_sub(charge.amount).ok_or_else(invalid)?;
            }
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Edge {
    owner: Option<(Hash64, Hash64)>,
    seen: [bool; 3],
    scheduled: bool,
}

impl Edge {
    pub(super) fn observe(
        &mut self,
        route: &Route,
        point: &Point,
        k: &[u8],
        old: Option<&[u8]>,
        new: Option<&[u8]>,
    ) -> io::Result<()> {
        if k.starts_with(MATERIAL_TURN_DUE) {
            // Check the original booking even when the selected calendar
            // has since been archived. The previous owner and its successor
            // can legitimately appear in separate writes on this edge.
            if let Some(raw) = old
                && let Some((daa, claim, duty)) = original_booking(route, k, raw)?
                && point.daa_score < daa
                && (!route.aux.contains_key(&(TABLE, public_key(COVERED_MATERIAL_SERVICE, claim)))
                    || duty.reply.is_none_or(|(at, _)| (at.block, at.daa) != (point.block, point.daa_score)))
            {
                return Err(invalid());
            }
            if let Some(raw) = new
                && let Some((daa, _, duty)) = original_booking(route, k, raw)?
                && ((duty.request.block, duty.request.daa) != (point.block, point.daa_score) || daa <= point.daa_score)
            {
                return Err(invalid());
            }
            return Ok(());
        }
        if k.starts_with(SUPPLIER_DEFAULT_DUE) {
            let Some(Assessment { claim, actor, block, daa, end }) = assessment(route, k, new.or(old).ok_or_else(invalid)?)? else {
                return Ok(());
            };
            if old.is_some() == new.is_some() || route.aux.get(&(TABLE, k.to_vec())).map(Vec::as_slice) != new {
                return Err(invalid());
            }
            if new.is_some() {
                // Require all three native observation rows on this same
                // edge. A retry or later handoff cannot schedule the cut.
                if (block, daa) != (point.block, point.daa_score)
                    || std::mem::replace(&mut self.scheduled, true)
                    || self.owner.replace((claim, actor)).is_some_and(|prior| prior != (claim, actor))
                {
                    return Err(invalid());
                }
            } else if point.daa_score < end || point.block == block {
                return Err(invalid());
            }
            return Ok(());
        }
        if k.len() != 136 {
            return Ok(());
        }
        if k.starts_with(SUPPLIER_DEFAULT) {
            let claim = Hash64::from_bytes(k[8..72].try_into().map_err(|_| invalid())?);
            if tracks_supplier(route, claim) {
                return Err(invalid());
            }
        }
        let Some(i) = TAGS.iter().position(|tag| k.starts_with(*tag)) else { return Ok(()) };
        let claim = Hash64::from_bytes(k[8..72].try_into().map_err(|_| invalid())?);
        if !route.aux.contains_key(&(TABLE, key(RESPONSE, claim))) {
            return Ok(());
        }
        let actor = Hash64::from_bytes(k[72..].try_into().map_err(|_| invalid())?);
        if old.is_some()
            || new.is_none()
            || new != route.aux.get(&(TABLE, k.to_vec())).map(Vec::as_slice)
            || self.owner.replace((claim, actor)).is_some_and(|prior| prior != (claim, actor))
            || std::mem::replace(&mut self.seen[i], true)
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub(super) fn finish(self, route: &Route, delta: &PalwStateDeltaV2) -> io::Result<()> {
        let Some((claim, actor)) = self.owner else { return Ok(()) };
        let duty: Duty = get(route, index(claim, actor))?.ok_or_else(invalid)?;
        let (_, _, _, grant): Frozen = read(route, RESPONSE, claim)?.ok_or_else(invalid)?;
        let (block, daa, pair) =
            read_turn(route, claim, actor, duty.request, duty.deadline, duty.reply.map(|v| v.0), grant)?.ok_or_else(invalid)?;
        if self.seen != [true, pair.is_some(), pair.is_some()]
            || (block, daa) != (delta.point.block, delta.point.daa_score)
            || duty.reply.is_some()
        {
            return Err(invalid());
        }
        // The initial due owner is the untagged pair. A retry carries
        // a third field; decoding it as an original must fail.
        let due = [MATERIAL_TURN_DUE.as_slice(), &daa.to_be_bytes()].concat();
        let mut removed = false;
        for entry in &delta.entries {
            let Entry::KernelRouteRow { table: TABLE, key, old, new } = entry else { continue };
            if key == &due {
                if removed
                    || new.is_some()
                    || borsh::from_slice::<(Hash64, Hash64)>(old.as_deref().ok_or_else(invalid)?)? != (claim, actor)
                {
                    return Err(invalid());
                }
                removed = true;
            }
        }
        if !removed {
            return Err(invalid());
        }
        if let Some((pair, _)) = pair {
            check_pair(route, claim, grant, pair)?;
        }
        Ok(())
    }
}
