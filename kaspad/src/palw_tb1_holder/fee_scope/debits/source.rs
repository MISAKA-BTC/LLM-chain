//! The owner binds a continuation input before the final payload exists.
//! A private image plus an input-only hold closes that interval. Once
//! committed, neither the source nor its eventual debit is ever released.
use super::{Debits, Group, Hash64, Path, Point, io};
use crate::palw_tb1_holder::successor_exchange::{funding::bounded_packet, retain_once};
use misaka_input_reservations::shared::{Membership, RequiredHold};
use std::fs::File;

type Source = (Hash64, Point, u64);

fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "SigningStateUncertain: missing or changed continuation input hold")
}
fn image(policy: Hash64, index: usize) -> String {
    format!("resident-source-held-v1-{policy}-{index}")
}
fn name(policy: Hash64, index: usize) -> String {
    format!("tb1-source-v1-{policy}-{index}")
}

pub(super) fn read(root: &Path, policy: Hash64, index: usize) -> io::Result<Option<Source>> {
    let Some(raw) = bounded_packet(&root.join(image(policy, index)), 256)? else { return Ok(None) };
    if bounded_packet(&root.join(name(policy, index)), 256)?.as_ref() != Some(&raw) {
        return Err(bad());
    }
    Ok(Some(borsh::from_slice(&raw)?))
}

pub(super) fn recover(member: &Membership, root: &Path, genesis: Hash64, policy: Hash64, index: usize) -> io::Result<Option<Source>> {
    let path = root.join(image(policy, index));
    let prior = bounded_packet(&root.join(name(policy, index)), 256)?;
    let Some(raw) = bounded_packet(&path, 256)? else {
        if prior.is_some() || member.resident_busy(Membership::source_slot(genesis, policy, index)?)? {
            return Err(bad());
        }
        return Ok(None);
    };
    let pin = borsh::from_slice(&raw)?;
    let grant = Membership::source_hold(genesis, policy, index, pin)?;
    if let Some(bytes) = prior {
        if bytes != raw {
            return Err(bad());
        }
    } else {
        let same = || {
            if bounded_packet(&path, 256)?.as_ref() != Some(&raw) {
                return Err(bad());
            }
            Ok(())
        };
        if !member.commit_resident(&grant, true, same)? {
            same()?;
            std::fs::remove_file(path)?;
            File::open(root)?.sync_all()?;
            return Ok(None);
        }
        retain_once(root, &name(policy, index), &raw)?;
    }
    member.hold(&grant, true)?;
    File::open(root)?.sync_all()?;
    Ok(Some(pin))
}

pub(super) fn split(
    member: &Membership,
    root: &Path,
    genesis: Hash64,
    policy: Hash64,
    group: &Group,
    grant: &mut RequiredHold,
) -> io::Result<Option<RequiredHold>> {
    let Some(pin) = read(root, policy, group.index)? else { return Ok(None) };
    let [(point, action, _)] = group.inputs.as_slice() else { return Err(bad()) };
    if (*action, *point) != (pin.0, pin.1) {
        return Err(bad());
    }
    let source = Membership::source_hold(genesis, policy, group.index, pin)?;
    member.hold(&source, true)?;
    Membership::after_source(grant, genesis, pin.1)?;
    Ok(Some(source))
}

impl Debits {
    pub(in crate::palw_tb1_holder) fn pin_source(&self, policy: Hash64, index: usize, pin: Source) -> io::Result<()> {
        self.check_mode()?;
        let root = &self.root.path;
        let raw = borsh::to_vec(&pin)?;
        if let Some(home) = &self.standalone_home {
            if self.standalone_policy != Some(policy) {
                return Err(bad());
            }
            let _guard = misaka_input_reservations::shared::resident_guard(home, root)?;
            let mut book = misaka_input_reservations::jobs::Ledger::open(home, self.genesis)?;
            let group = Membership::source_hold(self.genesis, policy, index, pin)?;
            // The tuple is the existing pending_pin recovery image. A stop
            // on either side of ledger publication re-enters this exact call.
            book.pin_source_with(group.owner, pin.1, pin.0, || {
                self.root.verify()?;
                retain_once(root, &name(policy, index), &raw)?;
                self.root.verify()
            })?;
            return self.root.verify();
        }
        let shared = self.shared.as_ref().ok_or_else(bad)?;
        shared.current()?;
        if shared.policy != policy || shared.next() != index {
            return Err(bad());
        }
        if let Some(existing) = recover(&shared.member, root, self.genesis, policy, index)? {
            return if existing == pin { Ok(()) } else { Err(bad()) };
        }
        let grant = Membership::source_hold(self.genesis, policy, index, pin)?;
        if !shared.member.commit_resident(&grant, false, || retain_once(root, &image(policy, index), &raw))? {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        retain_once(root, &name(policy, index), &raw)?;
        shared.member.hold(&grant, true)?;
        shared.current()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use misaka_input_reservations::jobs::{Ledger, busy};

    #[test]
    fn standalone_source_reopens_the_original_tuple_on_both_sides_of_publication() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let home = super::super::reservation_home(root)?;
        let h = Hash64::from_u64_word;
        let (genesis, policy) = (h(1), h(2));
        let pin = (h(3), Point::new(h(4), 5), 70u64);
        let group = Membership::source_hold(genesis, policy, 0, pin)?;
        let file = name(policy, 0);
        let mount = || {
            let mut payer = Debits::new(genesis, root)?;
            payer.connect(policy, || Ok(Vec::new()))?;
            Ok::<_, io::Error>(payer)
        };
        let payer = mount()?;
        let mut book = Ledger::open(&home, genesis)?;
        let stopped = book.pin_source_with(group.owner, pin.1, pin.0, || {
            retain_once(root, &file, &borsh::to_vec(&pin)?)?;
            Err(io::ErrorKind::Interrupted.into())
        });
        assert_eq!(stopped.unwrap_err().kind(), io::ErrorKind::Interrupted);
        drop(book);
        drop(payer);
        for _ in 0..2 {
            let payer = mount()?;
            let raw = bounded_packet(&root.join(&file), 256)?.ok_or_else(bad)?;
            let pending: Source = borsh::from_slice(&raw)?;
            assert_eq!(pending, pin);
            payer.pin_source(policy, 0, pending)?;
            assert!(!busy(&home, genesis, pin.1, pin.0)?);
            assert!(busy(&home, genesis, pin.1, h(6))?);
            assert!(payer.pin_source(policy, 0, (h(6), Point::new(h(4), 6), 70)).is_err());
            assert!(!busy(&home, genesis, Point::new(h(4), 6), h(7))?);
        }
        Ok(())
    }
}
