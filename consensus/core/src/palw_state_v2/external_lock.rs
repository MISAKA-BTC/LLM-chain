//! Isolated MXLOCK01. Authentication is sealed at the UTXO boundary. The
//! receiver cannot release an output or replenish consensus capacity.
use super::qf1_terminal_court::TABLE;
use super::*;
use crate::market_external_v1::{LockPolicy, LockRow, Request};
use crate::palw_native_resource_v1::{NativeCoverageV1, NativeHeapV1, native_struct};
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

pub(crate) fn check_snapshot(route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1) -> io::Result<()> {
    let mut rows = route.aux.range((TABLE, ROOT.to_vec())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(ROOT)).peekable();
    if rows.peek().is_none() {
        return Ok(());
    }
    let (policy, n, sum): Totals = borsh::from_slice(route.aux.get(&(TABLE, TOTAL.to_vec())).ok_or(InvalidData)?)?;
    if !policy.valid() || n == 0 || n > policy.max_pending {
        return Err(InvalidData.into());
    }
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
        found += 1;
        held = held.checked_add(row.request.amount).ok_or(InvalidData)?;
    }
    if count != 1 + 3 * found || found != u64::from(n) || sum != held {
        return Err(InvalidData.into());
    }
    Ok(())
}

pub(super) fn check_delta(delta: &PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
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
    if policy != old || n <= start || n > policy.max_pending || 3 * u64::from(n - start) != changes.len() as u64 {
        return Err(bad);
    }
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
        records += 1;
        amount = amount.checked_add(row.request.amount).ok_or(bad.clone())?;
    }
    if records != n - start || sum != amount {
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
        check_delta(&delta).unwrap();
        assert!(lock.admits(&state, &[], &[]).unwrap());
        assert!(!lock.admits(&state, &[lock], &[]).unwrap());
        let last = delta.entries.pop().unwrap();
        assert!(check_delta(&delta).is_err());
        delta.entries.push(make(TOTAL.to_vec(), borsh::to_vec(&(policy, 1u32, 69u128)).unwrap()));
        assert!(check_delta(&delta).is_err());
        delta.entries[3] = last;
        for entry in &delta.entries {
            apply_delta_entry(&mut state, entry, false).unwrap();
        }
        check_snapshot(state.kernel_route.as_ref().unwrap()).unwrap();
        assert_eq!(state.external_lock(id).unwrap(), Some(row));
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
