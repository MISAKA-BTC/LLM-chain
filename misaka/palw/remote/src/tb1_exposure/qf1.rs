//! RFC-0066 private, non-rewarding input adapter. The instance descriptor
//! identifies the immutable conversion and program supplied by its registrant.
use super::invalid;
use kaspa_consensus_core::{Hash64, palw_qf1 as qf1};
use std::io;

/// Both paths resolve the owner-signed registration. Only the non-paying local
/// input exercise is available before QF1 activation and an assessed instance.
#[derive(Clone, Copy)]
pub enum Qf1Use<'a> {
    LocalInference(&'a Qf1Prompt),
    /// A fresh owner-signed trial against the isolated paid genesis and a registered common YES.
    PrivatePaid {
        prompt: &'a Qf1Prompt,
        accepted: Hash64,
    },
    /// The descriptor is opened against the registered artifact and tokenizer before signing.
    RegisteredHex64 {
        deferred_award: Option<kaspa_consensus_core::palw_tb1::exec_registration::DeferredAwardTerms>,
        post_final: Option<kaspa_consensus_core::palw_tb1::exec_registration::PostFinalTerms>,
        split_filing_policy: Option<kaspa_consensus_core::palw_tb1::winner_capacity::SplitFilingPolicy>,
        local_evidence_policy: Option<kaspa_consensus_core::palw_tb1::winner_capacity::LocalEvidencePolicy>,
        court_policy: Option<kaspa_consensus_core::palw_tb1::winner_clock::Policy>,
        ticket_qualified_panel: bool,
        decoder: &'a qf1::decoder_spec::RegisteredDecoder,
        frame: &'a [u8],
        accepted: Hash64,
        source_digest: Hash64,
    },
    NewMining(&'a Qf1Prompt),
    /// Request a private close to record intent against a specific native vote.
    PrivateBallotIntent {
        prompt: &'a Qf1Prompt,
        accepted: Hash64,
    },
}

impl<'a> Qf1Use<'a> {
    pub(super) fn admitted(self) -> io::Result<&'a Qf1Prompt> {
        use kaspa_consensus_core::palw_mas1::{Assessment, new_mining_allowed};
        match self {
            Self::LocalInference(prompt) | Self::PrivatePaid { prompt, .. } => Ok(prompt),
            Self::PrivateBallotIntent { .. } => Err(invalid("QF1 mining intent remains on REVIEW_HOLD")),
            Self::RegisteredHex64 { .. } => Err(invalid("registered HEX64 requires its model-specific input frame")),
            Self::NewMining(prompt) => {
                // No adopted activation record, theorem/evaluation results or
                // canonical positive claim gates exist in this private reader.
                let evidence = Assessment::default();
                if new_mining_allowed(false, evidence.decision(), &evidence, &[], false) {
                    Ok(prompt)
                } else {
                    Err(invalid("MAS1 REVIEW_HOLD: QF1 new mining unavailable"))
                }
            }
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
        Ok(Self { tokenizer: expected, instance_descriptor, source_digest, prefix, middle, suffix, hex, job: job_ids })
    }

    #[cfg(feature = "private-tb1-tir")]
    pub(super) fn digit_token(&self, digit: u8) -> u32 {
        self.hex[usize::from(digit)]
    }

    pub fn job_tokens(&self) -> &[u32] {
        &self.job
    }

    pub(super) fn length(&self) -> io::Result<u32> {
        [self.prefix.len(), 64, self.middle.len(), self.job.len(), self.suffix.len()]
            .into_iter()
            .try_fold(0u32, |a, n| a.checked_add(n.try_into().ok()?))
            .ok_or_else(|| invalid("QF1 frame length overflow"))
    }

    /// Check the immutable job before its native EXEC seed is available.
    pub fn check_paid_job(
        &self,
        registration: &kaspa_consensus_core::palw_tb1::exec_registration::ExecRegistration<'_>,
    ) -> io::Result<()> {
        use kaspa_consensus_core::{
            palw_prompt_ids_v1::prompt_token_ids_root_v1, palw_tb1::exec_registration::ExecRegistrationProfile,
        };
        let ExecRegistrationProfile::PrivatePaidQf1 { descriptor, source, .. } = registration.profile else {
            return Err(invalid("not a signed private paid trial"));
        };
        if self.instance_descriptor != descriptor
            || source.as_bytes() != self.source_digest
            || self.tokenizer != registration.tokenizer
            || self.job.len() != registration.job_tokens as usize
            || prompt_token_ids_root_v1(&self.job).ok() != Some(registration.job)
        {
            return Err(invalid("job, tokenizer or descriptor differs from the signed original"));
        }
        qf1::check_capacity(self.length()?, registration.decode_tokens).map_err(invalid)?;
        Ok(())
    }

    /// Rebuild the numerical input from the owner-signed job and the native EXEC seed.
    pub fn paid_frame(
        &self,
        registration: &kaspa_consensus_core::palw_tb1::exec_registration::ExecRegistration<'_>,
        attempt: &[u8; 32],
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
