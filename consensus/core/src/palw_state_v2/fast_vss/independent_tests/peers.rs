//! Four independent processes, ephemeral ML-DSA keys and private local sockets.
//! The parent supplies a synthetic ROLE fixture, clock and freeze. This tests
//! VSS communication and recovery, never node admission or live Final.
use super::*;
use crate::palw_tb1::{
    Tb1Field, fast_cycle_release as wire,
    qualification::Tb1Roster,
    vss_holder::{VssHolder, bootstrap_dealer_pair},
};
use std::{
    io::{Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

fn entropy<const N: usize>() -> [u8; N] {
    let mut value = [0; N];
    getrandom::getrandom(&mut value).unwrap();
    value
}

fn field() -> Tb1Field {
    loop {
        let mut b = entropy::<66>();
        b[0] &= 1;
        if let Some(v) = Tb1Field::from_bytes(&b) {
            return v;
        }
    }
}

struct Seat {
    index: usize,
    links: [Option<UnixStream>; 4],
}

impl Seat {
    fn connect(root: &Path, index: usize) -> Self {
        let address = |i: usize| root.join(i.to_string());
        let listener = UnixListener::bind(address(index)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut links = std::array::from_fn(|_| None);
        let until = Instant::now() + Duration::from_secs(20);
        let configure = |s: &UnixStream| {
            // Darwin can propagate the listener flag to accepted sockets.
            s.set_nonblocking(false).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
            s.set_write_timeout(Some(Duration::from_secs(20))).unwrap();
        };
        for (i, dst) in links.iter_mut().enumerate().take(index) {
            loop {
                assert!(Instant::now() < until);
                match UnixStream::connect(address(i)) {
                    Ok(mut stream) => {
                        configure(&stream);
                        stream.write_all(&[index as u8]).unwrap();
                        *dst = Some(stream);
                        break;
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(10)),
                }
            }
        }
        while links.iter().flatten().count() < 3 {
            assert!(Instant::now() < until);
            if let Ok((mut stream, _)) = listener.accept() {
                configure(&stream);
                let mut id = [0];
                stream.read_exact(&mut id).unwrap();
                let i = usize::from(id[0]);
                assert!(i > index && links[i].replace(stream).is_none());
            } else {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        Self { index, links }
    }

    fn exchange(&mut self, outgoing: [Vec<u8>; 4]) -> [Vec<u8>; 4] {
        std::array::from_fn(|i| {
            if i == self.index {
                return outgoing[i].clone();
            }
            let s = self.links[i].as_mut().unwrap();
            let mut msg = vec![0; outgoing[i].len()];
            if i < self.index {
                s.write_all(&outgoing[i]).unwrap();
                s.read_exact(&mut msg).unwrap();
            } else {
                s.read_exact(&mut msg).unwrap();
                s.write_all(&outgoing[i]).unwrap();
            }
            msg
        })
    }

    fn broadcast(&mut self, message: &[u8]) -> [Vec<u8>; 4] {
        self.exchange(std::array::from_fn(|_| message.to_vec()))
    }
}

fn peer(path: &Path, seat: usize) {
    let mut net = Seat::connect(path, seat);
    let actor = ml_dsa_87::generate_key_pair(entropy());
    let keys: [[u8; 2592]; 4] = net.broadcast(actor.verification_key.as_slice()).map(|p| p.try_into().unwrap());
    let public = keys.map(ml_dsa_87::MLDSA87VerificationKey::new);
    let coordinates = crypto::coordinates();
    let roster = Tb1Roster { coordinates: &coordinates, holder_keys: &public, f: 1 };
    let (_, state, id, _) = independent_fixture(keys);
    let duty = state.fast_cycle_lease(id).unwrap().unwrap();
    let sign = |msg: &[u8], domain: &[u8]| ml_dsa_87::sign(&actor.signing_key, msg, domain, entropy()).unwrap();
    // Every process independently reopens the same four-key recovery, then
    // verifies the consent bytes broadcast by all four owner/worker pairs.
    let owner = ml_dsa_87::generate_key_pair(entropy());
    let owners = net.broadcast(owner.verification_key.as_slice()).map(|p| p.try_into().unwrap());
    let initial = crate::palw_state_v2::fast_cycle::tests::independent_admission::initial_source(owners, keys);
    let message = initial.lease.message();
    let owner_sig = ml_dsa_87::sign(&owner.signing_key, &message, initial.lease.owner_domain(), entropy()).unwrap();
    let worker_sig = sign(&message, initial.lease.worker_domain());
    let mut consent = message;
    for pair in net.broadcast(&[owner_sig.as_slice(), worker_sig.as_slice()].concat()) {
        consent.extend_from_slice(&pair);
    }
    let checked = crate::palw_fast_final600::cycle::verify_consent_at(
        Some(&initial.params), &initial.profile, &initial.selected,
        crate::palw_fast_final600::ConsensusTimeMs(initial.profile.origin_ms), &consent,
    ).unwrap();
    let g1 = checked.lease();
    assert!(g1.initial_resident() && initial.selected.fast_job_authority_active(g1).unwrap());
    let at = initial.selected.last_point().unwrap().daa_score;
    assert!(at < initial.previous_release_daa);
    let mut stale = None;
    let mut last = None;
    let mut exec = None;
    for (lease, profile, n, index) in [
        (&duty.lease, &duty.profile, 102, 0),
        (&duty.lease, &duty.profile, 103, 0),
        (&duty.lease, &duty.profile, 103, 1),
        (g1, &initial.profile, g1.first_sequence, 0),
        (g1, &initial.profile, g1.first_sequence, 1),
    ] {
        let plan = CyclePlanV1::independent(lease, n).unwrap();
        let round = plan.round_refs(lease, profile).unwrap()[index].id();
        let cuts = [10, 20, 30, 40].map(Hash64::from_u64_word);
        let ends = crypto::project_ends(&keys, round, cuts, 40, &[]).unwrap();
        let coeff = std::array::from_fn(|_| field());
        let received = net.exchange(coordinates.map(|x| {
            let (row, column) = bootstrap_dealer_pair(coeff, x);
            row.into_iter().chain(column).flat_map(Tb1Field::to_bytes).collect()
        }));
        let mut shares = Vec::new();
        let mut signed = Vec::new();
        for (dealer, raw) in received.iter().enumerate() {
            let mut parts = raw.chunks_exact(66).map(|b| Tb1Field::from_bytes(b.try_into().unwrap()).unwrap());
            let mut pair = || [parts.next().unwrap(), parts.next().unwrap()];
            let row = pair();
            let col = pair();
            let mut holder = VssHolder::new(roster, round.as_bytes(), dealer as u32, seat as u32, &row, &col).unwrap();
            let checked = net.exchange(std::array::from_fn(|i| {
                if i == seat {
                    return vec![0; 132];
                }
                let (a, b) = holder.cross_check_to(i as u32).unwrap();
                [a.to_bytes(), b.to_bytes()].concat()
            }));
            for (i, value) in checked.iter().enumerate() {
                if i == seat {
                    continue;
                }
                let (a, b) = value.split_at(66);
                holder
                    .receive_cross_check(
                        i as u32,
                        (Tb1Field::from_bytes(a.try_into().unwrap()).unwrap(), Tb1Field::from_bytes(b.try_into().unwrap()).unwrap()),
                    )
                    .unwrap();
            }
            for phase in 0..3 {
                assert!(
                    holder.fast_cycle_messages(&keys, round, cuts, phase, &[], (dealer == seat).then_some(coeff)).unwrap().is_empty()
                );
            }
            let (share, end) = holder.fast_cycle_ready(&keys, round, cuts, 40, &[]).unwrap().unwrap();
            shares.push((dealer, share));
            assert_eq!(ends[dealer].unwrap().end, end);
            let mut msg = crypto::ready_message(round, dealer, seat, end).unwrap();
            msg.extend_from_slice(sign(&msg, crypto::READY_CONTEXT).as_slice());
            signed.extend(net.broadcast(&msg));
        }
        let rows: Vec<_> = signed.iter().map(|p| (41, p.as_slice())).collect();
        let q = crypto::qualify(&keys, round, lease.capacity_reservation, Hash64::from_u64_word(50), 50, &ends, &rows)
            .unwrap()
            .unwrap();
        let close = Hash64::from_u64_word(n * 10 + index as u64);
        let freeze = Hash64::from_u64_word(n * 10 + index as u64 + 2);
        let mut proof = wire::short_message(round, close, freeze);
        let votes = net.broadcast(sign(&proof, wire::SHORT_DOMAIN).as_slice());
        for (i, sig) in votes[..3].iter().enumerate() {
            proof.push(i as u8);
            proof.extend_from_slice(sig);
        }
        assert_eq!(wire::verify_short(&keys, &proof).unwrap(), 7);
        let live = if !lease.initial_resident() && n == 102 { 2 } else { 3 };
        let mut packet = wire::release_message(&q, freeze, seat as u8, &shares).unwrap();
        if seat < live {
            packet.extend_from_slice(sign(&packet, wire::RELEASE_DOMAIN).as_slice());
        } else {
            let len = packet.len() + wire::SIGNATURE_BYTES;
            packet = vec![0; len];
        }
        let delivered = net.broadcast(&packet);
        let packets: Vec<_> = delivered[..live].iter().map(Vec::as_slice).collect();
        for p in &packets {
            wire::verify_release(&keys, &q, freeze, p).unwrap();
        }
        if live < 3 {
            assert_eq!(wire::reconstruct(&q, freeze, &packets).unwrap_err().kind(), io::ErrorKind::WouldBlock);
            stale = Some(delivered[0].clone());
        } else {
            assert!(wire::verify_release(&keys, &q, freeze, stale.as_deref().unwrap()).is_err());
            let recovered = wire::reconstruct(&q, freeze, &packets).unwrap();
            let cert = wire::certificate_payload(round, close, freeze, recovered);
            assert!(net.broadcast(&cert).iter().all(|other| *other == cert));
            assert_ne!(last.replace(recovered.seed), Some(recovered.seed));
            if lease.initial_resident() {
                if index == 0 {
                    exec = Some((round, delivered[0].clone()));
                } else {
                    let (exec_round, share) = exec.take().unwrap();
                    assert_ne!(exec_round, round);
                    assert!(wire::verify_release(&keys, &q, freeze, &share).is_err());
                    eprintln!("G1 synthetic seat={seat} consent_daa={at} exec={exec_round} panel={round}");
                }
            }
        }
    }
}

#[test]
fn independent_round_four_local_processes() {
    const SEAT: &str = "TB1_LOCAL_TEST_SEAT";
    if let Ok(value) = std::env::var(SEAT) {
        let (root, seat) = value.rsplit_once('/').unwrap();
        peer(Path::new(root), seat.parse().unwrap());
        return;
    }
    let home = tempfile::Builder::new().prefix("ir").tempdir_in("/tmp").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut children: Vec<_> = (0..4)
        .map(|i| {
            Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    concat!(module_path!(), "::independent_round_four_local_processes").split_once("::").unwrap().1,
                    "--test-threads=1",
                    "--nocapture",
                ])
                .env(SEAT, home.path().join(i.to_string()))
                .spawn()
                .unwrap()
        })
        .collect();
    let results: Vec<_> = children.iter_mut().map(|child| child.wait().unwrap()).collect();
    assert!(results.iter().all(|s| s.success()));
    for i in 0..4 {
        assert!(home.path().join(i.to_string()).exists());
    }
}
