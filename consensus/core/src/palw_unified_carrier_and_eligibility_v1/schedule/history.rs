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

impl ScheduleRound {
    /// Find a batch for a prospective certificate (marker=None), or resolve
    /// the exact batch named by a historical certificate at its own parent.
    /// Result order is selected-chain order, then native acceptance order.
    /// A caller reading an existing certificate must still obtain its seed
    /// with published_seed(), which authenticates the actual coinbase marker.
    pub fn find_certificate_batch(
        &self, native: &dyn ConsensusApi, parent: Hash64, certificate_blue: u64, marker: Option<&[u8; 64]>,
        prepared: &SchedulePreparation<'_>, timing: ScheduleTimingPlan, limits: PublicationLimits,
        max_blocks: usize, mut remaining_entries: usize, mut candidate_checks: usize,
    ) -> io::Result<Option<FoundBatch>> {
        let freeze = &prepared.freeze;
        let block = prepared.freeze_block;
        let invalid = |why| Error::new(ErrorKind::InvalidData, why);
        if timing.commitment()? != self.timing_plan || freeze.tb1_round_ref(self.suite, self.timing_plan) != self.round_ref() {
            return Err(invalid("SCHEDULE history differs from the prepared round"));
        }
        if !(timing.release_from..timing.deadline_exclusive).contains(&certificate_blue) { return Ok(None); }
        let freeze_id = freeze.tb1_freeze_id(self.round_ref(), &prepared.qualification().root(), block);
        let mut path = Vec::new();
        let mut cursor = parent;
        let mut upper = certificate_blue;
        while cursor != block {
            if path.len() >= max_blocks { return Err(invalid("SCHEDULE certificate history exceeds block budget")); }
            let header = native.get_header(cursor).map_err(Error::other)?;
            if header.hash != cursor || header.blue_score >= upper {
                return Err(invalid("non-descending SCHEDULE ancestry"));
            }
            path.push((cursor, header.blue_score));
            upper = header.blue_score;
            cursor = native.get_selected_parent_hash(cursor).map_err(Error::other)?;
        }
        let mut stability = None;
        let mut result = None;
        for (accepted_in, blue) in path.into_iter().rev() {
            visit_schedule_carriers_at(native, accepted_in, &mut remaining_entries, |carrier, tx| {
                if result.is_some() { return Ok(()); }
                if blue < timing.release_from && stability.is_none()
                    && tx.payload.strip_prefix(SCHEDULE_FREEZE_TAG).is_some_and(|suffix| suffix.starts_with(freeze_id.as_byte_slice()))
                {
                    debit(&mut candidate_checks)?;
                    let candidate = ScheduleStability { accepted_in, carrier, transaction: tx.id() };
                    match candidate.verified_id(native, freeze, block, self.round_ref(), prepared) {
                        Ok(_) => stability = Some(candidate),
                        Err(err) if err.kind() == ErrorKind::InvalidData => (),
                        Err(err) => return Err(err),
                    }
                } else if blue >= timing.release_from && tx.payload.starts_with(b"TB1REL01")
                    && let Some(stability) = stability
                {
                    debit(&mut candidate_checks)?;
                    let found = FoundBatch { stability, carrier, transaction: tx.id(), accepted_in };
                    let batch = found.batch(freeze, block, self.suite, timing);
                    match batch.template_marker(native, parent, certificate_blue, prepared, limits) {
                        Ok(verified) if marker.is_none() || verified.for_candidate(parent, certificate_blue) == marker => result = Some(found),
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
