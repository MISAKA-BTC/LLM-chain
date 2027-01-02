//! V1 encodings remain byte-identical. Only the explicit V2 offer carries review terms.
use super::*;
use crate::palw_minimal_review_v1::MinimalReviewJobTermsV1;
use crate::palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1};
use std::io::{Read, Write};

impl BorshSerialize for JobOfferV1 {
    fn serialize<W: Write>(&self, writer: &mut W) -> io::Result<()> {
        self.signature_domains()?;
        BorshSerialize::serialize(&self.version, writer)?;
        BorshSerialize::serialize(&self.network, writer)?;
        BorshSerialize::serialize(&self.profile, writer)?;
        BorshSerialize::serialize(&self.lease, writer)?;
        BorshSerialize::serialize(&self.source_anchor, writer)?;
        BorshSerialize::serialize(&self.cycle_sequence, writer)?;
        BorshSerialize::serialize(&self.job, writer)?;
        BorshSerialize::serialize(&self.original_fee, writer)?;
        if let Some(review) = &self.review {
            BorshSerialize::serialize(review, writer)?;
        }
        Ok(())
    }
}

impl BorshDeserialize for JobOfferV1 {
    fn deserialize_reader<R: Read>(reader: &mut R) -> io::Result<Self> {
        let version = u16::deserialize_reader(reader)?;
        if !matches!(version, 1 | 2) {
            return Err(invalid("unsupported job offer version"));
        }
        Ok(Self {
            version,
            network: Hash64::deserialize_reader(reader)?,
            profile: Hash64::deserialize_reader(reader)?,
            lease: Hash64::deserialize_reader(reader)?,
            source_anchor: Hash64::deserialize_reader(reader)?,
            cycle_sequence: u64::deserialize_reader(reader)?,
            job: StaticJobV1::deserialize_reader(reader)?,
            original_fee: OriginalFeeV1::deserialize_reader(reader)?,
            review: if version == 2 { Some(MinimalReviewJobTermsV1::deserialize_reader(reader)?) } else { None },
        })
    }
}

impl NativeWireScanV1 for JobOfferV1 {
    fn scan_native_wire_v1<R: Read>(reader: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
        reader.step()?;
        let version = reader.short()?;
        if !matches!(version, 1 | 2) {
            return Err(invalid("unsupported native job offer version"));
        }
        let mut shape = <[Hash64; 4]>::scan_native_wire_v1(reader)?;
        shape = shape.merge(u64::scan_native_wire_v1(reader)?)?;
        shape = shape.merge(StaticJobV1::scan_native_wire_v1(reader)?)?;
        shape = shape.merge(OriginalFeeV1::scan_native_wire_v1(reader)?)?;
        if version == 2 {
            shape = shape.merge(MinimalReviewJobTermsV1::scan_native_wire_v1(reader)?)?;
        }
        Ok(shape)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Shape-only bytes exercise backwards-compatible storage; they are never
    // passed off as a funded, signed or valid economic offer.
    fn unadmitted_legacy_shape() -> JobOfferV1 {
        let mut empty = std::io::Cursor::new(vec![0; MAX_BODY_BYTES]);
        let job = StaticJobV1::deserialize_reader(&mut empty).unwrap();
        let original_fee = OriginalFeeV1::deserialize_reader(&mut empty).unwrap();
        JobOfferV1 {
            version: 1,
            network: Hash64::from_u64_word(1),
            profile: Hash64::from_u64_word(2),
            lease: Hash64::from_u64_word(3),
            source_anchor: Hash64::from_u64_word(4),
            cycle_sequence: 5,
            job,
            original_fee,
            review: None,
        }
    }

    #[test]
    fn legacy_offer_bytes_and_signing_domains_do_not_gain_an_extension() {
        let offer = unadmitted_legacy_shape();
        let original = borsh::to_vec(&(
            offer.version,
            offer.network,
            offer.profile,
            offer.lease,
            offer.source_anchor,
            offer.cycle_sequence,
            &offer.job,
            &offer.original_fee,
        ))
        .unwrap();
        assert_eq!(borsh::to_vec(&offer).unwrap(), original);
        assert_eq!(borsh::from_slice::<JobOfferV1>(&original).unwrap(), offer);
        assert_eq!(offer.signature_domains().unwrap(), [OWNER_DOMAIN, REWARD_DOMAIN, FEE_DOMAIN]);
        assert!(offer.message().unwrap().starts_with(TAG));
        let mut reader = NativeWireReaderV1::new(original.as_slice(), original.len() as u64);
        JobOfferV1::scan_native_wire_v1(&mut reader).unwrap();
        assert_eq!(reader.remaining(), 0);
    }

    #[test]
    fn each_fast_offer_preserves_its_signed_body_and_reserves_all_three_consents() {
        use crate::pq_accounts::auth_limits::{Scheme, native_static};
        let charge = |raw: Vec<u8>| native_static(&crate::tx::Transaction::new(
            0, vec![], vec![], 0, crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE, 0, raw,
        ));
        let legacy = unadmitted_legacy_shape();
        let mut review = legacy.clone();
        review.version = 2;
        review.review = Some(MinimalReviewJobTermsV1::deserialize_reader(&mut std::io::repeat(0)).unwrap());
        let proof = [0; MLDSA87_SIGNATURE_LEN];
        for body in [legacy, review] {
            let raw = body.payload([&proof; 3]).unwrap();
            let (decoded, signed, proofs) = authorization_frame(&raw).unwrap();
            assert_eq!(decoded, body);
            assert_eq!(signed, body.message().unwrap().as_slice());
            assert_eq!(proofs.len(), 3 * MLDSA87_SIGNATURE_LEN);
            assert_eq!(charge(raw.clone()).unwrap(), Scheme::MlDsa87.cost().times(3).unwrap());
            assert!(charge(raw[..raw.len() - 1].to_vec()).is_err());
            let mut other = raw.clone();
            other[..8].copy_from_slice(if body.version == 1 { REVIEW_TAG } else { TAG });
            assert!(charge(other).is_err());
            let mut trailing = raw;
            trailing.push(0);
            assert!(charge(trailing).is_err());
        }
    }

    #[test]
    fn new_version_cannot_omit_review_or_use_a_legacy_frame() {
        let mut offer = unadmitted_legacy_shape();
        offer.version = 2;
        assert!(borsh::to_vec(&offer).is_err());
        assert!(offer.signature_domains().is_err());
        let mut raw = borsh::to_vec(&unadmitted_legacy_shape()).unwrap();
        raw[..2].copy_from_slice(&2u16.to_le_bytes());
        assert!(borsh::from_slice::<JobOfferV1>(&raw).is_err());
        raw[..2].copy_from_slice(&3u16.to_le_bytes());
        assert!(borsh::from_slice::<JobOfferV1>(&raw).is_err());
    }
}
