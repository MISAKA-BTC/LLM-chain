//! Offline, synthetic TB1 exercise. No chain, clock, stored keys or network I/O.
//! The fixture supplies the roster, eligibility, resource and accepted cut anchors.
//! It does NOT validate a lease, ledger inclusion, a real freeze or a Job.
use kaspa_consensus_core::{
    Hash64,
    palw_fast_final600::{EXECUTION_CYCLE_MS, ExecutionRoundRefV2, PurposeV2},
    palw_tb1::{
        Tb1Field, fast_cycle_release as release, fast_cycle_vss as vss,
        qualification::Tb1Roster,
        vss_holder::{VssHolder, bootstrap_dealer_pair},
    },
};
use libcrux_ml_dsa::ml_dsa_87;
use std::{env, time::Instant};

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

fn reference(n: u64, purpose: PurposeV2) -> Option<ExecutionRoundRefV2> {
    let start_ms = EXECUTION_CYCLE_MS.checked_mul(n)?;
    Some(ExecutionRoundRefV2 {
        version: 2,
        network: h(1),
        profile: h(2),
        role_assignment: h(3),
        role_epoch: 1,
        cycle_sequence: n,
        purpose,
        source_anchor: h(4),
        context_commitment: h(if purpose == PurposeV2::Exec { 5 } else { 6 }),
        start_ms,
        end_exclusive_ms: start_ms.checked_add(EXECUTION_CYCLE_MS)?,
    })
}

fn entropy<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    getrandom::getrandom(&mut bytes).expect("OS randomness unavailable");
    bytes
}

fn coefficient() -> Tb1Field {
    loop {
        let mut bytes = entropy::<66>();
        bytes[0] &= 1;
        if let Some(value) = Tb1Field::from_bytes(&bytes) {
            return value;
        }
    }
}

type Keys = [[u8; 2592]; 4];

// reconstruct expects authenticated rows. Verify every packet, even beyond quorum.
fn recover(
    keys: &Keys,
    q: &vss::QualifiedRoundV1,
    freeze: Hash64,
    packets: &[&[u8]],
) -> std::io::Result<release::ReconstructedCycleSeedV1> {
    for packet in packets {
        release::verify_release(keys, q, freeze, packet)?;
    }
    release::reconstruct(q, freeze, packets)
}

fn exercise(target: u64, stalled_predecessor: bool) {
    let actors: [_; 4] = std::array::from_fn(|_| ml_dsa_87::generate_key_pair(entropy()));
    let keys: Keys = std::array::from_fn(|i| actors[i].verification_key.as_slice().try_into().unwrap());
    let public = keys.map(ml_dsa_87::MLDSA87VerificationKey::new);
    let coordinates = vss::coordinates();
    let roster = Tb1Roster { coordinates: &coordinates, holder_keys: &public, f: 1 };
    let sign = |seat: usize, msg: &[u8], domain: &[u8]| ml_dsa_87::sign(&actors[seat].signing_key, msg, domain, entropy()).unwrap();
    let mut exec: Option<(Hash64, Vec<u8>)> = None;
    // Only the failure-injection test runs another round. The CLI never replays a prefix.
    let failure = stalled_predecessor.then(|| (target.checked_sub(1).unwrap(), PurposeV2::Exec));
    let mut stale: Option<Vec<u8>> = None;
    for (n, purpose) in failure.into_iter().chain([(target, PurposeV2::Exec), (target, PurposeV2::Panel)]) {
        let r = reference(n, purpose).expect("unsupported time range");
        r.validate().unwrap();
        let round = r.id();
        let cuts = [10, 20, 30, 40].map(h);
        let ends = vss::project_ends(&keys, round, cuts, 40, &[]).unwrap();
        let mut ready = Vec::new();
        let mut shares: [Vec<_>; 4] = Default::default();
        for (dealer, end) in ends.into_iter().enumerate() {
            let coeff = std::array::from_fn(|_| coefficient());
            let pairs = coordinates.map(|x| bootstrap_dealer_pair(coeff, x));
            let mut holders: Vec<_> = pairs
                .iter()
                .enumerate()
                .map(|(slot, (row, col))| VssHolder::new(roster, round.as_bytes(), dealer as u32, slot as u32, row, col).unwrap())
                .collect();
            for target in 0..4 {
                for peer in 0..4 {
                    if peer != target {
                        let values = holders[peer].cross_check_to(target as u32).unwrap();
                        holders[target].receive_cross_check(peer as u32, values).unwrap();
                    }
                }
                let holder = &holders[target];
                // Honest, complaint-free transcript. All private exchanges completed here.
                for phase in 0..3 {
                    assert!(holder.fast_cycle_messages(&keys, round, cuts, phase, &[], Some(coeff)).unwrap().is_empty());
                }
                let (share, local) = holder.fast_cycle_ready(&keys, round, cuts, 40, &[]).unwrap().unwrap();
                assert_eq!(local, end.unwrap().end);
                shares[target].push((dealer, share));
                let mut msg = vss::ready_message(round, dealer, target, local).unwrap();
                msg.extend_from_slice(sign(target, &msg, vss::READY_CONTEXT).as_slice());
                ready.push(msg);
            }
        }
        let records: Vec<_> = ready.iter().map(|p| (41, p.as_slice())).collect();
        let qualify = |rows: &[(u64, &[u8])]| vss::qualify(&keys, round, h(90), h(50), 50, &ends, rows).unwrap();
        assert!(qualify(&records[..8]).is_none()); // only two dealers
        let q = qualify(&records).unwrap();
        assert_eq!(q.dealer_mask, 15);

        let close = h(60);
        let freeze = h(61);
        let message = release::short_message(round, close, freeze);
        let mut proof = message.clone();
        for seat in 0..3 {
            proof.push(seat as u8);
            proof.extend_from_slice(sign(seat, &message, release::SHORT_DOMAIN).as_slice());
        }
        assert_eq!(release::short_header(&proof).unwrap(), (round, close, freeze));
        assert_eq!(release::verify_short(&keys, &proof).unwrap(), 7);
        assert!(release::verify_short(&keys, &proof[..proof.len() - 1 - release::SIGNATURE_BYTES]).is_err());
        let packets: Vec<_> = shares
            .iter()
            .take(if n == target { 4 } else { 2 })
            .enumerate()
            .map(|(seat, row)| {
                let mut msg = release::release_message(&q, freeze, seat as u8, row).unwrap();
                msg.extend_from_slice(sign(seat, &msg, release::RELEASE_DOMAIN).as_slice());
                msg
            })
            .collect();
        let all: Vec<_> = packets.iter().map(Vec::as_slice).collect();
        if n != target {
            assert_eq!(recover(&keys, &q, freeze, &all).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
            stale = Some(packets[0].clone());
            continue;
        }
        if let Some(old) = stale.take() {
            assert!(recover(&keys, &q, freeze, &[&old, all[1], all[2]]).is_err());
        }
        let full = recover(&keys, &q, freeze, &all).unwrap();
        for missing in 0..4 {
            let mut subset = all.clone();
            subset.remove(missing);
            subset.reverse();
            assert_eq!(recover(&keys, &q, freeze, &subset).unwrap().seed, full.seed);
        }
        for first in 0..4 {
            for second in first + 1..4 {
                assert_eq!(recover(&keys, &q, freeze, &[all[first], all[second]]).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
            }
        }
        assert!(recover(&keys, &q, freeze, &[all[0], all[1], all[0]]).is_err());
        assert!(recover(&keys, &q, h(62), &all).is_err());
        let mut damaged = packets[0].clone();
        *damaged.last_mut().unwrap() ^= 1;
        assert!(recover(&keys, &q, freeze, &[&damaged, all[1], all[2], all[3]]).is_err());
        let other = reference(if n == 0 { 1 } else { n - 1 }, purpose).unwrap().id();
        assert_ne!(other, round);
        assert!(recover(&keys, &vss::QualifiedRoundV1 { round: other, ..q }, freeze, &all).is_err());
        let cert = release::certificate_payload(round, close, freeze, full);
        assert_eq!(release::certificate_header(&cert).unwrap(), (round, close, freeze, full));
        if let Some((prior, packet)) = exec.take() {
            assert_ne!(round, prior);
            assert!(release::verify_release(&keys, &q, freeze, &packet).is_err());
        } else {
            exec = Some((round, packets[0].clone()));
        }
    }
}

fn main() {
    let mut args = env::args().skip(1);
    let n = args.next().and_then(|arg| arg.parse::<u64>().ok()).filter(|&n| reference(n, PurposeV2::Panel).is_some());
    let Some(n) = n.filter(|_| args.next().is_none()) else {
        eprintln!("usage: tb1-direct-round <non-negative sequence within the cycle clock>");
        std::process::exit(2);
    };
    let start = Instant::now();
    exercise(n, false);
    println!(
        "synthetic round={n} purposes=EXEC,PANEL prior_rounds=0 elapsed_ms={} ledger_verified=false",
        start.elapsed().as_millis()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_round_without_predecessor() {
        exercise(1_000_000, false);
    }

    #[test]
    fn unavailable_previous_certificate_does_not_block_new_material_for_same_roster() {
        exercise(103, true);
    }

    #[test]
    fn time_range_is_checked() {
        let limit = u64::MAX / EXECUTION_CYCLE_MS;
        assert!(reference(0, PurposeV2::Exec).is_some());
        assert!(reference(limit - 1, PurposeV2::Exec).is_some());
        assert!(reference(limit, PurposeV2::Exec).is_none());
        assert!(reference(u64::MAX, PurposeV2::Panel).is_none());
    }
}
