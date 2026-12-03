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

pub(crate) struct CertifiedInput {
    pub decoder: RegisteredDecoder,
    pub tokens: Vec<u32>,
}

/// Reopen the descriptor pinned by the EXEC close, before any job-token disclosure.
pub(crate) fn certified_decoder<'a>(
    close: &'a Block, descriptor: Hash64, registration: &ExecRegistration<'_>,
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
        if u64::from(registration.job_tokens) * 4 != job_bytes.len() as u64 {
            return Err("HEX64 job length differs from signed slot");
        }
        let (decoder, frame) = certified_decoder(close, descriptor, registration)?;
        let job: Vec<_> = job_bytes.chunks_exact(4).map(|bytes| u32::from_le_bytes(bytes.try_into().expect("fixed token"))).collect();
        if prompt_token_ids_root_v1(&job).map_err(|_| "invalid HEX64 job")? != registration.job {
            return Err("HEX64 job opening differs from signed slot");
        }
        let tokens = decoder.input_tokens(frame, attempt, &job).map_err(|_| "invalid registered HEX64 input")?;
        Ok(Self { decoder, tokens })
    }

    /// The final-carry Readout, numerical graph, ordinary weights, input and limit identify this work.
    /// A different claim owner, model alias or seed spelling cannot create another identity.
    pub(crate) fn work_key(&self, graph: Hash64) -> Result<Hash64, &'static str> {
        let spec = &self.decoder.spec;
        let work_model = super::WorkModel::from_producers(graph, Hash64::from_bytes(spec.inventory_root), &[(spec.block, spec.node)]);
        let token_root = prompt_token_ids_root_v1(&self.tokens).map_err(|_| "invalid HEX64 work tokens")?;
        Ok(work_model.work_key(super::WorkInput { token_root, limit: spec.max_new_tokens }))
    }

    pub(crate) fn commitment(&self, attempt: &[u8; 32]) -> (u64, Hash64) {
        let mut tree = PalwArtifactMerkleFrontierV1::default();
        for token in &self.tokens {
            tree.push(hash(b"MISAKA/PALW/TIR/hex64-work/leaf/v1", &[&[1], &tree.leaf_count().to_le_bytes(), &token.to_le_bytes()]));
        }
        let count = tree.leaf_count();
        let top = tree.root().expect("registered frame includes the 64 attempt digits");
        let root = hash(
            b"MISAKA/PALW/TIR/hex64-work/root/v1",
            &[self.decoder.descriptor.as_byte_slice(), attempt, &[1], &count.to_le_bytes(), top.as_byte_slice()],
        );
        (count, root)
    }
}

/// The base and frame openings used by callers that already hold the layout.
pub fn hex64_program_preimages(close: &Block, descriptor: Hash64) -> Result<(&[u8], &[u8]), &'static str> {
    let (_, base, frame) = certified_hex64_program(close, descriptor)?;
    Ok((base, frame))
}

/// Deliberately not a multiple of the four-byte token width.
pub const SELECTED_JOB: &[u8; 9] = b"QF1JOB001";

pub(crate) fn judge(state: &crate::palw_state_v2::PalwChainStateV2, claim: Hash64, close: &crate::block::Block,
    descriptor: Hash64, registration: &crate::palw_tb1::exec_registration::ExecRegistration<'_>, attempt: &[u8;32],
    input: (u64, Hash64), evidence: &[u8]) -> Result<bool, &'static str> {
    if evidence != SELECTED_JOB {
        return Ok(CertifiedInput::open(close, descriptor, registration, attempt, evidence)?.commitment(attempt) != input);
    }
    let (decoder, frame) = certified_decoder(close, descriptor, registration)?;
    let start = decoder.job_input_offset(frame).map_err(|_| "invalid job frame")?;
    let end = start.checked_add(u64::from(registration.job_tokens)).ok_or("job range overflow")?;
    if end > input.0 { return Ok(true); }
    let mut ids = Vec::new();
    for index in start..end {
        let position = crate::palw_tb1::panel_material::PublicOpening { tree: super::TreeKind::Input, index, tile: None };
        let (record, _) = state.qf1_retained_opening(claim, position).ok_or("missing authenticated job fragment")?;
        let Ok(bytes) = <[u8;4]>::try_from(record) else { return Ok(true) };
        let id = u32::from_le_bytes(bytes);
        if id >= decoder.vocab { return Ok(true); }
        ids.push(id);
    }
    Ok(prompt_token_ids_root_v1(&ids).map_err(|_| "invalid selected job")? != registration.job)
}
