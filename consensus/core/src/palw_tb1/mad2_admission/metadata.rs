//! Off-chain, display-only approval for an already selected model.
//! No carrier, consensus transition or mining entitlement is produced here.
//! A packet's own Scope is untrusted. Always rebuild it from the selected ledger
//! and check chain ancestry before displaying its contents.
use crate::{
    Hash64,
    config::params::Params,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{mad2_authority, mad2_quorum, panel_reply_carrier::PANEL_REPLY_KEY_BYTES},
};
#[cfg(test)]
use libcrux_ml_dsa::ml_dsa_87;
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};
use serde::{Deserialize, Serialize};
use sha3::{Digest, Sha3_512};
use std::io;

mod png;
#[cfg(test)]
mod selected_tests;
#[cfg(test)]
mod tests;

pub const SIGN_DOMAIN: &[u8] = b"MISAKA/MAD2/MODEL_METADATA/ballot/v1";
const QUORUM_DOMAIN: &[u8] = b"MISAKA/MAD2/MODEL_METADATA/quorum/v1";
pub const MAX_PNG_BYTES: usize = 128 * 1024;
pub const MAX_BUNDLE_BYTES: usize = 1024 * 1024;
/// Display revisions use disjoint DAA intervals, independent of consensus deadlines.
pub const REVISION_DAA: u64 = 86_400;

fn invalid(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, borsh::BorshSerialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Scope {
    pub genesis: Hash64,
    pub network: Hash64,
    pub model: Hash64,
    pub artifact_root: Hash64,
    pub registration_ref: Option<Hash64>,
    pub decision_block: Option<Hash64>,
    pub authority: Hash64,
    pub roster: Hash64,
    pub policy: Hash64,
    pub policy_version: u64,
    pub generation: u64,
    pub service_until_exclusive: u64,
    pub anchor: Hash64,
    pub anchor_daa: u64,
    // Authenticated by the roster marker. Do not sign an encoding of the hex strings.
    #[borsh(skip)]
    pub keys_hex: Vec<String>,
}

impl Scope {
    pub fn from_selected(state: &PalwChainStateV2, params: &Params, model: Hash64) -> io::Result<Option<Self>> {
        let point = state.last_point().ok_or_else(|| invalid("missing metadata selected point"))?;
        Self::at_anchor(state, params, model, point.block, point.daa_score)
    }

    /// Caller authenticates the anchor header and verifies the selected chain
    /// order enrollment/decision <= anchor <= selected parent.
    pub fn at_anchor(
        state: &PalwChainStateV2,
        params: &Params,
        model: Hash64,
        anchor: Hash64,
        anchor_daa: u64,
    ) -> io::Result<Option<Self>> {
        let point = state.last_point().ok_or_else(|| invalid("missing metadata selected point"))?;
        let daa = point.daa_score;
        let cut = params.palw_current_protocol_cut();
        if anchor_daa > daa
            || (anchor == point.block && daa != anchor_daa)
            || !params.palw_current_protocol_active_at(anchor_daa)
            || !params.palw_common_admission_active_at(anchor_daa)
            || !state.model_authorized_at_cut(model, daa, cut)
            || state.moe3_market(model).is_none()
        {
            return Ok(None);
        }
        let Some(profile) = state.model_governance_profile_at(params, daa) else { return Ok(None) };
        let Some(authority) = state.mad2_admission_authority() else { return Ok(None) };
        if profile.policy_id != authority.policy || daa >= profile.service_until_exclusive {
            return Ok(None);
        }
        let class = state.class(&model).ok_or_else(|| invalid("missing metadata model"))?;
        if class.registered_daa > anchor_daa {
            return Ok(None);
        }
        let artifact_root = class.artifact_root;
        let (registration_ref, decision_block) = match state.effective_admission_receipt_at_cut(model, daa, cut) {
            Some((block, decision))
                if decision.yes
                    && decision.proposal.model == model
                    && decision.proposal.artifact_root == artifact_root
                    && state.common_admission_conflict(decision.anchor).is_none() =>
            {
                (Some(decision.proposal.registration_ref), Some(block))
            }
            Some(_) => return Ok(None),
            // After the current protocol cut, authorization without a decision
            // requires the native genesis row matching this class and artifact.
            None => (None, None),
        };
        let (generation, _, _, service_until_exclusive) =
            state.mad2_generation(authority.block).ok_or_else(|| invalid("missing metadata generation"))?;
        let opening = state.mad2_generation_opening(authority.block).ok_or_else(|| invalid("missing metadata roster"))?;
        let genesis = params.genesis.hash;
        let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(genesis));
        let keys_hex = opening_keys(&opening, network, generation, authority)?;
        Ok(Some(Self {
            genesis,
            network,
            model,
            artifact_root,
            registration_ref,
            decision_block,
            authority: authority.block,
            roster: Hash64::from_bytes(authority.marker),
            policy: authority.policy,
            policy_version: authority.version,
            generation,
            service_until_exclusive,
            anchor,
            anchor_daa,
            keys_hex,
        }))
    }

    fn keys(&self) -> io::Result<Vec<[u8; PANEL_REPLY_KEY_BYTES]>> {
        let n = self.keys_hex.len();
        if n < 4 || !(n - 1).is_multiple_of(3) || n > MAX_BUNDLE_BYTES / (2 * PANEL_REPLY_KEY_BYTES) {
            return Err(invalid("invalid metadata roster size"));
        }
        let keys: Vec<[u8; PANEL_REPLY_KEY_BYTES]> = self.keys_hex.iter().map(|key| parse_hex(key)).collect::<io::Result<_>>()?;
        let marker = mad2_authority::roster_marker(
            self.network.as_bytes(),
            self.generation,
            ((n - 1) / 3) as u32,
            keys.iter().map(|k| k.as_slice()),
        );
        if marker != self.roster.as_bytes() || keys.iter().collect::<std::collections::BTreeSet<_>>().len() != n {
            return Err(invalid("invalid metadata roster opening"));
        }
        Ok(keys)
    }
}

// The native opening starts with the assignment terms and ends in the
// enrollment's bond consents. Only ballot keys belong to the display roster.
fn opening_keys(
    opening: &[u8],
    network: Hash64,
    generation: u64,
    authority: mad2_authority::AdmissionAuthorityReceipt,
) -> io::Result<Vec<String>> {
    const PREFIX: usize = 64 + 8 + 8 + 4;
    let error = || invalid("invalid selected metadata assignment");
    let head = opening.first_chunk::<PREFIX>().ok_or_else(error)?;
    let epoch = u64::from_be_bytes(head[72..80].try_into().unwrap());
    let f = u32::from_be_bytes(head[80..84].try_into().unwrap());
    let count = (f as usize).checked_mul(3).and_then(|v| v.checked_add(1)).ok_or_else(error)?;
    if epoch != generation || count > MAX_BUNDLE_BYTES / (2 * PANEL_REPLY_KEY_BYTES) {
        return Err(error());
    }
    let terms = opening.get(..PREFIX + count * PANEL_REPLY_KEY_BYTES).ok_or_else(error)?;
    if mad2_authority::decode_terms(terms, network.as_bytes()) != Some((authority.marker, authority.policy, authority.version)) {
        return Err(error());
    }
    Ok(terms[PREFIX..].chunks_exact(PANEL_REPLY_KEY_BYTES).map(faster_hex::hex_string).collect())
}

fn parse_hex<const N: usize>(value: &str) -> io::Result<[u8; N]> {
    let mut raw = [0; N];
    if value.len() != N * 2
        || value.bytes().any(|v| v.is_ascii_uppercase())
        || faster_hex::hex_decode(value.as_bytes(), &mut raw).is_err()
    {
        return Err(invalid("invalid metadata hex"));
    }
    Ok(raw)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Draft {
    pub scope: Scope,
    pub revision: u64,
    pub valid_from_daa: u64,
    pub valid_until_daa_exclusive: u64,
    pub name: String,
    pub symbol: String,
    pub description: String,
    pub image_png_hex: String,
}

impl Draft {
    fn decode_image_hex(&self) -> io::Result<Vec<u8>> {
        let value = &self.image_png_hex;
        if value.len() > 2 * MAX_PNG_BYTES || !value.len().is_multiple_of(2) || value.bytes().any(|v| v.is_ascii_uppercase()) {
            return Err(invalid("invalid metadata image length or encoding"));
        }
        let mut bytes = vec![0; value.len() / 2];
        faster_hex::hex_decode(value.as_bytes(), &mut bytes).map_err(|_| invalid("invalid metadata image hex"))?;
        Ok(bytes)
    }

    /// For RPC rendering only, after successful verification of this exact,
    /// unchanged packet. Does not repeat the PNG format or inflation checks.
    pub fn display_image(&self) -> io::Result<(Vec<u8>, Hash64)> {
        let bytes = self.decode_image_hex()?;
        let digest = Hash64::from_bytes(Sha3_512::digest(&bytes).into());
        Ok((bytes, digest))
    }

    pub fn image_png(&self) -> io::Result<Vec<u8>> {
        let bytes = self.decode_image_hex()?;
        png::validate(&bytes)?;
        Ok(bytes)
    }

    pub fn image_digest(&self) -> io::Result<Hash64> {
        Ok(Hash64::from_bytes(Sha3_512::digest(self.image_png()?).into()))
    }

    /// A signer reserves this key before signing. Changing the anchor,
    /// enrollment, image, or validity subinterval cannot authorize a second vote.
    pub fn vote_key(&self) -> io::Result<Hash64> {
        let s = &self.scope;
        let key = borsh::to_vec(&(s.genesis, s.network, s.model, s.generation, self.revision))?;
        Ok(Hash64::from_bytes(
            Sha3_512::new().chain_update(b"MISAKA/MAD2/MODEL_METADATA/vote-key/v1").chain_update(key).finalize().into(),
        ))
    }

    pub fn ballot(&self) -> io::Result<[u8; 64]> {
        self.scope.keys()?;
        self.checked_ballot()
    }

    fn checked_ballot(&self) -> io::Result<[u8; 64]> {
        if self.scope.registration_ref.is_some() != self.scope.decision_block.is_some()
            || self.revision != self.valid_from_daa / REVISION_DAA + 1
            || self.valid_from_daa < self.scope.anchor_daa
            || self.valid_from_daa >= self.valid_until_daa_exclusive
            || self.valid_until_daa_exclusive > self.revision.saturating_mul(REVISION_DAA)
            || self.valid_until_daa_exclusive > self.scope.service_until_exclusive
        {
            return Err(invalid("invalid metadata revision or validity window"));
        }
        let plain = |s: &str| {
            s.trim() == s
                && !s.contains("://")
                && !s.chars().any(|c| {
                    c.is_control()
                        || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
                })
        };
        if !(1..=96).contains(&self.name.len())
            || !plain(&self.name)
            || !(1..=16).contains(&self.symbol.len())
            || !self.symbol.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            || self.description.len() > 512
            || !plain(&self.description)
        {
            return Err(invalid("invalid metadata display text"));
        }
        let message = borsh::to_vec(&(
            &self.scope,
            self.revision,
            self.valid_from_daa,
            self.valid_until_daa_exclusive,
            &self.name,
            &self.symbol,
            &self.description,
            "image/png",
            self.image_digest()?,
        ))?;
        Ok(Sha3_512::new().chain_update(SIGN_DOMAIN).chain_update(message).finalize().into())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Vote {
    pub slot: u32,
    pub signature_hex: String,
}

impl Vote {
    pub fn verify(&self, draft: &Draft) -> io::Result<()> {
        let keys = draft.scope.keys()?;
        let key = keys.get(self.slot as usize).ok_or_else(|| invalid("unknown metadata seat"))?;
        let signature = MLDSA87Signature::new(parse_hex(&self.signature_hex)?);
        misaka_pq_auth::ml87::verify_portable(&MLDSA87VerificationKey::new(*key), &draft.checked_ballot()?, SIGN_DOMAIN, &signature)
            .map_err(|_| invalid("invalid metadata signature"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Bundle {
    pub draft: Draft,
    pub votes: Vec<Vote>,
}

impl Bundle {
    pub fn decode(json: &[u8]) -> io::Result<Self> {
        if json.len() > MAX_BUNDLE_BYTES {
            return Err(invalid("oversized metadata bundle"));
        }
        serde_json::from_slice(json).map_err(|_| invalid("invalid metadata bundle JSON"))
    }

    /// Verifies the ordered strict quorum for an independently selected scope.
    /// The assembler can check a future packet at its own start DAA. Readers
    /// must always supply the current selected parent DAA.
    pub fn verify(&self, selected: &Scope, daa: u64) -> io::Result<Hash64> {
        if selected != &self.draft.scope
            || daa < self.draft.valid_from_daa
            || daa >= self.draft.valid_until_daa_exclusive
            || self.votes.len() > selected.keys_hex.len()
        {
            return Err(invalid("metadata outside selected scope"));
        }
        let keys = selected.keys()?;
        let ballot = self.draft.checked_ballot()?;
        let signatures = self
            .votes
            .iter()
            .map(|v| parse_hex::<{ crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN }>(&v.signature_hex))
            .collect::<io::Result<Vec<_>>>()?;
        let rows = self.votes.iter().zip(&signatures).map(|(vote, signature)| (vote.slot, signature.as_slice()));
        mad2_quorum::verify_ordered_signatures(keys.len(), |slot| keys.get(slot), rows, ballot, SIGN_DOMAIN, QUORUM_DOMAIN)
            .map(Hash64::from_bytes)
            .ok_or_else(|| invalid("invalid metadata quorum"))
    }
}
