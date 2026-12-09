//! Funded public material probes for a minimal-review Original.
//! A manifest or a provider signature is not proof of availability. Native
//! request and authenticated response receipts are required by the state owner.
use crate::{Hash64, palw_native_resource_v1::{NativeCoverageV1, NativeHeapV1}};
use crate::palw_minimal_review_v1::{digest, invalid};
use crate::palw_tb1::winner_capacity::ServiceVector;
use borsh::{BorshDeserialize, BorshSerialize};
use std::io;

pub const VERSION: u16 = 1;
pub const MANIFEST_TAG: &[u8;8] = b"MNSUPM01";
pub const REQUEST_TAG: &[u8;8] = b"MNSUPQ01";
pub const ANSWER_TAG: &[u8;8] = b"MNSUPA01";
pub const PROVIDER_DOMAIN: &[u8] = b"MISAKA/PALW/MinimalGC2/public-provider-consent/v1";
pub const OWNER_DOMAIN: &[u8] = b"MISAKA/PALW/MinimalGC2/public-provider-bond-owner/v1";

/// Every quantity is explicitly selected by a prospective profile. No public
/// preset or elapsed-DAA conversion supplies one of these terms.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MinimalPublicSupplyPolicyV1 {
    pub version:u16,
    pub clock_policy:Hash64,
    pub probes_per_tree:[u16;4],
    pub artifact_probe_count:u16,
    pub max_probe_rounds:u16,
    pub probe_response_ms:u64,
    pub public_response_ms:u64,
    pub max_manifest_bytes:u32,
    pub max_endpoint_bytes:u16,
    pub max_endpoints:u16,
    pub max_answer_bytes:u32,
    pub max_pending_requests:u16,
    pub max_requests_per_claim:u32,
    pub provider_liability_sompi:u64,
    pub provider_fee_budget_sompi:u64,
    pub request_fee_cap_sompi:u64,
    pub reply_fee_cap_sompi:u64,
    pub protected_per_turn:ServiceVector,
    pub protected_retained_bytes:u64,
}
impl MinimalPublicSupplyPolicyV1 {
    pub fn id(&self)->Hash64{digest(b"MISAKA/PALW/MinimalGC2/public-supply-policy/v1",self)}
    pub fn probe_count(&self)->Result<u32,&'static str>{
        self.probes_per_tree.into_iter().chain([self.artifact_probe_count])
            .try_fold(0u32,|n,k|n.checked_add(u32::from(k))).ok_or("public probe count overflow")
    }
    pub fn validate(&self)->Result<(),&'static str>{
        if self.version!=VERSION || self.clock_policy==Hash64::default()
            || self.probes_per_tree.contains(&0) || self.artifact_probe_count==0
            || self.max_probe_rounds==0 || self.max_endpoints==0 || self.max_endpoint_bytes==0
            || self.max_manifest_bytes==0 || self.max_answer_bytes==0 || self.max_pending_requests==0
            || self.max_requests_per_claim==0
            || [self.probe_response_ms,self.public_response_ms,self.provider_liability_sompi,
                self.provider_fee_budget_sompi,self.request_fee_cap_sompi,self.reply_fee_cap_sompi,
                self.protected_per_turn.compute_mass,self.protected_per_turn.transient_mass,
                self.protected_per_turn.verification_units,self.protected_retained_bytes]
                .iter().any(|n|*n==0 || *n==u64::MAX)
        {return Err("public supply requires explicit finite probes, clocks, funds and protected service");}
        let probes=self.probe_count()?.checked_mul(u32::from(self.max_probe_rounds)).ok_or("public probe turns overflow")?;
        if probes>self.max_requests_per_claim || self.probe_count()?>u32::from(self.max_pending_requests){
            return Err("public probe rounds exceed the protected request budget");
        }
        let fee=self.request_fee_cap_sompi.checked_add(self.reply_fee_cap_sompi)
            .and_then(|n|n.checked_mul(u64::from(self.max_requests_per_claim))).ok_or("public fee budget overflow")?;
        if fee>self.provider_fee_budget_sompi{return Err("public requests are not fully covered by the explicit fee budget");}
        u64::from(self.max_answer_bytes).checked_mul(u64::from(self.max_pending_requests))
            .and_then(|n|n.checked_add(u64::from(self.max_manifest_bytes)))
            .filter(|n|*n<=self.protected_retained_bytes).ok_or("public material exceeds protected retained stock")?;
        Ok(())
    }
    pub fn check_court(&self,court:&crate::palw_tb1::winner_capacity::fast_court::FastCourtPolicyV1)->Result<(),&'static str>{
        self.validate()?;court.validate()?;
        if self.protected_per_turn.compute_mass>court.per_turn.compute_mass
            || self.protected_per_turn.transient_mass>court.per_turn.transient_mass
            || self.protected_per_turn.verification_units>court.per_turn.verification_units
            || self.protected_retained_bytes>court.work_material_cap()?
        {return Err("public probes exceed the job's dedicated Court share");}
        Ok(())
    }
}
impl NativeHeapV1 for MinimalPublicSupplyPolicyV1{
    fn native_heap_v1(&self,_:&str)->NativeCoverageV1{NativeCoverageV1::zero()}
}
crate::palw_native_resource_v1::wire::wire_struct!(MinimalPublicSupplyPolicyV1;
    u16,Hash64,[u16;4],u16,u16,u64,u64,u32,u16,u16,u32,u16,u32,u64,u64,u64,u64,ServiceVector,u64);

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct PublicEndpointV1 {
    /// A retrieval route is a transport hint, never an availability verdict.
    pub uri:Vec<u8>,
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct MinimalPublicManifestV1 {
    pub version:u16,
    pub profile:Hash64,
    pub claim:Hash64,
    pub registration:Hash64,
    pub original_block:Hash64,
    pub work_key:Hash64,
    pub execution_contract:Hash64,
    pub accounting:crate::palw_canonical_ccu_v1::WorkAccountingBindingV1,
    pub model:Hash64,
    pub model_artifact:Hash64,
    pub model_descriptor:Hash64,
    pub kernel_param_root:Hash64,
    pub decoder:Hash64,
    pub four_roots:[Hash64;4],
    pub counts:[u64;4],
    pub artifact_leaf_count:u32,
    pub original_statement:Hash64,
    pub endpoints:Vec<PublicEndpointV1>,
}
impl MinimalPublicManifestV1 {
    pub fn id(&self)->Hash64{digest(b"MISAKA/PALW/MinimalGC2/public-manifest/v1",self)}
    pub fn check_bounds(&self,p:&MinimalPublicSupplyPolicyV1)->io::Result<()>{
        p.validate().map_err(invalid)?;
        if self.version!=VERSION
            || [self.profile,self.claim,self.registration,self.original_block,self.work_key,
                self.execution_contract,self.model,self.model_artifact,self.model_descriptor,
                self.kernel_param_root,self.decoder,self.original_statement].contains(&Hash64::default())
            || self.four_roots.contains(&Hash64::default()) || self.counts.contains(&0)
            || self.artifact_leaf_count==0 || self.endpoints.is_empty()
            || self.endpoints.len()>usize::from(p.max_endpoints)
            || self.endpoints.iter().any(|e|e.uri.is_empty() || e.uri.len()>usize::from(p.max_endpoint_bytes)
                || std::str::from_utf8(&e.uri).is_err() || e.uri.iter().any(|b|b.is_ascii_control()))
            || self.endpoints.windows(2).any(|v|v[0].uri>=v[1].uri)
            || borsh::to_vec(self)?.len()>p.max_manifest_bytes as usize
        {return Err(invalid("public manifest scope, coordinates or retained extent differs"));}
        for (n,k) in self.counts.into_iter().zip(p.probes_per_tree){
            if u64::from(k)>n{return Err(invalid("public probes exceed distinct committed coordinates"));}
        }
        if u32::from(p.artifact_probe_count)>self.artifact_leaf_count{
            return Err(invalid("public probes exceed the actual model inventory"));
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, BorshSerialize, BorshDeserialize)]
pub enum PublicProbeCoordinateV1 {
    WorkLeaf { tree:u8,index:u64 },
    ArtifactLeaf { index:u32 },
}
impl PublicProbeCoordinateV1 {
    pub fn check(&self,m:&MinimalPublicManifestV1)->io::Result<()>{
        match *self {
            Self::WorkLeaf{tree,index} if (1..=4).contains(&tree) && index<m.counts[usize::from(tree-1)]=>Ok(()),
            Self::ArtifactLeaf{index} if index<m.artifact_leaf_count=>Ok(()),
            _=>Err(invalid("public probe names an impossible source coordinate"))
        }
    }
}
/// Draw without replacement from exact committed coordinates. Rejected modulo
/// duplicates advance a bounded canonical counter; no response can pick a new
/// seed, manifest, approval or round. A linear fallback is deterministic and
/// supplies the remaining distinct coordinates without an unbounded loop.
pub fn probe_coordinates(
    p:&MinimalPublicSupplyPolicyV1,m:&MinimalPublicManifestV1,approval:Hash64,round:u16
)->io::Result<Vec<PublicProbeCoordinateV1>>{
    m.check_bounds(p)?;
    if approval==Hash64::default() || round>=p.max_probe_rounds{return Err(invalid("invalid public probe scope"));}
    let mut result=Vec::with_capacity(p.probe_count().map_err(invalid)? as usize);
    for lane in 0..5usize{
        let (count,need)=if lane<4{(m.counts[lane],p.probes_per_tree[lane])}
            else{(u64::from(m.artifact_leaf_count),p.artifact_probe_count)};
        let mut selected=std::collections::BTreeSet::new();
        for at in 0..u32::from(need).saturating_mul(2){
            let h=digest(b"MISAKA/PALW/MinimalGC2/public-probe-coordinate/v1",&(p.id(),m.id(),approval,round,lane as u8,at));
            let at=u64::from_le_bytes(h.as_byte_slice()[..8].try_into().expect("hash prefix"))%count;
            selected.insert(at);
            if selected.len()==usize::from(need){break;}
        }
        if selected.len()<usize::from(need){
            for at in 0..count{
                selected.insert(at);
                if selected.len()==usize::from(need){break;}
            }
        }
        for index in selected {
            result.push(if lane<4{PublicProbeCoordinateV1::WorkLeaf{tree:lane as u8+1,index}}
                else{PublicProbeCoordinateV1::ArtifactLeaf{index:u32::try_from(index).map_err(|_|invalid("artifact probe index overflow"))?}});
        }
    }
    Ok(result)
}
crate::palw_native_resource_v1::native_struct!(PublicEndpointV1;uri);
crate::palw_native_resource_v1::wire::wire_struct!(PublicEndpointV1;Vec<u8>);
crate::palw_native_resource_v1::native_struct!(MinimalPublicManifestV1;version,profile,claim,registration,original_block,
    work_key,execution_contract,accounting,model,model_artifact,model_descriptor,kernel_param_root,decoder,
    four_roots,counts,artifact_leaf_count,original_statement,endpoints);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalPublicManifestV1;u16,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,
    crate::palw_canonical_ccu_v1::WorkAccountingBindingV1,Hash64,Hash64,Hash64,Hash64,Hash64,[Hash64;4],[u64;4],u32,Hash64,Vec<PublicEndpointV1>);
impl NativeHeapV1 for PublicProbeCoordinateV1{
    fn native_heap_v1(&self,_:&str)->NativeCoverageV1{NativeCoverageV1::zero()}
}
impl crate::palw_native_resource_v1::NativeWireScanV1 for PublicProbeCoordinateV1 {
    fn scan_native_wire_v1<R:io::Read>(r:&mut crate::palw_native_resource_v1::NativeWireReaderV1<R>)
        ->io::Result<crate::palw_native_resource_v1::NativeWireShapeV1>{
        use crate::palw_native_resource_v1::NativeWireScanV1;
        r.step()?;
        match r.byte()?{
            0=>{u8::scan_native_wire_v1(r)?;u64::scan_native_wire_v1(r)},
            1=>u32::scan_native_wire_v1(r),
            _=>Err(invalid("unknown public probe coordinate"))
        }
    }
}
