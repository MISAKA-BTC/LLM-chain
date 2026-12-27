//! Public Minimal gateway framing. A valid length grants no signing,
//! collection, or fee authority. Both workers still check their own policy.
use kaspa_consensus_core::palw_minimal_review_v1 as review;
use std::io;

pub(super) const REVIEW: &[u8; 4] = b"MNR3";
pub(super) const MINER: &[u8; 4] = b"MNM3";
pub(super) const STORAGE_LIMIT: usize = 64 << 20;
pub(super) const PREFIX: usize = 8;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Kind {
    Approval,
    Miner,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Minimal transport length or purpose differs from its contract")
}

impl Kind {
    pub fn from_tag(tag: &[u8]) -> io::Result<Self> {
        if tag == REVIEW {
            Ok(Self::Approval)
        } else if tag == MINER {
            Ok(Self::Miner)
        } else {
            Err(invalid())
        }
    }

    pub fn limit(self, facts: u32) -> usize {
        match self {
            Self::Approval => review::MAX_APPROVAL_BYTES,
            // The eight-byte inner domain and the serialized statement's
            // four-byte length are distinct from the gateway header.
            Self::Miner => (facts as usize).saturating_add(review::MAX_APPROVAL_BYTES + 12).min(STORAGE_LIMIT),
        }
    }

    pub fn length(self, n: usize, facts: u32) -> io::Result<()> {
        if n < 8 || n > self.limit(facts) {
            return Err(invalid());
        }
        Ok(())
    }

    pub fn check(self, payload: &[u8], facts: u32) -> io::Result<()> {
        self.length(payload.len(), facts)?;
        let purpose = match self {
            Self::Approval => review::APPROVAL_TAG,
            Self::Miner => review::miner::MINER_ADMISSION_TAG,
        };
        if !payload.starts_with(purpose) {
            return Err(invalid());
        }
        Ok(())
    }

    pub fn encode(self, payload: &[u8], facts: u32) -> io::Result<Vec<u8>> {
        self.check(payload, facts)?;
        let tag = match self {
            Self::Approval => REVIEW,
            Self::Miner => MINER,
        };
        let mut frame = Vec::with_capacity(PREFIX + payload.len());
        frame.extend_from_slice(tag);
        frame.extend_from_slice(&u32::try_from(payload.len()).map_err(|_| invalid())?.to_le_bytes());
        frame.extend_from_slice(payload);
        Ok(frame)
    }

    // Used by the shared transport and durable send journal after the
    // originating worker checked the meter and signed per-duty budget.
    pub fn from_frame(bytes: &[u8]) -> io::Result<Self> {
        let header = bytes.get(..PREFIX).ok_or_else(invalid)?;
        let kind = Self::from_tag(&header[..4])?;
        let n = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
        if n != bytes.len() - PREFIX {
            return Err(invalid());
        }
        kind.check(&bytes[PREFIX..], u32::MAX)?;
        Ok(kind)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outer_and_inner_purpose_and_both_limits_must_match() {
        let facts = 1_024;
        let limit = Kind::Miner.limit(facts);
        assert_eq!(limit, facts as usize + review::MAX_APPROVAL_BYTES + 12);
        let mut payload = review::miner::MINER_ADMISSION_TAG.to_vec();
        payload.resize(limit, 0);
        let original = Kind::Miner.encode(&payload, facts).unwrap();
        assert!(original.len() > 8192);
        assert_eq!(Kind::from_frame(&original).unwrap(), Kind::Miner);
        assert!(Kind::Miner.encode(&payload, facts - 1).is_err());
        assert!(Kind::from_frame(&original[..original.len() - 1]).is_err());
        let mut changed = original.clone();
        changed[8..16].copy_from_slice(review::APPROVAL_TAG);
        assert!(Kind::from_frame(&changed).is_err());
        assert!(Kind::Miner.length(STORAGE_LIMIT + 1, u32::MAX).is_err());
        assert!(Kind::Approval.length(review::MAX_APPROVAL_BYTES + 1, facts).is_err());
        assert!(Kind::Approval.length(0, facts).is_err());
    }
}
