//! A consent payment is independent of the later winner-only key binding.
//! Never charge a successor's protected continuation lane for a candidacy.
use super::*;
use kaspa_consensus_core::{
    mldsa87_primitives::mldsa87_key_id,
    palw_tb1::{
        common_role::{funded, intent},
    },
};
use kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier;

impl Exchange {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn funded_enrollment(
        &mut self,
        worker: &duty_keys::Worker,
        fees: &mut Fees,
        native: &dyn ConsensusApi,
        config: &Config,
        tip: Hash64,
        import: u64,
        spent: &impl Fn(TransactionOutpoint) -> bool,
        protected: &[TransactionOutpoint],
    ) -> io::Result<Option<Transaction>> {
        let Some(plan) = worker.enrollment(native, tip, import)? else { return Ok(None) };
        self.settings.check_enrollment_routes(worker.endpoint_id())?;
        let policy = fees.policy.as_mut().ok_or_else(|| invalid("ROLE enrollment needs a finite payer policy"))?;
        if policy.sponsor_id() != plan.grant.fee_policy || plan.grant.payer != mldsa87_key_id(fees.payer.verification_key.as_slice()) {
            return Err(invalid("ROLE enrollment payer or operation policy changed"));
        }
        let cap = fees.cap.min(plan.grant.maximum_fee_per_join_sompi);
        let mandate = plan.grant.id()?;
        let key_action = policy.enrollment_key_payment(mandate, worker.id(), plan.generation)?;
        let action = action_id(config.params.genesis.hash, mandate, &format!("role-intent-{}", plan.generation))?;
        let daa = native.get_virtual_daa_score();
        let payer = &fees.payer.verification_key;
        let root = &fees.journal;
        let restored = policy.has_reservation(action);
        let mut shape = plan.statement.message(false);
        shape.resize(intent::JOIN_LEN, 0);
        let blocked = |p| spent(p) || protected.contains(&p) || fees.named_inputs.contains(&p) || p == plan.grant.bond.0;
        if spent(plan.grant.bond.0) {
            return Ok(None);
        }
        policy.bind_continuation(worker.id(), plan.predecessor, action, daa)?;
        let allowed = policy.available_role_sources(root, native, action, FeeUse::Shared)?;
        let bounded_role = funded::active(&config.params, plan.candidate.1);
        let cost = PacketCost {
            bounded_role,
            seat_source: (fees.split_role && allowed.is_none()).then_some(false),
            ..PacketCost::selected_job(&shape, cap)
        };
        let Some((point, entry, class)) = policy.select_ordinary(root, native, config, tip, import, action, cost, &|p| {
            blocked(p) || allowed.as_ref().is_some_and(|set| !set.contains(&p))
        })?
        else {
            return Ok(None);
        };
        let placeholder = prepare_holder_carrier(config, payer, point, &entry, shape, cap).map_err(io::Error::other)?;
        funded::check_payment(&config.params, plan.candidate.1, placeholder.unsigned_transaction(), &entry, false)?;
        let coins = [(point, entry.clone())];
        let quote = autonomy_policy::reservation(action, &[], &coins, class, &placeholder, tip, import, daa)?;
        policy.check_unsigned_cost(&quote)?;
        // Reprice the same dedicated coin on a retry as well. Older JOINs
        // have no retained quote and keep their original replay contract.
        let future = if !restored || policy.has_enrollment_budget(key_action) {
            // Budget only. The actual KEY still requires a selected assignment.
            if policy.has_reservation(key_action) {
                return Err(invalid("key fee for this generation already committed"));
            }
            let key = super::standby::key_template(plan.scheduled);
            policy.bind_continuation(worker.id(), plan.predecessor, key_action, daa)?;
            let key_allowed = policy.enrollment_preview(root, native, action, key_action)?;
            let cost = PacketCost {
                seat_source: (fees.split_role && key_allowed.is_none()).then_some(true),
                bounded_role,
                pending_input: if restored { 0 } else { entry.amount },
                ..PacketCost::selected_job(&key, fees.cap)
            };
            let Some((other, utxo, kind)) = policy.select_ordinary(root, native, config, tip, import, key_action, cost, &|p| {
                p == point || blocked(p) || key_allowed.as_ref().is_some_and(|set| !set.contains(&p))
            })?
            else {
                return Ok(None);
            };
            check_role_source(native, other, &utxo, spent)?;
            if native.get_checked_selected_utxo_entry_v1(other)?.as_ref() != Some(&utxo) {
                return Ok(None);
            }
            let prepared = prepare_holder_carrier(config, payer, other, &utxo, key, fees.cap).map_err(io::Error::other)?;
            funded::check_payment(&config.params, plan.candidate.1, prepared.unsigned_transaction(), &utxo, false)?;
            let later = autonomy_policy::reservation(key_action, &[], &[(other, utxo.clone())], kind, &prepared, tip, import, daa)?;
            if restored {
                policy.check_key_quote(root, &later)?;
            } else {
                policy.check_enrollment_pair(&quote, &later)?;
            }
            duty_keys::key_relay::preflight(root, &plan.grant, later.fee_sompi)?;
            policy.bind_continuation(worker.id(), plan.predecessor, action, daa)?;
            Some((later, other, utxo))
        } else {
            None
        };
        let current = || -> io::Result<()> {
            plan.live(worker, native)?;
            if let Some((_, other, utxo)) = &future {
                check_role_source(native, *other, utxo, spent)?;
                if native.get_checked_selected_utxo_entry_v1(*other)?.as_ref() != Some(utxo) {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
            }
            check_role_source(native, point, &entry, spent)?;
            if spent(plan.grant.bond.0) || native.get_checked_selected_utxo_entry_v1(point)?.as_ref() != Some(&entry) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            plan.clock.check(native)
        };
        current()?;
        let Some(packet) = plan.packet(
            worker,
            native,
            || {
                if !restored {
                    self.check_first_enrollment(worker, mandate, plan.statement.id(), import)?;
                    current()?;
                }
                Ok(())
            },
            &current,
        )?
        else {
            return Ok(None);
        };
        let prepared = prepare_holder_carrier(config, payer, point, &entry, packet, cap).map_err(io::Error::other)?;
        let binding = borsh::to_vec(&(
            b"MISAKA/TB1/resident-enrollment/fee/v1".as_slice(),
            mandate,
            plan.predecessor,
            plan.generation,
            plan.statement.id(),
            &coins,
            cap,
            prepared.unsigned_transaction(),
        ))?;
        let record = autonomy_policy::reservation(action, &binding, &coins, class, &prepared, tip, import, daa)?;
        if record.fee_sompi != quote.fee_sompi || record.signed_bytes != quote.signed_bytes {
            return Err(invalid("ROLE enrollment differs from its exact fee preflight"));
        }
        // Do not pin a continuation source while waiting for an offline owner.
        current()?;
        policy.pin_role_input(root, native, tip, import, action, point, entry.amount, FeeUse::Shared)?;
        let hold = future.as_ref().filter(|_| !restored).map(|(key, _, _)| key.clone());
        policy.reserve_enrollment(root, config, record, hold)?;
        current()?;
        if !restored {
            let protected = kaspa_consensus_core::palw_tb1::common_role::handover::generation::key_intake::enabled(
                &config.params, plan.candidate.1);
            kaspa_core::info!("[palw-tb1-holder] JOIN round={} mandate={mandate} candidateDaa={} owner={} operator={} worker={} channels=EXEC,PANEL,ROLE joinEndBlue={} joinEndDaa={} grantEndDaa={} fundedControls={bounded_role} protectedIntake={protected} joinFee={} reservedKeyFee={:?} custody=ResidentJournal relayConfigured={}",
                plan.statement.round, plan.candidate.1, plan.grant.owner, plan.grant.operator, plan.grant.worker,
                plan.join_end.0, plan.join_end.1, plan.grant.expires_daa, quote.fee_sompi,
                future.as_ref().map(|(reservation, _, _)| reservation.fee_sompi), plan.grant.relay_key_fee_cap_sompi.is_some());
        }
        let tx = action_journal::sign_reserved(
            root,
            action,
            &binding,
            &format!("role-enrollment-{action}.borsh"),
            &prepared,
            &fees.payer,
            || {
                policy.verify_held(action)?;
                policy.check_continuation_send(native.get_virtual_daa_score())?;
                current()
            },
        )?;
        funded::check_payment(&config.params, plan.candidate.1, &tx, &entry, true)?;
        policy.note_signed_change(root, action, &tx)?;
        current()?;
        self.dispatchable_publication(tx)
    }
}
