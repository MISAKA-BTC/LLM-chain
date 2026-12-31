//! Finite three-owner job supply inside the ordinary resident holder.
//! Every new trial pins a native economics snapshot before any offer signature.
use super::*;
mod template;
use kaspa_consensus_core::{
    palw_fast_final600::{
        PREPARED_CYCLES_AHEAD,
        offer::{self, JobOfferV1, OriginalFeeV1, StaticJobV1},
    },
    tx::TransactionOutpoint,
};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature;
use misaka_palw_remote::tb1_exposure::resident_authority::{
    JobTemplateV1 as Template, ResidentJobTrialV1 as Trial, SignedJobTemplateV1 as SignedTemplate,
};
use std::collections::BTreeSet;
use template::{LocalTemplateV2, TemplateV2};

const INPUT_POLICY: &[u8] = b"MISAKA/resident-job-template/input/v1";
const REWARD_POLICY: &[u8] = b"MISAKA/resident-job-template/reward/v1";
const FEE_POLICY: &[u8] = b"MISAKA/resident-job-template/original-fee/v1";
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
    network: Hash64,
    profile: kaspa_consensus_core::palw_fast_final600::FastFinalProfileV1,
    id: Hash64,
    keys: [MLDSA87KeyPair; 3],
    trials: BTreeMap<u64, Trial>,
    pending: BTreeSet<u64>,
    pending_cursor: u64,
    source_cursors: BTreeMap<u64, u64>,
    retry_sequence: Option<u64>,
    reserved_reward: u64,
    reserved_original_fees: u64,
    reserved_review_fees: u64,
    cursor: u64,
}

trait LocalTemplate {
    fn validate(&self, params: &Params, authority: &authority::Authority) -> io::Result<usize>;
}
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
            || self.job.class_id != profile.job_class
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

pub(super) fn planned_sources(root: &Path) -> io::Result<Vec<TransactionOutpoint>> {
    let mut out = misaka_palw_remote::tb1_exposure::minimal_producer::template::protected_sources(root)?;
    let old = bounded_packet(&root.join("resident-job-template-v1.borsh"), MAX_TEMPLATE_BYTES)?;
    let new = bounded_packet(&root.join("resident-job-template-v2.borsh"), MAX_TEMPLATE_BYTES)?;
    if old.is_some() && new.is_some() {
        return Err(bad("choose one exact Job source authority"));
    }
    let minimal = new.is_some();
    if let Some(raw) = new.or(old) {
        let signed: SignedTemplate = borsh::from_slice(&raw)?;
        let terms: Template = if minimal {
            let t = signed.minimal()?;
            out.extend(t.review_fee_inputs);
            out.push(t.review.miner_bond.0);
            t.base
        } else {
            borsh::from_slice(&signed.body)?
        };
        out.extend(terms.original_fee_inputs);
        out.push(terms.job.quote.funding_bond.0);
    }
    out.sort_by_key(|p| (p.transaction_id, p.index));
    out.dedup();
    Ok(out)
}

pub(super) fn signatures_for_reserved(
    authority: &authority::Authority,
    template: Hash64,
    ordinal: u64,
    sequence: u64,
    message: &[u8],
    domains: [&[u8]; 3],
    keys: &[MLDSA87KeyPair; 3],
) -> io::Result<[MLDSA87Signature; 3]> {
    authority.check_job_reservation(template, ordinal, sequence, message)?;
    Ok([
        ml_dsa_87::sign(&keys[0].signing_key, message, domains[0], [0; 32]).map_err(|_| bad("Job owner signature failed"))?,
        ml_dsa_87::sign(&keys[1].signing_key, message, domains[1], [0; 32]).map_err(|_| bad("Job reward signature failed"))?,
        ml_dsa_87::sign(&keys[2].signing_key, message, domains[2], [0; 32]).map_err(|_| bad("Job fee signature failed"))?,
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

fn needs_intent_repair(opening: bool, known: bool, reserved: bool, staged: &[u8], recorded: Option<&[u8]>) -> io::Result<bool> {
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
    offer.job.economics = Some(economics);
    offer.job.target = economics.target33();
    offer.job.difficulty = economics.target_snapshot;
    offer.job.accounting = economics.id();
    offer.job.quote.limits.max_reward = economics.reserved_reward;
    if offer.version == 2 {
        offer.job.gc2.expiry_policy = kaspa_consensus_core::palw_fast_final600::registration::minimal_expiry_commitment(
            offer.profile,
            offer.job.deadline_exclusive_daa,
            &offer.job.quote,
            offer.job.court,
            offer.job.local,
            offer.job.split,
        );
    }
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
// The native queue admits current through PREPARED_CYCLES_AHEAD + 1.
// Use a half-open window of original ordinals, never a count of completed
// trials: rollback may bring an earlier cycle back into the selected view.
fn selected_window(first: u64, end: u64, slots: u64, current: u64) -> io::Result<std::ops::Range<u64>> {
    let last = current.checked_add(PREPARED_CYCLES_AHEAD + 1).ok_or_else(|| bad("job supply horizon overflow"))?;
    if first > last || current >= end {
        return Ok(0..0);
    }
    let lo = ordinal(first, end, slots, first.max(current), 0)?;
    let hi = ordinal(first, end, slots, last.min(end - 1), slots - 1)?;
    Ok(lo..hi.checked_add(1).ok_or_else(|| bad("Job dispatch ordinal overflow"))?)
}

fn rotate(window: std::ops::Range<u64>, cursor: u64) -> [std::ops::Range<u64>; 2] {
    let start = if window.contains(&cursor) { cursor } else { window.start };
    [start..window.end, window.start..start]
}

fn pending_pass(pending: &BTreeSet<u64>, window: std::ops::Range<u64>, cursor: u64) -> Vec<u64> {
    rotate(window, cursor).into_iter().flat_map(|range| pending.range(range).copied()).take(8).collect()
}

// A missing UTXO must not force a complete template walk on every
// heartbeat. Each sequence keeps a local cursor across bounded passes.
fn source_slots(start: u64, count: u64) -> impl Iterator<Item = u64> {
    (start..count).chain(0..start).take(64)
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
        if let Some(m) = &self.minimal {
            out.extend(&m.review_fee_inputs);
            out.push(m.review.miner_bond.0);
        }
        out
    }
    pub fn open(root: &Path, params: &Params, authority: &authority::Authority) -> io::Result<Option<Self>> {
        let old = bounded_packet(&root.join("resident-job-template-v1.borsh"), MAX_TEMPLATE_BYTES)?;
        let new = bounded_packet(&root.join("resident-job-template-v2.borsh"), MAX_TEMPLATE_BYTES)?;
        if old.is_some() && new.is_some() {
            return Err(bad("choose one exact resident Job template authority"));
        }
        let minimal_version = new.is_some();
        let Some(raw) = new.or(old) else {
            return Ok(None);
        };
        let signed: SignedTemplate = borsh::from_slice(&raw)?;
        let minimal: Option<TemplateV2> = if minimal_version { Some(borsh::from_slice(&signed.body)?) } else { None };
        let terms: Template = match &minimal {
            Some(m) => m.base.clone(),
            None => borsh::from_slice(&signed.body)?,
        };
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
        for (index, domain) in
            (if minimal_version { template::DOMAINS_V2 } else { [INPUT_POLICY, REWARD_POLICY, FEE_POLICY] }).into_iter().enumerate()
        {
            ml_dsa_87::portable::verify(
                &MLDSA87VerificationKey::new(signed.keys[index]),
                &signed.body,
                domain,
                &MLDSA87Signature::new(signed.signatures[index]),
            )
            .map_err(|_| bad("invalid job template owner signature"))?;
        }
        let domain: &[u8] = if minimal_version { b"MISAKA/resident-job-template/v2" } else { b"MISAKA/resident-job-template/v1" };
        let id = digest(&[domain, &signed.body].concat());
        retain_once(root, "resident-job-template-authority", id.as_byte_slice())?;
        let keys = [
            ml_dsa_87::generate_key_pair(misaka_palw_remote::tb1_exposure::common_keys::read_operator_seed(
                &root.join("resident-job-input-87.seed"),
            )?),
            ml_dsa_87::generate_key_pair(misaka_palw_remote::tb1_exposure::common_keys::read_operator_seed(
                &root.join("resident-job-reward-87.seed"),
            )?),
            ml_dsa_87::generate_key_pair(misaka_palw_remote::tb1_exposure::common_keys::read_operator_seed(
                &root.join("resident-job-original-fee-87.seed"),
            )?),
        ];
        if keys.iter().enumerate().any(|(i, key)| key.verification_key.as_slice() != signed.keys[i]) {
            return Err(bad("job template runtime signer differs from its original owner"));
        }
        let profile = params.palw_fast_final600.ok_or_else(|| bad("missing job profile"))?;
        let mut out = Self {
            terms,
            minimal,
            network: profile.network,
            profile,
            id,
            keys,
            trials: BTreeMap::new(),
            pending: BTreeSet::new(),
            pending_cursor: 0,
            source_cursors: BTreeMap::new(),
            retry_sequence: None,
            reserved_reward: 0,
            reserved_original_fees: 0,
            reserved_review_fees: 0,
            cursor: 0,
        };
        out.reconcile_preparing(root, authority, true)?;
        let mut retained_bytes = 0u64;
        for ordinal in 0..count as u64 {
            if let Some((intent, packet)) = trial_records(root, id, ordinal)? {
                let trial: Trial = borsh::from_slice(&intent)?;
                if trial.template != id || trial.ordinal != ordinal {
                    return Err(bad("SigningStateUncertain: Job intent changes its original template or ordinal"));
                }
                authority.check_job_reservation(id, ordinal, trial.offer.cycle_sequence, &trial.offer.message()?)?;
                let packet_bytes = if let Some(packet) = packet {
                    let body = offer::decode_and_verify(&packet, &profile, |_| Some(signed.keys[1]))?;
                    if trial.offer != body {
                        return Err(bad("SigningStateUncertain: signed Job differs from its original intent"));
                    }
                    packet.len()
                } else {
                    out.pending.insert(ordinal);
                    trial.offer.payload([&[0; 4627]; 3])?.len()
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
        let recorded = trial_records(root, self.id, trial.ordinal)?;
        let reserved = authority.has_job_action(self.id, trial.ordinal)?;
        if reserved {
            authority.check_job_reservation(self.id, trial.ordinal, trial.offer.cycle_sequence, &trial.offer.message()?)?;
        }
        if needs_intent_repair(
            opening,
            self.trials.contains_key(&trial.ordinal),
            reserved,
            &bytes,
            recorded.as_ref().map(|(raw, _)| raw.as_slice()),
        )? {
            self.check_trial(&trial)?;
            retain_once(root, &trial_name(self.id, trial.ordinal, "intent"), &bytes)?;
        }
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
            (Some(m), Some(review)) => self
                .reserved_review_fees
                .checked_add(review.fee_maximum_sompi)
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
        if let Some(template) = &self.minimal {
            template.check_trial(trial, self.network)?;
        }
        let sequence = self
            .terms
            .first_sequence
            .checked_add(trial.ordinal / self.terms.jobs_per_cycle)
            .ok_or_else(|| bad("retained trial sequence overflow"))?;
        let slot = trial.ordinal % self.terms.jobs_per_cycle;
        if trial.template != self.id
            || sequence >= self.terms.end_sequence_exclusive
            || trial.offer.cycle_sequence != sequence
            || self.minimal.is_none() && trial.offer.lease != self.terms.lease
            || usize::try_from(trial.ordinal).ok().is_none_or(|n| n >= self.terms.original_fee_inputs.len())
        {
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
        if let Some(template) = &self.minimal {
            return template.draft(self.network, lease, parent, sequence, slot);
        }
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
        Ok(Trial {
            template: self.id,
            ordinal,
            offer: JobOfferV1 {
                version: if review.is_some() { 2 } else { 1 },
                network: self.network,
                profile: self.terms.profile,
                lease,
                source_anchor: parent,
                cycle_sequence: sequence,
                job,
                original_fee,
                review,
            },
        })
    }
    pub fn supply(
        &mut self,
        root: &Path,
        params: &Params,
        authority: &mut authority::Authority,
        native: &dyn ConsensusApi,
        tip: Hash64,
        epoch: u64,
    ) -> io::Result<()> {
        view::current(native, tip, epoch)?;
        let mut proposal = None;
        let mut called = false;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if called {
                return Err(bad("job source callback repeated"));
            }
            called = true;
            let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
            if point.block != tip {
                return Err(bad("job source is not selected"));
            }
            if !(self.terms.not_before_daa..self.terms.expires_daa).contains(&point.daa_score) {
                return Ok(());
            }
            let profile = params.palw_fast_final600_at(point.daa_score).ok_or_else(|| bad("inactive job source profile"))?;
            if profile.id() != self.terms.profile {
                return Err(bad("job source adopted profile changed"));
            }
            let clock = kaspa_consensus_core::palw_state_v2::fast_jobs::inclusion_clock(params, native, state, &profile)?;
            let current = profile.cycle_at(clock).ok_or_else(|| bad("job source precedes clock origin"))?;
            let last = current.checked_add(PREPARED_CYCLES_AHEAD + 1).ok_or_else(|| bad("job supply horizon overflow"))?;
            let first = current.max(self.terms.first_sequence);
            let end = last.min(self.terms.end_sequence_exclusive - 1);
            if first > end {
                return Ok(());
            }
            let locked = native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?;
            self.source_cursors.retain(|sequence, _| (first..=end).contains(sequence));
            // A snapshot or lease-specific hold must not monopolize every
            // heartbeat. A successful signing restores earliest-first order.
            let order = rotate(first..end + 1, self.retry_sequence.unwrap_or(first));
            for sequence in order.into_iter().flatten() {
                let lease = match &self.minimal {
                    Some(m) => m.selected_lease(state, sequence)?,
                    None => state.fast_cycle_lease(self.terms.lease)?,
                };
                let Some(lease) = lease else {
                    continue;
                };
                if lease.closed()
                    || lease.profile != profile
                    || !lease.lease.admits_sequence(sequence)
                    || !state.fast_job_window(&lease, sequence, clock, point.blue_score, point.daa_score)?
                    || state.fast_cycle_queue(lease.id(), sequence)?.is_some()
                {
                    continue;
                }
                let collected = state.fast_cycle_collected_offers(lease.id(), sequence)?;
                if (lease.lease.independent() && !collected.is_empty()) || collected.len() as u64 >= profile.max_jobs_per_cycle {
                    continue;
                }
                // The native bound spans all leases of this profile.
                let limit = usize::try_from(profile.max_jobs_per_cycle).map_err(|_| bad("profile job bound overflow"))?;
                if state.fast_cycle_profile_occupancy(&profile, sequence, limit)?.len() >= limit {
                    continue;
                }
                let start = self.source_cursors.get(&sequence).copied().unwrap_or(0);
                let count = self.terms.jobs_per_cycle;
                for slot in source_slots(start, count) {
                    // Advance before snapshot/preflight. Temporary refusal
                    // leaves the slot unsigned and cannot monopolize retries.
                    self.source_cursors.insert(sequence, (slot + 1) % count);
                    let ordinal = ordinal(
                        self.terms.first_sequence,
                        self.terms.end_sequence_exclusive,
                        self.terms.jobs_per_cycle,
                        sequence,
                        slot,
                    )?;
                    if self.trials.contains_key(&ordinal) {
                        continue;
                    }
                    let review = self.minimal.as_ref().map(|m| (m.review_fee_inputs[ordinal as usize], m.review.fee_maximum_sompi));
                    if !job_fees_ready(
                        native,
                        params,
                        point.daa_score,
                        &self.terms.original_fee.payer_key,
                        (self.terms.original_fee_inputs[ordinal as usize], self.terms.original_fee.maximum_fee),
                        review,
                        |p| locked.contains(&p),
                    ) {
                        continue;
                    }
                    let owner = state.bond(&self.terms.job.quote.funding_bond).ok_or_else(|| bad("template reward Bond absent"))?;
                    if owner.pubkey.as_slice() != self.keys[1].verification_key.as_slice() {
                        return Err(bad("template reward owner differs from actual native Bond"));
                    }
                    let draft = self.draft(lease.id(), tip, sequence, slot, ordinal)?;
                    if !lease.review_window_possible(&draft.offer, point.daa_score)? {
                        continue;
                    }
                    self.retry_sequence = Some(sequence + 1);
                    proposal = Some(draft);
                    return Ok(());
                }
            }
            Ok(())
        })?;
        view::current(native, tip, epoch)?;
        if !called {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let Some(mut trial) = proposal else {
            return Ok(());
        };
        // Use the same real candidate clock and native preflight as the ordinary
        // CLI. Header DAA or elapsed milliseconds are never invented candidate clocks.
        let (daa, economics) = native.palw_natural_job_economics_v1(tip, &trial.offer.job, self.terms.w_job_max)?;
        if !(self.terms.not_before_daa..self.terms.expires_daa).contains(&daa) {
            return Ok(());
        }
        freeze_economics(&mut trial.offer, economics);
        if trial.offer.review.is_some() {
            let (checked_daa, snapshot) = native.palw_minimal_review_candidate_snapshot_v1(tip, &trial.offer)?;
            if checked_daa != daa {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            trial.offer.review.as_mut().ok_or_else(|| bad("minimal Job lost review terms"))?.candidate_snapshot = snapshot.id();
        }
        trial.offer.validate(&params.palw_fast_final600.ok_or_else(|| bad("Job profile disappeared"))?)?;
        view::current(native, tip, epoch)?;
        if let Some(old) = self.trials.get(&trial.ordinal) {
            return check_frozen_trial(old, &trial);
        }
        self.check_trial(&trial)?;
        let budget = self.projected_budget(&trial)?;
        let review_budget = self.review_budget(&trial)?;
        let message = trial.offer.message()?;
        // A v2 candidate must fit real selected Court, escrow and review
        // capacity before consuming its finite signing action.
        if !review_preflight(trial.offer.version, trial.offer.review.is_some(), || {
            native.palw_fast_job_preflight_v1(tip, &trial.offer)
        })? {
            return Ok(());
        }
        view::current(native, tip, epoch)?;
        self.reconcile_preparing(root, authority, false)?;
        if authority.has_job_action(self.id, trial.ordinal)? || trial_records(root, self.id, trial.ordinal)?.is_some() {
            return Err(bad("SigningStateUncertain: job trial already has an un-restored signing record"));
        }
        let frozen = borsh::to_vec(&trial)?;
        stage_unsigned(root, self.id, &frozen)?;
        view::current(native, tip, epoch)?;
        authority.job(root, daa, self.id, trial.ordinal, trial.offer.cycle_sequence, &message)?;
        retain_once(root, &trial_name(self.id, trial.ordinal, "intent"), &frozen)?;
        // The native source and exact action are already frozen. Once intent is
        // durable a moving selected tip must never create a different message.
        self.reserved_reward = budget.0;
        self.reserved_original_fees = budget.1;
        self.reserved_review_fees = review_budget;
        self.pending.insert(trial.ordinal);
        self.trials.insert(trial.ordinal, trial.clone());
        self.sign_retained(root, authority, &trial)?;
        self.pending.remove(&trial.ordinal);
        self.retry_sequence = None;
        Ok(())
    }
    fn sign_retained(&self, root: &Path, authority: &authority::Authority, trial: &Trial) -> io::Result<()> {
        self.check_trial(trial)?;
        let message = trial.offer.message()?;
        authority.check_job_reservation(self.id, trial.ordinal, trial.offer.cycle_sequence, &message)?;
        let Some((intent, packet)) = trial_records(root, self.id, trial.ordinal)? else {
            return Err(bad("SigningStateUncertain: retained Job intent disappeared"));
        };
        let saved: Trial = borsh::from_slice(&intent)?;
        check_frozen_trial(&saved, trial)?;
        if let Some(packet) = packet {
            let reward: [u8; 2592] = self.keys[1].verification_key.as_slice().try_into().map_err(bad)?;
            if offer::decode_and_verify(&packet, &self.profile, |_| Some(reward))? != trial.offer {
                return Err(bad("SigningStateUncertain: saved Job packet changes its exact intent"));
            }
            return Ok(());
        }
        let domains = trial.offer.signature_domains()?;
        let signatures =
            signatures_for_reserved(authority, self.id, trial.ordinal, trial.offer.cycle_sequence, &message, domains, &self.keys)?;
        let payload = trial.offer.payload([signatures[0].as_ref(), signatures[1].as_ref(), signatures[2].as_ref()])?;
        retain_once(root, &trial_name(self.id, trial.ordinal, "signed"), &payload)?;
        Ok(())
    }
    fn dispatch_window(
        &self,
        native: &dyn ConsensusApi,
        params: &Params,
        tip: Hash64,
        epoch: u64,
    ) -> io::Result<std::ops::Range<u64>> {
        view::current(native, tip, epoch)?;
        let mut window = None;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if window.is_some() {
                return Err(bad("repeated Job dispatch callback"));
            }
            let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
            if point.block != tip {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            let Some(profile) = params.palw_fast_final600_at(point.daa_score).filter(|p| p.id() == self.terms.profile) else {
                window = Some(0..0);
                return Ok(());
            };
            let clock = kaspa_consensus_core::palw_state_v2::fast_jobs::inclusion_clock(params, native, state, &profile)?;
            let current = profile.cycle_at(clock).ok_or_else(|| bad("job dispatch precedes clock origin"))?;
            window = Some(selected_window(
                self.terms.first_sequence,
                self.terms.end_sequence_exclusive,
                self.terms.jobs_per_cycle,
                current,
            )?);
            Ok(())
        })?;
        view::current(native, tip, epoch)?;
        window.ok_or_else(|| io::ErrorKind::WouldBlock.into())
    }

    fn complete_pending(
        &mut self,
        root: &Path,
        authority: &authority::Authority,
        params: &Params,
        native: &dyn ConsensusApi,
        tip: Hash64,
        epoch: u64,
        window: std::ops::Range<u64>,
    ) -> io::Result<()> {
        for ordinal in pending_pass(&self.pending, window, self.pending_cursor) {
            self.pending_cursor = ordinal + 1;
            let trial = self.trials.get(&ordinal).ok_or_else(|| bad("pending Job lost its original intent"))?;
            authority.check_job_reservation(self.id, ordinal, trial.offer.cycle_sequence, &trial.offer.message()?)?;
            authority.check_dispatch(native.get_virtual_daa_score())?;
            view::current(native, tip, epoch)?;
            if !selected_offer_ready(native, params, tip, epoch, &trial.offer, None)? {
                continue;
            }
            // No proposal, repricing or new budget reservation occurs here.
            self.sign_retained(root, authority, trial)?;
            self.pending.remove(&ordinal);
            return Ok(());
        }
        Ok(())
    }
    pub(super) fn fundable(
        &mut self,
        root: &Path,
        authority: &authority::Authority,
        native: &dyn ConsensusApi,
        params: &Params,
        tip: Hash64,
        epoch: u64,
    ) -> io::Result<Option<JobPacket>> {
        if self.trials.is_empty() {
            return Ok(None);
        }
        let window = self.dispatch_window(native, params, tip, epoch)?;
        if window.is_empty() {
            return Ok(None);
        }
        self.complete_pending(root, authority, params, native, tip, epoch, window.clone())?;
        // Re-read packet and verify the original signature, branch, fees
        // and capacity for each candidate. The window only limits disk I/O.
        let order = rotate(window, self.cursor);
        for (&ordinal, trial) in order.into_iter().flat_map(|range| self.trials.range(range)).take(64) {
            self.cursor = ordinal + 1;
            if self.pending.contains(&ordinal) {
                continue;
            }
            let payload = bounded_packet(&root.join(trial_name(self.id, ordinal, "signed")), offer::MAX_PAYLOAD_BYTES)?
                .ok_or_else(|| bad("SigningStateUncertain: resident job lost its signed packet"))?;
            let packet =
                JobPacket { action: trial_action(self.id, ordinal)?, template: self.id, ordinal, offer: trial.offer.clone(), payload };
            if ready(native, params, tip, epoch, &packet)? {
                return Ok(Some(packet));
            }
        }
        Ok(None)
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
    selected_offer_ready(native, params, tip, epoch, &packet.offer, Some(packet))
}

// The native minimal-review preflight explicitly rejects v1. Its absence
// from a legacy offer must not prevent recovery under the original contract.
fn review_preflight(version: u16, review: bool, check: impl FnOnce() -> io::Result<bool>) -> io::Result<bool> {
    match (version, review) {
        (1, false) => Ok(true),
        (2, true) => match check() {
            Err(error)
                if error.kind() == io::ErrorKind::WouldBlock
                    && error
                        .get_ref()
                        .is_some_and(|cause| cause.is::<kaspa_consensus_core::palw_state_v2::fast_jobs::ClaimCapacityHold>()) =>
            {
                // No local refund, intent removal or replacement. The next
                // bounded pass reads capacity from the selected ledger again.
                Ok(false)
            }
            other => other,
        },
        _ => Err(bad("Job review does not match the original offer version")),
    }
}

fn distinct_fee_sources<T: Eq + Copy>(original: (T, u64), review: Option<(T, u64)>, usable: impl Fn(T, u64) -> bool) -> bool {
    usable(original.0, original.1)
        // minimal_review_fee::prepare_reserve requires positive payer change.
        && review.is_none_or(|(point, cap)| point != original.0 && cap.checked_add(1).is_some_and(|min| usable(point, min)))
}

// Both signing paths use the selected parent's DAA. Never project a future
// reward or infer accelerated settlement without an authenticated anchor.
fn job_fees_ready(
    native: &dyn ConsensusApi,
    params: &Params,
    daa: u64,
    payer_key: &[u8; 2592],
    original: (TransactionOutpoint, u64),
    review: Option<(TransactionOutpoint, u64)>,
    locked: impl Fn(TransactionOutpoint) -> bool,
) -> bool {
    let payer = kaspa_hashes::blake2b_512_address_payload(payer_key);
    distinct_fee_sources(original, review, |point, minimum| {
        !locked(point)
            && native.get_virtual_utxo_entry(point).is_some_and(|coin| {
                coin.amount >= minimum
                    && kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&coin.script_public_key) == Some(payer)
                    && (!coin.is_coinbase
                        || kaspa_consensus_core::dns_finality::coinbase_spend_settled(
                            coin.block_daa_score,
                            daa,
                            params.coinbase_spend_maturity(),
                            None,
                        ))
            })
    })
}

// Fresh and recovered signed packets always enter through ready(). The
// unsigned path only checks a retained intent before the original signatures.
fn selected_offer_ready(
    native: &dyn ConsensusApi,
    params: &Params,
    tip: Hash64,
    epoch: u64,
    body: &JobOfferV1,
    signed: Option<&JobPacket>,
) -> io::Result<bool> {
    view::current(native, tip, epoch)?;
    let mut result = false;
    let mut called = false;
    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
        if called {
            return Err(bad("job funding callback repeated"));
        }
        called = true;
        let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
        let Some(profile) = params.palw_fast_final600_at(point.daa_score) else { return Ok(()) };
        if profile.id() != body.profile || state.fast_cycle_offer(body.id())?.is_some() {
            return Ok(());
        }
        if let Some(packet) = signed {
            let decoded =
                offer::decode_and_verify(&packet.payload, &profile, |bond| state.bond(bond)?.pubkey.as_slice().try_into().ok())?;
            if &decoded != body || trial_action(packet.template, packet.ordinal)? != packet.action {
                return Err(bad("job funding packet changes its retained trial"));
            }
        } else {
            body.validate(&profile)?;
        }
        body.job.economics.ok_or_else(|| bad("signed job lost fixed economics"))?;
        let Some(lease) = state.fast_cycle_lease(body.lease)? else { return Ok(()) };
        let clock = kaspa_consensus_core::palw_state_v2::fast_jobs::inclusion_clock(params, native, state, &profile)?;
        if lease.closed()
            || !lease.lease.admits_sequence(body.cycle_sequence)
            || !lease.review_window_possible(body, point.daa_score)?
            || lease.profile != profile
            || !state.fast_job_window(&lease, body.cycle_sequence, clock, point.blue_score, point.daa_score)?
            || state.fast_cycle_queue(body.lease, body.cycle_sequence)?.is_some()
            || !native.is_chain_ancestor_of(body.source_anchor, tip).map_err(io::Error::other)?
        {
            return Ok(());
        }
        // A sibling lease can fill this cycle after the intent was retained.
        // Re-read the selected profile index before native preflight.
        let limit = usize::try_from(profile.max_jobs_per_cycle).map_err(|_| bad("profile job bound overflow"))?;
        if state.fast_cycle_profile_occupancy(&profile, body.cycle_sequence, limit)?.len() >= limit {
            return Ok(());
        }
        // A sibling may consume one fee input, remove the reward bond,
        // or roll a coinbase back below maturity. Leave the intent intact
        // and let independent offers use the rest of this bounded pass.
        let Some(bond) = state.bond(&body.job.quote.funding_bond) else { return Ok(()) };
        if native.get_virtual_utxo_entry(body.job.quote.funding_bond.0).is_none_or(|coin| coin.amount < bond.collateral) {
            return Ok(());
        }
        let locked = native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?;
        if !job_fees_ready(
            native,
            params,
            point.daa_score,
            &body.original_fee.payer_key,
            (body.original_fee.input, body.original_fee.maximum_fee),
            body.review.map(|r| (r.fee_input, r.fee_maximum_sompi)),
            |p| locked.contains(&p),
        ) {
            return Ok(());
        }
        result = true;
        Ok(())
    })?;
    view::current(native, tip, epoch)?;
    if !called {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    if !result {
        return Ok(false);
    }
    let checked = review_preflight(body.version, body.review.is_some(), || native.palw_fast_job_preflight_v1(tip, body))?;
    view::current(native, tip, epoch)?;
    Ok(checked)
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
    fn selected_job_window_rechecks_both_fee_maturities_after_rollback() {
        use kaspa_consensus_core::{
            network::{NetworkId, NetworkType},
            tx::UtxoEntry,
        };
        struct Coins([UtxoEntry; 2]);
        impl ConsensusApi for Coins {
            fn get_virtual_utxo_entry(&self, point: TransactionOutpoint) -> Option<UtxoEntry> {
                self.0.get(point.index as usize).cloned()
            }
        }
        let key = [7; 2592];
        let script =
            kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&kaspa_hashes::blake2b_512_address_payload(&key).as_bytes());
        let params = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
        let at = 50 + params.coinbase_spend_maturity();
        let [a, b] = [0, 1].map(|index| TransactionOutpoint::new(Hash64::from_u64_word(1), index));
        for reward in [0, 1] {
            let coins = Coins([0, 1].map(|i| UtxoEntry::new(11, script.clone(), 50, i == reward)));
            let ready = |daa| job_fees_ready(&coins, &params, daa, &key, (a, 10), Some((b, 10)), |_| false);
            assert!(ready(at));
            assert!(!ready(at - 1));
            assert!(ready(at));
            assert!(!job_fees_ready(&coins, &params, at, &key, (a, 10), Some((b, 10)), |p| p == b));
        }
    }

    #[test]
    fn missing_or_overlapping_service_funds_do_not_block_independent_jobs() {
        let usable = |id: usize, min| [0u64, 10, 6][id] >= min;
        assert!(!distinct_fee_sources((0, 1), Some((1, 4)), usable));
        assert!(!distinct_fee_sources((1, 4), Some((1, 4)), usable));
        assert!(!distinct_fee_sources((1, 4), Some((2, 7)), usable));
        assert!(!distinct_fee_sources((1, 10), Some((2, 6)), usable));
        assert!(!distinct_fee_sources((1, 10), Some((2, u64::MAX)), usable));
        assert!(distinct_fee_sources((1, 10), Some((2, 5)), usable));
        assert!(distinct_fee_sources((2, 6), None, usable));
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
        let live = selected_window(10, 266, 4, 250).unwrap();
        assert_eq!(live, 960..976);
        assert_eq!(pending_pass(&pending, live.clone(), 0), (960..968).collect::<Vec<_>>());
        assert_eq!(pending_pass(&pending, live, 972), [972, 973, 974, 975, 960, 961, 962, 963]);
        assert_eq!(selected_window(10, 266, 4, 265).unwrap(), 1020..1024);
        assert!(selected_window(10, 266, 4, 266).unwrap().is_empty());
        assert!(selected_window(10, 266, 4, 6).unwrap().is_empty());
        let prior = selected_window(10, 266, 4, 7).unwrap();
        assert_eq!(pending_pass(&pending, prior, 972), [0, 1, 2, 3]);
        assert_eq!(pending.len(), 1024);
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
