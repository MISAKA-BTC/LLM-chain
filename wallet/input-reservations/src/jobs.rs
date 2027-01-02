//! Local scheduling only. The worker authenticates the original authority,
//! current selection, trial and resource vector. Neither opaque rows nor a
//! matching input handoff grant permission to sign, send or admit a Job.
//!
//! Lock order: home SH, optional enrolled volume SH, Job directory EX,
//! ordinary wallet shards in ascending order. Readers of committed inputs
//! never lock the Job directory. No chain calls run under the cache mutex.
use super::*;
use kaspa_consensus_core::{Hash64, tx::TransactionOutpoint};
use state::{Entry, Event, State};
use store::Store;
mod legacy;
mod state;
mod store;
mod transfer;
pub(crate) use transfer::{Transfer, check_inputs, enroll, inventory_file, matches_group, preflight};

#[derive(Clone, Debug)]
pub struct Row {
    pub owner: Hash64,
    pub bytes: Vec<u8>,
    pub committed: bool,
    pub local: bool,
}

fn conflict() -> io::Error {
    io::Error::new(ErrorKind::WouldBlock, "Job input or owner already reserved")
}

fn member(target: Option<&shared::Target>) -> Hash64 {
    target.map_or_else(Hash64::default, |t| Hash64::from_bytes(t.owner([0; 64])))
}

fn inputs(genesis: Hash64, points: &[(TransactionOutpoint, Hash64)]) -> io::Result<Vec<(Hash64, Hash64)>> {
    if points.len() > state::MAX_INPUTS {
        return Err(invalid());
    }
    let mut keys = points.iter().map(|&(point, action)| Ok((input_key(genesis, point)?, action))).collect::<io::Result<Vec<_>>>()?;
    keys.sort_unstable_by_key(|p| p.0.as_bytes());
    if keys.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err(invalid());
    }
    Ok(keys)
}

struct Pending {
    entry: Entry,
    retained: Option<Vec<(Hash64, Hash64)>>,
    _locks: Vec<File>,
}

#[must_use]
pub struct Ledger {
    genesis: Hash64,
    home: PathBuf,
    local: File,
    volume: Option<shared::Target>,
    path: PathBuf,
    store: Store,
    rows: Vec<Row>,
    pending: Option<Pending>,
}

impl Ledger {
    pub fn open(home: &Path, genesis: Hash64) -> io::Result<Self> {
        if genesis == Hash64::default() {
            return Err(invalid());
        }
        let local = private(home)?;
        shared::lock(&local, libc::LOCK_SH)?;
        let volume = shared::target(home)?;
        let path = volume.as_ref().map_or_else(|| home.to_owned(), |t| t.path.clone());
        let store = Store::open(&path)?;
        let who = member(volume.as_ref());
        let rows = store::inspect(&path, |s| Ok(s.rows(genesis, who)))?;
        let ledger = Self { genesis, home: home.into(), local, volume, path, store, rows, pending: None };
        ledger.check()?;
        Ok(ledger)
    }

    pub fn shared(&self) -> bool {
        self.volume.is_some()
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Exclude payment pins, bound carriers and provisional rows from
    /// estimates. A future action has no recipient exemption.
    pub fn claimed_inputs(&self, points: &[TransactionOutpoint]) -> io::Result<Vec<bool>> {
        if points.len() > state::MAX_INPUTS { return Err(invalid()); }
        self.check()?;
        let keys = points.iter().map(|&p| input_key(self.genesis,p)).collect::<io::Result<Vec<_>>>()?;
        let flags = store::inspect(&self.path, |s| {
            Ok(keys.iter().map(|k| s.claims.contains_key(k)
                || self.pending.as_ref().is_some_and(|row| row.entry.inputs.iter().any(|(key,_)| key==k))).collect())
        })?;
        self.check()?;
        Ok(flags)
    }

    /// Require the exact original local lock set, including unbound
    /// supplier outputs. A missing committed entry is never reconstructed.
    pub fn check_committed(&self, owner:Hash64, bytes:&[u8], points:&[(TransactionOutpoint,Hash64)]) -> io::Result<()> {
        self.check()?;
        let expected = self.entry(owner,bytes,points)?;
        store::inspect(&self.path, |s| {
            if s.entries.get(&(self.genesis,false,owner)) != Some(&expected)
                || s.retained.contains_key(&(self.genesis,owner)) {
                return Err(invalid());
            }
            Ok(())
        })?;
        self.check()
    }

    pub fn check(&self) -> io::Result<()> {
        shared::check_directory(&self.local, &self.home)?;
        if let Some(t) = &self.volume {
            shared::check_directory(&t.guard, &self.path)?;
        }
        let live = shared::target(&self.home)?;
        if member(live.as_ref()) != member(self.volume.as_ref()) || live.as_ref().map(|t| &t.path) != self.volume.as_ref().map(|t| &t.path) {
            return Err(invalid());
        }
        self.store.check()
    }

    fn entry(&self, owner: Hash64, bytes: &[u8], points: &[(TransactionOutpoint, Hash64)]) -> io::Result<Entry> {
        if bytes.len() > state::MAX_ROW || owner == Hash64::default() {
            return Err(invalid());
        }
        Ok(Entry {
            genesis: self.genesis, owner, member: member(self.volume.as_ref()),
            bytes: bytes.to_vec(), inputs: inputs(self.genesis, points)?,
        })
    }

    fn leases(&self, e: &Entry) -> io::Result<Vec<File>> {
        if e.inputs.is_empty() {
            return Ok(Vec::new());
        }
        let keys = e.inputs.iter().map(|p| p.0.as_bytes()).collect::<Vec<_>>();
        let (_, locks) = lock_shards(&self.path, &keys)?;
        for key in &keys {
            if occupied_base(&self.path, key)? {
                return Err(conflict());
            }
        }
        Ok(locks)
    }

    /// A tentative row exists only while the exclusive directory lease and
    /// all of its input leases are alive. Process death rolls it back. The
    /// caller must commit before creating an intent or requesting a signature.
    pub fn reserve(&mut self, owner: Hash64, bytes: &[u8], points: &[(TransactionOutpoint, Hash64)]) -> io::Result<()> {
        self.check()?;
        if bytes.is_empty() || self.pending.is_some() {
            return Err(invalid());
        }
        let e = self.entry(owner, bytes, points)?;
        if !store::inspect(&self.path, |s| {
            if s.retained.contains_key(&(self.genesis, owner)) {
                return Err(conflict());
            }
            s.validate(&Event::Entry(e.clone()))
        })? {
            return Ok(());
        }
        let locks = self.leases(&e)?;
        self.check()?;
        self.rows.push(Row { owner, bytes: bytes.to_vec(), committed: false, local: true });
        self.pending = Some(Pending { entry: e, retained: None, _locks: locks });
        Ok(())
    }

    pub fn rollback(&mut self, owner: Hash64) -> io::Result<()> {
        if self.pending.as_ref().is_none_or(|p| p.entry.owner != owner) {
            return Err(invalid());
        }
        self.pending = None;
        self.rows.retain(|r| r.committed);
        Ok(())
    }

    /// A failed publication may already have reached disk. Drop and reopen
    /// before deciding what survived. Never roll back a published owner.
    pub fn commit(&mut self, owner: Hash64) -> io::Result<()> {
        self.check()?;
        let Some(pending) = self.pending.as_ref() else {
            return if self.rows.iter().any(|r| r.owner == owner && r.committed && r.local) { Ok(()) } else { Err(invalid()) };
        };
        if pending.entry.owner != owner {
            return Err(invalid());
        }
        let pending = self.pending.take().ok_or_else(invalid)?;
        self.rows.retain(|r| r.committed);
        let row = Row { owner, bytes: pending.entry.bytes.clone(), committed: true, local: true };
        let event = match pending.retained {
            Some(retained) => Event::Legacy(pending.entry, retained),
            None => Event::Entry(pending.entry),
        };
        self.store.append(&event)?;
        self.check()?;
        self.rows.push(row);
        drop(pending._locks);
        Ok(())
    }

    /// Only the caller checking the selected original/review contract may
    /// choose its action. An existing binding cannot be changed or moved.
    pub fn bind(&mut self, owner: Hash64, point: TransactionOutpoint, action: Hash64) -> io::Result<()> {
        self.check()?;
        if self.pending.is_some() {
            return Err(invalid());
        }
        let key = input_key(self.genesis, point)?;
        if self.retained_debit(owner, key, action)? {
            return self.check();
        }
        let event = Event::Bind { genesis: self.genesis, owner, key, action, member: member(self.volume.as_ref()) };
        if !store::inspect(&self.path, |s| s.validate(&event))? {
            return Ok(());
        }
        let (_dir, _locks) = lock_shards(&self.path, &[key.as_bytes()])?;
        if occupied_base(&self.path, &key.as_bytes())? {
            return Err(conflict());
        }
        self.check()?;
        self.store.append(&event)?;
        self.check()
    }

    /// A TB1 continuation source is a separate contract, never a Job fee.
    /// Only its original action may later consume it as a payment input.
    pub fn pin_source(&mut self, owner: Hash64, point: TransactionOutpoint, action: Hash64) -> io::Result<()> {
        self.pin_source_with(owner, point, action, || Ok(()))
    }

    /// Persist the exact continuation tuple under the input lease before
    /// publishing its claim. On a stop the payer retries from that tuple.
    pub fn pin_source_with(
        &mut self,
        owner: Hash64,
        point: TransactionOutpoint,
        action: Hash64,
        stage: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        self.check()?;
        if self.pending.is_some() || self.shared() {
            return Err(invalid());
        }
        let key = input_key(self.genesis, point)?;
        let event = Event::Source { genesis: self.genesis, owner, key, action, member: Hash64::default() };
        let fresh = store::inspect(&self.path, |s| s.validate(&event))?;
        let (_dir, _locks) = lock_shards(&self.path, &[key.as_bytes()])?;
        if occupied_base(&self.path, &key.as_bytes())? {
            return Err(conflict());
        }
        self.check()?;
        stage()?;
        self.check()?;
        if fresh {
            self.store.append(&event)?;
        }
        self.check()
    }

    pub fn pin_inputs(&mut self, owner: Hash64, points: &[(TransactionOutpoint, Hash64)]) -> io::Result<()> {
        self.pin_inputs_with(owner, points, || Ok(()))
    }

    /// Standalone equivalent of the shared payer's image-before-rename.
    /// The image is also checked once for an exact replay of an old pin.
    pub fn pin_inputs_with(
        &mut self,
        owner: Hash64,
        points: &[(TransactionOutpoint, Hash64)],
        stage: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        self.check()?;
        if self.pending.is_some() || self.shared() {
            return Err(invalid());
        }
        let e = self.entry(owner, &[], points)?;
        let fresh = store::inspect(&self.path, |s| s.validate(&Event::Entry(e.clone())))?;
        let _locks = self.leases(&e)?;
        self.check()?;
        stage()?;
        self.check()?;
        if fresh {
            self.store.append(&Event::Entry(e))?;
        }
        self.check()
    }
}

/// This is only an exclusion check. The exact recipient still needs every
/// ordinary policy, selected-state, reservation and signing check.
pub fn busy(home: &Path, genesis: Hash64, point: TransactionOutpoint, action: Hash64) -> io::Result<bool> {
    let key = input_key(genesis, point)?;
    let local = match existing(home) {
        Err(e) if e.kind() == ErrorKind::NotFound => {
            shared::standalone(home)?;
            return Ok(false);
        }
        other => other?,
    };
    shared::lock(&local, libc::LOCK_SH)?;
    let volume = shared::target(home)?;
    let path = volume.as_ref().map_or(home, |t| t.path.as_path());
    let recipient = (member(volume.as_ref()), action);
    let result = store::inspect(path, |s| Ok(s.claims.get(&key).is_some_and(|claim| claim.recipient != Some(recipient))))?;
    shared::check_directory(&local, home)?;
    if let Some(t) = &volume {
        shared::check_directory(&t.guard, path)?;
    }
    Ok(result)
}

#[cfg(test)]
mod tests;
