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
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::Path,
};
const DOMAIN: &[u8] = b"MISAKA/PALW/FastFinal600/resident-worker-policy/v1";
const MAX_ACTIONS: usize = 131072;
#[derive(Clone, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Terms {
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
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Signed {
    terms: Terms,
    verification_key_hex: String,
    signature_hex: String,
}
#[derive(Clone, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct Round {
    lease: Hash64,
    sequence: u64,
    purpose: u8,
    round: Hash64,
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
impl Terms {
    fn validate(&self, params: &Params, key: &MLDSA87VerificationKey) -> io::Result<()> {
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
            || self.end_sequence_exclusive - self.first_sequence > MAX_ACTIONS as u64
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
        let mut out =
            Self { terms: signed.terms, id, rounds: Vec::new(), actions: BTreeMap::new(), signed_bytes: 0, private_bytes: 0 };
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
    pub fn round(&mut self, root: &Path, daa: u64, lease: Hash64, round: &ExecutionRoundRefV2) -> io::Result<()> {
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
        let mut leases: BTreeSet<_> = self.rounds.iter().map(|r| r.lease).collect();
        leases.insert(lease);
        if round.profile != self.terms.profile
            || !(self.terms.first_sequence..self.terms.end_sequence_exclusive).contains(&row.sequence)
            || self.rounds.len() >= self.terms.maximum_rounds as usize
            || leases.len() > self.terms.maximum_leases as usize
        {
            return Err(bad("finite repeated-cycle duty limit exceeded"));
        }
        retain_once(root, &format!("fast-cycle-round-{}-{}", self.id, self.rounds.len()), &borsh::to_vec(&row)?)?;
        self.rounds.push(row);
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
        if !self.rounds.iter().any(|r| r.round == round) {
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
