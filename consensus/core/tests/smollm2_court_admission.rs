//! Check one-token winner admission against the registered class metadata and
//! proposed testnet disclosure. The service clock here is a boundary fixture.
use kaspa_consensus_core::{
    config::params::palw_t12_shipped_params,
    palw_qf1::decoder_spec::DecoderSpec,
    palw_tb1::{
        winner_capacity::{LocalEvidencePolicy, SplitFilingPolicy, check_registered_winner},
        winner_clock::Policy,
    },
};

#[test]
fn shortest_smol_job_uses_local_court_reservations() {
    let candidate: serde_json::Value =
        serde_json::from_str(include_str!("../../../docs/evidence/palw/testnet12-smollm2-1.7b-hex64-candidate.json")).unwrap();
    let bytes = |name: &str| {
        let text = candidate[name].as_str().unwrap();
        let mut out = vec![0; text.len() / 2];
        faster_hex::hex_decode(text.as_bytes(), &mut out).unwrap();
        out
    };
    let class = borsh::from_slice(include_bytes!("fixtures/smollm2-1.7b-instruct-class.borsh")).unwrap();
    let decoder = DecoderSpec::open_registered(
        &bytes("descriptor").try_into().unwrap(),
        &bytes("baseHex"),
        &bytes("frameHex"),
        candidate["classId"].as_str().unwrap().parse().unwrap(),
        candidate["inventoryRoot"].as_str().unwrap().parse().unwrap(),
        &class,
    )
    .unwrap();
    let local = LocalEvidencePolicy {
        from_daa: 1,
        concurrent_cases: 2,
        openings_per_case: 859,
        parameter_pieces_per_case: 16,
        parallel_openings: 16,
    };
    let split =
        SplitFilingPolicy { from_daa: 1, cases_per_claim: 2, witness_bytes: 4_394_899, chunk_bytes: 16_384, min_fee_per_part: 1 };
    let clock = Policy {
        from_daa: 1,
        notice: 1,
        hard: 4020,
        material: 4030,
        liability: 4040,
        data: 3436,
        reexecution: 1,
        filing: 572,
        adjudication: 4,
        inclusion: 1,
        daa_per_service_unit: 1,
        replay_units_per_daa: 17_579_362_038_244,
        network_stock_bytes: 30_000_000,
        evidence_bytes: 9_939_228,
        source_body_bytes: 500_000,
        max_position_tiles: 20_800,
    };
    let params = palw_t12_shipped_params();
    let disclosure = bytes("programDisclosureHex");
    let admit =
        |clock, local, split| check_registered_winner(&params, &decoder, 1, &disclosure, &class.program, Some(clock), local, split);
    assert_eq!(admit(clock, Some(local), Some(split)), Ok((20_089_560, (49_837, 113_668))));
    // Include the funded supplier's fourth Original transaction and both split
    // filing transactions. The v3 preimage has 4,327 bytes with both policy tags
    // and the fixed-width Moe3Atoms quote (including its funding outpoint).
    let mut funded = params.clone();
    funded.palw_qf1_supplier_attribution = Some(kaspa_consensus_core::palw_tb1::material_supplier::AttributionPolicy {
        from_daa: 1,
        inclusion_delay_daa: 1,
        protected_pair_mass: funded.max_block_mass,
        relay_sompi_per_kg: 1,
    });
    let rate = kaspa_consensus_core::palw_tb1::winner_capacity::winner_service_rate(
        &funded,
        4327,
        1,
        decoder.required_trace_capacity(1, true),
        clock,
        (49_837, 113_668),
        Some(split),
    )
    .unwrap();
    assert_eq!((rate.compute_mass, rate.transient_mass, rate.verification_units), (91_949, 200_460, 17_579_367_825_908));
    let tb1 = kaspa_consensus_core::palw_tb1::stage_capacity::TESTNET12_INITIAL_POLICY.partition.0;
    assert_eq!(funded.max_block_mass - tb1[0] - rate.compute_mass, 308_051);
    assert_eq!(funded.max_block_mass - tb1[1] - rate.transient_mass, 39_540);
    // Evaluate the complete review candidate with the same decoder, disclosure
    // and service projection as EXEC intake. Its activation is a fixture DAA.
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Proposal {
        clock: Policy,
        local: LocalEvidencePolicy,
        split: SplitFilingPolicy,
        supplier: kaspa_consensus_core::palw_tb1::material_supplier::AttributionPolicy,
        service_capacity: kaspa_consensus_core::palw_tb1::winner_capacity::ServiceVector,
    }
    let proposal: Proposal =
        serde_json::from_str(include_str!("../../../docs/evidence/palw/testnet12-smol-court-profile-proposal.json")).unwrap();
    let p = proposal.clock;
    assert!(p.valid() && proposal.supplier.valid(funded.max_block_mass));
    assert!(p.daa_per_service_unit > proposal.supplier.inclusion_delay_daa);
    funded.palw_qf1_supplier_attribution = Some(proposal.supplier);
    let (stock, direct) = check_registered_winner(
        &funded,
        &decoder,
        1,
        &disclosure,
        &class.program,
        Some(p),
        Some(proposal.local),
        Some(proposal.split),
    )
    .unwrap();
    assert!(stock <= p.network_stock_bytes);
    assert_eq!(
        kaspa_consensus_core::palw_tb1::winner_capacity::winner_service_rate(
            &funded,
            4327,
            1,
            decoder.required_trace_capacity(1, true),
            p,
            direct,
            Some(proposal.split)
        )
        .unwrap(),
        proposal.service_capacity
    );
    // The signed post-Final terms travel in the funded Original reference.
    // Preserve the v3 calculation above for registrations made under its contract.
    use kaspa_consensus_core::palw_tb1::exec_registration::PostFinalTerms;
    let v4_rate = kaspa_consensus_core::palw_tb1::winner_capacity::winner_service_rate(
        &funded,
        4327 + PostFinalTerms::WIRE_BYTES,
        1,
        decoder.required_trace_capacity(1, true),
        p,
        direct,
        Some(proposal.split),
    )
    .unwrap();
    assert_eq!(
        (v4_rate.compute_mass, v4_rate.transient_mass, v4_rate.verification_units),
        (91_981, 200_460, proposal.service_capacity.verification_units),
    );
    // Exercise the proposed notice width with a synthetic 16-DAA registration-to-Final
    // allowance. Preserve all downstream service windows and the signed funding horizon.
    use kaspa_consensus_core::palw_tb1::exec_registration::PostFinalPolicy;
    let post = PostFinalPolicy {
        deferred_award: None,
        from_daa: 1,
        notice_width_daa: 3783,
        miner_liability_sompi: 4,
        panel_liability_sompi: 4,
        max_reward_sompi: 1,
    };
    assert!(post.terms(100_000, p, 1).is_err());
    let notice = post.notice_width_daa + 16;
    let extension = notice - p.notice;
    let v4_clock =
        Policy { notice, hard: p.hard + extension, material: p.material + extension, liability: p.liability + extension, ..p };
    assert!(v4_clock.valid());
    let open = 100_000;
    let terms = post.terms(open, v4_clock, 1).unwrap();
    assert_eq!(terms.last_final_daa, open + 16);
    assert_eq!(terms.notice_until(open + 4), Some(open + 4 + 3783));
    assert_eq!(terms.latest_adjudication_daa(v4_clock), Some(open + v4_clock.hard));
    assert!(v4_clock.deadlines(open, open + v4_clock.hard + 1, open + v4_clock.material).is_some());
    assert_eq!(admit(v4_clock, Some(proposal.local), Some(proposal.split)).unwrap(), (stock, direct));
    let accepted = 100_000;
    let end = accepted + p.hard + 1;
    let funded_until = accepted + p.material.max(p.liability);
    assert!(p.deadlines(accepted, end, funded_until).is_some());
    assert!(p.deadlines(accepted, end - 1, funded_until).is_none());
    assert!(p.deadlines(accepted, end, funded_until - 1).is_none());
    for (insufficient, reason) in [
        (Policy { data: clock.data - 1, ..clock }, "local Court transport exceeds the adopted service clocks"),
        (Policy { filing: clock.filing - 1, ..clock }, "local Court transport exceeds the adopted service clocks"),
        (
            Policy { replay_units_per_daa: clock.replay_units_per_daa - 1, ..clock },
            "local Court replay exceeds the adopted service clock",
        ),
        (Policy { evidence_bytes: clock.evidence_bytes - 1, ..clock }, "insufficient retained stock for local Court service"),
    ] {
        assert_eq!(admit(insufficient, Some(local), Some(split)), Err(reason));
    }
    assert_eq!(admit(clock, None, None), Err("maximum winner work cannot finish inside the adopted Court clocks"));
}
