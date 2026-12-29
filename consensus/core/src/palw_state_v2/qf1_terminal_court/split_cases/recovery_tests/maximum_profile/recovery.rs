//! Use the core archival delta and pruned carriage codecs, not independent
//! expected rows. Network transport, DB promotion and signature checks belong
//! to the integration suite. Only final or interrupted cuts need a full root.
use super::*;
use crate::palw_state_v2::{PalwStateCarriageV2, replay_delta_owned_v1};

fn carriage(state: &PalwChainStateV2, params: &PalwStateParamsV2) -> PalwChainStateV2 {
    let root = state.state_root();
    let raw = pack(PalwStateCarriageV2::from_state(state));
    assert!(borsh::from_slice::<PalwStateCarriageV2>(&raw[..raw.len() - 1]).is_err());
    let read = || borsh::from_slice::<PalwStateCarriageV2>(&raw).unwrap();
    assert!(read().into_state(params, Some(id(9900))).is_err());
    let restored = read().into_state(params, Some(root)).unwrap();
    assert_eq!(restored.state_root(), root);
    assert_eq!(restored.last_point(), state.last_point());
    assert_eq!(restored.kernel_route, state.kernel_route);
    restored
}

pub(super) fn reject_incomplete(state: &PalwChainStateV2, params: &PalwStateParamsV2, claim: Hash64, case: Hash64, i: u32) {
    let root = state.state_root();
    let mut incomplete = state.clone();
    assert!(incomplete.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, piece_key(claim, case, i))).is_some());
    let bytes = pack(PalwStateCarriageV2::from_state(&incomplete));
    if let Ok(decoded) = borsh::from_slice::<PalwStateCarriageV2>(&bytes) {
        assert!(decoded.into_state(params, Some(root)).is_err());
    }
    assert!(state.qf1_split_open(claim));
    assert!(state.qf1_terminal_blocks_award(claim));
}

pub(super) struct Replays {
    origin: PalwChainStateV2,
    archive: Option<PalwChainStateV2>,
    deltas: Vec<Vec<u8>>,
    checkpoint: Option<(usize, PalwChainStateV2)>,
}

impl Replays {
    pub(super) fn start(state: &PalwChainStateV2, params: &PalwStateParamsV2) -> Self {
        let origin = carriage(state, params);
        Self { archive: Some(origin.clone()), origin, deltas: vec![], checkpoint: None }
    }

    pub(super) fn advance(&mut self, params: &PalwStateParamsV2, delta: &PalwStateDeltaV2) {
        let bytes = pack(delta);
        let next: PalwStateDeltaV2 = borsh::from_slice(&bytes).unwrap();
        assert_eq!(&next, delta);
        let archive = self.archive.take().unwrap();
        self.archive = Some(replay_delta_owned_v1(archive, &next, params, false).unwrap());
        self.deltas.push(bytes);
    }

    pub(super) fn reopen(&self, state: &PalwChainStateV2, params: &PalwStateParamsV2) -> PalwChainStateV2 {
        let archived = self.archive.as_ref().unwrap();
        assert_eq!(archived.state_root(), state.state_root());
        assert_eq!(archived.kernel_route, state.kernel_route);
        carriage(archived, params)
    }

    pub(super) fn prune(&mut self, state: &PalwChainStateV2, params: &PalwStateParamsV2) {
        assert!(self.checkpoint.is_none());
        self.checkpoint = Some((self.deltas.len(), carriage(state, params)));
    }

    pub(super) fn finish(&mut self, state: &PalwChainStateV2, params: &PalwStateParamsV2) {
        let (cut, mut pruned) = self.checkpoint.take().unwrap();
        let tail = &self.deltas[cut..];
        assert!(tail.len() > 1);
        let decode = |bytes: &[u8]| borsh::from_slice::<PalwStateDeltaV2>(bytes).unwrap();
        assert!(apply_delta_v2(&pruned, &decode(&tail[1]), params).is_err());
        assert!(apply_delta_v2(&pruned, &decode(&self.deltas[cut - 1]), params).is_err());
        let mut prefix = self.archive.take().unwrap();
        for bytes in tail.iter().rev() {
            prefix = replay_delta_owned_v1(prefix, &decode(bytes), params, true).unwrap();
        }
        assert_eq!(prefix.state_root(), pruned.state_root());
        for bytes in tail {
            pruned = replay_delta_owned_v1(pruned, &decode(bytes), params, false).unwrap();
        }
        assert_eq!(pruned.state_root(), state.state_root());
        assert_eq!(pruned.kernel_route, state.kernel_route);
        // No cursor, payment or clock from the last branch survives a
        // full archival rollback to the original pending supply request.
        for bytes in self.deltas[..cut].iter().rev() {
            prefix = replay_delta_owned_v1(prefix, &decode(bytes), params, true).unwrap();
        }
        assert_eq!(prefix.state_root(), self.origin.state_root());
        assert_eq!(prefix.kernel_route, self.origin.kernel_route);
    }
}
