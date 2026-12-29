//! Local purchasing estimate for a finite follow-on series. Only the native
//! selected-history witness can verify ancestry, release custody or pay out.
use super::{Hash64, PalwChainStateV2, Uint512, invalid, io};
use crate::palw_state_v2::{court6h::CourtTerminalKindV1, qf1_terminal_court::deferred_award_contract};
use std::collections::BTreeSet;
use crate::palw_state_v2::confirmation_quantity::ConfirmationQuantity;

#[derive(Debug)]
pub struct FollowOnEstimate {
    retained_gap: Gap,
    projected_gap: Gap,
    projected_jobs: usize,
}

impl serde::Serialize for FollowOnEstimate {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut fields = serializer.serialize_struct("FollowOnEstimate", 4)?;
        fields.serialize_field("retainedGap", &self.retained_gap)?;
        fields.serialize_field("projectedGap", &self.projected_gap)?;
        fields.serialize_field("projectedJobs", &self.projected_jobs)?;
        fields.serialize_field("confirmationQuantity", &self.confirmation_quantity())?;
        fields.end()
    }
}

impl FollowOnEstimate {
    /// Captured before any in-flight Job was added to the forecast.
    pub fn confirmation_quantity(&self) -> ConfirmationQuantity {
        let selected = &self.retained_gap;
        ConfirmationQuantity::gc2(selected.required_depth, selected.depth,
            selected.required_work, Uint512::from_le_bytes(selected.work_le_hex.as_bytes()))
    }

    /// A positive estimate may only withhold a fresh signature.
    pub fn wait_for_work(&self) -> bool {
        self.projected_gap.depth == 0 && self.projected_gap.work_le_hex == Hash64::default()
    }

    /// Scheduling only. In-flight work can reduce a purchase estimate,
    /// never a certified balance, a required depth or a native debit.
    pub fn projected_shortfall(&self) -> (u32, Hash64) {
        (self.projected_gap.depth, self.projected_gap.work_le_hex)
    }
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Gap {
    depth: u32,
    work_le_hex: Hash64,
    #[serde(skip)]
    required_depth: u32,
    #[serde(skip)]
    required_work: Uint512,
}

pub(super) struct Projection {
    own: Hash64,
    capacity: usize,
    required_depth: u32,
    required_work: Uint512,
    works: BTreeSet<Hash64>,
    attempts: BTreeSet<Hash64>,
    rows: Vec<(Uint512, Hash64)>,
}

impl Projection {
    pub(super) fn for_request(request: &super::Gc2ConfirmationRequestV1<'_>) -> Self {
        Self {
            own: request.source.subject.work_key,
            capacity: request.capacity,
            required_depth: request.manifest.confirmation_depth,
            required_work: Uint512::from_le_bytes(request.manifest.confirmation_work_le),
            works: BTreeSet::new(),
            attempts: BTreeSet::new(),
            rows: Vec::new(),
        }
    }

    pub(super) fn snapshot(&mut self) -> (Gap, usize) {
        (self.gap(), self.rows.len())
    }

    pub(super) fn finish(mut self, retained_gap: Gap, retained: usize) -> FollowOnEstimate {
        FollowOnEstimate { retained_gap, projected_jobs: self.rows.len() - retained, projected_gap: self.gap() }
    }

    pub(super) fn add(&mut self, work: Hash64, attempt: Hash64, anchor: Hash64, weight: Uint512) -> io::Result<()> {
        self.add_checked(work, attempt, anchor, weight, || Ok(()))
    }

    pub(super) fn add_checked(
        &mut self, work: Hash64, attempt: Hash64, anchor: Hash64, weight: Uint512,
        reserve: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        if work == self.own || weight == Uint512::ZERO || self.works.contains(&work) || self.attempts.contains(&attempt) {
            return Err(invalid("invalid or repeated follow-on Work/Attempt"));
        }
        reserve()?;
        self.works.insert(work);
        self.attempts.insert(attempt);
        self.rows.push((weight, anchor));
        Ok(())
    }

    // Count a shared anchor only once for depth. Respect the original witness
    // capacity even when more authorized jobs exist than can fit in one proof.
    fn gap(&mut self) -> Gap {
        self.rows.sort_unstable_by(|a, b| b.cmp(a));
        let mut remaining = self.required_work;
        let mut slots = self.capacity;
        let mut anchors = BTreeSet::new();
        let mut chosen = BTreeSet::new();
        for distinct in [true, false] {
            for (index, &(weight, anchor)) in self.rows.iter().enumerate() {
                if slots == 0 || (distinct && anchors.len() == self.required_depth as usize) {
                    break;
                }
                if chosen.contains(&index) || (distinct && anchors.contains(&anchor)) {
                    continue;
                }
                chosen.insert(index);
                anchors.insert(anchor);
                slots -= 1;
                remaining = if remaining > weight { remaining - weight } else { Uint512::ZERO };
            }
        }
        let depth = self.required_depth - anchors.len().min(self.required_depth as usize) as u32;
        Gap {
            depth,
            required_depth: self.required_depth,
            required_work: self.required_work,
            work_le_hex: Hash64::from_bytes(remaining.to_le_bytes()),
        }
    }
}

impl PalwChainStateV2 {
    /// Read only the last completed native sweep and the caller's finite,
    /// selected, still-booked Originals. No count is a maturity receipt.
    pub fn moe3_follow_on_estimate(&self, claim: Hash64, pending: &[Hash64]) -> io::Result<Option<FollowOnEstimate>> {
        let Some(route) = &self.kernel_route else { return Ok(None) };
        let Some(source) = self.gc2_original_source(claim)? else { return Ok(None) };
        let Some(manifest) = self.gc2_protocol_manifest()? else { return Ok(None) };
        let Some(point) = self.last_point() else { return Ok(None) };
        let Some(award) = self.moe3_award_receipt(claim) else { return Ok(None) };
        let Some(custody) = self.moe3_deferred_custody_view(claim).map_err(|_| invalid("invalid follow-on custody"))? else {
            return Ok(None);
        };
        if custody.phase != super::super::DeferredCustodyPhase::Locked || custody.maturity.is_some() {
            return Ok(None);
        }
        let Some(terms) = deferred_award_contract(route, claim) else { return Ok(None) };
        source.check_manifest(&manifest)?;
        let profile = source.work.protocol_profile;
        if !crate::palw_gc2::registration::funds_court_fault(source.version)
            || self.gc2_consensus_fault_receipt(profile)?.is_some()
            || !self.qf1_v5_release_court_ready(claim, point.daa_score).map_err(invalid)?
            || custody.worker_forfeiture.is_some()
        {
            return Ok(None);
        }
        let Some(own) = self.gc2_confirmation_receipt(source.subject.work_key)? else { return Ok(None) };
        if own.original != claim || own.attempt != source.subject.attempt || own.execution_anchor != source.work.execution_anchor
            || award.work != source.subject.work_key || award.reservation != source.reservation {
            return Err(invalid("follow-on origin differs from selected award"));
        }
        let Some((search, capacity)) =
            super::super::gc2_discovery::selected_search(route, claim, award.block, profile, terms.economic_depth,
                manifest.maturity, (source.work.genesis_hash, source.open_daa))
                .map_err(invalid)?
        else {
            return Ok(None);
        };
        if search.has_more() || capacity < manifest.confirmation_depth as usize {
            return Ok(None);
        }
        let mut projection = Projection {
            own: source.subject.work_key,
            capacity,
            required_depth: manifest.confirmation_depth,
            required_work: Uint512::from_le_bytes(manifest.confirmation_work_le),
            works: BTreeSet::new(),
            attempts: BTreeSet::new(),
            rows: Vec::new(),
        };
        for &work in search.keys() {
            let Some(cert) = self.gc2_confirmation_receipt(work)? else { return Ok(None) };
            if cert.original == claim || cert.attempt == source.subject.attempt {
                return Err(invalid("retained follow-on confirmation aliases its origin"));
            }
            let Some(original) = self.gc2_original_source(cert.original)? else { return Ok(None) };
            original.check_manifest(&manifest)?;
            if original.subject.work_key != work
                || original.subject.attempt != cert.attempt
                || original.work.execution_anchor != cert.execution_anchor
            {
                return Err(invalid("retained follow-on confirmation changed Original"));
            }
            projection.add(work, cert.attempt, cert.execution_anchor, Uint512::from_le_bytes(cert.weight_le))?;
        }
        let (retained_gap, retained) = projection.snapshot();
        for &prior in pending {
            if self.moe3_follow_on_resolved(prior)? {
                continue;
            }
            let Some(job) = self.gc2_original_source(prior)? else { continue };
            job.check_manifest(&manifest)?;
            if self.qf1_original_receipt(prior) != Some((job.original_block, job.deadline))
                || self.winner_work_material_bytes(job.reservation).unwrap_or_default() == 0
                || self.fast_final_court_terminal(prior)?.is_some_and(|r| r.kind == CourtTerminalKindV1::ClosedRefuted)
                || (point.daa_score >= job.deadline && self.minimal_native_final_receipt(prior)?.is_none())
            {
                continue;
            }
            let weight = crate::palw_gc2::work_weight(&job.work.ticket_target, &job.subject.ticket)
                .map_err(|_| invalid("ineligible follow-on Ticket"))?;
            projection.add(job.subject.work_key, job.subject.attempt, job.work.execution_anchor, weight)?;
        }
        Ok(Some(projection.finish(retained_gap, retained)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(id: u64) -> Hash64 {
        Hash64::from_u64_word(id)
    }

    fn projection() -> Projection {
        Projection {
            own: h(1),
            capacity: 2,
            required_depth: 2,
            required_work: Uint512::from(10u64),
            works: BTreeSet::new(),
            attempts: BTreeSet::new(),
            rows: Vec::new(),
        }
    }

    #[test]
    fn failed_monitor_growth_neither_skips_the_original_nor_charges_a_duplicate() {
        let mut p = projection();
        let w = Uint512::from(4u64);
        assert!(p.add_checked(h(2), h(3), h(4), w, || Err(io::ErrorKind::WouldBlock.into())).is_err());
        assert_eq!(p.snapshot().1, 0);
        p.add_checked(h(2), h(3), h(4), w, || Ok(())).unwrap();
        assert!(p.add_checked(h(5), h(3), h(4), w, || unreachable!()).is_err());
        assert_eq!(p.snapshot().1, 1);
    }

    #[test]
    fn projected_jobs_never_enter_selected_quantity_and_reorg_reopens_both_gaps() {
        let mut p = projection();
        p.add(h(2), h(12), h(42), Uint512::from(6u64)).unwrap();
        let retained_gap = p.gap();
        p.add(h(3), h(13), h(43), Uint512::from(4u64)).unwrap();
        let estimate = FollowOnEstimate { retained_gap, projected_gap: p.gap(), projected_jobs: 1 };
        assert!(estimate.wait_for_work());
        assert!(estimate.confirmation_quantity().needs_follow_on());
        let observed = serde_json::to_value(&estimate).unwrap();
        assert_eq!(observed["confirmationQuantity"]["certifiedDepth"], 1);
        assert_eq!(observed["confirmationQuantity"]["missingDepth"], 1);
        assert_eq!(observed["projectedGap"]["depth"], 0);
        assert!(observed["projectedGap"].get("coverage").is_none());
        assert_eq!(estimate.confirmation_quantity().work.unwrap().certified_le_hex, Hash64::from_bytes(Uint512::from(6u64).to_le_bytes()));
        let lost = FollowOnEstimate { retained_gap: projection().gap(), projected_gap: projection().gap(), projected_jobs: 0 }
            .confirmation_quantity();
        assert_eq!((lost.certified_depth, lost.missing_depth), (0, 2));
        assert_eq!(lost.work.unwrap().missing_le_hex, Hash64::from_bytes(Uint512::from(10u64).to_le_bytes()));
    }

    #[test]
    fn only_independent_anchors_and_sufficient_weight_defer_fresh_purchases() {
        let mut p = projection();
        p.add(h(2), h(12), h(42), Uint512::from(6u64)).unwrap();
        let retained_gap = p.gap();
        assert_eq!(retained_gap.depth, 1);
        assert_eq!(retained_gap.work_le_hex, Hash64::from_bytes(Uint512::from(4u64).to_le_bytes()));
        p.add(h(3), h(13), h(42), Uint512::from(5u64)).unwrap();
        assert_eq!(p.gap().depth, 1);
        p.add(h(4), h(14), h(43), Uint512::from(3u64)).unwrap();
        // Capacity is two. The same-anchor spare cannot be added as a third.
        assert_eq!(p.gap().depth, 0);
        assert_eq!(p.gap().work_le_hex, Hash64::from_bytes(Uint512::from(1u64).to_le_bytes()));
        p.add(h(5), h(15), h(44), Uint512::from(4u64)).unwrap();
        let estimate = FollowOnEstimate { retained_gap, projected_gap: p.gap(), projected_jobs: 3 };
        assert!(estimate.wait_for_work());
        assert_eq!(estimate.retained_gap.depth, 1);
    }

    #[test]
    fn in_flight_jobs_change_only_the_purchase_projection_and_must_be_reobserved() {
        for (anchor, enough) in [(42, false), (43, true)] {
            let mut p = projection();
            p.add(h(2), h(12), h(42), Uint512::from(6u64)).unwrap();
            let (gap, count) = p.snapshot();
            p.add(h(3), h(13), h(anchor), Uint512::from(4u64)).unwrap();
            let estimate = p.finish(gap, count);
            assert_eq!(estimate.projected_jobs, 1);
            assert_eq!(estimate.retained_gap.depth, 1);
            assert_eq!(estimate.retained_gap.work_le_hex, Hash64::from_bytes(Uint512::from(4u64).to_le_bytes()));
            assert_eq!(estimate.wait_for_work(), enough);
            assert_eq!(estimate.projected_shortfall(), (if enough { 0 } else { 1 }, Hash64::default()));
        }
        let mut restored = projection();
        restored.add(h(2), h(12), h(42), Uint512::from(6u64)).unwrap();
        let (gap, count) = restored.snapshot();
        let estimate = restored.finish(gap, count);
        assert_eq!(estimate.projected_jobs, 0);
        assert!(!estimate.wait_for_work());
    }

    #[test]
    fn same_attempt_own_and_empty_work_cannot_cover_shortfall() {
        let mut p = projection();
        let weight = Uint512::from(12u64);
        p.add(h(2), h(12), h(42), weight).unwrap();
        for (work, attempt, w) in [(2, 13, weight), (3, 12, weight), (1, 14, weight), (4, 15, Uint512::ZERO)] {
            assert!(p.add(h(work), h(attempt), h(43), w).is_err());
        }
        let estimate = FollowOnEstimate { retained_gap: p.gap(), projected_gap: p.gap(), projected_jobs: 0 };
        assert!(!estimate.wait_for_work());
        assert_eq!(estimate.projected_gap.depth, 1);
    }
}
