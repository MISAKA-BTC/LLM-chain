//! Additional read-only account facts at one selected block. The v1 ordinary
//! snapshot rejects unknown fields, so these are separate optional views.
use crate::{GetPalwFenceScheduleRequest, GetPalwFenceScheduleResponse, RpcEvmLog, api::rpc::RpcApi};
use kaspa_consensus_core::{
    Hash64, evm::{EvmAddress, model_market::*}, header::Header,
    palw_model_market_v1::{PALW_MODEL_SUPPLY_UNITS_V1, moe3::POSITION_ATOMS_PER_WHOLE},
    pq_accounts::wallet::{Freeze, Reader, Snapshot, action_queued_topic},
};
use kaspa_hashes::EvmH256;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const VIEW: &str = "paid-pq-assets-v1";
pub const NATIVE_VIEW: &str = "paid-native-pq-assets-v1";
pub const MAX_POSITIONS: usize = 256;
pub const MAX_BYTES: usize = 128 * 1024;
const INVALID: &str = "invalid or stale selected PQ asset detail";

pub fn reader(view: &str) -> Option<Reader> {
    match view {
        VIEW => Some(Reader::Falcon),
        NATIVE_VIEW => Some(Reader::Native),
        _ => None,
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Position {
    pub model: Hash64,
    pub whole: u64,
    pub market_migrated: bool,
    pub market_pending: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Outcome {
    Credited(u64),
    Refused(u8),
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Migration {
    pub transaction: EvmH256,
    pub transaction_index: u32,
    pub log_index: u32,
    pub sequence: u32,
    pub model: Hash64,
    pub recipient: Hash64,
    pub outcome: Outcome,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Detail {
    pub view: String,
    pub genesis: Hash64,
    pub selected: Hash64,
    pub import_epoch: u64,
    pub virtual_generation: u64,
    pub owner: Hash64,
    pub address: EvmAddress,
    pub block: Hash64,
    pub daa: u64,
    pub state_root: Hash64,
    pub header_palw_root: Hash64,
    pub header_evm_root: Hash64,
    pub normal_active: bool,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub freeze: Option<Freeze>,
    pub positions: Vec<Position>,
    pub migrations: Vec<Migration>,
}

impl Migration {
    pub fn display(&self) -> Value {
        let (units, reason) = match self.outcome {
            Outcome::Credited(n) => (Some(n), None),
            Outcome::Refused(c) => (None, Some(c)),
        };
        json!({
            "transaction": format!("0x{}", self.transaction), "transactionIndex": self.transaction_index,
            "logIndex": self.log_index, "sequence": self.sequence, "model": self.model,
            "requestedRecipient": self.recipient, "creditedRecipient": units.map(|_| self.recipient),
            "creditedWhole": units.map(|n| n.to_string()),
            "creditedAtoms": units.map(|n| (u128::from(n) * POSITION_ATOMS_PER_WHOLE).to_string()),
            "refusalCode": reason
        })
    }

    /// The writer emits a canonical ABI(uint8,bytes) containing the same
    /// 132-byte record as the existing claim calldata encoder.
    pub fn matches_log(&self, source: EvmAddress, log: &RpcEvmLog) -> bool {
        let data = send_action_claim_legacy_position_calldata(&self.model, &self.recipient);
        let mut event = vec![0u8; 64];
        event[31] = PALW_EVM_ACTION_CLAIM_LEGACY_POSITION as u8;
        event[63] = 64;
        event.extend_from_slice(&data[36..]);
        log.address == MISAKA_MODEL_WRITER.to_string()
            && log.topics == [action_queued_topic().to_string(), format!("{:024}{}", 0, source)]
            && log.data == faster_hex::hex_string(&event)
    }
}

impl Detail {
    /// An older publisher may have no generation at all. Such a snapshot
    /// cannot attest to a generation-bearing historical asset result.
    pub fn matches_publication(&self, epoch: Option<u64>, generation: Option<u64>) -> bool {
        epoch == Some(self.import_epoch) && generation == Some(self.virtual_generation)
    }

    fn check(&self, view: &str, genesis: Hash64, subject: &Snapshot, header: &Header) -> Result<(), &'static str> {
        if self.view != view || self.genesis != genesis || self.selected != subject.selected
            || self.owner != subject.owner || self.address != subject.address || self.block != header.hash
            || self.daa != header.daa_score || self.daa > subject.daa || self.state_root == Hash64::default()
            || self.header_palw_root != header.palw_state_root || self.header_evm_root != header.evm_commitment_root
            || self.normal_active != self.freeze.is_none_or(|f| self.daa < f.boundary)
            || self.freeze.is_some_and(|f| f.signed_parent == Hash64::default() || f.decision == Hash64::default() || f.boundary == 0)
            || self.positions.len() > MAX_POSITIONS || self.migrations.len() > MAX_MARKET_ACTIONS_PER_EVM_BLOCK_PER_ACCOUNT
            || self.positions.windows(2).any(|p| p[0].model >= p[1].model)
            || self.positions.iter().any(|p| !(1..=PALW_MODEL_SUPPLY_UNITS_V1).contains(&p.whole)
                || p.model == Hash64::default() || p.market_pending && p.market_migrated)
            || self.migrations.windows(2).any(|m| m[0].sequence >= m[1].sequence || m[0].log_index >= m[1].log_index
                || m[0].transaction_index > m[1].transaction_index)
            || self.migrations.iter().any(|m| m.transaction.is_zero() || m.sequence as usize >= MAX_MARKET_ACTIONS_PER_EVM_BLOCK
                || m.recipient == Hash64::default() || m.model == Hash64::default()
                || match m.outcome {
                    Outcome::Credited(n) => !(1..=PALW_MODEL_SUPPLY_UNITS_V1).contains(&n),
                    Outcome::Refused(code) => code != refusal::RELEASES_NOTHING,
                })
            || self.block == subject.selected && (self.daa != subject.daa || self.normal_active != subject.normal_active
                || (!subject.position_or_settlement && (!self.positions.is_empty() || !self.migrations.is_empty())))
        {
            return Err(INVALID);
        }
        Ok(())
    }

    /// No inference about an owner recovery application, old EOA ownership,
    /// or completion of other migrations is possible from these facts.
    pub fn display(&self) -> Value {
        json!({
            "view":self.view, "genesis":self.genesis, "selected":self.selected, "block":self.block, "daa":self.daa.to_string(),
            "importEpoch":self.import_epoch.to_string(), "virtualGeneration":self.virtual_generation.to_string(),
            "stateRoot":self.state_root, "headerPalwRoot":self.header_palw_root, "headerEvmRoot":self.header_evm_root,
            "owner":self.owner, "address":self.address, "normalActive":self.normal_active,
            "freeze":self.freeze.map(|f| json!({"signedParent":f.signed_parent,"decision":f.decision,
                "rosterGeneration":f.roster_generation.to_string(),"effectiveDaa":f.boundary.to_string(),
                "effective":self.daa >= f.boundary})),
            "legacyPositions":self.positions.iter().map(|p| json!({"model":p.model,"whole":p.whole.to_string(),
                "marketMigrated":p.market_migrated,"marketPending":p.market_pending})).collect::<Vec<_>>(),
            "positionMigrationReceipts":self.migrations.iter().map(Migration::display).collect::<Vec<_>>(),
            "recoveryAccepted":null, "migrationComplete":null, "spendingAuthorized":false
        })
    }
}

/// Must be enclosed by the caller's pinned connection, publication, ordinary
/// snapshot and sink checks. A missing extension never supplies authority.
pub async fn observe(
    api: &dyn RpcApi, reader: Reader, genesis: Hash64, subject: &Snapshot, block: Hash64,
) -> Result<Option<Detail>, &'static str> {
    let view = match reader { Reader::Falcon => VIEW, Reader::Native => NATIVE_VIEW };
    let request = GetPalwFenceScheduleRequest { view:view.into(), key:format!("{}:{}:{block}",subject.selected,subject.owner) };
    let first = match api.get_palw_fence_schedule(request.clone()).await {
        Ok(reply) => reply,
        Err(crate::error::RpcError::General(message) | crate::error::RpcError::RpcSubsystem(message))
            if message.contains(&format!("unknown view '{view}' (fence-schedule,")) => return Ok(None),
        Err(_) => return Err(INVALID),
    };
    if !first.available || !first.found {
        return Ok(None);
    }
    let raw = api.get_block(block, false).await.map_err(|_| INVALID)?;
    if raw.header.hash != block || !raw.verbose_data.is_some_and(|v| v.hash == block && v.is_chain_block) {
        return Err(INVALID);
    }
    let header = Header::try_from(&raw.header).map_err(|_| INVALID)?;
    if kaspa_consensus_core::hashing::header::hash(&header) != block {
        return Err(INVALID);
    }
    let decode = |reply: GetPalwFenceScheduleResponse| {
        if !reply.available || !reply.found || reply.view_json.len() > MAX_BYTES || reply.now_daa != header.daa_score || header.hash != block {
            return Err(INVALID);
        }
        let detail: Detail = serde_json::from_str(&reply.view_json).map_err(|_| INVALID)?;
        detail.check(view, genesis, subject, &header)?;
        Ok(detail)
    };
    let row = decode(first)?;
    if decode(api.get_palw_fence_schedule(request).await.map_err(|_| INVALID)?)? != row {
        return Err(INVALID);
    }
    Ok(Some(row))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::pq_accounts::internal_address;

    #[test]
    fn selected_pq_detail_separates_freeze_boundary_from_owner_recovery_and_reorg() {
        let h = Hash64::from_u64_word;
        let mut header = Header::from_precomputed_hash(h(1), vec![h(2)]);
        header.daa_score = 55;
        let mut subject = Snapshot {
            selected:header.hash, owner:h(3), network:h(4), daa:55, normal_active:true,
            address:EvmAddress::from_bytes(internal_address(h(4), h(3))), account:None, evm_exists:false,
            nonce:0, balance:Default::default(), deposit_locked:false, position_or_settlement:true,
        };
        let mut detail = Detail {
            import_epoch:42, virtual_generation:9_007_199_254_740_993,
            view:VIEW.into(), genesis:h(5), selected:subject.selected, owner:subject.owner, address:subject.address,
            block:subject.selected, daa:55, state_root:h(6), header_palw_root:header.palw_state_root,
            header_evm_root:header.evm_commitment_root, normal_active:true,
            freeze:Some(Freeze { signed_parent:h(7), roster_generation:9_007_199_254_740_993, boundary:56, decision:h(8) }),
            positions:vec![Position { model:h(9), whole:10_000, market_migrated:true, market_pending:false }],
            migrations:vec![],
        };
        assert!(detail.check(VIEW, h(5), &subject, &header).is_ok());
        assert!(detail.matches_publication(Some(42), Some(9_007_199_254_740_993)));
        assert!(!detail.matches_publication(Some(42), Some(9_007_199_254_740_992)));
        assert!(!detail.matches_publication(Some(43), Some(9_007_199_254_740_993)));
        assert!(!detail.matches_publication(Some(42), None));
        assert_eq!(detail.display()["importEpoch"], "42");
        assert_eq!(detail.display()["virtualGeneration"], "9007199254740993");
        assert_eq!(detail.display()["freeze"]["effective"], false);
        assert_eq!(detail.display()["freeze"]["rosterGeneration"], "9007199254740993");
        assert!(detail.display()["migrationComplete"].is_null());
        assert!(detail.display()["recoveryAccepted"].is_null());
        assert!(detail.check(NATIVE_VIEW, h(5), &subject, &header).is_err());
        detail.freeze.as_mut().unwrap().boundary = 55;
        assert!(detail.check(VIEW, h(5), &subject, &header).is_err());
        detail.normal_active = false;
        subject.normal_active = false;
        assert!(detail.check(VIEW, h(5), &subject, &header).is_ok());
        assert_eq!(detail.display()["freeze"]["effective"], true);
        subject.selected = h(10);
        assert!(detail.check(VIEW, h(5), &subject, &header).is_err());
        let mut partial = serde_json::to_value(&detail).unwrap();
        partial.as_object_mut().unwrap().remove("freeze");
        assert!(serde_json::from_value::<Detail>(partial).is_err());
    }
}
