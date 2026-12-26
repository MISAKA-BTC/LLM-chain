//! Single selected-state writer, many speculative readers. The writer must
//! apply results in ledger order. Local scheduling never chooses a winner.
use super::{Book, Id};
use std::{io, sync::Arc};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prefix {
    pub genesis: Id,
    pub accepting_child: Id,
    pub handover_root: Id,
    pub base_edge: u64,
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    prefix: Prefix,
    data: Arc<Book>,
    revision: Arc<()>,
}

impl Snapshot {
    pub(crate) fn checked(self, prefix: Prefix, book: &Book) -> io::Result<Self> {
        if self.prefix != prefix || self.book() != book {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(self)
    }

    pub fn prefix(&self) -> Prefix {
        self.prefix
    }
    pub fn book(&self) -> &Book {
        &self.data
    }
}

/// Recreate from a verified prefix on import or rollback past the origin.
/// Recreating it invalidates outstanding work even for an equal book.
#[derive(Debug)]
pub struct Branch(Snapshot);

/// Strict reverse order. Retain only during the speculative writer scope.
/// Never includes signer journals, disclosure history or spending authority.
#[derive(Debug)]
pub struct Undo {
    before: Arc<Book>,
    after: Arc<Book>,
}

impl Branch {
    pub fn from_prefix(prefix: Prefix, prior: Book) -> io::Result<Self> {
        if [prefix.genesis, prefix.accepting_child, prefix.handover_root].contains(&[0; 64]) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(Self(Snapshot { prefix, data: Arc::new(prior), revision: Arc::new(()) }))
    }

    pub fn snapshot(&self) -> Snapshot {
        self.0.clone()
    }

    /// Only the checked projection can publish a new local book. Caller
    /// holds the selected-state writer guard across validation and swap.
    pub(in super::super) fn install(&mut self, read: &Snapshot, next: Book) -> io::Result<Undo> {
        if !Arc::ptr_eq(&read.revision, &self.0.revision) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let after = Arc::new(next);
        let before = std::mem::replace(&mut self.0.data, after.clone());
        self.0.revision = Arc::new(());
        Ok(Undo { before, after })
    }

    pub fn rollback(&mut self, delta: &Undo) -> io::Result<()> {
        if !Arc::ptr_eq(&delta.after, &self.0.data) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        self.0.data = delta.before.clone();
        // Never restore an old writer token, even when contents match.
        self.0.revision = Arc::new(());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::Slot;

    fn branch() -> Branch {
        let prefix = Prefix { genesis: [1; 64], accepting_child: [2; 64], handover_root: [3; 64], base_edge: 900 };
        Branch::from_prefix(prefix, Book::new([1; 9]).unwrap()).unwrap()
    }

    fn proposal(read: &Snapshot, id: u8, edge: u64) -> Book {
        let mut b = read.book().clone();
        b.reserve([id; 64], &[Slot { start: edge, end: edge + 1, load: [1; 9] }], &[([9; 64], edge as u32)]).unwrap();
        b
    }

    #[test]
    fn first_writer_cannot_supply_its_own_ceiling_history_or_ordinal() {
        let mut branch = branch();
        let read = branch.snapshot();
        let prefix = read.prefix();
        let original = read.book().clone();
        let injected = proposal(&read, 6, 901);
        assert!(read.clone().checked(prefix, &injected).is_err());
        assert!(read.clone().checked(prefix, &Book::new([2; 9]).unwrap()).is_err());
        for changed in [
            Prefix { base_edge: 0, ..prefix },
            Prefix { genesis: [4; 64], ..prefix },
            Prefix { accepting_child: [5; 64], ..prefix },
            Prefix { handover_root: [6; 64], ..prefix },
        ] {
            assert!(read.clone().checked(changed, &original).is_err());
        }
        let verified = read.clone().checked(prefix, &original).unwrap();
        let undo = branch.install(&verified, injected.clone()).unwrap();
        branch.rollback(&undo).unwrap();
        let stale = read.checked(prefix, &original).unwrap();
        assert!(branch.install(&stale, injected).is_err());
    }

    #[test]
    fn racing_workers_cannot_overwrite_or_replay_after_rollback() {
        let mut state = branch();
        let (a, b) = (state.snapshot(), state.snapshot());
        let (first, second) = (proposal(&a, 10, 901), proposal(&b, 20, 901));
        let delta = state.install(&a, first.clone()).unwrap();
        assert_eq!(state.install(&b, second.clone()).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(state.snapshot().book(), &first);
        state.rollback(&delta).unwrap();
        assert_eq!(state.snapshot().book(), a.book());
        assert!(state.install(&b, second).is_err());
        assert!(state.rollback(&delta).is_err());
    }

    #[test]
    fn rollback_is_ordered_and_import_invalidates_even_an_equal_snapshot() {
        let mut state = branch();
        let before = state.snapshot();
        let a = state.install(&before, proposal(&before, 10, 901)).unwrap();
        let mid = state.snapshot();
        let b = state.install(&mid, proposal(&mid, 20, 902)).unwrap();
        assert!(state.rollback(&a).is_err());
        assert!(state.snapshot().book().contains([20; 64]));
        let mut restored = Branch::from_prefix(mid.prefix(), mid.book().clone()).unwrap();
        assert!(restored.install(&mid, proposal(&mid, 30, 903)).is_err());
        assert!(restored.rollback(&a).is_err());
        state.rollback(&b).unwrap();
        assert_eq!(state.snapshot().book(), mid.book());
        state.rollback(&a).unwrap();
        assert_eq!(state.snapshot().book(), before.book());
    }
}
