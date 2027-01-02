//! Reconstruct the common reservation axis, independently of stored slot
//! offsets. Each carrier's first selected child is one edge after it, so
//! carrier-to-carrier and accepting-child-to-accepting-child distances agree.
use std::io;

type Id = [u8; 64];

pub(super) struct Prior {
    pub carrier: Id,
    pub child: Option<Id>,
    pub base: u64,
}

pub(super) struct Step {
    pub parent: Id,
    pub blue: u64,
    pub daa: u64,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "inconsistent TB1 booking ancestry")
}

/// Walk just one generation. The reader authenticates header identity and
/// selected parent. Strictly decreasing Blue prevents cycles, but never
/// determines distance. Missing history must not reset the ordinal.
pub(super) fn advance(prior: Prior, current: Id, mut read: impl FnMut(Id) -> io::Result<Step>) -> io::Result<(u64, Id)> {
    if prior.carrier == [0; 64]
        || current == prior.carrier
        || current == [0; 64]
        || prior.child.is_none() && prior.base != 0
        || prior.child.is_some_and(|id| id == [0; 64] || id == prior.carrier)
    {
        return Err(invalid());
    }
    let mut at = current;
    let mut high = None;
    let mut base = prior.base;
    let mut first = None;
    loop {
        let step = read(at)?;
        if high.is_some_and(|(blue, daa)| step.blue >= blue || step.daa > daa) {
            return Err(invalid());
        }
        if at == prior.carrier {
            return Ok((base, first.ok_or_else(invalid)?));
        }
        if step.parent == at || step.parent == [0; 64] {
            return Err(invalid());
        }
        if step.parent == prior.carrier {
            if prior.child.is_some_and(|child| child != at) {
                return Err(invalid());
            }
            first = Some(at);
        }
        base = base.checked_add(1).ok_or_else(invalid)?;
        high = Some((step.blue, step.daa));
        at = step.parent;
    }
}

/// Pin admission to the candidate parent, even when another branch is
/// locally preferred. Return the first accepting child and the subsequent
/// blocks in forward replay order. Never read behind the handover.
pub(super) fn admission_path(
    carrier: Id,
    tip: Id,
    start: u64,
    mut read: impl FnMut(Id) -> io::Result<Step>,
) -> io::Result<(Id, Vec<Id>)> {
    let mut remaining = start.checked_add(1).ok_or_else(invalid)?;
    let mut reverse = Vec::new();
    let (_, child) = advance(Prior { carrier, child: None, base: 0 }, tip, |id| {
        remaining = remaining.checked_sub(1).ok_or_else(invalid)?;
        let step = read(id)?;
        if id != carrier && step.parent != carrier {
            reverse.push(id);
        }
        Ok(step)
    })?;
    reverse.reverse();
    Ok((child, reverse))
}

/// Service clocks can finish before the paid transaction. Count only the
/// remaining selected edges, with one read for the already pinned anchor.
/// The next candidate must precede the exclusive Final end.
pub(super) fn submission_parent(
    (anchor, edge): (Id, u64),
    tip: Id,
    end: u64,
    mut read: impl FnMut(Id) -> io::Result<Step>,
) -> io::Result<u64> {
    let mut budget = end.checked_sub(edge).and_then(|n| n.checked_sub(1)).ok_or_else(invalid)?;
    if budget == 0 || anchor == [0; 64] {
        return Err(invalid());
    }
    if tip == anchor {
        return Ok(edge);
    }
    let (relative, _) = advance(Prior { carrier: anchor, child: None, base: 0 }, tip, |id| {
        budget = budget.checked_sub(1).ok_or_else(invalid)?;
        read(id)
    })?;
    edge.checked_add(relative).ok_or_else(invalid)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(id: Id) -> io::Result<Step> {
        let (blue, daa) = match id[0] {
            1 => (50, 7),
            2 => (73, 7),
            3 => (74, 9),
            4 => (100, 9),
            _ => return Err(io::ErrorKind::NotFound.into()),
        };
        Ok(Step { parent: [id[0] - 1; 64], blue, daa })
    }

    #[test]
    fn pinned_admission_replays_only_the_candidate_parent_branch() {
        let path = |tip, start| admission_path([1; 64], [tip; 64], start, step);
        assert_eq!(path(2, 1).unwrap(), ([2; 64], vec![]));
        assert_eq!(path(4, 3).unwrap(), ([2; 64], vec![[3; 64], [4; 64]]));
        assert!(path(1, 3).is_err());
        assert!(path(2, 0).is_err());
        assert!(path(5, 4).is_err());
        let mut reads = 0;
        assert!(
            admission_path([1; 64], [4; 64], 2, |id| {
                reads += 1;
                step(id)
            })
            .is_err()
        );
        assert_eq!(reads, 3);
        let alternate = admission_path([1; 64], [4; 64], 3, |id| match id[0] {
            3 => Ok(Step { parent: [8; 64], ..step(id)? }),
            8 => step([2; 64]),
            _ => step(id),
        })
        .unwrap();
        assert_eq!(alternate, ([8; 64], vec![[3; 64], [4; 64]]));
    }

    #[test]
    fn paid_parent_after_service_cuts_uses_only_remaining_selected_headers() {
        let at = ([1; 64], 500);
        assert_eq!(submission_parent(at, [1; 64], 502, |_| panic!()).unwrap(), 500);
        assert_eq!(submission_parent(at, [4; 64], 505, step).unwrap(), 503);
        let mut reads = 0;
        assert!(
            submission_parent(at, [4; 64], 504, |id| {
                reads += 1;
                step(id)
            })
            .is_err()
        );
        assert_eq!(reads, 3);
        assert!(submission_parent(at, [5; 64], 509, step).is_err());
        assert!(submission_parent(([1; 64], u64::MAX), [1; 64], u64::MAX, step).is_err());
        assert!(
            submission_parent(([2; 64], 500), [4; 64], 509, |id| {
                let mut h = step(id)?;
                if id == [3; 64] {
                    h.parent = [1; 64];
                }
                Ok(h)
            })
            .is_err()
        );
    }

    fn prior() -> Prior {
        Prior { carrier: [1; 64], child: Some([2; 64]), base: 500 }
    }

    #[test]
    fn blue_jumps_and_flat_daa_do_not_move_or_compress_slots() {
        let initial = Prior { child: None, base: 0, ..prior() };
        assert_eq!(advance(initial, [4; 64], step).unwrap(), (3, [2; 64]));
        assert_eq!(advance(prior(), [4; 64], step).unwrap(), (503, [2; 64]));
        assert!(advance(Prior { child: None, ..prior() }, [4; 64], step).is_err());
        assert!(advance(Prior { base: u64::MAX - 2, ..prior() }, [4; 64], step).is_err());
    }

    #[test]
    fn initial_child_is_the_actual_direct_descendant_even_after_a_branch_change() {
        let initial = || Prior { child: None, base: 0, ..prior() };
        assert_eq!(advance(initial(), [2; 64], step).unwrap(), (1, [2; 64]));
        let alternate = |id| match id {
            x if x == [3; 64] => Ok(Step { parent: [8; 64], ..step(x)? }),
            x if x == [8; 64] => step([2; 64]),
            x => step(x),
        };
        assert_eq!(advance(initial(), [4; 64], alternate).unwrap(), (3, [8; 64]));
        assert!(advance(prior(), [4; 64], alternate).is_err());
    }

    #[test]
    fn stale_child_missing_history_or_unordered_path_cannot_restore_a_booking() {
        assert!(advance(Prior { child: Some([9; 64]), ..prior() }, [4; 64], step).is_err());
        assert!(advance(prior(), [1; 64], step).is_err());
        assert_eq!(advance(prior(), [5; 64], step).unwrap_err().kind(), io::ErrorKind::NotFound);
        for fault in 0..3 {
            assert!(
                advance(prior(), [4; 64], |id| {
                    let mut s = step(id)?;
                    if id == [3; 64] {
                        match fault {
                            0 => s.parent = [4; 64],
                            1 => s.blue = 100,
                            _ => s.daa = 10,
                        }
                    }
                    Ok(s)
                })
                .is_err()
            );
        }
    }
}
/// Resolve up to four receipts and their immediate observers in a single
/// bounded reverse walk. No allocation proportional to the history length.
/// The accepting child occupies base. Blue never determines distance.
type Point = (u64, u64);
pub(super) fn witnesses<const N: usize>(
    prior: Prior,
    tip: Id,
    carriers: [Id; N],
    end: u64,
    mut read: impl FnMut(Id) -> io::Result<Step>,
) -> io::Result<([[Point; 2]; N], Point)> {
    let child = prior.child.ok_or_else(invalid)?;
    let mut left = end.checked_sub(prior.base).ok_or_else(invalid)?;
    if !(1..=4).contains(&N)
        || left > 1_000_000
        || carriers.iter().enumerate().any(|(i, id)| [prior.carrier, child, tip, [0; 64]].contains(id) || carriers[..i].contains(id))
    {
        return Err(invalid());
    }
    let mut tip_daa = None;
    let mut previous = None;
    let mut observed = [None; N];
    let mut depth = 0;
    let base = prior.base;
    let (distance, _) = advance(Prior { base: 0, ..prior }, tip, |id| {
        left = left.checked_sub(1).ok_or_else(invalid)?;
        let step = read(id)?;
        tip_daa.get_or_insert(step.daa);
        if let Some(i) = carriers.iter().position(|carrier| *carrier == id) {
            observed[i] = Some((step.daa, previous.ok_or_else(invalid)?, depth));
        }
        previous = Some(step.daa);
        depth += 1;
        Ok(step)
    })?;
    let parent = base.checked_add(distance - 1).ok_or_else(invalid)?;
    let mut receipts = [[(0, 0); 2]; N];
    let mut last = base;
    for (pair, entry) in receipts.iter_mut().zip(observed) {
        let (included, observer, depth) = entry.ok_or_else(invalid)?;
        let at = parent.checked_sub(depth).ok_or_else(invalid)?;
        if at <= last || at >= parent {
            return Err(invalid());
        }
        *pair = [(at, included), (at + 1, observer)];
        last = at;
    }
    Ok((receipts, (parent, tip_daa.ok_or_else(invalid)?)))
}

pub(super) fn observed_at(
    prior: Prior,
    tip: Id,
    carrier: Id,
    end: u64,
    read: impl FnMut(Id) -> io::Result<Step>,
) -> io::Result<[Point; 3]> {
    let ([[included, observed]], parent) = witnesses(prior, tip, [carrier], end, read)?;
    Ok([included, observed, parent])
}

#[cfg(test)]
#[test]
fn final_reads_all_receipts_once_and_rejects_an_orphan_or_reordering() {
    let walk = |ids: [u8; 4], alternate| {
        let mut reads = 0;
        let result =
            witnesses(Prior { carrier: [1; 64], child: Some([2; 64]), base: 400 }, [12; 64], ids.map(|id| [id; 64]), 412, |id| {
                reads += 1;
                let n = id[0];
                let previous = if alternate && n == 8 { 6 } else { n - 1 };
                Ok(Step { parent: [previous; 64], blue: 500 * u64::from(n), daa: u64::from(n / 3) })
            });
        (reads, result)
    };
    let (count, result) = walk([3, 5, 7, 11], false);
    assert_eq!(count, 12);
    assert_eq!(result.unwrap(), ([[(401, 1), (402, 1)], [(403, 1), (404, 2)], [(405, 2), (406, 2)], [(409, 3), (410, 4)],], (410, 4)));
    for ids in [[3, 5, 7, 12], [3, 5, 5, 9], [3, 7, 5, 9], [3, 5, 7, 13]] {
        assert!(walk(ids, false).1.is_err());
    }
    assert!(walk([3, 5, 7, 11], true).1.is_err());
}

#[cfg(test)]
mod observed_tests {
    use super::*;
    #[test]
    fn receipt_and_observer_use_absolute_selected_edges() {
        let walk = |child, receipt, end| {
            observed_at(Prior { carrier: [1; 64], child: Some([child; 64]), base: 90 }, [6; 64], [receipt; 64], end, |id| {
                Ok(Step { parent: [id[0] - 1; 64], blue: u64::from(id[0]) * 51, daa: u64::from(id[0]) / 2 })
            })
        };
        assert_eq!(walk(2, 3, 96).unwrap(), [(91, 1), (92, 2), (94, 3)]);
        assert_eq!(walk(2, 5, 96).unwrap(), [(93, 2), (94, 3), (94, 3)]);
        for (child, receipt, end) in [(2, 5, 95), (2, 6, 96), (2, 7, 96), (7, 3, 96), (2, 2, 96)] {
            assert!(walk(child, receipt, end).is_err());
        }
    }
}

#[cfg(test)]
#[test]
fn missing_observer_history_is_not_a_missed_slot() {
    let err = observed_at(Prior { carrier: [1; 64], child: Some([2; 64]), base: 90 }, [6; 64], [3; 64], 96, |id| {
        if id == [4; 64] {
            return Err(io::ErrorKind::NotFound.into());
        }
        Ok(Step { parent: [id[0] - 1; 64], blue: u64::from(id[0]), daa: 7 })
    })
    .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::NotFound);
}

#[cfg(test)]
#[test]
fn replay_receipts_through_final_across_flat_daa_and_a_jumping_blue_clock() {
    use super::super::{
        book::Slot,
        follow::{self, Error, Limits, Point, Receipt, Seen, Stage},
    };
    let prior = || Prior { carrier: [1; 64], child: Some([2; 64]), base: 100 };
    let read = |id: Id| {
        let n = id[0];
        let daa = match n {
            0..=11 => 107,
            12..=20 => 108,
            21..=24 => 109,
            _ => 114,
        };
        Ok(Step { parent: [n - 1; 64], blue: 150 * u64::from(n), daa })
    };
    let slots = [(110, 112), (121, 123), (124, 127)].map(|(start, end)| Slot { start, end, load: [1; 9] });
    let point = |(edge, daa)| Point { edge, daa };
    let receipt = |[a, b]: [self::Point; 2]| Receipt { included: point(a), observed: point(b) };
    let limits = Limits {
        exec: (101, 108),
        panel: (109, 117),
        original_end: 109,
        draw_end: 111,
        hard_end: Some(110),
        last_final: 114,
        final_end: 120,
    };
    let (rows, tip) = witnesses(prior(), [22; 64], [10, 13, 21].map(|n| [n; 64]), 123, read).unwrap();
    let [exec, original, panel] = rows.map(receipt);
    let seen =
        Seen { exec_certificate: exec, original: Some(original), panel_certificate: Some(panel), g14: None, final_receipt: None };
    assert_eq!(follow::check(&slots, Stage::G14, point(tip), 109, false, &seen, &limits), Ok(121));
    assert_eq!(follow::check(&slots, Stage::G14, point(tip), 110, false, &seen, &limits), Err(Error::ApprovalWindow));
    let (later, tip) = witnesses(prior(), [25; 64], [10, 13, 21, 23].map(|n| [n; 64]), 127, read).unwrap();
    assert_eq!(&later[..3], &rows);
    let seen = Seen { g14: Some(receipt(later[3])), ..seen };
    assert_eq!(follow::check(&slots, Stage::Final, point(tip), 114, false, &seen, &limits), Ok(124));
    assert_eq!(follow::check(&slots, Stage::Final, point(tip), 115, false, &seen, &limits), Err(Error::FinalWindow));
}
