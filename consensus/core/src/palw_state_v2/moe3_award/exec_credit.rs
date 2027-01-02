//! RFC-0014 credit issuance at the first authenticated economic maturity.
//! The SCHEDULE policy is an independent activation gate. Existing monetary
//! custody, Court clocks and retention terms are not rewritten by this right.
use super::maturity_receipt::{CustodyOpening, MATURE, MaturityReceipt, claim_key, custody_opening};
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1;

/// Read the retained maturity contract, including the GC2 positive-work
/// witness when applicable. An issued right cannot turn a locked award into
/// a mature one merely by adding the old fixed-width expiry row.
fn deferred_maturity(
    route: &PalwKernelRouteStateV1,
    claim: Hash64,
    award: &AwardReceipt,
) -> Result<Option<MaturityReceipt>, &'static str> {
    let terms = super::super::qf1_terminal_court::deferred_award_contract(route, claim);
    let locked = route.aux.get(&(TABLE, row(b'L', claim.as_byte_slice())));
    let Some(terms) = terms else {
        let gc2 =
            super::super::gc2_original_receipt::read_source(route, claim).map_err(|_| "invalid EXEC credit Original ownership")?;
        if locked.is_some() || gc2.is_some() {
            return Err("deferred EXEC credit lost its original contract");
        }
        return Ok(None);
    };
    let raw = locked.ok_or("deferred EXEC credit lost its original custody")?;
    let locked = LockedAward::decode_bounded(raw, raw.len())?;
    let funding: IssuedFunding =
        route.aux_row(TABLE, &row(b'U', claim.as_byte_slice())).ok_or("deferred EXEC credit lost its original funding")?;
    let opening = custody_opening(route, claim, &locked, award, &funding)?;
    let maturity = opening.maturity.ok_or("deferred EXEC credit has no authenticated maturity receipt")?;
    if maturity.policy != terms.policy_digest {
        return Err("EXEC credit maturity differs from its original contract");
    }
    Ok(Some(maturity))
}

/// The ordinary maturity fold invokes this after writing and checking the
/// immutable receipt and its atomic monetary effects. A later observation,
/// market retry or profile activation cannot backfill an already mature work.
pub(super) fn issue_on_first_maturity(
    builder: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    claim: Hash64,
    award: &AwardReceipt,
    opening: &CustodyOpening,
) -> Result<(), PalwStateV2Error> {
    let bad = PalwStateV2Error::DeltaMismatch;
    let Some(policy) = builder.extras.exec_schedule_policy else { return Ok(()) };
    let point = builder.state.last_point().copied().ok_or(bad("missing EXEC credit maturity point"))?;
    if !builder.extras.testnet_winner_contracts || point.daa_score < policy.activation_daa || policy.credit_lifetime_daa == 0 {
        return Ok(());
    }
    let parent_route = parent.kernel_route.as_ref().ok_or(bad("missing EXEC credit maturity parent"))?;
    if parent_route.aux.contains_key(&(TABLE, claim_key(MATURE, claim))) {
        return Ok(());
    }
    // The caller obtained this opening through the same final custody check
    // that validates all monetary effects. Reuse its bounded decoded receipt.
    let maturity = opening.maturity.as_ref().ok_or(bad("EXEC credit requires authenticated first maturity"))?;
    if !builder.state.model_mining_authorized_at_cut(award.model, point.daa_score, builder.extras.current_protocol_cut)
        || builder.state.bond(&award.miner).is_none_or(|bond| bond.status != PalwBondStatusV2::Active)
        || builder
            .state
            .execution_close_role_assignment(maturity.close)
            .map_err(|_| bad("invalid EXEC credit native close authority"))?
            .is_none()
    {
        return Ok(());
    }
    let route = builder.state.kernel_route.as_ref().ok_or(bad("missing EXEC credit maturity state"))?;
    if !route.aux.contains_key(&(TABLE, claim_key(MATURE, claim)))
        || maturity.matured_at != point.block
        || maturity.matured_daa != point.daa_score
        || maturity.award != award.block
    {
        return Err(bad("EXEC credit issuance differs from the first native maturity"));
    }
    let funding = builder.state.moe3_issued_funding(claim).ok_or(bad("missing EXEC credit funding owner"))?;
    if !builder
        .state
        .moe3_award_owns_consumption(maturity.reference(claim, &funding, award), award.work)
        .map_err(|_| bad("invalid EXEC credit work ownership"))?
    {
        return Err(bad("EXEC credit differs from the original consumed work"));
    }
    let key = row(b'e', award.work.as_byte_slice());
    if route.aux.contains_key(&(TABLE, key.clone())) {
        return Err(bad("EXEC credit already issued before first maturity"));
    }
    let expiry = point.daa_score.checked_add(policy.credit_lifetime_daa).ok_or(bad("EXEC credit expiry overflow"))?;
    builder.write_kernel_row_encoded_v1(TABLE, &key, Some(&expiry))
}

impl PalwKernelRouteStateV1 {
    /// Read a right from an already authenticated native state. Keep ordinary
    /// SCHEDULE lookups fixed-size; the import check below revalidates the
    /// complete variable-size custody proof before such a state is admitted.
    pub(in crate::palw_state_v2) fn issued_exec_credit(&self, work: Hash64) -> Option<(AwardReceipt, Hash64, u64)> {
        let expiry: u64 = self.aux_row(TABLE, &row(b'e', work.as_byte_slice()))?;
        let claim: Hash64 = self.aux_row(TABLE, &row(b'w', work.as_byte_slice()))?;
        let award: AwardReceipt = self.aux_row(TABLE, &row(b'r', claim.as_byte_slice()))?;
        let source_claim: Hash64 = self.aux_row(TABLE, &row(b's', award.source.as_byte_slice()))?;
        if expiry == 0 || award.work != work || source_claim != claim {
            return None;
        }
        award.check_conservation().ok()?;
        Some((award, claim, expiry))
    }

    /// Preserve historical eight-byte immediate issuances. A deferred issuance
    /// must also reopen its exact original maturity, GC2 confirmations and
    /// monetary custody during full or pruned native-state restoration.
    pub(in crate::palw_state_v2) fn check_issued_exec_credit_maturity(&self, work: Hash64) -> Result<(), &'static str> {
        let (award, claim, expiry) = self.issued_exec_credit(work).ok_or("invalid EXEC credit issuance owner")?;
        if let Some(daa) = super::minimal_review::credit_maturity(self, claim, &award)? {
            if expiry <= daa {
                return Err("minimal EXEC credit expires before first monetary maturity");
            }
            return Ok(());
        }
        if deferred_maturity(self, claim, &award)?.is_some_and(|maturity| expiry <= maturity.matured_daa) {
            return Err("deferred EXEC credit expires before its first maturity");
        }
        Ok(())
    }
}

#[cfg(test)]
pub(super) mod tests;
