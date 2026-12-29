//! Fee sources, principal, issued stock and unissued allowances never
//! share a running balance. A dedicated receivable is not a paid UTXO.
use super::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Provider {
    pub recipient: Hash64,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Quote {
    pub minimum: u64,
    pub delivery: Vec<u64>,
    pub verification: u64,
    pub storage: u64,
    pub providers: Vec<Provider>,
}
/// Non-wire view of the original allocation. A canonical part fixes the
/// amount once. It is not evidence that a particular provider served it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageAllocation {
    /// The recipient earned no units in the signed split.
    Zero,
    /// The provider-specific account must retain these units.
    Reserved(u64),
    /// Already included in the original payer's one refund, never re-split.
    Returned(u64),
}

/// The unconsumed delivery allowance and the two independently priced
/// reservations at closure. A confirmed failed share is returned only
/// after this split, never by repricing the remaining providers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReleaseCosts {
    pub remaining: u64,
    pub unused_delivery: u64,
    pub unused_judgment: u64,
    pub unused_storage: u64,
    pub judgment: u64,
    pub storage: u64,
}

impl Quote {
    pub fn new(minimum: u64, amounts: &[u64], verification: u64, storage: u64, providers: Vec<Provider>) -> io::Result<Self> {
        if minimum == 0
            || amounts.is_empty()
            || amounts.contains(&0)
            || verification == 0
            || storage == 0
            || providers.iter().any(|p| p.recipient == Hash64::default() || p.bytes == 0)
            || providers.windows(2).any(|w| w[0].recipient >= w[1].recipient)
            || providers.iter().try_fold(0u64, |s, p| s.checked_add(p.bytes)) != Some(storage)
        {
            return Err(invalid());
        }
        let this = Self { minimum, delivery: amounts.iter().map(|&n| minimum.max(n)).collect(), verification, storage, providers };
        this.total()?;
        Ok(this)
    }
    fn cost(&self, n: u64) -> io::Result<u64> {
        self.minimum.checked_mul(n.div_ceil(1024)).ok_or_else(invalid)
    }
    pub fn occupation(&self) -> io::Result<u64> {
        self.minimum.checked_mul(self.delivery.len().try_into().map_err(|_| invalid())?).ok_or_else(invalid)
    }
    pub fn total(&self) -> io::Result<u64> {
        if self.minimum == 0
            || self.delivery.is_empty()
            || self.delivery.iter().any(|f| *f < self.minimum)
            || self.verification == 0
            || self.storage == 0
            || self.providers.iter().any(|p| p.bytes == 0 || p.recipient == Hash64::default())
            || self.providers.windows(2).any(|w| w[0].recipient >= w[1].recipient)
            || self.providers.iter().try_fold(0u64, |s, p| s.checked_add(p.bytes)) != Some(self.storage)
        {
            return Err(invalid());
        }
        let judge = self.cost(self.verification)?;
        let storage = self.cost(self.storage)?;
        self.delivery
            .iter()
            .try_fold(self.occupation()?, |s, n| s.checked_add(*n))
            .and_then(|s| s.checked_add(judge))
            .and_then(|s| s.checked_add(storage))
            .ok_or_else(invalid)
    }
    pub fn release_costs(&self, parts: usize, consumed: u64, stored: u64) -> io::Result<ReleaseCosts> {
        let opening = self.total()?;
        if parts == 0
            || stored == 0
            || stored > self.storage
            || consumed > self.verification
            || (consumed != 0 && parts != self.delivery.len())
        {
            return Err(invalid());
        }
        let remaining = self
            .delivery
            .get(..parts)
            .ok_or_else(invalid)?
            .iter()
            .copied()
            .try_fold(opening.checked_sub(self.occupation()?).ok_or_else(invalid)?, u64::checked_sub)
            .ok_or_else(invalid)?;
        let unused_delivery = self.delivery[parts..].iter().copied().try_fold(0u64, u64::checked_add).ok_or_else(invalid)?;
        let judgment = self.cost(consumed)?;
        let storage = self.cost(stored)?;
        let unused_judgment = self.cost(self.verification)?.checked_sub(judgment).ok_or_else(invalid)?;
        let unused_storage = self.cost(self.storage)?.checked_sub(storage).ok_or_else(invalid)?;
        if [unused_delivery, unused_judgment, unused_storage, judgment, storage].into_iter().try_fold(0u64, u64::checked_add)
            != Some(remaining)
        {
            return Err(invalid());
        }
        Ok(ReleaseCosts { remaining, unused_delivery, unused_judgment, unused_storage, judgment, storage })
    }

    pub(super) fn settle(
        &self,
        remaining: u64,
        parts: usize,
        consumed: u64,
        stored: u64,
        failed: &BTreeSet<Hash64>,
    ) -> io::Result<Fees> {
        let split = self.release_costs(parts, consumed, stored)?;
        if remaining != split.remaining {
            return Err(invalid());
        }
        let adjudication = split.judgment;
        let mut storage = self.storage_charges(stored)?;
        let mut refund = split
            .unused_delivery
            .checked_add(split.unused_judgment)
            .and_then(|v| v.checked_add(split.unused_storage))
            .ok_or_else(invalid)?;
        for id in failed {
            refund = refund.checked_add(storage.remove(id).ok_or_else(invalid)?).ok_or_else(invalid)?;
        }
        Ok(Fees { adjudication, storage, refund })
    }

    // Called only after checking the canonical quote. Failed shares are
    // taken out after the common rounding, never before.
    fn storage_charges(&self, stored: u64) -> io::Result<BTreeMap<Hash64, u64>> {
        if stored > self.storage {
            return Err(invalid());
        }
        let amount = self.cost(stored)?;
        let mut storage = BTreeMap::new();
        let mut residue = amount;
        for p in &self.providers {
            let share = (u128::from(amount) * u128::from(p.bytes) / u128::from(self.storage)) as u64;
            residue = residue.checked_sub(share).ok_or_else(invalid)?;
            storage.insert(p.recipient, share);
        }
        for n in storage.values_mut() {
            if residue == 0 {
                break;
            }
            *n = n.checked_add(1).ok_or_else(invalid)?;
            residue -= 1;
        }
        if residue != 0 {
            return Err(invalid());
        }
        Ok(storage)
    }

    pub(super) fn storage_allocation(
        &self,
        stored: u64,
        failed: &BTreeSet<Hash64>,
    ) -> io::Result<BTreeMap<Hash64, StorageAllocation>> {
        self.total()?;
        let storage = self.storage_charges(stored)?;
        if failed.len() > storage.len() || failed.iter().any(|id| !storage.contains_key(id)) {
            return Err(invalid());
        }
        Ok(storage
            .into_iter()
            .map(|(recipient, amount)| {
                let allocation = if failed.contains(&recipient) {
                    StorageAllocation::Returned(amount)
                } else if amount == 0 {
                    StorageAllocation::Zero
                } else {
                    StorageAllocation::Reserved(amount)
                };
                (recipient, allocation)
            })
            .collect())
    }
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Fees {
    pub adjudication: u64,
    pub storage: BTreeMap<Hash64, u64>,
    pub refund: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub enum Asset {
    Principal,
    Assignment,
    Service,
    IssuedSuccess,
    Unissued,
    Bond,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Source {
    pub id: Hash64,
    pub owner: Hash64,
    pub currency: Hash64,
    pub asset: Asset,
    pub opening: u64,
    pub recipient: Hash64,
    pub refund: Hash64,
    pub burn: Hash64,
    pub cap: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Plan {
    // Each variant fixes the source and its disposition, including a
    // refund destination for the same original owner. No cross-currency net.
    pub variants: [Vec<Source>; 3],
}
impl Plan {
    /// Recover the original order after removing only service deposits
    /// already owned by the selected docket. Even a retired slot remains
    /// booked. This read confers neither a payout nor a new authority.
    pub fn pending_sources<'a>(
        &'a self,
        original: &[Source],
        failure: Failure,
        booked: Option<&'a BTreeSet<Hash64>>,
    ) -> io::Result<impl Iterator<Item = &'a Source> + 'a> {
        self.check(original)?;
        let variant = &self.variants[failure as usize];
        if let Some(used) = booked {
            let matched = variant.iter().filter(|s| s.asset == Asset::Service && used.contains(&s.id)).count();
            if matched != used.len() {
                return Err(invalid());
            }
        }
        Ok(variant.iter().filter(move |s| !booked.is_some_and(|b| b.contains(&s.id))))
    }

    pub fn check(&self, original: &[Source]) -> io::Result<()> {
        let mut ids = BTreeSet::new();
        if original.is_empty() || self.variants.iter().any(|v| v.as_slice() != original) {
            return Err(invalid());
        }
        for s in original {
            if !nonzero(&[s.id, s.currency, s.owner, s.recipient, s.refund, s.burn])
                || !ids.insert(s.id)
                || s.opening == 0
                || s.opening > s.cap
            {
                return Err(invalid());
            }
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize, Default)]
pub struct Prior {
    pub paid: u64,
    pub burned: u64,
    pub credited: u64,
    pub service_owed: u64,
    pub other_obligations: u64,
    pub recovery: Option<Hash64>,
    pub collected: u64,
    pub prior_collected: u64,
    pub prior_prover: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize, Default)]
pub struct Disposition {
    pub refund_credit: u64,
    pub service_credit: u64,
    pub burn: u64,
    pub release_allowance: u64,
    pub released_principal: u64,
    pub carried: u64,
    pub prover: u64,
}
impl Source {
    pub fn close(self, p: Prior) -> io::Result<Disposition> {
        let mut d = Disposition::default();
        let net = self
            .opening
            .checked_sub(p.paid)
            .and_then(|n| n.checked_sub(p.burned))
            .and_then(|n| n.checked_sub(p.credited))
            .ok_or_else(invalid)?;
        if p.service_owed != 0 && self.asset != Asset::Service
            || p.other_obligations != 0
                && self.asset != Asset::Bond
                && !(self.asset == Asset::Service && p.burned != 0 && p.service_owed == 0 && p.other_obligations == net)
            || (p.recovery.is_some() || p.collected != 0 || p.prior_collected != 0 || p.prior_prover != 0) && self.asset != Asset::Bond
        {
            return Err(invalid());
        }
        match self.asset {
            Asset::Unissued => {
                if p.paid != 0 || p.burned != 0 || p.credited != 0 {
                    return Err(invalid());
                }
                d.release_allowance = net;
            }
            Asset::IssuedSuccess => d.burn = net,
            Asset::Principal | Asset::Service | Asset::Assignment => {
                d.service_credit = p.service_owed;
                // A spent dedicated service source has already transferred all
                // its non-storage legs. The selected checker binds the exact
                // remaining sum to the individual provider accounts.
                d.carried = p.other_obligations;
                d.refund_credit = net.checked_sub(d.carried).and_then(|n| n.checked_sub(p.service_owed)).ok_or_else(invalid)?;
            }
            Asset::Bond => {
                if (p.collected > 0) != p.recovery.is_some() || p.recovery == Some(Hash64::default()) {
                    return Err(invalid());
                }
                let share = |n: u64| (u128::from(n) * 40 / 100) as u64;
                // The old cumulative share affects rounding, never the
                // amount available for release. Its previous principal
                // debit must already be present in the net deductions.
                // A lapsed finder reserve can add to the burned amount.
                if p.prior_prover != share(p.prior_collected)
                    || p.prior_collected > self.opening.checked_sub(net).ok_or_else(invalid)?
                    || p.burned < p.prior_collected.checked_sub(p.prior_prover).ok_or_else(invalid)?
                {
                    return Err(invalid());
                }
                d.prover = share(p.prior_collected.checked_add(p.collected).ok_or_else(invalid)?) - p.prior_prover;
                d.burn = p.collected.checked_sub(d.prover).ok_or_else(invalid)?;
                d.carried = p.other_obligations;
                d.released_principal = net.checked_sub(p.collected).and_then(|n| n.checked_sub(d.carried)).ok_or_else(invalid)?;
            }
        }
        let amounts = [d.refund_credit, d.service_credit, d.burn, d.release_allowance, d.released_principal, d.carried, d.prover];
        if amounts.into_iter().try_fold(0u64, u64::checked_add) != Some(net) {
            return Err(invalid());
        }
        Ok(d)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Receipt {
    pub scope: Scope,
    pub claim: Hash64,
    pub case: Hash64,
    pub generation: u64,
    pub position: Position,
    pub terminal: Failure,
    pub source: Source,
    pub prior: Prior,
    pub result: Disposition,
    pub id: Hash64,
}
impl Plan {
    pub fn close(
        &self,
        scope: Scope,
        claim: Hash64,
        case: Hash64,
        generation: u64,
        position: Position,
        terminal: Failure,
        prior: &BTreeMap<Hash64, Prior>,
        used: &BTreeSet<Hash64>,
    ) -> io::Result<Vec<Receipt>> {
        if !nonzero(&[scope.contract, scope.network, claim, position.block])
            || (case == Hash64::default()) != (generation == 0)
            || hash(TAG, self)? != scope.failure_plan
            || hash(TAG, &self.variants[0])? != scope.funding
        {
            return Err(invalid());
        }
        self.check(&self.variants[0])?;
        let mut out = Vec::new();
        for &source in &self.variants[terminal as usize] {
            if used.contains(&source.id) {
                continue;
            }
            let p = *prior.get(&source.id).ok_or_else(invalid)?;
            let result = source.close(p)?;
            let id = hash(TAG, &(scope, claim, case, generation, position, terminal, source, p, result))?;
            out.push(Receipt { scope, claim, case, generation, position, terminal, source, prior: p, result, id });
        }
        Ok(out)
    }
}

pub mod history;

/// Read-only projection of an existing individual Court collection. Awarded
/// includes queued native payouts. It is not proof of payment to a UTXO.
/// Neither the filing fee nor the occupation/storage costs are collateral.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Collection {
    pub offence: Hash64,
    pub owner: Hash64,
    pub funding: crate::palw_state_v2::PalwBondKeyV2,
    pub lot: u64,
    pub sequence: u64,
    pub cap: u64,
    pub debit: u64,
    pub initial_burn: u64,
    pub reserved: u64,
    pub awarded: u64,
    pub beneficiary: Option<Hash64>,
    pub terminal_burn: u64,
}

/// Disjoint breakdown of an award, in sompi. A missing expired physical
/// receipt cannot be reconstructed from award or tranche markers alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AwardPayments {
    pub unqueued: u64,
    pub queued: u64,
    pub paid: u64,
    pub unconfirmed: u64,
}
