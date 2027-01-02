//! Deterministic certified-work accounting for an authenticated GC2 transition.
//! Callers validate the referenced Original, reservations, and ledger context
//! before applying a certificate. Raw gossip arrival order is not a ledger order.

pub mod history;
pub mod observed;

use super::{CertificationSubject, Gc2IdentityError, WorkContext, attestation::VerifiedCertificate, commitment, work_weight};
use crate::Hash64;
use borsh::BorshSerialize;
use kaspa_math::Uint512;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CreditError {
    Identity(Gc2IdentityError),
    OriginalMismatch,
    WorkAlreadyCredited,
    AttemptAlreadyCredited,
    InvalidUndo,
}

impl From<Gc2IdentityError> for CreditError {
    fn from(error: Gc2IdentityError) -> Self {
        Self::Identity(error)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize)]
struct CreditRecord {
    work_key: Hash64,
    attempt: Hash64,
    anchor: Hash64,
    certificate_id: Hash64,
    weight: Uint512,
}

/// Reverses one unique credit insertion at the tip of the applied transitions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CreditUndo {
    record: CreditRecord,
    previous_transition: Option<Hash64>,
    applied_transition: Hash64,
    previous_own: Uint512,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CertifiedCreditIndex {
    work: BTreeMap<Hash64, CreditRecord>,
    attempts: BTreeMap<Hash64, Hash64>,
    own: BTreeMap<Hash64, Uint512>,
    transition: Option<Hash64>,
}

impl CertifiedCreditIndex {
    pub fn next_credited_anchor(&self, after: Option<Hash64>) -> Option<Hash64> {
        use std::ops::Bound::{Excluded, Unbounded};
        self.own
            .range((after.map_or(Unbounded, Excluded), Unbounded))
            .find_map(|(&id, &weight)| (weight != Uint512::ZERO).then_some(id))
    }
    pub fn own(&self, anchor: Hash64) -> Uint512 {
        self.own.get(&anchor).copied().unwrap_or(Uint512::ZERO)
    }

    /// Selected receipts are a subset. An authenticated observation from
    /// another branch can contribute to the same execution anchor.
    pub(crate) fn covers_selected(
        &self,
        work: Hash64,
        receipt: &crate::palw_state_v2::gc2_certification::SelectedCertificationReceipt,
    ) -> bool {
        let weight = Uint512::from_le_bytes(receipt.weight_le);
        self.work.get(&work) == Some(&CreditRecord {
            work_key: work,
            attempt: receipt.attempt,
            anchor: receipt.execution_anchor,
            certificate_id: receipt.certificate,
            weight,
        }) && self.attempts.get(&receipt.attempt) == Some(&work)
            && self.own(receipt.execution_anchor) >= weight
    }

    /// The root commits to effective credits, their uniqueness indexes, and
    /// per-anchor totals. Undo order is local to the authenticated transition
    /// history and does not appear in the logical credit root.
    pub fn root(&self) -> Result<Hash64, Gc2IdentityError> {
        commitment(b"MISAKA/PALW/GC2/credit-index/v1", &(&self.work, &self.attempts, &self.own))
    }

    /// Apply in authenticated ledger transition order. Returns an undo record
    /// only when this operation added new work. The exact verified certificate
    /// is idempotent even if its carrier or approving subset changed.
    pub fn apply(
        &mut self,
        certified: &VerifiedCertificate,
        original: &WorkContext,
        subject: &CertificationSubject,
    ) -> Result<Option<CreditUndo>, CreditError> {
        if !certified.binds_original(original, subject)? {
            return Err(CreditError::OriginalMismatch);
        }
        let record = CreditRecord {
            work_key: subject.work_key,
            attempt: subject.attempt,
            anchor: original.execution_anchor,
            certificate_id: certified.certificate_id(),
            weight: work_weight(&original.ticket_target, &subject.ticket)?,
        };
        self.apply_record(record)
    }

    /// Only a native Court-confirmed token can enter the new two-role path.
    pub fn apply_minimal(
        &mut self,
        confirmed: &crate::palw_state_v2::gc2_certification::VerifiedMinimalCreditV1,
    ) -> Result<Option<CreditUndo>, CreditError> {
        let receipt = confirmed.receipt();
        let source = confirmed.work();
        let subject = confirmed.subject();
        let weight = work_weight(&source.ticket_target, &subject.ticket)?;
        if receipt.original != subject.original_id
            || receipt.attempt != subject.attempt
            || receipt.execution_anchor != source.execution_anchor
            || receipt.weight_le != weight.to_le_bytes()
            || receipt.certificate != subject.certificate_id(receipt.selection)?
        {
            return Err(CreditError::OriginalMismatch);
        }
        self.apply_record(CreditRecord {
            work_key: subject.work_key,
            attempt: subject.attempt,
            anchor: source.execution_anchor,
            certificate_id: confirmed.certificate_id(),
            weight,
        })
    }

    fn apply_record(&mut self, record: CreditRecord) -> Result<Option<CreditUndo>, CreditError> {
        if let Some(existing) = self.work.get(&record.work_key) {
            return if *existing == record { Ok(None) } else { Err(CreditError::WorkAlreadyCredited) };
        }
        if self.attempts.contains_key(&record.attempt) {
            return Err(CreditError::AttemptAlreadyCredited);
        }
        let previous_own = self.own(record.anchor);
        let (own, overflow) = previous_own.overflowing_add(record.weight);
        if overflow {
            return Err(Gc2IdentityError::ScoreOverflow.into());
        }
        let previous_transition = self.transition;
        let applied_transition = commitment(b"MISAKA/PALW/GC2/credit-transition/v1", &(previous_transition, record))?;

        self.work.insert(record.work_key, record);
        self.attempts.insert(record.attempt, record.work_key);
        self.own.insert(record.anchor, own);
        self.transition = Some(applied_transition);
        Ok(Some(CreditUndo { record, previous_transition, applied_transition, previous_own }))
    }

    pub fn undo(&mut self, undo: &CreditUndo) -> Result<(), CreditError> {
        let record = undo.record;
        let (expected_own, overflow) = undo.previous_own.overflowing_add(record.weight);
        if overflow
            || self.transition != Some(undo.applied_transition)
            || self.work.get(&record.work_key) != Some(&record)
            || self.attempts.get(&record.attempt) != Some(&record.work_key)
            || self.own(record.anchor) != expected_own
        {
            return Err(CreditError::InvalidUndo);
        }
        self.work.remove(&record.work_key);
        self.attempts.remove(&record.attempt);
        if undo.previous_own == Uint512::ZERO {
            self.own.remove(&record.anchor);
        } else {
            self.own.insert(record.anchor, undo.previous_own);
        }
        self.transition = undo.previous_transition;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_gc2::attestation::tests::verified_credit_fixture;

    fn id(value: u64) -> Hash64 {
        Hash64::from_u64_word(value)
    }

    #[test]
    fn selected_coverage_checks_both_uniqueness_maps_and_exact_credit() {
        use crate::palw_state_v2::gc2_certification::SelectedCertificationReceipt;
        let (original, subject, certified) = verified_credit_fixture(id(1), 1, id(2), false);
        let work = subject.work_key;
        let mut index = CertifiedCreditIndex::default();
        let undo = index.apply(&certified, &original, &subject).unwrap().unwrap();
        // The caller has already checked original and selection against the opening.
        let receipt = SelectedCertificationReceipt {
            original: subject.original_id,
            attempt: subject.attempt,
            selection: id(3),
            certificate: certified.certificate_id(),
            execution_anchor: original.execution_anchor,
            weight_le: undo.record.weight.to_le_bytes(),
        };
        assert!(index.covers_selected(work, &receipt));
        for other in [
            SelectedCertificationReceipt { attempt: id(111), ..receipt },
            SelectedCertificationReceipt { certificate: id(112), ..receipt },
            SelectedCertificationReceipt { execution_anchor: id(113), ..receipt },
            SelectedCertificationReceipt { weight_le: [0; 64], ..receipt },
        ] {
            assert!(!index.covers_selected(work, &other));
        }
        index.attempts.remove(&receipt.attempt);
        assert!(!index.covers_selected(work, &receipt));
        index.attempts.insert(receipt.attempt, work);
        index.undo(&undo).unwrap();
        assert!(!index.covers_selected(work, &receipt));
    }

    #[test]
    fn exact_repeat_ignores_approving_count_and_does_not_add_credit() {
        let anchor = id(1);
        let (original, subject, certified) = verified_credit_fixture(anchor, 1, id(2), false);
        let (_, _, repeated) = verified_credit_fixture(anchor, 1, id(2), true);
        assert_ne!(certified.approved_positions(), repeated.approved_positions());
        assert_eq!(certified.certificate_id(), repeated.certificate_id());

        let mut index = CertifiedCreditIndex::default();
        index.apply(&certified, &original, &subject).unwrap().unwrap();
        let before = index.clone();
        assert_eq!(index.apply(&repeated, &original, &subject), Ok(None));
        assert_eq!(index, before);
        assert_eq!(index.own(anchor), Uint512::from(1u64));
        assert_eq!(index.own(id(19)), Uint512::ZERO);
    }

    #[test]
    fn rejects_mismatched_original_and_conflicting_identities_atomically() {
        let (original, subject, certified) = verified_credit_fixture(id(1), 1, id(2), false);
        let (other_anchor, other_attempt, work_alias) = verified_credit_fixture(id(3), 1, id(2), false);
        let (_, other_work, same_attempt) = verified_credit_fixture(id(1), 1, id(4), false);
        let mut index = CertifiedCreditIndex::default();
        index.apply(&certified, &original, &subject).unwrap().unwrap();
        let before = index.clone();

        assert_eq!(index.apply(&certified, &other_anchor, &subject), Err(CreditError::OriginalMismatch));
        assert_eq!(index.apply(&certified, &original, &other_work), Err(CreditError::OriginalMismatch));
        assert_eq!(index.apply(&work_alias, &other_anchor, &other_attempt), Err(CreditError::WorkAlreadyCredited));
        assert_eq!(index.apply(&same_attempt, &original, &other_work), Err(CreditError::AttemptAlreadyCredited));
        assert_eq!(index, before);
    }

    #[test]
    fn undo_replay_and_logical_root_are_deterministic() {
        let anchor = id(1);
        let (a, a_subject, a_cert) = verified_credit_fixture(anchor, 1, id(2), false);
        let (b, b_subject, b_cert) = verified_credit_fixture(anchor, 2, id(3), false);
        let mut forward = CertifiedCreditIndex::default();
        let empty = forward.clone();
        let undo_a = forward.apply(&a_cert, &a, &a_subject).unwrap().unwrap();
        let first = forward.clone();
        let undo_b = forward.apply(&b_cert, &b, &b_subject).unwrap().unwrap();
        let both = forward.clone();
        assert_eq!(forward.own(anchor), Uint512::from(2u64));
        assert_eq!(forward.undo(&undo_a), Err(CreditError::InvalidUndo));
        assert_eq!(forward, both);

        let mut reverse = CertifiedCreditIndex::default();
        reverse.apply(&b_cert, &b, &b_subject).unwrap().unwrap();
        reverse.apply(&a_cert, &a, &a_subject).unwrap().unwrap();
        assert_eq!(reverse.root(), forward.root());
        assert_eq!(reverse.undo(&undo_b), Err(CreditError::InvalidUndo));

        forward.undo(&undo_b).unwrap();
        assert_eq!(forward, first);
        assert_eq!(forward.undo(&undo_b), Err(CreditError::InvalidUndo));
        forward.undo(&undo_a).unwrap();
        assert_eq!(forward, empty);
        forward.apply(&a_cert, &a, &a_subject).unwrap().unwrap();
        forward.apply(&b_cert, &b, &b_subject).unwrap().unwrap();
        assert_eq!(forward, both);
    }

    #[test]
    fn overflowing_anchor_total_leaves_all_indexes_untouched() {
        let anchor = id(1);
        let (original, subject, certified) = verified_credit_fixture(anchor, 1, id(2), false);
        let mut index = CertifiedCreditIndex::default();
        index.own.insert(anchor, Uint512::MAX);
        let before = index.clone();
        assert_eq!(index.apply(&certified, &original, &subject), Err(CreditError::Identity(Gc2IdentityError::ScoreOverflow)));
        assert_eq!(index, before);
    }
}
