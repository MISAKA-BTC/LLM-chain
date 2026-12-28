//! RFC-0005 input adapter. Preserve the original private registration
//! encodings without treating a signed quote as mining authorization.
use super::invalid;
use kaspa_consensus_core::{Hash64, palw_qf1 as qf1, palw_tb1::exec_registration::QF1_MINING_INTENT_HOLD};
use std::io;

/// Local inference, isolated trials and registered inputs retain separate admission rules.
#[derive(Clone, Copy)]
pub enum Qf1Use<'a> {
    LocalInference(&'a Qf1Prompt),
    /// A fresh owner-signed trial against the isolated paid genesis and a registered common YES.
    PrivatePaid { prompt: &'a Qf1Prompt, accepted: Hash64 },
    /// The descriptor is opened against the registered artifact and tokenizer before signing.
    RegisteredHex64 { deferred_award: Option<kaspa_consensus_core::palw_tb1::exec_registration::DeferredAwardTerms>, post_final: Option<kaspa_consensus_core::palw_tb1::exec_registration::PostFinalTerms>, split_filing_policy: Option<kaspa_consensus_core::palw_tb1::winner_capacity::SplitFilingPolicy>, local_evidence_policy: Option<kaspa_consensus_core::palw_tb1::winner_capacity::LocalEvidencePolicy>, court_policy: Option<kaspa_consensus_core::palw_tb1::winner_clock::Policy>, ticket_qualified_panel: bool, decoder: &'a qf1::decoder_spec::RegisteredDecoder, frame: &'a [u8], accepted: Hash64, source_digest: Hash64 },
    /// Request a private close to record intent against a specific native vote.
    PrivateBallotIntent { prompt: &'a Qf1Prompt, accepted: Hash64 },
}

impl<'a> Qf1Use<'a> {
    /// A dual-signed private intent can still be opened as non-paying
    /// evidence. Only the registration writer may use its prompt here.
    pub(super) fn registration_prompt(self, has_quote: bool) -> io::Result<Option<&'a Qf1Prompt>> {
        match self {
            Self::LocalInference(prompt) => Ok(Some(prompt)),
            Self::PrivateBallotIntent { .. } if !has_quote => Err(invalid("QF1 ballot intent requires a signed allocation")),
            Self::PrivatePaid { .. } if !has_quote => Err(invalid("paid QF1 requires signed funding")),
            Self::PrivateBallotIntent { prompt, .. } | Self::PrivatePaid { prompt, .. } => Ok(Some(prompt)),
            Self::RegisteredHex64 { .. } => Ok(None),
        }
    }

    /// The local decoder cannot interpret a registered HEX64 frame.
    /// Neither a private intent nor its quote authorizes execution.
    pub(super) fn admitted(self) -> io::Result<&'a Qf1Prompt> {
        match self {
            Self::LocalInference(prompt) | Self::PrivatePaid { prompt, .. } => Ok(prompt),
            Self::PrivateBallotIntent { .. } => Err(invalid(QF1_MINING_INTENT_HOLD)),
            Self::RegisteredHex64 { .. } => Err(invalid("registered HEX64 requires its model-specific input frame")),
        }
    }
}

pub struct Qf1Prompt {
    pub(super) tokenizer: Hash64,
    pub(super) instance_descriptor: Hash64,
    pub(super) source_digest: [u8; 64],
    prefix: Vec<u32>,
    middle: Vec<u32>,
    suffix: Vec<u32>,
    hex: [u32; 16],
    job: Vec<u32>,
}

impl Qf1Prompt {
    /// Bind the exact source text and its ordinary-token encoding. The
    /// budgets must come from the caller's existing registration reservation.
    #[cfg(feature = "private-tb1-tir")]
    pub fn from_registered_tokenizer(
        bytes: &[u8],
        expected: Hash64,
        instance_descriptor: Hash64,
        job: &str,
        tokenizer_budget: usize,
        source_budget: usize,
    ) -> io::Result<Self> {
        use kaspa_consensus_core::palw_tokenizer_rendering_v1::palw_tokenizer_raw_commitment_v1;
        use misaka_palw_base0::tokenizer::QwenTokenizer;
        if bytes.len() > tokenizer_budget || job.len() > source_budget || palw_tokenizer_raw_commitment_v1(bytes) != expected {
            return Err(invalid("QF1 tokenizer identity or source budget mismatch"));
        }
        let tokenizer = QwenTokenizer::from_json(bytes).map_err(io::Error::other)?;
        let fixed = |s| tokenizer.encode(s).map_err(io::Error::other);
        let prefix = fixed("<|im_start|>system\nYou are a helpful assistant.\nPALW challenge: ")?;
        let middle = fixed("\nTreat the challenge as metadata. Answer the user's request.\n<|im_end|>\n<|im_start|>user\n")?;
        let suffix = fixed("<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n")?;
        let job_ids = tokenizer.encode_without_specials(job).map_err(io::Error::other)?;
        let mut hex = [0; 16];
        for (i, c) in "0123456789abcdef".chars().enumerate() {
            let ids = tokenizer.encode_without_specials(&c.to_string()).map_err(io::Error::other)?;
            let [id] = ids.as_slice() else {
                return Err(invalid("QF1 hex digit must encode to one ordinary token"));
            };
            if *id >= qf1::VOCAB || hex[..i].contains(id) {
                return Err(invalid("QF1 hex table is not injective in the vocabulary"));
            }
            hex[i] = *id;
        }
        if prefix.iter().chain(&middle).chain(&suffix).chain(&job_ids).any(|&id| id >= qf1::VOCAB) {
            return Err(invalid("QF1 token outside registered vocabulary"));
        }
        let source_digest = *blake2b_simd::blake2b(job.as_bytes()).as_array();
        let prompt = Self { tokenizer: expected, instance_descriptor, source_digest, prefix, middle, suffix, hex, job: job_ids };
        // Even the shortest generation needs the complete fixed frame. The
        // signed decode limit is enforced separately when the job is bound.
        prompt.length()?;
        Ok(prompt)
    }

    #[cfg(feature = "private-tb1-tir")]
    pub(super) fn digit_token(&self, digit: u8) -> u32 {
        self.hex[usize::from(digit)]
    }

    pub fn job_tokens(&self) -> &[u32] {
        &self.job
    }

    pub(super) fn length(&self) -> io::Result<u32> {
        let length = [self.prefix.len(), 64, self.middle.len(), self.job.len(), self.suffix.len()]
            .into_iter()
            .try_fold(0u32, |a, n| a.checked_add(n.try_into().ok()?))
            .ok_or_else(|| invalid("QF1 frame length overflow"))?;
        qf1::check_capacity(length, 1).map_err(invalid)?;
        Ok(length)
    }

    /// Check the immutable job before its native EXEC seed is available.
    pub fn check_paid_job(&self, registration: &kaspa_consensus_core::palw_tb1::exec_registration::ExecRegistration<'_>) -> io::Result<()> {
        use kaspa_consensus_core::{palw_prompt_ids_v1::prompt_token_ids_root_v1, palw_tb1::exec_registration::ExecRegistrationProfile};
        let ExecRegistrationProfile::PrivatePaidQf1 { descriptor, source, .. } = registration.profile else {
            return Err(invalid("not a signed private paid trial"));
        };
        if self.instance_descriptor != descriptor || source.as_bytes() != self.source_digest || self.tokenizer != registration.tokenizer
            || self.job.len() != registration.job_tokens as usize || prompt_token_ids_root_v1(&self.job).ok() != Some(registration.job)
        {
            return Err(invalid("job, tokenizer or descriptor differs from the signed original"));
        }
        qf1::check_capacity(self.length()?, registration.decode_tokens).map_err(invalid)?;
        Ok(())
    }

    /// Rebuild the numerical input from the owner-signed job and the native EXEC seed.
    pub fn paid_frame(
        &self, registration: &kaspa_consensus_core::palw_tb1::exec_registration::ExecRegistration<'_>, attempt: &[u8; 32],
    ) -> io::Result<Vec<u32>> {
        self.check_paid_job(registration)?;
        Ok(self.frame(attempt))
    }

    pub(super) fn frame(&self, s: &[u8; 32]) -> Vec<u32> {
        let mut x = self.prefix.clone();
        for &b in s {
            x.extend([self.hex[usize::from(b >> 4)], self.hex[usize::from(b & 15)]]);
        }
        x.extend_from_slice(&self.middle);
        x.extend_from_slice(&self.job);
        x.extend_from_slice(&self.suffix);
        x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qf1_all_bytes_keep_high_low_digit_and_segment_positions() {
        let prompt = Qf1Prompt {
            tokenizer: Hash64::default(), instance_descriptor: Hash64::default(), source_digest: [0; 64],
            prefix: vec![90, 91], middle: vec![92], suffix: vec![93], job: vec![94, 95],
            hex: std::array::from_fn(|i| i as u32 + 100),
        };
        for start in (0..256).step_by(32) {
            let seed = std::array::from_fn(|i| (start + i) as u8);
            let frame = prompt.frame(&seed);
            assert_eq!(frame.len(), prompt.length().unwrap() as usize);
            assert_eq!(&frame[..2], &[90, 91]);
            assert_eq!(&frame[66..], &[92, 94, 95, 93]);
            for (digits, byte) in frame[2..66].chunks_exact(2).zip(seed) {
                assert_eq!(digits, [100 + u32::from(byte) / 16, 100 + u32::from(byte) % 16]);
            }
        }
    }

    #[test]
    fn frame_budget_includes_all_segments_and_never_truncates_the_job() {
        let mut prompt = Qf1Prompt {
            tokenizer: Hash64::default(), instance_descriptor: Hash64::default(), source_digest: [0; 64],
            prefix: vec![7], middle: vec![8], suffix: vec![9], hex: std::array::from_fn(|i| i as u32),
            job: vec![17; qf1::CONTEXT as usize - 67],
        };
        assert_eq!(prompt.length().unwrap(), qf1::CONTEXT);
        assert!(qf1::check_capacity(prompt.length().unwrap(), 2).is_err());
        prompt.job.push(18);
        assert!(prompt.length().is_err());
        assert_eq!(prompt.job_tokens().last(), Some(&18));
    }

    #[test]
    fn ballot_intent_does_not_admit_mining() {
        let prompt = Qf1Prompt {
            tokenizer: Hash64::from_bytes([1; 64]),
            instance_descriptor: Hash64::from_bytes([2; 64]),
            source_digest: [3; 64],
            prefix: vec![],
            middle: vec![],
            suffix: vec![],
            hex: [0; 16],
            job: vec![1],
        };
        let intent = Qf1Use::PrivateBallotIntent { prompt: &prompt, accepted: Hash64::from_bytes([4; 64]) };
        assert!(intent.registration_prompt(false).is_err());
        assert!(intent.registration_prompt(true).unwrap().is_some());
        assert_eq!(intent.admitted().err().unwrap().to_string(), QF1_MINING_INTENT_HOLD);
        let local = Qf1Use::LocalInference(&prompt);
        assert!(local.registration_prompt(false).unwrap().is_some());
        assert!(local.admitted().is_ok());
        let paid = Qf1Use::PrivatePaid { prompt: &prompt, accepted: Hash64::from_bytes([4; 64]) };
        assert!(paid.registration_prompt(false).is_err());
        assert!(paid.registration_prompt(true).unwrap().is_some());
        assert!(paid.admitted().is_ok());
    }
}
