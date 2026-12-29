//! Miner accounting signature made before the Original has an inclusion block.
//! The accepted block is attached by native admission and never pre-signed.
use super::*;
pub const MINER_WORK_TAG: &[u8;8] = b"MNRCCU02";
pub const MINER_WORK_DOMAIN: &[u8] = b"MISAKA/PALW/MinimalGC2/Miner/work-facts-ccu/v2";
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct MinimalMinerWorkV1 {
    pub version: u16,
    pub network: Hash64,
    pub profile: Hash64,
    pub registration_id: Hash64,
    pub claim: Hash64,
    pub work_key: Hash64,
    pub execution_contract: Hash64,
    pub model: Hash64,
    pub four_roots: [Hash64;4],
    pub result_commitment: Hash64,
    pub miner_operator: Hash64,
    pub work: WorkAccountingBindingV1,
}
impl MinimalMinerWorkV1 {
    pub fn id(&self) -> Hash64 { digest(b"MISAKA/PALW/MinimalGC2/Miner/accounting-statement/v2",self) }
    pub fn matches_source(&self,s:&SelectedMinimalWorkV1)->bool {
        self.version==VERSION && self.network==s.network && self.profile==s.profile
            && self.registration_id==s.registration_id && self.claim==s.claim
            && self.work_key==s.work_key && self.execution_contract==s.execution_contract
            && self.model==s.model && self.four_roots==s.four_roots
            && self.result_commitment==s.result_commitment && self.miner_operator==s.miner_operator && self.work==s.work
    }
    pub fn check_node_work(&self,checked:&VerifiedCanonicalJobWorkV1)->io::Result<()> {
        let s=checked.source();
        if self.version!=VERSION || self.network!=s.network || self.profile!=s.profile
            || self.registration_id!=s.registration_id || self.claim!=s.claim
            || self.work_key!=s.work_key || self.execution_contract!=s.execution_contract
            || self.model!=s.model || self.four_roots!=s.four_roots || self.work!=checked.binding()
            || self.miner_operator==Hash64::default() || self.result_commitment==Hash64::default() {
            return Err(invalid("Miner accounting does not match exact Node-checked Original"));
        }
        Ok(())
    }
}
pub fn miner_work_message(row:&MinimalMinerWorkV1)->Vec<u8> {
    [MINER_WORK_TAG.as_slice(),&borsh::to_vec(row).expect("fixed Miner accounting statement")].concat()
}
/// Signature validation is not native authority. The caller must authenticate
/// the exact registered owner and operator before retaining this statement.
pub fn verify_miner_work(payload:&[u8],owner:&[u8;2592])->io::Result<MinimalMinerWorkV1> {
    if payload.len()>MAX_APPROVAL_BYTES { return Err(invalid("Miner accounting exceeds bounded wire")); }
    let body=payload.strip_prefix(MINER_WORK_TAG).ok_or_else(||invalid("wrong Miner accounting version"))?;
    let n=body.len().checked_sub(APPROVAL_SIGNATURE_BYTES).ok_or_else(||invalid("short Miner accounting signature"))?;
    let row:MinimalMinerWorkV1=borsh::from_slice(&body[..n])?;
    if row.version!=VERSION {return Err(invalid("unknown Miner accounting version"));}
    // Only an actual reopening inside the selected fold spends this
    // additional allowance. Admission reserves the source independently.
    crate::pq_accounts::auth_limits::rechecks::minimal::miner()?;
    if !crate::palw_tb1::signatures::verify(
        &libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey::new(*owner),&body[n..],
        &payload[..payload.len()-APPROVAL_SIGNATURE_BYTES],MINER_WORK_DOMAIN) {
        return Err(invalid("Miner CCU signature differs from its registered owner domain"));
    }
    Ok(row)
}
crate::palw_native_resource_v1::native_struct!(MinimalMinerWorkV1;version,network,profile,registration_id,claim,
    work_key,execution_contract,model,four_roots,result_commitment,miner_operator,work);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalMinerWorkV1;u16,Hash64,Hash64,Hash64,Hash64,
    Hash64,Hash64,Hash64,[Hash64;4],Hash64,Hash64,WorkAccountingBindingV1);


/// Ordinary follow-up carrier for the accepted naturally winning Original.
/// The statement is signed by the exact native producer Bond worker key;
/// facts are authenticated by the signed WorkAccountingBinding facts digest.
pub const MINER_ADMISSION_TAG: &[u8;8] = b"MNRJOB02";
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct MinimalMinerAdmissionV1 {
    pub facts: crate::palw_canonical_ccu_v1::CanonicalExecutionFactsV1,
    pub signed_statement: Vec<u8>,
}
impl MinimalMinerAdmissionV1 {
    pub fn encode(&self) -> io::Result<Vec<u8>> {
        Ok([MINER_ADMISSION_TAG.as_slice(),&borsh::to_vec(self)?].concat())
    }
    pub fn decode(payload:&[u8], max_facts_bytes:u32) -> io::Result<Self> {
        use crate::palw_native_resource_v1::{NativeWireReaderV1,NativeWireScanV1};
        let body=payload.strip_prefix(MINER_ADMISSION_TAG).ok_or_else(||invalid("wrong native Miner admission tag"))?;
        let maximum=(max_facts_bytes as usize).checked_add(MAX_APPROVAL_BYTES+4).ok_or_else(||invalid("Miner admission bound overflows"))?;
        if body.len()>maximum { return Err(invalid("Miner admission exceeds signed profile facts bound")); }
        let mut reader=NativeWireReaderV1::new(body,body.len() as u64);
        Self::scan_native_wire_v1(&mut reader)?;
        if reader.remaining()!=0 {return Err(invalid("trailing Miner facts carrier"));}
        let row:Self=borsh::from_slice(body)?;
        if row.signed_statement.len()>MAX_APPROVAL_BYTES || borsh::to_vec(&row.facts)?.len()>max_facts_bytes as usize {
            return Err(invalid("Miner facts or signature exceeds its own bound"));
        }
        Ok(row)
    }
    /// Lookup hint only. Native admission verifies the signature and all facts.
    pub fn unverified_statement(&self)->io::Result<MinimalMinerWorkV1> {
        Self::statement_hint(&self.signed_statement)
    }

    /// Find the original Job before allocating its variable-size facts. The
    /// carrier is already bounded by native admission. This lookup has no
    /// authority: decode again with the original meter cap and verify the
    /// signed statement against the selected Job owner and Node meter.
    pub(crate) fn claim_hint(payload: &[u8]) -> io::Result<Hash64> {
        Ok(Self::admission_hint(payload)?.claim)
    }
    pub(crate) fn admission_hint(payload: &[u8]) -> io::Result<MinimalMinerWorkV1> {
        use crate::palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1};
        let body = payload.strip_prefix(MINER_ADMISSION_TAG).ok_or_else(|| invalid("wrong Miner admission tag"))?;
        let mut reader = NativeWireReaderV1::new(body, body.len() as u64);
        crate::palw_canonical_ccu_v1::CanonicalExecutionFactsV1::scan_native_wire_v1(&mut reader)?;
        let (size, signed) = reader.into_inner().split_first_chunk::<4>().ok_or_else(|| invalid("missing Miner statement"))?;
        if signed.len() != u32::from_le_bytes(*size) as usize || signed.len() > MAX_APPROVAL_BYTES {
            return Err(invalid("invalid Miner statement length"));
        }
        Self::statement_hint(signed)
    }

    fn statement_hint(signed: &[u8]) -> io::Result<MinimalMinerWorkV1> {
        let body=signed.strip_prefix(MINER_WORK_TAG).ok_or_else(||invalid("missing Miner statement domain"))?;
        let n=body.len().checked_sub(APPROVAL_SIGNATURE_BYTES).ok_or_else(||invalid("short Miner statement"))?;
        borsh::from_slice(&body[..n])
    }
}
crate::palw_native_resource_v1::native_struct!(MinimalMinerAdmissionV1;facts,signed_statement);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalMinerAdmissionV1;crate::palw_canonical_ccu_v1::CanonicalExecutionFactsV1,Vec<u8>);
