//! Physical placement of direct dense i8 projection weights. All consumers of
//! a parameter must be able to use complete canonical rows.
use crate::tiers::{TirResidencyArithmeticV1, TirTiersV1};
use misaka_palw_tir::{DType, Dim, Prim, Ref, TirProgramV1};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

mod tile;
use tile::ProjectionTile;

#[derive(Default)]
pub(super) struct ProjectionStore {
    pub params: BTreeSet<u16>,
    pub tile: Mutex<ProjectionTile>,
    pub prefixes: BTreeMap<(u16, Option<u16>), ProjectionTile>,
    pub layer_cache: Option<Mutex<LayerCache>>,
}

/// One shared slab. Only complete successful prefix reads enter the index.
pub(super) struct LayerCache {
    data: ProjectionTile,
    layer: Option<u16>,
    used: usize,
    entries: BTreeMap<u16, std::ops::Range<usize>>,
}

impl LayerCache {
    pub(super) fn visit(
        &mut self,
        param: u16,
        layer: Option<u16>,
        rows: usize,
        width: usize,
        tile: usize,
        mut fill: impl FnMut(usize, &mut [u8]) -> misaka_palw_tir::TirResult<()>,
        mut consume: impl FnMut(&[u8], bool) -> misaka_palw_tir::TirResult<()>,
    ) -> misaka_palw_tir::TirResult<usize> {
        if self.layer != layer {
            self.entries.clear();
            self.used = 0;
            self.layer = layer;
        }
        let existing = self.entries.get(&param);
        let hit = existing.is_some();
        let range = existing.cloned().unwrap_or_else(|| {
            let count = rows.min((self.data.len() - self.used) / width);
            self.used..self.used + count * width
        });
        for start in (range.start..range.end).step_by(tile) {
            let chunk = start..start.saturating_add(tile).min(range.end);
            if !hit {
                fill(start - range.start, &mut self.data[chunk.clone()])?;
            }
            self.data.visit(chunk, |bytes| consume(bytes, hit))?;
        }
        let count = range.len() / width;
        if !hit && count > 0 {
            self.used = range.end;
            self.entries.insert(param, range);
        }
        Ok(count)
    }
}

pub(super) struct ProjectionPlacement {
    params: BTreeSet<u16>,
    prefixes: BTreeMap<(u16, Option<u16>), usize>,
    layer_bytes: Option<u64>,
}

impl ProjectionStore {
    pub fn placement(
        p: &TirProgramV1,
        tiers: &TirTiersV1,
        a: &mut TirResidencyArithmeticV1,
        policy: super::TirResidencyPolicyV1,
    ) -> Result<ProjectionPlacement, String> {
        let cache_limit = policy.projection_cache_limit().ok_or("expected streamed projection policy")?;
        let budget = policy.budget_for(a.weight_bytes).ok_or("missing projection budget")?;
        let selected = Self::eligible(p);
        let mut largest_row = 0;
        let mut largest_tensor = 0;
        for &j in &selected {
            let t = &tiers.params[j as usize];
            let bytes = t.instance_bytes.checked_mul(t.instances.len() as u64).ok_or("projection extent overflow")?;
            a.projection_bytes = a.projection_bytes.checked_add(bytes).ok_or("projection total overflow")?;
            if p.params[j as usize].per_layer {
                a.layered_projection_bytes =
                    a.layered_projection_bytes.checked_add(bytes).ok_or("layer projection extent overflow")?;
            }
            a.pinned_bytes = a.pinned_bytes.checked_sub(bytes).ok_or("invalid projection placement")?;
            a.pinned_instances -= t.instances.len() as u32;
            a.floor_bytes = a.floor_bytes.checked_sub(bytes).ok_or("invalid projection floor")?;
            largest_row = largest_row.max(u64::from(p.params[j as usize].shape[1]));
            largest_tensor = largest_tensor.max(t.instance_bytes);
        }
        // The open pass uses the same buffer. Even a tiny budget must hold one
        // complete element of any row-served type for its range observation.
        let mut min_tile = largest_row;
        for (param, tier) in p.params.iter().zip(&tiers.params) {
            if tier.tier.is_rows() {
                min_tile = min_tile.max(param.dtype.width() as u64);
                largest_tensor = largest_tensor.max(tier.instance_bytes);
            }
        }
        let adapter = match policy {
            super::TirResidencyPolicyV1::CompositeBytes { adapter_bytes, .. } => adapter_bytes,
            _ => 0,
        };
        // A composite lease is drawn from spare_weight_bytes after allowing all routed rows.
        let parent_floor = if adapter == 0 {
            a.floor_bytes
        } else {
            let routed_floor = a
                .pinned_bytes
                .checked_add(a.in_flight_bytes)
                .and_then(|n| n.checked_add(a.routed_bytes))
                .ok_or("composite parent floor overflow")?;
            a.floor_bytes.max(routed_floor)
        };
        let floor = parent_floor.checked_add(adapter).ok_or("composite weight floor overflow")?;
        let minimum = floor.checked_add(min_tile).ok_or("projection floor overflow")?;
        if budget < minimum {
            if adapter > 0 {
                return Err(format!(
                    "composite weights require at least {minimum} bytes including {adapter} adapter bytes and {min_tile} staging bytes; provided {budget}"
                ));
            }
            return Err(format!(
                "streamed weights require at least {minimum} bytes including {min_tile} staging bytes; provided {budget}"
            ));
        }
        let tile_bytes = largest_tensor.min(budget - floor).min(min_tile.max(4 << 20));
        a.floor_bytes = minimum;
        a.projection_tile_bytes = tile_bytes;
        // Keep the existing routed working set and staging tile. Repeated layer
        // projections have priority over projections used only at readout.
        let mut remaining = cache_limit.min(a.spare_weight_bytes(budget).saturating_sub(adapter));
        let mut prefixes = BTreeMap::new();
        if matches!(policy, super::TirResidencyPolicyV1::LayerCachedBytes { .. }) {
            // Only one owner can occupy the slab at a time. Round to whole
            // rows independently for each possible owner before taking the max.
            let mut owners = BTreeMap::<Option<u16>, u64>::new();
            for &j in &selected {
                let t = &tiers.params[j as usize];
                let width = u64::from(p.params[j as usize].shape[1]);
                for &layer in &t.instances {
                    let used = owners.entry(layer).or_default();
                    if width != 0 {
                        let bytes = (remaining - *used).min(t.instance_bytes);
                        *used += bytes / width * width;
                    }
                }
            }
            // Each owner's prefix is bounded by that owner's selected instance
            // bytes; their sum fits the checked total layered projection extent.
            a.layered_projection_prefix_bytes = owners.iter().filter(|(layer, _)| layer.is_some()).map(|(_, bytes)| *bytes).sum();
            a.projection_cache_bytes = owners.into_values().max().unwrap_or(0);
            return Ok(ProjectionPlacement { params: selected, prefixes, layer_bytes: Some(a.projection_cache_bytes) });
        }
        for layered in [true, false] {
            for &j in &selected {
                if remaining == 0 {
                    break;
                }
                let t = &tiers.params[j as usize];
                let width = u64::from(p.params[j as usize].shape[1]);
                for &layer in &t.instances {
                    if remaining < width || layer.is_some() != layered || width == 0 {
                        continue;
                    }
                    let bytes = remaining.min(t.instance_bytes) / width * width;
                    if bytes > 0 {
                        prefixes.insert((j, layer), usize::try_from(bytes).map_err(|_| "projection cache exceeds address space")?);
                        remaining -= bytes;
                        a.projection_cache_bytes += bytes;
                        if layered {
                            a.layered_projection_prefix_bytes += bytes;
                        }
                    }
                }
            }
        }
        Ok(ProjectionPlacement { params: selected, prefixes, layer_bytes: None })
    }

    pub fn allocate(placement: ProjectionPlacement, tile_bytes: u64) -> Result<Self, String> {
        let len = usize::try_from(tile_bytes).map_err(|_| "projection tile exceeds address space")?;
        let tile = ProjectionTile::new(len)?;
        let mut prefixes = BTreeMap::new();
        if let Some(bytes) = placement.layer_bytes {
            let len = usize::try_from(bytes).map_err(|_| "layer cache exceeds address space")?;
            let data = ProjectionTile::new(len)?;
            let cache = LayerCache { data, layer: None, used: 0, entries: BTreeMap::new() };
            return Ok(Self { params: placement.params, tile: Mutex::new(tile), prefixes, layer_cache: Some(Mutex::new(cache)) });
        }
        for (key, bytes) in placement.prefixes {
            prefixes.insert(key, ProjectionTile::new(bytes)?);
        }
        Ok(Self { params: placement.params, tile: Mutex::new(tile), prefixes, layer_cache: None })
    }

    pub fn eligible(p: &TirProgramV1) -> BTreeSet<u16> {
        let mut selected = BTreeSet::new();
        let mut incompatible = BTreeSet::new();
        for block in &p.blocks {
            for node in &block.nodes {
                for (slot, input) in node.inputs.iter().enumerate() {
                    let Ref::Param(j) = input else { continue };
                    let Some(param) = p.params.get(*j as usize) else { continue };
                    if slot == 0
                        && node.prim == Prim::MatMul
                        && param.dtype == DType::I8
                        && let [rows, _] = param.shape.as_slice()
                        && node.out.dtype == DType::I64
                        && node.out.shape == [Dim::Fixed(*rows), Dim::Fixed(1)]
                    {
                        selected.insert(*j);
                    } else {
                        incompatible.insert(*j);
                    }
                }
            }
        }
        selected.retain(|j| !incompatible.contains(j));
        selected
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use misaka_palw_tir::{TirError, TirErrorKind};

    #[test]
    fn layer_slab_reserves_only_the_largest_owner_and_rounds_to_whole_rows() {
        use super::super::TirResidencyPolicyV1;
        use misaka_palw_tir::{builder::ProgramBuilder, program::HISTORY_BOUND_V1_SMALL};

        let mut p = ProgramBuilder::new(8, HISTORY_BOUND_V1_SMALL);
        let w = p.param("projection", DType::I8, &[4, 8], true);
        let x = p.konst(DType::I16, &[8, 1], &[1; 8]);
        let pre = p.block("pre", vec![]).finish(&[]);
        let mut body = p.block("body", vec![]);
        let y = body.matmul(w, x, DType::I64);
        body.commit(y);
        let body = body.finish(&[]);
        let mut post = p.block("post", vec![]);
        let y = post.cast(Ref::Input(0), DType::I32);
        let Ref::Node(logits) = post.commit(y) else { unreachable!() };
        let post = post.finish(&[]);
        let p = p.finish(pre, vec![body; 4], post, logits);
        let tiers = TirTiersV1::of(&p, Default::default());
        for (limit, slab) in [(7, 0), (19, 16), (128, 32)] {
            let mut a = tiers.arithmetic();
            let policy = TirResidencyPolicyV1::LayerCachedBytes { budget_bytes: 4096, cache_bytes: limit };
            let placement = ProjectionStore::placement(&p, &tiers, &mut a, policy).unwrap();
            assert_eq!(a.projection_bytes, 128);
            assert_eq!(a.layered_projection_bytes, 128);
            assert_eq!(a.layered_projection_prefix_bytes, 4 * slab);
            assert_eq!(a.projection_cache_bytes, slab);
            let allocated = ProjectionStore::allocate(placement, a.projection_tile_bytes).unwrap();
            assert_eq!(allocated.layer_cache.unwrap().into_inner().unwrap().data.len() as u64, slab);
        }
    }

    #[test]
    fn layer_cache_indexes_complete_prefixes_and_changes_owner() {
        let mut cache = LayerCache { data: ProjectionTile::new(17).unwrap(), layer: None, used: 0, entries: BTreeMap::new() };
        // A consumer can fail after an earlier tile has already filled the slab.
        let interrupted = cache.visit(
            9,
            Some(1),
            4,
            3,
            6,
            |at, bytes| {
                bytes.fill(at as u8);
                Ok(())
            },
            |bytes, hit| {
                assert!(!hit);
                if bytes[0] == 6 {
                    return Err(TirError::new(TirErrorKind::Operand, "stop"));
                }
                Ok(())
            },
        );
        assert!(interrupted.is_err());
        assert!(cache.entries.is_empty());
        for (layer, param, width, rows, hit) in
            [(1, 9, 3, 4, false), (1, 9, 3, 4, true), (1, 7, 4, 1, false), (1, 7, 4, 1, true), (2, 7, 4, 4, false)]
        {
            let count = cache
                .visit(
                    param,
                    Some(layer),
                    4,
                    width,
                    width * 2,
                    |_, bytes| {
                        assert!(!hit);
                        bytes.fill((layer + param) as u8);
                        Ok(())
                    },
                    |bytes, found| {
                        assert_eq!(found, hit);
                        assert!(bytes.iter().all(|&x| x == (layer + param) as u8));
                        Ok(())
                    },
                )
                .unwrap();
            assert_eq!(count, rows);
        }
    }
}
