//! Global observations are a set of complete authenticated certificates. This
//! owner never gives arrival order the meaning of a ledger transition. A
//! conflicting verified identity poisons the whole reconstruction, not a victim
//! chosen by arrival order. Raw archive rows must be authenticated on every load.
use super::{CertifiedCreditIndex, CreditError, CreditRecord, Hash64, Uint512};
use crate::palw_gc2::{
    CertificationSubject, WorkContext, attestation::VerifiedCertificate, certificate::VerifiedObservedEnvelope, profile::Gc2Profile,
};
use crate::palw_native_resource_v1::{
    NativeCoverageV1, NativeDemandLeaseV1, btree_node_envelope_bytes_v1, reserve_native_pending_requests_v1,
};
use std::collections::BTreeSet;

#[derive(Debug)]
pub enum ObservedCreditError {
    Profile,
    Limit,
    Resource(NativeCoverageV1),
    SafetyFault(CreditError),
    Poisoned,
}

/// A process-local native owner, with no wire codec and no unverified constructor
/// for an observation. It is rebuilt from the archive's exact complete set.
pub struct ObservedCreditIndex {
    profile: Gc2Profile,
    index: CertifiedCreditIndex,
    certificates: BTreeSet<Hash64>,
    poisoned: bool,
    _owner: Option<NativeDemandLeaseV1>,
}
impl ObservedCreditIndex {
    pub fn new(profile: Gc2Profile) -> Result<Self, ObservedCreditError> {
        let limit = u64::from(profile.manifest().certification.max_observed_certificates);
        let nodes = btree_node_envelope_bytes_v1::<Hash64, CreditRecord>()
            .checked_add(btree_node_envelope_bytes_v1::<Hash64, Hash64>())
            .and_then(|n| n.checked_add(btree_node_envelope_bytes_v1::<Hash64, Uint512>()))
            .and_then(|n| n.checked_add(btree_node_envelope_bytes_v1::<Hash64, ()>()))
            .ok_or(ObservedCreditError::Limit)? as u64;
        // The logical credit root serializes map lengths plus at most 576 bytes
        // per observation. A growing Borsh writer reserves less than twice that
        // extent (with its 1024-byte initial capacity).
        let root = limit
            .checked_mul(576)
            .and_then(|n| n.checked_add(12))
            .and_then(|n| n.max(1024).checked_mul(2))
            .ok_or(ObservedCreditError::Limit)?;
        let memory = limit
            .checked_mul(nodes)
            .and_then(|n| n.checked_add(root))
            .and_then(|n| n.checked_add(std::mem::size_of::<Self>() as u64 + 4096))
            .ok_or(ObservedCreditError::Limit)?;
        let owner = reserve_native_pending_requests_v1(memory).map_err(ObservedCreditError::Resource)?;
        Ok(Self { profile, index: CertifiedCreditIndex::default(), certificates: BTreeSet::new(), poisoned: false, _owner: owner })
    }

    /// This is not the economic selected-branch receipt API. It changes no
    /// historical state root, expiry, reservation, award or output.
    pub fn observe(&mut self, verified: &VerifiedObservedEnvelope<'_>) -> Result<bool, ObservedCreditError> {
        if verified.profile() != self.profile.id() {
            self.poisoned = true;
            return Err(ObservedCreditError::Profile);
        }
        match verified.certificate() {
            crate::palw_gc2::certificate::ObservedCertificateV1::P2(certificate) => {
                self.insert_parts(certificate, verified.work(), verified.subject())
            }
            crate::palw_gc2::certificate::ObservedCertificateV1::Minimal(confirmed) => {
                if self.poisoned {
                    return Err(ObservedCreditError::Poisoned);
                }
                let work = confirmed.work();
                if work.protocol_profile != self.profile.id()
                    || work.network_id != self.profile.manifest().network
                    || work.genesis_hash != self.profile.manifest().genesis
                {
                    self.poisoned = true;
                    return Err(ObservedCreditError::Profile);
                }
                let id = confirmed.certificate_id();
                let known = self.certificates.contains(&id);
                if !known && self.certificates.len() >= self.profile.manifest().certification.max_observed_certificates as usize {
                    self.poisoned = true;
                    return Err(ObservedCreditError::Limit);
                }
                match self.index.apply_minimal(confirmed) {
                    Ok(change) if known == change.is_none() => {
                        self.certificates.insert(id);
                        if let Some(owner) = &self._owner {
                            owner.materialized_v1();
                        }
                        Ok(!known)
                    }
                    Ok(_) => {
                        self.poisoned = true;
                        Err(ObservedCreditError::Poisoned)
                    }
                    Err(error) => {
                        self.poisoned = true;
                        Err(ObservedCreditError::SafetyFault(error))
                    }
                }
            }
        }
    }

    fn insert_parts(
        &mut self,
        certificate: &VerifiedCertificate,
        work: &WorkContext,
        subject: &CertificationSubject,
    ) -> Result<bool, ObservedCreditError> {
        if self.poisoned {
            return Err(ObservedCreditError::Poisoned);
        }
        if work.protocol_profile != self.profile.id()
            || work.network_id != self.profile.manifest().network
            || work.genesis_hash != self.profile.manifest().genesis
        {
            self.poisoned = true;
            return Err(ObservedCreditError::Profile);
        }
        let id = certificate.certificate_id();
        let known = self.certificates.contains(&id);
        if !known && self.certificates.len() >= self.profile.manifest().certification.max_observed_certificates as usize {
            self.poisoned = true;
            return Err(ObservedCreditError::Limit);
        }
        match self.index.apply(certificate, work, subject) {
            Ok(change) if known == change.is_none() => {
                self.certificates.insert(id);
                if let Some(owner) = &self._owner {
                    owner.materialized_v1();
                }
                Ok(!known)
            }
            Ok(_) => {
                self.poisoned = true;
                Err(ObservedCreditError::Poisoned)
            }
            Err(error) => {
                self.poisoned = true;
                Err(ObservedCreditError::SafetyFault(error))
            }
        }
    }

    pub fn profile(&self) -> Hash64 {
        self.profile.id()
    }
    pub fn len(&self) -> usize {
        self.certificates.len()
    }
    pub fn is_empty(&self) -> bool {
        self.certificates.is_empty()
    }
    /// A failed rebuild cannot expose its successful prefix as a partial winner.
    pub fn checked_index(&self) -> Result<&CertifiedCreditIndex, ObservedCreditError> {
        if self.poisoned { Err(ObservedCreditError::Poisoned) } else { Ok(&self.index) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_gc2::{attestation::tests::verified_selected_receipt_for_profile, profile::fixture_profile};
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn parts(
        profile: Gc2Profile,
        anchor: Hash64,
        slot: u64,
        input: Hash64,
        full: bool,
    ) -> (WorkContext, CertificationSubject, VerifiedCertificate) {
        let (work, subject, receipt) = verified_selected_receipt_for_profile(profile, h(90), anchor, slot, input, full);
        (work, subject, *receipt.certificate())
    }
    #[test]
    fn gc2_global_set_is_independent_of_arrival_and_signature_subset() {
        let profile = fixture_profile(h(1));
        let (a, sa, ca) = parts(profile, h(2), 1, h(3), false);
        let (_, _, repeated) = parts(profile, h(2), 1, h(3), true);
        let (b, sb, cb) = parts(profile, h(4), 2, h(5), false);
        let mut forward = ObservedCreditIndex::new(profile).unwrap();
        assert!(forward.insert_parts(&ca, &a, &sa).unwrap());
        assert!(!forward.insert_parts(&repeated, &a, &sa).unwrap());
        assert!(forward.insert_parts(&cb, &b, &sb).unwrap());
        let mut reverse = ObservedCreditIndex::new(profile).unwrap();
        reverse.insert_parts(&cb, &b, &sb).unwrap();
        reverse.insert_parts(&repeated, &a, &sa).unwrap();
        assert_eq!(forward.len(), 2);
        assert_eq!(forward.checked_index().unwrap().root(), reverse.checked_index().unwrap().root());
        assert_eq!(forward.checked_index().unwrap().own(h(2)), Uint512::from(1u64));
    }
    #[test]
    fn gc2_conflicting_attempt_hides_all_parallel_credits_in_either_order() {
        let profile = fixture_profile(h(1));
        let independent = parts(profile, h(2), 1, h(10), false);
        let a = parts(profile, h(2), 2, h(11), false);
        let b = parts(profile, h(2), 2, h(12), false);
        assert_eq!(a.1.attempt, b.1.attempt);
        assert_ne!(a.1.work_key, b.1.work_key);
        for (first, second) in [(a, b), (b, a)] {
            let mut observed = ObservedCreditIndex::new(profile).unwrap();
            for (work, subject, certificate) in [independent, first] {
                assert!(observed.insert_parts(&certificate, &work, &subject).unwrap());
            }
            assert_eq!(observed.checked_index().unwrap().own(h(2)), Uint512::from(2u64));
            let (work, subject, certificate) = second;
            assert!(matches!(
                observed.insert_parts(&certificate, &work, &subject),
                Err(ObservedCreditError::SafetyFault(CreditError::AttemptAlreadyCredited))
            ));
            assert!(matches!(observed.checked_index(), Err(ObservedCreditError::Poisoned)));
        }
    }

    #[test]
    fn gc2_conflicting_verified_identities_never_expose_a_prefix_winner() {
        let profile = fixture_profile(h(1));
        let (a, sa, ca) = parts(profile, h(2), 1, h(3), false);
        let (b, sb, cb) = parts(profile, h(4), 2, h(3), false);
        let mut left = ObservedCreditIndex::new(profile).unwrap();
        left.insert_parts(&ca, &a, &sa).unwrap();
        assert!(matches!(left.insert_parts(&cb, &b, &sb), Err(ObservedCreditError::SafetyFault(CreditError::WorkAlreadyCredited))));
        assert!(matches!(left.checked_index(), Err(ObservedCreditError::Poisoned)));
        let mut right = ObservedCreditIndex::new(profile).unwrap();
        right.insert_parts(&cb, &b, &sb).unwrap();
        assert!(matches!(right.insert_parts(&ca, &a, &sa), Err(ObservedCreditError::SafetyFault(CreditError::WorkAlreadyCredited))));
        assert!(matches!(right.checked_index(), Err(ObservedCreditError::Poisoned)));
    }
}
