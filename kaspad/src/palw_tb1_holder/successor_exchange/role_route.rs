//! Route one already-authorized message per turn. Prioritize the rotating
//! collector, then visit every other peer even if that collector is offline.
//! A relay preference confers no permission to sign, publish or spend.

pub(super) fn collector(epoch: u64, stage: usize) -> Option<usize> {
    if stage >= 4 {
        return None;
    }
    Some(((epoch.checked_sub(1)? % 4) as usize + stage) % 4)
}

/// The cursor is a route ordinal, never the destination of the last send.
/// Only ordinals 8..12 carry ROLE. EXEC and PANEL retain their original order.
pub(super) fn peer(route: usize, epoch: u64, stage: usize) -> usize {
    let offset = if (8..12).contains(&route) { collector(epoch, stage).unwrap_or(0) } else { 0 };
    (route % 4 + offset) % 4
}

/// A stale pre-dial view has not spent a network turn. Keep one priority
/// turn for the ROLE collector, still charged at the normal polling rate.
/// A repeat, a hard error or any actual dial always yields to the next
/// route. No ballot, share, permit or deadline is cached here.
pub(super) fn after_check(route: usize, routes: usize, held: bool, result: &std::io::Result<()>) -> (usize, bool) {
    if routes == 12 && route == 8 && !held && result.as_ref().is_err_and(|e| e.kind() == std::io::ErrorKind::WouldBlock) {
        (route, true)
    } else {
        ((route + 1) % routes, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_generation_does_not_send_the_batch_to_the_freeze_collector_first() {
        assert_eq!(peer(8, 2, 1), 2);
        assert_eq!(peer(8, 2, 2), 3);
        for local in 0..3 {
            assert_eq!((8..12).map(|r| peer(r, 2, 2)).find(|&p| p != local), Some(3));
        }
    }

    #[test]
    fn stale_before_dial_preserves_one_collector_turn_only() {
        let stale = Err(std::io::ErrorKind::WouldBlock.into());
        for stage in [1, 2] {
            let (next, held) = after_check(8, 12, false, &stale);
            assert!(held);
            assert_eq!(peer(next, 2, stage), collector(2, stage).unwrap());
            assert_eq!(after_check(next, 12, held, &stale), (9, false));
            assert_eq!(after_check(next, 12, held, &Ok(())), (9, false));
        }
        for routes in [8, 12] {
            for route in 0..routes {
                let rotate = ((route + 1) % routes, false);
                assert_eq!(after_check(route, routes, false, &Ok(())), rotate);
                assert_eq!(after_check(route, routes, false, &Err(std::io::ErrorKind::InvalidData.into())), rotate);
                if route != 8 {
                    assert_eq!(after_check(route, routes, false, &stale), rotate);
                }
            }
        }
    }

    #[test]
    fn preserves_all_routes_and_rotates_after_failed_dials() {
        for epoch in [1, 2, 3, 4, 5, 6, 7, 8, u64::MAX] {
            for stage in 0..4 {
                for route in 0..8 {
                    assert_eq!(peer(route, epoch, stage), route % 4);
                }
                let first = collector(epoch, stage).unwrap();
                assert_eq!(peer(8, epoch, stage), first);
                for local in 0..4 {
                    for start in 0..4 {
                        let mut seen = [false; 4];
                        for turn in 0..4 {
                            let dest = peer(8 + (start + turn) % 4, epoch, stage);
                            if dest == local {
                                continue;
                            }
                            assert!(!seen[dest]);
                            seen[dest] = true;
                        }
                        assert!(!seen[local]);
                        assert_eq!(seen.into_iter().filter(|v| *v).count(), 3);
                    }
                }
            }
        }
        assert_eq!(collector(0, 1), None);
        assert_eq!(collector(1, 4), None);
    }
}
