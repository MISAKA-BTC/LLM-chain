//! Local fee coordination for isolated v4 holders only. The four signed
//! authorities can have just one independent funding chain per payer.
//! Reserving all four chains for the same singleton strands three of them.
//! Consult this before constructing a fresh fee reservation. This rule
//! does not authorize a packet, unlock an input, or change a signed cut.

pub(super) fn scheduled(
    isolated: bool,
    packet: &str,
    seat: usize,
    parent_blue: u64,
    exec_ready: u64,
    panel_ready: u64,
) -> bool {
    if !isolated || packet != "joint-ready.packet" {
        return true;
    }
    // A stalled DAA does not prevent failover. A skipped Blue does not
    // create a backlog of turns. Keep the native checks on both exact cuts,
    // quorum, the candidate Blue, release DAA and selected receipt.
    parent_blue
        .checked_sub(exec_ready.max(panel_ready))
        .is_some_and(|elapsed| seat == (elapsed % 4) as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payers(parent: u64, exec: u64, panel: u64) -> Vec<usize> {
        (0..4)
            .filter(|&i| scheduled(true, "joint-ready.packet", i, parent, exec, panel))
            .collect()
    }

    #[test]
    fn one_payer_for_each_observed_parent_even_after_restart_or_skip() {
        assert!(payers(625, 626, 466).is_empty());
        for (parent, seat) in [
            (626, 0),
            (626, 0),
            (627, 1),
            (628, 2),
            (629, 3),
            (631, 1),
            (626, 0),
        ] {
            assert_eq!(payers(parent, 626, 466), vec![seat]);
            assert_eq!(payers(parent, 466, 626), vec![seat]);
        }
        assert_eq!(payers(u64::MAX, u64::MAX - 2, 1), vec![2]);
    }

    #[test]
    fn static_and_public_mandates_and_individual_duties_keep_their_own_checks() {
        for i in 0..4 {
            assert!(scheduled(false, "joint-ready.packet", i, 626, 626, 466));
            for name in [
                "ready-packet-ref-0-1",
                "epoch-start.packet",
                "role-freeze.packet",
            ] {
                assert!(scheduled(true, name, i, 626, 626, 466));
            }
        }
    }
}
