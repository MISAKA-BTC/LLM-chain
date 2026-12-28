//! A cursor is a search hint only. Authority is always the current selected
//! receipt chain followed by the funded-duty and custody checks in release.
use super::{ConsensusApi, Hash64, RecoveryPurpose, handover_votes, io};
use kaspa_consensus_core::palw_tb1::vss_public::successor_ready::CommonVssEpoch;

#[derive(Clone, Copy)]
pub(super) struct Cursor<T> {
    joint: T,
    // The first block of the current backwards pass. New descendants are
    // examined on the following pass, even when the tip advanced mid-scan.
    start: T,
    next: T,
    stop: T,
    recheck: bool,
}

// A busy lookup must not erase earlier pages. Keep only scan coordinates,
// never an authorization. scan() checks the joint and ancestry on reuse and
// fetches a hit again. Hard failures drop the affected cursor and propagate.
pub(super) fn advance<T: Copy>(
    cursors: &mut std::collections::BTreeMap<(Hash64, u64), Cursor<T>>,
    key: (Hash64, u64),
    lookup: impl FnOnce(Option<Cursor<T>>) -> io::Result<(Cursor<T>, Option<T>)>,
) -> io::Result<Option<T>> {
    match lookup(cursors.get(&key).copied()) {
        Ok((cursor, hit)) => {
            cursors.insert(key, cursor);
            Ok(hit)
        }
        Err(error) => {
            if error.kind() != io::ErrorKind::WouldBlock {
                cursors.remove(&key);
            }
            Err(error)
        }
    }
}

fn scan<T: Copy + Eq>(
    tip: T,
    joint: T,
    prior: Option<Cursor<T>>,
    ancestor: impl Fn(T, T) -> io::Result<bool>,
    parent: impl Fn(T) -> io::Result<T>,
    matches: impl FnOnce(&[T]) -> io::Result<Option<T>>,
) -> io::Result<(Cursor<T>, Option<T>)> {
    let mut c = Cursor { joint, start: tip, next: tip, stop: joint, recheck: false };
    if let Some(old) = prior
        && old.joint == joint
        && ancestor(old.start, tip)?
    {
        if old.next == old.stop {
            c.stop = old.start;
        } else {
            c = old;
        }
    }
    let mut batch = Vec::with_capacity(64);
    let limit = if c.recheck { 1 } else { 64 };
    c.recheck = false;
    for _ in 0..limit {
        if c.next == c.stop {
            break;
        }
        batch.push(c.next);
        let prev = parent(c.next)?;
        if prev == c.next {
            return Err(io::Error::other("cyclic TB1 selected parent"));
        }
        c.next = prev;
    }
    let hit = matches(&batch)?;
    if let Some(block) = hit {
        if !batch.contains(&block) {
            return Err(io::Error::other("TB1 receipt outside selected slice"));
        }
        // Revalidate a hit on every poll. Never trust a cached receipt.
        c.next = block;
        c.recheck = true;
    }
    Ok((c, hit))
}

fn belongs<T: Copy + Eq>(
    panel: bool,
    block: T,
    joint: T,
    exec_for: impl FnOnce(T) -> Option<T>,
    prep_for: impl FnOnce(T) -> Option<T>,
) -> bool {
    let exec = if panel { exec_for(block) } else { Some(block) };
    exec.and_then(prep_for) == Some(joint)
}

pub(super) fn find(
    native: &dyn ConsensusApi,
    tip: Hash64,
    epoch: &CommonVssEpoch,
    purpose: RecoveryPurpose,
    prior: Option<Cursor<Hash64>>,
) -> io::Result<(Cursor<Hash64>, Option<Hash64>)> {
    let stale = || io::Error::from(io::ErrorKind::WouldBlock);
    if !epoch.has_selected_joint() || purpose == RecoveryPurpose::Role {
        return Err(stale());
    }
    let import = native.pruning_import_status().map_err(io::Error::other)?.0.epoch;
    handover_votes::current(native, tip, import)?;
    let mut prepared = None;
    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
        if state.last_point().is_none_or(|p| p.block != tip) || prepared.is_some() {
            return Err(stale());
        }
        let joint = state.tb1_common_joint_ready(epoch.assignment)?.filter(|j| j.matches_common(epoch)).ok_or_else(stale)?;
        prepared = Some(joint.block);
        Ok(())
    })?;
    let joint = prepared.ok_or_else(stale)?;
    let ancestor = |a, b| if a == b { Ok(true) } else { native.is_chain_ancestor_of(a, b).map_err(io::Error::other) };
    if !ancestor(joint, tip)? {
        return Err(stale());
    }
    let result = scan(
        tip,
        joint,
        prior,
        ancestor,
        |id| native.get_selected_parent_hash(id).map_err(io::Error::other),
        |batch| {
            if batch.is_empty() {
                return Ok(None);
            }
            let mut found = None;
            native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
                if state.last_point().is_none_or(|p| p.block != tip)
                    || found.is_some()
                    || !state.tb1_common_joint_ready(epoch.assignment)?.is_some_and(|j| j.block == joint && j.matches_common(epoch))
                {
                    return Err(stale());
                }
                found = Some(batch.iter().copied().find(|id| {
                    belongs(
                        purpose == RecoveryPurpose::Panel,
                        *id,
                        joint,
                        |block| state.tb1_panel_close(block)?.exec_close_for(block),
                        |block| state.tb1_exec_close_receipt(block)?.preparation_for(block),
                    )
                }));
                Ok(())
            })?;
            found.ok_or_else(stale)
        },
    )?;
    handover_votes::current(native, tip, import)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn step(tip: u64, joint: u64, last: Option<Cursor<u64>>, hit: u64) -> (Cursor<u64>, Option<u64>) {
        scan(
            tip,
            joint,
            last,
            |a, b| Ok(a <= b),
            |n| Ok(n - 1),
            |ids| {
                assert!(ids.len() <= 64);
                Ok(ids.contains(&hit).then_some(hit))
            },
        )
        .unwrap()
    }
    #[test]
    fn interrupted_page_preserves_position_but_never_certifies_a_hit() {
        let key = (Hash64::from_u64_word(8), 0);
        let mut cursors = std::collections::BTreeMap::new();
        let first = advance(&mut cursors, key, |prior| Ok(step(175, 1, prior, 55))).unwrap();
        assert_eq!(first, None);
        let busy = |_: Option<Cursor<u64>>| Err(io::Error::from(io::ErrorKind::WouldBlock));
        assert!(advance(&mut cursors, key, busy).is_err());
        assert_eq!(advance(&mut cursors, key, |prior| Ok(step(180, 1, prior, 55))).unwrap(), Some(55));
        assert!(advance(&mut cursors, key, busy).is_err());
        assert_eq!(advance(&mut cursors, key, |prior| Ok(step(182, 1, prior, 0))).unwrap(), None);
        // The former pass started at 175. Its progress is invalid on a shorter fork.
        assert_eq!(advance(&mut cursors, key, |prior| Ok(step(120, 1, prior, 119))).unwrap(), Some(119));
        assert!(advance(&mut cursors, key, |_| Err(io::ErrorKind::InvalidData.into())).is_err());
        assert!(!cursors.contains_key(&key));
    }

    #[test]
    fn cold_cursor_progresses_and_rechecks_receipt() {
        let (a, r) = step(131, 1, None, 2);
        assert_eq!(r, None);
        let (b, r) = step(135, 1, Some(a), 2);
        assert_eq!(r, None);
        let (c, r) = step(139, 1, Some(b), 2);
        assert_eq!(r, Some(2));
        assert_eq!(step(140, 1, Some(c), 0).1, None);
    }
    #[test]
    fn later_arrivals_and_forks_are_not_skipped() {
        let (a, _) = step(100, 1, None, 0);
        let (b, _) = step(109, 1, Some(a), 107);
        assert_eq!(step(110, 1, Some(b), 107).1, Some(107));
        assert_eq!(step(99, 1, Some(a), 96).1, Some(96));
        assert_eq!(step(120, 100, Some(a), 110).1, Some(110));
        assert_eq!(step(120, 100, None, 100).1, None);
    }
    #[test]
    fn panel_requires_its_original_exec_and_joint() {
        let panel = |id| (id == 17).then_some(11);
        let exec = |id| (id == 11).then_some(3);
        assert!(belongs(true, 17, 3, panel, exec));
        assert!(belongs(false, 11, 3, panel, exec));
        assert!(!belongs(true, 17, 4, panel, exec));
        assert!(!belongs(true, 18, 3, panel, exec));
        assert!(!belongs(false, 17, 3, panel, exec));
        assert!(!belongs(true, 17, 3, panel, |_| None));
    }
    #[test]
    fn recheck_is_constant_and_foreign_hits_fail_closed() {
        let (cursor, _) = step(100, 1, None, 95);
        let (_, found) = scan(
            110,
            1,
            Some(cursor),
            |_, _| Ok(true),
            |n| Ok(n - 1),
            |ids| {
                assert_eq!(ids, &[95]);
                Ok(None)
            },
        )
        .unwrap();
        assert_eq!(found, None);
        assert!(scan(100, 1, None, |_, _| Ok(true), |n| Ok(n - 1), |_| Ok(Some(101))).is_err());
        assert!(scan(100, 1, None, |_, _| Ok(true), Ok, |_| Ok(None)).is_err());
    }
}
