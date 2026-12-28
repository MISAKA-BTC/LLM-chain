//! The supplemental roster never replaces an original member or hold.
//! The home lock fences standalone appends. The book lock fences every
//! member (including old wallet paths) during a coordinated conversion.
use super::*;
use kaspa_consensus_core::tx::TransactionOutpoint;
use std::os::unix::ffi::OsStrExt;
pub(super) mod sealed;

const ROOT: &str = "resident-root-v1-";
const FREEZE: &str = "resident-inventory-v1.json";
const BARRIER: &str = "resident-enrollment-v1";
const SEALED: &str = "resident-ready-v1";
const LIMIT: usize = 192;

fn digest(bytes: &[u8]) -> Hash64 {
    Hash64::from_bytes(*blake2b_simd::blake2b(bytes).as_array())
}

pub struct ResidentInventory {
    pub root: PathBuf,
    pub genesis: Hash64,
    pub policy: Hash64,
    pub groups: Vec<RequiredHold>,
}

/// Shared wire identity with the resident's original physical reservation.
/// The file digest binds order and fields outside the signed input list.
pub fn resident_hold(
    genesis: Hash64,
    policy: Hash64,
    index: usize,
    record: Hash64,
    inputs: &[(TransactionOutpoint, Hash64, Hash64)],
) -> io::Result<RequiredHold> {
    if inputs.is_empty() || inputs.len() > 64 || [genesis, policy, record].contains(&Hash64::default()) {
        return Err(invalid());
    }
    let mut keys = Vec::new();
    let mut actions = BTreeSet::new();
    for &(point, action, binding) in inputs {
        if action == Hash64::default() || binding == Hash64::default() {
            return Err(invalid());
        }
        keys.push(input_key(genesis, point)?);
        actions.insert(action);
    }
    for (offset, action) in actions.iter().enumerate() {
        let slot = u64::try_from(index.checked_add(offset).ok_or_else(invalid)?).map_err(|_| invalid())?;
        keys.push(digest(&borsh::to_vec(&(b"MISAKA/resident-slot/v1", genesis, policy, slot))?));
        keys.push(digest(&borsh::to_vec(&(b"MISAKA/resident-action/v1", genesis, policy, action))?));
    }
    keys.sort_unstable_by_key(|k| k.as_bytes());
    if keys.windows(2).any(|w| w[0] == w[1]) {
        return Err(invalid());
    }
    let owner = digest(&borsh::to_vec(&(b"MISAKA/resident-inputs/v1", genesis, policy, record, &keys))?);
    Ok(RequiredHold { owner, keys })
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Ord, PartialOrd)]
#[serde(deny_unknown_fields)]
pub(super) struct Directory {
    path: PathBuf,
    dev: u64,
    ino: u64,
}

impl Directory {
    fn read(root: &Path) -> io::Result<Self> {
        let meta = root.symlink_metadata()?;
        if !meta.is_dir() {
            return Err(invalid());
        }
        let path = root.canonicalize()?;
        let current = path.symlink_metadata()?;
        if (current.dev(), current.ino()) != (meta.dev(), meta.ino()) {
            return Err(waiting());
        }
        Ok(Self { path, dev: meta.dev(), ino: meta.ino() })
    }
    fn key(&self) -> String {
        format!("{ROOT}{}", digest(self.path.as_os_str().as_bytes()))
    }
    fn check(&self) -> io::Result<()> {
        if Self::read(&self.path)? != *self {
            return Err(waiting());
        }
        Ok(())
    }
}

pub(super) fn same_dir(file: &File, path: &Path) -> io::Result<()> {
    let pinned = file.metadata()?;
    let live = existing(path)?.metadata()?;
    if (pinned.dev(), pinned.ino()) != (live.dev(), live.ino()) {
        return Err(waiting());
    }
    Ok(())
}

// Two local links distinguish an absent root from one missing record.
// A stopped writer can finish its own registration before any append.
fn registered(home: &Path, dir: &Directory, install: bool) -> io::Result<()> {
    let key = dir.key();
    let primary = home.join(&key);
    let witness = home.join(format!("{key}.pin"));
    if install {
        if get::<Directory>(&primary)?.is_none() {
            match witness.symlink_metadata() {
                Err(e) if e.kind() == ErrorKind::NotFound => (),
                Err(e) => return Err(e),
                Ok(_) => return Err(invalid()),
            }
            match put(home, &key, dir) {
                Err(e) if e.kind() == ErrorKind::AlreadyExists => (),
                other => other?,
            }
        }
        match fs::hard_link(&primary, &witness) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => (),
            other => other?,
        }
    }
    let a = primary.symlink_metadata()?;
    let b = witness.symlink_metadata()?;
    if (a.dev(), a.ino(), a.nlink()) != (b.dev(), b.ino(), 2) || get::<Directory>(&primary)?.as_ref() != Some(dir) {
        return Err(invalid());
    }
    dir.check()
}

/// Keep this descriptor alive until the standalone append and its sync end.
pub fn resident_guard(home: &Path, root: &Path) -> io::Result<File> {
    let guard = private(home)?;
    lock(&guard, libc::LOCK_SH)?;
    standalone(home)?;
    for child in [PIN, HEADER] {
        match home.join(child).symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => (),
            Err(e) => return Err(e),
            Ok(_) => return Err(waiting()),
        }
    }
    let dir = Directory::read(root)?;
    if dir.path == home.canonicalize()? {
        return Err(invalid());
    }
    registered(home, &dir, true)?;
    guard.sync_all()?;
    same_dir(&guard, home)?;
    Ok(guard)
}

pub(super) fn registration(label: &str) -> bool {
    label.starts_with(ROOT)
}

fn check_registered(home: &Path, dirs: &BTreeSet<Directory>) -> io::Result<()> {
    for entry in fs::read_dir(home)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(label) = name.to_str().filter(|s| registration(s)) else { continue };
        let dir = get::<Directory>(&entry.path())?.ok_or_else(invalid)?;
        if label.strip_suffix(".pin").unwrap_or(label) != dir.key() || !dirs.contains(&dir) {
            return Err(invalid());
        }
        registered(home, &dir, false)?;
    }
    Ok(())
}

fn prefix(groups: &[RequiredHold]) -> io::Result<Hash64> {
    let mut hash = blake2b_simd::State::new();
    hash.update(b"MISAKA/resident-prefix/v1");
    for g in groups {
        if g.owner == Hash64::default()
            || g.keys.is_empty()
            || g.keys.len() > LIMIT
            || g.keys.windows(2).any(|k| k[0].as_bytes() >= k[1].as_bytes())
        {
            return Err(invalid());
        }
        hash.update(&borsh::to_vec(&(g.owner, &g.keys))?);
    }
    Ok(Hash64::from_bytes(*hash.finalize().as_array()))
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Row {
    root: Directory,
    genesis: Hash64,
    policy: Hash64,
    count: usize,
    prefix: Hash64,
}

impl Row {
    fn check(&self, groups: &[RequiredHold], append: bool) -> io::Result<()> {
        if !append && groups.len() != self.count || prefix(groups.get(..self.count).ok_or_else(invalid)?)? != self.prefix {
            return Err(invalid());
        }
        self.root.check()
    }
    // Claim the policy itself, including an empty policy. Otherwise two
    // roots could allocate disjoint journal slots under a single cap.
    fn policy_hold(&self) -> io::Result<RequiredHold> {
        let key = digest(&borsh::to_vec(&(b"MISAKA/resident-policy/v1", self.genesis, self.policy))?);
        Ok(RequiredHold { owner: key, keys: vec![key] })
    }
    fn path(&self) -> PathBuf {
        self.root.path.join(format!("resident-shared-inputs-v1-{}", self.policy))
    }

    fn pin(&self, id: Hash64, install: bool) -> io::Result<()> {
        let path = self.path();
        if install && record(&path)?.is_none() {
            let mut tmp = tempfile::NamedTempFile::new_in(&self.root.path)?;
            tmp.write_all(id.as_byte_slice())?;
            tmp.as_file().sync_all()?;
            tmp.persist_noclobber(&path).map_err(|e| e.error)?;
        }
        if record(&path)?.ok_or_else(waiting)?.1 != id.as_bytes() {
            return Err(invalid());
        }
        if install {
            File::open(&self.root.path)?.sync_all()?;
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Freeze {
    member: Hash64,
    home: Directory,
    volume: Directory,
    rows: Vec<Row>,
}

impl Freeze {
    fn digest(&self) -> io::Result<Hash64> {
        Ok(digest(&serde_json::to_vec(self)?))
    }
    fn check(&self, home: &Path, pin: &Pin) -> io::Result<()> {
        if self.member != pin.member || self.home != Directory::read(home)? || self.volume != Directory::read(&pin.path)? {
            return Err(waiting());
        }
        if let Some(expected) = pin.resident_digest
            && self.digest()? != expected
        {
            return Err(waiting());
        }
        Ok(())
    }
}

pub(super) struct Scan {
    freeze: Freeze,
    groups: Vec<Vec<RequiredHold>>,
}

pub(super) fn scan(
    home: &Path,
    pin: &Pin,
    dirs: &BTreeSet<Directory>,
    read: impl Fn(&[PathBuf]) -> io::Result<Vec<ResidentInventory>>,
) -> io::Result<Scan> {
    let paths = dirs.iter().map(|d| d.path.clone()).collect::<Vec<_>>();
    let mut inventory = read(&paths)?;
    inventory.sort_by_key(|row| (row.genesis, row.policy));
    let mut seen = BTreeSet::new();
    let mut covered = BTreeSet::new();
    let mut keys = BTreeSet::new();
    let mut rows = Vec::new();
    let mut groups = Vec::new();
    for r in inventory {
        let d = Directory::read(&r.root)?;
        if !dirs.contains(&d) || !seen.insert((r.genesis, r.policy)) || [r.genesis, r.policy].contains(&Hash64::default()) {
            return Err(invalid());
        }
        covered.insert(d.clone());
        let prefix = prefix(&r.groups)?;
        for group in &r.groups {
            if group.keys.iter().any(|key| !keys.insert(*key)) {
                return Err(invalid());
            }
        }
        let row = Row { root: d, genesis: r.genesis, policy: r.policy, count: r.groups.len(), prefix };
        if record(&row.path())?.is_some_and(|(_, id)| id != member_id(pin).as_bytes()) {
            return Err(waiting());
        }
        rows.push(row);
        groups.push(r.groups);
    }
    let freeze = Freeze { member: pin.member, home: Directory::read(home)?, volume: Directory::read(&pin.path)?, rows };
    if dirs != &covered
        || serde_json::to_vec(dirs)?.len() > MAX_BYTES as usize
        || serde_json::to_vec(&freeze)?.len() > MAX_BYTES as usize
    {
        return Err(invalid());
    }
    Ok(Scan { freeze, groups })
}

const MAX_BYTES: u64 = 2 << 20;

fn load<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    let f = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        result => result?,
    };
    let meta = f.metadata()?;
    if !meta.is_file() || meta.mode() & 0o077 != 0 || meta.uid() != unsafe { libc::geteuid() } || meta.len() > MAX_BYTES {
        return Err(invalid());
    }
    Ok(Some(serde_json::from_reader(f.take(MAX_BYTES + 1)).map_err(|_| invalid())?))
}

fn member_id(pin: &Pin) -> Hash64 {
    Hash64::from_bytes(scoped(pin.member, pin.header.book.as_bytes()))
}
fn receipt(slot: u8) -> String {
    format!("resident-enrolled-{slot}")
}
fn claim(slot: u8) -> String {
    format!("resident-freeze-{slot}")
}

fn bind<T: Serialize + serde::de::DeserializeOwned + PartialEq>(root: &Path, key: &str, value: &T, install: bool) -> io::Result<()> {
    match get::<T>(&root.join(key))? {
        None if install => put(root, key, value),
        Some(saved) if saved == *value => Ok(()),
        _ => Err(waiting()),
    }
}

pub(super) fn validate_paths(home: &Path, book: &Path, roots: &[PathBuf]) -> io::Result<BTreeSet<Directory>> {
    let mut dirs = BTreeSet::new();
    let mut nodes = BTreeSet::new();
    if roots.len() > 64 {
        return Err(invalid());
    }
    for path in roots {
        if !path.is_absolute() {
            return Err(invalid());
        }
        let d = Directory::read(path)?;
        if !nodes.insert((d.dev, d.ino)) || d.path == home.canonicalize()? || d.path.starts_with(book) {
            return Err(invalid());
        }
        dirs.insert(d);
    }
    check_registered(home, &dirs)?;
    Ok(dirs)
}

// The old book and slot IDs stay in force. Before an existing roster can
// gain a resident, freeze all shared writers until every slot has joined
// this second barrier. No stale wallet inventory is mirrored on upgrade.
pub(super) fn stage(
    home: &Path,
    pin: &Pin,
    dirs: BTreeSet<Directory>,
    mut scan: Scan,
) -> io::Result<Scan> {
    let root = home.join(PIN);
    let done = get::<Receipt>(&pin.path.join(receipt(pin.slot)))?;
    let frozen = get::<(Hash64, Hash64)>(&pin.path.join(claim(pin.slot)))?;
    let sealed = get::<Hash64>(&pin.path.join(SEALED))?;
    if sealed.is_some() && done.is_none() || done.is_some_and(|r| Some(r.claim) != frozen) {
        return Err(waiting());
    }
    // A pre-roster pin has no local digest. Make the first shared write
    // the exact slot claim. All readers already reject claims without a
    // barrier. A retry after either write can only finish this inventory.
    let installing = done.is_none() && sealed.is_none();
    if installing {
        scan.freeze.check(home, pin)?;
        bind(&pin.path, &claim(pin.slot), &(pin.member, scan.digest()?), true)?;
        existing(&pin.path)?.sync_all()?;
    }
    bind(&pin.path, BARRIER, &pin.header, installing)?;
    existing(&pin.path)?.sync_all()?;
    let plan = "resident-paths-v1.json";
    match load::<BTreeSet<Directory>>(&root.join(plan))? {
        Some(saved) if saved == dirs => (),
        None if installing && serde_json::to_vec(&dirs)?.len() <= MAX_BYTES as usize => put(&root, plan, &dirs)?,
        _ => return Err(waiting()),
    }
    match load::<Freeze>(&root.join(FREEZE))? {
        Some(old) => {
            old.check(home, pin)?;
            if old.rows.len() != scan.freeze.rows.len() {
                return Err(waiting());
            }
            for ((expected, actual), groups) in old.rows.iter().zip(&scan.freeze.rows).zip(&scan.groups) {
                if (expected.genesis, expected.policy, &expected.root) != (actual.genesis, actual.policy, &actual.root) {
                    return Err(invalid());
                }
                expected.check(groups, sealed.is_some())?;
            }
            scan.freeze = old;
        }
        None if installing && serde_json::to_vec(&scan.freeze)?.len() <= MAX_BYTES as usize => put(&root, FREEZE, &scan.freeze)?,
        _ => return Err(waiting()),
    }
    existing(&root)?.sync_all()?;
    let key = (pin.member, scan.freeze.digest()?);
    bind(&pin.path, &claim(pin.slot), &key, false)?;
    existing(&pin.path)?.sync_all()?;
    Ok(scan)
}

fn secure(group: &RequiredHold, pin: &Pin, install: bool) -> io::Result<()> {
    let owner = scoped(pin.member, group.owner.as_bytes());
    if install {
        let keys = group.keys.iter().copied().map(Hash64::as_bytes).collect::<Vec<_>>();
        prepare_inner(&pin.path, owner, &keys, Mode::LegacyReplay)?.commit()?;
    }
    if !index::indexed(&pin.path, &owner)? {
        return Err(invalid());
    }
    group.verify_bounded(&pin.path, owner, LIMIT)
}

// Only scoped grant IDs leave this home. The authenticated index supplies
// the keys. The last member checks all previously accepted groups again
// before opening the book, even if earlier clients have disconnected.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Receipt {
    claim: (Hash64, Hash64),
    count: u64,
    digest: Hash64,
}

fn members(slot: u8) -> String {
    format!("resident-owners-{slot}")
}

fn update(hash: &mut blake2b_simd::State, owner: &[u8; 64], keys: &[Hash64]) -> io::Result<()> {
    hash.update(owner).update(&borsh::to_vec(&keys)?);
    Ok(())
}

impl Receipt {
    fn verify(&self, path: &Path, slot: u8) -> io::Result<()> {
        self.visit(path, slot, |grant| grant.verify_bounded(path, grant.owner.as_bytes(), LIMIT))
    }

    fn visit(&self, path: &Path, slot: u8, mut checked: impl FnMut(&RequiredHold) -> io::Result<()>) -> io::Result<()> {
        let file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path.join(members(slot)))?;
        let meta = file.metadata()?;
        if !meta.is_file()
            || meta.mode() & 0o077 != 0
            || meta.uid() != unsafe { libc::geteuid() }
            || self.count.checked_mul(64) != Some(meta.len())
        {
            return Err(invalid());
        }
        let mut reader = io::BufReader::new(file);
        let mut hash = blake2b_simd::State::new();
        for _ in 0..self.count {
            let mut owner = [0; 64];
            reader.read_exact(&mut owner)?;
            let keys = index::enrollment_keys(path, &owner)?;
            update(&mut hash, &owner, &keys)?;
            if keys.len() > LIMIT {
                return Err(invalid());
            }
            checked(&RequiredHold { owner: Hash64::from_bytes(owner), keys })?;
        }
        if self.digest.as_bytes() != *hash.finalize().as_array() {
            return Err(invalid());
        }
        Ok(())
    }
}

impl Scan {
    pub(super) fn digest(&self) -> io::Result<Hash64> {
        self.freeze.digest()
    }

    // An empty policy can itself conflict with a prior slot. Catch this
    // before pinning a new home to a roster it could never finish joining.
    pub(super) fn check_new_home(&self, home: &Path, pin: &Pin) -> io::Result<()> {
        for (row, groups) in self.freeze.rows.iter().zip(&self.groups) {
            let policy = row.policy_hold()?;
            for group in std::iter::once(&policy).chain(groups) {
                for key in &group.keys {
                    let key = key.as_bytes();
                    if occupied_base(home, &key)? || occupied_at(&pin.path, &key)? {
                        return Err(invalid());
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn import_jobs(&self, home: &Path, pin: &Pin) -> io::Result<()> {
        jobs::enroll(home, &pin.path, pin.member, |genesis, key, action| {
            for (row, groups) in self.freeze.rows.iter().zip(&self.groups) {
                if row.genesis == genesis && jobs::matches_group(genesis, row.policy, key, action, groups)? {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }

    pub(super) fn commit(&self, home: &Path, pin: &Pin) -> io::Result<()> {
        let install = get::<Receipt>(&pin.path.join(receipt(pin.slot)))?.is_none();
        let mut owners = Vec::new();
        let mut hash = blake2b_simd::State::new();
        self.freeze.check(home, pin)?;
        for (row, groups) in self.freeze.rows.iter().zip(&self.groups) {
            row.root.check()?;
            // A pre-existing local pin proves the original groups were
            // already held. Their loss never authorizes recreation.
            let pinned = record(&row.path())?;
            if pinned.as_ref().is_some_and(|(_, id)| *id != member_id(pin).as_bytes()) {
                return Err(waiting());
            }
            let policy = row.policy_hold()?;
            secure(&policy, pin, install)?;
            for group in groups {
                secure(group, pin, install && pinned.is_none())?;
            }
            for group in std::iter::once(&policy).chain(groups.iter().take(row.count)) {
                let owner = scoped(pin.member, group.owner.as_bytes());
                owners.extend_from_slice(&owner);
                update(&mut hash, &owner, &group.keys)?;
            }
        }
        for row in &self.freeze.rows {
            row.root.check()?;
            row.pin(member_id(pin), install)?;
        }
        self.freeze.check(home, pin)?;
        let key = (pin.member, self.freeze.digest()?);
        bind(&pin.path, &claim(pin.slot), &key, false)?;
        let receipt_value =
            Receipt { claim: key, count: (owners.len() / 64) as u64, digest: Hash64::from_bytes(*hash.finalize().as_array()) };
        let source = pin.path.join(members(pin.slot));
        if install && !source.try_exists()? {
            let mut tmp = tempfile::NamedTempFile::new_in(&pin.path)?;
            tmp.write_all(&owners)?;
            tmp.as_file().sync_all()?;
            tmp.persist_noclobber(&source).map_err(|e| e.error)?;
        }
        if install {
            existing(&pin.path)?.sync_all()?;
        }
        receipt_value.verify(&pin.path, pin.slot)?;
        bind(&pin.path, &receipt(pin.slot), &receipt_value, install)
    }
}

fn frozen(home: &Path, pin: &Pin) -> io::Result<Freeze> {
    let frozen: Freeze = load(&home.join(PIN).join(FREEZE))?.ok_or_else(waiting)?;
    frozen.check(home, pin)?;
    let key = (pin.member, frozen.digest()?);
    bind(&pin.path, &claim(pin.slot), &key, false)?;
    if get::<Receipt>(&pin.path.join(receipt(pin.slot)))?.is_none_or(|r| r.claim != key) {
        return Err(waiting());
    }
    Ok(frozen)
}

pub(super) fn unsealed(path: &Path) -> io::Result<bool> {
    Ok(get::<Hash64>(&path.join(SEALED))?.is_none())
}

pub(super) fn legacy(home: &Path, pin: &Pin) -> io::Result<bool> {
    Ok(get::<Header>(&pin.path.join(BARRIER))?.is_none() && ready(home, pin, false)?)
}

pub(super) fn ready(home: &Path, pin: &Pin, install: bool) -> io::Result<bool> {
    let seal = get::<Hash64>(&pin.path.join(SEALED))?;
    if get::<Header>(&pin.path.join(BARRIER))?.is_none() {
        if pin.resident_digest.is_some() || seal.is_some() || load::<Freeze>(&home.join(PIN).join(FREEZE))?.is_some() {
            return Err(waiting());
        }
        for slot in 0..pin.header.homes {
            if get::<Receipt>(&pin.path.join(receipt(slot)))?.is_some()
                || get::<(Hash64, Hash64)>(&pin.path.join(claim(slot)))?.is_some()
            {
                return Err(waiting());
            }
        }
        return Ok(true);
    }
    bind(&pin.path, BARRIER, &pin.header, false)?;
    let mut roster = Vec::new();
    for slot in 0..pin.header.homes {
        let Some(proof) = get::<Receipt>(&pin.path.join(receipt(slot)))? else {
            return if seal.is_some() { Err(waiting()) } else { Ok(false) };
        };
        let key = proof.claim;
        if member(&pin.path, slot)? != Some(key.0) || key.1 == Hash64::default() {
            return Err(invalid());
        }
        bind(&pin.path, &claim(slot), &key, false)?;
        if seal.is_none() && install {
            proof.verify(&pin.path, slot)?;
        }
        roster.push(proof);
    }
    frozen(home, pin)?;
    let expected = digest(&serde_json::to_vec(&(pin.header, &roster))?);
    if seal.is_none() && !install {
        return Ok(false);
    }
    match bind(&pin.path, SEALED, &expected, install) {
        Err(e) if e.kind() == ErrorKind::AlreadyExists => bind(&pin.path, SEALED, &expected, false)?,
        other => other?,
    }
    Ok(true)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResidentStatus {
    Standalone,
    Legacy,
    Joining,
    Ready,
}

/// Read-only classification. A missing witness or replaced volume is an
/// error, never an invitation to restart in standalone mode.
pub fn resident_status(home: &Path) -> io::Result<ResidentStatus> {
    let local = match existing(home) {
        Err(e) if e.kind() == ErrorKind::NotFound => {
            standalone(home)?;
            return Ok(ResidentStatus::Standalone);
        }
        other => other?,
    };
    lock(&local, libc::LOCK_SH)?;
    match existing(&home.join(PIN)) {
        Err(e) if e.kind() == ErrorKind::NotFound => {
            standalone(home)?;
            if home.join(HEADER).try_exists()? {
                return Err(invalid());
            }
            return Ok(ResidentStatus::Standalone);
        }
        other => {
            other?;
        }
    }
    let pin: Pin = get(&home.join(PIN).join("pin.json"))?.ok_or_else(waiting)?;
    check_pin(home, false)?;
    let volume = existing(&pin.path)?;
    lock(&volume, libc::LOCK_SH)?;
    if !super::ready(&pin, false)? || !ready(home, &pin, false)? || get::<(Header, Vec<Hash64>)>(&pin.path.join(ROSTER))?.is_none() {
        return Ok(ResidentStatus::Joining);
    }
    if get::<Header>(&pin.path.join(BARRIER))?.is_none() {
        return Ok(ResidentStatus::Legacy);
    }
    let saved = frozen(home, &pin)?;
    for row in &saved.rows {
        row.root.check()?;
        row.pin(member_id(&pin), false)?;
    }
    for slot in 0..pin.header.homes {
        get::<Receipt>(&pin.path.join(receipt(slot)))?.ok_or_else(waiting)?.verify(&pin.path, slot)?;
    }
    same_dir(&local, home)?;
    same_dir(&volume, &pin.path)?;
    Ok(ResidentStatus::Ready)
}

pub(super) fn check_target(
    home: &Path,
    id: Hash64,
    root: &Path,
    genesis: Hash64,
    policy: Hash64,
    groups: Option<&[RequiredHold]>,
) -> io::Result<()> {
    let pin: Pin = get(&home.join(PIN).join("pin.json"))?.ok_or_else(waiting)?;
    if member_id(&pin) != id {
        return Err(waiting());
    }
    let inventory = frozen(home, &pin)?;
    let root = Directory::read(root)?;
    let row =
        inventory.rows.iter().find(|row| row.genesis == genesis && row.policy == policy && row.root == root).ok_or_else(waiting)?;
    row.pin(id, false)?;
    secure(&row.policy_hold()?, &pin, false)?;
    if let Some(groups) = groups {
        row.check(groups, true)?;
        for group in groups {
            secure(group, &pin, false)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
