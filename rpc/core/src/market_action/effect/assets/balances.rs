use super::*;

type Source = (Hash64, Option<PalwBondKeyV2>);

#[derive(Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Balances {
    pub(super) next: u64,
    atoms: BTreeMap<Source, u128>,
    allowances: BTreeMap<(Source, Hash64), u128>,
    other_nonces: BTreeMap<Hash64, u64>,
}

impl Balances {
    pub(super) fn read(state: &PalwChainStateV2, signer: Hash64, candidates: &BTreeMap<Hash64, Order>) -> Option<Self> {
        let model = candidates.first_key_value()?.1.model;
        Self::read_for(state, model, signer, candidates.values().map(|&o| (signer, o)))
    }

    pub(super) fn read_for(
        state: &PalwChainStateV2,
        model: Hash64,
        signer: Hash64,
        rows: impl Iterator<Item = (Hash64, Order)>,
    ) -> Option<Self> {
        let mut b = Self { next: state.moe3_next_nonce(model, signer).ok()?, ..Self::default() };
        for (payer, o) in rows {
            if payer != signer && !b.other_nonces.contains_key(&payer) {
                b.other_nonces.insert(payer, state.moe3_next_nonce(model, payer).ok()?);
            }
            let (owner, spender, destination) = match o.side {
                Side::Transfer { recipient, .. } => (payer, payer, Some(recipient)),
                Side::TransferFrom { owner, recipient, .. } => (owner, payer, Some(recipient)),
                Side::Approve { spender, .. } => (payer, spender, None),
                Side::Limit { .. } | Side::Cancel { .. } | Side::Replace { .. } => (payer, payer, None),
                _ => return None,
            };
            if o.model != model {
                return None;
            }
            let source = (owner, o.bond);
            if !b.allowances.contains_key(&(source, spender)) {
                let row = state.moe3_position_view(model, owner, spender, o.bond).ok()?;
                if owner != signer {
                    b.other_nonces.insert(owner, row.next_nonce);
                }
                b.atoms.insert(source, row.balance);
                b.allowances.insert((source, spender), row.allowance);
            }
            if let Some(dest) = destination.filter(|id| !b.atoms.contains_key(&(*id, None))) {
                let wallet = state.moe3_position_view(o.model, dest, dest, None).ok()?;
                b.atoms.insert((dest, None), wallet.balance);
            }
        }
        Some(b)
    }

    pub(super) fn nonce(&self, signer: Hash64, payer: Hash64) -> Option<u64> {
        if payer == signer { Some(self.next) } else { self.other_nonces.get(&payer).copied() }
    }

    pub(super) fn advance(&mut self, signer: Hash64, payer: Hash64, nonce: u64) -> Option<()> {
        let next = if payer == signer { &mut self.next } else { self.other_nonces.get_mut(&payer)? };
        if *next != nonce {
            return None;
        }
        *next = nonce.checked_add(1)?;
        Some(())
    }

    pub(super) fn observes(&self, owner: Hash64) -> bool {
        self.atoms.keys().any(|&(id, _)| id == owner)
    }

    pub(super) fn wallet(&mut self, id: Hash64) -> Option<&mut u128> {
        self.atoms.get_mut(&(id, None))
    }

    pub(super) fn apply(&mut self, signer: Hash64, o: Order) -> Option<Amounts> {
        let mut a = Amounts::default();
        let (owner, dest, amount) = match o.side {
            Side::Transfer { recipient, atoms, .. } => (signer, recipient, atoms),
            Side::TransferFrom { owner, recipient, atoms, .. } => {
                let left = self.allowances.get_mut(&((owner, o.bond), signer))?;
                let old = *left;
                *left = old.checked_sub(atoms)?;
                a.allowance = Some((old, *left));
                (owner, recipient, atoms)
            }
            Side::Approve { spender, atoms, .. } => {
                let allowed = self.allowances.get_mut(&((signer, o.bond), spender))?;
                a.allowance = Some((*allowed, atoms));
                *allowed = atoms;
                return Some(a);
            }
            _ => return None,
        };
        let source = self.atoms.get_mut(&(owner, o.bond))?;
        let left = source.checked_sub(amount)?;
        if (owner, o.bond) == (dest, None) {
            // fold_position still consumes the nonce and delegated allowance.
            a.effective = Some(0);
        } else {
            *source = left;
            let credit = self.wallet(dest)?;
            *credit = credit.checked_add(amount)?;
            a.effective = Some(amount);
        }
        Some(a)
    }

    #[cfg(test)]
    pub(super) fn with_account(mut self, payer: Hash64, nonce: u64, balance: u128, spender: Hash64, allowance: u128) -> Self {
        self.other_nonces.insert(payer, nonce);
        self.atoms.insert((payer, None), balance);
        self.allowances.insert(((payer, None), spender), allowance);
        self
    }

    #[cfg(test)]
    pub(super) fn fixture(next: u64, signer: Hash64, recipient: Hash64, source: u128, dest: u128, approved: u128) -> Self {
        Self {
            next,
            atoms: BTreeMap::from([((signer, None), source), ((recipient, None), dest)]),
            allowances: BTreeMap::from([(((signer, None), signer), approved)]),
            ..Self::default()
        }
    }
}
