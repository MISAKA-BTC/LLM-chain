//! Atomic replacement of a directly accepted payment suffix. One serialized
//! writer holds both selected views through commit or batch discard.
use super::*;
use kaspa_consensus_core::pq_accounts::native::recovery_fee::transport_v2::owner::{Ledger, spend::is_frame};

pub(super) const SPEND: &[u8] = b"isolated/PQ02/spend/";
pub(super) fn key(block: Hash64) -> Vec<u8> {
    [SPEND, block.as_byte_slice()].concat()
}

/// Keep the first `keep` payments of the authenticated history. Never
/// accept precomputed receipts or a caller-provided fork balance.
pub(crate) struct SpendSwitch<'a> {
    pub keep: usize,
    pub replacement: &'a [(Origin, &'a Transaction)],
    pub limit: u64,
}

#[derive(Clone)]
struct Branch {
    tip: Hash64,
    daa: u64,
    coins: UtxoCollection,
}

impl Branch {
    fn advance(
        &mut self,
        ledger: &Ledger,
        origin: Origin,
        tx: &Transaction,
        verify: &mut impl FnMut(Hash64, &UtxoCollection, Origin, &Transaction) -> io::Result<Spent>,
    ) -> io::Result<Vec<u8>> {
        if origin.accepting == self.tip || !is_frame(tx) {
            return Err(invalid());
        }
        let spent = verify(self.tip, &self.coins, origin, tx)?;
        if ledger.finalized() != Some(spent.active()) || spent.daa() < self.daa {
            return Err(invalid());
        }
        let row = spent.checkpoint(origin, tx)?;
        if row.len() > MAX_ROW {
            return Err(invalid());
        }
        for (point, entry) in &spent.diff().remove {
            if self.coins.remove(point).as_ref() != Some(entry) {
                return Err(invalid());
            }
        }
        for (point, entry) in &spent.diff().add {
            if self.coins.insert(*point, entry.clone()).is_some() {
                return Err(invalid());
            }
        }
        self.tip = origin.accepting;
        self.daa = spent.daa();
        Ok(row)
    }
}

impl Journal {
    /// Called only after the registration, both committees, owner receipts
    /// and exact key sets have been checked. With no change replay is read-only.
    pub(super) fn reconcile_spends(
        &self,
        tip: Hash64,
        ledger: &Ledger,
        coins: UtxoCollection,
        current: &[(Origin, &Transaction)],
        change: Option<SpendSwitch<'_>>,
        mut audit: repair::Audit,
        mut verify: impl FnMut(Hash64, &UtxoCollection, Origin, &Transaction) -> io::Result<Spent>,
    ) -> io::Result<(UtxoCollection, Option<WriteBatch>)> {
        let keep = change.as_ref().map_or(current.len(), |plan| plan.keep);
        let (prefix, retired) = current.split_at_checked(keep).ok_or_else(invalid)?;
        let mut old = Branch { tip, daa: 0, coins };
        let mut replay = |branch: &mut Branch, rows: &[(Origin, &Transaction)]| -> io::Result<()> {
            for &(origin, tx) in rows {
                let row = branch.advance(ledger, origin, tx, &mut verify)?;
                audit.observe(self, origin, tx)?;
                let saved = self.db.get_pinned(key(origin.accepting)).map_err(io::Error::other)?;
                if saved.as_deref() != Some(row.as_slice())
                    || self.owner_link(origin.accepting)?.is_some()
                    || self.db.get_pinned(row_key(origin.accepting)).map_err(io::Error::other)?.is_some()
                {
                    return Err(invalid());
                }
            }
            Ok(())
        };
        replay(&mut old, prefix)?;
        let fork = change.as_ref().map(|_| old.clone());
        replay(&mut old, retired)?;
        if self.tip()? != Some(old.tip) {
            return Err(invalid());
        }
        self.check_funds(&old.coins)?;
        audit.finish(self)?;
        let Some(plan) = change else {
            return Ok((old.coins, None));
        };
        let mut next = fork.ok_or_else(invalid)?;
        if retired.is_empty() && plan.replacement.is_empty() {
            return Err(invalid());
        }
        let mut batch = WriteBatch::default();
        for &(origin, tx) in retired {
            self.remove_original(&mut batch, origin, tx)?;
            batch.delete(key(origin.accepting));
            if batch.size_in_bytes() as u64 > plan.limit {
                return Err(invalid());
            }
        }
        // A transaction may be accepted again on a sibling. Only a
        // verified, retired record may lose its reverse binding here.
        let removed: std::collections::HashSet<_> = retired.iter().map(|(_, tx)| tx.id()).collect();
        let mut inserted = std::collections::HashSet::new();
        let mut transactions = std::collections::HashSet::new();
        for &(origin, tx) in plan.replacement {
            let id = origin.accepting;
            // Never repaint an existing block with a different spend, even
            // when it is being detached by this very batch.
            if !transactions.insert(tx.id())
                || !inserted.insert(id)
                || self.db.get_pinned(key(id)).map_err(io::Error::other)?.is_some()
                || self.db.get_pinned(row_key(id)).map_err(io::Error::other)?.is_some()
                || self.owner_link(id)?.is_some()
            {
                return Err(invalid());
            }
            let row = next.advance(ledger, origin, tx, &mut verify)?;
            self.append_original(&mut batch, origin, tx, removed.contains(&tx.id()))?;
            batch.put(key(id), row);
            if batch.size_in_bytes() as u64 > plan.limit {
                return Err(invalid());
            }
        }
        batch.put(TIP, borsh::to_vec(&next.tip)?);
        let batch = self.stage_funds(batch, old.coins, &next.coins, plan.limit)?;
        Ok((next.coins, Some(batch)))
    }
}
