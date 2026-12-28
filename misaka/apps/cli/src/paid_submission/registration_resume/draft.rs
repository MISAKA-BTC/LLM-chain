//! A producer inbox is local to that producer. Losing its response cannot
//! authorize another dispatch, including after a reconnect to the same URL.
use super::{CliError, CliResult, Hash64, Path, PathBuf, SignedStage, attempt_path, error, wallet};
use super::super::{ExecDraftRoute, signing_journal::{digest, read, retain}, write_new_json};
use kaspa_rpc_core::RpcTransaction;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const LIMIT: usize = 4096;

fn destination(node: &wallet::NodeView, route: &ExecDraftRoute) -> Result<Hash64, CliError> {
    let observer = node.client.url().filter(|s| !s.is_empty()).ok_or_else(|| error("missing EXEC observer endpoint"))?;
    let producer = match route {
        ExecDraftRoute::Producer(endpoint) => Some(misaka_endpoints::wrpc_url(endpoint)),
        ExecDraftRoute::ConnectedNode => None,
        ExecDraftRoute::Individual => return Err(error("individual registration has no draft route")),
    };
    digest(&("paid-exec-draft-v1", observer, producer, node.params.consensus_params_id(), node.params.consensus_schedule_id()))
}

// Bind before opening any signing step. Prior reservations can retain their
// old pin byte-for-byte but never acquire a new dispatch right on replay.
pub(in crate::paid_submission) fn bind(
    journal: &Path, pin: &mut Value, node: &wallet::NodeView, route: &ExecDraftRoute, replay: bool,
) -> Result<Option<Hash64>, CliError> {
    bind_to(journal, pin, destination(node, route)?, replay)
}

fn bind_to(journal: &Path, pin: &mut Value, target: Hash64, replay: bool) -> Result<Option<Hash64>, CliError> {
    if replay {
        let prior = read::<Value>(&journal.with_extension("reserved"), LIMIT)?
            .ok_or_else(|| error("missing shared EXEC reservation"))?;
        let Some(saved) = prior["pin"].get("draftDestination") else { return Ok(None) };
        if *saved != json!(target) {
            return Err(error("shared EXEC destination changed after signing reservation"));
        }
    }
    pin["draftDestination"] = json!(target);
    Ok(Some(target))
}

#[derive(Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
struct Permit {
    genesis: Hash64,
    assignment: Hash64,
    slot: u64,
    tip: Hash64,
    parent: Hash64,
    root: Hash64,
    destination: Hash64,
    original: Hash64,
}

pub(super) struct Dispatch {
    path: PathBuf,
    permit: Permit,
}

impl Dispatch {
    fn new(registration: &Path, permit: Permit) -> Self {
        let path = attempt_path(registration, permit.genesis, permit.original, permit.slot).with_extension("draft");
        Self { path, permit }
    }

    fn pending(&self) -> Result<bool, CliError> {
        let ready = read::<Permit>(&self.path, LIMIT)?;
        let sealed = read::<Permit>(&self.path.with_extension("sealed"), LIMIT)?;
        let dispatched = read::<Permit>(&self.path.with_extension("dispatch"), LIMIT)?;
        let received = read::<Permit>(&self.path.with_extension("ack"), LIMIT)?;
        if sealed.as_ref().is_some_and(|p| Some(p) != dispatched.as_ref())
            || received.as_ref().is_some_and(|p| Some(p) != sealed.as_ref())
            || ready.as_ref().zip(dispatched.as_ref()).is_some_and(|(a, b)| a != b)
        {
            return Err(error("shared EXEC dispatch differs from the retained draft"));
        }
        let Some(original) = ready else { return Ok(false) };
        // A different observer may still follow the assignment. It may not
        // use the original endpoint's permission to send.
        Ok(dispatched.is_none() && original == self.permit)
    }

    pub(super) fn begin(&self) -> CliResult {
        if !self.pending()? {
            return Err(error("shared EXEC draft has no unused dispatch permission"));
        }
        // Atomic create, synced before crossing the network boundary.
        write_new_json(&self.path.with_extension("dispatch"), &self.permit)?;
        // Retire the unused permission durably too. A partial restore that
        // loses the dispatch marker cannot make the old grant usable again.
        std::fs::rename(&self.path, self.path.with_extension("sealed")).map_err(error)?;
        std::fs::File::open(super::directory(&self.path)).and_then(|dir| dir.sync_all()).map_err(error)
    }

    pub(super) fn acknowledge(&self) -> CliResult {
        write_new_json(&self.path.with_extension("ack"), &self.permit)
    }
}

pub(in crate::paid_submission) fn prepare(
    registration: &Path, genesis: Hash64, assignment: Hash64, slot: u64, tip: Hash64, parent: Hash64,
    root: Hash64, destination: Hash64, packet: &Value,
) -> CliResult {
    let result = packet.get("result").unwrap_or(packet);
    let wire: Vec<RpcTransaction> = serde_json::from_value(result["transactions"].clone()).map_err(error)?;
    let permit = Permit { genesis, assignment, slot, tip, parent, root, destination, original: digest(&wire)? };
    let dispatch = Dispatch::new(registration, permit);
    retain(&dispatch.path, &dispatch.permit, LIMIT)
}

pub(super) fn pending(
    registration: &Path, assignment: Hash64, slot: u64, stage: &SignedStage, root: Hash64,
    node: &wallet::NodeView, route: &ExecDraftRoute,
) -> Result<Option<Dispatch>, CliError> {
    let permit = Permit {
        genesis: stage.genesis, assignment, slot, tip: stage.pinned_block, parent: stage.source_parent, root,
        destination: destination(node, route)?, original: digest(&stage.transactions)?,
    };
    let dispatch = Dispatch::new(registration, permit);
    Ok(dispatch.pending()?.then_some(dispatch))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prior_reservations_cannot_upgrade_or_change_the_producer() {
        let dir = tempfile::tempdir().unwrap();
        let journal = dir.path().join("draft.json");
        let marker = journal.with_extension("reserved");
        let target = Hash64::from_u64_word(1);
        let mut pin = json!({});
        assert!(bind_to(&journal, &mut pin, target, true).is_err());
        write_new_json(&marker, &json!({"pin":pin})).unwrap();
        assert_eq!(bind_to(&journal, &mut pin, target, true).unwrap(), None);
        assert_eq!(pin, json!({}));
        let new = dir.path().join("new.json");
        assert_eq!(bind_to(&new, &mut pin, target, false).unwrap(), Some(target));
        write_new_json(&new.with_extension("reserved"), &json!({"pin":pin})).unwrap();
        let mut restored = json!({});
        assert!(bind_to(&new, &mut restored, Hash64::from_u64_word(2), true).is_err());
        assert_eq!(bind_to(&new, &mut restored, target, true).unwrap(), Some(target));
        assert_eq!(pin, restored);
    }

    #[test]
    fn draft_is_observation_only_without_a_grant_or_after_an_ambiguous_send() {
        let dir = tempfile::tempdir().unwrap();
        let registration = dir.path().join("registration");
        let h = Hash64::from_u64_word;
        let restore = || Dispatch::new(&registration, Permit {
            genesis: h(1), assignment: h(2), slot: 3, tip: h(4), parent: h(5),
            root: h(6), destination: h(7), original: h(8),
        });
        let first = restore();
        assert!(!first.pending().unwrap());
        retain(&first.path, &first.permit, LIMIT).unwrap();
        let second = restore();
        assert!(second.pending().unwrap());
        first.begin().unwrap();
        assert!(!first.path.try_exists().unwrap());
        assert!(second.begin().is_err());
        assert!(!restore().pending().unwrap());
        first.acknowledge().unwrap();
        assert!(!restore().pending().unwrap());
        std::fs::remove_file(first.path.with_extension("dispatch")).unwrap();
        assert!(restore().pending().is_err());
    }

    #[test]
    fn draft_binds_the_original_route_assignment_and_selected_carriage() {
        let dir = tempfile::tempdir().unwrap();
        let h = Hash64::from_u64_word;
        let mut dispatch = Dispatch::new(&dir.path().join("registration"), Permit {
            genesis: h(1), assignment: h(2), slot: 3, tip: h(4), parent: h(5),
            root: h(6), destination: h(7), original: h(8),
        });
        retain(&dispatch.path, &dispatch.permit, LIMIT).unwrap();
        for change in 0..7 {
            let mut altered = read::<Permit>(&dispatch.path, LIMIT).unwrap().unwrap();
            match change {
                0 => altered.destination = h(9),
                1 => altered.root = h(9),
                2 => altered.assignment = h(9),
                3 => altered.parent = h(9),
                4 => altered.tip = h(9),
                5 => altered.slot = 9,
                _ => altered.original = h(9),
            }
            dispatch.permit = altered;
            assert!(!dispatch.pending().unwrap());
            assert!(dispatch.begin().is_err());
        }
    }
}
