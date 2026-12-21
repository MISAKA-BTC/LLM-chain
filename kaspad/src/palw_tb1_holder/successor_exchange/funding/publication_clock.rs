//! Local admission of a fee payment. The signed interval is never moved.
//! Packet construction still needs the actual selected close, previous
//! receipts, and the exact original round. No elapsed-time interpolation.
use std::io;
use std::ops::Range;

pub(super) fn permits(
    parent: (u64, u64),
    candidate: (u64, u64),
    window: Range<u64>,
    event_linked: bool,
    mut service_permits: impl FnMut(u64) -> io::Result<bool>,
) -> io::Result<bool> {
    let (blue, daa) = candidate;
    if blue <= parent.0 || daa < parent.1 || window.start >= window.end || daa >= window.end {
        return Ok(false);
    }
    // For a fixed assignment the parent must permit signing and the
    // candidate must permit carriage. One DAA step can skip a subwindow.
    // Event assignments authorize early work only through the selected
    // reservation's event, ancestry and resource rules at the actual candidate.
    if !event_linked && (parent.1 < window.start || (daa != parent.1 && !service_permits(parent.1)?)) {
        return Ok(false);
    }
    service_permits(daa)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_daa_and_blue_jump_do_not_manufacture_an_open_service() {
        for ((blue, daa), expected) in [((41, 10), true), ((61, 10), true), ((40, 10), false), ((43, 9), false), ((42, 20), false)] {
            let mut checked = Vec::new();
            assert_eq!(
                permits((40, 10), (blue, daa), 10..20, false, |point| {
                    checked.push(point);
                    Ok(true)
                })
                .unwrap(),
                expected
            );
            assert_eq!(checked.len(), usize::from(expected));
        }
    }

    #[test]
    fn signed_subwindow_must_cover_both_signing_and_carriage() {
        let check = |a, b| permits((15, a), (16, b), 10..20, false, |d| Ok((12..15).contains(&d))).unwrap();
        assert!(!check(11, 12));
        assert!(check(12, 14));
        assert!(!check(14, 15));
        assert!(!check(14, 19));
    }

    #[test]
    fn event_capacity_is_checked_at_candidate_only_and_never_extends_expiry() {
        for (event, room, expected) in [(false, true, false), (true, false, false), (true, true, true)] {
            assert_eq!(permits((15, 2), (18, 5), 10..20, event, |d| Ok(d == 5 && room)).unwrap(), expected);
        }
        assert!(!permits((15, 18), (17, 20), 10..20, true, |_| Ok(true)).unwrap());
        assert!(!permits((15, 2), (17, 4), 10..10, true, |_| Ok(true)).unwrap());
        assert!(permits((15, 2), (17, 4), 10..20, true, |_| Err(io::ErrorKind::WouldBlock.into())).is_err());
    }
}
