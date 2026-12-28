//! The child state is visible both before undo and after redo. Check
//! immutable event rows and each nonce step, including intermediate
//! changes to one account within a block. No scan of unrelated history.
use super::*;
mod book;

const INVALID: PalwStateV2Error = DeltaMismatch("market delta does not match its selected block");
type Checked<T> = Result<T, PalwStateV2Error>;

fn record<T: borsh::BorshDeserialize>(raw: Option<&[u8]>) -> Checked<T> {
    borsh::from_slice(raw.ok_or(INVALID)?).map_err(|_| INVALID)
}

fn hash(raw: &[u8]) -> Checked<Hash64> {
    Ok(Hash64::from_bytes(raw.try_into().map_err(|_| INVALID)?))
}

pub(in crate::palw_state_v2::moe3_order::batch) fn check(
    child: &PalwChainStateV2,
    point: PalwBlockContextV2,
    entries: &[PalwDeltaEntryV2],
) -> Checked<()> {
    venue::control::check_replay(child, point, entries)?;
    venue::supply::check_replay(child, point, entries)?;
    crate::palw_state_v2::moe3_award::permanent::check_replay(child, point, entries)?;
    reservations::replay::check(child, entries)?;
    let mut releases = book::Releases::default();
    let mut created_pin = false;
    let mut clock_written = false;
    for entry in entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } = entry else { continue };
        if !key.starts_with(b"MOE3") {
            continue;
        }
        let (old, new) = (old.as_deref(), new.as_deref());
        if let Some(key) = key.strip_prefix(b"MOE3N") {
            let prev = old.map(|v| record::<u64>(Some(v))).transpose()?.unwrap_or_default();
            if key.len() != 128 || prev.checked_add(1) != Some(record::<u64>(new)?) {
                return Err(INVALID);
            }
            releases.nonce(key)?;
            continue;
        }
        if let Some(key) = key.strip_prefix(b"MOE3A") {
            let r = child.kernel_route.as_ref().ok_or(INVALID)?;
            for raw in [old, new].into_iter().flatten() {
                authority::grant(r, key, raw).map_err(|_| INVALID)?;
            }
            continue;
        }
        if key.as_slice() == BURN_ONLY {
            let route = child.kernel_route.as_ref().ok_or(INVALID)?;
            if created_pin || clock_written || old.is_some() || new.is_none()
                || route.aux.get(&(TABLE, key.clone())).map(Vec::as_slice) != new
            { return Err(INVALID); }
            created_pin = true;
            continue;
        }
        if key.as_slice() == CLOCK {
            let route = child.kernel_route.as_ref().ok_or(INVALID)?;
            let (origin, now, profile): Clock = record(new)?;
            let pinned = fee::pinned(route, profile.activation_daa)?;
            if clock_written || created_pin != (old.is_none() && pinned)
                || route.aux.get(&(TABLE, key.clone())).map(Vec::as_slice) != new
                || point.daa_score < profile.activation_daa || now < origin
            { return Err(INVALID); }
            if old.is_some() {
                let (start, last, previous): Clock = record(old)?;
                if start != origin || previous != profile || last < start || now < last { return Err(INVALID); }
            } else if now != origin { return Err(INVALID); }
            clock_written = true;
            continue;
        }
        if let Some(key) = key.strip_prefix(OPEN) {
            let route = child.kernel_route.as_ref().ok_or(INVALID)?;
            for raw in [old, new].into_iter().flatten() {
                fee::pending(route, record(Some(raw))?)?;
            }
            releases.open(child, point, hash(key)?, old, new)?;
        } else if let Some(key) = key.strip_prefix(CLOSE) {
            let close: Receipt = record(new)?;
            let (block, model, period, root) = close.0;
            let r = child.kernel_route.as_ref().ok_or(INVALID)?;
            if old.is_some() || block != point.block || receipt_id(block, model, period, root) != hash(key)?
                || r.aux.get(&(TABLE, index(CLOSE, hash(key)?))).map(Vec::as_slice) != new
            {
                return Err(INVALID);
            }
            releases.close(hash(key)?, close)?;
        } else if let Some(key) = key.strip_prefix(CANCEL) {
            let (block, tx): (Hash64, Hash64) = record(new)?;
            let target = hash(key)?;
            let r = child.kernel_route.as_ref().ok_or(INVALID)?;
            if old.is_some()
                || block != point.block
                || r.aux.get(&(TABLE, index(CANCEL, target))).map(Vec::as_slice) != new
                || tx == target
                || tx == Hash64::default()
                || [OPEN, FILL].into_iter().any(|prefix| r.aux.contains_key(&(TABLE, index(prefix, target))))
            {
                return Err(INVALID);
            }
            releases.cancel(target, tx)?;
        } else if let Some(key) = key.strip_prefix(FILL) {
            let outcome: Outcome = record(new)?;
            let receipt = outcome.0.0;
            let r = child.kernel_route.as_ref().ok_or(INVALID)?;
            let close: Receipt = r.aux_row(TABLE, &index(CLOSE, receipt)).ok_or(INVALID)?;
            let (block, model, period, root) = close.0;
            let order = hash(key)?;
            if old.is_some()
                || block != point.block
                || r.aux.get(&(TABLE, index(FILL, order))).map(Vec::as_slice) != new
                || receipt_id(block, model, period, root) != receipt
                || [OPEN, CANCEL].into_iter().any(|prefix| r.aux.contains_key(&(TABLE, index(prefix, order))))
            {
                return Err(INVALID);
            }
            releases.fill(order, outcome, close)?;
        } else {
            venue::check_replayed_trade(child, point, key, old, new)?;
        }
    }
    if created_pin && !clock_written { return Err(INVALID); }
    releases.finish()?;
    venue::replay::check_batch(child, entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};
    #[test]
    fn replay_checks_same_block_nonce_steps_and_cancel_identity_on_both_edges() {
        let h = Hash64::from_u64_word;
        let point = PalwBlockContextV2 { block: h(10), daa_score: 10, blue_score: 10, subsidy: 0 };
        let mut child = PalwChainStateV2::genesis();
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        route.aux.insert((TABLE, key(b'z', h(5).as_byte_slice())), borsh::to_vec(&h(4)).unwrap());
        let key = account_key(b'N', h(5), h(6));
        let cancel = index(CANCEL, h(8));
        let body = borsh::to_vec(&(h(10), h(9))).unwrap();
        route.aux.insert((TABLE, key.clone()), borsh::to_vec(&2u64).unwrap());
        route.aux.insert((TABLE, cancel.clone()), body.clone());
        let p = Profile {
            activation_daa: 10, max_step_ms: 500, lot_atoms: 3, max_tick: 300,
            max_orders: 8, max_lots: 30, listing: None, mdc: None,
        };
        route.aux.insert((TABLE, CLOCK.to_vec()), borsh::to_vec(&(1u64, 2u64, p)).unwrap());
        child.kernel_route = Some(route);
        let nonce = |a: Option<u64>, b: u64| PalwDeltaEntryV2::KernelRouteRow {
            table: TABLE,
            key: key.clone(),
            old: a.map(|v| borsh::to_vec(&v).unwrap()),
            new: Some(borsh::to_vec(&b).unwrap()),
        };
        let pending: Pending = ((h(5), h(6), venue::ROUND_BASE, true), (101, 2, 2000, 10000), (20, false));
        let mut entries = vec![
            nonce(None, 1),
            PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: index(OPEN, h(8)), old: Some(borsh::to_vec(&pending).unwrap()), new: None },
            PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: cancel, old: None, new: Some(body) },
            nonce(Some(1), 2),
        ];
        let mut holds = reservations::Changes::new();
        reservations::rebuild(&mut holds, p, pending).unwrap();
        for (key, row) in holds {
            entries.push(PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old: Some(borsh::to_vec(&row).unwrap()), new: None });
        }
        let persisted: Vec<PalwDeltaEntryV2> = borsh::from_slice(&borsh::to_vec(&entries).unwrap()).unwrap();
        check(&child, point, &persisted).unwrap();
        assert!(check(&child, PalwBlockContextV2 { block: h(11), ..point }, &persisted).is_err());
        assert!(check(&child, point, &[nonce(None, 2)]).is_err());
        assert!(check(&child, point, &[nonce(Some(u64::MAX), 0)]).is_err());
        assert!(check(&child, point, &persisted[2..]).is_err());
        assert!(check(&child, point, &persisted[..3]).is_err());
        let root = child.state_root();
        for row in persisted.iter().rev() {
            apply_delta_entry(&mut child, row, true).unwrap();
        }
        assert_eq!(child.moe3_next_nonce(h(5), h(6)), Ok(0));
        for row in &persisted {
            apply_delta_entry(&mut child, row, false).unwrap();
        }
        check(&child, point, &persisted).unwrap();
        assert_eq!(child.state_root(), root);

        let mut replacement = persisted;
        let replace = |id, owner| {
            let mut next = pending;
            next.0.1 = owner;
            next.1.0 = 99;
            PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: index(OPEN, id), old: None, new: Some(borsh::to_vec(&next).unwrap()) }
        };
        replacement.insert(3, replace(h(9), h(6)));
        let mut next = pending;
        next.1.0 = 99;
        let r = child.kernel_route.as_mut().unwrap();
        r.aux.insert((TABLE, index(OPEN, h(9))), borsh::to_vec(&next).unwrap());
        r.rebuild_market_schedule().unwrap();
        let mut additions = reservations::Changes::new();
        reservations::rebuild(&mut additions, p, next).unwrap();
        for (key, row) in additions {
            let bytes = borsh::to_vec(&row).unwrap();
            r.aux.insert((TABLE, key.clone()), bytes.clone());
            replacement.push(PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old: None, new: Some(bytes) });
        }
        check(&child, point, &replacement).unwrap();
        replacement[3] = replace(h(9), h(7));
        assert!(check(&child, point, &replacement).is_err());
        replacement[3] = replace(h(12), h(6));
        assert!(check(&child, point, &replacement).is_err());
    }
}
