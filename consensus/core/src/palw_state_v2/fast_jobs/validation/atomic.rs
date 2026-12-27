//! Compare only the rows touched by an admission, handoff or fee release.
//! Delta entries retain forward old/new values even when replayed backwards.
use super::*;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct JobChanges {
    expected: BTreeMap<Vec<u8>, (Hash64, bool)>,
    observed: BTreeMap<Vec<u8>, (Hash64, bool)>,
    moved: BTreeMap<u64, (Hash64, Hash64)>,
}

fn held(job: &AcceptedJobOfferV1) -> bool {
    job.original_fee_paid.is_none() && !job.original_fee_released
}

fn active(job: &AcceptedJobOfferV1) -> bool {
    matches!(job.phase, JobPhaseV1::Queued) || held(job)
}

impl JobChanges {
    pub(super) fn offer(
        &mut self,
        id: Hash64,
        prior: Option<&AcceptedJobOfferV1>,
        next: &AcceptedJobOfferV1,
    ) -> Result<(), PalwStateV2Error> {
        if prior.is_some_and(held) != held(next)
            && self.expected.insert(fee_key(next.offer.original_fee.input), (id, held(next))).is_some()
        {
            return Err(INVALID);
        }
        if prior.is_some_and(active) != active(next)
            && self.expected.insert(key(ACTIVE, id), (next.offer.lease, active(next))).is_some()
        {
            return Err(INVALID);
        }
        // Only native review Jobs are handed to FFEXE002. Legacy grants
        // retain their own admission and never synthesize a V2 receipt.
        if next.offer.version == 2
            && prior.is_some_and(|row| row.phase == JobPhaseV1::Queued)
            && let JobPhaseV1::ExecBound { slot, reservation, .. } = next.phase
            && self.moved.insert(slot, (id, reservation)).is_some()
        {
            return Err(INVALID);
        }
        Ok(())
    }

    pub(super) fn index(&mut self, k: &[u8], old: Option<&[u8]>, new: Option<&[u8]>) -> Result<(), PalwStateV2Error> {
        let (raw, added) = match (old, new) {
            (None, Some(raw)) => (raw, true),
            (Some(raw), None) => (raw, false),
            _ => return Err(INVALID),
        };
        if let Some(raw) = k.strip_prefix(FEE_LOCK) {
            borsh::from_slice::<TransactionOutpoint>(raw).map_err(|_| INVALID)?;
        } else if !k.strip_prefix(ACTIVE).is_some_and(|suffix| suffix.len() == 64) {
            return Err(INVALID);
        }
        let owner = borsh::from_slice::<Hash64>(raw).map_err(|_| INVALID)?;
        if self.observed.insert(k.to_vec(), (owner, added)).is_some() {
            return Err(INVALID);
        }
        Ok(())
    }

    pub(super) fn finish(self, state: &PalwChainStateV2, delta: &PalwStateDeltaV2, revert: bool) -> Result<(), PalwStateV2Error> {
        if self.expected != self.observed {
            return Err(INVALID);
        }
        execution::check_delta(state, delta, revert, &self.moved)
    }
}

#[cfg(test)]
mod tests;
