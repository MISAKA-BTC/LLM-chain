//! Collect one bounded prefill batch in canonical per-position order.
//! Each position sees the registered occurrences in order even when other
//! positions run between them. Only a successful batch reaches the trace.
use super::*;

fn position_bytes(space: &PalwTirStepSpaceV1, pos: u32) -> Result<usize, String> {
    let mut total = 0u128;
    for &(block, _) in space.occurrences().iter().take(space.occurrences().len() - 1) {
        let h = space.info.blocks[block as usize].window.unwrap_or(1).min(pos + 1);
        for node in space.program.blocks[block as usize].nodes.iter().filter(|n| n.commit) {
            let n = u128::from(node.out.elements_at(u64::from(h)));
            total += n * node.out.dtype.width() as u128 + n.div_ceil(64) * TILE_HEADER_BYTES as u128;
        }
    }
    usize::try_from(total).map_err(|_| "prefill position trace exceeds address space".into())
}

pub(crate) fn record_quote(space: &PalwTirStepSpaceV1, prompt: u32, batch: usize) -> Result<u64, String> {
    if batch <= 1 || prompt <= 2 {
        return Ok(0);
    }
    let row = position_bytes(space, prompt - 2)?;
    row.checked_add(size_of::<Position>())
        .and_then(|n| n.checked_mul(batch))
        .and_then(|n| u64::try_from(n).ok())
        .ok_or_else(|| "prefill batch trace reservation overflow".into())
}

fn tile_bytes(v: &NodeValue<'_>, start: usize) -> usize {
    TILE_HEADER_BYTES + (v.data.len() - start).min(64) * v.dtype.width()
}

pub(super) fn append_tile(bytes: &mut Vec<u8>, pos: u32, post: u8, v: &NodeValue<'_>, start: usize) -> Result<(), &'static str> {
    let stage = if v.layer.is_some() {
        1
    } else if v.block == post {
        2
    } else {
        0
    };
    let lanes = (v.data.len() - start).min(64);
    bytes.push(1);
    bytes.extend_from_slice(&((tile_bytes(v, start) - 5) as u32).to_le_bytes());
    bytes.extend_from_slice(&pos.to_le_bytes());
    bytes.push(stage);
    bytes.extend_from_slice(&v.layer.unwrap_or(u16::MAX).to_le_bytes());
    bytes.extend_from_slice(&u32::from(v.node).to_le_bytes());
    bytes.extend_from_slice(&u32::try_from(start).map_err(|_| "QF1 tile index")?.to_le_bytes());
    bytes.extend_from_slice(&(lanes as u16).to_le_bytes());
    bytes.push(v.dtype.tag());
    for i in start..start + lanes {
        let value = v.data.get(i);
        if !v.dtype.contains(value) || (v.dtype == DType::I16 && value == i128::from(i16::MIN)) {
            return Err("QF1 committed lane outside declared type");
        }
        v.dtype.encode_le(value, bytes);
    }
    Ok(())
}

struct Position {
    bytes: Vec<u8>,
    expected: usize,
}

pub(in crate::node::qf1) struct PrefillRecords {
    first: u32,
    post: u8,
    positions: Vec<Position>,
}
impl PrefillRecords {
    pub(in crate::node::qf1) fn new(space: &PalwTirStepSpaceV1, first: u32, count: usize) -> Result<Self, String> {
        let mut positions = Vec::new();
        positions.try_reserve_exact(count).map_err(|e| e.to_string())?;
        for i in 0..count {
            let expected = position_bytes(space, first + i as u32)?;
            let mut bytes = Vec::new();
            bytes.try_reserve_exact(expected).map_err(|e| e.to_string())?;
            positions.push(Position { bytes, expected });
        }
        Ok(Self { first, post: space.program.schedule.post, positions })
    }
    pub(in crate::node::qf1) fn observe(
        &mut self,
        pos: u32,
        v: &NodeValue<'_>,
        control: &super::super::RunControl,
    ) -> Result<(), &'static str> {
        let row = pos.checked_sub(self.first).and_then(|i| self.positions.get_mut(i as usize)).ok_or("prefill trace position")?;
        if !v.commit || !v.dtype.committable() {
            return Err("QF1 invalid commit type");
        }
        for start in (0..v.data.len()).step_by(64) {
            if start % (64 * 1024) == 0 {
                control.check()?;
            }
            if tile_bytes(v, start) > row.expected - row.bytes.len() {
                return Err("prefill trace exceeds position quote");
            }
            append_tile(&mut row.bytes, pos, self.post, v, start)?;
        }
        Ok(())
    }
    pub(in crate::node::qf1) fn publish(self, trace: &mut Trace) -> Result<(), String> {
        for position in self.positions {
            if position.bytes.len() != position.expected {
                return Err("incomplete QF1 prefill position trace".into());
            }
            let mut rest = position.bytes.as_slice();
            while !rest.is_empty() {
                let len = u32::from_le_bytes(rest.get(1..5).ok_or("short prefill record")?.try_into().unwrap()) as usize;
                let (record, tail) = rest.split_at_checked(5 + len).ok_or("incomplete prefill record")?;
                trace.record.clear();
                trace.record.extend_from_slice(record);
                trace.push()?;
                trace.tiles += 1;
                rest = tail;
            }
        }
        Ok(())
    }
}
