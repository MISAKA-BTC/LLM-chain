//! BMR1 purpose-specific collateral. The caller obtains the source and its
//! unencumbered balance from accepted funding, and journals the source, lot
//! and debit together. Amounts are MISAKA sompi.
pub mod market;

use crate::Hash64;
use crate::palw_state_v2::PalwBondKeyV2;
use borsh::{BorshDeserialize, BorshSerialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub enum Purpose {
    Registrant,
    Mining,
    Panel,
    GateC,
    /// Model-independent collateral dedicated to a TB1 holder lease.
    Tb1Holder,
    /// A service assigned to an existing bonded participant.
    CommonService,
}

impl Purpose {
    pub fn subject_to_retirement(self) -> bool {
        matches!(self, Self::Registrant | Self::Mining)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Source {
    pub funding: PalwBondKeyV2,
    pub owner: Hash64,
    pub reserved: u64,
    pub sequence: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Lot {
    pub funding: PalwBondKeyV2,
    pub owner: Hash64,
    pub index: u64,
    pub model: Hash64,
    pub purpose: Purpose,
    pub remaining: u64,
    pub liability_until: Option<u64>,
    pub held: bool,
    pub sequence: u64,
}

/// Canonical digest of the actual outstanding lots, with the two burn amounts
/// kept separate. The signed retirement case also binds the market and reward escrows.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct RetirementLotScope {
    pub digest: Hash64,
    pub count: u32,
    pub registrant_sompi: u128,
    pub mining_sompi: u128,
}

/// The canonical opening cut. Later Court collection can reduce an outstanding
/// lot, so a retirement vote must bind its execution cut independently.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct OpeningAssets {
    pub review: crate::palw_tb1::mad2_admission::review::Record,
    pub authority: crate::palw_tb1::mad2_authority::AdmissionAuthorityReceipt,
    pub quorum_marker: [u8; 64],
    pub lots: RetirementLotScope,
    pub market: crate::palw_model_market_v1::moe3::MarketAmounts,
}

/// FreePrompt rights still recorded at the selected parent. Reward capacity is
/// denominated in sompi but has never been issued or placed in an escrow.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct ReceiptScope {
    pub digest: Hash64,
    pub claims: u32,
    pub remaining_quanta: u64,
    pub unissued_budget_sompi: u128,
}

/// Outstanding receipt rights at the execution cut. Only indices below
/// `quanta` absent from `spent` remain cancelable. The amount is unissued.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReceiptCancellation {
    pub claim: Hash64,
    pub accepted_block: Hash64,
    pub accepted_daa: u64,
    pub execution_root: Hash64,
    pub trace_retention_daa: u64,
    pub funding: PalwBondKeyV2,
    pub quanta: u32,
    pub spent: Vec<u32>,
    pub unissued_budget_sompi: u64,
}

/// One projected whole-lot debit, in execution order within a funding source.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RetirementDebit {
    pub lot: Lot,
    pub remaining_source_reservation: u64,
    pub remaining_bond_collateral: u64,
}

impl RetirementDebit {
    /// Called on the first projected debit for a funding outpoint.
    pub(crate) fn funding_covers_balance(&self, amount: Option<u64>) -> bool {
        self.remaining_bond_collateral.checked_add(self.lot.remaining).zip(amount).is_some_and(|(required, actual)| actual >= required)
    }
}

/// RFC-0017 §5.1 disposition at the frozen execution cut. POSITION is
/// accounted in atoms and cannot contribute to the MISAKA debit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PoolRetirement {
    pub burn_sompi: u128,
    pub frozen_inventory_atoms: u128,
    pub holder_atoms: u128,
}

impl PoolRetirement {
    pub fn from_live_market(
        market: crate::palw_model_market_v1::moe3::MarketAmounts,
    ) -> Result<Self, crate::palw_model_market_v1::moe3::Refusal> {
        market.effective_reserve()?;
        Ok(Self { burn_sompi: market.real_cash, frozen_inventory_atoms: market.inventory, holder_atoms: market.holders })
    }
}

/// Selected-parent evidence for the collateral, pool and FreePrompt receipt rights.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReviewCollateral {
    pub parent: Hash64,
    pub parent_daa: u64,
    pub state_root: Hash64,
    pub opening: OpeningAssets,
    pub pool: PoolRetirement,
    pub current_lots: RetirementLotScope,
    pub lot_debits: Vec<RetirementDebit>,
    pub receipts: ReceiptScope,
    pub receipt_cancellations: Vec<ReceiptCancellation>,
}

impl ReviewCollateral {
    /// The projection orders lots by funding source, then by execution index.
    pub(crate) fn funding_debits(&self) -> impl Iterator<Item = &RetirementDebit> {
        self.lot_debits.chunk_by(|a, b| a.lot.funding == b.lot.funding).map(|group| &group[0])
    }

    pub fn funding_available<E>(
        &self,
        mut amount: impl FnMut(&crate::tx::TransactionOutpoint) -> Result<Option<u64>, E>,
    ) -> Result<bool, E> {
        for first in self.funding_debits() {
            if !first.funding_covers_balance(amount(&first.lot.funding.0)?) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

pub(crate) type RetirementLotKey = (Hash64, PalwBondKeyV2, u64);

pub(crate) type DutyLot = (PalwBondKeyV2, u64);
pub(crate) type DutyOwner = (u8, Hash64);

pub(crate) fn is_duty_pointer(table: u8, key: &[u8]) -> bool {
    table == crate::palw_state_v2::qf1_terminal_court::TABLE && key.len() == 134 && key[0] == b'K' && matches!(key[1], 1..=12)
}

/// Decode the existing claim/role/bond key and its funding/index value.
pub(crate) fn duty_pointer(key: &[u8], raw: &[u8]) -> std::io::Result<(DutyLot, DutyOwner)> {
    let (bond, index): DutyLot = borsh::from_slice(raw)?;
    if index == 0 || bond.0.transaction_id.as_byte_slice() != &key[66..130] || bond.0.index.to_be_bytes() != key[130..134] {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "BMR1 duty funding mismatch"));
    }
    let claim = Hash64::from_bytes(key[2..66].try_into().expect("64-byte claim"));
    Ok(((bond, index), (key[1], claim)))
}

pub(crate) fn is_lot_row(table: u8, key: &[u8]) -> bool {
    table == crate::palw_state_v2::qf1_terminal_court::TABLE && key.len() == 77 && key[0] == b'L'
}

pub(crate) fn retirement_index_key(key: &[u8], bytes: &[u8]) -> std::io::Result<Option<RetirementLotKey>> {
    let lot: Lot = borsh::from_slice(bytes)?;
    if key.len() != 77
        || key[0] != b'L'
        || lot.index == 0
        || lot.funding.0.transaction_id.as_byte_slice() != &key[1..65]
        || lot.funding.0.index.to_be_bytes() != key[65..69]
        || lot.index.to_be_bytes() != key[69..77]
    {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "BMR1 lot differs from funding key"));
    }
    Ok((lot.remaining > 0 && lot.purpose.subject_to_retirement()).then_some((lot.model, lot.funding, lot.index)))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    InsufficientCollateral,
    WrongSource,
    StaleSequence,
    Held,
    Overflow,
}

impl Source {
    /// `backing` is the current net collateral after subtracting obligations
    /// outside this source's purpose ledger. The index is never recycled.
    pub fn reserve(
        self,
        backing: u64,
        model: Hash64,
        purpose: Purpose,
        amount: u64,
        liability_until: Option<u64>,
    ) -> Result<(Self, Lot), Refusal> {
        let reserved = self.reserved.checked_add(amount).ok_or(Refusal::Overflow)?;
        if amount == 0 || reserved > backing {
            return Err(Refusal::InsufficientCollateral);
        }
        let sequence = self.sequence.checked_add(1).ok_or(Refusal::Overflow)?;
        let lot = Lot {
            funding: self.funding,
            owner: self.owner,
            index: sequence,
            model,
            purpose,
            remaining: amount,
            liability_until,
            held: false,
            sequence: 0,
        };
        Ok((Self { reserved, sequence, ..self }, lot))
    }

    /// A prior slash may have reduced this bond below all nominal reservations.
    /// Leave every other lot fully backed before pricing this lot's recovery.
    pub(crate) fn collectible(self, lot: Lot, collateral: u64) -> Result<u64, Refusal> {
        if lot.funding != self.funding || lot.owner != self.owner || lot.index == 0 || lot.index > self.sequence {
            return Err(Refusal::WrongSource);
        }
        let other = self.reserved.checked_sub(lot.remaining).ok_or(Refusal::InsufficientCollateral)?;
        Ok(lot.remaining.min(collateral.saturating_sub(other)))
    }

    fn debit(self, lot: Lot, expected: u64, amount: u64) -> Result<(Self, Lot), Refusal> {
        if self.funding != lot.funding || self.owner != lot.owner || lot.index == 0 || lot.index > self.sequence {
            return Err(Refusal::WrongSource);
        }
        if lot.sequence != expected {
            return Err(Refusal::StaleSequence);
        }
        if amount == 0 || amount > lot.remaining || amount > self.reserved {
            return Err(Refusal::InsufficientCollateral);
        }
        let sequence = lot.sequence.checked_add(1).ok_or(Refusal::Overflow)?;
        Ok((Self { reserved: self.reserved - amount, ..self }, Lot { remaining: lot.remaining - amount, sequence, ..lot }))
    }

    /// Consume only still outstanding responsibility for the named model.
    /// An eligible retirement consumes the whole remainder in one operation.
    pub fn retire(self, lot: Lot, model: Hash64, expected: u64) -> Result<(Self, Lot), Refusal> {
        if lot.model != model || !lot.purpose.subject_to_retirement() {
            return Err(Refusal::WrongSource);
        }
        self.debit(lot, expected, lot.remaining)
    }

    /// The native owner closed the original event-bound reservation. Timed
    /// lots still require the dated release path.
    pub(crate) fn end_native_hold(self, lot: Lot) -> Result<(Self, Lot), Refusal> {
        if !lot.held || lot.liability_until.is_some() {
            return Err(Refusal::Held);
        }
        self.debit(Lot { held: false, ..lot }, lot.sequence, lot.remaining)
    }

    pub fn release(self, lot: Lot, daa: u64, review: bool, expected: u64) -> Result<(Self, Lot), Refusal> {
        if lot.liability_until.is_some_and(|until| daa <= until) || lot.held || (review && lot.purpose.subject_to_retirement()) {
            return Err(Refusal::Held);
        }
        self.debit(lot, expected, lot.remaining)
    }
}

/// Immutable judgement terms and actual cumulative recovery. A collection
/// credits the reserved finder share only on the delta that was really debited.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Offence {
    pub model: Hash64,
    pub defendant: Hash64,
    pub purpose: Purpose,
    pub ceiling: u64,
    pub collected: u64,
    pub plan: Hash64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Collection {
    pub finder_reserve: u64,
    pub burn: u64,
}

/// Source evidence for a Court collection. The reporter-payment ledger is
/// keyed by the same judgement and owns the payout and its deadline.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct CourtCollection {
    pub claim: Hash64,
    pub funding: PalwBondKeyV2,
    pub lot_index: u64,
    pub lot_sequence: u64,
    pub offence: Offence,
    pub finder_allocation: u64,
    pub initial_burn: u64,
}

/// Parent integration pins these three fields in the network's consensus
/// identity and Fence together. Never infer activation from a verdict block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Finder40Fence {
    pub network_domain: Hash64,
    pub responsibility_profile: Hash64,
    pub activation_daa: u64,
}

pub const APPROVED_FINDER40: Option<Finder40Fence> = None;

/// Bound by the original contract, never selected by the recovery date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CourtSplit {
    Legacy49,
    Finder40,
}

impl CourtSplit {
    /// Historical filings rounded across roles. RFC-0017 §7.3 rounds each
    /// offence separately. Multiple lots of that same offence still go
    /// through Offence::collect with their cumulative actual debit.
    pub(crate) fn individual_share(self, preceding_roles: u128, debit: u64) -> u128 {
        match self {
            Self::Legacy49 => self.reserve(preceding_roles + u128::from(debit)) - self.reserve(preceding_roles),
            Self::Finder40 => self.reserve(u128::from(debit)),
        }
    }

    /// Cumulative actual debit across all eligible sources of one offence.
    pub fn reserve(self, collected: u128) -> u128 {
        let pct = match self {
            Self::Legacy49 => 49,
            Self::Finder40 => 40,
        };
        collected / 100 * pct + collected % 100 * pct / 100
    }
}

/// The selected Court judgement and distribution terms commit to the authorized
/// fraction of each liability lot. Another lot of the same owner, model and role
/// cannot stand in for a named source.
#[derive(Debug)]
pub struct RecoveryPlan {
    split: CourtSplit,
    offence: Offence,
    // Outpoint and immutable lot index -> (balance at judgement, protected remainder).
    limits: std::collections::BTreeMap<(PalwBondKeyV2, u64), (u64, u64)>,
}

impl RecoveryPlan {
    #[cfg(test)]
    fn open(
        judgement: Hash64,
        distribution: Hash64,
        claim: Hash64,
        model: Hash64,
        defendant: Hash64,
        purpose: Purpose,
        ceiling: u64,
        liabilities: impl IntoIterator<Item = (Lot, u64)>,
    ) -> Result<(Self, Offence), Refusal> {
        Self::open_for_contract(CourtSplit::Legacy49, judgement, distribution, claim, model, defendant, purpose, ceiling, liabilities)
    }

    pub(crate) fn open_for_contract(
        split: CourtSplit,
        judgement: Hash64,
        distribution: Hash64,
        claim: Hash64,
        model: Hash64,
        defendant: Hash64,
        purpose: Purpose,
        ceiling: u64,
        liabilities: impl IntoIterator<Item = (Lot, u64)>,
    ) -> Result<(Self, Offence), Refusal> {
        use sha3::{Digest, Sha3_512};
        let mut limits = std::collections::BTreeMap::new();
        for (lot, authorized) in liabilities {
            if lot.owner != defendant || lot.model != model || lot.purpose != purpose || lot.index == 0 {
                return Err(Refusal::WrongSource);
            }
            if authorized == 0 || authorized > lot.remaining {
                return Err(Refusal::InsufficientCollateral);
            }
            let bounds = (lot.remaining, lot.remaining - authorized);
            if limits.insert((lot.funding, lot.index), bounds).is_some() {
                return Err(Refusal::WrongSource);
            }
        }
        if ceiling == 0 || limits.is_empty() {
            return Err(Refusal::InsufficientCollateral);
        }
        let terms = (judgement, distribution, claim, model, defendant, purpose, ceiling);
        let domain = match split {
            CourtSplit::Legacy49 => b"MISAKA/private/BMR1/court-recovery-sources/v1",
            CourtSplit::Finder40 => b"MISAKA/private/BMR1/court-recovery-sources/v2",
        };
        let mut hash = Sha3_512::new().chain_update(domain).chain_update(borsh::to_vec(&terms).expect("fixed Court recovery terms"));
        for (key, bounds) in &limits {
            hash.update(borsh::to_vec(&(key, bounds)).expect("fixed Court recovery source"));
        }
        let commitment = Hash64::from_bytes(hash.finalize().into());
        let offence = Offence { model, defendant, purpose, ceiling, collected: 0, plan: commitment };
        Ok((Self { split, offence, limits }, offence))
    }
}

impl Offence {
    pub fn collect(
        self,
        plan: &RecoveryPlan,
        source: Source,
        lot: Lot,
        expected: u64,
        amount: u64,
    ) -> Result<(Self, Source, Lot, Collection), Refusal> {
        if (Offence { collected: 0, ..self }) != plan.offence
            || lot.model != self.model
            || lot.owner != self.defendant
            || lot.purpose != self.purpose
        {
            return Err(Refusal::WrongSource);
        }
        let &(opening, protected) = plan.limits.get(&(lot.funding, lot.index)).ok_or(Refusal::WrongSource)?;
        if lot.remaining > opening || lot.remaining.checked_sub(amount).is_none_or(|left| left < protected) {
            return Err(Refusal::InsufficientCollateral);
        }
        let collected = self.collected.checked_add(amount).ok_or(Refusal::Overflow)?;
        if collected > self.ceiling {
            return Err(Refusal::InsufficientCollateral);
        }
        let (source, lot) = source.debit(lot, expected, amount)?;
        let finder = |s: u64| plan.split.reserve(u128::from(s)) as u64;
        let finder_reserve = finder(collected) - finder(self.collected);
        Ok((Self { collected, ..self }, source, lot, Collection { finder_reserve, burn: amount - finder_reserve }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tx::TransactionOutpoint;

    fn id(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn funded() -> Source {
        Source { funding: PalwBondKeyV2(TransactionOutpoint::new(id(1), 0)), owner: id(2), reserved: 0, sequence: 0 }
    }

    #[test]
    fn court_collects_only_the_backed_portion_of_its_lot() {
        let (source, mining) = funded().reserve(300, id(7), Purpose::Mining, 100, Some(50)).unwrap();
        let (source, _) = source.reserve(300, id(8), Purpose::Panel, 200, Some(100)).unwrap();
        for (collateral, collectible) in [(400, 100), (300, 100), (249, 49), (200, 0), (100, 0)] {
            assert_eq!(source.collectible(mining, collateral), Ok(collectible));
        }
    }

    #[test]
    fn retirement_pool_counts_only_actual_cash_at_the_execution_cut() {
        use crate::palw_model_market_v1::moe3::{MarketAmounts, Refusal};
        let registered = MarketAmounts::at_registration();
        assert_eq!(PoolRetirement::from_live_market(registered).unwrap().burn_sompi, 0);
        let market = MarketAmounts {
            virtual_cash: 20_000,
            real_cash: 107,
            seed_floor: 100,
            inventory: 70,
            holders: 25,
            retired: 5,
            issued: 100,
        };
        assert_eq!(
            PoolRetirement::from_live_market(market).unwrap(),
            PoolRetirement { burn_sompi: 107, frozen_inventory_atoms: 70, holder_atoms: 25 }
        );
        assert_eq!(PoolRetirement::from_live_market(MarketAmounts { real_cash: 99, ..market }), Err(Refusal::InvalidMarket));
        assert_eq!(PoolRetirement::from_live_market(MarketAmounts { holders: 26, ..market }), Err(Refusal::InvalidMarket));
    }

    #[test]
    fn one_source_two_roles_and_partial_recovery() {
        let model = id(3);
        let (source, mining) = funded().reserve(10_000, model, Purpose::Mining, 6_000, Some(100)).unwrap();
        let (source, panel) = source.reserve(10_000, model, Purpose::Panel, 4_000, Some(100)).unwrap();
        assert_eq!(source.reserve(10_000, id(4), Purpose::Mining, 1, Some(100)), Err(Refusal::InsufficientCollateral));
        assert_eq!(source.release(mining, 100, false, 0), Err(Refusal::Held));
        assert_eq!(source.release(mining, 101, true, 0), Err(Refusal::Held));
        assert_eq!(source.retire(panel, model, 0), Err(Refusal::WrongSource));
        assert_eq!(source.retire(mining, id(4), 0), Err(Refusal::WrongSource));
        let (plan, offence) =
            RecoveryPlan::open(id(4), id(5), id(6), model, mining.owner, Purpose::Mining, 100, [(mining, 100)]).unwrap();
        let (offence, source, mining, first) = offence.collect(&plan, source, mining, 0, 1).unwrap();
        assert_eq!(first, Collection { finder_reserve: 0, burn: 1 });
        assert_eq!(offence.collect(&plan, source, mining, 0, 99), Err(Refusal::StaleSequence));
        let (offence, source, mining, next) = offence.collect(&plan, source, mining, 1, 99).unwrap();
        assert_eq!(next, Collection { finder_reserve: 49, burn: 50 });
        assert_eq!(offence.collected, 100);
        assert_eq!(mining.remaining, 5900);
        let (source, spent) = source.retire(mining, model, 2).unwrap();
        assert!(source.retire(spent, model, 3).is_err());
        assert_eq!(source.reserved, 4000);
        let (source, released) = source.release(panel, 101, true, 0).unwrap();
        assert_eq!((source.reserved, released.remaining), (0, 0));
    }

    #[test]
    fn finder40_split_two_then_three_binds_one_offence_after_replay() {
        let (source, lot) = funded().reserve(5, id(7), Purpose::Mining, 5, Some(20)).unwrap();
        let (plan, initial) = RecoveryPlan::open_for_contract(
            CourtSplit::Finder40,
            id(1),
            id(2),
            id(3),
            lot.model,
            lot.owner,
            lot.purpose,
            5,
            [(lot, 5)],
        )
        .unwrap();
        let (partial, source, lot, a) = initial.collect(&plan, source, lot, 0, 2).unwrap();
        assert_eq!((a.finder_reserve, a.burn), (0, 2));
        let raw = borsh::to_vec(&(partial, source, lot)).unwrap();
        let (partial, source, lot): (Offence, Source, Lot) = borsh::from_slice(&raw).unwrap();
        assert!(partial.collect(&plan, source, lot, 0, 2).is_err());
        let (done, source, lot, b) = partial.collect(&plan, source, lot, 1, 3).unwrap();
        assert_eq!((done.collected, b.finder_reserve, a.burn + b.burn), (5, 2, 3));
        assert!(done.collect(&plan, source, lot, 2, 1).is_err());
        assert_eq!(CourtSplit::Finder40.individual_share(2, 3), 1);
        assert_eq!(CourtSplit::Legacy49.reserve(100), 49);
        assert_eq!(CourtSplit::Finder40.reserve(100), 40);
    }

    #[test]
    fn court_recovery_binds_individual_lots_and_rounds_across_sources() {
        let model = id(8);
        let purpose = Purpose::Mining;
        let (source, first) = funded().reserve(200, model, purpose, 100, Some(100)).unwrap();
        let (source, unrelated) = source.reserve(200, model, purpose, 100, Some(100)).unwrap();
        let other = Source { funding: PalwBondKeyV2(TransactionOutpoint::new(id(9), 1)), ..funded() };
        let (other, second) = other.reserve(100, model, purpose, 100, Some(100)).unwrap();
        let open =
            |judgement, distribution, lots| RecoveryPlan::open(judgement, distribution, id(6), model, first.owner, purpose, 100, lots);
        let lots = [(first, 1), (second, 99)];
        let (plan, offence) = open(id(2), id(3), lots).unwrap();
        let (current, accepted) =
            RecoveryPlan::open_for_contract(CourtSplit::Finder40, id(2), id(3), id(6), model, first.owner, purpose, 100, lots)
                .unwrap();
        assert_ne!(offence.plan, accepted.plan);
        assert_eq!(offence.collect(&current, source, first, 0, 1), Err(Refusal::WrongSource));
        let (partial, _, _, left) = accepted.collect(&current, source, first, 0, 1).unwrap();
        assert_eq!(partial.collect(&plan, other, second, 0, 99), Err(Refusal::WrongSource));
        let (done, _, _, right) = partial.collect(&current, other, second, 0, 99).unwrap();
        assert_eq!((done.collected, left.finder_reserve + right.finder_reserve, left.burn + right.burn), (100, 40, 60));
        let (reordered, _) = open(id(2), id(3), [(second, 99), (first, 1)]).unwrap();
        assert_eq!(plan.offence, reordered.offence);
        assert_eq!(Offence { ceiling: 101, ..offence }.collect(&plan, source, first, 0, 1), Err(Refusal::WrongSource));
        assert!(matches!(open(id(2), id(3), [(first, 1), (first, 2)]), Err(Refusal::WrongSource)));
        for (different, _) in [
            open(id(4), id(3), lots).unwrap(),
            open(id(2), id(4), lots).unwrap(),
            open(id(2), id(3), [(first, 2), (second, 98)]).unwrap(),
        ] {
            assert_eq!(offence.collect(&different, source, first, 0, 1), Err(Refusal::WrongSource));
        }
        assert_eq!(offence.collect(&plan, source, unrelated, 0, 1), Err(Refusal::WrongSource));
        assert_eq!(offence.collect(&plan, source, first, 0, 2), Err(Refusal::InsufficientCollateral));
        let (next, source, first, a) = offence.collect(&plan, source, first, 0, 1).unwrap();
        assert_eq!(next.collect(&plan, source, first, 1, 1), Err(Refusal::InsufficientCollateral));
        let (done, other, second, b) = next.collect(&reordered, other, second, 0, 99).unwrap();
        assert_eq!((source.reserved, other.reserved, first.remaining, second.remaining), (199, 1, 99, 1));
        assert_eq!((done.collected, a.finder_reserve + b.finder_reserve, a.burn + b.burn), (100, 49, 51));
    }

    #[test]
    fn verification_can_only_be_collected_for_its_own_offence() {
        let (source, lot) = funded().reserve(u64::MAX, id(9), Purpose::GateC, u64::MAX, Some(900)).unwrap();
        let (plan, offence) =
            RecoveryPlan::open(id(4), id(10), id(6), lot.model, lot.owner, Purpose::GateC, u64::MAX, [(lot, u64::MAX)]).unwrap();
        assert!(source.retire(lot, lot.model, 0).is_err());
        assert!(Offence { purpose: Purpose::Mining, ..offence }.collect(&plan, source, lot, 0, 1).is_err());
        let (offence, source, lot, outcome) = offence.collect(&plan, source, lot, 0, u64::MAX).unwrap();
        assert_eq!(outcome.finder_reserve, ((u128::from(u64::MAX) * 49) / 100) as u64);
        assert_eq!(outcome.burn + outcome.finder_reserve, u64::MAX);
        assert_eq!((offence.collected, source.reserved, lot.remaining), (u64::MAX, 0, 0));
    }
}
