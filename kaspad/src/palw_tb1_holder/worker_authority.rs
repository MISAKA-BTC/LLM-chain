//! Finite key-scoped authority for positive replay signatures. It authorizes
//! neither fees nor native selection; the native worker supplies the exact duty.
use super::successor_exchange::{
    funding::{action_journal, bounded_packet},
    retain_once,
};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_consensus_core::{Hash64, api::ConsensusApi, config::params::Params};
use kaspa_hashes::Hash;
use libcrux_ml_dsa::ml_dsa_87;
use misaka_palw_remote::tb1_exposure::gc2_panel_vote::{
    SignedPanelVoteV2, WorkerVoteScopeV1, poll_local_vote_with_authority, worker_configuration_id,
};
use std::{collections::BTreeMap, io, path::Path};

const DOMAIN: &[u8] = b"MISAKA/autonomous-worker-policy/v1";
const MINIMAL_DOMAIN: &[u8] = b"MISAKA/autonomous-minimal-review-worker-policy/v2";
const MINER_DOMAIN: &[u8] = b"MISAKA/autonomous-minimal-owner-worker-policy/v2";
const MAX_DUTIES: usize = 4096;
const WIRE_BYTES: u64 = (4 + 2 * 64 + SignedPanelVoteV2::BYTES) as u64;

#[derive(Clone, serde::Deserialize, serde::Serialize, BorshDeserialize, BorshSerialize)]
#[serde(deny_unknown_fields)]
struct Terms {
    version: u16,
    network: Hash64,
    genesis: Hash64,
    consensus_params: Hash,
    consensus_schedule: Hash,
    gc2_profile: Hash64,
    fast_final_profile: Option<Hash64>,
    worker: Hash64,
    worker_configuration: Hash64,
    not_before_daa: u64,
    expires_daa: u64,
    drain_until_daa: u64,
    maximum_duties: u32,
    maximum_signed_bytes: u64,
    maximum_retry_bytes: u64,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Signed {
    terms: Terms,
    verification_key_hex: String,
    signature_hex: String,
}

#[derive(Clone, Debug, PartialEq, Eq, BorshDeserialize, BorshSerialize)]
struct Duty {
    id: Hash64,
    binding: Hash64,
    admitted_daa: u64,
    tip: Hash64,
    import_epoch: u64,
}

pub(super) struct Authority {
    policy: Option<Policy>,
}
struct Policy {
    terms: Terms,
    id: Hash64,
    duties: BTreeMap<Hash64, Duty>,
}

fn invalid(s: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn digest(raw: &[u8]) -> Hash64 {
    Hash64::from_bytes(*blake2b_simd::blake2b(raw).as_array())
}
fn hex<const N: usize>(raw: &str) -> io::Result<[u8; N]> {
    if raw.len() != 2 * N || !raw.bytes().all(|v| v.is_ascii_hexdigit()) {
        return Err(invalid("invalid worker policy signature/key size"));
    }
    let mut out = [0; N];
    for (i, pair) in raw.as_bytes().chunks_exact(2).enumerate() {
        let n = |c: u8| if c <= b'9' { c - b'0' } else { c.to_ascii_lowercase() - b'a' + 10 };
        out[i] = n(pair[0]) * 16 + n(pair[1]);
    }
    Ok(out)
}
impl Terms {
    fn wire_bytes(&self) -> u64 {
        if self.version == 3 {
            self.maximum_signed_bytes.checked_div(u64::from(self.maximum_duties)).unwrap_or(0)
        } else if self.version == 2 {
            (8 + kaspa_consensus_core::palw_minimal_review_v1::MAX_APPROVAL_BYTES) as u64
        } else { WIRE_BYTES }
    }
    fn check(&self, params: &Params) -> io::Result<()> {
        let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            params.net.to_string().as_bytes(),
            Some(params.genesis.hash),
        );
        if !matches!(self.version, 1 | 2 | 3)
            || self.version >= 2 && self.fast_final_profile.is_none()
            || self.version == 3 && params.palw_fast_final600.and_then(|p|p.meter).is_none_or(|m|
                self.wire_bytes() < u64::from(m.max_facts_bytes) + kaspa_consensus_core::palw_minimal_review_v1::MAX_APPROVAL_BYTES as u64 + 20)
            || self.network != network
            || self.genesis != params.genesis.hash
            || self.consensus_params != params.consensus_params_id()
            || self.consensus_schedule != params.consensus_schedule_id()
            || Some(self.gc2_profile) != params.isolated_gc2_profile().map(|p| p.id())
            || self.fast_final_profile != params.palw_fast_final600.map(|p| p.id())
            || self.worker == Hash64::default()
            || self.worker_configuration == Hash64::default()
            || self.not_before_daa >= self.expires_daa
            || self.expires_daa > self.drain_until_daa
            || self.drain_until_daa == u64::MAX
            || self.maximum_duties == 0
            || self.maximum_duties as usize > MAX_DUTIES
            || self.maximum_signed_bytes < self.wire_bytes()
            || self.maximum_signed_bytes.checked_mul(20).is_none_or(|n| n > self.maximum_retry_bytes)
        {
            return Err(invalid("worker authority has a different profile, principal, finite clock or byte budget"));
        }
        Ok(())
    }
}
impl Authority {
    pub(super) fn open(root: &Path, params: &Params) -> io::Result<Self> {
        Self::open_kind(root, params, 1)
    }
    pub(super) fn open_minimal(root: &Path, params: &Params) -> io::Result<Self> {
        Self::open_kind(root, params, 2)
    }
    pub(super) fn open_miner(root:&Path,params:&Params)->io::Result<Self>{Self::open_kind(root,params,3)}
    fn open_kind(root: &Path, params: &Params, kind:u16) -> io::Result<Self> {
        let (settings, filename, domain, version) = match kind {
            3=>("minimal-miner-worker.json","autonomous-minimal-owner-policy-v2.json",MINER_DOMAIN,3),
            2=>("minimal-review-worker.json", "autonomous-minimal-review-policy-v2.json", MINIMAL_DOMAIN, 2),
            _=>("gc2-panel-worker.json", "autonomous-worker-policy-v1.json", DOMAIN, 1),
        };
        let worker = bounded_packet(&root.join(settings), 8192)?;
        let raw = bounded_packet(&root.join(filename), 32 << 10)?;
        let Some(raw) = raw else {
            if params.palw_fast_final600.is_some() && worker.is_some() {
                return Err(invalid("FastFinal600 replay worker requires its signed finite operation policy"));
            }
            return Ok(Self { policy: None });
        };
        let signed: Signed = serde_json::from_slice(&raw)?;
        signed.terms.check(params)?;
        if signed.terms.version != version { return Err(invalid("worker policy is for a different signing purpose")); }
        if worker.as_ref().map(|raw| worker_configuration_id(raw)) != Some(signed.terms.worker_configuration) {
            return Err(invalid("worker operation authority differs from exact configured replay settings"));
        }
        let key = ml_dsa_87::MLDSA87VerificationKey::new(hex::<2592>(&signed.verification_key_hex)?);
        let signature = ml_dsa_87::MLDSA87Signature::new(hex::<4627>(&signed.signature_hex)?);
        if kaspa_hashes::blake2b_512_address_payload(key.as_slice()) != signed.terms.worker {
            return Err(invalid("worker policy principal differs"));
        }
        let body = borsh::to_vec(&signed.terms)?;
        ml_dsa_87::portable::verify(&key, &body, domain, &signature).map_err(|_| invalid("invalid worker policy signature"))?;
        let id = digest(&[domain, body.as_slice()].concat());
        retain_once(root, &format!("autonomous-worker-policy-{id}"), &[body.as_slice(), signature.as_ref()].concat())?;
        let mut policy = Policy { terms: signed.terms, id, duties: BTreeMap::new() };
        let mut missing = false;
        for index in 0..policy.terms.maximum_duties {
            match bounded_packet(&root.join(format!("autonomous-worker-duty-{id}-{index}")), 512)? {
                Some(raw) => {
                    if missing {
                        return Err(invalid("SigningStateUncertain: worker duty journal has a gap"));
                    }
                    let duty: Duty = borsh::from_slice(&raw)?;
                    policy.check_new(&duty)?;
                    policy.duties.insert(duty.id, duty);
                }
                None => missing = true,
            }
        }
        Ok(Self { policy: Some(policy) })
    }

    pub(super) fn poll(
        &mut self,
        native: &dyn ConsensusApi,
        params: &Params,
        tip: Hash64,
        slot: Hash64,
        root: &Path,
    ) -> io::Result<Option<SignedPanelVoteV2>> {
        poll_local_vote_with_authority(native, params, tip, slot, root, &mut |scope| {
            if let Some(policy) = &mut self.policy {
                if policy.terms.version != 1 { return Err(invalid("minimal authority cannot authorize P2 signatures")); }
                policy.reserve(root, params, scope)
            } else if params.palw_fast_final600.is_some() {
                Err(invalid("FastFinal600 worker cannot sign without finite authority"))
            } else {
                Ok(())
            }
        })
    }

    pub(super) fn poll_minimal(
        &mut self, native: &dyn ConsensusApi, params: &Params, tip: Hash64,
        claim: Hash64, role: kaspa_consensus_core::palw_minimal_review_v1::ReviewRoleV1, root: &Path,
    ) -> io::Result<Option<misaka_palw_remote::tb1_exposure::minimal_review_vote::SignedMinimalApprovalV1>> {
        misaka_palw_remote::tb1_exposure::minimal_review_vote::poll_local_approval(
            native, params, tip, claim, role, root, &mut |scope| {
                let policy = self.policy.as_mut().ok_or_else(|| invalid("minimal replay requires finite signed authority"))?;
                if policy.terms.version != 2 || scope.signed_bytes.checked_add(8).is_none_or(|n| n > policy.terms.wire_bytes()) {
                    return Err(invalid("minimal replay exceeds its explicit purpose or signed byte authority"));
                }
                policy.reserve(root, params, &WorkerVoteScopeV1 {
                    worker_configuration: scope.worker_configuration, duty: scope.duty, binding: scope.binding,
                    worker_key: scope.worker_key, admitted_daa: scope.admitted_daa, tip: scope.tip, import_epoch: scope.import_epoch,
                })
            },
        )
    }
    pub(super) fn poll_miner(&mut self,native:&dyn ConsensusApi,params:&Params,tip:Hash64,claim:Hash64,root:&Path)
        ->io::Result<Option<misaka_palw_remote::tb1_exposure::minimal_miner_vote::SignedMinerAdmissionV1>>{
        misaka_palw_remote::tb1_exposure::minimal_miner_vote::poll_local_miner_admission(native,params,tip,claim,root,&mut|scope|{
            let policy=self.policy.as_mut().ok_or_else(||invalid("Original accounting requires finite owner authority"))?;
            if policy.terms.version!=3||scope.signed_bytes.checked_add(8).is_none_or(|n|n>policy.terms.wire_bytes()){
                return Err(invalid("Original accounting exceeds its explicit signing purpose or budget"));
            }
            policy.reserve(root,params,&WorkerVoteScopeV1{worker_configuration:scope.worker_configuration,duty:scope.duty,
                binding:scope.binding,worker_key:scope.worker_key,admitted_daa:scope.admitted_daa,tip:scope.tip,import_epoch:scope.import_epoch})
        })
    }
    pub(super) fn reserve_miner_send(&self,root:&Path,payload:&[u8],now:u64)->io::Result<bool>{
        let policy=self.policy.as_ref().ok_or_else(||invalid("Original accounting retry lacks authority"))?;
        if policy.terms.version!=3||payload.len()as u64>policy.terms.wire_bytes(){return Err(invalid("Original accounting retry changes purpose or bound"));}
        Ok(action_journal::reserve_worker_send(root,payload,now)?==action_journal::SendPermit::Ready)
    }
    pub(super) fn reserve_minimal_send(&self, root: &Path, payload: &[u8], now: u64) -> io::Result<bool> {
        let policy = self.policy.as_ref().ok_or_else(|| invalid("minimal retry lacks signed authority"))?;
        if policy.terms.version != 2 || payload.len() as u64 > policy.terms.wire_bytes() {
            return Err(invalid("minimal retry has different purpose or exceeds byte authority"));
        }
        Ok(action_journal::reserve_worker_send(root, payload, now)? == action_journal::SendPermit::Ready)
    }

    pub(super) fn reserve_send(
        &self,
        root: &Path,
        profile: Hash64,
        slot: Hash64,
        vote: &SignedPanelVoteV2,
        now: u64,
    ) -> io::Result<bool> {
        let mut bytes = b"TGC6".to_vec();
        bytes.extend_from_slice(profile.as_byte_slice());
        bytes.extend_from_slice(slot.as_byte_slice());
        bytes.extend_from_slice(&borsh::to_vec(vote)?);
        Ok(action_journal::reserve_worker_send(root, &bytes, now)? == action_journal::SendPermit::Ready)
    }
}
impl Policy {
    fn check_new(&self, duty: &Duty) -> io::Result<()> {
        if duty.id == Hash64::default()
            || duty.binding == Hash64::default()
            || self.duties.contains_key(&duty.id)
            || !(self.terms.not_before_daa..self.terms.expires_daa).contains(&duty.admitted_daa)
            || self.duties.len() >= self.terms.maximum_duties as usize
            || (self.duties.len() as u64 + 1).checked_mul(self.terms.wire_bytes()).is_none_or(|n| n > self.terms.maximum_signed_bytes)
        {
            return Err(invalid("worker duty exceeds finite authority or duplicates an existing duty"));
        }
        Ok(())
    }
    fn reserve(&mut self, root: &Path, params: &Params, scope: &WorkerVoteScopeV1) -> io::Result<()> {
        self.terms.check(params)?;
        self.reserve_scope(root, scope)
    }

    fn reserve_scope(&mut self, root: &Path, scope: &WorkerVoteScopeV1) -> io::Result<()> {
        if self.terms.worker_configuration != scope.worker_configuration
            || self.terms.worker != kaspa_hashes::blake2b_512_address_payload(&scope.worker_key)
            || scope.admitted_daa > self.terms.drain_until_daa
        {
            return Err(invalid("worker key, settings or drain interval differs from signed authority"));
        }
        if let Some(old) = self.duties.get(&scope.duty) {
            return if old.binding == scope.binding {
                Ok(())
            } else {
                Err(invalid("SigningStateUncertain: selected replay duty changed"))
            };
        }
        let duty = Duty {
            id: scope.duty,
            binding: scope.binding,
            admitted_daa: scope.admitted_daa,
            tip: scope.tip,
            import_epoch: scope.import_epoch,
        };
        self.check_new(&duty)?;
        retain_once(root, &format!("autonomous-worker-duty-{}-{}", self.id, self.duties.len()), &borsh::to_vec(&duty)?)?;
        self.duties.insert(duty.id, duty);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn worker_scope_budget_recovery_expiry_and_fork_conflict() {
        let root = tempfile::tempdir().unwrap();
        let h = Hash64::from_u64_word;
        let key = ml_dsa_87::generate_key_pair([71; 32]);
        let terms = Terms {
            version: 1,
            network: h(1),
            genesis: h(2),
            consensus_params: Default::default(),
            consensus_schedule: Default::default(),
            gc2_profile: h(3),
            fast_final_profile: Some(h(4)),
            worker: kaspa_hashes::blake2b_512_address_payload(key.verification_key.as_slice()),
            worker_configuration: h(5),
            not_before_daa: 10,
            expires_daa: 20,
            drain_until_daa: 30,
            maximum_duties: 1,
            maximum_signed_bytes: WIRE_BYTES,
            maximum_retry_bytes: 20 * WIRE_BYTES,
        };
        let mut policy = Policy { terms, id: h(6), duties: BTreeMap::new() };
        let mut scope = WorkerVoteScopeV1 {
            worker_configuration: h(5),
            duty: h(7),
            binding: h(8),
            worker_key: *key.verification_key.as_ref(),
            admitted_daa: 10,
            tip: h(9),
            import_epoch: 0,
        };
        policy.reserve_scope(root.path(), &scope).unwrap();
        let bytes = std::fs::read(root.path().join(format!("autonomous-worker-duty-{}-0", h(6)))).unwrap();
        policy.duties.clear();
        let row: Duty = borsh::from_slice(&bytes).unwrap();
        policy.check_new(&row).unwrap();
        policy.duties.insert(row.id, row);
        scope.admitted_daa = 25;
        policy.reserve_scope(root.path(), &scope).unwrap();
        scope.binding = h(10);
        assert!(policy.reserve_scope(root.path(), &scope).is_err());
        scope.binding = h(8);
        scope.duty = h(11);
        assert!(policy.reserve_scope(root.path(), &scope).is_err());
        scope.admitted_daa = 11;
        assert!(policy.reserve_scope(root.path(), &scope).is_err());
        scope.duty = h(7);
        scope.worker_key[0] ^= 1;
        assert!(policy.reserve_scope(root.path(), &scope).is_err());
        scope.worker_key[0] ^= 1;
        scope.admitted_daa = 31;
        assert!(policy.reserve_scope(root.path(), &scope).is_err());
    }
}
