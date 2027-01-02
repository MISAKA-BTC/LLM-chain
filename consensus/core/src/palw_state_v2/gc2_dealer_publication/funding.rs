//! Reauthenticate the original GC2DEAL2 consent from native accepted history.
//! A retained authorization row is an opening, never publication authority.
use super::Gc2DealerContext;
use crate::{
    Hash64,
    acceptance_data::AcceptanceData,
    api::ConsensusApi,
    block::Block,
    mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN},
    palw_gc2::profile::{Gc2Profile, HistoryLimits},
    palw_native_resource_v1::NativeDecodeErrorV1,
    palw_state_v2::{
        PalwChainStateV2,
        gc2_dealer_funding::consent::{CONSENT_DOMAIN_V2, FUNDING_V2_BYTES, TAG_V2},
        gc2_dealer_funding::{FreezeFundingAuthorization, FundingTerms},
        gc2_dealer_reader::DealerGrant,
    },
    palw_tb1::{publication::gc2::freeze_consent::FREEZE_CONSENT_VERSION, verify_accepted_body},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
};
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};
use sha3::{Digest, Sha3_512};
use std::io;

const FUNDING_TERMS_BYTES: usize = FUNDING_V2_BYTES - 8 - 66 - 8 * MLDSA87_SIGNATURE_LEN;
const PACKET_DOMAIN: &[u8] = b"MISAKA/PALW/GC2/TB1/dealer-funding-packet/v2";

/// A bounded lookup request only. The source can be a merged block rather
/// than the block whose transition actually accepted the transaction.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FundingSource {
    pub source_block: Hash64,
    pub transaction_index: u32,
}
impl FundingSource {
    /// Fixed lookup only, shared by PLAN2 and DEAL2 native recovery.
    pub fn accepted(acceptance: &AcceptanceData, transaction: Hash64, limits: HistoryLimits) -> io::Result<Self> {
        locate_source(acceptance, transaction, limits)
    }
}

/// The original funding consent has been reauthenticated. This does not
/// authenticate VSS qualification, a freeze, or any right to publish a share.
/// It deliberately has no deserializer or constructor from retained rows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VerifiedDealerFunding {
    authorization: FreezeFundingAuthorization,
    original_parent: Hash64,
    source: FundingSource,
}
impl VerifiedDealerFunding {
    pub fn authorization(&self) -> &FreezeFundingAuthorization {
        &self.authorization
    }
    pub fn original_parent(&self) -> Hash64 {
        self.original_parent
    }
    pub fn source(&self) -> FundingSource {
        self.source
    }
}

impl Gc2DealerContext {
    /// The native owner must preflight and retain the acceptance data before
    /// decoding it, using the installed profile's original history limits.
    pub fn funding_source(&self, acceptance: &AcceptanceData) -> io::Result<FundingSource> {
        locate_source(acceptance, self.authorization().transaction, self.profile().manifest().history)
    }

    /// Both `acceptance` and `source` must come from bounded native readers.
    /// The native owner pins their view, verifies the accepting block's UTXO
    /// status, and binds `original_parent` to its committed wrapped state root.
    /// This restoration is at terms.parent, not a current-tip bond lookup.
    /// Missing history remains retryable; raw retained rows grant no authority.
    pub fn verify_funding_origin(
        &self,
        native: &dyn ConsensusApi,
        original_parent: &PalwChainStateV2,
        acceptance: &AcceptanceData,
        source: &Block,
    ) -> io::Result<VerifiedDealerFunding> {
        let terms = self.terms();
        let accepting_parent =
            native.get_selected_parent_hash(self.authorization().accepted_block).map_err(|why| pending(why.to_string()))?;
        if original_parent.last_point().map(|point| point.block) != Some(accepting_parent) {
            return Err(pending("GC2 original funding parent state is unavailable"));
        }
        let mut owners: [MLDSA87VerificationKey; 4] = std::array::from_fn(|_| MLDSA87VerificationKey::new([0; MLDSA87_PUBKEY_LEN]));
        let mut operators = [Hash64::default(); 4];
        for (seat, bond) in terms.bonds.iter().enumerate() {
            let row = original_parent.bond(bond).ok_or_else(|| invalid("GC2 original funding bond is absent"))?;
            if terms.bonds[..seat].contains(bond)
                || row.operator_id == Hash64::default()
                || operators[..seat].contains(&row.operator_id)
            {
                return Err(invalid("GC2 original funding repeats a responsibility owner"));
            }
            operators[seat] = row.operator_id;
            owners[seat] = MLDSA87VerificationKey::new(
                row.pubkey.as_slice().try_into().map_err(|_| invalid("GC2 original funding owner key has invalid width"))?,
            );
        }
        let conditional =
            self.plan_authorization().filter(|p| super::super::gc2_dealer_lifecycle::plan2::uses_conditional_funding(p.version));
        if let Some(plan) = conditional {
            if !native.palw_gc2_checked_ancestor_v1(plan.accepted_block, terms.parent)? {
                return Err(invalid("GC2 funding original plan was not selected at its signed source parent"));
            }
            super::super::gc2_dealer_lifecycle::source_parent::check_original_bonds(
                native,
                source.hash(),
                original_parent,
                &terms.bonds,
            )?;
        }
        authenticate(
            native,
            conditional.is_some(),
            self.profile(),
            self.parent(),
            self.grant(),
            terms,
            self.authorization(),
            acceptance,
            source,
            &owners,
        )
    }
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}
fn pending(reason: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, reason)
}

fn locate_source(acceptance: &AcceptanceData, transaction: Hash64, limits: HistoryLimits) -> io::Result<FundingSource> {
    if acceptance.len() > limits.max_merge_groups as usize {
        return Err(pending("GC2 funding acceptance exceeds its original group bound"));
    }
    let mut remaining = limits.max_accepted_transactions as usize;
    let mut found = None;
    for group in acceptance {
        remaining = remaining
            .checked_sub(group.accepted_transactions.len())
            .ok_or_else(|| pending("GC2 funding acceptance exceeds its original transaction bound"))?;
        for entry in &group.accepted_transactions {
            if entry.transaction_id != transaction {
                continue;
            }
            if found.is_some() || group.block_hash == Hash64::default() || entry.index_within_block == 0 {
                return Err(invalid("GC2 funding has an ambiguous or non-carrier acceptance position"));
            }
            found = Some(FundingSource { source_block: group.block_hash, transaction_index: entry.index_within_block });
        }
    }
    found.ok_or_else(|| invalid("GC2 funding transaction was not accepted at its recorded point"))
}

#[allow(clippy::too_many_arguments)]
fn authenticate(
    native: &dyn ConsensusApi,
    conditional: bool,
    profile: Gc2Profile,
    selected: Hash64,
    grant: &DealerGrant,
    terms: &FundingTerms,
    authorization: &FreezeFundingAuthorization,
    acceptance: &AcceptanceData,
    source: &Block,
    owners: &[MLDSA87VerificationKey; 4],
) -> io::Result<VerifiedDealerFunding> {
    if authorization.version != FREEZE_CONSENT_VERSION
        || authorization.protocol_profile != profile.id()
        || !profile.active_at(authorization.accepted_daa)
        || authorization.reservation != terms.reservation
        || authorization.grant != terms.grant
        || terms.grant != grant.round.authorization
        || terms.reservation != grant.reserved_capacity
        || [authorization.accepted_block, authorization.transaction, authorization.packet_commitment, terms.parent]
            .contains(&Hash64::default())
    {
        return Err(invalid("GC2 funding opening differs from its original contract"));
    }
    let header = native.get_header(authorization.accepted_block).map_err(|why| pending(why.to_string()))?;
    if header.hash != authorization.accepted_block
        || crate::hashing::header::hash(&header) != authorization.accepted_block
        || header.daa_score != authorization.accepted_daa
        || header.blue_score >= grant.exchange_from_blue
        || header.daa_score >= grant.round.release_from_daa
    {
        return Err(invalid("GC2 funding opening differs from its actual acceptance header"));
    }
    // These APIs are the native semantic-history readers. A missing accepted
    // GC2 sidecar cannot be replaced with a raw GHOSTDAG parent.
    let parent = native.get_selected_parent_hash(authorization.accepted_block).map_err(|why| pending(why.to_string()))?;
    let position = locate_source(acceptance, authorization.transaction, profile.manifest().history)?;
    super::super::gc2_dealer_lifecycle::source_parent::verify(native, conditional, position.source_block, terms.parent, parent)?;
    if !native.is_chain_ancestor_of(authorization.accepted_block, selected).map_err(|why| pending(why.to_string()))? {
        return Err(invalid("GC2 funding is outside its original selected history"));
    }
    verify_accepted_body(source, position.source_block).map_err(|why| match why {
        NativeDecodeErrorV1::Decode(()) => invalid("GC2 funding source body commitment differs"),
        NativeDecodeErrorV1::Resource(why) => pending(why.to_string()),
    })?;
    let transaction = source
        .transactions
        .get(position.transaction_index as usize)
        .filter(|tx| tx.id_is_current() && tx.id() == authorization.transaction)
        .ok_or_else(|| invalid("GC2 funding acceptance index differs from its source transaction"))?;
    if transaction.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE || transaction.inputs.is_empty() {
        return Err(invalid("GC2 funding source is not an ordinary lifecycle carrier"));
    }
    verify_packet(&transaction.payload, profile.id(), terms, grant, owners, authorization.packet_commitment)?;
    Ok(VerifiedDealerFunding { authorization: *authorization, original_parent: terms.parent, source: position })
}

// Identical to Borsh serialization of the original payload Vec<u8>, without
// allocating another copy of the signed packet during historical recovery.
fn packet_commitment(packet: &[u8]) -> io::Result<Hash64> {
    let length = u32::try_from(packet.len()).map_err(|_| invalid("GC2 funding payload length overflows"))?;
    Ok(Hash64::from_bytes(
        Sha3_512::new().chain_update(PACKET_DOMAIN).chain_update(length.to_le_bytes()).chain_update(packet).finalize().into(),
    ))
}

fn verify_packet(
    packet: &[u8],
    profile: Hash64,
    terms: &FundingTerms,
    grant: &DealerGrant,
    owners: &[MLDSA87VerificationKey; 4],
    expected_packet: Hash64,
) -> io::Result<()> {
    if packet.len() != FUNDING_V2_BYTES
        || &packet[..8] != TAG_V2
        || &packet[8..72] != profile.as_byte_slice()
        || u16::from_le_bytes(packet[72..74].try_into().unwrap()) != FREEZE_CONSENT_VERSION
        || packet_commitment(packet)? != expected_packet
    {
        return Err(invalid("GC2 funding packet differs from its exact new-format commitment"));
    }
    let end = 74 + FUNDING_TERMS_BYTES;
    let actual: FundingTerms =
        borsh::from_slice(&packet[74..end]).map_err(|_| invalid("GC2 original funding terms have invalid extent"))?;
    if actual != *terms {
        return Err(invalid("GC2 source funding changes the retained original terms"));
    }
    let dealers = grant.holder_verification_keys();
    let mut signatures = &packet[end..];
    for (seat, (dealer, owner)) in dealers.iter().zip(owners).enumerate() {
        let message = terms.consent_message_v2(profile, seat, dealer, owner)?;
        for key in [dealer, owner] {
            let (signature, rest) = signatures
                .split_first_chunk::<MLDSA87_SIGNATURE_LEN>()
                .ok_or_else(|| invalid("GC2 original funding consent is truncated"))?;
            signatures = rest;
            misaka_pq_auth::ml87::verify_portable(key, message.as_byte_slice(), CONSENT_DOMAIN_V2, &MLDSA87Signature::new(*signature))
                .map_err(|_| invalid("GC2 original owner or dealer funding signature is invalid"))?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "funding_tests.rs"]
mod tests;
