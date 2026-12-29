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

fn entry(detail: &Detail, row: &pq_account::Migration) -> Value {
    let mut item = row.display();
    item["block"] = json!(detail.block);
    item["daa"] = json!(detail.daa.to_string());
    item["stateRoot"] = json!(detail.state_root);
    item
}

fn rows(detail: &Detail) -> Vec<Value> {
    detail.migrations.iter().map(|row| entry(detail, row)).collect()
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

// Follow whole transactions, never assume a block-local sequence, an
// absolute log index, or the amount survived execution on a different fork.
fn reaccepted(
    prior: &[pq_account::Migration], fresh: &Detail, index: u32,
) -> Result<Option<Vec<Value>>> {
    let first = prior.first().ok_or_else(invalid)?;
    let events = fresh.migrations.iter().filter(|m| m.transaction == first.transaction).collect::<Vec<_>>();
    if events.iter().any(|m| m.transaction_index != index || !m.valid()) {
        return Err(Error::StaleUtxoObservation);
    }
    // A reverted call, different event set or changed destination cannot
    // confirm the saved requests. Do not pair a partial set by amount.
    if events.len() != prior.len() || events.iter().zip(prior).any(|(new, old)| {
        new.model != old.model || new.recipient != old.recipient
    }) {
        return Ok(None);
    }
    Ok(Some(events.into_iter().map(|row| entry(fresh, row)).collect()))
}

pub(super) fn transaction_result(
    prior: &[pq_account::Migration], candidate: Option<(&Detail, u32)>,
    tip: &Detail, target: &Detail, added: &[Hash64],
) -> Result<Value> {
    let old = prior.first().ok_or_else(invalid)?;
    let mut result = json!({
        "transaction":format!("0x{}", old.transaction), "status":"unknown", "receipts":null,
    });
    if let Some((fresh, index)) = candidate {
        if !same_publication(tip, fresh) || !added.contains(&fresh.block) {
            return Err(Error::StaleUtxoObservation);
        }
        if let Some(receipts) = reaccepted(prior, fresh, index)? {
            result["status"] = json!("selected");
            result["block"] = json!(fresh.block);
            // A target receipt is already in positionMigrationHistory.added.
            // Reference it by transaction instead of counting it twice.
            result["inComparedBlock"] = json!(fresh.block == target.block);
            if fresh.block != target.block {
                result["receipts"] = Value::Array(receipts);
            }
        }
    }
    Ok(result)
}

pub(super) async fn rediscover(
    contract: &Contract, rpc: &DynRpcApi, current: &Snapshot, original: &Detail,
    tip: &Detail, target: &Detail, added: &[Hash64],
) -> Result<Value> {
    // One locator per distinct transaction (at most the existing per-account
    // writer limit). No per-block RPC walk of the potentially long suffix.
    let mut extra = Vec::<Detail>::new();
    let mut transactions = Vec::new();
    for prior in original.migrations.chunk_by(|a, b| a.transaction == b.transaction) {
        let old = prior[0];
        let cached = [tip, target].into_iter().chain(extra.iter()).find_map(|d| {
            d.migrations.iter().find(|m| m.transaction == old.transaction).map(|m| (d.block, m.transaction_index))
        });
        let location = if cached.is_none() && !added.is_empty() {
            old.selected_location(rpc).await.map_err(Error::custom)?
        } else {
            cached
        };
        let candidate = if let Some((block, index)) = location {
            if !added.contains(&block) {
                return Err(Error::StaleUtxoObservation);
            }
            let detail = if block == target.block {
                Some(target)
            } else if block == tip.block {
                Some(tip)
            } else {
                if !extra.iter().any(|d| d.block == block)
                    && let Some(row) = pq_account::observe(
                        rpc, Reader::from_view(&contract.view).ok_or_else(bad)?, contract.genesis, current, block,
                    ).await.map_err(Error::custom)?
                {
                    check_target(contract, tip, &row)?;
                    if overlap(target, &row) || extra.iter().any(|d| overlap(d, &row)) {
                        return Err(Error::StaleUtxoObservation);
                    }
                    extra.push(row);
                }
                extra.iter().find(|d| d.block == block)
            };
            detail.map(|d| (d, index))
        } else {
            None
        };
        transactions.push(transaction_result(prior, candidate, tip, target, added)?);
    }
    Ok(json!({
        "scope":"withdrawnTransactionsOnly", "previousBlock":original.block, "selected":tip.selected,
        "importEpoch":tip.import_epoch.to_string(), "virtualGeneration":tip.virtual_generation.to_string(),
        "transactions":transactions, "spendingAuthorized":false, "migrationComplete":null,
    }))
}
