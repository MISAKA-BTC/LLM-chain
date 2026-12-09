//! Finite three-owner job supply inside the ordinary resident holder.
//! Every new trial pins a native economics snapshot before any offer signature.
use super::*;
use kaspa_consensus_core::{
    palw_fast_final600::{
        PREPARED_CYCLES_AHEAD,
        offer::{self, JobOfferV1, OriginalFeeV1, StaticJobV1},
    },
    tx::TransactionOutpoint,
};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature;
use std::collections::BTreeSet;

const INPUT_POLICY: &[u8] = b"MISAKA/resident-job-template/input/v1";
const REWARD_POLICY: &[u8] = b"MISAKA/resident-job-template/reward/v1";
const FEE_POLICY: &[u8] = b"MISAKA/resident-job-template/original-fee/v1";
const MAX_TEMPLATE_BYTES: usize = 1 << 20;
const MAX_TRIALS: usize = 131072;

#[derive(Clone, BorshSerialize, BorshDeserialize)]
struct Template {
    version: u16,
    genesis: Hash64,
    worker_policy: Hash64,
    profile: Hash64,
    lease: Hash64,
    first_sequence: u64,
    end_sequence_exclusive: u64,
    jobs_per_cycle: u64,
    not_before_daa: u64,
    expires_daa: u64,
    maximum_total_reward_sompi: u64,
    maximum_total_original_fees_sompi: u64,
    w_job_max: u128,
    job: StaticJobV1,
    original_fee: OriginalFeeV1,
    original_fee_inputs: Vec<TransactionOutpoint>,
}
#[derive(BorshSerialize, BorshDeserialize)]
struct SignedTemplate {
    body: Vec<u8>,
    keys: [[u8; 2592]; 3],
    signatures: [[u8; 4627]; 3],
}
#[derive(Clone, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct Trial {
    template: Hash64,
    ordinal: u64,
    offer: JobOfferV1,
}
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
    id: Hash64,
    keys: [MLDSA87KeyPair; 3],
    trials: BTreeMap<u64, Trial>,
    reserved_reward: u64,
    reserved_original_fees: u64,
    cursor: u64,
}

impl Template {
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

fn trial_name(id: Hash64, ordinal: u64, suffix: &str) -> String {
    format!("resident-job-{id}-{ordinal}.{suffix}")
}
fn trial_action(template: Hash64, ordinal: u64) -> io::Result<Hash64> {
    Ok(digest(&borsh::to_vec(&(b"resident-job-trial/v1".as_slice(), template, ordinal))?))
}

fn trial_records(root: &Path, id: Hash64, ordinal: u64) -> io::Result<Option<(Vec<u8>, Vec<u8>)>> {
    let intent = bounded_packet(&root.join(trial_name(id, ordinal, "intent")), offer::MAX_BODY_BYTES + 128)?;
    let packet = bounded_packet(&root.join(trial_name(id, ordinal, "signed")), offer::MAX_PAYLOAD_BYTES)?;
    match (intent, packet) {
        (None, None) => Ok(None),
        (Some(intent), Some(packet)) => Ok(Some((intent, packet))),
        _ => Err(bad("SigningStateUncertain: job intent or exact signed bytes are missing")),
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

fn check_frozen_trial(old: &Trial, next: &Trial) -> io::Result<()> {
    let before = old.offer.job.economics.ok_or_else(|| bad("retained job lost fixed economics"))?;
    let after = next.offer.job.economics.ok_or_else(|| bad("repeated job lost fixed economics"))?;
    before.check_same_trial(&after).map_err(bad)?;
    if old != next {
        return Err(bad("SigningStateUncertain: a retained trial was rebased or retargeted"));
    }
    Ok(())
}
impl JobSource {
    pub(super) fn protects_original(&self, point: TransactionOutpoint) -> bool {
        self.terms.original_fee_inputs.contains(&point)
    }
    pub fn open(root: &Path, params: &Params, authority: &authority::Authority) -> io::Result<Option<Self>> {
        let Some(raw) = bounded_packet(&root.join("resident-job-template-v1.borsh"), MAX_TEMPLATE_BYTES)? else { return Ok(None) };
        let signed: SignedTemplate = borsh::from_slice(&raw)?;
        let terms: Template = borsh::from_slice(&signed.body)?;
        let count = terms.validate(params, authority)?;
        if signed.keys[0] != terms.job.owner || signed.keys[2] != terms.original_fee.payer_key {
            return Err(bad("job template input or fee owner differs"));
        }
        for (index, domain) in [INPUT_POLICY, REWARD_POLICY, FEE_POLICY].into_iter().enumerate() {
            ml_dsa_87::portable::verify(
                &MLDSA87VerificationKey::new(signed.keys[index]),
                &signed.body,
                domain,
                &MLDSA87Signature::new(signed.signatures[index]),
            )
            .map_err(|_| bad("invalid job template owner signature"))?;
        }
        let id = digest(&[b"MISAKA/resident-job-template/v1".as_slice(), &signed.body].concat());
        retain_once(root, "resident-job-template-authority", id.as_byte_slice())?;
        let keys = [
            ml_dsa_87::generate_key_pair(read_key(&root.join("resident-job-input-87.seed"))?),
            ml_dsa_87::generate_key_pair(read_key(&root.join("resident-job-reward-87.seed"))?),
            ml_dsa_87::generate_key_pair(read_key(&root.join("resident-job-original-fee-87.seed"))?),
        ];
        if keys.iter().enumerate().any(|(i, key)| key.verification_key.as_slice() != signed.keys[i]) {
            return Err(bad("job template runtime signer differs from its original owner"));
        }
        let profile = params.palw_fast_final600.ok_or_else(|| bad("missing job profile"))?;
        let mut out = Self { terms, id, keys, trials: BTreeMap::new(), reserved_reward: 0, reserved_original_fees: 0, cursor: 0 };
        let mut retained_bytes = 0u64;
        for ordinal in 0..count as u64 {
            if let Some((intent, packet)) = trial_records(root, id, ordinal)? {
                let trial: Trial = borsh::from_slice(&intent)?;
                let body = offer::decode_and_verify(&packet, &profile, |_| Some(signed.keys[1]))?;
                if trial.template != id || trial.ordinal != ordinal || trial.offer != body {
                    return Err(bad("SigningStateUncertain: job outbox changed its original fixed trial"));
                }
                retained_bytes = retained_bytes.checked_add(packet.len() as u64).ok_or_else(|| bad("job outbox byte overflow"))?;
                if retained_bytes > authority.terms.maximum_signed_bytes {
                    return Err(bad("job outbox exceeds signed-byte authority"));
                }
                out.account(&trial)?;
                out.trials.insert(ordinal, trial);
            }
        }
        Ok(Some(out))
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
    fn account(&mut self, trial: &Trial) -> io::Result<()> {
        (self.reserved_reward, self.reserved_original_fees) = self.projected_budget(trial)?;
        Ok(())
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
            let Some(lease) = state.fast_cycle_lease(self.terms.lease)? else { return Ok(()) };
            let profile = params.palw_fast_final600_at(point.daa_score).ok_or_else(|| bad("inactive job source profile"))?;
            if lease.closed() || lease.profile != profile || profile.id() != self.terms.profile {
                return Ok(());
            }
            let clock = kaspa_consensus_core::palw_state_v2::fast_jobs::inclusion_clock(params, native, state, &profile)?;
            let current = profile.cycle_at(clock).ok_or_else(|| bad("job source precedes clock origin"))?;
            let last = current.checked_add(PREPARED_CYCLES_AHEAD + 1).ok_or_else(|| bad("job supply horizon overflow"))?;
            let first = current.max(self.terms.first_sequence);
            let end = last.min(self.terms.end_sequence_exclusive - 1);
            if first > end {
                return Ok(());
            }
            for sequence in first..=end {
                if !lease.lease.admits_sequence(sequence)
                    || clock.0 >= lease.lease.phases.absolute(profile.cycle_start(sequence).map_err(bad)?).map_err(bad)?[0]
                    || state.fast_cycle_queue(self.terms.lease, sequence)?.is_some()
                {
                    continue;
                }
                let collected = state.fast_cycle_collected_offers(self.terms.lease, sequence)?;
                if collected.len() as u64 >= profile.max_jobs_per_cycle {
                    continue;
                }
                for slot in 0..self.terms.jobs_per_cycle {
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
                    let point_fee = self.terms.original_fee_inputs[ordinal as usize];
                    let Some(fee) = native.get_virtual_utxo_entry(point_fee) else { continue };
                    if fee.amount < self.terms.original_fee.maximum_fee
                        || native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?.contains(&point_fee)
                        || kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&fee.script_public_key)
                            != Some(kaspa_hashes::blake2b_512_address_payload(&self.terms.original_fee.payer_key))
                        || fee.is_coinbase
                            && fee.block_daa_score.checked_add(params.coinbase_maturity()).is_none_or(|at| at > point.daa_score)
                    {
                        continue;
                    }
                    let owner = state.bond(&self.terms.job.quote.funding_bond).ok_or_else(|| bad("template reward bond absent"))?;
                    if owner.pubkey.as_slice() != self.keys[1].verification_key.as_slice() {
                        return Err(bad("template reward owner differs from actual native bond"));
                    }
                    let mut job = self.terms.job.clone();
                    job.quote.quote_anchor = tip;
                    let nonce = digest(&borsh::to_vec(&(b"resident-job-nonce/v1".as_slice(), self.id, sequence, slot, job.nonce))?);
                    job.nonce.copy_from_slice(&nonce.as_byte_slice()[..32]);
                    let verified = state.quote_fast_job_economics(params, &job, tip, point.daa_score, self.terms.w_job_max)?;
                    let economics = *verified.terms();
                    job.economics = Some(economics);
                    job.target = economics.target33();
                    job.difficulty = economics.target_snapshot;
                    job.accounting = economics.id();
                    job.quote.limits.max_reward = economics.reserved_reward;
                    let mut original_fee = self.terms.original_fee.clone();
                    original_fee.input = point_fee;
                    let body = JobOfferV1 {
                        version: 1,
                        network: profile.network,
                        profile: profile.id(),
                        lease: self.terms.lease,
                        source_anchor: tip,
                        cycle_sequence: sequence,
                        job,
                        original_fee,
                    };
                    body.validate(&profile)?;
                    state.verify_fast_job_economics(params, &body.job, tip, point.daa_score)?;
                    proposal = Some((point.daa_score, Trial { template: self.id, ordinal, offer: body }));
                    return Ok(());
                }
            }
            Ok(())
        })?;
        view::current(native, tip, epoch)?;
        let Some((daa, trial)) = proposal else { return Ok(()) };
        if let Some(old) = self.trials.get(&trial.ordinal) {
            return check_frozen_trial(old, &trial);
        }
        let budget = self.projected_budget(&trial)?;
        let message = trial.offer.message()?;
        authority.job(root, daa, self.id, trial.ordinal, trial.offer.cycle_sequence, &message)?;
        let intent_name = trial_name(self.id, trial.ordinal, "intent");
        let signed_name = trial_name(self.id, trial.ordinal, "signed");
        if trial_records(root, self.id, trial.ordinal)?.is_some() {
            return Err(bad("SigningStateUncertain: job trial already has an un-restored signing record"));
        }
        retain_once(root, &intent_name, &borsh::to_vec(&trial)?)?;
        view::current(native, tip, epoch)?;
        let signatures: [MLDSA87Signature; 3] = [
            ml_dsa_87::sign(&self.keys[0].signing_key, &message, offer::OWNER_DOMAIN, [0; 32])
                .map_err(|_| bad("job owner signature failed"))?,
            ml_dsa_87::sign(&self.keys[1].signing_key, &message, offer::REWARD_DOMAIN, [0; 32])
                .map_err(|_| bad("job reward signature failed"))?,
            ml_dsa_87::sign(&self.keys[2].signing_key, &message, offer::FEE_DOMAIN, [0; 32])
                .map_err(|_| bad("job fee signature failed"))?,
        ];
        let payload = trial.offer.payload([signatures[0].as_ref(), signatures[1].as_ref(), signatures[2].as_ref()])?;
        // The full packet is durable before any fee signing or network exposure.
        retain_once(root, &signed_name, &payload)?;
        self.reserved_reward = budget.0;
        self.reserved_original_fees = budget.1;
        self.trials.insert(trial.ordinal, trial);
        Ok(())
    }
    pub fn fundable(
        &mut self,
        root: &Path,
        native: &dyn ConsensusApi,
        params: &Params,
        tip: Hash64,
        epoch: u64,
    ) -> io::Result<Option<JobPacket>> {
        if self.trials.is_empty() {
            return Ok(None);
        }
        for _ in 0..64.min(self.trials.len()) {
            let ordinal =
                *self.trials.keys().nth(self.cursor as usize % self.trials.len()).ok_or_else(|| bad("trial cursor changed"))?;
            self.cursor = self.cursor.wrapping_add(1);
            let trial = &self.trials[&ordinal];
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
        if profile.id() != packet.offer.profile || state.fast_cycle_offer(packet.offer.id())?.is_some() {
            return Ok(());
        }
        let body = offer::decode_and_verify(&packet.payload, &profile, |bond| state.bond(bond)?.pubkey.as_slice().try_into().ok())?;
        if body != packet.offer || trial_action(packet.template, packet.ordinal)? != packet.action {
            return Err(bad("job funding packet changes its retained trial"));
        }
        let given = body.job.economics.ok_or_else(|| bad("signed job lost fixed economics"))?;
        if state.natural_target_current_snapshot()?.is_none_or(|s| s.id() != given.target_snapshot) {
            return Ok(());
        }
        let Some(lease) = state.fast_cycle_lease(body.lease)? else { return Ok(()) };
        let clock = kaspa_consensus_core::palw_state_v2::fast_jobs::inclusion_clock(params, native, state, &profile)?;
        if lease.closed()
            || clock.0 >= lease.lease.phases.absolute(profile.cycle_start(body.cycle_sequence).map_err(bad)?).map_err(bad)?[0]
            || state.fast_cycle_queue(body.lease, body.cycle_sequence)?.is_some()
            || !native.is_chain_ancestor_of(body.source_anchor, tip).map_err(io::Error::other)?
        {
            return Ok(());
        }
        let Some(entry) = native.get_virtual_utxo_entry(body.original_fee.input) else { return Ok(()) };
        if entry.amount < body.original_fee.maximum_fee
            || native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?.contains(&body.original_fee.input)
        {
            return Ok(());
        }
        result = true;
        Ok(())
    })?;
    view::current(native, tip, epoch)?;
    if !called {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn crash_between_intent_and_full_packet_never_reopens_signing() {
        let id = Hash64::from_u64_word(41);
        for (intent, signed, valid) in [(false, false, true), (true, false, false), (false, true, false), (true, true, true)] {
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
