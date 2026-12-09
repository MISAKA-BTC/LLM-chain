//! Preselection identity declarations co-signed by the actual Bond owner and
//! operational key. Identity is not an individual role fee or liability grant.
//! Expiry ends new eligibility; it never releases an assigned duty.
use crate::{Hash64, palw_state_v2::{PalwBondKeyV2, palw_operator_id_v2}};
use borsh::{BorshDeserialize, BorshSerialize};
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87Signature, MLDSA87VerificationKey};
use sha3::{Digest, Sha3_512};
use std::io::{self, Write};

pub const VERSION: u16 = 1;
pub const TAG: &[u8;8] = b"MNROPR01";
pub const MINER: u8 = 1;
pub const G14: u8 = 2;
pub const GATE_C: u8 = 4;
pub const ALL_ROLES: u8 = MINER | G14 | GATE_C;
pub const OWNER_DOMAIN: &[u8] = b"MISAKA/MinimalGC2/operator-declaration/Bond-owner/v1";
pub const OPERATOR_DOMAIN: &[u8] = b"MISAKA/MinimalGC2/operator-declaration/operational-key/v1";
pub const SIGNATURE_BYTES: usize = crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN;
pub const BODY_BYTES: usize = 2 + 9*64 + 8 + 68 + 2592 + 1 + 4*8;
pub const PAYLOAD_BYTES: usize = 8 + BODY_BYTES + 2*SIGNATURE_BYTES;

fn invalid(reason: &'static str) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, reason) }
fn digest<T:BorshSerialize>(domain:&[u8], value:&T) -> Hash64 {
    struct Writer(Sha3_512);
    impl Write for Writer {
        fn write(&mut self, bytes:&[u8])->io::Result<usize>{self.0.update(bytes);Ok(bytes.len())}
        fn flush(&mut self)->io::Result<()> {Ok(())}
    }
    let mut writer=Writer(Sha3_512::new().chain_update(domain));
    value.serialize(&mut writer).expect("fixed operator declaration");
    Hash64::from_bytes(writer.0.finalize().into())
}

/// Only capacity is parameterized. The adopted identity boundary is fixed:
/// same operational identity, actual Bond owner, or declared control group
/// cannot occupy two independent Miner/G14/GateC roles.
#[derive(Clone,Copy,Debug,PartialEq,Eq,BorshSerialize,BorshDeserialize,serde::Serialize,serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperatorEnrollmentPolicyV1 {
    pub version:u16,
    pub max_declarations_per_lease:u32,
    pub max_retained_bytes_per_lease:u64,
}
impl OperatorEnrollmentPolicyV1 {
    pub fn validate(&self)->Result<(),&'static str>{
        if self.version!=VERSION || self.max_declarations_per_lease==0
            || self.max_declarations_per_lease==u32::MAX
            || self.max_retained_bytes_per_lease < PAYLOAD_BYTES as u64
            || self.max_retained_bytes_per_lease==u64::MAX {
            return Err("operator declarations require finite explicit retained capacity");
        }
        Ok(())
    }
    pub fn boundary_rule_id()->Hash64 {
        digest(b"MISAKA/MinimalGC2/distinct-operator-Bond-owner-control-group/v1",&VERSION)
    }
    pub fn id(&self)->Hash64 {
        digest(b"MISAKA/MinimalGC2/operator-policy/v1",&(Self::boundary_rule_id(),self))
    }
}

/// Broad pre-offer identity only. The later individual enrollment separately
/// binds the actual Original, execution contract, fee and responsibility.
/// Neither declaration signatures nor a positive collateral balance reserve it.
#[derive(Clone,Debug,PartialEq,Eq,BorshSerialize,BorshDeserialize)]
pub struct OperatorDeclarationV1 {
    pub version:u16,
    pub network:Hash64,
    pub profile:Hash64,
    pub lease:Hash64,
    pub review_policy:Hash64,
    pub model:Hash64,
    pub model_admission:Hash64,
    pub generation:u64,
    pub operator:Hash64,
    pub bond_owner:Hash64,
    pub control_group:Hash64,
    pub bond:PalwBondKeyV2,
    pub operational_key:[u8;2592],
    pub roles:u8,
    pub from_daa:u64,
    pub until_daa:u64,
    pub from_ms:u64,
    pub until_ms:u64,
}
impl OperatorDeclarationV1 {
    pub fn validate(&self)->io::Result<()> {
        if self.version!=VERSION
            || [self.network,self.profile,self.lease,self.review_policy,self.model,self.model_admission,
                self.operator,self.bond_owner,self.control_group].contains(&Hash64::default())
            || self.operational_key==[0;2592]
            || self.operator!=palw_operator_id_v2(&self.operational_key)
            || self.roles==0 || self.roles & !ALL_ROLES != 0
            || self.from_daa>=self.until_daa || self.until_daa==u64::MAX
            || self.from_ms>=self.until_ms || self.until_ms==u64::MAX {
            return Err(invalid("operator declaration identity or finite scope differs"));
        }
        Ok(())
    }
    pub fn id(&self)->Hash64 {digest(b"MISAKA/MinimalGC2/operator-declaration/v1",self)}
    /// Both clocks are independently signed. No DAA-to-millisecond conversion.
    pub fn covers(&self,role:u8,daa:u64,absolute_ms:u64,deadline_daa:u64,deadline_ms:u64)->bool {
        role!=0 && role & !ALL_ROLES==0 && self.roles & role == role
            && self.from_daa<=daa && daa<self.until_daa
            && self.from_ms<=absolute_ms && absolute_ms<self.until_ms
            && daa<deadline_daa && deadline_daa<=self.until_daa
            && absolute_ms<deadline_ms && deadline_ms<=self.until_ms
    }
    pub fn independent_of(&self,other:&Self)->bool {
        self.operator!=other.operator && self.bond_owner!=other.bond_owner && self.control_group!=other.control_group
    }
}

#[derive(Clone,Debug,PartialEq,Eq,BorshSerialize,BorshDeserialize)]
pub struct SignedOperatorDeclarationV1 {
    pub declaration:OperatorDeclarationV1,
    pub owner_signature:[u8;SIGNATURE_BYTES],
    pub operational_signature:[u8;SIGNATURE_BYTES],
}
impl SignedOperatorDeclarationV1 {
    pub fn decode(payload:&[u8])->io::Result<Self>{
        if payload.len()!=PAYLOAD_BYTES {return Err(invalid("operator declaration length differs"));}
        let row:Self=borsh::from_slice(payload.strip_prefix(TAG).ok_or_else(||invalid("operator declaration tag differs"))?)?;
        row.declaration.validate()?;
        Ok(row)
    }
    pub fn payload(&self)->io::Result<Vec<u8>>{
        self.declaration.validate()?;
        let mut result=Vec::with_capacity(PAYLOAD_BYTES);
        result.extend_from_slice(TAG);
        self.serialize(&mut result)?;
        if result.len()!=PAYLOAD_BYTES {return Err(invalid("operator declaration codec length differs"));}
        Ok(result)
    }
    pub fn verify(&self,owner:&[u8;2592])->io::Result<()>{
        self.declaration.validate()?;
        if palw_operator_id_v2(owner)!=self.declaration.bond_owner {
            return Err(invalid("operator declaration differs from actual Bond owner key"));
        }
        let message=self.declaration.id();
        for (key,signature,domain) in [
            (owner,&self.owner_signature,OWNER_DOMAIN),
            (&self.declaration.operational_key,&self.operational_signature,OPERATOR_DOMAIN),
        ] {
            ml_dsa_87::portable::verify(&MLDSA87VerificationKey::new(*key),message.as_byte_slice(),domain,
                &MLDSA87Signature::new(*signature))
                .map_err(|_|invalid("operator declaration owner or operational signature is invalid"))?;
        }
        Ok(())
    }
}
crate::palw_native_resource_v1::native_struct!(OperatorEnrollmentPolicyV1;version,max_declarations_per_lease,max_retained_bytes_per_lease);
crate::palw_native_resource_v1::wire::wire_struct!(OperatorEnrollmentPolicyV1;u16,u32,u64);
crate::palw_native_resource_v1::native_struct!(OperatorDeclarationV1;version,network,profile,lease,review_policy,model,model_admission,generation,operator,bond_owner,control_group,bond,operational_key,roles,from_daa,until_daa,from_ms,until_ms);
crate::palw_native_resource_v1::wire::wire_struct!(OperatorDeclarationV1;u16,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,u64,Hash64,Hash64,Hash64,PalwBondKeyV2,[u8;2592],u8,u64,u64,u64,u64);
crate::palw_native_resource_v1::native_struct!(SignedOperatorDeclarationV1;declaration,owner_signature,operational_signature);
crate::palw_native_resource_v1::wire::wire_struct!(SignedOperatorDeclarationV1;OperatorDeclarationV1,[u8;SIGNATURE_BYTES],[u8;SIGNATURE_BYTES]);
#[cfg(test)]
pub(crate) mod tests;
