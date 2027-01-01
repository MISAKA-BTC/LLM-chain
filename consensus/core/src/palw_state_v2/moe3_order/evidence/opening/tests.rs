use super::super::tests::{h, terms};
use super::*;
use crate::{
    palw_qf1::{ROLES, ReadoutMetadata},
    palw_state_v2::{
        PalwDeltaEntryV2,
        common_admission::{CONFLICT, REGISTERED_HEX64_OPENING},
        fast_cycle::tests::lease_fixture,
    },
    palw_tb1::mad2_admission::AdmissionDecision,
};
use libcrux_ml_dsa::ml_dsa_87;

fn put(s: &mut PalwChainStateV2, prefix: &[u8], id: Hash64, row: &impl BorshSerialize) {
    let k = [prefix, id.as_byte_slice()].concat();
    s.kernel_route.as_mut().unwrap().aux.insert((TABLE, k), borsh::to_vec(row).unwrap());
}

fn fixture(same_edge: bool) -> (PalwChainStateV2, Bound) {
    let actors: [_; 4] = std::array::from_fn(|i| ml_dsa_87::generate_key_pair([i as u8 + 144; 32]));
    let keys: Keys = std::array::from_fn(|i| actors[i].verification_key.as_slice().try_into().unwrap());
    let (_, mut state, lease, _) = lease_fixture(keys, CycleLeaseV1::RESIDENT);
    let duty = state.fast_cycle_lease(lease).unwrap().unwrap();
    let m = terms().model;
    let anchor = h(42);
    let decision = h(43);
    let opening = if same_edge { decision } else { h(44) };
    let proposal = AdmissionProposal {
        proposal_id: h(40),
        model: m,
        artifact_root: h(41),
        registration_ref: h(45),
        readout: ReadoutMetadata { manifest: h(46), final_norm: if same_edge { u16::MAX } else { 1 }, scales: [h(47); ROLES] },
        descriptor: h(48),
        kernel_contract: h(49),
        measurement_ref: None,
        policy: h(50),
        policy_version: 1,
        generation: 1,
        deadline_exclusive: 210,
    };
    let vote = AdmissionDecision { anchor, proposal, yes: true, marker: [55; 64] };
    put(&mut state, b"m", m, &(anchor, proposal.generation));
    put(&mut state, b"l", proposal.proposal_id, &anchor);
    if same_edge {
        put(&mut state, b"j", anchor, &proposal);
        put(&mut state, REGISTERED_HEX64_OPENING, m, &anchor);
    } else {
        put(&mut state, FIRST_DECISION, anchor, &decision);
        put(&mut state, b"k", decision, &vote);
        put(&mut state, b"o", m, &decision);
    }
    let c = Capacity {
        parent: state.last_point().unwrap().block,
        root: state.state_root(),
        network: duty.lease.network,
        assignment: duty.lease.role_assignment,
        owners: duty.seats.map(|(owner, _)| owner),
        opening: Hash64::default(),
        lease: None,
        until_ms: duty.lease.coverage_until_ms,
        ..terms()
    };
    let intent = Intent::prepare(&state, c).unwrap();
    for bad in [
        Capacity { opening, ..c },
        Capacity { parent: h(51), ..c },
        Capacity { root: h(52), ..c },
        Capacity { until_daa: state.last_point().unwrap().daa_score, ..c },
    ] {
        assert!(Intent::prepare(&state, bad).is_err());
    }
    assert!(Intent::prepare(&state, Capacity { lease: Some(lease), ..c }).is_ok());
    let signatures: Signatures = std::array::from_fn(|i| {
        ml_dsa_87::sign(&actors[i].signing_key, intent.id().as_byte_slice(), CONTEXT, [0; 32]).unwrap().as_slice().try_into().unwrap()
    });
    assert!(verify(&keys, &signatures, intent.id(), CAPACITY_CONTEXT).is_err());
    let signed = Signed { intent, signatures };
    let mut conflicted = state.clone();
    put(&mut conflicted, CONFLICT, anchor, &(decision, h(54)));
    assert!(Intent::prepare(&conflicted, Capacity { root: conflicted.state_root(), ..c }).is_err());
    assert!(selected_capacity(&state, c.rules, m, opening, c.lane, None, 1).is_err());
    if same_edge {
        state.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, [b"j".as_slice(), anchor.as_byte_slice()].concat()));
        put(&mut state, FIRST_DECISION, anchor, &decision);
        put(&mut state, b"k", decision, &vote);
    }
    put(&mut state, ACTIVE, m, &opening);
    state.last_point = Some(PalwBlockContextV2 { block: opening, blue_score: 122, daa_score: 122, subsidy: 0 });
    (state, Bound { signed, opening, decision })
}

#[test]
fn w12_preconsent_reopens_against_the_original_yes_and_rejects_aliases() {
    for same_edge in [false, true] {
        let (mut state, row) = fixture(same_edge);
        let c = row.resolve(&state, true).unwrap();
        let k = opening_key(c);
        let raw = borsh::to_vec(&row).unwrap();
        let mut reader = NativeWireReaderV1::new(&raw[..], raw.len() as u64);
        scan(&k, &mut reader).unwrap().unwrap();
        assert_eq!(reader.remaining(), 0);
        let mut short = NativeWireReaderV1::new(&raw[..raw.len() - 1], raw.len() as u64 - 1);
        assert!(scan(&k, &mut short).unwrap().is_err());
        state.kernel_route.as_mut().unwrap().aux.insert((TABLE, k.clone()), raw.clone());
        let changes = [
            PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old: None, new: Some(raw) },
            PalwDeltaEntryV2::KernelRouteRow {
                table: TABLE,
                key: [ACTIVE, c.model.as_byte_slice()].concat(),
                old: None,
                new: Some(borsh::to_vec(&c.opening).unwrap()),
            },
            PalwDeltaEntryV2::LastPoint {
                old: Some(PalwBlockContextV2 { block: c.parent, blue_score: 121, daa_score: 121, subsidy: 0 }),
                new: state.last_point,
            },
        ];
        check_replay(&state, &changes).unwrap();
        assert!(check_replay(&state, &changes[..2]).is_err());
        assert!(check_replay(&state, &[changes[0].clone(), changes[2].clone()]).is_err());
        assert_eq!(capacity(&state, None, c.model, row.opening, c.lane).unwrap(), c);
        assert!(capacity(&state, None, c.model, row.opening, c.lane + 1).is_err());
        let expected = Some((c.network, c.genesis, c.book));
        check_snapshot(&state, expected).unwrap();
        assert!(check_room(&state, Capacity { lease: Some(h(77)), ..c }).is_err());
        put(&mut state, b"v", c.model, &h(78));
        check_snapshot(&state, expected).unwrap();
        state.kernel_route.as_mut().unwrap().aux.insert((TABLE, c.key()), vec![0]);
        assert!(capacity(&state, None, c.model, row.opening, c.lane).is_err());
        assert!(check_snapshot(&state, expected).is_err());
        state.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, c.key()));
        put(&mut state, ACTIVE, c.model, &h(79));
        assert!(check_replay(&state, &changes).is_err());
        assert!(check_snapshot(&state, expected).is_err());
    }
}

#[test]
fn w12_preconsent_binds_all_four_signers_proposal_funding_and_selected_parent() {
    let (mut state, mut row) = fixture(false);
    let original = row.signed.intent.terms;
    for bad in [
        Capacity { root: h(55), ..original },
        Capacity { funding: h(56), ..original },
        Capacity { until_ms: original.until_ms + 1, ..original },
        Capacity { lane: 1, ..original },
        Capacity { opening: row.opening, ..original },
    ] {
        row.signed.intent.terms = bad;
        assert!(row.resolve(&state, true).is_err());
    }
    row.signed.intent.terms = original;
    row.signed.signatures[3][0] ^= 1;
    assert!(row.resolve(&state, true).is_err());
    row.signed.signatures[3][0] ^= 1;
    let mut vote = state.common_admission_decision(row.decision).unwrap();
    vote.proposal.generation += 1;
    put(&mut state, b"k", row.decision, &vote);
    assert!(row.resolve(&state, true).is_err());
    vote.proposal.generation -= 1;
    vote.yes = false;
    put(&mut state, b"k", row.decision, &vote);
    assert!(row.resolve(&state, true).is_err());
}
