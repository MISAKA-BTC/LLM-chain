//! One-time enrollment for trusted Unix clients using the same private,
//! durable POSIX volume. Every participant must stop older writers first.
//! There is intentionally no detach, slot reassignment or timeout release.
use super::*;
use kaspa_consensus_core::{Hash64, tx::TransactionOutpoint};
use serde::{Deserialize, Serialize};

mod resident;
mod roster;
pub use roster::{ResidentInventory, ResidentStatus, resident_guard, resident_hold, resident_status};
pub use resident::Membership;

const PIN: &str = "shared-book-v1";
const HEADER: &str = "inventory-v1.json";
const ROSTER: &str = "joined-slots-v1.json";

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Header {
    pub book: Hash64,
    pub homes: u8,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    path: PathBuf,
    header: Header,
    slot: u8,
    member: Hash64,
    #[serde(default)]
    wallet_directories: Vec<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    payout_journals: Vec<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    resident_digest: Option<Hash64>,
}

pub(super) struct Target {
    pub(super) path: PathBuf,
    pub(super) guard: File,
    member: Hash64,
    book: Hash64,
}
pub(super) fn check_directory(file: &File, path: &Path) -> io::Result<()> {
    roster::same_dir(file, path)
}
pub(super) fn scoped(member: Hash64, owner: [u8; 64]) -> [u8; 64] {
    let mut hash = blake2b_simd::State::new();
    hash.update(b"MISAKA/shared-grants/v1").update(&member.as_bytes()).update(&owner);
    *hash.finalize().as_array()
}
impl Target {
    pub(super) fn owner(&self, owner: [u8; 64]) -> [u8; 64] {
        scoped(self.member, owner)
    }
}

pub(super) fn lock(dir: &File, mode: libc::c_int) -> io::Result<()> {
    // SAFETY: the descriptor is open until the read, enrollment or commit finishes.
    if unsafe { libc::flock(dir.as_raw_fd(), mode | libc::LOCK_NB) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
/// Serialize payment journal publishers against one another and the
/// enrollment reader. The caller keeps the directory descriptor open.
pub fn lock_payment_writer(directory: &File) -> io::Result<()> {
    if !directory.metadata()?.is_dir() {
        return Err(invalid());
    }
    lock(directory, libc::LOCK_EX)
}

fn random_id() -> io::Result<Hash64> {
    let mut bytes = [0; 64];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    if bytes == [0; 64] {
        return Err(invalid());
    }
    Ok(Hash64::from_bytes(bytes))
}
fn put(root: &Path, key: &str, value: &impl Serialize) -> io::Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(root)?;
    serde_json::to_writer(&mut tmp, value)?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(root.join(key)).map_err(|e| e.error)?;
    existing(root)?.sync_all()
}
// A complete recovery image may be private to a different member. Repair
// cannot determine its existence from the contents of this shared volume.
pub(super) fn resident_stage(root: &Path, owner: &[u8; 64], install: bool) -> io::Result<bool> {
    let label = format!("resident-stage-{}", name(owner));
    let id = Hash64::from_bytes(*owner);
    match get::<Hash64>(&root.join(&label))? {
        Some(saved) if saved == id => (),
        Some(_) => return Err(invalid()),
        None if !install => return Ok(false),
        None => put(root, &label, &id)?,
    }
    if install {
        existing(root)?.sync_all()?;
    }
    Ok(true)
}

pub(super) fn sealed_resident_keys(root: &Path, keys: &[[u8; 64]]) -> io::Result<bool> {
    roster::sealed::reserved(root, keys)
}

fn get<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    let file = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        result => result?,
    };
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > 16384 || meta.mode() & 0o077 != 0 || meta.uid() != unsafe { libc::geteuid() } {
        return Err(invalid());
    }
    Ok(Some(serde_json::from_reader(file).map_err(|_| invalid())?))
}
pub fn initialize(path: &Path, homes: u8) -> io::Result<Header> {
    if !(2..=64).contains(&homes) || !path.is_absolute() {
        return Err(invalid());
    }
    let header = Header { book: random_id()?, homes };
    fs::DirBuilder::new().mode(0o700).create(path)?;
    File::open(path.parent().ok_or_else(invalid)?)?.sync_all()?;
    put(path, HEADER, &header)?;
    Ok(header)
}
fn member(root: &Path, slot: u8) -> io::Result<Option<Hash64>> {
    get(&root.join(format!("member-{slot}")))
}
fn ready(pin: &Pin, install: bool) -> io::Result<bool> {
    if !(2..=64).contains(&pin.header.homes)
        || pin.slot >= pin.header.homes
        || pin.header.book == Hash64::default()
        || get(&pin.path.join(HEADER))? != Some(pin.header)
    {
        return Err(invalid());
    }
    let mut ids = BTreeSet::new();
    let sealed: Option<(Header, Vec<Hash64>)> = get(&pin.path.join(ROSTER))?;
    let mut slots = Vec::new();
    for slot in 0..pin.header.homes {
        let Some(id) = member(&pin.path, slot)? else {
            return if sealed.is_some() { Err(invalid()) } else { Ok(false) };
        };
        slots.push(id);
        if get::<Hash64>(&pin.path.join(format!("joining-{slot}")))? != Some(id)
            || id == Hash64::default()
            || !ids.insert(id)
            || (slot == pin.slot) != (id == pin.member)
        {
            return Err(invalid());
        }
    }
    // Pin the ordered membership before the first normal operation. A missing
    // member after first use must never cause another local-to-global mirror.
    let roster = (pin.header, slots);
    if sealed.is_none() {
        if !install {
            return Ok(true);
        }
        match put(&pin.path, ROSTER, &roster) {
            Ok(()) => return Ok(true),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    let observed = match sealed { Some(list) => Some(list), None => get(&pin.path.join(ROSTER))? };
    if observed != Some(roster) {
        return Err(invalid());
    }
    Ok(true)
}
fn witness(root: &Path) -> io::Result<PathBuf> {
    let mut name = root.file_name().ok_or_else(invalid)?.to_os_string();
    name.push(".joined-v1");
    Ok(root.with_file_name(name))
}
pub(super) fn standalone(root: &Path) -> io::Result<()> {
    match witness(root)?.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(_) => Err(waiting()),
    }
}
fn check_pin(root: &Path, install: bool) -> io::Result<()> {
    let original = root.join(PIN).join("pin.json");
    let link = witness(root)?;
    if install {
        match fs::hard_link(&original, &link) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
        File::open(root.parent().ok_or_else(invalid)?)?.sync_all()?;
    }
    let a = original.symlink_metadata()?;
    let b = link.symlink_metadata()?;
    if !a.is_file() || !b.is_file() || (a.dev(), a.ino()) != (b.dev(), b.ino()) {
        return Err(waiting());
    }
    Ok(())
}
fn waiting() -> io::Error {
    io::Error::other("reservation book is frozen; restore the pinned volume or finish all original enrollments")
}
pub(super) fn target(root: &Path) -> io::Result<Option<Target>> {
    target_locked(root, libc::LOCK_SH)
}
pub(super) fn target_locked(root: &Path, mode: libc::c_int) -> io::Result<Option<Target>> {
    resolve(root, mode, true)
}

fn resolve(root: &Path, mode: libc::c_int, install: bool) -> io::Result<Option<Target>> {
    let frozen = root.join(PIN);
    match existing(&frozen) {
        Err(e) if e.kind() == ErrorKind::NotFound => {
            // Never use the shared volume itself as a standalone home.
            standalone(root)?;
            if root.join(HEADER).try_exists()? {
                return Err(invalid());
            }
            return Ok(None);
        }
        result => {
            result?;
        }
    }
    let pin: Pin = get(&frozen.join("pin.json"))?.ok_or_else(waiting)?;
    check_pin(root, false)?;
    let guard = existing(&pin.path)?;
    lock(&guard, mode)?;
    if !ready(&pin, install)? || !roster::ready(root, &pin, false)? {
        return Err(waiting());
    }
    if install {
        guard.sync_all()?;
    }
    roster::same_dir(&guard, &pin.path)?;
    Ok(Some(Target { path: pin.path, guard, member: pin.member, book: pin.header.book }))
}

// Hold the same home and volume locks across the complete observation.
// Standalone clients have no roster. A pinned volume without its final
// roster can still prove a positive hold, but cannot prove absence.
fn observe_book<T: Default>(root: &Path, inspect: impl FnOnce(&Path, bool) -> io::Result<T>) -> io::Result<T> {
    let local = match existing(root) {
        Err(e) if e.kind() == ErrorKind::NotFound => return standalone(root).map(|_| T::default()),
        result => result?,
    };
    lock(&local, libc::LOCK_SH)?;
    match resolve(root, libc::LOCK_SH, false)? {
        Some(target) => {
            let sealed = get::<(Header, Vec<Hash64>)>(&target.path.join(ROSTER))?.is_some();
            inspect(&target.path, sealed)
        }
        None => inspect(root, true),
    }
}

/// Observe a prior consumption marker without installing a roster, creating
/// a home or repairing any missing links. Absence never authorizes a write.
pub fn occupied_read_only(root: &Path, key: &[u8; 64]) -> io::Result<bool> {
    observe_book(root, |path, sealed| {
        let occupied = occupied_at(path, key)?;
        if !occupied && !sealed {
            return Err(waiting());
        }
        Ok(occupied)
    })
}

/// Snapshot the held subset without finishing an interrupted enrollment.
/// A missing shared roster withholds the entire inventory, not just a row.
pub fn reserved_read_only(
    root: &Path, genesis: Hash64, points: impl IntoIterator<Item = TransactionOutpoint>,
) -> io::Result<Vec<TransactionOutpoint>> {
    observe_book(root, |path, sealed| {
        if !sealed {
            return Err(waiting());
        }
        let mut held = Vec::new();
        for point in points {
            if occupied_at(path, &input_key(genesis, point)?.as_bytes())? {
                held.push(point);
            }
        }
        Ok(held)
    })
}

/// An authenticated original account journal entry. Only records predating
/// the inventory may acquire a first reservation during enrollment.
pub struct AccountSlot {
    pub owner: Hash64,
    pub key: Hash64,
    pub predates_inventory: bool,
}

pub fn enroll(
    root: &Path,
    path: &Path,
    book: Hash64,
    slot: u8,
    account_slots: impl FnOnce(&Path) -> io::Result<Vec<AccountSlot>>,
) -> io::Result<bool> {
    enroll_with_wallets(root, path, book, slot, &[], account_slots)
}

/// Wallet paths are storage parents containing payment-v1-NETWORK. They
/// remain local and must be supplied unchanged on an interrupted enrollment.
pub fn enroll_with_wallets(
    root: &Path,
    path: &Path,
    book: Hash64,
    slot: u8,
    wallet_directories: &[PathBuf],
    account_slots: impl FnOnce(&Path) -> io::Result<Vec<AccountSlot>>,
) -> io::Result<bool> {
    enroll_with_journals(root, path, book, slot, wallet_directories, &[], account_slots, |_, _| Ok(vec![]))
}

/// The canonical on-disk key set derived by the existing payment caller.
/// Checking one of these never opens a signing or dispatch stage.
pub struct RequiredHold {
    pub owner: Hash64,
    pub keys: Vec<Hash64>,
}

impl RequiredHold {
    pub fn prepare(&self, root: &Path, mode: Mode) -> io::Result<Preparation> {
        let keys = self.keys.iter().copied().map(Hash64::as_bytes).collect::<Vec<_>>();
        super::prepare(root, self.owner.as_bytes(), &keys, mode)
    }

    fn verify_at(&self, path: &Path, owner: [u8; 64]) -> io::Result<()> {
        self.verify_bounded(path, owner, 64)
    }

    pub(super) fn verify_bounded(&self, path: &Path, owner: [u8; 64], limit: usize) -> io::Result<()> {
        if self.owner == Hash64::default() || self.keys.is_empty() || self.keys.len() > limit
            || self.keys.windows(2).any(|p| p[0].as_bytes() >= p[1].as_bytes())
        {
            return Err(invalid());
        }
        let source = path.join(format!("{}.held", name(&owner)));
        let (file, id) = record(&source)?.ok_or_else(invalid)?;
        if owner != id || file.metadata()?.nlink() != self.keys.len() as u64 + 1
            || record(&source.with_extension("pending"))?.is_some()
            || record(&source.with_extension("wallet-saving"))?.is_some()
            || record(&source.with_extension("releasing"))?.is_some()
        {
            return Err(invalid());
        }
        for key in &self.keys {
            if !same(&file, &path.join(name(&key.as_bytes())))? {
                return Err(invalid());
            }
        }
        index::check_existing(path, &owner, &self.keys)
    }

    /// Display only. Do not create the book, upgrade a pre-index hold,
    /// scavenge pending keys or repair missing links during inspection.
    pub fn verify(&self, root: &Path) -> io::Result<()> {
        let local = existing(root)?;
        lock(&local, libc::LOCK_SH)?;
        let target = resolve(root, libc::LOCK_SH, false)?;
        let owner = self.owner.as_bytes();
        match &target {
            Some(t) => self.verify_at(&t.path, t.owner(owner)),
            None => self.verify_at(root, owner),
        }
    }
}

/// Resolve all payout records under the same home and shared book locks
/// as the wallet and account scans. An interrupted join pins its full list.
pub fn enroll_with_journals(
    root: &Path, path: &Path, book: Hash64, slot: u8,
    wallet_directories: &[PathBuf], payout_journals: &[PathBuf],
    account_slots: impl FnOnce(&Path) -> io::Result<Vec<AccountSlot>>,
    payout_holds: impl Fn(&Path, &[PathBuf]) -> io::Result<Vec<RequiredHold>>,
) -> io::Result<bool> {
    enroll_inner(root, path, book, slot, wallet_directories, payout_journals, account_slots,
        |home, paths, _| payout_holds(home, paths), &[], |_| Ok(vec![]), false)
}

/// Freeze every declared resident journal under the same exclusive home
/// and shared-book locks as the wallet, account and payout inventories.
pub fn enroll_with_residents(
    root: &Path, path: &Path, book: Hash64, slot: u8,
    wallet_directories: &[PathBuf], payout_journals: &[PathBuf],
    account_slots: impl FnOnce(&Path) -> io::Result<Vec<AccountSlot>>,
    payout_holds: impl Fn(&Path, &[PathBuf]) -> io::Result<Vec<RequiredHold>>,
    resident_directories: &[PathBuf],
    resident_scan: impl Fn(&[PathBuf]) -> io::Result<Vec<ResidentInventory>>,
) -> io::Result<bool> {
    enroll_with_consumption_checks(root, path, book, slot, wallet_directories, payout_journals, account_slots,
        |home, paths, _| payout_holds(home, paths), resident_directories, resident_scan)
}

/// Read optional, pre-upgrade consumption markers from the authoritative
/// inventory without opening a second handle to either locked book. The
/// callback returns exact holds for all present markers. Their owner and
/// complete key sets are checked here, including the member namespace
/// after handoff. A negative lookup never grants an operation.
pub fn enroll_with_consumption_checks(
    root: &Path, path: &Path, book: Hash64, slot: u8,
    wallet_directories: &[PathBuf], payout_journals: &[PathBuf],
    account_slots: impl FnOnce(&Path) -> io::Result<Vec<AccountSlot>>,
    payout_holds: impl Fn(&Path, &[PathBuf], &dyn Fn(Hash64) -> io::Result<bool>) -> io::Result<Vec<RequiredHold>>,
    resident_directories: &[PathBuf],
    resident_scan: impl Fn(&[PathBuf]) -> io::Result<Vec<ResidentInventory>>,
) -> io::Result<bool> {
    enroll_inner(root, path, book, slot, wallet_directories, payout_journals, account_slots, payout_holds,
        resident_directories, resident_scan, true)
}

fn enroll_inner(
    root: &Path, path: &Path, book: Hash64, slot: u8,
    wallet_directories: &[PathBuf], payout_journals: &[PathBuf],
    account_slots: impl FnOnce(&Path) -> io::Result<Vec<AccountSlot>>,
    payout_holds: impl Fn(&Path, &[PathBuf], &dyn Fn(Hash64) -> io::Result<bool>) -> io::Result<Vec<RequiredHold>>,
    resident_directories: &[PathBuf],
    resident_scan: impl Fn(&[PathBuf]) -> io::Result<Vec<ResidentInventory>>,
    upgrade: bool,
) -> io::Result<bool> {
    let mut payout_journals = payout_journals.to_vec();
    payout_journals.sort();
    payout_journals.dedup();
    if payout_journals.len() > 64 || payout_journals.iter().any(|p| !p.is_absolute()) {
        return Err(invalid());
    }
    let mut wallet_directories = wallet_directories.to_vec();
    wallet_directories.sort();
    wallet_directories.dedup();
    if wallet_directories.len() > 64 || wallet_directories.iter().any(|p| !p.is_absolute()) {
        return Err(invalid());
    }
    let local = private(root)?;
    lock(&local, libc::LOCK_EX)?;
    let shared = existing(path)?;
    lock(&shared, libc::LOCK_EX)?;
    let path = path.canonicalize()?;
    let home = root.canonicalize()?;
    if path.starts_with(&home) || home.starts_with(&path) || root.join(HEADER).try_exists()? {
        return Err(invalid());
    }
    roster::same_dir(&local, root)?;
    roster::same_dir(&shared, &path)?;
    let directories = roster::validate_paths(root, &path, resident_directories)?;
    let header: Header = get(&path.join(HEADER))?.ok_or_else(invalid)?;
    if header.book != book || book == Hash64::default() || !(2..=64).contains(&header.homes) || slot >= header.homes {
        return Err(invalid());
    }
    let slot_owner = member(&path, slot)?;
    let claim = format!("joining-{slot}");
    let joining = get::<Hash64>(&path.join(&claim))?;
    if slot_owner.is_some() && joining != slot_owner
        || slot_owner.is_none() && get::<(Header, Vec<Hash64>)>(&path.join(ROSTER))?.is_some()
    {
        return Err(invalid());
    }
    let frozen = root.join(PIN);
    let previous: Option<Pin> = if frozen.try_exists()? {
        existing(&frozen)?;
        get(&frozen.join("pin.json"))?
    } else {
        None
    };
    // Resolve dead preparations and interrupted rejections before freezing.
    // The wallet scan must then account for every protected publication,
    // including those in storage roots supplied on the command line.
    let verify_payouts = |journals: &[PathBuf], shared_member: Option<Hash64>| -> io::Result<()> {
        let mut seen = BTreeSet::new();
        let source = if shared_member.is_some() { path.as_path() } else { root };
        let occupied = |key: Hash64| occupied_at(source, &key.as_bytes());
        for hold in payout_holds(root.parent().ok_or_else(invalid)?, journals, &occupied)? {
            if hold.keys.iter().any(|key| !seen.insert(*key)) {
                return Err(invalid());
            }
            let owner = hold.owner.as_bytes();
            match shared_member {
                Some(member) => hold.verify_at(&path, scoped(member, owner))?,
                None => hold.verify_at(root, owner)?,
            }
        }
        Ok(())
    };
    let preflight = |directories: &[PathBuf], journals: &[PathBuf]| -> io::Result<()> {
        let report = index::repair_exclusive(root)?;
        payment_store::verify(root, directories, None)?;
        verify_payouts(journals, None)?;
        if report.protected_saves != 0 {
            for item in fs::read_dir(root)? {
                if item?.path().extension().is_some_and(|s| s == "wallet-saving") {
                    return Err(io::Error::other("protected payment has no verified journal; restore its original wallet directory"));
                }
            }
        }
        Ok(())
    };
    let new_pin = previous.is_none();
    let mut pin = match previous {
        Some(pin) if pin.path == path && pin.header == header && pin.slot == slot && pin.member != Hash64::default()
            && pin.wallet_directories == wallet_directories && pin.payout_journals == payout_journals => {
                if joining.is_some_and(|id| id != pin.member) {
                    return Err(invalid());
                }
                if slot_owner.is_none() {
                    preflight(&wallet_directories, &payout_journals)?;
                } else {
                    verify_payouts(&payout_journals, Some(pin.member))?;
                }
                pin
            }
        None if joining.is_none() => {
            standalone(root)?;
            // Verify before freezing, so legacy wallets can still perform
            // their selected-history migration. The home lock blocks saves.
            preflight(&wallet_directories, &payout_journals)?;
            Pin { path, header, slot, member: random_id()?, wallet_directories, payout_journals, resident_digest: None }
        }
        _ => return Err(invalid()),
    };
    // An old owner journal may still need its standalone payer to finish an
    // append. Validate it while both exclusive locks fence all publishers,
    // before installing any new pin, slot claim or shared migration barrier.
    let inventory = roster::scan(root, &pin, &directories, resident_scan)?;
    roster::same_dir(&local, root)?;
    roster::same_dir(&shared, &pin.path)?;
    if new_pin {
        inventory.check_new_home(root, &pin)?;
        jobs::preflight(root, &pin.path)?;
        // The first durable identity already includes every root, policy
        // and original group, even before the joining claim is published.
        pin.resident_digest = Some(inventory.digest()?);
        if serde_json::to_vec(&pin)?.len() > 16384 {
            return Err(invalid());
        }
        private(&frozen)?;
        local.sync_all()?;
        put(&frozen, "pin.json", &pin)?;
    }
    local.sync_all()?;
    existing(&frozen)?.sync_all()?;
    check_pin(root, true)?;
    if joining.is_none() {
        put(&pin.path, &claim, &pin.member)?;
    }
    shared.sync_all()?;
    // A sealed legacy roster remains usable by its original clients.
    // Explicit migration keeps all slots frozen after releasing the locks.
    let joined = slot_owner.is_some() && ready(&pin, false)?;
    if joined && !upgrade && roster::legacy(root, &pin)? {
        return ready(&pin, true);
    }
    let mut read_accounts = Some(account_slots);
    if joined && roster::unsealed(&pin.path)? {
        // A legacy member's authoritative holds have been on the volume
        // since its first join. Its old local book may contain payments
        // subsequently rejected, so never import it a second time.
        payment_store::verify(root, &pin.wallet_directories, Some((&pin.path, pin.member)))?;
        let read = read_accounts.take().ok_or_else(invalid)?;
        let accounts = read(root.parent().ok_or_else(invalid)?)?;
        let mut seen = BTreeSet::new();
        for entry in accounts {
            if entry.key == Hash64::default() || !seen.insert(entry.key) {
                return Err(invalid());
            }
            let owner = scoped(pin.member, entry.owner.as_bytes());
            RequiredHold { owner: entry.owner, keys: vec![entry.key] }.verify_at(&pin.path, owner)?;
        }
    }
    let residents = roster::stage(root, &pin, directories, inventory)?;
    // A joined wallet may have rejected an old payment. Never mirror a
    // stale standalone record back into an authoritative shared book.
    if !joined {
        let mode = if slot_owner.is_some() { Mode::Held } else { Mode::LegacyReplay };
        if slot_owner.is_none() {
            let read = read_accounts.take().ok_or_else(invalid)?;
            let accounts = read(root.parent().ok_or_else(invalid)?)?;
            let mut seen = BTreeSet::new();
            for entry in &accounts {
                if entry.owner == Hash64::default() || entry.key == Hash64::default() || !seen.insert(entry.key) {
                    return Err(invalid());
                }
            }
            // Validate modern entries before writing even one legacy hold.
            for legacy in [false, true] {
                let mode = if legacy { Mode::LegacyReplay } else { Mode::Held };
                for entry in accounts.iter().filter(|e| e.predates_inventory == legacy) {
                    prepare_inner(root, entry.owner.as_bytes(), &[entry.key.as_bytes()], mode)?.commit()?;
                }
            }
        }
        mirror(root, &pin, mode)?;
    }
    roster::same_dir(&local, root)?;
    roster::same_dir(&shared, &pin.path)?;
    check_pin(root, false)?;
    residents.commit(root, &pin)?;
    if slot_owner.is_none() {
        residents.import_jobs(root, &pin)?;
        put(&pin.path, &format!("member-{slot}"), &pin.member)?;
    }
    shared.sync_all()?;
    let complete = ready(&pin, true)? && roster::ready(root, &pin, true)?;
    roster::same_dir(&local, root)?;
    roster::same_dir(&shared, &pin.path)?;
    Ok(complete)
}

// Retain the original local directory. Verify a bijection between every
// owner and its hard links. Unfinished or ambiguous local writes need recovery.
fn mirror(root: &Path, pin: &Pin, mode: Mode) -> io::Result<()> {
    use std::collections::BTreeMap;
    let mut groups = BTreeMap::<[u8; 64], Vec<[u8; 64]>>::new();
    let mut owners = BTreeSet::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let path = entry.path();
        let filename = entry.file_name();
        let label = filename.to_str().ok_or_else(invalid)?;
        if label == PIN || roster::registration(label) || jobs::inventory_file(label)
            || (label == index::DIR || label.starts_with("lock-")) && entry.file_type()?.is_dir()
        {
            continue;
        }
        let (file, owner) = record(&path)?.ok_or_else(invalid)?;
        let held = root.join(format!("{}.held", name(&owner)));
        if path == held {
            owners.insert(owner);
            continue;
        }
        let key = label.parse::<Hash64>().map_err(|_| invalid())?.as_bytes();
        if name(&key) != label || !same(&file, &held)? {
            return Err(invalid());
        }
        groups.entry(owner).or_default().push(key);
    }
    if !groups.keys().eq(owners.iter()) || !index::inventory(root)?.is_subset(&owners) {
        return Err(invalid());
    }
    for (owner, mut keys) in groups {
        keys.sort_unstable();
        prepare_inner(root, owner, &keys, Mode::Held)?.commit()?;
        prepare_inner(&pin.path, scoped(pin.member, owner), &keys, mode)?.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn join(root: &Path, path: &Path, book: Hash64, slot: u8) -> io::Result<bool> {
        enroll(root, path, book, slot, |_| Ok(vec![]))
    }
    fn hold(path: &Path, owner: u8, key: u8, mode: Mode) -> io::Result<()> {
        prepare(path, [owner; 64], &[[key; 64]], mode)?.commit()
    }
    #[test]
    fn exact_inspection_never_repairs_or_promotes_a_payment() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let [a, b, common] = ["a", "b", "shared"].map(|s| tmp.path().join(s));
        let owner = [3; 64];
        let keys = [[5; 64], [6; 64]];
        assert!(verify_held(&a, owner, &keys).is_err());
        assert!(!a.exists());
        let mut pending = prepare(&a, owner, &keys, Mode::Fresh)?;
        assert!(verify_held(&a, owner, &keys).is_err());
        pending.protect_wallet_save()?;
        drop(pending);
        assert!(verify_held(&a, owner, &keys).is_err());
        assert!(!a.join(format!("{}.held", name(&owner))).exists());
        prepare(&a, owner, &keys, Mode::Held)?.commit()?;
        verify_held(&a, owner, &keys)?;
        assert!(verify_held(&a, owner, &keys[..1]).is_err());
        let book = initialize(&common, 2)?.book;
        assert!(!join(&a, &common, book, 0)?);
        assert!(join(&b, &common, book, 1)?);
        fs::remove_file(common.join(ROSTER))?;
        verify_held(&a, owner, &keys)?;
        assert!(verify_held(&b, owner, &keys).is_err());
        assert!(!common.join(ROSTER).exists());
        let witness = common.join(index::DIR).join(name(&keys[1]));
        fs::remove_file(&witness)?;
        assert!(verify_held(&a, owner, &keys).is_err());
        assert!(!witness.exists());
        assert_eq!(repair_links(&a)?.restored_links, 1);
        verify_held(&a, owner, &keys)
    }

    #[test]
    fn read_only_owner_inventory_requires_the_complete_pinned_roster() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let [a, b, common] = ["a", "b", "shared"].map(|s| tmp.path().join(s));
        let genesis = Hash64::from_u64_word(1);
        let [paid, free] = [0, 1].map(|i| TransactionOutpoint::new(Hash64::from_u64_word(2), i));
        let scan = |root: &Path| reserved_read_only(root, genesis, [free, paid]);
        assert!(scan(&a)?.is_empty());
        assert!(!a.exists());
        let key = input_key(genesis, paid)?.as_bytes();
        prepare(&a, [4; 64], &[key], Mode::Fresh)?.commit()?;
        assert_eq!(scan(&a)?, vec![paid]);
        let book = initialize(&common, 2)?.book;
        assert!(!join(&a, &common, book, 0)?);
        assert!(scan(&a).is_err());
        assert!(join(&b, &common, book, 1)?);
        assert_eq!(scan(&b)?, vec![paid]);
        fs::remove_file(common.join(ROSTER))?;
        assert!(scan(&a).is_err());
        assert!(scan(&b).is_err());
        assert!(occupied_read_only(&b, &key)?);
        assert!(occupied_read_only(&b, &input_key(genesis, free)?.as_bytes()).is_err());
        assert!(!common.join(ROSTER).exists());
        fs::rename(&a, tmp.path().join("saved"))?;
        assert!(scan(&a).is_err());
        Ok(())
    }

    #[test]
    fn payout_occupancy_observation_does_not_create_a_home_or_publish_membership() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let [a,b,common] = ["a","b","shared"].map(|s| tmp.path().join(s));
        let key = [9; 64];
        assert!(!occupied_read_only(&a, &key)?);
        assert!(!a.exists());
        let book = initialize(&common, 2)?.book;
        hold(&a, 1, 9, Mode::Fresh)?;
        assert!(!join(&a, &common, book, 0)?);
        assert!(occupied_read_only(&a, &key).is_err());
        assert!(join(&b, &common, book, 1)?);
        fs::remove_file(common.join(ROSTER))?;
        assert!(occupied_read_only(&a, &key)?);
        assert!(occupied_read_only(&b, &key)?);
        assert!(!common.join(ROSTER).exists());
        fs::rename(&a, tmp.path().join("saved"))?;
        assert!(occupied_read_only(&a, &key).is_err());
        Ok(())
    }

    #[test]
    fn payout_enrollment_requires_the_original_key_set_and_pinned_journal_list() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let [a, b, common, vault] = ["a", "b", "shared", "vault"].map(|s| tmp.path().join(s));
        let book = initialize(&common, 2)?.book;
        let owner = [9; 64];
        let keys = [[1; 64], [2; 64], [3; 64], [4; 64], [5; 64]];
        let enroll_a = || enroll_with_journals(&a, &common, book, 0, &[], std::slice::from_ref(&vault), |_| Ok(vec![]), |_, paths| {
            assert_eq!(paths, std::slice::from_ref(&vault));
            Ok(vec![RequiredHold {
                owner:Hash64::from_bytes(owner), keys:keys.map(Hash64::from_bytes).to_vec(),
            }])
        });
        assert!(enroll_a().is_err());
        assert!(!a.join(PIN).exists());
        prepare(&a, owner, &keys, Mode::LegacyReplay)?.commit()?;
        assert!(!enroll_a()?);
        assert!(join(&a, &common, book, 0).is_err());
        assert!(join(&b, &common, book, 1)?);
        assert!(enroll_a()?);
        fs::remove_file(common.join(name(&keys[4])))?;
        assert!(enroll_a().is_err());
        assert!(!common.join(name(&keys[4])).exists());
        assert!(prepare(&b, [10; 64], &keys[4..], Mode::Fresh).is_err());
        assert_eq!(repair_links(&b)?.restored_links, 1);
        assert!(enroll_a()?);
        Ok(())
    }

    #[test]
    fn join_mirrors_originals_and_fences_missing_volumes_and_same_path_aliases() {
        let tmp = tempfile::tempdir().unwrap();
        let [a, b, common] = ["a", "b", "shared"].map(|s| tmp.path().join(s));
        let book = initialize(&common, 2).unwrap().book;
        hold(&a, 1, 11, Mode::Fresh).unwrap();
        hold(&b, 2, 12, Mode::Fresh).unwrap();
        assert!(!join(&a, &common, book, 0).unwrap());
        assert!(hold(&a, 1, 11, Mode::Held).is_err());
        assert!(occupied(&a, &[12; 64]).is_err());
        assert!(join(&b, &common, book, 0).is_err());
        assert!(join(&b, &common, book, 1).unwrap());
        assert!(join(&a, &common, book, 0).unwrap());
        hold(&a, 1, 11, Mode::Held).unwrap();
        assert!(occupied(&a, &[12; 64]).unwrap());
        assert!(hold(&b, 1, 11, Mode::Held).is_err());
        assert!(hold(&b, 1, 11, Mode::LegacyReplay).is_err());
        hold(&b, 3, 13, Mode::Fresh).unwrap();
        assert!(hold(&a, 4, 13, Mode::Fresh).is_err());
        fs::rename(&a, tmp.path().join("saved")).unwrap();
        assert!(occupied(&a, &[13; 64]).is_err());
        assert!(hold(&a, 5, 15, Mode::Fresh).is_err());
        fs::rename(&common, tmp.path().join("prior")).unwrap();
        assert!(hold(&b, 6, 16, Mode::Fresh).is_err());
        initialize(&common, 2).unwrap();
        assert!(hold(&b, 6, 16, Mode::Fresh).is_err());
    }
    #[test]
    fn enrollment_never_rebuilds_a_missing_modern_account_hold() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let home = temp.path().join("home");
        let common = temp.path().join("common");
        let book = initialize(&common, 2)?.book;
        let record = |n, legacy| AccountSlot {
            owner: Hash64::from_bytes([n; 64]),
            key: Hash64::from_bytes([n + 1; 64]),
            predates_inventory: legacy,
        };
        let result = enroll(&home, &common, book, 0, |_| Ok(vec![record(3, true), record(5, false)]));
        assert!(result.is_err());
        assert!(member(&common, 0)?.is_none());
        assert!(!home.join(name(&[4; 64])).try_exists()?);
        assert!(!home.join(name(&[6; 64])).try_exists()?);
        assert!(occupied(&home, &[6; 64]).is_err());
        Ok(())
    }

    #[test]
    fn enrollment_conflict_never_publishes_a_slot_or_releases_local_inputs() {
        let tmp = tempfile::tempdir().unwrap();
        let [a, b, common] = ["a", "b", "shared"].map(|s| tmp.path().join(s));
        let book = initialize(&common, 2).unwrap().book;
        for p in [&a, &b] {
            hold(p, 7, 8, Mode::Fresh).unwrap();
        }
        assert!(!join(&a, &common, book, 0).unwrap());
        assert!(join(&b, &common, book, 1).is_err());
        assert!(member(&common, 1).unwrap().is_none());
        assert!(join(&tmp.path().join("replacement"), &common, book, 1).is_err());
        for p in [&a, &b] {
            assert!(p.join(name(&[8; 64])).exists());
            assert!(hold(p, 9, 10, Mode::Fresh).is_err());
        }
    }
    #[test]
    fn enrollment_cannot_race_preparation_and_interrupted_pin_stays_frozen() {
        let tmp = tempfile::tempdir().unwrap();
        let [a, common] = ["a", "shared"].map(|s| tmp.path().join(s));
        let book = initialize(&common, 2).unwrap().book;
        let pending = prepare(&a, [1; 64], &[[2; 64]], Mode::Fresh).unwrap();
        assert!(join(&a, &common, book, 0).is_err());
        pending.commit().unwrap();
        private(&a.join(PIN)).unwrap();
        assert!(hold(&a, 4, 3, Mode::Fresh).is_err());
        assert!(!join(&a, &common, book, 0).unwrap());
    }
}
