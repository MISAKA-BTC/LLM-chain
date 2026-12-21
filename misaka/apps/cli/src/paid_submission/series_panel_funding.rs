//! The series authority binds the signer list, which names external grants by path.
//! Bind the actual grants separately so v1 authorities and signed packets stay readable.
use super::super::{SignedStage, panel_directions::Signer};
use super::{Assignment, JobGuard, MinerInputs, SeriesAssignment, error, registration_resume, signing_journal};
use crate::{CliError, CliResult};
use kaspa_consensus_core::{Hash64, tx::TransactionOutpoint};
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path};

const FILE: &str = ".miner-series-panel-funding.json";

#[derive(Default)]
pub(super) struct Inventory {
    jobs: Vec<(usize, Vec<Hash64>)>,
    bonds: HashSet<TransactionOutpoint>,
}

impl Inventory {
    pub(super) fn reserve(&mut self, index: usize, signers: Option<&mut [Signer]>) -> CliResult {
        if let Some(group) = signers {
            let pins = group.iter_mut().map(Signer::reserve_funding).collect::<Result<Vec<_>, _>>()?;
            self.jobs.push((index, pins));
            self.bonds.extend(group.iter().map(|signer| signer.bond));
        }
        Ok(())
    }

    pub(super) fn check_bonds(&self, inputs: &HashSet<TransactionOutpoint>) -> CliResult {
        if !inputs.is_disjoint(&self.bonds) {
            return Err(error("finite series uses a PANEL signer bond as a payment input"));
        }
        Ok(())
    }

    /// Read-only inspections check existing reservations without creating one.
    /// The writer calls this under the series lease, before any job may sign.
    pub(super) fn check(&self, root: &Path, manifest: Hash64, persist: bool) -> CliResult {
        if self.jobs.is_empty() {
            return Ok(());
        }
        let path = root.join(FILE);
        let expected = json!({"version":1,"manifest":manifest,"panelFunding":signing_journal::digest(&self.jobs)?});
        if persist {
            signing_journal::retain(&path, &expected, 4096)?;
        } else if signing_journal::read::<Value>(&path, 4096)?.is_some_and(|saved| saved != expected) {
            return Err(error("PANEL funding differs from the retained miner series"));
        }
        Ok(())
    }
}

/// An older outbox can already have consumed an input even without the series
/// funding record. Consult the original intent (including a partial group) and
/// the completed packet before accepting the current files as its inventory.
pub(super) fn check_retained(
    directory: &Path,
    genesis: Hash64,
    selector: SeriesAssignment,
    miner: &Path,
    inputs: &MinerInputs,
) -> CliResult {
    let Some(signers) = inputs.signers.as_deref() else { return Ok(()) };
    let output = directory.join("registration.json");
    let assignment = match selector {
        SeriesAssignment::Selected(Assignment::Exact(id)) => Some(id),
        SeriesAssignment::Selected(selector) => selector.recorded_successor(genesis, &output)?,
        SeriesAssignment::Prior { .. } => JobGuard::recorded_assignment(directory, genesis)?.map(|pin| pin.assignment),
    };
    let Some(assignment) = assignment else {
        return super::super::check_new_miner_output(&output);
    };
    let journal = registration_resume::journal_path(
        &output,
        genesis,
        assignment,
        miner,
        &inputs.registration_bytes,
        &inputs.miner_bytes,
        inputs.signer_bytes.as_deref(),
        false,
    )?;
    let mut points = check_intents(&journal.with_extension("stages"), signers)?;
    let stage = match signing_journal::read::<SignedStage>(&journal, 64 << 20)? {
        Some(stage) => stage,
        None => return super::super::check_new_miner_output(&output),
    };
    // The base registration can already include inline payees. Compare every
    // carrier (close, program, inline and external payees) once, independent of actor order.
    points.extend(inputs.intent.fee_authorizations().into_iter().map(|fee| fee.point));
    if stage.genesis != genesis {
        return Err(error("retained miner registration belongs to another genesis"));
    }
    for tx in stage.transactions {
        let [input] = tx.inputs.as_slice() else {
            return Err(error("invalid retained miner carrier input count"));
        };
        if !points.remove(&TransactionOutpoint::from(input.previous_outpoint)) {
            return Err(error("retained registration repeats or replaces a reserved series input"));
        }
    }
    if !points.is_empty() {
        return Err(error("retained registration omits reserved series inputs"));
    }
    Ok(())
}

fn check_intents(stages: &Path, signers: &[Signer]) -> Result<HashSet<TransactionOutpoint>, CliError> {
    let mut points = HashSet::new();
    for (index, signer) in signers.iter().enumerate() {
        let (fee, digest) = signer.read_funding()?;
        let name = format!("payee-{index}-fee");
        let intent = signing_journal::read::<Value>(&stages.join(format!("{name}.intent.json")), 64 << 10)?;
        if let Some(intent) = intent {
            if intent["request"]["funding"] != json!(digest) || intent["request"]["fee"] != json!(fee.point) {
                return Err(error("retained PANEL payment intent differs from the series funding grant"));
            }
        } else {
            super::super::check_new_miner_output(&stages.join(format!("{name}.completed.json")))?;
        }
        if !points.insert(fee.point) {
            return Err(error("duplicate PANEL payment input"));
        }
    }
    Ok(points)
}

#[cfg(test)]
mod tests {
    use super::super::super::panel_directions;
    use super::*;
    use std::fs;

    fn point(i: u64) -> TransactionOutpoint {
        TransactionOutpoint::new(Hash64::from_u64_word(i), 0)
    }

    fn signer_bytes(path: &Path) -> Vec<u8> {
        serde_json::to_vec(&json!([{
            "program":"DO-NOT-RUN", "actor":Hash64::from_u64_word(60), "bond":point(61), "funding":path
        }]))
        .unwrap()
    }

    fn grant(path: &Path, i: u64, cap: u64) {
        fs::write(
            path,
            serde_json::to_vec(&json!({
                "point":point(i), "output":{"value":1000,"scriptPublicKey":"000051"},
                "accepting_daa":3, "payer_seed":"DO-NOT-OPEN", "fee_cap":cap
            }))
            .unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn tip_retry_keeps_the_first_fee_even_if_the_path_now_names_another_job() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("grant");
        let bytes = signer_bytes(&path);
        grant(&path, 1, 20);
        let mut group = panel_directions::from_bytes(&bytes).unwrap();
        let mut inventory = Inventory::default();
        inventory.reserve(0, Some(&mut group)).unwrap();
        let pins = [group[0].funding_pin()];
        grant(&path, 2, 20);
        assert!(group[0].read_funding().is_err());
        let retry = panel_directions::retry(&bytes, &pins).unwrap();
        assert!(retry[0].read_funding().is_err());
        assert!(panel_directions::retry(&bytes, &[]).is_err());
        grant(&path, 1, 21);
        assert!(retry[0].read_funding().is_err());
        grant(&path, 1, 20);
        assert_eq!(retry[0].read_funding().unwrap().0.point, point(1));
    }

    #[test]
    fn series_protects_a_panel_bond_even_from_a_different_jobs_fee() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("grant");
        grant(&path, 1, 20);
        let mut group = panel_directions::from_bytes(&signer_bytes(&path)).unwrap();
        let mut inventory = Inventory::default();
        inventory.reserve(1, Some(&mut group)).unwrap();
        inventory.check_bonds(&HashSet::from([point(1), point(2)])).unwrap();
        assert!(inventory.check_bonds(&HashSet::from([point(1), point(61)])).is_err());
    }

    #[test]
    fn restart_blocks_reassigned_grants_even_when_all_inputs_are_still_distinct() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let a = root.join("a");
        let b = root.join("b");
        let manifest = Hash64::from_u64_word(42);
        let load = || {
            let mut inventory = Inventory::default();
            for (index, path) in [&a, &b].into_iter().enumerate() {
                let mut group = panel_directions::from_bytes(&signer_bytes(path)).unwrap();
                inventory.reserve(index, Some(&mut group)).unwrap();
            }
            inventory
        };
        grant(&a, 1, 20);
        grant(&b, 2, 20);
        load().check(root, manifest, false).unwrap();
        assert!(!root.join(FILE).exists());
        load().check(root, manifest, true).unwrap();
        let saved = fs::read(root.join(FILE)).unwrap();
        grant(&a, 2, 20);
        grant(&b, 1, 20);
        assert!(load().check(root, manifest, false).is_err());
        assert!(load().check(root, manifest, true).is_err());
        assert_eq!(fs::read(root.join(FILE)).unwrap(), saved);
        grant(&a, 1, 20);
        grant(&b, 2, 20);
        load().check(root, manifest, true).unwrap();
    }

    #[test]
    fn legacy_partial_fee_journal_cannot_be_rebound_by_the_new_series_marker() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let path = root.join("grant");
        grant(&path, 1, 20);
        let group = panel_directions::from_bytes(&signer_bytes(&path)).unwrap();
        let (_, digest) = group[0].read_funding().unwrap();
        let request = json!({"fee":point(1), "funding":digest});
        let intent = root.join("payee-0-fee.intent.json");
        fs::write(&intent, serde_json::to_vec(&json!({"version":1,"request":request})).unwrap()).unwrap();
        assert_eq!(check_intents(root, &group).unwrap(), HashSet::from([point(1)]));
        grant(&path, 1, 21);
        assert!(check_intents(root, &group).is_err());
        grant(&path, 2, 20);
        assert!(check_intents(root, &group).is_err());
        fs::remove_file(intent).unwrap();
        fs::write(root.join("payee-0-fee.completed.json"), b"{}").unwrap();
        assert!(check_intents(root, &group).is_err());
        assert!(!root.join(FILE).exists());
    }
}
