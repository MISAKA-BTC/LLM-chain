//! One virtual publication per funding decision. This is a read guard,
//! never a substitute for the post-reservation, pre-signature checks.
use super::{Hash64, TransactionOutpoint, available_source, io};
use kaspa_consensus_core::{api::ConsensusApi, tx::UtxoEntry};

pub(super) struct SourceView<'a> {
    native: &'a dyn ConsensusApi,
    tip: Hash64,
    epoch: u64,
    generation: Option<u64>,
    fresh: bool,
}

impl<'a> SourceView<'a> {
    pub(super) fn open(native: &'a dyn ConsensusApi, tip: Hash64, epoch: u64, fresh: bool, selected_job: bool) -> io::Result<Self> {
        let generation = native.palw_producer_read_generation_v1();
        // The legacy fixed-input path need not support a virtual publication
        // counter. A selected Job already requires it when pricing the quote.
        if selected_job && generation.is_none() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let view = Self { native, tip, epoch, generation, fresh };
        view.check()?;
        Ok(view)
    }

    pub(super) fn check(&self) -> io::Result<()> {
        super::super::super::handover_votes::current(self.native, self.tip, self.epoch)?;
        if self.native.is_consensus_in_transitional_ibd_state()
            || self.native.get_checked_sink_v1().map_err(io::Error::other)? != self.tip
            || self.native.palw_producer_read_generation_v1() != self.generation
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    }

    pub(super) fn probe<T>(&self, result: io::Result<Option<T>>) -> io::Result<Option<T>> {
        let candidate = available_source(self.native, self.tip, self.epoch, self.fresh, result)?;
        self.check()?;
        Ok(candidate)
    }

    // A fresh provisional quote has no right to hold up unrelated funds.
    // A disappeared output on a bound retry must wait for the very same coin.
    pub(super) fn income_entry(
        &self, point: TransactionOutpoint, on_miss: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<Option<UtxoEntry>> {
        let entry = self.probe(self.native.get_checked_virtual_utxo_entry_v1(point))?;
        if entry.is_none() {
            if !self.fresh || self.generation.is_none() {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            // A cursor write is never an optional native read. Propagate
            // failures, and recheck the publication before using other funds.
            on_miss()?;
            self.check()?;
        }
        Ok(entry)
    }
}

impl super::Policy {
    // A preview survives a partially priced group. If the chosen coin
    // disappears on the second lookup, yield to discovery on the next turn
    // without charging another provenance read to this one.
    pub(super) fn confirm_income_entry(
        &mut self, root: &std::path::Path, view: &SourceView<'_>, action: Hash64, point: TransactionOutpoint,
    ) -> io::Result<Option<UtxoEntry>> {
        let entry = view.income_entry(point, || self.discard_income_preview(root, action, point))?;
        let Some(entry) = entry else { return Ok(None) };
        let proof = self.income.preview_or_proof(point).ok_or_else(|| super::invalid("missing service payment receipt"))?;
        if !entry.is_coinbase || entry.amount != proof.sompi || entry.block_daa_score != proof.utxo_daa
            || kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&entry.script_public_key) != Some(proof.recipient)
        {
            return Err(super::invalid("earned source differs from its exact service payment"));
        }
        Ok(Some(entry))
    }

    /// A named service-income row may only reopen its original income
    /// output. It has no fallback authority for a fixed input or change.
    pub(in super::super) fn select_named_income(
        &mut self,
        root: &std::path::Path,
        native: &dyn ConsensusApi,
        config: &kaspa_consensus_core::config::Config,
        tip: Hash64,
        epoch: u64,
        action: Hash64,
        cost: super::PacketCost<'_>,
        spent: &impl Fn(TransactionOutpoint) -> bool,
    ) -> io::Result<Option<(TransactionOutpoint, UtxoEntry)>> {
        let fresh = !self.has_reservation(action);
        let view = SourceView::open(native, tip, epoch, fresh, true)?;
        let result = self.select_income(root, native, config, tip, action, cost, spent);
        let Some(point) = view.probe(result)? else { return Ok(None) };
        let Some(entry) = self.confirm_income_entry(root, &view, action, point)? else { return Ok(None) };
        Ok(Some((point, entry)))
    }
}
