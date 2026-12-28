//! Replay one selected non-paying Original from its actual EXEC batch.
//! Every sibling's signed allocation belongs to the freeze. Sibling prompts,
//! models and current funding keys are neither needed nor substituted here.
use super::super::terminal_case::{history, read_accepted_block};
use super::*;
use kaspa_consensus_core::{
    palw_model_market_v1::moe2::award_reference::Moe2AwardSource, palw_tb1::qf1_original_carrier::authenticate_certified_original,
};

type Digest64 = [u8; 64];

// Only memoize a successful full-roster verification. A freeze root alone
// does not identify the literal signatures or quote consents in the carrier.
#[derive(Clone, PartialEq, Eq)]
struct RosterScope {
    tip: Hash64,
    epoch: u64,
    generation: u64,
    actor: Hash64,
    original: Hash64,
    receipt: Hash64,
    expiry: u64,
    close: Hash64,
    slot: u64,
    registration: Digest64,
    funding: Digest64,
    payload: Digest64,
}

struct SignedTarget {
    owner: MLDSA87Signature,
    consent: Option<MLDSA87Signature>,
}

#[derive(Default)]
pub(super) struct RosterCache(std::sync::Mutex<Option<(RosterScope, Arc<SignedTarget>)>>);

impl RosterCache {
    fn checked(
        &self,
        scope: RosterScope,
        current: impl Fn() -> io::Result<()>,
        verify: impl FnOnce() -> io::Result<SignedTarget>,
    ) -> io::Result<Arc<SignedTarget>> {
        current()?;
        let mut cache = self.0.try_lock().map_err(|_| io::ErrorKind::WouldBlock)?;
        if let Some((_, row)) = cache.as_ref().filter(|(id, _)| id == &scope) {
            return Ok(Arc::clone(row));
        }
        *cache = None;
        let row = Arc::new(verify()?);
        current()?;
        *cache = Some((scope, Arc::clone(&row)));
        Ok(row)
    }
}

#[derive(Default)]
struct Roster {
    allocations: BTreeMap<u64, (Digest64, Digest64)>,
    keys: BTreeSet<Digest64>,
}

impl Roster {
    fn observe(&mut self, slot: u64, key: Digest64, funding: Digest64) -> io::Result<()> {
        if self.allocations.last_key_value().is_some_and(|(&previous, _)| slot <= previous) || !self.keys.insert(key) {
            return Err(invalid("duplicate or unordered selected EXEC registration"));
        }
        self.allocations.insert(slot, (key, funding));
        Ok(())
    }

    fn check(
        &self,
        preparation: Hash64,
        rounds: Digest64,
        expected: Digest64,
        slot: u64,
        target: (Digest64, Digest64),
    ) -> io::Result<()> {
        if self.allocations.get(&slot) != Some(&target)
            || input_set_root(preparation, rounds, &self.allocations).map_err(|_| invalid("selected EXEC roster overflow"))?
                != expected
        {
            return Err(invalid("selected evaluation slot or full EXEC roster differs from its freeze"));
        }
        Ok(())
    }
}

fn signature(bytes: &[u8]) -> io::Result<MLDSA87Signature> {
    Ok(MLDSA87Signature::new(bytes.try_into().map_err(|_| invalid("malformed selected EXEC signature"))?))
}

fn selected_view(
    native: &dyn ConsensusApi,
    tip: Hash64,
    deadline: Instant,
) -> io::Result<(u64, Option<u64>, impl Fn() -> io::Result<()> + '_)> {
    let generation = native.palw_producer_read_generation_v1();
    let epoch = stable_import_epoch(native)?;
    Ok((epoch, generation, move || {
        if Instant::now() >= deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        check_audit_view(native, tip, epoch)?;
        if native.is_consensus_in_transitional_ibd_state() || generation != native.palw_producer_read_generation_v1() {
            return Err(Tb1HistoryError::ViewChanged { parent: tip }.into());
        }
        Ok(())
    }))
}

impl EvaluationWorker<'_> {
    /// The caller owns an immutable selected-state snapshot, an independent
    /// tokenizer and an explicit resource budget. No signing key is required.
    #[allow(clippy::too_many_arguments)]
    pub fn poll_selected(
        &self,
        native: &dyn ConsensusApi,
        state: &PalwChainStateV2,
        original: Hash64,
        prompt: &Qf1Prompt,
        max_records: usize,
        max_job_tokens: usize,
        deadline: Instant,
        evidence: Option<Qf1TerminalCarrier<'_>>,
    ) -> io::Result<EvaluationProgress> {
        if self.max_close_bytes == 0 || self.max_blocks == 0 || max_records == 0 || prompt.job_tokens().len() > max_job_tokens {
            return Err(invalid("missing evaluation capacity or oversized prompt"));
        }
        let tip = state.last_point().ok_or(io::ErrorKind::WouldBlock)?.block;
        let (epoch, generation, current) = selected_view(native, tip, deadline)?;
        current()?;
        let result: io::Result<EvaluationProgress> = (|| {
            let (receipt, expiry) = state.qf1_original_receipt(original).ok_or(io::ErrorKind::WouldBlock)?;
            let actor = actor_id(self.key);
            if state.qf1_evaluation_actor(original) != Some(actor) {
                return Err(invalid("no non-paying G14 assignment for this worker"));
            }
            let source_block = read_accepted_block(native, receipt)?;
            let source = Moe2AwardSource::from_transactions(source_block.transactions.iter()).map_err(|e| invalid(e.reason()))?;
            let reference = source.reference;
            let (close, slot) = (reference.close, reference.slot);
            if reference.claim != original || state.qf1_source_close(original).is_some_and(|id| id != close) {
                return Err(invalid("different evaluation Original reference"));
            }
            let (claim, intake) = state.qf1_original_for_slot(close, slot)?.ok_or(io::ErrorKind::WouldBlock)?;
            if (claim, intake.original_block, intake.deadline) != (original, receipt, expiry) {
                return Err(invalid("different evaluation intake"));
            }
            let (accepted, certificate) = state.read_certified_exec(tip, close)?;
            for (earlier, later) in [(close, certificate.certificate()), (certificate.certificate(), receipt), (receipt, tip)] {
                if !native.is_chain_ancestor_of(earlier, later).map_err(history)? {
                    return Err(invalid("evaluation close, certificate and Original do not share a selected branch"));
                }
            }
            current()?;
            let block = read_accepted_block(native, close)?;
            // Bound bytes and count *before* walking any signatures.
            let carrier = ExecCloseCarrier::from_block(&block, max_records, self.max_close_bytes)
                .map_err(|_| invalid("malformed or oversized selected evaluation close"))?;
            let preparation = accepted.preparation;
            let rounds = state.tb1_prepared_mining_pair(preparation, tip)?.ok_or(io::ErrorKind::WouldBlock)?;
            let closure = carrier.closure;
            if accepted.preparation_for(close) != Some(carrier.preparation)
                || accepted.selected_parent() != native.get_ghostdag_data(close).map_err(history)?.selected_parent
                || carrier.qualified_rounds.as_bytes() != rounds.commitment()
                || closure.round.id() != rounds.exec().id()
                || closure.qual_root != rounds.exec_qual()
                || closure.commitment(accepted.selected_parent()) != accepted.freeze_id
                || !native.palw_coinbase_commits_to(closure.round.chain_id, preparation, &rounds.commitment()).map_err(history)?
            {
                return Err(invalid("evaluation close differs from selected qualification or parent"));
            }
            drop(carrier);
            let (_, reg, funding, context) =
                authenticate_certified_original(&closure.round.chain_id, state, source, &block, &source_block).map_err(invalid)?;
            if !reg.is_qf1_evaluation_only()
                || intake.registration.as_bytes() != reg.key
                || intake.funding_ref.as_bytes() != funding
                || reg.deadline_exclusive_daa != expiry
                || reg.policy.as_bytes() != closure.policy_root
                || !native.is_chain_ancestor_of(preparation, reg.registration_anchor).map_err(history)?
            {
                return Err(invalid("different certified evaluation input"));
            }
            let owner = MLDSA87VerificationKey::new(*reg.owner);
            let terms = ExecInputTerms::from_evaluation_context(context, prompt, &rounds, &owner, max_job_tokens)?;
            current()?;

            // The accepted body binds the original consent signatures verified
            // at preparation. Recheck every owner signature, consent presence
            // and funding reference with the same selected-close reader.
            let verify = || -> io::Result<SignedTarget> {
                let mut roster = Roster::default();
                let mut target = None;
                ExecCloseCarrier::visit_accepted_registration_bytes_v1(&block, &accepted, |index, fee, row, bytes, sig, consent| {
                    current()?;
                    roster.observe(index, row.key, fee)?;
                    if index == slot {
                        if bytes != context || row.owner != reg.owner || row.key != reg.key || fee != funding {
                            return Err(invalid("different signed evaluation slot"));
                        }
                        target = Some((signature(sig)?, consent.map(signature).transpose()?));
                    }
                    Ok(())
                })?;
                roster.check(preparation, rounds.commitment(), closure.consumer_set_root, slot, (reg.key, funding))?;
                let (signed, consent) = target.ok_or_else(|| invalid("selected evaluation signature missing"))?;
                Ok(SignedTarget { owner: signed, consent })
            };
            let signed = match (self.resident, generation) {
                (Some(resident), Some(generation)) => {
                    let tx = kaspa_consensus_core::palw_tb1::exec_close_carrier::carrier_transaction(&block.transactions)
                        .map_err(|_| invalid("missing signed evaluation close"))?;
                    let scope = RosterScope {
                        tip,
                        epoch,
                        generation,
                        actor,
                        original,
                        receipt,
                        expiry,
                        close,
                        slot,
                        registration: reg.key,
                        funding,
                        payload: *blake2b_simd::blake2b(&tx.payload).as_array(),
                    };
                    resident.roster.checked(scope, &current, verify)?
                }
                _ => Arc::new(verify()?),
            };
            // Keep this one-slot projection local. Its root was recomputed from
            // ALL signed rows above. It must never be used to build a new close.
            let entry = RegisteredInput {
                context: context.to_vec(),
                terms: &terms,
                owner: &owner,
                signature: &signed.owner,
                quote_consent: signed.consent.as_ref(),
                funding_ref: funding,
            };
            let inputs = ExecInputBatch {
                audit_material_directory: None,
                root: closure.consumer_set_root,
                preparation,
                rounds,
                entries: BTreeMap::from([(slot, entry)]),
            };
            current()?;
            self.poll(&inputs, native, state, close, slot, original, deadline, evidence)
        })();
        // A stale read must be retried even when history appeared malformed.
        current()?;
        result
    }
}

#[cfg(test)]
mod tests;
