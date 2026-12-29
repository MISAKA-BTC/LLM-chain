//! Shared finite local authority wire schemas. These grants do not replace
//! native ownership, admission, certified ROLE edges, or original journals.
use borsh::{BorshSerialize,BorshDeserialize};
use serde::{Serialize,Deserialize};
use kaspa_consensus_core::{Hash64,api::ConsensusApi,tx::TransactionOutpoint,
    palw_fast_final600::{cycle::{CycleLeaseV1,PreparationPhasesV1},offer::{StaticJobV1,OriginalFeeV1}},
    palw_minimal_review_v1::MinimalReviewJobTermsV1,palw_tb1::stage_capacity::Resources};
use std::io;
use kaspa_consensus_core::palw_state_v2::{PalwChainStateV2, fast_cycle::FastCycleLeaseReceipt};
pub mod legacy;
pub mod duty_keys;
pub mod enrollment;
fn bad(s:impl std::fmt::Display)->io::Error {io::Error::new(io::ErrorKind::InvalidData,s.to_string())}
pub fn authority_id(domain:&[u8],body:&[u8])->Hash64 {
    Hash64::from_bytes(*blake2b_simd::blake2b(&[domain,body].concat()).as_array())
}
pub const CYCLE_LEASE_OWNER_DOMAIN:&[u8]=b"MISAKA/resident-cycle-lease-policy/owner/v1";
pub const CYCLE_LEASE_WORKER_DOMAIN:&[u8]=b"MISAKA/resident-cycle-lease-policy/worker/v1";
pub const CYCLE_LEASE_ID_DOMAIN:&[u8]=b"MISAKA/resident-cycle-lease-policy/v1";
pub const JOB_DOMAINS_V1:[&[u8];3]=[b"MISAKA/resident-job-template/input/v1",b"MISAKA/resident-job-template/reward/v1",b"MISAKA/resident-job-template/original-fee/v1"];
pub const JOB_DOMAINS_V2:[&[u8];3]=[b"MISAKA/resident-job-template/input/v2",b"MISAKA/resident-job-template/reward/v2",b"MISAKA/resident-job-template/original-and-review-fees/v2"];
pub const JOB_ID_DOMAIN_V1:&[u8]=b"MISAKA/resident-job-template/v1";
pub const JOB_ID_DOMAIN_V2:&[u8]=b"MISAKA/resident-job-template/v2";
pub const WORKER_POLICY_DOMAIN:&[u8]=b"MISAKA/PALW/FastFinal600/resident-worker-policy/v1";
pub const REVIEW_RANDOMNESS_DOMAIN:&[u8]=b"MISAKA/PALW/MinimalGC2/randomness-worker-policy/v2";
pub const PUBLICATION_SUCCESSOR_DOMAIN:&[u8]=b"MISAKA/resident-mining-successor-scope/v3";
pub const PAYMENT_SUCCESSOR_DOMAIN:&[u8]=b"MISAKA/autonomous-minimal-review-payment-successors/v3";
#[derive(Clone, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct CycleLeasePolicyTermsV1 {
    pub version: u16,
    pub genesis: Hash64,
    pub consensus_params: kaspa_hashes::Hash,
    pub consensus_schedule: kaspa_hashes::Hash,
    pub profile: Hash64,
    pub owner: Hash64,
    pub worker: Hash64,
    pub initial_assignment: Hash64,
    pub initial_authority: Hash64,
    /// V4 pins the certificate block of the initial successor. Older
    /// policies still use the explicit post-activation source.
    pub initial_source_anchor: Hash64,
    pub maximum_successor_generations: u16,
    pub not_before_daa: u64,
    pub expires_daa: u64,
    pub drain_until_daa: u64,
    pub first_sequence: u64,
    pub end_sequence_exclusive: u64,
    pub cycles_per_lease: u64,
    pub maximum_leases: u16,
    pub maximum_exchange_attempts_per_peer: u16,
    pub maximum_exchange_bytes: u64,
    pub per_seat_exposure_sompi: u64,
    pub maximum_total_exposure_sompi: u64,
    pub resources: Resources,
    pub phases: PreparationPhasesV1,
    pub coverage_until_ms: u64,
    pub maximum_service_until_daa: u64,
    pub maximum_evidence_until_daa: u64,
}
#[derive(Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedCycleLeasePolicyV1 { pub terms: CycleLeasePolicyTermsV1, pub owner_key_hex: String, pub worker_key_hex: String, pub owner_signature_hex: String, pub worker_signature_hex: String }
#[derive(Clone, BorshSerialize, BorshDeserialize)]
pub struct JobTemplateV1 {
    pub version: u16,
    pub genesis: Hash64,
    pub worker_policy: Hash64,
    pub profile: Hash64,
    pub lease: Hash64,
    pub first_sequence: u64,
    pub end_sequence_exclusive: u64,
    pub jobs_per_cycle: u64,
    pub not_before_daa: u64,
    pub expires_daa: u64,
    pub maximum_total_reward_sompi: u64,
    pub maximum_total_original_fees_sompi: u64,
    pub w_job_max: u128,
    pub job: StaticJobV1,
    pub original_fee: OriginalFeeV1,
    pub original_fee_inputs: Vec<TransactionOutpoint>,
}
#[derive(BorshSerialize, BorshDeserialize)]
pub struct SignedJobTemplateV1 {
    pub body: Vec<u8>,
    pub keys: [[u8; 2592]; 3],
    pub signatures: [[u8; 4627]; 3],
}
#[derive(Clone, BorshSerialize, BorshDeserialize)]
pub struct JobTemplateV2 {
    pub version: u16,
    pub base: JobTemplateV1,
    /// The initial lease must belong to this already certified authority.
    pub initial_authority: Hash64,
    /// Zero permits the initial assignment only. Each edge is checked in native state.
    pub maximum_successor_generations: u16,
    /// All amounts and deadlines stay fixed; only the native snapshot and this
    /// trial's explicitly listed fee input are filled before the three consents.
    pub review: MinimalReviewJobTermsV1,
    pub review_fee_inputs: Vec<TransactionOutpoint>,
    pub maximum_total_review_fees_sompi: u64,
}
/// Follow only certified native predecessor edges within an explicitly signed bound.
pub fn successor_generation(
    state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    initial_assignment: Hash64, initial_authority: Hash64, assignment: Hash64, maximum: u16,
) -> io::Result<Option<u16>> {
    if state.tb1_cohort_authority(initial_assignment)? != Some(initial_authority) {
        return Err(bad("initial worker lineage differs from native key authority"));
    }
    let (mut current, mut authority) = (initial_assignment, initial_authority);
    let mut seen = std::collections::BTreeSet::new();
    for generation in 0..=maximum {
        if !seen.insert(authority) { return Err(bad("native worker lineage repeats an authority")); }
        if current == assignment { return Ok(Some(generation)); }
        if generation == maximum { break; }
        let Some(next) = state.tb1_cohort_successor(authority)? else { return Ok(None); };
        if next.contains(&Hash64::default()) || state.tb1_cohort_authority(next[0])? != Some(next[1]) {
            return Err(bad("native successor edge lacks its certified operational keys"));
        }
        current = next[0]; authority = next[1];
    }
    Ok(None)
}
#[derive(Clone,Debug,PartialEq,Eq,Serialize,Deserialize,BorshSerialize,BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct SuccessorScopeV3 {
    pub initial_assignment:Hash64,
    pub initial_authority:Hash64,
    pub maximum_successor_generations:u16,
    pub first_sequence:u64,
    pub end_sequence_exclusive:u64,
}
#[test]
fn old_scope_never_permits_a_certified_lease_and_new_scope_requires_one() {
    for version in [1, 2, 3] {
        assert!(SuccessorScopeV3::permits_lease_version(3, version));
        assert!(!SuccessorScopeV3::permits_lease_version(4, version));
    }
    assert!(!SuccessorScopeV3::permits_lease_version(3, 4));
    assert!(SuccessorScopeV3::permits_lease_version(4, 4));
    for unsupported in [0, 5, u16::MAX] {
        assert!(!SuccessorScopeV3::permits_lease_version(unsupported, 4));
        assert!(!SuccessorScopeV3::permits_lease_version(4, unsupported));
    }
}
impl SuccessorScopeV3 {
    pub fn validate(&self)->io::Result<()> {
        if [self.initial_assignment,self.initial_authority].contains(&Hash64::default())
            ||self.maximum_successor_generations==0||self.maximum_successor_generations>=256
            ||self.first_sequence>=self.end_sequence_exclusive||self.end_sequence_exclusive==u64::MAX {
            return Err(io::Error::new(io::ErrorKind::InvalidData,"successor scope lacks an exact finite native lineage"));
        }Ok(())
    }
    fn permits_lease_version(policy: u16, lease: u16) -> bool {
        match policy {
            3 => matches!(lease, 1 | CycleLeaseV1::INDEPENDENT | CycleLeaseV1::RESIDENT),
            4 => lease == CycleLeaseV1::CERTIFIED_SUCCESSOR,
            _ => false,
        }
    }
    pub fn permits(&self,native:&dyn ConsensusApi,tip:Hash64,epoch:u64,profile:Hash64,lease:Hash64)->io::Result<bool> {
        self.permits_version(native,tip,epoch,profile,lease,3)
    }
    // The outer publication, payment or miner extension signs the policy
    // version. A V3 extension never follows an unlisted V4 duty.
    pub fn permits_version(&self,native:&dyn ConsensusApi,tip:Hash64,epoch:u64,profile:Hash64,lease:Hash64,version:u16)->io::Result<bool> {
        self.validate()?;kaspa_consensus_core::palw_fast_worker_v1::current(native,tip,epoch)?;
        let mut found=None;
        native.palw_tb1_read_schedule_state(tip,tip,&mut|state|{
            if found.is_some(){return Err(io::Error::new(io::ErrorKind::InvalidData,"successor scope callback repeated"));}
            let Some(row)=state.fast_cycle_lease(lease)? else{found=Some(false);return Ok(())};
            found=Some(Self::permits_lease_version(version,row.lease.version)
                &&row.profile.id()==profile&&row.lease.first_sequence>=self.first_sequence
                &&row.lease.end_sequence_exclusive<=self.end_sequence_exclusive
                &&successor_generation(state,self.initial_assignment,self.initial_authority,
                    row.lease.role_assignment,self.maximum_successor_generations)?.is_some());Ok(())
        })?;
        kaspa_consensus_core::palw_fast_worker_v1::current(native,tip,epoch)?;found.ok_or_else(||io::ErrorKind::WouldBlock.into())
    }
}
#[derive(Serialize,Deserialize,BorshSerialize,BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct PublicationSuccessorTermsV3 {
    pub version:u16,
    pub genesis:Hash64,
    pub profile:Hash64,
    pub base_configuration:Hash64,
    pub scope:SuccessorScopeV3,
}


#[derive(Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedPublicationSuccessorsV3 {
    pub terms:PublicationSuccessorTermsV3,
    pub verification_key_hex:String,
    pub signature_hex:String,
}
impl SignedPublicationSuccessorsV3 {
    pub fn verify(&self,payer:&libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey)->io::Result<()> {
        use libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature;
        let mut key=[0u8;2592];let mut signature=[0u8;4627];
        if self.verification_key_hex.len()!=2*key.len()||self.signature_hex.len()!=2*signature.len(){
            return Err(io::Error::new(io::ErrorKind::InvalidData,"invalid successor scope proof width"));
        }
        faster_hex::hex_decode(self.verification_key_hex.as_bytes(),&mut key).map_err(io::Error::other)?;
        faster_hex::hex_decode(self.signature_hex.as_bytes(),&mut signature).map_err(io::Error::other)?;
        if key.as_slice()!=payer.as_slice(){return Err(io::Error::new(io::ErrorKind::InvalidData,"successor scope is not signed by its original fee payer"));}
        kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(payer,&borsh::to_vec(&self.terms)?,PUBLICATION_SUCCESSOR_DOMAIN,&MLDSA87Signature::new(signature))
            .map_err(|_|io::Error::new(io::ErrorKind::InvalidData,"invalid finite successor publication scope signature"))
    }
}
#[derive(Serialize,Deserialize,BorshSerialize,BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct PaymentSuccessorTermsV3 {pub version:u16,pub genesis:Hash64,pub profile:Hash64,pub base_policy:Hash64,pub scope:SuccessorScopeV3}
#[derive(Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedPaymentSuccessorsV3 {pub terms:PaymentSuccessorTermsV3,pub signature_hex:String}
#[derive(Clone, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct CycleWorkerPolicyTermsV1 {
    pub version: u16,
    pub genesis: Hash64,
    pub consensus_params: kaspa_hashes::Hash,
    pub consensus_schedule: kaspa_hashes::Hash,
    pub profile: Hash64,
    pub holder: Hash64,
    pub not_before_daa: u64,
    pub expires_daa: u64,
    pub drain_until_daa: u64,
    pub first_sequence: u64,
    pub end_sequence_exclusive: u64,
    pub maximum_leases: u32,
    pub maximum_rounds: u32,
    pub maximum_actions: u32,
    pub maximum_signed_bytes: u64,
    pub maximum_private_bytes: u64,
    pub maximum_private_attempts_per_route: u8,
    pub maximum_pending_packets: u32,
}
#[derive(Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedCycleWorkerPolicyV1 {
    pub terms: CycleWorkerPolicyTermsV1,
    pub verification_key_hex: String,
    pub signature_hex: String,
}

impl CycleLeasePolicyTermsV1 {
    /// Borsh lease, seat index, owner signature and worker signature, without framing.
    pub const CONSENT_BYTES: usize = CycleLeaseV1::WIRE_BYTES + 1 + 2 * 4627;

    pub fn check_finite(&self)->io::Result<()> {
        if !matches!(self.version,1|CycleLeaseV1::INDEPENDENT|CycleLeaseV1::RESIDENT|CycleLeaseV1::CERTIFIED_SUCCESSOR)||[self.genesis,self.profile,self.owner,self.worker,self.initial_assignment,self.initial_authority,self.initial_source_anchor].contains(&Hash64::default())
            ||self.not_before_daa>=self.expires_daa||self.expires_daa>self.drain_until_daa||self.drain_until_daa==u64::MAX
            ||self.first_sequence>=self.end_sequence_exclusive||self.end_sequence_exclusive==u64::MAX
            ||self.cycles_per_lease==0||self.cycles_per_lease>kaspa_consensus_core::palw_fast_final600::cycle::MAX_LEASE_CYCLES
            ||self.maximum_leases==0||self.maximum_leases>256||self.maximum_successor_generations>=256
            ||self.maximum_exchange_attempts_per_peer==0||self.maximum_exchange_attempts_per_peer>20
            ||u64::from(self.maximum_leases).checked_mul(3).and_then(|n|n.checked_mul(u64::from(self.maximum_exchange_attempts_per_peer)))
                .and_then(|n|n.checked_mul(2*(Self::CONSENT_BYTES as u64+8))).is_none_or(|n|n>self.maximum_exchange_bytes)
            ||self.per_seat_exposure_sompi==0||self.per_seat_exposure_sompi.checked_mul(u64::from(self.maximum_leases)).is_none_or(|n|n>self.maximum_total_exposure_sompi)
            ||self.resources.0.contains(&0)||self.coverage_until_ms==0||self.coverage_until_ms==u64::MAX
            ||self.maximum_service_until_daa==0||self.maximum_service_until_daa>=self.maximum_evidence_until_daa||self.maximum_evidence_until_daa==u64::MAX {
            return Err(bad("cycle lease authority has no exact finite lineage, money, time or transport bound"));
        }
        self.phases.validate().map_err(bad)
    }
}
impl CycleWorkerPolicyTermsV1 {
    pub fn check_finite(&self)->io::Result<()> {
        if self.version!=1||[self.genesis,self.profile,self.holder].contains(&Hash64::default())
            ||self.not_before_daa>=self.expires_daa||self.expires_daa>self.drain_until_daa||self.drain_until_daa==u64::MAX
            ||self.first_sequence>=self.end_sequence_exclusive||self.end_sequence_exclusive-self.first_sequence>1120
            ||!(1..=256).contains(&self.maximum_leases)||!(1..=16384).contains(&self.maximum_rounds)
            ||self.maximum_actions==0||self.maximum_actions>131072||self.maximum_signed_bytes==0||self.maximum_private_bytes==0
            ||!(1..=5).contains(&self.maximum_private_attempts_per_route)||!(1..=256).contains(&self.maximum_pending_packets) {
            return Err(bad("worker authority has no finite native cycle, time, action or byte bound"));
        }Ok(())
    }
}
#[derive(Serialize,Deserialize,BorshSerialize,BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewRandomnessTermsV2 {
    pub version:u16,pub genesis:Hash64,pub consensus_params:kaspa_hashes::Hash,pub consensus_schedule:kaspa_hashes::Hash,
    pub profile:Hash64,pub holder:Hash64,pub base_authority:Hash64,pub purposes:Vec<u8>,
}
#[derive(Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedReviewRandomnessV2 {pub terms:ReviewRandomnessTermsV2,pub signature_hex:String}
impl ReviewRandomnessTermsV2 {
    pub fn check_finite(&self)->io::Result<()> {
        if self.version!=2||[self.genesis,self.profile,self.holder,self.base_authority].contains(&Hash64::default())
            ||self.purposes.is_empty()||self.purposes.len()>2||self.purposes.iter().enumerate().any(|(i,p)|*p>1||self.purposes[..i].contains(p)) {
            return Err(bad("review randomness must name its existing authority and exact independent purposes"));
        }Ok(())
    }
}
#[derive(Clone,PartialEq,Eq,BorshSerialize,BorshDeserialize)]
pub struct ResidentJobTrialV1 {pub template:Hash64,pub ordinal:u64,pub offer:kaspa_consensus_core::palw_fast_final600::offer::JobOfferV1}
impl JobTemplateV2 {
    /// Resolve only a lease on the certified successor chain for this
    /// template. Shared by the offline grant reader's selected-state check
    /// and the resident Job source before it freezes a trial.
    pub fn selected_lease(&self, state: &PalwChainStateV2, sequence: u64) -> io::Result<Option<FastCycleLeaseReceipt>> {
        use kaspa_consensus_core::palw_tb1::vss_public::successor_ready::CommonVssEpoch;
        use std::collections::BTreeSet;
        if !(self.base.first_sequence..self.base.end_sequence_exclusive).contains(&sequence) { return Ok(None); }
        let Some(initial) = state.fast_cycle_lease(self.base.lease)? else { return Ok(None) };
        if state.tb1_cohort_authority(initial.lease.role_assignment)? != Some(self.initial_authority) {
            return Err(bad("initial Job authority differs from its certified native lease"));
        }
        let Some(epoch) = CommonVssEpoch::from_state(state)? else { return Ok(None) };
        let mut assignment = initial.lease.role_assignment;
        let mut authority = self.initial_authority;
        let mut seen = BTreeSet::new();
        for generation in 0..=self.maximum_successor_generations {
            if !seen.insert(authority) { return Err(bad("native Job successor chain repeats an authority")); }
            if assignment == epoch.assignment && epoch.authority_id == Some(authority) {
                let mut selected = None;
                for lease in state.fast_cycle_leases()? {
                    if lease.lease.version != initial.lease.version || lease.profile.id() != self.base.profile || lease.closed()
                        || lease.lease.role_assignment != assignment || lease.lease.role_epoch != epoch.epoch_number
                        || !lease.lease.admits_sequence(sequence) { continue; }
                    if generation == 0 && lease.id() != self.base.lease { continue; }
                    if !state.fast_job_authority_active(&lease.lease)? { continue; }
                    if selected.replace(lease).is_some() {
                        return Err(bad("native successor has ambiguous authorized cycle leases"));
                    }
                }
                return Ok(selected);
            }
            if generation == self.maximum_successor_generations { break; }
            let Some(next) = state.tb1_cohort_successor(authority)? else { return Ok(None) };
            if next.contains(&Hash64::default()) || state.tb1_cohort_authority(next[0])? != Some(next[1]) {
                return Err(bad("Job successor edge lacks its exact certified key authority"));
            }
            assignment = next[0]; authority = next[1];
        }
        Ok(None)
    }
    pub fn id(&self)->io::Result<Hash64> {Ok(authority_id(JOB_ID_DOMAIN_V2,&borsh::to_vec(self)?))}
    pub fn check_finite(&self)->io::Result<usize> {
        let b=&self.base;
        let count=b.end_sequence_exclusive.checked_sub(b.first_sequence).and_then(|n|n.checked_mul(b.jobs_per_cycle))
            .and_then(|n|usize::try_from(n).ok()).ok_or_else(||bad("Job template extent overflow"))?;
        if self.version!=2||b.version!=1||[b.genesis,b.profile,b.worker_policy,b.lease,self.initial_authority].contains(&Hash64::default())
            ||self.maximum_successor_generations>=256||count==0||count>131072||count!=b.original_fee_inputs.len()||count!=self.review_fee_inputs.len()
            ||b.not_before_daa>=b.expires_daa||b.expires_daa==u64::MAX||b.maximum_total_reward_sompi==0||b.maximum_total_original_fees_sompi==0
            ||self.maximum_total_review_fees_sompi==0||b.w_job_max==0||b.original_fee.maximum_fee==0
            ||b.job.gc2.version!=kaspa_consensus_core::palw_gc2::registration::MINIMAL_REVIEW_VERSION {
            return Err(bad("minimal Job template has no finite trials, exact sources, money or successor scope"));
        }
        b.job.validate().map_err(bad)?;self.review.validate_draft()?;
        let mut points=std::collections::BTreeSet::new();
        for p in b.original_fee_inputs.iter().chain(&self.review_fee_inputs) {
            if p.transaction_id==Hash64::default()||*p==b.job.quote.funding_bond.0||*p==self.review.miner_bond.0||!points.insert((p.transaction_id,p.index)) {
                return Err(bad("Job template repeats or borrows protected original, review or Bond funding"));
            }
        }Ok(count)
    }
    pub fn draft(&self,network:Hash64,lease:Hash64,parent:Hash64,sequence:u64,slot:u64)->io::Result<ResidentJobTrialV1> {
        let b=&self.base;
        if !(b.first_sequence..b.end_sequence_exclusive).contains(&sequence)||slot>=b.jobs_per_cycle {
            return Err(bad("trial leaves its original finite cycle slots"));
        }
        let ordinal=(sequence-b.first_sequence).checked_mul(b.jobs_per_cycle).and_then(|n|n.checked_add(slot)).ok_or_else(||bad("trial ordinal overflow"))?;
        let i=usize::try_from(ordinal).map_err(bad)?;
        let mut job=b.job.clone();job.quote.quote_anchor=parent;
        let bytes=borsh::to_vec(&(b"resident-job-nonce/v1".as_slice(),self.id()?,sequence,slot,job.nonce))?;
        let nonce=blake2b_simd::blake2b(&bytes);job.nonce.copy_from_slice(&nonce.as_bytes()[..32]);
        let mut original_fee=b.original_fee.clone();original_fee.input=*b.original_fee_inputs.get(i).ok_or_else(||bad("Original fee ordinal missing"))?;
        let mut review=self.review;review.snapshot_parent=parent;review.candidate_snapshot=Hash64::default();
        review.fee_input=*self.review_fee_inputs.get(i).ok_or_else(||bad("service fee ordinal missing"))?;
        Ok(ResidentJobTrialV1{template:self.id()?,ordinal,offer:kaspa_consensus_core::palw_fast_final600::offer::JobOfferV1 {
            version:2,network,profile:b.profile,lease,source_anchor:parent,cycle_sequence:sequence,job,original_fee,review:Some(review),
        }})
    }
    pub fn check_trial(&self,trial:&ResidentJobTrialV1,network:Hash64)->io::Result<()> {
        if self.base.jobs_per_cycle==0{return Err(bad("Job template has no cycle slots"));}
        let sequence=self.base.first_sequence.checked_add(trial.ordinal/self.base.jobs_per_cycle).ok_or_else(||bad("trial sequence overflow"))?;
        let mut expected=self.draft(network,trial.offer.lease,trial.offer.source_anchor,sequence,trial.ordinal%self.base.jobs_per_cycle)?;
        let economics=trial.offer.job.economics.ok_or_else(||bad("trial lost frozen economics"))?;
        if economics.w_job_max!=self.base.w_job_max||economics.reserved_reward>self.base.maximum_total_reward_sompi {
            return Err(bad("trial exceeds its originally signed work or reward authority"));
        }
        freeze_job_economics(&mut expected.offer,economics);
        expected.offer.review.as_mut().ok_or_else(||bad("trial lost minimal review"))?.candidate_snapshot=
            trial.offer.review.ok_or_else(||bad("trial lost minimal review"))?.candidate_snapshot;
        if expected!=*trial{return Err(bad("retained Job trial changes its exact template or signed native snapshot"));}Ok(())
    }
}
impl SignedJobTemplateV1 {
    pub fn minimal(&self)->io::Result<JobTemplateV2> {
        use libcrux_ml_dsa::ml_dsa_87::{MLDSA87VerificationKey,MLDSA87Signature};
        if self.body.len()>1<<20{return Err(bad("Job template body exceeds wire bound"));}
        let t:JobTemplateV2=borsh::from_slice(&self.body)?;t.check_finite()?;
        if borsh::to_vec(&t)?!=self.body||self.keys[0]!=t.base.job.owner||self.keys[2]!=t.base.original_fee.payer_key {
            return Err(bad("Job template changes canonical body or explicit input/fee owner"));
        }
        for i in 0..3 {
            kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(&MLDSA87VerificationKey::new(self.keys[i]),&self.body,JOB_DOMAINS_V2[i],&MLDSA87Signature::new(self.signatures[i]))
                .map_err(|_|bad("invalid three-owner minimal Job template signature"))?;
        }Ok(t)
    }
}

pub fn freeze_job_economics(offer: &mut kaspa_consensus_core::palw_fast_final600::offer::JobOfferV1, economics: kaspa_consensus_core::palw_minimal_economics_v1::FrozenJobEconomicsV1) {
    offer.job.economics = Some(economics);
    offer.job.target = economics.target33();
    offer.job.difficulty = economics.target_snapshot;
    offer.job.accounting = economics.id();
    offer.job.quote.limits.max_reward = economics.reserved_reward;
    if offer.version == 2 {
        offer.job.gc2.expiry_policy = kaspa_consensus_core::palw_fast_final600::registration::minimal_expiry_commitment(
            offer.profile, offer.job.deadline_exclusive_daa, &offer.job.quote,
            offer.job.court, offer.job.local, offer.job.split);
    }
}

pub use kaspa_consensus_core::palw_fast_worker_v1::lease_source::CycleLeaseSourceFactsV1;
#[derive(Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InitialLeasePreviewV1 {
    pub profile:kaspa_consensus_core::palw_fast_final600::FastFinalProfileV1,
    pub policy:CycleLeasePolicyTermsV1,pub source:CycleLeaseSourceFactsV1,
    /// Only a V4 preview carries this observation. The native reader and CLI
    /// independently reconstruct it from the certificate's selected state.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "read_certified_floor")]
    pub certified_start_floor: Option<u64>,
    #[serde(default)] pub derived_lease:Option<CycleLeaseV1>,
}

fn read_certified_floor<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<u64>, D::Error> {
    // An omitted legacy field is valid, but explicit null must never be
    // silently reinterpreted as a missing field in an older document.
    <u64 as Deserialize>::deserialize(input).map(Some)
}

impl CycleLeasePolicyTermsV1 {
    /// A deterministic preview, never native acceptance. The resident obtains
    /// these facts through its authenticated historical-state callback.
    pub fn from_source(&self,profile:&kaspa_consensus_core::palw_fast_final600::FastFinalProfileV1,
        source:&CycleLeaseSourceFactsV1)->io::Result<Option<CycleLeaseV1>> {
        self.derive_lease(profile, source, None)
    }

    /// Use the authenticated certificate floor, never a later tip's free range.
    pub fn from_certified_source(
        &self,
        profile: &kaspa_consensus_core::palw_fast_final600::FastFinalProfileV1,
        source: &CycleLeaseSourceFactsV1,
        start_floor: u64,
    ) -> io::Result<Option<CycleLeaseV1>> {
        self.derive_lease(profile, source, Some(start_floor))
    }

    fn lease_window(&self, sequence: u64, certified_floor: Option<u64>) -> io::Result<Option<(u64, u64)>> {
        let earliest = sequence.checked_add(kaspa_consensus_core::palw_fast_final600::PREPARED_CYCLES_AHEAD + 2)
            .ok_or_else(|| bad("lease sequence overflow"))?;
        let floor = match (self.version, certified_floor) {
            (CycleLeaseV1::CERTIFIED_SUCCESSOR, Some(n)) if n >= earliest && n != u64::MAX => n,
            (CycleLeaseV1::CERTIFIED_SUCCESSOR, _) => return Err(bad("invalid or missing certificate sequence floor")),
            (_, Some(_)) => return Err(bad("legacy lease cannot use a certificate sequence floor")),
            (_, None) => earliest,
        };
        let first = floor.max(self.first_sequence);
        if self.version == CycleLeaseV1::CERTIFIED_SUCCESSOR && first >= self.end_sequence_exclusive {
            return Ok(None);
        }
        let end = first.checked_add(self.cycles_per_lease)
            .ok_or_else(|| bad("lease cycle range overflow"))?.min(self.end_sequence_exclusive);
        Ok((first < end).then_some((first, end)))
    }

    fn derive_lease(
        &self,
        profile: &kaspa_consensus_core::palw_fast_final600::FastFinalProfileV1,
        source: &CycleLeaseSourceFactsV1,
        certified_floor: Option<u64>,
    ) -> io::Result<Option<CycleLeaseV1>> {
        self.check_finite()?;
        if profile.id()!=self.profile||!profile.active_at(source.source_daa_score)||source.source_anchor==Hash64::default()
            ||source.original_service_until_exclusive_daa>self.maximum_service_until_daa
            ||source.original_evidence_until_exclusive_daa>self.maximum_evidence_until_daa {
            return Err(bad("lease source differs from adopted profile, active time or original retention authority"));
        }
        if self.version == CycleLeaseV1::CERTIFIED_SUCCESSOR
            && ((source.role_assignment == self.initial_assignment) != (source.source_anchor == self.initial_source_anchor)
                || source.role_epoch == 0 || source.source_daa_score >= source.original_service_until_exclusive_daa)
        {
            return Err(bad("certified lease source changes its signed initial assignment, certificate or service horizon"));
        }
        let Some((first, end)) = self.lease_window(source.source_cycle_sequence, certified_floor)? else { return Ok(None) };
        let mut lease=CycleLeaseV1{version:self.version,network:profile.network,profile:profile.id(),source_anchor:source.source_anchor,
            role_assignment:source.role_assignment,role_epoch:source.role_epoch,first_sequence:first,end_sequence_exclusive:end,
            operational_keys:source.operational_keys,funding_intent:Default::default(),capacity_reservation:Default::default(),
            resources:self.resources,per_seat_exposure_sompi:self.per_seat_exposure_sompi,phases:self.phases,
            original_service_until_exclusive_daa:source.original_service_until_exclusive_daa,
            original_evidence_until_exclusive_daa:source.original_evidence_until_exclusive_daa,coverage_until_ms:self.coverage_until_ms};
        lease.seal_intents();lease.validate(profile).map_err(bad)?;Ok(Some(lease))
    }
}
#[cfg(test)]
mod certified_preview;

impl InitialLeasePreviewV1 {
    pub fn lease(&self)->io::Result<CycleLeaseV1> {
        if self.source.source_anchor!=self.policy.initial_source_anchor||self.source.role_assignment!=self.policy.initial_assignment {
            return Err(bad("initial lease preview changes the explicitly signed initial source or assignment"));
        }
        let lease = match self.certified_start_floor {
            Some(floor) => self.policy.from_certified_source(&self.profile, &self.source, floor),
            None => self.policy.from_source(&self.profile, &self.source),
        }?.ok_or_else(|| bad("initial lease leaves its finite sequence allowance"))?;
        if self.derived_lease.is_some_and(|given|given!=lease){return Err(bad("initial lease preview changes its deterministically derived native body"));}
        Ok(lease)
    }
}

#[derive(Clone,Copy,PartialEq,Eq,Serialize,Deserialize,BorshSerialize,BorshDeserialize)]
#[serde(rename_all="snake_case")]
pub enum ResidentMiningPurposeV2 {
    Exec, Final, Supply, Original, WorkFault,
    // Append only. Neither Final nor an old fee-plan token covers an award.
    Award { max_requests: u16, session_max_requests: u16 },
}
impl ResidentMiningPurposeV2 {
    pub fn for_kind(kind:u8)->Option<Self>{match kind{0=>Some(Self::Exec),1=>Some(Self::Final),2=>Some(Self::Supply),3=>Some(Self::Original),4=>Some(Self::WorkFault),_=>None}}
}
#[derive(Serialize,Deserialize,BorshSerialize,BorshDeserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub struct ResidentMiningSettingsV2 {
    pub version:u16,pub genesis:Hash64,pub profile:Hash64,pub packet_name:String,pub leases:Vec<Hash64>,
    pub maximum_groups:u32,pub maximum_retained_bytes:u64,pub maximum_group_fee_sompi:u64,
    pub purposes:Vec<ResidentMiningPurposeV2>,pub maximum_tracked_claims:u32,
}
impl ResidentMiningSettingsV2 {
    pub fn award_limits(&self) -> Option<(u16, u16)> {
        self.purposes.iter().find_map(|purpose| match *purpose {
            ResidentMiningPurposeV2::Award { max_requests, session_max_requests } => Some((max_requests, session_max_requests)),
            _ => None,
        })
    }
    pub fn validate(&self)->io::Result<()> {
        if self.version!=2||self.genesis==Hash64::default()||self.profile==Hash64::default()
            ||self.packet_name.len()>128||!self.packet_name.ends_with(".json")
            ||!self.packet_name.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'-'|b'.'|b'_'))
            ||self.leases.is_empty()||self.leases.len()>512||self.leases.iter().enumerate().any(|(i,id)|*id==Hash64::default()||self.leases[..i].contains(id))
            ||self.maximum_groups==0||self.maximum_groups>4096||self.maximum_retained_bytes==0||self.maximum_retained_bytes>1<<30||self.maximum_group_fee_sompi==0
            ||self.purposes.is_empty()||self.purposes.len()>6
            ||self.purposes.iter().filter(|p|matches!(p,ResidentMiningPurposeV2::Award{..})).count()>1
            ||self.award_limits().is_some_and(|(job,session)| job==0 || session==0)||self.purposes.iter().enumerate().any(|(i,p)|self.purposes[..i].contains(p))
            ||self.maximum_tracked_claims>256||(self.purposes.contains(&ResidentMiningPurposeV2::WorkFault)&&self.maximum_tracked_claims==0) {
            return Err(bad("resident publication lacks exact initial leases, finite amounts or purposes"));
        }Ok(())
    }
    pub fn configuration_id(&self,params:kaspa_hashes::Hash,schedule:kaspa_hashes::Hash)->io::Result<Hash64> {
        self.validate()?;
        Ok(authority_id(b"",&borsh::to_vec(&(b"MISAKA/resident-mining-publication/v2".as_slice(),params,schedule,self))?))
    }
}

#[derive(Serialize,Deserialize,BorshSerialize,BorshDeserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub struct MinimalCollectorSettingsV2 {
    pub version:u16,pub genesis:Hash64,pub profile:Hash64,pub maximum_packets:u32,pub maximum_bytes:u64,
}
impl MinimalCollectorSettingsV2 {
    pub fn validate(&self)->io::Result<()> {
        if self.version!=2||[self.genesis,self.profile].contains(&Hash64::default())||self.maximum_packets==0||self.maximum_packets>4096
            ||self.maximum_bytes<kaspa_consensus_core::palw_minimal_review_v1::MAX_APPROVAL_BYTES as u64||self.maximum_bytes>64<<20 {
            return Err(bad("minimal collector lacks exact profile and finite packet/byte limits"));
        }Ok(())
    }
    pub fn configuration_id(&self,params:kaspa_hashes::Hash,schedule:kaspa_hashes::Hash)->io::Result<Hash64> {
        self.validate()?;
        Ok(authority_id(b"",&borsh::to_vec(&(b"MISAKA/minimal-review-collector/v2".as_slice(),params,schedule,self))?))
    }
}
#[derive(Serialize,Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub struct MinimalGatewaySettingsV1 {
    pub version:u16,pub genesis:Hash64,pub profile:Hash64,pub collectors:Vec<std::net::SocketAddr>,
}
impl MinimalGatewaySettingsV1 {
    pub fn validate(&self,version:u16)->io::Result<()> {
        if self.version!=version||[self.genesis,self.profile].contains(&Hash64::default())||self.collectors.is_empty()||self.collectors.len()>4
            ||self.collectors.iter().enumerate().any(|(i,a)|!a.ip().is_loopback()||a.port()==0||self.collectors[..i].contains(a)) {
            return Err(bad("minimal gateway requires exact profile and bounded independent loopback collectors"));
        }Ok(())
    }
}
