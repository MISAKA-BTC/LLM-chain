//! Bounded locator for a native Court-confirmed minimal review. These bytes
//! alone prove nothing: receivers reopen the named accepted PALW history.
use super::{CertificateError, Gc2Profile};
use crate::{Hash64, palw_state_v2::gc2_certification::VerifiedMinimalCreditV1};
use std::io;

pub const MAGIC: &[u8; 8] = b"MSKGMNC1";
pub const FRAME_BYTES: usize = 8 + 2 + 5 * 64;

#[derive(Clone, Copy, Debug)]
pub struct MinimalCertificateEnvelopeV1<'a> {
    pub profile: Hash64,
    pub claim: Hash64,
    pub original_block: Hash64,
    pub history_block: Hash64,
    pub certificate: Hash64,
    raw: &'a [u8],
}
impl<'a> MinimalCertificateEnvelopeV1<'a> {
    pub fn read(profile: Gc2Profile, bytes: &'a [u8]) -> Result<Self, CertificateError> {
        if bytes.len() != FRAME_BYTES || bytes.len() > profile.manifest().certification.max_certificate_bytes as usize {
            return Err(CertificateError::Limit);
        }
        let mut body = bytes.strip_prefix(MAGIC).ok_or(CertificateError::Encoding)?;
        if u16::from_le_bytes(super::take(&mut body)?) != 1 {
            return Err(CertificateError::Version);
        }
        let row = Self {
            profile: Hash64::from_bytes(super::take(&mut body)?),
            claim: Hash64::from_bytes(super::take(&mut body)?),
            original_block: Hash64::from_bytes(super::take(&mut body)?),
            history_block: Hash64::from_bytes(super::take(&mut body)?),
            certificate: Hash64::from_bytes(super::take(&mut body)?),
            raw: bytes,
        };
        if row.profile != profile.id() {
            return Err(CertificateError::Profile);
        }
        if !body.is_empty() || [row.claim, row.original_block, row.history_block, row.certificate].contains(&Hash64::default()) {
            return Err(CertificateError::Encoding);
        }
        Ok(row)
    }

    pub fn authenticate(self, checked: VerifiedMinimalCreditV1) -> Result<super::VerifiedObservedEnvelope<'a>, CertificateError> {
        if self.profile != checked.work().protocol_profile
            || self.claim != checked.subject().original_id
            || self.original_block != checked.original_block()
            || self.history_block != checked.history_block()
            || self.certificate != checked.certificate_id()
        {
            return Err(CertificateError::Encoding);
        }
        Ok(super::VerifiedObservedEnvelope {
            raw: self.raw,
            profile: self.profile,
            work: *checked.work(),
            subject: *checked.subject(),
            certificate: super::ObservedCertificateV1::Minimal(checked),
        })
    }
}
pub fn encode(checked: &VerifiedMinimalCreditV1) -> io::Result<Vec<u8>> {
    let fields = [
        checked.work().protocol_profile,
        checked.subject().original_id,
        checked.original_block(),
        checked.history_block(),
        checked.certificate_id(),
    ];
    if fields.contains(&Hash64::default()) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::with_capacity(FRAME_BYTES);
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(&1u16.to_le_bytes());
    for id in fields {
        bytes.extend_from_slice(id.as_byte_slice());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn locator_requires_exact_version_profile_nonzero_owners_and_extent() {
        let h = Hash64::from_u64_word;
        let profile = crate::palw_gc2::profile::fixture_profile(h(1));
        let mut bytes = MAGIC.to_vec();
        bytes.extend_from_slice(&1u16.to_le_bytes());
        for id in [profile.id(), h(2), h(3), h(4), h(5)] {
            bytes.extend_from_slice(id.as_byte_slice());
        }
        let row = MinimalCertificateEnvelopeV1::read(profile, &bytes).unwrap();
        assert_eq!((row.claim, row.original_block, row.history_block, row.certificate), (h(2), h(3), h(4), h(5)));
        assert!(MinimalCertificateEnvelopeV1::read(profile, &bytes[..FRAME_BYTES - 1]).is_err());
        let mut altered = bytes.clone();
        altered.push(0);
        assert!(MinimalCertificateEnvelopeV1::read(profile, &altered).is_err());
        altered = bytes.clone();
        altered[8] = 2;
        assert!(matches!(MinimalCertificateEnvelopeV1::read(profile, &altered), Err(CertificateError::Version)));
        altered = bytes.clone();
        altered[10] ^= 1;
        assert!(matches!(MinimalCertificateEnvelopeV1::read(profile, &altered), Err(CertificateError::Profile)));
        for index in 1..5 {
            altered = bytes.clone();
            altered[10 + index * 64..10 + (index + 1) * 64].fill(0);
            assert!(MinimalCertificateEnvelopeV1::read(profile, &altered).is_err());
        }
        // A valid locator remains raw data: no test/helper constructor can turn
        // it into the sealed credit consumed by authenticate.
        assert!(super::super::CertificateEnvelope::read(profile, &bytes).is_err());
    }
}
