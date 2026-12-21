//! Immutable deadline ranks plus two journalled paid indexes. The size of a
//! migrated debt book is independent of the pending market clearing queue.
//! All amounts here refer to pre-cut reservations; none debit Burn Credit.
use super::*;

const ORDER: &[u8] = b"MOE3/mdc24/prior-order/v1/";
const TREE: &[u8] = b"MOE3/mdc24/prior-maturity/v1/";

pub(super) fn scan<R: io::Read>(key: &[u8], f: &mut NativeWireReaderV1<R>) -> Option<io::Result<NativeWireShapeV1>> {
    if key.strip_prefix(ORDER).is_some_and(|k| k.len() == 16) {
        Some(Hash64::scan_native_wire_v1(f))
    } else if key.strip_prefix(TREE).is_some_and(|k| k.len() == 4) {
        Some(u64::scan_native_wire_v1(f))
    } else {
        None
    }
}

pub(super) fn present(r: &PalwKernelRouteStateV1) -> bool {
    [PAID, ORDER, TREE].into_iter().any(|p| rows(r, p).next().is_some())
}

fn order(ms: u64, total: u64) -> Vec<u8> {
    [ORDER, &ms.to_be_bytes(), &total.to_be_bytes()].concat()
}
fn parse(key: &[u8]) -> Checked<(u64, u64)> {
    let (a, b) = key.strip_prefix(ORDER).filter(|k| k.len() == 16).ok_or(BAD)?.split_at(8);
    Ok((u64::from_be_bytes(a.try_into().map_err(|_| BAD)?), u64::from_be_bytes(b.try_into().map_err(|_| BAD)?)))
}

// The cumulative amount orders multiple payments at the same millisecond.
pub(super) fn next_time(r: &PalwKernelRouteStateV1, from: u64) -> Checked<Option<u64>> {
    let mut range = r.aux.range((TABLE, order(from, 0))..=(TABLE, order(u64::MAX, u64::MAX)));
    range.next().map(|((_, k), _)| parse(k).map(|(ms, _)| ms)).transpose()
}

fn prefix(r: &PalwKernelRouteStateV1, ms: u64) -> Checked<u64> {
    let mut range = r.aux.range((TABLE, ORDER.to_vec())..=(TABLE, order(ms, u64::MAX)));
    let Some(((_, key), raw)) = range.next_back() else { return Ok(0) };
    let (at, total) = parse(key)?;
    let id: Hash64 = borsh::from_slice(raw).map_err(|_| BAD)?;
    if !r.aux_row::<Paid>(TABLE, &index(PAID, id)).is_some_and(|(t, _, _, n)| t == at && n == total) {
        return Err(BAD);
    }
    Ok(total)
}

fn node(i: u32) -> Vec<u8> {
    [TREE, &i.to_be_bytes()].concat()
}
fn read(r: &PalwKernelRouteStateV1, i: u32) -> Checked<u64> {
    match r.aux.get(&(TABLE, node(i))) {
        None => Ok(0),
        Some(raw) => borsh::from_slice(raw).map_err(|_| BAD),
    }
}
// Fenwick prefix by original deadline, not payment order. At most 32
// lookups or writes per operation because opening.sources is u32.
fn paid_by_rank(r: &PalwKernelRouteStateV1, mut i: u32) -> Checked<u64> {
    let mut total = 0u64;
    while i > 0 {
        total = total.checked_add(read(r, i)?).ok_or(BAD)?;
        i &= i - 1;
    }
    Ok(total)
}

#[derive(Default)]
pub(super) struct Deadlines(Vec<(u64, Hash64, u64)>);
impl Deadlines {
    pub(super) fn insert(&mut self, deadline: u64, id: Hash64, amount: u64) {
        self.0.push((deadline, id, amount));
    }
    pub(super) fn seal(&mut self, expected: u64) -> Checked<()> {
        self.0.sort_unstable();
        let mut total = 0u64;
        for (_, _, n) in &mut self.0 {
            total = total.checked_add(*n).ok_or(BAD)?;
            *n = total;
        }
        if total != expected {
            return Err(BAD);
        }
        Ok(())
    }
    pub(super) fn pay(
        &self,
        b: &mut TransitionBuilder<'_>,
        now: u64,
        until: u64,
        id: Hash64,
        amount: u64,
        claim: Hash64,
        moe2: bool,
    ) -> Checked<()> {
        let rank = self.0.binary_search_by_key(&(until, id), |&(at, key, _)| (at, key)).map_err(|_| BAD)?;
        let mut i = u32::try_from(rank + 1).map_err(|_| BAD)?;
        let r = route(&b.state)?;
        let last = prefix(r, now)?;
        let previous = if rank == 0 { 0 } else { self.0[rank - 1].2 };
        if self.0[rank].2.checked_sub(previous) != Some(amount)
            || (moe2 && id != claim)
            || prefix(r, u64::MAX)? != last
            || now > until
            || amount == 0
            || r.aux.contains_key(&(TABLE, index(PAID, id)))
        {
            return Err(BAD);
        }
        let total = last.checked_add(amount).ok_or(BAD)?;
        b.write_kernel_row_encoded_v1(TABLE, &index(PAID, id), Some(&(now, claim, moe2, total)))?;
        b.write_kernel_row_encoded_v1(TABLE, &order(now, total), Some(&id))?;
        while i as usize <= self.0.len() {
            let next = read(route(&b.state)?, i)?.checked_add(amount).ok_or(BAD)?;
            b.write_kernel_row_encoded_v1(TABLE, &node(i), Some(&next))?;
            let Some(next) = i.checked_add(i & i.wrapping_neg()) else { break };
            i = next;
        }
        Ok(())
    }
    // Charge the original amount until the deadline inclusive. Thereafter
    // only amounts actually paid remain charged. Future payments in an IBD
    // snapshot cannot affect an expired prefix: payment after expiry is invalid.
    pub(super) fn balances(&self, r: &PalwKernelRouteStateV1, now: u64) -> Checked<(u64, u64, u64)> {
        let i = self.0.partition_point(|&(t, _, _)| t < now);
        let expired = if i == 0 { 0 } else { self.0[i - 1].2 };
        let paid_expired = paid_by_rank(r, u32::try_from(i).map_err(|_| BAD)?)?;
        let forfeited = expired.checked_sub(paid_expired).ok_or(BAD)?;
        let charged = self.0.last().map_or(0, |x| x.2).checked_sub(forfeited).ok_or(BAD)?;
        let paid = prefix(r, now)?;
        let old = match now.checked_sub(WINDOW) {
            Some(cut) => prefix(r, cut)?,
            None => 0,
        };
        Ok((charged.checked_sub(paid).ok_or(BAD)?, paid, paid.checked_sub(old).ok_or(BAD)?))
    }
}

pub(super) fn audit(book: &Book, r: &PalwKernelRouteStateV1, now: u64) -> Checked<()> {
    let mut count = 0usize;
    let mut gross = 0u64;
    for ((_, k), raw) in r.aux.range((TABLE, ORDER.to_vec())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(ORDER)) {
        let (ms, n) = parse(k)?;
        let id: Hash64 = borsh::from_slice(raw).map_err(|_| BAD)?;
        let prior = book.prior.get(&id).ok_or(BAD)?;
        let PriorStatus::Pending { deadline_ms } = prior.status else { return Err(BAD) };
        gross = gross.checked_add(prior.amount).ok_or(BAD)?;
        if ms > now
            || ms > deadline_ms.checked_sub(book.opening.cut_ms).ok_or(BAD)?
            || n != gross
            || !r.aux_row::<Paid>(TABLE, &index(PAID, id)).is_some_and(|(t, _, _, v)| t == ms && v == n)
        {
            return Err(BAD);
        }
        count += 1;
    }
    if count != rows(r, PAID).count() {
        return Err(BAD);
    }
    for (key, raw) in rows(r, TREE) {
        let i = u32::from_be_bytes(key.try_into().map_err(|_| BAD)?);
        if i == 0 || i as usize > book.prior.len() || borsh::from_slice::<u64>(raw).map_err(|_| BAD)? == 0 {
            return Err(BAD);
        }
    }
    let mut paid = 0u64;
    for (rank, &(_, id, _)) in book.deadlines.0.iter().enumerate() {
        if r.aux.contains_key(&(TABLE, index(PAID, id))) {
            paid = paid.checked_add(book.prior.get(&id).ok_or(BAD)?.amount).ok_or(BAD)?;
        }
        if paid_by_rank(r, u32::try_from(rank + 1).map_err(|_| BAD)?)? != paid {
            return Err(BAD);
        }
    }
    if paid != gross {
        return Err(BAD);
    }
    Ok(())
}
