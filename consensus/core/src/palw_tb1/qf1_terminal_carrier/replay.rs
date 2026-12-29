//! Local replay buffers keep their own native reservation across worker cache ticks.
use super::HistoryWork;
use crate::{
    Hash64,
    palw_native_resource_v1::{
        NativeCoverageV1, NativeDecodeErrorV1, NativeDemandLeaseV1, TirNativeRequestsV1,
        reserve_native_pending_requests_v1,
    },
};
use std::{io, ops::Deref};

/// Read-only numerical tokens. This owner is not a signed-input capability and
/// cannot be deserialized or cloned without a new allocation reservation.
pub struct HistoryInputTokens {
    tokens: Vec<u32>,
    // The vector is dropped first, including when a worker cache is replaced.
    _native: Option<NativeDemandLeaseV1>,
}

impl Deref for HistoryInputTokens {
    type Target = [u32];
    fn deref(&self) -> &Self::Target { &self.tokens }
}

fn invalid(why: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}
fn capacity(why: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, why)
}

impl HistoryInputTokens {
    fn build(length: u64, job_tokens: u32, build: impl FnOnce() -> Result<Vec<u32>, String>) -> io::Result<Self> {
        let mut requests = TirNativeRequestsV1::new();
        requests.exact_v1::<u32>(length).map_err(|why| capacity(why.to_string()))?;
        requests.exact_v1::<u32>(16).map_err(|why| capacity(why.to_string()))?; // legacy digit table scratch
        let tiles = crate::palw_prompt_ids_v1::prompt_ids_tile_count_v1(u64::from(job_tokens))
            .ok_or_else(|| invalid("replay job exceeds prompt tree bounds"))?;
        for count in [tiles, tiles, tiles.div_ceil(2)] {
            requests.exact_v1::<Hash64>(count).map_err(|why| capacity(why.to_string()))?;
        }
        requests.exact_v1::<u8>(4 * u64::from(crate::palw_prompt_ids_v1::PALW_PROMPT_IDS_TILE_LEN))
            .map_err(|why| capacity(why.to_string()))?;
        let mut native = reserve_native_pending_requests_v1(requests.bytes_v1()).map_err(|why| capacity(why.to_string()))?;
        let tokens = build().map_err(|why| if why == "HEX64 input allocation" || why == "GC2 replay token allocation" {
            capacity(why)
        } else { invalid(why) })?;
        if u64::try_from(tokens.len()).ok() != Some(length) { return Err(invalid("replay input length changed during construction")); }
        if let Some(owner) = &mut native { owner.materialized_v1(); }
        Ok(Self { tokens, _native: native })
    }
}

impl HistoryWork {
    /// Local replay reuse only. Recompute from the selected, authenticated
    /// history before touching cached openings or reporting a match. Neither
    /// a signed identity nor a substitute for the current Court view.
    pub fn local_replay_key_v1(&self, claim: Hash64) -> io::Result<Hash64> {
        use sha3::{Digest, Sha3_512};
        let mut hash = Sha3_512::new().chain_update(b"MISAKA/local/QF1/history-replay/v1");
        let decoder = &self.decoder;
        borsh::to_writer(&mut hash, &(
            (claim, self.original_block, self.job, self.job_tokens, self.descriptor, &self.frame),
            (decoder.descriptor, decoder.class_id, &decoder.spec, decoder.vocab, decoder.max_positions, decoder.frame_tokens),
            (self.attempt, self.ticket, self.limit, self.eos, self.counts, self.roots),
            (self.service_policy, self.local_cache_until),
            self.gc2_input.as_ref().map(|input| (input.canonical_attempt(), input.work_key(), input.tokens())),
        ))?;
        Ok(Hash64::from_bytes(hash.finalize().into()))
    }


    /// Extend a local numerical replay with its already computed answer prefix.
    /// This grants no signed-input authority. The replacement allocation is
    /// reserved while the original buffer and its lease are still alive.
    pub fn append_replay_generated_prefix(
        &self, tokens: &mut HistoryInputTokens, prefix: &[u32],
    ) -> io::Result<()> {
        let original = self.decoder.frame_tokens.checked_add(self.job_tokens)
            .ok_or_else(|| invalid("replay original length overflow"))? as usize;
        let length = original.checked_add(prefix.len()).ok_or_else(|| invalid("replay prefix length overflow"))?;
        if tokens.len() != original || prefix.len() >= self.limit as usize
            || length > self.decoder.max_positions as usize
            || prefix.iter().any(|token| *token >= self.decoder.vocab)
            || self.gc2_input.as_ref().is_some_and(|selected| tokens.tokens.as_slice() != selected.tokens())
        {
            return Err(invalid("numerical replay prefix differs from its original geometry"));
        }
        if prefix.is_empty() { return Ok(()); }
        let mut requests = TirNativeRequestsV1::new();
        requests.exact_v1::<u32>(length as u64).map_err(|why| capacity(why.to_string()))?;
        let mut native = reserve_native_pending_requests_v1(requests.bytes_v1()).map_err(|why| capacity(why.to_string()))?;
        let mut replacement = Vec::new();
        replacement.try_reserve_exact(length).map_err(|_| capacity("replay prefix allocation unavailable"))?;
        replacement.extend_from_slice(&tokens.tokens);
        replacement.extend_from_slice(prefix);
        if let Some(owner) = &mut native { owner.materialized_v1(); }
        // Drop the old allocation before releasing its old reservation.
        tokens.tokens = replacement;
        tokens._native = native;
        Ok(())
    }
    /// Copy the O2 numerical input already authenticated against its full-width
    /// attempt/work identities and signed job tokens at the selected Original.
    pub fn selected_gc2_replay_tokens(&self, attempt: Hash64, work_key: Hash64) -> io::Result<HistoryInputTokens> {
        let selected = self.gc2_input.as_ref().ok_or_else(|| invalid("P2 requires selected GC2 input"))?;
        if selected.canonical_attempt() != attempt || selected.work_key() != work_key
            || crate::palw_gc2::container_attempt_label(attempt) != self.attempt
            || selected.commitment(&self.attempt).map_err(invalid)? != (self.counts[0], self.roots[0]) {
            return Err(invalid("P2 numerical replay differs from the selected accepted work or token commitment"));
        }
        let job = selected.tokens().get(crate::palw_gc2::runtime::SEED_TOKENS as usize..)
            .ok_or_else(|| invalid("incomplete P2 original seed tokens"))?;
        self.replay_input_tokens(job)
    }

    pub fn canonical_attempt(&self) -> Option<Hash64> {
        self.gc2_input.as_ref().map(|input| input.canonical_attempt())
    }

    /// Public identity of the selected GC2 input, without cloning the input.
    pub fn selected_gc2_work_key(&self) -> Option<Hash64> {
        self.gc2_input.as_ref().map(|input| input.work_key())
    }

    pub fn job_input_offset(&self) -> io::Result<u64> {
        match &self.gc2_input {
            Some(_) => Ok(u64::from(crate::palw_gc2::runtime::SEED_TOKENS)),
            None => self.decoder.job_input_offset(&self.frame).map_err(invalid),
        }
    }

    pub fn replay_input_tokens(&self, job: &[u32]) -> io::Result<HistoryInputTokens> {
        if usize::try_from(self.job_tokens).ok() != Some(job.len()) || job.iter().any(|id| *id >= self.decoder.vocab) {
            return Err(invalid("replay job count or vocabulary differs from original registration"));
        }
        let length = self.decoder.frame_tokens.checked_add(self.job_tokens).ok_or_else(|| invalid("replay input length overflow"))?;
        HistoryInputTokens::build(u64::from(length), self.job_tokens, || {
            if let Some(selected) = &self.gc2_input {
                selected.check_job(job).map_err(|why| why.to_string())?;
                let mut tokens = Vec::new();
                tokens.try_reserve_exact(selected.tokens().len()).map_err(|_| "GC2 replay token allocation".to_string())?;
                tokens.extend_from_slice(selected.tokens());
                Ok(tokens)
            } else {
                if crate::palw_prompt_ids_v1::prompt_token_ids_root_v1(job).map_err(|why| why.to_string())? != self.job {
                    return Err("replay job differs from original signed root".into());
                }
                self.decoder.input_tokens(&self.frame, &self.attempt, job)
            }
        })
    }
}

pub(super) fn clone_gc2_frame(frame: &[u8]) -> Result<(Vec<u8>, Option<NativeDemandLeaseV1>), NativeDecodeErrorV1<&'static str>> {
    use NativeDecodeErrorV1::Resource;
    let mut requests = TirNativeRequestsV1::new();
    requests.exact_v1::<u8>(frame.len() as u64).map_err(Resource)?;
    let mut native = reserve_native_pending_requests_v1(requests.bytes_v1()).map_err(Resource)?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(frame.len()).map_err(|_| Resource(NativeCoverageV1::unsupported::<HistoryWork>(
        "selected GC2 Court frame", "frame allocation unavailable")))?;
    bytes.extend_from_slice(frame);
    if let Some(owner) = &mut native { owner.materialized_v1(); }
    Ok((bytes, native))
}

pub(super) fn legacy_reason(error: NativeDecodeErrorV1<&'static str>) -> &'static str {
    match error {
        NativeDecodeErrorV1::Decode(why) => why,
        NativeDecodeErrorV1::Resource(_) => "local selected replay capacity unavailable; use the typed native entry for its cause",
    }
}

pub(super) fn history_failure(error: NativeDecodeErrorV1<String>, invalid: &'static str) -> ReplayFailure {
    ReplayFailure(match error {
        NativeDecodeErrorV1::Decode(_) => NativeDecodeErrorV1::Decode(invalid),
        NativeDecodeErrorV1::Resource(why) => NativeDecodeErrorV1::Resource(why),
    })
}

// Internal composition keeps the public typed boundary small without
// implementing conversion traits on the shared native error type.
pub(super) struct ReplayFailure(pub(super) NativeDecodeErrorV1<&'static str>);
impl From<&'static str> for ReplayFailure {
    fn from(why: &'static str) -> Self { Self(NativeDecodeErrorV1::Decode(why)) }
}
impl From<NativeDecodeErrorV1<&'static str>> for ReplayFailure {
    fn from(why: NativeDecodeErrorV1<&'static str>) -> Self { Self(why) }
}
impl ReplayFailure {
    pub(super) fn into_native(self) -> NativeDecodeErrorV1<&'static str> { self.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_qf1::hex64_input::selected_gc2::SelectedGc2Input;

    #[test]
    fn court_history_resource_cannot_turn_into_refutation_or_decode_from_message_text() {
        use crate::palw_native_resource_v1::{NativeDemandCheckerV1, NativeSnapshotResourceLimitsV1};
        let checker = NativeDemandCheckerV1::new(NativeSnapshotResourceLimitsV1 { memory_bytes: 0, database_bytes: 0 });
        let why = checker.reserve_requests_v1(1, 0).err().expect("zero local capacity");
        let actual = history_failure(NativeDecodeErrorV1::Resource(why), "invalid history").into_native();
        assert!(matches!(actual, NativeDecodeErrorV1::Resource(_)));
        let invalid = history_failure(NativeDecodeErrorV1::Decode("local capacity unavailable".to_owned()), "invalid history").into_native();
        assert!(matches!(invalid, NativeDecodeErrorV1::Decode("invalid history")));
    }

    fn gc2_work() -> HistoryWork {
        let input = SelectedGc2Input::fixture();
        let decoder = input.decoder.clone();
        let job = &input.tokens()[64..];
        let attempt = crate::palw_gc2::container_attempt_label(input.canonical_attempt());
        let (count, root) = input.commitment(&attempt).unwrap();
        HistoryWork {
            local_cache_until: None, original_block: Hash64::from_u64_word(40),
            job: crate::palw_prompt_ids_v1::prompt_token_ids_root_v1(job).unwrap(), job_tokens: job.len() as u32,
            descriptor: decoder.descriptor, attempt, ticket: [0; 32], limit: decoder.spec.max_new_tokens,
            eos: decoder.spec.eos, service_policy: None, counts: [count, 4, 8, count+4],
            roots: [root, Hash64::default(), Hash64::default(), Hash64::default()],
            decoder, frame: b"deliberately not a legacy frame".to_vec(), gc2_input: Some(input), _frame_native: None,
        }
    }

    #[test]
    fn local_replay_reuse_binds_selected_input_contract_and_all_four_trees() {
        let claim = Hash64::from_u64_word(100);
        let original = gc2_work().local_replay_key_v1(claim).unwrap();
        let key = |work: &HistoryWork| work.local_replay_key_v1(claim).unwrap();
        assert_eq!(key(&gc2_work()), original);
        assert_ne!(gc2_work().local_replay_key_v1(Hash64::from_u64_word(101)).unwrap(), original);
        for index in 0..4 {
            let mut work = gc2_work();
            work.counts[index] += 1;
            assert_ne!(key(&work), original);
            work.counts[index] -= 1;
            work.roots[index] = claim;
            assert_ne!(key(&work), original);
        }
        let changes: &[fn(&mut HistoryWork)] = &[
            |w| w.original_block = Hash64::default(),
            |w| w.descriptor = Hash64::from_u64_word(900),
            |w| w.decoder.spec.tokenizer_id[1] ^= 1,
            |w| w.decoder.spec.program_digest[2] ^= 1,
            |w| w.decoder.spec.inventory_root[3] ^= 1,
            |w| w.job = Hash64::default(),
            |w| w.frame.push(1),
            |w| w.attempt[0] ^= 1,
            |w| w.ticket[1] ^= 1,
            |w| w.limit += 1,
            |w| w.gc2_input = None,
            |w| w.local_cache_until = Some(55),
        ];
        for change in changes {
            let mut work = gc2_work();
            change(&mut work);
            assert_ne!(key(&work), original);
        }
    }

    #[test]
    fn gc2_history_replays_full_selected_tokens_without_a_legacy_frame_or_attempt32() {
        let mut work = gc2_work();
        let expected = work.gc2_input.as_ref().unwrap().tokens().to_vec();
        let canonical = work.canonical_attempt().unwrap();
        assert_eq!(work.job_input_offset().unwrap(), 64);
        // The compatibility label is not the input generator, even inside a
        // locally mutable read-only HistoryWork value.
        work.attempt = [0xff; 32];
        let tokens = work.replay_input_tokens(&expected[64..]).unwrap();
        assert_eq!(&*tokens, expected);
        assert_eq!(work.canonical_attempt(), Some(canonical));
        drop(work);
        assert_eq!(&tokens[64..], &[270, 271, 272]); // owned tokens outlive the worker metadata
    }

    #[test]
    fn p2_numerical_replay_requires_both_full_identities_and_actual_input_root() {
        let mut work = gc2_work();
        let selected = work.gc2_input.as_ref().unwrap();
        let (attempt, key) = (selected.canonical_attempt(), selected.work_key());
        assert_eq!(&*work.selected_gc2_replay_tokens(attempt, key).unwrap(), selected.tokens());
        assert!(work.selected_gc2_replay_tokens(key, attempt).is_err());
        work.roots[0] = Hash64::default();
        assert!(work.selected_gc2_replay_tokens(attempt,key).is_err());
        work.gc2_input=None;
        assert!(work.selected_gc2_replay_tokens(attempt,key).is_err());
    }

    #[test]
    fn gc2_history_rejects_wrong_prompt_count_vocab_and_actual_job() {
        let work = gc2_work();
        for job in [&[270, 271][..], &[270, 271, 273][..], &[270, 271, 512][..]] {
            assert_eq!(work.replay_input_tokens(job).err().unwrap().kind(), io::ErrorKind::InvalidData);
        }
    }

    #[test]
    fn legacy_history_keeps_the_registered_nibble_frame_and_job_positions() {
        let mut work = gc2_work();
        work.gc2_input = None;
        let mut frame = vec![0; 64];
        for segment in [vec![100u32], (3..19).collect(), vec![101u32], vec![102u32]] {
            frame.extend((segment.len() as u32).to_le_bytes());
            for token in segment { frame.extend(token.to_le_bytes()); }
        }
        work.descriptor = Hash64::from_bytes(*blake2b_simd::Params::new()
            .key(b"MISAKA/PALW/TIR/hex64-decoder-frame/v1").hash(&frame).as_array());
        work.decoder.descriptor = work.descriptor;
        work.decoder.frame_tokens = 67;
        work.frame = frame;
        work.attempt = [0xab; 32];
        let job = [270, 271, 272];
        let expected = work.decoder.input_tokens(&work.frame, &work.attempt, &job).unwrap();
        assert_eq!(work.canonical_attempt(), None);
        assert_eq!(work.job_input_offset().unwrap(), 66);
        assert_eq!(&*work.replay_input_tokens(&job).unwrap(), expected);
        assert_eq!(&expected[1..5], &[13, 14, 13, 14]);
        assert_eq!(&expected[66..69], &job);
        assert_eq!(expected.last(), Some(&102));
    }


    #[test]
    fn numerical_replay_prefix_keeps_original_and_rejects_invalid_growth_before_mutation() {
        let mut work = gc2_work();
        work.limit = 4;
        work.decoder.max_positions = 100;
        let mut tokens = work.replay_input_tokens(&[270, 271, 272]).unwrap();
        let original = tokens.to_vec();
        for prefix in [vec![work.decoder.vocab], vec![1; 4]] {
            assert_eq!(work.append_replay_generated_prefix(&mut tokens, &prefix).unwrap_err().kind(), io::ErrorKind::InvalidData);
            assert_eq!(&*tokens, original);
        }
        work.append_replay_generated_prefix(&mut tokens, &[1]).unwrap();
        assert_eq!(&tokens[..original.len()], original);
        assert_eq!(tokens.last(), Some(&1));
        assert!(work.append_replay_generated_prefix(&mut tokens, &[2]).is_err());
        drop(work);
        assert_eq!(tokens.len(), original.len() + 1);
    }

    #[test]
    fn replay_capacity_failure_precedes_materialization_and_is_retryable() {
        let called = std::cell::Cell::new(false);
        let error = HistoryInputTokens::build(u64::MAX, 3, || {
            called.set(true);
            Ok(Vec::new())
        }).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert!(!called.get());
    }
}
