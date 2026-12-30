use super::*;
use kaspa_consensus_core::palw_tb1::vss_public::successor_ready::CommonVssEpoch;

pub(super) struct Context {
    pub daa: u64,
    pub clock: IntakeClock,
    pub owners: [[u8;2592];4],
    pub workers: [[u8;2592];4],
}
impl Context {
    pub(super) fn recheck(&self, native: &dyn ConsensusApi, tip: Hash64, import: u64) -> io::Result<()> {
        view::current(native, tip, import)?;
        self.clock.recheck(native, Some(self.daa))
    }
}
pub(super) fn verify_seat(proof:&Consent,context:&Context)->io::Result<()> {
    let seat=usize::from(proof.attempt.seat);
    if seat>=4 {return Err(bad("lease consent seat is out of range"));}
    let message=proof.attempt.lease.message();
    for(key,domain,signature)in[(context.owners[seat],proof.attempt.lease.owner_domain(),proof.owner_signature),
        (context.workers[seat],proof.attempt.lease.worker_domain(),proof.worker_signature)] {
        kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(&MLDSA87VerificationKey::new(key),&message,domain,&MLDSA87Signature::new(signature))
            .map_err(|_|bad("lease consent is not from the native owner and operational key"))?;
    }Ok(())
}
// Legacy V3 uses the activation point. For V4 the shared certificate reader
// supplies the floor, including for the initial grant.
pub(super) fn successor_scope<'a>(
    terms: &Terms,
    assignment: Hash64,
    epoch: u64,
    prior: impl Iterator<Item = &'a CycleLeaseV1>,
) -> Option<Terms> {
    let mut scope = terms.clone();
    if terms.version == CycleLeaseV1::CERTIFIED_SUCCESSOR { return None; }
    if terms.version == CycleLeaseV1::RESIDENT && assignment != terms.initial_assignment {
        for lease in prior.filter(|lease| lease.resident()) {
            if lease.role_epoch >= epoch || lease.role_assignment == assignment {
                return None;
            }
            scope.first_sequence = scope.first_sequence.max(lease.end_sequence_exclusive);
        }
    }
    (scope.first_sequence < scope.end_sequence_exclusive).then_some(scope)
}

// An accepted V3 contract for other sequences does not fulfil this
// policy's consent. The per-assignment journal still permits only the
// original deterministic attempt, even across reorg or drain.
pub(super) fn blocks_exchange(candidate: &CycleLeaseV1, active: &CycleLeaseV1) -> bool {
    if candidate.version == CycleLeaseV1::CERTIFIED_SUCCESSOR || (candidate.resident() && active.resident()) {
        return candidate.conflicts(active);
    }
    active.role_assignment == candidate.role_assignment
}

// Match check_selected_duty at native inclusion. A signed but unadmitted
// lease cannot start after its first preparation boundary. Never rewrite
// first_sequence or free its journal slot when a parent passes that cut.
pub(super) fn within_preparation(lease: &CycleLeaseV1, first_start_ms: u64, projected_ms: u64) -> io::Result<bool> {
    Ok(projected_ms <= lease.phases.absolute(first_start_ms).map_err(bad)?[0])
}

// Read a child before authorizing legacy consent too when a resident
// fence can change which version may enter the next block. A previously
// accepted lease still runs under its original contract.
pub(super) fn intake_clock(
    native: &dyn ConsensusApi, params: &Params, tip: Hash64, version: u16,
) -> io::Result<IntakeClock> {
    let candidate = CycleLeaseV1::resident_version(version)
        || (version == CycleLeaseV1::INDEPENDENT && params.is_paid_devnet())
        || (version == 1 && super::super::has_resident_cut(params));
    IntakeClock::read(native, tip, candidate)
}

impl LeaseSource {
    // Only suppress duplicate onboarding. Never authorize a signature or
    // release from a journal row. Re-read the selected receipt on every poll
    // so a reorg restores normal validation of the original source.
    pub(super) fn already_selected(
        &self, assignment: Hash64, generation: u64, source: Hash64, seat: usize,
        receipt: impl FnOnce(Hash64) -> io::Result<Option<CycleLeaseV1>>,
    ) -> io::Result<bool> {
        if !CycleLeaseV1::resident_version(self.terms.version) { return Ok(false); }
        let Some(old) = self.attempts.iter().find(|a| a.lease.role_assignment == assignment) else {
            return Ok(false);
        };
        let Some(accepted) = receipt(old.lease.id())? else { return Ok(false) };
        self.terms.check_attempt(old)?;
        if accepted != old.lease || accepted.role_epoch != generation || accepted.source_anchor != source
            || usize::from(old.seat) != seat {
            return Err(bad("selected resident lease differs from retained consent or current assignment"));
        }
        Ok(true)
    }

    /// All peers derive from the actual role authorization receipt. A moving
    /// local tip cannot cause another set of owner signatures for this generation.
    pub(super) fn draft_native(&mut self,native:&dyn ConsensusApi,params:&Params,tip:Hash64,import:u64,request:certified::Request)
        ->io::Result<Option<(Attempt,Context)>> {
        view::current(native,tip,import)?;
        let clock = intake_clock(native, params, tip, self.terms.version)?;
        // A policy outside even its drain window cannot fund or sign an
        // independent lease. Do not require historical sources from it to
        // make progress on other lanes. A reorg re-evaluates this next poll.
        if clock.candidate_daa().is_some_and(|daa| !self.terms.allows(daa, false)) {
            return Ok(None);
        }
        let mut selected = Vec::new();
        let mut called=false;
        native.palw_tb1_read_schedule_state(tip,tip,&mut|state|{
            if called{return Err(bad("lease native callback repeated"));}called=true;
            let point=state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
            if point.block != tip { return Err(io::ErrorKind::WouldBlock.into()); }
            let (blue, daa) = clock.scores(point.block, point.blue_score, point.daa_score)?;
            if !params.admits_new_cycle_version(self.terms.version, daa) { return Ok(()); }
            let Some(epoch)=CommonVssEpoch::from_state(state)? else{return Ok(())};
            if self.terms.version == CycleLeaseV1::CERTIFIED_SUCCESSOR {
                selected = self.certified_targets(params, state, &epoch, blue, daa, request)?;
                return Ok(());
            }
            let Some(generation)=successor_generation(state,self.terms.initial_assignment,self.terms.initial_authority,
                epoch.assignment,self.terms.maximum_successor_generations)? else{return Ok(())};
            if epoch.authority_id.is_none(){return Err(bad("lease source requires native key certification"));}
            let source=if generation==0 {self.terms.initial_source_anchor}else{epoch.activated_at};
            if epoch.direct_initial() && (self.terms.version != CycleLeaseV1::RESIDENT
                || generation != 0 || source != epoch.activated_at) {
                return Err(bad("direct TB1 holder grant does not name its selected start"));
            }
            let Some(seat)=epoch.keys.iter().position(|key|key_id(key)==self.terms.worker) else{return Ok(())};
            if self.already_selected(epoch.assignment, epoch.epoch_number, source, seat, |id| {
                Ok(state.fast_cycle_lease(id)?.map(|row| row.lease))
            })? { return Ok(()); }
            selected.push((daa,source,epoch.assignment,epoch.epoch_number,seat,None));Ok(())
        })?;
        if !called{return Err(io::ErrorKind::WouldBlock.into());}
        view::current(native, tip, import)?;
        if self.terms.version == CycleLeaseV1::CERTIFIED_SUCCESSOR {
            self.turns.order(request, &mut selected);
        }
        origins::Origins::select(self.terms.version, request, selected, |origins, target| {
            let Some((attempt, context)) = self.eligible_draft(request, target, || {
                self.draft_target(native, params, tip, import, clock, target, origins)
            })? else {
                return Ok(None);
            };
            if attempt.lease.version == CycleLeaseV1::CERTIFIED_SUCCESSOR {
                if self.exchange_blocked(native, params, tip, import, &attempt.lease)? {
                    return Ok(None);
                }
                context.recheck(native, tip, import)?;
            }
            Ok(Some((attempt, context)))
        })
    }

    fn draft_target(
        &self, native: &dyn ConsensusApi, params: &Params, tip: Hash64, import: u64,
        clock: IntakeClock, target: certified::Target, origins: &mut origins::Origins,
    ) -> io::Result<Option<(Attempt, Context)>> {
        let (daa,source,assignment,generation,seat,certificate) = target;
        let mut result = None;
        let recheck = || {
            view::current(native, tip, import)?;
            clock.recheck(native, Some(daa))
        };
        origins.read(native, tip, source, recheck, |state| {
            let (workers, owners, profile, facts, certified_scope) = if let Some(authority) = certificate {
                let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
                if !self.certificate_in_window(target, point.block, point.daa_score, params.palw_certified_successor_v4)? {
                    return Ok(());
                }
                let row = view::lease_source::read_certified(native, params, state, source)?;
                if row.authority != authority { return Err(bad("changed successor authority at the original certificate")); }
                (row.keys, row.owners, row.profile, row.facts, Some((row.start_floor, row.certificate_leases)))
            } else {
                let row = view::lease_source::read(native, params, state, source)?;
                (row.epoch.keys, row.owners, row.profile, row.facts, None)
            };
            if facts.role_assignment!=assignment||facts.role_epoch!=generation||key_id(&workers[seat])!=self.terms.worker {
                return Err(bad("lease source role or original key differs"));
            }
            if key_id(&owners[seat])!=self.terms.owner{return Err(bad("lease policy cannot use another owner's Bond"));}
            let lease = if let Some((floor, prior)) = certified_scope {
                // The selected tip only gates admission. It must never move
                // a signed range once the certificate fixes its start.
                let Some(lease) = self.terms.from_certified_source(&profile, &facts, floor)? else { return Ok(()) };
                if prior.iter().any(|active| lease.conflicts(active)) { return Ok(()) }
                lease
            } else {
                let prior = if self.terms.version == CycleLeaseV1::RESIDENT && assignment != self.terms.initial_assignment {
                    state.fast_cycle_leases()?
                } else {
                    Vec::new()
                };
                let Some(scope) = successor_scope(&self.terms, assignment, generation, prior.iter().map(|r| &r.lease)) else {
                    return Ok(());
                };
                let Some(lease) = scope.from_source(&profile, &facts)? else { return Ok(()) };
                if prior.iter().any(|r| r.lease.conflicts(&lease)) { return Ok(()) }
                lease
            };
            if daa >= lease.original_service_until_exclusive_daa { return Ok(()); }
            let attempt=Attempt{lease,seat:seat as u8};self.terms.check_attempt(&attempt)?;
            result=Some((attempt,Context{daa,clock,owners,workers}));Ok(())
        })?;
        Ok(result)
    }
    // A retained attempt is only a lookup key. draft_native authenticates
    // the generation, source, fees and local seat again on every selection.
    pub(super) fn collector(&self, assignment: Hash64) -> Option<&Attempt> {
        self.attempts.iter().find(|a| a.lease.role_assignment == assignment && a.seat == 0)
    }

    pub(super) fn live_collector(
        &mut self, native: &dyn ConsensusApi, params: &Params, tip: Hash64, epoch: u64,
    ) -> io::Result<Option<(Attempt, Context)>> {
        if !self.attempts.iter().any(|a| a.seat == 0) {
            return Ok(None);
        }
        if self.terms.version == CycleLeaseV1::CERTIFIED_SUCCESSOR {
            return self.draft_native(native, params, tip, epoch, certified::Request::Collect);
        }
        view::current(native, tip, epoch)?;
        let mut called = false;
        let mut retained = None;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if called { return Err(bad("lease collector callback repeated")); }
            called = true;
            if state.last_point().is_none_or(|p| p.block != tip) { return Err(io::ErrorKind::WouldBlock.into()); }
            let Some(active) = CommonVssEpoch::from_state(state)? else { return Ok(()) };
            let Some(attempt) = self.collector(active.assignment) else { return Ok(()) };
            let lease = &attempt.lease;
            if state.fast_cycle_lease(lease.id())?.is_some() { return Ok(()) }
            if lease.version == CycleLeaseV1::RESIDENT {
                // This check only defers publication. A different parent may
                // make the original attempt eligible, so leave it intact.
                if state.fast_cycle_leases()?.iter().any(|r| r.lease.conflicts(lease)) {
                    return Ok(());
                }
                let profile = params.palw_fast_final600.filter(|p| p.id() == lease.profile)
                    .ok_or_else(|| bad("retained cycle lease profile differs"))?;
                let clock = kaspa_consensus_core::palw_state_v2::fast_jobs::inclusion_clock(params, native, state, &profile)?;
                if !within_preparation(lease, profile.cycle_start(lease.first_sequence).map_err(bad)?, clock.0)? {
                    return Ok(());
                }
            }
            retained = Some(attempt.clone());
            Ok(())
        })?;
        view::current(native, tip, epoch)?;
        if !called { return Err(io::ErrorKind::WouldBlock.into()); }
        let Some(attempt) = retained else { return Ok(None) };
        let Some((actual, context)) = self.draft_native(native, params, tip, epoch, certified::Request::Collect)? else { return Ok(None) };
        if actual != attempt { return Err(bad("retained lease changed on the selected native lineage")); }
        self.terms.time(context.daa, false)?;
        Ok(Some((attempt, context)))
    }
    pub(super) fn exchange_blocked(
        &self, native: &dyn ConsensusApi, params: &Params, tip: Hash64, epoch: u64, candidate: &CycleLeaseV1,
    ) -> io::Result<bool> {
        let mut found = None;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if found.is_some() { return Err(bad("lease exchange callback repeated")); }
            if state.last_point().is_none_or(|p| p.block != tip) { return Err(io::ErrorKind::WouldBlock.into()); }
            if candidate.version == CycleLeaseV1::CERTIFIED_SUCCESSOR {
                let profile = params.palw_fast_final600.filter(|p| p.id() == candidate.profile)
                    .ok_or_else(|| bad("certified lease profile differs"))?;
                let clock = kaspa_consensus_core::palw_state_v2::fast_jobs::inclusion_clock(params, native, state, &profile)?;
                if !within_preparation(candidate, profile.cycle_start(candidate.first_sequence).map_err(bad)?, clock.0)? {
                    found = Some(true);
                    return Ok(());
                }
            }
            found = Some((candidate.resident() && state.fast_cycle_lease(candidate.id())?.is_some())
                || state.fast_cycle_leases()?.iter().any(|r| blocks_exchange(candidate, &r.lease)));
            Ok(())
        })?;
        view::current(native, tip, epoch)?;
        found.ok_or_else(|| io::ErrorKind::WouldBlock.into())
    }
}
