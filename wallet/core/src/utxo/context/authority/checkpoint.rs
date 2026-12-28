//! Immutable PQ account observations. A handle never authorizes an input or
//! asserts the cause of a key change. Storage is independent of signed rows.
use super::*;
use crate::{rpc::DynRpcApi, utxo::payments::pq_checkpoint};
use kaspa_rpc_core::{market_position::PositionPublication, pq_account::{self, Detail}};
use sha2::{Digest, Sha256};

const PREFIX: &str = "wallet-pq-observation-v1:";

#[derive(Clone, Copy)]
pub(super) enum Mode<'a> {
    Current,
    At(Hash64),
    Remember,
    Recheck(&'a str),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Saved {
    snapshot: Snapshot,
    parent: Hash64,
    salt: String,
    detail: Detail,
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

fn removal_shape(old: Hash64, tip: Hash64, removed: &[Hash64], added: &[Hash64]) -> Result<()> {
    if removed.len() > 32 || added.len() > 262_144 {
        return Err(missing());
    }
    let mut seen = std::collections::BTreeSet::new();
    if removed.first() != Some(&old) || removed.contains(&tip)
        || removed.iter().chain(added).any(|&id| id == Hash64::default() || !seen.insert(id))
        || (seen.contains(&tip) && added.last() != Some(&tip))
    {
        return Err(Error::StaleUtxoObservation);
    }
    Ok(())
}

async fn verify_removal(rpc: &DynRpcApi, old: Hash64, tip: Hash64) -> Result<()> {
    use kaspa_rpc_core::{RpcDataVerbosityLevel, market_action::ActionCheckpoint};
    let page = rpc.get_virtual_chain_from_block(old, false, Some(0)).await.map_err(|_| missing())?;
    let removed = &page.removed_chain_block_hashes;
    let added = &page.added_chain_block_hashes;
    removal_shape(old, tip, removed, added)?;
    if !page.accepted_transaction_ids.is_empty() {
        return Err(Error::StaleUtxoObservation);
    }
    if !added.is_empty() {
        // Reuse the bounded, dual-projection path check through the live tip.
        // No transaction is being relocated by this account observation.
        let path = ActionCheckpoint::withdrawal_path(rpc, old, tip).await.map_err(|_| missing())?;
        if &path.removed_chain_block_hashes != removed || !path.added_chain_block_hashes.starts_with(added) {
            return Err(Error::StaleUtxoObservation);
        }
    } else {
        // A retreat to an ancestor has no added suffix to authenticate.
        // Match both projections and follow every detached header to the
        // tip whose live header and account were checked by the caller.
        let details = rpc.get_virtual_chain_from_block_v2(old, Some(RpcDataVerbosityLevel::Low), Some(0))
            .await.map_err(|_| missing())?;
        if details.removed_chain_block_hashes.as_slice() != removed.as_slice()
            || !details.added_chain_block_hashes.is_empty() || !details.chain_block_accepted_transactions.is_empty()
        {
            return Err(Error::StaleUtxoObservation);
        }
        let mut cursor = old;
        for &block in removed {
            if block != cursor { return Err(Error::StaleUtxoObservation); }
            cursor = crate::utxo::payments::checked_history_parent(rpc, block, false).await.map_err(|_| missing())?;
        }
        if cursor != tip { return Err(Error::StaleUtxoObservation); }
    }
    Ok(())
}

impl Saved {
    pub(super) fn new(contract: &Contract, snapshot: Snapshot, parent: Hash64, salt: String, detail: Detail) -> Result<Self> {
        let saved = Self { snapshot, parent, salt, detail };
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
            || d.state_root == Hash64::default() || d.normal_active != s.normal_active
            || d.normal_active != d.freeze.is_none_or(|f| d.daa < f.boundary)
            || pq_account::reader(&d.view) != Reader::from_view(&contract.view)
        {
            return Err(invalid());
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
        Ok(old)
    }

    async fn selected(&self, rpc: &DynRpcApi) -> Result<bool> {
        let id = self.snapshot.selected;
        let raw = rpc.get_block(id, false).await.map_err(|_| missing())?;
        let header = Header::try_from(&raw.header)?;
        let verbose = raw.verbose_data.ok_or_else(missing)?;
        if raw.header.hash != id || header.hash != id || verbose.hash != id
            || kaspa_consensus_core::hashing::header::hash(&header) != id
            || header.daa_score != self.snapshot.daa || verbose.selected_parent_hash != self.parent
            || header.palw_state_root != self.detail.header_palw_root || header.evm_commitment_root != self.detail.header_evm_root
            || (header.version == kaspa_consensus_core::header::GC2_HEADER_VERSION && header.gc2_extension.security_parent != self.parent)
        {
            return Err(Error::StaleUtxoObservation);
        }
        Ok(verbose.is_chain_block)
    }

    // Only publication coordinates can change on an unchanged historical block.
    fn same_detail(&self, other: &Detail) -> bool {
        let old = &self.detail;
        old.view == other.view && old.genesis == other.genesis && old.owner == other.owner && old.address == other.address
            && old.block == other.block && old.daa == other.daa && old.state_root == other.state_root
            && old.header_palw_root == other.header_palw_root && old.header_evm_root == other.header_evm_root
            && old.normal_active == other.normal_active && old.freeze == other.freeze
            && old.positions == other.positions && old.migrations == other.migrations
    }

    fn compare(
        &self, contract: &Contract, current: &Snapshot, current_detail: &Detail, retained: Option<&Detail>, selected: bool,
    ) -> Result<Value> {
        if selected {
            let previous = retained.ok_or_else(missing)?;
            if previous.selected != current.selected || previous.import_epoch != current_detail.import_epoch
                || previous.virtual_generation != current_detail.virtual_generation || !self.same_detail(previous)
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
        detail: Option<&Detail>, salt: &str,
    ) -> Result<Value> {
        if self.salt != salt {
            return Err(invalid());
        }
        let detail = detail.ok_or_else(missing)?;
        let old = self.snapshot.selected;
        let selected = self.selected(rpc).await?;
        let historical;
        let retained = if !selected {
            // A pruned header or a missing asset view is never a withdrawal.
            verify_removal(rpc, old, current.selected).await?;
            None
        } else if old == current.selected {
            Some(detail)
        } else {
            historical = pq_account::observe(
                rpc, Reader::from_view(&contract.view).ok_or_else(bad)?, contract.genesis, current, old,
            ).await.map_err(Error::custom)?.ok_or_else(missing)?;
            Some(&historical)
        };
        if publication.selected_block() != current.selected
            || !detail.matches_publication(publication.import_epoch(), publication.virtual_generation())
            || self.selected(rpc).await? != selected
        {
            return Err(Error::StaleUtxoObservation);
        }
        self.compare(contract, current, detail, retained, selected)
    }
}

impl UtxoContext {
    /// Reopen a local checkpoint without a connection. The selected status
    /// and current funds are deliberately unknown until an online recheck.
    pub async fn read_saved_pq_account(&self, trusted_contract: &str, owner: &str, handle: &str) -> Result<String> {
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
        Ok(json!({
            "status":"historicalOnly","previous":result?.display(&contract)?,
            "stillSelected":null,"spendingAuthorized":false,"recoveryAccepted":null,"migrationComplete":null,
        }).to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{evm::EvmAddress, network::NetworkType, pq_accounts::wallet::{Authority, Freeze}};

    #[test]
    fn pq_removal_requires_a_unique_old_prefix_and_terminal_live_tip() {
        let h = Hash64::from_u64_word;
        let check = |removed: &[Hash64], added: &[Hash64]| removal_shape(h(1), h(5), removed, added);
        assert!(check(&[h(1), h(2)], &[]).is_ok());
        assert!(check(&[h(1)], &[h(3), h(5)]).is_ok());
        assert!(check(&[h(1)], &[h(3)]).is_ok()); // prefix, still needs the full path
        assert!(check(&[], &[h(5)]).is_err());
        assert!(check(&[h(2), h(1)], &[]).is_err());
        assert!(check(&[h(1), h(2)], &[h(2)]).is_err());
        assert!(check(&[h(1), h(5)], &[]).is_err());
        assert!(check(&[h(1)], &[h(5), h(3)]).is_err());
        assert!(check(&[h(1)], &[Hash64::default()]).is_err());
        assert!(check(&(1..=33).map(h).collect::<Vec<_>>(), &[]).is_err());
    }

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
        let saved = Saved::new(&contract, snapshot, h(22), String::new(), detail)?;
        Ok((contract, saved))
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
