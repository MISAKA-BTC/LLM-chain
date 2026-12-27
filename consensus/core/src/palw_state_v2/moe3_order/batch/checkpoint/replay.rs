//! The child state is visible both before undo and after redo. Check
//! immutable event rows and each nonce step, including intermediate
//! changes to one account within a block. No scan of unrelated history.
use super::*;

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
            continue;
        }
        if let Some(key) = key.strip_prefix(b"MOE3A") {
            let r = child.kernel_route.as_ref().ok_or(INVALID)?;
            for raw in [old, new].into_iter().flatten() {
                authority::grant(r, key, raw).map_err(|_| INVALID)?;
            }
            continue;
        }
        if let Some(key) = key.strip_prefix(CLOSE) {
            let ((block, model, period, root), _, _): Receipt = record(new)?;
            if old.is_some() || block != point.block || receipt_id(block, model, period, root) != hash(key)? {
                return Err(INVALID);
            }
        } else if let Some(key) = key.strip_prefix(CANCEL) {
            let (block, tx): (Hash64, Hash64) = record(new)?;
            let target = hash(key)?;
            let r = child.kernel_route.as_ref().ok_or(INVALID)?;
            if old.is_some()
                || block != point.block
                || tx == target
                || tx == Hash64::default()
                || [OPEN, FILL].into_iter().any(|prefix| r.aux.contains_key(&(TABLE, index(prefix, target))))
            {
                return Err(INVALID);
            }
        } else if let Some(key) = key.strip_prefix(FILL) {
            let ((receipt, _, _), _): Outcome = record(new)?;
            let r = child.kernel_route.as_ref().ok_or(INVALID)?;
            let ((block, model, period, root), _, _): Receipt = r.aux_row(TABLE, &index(CLOSE, receipt)).ok_or(INVALID)?;
            let order = hash(key)?;
            if old.is_some()
                || block != point.block
                || receipt_id(block, model, period, root) != receipt
                || [OPEN, CANCEL].into_iter().any(|prefix| r.aux.contains_key(&(TABLE, index(prefix, order))))
            {
                return Err(INVALID);
            }
        } else {
            venue::check_replayed_trade(child, point, key, old, new)?;
        }
    }
    Ok(())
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
        let key = account_key(b'N', h(5), h(6));
        let cancel = index(CANCEL, h(8));
        let body = borsh::to_vec(&(h(10), h(9))).unwrap();
        route.aux.insert((TABLE, key.clone()), borsh::to_vec(&2u64).unwrap());
        route.aux.insert((TABLE, cancel.clone()), body.clone());
        child.kernel_route = Some(route);
        let nonce = |a: Option<u64>, b: u64| PalwDeltaEntryV2::KernelRouteRow {
            table: TABLE,
            key: key.clone(),
            old: a.map(|v| borsh::to_vec(&v).unwrap()),
            new: Some(borsh::to_vec(&b).unwrap()),
        };
        let entries = vec![
            nonce(None, 1),
            nonce(Some(1), 2),
            PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: cancel, old: None, new: Some(body) },
        ];
        let persisted: Vec<PalwDeltaEntryV2> = borsh::from_slice(&borsh::to_vec(&entries).unwrap()).unwrap();
        check(&child, point, &persisted).unwrap();
        assert!(check(&child, PalwBlockContextV2 { block: h(11), ..point }, &persisted).is_err());
        assert!(check(&child, point, &[nonce(None, 2)]).is_err());
        assert!(check(&child, point, &[nonce(Some(u64::MAX), 0)]).is_err());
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
    }
}
