//! Claim-specific consent to reserve a G14 verification lot (RFC-0012 §10.1).
use crate::{
    Hash64,
    palw_state_v2::{PalwBondKeyV2, PalwChainStateV2},
    palw_tb1::panel_reply_carrier::{PanelReplayDuty, actor_id},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};
use borsh::{BorshDeserialize, BorshSerialize};
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87Signature, MLDSA87VerificationKey};
use sha3::{Digest, Sha3_512};

const TAG: &[u8; 8] = b"G14LOT01";
pub const DOMAIN: &[u8] = b"MISAKA/G14/full-replay/bond-liability/v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Responsibility {
    pub chain: [u8; 64],
    pub profile: Hash64,
    pub claim: Hash64,
    pub original_block: Hash64,
    pub execution: Hash64,
    pub model: Hash64,
    pub certificate: Hash64,
    pub duty: [u8; 64],
    pub actor: Hash64,
    pub bond: PalwBondKeyV2,
    pub lot: u64,
    pub cap: u64,
    pub until_exclusive: u64,
}

impl Responsibility {
    /// Tag, nine 64-byte identities, bond outpoint, lot/cap/deadline, key and two signatures.
    pub const PAYLOAD_BYTES: usize = TAG.len()
        + 9 * 64
        + (64 + 4)
        + 3 * 8
        + crate::mldsa87_primitives::MLDSA87_PUBKEY_LEN
        + 2 * crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN;

    pub fn message(&self, approval_key: &MLDSA87VerificationKey, bond_key: &MLDSA87VerificationKey) -> [u8; 64] {
        Sha3_512::new()
            .chain_update(DOMAIN)
            .chain_update(borsh::to_vec(self).expect("fixed responsibility encoding"))
            .chain_update(approval_key.as_slice())
            .chain_update(bond_key.as_slice())
            .finalize()
            .into()
    }

    pub fn payload(&self, key: &MLDSA87VerificationKey, approval: &MLDSA87Signature, owner: &MLDSA87Signature) -> Vec<u8> {
        let terms = borsh::to_vec(self).expect("fixed responsibility encoding");
        [TAG.as_slice(), &terms, key.as_slice(), approval.as_slice(), owner.as_slice()].concat()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VerifiedConsent(pub(crate) Responsibility, pub(crate) Option<crate::palw_tb1::fast_court_consent::VerifiedDutyConsentV1>);

/// Untrusted producer routing only. A valid lot binds exactly one claim
/// and one reply actor, including inside a FastCourt wrapper. Never use
/// this in place of verifying the draw, native signatures and extension.
pub fn template_claim_actor(payload: &[u8]) -> Option<(Hash64, Hash64)> {
    let raw = crate::palw_tb1::fast_court_consent::legacy_payload(payload).ok()?;
    if raw.len() != Responsibility::PAYLOAD_BYTES {
        return None;
    }
    let mut bytes = raw.strip_prefix(TAG)?;
    let terms = Responsibility::deserialize(&mut bytes).ok()?;
    Some((terms.claim, terms.actor))
}

pub fn verify(
    state: &PalwChainStateV2,
    draw: &PanelReplayDuty,
    transactions: &[Transaction],
) -> Result<VerifiedConsent, &'static str> {
    let mut found = None;
    for tx in transactions.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE) {
        let payload = crate::palw_tb1::fast_court_consent::legacy_payload(&tx.payload)?;
        if let Some(body) = payload.strip_prefix(TAG) {
            if found.replace((&tx.payload, body)).is_some() {
                return Err("duplicate G14 responsibility");
            }
        }
    }
    let (outer, mut bytes) = found.ok_or("missing G14 responsibility")?;
    let terms = Responsibility::deserialize(&mut bytes).map_err(|_| "invalid G14 responsibility")?;
    if draw.selected.as_slice() != [terms.actor]
        || terms.chain != draw.chain
        || terms.claim != draw.original
        || terms.original_block != draw.original_block
        || terms.duty != draw.duty
        || terms.certificate != draw.certificate
        || terms.lot == 0
        || terms.cap == 0
        || terms.until_exclusive < draw.deadline
    {
        return Err("G14 responsibility differs from selected replay");
    }
    let (public, rest) = bytes.split_first_chunk().ok_or("short G14 approval key")?;
    let key = MLDSA87VerificationKey::new(*public);
    if actor_id(&key) != terms.actor {
        return Err("G14 signer differs from selected actor");
    }
    let record = state.bond(&terms.bond).ok_or("missing G14 responsibility bond")?;
    let owner = MLDSA87VerificationKey::new(record.pubkey.as_slice().try_into().map_err(|_| "invalid bond key")?);
    let (approval, owner_sig) = rest.split_first_chunk().ok_or("short G14 responsibility signature")?;
    let owner_sig = owner_sig.try_into().map_err(|_| "invalid bond consent length")?;
    let message = terms.message(&key, &owner);
    ml_dsa_87::verify(&key, &message, DOMAIN, &MLDSA87Signature::new(*approval))
        .map_err(|_| "invalid G14 responsibility signature")?;
    ml_dsa_87::verify(&owner, &message, DOMAIN, &MLDSA87Signature::new(owner_sig)).map_err(|_| "invalid G14 bond consent")?;
    let ms = match state.fast_final_cycle_terms(terms.claim).map_err(|_| "invalid native FastCourt contract")? {
        Some((cycle, registration)) => {
            let consent = crate::palw_tb1::fast_court_consent::verify(state, outer, Some(&key))?;
            let scoped = consent.terms();
            scoped.check_cycle(cycle, registration, terms.claim)?;
            if (scoped.role, scoped.actor, scoped.bond, scoped.lot, scoped.principal)
                != (crate::palw_tb1::fast_court_consent::DutyRoleV1::Panel, terms.actor, terms.bond, terms.lot, terms.cap)
            {
                return Err("FastCourt PANEL extension differs from its actual native lot");
            }
            Some(consent)
        }
        None => {
            if crate::palw_tb1::fast_court_consent::role(outer).is_some() {
                return Err("legacy PANEL responsibility cannot gain an ms extension");
            }
            None
        }
    };
    Ok(VerifiedConsent(terms, ms))
}

/// Some-only network schedule. Every field is part of the consensus identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub from_daa: u64,
    pub panel_principal: u64,
    /// Reserved for the native registration lifetime.
    pub registrant_principal: u64,
    pub miner_cap: u64,
    pub max_review_daa: u64,
    pub unwind_units: u32,
    pub service_period_daa: u64,
}

impl Policy {
    pub fn period(self, daa: u64) -> Option<u64> {
        daa.checked_sub(self.from_daa)?.checked_div(self.service_period_daa)
    }

    pub fn id(self) -> Hash64 {
        Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/BMR1/public-policy/v1")
                .chain_update(borsh::to_vec(&self).expect("fixed policy encoding"))
                .finalize()
                .into(),
        )
    }
}

/// Extract only fixed-size data for the fold. The Court owner independently
/// authenticates the Original, approval or evidence before its transition.
pub fn candidate_inputs(
    state: &PalwChainStateV2,
    block: &crate::block::Block,
) -> (Option<Hash64>, Option<VerifiedConsent>, Option<Hash64>) {
    use crate::palw_tb1::{qf1_original_carrier::Qf1OriginalCarrier, qf1_terminal_carrier::Qf1TerminalCarrier};
    let execution = Qf1OriginalCarrier::from_block(block).ok().map(|original| {
        Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/QF1/execution/v1").chain_update(original.body).finalize().into())
    });
    let consent = block
        .transactions
        .iter()
        .filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE)
        .filter_map(|tx| crate::palw_tb1::fast_court_consent::legacy_payload(&tx.payload).ok()?.strip_prefix(TAG))
        .next()
        .and_then(|body| Responsibility::deserialize(&mut &body[..]).ok())
        .and_then(|terms| state.qf1_panel_draw(terms.claim))
        .and_then(|draw| verify(state, &draw, &block.transactions).ok());
    let evidence = Qf1TerminalCarrier::filing_from_block(block).ok().map(|(_, tx)| {
        Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/QF1/evidence/v1").chain_update(&tx.payload).finalize().into())
    });
    (execution, consent, evidence)
}

/// Opens a previously signed reporter commitment alongside the actual Court
/// disclosure. Only the bond that paid for the disclosure can claim this route.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct FinderOpening {
    pub reporter: PalwBondKeyV2,
    pub miner_salt: [u8; 32],
    pub panel_salt: [u8; 32],
}

impl FinderOpening {
    const TAG: &'static [u8; 8] = b"QF1FND01";
    pub fn payload(&self) -> Vec<u8> {
        [Self::TAG.as_slice(), &borsh::to_vec(self).expect("fixed finder opening")].concat()
    }
    pub fn from_block(block: &crate::block::Block) -> Option<Self> {
        let mut rows = block
            .transactions
            .iter()
            .filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE)
            .filter_map(|tx| tx.payload.strip_prefix(Self::TAG));
        let opening = borsh::from_slice(rows.next()?).ok()?;
        rows.next().is_none().then_some(opening)
    }
}

/// The Original verifier checks this exact reference against the signed close.
pub fn original_funding(state: &PalwChainStateV2, block: &crate::block::Block) -> Option<(Hash64, Option<u64>)> {
    use crate::palw_model_market_v1::moe2::award_reference::Moe2AwardReference;
    let id = Moe2AwardReference::from_transactions(block.transactions.iter()).ok()?.reservation;
    let accepted = state.bond_budget().and_then(|book| book.claim_row(&id)).map(|row| row.accepted_daa);
    Some((id, accepted))
}

/// Case identifier signed by the opening quorum, then referenced by every
/// rejection and retirement ballot for this opening generation.
pub fn public_case_id(network: [u8; 64], policy: Policy, terms: &crate::palw_tb1::mad2_admission::review::Terms) -> Hash64 {
    let opening = (terms.model, terms.artifact, terms.parent, terms.predecessor, terms.sequence, terms.deadline);
    Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(b"MISAKA/BMR1/public-case/v1")
            .chain_update(network)
            .chain_update(policy.id().as_bytes())
            .chain_update(borsh::to_vec(&opening).expect("fixed case scope"))
            .finalize()
            .into(),
    )
}
