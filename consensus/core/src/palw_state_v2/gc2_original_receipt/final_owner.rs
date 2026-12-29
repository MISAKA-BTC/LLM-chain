//! Full-width selected Final ownership. The legacy 32-byte label is only a
//! transport consistency check for a source that already fixes the 64-byte attempt.
use super::{PREFIX, SOURCE_PREFIX, read_source};
use super::super::{PalwChainStateV2, qf1_terminal_court::{TABLE, POST_FINAL_SUBJECT}};
use crate::{Hash64, palw_gc2::container_attempt_label,
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference};
use std::io::{self, ErrorKind};

pub(crate) const FINAL_ATTEMPT: &[u8] = b"gc2/final-attempt/v1/";
fn invalid() -> io::Error {
    io::Error::new(ErrorKind::InvalidData, "GC2 Final owner differs from its full-width immutable source")
}
pub(crate) fn final_attempt_key(attempt: Hash64) -> Vec<u8> {
    [FINAL_ATTEMPT, attempt.as_byte_slice()].concat()
}
fn source_for_claim(route: &PalwKernelRouteStateV1, claim: Hash64)
    -> io::Result<Option<super::OriginalSource>>
{
    let source = read_source(route, claim)?;
    if source.is_none() && route.aux.contains_key(&(TABLE, [PREFIX, claim.as_byte_slice()].concat())) {
        return Err(invalid());
    }
    Ok(source)
}
fn owner(route: &PalwKernelRouteStateV1, attempt: Hash64) -> io::Result<Option<Hash64>> {
    let Some(raw) = route.aux.get(&(TABLE, final_attempt_key(attempt))) else { return Ok(None) };
    if raw.len() != 128 || attempt == Hash64::default() { return Err(invalid()); }
    let (claim, final_owner): (Hash64, Hash64) = borsh::from_slice(raw)?;
    let source = source_for_claim(route, claim)?.ok_or_else(invalid)?;
    if source.subject.attempt != attempt { return Err(invalid()); }
    check_work_owner(route, &source, final_owner).map(Some)
}

pub(crate) fn selected_final_owner(route: &PalwKernelRouteStateV1, source: &super::OriginalSource) -> io::Result<Hash64> {
    let attempt = source.subject.attempt;
    let (claim, final_owner): (Hash64, Hash64) = route.aux_row(TABLE, &final_attempt_key(attempt)).ok_or_else(invalid)?;
    if attempt == Hash64::default() || claim != source.subject.original_id { return Err(invalid()); }
    check_work_owner(route, source, final_owner)
}

fn check_work_owner(route: &PalwKernelRouteStateV1, source: &super::OriginalSource, final_owner: Hash64) -> io::Result<Hash64> {
    let work = [b"W".as_slice(), source.subject.work_key.as_byte_slice()].concat();
    let work_owner: Option<(Hash64, u64)> = route.aux_row(TABLE, &work);
    if final_owner == Hash64::default() || work_owner.map(|(id, _)| id) != Some(final_owner) { return Err(invalid()); }
    Ok(final_owner)
}

impl PalwChainStateV2 {
    /// Lookup authority by the complete canonical attempt. No legacy label lookup.
    pub fn gc2_final_attempt_owner(&self, attempt: Hash64) -> io::Result<Option<Hash64>> {
        self.kernel_route.as_ref().map_or(Ok(None), |route| owner(route, attempt))
    }
    /// A watcher with no local packet can still reconcile a retained GC2
    /// Original without fetching pruned transaction bodies. No label fallback.
    pub fn gc2_final_owner_at_slot(&self, claim: Hash64, original: Hash64, close: Hash64, slot: u64) -> io::Result<Option<Hash64>> {
        let Some(route) = &self.kernel_route else { return Ok(None) };
        let Some(source) = source_for_claim(route, claim)? else { return Ok(None) };
        if (source.original_block, source.work.execution_anchor, source.work.exec_slot) != (original, close, slot) {
            return Err(invalid());
        }
        let selected = owner(route, source.subject.attempt)?;
        if self.qf1_post_final_subject(claim).is_some_and(|marker| selected != Some(marker)) {
            return Err(invalid());
        }
        Ok(selected)
    }
    pub(crate) fn gc2_final_attempt_for(&self, reference: Moe2AwardReference) -> io::Result<Option<Hash64>> {
        Ok(self.gc2_award_identity_for(reference)?.map(|(attempt, _)| attempt))
    }

    /// Resolve both replay guards from a single authenticated Original.
    pub(crate) fn gc2_award_identity_for(&self, reference: Moe2AwardReference) -> io::Result<Option<(Hash64, Hash64)>> {
        let Some(route) = &self.kernel_route else { return Ok(None) };
        let Some(source) = source_for_claim(route, reference.claim)? else { return Ok(None) };
        if reference.close != source.work.execution_anchor || reference.slot != source.work.exec_slot
            || reference.reservation != source.reservation
            || reference.attempt != container_attempt_label(source.subject.attempt)
        { return Err(invalid()); }
        Ok(Some((source.subject.attempt, source.subject.work_key)))
    }
    pub fn qf1_final_attempt_owner_for(&self, reference: Moe2AwardReference) -> io::Result<Option<Hash64>> {
        match self.gc2_final_attempt_for(reference)? {
            Some(attempt) => self.gc2_final_attempt_owner(attempt),
            None => Ok(self.qf1_final_attempt_owner(&reference.attempt)),
        }
    }
    /// Retained funding has a claim and a container label. The claim, never the
    /// label, resolves the GC2 source before full-width Final ownership is read.
    pub(crate) fn qf1_final_attempt_owner_for_claim(&self, claim: Hash64, label: &[u8; 32])
        -> io::Result<Option<Hash64>>
    {
        let Some(route) = &self.kernel_route else { return Ok(None) };
        match source_for_claim(route, claim)? {
            Some(source) => {
                if container_attempt_label(source.subject.attempt) != *label { return Err(invalid()); }
                owner(route, source.subject.attempt)
            }
            None => Ok(self.qf1_final_attempt_owner(label)),
        }
    }
}

pub(super) fn validate_snapshot(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    for ((_, key), _) in route.aux.range((TABLE, FINAL_ATTEMPT.to_vec())..)
        .take_while(|((table, key), _)| *table == TABLE && key.starts_with(FINAL_ATTEMPT))
    {
        let attempt = Hash64::from_bytes(key[FINAL_ATTEMPT.len()..].try_into().map_err(|_| invalid())?);
        owner(route, attempt)?.ok_or_else(invalid)?;
    }
    // A selected post-Final GC2 source may not lose its canonical index while
    // retaining the legacy-shaped public Final receipt or work row.
    for ((_, key), _) in route.aux.range((TABLE, SOURCE_PREFIX.to_vec())..)
        .take_while(|((table, key), _)| *table == TABLE && key.starts_with(SOURCE_PREFIX))
    {
        let claim = Hash64::from_bytes(key[SOURCE_PREFIX.len()..].try_into().map_err(|_| invalid())?);
        let Some(raw) = route.aux.get(&(TABLE, [POST_FINAL_SUBJECT.as_slice(), claim.as_byte_slice()].concat())) else { continue };
        let final_owner: Hash64 = borsh::from_slice(raw)?;
        let source = source_for_claim(route, claim)?.ok_or_else(invalid)?;
        if owner(route, source.subject.attempt)? != Some(final_owner) { return Err(invalid()); }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::params::palw_t12_shipped_params,
        palw_kernel_route_v1::palw_kernel_route_policy_v1,
        palw_mode_v2::PalwConsensusMode,
        palw_state_v2::{PalwBlockContextV2, PalwStateDeltaV2, PalwTransitionExtrasV1,
            TransitionBuilder, apply_delta_v2, revert_delta_v2}};

    #[test]
    fn canonical_final_index_ignores_legacy_label_owner_and_replays_exactly() {
        let h = Hash64::from_u64_word;
        let manifest = super::super::source::tests::forfeiture_manifest_fixture();
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(41), h(42)), None, Default::default());
        let claim = super::super::source::tests::install_forfeiture_source(
            &mut route, &manifest, h(7), 3, h(81), h(31), h(5), 30);
        let source = read_source(&route, claim).unwrap().unwrap();
        let label = container_attempt_label(source.subject.attempt);
        route.aux.insert((TABLE, [b"T".as_slice(), &label].concat()), borsh::to_vec(&h(250)).unwrap());
        let mut parent = PalwChainStateV2::genesis();
        parent.kernel_route = Some(route);
        let reference = Moe2AwardReference { close: source.work.execution_anchor, slot: source.work.exec_slot,
            attempt: label, claim, reservation: source.reservation };
        assert_eq!(parent.qf1_final_attempt_owner(&label), Some(h(250)));
        assert_eq!(parent.qf1_final_attempt_owner_for(reference).unwrap(), None);
        let params = palw_t12_shipped_params();
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!("v2") };
        let extras = PalwTransitionExtrasV1::default();
        let mut builder = TransitionBuilder::new(&parent, &bundle.state, false, false, false, false, &extras);
        builder.write_kernel_row_encoded_v1(TABLE, &final_attempt_key(source.subject.attempt), Some(&(claim, h(251)))).unwrap();
        builder.write_kernel_row_encoded_v1(TABLE, &[b"W".as_slice(), source.subject.work_key.as_byte_slice()].concat(), Some(&(h(251), 9u64))).unwrap();
        assert_eq!(builder.state.qf1_final_attempt_owner_for(reference).unwrap(), Some(h(251)));
        let point = PalwBlockContextV2 { block: h(252), daa_score: 40, blue_score: 40, subsidy: 0 };
        let delta = PalwStateDeltaV2 { point, entries: builder.entries };
        let applied = apply_delta_v2(&parent, &delta, &bundle.state).unwrap();
        assert_eq!(applied.qf1_final_attempt_owner_for(reference).unwrap(), Some(h(251)));
        let at_slot = |state: &PalwChainStateV2, slot| state.gc2_final_owner_at_slot(claim, source.original_block, reference.close, slot);
        assert_eq!(at_slot(&applied, reference.slot).unwrap(), Some(h(251)));
        assert!(at_slot(&applied, reference.slot + 1).is_err());
        validate_snapshot(applied.kernel_route.as_ref().unwrap()).unwrap();
        let reverted = revert_delta_v2(&applied, &delta, &bundle.state).unwrap();
        assert_eq!(reverted.kernel_route, parent.kernel_route);
        assert_eq!(at_slot(&reverted, reference.slot).unwrap(), None);
        assert_eq!(reverted.qf1_final_attempt_owner_for(reference).unwrap(), None);
        let mut wrong = reference; wrong.slot += 1;
        assert!(applied.qf1_final_attempt_owner_for(wrong).is_err());
        assert!(applied.qf1_final_attempt_owner_for_claim(claim, &[1; 32]).is_err());
        let mut corrupted = applied.kernel_route.as_ref().unwrap().clone();
        corrupted.aux.insert((TABLE, final_attempt_key(source.subject.attempt)), borsh::to_vec(&(claim, h(253))).unwrap());
        assert!(validate_snapshot(&corrupted).is_err());
    }
}
