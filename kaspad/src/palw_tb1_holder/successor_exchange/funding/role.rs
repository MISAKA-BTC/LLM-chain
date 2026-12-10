//! Bounded native-lineage publication for the ordinary ROLE worker.
//! Existing native packet builders and payer journals remain authoritative.
use super::*;
use kaspa_consensus_core::palw_tb1::{common_keys, split_windows::Service};

fn names(epoch: &CommonVssEpoch, seat: usize, ballot: Option<Hash64>) -> Vec<String> {
    let mut names = vec!["role-freeze.packet".into(), "epoch-start.packet".into(), "joint-ready.packet".into()];
    for purpose in RecoveryPurpose::ORDERED {
        let round = epoch.round_ref(purpose);
        for dealer in 0..4 {
            names.push(format!("ready-packet-{round}-{dealer}-{seat}"));
            for phase in 0..3 {
                for index in 0..3 {
                    names.push(format!("vss-{round}-{dealer}-{seat}-{phase}-{index}.packet"));
                }
            }
        }
        names.extend([format!("freeze-certificate-{round}.packet"), format!("release-batch-{round}.packet"),
            format!("certificate-reference-{round}.packet")]);
    }
    if let Some(parent) = ballot { names.push(format!("{parent}.packet")); }
    names
}

impl Exchange {
    fn role_packet(&mut self, native: &dyn ConsensusApi, tip: Hash64, import: u64,
        epoch: &CommonVssEpoch, blue: u64, seat: usize, name: &str) -> io::Result<Option<Vec<u8>>> {
        let Some((stage, round)) = Publication::from_name(name) else {
            return self.authorized_packet(native, tip, import, blue, epoch, name, seat);
        };
        let Some(purpose) = RecoveryPurpose::ORDERED.into_iter().find(|p| epoch.round_ref(*p) == round) else { return Ok(None); };
        let service = match stage { Publication::Freeze => Service::ShortFreeze,
            Publication::Batch => Service::Release, Publication::Reference => Service::Certificate };
        let clock = if purpose != RecoveryPurpose::Role && native.palw_tb1_event_service(tip, epoch.assignment)? {
            native.get_virtual_daa_score()
        } else { native.get_header(tip).map_err(io::Error::other)?.daa_score };
        if !native.palw_tb1_service_permits(tip, epoch.assignment, purpose, service, clock)? { return Ok(None); }
        if matches!(stage, Publication::Freeze) {
            if native.palw_tb1_short_freeze(tip, round)?.is_some() { return Ok(None); }
            return self.freeze_exchange.funded_packet((tip, import), epoch, purpose,
                &self.root.join(format!("common-tb1-{}", epoch.assignment)));
        }
        let Some(gate) = self.publication_close(native, tip, epoch, purpose)? else { return Ok(None); };
        if matches!(stage, Publication::Batch) {
            return super::super::release_packets::batch(&self.root, native, (tip, import), epoch, purpose, gate);
        }
        let reference_key = (epoch.assignment, u8::try_from(purpose.ordinal())
            .map_err(|_| invalid("native publication purpose ordinal exceeds its byte key"))?);
        let worker = self.duty_keys.as_mut().ok_or_else(|| invalid("finite role authority disappeared"))?;
        if worker.role_references.len() >= 768 && !worker.role_references.contains_key(&reference_key) {
            return Err(invalid("finite native ROLE reference scan exhausted"));
        }
        super::super::release_packets::reference(native, tip, epoch, purpose, gate,
            worker.role_references.entry(reference_key).or_default())
    }

    fn funded_duty_key(&mut self, native: &dyn ConsensusApi, config: &Config, tip: Hash64, import: u64,
        spent: &impl Fn(TransactionOutpoint) -> bool, protected: &[TransactionOutpoint]) -> io::Result<Option<Transaction>> {
        let Some(worker) = &mut self.duty_keys else { return Ok(None); };
        let Some(fees) = &mut self.fees else { return Ok(None); };
        let worker_policy = worker.id();
        if !fees.role_publication_policies.contains(&worker_policy) { return Ok(None); }
        let Some(intent) = worker.next_intent(native, tip, import, self.new_payload_admission)? else { return Ok(None); };
        let policy = fees.policy.as_mut().ok_or_else(|| invalid("native successor has no explicit payer authority"))?;
        let action = action_id(config.params.genesis.hash, worker_policy, &format!("duty-key-{}", intent.action()?))?;
        let Some((point, entry, source_class)) = policy.select_ordinary(&self.root, native, config, tip, import,
            action, &|p| spent(p) || protected.contains(&p))? else { return Ok(None); };
        // Match the ordinary CLI: price the exact fixed envelope before either
        // the owner or any existing operational key signs a new duty.
        let quote = kaspa_pq_validator_core::palw_carrier::quote_holder_carrier(
            config, point, &entry, &intent.quote_packet(), fees.cap, 0).map_err(io::Error::other)?;
        handover_votes::current(native, tip, import)?;
        if spent(point) || native.get_virtual_utxo_entry(point).as_ref() != Some(&entry)
            || native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?.contains(&point)
        { return Err(io::ErrorKind::WouldBlock.into()); }
        let payload = worker.sign(native, tip, import, &intent)?;
        let prepared = kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier(
            config, &fees.payer.verification_key, point, &entry, payload.clone(), fees.cap).map_err(io::Error::other)?;
        if payload.len() != common_keys::SCHEDULE_PAYLOAD_LEN
            || entry.amount.checked_sub(prepared.unsigned_transaction().outputs[0].value) != Some(quote.fee_sompi)
        { return Err(invalid("successor key carrier differs from its unsigned fee preflight")); }
        let binding = borsh::to_vec(&(b"MISAKA/resident-duty-key-funded/v1".as_slice(),
            config.params.genesis.hash, config.params.consensus_params_id(), config.params.consensus_schedule_id(),
            worker_policy, &intent, point, &entry, fees.cap, prepared.unsigned_transaction()))?;
        policy.reserve(&self.root, config, autonomy_policy::reservation(action, &binding, &[(point, entry.clone())],
            source_class, &prepared, tip, import, native.get_virtual_daa_score())?)?;
        let tx = action_journal::sign_once(&self.root, action, &binding, &format!("resident-duty-key-funded-{action}.borsh"),
            false, &prepared, &fees.payer, || {
                handover_votes::current(native, tip, import)?;
                if spent(point) || native.get_virtual_utxo_entry(point).as_ref() != Some(&entry)
                    || native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?.contains(&point)
                    || !native.palw_tb1_check_duty_key_packet(tip, intent.assignment, intent.seat, &payload)?
                { return Err(io::ErrorKind::WouldBlock.into()); }
                Ok(())
            })?;
        policy.note_signed_change(&self.root, action, &tx)?;
        handover_votes::current(native, tip, import)?;
        Ok(Some(tx))
    }

    pub(super) fn funded_role(&mut self, native: &dyn ConsensusApi, config: &Config, tip: Hash64, import: u64,
        spent: &impl Fn(TransactionOutpoint) -> bool) -> io::Result<Option<Transaction>> {
        let Some(worker) = &self.duty_keys else { return Ok(None); };
        let Some(fees) = &self.fees else { return Ok(None); };
        let worker_policy = worker.id();
        if !fees.role_publication_policies.contains(&worker_policy) { return Ok(None); }
        let mut protected = self.fast_cycle.as_ref().map(|w| w.protected_job_sources()).unwrap_or_default();
        protected.extend(misaka_palw_remote::tb1_exposure::minimal_producer::template::protected_sources(&self.root)?);
        // A selected newcomer may bind its new duty before it owns a seat in
        // the predecessor epoch. Its own intent checks the native lineage.
        match self.funded_duty_key(native, config, tip, import, spent, &protected) {
            Ok(Some(tx)) => return Ok(Some(tx)),
            Ok(None) => (),
            Err(error) => {
                if self.last_warning.is_none_or(|at| at.elapsed() >= std::time::Duration::from_secs(30)) {
                    kaspa_core::warn!("[palw-tb1-holder] finite successor key binding: {error}");
                    self.last_warning = Some(std::time::Instant::now());
                }
            }
        }
        handover_votes::current(native, tip, import)?;
        let Some(RoleSource::Common(epoch)) = native.palw_tb1_role_source(tip)? else { return Ok(None); };
        let worker = self.duty_keys.as_ref().ok_or_else(|| invalid("role authority disappeared"))?;
        if !worker.permits_current(native, tip, import, &epoch)? { return Ok(None); }
        if self.current_assignment.is_none_or(|s| s.assignment != epoch.assignment) { return Ok(None); }
        let Some(seat) = self.selected_seat else { return Ok(None); };
        let blue = native.get_header(tip).map_err(io::Error::other)?.blue_score;
        let ballot = self.ballot.as_ref().filter(|_| self.last_ballot_tip == Some((tip, import)))
            .map(|b| b.statement.parent_authority);
        let candidates = names(&epoch, seat, ballot);
        let cursor = self.duty_keys.as_ref().ok_or_else(|| invalid("role authority disappeared"))?.role_cursor;
        // The native ROLE freeze has one exact blue position. Try it before
        // rotating through otherwise equivalent carrier obligations.
        let mut order = vec![0];
        order.extend((0..candidates.len()).map(|n| (cursor + n) % candidates.len()).filter(|i| *i != 0));
        for index in order {
            self.duty_keys.as_mut().ok_or_else(|| invalid("role authority disappeared"))?.role_cursor = index + 1;
            let name = &candidates[index];
            let Some(packet) = self.role_packet(native, tip, import, &epoch, blue, seat, name)? else { continue; };
            let fees = self.fees.as_mut().ok_or_else(|| invalid("role payer disappeared"))?;
            let policy = fees.policy.as_mut().ok_or_else(|| invalid("role publication lacks signed finite monetary authority"))?;
            let action = action_id(config.params.genesis.hash, worker_policy, &format!("role-{}-{name}", epoch.assignment))?;
            let Some((point, entry, source_class)) = policy.select_ordinary(&self.root, native, config, tip, import,
                action, &|p| spent(p) || protected.contains(&p))? else { continue; };
            let prepared = kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier(
                config, &fees.payer.verification_key, point, &entry, packet.clone(), fees.cap).map_err(io::Error::other)?;
            let binding = borsh::to_vec(&(b"MISAKA/resident-role-funded/v1".as_slice(),
                config.params.genesis.hash, config.params.consensus_params_id(), config.params.consensus_schedule_id(),
                worker_policy, epoch.assignment, name, &packet, point, &entry, fees.cap, prepared.unsigned_transaction()))?;
            let daa = native.get_virtual_daa_score();
            policy.reserve(&self.root, config, autonomy_policy::reservation(action, &binding, &[(point, entry.clone())],
                source_class, &prepared, tip, import, daa)?)?;
            let tx = action_journal::sign_once(&self.root, action, &binding, &format!("resident-role-funded-{action}.borsh"),
                false, &prepared, &fees.payer, || {
                    handover_votes::current(native, tip, import)?;
                    if native.get_virtual_daa_score() != daa || spent(point)
                        || native.get_virtual_utxo_entry(point).as_ref() != Some(&entry)
                        || native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?.contains(&point)
                    { return Err(io::ErrorKind::WouldBlock.into()); }
                    Ok(())
                })?;
            policy.note_signed_change(&self.root, action, &tx)?;
            if !common_publication_ready(native, tip, name, &tx)? { continue; }
            handover_votes::current(native, tip, import)?;
            return Ok(Some(tx));
        }
        Ok(None)
    }
}
