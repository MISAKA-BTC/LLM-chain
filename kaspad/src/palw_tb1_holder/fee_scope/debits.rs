//! Ordinary input grants may overlap. Actual debits from mounted payer
//! journals may not. The selected consensus fold still arbitrates other nodes.
use super::{Hash64, HashMap, LazyLock, Mutex, Point, io};
use std::{os::unix::fs::MetadataExt, path::Path};

#[derive(Clone, Copy, Eq, PartialEq)]
struct Owner {
    directory: (u64, u64),
    action: Hash64,
    binding: Hash64,
}

type Table = HashMap<(Hash64, Point), (Owner, usize)>;
static ACTIVE: LazyLock<Mutex<Table>> = LazyLock::new(Default::default);

pub(in crate::palw_tb1_holder) struct Debits {
    genesis: Hash64,
    directory: (u64, u64),
    held: HashMap<Point, Owner>,
}

impl Debits {
    pub(in crate::palw_tb1_holder) fn new(genesis: Hash64, root: &Path) -> io::Result<Self> {
        let meta = std::fs::metadata(root)?;
        if !meta.is_dir() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(Self { genesis, directory: (meta.dev(), meta.ino()), held: HashMap::new() })
    }

    pub(in crate::palw_tb1_holder) fn busy(&self, point: Point, action: Hash64) -> bool {
        self.probe(action)(point)
    }

    pub(in crate::palw_tb1_holder) fn probe(&self, action: Hash64) -> impl Fn(Point) -> bool + use<> {
        let (genesis, directory) = (self.genesis, self.directory);
        move |point| {
            ACTIVE.lock().map_or(true, |table| {
                table.get(&(genesis, point)).is_some_and(|(owner, _)| owner.directory != directory || owner.action != action)
            })
        }
    }

    // Keep even a failed journal write pinned until reload. No I/O while
    // holding the table lock. Reopening the exact journal is reference counted.
    pub(in crate::palw_tb1_holder) fn book(&mut self, inputs: impl IntoIterator<Item = (Point, Hash64, Hash64)>) -> io::Result<()> {
        let mut fresh = HashMap::new();
        for (point, action, binding) in inputs {
            let owner = Owner { directory: self.directory, action, binding };
            if self.held.get(&point) == Some(&owner) {
                continue;
            }
            if self.held.contains_key(&point) || fresh.insert(point, owner).is_some() {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "resident debit repeats or changes an input"));
            }
        }
        self.held.try_reserve(fresh.len()).map_err(io::Error::other)?;
        let mut table = ACTIVE.lock().map_err(|_| io::Error::other("resident debit index poisoned"))?;
        for (&point, owner) in &fresh {
            if table.get(&(self.genesis, point)).is_some_and(|(old, refs)| old != owner || *refs == usize::MAX) {
                return Err(io::Error::new(io::ErrorKind::WouldBlock, "resident input held by another payment"));
            }
        }
        table.try_reserve(fresh.len()).map_err(io::Error::other)?;
        for (point, owner) in fresh {
            table.entry((self.genesis, point)).or_insert((owner, 0)).1 += 1;
            self.held.insert(point, owner);
        }
        Ok(())
    }
}

impl Drop for Debits {
    fn drop(&mut self) {
        let Ok(mut table) = ACTIVE.lock() else { return };
        for point in self.held.keys() {
            let key = (self.genesis, *point);
            if let Some((_, refs)) = table.get_mut(&key) {
                *refs -= 1;
                if *refs == 0 {
                    table.remove(&key);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_journals_contend_as_whole_groups_and_reopen_only_exact_debits() {
        let h = Hash64::from_u64_word;
        let point = |i| Point::new(h(551), i);
        let row = |i| (point(i), h(10), h(11));
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let mut first = Debits::new(h(552), a.path()).unwrap();
        let mut second = Debits::new(h(552), b.path()).unwrap();
        let mut reopened = Debits::new(h(552), a.path()).unwrap();
        first.book([row(0), row(1)]).unwrap();
        assert_eq!(second.book([row(2), row(1)]).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(!first.busy(point(2), h(19)));
        assert!(reopened.book([(point(1), h(10), h(12))]).is_err());
        reopened.book([row(0), row(1)]).unwrap();
        drop(first);
        assert!(second.busy(point(1), h(10)));
        second.book([row(2)]).unwrap();
        drop(reopened);
        second.book([row(1)]).unwrap();
    }
}
