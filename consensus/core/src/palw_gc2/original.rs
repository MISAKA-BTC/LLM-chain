//! The GC2 annex preserves the legacy Original prefix while authenticating
//! the complete 512-bit attempt and the exact numerical input separately.
use super::{
    anchor::AnchoredWorkContext,
    container_attempt_label,
    profile::Gc2Profile,
    runtime::{DerivedInput, ORIGINAL_BINDING_DOMAIN, OriginalBinding, Runtime},
};
use crate::{
    Hash64,
    mldsa87_primitives::MLDSA87_SIGNATURE_LEN,
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_state_v2::gc2_original_receipt::OriginalSource,
    palw_tb1::{exec_registration::ExecRegistration, qf1_original_carrier::Qf1OriginalCarrier, winner_clock},
};
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87Signature, MLDSA87VerificationKey};
use sha3::{Digest, Sha3_512};

pub const ANNEX_TAG: &[u8; 8] = b"MSKGC2O1";
pub const ANNEX_TAG_V2: &[u8; 8] = b"MSKGC2O2";
pub const ANNEX_BYTES: usize = ANNEX_TAG.len() + OriginalBinding::WIRE_BYTES + MLDSA87_SIGNATURE_LEN;

/// Local allocation pressure remains distinct from an invalid prompt opening.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OriginalOpeningError {
    Invalid(&'static str),
    Capacity,
}

/// O2 retains the actual original prompt without a second Original carrier.
/// Decoding borrows the exact byte span; registration bounds/root precede any
/// token-vector allocation. The tokens are not a work/credit capability.
#[derive(Clone, Copy, Debug)]
pub struct JobTokenOpening<'a> {
    repr: JobTokens<'a>,
    count: u32,
}
#[derive(Clone, Copy, Debug)]
enum JobTokens<'a> {
    Wire(&'a [u8]),
    Tokens(&'a [u32]),
}
impl<'a> JobTokenOpening<'a> {
    pub fn from_tokens(tokens: &'a [u32]) -> Result<Self, &'static str> {
        let count = u32::try_from(tokens.len()).map_err(|_| "GC2 prompt count overflow")?;
        annex_bytes_for_job(count)?;
        Ok(Self { repr: JobTokens::Tokens(tokens), count })
    }
    fn from_wire(bytes: &'a [u8]) -> Result<Self, &'static str> {
        let (count, tokens) = bytes.split_first_chunk::<4>().ok_or("truncated GC2 prompt count")?;
        let count = u32::from_le_bytes(*count);
        if annex_bytes_for_job(count)?.checked_sub(ANNEX_BYTES) != Some(bytes.len()) {
            return Err("GC2 prompt count differs from exact wire length");
        }
        Ok(Self { repr: JobTokens::Wire(tokens), count })
    }
    pub fn count(&self) -> u32 {
        self.count
    }
    pub fn tokens(&self) -> impl ExactSizeIterator<Item = u32> + '_ {
        (0..self.count as usize).map(|i| match self.repr {
            JobTokens::Wire(bytes) => u32::from_le_bytes(bytes[4 * i..4 * i + 4].try_into().expect("checked prompt span")),
            JobTokens::Tokens(ids) => ids[i],
        })
    }
    pub fn matches_tokens(&self, ids: &[u32]) -> bool {
        self.count as usize == ids.len() && self.tokens().eq(ids.iter().copied())
    }
    pub fn check_prompt(&self, expected: Hash64) -> Result<(), &'static str> {
        let root = crate::palw_prompt_ids_v1::prompt_token_ids_root_from_iter_v1(self.count, self.tokens())?;
        let commitment =
            super::SeedTokenAlphabet::prompt_commitment_from_root(root, self.count).map_err(|_| "invalid GC2 prompt commitment")?;
        (commitment == expected).then_some(()).ok_or("GC2 prompt opening differs from original context")
    }
    pub fn read_for_registration(&self, registration: &ExecRegistration<'_>) -> Result<Vec<u32>, &'static str> {
        self.read_for_registration_native_v1(registration).map_err(|error| match error {
            OriginalOpeningError::Invalid(why) => why,
            OriginalOpeningError::Capacity => "GC2 prompt allocation unavailable",
        })
    }

    pub fn read_for_registration_native_v1(&self, registration: &ExecRegistration<'_>) -> Result<Vec<u32>, OriginalOpeningError> {
        (|| -> Result<(), &'static str> {
            let room = registration
                .max_positions
                .checked_sub(super::runtime::SEED_TOKENS)
                .and_then(|n| n.checked_sub(registration.decode_tokens.checked_sub(1)?))
                .ok_or("GC2 prompt exceeds runtime geometry")?;
            if self.count != registration.job_tokens || self.count > room || self.tokens().any(|id| id >= registration.vocab) {
                return Err("GC2 prompt count or vocabulary differs from original registration");
            }
            let root = crate::palw_prompt_ids_v1::prompt_token_ids_root_from_iter_v1(self.count, self.tokens())?;
            if root != registration.job {
                return Err("GC2 prompt opening differs from signed token root");
            }
            Ok(())
        })()
        .map_err(OriginalOpeningError::Invalid)?;
        let mut ids = Vec::new();
        ids.try_reserve_exact(self.count as usize).map_err(|_| OriginalOpeningError::Capacity)?;
        ids.extend(self.tokens());
        Ok(ids)
    }
}

pub fn annex_bytes_for_job(job_tokens: u32) -> Result<usize, &'static str> {
    usize::try_from(job_tokens)
        .ok()
        .and_then(|n| n.checked_mul(4))
        .and_then(|n| n.checked_add(ANNEX_BYTES + 4))
        .ok_or("GC2 Original annex size overflow")
}

#[derive(Clone, Copy, Debug)]
pub struct OriginalAnnex<'a> {
    pub binding: OriginalBinding,
    pub signature: &'a [u8; MLDSA87_SIGNATURE_LEN],
    pub job_tokens: Option<JobTokenOpening<'a>>,
}

pub(crate) fn body_digest(counts: [u64; 4], roots: [Hash64; 4], ticket: [u8; 32]) -> Hash64 {
    Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(b"MISAKA/PALW/GC2/original-body/v1")
            .chain_update(borsh::to_vec(&(counts, roots, ticket)).expect("fixed Original subject"))
            .finalize()
            .into(),
    )
}

impl<'a> OriginalAnnex<'a> {
    pub fn decode(bytes: &'a [u8]) -> Result<Self, &'static str> {
        let (bytes, job_tokens) = if let Some(bytes) = bytes.strip_prefix(ANNEX_TAG) {
            if bytes.len() != ANNEX_BYTES - ANNEX_TAG.len() {
                return Err("invalid GC2 O1 annex length");
            }
            (bytes, None)
        } else if let Some(bytes) = bytes.strip_prefix(ANNEX_TAG_V2) {
            let fixed = ANNEX_BYTES - ANNEX_TAG_V2.len();
            if bytes.len() < fixed {
                return Err("truncated GC2 O2 annex");
            }
            let opening = JobTokenOpening::from_wire(&bytes[fixed..])?;
            (&bytes[..fixed], Some(opening))
        } else {
            return Err("unknown GC2 Original annex");
        };
        let binding: OriginalBinding =
            borsh::from_slice(&bytes[..OriginalBinding::WIRE_BYTES]).map_err(|_| "invalid GC2 Original binding")?;
        if binding.version != 1
            || [binding.execution_context, binding.attempt, binding.work_key, binding.original, binding.body]
                .contains(&Hash64::default())
        {
            return Err("invalid GC2 Original binding shape");
        }
        let signature = bytes[OriginalBinding::WIRE_BYTES..].try_into().map_err(|_| "invalid GC2 Original signature length")?;
        Ok(Self { binding, signature, job_tokens })
    }

    pub fn encoded_len(&self) -> usize {
        self.job_tokens.as_ref().map_or(ANNEX_BYTES, |ids| annex_bytes_for_job(ids.count()).expect("checked prompt span"))
    }
    pub fn append_to(&self, payload: &mut Vec<u8>) {
        payload.extend_from_slice(if self.job_tokens.is_some() { ANNEX_TAG_V2 } else { ANNEX_TAG });
        payload.extend(borsh::to_vec(&self.binding).expect("fixed GC2 Original binding"));
        payload.extend_from_slice(self.signature);
        if let Some(ids) = &self.job_tokens {
            payload.extend_from_slice(&ids.count().to_le_bytes());
            for id in ids.tokens() {
                payload.extend_from_slice(&id.to_le_bytes());
            }
        }
    }

    /// This authenticates the full declaration and old container binding.
    /// Its match to the recomputed input is checked by VerifiedOriginalInput
    /// or an immutable selected source; this function alone grants no credit.
    pub(crate) fn check_owner(
        &self,
        registration: &ExecRegistration<'_>,
        reference: Moe2AwardReference,
        original: &Qf1OriginalCarrier<'_>,
    ) -> Result<(), &'static str> {
        let (counts, roots) = original.counts_and_roots();
        if registration.gc2_terms.is_none()
            || self.binding.version != 1
            || self.binding.original != reference.claim
            || container_attempt_label(self.binding.attempt) != reference.attempt
            || self.binding.body != body_digest(counts, roots, *original.ticket())
        {
            return Err("GC2 Original annex differs from its signed body or reference");
        }
        if let Some(opening) = &self.job_tokens {
            let terms = registration.gc2_terms.ok_or("O2 requires new GC2 registration")?;
            if opening.count() != registration.job_tokens {
                return Err("O2 count differs from original registration");
            }
            opening.check_prompt(terms.prompt)?;
        }
        let key = MLDSA87VerificationKey::new(*registration.owner);
        let signature = MLDSA87Signature::new(*self.signature);
        let message = self.binding.message().map_err(|_| "invalid GC2 binding message")?;
        ml_dsa_87::portable::verify(&key, message.as_byte_slice(), ORIGINAL_BINDING_DOMAIN, &signature)
            .map_err(|_| "invalid GC2 Original binding signature")
    }
}

/// A producer packet with independently recomputed GC2 input. No block hash,
/// accepted state, receipt or credit exists at this stage. It can only supply
/// the normal template/submission policy check; normal admission binds a real
/// candidate separately. A public ProposedInput cannot construct this type.
#[derive(Clone)]
pub struct VerifiedOriginalPacket {
    profile: Gc2Profile,
    work: super::WorkContext,
    computation: super::CanonicalComputation,
    authenticated_exec: Hash64,
    subject: super::CertificationSubject,
    registration: Hash64,
    terms: super::registration::RegistrationTerms,
    reference: Moe2AwardReference,
    open_daa: u64,
    deadline: u64,
    funding_ref: Hash64,
    forfeiture: Option<super::registration::AcceptedForfeitureTerms>,
    material_bytes: u64,
    storage_policy: Option<winner_clock::Policy>,
}

impl VerifiedOriginalPacket {
    #[allow(clippy::too_many_arguments)]
    pub fn verify(
        profile: Gc2Profile,
        anchor: &AnchoredWorkContext,
        runtime: &Runtime,
        input: &DerivedInput,
        registration: &ExecRegistration<'_>,
        funding_ref: Hash64,
        reference: Moe2AwardReference,
        original: &Qf1OriginalCarrier<'_>,
    ) -> Result<Self, &'static str> {
        let work = *anchor.work();
        let terms = registration.gc2_terms.ok_or("GC2 Original requires its signed registration wrapper")?;
        terms.check_profile(profile, registration).map_err(|_| "GC2 Original registration profile differs")?;
        if !registration.ticket_qualified_panel
            || registration.court_policy.is_none()
            || work.protocol_profile != profile.id()
            || work.registration_id != Hash64::from_bytes(registration.key)
            || work.execution_anchor != reference.close
            || work.exec_slot != reference.slot
            || anchor.reservation() != reference.reservation
            || input.container_label() != reference.attempt
            || input.context_id() != work.execution_context_id().map_err(|_| "invalid GC2 execution context")?
        {
            return Err("GC2 Original does not match its authenticated registration/slot/input");
        }
        let annex = original.gc2.as_ref().ok_or("new GC2 Original requires its full-width annex")?;
        let opening = annex.job_tokens.as_ref().ok_or("new GC2 Original requires O2 prompt opening")?;
        if opening.count() != registration.job_tokens
            || !opening.matches_tokens(
                input.tokens().get(super::runtime::SEED_TOKENS as usize..).ok_or("GC2 input is shorter than its seed prefix")?,
            )
        {
            return Err("GC2 Original prompt differs from recomputed runtime input");
        }
        opening.check_prompt(terms.prompt)?;
        let (counts, roots) = original.counts_and_roots();
        runtime
            .verify_original_binding(input, reference.claim, counts, roots, *original.ticket(), &annex.binding, annex.signature)
            .map_err(|_| "GC2 Original full-width signature or numerical input differs")?;
        let subject = runtime
            .certification_subject(input, reference.claim, counts, roots, *original.ticket())
            .map_err(|_| "invalid GC2 Original subject")?;
        let forfeiture = terms.accepted_forfeiture(profile, registration).map_err(|_| "invalid GC2 forfeiture consent")?;
        Ok(Self {
            profile,
            work,
            computation: *input.computation(),
            authenticated_exec: input.authenticated_exec(),
            subject,
            registration: Hash64::from_bytes(registration.key),
            terms,
            reference,
            open_daa: registration.open_daa,
            deadline: registration.deadline_exclusive_daa,
            funding_ref,
            forfeiture,
            material_bytes: runtime.winner_reserved_bytes().map_err(|_| "invalid GC2 material reservation")?,
            storage_policy: runtime.winner_storage_policy().map_err(|_| "invalid GC2 storage policy")?,
        })
    }
    pub(crate) fn check_registration(
        &self,
        registration: &ExecRegistration<'_>,
        reference: Moe2AwardReference,
    ) -> Result<(), &'static str> {
        if Hash64::from_bytes(registration.key) != self.registration
            || registration.gc2_terms != Some(self.terms)
            || registration.open_daa != self.open_daa
            || registration.deadline_exclusive_daa != self.deadline
            || reference != self.reference
        {
            return Err("GC2 producer packet differs from exact signed slot");
        }
        Ok(())
    }
    pub(crate) fn check_carrier(&self, original: &Qf1OriginalCarrier<'_>) -> Result<(), &'static str> {
        let annex = original.gc2.as_ref().ok_or("GC2 packet lost its annex")?;
        let opening = annex.job_tokens.as_ref().ok_or("GC2 packet lost its O2 prompt")?;
        opening.check_prompt(self.work.prompt)?;
        let (counts, roots) = original.counts_and_roots();
        if (counts, roots, *original.ticket()) != (self.subject.counts, self.subject.roots, self.subject.ticket)
            || annex.binding.attempt != self.subject.attempt
            || annex.binding.work_key != self.subject.work_key
            || annex.binding.original != self.subject.original_id
            || annex.binding.execution_context != self.work.execution_context_id().map_err(|_| "invalid GC2 packet context")?
            || annex.binding.body != body_digest(counts, roots, *original.ticket())
        {
            return Err("GC2 producer packet differs from verified full-width body");
        }
        Ok(())
    }
    pub(crate) fn funding_ref(&self) -> Hash64 {
        self.funding_ref
    }
    pub(crate) fn material_bytes(&self) -> u64 {
        self.material_bytes
    }
    pub(crate) fn storage_policy(&self) -> Option<winner_clock::Policy> {
        self.storage_policy
    }

    fn bind(self, original_block: Hash64) -> Result<VerifiedOriginalInput, &'static str> {
        if original_block == Hash64::default() {
            return Err("GC2 Original requires an actual candidate identity");
        }
        let source = OriginalSource {
            version: self.terms.version,
            work: self.work,
            computation: self.computation,
            authenticated_exec: self.authenticated_exec,
            subject: self.subject,
            original_block,
            open_daa: self.open_daa,
            deadline: self.deadline,
            reservation: self.reference.reservation,
            funding_ref: self.funding_ref,
            forfeiture: self.forfeiture,
        };
        source.check_manifest(self.profile.manifest()).map_err(|_| "invalid GC2 Original source binding")?;
        Ok(VerifiedOriginalInput { source, material_bytes: self.material_bytes, storage_policy: self.storage_policy })
    }
}

/// Full input bound to one actual Original block by normal admission. The
/// producer-only packet carries no such block identity.
#[derive(Clone)]
pub struct VerifiedOriginalInput {
    pub(crate) source: OriginalSource,
    material_bytes: u64,
    storage_policy: Option<winner_clock::Policy>,
}
impl VerifiedOriginalInput {
    #[allow(clippy::too_many_arguments)]
    pub fn verify(
        profile: Gc2Profile,
        anchor: &AnchoredWorkContext,
        runtime: &Runtime,
        input: &DerivedInput,
        registration: &ExecRegistration<'_>,
        funding_ref: Hash64,
        reference: Moe2AwardReference,
        original_block: Hash64,
        original: &Qf1OriginalCarrier<'_>,
    ) -> Result<Self, &'static str> {
        VerifiedOriginalPacket::verify(profile, anchor, runtime, input, registration, funding_ref, reference, original)?
            .bind(original_block)
    }
    pub fn claim(&self) -> Hash64 {
        self.source.subject.original_id
    }
    pub fn canonical_attempt(&self) -> Hash64 {
        self.source.subject.attempt
    }
    pub fn work_key(&self) -> Hash64 {
        self.source.subject.work_key
    }
    pub fn original_block(&self) -> Hash64 {
        self.source.original_block
    }
    pub(crate) fn material_bytes(&self) -> u64 {
        self.material_bytes
    }
    pub(crate) fn storage_policy(&self) -> Option<winner_clock::Policy> {
        self.storage_policy
    }
    pub(crate) fn check_registration(
        &self,
        registration: &ExecRegistration<'_>,
        reference: Moe2AwardReference,
    ) -> Result<(), &'static str> {
        self.source.check_registration(registration, reference)
    }
    pub(crate) fn check_carrier(&self, original: &Qf1OriginalCarrier<'_>) -> Result<(), &'static str> {
        self.source.check_carrier(original)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_tb1::qf1_original_carrier::{QF1_ORIGINAL_BODY_BYTES, TAG};

    #[test]
    fn gc2_annex_is_exact_and_preserves_the_legacy_original_prefix() {
        let h = Hash64::from_u64_word;
        let binding =
            OriginalBinding { version: 1, execution_context: h(1), attempt: h(2), work_key: h(3), original: h(4), body: h(5) };
        let annex = OriginalAnnex { binding, signature: &[6; MLDSA87_SIGNATURE_LEN], job_tokens: None };
        let body = [7; QF1_ORIGINAL_BODY_BYTES];
        let signature = [8; MLDSA87_SIGNATURE_LEN];
        let old = Qf1OriginalCarrier { body: &body, signature: &signature, gc2: None }.encode();
        assert_eq!(old.len(), TAG.len() + QF1_ORIGINAL_BODY_BYTES + MLDSA87_SIGNATURE_LEN);
        let new = Qf1OriginalCarrier { body: &body, signature: &signature, gc2: Some(annex) }.encode();
        assert_eq!(ANNEX_BYTES, 4957);
        assert_eq!(&new[..old.len()], old.as_slice());
        let parsed = Qf1OriginalCarrier::decode(&new).unwrap();
        assert_eq!(parsed.gc2.unwrap().binding, binding);
        assert!(Qf1OriginalCarrier::decode(&old).unwrap().gc2.is_none());
        for length in [old.len() + 1, new.len() - 1] {
            assert!(Qf1OriginalCarrier::decode(&new[..length]).is_err());
        }
        let mut extra = new.clone();
        extra.push(0);
        assert!(Qf1OriginalCarrier::decode(&extra).is_err());
        for at in [old.len(), old.len() + 8] {
            let mut changed = new.clone();
            changed[at] ^= 0x80;
            assert!(Qf1OriginalCarrier::decode(&changed).is_err());
        }
        let mut zero = new.clone();
        zero[old.len() + 10..old.len() + 74].fill(0);
        assert!(Qf1OriginalCarrier::decode(&zero).is_err());
    }
}

#[cfg(test)]
mod o2_tests {
    use super::*;
    use crate::palw_tb1::qf1_original_carrier::{QF1_ORIGINAL_BODY_BYTES, Qf1OriginalCarrier};
    #[test]
    fn gc2_o2_carries_exact_original_prompt_and_rejects_unbounded_or_trailing_counts() {
        let h = Hash64::from_u64_word;
        let ids = [270, 271, 272];
        let opening = JobTokenOpening::from_tokens(&ids).unwrap();
        let prompt = super::super::SeedTokenAlphabet::prompt_commitment(&ids).unwrap();
        opening.check_prompt(prompt).unwrap();
        assert!(opening.check_prompt(super::super::SeedTokenAlphabet::prompt_commitment(&[270, 271, 273]).unwrap()).is_err());
        let annex = OriginalAnnex {
            binding: OriginalBinding {
                version: 1,
                execution_context: h(1),
                attempt: h(2),
                work_key: h(3),
                original: h(4),
                body: h(5),
            },
            signature: &[6; MLDSA87_SIGNATURE_LEN],
            job_tokens: Some(opening),
        };
        let carrier =
            Qf1OriginalCarrier { body: &[7; QF1_ORIGINAL_BODY_BYTES], signature: &[8; MLDSA87_SIGNATURE_LEN], gc2: Some(annex) };
        let mut bytes = Vec::new();
        annex.append_to(&mut bytes);
        assert_eq!(bytes.len(), 4961 + 4 * ids.len());
        assert_eq!(bytes.len(), annex.encoded_len());
        assert_eq!(bytes.len(), annex_bytes_for_job(ids.len() as u32).unwrap());
        let decoded = OriginalAnnex::decode(&bytes).unwrap();
        assert!(decoded.job_tokens.unwrap().matches_tokens(&ids));
        let wire = carrier.encode();
        assert_eq!(Qf1OriginalCarrier::decode(&wire).unwrap().gc2.unwrap().encoded_len(), bytes.len());
        let mut count = bytes.clone();
        count[ANNEX_BYTES..ANNEX_BYTES + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(OriginalAnnex::decode(&count).is_err());
        let mut trailing = bytes.clone();
        trailing.extend_from_slice(&[0; 4]);
        assert!(OriginalAnnex::decode(&trailing).is_err());
        assert!(OriginalAnnex::decode(&bytes[..bytes.len() - 1]).is_err());
        let mut wrong_version = bytes;
        wrong_version[7] = b'3';
        assert!(OriginalAnnex::decode(&wrong_version).is_err());
    }
}

crate::palw_native_resource_v1::native_struct!(VerifiedOriginalInput;source,material_bytes,storage_policy);
