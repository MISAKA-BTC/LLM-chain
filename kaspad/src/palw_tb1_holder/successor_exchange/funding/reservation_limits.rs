//! Isolated RFC-0006 §9.4. Reconstruction never refunds a signed input.
//! A confirmed parent reduces unresolved exposure only; cumulative limits,
//! original spent-source tombstones and signed bytes remain untouched.
use super::super::role::FeeUse;
use super::*;
use kaspa_consensus_core::{api::ConsensusApi, tx::Transaction};

fn lane(index: usize, width: usize) -> io::Result<FeeUse> {
    if !(3..=64).contains(&width) || index >= width {
        return Err(invalid("invalid TB1 continuation split"));
    }
    Ok(if index < width / 2 {
        FeeUse::Seat
    } else if index >= width - (width / 8).max(1) {
        FeeUse::Successor
    } else {
        FeeUse::Shared
    })
}

#[derive(Default, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Exposure {
    pending_actions: u32,
    pending_input_sompi: u64,
    oldest_pending_daa: Option<u64>,
    confirmed_fees_sompi: u64,
    remaining_lifetime_fees_sompi: u64,
}
impl Exposure {
    fn add(&mut self, r: &Reservation, confirmed: bool) -> io::Result<()> {
        let overflow = || invalid("TB1 reservation arithmetic overflow");
        if confirmed {
            self.confirmed_fees_sompi = self.confirmed_fees_sompi.checked_add(r.fee_sompi).ok_or_else(overflow)?;
        } else {
            self.pending_actions = self.pending_actions.checked_add(1).ok_or_else(overflow)?;
            self.pending_input_sompi = self.pending_input_sompi.checked_add(r.input_sompi).ok_or_else(overflow)?;
            self.oldest_pending_daa = Some(self.oldest_pending_daa.map_or(r.admitted_daa, |old| old.min(r.admitted_daa)));
        }
        Ok(())
    }
    fn admit(&self, purpose: FeeUse, amount: u64, actions: u32, limit: u64, protected: u64) -> io::Result<()> {
        let ordinary = purpose != FeeUse::Successor;
        let max = if ordinary { limit.saturating_sub(protected) } else { limit };
        if self.pending_actions >= actions.saturating_sub(u32::from(ordinary))
            || self.pending_input_sompi.checked_add(amount).is_none_or(|total| total > max)
        {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "TB1 pending funds or protected successor capacity exhausted"));
        }
        Ok(())
    }
}

impl Policy {
    pub(in crate::palw_tb1_holder) fn supports_three_lanes(&self) -> bool {
        self.has_split_sources() && self.terms.authorized_sources.len() >= 3
    }

    // A quote only. No action, source pin, child mandate or change receipt is
    // created before election. Actual signing must repeat all native checks.
    pub(in crate::palw_tb1_holder) fn standby_key_quote(
        &self, root: &Path, native: &dyn ConsensusApi, config: &Config, tip: Hash64, epoch: u64,
        worker: Hash64, payer: &ml_dsa_87::MLDSA87VerificationKey, cap: u64,
        spent: &impl Fn(TransactionOutpoint) -> bool,
    ) -> io::Result<u64> {
        use kaspa_consensus_core::palw_tb1::common_keys;
        let daa = native.get_virtual_daa_score();
        let grant = self.continuation.as_ref().ok_or_else(|| invalid("missing TB1 continuation"))?;
        self.check_continuation_send(daa)?;
        self.check_configured(&config.params)?;
        if grant.terms.duty_policy != worker || self.has_reservation(Hash64::default()) {
            return Err(invalid("wrong standby authority or invalid reservation"));
        }
        let mut packet = vec![0; common_keys::PAYLOAD_LEN];
        packet[..8].copy_from_slice(common_keys::TAG);
        let generation = native.palw_producer_read_generation_v1();
        let selected = self.selected_payments(native)?;
        let mut exposure = Exposure::default();
        for r in self.reservations.values() {
            exposure.add(r, selected.contains(&r.action))?;
        }
        let sources = self.role_sources(root, Hash64::default(), FeeUse::Successor)?.ok_or(io::ErrorKind::WouldBlock)?;
        let terms = &grant.terms;
        let locked = native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?;
        for point in sources {
            if spent(point) || locked.contains(&point)
                || native.palw_bond_payout_payload_v2(kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(point)).is_some() {
                continue;
            }
            let Some(entry) = available_source(native, tip, epoch, true, native.get_checked_virtual_utxo_entry_v1(point))?
                else { continue };
            if self.change.contains(point)
                && available_source(native, tip, epoch, true, native.get_checked_selected_utxo_entry_v1(point))?.as_ref() != Some(&entry)
            {
                continue;
            }
            if entry.is_coinbase || kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&entry.script_public_key)
                != Some(self.terms.payer) || exposure.admit(FeeUse::Successor, entry.amount, terms.maximum_pending_actions,
                    terms.maximum_pending_input_sompi, terms.protected_input_sompi).is_err() {
                continue;
            }
            let cost = PacketCost::single(&packet, cap.min(self.terms.maximum_fee_per_action_sompi));
            if !cost.affordable(config, point, &entry, self.terms.maximum_reserved_input_sompi.saturating_sub(self.usage(None).input))? {
                continue;
            }
            let prepared = kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier(
                config, payer, point, &entry, packet.clone(), cap).map_err(io::Error::other)?;
            let quote = reservation(Hash64::default(), &[], &[(point, entry)], SourceClass::SpendableNative,
                &prepared, tip, epoch, daa)?;
            if self.check_new(&quote).is_ok() {
                super::super::super::handover_votes::current(native, tip, epoch)?;
                if native.palw_producer_read_generation_v1() != generation || native.is_consensus_in_transitional_ibd_state() {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                return Ok(quote.fee_sompi);
            }
        }
        Err(io::Error::new(io::ErrorKind::WouldBlock, "no independent successor input within the current fee and reservation limits"))
    }

    // A crash after the owner key is used but before the payer intent
    // exists cannot silently offer the same input to another action. The
    // already fsynced reservation count advances only with the exact row.
    pub(super) fn key_root_allowed(&self, point: TransactionOutpoint, split: bool) -> io::Result<bool> {
        if self.has_continuation() {
            return Ok(lane(self.source_root(point)?.index as usize, self.terms.authorized_sources.len())? == FeeUse::Successor);
        }
        Ok(!split || self.from_seat_source(point)?)
    }

    fn next_pin(&self) -> String {
        format!("tb1-source-v1-{}-{}", self.id, self.reservations.len())
    }

    pub(super) fn pending_pin(&self, root: &Path) -> io::Result<Option<(Hash64, TransactionOutpoint, u64)>> {
        bounded_packet(&root.join(self.next_pin()), 256)?
            .map(|raw| borsh::from_slice(&raw).map_err(|_| invalid("SigningStateUncertain: invalid TB1 source pin")))
            .transpose()
    }

    // A pending pin can survive a crash between owner and payer. A payer
    // intent or signed packet could only be written AFTER the missing row.
    pub(super) fn check_pending_pin(&self, root: &Path) -> io::Result<()> {
        if !self.has_continuation() {
            return Ok(());
        }
        let next = self.reservations.len();
        if bounded_packet(&root.join(format!("tb1-source-v1-{}-{}", self.id, next + 1)), 256)?.is_some() {
            return Err(invalid("SigningStateUncertain: TB1 source pin beyond the reservation tail"));
        }
        let Some((action, point, amount)) = self.pending_pin(root)? else { return Ok(()) };
        if next >= self.terms.maximum_actions as usize || action == Hash64::default() || amount == 0
            || !self.journal.key_pool.permits(action, point)
            || self.has_reservation(action) || self.reserved_sources.contains_key(&point)
            || (!self.terms.authorized_sources.contains(&point) && !self.change.contains(point))
        {
            return Err(invalid("SigningStateUncertain: pending TB1 source differs from its original scope"));
        }
        for name in [
            format!("role-enrollment-{action}.borsh"),
            format!("funded-action-{action}.intent"), format!("funded-action-{action}.signed"),
            format!("funded-action-{action}.guard"), format!("funded-action-{action}.witness"),
            format!("resident-duty-key-funded-{action}.borsh"), format!("resident-role-funded-{action}.borsh"),
        ] {
            match root.join(name).symlink_metadata() {
                Ok(_) => return Err(invalid("SigningStateUncertain: TB1 payer record lost its reservation")),
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    pub(in crate::palw_tb1_holder) fn role_sources(
        &self,
        root: &Path,
        action: Hash64,
        purpose: FeeUse,
    ) -> io::Result<Option<HashSet<TransactionOutpoint>>> {
        self.role_sources_for(root, action, purpose, None)
    }

    fn role_sources_for(&self, root: &Path, action: Hash64, purpose: FeeUse, preview: Option<Hash64>)
        -> io::Result<Option<HashSet<TransactionOutpoint>>> {
        let Some(grant) = &self.continuation else { return Ok(None) };
        let pin = if let Some(prior) = self.reservations.get(&action) {
            grant.recheck(prior)?;
            let [point] = prior.sources.as_slice() else { return Err(invalid("invalid TB1 reservation source count")) };
            Some((action, *point, prior.input_sompi))
        } else {
            // Only the dedicated read-only quote may look past its own
            // interrupted JOIN pin. The regular selection path still blocks.
            self.pending_pin(root)?.filter(|(id, _, _)| preview != Some(*id))
        };
        if pin.is_some_and(|(id, _, _)| id != action) {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "TB1 payer input pinned before owner signature"));
        }
        let mut eligible = HashSet::new();
        let roots = &self.terms.authorized_sources;
        for point in roots.iter().copied().chain(self.change.points()) {
            if self.reserved_sources.get(&point).is_some_and(|owner| *owner != action) || pin.is_some_and(|(_, p, _)| p != point) {
                continue;
            }
            if lane(self.source_root(point)?.index as usize, roots.len())? == purpose {
                eligible.insert(point);
            }
        }
        Ok(Some(eligible))
    }

    // The ordinary selector stops at the first affordable UTXO. Apply the
    // continuation limits before that choice too, or one oversized input
    // can hide a smaller usable one on every pass. A retry stays pinned.
    pub(in crate::palw_tb1_holder) fn available_role_sources(
        &self, root: &Path, native: &dyn ConsensusApi, action: Hash64, purpose: FeeUse,
    ) -> io::Result<Option<HashSet<TransactionOutpoint>>> {
        let Some(eligible) = self.role_sources(root, action, purpose)? else { return Ok(None) };
        self.filter_role_sources(native, action, purpose, eligible)
    }

    pub(in crate::palw_tb1_holder) fn enrollment_preview(
        &self, root: &Path, native: &dyn ConsensusApi, join: Hash64, key: Hash64,
    ) -> io::Result<Option<HashSet<TransactionOutpoint>>> {
        if self.journal.key_pool.enrollments.get(&join) != Some(&key)
            || self.has_reservation(join) != self.has_enrollment_budget(key) || self.has_reservation(key) {
            return Err(invalid("unexpected KEY preview for enrollment"));
        }
        let Some(mut eligible) = self.role_sources_for(root, key, FeeUse::Successor, Some(join))? else { return Ok(None) };
        eligible.retain(|p| self.journal.key_pool.permits(key, *p));
        self.filter_role_sources(native, key, FeeUse::Successor, eligible)
    }

    fn filter_role_sources(&self, native: &dyn ConsensusApi, action: Hash64, purpose: FeeUse,
        mut eligible: HashSet<TransactionOutpoint>) -> io::Result<Option<HashSet<TransactionOutpoint>>> {
        if self.has_reservation(action) || eligible.is_empty() {
            return Ok(Some(eligible));
        }
        let generation = native.palw_producer_read_generation_v1();
        let selected = self.selected_payments(native)?;
        let mut exposure = Exposure::default();
        for prior in self.reservations.values() {
            exposure.add(prior, selected.contains(&prior.action))?;
        }
        let mut blocked = None;
        let candidates = std::mem::take(&mut eligible);
        let mut pending = false;
        for point in candidates {
            // role_sources already narrowed a pinned action to its sole
            // input. A temporary miss never authorizes a different lane.
            let entry = match native.get_checked_virtual_utxo_entry_v1(point) {
                Ok(Some(entry)) => entry,
                Ok(None) => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => { pending = true; continue; }
                Err(e) => return Err(e),
            };
            if let Err(reason) = self.check_role_room(&exposure, purpose, entry.amount) {
                blocked = Some(reason);
                continue;
            }
            eligible.insert(point);
        }
        if generation != native.palw_producer_read_generation_v1()
            || native.is_consensus_in_transitional_ibd_state()
            || pending && (eligible.is_empty() || generation.is_none())
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        if eligible.is_empty() && let Some(reason) = blocked {
            return Err(reason);
        }
        Ok(Some(eligible))
    }

    fn check_role_room(&self, exposure: &Exposure, purpose: FeeUse, amount: u64) -> io::Result<()> {
        let terms = &self.continuation.as_ref().ok_or_else(|| invalid("missing TB1 continuation"))?.terms;
        exposure.admit(
            purpose, amount, terms.maximum_pending_actions, terms.maximum_pending_input_sompi, terms.protected_input_sompi,
        )?;
        if purpose != FeeUse::Successor
            && (self.reservations.len() + 1 >= self.terms.maximum_actions as usize
                || self.reserved_input.checked_add(amount)
                    .is_none_or(|v| v > self.terms.maximum_reserved_input_sompi.saturating_sub(terms.protected_input_sompi)))
        {
            return Err(invalid("FundingAuthorityExhausted: TB1 successor lifetime capacity protected"));
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::palw_tb1_holder) fn pin_role_input(
        &self,
        root: &Path,
        native: &dyn ConsensusApi,
        tip: Hash64,
        epoch: u64,
        action: Hash64,
        point: TransactionOutpoint,
        amount: u64,
        purpose: FeeUse,
    ) -> io::Result<()> {
        let Some(grant) = &self.continuation else { return Ok(()) };
        self.check_continuation_action(action, native.get_virtual_daa_score())?;
        if lane(self.source_root(point)?.index as usize, self.terms.authorized_sources.len())? != purpose {
            return Err(invalid("TB1 payer source changed its signed lane"));
        }
        if let Some(prior) = self.reservations.get(&action) {
            grant.recheck(prior)?;
            return if prior.sources == [point] && prior.input_sompi == amount {
                Ok(())
            } else {
                Err(invalid("TB1 original payer changed"))
            };
        }
        let before = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
        let selected = self.selected_payments(native)?;
        let mut exposure = Exposure {
            remaining_lifetime_fees_sompi: self.remaining_fees_after(0),
            ..Default::default()
        };
        for r in self.reservations.values() {
            exposure.add(r, selected.contains(&r.action))?;
        }
        // A diagnostic snapshot of the UTXO view, never an admission
        // source. Native locks, mempool conflicts and quotes still apply.
        let mut unreserved = [Some(0u64); 2];
        for source in self.terms.authorized_sources.iter().copied().chain(self.change.points()) {
            if self.reserved_sources.contains_key(&source) {
                continue;
            }
            let bucket = usize::from(self.change.contains(source));
            match native.get_checked_virtual_utxo_entry_v1(source) {
                Ok(Some(entry)) => {
                    if let Some(total) = unreserved[bucket] {
                        unreserved[bucket] = Some(total.checked_add(entry.amount).ok_or_else(|| invalid("TB1 balance overflow"))?);
                    }
                }
                Ok(None) if source != point => (),
                Ok(None) => return Err(io::ErrorKind::WouldBlock.into()),
                // A partial diagnostic total is unknown, never zero. Do not
                // pin the requested input itself on an incomplete lookup.
                Err(e) if source != point && e.kind() == io::ErrorKind::WouldBlock => unreserved[bucket] = None,
                Err(e) => return Err(e),
            }
        }
        let daa = native.get_virtual_daa_score();
        super::super::super::handover_votes::current(native, tip, epoch)?;
        if native.palw_producer_read_generation_v1() != Some(before) || native.is_consensus_in_transitional_ibd_state() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let observation = serde_json::json!({
            "selectedTip":tip,"importEpoch":epoch,"daa":daa,"action":action,"policy":self.id,
            "unreservedNativeSompi":unreserved[0],"unreservedChangeSompi":unreserved[1],
            "exposure":&exposure,
        });
        let path = root.join("tb1-exposure-before-input-v1.json");
        let mut snapshot = tempfile::NamedTempFile::new_in(root)?;
        serde_json::to_writer(snapshot.as_file_mut(), &observation)?;
        snapshot.persist(path).map_err(|e| e.error)?;
        self.check_role_room(&exposure, purpose, amount)?;
        if native.palw_producer_read_generation_v1() != Some(before) || native.get_virtual_daa_score() != daa {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        self.check_continuation_action(action, daa)?;
        let _lock=self.journal.acquire(root)?;
        self.journal.check(root,self.id,&[])?;
        self.check_pending_pin(root)?;
        let selected=native.get_checked_selected_utxo_entry_v1(point)?.ok_or(io::ErrorKind::WouldBlock)?;
        if selected.amount!=amount || native.get_checked_virtual_utxo_entry_v1(point)?.as_ref()!=Some(&selected)
            || native.palw_producer_read_generation_v1()!=Some(before) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        if let Some(debits)=&self.journal.debits {
            return debits.pin_source(self.id,self.reservations.len(),(action,point,amount));
        }
        let pin = borsh::to_vec(&(action, point, amount))?;
        super::super::super::retain_once(root, &self.next_pin(), &pin)
    }

    /// Only the policy owning this specific transaction may veto its
    /// retry. A stopped role must not suppress unrelated funded work.
    pub(in crate::palw_tb1_holder) fn check_role_send(&self, root: &Path, tx: &Transaction, daa: u64) -> io::Result<()> {
        if !self.has_continuation() {
            return Ok(());
        }
        if !tx
            .inputs
            .iter()
            .any(|i| self.terms.authorized_sources.contains(&i.previous_outpoint) || self.change.contains(i.previous_outpoint))
        {
            return Ok(());
        }
        self.check_continuation_send(daa)?;
        let [input] = tx.inputs.as_slice() else { return Err(invalid("unexpected TB1 continuation input count")) };
        let r = self
            .reservations
            .values()
            .find(|r| r.sources == [input.previous_outpoint])
            .ok_or_else(|| invalid("SigningStateUncertain: missing TB1 payer reservation"))?;
        if let Some(grant) = &self.continuation {
            grant.recheck(r)?;
        }
        super::super::action_journal::require_original(root, r.action, r.binding, tx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continuation_separates_all_three_lineages_even_for_small_pools() {
        assert!(lane(0, 2).is_err());
        assert!(lane(0, 65).is_err());
        for width in 3..=64 {
            let all: Vec<_> = (0..width).map(|i| lane(i, width).unwrap()).collect();
            for purpose in [FeeUse::Seat, FeeUse::Shared, FeeUse::Successor] {
                assert!(all.contains(&purpose));
            }
            assert!(lane(width, width).is_err());
        }
        assert_eq!(lane(7, 16).unwrap(), FeeUse::Seat);
        assert_eq!(lane(8, 16).unwrap(), FeeUse::Shared);
        assert_eq!(lane(13, 16).unwrap(), FeeUse::Shared);
        assert_eq!(lane(14, 16).unwrap(), FeeUse::Successor);
    }

    fn row(i: u64) -> Reservation {
        let action = Hash64::from_u64_word(i);
        Reservation {
            action,
            binding: action,
            sources: vec![TransactionOutpoint::new(action, 0)],
            source_class: SourceClass::SpendableNative,
            fee_sompi: 1,
            input_sompi: 10,
            signed_bytes: 100,
            selected_tip: action,
            import_epoch: 0,
            admitted_daa: i,
        }
    }

    #[test]
    fn pending_limits_protect_both_count_and_amount() {
        let mut exposure = Exposure::default();
        exposure.add(&row(1), false).unwrap();
        for kind in [FeeUse::Shared, FeeUse::Seat] {
            assert!(exposure.admit(kind, 10, 3, 30, 10).is_ok());
            assert!(exposure.admit(kind, 11, 3, 30, 10).is_err());
            assert!(exposure.admit(kind, 1, 2, 30, 10).is_err());
        }
        assert!(exposure.admit(FeeUse::Successor, 20, 2, 30, 10).is_ok());
        assert!(exposure.admit(FeeUse::Successor, 21, 2, 30, 10).is_err());
        assert!(exposure.admit(FeeUse::Successor, u64::MAX, 2, u64::MAX, 10).is_err());
    }

    #[test]
    fn selected_payment_only_reduces_pending_until_reorg() {
        let mut selected = Exposure::default();
        let mut reorg = Exposure::default();
        for i in (1..=512).rev() {
            let payment = row(i);
            selected.add(&payment, i != 7).unwrap();
            reorg.add(&payment, i != 7 && i != 3).unwrap();
        }
        assert_eq!(
            (selected.pending_actions, selected.pending_input_sompi, selected.oldest_pending_daa, selected.confirmed_fees_sompi),
            (1, 10, Some(7), 511)
        );
        assert_eq!(
            (reorg.pending_actions, reorg.pending_input_sompi, reorg.oldest_pending_daa, reorg.confirmed_fees_sompi),
            (2, 20, Some(3), 510)
        );
        assert!(selected.admit(FeeUse::Shared, 10, 3, 30, 10).is_ok());
        assert!(reorg.admit(FeeUse::Shared, 10, 3, 30, 10).is_err());
    }
}
