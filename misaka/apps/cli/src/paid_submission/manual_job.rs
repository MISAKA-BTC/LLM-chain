//! Keep manual v2 JobOffer and automatic EXEC spending in the same inventory.
use super::{
    error, grant_inventory, persist_new,
    signing_journal::{Journal, Step, digest},
};
use crate::CliError;
use kaspa_consensus_core::{
    Hash64,
    tx::{Transaction, TransactionOutpoint},
};
use std::{io::Write, path::Path};

mod dispatch;
pub(crate) use dispatch::{Destination, Handoff, purpose, receipt, restore};

const MAX_BYTES: usize = 128 << 10;
const STEP: &str = "job-offer-v2";

// A local witness for the original journal binding, never a dispatch grant.
// Only new mounted reviews retain this file. Its absence on a completed
// journal does not authorize recreating any input from a current quote.
fn witness(output: &Path) -> std::path::PathBuf {
    dispatch::directory(output).join("delivery-inputs-v1.json")
}

pub(crate) fn retain_delivery_inputs(output: &Path, inputs: &impl serde::Serialize) -> Result<(), CliError> {
    super::signing_journal::retain(&witness(output), inputs, MAX_BYTES)
}

pub(crate) fn delivery_inputs<T: serde::de::DeserializeOwned>(output: &Path) -> Result<T, CliError> {
    super::signing_journal::read(&witness(output), MAX_BYTES)?.ok_or_else(|| error("missing original delivery inputs"))
}

pub(crate) fn reviewed_packet(
    output: &Path,
    genesis: Hash64,
    offer: &kaspa_consensus_core::palw_fast_final600::offer::JobOfferV1,
    point: TransactionOutpoint,
    terms: impl serde::Serialize,
) -> Result<Transaction, CliError> {
    let review = offer.review.as_ref().ok_or_else(|| error("missing original Job review contract"))?;
    let inputs = [point, offer.original_fee.input, review.fee_input];
    let binding = digest(&(STEP, genesis, offer.job.id(), offer.cycle_sequence, inputs.as_slice(), terms))?;
    dispatch::reviewed_packet(output, genesis, offer.id(), offer.source_anchor, binding)
}

pub(crate) fn sign_or_restore<const N: usize>(
    output: &Path,
    genesis: Hash64,
    job: Hash64,
    sequence: u64,
    resident: bool,
    inputs: [TransactionOutpoint; N],
    destination: Destination,
    terms: impl serde::Serialize,
    sign: impl FnOnce() -> Result<Transaction, CliError>,
) -> Result<(Transaction, Handoff), CliError> {
    sign_or_restore_checked(output,genesis,job,sequence,resident,inputs,destination,terms,|| Ok(()),sign)
}

pub(crate) fn sign_or_restore_checked<const N: usize, G>(
    output: &Path,
    genesis: Hash64,
    job: Hash64,
    sequence: u64,
    resident: bool,
    inputs: [TransactionOutpoint; N],
    destination: Destination,
    terms: impl serde::Serialize,
    before_intent: impl FnOnce() -> Result<G, CliError>,
    sign: impl FnOnce() -> Result<Transaction, CliError>,
) -> Result<(Transaction, Handoff), CliError> {
    if N == 0 { return Err(error("service carrier requires a reserved fee input")); }
    if !crate::palw_position::reserved_inputs(genesis,inputs)?.is_empty() {
        return Err(error("a service or carrier input belongs to an outstanding POSITION order"));
    }
    let binding = digest(&(STEP, genesis, job, sequence, inputs.as_slice(), terms))?;
    let bytes = retain_packet(&grant_inventory::root()?, output, genesis, job, assignment_slot(resident, sequence),
        inputs, binding, Some(&destination), before_intent, || {
        borsh::to_vec(&sign()?).map_err(error)
    })?;
    let tx: Transaction = borsh::from_slice(&bytes).map_err(error)?;
    if !tx.id_is_current()
        || tx.inputs.len() != 1
        || tx.inputs[0].previous_outpoint != inputs[0]
        || borsh::to_vec(&tx).map_err(error)? != bytes
    {
        return Err(error("retained Job carrier differs from its original payment"));
    }
    Ok((tx, Handoff::new(output, destination, binding, &bytes)?))
}

// A resident assignment is unique by StaticJobV1::id, including across
// committee and sequence changes. Keep the old per-sequence grant for
// pre-resident contracts. The signed binding always includes the sequence.
fn assignment_slot(resident: bool, sequence: u64) -> Option<u64> {
    (!resident).then_some(sequence)
}

#[cfg(test)]
fn retain(
    root: &Path,
    output: &Path,
    genesis: Hash64,
    job: Hash64,
    slot: Option<u64>,
    inputs: [TransactionOutpoint; 3],
    binding: Hash64,
    sign: impl FnOnce() -> Result<Vec<u8>, CliError>,
) -> Result<Vec<u8>, CliError> {
    retain_packet(root, output, genesis, job, slot, inputs, binding, None, || Ok(()), sign)
}

fn retain_packet<const N: usize, G>(
    root: &Path, output: &Path, genesis: Hash64, job: Hash64, slot: Option<u64>,
    inputs: [TransactionOutpoint; N], binding: Hash64, destination: Option<&Destination>,
    before_intent: impl FnOnce() -> Result<G, CliError>,
    sign: impl FnOnce() -> Result<Vec<u8>, CliError>,
) -> Result<Vec<u8>, CliError> {
    let name = dispatch::directory(output);
    let journal = Journal::open(&name, binding)?;
    let saved = journal.inspect::<Vec<u8>>(STEP, &binding, MAX_BYTES * 5)?;
    let exists = match output.symlink_metadata() {
        Ok(metadata) if metadata.is_file() => true,
        Ok(_) => return Err(error("Job output must be a regular file")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(error(e)),
    };
    if exists && saved.is_none() {
        return Err(error("existing Job output has no matching original journal"));
    }
    // Every journal produced by retain_packet reserves before signing. Lost
    // grants must not be repopulated by the legacy EXEC migration path.
    let mode = if saved.is_some() { super::grant_book::Mode::Held } else { super::grant_book::Mode::Fresh };
    let prepared = grant_inventory::prepare_at(root, genesis, output, job, slot, binding, inputs, mode)?;
    let bytes = match saved {
        Some(bytes) => {
            prepared.commit().map_err(error)?;
            bytes
        }
        None => {
            // A failed review must leave neither an uncertain signature
            // intent nor spent inputs. No new consent is needed for readback.
            let _guard = before_intent()?;
            let Step::Fresh(pending) = journal.begin::<Vec<u8>>(STEP, &binding, MAX_BYTES * 5)? else {
                return Err(error("Job journal changed while reserving inputs"));
            };
            if let Some(target) = destination {
                super::write_new_json(&name.join("destination.json"), target)?;
            }
            prepared.commit().map_err(error)?;
            let bytes = sign()?;
            if bytes.len() > MAX_BYTES {
                return Err(error("signed Job carrier exceeds journal bound"));
            }
            pending.complete(&bytes)?;
            if let Some(target) = destination {
                Handoff::new(output, target.clone(), binding, &bytes)?.ready()?;
            }
            bytes
        }
    };
    if exists {
        if crate::natural_target::read_bounded(output, MAX_BYTES)? != bytes {
            return Err(error("existing Job output differs from the original signed bytes"));
        }
    } else {
        persist_new(output, |file| file.write_all(&bytes).map_err(error))?;
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manual_job_recovers_exact_bytes_and_excludes_automatic_workers() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("book");
        let path = tmp.path().join("job");
        let h = Hash64::from_u64_word;
        let inputs = [1, 2, 3].map(|n| TransactionOutpoint::new(h(n), 0));
        let retry = || retain(&root, &path, h(4), h(5), Some(1), inputs, h(6), || panic!("cannot sign again"));
        retain(&root, &path, h(4), h(5), Some(1), inputs, h(6), || Ok(vec![1, 2, 3])).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(retry().unwrap(), vec![1, 2, 3]);
        assert_eq!(retry().unwrap(), vec![1, 2, 3]);
        for input in inputs {
            assert!(grant_inventory::prepare_at(&root, h(4), &tmp.path().join("miner"), h(7), Some(0), h(8), [input], false).is_err());
        }
        std::fs::write(&path, [9]).unwrap();
        assert!(retry().is_err());
        assert!(retain(&root, &path, h(4), h(5), Some(1), inputs, h(7), || panic!()).is_err());
    }

    #[test]
    fn resident_restart_excludes_redraw_even_with_another_carrier_and_fee_inputs() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("book");
        let h = Hash64::from_u64_word;
        let inputs = |base: u64| [0, 1, 2].map(|i| TransactionOutpoint::new(h(base + i), 0));
        let first = tmp.path().join("first");
        let later = tmp.path().join("later");
        retain(&root, &first, h(4), h(5), assignment_slot(true, 1), inputs(1), h(6), || Ok(vec![4])).unwrap();
        std::fs::remove_file(&first).unwrap();
        assert!(retain(&root, &later, h(4), h(5), assignment_slot(true, 2), inputs(10), h(7), || panic!("redraw")).is_err());
        assert_eq!(retain(&root, &first, h(4), h(5), assignment_slot(true, 1), inputs(1), h(6), || panic!("resign")).unwrap(), [4]);
        // Opening the second journal fixed its scope, even though the
        // duplicate assignment was rejected before reserving its inputs.
        let scope = tmp.path().join("later.job-signatures/scope.json");
        let pin = std::fs::read(&scope).unwrap();
        assert!(retain(&root, &later, h(4), h(8), assignment_slot(true, 2), inputs(10), h(9), || panic!("rebound journal")).is_err());
        assert_eq!(std::fs::read(scope).unwrap(), pin);
        assert!(!later.exists());
        // A distinct assignment can use those untouched inputs in its own journal.
        let next = tmp.path().join("next");
        assert_eq!(retain(&root, &next, h(4), h(8), assignment_slot(true, 2), inputs(10), h(9), || Ok(vec![5])).unwrap(), [5]);
        assert_eq!(assignment_slot(false, 2), Some(2));
    }

    #[test]
    fn missing_meter_does_not_burn_a_fresh_intent_or_block_exact_readback() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("book");
        let output = tmp.path().join("job");
        let h = Hash64::from_u64_word;
        let inputs = [1,2,3].map(|n| TransactionOutpoint::new(h(n),0));
        let prepare = |fresh| retain_packet(&root,&output,h(4),h(5),None,inputs,h(6),None,
            || if fresh { Ok(()) } else { Err(error("missing meter")) },
            || { assert!(fresh); Ok(vec![7]) });
        assert!(prepare(false).is_err());
        assert!(!output.exists());
        assert_eq!(prepare(true).unwrap(),[7]);
        assert_eq!(prepare(false).unwrap(),[7]);
        assert!(retain_packet(&root,&output,h(4),h(5),None,inputs,h(8),None,
            || Ok(()), || panic!("wrong binding")).is_err());
    }

    #[test]
    fn manual_job_interrupted_during_signing_cannot_reissue() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("book");
        let path = tmp.path().join("job");
        let h = Hash64::from_u64_word;
        let inputs = [1, 2, 3].map(|n| TransactionOutpoint::new(h(n), 0));
        assert!(retain(&root, &path, h(4), h(5), Some(1), inputs, h(6), || Err(error("interrupted"))).is_err());
        assert!(retain(&root, &path, h(4), h(5), Some(1), inputs, h(6), || panic!()).is_err());
        assert!(!path.exists());
    }
}
