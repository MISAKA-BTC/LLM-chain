use super::*;
use crate::{
    config::params::MAINNET_PARAMS,
    errors::{consensus::ConsensusResult, pruning::PruningImportResult},
    palw_fast_worker_v1::{PacketDispositionV1, discover, final_gap, packet_disposition, read, read_for_poll, read_for_route},
    pruning::PruningImportSessionStateV1,
};
use std::sync::atomic::{AtomicUsize, Ordering};

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Stable,
    Legacy,
    Silent,
    NoPoint,
    WrongBlock,
    Repeat,
    OuterFailure,
    NewTip,
    NewEpoch,
    NewPublication,
    NewPublicationAndFailure,
}

struct Reader {
    mode: Mode,
    reads: AtomicUsize,
}

impl Reader {
    fn new(mode: Mode) -> Self {
        Self { mode, reads: AtomicUsize::new(0) }
    }

    fn sampled(&self) -> bool {
        self.reads.load(Ordering::SeqCst) != 0
    }
}

impl ConsensusApi for Reader {
    fn palw_producer_read_generation_v1(&self) -> Option<u64> {
        match self.mode {
            Mode::Legacy => None,
            Mode::NewPublication | Mode::NewPublicationAndFailure if self.sampled() => Some(12),
            _ => Some(10),
        }
    }

    fn pruning_import_status(&self) -> PruningImportResult<(PruningImportSessionStateV1, bool)> {
        let epoch = if self.mode == Mode::NewEpoch && self.sampled() { 2 } else { 1 };
        Ok((PruningImportSessionStateV1 { epoch, ..Default::default() }, true))
    }

    fn get_sink(&self) -> Hash64 {
        if self.mode == Mode::NewTip && self.sampled() { h(3) } else { h(2) }
    }

    fn is_consensus_in_transitional_ibd_state(&self) -> bool {
        false
    }

    fn is_chain_ancestor_of(&self, low: Hash64, high: Hash64) -> ConsensusResult<bool> {
        Ok(low == high)
    }

    fn get_selected_parent_hash(&self, hash: Hash64) -> ConsensusResult<Hash64> {
        assert_eq!(hash, h(2));
        Ok(h(1))
    }

    fn palw_tb1_read_schedule_state(
        &self,
        tip: Hash64,
        block: Hash64,
        visit: &mut dyn FnMut(&PalwChainStateV2) -> io::Result<()>,
    ) -> io::Result<()> {
        assert_eq!(tip, h(2));
        self.reads.fetch_add(1, Ordering::SeqCst);
        if self.mode == Mode::Silent {
            return Ok(());
        }
        let mut state = PalwChainStateV2::genesis();
        if self.mode != Mode::NoPoint {
            let block = if self.mode == Mode::WrongBlock { h(99) } else { block };
            state.set_last_point_for_tests(Some(PalwBlockContextV2 { block, daa_score: 1, blue_score: 1, subsidy: 0 }));
        }
        // Deliberately ignore callback errors, including the repeated one.
        let _ = visit(&state);
        if self.mode == Mode::Repeat {
            let _ = visit(&state);
        }
        if matches!(self.mode, Mode::OuterFailure | Mode::NewPublicationAndFailure) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }
}

fn preview(r: &Reader) -> io::Result<PacketDispositionV1> {
    packet_disposition(r, &MAINNET_PARAMS, h(2), 1, h(3), 0, h(4), h(5), &[])
}

#[test]
fn selected_empty_state_is_distinct_from_absent_or_malformed_callback() {
    for mode in [Mode::Stable, Mode::Legacy] {
        let r = Reader::new(mode);
        assert!(discover(&r, h(2), 1).unwrap().is_empty());
        assert!(read(&r, &MAINNET_PARAMS, h(2), 1, h(3)).unwrap().is_none());
        assert_eq!(preview(&r).unwrap(), PacketDispositionV1::Waiting);
    }
    for (mode, kind) in [
        (Mode::Silent, io::ErrorKind::WouldBlock),
        (Mode::NoPoint, io::ErrorKind::WouldBlock),
        (Mode::WrongBlock, io::ErrorKind::InvalidData),
        (Mode::Repeat, io::ErrorKind::InvalidData),
        (Mode::OuterFailure, io::ErrorKind::InvalidData),
    ] {
        let r = Reader::new(mode);
        assert_eq!(discover(&r, h(2), 1).err().unwrap().kind(), kind);
        assert_eq!(read(&r, &MAINNET_PARAMS, h(2), 1, h(3)).err().unwrap().kind(), kind);
        assert_eq!(read_for_poll(&r, &MAINNET_PARAMS, h(2), 1, h(3)).err().unwrap().kind(), kind);
        assert_eq!(read_for_route(&r, &MAINNET_PARAMS, h(2), 1, h(3), 0, 0, h(4)).err().unwrap().kind(), kind);
        assert_eq!(preview(&r).unwrap_err().kind(), kind);
    }
}

#[test]
fn publication_change_discards_empty_lease_set_and_outer_failure() {
    for mode in [Mode::NewTip, Mode::NewEpoch, Mode::NewPublication, Mode::NewPublicationAndFailure] {
        let r = Reader::new(mode);
        assert_eq!(discover(&r, h(2), 1).err().unwrap().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(r.reads.load(Ordering::SeqCst), 1);
        assert_eq!(preview(&Reader::new(mode)).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }
    let r = Reader::new(Mode::Stable);
    assert_eq!(discover(&r, h(2), 9).err().unwrap().kind(), io::ErrorKind::WouldBlock);
    assert!(!r.sampled());
}

#[test]
fn repeated_state_invokes_the_projection_only_once_and_discards_its_value() {
    let mut calls = 0;
    let result = at_tip(&Reader::new(Mode::Repeat), h(2), 1, |_, _| {
        calls += 1;
        Ok(42)
    });
    assert_eq!(calls, 1);
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
    let interrupted = at_tip(&Reader::new(Mode::Stable), h(2), 1, |_, _| Err::<(), _>(io::ErrorKind::Interrupted.into()));
    assert_eq!(interrupted.unwrap_err().kind(), io::ErrorKind::Interrupted);
}

#[test]
fn legacy_final_requires_parent_and_acceptance_on_one_publication() {
    let observe = |r: &Reader| final_gap::legacy_native_final(r, h(2), 1, h(2), h(3), h(4));
    let r = Reader::new(Mode::Stable);
    assert!(observe(&r).unwrap().is_none());
    assert_eq!(r.reads.load(Ordering::SeqCst), 2);
    assert_eq!(observe(&Reader::new(Mode::NewPublication)).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    assert_eq!(observe(&Reader::new(Mode::Repeat)).unwrap_err().kind(), io::ErrorKind::InvalidData);
}
