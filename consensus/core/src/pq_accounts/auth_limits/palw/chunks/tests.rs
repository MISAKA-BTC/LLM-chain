use super::*;
use crate::{
    palw_lifecycle_objects_v2::PalwLifecycleTxPayloadV2,
    palw_state_v2::{PalwBondKeyV2, PalwConsensusObjectV2 as Object, palw_object_chunk_group_id_v1 as group},
    palw_work_slice_v2::PalwExecOriginWitnessV1,
    pq_accounts::auth_limits::BLOCK_MAX,
    tx::TransactionOutpoint,
};
use misaka_palw_kernel::route::KernelRouteObjectV1 as Route;

fn route_object(route: Route) -> Object {
    Object::KernelRouteV1 {
        bytes: route.encode(),
        signer: PalwBondKeyV2(TransactionOutpoint::new(Hash64::from_u64_word(3), 0)),
        signature: vec![9; SIG],
    }
}

fn wire() -> Vec<u8> {
    borsh::to_vec(&route_object(Route::Withdraw { bond: [7; 64] })).unwrap()
}

fn tx(object: Object, nonce: u64) -> Transaction {
    let raw = borsh::to_vec(&PalwLifecycleTxPayloadV2 { version: PALW_LIFECYCLE_TX_VERSION_V2, object }).unwrap();
    Transaction::new(0, vec![], vec![], nonce, SUBNETWORK_ID_PALW_LIFECYCLE, 0, raw)
}

fn part_tx(id: Hash64, index: u8, count: u8, body: &[u8], nonce: u64) -> Transaction {
    tx(Object::ObjectChunk { group: id, index, count, bytes: body.to_vec() }, nonce)
}

fn pending(n: u8, parts: &[(u8, &[u8])]) -> PalwPendingChunksV2 {
    PalwPendingChunksV2 { count: n, opened_daa: 1, parts: parts.iter().map(|&(i, row)| (i, row.to_vec())).collect() }
}

fn active(_: u8, _: &[u8]) -> bool {
    true
}

#[test]
fn opaque_part_prices_only_a_bounded_canonical_envelope() {
    let h = Hash64::from_u64_word(1);
    let full = part_tx(h, WIDTH - 1, WIDTH, &vec![1; BYTES], 0);
    assert_eq!(native_static(&full).unwrap(), Usage::default());
    for bad in [
        part_tx(h, 0, 0, &[1], 0),
        part_tx(h, 1, 1, &[1], 0),
        part_tx(h, 0, WIDTH + 1, &[1], 0),
        part_tx(h, 0, 1, &[], 0),
        part_tx(h, 0, 1, &vec![1; BYTES + 1], 0),
    ] {
        assert!(native_static(&bad).is_err());
    }
    let mut raw = full.payload.clone();
    raw.pop();
    assert!(super::super::price(&raw).is_err());
    raw.extend([0, 0]);
    assert!(super::super::price(&raw).is_err());
}

#[test]
fn ordered_prefix_prices_only_the_last_admitted_part_and_reopens_on_another_parent() {
    let raw = wire();
    let id = group(&raw);
    let cut = raw.len() - SIG - 2;
    let (left, right) = raw.split_at(cut);
    let first = part_tx(id, 1, 2, right, 0);
    let second = part_tx(id, 0, 2, left, 1);
    let retry = part_tx(id, 0, 2, left, 2);
    let mut budget = ChunkBudget::new(Block::default());
    budget.capture(&[first.clone(), second.clone(), retry.clone()]).unwrap();
    assert!(budget.admit(Some(first.id()), None, id, 1, 2, right, active).unwrap());
    assert_eq!(budget.meter.borrow().used(), Usage::default());
    let original = pending(2, &[(1, right)]);
    assert!(!budget.admit(Some(first.id()), Some(&original), id, 1, 2, right, active).unwrap());
    assert!(budget.admit(Some(second.id()), Some(&original), id, 0, 2, left, active).unwrap());
    // A second pass over this candidate uses the same reservation. The
    // next transaction after a refused signature must pay again.
    assert!(budget.admit(Some(second.id()), Some(&original), id, 0, 2, left, active).unwrap());
    assert_eq!(budget.meter.borrow().used(), Scheme::MlDsa87.cost());
    assert!(budget.admit(Some(retry.id()), Some(&original), id, 0, 2, left, active).unwrap());
    assert_eq!(budget.into_meter().used(), Scheme::MlDsa87.cost().times(2).unwrap());

    let mut other = ChunkBudget::new(Block::default());
    other.capture(std::slice::from_ref(&second)).unwrap();
    assert!(other.admit(Some(second.id()), None, id, 0, 2, left, active).unwrap());
    assert!(other.admit(Some(retry.id()), Some(&original), id, 0, 2, left, active).is_err());
    let broken = pending(2, &[(1, &[0])]);
    assert!(!other.admit(Some(second.id()), Some(&broken), id, 0, 2, left, active).unwrap());
    assert_eq!(other.into_meter().used(), Usage::default());
}

#[test]
fn completion_rejects_a_rehashed_short_signature_trailing_bytes_and_unknown_kind() {
    let mut raw = wire();
    assert!(completion(None, group(&raw), 0, 1, &raw, active).unwrap());
    assert!(!completion(None, group(&raw), 0, 1, &raw, |_, _| false).unwrap());
    raw.push(0);
    assert!(completion(None, group(&raw), 0, 1, &raw, active).is_err());
    raw.pop();
    raw.pop();
    let n = raw.len() - (SIG - 1) - 4;
    raw[n..n + 4].copy_from_slice(&((SIG - 1) as u32).to_le_bytes());
    assert!(completion(None, group(&raw), 0, 1, &raw, active).is_err());
    raw[0] = 15;
    assert!(completion(None, group(&raw), 0, 1, &raw, active).is_err());

    let mut unsigned = borsh::to_vec(&Object::ExecOriginRecordedV1 {
        witness: Box::new(PalwExecOriginWitnessV1 { claim: Hash64::from_u64_word(5), header: vec![7; 12] }),
    })
    .unwrap();
    assert!(!completion(None, group(&unsigned), 0, 1, &unsigned, active).unwrap());
    unsigned.pop();
    assert!(completion(None, group(&unsigned), 0, 1, &unsigned, active).is_err());
}

#[test]
fn direct_and_fragmented_native_actions_share_the_exact_header() {
    for route in
        [Route::FundedExecutionV11 { action: 15, body: vec![4; 77] }, Route::StageExecutionV14 { action: 14, body: vec![5; 70] }]
    {
        let object = route_object(route);
        let mut raw = borsh::to_vec(&object).unwrap();
        assert_eq!(native_static(&tx(object, 0)).unwrap(), Scheme::MlDsa87.cost());
        for split in 1..13 {
            let prefix = pending(2, &[(0, &raw[..split])]);
            assert!(
                completion(Some(&prefix), group(&raw), 1, 2, &raw[split..], |tag, header| tag == 110 && header == &raw[5..12])
                    .unwrap()
            );
        }
        raw[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(completion(None, group(&raw), 0, 1, &raw, active).is_err());
    }
}

#[test]
fn last_piece_shares_transaction_and_block_limits_and_never_refunds_a_failed_attempt() {
    let raw = wire();
    let id = group(&raw);
    let first = part_tx(id, 0, 1, &raw, 1);
    let next = part_tx(id, 0, 1, &raw, 2);
    let extra = Scheme::MlDsa87.cost();
    let remaining = |cap: Usage| Usage {
        checks: cap.checks - extra.checks,
        units: cap.units - extra.units,
        auth_bytes: cap.auth_bytes - extra.auth_bytes,
    };
    let mut auth = ChunkBudget::new(Block { used: remaining(BLOCK_MAX), ..Block::default() });
    auth.capture(&[first.clone(), next.clone()]).unwrap();
    auth.carriers.get_mut(&first.id()).unwrap().0 = remaining(TX_MAX);
    assert!(auth.admit(Some(first.id()), None, id, 0, 1, &raw, active).unwrap());
    assert_eq!(auth.meter.borrow().used(), BLOCK_MAX);
    assert!(!auth.admit(Some(next.id()), None, id, 0, 1, &raw, active).unwrap());
    assert!(auth.exceeded());
    for axis in 0..3 {
        let mut auth = ChunkBudget::new(Block::default());
        auth.capture(std::slice::from_ref(&first)).unwrap();
        let mut inputs = remaining(TX_MAX);
        match axis {
            0 => inputs.checks += 1,
            1 => inputs.auth_bytes += 1,
            _ => inputs.units += 1,
        };
        auth.carriers.get_mut(&first.id()).unwrap().0 = inputs;
        assert!(!auth.admit(Some(first.id()), None, id, 0, 1, &raw, active).unwrap());
        assert!(auth.exceeded());
        assert_eq!(auth.meter.borrow().used(), Usage::default());
    }
}

use crate::palw_kernel_route_v1::{
    PALW_KERNEL_ROUTE_TABLE_CHUNK_GROUPS_V1, PalwKernelChunkGroupV1, PalwKernelChunkTargetV1 as Target, PalwKernelChunkV1 as Chunk,
    PalwKernelRouteStateV1, palw_kernel_chunk_group_key_v1, palw_kernel_chunks_v1, palw_kernel_route_policy_v1,
};

fn kernel_tx(chunk: &Chunk, signature: &[u8]) -> Transaction {
    tx(Object::KernelRouteChunkV1 { chunk: Box::new(chunk.clone()), signature: signature.to_vec() }, 0)
}

fn route_state() -> PalwKernelRouteStateV1 {
    PalwKernelRouteStateV1::new(
        palw_kernel_route_policy_v1(Hash64::from_u64_word(1), Hash64::from_u64_word(2)),
        None,
        Default::default(),
    )
}

#[test]
fn opener_target_and_selected_group_must_agree_before_the_second_charge() {
    let proof =
        Route::FileProof { accuser: [1; 64], claim: [4; 64], proof: misaka_palw_kernel::route::ProsecutionV1::Kernel(vec![3; 900]) };
    let inner = route_object(proof);
    let opener = PalwBondKeyV2(TransactionOutpoint::new(Hash64::from_u64_word(3), 0));
    let target = Target::Claim([4; 64]);
    let chunks = palw_kernel_chunks_v1(&inner, opener, target, 1024).unwrap();
    let last = &chunks[1]; // the missing physical part need not have the highest index
    let signature = [3; SIG];
    let carrier = kernel_tx(last, &signature);
    let id = Some(carrier.id());
    let mut meter = Block::default();
    meter.reserve_native(&carrier).unwrap();
    let mut budget = ChunkBudget::new(meter);
    budget.capture(std::slice::from_ref(&carrier)).unwrap();
    let mut state = route_state();
    let admit = |state: &PalwKernelRouteStateV1, part: &Chunk| budget.admit_kernel(id, Some(state), part, &signature, |_| true);
    assert!(admit(&state, last).unwrap());
    assert_eq!(budget.meter.borrow().used(), Scheme::MlDsa87.cost());
    let row = PalwKernelChunkGroupV1 {
        target,
        count: last.count,
        opened_daa: 1,
        expires_daa: 40,
        deposit: 21,
        parts: chunks.iter().filter(|c| c.index != last.index).map(|c| (c.index, c.bytes.clone())).collect(),
    };
    let key = (PALW_KERNEL_ROUTE_TABLE_CHUNK_GROUPS_V1, palw_kernel_chunk_group_key_v1(&opener, &last.group));
    let mut other = row.clone();
    other.target = Target::Claim([5; 64]);
    state.aux.insert(key.clone(), borsh::to_vec(&other).unwrap());
    assert!(admit(&state, last).unwrap());
    assert_eq!(budget.meter.borrow().used(), Scheme::MlDsa87.cost());
    state.aux.insert(key, borsh::to_vec(&row).unwrap());
    let mut changed = last.clone();
    changed.opener = PalwBondKeyV2(TransactionOutpoint::new(Hash64::from_u64_word(8), 1));
    assert!(admit(&state, &changed).is_err());
    assert!(budget.admit_kernel(id, Some(&state), last, &[4; SIG], |_| true).is_err());
    assert!(admit(&state, last).unwrap());
    assert!(admit(&state, last).unwrap());
    assert!(state.chunk_completion_v1(last).is_some());
    assert_eq!(budget.meter.borrow().used(), Scheme::MlDsa87.cost().times(2).unwrap());
    assert_eq!(state.chunk_group_v1(&opener, &last.group), Some(row));

    // A full transaction cannot spend the outer slot again for the
    // assembled signature, even if the block has ample headroom.
    let mut full = ChunkBudget::new(Block::default());
    full.capture(std::slice::from_ref(&carrier)).unwrap();
    full.carriers.get_mut(&carrier.id()).unwrap().0 = TX_MAX;
    assert!(!full.admit_kernel(id, Some(&state), last, &signature, |_| true).unwrap());
    assert!(full.exceeded());
    assert_eq!(full.into_meter().used(), Usage::default());
}

#[test]
fn native_proof_fragments_pay_only_their_own_signature_before_the_prepaid_fold() {
    let seal = [5; 64];
    let actor = [2; 64];
    let bytes = wire();
    for target in [Target::FundedProofV11 { seal, actor }, Target::StageProofV14 { seal, actor }] {
        let mut part = Chunk {
            opener: PalwBondKeyV2(TransactionOutpoint::new(Hash64::from_u64_word(3), 0)),
            group: group(&bytes),
            target,
            index: 0,
            count: 1,
            bytes: bytes.clone(),
        };
        let signature = [8; SIG];
        let carrier = kernel_tx(&part, &signature);
        assert_eq!(native_static(&carrier).unwrap(), Scheme::MlDsa87.cost());
        let mut meter = Block::default();
        meter.reserve_native(&carrier).unwrap();
        let mut budget = ChunkBudget::new(meter);
        budget.capture(std::slice::from_ref(&carrier)).unwrap();
        assert!(
            budget
                .admit_kernel(Some(carrier.id()), Some(&route_state()), &part, &signature, |_| panic!("not a table 41 completion"))
                .unwrap()
        );
        assert_eq!(budget.into_meter().used(), Scheme::MlDsa87.cost());
        assert!(native_static(&kernel_tx(&part, &signature[1..])).is_err());
        part.count = 64;
        part.index = 63;
        part.bytes = vec![1; misaka_palw_kernel::flat_quota11::PROTECTED_FRAGMENT_BYTES_V11 as usize];
        assert!(native_static(&kernel_tx(&part, &signature)).is_ok());
        part.bytes.push(9);
        assert!(native_static(&kernel_tx(&part, &signature)).is_err());
        part.bytes.pop();
        part.count = 65;
        assert!(native_static(&kernel_tx(&part, &signature)).is_err());
        part.target = Target::Claim(actor);
        part.count = 17;
        part.index = 16;
        assert!(native_static(&kernel_tx(&part, &signature)).is_err());
    }
}
