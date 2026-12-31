//! Fixed references in ordinary paid lifecycle transactions. These references
//! carry no seed, quorum, selected-state authority, or spend exemption.
use crate::{Hash64, subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::Transaction};
use std::io;

pub const PREPARATION_TAG: &[u8; 8] = b"GC2PREP1";
pub const CLOSE_TAG: &[u8; 8] = b"GC2CLS01";
pub const CERTIFICATE_TAG: &[u8; 8] = b"GC2CRT01";
/// Exact prospective reference: slot, close, actual batch, freeze consent.
pub const CERTIFICATE_REFERENCE_BYTES: usize = 8 + 4 * 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Gc2PublicationAction {
    Preparation,
    Close,
    Certificate,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Gc2PublicationReference {
    Preparation { slot: Hash64 },
    Close { slot: Hash64, claim: Hash64, preparation: Hash64 },
    Certificate { slot: Hash64, close: Hash64, batch: Hash64, consent: Hash64 },
}
fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid fixed GC2 publication reference")
}
impl Gc2PublicationReference {
    pub fn slot(&self) -> Hash64 {
        match *self {
            Self::Preparation { slot } | Self::Close { slot, .. } | Self::Certificate { slot, .. } => slot,
        }
    }
    pub fn stage(&self) -> usize {
        if matches!(self, Self::Certificate { .. }) { 6 } else { 4 }
    }
    pub fn encode(&self) -> Vec<u8> {
        let (tag, words): (&[u8; 8], &[Hash64]) = match self {
            Self::Preparation { slot } => (PREPARATION_TAG, std::slice::from_ref(slot)),
            Self::Close { slot, claim, preparation } => {
                return encode(CLOSE_TAG, &[*slot, *claim, *preparation]);
            }
            Self::Certificate { slot, close, batch, consent } => {
                return encode(CERTIFICATE_TAG, &[*slot, *close, *batch, *consent]);
            }
        };
        encode(tag, words)
    }
    pub fn from_payload(raw: &[u8]) -> io::Result<Option<Self>> {
        let (tag, width) = if raw.starts_with(PREPARATION_TAG) {
            (PREPARATION_TAG, 1)
        } else if raw.starts_with(CLOSE_TAG) {
            (CLOSE_TAG, 3)
        } else if raw.starts_with(CERTIFICATE_TAG) {
            (CERTIFICATE_TAG, (CERTIFICATE_REFERENCE_BYTES - 8) / 64)
        } else {
            return Ok(None);
        };
        if raw.len() != 8 + width * 64 {
            return Err(invalid());
        }
        let mut words = [Hash64::default(); 4];
        for (word, raw) in words.iter_mut().zip(raw[8..].chunks_exact(64)) {
            *word = Hash64::from_bytes(raw.try_into().map_err(|_| invalid())?);
            if *word == Hash64::default() {
                return Err(invalid());
            }
        }
        Ok(Some(if tag == PREPARATION_TAG {
            Self::Preparation { slot: words[0] }
        } else if tag == CLOSE_TAG {
            Self::Close { slot: words[0], claim: words[1], preparation: words[2] }
        } else {
            Self::Certificate { slot: words[0], close: words[1], batch: words[2], consent: words[3] }
        }))
    }
    pub fn from_transaction(tx: &Transaction) -> io::Result<Option<Self>> {
        let reference = Self::from_payload(&tx.payload)?;
        if reference.is_some() && (tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE || tx.inputs.is_empty() || !tx.id_is_current()) {
            return Err(invalid());
        }
        Ok(reference)
    }
}
fn encode(tag: &[u8; 8], words: &[Hash64]) -> Vec<u8> {
    let mut raw = Vec::with_capacity(8 + words.len() * 64);
    raw.extend_from_slice(tag);
    for word in words {
        raw.extend_from_slice(word.as_byte_slice());
    }
    raw
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn publication_references_preserve_full_identifiers_and_reject_ambiguous_extent() {
        let h = Hash64::from_u64_word;
        for reference in [
            Gc2PublicationReference::Preparation { slot: h(1) },
            Gc2PublicationReference::Close { slot: h(1), claim: h(2), preparation: h(3) },
            Gc2PublicationReference::Certificate { slot: h(1), close: h(2), batch: h(3), consent: h(4) },
        ] {
            let raw = reference.encode();
            assert_eq!(Gc2PublicationReference::from_payload(&raw).unwrap(), Some(reference));
            assert!(Gc2PublicationReference::from_payload(&raw[..raw.len() - 1]).is_err());
            let mut trailing = raw.clone();
            trailing.push(0);
            assert!(Gc2PublicationReference::from_payload(&trailing).is_err());
            let mut zero = raw;
            zero[8..72].fill(0);
            assert!(Gc2PublicationReference::from_payload(&zero).is_err());
        }
        assert_eq!(Gc2PublicationReference::from_payload(b"TB1EXC01").unwrap(), None);
    }
}
