//! Single-command shared EXEC. Run the ordinary admission review on every
//! invocation. A saved producer fee can be reused only at the same reviewed
//! candidate, with the same drafts and all of its original input holds.
use super::super::{check_new_miner_output, grant_book::Mode, grant_inventory};
use super::{
    error,
    signing_journal::{self, Journal, Step},
};
use crate::CliError;
use kaspa_consensus_core::{Hash64, tx::TransactionOutpoint};
use std::path::{Path, PathBuf};

const NAME: &str = "producer-fee";
const LIMIT: usize = 512 << 10;

fn directory(output: &Path) -> Result<PathBuf, CliError> {
    let parent = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut name = output.file_name().ok_or_else(|| error("missing shared EXEC output name"))?.to_owned();
    name.push(".exec-signatures");
    Ok(parent.join(name))
}

pub(super) fn reserve<T: serde::de::DeserializeOwned>(
    root: &Path,
    output: &Path,
    genesis: Hash64,
    assignment: Hash64,
    scope: Hash64,
    points: &[TransactionOutpoint],
    request: &serde_json::Value,
) -> Result<(Journal, Step<T>), CliError> {
    let binding = signing_journal::digest(&("direct-exec/v1", genesis, assignment, scope, points, request))?;
    let dir = directory(output)?;
    let prior = match dir.symlink_metadata() {
        Ok(meta) if !meta.is_dir() => return Err(error("invalid direct EXEC signing directory")),
        Ok(_) => match dir.join("scope.json").symlink_metadata() {
            Ok(_) => Some(Journal::resume(&dir, binding)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(error(e)),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(error(e)),
    };
    let saved = match &prior {
        Some(journal) => journal.inspect::<T>(NAME, request, LIMIT)?,
        None => None,
    };
    // The tagged owner can never adopt a pre-journal direct close. Such
    // reservations may already have exposed a signature to a payee.
    let mode = if saved.is_some() { Mode::Held } else { Mode::Fresh };
    let prepared = grant_inventory::prepare_at(root, genesis, output, assignment, None, binding, points.iter().copied(), mode)?;
    check_new_miner_output(output)?;
    let journal = match prior {
        Some(j) => j,
        None => Journal::open(&dir, binding)?,
    };
    let step = match saved {
        Some(tx) => Step::Saved(tx),
        None => match journal.begin::<T>(NAME, request, LIMIT)? {
            Step::Fresh(intent) => Step::Fresh(intent),
            Step::Saved(_) => return Err(error("direct EXEC result changed during reservation")),
        },
    };
    // Never give a signer the Fresh token until all holds are durable.
    // No external call occurs under the inventory shard locks.
    prepared.commit().map_err(error)?;
    Ok((journal, step))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(root: &Path, output: &Path, scope: u64) -> Result<(Journal, Step<Vec<u8>>), CliError> {
        let h = Hash64::from_u64_word;
        reserve(
            root,
            output,
            h(1),
            h(2),
            h(scope),
            &[TransactionOutpoint::new(h(4), 0), TransactionOutpoint::new(h(5), 0)],
            &serde_json::json!({"fee":4,"payload":6}),
        )
    }

    #[test]
    fn producer_and_completed_payee_survive_restart_only_with_exact_input_holds() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("inventory");
        let output = tmp.path().join("close");
        let (j, Step::Fresh(token)) = open(&root, &output, 3).unwrap() else { panic!("expected fresh") };
        token.complete(&vec![9u8, 8, 7]).unwrap();
        let request = serde_json::json!({"direction":1});
        let Step::Fresh(reply) = j.begin::<Vec<u8>>("payee-0-reply", &request, 1024).unwrap() else { panic!("expected reply") };
        reply.complete(&vec![6u8, 5]).unwrap();
        drop(j);
        assert!(open(&root, &output, 33).is_err());
        assert!(open(&root, &tmp.path().join("other"), 3).is_err());
        let (j, Step::Saved(tx)) = open(&root, &output, 3).unwrap() else { panic!("must restore") };
        assert_eq!(tx, [9, 8, 7]);
        assert!(matches!(j.begin::<Vec<u8>>("payee-0-reply",&request,1024).unwrap(),Step::Saved(bytes) if bytes==[6,5]));
        std::fs::rename(&root, tmp.path().join("unavailable")).unwrap();
        assert!(open(&root, &output, 3).is_err());
    }

    #[test]
    fn interrupted_fee_never_reissues_a_token_even_for_the_same_owner() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("inventory");
        let output = tmp.path().join("close");
        drop(open(&root, &output, 3).unwrap());
        assert!(open(&root, &output, 3).is_err());
        assert!(open(&root, &tmp.path().join("new-close"), 3).is_err());
    }

    #[test]
    fn old_direct_or_miner_inventory_never_becomes_new_signing_authority() {
        let h = Hash64::from_u64_word;
        for slot in [None, Some(0)] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join("inventory");
            let output = tmp.path().join("close");
            grant_inventory::prepare_at(&root, h(1), &output, h(2), slot, h(3), [TransactionOutpoint::new(h(4), 0)], false)
                .unwrap()
                .commit()
                .unwrap();
            assert!(open(&root, &output, 3).is_err());
            assert!(!directory(&output).unwrap().exists());
        }
    }
}
