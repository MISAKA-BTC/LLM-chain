//! Fixed dealer approvals and shared publication source frames. Only the
//! selected state can identify a funded phase or an already paid opening.
use super::{SIG, Usage, common, count, invalid, seats, take};
use crate::{
    palw_state_v2::{gc2_dealer_funding as funding, gc2_dealer_lifecycle::plan2, gc2_dealer_publication::Gc2PublicationReference},
    palw_tb1::{Tb1Field, publication::gc2::freeze_consent as freeze},
};
use std::io;

pub(super) fn price(payload: &[u8]) -> io::Result<Option<Usage>> {
    if payload.starts_with(crate::palw_gc2::certificate::MAGIC) {
        // A selected C1 is not the unsigned CERT reference below.
        // with_certificate_assignment reopens the retained PLAN/DEAL
        // and paid Ready qualification before checking any panel vote.
        // Reject before decoding vectors, even if enrollment has ended.
        super::super::activation::funded_qualification_floor()?;
        // A smaller floor alone could not price the subsequent freeze,
        // releases and all votes. Never fall through to a generic codec.
        return Err(invalid());
    }
    let cost = if plan2::is_plan_payload(payload) {
        plan2::authorization_shape(payload)?;
        seats(5)?
    } else if funding::is_funding_payload(payload) {
        let n = funding::consent::FUNDING_V2_BYTES;
        let expected = if payload.starts_with(funding::consent::TAG_V2) { n } else { n - 66 };
        if payload.len() != expected {
            return Err(invalid());
        }
        funding::FundingTerms::from_payload(payload)?;
        seats(8)?
    } else if let Some(mut body) = payload.strip_prefix(freeze::FREEZE_CONSENT_TAG) {
        if payload.len() != freeze::FREEZE_CONSENT_BYTES {
            return Err(invalid());
        }
        let terms: freeze::FreezeConsentStatement = borsh::from_slice(take(&mut body, freeze::FREEZE_STATEMENT_BYTES)?)?;
        terms.validate()?;
        common::quorum(body, 3)?
    } else if let Some(body) = payload.strip_prefix(b"TB1VSP01") {
        bootstrap_phase(body)?;
        seats(1)?
    } else if Gc2PublicationReference::from_payload(payload)?.is_some() {
        // Only the lookup itself is unsigned. The selected original
        // authorizations and preceding paid phases are charged separately.
        Usage::default()
    } else {
        return Ok(None);
    };
    Ok(Some(cost))
}

// PublicRoster::Bootstrap always uses ML-DSA-87; its roster supplies n
// and f only at the bound round. Never infer a four-seat assignment here.
fn bootstrap_phase(mut body: &[u8]) -> io::Result<()> {
    take(&mut body, 2 * 64)?;
    let dealer = count(&mut body, u32::from_be_bytes)?;
    let sender = count(&mut body, u32::from_be_bytes)?;
    let phase = take(&mut body, 1)?[0];
    if phase == 2 {
        return if body.len() == SIG { Ok(()) } else { Err(invalid()) };
    }
    let peer = count(&mut body, u32::from_be_bytes)?;
    let width = body.len().checked_sub(SIG).ok_or_else(invalid)?;
    match phase {
        0 if peer != sender && width == 2 * 66 => (),
        1 if dealer == sender && width > 0 && width % (2 * 66) == 0 => (),
        _ => return Err(invalid()),
    }
    for field in body[..width].chunks_exact(66) {
        Tb1Field::from_bytes(field.try_into().map_err(|_| invalid())?).ok_or_else(invalid)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Hash64,
        palw_tb1::vss_public::{self, VssBroadcast},
        pq_accounts::auth_limits::Scheme,
    };

    #[test]
    fn only_a_bounded_bootstrap_message_gets_the_bootstrap_price() {
        let key = Hash64::from_u64_word(7);
        let mut raw = vss_public::vss_broadcast_message(&key.as_bytes(), 0, 0, key, VssBroadcast::Consistent);
        raw.extend([0; SIG]);
        assert_eq!(price(&raw).unwrap(), Some(Scheme::MlDsa87.cost()));
        raw.push(0);
        assert!(price(&raw).is_err());
        raw.pop();
        raw[..8].copy_from_slice(b"TB1VSP02");
        assert!(super::super::price(&raw).is_err());
        raw[..8].copy_from_slice(b"TB1VSP01");
        raw[144] = 1;
        raw.splice(145..145, [0; 4 + 3 * 66]);
        assert!(price(&raw).is_err());
        raw.splice(145..145, [0; 66]);
        assert_eq!(price(&raw).unwrap().unwrap().checks, 1);
        raw[140..144].copy_from_slice(&1u32.to_be_bytes());
        assert!(price(&raw).is_err());
    }

    #[test]
    fn selected_c1_cannot_use_the_unsigned_publication_reference_price() {
        use crate::{palw_gc2::certificate, palw_state_v2::gc2_dealer_publication::MINIMUM_QUALIFICATION_CHECKS};
        let minimum = Scheme::MlDsa87.cost().times(MINIMUM_QUALIFICATION_CHECKS).unwrap();
        assert!(minimum.auth_bytes > super::super::TX_MAX.auth_bytes);
        let mut raw = certificate::MAGIC.to_vec();
        raw.extend(1u16.to_le_bytes());
        raw.extend([1; 4 * 64]);
        raw.extend(1u16.to_le_bytes());
        assert_eq!(raw.len(), certificate::HEADER_BYTES);
        raw.resize(raw.len() + certificate::VOTE_BYTES, 1);
        for frame in [raw.as_slice(), &raw[..certificate::MAGIC.len()]] {
            let error = price(frame).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            assert_eq!(error.to_string(), "GC2 funded qualification exceeds AUTH_LIMITS_V1");
            assert!(super::super::price(frame).is_err());
        }
    }

    #[test]
    fn dealer_payment_and_publication_are_separate_frames() {
        let mut p = funding::consent::TAG_V2.to_vec();
        p.extend([1; 64]);
        p.extend(freeze::FREEZE_CONSENT_VERSION.to_le_bytes());
        p.resize(funding::consent::FUNDING_V2_BYTES, 0);
        assert_eq!(price(&p).unwrap().unwrap().checks, 8);
        p.pop();
        assert!(price(&p).is_err());
        let mut prep = Gc2PublicationReference::Preparation { slot: Hash64::from_u64_word(42) }.encode();
        assert_eq!(price(&prep).unwrap(), Some(Usage::default()));
        prep.push(0);
        assert!(price(&prep).is_err());
    }
}
