//! Root the model-specific owner of the existing registry reservation in the
//! same delta as its funding exposure. Untagged genesis reservations retain
//! their original release contract.
mod checked;
pub(super) mod common_tb1;
pub(super) mod formula;
pub(super) mod minimal_review;
pub(super) mod model_service;
pub(super) mod panel_v2;
pub(super) mod producer;
pub(crate) mod qf1;
pub(super) mod review_hold;
use super::qf1_terminal_court::{TABLE, key};
use super::*;
use crate::palw_bmr1::{Lot, Purpose, Source};

// The model prefix permits bounded enumeration of outstanding receipt rights.
// The claim row retains its original funding outpoint, quantum count and spent set.
fn receipt_key(model: Hash64, claim: Hash64) -> Vec<u8> {
    let mut bytes = vec![b'U'];
    bytes.extend_from_slice(model.as_byte_slice());
    bytes.extend_from_slice(claim.as_byte_slice());
    bytes
}

fn cancelled_receipt_key(id: Hash64) -> Vec<u8> {
    let mut key = b"BMR1/cancelled-receipt/".to_vec();
    key.extend_from_slice(id.as_byte_slice());
    key
}

impl PalwChainStateV2 {
    /// Hash the original claim, spent indices and the native budget that can
    /// still fund a receipt. Limit both claim reads and hashed indices.
    pub(super) fn bmr1_receipt_scope(&self, model: Hash64, limit: u32) -> Result<crate::palw_bmr1::ReceiptScope, PalwStateV2Error> {
        self.collect_bmr1_receipt_scope(model, limit, None)
    }

    pub(super) fn collect_bmr1_receipt_scope(
        &self,
        model: Hash64,
        limit: u32,
        mut cancellations: Option<&mut Vec<crate::palw_bmr1::ReceiptCancellation>>,
    ) -> Result<crate::palw_bmr1::ReceiptScope, PalwStateV2Error> {
        use crate::palw_bmr1::ReceiptScope;
        use crate::palw_bond_budget_v1::{PALW_BUDGET_BLOCK_UNIT_V1, PalwBudgetOriginV1};
        use sha3::{Digest, Sha3_512};
        let invalid = PalwStateV2Error::DeltaMismatch;
        let route = self.kernel_route.as_ref().ok_or(invalid("BMR1 receipt scope has no native ledger"))?;
        let prefix = key(b'U', &model.as_bytes());
        let mut hash = Sha3_512::new().chain_update(b"MISAKA/private/BMR1/receipt-rights/v1").chain_update(model.as_bytes());
        let mut scope = ReceiptScope { digest: Hash64::default(), claims: 0, remaining_quanta: 0, unissued_budget_sompi: 0 };
        let mut room = limit;
        for ((_, k), v) in route.aux.range((TABLE, prefix.clone())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(&prefix)) {
            room = room.checked_sub(1).ok_or(invalid("BMR1 receipt scope exceeds work limit"))?;
            let id = Hash64::from_bytes(k[prefix.len()..].try_into().map_err(|_| invalid("invalid BMR1 receipt key"))?);
            let funding: PalwBondKeyV2 = borsh::from_slice(v).map_err(|_| invalid("invalid BMR1 receipt funding"))?;
            let claim = self.claim(&id).ok_or(invalid("BMR1 receipt claim missing"))?;
            let PalwClaimSourceV2::FreePrompt { quanta, spent } = &claim.source else {
                return Err(invalid("BMR1 receipt source changed"));
            };
            let used = u32::try_from(spent.len()).map_err(|_| invalid("invalid BMR1 receipt spend count"))?;
            if claim.bond != funding
                || claim.class_id != model
                || matches!(claim.phase, PalwClaimPhaseV2::Voided { .. })
                || used >= *quanta
                || spent.last().is_some_and(|i| i >= quanta)
            {
                return Err(invalid("BMR1 receipt marker disagrees with claim"));
            }
            room = room.checked_sub(used).ok_or(invalid("BMR1 receipt scope exceeds work limit"))?;
            hash.update(id.as_bytes());
            hash.update(v);
            hash.update(claim.accepted_block.as_bytes());
            hash.update(claim.accepted_daa.to_le_bytes());
            hash.update(claim.execution_root.as_bytes());
            hash.update(claim.trace_retention_daa.to_le_bytes());
            hash.update(quanta.to_le_bytes());
            hash.update(used.to_le_bytes());
            for index in spent {
                hash.update(index.to_le_bytes());
            }
            let budget = self.bond_budget().and_then(|book| book.claim_row(&id));
            let mut unissued = 0;
            if let Some(row) = budget {
                if row.bond != funding
                    || row.accepted_daa != claim.accepted_daa
                    || row.model.is_some_and(|(class, _)| class != model)
                    || !matches!(row.origin, PalwBudgetOriginV1::FreePrompt | PalwBudgetOriginV1::Legacy)
                {
                    return Err(invalid("BMR1 receipt budget source changed"));
                }
                if row.origin == PalwBudgetOriginV1::FreePrompt
                    && (row.consumed.block_units > row.reserved.block_units
                        || u64::from(used).checked_mul(PALW_BUDGET_BLOCK_UNIT_V1) != Some(row.consumed.block_units))
                {
                    return Err(invalid("BMR1 receipt budget and spent indices disagree"));
                }
                hash.update([1]);
                hash.update(borsh::to_vec(row).expect("fixed receipt budget"));
                if row.open && row.origin == PalwBudgetOriginV1::FreePrompt {
                    unissued = row
                        .reserved
                        .reward_sompi
                        .checked_sub(row.consumed.reward_sompi)
                        .ok_or(invalid("BMR1 receipt reward exceeds original budget"))?;
                }
            } else {
                hash.update([0]);
            }
            if let Some(rows) = &mut cancellations {
                rows.push(crate::palw_bmr1::ReceiptCancellation {
                    claim: id,
                    accepted_block: claim.accepted_block,
                    accepted_daa: claim.accepted_daa,
                    execution_root: claim.execution_root,
                    trace_retention_daa: claim.trace_retention_daa,
                    funding,
                    quanta: *quanta,
                    spent: spent.iter().copied().collect(),
                    unissued_budget_sompi: unissued,
                });
            }
            scope.unissued_budget_sompi += u128::from(unissued);
            scope.claims += 1;
            scope.remaining_quanta += u64::from(quanta - used);
        }
        for (_, id) in qf1::exec_rights(self, model, room)? {
            let funding = self.bond_budget().and_then(|book| book.claim_row(&id)).ok_or(invalid("BMR1 EXEC funding absent"))?;
            if !funding.open
                || !funding.live
                || funding.model.map(|m| m.0) != Some(model)
                || funding.consumed.claims != 0
                || !matches!(funding.origin, PalwBudgetOriginV1::Moe2ExecBound { .. })
            {
                return Err(invalid("BMR1 EXEC reward source changed"));
            }
            hash.update(b"BMR1/unissued/EXEC/v1");
            hash.update(id.as_byte_slice());
            hash.update(borsh::to_vec(funding).map_err(|_| invalid("BMR1 EXEC reward encoding"))?);
            scope.unissued_budget_sompi += u128::from(funding.reserved.reward_sompi);
            scope.claims = scope.claims.checked_add(1).ok_or(invalid("BMR1 EXEC count overflow"))?;
            scope.remaining_quanta += 1;
        }
        scope.digest = Hash64::from_bytes(hash.finalize().into());
        Ok(scope)
    }

    pub fn bmr1_receipt_spend_held(&self, id: Hash64, index: u32, daa: u64) -> bool {
        self.bmr1_receipt_held(id, daa) && self.claim(&id).is_some_and(|claim| {
            matches!(&claim.source, PalwClaimSourceV2::FreePrompt { quanta, spent } if index < *quanta && !spent.contains(&index))
        })
    }

    pub fn bmr1_receipt_held(&self, id: Hash64, daa: u64) -> bool {
        let Some(route) = &self.kernel_route else { return false };
        let Some(claim) = self.claim(&id) else { return false };
        route.aux.contains_key(&(TABLE, cancelled_receipt_key(id)))
            || (route.aux.contains_key(&(TABLE, receipt_key(claim.class_id, id)))
                && self.retirement_review(claim.class_id).is_some_and(|review| review.active(daa)))
    }
}

/// Called by the retirement fold with the authenticated execution cut.
pub(super) fn cancel_receipts(
    builder: &mut TransitionBuilder<'_>,
    opening: crate::palw_tb1::mad2_admission::review::Record,
    signed: crate::palw_bmr1::ReceiptScope,
    now: u64,
) -> Result<(), PalwStateV2Error> {
    let model = opening.terms.model;
    let invalid = PalwStateV2Error::DeltaMismatch("BMR1 receipt cancellation differs from signed review");
    if !opening.active(now) || builder.state.retirement_review(model) != Some(opening) {
        return Err(invalid);
    }
    let mut cancellations = Vec::new();
    if builder.state.collect_bmr1_receipt_scope(
        model,
        qf1::review_limit(&builder.state, opening.terms.case_id)?,
        Some(&mut cancellations),
    )? != signed
    {
        return Err(invalid);
    }
    // The permanent model record rejects new awards. Keep the original EXEC
    // funding row readable by the Court and persist the exact cancelled right.
    for (k, id) in qf1::exec_rights(&builder.state, model, qf1::review_limit(&builder.state, opening.terms.case_id)?)? {
        builder.write_kernel_row_encoded_v1(TABLE, &cancelled_receipt_key(id), Some(&opening.terms.case_id))?;
        builder.write_kernel_row(TABLE, k, None)?;
    }
    for right in cancellations {
        if builder.state.bond_budget().and_then(|b| b.claim_row(&right.claim)).is_some_and(|row| row.open) {
            builder.bond_budget_close_v1(&right.claim, now)?;
        }
        builder.write_kernel_row_encoded_v1(TABLE, &cancelled_receipt_key(right.claim), Some(&opening.terms.case_id))?;
        builder.write_kernel_row(TABLE, receipt_key(model, right.claim), None)?;
    }
    Ok(())
}

pub(super) fn enroll_receipt(
    builder: &mut TransitionBuilder<'_>,
    claim: &PalwClaimStateV2,
    id: Hash64,
) -> Result<(), PalwStateV2Error> {
    if !builder.extras.private_common_admission {
        return Ok(());
    }
    if builder.state.kernel_route.is_none() {
        return Err(PalwStateV2Error::DeltaMismatch("BMR1 receipt has no native ledger"));
    }
    builder.write_kernel_row_encoded_v1(TABLE, &receipt_key(claim.class_id, id), Some(&claim.bond))
}

pub(super) fn close_receipt(
    builder: &mut TransitionBuilder<'_>,
    id: Hash64,
    next: Option<&PalwClaimStateV2>,
) -> Result<(), PalwStateV2Error> {
    let Some(route) = &builder.state.kernel_route else { return Ok(()) };
    let Some(old) = builder.state.claim(&id) else { return Ok(()) };
    if !matches!(old.source, PalwClaimSourceV2::FreePrompt { .. }) {
        return Ok(());
    }
    if let Some(claim) = next
        && let PalwClaimSourceV2::FreePrompt { quanta, spent } = &claim.source
        && spent.len() < *quanta as usize
        && !matches!(claim.phase, PalwClaimPhaseV2::Voided { .. })
    {
        return Ok(());
    }
    let k = receipt_key(old.class_id, id);
    if route.aux.contains_key(&(TABLE, k.clone())) {
        builder.write_kernel_row(TABLE, k, None)?;
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn source_key(bond: PalwBondKeyV2) -> Vec<u8> {
    let mut bytes = vec![b'F'];
    bytes.extend_from_slice(bond.0.transaction_id.as_byte_slice());
    bytes.extend_from_slice(&bond.0.index.to_be_bytes());
    bytes
}

pub(in crate::palw_state_v2) fn lot_key(bond: PalwBondKeyV2, index: u64) -> Vec<u8> {
    let mut bytes = source_key(bond);
    bytes[0] = b'L';
    bytes.extend_from_slice(&index.to_be_bytes());
    bytes
}

/// The source sequence and its existing obligations share one namespace across
/// roles. Check ordered ranges without walking the bond's historical lots.
fn ensure_unused_lot(state: &PalwChainStateV2, bond: PalwBondKeyV2, next: u64) -> Result<(), PalwStateV2Error> {
    let route = state.kernel_route.as_ref().ok_or(PalwStateV2Error::DeltaMismatch("BMR1 funding ledger missing"))?;
    if route.aux.range((TABLE, lot_key(bond, next))..=(TABLE, lot_key(bond, u64::MAX))).next().is_some()
        || route.duty_lot_owners.range((bond, next)..=(bond, u64::MAX)).next().is_some()
        || route.aux.range((TABLE, formula::owner(bond, next))..=(TABLE, formula::owner(bond, u64::MAX))).next().is_some()
    {
        return Err(PalwStateV2Error::DeltaMismatch("BMR1 next lot collides with a retained obligation"));
    }
    Ok(())
}

/// One active duty per role, claim and funding outpoint. Released lots keep
/// their original source and sequence when a redraw binds another duty.
#[derive(Clone, Copy)]
pub enum Duty {
    Executor,
    PanelSeat,
    GateCAttestor,
    Producer,
    ReceiptRights,
    Escrow,
    CommonService,
    Qf1Miner,
    Qf1Panel,
    Qf1Supplier,
    Gc2G14,
    Gc2GateC,
}

/// Source and debit limit recorded by a Court authorization for one claim duty.
#[derive(Clone, Copy)]
pub struct CourtLot {
    pub duty: Duty,
    pub bond: PalwBondKeyV2,
    pub index: u64,
    pub maximum: u64,
}

// A shared collateral purpose does not identify the acceptance record.
// A recovery can debit several lots, but must use one contract namespace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RecoveryContract {
    Legacy,
    Claim,
    Producer,
    Service,
}

impl RecoveryContract {
    fn resolve(mut duties: impl Iterator<Item = Duty>) -> Result<Self, crate::palw_bmr1::Refusal> {
        use crate::palw_bmr1::Refusal;
        let contract = duties.next().ok_or(Refusal::InsufficientCollateral)?.recovery_contract();
        if duties.any(|d| d.recovery_contract() != contract) {
            return Err(Refusal::WrongSource);
        }
        Ok(contract)
    }
}

impl Duty {
    fn recovery_contract(self) -> RecoveryContract {
        match self {
            Self::Executor | Self::PanelSeat | Self::GateCAttestor | Self::ReceiptRights => RecoveryContract::Legacy,
            Self::Qf1Miner | Self::Qf1Panel | Self::Qf1Supplier | Self::Gc2G14 | Self::Gc2GateC => RecoveryContract::Claim,
            Self::Producer | Self::Escrow => RecoveryContract::Producer,
            Self::CommonService => RecoveryContract::Service,
        }
    }

    fn purpose(self) -> Purpose {
        match self {
            Self::Qf1Miner | Self::Executor | Self::Producer | Self::ReceiptRights | Self::Escrow => Purpose::Mining,
            Self::Qf1Panel | Self::PanelSeat | Self::Gc2G14 => Purpose::Panel,
            Self::GateCAttestor | Self::Gc2GateC => Purpose::GateC,
            Self::CommonService | Self::Qf1Supplier => Purpose::CommonService,
        }
    }

    fn tag(self) -> u8 {
        match self {
            Self::Executor => 1,
            Self::PanelSeat => 2,
            Self::GateCAttestor => 3,
            Self::Producer => 4,
            Self::ReceiptRights => 5,
            Self::Escrow => 6,
            Self::CommonService => 7,
            Self::Qf1Miner => 8,
            Self::Qf1Panel => 9,
            Self::Qf1Supplier => 10,
            Self::Gc2G14 => 11,
            Self::Gc2GateC => 12,
        }
    }

    pub(in crate::palw_state_v2) fn key(self, claim: Hash64, bond: PalwBondKeyV2) -> Vec<u8> {
        let mut key = Vec::with_capacity(134);
        key.push(b'K');
        key.push(self.tag());
        key.extend_from_slice(claim.as_byte_slice());
        key.extend_from_slice(bond.0.transaction_id.as_byte_slice());
        key.extend_from_slice(&bond.0.index.to_be_bytes());
        key
    }
}

impl PalwChainStateV2 {
    /// Walk the selected model's active burnable lots in funding/index order.
    /// Reaching the work cap with more rows rejects the whole scope.
    pub fn bmr1_retirement_lot_scope(
        &self,
        model: Hash64,
        limit: u32,
    ) -> Result<crate::palw_bmr1::RetirementLotScope, PalwStateV2Error> {
        self.visit_retirement_lots(model, limit, |_| ())
    }

    /// Check each backing output once against the UTXO view at the candidate,
    /// which includes the accepted mergeset. A source can own several lots.
    pub fn bmr1_review_funding_available(
        &self,
        model: Hash64,
        unspent_amount: impl FnMut(&crate::tx::TransactionOutpoint) -> Option<u64>,
    ) -> bool {
        self.bmr1_review_funding_with_policy(model, None, unspent_amount)
    }

    pub fn bmr1_review_funding_with_policy(
        &self,
        model: Hash64,
        policy: Option<crate::palw_bmr1_consent::Policy>,
        mut unspent_amount: impl FnMut(&crate::tx::TransactionOutpoint) -> Option<u64>,
    ) -> bool {
        let capacity = policy.map_or(review_hold::PRIVATE_UNWIND_UNITS, |p| p.unwind_units);
        let mut previous = None;
        let mut funded = true;
        let scope = self.visit_retirement_lots(model, capacity, |debit| {
            let funding = debit.lot.funding;
            if funded && previous != Some(funding) {
                // On the first debit of a bond the projection is its current
                // net collateral less exactly this lot. Other lots, including
                // protected duties, must still have their backing.
                funded = debit.funding_covers_balance(unspent_amount(&funding.0));
                previous = Some(funding);
            }
        });
        scope.is_ok() && funded
    }

    pub(super) fn visit_retirement_lots(
        &self,
        model: Hash64,
        limit: u32,
        mut visit: impl FnMut(crate::palw_bmr1::RetirementDebit),
    ) -> Result<crate::palw_bmr1::RetirementLotScope, PalwStateV2Error> {
        use crate::{
            palw_bmr1::{RetirementDebit, RetirementLotScope},
            tx::TransactionOutpoint,
        };
        use sha3::{Digest, Sha3_512};
        let refused = PalwStateV2Error::DeltaMismatch;
        let route = self.kernel_route.as_ref().ok_or(refused("BMR1 scope has no native ledger"))?;
        let low = PalwBondKeyV2(TransactionOutpoint::new(Hash64::default(), 0));
        let high = PalwBondKeyV2(TransactionOutpoint::new(Hash64::from_bytes([255; 64]), u32::MAX));
        let rows = route.retirement_lots.range((model, low, 0)..=(model, high, u64::MAX));
        let mut hash = Sha3_512::new().chain_update(b"MISAKA/private/BMR1/retirement-lots/v1").chain_update(model.as_bytes());
        let mut count = 0u32;
        let mut registrant_sompi = 0u128;
        let mut mining_sompi = 0u128;
        let mut projected: Option<Source> = None;
        for &(_, bond, index) in rows {
            if count == limit {
                return Err(refused("BMR1 lot scope exceeds authorized count"));
            }
            let lot = self.bmr1_lot(bond, index).ok_or(refused("BMR1 indexed lot absent"))?;
            if (lot.model, lot.funding, lot.index) != (model, bond, index) || lot.remaining == 0 {
                return Err(refused("BMR1 index and outstanding lot disagree"));
            }
            let source = self.bmr1_source(bond).ok_or(refused("BMR1 indexed lot has no funding source"))?;
            let backing = self.bond(&bond).ok_or(refused("BMR1 indexed lot has no backing bond"))?;
            if source.owner != lot.owner
                || source.funding != bond
                || source.sequence < index
                || backing.operator_id != lot.owner
                || source.reserved > backing.collateral
            {
                return Err(refused("BMR1 lot scope exceeds authenticated funding"));
            }
            match lot.purpose {
                Purpose::Registrant => registrant_sompi += u128::from(lot.remaining),
                Purpose::Mining => mining_sompi += u128::from(lot.remaining),
                _ => return Err(refused("BMR1 verification lot in retirement scope")),
            }
            let current = projected.filter(|s| s.funding == bond).unwrap_or(source);
            let (next, _) =
                current.retire(lot, model, lot.sequence).map_err(|_| refused("BMR1 lot cannot be debited from its funding source"))?;
            let burned_from_bond = source.reserved - next.reserved;
            visit(RetirementDebit {
                lot,
                remaining_source_reservation: next.reserved,
                remaining_bond_collateral: backing.collateral - burned_from_bond,
            });
            projected = Some(next);
            hash.update(borsh::to_vec(&lot).expect("fixed BMR1 lot"));
            count += 1;
        }
        Ok(RetirementLotScope { digest: Hash64::from_bytes(hash.finalize().into()), count, registrant_sompi, mining_sompi })
    }

    /// Decode the authenticated source or lot with its native owner and key grammar.
    /// Other table entries retain their existing, independent codecs.
    pub fn predecessor_bmr1_row_v1(
        &self,
        table: u8,
        k: &[u8],
        raw: &[u8],
    ) -> std::io::Result<Option<(&'static str, serde_json::Value)>> {
        if table != TABLE {
            return Ok(None);
        }
        if k.len() == 69 && k.first() == Some(&b'F') {
            let source: Source = borsh::from_slice(raw)?;
            if source_key(source.funding) != k {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "BMR1 source key mismatch"));
            }
            let bond = self.bond(&source.funding);
            return Ok(Some((
                "bmr1Principal",
                serde_json::json!({"transaction":source.funding.0.transaction_id,"outputIndex":source.funding.0.index,
                "owner":source.owner,"reservedSompi":source.reserved,"sequence":source.sequence,"registeredDaa":bond.map(|b|b.registered_daa),
                "collateralSompi":bond.map(|b|b.collateral),"slashedSompi":bond.map(|b|b.slashed),"bondStatus":bond.map(|b|format!("{:?}",b.status))}),
            )));
        }
        if k.len() == 77 && k.first() == Some(&b'L') {
            let lot: Lot = borsh::from_slice(raw)?;
            if lot_key(lot.funding, lot.index) != k {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "BMR1 lot key mismatch"));
            }
            return Ok(Some((
                "bmr1Lot",
                serde_json::json!({"transaction":lot.funding.0.transaction_id,"outputIndex":lot.funding.0.index,
                "owner":lot.owner,"lotIndex":lot.index,"model":lot.model,"purpose":format!("{:?}",lot.purpose),
                "remainingSompi":lot.remaining,"liabilityUntil":lot.liability_until,"held":lot.held,"sequence":lot.sequence}),
            )));
        }
        qf1::predecessor_contract_row_v1(k, raw)
    }

    pub fn bmr1_source(&self, bond: PalwBondKeyV2) -> Option<Source> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &source_key(bond))
    }

    /// An untagged native mining offence has no authority over reserved lots.
    pub(super) fn collateral_outside_bmr1_lots(&self, bond: PalwBondKeyV2) -> Result<Option<u64>, PalwStateV2Error> {
        let backing = self.bond(&bond);
        let Some(raw) = self.kernel_route.as_ref().and_then(|route| route.aux.get(&(TABLE, source_key(bond)))) else {
            return Ok(backing.map(|record| record.collateral));
        };
        let refused = PalwStateV2Error::DeltaMismatch;
        let source: Source = borsh::from_slice(raw).map_err(|_| refused("invalid BMR1 funding source"))?;
        let backing = backing.ok_or(refused("missing BMR1 funding bond"))?;
        if source.funding != bond || source.owner != backing.operator_id {
            return Err(refused("BMR1 funding identity changed"));
        }
        Ok(Some(backing.collateral.saturating_sub(source.reserved)))
    }

    pub fn bmr1_lot(&self, bond: PalwBondKeyV2, index: u64) -> Option<Lot> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &lot_key(bond, index))
    }

    /// Resolve the sources authorized by a Court plan at this selected state.
    /// A duty with another claim, role, funding outpoint or model supplies no liability.
    /// This read authenticates backing; the caller must establish the judgement and payees.
    pub fn bmr1_court_recovery_plan(
        &self,
        judgement: Hash64,
        distribution: Hash64,
        claim: Hash64,
        model: Hash64,
        defendant: Hash64,
        purpose: Purpose,
        ceiling: u64,
        duties: &[CourtLot],
    ) -> Result<(crate::palw_bmr1::RecoveryPlan, crate::palw_bmr1::Offence), crate::palw_bmr1::Refusal> {
        self.bmr1_court_recovery_from_owner(judgement, distribution, claim, claim, model, defendant, purpose, ceiling, duties)
    }

    fn bmr1_court_recovery_from_owner(
        &self,
        judgement: Hash64,
        distribution: Hash64,
        claim: Hash64,
        pointer_owner: Hash64,
        model: Hash64,
        defendant: Hash64,
        purpose: Purpose,
        ceiling: u64,
        duties: &[CourtLot],
    ) -> Result<(crate::palw_bmr1::RecoveryPlan, crate::palw_bmr1::Offence), crate::palw_bmr1::Refusal> {
        use crate::palw_bmr1::{RecoveryPlan, Refusal};
        let route = self.kernel_route.as_ref().ok_or(Refusal::WrongSource)?;
        let mut liabilities = Vec::with_capacity(duties.len());
        let mut subtotals = std::collections::BTreeMap::<PalwBondKeyV2, u64>::new();
        for &CourtLot { duty, bond, index, maximum } in duties {
            if duty.purpose() != purpose {
                return Err(Refusal::WrongSource);
            }
            let priced = matches!(duty, Duty::Escrow) && formula::priced_court_escrow(self, bond, claim, model, index, maximum)?;
            if !priced && route.aux_row(TABLE, &duty.key(pointer_owner, bond)) != Some((bond, index)) {
                return Err(Refusal::WrongSource);
            }
            let lot = self.bmr1_lot(bond, index).ok_or(Refusal::WrongSource)?;
            let source = self.bmr1_source(bond).ok_or(Refusal::WrongSource)?;
            let backing = self.bond(&bond).ok_or(Refusal::WrongSource)?;
            if lot.funding != bond
                || lot.index != index
                || !lot.held
                || index > source.sequence
                || source.funding != bond
                || source.owner != defendant
                || backing.operator_id != defendant
            {
                return Err(Refusal::WrongSource);
            }
            let subtotal = subtotals.entry(bond).or_default();
            *subtotal = subtotal.checked_add(lot.remaining).ok_or(Refusal::Overflow)?;
            if *subtotal > source.reserved || maximum > source.collectible(lot, backing.collateral)? {
                return Err(Refusal::InsufficientCollateral);
            }
            liabilities.push((lot, maximum));
        }
        let split = match RecoveryContract::resolve(duties.iter().map(|lot| lot.duty))? {
            RecoveryContract::Claim => qf1::split_from_route(route, claim),
            RecoveryContract::Producer => qf1::split_for(route, qf1::PRODUCER40, claim),
            RecoveryContract::Service => qf1::service_split(route, claim),
            RecoveryContract::Legacy => Ok(crate::palw_bmr1::CourtSplit::Legacy49),
        }
        .map_err(|_| Refusal::WrongSource)?;
        RecoveryPlan::open_for_contract(split, judgement, distribution, claim, model, defendant, purpose, ceiling, liabilities)
    }

    /// A claim's evidence can still be used for recovery while a duty lot is
    /// held or its inclusive liability horizon has not passed.
    pub(super) fn claim_lot_pins_material(&self, claim: Hash64, now: u64) -> Result<bool, PalwStateV2Error> {
        let Some(route) = &self.kernel_route else { return Ok(false) };
        let model =
            self.claim(&claim).map(|record| record.class_id).or_else(|| self.moe3_award_receipt(claim).map(|record| record.model));
        if model.is_some_and(|id| review_hold::scheduled_case(self, id).is_some()) {
            return Ok(true);
        }
        let post_final_duties: &[Duty] =
            if self.qf1_has_post_final_contract(claim) { &[Duty::Qf1Miner, Duty::Qf1Panel, Duty::Qf1Supplier] } else { &[] };
        for duty in [
            Duty::Executor,
            Duty::PanelSeat,
            Duty::GateCAttestor,
            Duty::Producer,
            Duty::ReceiptRights,
            Duty::Escrow,
            Duty::CommonService,
        ]
        .into_iter()
        .chain(post_final_duties.iter().copied())
        {
            let mut prefix = vec![b'K', duty.tag()];
            prefix.extend_from_slice(claim.as_byte_slice());
            for ((_, k), bytes) in
                route.aux.range((TABLE, prefix.clone())..).take_while(|((table, k), _)| *table == TABLE && k.starts_with(&prefix))
            {
                if !crate::palw_bmr1::is_duty_pointer(TABLE, k) {
                    return Err(PalwStateV2Error::DeltaMismatch("invalid material retention lot key"));
                }
                let ((bond, index), _) = crate::palw_bmr1::duty_pointer(k, bytes)
                    .map_err(|_| PalwStateV2Error::DeltaMismatch("corrupt material retention lot pointer"))?;
                let lot = self.bmr1_lot(bond, index).ok_or(PalwStateV2Error::DeltaMismatch("missing material retention lot"))?;
                if lot.funding != bond || lot.index != index || lot.purpose != duty.purpose() {
                    return Err(PalwStateV2Error::DeltaMismatch("material retention lot differs from its duty"));
                }
                if lot.held
                    || lot.liability_until.is_some_and(|until| now <= until)
                    || review_hold::scheduled_case(self, lot.model).is_some()
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// The exact BMR1 lot pledged by this verifier to this claim.
    pub fn bmr1_gate_c_lot(&self, claim: Hash64, verifier: PalwBondKeyV2) -> Option<Lot> {
        let (bond, index) = self.kernel_route.as_ref()?.aux_row(TABLE, &Duty::GateCAttestor.key(claim, verifier))?;
        let lot = self.bmr1_lot(bond, index)?;
        (bond == verifier && lot.funding == bond && lot.index == index && lot.purpose == Purpose::GateC).then_some(lot)
    }

    pub fn bmr1_registrant_lot(&self, model: Hash64) -> Option<Lot> {
        let (bond, index) = self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'J', &model.as_bytes()))?;
        self.bmr1_lot(bond, index)
    }
}

/// Test row presence before decoding so a malformed pointer follows the checked release path.
pub(super) fn duty_pointer_present(state: &PalwChainStateV2, duty: Duty, claim: Hash64, bond: PalwBondKeyV2) -> bool {
    state.kernel_route.as_ref().is_some_and(|route| route.aux.contains_key(&(TABLE, duty.key(claim, bond))))
}

/// A reservation taken at `established` has a BMR1 lot only when common admission
/// was already in force. An unknown establishment point cannot be treated as legacy.
pub(super) fn bmr1_reservation_required_v1(extras: &PalwTransitionExtrasV1, established: Option<u64>) -> bool {
    match (extras.common_admission_from_daa, established) {
        (Some(from), Some(at)) => at >= from,
        (Some(_), None) => true,
        (None, _) => extras.private_common_admission,
    }
}

pub(super) fn registration_exposure(
    builder: &mut TransitionBuilder<'_>,
    model: Hash64,
    bond: PalwBondKeyV2,
    take: bool,
) -> Result<(), PalwStateV2Error> {
    let amount =
        if take { builder.extras.bmr1_policy.map(|p| p.registrant_principal) } else { qf1::registrant_amount(&builder.state, model)? }
            .unwrap_or(builder.params.registration_exposure_sompi());
    let pointer = key(b'J', &model.as_bytes());
    if !take && !builder.state.kernel_route.as_ref().is_some_and(|route| route.aux.contains_key(&(TABLE, pointer.clone()))) {
        let registered = builder.state.class(&model).map(|row| row.registered_daa);
        // A profile-wide flag does not name the reservation block. Keep the
        // previous exemption there. A public fence does: a class registered
        // after it must still have its lot.
        if !bmr1_reservation_required_v1(builder.extras, registered)
            || (builder.extras.common_admission_from_daa.is_none() && builder.state.effective_common_admission(model).is_none())
        {
            return Ok(());
        }
        return Err(PalwStateV2Error::DeltaMismatch("BMR1 missing active lot pointer"));
    }
    move_hold(builder, model, bond, Purpose::Registrant, pointer, amount, take)
}

pub(super) fn duty_exposure(
    builder: &mut TransitionBuilder<'_>,
    duty: Duty,
    claim: Hash64,
    model: Hash64,
    bond: PalwBondKeyV2,
    amount: u128,
    take: bool,
) -> Result<(), PalwStateV2Error> {
    if !builder.extras.private_common_admission || amount == 0 {
        return Ok(());
    }
    let amount = u64::try_from(amount).map_err(|_| PalwStateV2Error::Overflow("BMR1 duty exceeds collateral width"))?;
    move_hold(builder, model, bond, duty.purpose(), duty.key(claim, bond), amount, take)
}

/// The lease id scopes this protected lot. The dedicated balance is the work
/// exposure for these lots alone, so mining and Panel lots are not counted twice.
pub(super) fn holder_lease_balance_key(bond: PalwBondKeyV2) -> Vec<u8> {
    [b"TB1/held/".as_slice(), bond.0.transaction_id.as_byte_slice(), &bond.0.index.to_be_bytes()].concat()
}

impl PalwChainStateV2 {
    pub(super) fn tb1_holder_balance(&self, bond: PalwBondKeyV2) -> Result<u64, PalwStateV2Error> {
        let Some(raw) = self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, holder_lease_balance_key(bond)))) else {
            return Ok(0);
        };
        borsh::from_slice(raw).map_err(|_| PalwStateV2Error::DeltaMismatch("invalid TB1 held balance"))
    }
}

pub(super) fn move_holder_lease(
    builder: &mut TransitionBuilder<'_>,
    lease: &crate::palw_tb1::rebootstrap::HolderLease,
    take: bool,
) -> Result<(), PalwStateV2Error> {
    let id = lease.id();
    let bond = lease.funding;
    let held = builder.state.tb1_holder_balance(bond)?;
    let next = if take { held.checked_add(lease.amount_sompi) } else { held.checked_sub(lease.amount_sompi) }
        .ok_or(PalwStateV2Error::DeltaMismatch("invalid TB1 held balance change"))?;
    let pointer = [b"TB1/lot/".as_slice(), id.as_byte_slice()].concat();
    move_hold(builder, id, bond, Purpose::Tb1Holder, pointer, lease.amount_sompi, take)?;
    builder.write_kernel_row_encoded_v1(TABLE, &holder_lease_balance_key(bond), (next != 0).then_some(&next))
}

fn move_hold(
    builder: &mut TransitionBuilder<'_>,
    model: Hash64,
    bond: PalwBondKeyV2,
    purpose: Purpose,
    pointer: Vec<u8>,
    amount: u64,
    take: bool,
) -> Result<(), PalwStateV2Error> {
    let refused = PalwStateV2Error::DeltaMismatch;
    let route = builder.state.kernel_route.as_ref();
    let raw = route.and_then(|r| r.aux.get(&(TABLE, pointer.clone())));
    let active: Option<(PalwBondKeyV2, u64)> =
        raw.map(|bytes| borsh::from_slice(bytes)).transpose().map_err(|_| refused("invalid BMR1 active lot pointer"))?;
    if crate::palw_bmr1::is_duty_pointer(TABLE, &pointer)
        && let (Some(route), Some(raw)) = (route, raw)
    {
        let (lot, owner) = crate::palw_bmr1::duty_pointer(&pointer, raw).map_err(|_| refused("invalid BMR1 duty funding"))?;
        if route.duty_lot_owners.get(&lot) != Some(&owner) {
            return Err(refused("BMR1 lot belongs to another duty"));
        }
    }
    if purpose.subject_to_retirement() && builder.state.bmr1_retirement(model).is_some() {
        if take {
            return Err(refused("new mining or registrar lot after retirement"));
        }
        if let Some((funding, index)) = active {
            let lot = builder.state.bmr1_lot(funding, index).ok_or(refused("missing retired lot"))?;
            if funding != bond || lot.model != model || lot.purpose != purpose || lot.remaining != 0 {
                return Err(refused("retired lot still has an outstanding obligation"));
            }
            builder.write_kernel_row(TABLE, pointer, None)?;
        }
        return Ok(());
    }
    let (source, lot) = if take {
        if purpose.subject_to_retirement() && review_hold::scheduled_case(&builder.state, model).is_some() {
            return Err(refused("new mining or registrar lot during retirement review"));
        }
        if active.is_some() {
            return Err(refused("BMR1 duplicate live lot"));
        }
        let backing = builder.state.bond(&bond).ok_or(refused("BMR1 missing lot funding"))?;
        let source = builder.state.bmr1_source_checked_v1(bond)?.unwrap_or(Source {
            funding: bond,
            owner: backing.operator_id,
            reserved: 0,
            sequence: 0,
        });
        if source.owner != backing.operator_id || source.funding != bond {
            return Err(refused("BMR1 lot funding identity changed"));
        }
        // The caller owns the ordinary exposure. The lot tags that same reservation.
        let (source, lot) =
            source.reserve(backing.collateral, model, purpose, amount, None).map_err(|_| refused("BMR1 unfunded lot"))?;
        ensure_unused_lot(&builder.state, bond, lot.index)?;
        (source, Lot { held: true, ..lot })
    } else {
        let (funding, index) = active.ok_or(refused("BMR1 missing active lot pointer"))?;
        let lot = builder.state.bmr1_lot(funding, index).ok_or(refused("BMR1 missing active lot"))?;
        if funding != bond
            || lot.index != index
            || lot.funding != bond
            || lot.model != model
            || lot.purpose != purpose
            || lot.remaining != amount
        {
            return Err(refused("BMR1 release scope mismatch"));
        }
        let source = builder.state.bmr1_source(bond).ok_or(refused("BMR1 missing lot source"))?;
        let backing = builder.state.bond(&bond).ok_or(refused("BMR1 missing lot funding"))?;
        if lot.owner != source.owner || source.owner != backing.operator_id || source.funding != bond {
            return Err(refused("BMR1 lot funding identity changed"));
        }
        // The same lifecycle edge that closes the reservation clears its hold.
        if lot.purpose.subject_to_retirement()
            && let Some(case) = review_hold::scheduled_case(&builder.state, model)
        {
            (source, review_hold::detach(builder, case, lot)?)
        } else {
            source.end_native_hold(lot).map_err(|_| refused("BMR1 lot release while liable"))?
        }
    };
    builder.write_kernel_row(TABLE, source_key(bond), Some(borsh::to_vec(&source).expect("fixed source")))?;
    builder.write_kernel_row(TABLE, lot_key(bond, lot.index), Some(borsh::to_vec(&lot).expect("fixed lot")))?;
    builder.write_kernel_row(TABLE, pointer, take.then(|| borsh::to_vec(&(bond, lot.index)).expect("fixed lot pointer")))
}

#[cfg(test)]
mod pointer_tests {
    use super::*;
    use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};

    #[test]
    fn court_recovery_never_defaults_mixed_contracts_to_legacy() {
        use crate::palw_bmr1::Refusal;
        use Duty::*;
        for (a, b) in
            [(Executor, Producer), (Qf1Miner, Escrow), (PanelSeat, Gc2G14), (GateCAttestor, Gc2GateC), (Qf1Supplier, CommonService)]
        {
            assert_eq!(a.purpose(), b.purpose());
            assert_eq!(RecoveryContract::resolve([a, b].into_iter()), Err(Refusal::WrongSource));
            assert_eq!(RecoveryContract::resolve([b, a].into_iter()), Err(Refusal::WrongSource));
        }
        assert_eq!(RecoveryContract::resolve([Producer, Escrow].into_iter()), Ok(RecoveryContract::Producer));
        assert_eq!(RecoveryContract::resolve([Executor, ReceiptRights].into_iter()), Ok(RecoveryContract::Legacy));
        assert_eq!(RecoveryContract::resolve([Qf1Panel, Gc2G14].into_iter()), Ok(RecoveryContract::Claim));
        assert_eq!(RecoveryContract::resolve([CommonService].into_iter()), Ok(RecoveryContract::Service));
        assert_eq!(RecoveryContract::resolve(std::iter::empty()), Err(Refusal::InsufficientCollateral));
    }

    #[test]
    fn winner_lot_liability_is_inclusive_and_bound_to_its_duty() {
        let id = Hash64::from_u64_word;
        let bond = PalwBondKeyV2(crate::tx::TransactionOutpoint::new(id(1), 0));
        let claim = id(4);
        let mut state = PalwChainStateV2::genesis();
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(id(2), id(3)), None, Default::default());
        let pointer = (TABLE, Duty::PanelSeat.key(claim, bond));
        let bytes = borsh::to_vec(&(bond, 1u64)).unwrap();
        route.update_bmr1_indexes(&pointer, Some(&bytes)).unwrap();
        route.aux.insert(pointer, bytes);
        state.kernel_route = Some(route);
        assert!(state.claim_lot_pins_material(claim, 99).is_err());
        let lot = Lot {
            funding: bond,
            owner: id(5),
            index: 1,
            model: id(6),
            purpose: Purpose::Panel,
            remaining: 1,
            liability_until: Some(100),
            held: false,
            sequence: 1,
        };
        state.kernel_route.as_mut().unwrap().aux.insert((TABLE, lot_key(bond, 1)), borsh::to_vec(&lot).unwrap());
        assert!(!state.claim_lot_pins_material(id(7), 99).unwrap());
        assert!(state.claim_lot_pins_material(claim, 100).unwrap());
        assert!(!state.claim_lot_pins_material(claim, 101).unwrap());
    }

    #[test]
    fn bmr1_panel_lot_has_one_claim_owner_across_restore_and_revert() {
        let id = Hash64::from_u64_word;
        let bond = PalwBondKeyV2(crate::tx::TransactionOutpoint::new(id(1), 0));
        let policy = palw_kernel_route_policy_v1(id(2), id(3));
        let mut route = PalwKernelRouteStateV1::new(policy, None, Default::default());
        let original = route.clone();
        let first = (TABLE, Duty::PanelSeat.key(id(4), bond));
        let second = (TABLE, Duty::PanelSeat.key(id(5), bond));
        let pointer = borsh::to_vec(&(bond, 1u64)).unwrap();
        route.update_bmr1_indexes(&first, Some(&pointer)).unwrap();
        route.aux.insert(first.clone(), pointer.clone());
        let encoded = borsh::to_vec(&route).unwrap();
        let mut restored: PalwKernelRouteStateV1 = borsh::from_slice(&encoded).unwrap();
        assert_eq!(restored, route);
        assert!(restored.update_bmr1_indexes(&second, Some(&pointer)).is_err());
        assert_eq!(restored, route);
        restored.aux.insert(second, pointer);
        assert!(borsh::from_slice::<PalwKernelRouteStateV1>(&borsh::to_vec(&restored).unwrap()).is_err());
        route.update_bmr1_indexes(&first, None).unwrap();
        route.aux.remove(&first);
        assert_eq!(route, original);
    }
}
