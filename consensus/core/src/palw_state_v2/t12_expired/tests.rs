use super::*;
use crate::{
    config::params::{OverrideParams, palw_t12_shipped_params},
    palw_state_v2::{
        PalwBlockContextV2, TransitionBuilder, apply_delta_v2,
        fast_cycle::tests::{finish, fixture},
        revert_delta_v2,
    },
    palw_tb1::{
        common_keys::{CHANNEL_DOMAINS, CommonDutyKeyBinding, POSSESSION_DOMAIN},
        common_role::handover::generation::Rules,
    },
};
use libcrux_ml_dsa::ml_dsa_87;
fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn point(n: u64) -> PalwBlockContextV2 {
    PalwBlockContextV2 { block: h(n), daa_score: n, blue_score: 150000, subsidy: 0 }
}
pub(super) fn params() -> Params {
    let mut overlay: OverrideParams = serde_json::from_slice(include_bytes!("../../palw_tb1/common_rebootstrap/g1/rc3.json")).unwrap();
    let mut edge: Rules = serde_json::from_slice(include_bytes!("../../palw_tb1/common_rebootstrap/g1/edge316.json")).unwrap();
    edge.activation_daa = 36205;
    overlay.palw_tb1_generation = Some(edge);
    palw_t12_shipped_params().override_params(overlay).unwrap()
}
fn decode(s: &str) -> Vec<u8> {
    assert!(s.is_ascii() && s.len() % 2 == 0);
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}
pub(super) fn public_rows() -> PalwChainStateV2 {
    let src: serde_json::Value = serde_json::from_slice(include_bytes!("public-36537.json")).unwrap();
    let mut s = PalwChainStateV2::genesis();
    s.last_point = Some(PalwBlockContextV2 {
        block: src["selected"]["block"].as_str().unwrap().parse().unwrap(),
        daa_score: 36537,
        blue_score: 139977,
        subsidy: 0,
    });
    let mut r = crate::palw_kernel_route_v1::PalwKernelRouteStateV1::new(
        crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(h(70), h(71)),
        None,
        Default::default(),
    );
    for (name, k) in src["rowKeys"].as_object().unwrap() {
        if let Some(raw) = src["rows"][name].as_str() {
            r.aux.insert((TABLE, decode(k.as_str().unwrap())), decode(raw));
        }
    }
    s.kernel_route = Some(r);
    s
}

#[test]
fn selected_public_rows_only_at_expiry_on_the_original_profile() {
    let p = params();
    let mut s = public_rows();
    assert_eq!(p.consensus_params_id().to_string(), PRIOR_PARAMS);
    assert_eq!(p.consensus_schedule_id().to_string(), PRIOR_SCHEDULE);
    assert!(selected(&palw_t12_shipped_params(), &s).unwrap().is_none());
    s.last_point.as_mut().unwrap().daa_score = 36535;
    assert!(selected(&p, &s).unwrap().is_none());
    s.last_point.as_mut().unwrap().daa_score = 36536;
    let incident = selected(&p, &s).unwrap().unwrap();
    assert_eq!(incident.id().to_string(), INCIDENT);
    assert_eq!(incident.original_owners().map(|x| x.bond.0.index), [7, 0, 5, 6]);
    assert_eq!(incident.old_keys.len(), 20);
    assert!(inspect(&s, h(19)).unwrap().is_none());
}

#[test]
fn a_changed_row_or_unavailable_history_is_not_a_recovery_permit() {
    let p = params();
    let s = public_rows();
    let incident = selected(&p, &s).unwrap().unwrap();
    let mut other = s.clone();
    other.last_point = None;
    assert!(selected(&p, &other).is_err());
    for k in s.kernel_route.as_ref().unwrap().aux.keys() {
        let mut b = s.clone();
        b.kernel_route.as_mut().unwrap().aux.remove(k);
        assert!(!matches!(selected(&p, &b), Ok(Some(_))));
    }
    let old = s.tb1_common_role_assignment(common_round_ref(incident.initial.assignment(), RecoveryPurpose::Role)).unwrap().unwrap();
    let mut b = s.clone();
    b.kernel_route.as_mut().unwrap().aux.insert(
        (TABLE, common_keys_row(old.freeze, 0)),
        borsh::to_vec(&s.tb1_common_duty_keys(old.freeze, 2).unwrap().unwrap()).unwrap(),
    );
    let e = selected(&p, &b).err().unwrap();
    assert!(e.to_string().contains("invalid TB1 duty key index"));
    // A well-indexed later registration also excludes this incident, but
    // it is not a corrupt table row.
    let mut late = s.tb1_common_duty_keys(old.freeze, 2).unwrap().unwrap();
    late.seat = 0;
    late.operator = old.seats[0].operator;
    late.bond = old.seats[0].bond;
    b.kernel_route.as_mut().unwrap().aux.insert((TABLE, common_keys_row(old.freeze, 0)), borsh::to_vec(&late).unwrap());
    assert!(selected(&p, &b).unwrap().is_none());
    for (k, v) in [
        (incident.consumption_key(), vec![9; 64]),
        (handover::CURRENT.to_vec(), vec![1; 64]),
        ([authorization::SUCCESSOR.as_slice(), incident.authority.as_byte_slice()].concat(), vec![3; 192]),
        ([authorization::AUTHORITY.as_slice(), old.freeze.as_byte_slice()].concat(), vec![5; 64]),
    ] {
        let mut b = s.clone();
        b.kernel_route.as_mut().unwrap().aux.insert((TABLE, k), v);
        assert!(selected(&p, &b).unwrap().is_none());
    }
}
#[test]
fn one_contract_and_no_old_right_revival_across_undo_redo() {
    let p = params();
    let src = public_rows();
    let incident = selected(&p, &src).unwrap().unwrap();
    let (policy, parent, _, extras) = fixture();
    let mut b = TransitionBuilder::new(&parent, &policy, false, false, false, false, &extras);
    let at = point(40001);
    let refs = [h(200), h(202), h(203), h(204), h(205)];
    assert!(proposal::record(&mut b, &incident, [h(200); 5], at.block).is_err());
    proposal::record(&mut b, &incident, refs, at.block).unwrap();
    assert!(proposal::record(&mut b, &incident, [h(201), h(202), h(203), h(204), h(205)], at.block).is_err());
    let (after, delta) = finish(b, at, 11);
    let redone = apply_delta_v2(&parent, &delta, &policy).unwrap();
    assert_eq!(after.state_root(), redone.state_root());
    assert!(redone.kernel_route.as_ref().unwrap().aux.contains_key(&(TABLE, incident.consumption_key())));
    let reverted = revert_delta_v2(&redone, &delta, &policy).unwrap();
    assert_eq!(parent.state_root(), reverted.state_root());
    assert!(!reverted.kernel_route.as_ref().unwrap().aux.contains_key(&(TABLE, incident.consumption_key())));
}

#[test]
fn draft_is_fresh_bounded_pinned_and_cannot_spend_the_partial_fixture() {
    let p = params();
    let s = public_rows();
    let incident = selected(&p, &s).unwrap().unwrap();
    let build = |a| Draft::derive(&incident, h(99), a, a, 150000, proposal::anchor(), [h(1), h(2), h(3), h(4)]);
    assert!(build(36851).is_err());
    assert!(build(u64::MAX).is_err());
    let draft = build(40000).unwrap();
    crate::palw_tb1::common_rebootstrap::review_edge_calendar(&draft.terms, &p, 150000).unwrap();
    assert!(draft.check(&incident, h(99), &point(39999)).is_err());
    assert!(draft.check(&incident, h(98), &point(40000)).is_err());
    let id = draft.check(&incident, h(99), &point(40000)).unwrap();
    assert_ne!(id, incident.initial.assignment());
    assert!(draft.check(&incident, h(99), &point(40015)).is_ok());
    assert!(draft.check(&incident, h(99), &point(40016)).is_err());
    // Re-sealing a different PANEL schedule or successor policy must
    // never turn those into the signed EDGE-316 policy.
    for lane in [1, 2] {
        let mut shifted = draft.clone();
        if lane == 1 {
            shifted.terms.plan.rounds[lane].release_from_daa += 1;
        } else {
            shifted.terms.plan.rounds[lane].freeze_policy = h(734);
        }
        shifted.terms.terms.next_schedule = crate::palw_tb1::common_rebootstrap::CommonRecovery::schedule(&shifted.terms.plan);
        assert!(shifted.check(&incident, h(99), &point(40000)).is_err());
    }
    let mut wrong = draft.clone();
    wrong.terms.seats.swap(0, 1);
    assert!(wrong.check(&incident, h(99), &point(40000)).is_err());
    assert!(proposal::review_inner(&p, &s, &point(40000), &Default::default(), h(99), &draft, [&[]; 4], None, |_| None).is_err());
    let mut bad = draft.clone();
    bad.terms.stable_anchor = h(502);
    assert!(bad.check(&incident, h(99), &point(40000)).is_err());
    let mut ready = s.clone();
    ready.last_point.as_mut().unwrap().daa_score = 40000;
    assert!(proposal::review_inner(&p, &ready, &point(40000), &Default::default(), h(99), &draft, [&[]; 4], None, |_| None).is_err());
    assert_eq!(selected(&p, &s).unwrap().unwrap().id(), incident.id());
}

pub(super) fn signed_test_material(incident: &Incident) -> (Draft, [Vec<u8>; 4], Vec<Vec<u8>>) {
    let keys: Vec<_> = (1u8..=20).map(|n| ml_dsa_87::generate_key_pair([n; 32])).collect();
    let owners: [&[u8]; 4] = std::array::from_fn(|i| keys[i].verification_key.as_slice());
    let pk = |i: usize| -> [u8; 2592] { keys[i].verification_key.as_slice().try_into().unwrap() };
    let mut rows: [CommonDutyKeyBinding; 4] = std::array::from_fn(|i| {
        let seat = incident.original_owners()[i];
        CommonDutyKeyBinding {
            network: incident.network,
            assignment: Hash64::default(),
            seat: i as u8,
            bond: seat.bond,
            operator: seat.operator,
            signing_key: pk(4 + i),
            channels: std::array::from_fn(|j| channel_commitment(&pk(8 + i * 3 + j))),
        }
    });
    let draft = Draft::derive(
        incident,
        EnrollmentFence::rule_id(),
        40000,
        40000,
        150000,
        proposal::anchor(),
        rows.each_ref().map(|r| r.successor_key_commitment()),
    )
    .unwrap();
    let id = draft.id().unwrap();
    let mut proofs = Vec::new();
    for (i, row) in rows.iter_mut().enumerate() {
        row.assignment = id;
        let body = borsh::to_vec(row).unwrap();
        let sign = |n: usize, d: &[u8]| ml_dsa_87::sign(&keys[n].signing_key, &body, d, [0; 32]).unwrap().as_slice().to_vec();
        let mut bytes = body.clone();
        bytes.extend(sign(4 + i, POSSESSION_DOMAIN));
        bytes.extend(sign(i, proposal::OWNER));
        for (j, d) in CHANNEL_DOMAINS.iter().enumerate() {
            bytes.extend(pk(8 + i * 3 + j));
            bytes.extend(sign(8 + i * 3 + j, d));
        }
        proofs.push(bytes);
    }
    (draft, owners.map(|key| key.to_vec()), proofs)
}

#[test]
fn every_new_owner_worker_and_channel_is_mandatory_for_this_draft() {
    let p = params();
    let s = public_rows();
    let incident = selected(&p, &s).unwrap().unwrap();
    let (draft, test_owners, mut proofs) = signed_test_material(&incident);
    let id = draft.id().unwrap();
    let owners = test_owners.each_ref().map(Vec::as_slice);
    let verify = |proofs: &[Vec<u8>], contract| {
        proposal::verify_keys(&incident, &draft, contract, owners, std::array::from_fn(|i| proofs[i].as_slice()))
    };
    let canonical = verify(&proofs, id).unwrap();
    let mut parts = Parts::new(&incident, &draft, id, owners).unwrap();
    assert!(parts.insert(4, &proofs[0]).is_err());
    assert!(parts.insert(1, &proofs[1][..33955]).is_err());
    for i in [3, 0, 1] {
        assert_eq!(proofs[i].len(), 33956);
        assert!(parts.insert(i, &proofs[i]).unwrap());
        assert!(!parts.insert(i, &proofs[i]).unwrap());
        assert!(parts.insert(i, &proofs[2]).is_err());
    }
    assert_eq!(parts.received(), [true, true, false, true]);
    assert!(parts.reference().is_err());
    let mut bad = proofs[2].clone();
    *bad.last_mut().unwrap() ^= 1;
    assert!(parts.insert(2, &bad).is_err());
    assert!(parts.insert(2, &proofs[2]).unwrap());
    assert_eq!(parts.reference().unwrap(), canonical);
    let mut restored = Parts::new(&incident, &draft, id, owners).unwrap();
    for (i, packet) in parts.packets().unwrap().into_iter().enumerate() {
        restored.insert(i, packet).unwrap();
    }
    assert_eq!(restored.reference().unwrap(), canonical);
    transport_checks(&p, &mut restored, canonical);
    enrollment::exercise(&p, &incident, &draft, owners, &restored);
    let mut other = draft.clone();
    other.rules = h(100);
    let mut next = Parts::new(&incident, &other, other.id().unwrap(), owners).unwrap();
    assert!(next.insert(0, &proofs[0]).is_err());
    assert!(verify(&proofs, h(1)).is_err());
    proofs.swap(1, 3);
    assert!(verify(&proofs, id).is_err());
    proofs.swap(1, 3);
    for offset in [3045, 3045 + 4627, proofs[0].len() - 1] {
        proofs[0][offset] ^= 1;
        assert!(verify(&proofs, id).is_err());
        proofs[0][offset] ^= 1;
    }
    proofs[3].clear();
    assert!(verify(&proofs, id).is_err());
}

#[test]
fn new_duty_never_borrows_an_existing_hold_and_reverts_all_four_lots() {
    use crate::palw_state_v2::bmr1::common_tb1;
    let (p, parent, _, extras) = fixture();
    let prior = parent.tb1_common_service_duty(h(50)).unwrap().unwrap();
    let at = point(121);
    let prep = || TransitionBuilder::new(&parent, &p, false, false, false, false, &extras);
    let mut insufficient = prep();
    // Each source holds 1,000,000 sompi including the existing 100 sompi duty.
    assert!(common_tb1::bind(&mut insufficient, &at, h(77), &prior.seats, 250, 350, 1_000_000).is_err());
    drop(insufficient);
    assert!(parent.tb1_common_service_duty(h(77)).unwrap().is_none());
    let mut b = prep();
    common_tb1::bind(&mut b, &at, h(77), &prior.seats, 250, 350, 200).unwrap();
    for i in 0..4 {
        for assignment in [h(50), h(77)] {
            assert!(b.state.tb1_mining_duty_backed(assignment, i, 121, |_| Some(1_000_000)).unwrap());
            assert!(!b.state.tb1_mining_duty_backed(assignment, i, 121, |_| None).unwrap());
        }
    }
    let (after, delta) = finish(b, at, 10);
    assert_eq!(after.tb1_common_service_duty(h(50)).unwrap().unwrap(), prior);
    let again = apply_delta_v2(&parent, &delta, &p).unwrap();
    assert_eq!(again.state_root(), after.state_root());
    let back = revert_delta_v2(&again, &delta, &p).unwrap();
    assert_eq!(back.state_root(), parent.state_root());
    assert_eq!(back.tb1_common_service_duty(h(50)).unwrap().unwrap(), prior);
    assert!(back.tb1_common_service_duty(h(77)).unwrap().is_none());
}

fn transport_checks(params: &Params, parts: &mut Parts<'_>, reference: [Hash64; 5]) {
    use crate::{
        mldsa87_primitives::p2pkh_mldsa87_spk,
        tx::{TransactionOutpoint, UtxoEntry},
    };
    let funding: [FeeInput; 5] = std::array::from_fn(|i| FeeInput {
        point: TransactionOutpoint::new(h(500 + i as u64), 0),
        payer: h(100 + i as u64),
        cap: 652062,
    });
    let lookup = |point: &TransactionOutpoint| {
        let payer = funding.iter().find(|f| f.point == *point)?.payer;
        Some(UtxoEntry::new(6_081_608_351, p2pkh_mldsa87_spk(payer.as_byte_slice()), 36500, false))
    };
    // Existing holder relay quote. Compare against the accepted KEY02
    // payment on T12, not a new fee schedule.
    let quote = |compute: u64| Some((10 * compute + 10 * compute / 4).max(250000));
    let parent = point(40000);
    let pin = || Some(parent);
    assert!(parts.preview_transport(params, pin, funding, u64::MAX, lookup, quote).is_err());
    parts.parent = Some(parent);
    let preview = |inputs, cap| parts.preview_transport(params, pin, inputs, cap, lookup, quote);
    let receipt = preview(funding, u64::MAX).unwrap();
    assert_eq!(receipt.reference, reference);
    for c in receipt.costs[..4].iter() {
        assert_eq!((c.payload, c.compute, c.transient, c.fee), (33964, 52165, 165820, 652062));
    }
    let close = receipt.costs[4];
    assert_eq!((close.payload, close.compute, close.fee), (2180, 20381, 254762));
    assert_eq!(receipt.total_fee, 2863010);
    assert_eq!(preview(funding, receipt.total_fee).unwrap(), receipt);
    assert!(preview(funding, receipt.total_fee - 1).is_err());
    for i in 0..5 {
        let mut bad = funding;
        bad[i].cap = receipt.costs[i].fee - 1;
        assert!(preview(bad, u64::MAX).is_err());
        bad = funding;
        bad[i].payer = h(91);
        assert!(preview(bad, u64::MAX).is_err());
        bad = funding;
        bad[i] = bad[(i + 1) % 5];
        assert!(preview(bad, u64::MAX).is_err());
        assert!(
            parts.preview_transport(params, pin, funding, u64::MAX, |p| lookup(p).filter(|_| *p != funding[i].point), quote).is_err()
        );
    }
    assert!(
        parts
            .preview_transport(
                params,
                pin,
                funding,
                u64::MAX,
                |p| {
                    let mut e = lookup(p)?;
                    e.amount = 652063;
                    Some(e)
                },
                quote
            )
            .is_err()
    );
    assert!(parts.preview_transport(params, pin, funding, u64::MAX, lookup, |_| Some(0)).is_err());

    let minted = |daa| {
        parts.preview_transport(
            params,
            pin,
            funding,
            u64::MAX,
            |pt| {
                let mut e = lookup(pt)?;
                e.is_coinbase = true;
                e.block_daa_score = daa;
                Some(e)
            },
            quote,
        )
    };
    let cut = parent.daa_score - params.coinbase_spend_maturity();
    assert_eq!(minted(cut).unwrap(), receipt);
    assert!(minted(cut + 1).is_err());
    assert!(minted(parent.daa_score + 1).is_err());
    for daa in [21213, 21238, 21220, 21185, 21192] {
        assert_eq!(minted(daa).unwrap(), receipt);
    }
    let mut stale = [parent, PalwBlockContextV2 { block: h(47), ..parent }].into_iter();
    assert_eq!(
        parts.preview_transport(params, || stale.next(), funding, u64::MAX, lookup, quote).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}
