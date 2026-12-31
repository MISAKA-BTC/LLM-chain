//! Reuse of exact confirmed payer change is separately authorized. It is never
//! new income, and a native GC2/supplier source still needs its own spend quote.
use super::*;
use kaspa_consensus_core::{
    api::ConsensusApi,
    tx::{Transaction, UtxoEntry},
};

const MAX_CHANGE_BYTES: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct Candidate {
    point: TransactionOutpoint,
    amount: u64,
    parent_action: Hash64,
    parent_binding: Hash64,
    depth: u32,
}

#[derive(Default)]
pub(super) struct Book {
    candidates: BTreeMap<(Hash64, u32), Candidate>,
    total: u64,
}
impl Book {
    pub(super) fn points(&self) -> impl Iterator<Item = TransactionOutpoint> + '_ {
        self.candidates.values().map(|candidate| candidate.point)
    }
    pub(super) fn contains(&self, point: TransactionOutpoint) -> bool {
        self.candidates.contains_key(&(point.transaction_id, point.index))
    }
}
fn signed(root: &Path, action: Hash64) -> io::Result<Option<Transaction>> {
    let Some(raw) = bounded_packet(&root.join(format!("funded-action-{action}.signed")), 16 << 20)? else { return Ok(None) };
    let (checksum, body) = raw.split_first_chunk::<64>().ok_or_else(|| invalid("truncated signed change origin"))?;
    if checksum != blake2b_simd::blake2b(body).as_bytes() {
        return Err(invalid("corrupt signed change origin"));
    }
    Ok(Some(borsh::from_slice(body)?))
}
impl Policy {
    /// Follow the restored, signed change journal. Output zero on a change
    /// transaction does not identify the original fee pool.
    pub(super) fn is_from_seat_source(&self, point: TransactionOutpoint) -> io::Result<bool> {
        Ok(self.source_root(point)?.index == 0)
    }

    pub(super) fn source_root(&self, mut point: TransactionOutpoint) -> io::Result<TransactionOutpoint> {
        let bad = || invalid("invalid split ROLE funding ancestry");
        for _ in 0..=self.change.candidates.len() {
            if self.terms.authorized_sources.contains(&point) {
                return Ok(point);
            }
            let child = self.change.candidates.get(&(point.transaction_id, point.index)).ok_or_else(bad)?;
            let parent = self.reservations.get(&child.parent_action).ok_or_else(bad)?;
            let [input] = parent.sources.as_slice() else { return Err(bad()) };
            if parent.binding != child.parent_binding || parent.source_class != SourceClass::SpendableNative {
                return Err(bad());
            }
            point = *input;
        }
        Err(bad())
    }

    fn change_candidate(&self, action: Hash64, tx: &Transaction) -> io::Result<Candidate> {
        let parent = self.reservations.get(&action).ok_or_else(|| invalid("change origin has no reserved action"))?;
        if tx.inputs.len() != parent.sources.len()
            || tx.inputs.iter().map(|input| input.previous_outpoint).ne(parent.sources.iter().copied())
            || tx.outputs.len() != 1
            || tx.outputs[0].value == 0
            || tx.outputs[0].value
                != parent.input_sompi.checked_sub(parent.fee_sompi).ok_or_else(|| invalid("change origin fee overflow"))?
            || kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&tx.outputs[0].script_public_key)
                != Some(self.terms.change_recipient)
        {
            return Err(invalid("change origin differs from the exact reserved payer transaction"));
        }
        let mut depth = 0u32;
        for point in &parent.sources {
            if let Some(ancestor) = self.change.candidates.get(&(point.transaction_id, point.index)) {
                if ancestor.parent_action == action {
                    return Err(invalid("cyclic change ancestry"));
                }
                depth = depth.max(ancestor.depth);
            } else if !self.terms.authorized_sources.contains(point)
                && !self.income.owns(*point, parent.input_sompi, parent.sources.len())
            {
                return Err(invalid("change has no authorized root source"));
            }
        }
        Ok(Candidate {
            point: TransactionOutpoint::new(tx.id(), 0),
            amount: tx.outputs[0].value,
            parent_action: action,
            parent_binding: parent.binding,
            depth: depth.checked_add(1).ok_or_else(|| invalid("change depth overflow"))?,
        })
    }

    fn add_change(&mut self, value: Candidate) -> io::Result<()> {
        let authority = self.terms.confirmed_change.ok_or_else(|| invalid("change reuse lacks explicit authority"))?;
        if value.depth == 0
            || value.depth > authority.maximum_depth
            || self.terms.authorized_sources.contains(&value.point)
            || value.amount == 0
            || self.change.contains(value.point)
            || self.change.candidates.len() >= authority.maximum_outputs as usize
            || self.change.total.checked_add(value.amount).is_none_or(|total| total > authority.maximum_total_sompi)
        {
            return Err(invalid("confirmed change exceeds its separate finite authority"));
        }
        self.change.total += value.amount;
        self.change.candidates.insert((value.point.transaction_id, value.point.index), value);
        Ok(())
    }

    pub(super) fn restore_changes(&mut self, root: &Path) -> io::Result<()> {
        let Some(authority) = self.terms.confirmed_change else { return Ok(()) };
        let mut missing = false;
        for index in 0..authority.maximum_outputs {
            match bounded_packet(&root.join(format!("autonomous-change-{}-{index}", self.id)), MAX_CHANGE_BYTES)? {
                Some(raw) => {
                    if missing {
                        return Err(invalid("SigningStateUncertain: change journal has a gap"));
                    }
                    self.add_change(borsh::from_slice(&raw)?)?;
                }
                None => missing = true,
            }
        }
        Ok(())
    }

    pub(super) fn validate_changes(&self, root: &Path) -> io::Result<()> {
        for candidate in self.change.candidates.values() {
            let tx = signed(root, candidate.parent_action)?
                .ok_or_else(|| invalid("SigningStateUncertain: change origin bytes are missing"))?;
            if self.change_candidate(candidate.parent_action, &tx)? != *candidate {
                return Err(invalid("SigningStateUncertain: retained change ancestry differs"));
            }
        }
        Ok(())
    }

    pub(super) fn reconcile_changes(&mut self, root: &Path) -> io::Result<()> {
        if self.terms.confirmed_change.is_none() {
            return Ok(());
        }
        let actions: Vec<_> = self.reservations.keys().copied().collect();
        for action in actions {
            if self.change.candidates.values().any(|candidate| candidate.parent_action == action) {
                continue;
            }
            if let Some(tx) = signed(root, action)? {
                self.note_signed_change(root, action, &tx)?;
            }
        }
        Ok(())
    }

    /// Called before exposing signed bytes. A candidate grants no permission to
    /// spend until the same output is observed in the stable own native UTXO set.
    pub(in crate::palw_tb1_holder) fn note_signed_change(&mut self, root: &Path, action: Hash64, tx: &Transaction) -> io::Result<()> {
        let Some(authority) = self.terms.confirmed_change else { return Ok(()) };
        let candidate = self.change_candidate(action, tx)?;
        if let Some(old) = self.change.candidates.get(&(candidate.point.transaction_id, candidate.point.index)) {
            return if old == &candidate { Ok(()) } else { Err(invalid("signed change candidate changed")) };
        }
        // Exhausting optional change reuse must not obstruct a previously
        // authorized payment; the output simply receives no new reuse authority.
        if candidate.depth > authority.maximum_depth
            || self.change.candidates.len() >= authority.maximum_outputs as usize
            || self.change.total.checked_add(candidate.amount).is_none_or(|total| total > authority.maximum_total_sompi)
        {
            return Ok(());
        }
        let raw = borsh::to_vec(&candidate)?;
        super::super::super::retain_once(root, &format!("autonomous-change-{}-{}", self.id, self.change.candidates.len()), &raw)?;
        self.add_change(candidate)
    }

    pub(in crate::palw_tb1_holder) fn authorize_change_sources(
        &self,
        root: &Path,
        native: &dyn ConsensusApi,
        config: &Config,
        tip: Hash64,
        epoch: u64,
        coins: &[(TransactionOutpoint, UtxoEntry)],
    ) -> io::Result<()> {
        super::super::super::handover_votes::current(native, tip, epoch)?;
        for (point, entry) in coins {
            if self.terms.authorized_sources.contains(point) || self.income.owns(*point, entry.amount, coins.len()) {
                continue;
            }
            let candidate = self
                .change
                .candidates
                .get(&(point.transaction_id, point.index))
                .ok_or_else(|| invalid("unlisted source has no exact signed change ancestry"))?;
            let parent =
                self.reservations.get(&candidate.parent_action).ok_or_else(|| invalid("missing change parent reservation"))?;
            // The whole selected ancestry must still justify any earned root.
            // A reorg cannot relabel a different coinbase output as service income.
            let mut pending = vec![candidate.parent_action];
            let mut checked = HashSet::new();
            while let Some(action) = pending.pop() {
                if !checked.insert(action) {
                    continue;
                }
                if checked.len() > self.terms.maximum_actions as usize {
                    return Err(invalid("change ancestry exceeds signed action budget"));
                }
                let ancestor = self.reservations.get(&action).ok_or_else(|| invalid("missing authorized change ancestor"))?;
                if ancestor.source_class == SourceClass::EarnedServiceIncome {
                    let root_point = *ancestor.sources.first().ok_or_else(|| invalid("missing earned change root"))?;
                    let proof = self.income.proof(root_point).ok_or_else(|| invalid("missing earned change origin proof"))?;
                    if !kaspa_consensus_core::palw_autonomous_income::recheck_spent_origin(native, &config.params, tip, proof)? {
                        return Err(io::Error::new(io::ErrorKind::WouldBlock, "earned change origin is not selected"));
                    }
                }
                for point in &ancestor.sources {
                    if let Some(prior) = self.change.candidates.get(&(point.transaction_id, point.index)) {
                        pending.push(prior.parent_action);
                    }
                }
            }
            let tx = signed(root, candidate.parent_action)?.ok_or_else(|| invalid("missing signed change transaction"))?;
            if self.change_candidate(candidate.parent_action, &tx)? != *candidate
                || entry.is_coinbase
                || entry.amount != candidate.amount
                || tx.outputs[0].script_public_key != entry.script_public_key
                || native.get_virtual_utxo_entry(*point).as_ref() != Some(entry)
                || parent.sources.iter().any(|source| native.get_virtual_utxo_entry(*source).is_some())
            {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "exact payer change is not confirmed in the selected native UTXO set",
                ));
            }
            let mut state_root = None;
            native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
                state_root = Some(state.state_root());
                Ok(())
            })?;
            let state_root = state_root.ok_or(io::ErrorKind::WouldBlock)?;
            super::super::super::handover_votes::current(native, tip, epoch)?;
            let observation_id = digest(&borsh::to_vec(&(b"MISAKA/change-observation/v1".as_slice(), self.id, point))?);
            let name = format!("autonomous-change-observed-{observation_id}");
            // Preserve the first accepted observation; it is evidence only.
            // Every later spend still rechecks this exact current native source.
            if bounded_packet(&root.join(&name), MAX_CHANGE_BYTES)?.is_none() {
                let raw = borsh::to_vec(&(1u16, self.id, candidate, tip, state_root, epoch))?;
                super::super::super::retain_once(root, &name, &raw)?;
            }
        }
        super::super::super::handover_votes::current(native, tip, epoch)
    }
}

impl Policy {
    /// A selected unspent change is evidence of its ancestors' payments,
    /// not of the corresponding ROLE services. A vanished output alone is
    /// never positive evidence. Rebuild even after a payment-only reorg.
    pub(super) fn selected_payments(&self, native: &dyn ConsensusApi) -> io::Result<HashSet<Hash64>> {
        let mut selected = HashSet::new();
        let mut roots = HashSet::new();
        for candidate in self.change.candidates.values() {
            let Some(entry) = native.get_virtual_utxo_entry(candidate.point) else { continue };
            if entry.is_coinbase
                || entry.amount != candidate.amount
                || kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&entry.script_public_key)
                    != Some(self.terms.change_recipient)
            {
                return Err(invalid("SigningStateUncertain: selected TB1 change differs"));
            }
            let mut child = candidate;
            loop {
                let parent = self.reservations.get(&child.parent_action).ok_or_else(|| invalid("missing TB1 change reservation"))?;
                let [input] = parent.sources.as_slice() else { return Err(invalid("unexpected multi-input TB1 change")) };
                if parent.binding != child.parent_binding
                    || !selected.insert(parent.action)
                    || native.get_virtual_utxo_entry(*input).is_some()
                {
                    return Err(invalid("SigningStateUncertain: contradictory TB1 payment ancestry"));
                }
                if self.terms.authorized_sources.contains(input) {
                    if !roots.insert(*input) {
                        return Err(invalid("two live TB1 change chains for one root"));
                    }
                    break;
                }
                child = self
                    .change
                    .candidates
                    .get(&(input.transaction_id, input.index))
                    .ok_or_else(|| invalid("unknown TB1 change ancestor"))?;
            }
        }
        Ok(selected)
    }
}
