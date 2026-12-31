//! Direct Court checks for the pinned QF1-HEX64-CHAT1 frame and Init.
use super::{
    CONTEXT, TreeBuilder, TreeKind, TreeRoot, check_capacity,
    readout_court::read_opening,
    terminal::{Qf1TerminalContext, TerminalOutcome},
};
use crate::{
    Hash64,
    palw_prompt_ids_v1::prompt_token_ids_root_v1,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::exec_registration::{ExecRegistration, ExecRegistrationProfile},
};

// RFC-0066 §3.1 applied separately to the three literal segments and each hex digit
// with the fixed Qwen tokenizer. The Court does not accept an adapter from the challenger.
const TOKENIZER: Hash64 = Hash64::from_bytes([
    0x10, 0xed, 0x14, 0xbc, 0x48, 0x93, 0x7b, 0xd8, 0x36, 0xb3, 0x09, 0x44, 0x70, 0x40, 0xa8, 0xd4, 0x3d, 0x38, 0xf1, 0x03, 0xfd,
    0xe3, 0x96, 0x82, 0xf7, 0xf9, 0xf2, 0xc4, 0xcb, 0xb6, 0xb4, 0xb4, 0x66, 0x66, 0x58, 0xab, 0x71, 0xed, 0x3d, 0x90, 0xde, 0x7c,
    0x6e, 0x2e, 0x00, 0xcc, 0xe2, 0x1c, 0x01, 0x86, 0x3b, 0x44, 0x03, 0xae, 0x41, 0xda, 0xb3, 0x61, 0xb0, 0x99, 0xfd, 0xfe, 0x2e,
    0xc5,
]);
const PREFIX: &[u32] = &[151644, 8948, 198, 2610, 525, 264, 10950, 17847, 624, 73342, 54, 8645, 25, 220];
const MIDDLE: &[u32] = &[198, 51, 1222, 279, 8645, 438, 11160, 13, 21806, 279, 1196, 594, 1681, 624, 151645, 198, 151644, 872, 198];
const SUFFIX: &[u32] = &[151645, 198, 151644, 77091, 198, 151667, 271, 151668, 271];
const HEX: [u32; 16] = [15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 64, 65, 66, 67, 68, 69];
const PINNED_ORDINARY_VOCAB: u32 = 151643;
const INIT_RECORD_BYTES: usize = 5 + 64 + 64 + 32 + 64 + 4 + 2;
pub(crate) const MAX_DISCLOSURE_BYTES: usize = 1 + 4 * CONTEXT as usize + INIT_RECORD_BYTES + 63 * 64;

pub(crate) fn judge_registered_input(
    terminal: &Qf1TerminalContext<'_>,
    parent: &PalwChainStateV2,
    registration: &ExecRegistration<'_>,
    signed_context: &[u8],
    wire: &[u8],
) -> Result<TerminalOutcome, &'static str> {
    let (ExecRegistrationProfile::Qf1Local { descriptor, .. } | ExecRegistrationProfile::PrivatePaidQf1 { descriptor, .. }) =
        registration.profile
    else {
        return Err("QF1 input case requires the signed QF1 descriptor");
    };
    let model = parent.class(&registration.class_id).ok_or("missing QF1 input model registration")?;
    if model.artifact_root != registration.model_root
        || parent.class_tokenizer_listing_v1(&registration.class_id) != Some(registration.tokenizer)
    {
        return Err("QF1 input case differs from the native model registration");
    }
    ExecInputBinding {
        tokenizer: registration.tokenizer,
        descriptor,
        context_digest: Hash64::from_bytes(*blake2b_simd::blake2b(signed_context).as_array()),
        job: registration.job,
        job_tokens: registration.job_tokens,
        max_leaves: registration.max_leaves,
    }
    .judge(terminal, wire)
}

/// Values taken from the owner-signed registration after EXEC certification.
pub struct ExecInputBinding {
    pub tokenizer: Hash64,
    pub descriptor: Hash64,
    pub context_digest: Hash64,
    pub job: Hash64,
    pub job_tokens: u32,
    pub max_leaves: u64,
}

impl ExecInputBinding {
    pub(crate) fn open_frame<'a>(
        &self,
        attempt: [u8; 32],
        decode_limit: u32,
        wire: &'a [u8],
    ) -> Result<(Vec<u32>, &'a [u8]), &'static str> {
        if self.tokenizer != TOKENIZER {
            return Err("QF1 input case requires the pinned Qwen tokenizer");
        }
        let fixed_len = (PREFIX.len() + 64 + MIDDLE.len() + SUFFIX.len()) as u32;
        let len = fixed_len.checked_add(self.job_tokens).ok_or("QF1 input frame length overflow")?;
        check_capacity(len, decode_limit)?;
        let (job, tail) = wire.split_at_checked(4 * self.job_tokens as usize).ok_or("short QF1 signed job input")?;
        let job: Vec<_> = job.chunks_exact(4).map(|id| u32::from_le_bytes(id.try_into().unwrap())).collect();
        if job.iter().any(|&id| id >= PINNED_ORDINARY_VOCAB)
            || prompt_token_ids_root_v1(&job).map_err(|_| "invalid QF1 job token commitment")? != self.job
        {
            return Err("QF1 job tokens differ from the signed EXEC commitment");
        }
        let hex = attempt.into_iter().flat_map(|byte| [HEX[usize::from(byte >> 4)], HEX[usize::from(byte & 15)]]);
        let tokens = PREFIX.iter().copied().chain(hex).chain(MIDDLE.iter().copied()).chain(job).chain(SUFFIX.iter().copied());
        let mut frame = Vec::with_capacity(len as usize);
        frame.extend(tokens);
        Ok((frame, tail))
    }

    pub fn judge(&self, terminal: &Qf1TerminalContext<'_>, wire: &[u8]) -> Result<TerminalOutcome, &'static str> {
        if wire.len() > MAX_DISCLOSURE_BYTES {
            return Err("QF1 input disclosure exceeds carrier limit");
        }
        let (&mode, wire) = wire.split_first().ok_or("missing QF1 input disclosure mode")?;
        let (tokens, mut tail) = self.open_frame(terminal.attempt, terminal.decode_limit, wire)?;
        let x = frame_root(terminal.attempt, &tokens)?;
        let len = tokens.len() as u32;
        let matches = match mode {
            0 => terminal.counts[0] == u64::from(len) && terminal.roots[0].as_bytes() == x.digest,
            1 => {
                let count = terminal.counts[3];
                if count > self.max_leaves {
                    return Err("QF1 Init trace exceeds the signed leaf limit");
                }
                let trace = TreeRoot::from_claimed_digest(terminal.attempt, TreeKind::Trace, count, terminal.roots[3].as_bytes())?;
                let init = read_opening(&trace, 0, INIT_RECORD_BYTES, &mut tail)?;
                let mut expected = Vec::with_capacity(INIT_RECORD_BYTES);
                expected.push(0);
                expected.extend_from_slice(&((INIT_RECORD_BYTES - 5) as u32).to_le_bytes());
                expected.extend_from_slice(self.context_digest.as_byte_slice());
                expected.extend_from_slice(self.descriptor.as_byte_slice());
                expected.extend_from_slice(&terminal.attempt);
                expected.extend_from_slice(&x.digest);
                expected.extend_from_slice(&len.to_le_bytes());
                expected.extend_from_slice(&(terminal.decode_limit as u16).to_le_bytes());
                init == expected
            }
            _ => return Err("unknown QF1 input disclosure mode"),
        };
        if !tail.is_empty() {
            return Err("trailing bytes in QF1 input disclosure");
        }
        Ok(if matches { TerminalOutcome::ChallengeNotEstablished } else { TerminalOutcome::ComputationRefuted })
    }
}

pub(crate) fn frame_root(attempt: [u8; 32], tokens: &[u32]) -> Result<TreeRoot, &'static str> {
    let len = tokens.len() as u64;
    let mut tree = TreeBuilder::new(attempt, TreeKind::Input, len, len, None)?;
    for token in tokens {
        tree.push(&token.to_le_bytes())?;
    }
    Ok(tree.finish()?.0)
}
