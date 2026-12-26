//! Isolated direct acceptance only, one paid operation per accepting block.
//! A single writer holds the selected view until commit or batch discard.
//! Owner checkpoints are compared, never decoded into authority.
use super::*;
use kaspa_consensus_core::pq_accounts::native::recovery_fee::transport_v2::owner::Grant;
use kaspa_consensus_core::pq_accounts::native::recovery_fee::transport_v2::owner::{Ledger, Receipt, checkpoint_id, is_frame};
use misaka_pq_auth::account::recovery_window::signed::{Enrollment, Terms};

const OWNER: &[u8] = b"isolated/PQ02/owner/";
const MAX_CHECKPOINT: usize = 2048;

fn key(block: Hash64) -> Vec<u8> {
    [OWNER, block.as_byte_slice()].concat()
}

fn validate(origin: Origin, tx: &Transaction, receipt: &Receipt) -> io::Result<()> {
    let position = receipt.position();
    if !is_frame(tx)
        || origin.accepting != position.block
        || origin.carrier != position.block
        || origin.ordinal != position.index
        || receipt.txid() != tx.id()
        || receipt.checkpoint().len() > MAX_CHECKPOINT
    {
        return Err(invalid());
    }
    check(origin, tx, receipt.transport())
}

impl Journal {
    pub(super) fn owner_link(&self, block: Hash64) -> io::Result<Option<Hash64>> {
        let Some(row) = self.db.get_pinned(key(block)).map_err(io::Error::other)? else {
            return Ok(None);
        };
        if row.is_empty() || row.len() > MAX_CHECKPOINT {
            return Err(invalid());
        }
        Ok(Some(checkpoint_id(&row)))
    }

    fn predecessor(&self, previous: Hash64, receipt: &Receipt) -> io::Result<()> {
        self.check_grant(receipt.grant())?;
        let (header, prior) = self.record(previous)?;
        let expected = receipt.transport().previous_state();
        let activation = expected.successor().ok_or_else(invalid)?;
        let (link, _) = receipt.links();
        if prior.accepted_state() != expected
            || self.owner_link(previous)? != link
            || prior.previous_state().successor().is_some() != link.is_some()
            || (link.is_none() && (header.origin.carrier != activation.block || activation.block != previous))
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub fn attach_owner(&mut self, origin: Origin, tx: &Transaction, receipt: &Receipt, limit: u64) -> io::Result<WriteBatch> {
        validate(origin, tx, receipt)?;
        let previous = self.tip()?.ok_or_else(invalid)?;
        self.predecessor(previous, receipt)?;
        let mut batch = WriteBatch::default();
        batch.put(key(origin.accepting), receipt.checkpoint());
        self.append(origin, tx, receipt.transport(), Some(previous), batch, limit)
    }

    pub fn detach_owner(&mut self, origin: Origin, tx: &Transaction, replay: &Receipt, limit: u64) -> io::Result<WriteBatch> {
        validate(origin, tx, replay)?;
        let (header, _) = self.record(origin.accepting)?;
        self.predecessor(header.previous.ok_or_else(invalid)?, replay)?;
        if self.owner_link(origin.accepting)? != Some(replay.links().1) {
            return Err(invalid());
        }
        let mut batch = WriteBatch::default();
        batch.delete(key(origin.accepting));
        self.pop(origin, tx, replay.transport(), batch, limit)
    }

    /// Start from independently verified activation and its isolated funding set.
    /// The host supplies the complete ordered owner suffix from the selected
    /// chain and runs the native validator with each historical prefix. Drop
    /// all staged changes on failure, including a missing or extra suffix.
    pub fn resume_owner(
        &self,
        grant: Grant,
        terms: Terms,
        initialize: impl FnOnce(&Enrollment) -> io::Result<Ledger>,
        mut funds: UtxoCollection,
        suffix: &[(Origin, &Transaction)],
        mut replay: impl FnMut(&Enrollment, &mut Ledger, &mut UtxoCollection, Origin, &Transaction) -> io::Result<Receipt>,
    ) -> io::Result<(Ledger, UtxoCollection, Vec<Receipt>)> {
        let enrollment = self.restore_enrollment(grant, terms)?;
        let mut ledger = initialize(&enrollment)?;
        if ledger.grant() != grant {
            return Err(invalid());
        }
        let mut previous = ledger.transport().successor().ok_or_else(invalid)?.block;
        let (anchor, activation) = self.record(previous)?;
        if ledger.history().is_some()
            || activation.accepted_state() != ledger.transport()
            || activation.previous_state().successor().is_some()
            || anchor.origin.carrier != previous
            || self.owner_link(previous)?.is_some()
        {
            return Err(invalid());
        }
        let mut receipts = Vec::new();
        // This namespace is dedicated to one activation. Bound the scan by
        // the authenticated suffix, including the empty suffix after undo.
        let mut keys = suffix.iter().map(|(o, _)| key(o.accepting)).collect::<std::collections::HashSet<_>>();
        if keys.len() != suffix.len() {
            return Err(invalid());
        }
        let mut rows = self.db.raw_iterator();
        rows.seek(OWNER);
        while let Some(k) = rows.key().filter(|k| k.starts_with(OWNER)) {
            if !keys.remove(k) {
                return Err(invalid());
            }
            rows.next();
        }
        rows.status().map_err(io::Error::other)?;
        if !keys.is_empty() {
            return Err(invalid());
        }
        drop(rows);
        for &(origin, tx) in suffix {
            let link = ledger.history();
            let receipt = replay(&enrollment, &mut ledger, &mut funds, origin, tx)?;
            validate(origin, tx, &receipt)?;
            let expected = encode(origin, Some(previous), receipt.transport())?;
            let saved = self.db.get_pinned(row_key(origin.accepting)).map_err(io::Error::other)?.ok_or_else(invalid)?;
            let checkpoint = self.db.get_pinned(key(origin.accepting)).map_err(io::Error::other)?.ok_or_else(invalid)?;
            if receipt.links().0 != link
                || Some(receipt.links().1) != ledger.history()
                || receipt.transport().accepted_state() != ledger.transport()
                || &saved[..] != expected.as_slice()
                || &checkpoint[..] != receipt.checkpoint()
            {
                return Err(invalid());
            }
            previous = origin.accepting;
            receipts.push(receipt);
        }
        if self.tip()? != Some(previous) {
            return Err(invalid());
        }
        // Only the isolated funding namespace, never the node UTXO set.
        let mut count = 0;
        for item in self.funds.iterator() {
            let (point, entry) = item.map_err(|_| invalid())?;
            if funds.get(&point) != Some(entry.as_ref()) {
                return Err(invalid());
            }
            count += 1;
        }
        if count != funds.len() {
            return Err(invalid());
        }
        Ok((ledger, funds, receipts))
    }
}
