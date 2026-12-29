//! One original per genesis, full owner and operation sequence. The parent,
//! transport, candidate bytes and deadline bind the review, not the slot.
mod carrier;
mod delivery;
pub(super) use carrier::CarrierReview;
mod inventory;
mod operations;
pub(super) use operations::list_operations;
pub(in crate::paid_submission) use inventory::{account_fee_holds, account_slots};
mod receipt;
pub use receipt::Receipt;
pub(crate) use receipt::observe_carrier_delivery;
use super::*;
use crate::paid_submission::{
    signing_journal::{Journal, Step, digest, private_directory, read},
    write_new_json,
};
use serde::{Deserialize, Serialize};
use kaspa_consensus_core::pq_accounts::wallet::Authority;
use std::{fs::File, path::Path};

const LIMIT: usize = 4 * MAX_EVM_PAYLOAD_BYTES_PER_DAG_BLOCK + (2 << 20);

#[derive(Serialize, Deserialize, PartialEq, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub(super) enum Kind {
    Carrier(kaspa_consensus_core::pq_accounts::wallet::Authority),
    Possession,
    Call,
}

/// Keep the reviewed authority separate from the current (possibly frozen
/// or rotated) account. It can verify a historical signature, never a new one.
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct CallReview {
    pub(super) authority: Authority,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub(super) recipient: Option<(Hash64, Authority)>,
    pub(super) expires: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) position: Option<migration::Inventory>,
}

impl CallReview {
    fn terms(&self, request: &EvmRequest<'_>, submit: bool, limits: Option<limits::Limits>) -> Result<Hash64, CliError> {
        let terms = (Some(self.authority), request.nonce, self.expires, request.destination, request.value, request.gas_limit,
            request.max_fee.to_string(), request.priority_fee.to_string(), faster_hex::hex_string(request.data), submit);
        let terms = limits::bind(terms, limits);
        match self.recipient {
            Some((owner, policy)) => digest(&(terms, owner, Some(policy))),
            None => digest(&terms),
        }
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Intent {
    // Absent in pre-enrollment journals. Omission preserves their scope digest.
    // v1 pins the sequence. v2 also requires independent prepared bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    slot_hold: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    call_review: Option<CallReview>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    carrier_review: Option<CarrierReview>,
    slot: Hash64,
    kind: Kind,
    evm_endpoint: bool,
    committed_root: Hash64,
    genesis: Hash64,
    owner: Hash64,
    terms: Hash64,
    endpoint: Hash64,
    profile: Hash64,
    selected: Hash64,
    parent: Hash64,
    root: Hash64,
    daa: u64,
}

impl Intent {
    fn hold_ids(&self) -> Result<(Hash64,Hash64),CliError> {
        if self.slot_hold.is_some_and(|v| !matches!(v, 1 | 2)) || [self.owner,self.slot,self.genesis].contains(&Hash64::default()) {
            return Err(error("invalid account operation slot"));
        }
        let key = digest(&("pq-account-sequence-v1",self.genesis,self.owner,self.slot))?;
        let owner = digest(&("pq-account-review-v1",key,digest(self)?))?;
        Ok((owner,key))
    }

    fn hold(&self, fresh:bool) -> CliResult {
        use crate::paid_submission::{grant_book::{self,Mode},grant_inventory};
        let root = grant_inventory::root()?;
        let (owner,key) = self.hold_ids()?;
        let mode = if fresh { Mode::Fresh } else if self.slot_hold.is_some() { Mode::Held } else { Mode::LegacyReplay };
        grant_book::prepare(&root,owner.as_bytes(),&[key.as_bytes()],mode).map_err(error)?.commit().map_err(error)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Opening {
    Fresh,
    Resume,
    ContinueFunding,
}

impl From<bool> for Opening {
    fn from(resume: bool) -> Self {
        if resume { Self::Resume } else { Self::Fresh }
    }
}

pub(super) struct Outbox {
    directory: PathBuf,
    intent: Intent,
    journal: Journal,
    resumed: bool,
}

/// A local copy of the signing result, never a source of dispatch grants.
/// The request and scope remain mandatory even after a crash.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Retained {
    version: u8,
    binding: Hash64,
    hex: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Attempt {
    binding: Hash64,
    selected: Hash64,
    parent: Hash64,
    root: Hash64,
    attempt: u8,
    remaining: u8,
}

fn status(directory: &Path, binding: Hash64) -> Result<&'static str, CliError> {
    let marker = |name: &str| -> Result<bool, CliError> {
        match read::<Hash64>(&directory.join(name), 4096)? {
            Some(id) if id != binding => Err(error("account delivery marker differs from signed bytes")),
            value => Ok(value.is_some()),
        }
    };
    let dispatch = marker("dispatch.json")?;
    let observed = marker("observed-delivery.json")?;
    let attempt = read::<Attempt>(&directory.join("attempt.json"), 4096)?;
    if attempt.as_ref().is_some_and(|a| !dispatch || a.binding != binding || a.attempt != 1 || a.remaining != 0
        || [a.selected, a.parent, a.root].contains(&Hash64::default())) {
        return Err(error("invalid account dispatch attempt"));
    }
    match (marker("ready.json")?, dispatch, marker("ack.json")?) {
        (false, true, true) if attempt.is_some() => Ok("rpc-acknowledged"),
        (_, true, false) => Ok("dispatch-outcome-unknown"),
        (_, false, false) if observed => Ok("dispatch-outcome-unknown"),
        (true, false, false) => Ok("signed-not-dispatched"),
        (false, false, false) => Ok("signed-no-dispatch-evidence"),
        _ => Err(error("inconsistent account delivery markers")),
    }
}

fn claim(directory: &Path, binding: Hash64) -> CliResult {
    let ready = directory.join("ready.json");
    if status(directory, binding)? != "signed-not-dispatched" {
        return Err(error("no unused account dispatch grant; inspect the original packet"));
    }
    // Existing markers, including a crash before RPC, prevent another attempt.
    write_new_json(&directory.join("dispatch.json"), &binding)?;
    std::fs::remove_file(ready).map_err(error)?;
    File::open(directory).and_then(|dir| dir.sync_all()).map_err(error)
}

impl Outbox {
    fn location(genesis: Hash64, owner: Hash64, sequence: impl Serialize) -> Result<(PathBuf, Hash64), CliError> {
        let root = dirs::home_dir().filter(|p| p.is_absolute()).ok_or_else(|| error("missing account journal home"))?
            .join(".misaka-account-v1");
        let slot = digest(&("account-client-v1", genesis, owner, sequence))?;
        Ok((root, slot))
    }

    pub(super) fn recorded(review: &account::Review<'_>, sequence: impl Serialize) -> Result<bool, CliError> {
        let (root, slot) = Self::location(review.node.params.genesis.hash, review.owner, sequence)?;
        match root.join(slot.to_string()).symlink_metadata() {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(error(e)),
        }
    }

    pub(super) async fn open(
        review: &account::Review<'_>, kind: Kind, sequence: impl Serialize, terms: impl Serialize, evm: Option<&str>, opening: impl Into<Opening>,
        call_review: Option<CallReview>, carrier_review: Option<CarrierReview>,
    ) -> Result<Self, CliError> {
        let opening = opening.into();
        let resumed = opening != Opening::Fresh;
        let params = &review.node.params;
        let owner = review.owner;
        let genesis = params.genesis.hash;
        let (root, slot) = Self::location(genesis, owner, sequence)?;
        let endpoint = review.node.client.url().ok_or_else(|| error("missing account endpoint"))?;
        let mut intent = Intent {
            slot_hold:Some(2), call_review, carrier_review, slot, kind, evm_endpoint: evm.is_some(), committed_root: review.view.committed_root,
            genesis, owner, terms: digest(&terms)?, endpoint: digest(&(endpoint, evm))?,
            profile: digest(&(params.net.to_string(), params.consensus_params_id(), params.consensus_schedule_id()))?,
            selected: review.pinned, parent: review.view.parent, root: review.view.state_root, daa: review.daa,
        };
        if serde_json::to_vec(&intent).map_err(error)?.len() > 4096 {
            return Err(error("account review exceeds journal limit"));
        }
        let directory = root.join(slot.to_string());
        let path = directory.join("review.json");
        let journal = if resumed {
            for dir in [&root, &directory] {
                let meta = dir.symlink_metadata().map_err(error)?;
                if !meta.is_dir() || meta.permissions().mode() & 0o077 != 0 {
                    return Err(error("unprotected account journal"));
                }
            }
            let prior = read::<Intent>(&path, 4096)?.ok_or_else(|| error("original account review missing"))?;
            let journal = Journal::resume(&directory, digest(&prior)?)?;
            if opening == Opening::ContinueFunding && (kind != Kind::Possession || prior.slot_hold != Some(2)) {
                return Err(error("legacy or unrelated account review cannot start a new fee signature"));
            }
            if prior.daa > review.daa || (review.launch.falcon.is_none() && prior.selected != review.pinned) {
                return Err(error("account review on an ineligible parent"));
            }
            let (original, header) = selected_carriage(review.node, prior.selected).await?;
            intent.slot_hold = prior.slot_hold;
            if let Some(current) = &mut intent.call_review
                && let Some(position) = current.position
            {
                let model = position.model();
                if !original.state.moe3_legacy_market_migrated(model) || original.state.moe3_legacy_market_pending(model) {
                    return Err(error("original legacy POSITION market was not ready"));
                }
                current.position = position.restore(
                    prior.call_review.and_then(|c| c.position),
                    original.state.model_position(&model, &position.holder),
                    prior.selected == review.pinned,
                )?;
            }
            if prior.call_review.is_none() {
                intent.call_review = None;
            }
            match (&prior.carrier_review, &mut intent.carrier_review) {
                (None, current) => *current = None,
                (Some(old), Some(current)) if old.point.is_none() => current.point = None,
                _ => (),
            }
            intent.selected = prior.selected;
            intent.parent = original.parent;
            intent.root = original.state_root;
            intent.committed_root = original.committed_root;
            intent.daa = header.daa_score;
            if prior != intent {
                return Err(error("original account review, endpoint, contract or request differs"));
            }
            intent.hold(false)?;
            journal
        } else {
            private_directory(&root)?;
            if directory.symlink_metadata().is_ok() {
                return Err(error(format!("account operation {slot} reserved; inspect the original packet before --resume")));
            }
            // No signature stage exists before the account sequence is held,
            // even if another home chose a different fee or RPC endpoint.
            let _writer = review.node.writer()?;
            intent.hold(true)?;
            let journal = Journal::open(&directory, digest(&intent)?)?;
            write_new_json(&path, &intent)?;
            journal
        };
        review.stable().await?;
        Ok(Self { directory, intent, journal, resumed })
    }

    pub(super) fn original(&self) -> (Hash64, Hash64) {
        (self.intent.selected, self.intent.parent)
    }

    pub(super) fn slot(&self) -> Hash64 {
        self.intent.slot
    }

    fn binding(&self, hex: &str) -> Result<Hash64, CliError> {
        digest(&(digest(&self.intent)?, hex))
    }

    fn read_original(&self) -> Result<(Vec<u8>, bool), CliError> {
        let scope = digest(&self.intent)?;
        if read::<Intent>(&self.directory.join("review.json"), 4096)?.as_ref() != Some(&self.intent) {
            return Err(error("account operation lost its original review"));
        }
        let journal = Journal::resume(&self.directory, scope)?;
        let copy = read::<Retained>(&self.directory.join("signed-copy-v1.json"), LIMIT)?;
        let missing = match self.directory.join("signed.completed.json").symlink_metadata() {
            Ok(_) => false,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
            Err(e) => return Err(error(e)),
        };
        let hex = if missing {
            let retained = copy.as_ref().ok_or_else(|| error("account signature unavailable; preserve the original reservation"))?;
            // Require the original stage. Never recreate a lost intent,
            // rewrite a completed stage or treat an invalid one as missing.
            let stage = read::<serde_json::Value>(&self.directory.join("signed.intent.json"), 64 << 10)?;
            if stage != Some(json!({"version":1,"binding":scope,"request":self.intent})) {
                return Err(error("retained account result has no matching signing intent"));
            }
            retained.hex.clone()
        } else {
            journal.inspect::<String>("signed", &self.intent, LIMIT)?
                .ok_or_else(|| error("missing original account signature"))?
        };
        let binding = self.binding(&hex)?;
        if copy.is_some_and(|row| row.version != 1 || row.binding != binding || row.hex != hex) {
            return Err(error("retained account copies differ; preserve both originals"));
        }
        let bytes = decode(&hex)?;
        if bytes.is_empty() || faster_hex::hex_string(&bytes) != hex {
            return Err(error("noncanonical saved account packet"));
        }
        status(&self.directory, binding)?;
        Ok((bytes, missing))
    }

    fn writer(&self) -> Result<File, CliError> {
        let file = File::options().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY).open(&self.directory).map_err(error)?;
        misaka_input_reservations::shared::lock_payment_writer(&file).map_err(|_| error("account operation busy"))?;
        Ok(file)
    }

    pub(super) fn retain(&self, sign: impl FnOnce() -> Result<Vec<u8>, CliError>) -> Result<Vec<u8>, CliError> {
        self.retain_at(&crate::paid_submission::grant_inventory::root()?, sign)
    }

    fn retain_at(&self, root: &Path, sign: impl FnOnce() -> Result<Vec<u8>, CliError>) -> Result<Vec<u8>, CliError> {
        let _guard = self.writer()?;
        if !self.resumed {
            let Step::Fresh(pending) = self.journal.begin::<String>("signed", &self.intent, LIMIT)? else {
                return Err(error("account signature already recorded"));
            };
            if self.intent.slot_hold == Some(2) {
                self.verify_slot_at(root)?;
                if self.has_consumption(root)? || self.fee_verified(root)? == Some(false) {
                    return Err(error("account reservation changed before signing; inspect the original operation"));
                }
            }
            let hex = faster_hex::hex_string(&sign()?);
            let retained = Retained { version:1, binding:self.binding(&hex)?, hex };
            if serde_json::to_vec(&retained).map_err(error)?.len() > LIMIT {
                return Err(error("account signature exceeds the local journal bound"));
            }
            write_new_json(&self.directory.join("signed-copy-v1.json"), &retained)?;
            if self.intent.slot_hold == Some(2) && (self.intent.kind != Kind::Call || self.intent.evm_endpoint) {
                self.prepare_original(root, retained.binding)?;
            }
            if self.intent.kind == Kind::Possession {
                // Only the original signer can create this right. The
                // completed record remains mandatory before it can be used.
                write_new_json(&self.directory.join("funding-ready.json"), &retained.binding)?;
            }
            pending.complete(&retained.hex)?;
        }
        let (raw, recovered) = self.read_original()?;
        if recovered {
            return Err(error(format!("account result retained for receipt only; inspect operation {}", self.slot())));
        }
        Ok(raw)
    }

    // This is a one-use right to start the *first* fee signature. It
    // cannot submit the possession proof or replace a prior fee packet.
    pub(super) fn check_funding(&self, payload: &[u8]) -> CliResult {
        self.check_funding_at(&crate::paid_submission::grant_inventory::root()?, payload)
    }

    fn check_funding_at(&self, root: &Path, payload: &[u8]) -> CliResult {
        let binding = self.binding(&faster_hex::hex_string(payload))?;
        if self.intent.kind != Kind::Possession || self.intent.slot_hold != Some(2)
            || self.dispatch_evidence(root, binding) != Some("prepared")
            || status(&self.directory, binding)? != "signed-no-dispatch-evidence"
            || read::<Hash64>(&self.directory.join("funding-ready.json"), 4096)? != Some(binding)
            || read::<Hash64>(&self.directory.join("funding-claimed.json"), 4096)?.is_some()
        {
            return Err(error("missing or used Falcon fee continuation; inspect the original carrier"));
        }
        self.require_completed(binding)
    }

    pub(super) fn verify_slot(&self) -> CliResult {
        self.verify_slot_at(&crate::paid_submission::grant_inventory::root()?)
    }

    fn verify_slot_at(&self, root: &Path) -> CliResult {
        let (owner, key) = self.intent.hold_ids()?;
        misaka_input_reservations::verify_held(root, owner.as_bytes(), &[key.as_bytes()]).map_err(error)
    }

    pub(super) fn claim_funding(&self, payload: &[u8], carrier: Hash64) -> CliResult {
        self.claim_funding_at(&crate::paid_submission::grant_inventory::root()?, payload, carrier)
    }

    fn claim_funding_at(&self, root: &Path, payload: &[u8], carrier: Hash64) -> CliResult {
        let guard = File::open(&self.directory).map_err(error)?;
        misaka_input_reservations::shared::lock_payment_writer(&guard).map_err(|_| error("Falcon funding busy"))?;
        self.check_funding_at(root, payload)?;
        let binding = self.binding(&faster_hex::hex_string(payload))?;
        self.consume_at(root, digest(&(binding, carrier))?)?;
        write_new_json(&self.directory.join("funding-claimed.json"), &carrier)?;
        std::fs::remove_file(self.directory.join("funding-ready.json")).map_err(error)?;
        guard.sync_all().map_err(error)
    }

    pub(super) fn verify_funding_link(&self, carrier: &Self) -> CliResult {
        let claimed = read::<Hash64>(&self.directory.join("funding-claimed.json"), 4096)?;
        let current = carrier.intent.carrier_review.as_ref().is_some_and(|r| r.point.is_some());
        if self.intent.kind != Kind::Possession || !matches!(carrier.intent.kind, Kind::Carrier(_))
            || (current || claimed.is_some()) && claimed != Some(carrier.slot())
            || read::<Hash64>(&self.directory.join("funding-ready.json"), 4096)?.is_some()
        {
            return Err(error("Falcon registration lacks its original funding link"));
        }
        if let Some(id) = claimed {
            let (payload, _) = self.read_original()?;
            self.check_funding_consumption(self.binding(&faster_hex::hex_string(&payload))?, id)?;
        }
        Ok(())
    }

    fn require_completed(&self, binding: Hash64) -> CliResult {
        let (raw, recovered) = self.read_original()?;
        if recovered || self.binding(&faster_hex::hex_string(&raw))? != binding {
            return Err(error("recovered account original is observation-only; inspect receipt"));
        }
        Ok(())
    }

    pub(super) fn grant(&self, bytes: &[u8]) -> Result<Hash64, CliError> {
        let _guard = self.writer()?;
        if self.intent.kind == Kind::Possession {
            return Err(error("a Falcon possession proof has no dispatch grant"));
        }
        let binding = self.binding(&faster_hex::hex_string(bytes))?;
        if !self.resumed {
            self.require_completed(binding)?;
            write_new_json(&self.directory.join("ready.json"), &binding)?;
        }
        Ok(binding)
    }

    pub(super) fn reserve_input(&self, point: kaspa_consensus_core::tx::TransactionOutpoint, restoring: bool) -> CliResult {
        crate::paid_submission::grant_inventory::client_grant(
            self.intent.genesis, &self.directory, "pq-account-v1", self.intent.slot, digest(&self.intent)?, [point], restoring,
        )
    }

    pub(super) async fn check_input(
        &self, review: &account::Review<'_>, point: kaspa_consensus_core::tx::TransactionOutpoint,
    ) -> CliResult {
        wallet::ordinary_locks::check_node(review.node, None, [point]).await?;
        if !crate::palw_position::reserved_inputs(self.intent.genesis, [point])?.is_empty() {
            return Err(error("account fee reserved by a POSITION operation"));
        }
        self.reserve_input(point, true)
    }

    pub(super) fn delivery(&self, binding: Hash64) -> Result<&'static str, CliError> {
        self.delivery_at(&crate::paid_submission::grant_inventory::root()?, binding)
    }

    pub(super) async fn check_call_history(
        &self, review: &account::Review<'_>, raw: &[u8], binding: Hash64,
    ) -> CliResult {
        if self.intent.kind != Kind::Call || !self.intent.evm_endpoint || self.delivery(binding)? != "signed-not-dispatched" {
            return Err(error("missing unused Falcon delivery grant; inspect the original receipt"));
        }
        if receipt::call_seen(review.node, raw).await? {
            review.stable().await?;
            let guard = File::open(&self.directory).map_err(error)?;
            misaka_input_reservations::shared::lock_payment_writer(&guard).map_err(|_| error("account observation busy"))?;
            self.require_completed(binding)?;
            self.remember_delivery(binding)?;
            return Err(error("signed Falcon call already observed; inspect the original receipt"));
        }
        Ok(())
    }

    // Endpoint-specific comparisons may change after a reorg. The fact
    // that these exact bytes were seen is never a new right to send them.
    fn remember_delivery(&self, binding: Hash64) -> CliResult {
        self.remember_delivery_at(&crate::paid_submission::grant_inventory::root()?, binding)
    }

    fn remember_delivery_at(&self, root: &Path, binding: Hash64) -> CliResult {
        let (original, _) = self.read_original()?;
        if self.binding(&faster_hex::hex_string(&original))? != binding {
            return Err(error("observed delivery differs from saved account bytes"));
        }
        self.retain_consumption(root, binding)?;
        crate::paid_submission::signing_journal::retain(&self.directory.join("observed-delivery.json"), &binding, 4096)?;
        // Retire the unused grant only after the durable observation. A
        // crash on either side of removal must keep the call ineligible.
        match std::fs::remove_file(self.directory.join("ready.json")) {
            Ok(()) => File::open(&self.directory).and_then(|dir| dir.sync_all()).map_err(error),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(error(e)),
        }
    }

    pub(super) fn dispatch(&self, binding: Hash64, review: &account::Review<'_>) -> CliResult {
        let guard = File::open(&self.directory).map_err(error)?;
        misaka_input_reservations::shared::lock_payment_writer(&guard).map_err(|_| error("account dispatch busy"))?;
        self.require_completed(binding)?;
        if self.intent.kind == Kind::Call {
            if !self.intent.evm_endpoint {
                return Err(error("signed export has no Falcon dispatch endpoint"));
            }
            receipt::check_saved_history(&self.directory, binding, self.intent.endpoint)?;
        }
        self.claim_at(&crate::paid_submission::grant_inventory::root()?, binding)?;
        write_new_json(&self.directory.join("attempt.json"), &Attempt {
            binding, selected:review.pinned, root:review.view.state_root, parent:review.view.parent, attempt:1, remaining:0,
        })
    }

    pub(super) fn acknowledge(&self, binding: Hash64) -> CliResult {
        let guard = File::open(&self.directory).map_err(error)?;
        misaka_input_reservations::shared::lock_payment_writer(&guard)
            .map_err(|_| error("account acknowledgement busy; inspect original operation"))?;
        self.require_completed(binding)?;
        let root = crate::paid_submission::grant_inventory::root()?;
        self.verify_slot_at(&root)?;
        if self.dispatch_evidence(&root,binding) != Some("consumed") || self.fee_verified(&root)? == Some(false) {
            return Err(error("account dispatch evidence changed before acknowledgement; inspect the original receipt"));
        }
        let attempt = read::<Attempt>(&self.directory.join("attempt.json"), 4096)?;
        if attempt.is_none_or(|row| row.binding != binding) {
            return Err(error("account acknowledgement lost its original dispatch"));
        }
        write_new_json(&self.directory.join("ack.json"), &binding)
    }
}

pub(super) fn evm_id(raw: &[u8]) -> String {
    use sha3::{Digest, Keccak256};
    format!("0x{}", faster_hex::hex_string(&Keccak256::digest(raw)))
}

pub(super) fn verify_reply(raw: &[u8], reply: &serde_json::Value) -> CliResult {
    if !reply.as_str().is_some_and(|id| id.eq_ignore_ascii_case(&evm_id(raw))) {
        return Err(error("Falcon response differs from the signed transaction; delivery unknown"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_or_consumed_account_grant_never_allows_dispatch() {
        let dir = tempfile::tempdir().unwrap();
        let a = Hash64::from_u64_word(1);
        let b = Hash64::from_u64_word(2);
        assert!(claim(dir.path(), a).is_err());
        write_new_json(&dir.path().join("ready.json"), &a).unwrap();
        assert!(claim(dir.path(), b).is_err());
        assert_eq!(status(dir.path(), a).unwrap(), "signed-not-dispatched");
        claim(dir.path(), a).unwrap();
        assert_eq!(status(dir.path(), a).unwrap(), "dispatch-outcome-unknown");
        assert!(claim(dir.path(), a).is_err());
        std::fs::remove_file(dir.path().join("dispatch.json")).unwrap();
        assert!(claim(dir.path(), a).is_err());
    }

    #[test]
    fn observed_falcon_delivery_blocks_the_original_ready_marker_after_disconnect() {
        let dir = tempfile::tempdir().unwrap();
        let h = Hash64::from_u64_word;
        write_new_json(&dir.path().join("ready.json"), &h(1)).unwrap();
        assert_eq!(status(dir.path(),h(1)).unwrap(), "signed-not-dispatched");
        write_new_json(&dir.path().join("observed-delivery.json"), &h(1)).unwrap();
        assert_eq!(status(dir.path(),h(1)).unwrap(), "dispatch-outcome-unknown");
        assert!(claim(dir.path(),h(1)).is_err());
        assert!(status(dir.path(),h(2)).is_err());
        std::fs::remove_file(dir.path().join("ready.json")).unwrap();
        assert_eq!(status(dir.path(),h(1)).unwrap(), "dispatch-outcome-unknown");
        assert!(claim(dir.path(),h(1)).is_err());
        assert!(!dir.path().join("dispatch.json").exists());
    }

    #[test]
    fn completed_possession_reopens_only_one_fee_stage_and_never_a_dispatch_grant() {
        use misaka_input_reservations::{Mode, prepare};
        let tmp = tempfile::tempdir().unwrap();
        let directory = tmp.path().join("possession");
        let root = tmp.path().join("book");
        let h = Hash64::from_u64_word;
        let intent = Intent {
            slot_hold:Some(2), call_review:None, carrier_review:None, slot:h(1), kind:Kind::Possession, evm_endpoint:false,
            committed_root:h(2), genesis:h(3), owner:h(4), terms:h(5), endpoint:h(6), profile:h(7), selected:h(8), parent:h(9), root:h(10), daa:11,
        };
        let (owner,key) = intent.hold_ids().unwrap();
        let journal = Journal::open(&directory, digest(&intent).unwrap()).unwrap();
        write_new_json(&directory.join("review.json"), &intent).unwrap();
        let mut ledger = Outbox { directory:directory.clone(), intent, journal, resumed:false };
        prepare(&root,owner.as_bytes(),&[key.as_bytes()],Mode::Fresh).unwrap().commit().unwrap();
        let raw = ledger.retain_at(&root, || Ok(vec![3,4])).unwrap();
        assert!(ledger.grant(&raw).is_err());
        ledger.resumed = true;
        assert_eq!(ledger.retain(|| panic!("must reuse possession")).unwrap(), raw);
        let missing = tmp.path().join("missing");
        assert!(ledger.claim_funding_at(&missing,&raw,h(12)).is_err());
        prepare(&missing,owner.as_bytes(),&[key.as_bytes()],Mode::Fresh).unwrap().commit().unwrap();
        assert!(ledger.claim_funding_at(&missing,&raw,h(12)).is_err());
        assert!(ledger.claim_funding_at(&root,&[3,5],h(12)).is_err());
        let stage = directory.join("signed.completed.json");
        let moved = directory.join("held-copy");
        std::fs::rename(&stage,&moved).unwrap();
        assert!(ledger.claim_funding_at(&root,&raw,h(12)).is_err());
        std::fs::rename(&moved,&stage).unwrap();
        ledger.claim_funding_at(&root,&raw,h(12)).unwrap();
        assert!(ledger.claim_funding_at(&root,&raw,h(12)).is_err());
        std::fs::remove_file(directory.join("funding-claimed.json")).unwrap();
        assert!(ledger.claim_funding_at(&root,&raw,h(12)).is_err());
        // Restoring the complete pre-fee directory cannot restore the opportunity.
        let binding = ledger.binding(&faster_hex::hex_string(&raw)).unwrap();
        write_new_json(&directory.join("funding-ready.json"), &binding).unwrap();
        assert!(ledger.claim_funding_at(&root,&raw,h(12)).is_err());
        assert!(ledger.claim_funding_at(&root,&raw,h(13)).is_err());
        assert!(!directory.join("ready.json").exists());
    }

    #[test]
    fn account_restore_never_reinvokes_the_signer_or_renews_an_attempt() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("account");
        let h = Hash64::from_u64_word;
        let intent = Intent {
            slot_hold:None, call_review:None, carrier_review:None, slot:h(1), kind:Kind::Call, evm_endpoint:true, committed_root:h(2), genesis:h(3),
            owner:h(4), terms:h(5), endpoint:h(6), profile:h(7), selected:h(8), parent:h(9), root:h(10), daa:11,
        };
        let (owner,key)=intent.hold_ids().unwrap();
        assert!(serde_json::to_value(&intent).unwrap().get("slot_hold").is_none());
        assert!(serde_json::to_value(&intent).unwrap().get("carrier_review").is_none());
        let mut other=Intent {slot_hold:Some(1), carrier_review:None, ..intent};
        assert_eq!(other.hold_ids().unwrap().1,key);
        other.endpoint=h(90);
        assert_ne!(other.hold_ids().unwrap().0,owner);
        assert_eq!(other.hold_ids().unwrap().1,key);
        other.slot=h(65);
        assert_ne!(other.hold_ids().unwrap().1,key);
        let scope = digest(&intent).unwrap();
        let journal = Journal::open(&dir, scope).unwrap();
        write_new_json(&dir.join("review.json"), &intent).unwrap();
        let ledger = Outbox { directory:dir.clone(), intent, journal, resumed:false };
        let raw = ledger.retain(|| Ok(vec![1, 2, 3])).unwrap();
        let binding = ledger.grant(&raw).unwrap();
        claim(&dir, binding).unwrap();
        write_new_json(&dir.join("attempt.json"), &Attempt {
            binding, selected:h(8), parent:h(9), root:h(10), attempt:1, remaining:0,
        }).unwrap();
        let mut intent = ledger.intent;
        intent.endpoint = h(12);
        assert!(Journal::resume(&dir, digest(&intent).unwrap()).is_err());
        intent.endpoint = h(6);
        intent.genesis = h(13);
        assert!(Journal::resume(&dir, digest(&intent).unwrap()).is_err());
        intent.genesis = h(3);
        let journal = Journal::resume(&dir, digest(&intent).unwrap()).unwrap();
        let restored = Outbox { directory:dir.clone(), intent, journal, resumed:true };
        assert_eq!(restored.retain(|| panic!("unexpected signature")).unwrap(), raw);
        assert_eq!(restored.grant(&raw).unwrap(), binding);
        assert!(claim(&dir, binding).is_err());
        let root = tmp.path().join("book");
        restored.remember_delivery_at(&root, binding).unwrap();
        restored.remember_delivery_at(&root, binding).unwrap();
        assert_eq!(restored.delivery_at(&root, binding).unwrap(), "dispatch-outcome-unknown");
        assert!(restored.remember_delivery_at(&root, h(99)).is_err());
        restored.acknowledge(binding).unwrap();
        assert_eq!(restored.delivery_at(&root, binding).unwrap(), "rpc-acknowledged");
        assert!(claim(&dir, binding).is_err());
    }

    #[test]
    fn restored_terms_bind_full_account_recipient_generation_and_gas() {
        let h = Hash64::from_u64_word;
        let authority = Authority { generation:9_007_199_254_740_993, key_commitment:h(1), dual_required:false, falcon:Some((7,h(2))) };
        let recipient = Authority { generation:5, key_commitment:h(4), dual_required:true, falcon:None };
        let mut saved = CallReview { authority, recipient:Some((h(3),recipient)), expires:u64::MAX - 1, position:None };
        let mut call = EvmRequest {
            nonce:8, destination:Some([7; 20]), value:[8; 32], gas_limit:55_123, max_fee:u128::MAX,
            priority_fee:999, data:&[],
        };
        let terms = (Some(authority), call.nonce, saved.expires, call.destination, call.value, call.gas_limit,
            call.max_fee.to_string(), call.priority_fee.to_string(), String::new(), true);
        let original = digest(&(terms,h(3),Some(recipient))).unwrap();
        assert_eq!(saved.terms(&call,true,None).unwrap(), original);
        assert_ne!(saved.terms(&call,false,None).unwrap(), original);
        saved.recipient.as_mut().unwrap().1.generation += 1;
        assert_ne!(saved.terms(&call,true,None).unwrap(), original);
        saved.recipient = Some((h(3),recipient));
        call.max_fee -= 1;
        assert_ne!(saved.terms(&call,true,None).unwrap(), original);
        call.max_fee += 1;
        saved.authority.generation -= 1;
        assert_ne!(saved.terms(&call,true,None).unwrap(), original);
    }

    #[test]
    fn retained_signature_after_stage_loss_can_only_be_observed() {
        let temp = tempfile::tempdir().unwrap();
        let directory = temp.path().join("account");
        let h = Hash64::from_u64_word;
        let intent = Intent {
            slot_hold:Some(1), call_review:None, carrier_review:None, slot:h(1), kind:Kind::Call, evm_endpoint:true, committed_root:h(2), genesis:h(3),
            owner:h(4), terms:h(5), endpoint:h(6), profile:h(7), selected:h(8), parent:h(9), root:h(10), daa:11,
        };
        let journal = Journal::open(&directory, digest(&intent).unwrap()).unwrap();
        write_new_json(&directory.join("review.json"), &intent).unwrap();
        let mut ledger = Outbox { directory:directory.clone(), intent, journal, resumed:false };
        let raw = ledger.retain(|| Ok(vec![3, 4])).unwrap();
        let binding = ledger.grant(&raw).unwrap();
        ledger.require_completed(binding).unwrap();
        ledger.resumed = true;
        let path = directory.join("signed.completed.json");
        std::fs::remove_file(&path).unwrap();
        assert!(ledger.retain(|| panic!("must not sign")).is_err());
        assert_eq!(ledger.read_original().unwrap(), (raw.clone(), true));
        assert!(ledger.require_completed(binding).is_err());
        assert!(!path.exists());
        std::fs::remove_file(directory.join("ready.json")).unwrap();
        assert_eq!(ledger.grant(&raw).unwrap(), binding);
        assert!(!directory.join("ready.json").exists());
        std::fs::write(&path, b"{").unwrap();
        assert!(ledger.read_original().is_err());
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_file(directory.join("signed.intent.json")).unwrap();
        assert!(ledger.read_original().is_err());
    }

    #[test]
    fn falcon_response_id_must_match_the_exact_original() {
        let raw = b"synthetic call";
        let id = json!(evm_id(raw));
        verify_reply(raw, &id).unwrap();
        assert!(verify_reply(b"another call", &id).is_err());
        assert!(verify_reply(raw, &json!(null)).is_err());
        assert!(verify_reply(raw, &json!("0x")).is_err());
    }
}
