//! Isolated MXLOCK01. Authentication is sealed at the UTXO boundary. The
//! receiver cannot release an output or replenish consensus capacity.
use super::{external_settlement::selected, restore_scratch::Scratch};
use super::qf1_terminal_court::TABLE;
use super::*;
use crate::market_external_v1::{LockPolicy, LockRow, Request};
use crate::palw_native_resource_v1::native_struct;
use std::io::{self, ErrorKind::InvalidData};

native_struct!(AcceptedLock; policy, request, source_tx, intent_tx);
native_struct!(Request; network, genesis, owner, asset, amount, destination, nonce, source, policy);
native_struct!(LockPolicy; network, genesis, tx_profile, activation_daa, service, asset, destination, escrow, max_amount, max_pending, max_rows, max_bytes);

const ROOT: &[u8] = b"MXLOCK01/";
const TOTAL: &[u8] = b"MXLOCK01/total";
const ROW: &[u8] = b"MXLOCK01/r";
type Totals = (LockPolicy, u32, u128);
fn primary(id: Hash64) -> Vec<u8> {
    [ROW, id.as_byte_slice()].concat()
}
fn keys(req: &Request) -> [Vec<u8>; 2] {
    [
        [b"MXLOCK01/s".as_slice(), req.source.as_byte_slice()].concat(),
        [b"MXLOCK01/n".as_slice(), req.policy.as_byte_slice(), req.owner.as_byte_slice(), &req.nonce.to_le_bytes()].concat(),
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AcceptedLock {
    policy: LockPolicy,
    request: Request,
    source_tx: Hash64,
    intent_tx: Hash64,
}

impl AcceptedLock {
    pub fn transaction(&self) -> Hash64 {
        self.intent_tx
    }
    pub fn open(policy: LockPolicy, tx: &impl crate::tx::VerifiableTransaction) -> io::Result<Self> {
        let request = policy.open(tx)?;
        Ok(Self { request, policy, source_tx: tx.tx().inputs[0].previous_outpoint.transaction_id, intent_tx: tx.tx().id() })
    }
    pub fn admits(&self, state: &PalwChainStateV2, prior: &[Self], batch: &[Self]) -> io::Result<bool> {
        let request = self.request;
        let n = state.lock_totals(&self.policy)?.0 as usize;
        Ok(n.saturating_add(prior.len()).saturating_add(batch.len()) < self.policy.max_pending as usize
            && !prior.iter().chain(batch).any(|x| {
                x.policy != self.policy
                    || x.request.source == request.source
                    || x.intent_tx == self.intent_tx
                    || (x.request.owner, x.request.nonce) == (request.owner, request.nonce)
            })
            && state.external_lock_available(&self.policy, &request)?)
    }
}

impl PalwChainStateV2 {
    fn lock_value(&self, key: &[u8]) -> io::Result<Option<&[u8]>> {
        let route = self.kernel_route.as_ref().ok_or(InvalidData)?;
        Ok(route.aux.get(&(TABLE, key.to_vec())).map(Vec::as_slice))
    }
    fn lock_totals(&self, policy: &LockPolicy) -> io::Result<(u32, u128)> {
        let Some(bytes) = self.lock_value(TOTAL)? else { return Ok((0, 0)) };
        let (old, n, sum): Totals = borsh::from_slice(bytes)?;
        if old != *policy || n == 0 || n > old.max_pending || sum < u128::from(n) || sum > u128::from(n) * u128::from(old.max_amount) {
            return Err(InvalidData.into());
        }
        Ok((n, sum))
    }
    pub fn external_lock(&self, id: Hash64) -> io::Result<Option<LockRow>> {
        let Some(bytes) = self.lock_value(&primary(id))? else { return Ok(None) };
        let row: LockRow = borsh::from_slice(bytes)?;
        let (policy, _, _): Totals = borsh::from_slice(self.lock_value(TOTAL)?.ok_or(InvalidData)?)?;
        self.lock_totals(&policy)?;
        if !valid_row(id, &policy, &row) {
            return Err(InvalidData.into());
        }
        for key in keys(&row.request) {
            if self.lock_value(&key)? != Some(id.as_byte_slice()) {
                return Err(InvalidData.into());
            }
        }
        Ok(Some(row))
    }
    pub fn external_lock_available(&self, policy: &LockPolicy, request: &Request) -> io::Result<bool> {
        let [source, nonce] = keys(request);
        Ok(policy.matches(request)
            && self.lock_totals(policy)?.0 < policy.max_pending
            && self.lock_value(&primary(request.id()?))?.is_none()
            && self.lock_value(&source)?.is_none()
            && self.lock_value(&nonce)?.is_none())
    }
}

fn valid_row(id: Hash64, policy: &LockPolicy, row: &LockRow) -> bool {
    policy.matches(&row.request)
        && row.request.id().ok() == Some(id)
        && row.daa >= policy.activation_daa
        && row.source_tx != row.intent_tx
        && ![row.source_tx, row.intent_tx, row.block].contains(&Hash64::default())
}

// V1 retained a source transaction and a commitment to the full outpoint.
// For known lock transactions only owner change at index 1 can be reused.
// Do not invent an index or require archived bodies for unrelated sources.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Link {
    Intent,
    Input(Hash64),
}

struct LockUses(Scratch<(Hash64, Link, Hash64, u64)>);

impl LockUses {
    fn new(count: usize) -> io::Result<Self> {
        Ok(Self(Scratch::new(count.checked_mul(2).ok_or(InvalidData)?)?))
    }

    fn record(&mut self, row: &LockRow) -> io::Result<()> {
        self.0.push((row.intent_tx, Link::Intent, row.request.owner, row.daa))?;
        self.0.push((row.source_tx, Link::Input(row.request.source), row.request.owner, row.daa))
    }

    fn validate(&mut self) -> io::Result<()> {
        let mut last = None;
        for (tx, role, owner, daa) in self.0.sorted() {
            match role {
                Link::Intent => {
                    if last.is_some_and(|(id, _, _)| id == *tx) { return Err(InvalidData.into()); }
                    last = Some((*tx, *owner, *daa));
                }
                Link::Input(source) => {
                    if let Some((id, previous, at)) = last
                        && id == *tx
                        && (previous != *owner || at >= *daa
                            || *source != Request::source_id(&crate::tx::TransactionOutpoint::new(id, 1)))
                    {
                        return Err(InvalidData.into());
                    }
                }
            }
        }
        Ok(())
    }
}

/// Replay of MXLOCK01 counts the principal once and never releases it.
/// The old contract stores neither a payment nor a fee in this table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReplayHolds {
    pending: u32,
    held: u128,
}

impl ReplayHolds {
    pub fn pending(self) -> u32 {
        self.pending
    }

    pub fn held(self) -> u128 {
        self.held
    }

    pub fn with_lock(self, row: &LockRow) -> io::Result<Self> {
        Ok(Self {
            pending: self.pending.checked_add(1).ok_or(InvalidData)?,
            held: self.held.checked_add(row.request.amount).ok_or(InvalidData)?,
        })
    }
}

/// Read-only check of a complete retained inventory, including rows that
/// no longer exist on the selected branch. V1 did not retain a source
/// index, so only known carriers can be checked for owner change.
pub fn check_retained_rows(policy: &LockPolicy, rows: &[LockRow]) -> io::Result<()> {
    retained_holds(policy, rows).map(drop)
}

/// Return the archived V1 obligations only after validating the original
/// policy, capacity, carrier uses and unique source and nonce keys.
pub fn retained_holds(policy: &LockPolicy, rows: &[LockRow]) -> io::Result<ReplayHolds> {
    if rows.len() > policy.max_pending as usize || !policy.valid() {
        return Err(InvalidData.into());
    }
    let mut holds = ReplayHolds::default();
    for row in rows {
        if !valid_row(row.request.id()?, policy, row) {
            return Err(InvalidData.into());
        }
        holds = holds.with_lock(row)?;
    }
    check_retained_funding(rows)?;
    Ok(holds)
}

/// Check one original inventory before a recovery reader opens native
/// state. This does not authenticate the policy, branch or balances.
pub fn check_retained_funding(rows: &[LockRow]) -> io::Result<()> {
    if rows.is_empty() { return Ok(()); }
    let mut uses = LockUses::new(rows.len())?;
    for row in rows {
        uses.record(row)?;
    }
    uses.validate()?;
    drop(uses);
    // The policy is common to all rows. Reconstruct the two unique keys
    // which the normal walk checks against the original auxiliary table.
    let mut keys = Scratch::new(rows.len().checked_mul(2).ok_or(InvalidData)?)?;
    for row in rows {
        keys.push((false, row.request.source, 0u64))?;
        keys.push((true, row.request.owner, row.request.nonce))?;
    }
    if keys.sorted().windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(InvalidData.into());
    }
    Ok(())
}

pub(super) fn fold(
    builder: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    batch: &[AcceptedLock],
) -> Result<(), PalwStateV2Error> {
    let Some(first) = batch.first() else { return Ok(()) };
    let policy = first.policy;
    let bad = PalwStateV2Error::DeltaMismatch("invalid isolated market lock");
    if !builder.extras.private_common_admission
        || !builder
            .extras
            .exec_schedule_policy
            .as_ref()
            .is_some_and(|s| s.activation_daa == policy.activation_daa && s.purpose_domain == policy.profile_id())
    {
        return Err(bad);
    }
    let (mut n, mut sum) = builder.state.lock_totals(&policy).map_err(|_| bad.clone())?;
    for lock in batch {
        let request = lock.request;
        let id = request.id().map_err(|_| bad.clone())?;
        let row = LockRow { request, source_tx: lock.source_tx, intent_tx: lock.intent_tx, block: ctx.block, daa: ctx.daa_score };
        if lock.policy != policy
            || n >= policy.max_pending
            || !valid_row(id, &policy, &row)
            || !builder.state.external_lock_available(&policy, &request).map_err(|_| bad.clone())?
        {
            return Err(bad);
        }
        builder.write_kernel_row_encoded_v1(TABLE, &primary(id), Some(&row))?;
        for key in keys(&request) {
            builder.write_kernel_row_encoded_v1(TABLE, &key, Some(&id))?;
        }
        n += 1;
        sum = sum.checked_add(request.amount).ok_or(bad.clone())?;
    }
    builder.write_kernel_row_encoded_v1(TABLE, TOTAL, Some(&(policy, n, sum)))
}

impl PalwChainStateV2 {
    /// Cold-start / import only. Read the retained rows in primary-key order.
    /// The caller discards all observations if any row or the final totals fail.
    pub fn visit_external_locks_v1(&self, visit: impl FnMut(&LockPolicy, &LockRow) -> io::Result<()>) -> io::Result<()> {
        self.review_external_locks_v1(visit).map(drop)
    }

    /// Expose the checked stored totals from the same walk as the rows.
    pub fn review_external_locks_v1(
        &self,
        mut visit: impl FnMut(&LockPolicy, &LockRow) -> io::Result<()>,
    ) -> io::Result<ReplayHolds> {
        let Some(route) = &self.kernel_route else { return Ok(ReplayHolds::default()) };
        walk(route, |policy, row| {
            at_tip(self.last_point(), row)?;
            visit(policy, row)
        })
    }
}

fn at_tip(tip: Option<&PalwBlockContextV2>, row: &LockRow) -> io::Result<()> {
    selected(tip, row.block, row.daa)?;
    Ok(())
}

pub(crate) fn check_selected_snapshot(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    tip: Option<&PalwBlockContextV2>,
) -> io::Result<()> {
    walk(route, |_, row| at_tip(tip, row)).map(drop)
}

pub(crate) fn check_snapshot(route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1) -> io::Result<()> {
    walk(route, |_, _| Ok(())).map(drop)
}

fn walk(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    mut visit: impl FnMut(&LockPolicy, &LockRow) -> io::Result<()>,
) -> io::Result<ReplayHolds> {
    let mut rows = route.aux.range((TABLE, ROOT.to_vec())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(ROOT)).peekable();
    if rows.peek().is_none() {
        return Ok(ReplayHolds::default());
    }
    let (policy, n, sum): Totals = borsh::from_slice(route.aux.get(&(TABLE, TOTAL.to_vec())).ok_or(InvalidData)?)?;
    if !policy.valid() || policy.network.as_bytes() != route.header.policy.network_domain || n == 0 || n > policy.max_pending {
        return Err(InvalidData.into());
    }
    if u64::from(n) * 3 + 1 > route.aux.len() as u64 { return Err(InvalidData.into()); }
    if rows.clone().filter(|((_, k), _)| k.starts_with(ROW)).take(n as usize).count() != n as usize {
        return Err(InvalidData.into());
    }
    let mut intents = LockUses::new(n as usize)?;
    let mut count = 0u64;
    let mut found = 0u64;
    let mut held = 0u128;
    for ((_, k), bytes) in rows {
        count += 1;
        if count > 1 + 3 * u64::from(n) {
            return Err(InvalidData.into());
        }
        if !k.starts_with(ROW) {
            continue;
        }
        let row: LockRow = borsh::from_slice(bytes)?;
        let id = row.request.id()?;
        if *k != primary(id) || !valid_row(id, &policy, &row) {
            return Err(InvalidData.into());
        }
        for key in keys(&row.request) {
            if route.aux.get(&(TABLE, key)).map(Vec::as_slice) != Some(id.as_byte_slice()) {
                return Err(InvalidData.into());
            }
        }
        intents.record(&row)?;
        visit(&policy, &row)?;
        found += 1;
        held = held.checked_add(row.request.amount).ok_or(InvalidData)?;
    }
    if count != 1 + 3 * found || found != u64::from(n) || sum != held || intents.validate().is_err() {
        return Err(InvalidData.into());
    }
    Ok(ReplayHolds { pending: n, held: sum })
}

pub(super) fn check_delta(delta: &PalwStateDeltaV2, network: Option<Hash64>) -> Result<(), PalwStateV2Error> {
    let bad = PalwStateV2Error::DeltaMismatch("isolated market lock replay");
    let mut changes = std::collections::BTreeMap::new();
    let mut prior = None;
    for e in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table, key, old, new } = e else { continue };
        if !key.starts_with(ROOT) {
            continue;
        }
        if *table != TABLE || changes.insert(key.as_slice(), new.as_deref().ok_or(bad.clone())?).is_some() {
            return Err(bad);
        }
        if key == TOTAL {
            prior = old.as_deref();
        } else if old.is_some() {
            return Err(bad);
        }
    }
    if changes.is_empty() {
        return Ok(());
    }
    let decode = |b: &[u8]| borsh::from_slice::<Totals>(b).map_err(|_| bad.clone());
    let (policy, n, sum) = decode(changes.remove(TOTAL).ok_or(bad.clone())?)?;
    let (old, start, mut amount) = prior.map(decode).transpose()?.unwrap_or((policy, 0, 0));
    if Some(policy.network) != network || policy != old || n <= start || n > policy.max_pending || 3 * u64::from(n - start) != changes.len() as u64 {
        return Err(bad);
    }
    if prior.is_some() && (start == 0 || !(u128::from(start)..=u128::from(start) * u128::from(old.max_amount)).contains(&amount)) {
        return Err(bad);
    }
    let mut intents = LockUses::new((n - start) as usize)
        .map_err(|e| super::external_settlement::local_or_invalid(e, bad.clone()))?;
    let mut records = 0;
    for (key, bytes) in &changes {
        if !key.starts_with(ROW) {
            continue;
        }
        let row: LockRow = borsh::from_slice(bytes).map_err(|_| bad.clone())?;
        let id = row.request.id().map_err(|_| bad.clone())?;
        if !valid_row(id, &policy, &row)
            || *key != primary(id)
            || row.block != delta.point.block
            || row.daa != delta.point.daa_score
            || keys(&row.request).iter().any(|k| changes.get(k.as_slice()).copied() != Some(id.as_byte_slice()))
        {
            return Err(bad);
        }
        intents.record(&row).map_err(|_| bad.clone())?;
        records += 1;
        amount = amount.checked_add(row.request.amount).ok_or(bad.clone())?;
    }
    if records != n - start || sum != amount || intents.validate().is_err() {
        return Err(bad);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};

    #[test]
    fn tx07_native_replay_checks_all_indexes_amount_capacity_and_undo() {
        let h = Hash64::from_u64_word;
        let policy = LockPolicy {
            network: h(1),
            genesis: h(2),
            tx_profile: h(3),
            activation_daa: 4,
            service: h(5),
            asset: h(6),
            destination: h(7),
            escrow: h(8),
            max_amount: 100,
            max_pending: 2,
            max_rows: 2,
            max_bytes: 4096,
        };
        let req = Request {
            network: h(1),
            genesis: h(2),
            owner: h(9),
            asset: h(6),
            amount: 70,
            destination: h(7),
            nonce: 1,
            source: h(10),
            policy: policy.id(),
        };
        let lock = AcceptedLock { policy, request: req, source_tx: h(11), intent_tx: h(12) };
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default()));
        let before = state.state_root();
        let id = req.id().unwrap();
        let point = PalwBlockContextV2 { block: h(13), daa_score: 10, blue_score: 9, subsidy: 0 };
        let row = LockRow { request: req, source_tx: h(11), intent_tx: h(12), block: h(13), daa: 10 };
        let make = |key, value| PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old: None, new: Some(value) };
        let [source, nonce] = keys(&req);
        let mut delta = PalwStateDeltaV2 {
            point,
            entries: vec![
                make(primary(id), borsh::to_vec(&row).unwrap()),
                make(source, borsh::to_vec(&id).unwrap()),
                make(nonce, borsh::to_vec(&id).unwrap()),
                make(TOTAL.to_vec(), borsh::to_vec(&(policy, 1u32, 70u128)).unwrap()),
            ],
        };
        check_delta(&delta, Some(policy.network)).unwrap();
        assert!(check_delta(&delta, Some(h(99))).is_err());
        let second = Request { nonce: 2, source: h(15), ..req };
        let second_id = second.id().unwrap();
        let mut repeated = delta.entries[..3].to_vec();
        repeated.push(make(primary(second_id), borsh::to_vec(&LockRow { request: second, source_tx: h(30), ..row }).unwrap()));
        for k in keys(&second) {
            repeated.push(make(k, borsh::to_vec(&second_id).unwrap()));
        }
        repeated.push(make(TOTAL.to_vec(), borsh::to_vec(&(policy, 2u32, 140u128)).unwrap()));
        let duplicate = PalwStateDeltaV2 { point, entries: repeated };
        assert!(check_delta(&duplicate, Some(policy.network)).is_err());
        for (index, owner, at, ok) in [(0, h(9), 11, false), (1, h(9), 11, true),
            (2, h(9), 11, false), (1, h(9), 10, false), (1, h(99), 11, false)] {
            let source = Request::source_id(&crate::tx::TransactionOutpoint::new(row.intent_tx, index));
            let mut trace = LockUses::new(2).unwrap();
            let next = LockRow { request: Request { source, owner, ..second }, source_tx: row.intent_tx,
                intent_tx: h(90), block: h(91), daa: at };
            trace.record(&next).unwrap();
            trace.record(&row).unwrap();
            assert_eq!(trace.validate().is_ok(), ok);
            assert_eq!(check_retained_rows(&policy, &[next, row]).is_ok(), ok);
        }
        let mut fork = state.clone();
        for entry in &duplicate.entries {
            apply_delta_entry(&mut fork, entry, false).unwrap();
        }
        assert!(check_snapshot(fork.kernel_route.as_ref().unwrap()).is_err());
        assert!(lock.admits(&state, &[], &[]).unwrap());
        assert!(!lock.admits(&state, &[lock], &[]).unwrap());
        let last = delta.entries.pop().unwrap();
        assert!(check_delta(&delta, Some(policy.network)).is_err());
        delta.entries.push(make(TOTAL.to_vec(), borsh::to_vec(&(policy, 1u32, 69u128)).unwrap()));
        assert!(check_delta(&delta, Some(policy.network)).is_err());
        delta.entries[3] = last;
        for entry in &delta.entries {
            apply_delta_entry(&mut state, entry, false).unwrap();
        }
        check_snapshot(state.kernel_route.as_ref().unwrap()).unwrap();
        assert_eq!(state.external_lock(id).unwrap(), Some(row));
        let mut loaded = state.clone();
        loaded.last_point = Some(point);
        let mut seen = Vec::new();
        loaded.visit_external_locks_v1(|p, r| { seen.push((*p, *r)); Ok(()) }).unwrap();
        assert_eq!(seen, [(policy, row)]);
        let expected = ReplayHolds { pending: 1, held: 70 };
        assert_eq!(loaded.review_external_locks_v1(|_, _| Ok(())).unwrap(), expected);
        assert_eq!(retained_holds(&policy, &[row]).unwrap(), expected);
        assert!(loaded.review_external_locks_v1(|_, _| Err(InvalidData.into())).is_err());
        let mut stale = loaded.clone();
        stale.kernel_route.as_mut().unwrap().aux.insert((TABLE, TOTAL.to_vec()), borsh::to_vec(&(policy, 1u32, 69u128)).unwrap());
        assert!(stale.review_external_locks_v1(|_, _| Ok(())).is_err());
        loaded.last_point.as_mut().unwrap().daa_score -= 1;
        assert!(loaded.visit_external_locks_v1(|_, _| Ok(())).is_err());
        assert_ne!(state.state_root(), before);
        assert!(!state.external_lock_available(&policy, &Request { nonce: 2, ..req }).unwrap());
        assert!(!state.external_lock_available(&policy, &Request { source: h(15), ..req }).unwrap());
        let second = AcceptedLock { request: Request { source: h(15), nonce: 2, ..req }, intent_tx: h(16), ..lock };
        assert!(second.admits(&state, &[], &[]).unwrap());
        assert!(!second.admits(&state, &[], &[lock]).unwrap());
        for entry in delta.entries.iter().rev() {
            apply_delta_entry(&mut state, entry, true).unwrap();
        }
        assert_eq!(state.state_root(), before);
        assert!(state.external_lock(id).unwrap().is_none());
    }
}
