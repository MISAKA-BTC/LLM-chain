//! Finite owner and operational-key consent for native successor cycle leases.
//! This is part of the ordinary holder; native ROLE and the existing eight
//! CycleLeaseV1 signatures remain the only authority for a new lease.
use super::*;
use super::clock::IntakeClock;
use kaspa_consensus_core::palw_fast_final600::cycle::CycleLeaseV1;
use libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature;
use misaka_palw_remote::tb1_exposure::resident_authority::{
    authority_id, CycleLeasePolicyTermsV1 as Terms, SignedCycleLeasePolicyV1 as SignedPolicy,
    CYCLE_LEASE_ID_DOMAIN, CYCLE_LEASE_OWNER_DOMAIN as OWNER_POLICY, CYCLE_LEASE_WORKER_DOMAIN as WORKER_POLICY,
};
use kaspa_consensus_core::palw_state_v2::fast_cycle::selected_ancestor;
mod native;
mod origins;
mod certified;
mod exchange;
mod lanes;
mod records;
pub(super) const TAG: &[u8; 4] = b"FCL2";
pub(super) const MAX_CONSENT: usize = Terms::CONSENT_BYTES;

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct Attempt { lease: CycleLeaseV1, seat: u8 }
#[derive(Clone, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct Consent { attempt: Attempt, owner_signature: [u8;4627], worker_signature: [u8;4627] }
#[derive(Clone, BorshSerialize)]
pub(in crate::palw_tb1_holder::successor_exchange) struct LeasePacket {
    pub action: Hash64,
    pub policy: Hash64,
    pub lease: CycleLeaseV1,
    pub payload: Vec<u8>,
}
// A physical I/O lane never identifies a seat on the wire or in storage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CollectorPeer {
    epoch: u64,
    lease: Hash64,
    seat: usize,
    address: SocketAddr,
}

pub(super) struct LeaseSource {
    root: PathBuf,
    terms: Terms,
    id: Hash64,
    owner: MLDSA87KeyPair,
    attempts: Vec<Attempt>,
    cursors: lanes::Cursors,
    turns: certified::Turns,
    pub(super) dials: super::super::dial::Dials<(CollectorPeer, Hash64, Hash64)>,
    pub(super) replies: super::super::response::Replies<CollectorPeer>,
}
fn hex<const N:usize>(s:&str)->io::Result<[u8;N]> {
    if s.len()!=N*2 { return Err(bad("lease policy hexadecimal extent differs")); }
    let mut out=[0u8;N];faster_hex::hex_decode(s.as_bytes(),&mut out).map_err(bad)?;Ok(out)
}
fn key_id(key:&[u8])->Hash64 { kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(key) }
// These are the owner policy's exclusive bounds. Do not borrow the
// resident worker's separate (inclusive) end of drain.
const fn lease_time(daa: u64, start: u64, expiry: u64, drain: u64, fresh: bool) -> bool {
    daa >= start && daa < if fresh { expiry } else { drain }
}

const _: () = {
    assert!(!lease_time(0, 1, 10, 20, true));
    assert!(lease_time(1, 1, 10, 20, true) && lease_time(9, 1, 10, 20, true));
    assert!(!lease_time(10, 1, 10, 20, true) && lease_time(10, 1, 10, 20, false));
    assert!(lease_time(19, 1, 10, 20, false) && !lease_time(20, 1, 10, 20, false));
    assert!(!lease_time(10, 1, 10, 10, false));
};

trait LocalLeaseTerms {
    fn validate(&self,params:&Params,worker:&MLDSA87VerificationKey)->io::Result<()>;
    fn allows(&self, daa: u64, fresh: bool) -> bool;
    fn time(&self,daa:u64,fresh:bool)->io::Result<()>;
    fn check_attempt(&self,attempt:&Attempt)->io::Result<()>;
}
impl LocalLeaseTerms for Terms {
    fn validate(&self, params:&Params, worker:&MLDSA87VerificationKey)->io::Result<()> {
        self.check_finite()?;
        let profile=params.palw_fast_final600.ok_or_else(||bad("lease policy lacks native profile"))?;
        if !params.admits_new_cycle_version(self.version, self.not_before_daa) || self.genesis!=params.genesis.hash || self.profile!=profile.id()
            || self.consensus_params!=params.consensus_params_id() || self.consensus_schedule!=params.consensus_schedule_id()
            || self.worker!=key_id(worker.as_slice())
        {
            return Err(bad("invalid finite owner and worker lease authority"));
        }
        Ok(())
    }
    fn allows(&self, daa: u64, fresh: bool) -> bool {
        lease_time(daa, self.not_before_daa, self.expires_daa, self.drain_until_daa, fresh)
    }
    fn time(&self,daa:u64,fresh:bool)->io::Result<()> {
        if !self.allows(daa, fresh) {return Err(bad("lease signing is outside its original finite authority"));}Ok(())
    }
    fn check_attempt(&self,attempt:&Attempt)->io::Result<()> {
        let l=&attempt.lease;
        if attempt.seat>=4 || l.version!=self.version || l.profile!=self.profile || l.first_sequence<self.first_sequence
            || l.end_sequence_exclusive>self.end_sequence_exclusive
            || l.end_sequence_exclusive.checked_sub(l.first_sequence).is_none_or(|n|n==0||n>self.cycles_per_lease)
            || l.per_seat_exposure_sompi!=self.per_seat_exposure_sompi || l.resources!=self.resources || l.phases!=self.phases
            || l.coverage_until_ms!=self.coverage_until_ms
            || l.original_service_until_exclusive_daa>self.maximum_service_until_daa
            || l.original_evidence_until_exclusive_daa>self.maximum_evidence_until_daa {
            return Err(bad("lease attempt exceeds original amount, source, range or retention authority"));
        }Ok(())
    }
}
impl LeaseSource {
    pub(super) fn initial_discovery(&self) -> bool {
        self.terms.version == CycleLeaseV1::RESIDENT && self.attempts.is_empty()
    }

    // A reorg can replace both the certificate and the assignment. A V4
    // mandate still grants only one statement for that generation.
    fn reserved_generation(&self, assignment: Hash64, generation: u64) -> Option<usize> {
        self.attempts.iter().position(|a| {
            a.lease.role_assignment == assignment
                || (self.terms.version == CycleLeaseV1::CERTIFIED_SUCCESSOR && a.lease.role_epoch == generation)
        })
    }

    pub(super) fn read_authority(
        root: &Path, params: &Params, worker: &MLDSA87VerificationKey,
    ) -> io::Result<Option<(Terms, MLDSA87VerificationKey, Hash64)>> {
        let Some(raw)=bounded_packet(&root.join("resident-cycle-lease-policy-v1.json"),65536)? else{return Ok(None)};
        let signed:SignedPolicy=serde_json::from_slice(&raw)?;
        signed.terms.validate(params,worker)?;
        let owner_public=MLDSA87VerificationKey::new(hex::<2592>(&signed.owner_key_hex)?);
        if signed.terms.owner!=key_id(owner_public.as_slice()) || hex::<2592>(&signed.worker_key_hex)?.as_slice()!=worker.as_slice() {return Err(bad("lease policy owner key differs"));}
        let body=borsh::to_vec(&signed.terms)?;
        for(key,domain,proof)in[(&owner_public,OWNER_POLICY,&signed.owner_signature_hex),(worker,WORKER_POLICY,&signed.worker_signature_hex)] {
            kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(key,&body,domain,&MLDSA87Signature::new(hex::<4627>(proof)?))
                .map_err(|_|bad("invalid owner or worker finite lease policy signature"))?;
        }
        let id=authority_id(CYCLE_LEASE_ID_DOMAIN, &body);
        Ok(Some((signed.terms, owner_public, id)))
    }

    pub fn open(root:&Path,params:&Params,worker:&MLDSA87VerificationKey)->io::Result<Option<Self>> {
        let Some((terms, owner_public, id)) = Self::read_authority(root, params, worker)? else { return Ok(None) };
        let mut owner_path = root.join("resident-cycle-owner-87.seed");
        // Only W10's G1 grant uses the existing Genesis owner seed. No
        // copy, key search or alternate filename on a missing/mismatched key.
        if terms.version == CycleLeaseV1::RESIDENT && params.is_paid_devnet() && params.palw_tb1_direct.is_some() {
            use kaspa_consensus_core::{palw_state_v2::palw_operator_id_v2, palw_tb1::{common_keys::channel_commitment, direct::Config}};
            let config = Config::selected(params)?;
            let seats = config.resolve(params)?;
            let network = params.palw_fast_final600.ok_or_else(|| bad("direct lease requires an active profile"))?.network;
            if terms.initial_assignment == config.selected_assignment(params, network, &seats)? {
                let signing: &[u8; 2592] = worker.as_slice().try_into().map_err(|_| bad("wrong worker key size"))?;
                let seat = config.seats.iter().find(|s| {
                    s.owner == palw_operator_id_v2(owner_public.as_slice()) && s.keys[0] == channel_commitment(signing)
                }).ok_or_else(|| bad("direct lease does not bind this Genesis owner and worker"))?;
                owner_path = root.join(format!("bond-{}-owner.seed", seat.index));
            }
        }
        let owner=ml_dsa_87::generate_key_pair(misaka_palw_remote::tb1_exposure::common_keys::read_operator_seed(&owner_path)?);
        if owner.verification_key.as_slice()!=owner_public.as_slice() {return Err(bad("lease runtime key differs from its explicit owner"));}
        retain_once(root,"resident-cycle-lease-authority-v1",id.as_byte_slice())?;
        let mut me=Self{root:root.into(),terms,id,owner,attempts:Vec::new(),cursors:Default::default(),turns:Default::default(),dials:Default::default(),replies:Default::default()};
        let mut gap=false;
        for i in 0..me.terms.maximum_leases {
            let Some(raw)=bounded_packet(&root.join(format!("resident-cycle-lease-{id}-{i}.intent")),2048)? else{gap=true;continue};
            if gap {return Err(bad("SigningStateUncertain: lease authority journal has a gap"));}
            let attempt:Attempt=borsh::from_slice(&raw)?;
            me.terms.check_attempt(&attempt)?;
            if me.reserved_generation(attempt.lease.role_assignment, attempt.lease.role_epoch).is_some() {
                return Err(bad("SigningStateUncertain: repeated generation in lease authority journal"));
            }
            me.attempts.push(attempt);
        }
        Ok(Some(me))
    }
    fn reserve(&mut self,attempt:&Attempt,daa:u64)->io::Result<usize> {
        self.terms.check_attempt(attempt)?;
        if let Some(i) = self.reserved_generation(attempt.lease.role_assignment, attempt.lease.role_epoch) {
            self.terms.time(daa,false)?;
            return if &self.attempts[i]==attempt {Ok(i)} else{Err(bad("SigningStateUncertain: lease proposal changed after owner reservation"))};
        }
        self.terms.time(daa,true)?;
        if self.attempts.len()>=usize::from(self.terms.maximum_leases) {return Err(bad("finite lease count exhausted"));}
        let index=self.attempts.len();
        retain_once(&self.root,&format!("resident-cycle-lease-{}-{index}.intent",self.id),&borsh::to_vec(attempt)?)?;
        self.attempts.push(attempt.clone());Ok(index)
    }
    // Both callers use the exact pair from draft_native. Never combine
    // peer checks from one candidate with a reservation from another.
    fn sign(&mut self, native: &dyn ConsensusApi, tip: Hash64, epoch: u64,
        attempt: &Attempt, context: &native::Context, key: &MLDSA87KeyPair) -> io::Result<Option<Consent>> {
        if !native.palw_fast_cycle_lease_preflight_v1(tip, &attempt.lease)? { return Ok(None); }
        context.recheck(native, tip, epoch)?;
        let index=self.reserve(attempt,context.daa)?;
        let name=format!("resident-cycle-lease-{}-{index}.consent",self.id);
        if let Some(raw)=bounded_packet(&self.root.join(&name),MAX_CONSENT)? {
            let saved:Consent=borsh::from_slice(&raw)?;
            if saved.attempt!=*attempt {return Err(bad("SigningStateUncertain: lease consent changed"));}
            native::verify_seat(&saved,context)?;
            context.recheck(native, tip, epoch)?;
            return Ok(Some(saved));
        }
        // The durable exact intent permits only the same deterministic statement
        // after a crash, never a new source or a different generation.
        context.recheck(native, tip, epoch)?;
        let message=attempt.lease.message();
        let owner_signature = *crate::gc2_bootstrap::sign_leaf(&self.owner.signing_key, &message, attempt.lease.owner_domain(), [0;32])
            .map_err(|_| bad("lease owner consent failed"))?.as_ref();
        context.recheck(native, tip, epoch)?;
        let proof=Consent{attempt:attempt.clone(), owner_signature,
            worker_signature:*crate::gc2_bootstrap::sign_leaf(&key.signing_key,&message,attempt.lease.worker_domain(),[0;32])
                .map_err(|_|bad("lease worker consent failed"))?.as_ref()};
        native::verify_seat(&proof,context)?;
        retain_once(&self.root,&name,&borsh::to_vec(&proof)?)?;
        context.recheck(native, tip, epoch)?;
        Ok(Some(proof))
    }
    fn retain_peer(&self,proof:&Consent,context:&native::Context)->io::Result<()> {
        native::verify_seat(proof,context)?;
        self.peer_record(proof.attempt.lease.id(), proof.attempt.seat).retain(&self.root, &borsh::to_vec(proof)?)
    }
    pub fn fundable(&mut self,native:&dyn ConsensusApi,params:&Params,tip:Hash64,epoch:u64)->io::Result<Option<LeasePacket>> {
        // Only the selected generation can fund a lease. Reopen its exact
        // retained consent without polling past generations one at a time.
        // All eight signatures are still verified below.
        let Some((attempt, context)) = self.live_collector(native, params, tip, epoch)? else { return Ok(None) };
        let mut payload=attempt.lease.message();
        for seat in 0..4u8 {
            let Some(raw)=self.peer_record(attempt.lease.id(),seat).read(&self.root,MAX_CONSENT)? else{return Ok(None)};
            let proof:Consent=borsh::from_slice(&raw)?;native::verify_seat(&proof,&context)?;
            if proof.attempt.lease!=attempt.lease||proof.attempt.seat!=seat{return Err(bad("lease peer consent changed scope"));}
            payload.extend(proof.owner_signature);payload.extend(proof.worker_signature);
        }
        if !native.palw_fast_cycle_lease_preflight_v1(tip,&attempt.lease)? {return Ok(None);}
        context.recheck(native, tip, epoch)?;
        Ok(Some(LeasePacket{action:attempt.lease.id(),policy:self.id,lease:attempt.lease,payload}))
    }
}

#[cfg(test)]
mod tests;
