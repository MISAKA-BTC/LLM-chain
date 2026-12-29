use super::super::{
    answer, price,
    tests::{carrier, commitment},
};
use super::*;
use crate::{
    Hash64,
    mldsa87_primitives::MLDSA87_SIGNATURE_LEN as SIG,
    palw_tir_public_custody_v1::PalwTirPublicCustodyPledgeV1,
    pq_accounts::auth_limits::{Block, Scheme, native_static},
};
use borsh::BorshDeserialize;

// Structural wire fixtures only. No keys or signatures are authenticated.
mod funded;
fn empty<T: BorshDeserialize>() -> T {
    T::deserialize(&mut &[0u8; 2048][..]).unwrap()
}
fn raw(magic: &[u8], object: &impl borsh::BorshSerialize) -> Vec<u8> {
    let mut body = magic.to_vec();
    body.extend(borsh::to_vec(object).unwrap());
    body
}
fn plain() -> Vec<u8> {
    borsh::to_vec(&commitment(false)).unwrap()
}
fn pledge() -> history::PalwHistoryCustodyPledgeV1 {
    history::PalwHistoryCustodyPledgeV1 {
        version: 1,
        claim: Hash64::default(),
        producer: empty(),
        execution_root: Hash64::default(),
        job_identity: Hash64::default(),
        cu_ruleset_id: Hash64::default(),
        resource_plan_id: Hash64::default(),
        maximum_records: 1,
        maximum_custodians: 1,
        accept_until_daa: 5,
        material_until_daa: 9,
        signature: vec![2; SIG],
    }
}
fn hfp(delegate: bool) -> Vec<u8> {
    raw(
        history::PALW_HISTORY_FP_ENVELOPE_MAGIC_V1,
        &history::PalwHistoryFpEnvelopeV1 {
            version: if delegate { 2 } else { 1 },
            original_payload: plain(),
            pledge: pledge(),
            original_binding: PalwPublicExecutionBindingHeaderV1::Tir(empty()),
            custody_delegation: delegate.then(|| history::PalwProducerCustodyDelegationV1 {
                version: 1,
                producer: empty(),
                custodian: empty(),
                valid_from_daa: 2,
                valid_until_daa: 14,
                producer_signature: vec![3; SIG],
                custodian_signature: vec![4; SIG],
            }),
        },
    )
}
fn tfp(semantic: bool) -> Vec<u8> {
    raw(
        tir::PALW_TIR_PUBLIC_FP_ENVELOPE_MAGIC_V1,
        &tir::PalwTirPublicFpEnvelopeV1 {
            version: 1,
            declared_rent_sompi: 1,
            original_payload: plain(),
            header: empty(),
            pledge: PalwTirPublicCustodyPledgeV1 {
                version: 1,
                claim: Hash64::default(),
                producer: empty(),
                execution_root: Hash64::default(),
                job_identity: Hash64::default(),
                source_id: Hash64::default(),
                resource_plan_id: Hash64::default(),
                maximum_custodians: 1,
                accept_until_daa: 4,
                material_until_daa: 9,
                signature: vec![5; SIG],
            },
            history_pledge: semantic.then(pledge),
        },
    )
}
fn fpr(inner: Vec<u8>, n: u32, consumer: bool) -> Vec<u8> {
    raw(
        prefix::PREFIX_DEPENDENCY_ENVELOPE_MAGIC_V1,
        &prefix::PalwPrefixDependencyEnvelopeV1 {
            inner,
            exports: (0..n)
                .map(|ordinal| {
                    let mut intent = empty::<prefix::PalwPrefixExportIntentV1>();
                    intent.ordinal = ordinal;
                    prefix::PalwSignedPrefixExportV1 { intent, signature: vec![6; SIG] }
                })
                .collect(),
            consumed: consumer.then(|| prefix::PalwSignedPrefixUseV1 { intent: empty(), signature: vec![7; SIG] }),
        },
    )
}

#[test]
fn original_history_and_tir_pledges_count_each_reopening_and_both_delegation_keys() {
    for (row, n) in [(hfp(false), 3), (hfp(true), 5), (tfp(false), 6), (tfp(true), 10)] {
        let cost = Scheme::MlDsa87.cost().times(n).unwrap();
        assert_eq!(price(&row).unwrap(), cost);
        assert_eq!(price(&answer::palw_fp_answer_envelope_encode_v1(&row, &[2])).unwrap(), cost);
        assert!(price(&row[..row.len() - 1]).is_err());
        assert!(price(&[row.as_slice(), &[0]].concat()).is_err());
        let mut wrong = row.clone();
        wrong[4..6].copy_from_slice(&3u16.to_le_bytes());
        assert!(price(&wrong).is_err());
    }
    for mut body in [hfp(true), tfp(true), fpr(plain(), 1, true)] {
        let at = body.len() - SIG - 4;
        body[at..at + 4].copy_from_slice(&((SIG - 1) as u32).to_le_bytes());
        body.pop();
        assert!(price(&body).is_err());
    }
}

#[test]
fn prefix_use_reserves_selected_export_and_capture_before_combining_with_inputs() {
    assert_eq!(price(&fpr(plain(), 0, true)).unwrap().checks, 4);
    assert_eq!(price(&fpr(plain(), 1, false)).unwrap().checks, 3);
    assert!(price(&fpr(plain(), 0, false)).is_err());
    let inner = answer::palw_fp_answer_envelope_encode_v1(&tfp(true), &[3]);
    let row = fpr(inner.clone(), 2, true); // 10 + 2*2 + 3 = 17
    assert_eq!(price(&row).unwrap().checks, 17);
    assert!(native_static(&carrier(row.clone(), 2)).is_err());
    assert!(price(&fpr(inner, 3, true)).is_err());
    assert!(price(&fpr(row.clone(), 1, false)).is_err());
    assert!(price(&answer::palw_fp_answer_envelope_encode_v1(&row, &[])).is_err());
    let source = carrier(row, 1);
    for _ in 0..2 {
        let mut meter = Block::default();
        for _ in 0..16 {
            meter.reserve_native(&source).unwrap();
        }
        assert!(meter.reserve_native(&source).is_err());
        assert_eq!(meter.used(), Scheme::MlDsa87.cost().times(288).unwrap());
    }
    let mut oversized = fpr(plain(), 1, false);
    let index = 8 + plain().len();
    oversized[index..index + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(price(&oversized).is_err());
}
