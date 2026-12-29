//! RFC-0001. Read a selected account against an independently pinned owner
//! and schedule. This observation alone never authorizes a signature.
mod checkpoint;
use checkpoint::{Mode, Saved};
use super::UtxoContext;
use crate::{error::Error, result::Result, utxo::payments::observation_guard};
use kaspa_consensus_core::{
    Hash, Hash64, config::params::Params, evm::EvmU256, header::Header, network::NetworkId,
    palw_attempt_v2::palw_network_domain_v2_for,
    pq_accounts::{FalconSchedule, internal_address, wallet::{NATIVE_VIEW, Reader, Snapshot, VIEW}},
};
use kaspa_rpc_core::{GetPalwFenceScheduleRequest, GetPalwFenceScheduleResponse, GetPalwNodeStatusResponse};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Contract {
    view: String,
    network: NetworkId,
    genesis: Hash64,
    consensus_params_id: Hash,
    consensus_schedule_id: Hash,
    owner: Hash64,
    activation_daa: String,
    legacy_reserved: bool,
    falcon: Option<Boundary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recovery: Option<Recovery>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Recovery {
    generation: String,
    // Public, ordered 64-byte SLH verification keys in the trusted profile.
    roster: Vec<Hash64>,
}

impl Recovery {
    fn checked(&self) -> Result<(u64, Vec<[u8; 64]>)> {
        let generation = number(&self.generation)?;
        let keys = self.roster.iter().copied().map(Hash64::as_bytes).collect::<Vec<_>>();
        if keys.contains(&[0; 64]) || !misaka_pq_auth::freeze::valid_roster(&keys) {
            return Err(bad());
        }
        Ok((generation, keys))
    }

    fn matches(&self, network: Hash64, freeze: kaspa_consensus_core::pq_accounts::wallet::Freeze) -> Result<bool> {
        let (generation, keys) = self.checked()?;
        let context = misaka_pq_auth::freeze::FreezeContext {
            network, parent:freeze.signed_parent, generation, recovery_keys:&keys,
        };
        Ok(freeze.roster_generation == generation && freeze.signed_parent != Hash64::default()
            && context.message(freeze.boundary) == Some(freeze.decision))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Boundary {
    register_from: String,
    spend_from: String,
    generation: String,
    suite: u32,
}

fn bad() -> Error {
    Error::custom("invalid or unapproved PQ account read contract")
}

fn number(raw: &str) -> Result<u64> {
    raw.parse::<u64>().ok().filter(|n| n.to_string() == raw).ok_or_else(bad)
}

impl Contract {
    fn domain(&self) -> Hash64 {
        palw_network_domain_v2_for(self.network.to_string().as_bytes(), Some(self.genesis))
    }

    fn check(&self, network: NetworkId, owner: Hash64) -> Result<Option<FalconSchedule>> {
        let activation = number(&self.activation_daa)?;
        if let Some(profile) = &self.recovery {
            profile.checked()?;
        }
        if self.network != network || self.genesis == Hash64::default()
            || self.consensus_params_id == Hash::default() || self.consensus_schedule_id == Hash::default()
            || self.owner != owner || owner == Hash64::default() || activation == u64::MAX
        {
            return Err(bad());
        }
        match (Reader::from_view(&self.view), &self.falcon) {
            (Some(Reader::Native), None) => Ok(None),
            (Some(Reader::Falcon), Some(boundary)) => {
                let schedule = FalconSchedule {
                    genesis: self.genesis, suite: boundary.suite, generation: number(&boundary.generation)?,
                    register_from: number(&boundary.register_from)?, spend_from: number(&boundary.spend_from)?,
                };
                if !schedule.valid(activation) {
                    return Err(bad());
                }
                Ok(Some(schedule))
            }
            _ => Err(bad()),
        }
    }

    fn check_status(&self, status: &GetPalwNodeStatusResponse) -> Result<()> {
        if status.genesis_hash != self.genesis.to_string()
            || status.consensus_params_id != self.consensus_params_id.to_string()
            || status.consensus_schedule_id != self.consensus_schedule_id.to_string()
            || !status.import_session_available || !status.pruning_import_stable || !status.import_session_point.is_empty()
            || !matches!(status.import_session_phase.as_str(), "idle" | "legacy-stable")
        {
            return Err(Error::StaleUtxoObservation);
        }
        Ok(())
    }

    fn inspect(&self, tip: Hash64, daa: u64, reply: &GetPalwFenceScheduleResponse) -> Result<Value> {
        let boundary = self.check(self.network, self.owner)?;
        if !reply.available || !reply.found || reply.now_daa != daa || daa < number(&self.activation_daa)? {
            return Err(Error::custom("PQ authority unavailable at selected block"));
        }
        // Parse directly in Rust so generations, amounts and nonces never
        // cross a JavaScript number. Absent fields are not explicit nulls.
        let row = Snapshot::from_rpc(&reply.view_json).map_err(Error::custom)?;
        if (row.selected, row.daa, row.network, row.owner) != (tip, daa, self.domain(), self.owner)
            || row.address.as_bytes() != internal_address(row.network, row.owner)
            || (!row.evm_exists && (row.balance != EvmU256::ZERO || row.nonce != 0))
            || row.account.is_some_and(|account| account.key_commitment == Hash64::default()
                || account.falcon.is_some_and(|(_, key)| key == Hash64::default() || account.dual_required
                    || boundary.is_none_or(|s| daa < s.register_from)))
        {
            return Err(Error::StaleUtxoObservation);
        }
        Ok(json!({
            "view": self.view, "network": self.network.to_string(), "genesis": self.genesis, "selected": tip,
            "owner": row.owner, "address": row.address, "daa": daa.to_string(), "activationDaa": self.activation_daa,
            "normalActive": row.normal_active, "registered": row.account.is_some(),
            "generation": row.account.map(|a| a.generation.to_string()),
            "keyCommitment": row.account.map(|a| a.key_commitment), "dualRequired": row.account.map(|a| a.dual_required),
            "falconSchedule": self.falcon,
            "falconRegisterBoundaryReached": boundary.map(|s| daa >= s.register_from),
            "falconSpendBoundaryReached": boundary.map(|s| daa >= s.spend_from),
            "falconBinding": row.account.and_then(|a| a.falcon).map(|(generation, key)| json!({
                "generation": generation.to_string(), "keyDigest": key
            })),
            "evmExists": row.evm_exists, "balanceWeiHex": row.balance.to_string(), "nonce": row.nonce.to_string(),
            "depositLocked": row.deposit_locked, "positionOrSettlement": row.position_or_settlement,
            "legacyReservedByProfile": self.legacy_reserved, "migrationComplete": null,
            "recoveryEligible": null, "recoveryAccepted": null, "spendingAuthorized": false,
        }))
    }
}

fn parse_block(block: &str) -> Result<Hash64> {
    if block.len() != 128 {
        return Err(bad());
    }
    block.parse::<Hash64>().ok().filter(|h| *h != Hash64::default()).ok_or_else(bad)
}

impl UtxoContext {
    /// Export the read profile for one owner from the application's approved
    /// configuration. Never take this JSON from the node being queried.
    pub fn pq_account_read_contract(params: &Params, reader: Reader, owner: Hash64) -> Result<String> {
        let launch = reader.launch(params).ok_or_else(bad)?;
        let domain = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
        let contract = Contract {
            view: match reader { Reader::Falcon => VIEW, Reader::Native => NATIVE_VIEW }.into(),
            network: params.net, genesis: params.genesis.hash,
            consensus_params_id: params.consensus_params_id(), consensus_schedule_id: params.consensus_schedule_id(),
            owner, activation_daa: launch.activation_daa.to_string(),
            legacy_reserved: launch.legacy_reserved.binary_search(&internal_address(domain, owner)).is_ok(),
            recovery: Some(Recovery {
                generation: launch.recovery_generation.to_string(),
                roster: launch.recovery_roster.iter().copied().map(Hash64::from_bytes).collect(),
            }),
            falcon: launch.falcon.map(|s| Boundary {
                register_from: s.register_from.to_string(), spend_from: s.spend_from.to_string(),
                generation: s.generation.to_string(), suite: s.suite,
            }),
        };
        contract.check(params.net, owner)?;
        serde_json::to_string(&contract).map_err(|_| bad())
    }

    /// Read-only. Re-read the whole snapshot on reconnect or branch change.
    pub async fn observe_pq_account(&self, trusted_contract: &str, owner: &str) -> Result<String> {
        self.pq_observation(trusted_contract, owner, Mode::Current).await
    }

    /// Compare a public backup against the current selected generation.
    /// With a requested policy, also preview the ordinary enrollment or
    /// rotation digest. This is not a header-committed parent observation,
    /// a recovery permission, proof of possession or submission approval.
    pub async fn review_pq_public_keys(
        &self, params: &Params, reader: Reader, owner: Hash64, keys: &[u8], candidate_dual: Option<bool>,
    ) -> Result<String> {
        let contract = Self::pq_account_read_contract(params, reader, owner)?;
        let launch = reader.launch(params).ok_or_else(bad)?;
        self.pq_observation(&contract, &owner.to_string(), Mode::PublicKeys { keys, candidate_dual, launch }).await
    }

    /// Current authority and the selected legacy POSITION receipts from a
    /// specified accepting block. The two points are independently labelled.
    pub async fn observe_pq_account_at(&self, trusted_contract: &str, owner: &str, block: &str) -> Result<String> {
        self.pq_observation(trusted_contract, owner, Mode::At(parse_block(block)?)).await
    }

    /// Read a complete selected account, including its freeze and migration
    /// detail. Keep the returned checkpoint handle for a later comparison.
    pub async fn remember_pq_account(&self, trusted_contract: &str, owner: &str) -> Result<String> {
        self.pq_observation(trusted_contract, owner, Mode::Remember).await
    }

    /// Recheck a local checkpoint against the current selected branch. The
    /// original is retained even when its block leaves the selected chain.
    pub async fn recheck_pq_account(&self, trusted_contract: &str, owner: &str, handle: &str) -> Result<String> {
        self.pq_observation(trusted_contract, owner, Mode::Recheck(handle)).await
    }

    /// Keep a selected accepting block and the current account together.
    /// The accepting block may predate the tip used to observe it.
    pub async fn remember_pq_account_at(&self, trusted_contract: &str, owner: &str, block: &str) -> Result<String> {
        self.pq_observation(trusted_contract, owner, Mode::RememberAt(parse_block(block)?)).await
    }

    /// Compare the saved receipt block with a selected block on the current
    /// publication. No intervening activity is inferred from this comparison.
    pub async fn recheck_pq_account_at(&self, trusted_contract: &str, owner: &str, handle: &str, block: &str) -> Result<String> {
        self.pq_observation(trusted_contract, owner, Mode::RecheckAt(handle, parse_block(block)?)).await
    }

    async fn pq_observation(&self, trusted_contract: &str, owner: &str, mode: Mode<'_>) -> Result<String> {
        let contract = Contract::parse(trusted_contract, owner, self.processor().network_id()?)?;
        let owner = contract.owner;
        let processor = self.processor();
        let generation = processor.utxo_observation_generation();
        let network = contract.network;
        let rpc = processor.try_rpc_api().ok_or(Error::NotConnected)?;
        let current = observation_guard(&rpc, &format!("wallet/pq/{owner}"))?;
        let ready = || {
            current()?;
            if !self.network_matches_processor() || !processor.is_running() || !processor.is_synced()
                || processor.utxo_observation_generation() != generation || processor.network_id()? != network
                || !processor.try_rpc_api().is_some_and(|bound| Arc::ptr_eq(&bound, &rpc))
            {
                return Err(Error::StaleUtxoObservation);
            }
            Ok(())
        };
        ready()?;
        // Start the observation clock before opening the local checkpoint.
        // A stale failure must be suppressed just like a stale RPC success.
        let result = async {
            let previous = match mode {
                Mode::Recheck(handle) | Mode::RecheckAt(handle, _) => Some(Saved::load(&contract, handle).await?),
                _ => None,
            };
            ready()?;
            let (mut result, checkpoint) = contract.read_selected(rpc.as_ref(), mode, previous.as_ref()).await?;
            ready()?;
            if let Some((saved, publication)) = checkpoint {
                let handle = saved.save(&contract).await?;
                ready()?;
                saved.after_save(&contract, rpc.as_ref(), &publication).await?;
                result["accountCheckpoint"] = json!(handle);
            }
            Ok(result.to_string())
        }.await;
        ready()?;
        result
    }
}

impl Contract {
    fn parse(raw: &str, owner: &str, network: NetworkId) -> Result<Self> {
        // Up to 64 public 128-character keys plus schedule and owner bindings.
        if raw.len() > 16 * 1024 || owner.len() != 128 {
            return Err(bad());
        }
        let owner = owner.parse::<Hash64>().map_err(|_| bad())?;
        let contract: Self = serde_json::from_str(raw).map_err(|_| bad())?;
        contract.check(network, owner)?;
        Ok(contract)
    }

    async fn read_selected(
        &self, rpc: &crate::rpc::DynRpcApi, mode: Mode<'_>, previous: Option<&Saved>,
    ) -> Result<(Value, Option<(Saved, kaspa_rpc_core::market_position::PositionPublication)>)> {
        let contract = self;
        let (network, owner) = (self.network, self.owner);
        let block = if let Mode::At(block) = mode { Some(block) } else { None };
        let before = rpc.get_palw_node_status().await?;
        contract.check_status(&before)?;
        let info = rpc.get_server_info().await?;
        if info.network_id != network || !info.is_synced {
            return Err(Error::StaleUtxoObservation);
        }
        let tip = rpc.get_sink().await?.sink;
        let publication = kaspa_rpc_core::market_position::PositionPublication::read(rpc, network, contract.genesis, tip).await?;
        let raw = rpc.get_block(tip, false).await?;
        let header = Header::try_from(&raw.header)?;
        let parent = raw.verbose_data.as_ref().ok_or(Error::StaleUtxoObservation)?.selected_parent_hash;
        if tip == Hash64::default() || raw.header.hash != tip || header.hash != tip
            || kaspa_consensus_core::hashing::header::hash(&header) != tip
            || !raw.verbose_data.is_some_and(|v| v.hash == tip && v.is_chain_block)
            || (header.version == kaspa_consensus_core::header::GC2_HEADER_VERSION && header.gc2_extension.security_parent != parent)
            || publication.import_epoch() != Some(before.import_session_epoch)
            || publication.selected_daa().is_some_and(|daa| daa != header.daa_score)
        {
            return Err(Error::StaleUtxoObservation);
        }
        let request = GetPalwFenceScheduleRequest { view: contract.view.clone(), key: format!("{tip}:{owner}") };
        if header.daa_score < number(&contract.activation_daa)? {
            return Err(Error::custom("PQ account contract not yet active at selected block"));
        }
        let first = rpc.get_palw_fence_schedule(request.clone()).await?;
        let mut result = contract.inspect(tip, header.daa_score, &first)?;
        let subject = Snapshot::from_rpc(&first.view_json).map_err(Error::custom)?;
        let detail = kaspa_rpc_core::pq_account::observe(
            rpc, Reader::from_view(&contract.view).ok_or_else(bad)?, contract.genesis, &subject, block.unwrap_or(tip),
        ).await.map_err(Error::custom)?;
        let activation = number(&contract.activation_daa)?;
        if block.is_some() && detail.is_none()
            || detail.as_ref().is_some_and(|row| !row.matches_publication(publication.import_epoch(), publication.virtual_generation())
                || row.daa < activation || row.freeze.is_some_and(|f| f.boundary <= activation))
        {
            return Err(Error::custom("selected PQ asset history unavailable or outside the pinned profile"));
        }
        let registration = match (contract.check(network,owner)?,detail.as_ref()) {
            (Some(schedule),Some(row)) => kaspa_rpc_core::pq_account::credentials::observe(rpc,&subject,row,schedule)
                .await.map_err(Error::custom)?.map(|r|r.display(schedule)).transpose().map_err(Error::custom)?,
            _ => None,
        };
        let freeze_match = match (&contract.recovery, detail.as_ref().and_then(|row| row.freeze)) {
            (Some(profile), Some(freeze)) if profile.matches(contract.domain(), freeze)? => Some(true),
            (Some(_), Some(_)) => return Err(Error::StaleUtxoObservation),
            _ => None,
        };
        // A committed freeze is an immutable insertion. A historical
        // decision on the selected branch must still govern this owner.
        if block.is_some_and(|at| at != tip)
            && let Some(freeze) = detail.as_ref().and_then(|old| old.freeze)
        {
            let latest = kaspa_rpc_core::pq_account::observe(
                rpc, Reader::from_view(&contract.view).ok_or_else(bad)?, contract.genesis, &subject, tip,
            ).await.map_err(Error::custom)?.ok_or(Error::StaleUtxoObservation)?;
            if !latest.matches_publication(publication.import_epoch(), publication.virtual_generation())
                || latest.freeze != Some(freeze)
            {
                return Err(Error::StaleUtxoObservation);
            }
        }
        // In checkpoint modes assetDetail always belongs to the current
        // account tip. Only the optional receipt detail targets another block.
        let receipt = match mode {
            Mode::RememberAt(at) | Mode::RecheckAt(_, at) if at != tip => {
                let tip_detail = detail.as_ref().ok_or(Error::StaleUtxoObservation)?;
                Some(checkpoint::receipt_at(self, rpc, &subject, tip_detail, at).await?)
            }
            _ => None,
        };
        let comparison = if let Some(saved) = previous {
            Some(saved.recheck(self, rpc, &subject, &publication, detail.as_ref(), receipt.as_ref(), &before.drill_salt_id).await?)
        } else {
            None
        };
        let second = rpc.get_palw_fence_schedule(request).await?;
        let again = kaspa_rpc_core::market_position::PositionPublication::read(rpc, network, contract.genesis, tip).await?;
        let after = rpc.get_palw_node_status().await?;
        contract.check_status(&after)?;
        let server = rpc.get_server_info().await?;
        publication.check_again(&again, header.daa_score, info.virtual_daa_score)?;
        if server.virtual_daa_score != info.virtual_daa_score || contract.inspect(tip, header.daa_score, &second)? != result || !server.is_synced || server.network_id != network
            || rpc.get_sink().await?.sink != tip
        {
            return Err(Error::StaleUtxoObservation);
        }
        if let Mode::PublicKeys { keys, candidate_dual, launch } = mode {
            use kaspa_consensus_core::pq_accounts::wallet::public_keys;
            if publication.virtual_generation().is_none() || detail.is_none()
                || (launch.falcon.is_some() && registration.is_none())
            {
                return Err(Error::StaleUtxoObservation);
            }
            let matches = public_keys::selected_backup(owner, subject.account, keys).map_err(Error::custom)?;
            let preview = candidate_dual.map(|dual| {
                let (next, digest) = public_keys::candidate(&subject, &launch, keys, dual).map_err(Error::custom)?;
                Ok::<_, Error>(json!({
                    "operation":if subject.account.is_some() { "rotate" } else { "register" },
                    "generation":next.generation.to_string(),"keyCommitment":next.key_commitment,
                    "dualRequired":next.dual_required,"digest":digest,"networkDomain":subject.network,
                }))
            }).transpose()?;
            result["publicKeyReview"] = json!({
                "matchesSelectedKeySet":matches,"candidate":preview,"committedParentChecked":false,
                "possessionVerified":null,"independentRecoveryVerified":null,"submissionAuthorized":false,
            });
        }
        result["falconRegistration"] = json!(registration);
        result["assetDetail"] = json!(detail.as_ref().map(|row| {
            let mut facts = row.display();
            if row.freeze.is_some() && freeze_match != Some(true) {
                facts["freeze"] = Value::Null;
            }
            facts
        }));
        result["freezeDecisionMatchesProfile"] = json!(freeze_match);
        result["recoveryRosterGeneration"] = json!(contract.recovery.as_ref().map(|profile| &profile.generation));
        result["importEpoch"] = json!(after.import_session_epoch.to_string());
        result["virtualGeneration"] = json!(publication.virtual_generation().map(|n|n.to_string()));
        result["headerPalwStateRoot"] = json!(header.palw_state_root);
        result["headerEvmCommitmentRoot"] = json!(header.evm_commitment_root);
        result["selectedParent"] = json!(parent);
        if let Some(comparison) = comparison {
            result["accountHistory"] = comparison;
        }
        if let Some(at) = &receipt {
            result["migrationAssetDetail"] = at.display();
        }
        let checkpoint = if matches!(mode, Mode::Remember | Mode::RememberAt(_)) {
            let detail = detail.ok_or_else(|| Error::custom("complete PQ asset history unavailable; no checkpoint saved"))?;
            Some((Saved::new(self, subject, parent, before.drill_salt_id.clone(), detail, receipt)?, publication))
        } else {
            None
        };
        crate::misaka_preflight::check_read_bracket_v1(&Ok(before), &Ok(after)).map_err(|_| Error::StaleUtxoObservation)?;
        Ok((result, checkpoint))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{evm::EvmAddress, network::NetworkType, pq_accounts::wallet::Authority};

    #[test]
    fn freeze_decision_requires_the_trusted_roster_generation_parent_and_daa() -> Result<()> {
        let h = Hash64::from_u64_word;
        let generation = 9_007_199_254_740_993u64;
        let mut profile = Recovery { generation:generation.to_string(), roster:(1..=4).map(h).collect() };
        let (_, keys) = profile.checked()?;
        let context = misaka_pq_auth::freeze::FreezeContext {
            network:h(10), parent:h(11), generation, recovery_keys:&keys,
        };
        let decision = kaspa_consensus_core::pq_accounts::wallet::Freeze {
            roster_generation:generation, signed_parent:h(11), boundary:120, decision:context.message(120).unwrap(),
        };
        assert!(profile.matches(h(10), decision)?);
        assert!(!profile.matches(h(12), decision)?);
        let mut other = decision;
        other.boundary += 1;
        assert!(!profile.matches(h(10), other)?);
        other = decision;
        other.signed_parent = h(13);
        assert!(!profile.matches(h(10), other)?);
        profile.generation = (generation - 1).to_string();
        assert!(!profile.matches(h(10), decision)?);
        profile.generation = generation.to_string();
        profile.roster.swap(0, 1);
        assert!(!profile.matches(h(10), decision)?);
        profile.roster[0] = profile.roster[1];
        assert!(profile.checked().is_err());
        Ok(())
    }

    #[test]
    fn authority_keeps_full_generation_freeze_and_unknown_migration_across_reorg() -> Result<()> {
        let h = Hash64::from_u64_word;
        let contract = Contract {
            view: VIEW.into(), network: NetworkId::new(NetworkType::Mainnet), genesis: h(1),
            consensus_params_id: Hash::from(2u64), consensus_schedule_id: Hash::from(3u64), owner: h(4),
            activation_daa: "100".into(), legacy_reserved: true, recovery: None,
            falcon: Some(Boundary { register_from: "101".into(), spend_from: "102".into(), generation: "1".into(), suite: 1 }),
        };
        let mut row = Snapshot {
            selected: h(5), daa: 101, network: contract.domain(), owner: h(4),
            address: EvmAddress::from_bytes(internal_address(contract.domain(), h(4))), normal_active: true,
            account: Some(Authority {
                generation: 9_007_199_254_740_993, key_commitment: h(6), dual_required: false, falcon: Some((2, h(7))),
            }),
            evm_exists: true, balance: EvmU256::from_be_bytes([0xff; 32]), nonce: u64::MAX,
            deposit_locked: false, position_or_settlement: true,
        };
        let reply = |row: &Snapshot| GetPalwFenceScheduleResponse {
            available: true, found: true, now_daa: row.daa, view_json: serde_json::to_string(row).unwrap(),
        };
        let active = contract.inspect(h(5), 101, &reply(&row))?;
        assert_eq!(active["generation"], "9007199254740993");
        assert_eq!(active["nonce"], u64::MAX.to_string());
        assert_eq!(active["balanceWeiHex"], "ff".repeat(32));
        assert_eq!(active["falconRegisterBoundaryReached"], true);
        assert_eq!(active["falconSpendBoundaryReached"], false);
        assert!(contract.check(contract.network, h(9)).is_err());
        assert!(contract.inspect(h(5), 100, &reply(&row)).is_err());
        row.daa = 100;
        assert!(contract.inspect(h(5), 100, &reply(&row)).is_err());
        row.daa = 102;
        row.normal_active = false;
        let frozen = contract.inspect(h(5), 102, &reply(&row))?;
        assert_eq!(frozen["normalActive"], false);
        assert_eq!(frozen["falconSpendBoundaryReached"], true);
        assert_eq!(frozen["spendingAuthorized"], false);
        assert_eq!(frozen["legacyReservedByProfile"], true);
        assert!(frozen["migrationComplete"].is_null() && frozen["recoveryAccepted"].is_null());
        assert!(contract.inspect(h(8), 102, &reply(&row)).is_err());
        row.account = None;
        row.selected = h(8);
        assert_eq!(contract.inspect(h(8), 102, &reply(&row))?["registered"], false);
        let mut missing = reply(&row);
        let mut json = serde_json::to_value(&row).unwrap();
        json.as_object_mut().unwrap().remove("account");
        missing.view_json = json.to_string();
        assert!(contract.inspect(h(8), 102, &missing).is_err());
        Ok(())
    }
}
