//! Retained outbox previews against the independently prepared 103rd cycle.
//! Only the dispatcher is under test. Freeze and publication rows below are
//! synthetic checkpoints, not accepted Job or Original evidence.
use super::*;
use crate::{
    palw_fast_worker_v1::{PacketDispositionV1 as Status, packet_at_parent},
    palw_tb1::Tb1Field,
    tx::{ScriptPublicKey, UtxoEntry},
};
use libcrux_ml_dsa::ml_dsa_87;

struct Coins(Vec<(TransactionOutpoint, u64)>);
impl ConsensusApi for Coins {
    fn get_virtual_utxo_entry(&self, point: TransactionOutpoint) -> Option<UtxoEntry> {
        let amount = self.0.iter().find(|(p, _)| *p == point)?.1;
        Some(UtxoEntry::new(amount, ScriptPublicKey::default(), 1, false))
    }
}

#[test]
fn original_deadlines_are_exclusive_and_phase_end_is_inclusive() {
    let mut w = PublicationWindowV1 {
        short_through: 400,
        release_from: 100,
        release_through: 400,
        certificate_from: 100,
        through: 400,
        deadline_daa: 200,
        deadline_ms: Some(300),
    };
    assert!(!w.expired(199, ConsensusTimeMs(299)));
    assert!(w.expired(200, ConsensusTimeMs(299)));
    assert!(w.expired(199, ConsensusTimeMs(300)));
    w.deadline_ms = None;
    assert!(!w.expired(199, ConsensusTimeMs(400)));
    assert!(w.expired(199, ConsensusTimeMs(401)));
}

#[test]
fn worker_address_survives_ready_short_share_and_certificate_replay() {
    let (mut state, id) = super::super::independent_tests::joint_ready_fixture();
    let lease = state.fast_cycle_lease(id).unwrap().unwrap();
    let coins = Coins(lease.seats.iter().map(|(_, b)| (b.0, state.bond(b).unwrap().collateral)).collect());
    let keys = role_keys(&state, id).unwrap();
    let actors: [_; 4] = std::array::from_fn(|i| ml_dsa_87::generate_key_pair([33 + i as u8; 32]));
    let addresses = keys.map(|k| kaspa_hashes::blake2b_512_address_payload(&k));
    let raw = crate::mldsa87_primitives::mldsa87_key_id(&keys[0]);
    assert_ne!(raw, addresses[0]);
    let ready = state.fast_vss_ready(id, 103).unwrap().unwrap();
    let q = ready.rounds[0];
    let round = q.round;
    let clock = ConsensusTimeMs(lease.profile.cycle_start(103).unwrap());
    let preview =
        |s: &PalwChainStateV2, holder, bytes: &[u8]| packet_at_parent(&coins, s, &lease, 103, round, holder, clock, "", bytes);
    let receipt = state
        .fast_vss_packets(round, true)
        .unwrap()
        .into_iter()
        .find(|r| crypto::inspect_ready(&r.payload).unwrap().holder == 0)
        .unwrap();
    assert_eq!(preview(&state, addresses[0], &receipt.payload).unwrap(), Status::Accepted { block: receipt.accepted.block });
    assert!(preview(&state, raw, &receipt.payload).is_err());
    assert!(preview(&state, addresses[1], &receipt.payload).is_err());

    let cycle = cycle_id(id, 103);
    let mut close = ready.accepted;
    close.clock_ms = clock.0;
    let mut freeze = FastRoundFreezeReceiptV1 {
        cycle,
        purpose: 0,
        round,
        close,
        selected_parent: lease.lease.source_anchor,
        preparation: ready.accepted.block,
        qual_root: q.qual_root,
        consumer_root: Hash64::from_u64_word(71),
        policy_root: lease.profile.id(),
        freeze: Hash64::default(),
    };
    freeze.freeze = freeze.commitment();
    let message = wire::short_message(round, close.block, freeze.freeze);
    let mut short = message.clone();
    for (i, actor) in actors.iter().enumerate().take(3) {
        short.push(i as u8);
        short.extend_from_slice(ml_dsa_87::sign(&actor.signing_key, &message, wire::SHORT_DOMAIN, [0; 32]).unwrap().as_slice());
    }
    assert_eq!(preview(&state, addresses[0], &short).unwrap(), Status::Waiting);
    assert!(preview(&state, raw, &short).is_err());
    state.kernel_route.as_mut().unwrap().aux.insert((TABLE, key(FREEZE, round)), borsh::to_vec(&freeze).unwrap());
    assert_eq!(preview(&state, addresses[0], &short).unwrap(), Status::Ready);
    let accepted = Status::Accepted { block: close.block };
    let record = |payload| borsh::to_vec(&FastPublicationPacketV1 { cycle, round, accepted: close, payload }).unwrap();
    state.kernel_route.as_mut().unwrap().aux.insert((TABLE, key(SHORT, round)), record(short.clone()));
    assert_eq!(preview(&state, addresses[0], &short).unwrap(), accepted);

    let mut releases = vec![];
    for i in 0..4 {
        let shares: Vec<_> = (0..4)
            .filter(|d| q.dealer_mask & (1 << d) != 0)
            .map(|d| {
                let mut value = [0; 66];
                value[65] = (10 + d + i + 1) as u8;
                (d, Tb1Field::from_bytes(&value).unwrap())
            })
            .collect();
        let mut bytes = wire::release_message(&q, freeze.freeze, i as u8, &shares).unwrap();
        let sig = ml_dsa_87::sign(&actors[i].signing_key, &bytes, wire::RELEASE_DOMAIN, [0; 32]).unwrap();
        bytes.extend_from_slice(sig.as_slice());
        assert!(preview(&state, raw, &bytes).is_err());
        assert!(preview(&state, addresses[(i + 1) % 4], &bytes).is_err());
        assert_eq!(preview(&state, addresses[i], &bytes).unwrap(), Status::Ready);
        if i == 3 {
            releases.push(bytes);
            break;
        }
        let k = [SHARE, round.as_byte_slice(), &[i as u8]].concat();
        state.kernel_route.as_mut().unwrap().aux.insert((TABLE, k), record(bytes.clone()));
        assert_eq!(preview(&state, addresses[i], &bytes).unwrap(), accepted);
        releases.push(bytes);
    }
    let packets: Vec<_> = releases[..3].iter().map(Vec::as_slice).collect();
    let recovered = wire::reconstruct(&q, freeze.freeze, &packets).unwrap();
    let cert = wire::certificate_payload(round, close.block, freeze.freeze, recovered);
    assert_eq!(preview(&state, addresses[0], &cert).unwrap(), Status::Ready);
    assert!(preview(&state, raw, &cert).is_err());
    let row = FastCertificateReceiptV1 {
        cycle,
        purpose: 0,
        round,
        close: close.block,
        freeze: freeze.freeze,
        accepted: close,
        parent: freeze.selected_parent,
        release_root: recovered.release_root,
        seed: recovered.seed,
    };
    state.kernel_route.as_mut().unwrap().aux.insert((TABLE, key(CERT, round)), borsh::to_vec(&row).unwrap());
    assert_eq!(preview(&state, addresses[3], &releases[3]).unwrap(), Status::Expired);
    assert_eq!(preview(&state, addresses[0], &releases[0]).unwrap(), accepted);
    let after = ConsensusTimeMs(clock.0 + crate::palw_fast_final600::EXEC_RELEASE_END_MS + 1);
    assert_eq!(packet_at_parent(&coins, &state, &lease, 103, round, addresses[0], after, "", &cert).unwrap(), accepted);
    state.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, key(CERT, round)));
    assert_eq!(packet_at_parent(&coins, &state, &lease, 103, round, addresses[0], after, "", &cert).unwrap(), Status::Expired);

    // Race: a fourth receipt arrives before the pending three-seat certificate.
    let before = state.clone();
    let k = [SHARE, round.as_byte_slice(), &[3]].concat();
    state.kernel_route.as_mut().unwrap().aux.insert((TABLE, k), record(releases[3].clone()));
    let all: Vec<_> = releases.iter().map(Vec::as_slice).collect();
    let full = wire::reconstruct(&q, freeze.freeze, &all).unwrap();
    assert_eq!(full.seed, recovered.seed);
    assert_ne!(full.release_root, recovered.release_root);
    let extended = wire::certificate_payload(round, close.block, freeze.freeze, full);
    assert_eq!(preview(&state, addresses[0], &cert).unwrap(), Status::Expired);
    let extension =
        |s: &PalwChainStateV2| packet_at_parent(&coins, s, &lease, 103, round, addresses[0], clock, "certificate-4", &extended);
    assert_eq!(extension(&state).unwrap(), Status::Ready);
    assert_eq!(extension(&before).unwrap(), Status::Waiting);
    assert_eq!(preview(&before, addresses[0], &cert).unwrap(), Status::Ready);
    // An old unlabelled outbox may first have observed all four holders,
    // or a different group of three. Never mark either variant accepted.
    let legacy = |s: &PalwChainStateV2, packet: &[u8]| {
        packet_at_parent(&coins, s, &lease, 103, round, addresses[0], clock, "certificate", packet)
    };
    let alternate =
        wire::certificate_payload(round, close.block, freeze.freeze, wire::reconstruct(&q, freeze.freeze, &all[1..]).unwrap());
    assert_eq!(legacy(&before, &extended).unwrap(), Status::Expired);
    assert_eq!(legacy(&before, &alternate).unwrap(), Status::Expired);
    assert_eq!(legacy(&before, &cert).unwrap(), Status::Ready);
    assert_eq!(legacy(&state, &extended).unwrap(), Status::Ready);
    for offset in [8, 72, 136, 264] {
        let mut changed = extended.clone();
        changed[offset] ^= 1;
        assert!(legacy(&before, &changed).is_err());
    }
    for offset in [8, 72, 136, 200, 264] {
        let mut changed = cert.clone();
        changed[offset] ^= 1;
        assert!(preview(&state, addresses[0], &changed).is_err());
    }
    let accepted_four = FastCertificateReceiptV1 { release_root: full.release_root, ..row };
    state.kernel_route.as_mut().unwrap().aux.insert((TABLE, key(CERT, round)), borsh::to_vec(&accepted_four).unwrap());
    assert_eq!(extension(&state).unwrap(), accepted);
    assert_eq!(preview(&state, addresses[0], &cert).unwrap(), Status::Expired);
}
