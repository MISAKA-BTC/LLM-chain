//! Data-only, tokenizer-specific segments around a 32-byte attempt and the user's token IDs.
use serde::{Deserialize, Serialize};

pub const DOMAIN: &[u8] = b"MISAKA/PALW/TIR/hex64-decoder-frame/v1";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AttemptFrame {
    pub prefix: Vec<u32>,
    pub hex_digits: [u32; 16],
    pub middle: Vec<u32>,
    pub suffix: Vec<u32>,
}

/// The canonical attempt text used by the input frame and batch duplicate detection.
pub fn attempt_digits(attempt: &str) -> Result<&[u8; 64], String> {
    let error = "attempt must contain 64 lowercase hexadecimal digits";
    let digits: &[u8; 64] = attempt.as_bytes().try_into().map_err(|_| error)?;
    if !digits.iter().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b)) {
        return Err(error.into());
    }
    Ok(digits)
}

impl AttemptFrame {
    pub fn validate(&self, vocab: u32) -> Result<(), String> {
        let mut digits = self.hex_digits;
        digits.sort_unstable();
        if digits.windows(2).any(|w| w[0] == w[1]) {
            return Err("duplicate attempt digit token".into());
        }
        if self.prefix.iter().chain(&self.middle).chain(&self.suffix).chain(&self.hex_digits).any(|&id| id >= vocab) {
            return Err("frame token outside model vocabulary".into());
        }
        Ok(())
    }

    /// Digest preimage: the local decoder digest and canonical little-endian frame segments.
    pub fn encode(&self, decoder: &[u8; 64]) -> Result<Vec<u8>, String> {
        let mut b = decoder.to_vec();
        for segment in [&self.prefix[..], &self.hex_digits, &self.middle, &self.suffix] {
            b.extend(u32::try_from(segment.len()).map_err(|_| "frame segment exceeds u32")?.to_le_bytes());
            for id in segment {
                b.extend(id.to_le_bytes());
            }
        }
        Ok(b)
    }

    /// Size the fixed input without allocating its tokens, including the model's generation window.
    pub fn input_len(&self, job_len: usize, limit: usize, history: u32) -> Result<usize, String> {
        if job_len == 0 || limit == 0 {
            return Err("framed inference requires job tokens and a positive generation limit".into());
        }
        let n = [self.prefix.len(), 64, self.middle.len(), job_len, self.suffix.len()]
            .into_iter()
            .try_fold(0usize, |a, b| a.checked_add(b))
            .ok_or("frame length overflow")?;
        if n.checked_add(limit - 1).is_none_or(|total| total > history as usize) {
            return Err("framed input and generation limit exceed model history".into());
        }
        Ok(n)
    }

    /// The caller supplies the 32-byte attempt from its fixed job. Each hexadecimal digit is
    /// mapped separately so tokenizer merges cannot change its length or alias two attempts.
    pub fn render(&self, attempt: &str, job: &[u32], limit: usize, history: u32) -> Result<Vec<u32>, String> {
        let digits = attempt_digits(attempt)?;
        let n = self.input_len(job.len(), limit, history)?;
        let mut ids = Vec::with_capacity(n);
        ids.extend_from_slice(&self.prefix);
        ids.extend(digits.iter().map(|&b| self.hex_digits[(if b <= b'9' { b - b'0' } else { b - b'a' + 10 }) as usize]));
        ids.extend_from_slice(&self.middle);
        ids.extend_from_slice(job);
        ids.extend_from_slice(&self.suffix);
        Ok(ids)
    }
}
