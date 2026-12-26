//! One isolated owner. No secret material or mutable health flags on disk.
//! The host independently authenticates the anchor, fee grant, nonce and
//! terms. A stored signature cannot attest the time of its own enrollment.
use super::*;
use kaspa_consensus_core::{
    mldsa87_primitives::MLDSA87_SIGNATURE_LEN,
    pq_accounts::native::recovery_fee::transport_v2::owner::{
        Enrollment, Grant, REGISTRATION_KEY_BYTES as KEY_PAIR_BYTES, REGISTRATION_SLH_BYTES as SIGNATURE_BYTES, Terms,
    },
};

pub(super) const REGISTRY: &[u8] = b"isolated/PQ02/owner-registration-v1";
const BOTH: usize = MLDSA87_SIGNATURE_LEN + SIGNATURE_BYTES;
const PROOF: usize = KEY_PAIR_BYTES + BOTH + SIGNATURE_BYTES;

impl Journal {
    /// Prior to the first ballot only, under the same serialized writer.
    pub fn register_owner(
        &mut self,
        grant: Grant,
        terms: Terms,
        keys: &[u8],
        both: &[u8],
        cancellation: &[u8],
        limit: u64,
    ) -> io::Result<WriteBatch> {
        if self.tip()?.is_some()
            || self.db.get_pinned(REGISTRY).map_err(io::Error::other)?.is_some()
            || grant.anchor == Hash64::default()
            || grant.payment == Hash64::default()
            || keys.len() != KEY_PAIR_BYTES
            || both.len() != BOTH
            || cancellation.len() != SIGNATURE_BYTES
        {
            return Err(invalid());
        }
        verify(grant, terms, keys, both, cancellation)?;
        self.exact_keys(RECORD, std::iter::empty())?;
        self.exact_keys(spend::SPEND, std::iter::empty())?;
        self.exact_keys(owner::OWNER, std::iter::empty())?;
        let mut row = borsh::to_vec(&grant)?;
        row.extend_from_slice(keys);
        row.extend_from_slice(both);
        row.extend_from_slice(cancellation);
        let mut batch = WriteBatch::default();
        batch.put(REGISTRY, row);
        if batch.size_in_bytes() as u64 > limit {
            return Err(invalid());
        }
        Ok(batch)
    }

    fn with_proof<T>(&self, grant: Grant, read: impl FnOnce(&[u8]) -> io::Result<T>) -> io::Result<T> {
        let row = self.db.get_pinned(REGISTRY).map_err(io::Error::other)?.ok_or_else(invalid)?;
        let prefix = borsh::to_vec(&grant)?;
        if row.len() != prefix.len() + PROOF || !row.starts_with(&prefix) {
            return Err(invalid());
        }
        read(&row[prefix.len()..])
    }

    pub(super) fn check_grant(&self, grant: Grant) -> io::Result<()> {
        self.with_proof(grant, |_| Ok(()))
    }

    pub(super) fn match_enrollment(&self, source: RegisteredHistory<'_>) -> io::Result<Enrollment> {
        self.with_proof(source.grant, |proof| {
            let (keys, signatures) = proof.split_at(KEY_PAIR_BYTES);
            let (both, cancellation) = signatures.split_at(BOTH);
            if keys != source.keys || both != source.signatures || cancellation != source.cancellation {
                return Err(invalid());
            }
            verify(source.grant, source.terms, keys, both, cancellation)
        })
    }

    pub fn restore_enrollment(&self, grant: Grant, terms: Terms) -> io::Result<Enrollment> {
        self.with_proof(grant, |proof| {
            let (keys, signatures) = proof.split_at(KEY_PAIR_BYTES);
            let (both, cancellation) = signatures.split_at(BOTH);
            verify(grant, terms, keys, both, cancellation)
        })
    }
}

fn verify(grant: Grant, terms: Terms, keys: &[u8], both: &[u8], cancellation: &[u8]) -> io::Result<Enrollment> {
    let enrollment = terms.enroll(keys, both, cancellation).map_err(|_| invalid())?;
    if enrollment.id() != grant.consent {
        return Err(invalid());
    }
    Ok(enrollment)
}
