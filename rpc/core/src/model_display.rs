//! Optional node-verified display row. The RPC exposes the quorum digest,
//! not the underlying votes. Never use this as model or trading authority.
use crate::{GetPalwFenceScheduleRequest, api::rpc::RpcApi};
use kaspa_consensus_core::{Hash64, network::NetworkId, palw_attempt_v2::palw_network_domain_v2_for};
use serde_json::Value;
use base64::{Engine, engine::general_purpose::STANDARD};
use kaspa_consensus_core::palw_tb1::{
    mad2_admission::metadata::{Draft, Scope, MAX_BUNDLE_BYTES, MAX_PNG_BYTES, REVISION_DAA},
    mad2_authority::roster_marker, panel_reply_carrier::PANEL_REPLY_KEY_BYTES,
};

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Display {
    version: u32,
    verified: bool,
    model_id: Hash64,
    selected_tip: Hash64,
    name: String,
    symbol: String,
    description: String,
    revision: String,
    valid_from_daa: String,
    expires_at_daa: String,
    image_mime: String,
    image_base64: String,
    #[serde(rename = "imageSha3_512")]
    image_digest: Hash64,
    quorum_digest: Hash64,
}

fn decimal(s: &str) -> Option<u64> {
    s.parse::<u64>().ok().filter(|v| v.to_string() == s)
}

fn window(row: &Display, model: Hash64, tip: Hash64, daa: u64, until: u64) -> Option<(u64, u64, u64)> {
    let start = decimal(&row.valid_from_daa)?;
    let end = decimal(&row.expires_at_daa)?;
    let revision = decimal(&row.revision)?;
    (row.version == 1 && row.verified && row.model_id == model && row.selected_tip == tip
        && row.quorum_digest != Hash64::default() && start <= daa && daa < end && end <= until
        && revision == start / REVISION_DAA + 1 && end <= revision.saturating_mul(REVISION_DAA))
        .then_some((start, end, revision))
}

/// Validate a display row against the locally authenticated scope (SDK)
/// or a freshly observed committee (display-only clients). Callers bracket
/// both reads and discard all metadata on disagreement.
pub async fn read(
    client: &(impl RpcApi + ?Sized), scope: Scope, model: Hash64, tip: Hash64, daa: u64,
) -> Option<Value> {
    if scope.model != model || scope.anchor_daa > daa || model == Hash64::default() || tip == Hash64::default()
        || scope.registration_ref.is_some() != scope.decision_block.is_some() {
        return None;
    }
    let response = client.get_palw_fence_schedule(GetPalwFenceScheduleRequest {
        view: "model-nft-metadata".into(), key: model.to_string(),
    }).await.ok()?;
    if !response.available || !response.found || response.now_daa != daa || response.view_json.len() > 192 * 1024 {
        return None;
    }
    let row: Display = serde_json::from_str(&response.view_json).ok()?;
    let (start, end, revision) = window(&row, model, tip, daa, scope.service_until_exclusive)?;
    let plain = |s: &str| s.trim() == s && !s.contains("://") && !s.chars().any(|c| c.is_control()
        || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'));
    if !(1..=96).contains(&row.name.len()) || !plain(&row.name)
        || !(1..=16).contains(&row.symbol.len()) || !row.symbol.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        || row.description.len() > 512 || !plain(&row.description) || row.image_mime != "image/png" {
        return None;
    }
    let png = STANDARD.decode(&row.image_base64).ok()?;
    if png.len() > MAX_PNG_BYTES || STANDARD.encode(&png) != row.image_base64 { return None; }
    // Only reuse the native PNG decoder and digest here. The committed
    // ancestor is not necessarily the original metadata ballot anchor.
    let draft = Draft {
        scope, revision, valid_from_daa: start, valid_until_daa_exclusive: end,
        name: row.name.clone(), symbol: row.symbol.clone(), description: row.description.clone(),
        image_png_hex: faster_hex::hex_string(&png),
    };
    if draft.image_digest().ok()? != row.image_digest { return None; }
    serde_json::to_value(row).ok()
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Selected {
    selected_tip: Hash64,
    scope: Scope,
}

fn roster(scope: &Scope) -> Option<Hash64> {
    let n = scope.keys_hex.len();
    if n < 4 || !(n - 1).is_multiple_of(3) || n > MAX_BUNDLE_BYTES / (2 * PANEL_REPLY_KEY_BYTES) {
        return None;
    }
    let mut keys = Vec::with_capacity(n);
    for key in &scope.keys_hex {
        if key.len() != 2 * PANEL_REPLY_KEY_BYTES || key.bytes().any(|b| b.is_ascii_uppercase()) {
            return None;
        }
        keys.push(hex::decode(key).ok()?);
    }
    if keys.iter().collect::<std::collections::BTreeSet<_>>().len() != n {
        return None;
    }
    Some(Hash64::from_bytes(roster_marker(
        scope.network.as_bytes(), scope.generation, ((n - 1) / 3) as u32, keys.iter().map(Vec::as_slice),
    )))
}

fn scope_matches(scope: &Scope, network: NetworkId, genesis: Hash64, model: Hash64, tip: Hash64, daa: u64) -> bool {
    let nonzero = |id| id != Hash64::default();
    scope.genesis == genesis && scope.network == palw_network_domain_v2_for(network.to_string().as_bytes(), Some(genesis))
        && scope.model == model && scope.anchor == tip && scope.anchor_daa == daa && daa < scope.service_until_exclusive
        && [genesis, model, tip, scope.artifact_root, scope.authority, scope.roster, scope.policy].into_iter().all(nonzero)
        && scope.registration_ref.is_some() == scope.decision_block.is_some()
        && scope.registration_ref.is_none_or(nonzero) && scope.decision_block.is_none_or(nonzero)
        && roster(scope) == Some(scope.roster)
}

/// The node has the model votes. Keep this observation separate from native
/// enrollment verification or permission to trade.
pub async fn read_selected(
    client: &(impl RpcApi + ?Sized), network: NetworkId, genesis: Hash64, model: Hash64, tip: Hash64, daa: u64,
) -> Option<Value> {
    read_published(client, network, genesis, model, tip, daa).await.ok()?.0
}

/// Return the publication even when the model has no current image.
/// Transport failures on the generation guard invalidate the entire read.
pub async fn read_published(
    client: &(impl RpcApi + ?Sized), network: NetworkId, genesis: Hash64, model: Hash64, tip: Hash64, daa: u64,
) -> crate::RpcResult<(Option<Value>, crate::market_position::PositionPublication)> {
    use crate::market_position::PositionPublication;
    let first = PositionPublication::read(client, network, genesis, tip).await?;
    let display = read_rows(client, network, genesis, model, tip, daa).await;
    let after = PositionPublication::read(client, network, genesis, tip).await?;
    let info = client.get_server_info().await?;
    first.check_again(&after, daa, info.virtual_daa_score)?;
    if !info.is_synced || info.network_id != network || client.get_sink().await?.sink != tip {
        return Err(crate::error::RpcError::ConsensusInTransitionalIbdState);
    }
    Ok((display, first))
}

async fn read_rows(
    client: &(impl RpcApi + ?Sized), network: NetworkId, genesis: Hash64, model: Hash64, tip: Hash64, daa: u64,
) -> Option<Value> {
    let request = GetPalwFenceScheduleRequest { view: "model-nft-scope".into(), key: format!("{model}:{tip}") };
    let first = client.get_palw_fence_schedule(request.clone()).await.ok()?;
    if !first.available || !first.found || first.now_daa != daa || first.view_json.len() > MAX_BUNDLE_BYTES {
        return None;
    }
    let selected: Selected = serde_json::from_str(&first.view_json).ok()?;
    if selected.selected_tip != tip || !scope_matches(&selected.scope, network, genesis, model, tip, daa) {
        return None;
    }
    let row = read(client, selected.scope, model, tip, daa).await?;
    let again = client.get_palw_fence_schedule(request).await.ok()?;
    if !again.available || !again.found || again.now_daa != daa || again.view_json != first.view_json {
        return None;
    }
    let scope = serde_json::from_str::<Selected>(&again.view_json).ok()?.scope;
    if read(client, scope, model, tip, daa).await? != row || client.get_sink().await.ok()?.sink != tip {
        return None;
    }
    Some(row)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn metadata_scope_binds_model_committee_and_exclusive_deadline() {
        let h = Hash64::from_u64_word;
        let network = NetworkId::new(kaspa_consensus_core::network::NetworkType::Mainnet);
        let mut scope = Scope {
            genesis: h(1), network: palw_network_domain_v2_for(network.to_string().as_bytes(), Some(h(1))),
            model: h(2), anchor: h(3), anchor_daa: 6, artifact_root: h(4), registration_ref: Some(h(5)),
            decision_block: Some(h(6)), authority: h(7), roster: h(8), policy: h(9), policy_version: 1,
            generation: 1, service_until_exclusive: 7, keys_hex: (1..5).map(|n| format!("{n:02x}").repeat(PANEL_REPLY_KEY_BYTES)).collect(),
        };
        let valid = |s: &Scope| scope_matches(s, network, h(1), h(2), h(3), 6);
        assert!(!valid(&scope));
        scope.roster = roster(&scope).unwrap();
        assert!(valid(&scope));
        scope.generation += 1;
        assert!(!valid(&scope));
        scope.generation -= 1;
        assert!(!scope_matches(&scope, network, h(1), h(2), h(10), 6));
        scope.service_until_exclusive = 6;
        assert!(!valid(&scope));
        scope.service_until_exclusive = 7;
        scope.decision_block = None;
        assert!(!valid(&scope));
    }

    #[test]
    fn metadata_requires_current_approval_tip_and_exclusive_window() {
        let h = Hash64::from_u64_word;
        let mut row: Display = serde_json::from_value(json!({
            "version":1,"verified":true,"modelId":h(1),"selectedTip":h(2),"quorumDigest":h(3),
            "validFromDaa":"5","expiresAtDaa":"10","revision":"1","name":"Model","symbol":"ABC",
            "description":"","imageMime":"image/png","imageBase64":"","imageSha3_512":h(4)
        })).unwrap();
        assert!(window(&row, h(1), h(2), 5, 10).is_some());
        for (model, tip, daa, until) in [(1,2,4,10),(1,2,10,10),(1,3,6,10),(3,2,6,10),(1,2,6,9)] {
            assert!(window(&row, h(model), h(tip), daa, until).is_none());
        }
        row.verified = false;
        assert!(window(&row, h(1), h(2), 5, 10).is_none());
    }
}
