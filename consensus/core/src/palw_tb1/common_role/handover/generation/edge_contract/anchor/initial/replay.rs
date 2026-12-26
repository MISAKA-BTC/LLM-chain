//! A single process-local G1 historical check. No live authority, funding
//! decision, selected state, VSS packet or secret is kept here.
use super::{AcceptedInitial, ConsensusApi, Hash, Hash64, Params};
use std::{io, sync::Mutex};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Capture {
    pub import: u64,
    pub pruning: Hash64,
    pub snapshot: Option<(Hash64, Hash64)>,
    pub tip: Option<(Hash64, Hash64)>,
    pub parent_root: Hash64,
    pub source_root: Hash64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Key {
    params: Hash,
    generation: u64,
    receipt: AcceptedInitial,
    capture: Capture,
}

#[derive(Default)]
pub struct Memo(Mutex<Option<Key>>);

type Reader<'a> = dyn Fn(Hash64, Hash64) -> io::Result<Capture> + 'a;

pub(in super::super) struct Guard<'a> {
    memo: &'a Memo,
    params: &'a Params,
    native: &'a dyn ConsensusApi,
    capture: &'a Reader<'a>,
    pending: &'a mut Option<Key>,
}

impl Memo {
    pub fn project(
        &self,
        params: &Params,
        native: &dyn ConsensusApi,
        tip: Hash64,
        assignment: Hash64,
        capture: &Reader<'_>,
    ) -> io::Result<Option<super::super::Projection>> {
        let mut pending = None;
        let guard = Guard { memo: self, params, native, capture, pending: &mut pending };
        let projection = super::super::from_selected_inner(params, native, tip, assignment, Some(guard))?;
        // Publish only after the full current key and collateral checks. A
        // concurrent replacement simply makes the next unrelated read cold.
        if let Some(key) = pending {
            *self.0.lock().map_err(|_| io::Error::other("G1 replay lock poisoned"))? = Some(key);
        }
        Ok(projection)
    }

    fn verify_pair(
        &self,
        key: Key,
        verify: impl FnOnce() -> io::Result<()>,
        after: impl FnOnce() -> io::Result<Key>,
    ) -> io::Result<()> {
        let hit = *self.0.lock().map_err(|_| io::Error::other("G1 replay lock poisoned"))? == Some(key);
        if !hit {
            verify()?;
        }
        if after()? != key {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    }
}

impl Guard<'_> {
    pub(super) fn verify(self, receipt: AcceptedInitial, verify: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        let params = self.params.consensus_params_id();
        let key = || {
            let generation = self.native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
            let capture = (self.capture)(receipt.selected.recovery_parent, receipt.selected.recovery_block)?;
            if receipt.import_epoch != Some(capture.import) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            Ok(Key { params, generation, receipt, capture })
        };
        let before = key()?;
        self.memo.verify_pair(before, verify, key)?;
        *self.pending = Some(before);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::SelectedInitial;
    use super::*;
    use std::cell::Cell;

    fn key() -> Key {
        let h = Hash64::from_u64_word;
        let selected = SelectedInitial {
            genesis: h(1),
            assignment: h(2),
            generation: 1,
            bootstrap_plan: h(3),
            stable_anchor: h(4),
            recovery_ruleset: Hash::default(),
            first_schedule: h(5),
            policy: h(6),
            reservation: h(7),
            authority: h(8),
            key_commitments: [h(9); 4],
            recovery_block: h(10),
            recovery_parent: h(11),
            recovery_blue: 12,
            recovery_daa: 13,
            state_block: h(14),
            state_blue: 15,
            state_daa: 16,
            state_root: h(17),
        };
        let receipt = AcceptedInitial {
            selected,
            transaction_id: h(18),
            signed_hash: h(19),
            accepting_child: h(20),
            accepting_blue: 21,
            accepting_daa: 22,
            parent_committed_root: h(23),
            recovery_committed_root: h(24),
            import_epoch: Some(25),
        };
        Key {
            params: Hash::default(),
            generation: 26,
            receipt,
            capture: Capture {
                import: 25,
                pruning: h(27),
                snapshot: None,
                tip: Some((h(14), h(17))),
                parent_root: h(28),
                source_root: h(29),
            },
        }
    }

    #[test]
    fn full_match_skips_only_pair_and_rechecks_history_even_on_hit() {
        let k = key();
        let memo = Memo::default();
        let calls = Cell::new(0);
        let load = || {
            calls.set(calls.get() + 1);
            Ok(())
        };
        memo.verify_pair(k, load, || Ok(k)).unwrap();
        assert!(memo.0.lock().unwrap().is_none()); // live checks still outstanding
        *memo.0.lock().unwrap() = Some(k);
        memo.verify_pair(k, load, || Ok(k)).unwrap();
        let mut changed = k;
        changed.capture.import += 1;
        assert_eq!(memo.verify_pair(k, load, || Ok(changed)).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(memo.verify_pair(k, load, || Err(io::ErrorKind::InvalidData.into())).is_err());
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn altered_receipt_view_or_commitment_forces_replay_and_never_swallows_failure() {
        let k = key();
        let memo = Memo(Mutex::new(Some(k)));
        let h = Hash64::from_u64_word(80);
        let mutations: &[fn(&mut Key, Hash64)] = &[
            |v, _| v.generation += 1,
            |v, _| v.capture.import += 1,
            |v, h| v.capture.pruning = h,
            |v, h| v.capture.snapshot = Some((h, h)),
            |v, _| v.capture.tip = None,
            |v, h| v.capture.source_root = h,
            |v, h| v.capture.parent_root = h,
            |v, h| v.receipt.selected.state_block = h,
            |v, h| v.receipt.selected.state_root = h,
            |v, h| v.receipt.selected.assignment = h,
            |v, h| v.receipt.selected.key_commitments[2] = h,
            |v, h| v.receipt.selected.reservation = h,
            |v, h| v.receipt.signed_hash = h,
            |v, h| v.receipt.accepting_child = h,
            |v, h| v.receipt.recovery_committed_root = h,
            |v, h| v.receipt.parent_committed_root = h,
            |v, _| v.receipt.import_epoch = None,
            |v, _| v.params = Hash::from_bytes([1; 32]),
        ];
        for mutate in mutations {
            let mut other = k;
            mutate(&mut other, h);
            let error = memo.verify_pair(other, || Err(io::ErrorKind::InvalidData.into()), || Ok(other)).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            assert!(*memo.0.lock().unwrap() == Some(k));
        }
    }
}
