//! Immutable PQ account observations. A handle never authorizes an input or
//! asserts the cause of a key change. Storage is independent of signed rows.
mod migration;
use super::*;
use kaspa_consensus_core::pq_accounts::wallet::public_keys::SavedRegistration;
use crate::{rpc::DynRpcApi, utxo::payments::pq_checkpoint};
use kaspa_rpc_core::{market_position::PositionPublication, pq_account::{self, Detail}};
use sha2::{Digest, Sha256};

const PREFIX: &str = "wallet-pq-observation-v1:";

#[derive(Clone, Copy)]
pub(super) enum Mode<'a> {
    Current,
    PublicKeys { keys: &'a [u8], candidate_dual: Option<bool>, launch: kaspa_consensus_core::pq_accounts::LaunchRules },
    At(Hash64),
    Remember,
    RememberAt(Hash64),
    Recheck(&'a str),
    RecheckAt(&'a str, Hash64),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Saved {
    snapshot: Snapshot,
    parent: Hash64,
    salt: String,
    detail: Detail,
    // Omitted for all v1 tip-only observations, preserving their digest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    receipt: Option<Detail>,
}

fn invalid() -> Error {
    Error::custom("invalid PQ account checkpoint or trusted profile")
}

fn missing() -> Error {
    Error::custom("PQ account history unavailable; retain the original checkpoint and retry")
}

fn reference(handle: &str) -> Result<[u8; 32]> {
    let text = handle.strip_prefix(PREFIX).ok_or_else(invalid)?;
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')) {
        return Err(invalid());
    }
    let mut digest = [0; 32];
    faster_hex::hex_decode(text.as_bytes(), &mut digest).map_err(|_| invalid())?;
    Ok(digest)
}

fn binding(contract: &Contract, bytes: &[u8]) -> Result<[u8; 32]> {
    let mut hash = Sha256::new();
    hash.update(PREFIX);
    hash.update(serde_json::to_vec(contract).map_err(|_| invalid())?);
    hash.update([0]);
    hash.update(bytes);
    Ok(hash.finalize().into())
}

// Only publication coordinates can change on an unchanged historical block.
fn same_detail(old: &Detail, other: &Detail) -> bool {
    old.view == other.view && old.genesis == other.genesis && old.owner == other.owner && old.address == other.address
        && old.block == other.block && old.daa == other.daa && old.state_root == other.state_root
        && old.header_palw_root == other.header_palw_root && old.header_evm_root == other.header_evm_root
        && old.normal_active == other.normal_active && old.freeze == other.freeze
        && old.positions == other.positions && old.migrations == other.migrations
}

pub(super) async fn receipt_at(
    contract: &Contract, rpc: &DynRpcApi, current: &Snapshot, tip: &Detail, block: Hash64,
) -> Result<Detail> {
    let detail = pq_account::observe(
        rpc, Reader::from_view(&contract.view).ok_or_else(bad)?, contract.genesis, current, block,
    ).await.map_err(Error::custom)?.ok_or_else(missing)?;
    migration::check_target(contract, tip, &detail)?;
    Ok(detail)
}

impl Saved {
    pub(super) fn new(
        contract: &Contract, snapshot: Snapshot, parent: Hash64, salt: String, detail: Detail, receipt: Option<Detail>,
    ) -> Result<Self> {
        let saved = Self { snapshot, parent, salt, detail, receipt };
        saved.check(contract)?;
        Ok(saved)
    }

    fn check(&self, contract: &Contract) -> Result<()> {
        let s = &self.snapshot;
        let d = &self.detail;
        if self.parent == Hash64::default() || s.selected == self.parent || s.selected == Hash64::default()
            || self.salt.len() > 128 || d.block != s.selected || d.selected != s.selected || d.daa != s.daa
            || s.owner != contract.owner || s.network != contract.domain() || s.daa < number(&contract.activation_daa)?
            || d.owner != s.owner || d.address != s.address || d.genesis != contract.genesis
            || d.state_root == Hash64::default() || d.normal_active != s.normal_active || !d.valid_migration_rows()
            || d.normal_active != d.freeze.is_none_or(|f| d.daa < f.boundary)
            || pq_account::reader(&d.view) != Reader::from_view(&contract.view)
        {
            return Err(invalid());
        }
        if let Some(at) = &self.receipt {
            if !at.valid_migration_rows() {
                return Err(invalid());
            }
            migration::check_target(contract, d, at)?;
        }
        if let Some(freeze) = d.freeze {
            let roster = contract.recovery.as_ref().ok_or_else(missing)?;
            if freeze.boundary <= number(&contract.activation_daa)? || !roster.matches(contract.domain(), freeze)? {
                return Err(invalid());
            }
        }
        Ok(())
    }

    fn decode(contract: &Contract, digest: [u8; 32], bytes: &[u8]) -> Result<Self> {
        if binding(contract, bytes)? != digest {
            return Err(invalid());
        }
        let saved: Self = serde_json::from_slice(bytes).map_err(|_| invalid())?;
        saved.check(contract)?;
        Ok(saved)
    }

    pub(super) async fn load(contract: &Contract, handle: &str) -> Result<Self> {
        let digest = reference(handle)?;
        let bytes = pq_checkpoint(contract.network, digest, None).await?;
        Self::decode(contract, digest, &bytes)
    }

    pub(super) async fn save(&self, contract: &Contract) -> Result<String> {
        let bytes = serde_json::to_vec(self).map_err(|_| invalid())?;
        let digest = binding(contract, &bytes)?;
        let retained = pq_checkpoint(contract.network, digest, Some(bytes)).await?;
        Self::decode(contract, digest, &retained)?;
        Ok(format!("{PREFIX}{}", faster_hex::hex_string(&digest)))
    }

    // Storage may suspend on IndexedDB. Recheck the publication after
    // persistence before exposing any live result or the immutable handle.
    pub(super) async fn after_save(&self, contract: &Contract, rpc: &DynRpcApi, before: &PositionPublication) -> Result<()> {
        let tip = self.snapshot.selected;
        let publication = PositionPublication::read(rpc, contract.network, contract.genesis, tip).await?;
        let status = rpc.get_palw_node_status().await?;
        contract.check_status(&status)?;
        let info = rpc.get_server_info().await?;
        before.check_again(&publication, self.snapshot.daa, info.virtual_daa_score)?;
        if status.drill_salt_id != self.salt || status.import_session_epoch != self.detail.import_epoch
            || !self.detail.matches_publication(publication.import_epoch(), publication.virtual_generation())
            || info.network_id != contract.network || !info.is_synced || rpc.get_sink().await?.sink != tip
        {
            return Err(Error::StaleUtxoObservation);
        }
        Ok(())
    }

    fn display(&self, contract: &Contract) -> Result<Value> {
        let s = &self.snapshot;
        let reply = GetPalwFenceScheduleResponse {
            available:true, found:true, now_daa:s.daa, view_json:serde_json::to_string(s).map_err(|_| invalid())?,
        };
        let mut old = contract.inspect(s.selected, s.daa, &reply)?;
        old["selectedParent"] = json!(self.parent);
        old["importEpoch"] = json!(self.detail.import_epoch.to_string());
        old["virtualGeneration"] = json!(self.detail.virtual_generation.to_string());
        old["assetDetail"] = self.detail.display();
        if let Some(at) = &self.receipt {
            old["migrationAssetDetail"] = at.display();
        }
        Ok(old)
    }

    async fn selected(rpc: &DynRpcApi, detail: &Detail, parent: Option<Hash64>) -> Result<bool> {
        let id = detail.block;
        let raw = rpc.get_block(id, false).await.map_err(|_| missing())?;
        let header = Header::try_from(&raw.header)?;
        let verbose = raw.verbose_data.ok_or_else(missing)?;
        if raw.header.hash != id || header.hash != id || verbose.hash != id
            || kaspa_consensus_core::hashing::header::hash(&header) != id
            || header.daa_score != detail.daa || parent.is_some_and(|expected| verbose.selected_parent_hash != expected)
            || header.palw_state_root != detail.header_palw_root || header.evm_commitment_root != detail.header_evm_root
            || (header.version == kaspa_consensus_core::header::GC2_HEADER_VERSION && header.gc2_extension.security_parent != verbose.selected_parent_hash)
        {
            return Err(Error::StaleUtxoObservation);
        }
        Ok(verbose.is_chain_block)
    }

    fn compare(
        &self, contract: &Contract, current: &Snapshot, current_detail: &Detail, retained: Option<&Detail>, selected: bool,
    ) -> Result<Value> {
        if selected {
            let previous = retained.ok_or_else(missing)?;
            if previous.selected != current.selected || previous.import_epoch != current_detail.import_epoch
                || previous.virtual_generation != current_detail.virtual_generation || !same_detail(&self.detail, previous)
                || current.selected == self.snapshot.selected && current != &self.snapshot
                || self.detail.freeze.is_some() && self.detail.freeze != current_detail.freeze
            {
                return Err(Error::StaleUtxoObservation);
            }
        } else if current.selected == self.snapshot.selected || retained.is_some() {
            return Err(Error::StaleUtxoObservation);
        }
        Ok(json!({
            "status":if selected { "selected" } else { "previousSelectionRemoved" },
            "previous":self.display(contract)?,
            "authorityChanged":current.account != self.snapshot.account,
            "previousDetailRechecked":selected,
            "spendingAuthorized":false, "recoveryAccepted":null, "migrationComplete":null,
        }))
    }

    pub(super) async fn recheck(
        &self, contract: &Contract, rpc: &DynRpcApi, current: &Snapshot, publication: &PositionPublication,
        detail: Option<&Detail>, receipt: Option<&Detail>, salt: &str,
    ) -> Result<Value> {
        if self.salt != salt {
            return Err(invalid());
        }
        let detail = detail.ok_or_else(missing)?;
        let old = self.snapshot.selected;
        let selected = Self::selected(rpc, &self.detail, Some(self.parent)).await?;
        let target = receipt.unwrap_or(detail);
        let mut receipt_selected = true;
        let original = self.receipt.as_ref().unwrap_or(&self.detail);
        let mut added = Vec::new();
        let historical;
        let retained = if !selected {
            // A pruned header or a missing asset view is never a withdrawal.
            let path = kaspa_rpc_core::market_action::ActionCheckpoint::withdrawal_path(rpc, old, current.selected)
                .await.map_err(|_| missing())?;
            receipt_selected = migration::on_remaining_branch(
                &path.removed_chain_block_hashes, old, original.block, target.block,
            )?;
            added = path.added_chain_block_hashes;
            None
        } else if old == current.selected {
            Some(detail)
        } else {
            historical = receipt_at(contract, rpc, current, detail, old).await?;
            if old == target.block && &historical != target {
                return Err(Error::StaleUtxoObservation);
            }
            Some(&historical)
        };
        let mut result = self.compare(contract, current, detail, retained, selected)?;
        let history = if let Some(at) = &self.receipt {
            // The tip may detach while its earlier acceptance remains selected.
            // Confirm the removed suffix and the original header independently.
            if Self::selected(rpc, at, None).await? != receipt_selected {
                return Err(Error::StaleUtxoObservation);
            }
            let past;
            let reread = if !receipt_selected {
                None
            } else if at.block == target.block {
                Some(target)
            } else if at.block == detail.block {
                Some(detail)
            } else {
                past = receipt_at(contract, rpc, current, detail, at.block).await?;
                Some(&past)
            };
            migration::compare(at, receipt_selected, reread, detail, target)?
        } else {
            migration::compare(&self.detail, selected, retained, detail, target)?
        };
        // A new acceptance need not be at the tip or the explicitly
        // compared block. Never merge a different scope into "added".
        if !receipt_selected && !original.migrations.is_empty() {
            result["positionMigrationReacceptance"] = migration::rediscover(
                contract, rpc, current, original, detail, target, &added,
            ).await?;
        }
        if self.receipt.is_some() && Self::selected(rpc, original, None).await? != receipt_selected {
            return Err(Error::StaleUtxoObservation);
        }
        if publication.selected_block() != current.selected
            || !detail.matches_publication(publication.import_epoch(), publication.virtual_generation())
            || Self::selected(rpc, &self.detail, Some(self.parent)).await? != selected
        {
            return Err(Error::StaleUtxoObservation);
        }
        result["positionMigrationHistory"] = history;
        Ok(result)
    }
}

impl UtxoContext {
    /// Reopen a local checkpoint without a connection. The selected status
    /// and current funds are deliberately unknown until an online recheck.
    pub async fn read_saved_pq_account(&self, trusted_contract: &str, owner: &str, handle: &str) -> Result<String> {
        let (contract, saved) = self.saved_account(trusted_contract, owner, handle).await?;
        Ok(json!({
            "status":"historicalOnly","previous":saved.display(&contract)?,
            "stillSelected":null,"positionMigrationHistory":null,"spendingAuthorized":false,"recoveryAccepted":null,"migrationComplete":null,
        }).to_string())
    }

    /// Recover a historical public pin for a subsequent independent host
    /// review. Never reads an owner notice or infers current eligibility.
    pub async fn read_saved_pq_registration(
        &self, trusted_contract: &str, owner: &str, handle: &str,
    ) -> Result<SavedRegistration> {
        let (contract, saved) = self.saved_account(trusted_contract, owner, handle).await?;
        saved.registration(&contract)
    }

    async fn saved_account(&self, trusted_contract: &str, owner: &str, handle: &str) -> Result<(Contract, Saved)> {
        use crate::utxo::payments::{ActiveRead, begin_adapter_read};
        use std::sync::{Mutex, atomic::Ordering};
        static ACTIVE: Mutex<Vec<ActiveRead<super::super::Inner>>> = Mutex::new(Vec::new());
        let processor = self.processor();
        let generation = processor.utxo_observation_generation();
        let contract = Contract::parse(trusted_contract, owner, processor.network_id()?)?;
        let key = format!("wallet/pq/{}", contract.owner);
        let local = begin_adapter_read(&ACTIVE, &self.inner, &key)?;
        let session = processor.try_rpc_api().map(|rpc| observation_guard(&rpc, &key)).transpose()?;
        let result = Saved::load(&contract, handle).await;
        if let Some(valid) = session {
            valid()?;
        }
        if !local.load(Ordering::Acquire) || !self.network_matches_processor()
            || processor.utxo_observation_generation() != generation || processor.network_id()? != contract.network
        {
            return Err(Error::StaleUtxoObservation);
        }
        Ok((contract, result?))
    }
}

impl Saved {
    fn registration(&self, contract:&Contract) -> Result<SavedRegistration> {
        self.check(contract)?;
        // Always take this from the account snapshot. The optional
        // migration receipt may refer to a different accepting block.
        SavedRegistration::historical(contract.genesis, self.detail.state_root, &self.snapshot).map_err(Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{evm::EvmAddress, network::NetworkType, pq_accounts::wallet::{Authority, Freeze}};

    fn fixture() -> Result<(Contract, Saved)> {
        let h = Hash64::from_u64_word;
        let contract = Contract {
            view: VIEW.into(), network: NetworkId::new(NetworkType::Mainnet), genesis: h(1),
            consensus_params_id: Hash::from(2u64), consensus_schedule_id: Hash::from(3u64), owner: h(4),
            activation_daa: "100".into(), legacy_reserved: true,
            recovery: Some(Recovery { generation:"3".into(), roster:(1..=4).map(h).collect() }),
            falcon: Some(Boundary { register_from:"101".into(), spend_from:"102".into(), generation:"1".into(), suite:1 }),
        };
        let snapshot = Snapshot {
            selected:h(5), daa:120, network:contract.domain(), owner:h(4),
            address:EvmAddress::from_bytes(internal_address(contract.domain(), h(4))), normal_active:true,
            account:Some(Authority {
                generation:9_007_199_254_740_993, key_commitment:h(6), dual_required:false, falcon:Some((2,h(7))),
            }),
            evm_exists:true, balance:EvmU256::from_be_bytes([0xff; 32]), nonce:u64::MAX,
            deposit_locked:false, position_or_settlement:true,
        };
        let detail = Detail {
            view:pq_account::VIEW.to_string(), genesis:h(1), selected:h(5), owner:h(4), address:snapshot.address,
            import_epoch:8, virtual_generation:u64::MAX, block:h(5), daa:120, state_root:h(8),
            header_palw_root:h(9), header_evm_root:h(10), normal_active:true, freeze:None,
            positions:vec![pq_account::Position { model:h(11), whole:5, market_migrated:false, market_pending:false }],
            migrations:vec![],
        };
        let saved = Saved::new(&contract, snapshot, h(22), String::new(), detail, None)?;
        Ok((contract, saved))
    }

    fn acceptance(block: u64) -> Result<Detail> {
        use kaspa_consensus_core::evm::model_market::refusal;
        use pq_account::{Migration, Outcome};
        let h = Hash64::from_u64_word;
        let (_, old) = fixture()?;
        let credited = Migration {
            transaction:[1; 32].into(), transaction_index:3, log_index:6, sequence:2,
            model:h(15), recipient:h(30), outcome:Outcome::Credited(12),
        };
        let refused = Migration {
            log_index:7, sequence:3, recipient:h(31), outcome:Outcome::Refused(refusal::RELEASES_NOTHING), ..credited
        };
        let mut at = old.detail;
        at.block = h(block);
        at.daa = 115;
        at.migrations = vec![credited, refused];
        Ok(at)
    }

    #[test]
    fn registration_origin_uses_the_saved_account_not_an_earlier_receipt() -> Result<()> {
        let (contract,mut saved) = fixture()?;
        saved.receipt = Some(acceptance(12)?);
        let bytes = serde_json::to_vec(&saved).unwrap();
        let mut saved = Saved::decode(&contract, binding(&contract,&bytes)?, &bytes)?;
        let registration = saved.registration(&contract)?;
        assert_eq!(registration.block,saved.snapshot.selected);
        assert_eq!(registration.daa,saved.snapshot.daa);
        assert_eq!(registration.root,saved.detail.state_root);
        assert_eq!(registration.account.generation,9_007_199_254_740_993);
        saved.snapshot.account = None;
        assert!(saved.registration(&contract).is_err());
        Ok(())
    }

    #[test]
    fn pq_checkpoint_reopens_an_earlier_acceptance_only_for_the_same_owner_and_publication() -> Result<()> {
        let (contract, mut old) = fixture()?;
        let original = serde_json::to_value(&old).unwrap();
        assert!(original.get("receipt").is_none());
        old.receipt = Some(acceptance(12)?);
        let bytes = serde_json::to_vec(&old).unwrap();
        let digest = binding(&contract, &bytes)?;
        let saved = Saved::decode(&contract, digest, &bytes)?;
        let display = saved.display(&contract)?;
        assert_eq!(display["assetDetail"]["block"], json!(saved.snapshot.selected));
        assert_eq!(display["migrationAssetDetail"]["block"], json!(Hash64::from_u64_word(12)));
        assert_eq!(display["migrationAssetDetail"]["positionMigrationReceipts"][0]["creditedAtoms"], "1200000000");
        let other = Hash64::from_u64_word(90);
        for key in ["selected", "owner", "genesis", "address", "view", "importEpoch", "virtualGeneration"] {
            let mut wrong = acceptance(12)?;
            match key {
                "selected" => wrong.selected = other,
                "owner" => wrong.owner = other,
                "genesis" => wrong.genesis = other,
                "address" => wrong.address = EvmAddress::from_bytes([7;20]),
                "view" => wrong.view = pq_account::NATIVE_VIEW.into(),
                "importEpoch" => wrong.import_epoch += 1,
                _ => wrong.virtual_generation -= 1,
            }
            assert!(migration::check_target(&contract, &old.detail, &wrong).is_err(), "{key}");
        }
        old.receipt.as_mut().unwrap().migrations[0].recipient = other;
        assert!(Saved::decode(&contract, digest, &serde_json::to_vec(&old).unwrap()).is_err());
        Ok(())
    }

    #[test]
    fn pq_migration_rechecks_the_original_even_after_its_observing_tip_detaches() -> Result<()> {
        let original = acceptance(12)?;
        let (_, mut now) = fixture()?;
        now.detail.block = Hash64::from_u64_word(48);
        now.detail.selected = now.detail.block;
        now.detail.virtual_generation = 4;
        let mut past = acceptance(12)?;
        past.selected = now.detail.block;
        past.virtual_generation = 4;
        let history = migration::compare(&original, true, Some(&past), &now.detail, &now.detail)?;
        assert_eq!(history["retained"].as_array().unwrap().len(), 2);
        assert_eq!(history["retained"][0]["creditedRecipient"], json!(Hash64::from_u64_word(30)));
        assert!(history["retained"][1]["creditedRecipient"].is_null());
        assert!(history["retained"][1]["creditedAtoms"].is_null());
        assert_eq!(history["retained"][1]["requestedRecipient"], json!(Hash64::from_u64_word(31)));
        assert_eq!(history["withdrawn"], json!([]));
        assert_eq!(history["added"], json!([]));
        let same = migration::compare(&original, true, Some(&past), &now.detail, &past)?;
        assert_eq!(same["added"], json!([]));
        assert_eq!(same["retained"], history["retained"]);
        assert!(migration::compare(&original, true, None, &now.detail, &now.detail).is_err());
        assert!(migration::compare(&original, false, None, &now.detail, &past).is_err());
        past.virtual_generation += 1;
        assert!(migration::compare(&original, true, Some(&past), &now.detail, &now.detail).is_err());
        past.virtual_generation -= 1;
        past.migrations[0].recipient = Hash64::from_u64_word(39);
        assert!(migration::compare(&original, true, Some(&past), &now.detail, &now.detail).is_err());
        Ok(())
    }

    #[test]
    fn pq_migration_retreat_compares_the_accepted_block_to_the_removed_suffix() -> Result<()> {
        use migration::on_remaining_branch;
        let h = Hash64::from_u64_word;
        assert!(on_remaining_branch(&[h(5), h(4)], h(5), h(3), h(3))?);
        assert!(!on_remaining_branch(&[h(5), h(4)], h(5), h(4), h(3))?);
        assert!(!on_remaining_branch(&[h(5)], h(5), h(5), h(3))?);
        assert!(on_remaining_branch(&[], h(5), h(4), h(3)).is_err());
        assert!(on_remaining_branch(&[h(5), h(4)], h(5), h(3), h(4)).is_err());
        Ok(())
    }

    #[test]
    fn pq_migration_reacceptance_reports_withdrawn_credit_and_new_refusal_separately() -> Result<()> {
        let (_, now) = fixture()?;
        let mut original = acceptance(12)?;
        let mut next = acceptance(13)?;
        next.migrations[0].outcome = next.migrations[1].outcome;
        next.migrations[1].outcome = pq_account::Outcome::Credited(5);
        next.migrations[1].log_index += 1;
        // The same transaction cannot be selected twice on one branch.
        assert!(migration::compare(&original, true, Some(&original), &now.detail, &next).is_err());
        assert!(migration::compare(&original, false, None, &now.detail, &next).is_err());
        original.selected = Hash64::from_u64_word(23);
        let changed = migration::compare(&original, false, None, &now.detail, &next)?;
        assert_eq!(changed["previousStillSelected"], false);
        assert_eq!(changed["retained"], json!([]));
        assert_eq!(changed["withdrawn"][0]["block"], json!(original.block));
        assert_eq!(changed["withdrawn"][0]["creditedWhole"], "12");
        assert!(changed["added"][0]["creditedRecipient"].is_null());
        assert!(changed["added"][0]["refusalCode"].is_number());
        assert_eq!(changed["added"][1]["block"], json!(next.block));
        assert_eq!(changed["added"][1]["logIndex"], 8);
        assert_eq!(changed["added"][1]["creditedAtoms"], "500000000");
        assert!(changed["migrationComplete"].is_null() && changed["recoveryAccepted"].is_null());
        assert_eq!(changed["spendingAuthorized"], false);
        for row in &mut next.migrations {
            row.transaction = [2;32].into();
        }
        let rechecked = acceptance(12)?;
        let added = migration::compare(&original, true, Some(&rechecked), &now.detail, &next)?;
        assert_eq!(added["retained"].as_array().unwrap().len(), 2);
        assert_eq!(added["added"].as_array().unwrap().len(), 2);
        assert_eq!(added["withdrawn"], json!([]));
        Ok(())
    }

    #[test]
    fn pq_reopened_migrations_reject_split_transactions_and_impossible_writer_order() -> Result<()> {
        let (contract, mut old) = fixture()?;
        let mut receipt = acceptance(12)?;
        receipt.migrations[1].transaction_index += 1;
        old.receipt = Some(receipt);
        assert!(old.check(&contract).is_err());
        let mut receipt = acceptance(12)?;
        // Every extra action consumes a distinct log in the block.
        receipt.migrations[1].sequence += 1;
        old.receipt = Some(receipt);
        assert!(old.check(&contract).is_err());
        old.receipt.as_mut().unwrap().migrations[1].log_index += 1;
        old.check(&contract)?;
        old.detail.migrations = old.receipt.take().unwrap().migrations;
        old.detail.header_evm_root = Hash64::default();
        assert!(old.check(&contract).is_err());
        Ok(())
    }

    #[test]
    fn pq_rediscovery_matches_all_requests_on_the_added_suffix_and_uses_fresh_amounts() -> Result<()> {
        use migration::transaction_result;
        let (_, now) = fixture()?;
        let tip = &now.detail;
        let original = acceptance(12)?;
        let mut fresh = acceptance(13)?;
        let added = [fresh.block, tip.block];
        let prior = &original.migrations;
        fresh.migrations[0].outcome = prior[1].outcome;
        fresh.migrations[1].outcome = pq_account::Outcome::Credited(5);
        for row in &mut fresh.migrations {
            row.transaction_index = 4;
            row.sequence += 1;
            row.log_index += 2;
        }
        let found = transaction_result(prior, Some((&fresh, 4)), tip, tip, &added)?;
        assert_eq!(found["status"], "selected");
        assert_eq!(found["inComparedBlock"], false);
        assert_eq!(found["receipts"][0]["requestedRecipient"], json!(prior[0].recipient));
        assert!(found["receipts"][0]["creditedRecipient"].is_null());
        assert!(found["receipts"][0]["creditedAtoms"].is_null());
        assert_eq!(found["receipts"][1]["creditedRecipient"], json!(prior[1].recipient));
        assert_eq!(found["receipts"][1]["creditedAtoms"], "500000000");
        assert_eq!(found["receipts"][1]["logIndex"], 9);
        assert_eq!(found["receipts"][1]["block"], json!(fresh.block));
        let explicit = transaction_result(prior, Some((&fresh, 4)), tip, &fresh, &added)?;
        assert_eq!(explicit["inComparedBlock"], true);
        assert!(explicit["receipts"].is_null());
        assert!(transaction_result(prior, Some((&fresh, 3)), tip, tip, &added).is_err());
        assert!(transaction_result(prior, Some((&fresh, 4)), tip, tip, &[tip.block]).is_err());
        fresh.virtual_generation -= 1;
        assert!(transaction_result(prior, Some((&fresh, 4)), tip, tip, &added).is_err());
        Ok(())
    }

    #[test]
    fn pq_rediscovery_keeps_missing_or_changed_writer_requests_unknown() -> Result<()> {
        use migration::transaction_result;
        let (_, now) = fixture()?;
        let tip = &now.detail;
        let original = acceptance(12)?;
        let mut fresh = acceptance(13)?;
        let added = [fresh.block, tip.block];
        let prior = &original.migrations;
        let missing = transaction_result(prior, None, tip, tip, &added)?;
        assert_eq!(missing["status"], "unknown");
        assert!(missing["receipts"].is_null());
        fresh.migrations[0].recipient = Hash64::from_u64_word(94);
        assert_eq!(transaction_result(prior, Some((&fresh, 3)), tip, tip, &added)?, missing);
        fresh.migrations[0] = prior[0];
        fresh.migrations.pop();
        assert_eq!(transaction_result(prior, Some((&fresh, 3)), tip, tip, &added)?, missing);
        fresh.migrations.push(prior[1]);
        fresh.migrations[1].transaction = [2; 32].into();
        assert_eq!(transaction_result(prior, Some((&fresh, 3)), tip, tip, &added)?, missing);
        Ok(())
    }

    #[test]
    fn pq_checkpoint_binds_the_owner_profile_and_exact_original_bytes() -> Result<()> {
        let (mut contract, saved) = fixture()?;
        let bytes = serde_json::to_vec(&saved).unwrap();
        let digest = binding(&contract, &bytes)?;
        let handle = format!("{PREFIX}{}", faster_hex::hex_string(&digest));
        let reopened = Saved::decode(&contract, reference(&handle)?, &bytes)?;
        let doc = reopened.display(&contract)?;
        assert_eq!(doc["generation"], "9007199254740993");
        assert_eq!(doc["virtualGeneration"], u64::MAX.to_string());
        assert_eq!(doc["nonce"], u64::MAX.to_string());
        assert_eq!(doc["assetDetail"]["legacyPositions"][0]["whole"], "5");
        assert_eq!(doc["spendingAuthorized"], false);
        assert!(reference(&format!("wallet-market-v1:{}", "0".repeat(64))).is_err());
        assert!(reference(&format!("{PREFIX}{}", "A".repeat(64))).is_err());
        let mut changed = bytes.clone();
        changed.push(b' ');
        assert!(Saved::decode(&contract, digest, &changed).is_err());
        contract.owner = Hash64::from_u64_word(90);
        assert!(Saved::decode(&contract, digest, &bytes).is_err());
        contract.owner = saved.snapshot.owner;
        contract.consensus_schedule_id = Hash::from(14u64);
        assert!(Saved::decode(&contract, digest, &bytes).is_err());
        Ok(())
    }

    #[test]
    fn pq_recheck_separates_rotation_republication_missing_history_and_removal() -> Result<()> {
        let (contract, saved) = fixture()?;
        let (_, mut current) = fixture()?;
        current.detail.import_epoch += 1;
        current.detail.virtual_generation = 9;
        let compare = |current: &Saved, row: Option<&Detail>, selected| {
            saved.compare(&contract, &current.snapshot, &current.detail, row, selected)
        };
        let same = compare(&current, Some(&current.detail), true)?;
        assert_eq!(same["authorityChanged"], false);
        assert!(compare(&current, None, false).is_err());
        current.snapshot.account.as_mut().unwrap().generation += 1;
        assert!(compare(&current, Some(&current.detail), true).is_err());
        let (_, mut past) = fixture()?;
        current.snapshot.selected = Hash64::from_u64_word(24);
        current.detail.selected = current.snapshot.selected;
        current.detail.block = current.snapshot.selected;
        past.detail.selected = current.snapshot.selected;
        past.detail.import_epoch = current.detail.import_epoch;
        past.detail.virtual_generation = current.detail.virtual_generation;
        let rotated = compare(&current, Some(&past.detail), true)?;
        assert_eq!(rotated["status"], "selected");
        assert_eq!(rotated["authorityChanged"], true);
        assert!(rotated["recoveryAccepted"].is_null());
        assert!(compare(&current, None, true).is_err());
        past.detail.positions[0].whole += 1;
        assert!(compare(&current, Some(&past.detail), true).is_err());
        past.detail.positions[0].whole -= 1;
        past.detail.virtual_generation += 1;
        assert!(compare(&current, Some(&past.detail), true).is_err());
        let removed = compare(&current, None, false)?;
        assert_eq!(removed["status"], "previousSelectionRemoved");
        assert_eq!(removed["previousDetailRechecked"], false);
        assert_eq!(removed["previous"]["assetDetail"]["legacyPositions"][0]["whole"], "5");
        Ok(())
    }

    #[test]
    fn pq_recheck_never_carries_a_withdrawn_freeze_into_the_current_authority() -> Result<()> {
        let (mut contract, mut old) = fixture()?;
        let (_, mut current) = fixture()?;
        let (_, keys) = contract.recovery.as_ref().unwrap().checked()?;
        let parent = Hash64::from_u64_word(23);
        let context = misaka_pq_auth::freeze::FreezeContext {
            network:contract.domain(), parent, generation:3, recovery_keys:&keys,
        };
        old.detail.freeze = Some(Freeze {
            signed_parent:parent, decision:context.message(120).unwrap(), boundary:120, roster_generation:3,
        });
        old.snapshot.normal_active = false;
        old.detail.normal_active = false;
        old.check(&contract)?;
        current.snapshot.selected = Hash64::from_u64_word(25);
        current.detail.selected = current.snapshot.selected;
        current.detail.block = current.snapshot.selected;
        let mut prior: Detail = serde_json::from_slice(&serde_json::to_vec(&old.detail).unwrap()).unwrap();
        prior.selected = current.snapshot.selected;
        assert!(old.compare(&contract, &current.snapshot, &current.detail, Some(&prior), true).is_err());
        let removed = old.compare(&contract, &current.snapshot, &current.detail, None, false)?;
        assert_eq!(removed["previous"]["normalActive"], false);
        assert_eq!(removed["status"], "previousSelectionRemoved");
        assert!(removed["recoveryAccepted"].is_null());
        contract.recovery = None;
        assert!(old.check(&contract).is_err());
        Ok(())
    }
}
