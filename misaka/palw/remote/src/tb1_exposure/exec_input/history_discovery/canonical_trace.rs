//! Observe actual live TopK indices during the same full numerical replay.
//! Commitment traces still receive only committed nodes, preserving their bytes.
use super::*;
use kaspa_consensus_core::palw_canonical_ccu_v1::{CanonicalRouteFactV1, CheckedTirMeterV1};
use misaka_palw_tir::{TirError, TirErrorKind, TirResult, prim::Prim};
use misaka_palw_tir_exec::{NodeValue, StepSink, TirPlan};

struct Observed<'a> {
    trace: &'a mut DecoderPositionTrace,
    plan: &'a TirPlan,
    meter: &'a CheckedTirMeterV1,
    position: u32,
    input_tokens: usize,
    routes: &'a mut Vec<CanonicalRouteFactV1>,
    values: &'a mut u64,
}
fn malformed(s: &'static str) -> TirError {
    TirError::new(TirErrorKind::Operand, s)
}
impl StepSink for Observed<'_> {
    fn every_node(&self) -> bool {
        true
    }
    fn node(&mut self, _: &NodeValue<'_>) {}
    fn try_node(&mut self, value: &NodeValue<'_>) -> TirResult<()> {
        if value.commit {
            self.trace.try_node(value)?;
        }
        let occurrence = self
            .plan
            .slot_bases
            .partition_point(|s| *s <= value.slot)
            .checked_sub(1)
            .ok_or_else(|| malformed("canonical route has no logical occurrence"))?;
        if self.plan.occurrences.get(occurrence) != Some(&(value.block, value.layer))
            || self.plan.slot_bases[occurrence].checked_add(u32::from(value.node)) != Some(value.slot)
        {
            return Err(malformed("canonical route changes logical execution coordinates"));
        }
        if !self.meter.live_node(occurrence, value.node as usize)
            || (occurrence + 1 == self.plan.occurrences.len() && self.position as usize + 1 < self.input_tokens)
        {
            return Ok(());
        }
        if !matches!(self.plan.program.blocks[value.block as usize].nodes[value.node as usize].prim, Prim::TopK { .. }) {
            return Ok(());
        }
        let policy = self.meter.policy();
        let count =
            self.values.checked_add(value.data.len() as u64).ok_or_else(|| malformed("canonical route value count overflow"))?;
        if self.routes.len() >= policy.max_route_facts as usize || count > u64::from(policy.max_route_values) {
            return Err(malformed("actual canonical routes exceed the original signed meter capacity"));
        }
        let mut indices = Vec::new();
        indices.try_reserve_exact(value.data.len()).map_err(|_| malformed("canonical route allocation unavailable"))?;
        for i in 0..value.data.len() {
            indices.push(u32::try_from(value.data.get(i)).map_err(|_| malformed("actual TopK index is outside canonical u32"))?);
        }
        let fact = CanonicalRouteFactV1 {
            position: self.position,
            occurrence: u16::try_from(occurrence).map_err(|_| malformed("canonical occurrence outside u16"))?,
            node: value.node,
            indices,
        };
        if self.routes.last().is_some_and(|old| old.coordinate() >= fact.coordinate()) {
            return Err(malformed("actual routing observations are duplicated or unordered"));
        }
        *self.values = count;
        self.routes.push(fact);
        Ok(())
    }
    fn check_execution(&self) -> TirResult<()> {
        self.trace.check_execution()
    }
    fn finish_position(&mut self) -> TirResult<()> {
        self.trace.finish_position()
    }
}
pub(super) fn step(
    artifact: &TirArtifactV1,
    exec: &mut TirExecutor<'_>,
    readout: &DecoderReadout,
    input_tokens: usize,
    token: u32,
    row: &mut Vec<u8>,
    trace: &mut DecoderPositionTrace,
    meter: &CheckedTirMeterV1,
    routes: &mut Vec<CanonicalRouteFactV1>,
    values: &mut u64,
) -> io::Result<()> {
    let position = exec.pos();
    let reading = position as usize + 1 >= input_tokens;
    if reading {
        trace.observe_readout(readout.slot);
    }
    let mut observed = Observed { trace, plan: artifact.plan(), meter, position, input_tokens, routes, values };
    if reading {
        readout.step_with_trace(exec, token, row, &mut observed).map_err(invalid)?;
    } else {
        exec.step(token, &mut observed).map_err(invalid)?;
    }
    artifact.check_weights_unmodified().map_err(invalid)
}
