//! Class discovery for remote miners. The class RPC returns a virtual
//! clock but no block hash. A consistent read is still only a candidate.
use super::{Hash64, KaspaRpcClient, Params, RpcApi, Value, bad, io, json, live_publication, publication_error, selected_header};
use kaspa_rpc_core::GetPalwClassesResponse;
use std::collections::HashSet;

fn rows(table: GetPalwClassesResponse, daa: u64) -> io::Result<Vec<Value>> {
    if table.tip_daa != daa || table.available != !table.classes.is_empty() {
        return Err(bad("class table unavailable or changed during discovery"));
    }
    let mut seen = HashSet::new();
    table
        .classes
        .into_iter()
        .map(|row| {
            let parse = |s: &str| {
                s.parse::<Hash64>().ok().filter(|id| id.to_string() == s).ok_or_else(|| bad("invalid class or artifact identity"))
            };
            let id = parse(&row.class_id)?;
            let artifact = parse(&row.artifact_root)?;
            if id == Hash64::default() || !seen.insert(id) {
                return Err(bad("missing or repeated model class"));
            }
            Ok(json!({"class_id": id, "artifact_root":artifact, "base":row.is_base_class, "held":row.held, "status":row.status}))
        })
        .collect()
}

pub async fn class_candidates(client: &KaspaRpcClient, params: &Params) -> io::Result<Value> {
    let session = client.read_session();
    let info = client.get_server_info().await.map_err(publication_error)?;
    if !info.is_synced || info.network_id != params.net {
        return Err(bad("class discovery requires a synchronized node on the configured network"));
    }
    let tip = client.get_sink().await.map_err(publication_error)?.sink;
    let before = live_publication(client, params, tip).await?;
    let header = selected_header(client, tip).await?;
    let daa = info.virtual_daa_score;
    before.check_again(&before, header.daa_score, daa).map_err(publication_error)?;
    let table = client.get_palw_classes().await.map_err(publication_error)?;
    let available = table.available;
    let classes = rows(table, daa)?;
    let after = live_publication(client, params, tip).await?;
    let end = client.get_server_info().await.map_err(publication_error)?;
    let end_tip = client.get_sink().await.map_err(publication_error)?.sink;
    if !end.is_synced
        || end.network_id != params.net
        || end.virtual_daa_score != daa
        || end_tip != tip
        || !client.same_read_session(&session)
    {
        return Err(bad("model class connection or selected history changed"));
    }
    before.check_again(&after, header.daa_score, daa).map_err(publication_error)?;
    // Both samples refer to the same verified immutable header. The
    // virtual DAA and peer publication are read twice around the table.
    let sample = |block: Hash64, clock: u64| json!({"selected_hash":block,"selected_daa":header.daa_score,"virtual_daa":clock});
    Ok(json!({
        "schema":"misaka.model.classes.v1","network":params.net.to_string(),"genesis":params.genesis.hash,
        "available":available,"tip_daa":daa,"classes":classes,
        "observations":{"before":sample(tip, daa),"after":sample(end_tip, end.virtual_daa_score),"classes_virtual_daa":daa,
            "import_epoch":before.import_epoch(), "virtual_generation":before.virtual_generation()}
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_rpc_core::RpcPalwClassRow;
    #[test]
    fn class_candidates_distinguish_unavailable_and_reject_duplicate_or_stale_classes() {
        let class = RpcPalwClassRow {
            class_id: Hash64::from_u64_word(3).to_string(),
            artifact_root: Hash64::default().to_string(),
            status: "Active".to_string(),
            held: true,
            ..Default::default()
        };
        let reply = |available, classes| GetPalwClassesResponse { available, classes, tip_daa: u64::MAX };
        let row = rows(reply(true, vec![class.clone()]), u64::MAX).unwrap().remove(0);
        assert_eq!(row["held"], true);
        assert!(row.get("name").is_none() && row.get("miningAllowed").is_none());
        assert!(rows(reply(false, vec![]), u64::MAX).unwrap().is_empty());
        assert!(rows(reply(false, vec![class.clone()]), u64::MAX).is_err());
        assert!(rows(reply(true, vec![class.clone()]), u64::MAX - 1).is_err());
        assert!(rows(reply(true, vec![class.clone(), class]), u64::MAX).is_err());
    }
}
