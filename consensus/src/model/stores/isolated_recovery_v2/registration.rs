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

// Version the private storage layout independently of the unchanged
// enrollment message and proof. An old registration still requires the
// host to supply the complete authenticated original history.
const VERSION: &[u8; 8] = b"PQ02RAW1";
const LEGACY: usize = 3 * 64 + 8 + PROOF;

const INDEXED: &[u8; 8] = b"PQ02IDX1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub(super) struct Scope {
    pub genesis: Hash64,
    pub owner: Hash64,
    pub generation: u64,
    pub consent: Hash64,
}
impl Scope {
    fn new(grant: Grant, terms: &Terms) -> Self {
        Self { genesis: terms.genesis, owner: terms.account.owner, generation: terms.account.generation, consent: grant.consent }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Layout {
    External,
    Retained,
    Indexed(Scope),
}

fn registration_row(bytes: &[u8]) -> io::Result<(Layout, &[u8])> {
    if bytes.len() == LEGACY {
        return Ok((Layout::External, bytes));
    }
    let (layout, body) = if let Some(mut body) = bytes.strip_prefix(INDEXED) {
        let scope = Scope::deserialize(&mut body).map_err(|_| invalid())?;
        if [scope.owner, scope.genesis, scope.consent].contains(&Hash64::default()) {
            return Err(invalid());
        }
        (Layout::Indexed(scope), body)
    } else {
        (Layout::Retained, bytes.strip_prefix(VERSION).ok_or_else(invalid)?)
    };
    if body.len() != LEGACY {
        return Err(invalid());
    }
    Ok((layout, body))
}

impl Journal {
    pub(super) fn layout(&self) -> io::Result<Layout> {
        let Some(raw) = self.db.get_pinned(REGISTRY).map_err(io::Error::other)? else { return Ok(Layout::External) };
        Ok(registration_row(&raw)?.0)
    }

    pub(super) fn retains_originals(&self) -> io::Result<bool> {
        Ok(self.layout()? != Layout::External)
    }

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
        self.exact_keys(original::ORIGINAL, std::iter::empty())?;
        self.exact_keys(original::REVERSE, std::iter::empty())?;
        let mut row = INDEXED.to_vec();
        Scope::new(grant, &terms).serialize(&mut row)?;
        grant.serialize(&mut row)?;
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

    fn with_proof<T>(&self, grant: Grant, terms: Option<&Terms>, read: impl FnOnce(&[u8]) -> io::Result<T>) -> io::Result<T> {
        let row = self.db.get_pinned(REGISTRY).map_err(io::Error::other)?.ok_or_else(invalid)?;
        let (layout, row) = registration_row(&row)?;
        if let Layout::Indexed(scope) = layout
            && (scope.consent != grant.consent || terms.is_some_and(|t| Scope::new(grant, t) != scope))
        {
            return Err(invalid());
        }
        let prefix = borsh::to_vec(&grant)?;
        if row.len() != prefix.len() + PROOF || !row.starts_with(&prefix) {
            return Err(invalid());
        }
        read(&row[prefix.len()..])
    }

    pub(super) fn check_grant(&self, grant: Grant) -> io::Result<()> {
        self.with_proof(grant, None, |_| Ok(()))
    }

    pub(super) fn match_enrollment(&self, source: RegisteredHistory<'_>) -> io::Result<Enrollment> {
        self.with_proof(source.grant, Some(&source.terms), |proof| {
            let (keys, signatures) = proof.split_at(KEY_PAIR_BYTES);
            let (both, cancellation) = signatures.split_at(BOTH);
            if keys != source.keys || both != source.signatures || cancellation != source.cancellation {
                return Err(invalid());
            }
            verify(source.grant, source.terms, keys, both, cancellation)
        })
    }

    pub fn restore_enrollment(&self, grant: Grant, terms: Terms) -> io::Result<Enrollment> {
        self.with_proof(grant, Some(&terms), |proof| {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexed_registration_requires_a_complete_scope_and_exact_proof_length() {
        let h = Hash64::from_u64_word;
        let scope = Scope { genesis: h(1), owner: h(2), generation: 0, consent: h(3) };
        let proof = vec![7; LEGACY];
        let encode = |scope| [INDEXED.as_slice(), &borsh::to_vec(&scope).unwrap(), proof.as_slice()].concat();
        let mut row = encode(scope);
        assert_eq!(registration_row(&row).unwrap(), (Layout::Indexed(scope), proof.as_slice()));
        assert!(registration_row(&encode(Scope { consent: Hash64::default(), ..scope })).is_err());
        assert!(registration_row(&row[..INDEXED.len() + 64]).is_err());
        assert!(registration_row(&row[..row.len() - 1]).is_err());
        row.push(0);
        assert!(registration_row(&row).is_err());
    }

    #[test]
    fn registered_original_layout_does_not_treat_corruption_as_a_legacy_proof() {
        let prior = vec![1u8; LEGACY];
        assert_eq!(registration_row(&prior).unwrap(), (Layout::External, prior.as_slice()));
        let mut current = [VERSION.as_slice(), prior.as_slice()].concat();
        assert_eq!(registration_row(&current).unwrap(), (Layout::Retained, prior.as_slice()));
        current[0] ^= 1;
        assert!(registration_row(&current).is_err());
        current[0] ^= 1;
        current.pop();
        assert!(registration_row(&current).is_err());
        current.extend_from_slice(&[0, 0]);
        assert!(registration_row(&current).is_err());
    }
}
