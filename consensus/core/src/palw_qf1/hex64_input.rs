//! Reconstruct the signed input from the certified slot, its historical decoder and the disclosed job IDs.
use super::{decoder_spec::RegisteredDecoder, hex64_terminal::hash, readout_court::MAX_PROGRAM_DISCLOSURE_BYTES};
use crate::{
    Hash64,
    block::Block,
    palw_artifact::PalwArtifactMerkleFrontierV1,
    palw_prompt_ids_v1::prompt_token_ids_root_v1,
    palw_tb1::{
        exec_registration::ExecRegistration, mad2_admission::registration::split_hex64_program, moe2_exec_close::BALLOT_PROGRAM_TAG,
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
};

pub(crate) mod selected_gc2;
use crate::palw_model_market_v1::moe2::award_reference::Moe2AwardReference;
use crate::palw_native_resource_v1::NativeDecodeErrorV1;
use crate::palw_tb1::qf1_original_carrier::Qf1OriginalCarrier;
use selected_gc2::SelectedGc2Input;

pub(crate) enum CertifiedInput {
    Legacy { decoder: RegisteredDecoder, tokens: Vec<u32> },
    Gc2(SelectedGc2Input),
}

/// Reopen the descriptor pinned by the EXEC close, before any job-token disclosure.
pub(crate) fn certified_decoder<'a>(
    close: &'a Block,
    descriptor: Hash64,
    registration: &ExecRegistration<'_>,
) -> Result<(RegisteredDecoder, &'a [u8]), &'static str> {
    let (_, base, frame) = certified_hex64_program(close, descriptor)?;
    let decoder = RegisteredDecoder::from_certified_exec(descriptor, registration, base, frame)?;
    Ok((decoder, frame))
}

/// Reopen the layout, decoder and input frame disclosed in the accepted EXEC
/// body. The caller authenticates the body and the slot's signed descriptor.
pub fn certified_hex64_program(close: &Block, descriptor: Hash64) -> Result<(&[u8], &[u8], &[u8]), &'static str> {
    let mut programs = close
        .transactions
        .iter()
        .filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE)
        .filter_map(|tx| tx.payload.strip_prefix(BALLOT_PROGRAM_TAG)?.strip_prefix(descriptor.as_byte_slice()));
    let program = programs.next().ok_or("missing certified HEX64 program")?;
    if programs.next().is_some() || program.len() > MAX_PROGRAM_DISCLOSURE_BYTES {
        return Err("duplicate or oversized certified HEX64 program");
    }
    split_hex64_program(program).ok_or("invalid certified HEX64 program")
}

impl CertifiedInput {
    /// The caller authenticates the close body, its certificate, the registered descriptor and Original first.
    pub(crate) fn open(
        close: &Block,
        descriptor: Hash64,
        registration: &ExecRegistration<'_>,
        attempt: &[u8; 32],
        job_bytes: &[u8],
    ) -> Result<Self, &'static str> {
        if registration.gc2_terms.is_some() {
            return Err("GC2 input requires the authenticated selected Original");
        }
        if u64::from(registration.job_tokens) * 4 != job_bytes.len() as u64 {
            return Err("HEX64 job length differs from signed slot");
        }
        let (decoder, frame) = certified_decoder(close, descriptor, registration)?;
        let job: Vec<_> = job_bytes.chunks_exact(4).map(|bytes| u32::from_le_bytes(bytes.try_into().expect("fixed token"))).collect();
        if prompt_token_ids_root_v1(&job).map_err(|_| "invalid HEX64 job")? != registration.job {
            return Err("HEX64 job opening differs from signed slot");
        }
        let tokens = decoder.input_tokens(frame, attempt, &job).map_err(|_| "invalid registered HEX64 input")?;
        Ok(Self::Legacy { decoder, tokens })
    }

    /// Select the original signed version. GC2 never reaches the legacy
    /// attempt32/frame generator, even when some GC2 history is unavailable.
    pub(crate) fn open_selected(
        state: &crate::palw_state_v2::PalwChainStateV2,
        reference: Moe2AwardReference,
        original_block: Hash64,
        original: &Qf1OriginalCarrier<'_>,
        close: &Block,
        descriptor: Hash64,
        registration: &ExecRegistration<'_>,
        job_bytes: &[u8],
    ) -> Result<Self, NativeDecodeErrorV1<&'static str>> {
        if registration.gc2_terms.is_none() {
            return Self::open(close, descriptor, registration, &reference.attempt, job_bytes).map_err(NativeDecodeErrorV1::Decode);
        }
        let selected = SelectedGc2Input::open(state, reference, original_block, original, close, descriptor, registration)?;
        selected.check_job_bytes(job_bytes).map_err(NativeDecodeErrorV1::Decode)?;
        Ok(Self::Gc2(selected))
    }

    pub(crate) fn decoder(&self) -> &RegisteredDecoder {
        match self {
            Self::Legacy { decoder, .. } => decoder,
            Self::Gc2(input) => &input.decoder,
        }
    }

    pub(crate) fn canonical_attempt(&self) -> Option<Hash64> {
        match self {
            Self::Legacy { .. } => None,
            Self::Gc2(input) => Some(input.canonical_attempt()),
        }
    }

    /// The final-carry Readout, numerical graph, ordinary weights, input and limit identify this work.
    /// A different claim owner, model alias or seed spelling cannot create another identity.
    pub(crate) fn work_key(&self, graph: Hash64) -> Result<Hash64, &'static str> {
        let Self::Legacy { decoder, tokens } = self else {
            let Self::Gc2(input) = self else { unreachable!() };
            return Ok(input.work_key());
        };
        let spec = &decoder.spec;
        let work_model = super::WorkModel::from_producers(graph, Hash64::from_bytes(spec.inventory_root), &[(spec.block, spec.node)]);
        let token_root = prompt_token_ids_root_v1(tokens).map_err(|_| "invalid HEX64 work tokens")?;
        Ok(work_model.work_key(super::WorkInput { token_root, limit: spec.max_new_tokens }))
    }

    pub(crate) fn commitment(&self, attempt: &[u8; 32]) -> Result<(u64, Hash64), &'static str> {
        let Self::Legacy { decoder, tokens } = self else {
            let Self::Gc2(input) = self else { unreachable!() };
            return input.commitment(attempt);
        };
        let mut tree = PalwArtifactMerkleFrontierV1::default();
        for token in tokens {
            tree.push(hash(b"MISAKA/PALW/TIR/hex64-work/leaf/v1", &[&[1], &tree.leaf_count().to_le_bytes(), &token.to_le_bytes()]));
        }
        let count = tree.leaf_count();
        let top = tree.root().expect("registered frame includes the 64 attempt digits");
        let root = hash(
            b"MISAKA/PALW/TIR/hex64-work/root/v1",
            &[decoder.descriptor.as_byte_slice(), attempt, &[1], &count.to_le_bytes(), top.as_byte_slice()],
        );
        Ok((count, root))
    }
}

/// The base and frame openings used by callers that already hold the layout.
pub fn hex64_program_preimages(close: &Block, descriptor: Hash64) -> Result<(&[u8], &[u8]), &'static str> {
    let (_, base, frame) = certified_hex64_program(close, descriptor)?;
    Ok((base, frame))
}

/// Deliberately not a multiple of the four-byte token width.
pub const SELECTED_JOB: &[u8; 9] = b"QF1JOB001";

pub(crate) fn judge(
    state: &crate::palw_state_v2::PalwChainStateV2,
    claim: Hash64,
    close: &crate::block::Block,
    descriptor: Hash64,
    registration: &crate::palw_tb1::exec_registration::ExecRegistration<'_>,
    attempt: &[u8; 32],
    input: (u64, Hash64),
    evidence: &[u8],
    gc2: Option<&SelectedGc2Input>,
) -> Result<bool, &'static str> {
    if registration.gc2_terms.is_some() {
        let selected = gc2.ok_or("GC2 input Court requires full selected replay authority")?;
        if selected.commitment(attempt)? != input {
            return Err("GC2 Court subject differs from the selected input");
        }
        if evidence != SELECTED_JOB {
            selected.check_job_bytes(evidence)?;
            return Ok(false);
        }
        return judge_selected_job(
            state,
            claim,
            registration,
            &selected.decoder,
            u64::from(crate::palw_gc2::runtime::SEED_TOKENS),
            input,
        );
    }
    if gc2.is_some() {
        return Err("legacy input Court cannot use GC2 authority");
    }
    if evidence != SELECTED_JOB {
        return Ok(CertifiedInput::open(close, descriptor, registration, attempt, evidence)?.commitment(attempt)? != input);
    }
    let (decoder, frame) = certified_decoder(close, descriptor, registration)?;
    let start = decoder.job_input_offset(frame).map_err(|_| "invalid job frame")?;
    judge_selected_job(state, claim, registration, &decoder, start, input)
}

fn judge_selected_job(
    state: &crate::palw_state_v2::PalwChainStateV2,
    claim: Hash64,
    registration: &ExecRegistration<'_>,
    decoder: &RegisteredDecoder,
    start: u64,
    input: (u64, Hash64),
) -> Result<bool, &'static str> {
    let end = start.checked_add(u64::from(registration.job_tokens)).ok_or("job range overflow")?;
    if end > input.0 {
        return Ok(true);
    }
    // Validate borrowed fragments before hashing their exact stream. No new
    // job-sized vector escapes the selected replay's native reservation.
    for index in start..end {
        let position = crate::palw_tb1::panel_material::PublicOpening { tree: super::TreeKind::Input, index, tile: None };
        let (record, _) = state.qf1_retained_opening(claim, position).ok_or("missing authenticated job fragment")?;
        let Ok(bytes) = <[u8; 4]>::try_from(record) else { return Ok(true) };
        if u32::from_le_bytes(bytes) >= decoder.vocab {
            return Ok(true);
        }
    }
    let ids = (start..end).map(|index| {
        let position = crate::palw_tb1::panel_material::PublicOpening { tree: super::TreeKind::Input, index, tile: None };
        let (record, _) = state.qf1_retained_opening(claim, position).expect("validated immutable job fragment");
        u32::from_le_bytes(record.try_into().expect("validated token width"))
    });
    Ok(crate::palw_prompt_ids_v1::prompt_token_ids_root_from_iter_v1(registration.job_tokens, ids)
        .map_err(|_| "invalid selected job")?
        != registration.job)
}

#[cfg(test)]
mod replay_tests {
    use super::*;

    #[test]
    fn gc2_certified_work_uses_full_attempt_and_runtime_work_identity() {
        let selected = SelectedGc2Input::fixture();
        let attempt = selected.canonical_attempt();
        let key = selected.work_key();
        let label = crate::palw_gc2::container_attempt_label(attempt);
        let expected = selected.commitment(&label).unwrap();
        let input = CertifiedInput::Gc2(selected);
        assert_eq!(input.canonical_attempt(), Some(attempt));
        assert_eq!(input.work_key(Hash64::from_u64_word(1)).unwrap(), key);
        assert_eq!(input.work_key(Hash64::from_u64_word(2)).unwrap(), key);
        assert_eq!(input.commitment(&label).unwrap(), expected);
        assert!(input.commitment(&[0xff; 32]).is_err());
    }

    #[test]
    fn legacy_certified_work_retains_legacy_graph_and_container_commitments() {
        let selected = SelectedGc2Input::fixture();
        let input = CertifiedInput::Legacy { decoder: selected.decoder.clone(), tokens: vec![3, 4, 5] };
        assert_eq!(input.canonical_attempt(), None);
        assert_ne!(input.work_key(Hash64::from_u64_word(1)).unwrap(), input.work_key(Hash64::from_u64_word(2)).unwrap());
        assert_ne!(input.commitment(&[1; 32]).unwrap().1, input.commitment(&[2; 32]).unwrap().1);
    }
}
