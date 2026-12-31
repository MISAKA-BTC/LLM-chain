//! A finite local operational mandate in addition to the native eight-key lease.
use super::super::{funding::bounded_packet, retain_once};
use super::{bad, digest};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    palw_fast_final600::{ExecutionRoundRefV2, PurposeV2},
};
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87Signature, MLDSA87VerificationKey};
#[cfg(test)]
use misaka_palw_remote::tb1_exposure::resident_authority::ReviewRandomnessTermsV2 as ReviewPermitTermsV2;
use misaka_palw_remote::tb1_exposure::resident_authority::{
    CycleWorkerPolicyTermsV1 as Terms, SignedCycleWorkerPolicyV1 as Signed, SignedReviewRandomnessV2 as ReviewPermitV2,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::Path,
};
const DOMAIN: &[u8] = b"MISAKA/PALW/FastFinal600/resident-worker-policy/v1";
const MAX_ACTIONS: usize = 131072;
const REVIEW_DOMAIN: &[u8] = b"MISAKA/PALW/MinimalGC2/randomness-worker-policy/v2";
fn read_review_permit(root: &Path, base: &Terms, id: Hash64, key: &MLDSA87VerificationKey) -> io::Result<Vec<u8>> {
    let Some(raw) = bounded_packet(&root.join("fast-review-randomness-policy-v2.json"), 16384)? else { return Ok(Vec::new()) };
    let permit: ReviewPermitV2 = serde_json::from_slice(&raw)?;
    let t = &permit.terms;
    if t.version != 2
        || t.genesis != base.genesis
        || t.consensus_params != base.consensus_params
        || t.consensus_schedule != base.consensus_schedule
        || t.profile != base.profile
        || t.holder != base.holder
        || t.base_authority != id
        || t.purposes.is_empty()
        || t.purposes.len() > 2
        || t.purposes.iter().enumerate().any(|(i, p)| *p > 1 || t.purposes[..i].contains(p))
    {
        return Err(bad("independent randomness permit changes its exact base authority or roles"));
    }
    let body = borsh::to_vec(t)?;
    let signature = MLDSA87Signature::new(hex::<4627>(&permit.signature_hex)?);
    ml_dsa_87::portable::verify(key, &body, REVIEW_DOMAIN, &signature)
        .map_err(|_| bad("invalid independent randomness purpose signature"))?;
    retain_once(root, &format!("fast-review-randomness-authority-v2-{id}"), &[body.as_slice(), signature.as_slice()].concat())?;
    Ok(permit.terms.purposes)
}
#[derive(Clone, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct Round {
    lease: Hash64,
    sequence: u64,
    purpose: u8,
    round: Hash64,
}
#[derive(Clone, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct ReviewRound {
    claim: Hash64,
    duty: Round,
}
#[derive(Clone, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct Action {
    id: Hash64,
    binding: Hash64,
    signed_bytes: u64,
    private_bytes: u64,
}
pub(super) struct Authority {
    pub terms: Terms,
    id: Hash64,
    rounds: Vec<Round>,
    review_rounds: Vec<ReviewRound>,
    review_purposes: Vec<u8>,
    actions: BTreeMap<Hash64, Action>,
    signed_bytes: u64,
    private_bytes: u64,
}
pub(super) fn hex<const N: usize>(raw: &str) -> io::Result<[u8; N]> {
    if raw.len() != N * 2 {
        return Err(bad("invalid fixed-size authority hexadecimal"));
    }
    let mut out = [0; N];
    for (i, pair) in raw.as_bytes().chunks_exact(2).enumerate() {
        let digit = |n: u8| -> io::Result<u8> {
            match n {
                b'0'..=b'9' => Ok(n - b'0'),
                b'a'..=b'f' => Ok(n - b'a' + 10),
                b'A'..=b'F' => Ok(n - b'A' + 10),
                _ => Err(bad("invalid authority hexadecimal")),
            }
        };
        out[i] = digit(pair[0])? * 16 + digit(pair[1])?;
    }
    Ok(out)
}
trait LocalWorkerTerms {
    fn validate(&self, params: &Params, key: &MLDSA87VerificationKey) -> io::Result<()>;
}
impl LocalWorkerTerms for Terms {
    fn validate(&self, params: &Params, key: &MLDSA87VerificationKey) -> io::Result<()> {
        self.check_finite()?;
        if self.version != 1
            || self.genesis != params.genesis.hash
            || self.consensus_params != params.consensus_params_id()
            || self.consensus_schedule != params.consensus_schedule_id()
            || params.palw_fast_final600.map(|p| p.id()) != Some(self.profile)
            || self.holder != kaspa_hashes::blake2b_512_address_payload(key.as_ref())
            || self.not_before_daa >= self.expires_daa
            || self.expires_daa > self.drain_until_daa
            || self.drain_until_daa == u64::MAX
            || self.first_sequence >= self.end_sequence_exclusive
            || self.end_sequence_exclusive - self.first_sequence > 1120
            || !(1..=256).contains(&self.maximum_leases)
            || !(1..=16384).contains(&self.maximum_rounds)
            || self.maximum_actions == 0
            || self.maximum_actions as usize > MAX_ACTIONS
            || self.maximum_signed_bytes == 0
            || self.maximum_private_bytes == 0
            || !(1..=5).contains(&self.maximum_private_attempts_per_route)
            || !(1..=256).contains(&self.maximum_pending_packets)
        {
            return Err(bad("invalid finite resident cycle authority"));
        }
        Ok(())
    }
}
impl Authority {
    pub(super) fn id(&self) -> Hash64 {
        self.id
    }
    pub(super) fn check_dispatch(&self, daa: u64) -> io::Result<()> {
        self.check_time(daa, false)
    }
    pub fn open(root: &Path, params: &Params, key: &MLDSA87VerificationKey) -> io::Result<Option<Self>> {
        let Some(bytes) = bounded_packet(&root.join("fast-cycle-worker-policy-v1.json"), 65536)? else { return Ok(None) };
        let signed: Signed = serde_json::from_slice(&bytes)?;
        signed.terms.validate(params, key)?;
        if hex::<2592>(&signed.verification_key_hex)?.as_slice() != key.as_slice() {
            return Err(bad("resident cycle policy signer differs"));
        }
        let message = borsh::to_vec(&signed.terms)?;
        ml_dsa_87::portable::verify(key, &message, DOMAIN, &MLDSA87Signature::new(hex::<4627>(&signed.signature_hex)?))
            .map_err(|_| bad("resident cycle policy signature invalid"))?;
        let id = digest(&[DOMAIN, &message].concat());
        retain_once(root, "fast-cycle-authority", id.as_byte_slice())?;
        let review_purposes = read_review_permit(root, &signed.terms, id, key)?;
        let mut out = Self {
            terms: signed.terms,
            id,
            rounds: Vec::new(),
            review_rounds: Vec::new(),
            review_purposes,
            actions: BTreeMap::new(),
            signed_bytes: 0,
            private_bytes: 0,
        };
        let mut gap = false;
        for index in 0..out.terms.maximum_rounds {
            match bounded_packet(&root.join(format!("fast-cycle-round-{id}-{index}")), 512)? {
                Some(bytes) => {
                    if gap {
                        return Err(bad("cycle authority round journal gap"));
                    }
                    let row: Round = borsh::from_slice(&bytes)?;
                    if row.purpose > 1
                        || out
                            .rounds
                            .iter()
                            .any(|old| (old.lease, old.sequence, old.purpose) == (row.lease, row.sequence, row.purpose))
                    {
                        return Err(bad("duplicate or invalid cycle authority round"));
                    }
                    out.rounds.push(row);
                }
                None => gap = true,
            }
        }
        gap = false;
        for index in 0..out.terms.maximum_rounds {
            match bounded_packet(&root.join(format!("fast-review-round-v2-{id}-{index}")), 512)? {
                Some(bytes) => {
                    let row: ReviewRound = borsh::from_slice(&bytes)?;
                    if gap
                        || row.claim == Hash64::default()
                        || row.duty.purpose > 1
                        || !out.review_purposes.contains(&row.duty.purpose)
                        || out.rounds.len() + out.review_rounds.len() >= out.terms.maximum_rounds as usize
                        || out
                            .review_rounds
                            .iter()
                            .any(|r| (r.claim, r.duty.lease, r.duty.purpose) == (row.claim, row.duty.lease, row.duty.purpose))
                    {
                        return Err(bad("invalid independent review round journal"));
                    }
                    out.review_rounds.push(row);
                }
                None => gap = true,
            }
        }
        gap = false;
        for index in 0..out.terms.maximum_actions {
            match bounded_packet(&root.join(format!("fast-cycle-action-{id}-{index}")), 512)? {
                Some(bytes) => {
                    if gap {
                        return Err(bad("cycle authority action journal gap"));
                    }
                    let row: Action = borsh::from_slice(&bytes)?;
                    out.add(row)?;
                }
                None => gap = true,
            }
        }
        Ok(Some(out))
    }
    fn check_time(&self, daa: u64, new: bool) -> io::Result<()> {
        if daa < self.terms.not_before_daa || daa > self.terms.drain_until_daa || new && daa >= self.terms.expires_daa {
            return Err(bad("PolicyExpired: finite cycle worker authority ended"));
        }
        Ok(())
    }
    pub fn round(
        &mut self,
        root: &Path,
        daa: u64,
        lease: Hash64,
        review_claim: Option<Hash64>,
        round: &ExecutionRoundRefV2,
    ) -> io::Result<()> {
        if let Some(claim) = review_claim {
            return self.review_round(root, daa, lease, claim, round);
        }
        let purpose = match round.purpose {
            PurposeV2::Exec => 0,
            PurposeV2::Panel => 1,
            _ => return Err(bad("unknown repeated worker purpose")),
        };
        let row = Round { lease, sequence: round.cycle_sequence, purpose, round: round.id() };
        if let Some(old) = self.rounds.iter().find(|old| (old.lease, old.sequence, old.purpose) == (lease, row.sequence, purpose)) {
            self.check_time(daa, false)?;
            return if *old == row {
                Ok(())
            } else {
                Err(bad("SigningStateUncertain: native cycle changed after custody reservation"))
            };
        }
        self.check_time(daa, true)?;
        let mut leases: BTreeSet<_> =
            self.rounds.iter().map(|r| r.lease).chain(self.review_rounds.iter().map(|r| r.duty.lease)).collect();
        leases.insert(lease);
        if round.profile != self.terms.profile
            || !(self.terms.first_sequence..self.terms.end_sequence_exclusive).contains(&row.sequence)
            || self.rounds.len() + self.review_rounds.len() >= self.terms.maximum_rounds as usize
            || leases.len() > self.terms.maximum_leases as usize
        {
            return Err(bad("finite repeated-cycle duty limit exceeded"));
        }
        retain_once(root, &format!("fast-cycle-round-{}-{}", self.id, self.rounds.len()), &borsh::to_vec(&row)?)?;
        self.rounds.push(row);
        Ok(())
    }
    fn review_round(&mut self, root: &Path, daa: u64, lease: Hash64, claim: Hash64, round: &ExecutionRoundRefV2) -> io::Result<()> {
        let purpose = match round.purpose {
            PurposeV2::Panel => 0,
            PurposeV2::GateC => 1,
            _ => return Err(bad("review cannot reuse EXEC round")),
        };
        if !self.review_purposes.contains(&purpose) {
            return Err(bad("independent review needs its explicit v2 randomness signing permit"));
        }
        let row = ReviewRound { claim, duty: Round { lease, sequence: round.cycle_sequence, purpose, round: round.id() } };
        if let Some(old) = self.review_rounds.iter().find(|r| (r.claim, r.duty.lease, r.duty.purpose) == (claim, lease, purpose)) {
            self.check_time(daa, false)?;
            return if *old == row {
                Ok(())
            } else {
                Err(bad("SigningStateUncertain: Original review round changed after custody reservation"))
            };
        }
        self.check_time(daa, true)?;
        let mut leases: BTreeSet<_> =
            self.rounds.iter().map(|r| r.lease).chain(self.review_rounds.iter().map(|r| r.duty.lease)).collect();
        leases.insert(lease);
        if claim == Hash64::default()
            || round.profile != self.terms.profile
            || !(self.terms.first_sequence..self.terms.end_sequence_exclusive).contains(&round.cycle_sequence)
            || self.rounds.len() + self.review_rounds.len() >= self.terms.maximum_rounds as usize
            || leases.len() > self.terms.maximum_leases as usize
        {
            return Err(bad("independent review exceeds the original finite worker authority"));
        }
        retain_once(root, &format!("fast-review-round-v2-{}-{}", self.id, self.review_rounds.len()), &borsh::to_vec(&row)?)?;
        self.review_rounds.push(row);
        Ok(())
    }
    fn add(&mut self, row: Action) -> io::Result<()> {
        let signed = self.signed_bytes.checked_add(row.signed_bytes).ok_or_else(|| bad("cycle signed-byte overflow"))?;
        let private = self.private_bytes.checked_add(row.private_bytes).ok_or_else(|| bad("cycle private-byte overflow"))?;
        if self.actions.contains_key(&row.id)
            || self.actions.len() >= self.terms.maximum_actions as usize
            || signed > self.terms.maximum_signed_bytes
            || private > self.terms.maximum_private_bytes
        {
            return Err(bad("finite cycle action budget exceeded"));
        }
        self.actions.insert(row.id, row);
        self.signed_bytes = signed;
        self.private_bytes = private;
        Ok(())
    }
    fn reserve(&mut self, root: &Path, daa: u64, row: Action) -> io::Result<()> {
        if let Some(old) = self.actions.get(&row.id) {
            self.check_time(daa, false)?;
            return if *old == row { Ok(()) } else { Err(bad("SigningStateUncertain: cycle action changed")) };
        }
        self.check_time(daa, true)?;
        if self.actions.len() >= self.terms.maximum_actions as usize
            || self.signed_bytes.checked_add(row.signed_bytes).is_none_or(|n| n > self.terms.maximum_signed_bytes)
            || self.private_bytes.checked_add(row.private_bytes).is_none_or(|n| n > self.terms.maximum_private_bytes)
        {
            return Err(bad("finite cycle work budget exceeded"));
        }
        retain_once(root, &format!("fast-cycle-action-{}-{}", self.id, self.actions.len()), &borsh::to_vec(&row)?)?;
        self.add(row)
    }
    // Existence alone never permits signing. A recovery reader still has
    // to match check_job_reservation against the complete frozen message.
    pub(super) fn has_job_action(&self, template: Hash64, ordinal: u64) -> io::Result<bool> {
        let id = digest(&borsh::to_vec(&(b"cycle-job-offer".as_slice(), template, ordinal))?);
        Ok(self.actions.contains_key(&id))
    }
    pub(super) fn check_job_reservation(&self, template: Hash64, ordinal: u64, sequence: u64, message: &[u8]) -> io::Result<()> {
        if !(self.terms.first_sequence..self.terms.end_sequence_exclusive).contains(&sequence) {
            return Err(bad("retained Job leaves original sequence authority"));
        }
        let id = digest(&borsh::to_vec(&(b"cycle-job-offer".as_slice(), template, ordinal))?);
        let signed_bytes = (message.len() as u64).checked_add(3 * 4627).ok_or_else(|| bad("Job signing bytes overflow"))?;
        let expected = Action { id, binding: digest(message), signed_bytes, private_bytes: 0 };
        if self.actions.get(&id) != Some(&expected) {
            return Err(bad("SigningStateUncertain: retained Job lacks its exact original action reservation"));
        }
        Ok(())
    }
    pub(super) fn job(
        &mut self,
        root: &Path,
        daa: u64,
        template: Hash64,
        ordinal: u64,
        sequence: u64,
        message: &[u8],
    ) -> io::Result<()> {
        if !(self.terms.first_sequence..self.terms.end_sequence_exclusive).contains(&sequence) {
            return Err(bad("job signature leaves finite resident sequence authority"));
        }
        let id = digest(&borsh::to_vec(&(b"cycle-job-offer".as_slice(), template, ordinal))?);
        let signed_bytes = (message.len() as u64).checked_add(3 * 4627).ok_or_else(|| bad("job signature byte overflow"))?;
        self.reserve(root, daa, Action { id, binding: digest(message), signed_bytes, private_bytes: 0 })
    }
    pub fn packet(&mut self, root: &Path, daa: u64, round: Hash64, name: &str, message: &[u8]) -> io::Result<()> {
        if !self.rounds.iter().any(|r| r.round == round) && !self.review_rounds.iter().any(|r| r.duty.round == round) {
            return Err(bad("cycle signature has no finite duty reservation"));
        }
        let id = digest(&borsh::to_vec(&(b"cycle-packet".as_slice(), round, name))?);
        self.reserve(root, daa, Action { id, binding: digest(message), signed_bytes: message.len() as u64 + 4627, private_bytes: 0 })
    }
    pub fn private_attempt(&mut self, root: &Path, daa: u64, route: &[u8]) -> io::Result<()> {
        for attempt in 0..self.terms.maximum_private_attempts_per_route {
            let id = digest(&borsh::to_vec(&(b"cycle-private-attempt".as_slice(), route, attempt))?);
            if !self.actions.contains_key(&id) {
                return self.reserve(root, daa, Action { id, binding: digest(route), signed_bytes: 0, private_bytes: 65536 });
            }
        }
        Err(io::Error::new(io::ErrorKind::WouldBlock, "bounded private exchange retry authority exhausted"))
    }
}

#[cfg(test)]
mod purpose_tests {
    use super::*;
    #[test]
    fn restarting_the_exact_job_intent_keeps_three_signatures_and_original_action_debit() {
        let root = tempfile::tempdir().unwrap();
        let h = Hash64::from_u64_word;
        let terms = Terms {
            version: 1,
            genesis: h(1),
            consensus_params: Default::default(),
            consensus_schedule: Default::default(),
            profile: h(2),
            holder: h(3),
            not_before_daa: 1,
            expires_daa: 10,
            drain_until_daa: 20,
            first_sequence: 1,
            end_sequence_exclusive: 4,
            maximum_leases: 2,
            maximum_rounds: 4,
            maximum_actions: 10,
            maximum_signed_bytes: 100000,
            maximum_private_bytes: 100000,
            maximum_private_attempts_per_route: 1,
            maximum_pending_packets: 4,
        };
        let mut a = Authority {
            terms,
            id: h(9),
            rounds: Vec::new(),
            review_rounds: Vec::new(),
            review_purposes: Vec::new(),
            actions: BTreeMap::new(),
            signed_bytes: 0,
            private_bytes: 0,
        };
        let template = h(40);
        let message = b"exact frozen source, nonce, economics and candidate snapshot";
        assert!(!a.has_job_action(template, 0).unwrap());
        a.job(root.path(), 5, template, 0, 1, message).unwrap();
        assert!(a.has_job_action(template, 0).unwrap());
        assert!(!a.has_job_action(template, 1).unwrap());
        let row_name = root.path().join(format!("fast-cycle-action-{}-0", a.id));
        let raw = std::fs::read(&row_name).unwrap();
        let keys: [ml_dsa_87::MLDSA87KeyPair; 3] = std::array::from_fn(|i| ml_dsa_87::generate_key_pair([30 + i as u8; 32]));
        let domains: [&[u8]; 3] = [b"test-reserved-owner", b"test-reserved-reward", b"test-reserved-payer"];
        let first = super::super::jobs::signatures_for_reserved(&a, template, 0, 1, message, domains, &keys).unwrap();
        let row: Action = borsh::from_slice(&raw).unwrap();
        a.actions.clear();
        a.signed_bytes = 0;
        a.add(row).unwrap();
        let before = a.signed_bytes;
        a.job(root.path(), 15, template, 0, 1, message).unwrap();
        let resumed = super::super::jobs::signatures_for_reserved(&a, template, 0, 1, message, domains, &keys).unwrap();
        for i in 0..3 {
            assert_eq!(first[i].as_slice(), resumed[i].as_slice());
        }
        assert_eq!(a.signed_bytes, before);
        assert_eq!(a.actions.len(), 1);
        assert_eq!(std::fs::read(&row_name).unwrap(), raw);
        assert!(super::super::jobs::signatures_for_reserved(&a, template, 0, 1, b"changed native source", domains, &keys).is_err());
        assert!(super::super::jobs::signatures_for_reserved(&a, template, 1, 1, message, domains, &keys).is_err());
    }
    #[test]
    fn legacy_worker_authority_alone_never_authorizes_independent_review() {
        let root = tempfile::tempdir().unwrap();
        let h = Hash64::from_u64_word;
        let key = ml_dsa_87::generate_key_pair([7; 32]);
        let base = Terms {
            version: 1,
            genesis: h(1),
            consensus_params: Default::default(),
            consensus_schedule: Default::default(),
            profile: h(2),
            holder: h(3),
            not_before_daa: 1,
            expires_daa: 10,
            drain_until_daa: 20,
            first_sequence: 1,
            end_sequence_exclusive: 3,
            maximum_leases: 1,
            maximum_rounds: 4,
            maximum_actions: 40,
            maximum_signed_bytes: 100000,
            maximum_private_bytes: 100000,
            maximum_private_attempts_per_route: 1,
            maximum_pending_packets: 40,
        };
        let id = h(9);
        assert!(read_review_permit(root.path(), &base, id, &key.verification_key).unwrap().is_empty());
        let permit = ReviewPermitTermsV2 {
            version: 2,
            genesis: base.genesis,
            consensus_params: base.consensus_params,
            consensus_schedule: base.consensus_schedule,
            profile: base.profile,
            holder: base.holder,
            base_authority: id,
            purposes: vec![0, 1],
        };
        let signature = ml_dsa_87::sign(&key.signing_key, &borsh::to_vec(&permit).unwrap(), REVIEW_DOMAIN, [0; 32]).unwrap();
        let mut raw = serde_json::json!({"terms":permit,"signature_hex":faster_hex::hex_string(signature.as_slice())});
        let path = root.path().join("fast-review-randomness-policy-v2.json");
        std::fs::write(&path, serde_json::to_vec(&raw).unwrap()).unwrap();
        assert_eq!(read_review_permit(root.path(), &base, id, &key.verification_key).unwrap(), vec![0, 1]);
        assert!(read_review_permit(root.path(), &base, h(10), &key.verification_key).is_err());
        raw["terms"]["purposes"] = serde_json::json!([0]);
        std::fs::write(&path, serde_json::to_vec(&raw).unwrap()).unwrap();
        assert!(read_review_permit(root.path(), &base, id, &key.verification_key).is_err());
    }
}
