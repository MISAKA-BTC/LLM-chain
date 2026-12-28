//! Minimal payments use the same prepare/commit protocol as ordinary fees.
//! Their service recipient and change remain bound by the original envelope.
use super::*;
use crate::palw_tb1_holder::{
    fee_scope::{Append, Attachments, Group, Image},
    successor_exchange::retain_once,
};
use std::{
    fs::{File, OpenOptions},
    os::unix::fs::OpenOptionsExt,
};
const ROW: &str = "minimal-payment-reservation-";
const SEAL: &str = "minimal-payment-commit-v1-";

pub(super) fn writer(root: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(root.join(".minimal-payment-writer-v1"))?;
    if !file.metadata()?.is_file() {
        return Err(bad());
    }
    misaka_palw_remote::monetary_material::try_exclusive_lease(&file)?;
    Ok(file)
}
fn bad() -> io::Error {
    invalid("SigningStateUncertain: minimal service reservation or seal changed")
}

pub(super) fn slots(root: &Path, scope: Option<(Hash64, usize)>) -> io::Result<usize> {
    let mut paths = BTreeMap::new();
    for entry in std::fs::read_dir(root)? {
        let name = entry?.file_name();
        let name = name.as_encoded_bytes();
        let Some(prefix) = [ROW, SEAL].into_iter().find(|tag| name.starts_with(tag.as_bytes())) else { continue };
        let (id, limit) = scope.ok_or_else(bad)?;
        let key = std::str::from_utf8(name).map_err(|_| bad())?;
        let i = key.strip_prefix(&format!("{prefix}{id}-")).and_then(|s| s.parse::<usize>().ok()).ok_or_else(bad)?;
        if i >= limit || key != format!("{prefix}{id}-{i}") {
            return Err(bad());
        }
        let live = paths.entry(i).or_insert(false);
        *live |= prefix == ROW;
    }
    if paths.keys().copied().ne(0..paths.len()) || paths.values().any(|present| !*present) {
        return Err(bad());
    }
    Ok(paths.len())
}
pub(super) fn seal(root: &Path, id: Hash64, index: usize, raw: &[u8]) -> io::Result<()> {
    let name = format!("{SEAL}{id}-{index}");
    if let Some(existing) = bounded_packet(&root.join(&name), 64)? {
        if existing != hash(raw).as_byte_slice() {
            return Err(bad());
        }
        return Ok(());
    }
    retain_once(root, &name, hash(raw).as_byte_slice())
}

pub(super) fn restore(root: &Path, policy: &mut Policy, groups: &mut Vec<Group>) -> io::Result<Option<Append>> {
    let (genesis, id, limit) = (policy.terms.genesis, policy.id, policy.terms.maximum_actions as usize);
    Image::resume(
        root,
        genesis,
        id,
        |image| {
            let index = usize::try_from(image.index).map_err(|_| bad())?;
            if index >= limit || image.attachments != Attachments::Minimal || image.bytes.len() > 2048 {
                return Err(bad());
            }
            let row: Record = borsh::from_slice(&image.bytes)?;
            let prior = bounded_packet(&root.join(format!("{ROW}{id}-{index}")), 2048)?;
            let pin = bounded_packet(&root.join(format!("{SEAL}{id}-{index}")), 64)?;
            if prior.as_ref().is_some_and(|raw| raw != &image.bytes)
                || pin.is_some_and(|v| prior.is_none() || v != hash(&image.bytes).as_byte_slice())
            {
                return Err(bad());
            }
            Ok(Group { index, record: hash(&image.bytes), inputs: vec![(row.input, row.action, row.binding)] })
        },
        |image| {
            let index = image.index as usize;
            let row: Record = borsh::from_slice(&image.bytes)?;
            let prior = bounded_packet(&root.join(format!("{ROW}{id}-{index}")), 2048)?;
            let group = || Group { index, record: hash(&image.bytes), inputs: vec![(row.input, row.action, row.binding)] };
            if prior.is_none() {
                if index != groups.len() || policy.action(row.offer, row.allocation) != row.action {
                    return Err(bad());
                }
                policy.check_new(&row)?;
                groups.push(group());
                policy.add(row.clone());
            } else if index + 1 != groups.len() || policy.rows.get(&row.action) != Some(&row) {
                return Err(bad());
            }
            retain_once(root, &format!("{ROW}{id}-{}", image.index), &image.bytes)?;
            seal(root, id, image.index as usize, &image.bytes)
        },
    )
}
impl Policy {
    pub(in crate::palw_tb1_holder) fn verify_row(&self, root: &Path, action: Hash64) -> io::Result<()> {
        let raw = bounded_packet(&root.join("autonomous-minimal-review-payments-v2.json"), 1 << 20)?.ok_or_else(bad)?;
        if hash(&raw) != self.authority {
            return Err(bad());
        }
        let row = self.rows.get(&action).ok_or_else(bad)?;
        let i = self.indices.get(&action).ok_or_else(bad)?;
        let bytes = borsh::to_vec(row)?;
        if bounded_packet(&root.join(format!("{ROW}{}-{i}", self.id)), 2048)?.as_ref() != Some(&bytes)
            || bounded_packet(&root.join(format!("{SEAL}{}-{i}", self.id)), 64)?.as_deref() != Some(hash(&bytes).as_byte_slice())
        {
            return Err(bad());
        }
        self.debits.verify(action)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn minimal_budget_rejects_truncation_gaps_aliases_and_a_missing_policy() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let id = Hash64::from_u64_word(3);
        let count = || slots(root, Some((id, 3)));
        seal(root, id, 0, b"a")?;
        assert!(count().is_err());
        retain_once(root, &format!("{ROW}{id}-0"), b"a")?;
        assert_eq!(count()?, 1);
        assert!(slots(root, None).is_err());
        assert!(seal(root, id, 0, b"b").is_err());
        for alias in ["00", "1a", "2", "3"] {
            let name = format!("{ROW}{id}-{alias}");
            retain_once(root, &name, b"a")?;
            assert!(count().is_err());
            std::fs::remove_file(root.join(name))?;
        }
        Ok(())
    }
}
