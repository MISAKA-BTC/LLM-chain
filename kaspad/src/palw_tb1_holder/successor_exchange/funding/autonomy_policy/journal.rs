//! Short, non-blocking writer lease shared by single and grouped reservations.
//! The service lease still covers signing. No lease here spans a network read.
use super::{Hash64, MAX_POLICY_BYTES, MAX_RESERVATION_BYTES, Reservation, bounded_packet, digest, invalid};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{File, OpenOptions},
    io,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

pub(super) const POLICY: &str = "autonomous-operation-policy-v1.json";
const LOCK: &str = ".autonomous-reservations.lock";
const RECEIPT: &str = "autonomous-commit-v1-";
const ROW: &str = "autonomous-reservation-";

fn uncertain() -> io::Error {
    invalid("SigningStateUncertain: funding journal or signed authority changed")
}

fn identity(file: &File) -> io::Result<(u64, u64)> {
    let meta = file.metadata()?;
    Ok((meta.dev(), meta.ino()))
}

fn writer(root: &Path, create: bool) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(create)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(root.join(LOCK))?;
    if !file.metadata()?.is_file() {
        return Err(uncertain());
    }
    Ok(file)
}

#[derive(Default)]
pub(super) struct Journal {
    root: (u64, u64),
    lock: (u64, u64),
    authority: Hash64,
    canonical: Hash64,
    // An old single row and a multi-member snapshot have different physical
    // layouts. Retain the actual file identity for every action in either.
    pub(super) key_pool: super::key_pool::Pool,
    // Reconstructed from the actual approved roots and journal at open.
    pub(super) debits: Option<crate::palw_tb1_holder::fee_scope::Debits>,
    pub(super) live_inputs: Option<crate::palw_tb1_holder::fee_scope::Lease>,
    // Index of the originating JOIN, not the future payment's index.
    pub(super) key_holds: BTreeMap<Hash64, (usize, Reservation)>,
    // A committed Job may have owner signatures but no funded carrier yet.
    pub(super) job_holds: BTreeMap<Hash64, Reservation>,
    indices: BTreeMap<Hash64, usize>,
    files: BTreeMap<usize, Hash64>,
}

impl Journal {
    pub(super) fn check_absent(root: &Path) -> io::Result<()> {
        for item in std::fs::read_dir(root)? {
            if item?.file_name().to_str().is_some_and(|name| name.starts_with(RECEIPT) || name.starts_with(ROW)) {
                return Err(uncertain());
            }
        }
        Ok(())
    }

    pub(super) fn new(root: &Path, raw: &[u8], canonical: &[u8]) -> io::Result<Self> {
        Ok(Self {
            root: identity(&File::open(root)?)?,
            lock: identity(&writer(root, true)?)?,
            authority: digest(raw),
            canonical: digest(canonical),
            ..Self::default()
        })
    }

    pub(super) fn acquire(&self, root: &Path) -> io::Result<File> {
        if identity(&File::open(root)?)? != self.root {
            return Err(uncertain());
        }
        let file = writer(root, false)?;
        misaka_palw_remote::monetary_material::try_exclusive_lease(&file)?;
        if identity(&file)? != self.lock
            || bounded_packet(&root.join(POLICY), MAX_POLICY_BYTES)?.as_deref().map(digest) != Some(self.authority)
        {
            return Err(uncertain());
        }
        Ok(file)
    }

    pub(super) fn remember(&mut self, index: usize, bytes: &[u8], rows: &[Reservation]) {
        self.files.insert(index, digest(bytes));
        for row in rows {
            self.indices.insert(row.action, index);
        }
    }

    // New receipts are durable before a reservation can authorize signing.
    // A crash before the receipt leaves the full append chargeable, just like
    // a legacy row. A receipt without its exact row cannot restore capacity.
    pub(super) fn entries(
        root: &Path,
        id: Hash64,
        limit: usize,
    ) -> io::Result<impl Iterator<Item = io::Result<(usize, Vec<u8>)>> + '_> {
        let rows = format!("{ROW}{id}-");
        let receipts = format!("{RECEIPT}{id}-");
        let mut slots = BTreeMap::<usize, (bool, bool)>::new();
        for item in std::fs::read_dir(root)? {
            let name = item?.file_name();
            let Some(name) = name.to_str() else { continue };
            let receipt = name.starts_with(RECEIPT);
            if !receipt && !name.starts_with(ROW) {
                continue;
            }
            // Different mandates use separate journals. Do not reopen an
            // existing input under a newly reset action counter.
            let prefix = if receipt { &receipts } else { &rows };
            let index = name.strip_prefix(prefix.as_str()).and_then(|n| n.parse::<usize>().ok()).ok_or_else(uncertain)?;
            if index >= limit || name != format!("{prefix}{index}") {
                return Err(uncertain());
            }
            let flags = slots.entry(index).or_default();
            if receipt {
                flags.1 = true;
            } else {
                flags.0 = true;
            }
        }
        Ok(slots.into_iter().map(move |(index, (present, sealed))| {
            if !present {
                return Err(uncertain());
            }
            let raw = bounded_packet(&root.join(format!("{rows}{index}")), MAX_RESERVATION_BYTES)?.ok_or_else(uncertain)?;
            if sealed {
                let pin = bounded_packet(&root.join(format!("{receipts}{index}")), 64)?.ok_or_else(uncertain)?;
                if pin.as_slice() != digest(&raw).as_byte_slice() {
                    return Err(uncertain());
                }
            }
            Ok((index, raw))
        }))
    }

    // Both standalone and enrolled payers replay the original physical groups.
    // Re-read under the writer lease and compare with the validated prefix.
    pub(super) fn payment_groups(
        &self, root: &Path, policy: Hash64,
    ) -> io::Result<Vec<crate::palw_tb1_holder::fee_scope::Group>> {
        let mut groups = Vec::new();
        for (&index, &record) in &self.files {
            let path = root.join(format!("autonomous-reservation-{policy}-{index}"));
            let raw = bounded_packet(&path, MAX_RESERVATION_BYTES)?.ok_or_else(uncertain)?;
            if digest(&raw) != record { return Err(uncertain()); }
            let (rows, _) = super::group::restore(policy, index, &raw)?;
            let inputs = rows.iter().flat_map(|r| r.sources.iter().map(move |&p| (p, r.action, r.binding))).collect();
            groups.push(crate::palw_tb1_holder::fee_scope::Group { index, record, inputs });
        }
        Ok(groups)
    }

    pub(super) fn check(&self, root: &Path, id: Hash64, records: &[Reservation]) -> io::Result<()> {
        self.key_pool.check_pin(root)?;
        let canonical = root.join(format!("autonomous-policy-{id}"));
        if bounded_packet(&canonical, MAX_POLICY_BYTES)?.as_deref().map(digest) != Some(self.canonical) {
            return Err(uncertain());
        }
        let mut touched = BTreeSet::new();
        let mut verified = BTreeSet::new();
        if let Some((&last, _)) = self.files.last_key_value() {
            touched.insert(last);
        }
        for row in records {
            if let Some((index, _)) = self.key_holds.get(&row.action) {
                touched.insert(*index);
            }
            if let Some(&index) = self.indices.get(&row.action) {
                if verified.insert(index) && let Some(debits) = &self.debits {
                    debits.verify(row.action)?;
                }
                touched.insert(index);
            }
        }
        let mut needs_sync = false;
        for index in touched {
            let path = root.join(format!("autonomous-reservation-{id}-{index}"));
            let raw = bounded_packet(&path, MAX_RESERVATION_BYTES)?.ok_or_else(uncertain)?;
            if self.files.get(&index) != Some(&digest(&raw)) {
                return Err(uncertain());
            }
            // Also complete an interrupted receipt before allowing a retry.
            Self::seal(root, id, index, &raw)?;
            needs_sync = true;
        }
        if needs_sync {
            File::open(root)?.sync_all()?;
        }
        Ok(())
    }

    pub(super) fn seal(root: &Path, id: Hash64, index: usize, raw: &[u8]) -> io::Result<()> {
        let name = format!("{RECEIPT}{id}-{index}");
        let pin = digest(raw);
        if let Some(previous) = bounded_packet(&root.join(&name), 64)? {
            if previous.as_slice() != pin.as_byte_slice() {
                return Err(uncertain());
            }
            return Ok(());
        }
        super::super::super::retain_once(root, &name, pin.as_byte_slice())
    }

    // Reject stale snapshots before writing any child mandate or income.
    // Identical bytes may already exist after an interrupted directory sync.
    pub(super) fn check_slot(&self, root: &Path, id: Hash64, index: usize, bytes: &[u8], count: usize) -> io::Result<()> {
        for offset in 0..count {
            let slot = index.checked_add(offset).ok_or_else(uncertain)?;
            let path = root.join(format!("autonomous-reservation-{id}-{slot}"));
            let prior = bounded_packet(&path, MAX_RESERVATION_BYTES)?;
            if prior.as_deref().is_some_and(|old| offset != 0 || old != bytes) {
                return Err(uncertain());
            }
            let receipt = root.join(format!("{RECEIPT}{id}-{slot}"));
            if let Some(pin) = bounded_packet(&receipt, 64)?
                && (prior.is_none() || pin.as_slice() != digest(bytes).as_byte_slice())
            {
                return Err(uncertain());
            }
        }
        Ok(())
    }
}
