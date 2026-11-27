//! Read one decoder decision's final layer carry from the same step that supplies the logits.
use crate::{NoSink, NodeValue, StepSink, TirExecutor, TirPlan};
use misaka_palw_tir::{DType, Dim, TirError, TirErrorKind, TirResult};

/// Local decoder profile: carry zero after the final layer, in lane order as signed i32 LE.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecoderReadout {
    pub block: u8,
    pub layer: u16,
    pub node: u16,
    pub slot: u32,
    pub width: u32,
}

impl DecoderReadout {
    pub fn resolve(plan: &TirPlan) -> TirResult<Self> {
        let unsupported =
            || TirError::new(TirErrorKind::Operand, "readout requires a committed final layer carry of shape i32[width]");
        let occ = plan.program.schedule.layers.len();
        let &(block, Some(layer)) = plan.occurrences.get(occ).ok_or_else(unsupported)? else {
            return Err(unsupported());
        };
        let bp = &plan.blocks[usize::from(block)];
        let &node = bp.carry_out.first().ok_or_else(unsupported)?;
        let src = &bp.nodes[usize::from(node)];
        let [Dim::Fixed(width)] = src.out.shape.as_slice() else {
            return Err(unsupported());
        };
        if !src.commit || src.out.dtype != DType::I32 || *width == 0 {
            return Err(unsupported());
        }
        Ok(Self { block, layer, node, slot: plan.slot_bases[occ] + u32::from(node), width: *width })
    }

    /// A failed step leaves no observable row. The caller can reuse the buffer for every decision.
    pub fn step(&self, exec: &mut TirExecutor<'_>, token: u32, bytes: &mut Vec<u8>) -> TirResult<()> {
        self.step_with_trace(exec, token, bytes, &mut NoSink)
    }

    /// Observe the trace and Readout of a single execution. Both observers'
    /// observations are provisional until the position succeeds.
    pub fn step_with_trace(
        &self,
        exec: &mut TirExecutor<'_>,
        token: u32,
        bytes: &mut Vec<u8>,
        trace: &mut dyn StepSink,
    ) -> TirResult<()> {
        bytes.clear();
        if *self != Self::resolve(exec.plan())? {
            return Err(TirError::new(TirErrorKind::Operand, "readout producer differs from executor plan"));
        }
        let result = exec.step(token, &mut Capture { source: self, bytes, trace });
        if let Err(error) = result {
            bytes.clear();
            return Err(error);
        }
        Ok(())
    }
}

struct Capture<'a> {
    source: &'a DecoderReadout,
    bytes: &'a mut Vec<u8>,
    trace: &'a mut dyn StepSink,
}

impl StepSink for Capture<'_> {
    fn every_node(&self) -> bool {
        self.trace.every_node()
    }

    fn check_execution(&self) -> TirResult<()> {
        self.trace.check_execution()
    }

    fn finish_position(&mut self) -> TirResult<()> {
        if self.bytes.is_empty() {
            return Err(TirError::new(TirErrorKind::Operand, "readout producer missing from decision step"));
        }
        self.trace.finish_position()
    }

    fn node(&mut self, _: &NodeValue<'_>) {}
    fn try_node(&mut self, v: &NodeValue<'_>) -> TirResult<()> {
        let src = self.source;
        self.trace.try_node(v)?;
        if v.slot != src.slot {
            return Ok(());
        }
        if !self.bytes.is_empty()
            || !v.commit
            || v.block != src.block
            || v.layer != Some(src.layer)
            || v.node != src.node
            || v.dtype != DType::I32
            || v.shape != [src.width as usize]
            || v.data.len() != src.width as usize
        {
            return Err(TirError::new(TirErrorKind::Operand, "readout producer does not match resolved graph"));
        }
        for i in 0..v.data.len() {
            let n = i32::try_from(v.data.get(i)).map_err(|_| TirError::new(TirErrorKind::Overflow, "readout lane exceeds i32"))?;
            self.bytes.extend_from_slice(&n.to_le_bytes());
        }
        Ok(())
    }
}
