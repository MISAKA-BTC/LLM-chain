//! A comparison covers two observed blocks of one owner, never an interval.
//! The settlement sequence and log index are block-local. Even the same
//! transaction on another fork has a new receipt and possibly a new outcome.
use super::*;

fn same_scope(a: &Detail, b: &Detail) -> bool {
    a.view == b.view && a.genesis == b.genesis && a.owner == b.owner && a.address == b.address
}

fn same_publication(a: &Detail, b: &Detail) -> bool {
    same_scope(a, b) && a.selected == b.selected && a.import_epoch == b.import_epoch && a.virtual_generation == b.virtual_generation
}

fn overlap(a: &Detail, b: &Detail) -> bool {
    a.migrations.iter().any(|m| b.migrations.iter().any(|r| r.transaction == m.transaction))
}

pub(super) fn check_target(contract: &Contract, tip: &Detail, target: &Detail) -> Result<()> {
    if !same_publication(tip, target) || target.block == Hash64::default() || target.block == tip.block
        || target.daa < number(&contract.activation_daa)? || target.daa > tip.daa || target.state_root == Hash64::default()
        || target.normal_active != target.freeze.is_none_or(|f| target.daa < f.boundary)
        || target.freeze.is_some() && target.freeze != tip.freeze || overlap(tip, target)
    {
        return Err(Error::StaleUtxoObservation);
    }
    if let Some(freeze) = target.freeze {
        let roster = contract.recovery.as_ref().ok_or_else(missing)?;
        if freeze.boundary <= number(&contract.activation_daa)? || !roster.matches(contract.domain(), freeze)? {
            return Err(Error::StaleUtxoObservation);
        }
    }
    Ok(())
}

/// The caller has verified the full removed suffix, including a direct
/// retreat with no new blocks. The old observation tip need not be the
/// older block whose receipts we are following.
pub(super) fn on_remaining_branch(
    removed: &[Hash64], previous_tip: Hash64, previous_block: Hash64, target: Hash64,
) -> Result<bool> {
    if removed.first() != Some(&previous_tip) || removed.contains(&target) {
        return Err(Error::StaleUtxoObservation);
    }
    Ok(!removed.contains(&previous_block))
}

fn rows(detail: &Detail) -> Vec<Value> {
    detail.migrations.iter().map(|row| {
        let mut item = row.display();
        item["block"] = json!(detail.block);
        item["daa"] = json!(detail.daa.to_string());
        item["stateRoot"] = json!(detail.state_root);
        item
    }).collect()
}

/// Only a checked removal path can supply selected=false. A missing reader
/// on a still-selected block is not an empty receipt set or a withdrawal.
pub(super) fn compare(
    original: &Detail, selected: bool, rechecked: Option<&Detail>, tip: &Detail, target: &Detail,
) -> Result<Value> {
    if !same_scope(original, target) || !same_publication(target, tip) {
        return Err(Error::StaleUtxoObservation);
    }
    let same_block = original.block == target.block;
    let mut retained = Vec::new();
    let mut withdrawn = Vec::new();
    if selected {
        let prior = rechecked.ok_or_else(missing)?;
        if !same_publication(prior, tip) || !same_detail(original, prior)
            || prior.freeze.is_some() && prior.freeze != tip.freeze
            || [target, tip].into_iter().any(|now| {
                if prior.block == now.block { prior != now } else { overlap(prior, now) }
            })
        {
            return Err(Error::StaleUtxoObservation);
        }
        retained = rows(prior);
    } else {
        if rechecked.is_some() || same_block || original.block == tip.block || original.selected == tip.selected {
            return Err(Error::StaleUtxoObservation);
        }
        withdrawn = rows(original);
    }
    Ok(json!({
        "scope":"comparedBlocksOnly", "genesis":target.genesis, "owner":target.owner, "address":target.address,
        "previousBlock":original.block, "previousStillSelected":selected, "currentBlock":target.block,
        "selected":tip.selected, "importEpoch":tip.import_epoch.to_string(), "virtualGeneration":tip.virtual_generation.to_string(),
        "retained":retained, "withdrawn":withdrawn, "added":if same_block { Vec::new() } else { rows(target) },
        "migrationComplete":null, "recoveryAccepted":null, "spendingAuthorized":false,
    }))
}
