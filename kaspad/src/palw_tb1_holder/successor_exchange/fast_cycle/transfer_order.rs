//! Probe first deliveries of dealer material before dependent cross-checks.
//! Every directed route still goes through the same live capability, journal,
//! cooldown and custody checks. This order neither reserves nor sends.
use std::io;

/// Each of up to three higher seats has two directions. The direct phase is
/// followed by four dealer-specific cross-check phases in the same order.
pub(super) fn probes(
    cursor: usize,
    peers: usize,
    resident_pair: bool,
    mut unattempted: impl FnMut(usize) -> io::Result<bool>,
) -> io::Result<std::iter::Take<std::array::IntoIter<usize, 30>>> {
    if peers > 3 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let direct = peers * 2;
    let count = direct * 5;
    let mut first = 0u8;
    if resident_pair {
        for index in 0..direct {
            if unattempted(index)? {
                first |= 1 << index;
            }
        }
    }
    // Once attempted, even an unanswered direct request loses its priority.
    // At most six such promotions per round can precede a waiting cross-check.
    // Skipped or busy entries do not consume a poll or change the cursor.
    let ahead = move |&i: &usize| i < direct && first & (1 << i) != 0;
    let circular = (0..count).map(move |n| (cursor % count + n) % count);
    let mut order = [0; 30];
    for (slot, index) in order.iter_mut().zip(
        circular
            .clone()
            .filter(ahead)
            .chain(circular.filter(|i| !ahead(i))),
    ) {
        *slot = index;
    }
    Ok(order.into_iter().take(count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_seat_and_cursor_visit_each_route_once() {
        for peers in 0..4 {
            let n = peers * 10;
            for cursor in 0..=n {
                let order = probes(cursor, peers, true, |i| Ok(i % 2 == 0))
                    .unwrap()
                    .collect::<Vec<_>>();
                let legacy = probes(cursor, peers, false, |_| unreachable!())
                    .unwrap()
                    .collect::<Vec<_>>();
                let expected: Vec<_> = (0..n).map(|i| (cursor + i) % n).collect();
                assert_eq!(legacy, expected);
                let (mut first, rest): (Vec<_>, Vec<_>) = expected
                    .into_iter()
                    .partition(|&i| i < peers * 2 && i % 2 == 0);
                first.extend(rest);
                assert_eq!(order, first);
            }
        }
    }

    #[test]
    fn skipped_peer_can_supply_a_row_before_spending_a_cross_attempt() {
        let pick = |fresh: bool, busy: bool| {
            probes(6, 3, true, |i| Ok(fresh && i == 2))
                .unwrap()
                .find(|&i| !busy || i != 2)
        };
        assert_eq!(pick(true, false), Some(2));
        assert_eq!(pick(true, true), Some(6));
        assert_eq!(pick(false, false), Some(6));
    }

    #[test]
    fn a_failed_order_read_does_not_select_a_fallback() {
        assert!(probes(0, 4, true, |_| unreachable!()).is_err());
        assert!(probes(0, 2, true, |_| Err(io::ErrorKind::InvalidData.into())).is_err());
    }
}
