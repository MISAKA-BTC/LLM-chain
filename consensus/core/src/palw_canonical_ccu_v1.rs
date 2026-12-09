//! RFC-0013 §3/§10: checked structural CCU and immutable model work terms.
//! Native model/Original issuers keep arithmetic and authorization separate.
use crate::{
    Hash64,
    palw_native_resource_v1::{NativeCoverageV1, NativeHeapV1},
};
use borsh::{BorshDeserialize, BorshSerialize};
use serde::{Deserialize, Serialize};
use sha3::{Digest, Sha3_512};
use std::io;
pub mod admission;
pub mod facts;
pub mod original;
pub mod program;
pub use admission::{ModelWorkAdmissionV1, VerifiedModelWorkV1};
pub use facts::{CanonicalExecutionFactsV1, CanonicalRouteFactV1, CanonicalStopV1, PrefixOriginV1};
pub use program::{CanonicalWorkVectorV1, CheckedTirMeterV1};
pub const VERSION: u16 = 1;
pub(crate) fn invalid(s: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
pub(crate) fn unsupported(s: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, s)
}
pub fn digest<T: BorshSerialize>(domain: &[u8], value: &T) -> Hash64 {
    // Hash the canonical encoder stream without allocating a second facts body.
    struct Writer(Sha3_512);
    impl io::Write for Writer {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.update(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> { Ok(()) }
    }
    let mut writer = Writer(Sha3_512::new().chain_update(domain));
    value.serialize(&mut writer).expect("bounded CCU canonical value");
    Hash64::from_bytes(writer.0.finalize().into())
}
/// A common arithmetic table, not a per-model price. Traffic is separate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct CanonicalCostTableV1 {
    pub version: u16,
    pub matmul_mac: u64,
    pub elementwise: u64,
    pub transcendental: u64,
    /// Registered weight dtype width multiplies weight-matmul MACs only.
    pub weight_dtype_priced: bool,
}
impl CanonicalCostTableV1 {
    pub fn validate(&self) -> io::Result<()> {
        if self.version != VERSION || self.matmul_mac == 0 || self.elementwise == 0 || self.transcendental == 0 {
            return Err(invalid("CCU requires an explicit positive common arithmetic table"));
        }
        Ok(())
    }
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/CanonicalCCU/cost-table/v1", self)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
pub struct CanonicalJobGeometryV1 {
    pub input_tokens: u32,
    pub generated_tokens: u32,
}
impl CanonicalJobGeometryV1 {
    pub fn positions(&self) -> io::Result<u32> {
        if self.input_tokens == 0 || self.generated_tokens == 0 {
            return Err(invalid("empty canonical Job"));
        }
        self.input_tokens
            .checked_add(self.generated_tokens)
            .and_then(|n| n.checked_sub(1))
            .ok_or_else(|| invalid("canonical position count overflows"))
    }
}
/// Explicit common deployment inputs; there are no numeric network presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct CanonicalMeterPolicyV1 {
    pub version: u16,
    pub primitive_set: Hash64,
    pub table: CanonicalCostTableV1,
    pub reference: CanonicalJobGeometryV1,
    pub reference_contract: Hash64,
    pub work_unit: u128,
    pub max_program_bytes: u32,
    pub max_logical_nodes: u32,
    pub max_positions: u32,
    pub max_route_facts: u32,
    pub max_route_values: u32,
    pub max_facts_bytes: u32,
    pub max_ccu: u128,
}
impl CanonicalMeterPolicyV1 {
    pub fn validate(&self) -> Result<(), &'static str> {
        self.table.validate().map_err(|_| "unknown CCU cost table")?;
        let positions = self.reference.positions().map_err(|_| "invalid common reference geometry")?;
        if self.version != VERSION
            || [self.primitive_set, self.reference_contract].contains(&Hash64::default())
            || self.work_unit == 0
            || self.max_program_bytes == 0
            || self.max_program_bytes as usize > misaka_palw_tir::program::MAX_PROGRAM_BYTES
            || self.max_logical_nodes == 0
            || self.max_positions == 0
            || positions > self.max_positions
            || self.max_route_facts == 0
            || self.max_route_values == 0
            || self.max_facts_bytes < 128
            || self.max_ccu == 0
        {
            return Err("CCU requires finite common reference, arithmetic and resource terms");
        }
        Ok(())
    }
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/CanonicalCCU/meter/v1", self)
    }
    pub fn reference_job_id(&self) -> Hash64 {
        digest(b"MISAKA/CanonicalCCU/reference-job/v1", &(self.reference_contract, self.reference))
    }
}
/// BFT commits this declaration; Node rederives all its CCU values.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelWorkProfileV1 {
    pub version: u16,
    pub network: Hash64,
    pub model: Hash64,
    pub artifact: Hash64,
    pub tokenizer: Hash64,
    pub descriptor: Hash64,
    pub kernel_contract: Hash64,
    pub graph: Hash64,
    pub meter: Hash64,
    pub reference_job: Hash64,
    pub maximum: CanonicalJobGeometryV1,
    pub w_ref: u128,
    pub w_max: u128,
    pub work_unit: u128,
    pub target_rule: Hash64,
    pub reward_rule: Hash64,
}
impl ModelWorkProfileV1 {
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/CanonicalCCU/model-work-profile/v1", self)
    }
    pub fn validate(&self, policy: &CanonicalMeterPolicyV1) -> io::Result<()> {
        policy.validate().map_err(invalid)?;
        if self.version != VERSION
            || [self.network, self.model, self.artifact, self.tokenizer, self.descriptor, self.kernel_contract, self.graph]
                .contains(&Hash64::default())
            || self.meter != policy.id()
            || self.reference_job != policy.reference_job_id()
            || self.work_unit != policy.work_unit
            || self.w_ref == 0
            || self.w_ref > self.w_max
            || self.w_max > policy.max_ccu
            || self.maximum.positions()? > policy.max_positions
            || self.maximum.input_tokens < policy.reference.input_tokens
            || self.maximum.generated_tokens < policy.reference.generated_tokens
            || self.target_rule != crate::palw_minimal_economics_v1::target_rule_id()
            || self.reward_rule != crate::palw_minimal_economics_v1::reward_rule_id()
        {
            return Err(invalid("model work profile differs from common meter or Job envelope"));
        }
        Ok(())
    }
    pub fn check_program(&self, policy: &CanonicalMeterPolicyV1, program: &[u8]) -> io::Result<CheckedTirMeterV1> {
        self.validate(policy)?;
        if crate::palw_tir_artifact_v1::palw_tir_graph_ir_root_v1(program) != self.graph {
            return Err(invalid("CCU graph differs from authenticated model"));
        }
        let meter = CheckedTirMeterV1::compile(program, *policy)?;
        if meter.work(policy.reference)?.ccu()? != self.w_ref || meter.work(self.maximum)?.ccu()? != self.w_max {
            return Err(invalid("declared model CCU differs from checked common-meter derivation"));
        }
        Ok(meter)
    }
    pub fn check_economics(&self, e: &crate::palw_minimal_economics_v1::FrozenJobEconomicsV1) -> io::Result<()> {
        e.validate().map_err(invalid)?;
        if e.network != self.network
            || e.model != self.model
            || e.model_work_profile != self.id()
            || e.meter != self.meter
            || e.descriptor != self.descriptor
            || e.w_ref != self.w_ref
            || e.w_max != self.w_max
            || e.work_unit != self.work_unit
        {
            return Err(invalid("pre-EXEC economics differs from admitted model work profile"));
        }
        Ok(())
    }
}
/// Exact native Original scope; block identity is bound after inclusion.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
pub struct CanonicalJobSourceV1 {
    pub network: Hash64,
    pub profile: Hash64,
    pub registration_id: Hash64,
    pub claim: Hash64,
    pub work_key: Hash64,
    pub original_block: Hash64,
    pub execution_contract: Hash64,
    pub model: Hash64,
    pub four_roots: [Hash64; 4],
}
impl CanonicalJobSourceV1 {
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/CanonicalCCU/accepted-Original-scope/v1", self)
    }
    pub fn validate(&self) -> io::Result<()> {
        if [
            self.network,
            self.profile,
            self.registration_id,
            self.claim,
            self.work_key,
            self.original_block,
            self.execution_contract,
            self.model,
        ]
        .contains(&Hash64::default())
            || self.four_roots.contains(&Hash64::default())
        {
            return Err(invalid("CCU source lacks exact native Original scope"));
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
pub struct WorkAccountingBindingV1 {
    pub model_version: Hash64,
    pub meter: Hash64,
    pub work_profile: Hash64,
    pub facts: Hash64,
    pub ccu: u128,
    pub job_max: u128,
}
/// Sealed native-source/arithmetic result, not a proof of the LLM calculation.
#[derive(Clone, Debug)]
pub struct VerifiedCanonicalJobWorkV1 {
    source: CanonicalJobSourceV1,
    binding: WorkAccountingBindingV1,
}
impl VerifiedCanonicalJobWorkV1 {
    pub fn binding(&self) -> WorkAccountingBindingV1 {
        self.binding
    }
    pub fn source_scope(&self) -> Hash64 {
        self.source.id()
    }
    pub fn source(&self) -> &CanonicalJobSourceV1 {
        &self.source
    }
}
crate::palw_native_resource_v1::native_struct!(CanonicalCostTableV1;version,matmul_mac,elementwise,transcendental,weight_dtype_priced);
crate::palw_native_resource_v1::wire::wire_struct!(CanonicalCostTableV1;u16,u64,u64,u64,bool);
crate::palw_native_resource_v1::native_struct!(CanonicalJobGeometryV1;input_tokens,generated_tokens);
crate::palw_native_resource_v1::wire::wire_struct!(CanonicalJobGeometryV1;u32,u32);
crate::palw_native_resource_v1::native_struct!(CanonicalMeterPolicyV1;version,primitive_set,table,reference,reference_contract,work_unit,max_program_bytes,max_logical_nodes,max_positions,max_route_facts,max_route_values,max_facts_bytes,max_ccu);
crate::palw_native_resource_v1::wire::wire_struct!(CanonicalMeterPolicyV1;u16,Hash64,CanonicalCostTableV1,CanonicalJobGeometryV1,Hash64,u128,u32,u32,u32,u32,u32,u32,u128);
crate::palw_native_resource_v1::native_struct!(ModelWorkProfileV1;version,network,model,artifact,tokenizer,descriptor,kernel_contract,graph,meter,reference_job,maximum,w_ref,w_max,work_unit,target_rule,reward_rule);
crate::palw_native_resource_v1::wire::wire_struct!(ModelWorkProfileV1;u16,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,CanonicalJobGeometryV1,u128,u128,u128,Hash64,Hash64);
crate::palw_native_resource_v1::native_struct!(CanonicalJobSourceV1;network,profile,registration_id,claim,work_key,original_block,execution_contract,model,four_roots);
crate::palw_native_resource_v1::wire::wire_struct!(CanonicalJobSourceV1;Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,[Hash64;4]);
crate::palw_native_resource_v1::native_struct!(WorkAccountingBindingV1;model_version,meter,work_profile,facts,ccu,job_max);
crate::palw_native_resource_v1::wire::wire_struct!(WorkAccountingBindingV1;Hash64,Hash64,Hash64,Hash64,u128,u128);
crate::palw_native_resource_v1::native_struct!(VerifiedCanonicalJobWorkV1;source,binding);

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) fn test_work() -> (CanonicalJobSourceV1, VerifiedCanonicalJobWorkV1) {
    tests::test_work()
}

#[cfg(test)]
pub(crate) fn test_model() -> (ModelWorkProfileV1, CanonicalMeterPolicyV1, Vec<u8>) {
    tests::model_fixture()
}
