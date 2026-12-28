//! A cooperating holder uses the same enrolled POSIX book as the wallet
//! and CLI. The journal remains the only source of payment authority.
use super::{Hash64, Path, PathBuf, Point, io};
use crate::palw_tb1_holder::successor_exchange::{funding::bounded_packet, retain_once};
use misaka_input_reservations::{
    input_key,
    shared::{Membership, RequiredHold},
};
use std::collections::{BTreeMap, BTreeSet};

pub(in crate::palw_tb1_holder) struct Group {
    pub index: usize,
    pub record: Hash64,
    pub inputs: Vec<(Point, Hash64, Hash64)>,
}

fn uncertain() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "resident payer differs from its shared book or original reservation")
}

fn digest(bytes: &[u8]) -> Hash64 {
    Hash64::from_bytes(*blake2b_simd::blake2b(bytes).as_array())
}

struct Hold {
    grant: RequiredHold,
    actions: BTreeSet<Hash64>,
}

impl Group {
    // The original file digest binds even non-input fields, order and
    // contingent KEY budget. Only actual debits become outpoint holds.
    fn hold(&self, genesis: Hash64, policy: Hash64) -> io::Result<Hold> {
        if self.inputs.is_empty() || self.inputs.len() > 64 {
            return Err(uncertain());
        }
        let mut keys = Vec::new();
        let mut actions = BTreeSet::new();
        for &(point, action, _) in &self.inputs {
            keys.push(input_key(genesis, point)?);
            actions.insert(action);
        }
        for (offset, action) in actions.iter().enumerate() {
            let slot = u64::try_from(self.index.checked_add(offset).ok_or_else(uncertain)?).map_err(|_| uncertain())?;
            // An old copy of the same policy must not spend its budget a
            // second time on unrelated inputs or at a different offset.
            keys.push(digest(&borsh::to_vec(&(b"MISAKA/resident-slot/v1", genesis, policy, slot))?));
            keys.push(digest(&borsh::to_vec(&(b"MISAKA/resident-action/v1", genesis, policy, action))?));
        }
        keys.sort_unstable_by_key(|k| k.as_bytes());
        let owner = digest(&borsh::to_vec(&(b"MISAKA/resident-inputs/v1", genesis, policy, self.record, &keys))?);
        Ok(Hold { grant: RequiredHold { owner, keys }, actions })
    }
}

pub(super) struct Shared {
    pub(super) member: Membership,
    pin: PathBuf,
    genesis: Hash64,
    policy: Hash64,
    actions: BTreeMap<Hash64, usize>,
    groups: BTreeMap<usize, RequiredHold>,
}

impl Shared {
    pub(super) fn open(
        home: &Path,
        root: &Path,
        genesis: Hash64,
        policy: Hash64,
        restore: impl FnOnce() -> io::Result<Vec<Group>>,
    ) -> io::Result<Option<Self>> {
        let name = format!("resident-shared-inputs-v1-{policy}");
        let pin = root.join(&name);
        let previous = bounded_packet(&pin, 64)?;
        let Some(member) = Membership::open(home)? else {
            if previous.is_some() {
                return Err(uncertain());
            }
            return Ok(None);
        };
        let id = member.id();
        if previous.as_ref().is_some_and(|old| old.as_slice() != id.as_byte_slice()) {
            return Err(uncertain());
        }
        let mut me = Self { member, pin, genesis, policy, actions: BTreeMap::new(), groups: BTreeMap::new() };
        // Preserve physical group boundaries. Flattening old records would
        // change the grant ID at every restart. Only first enrollment can
        // mirror old records, and no worker is exposed during that pass.
        for group in restore()? {
            me.insert(&group, previous.is_some())?;
        }
        if previous.is_none() {
            retain_once(root, &name, id.as_byte_slice())?;
        }
        me.current()?;
        Ok(Some(me))
    }

    fn current(&self) -> io::Result<()> {
        if bounded_packet(&self.pin, 64)?.as_deref() != Some(self.member.id().as_byte_slice().as_slice()) {
            return Err(uncertain());
        }
        Ok(())
    }

    fn insert(&mut self, group: &Group, existing_only: bool) -> io::Result<()> {
        let Hold { grant, actions } = group.hold(self.genesis, self.policy)?;
        if let Some(old) = self.groups.get(&group.index) {
            if old.owner != grant.owner || old.keys != grant.keys {
                return Err(uncertain());
            }
            return self.member.hold(old, true);
        }
        if actions.iter().any(|a| self.actions.contains_key(a)) {
            return Err(uncertain());
        }
        self.member.hold(&grant, existing_only)?;
        for action in actions {
            self.actions.insert(action, group.index);
        }
        self.groups.insert(group.index, grant);
        Ok(())
    }

    pub(super) fn publish(&mut self, group: &Group) -> io::Result<()> {
        self.current()?;
        self.insert(group, false)?;
        self.current()
    }

    pub(super) fn verify(&self, action: Hash64) -> io::Result<()> {
        self.verify_once(action, &mut BTreeSet::new())
    }

    pub(super) fn verify_once(&self, action: Hash64, seen: &mut BTreeSet<usize>) -> io::Result<()> {
        let index = self.actions.get(&action).ok_or_else(uncertain)?;
        if seen.insert(*index) {
            self.current()?;
            self.member.hold(self.groups.get(index).ok_or_else(uncertain)?, true)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use misaka_input_reservations::{
        Mode, occupied, prepare,
        shared::{enroll, initialize},
    };
    use std::fs;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn group(index: usize, first: u32, count: u32) -> Group {
        Group {
            index,
            record: h(500 + u64::from(first)),
            inputs: (first..first + count).map(|n| (Point::new(h(20), n), h(u64::from(n) + 40), h(u64::from(n) + 140))).collect(),
        }
    }

    fn homes(dir: &Path) -> io::Result<[PathBuf; 3]> {
        let [a, b, book] = ["a", "b", "shared"].map(|n| dir.join(n));
        let id = initialize(&book, 2)?.book;
        assert!(!enroll(&a, &book, id, 0, |_| Ok(vec![]))?);
        assert!(Membership::open(&a).is_err());
        assert!(enroll(&b, &book, id, 1, |_| Ok(vec![]))?);
        Ok([a, b, book])
    }

    #[test]
    fn enrolled_payers_and_wallets_share_exact_inputs_and_atomic_budget_slots() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let [a, b, _] = homes(tmp.path())?;
        let left = tempfile::tempdir()?;
        let right = tempfile::tempdir()?;
        let mut x = Shared::open(&a, left.path(), h(1), h(2), || Ok(vec![]))?.unwrap();
        let mut y = Shared::open(&b, right.path(), h(1), h(2), || Ok(vec![]))?.unwrap();
        x.publish(&group(0, 1, 3))?;
        let key = |n| input_key(h(1), Point::new(h(20), n)).unwrap().as_bytes();
        for n in 1..=3 {
            assert!(occupied(&b, &key(n))?);
            assert!(prepare(&b, [33; 64], &[key(n)], Mode::Fresh).is_err());
        }
        // Even disjoint coins cannot reuse a slot in the original grant.
        assert!(y.publish(&group(2, 7, 2)).is_err());
        assert!(!occupied(&a, &key(7))?);
        prepare(&b, [34; 64], &[key(9)], Mode::Fresh)?.commit()?;
        assert!(x.publish(&group(3, 8, 2)).is_err());
        assert!(!occupied(&a, &key(8))?);
        y.publish(&group(3, 7, 2))?;
        y.verify(h(47))?;
        Ok(())
    }

    #[test]
    fn shared_restore_preserves_group_boundaries_and_rejects_lost_or_replaced_membership() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let [a, b, book] = homes(tmp.path())?;
        let root = tempfile::tempdir()?;
        let original = || Ok(vec![group(0, 1, 3), group(3, 4, 1)]);
        let open = |home: &Path| Shared::open(home, root.path(), h(1), h(2), original);
        drop(open(&a)?.unwrap());
        let live = open(&a)?.unwrap();
        live.verify(h(42))?;
        assert!(open(&b).is_err());
        assert!(open(&tmp.path().join("unjoined")).is_err());
        assert!(Shared::open(&a, root.path(), h(1), h(2), || Ok(vec![group(0, 1, 4)])).is_err());
        fs::rename(&book, tmp.path().join("offline"))?;
        assert!(live.verify(h(42)).is_err());
        initialize(&book, 2)?;
        assert!(live.verify(h(42)).is_err());
        assert!(open(&a).is_err());
        Ok(())
    }

    #[test]
    fn shared_commit_before_payer_append_only_resumes_the_exact_group() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let [a, _, _] = homes(tmp.path())?;
        let root = tempfile::tempdir()?;
        let open = || Shared::open(&a, root.path(), h(1), h(2), || Ok(vec![])).map(Option::unwrap);
        open()?.publish(&group(0, 1, 3))?;
        let mut retry = open()?;
        let mut changed = group(0, 1, 3);
        changed.record = h(401);
        assert!(retry.publish(&changed).is_err());
        retry.publish(&group(0, 1, 3))?;
        retry.verify(h(43))?;
        Ok(())
    }
}
