use super::*;
use crate::{
    palw_tb1::vss_public::{self, VssBroadcast},
    pq_accounts::auth_limits::{Block, Scheme, native_static},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn tx(raw: Vec<u8>) -> Transaction {
    Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, raw)
}

fn exact(raw: &[u8], n: u64) {
    let tx = tx(raw.to_vec());
    let expected = Scheme::MlDsa87.cost().times(n).unwrap();
    assert_eq!(native_static(&tx).unwrap(), expected);
    for _ in 0..2 {
        let mut budget = Block::default();
        budget.reserve_native(&tx).unwrap();
        assert_eq!(budget.used(), expected);
    }
    assert!(price(&raw[..raw.len() - 1]).is_err());
    let mut tail = raw.to_vec();
    tail.push(0);
    assert!(price(&tail).is_err());
}

#[test]
fn public_phase_ready_and_short_freeze_use_actual_sender_counts() {
    let mut public = vss::broadcast_message(h(1), 2, 3, h(2), VssBroadcast::Consistent);
    public.extend([0; SIG]);
    exact(&public, 1);
    public[..8].copy_from_slice(vss_public::COMMON_TAG);
    exact(&public, 1);
    public[144] = 0;
    assert!(price(&public).is_err());
    public[..8].copy_from_slice(b"TB1VSP02");
    assert!(super::super::price(&public).is_err());

    let mut ready = vss::READY_TAG.to_vec();
    ready.extend(64u32.to_be_bytes());
    ready.resize(vss::READY_PACKET_BYTES, 0);
    exact(&ready, 1);
    ready[80..84].copy_from_slice(&4u32.to_be_bytes());
    assert!(price(&ready).is_err());

    let mut short = release::short_message(h(1), h(2), h(3));
    for i in [0, 2, 3] {
        short.push(i);
        short.extend([0; SIG]);
    }
    exact(&short, 3);
    let last = short.len() - SIG - 1;
    for bad in [0, 1, 2, 4] {
        short[last] = bad;
        assert!(price(&short).is_err());
    }
}

#[test]
fn one_release_and_preverified_certificate_do_not_reprice_dealers() {
    let mut packet = release::RELEASE_TAG.to_vec();
    packet.extend(64u32.to_be_bytes());
    for i in 1..=3 {
        packet.extend(h(i).as_bytes());
    }
    packet.extend(0u32.to_be_bytes());
    packet.extend(3u32.to_be_bytes());
    for d in 0..3u32 {
        packet.extend(d.to_be_bytes());
        packet.extend([0; 66]);
    }
    packet.extend([0; SIG]);
    exact(&packet, 1);
    let index = release::RELEASE_FIXED_BYTES + 2 * 70;
    packet[index..index + 4].copy_from_slice(&1u32.to_be_bytes());
    assert!(price(&packet).is_err());
    let cert = release::certificate_payload(h(1), h(2), h(3), release::ReconstructedCycleSeedV1 { release_root: h(4), seed: [5; 32] });
    exact(&cert, 0);
}

#[test]
fn no_unsigned_exec_budget_for_an_opaque_context_or_unbounded_program() {
    let frame = execution::ExecCloseV2 {
        version: 2,
        parent: h(1),
        cycle: h(2),
        round: h(3),
        rows: vec![execution::ExecRowV2 { offer: h(4), context: registration::CONTEXT_DOMAIN.to_vec() }],
    };
    let mut raw = frame.encode().unwrap();
    assert!(execution::ExecCloseV2::decode(&raw, 1, raw.len() as u64).is_ok());
    assert!(price(&raw).is_err());
    raw[202..206].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(price(&raw).is_err());
    let mut program = BALLOT_PROGRAM_TAG.to_vec();
    program.extend(h(1).as_bytes());
    let layout = crate::palw_tir_class_v1::PalwTirLayoutV1 {
        version: 1,
        max_context: 3,
        checkpoint_interval: 1,
        h_tile: 1,
        commit_tiles: vec![1],
        state_tiles: vec![1],
    };
    let metadata = crate::palw_qf1::ReadoutMetadata { manifest: h(2), final_norm: 0, scales: [h(3); crate::palw_qf1::ROLES] };
    crate::palw_tb1::qf1_work_carrier::write_program_disclosure(&mut program, &layout, &metadata).unwrap();
    exact(&program, 0);
    program[90..94].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(price(&program).is_err());
}

#[test]
fn payment_reopens_one_approval_and_fault_requires_each_prior_actor() {
    let row = review::fees::MinimalReviewFeeInstructionV1 {
        version: 2,
        offer: h(1),
        claim: h(2),
        allocation: h(3),
        role: review::ReviewRoleV1::G14,
        position: 0,
        sequence: 0,
    };
    exact(&row.encode().unwrap(), 1);
    let case = review::court::WorkFactsCaseV1 {
        version: 2,
        claim: h(2),
        evidence: review::court::WorkFactsEvidenceV1::Terminal { opening: vec![1] },
    };
    let mut wire = case.encode().unwrap();
    exact(&wire, 2);
    assert!(minimal_review_rechecks(None, &wire).is_err());
    wire[75..79].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(price(&wire).is_err());
}
