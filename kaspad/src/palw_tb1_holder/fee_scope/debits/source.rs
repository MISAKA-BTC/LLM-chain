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
            let _guard = misaka_input_reservations::shared::resident_guard(home, root)?;
            return retain_once(root, &name(policy, index), &raw);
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
