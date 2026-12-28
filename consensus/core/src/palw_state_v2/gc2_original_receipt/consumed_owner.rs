//! A full-width attempt can fund one selected settlement, shared by the
//! private MOE2 and MOE3 writers. Container-label maps retain legacy data only.
use super::{SOURCE_PREFIX, read_source};
use super::super::{PalwChainStateV2, PalwStateV2Error, TransitionBuilder, qf1_terminal_court::TABLE};
use crate::{Hash64, palw_kernel_route_v1::PalwKernelRouteStateV1,
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference};
use std::io::{self, ErrorKind};

pub(crate) const CONSUMED_ATTEMPT: &[u8] = b"gc2/consumed-attempt/v1/";
fn key(attempt: Hash64) -> Vec<u8> { [CONSUMED_ATTEMPT, attempt.as_byte_slice()].concat() }
fn invalid() -> io::Error { io::Error::new(ErrorKind::InvalidData, "GC2 consumed attempt differs from its immutable source") }
/// Fixed-width row; a corrupt length cannot enlarge the bounded sweep.
pub(super) fn extent(route: &PalwKernelRouteStateV1, attempt: Hash64) -> io::Result<usize> {
    match route.aux.get(&(TABLE, key(attempt))) {
        None => Ok(0), Some(raw) if raw.len() == 128 => Ok(128), Some(_) => Err(invalid()),
    }
}

/// The caller holds the reauthenticated Original. Do not follow a foreign row
/// to another source or fall back to the legacy label if its owner is absent.
pub(crate) fn matches_source(route: &PalwKernelRouteStateV1, source: &super::OriginalSource,
    reference: Moe2AwardReference, work: Hash64) -> io::Result<bool> {
    if source.subject.original_id != reference.claim || source.subject.work_key != work
        || source.work.execution_anchor != reference.close || source.work.exec_slot != reference.slot
        || source.reservation != reference.reservation
        || crate::palw_gc2::container_attempt_label(source.subject.attempt) != reference.attempt
    { return Err(invalid()); }
    // Some archive readers reconstruct the reference from the Original
    // itself. Independently check the retained issue against that reference,
    // including a versioned close/slot after the market retry was retired.
    // This also protects immediate reads between a reorg and the next scan.
    use super::super::moe3_award::{IssuedFunding, row};
    if let Some(bytes) = route.aux.get(&(TABLE, row(b'U', reference.claim.as_byte_slice()))) {
        let issued: IssuedFunding = borsh::from_slice(bytes)?;
        if issued.attempt != reference.attempt || issued.expiry_close_slot.is_some_and(|pair| pair != (reference.close, reference.slot)) {
            return Err(invalid());
        }
    }
    let Some(raw) = route.aux.get(&(TABLE, key(source.subject.attempt))) else { return Ok(false) };
    if raw.len() != 128 { return Err(invalid()); }
    let owner: (Hash64, Hash64) = borsh::from_slice(raw)?;
    Ok(owner == (reference.claim, work))
}
pub(crate) fn read(route: &PalwKernelRouteStateV1, attempt: Hash64) -> io::Result<Option<(Hash64, Hash64)>> {
    let Some(raw) = route.aux.get(&(TABLE, key(attempt))) else { return Ok(None) };
    if raw.len() != 128 || attempt == Hash64::default() { return Err(invalid()); }
    let (claim, work): (Hash64, Hash64) = borsh::from_slice(raw)?;
    let source = read_source(route, claim)?.ok_or_else(invalid)?;
    if source.subject.attempt != attempt || source.subject.work_key != work { return Err(invalid()); }
    Ok(Some((claim, work)))
}
impl PalwChainStateV2 {
    pub fn gc2_consumed_attempt_work(&self, attempt: Hash64) -> io::Result<Option<Hash64>> {
        self.kernel_route.as_ref().map_or(Ok(None), |route| read(route, attempt).map(|row| row.map(|(_, work)| work)))
    }
}

/// Called only by a successful ordinary award writer in the same journal.
/// Returns false for a legacy source so its existing 32-byte maps are untouched.
pub(crate) fn retain_attempt_consumption(
    builder: &mut TransitionBuilder<'_>, reference: Moe2AwardReference, work: Hash64,
) -> Result<bool, PalwStateV2Error> {
    let bad = || PalwStateV2Error::DeltaMismatch("GC2 attempt consumption conflicts with selected source or prior settlement");
    let Some(attempt) = builder.state.gc2_final_attempt_for(reference).map_err(|_| bad())? else { return Ok(false) };
    let route = builder.state.kernel_route.as_ref().ok_or_else(bad)?;
    let source = read_source(route, reference.claim).map_err(|_| bad())?.ok_or_else(bad)?;
    if source.subject.work_key != work || read(route, attempt).map_err(|_| bad())?.is_some() { return Err(bad()); }
    builder.write_kernel_row_encoded_v1(TABLE, &key(attempt), Some(&(reference.claim, work)))?;
    Ok(true)
}

pub(super) fn validate_snapshot(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    for ((_, row), _) in route.aux.range((TABLE, CONSUMED_ATTEMPT.to_vec())..)
        .take_while(|((table, row), _)| *table == TABLE && row.starts_with(CONSUMED_ATTEMPT))
    {
        let attempt = Hash64::from_bytes(row[CONSUMED_ATTEMPT.len()..].try_into().map_err(|_| invalid())?);
        read(route, attempt)?.ok_or_else(invalid)?;
    }
    // Native MOE3 receipts cannot survive a missing GC2 consumption row. The
    // private MOE2 state-map checker performs the corresponding cross-check.
    for ((_, row), _) in route.aux.range((TABLE, SOURCE_PREFIX.to_vec())..)
        .take_while(|((table, row), _)| *table == TABLE && row.starts_with(SOURCE_PREFIX))
    {
        let claim = Hash64::from_bytes(row[SOURCE_PREFIX.len()..].try_into().map_err(|_| invalid())?);
        let Some(raw) = route.aux.get(&(TABLE, [b"MOE3r".as_slice(), claim.as_byte_slice()].concat())) else { continue };
        let receipt: super::super::moe3_award::AwardReceipt = borsh::from_slice(raw)?;
        let source = read_source(route, claim)?.ok_or_else(invalid)?;
        if read(route, source.subject.attempt)? != Some((claim, receipt.work)) { return Err(invalid()); }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::params::palw_t12_shipped_params, palw_mode_v2::PalwConsensusMode,
        palw_kernel_route_v1::palw_kernel_route_policy_v1,
        palw_state_v2::{PalwBlockContextV2, PalwStateDeltaV2, PalwTransitionExtrasV1, apply_delta_v2, revert_delta_v2}};
    #[test]
    fn final_preflight_separates_legacy_moe2_and_gc2_attempt_ownership() {
        let h = Hash64::from_u64_word;
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(41), h(42)), None, Default::default());
        let manifest = super::super::source::tests::forfeiture_manifest_fixture();
        let claim = super::super::source::tests::install_forfeiture_source(&mut route, &manifest, h(7), 3, h(81), h(31), h(5), 30);
        let source = read_source(&route, claim).unwrap().unwrap();
        let label = crate::palw_gc2::container_attempt_label(source.subject.attempt);
        let gc2 = Moe2AwardReference { claim, attempt: label, close: h(7), slot: 3, reservation: h(81) };
        let legacy = Moe2AwardReference { claim: h(88), ..gc2 };
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(route);
        legacy.check_parent_unspent(&state).unwrap();
        state.private_moe2_attempt_uses.insert(label, h(89));
        assert!(legacy.check_parent_unspent(&state).is_err());
        gc2.check_parent_unspent(&state).unwrap();
        // A sibling award with a distinct attempt can own the same Work.
        // Replacing the selected branch must remove only the active owner's guard.
        let work = source.subject.work_key;
        state.private_moe2_work_uses.insert(work, h(90));
        assert!(gc2.check_parent_unspent(&state).is_err());
        state.private_moe2_work_uses.remove(&work);
        let work_row = (TABLE, super::super::super::moe3_award::row(b'w', work.as_byte_slice()));
        state.kernel_route.as_mut().unwrap().aux.insert(work_row.clone(), borsh::to_vec(&h(91)).unwrap());
        assert!(gc2.check_parent_unspent(&state).is_err());
        state.kernel_route.as_mut().unwrap().aux.remove(&work_row);
        gc2.check_parent_unspent(&state).unwrap();
        let wrong_slot = Moe2AwardReference { slot: 4, ..gc2 };
        assert!(wrong_slot.check_parent_unspent(&state).is_err());
        let consumed = (TABLE, key(source.subject.attempt));
        state.kernel_route.as_mut().unwrap().aux.insert(consumed, borsh::to_vec(&(claim, source.subject.work_key)).unwrap());
        assert!(gc2.check_parent_unspent(&state).is_err());
    }

    #[test]
    fn gc2_consumption_is_full_width_single_use_and_journaled() {
        let h = Hash64::from_u64_word;
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(41),h(42)),None,Default::default());
        let manifest = super::super::source::tests::forfeiture_manifest_fixture();
        let claim = super::super::source::tests::install_forfeiture_source(&mut route,&manifest,h(7),3,h(81),h(31),h(5),30);
        let source = read_source(&route,claim).unwrap().unwrap();
        let label = crate::palw_gc2::container_attempt_label(source.subject.attempt);
        route.aux.insert((TABLE,[b"MOE3a".as_slice(),&label].concat()),borsh::to_vec(&h(90)).unwrap());
        let mut parent = PalwChainStateV2::genesis();parent.kernel_route=Some(route);
        let reference=Moe2AwardReference{claim,attempt:label,close:h(7),slot:3,reservation:h(81)};
        assert!(parent.moe3_attempt_consumed(&label));
        assert!(reference.check_parent_unspent(&parent).is_ok());
        parent.kernel_route.as_mut().unwrap().aux.insert((TABLE,[b"MOE3w".as_slice(),source.subject.work_key.as_byte_slice()].concat()),
            borsh::to_vec(&claim).unwrap());
        assert!(!parent.moe3_award_owns_consumption(reference,source.subject.work_key).unwrap());
        let params=palw_t12_shipped_params();
        let PalwConsensusMode::ConsensusV2(bundle)=&params.palw_consensus_mode else {panic!("v2")};
        let extras=PalwTransitionExtrasV1::default();
        let mut builder=TransitionBuilder::new(&parent,&bundle.state,false,false,false,false,&extras);
        assert!(retain_attempt_consumption(&mut builder,reference,source.subject.work_key).unwrap());
        assert!(retain_attempt_consumption(&mut builder,reference,source.subject.work_key).is_err());
        assert!(reference.check_parent_unspent(&builder.state).is_err());
        let delta=PalwStateDeltaV2{point:PalwBlockContextV2{block:h(91),daa_score:40,blue_score:40,subsidy:0},entries:builder.entries};
        let child=apply_delta_v2(&parent,&delta,&bundle.state).unwrap();
        assert_eq!(child.gc2_consumed_attempt_work(source.subject.attempt).unwrap(),Some(source.subject.work_key));
        assert!(child.moe3_award_owns_consumption(reference,source.subject.work_key).unwrap());
        let mut wrong=reference; wrong.slot+=1;
        assert!(child.moe3_award_owns_consumption(wrong,source.subject.work_key).is_err());
        assert_eq!(revert_delta_v2(&child,&delta,&bundle.state).unwrap().kernel_route,parent.kernel_route);
    }
}
