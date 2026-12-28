//! Local evidence for payout holds. The home index lets enrollment find
//! previously protected journals, including journals outside the home.
//! Neither a catalog entry nor a legacy seal is a dispatch credential.
use super::*;
use crate::paid_submission::{grant_inventory::client_hold, signing_journal::private_directory};
use misaka_input_reservations::{Mode, shared::RequiredHold};
use std::{collections::{BTreeMap, BTreeSet}, io, os::unix::fs::PermissionsExt};

const CATALOG: &str = ".misaka-payout-holds-v1";

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Entry {
    version: u8,
    directory: PathBuf,
    request: Hash64,
    binding: Hash64,
    legacy: bool,
}

fn home() -> Result<PathBuf, CliError> {
    dirs::home_dir().filter(|p| p.is_absolute()).ok_or_else(|| error("missing payout home"))
}

impl Entry {
    fn new(dir: &Path, request: Hash64, binding: Hash64, legacy: bool) -> Self {
        Self { version:1, directory:dir.to_owned(), request, binding, legacy }
    }

    fn path(&self, home: &Path) -> PathBuf {
        home.join(CATALOG).join(format!("{}.json", self.request))
    }

    fn check(&self, path: &Path) -> Result<bool, CliError> {
        match read::<Self>(path, 16 << 10)? {
            Some(saved) if saved == *self => Ok(true),
            Some(_) => Err(error("payout reservation belongs to another journal, request or original")),
            None => Ok(false),
        }
    }

    fn remember(&self, home: &Path) -> CliResult {
        private_directory(&home.join(CATALOG))?;
        let path = self.path(home);
        if !self.check(&path)? {
            if serde_json::to_vec(self).map_err(error)?.len() > 16 << 10 {
                return Err(error("payout journal path exceeds the catalog bound"));
            }
            write_new_json(&path, self)?;
        }
        Ok(())
    }
}

fn legacy(dir: &Path, plan: Plan, [lock, pay]: [Stage; 2]) -> Result<(Entry, RequiredHold, Option<TransactionOutpoint>), CliError> {
    let req = plan.request;
    let request = req.id().map_err(error)?;
    for suffix in ["route", "lock", "lock-ack", "pay", "pay-ack", "escrow-intent"] {
        let path = dir.join(format!("client-v1-{request}-{suffix}.json"));
        match path.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(error(e)),
            Ok(_) => return Err(error("modern payout evidence exists; preserve and inspect the original route")),
        }
    }
    let identity = |s: Stage| match s {
        Stage::Absent => None,
        Stage::Intent => Some(None),
        Stage::Signed { id, hash, handed_off } => Some(Some((id, hash, handed_off))),
    };
    if lock == Stage::Absent {
        return Err(error("no original payout intent in this journal"));
    }
    let escrow = match lock {
        Stage::Signed { id, .. } => Some(TransactionOutpoint::new(id, 0)),
        _ => None,
    };
    let funding = plan.funding.map(|f| (f.point, f.accepting_block));
    let binding = digest(&("legacy-payout-hold-v1", request, funding, lock == Stage::Intent,
        pay == Stage::Intent, identity(lock), identity(pay)))?;
    let nonce = digest(&("payout-nonce-v1", req.owner, req.policy, req.nonce))?;
    let hold = client_hold(req.genesis, dir, "market-payout", nonce, binding, funding.map(|f| f.0).into_iter().chain(escrow))?;
    Ok((Entry::new(dir, request, binding, true), hold, escrow))
}

fn legacy_path(dir: &Path, request: Hash64) -> PathBuf {
    dir.join(format!("client-v1-{request}-protected.json"))
}

fn protect(home: &Path, root: &Path, entry: &Entry, hold: &RequiredHold) -> Result<bool, CliError> {
    let seal = legacy_path(&entry.directory, entry.request);
    let local = entry.check(&entry.path(home))?;
    let protected = entry.check(&seal)?;
    let replay = local || protected;
    // If either witness survived, no operation may issue another hold.
    // A crash before both witnesses leaves the same deduplicated legacy hold.
    let mode = if replay { Mode::Held } else { Mode::LegacyReplay };
    hold.prepare(root, mode).and_then(|p| p.commit()).map_err(error)?;
    if !protected {
        write_new_json(&seal, entry)?;
    }
    entry.remember(home)?;
    Ok(replay)
}

pub(in crate::market_payout) fn protect_legacy(dir: &Path, book: &Journal, genesis: Hash64) -> Result<serde_json::Value, CliError> {
    let query = book.query(genesis);
    if query.request.genesis != genesis {
        return Err(error("wrong payout genesis"));
    }
    let plan = Plan { request:query.request, funding:query.funding };
    let dir = dir.canonicalize().map_err(error)?;
    let (entry, hold, escrow) = legacy(&dir, plan, book.stages().map_err(error)?)?;
    let replay = protect(&home()?, &misaka_input_reservations::root().map_err(error)?, &entry, &hold)?;
    Ok(serde_json::json!({"requestId":entry.request,"binding":entry.binding,"fundingInputsHeld":3,"nonceHeld":true,
        "escrowHeld":escrow,"verifiedPriorProtection":replay,"registeredForEnrollment":true,
        "resendAuthorized":false,"paymentConfirmed":null,"externalFulfillment":null}))
}

// A new escrow hold must be prepared before installing this marker.
// Existing holds alone cannot authorize a restored pre-handoff journal.
fn prepare_escrow_at(root: &Path, path: &Path, binding: Hash64, hold: &RequiredHold) -> CliResult {
    match read::<Hash64>(path, 4096)? {
        Some(id) if id == binding => {
            if let Ok(held) = hold.prepare(root, Mode::Held) {
                // Also finish the directory sync and inventory publication
                // if the prior process stopped after renaming the hold.
                return held.commit().map_err(error);
            }
            // A crash before commit can leave an abandoned preparation.
            // Fresh may clean it but cannot acquire any existing held input.
            hold.prepare(root, Mode::Fresh).and_then(|p| p.commit()).map_err(error)
        }
        Some(_) => Err(error("payout escrow intent differs from original lock")),
        None => {
            let prepared = hold.prepare(root, Mode::Fresh).map_err(error)?;
            write_new_json(path, &binding)?;
            prepared.commit().map_err(error)
        }
    }
}

fn escrow_binding(route: Route, lock: Hash64, original: Hash64) -> Result<Hash64, CliError> {
    digest(&("payout-escrow-intent-v1", route, lock, original))
}

impl Guard {
    pub(in crate::market_payout) fn prepare_escrow(&self, lock: Hash64, original: Hash64) -> CliResult {
        if !self.check_modern()? || read::<Route>(&self.path("route"), 4096)? != Some(self.route) {
            return Err(error("missing original payout registration"));
        }
        self.original_inputs(true)?;
        let hold = client_hold(self.plan.request.genesis, &self.dir, "market-payout-escrow", self.route.request,
            digest(&self.route)?, [TransactionOutpoint::new(lock, 0)])?;
        prepare_escrow_at(&misaka_input_reservations::root().map_err(error)?, &self.path("escrow-intent"),
            escrow_binding(self.route, lock, original)?, &hold)
    }

    pub(super) fn finish_escrow(&self, lock: Hash64, original: Hash64) -> CliResult {
        let path = self.path("escrow-intent");
        if read::<Hash64>(&path, 4096)? != Some(escrow_binding(self.route, lock, original)?) {
            return Err(error("missing original payout escrow intent"));
        }
        std::fs::remove_file(path).map_err(error)?;
        std::fs::File::open(&self.dir).and_then(|f| f.sync_all()).map_err(error)
    }

    fn modern(&self) -> Result<Entry, CliError> {
        Ok(Entry::new(&self.dir, self.route.request, digest(&self.route)?, false))
    }

    pub(super) fn check_modern(&self) -> Result<bool, CliError> {
        match legacy_path(&self.dir, self.route.request).symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            _ => return Err(error("protected legacy payout cannot issue a dispatch grant")),
        }
        let entry = self.modern()?;
        entry.check(&entry.path(&home()?))
    }

    pub(super) fn remember(&self) -> CliResult {
        self.modern()?.remember(&home()?)
    }
}

pub(super) fn pending_escrow(dir: &Path, request: Hash64, stages: [Stage; 2], route: Option<Route>) -> Result<bool, CliError> {
    let pending = read::<Hash64>(&dir.join(format!("client-v1-{request}-escrow-intent.json")), 4096)?;
    if let Some(binding) = pending {
        let (Some(route), Stage::Signed { id, hash, .. }) = (route, stages[0]) else {
            return Err(error("payout escrow intent lacks its signed original"));
        };
        if binding != escrow_binding(route, id, hash)? || stages[1] != Stage::Absent {
            return Err(error("unrelated payout escrow intent"));
        }
    }
    Ok(pending.is_some())
}

fn holds(dir: &Path, plan: Plan, stages: [Stage; 2], route: Option<Route>, prior: Option<&Entry>)
    -> Result<Vec<RequiredHold>, CliError>
{
    let req = plan.request;
    let request = req.id().map_err(error)?;
    let seal = legacy_path(dir, request);
    let pending = pending_escrow(dir, request, stages, route)?;
    let valid = |entry: &Entry| -> CliResult {
        if prior.is_some_and(|old| old != entry) {
            return Err(error("payout catalog disagrees with original journal"));
        }
        Ok(())
    };
    let Some(route) = route else {
        if stages == [Stage::Absent; 2] && prior.is_none() && seal.symlink_metadata().is_err_and(|e| e.kind()==io::ErrorKind::NotFound) {
            return Ok(vec![]);
        }
        let (entry, hold, _) = legacy(dir, plan, stages)?;
        valid(&entry)?;
        if !entry.check(&seal)? {
            return Err(error("legacy payout protection incomplete; run market-payout protect-inputs on the original home"));
        }
        return Ok(vec![hold]);
    };
    if route.version != 1 || route.request != request || route.readers == Hash64::default()
        || route.funding != digest(&("payout-inputs-v1", plan.funding.map(|f| f.point)))?
        || !seal.symlink_metadata().is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
    {
        return Err(error("inconsistent modern payout route"));
    }
    let binding = digest(&route)?;
    valid(&Entry::new(dir, request, binding, false))?;
    let nonce = digest(&("payout-nonce-v1", req.owner, req.policy, req.nonce))?;
    let mut rows = vec![client_hold(req.genesis, dir, "market-payout", nonce, binding, plan.funding.map(|f| f.point))?];
    if let Stage::Signed { id, handed_off, .. } = stages[0] && (handed_off || pending) {
        rows.push(client_hold(req.genesis, dir, "market-payout-escrow", request, binding, [TransactionOutpoint::new(id, 0)])?);
    }
    Ok(rows)
}

pub(super) fn observation(dir: &Path, plan: Plan, stages: [Stage; 2], route: Option<Route>) -> Result<serde_json::Value, CliError> {
    let request = plan.request.id().map_err(error)?;
    let prior = read::<Entry>(&home()?.join(CATALOG).join(format!("{request}.json")), 16 << 10)?;
    let root = misaka_input_reservations::root().map_err(error)?;
    let known = prior.is_some();
    let (state, registered) = match holds(dir, plan, stages, route, prior.as_ref()) {
        Ok(rows) if rows.is_empty() => ("noOriginalIntent", Some(false)),
        Ok(rows) if rows.iter().all(|row| row.verify(&root).is_ok()) => ("originalHoldsVerified", Some(known)),
        Ok(_) => ("restoreOriginalHolds", Some(known)),
        Err(_) if route.is_none() && !known => ("verifyLegacyProtection", Some(false)),
        Err(_) => ("restoreOriginalCatalogOrRoute", None),
    };
    Ok(serde_json::json!({"state":state,"registeredForEnrollment":registered,
        "originalHoldsVerified":(state == "originalHoldsVerified").then_some(true),"resendAuthorized":false}))
}

pub(crate) fn enrollment_holds(home: &Path, extra: &[PathBuf]) -> Result<Vec<RequiredHold>, CliError> {
    let mut journals = BTreeSet::new();
    for dir in extra {
        let canonical = dir.canonicalize().map_err(error)?;
        if canonical != *dir {
            return Err(error("use the original canonical absolute payout journal path"));
        }
        journals.insert(canonical);
    }
    let mut registered = BTreeMap::new();
    let catalog = home.join(CATALOG);
    match catalog.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Ok(meta) if meta.is_dir() && meta.permissions().mode() & 0o077 == 0 => {
            for item in std::fs::read_dir(catalog).map_err(error)? {
                let path = item.map_err(error)?.path();
                let entry = read::<Entry>(&path, 16 << 10)?.ok_or_else(|| error("missing payout registration"))?;
                if entry.version != 1 || entry.path(home) != path || !entry.directory.is_absolute()
                    || entry.directory.canonicalize().map_err(error)? != entry.directory
                {
                    return Err(error("invalid or relocated payout registration"));
                }
                journals.insert(entry.directory.clone());
                if registered.insert((entry.directory.clone(), entry.request), entry).is_some() {
                    return Err(error("duplicate payout registration"));
                }
            }
        }
        _ => return Err(error("unprotected payout catalog")),
    }
    let mut result = Vec::new();
    for dir in journals {
        let scan = Journal::reservation_inventory(&dir).map_err(error)?;
        for &(plan, stages) in &scan.rows {
            let request = plan.request.id().map_err(error)?;
            let prior = registered.remove(&(dir.clone(), request));
            let path = dir.join(format!("client-v1-{request}-route.json"));
            let route = read::<Route>(&path, 4096)?;
            for (payout, stage) in [false, true].into_iter().zip(stages) {
                shot(&dir, request, payout, stage, route)?;
            }
            result.extend(holds(&dir, plan, stages, route, prior.as_ref())?);
        }
    }
    if !registered.is_empty() {
        return Err(error("original payout request disappeared from its registered journal"));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payout_escrow_preparation_recovers_only_before_handoff_with_the_same_signed_lock() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("book");
        let h = Hash64::from_u64_word;
        let file = temp.path().join(format!("client-v1-{}-escrow-intent.json", h(4)));
        let hold = RequiredHold { owner:h(1), keys:vec![h(2),h(3)] };
        let route = Route { version:1, request:h(4), readers:h(5), funding:h(6) };
        let binding = escrow_binding(route, h(7), h(8)).unwrap();
        // Interruption after the original intent but before commit.
        write_new_json(&file, &binding).unwrap();
        let stages = [Stage::Signed { id:h(7), hash:h(8), handed_off:false }, Stage::Absent];
        assert!(pending_escrow(temp.path(), route.request, stages, Some(route)).unwrap());
        assert!(pending_escrow(temp.path(), route.request, stages, None).is_err());
        assert!(pending_escrow(temp.path(), route.request, [Stage::Absent; 2], Some(route)).is_err());
        prepare_escrow_at(&root, &file, binding, &hold).unwrap();
        hold.verify(&root).unwrap();
        prepare_escrow_at(&root, &file, binding, &hold).unwrap();
        assert!(prepare_escrow_at(&root, &file, escrow_binding(route, h(7), h(9)).unwrap(), &hold).is_err());
        std::fs::remove_file(&file).unwrap();
        assert!(prepare_escrow_at(&root, &file, binding, &hold).is_err());
        assert!(!file.exists());
        let other = RequiredHold { owner:h(12), keys:vec![h(3)] };
        assert!(prepare_escrow_at(&root, &file, h(13), &other).is_err());
        assert!(!file.exists());
        hold.verify(&root).unwrap();
    }

    #[test]
    fn either_legacy_witness_prevents_reissuing_a_lost_hold() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("vault");
        private_directory(&dir).unwrap();
        let root = home.path().join("book");
        let h = Hash64::from_u64_word;
        let entry = Entry::new(&dir, h(1), h(2), true);
        let hold = RequiredHold { owner:h(3), keys:vec![h(4)] };
        assert!(!protect(home.path(), &root, &entry, &hold).unwrap());
        assert!(protect(home.path(), &root, &entry, &hold).unwrap());
        let seal = legacy_path(&dir, entry.request);
        std::fs::remove_file(&seal).unwrap();
        assert!(protect(home.path(), &root, &entry, &hold).unwrap());
        assert!(seal.exists());
        let mut changed = entry.clone();
        changed.binding = h(5);
        assert!(protect(home.path(), &root, &changed, &hold).is_err());
        changed = entry.clone();
        changed.legacy = false;
        assert!(changed.check(&entry.path(home.path())).is_err());
        std::fs::rename(&root, home.path().join("lost")).unwrap();
        std::fs::remove_file(entry.path(home.path())).unwrap();
        assert!(protect(home.path(), &root, &entry, &hold).is_err());
        assert!(!entry.path(home.path()).exists());
        assert!(!root.join(h(4).to_string()).exists());
        entry.remember(home.path()).unwrap();
        std::fs::remove_file(&seal).unwrap();
        assert!(protect(home.path(), &root, &entry, &hold).is_err());
        assert!(!seal.exists());
        assert!(!root.join(h(4).to_string()).exists());
    }

    #[test]
    fn registered_missing_payout_cannot_be_omitted_from_enrollment() {
        let home = tempfile::tempdir().unwrap();
        let h = Hash64::from_u64_word;
        assert!(enrollment_holds(home.path(), &[]).unwrap().is_empty());
        let entry = Entry::new(&home.path().join("missing"), h(2), h(3), true);
        entry.remember(home.path()).unwrap();
        assert!(enrollment_holds(home.path(), &[]).is_err());
        assert!(enrollment_holds(home.path(), &[home.path().join("different")]).is_err());
    }
}
