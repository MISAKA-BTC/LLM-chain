//! Local reservation keys are independent of the selected parent and outbox.
//! Only the exact journal can resume. Reorg, deadline expiry and a missing RPC
//! receipt cannot by themselves release a possibly signed payment.
use super::{error, signing_journal::digest};
use crate::CliError;
use kaspa_consensus_core::{Hash64, tx::TransactionOutpoint};
use std::path::Path;
use misaka_input_reservations::shared::RequiredHold;

pub(super) fn root() -> Result<std::path::PathBuf, CliError> {
    misaka_input_reservations::root().map_err(error)
}

pub(super) fn prepare(
    genesis: Hash64,
    journal: &Path,
    assignment: Hash64,
    miner_slot: Option<u64>,
    terms: impl serde::Serialize,
    inputs: impl IntoIterator<Item = TransactionOutpoint>,
    resume: impl Into<super::grant_book::Mode>,
) -> Result<super::grant_book::Preparation, CliError> {
    let root = root()?;
    prepare_at(&root, genesis, journal, assignment, miner_slot, terms, inputs, resume)
}

pub(super) fn prepare_at(
    root: &Path,
    genesis: Hash64,
    journal: &Path,
    assignment: Hash64,
    miner_slot: Option<u64>,
    terms: impl serde::Serialize,
    inputs: impl IntoIterator<Item = TransactionOutpoint>,
    resume: impl Into<super::grant_book::Mode>,
) -> Result<super::grant_book::Preparation, CliError> {
    inventory(genesis, journal, assignment, miner_slot, terms, inputs)?
        .prepare(root, resume.into()).map_err(error)
}

fn inventory(
    genesis: Hash64, journal: &Path, assignment: Hash64, miner_slot: Option<u64>,
    terms: impl serde::Serialize, inputs: impl IntoIterator<Item = TransactionOutpoint>,
) -> Result<RequiredHold, CliError> {
    let directory = journal.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let path = directory.canonicalize().map_err(error)?.join(journal.file_name().ok_or_else(|| error("missing EXEC journal name"))?);
    let mut keys = inputs.into_iter().map(|input| misaka_input_reservations::input_key(genesis, input).map_err(error)).collect::<Result<Vec<_>, _>>()?;
    if keys.is_empty() {
        return Err(error("empty EXEC payment inventory"));
    }
    // A producer represents the whole shared close, never each miner's
    // already signed draft. Slots of independent miners can run concurrently.
    keys.push(assignment_slot(genesis, assignment, miner_slot)?);
    keys.sort_unstable_by_key(|key| key.as_bytes());
    let owner = digest(&("EXEC/inventory/v1", genesis, path.as_os_str().as_encoded_bytes(), terms, &keys))?;
    Ok(RequiredHold { owner, keys })
}

fn assignment_slot(genesis: Hash64, assignment: Hash64, miner_slot: Option<u64>) -> Result<Hash64, CliError> {
    digest(&("EXEC/assignment/v1", genesis, assignment, miner_slot))
}

fn client_assignment(purpose: &str, operation: Hash64) -> Result<Hash64, CliError> {
    digest(&("client-assignment-v1", purpose, operation))
}

pub(super) fn client_slot(genesis: Hash64, purpose: &str, operation: Hash64) -> Result<Hash64, CliError> {
    assignment_slot(genesis, client_assignment(purpose, operation)?, None)
}

fn held_at(root: &Path, genesis: Hash64, point: TransactionOutpoint) -> Result<bool, CliError> {
    let key = misaka_input_reservations::input_key(genesis, point).map_err(error)?;
    super::grant_book::occupied(root, &key.as_bytes()).map_err(error)
}

pub(crate) fn held(genesis: Hash64, point: TransactionOutpoint) -> Result<bool, CliError> {
    held_at(&root()?, genesis, point)
}

// Different purposes cannot share a slot. All purposes *do* share input keys.
// A resumed client never takes the legacy migration path.
pub(crate) fn client_grant(
    genesis: Hash64, journal: &Path, purpose: &str, operation: Hash64, binding: Hash64,
    inputs: impl IntoIterator<Item = TransactionOutpoint>, restoring: bool,
) -> Result<(), CliError> {
    use super::grant_book::Mode;
    let mode = if restoring { Mode::Held } else { Mode::Fresh };
    client_hold(genesis, journal, purpose, operation, binding, inputs)?
        .prepare(&root()?, mode).and_then(|prepared| prepared.commit()).map_err(error)
}

/// Use exactly the same journal path, assignment and key order for a
/// strict read, enrollment and the original reservation.
pub(crate) fn client_held(
    genesis: Hash64, journal: &Path, purpose: &str, operation: Hash64, binding: Hash64,
    inputs: impl IntoIterator<Item = TransactionOutpoint>,
) -> crate::CliResult {
    client_hold(genesis, journal, purpose, operation, binding, inputs)?.verify(&root()?).map_err(error)
}

pub(crate) fn client_hold(
    genesis: Hash64, journal: &Path, purpose: &str, operation: Hash64, binding: Hash64,
    inputs: impl IntoIterator<Item = TransactionOutpoint>,
) -> Result<RequiredHold, CliError> {
    let assignment = client_assignment(purpose, operation)?;
    inventory(genesis, journal, assignment, None, binding, inputs)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_payout_protects_fees_nonce_and_escrow_as_one_hold() {
        use super::super::grant_book::Mode;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("book");
        let h = Hash64::from_u64_word;
        let points = [1,2,3,4].map(|i|TransactionOutpoint::new(h(i),0));
        let hold = |nonce, binding, points:Vec<_>, mode| {
            prepare_at(&root,h(10),&tmp.path().join("p2"),h(nonce),None,h(binding),points,mode)
                .and_then(|p|p.commit().map_err(error))
        };
        for _ in 0..2 { hold(5,6,points.to_vec(),Mode::LegacyReplay).unwrap(); }
        for p in points {
            assert!(held_at(&root,h(10),p).unwrap());
            assert!(hold(7,8,vec![p],Mode::Fresh).is_err());
        }
        assert!(hold(5,9,vec![TransactionOutpoint::new(h(11),0)],Mode::Fresh).is_err());
        assert!(hold(5,8,points.to_vec(),Mode::LegacyReplay).is_err());
        assert!(hold(5,8,points.to_vec(),Mode::Held).is_err());
    }

    #[test]
    fn client_input_hold_survives_reopen_and_blocks_other_purposes() {
        use super::super::grant_book::Mode;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("book");
        let h = Hash64::from_u64_word;
        let point = TransactionOutpoint::new(h(44), 2);
        let reserve = |slot, mode| prepare_at(&root,h(1),&tmp.path().join("client"),h(slot),None,h(5),[point],mode)
            .and_then(|p|p.commit().map_err(error));
        assert_eq!(misaka_input_reservations::input_key(h(1), point).unwrap(), digest(&("EXEC/input/v1",h(1),point)).unwrap());
        assert!(!held_at(&root,h(1),point).unwrap());
        assert!(reserve(9,Mode::Held).is_err());
        reserve(9,Mode::Fresh).unwrap();
        assert!(held_at(&root,h(1),point).unwrap());
        assert!(!held_at(&root,h(2),point).unwrap());
        assert!(reserve(10,Mode::Fresh).is_err());
        assert!(reserve(10,Mode::Held).is_err());
        reserve(9,Mode::Held).unwrap();
    }

    #[test]
    fn independent_outboxes_share_grants_only_in_the_same_network() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("book");
        let h = Hash64::from_u64_word;
        let point = |n| TransactionOutpoint::new(h(n), 0);
        let reserve = |genesis, name: &str, slot, tip, inputs: [u64; 2], resume| {
            prepare_at(&root, h(genesis), &tmp.path().join(name), h(14), slot, h(tip), inputs.map(point), resume)
                .and_then(|prepared| prepared.commit().map_err(error))
        };
        reserve(3, "miner", Some(0), 5, [1, 2], false).unwrap();
        reserve(3, "miner", Some(0), 5, [2, 1], true).unwrap();
        assert!(reserve(3, "miner", Some(0), 6, [1, 2], true).is_err());
        assert!(reserve(3, "other", Some(0), 5, [3, 4], false).is_err());
        assert!(reserve(3, "producer", None, 5, [4, 2], false).is_err());
        reserve(3, "producer", None, 5, [3, 4], false).unwrap();
        reserve(3, "other", Some(1), 5, [5, 6], false).unwrap();
        reserve(4, "other", Some(0), 5, [1, 2], false).unwrap();
    }
}
