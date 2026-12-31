//! Finite owner and operational-key consent for native successor cycle leases.
//! This is part of the ordinary holder; native ROLE and the existing eight
//! CycleLeaseV1 signatures remain the only authority for a new lease.
use super::*;
use kaspa_consensus_core::{
    palw_fast_final600::{
        PREPARED_CYCLES_AHEAD,
        cycle::{self, CycleLeaseV1, PreparationPhasesV1},
    },
    palw_tb1::stage_capacity::Resources,
};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature;
use misaka_palw_remote::tb1_exposure::resident_authority::{
    CycleLeasePolicyTermsV1 as Terms, SignedCycleLeasePolicyV1 as SignedPolicy,
};
mod exchange;
mod native;
pub(super) const TAG: &[u8; 4] = b"FCL2";
const OWNER_POLICY: &[u8] = b"MISAKA/resident-cycle-lease-policy/owner/v1";
const WORKER_POLICY: &[u8] = b"MISAKA/resident-cycle-lease-policy/worker/v1";
const MAX_LEASES: u16 = 256;
const MAX_CONSENT: usize = CycleLeaseV1::WIRE_BYTES + 1 + 2 * 4627;

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct Attempt {
    lease: CycleLeaseV1,
    seat: u8,
}
#[derive(Clone, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct Consent {
    attempt: Attempt,
    owner_signature: [u8; 4627],
    worker_signature: [u8; 4627],
}
#[derive(Clone, BorshSerialize)]
pub(in crate::palw_tb1_holder::successor_exchange) struct LeasePacket {
    pub action: Hash64,
    pub policy: Hash64,
    pub lease: CycleLeaseV1,
    pub payload: Vec<u8>,
}
pub(super) struct LeaseSource {
    root: PathBuf,
    terms: Terms,
    id: Hash64,
    owner: MLDSA87KeyPair,
    attempts: Vec<Attempt>,
    next_peer: usize,
    next_attempt: usize,
}
fn hex<const N: usize>(s: &str) -> io::Result<[u8; N]> {
    if s.len() != N * 2 {
        return Err(bad("lease policy hexadecimal extent differs"));
    }
    let mut out = [0u8; N];
    faster_hex::hex_decode(s.as_bytes(), &mut out).map_err(bad)?;
    Ok(out)
}
fn key_id(key: &[u8]) -> Hash64 {
    kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(key)
}
trait LocalLeaseTerms {
    fn validate(&self, params: &Params, worker: &MLDSA87VerificationKey) -> io::Result<()>;
    fn time(&self, daa: u64, fresh: bool) -> io::Result<()>;
    fn check_attempt(&self, attempt: &Attempt) -> io::Result<()>;
}
impl LocalLeaseTerms for Terms {
    fn validate(&self, params: &Params, worker: &MLDSA87VerificationKey) -> io::Result<()> {
        self.check_finite()?;
        let profile = params.palw_fast_final600.ok_or_else(|| bad("lease policy lacks native profile"))?;
        if !(self.version == 1 || (self.version == CycleLeaseV1::INDEPENDENT && params.is_paid_devnet()))
            || self.genesis != params.genesis.hash
            || self.profile != profile.id()
            || self.consensus_params != params.consensus_params_id()
            || self.consensus_schedule != params.consensus_schedule_id()
            || self.worker != key_id(worker.as_slice())
            || [self.owner, self.initial_assignment, self.initial_authority].contains(&Hash64::default())
            || self.not_before_daa >= self.expires_daa
            || self.expires_daa > self.drain_until_daa
            || self.drain_until_daa == u64::MAX
            || self.first_sequence >= self.end_sequence_exclusive
            || self.cycles_per_lease == 0
            || self.cycles_per_lease > cycle::MAX_LEASE_CYCLES
            || self.maximum_leases == 0
            || self.maximum_leases > MAX_LEASES
            || self.maximum_successor_generations >= MAX_LEASES
            || self.per_seat_exposure_sompi == 0
            || self.maximum_exchange_attempts_per_peer == 0
            || self.maximum_exchange_attempts_per_peer > 20
            || u64::from(self.maximum_leases)
                .checked_mul(3)
                .and_then(|n| n.checked_mul(u64::from(self.maximum_exchange_attempts_per_peer)))
                .and_then(|n| n.checked_mul(2 * (MAX_CONSENT as u64 + 8)))
                .is_none_or(|n| n > self.maximum_exchange_bytes)
            || self
                .per_seat_exposure_sompi
                .checked_mul(u64::from(self.maximum_leases))
                .is_none_or(|n| n > self.maximum_total_exposure_sompi)
            || self.resources.0.contains(&0)
            || self.coverage_until_ms == 0
            || self.coverage_until_ms == u64::MAX
            || self.maximum_service_until_daa == 0
            || self.maximum_service_until_daa >= self.maximum_evidence_until_daa
            || self.maximum_evidence_until_daa == u64::MAX
        {
            return Err(bad("invalid finite owner and worker lease authority"));
        }
        self.phases.validate().map_err(bad)?;
        Ok(())
    }
    fn time(&self, daa: u64, fresh: bool) -> io::Result<()> {
        let end = if fresh { self.expires_daa } else { self.drain_until_daa };
        if daa < self.not_before_daa || daa >= end {
            return Err(bad("lease signing is outside its original finite authority"));
        }
        Ok(())
    }
    fn check_attempt(&self, attempt: &Attempt) -> io::Result<()> {
        let l = &attempt.lease;
        if attempt.seat >= 4
            || l.version != self.version
            || l.profile != self.profile
            || l.first_sequence < self.first_sequence
            || l.end_sequence_exclusive > self.end_sequence_exclusive
            || l.end_sequence_exclusive.checked_sub(l.first_sequence).is_none_or(|n| n == 0 || n > self.cycles_per_lease)
            || l.per_seat_exposure_sompi != self.per_seat_exposure_sompi
            || l.resources != self.resources
            || l.phases != self.phases
            || l.coverage_until_ms != self.coverage_until_ms
            || l.original_service_until_exclusive_daa > self.maximum_service_until_daa
            || l.original_evidence_until_exclusive_daa > self.maximum_evidence_until_daa
        {
            return Err(bad("lease attempt exceeds original amount, source, range or retention authority"));
        }
        Ok(())
    }
}
impl LeaseSource {
    pub fn open(root: &Path, params: &Params, worker: &MLDSA87VerificationKey) -> io::Result<Option<Self>> {
        let Some(raw) = bounded_packet(&root.join("resident-cycle-lease-policy-v1.json"), 65536)? else { return Ok(None) };
        let signed: SignedPolicy = serde_json::from_slice(&raw)?;
        signed.terms.validate(params, worker)?;
        let owner_public = MLDSA87VerificationKey::new(hex::<2592>(&signed.owner_key_hex)?);
        if signed.terms.owner != key_id(owner_public.as_slice())
            || hex::<2592>(&signed.worker_key_hex)?.as_slice() != worker.as_slice()
        {
            return Err(bad("lease policy owner key differs"));
        }
        let body = borsh::to_vec(&signed.terms)?;
        for (key, domain, proof) in
            [(&owner_public, OWNER_POLICY, &signed.owner_signature_hex), (worker, WORKER_POLICY, &signed.worker_signature_hex)]
        {
            ml_dsa_87::portable::verify(key, &body, domain, &MLDSA87Signature::new(hex::<4627>(proof)?))
                .map_err(|_| bad("invalid owner or worker finite lease policy signature"))?;
        }
        let id = digest(&[b"MISAKA/resident-cycle-lease-policy/v1".as_slice(), body.as_slice()].concat());
        retain_once(root, "resident-cycle-lease-authority-v1", id.as_byte_slice())?;
        let owner = ml_dsa_87::generate_key_pair(misaka_palw_remote::tb1_exposure::common_keys::read_operator_seed(
            &root.join("resident-cycle-owner-87.seed"),
        )?);
        if owner.verification_key.as_slice() != owner_public.as_slice() {
            return Err(bad("lease runtime key differs from its explicit owner"));
        }
        let mut me = Self { root: root.into(), terms: signed.terms, id, owner, attempts: Vec::new(), next_peer: 0, next_attempt: 0 };
        let mut gap = false;
        for i in 0..me.terms.maximum_leases {
            let Some(raw) = bounded_packet(&root.join(format!("resident-cycle-lease-{id}-{i}.intent")), 2048)? else {
                gap = true;
                continue;
            };
            if gap {
                return Err(bad("SigningStateUncertain: lease authority journal has a gap"));
            }
            let attempt: Attempt = borsh::from_slice(&raw)?;
            me.terms.check_attempt(&attempt)?;
            if me.attempts.iter().any(|a| a.lease.role_assignment == attempt.lease.role_assignment) {
                return Err(bad("SigningStateUncertain: repeated generation in lease authority journal"));
            }
            me.attempts.push(attempt);
        }
        Ok(Some(me))
    }
    fn reserve(&mut self, attempt: &Attempt, daa: u64) -> io::Result<usize> {
        self.terms.check_attempt(attempt)?;
        if let Some((i, old)) =
            self.attempts.iter().enumerate().find(|(_, a)| a.lease.role_assignment == attempt.lease.role_assignment)
        {
            self.terms.time(daa, false)?;
            return if old == attempt {
                Ok(i)
            } else {
                Err(bad("SigningStateUncertain: lease proposal changed after owner reservation"))
            };
        }
        self.terms.time(daa, true)?;
        if self.attempts.len() >= usize::from(self.terms.maximum_leases) {
            return Err(bad("finite lease count exhausted"));
        }
        let index = self.attempts.len();
        retain_once(&self.root, &format!("resident-cycle-lease-{}-{index}.intent", self.id), &borsh::to_vec(attempt)?)?;
        self.attempts.push(attempt.clone());
        Ok(index)
    }
    fn sign(
        &mut self,
        native: &dyn ConsensusApi,
        params: &Params,
        tip: Hash64,
        epoch: u64,
        attempt: &Attempt,
        key: &MLDSA87KeyPair,
    ) -> io::Result<Consent> {
        let context = self.check_native(native, params, tip, epoch, attempt)?;
        if !native.palw_fast_cycle_lease_preflight_v1(tip, &attempt.lease)? {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let index = self.reserve(attempt, context.daa)?;
        let name = format!("resident-cycle-lease-{}-{index}.consent", self.id);
        if let Some(raw) = bounded_packet(&self.root.join(&name), MAX_CONSENT)? {
            let saved: Consent = borsh::from_slice(&raw)?;
            if saved.attempt != *attempt {
                return Err(bad("SigningStateUncertain: lease consent changed"));
            }
            native::verify_seat(&saved, &context)?;
            return Ok(saved);
        }
        // The durable exact intent permits only the same deterministic statement
        // after a crash, never a new source or a different generation.
        view::current(native, tip, epoch)?;
        let message = attempt.lease.message();
        let proof = Consent {
            attempt: attempt.clone(),
            owner_signature: *ml_dsa_87::sign(&self.owner.signing_key, &message, attempt.lease.owner_domain(), [0; 32])
                .map_err(|_| bad("lease owner consent failed"))?
                .as_ref(),
            worker_signature: *ml_dsa_87::sign(&key.signing_key, &message, attempt.lease.worker_domain(), [0; 32])
                .map_err(|_| bad("lease worker consent failed"))?
                .as_ref(),
        };
        native::verify_seat(&proof, &context)?;
        retain_once(&self.root, &name, &borsh::to_vec(&proof)?)?;
        Ok(proof)
    }
    fn peer_name(&self, lease: Hash64, seat: u8) -> String {
        format!("resident-cycle-lease-peer-{}-{lease}-{seat}", self.id)
    }
    fn retain_peer(&self, proof: &Consent, context: &native::Context) -> io::Result<()> {
        native::verify_seat(proof, context)?;
        retain_once(&self.root, &self.peer_name(proof.attempt.lease.id(), proof.attempt.seat), &borsh::to_vec(proof)?)
    }
    pub fn fundable(
        &mut self,
        native: &dyn ConsensusApi,
        params: &Params,
        tip: Hash64,
        epoch: u64,
    ) -> io::Result<Option<LeasePacket>> {
        if self.attempts.is_empty() {
            return Ok(None);
        }
        self.next_attempt %= self.attempts.len();
        let attempt = self.attempts[self.next_attempt].clone();
        self.next_attempt = (self.next_attempt + 1) % self.attempts.len();
        // All eight signatures are required. One existing holder packages their
        // exact consent; it has no power to select roles or weaken a threshold.
        if attempt.seat != 0 {
            return Ok(None);
        }
        let Some(context) = self.live_context(native, params, tip, epoch, &attempt)? else { return Ok(None) };
        let mut payload = attempt.lease.message();
        for seat in 0..4u8 {
            let Some(raw) = bounded_packet(&self.root.join(self.peer_name(attempt.lease.id(), seat)), MAX_CONSENT)? else {
                return Ok(None);
            };
            let proof: Consent = borsh::from_slice(&raw)?;
            native::verify_seat(&proof, &context)?;
            if proof.attempt.lease != attempt.lease || proof.attempt.seat != seat {
                return Err(bad("lease peer consent changed scope"));
            }
            payload.extend(proof.owner_signature);
            payload.extend(proof.worker_signature);
        }
        if !native.palw_fast_cycle_lease_preflight_v1(tip, &attempt.lease)? {
            return Ok(None);
        }
        view::current(native, tip, epoch)?;
        Ok(Some(LeasePacket { action: attempt.lease.id(), policy: self.id, lease: attempt.lease, payload }))
    }
}

#[cfg(test)]
mod tests;
