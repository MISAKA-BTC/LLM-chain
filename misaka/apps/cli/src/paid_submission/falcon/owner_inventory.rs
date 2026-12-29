//! Only the standard native owner script is indexed here. A direct-key
//! script, refund branch or legacy EOA needs its own authenticated evidence.
//! These amounts never authorize an ordinary or recovery spend.
use super::{CliError, Hash64, RpcApi, account, error, wallet};
use kaspa_addresses::{Address, Version};
use kaspa_consensus_core::{
    mldsa87_primitives::p2pkh_mldsa87_payload,
    pq_accounts::wallet::{Authority, Snapshot},
    tx::{TransactionOutpoint, UtxoEntry},
};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

#[derive(PartialEq, Eq)]
struct Observed {
    entry: UtxoEntry,
    bonded: bool,
    reserved: bool,
    shared: bool,
    pending: bool,
    mature: bool,
}

type Inventory = HashMap<TransactionOutpoint, Observed>;

fn collect(
    owner: Hash64, rows: Vec<wallet::Funding>, held: &HashSet<TransactionOutpoint>, pending: &HashSet<TransactionOutpoint>,
) -> Result<Inventory, CliError> {
    let mut outputs = Inventory::new();
    for row in rows {
        if row.entry.amount != row.amount || p2pkh_mldsa87_payload(&row.entry.script_public_key) != Some(owner) {
            return Err(error("native owner inventory contains a foreign or inconsistent output"));
        }
        let record = Observed {
            entry: row.entry,
            bonded: row.bonded,
            reserved: row.reserved,
            shared: held.contains(&row.outpoint),
            pending: pending.contains(&row.outpoint),
            mature: row.mature,
        };
        if outputs.insert(row.outpoint, record).is_some() {
            return Err(error("native owner inventory repeated an output"));
        }
    }
    Ok(outputs)
}

// Compare individual outputs and all hold flags before collapsing overlapping
// reasons into one amount. Equal totals alone cannot detect a changed input.
fn report(owner: Hash64, selected: Hash64, generation: Option<u64>, before: &Inventory, after: &Inventory) -> Result<Value, CliError> {
    if before != after {
        return Err(error("native owner inventory changed during review"));
    }
    let (mut bonded, mut reserved, mut pending, mut immature, mut mature) = (0u128, 0u128, 0u128, 0u128, 0u128);
    let mut total = 0u128;
    for row in before.values() {
        let target = if row.bonded {
            &mut bonded
        } else if row.reserved || row.shared {
            &mut reserved
        } else if row.pending {
            &mut pending
        } else if !row.mature {
            &mut immature
        } else {
            &mut mature
        };
        let amount = u128::from(row.entry.amount);
        total = total.checked_add(amount).ok_or_else(|| error("native owner total overflow"))?;
        *target = target.checked_add(amount).ok_or_else(|| error("native owner subtotal overflow"))?;
    }
    Ok(json!({
        "scope":"native-ml-dsa-87-p2pkh","owner":owner,"selected":selected,
        "outputCount":before.len().to_string(),"accountGeneration":generation.map(|n|n.to_string()),
        "totalSompi":total.to_string(),"bondedSompi":bonded.to_string(),"reservedSompi":reserved.to_string(),
        "pendingSompi":pending.to_string(),"immatureSompi":immature.to_string(),"matureUnreservedSompi":mature.to_string(),
        "spendingAuthorized":false,
    }))
}

// Only a registered, current stable owner resolves through the native
// policy after rotation. A script outside the address index is unknown.
// Keep encumbrances separate from assets that cannot be migrated.
fn rotation_review(inventory: &Value, normal: bool) -> Value {
    let known = normal && inventory["accountGeneration"].as_str().is_some();
    let amount = known.then(|| inventory["matureUnreservedSompi"].as_str()).flatten();
    json!({
        "scope":"native-ml-dsa-87-p2pkh",
        "unit":"sompi",
        "ownerReference":{
            "usable":amount,
            "requiresMigration":amount.map(|_|"0"),
            "nonMigratable":amount.map(|_|"0"),
            "unchangedByRotation":amount.and_then(|_|inventory["totalSompi"].as_str()),
            "existingLocksRemain":true,
            "pendingOrLockedIncludedInUsable":false,
        },
        "directKeyOrOtherScripts":{
            "usable":null,"requiresMigration":null,"nonMigratable":null,
            "reason":"notCoveredByOwnerAddressIndex",
        },
        "inventoryKnown":amount.is_some(),
        "completeWalletInventory":false,
        "spendingAuthorized":false,
    })
}

impl account::Review<'_> {
    async fn scan_owner(&self, address: &Address) -> Result<Inventory, CliError> {
        let rows = wallet::page_all(self.node, address).await?;
        let groups = self.node.client.get_mempool_entries_by_addresses(vec![address.clone()], true, false).await.map_err(error)?;
        let [group] = groups.as_slice() else {
            return Err(error("missing or duplicated pending spend inventory"));
        };
        if &group.address != address {
            return Err(error("pending spend inventory belongs to another owner"));
        }
        let pending = group.sending.iter().chain(&group.receiving)
            .flat_map(|row| &row.transaction.inputs)
            .map(|input| TransactionOutpoint::from(input.previous_outpoint.clone()))
            .collect();
        let held = misaka_input_reservations::shared::reserved_read_only(
            &crate::paid_submission::grant_inventory::root()?, self.node.params.genesis.hash, rows.iter().map(|r| r.outpoint),
        ).map_err(error)?.into_iter().collect();
        collect(self.owner, rows, &held, &pending)
    }

    async fn native_inventory(&self, generation: Option<u64>) -> Result<Value, CliError> {
        let sample = &self.window.sample;
        if self.window.epoch.is_none() || sample.virtual_generation().is_none() || sample.selected_block() != self.pinned {
            return Err(error("native owner inventory lacks a pinned publication"));
        }
        let address = Address::new(self.node.params.prefix(), Version::PubKeyHashMlDsa87, &self.owner.as_bytes());
        let before = self.scan_owner(&address).await?;
        self.stable().await?;
        let after = self.scan_owner(&address).await?;
        let end = kaspa_rpc_core::market_position::PositionPublication::read(
            &self.node.client, self.node.params.net, self.node.params.genesis.hash, self.pinned,
        ).await.map_err(error)?;
        sample.check_again(&end, self.daa, self.node.virtual_daa).map_err(error)?;
        report(self.owner, self.pinned, generation, &before, &after)
    }

    // Only the status reader asks for the extension. A missing extension
    // cannot change the behavior of existing rotation or dispatch paths.
    pub(super) async fn registration_status(&self) -> Result<(Snapshot, Value), CliError> {
        let (latest, mut authorization) = self.owner_status().await?;
        if let Some(schedule) = self.launch.falcon {
            authorization["committedRegistration"] = if self.view.parent_daa >= self.launch.activation_daa {
                let parent = misaka_palw_sdk::state_carriage_rpc::committed_falcon_credentials(self.view, self.owner, schedule)
                    .map_err(error)?;
                parent.display(schedule, self.view.parent_daa).map_err(error)?
            } else {
                Value::Null
            };
            let detail = self.detail(&latest, self.pinned).await?;
            if authorization["assetDetail"] != json!(detail.as_ref().map(|d| d.display())) {
                return Err(error("account read changed during Falcon registration review"));
            }
            authorization["selectedRegistration"] = if let Some(detail) = detail {
                let read = kaspa_rpc_core::pq_account::credentials::observe(&self.node.client, &latest, &detail, schedule)
                    .await.map_err(error)?;
                json!(read.map(|row| row.display(schedule)).transpose().map_err(error)?)
            } else {
                Value::Null
            };
        }
        self.stable().await?;
        Ok((latest, authorization))
    }

    pub(super) async fn owner_status(&self) -> Result<(Snapshot, Value), CliError> {
        let (latest, mut authorization) = self.inspect().await?;
        let registry = self.view.state.kernel_route().ok_or_else(|| error("missing current account registry"))?;
        let committed = Authority::read_for(registry, self.owner, self.launch.falcon).map_err(error)?;
        let generation = committed
            .filter(|_| self.view.parent_daa >= self.launch.activation_daa && committed == latest.account)
            .map(|row| row.generation);
        // A legacy or unavailable inventory must not suppress the existing
        // freeze/account view. A changed publication invalidates both.
        authorization["nativeOwnerInventory"] = self.native_inventory(generation).await.unwrap_or(Value::Null);
        let normal = self.first_launch() && latest.normal_active && registry.pq_normal_active(self.daa).map_err(error)?;
        let amounts = rotation_review(&authorization["nativeOwnerInventory"], normal);
        authorization["beforeKeyRotation"] = amounts;
        if account::selected(self.node, self.pinned, self.daa, latest.network, self.owner, &self.launch).await? != latest {
            return Err(error("selected account changed during native owner scan"));
        }
        self.stable().await?;
        Ok((latest, authorization))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk;

    fn point(index: u32) -> TransactionOutpoint {
        TransactionOutpoint::new(Hash64::from_u64_word(42), index)
    }

    fn fund(index: u32, amount: u64) -> wallet::Funding {
        let script = p2pkh_mldsa87_spk(&Hash64::from_u64_word(1).as_bytes());
        wallet::Funding {
            outpoint: point(index), entry: UtxoEntry::new(amount, script, 123, false),
            amount, bonded: false, reserved: false, mature: true,
        }
    }

    #[test]
    fn owner_inventory_counts_each_hold_once_and_preserves_integer_amounts() {
        let h = Hash64::from_u64_word;
        let rows = vec![
            wallet::Funding { bonded: true, reserved: true, ..fund(0, 1) },
            wallet::Funding { reserved: true, ..fund(1, 2) },
            fund(2, 4),
            wallet::Funding { mature: false, ..fund(3, 8) },
            wallet::Funding { mature: false, ..fund(4, 16) },
            fund(5, u64::MAX),
        ];
        let held = HashSet::from([point(0), point(2)]);
        let pending = HashSet::from([point(0), point(1), point(2), point(3)]);
        let outputs = collect(h(1), rows, &held, &pending).unwrap();
        let result = report(h(1), h(2), Some(u64::MAX), &outputs, &outputs).unwrap();
        assert_eq!(result["outputCount"], "6");
        assert_eq!(result["accountGeneration"], u64::MAX.to_string());
        assert_eq!(result["totalSompi"], (u128::from(u64::MAX) + 31).to_string());
        assert_eq!(result["bondedSompi"], "1");
        assert_eq!(result["reservedSompi"], "6");
        assert_eq!(result["pendingSompi"], "8");
        assert_eq!(result["immatureSompi"], "16");
        assert_eq!(result["matureUnreservedSompi"], u64::MAX.to_string());
        assert_eq!(result["spendingAuthorized"], false);
        let view = rotation_review(&result, true);
        assert_eq!(view["ownerReference"]["usable"], u64::MAX.to_string());
        assert_eq!(view["ownerReference"]["unchangedByRotation"], (u128::from(u64::MAX) + 31).to_string());
        assert_eq!(view["ownerReference"]["requiresMigration"], "0");
        assert_eq!(view["ownerReference"]["nonMigratable"], "0");
        assert!(view["directKeyOrOtherScripts"]["nonMigratable"].is_null());
        assert_eq!(view["completeWalletInventory"], false);
        assert_eq!(view["spendingAuthorized"], false);
    }

    #[test]
    fn rotation_amounts_keep_unknown_generation_freeze_and_unindexed_scripts_distinct_from_zero() {
        let h=Hash64::from_u64_word;
        let empty=Inventory::new();
        let registered=report(h(1),h(2),Some(0),&empty,&empty).unwrap();
        let unknown=report(h(1),h(2),None,&empty,&empty).unwrap();
        assert_eq!(rotation_review(&registered,true)["ownerReference"]["usable"],"0");
        for view in [rotation_review(&registered,false),rotation_review(&unknown,true),rotation_review(&Value::Null,true)] {
            assert_eq!(view["inventoryKnown"],false);
            for scope in ["ownerReference","directKeyOrOtherScripts"] {
                for key in ["usable","requiresMigration","nonMigratable"] {
                    assert!(view[scope][key].is_null());
                }
            }
        }
    }

    #[test]
    fn owner_inventory_rejects_foreign_rows_duplicate_points_and_equal_total_replacements() {
        let h = Hash64::from_u64_word;
        let none = HashSet::new();
        assert!(collect(h(2), vec![fund(0, 5)], &none, &none).is_err());
        assert!(collect(h(1), vec![fund(0, 5), fund(0, 5)], &none, &none).is_err());
        let held = HashSet::from([point(0), point(1)]);
        let before = collect(h(1), vec![fund(0, 5)], &held, &none).unwrap();
        let replaced = collect(h(1), vec![fund(1, 5)], &held, &none).unwrap();
        let changed = collect(h(1), vec![fund(0, 5)], &held, &held).unwrap();
        for after in [replaced, changed, Inventory::new()] {
            assert!(report(h(1), h(2), None, &before, &after).is_err());
        }
        let empty = report(h(1), h(2), None, &Inventory::new(), &Inventory::new()).unwrap();
        assert_eq!(empty["totalSompi"], "0");
        assert!(empty["accountGeneration"].is_null());
    }
}
