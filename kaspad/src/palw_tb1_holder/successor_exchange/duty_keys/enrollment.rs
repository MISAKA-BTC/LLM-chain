//! Resident pre-draw consent. A generation can acquire exactly one immutable
//! request. A replacement branch may replay it but cannot repurpose that slot.
use super::super::funding::CandidateGuard;
use super::*;
use kaspa_consensus_core::{
    mldsa87_primitives::mldsa87_key_id,
    palw_state_v2::palw_operator_id_v2,
    palw_tb1::common_role::{
        CommonRoleSeat, CommonRoleTerms,
        intent::{self, Statement},
    },
    tx::UtxoEntry,
};
use libcrux_ml_dsa::ml_dsa_87;
use misaka_palw_remote::tb1_exposure::{
    common_keys::intent as signer,
    resident_authority::enrollment::{FILE, Mandate, ROLES},
};
use std::path::Path;

pub(in crate::palw_tb1_holder) struct Plan {
    pub grant: Mandate,
    pub statement: Statement,
    pub predecessor: Hash64,
    pub generation: u16,
    pub clock: CandidateGuard,
    pub tip: Hash64,
    pub import: u64,
    pub candidate: (u64, u64),
    pub scheduled: bool,
    pub join_end: (u64, u64),
    collateral: u64,
}

fn read_grant(worker: &Worker) -> io::Result<Option<Mandate>> {
    if worker.params.palw_tb1_generation.is_none_or(|r| !r.candidate_intent) {
        return Ok(None);
    }
    let Some(data) = bounded_packet(&worker.journal.join(FILE), 65536)? else { return Ok(None) };
    let grant: Mandate = serde_json::from_slice(&data)?;
    grant.scope(&worker.terms)?;
    if worker.params.palw_tb1_generation.is_none_or(|r| r.id() != grant.rules)
        || worker.activation.is_some()
        || worker.journal.join("role-intent.stop").try_exists()?
    {
        return Ok(None);
    }
    Ok(Some(grant))
}

fn verify_approvals(worker: &Worker, grant: &Mandate) -> io::Result<()> {
    for role in ROLES {
        let proof = bounded_packet(&worker.journal.join(format!("role-intent-{role}.approval")), 2592 + 4627)?
            .ok_or_else(|| invalid("missing explicit enrollment principal"))?;
        grant.verify(role, &proof)?;
    }
    Ok(())
}

fn approved(worker: &Worker, grant: &Mandate) -> io::Result<()> {
    verify_approvals(worker, grant)?;
    retain_duty_record(&worker.journal, "role-intent-authority-v1", grant.id()?.as_byte_slice())
}

impl Worker {
    pub(in crate::palw_tb1_holder) fn enrollment(
        &self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        import: u64,
    ) -> io::Result<Option<Plan>> {
        Ok(self.inspect_enrollment(native, tip, import, false)?.map(|(plan, _)| plan))
    }

    pub(in crate::palw_tb1_holder) fn finite_candidate(&self) -> bool {
        matches!(self.terms.version, 5 | 6)
            && self.params.uses_genesis_contract()
            && self.params.palw_tb1_generation.is_some_and(|rules| rules.candidate_intent)
    }

    /// Unlike enrollment, this view may inspect an already accepted JOIN
    /// during the freeze. It never retains approvals or opens a signing slot.
    pub(in crate::palw_tb1_holder) fn standby_enrollment(
        &self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        import: u64,
    ) -> io::Result<Option<(Plan, bool)>> {
        if !self.finite_candidate() {
            return Ok(None);
        }
        let Some((plan, registered)) = self.inspect_enrollment(native, tip, import, true)? else { return Ok(None) };
        verify_approvals(self, &plan.grant)?;
        self.check_staged_custody()?;
        let split = self.split_worker()?;
        let label = plan.label()?;
        if plan.check_slot(self, split)? {
            let expected = plan.slot_body(split)?;
            if bounded_packet(&self.journal.join(format!("{label}.slot")), expected.len())?.as_ref() != Some(&expected) {
                return Err(invalid("standby generation was pinned to a different enrollment"));
            }
        }
        if let Some(proof) = bounded_packet(&self.journal.join(format!("{label}.proof")), intent::REQUEST_LEN)? {
            plan.check_request(self, &proof)?;
        } else if !registered && !plan.same_owner(self) {
            let seed = local_keys::read_operator_seed(&self.root.join("resident-duty-operator-87.seed"))?;
            if palw_operator_id_v2(ml_dsa_87::generate_key_pair(seed).verification_key.as_slice()) != plan.grant.operator {
                return Err(invalid("standby operator differs from the enrollment mandate"));
            }
        }
        plan.live(self, native)?;
        Ok(Some((plan, registered)))
    }

    fn inspect_enrollment(
        &self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        import: u64,
        standby: bool,
    ) -> io::Result<Option<(Plan, bool)>> {
        let Some(grant) = read_grant(self)? else { return Ok(None) };
        handover_votes::current(native, tip, import)?;
        let clock = CandidateGuard::for_packet(intent::JOIN, native.palw_producer_read_generation_v1())?;
        let candidate = native.palw_tb1_candidate_clock(tip)?;
        if candidate.1 >= grant.expires_daa
            || !self.staged_scope(candidate.1)
            || candidate.1 < self.terms.not_before_daa
            || self.intents.len() >= usize::from(self.terms.maximum_bindings)
        {
            return Ok(None);
        }
        let mut called = false;
        let mut plan = None;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if called || state.last_point().is_none_or(|p| p.block != tip) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            called = true;
            let Some(epoch) = CommonVssEpoch::from_state(state)? else { return Ok(()) };
            let round = epoch.round_ref(RecoveryPurpose::Role);
            let schedule = &epoch.plan.rounds[2];
            let closed = candidate.0 >= schedule.vss_and_freeze_blue[5]
                || candidate.1 >= schedule.release_from_daa
                || state.tb1_common_role_freeze(round)?.is_some();
            if (!standby && closed) || (standby && candidate.1 >= schedule.deadline_exclusive_daa)
                || state.tb1_common_role_assignment(round)?.is_some()
            {
                return Ok(());
            }
            let Some(generation) = self
                .permitted_generation(state, epoch.assignment)?
                .and_then(|n| n.checked_add(1))
                .filter(|n| (grant.first_successor..=grant.last_successor).contains(n))
            else {
                return Ok(());
            };
            let Some(parent) = epoch.authority_id else { return Ok(()) };
            if state.tb1_cohort_authority(epoch.assignment)? != Some(parent) || state.tb1_cohort_successor(parent)?.is_some() {
                return Ok(());
            }
            let terms: CommonRoleTerms = if let Some(h) = state.tb1_common_handover(round)? {
                let prior = state.tb1_common_role_freeze(h.source_round)?.ok_or_else(|| invalid("missing prior ROLE terms"))?;
                if h.assignment != epoch.assignment
                    || h.round() != round
                    || prior.id() != h.assignment
                    || prior.round != h.source_round
                {
                    return Err(invalid("wrong selected ROLE predecessor"));
                }
                h.opening.following_terms(state, h.assignment, &prior.terms)?.ok_or_else(|| invalid("invalid ROLE continuation"))?
            } else if epoch.epoch_number == 1 {
                crate::palw_tb1_holder::read_configuration(&self.root.join("initial-role-terms.borsh"))?
            } else {
                return Err(invalid("missing selected ROLE handover"));
            };
            let bond = state.bond(&grant.bond).ok_or_else(|| invalid("enrollment bond is not registered"))?;
            if bond.pubkey.as_slice() != self.keys[0]
                || bond.operator_id != grant.operator
                || terms.next_schedule != grant.rules
                || terms.exposure_sompi > self.terms.maximum_role_exposure_sompi
                || terms.service_until_exclusive > self.terms.maximum_service_until_daa
                || terms.evidence_until_exclusive > self.terms.maximum_evidence_until_daa
            {
                return Err(invalid("enrollment changes bond, rules, exposure or duty horizon"));
            }
            let [exec, panel, role] = self.terms.channels;
            let statement = Statement {
                network: kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
                    self.params.net.to_string().as_bytes(),
                    Some(self.params.genesis.hash),
                ),
                round,
                terms,
                participant: CommonRoleSeat { operator: grant.operator, bond: grant.bond },
                keys: [common_keys::channel_commitment(&self.keys[1]), exec, panel, role],
            };
            let registered = statement.already_recorded(state)?;
            if registered {
                if !standby || !statement.active_on(state)? {
                    return Ok(());
                }
            } else {
                if closed {
                    return Ok(());
                }
                statement.review(&self.params, state, candidate.0, candidate.1, false)?;
            }
            plan = Some((Plan {
                grant: grant.clone(),
                statement,
                predecessor: epoch.assignment,
                generation,
                clock,
                tip,
                import,
                candidate,
                scheduled: self.terms.version == 6,
                join_end: (schedule.vss_and_freeze_blue[5], schedule.release_from_daa),
                collateral: bond.collateral,
            }, registered));
            Ok(())
        })?;
        if !called {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        if let Some((p, _)) = &plan {
            p.live(self, native)?;
        }
        Ok(plan)
    }
}

// The network evaluates the next candidate, while fee selection uses the
// virtual view. Neither view alone can approve the same JOIN. A retained
// bond with sufficient value but a different acceptance point is stale too.
fn check_join_view(
    planned: (u64, u64),
    actual: (u64, u64),
    virtual_daa: u64,
    expires: u64,
    collateral: u64,
    selected: Option<&UtxoEntry>,
    virtual_coin: Option<&UtxoEntry>,
) -> io::Result<()> {
    if actual != planned
        || virtual_daa != planned.1
        || planned.1 >= expires
        || selected.is_none_or(|u| u.amount < collateral)
        || selected != virtual_coin
    {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(())
}

impl Plan {
    fn label(&self) -> io::Result<String> {
        Ok(format!("enroll-{}-{}", self.grant.id()?, self.generation))
    }
    pub(in crate::palw_tb1_holder) fn live(&self, worker: &Worker, native: &dyn ConsensusApi) -> io::Result<()> {
        handover_votes::current(native, self.tip, self.import)?;
        self.clock.check(native)?;
        let daa = native.get_virtual_daa_score();
        if read_grant(worker)?.as_ref() != Some(&self.grant) || native.is_consensus_in_transitional_ibd_state() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        worker.time(daa, true)?;
        check_join_view(
            self.candidate,
            native.palw_tb1_candidate_clock(self.tip)?,
            daa,
            self.grant.expires_daa,
            self.collateral,
            native.get_checked_selected_utxo_entry_v1(self.grant.bond.0)?.as_ref(),
            native.get_checked_virtual_utxo_entry_v1(self.grant.bond.0)?.as_ref(),
        )?;
        handover_votes::current(native, self.tip, self.import)?;
        self.clock.check(native)
    }

    fn slot_body(&self, split: bool) -> io::Result<Vec<u8>> {
        borsh::to_vec(&(self.predecessor, self.grant.id()?, self.statement.id(), split))
    }

    fn check_slot(&self, worker: &Worker, split: bool) -> io::Result<bool> {
        let label = self.label()?;
        let present = |suffix: &str| worker.journal.join(format!("{label}.{suffix}")).try_exists();
        let pinned = present("slot")?;
        check_history(
            pinned,
            present("proof")?,
            present("received")?,
            present("request")?,
            present("owner")?,
            present("accepted")?,
            split,
        )?;
        Ok(pinned)
    }

    fn pin(&self, worker: &Worker, split: bool, first_slot: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        // An offline peer must never prevent recovery of an existing slot.
        if !self.check_slot(worker, split)? {
            first_slot()?;
        }
        // One slot per certified generation, including across replacing branches.
        let body = self.slot_body(split)?;
        retain_duty_record(&worker.journal, &format!("{}.slot", self.label()?), &body)
    }
    fn same_owner(&self, worker: &Worker) -> bool {
        self.grant.operator == palw_operator_id_v2(&worker.keys[0])
    }
    fn check_request(&self, worker: &Worker, bytes: &[u8]) -> io::Result<()> {
        if self.same_owner(worker) {
            self.statement.check_workers(&self.statement.message(false), bytes)
        } else if Statement::request(bytes)?.id() != self.statement.id() {
            Err(invalid("operator opened a different enrollment"))
        } else {
            Ok(())
        }
    }
    fn check_reply(&self, worker: &Worker, proof: &[u8], packet: &[u8]) -> io::Result<()> {
        if !intent::framed(packet) || !packet.starts_with(&self.statement.message(false)) {
            return Err(invalid("wrong signed ROLE enrollment"));
        }
        let start = self.statement.message(false).len();
        let proof_start = if self.same_owner(worker) { 0 } else { start };
        if !packet.ends_with(&proof[proof_start..]) {
            return Err(invalid("owner changed the enrolled operational proofs"));
        }
        Ok(())
    }

    fn owner_packet(
        &self,
        worker: &Worker,
        native: &dyn ConsensusApi,
        proof: &[u8],
        split: bool,
        custody: impl Fn() -> io::Result<()>,
    ) -> io::Result<Vec<u8>> {
        self.check_request(worker, proof)?;
        let owner = worker.root.join("resident-duty-owner-87.seed");
        let label = self.label()?;
        let saved = worker.journal.join(format!("{label}.owner"));
        let mut result = None;
        native.palw_tb1_read_schedule_state(self.tip, self.tip, &mut |state| {
            if result.is_some() || state.last_point().is_none_or(|p| p.block != self.tip) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            let (blue, daa) = self.candidate;
            self.statement.review(&worker.params, state, blue, daa, false)?;
            custody()?;
            self.live(worker, native)?;
            self.pin(worker, split, || Ok(()))?;
            retain_duty_record(&worker.journal, &format!("{label}.received"), proof)?;
            let packet = if let Some(saved) = bounded_packet(&saved, intent::JOIN_LEN)? {
                saved
            } else {
                let request = if self.same_owner(worker) {
                    let pair = ml_dsa_87::generate_key_pair(local_keys::read_operator_seed(&owner)?);
                    if mldsa87_key_id(pair.verification_key.as_slice()) != self.grant.owner {
                        return Err(invalid("different owner key"));
                    }
                    // Pinning and syncing the request may outlive the candidate.
                    custody()?;
                    self.live(worker, native)?;
                    signer::complete_request(&self.statement, proof, &pair, &worker.journal).map_err(invalid)?
                } else {
                    proof.to_vec()
                };
                retain_duty_record(&worker.journal, &format!("{label}.request"), &request)?;
                custody()?;
                self.live(worker, native)?;
                let signed = signer::authorize(
                    &worker.params,
                    state,
                    self.candidate,
                    &request,
                    self.statement.id(),
                    false,
                    &owner,
                    &worker.journal,
                )
                .map_err(invalid)?;
                retain_duty_record(&worker.journal, &format!("{label}.owner"), &signed)?;
                signed
            };
            self.check_reply(worker, proof, &packet)?;
            intent::review_packet(&worker.params, state, blue, daa, &packet)?;
            result = Some(packet);
            Ok(())
        })?;
        result.ok_or_else(|| io::ErrorKind::WouldBlock.into())
    }

    pub(super) fn serve(
        &self,
        worker: &Worker,
        native: &dyn ConsensusApi,
        exchange: &Path,
        custody: impl Fn() -> io::Result<()>,
    ) -> io::Result<()> {
        let label = self.label()?;
        let path = exchange.join(format!("{label}.proof"));
        let Some(proof) = bounded_packet(&path, intent::REQUEST_LEN)? else { return Ok(()) };
        approved(worker, &self.grant)?;
        let check = || {
            custody()?;
            if bounded_packet(&path, intent::REQUEST_LEN)?.as_deref() != Some(proof.as_slice()) {
                return Err(invalid("enrollment request changed during signing"));
            }
            Ok(())
        };
        let response = format!("{label}.packet");
        if let Some(bytes) = bounded_packet(&exchange.join(&response), intent::JOIN_LEN)? {
            if bounded_packet(&worker.journal.join(format!("{label}.owner")), intent::JOIN_LEN)?.as_ref() != Some(&bytes) {
                return Err(invalid("SigningStateUncertain: owner exchange has no matching retained response"));
            }
        }
        let packet = self.owner_packet(worker, native, &proof, true, &check)?;
        check()?;
        self.live(worker, native)?;
        retain_duty_record(exchange, &response, &packet)
    }

    pub(in crate::palw_tb1_holder) fn packet(
        &self,
        worker: &Worker,
        native: &dyn ConsensusApi,
        first_slot: impl FnOnce() -> io::Result<()>,
        funding: impl Fn() -> io::Result<()>,
    ) -> io::Result<Option<Vec<u8>>> {
        approved(worker, &self.grant)?;
        worker.check_staged_custody()?;
        let split = worker.split_worker()?;
        self.live(worker, native)?;
        self.pin(worker, split, first_slot)?;
        let custody = || {
            if worker.split_worker()? != split {
                return Err(invalid("enrollment custody changed during review"));
            }
            Ok(())
        };
        let label = self.label()?;
        let name = format!("{label}.proof");
        let proof = if let Some(saved) = bounded_packet(&worker.journal.join(&name), intent::REQUEST_LEN)? {
            saved
        } else {
            // A pinned slot bypasses the first-route probe on restart. Reprice
            // neither coin here: both must still match the original funding view.
            custody()?;
            funding()?;
            let operator = worker.root.join("resident-duty-operator-87.seed");
            let bytes =
                signer::resident_bundle(&self.statement, &worker.root, (!self.same_owner(worker)).then_some(operator.as_path()))
                    .map_err(invalid)?;
            retain_duty_record(&worker.journal, &name, &bytes)?;
            bytes
        };
        self.check_request(worker, &proof)?;
        // Recheck before publishing a detached request or asking the local
        // owner to sign. Keep funding reads outside the schedule callback.
        custody()?;
        funding()?;
        let packet = if split {
            let exchange = worker.root.join("exchange");
            let Some(packet) = split_response(&worker.journal, &exchange, &label, &proof)? else { return Ok(None) };
            packet
        } else {
            self.owner_packet(worker, native, &proof, false, custody)?
        };
        self.check_reply(worker, &proof, &packet)?;
        let mut seen = false;
        native.palw_tb1_read_schedule_state(self.tip, self.tip, &mut |state| {
            if seen || state.last_point().is_none_or(|p| p.block != self.tip) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            seen = true;
            intent::review_packet(&worker.params, state, self.candidate.0, self.candidate.1, &packet)
        })?;
        if !seen {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        custody()?;
        funding()?;
        retain_duty_record(&worker.journal, &format!("{label}.accepted"), &packet)?;
        Ok(Some(packet))
    }
}

// Losing the public response after private acceptance does not require a
// second round trip to the owner. Never republish a request in that case.
// The caller verifies the exact slot, proof, response and current selection
// on both paths before the payer may create or recover a reservation.
fn split_response(journal: &Path, exchange: &Path, label: &str, proof: &[u8]) -> io::Result<Option<Vec<u8>>> {
    let name = format!("{label}.proof");
    let reply = exchange.join(format!("{label}.packet"));
    let Some(saved) = bounded_packet(&journal.join(format!("{label}.accepted")), intent::JOIN_LEN)? else {
        retain_duty_record(exchange, &name, proof)?;
        return bounded_packet(&reply, intent::JOIN_LEN);
    };
    if saved.len() != intent::JOIN_LEN
        || !saved.starts_with(intent::JOIN)
        || bounded_packet(&journal.join(&name), intent::REQUEST_LEN)?.as_deref() != Some(proof)
        || bounded_packet(&exchange.join(&name), intent::REQUEST_LEN)?.is_some_and(|row| row != proof)
        || bounded_packet(&reply, intent::JOIN_LEN)?.is_some_and(|row| row != saved)
    {
        return Err(invalid("SigningStateUncertain: split enrollment response differs from the retained original"));
    }
    Ok(Some(saved))
}

fn check_history(slot: bool, proof: bool, received: bool, request: bool, owner: bool, accepted: bool, split: bool) -> io::Result<()> {
    // A split owner never stores worker-side records. A local owner must
    // have accepted the exact earlier worker proof before countersigning.
    if (!slot && (proof || received))
        || (!received && request)
        || (!request && owner)
        || (accepted && !proof)
        || (!split && ((received && !proof) || (accepted && !owner)))
        || (split && received && proof)
    {
        return Err(invalid("SigningStateUncertain: incomplete or mixed ROLE enrollment history"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{UtxoEntry, check_history, check_join_view, intent, split_response};
    use std::fs;

    #[test]
    fn enrollment_never_substitutes_a_virtual_deadline_or_another_candidate() {
        let bond = UtxoEntry { amount: 5, ..Default::default() };
        let check = |candidate, daa, end| check_join_view((41, 9), candidate, daa, end, 5, Some(&bond), Some(&bond));
        assert!(check((41, 9), 9, 10).is_ok());
        assert!(check((41, 9), 9, 9).is_err());
        assert!(check((42, 9), 9, 10).is_err());
        assert!(check((41, 10), 9, 11).is_err());
        assert!(check((41, 9), 8, 10).is_err());
    }

    #[test]
    fn enrollment_requires_the_same_collateral_coin_on_both_views() {
        let bond = UtxoEntry { amount: 5, block_daa_score: 3, ..Default::default() };
        let other = UtxoEntry { block_daa_score: 4, ..bond.clone() };
        let check = |selected, coin, min| check_join_view((41, 9), (41, 9), 9, 10, min, selected, coin);
        assert!(check(Some(&bond), Some(&bond), 5).is_ok());
        assert!(check(Some(&bond), Some(&bond), 6).is_err());
        assert!(check(Some(&bond), Some(&other), 5).is_err());
        assert!(check(Some(&bond), None, 5).is_err());
        assert!(check(None, None, 5).is_err());
    }

    #[test]
    fn split_join_resumes_the_private_original_without_republishing_a_request() {
        let journal = tempfile::tempdir().unwrap();
        let exchange = tempfile::tempdir().unwrap();
        let response = || split_response(journal.path(), exchange.path(), "first", b"proof");
        let request = exchange.path().join("first.proof");
        let reply = exchange.path().join("first.packet");
        fs::write(journal.path().join("first.proof"), b"proof").unwrap();
        assert_eq!(response().unwrap(), None);
        assert_eq!(fs::read(&request).unwrap(), b"proof");
        let mut original = vec![1; intent::JOIN_LEN];
        original[..8].copy_from_slice(intent::JOIN);
        fs::write(&reply, &original).unwrap();
        assert_eq!(response().unwrap().as_ref(), Some(&original));
        fs::write(journal.path().join("first.accepted"), &original).unwrap();
        assert_eq!(response().unwrap().as_ref(), Some(&original));
        fs::remove_file(&reply).unwrap();
        fs::remove_file(&request).unwrap();
        assert_eq!(response().unwrap().as_ref(), Some(&original));
        assert!(!request.exists() && !reply.exists());
        assert_eq!(split_response(journal.path(), exchange.path(), "next", b"proof").unwrap(), None);
    }

    #[test]
    fn split_join_rejects_conflicts_and_read_errors_instead_of_falling_back() {
        let journal = tempfile::tempdir().unwrap();
        let exchange = tempfile::tempdir().unwrap();
        let response = || split_response(journal.path(), exchange.path(), "first", b"proof");
        let request = exchange.path().join("first.proof");
        let reply = exchange.path().join("first.packet");
        let saved = journal.path().join("first.accepted");
        let mut original = vec![1; intent::JOIN_LEN];
        original[..8].copy_from_slice(intent::JOIN);
        fs::write(&saved, &original).unwrap();
        assert!(response().is_err());
        fs::write(journal.path().join("first.proof"), b"proof").unwrap();
        fs::write(&request, b"other").unwrap();
        assert!(response().is_err());
        fs::remove_file(&request).unwrap();
        fs::create_dir(&reply).unwrap();
        assert!(response().is_err());
        fs::remove_dir(&reply).unwrap();
        original[intent::JOIN_LEN - 1] ^= 1;
        fs::write(&reply, &original).unwrap();
        assert!(response().is_err());
        fs::write(&saved, intent::JOIN).unwrap();
        assert!(response().is_err());
    }

    #[test]
    fn split_owner_and_worker_accept_only_coherent_prefixes() {
        for split in [true, false] {
            assert!(check_history(false, false, false, false, false, false, split).is_ok());
            assert!(check_history(true, true, false, false, false, false, split).is_ok());
            assert!(check_history(false, true, false, false, false, false, split).is_err());
            assert!(check_history(true, false, true, false, true, false, split).is_err());
            assert!(check_history(true, false, false, false, false, true, split).is_err());
            assert_eq!(check_history(true, false, true, true, true, false, split).is_ok(), split);
            assert_eq!(check_history(true, true, false, false, false, true, split).is_ok(), split);
            assert_eq!(check_history(true, true, true, true, true, true, split).is_ok(), !split);
        }
    }
}
