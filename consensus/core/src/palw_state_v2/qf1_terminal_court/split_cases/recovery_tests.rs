//! Synthetic transport/journal bounds, not an assertion that arbitrary
//! witness bytes establish a computation fault. Only the native judge can.
use super::*;
use crate::palw_qf1::hex64_history::{MAX_LOCAL_FILING_BYTES, PARAM_FRAGMENT_BYTES};
use sha3::Digest as _;

mod maximum_profile;

fn id(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn pack(t: impl borsh::BorshSerialize) -> Vec<u8> {
    borsh::to_vec(&t).unwrap()
}
fn row(key: Vec<u8>, old: Option<Vec<u8>>, new: Option<Vec<u8>>) -> PalwDeltaEntryV2 {
    PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new }
}
fn payment(n: u32) -> MaterialPayment {
    MaterialPayment {
        input: crate::tx::TransactionOutpoint::new(id(10_000 + u64::from(n)), 0),
        transaction: id(20_000 + u64::from(n)),
        payer: id(3),
        fee: 1,
    }
}

fn prefix(raw: &[u8], chunk: usize) -> (PalwChainStateV2, Header) {
    let (claim, original) = (id(1), id(2));
    let policy = SplitFilingPolicy {
        from_daa: 1,
        cases_per_claim: 1,
        witness_bytes: raw.len() as u32,
        chunk_bytes: chunk as u32,
        min_fee_per_part: 1,
    };
    assert!(policy.valid());
    let m = Manifest {
        claim,
        original,
        digest: Manifest::digest(raw),
        bytes: raw.len() as u32,
        parts: raw.len().div_ceil(chunk) as u32,
        relation: Qf1TerminalRelation::TirLane.code(),
        position: 0,
        layer: 0,
        node: 0,
        lane: 0,
        hard_until: 20,
        payer: id(3),
        min_fee: 1,
    };
    let chain = [6; 64];
    let case = m.case(&chain);
    let mut route =
        PalwKernelRouteStateV1::new(crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(id(5), id(6)), None, Default::default());
    let clock = Deadlines {
        accepted: 3,
        notice_until: 10,
        hard_until: 20,
        material_until: 30,
        liability_until: 40,
        evidence_bytes: 1,
        source_body_bytes: 1,
        max_position_tiles: 1,
    };
    let next = m.parts - 1;
    let h = Header {
        manifest: m,
        chain,
        opened: id(100),
        last: id(99 + u64::from(next)),
        opened_daa: 10,
        last_daa: 10,
        next,
        status: OPEN,
        released_daa: 0,
        fees: u128::from(next) * 2,
    };
    for (k, v) in [
        (key(b'R', &claim.as_bytes()), pack((original, 21u64))),
        (public_key(CLOCKS, claim), pack(clock)),
        (public_key(SPLIT_FILING_CONTRACT, claim), pack(policy)),
        (public_key(COUNTS, claim), pack((1u32, 1u32))),
        (case_key(CASE, claim, case), pack(&h)),
    ] {
        route.aux.insert((TABLE, k), v);
    }
    for (index, bytes) in raw.chunks(chunk).take(next as usize).enumerate() {
        let i = index as u32;
        let mut part = pack((id(100 + u64::from(i)), 10u64, payment(2 * i), payment(2 * i + 1)));
        part.extend_from_slice(bytes);
        route.aux.insert((TABLE, piece_key(claim, case, i)), part);
    }
    validate_snapshot(&route).unwrap();
    let mut state = PalwChainStateV2::genesis();
    state.kernel_route = Some(route);
    (state, h)
}

fn last_delta(h: &Header, raw: &[u8], offset: usize) -> (PalwStateDeltaV2, Header) {
    let bytes = &raw[offset..];
    let claim = h.manifest.claim;
    let case = h.manifest.case(&h.chain);
    let block = id(100 + u64::from(h.next));
    let point = PalwBlockContextV2 { block, daa_score: 20, blue_score: 20, subsidy: 0 };
    let paid = payment(2 * h.next);
    let mut part = pack((block, point.daa_score, paid, payment(2 * h.next + 1)));
    part.extend_from_slice(bytes);
    let done = Header { last: block, last_daa: 20, next: h.next + 1, status: REFUTED, fees: h.fees + 2, ..h.clone() };
    let receipt = Qf1RefutationReceipt {
        case: block,
        decision: block,
        verdict_marker: h.manifest.verdict(&h.chain, block),
        filing: Qf1FilingSource { transaction: paid.transaction, funding: Some((paid.input, paid.payer)) },
    };
    let evidence = Hash64::from_bytes(h.manifest.evidence_hasher().chain_update(raw).finalize().into());
    let (filing, submitted) = crate::palw_state_v2::bmr1::qf1::split_filing_keys(claim, evidence, paid.payer);
    let entries = vec![
        row(filing, None, Some(pack((evidence, block, point.daa_score)))),
        row(submitted, None, Some(pack(true))),
        row(piece_key(claim, case, h.next), None, Some(part)),
        row(case_key(CASE, claim, case), Some(pack(h)), Some(pack(&done))),
        row(public_key(COUNTS, claim), Some(pack((1u32, 1u32))), Some(pack((1u32, 0u32)))),
        row(key(b'F', &claim.as_bytes()), None, Some(pack(receipt))),
        row(key(b'O', &claim.as_bytes()), None, Some(pack(CourtStatus { pending: 0, refuted: true }))),
    ];
    (PalwStateDeltaV2 { point, entries }, done)
}

#[test]
fn maximum_split_prefix_reopens_only_on_its_paid_branch() {
    let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, id(1), 4, 1000, 100, 1000, 0).unwrap();
    let mut raw = vec![0u8; MAX_LOCAL_FILING_BYTES];
    raw[..8].copy_from_slice(b"PALWHCW1");
    // Deterministic non-repeating payload, with no compressed-size credit.
    let mut n = 0x123456789abcdeffu64;
    for b in &mut raw[20..] {
        n ^= n << 13;
        n ^= n >> 7;
        n ^= n << 17;
        *b = n as u8;
    }
    let (parent, h) = prefix(&raw, PARAM_FRAGMENT_BYTES);
    let m = h.manifest;
    let case = m.case(&h.chain);
    let offset = h.next as usize * PARAM_FRAGMENT_BYTES;
    assert!(parent.qf1_split_prefix_matches(&m, case, &raw[..offset]).unwrap());
    let (delta, _) = last_delta(&h, &raw, offset);
    let child = apply_delta_v2(&parent, &delta, &params).unwrap();
    validate_snapshot(child.kernel_route.as_ref().unwrap()).unwrap();
    assert!(child.qf1_split_next(m.claim, case).is_err());
    assert!(!child.qf1_split_open(m.claim));
    assert!(apply_delta_v2(&child, &delta, &params).is_err());
    let mut restored = revert_delta_v2(&child, &delta, &params).unwrap();
    validate_snapshot(restored.kernel_route.as_ref().unwrap()).unwrap();
    assert_eq!(restored.kernel_route, parent.kernel_route);
    assert!(restored.qf1_split_open(m.claim));
    assert_eq!(apply_delta_v2(&restored, &delta, &params).unwrap(), child);
    for i in 0..delta.entries.len() {
        let mut incomplete = delta.clone();
        incomplete.entries.remove(i);
        assert!(restore::check_delta(&parent, &incomplete, false).is_err());
        assert!(restore::check_delta(&child, &incomplete, true).is_err());
    }
    let mut sibling = delta.clone();
    sibling.point.block = id(98765);
    assert!(restore::check_delta(&parent, &sibling, false).is_err());
    assert!(restore::check_delta(&child, &sibling, true).is_err());
    let mut wrong = delta.clone();
    let PalwDeltaEntryV2::KernelRouteRow { new: Some(last), .. } = &mut wrong.entries[2] else { panic!() };
    *last.last_mut().unwrap() ^= 1;
    assert!(restore::check_delta(&parent, &wrong, false).is_err());
    let route = restored.kernel_route.as_mut().unwrap();
    let part = route.aux.get_mut(&(TABLE, piece_key(m.claim, case, 0))).unwrap();
    *part.last_mut().unwrap() ^= 1;
    assert!(!restored.qf1_split_prefix_matches(&m, case, &raw[..offset]).unwrap());
    assert!(restore::check_delta(&restored, &delta, false).is_err());
}

#[test]
fn split_compaction_undo_reopens_exact_stream_and_both_fee_sources() {
    let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, id(1), 4, 1000, 100, 1000, 0).unwrap();
    let raw = [b"PALWHCW1".as_slice(), &[0; 12], &[5; 11]].concat();
    let (parent, h) = prefix(&raw, 7);
    let (delta, done) = last_delta(&h, &raw, h.next as usize * 7);
    let child = apply_delta_v2(&parent, &delta, &params).unwrap();
    let claim = h.manifest.claim;
    let case = h.manifest.case(&h.chain);
    let compact = Header { released_daa: 31, ..done.clone() };
    let mut entries = Vec::new();
    for i in 0..done.next {
        let k = piece_key(claim, case, i);
        let raw = &child.kernel_route.as_ref().unwrap().aux[&(TABLE, k.clone())];
        entries.push(row(k, Some(raw.clone()), None));
    }
    entries.push(row(case_key(CASE, claim, case), Some(pack(&done)), Some(pack(&compact))));
    let release =
        PalwStateDeltaV2 { point: PalwBlockContextV2 { block: id(901), daa_score: 31, blue_score: 40, subsidy: 0 }, entries };
    let released = apply_delta_v2(&child, &release, &params).unwrap();
    validate_snapshot(released.kernel_route.as_ref().unwrap()).unwrap();
    assert_eq!(revert_delta_v2(&released, &release, &params).unwrap(), child);
    let mut detached = released.clone();
    let PalwDeltaEntryV2::KernelRouteRow { key: payment_key, .. } = &delta.entries[1] else { panic!() };
    detached.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, payment_key.clone()));
    assert!(validate_snapshot(detached.kernel_route.as_ref().unwrap()).is_err());
    assert!(restore::check_delta(&detached, &release, true).is_err());
    let mut reordered = release.clone();
    reordered.entries.swap(0, 1);
    assert!(restore::check_delta(&released, &reordered, true).is_err());
    let mut corrupt = release;
    let PalwDeltaEntryV2::KernelRouteRow { old: Some(first), .. } = &mut corrupt.entries[0] else { panic!() };
    let (meta, _) = first.split_at_mut(PART_META);
    let (block, daa, paid, mut reference): Payment = borsh::from_slice(meta).unwrap();
    reference.input = paid.input;
    meta.copy_from_slice(&pack((block, daa, paid, reference)));
    assert!(restore::check_delta(&released, &corrupt, true).is_err());
}

#[test]
fn split_expiry_cannot_close_an_unresolved_case_on_the_last_legal_turn() {
    let raw = [b"PALWHCW1".as_slice(), &[0; 12], &[5; 11]].concat();
    let (state, h) = prefix(&raw, 7);
    let claim = h.manifest.claim;
    let case = h.manifest.case(&h.chain);
    let closed = Header { status: ABANDONED, ..h.clone() };
    let mut expiry = PalwStateDeltaV2 {
        point: PalwBlockContextV2 { block: id(861), daa_score: 20, blue_score: 40, subsidy: 0 },
        entries: vec![
            row(case_key(CASE, claim, case), Some(pack(h)), Some(pack(closed))),
            row(public_key(COUNTS, claim), Some(pack((1u32, 1u32))), Some(pack((1u32, 0u32)))),
        ],
    };
    assert!(restore::check_delta(&state, &expiry, false).is_err());
    expiry.point.daa_score += 1;
    restore::check_delta(&state, &expiry, false).unwrap();
    expiry.entries.pop();
    assert!(restore::check_delta(&state, &expiry, false).is_err());
}
