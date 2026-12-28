//! Reuse of exact confirmed payer change is separately authorized. It is never
//! new income, and a native GC2/supplier source still needs its own spend quote.
use super::*;
use super::super::action_journal::{journal_error, read_original};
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
pub(super) fn receipt_slots(root: &Path, prefix: &str, limit: u32) -> io::Result<u32> {
    let bad = || invalid("SigningStateUncertain: noncanonical or incomplete funding receipt journal");
    let mut slots = std::collections::BTreeSet::new();
    for file in std::fs::read_dir(root)? {
        let name = file?.file_name();
        let Some(raw) = name.as_encoded_bytes().strip_prefix(prefix.as_bytes()) else { continue };
        let index = std::str::from_utf8(raw).ok().and_then(|s| s.parse::<u32>().ok()).ok_or_else(bad)?;
        if index >= limit || index.to_string().as_bytes() != raw || !slots.insert(index) {
            return Err(bad());
        }
    }
    let count = u32::try_from(slots.len()).map_err(|_| bad())?;
    if slots.into_iter().ne(0..count) {
        return Err(bad());
    }
    Ok(count)
}

impl Policy {
    /// Follow the restored, signed change journal. Output zero on a change
    /// transaction does not identify the original fee pool.
    pub(super) fn from_seat_source(&self, point: TransactionOutpoint) -> io::Result<bool> {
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
        if !tx.id_is_current() || tx.inputs.len() != parent.sources.len()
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
            || self.income.preview_or_proof(value.point).is_some()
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
        // The writer lease covers enumeration and recovery. Inspect the
        // populated prefix only, but never let a gap conceal a later receipt.
        let prefix = format!("autonomous-change-{}-", self.id);
        let slots = receipt_slots(root, &prefix, authority.maximum_outputs)?;
        for index in 0..slots {
            let raw = bounded_packet(&root.join(format!("{prefix}{index}")), MAX_CHANGE_BYTES).map_err(journal_error)?
                .ok_or_else(|| invalid("SigningStateUncertain: change receipt disappeared"))?;
            self.add_change(borsh::from_slice(&raw)?)?;
        }
        Ok(())
    }

    fn change_origin(&self, root: &Path, candidate: &Candidate) -> io::Result<Transaction> {
        let parent=self.reservations.get(&candidate.parent_action).ok_or_else(||invalid("lost change parent"))?;
        let tx = read_original(root, candidate.parent_action, recovery::signed_binding(root,parent)?)?
            .ok_or_else(|| invalid("SigningStateUncertain: change origin bytes are missing"))?;
        if self.change_candidate(candidate.parent_action, &tx)? != *candidate {
            return Err(invalid("SigningStateUncertain: retained change ancestry differs"));
        }
        Ok(tx)
    }

    // Both the row and its seal might be missing from a partial restore.
    // An earlier payer may legitimately have signed unrelated named packets
    // in this directory. Only an overlap with this policy's funding sources
    // is a lost debit. A legacy intent supplies a lookup key, never authority.
    fn check_orphan_spends(&self, root: &Path) -> io::Result<()> {
        let roots: HashSet<_> = self.terms.authorized_sources.iter().copied().collect();
        for item in std::fs::read_dir(root)? {
            let name = item?.file_name();
            let Some(raw) = name.to_str().and_then(|s| s.strip_prefix("funded-action-"))
                .and_then(|s| s.strip_suffix(".signed")) else { continue };
            let bad = || invalid("SigningStateUncertain: orphan funded payment changed or lost its reservation");
            let action = raw.parse::<Hash64>().map_err(|_| bad())?;
            if action.to_string() != raw { return Err(bad()); }
            if self.has_reservation(action) { continue; }
            let bytes = bounded_packet(&root.join(format!("funded-action-{action}.intent")), 64).map_err(journal_error)?
                .ok_or_else(bad)?;
            let binding = Hash64::from_bytes(bytes.try_into().map_err(|_| bad())?);
            let original = read_original(root, action, binding)?.ok_or_else(bad)?;
            if original.inputs.iter().any(|input| {
                let point = input.previous_outpoint;
                roots.contains(&point) || self.change.contains(point) || self.income.proof(point).is_some()
            }) {
                return Err(bad());
            }
        }
        Ok(())
    }

    pub(super) fn validate_changes(&self, root: &Path) -> io::Result<()> {
        if self.terms.service_income.is_some() || self.terms.confirmed_change.is_some() {
            self.check_orphan_spends(root)?;
        }
        for candidate in self.change.candidates.values() {
            self.change_origin(root, candidate)?;
        }
        Ok(())
    }

    pub(super) fn reconcile_changes(&mut self, root: &Path) -> io::Result<()> {
        if self.terms.confirmed_change.is_none() {
            return Ok(());
        }
        // Rebuild under the same writer lease. There is no second durable
        // index to reconcile if a crash followed the original signature.
        let recorded: HashSet<_> = self.change.candidates.values().map(|row| row.parent_action).collect();
        if recorded.len() != self.change.candidates.len() {
            return Err(invalid("SigningStateUncertain: duplicate change parent"));
        }
        let actions: Vec<_> = self.reservations.keys().copied().filter(|id| !recorded.contains(id)).collect();
        for action in actions {
            let record = self.reservations.get(&action).ok_or_else(|| invalid("missing restored change action"))?;
            use super::super::action_journal::{original_state,OriginalState::*};
            match original_state(root, action, recovery::signed_binding(root,record)?)? {
                Unsigned | IntentOnly => continue,
                Signed(tx) | DispatchUnknown(tx) => self.note_signed_change(root, action, &tx)?,
            }
        }
        Ok(())
    }

    /// Record local change before primary dispatch. An approved KEY relay may
    /// already hold the original. Reopening repairs the private receipt first.
    /// No spend is allowed until the output is seen in the stable own UTXO set.
    pub(in crate::palw_tb1_holder) fn note_signed_change(&mut self, root: &Path, action: Hash64, tx: &Transaction) -> io::Result<()> {
        let Some(authority) = self.terms.confirmed_change else { return Ok(()) };
        let candidate = self.change_candidate(action, tx)?;
        if let Some(old) = self.change.candidates.get(&(candidate.point.transaction_id, candidate.point.index)) {
            return if old == &candidate { Ok(()) } else { Err(invalid("signed change candidate changed")) };
        }
        if self.terms.authorized_sources.contains(&candidate.point) || self.income.preview_or_proof(candidate.point).is_some() {
            return Err(invalid("SigningStateUncertain: change aliases a funding root"));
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
        super::super::super::retain_once(root, &format!("autonomous-change-{}-{}", self.id, self.change.candidates.len()), &raw).map_err(journal_error)?;
        self.add_change(candidate)
    }

    pub(in crate::palw_tb1_holder::successor_exchange::funding) fn reuses_source(&self, point: TransactionOutpoint) -> bool {
        self.change.contains(point) || self.income.preview_or_proof(point).is_some()
    }

    pub(in crate::palw_tb1_holder::successor_exchange::funding) fn spends_change(&self, tx: &Transaction) -> bool {
        tx.inputs.iter().any(|input| self.change.contains(input.previous_outpoint))
    }

    // Ordinary and multi-input change require the original signed bytes,
    // including the witness, even without ROLE continuation.
    pub(in crate::palw_tb1_holder::successor_exchange::funding) fn check_change_send(
        &self, root: &Path, tx: &Transaction, daa: u64,
    ) -> io::Result<()> {
        if !self.spends_change(tx) { return Ok(()) }
        if !tx.id_is_current() || !(self.terms.not_before_daa..=self.terms.drain_until_daa).contains(&daa) {
            return Err(invalid("change send outside its original authorization"));
        }
        let mut matches = self.reservations.values().filter(|row|
            tx.inputs.iter().map(|input| input.previous_outpoint).eq(row.sources.iter().copied()));
        let row = matches.next().ok_or_else(|| invalid("SigningStateUncertain: missing change reservation"))?;
        if matches.next().is_some() {
            return Err(invalid("SigningStateUncertain: multiple actions claim the same change"));
        }
        super::super::action_journal::require_original(root, row.action, recovery::signed_binding(root,row)?, tx)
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
        let generation = if coins.iter().any(|(p, _)| self.change.contains(*p)) {
            Some(native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?)
        } else { None };
        let current = || -> io::Result<()> {
            super::super::super::handover_votes::current(native, tip, epoch)?;
            if generation.is_some() && (native.is_consensus_in_transitional_ibd_state()
                || native.get_checked_sink_v1().map_err(io::Error::other)? != tip
                || native.palw_producer_read_generation_v1() != generation) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            Ok(())
        };
        // All members of this payment must survive the same publication.
        // Only its state root is shared, never coin checks or spending rights.
        let mut observation_root = None;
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
            // An immutable journal mismatch is fatal even during a reorg.
            // A virtual-only output, however, needs no ancestor reads.
            let tx = self.change_origin(root, candidate)?;
            current()?;
            if entry.is_coinbase
                || entry.amount != candidate.amount
                || tx.outputs[0].script_public_key != entry.script_public_key
                || native.get_checked_virtual_utxo_entry_v1(*point)?.as_ref() != Some(entry)
                || native.get_checked_selected_utxo_entry_v1(*point)?.as_ref() != Some(entry)
            {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "exact payer change is not confirmed in the selected native UTXO set",
                ));
            }
            // Collect at most one proof per checked action. A reorg may
            // have restored any sibling input of a merged payment. Defer
            // historical reads until all those inputs are known spent.
            let mut earned_roots = Vec::new();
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
                    let proof = self.retained_income(root, root_point)?;
                    earned_roots.push(proof);
                }
                for point in &ancestor.sources {
                    // Long, merged change chains can span the whole action
                    // budget. Stop new reads on a stale virtual publication.
                    if native.palw_producer_read_generation_v1() != generation {
                        return Err(io::ErrorKind::WouldBlock.into());
                    }
                    if native.get_checked_virtual_utxo_entry_v1(*point)?.is_some()
                        || native.get_checked_selected_utxo_entry_v1(*point)?.is_some()
                    {
                        return Err(io::Error::new(io::ErrorKind::WouldBlock, "change ancestor remains unspent"));
                    }
                    if let Some(prior) = self.change.candidates.get(&(point.transaction_id, point.index)) {
                        // Reopen every signed link, including non-leaf ancestors.
                        // A restored index alone cannot authenticate a missing witness.
                        self.change_origin(root, prior)?;
                        pending.push(prior.parent_action);
                    }
                }
            }
            current()?;
            for proof in earned_roots {
                if !self.spent_income_selected(native, config, tip, proof)? {
                    return Err(io::Error::new(io::ErrorKind::WouldBlock, "earned change origin is not selected"));
                }
                current()?;
            }
            if observation_root.is_none() {
                native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
                    if observation_root.replace(state.state_root()).is_some() {
                        return Err(invalid("repeated change state observation"));
                    }
                    Ok(())
                })?;
                current()?;
            }
            let state_root = observation_root.ok_or(io::ErrorKind::WouldBlock)?;
            if parent.source_class == SourceClass::EarnedServiceIncome {
                // The bounded observation queue may still be processing older
                // spends. Capture this payment before its only change is reused.
                self.reinvestment_evidence(root, parent, &tx, Some((tip, state_root, epoch)))?;
            }
            let observation_id = digest(&borsh::to_vec(&(b"MISAKA/change-observation/v1".as_slice(), self.id, point))?);
            let name = format!("autonomous-change-observed-{observation_id}");
            // Preserve the first accepted observation; it is evidence only.
            // Every later spend still rechecks this exact current native source.
            if let Some(raw) = bounded_packet(&root.join(&name), MAX_CHANGE_BYTES).map_err(journal_error)? {
                // A reorg may change the historical tip and root. The payment
                // itself must still be exactly the one recorded in this slot.
                let (version, policy, saved, ..): (u16, Hash64, Candidate, Hash64, Hash64, u64) =
                    borsh::from_slice(&raw).map_err(|_| invalid("SigningStateUncertain: corrupt change observation"))?;
                if version != 1 || policy != self.id || &saved != candidate {
                    return Err(invalid("SigningStateUncertain: change observation refers to a different payment"));
                }
            } else {
                let raw = borsh::to_vec(&(1u16, self.id, candidate, tip, state_root, epoch))?;
                super::super::super::retain_once(root, &name, &raw).map_err(journal_error)?;
            }
        }
        current()
    }
}

impl Policy {
    /// A selected unspent change is evidence of its ancestors' payments,
    /// not of the corresponding ROLE services. A vanished output alone is
    /// never positive evidence. Rebuild even after a payment-only reorg.
    pub(super) fn selected_payments(&self, native: &dyn ConsensusApi) -> io::Result<HashSet<Hash64>> {
        if self.change.candidates.is_empty() { return Ok(HashSet::new()) }
        let generation = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
        let result = self.read_payments(native);
        if native.palw_producer_read_generation_v1() != Some(generation) || native.is_consensus_in_transitional_ibd_state() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        result
    }

    fn read_payments(&self, native: &dyn ConsensusApi) -> io::Result<HashSet<Hash64>> {
        let mut selected = HashSet::new();
        let mut roots = HashSet::new();
        for candidate in self.change.candidates.values() {
            // Never discount a partially checked chain. An unavailable
            // ancestor leaves the entire chain charged to pending exposure,
            // without discarding confirmations on independent roots.
            let (root, chain) = match self.payment_chain(native, candidate) {
                Ok(Some(chain)) => chain,
                Ok(None) => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
                Err(e) => return Err(e),
            };
            if !roots.insert(root) || chain.iter().any(|action| selected.contains(action)) {
                return Err(invalid("SigningStateUncertain: overlapping selected TB1 payment chains"));
            }
            selected.extend(chain);
        }
        Ok(selected)
    }

    fn payment_chain(
        &self, native: &dyn ConsensusApi, candidate: &Candidate,
    ) -> io::Result<Option<(TransactionOutpoint, HashSet<Hash64>)>> {
        let Some(entry) = native.get_checked_virtual_utxo_entry_v1(candidate.point)? else { return Ok(None) };
        if entry.is_coinbase
            || entry.amount != candidate.amount
            || kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&entry.script_public_key)
                != Some(self.terms.change_recipient)
        {
            return Err(invalid("SigningStateUncertain: selected TB1 change differs"));
        }
        if native.get_checked_selected_utxo_entry_v1(candidate.point)?.as_ref() != Some(&entry) {
            return Ok(None);
        }
        let mut child = candidate;
        let mut chain = HashSet::new();
        loop {
            let parent = self.reservations.get(&child.parent_action).ok_or_else(|| invalid("missing TB1 change reservation"))?;
            let [input] = parent.sources.as_slice() else { return Err(invalid("unexpected multi-input TB1 change")) };
            if parent.binding != child.parent_binding
                || !chain.insert(parent.action)
                || native.get_checked_virtual_utxo_entry_v1(*input)?.is_some()
                || native.get_checked_selected_utxo_entry_v1(*input)?.is_some()
            {
                return Err(invalid("SigningStateUncertain: contradictory TB1 payment ancestry"));
            }
            if self.terms.authorized_sources.contains(input) {
                return Ok(Some((*input, chain)));
            }
            child = self.change.candidates.get(&(input.transaction_id, input.index))
                .ok_or_else(|| invalid("unknown TB1 change ancestor"))?;
        }
    }
}

#[cfg(test)]
#[path = "change/reorg.rs"]
mod reorg;
