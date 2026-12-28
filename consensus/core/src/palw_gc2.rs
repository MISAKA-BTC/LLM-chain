//! Canonical identifiers and exact work weighting for the isolated GC2 contract.
//! Public activation requires an explicit pinned descriptor; legacy credit is never promoted implicitly.
pub mod anchor;
pub mod attestation;
pub mod certificate;
pub mod credit;
pub mod court_schedule;
pub mod court_v3;
pub mod capacity_v1;
pub mod minimal_activation_v1;
pub mod shared_court_schedule;
pub mod selected_calendar;
pub mod draw;
pub mod header;
pub mod order;
pub mod original;
pub mod panel;
pub mod panel_v2;
pub mod profile;
pub mod public_activation;
pub mod public_court_activation_v1;
pub mod mainnet_market;
pub mod public_minimal_activation_v1;
pub mod registration;
pub mod relay;
pub mod runtime;

use crate::{
    Hash64, palw_an1_input_binding_and_panel_court_v1::An1TargetThreshold257V1, palw_tb1::exec_registration::exec_target_threshold,
};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_math::Uint512;
use sha3::{Digest, Sha3_512};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Gc2IdentityError {
    InvalidTarget,
    IneligibleTicket,
    Encoding,
    ScoreOverflow,
    InvalidInputAlphabet,
    PromptCommitment,
    InputCapacity,
    AllocationUnavailable,
}

fn commitment(domain: &[u8], value: &impl BorshSerialize) -> Result<Hash64, Gc2IdentityError> {
    let canonical = borsh::to_vec(value).map_err(|_| Gc2IdentityError::Encoding)?;
    Ok(Hash64::from_bytes(Sha3_512::new().chain_update(domain).chain_update(canonical).finalize().into()))
}

/// Exercise the fixed-width draft encoding in an isolated profile. The immutable
/// registration and execution anchor must be verified before producing a context.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize)]
pub struct WorkContext {
    pub network_id: Hash64,
    pub genesis_hash: Hash64,
    pub protocol_profile: Hash64,
    pub original_contract: Hash64,
    pub registration_id: Hash64,
    pub registration_slot_key: Hash64,
    pub execution_anchor: Hash64,
    pub execution_anchor_state: Hash64,
    pub execution_anchor_order: Hash64,
    pub model_artifact: Hash64,
    pub model_descriptor: Hash64,
    pub rule: Hash64,
    pub decoder: Hash64,
    pub runtime_semantics: Hash64,
    pub input_generator: Hash64,
    pub prompt: Hash64,
    pub exec_round: Hash64,
    pub exec_slot: u64,
    pub exec_entropy_commitment: Hash64,
    pub ticket_target: [u8; 33],
    pub resource_envelope: Hash64,
    pub expiry_policy: Hash64,
}

impl WorkContext {
    pub fn execution_context_id(&self) -> Result<Hash64, Gc2IdentityError> {
        if exec_target_threshold(&self.ticket_target).is_none() {
            return Err(Gc2IdentityError::InvalidTarget);
        }
        commitment(b"MISAKA/PALW/GC2/work-context/v1", self)
    }

    /// The execution runtime must consume all 64 output bytes in its canonical
    /// input or initial state. Metadata that never enters execution is insufficient.
    pub fn effective_seed(&self, authenticated_exec: Hash64) -> Result<Hash64, Gc2IdentityError> {
        commitment(b"MISAKA/PALW/GC2/exec-input/v1", &(authenticated_exec, self.execution_context_id()?))
    }

    pub fn attempt_context_key(&self, authenticated_exec: Hash64) -> Result<Hash64, Gc2IdentityError> {
        let context = self.execution_context_id()?;
        let seed = self.effective_seed(authenticated_exec)?;
        commitment(b"MISAKA/PALW/GC2/attempt/v1", &(context, seed))
    }
}

/// A compatibility label for existing 32-byte Original/signature containers.
/// This is not the canonical attempt key and cannot authorize lookup, credit,
/// eligibility or seed derivation. Receipts must separately sign and compare
/// the complete 64-byte attempt and the actual Original/input commitments.
pub fn container_attempt_label(canonical_attempt: Hash64) -> [u8; 32] {
    sha3::Sha3_256::new()
        .chain_update(b"MISAKA/PALW/GC2/container-attempt-label/v1")
        .chain_update(canonical_attempt.as_byte_slice())
        .finalize()
        .into()
}

/// One candidate canonical input generator for the isolated model profile.
/// The mapping is committed before EXEC. Each byte is consumed as a distinct
/// model token in the fixed 64-token prefix, independent of the prompt.
#[derive(Clone, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize)]
pub struct SeedTokenAlphabet {
    pub tokens: [u32; 256],
}

impl SeedTokenAlphabet {
    pub fn commitment(&self) -> Result<Hash64, Gc2IdentityError> {
        commitment(b"MISAKA/PALW/GC2/seed-token-alphabet/v1", self)
    }

    pub fn prompt_commitment_from_root(root: Hash64, token_count: u32) -> Result<Hash64, Gc2IdentityError> {
        if root == Hash64::default() {
            return Err(Gc2IdentityError::PromptCommitment);
        }
        commitment(b"MISAKA/PALW/GC2/prompt-root-and-count/v1", &(root, token_count))
    }

    pub fn prompt_commitment(prompt: &[u32]) -> Result<Hash64, Gc2IdentityError> {
        let root = crate::palw_prompt_ids_v1::prompt_token_ids_root_v1(prompt).map_err(|_| Gc2IdentityError::PromptCommitment)?;
        Self::prompt_commitment_from_root(root, u32::try_from(prompt.len()).map_err(|_| Gc2IdentityError::InputCapacity)?)
    }

    pub fn canonical_input(
        &self,
        context: &WorkContext,
        authenticated_exec: Hash64,
        prompt: &[u32],
        vocabulary: u32,
        max_input_positions: usize,
    ) -> Result<Vec<u32>, Gc2IdentityError> {
        if self.commitment()? != context.input_generator
            || self.tokens.iter().any(|token| *token >= vocabulary)
            || self.tokens.iter().copied().collect::<std::collections::BTreeSet<_>>().len() != self.tokens.len()
        {
            return Err(Gc2IdentityError::InvalidInputAlphabet);
        }
        let seed = context.effective_seed(authenticated_exec)?;
        let total = seed.as_byte_slice().len().checked_add(prompt.len()).ok_or(Gc2IdentityError::InputCapacity)?;
        if total > max_input_positions || prompt.iter().any(|token| *token >= vocabulary) {
            return Err(Gc2IdentityError::InputCapacity);
        }
        if Self::prompt_commitment(prompt)? != context.prompt {
            return Err(Gc2IdentityError::PromptCommitment);
        }
        let mut input = Vec::new();
        input.try_reserve_exact(total).map_err(|_| Gc2IdentityError::AllocationUnavailable)?;
        input.extend(seed.as_byte_slice().iter().map(|byte| self.tokens[usize::from(*byte)]));
        input.extend_from_slice(prompt);
        Ok(input)
    }
}

/// These are commitments to the actual numerical computation. An alias,
/// carrier, attestation subset, wrapper and arbitrary registration nonce are
/// deliberately absent from this identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize)]
pub struct CanonicalComputation {
    pub numerical_program_and_artifact: Hash64,
    pub input_and_initial_state: Hash64,
    pub prefix_origin_and_positions: Hash64,
    pub stop_and_readout_semantics: Hash64,
}

impl CanonicalComputation {
    pub fn work_key(&self) -> Result<Hash64, Gc2IdentityError> {
        commitment(b"MISAKA/PALW/GC2/computation/v1", self)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize)]
pub struct CertificationSubject {
    pub attempt: Hash64,
    pub work_key: Hash64,
    pub original_id: Hash64,
    pub roots: [Hash64; 4],
    pub counts: [u64; 4],
    pub ticket: [u8; 32],
}

impl CertificationSubject {
    pub fn subject_id(&self) -> Result<Hash64, Gc2IdentityError> {
        commitment(b"MISAKA/PALW/GC2/subject/v1", self)
    }

    pub fn certificate_id(&self, frozen_selection: Hash64) -> Result<Hash64, Gc2IdentityError> {
        commitment(b"MISAKA/PALW/GC2/certificate/v1", &(self.subject_id()?, frozen_selection))
    }
}

/// Exact, checked consensus work unit, using the original verified threshold.
pub fn work_weight(target: &[u8; 33], ticket: &[u8; 32]) -> Result<Uint512, Gc2IdentityError> {
    let threshold = exec_target_threshold(target).ok_or(Gc2IdentityError::InvalidTarget)?;
    if !threshold.admits_ticket_be(ticket) {
        return Err(Gc2IdentityError::IneligibleTicket);
    }
    let theta = match threshold {
        An1TargetThreshold257V1::MaxTwoPow256 => return Ok(Uint512::from(1u64)),
        An1TargetThreshold257V1::BelowTwoPow256(bytes) => {
            Uint512::from_be_bytes_var(&bytes).map_err(|_| Gc2IdentityError::InvalidTarget)?
        }
    };
    let numerator = Uint512::from(1u64) << 256u32;
    Ok(numerator.div_rem(theta).0)
}

/// SecurityParent history has to derive own work and cumulative score from
/// authenticated receipts. Header tips and uncredited descendants are absent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SecurityAnchorOrder {
    pub anchor: Hash64,
    pub score: Uint512,
}

impl SecurityAnchorOrder {
    pub fn extend(parent_score: Uint512, own: Uint512, anchor: Hash64) -> Result<Option<Self>, Gc2IdentityError> {
        if own == Uint512::from(0u64) {
            return Ok(None);
        }
        let (score, overflow) = parent_score.overflowing_add(own);
        if overflow {
            return Err(Gc2IdentityError::ScoreOverflow);
        }
        Ok(Some(Self { anchor, score }))
    }

    pub fn compare(&self, other: &Self) -> std::cmp::Ordering {
        self.score.cmp(&other.score).then_with(|| self.anchor.as_byte_slice().cmp(other.anchor.as_byte_slice()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_anchor_actually_changes_the_model_input_prefix() {
        let id = Hash64::from_u64_word;
        let alphabet = SeedTokenAlphabet { tokens: std::array::from_fn(|i| i as u32) };
        let prompt = [256, 257];
        let mut target = [0; 33];
        target[0] = 1;
        let context = WorkContext {
            network_id: id(1),
            genesis_hash: id(2),
            protocol_profile: id(3),
            original_contract: id(4),
            registration_id: id(5),
            registration_slot_key: id(6),
            execution_anchor: id(7),
            execution_anchor_state: id(8),
            execution_anchor_order: id(9),
            model_artifact: id(10),
            model_descriptor: id(11),
            rule: id(12),
            decoder: id(13),
            runtime_semantics: id(14),
            input_generator: alphabet.commitment().unwrap(),
            prompt: SeedTokenAlphabet::prompt_commitment(&prompt).unwrap(),
            exec_round: id(16),
            exec_slot: 0,
            exec_entropy_commitment: id(17),
            ticket_target: target,
            resource_envelope: id(18),
            expiry_policy: id(19),
        };
        let exec = id(20);
        let first = alphabet.canonical_input(&context, exec, &prompt, 258, 66).unwrap();
        assert_eq!(&first[..64], &context.effective_seed(exec).unwrap().as_byte_slice().map(u32::from));
        assert_eq!(&first[64..], &prompt);
        let other = WorkContext { execution_anchor: id(21), ..context };
        assert_ne!(context.attempt_context_key(exec), other.attempt_context_key(exec));
        assert_ne!(first, alphabet.canonical_input(&other, exec, &prompt, 258, 66).unwrap());
        assert_eq!(alphabet.canonical_input(&other, exec, &prompt, 258, 65), Err(Gc2IdentityError::InputCapacity));
        assert_eq!(alphabet.canonical_input(&other, exec, &[257, 256], 258, 66), Err(Gc2IdentityError::PromptCommitment));
    }

    #[test]
    fn weight_uses_a_strict_257_bit_target_without_rounding_or_overflow() {
        let mut threshold = [0; 33];
        threshold[0] = 1;
        assert_eq!(work_weight(&threshold, &[255; 32]), Ok(Uint512::from(1u64)));
        threshold[0] = 0;
        threshold[1] = 128;
        let mut ticket = [0; 32];
        ticket[0] = 127;
        assert_eq!(work_weight(&threshold, &ticket), Ok(Uint512::from(2u64)));
        ticket[0] = 128;
        assert_eq!(work_weight(&threshold, &ticket), Err(Gc2IdentityError::IneligibleTicket));
        assert_eq!(work_weight(&[0; 33], &[0; 32]), Err(Gc2IdentityError::IneligibleTicket));
        threshold[0] = 1;
        assert_eq!(work_weight(&threshold, &[0; 32]), Err(Gc2IdentityError::InvalidTarget));
    }

    #[test]
    fn uncredited_descendants_never_compete_and_scores_do_not_wrap() {
        let anchor = Hash64::from_u64_word(1);
        let own = Uint512::from(1u64);
        let zero = Uint512::from(0u64);
        let parent = SecurityAnchorOrder::extend(zero, own, anchor).unwrap().unwrap();
        assert_eq!(SecurityAnchorOrder::extend(parent.score, zero, Hash64::from_u64_word(2)), Ok(None));
        assert_eq!(SecurityAnchorOrder::extend(Uint512::MAX, own, anchor), Err(Gc2IdentityError::ScoreOverflow));
    }

    #[test]
    fn different_attempt_and_selection_ids_do_not_rename_the_same_numerical_work() {
        let id = Hash64::from_u64_word;
        let work = CanonicalComputation {
            numerical_program_and_artifact: id(1),
            input_and_initial_state: id(2),
            prefix_origin_and_positions: id(3),
            stop_and_readout_semantics: id(4),
        };
        let work_key = work.work_key().unwrap();
        let subject =
            CertificationSubject { attempt: id(5), work_key, original_id: id(6), roots: [id(7); 4], counts: [8; 4], ticket: [9; 32] };
        assert_ne!(subject.certificate_id(id(10)).unwrap(), subject.certificate_id(id(11)).unwrap());
        let distinct_attempt = CertificationSubject { attempt: id(12), ..subject };
        assert_ne!(subject.subject_id().unwrap(), distinct_attempt.subject_id().unwrap());
        assert_eq!(distinct_attempt.work_key, subject.work_key);
    }
}

#[cfg(test)]
mod isolated_context_boundary_tests {
    use super::*;
    #[test]
    fn gc2_prompt_checks_the_registered_root_and_count() {
        let prompt = [3, 7, 258];
        let root = crate::palw_prompt_ids_v1::prompt_token_ids_root_v1(&prompt).unwrap();
        assert_eq!(
            SeedTokenAlphabet::prompt_commitment(&prompt).unwrap(),
            SeedTokenAlphabet::prompt_commitment_from_root(root, 3).unwrap()
        );
        assert_ne!(
            SeedTokenAlphabet::prompt_commitment_from_root(root, 2).unwrap(),
            SeedTokenAlphabet::prompt_commitment(&prompt).unwrap()
        );
        assert!(SeedTokenAlphabet::prompt_commitment_from_root(Hash64::default(), 3).is_err());
    }
    #[test]
    fn gc2_container_label_uses_the_entire_key_in_its_own_domain() {
        let bytes = [7u8; 64];
        let a = container_attempt_label(Hash64::from_bytes(bytes));
        let mut tail = bytes;
        tail[63] ^= 1;
        assert_ne!(a, container_attempt_label(Hash64::from_bytes(tail)));
        assert_ne!(a.as_slice(), &bytes[..32]);
        let old_domain: [u8; 32] =
            sha3::Sha3_256::new().chain_update(b"misaka/palw/qf1/attempt/v1\0").chain_update(bytes).finalize().into();
        assert_ne!(a, old_domain);
    }
}

crate::palw_native_resource_v1::native_struct!(WorkContext; network_id, genesis_hash, protocol_profile, original_contract,
    registration_id, registration_slot_key, execution_anchor, execution_anchor_state, execution_anchor_order,
    model_artifact, model_descriptor, rule, decoder, runtime_semantics, input_generator, prompt, exec_round, exec_slot,
    exec_entropy_commitment, ticket_target, resource_envelope, expiry_policy);
crate::palw_native_resource_v1::native_struct!(CanonicalComputation; numerical_program_and_artifact, input_and_initial_state,
    prefix_origin_and_positions, stop_and_readout_semantics);
crate::palw_native_resource_v1::native_struct!(CertificationSubject; attempt, work_key, original_id, roots, counts, ticket);

#[cfg(test)]
pub(crate) mod mainnet_contract_tests;
