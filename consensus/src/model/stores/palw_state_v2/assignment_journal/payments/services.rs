//! Reconcile actual service debits with typed writer receipts during the
//! existing journal walk. No receipt, even if present, authorizes a debit.
use super::*;
use kaspa_consensus_core::palw_positive_assignment_funds_v2::{assignment_payment_follows_v2, fixed_service_purpose_v2};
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
}

impl Payments<'_> {
    pub(super) fn index_services(
        &mut self,
        aux: &PositiveAuxRowsV2,
        a: &AssignmentRow,
        heap: u64,
        work: u64,
        frames: u64,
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
        let sort = mul(mul(2, count)?, bits)?;
        let search = mul(frames, add(bits, 1)?)?;
        let scans = add(self.links.len() as u64, mul(2, count)?)?;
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
            // Reopen once for classification and at most once on a match.
            self.work = bound(add(self.work, mul(2, link.raw.len() as u64)?)?, work)?;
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
                at: carrier(s.receipt.origin),
                link: i,
                purpose,
                required: purpose != AssignmentMetadataPurposeV2::Admission || (terms.version, terms.revision) != (2, 1),
                seen: false,
            });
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
    ) -> StoreResult<()> {
        let h = &frame.header;
        let Ok(i) = self.services.binary_search_by_key(&carrier(h.origin), |p| p.at) else {
            return Ok(()); // Unpaid metadata is not evidence of a missing debit.
        };
        let proof = &mut self.services[i];
        if proof.seen {
            return Err(corrupt("repeated paid metadata"));
        }
        let link = &self.links[proof.link];
        let s = payment(link.key, link.raw)?;
        let matches = match receipt.purpose {
            AssignmentMetadataPurposeV2::Admission => h.is_receipt_of(s.receipt.origin),
            AssignmentMetadataPurposeV2::FixedMetadataRetention => frame.payload == s.receipt,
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
        Ok(())
    }

    pub(in super::super) fn finish_services(&self) -> StoreResult<()> {
        if self.services.iter().any(|p| p.required && !p.seen) {
            return Err(corrupt("paid service missing retained metadata"));
        }
        Ok(())
    }
}
