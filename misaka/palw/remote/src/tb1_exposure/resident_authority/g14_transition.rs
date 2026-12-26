//! One local opt-in to a specific T12 G14 cut. Signatures in this domain
//! cannot serve as a new duty or payment policy. Both original IDs survive.
use super::{
    authority_id, bad,
    duty_keys::SignedDutyKeyPolicyV1,
    legacy::{OPERATION_DOMAIN, SignedAutonomousOperationPolicyV1},
};
use borsh::BorshSerialize;
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    network::{NetworkId, NetworkType},
    palw_tb1::common_role::handover::generation::Rules,
};
use kaspa_hashes::Hash;
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87Signature, MLDSA87VerificationKey};
use serde::{Deserialize, Serialize};
use std::io;

pub const FILE: &str = "resident-t12-g14-transition-v1.json";
const ID: &[u8] = b"MISAKA/T12/holder-g14-transition/v1";
pub const DOMAINS: [&[u8]; 3] = [
    b"MISAKA/T12/holder-g14-transition/owner/v1",
    b"MISAKA/T12/holder-g14-transition/worker/v1",
    b"MISAKA/T12/holder-g14-transition/payer/v1",
];

/// High-water marks are a floor, not a replacement source of balances.
/// The existing journal decoder still checks every entry, including the tail.
#[derive(Debug, Serialize, Deserialize, BorshSerialize, Clone, Copy)]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    pub bindings: u16,
    pub actions: u32,
    pub prefix: Hash64,
}

impl Checkpoint {
    pub fn digest(entries: &[(u32, Hash64)]) -> io::Result<Hash64> {
        Ok(authority_id(b"MISAKA/T12/charged-journal/v1", &borsh::to_vec(entries)?))
    }
}

#[derive(Serialize, BorshSerialize)]
pub struct Statement {
    pub genesis: Hash64,
    pub prior_params: Hash,
    pub prior_schedule: Hash,
    pub target_params: Hash,
    pub target_schedule: Hash,
    pub activation_daa: u64,
    pub panel_policy: Hash64,
    pub duty: Hash64,
    pub operation: Hash64,
    pub checkpoint: Checkpoint,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub transition: Hash64,
    pub index: u8,
    pub signature_hex: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Supplement {
    // The split owner can validate the public policy without holding payer secrets.
    pub operation: SignedAutonomousOperationPolicyV1,
    pub parts: [Part; 3],
    pub checkpoint: Checkpoint,
}

pub struct Request {
    statement: Statement,
    keys: [[u8; 2592]; 3],
}

fn decode<const N: usize>(text: &str) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    if text.len() != 2 * N {
        return Err(bad("wrong G14 authorization field length"));
    }
    faster_hex::hex_decode(text.as_bytes(), &mut bytes).map_err(bad)?;
    Ok(bytes)
}

impl Request {
    pub fn new(
        params: &Params,
        signed: &SignedDutyKeyPolicyV1,
        operation: &SignedAutonomousOperationPolicyV1,
        checkpoint: Checkpoint,
    ) -> io::Result<Self> {
        let cut = params.palw_t12_g14_roles.ok_or_else(|| bad("missing target T12 G14 cut"))?;
        let d = &signed.terms;
        let p = &operation.terms;
        if checkpoint.bindings > d.maximum_bindings
            || checkpoint.actions > p.maximum_actions
            || checkpoint.prefix == Hash64::default()
            || params.net != NetworkId::with_suffix(NetworkType::Testnet, 12)
            || params.genesis.hash != kaspa_consensus_core::config::genesis::PALW_T12_GENESIS.hash
            || params.is_paid_devnet()
            || d.version != 3
            || d.genesis != params.genesis.hash
            || !Rules::public_edge_active_at(params, d.not_before_daa)
            || params.palw_tb1_stage_capacity_policy().is_none_or(|a| a.id() != d.profile)
            || (d.not_before_daa, d.expires_daa, d.drain_until_daa) != (p.not_before_daa, p.expires_daa, p.drain_until_daa)
            || cut.activation_daa <= d.not_before_daa
            || cut.activation_daa >= d.expires_daa
            || (cut.prior_params, cut.prior_schedule) != (d.consensus_params, d.consensus_schedule)
            || p.gc2_profile.is_some()
            || p.fast_final_profile.is_some()
            || p.service_income.is_some()
        {
            return Err(bad("G14 transition requires matching finite public EDGE mandates"));
        }
        params.validate_palw_v2().map_err(bad)?;
        let mut prior = params.clone();
        prior.palw_t12_g14_roles = None;
        prior.validate_palw_v2().map_err(bad)?;
        if (prior.consensus_params_id(), prior.consensus_schedule_id()) != (cut.prior_params, cut.prior_schedule) {
            return Err(bad("G14 must be the sole change from the signed profile"));
        }
        p.validate()?;
        p.check_params(&prior)?;
        let [owner, worker] = signed.verify()?;
        let payer = decode::<2592>(&operation.verification_key_hex)?;
        let body = borsh::to_vec(p)?;
        if kaspa_hashes::blake2b_512_address_payload(&payer) != p.payer {
            return Err(bad("G14 transition payer identity mismatch"));
        }
        ml_dsa_87::portable::verify(
            &MLDSA87VerificationKey::new(payer),
            &body,
            OPERATION_DOMAIN,
            &MLDSA87Signature::new(decode(&operation.signature_hex)?),
        )
        .map_err(|_| bad("invalid original fee authorization"))?;
        let statement = Statement {
            checkpoint,
            genesis: d.genesis,
            prior_params: d.consensus_params,
            prior_schedule: d.consensus_schedule,
            target_params: params.consensus_params_id(),
            target_schedule: params.consensus_schedule_id(),
            activation_daa: cut.activation_daa,
            panel_policy: cut.policy,
            duty: d.id()?,
            operation: authority_id(OPERATION_DOMAIN, &body),
        };
        Ok(Self { statement, keys: [owner, worker, payer] })
    }
    pub fn statement(&self) -> &Statement {
        &self.statement
    }
    pub fn message(&self) -> io::Result<Vec<u8>> {
        borsh::to_vec(&self.statement)
    }
    pub fn id(&self) -> io::Result<Hash64> {
        Ok(authority_id(ID, &self.message()?))
    }
    pub fn check_key(&self, index: usize, key: &[u8]) -> io::Result<()> {
        if self.keys.get(index).is_none_or(|k| k.as_slice() != key) {
            return Err(bad("wrong G14 transition signer"));
        }
        Ok(())
    }
    pub fn verify_part(&self, index: usize, part: &Part) -> io::Result<()> {
        if usize::from(part.index) != index || part.transition != self.id()? {
            return Err(bad("mismatched G14 transition part"));
        }
        let key = self.keys.get(index).ok_or_else(|| bad("unknown G14 transition signer"))?;
        ml_dsa_87::portable::verify(
            &MLDSA87VerificationKey::new(*key),
            &self.message()?,
            DOMAINS[index],
            &MLDSA87Signature::new(decode(&part.signature_hex)?),
        )
        .map_err(|_| bad("invalid G14 transition signature"))
    }
}

/// Only the verified transition carries authority. No replacement terms or counters.
#[derive(Clone, Copy)]
pub struct Verified {
    checkpoint: Checkpoint,
    target: (Hash, Hash),
    duty: Hash64,
    operation: Hash64,
    id: Hash64,
}
impl Verified {
    pub fn checkpoint(&self) -> Checkpoint {
        self.checkpoint
    }
    pub fn id(&self) -> Hash64 {
        self.id
    }
    pub fn permits(&self, params: &Params, duty: Hash64, operation: Hash64) -> bool {
        self.duty == duty
            && self.operation == operation
            && params.palw_t12_g14_roles.is_some()
            && self.target == (params.consensus_params_id(), params.consensus_schedule_id())
    }
    pub fn operation(&self) -> Hash64 {
        self.operation
    }
    pub fn duty(&self) -> Hash64 {
        self.duty
    }
}
impl Supplement {
    pub fn verify(&self, params: &Params, duty: &SignedDutyKeyPolicyV1) -> io::Result<Verified> {
        let req = Request::new(params, duty, &self.operation, self.checkpoint)?;
        for (index, part) in self.parts.iter().enumerate() {
            req.verify_part(index, part)?;
        }
        let s = req.statement();
        Ok(Verified {
            checkpoint: self.checkpoint,
            target: (s.target_params, s.target_schedule),
            duty: s.duty,
            operation: s.operation,
            id: req.id()?,
        })
    }
}
