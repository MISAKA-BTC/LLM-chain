//! One-time enrollment for trusted Unix clients using the same private,
//! durable POSIX volume. Every participant must stop older writers first.
//! There is intentionally no detach, slot reassignment or timeout release.
use super::*;
use kaspa_consensus_core::Hash64;
use serde::{Deserialize, Serialize};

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
}

pub(super) struct Target {
    pub(super) path: PathBuf,
    pub(super) guard: File,
    member: Hash64,
}
fn scoped(member: Hash64, owner: [u8; 64]) -> [u8; 64] {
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
fn ready(pin: &Pin) -> io::Result<bool> {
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
    if !ready(&pin)? {
        return Err(waiting());
    }
    guard.sync_all()?;
    Ok(Some(Target { path: pin.path, guard, member: pin.member }))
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
    let preflight = |directories: &[PathBuf]| -> io::Result<()> {
        let report = index::repair_exclusive(root)?;
        payment_store::verify(root, directories)?;
        if report.protected_saves != 0 {
            for item in fs::read_dir(root)? {
                if item?.path().extension().is_some_and(|s| s == "wallet-saving") {
                    return Err(io::Error::other("protected payment has no verified journal; restore its original wallet directory"));
                }
            }
        }
        Ok(())
    };
    let pin = match previous {
        Some(pin) if pin.path == path && pin.header == header && pin.slot == slot && pin.member != Hash64::default()
            && pin.wallet_directories == wallet_directories => {
                if joining.is_some_and(|id| id != pin.member) {
                    return Err(invalid());
                }
                if slot_owner.is_none() {
                    preflight(&wallet_directories)?;
                }
                pin
            }
        None if joining.is_none() => {
            standalone(root)?;
            // Verify before freezing, so legacy wallets can still perform
            // their selected-history migration. The home lock blocks saves.
            preflight(&wallet_directories)?;
            let pin = Pin { path, header, slot, member: random_id()?, wallet_directories };
            if serde_json::to_vec(&pin)?.len() > 16384 {
                return Err(invalid());
            }
            private(&frozen)?;
            local.sync_all()?;
            put(&frozen, "pin.json", &pin)?;
            pin
        }
        _ => return Err(invalid()),
    };
    local.sync_all()?;
    existing(&frozen)?.sync_all()?;
    check_pin(root, true)?;
    if joining.is_none() {
        put(&pin.path, &claim, &pin.member)?;
    }
    shared.sync_all()?;
    // Once every slot is published the shared volume is authoritative.
    // Never copy a stale pre-enrollment hold back after a wallet rejection.
    if slot_owner.is_some() && ready(&pin)? {
        return Ok(true);
    }
    let mode = if slot_owner.is_some() { Mode::Held } else { Mode::LegacyReplay };
    if slot_owner.is_none() {
        let accounts = account_slots(root.parent().ok_or_else(invalid)?)?;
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
    if slot_owner.is_none() {
        put(&pin.path, &format!("member-{slot}"), &pin.member)?;
    }
    shared.sync_all()?;
    ready(&pin)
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
        if label == PIN || (label == index::DIR || label.starts_with("lock-")) && entry.file_type()?.is_dir() {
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
