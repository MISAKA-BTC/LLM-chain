//! Per-position Merkle commitments to local decoder execution. Only committed TIR values
//! enter the tree. Values are tiled in logical slot and lane order, independently of storage.
use crate::{NodeValue, StepSink};
use kaspa_consensus_core::{
    Hash64,
    palw_artifact::{
        PalwArtifactMerkleFrontierV1, PalwArtifactMultiproofStreamV1, PalwArtifactMultiproofV1, PalwArtifactOperandV1,
        artifact_leaf_parts_v1, artifact_leaf_v1, artifact_node_v1, reconstruct_artifact_multiproof_root_v1,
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
    requested: std::collections::BTreeMap<u32, usize>,
    opening_count: Option<u32>,
    opening_stream: Option<PalwArtifactMultiproofStreamV1>,
    readout_slot: Option<u32>,
    readout_first_tile: Option<u64>,
}

struct TileRequest {
    index: u32,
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
            requested: Default::default(),
            opening_count: None,
            opening_stream: None,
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
        if self.tree.leaf_count() != 0 || self.opening_stream.is_some() || self.requested.contains_key(&index) {
            return Err(invalid("tile must be requested once before tracing"));
        }
        if index >= count || self.opening_count.is_some_and(|expected| expected != count) {
            return Err(invalid("inconsistent decoder tile count or index"));
        }
        self.opening_count = Some(count);
        self.requested.insert(index, self.openings.len());
        self.openings.push(TileRequest { index, operand: None });
        Ok(())
    }

    pub fn into_openings(self) -> impl Iterator<Item = TirResult<(u32, PalwArtifactMultiproofV1)>> {
        let paths = self.finish_paths();
        let (paths, error) = match paths {
            Ok(paths) => (paths, None),
            Err(err) => (Vec::new(), Some(err)),
        };
        error.into_iter().map(Err).chain(paths.into_iter().map(Ok))
    }

    fn finish_paths(self) -> TirResult<Vec<(u32, PalwArtifactMultiproofV1)>> {
        if self.openings.is_empty() {
            return Ok(Vec::new());
        }
        let operands = self
            .openings
            .into_iter()
            .map(|request| Ok((request.index, request.operand.ok_or_else(|| invalid("decoder tile was not observed"))?)))
            .collect::<TirResult<Vec<_>>>()?;
        let stream = self.opening_stream.ok_or_else(|| invalid("missing decoder tile stream"))?;
        let combined = stream.finish(&operands).ok_or_else(|| invalid("decoder tile count mismatch"))?;
        if operands.len() == 1 {
            return Ok(vec![(operands[0].0, combined)]);
        }
        drop(operands);
        // Expand shared branches once. Each exported path keeps its original single-tile wire format.
        let mut paths: Vec<Vec<Hash64>> = vec![Vec::new(); combined.opened.len()];
        let mut siblings = combined.siblings.into_iter();
        let mut width = combined.leaf_count;
        // A branch covers a contiguous range in the sorted draw, including across odd promotions.
        let mut branches: Vec<_> =
            combined.opened.iter().enumerate().map(|(i, (index, operand))| (*index, artifact_leaf_v1(operand), i..i + 1)).collect();
        while width > 1 {
            let mut parents = Vec::with_capacity(branches.len());
            let mut nodes = branches.into_iter().peekable();
            while let Some((index, hash, mut range)) = nodes.next() {
                let partner = index ^ 1;
                let parent = if partner >= width {
                    hash
                } else {
                    let paired = nodes.next_if(|(next, _, _)| *next == partner);
                    let other = match &paired {
                        Some((_, other, _)) => *other,
                        None => siblings.next().ok_or_else(|| invalid("missing shared decoder tile sibling"))?,
                    };
                    for path in &mut paths[range.clone()] {
                        path.push(other);
                    }
                    if let Some((_, _, other_range)) = paired {
                        range.end = other_range.end;
                        for path in &mut paths[other_range] {
                            path.push(hash);
                        }
                    }
                    if index.is_multiple_of(2) { artifact_node_v1(&hash, &other) } else { artifact_node_v1(&other, &hash) }
                };
                parents.push((index / 2, parent, range));
            }
            branches = parents;
            width = width.div_ceil(2);
        }
        let mut openings: Vec<_> = combined
            .opened
            .into_iter()
            .zip(paths)
            .map(|((index, operand), siblings)| {
                (index, PalwArtifactMultiproofV1 { leaf_count: combined.leaf_count, opened: vec![(index, operand)], siblings })
            })
            .collect();
        openings.sort_unstable_by_key(|(index, _)| self.requested[index]);
        Ok(openings)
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
        if self.opening_stream.is_none()
            && let Some(count) = self.opening_count
        {
            let indices: Vec<_> = self.requested.keys().copied().collect();
            self.opening_stream =
                Some(PalwArtifactMultiproofStreamV1::new(count, &indices).ok_or_else(|| invalid("invalid decoder tile draw"))?);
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
            if let Some(stream) = &mut self.opening_stream {
                if let Ok(index) = u32::try_from(self.tree.leaf_count())
                    && let Some(&request) = self.requested.get(&index)
                {
                    self.openings[request].operand =
                        Some(PalwArtifactOperandV1 { tensor_name: TILE_DOMAIN.into(), layer: None, row_start: 0, bytes: b.clone() });
                }
                stream.push(leaf);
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
    fn shared_stream_keeps_individual_paths_and_request_order() {
        let values = (0..1025).collect::<Vec<i32>>();
        let value = NodeValue {
            block: 1,
            layer: Some(0),
            node: 3,
            slot: 4,
            commit: true,
            dtype: DType::I32,
            shape: &[1025],
            data: Slice::I32(&values),
        };
        let mut trace = DecoderPositionTrace::new(2);
        for index in [16, 0, 15] {
            trace.request_tile(17, index).unwrap();
        }
        assert!(trace.request_tile(18, 1).is_err());
        assert!(trace.request_tile(17, 0).is_err());
        trace.try_node(&value).unwrap();
        let key = [4; 64];
        let (_, root) = trace.commitment(&key).unwrap();
        let mut paths = trace.into_openings();
        for index in [16, 0, 15] {
            let (actual, path) = paths.next().unwrap().unwrap();
            assert_eq!(actual, index);
            let mut single = DecoderPositionTrace::with_opening(2, 17, index).unwrap();
            single.try_node(&value).unwrap();
            assert_eq!(path, single.into_opening().unwrap());
            verify_tile(&key, 2, index, root, &path).unwrap();
        }
        assert!(paths.next().is_none());
    }

    #[test]
    fn large_draw_authenticates_every_tile_in_request_order() {
        let count = 513;
        let values = vec![7; 64 * count];
        let shape = [values.len()];
        let value = NodeValue {
            block: 1,
            layer: None,
            node: 0,
            slot: 0,
            commit: true,
            dtype: DType::I32,
            shape: &shape,
            data: Slice::I32(&values),
        };
        let mut trace = DecoderPositionTrace::new(0);
        let draw: Vec<_> = (0..count as u32).map(|i| (i * 97) % count as u32).collect();
        for &index in &draw {
            trace.request_tile(count as u32, index).unwrap();
        }
        trace.try_node(&value).unwrap();
        let key = [19; 64];
        let (_, root) = trace.commitment(&key).unwrap();
        let paths = trace.into_openings().collect::<TirResult<Vec<_>>>().unwrap();
        assert_eq!(paths.len(), draw.len());
        for ((index, path), expected) in paths.into_iter().zip(draw) {
            assert_eq!(index, expected);
            verify_tile(&key, 0, index, root, &path).unwrap();
        }
    }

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
