//! Read one decoder decision's final layer carry from the same step that supplies the logits.
#[cfg(feature = "node")]
pub use crate::exec::kv_spill::decoder_checkpoint_state_bytes;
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
        let plan = exec.plan();
        self.capture(plan, bytes, trace, |sink| exec.step(token, sink))
    }

    fn capture(
        &self,
        plan: &TirPlan,
        bytes: &mut Vec<u8>,
        trace: &mut dyn StepSink,
        step: impl FnOnce(&mut dyn StepSink) -> TirResult<()>,
    ) -> TirResult<()> {
        bytes.clear();
        if *self != Self::resolve(plan)? {
            return Err(TirError::new(TirErrorKind::Operand, "readout producer differs from executor plan"));
        }
        let result = step(&mut Capture { source: self, bytes, trace });
        if let Err(error) = result {
            bytes.clear();
            return Err(error);
        }
        Ok(())
    }
}

/// A decoder job owns both the executor and its private KV file, so a pager cannot be applied to another job.
pub struct DecoderSession<'a> {
    exec: TirExecutor<'a>,
    #[cfg(feature = "node")]
    spill: Option<(crate::exec::kv_spill::KvSpill, u32)>,
}

impl<'a> DecoderSession<'a> {
    pub fn new(exec: TirExecutor<'a>) -> Self {
        Self {
            exec,
            #[cfg(feature = "node")]
            spill: None,
        }
    }
    pub fn plan(&self) -> &TirPlan {
        self.exec.plan()
    }
    pub fn pos(&self) -> u32 {
        self.exec.pos()
    }
    pub fn logits(&self) -> (&[usize], crate::Slice<'_>) {
        self.exec.logits()
    }
    #[cfg(feature = "node")]
    pub fn with_file_kv(mut self, positions: u32, host: u64, disk: u64, check: &dyn Fn() -> TirResult<()>) -> TirResult<Self> {
        if self.spill.is_some() {
            return Err(TirError::new(TirErrorKind::Operand, "decoder already owns file KV"));
        }
        let pager = crate::exec::kv_spill::KvSpill::open(&mut self.exec, positions, host, disk, check)?;
        self.spill = Some((pager, positions));
        Ok(self)
    }
    #[cfg(feature = "node")]
    pub fn kv_usage(&self) -> Option<crate::exec::kv_spill::KvSpillUsage> {
        self.spill.as_ref().map(|(p, _)| p.usage)
    }

    /// Bytes written by write_prefill_state for the currently live fixed state and history rows.
    #[cfg(feature = "node")]
    pub fn prefill_state_bytes(&self) -> TirResult<u128> {
        let (pager, _) = self.spill.as_ref().ok_or_else(|| TirError::new(TirErrorKind::Operand, "checkpoint requires file KV"))?;
        Ok(pager.checkpoint_bytes(&self.exec))
    }

    /// Serialize the live windows and fixed state on this host, in plan order.
    /// Logits are transient. Resume by executing the next input token.
    #[cfg(feature = "node")]
    pub fn write_prefill_state(&mut self, out: &mut dyn std::io::Write, check: &dyn Fn() -> TirResult<()>) -> TirResult<()> {
        let (pager, _) = self.spill.as_mut().ok_or_else(|| TirError::new(TirErrorKind::Operand, "checkpoint requires file KV"))?;
        pager.checkpoint(&mut self.exec, out, check)
    }

    /// Consume the fresh session so partial state cannot escape a failed restore.
    #[cfg(feature = "node")]
    pub fn restore_prefill_state(
        mut self,
        pos: u32,
        input: &mut dyn std::io::Read,
        check: &dyn Fn() -> TirResult<()>,
    ) -> TirResult<Self> {
        let (pager, limit) = self.spill.as_mut().ok_or_else(|| TirError::new(TirErrorKind::Operand, "restore requires file KV"))?;
        if pos > *limit {
            return Err(TirError::new(TirErrorKind::Position, "restored position outside reserved KV"));
        }
        pager.restore(&mut self.exec, pos, input, check)?;
        Ok(self)
    }

    pub fn step(&mut self, token: u32, sink: &mut dyn StepSink) -> TirResult<()> {
        #[cfg(feature = "node")]
        if let Some((pager, positions)) = &mut self.spill {
            if self.exec.pos() >= *positions {
                return Err(TirError::new(TirErrorKind::Position, "decoder position outside reserved KV"));
            }
            return pager.step(&mut self.exec, token, sink, true);
        }
        self.exec.step(token, sink)
    }
    pub fn step_with_readout(
        &mut self,
        source: &DecoderReadout,
        token: u32,
        bytes: &mut Vec<u8>,
        sink: &mut dyn StepSink,
    ) -> TirResult<()> {
        let plan = self.exec.plan();
        source.capture(plan, bytes, sink, |trace| self.step(token, trace))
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
