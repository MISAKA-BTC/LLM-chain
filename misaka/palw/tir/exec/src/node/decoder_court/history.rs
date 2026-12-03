//! Demand-driven verification of a committed layer vector, including historical KV rows.
//! Coordinates come from the scheduled TIR graph.
use super::{CourtModel, prepare_parameters};
use crate::node::decoder_work::greedy::DecisionLogits;
pub use kaspa_consensus_core::palw_qf1::hex64_history::{LoadTile, Request, check};
use kaspa_consensus_core::palw_qf1::hex64_history::evaluate;
use misaka_palw_tir::validate::validate;

/// Committed fixed vectors whose local dependency graph reads an appended history.
pub fn targets(program: &[u8], spec: &[u8; 64], layer: u16) -> Result<Vec<(u16, u32)>, String> {
    use misaka_palw_tir::{Dim, Prim, Ref};
    let p = DecisionLogits::program(spec, program)?;
    validate(&p).map_err(|e| e.to_string())?;
    let block = *p.schedule.layers.get(usize::from(layer)).ok_or("unknown decoder layer")?;
    let mut historical = Vec::new();
    let mut targets = Vec::new();
    for (i, n) in p.blocks[block as usize].nodes.iter().enumerate() {
        let reads = matches!(n.prim, Prim::HistAppend { .. })
            || n.inputs.iter().any(|r| matches!(r, Ref::Node(id) if historical[*id as usize]));
        if reads
            && n.commit
            && n.out.dtype.committable()
            && let [Dim::Fixed(width)] = n.out.shape.as_slice()
        {
            targets.push((i as u16, *width));
        }
        historical.push(reads && !n.commit);
    }
    Ok(targets)
}

/// Enumerate committed layer tensors with fixed extents in canonical row-major order.
/// Preparation checks the separate parameter, evaluation and opening budgets for the requested lane.
pub fn tensor_targets(program: &[u8], spec: &[u8; 64], layer: u16) -> Result<Vec<(u16, Vec<u32>)>, String> {
    tensor_targets_at(program, spec, layer, None)
}

/// Resolve history-dependent extents at the position of the disputed tile.
pub fn tensor_targets_at(program: &[u8], spec: &[u8; 64], layer: u16, position: Option<u32>) -> Result<Vec<(u16, Vec<u32>)>, String> {
    let p = DecisionLogits::program(spec, program)?;
    let info = validate(&p).map_err(|e| e.to_string())?;
    let block = *p.schedule.layers.get(usize::from(layer)).ok_or("unknown decoder layer")?;
    if position.is_some_and(|pos| pos >= p.history_bound) {
        return Err("position outside decoder history bound".into());
    }
    let height = position.and_then(|pos| misaka_palw_tir::demand::history_length_v1(&info, block, pos));
    Ok(p.blocks[block as usize]
        .nodes
        .iter()
        .enumerate()
        .filter_map(|(i, n)| {
            if !n.commit || !n.out.dtype.committable() {
                return None;
            }
            let shape = n
                .out
                .shape
                .iter()
                .map(|d| match d {
                    misaka_palw_tir::Dim::Fixed(n) => Some(*n),
                    misaka_palw_tir::Dim::H => height.map(|h| h as u32),
                })
                .collect::<Option<Vec<_>>>()?;
            shape.iter().try_fold(1u32, |prod, n| prod.checked_mul(*n))?;
            Some((i as u16, shape))
        })
        .collect())
}

/// Preview the access path with zero-valued leaves. Data-dependent paths may request different tiles
/// during preparation. Only preparation and checking consume authenticated values.
pub fn preview(program: &[u8], q: &Request) -> Result<Vec<(u32, u32)>, String> {
    let p = DecisionLogits::program(&q.spec, program)?;
    Ok(evaluate(&p, q, &mut |_, _, _| Ok(0), None)?.coords)
}

/// Return a structural contradiction only after authenticating the program and the original tile.
pub fn check_geometry(program: &[u8], q: &Request, evidence: &[u8]) -> Result<Option<String>, String> {
    let p = DecisionLogits::program(&q.spec, program)?;
    let info = validate(&p).map_err(|e| e.to_string())?;
    p.schedule.layers.get(usize::from(q.layer)).ok_or("unknown decoder layer")?;
    let target = DecisionLogits::for_node(&q.spec, q.position, &p, &info, usize::from(q.layer) + 1, q.node)?;
    target.check_geometry(&q.attempt, &q.ticket, q.lane, evidence)
}

pub fn prepare(
    model: &impl CourtModel,
    limit: u32,
    eos: Option<u32>,
    frame: &[u8],
    q: &Request,
    load: &mut LoadTile<'_>,
) -> Result<Vec<u8>, String> {
    prepare_parameters(model, limit, eos, frame, Some(&q.spec), b"PALWHIS1", |p, read| evaluate(p, q, read, Some(load)).map(|_| ()))
}

/// Serialize the same authenticated access sequence consumed by the Node.
pub fn filing(params: &[u8], q: &Request, load: &mut LoadTile<'_>) -> Result<Option<Vec<u8>>, String> {
    use kaspa_consensus_core::palw_qf1::hex64_history::MAX_FILING_BYTES;
    let mut wire = b"PALWHCW1".to_vec();
    wire.extend(q.position.to_le_bytes());
    wire.extend(q.layer.to_le_bytes());
    wire.extend(q.node.to_le_bytes());
    wire.extend(q.lane.to_le_bytes());
    let mut append = |field: &[u8]| -> Result<(), String> {
        if field.len().checked_add(wire.len() + 4).is_none_or(|n| n > MAX_FILING_BYTES) {
            return Err("HEX64 history filing exceeds carrier limit".into());
        }
        super::field(&mut wire, field)
    };
    append(params)?;
    let (expected, claimed) = check(params, q, &mut |pos, tile| {
        let bytes = load(pos, tile)?;
        append(&bytes)?;
        Ok(bytes)
    })?;
    Ok((expected != claimed).then_some(wire))
}

#[cfg(test)]
mod tests {
    use super::*;
    use misaka_palw_tir::TirProgramV1;

    #[test]
    fn history_shaped_lane_follows_the_window_at_the_disputed_position() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../../../../../../consensus-vectors/tir-v1/programs/hist-window.json")).unwrap();
        let hex = fixture["program_borsh_hex"].as_str().unwrap();
        let bytes: Vec<_> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect();
        let mut program = TirProgramV1::decode_canonical(&bytes).unwrap();
        let block = &mut program.blocks[program.schedule.layers[0] as usize];
        let node = block.nodes.iter().position(|n| n.out.has_h() && matches!(n.prim, misaka_palw_tir::Prim::Iota { .. })).unwrap();
        block.nodes[node].commit = true;
        // The committed Iota has shape [H, 1] and row values 1, 2, 3 for a window of three.
        for (position, height) in [(0, 1), (1, 2), (2, 3), (19, 3)] {
            let mut q =
                Request { spec: [0; 64], attempt: [0; 32], ticket: [0; 32], position, layer: 0, node: node as u16, lane: height - 1 };
            let result = evaluate(&program, &q, &mut |_, _, _| Err("unexpected parameter".into()), None).unwrap();
            assert_eq!(result.computed, i128::from(height));
            assert_eq!(result.coords, [(position, result.output.index(q.lane).unwrap())]);
            q.lane = height;
            assert!(evaluate(&program, &q, &mut |_, _, _| Ok(0), None).is_err());
        }
    }
}
