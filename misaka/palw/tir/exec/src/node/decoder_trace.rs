//! Per-position Merkle commitments to local decoder execution. Only committed TIR values
//! enter the tree. Values are tiled in logical slot and lane order, independently of storage.
use crate::{NodeValue, StepSink};
use kaspa_consensus_core::{
    Hash64,
    palw_artifact::{
        PalwArtifactMerkleFrontierV1, PalwArtifactMultiproofStreamV1, PalwArtifactMultiproofV1, PalwArtifactOperandV1,
        artifact_leaf_parts_v1, reconstruct_artifact_multiproof_root_v1,
    },
};
use misaka_palw_tir::{TirError, TirErrorKind, TirResult};

pub const TILE_DOMAIN: &str = "MISAKA/PALW/TIR/local-decoder-trace/tile/v1";
pub const POSITION_DOMAIN: &[u8] = b"MISAKA/PALW/TIR/local-decoder-trace/position/v1";

pub struct DecoderPositionTrace {
    position: u32,
    tree: PalwArtifactMerkleFrontierV1,
    last_slot: Option<u32>,
    buffer: Vec<u8>,
    openings: Vec<TileRequest>,
    readout_slot: Option<u32>,
    readout_first_tile: Option<u64>,
}

struct TileRequest {
    index: u32,
    stream: PalwArtifactMultiproofStreamV1,
    operand: Option<PalwArtifactOperandV1>,
}

fn position_root(key: &[u8; 64], pos: u32, count: u64, root: Hash64) -> Hash64 {
    let mut h = blake2b_simd::Params::new().key(POSITION_DOMAIN).to_state();
    h.update(key).update(&pos.to_le_bytes()).update(&count.to_le_bytes()).update(&root.as_bytes());
    Hash64::from_bytes(*h.finalize().as_array())
}

/// Authenticate the selected tile's framed bytes against a previously fixed position root.
pub fn verify_tile<'a>(
    key: &[u8; 64],
    pos: u32,
    index: u32,
    expected_root: Hash64,
    opening: &'a PalwArtifactMultiproofV1,
) -> TirResult<&'a [u8]> {
    let [(at, operand)] = opening.opened.as_slice() else {
        return Err(invalid("expected one decoder trace tile"));
    };
    if *at != index
        || operand.tensor_name != TILE_DOMAIN
        || operand.layer.is_some()
        || operand.row_start != 0
        || operand.bytes.get(..4) != Some(pos.to_le_bytes().as_slice())
        || operand.bytes.len() > 2048
        || opening.siblings.len() > 32
    {
        return Err(invalid("incorrect decoder trace tile coordinates"));
    }
    let root = reconstruct_artifact_multiproof_root_v1(opening).map_err(|_| invalid("invalid decoder tile path"))?;
    if position_root(key, pos, u64::from(opening.leaf_count), root) != expected_root {
        return Err(invalid("decoder tile does not match position root"));
    }
    Ok(&operand.bytes)
}

/// Check a bounded fragment of the original Readout against its authenticated numerical producer.
/// The caller pins the source coordinates, position root and expected Readout fragment.
pub fn verify_readout_tile(
    key: &[u8; 64],
    pos: u32,
    index: u32,
    expected_root: Hash64,
    opening: &PalwArtifactMultiproofV1,
    source: &crate::readout::DecoderReadout,
    first_lane: u32,
    expected: &[u8],
) -> TirResult<()> {
    if first_lane >= source.width || !first_lane.is_multiple_of(64) {
        return Err(invalid("decoder Readout lane outside row or unaligned"));
    }
    let count = (source.width - first_lane).min(64) as u8;
    if expected.len() != usize::from(count) * 4 {
        return Err(invalid("incorrect decoder Readout fragment length"));
    }
    let frame = verify_tile(key, pos, index, expected_root, opening)?;
    if readout_fragment(frame, pos, source, first_lane)? != expected {
        return Err(invalid("decoder Readout fragment differs from authenticated producer tile"));
    }
    Ok(())
}

/// Parse one authenticated tile against the decoder's canonical Readout coordinates.
pub(super) fn readout_fragment<'a>(
    frame: &'a [u8],
    pos: u32,
    source: &crate::readout::DecoderReadout,
    first_lane: u32,
) -> TirResult<&'a [u8]> {
    if first_lane >= source.width || !first_lane.is_multiple_of(64) {
        return Err(invalid("unaligned or out-of-range Readout lane"));
    }
    let count = (source.width - first_lane).min(64) as u8;
    // Encode the expected canonical producer independently of the observation sink.
    let mut header = Vec::with_capacity(24);
    header.extend(pos.to_le_bytes());
    header.extend(source.slot.to_le_bytes());
    header.push(source.block);
    header.extend(source.layer.to_le_bytes());
    header.extend(source.node.to_le_bytes());
    header.extend([misaka_palw_tir::DType::I32.tag(), 1]);
    header.extend(source.width.to_le_bytes());
    header.extend(first_lane.to_le_bytes());
    header.push(count);
    frame
        .strip_prefix(header.as_slice())
        .filter(|v| v.len() == usize::from(count) * 4)
        .ok_or_else(|| invalid("incorrect authenticated Readout producer coordinates"))
}

impl DecoderPositionTrace {
    pub fn new(position: u32) -> Self {
        Self {
            position,
            tree: Default::default(),
            last_slot: None,
            buffer: Vec::new(),
            openings: Vec::new(),
            readout_slot: None,
            readout_first_tile: None,
        }
    }

    pub fn observe_readout(&mut self, slot: u32) {
        self.readout_slot = Some(slot);
    }

    pub fn readout_first_tile(&self) -> Option<u64> {
        self.readout_first_tile
    }

    /// Keep one selected tile and its siblings during replay, using the producer's declared count.
    pub fn with_opening(position: u32, count: u32, index: u32) -> TirResult<Self> {
        let mut trace = Self::new(position);
        trace.request_tile(count, index)?;
        Ok(trace)
    }

    pub fn request_tile(&mut self, count: u32, index: u32) -> TirResult<()> {
        if self.tree.leaf_count() != 0 || self.openings.iter().any(|r| r.index == index) {
            return Err(invalid("tile must be requested once before tracing"));
        }
        let stream = PalwArtifactMultiproofStreamV1::new(count, &[index]).ok_or_else(|| invalid("tile outside decoder trace"))?;
        self.openings.push(TileRequest { index, stream, operand: None });
        Ok(())
    }

    pub fn into_openings(self) -> impl Iterator<Item = TirResult<(u32, PalwArtifactMultiproofV1)>> {
        self.openings.into_iter().map(|req| {
            let operand = req.operand.ok_or_else(|| invalid("decoder tile was not observed"))?;
            let proof = req.stream.finish(&[(req.index, operand)]).ok_or_else(|| invalid("decoder tile count mismatch"))?;
            Ok((req.index, proof))
        })
    }

    pub fn into_opening(self) -> TirResult<PalwArtifactMultiproofV1> {
        if self.openings.len() != 1 {
            return Err(invalid("expected one requested decoder tile"));
        }
        Ok(self.into_openings().next().expect("one opening")?.1)
    }

    /// The caller publishes this only after the step committed successfully.
    pub fn commitment(&self, decoder_digest: &[u8; 64]) -> TirResult<(u64, Hash64)> {
        let root = self.tree.root().ok_or_else(|| invalid("empty decoder position trace"))?;
        let count = self.tree.leaf_count();
        Ok((count, position_root(decoder_digest, self.position, count, root)))
    }
}

fn invalid(msg: &'static str) -> TirError {
    TirError::new(TirErrorKind::Operand, msg)
}

impl StepSink for DecoderPositionTrace {
    fn node(&mut self, _: &NodeValue<'_>) {}

    fn try_node(&mut self, v: &NodeValue<'_>) -> TirResult<()> {
        if !v.commit || !v.dtype.committable() || self.last_slot.is_some_and(|prev| prev >= v.slot) {
            return Err(invalid("invalid decoder trace producer or order"));
        }
        self.last_slot = Some(v.slot);
        if self.readout_slot == Some(v.slot) {
            self.readout_first_tile = Some(self.tree.leaf_count());
        }
        let rank = u8::try_from(v.shape.len()).map_err(|_| invalid("decoder trace rank"))?;
        let b = &mut self.buffer;
        b.clear();
        b.extend_from_slice(&self.position.to_le_bytes());
        b.extend_from_slice(&v.slot.to_le_bytes());
        b.push(v.block);
        b.extend_from_slice(&v.layer.unwrap_or(u16::MAX).to_le_bytes());
        b.extend_from_slice(&v.node.to_le_bytes());
        b.extend_from_slice(&[v.dtype.tag(), rank]);
        for &d in v.shape {
            b.extend_from_slice(&u32::try_from(d).map_err(|_| invalid("decoder trace dimension"))?.to_le_bytes());
        }
        let header = b.len();
        // Empty tensors still contribute their producer and shape.
        for tile in 0..v.data.len().div_ceil(64).max(1) {
            let start = tile * 64;
            let count = (v.data.len() - start).min(64);
            b.truncate(header);
            b.extend_from_slice(&u32::try_from(start).map_err(|_| invalid("decoder trace offset"))?.to_le_bytes());
            b.push(count as u8);
            for i in start..start + count {
                let n = v.data.get(i);
                if !v.dtype.contains(n) {
                    return Err(invalid("decoder trace lane outside declared dtype"));
                }
                v.dtype.encode_le(n, b);
            }
            let leaf = artifact_leaf_parts_v1(TILE_DOMAIN, None, 0, b);
            for req in &mut self.openings {
                if u64::from(req.index) == self.tree.leaf_count() {
                    req.operand =
                        Some(PalwArtifactOperandV1 { tensor_name: TILE_DOMAIN.into(), layer: None, row_start: 0, bytes: b.clone() });
                }
                req.stream.push(leaf);
            }
            self.tree.push(leaf);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Slice;
    use misaka_palw_tir::DType;

    #[test]
    fn authenticated_partial_readout_requires_the_exact_source_and_lanes() {
        let source = crate::readout::DecoderReadout { block: 1, layer: 2, node: 9, slot: 17, width: 129 };
        let mut trace = DecoderPositionTrace::with_opening(5, 3, 2).unwrap();
        trace.observe_readout(source.slot);
        let mut values = [0i32; 129];
        values[128] = i32::MIN;
        let v = NodeValue {
            block: 1,
            layer: Some(2),
            node: 9,
            slot: 17,
            commit: true,
            dtype: DType::I32,
            shape: &[129],
            data: Slice::I32(&values),
        };
        trace.try_node(&v).unwrap();
        assert_eq!(trace.readout_first_tile(), Some(0));
        let key = [31; 64];
        let (count, root) = trace.commitment(&key).unwrap();
        assert_eq!(count, 3);
        let opening = trace.into_opening().unwrap();
        let lane = i32::MIN.to_le_bytes();
        verify_readout_tile(&key, 5, 2, root, &opening, &source, 128, &lane).unwrap();
        let mut wrong = source.clone();
        wrong.layer += 1;
        assert!(verify_readout_tile(&key, 5, 2, root, &opening, &wrong, 128, &lane).is_err());
        assert!(verify_readout_tile(&key, 5, 2, root, &opening, &source, 128, &[0; 4]).is_err());
        assert!(verify_readout_tile(&key, 5, 2, root, &opening, &source, 64, &[0; 256]).is_err());
        assert!(verify_tile(&key, 4, 2, root, &opening).is_err());
        assert!(verify_tile(&[0; 64], 5, 2, root, &opening).is_err());
    }
}
