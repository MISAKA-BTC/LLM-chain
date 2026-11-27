//! Physical placement of direct dense i8 projection weights. All consumers of
//! a parameter must be able to use complete canonical rows.
use crate::tiers::{TirResidencyArithmeticV1, TirTiersV1};
use misaka_palw_tir::{DType, Dim, Prim, Ref, TirProgramV1};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

#[derive(Default)]
pub(super) struct ProjectionStore {
    pub params: BTreeSet<u16>,
    pub tile: Mutex<Vec<u8>>,
    pub prefixes: BTreeMap<(u16, Option<u16>), Vec<u8>>,
    pub layer_cache: Option<Mutex<LayerCache>>,
}

/// One shared slab. Only complete successful prefix reads enter the index.
pub(super) struct LayerCache {
    data: Vec<u8>,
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
        mut consume: impl FnMut(usize, &mut [u8], bool) -> misaka_palw_tir::TirResult<()>,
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
        for (i, chunk) in self.data[range.clone()].chunks_mut(tile).enumerate() {
            consume(i * tile, chunk, hit)?;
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
}

impl ProjectionStore {
    pub fn placement(
        p: &TirProgramV1,
        tiers: &TirTiersV1,
        a: &mut TirResidencyArithmeticV1,
        budget: u64,
        cache_limit: u64,
    ) -> Result<ProjectionPlacement, String> {
        let selected = Self::eligible(p);
        let mut largest_row = 0;
        let mut largest_tensor = 0;
        for &j in &selected {
            let t = &tiers.params[j as usize];
            let bytes = t.instance_bytes.checked_mul(t.instances.len() as u64).ok_or("projection extent overflow")?;
            a.projection_bytes = a.projection_bytes.checked_add(bytes).ok_or("projection total overflow")?;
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
        let minimum = a.floor_bytes.checked_add(min_tile).ok_or("projection floor overflow")?;
        if budget < minimum {
            return Err(format!(
                "streamed weights require at least {minimum} bytes including {min_tile} staging bytes; provided {budget}"
            ));
        }
        let tile_bytes = largest_tensor.min(budget - a.floor_bytes).min(min_tile.max(4 << 20));
        a.floor_bytes = minimum;
        a.projection_tile_bytes = tile_bytes;
        // Keep the existing routed working set and staging tile. Repeated layer
        // projections have priority over projections used only at readout.
        let mut remaining = cache_limit.min(a.routed_capacity(budget).saturating_sub(a.routed_bytes));
        let mut prefixes = BTreeMap::new();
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
                    }
                }
            }
        }
        Ok(ProjectionPlacement { params: selected, prefixes })
    }

    pub fn allocate(placement: ProjectionPlacement, tile_bytes: u64, layer_cache: Option<u64>) -> Result<Self, String> {
        let mut tile = Vec::new();
        let len = usize::try_from(tile_bytes).map_err(|_| "projection tile exceeds address space")?;
        tile.try_reserve_exact(len).map_err(|_| "cannot allocate projection tile")?;
        tile.resize(len, 0);
        let mut prefixes = BTreeMap::new();
        if let Some(bytes) = layer_cache {
            let len = usize::try_from(bytes).map_err(|_| "layer cache exceeds address space")?;
            let mut data = Vec::new();
            data.try_reserve_exact(len).map_err(|_| "cannot allocate layer projection cache")?;
            data.resize(len, 0);
            let cache = LayerCache { data, layer: None, used: 0, entries: BTreeMap::new() };
            return Ok(Self { params: placement.params, tile: Mutex::new(tile), prefixes, layer_cache: Some(Mutex::new(cache)) });
        }
        for (key, bytes) in placement.prefixes {
            let mut data = Vec::new();
            data.try_reserve_exact(bytes).map_err(|_| "cannot allocate projection cache")?;
            data.resize(bytes, 0);
            prefixes.insert(key, data);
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
    fn layer_cache_indexes_complete_prefixes_and_changes_owner() {
        let mut cache = LayerCache { data: vec![0; 17], layer: None, used: 0, entries: BTreeMap::new() };
        // A consumer can fail after an earlier tile has already filled the slab.
        assert!(
            cache
                .visit(9, Some(1), 4, 3, 6, |at, bytes, hit| {
                    assert!(!hit);
                    if at == 6 {
                        return Err(TirError::new(TirErrorKind::Operand, "stop"));
                    }
                    bytes.fill(99);
                    Ok(())
                })
                .is_err()
        );
        assert!(cache.entries.is_empty());
        for (layer, param, width, rows, hit) in
            [(1, 9, 3, 4, false), (1, 9, 3, 4, true), (1, 7, 4, 1, false), (1, 7, 4, 1, true), (2, 7, 4, 4, false)]
        {
            let count = cache
                .visit(param, Some(layer), 4, width, width * 2, |_, bytes, found| {
                    assert_eq!(found, hit);
                    let expected = (layer + param) as u8;
                    if found {
                        assert!(bytes.iter().all(|&x| x == expected));
                    } else {
                        bytes.fill(expected);
                    }
                    Ok(())
                })
                .unwrap();
            assert_eq!(count, rows);
        }
    }
}
