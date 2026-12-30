//! Finite three-owner job supply inside the ordinary resident holder.
//! Every new trial pins a native economics snapshot before any offer signature.
use super::*;
use super::clock::IntakeClock;
use super::super::funding::{JobFunding, job_resources as resources};
mod signing;
mod ordered;
mod template;
mod models;
mod measurement;
mod dispatch;
mod progress;
mod ancestry;
mod budget;
mod follow_on;
mod delivery;
use dispatch::{pending_pass, rotate};
use misaka_palw_remote::tb1_exposure::resident_authority::{
    authority_id, JobTemplateV1 as Template, SignedJobTemplateV1 as SignedTemplate, ResidentJobTrialV1 as Trial,
    JOB_DOMAINS_V1, JOB_DOMAINS_V2, JOB_ID_DOMAIN_V1, JOB_ID_DOMAIN_V2,
};
use template::{TemplateV2,LocalTemplateV2};
use kaspa_consensus_core::{
    palw_fast_final600::{
        PREPARED_CYCLES_AHEAD,
        offer::{self, JobOfferV1, OriginalFeeV1, StaticJobV1},
    },
    palw_state_v2::PalwChainStateV2,
    palw_tb1::common_role::handover::generation::key_intake,
    tx::TransactionOutpoint,
};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature;
use std::collections::BTreeSet;

const MAX_TEMPLATE_BYTES: usize = 1 << 20;
const MAX_TRIALS: usize = 131072;

#[derive(Clone, BorshSerialize)]
pub(in crate::palw_tb1_holder::successor_exchange) struct JobPacket {
    pub action: Hash64,
    pub template: Hash64,
    pub ordinal: u64,
    pub offer: JobOfferV1,
    pub payload: Vec<u8>,
}
pub(super) struct JobSource {
    terms: Template,
    minimal: Option<TemplateV2>,
    order: Option<ordered::Order>,
    network: Hash64,
    profile: kaspa_consensus_core::palw_fast_final600::FastFinalProfileV1,
    id: Hash64,
    keys: [MLDSA87KeyPair; 3],
    trials: BTreeMap<u64, Trial>,
    pending: BTreeSet<u64>,
    progress: progress::Progress,
    reporter: budget::Reporter,
    reserved_reward: u64,
    reserved_original_fees: u64,
    reserved_review_fees: u64,
}

trait LocalTemplate { fn validate(&self,params:&Params,authority:&authority::Authority)->io::Result<usize>; }
impl LocalTemplate for Template {
    fn validate(&self, params: &Params, authority: &authority::Authority) -> io::Result<usize> {
        let profile = params.palw_fast_final600.ok_or_else(|| bad("job template has no configured profile"))?;
        let count = self
            .end_sequence_exclusive
            .checked_sub(self.first_sequence)
            .and_then(|n| n.checked_mul(self.jobs_per_cycle))
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| bad("job template extent overflow"))?;
        if self.version != 1
            || self.genesis != params.genesis.hash
            || self.worker_policy != authority.id()
            || self.profile != profile.id()
            || self.lease == Hash64::default()
            || self.first_sequence < authority.terms.first_sequence
            || self.end_sequence_exclusive > authority.terms.end_sequence_exclusive
            || self.jobs_per_cycle == 0
            || self.jobs_per_cycle > profile.max_jobs_per_cycle
            || count == 0
            || count > MAX_TRIALS
            || count != self.original_fee_inputs.len()
            || self.not_before_daa < authority.terms.not_before_daa
            || self.not_before_daa >= self.expires_daa
            || self.expires_daa > authority.terms.expires_daa
            || self.maximum_total_reward_sompi == 0
            || self.maximum_total_original_fees_sompi == 0
            || self.w_job_max == 0
            || !profile.permits_job_class(self.job.class_id)
            || self.job.gc2.resource_envelope != profile.capacity_commitment
            || self.original_fee.maximum_fee == 0
        {
            return Err(bad("invalid finite three-owner job template"));
        }
        let mut sources = BTreeSet::new();
        for point in &self.original_fee_inputs {
            if point.transaction_id == Hash64::default()
                || *point == self.job.quote.funding_bond.0
                || !sources.insert((point.transaction_id, point.index))
            {
                return Err(bad("job template repeats or borrows protected Original funding"));
            }
        }
        Ok(count)
    }
}

// Funding preflight and the signing worker must select the same single template version.
fn read_template(root: &Path) -> io::Result<Option<(SignedTemplate, bool)>> {
    let old = bounded_packet(&root.join("resident-job-template-v1.borsh"), MAX_TEMPLATE_BYTES)?;
    let new = bounded_packet(&root.join("resident-job-template-v2.borsh"), MAX_TEMPLATE_BYTES)?;
    match (old, new) {
        (None, None) => Ok(None),
        (Some(raw), None) => Ok(Some((borsh::from_slice(&raw)?, false))),
        (None, Some(raw)) => Ok(Some((borsh::from_slice(&raw)?, true))),
        (Some(_), Some(_)) => Err(bad("choose one exact resident Job template authority")),
    }
}

// Inventory may exclude inputs from ordinary fees before publication.
// The last flag is checked after full verification, before granting a Job.
fn read_inventory(root: &Path, params: &Params) -> io::Result<Option<(SignedTemplate, bool, bool)>> {
    if let Some((signed, minimal)) = read_template(root)? {
        return Ok(Some((signed, minimal, false)));
    }
    if root.join("resident-job-order-v1.json").try_exists()?
        && crate::palw_tb1_holder::direct_pending::job_publication_pending(root, params)?
    {
        let signed = ordered::Order::unpublished(root)?.ok_or_else(|| bad("interrupted Job publication lost its order"))?;
        return Ok(Some((signed, true, true)));
    }
    ordered::Order::require_absent(root)?;
    Ok(None)
}

pub(super) fn planned_sources(root:&Path,params:&Params)->io::Result<Vec<TransactionOutpoint>> {
    let mut out=misaka_palw_remote::tb1_exposure::minimal_producer::template::protected_sources(root)?;
    if let Some((signed, minimal, _)) = read_inventory(root, params)? {
        let terms:Template=if minimal {
            let t=signed.minimal()?;out.extend(t.review_fee_inputs);out.push(t.review.miner_bond.0);t.base
        }else{borsh::from_slice(&signed.body)?};
        out.extend(terms.original_fee_inputs);out.push(terms.job.quote.funding_bond.0);
    }
    out.sort_by_key(|p| (p.transaction_id, p.index));out.dedup();Ok(out)
}

pub(super) fn signatures_for_reserved(authority:&authority::Authority,template:Hash64,ordinal:u64,sequence:u64,
    message:&[u8],domains:[&[u8];3],keys:&[MLDSA87KeyPair;3])->io::Result<[MLDSA87Signature;3]> {
    authority.check_job_reservation(template,ordinal,sequence,message)?;
    Ok([
        crate::gc2_bootstrap::sign_leaf(&keys[0].signing_key,message,domains[0],[0;32]).map_err(|_|bad("Job owner signature failed"))?,
        crate::gc2_bootstrap::sign_leaf(&keys[1].signing_key,message,domains[1],[0;32]).map_err(|_|bad("Job reward signature failed"))?,
        crate::gc2_bootstrap::sign_leaf(&keys[2].signing_key,message,domains[2],[0;32]).map_err(|_|bad("Job fee signature failed"))?,
    ])
}

fn trial_name(id: Hash64, ordinal: u64, suffix: &str) -> String {
    format!("resident-job-{id}-{ordinal}.{suffix}")
}
fn trial_action(template: Hash64, ordinal: u64) -> io::Result<Hash64> {
    Ok(digest(&borsh::to_vec(&(b"resident-job-trial/v1".as_slice(), template, ordinal))?))
}

fn trial_records(root: &Path, id: Hash64, ordinal: u64) -> io::Result<Option<(Vec<u8>, Option<Vec<u8>>)>> {
    let intent = bounded_packet(&root.join(trial_name(id, ordinal, "intent")), offer::MAX_BODY_BYTES + 128)?;
    let packet = bounded_packet(&root.join(trial_name(id, ordinal, "signed")), offer::MAX_PAYLOAD_BYTES)?;
    match (intent, packet) {
        (None, None) => Ok(None),
        (Some(intent), packet) => Ok(Some((intent, packet))),
        (None, Some(_)) => Err(bad("SigningStateUncertain: signed Job packet lost its original intent")),
    }
}
// The action journal stores a digest, not the frozen offer. Sync one
// unsigned scratch record before the debit so a stop between the debit
// and the no-clobber intent write cannot strand this slot. No action
// means no permission to restore or sign any scratch bytes.
fn scratch_name(template: Hash64) -> String {
    format!("resident-job-{template}.preparing")
}

fn stage_unsigned(root: &Path, template: Hash64, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    if bytes.len() > offer::MAX_BODY_BYTES + 128 {
        return Err(bad("Job trial exceeds recovery reader bound"));
    }
    let mut file = tempfile::NamedTempFile::new_in(root)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(root.join(scratch_name(template))).map_err(|e| e.error)?;
    std::fs::File::open(root)?.sync_all()
}

fn needs_intent_repair(
    opening: bool, known: bool, reserved: bool, staged: &[u8], recorded: Option<&[u8]>,
) -> io::Result<bool> {
    match recorded {
        Some(original) if !reserved || original != staged => Err(bad("SigningStateUncertain: Job recovery bytes or action differ")),
        Some(_) if !opening && !known => Err(bad("SigningStateUncertain: reopen Job source to account its reserved trial")),
        Some(_) => Ok(false),
        None if known || (reserved && !opening) => Err(bad("SigningStateUncertain: reopen Job source before replacing preparation")),
        None => Ok(reserved),
    }
}

fn checked_budget(reward: u64, fees: u64, next_reward: u64, next_fee: u64, max_reward: u64, max_fees: u64) -> io::Result<(u64, u64)> {
    let reward = reward.checked_add(next_reward).ok_or_else(|| bad("job reward budget overflow"))?;
    let fees = fees.checked_add(next_fee).ok_or_else(|| bad("Original fee budget overflow"))?;
    if reward > max_reward || fees > max_fees {
        return Err(bad("finite job template budget exhausted"));
    }
    Ok((reward, fees))
}
fn ordinal(first: u64, end: u64, slots: u64, sequence: u64, slot: u64) -> io::Result<u64> {
    if !(first..end).contains(&sequence) || slots == 0 || slot >= slots {
        return Err(bad("trial leaves its explicit finite cycle slots"));
    }
    sequence
        .checked_sub(first)
        .and_then(|n| n.checked_mul(slots))
        .and_then(|n| n.checked_add(slot))
        .ok_or_else(|| bad("trial ordinal overflow"))
}

fn freeze_economics(offer: &mut JobOfferV1, economics: kaspa_consensus_core::palw_minimal_economics_v1::FrozenJobEconomicsV1) {
    offer.freeze_economics(economics);
}
fn check_frozen_trial(old: &Trial, next: &Trial) -> io::Result<()> {
    let before = old.offer.job.economics.ok_or_else(|| bad("retained job lost fixed economics"))?;
    let after = next.offer.job.economics.ok_or_else(|| bad("repeated job lost fixed economics"))?;
    before.check_same_trial(&after).map_err(bad)?;
    if old != next {
        return Err(bad("SigningStateUncertain: a retained trial was rebased or retargeted"));
    }
    Ok(())
}
// Use the same unique intake sequence for new and retained offers. A
// restored v3 worker must not spend its bounded pass on expired sequences.
fn intake_target(
    params: &Params,
    daa: u64,
    profile: &kaspa_consensus_core::palw_fast_final600::FastFinalProfileV1,
    clock: kaspa_consensus_core::palw_fast_final600::ConsensusTimeMs,
) -> io::Result<Option<u64>> {
    use kaspa_consensus_core::palw_fast_final600::cycle::CycleLeaseV1;
    params.resident_service_v3_active_at(daa)
        .then(|| CycleLeaseV1::intake_sequence_for(CycleLeaseV1::RESIDENT, profile, clock).map_err(bad))
        .transpose()
}

// Native project_offer binds the opening interval to the accepted Ready,
// not the candidate DAA. An out-of-range Ready cannot be repaired by
// probing another fee slot or refreshing an existing trial's economics.
fn prepared_open(
    independent: bool,
    interval: std::ops::RangeInclusive<u64>,
    ready_daa: impl FnOnce() -> io::Result<Option<u64>>,
) -> io::Result<bool> {
    Ok(!independent || ready_daa()?.is_some_and(|daa| interval.contains(&daa)))
}

// Independent intake has one global registration, even when the general
// profile capacity is larger. The native admission still rechecks both.
fn room_for_offer(independent: bool, occupied: usize, limit: usize) -> bool {
    occupied < limit && (!independent || occupied == 0)
}

// The native queue admits current through PREPARED_CYCLES_AHEAD + 1.
// Use a half-open window of original ordinals, never a count of completed
// trials: rollback may bring an earlier cycle back into the selected view.
fn selected_window(first: u64, end: u64, slots: u64, current: u64, target: Option<u64>) -> io::Result<std::ops::Range<u64>> {
    let last = current.checked_add(PREPARED_CYCLES_AHEAD + 1).ok_or_else(|| bad("job supply horizon overflow"))?;
    if first > last || current >= end { return Ok(0..0); }
    let (begin, through) = (first.max(current), last.min(end - 1));
    let (begin, through) = match target {
        Some(n) if (begin..=through).contains(&n) => (n, n),
        Some(_) => return Ok(0..0),
        None => (begin, through),
    };
    let lo = ordinal(first, end, slots, begin, 0)?;
    let hi = ordinal(first, end, slots, through, slots - 1)?;
    Ok(lo..hi.checked_add(1).ok_or_else(|| bad("Job dispatch ordinal overflow"))?)
}

// A missing UTXO must not force a complete template walk on every
// heartbeat. Each sequence keeps a local cursor across bounded passes.
fn source_slots(start: u64, count: u64) -> impl Iterator<Item = u64> {
    (start..count).chain(0..start).take(64)
}

// A competing worker may already own several adjacent fee pairs. Probe
// only a bounded prefix of the same unsigned sequence before the retry.
// This is an exclusion hint. Never select, reserve or sign from this list.
fn busy_alternatives(
    tried: u64, slots: u64, mut available: impl FnMut(u64) -> bool,
) -> io::Result<Vec<u64>> {
    let slot = tried.checked_rem(slots).ok_or_else(|| bad("empty Job slot range"))?;
    let first = tried - slot;
    let mut busy = Vec::new();
    for next in source_slots((slot + 1) % slots, slots).take(16) {
        let ordinal = first.checked_add(next).ok_or_else(|| bad("Job retry ordinal overflow"))?;
        if ordinal == tried || available(ordinal) {
            break;
        }
        busy.push(ordinal);
    }
    Ok(busy)
}

impl JobSource {
    pub(super) fn protects_source(&self, point: TransactionOutpoint) -> bool {
        self.terms.original_fee_inputs.contains(&point)
            || point == self.terms.job.quote.funding_bond.0
            || self.minimal.as_ref().is_some_and(|m| m.review_fee_inputs.contains(&point) || point == m.review.miner_bond.0)
    }
    pub(super) fn protected_sources(&self) -> Vec<TransactionOutpoint> {
        let mut out = self.terms.original_fee_inputs.clone();
        out.push(self.terms.job.quote.funding_bond.0);
        if let Some(m) = &self.minimal { out.extend(&m.review_fee_inputs); out.push(m.review.miner_bond.0); }
        out
    }
    pub(super) fn read_authority(
        root: &Path, params: &Params, authority: &authority::Authority,
    ) -> io::Result<Option<(SignedTemplate, Option<TemplateV2>, Template, usize, Hash64, Option<ordered::Order>)>> {
        let Some((signed, minimal_version, staged)) = read_inventory(root, params)? else { return Ok(None) };
        let minimal: Option<TemplateV2> = if minimal_version { Some(borsh::from_slice(&signed.body)?) } else { None };
        let terms: Template = match &minimal { Some(m) => m.base.clone(), None => borsh::from_slice(&signed.body)? };
        let count = match &minimal {
            Some(m) => m.validate(params, authority)?,
            None => {
                if params.palw_fast_final600.is_some_and(|p| p.review.is_some()) {
                    return Err(bad("legacy Job template cannot authorize minimal review or successor duties"));
                }
                terms.validate(params, authority)?
            }
        };
        if signed.keys[0] != terms.job.owner || signed.keys[2] != terms.original_fee.payer_key {
            return Err(bad("job template input or fee owner differs"));
        }
        for (index, domain) in (if minimal_version { JOB_DOMAINS_V2 } else { JOB_DOMAINS_V1 }).into_iter().enumerate() {
            kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(
                &MLDSA87VerificationKey::new(signed.keys[index]),
                &signed.body,
                domain,
                &MLDSA87Signature::new(signed.signatures[index]),
            )
            .map_err(|_| bad("invalid job template owner signature"))?;
        }
        let domain: &[u8] = if minimal_version { JOB_ID_DOMAIN_V2 } else { JOB_ID_DOMAIN_V1 };
        let id = authority_id(domain, &signed.body);
        let order = ordered::Order::read(root, params.genesis.hash, id,
            minimal.is_some() && super::has_resident_cut(params)
                && terms.end_sequence_exclusive.saturating_sub(terms.first_sequence) >= 2)?;
        if staged {
            if order.is_none() {
                return Err(bad("staged Job lost its ordered intake condition"));
            }
            // Validate all original signatures, bounds and payer, but
            // withhold the source until the final file has been published.
            crate::palw_tb1_holder::direct_pending::job_fee_seed(root, params, &signed.keys[2])?;
            return Ok(None);
        }
        Ok(Some((signed, minimal, terms, count, id, order)))
    }

    pub fn open(root: &Path, params: &Params, authority: &mut authority::Authority) -> io::Result<Option<Self>> {
        let Some((signed, minimal, terms, count, id, order)) = Self::read_authority(root, params, authority)? else { return Ok(None) };
        let mut reward = root.join("resident-job-reward-87.seed");
        let mut fee_name = "resident-job-original-fee-87.seed";
        if order.is_some() && params.is_paid_devnet() && params.palw_tb1_direct.is_some() {
            // W10 G1 funds its ordered pair from the first Genesis bond.
            // Reuse its actual custodian without copying the signing seed.
            use kaspa_consensus_core::{palw_state_v2::palw_operator_id_v2, palw_tb1::direct::Config};
            let config = Config::selected(params)?;
            let seats = config.resolve(params)?;
            if terms.job.quote.funding_bond == seats[0].bond && config.seats[0].index == 0 {
                if palw_operator_id_v2(&signed.keys[1]) != config.seats[0].owner {
                    return Err(bad("direct ordered Job reward signer differs from the registered owner"));
                }
                reward = root.join("bond-0-owner.seed");
                fee_name = crate::palw_tb1_holder::direct_pending::job_fee_seed(root, params, &signed.keys[2])?;
            }
        }
        ordered::Order::bind(root, id, order.as_ref())?;
        let keys = [
            ml_dsa_87::generate_key_pair(misaka_palw_remote::tb1_exposure::common_keys::read_operator_seed(&root.join("resident-job-input-87.seed"))?),
            ml_dsa_87::generate_key_pair(misaka_palw_remote::tb1_exposure::common_keys::read_operator_seed(&reward)?),
            ml_dsa_87::generate_key_pair(misaka_palw_remote::tb1_exposure::common_keys::read_operator_seed(&root.join(fee_name))?),
        ];
        if keys.iter().enumerate().any(|(i, key)| key.verification_key.as_slice() != signed.keys[i]) {
            return Err(bad("job template runtime signer differs from its original owner"));
        }
        let profile = params.palw_fast_final600.ok_or_else(|| bad("missing job profile"))?;
        let mut out = Self { terms, minimal, order, network: profile.network, profile, id, keys, trials: BTreeMap::new(), pending: BTreeSet::new(), progress: progress::Progress::default(), reporter: budget::Reporter::default(), reserved_reward: 0, reserved_original_fees: 0, reserved_review_fees: 0 };
        for (trial, daa) in resources::prepared(root, params.genesis.hash, authority.id(), id)? {
            out.check_trial(&trial)?;
            if !authority.has_job_action(id, trial.ordinal)? {
                let staged = bounded_packet(&root.join(scratch_name(id)), offer::MAX_BODY_BYTES + 128)?;
                if staged.as_deref() != Some(borsh::to_vec(&trial)?.as_slice())
                    || trial_records(root,id,trial.ordinal)?.is_some()
                    || !(out.terms.not_before_daa..out.terms.expires_daa).contains(&daa) {
                    return Err(bad("SigningStateUncertain: missing staged Job resource debit"));
                }
                authority.job(root, daa, id, trial.ordinal, trial.offer.cycle_sequence, &trial.offer.message()?)?;
            }
        }
        out.reconcile_preparing(root, authority, true)?;
        let mut retained_bytes = 0u64;
        for ordinal in 0..count as u64 {
            if let Some((intent, packet)) = signing::restore(root, id, ordinal)? {
                let trial: Trial = borsh::from_slice(&intent)?;
                if trial.template != id || trial.ordinal != ordinal {
                    return Err(bad("SigningStateUncertain: Job intent changes its original template or ordinal"));
                }
                authority.check_job_reservation(id,ordinal,trial.offer.cycle_sequence,&trial.offer.message()?)?;
                let packet_bytes=if let Some(packet)=packet {
                    let body=offer::decode_and_verify(&packet,&profile,|_|Some(signed.keys[1]))?;
                    if trial.offer!=body{return Err(bad("SigningStateUncertain: signed Job differs from its original intent"));}
                    packet.len()
                }else{
                    out.pending.insert(ordinal);
                    trial.offer.payload([&[0;4627];3])?.len()
                };
                retained_bytes = retained_bytes.checked_add(packet_bytes as u64).ok_or_else(|| bad("job outbox byte overflow"))?;
                if retained_bytes > authority.terms.maximum_signed_bytes {
                    return Err(bad("job outbox exceeds signed-byte authority"));
                }
                out.check_trial(&trial)?;
                out.account(&trial)?;
                out.trials.insert(ordinal, trial);
            } else if authority.has_job_action(id, ordinal)? {
                // reconcile_preparing has already promoted the only recoverable
                // scratch record. Never omit a debit from the reconstructed caps.
                return Err(bad("SigningStateUncertain: reserved Job lost its frozen intent"));
            }
        }
        out.validate_order()?;
        resources::restore(root, params.genesis.hash, authority.id(), &out.trials)?;
        // Cursors can only order work already authenticated above.
        out.progress = progress::Progress::open(root, id, count as u64, out.terms.jobs_per_cycle)?;
        Ok(Some(out))
    }
    fn reconcile_preparing(&self, root: &Path, authority: &authority::Authority, opening: bool) -> io::Result<()> {
        let Some(bytes) = bounded_packet(&root.join(scratch_name(self.id)), offer::MAX_BODY_BYTES + 128)? else {
            return Ok(());
        };
        let trial: Trial = borsh::from_slice(&bytes)?;
        if trial.template != self.id || trial.ordinal >= self.terms.original_fee_inputs.len() as u64 {
            return Err(bad("SigningStateUncertain: scratch Job leaves its template"));
        }
        let recorded = signing::restore(root, self.id, trial.ordinal)?;
        let reserved = authority.has_job_action(self.id, trial.ordinal)?;
        if reserved {
            authority.check_job_reservation(self.id, trial.ordinal, trial.offer.cycle_sequence, &trial.offer.message()?)?;
        }
        if needs_intent_repair(
            opening, self.trials.contains_key(&trial.ordinal), reserved, &bytes,
            recorded.as_ref().map(|(raw, _)| raw.as_slice()),
        )? {
            self.check_trial(&trial)?;
            retain_once(root, &trial_name(self.id, trial.ordinal, "intent"), &bytes)?;
        }
        Ok(())
    }

    // A failed append need not wait for process restart. The scratch slot
    // cannot be replaced while its shared debit has no matching local row.
    fn resume_committed(&mut self,root:&Path,params:&Params,authority:&mut authority::Authority)->io::Result<()> {
        let Some(bytes)=bounded_packet(&root.join(scratch_name(self.id)), offer::MAX_BODY_BYTES+128)? else{return Ok(())};
        let trial:Trial=borsh::from_slice(&bytes)?;
        if let Some(prior)=self.trials.get(&trial.ordinal){return check_frozen_trial(prior,&trial)}
        self.check_trial(&trial)?;
        let committed=resources::prepared(root,params.genesis.hash,authority.id(),self.id)?
            .into_iter().find(|(saved,_)|saved.ordinal==trial.ordinal);
        let Some((saved,daa))=committed else {
            if authority.has_job_action(self.id,trial.ordinal)?||root.join(resources::receipt(&trial)).try_exists()? {
                return Err(bad("lost committed Job resource row"));
            }
            return Ok(());
        };
        check_frozen_trial(&saved,&trial)?;
        if !(self.terms.not_before_daa..self.terms.expires_daa).contains(&daa) {
            return Err(bad("Job commitment is outside its original authority"));
        }
        if !authority.has_job_action(self.id,trial.ordinal)? {
            authority.job(root,daa,self.id,trial.ordinal,trial.offer.cycle_sequence,&trial.offer.message()?)?;
        }
        self.reconcile_preparing(root,authority,true)?;
        self.account(&trial)?;
        self.pending.insert(trial.ordinal);
        self.trials.insert(trial.ordinal,trial);
        Ok(())
    }

    fn projected_budget(&self, trial: &Trial) -> io::Result<(u64, u64)> {
        let reward = trial.offer.job.economics.ok_or_else(|| bad("trial has no native economics snapshot"))?.reserved_reward;
        checked_budget(
            self.reserved_reward,
            self.reserved_original_fees,
            reward,
            trial.offer.original_fee.maximum_fee,
            self.terms.maximum_total_reward_sompi,
            self.terms.maximum_total_original_fees_sompi,
        )
    }
    fn review_budget(&self, trial: &Trial) -> io::Result<u64> {
        match (&self.minimal, trial.offer.review) {
            (Some(m), Some(review)) => self.reserved_review_fees.checked_add(review.fee_maximum_sompi)
                .filter(|n| *n <= m.maximum_total_review_fees_sompi)
                .ok_or_else(|| bad("finite signed review service budget exhausted")),
            (None, None) => Ok(0),
            _ => Err(bad("retained Job changes its review funding authority")),
        }
    }
    fn account(&mut self, trial: &Trial) -> io::Result<()> {
        let budget = self.projected_budget(trial)?;
        let review = self.review_budget(trial)?;
        (self.reserved_reward, self.reserved_original_fees) = budget;
        self.reserved_review_fees = review;
        Ok(())
    }
    fn check_trial(&self, trial: &Trial) -> io::Result<()> {
        if let Some(template)=&self.minimal {template.check_trial(trial,self.network)?;}
        let sequence = self.terms.first_sequence.checked_add(trial.ordinal / self.terms.jobs_per_cycle)
            .ok_or_else(|| bad("retained trial sequence overflow"))?;
        let slot = trial.ordinal % self.terms.jobs_per_cycle;
        if trial.template != self.id || sequence >= self.terms.end_sequence_exclusive
            || trial.offer.cycle_sequence != sequence
            || self.minimal.is_none() && trial.offer.lease != self.terms.lease
            || usize::try_from(trial.ordinal).ok().is_none_or(|n| n >= self.terms.original_fee_inputs.len()) {
            return Err(bad("retained trial leaves its original finite template"));
        }
        let mut expected = self.draft(trial.offer.lease, trial.offer.source_anchor, sequence, slot, trial.ordinal)?;
        let economics = trial.offer.job.economics.ok_or_else(|| bad("retained trial lost native economics"))?;
        freeze_economics(&mut expected.offer, economics);
        if let (Some(expected), Some(actual)) = (&mut expected.offer.review, trial.offer.review) {
            expected.candidate_snapshot = actual.candidate_snapshot;
        }
        check_frozen_trial(&expected, trial)
    }
    fn draft(&self, lease: Hash64, parent: Hash64, sequence: u64, slot: u64, ordinal: u64) -> io::Result<Trial> {
        if let Some(template)=&self.minimal {return template.draft(self.network,lease,parent,sequence,slot);}
        let mut job = self.terms.job.clone();
        job.quote.quote_anchor = parent;
        let nonce = digest(&borsh::to_vec(&(b"resident-job-nonce/v1".as_slice(), self.id, sequence, slot, job.nonce))?);
        job.nonce.copy_from_slice(&nonce.as_byte_slice()[..32]);
        let mut original_fee = self.terms.original_fee.clone();
        original_fee.input = self.terms.original_fee_inputs[ordinal as usize];
        let review = self.minimal.as_ref().map(|m| {
            let mut terms = m.review;
            terms.snapshot_parent = parent;
            terms.candidate_snapshot = Hash64::default();
            terms.fee_input = m.review_fee_inputs[ordinal as usize];
            terms
        });
        Ok(Trial { template: self.id, ordinal, offer: JobOfferV1 {
            version: if review.is_some() { 2 } else { 1 }, network: self.network,
            profile: self.terms.profile, lease, source_anchor: parent, cycle_sequence: sequence,
            job, original_fee, review,
        } })
    }
    fn next_draft(
        &mut self, params: &Params, native: &dyn ConsensusApi, tip: Hash64, epoch: u64,
        admission: &mut IntakeClock, funding: Option<&JobFunding<'_>>, skip: Option<u64>,
    ) -> io::Result<Option<(Trial, Option<measurement::Probe>)>> {
        view::current(native, tip, epoch)?;
        // Keep cross-host wallet reads outside the native schedule reader.
        // Reopen the same intake view below before using any of these hints.
        let busy = match (skip, funding, &self.minimal) {
            (Some(tried), Some(payer), Some(template)) if admission.candidate_daa().is_some() => {
                busy_alternatives(tried, self.terms.jobs_per_cycle, |ordinal| {
                    let index = ordinal as usize;
                    !self.trials.contains_key(&ordinal)
                        && payer.available_fee_pair(self.terms.original_fee_inputs[index], template.review_fee_inputs[index])
                })?
            }
            _ => Vec::new(),
        };
        let mut proposal = None;
        let mut called = false;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if called { return Err(bad("job source callback repeated")); }
            called = true;
            let Some((blue, daa)) = offer_scores(admission, native, params, tip, state)? else { return Ok(()) };
            if !(self.terms.not_before_daa..self.terms.expires_daa).contains(&daa) { return Ok(()); }
            let profile = params.palw_fast_final600_at(daa).ok_or_else(|| bad("inactive job source profile"))?;
            if profile.id() != self.terms.profile { return Err(bad("job source adopted profile changed")); }
            let clock = kaspa_consensus_core::palw_state_v2::fast_jobs::inclusion_clock(params, native, state, &profile)?;
            let current = profile.cycle_at(clock).ok_or_else(|| bad("job source precedes clock origin"))?;
            let last = current.checked_add(PREPARED_CYCLES_AHEAD + 1).ok_or_else(|| bad("job supply horizon overflow"))?;
            let first = current.max(self.terms.first_sequence);
            let end = last.min(self.terms.end_sequence_exclusive - 1);
            if first > end { return Ok(()); }
            // Select before consulting Ready, inventory or retry rotation.
            let (first, end) = if let Some(n) = intake_target(params, daa, &profile, clock)? {
                if !(first..=end).contains(&n) { return Ok(()); }
                (n, n)
            } else {
                (first, end)
            };
            // While the first pair is preparing there is no spendable
            // candidate. Defer the full Bond registry read until a free
            // slot has passed Ready, intake, queue and capacity checks.
            // Never cache across a selected view or use an empty fallback.
            let mut lock_snapshot: Option<Vec<TransactionOutpoint>> = None;
            let slots = self.terms.jobs_per_cycle;
            let begin = ordinal(self.terms.first_sequence, self.terms.end_sequence_exclusive, slots, first, 0)?;
            let through = ordinal(self.terms.first_sequence, self.terms.end_sequence_exclusive, slots, end, slots - 1)?;
            let after = through.checked_add(1).ok_or_else(|| bad("Job supply ordinal overflow"))?;
            self.progress.select(begin..after, slots)?;
            // A snapshot or lease-specific hold must not monopolize every
            // heartbeat. A successful signing restores earliest-first order.
            let mut checked_model = false;
            let order = rotate(first..end + 1, first + self.progress.active().next_sequence);
            for sequence in order.into_iter().flatten() {
                // A failing lease or Ready lookup must not monopolize the
                // next pass. A v3 window remains exactly one sequence.
                self.progress.active().next_sequence = if sequence == end { 0 } else { sequence - first + 1 };
                let lease = match &self.minimal {
                    Some(m) => m.selected_lease(state, sequence)?,
                    None => state.fast_cycle_lease(self.terms.lease)?,
                };
                let Some(lease) = lease else { continue; };
                if lease.closed() || !params.admits_new_cycle_version(lease.lease.version, daa)
                    || lease.profile != profile || !lease.lease.admits_sequence(sequence)
                    || !state.fast_job_window(&lease,sequence,clock,blue,daa)?
                    || state.fast_cycle_queue(lease.id(), sequence)?.is_some() { continue; }
                let job = &self.terms.job;
                if !prepared_open(lease.lease.independent(), job.earliest_open_daa..=job.latest_open_daa, || {
                    Ok(state.fast_vss_ready(lease.id(), sequence)?.map(|ready| ready.accepted.daa_score))
                })? { continue; }
                if !self.order_permits(state, &lease, sequence, None)? { continue; }
                let collected = state.fast_cycle_collected_offers(lease.id(), sequence)?;
                if (lease.lease.independent() && !collected.is_empty()) || collected.len() as u64 >= profile.max_jobs_per_cycle { continue; }
                // The native bound spans all leases of this profile.
                let limit = usize::try_from(profile.max_jobs_per_cycle).map_err(|_| bad("profile job bound overflow"))?;
                let occupied = state.fast_cycle_profile_occupancy(&profile, sequence, limit)?.len();
                if !room_for_offer(lease.lease.independent(), occupied, limit) { continue; }
                let index = (sequence - first) as usize;
                let start = self.progress.active().slots[index];
                let count = self.terms.jobs_per_cycle;
                for slot in source_slots(start, count) {
                    // Advance before snapshot/preflight. Temporary refusal
                    // leaves the slot unsigned and cannot monopolize retries.
                    self.progress.active().slots[index] = (slot + 1) % count;
                    let ordinal = ordinal(self.terms.first_sequence, self.terms.end_sequence_exclusive,
                        self.terms.jobs_per_cycle, sequence, slot)?;
                    if skip == Some(ordinal) || busy.contains(&ordinal) || self.trials.contains_key(&ordinal) { continue; }
                    let review = self.minimal.as_ref().map(|m| (m.review_fee_inputs[ordinal as usize], m.review.fee_maximum_sompi));
                    // A virtual-only pair cannot pass the payer's selected-input
                    // check. Skip it before spending either expensive price probe.
                    let fresh_resident = funding.is_some() && admission.candidate_daa().is_some();
                    let locked = match &lock_snapshot {
                        Some(rows) => rows,
                        None => lock_snapshot.insert(native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?),
                    };
                    let fees = job_fees_ready(
                        native, params, daa, &self.terms.original_fee.payer_key,
                        (self.terms.original_fee_inputs[ordinal as usize], self.terms.original_fee.maximum_fee),
                        review, if fresh_resident { FeeView::Both } else { FeeView::Virtual }, |p| locked.contains(&p),
                    );
                    // Only unreserved slots reach this point. The outer view
                    // guard pins tip and import epoch across the entire pass.
                    if !draft_fees_ready(fees, fresh_resident,
                        || admission.recheck(native, Some(daa)))? { continue; }
                    // Only a new, prepared trial can consume a fresh model
                    // authorization. Pending intent recovery and old signed
                    // offers retain their own immutable admission contract.
                    if !checked_model {
                        if !models::eligible(params, state, &profile, daa, &self.terms)? { return Ok(()); }
                        checked_model = true;
                    }
                    let Some(owner) = state.bond(&self.terms.job.quote.funding_bond) else {
                        // The immutable template shares this Bond across its
                        // slots. A rollback can temporarily remove it.
                        return Ok(());
                    };
                    if owner.pubkey.as_slice() != self.keys[1].verification_key.as_slice() {
                        return Err(bad("template reward owner differs from actual native Bond"));
                    }
                    let draft = self.draft(lease.id(), tip, sequence, slot, ordinal)?;
                    if !lease.review_window_possible(&draft.offer, daa)? { continue; }
                    if funding.is_some_and(|payer| payer.conflicts(&draft.offer)) { continue; }
                    let probe = fresh_resident.then(|| measurement::Probe::capture(
                        state, &draft, epoch, clock.0, lease.lease.intake_cut(&profile, sequence).ok(),
                    )).flatten();
                    proposal = Some((draft, probe));
                    return Ok(());
                }
            }
            Ok(())
        })?;
        view::current(native, tip, epoch)?;
        if !called { return Err(io::ErrorKind::WouldBlock.into()); }
        admission.recheck(native, None)?;
        Ok(proposal)
    }

    fn price_draft(
        &mut self, root: &Path, authority: &authority::Authority, params: &Params, native: &dyn ConsensusApi, tip: Hash64, epoch: u64,
        admission: IntakeClock, trial: &mut Trial,
    ) -> io::Result<Option<(u64, Vec<u8>)>> {
        // Use the same real candidate clock and native preflight as the ordinary
        // CLI. Header DAA or elapsed milliseconds are never invented candidate clocks.
        let (daa, economics) = native.palw_natural_job_economics_v1(tip, &trial.offer.job, self.terms.w_job_max)?;
        if !(self.terms.not_before_daa..self.terms.expires_daa).contains(&daa) { return Ok(None); }
        freeze_economics(&mut trial.offer, economics);
        if trial.offer.review.is_some() {
            // The snapshot reader runs native unsigned preflight too. A
            // capacity hold here has the same scope as one at final preflight.
            let (checked_daa, snapshot) = match native.palw_minimal_review_candidate_snapshot_v1(tip, &trial.offer) {
                Err(error) if capacity_hold(&error) => {
                    kaspa_core::debug!("[palw-tb1-holder] Job template={} ordinal={} waits for selected capacity at next preflight: {error}",
                        self.id, trial.ordinal);
                    return Ok(None);
                }
                result => result?,
            };
            if checked_daa != daa { return Err(io::ErrorKind::WouldBlock.into()); }
            trial.offer.review.as_mut().ok_or_else(|| bad("minimal Job lost review terms"))?.candidate_snapshot = snapshot.id();
        }
        trial.offer.validate(&params.palw_fast_final600.ok_or_else(|| bad("Job profile disappeared"))?)?;
        view::current(native, tip, epoch)?;
        if let Some(old) = self.trials.get(&trial.ordinal) { check_frozen_trial(old, trial)?; return Ok(None); }
        self.reconcile_preparing(root, authority, false)?;
        if trial_records(root, self.id, trial.ordinal)?.is_some() {
            return Err(bad("SigningStateUncertain: job trial already has an un-restored signing record"));
        }
        let message = trial.offer.message()?;
        admission.recheck(native, Some(daa))?;
        // Only the unsigned candidate may wait. Retained intents and packets
        // must still pass the original action binding and strict ledger checks.
        if !self.budget_available(trial, authority, daa, &message)? { return Ok(None); }
        self.check_trial(trial)?;
        // A v2 candidate must fit real selected Court, escrow and review
        // capacity before consuming its finite signing action.
        if !review_preflight(trial.offer.version, trial.offer.review.is_some(),
            || native.palw_fast_job_preflight_v1(tip, &trial.offer))? { return Ok(None); }
        view::current(native, tip, epoch)?;
        admission.recheck(native, Some(daa))?;
        Ok(Some((daa, message)))
    }

    pub fn supply(
        &mut self, root: &Path, params: &Params, authority: &mut authority::Authority,
        native: &dyn ConsensusApi, tip: Hash64, epoch: u64,
        funding: Option<&mut JobFunding<'_>>, protected: &[TransactionOutpoint],
    ) -> io::Result<Option<u64>> {
        let result = self.supply_once(root, params, authority, native, tip, epoch, funding, protected);
        self.progress.finish(root, self.id, result)
    }

    fn supply_once(
        &mut self, root: &Path, params: &Params, authority: &mut authority::Authority,
        native: &dyn ConsensusApi, tip: Hash64, epoch: u64,
        mut funding: Option<&mut JobFunding<'_>>, protected: &[TransactionOutpoint],
    ) -> io::Result<Option<u64>> {
        view::current(native, tip, epoch)?;
        let mut admission = IntakeClock::read(native, tip, super::uses_intake_clock(params) && self.minimal.is_some())?;
        // Legacy supply remains parallel to succession. V3 can create a new
        // signing action only inside the payer's serialized dispatch turn.
        let resident = admission.candidate_daa().is_some_and(|daa| params.resident_service_v3_active_at(daa));
        if resident != funding.is_some() { return Ok(None); }
        self.resume_committed(root,params,authority)?;
        // One extra unsigned probe, only within the same intake clock. Never
        // retry a different slot after staging bytes or debiting an action.
        let mut skipped = None;
        let mut observation;
        let (trial, daa, budget, review_budget, message, attempt) = loop {
            let Some((mut candidate, probe)) = self.next_draft(params, native, tip, epoch, &mut admission, funding.as_deref(), skipped)?
                else { return Ok(None) };
            observation = probe;
            // A selected coin can still be held in another worker's journal.
            // Avoid pricing a blocked unsigned slot. The ordinary quote and
            // atomic acquire below remain mandatory even after a free read.
            let available = match (funding.as_deref(), candidate.offer.review) {
                (Some(payer), Some(review)) if resident => {
                    payer.available_fee_pair(candidate.offer.original_fee.input, review.fee_input)
                }
                _ => true,
            };
            if available && let Some((daa, message)) = self.price_draft(root, authority, params, native, tip, epoch, admission, &mut candidate)? {
                let budget = self.projected_budget(&candidate)?;
                let review_budget = self.review_budget(&candidate)?;
                let quoted = match funding.as_deref_mut() {
                    Some(payer) => payer.quote(root, native, tip, epoch, admission.candidate_daa(),
                        authority.id(), trial_action(self.id, candidate.ordinal)?, true, &candidate.offer,
                        |p| protected.contains(&p) || self.protects_source(p))?,
                    None => true,
                };
                // Prepare the optional projection before checking the single shared
                // delivery inventory. An unknown projection cannot veto this Job.
                let mut forecast = funding.as_deref().filter(|_| quoted).map(|payer| {
                    self.forecast(params, native, &candidate, authority, daa, &message, payer, protected)
                });
                let plan = forecast.as_mut().and_then(|result| result.as_mut().ok());
                if quoted && (!resident || delivery::ready(root, self, &candidate, daa, plan)) {
                    if let Some(payer) = &funding { payer.recheck(native, &candidate.offer)?; }
                    match resources::acquire(root, params, native, tip, epoch, authority.id(), &candidate, funding.as_deref(), daa) {
                        Ok(attempt) => {
                            match forecast {
                                Some(Ok(plan)) => plan.report(root, native, &candidate, &attempt, funding.as_deref().and_then(|p|p.demand)),
                                Some(Err(e)) => kaspa_core::warn!(
                                    "[palw-tb1-holder] Job {} later funding unknown, terminalFundingProven=false: {e}",
                                    candidate.offer.id()
                                ),
                                None => (),
                            }
                            break (candidate, daa, budget, review_budget, message, attempt);
                        }
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                            kaspa_core::debug!("[palw-tb1-holder] Job {} waits for resource refresh: {e}",candidate.offer.id());
                        }
                        Err(e) => return Err(e),
                    }
                }
                if let Some(p) = observation {
                    p.report(&candidate, Some(if quoted { "resourceOrDeliveryWait" } else { "carrierQuoteWait" }));
                }
            } else if let Some(p) = observation {
                p.report(&candidate, Some(if available { "pricingOrAdmissionWait" } else { "feePairHeldOrUnavailable" }));
            }
            // A priced draft that lost the last shared slot cannot lend
            // its payer or input to the signed lane later in this turn.
            if let Some(payer) = funding.as_deref_mut() { payer.discard_quote(); }
            // An unpriced carrier and a native capacity hold share the same
            // single extra probe. Neither can create a second signing turn.
            view::current(native, tip, epoch)?;
            admission.recheck(native, None)?;
            if skipped.is_some() || (resident && self.terms.jobs_per_cycle == 1) { return Ok(None); }
            skipped = Some(candidate.ordinal);
        };
        let frozen = borsh::to_vec(&trial)?;
        stage_unsigned(root, self.id, &frozen)?;
        view::current(native, tip, epoch)?;
        admission.recheck(native, Some(daa))?;
        signing::prepare(root,self.id,trial.ordinal,&frozen)?;
        attempt.commit(root, params, native, funding.as_deref_mut())?;
        authority.job(root, daa, self.id, trial.ordinal, trial.offer.cycle_sequence, &message)?;
        retain_once(root, &trial_name(self.id, trial.ordinal, "intent"), &frozen)?;
        // The native source and exact action are already frozen. Once intent is
        // durable a moving selected tip must never create a different message.
        self.reserved_reward = budget.0;
        self.reserved_original_fees = budget.1;
        self.reserved_review_fees = review_budget;
        self.pending.insert(trial.ordinal);
        self.trials.insert(trial.ordinal, trial.clone());
        self.sign_retained(root, authority, &trial, || {
            resources::recheck(root, params, native, tip, epoch, authority.id(), &trial)?;
            if let Some(payer) = &funding { payer.recheck(native, &trial.offer)?; }
            view::current(native, tip, epoch)?;
            admission.recheck(native, Some(daa))
        })?;
        if let Some(p) = observation {
            p.report(&trial, None);
        }
        self.pending.remove(&trial.ordinal);
        self.progress.active().next_sequence = 0;
        Ok(Some(trial.ordinal))
    }
    fn dispatch_window(&self, native: &dyn ConsensusApi, params: &Params, tip: Hash64, epoch: u64)
        -> io::Result<std::ops::Range<u64>> {
        view::current(native, tip, epoch)?;
        let mut admission = IntakeClock::read(native, tip, super::uses_intake_clock(params) && self.minimal.is_some())?;
        let mut window = None;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if window.is_some() { return Err(bad("repeated Job dispatch callback")); }
            // The hold covers every fresh offer. Do not reopen dozens of
            // frozen intents and packets while the selected window is closed.
            let Some((_, daa)) = offer_scores(&mut admission, native, params, tip, state)? else {
                window = Some(0..0);
                return Ok(());
            };
            let Some(profile) = params.palw_fast_final600_at(daa).filter(|p| p.id() == self.terms.profile) else {
                window = Some(0..0);
                return Ok(());
            };
            let clock = kaspa_consensus_core::palw_state_v2::fast_jobs::inclusion_clock(params, native, state, &profile)?;
            let current = profile.cycle_at(clock).ok_or_else(|| bad("job dispatch precedes clock origin"))?;
            window = Some(selected_window(self.terms.first_sequence, self.terms.end_sequence_exclusive,
                self.terms.jobs_per_cycle, current, intake_target(params, daa, &profile, clock)?)?);
            Ok(())
        })?;
        view::current(native, tip, epoch)?;
        admission.recheck(native, None)?;
        window.ok_or_else(|| io::ErrorKind::WouldBlock.into())
    }

    fn complete_pending(&mut self,root:&Path,authority:&authority::Authority,params:&Params,
        native:&dyn ConsensusApi,tip:Hash64,epoch:u64,window:std::ops::Range<u64>,
        funding: &mut JobFunding<'_>, protected: &[TransactionOutpoint])->io::Result<Option<u64>> {
        for ordinal in pending_pass(&self.pending, window, self.progress.active().pending) {
            self.progress.active().pending = ordinal + 1;
            if !signing::can_resume(root,self.id,ordinal)? { continue; }
            let trial=self.trials.get(&ordinal).ok_or_else(||bad("pending Job lost its original intent"))?;
            authority.check_job_reservation(self.id,ordinal,trial.offer.cycle_sequence,&trial.offer.message()?)?;
            authority.check_dispatch(native.get_virtual_daa_score())?;
            view::current(native,tip,epoch)?;
            if funding.conflicts(&trial.offer) { continue; }
            let Some(admission) = selected_offer_ready(native, params, tip, epoch, &trial.offer, OfferProof::Pending(self, ordinal))? else { continue };
            // Only the outer carrier is quoted again. Never change the frozen
            // economics, owner action or signed terms on crash recovery.
            if !funding.quote(root, native, tip, epoch, admission.candidate_daa(),
                authority.id(), trial_action(self.id, ordinal)?, false, &trial.offer,
                |p| protected.contains(&p) || self.protects_source(p))? { continue; }
            self.sign_retained(root, authority, trial, || {
                resources::recheck(root, params, native, tip, epoch, authority.id(), trial)?;
                funding.recheck(native, &trial.offer)?;
                if let Some(daa) = admission.candidate_daa() {
                    authority.check_dispatch(daa)?;
                }
                view::current(native, tip, epoch)?;
                admission.recheck(native, None)
            })?;
            self.pending.remove(&ordinal);
            return Ok(Some(ordinal));
        }
        Ok(None)
    }
    pub(super) fn fundable(
        &mut self,
        root: &Path,
        authority: &mut authority::Authority,
        native: &dyn ConsensusApi,
        params: &Params,
        tip: Hash64,
        epoch: u64,
        funding: &mut JobFunding<'_>, protected: &[TransactionOutpoint], allow_new: bool,
    ) -> io::Result<Option<JobPacket>> {
        let result = self.fundable_once(root, authority, native, params, tip, epoch, funding, protected, allow_new);
        self.progress.finish(root, self.id, result)
    }

    fn fundable_once(
        &mut self,
        root: &Path,
        authority: &mut authority::Authority,
        native: &dyn ConsensusApi,
        params: &Params,
        tip: Hash64,
        epoch: u64,
        funding: &mut JobFunding<'_>, protected: &[TransactionOutpoint], allow_new: bool,
    ) -> io::Result<Option<JobPacket>> {
        self.resume_committed(root,params,authority)?;
        let allow_supply = allow_new && params.palw_resident_service_v3.is_some();
        let mut fresh_tried = false;
        if !self.trials.is_empty() {
            let window = self.dispatch_window(native, params, tip, epoch)?;
            if window.is_empty() { return Ok(None); }
            // Advance the hint even on a transient failed probe. An error
            // still aborts this pass; the next one reads a new dispatch window.
            self.progress.select(window.clone(), self.terms.jobs_per_cycle)?;
            // A signed but unaccepted packet may stay selectable forever
            // (e.g. a lost response or a depleted send allowance). Rotate
            // before its next retry without changing any frozen ordinal.
            let compete = allow_supply && window.end - window.start > 1 && self.trials.range(window.clone()).next().is_some();
            fresh_tried = self.progress.take_fresh(compete);
            if fresh_tried && let Some(ordinal) = self.supply_once(
                root, params, authority, native, tip, epoch, Some(&mut *funding), protected,
            )? {
                return self.read_signed(root, native, params, tip, epoch, ordinal);
            }
            let mut next = self.progress.active().lane;
            let result = dispatch::retained(&mut next, allow_new, |lane| match lane {
                dispatch::Lane::Pending => {
                    let Some(ordinal) = self.complete_pending(
                        root, authority, params, native, tip, epoch, window.clone(), funding, protected,
                    )? else { return Ok(None) };
                    // A signature was completed. Do not reuse its fee quote
                    // or create another intent if readiness has since changed.
                    self.read_signed(root, native, params, tip, epoch, ordinal).map(Some)
                }
                dispatch::Lane::Signed => {
                    let order = rotate(window.clone(), self.progress.active().signed);
                    for (&ordinal, trial) in order.into_iter().flat_map(|range| self.trials.range(range)).take(64) {
                        self.progress.active().signed = ordinal + 1;
                        if self.pending.contains(&ordinal) || funding.conflicts(&trial.offer) { continue; }
                        if let Some(packet) = self.read_signed(root, native, params, tip, epoch, ordinal)? {
                            if funding.conflicts(&packet.offer) { continue; }
                            // An already submitted carrier can remain absent
                            // from one ledger while its Job is still open.
                            // Do not let it repeatedly win this pass and
                            // then fail at the payer ahead of all new work.
                            if !funding.retained_carrier_available(native, tip, epoch, authority.id(), &packet,
                                |p| protected.contains(&p) || self.protects_source(p))? { continue; }
                            return Ok(Some(Some(packet)));
                        }
                    }
                    Ok(None)
                }
            });
            // Do not write alternating hints forever when only signed work
            // remains. An actual pending intent still gets its own turn.
            if self.pending.range(window).next().is_some() {
                self.progress.active().lane = next;
            }
            self.progress.after_retained(compete, fresh_tried, &result);
            if let Some(packet) = result? { return Ok(packet); }
        }
        if !allow_supply || fresh_tried { return Ok(None); }
        let Some(ordinal) = self.supply_once(root, params, authority, native, tip, epoch, Some(funding), protected)?
            else { return Ok(None) };
        self.read_signed(root, native, params, tip, epoch, ordinal)
    }

}

/// Read live eligibility for the exact retained proposal. Expiry or a target
/// generation change never rewrites its old signed economics.
pub(in crate::palw_tb1_holder::successor_exchange) fn ready(
    native: &dyn ConsensusApi,
    params: &Params,
    tip: Hash64,
    epoch: u64,
    packet: &JobPacket,
) -> io::Result<bool> {
    Ok(selected_offer_ready(native, params, tip, epoch, &packet.offer, OfferProof::Signed(packet, None))?.is_some())
}

fn capacity_hold(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::WouldBlock
        && error.get_ref().is_some_and(|cause| cause.is::<kaspa_consensus_core::palw_state_v2::fast_jobs::ClaimCapacityHold>())
}

// The v2-only minimal-review preflight cannot protect legacy offers. Use
// the common selected guard for both, and leave v2's full native preflight
// in place. Activation in a child cannot protect an earlier election.
fn offer_scores(
    admission: &mut IntakeClock, native: &dyn ConsensusApi, params: &Params, tip: Hash64, state: &PalwChainStateV2,
) -> io::Result<Option<(u64, u64)>> {
    let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
    // A child can activate protected KEY intake before the selected
    // parent. The callback resolves actual eligibility at the child DAA.
    if params.palw_tb1_generation.is_some_and(|rules| rules.protected_key_intake)
        && !key_intake_open(admission, native, tip, (point.block, point.blue_score, point.daa_score),
            |daa| key_intake::protected_at(params, state, native, daa))? {
        return Ok(None);
    }
    // A legacy offer can cross the activation boundary in its child.
    // Query the real candidate even when key protection was off at parent.
    if params.palw_tb1_generation.is_some_and(|rules| rules.shared_job_capacity) {
        if admission.candidate_daa().is_none() {
            *admission = IntakeClock::read(native, tip, true)?;
        }
        let scores = admission.scores(point.block, point.blue_score, point.daa_score)?;
        let hold = state.fast_job_shared_capacity_hold(params, scores.1)?;
        admission.recheck(native, Some(scores.1))?;
        if let Some(reason) = hold {
            kaspa_core::debug!("[palw-tb1-holder] Job intake waits for selected shared capacity at next preflight: {reason}");
            return Ok(None);
        }
        return Ok(Some(scores));
    }
    admission.scores(point.block, point.blue_score, point.daa_score).map(Some)
}

// Retain the real child clock for every subsequent pre-sign check, even
// on paths that historically needed only a selected parent.
fn key_intake_open(
    admission: &mut IntakeClock, native: &dyn ConsensusApi, tip: Hash64, parent: (Hash64, u64, u64),
    selected_hold: impl FnOnce(u64) -> io::Result<Option<key_intake::Hold>>,
) -> io::Result<bool> {
    if admission.candidate_daa().is_none() {
        *admission = IntakeClock::read(native, tip, true)?;
    }
    let (_, daa) = admission.scores(parent.0, parent.1, parent.2)?;
    let open = selected_hold(daa)?.is_none();
    admission.recheck(native, Some(daa))?;
    Ok(open)
}

// The native minimal-review preflight explicitly rejects v1. Its absence
// from a legacy offer must not prevent recovery under the original contract.
fn review_preflight(version: u16, review: bool, check: impl FnOnce() -> io::Result<bool>) -> io::Result<bool> {
    match (version, review) {
        (1, false) => Ok(true),
        (2, true) => match check() {
            Err(error) if capacity_hold(&error) => {
                kaspa_core::debug!("[palw-tb1-holder] Job review waits for selected capacity at next preflight: {error}");
                // No local refund, intent removal or replacement. The next
                // bounded pass reads capacity from the selected ledger again.
                Ok(false)
            }
            other => other,
        },
        _ => Err(bad("Job review does not match the original offer version")),
    }
}

fn distinct_fee_sources<T: Eq + Copy>(
    original: (T, u64), review: Option<(T, u64)>, usable: impl Fn(T, u64) -> io::Result<bool>,
) -> io::Result<bool> {
    if !usable(original.0, original.1)? { return Ok(false); }
    let Some((point, cap)) = review else { return Ok(true) };
    // minimal_review_fee::prepare_reserve requires positive payer change.
    let Some(minimum) = cap.checked_add(1) else { return Ok(false) };
    Ok(point != original.0 && usable(point, minimum)?)
}

// Use the authenticated admission DAA and the checked virtual UTXO view.
// Never project a future reward or treat an unavailable view as an absent coin.
fn draft_fees_ready(
    result: io::Result<bool>, resident: bool, current_child: impl FnOnce() -> io::Result<()>,
) -> io::Result<bool> {
    match result {
        Err(error) if resident && error.kind() == io::ErrorKind::WouldBlock => {
            current_child()?;
            Ok(false)
        }
        other => other,
    }
}

// Both is only a filter on fresh unsigned drafts. Retained offers
// keep their strict four-input read and original error handling.
#[derive(Clone, Copy)]
enum FeeView {
    Virtual,
    Both,
}

fn job_fees_ready(
    native: &dyn ConsensusApi, params: &Params, daa: u64, payer_key: &[u8; 2592],
    original: (TransactionOutpoint, u64), review: Option<(TransactionOutpoint, u64)>,
    view: FeeView, locked: impl Fn(TransactionOutpoint) -> bool,
) -> io::Result<bool> {
    let payer = kaspa_hashes::blake2b_512_address_payload(payer_key);
    distinct_fee_sources(original, review, |point, minimum| {
        if locked(point) { return Ok(false); }
        let Some(coin) = native.get_checked_virtual_utxo_entry_v1(point)? else { return Ok(false) };
        if coin.amount < minimum
            || kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&coin.script_public_key) != Some(payer)
            || (coin.is_coinbase && !kaspa_consensus_core::dns_finality::coinbase_spend_settled(
                coin.block_daa_score, daa, params.coinbase_spend_maturity(), None,
            ))
        {
            return Ok(false);
        }
        Ok(match view {
            FeeView::Virtual => true,
            FeeView::Both => native.get_checked_selected_utxo_entry_v1(point)? == Some(coin),
        })
    })
}

#[derive(Clone, Copy)]
enum OfferProof<'a> {
    Pending(&'a JobSource, u64),
    Signed(&'a JobPacket, Option<&'a JobSource>),
}

// A retained intent only freezes the bytes and consumes the local budget.
// Completing a V3 offer needs the same finite template, signer and certified
// lease as a new trial. The separate worker drain policy cannot extend the
// owner's signing grant.
fn pending_authorized(
    daa: u64, window: std::ops::Range<u64>, owner: &[u8], signer: &[u8], lease: Hash64,
    selected: impl FnOnce() -> io::Result<Option<Hash64>>,
) -> io::Result<bool> {
    Ok(window.contains(&daa) && owner == signer && selected()? == Some(lease))
}

// V3 leases can remain live for publication after a handover. A signature
// on an unaccepted offer does not give the previous committee new intake.
// V4 has its own certificate and handover checks in fast_job_window and
// native preflight. Neither path here is used to resume accepted duties.
fn signed_intake_current(
    version: u16,
    original: (Hash64, u64, [Hash64; 4]),
    selected: impl FnOnce() -> io::Result<Option<(Hash64, u64, [Hash64; 4])>>,
) -> io::Result<bool> {
    use kaspa_consensus_core::palw_fast_final600::cycle::CycleLeaseV1;
    Ok(version != CycleLeaseV1::RESIDENT || selected()? == Some(original))
}

// Signed packets enter here before and during funding. The
// unsigned path only checks a retained intent before the original signatures.
fn selected_offer_ready(
    native: &dyn ConsensusApi,
    params: &Params,
    tip: Hash64,
    epoch: u64,
    body: &JobOfferV1,
    proof: OfferProof<'_>,
) -> io::Result<Option<IntakeClock>> {
    view::current(native, tip, epoch)?;
    let mut admission = IntakeClock::read(native, tip, super::uses_intake_clock(params) && body.version == 2)?;
    let mut registration = None;
    let mut result = false;
    let mut called = false;
    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
        if called {
            return Err(bad("job funding callback repeated"));
        }
        called = true;
        let Some((blue, daa)) = offer_scores(&mut admission, native, params, tip, state)? else { return Ok(()) };
        let Some(profile) = params.palw_fast_final600_at(daa) else { return Ok(()) };
        if profile.id() != body.profile { return Ok(()); }
        if let Some(row) = state.fast_cycle_offer(body.id())? {
            registration = measurement::Registration::read(state, tip, body, &row);
            return Ok(());
        }
        let Some(lease) = state.fast_cycle_lease(body.lease)? else { return Ok(()) };
        let clock = kaspa_consensus_core::palw_state_v2::fast_jobs::inclusion_clock(params, native, state, &profile)?;
        if lease.closed()
            || !params.admits_new_cycle_version(lease.lease.version, daa)
            || !lease.lease.admits_sequence(body.cycle_sequence)
            || !lease.review_window_possible(body, daa)?
            || lease.profile != profile
            || !state.fast_job_window(&lease,body.cycle_sequence,clock,blue,daa)?
            || state.fast_cycle_queue(body.lease, body.cycle_sequence)?.is_some()
        {
            return Ok(());
        }
        let grant = &lease.lease;
        if !prepared_open(grant.independent(), body.job.earliest_open_daa..=body.job.latest_open_daa, || {
            Ok(state.fast_vss_ready(body.lease, body.cycle_sequence)?.map(|ready| ready.accepted.daa_score))
        })? { return Ok(()); }
        let retained = match proof {
            OfferProof::Pending(source, ordinal) => Some((source, ordinal)),
            OfferProof::Signed(packet, source) => source.map(|s| (s, packet.ordinal)),
        };
        if let Some((source, ordinal)) = retained {
            if !source.order_permits(state, &lease, body.cycle_sequence, Some(ordinal))? { return Ok(()); }
        }
        if matches!(proof, OfferProof::Signed(..)) && !signed_intake_current(
            grant.version, (grant.role_assignment, grant.role_epoch, grant.operational_keys), || {
                use kaspa_consensus_core::{
                    palw_fast_final600::permit::owner_key_commitment,
                    palw_tb1::vss_public::successor_ready::CommonVssEpoch,
                };
                let Some(active) = CommonVssEpoch::from_state(state)? else { return Ok(None) };
                if active.authority_id.is_none() || active.authority_id != state.tb1_cohort_authority(active.assignment)? {
                    return Ok(None);
                }
                let keys = std::array::from_fn(|seat| owner_key_commitment(&active.keys[seat]));
                Ok(Some((active.assignment, active.epoch_number, keys)))
            },
        )? { return Ok(()); }
        // Both retained lanes use the original lease version. A local
        // history gap cannot free its slot or rewrite the signed source.
        if !ancestry::selected(native, lease.lease.version, body.source_anchor, tip)? {
            if lease.lease.resident() {
                // Do not isolate a change to the shared candidate as an
                // offer-local wait. The import and tip are rechecked below.
                admission.recheck(native, None)?;
            }
            return Ok(());
        }
        // A sibling lease can fill this cycle after the intent was retained.
        // Re-read the selected profile index before native preflight.
        let limit = usize::try_from(profile.max_jobs_per_cycle).map_err(|_| bad("profile job bound overflow"))?;
        let occupied = state.fast_cycle_profile_occupancy(&profile, body.cycle_sequence, limit)?.len();
        if !room_for_offer(lease.lease.independent(), occupied, limit) {
            return Ok(());
        }
        // A sibling may consume one fee input, remove the reward bond,
        // or roll a coinbase back below maturity. Leave the intent intact
        // and let independent offers use the rest of this bounded pass.
        let Some(bond) = state.bond(&body.job.quote.funding_bond) else { return Ok(()) };
        if native.get_checked_virtual_utxo_entry_v1(body.job.quote.funding_bond.0)?.is_none_or(|coin| coin.amount < bond.collateral) {
            return Ok(());
        }
        // Owner signature verification resolves this bond in the selected
        // state. A reorg that removes it must defer only this offer.
        match proof {
            OfferProof::Signed(packet, _) => {
                let decoded = offer::decode_and_verify(
                    &packet.payload, &profile, |bond| state.bond(bond)?.pubkey.as_slice().try_into().ok(),
                )?;
                if &decoded != body || trial_action(packet.template, packet.ordinal)? != packet.action {
                    return Err(bad("job funding packet changes its retained trial"));
                }
            }
            OfferProof::Pending(source, _) => {
                let signer = source.keys[1].verification_key.as_slice();
                if params.resident_service_v3_active_at(daa) {
                    let template = source.minimal.as_ref().ok_or_else(|| bad("resident Job lacks its original template"))?;
                    if !pending_authorized(
                        daa, template.base.not_before_daa..template.base.expires_daa, &bond.pubkey, signer, body.lease,
                        || Ok(template.selected_lease(state, body.cycle_sequence)?.map(|row| row.id())),
                    )? { return Ok(()); }
                } else if bond.pubkey.as_slice() != signer {
                    // Older durable reservations retain their own drain rules.
                    return Ok(());
                }
                body.validate(&profile)?;
            }
        }
        body.job.economics.ok_or_else(|| bad("signed job lost fixed economics"))?;
        let locked = native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?;
        if !job_fees_ready(
            native, params, daa, &body.original_fee.payer_key,
            (body.original_fee.input, body.original_fee.maximum_fee),
            body.review.map(|r| (r.fee_input, r.fee_maximum_sompi)), FeeView::Virtual, |p| locked.contains(&p),
        )? { return Ok(()); }
        result = true;
        Ok(())
    })?;
    view::current(native, tip, epoch)?;
    if !called {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    if let Some(j) = registration { j.report(body, tip, epoch); }
    if !result { return Ok(None); }
    let resident = admission.candidate_daa().is_some_and(|daa| params.resident_service_v3_active_at(daa));
    if resident && !JobFunding::selected_inputs(native, body)? { return Ok(None); }
    let checked = review_preflight(body.version, body.review.is_some(), || native.palw_fast_job_preflight_v1(tip, body));
    let checked = ancestry::retained_preflight(checked, resident, || {
        // A checked link need not imply that the historical post-state
        // has been restored. Probe outside the borrowed parent callback.
        ancestry::source_available(body.source_anchor, tip, || {
            view::current(native, tip, epoch)?;
            admission.recheck(native, None)
        }, |visit| {
            native.palw_tb1_read_schedule_state(tip, body.source_anchor, &mut |state| {
                visit(state.last_point().map(|point| point.block))
            })
        })
    })?;
    view::current(native, tip, epoch)?;
    admission.recheck(native, None)?;
    Ok(checked.then_some(admission))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recovery_only_promotes_one_reserved_job_before_rebuilding_accounting() {
        let frozen = b"frozen";
        assert!(!needs_intent_repair(true, false, false, frozen, None).unwrap());
        assert!(needs_intent_repair(true, false, true, frozen, None).unwrap());
        assert!(!needs_intent_repair(true, false, true, frozen, Some(frozen)).unwrap());
        assert!(!needs_intent_repair(false, true, true, frozen, Some(frozen)).unwrap());
        assert!(needs_intent_repair(true, false, true, frozen, Some(b"requoted")).is_err());
        assert!(needs_intent_repair(true, false, false, frozen, Some(frozen)).is_err());
        assert!(needs_intent_repair(false, false, true, frozen, None).is_err());
        assert!(needs_intent_repair(false, true, true, frozen, None).is_err());
    }

    #[test]
    fn unsigned_stage_is_bounded_and_never_counts_as_a_signing_intent() {
        let dir = tempfile::tempdir().unwrap();
        let id = Hash64::from_u64_word(7);
        stage_unsigned(dir.path(), id, &[1, 2, 3]).unwrap();
        assert!(trial_records(dir.path(), id, 0).unwrap().is_none());
        assert!(stage_unsigned(dir.path(), id, &vec![0; offer::MAX_BODY_BYTES + 129]).is_err());
        assert_eq!(std::fs::read(dir.path().join(scratch_name(id))).unwrap(), vec![1, 2, 3]);
    }

    #[test]
    fn sparse_source_pass_is_bounded_and_revisits_a_blocked_slot() {
        let mut seen = BTreeSet::new();
        let mut start = 0;
        for _ in 0..3 {
            let slots = source_slots(start, 131).collect::<Vec<_>>();
            assert_eq!(slots.len(), 64);
            start = (slots.last().unwrap() + 1) % 131;
            seen.extend(slots);
        }
        assert_eq!(seen.len(), 131);
        assert_eq!(source_slots(2, 3).collect::<Vec<_>>(), vec![2, 0, 1]);
        assert_eq!(source_slots(0, 1).collect::<Vec<_>>(), vec![0]);
    }

    #[test]
    fn only_unsigned_resident_drafts_skip_a_pending_fee_on_the_same_child() {
        let pending = || Err(io::ErrorKind::WouldBlock.into());
        let mut inspected = Vec::new();
        for slot in source_slots(0, 3) {
            inspected.push(slot);
            let fees = if slot == 0 { pending() } else { Ok(true) };
            if draft_fees_ready(fees, true, || Ok(())).unwrap() { break; }
        }
        assert_eq!(inspected, [0, 1]);
        assert_eq!(draft_fees_ready(pending(), false, || panic!()).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(draft_fees_ready(pending(), true, || Err(io::ErrorKind::WouldBlock.into()))
            .unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(draft_fees_ready(Err(io::ErrorKind::InvalidData.into()), true, || panic!())
            .unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn selected_job_window_rechecks_both_fee_maturities_after_rollback() {
        use kaspa_consensus_core::{network::{NetworkId, NetworkType}, tx::UtxoEntry};
        struct Coins([UtxoEntry; 2]);
        impl ConsensusApi for Coins {
            fn get_checked_virtual_utxo_entry_v1(&self, point: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
                if point.index > 1 { return Err(io::ErrorKind::WouldBlock.into()); }
                Ok(self.0.get(point.index as usize).cloned())
            }
        }
        let key = [7; 2592];
        let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(
            &kaspa_hashes::blake2b_512_address_payload(&key).as_bytes(),
        );
        let params = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
        let at = 50 + params.coinbase_spend_maturity();
        let [a, b] = [0, 1].map(|index| TransactionOutpoint::new(Hash64::from_u64_word(1), index));
        for reward in [0, 1] {
            let coins = Coins([0, 1].map(|i| UtxoEntry::new(11, script.clone(), 50, i == reward)));
            let ready = |daa| job_fees_ready(&coins, &params, daa, &key, (a, 10), Some((b, 10)), FeeView::Virtual, |_| false).unwrap();
            assert!(ready(at));
            assert!(!ready(at - 1));
            assert!(ready(at));
            assert!(!job_fees_ready(&coins, &params, at, &key, (a, 10), Some((b, 10)), FeeView::Virtual, |p| p == b).unwrap());
            let stale = TransactionOutpoint::new(a.transaction_id, 2);
            assert_eq!(job_fees_ready(&coins, &params, at, &key, (a, 10), Some((stale, 10)), FeeView::Virtual, |_| false)
                .unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
    }

    #[test]
    fn fresh_job_retry_skips_shared_holds_without_changing_sequence_or_reusing_a_trial() {
        assert_eq!(busy_alternatives(8, 5, |n| n == 6).unwrap(), vec![9, 5]);
        assert_eq!(busy_alternatives(8, 5, |_| false).unwrap(), vec![9, 5, 6, 7]);
        assert!(busy_alternatives(8, 5, |_| true).unwrap().is_empty());
        assert!(busy_alternatives(1, 1, |_| unreachable!()).unwrap().is_empty());
        assert!(busy_alternatives(1, 0, |_| unreachable!()).is_err());
        assert!(busy_alternatives(u64::MAX, 3, |_| false).is_err());
        let busy = busy_alternatives(127, 128, |_| false).unwrap();
        assert_eq!(busy, (0..16).collect::<Vec<_>>());
        let next = source_slots(0, 128).find(|n| !busy.contains(n));
        assert_eq!(next, Some(16));
    }

    #[test]
    fn virtual_only_fee_pairs_do_not_consume_the_unsigned_price_probes() {
        use kaspa_consensus_core::{network::{NetworkId, NetworkType}, tx::UtxoEntry};
        struct Coins(UtxoEntry);
        impl ConsensusApi for Coins {
            fn get_checked_virtual_utxo_entry_v1(&self, _: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
                Ok(Some(self.0.clone()))
            }
            fn get_checked_selected_utxo_entry_v1(&self, point: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
                match point.index {
                    0 => Ok(None),
                    3 => {
                        let mut different = self.0.clone();
                        different.amount += 1;
                        Ok(Some(different))
                    }
                    4 => Err(io::ErrorKind::WouldBlock.into()),
                    8 => Err(io::ErrorKind::InvalidData.into()),
                    _ => Ok(Some(self.0.clone())),
                }
            }
        }
        let key = [9; 2592];
        let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(
            &kaspa_hashes::blake2b_512_address_payload(&key).as_bytes(),
        );
        let coins = Coins(UtxoEntry::new(11, script, 50, false));
        let params = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
        let pair = |slot: u64, view| {
            let point = |offset| TransactionOutpoint::new(Hash64::from_u64_word(1), (slot * 2) as u32 + offset);
            job_fees_ready(&coins, &params, 60, &key, (point(0), 10), Some((point(1), 10)), view, |_| false)
        };
        let mut priced = Vec::new();
        for slot in source_slots(0, 4) {
            if draft_fees_ready(pair(slot, FeeView::Both), true, || Ok(())).unwrap() {
                priced.push(slot);
            }
        }
        assert_eq!(priced, [3]);
        assert!(pair(0, FeeView::Virtual).unwrap());
        assert!(pair(1, FeeView::Virtual).unwrap());
        let changed = || Err(io::ErrorKind::WouldBlock.into());
        assert_eq!(draft_fees_ready(pair(2, FeeView::Both), true, changed).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(draft_fees_ready(pair(4, FeeView::Both), true, || panic!()).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn missing_or_overlapping_service_funds_do_not_block_independent_jobs() {
        let usable = |id: usize, min| Ok([0u64, 10, 6][id] >= min);
        assert!(!distinct_fee_sources((0, 1), Some((1, 4)), usable).unwrap());
        assert!(!distinct_fee_sources((1, 4), Some((1, 4)), usable).unwrap());
        assert!(!distinct_fee_sources((1, 4), Some((2, 7)), usable).unwrap());
        assert!(!distinct_fee_sources((1, 10), Some((2, 6)), usable).unwrap());
        assert!(!distinct_fee_sources((1, 10), Some((2, u64::MAX)), usable).unwrap());
        assert!(distinct_fee_sources((1, 10), Some((2, 5)), usable).unwrap());
        assert!(distinct_fee_sources((2, 6), None, usable).unwrap());
    }

    #[test]
    fn key_protection_follows_child_activation_and_reorg_across_a_blue_jump() {
        struct Child(u64, u64);
        impl ConsensusApi for Child {
            fn palw_producer_read_generation_v1(&self) -> Option<u64> { Some(self.1) }
            fn palw_tb1_candidate_clock(&self, _: Hash64) -> io::Result<(u64, u64)> { Ok((190, self.0)) }
        }
        let tip = Hash64::from_u64_word(42);
        let parent = (tip, 100, 20);
        let selected = |daa| Ok((daa >= 21).then_some(key_intake::Hold {
            assignment: Hash64::from_u64_word(9), edge: 3, pending: 1,
        }));
        let mut clock = IntakeClock::legacy(tip);
        assert!(key_intake_open(&mut clock, &Child(20, 2), tip, parent, selected).unwrap());
        assert!(key_intake_open(&mut clock, &Child(21, 3), tip, parent, selected).is_err());
        for (daa, generation, expected) in [(21, 4, false), (25, 6, false), (20, 8, true)] {
            let mut current = IntakeClock::legacy(tip);
            assert_eq!(key_intake_open(&mut current, &Child(daa, generation), tip, parent, selected).unwrap(), expected);
        }
    }

    #[test]
    fn elected_key_hold_retries_legacy_intake_only_on_a_fresh_child_view() {
        struct Ledger(Hash64, u64, u64);
        impl ConsensusApi for Ledger {
            fn palw_producer_read_generation_v1(&self) -> Option<u64> { Some(self.2) }
            fn palw_tb1_candidate_clock(&self, tip: Hash64) -> io::Result<(u64, u64)> {
                if self.0 != tip { return Err(io::ErrorKind::WouldBlock.into()); }
                Ok((150, self.1))
            }
        }
        let tip = Hash64::from_u64_word(11);
        let parent = (tip, 100, 20);
        let ledger = Ledger(tip, 21, 4);
        let mut clock = IntakeClock::legacy(tip);
        let hold = key_intake::Hold { assignment: Hash64::from_u64_word(7), edge: 4, pending: 1 };
        assert!(!key_intake_open(&mut clock, &ledger, tip, parent, |daa| {
            assert_eq!(daa, 21);
            Ok(Some(hold))
        }).unwrap());
        // Neither a DAA change nor a replacement at the same scores can
        // reuse an earlier clock within one bounded supply pass.
        for next in [Ledger(tip, 22, 4), Ledger(tip, 21, 5)] {
            assert_eq!(key_intake_open(&mut clock, &next, tip, parent, |_| Ok(None)).unwrap_err().kind(),
                io::ErrorKind::WouldBlock);
        }
        let mut refreshed = IntakeClock::legacy(tip);
        assert!(key_intake_open(&mut refreshed, &Ledger(tip, 22, 5), tip, parent, |_| Ok(None)).unwrap());
        assert!(key_intake_open(&mut refreshed, &Ledger(tip, 22, 5), tip, parent,
            |_| Err(io::Error::other("missing selected history"))).is_err());
        assert!(key_intake_open(&mut refreshed, &ledger, tip, (Hash64::default(), 100, 20),
            |_| panic!("wrong parent")).is_err());
    }

    #[test]
    fn minimal_job_elected_keys_wait_is_typed_at_snapshot_and_final_review() {
        use kaspa_consensus_core::palw_state_v2::fast_jobs::ClaimCapacityHold;
        let hold = ClaimCapacityHold::ElectedKeys { assignment: Hash64::from_u64_word(7), edge: 5, pending: 4 };
        assert!(capacity_hold(&hold.into_error()));
        assert!(!review_preflight(2, true, || Err(hold.into_error())).unwrap());
        assert!(!capacity_hold(&io::Error::new(io::ErrorKind::InvalidData, hold)));
        assert!(review_preflight(2, true, || Ok(true)).unwrap());
    }

    #[test]
    fn capacity_wait_defers_only_typed_holds_and_retries_after_release() {
        use kaspa_consensus_core::palw_state_v2::fast_jobs::ClaimCapacityHold;
        let hold = ClaimCapacityHold::Count { used: 2, limit: 2 };
        assert!(!review_preflight(2, true, || Err(hold.into_error())).unwrap());
        assert!(review_preflight(2, true, || Err(io::Error::new(io::ErrorKind::WouldBlock, hold.to_string()))).is_err());
        assert!(review_preflight(2, true, || Err(io::Error::new(io::ErrorKind::InvalidData, hold))).is_err());
        assert!(review_preflight(2, true, || Ok(true)).unwrap());
    }

    #[test]
    fn independent_open_uses_the_original_ready_inclusive_bounds() {
        for (daa, eligible) in [(None, false), (Some(99), false), (Some(100), true), (Some(120), true), (Some(121), false)] {
            assert_eq!(prepared_open(true, 100..=120, || Ok(daa)).unwrap(), eligible);
        }
        assert!(prepared_open(true, 115..=115, || Ok(Some(115))).unwrap());
        assert!(prepared_open(false, 100..=120, || panic!("legacy Job needs no Ready")).unwrap());
        assert_eq!(prepared_open(true, 100..=120, || Err(io::ErrorKind::WouldBlock.into())).unwrap_err().kind(),
            io::ErrorKind::WouldBlock);
    }

    #[test]
    fn signed_unaccepted_resident_trial_waits_through_handover_and_reopens_only_on_exact_rollback() {
        use kaspa_consensus_core::palw_fast_final600::cycle::CycleLeaseV1;
        let h = Hash64::from_u64_word;
        let keys = [h(1), h(2), h(3), h(4)];
        let trial = (h(10), 7, keys);
        let current = |selected| signed_intake_current(CycleLeaseV1::RESIDENT, trial, || Ok(selected)).unwrap();
        assert!(current(Some(trial)));
        assert!(!current(None));
        assert!(!current(Some((h(11), 7, keys))));
        assert!(!current(Some((h(10), 8, keys))));
        let mut replacement = keys;
        replacement.swap(0, 1);
        assert!(!current(Some((h(10), 7, replacement))));
        assert!(current(Some(trial)));
        assert_eq!(signed_intake_current(CycleLeaseV1::RESIDENT, trial, || Err(io::ErrorKind::InvalidData.into()))
            .unwrap_err().kind(), io::ErrorKind::InvalidData);
        for version in [1, CycleLeaseV1::INDEPENDENT, CycleLeaseV1::CERTIFIED_SUCCESSOR] {
            assert!(signed_intake_current(version, trial, || panic!("other versions keep their native checks")).unwrap());
        }
    }

    #[test]
    fn unsigned_retry_requires_original_template_window_owner_and_certified_lease() {
        let lease = Hash64::from_u64_word(17);
        let allowed = |daa, signer: &[u8], selected| {
            pending_authorized(daa, 100..120, b"reward", signer, lease, || Ok(selected)).unwrap()
        };
        assert!(!allowed(99, b"reward", Some(lease)));
        assert!(allowed(100, b"reward", Some(lease)));
        assert!(!allowed(120, b"reward", Some(lease)));
        assert!(!allowed(119, b"other", Some(lease)));
        assert!(!allowed(119, b"reward", None));
        assert!(!allowed(119, b"reward", Some(Hash64::from_u64_word(18))));
        assert!(allowed(119, b"reward", Some(lease)));
        assert_eq!(pending_authorized(119, 100..120, b"a", b"a", lease, || Err(io::ErrorKind::WouldBlock.into()))
            .unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    fn pending_job_preflight_preserves_the_original_review_contract() {
        assert!(review_preflight(1, false, || panic!("v1 has no review")).unwrap());
        assert!(!review_preflight(2, true, || Ok(false)).unwrap());
        assert!(review_preflight(2, true, || Err(io::ErrorKind::WouldBlock.into())).is_err());
        assert!(review_preflight(2, true, || Ok(true)).unwrap());
        for (version, review) in [(1, true), (2, false), (3, false), (3, true)] {
            assert!(review_preflight(version, review, || Ok(true)).is_err());
        }
    }

    #[test]
    fn completing_a_pending_job_does_not_skip_the_next_retained_intent() {
        let mut pending = BTreeSet::from([2, 8, 21, 31]);
        assert_eq!(pending_pass(&pending, 0..32, 0), [2, 8, 21, 31]);
        pending.remove(&2);
        assert_eq!(pending_pass(&pending, 0..32, 3), [8, 21, 31]);
        pending.insert(1);
        assert_eq!(pending_pass(&pending, 0..32, 9), [21, 31, 1, 8]);
        assert!(pending_pass(&pending, 0..0, 99).is_empty());
    }

    #[test]
    fn selected_job_window_skips_history_and_reopens_on_rollback() {
        let pending: BTreeSet<_> = (0..1024).collect();
        let live = selected_window(10, 266, 4, 250, None).unwrap();
        assert_eq!(live, 960..976);
        assert_eq!(pending_pass(&pending, live.clone(), 0), (960..968).collect::<Vec<_>>());
        assert_eq!(pending_pass(&pending, live, 972), [972, 973, 974, 975, 960, 961, 962, 963]);
        assert_eq!(selected_window(10, 266, 4, 265, None).unwrap(), 1020..1024);
        assert!(selected_window(10, 266, 4, 266, None).unwrap().is_empty());
        assert!(selected_window(10, 266, 4, 6, None).unwrap().is_empty());
        let prior = selected_window(10, 266, 4, 7, None).unwrap();
        assert_eq!(pending_pass(&pending, prior, 972), [0, 1, 2, 3]);
        assert_eq!(pending.len(), 1024);
    }

    #[test]
    fn resident_recovery_targets_the_live_sequence_before_opening_any_packet() {
        let pending = (0..512).collect::<BTreeSet<_>>();
        let live = |target| selected_window(40, 44, 128, 40, Some(target)).unwrap();
        assert_eq!(live(42), 256..384);
        assert_eq!(pending_pass(&pending, live(42), 0), (256..264).collect::<Vec<_>>());
        // A rollback reopens the original earlier ordinals, with no copy
        // or rebinding of the later intents.
        assert_eq!(pending_pass(&pending, live(41), 264), (128..136).collect::<Vec<_>>());
        assert!(live(39).is_empty());
        assert!(live(44).is_empty());
        assert!(selected_window(40, 50, 128, 40, Some(45)).unwrap().is_empty());
        assert_eq!(pending.len(), 512);
    }

    #[test]
    fn independent_offer_yields_after_a_sibling_lease_fills_the_sequence() {
        assert!(room_for_offer(true, 0, 3));
        assert!(!room_for_offer(true, 1, 3));
        assert!(room_for_offer(false, 1, 3));
        assert!(!room_for_offer(false, 3, 3));
        assert!(!room_for_offer(true, 0, 0));
    }

    #[test]
    fn blocked_cycle_yields_to_next_cycle_without_widening_authority() {
        let order = |cursor| rotate(40..43, cursor).into_iter().flatten().collect::<Vec<_>>();
        assert_eq!(order(41), [41, 42, 40]);
        assert_eq!(order(43), [40, 41, 42]);
        assert_eq!(order(37), [40, 41, 42]);
    }

    #[test]
    fn an_unaccepted_intent_still_consumes_the_finite_financial_allowance() {
        let first = checked_budget(0, 0, 60, 4, 100, 10).unwrap();
        assert_eq!(first, (60, 4));
        // No native acceptance or local timeout refunds this signed authority.
        assert!(checked_budget(first.0, first.1, 60, 4, 100, 10).is_err());
        assert!(checked_budget(first.0, first.1, 10, 7, 100, 10).is_err());
        assert!(checked_budget(u64::MAX, 0, 1, 0, u64::MAX, 1).is_err());
        assert_eq!(checked_budget(60, 4, 40, 6, 100, 10).unwrap(), (100, 10));
    }
    #[test]
    fn multiple_slots_are_explicit_and_never_alias_another_cycle() {
        assert_eq!((ordinal(10, 12, 2, 10, 0).unwrap(), ordinal(10, 12, 2, 10, 1).unwrap()), (0, 1));
        assert_eq!((ordinal(10, 12, 2, 11, 0).unwrap(), ordinal(10, 12, 2, 11, 1).unwrap()), (2, 3));
        assert!(ordinal(10, 12, 2, 12, 0).is_err());
        assert!(ordinal(10, 12, 2, 11, 2).is_err());
        assert!(ordinal(0, u64::MAX, u64::MAX, 2, 0).is_err());
    }
    #[test]
    fn an_intent_can_resume_but_a_packet_without_its_original_intent_is_rejected() {
        let id = Hash64::from_u64_word(41);
        for (intent, signed, valid) in [(false, false, true), (true, false, true), (false, true, false), (true, true, true)] {
            let directory = tempfile::tempdir().unwrap();
            if intent {
                std::fs::write(directory.path().join(trial_name(id, 1, "intent")), [1, 2, 3]).unwrap();
            }
            if signed {
                std::fs::write(directory.path().join(trial_name(id, 1, "signed")), [4, 5, 6]).unwrap();
            }
            assert_eq!(trial_records(directory.path(), id, 1).is_ok(), valid);
        }
    }
}
