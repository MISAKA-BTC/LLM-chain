//! A finite local operational mandate in addition to the native eight-key lease.
use super::super::{funding::bounded_packet, retain_once};
use super::{bad, digest};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    palw_fast_final600::{ExecutionRoundRefV2, PurposeV2},
};
#[cfg(test)]
use libcrux_ml_dsa::ml_dsa_87;
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};
use serde::{Deserialize, Serialize};
use misaka_palw_remote::tb1_exposure::resident_authority::{
    authority_id, CycleWorkerPolicyTermsV1 as Terms, SignedCycleWorkerPolicyV1 as Signed,
    SignedReviewRandomnessV2 as ReviewPermitV2, REVIEW_RANDOMNESS_DOMAIN as REVIEW_DOMAIN, WORKER_POLICY_DOMAIN as DOMAIN,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::Path,
};
#[cfg(test)]
use misaka_palw_remote::tb1_exposure::resident_authority::ReviewRandomnessTermsV2 as ReviewPermitTermsV2;
fn read_review_permit(root:&Path,base:&Terms,id:Hash64,key:&MLDSA87VerificationKey)->io::Result<Vec<u8>>{
    let Some(raw)=bounded_packet(&root.join("fast-review-randomness-policy-v2.json"),16384)? else{return Ok(Vec::new())};
    let permit:ReviewPermitV2=serde_json::from_slice(&raw)?;let t=&permit.terms;
    if t.version!=2||t.genesis!=base.genesis||t.consensus_params!=base.consensus_params||t.consensus_schedule!=base.consensus_schedule
        ||t.profile!=base.profile||t.holder!=base.holder||t.base_authority!=id||t.purposes.is_empty()||t.purposes.len()>2
        ||t.purposes.iter().enumerate().any(|(i,p)|*p>1||t.purposes[..i].contains(p)){
        return Err(bad("independent randomness permit changes its exact base authority or roles"));
    }
    let body=borsh::to_vec(t)?;let signature=MLDSA87Signature::new(hex::<4627>(&permit.signature_hex)?);
    kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(key,&body,REVIEW_DOMAIN,&signature).map_err(|_|bad("invalid independent randomness purpose signature"))?;
    retain_once(root,&format!("fast-review-randomness-authority-v2-{id}"),&[body.as_slice(),signature.as_slice()].concat())?;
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
trait LocalWorkerTerms { fn validate(&self,params:&Params,key:&MLDSA87VerificationKey)->io::Result<()>; }
impl LocalWorkerTerms for Terms {
    fn validate(&self, params: &Params, key: &MLDSA87VerificationKey) -> io::Result<()> {
        self.check_finite()?;
        if self.genesis != params.genesis.hash
            || self.consensus_params != params.consensus_params_id()
            || self.consensus_schedule != params.consensus_schedule_id()
            || params.palw_fast_final600.map(|p| p.id()) != Some(self.profile)
            || self.holder != kaspa_hashes::blake2b_512_address_payload(key.as_ref())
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
    pub(super) fn read_policy(root: &Path, params: &Params) -> io::Result<Option<(Self, MLDSA87VerificationKey)>> {
        let Some(bytes) = bounded_packet(&root.join("fast-cycle-worker-policy-v1.json"), 65536)? else { return Ok(None) };
        let signed: Signed = serde_json::from_slice(&bytes)?;
        let key = MLDSA87VerificationKey::new(hex::<2592>(&signed.verification_key_hex)?);
        signed.terms.validate(params, &key)?;
        let message = borsh::to_vec(&signed.terms)?;
        kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(&key, &message, DOMAIN, &MLDSA87Signature::new(hex::<4627>(&signed.signature_hex)?))
            .map_err(|_| bad("resident cycle policy signature invalid"))?;
        let id = authority_id(DOMAIN, &message);
        Ok(Some((Self {
            terms: signed.terms, id, rounds: Vec::new(), review_rounds: Vec::new(), review_purposes: Vec::new(),
            actions: BTreeMap::new(), signed_bytes: 0, private_bytes: 0,
        }, key)))
    }

    pub fn open(root: &Path, params: &Params, key: &MLDSA87VerificationKey) -> io::Result<Option<Self>> {
        let Some((mut out, declared)) = Self::read_policy(root, params)? else { return Ok(None) };
        if declared.as_slice() != key.as_slice() {
            return Err(bad("resident cycle policy signer differs"));
        }
        let id = out.id;
        retain_once(root, "fast-cycle-authority", id.as_byte_slice())?;
        out.review_purposes = read_review_permit(root, &out.terms, id, key)?;
        let mut gap = false;
        for index in 0..out.terms.maximum_rounds {
            match bounded_packet(&root.join(format!("fast-cycle-round-{id}-{index}")), 512)? {
                Some(bytes) => {
                    if gap {
                        return Err(bad("cycle authority round journal gap"));
                    }
                    let row: Round = borsh::from_slice(&bytes)?;
                    if row.purpose > 2
                        || out
                            .rounds
                            .iter()
                            .any(|old| (old.lease, old.sequence, old.purpose) == (row.lease, row.sequence, row.purpose) && (row.purpose!=2 || old.round==row.round))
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
                    if gap || row.claim == Hash64::default() || row.duty.purpose > 1 || !out.review_purposes.contains(&row.duty.purpose)
                        || out.rounds.len() + out.review_rounds.len() >= out.terms.maximum_rounds as usize
                        || out.review_rounds.iter().any(|r| (r.claim,r.duty.lease,r.duty.purpose) == (row.claim,row.duty.lease,row.duty.purpose))
                    { return Err(bad("invalid independent review round journal")); }
                    out.review_rounds.push(row);
                }
                None => gap = true,
            }
        }
        if out.reserved_leases().len() > out.terms.maximum_leases as usize
            || out.rounds.iter().chain(out.review_rounds.iter().map(|r| &r.duty)).any(|r| {
                !(out.terms.first_sequence..out.terms.end_sequence_exclusive).contains(&r.sequence)
            })
        {
            return Err(bad("SigningStateUncertain: retained rounds exceed the original lease or sequence scope"));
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
    // Reservations persist across selection changes. A retired assignment
    // continues to count against the signed limit even after it stops polling.
    pub(super) fn reserved_leases(&self) -> BTreeSet<Hash64> {
        self.rounds.iter().map(|r| r.lease).chain(self.review_rounds.iter().map(|r| r.duty.lease)).collect()
    }
    fn check_time(&self, daa: u64, new: bool) -> io::Result<()> {
        if daa < self.terms.not_before_daa || daa > self.terms.drain_until_daa || new && daa >= self.terms.expires_daa {
            return Err(bad("PolicyExpired: finite cycle worker authority ended"));
        }
        Ok(())
    }
    fn round_slot(&self, lease: Hash64, claim: Option<Hash64>, round: &ExecutionRoundRefV2) -> Option<&Round> {
        match (claim, round.purpose) {
            (None, PurposeV2::Market(_)) => self.rounds.iter().find(|r| (r.lease,r.sequence,r.purpose,r.round)==(lease,round.cycle_sequence,2,round.id())),
            (None, PurposeV2::Exec | PurposeV2::Panel) => {
                let purpose = u8::from(round.purpose == PurposeV2::Panel);
                self.rounds.iter().find(|r| (r.lease, r.sequence, r.purpose) == (lease, round.cycle_sequence, purpose))
            }
            (Some(claim), PurposeV2::Panel | PurposeV2::GateC) => {
                let purpose = u8::from(round.purpose == PurposeV2::GateC);
                self.review_rounds.iter().find(|r| (r.claim, r.duty.lease, r.duty.purpose) == (claim, lease, purpose)).map(|r| &r.duty)
            }
            _ => None,
        }
    }

    // Presence only. Keep a changed native round in the validation path
    // so round() can reject the conflict with its original custody binding.
    pub(super) fn has_round_slot(&self, lease: Hash64, claim: Option<Hash64>, round: &ExecutionRoundRefV2) -> bool {
        self.round_slot(lease, claim, round).is_some()
    }

    // A superseded connection must never create a reservation. Even if
    // nothing will be sent, require the exact original duty before yielding.
    pub(super) fn check_retained_round(
        &self, daa: u64, lease: Hash64, claim: Option<Hash64>, round: &ExecutionRoundRefV2,
    ) -> io::Result<()> {
        self.check_time(daa, false)?;
        let slot = self.round_slot(lease, claim, round).ok_or_else(|| bad("missing retained round reservation"))?;
        if slot.sequence != round.cycle_sequence || slot.round != round.id()
            || claim.is_some() && !self.review_purposes.contains(&slot.purpose)
        {
            return Err(bad("SigningStateUncertain: retained cycle no longer matches its reservation"));
        }
        Ok(())
    }

    // A scheduling hint only. A retained slot may drain after fresh intake
    // closes, but round() still checks its complete immutable binding.
    pub(super) fn exchange_turn(&self, daa: u64, lease: Hash64, claim: Option<Hash64>, round: &ExecutionRoundRefV2) -> bool {
        if self.has_round_slot(lease, claim, round) {
            return self.check_time(daa, false).is_ok();
        }
        if self.check_time(daa, true).is_err()
            || round.profile != self.terms.profile
            || !(self.terms.first_sequence..self.terms.end_sequence_exclusive).contains(&round.cycle_sequence)
            || self.rounds.len() + self.review_rounds.len() >= self.terms.maximum_rounds as usize
        {
            return false;
        }
        match (claim, round.purpose) {
            (None, PurposeV2::Exec | PurposeV2::Panel | PurposeV2::Market(0..=2559)) => true,
            (Some(id), PurposeV2::Panel | PurposeV2::GateC) => {
                id != Hash64::default() && self.review_purposes.contains(&u8::from(round.purpose == PurposeV2::GateC))
            }
            _ => false,
        }
    }

    pub fn round(&mut self, root: &Path, daa: u64, lease: Hash64, review_claim: Option<Hash64>, round: &ExecutionRoundRefV2) -> io::Result<()> {
        if let Some(claim) = review_claim { return self.review_round(root, daa, lease, claim, round); }
        let purpose = match round.purpose {
            PurposeV2::Exec => 0,
            PurposeV2::Panel => 1,
            PurposeV2::Market(0..=2559) => 2,
            _ => return Err(bad("unknown repeated worker purpose")),
        };
        let row = Round { lease, sequence: round.cycle_sequence, purpose, round: round.id() };
        if let Some(old) = self.round_slot(lease,None,round) {
            self.check_time(daa, false)?;
            return if *old == row {
                Ok(())
            } else {
                Err(bad("SigningStateUncertain: native cycle changed after custody reservation"))
            };
        }
        self.check_time(daa, true)?;
        let mut leases = self.reserved_leases();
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
        let purpose = match round.purpose { PurposeV2::Panel => 0, PurposeV2::GateC => 1, _ => return Err(bad("review cannot reuse EXEC round")) };
        if !self.review_purposes.contains(&purpose){return Err(bad("independent review needs its explicit v2 randomness signing permit"))}
        let row = ReviewRound { claim, duty: Round { lease, sequence: round.cycle_sequence, purpose, round: round.id() } };
        if let Some(old) = self.review_rounds.iter().find(|r| (r.claim,r.duty.lease,r.duty.purpose) == (claim,lease,purpose)) {
            self.check_time(daa, false)?;
            return if *old == row { Ok(()) } else { Err(bad("SigningStateUncertain: Original review round changed after custody reservation")) };
        }
        self.check_time(daa, true)?;
        let mut leases = self.reserved_leases();
        leases.insert(lease);
        if claim == Hash64::default() || round.profile != self.terms.profile
            || !(self.terms.first_sequence..self.terms.end_sequence_exclusive).contains(&round.cycle_sequence)
            || self.rounds.len() + self.review_rounds.len() >= self.terms.maximum_rounds as usize
            || leases.len() > self.terms.maximum_leases as usize
        { return Err(bad("independent review exceeds the original finite worker authority")); }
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
    fn check_fresh_action(&self, daa: u64, row: &Action) -> io::Result<()> {
        self.check_time(daa, true)?;
        if self.actions.len() >= self.terms.maximum_actions as usize
            || self.signed_bytes.checked_add(row.signed_bytes).is_none_or(|n| n > self.terms.maximum_signed_bytes)
            || self.private_bytes.checked_add(row.private_bytes).is_none_or(|n| n > self.terms.maximum_private_bytes)
        {
            return Err(bad("finite cycle work budget exceeded"));
        }
        Ok(())
    }
    fn reserve(&mut self, root: &Path, daa: u64, row: Action) -> io::Result<()> {
        if let Some(old) = self.actions.get(&row.id) {
            self.check_time(daa, false)?;
            return if *old == row { Ok(()) } else { Err(bad("SigningStateUncertain: cycle action changed")) };
        }
        self.check_fresh_action(daa, &row)?;
        retain_once(root, &format!("fast-cycle-action-{}-{}", self.id, self.actions.len()), &borsh::to_vec(&row)?)?;
        self.add(row)
    }
    // Existence alone never permits signing. A recovery reader still has
    // to match check_job_reservation against the complete frozen message.
    fn job_id(template: Hash64, ordinal: u64) -> io::Result<Hash64> {
        Ok(digest(&borsh::to_vec(&(b"cycle-job-offer".as_slice(), template, ordinal))?))
    }

    // Both fresh reservations and replay must bind the same message and charge all three signatures.
    fn job_action(template: Hash64, ordinal: u64, message: &[u8]) -> io::Result<Action> {
        let id = Self::job_id(template, ordinal)?;
        let signed_bytes = (message.len() as u64).checked_add(3 * 4627).ok_or_else(|| bad("job signature byte overflow"))?;
        Ok(Action { id, binding: digest(message), signed_bytes, private_bytes: 0 })
    }

    // Read the same action size as reserve(), including all three signatures.
    pub(super) fn fresh_job_usage(
        &self, daa: u64, template: Hash64, ordinal: u64, sequence: u64, message: &[u8],
    ) -> io::Result<(u64, u64, u64)> {
        self.check_time(daa, true)?;
        if !(self.terms.first_sequence..self.terms.end_sequence_exclusive).contains(&sequence) {
            return Err(bad("job signature leaves finite resident sequence authority"));
        }
        let row = Self::job_action(template, ordinal, message)?;
        if self.actions.contains_key(&row.id) {
            return Err(bad("SigningStateUncertain: Job already has a signing reservation"));
        }
        Ok((self.actions.len() as u64, self.signed_bytes, row.signed_bytes))
    }

    pub(super) fn has_job_action(&self, template: Hash64, ordinal: u64) -> io::Result<bool> {
        Ok(self.actions.contains_key(&Self::job_id(template, ordinal)?))
    }
    pub(super) fn check_job_reservation(&self,template:Hash64,ordinal:u64,sequence:u64,message:&[u8])->io::Result<()> {
        if !(self.terms.first_sequence..self.terms.end_sequence_exclusive).contains(&sequence) {
            return Err(bad("retained Job leaves original sequence authority"));
        }
        let expected = Self::job_action(template, ordinal, message)?;
        if self.actions.get(&expected.id)!=Some(&expected){return Err(bad("SigningStateUncertain: retained Job lacks its exact original action reservation"));}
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
        self.reserve(root, daa, Self::job_action(template, ordinal, message)?)
    }
    fn packet_action(round: Hash64, name: &str, message: &[u8]) -> io::Result<Action> {
        let id = digest(&borsh::to_vec(&(b"cycle-packet".as_slice(), round, name))?);
        Ok(Action { id, binding: digest(message), signed_bytes: message.len() as u64 + 4627, private_bytes: 0 })
    }

    // Restoration never grants fresh authority. A journal from an older
    // generation still needs the matching lease, full round and exact debit.
    pub(super) fn check_restored(&self, pending: &BTreeMap<Hash64, super::Pending>) -> io::Result<()> {
        use kaspa_consensus_core::palw_tb1::fast_cycle_release as wire;
        let mut leases = BTreeSet::new();
        let mut duties = BTreeMap::new();
        for row in self.rounds.iter().chain(self.review_rounds.iter().map(|r| &r.duty)) {
            leases.insert(row.lease);
            if row.lease == Hash64::default()
                || row.round == Hash64::default()
                || !(self.terms.first_sequence..self.terms.end_sequence_exclusive).contains(&row.sequence)
                || leases.len() > self.terms.maximum_leases as usize
                || duties.insert(row.round, (row.lease, row.sequence)).is_some()
            {
                return Err(bad("SigningStateUncertain: restored cycle exceeds its original duty scope"));
            }
        }
        for packet in pending.values() {
            // Local signatures charge their original unsigned body. A quorum
            // aggregate or certificate instead charges the complete packet.
            let body = if packet.payload.starts_with(wire::SHORT_TAG) || packet.payload.starts_with(wire::CERTIFICATE_TAG) {
                packet.payload.as_slice()
            } else {
                let len = packet.payload.len().checked_sub(wire::SIGNATURE_BYTES)
                    .ok_or_else(|| bad("SigningStateUncertain: truncated retained cycle signature"))?;
                &packet.payload[..len]
            };
            let expected = Self::packet_action(packet.round, &packet.name, body)?;
            if duties.get(&packet.round) != Some(&(packet.lease, packet.sequence))
                || self.actions.get(&expected.id) != Some(&expected)
            {
                return Err(bad("SigningStateUncertain: retained packet lost its exact round or signing debit"));
            }
        }
        Ok(())
    }

    pub fn packet(&mut self, root: &Path, daa: u64, round: Hash64, name: &str, message: &[u8]) -> io::Result<()> {
        if !self.rounds.iter().any(|r| r.round == round) && !self.review_rounds.iter().any(|r| r.duty.round == round) {
            return Err(bad("cycle signature has no finite duty reservation"));
        }
        self.reserve(root, daa, Self::packet_action(round, name, message)?)
    }
    fn private_action_id(route: &[u8], attempt: u8) -> io::Result<Hash64> {
        Ok(digest(&borsh::to_vec(&(b"cycle-private-attempt".as_slice(), route, attempt))?))
    }

    // Scheduling hint only. Durable debits (including ambiguous writes) lose
    // priority after restart. Full gap and binding checks remain mandatory.
    pub(super) fn private_route_unattempted(&self, route: &[u8]) -> io::Result<bool> {
        Ok(!self.actions.contains_key(&Self::private_action_id(route, 0)?))
    }

    fn next_private_action(&self, route: &[u8]) -> io::Result<Option<Action>> {
        let binding = digest(route);
        let mut next = None;
        for attempt in 0..self.terms.maximum_private_attempts_per_route {
            let id = Self::private_action_id(route, attempt)?;
            let action = Action { id, binding, signed_bytes: 0, private_bytes: 65536 };
            match self.actions.get(&id) {
                Some(old) if next.is_some() || old != &action => {
                    return Err(bad("SigningStateUncertain: private exchange attempt changed or has a gap"));
                }
                None if next.is_none() => next = Some(action),
                _ => {}
            }
        }
        Ok(next)
    }
    // Only a scheduling hint. The actual transfer still reserves its next
    // action durably and checks the original time and aggregate limits.
    pub(super) fn private_route_available(&self, route: &[u8]) -> io::Result<bool> {
        Ok(self.next_private_action(route)?.is_some())
    }
    // On an inbound request, preflight the same finite debit before
    // opening local custody. Missing private input never spends the debit.
    pub(super) fn check_private_attempt(&self, daa: u64, route: &[u8]) -> io::Result<()> {
        let action = self.next_private_action(route)?.ok_or(io::ErrorKind::WouldBlock)?;
        self.check_fresh_action(daa, &action)
    }
    pub fn private_attempt(&mut self, root: &Path, daa: u64, route: &[u8]) -> io::Result<()> {
        let action = self.next_private_action(route)?.ok_or_else(|| {
            io::Error::new(io::ErrorKind::WouldBlock, "bounded private exchange retry authority exhausted")
        })?;
        self.reserve(root, daa, action)
    }
}

#[cfg(test)]
mod purpose_tests{
    use super::*;
    #[test]
    fn restarting_the_exact_job_intent_keeps_three_signatures_and_original_action_debit() {
        let root=tempfile::tempdir().unwrap();let h=Hash64::from_u64_word;
        let terms=Terms{version:1,genesis:h(1),consensus_params:Default::default(),consensus_schedule:Default::default(),
            profile:h(2),holder:h(3),not_before_daa:1,expires_daa:10,drain_until_daa:20,first_sequence:1,end_sequence_exclusive:4,
            maximum_leases:2,maximum_rounds:4,maximum_actions:10,maximum_signed_bytes:100000,maximum_private_bytes:100000,
            maximum_private_attempts_per_route:1,maximum_pending_packets:4};
        let mut a=Authority{terms,id:h(9),rounds:Vec::new(),review_rounds:Vec::new(),review_purposes:Vec::new(),
            actions:BTreeMap::new(),signed_bytes:0,private_bytes:0};
        let template=h(40);let message=b"exact frozen source, nonce, economics and candidate snapshot";
        assert!(!a.has_job_action(template, 0).unwrap());
        let required = message.len() as u64 + 3 * 4627;
        assert_eq!(a.fresh_job_usage(5,template,0,1,message).unwrap(), (0,0,required));
        assert!(a.fresh_job_usage(10,template,0,1,message).is_err());
        assert!(a.fresh_job_usage(5,template,0,4,message).is_err());
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(),0);
        a.job(root.path(),5,template,0,1,message).unwrap();
        assert!(a.has_job_action(template, 0).unwrap());
        assert!(a.fresh_job_usage(5,template,0,1,message).is_err());
        assert_eq!(a.fresh_job_usage(5,template,1,1,message).unwrap(), (1,required,required));
        let original_id = digest(&borsh::to_vec(&(b"cycle-job-offer".as_slice(), template, 0u64)).unwrap());
        assert_eq!(a.actions[&original_id].binding, digest(message));
        assert_eq!(a.signed_bytes, message.len() as u64 + 3 * 4627);
        for outside in [0, 4] {
            assert!(a.check_job_reservation(template, 0, outside, message).is_err());
            assert!(a.job(root.path(), 5, template, 0, outside, message).is_err());
        }
        assert!(!a.has_job_action(template, 1).unwrap());
        let row_name=root.path().join(format!("fast-cycle-action-{}-0",a.id));let raw=std::fs::read(&row_name).unwrap();
        let keys:[ml_dsa_87::MLDSA87KeyPair;3]=std::array::from_fn(|i|ml_dsa_87::generate_key_pair([30+i as u8;32]));
        let domains:[&[u8];3]=[b"test-reserved-owner",b"test-reserved-reward",b"test-reserved-payer"];
        let first=super::super::jobs::signatures_for_reserved(&a,template,0,1,message,domains,&keys).unwrap();
        let row:Action=borsh::from_slice(&raw).unwrap();a.actions.clear();a.signed_bytes=0;a.add(row).unwrap();
        let before=a.signed_bytes;a.job(root.path(),15,template,0,1,message).unwrap();
        let resumed=super::super::jobs::signatures_for_reserved(&a,template,0,1,message,domains,&keys).unwrap();
        for i in 0..3{assert_eq!(first[i].as_slice(),resumed[i].as_slice());}
        assert_eq!(a.signed_bytes,before);assert_eq!(a.actions.len(),1);assert_eq!(std::fs::read(&row_name).unwrap(),raw);
        assert!(super::super::jobs::signatures_for_reserved(&a,template,0,1,b"changed native source",domains,&keys).is_err());
        assert!(super::super::jobs::signatures_for_reserved(&a,template,1,1,message,domains,&keys).is_err());
    }
    #[test]
    fn legacy_worker_authority_alone_never_authorizes_independent_review(){
        let root=tempfile::tempdir().unwrap();let h=Hash64::from_u64_word;
        let key=ml_dsa_87::generate_key_pair([7;32]);
        let base=Terms{version:1,genesis:h(1),consensus_params:Default::default(),consensus_schedule:Default::default(),
            profile:h(2),holder:h(3),not_before_daa:1,expires_daa:10,drain_until_daa:20,first_sequence:1,end_sequence_exclusive:3,
            maximum_leases:1,maximum_rounds:4,maximum_actions:40,maximum_signed_bytes:100000,maximum_private_bytes:100000,
            maximum_private_attempts_per_route:1,maximum_pending_packets:40};
        let id=h(9);
        assert!(read_review_permit(root.path(),&base,id,&key.verification_key).unwrap().is_empty());
        let permit=ReviewPermitTermsV2{version:2,genesis:base.genesis,consensus_params:base.consensus_params,
            consensus_schedule:base.consensus_schedule,profile:base.profile,holder:base.holder,base_authority:id,purposes:vec![0,1]};
        let signature=ml_dsa_87::sign(&key.signing_key,&borsh::to_vec(&permit).unwrap(),REVIEW_DOMAIN,[0;32]).unwrap();
        let mut raw=serde_json::json!({"terms":permit,"signature_hex":faster_hex::hex_string(signature.as_slice())});
        let path=root.path().join("fast-review-randomness-policy-v2.json");
        std::fs::write(&path,serde_json::to_vec(&raw).unwrap()).unwrap();
        assert_eq!(read_review_permit(root.path(),&base,id,&key.verification_key).unwrap(),vec![0,1]);
        assert!(read_review_permit(root.path(),&base,h(10),&key.verification_key).is_err());
        raw["terms"]["purposes"]=serde_json::json!([0]);
        std::fs::write(&path,serde_json::to_vec(&raw).unwrap()).unwrap();
        assert!(read_review_permit(root.path(),&base,id,&key.verification_key).is_err());
    }
}

#[cfg(test)]
mod recovery_tests;
