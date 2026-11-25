use kaspa_consensus_core::{
    Hash64,
    palw_artifact::{PalwArtifactOpeningV1, PalwArtifactOperandV1},
    palw_qf1::{CONTEXT, ROLES, ReadoutMetadata},
    palw_tb1::qf1_work_carrier::{disclosure_payload, work_disclosure},
    palw_tir_class_v1::PalwTirLayoutV1,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};

#[test]
fn publication_preserves_native_work_preimages_and_rejects_oversize_fields() {
    let mut layout = PalwTirLayoutV1 {
        version: 1,
        max_context: CONTEXT,
        checkpoint_interval: 2,
        h_tile: 1,
        commit_tiles: vec![64],
        state_tiles: vec![],
    };
    let metadata = ReadoutMetadata { manifest: Hash64::from_u64_word(17), final_norm: 19, scales: [Hash64::default(); ROLES] };
    let mut opening = PalwArtifactOpeningV1 {
        operand: PalwArtifactOperandV1 { tensor_name: "weight".into(), layer: None, row_start: 0, bytes: vec![7, 8] },
        leaf_index: 0,
        leaf_count: 1,
        path: vec![],
    };
    let job = [13, 257];
    let payload = disclosure_payload(&layout, &metadata, &job, &opening).unwrap();
    let tx = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload);
    let wire = work_disclosure(std::slice::from_ref(&tx)).unwrap();
    assert!(work_disclosure(&[tx.clone(), tx.clone()]).is_err());
    let (len, tail) = wire.split_first_chunk::<4>().unwrap();
    let (encoded_layout, tail) = tail.split_at(u32::from_le_bytes(*len) as usize);
    assert_eq!(borsh::from_slice::<PalwTirLayoutV1>(encoded_layout).unwrap(), layout);
    let (encoded_readout, tail) = tail.split_at(66 + ROLES * 64);
    assert_eq!(encoded_readout, borsh::to_vec(&metadata).unwrap());
    assert_eq!(tail[..8], [13, 0, 0, 0, 1, 1, 0, 0]);
    assert_eq!(borsh::from_slice::<PalwArtifactOpeningV1>(&tail[8..]).unwrap(), opening);
    assert!(disclosure_payload(&layout, &metadata, &vec![0; CONTEXT as usize + 1], &opening).is_err());
    layout.commit_tiles.resize(16384, 1);
    assert!(disclosure_payload(&layout, &metadata, &job, &opening).is_err());
    layout.commit_tiles.clear();
    opening.operand.bytes.resize(1 << 20, 0);
    assert!(disclosure_payload(&layout, &metadata, &job, &opening).is_err());
}
