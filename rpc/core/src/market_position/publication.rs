//! Bracket a group of read-only POSITION and display RPCs, including
//! republication with an unchanged selected block, DAA and account root.
use crate::{
    GetPalwFenceScheduleRequest, GetPalwFenceScheduleResponse, RpcResult,
    api::rpc::RpcApi,
    error::{DiagnosticCode, RetryClass, RpcDiagnostic, RpcError},
    market_order::Publication,
};
use kaspa_consensus_core::{Hash64, config::params::Params, network::NetworkId};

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
}

#[derive(PartialEq, Eq)]
pub struct PositionPublication {
    node: Publication,
    tip: Hash64,
    // Selected DAA, virtual DAA, generation. Legacy status can expose
    // the import epoch without exposing any virtual generation.
    sample: Option<(u64, u64, u64)>,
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

fn decode(reply: GetPalwFenceScheduleResponse, node: &Publication, tip: Hash64) -> RpcResult<(u64, u64, u64)> {
    if !reply.available || !reply.found {
        return Err(diagnostic(tip, false));
    }
    if reply.view_json.len() > 2048 {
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
    if node.epoch != Some(epoch) {
        return Err(diagnostic(tip, false));
    }
    Ok((daa, virtual_daa, generation))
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
            Err(err) if legacy(&err) => None,
            Err(err) => return Err(err),
        };
        Ok(Self { node, tip, sample })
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

    pub fn selected_daa(&self) -> Option<u64> {
        self.sample.map(|(daa, _, _)| daa)
    }

    pub fn import_epoch(&self) -> Option<u64> {
        self.node.epoch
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
    fn same_tip_and_clock_still_require_both_publication_counters() {
        let tip = Hash64::from_u64_word(1);
        let node = || Publication {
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
