//! Realized income is separate from initial authority and wallet change.
//! This module only accepts complete bundles returned by the own native reader.
use super::*;
use super::super::action_journal::{journal_error, original_state, OriginalState};
use kaspa_consensus_core::{api::ConsensusApi, palw_autonomous_income::NativeServiceIncomeV1, tx::Transaction};
use std::collections::VecDeque;

#[path = "income_scan.rs"]
mod scan;
#[path = "income_coins.rs"]
mod coins;
#[path = "income_job.rs"]
mod job;

const MAX_INCOME_BYTES: usize = 64 << 10;

// Quotes are not obligations. Keep at most one resident group's worth of
// previews in memory. Losing one at restart or eviction requires re-pricing.
struct Preview {
    action: Hash64,
    tip: Hash64,
    epoch: u64,
    proof: NativeServiceIncomeV1,
}

// Preserve the original V1 local journal order. The last three fields
// describe the historical observation, not necessarily the live tip.
type ObservationV1 = (u16, Hash64, Hash64, Hash64, TransactionOutpoint, Hash64, u64, TransactionOutpoint, u64, Hash64, Hash64, u64);

#[derive(Default)]
pub(super) struct Book {
    scan: scan::Scan,
    // One speculative read after an otherwise idle funding pass. Neither
    // hint is recovered as authority or as a quoted receipt on restart.
    idle_candidate: Option<Hash64>,
    idle_checked: Option<(Hash64, u64, u64, Hash64)>,
    previews: VecDeque<Preview>,
    receipts: BTreeMap<(Hash64, u32), (usize, NativeServiceIncomeV1)>,
    total: u64,
    // Scheduling only. A retained output may temporarily disappear on reorg.
    // Always revisit the next receipt before retrying the same unavailable one.
    receipt_cursor: Option<(Hash64, u32)>,
    discover_next: bool,
    cursor: Option<Hash64>,
    pending: VecDeque<Hash64>,
    // In-memory work list only. Policy::add reconstructs it from original
    // reservations on every restart, including groups.
    observations: VecDeque<Hash64>,
    // Only reduces polling at a stationary tip. Never restored or consulted
    // by a funding decision. Every publication reopens the exact payment.
    checked_view: Option<(Hash64, u64, u64)>,
    checked_jobs: HashSet<Hash64>,
    // Unlike observations, this survives a historical spend being recorded.
    // Rebuild from the original reservations, including after a reorg.
    actions: BTreeMap<(Hash64, u32), Hash64>,
}
impl Book {
    pub(super) fn track(&mut self, record: &Reservation) -> io::Result<()> {
        let [point] = record.sources.as_slice() else { return Err(invalid("income reservation must have exactly one input")) };
        let key = (point.transaction_id, point.index);
        if self.proof(*point).is_none_or(|p| p.sompi != record.input_sompi) || self.actions.contains_key(&key) {
            return Err(invalid("SigningStateUncertain: missing or reused service income receipt"));
        }
        self.actions.insert(key, record.action);
        self.observations.push_back(record.action);
        Ok(())
    }

    fn receipt_attempts(&mut self, may_discover: bool) -> usize {
        if std::mem::take(&mut self.discover_next) && may_discover {
            return 0;
        }
        self.receipts.len().min(kaspa_consensus_core::palw_autonomous_income::PAGE_ROWS)
    }

    fn next_receipt(&mut self) -> Option<TransactionOutpoint> {
        use std::ops::Bound::{Excluded, Unbounded};
        let next = self.receipt_cursor
            .and_then(|key| self.receipts.range((Excluded(key), Unbounded)).next())
            .or_else(|| self.receipts.first_key_value());
        let (&key, (_, proof)) = next?;
        let point = proof.outpoint;
        if self.receipt_cursor.is_some_and(|last| key <= last) {
            self.wrap_retained();
        }
        self.receipt_cursor = Some(key);
        Some(point)
    }

    fn needs_observation(&mut self, view: (Hash64, u64, u64)) -> bool {
        if self.checked_view.replace(view) != Some(view) {
            self.checked_jobs.clear();
        }
        self.checked_jobs.len() != self.observations.len()
    }

    fn next_observation(&mut self) -> Option<Hash64> {
        let action = self.observations.pop_front()?;
        self.observations.push_back(action);
        Some(action)
    }

    pub(super) fn proof(&self, point: TransactionOutpoint) -> Option<&NativeServiceIncomeV1> {
        self.receipts.get(&(point.transaction_id, point.index)).map(|(_, proof)| proof)
    }

    pub(super) fn preview_or_proof(&self, point: TransactionOutpoint) -> Option<&NativeServiceIncomeV1> {
        self.proof(point).or_else(|| self.previews.iter().find(|p| p.proof.outpoint == point).map(|p| &p.proof))
    }

    pub(super) fn owns(&self, point: TransactionOutpoint, amount: u64, count: usize) -> bool {
        count == 1 && self.preview_or_proof(point).is_some_and(|proof| proof.sompi == amount)
    }

    fn stage(&mut self, preview: Preview) {
        self.previews.retain(|p| p.action != preview.action && p.proof.outpoint != preview.proof.outpoint);
        if self.previews.len() == super::group::MAX_BOOKING {
            self.previews.pop_front();
        }
        self.previews.push_back(preview);
    }

    fn preview(&self, record: &Reservation, point: TransactionOutpoint) -> io::Result<&NativeServiceIncomeV1> {
        self.previews.iter().find(|p| {
            p.action == record.action && p.tip == record.selected_tip && p.epoch == record.import_epoch
                && p.proof.outpoint == point && p.proof.sompi == record.input_sompi
        }).map(|p| &p.proof).ok_or_else(|| io::ErrorKind::WouldBlock.into())
    }
}

// Fresh quotes and read-only spend observations can defer an origin.
// A reservation never substitutes a different input. Preserve a permanent
// failure and recheck the publication before recording a scheduling hint.
fn origin_result<T>(
    result: io::Result<Option<T>>,
    current: impl FnOnce() -> io::Result<()>,
    resumable: impl FnOnce(&io::Error) -> bool,
) -> io::Result<(Option<T>, bool)> {
    match result {
        Ok(value) => {
            current()?;
            Ok((value, false))
        }
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
            current()?;
            Ok((None, resumable(&error)))
        }
        Err(error) => Err(error),
    }
}

enum SpendRead {
    Observed,
    // A direct Job remains in rotation even after acceptance.
    SelectedJob,
    Unconfirmed,
    Pending { continues: bool },
}

impl Policy {
    // A fresh bundle may be valid but larger than the remaining mandate.
    // A retained bundle that no longer fits is a journal error instead.
    fn income_fits(&self, proof: &NativeServiceIncomeV1) -> io::Result<bool> {
        let authority = self.terms.service_income.ok_or_else(|| invalid("new service income lacks signed redeployment authority"))?;
        proof.check_bundle()?;
        if proof.genesis != self.terms.genesis
            || proof.recipient != self.terms.payer
            || proof.events.iter().any(|event| Some(event.protocol_profile) != self.terms.gc2_profile)
            || self.terms.authorized_sources.contains(&proof.outpoint)
            || self.change.contains(proof.outpoint)
            || self.income.receipts.contains_key(&(proof.outpoint.transaction_id, proof.outpoint.index))
        {
            return Err(invalid("service income bundle is duplicate or outside signed authority"));
        }
        Ok(self.income.receipts.len() < authority.maximum_outputs as usize
            && self.income.total.checked_add(proof.sompi).is_some_and(|total| total <= authority.maximum_sompi))
    }

    fn add_income(&mut self, proof: NativeServiceIncomeV1) -> io::Result<()> {
        self.income.total = self.income.total.checked_add(proof.sompi).ok_or_else(|| invalid("income sum overflow"))?;
        self.income.previews.retain(|p| p.proof.outpoint != proof.outpoint);
        let slot = self.income.receipts.len();
        self.income.receipts.insert((proof.outpoint.transaction_id, proof.outpoint.index), (slot, proof));
        Ok(())
    }

    pub(super) fn restore_income(&mut self, root: &Path) -> io::Result<()> {
        let Some(authority) = self.terms.service_income else { return Ok(()) };
        let prefix = format!("autonomous-income-{}-", self.id);
        let count = super::change::receipt_slots(root, &prefix, authority.maximum_outputs)?;
        for index in 0..count {
            let raw = bounded_packet(&root.join(format!("{prefix}{index}")), MAX_INCOME_BYTES).map_err(journal_error)?
                .ok_or_else(|| invalid("SigningStateUncertain: income receipt disappeared"))?;
            let proof: NativeServiceIncomeV1 = borsh::from_slice(&raw)?;
            if !self.income_fits(&proof)? {
                return Err(invalid("SigningStateUncertain: retained income exceeds the finite reinvestment budget"));
            }
            self.add_income(proof)?;
        }
        Ok(())
    }

    // The receipt and debit are separate durable appends. A cached proof
    // must never hide a missing, swapped or damaged file after recovery.
    pub(super) fn retained_income(&self, root: &Path, point: TransactionOutpoint) -> io::Result<&NativeServiceIncomeV1> {
        let (index, proof) = self.income.receipts.get(&(point.transaction_id, point.index))
            .ok_or_else(|| invalid("SigningStateUncertain: missing retained income"))?;
        let path = root.join(format!("autonomous-income-{}-{index}", self.id));
        if bounded_packet(&path, MAX_INCOME_BYTES).map_err(journal_error)? != Some(borsh::to_vec(proof)?) {
            return Err(invalid("SigningStateUncertain: retained income changed"));
        }
        Ok(proof)
    }

    pub(in crate::palw_tb1_holder::successor_exchange::funding) fn spends_income(&self, tx: &Transaction) -> bool {
        tx.inputs.iter().any(|i| self.income.preview_or_proof(i.previous_outpoint).is_some())
    }

    /// Selection already reopens the native origin and mature UTXO. The
    /// dispatcher pins that generation through journal sync and reconnect.
    /// A past observation or a matching transaction id cannot replace the
    /// policy reservation and original signed bytes, including witnesses.
    pub(in crate::palw_tb1_holder::successor_exchange::funding) fn check_income_send(
        &self,
        root: &Path,
        tx: &Transaction,
        daa: u64,
    ) -> io::Result<()> {
        if !self.spends_income(tx) {
            return Ok(());
        }
        if !(self.terms.not_before_daa..=self.terms.drain_until_daa).contains(&daa) {
            return Err(invalid("PolicyExpired: income send outside signed authority"));
        }
        let [input] = tx.inputs.as_slice() else { return Err(invalid("unexpected service income spend input count")) };
        let point = input.previous_outpoint;
        let record = self
            .income
            .actions
            .get(&(point.transaction_id, point.index))
            .and_then(|id| self.reservations.get(id))
            .ok_or_else(|| invalid("SigningStateUncertain: service income spend lacks its original reservation"))?;
        self.retained_income(root, point)?;
        super::super::action_journal::require_original(root, record.action, record.binding, tx)
    }

    fn income_anchor_selected(&self, native: &dyn ConsensusApi, allocation: Hash64) -> io::Result<bool> {
        let authority = self.terms.service_income.ok_or_else(|| invalid("missing service income authority"))?;
        // Preserve WouldBlock from the bounded GC2 ancestry walk. An
        // incomplete walk is neither a broken journal nor a spending grant.
        native.palw_gc2_checked_ancestor_v1(authority.from_block, allocation)
    }

    pub(in crate::palw_tb1_holder::successor_exchange::funding) fn check_job_source_at_send(
        &self, root: &Path, native: &dyn ConsensusApi, config: &Config, tip: Hash64, epoch: u64, tx: &Transaction,
    ) -> io::Result<()> {
        let [input] = tx.inputs.as_slice() else { return Err(invalid("Job needs its original carrier input")) };
        let point = input.previous_outpoint;
        let row = self.reserved_sources.get(&point).and_then(|action| self.reservations.get(action))
            .filter(|r| r.sources.as_slice() == [point]).ok_or_else(|| invalid("missing Job payment reservation"))?;
        let entry = super::super::job_preflight::selected_coin(native, point)?.ok_or(io::ErrorKind::WouldBlock)?;
        if entry.amount != row.input_sompi { return Err(io::ErrorKind::WouldBlock.into()); }
        super::super::check_role_source(native, point, &entry, &|_| false)?;
        match row.source_class {
            SourceClass::EarnedServiceIncome => {
                let proof = self.retained_income(root, point)?;
                if !entry.is_coinbase || entry.block_daa_score != proof.utxo_daa
                    || kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&entry.script_public_key) != Some(proof.recipient)
                    || !kaspa_consensus_core::dns_finality::coinbase_spend_settled(
                        proof.utxo_daa, native.get_virtual_daa_score(), config.params.coinbase_spend_maturity(), None)
                    || !self.receipt_live(native, tip, proof)?
                {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                Ok(())
            }
            SourceClass::SpendableNative => self.authorize_change_sources(root, native, config, tip, epoch, &[(point, entry)]),
            _ => Err(invalid("unexpected Job carrier funding class")),
        }
    }

    fn receipt_live(&self, native: &dyn ConsensusApi, tip: Hash64, proof: &NativeServiceIncomeV1) -> io::Result<bool> {
        Ok(self.income_anchor_selected(native, proof.allocation_block)?
            && native.palw_autonomous_service_income_v1(tip, proof.allocation_block, self.terms.payer)?.as_ref() == Some(proof))
    }

    // Neither a change UTXO nor a past observation replaces the original
    // signed lower bound after restart or branch selection.
    pub(super) fn spent_income_selected(
        &self, native: &dyn ConsensusApi, config: &Config, tip: Hash64, proof: &NativeServiceIncomeV1,
    ) -> io::Result<bool> {
        Ok(self.income_anchor_selected(native, proof.allocation_block)?
            && kaspa_consensus_core::palw_autonomous_income::recheck_spent_origin(native, &config.params, tip, proof)?)
    }

    /// Discovery alone must not consume a permanent slot. Price the exact
    /// packet for both named fee rows and ordinary resident actions.
    pub(in crate::palw_tb1_holder) fn select_income(
        &mut self,
        root: &Path,
        native: &dyn ConsensusApi,
        config: &Config,
        tip: Hash64,
        action: Hash64,
        cost: PacketCost<'_>,
        spent: &impl Fn(TransactionOutpoint) -> bool,
    ) -> io::Result<Option<TransactionOutpoint>> {
        // Even an unsuccessful quote has used this turn's discovery opportunity.
        self.income.idle_candidate = None;
        self.income.idle_checked = None;
        let genesis = self.terms.genesis;
        // Named income actions do not pass through select_ordinary. Skip
        // another mounted payer's debit before consuming this quote turn.
        let busy = self.journal.debits.as_ref().map(|d| d.probe(action));
        let result = self.select_income_once(native, config, tip, action, cost, &|point| {
            spent(point) || busy.as_ref().is_some_and(|probe| probe(point))
                || crate::palw_tb1_holder::fee_scope::key_in_use(genesis, point)
        });
        // Persist progress even when one unavailable receipt yielded WouldBlock.
        let saved = self.income.save(root, self.id);
        // A temporary native miss must not mask a journal I/O failure.
        match (result, saved) {
            (Err(error), _) if error.kind() != io::ErrorKind::WouldBlock => Err(error),
            (_, Err(error)) => Err(error),
            (point, Ok(())) => point,
        }
    }

    // A second, same-view UTXO miss must not keep winning the next
    // quote. The discovery cursor already advanced before staging a hint.
    // Only a retained receipt needs to yield a turn to fresh discovery.
    pub(super) fn discard_income_preview(&mut self, root: &Path, action: Hash64, point: TransactionOutpoint) -> io::Result<()> {
        if self.has_reservation(action) || self.reserved_sources.contains_key(&point)
            || self.income.actions.contains_key(&(point.transaction_id, point.index))
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        self.income.previews.retain(|p| p.action != action || p.proof.outpoint != point);
        if self.income.proof(point).is_some() {
            self.income.discover_next = true;
            self.income.save(root, self.id)?;
        }
        Ok(())
    }

    fn select_income_once(
        &mut self,
        native: &dyn ConsensusApi,
        config: &Config,
        tip: Hash64,
        action: Hash64,
        mut cost: PacketCost<'_>,
        spent: &impl Fn(TransactionOutpoint) -> bool,
    ) -> io::Result<Option<TransactionOutpoint>> {
        let used = self.usage(Some(action));
        let room = self.terms.maximum_reserved_input_sompi.saturating_sub(used.input).saturating_sub(cost.pending_input);
        cost.fee_cap = cost
            .fee_cap
            .min(self.terms.maximum_fee_per_action_sompi)
            .min(self.terms.maximum_total_fees_sompi.saturating_sub(used.fees));
        let affordable = |proof: &NativeServiceIncomeV1| {
            let Some(entry) = native.get_checked_virtual_utxo_entry_v1(proof.outpoint)? else { return Ok(false) };
            if entry.amount != proof.sompi
                || !entry.is_coinbase
                || entry.block_daa_score != proof.utxo_daa
                || kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&entry.script_public_key) != Some(proof.recipient)
            {
                return Ok(false);
            }
            cost.affordable(config, proof.outpoint, &entry, room)
        };
        self.terms.check_params(&config.params)?;
        let authority = self.terms.service_income.ok_or_else(|| invalid("service-income row lacks signed source authority"))?;
        if let Some(record) = self.reservations.get(&action).or_else(|| self.journal.job_holds.get(&action)) {
            if record.source_class != SourceClass::EarnedServiceIncome || record.sources.len() != 1 {
                return Err(invalid("SigningStateUncertain: income action changed its original source class"));
            }
            let point = record.sources[0];
            let proof = self.income.proof(point)
                .ok_or_else(|| invalid("SigningStateUncertain: reserved income proof is missing"))?;
            return Ok((!spent(point) && self.receipt_live(native, tip, proof)?).then_some(point));
        }
        let daa = native.get_virtual_daa_score();
        if !(self.terms.not_before_daa..self.terms.expires_daa).contains(&daa) {
            return Ok(None);
        }
        if room == 0 || cost.fee_cap == 0 || used.actions >= self.terms.maximum_actions as usize {
            return Ok(None);
        }
        // Only fresh actions may move on to another source. Retried
        // reservations above always reopen the original payment.
        let generation = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
        let (before, stable) = native.pruning_import_status().map_err(io::Error::other)?;
        if !stable || before.active.is_some() || before.utxos_started || before.utxos_imported
            || native.get_checked_sink_v1().map_err(io::Error::other)? != tip
            || native.is_consensus_in_transitional_ibd_state()
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let current = || -> io::Result<()> {
            super::super::super::handover_votes::current(native, tip, before.epoch)?;
            if native.palw_producer_read_generation_v1() != Some(generation) || native.is_consensus_in_transitional_ibd_state() {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            Ok(())
        };
        let available = |proof: &NativeServiceIncomeV1| -> io::Result<bool> {
            // A cached preview is only a scheduling hint. Do cheap live
            // checks before spending the one provenance read for this pass.
            let probe = || -> io::Result<bool> {
                if !affordable(proof)? { return Ok(false); }
                let Some(selected) = native.get_checked_selected_utxo_entry_v1(proof.outpoint)? else { return Ok(false) };
                Ok(selected.is_coinbase && selected.amount == proof.sompi && selected.block_daa_score == proof.utxo_daa
                    && kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&selected.script_public_key) == Some(proof.recipient)
                    && kaspa_consensus_core::dns_finality::coinbase_spend_settled(
                        proof.utxo_daa, daa, config.params.coinbase_spend_maturity(), None))
            };
            match probe() {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => { current()?; Ok(false) }
                other => other,
            }
        };
        let (slots, remaining) = self.discovery_room(authority, cost.pending_sources);
        let may_discover = slots > 0 && remaining > 0;
        let attempts = self.income.receipt_attempts(may_discover);
        // A retained coin can also outlive the native replay cache. Spend
        // one of the existing turns on it, never the reserved discovery
        // turn or an additional probe in the same quote.
        let resume = if attempts > 0 { self.income.retained_turn(before.epoch) } else { None };
        let probes = if resume.is_some() { 1 } else { attempts };
        for _ in 0..probes {
            let point = resume.or_else(|| self.income.next_receipt()).ok_or_else(|| invalid("missing income receipt"))?;
            if spent(point) || self.reserved_sources.contains_key(&point)
                || cost.pending_sources.is_some_and(|used| used.contains(&point))
                || self.income.actions.contains_key(&(point.transaction_id, point.index)) {
                self.income.finish_retained(before.epoch, point, false);
                continue;
            }
            // A pending UTXO lookup must also yield the next turn to discovery.
            self.income.discover_next = true;
            let proof = self.income.proof(point).ok_or_else(|| invalid("missing income receipt"))?;
            if available(proof)? {
                // The ordinary cursor or its dedicated retry turn has already
                // advanced. No second provenance read for this selection.
                let result = self.receipt_live(native, tip, proof).map(|live| live.then_some(point));
                let (selected, continues) = origin_result(result, &current, |e| native.palw_service_history_continues_v1(e))?;
                self.income.finish_retained(before.epoch, point, continues);
                self.income.discover_next = selected.is_none();
                return Ok(selected);
            }
            self.income.finish_retained(before.epoch, point, false);
        }
        self.income.discover_next = false;
        if !may_discover {
            return Ok(None);
        }
        // Retry a partially priced group without resetting the custody cursor.
        // Remove the hint before I/O so an unavailable origin cannot monopolize
        // this action. Never accept the earlier quote on the strength of a hint.
        let retry = self.income.previews.iter().position(|p| p.action == action)
            .and_then(|index| self.income.previews.remove(index))
            .filter(|p| p.proof.sompi <= remaining && !spent(p.proof.outpoint)
                && !self.reserved_sources.contains_key(&p.proof.outpoint)
                && !cost.pending_sources.is_some_and(|used| used.contains(&p.proof.outpoint)));
        let (allocation, discovery) = if let Some(prior) = retry && available(&prior.proof)? {
            (prior.proof.allocation_block, false)
        } else {
            self.income.check_walk_branch(native, tip)?;
            current()?;
            if let Some(id) = self.income.walk_turn(before.epoch) {
                (id, true)
            } else {
                if let Err(error) = self.income.prepare_page(native, tip, self.terms.payer, false) {
                    if error.kind() != io::ErrorKind::WouldBlock { return Err(error); }
                    current()?;
                    return Ok(None);
                }
                // A pending ancestry walk for the saved scan position preserves
                // only candidate IDs. Do not consume one after a publication
                // change. Reopen both the signed anchor and the live origin below.
                current()?;
                let Some(allocation) = self.income.pending.pop_front() else { return Ok(None) };
                (allocation, true)
            }
        };
        // An unavailable origin only defers this fresh candidate. A
        // publication change invalidates the entire selection instead.
        let proof = self.income_anchor_selected(native, allocation).and_then(|selected| {
            if !selected { return Ok(None); }
            current()?;
            native.palw_autonomous_service_income_v1(tip, allocation, self.terms.payer)
        });
        // The discovery cursor is independent of retained receipts and
        // action-specific previews. Recheck the publication before using
        // either a complete origin or a typed continuation hint.
        let (proof, continues) = origin_result(proof, &current, |e| native.palw_service_history_continues_v1(e))?;
        if discovery {
            self.income.finish_walk(before.epoch, allocation, continues);
        }
        let Some(proof) = proof else { return Ok(None) };
        if proof.allocation_block != allocation {
            return Err(invalid("income receipt belongs to another allocation"));
        }
        if proof.sompi > remaining || cost.pending_sources.is_some_and(|used| used.contains(&proof.outpoint))
            || !self.eligible_income(&proof, spent, available)? {
            return Ok(None);
        }
        let (status, stable) = native.pruning_import_status().map_err(io::Error::other)?;
        if status.epoch != before.epoch || !stable || status.active.is_some() || status.utxos_started || status.utxos_imported
            || native.get_checked_sink_v1().map_err(io::Error::other)? != tip
            || native.is_consensus_in_transitional_ibd_state()
            || native.palw_producer_read_generation_v1() != Some(generation)
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let point = proof.outpoint;
        self.income.stage(Preview { action, tip, epoch: status.epoch, proof });
        Ok(Some(point))
    }

    // Only earlier members of this group compete for the remaining quota.
    // A preview held by an unrelated, abandoned request consumes nothing.
    fn discovery_room(&self, authority: ServiceIncomeAuthorityV1, used: Option<&HashSet<TransactionOutpoint>>) -> (usize, u64) {
        let mut slots = (authority.maximum_outputs as usize).saturating_sub(self.income.receipts.len());
        let mut remaining = authority.maximum_sompi.saturating_sub(self.income.total);
        if let Some(used) = used {
            for p in &self.income.previews {
                if used.contains(&p.proof.outpoint) {
                    slots = slots.saturating_sub(1);
                    remaining = remaining.saturating_sub(p.proof.sompi);
                }
            }
        }
        (slots, remaining)
    }

    fn eligible_income(
        &self,
        proof: &NativeServiceIncomeV1,
        spent: &impl Fn(TransactionOutpoint) -> bool,
        affordable: impl FnOnce(&NativeServiceIncomeV1) -> io::Result<bool>,
    ) -> io::Result<bool> {
        let point = proof.outpoint;
        if let Some(prior) = self.income.proof(point) {
            if prior != proof {
                // Replacing only the accepting child may change the UTXO
                // DAA of the very same coin. Keep the old journal and budget
                // slot intact. Only an exact live match can use this slot.
                let mut comparable = proof.clone();
                comparable.utxo_daa = prior.utxo_daa;
                if prior != &comparable {
                    return Err(invalid("SigningStateUncertain: income outpoint has a different retained origin"));
                }
            }
            return Ok(false);
        }
        if !self.income_fits(proof)?
            || spent(point)
            || self.reserved_sources.contains_key(&point)
            || !affordable(proof)?
        {
            return Ok(false);
        }
        if borsh::object_length(proof)? > MAX_INCOME_BYTES {
            return Err(invalid("service income proof exceeds its journal bound"));
        }
        Ok(true)
    }

    // Validate every fresh row before retaining the first. A crash in the
    // following append sequence leaves V1 receipts charged and reusable only
    // as their original, independently authenticated outputs.
    pub(super) fn check_income_group(&self, records: &[Reservation]) -> io::Result<()> {
        let mut points = HashSet::new();
        let mut total = self.income.total;
        let mut count = self.income.receipts.len();
        for row in records.iter().filter(|r| r.source_class == SourceClass::EarnedServiceIncome && !self.has_reservation(r.action)) {
            let [point] = row.sources.as_slice() else { return Err(invalid("expected a single service income source")) };
            if !points.insert(*point) || self.income.actions.contains_key(&(point.transaction_id, point.index)) {
                return Err(invalid("duplicate service income source"));
            }
            if let Some(retained) = self.income.proof(*point) {
                if retained.sompi != row.input_sompi {
                    return Err(invalid("retained income amount differs"));
                }
                continue;
            }
            let proof = self.income.preview(row, *point)?;
            let authority = self.terms.service_income.ok_or_else(|| invalid("missing service income authority"))?;
            if !self.income_fits(proof)? || borsh::object_length(proof)? > MAX_INCOME_BYTES {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            count += 1;
            total = total.checked_add(proof.sompi).ok_or(io::ErrorKind::WouldBlock)?;
            if count > authority.maximum_outputs as usize || total > authority.maximum_sompi {
                return Err(io::ErrorKind::WouldBlock.into());
            }
        }
        Ok(())
    }

    // Existing receipts have their own protected rows. Only the exact
    // suffix to be appended can be recovered from a private preparation.
    pub(super) fn income_image(&self, records:&[Reservation])->io::Result<Vec<(u32,Vec<u8>)>> {
        self.check_income_group(records)?;
        let mut rows=Vec::new();
        for row in records.iter().filter(|r|r.source_class==SourceClass::EarnedServiceIncome) {
            let [point]=row.sources.as_slice() else{return Err(invalid("missing income debit"))};
            if self.income.proof(*point).is_none() {
                let index=u32::try_from(self.income.receipts.len()+rows.len()).map_err(io::Error::other)?;
                rows.push((index,borsh::to_vec(self.income.preview(row,*point)?)?));
            }
        }
        Ok(rows)
    }

    pub(super) fn validate_income_image(&mut self,root:&Path,records:&[Reservation],image:&[(u32,Vec<u8>)])->io::Result<()> {
        if image.is_empty(){return Ok(());}
        let bad=||invalid("SigningStateUncertain: interrupted income differs from the payer or source");
        let authority=self.terms.service_income.ok_or_else(bad)?;
        let prefix=format!("autonomous-income-{}-",self.id);
        let count=super::change::receipt_slots(root,&prefix,authority.maximum_outputs)?;
        let mut next=image[0].0;
        if next>count{return Err(bad());}
        let mut earned=records.iter().filter(|r|r.source_class==SourceClass::EarnedServiceIncome);
        // Stage only the bounded missing suffix. A late error must not advance
        // the receipt cursor or consume the payer's remaining authority.
        let mut staged = Vec::new();
        let mut total = self.income.total;
        let mut seen = HashSet::new();
        for (i,raw) in image {
            if *i!=next || *i>=authority.maximum_outputs || raw.len()>MAX_INCOME_BYTES{return Err(bad());}
            let proof:NativeServiceIncomeV1=borsh::from_slice(raw)?;
            let row=earned.find(|r|r.sources.as_slice()==[proof.outpoint]).ok_or_else(bad)?;
            if row.input_sompi!=proof.sompi {return Err(bad());}
            if *i>=count {
                total = total.checked_add(proof.sompi).ok_or_else(bad)?;
                if *i as usize != self.income.receipts.len() + staged.len()
                    || total > authority.maximum_sompi || !seen.insert(proof.outpoint) || !self.income_fits(&proof)?
                {
                    return Err(bad());
                }
                staged.push(proof);
            }
            if *i<count && bounded_packet(&root.join(format!("{prefix}{i}")),MAX_INCOME_BYTES)?.as_ref()!=Some(raw){
                return Err(bad());
            }
            next=next.checked_add(1).ok_or_else(bad)?;
        }
        if count>next{return Err(bad());}
        for proof in staged {
            self.add_income(proof)?;
        }
        Ok(())
    }

    pub(super) fn commit_income(&mut self, root: &Path, records: &[Reservation]) -> io::Result<()> {
        self.check_income_group(records)?;
        for row in records.iter().filter(|row| row.source_class == SourceClass::EarnedServiceIncome) {
            let [point] = row.sources.as_slice() else { return Err(invalid("missing income debit source")) };
            if self.income.proof(*point).is_some() {
                self.retained_income(root, *point)?;
            }
        }
        for row in records {
            if row.source_class != SourceClass::EarnedServiceIncome || self.has_reservation(row.action) {
                continue;
            }
            let point = row.sources[0];
            if self.income.proof(point).is_none() {
                let proof = self.income.preview(row, point)?.clone();
                self.append_income(root, proof)?;
            }
        }
        Ok(())
    }

    // Private evidence is staged by content, never by a reusable numeric
    // slot. Only a committed Job can add it to the finite income journal.
    pub(in crate::palw_tb1_holder::successor_exchange::funding) fn job_income(&self,cost:&Reservation)->io::Result<Option<Hash64>>{
        if cost.source_class!=SourceClass::EarnedServiceIncome {return Ok(None)}
        self.check_income_group(std::slice::from_ref(cost))?;
        let proof=self.income.preview_or_proof(cost.sources[0]).ok_or(io::ErrorKind::WouldBlock)?;
        Ok(Some(digest(&borsh::to_vec(proof)?)))
    }

    pub(in crate::palw_tb1_holder::successor_exchange::funding) fn stage_job_income(
        &self,root:&Path,cost:&Reservation,id:Option<Hash64>
    )->io::Result<()>{
        if self.job_income(cost)?!=id {return Err(io::ErrorKind::WouldBlock.into())}
        if let Some(id)=id {
            let proof=self.income.preview_or_proof(cost.sources[0]).ok_or(io::ErrorKind::WouldBlock)?;
            super::super::super::retain_once(root,&format!("resident-job-income-v1-{id}"),&borsh::to_vec(proof)?)?;
        }
        Ok(())
    }

    pub(in crate::palw_tb1_holder::successor_exchange::funding) fn restore_job_income(
        &mut self,root:&Path,cost:&Reservation,id:Option<Hash64>
    )->io::Result<()>{
        let damaged=||invalid("SigningStateUncertain: missing or changed Job income");
        if (cost.source_class==SourceClass::EarnedServiceIncome)!=id.is_some(){return Err(damaged())}
        let Some(id)=id else{return Ok(())};
        let [point]=cost.sources.as_slice() else{return Err(damaged())};
        if self.income.proof(*point).is_some(){
            let prior=self.retained_income(root,*point)?;
            if digest(&borsh::to_vec(prior)?)!=id || cost.input_sompi!=prior.sompi{return Err(damaged())}
            return Ok(());
        }
        let raw=bounded_packet(&root.join(format!("resident-job-income-v1-{id}")),MAX_INCOME_BYTES)?.ok_or_else(damaged)?;
        if digest(&raw)!=id{return Err(damaged())}
        let proof:NativeServiceIncomeV1=borsh::from_slice(&raw)?;
        if proof.outpoint!=*point || proof.sompi!=cost.input_sompi || !self.income_fits(&proof)? {return Err(damaged())}
        self.append_income(root,proof)
    }

    fn append_income(&mut self, root: &Path, proof: NativeServiceIncomeV1) -> io::Result<()> {
        let raw = borsh::to_vec(&proof)?;
        super::super::super::retain_once(root, &format!("autonomous-income-{}-{}", self.id, self.income.receipts.len()), &raw).map_err(journal_error)?;
        self.add_income(proof)
    }

    // Reconstruct a V1 journal created by an earlier worker at quote time.
    #[cfg(test)]
    fn admit_income_candidate(
        &mut self,
        root: &Path,
        proof: NativeServiceIncomeV1,
        spent: &impl Fn(TransactionOutpoint) -> bool,
        affordable: impl FnOnce(&NativeServiceIncomeV1) -> io::Result<bool>,
    ) -> io::Result<Option<TransactionOutpoint>> {
        let point = proof.outpoint;
        if !self.eligible_income(&proof, spent, affordable)? {
            return Ok(None);
        }
        self.append_income(root, proof)?;
        Ok(Some(point))
    }

    /// Evidence of an actual accepted spend, not merely a signed or submitted
    /// transaction. A Job requires selected acceptance of the exact carrier,
    /// including after its change was reused. Own change is never new income.
    pub(in crate::palw_tb1_holder) fn observe_reinvestment(
        &mut self,
        root: &Path,
        native: &dyn ConsensusApi,
        config: &Config,
        tip: Hash64,
    ) -> io::Result<()> {
        if !self.permits_income() {
            return Ok(());
        }
        self.terms.check_params(&config.params)?;
        // The end of one payment and the next discovery are independent.
        // Preserve any hard journal error, even if the other read needs retry.
        let observed = self.observe_spends(root, native, config, tip);
        let prepared = self.prepare_income(native, tip);
        if !matches!(observed, Ok(false)) || prepared.is_err() {
            self.income.idle_candidate = None;
        }
        let saved = self.income.save(root, self.id);
        let mut pending = false;
        for result in [observed.map(|_| ()), prepared, saved] {
            match result {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => pending = true,
                other => other?,
            }
        }
        if pending { return Err(io::ErrorKind::WouldBlock.into()); }
        Ok(())
    }

    // At most one allocation after every normal lane has yielded. Leave
    // the first usable ID in place: even on this exact publication the
    // actual quote must re-open its origin, maturity, locks and both coins.
    pub(in crate::palw_tb1_holder::successor_exchange::funding) fn prime_idle_income(
        &mut self, root: &Path, native: &dyn ConsensusApi, tip: Hash64, epoch: u64,
    ) -> io::Result<()> {
        let Some(id) = self.income.idle_candidate.take() else { return Ok(()) };
        if self.income.pending.front() != Some(&id) { return Ok(()); }
        let view = super::source_view::SourceView::open(native, tip, epoch, true, true)?;
        let generation = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
        let probe = (tip, epoch, generation, id);
        if self.income.idle_checked == Some(probe) { return Ok(()); }
        let selected = self.income_anchor_selected(native, id)?;
        view.check()?;
        let proof = if selected {
            native.palw_autonomous_service_income_v1(tip, id, self.terms.payer)?
        } else { None };
        view.check()?;
        if let Some(proof) = proof {
            if proof.allocation_block != id {
                return Err(invalid("idle service receipt belongs to another allocation"));
            }
            // Mempool conflicts, transaction price and temporary bookings
            // belong to the later action. Never charge a preview here.
            if self.eligible_income(&proof, &|_| false, |_| Ok(true))? {
                self.income.idle_checked = Some(probe);
                return Ok(());
            }
        }
        // A true miss advances only the current page, never a retained
        // receipt or a continuation. Discovery retries on the next sweep.
        view.check()?;
        self.income.pending.pop_front();
        self.income.idle_checked = None;
        self.income.save(root, self.id)
    }

    fn reinvestment_name(&self, action: Hash64) -> io::Result<String> {
        let id = digest(&borsh::to_vec(&(b"MISAKA/reinvestment-observation/v1".as_slice(), self.id, action))?);
        Ok(format!("autonomous-reinvested-{id}"))
    }

    // Both callers have authenticated the original witness. Only pass a
    // selected view after checking the consumed income, its exact origin
    // and the still unspent change in that same native publication.
    pub(super) fn reinvestment_evidence(
        &self,
        root: &Path,
        record: &Reservation,
        tx: &Transaction,
        selected: Option<(Hash64, Hash64, u64)>,
    ) -> io::Result<bool> {
        let [point] = record.sources.as_slice() else { return Err(invalid("missing reinvestment input")) };
        let point = *point;
        if record.source_class != SourceClass::EarnedServiceIncome
            || self.income.actions.get(&(point.transaction_id, point.index)) != Some(&record.action)
        {
            return Err(invalid("missing original income reservation"));
        }
        let proof = self.retained_income(root, point)?;
        if !tx.id_is_current()
            || tx.inputs.len() != 1
            || tx.inputs[0].previous_outpoint != point
            || tx.outputs.len() != 1
            || tx.outputs[0].value
                != record.input_sompi.checked_sub(record.fee_sompi).ok_or_else(|| invalid("invalid reinvestment fee"))?
            || kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&tx.outputs[0].script_public_key)
                != Some(self.terms.payer)
        {
            return Err(invalid("signed reinvestment differs from its exact reserved source"));
        }
        let change = TransactionOutpoint::new(tx.id(), 0);
        let encode = |block: Hash64, state: Hash64, epoch: u64| {
            borsh::to_vec(&(
                1u16,
                self.id,
                record.action,
                proof.id()?,
                point,
                tx.id(),
                record.fee_sompi,
                change,
                tx.outputs[0].value,
                block,
                state,
                epoch,
            ))
        };
        let name = self.reinvestment_name(record.action)?;
        if let Some(raw) = bounded_packet(&root.join(&name), MAX_INCOME_BYTES).map_err(journal_error)? {
            // An observation is historical, never a new spending grant.
            let (.., block, state, epoch): ObservationV1 = borsh::from_slice(&raw)?;
            if encode(block, state, epoch)? != raw {
                return Err(invalid("retained reinvestment differs from original action"));
            }
            return Ok(true);
        }
        let Some((block, state, epoch)) = selected else { return Ok(false) };
        super::super::super::retain_once(root, &name, &encode(block, state, epoch)?).map_err(journal_error)?;
        Ok(true)
    }

    fn observe_spends(
        &mut self,
        root: &Path,
        native: &dyn ConsensusApi,
        config: &Config,
        tip: Hash64,
    ) -> io::Result<bool> {
        if self.income.observations.is_empty() {
            return Ok(false);
        }
        let generation = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
        let (before, stable) = native.pruning_import_status().map_err(io::Error::other)?;
        if native.get_checked_sink_v1().map_err(io::Error::other)? != tip
            || !stable
            || before.active.is_some()
            || before.utxos_started
            || before.utxos_imported
            || native.is_consensus_in_transitional_ibd_state()
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let current = || -> io::Result<()> {
            let (status, stable) = native.pruning_import_status().map_err(io::Error::other)?;
            if native.get_checked_sink_v1().map_err(io::Error::other)? != tip
                || native.palw_producer_read_generation_v1() != Some(generation)
                || status.epoch != before.epoch
                || !stable
                || status.active.is_some()
                || status.utxos_started
                || status.utxos_imported
                || native.is_consensus_in_transitional_ibd_state()
            {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            Ok(())
        };
        current()?;
        let view = (tip, before.epoch, generation);
        if !self.income.needs_observation(view) {
            return Ok(false);
        }
        let observe = |policy: &Self, action: Hash64| -> io::Result<SpendRead> {
            if policy.income.checked_jobs.contains(&action) {
                return Ok(SpendRead::SelectedJob);
            }
            let record = policy.reservations.get(&action).ok_or_else(|| invalid("missing income reservation"))?;
            let point = *record.sources.first().ok_or_else(|| invalid("missing reinvestment input"))?;
            let proof = policy.income.proof(point).ok_or_else(|| invalid("missing retained reinvestment origin"))?;
            let tx = match original_state(root, action, record.binding)? {
                OriginalState::Unsigned | OriginalState::IntentOnly => None,
                OriginalState::Signed(tx) | OriginalState::DispatchUnknown(tx) => Some(tx),
            };
            let Some(tx) = tx else {
                if bounded_packet(&root.join(policy.reinvestment_name(action)?), MAX_INCOME_BYTES).map_err(journal_error)?.is_some() {
                    return Err(invalid("SigningStateUncertain: missing original signed reinvestment"));
                }
                return Ok(SpendRead::Unconfirmed);
            };
            let historical = policy.reinvestment_evidence(root, record, &tx, None)?;
            if let Some(offer) = job::offer_hint(&tx.payload)? {
                return policy.observe_job_payment(
                    root, native, config, view, record, &tx, proof, &offer, &current,
                );
            }
            // Non-Job carriers only keep historical expenditure evidence.
            if historical {
                return Ok(SpendRead::Observed);
            }
            let change = TransactionOutpoint::new(tx.id(), 0);
            match coins::check(native, point, change, &tx.outputs[0], &current)? {
                coins::State::Matched => (),
                coins::State::Unconfirmed => return Ok(SpendRead::Unconfirmed),
                coins::State::Waiting => return Ok(SpendRead::Pending { continues: false }),
            }
            // Only the original income's typed history walk can ask for
            // another slot. A journal error must never become a retry hint.
            let origin = policy.spent_income_selected(native, config, tip, proof).map(Some);
            match origin_result(origin, &current, |e| native.palw_service_history_continues_v1(e))? {
                (Some(true), _) => (),
                (Some(false), _) => return Ok(SpendRead::Unconfirmed),
                (None, continues) => return Ok(SpendRead::Pending { continues }),
            }
            let mut root_at_tip = None;
            native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
                if root_at_tip.replace(state.state_root()).is_some() {
                    return Err(invalid("repeated reinvestment state observation"));
                }
                Ok(())
            })?;
            let root_at_tip = root_at_tip.ok_or(io::ErrorKind::WouldBlock)?;
            current()?;
            policy.reinvestment_evidence(root, record, &tx, Some((tip, root_at_tip, before.epoch)))?;
            Ok(SpendRead::Observed)
        };
        self.observe_spend_pass(before.epoch, observe)?;
        current()?;
        Ok(true)
    }

    fn observe_spend_pass(&mut self, epoch: u64, mut observe: impl FnMut(&Self, Hash64) -> io::Result<SpendRead>) -> io::Result<()> {
        let mut first = None;
        let mut pending = false;
        for _ in 0..self.income.observations.len().min(2) {
            let action = self.income.spend_turn(epoch, first).ok_or_else(|| invalid("missing income observation"))?;
            first = Some(action);
            let read = match observe(self, action) {
                Ok(read) => read,
                Err(error) => {
                    self.income.finish_spend(epoch, action, SpendRead::Unconfirmed)?;
                    return Err(error);
                }
            };
            pending |= matches!(read, SpendRead::Pending { .. });
            if matches!(read, SpendRead::SelectedJob) {
                self.income.checked_jobs.insert(action);
            }
            self.income.finish_spend(epoch, action, read)?;
        }
        if pending {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{fixture, record, save};
    use super::*;
    use kaspa_consensus_core::palw_autonomous_income::ServiceIncomeEventV1;

    pub(super) fn open(root: &Path, count: u32, limit: u64) -> io::Result<Policy> {
        let (_, key, mut terms) = fixture();
        terms.gc2_profile = Some(Hash64::from_u64_word(11));
        terms.service_income =
            Some(ServiceIncomeAuthorityV1 { from_block: Hash64::from_u64_word(10), maximum_outputs: count, maximum_sompi: limit });
        save(root, &key, &terms);
        Policy::open(root, terms.genesis, terms.fee_plan, &key.verification_key)?.ok_or_else(|| invalid("missing test policy"))
    }

    pub(super) fn proof(policy: &Policy, n: u64, sompi: u64) -> NativeServiceIncomeV1 {
        let h = Hash64::from_u64_word;
        let recipient = policy.terms.payer;
        let allocation_block = h(n + 1);
        NativeServiceIncomeV1 {
            genesis: policy.terms.genesis,
            recipient,
            allocation_block,
            allocation_root: h(n + 2),
            payment_block: h(n + 3),
            outpoint: TransactionOutpoint::new(h(n), 0),
            sompi,
            utxo_daa: 14,
            events: vec![ServiceIncomeEventV1 {
                claim: h(n + 4),
                work: h(n + 5),
                protocol_profile: policy.terms.gc2_profile.unwrap(),
                award: h(n + 6),
                original_funding: TransactionOutpoint::new(h(n + 7), 0),
                allocated_at: allocation_block,
                allocated_daa: 13,
                recipient,
                sompi,
            }],
        }
    }

    fn stage(policy: &mut Policy, n: u64) -> Reservation {
        let mut row = record(n);
        row.admitted_daa = 15;
        row.fee_sompi = 50;
        row.source_class = SourceClass::EarnedServiceIncome;
        let proof = proof(policy, n, row.input_sompi);
        assert!(policy.eligible_income(&proof, &|_| false, |_| Ok(true)).unwrap());
        policy.income.stage(Preview { action: row.action, tip: row.selected_tip, epoch: row.import_epoch, proof });
        row
    }

    #[test]
    fn committed_job_replays_exact_income_only_once_and_rejects_a_substitution() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let mut p = open(root, 1, 1000)?;
        let row = stage(&mut p, 20);
        let id = p.job_income(&row)?;
        assert!(id.is_some());
        p.stage_job_income(root, &row, id)?;
        drop(p);
        let mut restored = open(root, 1, 1000)?;
        assert_eq!(restored.income.total, 0);
        let mut wrong = row.clone();
        wrong.sources = record(21).sources;
        assert!(restored.restore_job_income(root, &wrong, id).is_err());
        restored.restore_job_income(root, &row, id)?;
        drop(restored);
        let mut restored = open(root, 1, 1000)?;
        restored.restore_job_income(root, &row, id)?;
        assert_eq!((restored.income.receipts.len(), restored.income.total), (1, 1000));
        assert!(restored.restore_job_income(root, &row, None).is_err());
        Ok(())
    }

    #[test]
    fn prepared_income_recovers_only_the_exact_unwritten_suffix() -> io::Result<()> {
        let tmp=tempfile::tempdir()?;
        let root=tmp.path();
        let mut p=open(root,2,2000)?;
        let records=[stage(&mut p,20),stage(&mut p,30)];
        let image=p.income_image(&records)?;
        assert_eq!(image.len(),2);
        let id=p.id;
        drop(p);
        std::fs::write(root.join(format!("autonomous-income-{id}-0")),&image[0].1)?;
        let mut restored=open(root,2,2000)?;
        assert_eq!(restored.income.total,1000);
        let mut wrong=image.clone();
        wrong.swap(0,1);
        assert!(restored.validate_income_image(root,&records,&wrong).is_err());
        assert_eq!((restored.income.receipts.len(), restored.income.total), (1, 1000));
        let mut wrong = image.clone();
        wrong.push(image[1].clone());
        assert!(restored.validate_income_image(root,&records,&wrong).is_err());
        let mut wrong=image.clone();
        wrong[0].1[0]^=1;
        assert!(restored.validate_income_image(root,&records,&wrong).is_err());
        restored.validate_income_image(root,&records,&image)?;
        assert_eq!((restored.income.receipts.len(),restored.income.total),(2,2000));
        let group=super::super::group::encode(id,0,&records)?;
        restored.restore_group(0,&group,false)?;
        assert_eq!((restored.reserved_fees,restored.reserved_input),(100,2000));
        assert!(restored.restore_group(0,&group,false).is_err());
        assert_eq!((restored.reserved_fees,restored.reserved_input),(100,2000));
        Ok(())
    }

    #[test]
    fn discarded_quotes_and_restarts_never_charge_the_only_income_slot() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut policy = open(root, 1, 1000).unwrap();
        let path = root.join(format!("autonomous-income-{}-0", policy.id));
        let old = stage(&mut policy, 20);
        assert!(policy.income.owns(old.sources[0], 1000, 1));
        assert!(policy.income.proof(old.sources[0]).is_none());
        assert!(policy.income.track(&old).is_err());
        policy.income.save(root, policy.id).unwrap();
        let mut restarted = open(root, 1, 1000).unwrap();
        assert_eq!(restarted.commit_income(root, &[old]).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        let live = stage(&mut restarted, 30);
        let mut stale = live.clone();
        stale.selected_tip = Hash64::from_u64_word(99);
        assert!(restarted.commit_income(root, &[stale]).is_err());
        let mut stale = live.clone();
        stale.import_epoch += 1;
        assert!(restarted.commit_income(root, &[stale]).is_err());
        let mut stale = live.clone();
        stale.action = Hash64::from_u64_word(99);
        assert!(restarted.commit_income(root, &[stale]).is_err());
        assert!(!path.exists());
        assert_eq!(restarted.income.total, 0);
        restarted.commit_income(root, std::slice::from_ref(&live)).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        // Simulate an interruption before the corresponding reservation append.
        let mut recovered = open(root, 1, 1000).unwrap();
        assert_eq!(recovered.income.total, 1000);
        assert!(recovered.income.previews.is_empty());
        assert!(!recovered.income_fits(&proof(&recovered, 40, 1000)).unwrap());
        recovered.commit_income(root, std::slice::from_ref(&live)).unwrap();
        assert_eq!(recovered.income.total, 1000);
        assert_eq!(std::fs::read(path).unwrap(), bytes);
        std::fs::write(root.join(format!("autonomous-reservation-{}-0", recovered.id)), borsh::to_vec(&live).unwrap()).unwrap();
        let mut reserved = open(root, 1, 1000).unwrap();
        // A preview or an interrupted receipt append is not a debit. Only
        // the committed reservation blocks a new Job using the same coin.
        let overlapping = [live.sources[0], record(1).sources[0], record(2).sources[0], record(3).sources[0]];
        assert!(recovered.job_inputs_unreserved(overlapping));
        assert!(!reserved.job_inputs_unreserved(overlapping));
        let mut independent = overlapping;
        independent[0] = record(40).sources[0];
        assert!(reserved.job_inputs_unreserved(independent));
        let mut other = live;
        other.action = Hash64::from_u64_word(44);
        assert!(reserved.commit_income(root, &[other]).is_err());
        assert_eq!(reserved.income.actions.len(), 1);
        assert_eq!(reserved.income.total, 1000);
    }

    #[test]
    fn pooled_income_debits_one_slot_once_and_never_repairs_a_missing_or_aliased_receipt() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut policy = open(root, 2, 2000).unwrap();
        let mut row = stage(&mut policy, 20);
        let mut second = proof(&policy, 40, 650).events[0];
        let pooled = &mut policy.income.previews.back_mut().unwrap().proof;
        pooled.events[0].sompi = 350;
        second.allocated_at = pooled.allocation_block;
        pooled.events.push(second);
        pooled.check_bundle().unwrap();
        let original = borsh::to_vec(pooled).unwrap();
        policy.commit_income(root, std::slice::from_ref(&row)).unwrap();
        assert_eq!((policy.income.receipts.len(), policy.income.total), (1, 1000));
        let slot = |n: &str| root.join(format!("autonomous-income-{}-{n}", policy.id));
        std::fs::write(root.join(format!("autonomous-reservation-{}-0", policy.id)), borsh::to_vec(&row).unwrap()).unwrap();
        let mut restored = open(root, 2, 2000).unwrap();
        assert_eq!(restored.retained_income(root, row.sources[0]).unwrap().events.len(), 2);
        row.action = Hash64::from_u64_word(99);
        assert!(restored.commit_income(root, &[row.clone()]).is_err());
        assert_eq!((restored.income.actions.len(), restored.income.total), (1, 1000));
        for alias in ["00", "2", "1"] {
            std::fs::write(slot(alias), &original).unwrap();
            assert!(open(root, 2, 2000).is_err());
            std::fs::remove_file(slot(alias)).unwrap();
        }
        std::fs::remove_file(slot("0")).unwrap();
        assert!(restored.retained_income(root, row.sources[0]).is_err());
        assert!(open(root, 2, 2000).is_err());
        assert!(!slot("0").exists());
    }

    #[test]
    fn selected_jobs_remain_observable_across_payment_only_reorg_and_restart() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut policy = open(root, 2, 2000).unwrap();
        let rows = [stage(&mut policy, 20), stage(&mut policy, 30)];
        policy.commit_income(root, &rows).unwrap();
        let name = format!("autonomous-reservation-{}-0", policy.id);
        std::fs::write(root.join(name), group::encode(policy.id, 0, &rows).unwrap()).unwrap();
        let mut recovered = open(root, 2, 2000).unwrap();
        let original = recovered.reservations.clone();
        for pass in 0..4 {
            let view = (Hash64::from_u64_word(42), 4, pass);
            assert!(recovered.income.needs_observation(view));
            let mut visits = HashSet::new();
            let result = recovered.observe_spend_pass(4, |_, action| {
                assert!(visits.insert(action));
                Ok(match (pass, action == rows[0].action) {
                    (1, true) => SpendRead::Unconfirmed,
                    (2, true) => SpendRead::Pending { continues: false },
                    _ => SpendRead::SelectedJob,
                })
            });
            assert_eq!(visits.len(), 2);
            if pass == 2 {
                assert_eq!(result.unwrap_err().kind(), io::ErrorKind::WouldBlock);
                recovered.income.save(root, recovered.id).unwrap();
                recovered = open(root, 2, 2000).unwrap();
            } else {
                result.unwrap();
            }
            assert_eq!(recovered.income.needs_observation(view), matches!(pass, 1 | 2));
            assert_eq!(recovered.reservations, original);
            assert_eq!(recovered.income.observations.len(), 2);
            assert_eq!(recovered.income.total, 2000);
            assert_eq!(recovered.income.actions.len(), 2);
        }
    }

    #[test]
    fn second_probe_miss_drops_only_the_exact_unreserved_hint() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut policy = open(root, 2, 2000).unwrap();
        let a = stage(&mut policy, 20);
        let b = stage(&mut policy, 30);
        let tail = Hash64::from_u64_word(41);
        policy.income.pending.push_back(tail);
        policy.discard_income_preview(root, a.action, b.sources[0]).unwrap();
        assert_eq!(policy.income.previews.len(), 2);
        policy.discard_income_preview(root, a.action, a.sources[0]).unwrap();
        assert_eq!(policy.income.pending.front(), Some(&tail));
        assert_eq!(policy.check_income_group(&[a]).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        policy.check_income_group(&[b]).unwrap();
        assert_eq!(policy.income.total, 0);
        assert!(!policy.income.discover_next);
    }

    #[test]
    fn second_probe_miss_yields_discovery_across_restart_without_refunding_a_receipt() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut policy = open(root, 2, 2000).unwrap();
        let row = stage(&mut policy, 20);
        let point = row.sources[0];
        policy.commit_income(root, std::slice::from_ref(&row)).unwrap();
        let path = root.join(format!("autonomous-income-{}-0", policy.id));
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(policy.income.next_receipt(), Some(point));
        policy.discard_income_preview(root, row.action, point).unwrap();
        let mut reopened = open(root, 2, 2000).unwrap();
        assert_eq!(reopened.income.receipt_attempts(true), 0);
        assert_eq!(reopened.income.receipt_attempts(true), 1);
        assert_eq!(reopened.income.total, 1000);
        assert_eq!(std::fs::read(path).unwrap(), bytes);
        std::fs::write(root.join(format!("autonomous-reservation-{}-0", policy.id)), borsh::to_vec(&row).unwrap()).unwrap();
        let mut bound = open(root, 2, 2000).unwrap();
        for action in [row.action, record(30).action] {
            assert_eq!(bound.discard_income_preview(root, action, point).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
        assert_eq!(bound.income.actions.get(&(point.transaction_id, point.index)), Some(&row.action));
        assert_eq!(bound.income.total, 1000);
    }

    #[test]
    fn overwritten_or_evicted_preview_must_be_quoted_again() {
        let dir = tempfile::tempdir().unwrap();
        let mut policy = open(dir.path(), 1, 1000).unwrap();
        let old = stage(&mut policy, 20);
        let mut replacement = policy.income.previews.pop_front().unwrap();
        replacement.action = Hash64::from_u64_word(99);
        policy.income.stage(replacement);
        assert_eq!(policy.check_income_group(std::slice::from_ref(&old)).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        let first = stage(&mut policy, 30);
        for index in 0..group::MAX_BOOKING {
            stage(&mut policy, 100 + index as u64);
        }
        assert_eq!(policy.income.previews.len(), group::MAX_BOOKING);
        assert_eq!(policy.commit_income(dir.path(), &[first]).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(policy.income.total, 0);
        assert!(policy.income.receipts.is_empty());
    }

    #[test]
    fn group_quotes_count_only_used_sources_and_check_all_rows_before_append() {
        for (count, amount) in [(1, 2000), (2, 1999), (2, 2000)] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let mut policy = open(root, count, amount).unwrap();
            let a = stage(&mut policy, 20);
            let b = stage(&mut policy, 30);
            let authority = policy.terms.service_income.unwrap();
            let used = HashSet::from([a.sources[0]]);
            assert_eq!(policy.discovery_room(authority, None), (count as usize, amount));
            assert_eq!(policy.discovery_room(authority, Some(&used)), (count as usize - 1, amount - 1000));
            assert!(policy.commit_income(root, &[a.clone(), a.clone()]).is_err());
            let path = root.join(format!("autonomous-income-{}-0", policy.id));
            let rows = [a, b];
            if count == 1 || amount < 2000 {
                assert_eq!(policy.commit_income(root, &rows).unwrap_err().kind(), io::ErrorKind::WouldBlock);
                assert_eq!(policy.income.total, 0);
                assert!(!path.exists());
                continue;
            }
            policy.preflight_members(&rows).unwrap();
            policy.commit_income(root, &rows).unwrap();
            assert!(policy.income.previews.is_empty());
            assert_eq!(policy.income.total, 2000);
            std::fs::write(root.join(format!("autonomous-reservation-{}-0", policy.id)), group::encode(policy.id, 0, &rows).unwrap()).unwrap();
            let restored = open(root, count, amount).unwrap();
            assert_eq!(restored.income.total, 2000);
            assert_eq!(restored.income.actions.len(), 2);
            assert_eq!(restored.reservations.len(), 2);
        }
    }

    #[test]
    fn payment_only_reorg_disables_just_the_held_income_until_exact_restoration() -> io::Result<()> {
        struct Payments(Vec<NativeServiceIncomeV1>);
        impl ConsensusApi for Payments {
            fn palw_gc2_checked_ancestor_v1(&self, _: Hash64, _: Hash64) -> io::Result<bool> { Ok(true) }
            fn palw_autonomous_service_income_v1(&self, _: Hash64, block: Hash64, payer: Hash64)
                -> io::Result<Option<NativeServiceIncomeV1>>
            {
                Ok(self.0.iter().find(|p| p.allocation_block == block && p.recipient == payer).cloned())
            }
        }
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let mut payer = open(root, 2, 2000)?;
        let a = stage(&mut payer, 20);
        let c = stage(&mut payer, 30);
        for row in [&a, &c] {
            let id = payer.job_income(row)?;
            payer.stage_job_income(root, row, id)?;
            payer.restore_job_income(root, row, id)?;
            payer.remember_job_cost(row)?;
        }
        let prior = payer.retained_income(root, a.sources[0])?;
        let other = payer.retained_income(root, c.sources[0])?;
        let tip = Hash64::from_u64_word(90);
        let mut view = Payments(vec![other.clone()]);
        assert!(!payer.receipt_live(&view, tip, prior)?);
        assert!(payer.receipt_live(&view, tip, other)?);
        view.0.push(prior.clone());
        view.0[1].payment_block = tip;
        assert!(!payer.receipt_live(&view, tip, prior)?);
        view.0[1] = prior.clone();
        assert!(payer.receipt_live(&view, tip, prior)?);
        assert_eq!(payer.usage(None).actions, 2);
        Ok(())
    }

    struct PinnedView {
        tip: Hash64,
        ibd: bool,
        from: Hash64,
    }

    impl ConsensusApi for PinnedView {
        fn get_sink(&self) -> Hash64 { self.tip }
        fn is_consensus_in_transitional_ibd_state(&self) -> bool { self.ibd }
        fn pruning_import_status(&self) -> Result<
            (kaspa_consensus_core::pruning::PruningImportSessionStateV1, bool),
            kaspa_consensus_core::errors::pruning::PruningImportError,
        > {
            Ok((Default::default(), true))
        }
        fn palw_gc2_checked_ancestor_v1(&self, low: Hash64, allocation: Hash64) -> io::Result<bool> {
            if allocation == self.tip {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            Ok(low == self.from)
        }
    }

    #[test]
    fn only_a_fresh_action_can_skip_a_pending_source_in_the_same_view() {
        let h = Hash64::from_u64_word;
        let mut native = PinnedView { tip: h(20), ibd: false, from: h(10) };
        let pending = |view: &PinnedView, tip, epoch, fresh| {
            available_source::<TransactionOutpoint>(view, tip, epoch, fresh, Err(io::ErrorKind::WouldBlock.into()))
        };
        assert_eq!(pending(&native, h(20), 0, true).unwrap(), None);
        assert!(pending(&native, h(20), 0, false).is_err());
        assert!(pending(&native, h(21), 0, true).is_err());
        assert!(pending(&native, h(20), 1, true).is_err());
        assert!(available_source::<TransactionOutpoint>(&native, h(20), 0, true, Err(invalid("bad original"))).is_err());
        native.ibd = true;
        assert!(pending(&native, h(20), 0, true).is_err());
    }

    #[test]
    fn spent_income_and_change_keep_the_signed_anchor_after_reorg() {
        let temp = tempfile::tempdir().unwrap();
        let policy = open(temp.path(), 1, 100).unwrap();
        let proof = proof(&policy, 20, 100);
        let (config, _, _) = fixture();
        let h = Hash64::from_u64_word;
        let view = PinnedView { tip: h(50), ibd: false, from: h(9) };
        // A different ancestry must fail before the native payout lookup.
        assert!(!policy.receipt_live(&view, view.tip, &proof).unwrap());
        assert!(!policy.spent_income_selected(&view, &config, view.tip, &proof).unwrap());
        let selected = PinnedView { from: h(10), ..view };
        assert!(policy.income_anchor_selected(&selected, proof.allocation_block).unwrap());
        assert_eq!(policy.income_anchor_selected(&selected, selected.tip).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    fn a_pending_retained_output_cannot_starve_discovery_or_later_receipts() {
        let temp = tempfile::tempdir().unwrap();
        let mut policy = open(temp.path(), 3, 300).unwrap();
        for n in [20, 30] {
            let row = proof(&policy, n, 100);
            policy.admit_income_candidate(temp.path(), row, &|_| false, |_| Ok(true)).unwrap();
        }
        let mut restored = open(temp.path(), 3, 300).unwrap();
        let book = &mut restored.income;
        assert_eq!(book.receipt_attempts(true), 2);
        let first = book.next_receipt().unwrap();
        book.discover_next = true;
        assert_eq!(book.receipt_attempts(true), 0);
        assert_eq!(book.receipt_attempts(true), 2);
        assert_ne!(book.next_receipt().unwrap(), first);
        book.discover_next = true;
        assert_eq!(book.receipt_attempts(false), 2);
        assert_eq!(book.next_receipt().unwrap(), first);
    }

    #[test]
    fn history_hold_does_not_hide_a_view_change_or_a_permanent_failure() {
        let wait = || Err::<Option<u64>, _>(io::Error::from(io::ErrorKind::WouldBlock));
        let changed = || Err(io::Error::from(io::ErrorKind::WouldBlock));
        assert_eq!(origin_result(wait(), || Ok(()), |_| true).unwrap(), (None, true));
        assert_eq!(origin_result(wait(), || Ok(()), |_| false).unwrap(), (None, false));
        assert_eq!(origin_result(wait(), changed, |_| panic!("mixed publication")).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(origin_result(Ok(Some(1)), changed, |_| unreachable!()).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        let bad = Err::<Option<u64>, _>(io::Error::from(io::ErrorKind::InvalidData));
        assert_eq!(origin_result(bad, changed, |_| unreachable!()).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn retained_walk_survives_restart_without_consuming_discovery_or_other_receipts() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let mut policy = open(root, 3, 300).unwrap();
        for n in [20, 30] {
            let row = proof(&policy, n, 100);
            policy.admit_income_candidate(root, row, &|_| false, |_| Ok(true)).unwrap();
        }
        let book = &mut policy.income;
        let first = book.next_receipt().unwrap();
        book.finish_retained(4, first, true);
        assert_eq!(book.retained_turn(4), None);
        let second = book.next_receipt().unwrap();
        assert_ne!(first, second);
        book.finish_retained(4, second, true);
        book.discover_next = true;
        book.save(root, policy.id).unwrap();
        drop(policy);
        let mut restored = open(root, 3, 300).unwrap();
        let book = &mut restored.income;
        assert_eq!(book.receipt_attempts(true), 0);
        assert_eq!(book.receipt_attempts(true), 2);
        let cursor = book.receipt_cursor;
        assert_eq!(book.retained_turn(4), Some(first));
        assert_eq!(book.receipt_cursor, cursor);
        book.finish_retained(4, first, false);
        assert_eq!(book.next_receipt(), Some(first));
        assert_eq!(book.retained_turn(4), None);
        assert_eq!(book.retained_turn(4), Some(second));
        assert_eq!(book.retained_turn(5), None);
        assert_eq!(book.retained_turn(5), None);
        assert_eq!((book.receipts.len(), book.total), (2, 200));
        assert!(book.previews.is_empty() && book.actions.is_empty());
    }

    #[test]
    fn single_slot_survives_busy_dust_and_oversized_receipts_then_restarts() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut policy = open(root, 1, 100).unwrap();
        let path = root.join(format!("autonomous-income-{}-0", policy.id));
        for (n, value, busy) in [(20, 100, true), (30, 1, false), (40, 101, false)] {
            let row = proof(&policy, n, value);
            assert!(policy.admit_income_candidate(root, row, &|_| busy, |p| Ok(p.sompi > 10)).unwrap().is_none());
            assert!(!path.exists());
            assert_eq!(policy.income.total, 0);
        }
        let row = proof(&policy, 50, 100);
        assert_eq!(policy.admit_income_candidate(root, row.clone(), &|_| false, |_| Ok(true)).unwrap(), Some(row.outpoint));
        assert_eq!(std::fs::read(&path).unwrap(), borsh::to_vec(&row).unwrap());
        let mut restored = open(root, 1, 100).unwrap();
        assert_eq!(restored.income.proof(row.outpoint), Some(&row));
        assert_eq!(restored.income.total, 100);
        assert_eq!(restored.admit_income_candidate(root, row.clone(), &|_| false, |_| panic!()).unwrap(), None);
        let mut changed = row.clone();
        changed.utxo_daa += 1;
        assert_eq!(restored.admit_income_candidate(root, changed.clone(), &|_| false, |_| panic!()).unwrap(), None);
        assert_eq!(restored.income.proof(row.outpoint), Some(&row));
        assert_eq!(restored.income.total, 100);
        changed.allocation_root = Hash64::from_u64_word(99);
        assert!(restored.admit_income_candidate(root, changed, &|_| false, |_| panic!()).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), borsh::to_vec(&row).unwrap());
    }

    #[test]
    fn invalid_origin_quote_failure_and_corrupt_restart_do_not_authorize_income() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut policy = open(root, 2, 100).unwrap();
        let path = root.join(format!("autonomous-income-{}-0", policy.id));
        let mut wrong = proof(&policy, 20, 50);
        wrong.events[0].protocol_profile = Hash64::from_u64_word(12);
        assert!(policy.admit_income_candidate(root, wrong, &|_| false, |_| panic!()).is_err());
        let row = proof(&policy, 30, 50);
        assert!(policy.admit_income_candidate(root, row, &|_| false, |_| Err(invalid("quote failed"))).is_err());
        assert!(!path.exists());
        assert_eq!(policy.income.total, 0);
        let oversized = proof(&policy, 40, 101);
        std::fs::write(&path, borsh::to_vec(&oversized).unwrap()).unwrap();
        assert!(open(root, 2, 100).is_err());
    }

    #[test]
    fn aggregate_overflow_skips_only_the_new_candidate() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut policy = open(root, 2, u64::MAX).unwrap();
        for (n, amount, expected) in [(20, u64::MAX - 3, true), (30, 4, false), (40, 3, true)] {
            let row = proof(&policy, n, amount);
            assert_eq!(policy.admit_income_candidate(root, row, &|_| false, |_| Ok(true)).unwrap().is_some(), expected);
        }
        assert_eq!(open(root, 2, u64::MAX).unwrap().income.total, u64::MAX);
    }

    #[test]
    fn income_retry_after_restart_requires_original_witness_and_drain_window() {
        use kaspa_consensus_core::{subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::TransactionInput};
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut policy = open(root, 1, 1000).unwrap();
        let origin = proof(&policy, 20, 1000);
        let point = origin.outpoint;
        let carrier = |point, witness| {
            let input = TransactionInput::new(point, vec![witness], 0, 1);
            Transaction::new(0, vec![input], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![4])
        };
        let tx = carrier(point, 1);
        policy.admit_income_candidate(root, origin, &|_| false, |_| Ok(true)).unwrap().unwrap();
        assert!(policy.check_income_send(root, &tx, 15).is_err());
        let mut r = record(20);
        r.source_class = SourceClass::EarnedServiceIncome;
        let file = root.join(format!("autonomous-reservation-{}-0", policy.id));
        std::fs::write(file, borsh::to_vec(&r).unwrap()).unwrap();
        let mut restored = open(root, 1, 1000).unwrap();
        restored.income.observations.clear();
        assert!(restored.check_income_send(root, &tx, 15).is_err());
        let bytes = borsh::to_vec(&tx).unwrap();
        let signed = [blake2b_simd::blake2b(&bytes).as_bytes(), bytes.as_slice()].concat();
        std::fs::write(root.join(format!("funded-action-{}.intent", r.action)), r.binding.as_byte_slice()).unwrap();
        std::fs::write(root.join(format!("funded-action-{}.signed", r.action)), signed).unwrap();
        restored.check_income_send(root, &tx, 10).unwrap();
        restored.check_income_send(root, &tx, 30).unwrap();
        assert!(restored.check_income_send(root, &tx, 9).is_err());
        assert!(restored.check_income_send(root, &tx, 31).is_err());
        assert!(restored.check_income_send(root, &carrier(point, 2), 15).is_err());
        restored.check_income_send(root, &carrier(record(1).sources[0], 1), 31).unwrap();
    }

    #[test]
    fn issuance_income_keeps_one_original_reinvestment_before_change_reuse() {
        use kaspa_consensus_core::{
            mldsa87_primitives::p2pkh_mldsa87_spk,
            subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
            tx::{TransactionInput, TransactionOutput},
        };
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let h = Hash64::from_u64_word;
        let mut policy = open(root, 1, 1000).unwrap();
        let mut origin = proof(&policy, 20, 1000);
        origin.events[0].award = origin.allocation_block;
        let point = origin.outpoint;
        assert_eq!(policy.admit_income_candidate(root, origin.clone(), &|_| false, |_| Ok(true)).unwrap(), Some(point));
        let mut row = record(20);
        row.admitted_daa = 15;
        row.source_class = SourceClass::EarnedServiceIncome;
        let file = root.join(format!("autonomous-reservation-{}-0", policy.id));
        std::fs::write(file, borsh::to_vec(&row).unwrap()).unwrap();
        let mut restored = open(root, 1, 1000).unwrap();
        let carrier = |value| {
            let input = TransactionInput::new(point, vec![1], 0, 1);
            let output = TransactionOutput::new(value, p2pkh_mldsa87_spk(&restored.terms.payer.as_bytes()));
            Transaction::new(0, vec![input], vec![output], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![4])
        };
        let tx = carrier(900);
        let view = Some((h(70), h(71), 2));
        let path = root.join(restored.reinvestment_name(row.action).unwrap());
        assert!(!restored.reinvestment_evidence(root, &row, &tx, None).unwrap());
        assert!(restored.reinvestment_evidence(root, &row, &carrier(899), view).is_err());
        assert!(!path.exists());
        assert!(restored.reinvestment_evidence(root, &row, &tx, view).unwrap());
        let bytes = std::fs::read(&path).unwrap();
        let expected: ObservationV1 = (
            1, restored.id, row.action, origin.id().unwrap(), point, tx.id(), 100,
            TransactionOutpoint::new(tx.id(), 0), 900, h(70), h(71), 2,
        );
        assert_eq!(bytes, borsh::to_vec(&expected).unwrap());
        assert!(restored.reinvestment_evidence(root, &row, &tx, Some((h(72), h(73), 3))).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert!(open(root, 1, 1000).unwrap().reinvestment_evidence(root, &row, &tx, None).unwrap());
        let later = proof(&restored, 30, 1000);
        assert_eq!(restored.admit_income_candidate(root, later, &|_| false, |_| panic!()).unwrap(), None);
        assert_eq!(restored.income.total, 1000);
        let mut changed = expected;
        changed.3 = h(74);
        std::fs::write(path, borsh::to_vec(&changed).unwrap()).unwrap();
        assert!(restored.reinvestment_evidence(root, &row, &tx, None).is_err());
    }

    #[test]
    fn spent_origin_progress_preserves_two_distinct_visits_and_completes_beyond_four_slots() {
        let tmp = tempfile::tempdir().unwrap();
        let mut policy = open(tmp.path(), 1, 1000).unwrap();
        let ids: Vec<_> = (1..=9).map(Hash64::from_u64_word).collect();
        policy.income.observations = ids.iter().copied().collect();
        let mut active = VecDeque::<(Hash64, usize)>::new();
        let mut completed = HashSet::new();
        for _ in 0..120 {
            let count = policy.income.observations.len().min(2);
            let mut visits = HashSet::new();
            let result = policy.observe_spend_pass(7, |_, action| {
                assert!(visits.insert(action) && !completed.contains(&action));
                let n = active.iter().position(|(id, _)| *id == action)
                    .and_then(|i| active.remove(i)).map_or(1, |(_, n)| n + 1);
                if n == 6 {
                    assert!(completed.insert(action));
                    return Ok(SpendRead::Observed);
                }
                if active.len() == 4 { active.pop_front(); }
                active.push_back((action, n));
                Ok(SpendRead::Pending { continues: true })
            });
            assert_eq!(visits.len(), count);
            if let Err(error) = result { assert_eq!(error.kind(), io::ErrorKind::WouldBlock); }
            if policy.income.observations.is_empty() { break; }
        }
        assert_eq!(completed.len(), ids.len());
        assert!(policy.income.observations.is_empty() && policy.income.actions.is_empty() && policy.income.total == 0);
    }

    #[test]
    fn a_plain_coin_wait_keeps_the_first_payment_and_retires_the_independent_second() {
        let tmp = tempfile::tempdir().unwrap();
        let mut policy = open(tmp.path(), 2, 2000).unwrap();
        let h = Hash64::from_u64_word;
        policy.income.observations = VecDeque::from([h(1), h(2)]);
        let mut visited = Vec::new();
        let pass = policy.observe_spend_pass(3, |_, action| {
            visited.push(action);
            if action == h(1) { return Ok(SpendRead::Pending { continues: false }); }
            Ok(SpendRead::Observed)
        });
        assert_eq!(pass.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(visited, [h(1), h(2)]);
        assert_eq!(policy.income.observations, VecDeque::from([h(1)]));
        policy.observe_spend_pass(3, |_, action| {
            assert_eq!(action, h(1));
            Ok(SpendRead::Observed)
        }).unwrap();
        assert!(policy.income.observations.is_empty());
    }

    #[test]
    fn pending_spend_does_not_hide_second_journal_error_or_repeat_plain_wait() {
        let tmp = tempfile::tempdir().unwrap();
        let mut policy = open(tmp.path(), 1, 1000).unwrap();
        let h = Hash64::from_u64_word;
        policy.income.observations = (1..=5).map(h).collect();
        let error = policy.observe_spend_pass(3, |_, action| {
            if action == h(1) { return Ok(SpendRead::Pending { continues: false }); }
            assert_eq!(action, h(2));
            Err(invalid("journal conflict"))
        }).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        let mut visited = Vec::new();
        policy.observe_spend_pass(3, |_, action| {
            visited.push(action);
            Ok(SpendRead::Unconfirmed)
        }).unwrap();
        assert_eq!(visited, [h(3), h(4)]);
    }

    #[test]
    fn restored_observations_rotate_past_two_pending_actions() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut policy = open(root, 3, 3000).unwrap();
        for (index, n) in [20, 30, 40].into_iter().enumerate() {
            let row = proof(&policy, n, 1000);
            policy.admit_income_candidate(root, row, &|_| false, |_| Ok(true)).unwrap().unwrap();
            let mut reservation = record(n);
            reservation.source_class = SourceClass::EarnedServiceIncome;
            reservation.fee_sompi = 40;
            reservation.admitted_daa = 15;
            let name = format!("autonomous-reservation-{}-{index}", policy.id);
            std::fs::write(root.join(name), borsh::to_vec(&reservation).unwrap()).unwrap();
        }
        let mut restored = open(root, 3, 3000).unwrap();
        let mut reader = open(root, 3, 3000).unwrap();
        let original = (reader.reservations.clone(), reader.income.total);
        assert_eq!(reader.income.next_observation(), Some(record(20).action));
        assert_eq!(reader.income.next_observation(), Some(record(30).action));
        let first = reader.income.next_receipt().unwrap();
        reader.income.save(root, reader.id).unwrap();
        let mut later = open(root, 3, 3000).unwrap();
        assert_eq!(later.income.next_observation(), Some(record(40).action));
        assert_ne!(later.income.next_receipt().unwrap(), first);
        assert_eq!((later.reservations, later.income.total), original);
        let pending = &mut restored.income;
        for n in [20, 30, 40] {
            assert_eq!(pending.next_observation(), Some(record(n).action));
        }
        assert_eq!(pending.observations.pop_back(), Some(record(40).action));
        assert_eq!(pending.next_observation(), Some(record(20).action));
        assert_eq!(pending.next_observation(), Some(record(30).action));
    }
}
