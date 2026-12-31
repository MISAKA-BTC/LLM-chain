//! Explicit consent for the new GC2 one-shot freeze authority. Old funding
//! bytes remain readable and never manufacture this separate authorization.
use super::{FUNDING_KEY, FundingPolicy, FundingRecord, FundingTerms, commitment, invalid, row_key};
use crate::{
    Hash64,
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    palw_state_v2::{PalwChainStateV2, qf1_terminal_court::TABLE},
    palw_tb1::publication::gc2::freeze_consent::{FREEZE_CONSENT_BYTES, FREEZE_CONSENT_VERSION},
};
use borsh::{BorshDeserialize, BorshSerialize};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use std::io;

pub const TAG_V2: &[u8; 8] = b"GC2DEAL2";
pub const FUNDING_V2_BYTES: usize = 8 + 66 + 712 + 8 * 4627;
pub const CONSENT_DOMAIN_V2: &[u8] = b"MISAKA/PALW/GC2/TB1/dealer-funding-consent/v2";
pub(in crate::palw_state_v2) const AUTHORIZATION_KEY: &[u8] = b"gc2/dealer-freeze-authorization/v1/";

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct FreezeFundingAuthorization {
    pub version: u16,
    pub protocol_profile: Hash64,
    pub reservation: Hash64,
    pub grant: Hash64,
    pub transaction: Hash64,
    pub accepted_block: Hash64,
    pub accepted_daa: u64,
    pub packet_commitment: Hash64,
}
impl FreezeFundingAuthorization {
    pub const WIRE_BYTES: usize = 2 + 6 * 64 + 8;
    pub(super) fn validate(&self) -> io::Result<()> {
        if self.version != FREEZE_CONSENT_VERSION
            || self.accepted_daa == u64::MAX
            || [self.protocol_profile, self.reservation, self.grant, self.transaction, self.accepted_block, self.packet_commitment]
                .contains(&Hash64::default())
        {
            return Err(invalid("invalid GC2 freeze funding authorization"));
        }
        Ok(())
    }
}
pub fn is_funding_payload(raw: &[u8]) -> bool {
    raw.starts_with(super::TAG) || raw.starts_with(TAG_V2)
}

pub(super) fn split(raw: &[u8]) -> io::Result<(Option<Hash64>, &[u8])> {
    if let Some(body) = raw.strip_prefix(super::TAG) {
        return Ok((None, body));
    }
    let body = raw.strip_prefix(TAG_V2).filter(|body| body.len() >= 66).ok_or_else(|| invalid("invalid GC2 funding envelope"))?;
    let profile = Hash64::from_bytes(body[..64].try_into().unwrap());
    let version = u16::from_le_bytes(body[64..66].try_into().unwrap());
    if profile == Hash64::default() || version != FREEZE_CONSENT_VERSION {
        return Err(invalid("unknown GC2 freeze funding consent"));
    }
    Ok((Some(profile), &body[66..]))
}

impl FundingTerms {
    pub fn consent_message_v2(
        &self,
        profile: Hash64,
        seat: usize,
        dealer: &MLDSA87VerificationKey,
        owner: &MLDSA87VerificationKey,
    ) -> io::Result<Hash64> {
        if profile == Hash64::default() || seat >= 4 {
            return Err(invalid("invalid GC2 funding consent scope"));
        }
        commitment(CONSENT_DOMAIN_V2, &(profile, FREEZE_CONSENT_VERSION, self, seat as u8, dealer.as_slice(), owner.as_slice()))
    }

    /// Eight signatures in seat order, dealer first then owner. The normal
    /// native verifier validates all keys, source UTXOs and original capacity.
    pub fn encode_funding_v2(&self, profile: Hash64, signatures: [&[u8; 4627]; 8]) -> io::Result<Vec<u8>> {
        if profile == Hash64::default() {
            return Err(invalid("missing GC2 full funding scope"));
        }
        let mut raw = Vec::new();
        raw.try_reserve_exact(FUNDING_V2_BYTES)
            .map_err(|_| io::Error::new(io::ErrorKind::WouldBlock, "GC2 funding packet allocation unavailable"))?;
        raw.extend_from_slice(TAG_V2);
        raw.extend_from_slice(profile.as_byte_slice());
        raw.extend_from_slice(&FREEZE_CONSENT_VERSION.to_le_bytes());
        BorshSerialize::serialize(self, &mut raw)?;
        for signature in signatures {
            raw.extend_from_slice(signature);
        }
        Ok(raw)
    }
}
impl FundingPolicy {
    pub fn check_freeze_consent_capacity(&self) -> io::Result<()> {
        let stage = &self.stage[4];
        if stage.units < 3
            || stage.envelope.max_payload_bytes < FREEZE_CONSENT_BYTES as u64
            || stage.verification_units < 3
            || self.admission.max_payload_bytes < FUNDING_V2_BYTES as u64
        {
            return Err(invalid("GC2 freeze capacity cannot hold preparation, close and 3-of-4 consent"));
        }
        Ok(())
    }
}

fn read(route: &PalwKernelRouteStateV1, reservation: Hash64) -> io::Result<Option<FreezeFundingAuthorization>> {
    let Some(raw) = route.aux.get(&(TABLE, row_key(AUTHORIZATION_KEY, reservation))) else { return Ok(None) };
    if raw.len() != FreezeFundingAuthorization::WIRE_BYTES {
        return Err(invalid("invalid fixed GC2 funding authorization length"));
    }
    let row: FreezeFundingAuthorization = borsh::from_slice(raw)?;
    row.validate()?;
    let profile = crate::palw_state_v2::gc2_protocol_profile::read(route)?
        .ok_or_else(|| invalid("GC2 freeze authority lacks full protocol checkpoint"))?;
    if profile.id()? != row.protocol_profile || profile.manifest.activation_daa > row.accepted_daa {
        return Err(invalid("GC2 freeze funding was not admitted under this full profile"));
    }
    let funding_raw = route
        .aux
        .get(&(TABLE, row_key(FUNDING_KEY, reservation)))
        .ok_or_else(|| invalid("GC2 freeze authorization lacks original funding record"))?;
    use crate::palw_native_resource_v1::{
        NativeDecodeErrorV1, NativeRetainedV1, preflight_native_value_v1, retain_native_value_decode_classified_v1,
    };
    preflight_native_value_v1::<FundingRecord>(funding_raw.as_slice(), funding_raw.len() as u64)?;
    let record: NativeRetainedV1<FundingRecord> =
        retain_native_value_decode_classified_v1(funding_raw, || borsh::from_slice(funding_raw)).map_err(|why| match why {
            NativeDecodeErrorV1::Resource(why) => io::Error::new(io::ErrorKind::WouldBlock, why.to_string()),
            NativeDecodeErrorV1::Decode(why) => why,
        })?;
    if row.reservation != reservation
        || record.terms.reservation != reservation
        || record.transaction != row.transaction
        || record.terms.grant != row.grant
    {
        return Err(invalid("GC2 freeze authorization changes original funding"));
    }
    Ok(Some(row))
}
impl PalwChainStateV2 {
    /// Retained opening only. The native publication owner must reauthenticate
    /// its original accepted transaction/body, keys and full profile.
    pub fn gc2_dealer_freeze_authorization(&self, reservation: Hash64) -> io::Result<Option<FreezeFundingAuthorization>> {
        let Some(route) = &self.kernel_route else { return Ok(None) };
        let row = read(route, reservation)?;
        if let Some(row) = row {
            let manifest = self.gc2_protocol_manifest()?.ok_or_else(|| invalid("GC2 funding has no retained full profile"))?;
            if manifest.contract_id().map_err(|_| invalid("invalid GC2 funding profile"))? != row.protocol_profile
                || manifest.activation_daa > row.accepted_daa
            {
                return Err(invalid("GC2 funding authorization differs from retained full profile"));
            }
        }
        Ok(row)
    }
}
pub(in crate::palw_state_v2) fn validate_snapshot(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    for ((table, key), _) in route
        .aux
        .range((TABLE, AUTHORIZATION_KEY.to_vec())..)
        .take_while(|((table, key), _)| *table == TABLE && key.starts_with(AUTHORIZATION_KEY))
    {
        let _ = table;
        let suffix = key
            .strip_prefix(AUTHORIZATION_KEY)
            .filter(|s| s.len() == 64)
            .ok_or_else(|| invalid("invalid GC2 funding authorization key"))?;
        read(route, Hash64::from_bytes(suffix.try_into().unwrap()))?.ok_or_else(|| invalid("missing GC2 funding authorization"))?;
    }
    Ok(())
}
crate::palw_native_resource_v1::native_struct!(FreezeFundingAuthorization;version,protocol_profile,reservation,grant,
    transaction,accepted_block,accepted_daa,packet_commitment);
crate::palw_native_resource_v1::wire::wire_struct!(FreezeFundingAuthorization;u16,Hash64,Hash64,Hash64,Hash64,Hash64,u64,Hash64);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_funding_does_not_grant_prospective_freeze_authority() {
        let old = [super::super::TAG.as_slice(), &[1, 2, 3]].concat();
        assert!(split(&old).unwrap().0.is_none());
        let mut new = TAG_V2.to_vec();
        new.extend_from_slice(Hash64::from_u64_word(2).as_byte_slice());
        new.extend_from_slice(&1u16.to_le_bytes());
        assert_eq!(split(&new).unwrap().0, Some(Hash64::from_u64_word(2)));
        new[72] = 2;
        assert!(split(&new).is_err());
        assert_eq!(FreezeFundingAuthorization::WIRE_BYTES, 394);
    }
}
