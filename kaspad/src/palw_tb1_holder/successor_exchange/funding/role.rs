//! Bounded native-lineage publication for the ordinary ROLE worker.
//! Existing native packet builders and payer journals remain authoritative.
mod consistent;
mod joint_payer;
mod enrollment;
mod standby;
mod start;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::palw_tb1_holder) enum FeeUse { Seat, Shared, Successor }

use super::*;
use super::super::duty_keys;

/// Explicit initial/successor spending pools in the payer's signed common plan.
/// Generation zero is the signed initial pair; ordinals distinguish each UTXO.
pub(in crate::palw_tb1_holder) fn fee_generation(name: &str) -> io::Result<Option<u16>> {
    let Some(rest) = name.strip_prefix("v7-role-fee-") else { return Ok(None); };
    let (generation, ordinal) = rest.strip_suffix(".packet").and_then(|s| s.split_once('-'))
        .ok_or_else(|| invalid("invalid isolated ROLE fee purpose"))?;
    let g: u16 = generation.parse().map_err(|_| invalid("invalid isolated ROLE generation"))?;
    let i: u32 = ordinal.parse().map_err(|_| invalid("invalid isolated ROLE fee ordinal"))?;
    if g >= 256 || g.to_string() != generation || i.to_string() != ordinal {
        return Err(invalid("non-canonical isolated ROLE fee purpose"));
    }
    Ok(Some(g))
}

pub(in crate::palw_tb1_holder) fn is_v7_extension(policy: Hash64, row: &Entry) -> io::Result<bool> {
    use misaka_palw_remote::tb1_exposure::resident_authority::duty_keys::DUTY_KEY_FEE_TOKEN;
    Ok(row.assignment == policy && ((row.packet == DUTY_KEY_FEE_TOKEN && row.outpoint == "ordinary-policy")
        || fee_generation(&row.packet)?.is_some() && crate::palw_producer::parse_outpoint(&row.outpoint).is_ok()))
}

/// Only pre-existing, individually assigned principal-free publications can retain their
/// original spending mandate when a signed v7 generation fee pool is appended.
pub(in crate::palw_tb1_holder) fn original_fee_input(row: &Entry, assignment: Hash64, authority: Hash64) -> io::Result<TransactionOutpoint> {
    let hash = |text: &str| RecoveryPurpose::ORDERED.into_iter().any(|purpose| {
        kaspa_consensus_core::palw_tb1::vss_public::successor_ready::common_round_ref(assignment, purpose).to_string() == text
    });
    let ready = row.packet.strip_prefix("ready-packet-").is_some_and(|s| {
        let mut parts = s.split('-');
        parts.next().is_some_and(hash) && matches!(parts.next(), Some("0" | "1" | "2" | "3"))
            && matches!(parts.next(), Some("0" | "1" | "2" | "3")) && parts.next().is_none()
    });
    let publication = ["freeze-certificate-", "release-batch-", "certificate-reference-"].iter().any(|prefix| {
        row.packet.strip_prefix(*prefix).and_then(|s| s.strip_suffix(".packet")).is_some_and(hash)
    });
    if row.assignment != assignment || !(ready || publication || row.packet == format!("{authority}.packet")
        || matches!(row.packet.as_str(), "joint-ready.packet" | "epoch-start.packet" | "role-freeze.packet")) {
        return Err(invalid("unknown original ROLE fee purpose or assignment"));
    }
    crate::palw_producer::parse_outpoint(&row.outpoint).map_err(|_| invalid("original ROLE fee requires its named input"))
}

pub(super) fn ordinary_v3(worker: &duty_keys::Worker) -> bool {
    worker.staged_duty() && !worker.isolated_generation()
}

pub(super) fn resident_action(genesis: Hash64, worker: Hash64, assignment: Hash64, name: &str) -> io::Result<Hash64> {
    action_id(genesis, worker, &format!("role-{assignment}-{name}"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Lane { Named, Resident, Conflict }

impl Fees {
    /// Static and resident v3 publications use distinct historical action IDs.
    /// Never create a second payment on a different input. A prior reservation
    /// retains its original binding, including during drain and after reorg.
    pub(super) fn ordinary_role_lane(
        &self, genesis: Hash64, worker: Hash64, assignment: Hash64, name: &str,
    ) -> io::Result<Lane> {
        if self.named_packets.is_empty() || !self.named_packets.contains(&(assignment, name.to_owned())) {
            return Ok(Lane::Resident);
        }
        let policy = self.policy.as_ref().ok_or_else(|| invalid("ROLE publication missing its payer policy"))?;
        if !policy.has_reservation(resident_action(genesis, worker, assignment, name)?) {
            return Ok(Lane::Named);
        }
        if policy.has_reservation(action_id(genesis, assignment, name)?) {
            // Preserve both records for reconciliation. Neither proves the
            // other payment is impossible, so do not sign or resend either.
            return Ok(Lane::Conflict);
        }
        Ok(Lane::Resident)
    }
}

fn names(epoch: &CommonVssEpoch, seat: usize, ballot: Option<Hash64>) -> Vec<String> {
    let mut names = vec!["role-freeze.packet".into(), "epoch-start.packet".into()];
    if !epoch.direct_initial() { names.push("joint-ready.packet".into()); }
    for purpose in RecoveryPurpose::ORDERED {
        if !epoch.permits_scheduled_purpose(purpose) { continue; }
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
    fn role_packet(&mut self, config: &Config, worker: &mut duty_keys::Worker, native: &dyn ConsensusApi, tip: Hash64, import: u64,
        epoch: &CommonVssEpoch, blue: u64, seat: usize, name: &str, continued: bool) -> io::Result<Option<Vec<u8>>> {
        if continued {
            if !joint_payer::continued(name, epoch.epoch_number, seat) { return Ok(None); }
        } else if !joint_payer::scheduled(worker.isolated_generation(), name, seat, blue,
            epoch.plan.rounds[0].vss_and_freeze_blue[4], epoch.plan.rounds[1].vss_and_freeze_blue[4], epoch.epoch_number) {
            return Ok(None);
        }
        let Some((stage, round)) = Publication::from_name(name) else {
            return self.authorized_packet(config, native, tip, import, blue, epoch, name, seat);
        };
        let Some(purpose) = RecoveryPurpose::ORDERED.into_iter().find(|p| epoch.round_ref(*p) == round) else { return Ok(None); };
        if worker.isolated_generation() && purpose == RecoveryPurpose::Role {
            let offset = match stage { Publication::Freeze => 1, Publication::Batch => 2, Publication::Reference => 3 };
            if !joint_payer::role_sponsor(epoch.epoch_number, offset, seat) { return Ok(None); }
        }
        let head = native.get_header(tip).map_err(io::Error::other)?;
        if !stage.permitted(native, tip, epoch, purpose, (head.blue_score, head.daa_score))? { return Ok(None); }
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
        if worker.role_references.len() >= 768 && !worker.role_references.contains_key(&reference_key) {
            return Err(invalid("finite native ROLE reference scan exhausted"));
        }
        super::super::release_packets::reference(native, tip, epoch, purpose, gate,
            worker.role_references.entry(reference_key).or_default())
    }

    fn funded_duty_key(&mut self, worker: &mut duty_keys::Worker, fees: &mut Fees, new_payload_admission: bool, native: &dyn ConsensusApi, config: &Config, tip: Hash64, import: u64,
        spent: &impl Fn(TransactionOutpoint) -> bool, protected: &[TransactionOutpoint]) -> io::Result<Option<Transaction>> {
        use kaspa_consensus_core::palw_tb1::common_role::funded;
        let worker_policy = worker.id();
        if !fees.role_publication_policies.contains(&worker_policy) { return Ok(None); }
        let generation = native.palw_producer_read_generation_v1();
        let Some(intent) = worker.next_intent(native, tip, import, new_payload_admission)? else { return Ok(None); };
        let clock = CandidateGuard::for_packet(intent.wire_format().0, generation)?;
        clock.check(native)?;
        let mut bounded_role = false;
        let daa = native.get_virtual_daa_score();
        if funded::active(&config.params, daa) {
            let mut selected = None;
            native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
                if selected.is_some() || state.last_point().is_none_or(|p| p.block != tip) {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                selected = Some(state.tb1_role_key_lock(intent.assignment)?.is_some());
                Ok(())
            })?;
            bounded_role = selected.ok_or(io::ErrorKind::WouldBlock)?;
            clock.check(native)?;
        }
        let sources = if worker.uses_v7_fee_pools() {
            let Some(pool) = fees.v7_role_sources.get(&(worker_policy, intent.generation)) else { return Ok(None); };
            Some(pool)
        } else { None };
        let policy = fees.policy.as_mut().ok_or_else(|| invalid("native successor has no explicit payer authority"))?;
        let original = action_id(config.params.genesis.hash, worker_policy, &format!("duty-key-{}", intent.action()?))?;
        let action = policy.key_payment(worker_policy,intent.generation).unwrap_or(original);
        if action != original && policy.has_reservation(original) {
            return Err(invalid("cannot replace an earlier duty payment with an enrollment reserve"));
        }
        if policy.has_continuation() {
            policy.bind_continuation(worker_policy, intent.assignment, action, native.get_virtual_daa_score())?;
        }
        let protect_named = ordinary_v3(worker) && !policy.has_reservation(action);
        let eligible = policy.available_role_sources(&fees.journal, native, action, FeeUse::Successor)?;
        let Some((point, entry, source_class)) = policy.select_ordinary(&fees.journal, native, config, tip, import,
            action, PacketCost { bounded_role, seat_source: (fees.split_role && eligible.is_none()).then_some(true), ..PacketCost::single(&intent.quote_packet(), fees.cap) }, &|p| spent(p) || protected.contains(&p) || sources.is_some_and(|pool| !pool.contains(&p))
                || (protect_named && fees.named_inputs.contains(&p))
                || eligible.as_ref().is_some_and(|set| !set.contains(&p)))? else { return Ok(None); };
        // Match the ordinary CLI: price the exact fixed envelope before either
        // the owner or any existing operational key signs a new duty.
        let quote = kaspa_pq_validator_core::palw_carrier::quote_holder_carrier(
            config, point, &entry, &intent.quote_packet(), fees.cap, 0).map_err(io::Error::other)?;
        handover_votes::current(native, tip, import)?;
        check_role_source(native, point, &entry, spent)?;
        if bounded_role || worker.original_binding() || worker.staged_duty() || policy.has_continuation() || policy.has_enrollment_budget(action) {
            let placeholder = kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier(
                config, &fees.payer.verification_key, point, &entry, intent.quote_packet(), fees.cap).map_err(io::Error::other)?;
            if bounded_role {
                funded::check_payment(&config.params, daa, placeholder.unsigned_transaction(), &entry, false)?;
            }
            policy.check_key_quote(&fees.journal, &autonomy_policy::reservation(action, &[], &[(point, entry.clone())],
                source_class, &placeholder, tip, import, native.get_virtual_daa_score())?)?;
        }
        if policy.has_continuation() {
            policy.pin_role_input(&fees.journal, native, tip, import, action, point, entry.amount, FeeUse::Successor)?;
            check_role_source(native, point, &entry, spent)?;
            policy.check_continuation_send(native.get_virtual_daa_score())?;
        }
        let payload = match super::super::timing::timed("successor_key_sign_or_restore_us", ||
            worker.sign(native, tip, import, &intent, new_payload_admission, clock)) {
            Ok(payload) => payload,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
            Err(e) => return Err(e),
        };
        let prepared = kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier(
            config, &fees.payer.verification_key, point, &entry, payload.clone(), fees.cap).map_err(io::Error::other)?;
        if payload.len() != intent.wire_format().1 || !payload.starts_with(intent.wire_format().0)
            || entry.amount.checked_sub(prepared.unsigned_transaction().outputs[0].value) != Some(quote.fee_sompi)
        { return Err(invalid("successor key carrier differs from its unsigned fee preflight")); }
        let binding = action_journal::relay::binding(
            config.params.genesis.hash, config.params.consensus_params_id(), config.params.consensus_schedule_id(),
            worker_policy, &intent, point, &entry, fees.cap, prepared.unsigned_transaction())?;
        clock.check(native)?;
        policy.reserve(&fees.journal, config, autonomy_policy::reservation(action, &binding, &[(point, entry.clone())],
            source_class, &prepared, tip, import, native.get_virtual_daa_score())?)?;
        clock.check(native)?;
        let check_key = |policy: &autonomy_policy::Policy| -> io::Result<()> {
            policy.verify_held(action)?;
            handover_votes::current(native, tip, import)?;
            policy.check_continuation_send(native.get_virtual_daa_score())?;
            check_role_source(native, point, &entry, spent)?;
            if !native.palw_tb1_check_duty_key_packet(tip, intent.assignment, intent.seat, &payload)? {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            clock.check(native)
        };
        let current = || check_key(policy);
        let relay = action != original && policy.relay_input(point);
        let (tx, capture) = if relay {
            action_journal::relay::sign(
                &fees.journal, action, &binding, &prepared, &fees.payer, &intent, &entry, fees.cap,
                current,
                || policy.relay_reservation(&fees.journal, action, point, &binding, native.get_virtual_daa_score()),
                |signed| duty_keys::key_relay::publish(&fees.journal, worker_policy, policy.sponsor_id(), &intent, signed,
                    quote.fee_sompi, native.get_virtual_daa_score()),
            )?
        } else {
            let tx = action_journal::sign_reserved(&fees.journal, action, &binding,
                &format!("resident-duty-key-funded-{action}.borsh"), &prepared, &fees.payer, current)?;
            (tx, None)
        };
        if bounded_role {
            funded::check_payment(&config.params, daa, &tx, &entry, true)?;
        }
        policy.note_signed_change(&fees.journal, action, &tx)?;
        handover_votes::current(native, tip, import)?;
        clock.check(native)?;
        if relay {
            // The relay may have sent the original during the private writes.
            // Do not spend a primary attempt on a stale view. A relay I/O error
            // alone does not revoke the original payer's permission to send.
            policy.relay_reservation(&fees.journal, action, point, &binding, native.get_virtual_daa_score())?;
            policy.check_role_send(&fees.journal, &tx, native.get_virtual_daa_score())?;
            action_journal::restore_group_member(&fees.journal, action, &binding, &prepared, &tx)?;
            check_key(policy)?;
            let export = || duty_keys::key_relay::publish(&fees.journal, worker_policy, policy.sponsor_id(), &intent, &tx,
                quote.fee_sompi, native.get_virtual_daa_score());
            if let Err(error) = capture.unwrap_or_else(export)
                && self.last_warning.is_none_or(|at| at.elapsed() >= std::time::Duration::from_secs(30)) {
                kaspa_core::warn!("[palw-tb1-holder] signed key relay copy held: {error}");
                self.last_warning = Some(std::time::Instant::now());
            }
            if action_journal::key_permit(
                &self.root, &tx, kaspa_core::time::unix_now(), action_journal::KeySender::Primary, false,
            )? != SendPermit::Ready { return Ok(None); }
        }
        self.dispatchable_publication(tx)
    }

    pub(super) fn funded_role(&mut self, native: &dyn ConsensusApi, config: &Config, tip: Hash64, import: u64,
        spent: &impl Fn(TransactionOutpoint) -> bool) -> io::Result<Option<Transaction>> {
        let Some(mut worker) = self.duty_keys.take() else { return Ok(None); };
        let result = if let Some(mut fees) = self.fees.take() {
            let result = self.funded_role_with(&mut worker, &mut fees, native, config, tip, import, spent);
            self.fees = Some(fees);
            result
        } else {
            Ok(None)
        };
        self.duty_keys = Some(worker);
        result
    }

    pub(super) fn funded_role_with(&mut self, worker: &mut duty_keys::Worker, fees: &mut Fees, native: &dyn ConsensusApi,
        config: &Config, tip: Hash64, import: u64, spent: &impl Fn(TransactionOutpoint) -> bool,
    ) -> io::Result<Option<Transaction>> {
        let worker_policy = worker.id();
        let standby_ready = self.settings.standby(worker).is_ok();
        let continued = fees.policy.as_ref().is_some_and(|p| p.has_continuation());
        let ordinary = ordinary_v3(worker);
        if fees.split_role && !worker.isolated_generation() {
            return Err(invalid("split ROLE mandate requires an isolated v4 worker"));
        }
        if !fees.role_publication_policies.contains(&worker_policy) { return Ok(None); }
        let mut protected = self.fast_cycle.as_ref().map(|w| w.protected_job_sources()).unwrap_or_default();
        protected.extend(misaka_palw_remote::tb1_exposure::minimal_producer::template::protected_sources(&self.root)?);
        // All candidates, including unelected Holders, reach this path. Probe
        // once at epoch entry and again before ROLE release. Never let a
        // diagnostic suppress incumbent work or authorize a future payment.
        let finite = worker.finite_candidate();
        if (finite || continued && worker.isolated_generation())
            && let Ok(Some(RoleSource::Common(epoch))) = native.palw_tb1_role_source(tip) {
            let daa = native.get_virtual_daa_score();
            let role = &epoch.plan.rounds[2];
            let phase = (epoch.assignment, epoch.activated_at, import, daa >= role.release_from_daa);
            let due = self.standby_probes.get(&worker_policy).is_none_or(|(prior, retry)| {
                *prior != phase || retry.is_some_and(|at| at.elapsed() >= std::time::Duration::from_secs(5))
            });
            if due && daa < role.deadline_exclusive_daa {
                let probe = (|| -> io::Result<(u64, Option<bool>)> {
                    let view = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
                    if finite {
                        job_preflight::check_publication(native, (tip, import, view))?;
                    } else {
                        worker.check_standby_authority(daa, epoch.epoch_number)?;
                    }
                    if !standby_ready || !self.new_payload_admission {
                        return Err(invalid("standby peers or archive admission unavailable"));
                    }
                    let unavailable = |p| spent(p) || protected.contains(&p);
                    let estimate = if finite {
                        let (fee, registered) = self.finite_key_quote(worker, fees, native, config, tip, import,
                            &epoch, daa, &unavailable)?;
                        (fee, Some(registered))
                    } else {
                        let policy = fees.policy.as_ref().ok_or(io::ErrorKind::WouldBlock)?;
                        let fee = policy.standby_key_quote(&fees.journal, native, config, tip, import,
                            worker_policy, &fees.payer.verification_key, fees.cap, &unavailable)?;
                        (fee, None)
                    };
                    if finite {
                        job_preflight::check_publication(native, (tip, import, view))?;
                    } else {
                        handover_votes::current(native, tip, import)?;
                        if native.palw_producer_read_generation_v1() != Some(view) { return Err(io::ErrorKind::WouldBlock.into()); }
                    }
                    Ok(estimate)
                })();
                // A finite approval, fee lock or withdrawal can change without
                // changing the ROLE phase. Cache only the next probe time.
                self.standby_probes.insert(worker_policy, (phase, (finite || probe.is_err()).then(std::time::Instant::now)));
                match probe {
                    Ok((fee, registered)) => { kaspa_core::info!("[palw-tb1-holder] standby policy={worker_policy} generation={} tip={tip} import={import} daa={daa} key_fee_sompi={fee} selected_join={registered:?}", epoch.epoch_number); }
                    Err(e) => { kaspa_core::warn!("[palw-tb1-holder] standby policy={worker_policy} generation={} tip={tip} import={import} daa={daa} blocked: {e}", epoch.epoch_number); }
                }
            }
        }
        // A selected newcomer may bind its new duty before it owns a seat in
        // the predecessor epoch. Its own intent checks the native lineage.
        match self.funded_duty_key(worker, fees, self.new_payload_admission && standby_ready, native, config, tip, import, spent, &protected) {
            Ok(Some(tx)) => return Ok(Some(tx)),
            Ok(None) => (),
            Err(error) => {
                if self.last_warning.is_none_or(|at| at.elapsed() >= std::time::Duration::from_secs(30)) {
                    kaspa_core::warn!("[palw-tb1-holder] finite successor key binding: {error}");
                    self.last_warning = Some(std::time::Instant::now());
                }
            }
        }
        // Only an explicitly authorized candidate can enroll. Missing proofs
        // or exhausted funding must not block the incumbent's live duties.
        if standby_ready && self.new_payload_admission && config.params.palw_tb1_generation.is_some_and(|r|r.candidate_intent) {
            match self.funded_enrollment(worker,fees,native,config,tip,import,spent,&protected) {
                Ok(Some(tx))=>return Ok(Some(tx)),
                Ok(None)=>(),
                Err(error) if error.kind()==io::ErrorKind::WouldBlock=>(),
                Err(error)=>{
                    if self.last_warning.is_none_or(|at|at.elapsed()>=std::time::Duration::from_secs(30)){
                        kaspa_core::warn!("[palw-tb1-holder] successor enrollment paused: {error}");
                        self.last_warning=Some(std::time::Instant::now());
                    }
                }
            }
        }
        handover_votes::current(native, tip, import)?;
        let Some(RoleSource::Common(epoch)) = native.palw_tb1_role_source(tip)? else { return Ok(None); };
        // A reservation failure must not stop the incumbent's existing
        // duties. No start signature or send attempt is made by this probe.
        if let Err(error) = self.prepare_start(worker, fees, native, config, tip, import, spent, &protected, &epoch)
            && error.kind() != io::ErrorKind::WouldBlock
            && self.last_warning.is_none_or(|at| at.elapsed() >= std::time::Duration::from_secs(30)) {
            kaspa_core::warn!("[palw-tb1-holder] successor reservation pending: {error}");
            self.last_warning = Some(std::time::Instant::now());
        }
        let isolated_sponsor = fees.split_role && worker.isolated_generation()
            && kaspa_consensus_core::palw_state_v2::tb1_booking_carrier::enabled(&config.params,native.get_virtual_daa_score());
        // An expired predecessor may still have a certified, unconsumed
        // restart. Reopen that historical booking under the restart rules,
        // never require a new live mandate from the predecessor.
        let daa = native.get_virtual_daa_score();
        let incoming = worker.incoming_phase(epoch.plan.rounds.each_ref().map(|r| r.deadline_exclusive_daa), daa);
        let read = if incoming { super::super::edge_review::selected } else { super::super::edge_review::live };
        let edge = match read(native, tip, import, &epoch) {
            Err(e) if isolated_sponsor && e.kind() == io::ErrorKind::WouldBlock => {
                // Until admission the exchange is on standby. Authorize this
                // seat from the native duty, never from cached selection.
                let Some(seat) = epoch.keys.iter().zip(&epoch.channels).position(|(k,c)| worker.matches_operational_keys(k,c))
                    else { return Ok(None) };
                if worker.current_generation(native,tip,import,&epoch)?.is_none() { return Ok(None); }
                let Some(mut sponsor) = edge_booking::sponsor::open(&self.root,fees,worker_policy,config,&epoch,seat)?
                    else { return Err(e) };
                let tx=edge_booking::sponsor::book(&mut sponsor,native,config,tip,import,&epoch,
                    self.new_payload_admission,&|p| spent(p) || protected.contains(&p))?;
                if tx.is_some() {
                    self.edge_payer=Some(sponsor.policy.take().ok_or_else(||invalid("missing independent book sponsor"))?);
                }
                return Ok(tx);
            }
            other => other?,
        };
        let publication_generation = native.palw_producer_read_generation_v1();
        if native.get_virtual_daa_score() != daa { return Err(io::ErrorKind::WouldBlock.into()); }
        if incoming {
            let name = "epoch-start.packet";
            let resident = if ordinary {
                fees.ordinary_role_lane(config.params.genesis.hash, worker_policy, epoch.assignment, name)? == Lane::Resident
            } else {
                !fees.named_packets.contains(&(epoch.assignment, name.to_owned()))
            };
            if !resident { return Ok(None); }
            let Some((incoming_seat, _, packet)) = worker.incoming_epoch_start(native, tip, import, &epoch, daa)? else { return Ok(None); };
            if continued && !joint_payer::continued(name, epoch.epoch_number, incoming_seat) { return Ok(None); }
            let packet = match &mut self.start_stores {
                Some(stores) => match worker.start_original(native, tip, import, &epoch, daa, Some(&packet))? {
                    Some(original) => {
                        if original.seat != incoming_seat { return Err(invalid("changed archived successor seat")); }
                        // A replica is public data, not a replacement payer mandate.
                        // A designated recovery site cannot open a fresh budget.
                        let action = resident_action(config.params.genesis.hash, worker_policy, epoch.assignment, name)?;
                        fees.policy.as_ref().ok_or_else(|| invalid("missing archived TB1 payer"))?.verify_held(action)?;
                        let Some(restored) = stores.poll(&original, false)? else { return Ok(None); };
                        restored
                    }
                    None => packet, // Original contract without a restart window.
                },
                None => packet,
            };
            return self.fund_role_packet(fees, native, config, tip, import, spent, &protected, worker_policy,
                epoch.assignment, name, packet, publication_generation, None, ordinary);
        }
        if let Some(projection) = edge {
            if self.current_assignment.is_none_or(|s|
                !s.matches(epoch.assignment,epoch.activated_at,import)) { return Ok(None); }
            let Some(seat) = self.selected_seat else { return Ok(None) };
            let Some(generation) = worker.current_generation(native,tip,import,&epoch)? else { return Ok(None) };
            if epoch.keys.get(seat).zip(epoch.channels.get(seat)).is_none_or(|(k,c)|!worker.matches_operational_keys(k,c)) {
                return Err(invalid("selected publication authority changed"));
            }
            let publication_generation = native.palw_producer_read_generation_v1();
            projection.exchange_windows(native,&epoch)?;
            if worker.uses_v7_fee_pools() && !fees.v7_role_sources.contains_key(&(worker_policy, generation)) {return Ok(None);}
            let next = projection.next_service_clock(native)?.map(|(_,_,next)|next).unwrap_or([None;3]);
            // A ROLE freeze is due after the Ready outbox has closed. It
            // owns the lifecycle slot, even if a paid packet is also queued.
            if next[RecoveryPurpose::Role.ordinal() as usize] == Some(
                kaspa_consensus_core::palw_tb1::common_role::handover::generation::selected_edges::Status::TimingOnly
            ) {
                let name = "role-freeze.packet";
                let resident = if ordinary {
                    fees.ordinary_role_lane(config.params.genesis.hash, worker_policy, epoch.assignment, name)? == Lane::Resident
                } else {
                    !fees.named_packets.contains(&(epoch.assignment, name.to_owned()))
                };
                if !resident { return Ok(None); }
                let blue = native.get_header(tip).map_err(io::Error::other)?.blue_score;
                let Some(packet) = self.role_packet(config, worker, native, tip, import, &epoch, blue, seat, name, continued)?
                    else {return Ok(None)};
                projection.check_view(native)?;
                return self.fund_role_packet(fees, native, config, tip, import, spent, &protected, worker_policy,
                    epoch.assignment, name, packet, publication_generation, worker.uses_v7_fee_pools().then_some(generation), ordinary);
            }
            let role_due = projection.progress().role.positions().is_some();
            if role_due || epoch.has_selected_joint() {
                let blue = native.get_header(tip).map_err(io::Error::other)?.blue_score;
                let mut controls = Vec::new();
                let add = |controls: &mut Vec<String>, purpose| {
                    let round = epoch.round_ref(purpose);
                    controls.extend([format!("freeze-certificate-{round}.packet"), format!("release-batch-{round}.packet"),
                        format!("certificate-reference-{round}.packet")]);
                };
                if role_due { add(&mut controls, RecoveryPurpose::Role); }
                if role_due && let Some(ballot) = self.ballot.as_ref().filter(|_| self.ballot_visible(native, tip, import)) {
                    controls.push(format!("{}.packet", ballot.statement.parent_authority));
                }
                if epoch.has_selected_joint() {
                    add(&mut controls, RecoveryPurpose::Exec);
                    add(&mut controls, RecoveryPurpose::Panel);
                }
                for name in controls {
                    if ordinary {
                        if fees.ordinary_role_lane(config.params.genesis.hash,worker_policy,epoch.assignment,&name)? != Lane::Resident {continue;}
                    } else if fees.named_packets.contains(&(epoch.assignment,name.clone())) {continue;}
                    let Some(packet) = self.role_packet(config, worker, native, tip, import, &epoch, blue, seat, &name, continued)?
                        else {continue};
                    projection.check_view(native)?;
                    if let Some(tx) = self.fund_role_packet(fees, native, config, tip, import, spent, &protected, worker_policy,
                        epoch.assignment, &name, packet, publication_generation, worker.uses_v7_fee_pools().then_some(generation), ordinary)? {
                        return Ok(Some(tx));
                    }
                }
            }
            // A single seat sponsors this assignment's Joint. Neither a
            // Blue jump nor a reorg selects a different fee input.
            if let Ok(Some(pair)) = &projection.progress().paid
                && pair.iter().all(|lane|lane.phase_positions().iter().all(Option::is_some))
                && joint_payer::continued("joint-ready.packet",epoch.epoch_number,seat)
                && native.palw_tb1_joint_ready(tip)?.is_none()
            {
                let name="joint-ready.packet";
                let resident=if ordinary {
                    fees.ordinary_role_lane(config.params.genesis.hash,worker_policy,epoch.assignment,name)?==Lane::Resident
                }else{!fees.named_packets.contains(&(epoch.assignment,name.to_owned()))};
                if resident {
                    let (blue,daa)=native.palw_tb1_candidate_clock(tip)?;
                    match projection.joint_for_signing(native,&config.params,blue,daa) {
                        Ok(joint) if joint_fee::edge_unpaid(native,tip,joint.commitment(),joint.ready_blue())? => {
                            projection.check_view(native)?;
                            if let Some(tx)=self.fund_role_packet(fees,native,config,tip,import,spent,&protected,
                                worker_policy,epoch.assignment,name,joint.payload(),publication_generation,
                                worker.uses_v7_fee_pools().then_some(generation),ordinary)? {return Ok(Some(tx));}
                        }
                        Ok(_)=>(),
                        Err(e) if e.kind()==io::ErrorKind::InvalidData=>(),
                        Err(e)=>return Err(e),
                    }
                }
            }
            let len = self.edge_outbox.len();
            if len == 0 { return Ok(None); }
            let mut sponsor = if isolated_sponsor {
                edge_booking::sponsor::open(&self.root,fees,worker_policy,config,&epoch,seat)?
            } else { None };
            let cursor = worker.role_cursor % len;
            for offset in 0..len {
                let index = (cursor+offset)%len;
                worker.role_cursor = index+1;
                let row = &self.edge_outbox[index];
                let p = row.purpose().ordinal() as usize;
                if next[p] != Some(kaspa_consensus_core::palw_tb1::common_role::handover::generation::selected_edges::Status::Pending)
                    || !row.active(&projection,seat)? { continue; }
                let name = row.name().to_owned();
                if ordinary {
                    if fees.ordinary_role_lane(config.params.genesis.hash,worker_policy,epoch.assignment,&name)? != Lane::Resident {continue;}
                } else if fees.named_packets.contains(&(epoch.assignment,name.clone())) {continue;}
                if continued && !joint_payer::continued(&name,epoch.epoch_number,seat) {continue;}
                row.recheck(&self.root,Some((epoch.assignment,seat)))?;
                let lane = if row.purpose() == RecoveryPurpose::Role {
                    &projection.progress().role
                } else if let Ok(Some(pair)) = &projection.progress().paid {
                    &pair[p]
                } else { continue };
                if let Some((2, header, _)) = lane.publication() {
                    let key = epoch.keys.get(seat).ok_or_else(|| invalid("unknown VSS fee seat"))?;
                    if !consistent::matches(projection.round(row.purpose())?, Hash64::from_bytes(header.block),
                        seat, key, &name, row.packet()) {
                        return Err(invalid("selected VSS consistency fee scope changed"));
                    }
                    let token = edge_booking::token_for_frame(row.purpose(),projection.round(row.purpose())?,seat,&name)
                        .ok_or_else(|| invalid("non-canonical selected Consistent publication"))?;
                    if edge_booking::reserved_frame(fees,config.params.genesis.hash,epoch.assignment,&token)?.is_some() {
                        continue;
                    }
                    if let Some(payer) = sponsor.as_mut()
                        && let Some((owner,_,Some(point))) = payer.rows.iter().find(|(_,n,_)| n == &token).cloned()
                    {
                        let genesis=config.params.genesis.hash;
                        let resident = resident_action(genesis,worker_policy,epoch.assignment,&name)?;
                        if edge_booking::reserved_frame(payer,genesis,epoch.assignment,&token)? != Some(owner)
                            || fees.policy.as_ref().is_none_or(|p|p.has_reservation(resident))
                        {
                            return Err(invalid("selected sponsor and resident payment authorities conflict"));
                        }
                        let journal=payer.journal.clone();
                        if let Some(tx) = edge_booking::pay_consistency(payer,&journal,config,native,tip,import,
                            owner,&token,point,&projection,&epoch,Some((&self.root,&self.edge_outbox)),
                            &|p|spent(p)||protected.contains(&p))?
                            && action_journal::group_ready(&self.root,std::slice::from_ref(&tx),kaspa_core::time::unix_now())?
                        {
                            self.edge_payer=Some(payer.policy.take().ok_or_else(||invalid("missing independent consistency sponsor"))?);
                            return Ok(Some(tx));
                        }
                        // A spent, missing, or throttled dedicated input must
                        // not cause this packet to draw from the resident pool.
                        continue;
                    }
                    projection.check_view(native)?;
                }
                let packet = row.packet().to_vec();
                if let Some(tx) = self.fund_role_packet(fees,native,config,tip,import,spent,&protected,
                    worker_policy,epoch.assignment,&name,packet,publication_generation,
                    worker.uses_v7_fee_pools().then_some(generation),ordinary)? {
                    projection.check_view(native)?;
                    return Ok(Some(tx));
                }
            }
            return Ok(None);
        }
        let Some(generation) = worker.current_generation(native, tip, import, &epoch)? else { return Ok(None); };
        let v7 = worker.uses_v7_fee_pools();
        if v7 && !fees.v7_role_sources.contains_key(&(worker_policy, generation)) { return Ok(None); }
        if self.current_assignment.is_none_or(|s| !s.matches(epoch.assignment, epoch.activated_at, import)) { return Ok(None); }
        let Some(seat) = self.selected_seat else { return Ok(None); };
        let blue = native.get_header(tip).map_err(io::Error::other)?.blue_score;
        let ballot = self.ballot.as_ref().filter(|_| self.ballot_visible(native, tip, import))
            .map(|b| b.statement.parent_authority);
        let candidates = names(&epoch, seat, ballot);
        let cursor = worker.role_cursor;
        // The native ROLE freeze has one exact blue position. Try it before
        // rotating through otherwise equivalent carrier obligations.
        let mut order = vec![0];
        order.extend((0..candidates.len()).map(|n| (cursor + n) % candidates.len()).filter(|i| *i != 0));
        for index in order {
            worker.role_cursor = index + 1;
            let name = &candidates[index];
            // Ordinary activation belongs exclusively to the incoming branch above.
            if worker.staged_duty() && name == "epoch-start.packet" { continue; }
            if ordinary && fees.ordinary_role_lane(config.params.genesis.hash, worker_policy, epoch.assignment, name)? != Lane::Resident {
                continue;
            }
            let publication_generation = native.palw_producer_read_generation_v1();
            let Some(packet) = self.role_packet(config, worker, native, tip, import, &epoch, blue, seat, name, continued)? else { continue; };
            if let Some(tx) = self.fund_role_packet(fees, native, config, tip, import, spent, &protected, worker_policy,
                epoch.assignment, name, packet, publication_generation, v7.then_some(generation), ordinary)? {
                return Ok(Some(tx));
            }
        }
        Ok(None)
    }

    fn fund_role_packet(&mut self, fees: &mut Fees, native: &dyn ConsensusApi, config: &Config, tip: Hash64, import: u64,
        spent: &impl Fn(TransactionOutpoint) -> bool, protected: &[TransactionOutpoint], worker_policy: Hash64,
        assignment: Hash64, name: &str, packet: Vec<u8>, publication_generation: Option<u64>, v7_generation: Option<u16>, ordinary: bool,
    ) -> io::Result<Option<Transaction>> {
        self.prepare_role_packet(fees, native, config, tip, import, spent, protected, worker_policy, assignment, name, packet,
            publication_generation, v7_generation, ordinary, start::Phase::Send)
    }

    fn prepare_role_packet(&mut self, fees: &mut Fees, native: &dyn ConsensusApi, config: &Config, tip: Hash64, import: u64,
        spent: &impl Fn(TransactionOutpoint) -> bool, protected: &[TransactionOutpoint], worker_policy: Hash64,
        assignment: Hash64, name: &str, packet: Vec<u8>, publication_generation: Option<u64>, v7_generation: Option<u16>, ordinary: bool, phase: start::Phase,
    ) -> io::Result<Option<Transaction>> {
        phase.check(name, &packet)?;
        let clock = CandidateGuard::for_packet(&packet, publication_generation)?;
        clock.check(native)?;
        let sources = if let Some(generation) = v7_generation {
            let Some(pool) = fees.v7_role_sources.get(&(worker_policy, generation)) else { return Ok(None); };
            Some(pool)
        } else { None };
        let policy = fees.policy.as_mut().ok_or_else(|| invalid("role publication lacks signed finite monetary authority"))?;
        let action = resident_action(config.params.genesis.hash, worker_policy, assignment, name)?;
        let protect_named = ordinary && !policy.has_reservation(action);
        if policy.has_continuation() {
            policy.bind_continuation(worker_policy, assignment, action, native.get_virtual_daa_score())?;
        }
        let purpose = if name.starts_with("ready-packet-") || name.starts_with("vss-") {
            FeeUse::Seat
        } else if name == "epoch-start.packet" {
            FeeUse::Successor
        } else {
            FeeUse::Shared
        };
        let eligible = policy.available_role_sources(&fees.journal, native, action, purpose)?;
        let Some((point, entry, source_class)) = policy.select_ordinary(&fees.journal, native, config, tip, import,
            action, PacketCost {
                seat_source: (fees.split_role && eligible.is_none()).then_some(purpose == FeeUse::Seat),
                ..PacketCost::single(&packet, fees.cap)
            }, &|p| spent(p) || protected.contains(&p) || sources.is_some_and(|pool| !pool.contains(&p))
                || (protect_named && fees.named_inputs.contains(&p))
                || eligible.as_ref().is_some_and(|set| !set.contains(&p)))? else { return Ok(None); };
        let prepared = kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier(
            config, &fees.payer.verification_key, point, &entry, packet.clone(), fees.cap).map_err(io::Error::other)?;
        let binding = borsh::to_vec(&(b"MISAKA/resident-role-funded/v1".as_slice(),
            config.params.genesis.hash, config.params.consensus_params_id(), config.params.consensus_schedule_id(),
            worker_policy, assignment, name, &packet, point, &entry, fees.cap, prepared.unsigned_transaction()))?;
        let daa = native.get_virtual_daa_score();
        clock.check(native)?;
        let reservation = autonomy_policy::reservation(action, &binding, &[(point, entry.clone())],
            source_class, &prepared, tip, import, daa)?;
        if policy.has_continuation() {
            policy.check_unsigned_cost(&reservation)?;
            check_role_source(native, point, &entry, spent)?;
            policy.pin_role_input(&fees.journal, native, tip, import, action, point, entry.amount, purpose)?;
        }
        if phase == start::Phase::Hold {
            handover_votes::current(native, tip, import)?;
            clock.check(native)?;
            check_role_source(native, point, &entry, spent)?;
        }
        policy.reserve(&fees.journal, config, reservation)?;
        if phase == start::Phase::Hold {
            policy.verify_held(action)?;
            handover_votes::current(native, tip, import)?;
            clock.check(native)?;
            return Ok(None);
        }
        let tx = action_journal::sign_reserved(&fees.journal, action, &binding, &format!("resident-role-funded-{action}.borsh"),
            &prepared, &fees.payer, || {
                policy.verify_held(action)?;
                handover_votes::current(native, tip, import)?;
                if policy.has_continuation() {
                    policy.check_continuation_send(native.get_virtual_daa_score())?;
                }
                check_role_source(native, point, &entry, spent)?;
                clock.check(native)?;
                if native.get_virtual_daa_score() != daa
                { return Err(io::ErrorKind::WouldBlock.into()); }
                Ok(())
            })?;
        policy.note_signed_change(&fees.journal, action, &tx)?;
        if name == "epoch-start.packet" {
            clock.recheck_start(native, &packet, &tx.payload)?;
        }
        if !common_publication_ready(config, native, tip, name, &tx)? { return Ok(None); }
        handover_votes::current(native, tip, import)?;
        self.dispatchable_publication(tx)
    }
}

#[cfg(test)]
mod tests {
    use super::fee_generation;

    #[test]
    fn v7_original_fees_remain_bound_to_static_initial_packets_and_named_inputs() {
        use super::{Entry, Hash64, original_fee_input, is_v7_extension};
        let id=Hash64::from_u64_word;
        let (assignment, authority, policy)=(id(1),id(2),id(3));
        let round=kaspa_consensus_core::palw_tb1::vss_public::successor_ready::common_round_ref(assignment, super::RecoveryPurpose::Role);
        let point=format!("{}:0",id(4));
        let mut row=Entry {assignment,packet:"epoch-start.packet".into(),outpoint:point.clone()};
        for valid in ["epoch-start.packet".to_owned(),format!("{authority}.packet"),format!("ready-packet-{round}-2-3"),
            format!("certificate-reference-{round}.packet")] {
            row.packet=valid;
            assert!(original_fee_input(&row,assignment,authority).is_ok());
            assert!(!is_v7_extension(policy,&row).unwrap());
        }
        for invalid in ["v7-role-fee-1-0.packet".to_owned(),format!("ready-packet-{round}-2-4"),format!("ready-packet-{authority}-2-3"),format!("{}.packet",id(5)),
            "resident-role-publication-v1.packet".to_owned(),"freeze-certificate-abc.packet".to_owned()] {
            row.packet=invalid;
            assert!(original_fee_input(&row,assignment,authority).is_err());
        }
        row.packet="joint-ready.packet".into();row.assignment=policy;
        assert!(original_fee_input(&row,assignment,authority).is_err());
        row.assignment=assignment;row.outpoint="ordinary-policy".into();
        assert!(original_fee_input(&row,assignment,authority).is_err());
    }

    #[test]
    fn v7_extension_accepts_only_the_selected_mandate_and_dedicated_inputs() {
        use super::{Entry, Hash64, is_v7_extension};
        let policy = Hash64::from_bytes([1;64]);
        let token = Entry { assignment:policy, packet:misaka_palw_remote::tb1_exposure::resident_authority::duty_keys::DUTY_KEY_FEE_TOKEN.into(), outpoint:"ordinary-policy".into() };
        assert!(is_v7_extension(policy, &token).unwrap());
        assert!(!is_v7_extension(Hash64::default(), &token).unwrap());
        let mut funding = Entry { assignment:policy, packet:"v7-role-fee-1-0.packet".into(), outpoint:format!("{policy}:1") };
        assert!(is_v7_extension(policy, &funding).unwrap());
        funding.packet = "epoch-start.packet".into();
        assert!(!is_v7_extension(policy, &funding).unwrap());
    }

    #[test]
    fn isolated_role_fee_rows_have_unambiguous_generation_and_input_ordinals() {
        assert_eq!(fee_generation("role-freeze.packet").unwrap(), None);
        assert_eq!(fee_generation("v7-role-fee-0-3.packet").unwrap(), Some(0));
        assert_eq!(fee_generation("v7-role-fee-1-3.packet").unwrap(), Some(1));
        for invalid in ["v7-role-fee-00-3.packet", "v7-role-fee-1-01.packet",
                        "v7-role-fee-256-3.packet", "v7-role-fee-1-.packet"] {
            assert!(fee_generation(invalid).is_err());
        }
    }
}
