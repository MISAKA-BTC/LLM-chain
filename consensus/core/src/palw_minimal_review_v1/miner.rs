//! Miner accounting signature made before the Original has an inclusion block.
//! The accepted block is attached by native admission and never pre-signed.
use super::*;
pub const MINER_WORK_TAG: &[u8; 8] = b"MNRCCU02";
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
    pub four_roots: [Hash64; 4],
    pub result_commitment: Hash64,
    pub miner_operator: Hash64,
    pub review:MinimalReviewTermsV1,
    pub work: WorkAccountingBindingV1,
}
impl MinimalMinerWorkV1 {
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/PALW/MinimalGC2/Miner/accounting-statement/v2", self)
    }
    pub fn matches_source(&self, s: &SelectedMinimalWorkV1) -> bool {
        self.version == VERSION
            && self.network == s.network
            && self.profile == s.profile
            && self.registration_id == s.registration_id
            && self.claim == s.claim
            && self.work_key == s.work_key
            && self.execution_contract == s.execution_contract
            && self.model == s.model
            && self.four_roots == s.four_roots
            && self.result_commitment == s.result_commitment
            && self.miner_operator == s.miner_operator
            && self.review == s.review_terms
            && self.work == s.work
    }
    pub fn check_node_work(&self, checked: &VerifiedCanonicalJobWorkV1) -> io::Result<()> {
        self.review.validate().map_err(invalid)?;
        let s = checked.source();
        if self.version != VERSION
            || self.network != s.network
            || self.profile != s.profile
            || self.registration_id != s.registration_id
            || self.claim != s.claim
            || self.work_key != s.work_key
            || self.execution_contract != s.execution_contract
            || self.model != s.model
            || self.four_roots != s.four_roots
            || self.work != checked.binding()
            || self.miner_operator == Hash64::default()
            || self.result_commitment == Hash64::default()
        {
            return Err(invalid("Miner accounting does not match exact Node-checked Original"));
        }
        Ok(())
    }
}
pub fn miner_work_message(row: &MinimalMinerWorkV1) -> Vec<u8> {
    [MINER_WORK_TAG.as_slice(), &borsh::to_vec(row).expect("fixed Miner accounting statement")].concat()
}
/// Signature validation is not native authority. The caller must authenticate
/// the exact registered owner and operator before retaining this statement.
pub fn verify_miner_work(payload: &[u8], owner: &[u8; 2592]) -> io::Result<MinimalMinerWorkV1> {
    if payload.len() > MAX_APPROVAL_BYTES {
        return Err(invalid("Miner accounting exceeds bounded wire"));
    }
    let body = payload.strip_prefix(MINER_WORK_TAG).ok_or_else(|| invalid("wrong Miner accounting version"))?;
    let n = body.len().checked_sub(APPROVAL_SIGNATURE_BYTES).ok_or_else(|| invalid("short Miner accounting signature"))?;
    let row: MinimalMinerWorkV1 = borsh::from_slice(&body[..n])?;
    if row.version != VERSION {
        return Err(invalid("unknown Miner accounting version"));
    }
    if !crate::palw_tb1::signatures::verify(
        &libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey::new(*owner),
        &body[n..],
        &payload[..payload.len() - APPROVAL_SIGNATURE_BYTES],
        MINER_WORK_DOMAIN,
    ) {
        return Err(invalid("Miner CCU signature differs from its registered owner domain"));
    }
    Ok(row)
}
crate::palw_native_resource_v1::native_struct!(MinimalMinerWorkV1;version,network,profile,registration_id,claim,
    work_key,execution_contract,model,four_roots,result_commitment,miner_operator,review,work);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalMinerWorkV1;u16,Hash64,Hash64,Hash64,Hash64,
    Hash64,Hash64,Hash64,[Hash64;4],Hash64,Hash64,MinimalReviewTermsV1,WorkAccountingBindingV1);
