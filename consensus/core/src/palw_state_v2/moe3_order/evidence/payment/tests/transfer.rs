//! Selected-payment boundary fixture. There is no custody transaction tag.
//! Seed the market, selected grant/payment and live packets. From the
//! signed batch onward use the native spend, custody writer and PALW journal.
use super::*;
use crate::{
    config::params::DEVNET_PARAMS,
    palw_fast_final600::cycle::CyclePlanV1,
    palw_model_market_v1::moe3::auction::listing::Clock as Listing,
    palw_state_v2::{
        apply_delta_v2,
        fast_cycle::{self, tests::finish},
        moe3_order::fixture_market_stage,
        revert_delta_v2,
    },
    palw_tb1::{carriage::Rules, vss_public::VssBroadcast},
    utxo::utxo_collection::UtxoCollection,
};

fn point(n: u8) -> PalwBlockContextV2 {
    PalwBlockContextV2 { block: h(n), daa_score: n.into(), blue_score: n.into(), subsidy: 0 }
}

fn cut(n: u8, clock_ms: u64) -> fast_vss::PhaseCutV1 {
    fast_vss::PhaseCutV1 { block: h(n), daa_score: n.into(), blue_score: n.into(), clock_ms }
}

fn put(s: &mut PalwChainStateV2, key: Vec<u8>, value: impl BorshSerialize) {
    assert!(s.kernel_route.as_mut().unwrap().aux.insert((TABLE, key), borsh::to_vec(&value).unwrap()).is_none());
}

fn row(prefix: &[u8], id: Hash64) -> Vec<u8> {
    [prefix, id.as_byte_slice()].concat()
}

#[test]
fn w12_selected_payment_batch_transfers_payload_once_and_replays_both_directions() {
    std::thread::Builder::new().stack_size(16 * 1024 * 1024).spawn(transfer).unwrap().join().unwrap();
}

fn transfer() {
    let actors: [_; 4] = std::array::from_fn(|i| mldsa::generate_key_pair([i as u8 + 161; 32]));
    let keys: Keys = std::array::from_fn(|i| actors[i].verification_key.as_slice().try_into().unwrap());
    let sign = |id: Hash64, domain: &[u8]| -> Signatures {
        std::array::from_fn(|i| {
            mldsa::sign(&actors[i].signing_key, id.as_byte_slice(), domain, [0; 32]).unwrap().as_slice().try_into().unwrap()
        })
    };
    let (p, mut s, lease, mut extras) = lease_fixture(keys, CycleLeaseV1::RESIDENT);
    let duty = s.fast_cycle_lease(lease).unwrap().unwrap();
    let origin = duty.profile.origin_ms;
    let rules = Rules {
        version: crate::palw_tb1::carriage::EDGE_MARKET_VERSION,
        origin_ms: origin,
        interval_ms: 1_000,
        slot_limit: 100_000,
        order: [0, 1, 2, 3],
        max_faults: 1,
        quorum: 3,
        max_skew_ms: 10,
        signature_ms: 10,
        propagation_ms: 20,
        verification_ms: 15,
    };
    let mut params = DEVNET_PARAMS;
    params.palw_tb1_carriage = Some(rules);
    let f = Funding { recipients: duty.seats.map(|(owner, _)| owner), ..contract() };
    let mut c = Capacity {
        parent: s.last_point().unwrap().block,
        root: s.state_root(),
        assignment: duty.lease.role_assignment,
        network: duty.lease.network,
        owners: f.recipients,
        lease: Some(lease),
        funding: f.id(),
        fee_sompi: 200,
        until_ms: duty.lease.coverage_until_ms,
        rules: rules.id(),
        ..terms()
    };
    c.routes = f.routes(&s, &c).unwrap();
    let contract = (c.network, c.genesis, c.book);
    extras.tb1_edge_rules = Some(rules);
    extras.t13_market_1 = Some(contract);
    put(&mut s, c.key(), SignedCapacity { terms: c, signatures: sign(c.id(), CAPACITY_CONTEXT) });
    let paid = Receipt {
        funding: f,
        grant: c.id(),
        transaction: f.transaction_id(&s, &c).unwrap(),
        model: c.model,
        opening: c.opening,
        lane: c.lane,
        lease: c.lease,
        accepted: cut(122, origin + 1_000),
    };
    put(&mut s, key(&c), paid);
    let book = fixture_market_stage().market.unwrap().book;
    let start = duty.profile.cycle_start(102).unwrap();
    let bounds = duty.lease.phases.absolute(start).unwrap();
    put(&mut s, b"MOE3/batch/v1/clock".to_vec(), (start - origin, start - origin, book));
    put(&mut s, [b"MOE3/listing/v7/TB1-held/".as_slice(), &c.lane.to_be_bytes()].concat(), c.model);
    put(&mut s, row(b"MOE3/listing/v7/TB1-lane/", c.model), (c.opening, c.lane, None::<Hash64>));
    put(&mut s, row(b"MOE3/listing/v1/active/", c.model), (Listing::new(c.model, c.opening, 0).unwrap(), 0u64));
    let first = cut(123, bounds[0] + 1_000);
    let cycle = fast_vss::CycleVssStateV1 {
        plan: CyclePlanV1::listing(&duty.lease, 102, 0).unwrap(),
        profile: duty.profile,
        initialized: first,
        cuts: [Some(first), Some(first), Some(first), None, None],
        outcome: None,
        reclaimed_at: None,
    };
    let rounds = cycle.round_refs(&s).unwrap();
    let round = rounds[0].id();
    put(&mut s, row(b"FastVss/v1/cycle/", cycle.id()), &cycle);
    put(&mut s, row(b"FastVss/v1/market-active/", cycle.id()), lease);
    for (purpose, r) in rounds.iter().enumerate() {
        put(&mut s, row(b"FastVss/v1/round/", r.id()), (cycle.id(), purpose as u8));
    }
    let accepted = cut(124, bounds[3] + 1_000);
    let mut payload_bytes = 0;
    for seat in [1u8, 2] {
        let mut payload = crypto::broadcast_message(round, 0, seat.into(), first.block, VssBroadcast::Consistent);
        let signature = mldsa::sign(&actors[seat as usize].signing_key, &payload, crypto::PUBLIC_CONTEXT, [0; 32]).unwrap();
        payload.extend_from_slice(signature.as_slice());
        payload_bytes += payload.len() as u64;
        let source = [PUBLIC, round.as_byte_slice(), &[2, 0, seat, 4]].concat();
        put(&mut s, source, fast_vss::AcceptedCyclePacketV1 { cycle: cycle.id(), purpose: 0, accepted, payload });
    }
    let charged = fast_vss::retained_bytes(&s, lease).unwrap();
    let mut b = TransitionBuilder::new(&s, &p, false, false, false, false, &extras);
    fast_cycle::charge_retained_stock(&mut b, lease, charged.try_into().unwrap()).unwrap();
    let parent = finish(b, point(124), accepted.clock_ms - origin).0;
    fast_vss::validate_restored_state(&parent).unwrap();
    check_snapshot(&parent, Some(contract)).unwrap();
    let before = fast_cycle::retained_stock(&parent, lease).unwrap();
    let terms = batch::next_batch(&parent, &c, round).unwrap().unwrap();
    assert_eq!(terms.count(), 2);
    let signed = batch::SignedBatch { terms, signatures: sign(terms.id(), batch::CONTEXT) };
    let request = || Request::Transfer(signed.clone());
    let child = point(125);
    let clock = ConsensusTimeMs(accepted.clock_ms + 1_000);
    let mut wrong = parent.clone();
    wrong.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, key(&c)));
    assert!(request().target(&wrong, &child, clock).is_err());
    for stamp in [cut(125, accepted.clock_ms), cut(124, accepted.clock_ms + 1), cut(123, clock.0)] {
        wrong
            .kernel_route
            .as_mut()
            .unwrap()
            .aux
            .insert((TABLE, key(&c)), borsh::to_vec(&Receipt { accepted: stamp, ..paid }).unwrap());
        assert!(request().target(&wrong, &child, clock).is_err());
    }
    assert!(request().target(&parent, &child, ConsensusTimeMs(accepted.clock_ms - 1)).is_err());

    let sponsor = mldsa::generate_key_pair([160; 32]);
    let payer = kaspa_hashes::blake2b_512_address_payload(sponsor.verification_key.as_slice());
    let fee_input = TransactionOutpoint::new(h(45), 0);
    let coin = UtxoEntry::new(1000, p2pkh_mldsa87_spk(payer.as_byte_slice()), 100, false);
    let view = UtxoCollection::from([(fee_input, coin.clone())]);
    let fee = plan::Sponsor { input: fee_input, payer, amount: 1000, native_fee: 10 };
    assert!(plan::Plan::transfer(&params, &parent, &view, c.model, c.opening, round, fee).is_err());
    let prepare = |fee| plan::Plan::fixture(&parent, &view, ConsensusTimeMs(accepted.clock_ms), c, f, Some((round, fee)));
    for wrong in [
        plan::Sponsor { payer: h(90), ..fee },
        plan::Sponsor { amount: 999, ..fee },
        plan::Sponsor { native_fee: 0, ..fee },
        plan::Sponsor { native_fee: 1000, ..fee },
    ] {
        assert!(prepare(wrong).is_err());
    }
    let plan = prepare(fee).unwrap();
    assert_eq!(plan.batch(), Some(&terms));
    assert_eq!(plan.holder_message(3, c.owners[3], f.endpoints[3]).unwrap(), (batch::CONTEXT, terms.id()));
    let (assembled, mut tx) = plan.unsigned(signed.signatures).unwrap();
    assert!(matches!(assembled, Request::Transfer(_)));
    assert_eq!(tx.payload, request().payload(accepted.block, parent.state_root()).unwrap());
    assert_eq!(tx.outputs, [TransactionOutput::new(990, coin.script_public_key.clone())]);
    assert_eq!(tx.inputs[0].previous_outpoint, fee_input);
    sign_sponsor(&mut tx, &coin);
    let tx = ValidatedTransaction::new(PopulatedTransaction::new(&tx, vec![coin]), 10);
    let holds = direct::funding::Holds::default();
    let mut b = TransitionBuilder::new(&parent, &p, false, false, false, false, &extras);
    // Local fixtures cannot activate the unconfigured network.
    assert!(apply(&mut b, &parent, &params, &child, clock, &view, &tx, request()).is_err());
    assert!(
        apply_selected(&mut b, &parent, &params, &child, clock, &UtxoCollection::new(), &tx, request(), contract, &holds).is_err()
    );
    assert!(b.entries.is_empty());
    let fold =
        |b: &mut TransitionBuilder<'_>| apply_selected(b, &parent, &params, &child, clock, &view, &tx, request(), contract, &holds);
    // A replacement with the same payment amounts and txid is still
    // not the receipt selected by the sponsor's parent.
    let mut replaced = TransitionBuilder::new(&parent, &p, false, false, false, false, &extras);
    let changed_cut = Receipt { accepted: cut(123, first.clock_ms), ..paid };
    replaced.state.kernel_route.as_mut().unwrap().aux.insert((TABLE, key(&c)), borsh::to_vec(&changed_cut).unwrap());
    assert_eq!(selected(&replaced.state, &c).unwrap(), f);
    assert!(fold(&mut replaced).is_err());
    assert!(replaced.entries.is_empty());
    let mut bad = signed.clone();
    bad.signatures[3][0] ^= 1;
    assert!(batch::install_batch(&mut b, &child, clock, &bad).is_err());
    assert!(b.entries.is_empty());
    fold(&mut b).unwrap();
    let count = b.entries.len();
    fold(&mut b).unwrap();
    assert_eq!(b.entries.len(), count);
    let (after, delta) = finish(b, child, clock.0 - origin);
    let verify = |s: &PalwChainStateV2, moved: bool| {
        check_snapshot(s, Some(contract)).unwrap();
        assert_eq!(selected(s, &c).unwrap(), f);
        assert_eq!(signed.verify_selected(s, &c).unwrap(), moved);
        assert_eq!(batch::next_batch(s, &c, round).unwrap(), (!moved).then_some(terms));
        let released = if moved { payload_bytes } else { 0 };
        assert_eq!(fast_cycle::retained_stock(s, lease).unwrap(), before - released);
        assert_eq!(fast_vss::retained_bytes(s, lease).unwrap(), charged - released);
    };
    verify(&after, true);
    let replay = apply_delta_v2(&parent, &delta, &p).unwrap();
    assert_eq!(replay.state_root(), after.state_root());
    let undo = revert_delta_v2(&replay, &delta, &p).unwrap();
    assert_eq!(undo.state_root(), parent.state_root());
    verify(&undo, false);
    let redo = apply_delta_v2(&undo, &delta, &p).unwrap();
    assert_eq!(redo.state_root(), after.state_root());
    verify(&redo, true);
    let mut broken = delta.clone();
    let index = broken
        .entries
        .iter()
        .position(|entry| {
            let PalwDeltaEntryV2::KernelRouteRow { key, .. } = entry else { return false };
            key.strip_prefix(PREFIX).is_some_and(|s| s.first() == Some(&b'T'))
        })
        .unwrap();
    broken.entries.remove(index);
    assert!(apply_delta_v2(&parent, &broken, &p).is_err());
}
