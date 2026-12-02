//! HEX64 decoder identity, final-carry Readout and registered input-frame geometry.
use crate::{
    Hash64, palw_tir_class_v1::PalwTirClassV1, palw_tir_court_v1::PalwTirInventoryIndexV1, palw_tir_step_v1::PalwTirStepSpaceV1,
};
use borsh::{BorshDeserialize, BorshSerialize};
use misaka_palw_tir::{DType, Dim};

pub const DOMAIN: &[u8] = b"MISAKA/PALW/TIR/local-decoder-final-carry/v1";

#[derive(Debug, BorshSerialize, BorshDeserialize)]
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

impl DecoderSpec {
    /// Recover the source coordinates only after both layers of the independently pinned profile match.
    pub fn from_hex64_preimages(expected: &[u8; 64], base: &[u8], frame: &[u8]) -> Result<Self, String> {
        if blake2b_simd::Params::new().key(b"MISAKA/PALW/TIR/hex64-decoder-frame/v1").hash(frame).as_bytes() != expected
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
    ) -> Result<Self, String> {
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
        validate_frame(&frame[64..], space.program.token_bound, space.layout.max_context, spec.max_new_tokens)?;
        Ok(spec)
    }

    pub fn encode(&self) -> Vec<u8> {
        borsh::to_vec(self).expect("writing a fixed-size decoder specification to memory")
    }

    pub fn digest(&self) -> blake2b_simd::Hash {
        blake2b_simd::Params::new().key(DOMAIN).hash_length(64).hash(&self.encode())
    }
}

fn validate_frame(mut wire: &[u8], vocab: u32, history: u32, limit: u32) -> Result<(), String> {
    // The minimum job contains one token. Each attempt expands to 64 digits.
    let mut required = 64u32.checked_add(limit).ok_or("decoder window overflow")?;
    if limit == 0 {
        return Err("empty decoder generation window".into());
    }
    for segment in 0..4 {
        let (count, rest) = wire.split_first_chunk::<4>().ok_or("short decoder frame")?;
        let count = u32::from_le_bytes(*count);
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
        let bytes = (count as usize).checked_mul(4).ok_or("decoder frame length overflow")?;
        let (data, rest) = rest.split_at_checked(bytes).ok_or("short decoder frame tokens")?;
        let mut digits = [0; 16];
        for (i, id) in data.chunks_exact(4).enumerate() {
            let id = u32::from_le_bytes(id.try_into().expect("token chunk"));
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
        wire = rest;
    }
    if !wire.is_empty() {
        return Err("trailing decoder frame bytes".into());
    }
    Ok(())
}
