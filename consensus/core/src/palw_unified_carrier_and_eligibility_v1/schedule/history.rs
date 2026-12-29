//! Find the funded freeze and release carriers by their selected acceptance
//! positions. Coordinates from RPC or a relay are unnecessary. All limits
//! apply to the whole search, including retransmissions.
use super::*;
use crate::{api::ConsensusApi, palw_tb1::publication::PublicationLimits};
use std::io::{self, Error, ErrorKind};

#[derive(Clone, Copy)]
pub struct FoundBatch {
    pub stability: ScheduleStability,
    pub carrier: Hash64,
    pub transaction: Hash64,
    pub accepted_in: Hash64,
}

impl FoundBatch {
    pub fn batch<'a>(self, freeze: &'a ScheduleFreeze, freeze_block: Hash64, suite: Hash64, timing: ScheduleTimingPlan) -> ScheduleBatch<'a> {
        ScheduleBatch { freeze, freeze_block, stability: self.stability, suite, timing,
            carrier: self.carrier, batch_tx: self.transaction, accepting: self.accepted_in }
    }
}

/// Collect the selected path (exclusive freeze, inclusive tip) within the
/// signed scan budget. Check its direction before reading transaction bodies.
fn selected_path(native: &dyn ConsensusApi, block: Hash64, mut cursor: Hash64, max_blocks: usize)
    -> io::Result<Vec<(Hash64, u64)>> {
    let mut path = Vec::new();
    let mut previous_score = None;
    while cursor != block {
        if path.len() >= max_blocks {
            return Err(Error::new(ErrorKind::InvalidData, "SCHEDULE certificate history exceeds block budget"));
        }
        let header = native.get_header(cursor).map_err(Error::other)?;
        if header.hash != cursor || previous_score.is_some_and(|upper| header.blue_score >= upper) {
            return Err(Error::new(ErrorKind::InvalidData, "non-descending SCHEDULE ancestry"));
        }
        path.push((cursor, header.blue_score));
        previous_score = Some(header.blue_score);
        cursor = native.get_selected_parent_hash(cursor).map_err(Error::other)?;
    }
    path.reverse();
    Ok(path)
}

impl ScheduleRound {
    /// Resolve a real three-seat certificate on this selected prefix before
    /// releasing a share. The release gate also checks the present tip's time
    /// and that the reservation remains open.
    pub fn find_stability(
        &self, native: &dyn ConsensusApi, tip: Hash64, prepared: &SchedulePreparation<'_>,
        timing: ScheduleTimingPlan, max_blocks: usize, mut remaining_entries: usize, mut candidate_checks: usize,
    ) -> io::Result<Option<ScheduleStability>> {
        let freeze = &prepared.freeze;
        if timing.commitment()? != self.timing_plan || freeze.tb1_round_ref(self.suite, self.timing_plan) != self.round_ref() {
            return Err(Error::new(ErrorKind::InvalidData, "SCHEDULE stability lookup differs from prepared round"));
        }
        let freeze_id = freeze.tb1_freeze_id(self.round_ref(), &prepared.qualification().root(), prepared.freeze_block);
        for (accepted_in, blue) in selected_path(native, prepared.freeze_block, tip, max_blocks)? {
            if blue >= timing.release_from { break; }
            let mut found = None;
            visit_schedule_carriers_at(native, accepted_in, &mut remaining_entries, |carrier, tx| {
                if found.is_none() {
                    found = self.stability_from_record(native, prepared, freeze_id, accepted_in, carrier, tx, &mut candidate_checks)?;
                }
                Ok(())
            })?;
            if found.is_some() { return Ok(found); }
        }
        Ok(None)
    }

    fn stability_from_record(
        &self, native: &dyn ConsensusApi, prepared: &SchedulePreparation<'_>, freeze_id: Hash64,
        accepted_in: Hash64, carrier: Hash64, tx: SchedulePayload<'_>, candidate_checks: &mut usize,
    ) -> io::Result<Option<ScheduleStability>> {
        if !tx.payload.strip_prefix(SCHEDULE_FREEZE_TAG.as_slice()).is_some_and(|suffix| suffix.starts_with(freeze_id.as_byte_slice())) {
            return Ok(None);
        }
        debit(candidate_checks)?;
        let candidate = ScheduleStability { accepted_in, carrier, transaction: tx.id() };
        match candidate.verified_id(native, &prepared.freeze, prepared.freeze_block, self.round_ref(), prepared) {
            Ok(_) => Ok(Some(candidate)),
            Err(err) if err.kind() == ErrorKind::InvalidData => Ok(None),
            Err(err) => Err(err),
        }
    }

    /// Find a batch for a prospective certificate (marker=None), or resolve
    /// the exact batch named by a historical certificate at its own parent.
    /// Result order is selected-chain order, then native acceptance order.
    /// A caller reading an existing certificate must still obtain its seed
    /// with published_seed(), which authenticates the actual coinbase marker.
    pub fn find_certificate_batch(
        &self, native: &dyn ConsensusApi, parent: Hash64, certificate_blue: u64, marker: Option<&[u8; 64]>,
        prepared: &SchedulePreparation<'_>, timing: ScheduleTimingPlan, limits: PublicationLimits,
        max_blocks: usize, remaining_entries: usize, candidate_checks: usize,
    ) -> io::Result<Option<FoundBatch>> {
        self.find_verified_batch(native, parent, certificate_blue, marker, prepared, timing, limits,
            max_blocks, remaining_entries, candidate_checks).map(|entry| entry.map(|(batch, _)| batch))
    }

    /// Use the exact marker already reconstructed by the bounded search.
    /// This never returns a seed or skips the accepting block's verification.
    pub fn find_template_marker(
        &self, native: &dyn ConsensusApi, parent: Hash64, certificate_blue: u64,
        prepared: &SchedulePreparation<'_>, timing: ScheduleTimingPlan, limits: ScheduleLimits,
    ) -> io::Result<Option<ScheduleTemplateMarker>> {
        self.find_verified_batch(native, parent, certificate_blue, None, prepared, timing, limits.publication(),
            usize::try_from(limits.max_span).unwrap_or(usize::MAX), limits.max_entries as usize, limits.max_entries as usize)
            .map(|entry| entry.map(|(_, verified)| verified))
    }

    fn find_verified_batch(
        &self, native: &dyn ConsensusApi, parent: Hash64, certificate_blue: u64, marker: Option<&[u8; 64]>,
        prepared: &SchedulePreparation<'_>, timing: ScheduleTimingPlan, limits: PublicationLimits,
        max_blocks: usize, mut remaining_entries: usize, mut candidate_checks: usize,
    ) -> io::Result<Option<(FoundBatch, ScheduleTemplateMarker)>> {
        let freeze = &prepared.freeze;
        let block = prepared.freeze_block;
        let invalid = |why| Error::new(ErrorKind::InvalidData, why);
        if timing.commitment()? != self.timing_plan || freeze.tb1_round_ref(self.suite, self.timing_plan) != self.round_ref() {
            return Err(invalid("SCHEDULE history differs from the prepared round"));
        }
        if !(timing.release_from..timing.deadline_exclusive).contains(&certificate_blue) { return Ok(None); }
        let freeze_id = freeze.tb1_freeze_id(self.round_ref(), &prepared.qualification().root(), block);
        let path = selected_path(native, block, parent, max_blocks)?;
        if path.last().is_some_and(|(_, position)| *position >= certificate_blue) {
            return Err(invalid("candidate certificate does not follow its selected parent"));
        }
        let mut stability = None;
        let mut result = None;
        for (accepted_in, blue) in path {
            visit_schedule_carriers_at(native, accepted_in, &mut remaining_entries, |carrier, tx| {
                if result.is_some() { return Ok(()); }
                if blue < timing.release_from && stability.is_none() {
                    stability = self.stability_from_record(native, prepared, freeze_id, accepted_in, carrier, tx, &mut candidate_checks)?;
                } else if blue >= timing.release_from && tx.payload.starts_with(b"TB1REL01")
                    && let Some(stability) = stability
                {
                    debit(&mut candidate_checks)?;
                    let found = FoundBatch { stability, carrier, transaction: tx.id(), accepted_in };
                    let batch = found.batch(freeze, block, self.suite, timing);
                    let before = crate::pq_accounts::auth_limits::ReadMark::current();
                    match batch.template_marker(native, parent, certificate_blue, prepared, limits) {
                        Ok(verified) if marker.is_none() || verified.for_candidate(parent, certificate_blue) == marker => {
                            // Without a mined marker, also hold the exact
                            // freeze + release reread of checked_publication.
                            // Admission performs that reread for real. The
                            // search and any losing trials are never replayed.
                            if marker.is_none() && let Some(before) = before {
                                before.since()?.replay()?;
                            }
                            result = Some((found, verified));
                        }
                        Ok(_) => (),
                        Err(err) if err.kind() == ErrorKind::InvalidData => (),
                        Err(err) => return Err(err),
                    }
                }
                Ok(())
            })?;
            if result.is_some() { break; }
        }
        Ok(result)
    }
}

fn debit(remaining: &mut usize) -> io::Result<()> {
    *remaining = remaining.checked_sub(1)
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "SCHEDULE certificate reconstruction exceeds verification budget"))?;
    Ok(())
}
