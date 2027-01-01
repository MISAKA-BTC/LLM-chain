//! Audit the terminal queue through the first retained filing or earlier failure. Each
//! selected edge is consumed once, including quiet blocks and unrelated
//! credits to the same payee. No state or accounting is published here.
use super::super::payout_restore::PayoutAdditions;
use super::super::super::palw_historical_state_v1::{missing_history_v1, walk_error};
use super::{Hash64, NativeChainStateV1, VirtualStateProcessor, check_history_header_v1, invalid, reader_store_io_error};
use crate::{model::stores::headers::HeaderStoreReader, processes::palw_state_walk::PalwStateWalkError};
use kaspa_consensus_core::palw_state_v2::{
    CourtPaymentAuditV3, CourtPointV3, PalwBlockContextV2, PalwDeltaEntryV2, PalwStateDeltaV2, PalwStateParamsV2,
};
use kaspa_consensus_core::{
    block::Block,
    palw_state_v2::PalwChainStateV2,
    tx::{Transaction, TransactionOutpoint, UtxoEntry},
    utxo::utxo_diff::UtxoDiff,
};
use kaspa_database::{
    prelude::{DbKey, StoreError},
    registry::DatabaseStorePrefixes,
};
use std::io;

fn first_debit(transactions: &[Transaction], order: u32, id: Hash64) -> io::Result<(&Transaction, TransactionOutpoint)> {
    // The caller rehashes this exact transaction when binding the
    // ordinary input. A cached id alone cannot retire either input.
    let tx = transactions
        .get(order as usize)
        .filter(|tx| order != 0 && tx.id() == id)
        .ok_or_else(|| invalid("Court First differs from its original contributor"))?;
    let [deposit, fee] = tx.inputs.as_slice() else {
        return Err(invalid("Court First lost one of its funding inputs"));
    };
    if deposit.previous_outpoint == fee.previous_outpoint {
        return Err(invalid("Court First reused its dedicated input for fees"));
    }
    Ok((tx, deposit.previous_outpoint))
}

fn missing_row(error: &io::Error, source: Hash64, tag: DatabaseStorePrefixes) -> bool {
    error.kind() == io::ErrorKind::WouldBlock
        && matches!(error.get_ref().and_then(|e| e.downcast_ref::<StoreError>()),
            Some(StoreError::KeyNotFound(key)) if key.as_ref() == DbKey::new(&[tag as u8], source).as_ref())
}

// A supplier payment is never optional. Its header must remain available
// to the selected walk, even when another native owner has the exact bytes.
fn supplier_body<T>(source: Hash64, read: io::Result<T>, retained: impl FnOnce(Hash64) -> io::Result<Option<T>>) -> io::Result<T> {
    match read {
        Err(error) if missing_row(&error, source, DatabaseStorePrefixes::BlockTransactions) => retained(source)?.ok_or(error),
        other => other,
    }
}

// A contributor at or before bootstrap may have been pruned. Only
// absence of its exact header/body is optional. An unrelated missing
// key or a temporary read failure must still defer the whole audit.
fn contributor<T>(
    source: Hash64,
    archived: bool,
    read: io::Result<T>,
    retained: impl FnOnce(Hash64) -> io::Result<Option<T>>,
) -> io::Result<Option<T>> {
    match read {
        Err(error)
            if [
                DatabaseStorePrefixes::Headers,
                DatabaseStorePrefixes::CompressedHeaders,
                DatabaseStorePrefixes::BlockTransactions,
            ]
            .into_iter()
            .any(|tag| missing_row(&error, source, tag)) =>
        {
            // A selected Original or EXEC may still own this exact
            // contributor. Its bounded decoder verifies the header,
            // transaction IDs and body against the requested hash.
            match retained(source)? {
                Some(body) => Ok(Some(body)),
                None if archived => Ok(None),
                None => Err(error),
            }
        }
        other => other.map(Some),
    }
}

pub(super) fn check_retired(
    point: TransactionOutpoint,
    diff: Option<&UtxoDiff>,
    selected: impl FnOnce(&TransactionOutpoint) -> io::Result<Option<UtxoEntry>>,
) -> io::Result<()> {
    // Reverse the installed virtual diff through the same reader as
    // other custody checks. A virtual removal cannot hide a selected
    // coin, and a virtual addition cannot restore a retired output.
    if selected(&point)?.is_some() || diff.is_some_and(|d| d.add.contains_key(&point)) {
        return Err(invalid("retired Court funding reappeared in selected or virtual UTXOs"));
    }
    Ok(())
}

impl VirtualStateProcessor {
    pub(in super::super) fn restored_supplier_body(&self, state: &PalwChainStateV2, source: Hash64) -> io::Result<Block> {
        supplier_body(source, self.restored_body_v1(source), |id| {
            let tip = state.last_point().ok_or_else(|| invalid("missing selected supplier point"))?;
            if !state.minimal_supplier_custody_active(&self.native_redemption_params_v33, tip.block)?
                || id == tip.block && state.minimal_supplier_reply_at_tip(id)?.is_none()
            {
                return Ok(None);
            }
            state.qf1_retained_source_body(id)
        })
    }

    // A retained body is only an alternate source for the same bytes.
    // The selected acceptance, debit and payout checks remain mandatory.
    pub(super) fn restored_court_body_v3(&self, state: &PalwChainStateV2, source: Hash64) -> io::Result<Block> {
        contributor(source, false, self.restored_body_v1(source), |id| state.qf1_retained_source_body(id))?
            .ok_or_else(|| missing_history_v1("Court payment lacks its required contributor"))
    }

    // A released material charge below the history floor may have lost
    // its body. Only a missing key for this exact block is optional.
    pub(super) fn archived_court_body_v3(&self, state: &PalwChainStateV2, source: Hash64) -> io::Result<Option<Block>> {
        if self.is_consensus_exiting.load(std::sync::atomic::Ordering::Acquire) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        contributor(source, true, self.restored_body_v1(source), |id| state.qf1_retained_source_body(id))
    }

    pub(in super::super) fn check_gc2_retired_court_coins_v3(
        &self,
        state: &PalwChainStateV2,
        diff: Option<&UtxoDiff>,
        selected: impl Fn(&TransactionOutpoint) -> io::Result<Option<UtxoEntry>>,
    ) -> io::Result<()> {
        let Some(manifest) = state.gc2_protocol_manifest()? else { return Ok(()) };
        // Physical retention pins the adopted predecessor, not the moving
        // serving snapshot. Every new First has a post-activation source.
        // The separate acceptance replay verifies the actual UTXO value.
        let retired = |point| {
            if self.is_consensus_exiting.load(std::sync::atomic::Ordering::Acquire) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            check_retired(point, diff, &selected)
        };
        // The material tip was opened against the selected pre-spend
        // state. Only earlier payments have a selected accepting child.
        state.check_gc2_retired_material_inputs_v3(&retired)?;
        let mut cached: Option<Block> = None;
        state.visit_gc2_court_retired_with_debits_v3(
            |event, first, (source, daa, order, id)| {
                if self.is_consensus_exiting.load(std::sync::atomic::Ordering::Acquire) {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                let archived = daa <= manifest.bootstrap.daa_score;
                if cached.as_ref().is_none_or(|b| b.hash() != source) {
                    cached = contributor(source, archived, self.restored_body_v1(source), |id| state.qf1_retained_source_body(id))?;
                    if cached.is_none() {
                        return Ok(None);
                    }
                }
                let body =
                    cached.as_ref().filter(|b| b.header.daa_score == daa).ok_or_else(|| invalid("Court contributor clock changed"))?;
                if !first {
                    let tx = body
                        .transactions
                        .get(order as usize)
                        .filter(|_| order != 0)
                        .ok_or_else(|| invalid("Court ordinary contributor position missing"))?;
                    return event.retained_contributor_input(source, daa, tx).map(Some);
                }
                let (tx, point) = first_debit(&body.transactions, order, id)?;
                if archived {
                    // Outside ordinary edge replay, the signed First can
                    // still bind its original amount and dedicated owner.
                    // No fee or spent status is inferred from a signature.
                    event.check_signed_first(source, daa, tx)?;
                }
                // This body also discloses the spent ordinary coin, even
                // for an abandoned First without a paid ruling. Resolve
                // its committed source separately from the service input.
                // Neither absence establishes a fee amount.
                retired(event.retained_ordinary_input(tx)?)?;
                Ok(Some(point))
            },
            &retired,
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Anchor {
    original: CourtPointV3,
    blue: u64,
}

impl Anchor {
    fn reached(self, parent: &PalwBlockContextV2, clock: impl FnOnce() -> io::Result<Option<u64>>) -> io::Result<bool> {
        if !reaches((self.blue, self.original.block), parent.blue_score, parent.block)? {
            return Ok(false);
        }
        let elapsed = clock()?.ok_or_else(|| missing_history_v1("missing Court payment boundary clock"))?;
        if (parent.daa_score, elapsed) != (self.original.daa, self.original.ms) {
            return Err(invalid("Court Original differs from committed payment boundary"));
        }
        Ok(true)
    }
}

#[derive(Default)]
pub(super) struct Span {
    first: Option<(u64, Hash64)>,
    anchor: Option<Anchor>,
    funded: Option<CourtPaymentAuditV3>,
}

impl Span {
    pub(super) fn anchor(&mut self, original: CourtPointV3, blue: u64) -> io::Result<bool> {
        if let Some(known) = self.anchor {
            if (known.original, known.blue) != (original, blue) {
                return Err(invalid("conflicting Court payment boundary"));
            }
            return Ok(false);
        }
        self.anchor = Some(Anchor { original, blue });
        Ok(true)
    }

    // Earlier deposits can still own a queued payment. Check every
    // retained drain, but never seed a source or a paid amount at the
    // checkpoint. A second claim on this floor must keep this setting.
    pub(super) fn funded_boundary(&mut self, point: CourtPointV3) -> io::Result<&mut CourtPaymentAuditV3> {
        if self.anchor.is_none_or(|at| at.original != point) {
            return Err(invalid("Court deposits lack a matching payment boundary"));
        }
        Ok(self.funded.get_or_insert_with(CourtPaymentAuditV3::after_funded_checkpoint))
    }

    pub(super) fn include(&mut self, blue: u64, block: Hash64) -> io::Result<()> {
        match self.first {
            Some((score, at)) if score == blue && at != block => {
                return Err(invalid("two Court payment cuts on competing branches"));
            }
            Some((score, _)) if score <= blue => {}
            _ => self.first = Some((blue, block)),
        }
        Ok(())
    }

    pub(super) fn open<'a>(self, vp: &'a VirtualStateProcessor, tip: &'a NativeChainStateV1) -> Cursor<'a> {
        Cursor { vp, tip, first: self.first, anchor: self.anchor, funded: self.funded, current: None }
    }
}

pub(super) struct Cursor<'a> {
    vp: &'a VirtualStateProcessor,
    tip: &'a NativeChainStateV1,
    first: Option<(u64, Hash64)>,
    anchor: Option<Anchor>,
    funded: Option<CourtPaymentAuditV3>,
    current: Option<NativeChainStateV1>,
}

fn reaches(first: (u64, Hash64), blue: u64, child: Hash64) -> io::Result<bool> {
    if blue < first.0 || (first.1 == child) != (first.0 == blue) {
        return Err(invalid("Court payment history skipped its earliest required cut"));
    }
    Ok(child == first.1)
}

fn rewind(
    tip: &NativeChainStateV1,
    current: Option<NativeChainStateV1>,
    delta: &PalwStateDeltaV2,
    params: &PalwStateParamsV2,
    parent: Hash64,
    commitment: Hash64,
    committed: impl FnOnce(&NativeChainStateV1) -> Hash64,
) -> io::Result<NativeChainStateV1> {
    // The authenticated child checks the docket's exact forward credits,
    // parent drain prefix and all intermediate writes to a shared key.
    // Keep the caller's tip intact. Consume one detached owner thereafter.
    let prior = match current {
        Some(owned) => owned.into_delta_v1(delta, params, true),
        None => tip.try_delta_v1(delta, params, true),
    }
    .map_err(|e| walk_error(e.into()))?;
    if prior.last_point().map(|p| p.block) != Some(parent) || committed(&prior) != commitment {
        return Err(invalid("Court payment rewind differs from selected parent commitment"));
    }
    Ok(prior)
}

impl Cursor<'_> {
    pub(super) fn revert(
        &mut self, child: Hash64, parent: Hash64, cash: &mut CourtPaymentAuditV3,
    ) -> io::Result<Option<PayoutAdditions>> {
        if self.first.is_none() && self.anchor.is_none() {
            return Ok(None);
        }
        let vp = self.vp;
        let params = vp.palw_state_params_v2.as_ref().ok_or_else(|| missing_history_v1("missing Court payment parameters"))?;
        let store = vp
            .palw_state_v2_store
            .try_read()
            .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "native Court history changing"))?
            .clone();
        let (root, delta) = store.delta_of_retained_v1(child).map_err(|e| match e {
            StoreError::KeyNotFound(_) => walk_error(PalwStateWalkError::MissingDelta(child)),
            other => reader_store_io_error(other),
        })?;
        let state = self.current.as_ref().unwrap_or(self.tip);
        let header = vp.headers_store.get_header(child).map_err(reader_store_io_error)?;
        check_history_header_v1(&header, child)?;
        if child == parent
            || delta.point.block != child
            || state.last_point() != Some(&delta.point)
            || state.state_root() != root
            || (delta.point.blue_score, delta.point.daa_score) != (header.blue_score, header.daa_score)
        {
            return Err(invalid("Court payment journal differs from selected child"));
        }
        let last = self.first.map(|first| reaches(first, header.blue_score, child)).transpose()?.unwrap_or(false);
        let mut count = 0usize;
        let mut tracked = false;
        for entry in &delta.entries {
            if let PalwDeltaEntryV2::Payout { key, old: Some(row), new: None } = entry {
                count += 1;
                tracked |= self.first.is_some() && cash.tracks_drain(*key, row.payload)
                    || self.funded.as_ref().is_some_and(|audit| audit.tracks_drain(*key, row.payload));
            }
        }
        let (payout, additions) = if (self.first.is_some() || self.funded.is_some()) && count != 0 {
            let body = vp.restored_court_body_v3(state, child)?;
            let coinbase = body
                .transactions
                .first()
                .filter(|tx| tx.is_coinbase() && tx.id_is_current())
                .ok_or_else(|| invalid("Court payment edge lost its selected coinbase"))?;
            let end = vp.court_payout_end_v3(&delta.entries, &body, coinbase)?;
            let additions = tracked.then(|| PayoutAdditions::drain(coinbase, count, end)).transpose()?;
            (Some((coinbase.id(), end)), additions)
        } else {
            (None, None)
        };
        if self.first.is_some() {
            cash.check_cut_child(state)?;
        }
        if let Some(funded) = &mut self.funded {
            funded.check_cut_child(state)?;
        }
        let prior =
            rewind(self.tip, self.current.take(), &delta, params, parent, header.palw_state_root, |s| vp.palw_committed_root_v1(s))?;
        vp.check_falcon_edge_v1(&prior, parent, &delta)?;
        // The same physical drain and validated delta can cover multiple
        // claims. Never mix a partial source with the complete ledger.
        if let Some(funded) = &mut self.funded {
            funded.rewind(&delta.point, &delta.entries, payout)?;
        }
        if self.first.is_some() {
            cash.rewind_reporters(self.tip, &delta, payout, params)?;
            cash.rewind(&delta.point, &delta.entries, payout)?;
            if last {
                self.first = None;
            }
        }
        // A released Original at the pinned floor has no incoming delta.
        // Reopen its committed state via the final retained child instead.
        if let Some(anchor) = self.anchor
            && anchor.reached(prior.last_point().ok_or_else(|| invalid("missing Court payment parent"))?, || {
                prior.selected_rate_clock_ms()
            })?
        {
            if self.first.is_some() {
                return Err(invalid("Court payment span crosses the pinned boundary"));
            }
            if let Some(funded) = self.funded.take() {
                funded.finish_after_funded_checkpoint(&prior)?;
            }
            self.anchor = None;
        }
        if self.first.is_some() || self.anchor.is_some() {
            self.current = Some(prior);
        }
        Ok(additions)
    }

    pub(super) fn finish(self) -> io::Result<()> {
        match (self.first, self.anchor, self.funded) {
            (None, None, None) => Ok(()),
            (None, Some(anchor), Some(funded)) if self.current.is_none() => {
                let point = self.tip.last_point().ok_or_else(|| invalid("funded Court tip lacks a checkpoint"))?;
                if !anchor.reached(point, || self.tip.selected_rate_clock_ms())? {
                    return Err(missing_history_v1("Court payment history lacks its retained suffix"));
                }
                funded.finish_at_funded_checkpoint(self.tip, point.block)
            }
            _ => Err(missing_history_v1("Court payment history ends before its earliest required cut")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn supplier_body_reopens_only_an_exact_missing_payload_and_preserves_source_holds() {
        use kaspa_consensus_core::errors::consensus::HistoryReadV1;
        let h = Hash64::from_u64_word;
        let missing = |tag: DatabaseStorePrefixes, id| {
            Err::<u64, _>(reader_store_io_error(StoreError::KeyNotFound(DbKey::new(&[tag as u8], id))))
        };
        let body = || missing(DatabaseStorePrefixes::BlockTransactions, h(6));
        let blocked = supplier_body(h(6), body(), |_| Ok(None)).unwrap_err();
        assert_eq!(VirtualStateProcessor::history_read_kind_v1(&blocked), HistoryReadV1::Source);
        assert_eq!(supplier_body(h(6), body(), |id| Ok((id == h(6)).then_some(7))).unwrap(), 7);
        assert_eq!(supplier_body(h(6), Ok(8), |_| unreachable!()).unwrap(), 8);
        for bad in [
            missing(DatabaseStorePrefixes::Headers, h(6)),
            missing(DatabaseStorePrefixes::CompressedHeaders, h(6)),
            missing(DatabaseStorePrefixes::UtxoDiffs, h(6)),
            missing(DatabaseStorePrefixes::BlockTransactions, h(5)),
        ] {
            let error = supplier_body(h(6), bad, |_| unreachable!()).unwrap_err();
            assert_eq!(VirtualStateProcessor::history_read_kind_v1(&error), HistoryReadV1::Source);
        }
        for kind in [io::ErrorKind::WouldBlock, io::ErrorKind::InvalidData, io::ErrorKind::OutOfMemory] {
            assert_eq!(supplier_body::<u64>(h(6), Err(kind.into()), |_| unreachable!()).unwrap_err().kind(), kind);
            assert_eq!(supplier_body(h(6), body(), |_| Err(kind.into())).unwrap_err().kind(), kind);
        }
    }

    #[test]
    fn archived_first_only_skips_its_own_pruned_contributor_and_retries_other_reads() {
        let h = Hash64::from_u64_word;
        let missing = |prefix: DatabaseStorePrefixes, source| {
            Err::<u64, _>(reader_store_io_error(StoreError::KeyNotFound(DbKey::new(&[prefix as u8], source))))
        };
        for prefix in
            [DatabaseStorePrefixes::Headers, DatabaseStorePrefixes::CompressedHeaders, DatabaseStorePrefixes::BlockTransactions]
        {
            assert_eq!(contributor(h(1), true, missing(prefix, h(1)), |_| Ok(None)).unwrap(), None);
            assert_eq!(contributor(h(1), false, missing(prefix, h(1)), |_| Ok(None)).unwrap_err().kind(), io::ErrorKind::WouldBlock);
            assert_eq!(
                contributor(h(1), true, missing(prefix, h(2)), |_| unreachable!()).unwrap_err().kind(),
                io::ErrorKind::WouldBlock
            );
        }
        for kind in [io::ErrorKind::WouldBlock, io::ErrorKind::InvalidData] {
            assert_eq!(contributor::<u64>(h(1), true, Err(kind.into()), |_| unreachable!()).unwrap_err().kind(), kind);
        }
        assert_eq!(contributor(h(1), true, Ok(7), |_| unreachable!()).unwrap(), Some(7));
    }

    #[test]
    fn missing_first_body_reopens_only_its_exact_retained_source_and_preserves_retry() {
        let h = Hash64::from_u64_word;
        let missing = || {
            Err::<u64, _>(reader_store_io_error(StoreError::KeyNotFound(DbKey::new(
                &[DatabaseStorePrefixes::BlockTransactions as u8],
                h(5),
            ))))
        };
        for archived in [false, true] {
            let exact = contributor(h(5), archived, missing(), |id| {
                assert_eq!(id, h(5));
                Ok(Some(19))
            });
            assert_eq!(exact.unwrap(), Some(19));
            for kind in [io::ErrorKind::WouldBlock, io::ErrorKind::InvalidData, io::ErrorKind::OutOfMemory] {
                let failed = contributor(h(5), archived, missing(), |_| Err(kind.into()));
                assert_eq!(failed.unwrap_err().kind(), kind);
            }
            let unrelated = contributor(h(6), archived, missing(), |_| unreachable!());
            assert_eq!(unrelated.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
    }

    #[test]
    fn retired_first_recovers_only_the_dedicated_input_at_the_committed_contributor_position() {
        use kaspa_consensus_core::{subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::TransactionInput};
        let h = Hash64::from_u64_word;
        let dedicated = TransactionOutpoint::new(h(8), 3);
        let ordinary = TransactionOutpoint::new(h(8), 4);
        let make = |points: &[TransactionOutpoint]| {
            Transaction::new(
                0,
                points.iter().map(|&p| TransactionInput::new(p, vec![], 0, 1)).collect(),
                vec![],
                0,
                SUBNETWORK_ID_PALW_LIFECYCLE,
                0,
                vec![],
            )
        };
        let rows = [make(&[]), make(&[ordinary]), make(&[dedicated, ordinary]), make(&[ordinary, ordinary])];
        let id = rows[2].id();
        assert_eq!(first_debit(&rows, 2, id).unwrap().1, dedicated);
        for (index, expected) in [(0, rows[0].id()), (1, id), (1, rows[1].id()), (2, rows[1].id()), (3, rows[3].id()), (4, id)] {
            assert!(first_debit(&rows, index, expected).is_err());
        }
    }

    #[test]
    fn retired_first_deposit_is_absent_on_both_sides_of_virtual_acceptance() {
        use super::super::super::bmr1_restore::selected_entry;
        use kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk;
        let h = Hash64::from_u64_word;
        let output = TransactionOutpoint::new(h(5), 0);
        let change = TransactionOutpoint::new(h(5), 1);
        let coin = UtxoEntry::new(25, p2pkh_mldsa87_spk(&h(3).as_bytes()), 14, false);
        let restore = |diff: Option<&UtxoDiff>, current| check_retired(output, diff, |point| selected_entry(point, diff, |_| current));
        restore(None, Ok(None)).unwrap();
        assert!(restore(None, Ok(Some(coin.clone()))).is_err());
        assert_eq!(restore(None, Err(io::ErrorKind::WouldBlock.into())).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        let mut diff = UtxoDiff::default();
        diff.add.insert(change, coin.clone());
        restore(Some(&diff), Ok(None)).unwrap();
        diff.remove.insert(output, coin.clone());
        assert!(restore(Some(&diff), Ok(None)).is_err());
        let reverse = diff.to_reversed();
        assert!(restore(Some(&reverse), Ok(Some(coin.clone()))).is_err());
        assert!(restore(Some(&reverse), Ok(None)).is_err());
    }

    #[test]
    fn first_fee_cannot_reappear_with_ordinary_change_in_a_virtual_update() {
        use super::super::super::bmr1_restore::selected_entry;
        use kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk;
        let h = Hash64::from_u64_word;
        let fee = TransactionOutpoint::new(h(1), 2);
        let change = TransactionOutpoint::new(h(2), 1);
        let coin = UtxoEntry::new(7, p2pkh_mldsa87_spk(&h(3).as_bytes()), 12, false);
        let mut diff = UtxoDiff::default();
        diff.add.insert(change, coin.clone());
        let check = |diff: &UtxoDiff, current| check_retired(fee, Some(diff), |point| selected_entry(point, Some(diff), |_| current));
        check(&diff, Ok(None)).unwrap();
        assert!(check(&diff, Ok(Some(coin.clone()))).is_err());
        diff.add.insert(fee, coin.clone());
        assert!(check(&diff, Ok(Some(coin))).is_err());
        assert_eq!(check(&diff, Err(io::ErrorKind::WouldBlock.into())).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(check(&diff.to_reversed(), Ok(None)).is_err());
    }

    #[test]
    fn payment_rewind_keeps_tip_and_checks_each_intermediate_parent_commitment() {
        use kaspa_consensus_core::palw_state_v2::{PalwBlockWorkV3, PalwChainStateV2, apply_palw_transition_v3};
        let h = Hash64::from_u64_word;
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, h(1), 4, 1000, 100, 800, 0).unwrap();
        let advance = |state: &PalwChainStateV2, n| {
            let at = PalwBlockContextV2 { block: h(n), daa_score: n, blue_score: n, subsidy: 0 };
            apply_palw_transition_v3(state, &params, &at, &[], PalwBlockWorkV3::None).unwrap()
        };
        let (a, _) = advance(&PalwChainStateV2::genesis(), 1);
        let (b, ab) = advance(&a, 2);
        let (c, bc) = advance(&b, 3);
        let tip = NativeChainStateV1::try_from_clone_v1(&c).unwrap();
        let root = |s: &NativeChainStateV1| s.state_root();
        assert!(rewind(&tip, None, &bc, &params, h(2), a.state_root(), root).is_err());
        assert!(rewind(&tip, None, &bc, &params, h(1), b.state_root(), root).is_err());
        let middle = rewind(&tip, None, &bc, &params, h(2), b.state_root(), root).unwrap();
        let first = rewind(&tip, Some(middle), &ab, &params, h(1), a.state_root(), root).unwrap();
        assert_eq!(first.last_point(), a.last_point());
        assert_eq!(tip.state_root(), c.state_root());
        assert_eq!(tip.last_point(), c.last_point());
    }
    #[test]
    fn pending_deposits_require_actual_drains_without_inventing_a_first_edge() {
        let h = Hash64::from_u64_word;
        let floor = CourtPointV3 { block: h(5), daa: 18, ms: 390 };
        let mut span = Span::default();
        assert!(span.funded_boundary(floor).is_err());
        assert!(span.anchor(floor, 19).unwrap());
        assert!(span.funded_boundary(CourtPointV3 { block: h(6), ..floor }).is_err());
        assert!(span.funded.is_none());
        span.funded_boundary(floor).unwrap();
        assert!(!span.anchor(floor, 19).unwrap());
        assert!(span.funded.is_some());
        assert_eq!(span.first, None);
        span.include(20, h(7)).unwrap();
        assert_eq!(span.first, Some((20, h(7))));
        assert!(span.funded.is_some());
    }

    #[test]
    fn payment_anchor_reopens_one_committed_parent_and_never_infers_a_missing_clock() {
        let h = Hash64::from_u64_word;
        let original = CourtPointV3 { block: h(8), daa: 30, ms: 600 };
        let mut span = Span::default();
        span.include(45, h(12)).unwrap();
        assert!(span.anchor(original, 40).unwrap());
        assert!(!span.anchor(original, 40).unwrap());
        assert!(span.anchor(CourtPointV3 { ms: 599, ..original }, 40).is_err());
        assert!(span.anchor(original, 41).is_err());
        assert_eq!(span.first, Some((45, h(12))));
        let anchor = span.anchor.unwrap();
        let point = |id, daa_score, blue_score| PalwBlockContextV2 { block: h(id), daa_score, blue_score, subsidy: 0 };
        assert!(!anchor.reached(&point(9, 30, 41), || panic!("not yet at boundary")).unwrap());
        assert!(anchor.reached(&point(9, 30, 40), || Ok(Some(600))).is_err());
        assert!(anchor.reached(&point(8, 31, 40), || Ok(Some(600))).is_err());
        assert!(anchor.reached(&point(8, 30, 40), || Ok(Some(599))).is_err());
        assert_eq!(anchor.reached(&point(8, 30, 40), || Ok(None)).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(anchor.reached(&point(8, 30, 40), || Ok(Some(600))).unwrap());
    }
    #[test]
    fn retained_payment_span_keeps_the_earliest_filing_through_quiet_edges_and_slot_reuse() {
        let h = Hash64::from_u64_word;
        let mut span = Span::default();
        for blue in [44, 26, 31, 26, 92] {
            span.include(blue, h(blue)).unwrap();
        }
        assert!(span.include(26, h(999)).is_err());
        let first = span.first.unwrap();
        assert!(!reaches(first, 39, h(39)).unwrap());
        assert!(!reaches(first, 27, h(27)).unwrap());
        assert!(reaches(first, 26, h(26)).unwrap());
        assert!(reaches(first, 26, h(999)).is_err());
        assert!(reaches(first, 28, h(26)).is_err());
        assert!(reaches(first, 23, h(23)).is_err());
        // A missed publication can precede every retained deposit.
        span.include(21, h(21)).unwrap();
        assert!(!reaches(span.first.unwrap(), 26, h(26)).unwrap());
        assert!(reaches(span.first.unwrap(), 21, h(21)).unwrap());
        assert!(reaches(span.first.unwrap(), 21, h(901)).is_err());
    }
}
