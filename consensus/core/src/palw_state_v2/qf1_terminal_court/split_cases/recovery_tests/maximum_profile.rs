//! One fixed review profile. Only the public class and unsigned geometry are
//! reused. No live network approval, signed EXEC, key or balance is imported.
use super::*;
mod recovery;
use crate::{
    palw_artifact::{
        PalwArtifactMultiproofV1, PalwArtifactOperandV1, palw_artifact_opening_path_len_v1, reconstruct_artifact_multiproof_root_v1,
    },
    palw_qf1::{TreeKind, decoder_spec::DecoderSpec, hex64_history as history, hex64_terminal as terminal, hex64_tiles as tiles},
    palw_tb1::{
        exec_registration::PostFinalTerms,
        material_supplier::AttributionPolicy,
        panel_material::{PublicOpening, encode_material_reply},
        winner_capacity::{LocalEvidencePolicy, PeriodicCourtStages, ServiceVector, check_registered_winner, winner_service_rate},
        winner_clock::Policy,
    },
    palw_tir_court_v1::PalwTirInventoryIndexV1,
};

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Profile {
    job_tokens: u32,
    clock: Policy,
    local: LocalEvidencePolicy,
    split: SplitFilingPolicy,
    supplier: AttributionPolicy,
    service_capacity: ServiceVector,
}

// Commit a chosen observation at the exact index used by the native judge.
// Unopened subtrees are opaque. Odd-width levels carry their unpaired node.
fn opening(spec: &[u8; 64], attempt: &[u8; 32], kind: u8, count: u64, at: u64, record: &[u8]) -> (Hash64, Vec<[u8; 64]>) {
    let depth = palw_artifact_opening_path_len_v1(count.try_into().unwrap(), at.try_into().unwrap()).unwrap();
    let path: Vec<_> = (0..depth).map(|i| id(7000 + i).as_bytes()).collect();
    let leaf = terminal::hash(b"MISAKA/PALW/TIR/hex64-work/leaf/v1", &[&[kind], &at.to_le_bytes(), record]);
    let mut wire = path.as_flattened();
    let top = terminal::path_top(at, count, leaf, &mut wire).unwrap();
    assert!(wire.is_empty());
    let root = terminal::hash(b"MISAKA/PALW/TIR/hex64-work/root/v1", &[spec, attempt, &[kind], &count.to_le_bytes(), &top.as_bytes()]);
    (root, path)
}

fn field(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend(u32::try_from(bytes.len()).unwrap().to_le_bytes());
    out.extend(bytes);
}

// The review profile covers one maximum Claim. Preserve all of its
// latest filing turns in the selected calendar. A second full Claim fails
// the same stock limit. Other already funded obligations can use only the
// residual positions. All contextual storage numbers below are fixture
// ceilings, never a substitute for checking the actual transaction UTXO.
fn overlap(pricing: &crate::config::params::Params, profile: &Profile, stock: u64, window: [u64; 3], payload_bytes: u64) {
    use crate::{
        palw_native_carriage_v22::{NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22},
        palw_tb1::{
            stage_capacity::TESTNET12_INITIAL_POLICY,
            winner_capacity::{
                court_packing::{CourtAction, measure},
                funded_control_envelope,
                gc2_budget::{CarrierStage, PositionSupply, SelectedCalendar, allocate},
            },
        },
    };
    let [first, last, end] = window;
    let native = NativeCarriageMassParamsV22::from_consensus_params(pricing);
    let cap = pricing.max_block_mass;
    let rate = profile.service_capacity;
    let inventory = profile.clock.network_stock_bytes;
    let max_storage =
        native.packet_mass(&NativeCarrierEnvelopeV22 { max_payload_bytes: payload_bytes, ..funded_control_envelope() }).unwrap();
    let action = CourtAction {
        payload_bytes,
        storage_mass: [max_storage; 2],
        verification: rate.verification_units,
        extra_io: 0,
        extra_transport: 0,
        retained_bytes: stock,
    };
    // Stock, I/O and transport have different ceilings. The full TB1
    // partition consumes all shared I/O and transport. Check this negative
    // case separately from overlap with the off-chain EXEC exchange.
    let shared = crate::palw_gc2::shared_court_schedule::SHARED_SUPPLY;
    let [c, t, v, io, net, _] = TESTNET12_INITIAL_POLICY.phases[0][0].0;
    let mut supply = PositionSupply {
        total: [1, cap, cap, cap, cap, rate.verification_units + v + 1],
        ordinary: [0, 1, 1, 1, 1, 1],
        tb1: [0, t.div_ceil(crate::constants::TRANSIENT_BYTE_TO_MASS_FACTOR), c, t, 0, v],
        court: [0; 6],
        gc2: [0; 6],
        remaining_io: shared.io_available.checked_sub(io).unwrap(),
        remaining_transport: shared.transport_available.checked_sub(net).unwrap(),
    };
    let [_, _, _, all_io, all_net, _] = TESTNET12_INITIAL_POLICY.partition.0;
    let exhausted = PositionSupply {
        remaining_io: shared.io_available.checked_sub(all_io).unwrap(),
        remaining_transport: shared.transport_available.checked_sub(all_net).unwrap(),
        ..supply
    };
    assert_eq!(measure(pricing, &exhausted, [0; 6], inventory, &action).unwrap().current_max, 0);
    let pair = measure(pricing, &supply, [0; 6], inventory, &action).unwrap();
    assert_eq!(pair.current_max, 1);
    assert_eq!(measure(pricing, &supply, [0; 6], inventory - stock, &action).unwrap().current_max, 0);
    let available = supply;
    supply.court = pair.demand[..6].try_into().unwrap();
    assert_eq!(measure(pricing, &supply, [0; 6], inventory, &action).unwrap().current_max, 0);
    let anchor = first - 2;
    let mut positions: Vec<_> = ((anchor + 1)..=end).map(|daa| if daa % 2 == first % 2 { supply } else { available }).collect();
    let envelope =
        NativeCarrierEnvelopeV22 { max_payload_bytes: payload_bytes, max_storage_mass: max_storage, ..funded_control_envelope() };
    let stage = CarrierStage {
        envelope: &envelope,
        earliest_daa: anchor + 1,
        deadline_daa: end,
        after_previous_daa: 0,
        units: ((end - anchor) / 2).try_into().unwrap(),
        verification: rate.verification_units,
        io: cap,
        transport: cap,
    };
    let reserve = |slots: &[PositionSupply], retained: u64| {
        let calendar = SelectedCalendar {
            parent: id(14),
            min_daa_per_block: 1,
            max_daa_per_block: 1,
            retained_bytes_available: inventory - stock,
            funded_service: id(15),
            service_fee_budget: profile.split.min_fee_per_part * u64::from(stage.units),
            positions: slots,
        };
        allocate(pricing, anchor, id(16), &calendar, std::slice::from_ref(&stage), retained)
    };
    assert!(reserve(&positions, stock).is_err());
    let retained = profile.split.reserved_bytes().unwrap();
    let allocation = reserve(&positions, retained).unwrap();
    assert_eq!(allocation[0].daa_windows.last(), Some(&[last - 1, last - 1]));
    for w in &allocation[0].daa_windows {
        assert_eq!(w[0] % 2, 1);
        assert_eq!(w[0], w[1]);
    }
    // Reuse of a single role/GC2 marker, or insufficient transport on
    // that turn, fails without silently taking a protected Court turn.
    for role in 0..3 {
        let mut blocked = available;
        match role {
            0 => blocked.tb1[0] = 1,
            1 => blocked.gc2[0] = 1,
            _ => blocked.remaining_transport = stage.transport - 1,
        }
        positions[0] = blocked;
        assert!(reserve(&positions, retained).is_err());
    }
    positions[0] = available;
    assert_eq!(reserve(&positions, retained).unwrap(), allocation);
}

#[test]
fn maximum_registered_court_profile_replays_paid_branches_and_public_disclosures() {
    let profile: Profile = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/evidence/palw/testnet12-smol-court-profile-proposal.json"
    )))
    .unwrap();
    let candidate: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/evidence/palw/testnet12-smollm2-1.7b-hex64-candidate.json"
    )))
    .unwrap();
    let bytes = |name: &str| {
        let text = candidate[name].as_str().unwrap();
        let mut out = vec![0; text.len() / 2];
        faster_hex::hex_decode(text.as_bytes(), &mut out).unwrap();
        out
    };
    let class =
        borsh::from_slice(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/smollm2-1.7b-instruct-class.borsh")))
            .unwrap();
    let (spec, base, frame, disclosure): ([u8; 64], _, _, _) =
        (bytes("descriptor").try_into().unwrap(), bytes("baseHex"), bytes("frameHex"), bytes("programDisclosureHex"));
    let class_id = candidate["classId"].as_str().unwrap().parse().unwrap();
    let inventory = candidate["inventoryRoot"].as_str().unwrap().parse().unwrap();
    let register = |root| DecoderSpec::open_registered(&spec, &base, &frame, class_id, root, &class);
    assert!(register(id(9)).is_err());
    let decoder = register(inventory).unwrap();
    let (job, p, split) = (profile.job_tokens, profile.clock, profile.split);
    let d = &decoder.spec;
    let mut pricing = crate::config::params::palw_t12_shipped_params();
    pricing.palw_qf1_supplier_attribution = Some(profile.supplier);
    let admit =
        |n| check_registered_winner(&pricing, &decoder, n, &disclosure, &class.program, Some(p), Some(profile.local), Some(split));
    let (stock, direct) = admit(job).unwrap();
    assert!(decoder.accepts_exec(decoder.vocab, decoder.max_positions, job, d.max_new_tokens));
    assert!(stock <= p.network_stock_bytes && stock * 2 > p.network_stock_bytes);
    let trace = decoder.required_trace_capacity(job, true);
    let rate = winner_service_rate(&pricing, 4327, job, trace, p, direct, Some(split)).unwrap();
    assert_eq!(rate, profile.service_capacity);
    // No abbreviated EOS path. The next job width has to fit the SAME
    // reservations, including the signed service rate and byte stock.
    assert!(
        !admit(job + 1)
            .and_then(|(_, next)| winner_service_rate(
                &pricing,
                4327,
                job + 1,
                decoder.required_trace_capacity(job + 1, true),
                p,
                next,
                Some(split)
            ))
            .is_ok_and(|r| r.verification_units <= rate.verification_units
                && r.compute_mass <= rate.compute_mass
                && r.transient_mass <= rate.transient_mass)
    );
    let accepted = 100;
    let clocks = p.deadlines(accepted, accepted + p.hard + 1, accepted + p.material.max(p.liability)).unwrap();
    let post =
        PostFinalTerms { last_final_daa: accepted, notice_width_daa: p.notice, miner_liability_sompi: 1, panel_liability_sompi: 1 };
    let stages = PeriodicCourtStages::from_signed(p, profile.local, split, post).unwrap();
    assert_eq!(stages.notice, clocks.notice_until);
    let schedule = stages.placement((2, 0, 1), clocks.hard_until).unwrap();
    let other = stages.placement((2, 1, 1), clocks.hard_until).unwrap();
    for (i, [first, last, end]) in schedule.iter().copied().enumerate() {
        assert_eq!(last, end);
        assert_eq!((last - first) / 2 + 1, stages.markers[i]);
        assert_eq!(last, other[i][1] + 1);
    }
    assert!(stages.placement_after((2, 0, 1), clocks.hard_until, schedule[0][0]).is_err());
    assert!(stages.placement((2, 0, 1), schedule[2][2] - 1).is_err());

    let program = misaka_palw_tir::TirProgramV1::decode_canonical(&class.program).unwrap();
    let info = misaka_palw_tir::validate::validate(&program).unwrap();
    let index = PalwTirInventoryIndexV1::new(&program).unwrap();
    let (_, _, _, len) = index.piece_of(0).unwrap();
    let depth = palw_artifact_opening_path_len_v1(index.leaf_count(), 0).unwrap();
    let forged_weight = vec![0; 4 + len as usize + depth as usize * 64];
    assert!(forged_weight.len() <= PARAM_FRAGMENT_BYTES);
    assert!(history::verify_parameter_piece(&class.program, inventory, &forged_weight).is_err());

    let attempt = [31; 32];
    let input = decoder.input_tokens(&frame, &attempt, &vec![1; job as usize]).unwrap();
    let answers = u64::from(d.max_new_tokens);
    let chunks = u64::from(d.width.div_ceil(64));
    let counts = [input.len() as u64, answers, answers * chunks, trace];
    decoder.check_work_counts(job, trace, counts).unwrap();
    let pos = u32::try_from(trace - 2).unwrap();
    let (total, first) = tiles::greedy::DecisionLogits::for_node(&spec, pos, &program, &info, program.schedule.layers.len(), d.node)
        .unwrap()
        .position_layout();
    assert!(total <= u64::from(p.max_position_tiles));
    let mut tile =
        pack((pos, d.slot, d.block, d.layer, d.node, misaka_palw_tir::DType::I32.tag(), 1u8, d.width, 0u32, d.width.min(64) as u8));
    let values = vec![0; 4 * d.width.min(64) as usize];
    tile.extend(&values);
    let depth = palw_artifact_opening_path_len_v1(total as u32, first as u32).unwrap();
    let proof = PalwArtifactMultiproofV1 {
        leaf_count: total as u32,
        opened: vec![(
            first as u32,
            PalwArtifactOperandV1 { tensor_name: tiles::TILE_DOMAIN.into(), layer: None, row_start: 0, bytes: tile.clone() },
        )],
        siblings: (0..depth).map(|i| id(8000 + i)).collect(),
    };
    let inner = tiles::position_root(&spec, pos, total, reconstruct_artifact_multiproof_root_v1(&proof).unwrap());
    let record = pack((1u8, pos, total, inner, 1u8, first));
    let (trace_root, path) = opening(&spec, &attempt, 4, trace, u64::from(pos), &record);
    let mut headers = Vec::new();
    let mut authentic = None;
    for contradictory in [false, true] {
        let mut row_data = pack((d.max_new_tokens - 1, 0u32));
        row_data.extend(&values);
        row_data[8] = u8::from(contradictory);
        let (row_root, row_path) = opening(&spec, &attempt, 3, counts[2], (answers - 1) * chunks, &row_data);
        let roots = [id(400), id(401), row_root, trace_root];
        let ticket = terminal::hex64_work_ticket(&spec, &attempt, &counts, &roots).unwrap();
        headers.clear();
        for pair in counts.into_iter().zip(roots) {
            headers.extend(pack(pair));
        }
        let mut witness = b"PALWTOP1".to_vec();
        witness.extend(&headers);
        witness.extend((total as u32).to_le_bytes());
        witness.extend(&record[13..]);
        witness.extend(path.as_flattened());
        witness.extend((tile.len() as u16).to_le_bytes());
        witness.extend(&tile);
        for sibling in &proof.siblings {
            witness.extend(sibling.as_byte_slice());
        }
        let mut wire = pack((pos, 0u32));
        field(&mut wire, &witness);
        wire.extend(b"PALWROW1");
        wire.extend(pack((base.len() as u32, frame.len() as u32)));
        wire.extend(&base);
        wire.extend(&frame);
        let at = wire.len();
        wire.extend(&row_data[8..]);
        wire.extend(row_path.as_flattened());
        assert_eq!(tiles::judge_readout(&spec, &attempt, &ticket, &wire), Ok(contradictory));
        if contradictory {
            authentic = Some((ticket, wire.clone()));
        }
        wire[at] ^= 1;
        assert!(tiles::judge_readout(&spec, &attempt, &ticket, &wire).is_err());
    }
    let (ticket, wire) = authentic.unwrap();
    // Same original and selected proof. Two suppliers repeating the wrong
    // observation still leave the request open. A public third party can
    // answer without either owner's cooperation up to the original cutoff.
    let (claim, original) = (id(1), id(2));
    let opening_position = PublicOpening { tree: TreeKind::Trace, index: pos.into(), tile: None };
    let actor = opening_position.key(claim);
    let case = PanelMaterialCase {
        request: id(61),
        deadline: schedule[0][2] + 1,
        attempt,
        root: trace_root,
        count: trace,
        index: pos.into(),
        pending: true,
    };
    let answer = encode_material_reply(actor, &record, &path).unwrap();
    let mut route =
        PalwKernelRouteStateV1::new(crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(id(5), id(6)), None, Default::default());
    for (k, v) in [
        (key(b'R', &claim.as_bytes()), pack((original, clocks.hard_until + 1))),
        (public_key(CLOCKS, claim), pack(clocks)),
        // The complete carriage reader checks these pairs together. Reuse
        // the fixture's clock and inventory. The local registration ID
        // is synthetic, distinct from the class and any network authority.
        (public_key(LOCAL_SIGNED_REGISTRATION, claim), pack((p, id(62)))),
        (public_key(LOCAL_EVIDENCE_CONTRACT, claim), pack((profile.local, inventory))),
        (public_key(OPENING_COUNT, claim), pack(1u64)),
        (public_key(OPENING_BYTES, claim), pack(case.reserved_reply_bytes())),
        (opening_part_key(claim, actor), Vec::new()),
        (
            public_key(COVERED_MATERIAL_SERVICE, claim),
            pack((p.daa_per_service_unit, p.filing + p.adjudication + p.inclusion, p.unallocated_service_daa().unwrap())),
        ),
        (public_key(CLAIM_SERVICE_RATE, claim), pack(rate)),
        (public_key(SPLIT_FILING_CONTRACT, claim), pack(split)),
        (public_key(WINNER_TRACE_DESCRIPTOR, claim), pack(decoder.descriptor)),
        (public_key(MATERIAL_PENDING, claim), pack(1u64)),
        (material_key(claim, actor), pack(&case)),
    ] {
        route.aux.insert((TABLE, k), v);
    }
    let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, id(1), 4, 1000, 100, 1000, 0).unwrap();
    let mut state = PalwChainStateV2::genesis();
    state.kernel_route = Some(route);
    // The committed request point is required by qf1_pending_material_case.
    state.set_last_point_for_tests(Some(PalwBlockContextV2 {
        block: case.request,
        daa_score: stages.notice - 1,
        blue_score: 1,
        subsidy: 0,
    }));
    let mut replay = recovery::Replays::start(&state, &params);
    for at in [0, answer.len() - 1] {
        let mut bad = answer.clone();
        bad[at] ^= 1;
        assert!(!state.qf1_check_material_reply_payload(claim, actor, schedule[0][1], &bad).unwrap());
        assert!(state.qf1_terminal_blocks_award(claim));
    }
    assert!(!state.qf1_check_material_reply_payload(claim, actor, case.deadline, &answer).unwrap());
    assert!(state.qf1_terminal_blocks_award(claim));
    assert!(state.qf1_check_material_reply_payload(claim, actor, case.deadline - 1, &answer).unwrap());
    assert_eq!(state.qf1_court_outcome_at(claim, clocks.hard_until + 1), Some(Qf1CourtOutcome::Unverified));

    // An opaque, deliberately non-convicting maximum transport envelope.
    // Exercise the true decoder headers, peak inventory field, full number
    // of operands and an incompressible suffix. Never infer a ruling from
    // the transport checks or classify padding as an arithmetic fault.
    let mut raw = b"PALWHCW1".to_vec();
    raw.extend(pack((pos, d.layer, d.node, 0u32)));
    let mut params_field = b"PALWHIS1".to_vec();
    for data in [&base, &frame, &class.program] {
        field(&mut params_field, data);
    }
    assert!(params_field.len() < history::MAX_COURT_BYTES);
    params_field.resize(history::MAX_COURT_BYTES, 0);
    field(&mut raw, &params_field);
    history::packed::append_maximum_test_operands(&mut raw, &headers);
    assert_eq!(raw.len(), MAX_LOCAL_FILING_BYTES);
    assert_eq!(raw.len(), split.witness_bytes as usize);
    let m = Manifest {
        claim,
        original,
        digest: Manifest::digest(&raw),
        bytes: split.witness_bytes,
        parts: split.witness_bytes.div_ceil(split.chunk_bytes),
        relation: Qf1TerminalRelation::TirLane.code(),
        position: pos,
        layer: d.layer,
        node: d.node,
        lane: 0,
        hard_until: clocks.hard_until,
        payer: id(3),
        min_fee: split.min_fee_per_part,
    };
    assert!(m.witness_matches(&raw));
    let chain = [6; 64];
    let upload = m.case(&chain);
    let mut parent = case.request;
    let extras = PalwTransitionExtrasV1::default();
    for (i, part) in raw.chunks(split.chunk_bytes as usize).enumerate() {
        let i = i as u32;
        let paid = payment(2 * i);
        let point = PalwBlockContextV2 {
            block: id(100 + u64::from(i)),
            daa_score: if i == 0 { stages.notice } else { schedule[1][1] - 2 * u64::from(m.parts - 1 - i) },
            blue_score: if i == 0 { 2 } else { u64::from(i) + 3 },
            subsidy: 0,
        };
        let packet = [crate::palw_tb1::split_filing::TAG.as_slice(), &pack(m), &i.to_le_bytes(), part].concat();
        let eligible = |s: &PalwChainStateV2, at: u64| crate::palw_tb1::split_filing::eligible(s, &chain, claim, &packet, at);
        if i == 0 {
            overlap(&pricing, &profile, stock, schedule[1], packet.len() as u64);
        }
        assert!(eligible(&state, point.daa_score));
        assert!(!eligible(&state, clocks.hard_until + 1));
        let make = || Update {
            chain,
            manifest: m,
            case: upload,
            index: i,
            part: part.to_vec(),
            payer: m.payer,
            fee: m.min_fee,
            block: point.block,
            parent,
            reference_payment: payment(2 * i + 1),
            evidence: None,
            filing: Qf1FilingSource { transaction: paid.transaction, funding: Some((paid.input, m.payer)) },
            ruling: None,
        };
        let mut b = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
        if i == 0 {
            let late = PalwBlockContextV2 { daa_score: point.daa_score + 1, ..point };
            assert!(fold(&mut b, Some(parent), &late, make()).is_err());
            let mut short = make();
            short.fee -= 1;
            assert!(fold(&mut b, Some(parent), &point, short).is_err());
            assert!(b.entries.is_empty());
        }
        assert!(fold(&mut b, Some(parent), &point, make()).unwrap().is_none());
        b.entries.push(PalwDeltaEntryV2::LastPoint { old: state.last_point().copied(), new: Some(point) });
        b.state.set_last_point_for_tests(Some(point));
        let delta = PalwStateDeltaV2 { point, entries: b.entries };
        restore::check_delta(&state, &delta, false).unwrap();
        restore::check_delta(&b.state, &delta, true).unwrap();
        if i == m.parts / 2 {
            let mut repeated = delta.clone();
            let PalwDeltaEntryV2::KernelRouteRow { new: Some(piece), .. } = &mut repeated.entries[0] else {
                panic!("missing paid fragment")
            };
            let (block, daa, mut paid, other): Payment = borsh::from_slice(&piece[..PART_META]).unwrap();
            paid.input = payment(2 * i - 1).input;
            piece[..PART_META].copy_from_slice(&pack((block, daa, paid, other)));
            assert!(restore::check_delta(&state, &repeated, false).is_err());
            assert!(restore::check_delta(&b.state, &repeated, true).is_err());
        }
        if i + 1 == m.parts {
            let mut damaged = delta.clone();
            let PalwDeltaEntryV2::KernelRouteRow { new: Some(piece), .. } = &mut damaged.entries[0] else {
                panic!("missing final fragment")
            };
            *piece.last_mut().unwrap() ^= 1;
            assert!(apply_delta_v2(&state, &damaged, &params).is_err());
            assert_eq!(revert_delta_v2(&b.state, &delta, &params).unwrap().kernel_route, state.kernel_route);
            assert_eq!(apply_delta_v2(&state, &delta, &params).unwrap().kernel_route, b.state.kernel_route);
            assert!(apply_delta_v2(&b.state, &delta, &params).is_err());
        }
        assert!(!eligible(&b.state, point.daa_score));
        replay.advance(&params, &delta);
        state = b.state;
        parent = point.block;
        if i == 0 {
            // Reply enters on one branch. On undo the archived request
            // must be answerable again at precisely its original deadline.
            let mut answered = case.clone();
            answered.pending = false;
            let reply_point = PalwBlockContextV2 { block: id(800), daa_score: schedule[0][1], blue_score: 3, subsidy: 0 };
            let opening_bytes = answer
                .strip_prefix(crate::palw_tb1::panel_material::REPLY_TAG.as_slice())
                .unwrap()
                .strip_prefix(actor.as_byte_slice())
                .unwrap();
            let charge = shared_openings::charge(&state, claim, actor, &case, opening_bytes).unwrap();
            let mut response = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
            shared_openings::store(&mut response, claim, actor, &case, opening_bytes).unwrap();
            response.write_kernel_row_encoded_v1(TABLE, &public_key(OPENING_BYTES, claim), Some(&charge)).unwrap();
            response.write_kernel_row_encoded_v1(TABLE, &public_key(OPENING_REPLY, actor), Some(&reply_point.block)).unwrap();
            response.write_kernel_row_encoded_v1(TABLE, &material_key(claim, actor), Some(&answered)).unwrap();
            update_pending_material(&mut response, claim, None).unwrap();
            response.entries.push(PalwDeltaEntryV2::LastPoint { old: Some(point), new: Some(reply_point) });
            let reply = PalwStateDeltaV2 { point: reply_point, entries: response.entries };
            // Supply interruption: reopen the pending request without any local answer.
            let cold = replay.reopen(&state, &params);
            assert!(cold.qf1_retained_opening(claim, opening_position).is_none());
            assert!(cold.qf1_check_material_reply_payload(claim, actor, case.deadline - 1, &answer).unwrap());
            assert!(!cold.qf1_check_material_reply_payload(claim, actor, case.deadline, &answer).unwrap());
            let child = apply_delta_v2(&cold, &reply, &params).unwrap();
            assert!(!child.qf1_check_material_reply_payload(claim, actor, case.deadline - 1, &answer).unwrap());
            assert!(child.qf1_terminal_blocks_award(claim)); // paid upload is still pending
            let restored = revert_delta_v2(&child, &reply, &params).unwrap();
            assert!(restored.qf1_check_material_reply_payload(claim, actor, case.deadline - 1, &answer).unwrap());
            assert!(restored.qf1_retained_opening(claim, opening_position).is_none());
            assert_eq!(restored.state_root(), state.state_root());
            replay.advance(&params, &reply);
            state = apply_delta_v2(&restored, &reply, &params).unwrap();
            parent = reply.point.block;
        }
        if i == m.parts / 2 || i + 1 == m.parts {
            state = replay.reopen(&state, &params);
            let route = state.kernel_route.as_ref().unwrap();
            restore::validate_snapshot(route).unwrap();
            validate_snapshot(route).unwrap();
            shared_openings::check_fast_material_bytes(route, claim).unwrap();
            let (retained, siblings) = state.qf1_retained_opening(claim, opening_position).unwrap();
            assert_eq!(retained, record.as_slice());
            assert_eq!(siblings.as_ref(), path.as_flattened());
            assert_eq!(state.qf1_public_opening_reply_block(claim, opening_position), Some(id(800)));
            let h = header(route, claim, upload).unwrap().unwrap();
            assert_eq!(h.fees, u128::from(i + 1) * (u128::from(m.min_fee) + 1));
            let descriptor =
                state.kernel_route.as_ref().unwrap().aux_row::<Hash64>(TABLE, &public_key(WINNER_TRACE_DESCRIPTOR, claim)).unwrap();
            assert_eq!(tiles::judge_readout(&descriptor.as_bytes(), &attempt, &ticket, &wire), Ok(true));
            assert_eq!(state.qf1_deadlines(claim), Some(clocks));
            assert_eq!(state.qf1_winner_service_rate(claim).unwrap(), Some(rate));
            let (_, _, _, reserved, report) = state.qf1_split_usage(claim).unwrap();
            assert_eq!(reserved, split.reserved_bytes().unwrap());
            let observed = serde_json::to_value(report).unwrap();
            assert_eq!(observed["maximumCases"], 1);
            assert_eq!(observed["maximumAcceptedBytes"], (u64::from(i + 1) * u64::from(split.chunk_bytes)).min(u64::from(m.bytes)));
            if i + 1 == m.parts {
                assert_eq!(observed["maximumCompleted"], 1);
                assert_eq!(observed["maximumLastDaa"], schedule[1][1]);
                assert_eq!(observed["maximumFinalBlock"], h.last.to_string());
                assert_eq!(observed["maximumFinalFeesSompi"], h.fees.to_string());
            } else {
                assert_eq!(observed["maximumCompleted"], 0);
                assert!(observed["maximumLastDaa"].is_null());
                assert!(observed["maximumFinalBlock"].is_null());
                assert!(observed["maximumFinalFeesSompi"].is_null());
            }
            if i + 1 < m.parts {
                let offset = (i + 1) as usize * split.chunk_bytes as usize;
                assert!(state.qf1_split_prefix_matches(&m, upload, &raw[..offset]).unwrap());
                assert_eq!(state.qf1_split_witness_prefix(claim, upload, &m).unwrap(), raw[..offset]);
                let mut broken = state.clone();
                let piece = broken.kernel_route.as_mut().unwrap().aux.get_mut(&(TABLE, piece_key(claim, upload, i))).unwrap();
                let (block, daa, mut paid, other): Payment = borsh::from_slice(&piece[..PART_META]).unwrap();
                paid.input = payment(2 * i - 1).input;
                piece[..PART_META].copy_from_slice(&pack((block, daa, paid, other)));
                assert!(broken.qf1_split_prefix_matches(&m, upload, &raw[..offset]).is_err());
                assert!(broken.qf1_split_witness_prefix(claim, upload, &m).is_err());
                assert!(validate_snapshot(broken.kernel_route.as_ref().unwrap()).is_err());
                recovery::reject_incomplete(&state, &params, claim, upload, i);
                replay.prune(&state, &params);
                let mut corrupt = raw[..offset].to_vec();
                corrupt[offset - 1] ^= 1;
                assert!(!state.qf1_split_prefix_matches(&m, upload, &corrupt).unwrap());
                assert!(state.qf1_terminal_blocks_award(claim));
            } else {
                replay.finish(&state, &params);
                assert_eq!(h.status, DISMISSED);
                assert!(state.qf1_split_next(claim, upload).is_err());
                assert!(!state.qf1_terminal_blocks_award(claim));
            }
        }
    }
}
