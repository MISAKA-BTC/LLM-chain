//! Bracket a group of read-only POSITION and display RPCs, including
//! republication with an unchanged selected block, DAA and account root.
use crate::{
    GetPalwFenceScheduleRequest, GetPalwFenceScheduleResponse, RpcResult,
    api::rpc::RpcApi,
    error::{DiagnosticCode, RetryClass, RpcDiagnostic, RpcError},
    market_order::Publication,
};
use kaspa_consensus_core::{Hash64, config::params::Params, network::NetworkId};

pub(super) mod book;

pub const PUBLICATION_VIEW: &str = "moe3-position-publication-v1";

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Wire {
    kind: String,
    network: String,
    genesis: String,
    consensus_params_id: String,
    consensus_schedule_id: String,
    selected_block: String,
    selected_daa: String,
    virtual_daa: String,
    import_epoch: String,
    virtual_generation: String,
    wallet: Option<Wallet>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Wallet {
    model: String,
    owner: String,
    selected: Option<WalletBalance>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WalletBalance {
    root: String,
    released_atoms: String,
    holder_atoms: String,
    next_nonce: String,
    open_sell_atoms: String,
}

fn check_wallet(tip: Hash64, owner: Hash64, account: &crate::GetMoe3PositionResponse, wallet: Wallet) -> RpcResult<Option<u128>> {
    use kaspa_consensus_core::palw_market_observation_v1::atoms;
    if owner == Hash64::default()
        || wallet.owner != owner.to_string()
        || wallet.model != account.model
        || account.parent != tip.to_string()
    {
        return Err(diagnostic(tip, true));
    }
    let Some(row) = wallet.selected else { return Ok(None) };
    if row.root != account.root
        || row.released_atoms != account.balance_atoms
        || row.holder_atoms != account.holder_atoms
        || row.next_nonce != account.next_nonce
    {
        return Err(diagnostic(tip, false));
    }
    let amount = |s: &str| atoms(s).map_err(|_| diagnostic(tip, true));
    let reserved = amount(&row.open_sell_atoms)?;
    let total = amount(&row.released_atoms)?.checked_add(reserved).ok_or_else(|| diagnostic(tip, true))?;
    if total > amount(&row.holder_atoms)? {
        return Err(diagnostic(tip, true));
    }
    Ok(Some(reserved))
}

#[derive(PartialEq, Eq)]
pub struct PositionPublication {
    node: Publication,
    tip: Hash64,
    // Selected DAA, virtual DAA, generation. Legacy status can expose
    // the import epoch without exposing any virtual generation.
    sample: Option<Sample>,
}

fn diagnostic(tip: Hash64, corrupt: bool) -> RpcError {
    let mut d = if corrupt {
        RpcDiagnostic::new(DiagnosticCode::Corrupt, RetryClass::AfterRecovery, "invalid POSITION publication".into())
    } else {
        RpcDiagnostic::new(DiagnosticCode::NativeUnavailable, RetryClass::AfterStateChange, "POSITION publication changed".into())
    };
    d.parent = Some(tip);
    RpcError::Diagnostic(Box::new(d))
}

fn legacy(err: &RpcError) -> bool {
    matches!(err, RpcError::General(msg) | RpcError::RpcSubsystem(msg)
        if msg.contains("unknown view 'moe3-position-publication-v1' (fence-schedule,"))
}

type Sample = (u64, u64, u64);

fn decode(reply: GetPalwFenceScheduleResponse, node: &Publication, tip: Hash64) -> RpcResult<Sample> {
    let (sample, wallet) = decode_reply(reply, node, tip)?;
    if wallet.is_some() {
        return Err(diagnostic(tip, true));
    }
    Ok(sample)
}

fn decode_reply(reply: GetPalwFenceScheduleResponse, node: &Publication, tip: Hash64) -> RpcResult<(Sample, Option<Wallet>)> {
    if !reply.available || !reply.found {
        return Err(diagnostic(tip, false));
    }
    if reply.view_json.len() > 3072 {
        return Err(diagnostic(tip, true));
    }
    let wire: Wire = serde_json::from_str(&reply.view_json).map_err(|_| diagnostic(tip, true))?;
    let decimal = |s: &str| s.parse::<u64>().ok().filter(|n| n.to_string() == s).ok_or_else(|| diagnostic(tip, true));
    let daa = decimal(&wire.selected_daa)?;
    let virtual_daa = decimal(&wire.virtual_daa)?;
    let epoch = decimal(&wire.import_epoch)?;
    let generation = decimal(&wire.virtual_generation)?;
    if wire.kind != PUBLICATION_VIEW
        || wire.selected_block != tip.to_string()
        || daa != reply.now_daa
        || virtual_daa < daa
        || wire.network != node.network.to_string()
        || wire.genesis != node.genesis
        || wire.consensus_params_id != node.params
        || wire.consensus_schedule_id != node.schedule
    {
        return Err(diagnostic(tip, true));
    }
    // The sidecar generation and process-local virtual version are
    // independent. Both replies do refer to the same virtual DAA.
    if node.epoch != Some(epoch) || node.protection.as_ref().is_some_and(|p| p.virtual_daa() != virtual_daa) {
        return Err(diagnostic(tip, false));
    }
    Ok(((daa, virtual_daa, generation), wire.wallet))
}

impl PositionPublication {
    pub async fn read(client: &(impl RpcApi + ?Sized), network: NetworkId, genesis: Hash64, tip: Hash64) -> RpcResult<Self> {
        let node = Publication::read(client, tip).await?;
        if tip == Hash64::default()
            || genesis == Hash64::default()
            || node.network != network
            || node.genesis != genesis.to_string()
        {
            return Err(diagnostic(tip, true));
        }
        let query = GetPalwFenceScheduleRequest { view: PUBLICATION_VIEW.into(), key: tip.to_string() };
        let sample = match client.get_palw_fence_schedule(query).await {
            Ok(reply) => Some(decode(reply, &node, tip)?),
            Err(err) if node.protection.is_none() && legacy(&err) => None,
            Err(err) => return Err(err),
        };
        if node.protection.is_some() && Publication::read(client, tip).await? != node {
            return Err(diagnostic(tip, false));
        }
        Ok(Self { node, tip, sample })
    }

    pub fn protection(&self) -> Option<crate::gc2_protection::Sample> {
        self.node.protection
    }

    /// Only released wallet balances exclude the separate open sell index.
    /// Never join this projection to a bond account. Callers bracket the
    /// whole read with a second PositionPublication and session checks.
    pub async fn wallet_open_sells(
        &self,
        client: &(impl RpcApi + ?Sized),
        owner: Hash64,
        account: &crate::GetMoe3PositionResponse,
    ) -> RpcResult<Option<u128>> {
        let Some(sample) = self.sample else { return Ok(None) };
        let model = account.model.parse::<Hash64>().map_err(|_| diagnostic(self.tip, true))?;
        if owner == Hash64::default() || model == Hash64::default() || model.to_string() != account.model {
            return Err(diagnostic(self.tip, true));
        }
        let query = GetPalwFenceScheduleRequest { view: PUBLICATION_VIEW.into(), key: format!("{}/{model}/{owner}", self.tip) };
        let (observed, wallet) = decode_reply(client.get_palw_fence_schedule(query).await?, &self.node, self.tip)?;
        if observed != sample {
            return Err(diagnostic(self.tip, false));
        }
        check_wallet(self.tip, owner, account, wallet.ok_or_else(|| diagnostic(self.tip, true))?)
    }

    pub fn matches_params(&self, params: &Params) -> bool {
        self.node.network == params.net
            && self.node.genesis == params.genesis.hash.to_string()
            && self.node.params == params.consensus_params_id().to_string()
            && self.node.schedule == params.consensus_schedule_id().to_string()
    }

    pub(crate) fn node(&self) -> &Publication {
        &self.node
    }

    pub fn selected_block(&self) -> Hash64 {
        self.tip
    }

    pub fn selected_daa(&self) -> Option<u64> {
        self.sample.map(|(daa, _, _)| daa)
    }

    pub fn import_epoch(&self) -> Option<u64> {
        self.node.epoch
    }

    /// Join a wallet's node-status sample to the independently read
    /// publication. Network and genesis are checked by read().
    pub fn matches_status(&self, params: kaspa_consensus_core::Hash, schedule: kaspa_consensus_core::Hash, epoch: u64, salt: &str) -> bool {
        self.node.params == params.to_string() && self.node.schedule == schedule.to_string()
            && self.node.epoch == Some(epoch) && self.node.salt == salt
    }

    pub fn virtual_generation(&self) -> Option<u64> {
        self.sample.map(|(_, _, generation)| generation)
    }

    pub fn check_again(&self, after: &Self, selected_daa: u64, virtual_daa: u64) -> RpcResult<()> {
        if self != after
            || virtual_daa < selected_daa
            || self.sample.is_some_and(|(daa, v, _)| (daa, v) != (selected_daa, virtual_daa))
        {
            return Err(diagnostic(self.tip, false));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::network::NetworkType;
    use serde_json::json;

    #[test]
    fn selected_sell_reservations_never_reuse_a_parent_or_a_different_owner() {
        let h = Hash64::from_u64_word;
        let account = crate::GetMoe3PositionResponse {
            model: h(3).to_string(),
            parent: h(1).to_string(),
            root: h(4).to_string(),
            balance_atoms: "8".into(),
            holder_atoms: "9007199254741001".into(),
            next_nonce: "42".into(),
            ..Default::default()
        };
        let doc = json!({"model":h(3),"owner":h(2),"selected":{"root":h(4),"releasedAtoms":"8",
            "nextNonce":"42","holderAtoms":"9007199254741001","openSellAtoms":"9007199254740993"}});
        let check = |v| check_wallet(h(1), h(2), &account, serde_json::from_value(v).unwrap());
        assert_eq!(check(doc.clone()).unwrap(), Some(9_007_199_254_740_993));
        let mut inactive = doc.clone();
        inactive["selected"] = serde_json::Value::Null;
        assert_eq!(check(inactive).unwrap(), None);
        let mut empty = doc.clone();
        empty["selected"]["openSellAtoms"] = json!("0");
        assert_eq!(check(empty).unwrap(), Some(0));
        for (path, bad) in [
            ("/owner", json!(h(9))),
            ("/model", json!(h(8))),
            ("/selected/root", json!(h(7))),
            ("/selected/releasedAtoms", json!("7")),
            ("/selected/nextNonce", json!("43")),
            ("/selected/openSellAtoms", json!("01")),
            ("/selected/openSellAtoms", json!("9007199254740994")),
            ("/selected/openSellAtoms", json!(u128::MAX.to_string())),
        ] {
            let mut changed = doc.clone();
            *changed.pointer_mut(path).unwrap() = bad;
            assert!(check(changed).is_err(), "{path}");
        }
    }

    #[test]
    fn wallet_status_requires_the_import_identity_used_by_the_live_sample() {
        let a = kaspa_consensus_core::Hash::from(1u64);
        let b = kaspa_consensus_core::Hash::from(2u64);
        let mut live = PositionPublication {
            node: Publication {
                protection: None,
                network: NetworkId::new(NetworkType::Mainnet), genesis: Hash64::from_u64_word(1).to_string(),
                params: a.to_string(), schedule: b.to_string(), epoch: Some(0), salt: "local".into(),
            },
            tip: Hash64::from_u64_word(2), sample: None,
        };
        assert!(live.matches_status(a, b, 0, "local"));
        assert!(!live.matches_status(b, a, 0, "local"));
        assert!(!live.matches_status(a, b, 1, "local"));
        assert!(!live.matches_status(a, b, 0, ""));
        live.node.epoch = None;
        assert!(!live.matches_status(a, b, 0, "local"));
    }

    #[test]
    fn protected_position_rejects_a_different_virtual_clock_without_equating_generation_counters() {
        let tip = Hash64::from_u64_word(5);
        let node = Publication {
            protection: Some(crate::gc2_protection::Sample::position_fixture()),
            network: NetworkId::new(NetworkType::Mainnet),
            genesis: Hash64::from_u64_word(1).to_string(),
            params: "a".into(),
            schedule: "b".into(),
            epoch: Some(4),
            salt: String::new(),
        };
        let read = |clock: u64| {
            let wire = json!({"kind":PUBLICATION_VIEW,"network":node.network.to_string(),"genesis":node.genesis,
                "consensusParamsId":"a","consensusScheduleId":"b","selectedBlock":tip,"selectedDaa":"7",
                "virtualDaa":clock.to_string(),"importEpoch":"4","virtualGeneration":"9007199254740993"});
            decode(GetPalwFenceScheduleResponse { available: true, found: true, now_daa: 7, view_json: wire.to_string() }, &node, tip)
        };
        assert_eq!(read(12).unwrap(), (7, 12, 9_007_199_254_740_993));
        assert!(read(11).is_err());
        assert!(read(13).is_err());
    }

    #[test]
    fn same_tip_and_clock_still_require_both_publication_counters() {
        let tip = Hash64::from_u64_word(1);
        let node = || Publication {
            protection: None,
            network: NetworkId::new(NetworkType::Mainnet),
            genesis: Hash64::from_u64_word(2).to_string(),
            params: "a".into(),
            schedule: "b".into(),
            epoch: Some(4),
            salt: String::new(),
        };
        let value = json!({"kind":PUBLICATION_VIEW,"network":node().network.to_string(),"genesis":node().genesis,
            "consensusParamsId":"a","consensusScheduleId":"b","selectedBlock":tip,"selectedDaa":"7","virtualDaa":"9",
            "importEpoch":"4","virtualGeneration":"9007199254740993"});
        let parse = |v: serde_json::Value| {
            decode(
                GetPalwFenceScheduleResponse { available: true, found: true, now_daa: 7, view_json: v.to_string() },
                &node(),
                tip,
            )
        };
        let current = PositionPublication { node: node(), tip, sample: Some(parse(value.clone()).unwrap()) };
        assert_eq!(current.virtual_generation(), Some(9_007_199_254_740_993));
        assert!(current.check_again(&current, 7, 9).is_ok());
        assert!(current.check_again(&current, 7, 10).is_err());
        for (field, bad) in [
            ("importEpoch", json!("5")),
            ("virtualGeneration", json!(1)),
            ("virtualGeneration", json!("01")),
            ("selectedBlock", json!(node().genesis)),
            ("virtualDaa", json!("6")),
            ("selectedDaa", json!("8")),
            ("consensusParamsId", json!("c")),
            ("consensusScheduleId", json!("a")),
        ] {
            let mut changed = value.clone();
            changed[field] = bad;
            assert!(parse(changed).is_err(), "{field}");
        }
        let mut changed = PositionPublication { node: node(), tip, sample: Some((7, 9, 9_007_199_254_740_992)) };
        assert!(current.check_again(&changed, 7, 9).is_err());
        changed.sample = None;
        assert!(current.check_again(&changed, 7, 9).is_err());
        assert!(changed.check_again(&changed, 7, 9).is_ok());
        assert!(legacy(&RpcError::General(format!("unknown view '{PUBLICATION_VIEW}' (fence-schedule, ...)"))));
        assert!(!legacy(&RpcError::ClientRequestTimeout));
        assert!(!legacy(&RpcError::General("resident native observation is busy".into())));
    }
}
