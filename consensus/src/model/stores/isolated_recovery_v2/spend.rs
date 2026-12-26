//! One direct native transfer per selected block after the finalization.
//! Neither a saved receipt nor a selected tip can authenticate a transfer.
use super::*;

pub(super) const SPEND: &[u8] = b"isolated/PQ02/spend/";
pub(super) fn key(block: Hash64) -> Vec<u8> {
    [SPEND, block.as_byte_slice()].concat()
}

impl Journal {
    pub(super) fn spend_row(&self, origin: Origin, tx: &Transaction, spent: &Spent, saved: bool) -> io::Result<Vec<u8>> {
        let active = spent.active();
        let row = spent.checkpoint(origin, tx)?;
        let stored = self.db.get_pinned(key(origin.accepting)).map_err(io::Error::other)?;
        if row.len() > MAX_ROW
            || stored.as_deref() != saved.then_some(row.as_slice())
            || self.owner_link(active.finalized)? != Some(active.history)
            || (origin.parent != active.finalized && self.db.get_pinned(key(origin.parent)).map_err(io::Error::other)?.is_none())
            || self.owner_link(origin.accepting)?.is_some()
            || self.db.get_pinned(row_key(origin.accepting)).map_err(io::Error::other)?.is_some()
        {
            return Err(invalid());
        }
        Ok(row)
    }

    pub(crate) fn attach_spend(&mut self, origin: Origin, tx: &Transaction, spent: &Spent, limit: u64) -> io::Result<WriteBatch> {
        self.stage_spend(origin, tx, spent, false, limit)
    }

    pub(crate) fn detach_spend(&mut self, origin: Origin, tx: &Transaction, replay: &Spent, limit: u64) -> io::Result<WriteBatch> {
        self.stage_spend(origin, tx, replay, true, limit)
    }

    fn stage_spend(&mut self, origin: Origin, tx: &Transaction, spent: &Spent, undo: bool, limit: u64) -> io::Result<WriteBatch> {
        let (from, to) = if undo { (origin.accepting, origin.parent) } else { (origin.parent, origin.accepting) };
        if self.tip()? != Some(from) {
            return Err(invalid());
        }
        let row = self.spend_row(origin, tx, spent, undo)?;
        let diff = spent.diff();
        let (take, give) = if undo { (&diff.add, &diff.remove) } else { (&diff.remove, &diff.add) };
        for (point, entry) in take {
            if self.funds.get(point).optional().map_err(io::Error::other)?.as_deref() != Some(entry) {
                return Err(invalid());
            }
        }
        for point in give.keys() {
            if self.funds.get(point).optional().map_err(io::Error::other)?.is_some() {
                return Err(invalid());
            }
        }
        let mut batch = WriteBatch::default();
        batch.put(TIP, borsh::to_vec(&to)?);
        if undo {
            batch.delete(key(origin.accepting));
            self.funds.write_diff_batch(&mut batch, &diff.as_reversed()).map_err(io::Error::other)?;
        } else {
            batch.put(key(origin.accepting), row);
            self.funds.write_diff_batch(&mut batch, diff).map_err(io::Error::other)?;
        }
        if batch.size_in_bytes() as u64 > limit {
            return Err(invalid());
        }
        Ok(batch)
    }
}
