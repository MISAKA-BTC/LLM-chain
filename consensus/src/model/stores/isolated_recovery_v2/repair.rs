//! Repair only an absent local copy, never a charge or an authorization.
//! The caller keeps the selected replay and exclusive writer guard through
//! batch commit or discard. Every page starts and ends with full validation.
use super::*;
use original::{Copies, Gaps};
use registration::Layout;
use std::{fmt, sync::Weak};

pub(super) struct Audit {
    sequence: u64,
    head: Option<Hash64>,
    layout: Layout,
    first: Option<(Copies, Gaps)>,
}

fn changed() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, "isolated history changed during replay; pin and replay again")
}

impl Audit {
    pub fn begin(
        journal: &Journal,
        sequence: u64,
        head: Option<Hash64>,
        prefix: &[(Origin, &Transaction)],
        suffix: &[(Origin, &Transaction)],
        spends: &[(Origin, &Transaction)],
    ) -> io::Result<Self> {
        let layout = journal.layout()?;
        let rows = prefix.iter().chain(suffix).chain(spends);
        // A missing entry is provisional until all expected rows have been
        // reverified. An orphan or duplicate id is always a hard failure.
        journal.check_keys(
            original::ORIGINAL,
            rows.clone().filter(|_| layout != Layout::External).map(|(o, _)| original::key(o.accepting)),
            true,
        )?;
        journal.check_keys(
            original::REVERSE,
            rows.filter(|_| matches!(layout, Layout::Indexed(_))).map(|(_, tx)| original::reverse(tx.id())),
            true,
        )?;
        Ok(Self { sequence, head, layout, first: None })
    }

    pub fn observe(&mut self, journal: &Journal, origin: Origin, tx: &Transaction) -> io::Result<()> {
        let copies = Copies::new(self.layout, origin, tx)?;
        let gaps = copies.check(journal)?;
        if gaps.any() && self.first.is_none() {
            self.first = Some((copies, gaps));
        }
        Ok(())
    }

    // Never expose a partial replay. Either the complete history is intact,
    // or there is one bounded, authenticated pair for the local writer.
    pub fn finish(self, journal: &Journal) -> io::Result<()> {
        if journal.tip()? != self.head || journal.db.latest_sequence_number() != self.sequence {
            return Err(changed());
        }
        if let Some((copies, gaps)) = self.first {
            let missing = Missing {
                database: journal.db.open_lifetime(),
                sequence: self.sequence,
                head: self.head.ok_or_else(invalid)?,
                layout: self.layout,
                copies,
                gaps,
            };
            return Err(io::Error::new(io::ErrorKind::WouldBlock, missing));
        }
        Ok(())
    }
}

// Private, transient and deliberately non-serializable. Neither logs nor
// callers receive a transaction, a signature, or a partially rebuilt ledger.
struct Missing {
    database: Weak<()>,
    sequence: u64,
    head: Hash64,
    layout: Layout,
    copies: Copies,
    gaps: Gaps,
}
impl fmt::Debug for Missing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MissingOriginal").field("block", &self.copies.block).field("gaps", &self.gaps).finish()
    }
}
impl fmt::Display for Missing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "isolated local history incomplete at accepting block {}", self.copies.block)
    }
}
impl std::error::Error for Missing {}

impl Journal {
    /// Resume an interrupted acquisition in acceptance order. A committed
    /// forward/reverse pair is its own durable progress record. On restart,
    /// reacquire the host's authenticated history and call resume_owner again.
    pub(crate) fn repair_originals(&self, error: &io::Error, limit: u64) -> io::Result<WriteBatch> {
        let page = error.get_ref().and_then(|cause| cause.downcast_ref::<Missing>()).ok_or_else(invalid)?;
        if error.kind() != io::ErrorKind::WouldBlock
            || !Weak::ptr_eq(&page.database, &self.db.open_lifetime())
            || page.sequence != self.db.latest_sequence_number()
            || self.tip()? != Some(page.head)
            || self.layout()? != page.layout
            || !page.gaps.any()
            || page.copies.check(self)? != page.gaps
        {
            return Err(changed());
        }
        let mut batch = WriteBatch::default();
        page.copies.stage(&mut batch, page.gaps)?;
        if batch.size_in_bytes() as u64 > limit {
            return Err(io::Error::new(io::ErrorKind::StorageFull, "isolated original exceeds reserved repair bytes"));
        }
        if page.sequence != self.db.latest_sequence_number() {
            return Err(changed());
        }
        Ok(batch)
    }
}
