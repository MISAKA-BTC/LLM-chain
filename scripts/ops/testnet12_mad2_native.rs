//! Shared offline native checks for ordinary Testnet12 captures.
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    header::Header,
    palw_mode_v2::PalwConsensusMode,
    palw_native_resource_v1::NativeRetainedV1,
    palw_state_v2::{PalwChainStateV2 as State, PalwStateCarriageV2 as Car, PalwStateV2Error},
};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub(super) fn check(data: &[u8], pin: &str) {
    assert_eq!(format!("{:x}", Sha256::digest(data)), pin);
}

pub(super) fn cold(p: &Params, bytes: &[u8], root: Hash64) -> State {
    let PalwConsensusMode::ConsensusV2(b) = &p.palw_consensus_mode else { panic!() };
    let car: Car = borsh::from_slice(bytes).unwrap();
    let d = car.last_point.unwrap().daa_score;
    let point = car.last_point.unwrap().block;
    let state = NativeRetainedV1::retain_existing_v1(car)
        .unwrap()
        .try_restore_checked_v1(
            point,
            &b.state,
            Some(root),
            p.palw_uncertified_weightless.is_some_and(|f| f.is_active(d)),
            p.palw_canonical_work_daa(),
            |state| state.check_gc2_configured_state(p).map_err(|e| PalwStateV2Error::CarriageInconsistent(e.to_string())),
        )
        .unwrap()
        .into_unreserved_legacy_v1()
        .unwrap();
    assert_eq!(state.state_root(), root);
    assert_eq!(encode(&state).as_slice(), bytes);
    state
}

pub(super) fn encode(s: &State) -> Vec<u8> {
    borsh::to_vec(&Car::from_state(s)).unwrap()
}
pub(super) fn native_header(value: &Value) -> Header {
    let rpc: kaspa_rpc_core::RpcHeader = serde_json::from_value(value.clone()).unwrap();
    let expected = rpc.hash;
    let header: Header = rpc.try_into().unwrap();
    assert_eq!(header.hash, expected);
    header
}
