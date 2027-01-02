//! A bounded Readout compression case over canonical openings of the Original's trace.
use super::{
    ROLES, ReadoutBinding, ReadoutMetadata, TreeKind, TreeRoot, WIDTH, check_capacity,
    readout_chunks::{CHUNK_BYTES, DOMAIN, END_TAG, HashChunk, STEP_BYTES, encoded_len, record_count},
    terminal::{LAST_CHUNK_BYTES, Qf1TerminalContext, TerminalOutcome},
};
use crate::{
    Hash64,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::exec_registration::{ExecRegistration, ExecRegistrationProfile},
    palw_tir_admission_v1::PalwTirClassRecordV1,
    palw_tir_class_v1::{PALW_TIR_CLASS_VERSION_V1, PalwTirClassV1, PalwTirLayoutV1},
    palw_tir_step_v1::{PalwTirJobShapeV1, PalwTirStepSpaceV1},
};

const TILE_LANES: usize = 64;
const TILE_BYTES: usize = TILE_LANES * 2;
const TILE_RECORD_BYTES: usize = 23 + TILE_BYTES;
const MAX_SOURCE_TILES: usize = 34;

pub const MAX_PROGRAM_DISCLOSURE_BYTES: usize = 4 + u16::MAX as usize + 66 + 64 * ROLES;
pub(crate) const MAX_DISCLOSURE_BYTES: usize =
    MAX_PROGRAM_DISCLOSURE_BYTES + 4 + 2 * (LAST_CHUNK_BYTES + 63 * 64) + MAX_SOURCE_TILES * (TILE_RECORD_BYTES + 63 * 64);

pub(crate) fn judge_registered_readout(
    terminal: &Qf1TerminalContext<'_>,
    parent: &PalwChainStateV2,
    registration: &ExecRegistration<'_>,
    wire: &[u8],
) -> Result<TerminalOutcome, &'static str> {
    let (model, record) = ReadoutRegistration::from_native(parent, registration)?;
    model.judge(terminal, record, wire)
}

/// The model and Readout identities already authenticated by the EXEC input reader.
pub struct ReadoutRegistration {
    pub class: Hash64,
    pub artifact: Hash64,
    pub tokenizer: Hash64,
    pub descriptor: Hash64,
    pub max_leaves: u64,
}

impl ReadoutRegistration {
    pub(crate) fn from_native<'a>(
        parent: &'a PalwChainStateV2,
        registration: &ExecRegistration<'_>,
    ) -> Result<(Self, &'a PalwTirClassRecordV1), &'static str> {
        let model = Self::from_exec(registration)?;
        let record = parent.tir_class_v1(&model.class).ok_or("unregistered QF1 TIR class")?;
        let artifact = parent.class(&model.class).ok_or("missing QF1 model registration")?.artifact_root;
        if artifact != model.artifact {
            return Err("QF1 Readout model differs from the native registration");
        }
        Ok((model, record))
    }

    /// Extract the signed identity. The selected branch supplies its registration and policy.
    pub fn from_exec(registration: &ExecRegistration<'_>) -> Result<Self, &'static str> {
        let (ExecRegistrationProfile::Qf1Local { descriptor, .. }
        | ExecRegistrationProfile::Qf1BallotIntent { descriptor, .. }
        | ExecRegistrationProfile::PrivatePaidQf1 { descriptor, .. }
        | ExecRegistrationProfile::RegisteredPaidHex64 { descriptor, .. }) = registration.profile
        else {
            return Err("missing QF1 Readout descriptor");
        };
        Ok(Self {
            class: registration.class_id,
            artifact: registration.model_root,
            tokenizer: registration.tokenizer,
            descriptor,
            max_leaves: registration.max_leaves,
        })
    }

    /// Resolve the additional-model voting target against one immutable state.
    /// The disclosure is exactly the layout and Readout metadata used by Court.
    pub fn additional_kernel_contract(
        &self,
        state: &PalwChainStateV2,
        params: &crate::config::params::Params,
        disclosure: &[u8],
    ) -> Result<Hash64, &'static str> {
        let daa = state.last_point().ok_or("missing MAD2 selected parent")?.daa_score;
        self.additional_kernel_contract_at(state, params, disclosure, daa)
    }

    /// Read committed model rows from the parent and scheduled rules at the effect's DAA.
    pub(crate) fn additional_kernel_contract_at(
        &self,
        state: &PalwChainStateV2,
        params: &crate::config::params::Params,
        disclosure: &[u8],
        daa: u64,
    ) -> Result<Hash64, &'static str> {
        use crate::palw_mode_v2::PalwConsensusMode;
        use crate::palw_model_tier_v1::palw_model_tier_at_v1;
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return Err("MAD2 requires ConsensusV2") };
        let fence = params.palw_tir_v1_fence().filter(|f| f.activation.is_active(daa)).ok_or("inactive MAD2 TIR contract")?;
        if !bundle.state.model_tier_v1().is_some_and(|catalog| catalog.active_at(daa)) {
            return Err("inactive MAD2 model catalog");
        }
        if bundle.is_genesis_model_registration(state, &params.genesis, self.class, self.artifact)?
            || palw_model_tier_at_v1(state, &bundle.state, &self.class, daa).is_approved()
            || state.model_market(&self.class).is_none()
        {
            return Err("MAD2 additional proposal requires a registered additional model");
        }
        let record = state.tir_class_v1(&self.class).ok_or("missing MAD2 registered TIR")?;
        if record.prim_set_id != fence.prim_set_id || disclosure.len() > MAX_PROGRAM_DISCLOSURE_BYTES {
            return Err("MAD2 primitive set or Readout disclosure mismatch");
        }
        let (_, _, tail) = self.open_program(record, disclosure)?;
        if !tail.is_empty() {
            return Err("trailing MAD2 Readout disclosure");
        }
        let mut h = kaspa_hashes::ConsensusParamsId::new();
        h.write(b"MISAKA/private/MAD2/QF1/kernel-contract/v1");
        fence.write_value_into(&mut h);
        h.write([u8::from(params.palw_tir_fence2_active_at(daa))]);
        Ok(Hash64::from_bytes(*blake2b_simd::blake2b(&h.finalize().as_bytes()).as_array()))
    }

    /// Read the active decision from the supplied branch state, including when validating a side branch.
    pub fn latest_additional_ballot(
        &self,
        state: &PalwChainStateV2,
        params: &crate::config::params::Params,
        disclosure: &[u8],
    ) -> Result<Option<(Hash64, crate::palw_tb1::mad2_quorum::VerifiedBallot)>, &'static str> {
        let daa = state.last_point().ok_or("missing MAD2 selected parent")?.daa_score;
        self.latest_additional_ballot_at(state, params, disclosure, daa)
    }

    pub(crate) fn latest_additional_ballot_at(
        &self,
        state: &PalwChainStateV2,
        params: &crate::config::params::Params,
        disclosure: &[u8],
        daa: u64,
    ) -> Result<Option<(Hash64, crate::palw_tb1::mad2_quorum::VerifiedBallot)>, &'static str> {
        use crate::palw_tb1::mad2_proposal::{ModelClass::Additional, generation_scope};
        if !params.private_mad2_generations() {
            return Err("MAD2 quorum generations unavailable");
        }
        let authority = state.mad2_admission_authority().ok_or("MAD2 authority unavailable")?;
        let kernel = self.additional_kernel_contract_at(state, params, disclosure, daa)?;
        let scope = generation_scope(self.descriptor, kernel, Additional, Additional, authority.policy, authority.version);
        Ok(state.mad2_latest_quorum(scope))
    }

    pub fn judge(
        &self,
        terminal: &Qf1TerminalContext<'_>,
        record: &PalwTirClassRecordV1,
        wire: &[u8],
    ) -> Result<TerminalOutcome, &'static str> {
        let (space, binding, wire) = self.open_program(record, wire)?;
        judge_readout(terminal, &space, &binding, self.max_leaves, wire)
    }

    /// Shape is determined by the registered program and the signed counts.
    /// No openings are needed to dispute the number of committed records.
    pub fn judge_trace_geometry(
        &self,
        terminal: &Qf1TerminalContext<'_>,
        record: &PalwTirClassRecordV1,
        wire: &[u8],
    ) -> Result<TerminalOutcome, &'static str> {
        let (space, _, tail) = self.open_program(record, wire)?;
        if !tail.is_empty() {
            return Err("trailing bytes in QF1 trace geometry disclosure");
        }
        Ok(if trace_shape(terminal.counts, terminal.decode_limit, &space, self.max_leaves).is_ok() {
            TerminalOutcome::ChallengeNotEstablished
        } else {
            TerminalOutcome::ComputationRefuted
        })
    }

    pub(crate) fn open_program<'a>(
        &self,
        record: &PalwTirClassRecordV1,
        wire: &'a [u8],
    ) -> Result<(PalwTirStepSpaceV1, ReadoutBinding, &'a [u8]), &'static str> {
        let (len, wire) = wire.split_first_chunk::<4>().ok_or("missing QF1 Readout layout length")?;
        let len = usize::try_from(u32::from_le_bytes(*len)).map_err(|_| "QF1 Readout layout length")?;
        if len > u16::MAX as usize {
            return Err("QF1 Readout layout exceeds carrier limit");
        }
        let (layout, wire) = wire.split_at_checked(len).ok_or("short QF1 Readout layout")?;
        let (metadata, wire) = wire.split_at_checked(66 + ROLES * 64).ok_or("short QF1 Readout metadata")?;
        let metadata: ReadoutMetadata = borsh::from_slice(metadata).map_err(|_| "invalid QF1 Readout metadata")?;

        let layout: PalwTirLayoutV1 = borsh::from_slice(layout).map_err(|_| "invalid QF1 Readout layout")?;
        record.check_program_v1()?;
        let class = PalwTirClassV1 {
            version: PALW_TIR_CLASS_VERSION_V1,
            program: record.program.as_ref().clone(),
            layout,
            tokenizer_id: record.tokenizer_id,
        };
        if class.tokenizer_id != self.tokenizer || class.class_id(&self.artifact) != self.class {
            return Err("QF1 Readout layout or model differs from the registration");
        }
        let space = PalwTirStepSpaceV1::new(&class).map_err(|_| "invalid QF1 Readout step space")?;
        let binding = ReadoutBinding::from_step_space(&space, metadata.final_norm)?;
        if binding.instance_descriptor(metadata.manifest, self.class, &metadata.scales) != self.descriptor {
            return Err("QF1 Readout metadata differs from the signed descriptor");
        }
        Ok((space, binding, wire))
    }
}

fn judge_readout(
    terminal: &Qf1TerminalContext<'_>,
    space: &PalwTirStepSpaceV1,
    binding: &ReadoutBinding,
    max_leaves: u64,
    wire: &[u8],
) -> Result<TerminalOutcome, &'static str> {
    let (job, t, chunks, trace) = trace_geometry(terminal, space, max_leaves)?;
    let l = job.prefill;
    let count = trace.count();
    let (index, mut witness) = wire.split_first_chunk::<4>().ok_or("missing QF1 Readout chunk index")?;
    let index = u32::from_le_bytes(*index);
    if index >= chunks {
        return Err("QF1 Readout chunk index out of range");
    }
    let first_chunk = count - 1 - u64::from(chunks);
    let previous = if index > 0 {
        Some(read_chunk(read_opening(&trace, first_chunk + u64::from(index) - 1, LAST_CHUNK_BYTES, &mut witness)?)?)
    } else {
        None
    };
    let current = read_chunk(read_opening(&trace, first_chunk + u64::from(index), LAST_CHUNK_BYTES, &mut witness)?)?;
    let offset = index as usize * CHUNK_BYTES;
    let len = (encoded_len(t)? as usize - offset).min(CHUNK_BYTES);
    let mut source = Vec::with_capacity(len);
    let steps_end = DOMAIN.len() + STEP_BYTES * t as usize;
    let mut tiles = 0;
    while source.len() < len {
        let cursor = offset + source.len();
        let (bytes, skip): (&[u8], usize);
        let mut header = [0; 5];
        if cursor < DOMAIN.len() {
            (bytes, skip) = (DOMAIN, cursor);
        } else if cursor >= steps_end {
            header[0] = END_TAG;
            header[1..].copy_from_slice(&t.to_le_bytes());
            (bytes, skip) = (&header, cursor - steps_end);
        } else {
            let relative = cursor - DOMAIN.len();
            let step = (relative / STEP_BYTES) as u32;
            let in_step = relative % STEP_BYTES;
            if in_step < 5 {
                header[0] = 1;
                header[1..].copy_from_slice(&step.to_le_bytes());
                (bytes, skip) = (&header, in_step);
            } else {
                let vector_byte = in_step - 5;
                let role = vector_byte / (WIDTH * 2);
                let tile_byte = vector_byte % (WIDTH * 2);
                let tile = (tile_byte / TILE_BYTES) as u32;
                tiles += 1;
                if tiles > MAX_SOURCE_TILES {
                    return Err("too many QF1 Readout source tiles");
                }
                let position = l - 1 + step;
                let (_, node) = binding.producers()[role];
                let within =
                    space.commit_geometry_at(position, role + 1, node, tile).ok_or("missing QF1 Readout source coordinate")?.0;
                let ordinal = 1 + space.running_commit_tiles(&job, position) + u128::from(step) + u128::from(within);
                let ordinal = u64::try_from(ordinal).map_err(|_| "QF1 Readout source ordinal overflow")?;
                let record = read_opening(&trace, ordinal, TILE_RECORD_BYTES, &mut witness)?;
                (bytes, skip) = (read_tile(record, position, role, node, tile)?, tile_byte % TILE_BYTES);
            }
        }
        let take = (bytes.len() - skip).min(len - source.len());
        source.extend_from_slice(&bytes[skip..skip + take]);
    }

    if !witness.is_empty() {
        return Err("trailing bytes in QF1 Readout disclosure");
    }
    Ok(if current.verify(t, index, previous.as_ref(), &source) {
        TerminalOutcome::ChallengeNotEstablished
    } else {
        TerminalOutcome::ComputationRefuted
    })
}

pub(super) fn trace_geometry(
    terminal: &Qf1TerminalContext<'_>,
    space: &PalwTirStepSpaceV1,
    max_leaves: u64,
) -> Result<(PalwTirJobShapeV1, u32, u32, TreeRoot), &'static str> {
    let (job, t, chunks) = trace_shape(terminal.counts, terminal.decode_limit, space, max_leaves)?;
    let trace = TreeRoot::from_claimed_digest(terminal.attempt, TreeKind::Trace, terminal.counts[3], terminal.roots[3].as_bytes())?;
    Ok((job, t, chunks, trace))
}

pub(crate) fn trace_shape(
    counts: [u64; 4],
    decode_limit: u32,
    space: &PalwTirStepSpaceV1,
    max_leaves: u64,
) -> Result<(PalwTirJobShapeV1, u32, u32), &'static str> {
    let [l, t, _, count] = counts;
    let l = u32::try_from(l).map_err(|_| "QF1 Readout input length")?;
    let t = u32::try_from(t).map_err(|_| "QF1 Readout output length")?;
    check_capacity(l, decode_limit)?;
    let chunks = record_count(t)?;
    let job = PalwTirJobShapeV1 { prefill: l, positions: l + t - 1 };
    let expected_count = space.running_commit_tiles(&job, job.positions) + u128::from(t) + u128::from(chunks) + 3;
    if t > decode_limit || count > max_leaves || u128::from(count) != expected_count {
        return Err("QF1 Readout trace differs from program or registration geometry");
    }
    Ok((job, t, chunks))
}

pub(super) fn read_opening<'a>(
    trace: &TreeRoot,
    ordinal: u64,
    record_len: usize,
    wire: &mut &'a [u8],
) -> Result<&'a [u8], &'static str> {
    let path_depth = (u64::BITS - (trace.count() - 1).leading_zeros()) as usize;
    let (record, rest) = wire.split_at_checked(record_len).ok_or("short QF1 Readout record")?;
    let (path, rest) = rest.split_at_checked(path_depth * 64).ok_or("short QF1 Readout opening")?;
    let path = path.chunks_exact(64).map(|word| word.try_into().unwrap()).collect::<Vec<_>>();
    if !trace.verify_opening(ordinal, record, &path) {
        return Err("unauthenticated QF1 Readout record");
    }
    *wire = rest;
    Ok(record)
}

fn read_chunk(record: &[u8]) -> Result<HashChunk, &'static str> {
    if record[0] != 4 || record[1..5] != ((LAST_CHUNK_BYTES - 5) as u32).to_le_bytes() || record[19] > 1 {
        return Err("malformed QF1 Readout chunk record");
    }
    Ok(HashChunk {
        index: u32::from_le_bytes(record[5..9].try_into().unwrap()),
        consumed: u64::from_le_bytes(record[9..17].try_into().unwrap()),
        length: u16::from_le_bytes(record[17..19].try_into().unwrap()),
        final_flag: record[19] == 1,
        chain_after: record[20..].try_into().unwrap(),
    })
}

fn read_tile(record: &[u8], position: u32, role: usize, node: u16, tile: u32) -> Result<&[u8], &'static str> {
    let layer = if role == ROLES - 1 { u16::MAX } else { role as u16 };
    let mut expected = [0; 23];
    expected[0] = 1;
    expected[1..5].copy_from_slice(&((TILE_RECORD_BYTES - 5) as u32).to_le_bytes());
    expected[5..9].copy_from_slice(&position.to_le_bytes());
    expected[9] = if layer == u16::MAX { 2 } else { 1 };
    expected[10..12].copy_from_slice(&layer.to_le_bytes());
    expected[12..16].copy_from_slice(&u32::from(node).to_le_bytes());
    expected[16..20].copy_from_slice(&(tile * TILE_LANES as u32).to_le_bytes());
    expected[20..22].copy_from_slice(&(TILE_LANES as u16).to_le_bytes());
    expected[22] = misaka_palw_tir::DType::I16.tag();
    let (header, values) = record.split_at(23);
    if header != expected || values.chunks_exact(2).any(|value| value == i16::MIN.to_le_bytes()) {
        return Err("QF1 Readout source differs from its canonical tensor coordinate");
    }
    Ok(values)
}
