//! Physical placement of direct dense i8 projection weights. All consumers of
//! a parameter must be able to use complete canonical rows.
use crate::tiers::{TirResidencyArithmeticV1, TirTiersV1};
use misaka_palw_tir::{DType, Dim, Prim, Ref, TirProgramV1};
use std::{collections::BTreeSet, sync::Mutex};

#[derive(Default)]
pub(super) struct ProjectionStore {
    pub params: BTreeSet<u16>,
    pub tile: Mutex<Vec<u8>>,
}

impl ProjectionStore {
    pub fn placement(
        p: &TirProgramV1,
        tiers: &TirTiersV1,
        a: &mut TirResidencyArithmeticV1,
        budget: u64,
    ) -> Result<BTreeSet<u16>, String> {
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
        Ok(selected)
    }

    pub fn allocate(selected: BTreeSet<u16>, tile_bytes: u64) -> Result<Self, String> {
        let mut tile = Vec::new();
        let len = usize::try_from(tile_bytes).map_err(|_| "projection tile exceeds address space")?;
        tile.try_reserve_exact(len).map_err(|_| "cannot allocate projection tile")?;
        tile.resize(len, 0);
        Ok(Self { params: selected, tile: Mutex::new(tile) })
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
