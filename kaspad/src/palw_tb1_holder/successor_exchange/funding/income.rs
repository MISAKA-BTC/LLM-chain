//! Realized income is separate from initial authority and wallet change.
//! This module only accepts complete bundles returned by the own native reader.
use super::*;
use kaspa_consensus_core::{api::ConsensusApi, palw_autonomous_income::NativeServiceIncomeV1};
use std::collections::VecDeque;

const MAX_INCOME_BYTES: usize = 64 << 10;

#[derive(Default)]
pub(super) struct Book {
    receipts: BTreeMap<(Hash64, u32), NativeServiceIncomeV1>,
    total: u64,
    cursor: Option<Hash64>,
    pending: VecDeque<Hash64>,
}
impl Book {
    pub(super) fn proof(&self, point: TransactionOutpoint) -> Option<&NativeServiceIncomeV1> {
        self.receipts.get(&(point.transaction_id, point.index))
    }

    pub(super) fn owns(&self, point: TransactionOutpoint, amount: u64, count: usize) -> bool {
        count == 1 && self.receipts.get(&(point.transaction_id, point.index)).is_some_and(|proof| proof.sompi == amount)
    }
}

impl Policy {
    fn check_income(&self, proof: &NativeServiceIncomeV1) -> io::Result<()> {
        let authority = self.terms.service_income.ok_or_else(|| invalid("new service income lacks signed redeployment authority"))?;
        proof.check_bundle()?;
        if proof.genesis != self.terms.genesis
            || proof.recipient != self.terms.payer
            || proof.events.iter().any(|event| Some(event.protocol_profile) != self.terms.gc2_profile)
            || self.terms.authorized_sources.contains(&proof.outpoint)
            || self.income.receipts.contains_key(&(proof.outpoint.transaction_id, proof.outpoint.index))
            || self.income.receipts.len() >= authority.maximum_outputs as usize
            || self.income.total.checked_add(proof.sompi).is_none_or(|total| total > authority.maximum_sompi)
        {
            return Err(invalid("service income bundle is duplicate, outside authority or exceeds the finite reinvestment budget"));
        }
        Ok(())
    }

    fn add_income(&mut self, proof: NativeServiceIncomeV1) -> io::Result<()> {
        self.income.total = self.income.total.checked_add(proof.sompi).ok_or_else(|| invalid("income sum overflow"))?;
        self.income.receipts.insert((proof.outpoint.transaction_id, proof.outpoint.index), proof);
        Ok(())
    }

    pub(super) fn restore_income(&mut self, root: &Path) -> io::Result<()> {
        let Some(authority) = self.terms.service_income else { return Ok(()) };
        let mut missing = false;
        for index in 0..authority.maximum_outputs as usize {
            let name = format!("autonomous-income-{}-{index}", self.id);
            match bounded_packet(&root.join(name), MAX_INCOME_BYTES)? {
                Some(raw) => {
                    if missing {
                        return Err(invalid("SigningStateUncertain: income journal has a gap"));
                    }
                    let proof: NativeServiceIncomeV1 = borsh::from_slice(&raw)?;
                    self.check_income(&proof)?;
                    self.add_income(proof)?;
                }
                None => missing = true,
            }
        }
        Ok(())
    }

    fn receipt_live(&self, native: &dyn ConsensusApi, tip: Hash64, proof: &NativeServiceIncomeV1) -> io::Result<bool> {
        let authority = self.terms.service_income.ok_or_else(|| invalid("missing service income authority"))?;
        if !native.is_chain_ancestor_of(authority.from_block, proof.allocation_block).map_err(io::Error::other)? {
            return Ok(false);
        }
        Ok(native.palw_autonomous_service_income_v1(tip, proof.allocation_block, self.terms.payer)?.as_ref() == Some(proof))
    }

    /// Called only for an explicit service-income fee-plan row. A previously
    /// reserved action stays bound to its original output even after reorg.
    pub(in crate::palw_tb1_holder) fn select_income(
        &mut self,
        root: &Path,
        native: &dyn ConsensusApi,
        config: &Config,
        tip: Hash64,
        action: Hash64,
        spent: &impl Fn(TransactionOutpoint) -> bool,
    ) -> io::Result<Option<TransactionOutpoint>> {
        self.select_income_matching(root, native, config, tip, action, spent, |_| Ok(true))
    }

    pub(super) fn select_income_matching(
        &mut self,
        root: &Path,
        native: &dyn ConsensusApi,
        config: &Config,
        tip: Hash64,
        action: Hash64,
        spent: &impl Fn(TransactionOutpoint) -> bool,
        mut affordable: impl FnMut(TransactionOutpoint) -> io::Result<bool>,
    ) -> io::Result<Option<TransactionOutpoint>> {
        self.terms.check_params(&config.params)?;
        let authority = self.terms.service_income.ok_or_else(|| invalid("service-income row lacks signed source authority"))?;
        self.observe_reinvestment(root, native, config, tip)?;
        if let Some(record) = self.reservations.get(&action) {
            if record.source_class != SourceClass::EarnedServiceIncome || record.sources.len() != 1 {
                return Err(invalid("SigningStateUncertain: income action changed its original source class"));
            }
            let point = record.sources[0];
            let proof = self
                .income
                .receipts
                .get(&(point.transaction_id, point.index))
                .ok_or_else(|| invalid("SigningStateUncertain: reserved income proof is missing"))?;
            return Ok((!spent(point) && self.receipt_live(native, tip, proof)?).then_some(point));
        }
        let daa = native.get_virtual_daa_score();
        if !(self.terms.not_before_daa..self.terms.expires_daa).contains(&daa) {
            return Ok(None);
        }
        for proof in self.income.receipts.values() {
            if !spent(proof.outpoint)
                && !self.reservations.values().any(|row| row.sources.contains(&proof.outpoint))
                && affordable(proof.outpoint)?
                && self.receipt_live(native, tip, proof)?
            {
                return Ok(Some(proof.outpoint));
            }
        }
        if self.income.receipts.len() >= authority.maximum_outputs as usize {
            return Ok(None);
        }
        if self.income.pending.is_empty() {
            let (allocations, next) =
                kaspa_consensus_core::palw_autonomous_income::allocation_page(native, tip, self.terms.payer, self.income.cursor)?;
            self.income.cursor = next;
            self.income.pending.extend(allocations);
        }
        // One expensive provenance walk per service tick. Missing/immature
        // candidates are revisited on the next bounded custody-page walk.
        let Some(allocation) = self.income.pending.pop_front() else { return Ok(None) };
        if !native.is_chain_ancestor_of(authority.from_block, allocation).map_err(io::Error::other)? {
            return Ok(None);
        }
        let Some(proof) = native.palw_autonomous_service_income_v1(tip, allocation, self.terms.payer)? else { return Ok(None) };
        if self.income.receipts.contains_key(&(proof.outpoint.transaction_id, proof.outpoint.index)) {
            return Ok(None);
        }
        self.check_income(&proof)?;
        let raw = borsh::to_vec(&proof)?;
        if raw.len() > MAX_INCOME_BYTES {
            return Err(invalid("service income proof exceeds its journal bound"));
        }
        super::super::super::retain_once(root, &format!("autonomous-income-{}-{}", self.id, self.income.receipts.len()), &raw)?;
        let point = proof.outpoint;
        self.add_income(proof)?;
        Ok((!spent(point) && affordable(point)?).then_some(point))
    }

    /// Evidence of an actual accepted spend, not merely a signed or submitted
    /// transaction. Its exact change output must be in the native UTXO set and
    /// its earned input consumed. Own change never becomes another income row.
    pub(in crate::palw_tb1_holder) fn observe_reinvestment(
        &self,
        root: &Path,
        native: &dyn ConsensusApi,
        config: &Config,
        tip: Hash64,
    ) -> io::Result<()> {
        let (before, stable) = native.pruning_import_status().map_err(io::Error::other)?;
        if native.get_sink() != tip
            || !stable
            || before.active.is_some()
            || before.utxos_started
            || before.utxos_imported
            || native.is_consensus_in_transitional_ibd_state()
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let mut examined = 0;
        for record in self.reservations.values().filter(|row| row.source_class == SourceClass::EarnedServiceIncome) {
            let receipt_id = digest(&borsh::to_vec(&(b"MISAKA/reinvestment-observation/v1".as_slice(), self.id, record.action))?);
            let name = format!("autonomous-reinvested-{receipt_id}");
            if bounded_packet(&root.join(&name), MAX_INCOME_BYTES)?.is_some() {
                continue;
            }
            examined += 1;
            if examined > 2 {
                break;
            }
            let point = *record.sources.first().ok_or_else(|| invalid("missing reinvestment input"))?;
            let proof = self
                .income
                .receipts
                .get(&(point.transaction_id, point.index))
                .ok_or_else(|| invalid("missing retained reinvestment origin"))?;
            let Some(raw) = bounded_packet(&root.join(format!("funded-action-{}.signed", record.action)), 16 << 20)? else { continue };
            let (checksum, wire) = raw.split_first_chunk::<64>().ok_or_else(|| invalid("truncated signed reinvestment"))?;
            if checksum != blake2b_simd::blake2b(wire).as_bytes() {
                return Err(invalid("corrupt signed reinvestment"));
            }
            let tx: kaspa_consensus_core::tx::Transaction = borsh::from_slice(wire)?;
            if tx.inputs.len() != 1
                || tx.inputs[0].previous_outpoint != point
                || tx.outputs.len() != 1
                || tx.outputs[0].value
                    != record.input_sompi.checked_sub(record.fee_sompi).ok_or_else(|| invalid("invalid reinvestment fee"))?
                || kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&tx.outputs[0].script_public_key)
                    != Some(self.terms.payer)
            {
                return Err(invalid("signed reinvestment differs from its exact reserved source"));
            }
            if native.get_virtual_utxo_entry(point).is_some() {
                continue;
            }
            let change = TransactionOutpoint::new(tx.id(), 0);
            let Some(entry) = native.get_virtual_utxo_entry(change) else { continue };
            if entry.is_coinbase || entry.amount != tx.outputs[0].value || entry.script_public_key != tx.outputs[0].script_public_key {
                return Err(invalid("native reinvestment change differs from the signed spend"));
            }
            if !kaspa_consensus_core::palw_autonomous_income::recheck_spent_origin(native, &config.params, tip, proof)? {
                continue;
            }
            let mut root_at_tip = None;
            native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
                root_at_tip = Some(state.state_root());
                Ok(())
            })?;
            let root_at_tip = root_at_tip.ok_or(io::ErrorKind::WouldBlock)?;
            let (status, stable) = native.pruning_import_status().map_err(io::Error::other)?;
            if native.get_sink() != tip
                || status.epoch != before.epoch
                || !stable
                || status.active.is_some()
                || status.utxos_started
                || status.utxos_imported
                || native.is_consensus_in_transitional_ibd_state()
            {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            let receipt = borsh::to_vec(&(
                1u16,
                self.id,
                record.action,
                proof.id()?,
                point,
                tx.id(),
                record.fee_sompi,
                change,
                entry.amount,
                tip,
                root_at_tip,
                status.epoch,
            ))?;
            super::super::super::retain_once(root, &name, &receipt)?;
        }
        Ok(())
    }
}
