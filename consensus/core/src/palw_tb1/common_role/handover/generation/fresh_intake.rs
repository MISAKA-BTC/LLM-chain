//! Local signing preflight, not a consensus validity predicate. All scores
//! are necessary lower bounds. Only the selected ledger proves receipt.
use std::io;

pub(super) fn check(
    anchor: (u64, u64),
    exec: u64,
    panel: u64,
    service_from: [u64; 3],
    max_daa_step: u64,
    stability_edges: u64,
) -> io::Result<()> {
    let (blue, daa) = anchor;
    let [freeze_from, batch_from, cert_from] = service_from;
    if max_daa_step == 0 || blue > exec || daa >= freeze_from || freeze_from > batch_from || batch_from > cert_from {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid local EXEC publication clock"));
    }
    // On the ordinary signing path each parent must already admit its
    // service. The candidate crossing the DAA boundary cannot carry it.
    // Stability and the wait for release can overlap. One selected edge
    // costs at least one Blue, even when DAA is stationary.
    let parent_at = |from: u64| u128::from(blue) + u128::from((from - daa).div_ceil(max_daa_step));
    let freeze = (u128::from(exec) + u128::from(stability_edges)).max(parent_at(freeze_from)) + 1;
    let batch = freeze.max(parent_at(batch_from)) + 1;
    let certificate = batch.max(parent_at(cert_from)) + 1;
    // Observe certificate, carry Original, observe Original, close PANEL.
    if certificate + 4 > u128::from(panel) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "fresh EXEC cannot expose the Original in the selected parent before PANEL close",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::check;
    #[test]
    fn original_in_parent_needs_an_observing_child() {
        assert!(check((100, 90), 100, 109, [91; 3], 1, 3).is_err());
        assert!(check((100, 90), 100, 110, [91; 3], 1, 3).is_ok());
    }
    #[test]
    fn signing_parent_reaches_release_before_the_carrier() {
        for anchor in [(100, 90), (98, 88)] {
            assert!(check(anchor, 100, 111, [95; 3], 1, 3).is_err());
            assert!(check(anchor, 100, 112, [95; 3], 1, 3).is_ok());
        }
        assert!(check((100, 90), 100, 110, [95; 3], 2, 3).is_ok());
    }
    #[test]
    fn each_split_service_has_its_own_parent_floor() {
        assert!(check((100, 90), 100, 120, [95, 98, 106], 1, 3).is_err());
        assert!(check((100, 90), 100, 121, [95, 98, 106], 1, 3).is_ok());
        assert!(check((100, 90), 100, 115, [95, 100, 100], 1, 3).is_err());
        assert!(check((100, 90), 100, 116, [95, 100, 100], 1, 3).is_ok());
    }
    #[test]
    fn malformed_clock_and_overflow_never_create_room() {
        assert!(check((100, 90), 99, 120, [95; 3], 1, 3).is_err());
        assert!(check((100, 90), 100, 120, [90; 3], 1, 3).is_err());
        assert!(check((100, 90), 100, 120, [95, 97, 96], 1, 3).is_err());
        assert!(check((100, 90), 100, 120, [95; 3], 0, 3).is_err());
        assert!(check((u64::MAX - 9, 90), u64::MAX - 9, u64::MAX, [91; 3], 1, 3).is_err());
    }
}
