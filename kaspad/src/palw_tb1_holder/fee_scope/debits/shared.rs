//! A cooperating holder uses the same enrolled POSIX book as the wallet
//! and CLI. The journal remains the only source of payment authority.
use super::{Hash64, Path, PathBuf, Point, io};
use crate::palw_tb1_holder::successor_exchange::funding::bounded_packet;
use misaka_input_reservations::shared::{Membership, RequiredHold, resident_hold};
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

pub(super) struct Hold {
    pub(super) grant: RequiredHold,
    actions: BTreeSet<Hash64>,
}

impl Group {
    pub(super) fn job_inputs(&self) -> Vec<(Point, Hash64)> {
        self.inputs.iter().map(|&(point, action, _)| (point, action)).collect()
    }

    // The original file digest binds even non-input fields, order and
    // contingent KEY budget. Only actual debits become outpoint holds.
    pub(super) fn hold(&self, genesis: Hash64, policy: Hash64) -> io::Result<Hold> {
        let grant = resident_hold(genesis, policy, self.index, self.record, &self.inputs)?;
        let actions = self.inputs.iter().map(|(_, action, _)| *action).collect();
        Ok(Hold { grant, actions })
    }
}

pub(super) struct Shared {
    pub(super) member: Membership,
    pub(super) home: PathBuf,
    pin: PathBuf,
    genesis: Hash64,
    pub(super) policy: Hash64,
    actions: BTreeMap<Hash64, usize>,
    groups: BTreeMap<usize, (RequiredHold, Option<RequiredHold>)>,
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
        if previous.as_deref() != Some(member.id().as_byte_slice()) {
            return Err(uncertain());
        }
        let groups = restore()?;
        let mut grants = Vec::new();
        for group in &groups {
            let mut grant = group.hold(genesis, policy)?.grant;
            if let Some(source) = super::source::split(&member, root, genesis, policy, group, &mut grant)? {
                grants.push(source);
            }
            grants.push(grant);
        }
        member.check_resident(root, genesis, policy, &grants)?;
        let mut me = Self { member, home: home.to_owned(), pin, genesis, policy, actions: BTreeMap::new(), groups: BTreeMap::new() };
        let mut next = 0;
        for group in groups {
            if group.index != next {
                return Err(uncertain());
            }
            me.insert(&group, None)?;
            next = me.actions.len();
        }
        // Missing tail (even with both local files gone) cannot reopen a
        // budget slot. The original policy belongs to exactly one member.
        let slot = u64::try_from(next).map_err(|_| uncertain())?;
        let key = digest(&borsh::to_vec(&(b"MISAKA/resident-slot/v1", genesis, policy, slot))?);
        if me.member.resident_busy(key)? {
            return Err(uncertain());
        }
        super::source::recover(&me.member, root, genesis, policy, next)?;
        me.current()?;
        Ok(Some(me))
    }

    pub(super) fn next(&self) -> usize {
        self.actions.len()
    }

    pub(super) fn current(&self) -> io::Result<()> {
        if bounded_packet(&self.pin, 64)?.as_deref() != Some(self.member.id().as_byte_slice().as_slice()) {
            return Err(uncertain());
        }
        self.member.check_resident_target(self.pin.parent().ok_or_else(uncertain)?, self.genesis, self.policy)
    }

    fn insert(&mut self, group: &Group, append: Option<&super::Append>) -> io::Result<()> {
        let Hold { mut grant, actions } = group.hold(self.genesis, self.policy)?;
        let source = super::source::split(
            &self.member,
            self.pin.parent().ok_or_else(uncertain)?,
            self.genesis,
            self.policy,
            group,
            &mut grant,
        )?;
        if self.groups.contains_key(&group.index) {
            return Err(uncertain());
        }
        if actions.iter().any(|a| self.actions.contains_key(a)) {
            return Err(uncertain());
        }
        if group.index != self.actions.len() {
            return Err(uncertain());
        }
        if let Some(append) = append {
            if !self.member.commit_resident_for(&grant, false, self.genesis, self.policy, &group.inputs, || append.stage())? {
                return Err(io::Error::new(io::ErrorKind::WouldBlock, "another payer holds a member or budget"));
            }
        } else {
            self.member.hold(&grant, true)?;
        }
        for action in actions {
            self.actions.insert(action, group.index);
        }
        self.groups.insert(group.index, (grant, source));
        Ok(())
    }

    pub(super) fn publish(&mut self, group: &Group, append: &super::Append) -> io::Result<()> {
        self.current()?;
        self.insert(group, Some(append))?;
        self.current()
    }

    pub(super) fn verify(&self, action: Hash64) -> io::Result<()> {
        self.verify_once(action, &mut BTreeSet::new())
    }

    pub(super) fn verify_once(&self, action: Hash64, seen: &mut BTreeSet<usize>) -> io::Result<()> {
        let index = self.actions.get(&action).ok_or_else(uncertain)?;
        if seen.insert(*index) {
            self.current()?;
            let (grant, source) = self.groups.get(index).ok_or_else(uncertain)?;
            if let Some(source) = source {
                let pin = super::source::read(self.pin.parent().ok_or_else(uncertain)?, self.policy, *index)?.ok_or_else(uncertain)?;
                let check = Membership::source_hold(self.genesis, self.policy, *index, pin)?;
                if check.owner != source.owner || check.keys != source.keys {
                    return Err(uncertain());
                }
                self.member.hold(source, true)?;
            }
            self.member.hold(grant, true)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Append, Attachments, Debits, Image};
    use super::*;
    use misaka_input_reservations::{
        Mode, input_key, occupied, prepare,
        shared::{ResidentInventory, enroll_with_residents, initialize},
    };
    use std::fs;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn group(index: usize, first: u32, count: u32) -> Group {
        Group {
            index,
            record: digest(&first.to_le_bytes()),
            inputs: (first..first + count).map(|n| (Point::new(h(20), n), h(u64::from(n) + 40), h(u64::from(n) + 140))).collect(),
        }
    }
    fn enroll(dir: &Path, initial: &[Group]) -> io::Result<[PathBuf; 5]> {
        let [a, b, book, left, right] = ["a", "b", "shared", "left", "right"].map(|s| dir.join(s));
        let id = initialize(&book, 2)?.book;
        for (slot, home, root, policy, groups) in [(0, &a, &left, h(2), initial), (1, &b, &right, h(3), &[][..])] {
            fs::create_dir(root)?;
            let ready = enroll_with_residents(
                home,
                &book,
                id,
                slot,
                &[],
                &[],
                |_| Ok(vec![]),
                |_, _| Ok(vec![]),
                std::slice::from_ref(root),
                |_| {
                    Ok(vec![ResidentInventory {
                        root: root.clone(),
                        genesis: h(1),
                        policy,
                        groups: groups.iter().map(|g| g.hold(h(1), policy).map(|h| h.grant)).collect::<io::Result<_>>()?,
                    }])
                },
            )?;
            assert_eq!(ready, slot == 1);
            if !ready {
                assert!(Membership::open(home).is_err());
            }
        }
        Ok([a, b, book, left, right])
    }
    fn mount(home: &Path, root: &Path, policy: Hash64) -> io::Result<Debits> {
        let mut d = Debits::new(h(1), root)?;
        d.shared = Shared::open(home, root, h(1), policy, || Ok(vec![]))?;
        Ok(d)
    }
    fn reserve(d: &mut Debits, index: usize, first: u32, count: u32) -> io::Result<Append> {
        d.book_group(group(index, first, count), &first.to_le_bytes(), Attachments::Minimal)
    }
    #[test]
    fn enrolled_payers_and_wallets_share_exact_inputs_and_atomic_budget_slots() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let [a, b, _, left, right] = enroll(tmp.path(), &[])?;
        let mut x = mount(&a, &left, h(2))?;
        let mut y = mount(&b, &right, h(3))?;
        reserve(&mut x, 0, 1, 3)?.finish()?;
        let key = |n| input_key(h(1), Point::new(h(20), n)).unwrap().as_bytes();
        for n in 1..=3 {
            assert!(occupied(&b, &key(n))?);
            assert!(prepare(&b, [33; 64], &[key(n)], Mode::Fresh).is_err());
        }
        drop(x);
        assert!(reserve(&mut y, 0, 3, 2).is_err());
        assert!(!occupied(&a, &key(4))?);
        prepare(&b, [34; 64], &[key(9)], Mode::Fresh)?.commit()?;
        assert!(reserve(&mut y, 0, 8, 2).is_err());
        assert!(!occupied(&a, &key(8))?);
        reserve(&mut y, 0, 7, 2)?.finish()?;
        y.verify(h(47))?;
        assert!(mount(&a, &left, h(2)).is_err()); // missing new local tail
        Ok(())
    }
    #[test]
    fn shared_restore_preserves_group_boundaries_and_rejects_lost_or_replaced_membership() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let original = || Ok(vec![group(0, 1, 3), group(3, 4, 1)]);
        let [a, b, book, root, _] = enroll(tmp.path(), &original()?)?;
        let open = |home: &Path| Shared::open(home, &root, h(1), h(2), original);
        let live = open(&a)?.unwrap();
        live.verify(h(42))?;
        assert!(open(&b).is_err());
        assert!(open(&tmp.path().join("unjoined")).is_err());
        assert!(Shared::open(&a, &root, h(1), h(2), || Ok(vec![group(0, 1, 4)])).is_err());
        fs::rename(&book, tmp.path().join("offline"))?;
        assert!(live.verify(h(42)).is_err());
        initialize(&book, 2)?;
        assert!(live.verify(h(42)).is_err());
        assert!(open(&a).is_err());
        Ok(())
    }

    #[test]
    fn standalone_pin_before_local_append_resumes_only_its_exact_image() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let mut first = Debits::new(h(1), root)?;
        first.connect(h(2), || Ok(vec![]))?;
        drop(reserve(&mut first, 0, 1, 3)?);
        drop(first);
        let recover = |point| Image::resume(root, h(1), h(2), |_| Ok(group(0, point, 3)), |image| {
            assert_eq!(image.bytes, 1u32.to_le_bytes());
            Ok(())
        });
        assert!(recover(2).is_err());
        recover(1)?.unwrap().finish()?;
        assert!(recover(1)?.is_none());
        let mut restored = Debits::new(h(1), root)?;
        restored.connect(h(2), || Ok(vec![group(0, 1, 3)]))?;
        assert!(reserve(&mut restored, 1, 2, 3).is_err());
        Ok(())
    }

    #[test]
    fn shared_commit_before_payer_append_only_resumes_the_exact_group() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let [a, _, _, root, _] = enroll(tmp.path(), &[])?;
        let mut first = mount(&a, &root, h(2))?;
        drop(reserve(&mut first, 0, 1, 3)?);
        drop(first);
        let recover = |point, stop| {
            Image::resume_at(
                &a,
                &root,
                h(1),
                h(2),
                |_| Ok(group(0, point, 3)),
                |image| {
                    assert_eq!(image.bytes, 1u32.to_le_bytes());
                    if stop {
                        return Err(io::Error::other("interrupted local append"));
                    }
                    Ok(())
                },
            )
        };
        assert!(recover(2, false).is_err());
        assert!(recover(1, true).is_err());
        let ack = recover(1, false)?.unwrap();
        assert!(recover(1, true).is_err());
        ack.finish()?;
        assert!(recover(1, true)?.is_none());
        let restored = Shared::open(&a, &root, h(1), h(2), || Ok(vec![group(0, 1, 3)]))?.unwrap();
        restored.verify(h(43))
    }

    #[test]
    fn interrupted_owner_input_excludes_another_member_until_exact_debit() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let [a, b, _, root, other] = enroll(tmp.path(), &[])?;
        let owner = mount(&a, &root, h(2))?;
        let point = Point::new(h(20), 1);
        let pin = (h(41), point, 71);
        let raw = borsh::to_vec(&pin)?;
        let grant = Membership::source_hold(h(1), h(2), 0, pin)?;
        let book = owner.shared.as_ref().unwrap();
        assert!(
            book.member
                .commit_resident(&grant, false, || { fs::write(root.join(format!("resident-source-held-v1-{}-0", h(2))), &raw) })?
        );
        drop(owner);
        let mut second = mount(&b, &other, h(3))?;
        assert!(reserve(&mut second, 0, 1, 1).is_err());
        reserve(&mut second, 0, 2, 1)?.finish()?;
        let mut owner = mount(&a, &root, h(2))?;
        owner.pin_source(h(2), 0, pin)?;
        assert!(owner.pin_source(h(2), 0, (h(41), point, 72)).is_err());
        assert!(!owner.busy(point, h(41)));
        assert!(owner.busy(point, h(45)));
        reserve(&mut owner, 0, 1, 1)?.finish()?;
        drop(owner);
        let restored = Shared::open(&a, &root, h(1), h(2), || Ok(vec![group(0, 1, 1)]))?.unwrap();
        restored.verify(h(41))?;
        fs::remove_file(root.join(format!("tb1-source-v1-{}-0", h(2))))?;
        assert!(restored.verify(h(41)).is_err());
        Ok(())
    }
}
