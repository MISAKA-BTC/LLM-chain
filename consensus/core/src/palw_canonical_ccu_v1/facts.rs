//! Bounded, decomposable facts signed by the producer and both replayers.
use super::{
    CanonicalJobGeometryV1, CanonicalMeterPolicyV1, CanonicalWorkVectorV1, CheckedTirMeterV1, VERSION, digest, invalid, unsupported,
};
use crate::{
    Hash64,
    palw_native_resource_v1::{NativeCoverageV1, NativeHeapV1, NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1},
};
use borsh::{BorshDeserialize, BorshSerialize};
use misaka_palw_tir::{Dim, prim::Prim, program::Ref};
use serde::{Deserialize, Serialize};
use std::io;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
pub enum CanonicalStopV1 {
    Limit,
    Eos,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
pub struct PrefixOriginV1 {
    pub claim: Hash64,
    pub work_key: Hash64,
    pub execution_contract: Hash64,
    pub state_root: Hash64,
    pub through_position: u32,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
pub struct CanonicalRouteFactV1 {
    pub position: u32,
    pub occurrence: u16,
    pub node: u16,
    pub indices: Vec<u32>,
}
impl CanonicalRouteFactV1 {
    pub fn coordinate(&self) -> (u32, u16, u16) {
        (self.position, self.occurrence, self.node)
    }
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/CanonicalCCU/route-fact/v1", self)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
pub struct CanonicalExecutionFactsV1 {
    pub version: u16,
    pub input_tokens: u32,
    pub generated_tokens: u32,
    pub stop: CanonicalStopV1,
    pub last_token: u32,
    pub reused_prefix: Option<PrefixOriginV1>,
    pub routes: Vec<CanonicalRouteFactV1>,
}
impl CanonicalExecutionFactsV1 {
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/CanonicalCCU/execution-facts/v1", self)
    }
    pub fn geometry(&self) -> CanonicalJobGeometryV1 {
        CanonicalJobGeometryV1 { input_tokens: self.input_tokens, generated_tokens: self.generated_tokens }
    }
    pub fn check_bounds(&self, policy: &CanonicalMeterPolicyV1) -> io::Result<()> {
        if self.version != VERSION
            || self.geometry().positions()? > policy.max_positions
            || self.routes.len() > policy.max_route_facts as usize
        {
            return Err(invalid("canonical facts exceed adopted bounds"));
        }
        let count = self
            .routes
            .iter()
            .try_fold(0u64, |a, r| a.checked_add(r.indices.len() as u64))
            .ok_or_else(|| invalid("route fact count overflows"))?;
        if count > u64::from(policy.max_route_values) {
            return Err(invalid("canonical route values exceed adopted bounds"));
        }
        let bytes = borsh::object_length(self).map_err(|_| invalid("canonical facts encoding failed"))?;
        if bytes > policy.max_facts_bytes as usize {
            return Err(invalid("canonical facts exceed adopted byte limit"));
        }
        if self.reused_prefix.is_some() {
            return Err(unsupported("CCU prefix reuse requires an authenticated accepted-origin range"));
        }
        Ok(())
    }
    pub fn check_original_counts(
        &self,
        counts: [u64; 4],
        decoder: &crate::palw_qf1::decoder_spec::RegisteredDecoder,
    ) -> io::Result<()> {
        if counts[0] != u64::from(self.input_tokens)
            || counts[1] != u64::from(self.generated_tokens)
            || self.generated_tokens == 0
            || self.generated_tokens > decoder.spec.max_new_tokens
            || counts[2]
                != u64::from(self.generated_tokens)
                    .checked_mul(u64::from(decoder.spec.width.div_ceil(64)))
                    .ok_or_else(|| invalid("CCU readout count overflows"))?
            || counts[3]
                != u64::from(self.input_tokens)
                    .checked_add(u64::from(self.generated_tokens))
                    .ok_or_else(|| invalid("CCU trace count overflows"))?
            || self.last_token >= decoder.vocab
            || match self.stop {
                CanonicalStopV1::Eos => decoder.spec.eos != Some(self.last_token),
                CanonicalStopV1::Limit => {
                    self.generated_tokens != decoder.spec.max_new_tokens || decoder.spec.eos == Some(self.last_token)
                }
            }
        {
            return Err(invalid("CCU facts differ from Original counts or fixed decoder Stop"));
        }
        Ok(())
    }
    pub fn check_meter(&self, meter: &CheckedTirMeterV1) -> io::Result<CanonicalWorkVectorV1> {
        self.check_bounds(meter.policy())?;
        let end = self.geometry().positions()?;
        let p = meter.program();
        let mut expected = 0u64;
        for (o, (b, _)) in meter.occurrences().iter().enumerate() {
            let first = if o + 1 == meter.occurrences().len() { self.input_tokens - 1 } else { 0 };
            let count = p.blocks[*b as usize]
                .nodes
                .iter()
                .enumerate()
                .filter(|(n, node)| meter.live_node(o, *n) && matches!(node.prim, Prim::TopK { .. }))
                .count() as u64;
            expected = expected
                .checked_add(u64::from(end - first).checked_mul(count).ok_or_else(|| invalid("canonical routing coverage overflows"))?)
                .ok_or_else(|| invalid("routing count overflows"))?;
        }
        if expected != self.routes.len() as u64 {
            return Err(invalid("routing facts do not cover every active canonical TopK"));
        }
        let mut prior = None;
        for fact in &self.routes {
            if prior.is_some_and(|p| p >= fact.coordinate()) {
                return Err(invalid("routing facts are duplicated or noncanonical"));
            }
            prior = Some(fact.coordinate());
            let o = usize::from(fact.occurrence);
            let &(b, _) = meter.occurrences().get(o).ok_or_else(|| invalid("unknown routing occurrence"))?;
            let first = if o + 1 == meter.occurrences().len() { self.input_tokens - 1 } else { 0 };
            if fact.position < first || fact.position >= end || !meter.live_node(o, usize::from(fact.node)) {
                return Err(invalid("routing fact lies outside active logical computation"));
            }
            let block = &p.blocks[b as usize];
            let node = block.nodes.get(usize::from(fact.node)).ok_or_else(|| invalid("unknown route node"))?;
            let Prim::TopK { axis, k } = node.prim else {
                return Err(invalid("routing fact is not a TopK"));
            };
            let h = meter.history_at(o, fact.position).ok_or_else(|| invalid("routing history overflow"))?;
            // Route validation borrows registered dimensions; it never
            // allocates one shape vector for each signed route fact.
            let dim = |d: &Dim| match d {
                Dim::Fixed(v) => *v,
                Dim::H => h,
            };
            let axis = usize::from(axis);
            let extent = match node.inputs[0] {
                Ref::Node(n) => block.nodes[n as usize].out.shape.get(axis).map(dim),
                Ref::CarryIn(n) => block.carry_in[n as usize].shape.get(axis).map(dim),
                Ref::Param(n) => p.params[n as usize].shape.get(axis).copied(),
                Ref::Const(n) => p.consts[n as usize].shape.get(axis).copied(),
                Ref::State(n) => p.states[n as usize].shape.get(axis).copied(),
                Ref::Input(_) => None,
            }
            .ok_or_else(|| invalid("routing axis absent"))?;
            let output = &node.out.shape;
            let product = |a: &[Dim]| {
                a.iter().try_fold(1usize, |n, d| n.checked_mul(dim(d) as usize)).ok_or_else(|| invalid("routing shape overflows"))
            };
            if output.get(axis).map(dim) != Some(k) || fact.indices.len() != product(output)? {
                return Err(invalid("active expert shape or count differs"));
            }
            let inner = product(&output[axis + 1..])?;
            let outer = product(&output[..axis])?;
            for a in 0..outer {
                for i in 0..inner {
                    let mut prior = None;
                    for j in 0..k as usize {
                        let value = fact.indices[(a * k as usize + j) * inner + i];
                        if value >= extent || prior.is_some_and(|p| p >= value) {
                            return Err(invalid("expert indices are duplicate, unsorted or outside model"));
                        }
                        prior = Some(value);
                    }
                }
            }
        }
        meter.work(self.geometry())
    }
}
crate::palw_native_resource_v1::native_enum!(CanonicalStopV1;Limit,Eos);
impl NativeWireScanV1 for CanonicalStopV1 {
    fn scan_native_wire_v1<R: io::Read>(r: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
        r.step()?;
        match r.byte()? {
            0 | 1 => Ok(NativeWireShapeV1::default()),
            _ => Err(invalid("unknown canonical Stop")),
        }
    }
}
crate::palw_native_resource_v1::native_struct!(PrefixOriginV1;claim,work_key,execution_contract,state_root,through_position);
crate::palw_native_resource_v1::wire::wire_struct!(PrefixOriginV1;Hash64,Hash64,Hash64,Hash64,u32);
crate::palw_native_resource_v1::native_struct!(CanonicalRouteFactV1;position,occurrence,node,indices);
crate::palw_native_resource_v1::wire::wire_struct!(CanonicalRouteFactV1;u32,u16,u16,Vec<u32>);
crate::palw_native_resource_v1::native_struct!(CanonicalExecutionFactsV1;version,input_tokens,generated_tokens,stop,last_token,reused_prefix,routes);
crate::palw_native_resource_v1::wire::wire_struct!(CanonicalExecutionFactsV1;u16,u32,u32,CanonicalStopV1,u32,Option<PrefixOriginV1>,Vec<CanonicalRouteFactV1>);
