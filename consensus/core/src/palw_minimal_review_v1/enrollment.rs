//! Separate per-claim role consent. The broad operator declaration does not
//! authorize any work, fee input, liability amount or retention obligation.
use super::*;
use crate::tx::TransactionOutpoint;
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature,MLDSA87VerificationKey};
pub const ENROLLMENT_TAG:&[u8;8]=b"MNRENL02";
pub const ENROLLMENT_DOMAIN:&[u8]=b"MISAKA/PALW/MinimalGC2/claim-enrollment/operator/v2";
pub const OWNER_DOMAIN:&[u8]=b"MISAKA/PALW/MinimalGC2/claim-enrollment/bond-owner/v2";
pub const ALLOCATION_TAG:&[u8;8]=b"MNRALL02";
pub const FREEZE_TAG:&[u8;8]=b"MNRFRZ02";
pub const MAX_ENROLLMENT_BYTES:usize=8192+2*APPROVAL_SIGNATURE_BYTES;
#[derive(Clone,Copy,Debug,PartialEq,Eq,BorshSerialize,BorshDeserialize)]
pub struct MinimalCarrierBudgetV1 {
    pub payload_bytes:u64,
    pub signature_script_bytes:u64,
    pub output_script_bytes:u64,
    pub storage_mass:u64,
}
impl MinimalCarrierBudgetV1 {
    pub fn native(&self)->io::Result<crate::palw_native_carriage_v22::NativeCarrierEnvelopeV22>{
        if [self.payload_bytes,self.signature_script_bytes,self.output_script_bytes,self.storage_mass]
            .iter().any(|n|*n==0 || *n==u64::MAX){return Err(invalid("fee source lacks a finite full native envelope"));}
        Ok(crate::palw_native_carriage_v22::NativeCarrierEnvelopeV22{
            max_payload_bytes:self.payload_bytes,max_inputs:1,max_outputs:1,
            max_signature_script_bytes:self.signature_script_bytes,max_output_script_bytes:self.output_script_bytes,
            max_sig_ops:1,max_storage_mass:self.storage_mass,
        })
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq,BorshSerialize,BorshDeserialize)]
pub struct MinimalFeeSourceV1{
    pub input:TransactionOutpoint,
    pub amount:u64,
    pub maximum_fee:u64,
    pub envelope:MinimalCarrierBudgetV1,
}
impl MinimalFeeSourceV1{
    pub fn validate(&self)->io::Result<()>{
        self.envelope.native()?;
        if self.input.transaction_id==Hash64::default() || self.amount==0 || self.maximum_fee==0 || self.maximum_fee>self.amount{
            return Err(invalid("minimal role fee input is not finitely funded"));
        }
        Ok(())
    }
}
#[derive(Clone,Debug,PartialEq,Eq,BorshSerialize,BorshDeserialize)]
pub struct MinimalClaimEnrollmentV1{
    pub version:u16,
    pub source_scope:Hash64,
    pub claim:Hash64,
    pub declaration:Hash64,
    pub review_policy:Hash64,
    pub review_terms:MinimalReviewTermsV1,
    pub model:Hash64,
    pub execution_contract:Hash64,
    pub ability_commitment:Hash64,
    pub payout:Hash64,
    pub role_mask:u8,
    pub liability_sompi:[u64;2],
    pub fee_cap_sompi:[u64;2],
    pub fees:[Option<MinimalFeeSourceV1>;2],
    pub preserve_unresolved:bool,
}
impl MinimalClaimEnrollmentV1{
    pub fn id(&self)->Hash64{digest(b"MISAKA/PALW/MinimalGC2/claim-enrollment/v2",self)}
    pub fn panel_id(&self)->Hash64{
        digest(b"MISAKA/PALW/MinimalGC2/enrolled-replayer/v2",&(self.claim,self.declaration))
    }
    pub fn validate(&self,policy:&MinimalReviewPolicyV1)->io::Result<()>{
        policy.validate().map_err(invalid)?;self.review_terms.validate().map_err(invalid)?;
        if self.version!=VERSION || self.review_policy!=policy.id() || !self.preserve_unresolved
            || self.role_mask==0 || self.role_mask>3
            || [self.source_scope,self.claim,self.declaration,self.model,self.execution_contract,self.ability_commitment,self.payout]
                .contains(&Hash64::default()){
            return Err(invalid("claim enrollment lacks exact source, signed policy or unresolved responsibility"));
        }
        for role in [ReviewRoleV1::G14,ReviewRoleV1::GateC]{
            let i=role.index();
            if self.role_mask&(1<<i)!=0{
                let fee=self.fees[i].ok_or_else(||invalid("claim role lacks signed fee source"))?;fee.validate()?;
                if self.liability_sompi[i]!=policy.role_liability_sompi[i]
                    || self.fee_cap_sompi[i]!=policy.role_fee_cap_sompi[i]
                    || fee.maximum_fee!=self.fee_cap_sompi[i]
                {return Err(invalid("claim role changes explicit liability or fee budget"));}
            }else if self.fees[i].is_some() || self.liability_sompi[i]!=0 || self.fee_cap_sompi[i]!=0{
                return Err(invalid("inactive claim role carries an unscoped obligation"));
            }
        }
        Ok(())
    }
    pub fn message(&self,operational:&[u8;2592],owner:&[u8;2592])->Hash64{
        digest(b"MISAKA/PALW/MinimalGC2/claim-enrollment/both-keys/v2",&(self,operational.as_slice(),owner.as_slice()))
    }
}
#[derive(Clone,Debug,PartialEq,Eq,BorshSerialize,BorshDeserialize)]
pub struct SignedMinimalClaimEnrollmentV1{
    pub enrollment:MinimalClaimEnrollmentV1,
    pub operator_signature:Vec<u8>,
    pub owner_signature:Vec<u8>,
}
impl SignedMinimalClaimEnrollmentV1{
    pub fn payload(&self)->io::Result<Vec<u8>>{
        let mut out=ENROLLMENT_TAG.to_vec();BorshSerialize::serialize(self,&mut out)?;
        if out.len()>MAX_ENROLLMENT_BYTES{return Err(invalid("claim enrollment exceeds its fixed wire cap"));}
        Ok(out)
    }
    pub fn decode(payload:&[u8])->io::Result<Self>{
        if payload.len()>MAX_ENROLLMENT_BYTES{return Err(invalid("claim enrollment exceeds its fixed wire cap"));}
        let raw=payload.strip_prefix(ENROLLMENT_TAG).ok_or_else(||invalid("claim enrollment version differs"))?;
        use crate::palw_native_resource_v1::{NativeWireReaderV1,NativeWireScanV1};
        let mut reader=NativeWireReaderV1::new(raw,raw.len() as u64);
        Self::scan_native_wire_v1(&mut reader)?;
        if reader.remaining()!=0{return Err(invalid("claim enrollment has trailing bytes"));}
        let row:Self=borsh::from_slice(raw)?;
        if row.operator_signature.len()!=APPROVAL_SIGNATURE_BYTES || row.owner_signature.len()!=APPROVAL_SIGNATURE_BYTES{
            return Err(invalid("claim enrollment requires both complete signatures"));
        }
        Ok(row)
    }
    pub fn verify(&self,policy:&MinimalReviewPolicyV1,operational:&[u8;2592],owner:&[u8;2592])->io::Result<()>{
        self.enrollment.validate(policy)?;
        let message=self.enrollment.message(operational,owner);
        for (key,bytes,domain) in [(operational,&self.operator_signature,ENROLLMENT_DOMAIN),(owner,&self.owner_signature,OWNER_DOMAIN)]{
            let signature=MLDSA87Signature::new(bytes.as_slice().try_into().map_err(|_|invalid("claim consent signature length"))?);
            libcrux_ml_dsa::ml_dsa_87::portable::verify(
                &MLDSA87VerificationKey::new(*key),message.as_byte_slice(),domain,&signature)
                .map_err(|_|invalid("claim consent is not signed by both declared and real Bond owner keys"))?;
        }
        Ok(())
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq,BorshSerialize,BorshDeserialize)]
pub struct MinimalAllocationRequestV1{pub claim:Hash64,pub role:ReviewRoleV1}
crate::palw_native_resource_v1::native_struct!(MinimalCarrierBudgetV1;payload_bytes,signature_script_bytes,output_script_bytes,storage_mass);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalCarrierBudgetV1;u64,u64,u64,u64);
crate::palw_native_resource_v1::native_struct!(MinimalFeeSourceV1;input,amount,maximum_fee,envelope);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalFeeSourceV1;TransactionOutpoint,u64,u64,MinimalCarrierBudgetV1);
crate::palw_native_resource_v1::native_struct!(MinimalClaimEnrollmentV1;version,source_scope,claim,declaration,review_policy,
    review_terms,model,execution_contract,ability_commitment,payout,role_mask,liability_sompi,fee_cap_sompi,fees,preserve_unresolved);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalClaimEnrollmentV1;u16,Hash64,Hash64,Hash64,Hash64,MinimalReviewTermsV1,
    Hash64,Hash64,Hash64,Hash64,u8,[u64;2],[u64;2],[Option<MinimalFeeSourceV1>;2],bool);
crate::palw_native_resource_v1::native_struct!(SignedMinimalClaimEnrollmentV1;enrollment,operator_signature,owner_signature);
crate::palw_native_resource_v1::wire::wire_struct!(SignedMinimalClaimEnrollmentV1;MinimalClaimEnrollmentV1,Vec<u8>,Vec<u8>);
crate::palw_native_resource_v1::native_struct!(MinimalAllocationRequestV1;claim,role);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalAllocationRequestV1;Hash64,ReviewRoleV1);
