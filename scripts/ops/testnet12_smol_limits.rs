//! Unsigned ordinary Job bounds on a restored RC3 parent or isolated decision branch.
//! Only decoder identity and necessary capacity checks. No vote, quote or reservation.
#[path = "../../misaka/apps/cli/src/paid_submission/ordinary_capacity/registered.rs"]
mod registered;
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    palw_mode_v2::PalwConsensusMode,
    palw_qf1::{ROLES, ReadoutMetadata},
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        mad2_admission::{AdmissionProposal, registration},
        winner_capacity,
    },
    palw_tir_container_v1::palw_tir_bound_container_v1,
};
use serde_json::{Value, json};

pub(super) fn review(p: &Params, state: &PalwChainStateV2, daa: u64) -> Value {
    let source: Value =
        serde_json::from_str(include_str!("../../docs/evidence/palw/testnet12-smollm2-1.7b-hex64-candidate.json")).unwrap();
    let id = |key: &str| -> Hash64 { serde_json::from_value(source[key].clone()).unwrap() };
    let model = id("classId");
    let tir = state.tir_class_v1(&model).unwrap();
    assert_eq!(tir.tokenizer_id, id("tokenizerId"));
    let bound = palw_tir_bound_container_v1(state, model).unwrap();
    let data = source["programDisclosureHex"].as_str().unwrap();
    assert!(data.len().is_multiple_of(2));
    let wire: Vec<_> = (0..data.len()).step_by(2).map(|i| u8::from_str_radix(&data[i..i + 2], 16).unwrap()).collect();
    // Only the model-specific fields are read by open_registered_hex64.
    // Unavailable committee terms remain empty. Never encode a proposal.
    let zero = Hash64::default();
    let proposal = AdmissionProposal {
        model,
        artifact_root: id("inventoryRoot"),
        descriptor: id("descriptor"),
        registration_ref: registration::hex64_registration_ref(model, id("inventoryRoot"), bound.container_root, &wire),
        readout: ReadoutMetadata { manifest: bound.container_root, final_norm: u16::MAX, scales: [zero; ROLES] },
        kernel_contract: registration::active_kernel(p, daa).unwrap(),
        proposal_id: zero,
        measurement_ref: None,
        policy: zero,
        policy_version: 0,
        generation: 0,
        deadline_exclusive: 0,
    };
    scan(p, state, daa, &proposal, &wire)
}

pub(super) fn scan(p: &Params, state: &PalwChainStateV2, daa: u64, proposal: &AdmissionProposal, wire: &[u8]) -> Value {
    let PalwConsensusMode::ConsensusV2(bundle) = &p.palw_consensus_mode else { panic!() };
    assert!(p.palw_ticket_qualified_panel_active_at(daa) && p.palw_paid_registration_target(daa).is_some());
    assert!(p.palw_fast_final600_at(daa).is_none() && p.isolated_gc2_profile_at(daa).is_none());
    let model = proposal.model;
    let tir = state.tir_class_v1(&model).unwrap();
    let bound = palw_tir_bound_container_v1(state, model).unwrap();
    assert_eq!(bound.container_root, proposal.readout.manifest);
    let open = |bytes: &[u8]| registration::open_registered_hex64(proposal, state, bytes, p, daa);
    let decoder = open(wire).expect("bound decoder disclosure");
    assert!(open(&wire[..wire.len() - 1]).is_none());
    let clock = p.palw_winner_court_clock.filter(|c| c.from_daa <= daa).unwrap();
    let split = p.palw_split_filing_policy_at(daa);
    let court = bundle.court.max_step_leaf_count();
    let limit = decoder.spec.max_new_tokens;
    let max_input =
        decoder.max_positions.checked_sub(decoder.frame_tokens).unwrap().checked_sub(limit.checked_sub(1).unwrap()).unwrap();
    let check = |n, count, leaves| registered::check_limits(&decoder, n, count, leaves, court);
    let stock = p.palw_winner_material_stock_at(daa).map(|s| s.min(clock.network_stock_bytes));
    let service = p.palw_winner_service_capacity_at(daa).unwrap();
    let mut rows = Vec::new();
    // Scan every input length for this pinned candidate. Do not assume monotone
    // Court cost across changes in path depth or TIR tile layout.
    assert!((1..=8192).contains(&max_input));
    let mut bands: Vec<(u32, u32, Option<&str>)> = Vec::new();
    for n in 1..=max_input {
        let leaves = decoder.required_trace_capacity(n, true);
        let capacity = || -> Result<Value, &'static str> {
            check(n, limit, leaves)?;
            let (bytes, direct) = winner_capacity::check_registered_winner(
                p,
                &decoder,
                n,
                wire,
                &tir.program,
                Some(clock),
                p.palw_local_evidence_policy_at(daa),
                split,
            )?;
            let rate = winner_capacity::winner_service_rate(p, 0, n, leaves, clock, direct, split)?;
            state.check_winner_material_stock(daa, std::iter::once(bytes), stock)?;
            state.check_shared_winner_service_vector(daa, daa, rate, service)?;
            Ok(json!({"stockBytes":bytes,"service":rate}))
        };
        let result = capacity();
        let error = result.as_ref().err().copied();
        let boundary = match bands.last_mut() {
            Some((_, end, why)) if *why == error => {
                *end = n;
                false
            }
            _ => {
                bands.push((n, n, error));
                true
            }
        };
        if boundary || result.is_ok() || [8, 32, 128, max_input].contains(&n) {
            let outcome = match result {
                Ok(value) => json!({"minimum":value}),
                Err(why) => json!({"refused":why}),
            };
            rows.push(json!({"tokens":n,"requiredLeaves":leaves,"lowerBound":outcome}));
        }
    }
    let ranges = bands.into_iter().map(|(start, end, why)| json!({"first":start,"last":end,"refused":why})).collect::<Vec<_>>();
    let first = decoder.required_trace_capacity(1, true);
    assert_eq!(check(1, limit, first), Ok(()));
    assert!(check(1, limit, first - 1).is_err() && check(1, limit.checked_sub(1).unwrap(), first).is_err());
    assert!(check(1, limit, court + 1).is_err() && check(0, limit, court).is_err());
    assert!(check(max_input + 1, limit, court).is_err());
    json!({"model":model,"descriptor":decoder.descriptor,"boundDaa":bound.bound_daa,"frameTokens":decoder.frame_tokens,
        "decodeLimit":limit,"maxPositions":decoder.max_positions,"contextOnlyMaxInput":max_input,"courtLimit":court,
        "ordinaryTicketQualified":true,"fastFinal600":false,"gc2":false,"serviceLimit":service,"stockLimit":stock,
        "tokensTested":max_input,"rangesInclusive":ranges,"localEvidence":p.palw_local_evidence_policy_at(daa),
        "samples":rows,"rejected":["shortDisclosure","shortTrace","wrongDecode","aboveCourt","emptyJob","overContext"],
        "scope":"Unsigned decoder limits and Court lower bounds for token counts, zero context bytes. No registration, authorization, Job acceptance or reservation."})
}
