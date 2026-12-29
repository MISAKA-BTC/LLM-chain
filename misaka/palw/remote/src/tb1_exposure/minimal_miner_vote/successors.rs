//! An owner-signed local lease-scope extension. The original worker config,
//! aggregate authority budget and per-registration signing journal stay in force.
use super::{invalid, optional_file, retain_once, worker_configuration_id, OwnerScopeV1, MinimalMinerSettingsV2};
use crate::tb1_exposure::resident_authority::SuccessorScopeV3;
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_consensus_core::{api::ConsensusApi, config::params::Params, Hash64};
#[cfg(test)]
use libcrux_ml_dsa::ml_dsa_87;
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};
use serde::{Deserialize, Serialize};
use std::{io, path::Path};

pub const MINER_SUCCESSOR_DOMAIN: &[u8] = b"MISAKA/PALW/MinimalGC2/miner-successor-policy/v3";
pub const MINER_SUCCESSOR_FILE: &str = "minimal-miner-successors-v3.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct MinerSuccessorTermsV3 {
    pub version: u16,
    pub genesis: Hash64,
    pub consensus_params: kaspa_hashes::Hash,
    pub consensus_schedule: kaspa_hashes::Hash,
    pub profile: Hash64,
    pub owner: Hash64,
    pub worker_configuration: Hash64,
    pub not_before_daa: u64,
    pub expires_daa: u64,
    pub scope: SuccessorScopeV3,
}
impl MinerSuccessorTermsV3 {
    pub fn validate(&self) -> io::Result<()> {
        self.scope.validate()?;
        if !matches!(self.version, 3 | 4)
            || [self.genesis, self.profile, self.owner, self.worker_configuration].contains(&Hash64::default())
            || self.consensus_params == kaspa_hashes::Hash::default()
            || self.consensus_schedule == kaspa_hashes::Hash::default()
            || self.not_before_daa >= self.expires_daa || self.expires_daa == u64::MAX {
            return Err(invalid("miner successor scope lacks its original finite worker context"));
        }
        Ok(())
    }
    fn check_context(&self, params: &Params, cfg: &MinimalMinerSettingsV2, raw: &[u8], daa: u64) -> io::Result<()> {
        self.validate()?;
        if (self.version == 4 && !params.certified_successor_v4_active_at(daa))
            || self.genesis != params.genesis.hash || self.genesis != cfg.genesis
            || self.consensus_params != params.consensus_params_id()
            || self.consensus_schedule != params.consensus_schedule_id()
            || self.profile != cfg.profile || self.owner != cfg.owner
            || self.worker_configuration != worker_configuration_id(raw)
            || !(self.not_before_daa..self.expires_daa).contains(&daa) {
            return Err(invalid("miner successor scope changes the original worker, network, owner or deadline"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedMinerSuccessorsV3 {
    pub terms: MinerSuccessorTermsV3,
    pub verification_key_hex: String,
    pub signature_hex: String,
}
impl SignedMinerSuccessorsV3 {
    pub fn verify(&self, owner: &MLDSA87VerificationKey) -> io::Result<()> {
        self.terms.validate()?;
        let mut key = [0u8; 2592];
        let mut signature = [0u8; 4627];
        if self.verification_key_hex.len() != key.len() * 2 || self.signature_hex.len() != signature.len() * 2 {
            return Err(invalid("invalid miner successor proof width"));
        }
        faster_hex::hex_decode(self.verification_key_hex.as_bytes(), &mut key).map_err(io::Error::other)?;
        faster_hex::hex_decode(self.signature_hex.as_bytes(), &mut signature).map_err(io::Error::other)?;
        if key.as_slice() != owner.as_slice()
            || kaspa_hashes::blake2b_512_address_payload(owner.as_slice()) != self.terms.owner {
            return Err(invalid("miner successor permission is not signed by the native Original owner"));
        }
        kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(owner, &borsh::to_vec(&self.terms)?, MINER_SUCCESSOR_DOMAIN,
            &MLDSA87Signature::new(signature))
            .map_err(|_| invalid("invalid owner signature on finite miner successor scope"))
    }
}

pub(super) struct Permission {
    terms: MinerSuccessorTermsV3,
    message: Vec<u8>,
}
impl Permission {
    pub(super) fn pin(&self, directory: &Path) -> io::Result<()> {
        retain_once(directory, &format!("minimal-owner-successors-v3-{}", self.terms.worker_configuration), &self.message)
    }
    pub(super) fn permits(&self, native: &dyn ConsensusApi, tip: Hash64, epoch: u64, owner: &OwnerScopeV1) -> io::Result<bool> {
        if owner.profile != self.terms.profile
            || kaspa_hashes::blake2b_512_address_payload(&owner.owner) != self.terms.owner
            || !self.terms.scope.permits_version(native, tip, epoch, owner.profile, owner.lease, self.terms.version)? {
            return Ok(false);
        }
        let mut allowed = None;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if allowed.is_some() || state.last_point().is_none_or(|point| point.block != tip) {
                return Err(invalid("miner successor source is not the exact selected state"));
            }
            if kaspa_consensus_core::palw_fast_worker_v1::minimal_review::owner_scope(state, owner.claim)?.as_ref() != Some(owner) {
                allowed = Some(false); return Ok(());
            }
            let offer = state.minimal_review_original_offer(owner.claim)?
                .ok_or_else(|| invalid("miner successor Claim lost its accepted Job offer"))?;
            // owner_scope above already authenticates the retained Original
            // and projects its exact original block and registration identity.
            allowed = Some(offer.id() == owner.offer && offer.offer.lease == owner.lease
                && offer.offer.job.owner == owner.owner && offer.offer.network == owner.network
                && offer.offer.profile == owner.profile
                && (self.terms.scope.first_sequence..self.terms.scope.end_sequence_exclusive).contains(&offer.offer.cycle_sequence));
            Ok(())
        })?;
        kaspa_consensus_core::palw_fast_worker_v1::current(native, tip, epoch)?;
        allowed.ok_or_else(|| io::ErrorKind::WouldBlock.into())
    }
}

pub(super) fn read(root: &Path, params: &Params, cfg: &MinimalMinerSettingsV2, raw: &[u8], owner: &OwnerScopeV1, daa: u64)
    -> io::Result<Option<Permission>> {
    let Some(bytes) = optional_file(&root.join(MINER_SUCCESSOR_FILE), 32768)? else { return Ok(None) };
    let signed: SignedMinerSuccessorsV3 = serde_json::from_slice(&bytes)?;
    signed.terms.check_context(params, cfg, raw, daa)?;
    signed.verify(&MLDSA87VerificationKey::new(owner.owner))?;
    let message = borsh::to_vec(&signed.terms)?;
    Ok(Some(Permission { terms: signed.terms, message }))
}

#[cfg(test)]
mod tests;
