//! Local fee coordination for isolated v4 holders only. The four signed
//! authorities can have just one independent funding chain per payer.
//! Reserving all four chains for the same singleton strands three of them.
//! Consult this before constructing a fresh fee reservation. This rule
//! does not authorize a packet, unlock an input, or change a signed cut.

// One local sponsor per ROLE control. The signature quorum still comes
// from the full committee. Only the fee is assigned to this seat.
pub(super) fn role_sponsor(epoch: u64, stage: usize, seat: usize) -> bool {
    stage < 4 && epoch.checked_sub(1).is_some_and(|n| seat == ((n % 4) as usize + stage) % 4)
}

pub(super) fn scheduled(
    isolated: bool,
    packet: &str,
    seat: usize,
    parent_blue: u64,
    exec_ready: u64,
    panel_ready: u64,
    epoch: u64,
) -> bool {
    // A freeze has just one candidate Blue, so a parent-based retry
    // would miss the signed close. Rotate the sponsor by the selected
    // epoch, consistently across restarts and across different parents.
    if isolated && packet == "role-freeze.packet" {
        return role_sponsor(epoch, 0, seat);
    }
    if !isolated || packet != "joint-ready.packet" {
        return true;
    }
    // A stalled DAA does not prevent failover. A skipped Blue does not
    // create a backlog of turns. Keep the native checks on both exact cuts,
    // quorum, the candidate Blue, release DAA and selected receipt.
    parent_blue.checked_sub(exec_ready.max(panel_ready)).is_some_and(|elapsed| seat == (elapsed % 4) as usize)
}

/// A new isolated continuation fixes one sponsor for the entire
/// assignment. A missing ACK, lost mempool entry or Blue jump never grants
/// another seat the right to issue a different payment. Legacy plans above
/// retain their original publication contract.
pub(super) fn continued(packet: &str, epoch: u64, seat: usize) -> bool {
    if packet.starts_with("ready-packet-") || packet.starts_with("vss-") {
        return seat < 4;
    }
    let stage = match packet {
        "joint-ready.packet" | "role-freeze.packet" => 0,
        "epoch-start.packet" => 1,
        _ if packet.starts_with("freeze-certificate-") => 1,
        _ if packet.starts_with("release-batch-") => 2,
        _ if packet.starts_with("certificate-reference-") => 3,
        // The other singleton in the authenticated candidate list is
        // the predecessor certificate, named by the parent authority.
        _ => 2,
    };
    role_sponsor(epoch, stage, seat)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payers(parent: u64, exec: u64, panel: u64) -> Vec<usize> {
        (0..4).filter(|&i| scheduled(true, "joint-ready.packet", i, parent, exec, panel, 1)).collect()
    }

    #[test]
    fn one_payer_for_each_observed_parent_even_after_restart_or_skip() {
        assert!(payers(625, 626, 466).is_empty());
        for (parent, seat) in [(626, 0), (626, 0), (627, 1), (628, 2), (629, 3), (631, 1), (626, 0)] {
            assert_eq!(payers(parent, 626, 466), vec![seat]);
            assert_eq!(payers(parent, 466, 626), vec![seat]);
        }
        assert_eq!(payers(u64::MAX, u64::MAX - 2, 1), vec![2]);
    }

    #[test]
    fn role_controls_distribute_one_payment_per_seat_per_generation() {
        for epoch in [1, 2, 3, 4, 5, u64::MAX] {
            let mut payers = Vec::new();
            for stage in 0..4 {
                let choices = (0..4).filter(|&i| role_sponsor(epoch, stage, i)).collect::<Vec<_>>();
                assert_eq!(choices.len(), 1);
                payers.extend(choices);
            }
            payers.sort();
            assert_eq!(payers, [0, 1, 2, 3]);
        }
        assert!(!role_sponsor(0, 1, 0));
        assert!(!role_sponsor(1, 4, 0));
    }

    #[test]
    fn freeze_has_one_stable_sponsor_across_skips_and_restarts() {
        for (epoch, expected) in [(0, vec![]), (1, vec![0]), (2, vec![1]), (4, vec![3]), (5, vec![0])] {
            for parent in [901, 900, 901, u64::MAX] {
                let seats = (0..4).filter(|&i| scheduled(true, "role-freeze.packet", i, parent, 626, 466, epoch)).collect::<Vec<_>>();
                assert_eq!(seats, expected);
            }
        }
        for i in 0..4 {
            assert!(scheduled(false, "role-freeze.packet", i, 901, 626, 466, 1));
        }
    }

    #[test]
    fn static_and_public_mandates_and_individual_duties_keep_their_own_checks() {
        for i in 0..4 {
            assert!(scheduled(false, "joint-ready.packet", i, 626, 626, 466, 1));
            for name in ["ready-packet-ref-0-1", "epoch-start.packet"] {
                assert!(scheduled(true, name, i, 626, 626, 466, 1));
            }
        }
    }
    #[test]
    fn continuation_has_one_sponsor_even_past_generation_six() {
        for epoch in (1..=512).chain([u64::MAX]) {
            for name in [
                "joint-ready.packet",
                "epoch-start.packet",
                "role-freeze.packet",
                "freeze-certificate-r.packet",
                "release-batch-r.packet",
                "certificate-reference-r.packet",
                "parent.packet",
            ] {
                let seats: Vec<_> = (0..4).filter(|&i| continued(name, epoch, i)).collect();
                assert_eq!(seats.len(), 1);
                if name == "joint-ready.packet" {
                    assert_eq!(seats[0], ((epoch - 1) % 4) as usize);
                }
            }
            assert!((0..4).all(|i| continued("ready-packet-r-0-1", epoch, i)));
        }
        assert!(!(0..4).any(|i| continued("joint-ready.packet", 0, i)));
    }
}
