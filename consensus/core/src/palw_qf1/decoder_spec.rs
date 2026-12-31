//! HEX64 decoder identity, final-carry Readout and registered input-frame geometry.
use crate::{
    Hash64, palw_tir_class_v1::PalwTirClassV1, palw_tir_court_v1::PalwTirInventoryIndexV1, palw_tir_step_v1::PalwTirStepSpaceV1,
};
use borsh::{BorshDeserialize, BorshSerialize};
use misaka_palw_tir::{DType, Dim};

const FRAME_DOMAIN: &[u8] = b"MISAKA/PALW/TIR/hex64-decoder-frame/v1";
pub const DOMAIN: &[u8] = b"MISAKA/PALW/TIR/local-decoder-final-carry/v1";

#[derive(Clone, Debug, BorshSerialize, BorshDeserialize)]
pub struct DecoderSpec {
    pub program_digest: [u8; 64],
    pub inventory_root: [u8; 64],
    pub inventory_leaves: u32,
    pub tokenizer_id: [u8; 64],
    pub max_new_tokens: u32,
    pub eos: Option<u32>,
    pub block: u8,
    pub layer: u16,
    pub node: u16,
    pub slot: u32,
    pub width: u32,
}

#[derive(Clone)]
pub struct RegisteredDecoder {
    pub descriptor: Hash64,
    pub class_id: Hash64,
    pub spec: DecoderSpec,
    pub vocab: u32,
    pub max_positions: u32,
    /// Prefix, 64 attempt digits, middle and suffix, excluding the job itself.
    pub frame_tokens: u32,
}

impl RegisteredDecoder {
    /// Reopen the immutable decoder after the caller authenticates the historical EXEC close and its signed slot.
    pub(crate) fn from_certified_exec(
        descriptor: Hash64,
        registration: &crate::palw_tb1::exec_registration::ExecRegistration<'_>,
        base: &[u8],
        frame: &[u8],
    ) -> Result<Self, &'static str> {
        let spec = DecoderSpec::from_hex64_preimages(&descriptor.as_bytes(), base, frame).map_err(|_| "incorrect HEX64 preimages")?;
        if spec.inventory_root != registration.model_root.as_bytes()
            || spec.tokenizer_id != registration.tokenizer.as_bytes()
            || spec.max_new_tokens != registration.decode_tokens
        {
            return Err("HEX64 decoder differs from certified registration");
        }
        let frame_tokens = validate_frame(&frame[64..], registration.vocab, registration.max_positions, registration.decode_tokens)
            .map_err(|_| "invalid certified HEX64 frame")?;
        Ok(Self {
            descriptor,
            class_id: registration.class_id,
            spec,
            vocab: registration.vocab,
            max_positions: registration.max_positions,
            frame_tokens,
        })
    }

    pub fn accepts_exec(&self, vocab: u32, positions: u32, job: u32, limit: u32) -> bool {
        self.vocab == vocab
            && self.max_positions == positions
            && self.spec.max_new_tokens == limit
            && job > 0
            && self.frame_tokens.checked_add(job).and_then(|n| n.checked_add(limit.checked_sub(1)?)).is_some_and(|n| n <= positions)
    }

    pub fn minimum_trace_leaves(&self, job_tokens: u32) -> u64 {
        self.required_trace_capacity(job_tokens, false)
    }

    /// New registrations must cover a full decode even when EOS is enabled.
    /// Earlier registrations could promise just one answer when EOS was possible.
    pub fn required_trace_capacity(&self, job_tokens: u32, ticket_qualified_panel: bool) -> u64 {
        let answers = if ticket_qualified_panel || self.spec.eos.is_none() { self.spec.max_new_tokens } else { 1 };
        u64::from(self.frame_tokens) + u64::from(job_tokens) + u64::from(answers)
    }

    pub fn winner_storage_policy(
        &self,
        job_tokens: u32,
        service: Option<crate::palw_tb1::winner_clock::Policy>,
        local: Option<crate::palw_tb1::winner_capacity::LocalEvidencePolicy>,
    ) -> Result<Option<crate::palw_tb1::winner_clock::Policy>, &'static str> {
        let Some(local) = local else {
            return Ok(service);
        };
        let mut policy = service.ok_or("local evidence requires a funded Court clock")?;
        let input = u64::from(self.frame_tokens) + u64::from(job_tokens);
        let answers = u64::from(self.spec.max_new_tokens);
        let trees = [input, answers, answers * u64::from(self.spec.width.div_ceil(64)), input + answers];
        policy.evidence_bytes = local.stock_bytes(policy, trees)?;
        Ok(Some(policy))
    }

    pub fn winner_reserved_bytes(
        &self,
        job_tokens: u32,
        service: Option<crate::palw_tb1::winner_clock::Policy>,
        local: Option<crate::palw_tb1::winner_capacity::LocalEvidencePolicy>,
        split: Option<crate::palw_tb1::winner_capacity::SplitFilingPolicy>,
    ) -> Result<u64, &'static str> {
        let base = self.maximum_work_material_bytes(job_tokens)?;
        if split.is_some() && (local.is_none() || service.is_none()) {
            return Err("independent witness requires a local Court contract");
        }
        let Some(policy) = self.winner_storage_policy(job_tokens, service, local)? else {
            return Ok(base);
        };
        let dedicated = split.map(|s| s.reserved_bytes()).transpose()?.unwrap_or(0);
        policy.reserved_bytes(base).and_then(|n| n.checked_add(dedicated)).ok_or("winner data and evidence reservation overflows")
    }

    /// Canonical bytes of one full-length paid Original and its four sets of leaf preimages.
    /// Excludes model artifacts, Merkle indexes, filesystem encoding and additional custodians.
    pub fn maximum_work_material_bytes(&self, job_tokens: u32) -> Result<u64, &'static str> {
        if !self.accepts_exec(self.vocab, self.max_positions, job_tokens, self.spec.max_new_tokens) || self.spec.width == 0 {
            return Err("invalid HEX64 material geometry");
        }
        let input = u128::from(self.frame_tokens) + u128::from(job_tokens);
        let answers = u128::from(self.spec.max_new_tokens);
        let width = u128::from(self.spec.width);
        // One i32 per lane, with a decision and lane offset on each Readout chunk.
        let readout_bytes = answers * (4 * width + 8 * width.div_ceil(64));
        // Non-decision position: tag, position, tile count, root and absent marker (78).
        // A decision also has a u64 first-tile offset. End has two tags, four u32 and three roots.
        let trace_bytes = (input - 1) * 78 + answers * 86 + 210;
        let original_body = 4 * (8 + 64) + 32;
        u64::try_from(original_body + 4 * (input + answers) + readout_bytes + trace_bytes)
            .map_err(|_| "HEX64 material byte count exceeds u64")
    }

    pub fn check_work_counts(&self, job_tokens: u32, max_leaves: u64, counts: [u64; 4]) -> Result<(), &'static str> {
        let [input, answers, readout, trace] = counts;
        let limit = u64::from(self.spec.max_new_tokens);
        if input != u64::from(self.frame_tokens) + u64::from(job_tokens)
            || answers == 0
            || answers > limit
            || (self.spec.eos.is_none() && answers != limit)
            || answers.checked_mul(u64::from(self.spec.width.div_ceil(64))) != Some(readout)
            || input.checked_add(answers) != Some(trace)
            || trace > max_leaves
        {
            return Err("HEX64 tree counts differ from the registered frame, decode limit or signed trace bound");
        }
        Ok(())
    }

    pub fn matches_frame(&self, frame: &[u8]) -> bool {
        blake2b_simd::Params::new().key(FRAME_DOMAIN).hash(frame).as_bytes() == self.descriptor.as_byte_slice()
    }

    pub fn job_input_offset(&self, frame: &[u8]) -> Result<u64, String> {
        if !self.matches_frame(frame) {
            return Err("different registered frame".into());
        }
        let mut wire = frame.get(64..).ok_or("short HEX64 frame")?;
        let prefix = frame_segment(&mut wire)?;
        frame_segment(&mut wire)?;
        let middle = frame_segment(&mut wire)?;
        Ok(64 + (prefix.len() / 4) as u64 + (middle.len() / 4) as u64)
    }

    /// Render the same registered frame used to admit this EXEC registration.
    pub fn input_tokens(&self, frame: &[u8], attempt: &[u8; 32], job: &[u32]) -> Result<Vec<u32>, String> {
        let len = u32::try_from(job.len()).map_err(|_| "HEX64 job length overflow")?;
        if !self.accepts_exec(self.vocab, self.max_positions, len, self.spec.max_new_tokens)
            || job.iter().any(|id| *id >= self.vocab)
            || !self.matches_frame(frame)
        {
            return Err("job or frame differs from the registered decoder".into());
        }
        let mut wire = frame.get(64..).ok_or("short HEX64 frame")?;
        let prefix = frame_segment(&mut wire)?;
        let digits = frame_segment(&mut wire)?;
        let middle = frame_segment(&mut wire)?;
        let suffix = frame_segment(&mut wire)?;
        let table: Vec<_> = tokens(digits).collect();
        if table.len() != 16 || !wire.is_empty() {
            return Err("invalid HEX64 digit table or trailing frame".into());
        }
        let mut input = Vec::new();
        input.try_reserve_exact((self.frame_tokens + len) as usize).map_err(|_| "HEX64 input allocation")?;
        input.extend(tokens(prefix));
        for byte in attempt {
            input.extend([table[usize::from(*byte >> 4)], table[usize::from(*byte & 15)]]);
        }
        input.extend(tokens(middle));
        input.extend_from_slice(job);
        input.extend(tokens(suffix));
        Ok(input)
    }
}

impl DecoderSpec {
    /// Necessary for a later registered HEX64 opening. This does not validate
    /// the remaining descriptor fields or authorize a mining job.
    pub fn check_final_carry(space: &PalwTirStepSpaceV1) -> Result<(), &'static str> {
        let position = space.program.schedule.layers.len();
        let &(block, Some(_)) = space.occurrences().get(position).ok_or("missing final decoder layer")? else {
            return Err("missing final decoder layer");
        };
        let body = &space.program.blocks[usize::from(block)];
        let &node = body.carry_out.first().ok_or("missing decoder carry")?;
        let producer = body.nodes.get(usize::from(node)).ok_or("missing decoder carry producer")?;
        if !producer.commit || producer.out.dtype != DType::I32 {
            return Err("registered HEX64 requires a committed I32 final layer carry, incompatible with the QF1 I16 residual");
        }
        Ok(())
    }

    /// Recover the source coordinates only after both layers of the independently pinned profile match.
    pub fn from_hex64_preimages(expected: &[u8; 64], base: &[u8], frame: &[u8]) -> Result<Self, String> {
        if blake2b_simd::Params::new().key(FRAME_DOMAIN).hash(frame).as_bytes() != expected
            || !frame.starts_with(blake2b_simd::Params::new().key(DOMAIN).hash(base).as_bytes())
        {
            return Err("decoder identity mismatch".into());
        }
        borsh::from_slice(base).map_err(|e| e.to_string())
    }

    /// Bind a disclosed profile to a particular registered TIR class and ordinary inventory.
    pub fn open_registered(
        expected: &[u8; 64],
        base: &[u8],
        frame: &[u8],
        class_id: Hash64,
        inventory: Hash64,
        class: &PalwTirClassV1,
    ) -> Result<RegisteredDecoder, String> {
        let spec = Self::from_hex64_preimages(expected, base, frame)?;
        if spec.inventory_root != inventory.as_bytes()
            || spec.tokenizer_id != class.tokenizer_id.as_bytes()
            || class.class_id(&inventory) != class_id
            || spec.program_digest != *blake2b_simd::blake2b(&class.program).as_array()
        {
            return Err("HEX64 descriptor differs from registered class, program or inventory".into());
        }
        let space = PalwTirStepSpaceV1::new(class).map_err(|e| e.to_string())?;
        let position = space.program.schedule.layers.len();
        let &(block, Some(layer)) = space.occurrences().get(position).ok_or("missing final decoder layer")? else {
            return Err("missing final decoder layer".into());
        };
        let body = &space.program.blocks[usize::from(block)];
        let &node = body.carry_out.first().ok_or("missing decoder carry")?;
        let producer = body.nodes.get(usize::from(node)).ok_or("missing decoder carry producer")?;
        if (block, layer, node) != (spec.block, spec.layer, spec.node)
            || space.node_slot(position, node) != Some(spec.slot)
            || !producer.commit
            || producer.out.dtype != DType::I32
            || spec.width == 0
            || producer.out.shape.as_slice() != [Dim::Fixed(spec.width)]
            || PalwTirInventoryIndexV1::new(&space.program).ok_or("invalid decoder inventory")?.leaf_count() != spec.inventory_leaves
            || spec.eos.is_some_and(|id| id >= space.program.token_bound)
        {
            return Err("HEX64 Readout coordinates or model geometry differ".into());
        }
        let vocab = space.program.token_bound;
        let max_positions = space.layout.max_context;
        let frame_tokens = validate_frame(&frame[64..], vocab, max_positions, spec.max_new_tokens)?;
        Ok(RegisteredDecoder { descriptor: Hash64::from_bytes(*expected), class_id, spec, vocab, max_positions, frame_tokens })
    }

    pub fn encode(&self) -> Vec<u8> {
        borsh::to_vec(self).expect("writing a fixed-size decoder specification to memory")
    }

    pub fn digest(&self) -> blake2b_simd::Hash {
        blake2b_simd::Params::new().key(DOMAIN).hash_length(64).hash(&self.encode())
    }
}

fn frame_segment<'a>(wire: &mut &'a [u8]) -> Result<&'a [u8], String> {
    let (count, rest) = wire.split_first_chunk::<4>().ok_or("short decoder frame")?;
    let bytes = (u32::from_le_bytes(*count) as usize).checked_mul(4).ok_or("decoder frame length overflow")?;
    let (data, rest) = rest.split_at_checked(bytes).ok_or("short decoder frame tokens")?;
    *wire = rest;
    Ok(data)
}

fn tokens(data: &[u8]) -> impl Iterator<Item = u32> + '_ {
    data.chunks_exact(4).map(|id| u32::from_le_bytes(id.try_into().expect("token chunk")))
}

fn validate_frame(mut wire: &[u8], vocab: u32, history: u32, limit: u32) -> Result<u32, String> {
    // The minimum job contains one token. Each attempt expands to 64 digits.
    let mut required = 64u32.checked_add(limit).ok_or("decoder window overflow")?;
    if limit == 0 {
        return Err("empty decoder generation window".into());
    }
    for segment in 0..4 {
        let data = frame_segment(&mut wire)?;
        let count = (data.len() / 4) as u32;
        if segment == 1 {
            if count != 16 {
                return Err("expected sixteen decoder digit tokens".into());
            }
        } else {
            required = required.checked_add(count).ok_or("decoder window overflow")?;
        }
        if required > history {
            return Err("decoder frame exceeds registered context".into());
        }
        let mut digits = [0; 16];
        for (i, id) in tokens(data).enumerate() {
            if id >= vocab {
                return Err("decoder frame token outside vocabulary".into());
            }
            if segment == 1 {
                if digits[..i].contains(&id) {
                    return Err("duplicate decoder digit token".into());
                }
                digits[i] = id;
            }
        }
    }
    if !wire.is_empty() {
        return Err("trailing decoder frame bytes".into());
    }
    Ok(required - limit)
}

#[cfg(test)]
mod trace_capacity_tests {
    use super::*;

    #[test]
    fn winner_registration_covers_late_eos_but_accepts_an_early_end() {
        let mut decoder = RegisteredDecoder {
            descriptor: Hash64::default(),
            class_id: Hash64::default(),
            vocab: 32,
            max_positions: 128,
            frame_tokens: 64,
            spec: DecoderSpec {
                program_digest: [0; 64],
                inventory_root: [0; 64],
                inventory_leaves: 1,
                tokenizer_id: [0; 64],
                max_new_tokens: 8,
                eos: Some(2),
                block: 0,
                layer: 0,
                node: 0,
                slot: 0,
                width: 65,
            },
        };
        assert_eq!(decoder.minimum_trace_leaves(3), 68);
        assert_eq!(decoder.required_trace_capacity(3, true), 75);
        assert_eq!(decoder.maximum_work_material_bytes(3), Ok(320 + 4 * 75 + 8 * (260 + 16) + 66 * 78 + 8 * 86 + 210));
        decoder.check_work_counts(3, 75, [67, 1, 2, 68]).unwrap();
        decoder.check_work_counts(3, 75, [67, 8, 16, 75]).unwrap();
        assert!(decoder.check_work_counts(3, 75, [67, 8, 15, 75]).is_err());
        assert!(decoder.check_work_counts(3, 75, [67, 8, 16, 74]).is_err());
        decoder.spec.eos = None;
        assert_eq!(decoder.minimum_trace_leaves(3), 75);
        assert!(decoder.check_work_counts(3, 75, [67, 1, 2, 68]).is_err());
        decoder.max_positions = u32::MAX;
        decoder.spec.max_new_tokens = u32::MAX - 67;
        decoder.spec.width = u32::MAX;
        assert_eq!(decoder.maximum_work_material_bytes(3), Err("HEX64 material byte count exceeds u64"));
    }
}
