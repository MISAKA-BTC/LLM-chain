//! Reconcile actual service debits with typed writer receipts during the
//! existing journal walk. No receipt, even if present, authorizes a debit.
use super::*;
use kaspa_consensus_core::palw_positive_assignment_funds_v2::{
    assignment_payment_follows_v2, fixed_service_purpose_v2, record_fixed_service_purpose_v2,
};
use misaka_palw_positive_contract::assignment::{AssignmentRoleV2, rows::AssignmentSettlementFundingV2 as Source};

// One operation per transaction. Admission DATA is a second event of
// Open/Join, whereas retention DATA is itself the named payment proof.
// Only use the transaction position to find a candidate. Compare the full
// selected origin and, for retention, the complete payload identity below.
fn carrier(at: AcceptedOrigin) -> (u64, u32) {
    (at.accepted_blue_score, at.accepted_tx_ordinal)
}

pub(super) struct Proof {
    at: (u64, u32),
    link: usize,
    purpose: AssignmentMetadataPurposeV2,
    required: bool,
    seen: bool,
    // Carried through the second sort so a later receipt never uses
    // the current prover's budget or the whole physical profile.
    max_bytes: u64,
    max_duration: u64,
}

impl Payments<'_> {
    pub(super) fn index_services(
        &mut self,
        aux: &PositiveAuxRowsV2,
        a: &AssignmentRow,
        heap: u64,
        work: u64,
        frames: u64,
        material: Option<&AssignmentAdmissionMaterialV2>,
    ) -> StoreResult<()> {
        self.work = bound(add(self.work, self.links.len() as u64)?, work)?;
        let n = self.links.iter().filter(|l| l.service).count();
        if n == 0 {
            return Ok(());
        }
        let count = n as u64;
        if count > frames {
            return Err(corrupt("more paid services than journal events"));
        }
        let bytes = mul(count, size_of::<Proof>() as u64)?;
        self.heap = bound(add(self.heap, bytes)?, heap)?;
        let bits = u64::from(u64::BITS - count.leading_zeros());
        // Reuse one index, first by original admission and then by
        // writer carrier. Reserve both sorts and the extra grouping pass.
        let sort = mul(mul(4, count)?, bits)?;
        let search = mul(frames, add(bits, 1)?)?;
        let scans = add(self.links.len() as u64, mul(4, count)?)?;
        let index_work = add(add(sort, search)?, scans)?;
        self.work = bound(add(self.work, index_work)?, work)?;
        let lease = self._lease.as_mut().ok_or_else(|| capacity("missing service index reservation"))?;
        lease.grow_pending_memory_v1(bytes).map_err(|e| capacity(&e.to_string()))?;
        self.services.try_reserve_exact(n).map_err(|_| capacity("service index allocation"))?;
        if self.services.capacity() > n {
            return Err(capacity("service index exceeds reservation"));
        }
        lease.materialized_v1();
        let terms = &a.bundle.terms;
        let mut previous = None;
        for (i, link) in self.links.iter().enumerate().filter(|(_, l)| l.service) {
            // Classification, original-source reconciliation, then
            // at most one match with the retained writer record.
            self.work = bound(add(self.work, mul(3, link.raw.len() as u64)?)?, work)?;
            let s = payment(link.key, link.raw)?;
            // A and every J pay the same fixed worker. A change of
            // funding source cannot restart its ServiceFee sequence.
            // C's service receipts belong to the separate Case journal.
            if previous.as_ref().map_or(s.ordinal != 0, |p| !assignment_payment_follows_v2(p, &s)) {
                return Err(corrupt("nonconsecutive fixed service payment across original sources"));
            }
            previous = Some(s);
            let admitted = match s.funding {
                Source::Poster => a.admission_material,
                Source::Prover(bond) => {
                    let key = NativeRowKey::AssignmentRole { assignment: s.assignment, role: AssignmentRoleV2::Prover, bond }.encode();
                    let raw = aux.get(&(KERNEL_AUX_TABLE, key.clone())).ok_or_else(|| corrupt("missing paid prover role"))?;
                    self.work = bound(add(self.work, raw.len() as u64)?, work)?;
                    let NativeRowBody::AssignmentRole(r) = decode(&key, raw)? else {
                        return Err(corrupt("paid prover role kind"));
                    };
                    if r.funding.is_none() || r.admission.origin != r.origin {
                        return Err(corrupt("paid service lacks its personal Join"));
                    }
                    r.admission
                }
            };
            let purpose = fixed_service_purpose_v2(admitted, &s)
                .ok_or_else(|| corrupt("paid service differs from its admission or debit order"))?;
            // Revision one could pay for the original signed admission
            // without recording a separate writer event. Reconcile it if present.
            self.services.push(Proof {
                at: carrier(admitted.origin),
                link: i,
                purpose,
                required: purpose != AssignmentMetadataPurposeV2::Admission || (terms.version, terms.revision) != (2, 1),
                seen: false,
                max_bytes: 0,
                max_duration: 0,
            });
        }
        // A later writer transaction can change the receipt digest
        // without creating a second retention unit. Tie every payment
        // back to its original Open/Join, including retired providers.
        // One admission per native transaction, irrespective of event.
        self.services.sort_unstable_by_key(|p| p.at);
        for group in self.services.chunk_by_mut(|a, b| a.at == b.at) {
            let mut units = [false; 2];
            let original = group[0].at;
            let mut source = None;
            let mut left = material.map_or(a.bundle.funding.max_fee, |m| m.money.fee.min(a.bundle.funding.max_fee));
            let mut bytes = material.map_or(u64::MAX, |m| m.money.usage.retained_bytes);
            let mut duration = terms.reserve_until_daa.checked_sub(a.origin.accepted_daa).unwrap_or_default();
            if let Some(m) = material {
                duration = duration.min(m.money.retention_daa);
            }
            for proof in group {
                if !record_fixed_service_purpose_v2(&mut units, proof.purpose) {
                    return Err(corrupt("repeated service purpose for the same original funding"));
                }
                let link = &self.links[proof.link];
                let s = payment(link.key, link.raw)?;
                match source.replace(s.funding) {
                    None => {
                        if let Source::Prover(prover) = s.funding {
                            let key = NativeRowKey::AssignmentProverFunding { assignment: s.assignment, prover }.encode();
                            let raw = aux.get(&(KERNEL_AUX_TABLE, key.clone())).ok_or_else(|| corrupt("missing paid Join funding"))?;
                            self.work = bound(add(self.work, raw.len() as u64)?, work)?;
                            let NativeRowBody::AssignmentProverFunding(f) = decode(&key, raw)? else {
                                return Err(corrupt("paid Join funding kind"));
                            };
                            if carrier(f.funding_origin) != original {
                                return Err(corrupt("paid Join funding differs from its original role"));
                            }
                            left = f.fee.initial.min(f.consent.max_fee);
                            bytes = f.consent.max_retained_bytes;
                            duration = f.consent.retention_until_daa.checked_sub(f.funding_origin.accepted_daa).unwrap_or_default();
                        }
                    }
                    Some(owner) if owner != s.funding => return Err(corrupt("two sources claim the same admission")),
                    Some(_) => {}
                }
                left = left.checked_sub(s.amount).ok_or_else(|| corrupt("fixed services exceed original fee leg"))?;
                if proof.purpose == AssignmentMetadataPurposeV2::FixedMetadataRetention {
                    if duration == 0 || bytes == 0 {
                        return Err(corrupt("paid retention has no original storage interval"));
                    }
                    proof.max_bytes = bytes;
                    proof.max_duration = duration;
                }
                proof.at = carrier(s.receipt.origin);
            }
        }
        self.services.sort_unstable_by_key(|p| p.at);
        if self.services.windows(2).any(|w| w[0].at == w[1].at) {
            return Err(corrupt("same writer service paid twice"));
        }
        Ok(())
    }

    pub(crate) fn check_metadata_payment(
        &mut self,
        frame: &AssignmentJournalFrameRow,
        receipt: &AssignmentMetadataReceiptV2,
    ) -> StoreResult<Option<u64>> {
        let h = &frame.header;
        let Ok(i) = self.services.binary_search_by_key(&carrier(h.origin), |p| p.at) else {
            return Ok(None); // Unpaid metadata is not evidence of a missing debit.
        };
        let proof = &mut self.services[i];
        if proof.seen {
            return Err(corrupt("repeated paid metadata"));
        }
        let link = &self.links[proof.link];
        let s = payment(link.key, link.raw)?;
        let matches = match receipt.purpose {
            AssignmentMetadataPurposeV2::Admission => h.is_receipt_of(s.receipt.origin),
            AssignmentMetadataPurposeV2::FixedMetadataRetention => {
                frame.payload == s.receipt && receipt.bytes > 0 && receipt.bytes <= proof.max_bytes
            }
        };
        if !matches
            || proof.purpose != receipt.purpose
            || h.assignment != s.assignment
            || receipt.assignment != s.assignment
            || s.party != receipt.provider
            || s.amount == 0
            || s.amount != receipt.fee
        {
            return Err(corrupt("paid service differs from its original metadata receipt"));
        }
        proof.seen = true;
        Ok((proof.purpose == AssignmentMetadataPurposeV2::FixedMetadataRetention).then_some(proof.max_duration))
    }

    pub(in super::super) fn finish_services(&self) -> StoreResult<()> {
        if self.services.iter().any(|p| p.required && !p.seen) {
            return Err(corrupt("paid service missing retained metadata"));
        }
        Ok(())
    }
}
