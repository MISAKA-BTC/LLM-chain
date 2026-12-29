//! Reopen native GC2CRT03 prerequisites at their actual signed EXEC and
//! Original. This supplies signer and funding provenance only. Neither the
//! funded G14SUP02 consent nor a C1 is a dedicated publication or Start.
use super::*;
use crate::{
    block::Block,
    palw_model_market_v1::moe2::award_reference::Moe2AwardSource,
    palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1 as Fault,
    palw_tb1::{exec_close_carrier::ExecCloseCarrier, qf1_original_carrier::authenticate_certified_original},
};

pub(super) fn failure(error: io::Error) -> Error {
    match error.kind() {
        io::ErrorKind::WouldBlock | io::ErrorKind::OutOfMemory => Error::NativeContextUnavailable(Fault::CapacityUnavailable),
        io::ErrorKind::NotFound => Error::NativeContextUnavailable(Fault::HistoryUnavailable),
        _ => mismatch(error),
    }
}

fn compare(reg: &Registered, context: &[u8], owner: &[u8], consent: Option<&[u8]>) -> io::Result<()> {
    if context != reg.context.as_slice() || owner != reg.owner.as_slice() || consent != Some(reg.consent.as_slice()) {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn retained(state: &State, block: Hash64, limit: u64) -> io::Result<Block> {
    let missing = || io::Error::from(io::ErrorKind::NotFound);
    let (size, _) = state.qf1_source_extent_v1(block)?.ok_or_else(missing)?;
    if size > limit {
        return Err(invalid());
    }
    // This verifies the committed body and transaction IDs under the
    // existing native allocation lease, not an unauthenticated block cache.
    state.qf1_retained_source_body(block)?.ok_or_else(missing)
}

/// Recheck the actual two retained carriers at the original admission
/// and at each first approval/certification, never on every empty update.
pub(super) fn changed(before: Option<Selected>, row: &Selected) -> bool {
    before.is_none_or(|old| old.g14 != row.g14 || old.certificate != row.certificate)
}

pub(super) fn reopen(state: &State, row: &Selected) -> io::Result<()> {
    let source = state.gc2_original_source(row.claim)?.ok_or_else(invalid)?;
    let limit = state.qf1_deadlines(row.claim).ok_or_else(invalid)?.source_body_bytes;
    if source.reservation != row.reservation || source.original_block != row.original.block || source.subject.work_key != row.work {
        return Err(invalid());
    }
    let body = retained(state, row.original.block, limit)?;
    let close = retained(state, source.work.execution_anchor, limit)?;
    state.check_gc2_court_origins_v3(source.work.network_id, row.claim, &body, &close)
}

/// The selected grant reopens EXEC owner, payer and contract approvals.
/// A publication or Start also reopens the Original, its GC2 annex and
/// supplier consent. A possible final part separately authenticates the
/// Original and annex in judge_measured_native_v1, even on a cache hit.
fn reread_checks(approvals: u64, reopen_origin: bool, may_judge: bool) -> io::Result<u64> {
    if approvals == 0 {
        return Err(invalid());
    }
    approvals
        .checked_add(2)
        .and_then(|n| n.checked_add(if reopen_origin { 3 } else { 0 }))
        .and_then(|n| n.checked_add(if may_judge { 2 } else { 0 }))
        .ok_or_else(invalid)
}

impl State {
    /// Shape-only accounting. No issuer or supplier verifier can run on
    /// this path. The authenticated state is re-opened in the actual fold.
    pub fn gc2_court_recheck_v3(&self, tx: &crate::tx::Transaction) -> io::Result<u64> {
        use court::accepted;
        if !accepted::matches(tx) {
            return Ok(0);
        }
        let Some(route) = self.kernel_route.as_ref() else { return Ok(0) };
        let shape = accepted::authorization_shape(&tx.payload)?;
        let claim = shape.claim;
        let Some(row) = read::<Selected>(route, CLAIM, claim)? else { return Ok(0) };
        let reg = read::<Registered>(route, REGISTER, row.reservation)?.ok_or_else(invalid)?;
        let approvals = crate::pq_accounts::auth_limits::court_approvals(&reg.context)?;
        if row.claim != claim {
            return Err(invalid());
        }
        reread_checks(u64::try_from(approvals).map_err(|_| invalid())?, shape.reopen_origin, shape.may_judge)
    }

    /// The caller has leased and authenticated these two retained bodies.
    /// Keep the same branch-local reader for regular acceptance and both
    /// IBD modes. Never look up today's owner or substitute another slot.
    pub fn check_gc2_court_origins_v3(&self, chain: Hash64, claim: Hash64, body: &Block, close: &Block) -> io::Result<()> {
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        let row = read::<Selected>(route, CLAIM, claim)?.ok_or_else(invalid)?;
        let reg = read::<Registered>(route, REGISTER, row.reservation)?.ok_or_else(invalid)?;
        if row.claim != claim
            || body.hash() != row.original.block
            || body.header.daa_score != row.original.daa
            || close.hash() != reg.block
            || close.header.daa_score != reg.accepted_daa
        {
            return Err(invalid());
        }
        let raw = Moe2AwardSource::from_transactions(body.transactions.iter()).map_err(|_| invalid())?;
        let reference = raw.reference;
        if (reference.claim, reference.close, reference.slot, reference.reservation) != (claim, reg.block, reg.slot, row.reservation) {
            return Err(invalid());
        }
        let receipt = self.tb1_exec_close_receipt(reg.block).ok_or_else(invalid)?;
        if receipt.selected_parent() != reg.parent {
            return Err(invalid());
        }
        let (context, owner, consent) =
            ExecCloseCarrier::accepted_authority_bytes(close, &receipt, reg.slot).map_err(|_| invalid())?;
        compare(&reg, context, owner, consent)?;
        let (_, exec, _, signed) =
            authenticate_certified_original(&chain.as_bytes(), self, raw, close, body).map_err(|_| invalid())?;
        if signed != context || exec.court_v3.is_none() {
            return Err(invalid());
        }
        self.check_gc2_response_original_v3(chain, body, reference, &exec)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn completed_single_and_continued_cases_reserve_the_original_pair_again() {
        let ordinary = reread_checks(3, true, false).unwrap();
        assert_eq!(ordinary, 8);
        assert_eq!(reread_checks(3, true, true).unwrap(), ordinary + 2);
        assert_eq!(reread_checks(3, false, true).unwrap(), 7);
        assert!(reread_checks(0, false, true).is_err());
        assert!(reread_checks(u64::MAX - 6, true, true).is_err());
    }
    #[test]
    fn same_slot_must_reopen_both_original_approvals_and_the_exact_envelope() {
        let row = Registered {
            block: Hash64::from_u64_word(2),
            parent: Hash64::from_u64_word(1),
            accepted_daa: 8,
            slot: 1,
            context: vec![1, 2],
            owner: vec![3, 4],
            funder: vec![5, 6],
            consent: vec![7, 8],
        };
        let restored: Registered = borsh::from_slice(&borsh::to_vec(&row).unwrap()).unwrap();
        compare(&restored, &row.context, &row.owner, Some(&row.consent)).unwrap();
        assert!(compare(&restored, &row.context, &row.owner, None).is_err());
        assert!(compare(&restored, &[1, 3], &row.owner, Some(&row.consent)).is_err());
        assert!(compare(&restored, &row.context, &row.consent, Some(&row.owner)).is_err());
        assert!(compare(&restored, &row.context, &row.owner, Some(&[7])).is_err());
    }
    #[test]
    fn missing_origin_and_unavailable_capacity_are_not_publication_failures() {
        assert!(matches!(failure(io::ErrorKind::NotFound.into()), Error::NativeContextUnavailable(Fault::HistoryUnavailable)));
        for kind in [io::ErrorKind::WouldBlock, io::ErrorKind::OutOfMemory] {
            assert!(matches!(failure(kind.into()), Error::NativeContextUnavailable(Fault::CapacityUnavailable)));
        }
        assert!(matches!(failure(io::ErrorKind::InvalidData.into()), Error::DeltaMismatch(_)));
    }
}
