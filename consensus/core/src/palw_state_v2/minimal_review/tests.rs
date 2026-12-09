//! Negative restore tests do not mint a native issuer or install a fake committee.
use super::*;
fn h(n:u64)->Hash64{Hash64::from_u64_word(n)}
fn empty_route()->PalwKernelRouteStateV1 {
    PalwKernelRouteStateV1::new(crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(h(41),h(42)),None,Default::default())
}
#[test]
fn an_advertised_dual_receipt_without_native_sources_never_restores_as_approval(){
    let mut state=PalwChainStateV2::genesis();let mut route=empty_route();
    let accepted=PalwBlockContextV2{block:h(2),blue_score:2,daa_score:2,subsidy:0};
    let row=ApprovalRecord {lease:h(3),clock_ms:100,receipt:MinimalProvisionalApprovalV1 {
        version:VERSION,network:h(4),registration_id:h(5),model:h(6),
        work:crate::palw_canonical_ccu_v1::WorkAccountingBindingV1{model_version:h(7),meter:h(8),work_profile:h(9),facts:h(10),ccu:1,job_max:2},
        profile:h(11),original_admission:h(12),claim:h(13),original_block:h(14),work_key:h(15),execution_contract:h(16),
        four_roots:[h(17);4],result_commitment:h(13),operators:[h(18),h(19),h(20)],allocations:[h(21),h(22)],
        approval_ids:[h(23),h(24)],accepted}};
    let bytes=borsh::to_vec(&row).unwrap();let k=key(APPROVED,row.receipt.claim);
    let mut reader=NativeWireReaderV1::new(bytes.as_slice(),bytes.len() as u64);
    scan_row(&k,&mut reader).unwrap();assert_eq!(reader.remaining(),0);
    route.aux.insert((TABLE,k),bytes);state.kernel_route=Some(route);state.last_point=Some(accepted);
    assert!(state.verified_minimal_approval(row.receipt.claim).is_err());
    assert!(validate_restored_state(&state).is_err());
}
#[test]
fn unknown_and_legacy_receipt_rows_cannot_be_imported_as_native_state(){
    for k in [[LEGACY_PREFIX,h(1).as_byte_slice()].concat(),[PREFIX,b"fabricated/",h(1).as_byte_slice()].concat()] {
        let mut state=PalwChainStateV2::genesis();let mut route=empty_route();
        route.aux.insert((TABLE,k),vec![0]);state.kernel_route=Some(route);
        assert!(validate_restored_state(&state).is_err());
    }
}
