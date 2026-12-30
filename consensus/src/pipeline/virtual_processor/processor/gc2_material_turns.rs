//! Reopen the two physical inputs of a funded, otherwise empty turn.
//! An unspent outpoint has the same amount and owner throughout its life.
//! For later spends, reopen the actual debit on the pinned selected path,
//! not the output of a presumed reply or a fee quoted in a journal.
use super::{Hash64, PalwChainStateV2, TransactionOutpoint, UtxoEntry, VirtualStateProcessor, invalid, io};
use crate::pipeline::virtual_processor::processor::palw_historical_state_v1::missing_history_v1;
use crate::{consensus::reader_store_io_error, model::stores::headers::HeaderStoreReader};
use kaspa_consensus_core::{
    mldsa87_primitives::p2pkh_mldsa87_spk,
    palw_native_resource_v1::{NativeDemandLeaseV1, btree_node_envelope_bytes_v1, reserve_native_pending_requests_v1},
};
use kaspa_database::prelude::StoreError;
use std::{collections::BTreeMap, sync::atomic::Ordering};

#[path = "gc2_material_turn_checkpoint.rs"]
mod checkpoint;

type Key = (Hash64, u32);
type At = (Hash64, u64);
type Lease = Option<NativeDemandLeaseV1>;
type Turn = (u64, [Key; 2], Lease);

fn key(point: TransactionOutpoint) -> Key {
    (point.transaction_id, point.index)
}

fn reserve<K, V>() -> io::Result<Lease> {
    reserve_native_pending_requests_v1(btree_node_envelope_bytes_v1::<K, V>() as u64)
        .map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e))
}

struct Input {
    payer: Hash64,
    gross: u64,
    first_daa: u64,
    earliest_left: usize,
    last: u64,
    live: bool,
    next: Option<Key>,
    checkpoint_creation: Option<u64>,
    lease: Lease,
}

impl Input {
    fn matches(&self, coin: &UtxoEntry) -> bool {
        !coin.is_coinbase
            && coin.amount == self.gross
            && coin.block_daa_score <= self.first_daa
            && coin.script_public_key == p2pkh_mldsa87_spk(&self.payer.as_bytes())
    }
}

// Multiple duties can observe the same still-unspent pair. Index only
// unresolved inputs, and read each selected delta at most once.
#[derive(Default)]
struct Pending {
    inputs: BTreeMap<Key, Input>,
    turns: BTreeMap<Hash64, Turn>,
    settled: Option<Key>,
}

impl Pending {
    fn remember(
        &mut self,
        tip: At,
        at: At,
        payer: Hash64,
        points: [TransactionOutpoint; 2],
        amounts: [u64; 2],
        read: &mut impl FnMut(&TransactionOutpoint) -> io::Result<Option<UtxoEntry>>,
    ) -> io::Result<()> {
        if at.1 > tip.1 || at.0 == tip.0 && at.1 != tip.1 {
            return Err(invalid("funded supplier turn exceeds the selected point"));
        }
        let mut unresolved = false;
        for (point, gross) in points.into_iter().zip(amounts) {
            let mut input = Input {
                payer,
                gross,
                first_daa: at.1,
                earliest_left: 1,
                last: at.1,
                live: false,
                next: None,
                checkpoint_creation: None,
                lease: None,
            };
            if let Some(coin) = read(&point)? {
                if !input.matches(&coin) {
                    return Err(invalid("funded supplier turn differs from the selected coin"));
                }
                // When the clocks tie, creation may be after the turn.
                if coin.block_daa_score < at.1 || at == tip {
                    continue;
                }
                input.live = true;
            } else if at == tip {
                return Err(invalid("funded supplier turn lacks its selected input"));
            }
            unresolved = true;
            if let Some(prior) = self.inputs.get_mut(&key(point)) {
                if (prior.payer, prior.gross, prior.live) != (payer, gross, input.live) {
                    return Err(invalid("conflicting supplier observations of one input"));
                }
                prior.last = prior.last.max(at.1);
                // The supplier index is not in selected-chain order. A
                // single representative block cannot settle a DAA tie.
                if at.1 < prior.first_daa {
                    prior.first_daa = at.1;
                    prior.earliest_left = 1;
                } else if at.1 == prior.first_daa {
                    prior.earliest_left =
                        prior.earliest_left.checked_add(1).ok_or_else(|| invalid("supplier turn count overflows"))?;
                }
            } else {
                input.lease = reserve::<Key, Input>()?;
                let row = self.inputs.entry(key(point)).or_insert(input);
                if let Some(held) = &row.lease {
                    held.materialized_v1();
                }
            }
        }
        if unresolved {
            if self.turns.contains_key(&at.0) {
                return Err(invalid("duplicate original supplier turn"));
            }
            let lease = reserve::<Hash64, Turn>()?;
            let row = self.turns.entry(at.0).or_insert((at.1, points.map(key), lease));
            if let Some(held) = &row.2 {
                held.materialized_v1();
            }
        }
        Ok(())
    }

    // The turn sees the post-mergeset UTXOs. Check before undoing this
    // edge, including when a later spend has exactly the same DAA score.
    fn visit(&mut self, at: At) -> io::Result<()> {
        if let Some((daa, keys, _lease)) = self.turns.remove(&at.0) {
            if daa != at.1 {
                return Err(invalid("supplier turn clock differs from the selected block"));
            }
            for key in keys {
                let Some(input) = self.inputs.get_mut(&key) else { continue };
                if !input.live {
                    return Err(invalid("supplier input was already spent at the observed turn"));
                }
                if input.first_daa == daa {
                    input.earliest_left = input.earliest_left.checked_sub(1).ok_or_else(|| invalid("duplicate supplier visit"))?;
                    if input.earliest_left == 0 {
                        self.inputs.remove(&key);
                    }
                }
            }
        }
        Ok(())
    }

    fn rewind(&mut self, daa: u64, removed: bool, point: TransactionOutpoint, coin: UtxoEntry) -> Result<(), StoreError> {
        let key = key(point);
        let Some(input) = self.inputs.get_mut(&key) else { return Ok(()) };
        if !removed || daa < input.last || input.live || !input.matches(&coin) {
            return Err(StoreError::DataInconsistency("supplier observation contradicts the physical UTXO history".into()));
        }
        input.live = true;
        if coin.block_daa_score < input.first_daa {
            // This also proves the gross amount for an older observation
            // below the retained carrier floor. No earlier debit is needed.
            input.next = self.settled.replace(key);
        }
        Ok(())
    }

    // Keep seen entries until the entire pinned delta reconciles, so a
    // duplicate debit or an addition of the same point cannot be ignored.
    fn finish_edge(&mut self) -> io::Result<()> {
        while let Some(key) = self.settled.take() {
            self.settled = self.inputs.remove(&key).ok_or_else(|| invalid("supplier debit index differs"))?.next;
        }
        Ok(())
    }

    fn finish(&self) -> io::Result<()> {
        if !self.inputs.is_empty() {
            return Err(missing_history_v1("funded supplier turn needs its original selected UTXO history"));
        }
        Ok(())
    }
}

pub(super) fn check(
    vp: &VirtualStateProcessor,
    state: &PalwChainStateV2,
    tip: At,
    read: &mut impl FnMut(&TransactionOutpoint) -> io::Result<Option<UtxoEntry>>,
) -> io::Result<()> {
    let mut pending = Pending::default();
    state.visit_gc2_funded_turns_v3(|block, daa, payer, points, gross| {
        if vp.is_consensus_exiting.load(Ordering::Acquire) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        pending.remember(tip, (block, daa), payer, points, gross, read)
    })?;
    if pending.inputs.is_empty() {
        return Ok(());
    }
    let mut floor = vp.carrier_floor_v1()?;
    let mut at = tip;
    let result = (|| {
        loop {
            if vp.is_consensus_exiting.load(Ordering::Acquire) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            pending.visit(at)?;
            if pending.inputs.is_empty() || at.0 == floor.point.0 {
                break;
            }
            let link = floor.accepted_link(vp, at.0)?;
            let parent = link.parent();
            if link.block() != at.0 || parent == at.0 {
                return Err(invalid("supplier debit left the selected path"));
            }
            if let Err(error) = vp.reopen_debits_v3(
                link,
                at.1,
                None,
                &mut pending,
                |p, removed, point, coin| p.rewind(at.1, removed, point, coin),
                Pending::finish_edge,
            ) {
                if checkpoint::missing_delta(&error, at.0)
                    && let Some(older) = checkpoint::reopen(vp, &mut pending, at)?
                {
                    at = older;
                    continue;
                }
                return Err(error);
            }
            at = (parent, vp.headers_store.get_daa_score(parent).map_err(reader_store_io_error)?);
        }
        pending.finish()
    })();
    floor.check(vp)?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(id: u64) -> Hash64 {
        Hash64::from_u64_word(id)
    }

    fn pair() -> [TransactionOutpoint; 2] {
        [TransactionOutpoint::new(h(1), 3), TransactionOutpoint::new(h(2), 7)]
    }

    fn coin(gross: u64, payer: u64, daa: u64) -> UtxoEntry {
        UtxoEntry::new(gross, p2pkh_mldsa87_spk(&h(payer).as_bytes()), daa, false)
    }

    fn spent(daa: u64) -> Pending {
        let mut pending = Pending::default();
        pending.remember((h(40), 40), (h(25), daa), h(3), pair(), [18, 15], &mut |_| Ok(None)).unwrap();
        pending
    }

    #[test]
    fn funded_turn_before_floor_uses_real_selected_coins_and_both_exact_gross_values() {
        let tip = (h(40), 40);
        let early = (h(25), 25);
        let check = |at, reference: Option<UtxoEntry>| {
            let mut pending = Pending::default();
            pending.remember(tip, at, h(3), pair(), [18, 15], &mut |p| {
                Ok(if *p == pair()[0] { Some(coin(18, 3, 20)) } else { reference.clone() })
            })?;
            pending.finish()
        };
        check(early, Some(coin(15, 3, 18))).unwrap();
        let mut subsidy = coin(15, 3, 18);
        subsidy.is_coinbase = true;
        for wrong in [subsidy, coin(14, 3, 18), coin(15, 4, 18), coin(15, 3, 26)] {
            assert_eq!(check(early, Some(wrong)).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
        assert_eq!(check(tip, None).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(check(early, None).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        // Absent in an authoritative tip is a contradiction. An unavailable
        // reader at that very same point must stay retryable.
        let err = Pending::default()
            .remember(tip, tip, h(3), pair(), [18, 15], &mut |_| Err(missing_history_v1("unavailable selected store")))
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
        check(tip, Some(coin(15, 3, 40))).unwrap();
    }

    #[test]
    fn supplier_history_restarts_at_the_selected_tip_and_reopens_spent_legs_once() {
        let [main, reference] = pair();
        let start = || {
            let mut pending = spent(25);
            pending.remember((h(40), 40), (h(20), 20), h(3), pair(), [18, 15], &mut |_| Ok(None)).unwrap();
            assert_eq!(pending.inputs.len(), 2);
            pending
        };
        for removed in [true, false] {
            let mut duplicate = start();
            duplicate.rewind(39, true, main, coin(18, 3, 17)).unwrap();
            assert!(duplicate.rewind(39, removed, main, coin(18, 3, 17)).is_err());
        }
        let mut partial = start();
        partial.rewind(39, true, main, coin(18, 3, 17)).unwrap();
        partial.finish_edge().unwrap();
        partial.rewind(38, true, TransactionOutpoint::new(h(2), 0), coin(15, 3, 17)).unwrap();
        assert_eq!(partial.finish().unwrap_err().kind(), io::ErrorKind::WouldBlock);
        // A retry does not trust a debit from the previous selected generation.
        let mut retry = start();
        retry.rewind(37, true, reference, coin(15, 3, 17)).unwrap();
        retry.finish_edge().unwrap();
        assert_eq!(retry.finish().unwrap_err().kind(), io::ErrorKind::WouldBlock);
        retry.rewind(35, true, main, coin(18, 3, 16)).unwrap();
        retry.finish_edge().unwrap();
        retry.finish().unwrap();
        for (daa, removed, entry) in [
            (38, true, coin(19, 3, 17)),
            (38, true, coin(18, 4, 17)),
            (38, true, coin(18, 3, 21)),
            (38, false, coin(18, 3, 17)),
            (24, true, coin(18, 3, 17)),
        ] {
            assert!(start().rewind(daa, removed, main, entry).is_err());
        }
        assert!(start().remember((h(40), 40), (h(22), 22), h(3), pair(), [18, 16], &mut |_| Ok(None)).is_err());
    }

    #[test]
    fn tied_supplier_turns_reopen_every_earliest_observation_in_either_index_order() {
        let [main, reference] = pair();
        let tip = (h(40), 40);
        for order in [[27, 28, 26, 25], [25, 26, 27, 28]] {
            for live in [false, true] {
                let replay = || {
                    let mut pending = Pending::default();
                    for id in order {
                        pending
                            .remember(tip, (h(id), if id < 27 { 25 } else { 27 }), h(3), pair(), [18, 15], &mut |p| {
                                Ok(live.then(|| if *p == main { coin(18, 3, 25) } else { coin(15, 3, 24) }))
                            })
                            .unwrap();
                    }
                    if !live {
                        pending.rewind(30, true, main, coin(18, 3, 25)).unwrap();
                        pending.rewind(30, true, reference, coin(15, 3, 24)).unwrap();
                        pending.finish_edge().unwrap();
                    }
                    pending.visit((h(28), 27)).unwrap();
                    pending.visit((h(27), 27)).unwrap();
                    pending.visit((h(26), 25)).unwrap();
                    assert_eq!(pending.finish().unwrap_err().kind(), io::ErrorKind::WouldBlock);
                    pending
                };
                // Created between the two turns, after the oldest observation.
                assert!(replay().rewind(25, false, main, coin(18, 3, 25)).is_err());
                let mut retry = replay();
                retry.visit((h(25), 25)).unwrap();
                retry.finish().unwrap();
            }
        }
    }

    #[test]
    fn supplier_turn_checks_tied_creation_and_debit_before_reversing_the_turn_edge() {
        let [main, reference] = pair();
        let mut pending = spent(25);
        assert!(pending.visit((h(25), 25)).is_err());
        let mut pending = spent(25);
        pending.visit((h(26), 25)).unwrap();
        pending.rewind(25, true, main, coin(18, 3, 25)).unwrap();
        pending.rewind(25, true, reference, coin(15, 3, 24)).unwrap();
        pending.finish_edge().unwrap();
        assert_eq!(pending.finish().unwrap_err().kind(), io::ErrorKind::WouldBlock);
        pending.visit((h(25), 25)).unwrap();
        pending.finish().unwrap();
        let mut pending = Pending::default();
        pending
            .remember((h(40), 40), (h(25), 25), h(3), pair(), [18, 15], &mut |p| {
                Ok(Some(if *p == main { coin(18, 3, 25) } else { coin(15, 3, 24) }))
            })
            .unwrap();
        assert!(pending.rewind(25, false, main, coin(18, 3, 25)).is_err());
    }
}
