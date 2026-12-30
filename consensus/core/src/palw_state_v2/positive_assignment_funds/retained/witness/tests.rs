use super::*;
use crate::palw_positive_court_v2::coordinator::native_body::{MAX_OPAQUE_BYTES_V2, PositiveNativeBodyV2, PositiveNativeOperationV2};
use misaka_palw_positive_contract::{
    identity::principal,
    record::{RecordHeader, encode_record},
    rows::WitnessRow,
};

fn fixture() -> (MinerResultCommit, WitnessRow, Vec<u8>) {
    let (_, rooted, _, _, mut row, _) = crate::palw_positive_rows_v2::tests::signed_bundle();
    let r = rooted.result;
    let header = RecordHeader {
        version: 2,
        revision: 1,
        result: r.id(),
        artifact: r.artifact,
        full_logits_trace_root: Digest([12; 64]),
        step_leaf_count: 4,
        step_merkle_root: Digest([13; 64]),
        committed_execution_root: row.witness.execution_record,
    };
    let record = encode_record(header, &vec![17; r.decode as usize], r.decode, MAX_OPAQUE_BYTES_V2).unwrap();
    let decoded = ExecutionRecord::decode(&record, MAX_OPAQUE_BYTES_V2, r.decode).unwrap();
    [row.record_header, row.generated_tokens] =
        assigned_witness_record_materials_v2(&decoded.header(), decoded.generated_bytes(), r.id(), r.decode, row.origin).unwrap();
    (r, row, record)
}

fn insert(aux: &mut PositiveAuxRowsV2, w: &WitnessRow) {
    let row = NativeRowValue::new(NativeRowBody::Witness(w.clone())).unwrap();
    aux.insert((KERNEL_AUX_TABLE, row.body.key().encode()), row.encode().unwrap());
}

fn body(w: &WitnessRow, record: &[u8]) -> Vec<u8> {
    borsh::to_vec(&PositiveNativeBodyV2 {
        version: 2,
        revision: 1,
        operation: PositiveNativeOperationV2::WitnessCommit {
            witness: w.witness.clone(),
            panel_signature: w.panel_signature,
            record: record.to_vec(),
        },
    })
    .unwrap()
}

#[test]
fn retained_witness_binds_both_materials_and_exact_selected_signature_before_advancing() {
    let (r, w, record) = fixture();
    let mut aux = PositiveAuxRowsV2::new();
    let literal = body(&w, &record);
    let mut replay = Openings::new(1);
    let mut work = u64::MAX;
    let mut read = |rows: &PositiveAuxRowsV2, bytes: &[u8], at| replay.observe(rows, &r, at, bytes, MAX_OPAQUE_BYTES_V2, &mut work);
    assert!(read(&aux, &literal, w.origin).is_err());
    let mut bad = w.clone();
    bad.generated_tokens.digest.0[0] ^= 1;
    insert(&mut aux, &bad);
    assert!(read(&aux, &literal, w.origin).is_err());
    bad = w.clone();
    bad.record_header.origin.accepted_tx_ordinal += 1;
    insert(&mut aux, &bad);
    assert!(read(&aux, &literal, w.origin).is_err());
    insert(&mut aux, &w);
    bad = w.clone();
    bad.panel_signature[0] ^= 1;
    assert!(read(&aux, &body(&bad, &record), w.origin).is_err());
    let mut changed = literal.clone();
    *changed.last_mut().unwrap() ^= 1;
    assert!(read(&aux, &changed, w.origin).is_err());
    assert!(read(&aux, &literal[..literal.len() - 1], w.origin).is_err());
    let mut extra = literal.clone();
    extra.push(0);
    assert!(read(&aux, &extra, w.origin).is_err());
    let mut other = w.origin;
    other.accepted_tx_ordinal += 1;
    assert!(read(&aux, &literal, other).is_err());
    read(&aux, &literal, w.origin).unwrap();
    assert!(read(&aux, &literal, w.origin).is_err());
    replay.finish().unwrap();

    let limit = record.len() as u64;
    let mut other_result = r.clone();
    other_result.output.0[0] ^= 1;
    let mut fresh = Openings::new(1);
    assert!(fresh.observe(&aux, &other_result, w.origin, &literal, limit, &mut work).is_err());
    assert!(fresh.observe(&aux, &r, w.origin, &literal, limit - 1, &mut work).is_err());
    fresh.observe(&aux, &r, w.origin, &literal, limit, &mut work).unwrap();
    fresh.finish().unwrap();
}

#[test]
fn retained_attempts_span_prover_changes_and_share_the_original_work_budget() {
    let (r, first, record) = fixture();
    let mut aux = PositiveAuxRowsV2::new();
    insert(&mut aux, &first);
    // This comparison uses the already authenticated row. Signature and
    // tenure validation remain in the positive row restoration tests.
    let mut second = first.clone();
    second.origin = super::super::tests::event(9).origin;
    second.generated_tokens.origin = second.origin;
    second.record_header.origin = second.origin;
    second.witness.attempt = 1;
    second.panel_key = [37; PUBKEY_BYTES];
    second.witness.author = principal(&second.panel_key);
    second.panel_signature[0] ^= 1;
    insert(&mut aux, &second);
    let run = |mut work: u64| {
        let mut steps = Openings::new(2);
        let mut observe = |steps: &mut Openings, w: &WitnessRow| {
            steps.observe(&aux, &r, w.origin, &body(w, &record), MAX_OPAQUE_BYTES_V2, &mut work)
        };
        assert!(observe(&mut steps, &second).is_err());
        observe(&mut steps, &first)?;
        assert!(steps.finish().is_err());
        observe(&mut steps, &second)?;
        steps.finish()?;
        Ok::<_, io::Error>(work)
    };
    let used = u64::MAX - run(u64::MAX).unwrap();
    assert_eq!(run(used).unwrap(), 0);
    assert_eq!(run(used - 1).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    assert!(Openings::new(0).finish().is_ok());
}
