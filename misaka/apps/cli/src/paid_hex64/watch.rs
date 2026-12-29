//! An observer performs a complete replay against a selected Original.
//! This report is local evidence only. It cannot sign, approve or file.
use super::*;
use kaspa_rpc_core::api::rpc::RpcApi;
use serde_json::{Value, json};

pub(super) async fn observe(
    client: &kaspa_wrpc_client::KaspaRpcClient,
    params: &Params,
    header: &kaspa_rpc_core::RpcHeader,
    parent: Hash64,
) -> Result<(String, Option<u64>), Box<dyn std::error::Error>> {
    let epoch = misaka_palw_sdk::resident_job::checked_import(client, params).await?;
    let peer = client.get_info().await?.p2p_id;
    let block = client.get_block(header.hash, false).await?;
    let actual = kaspa_consensus_core::header::Header::try_from(&block.header)?;
    if peer.is_empty()
        || block.header.hash != header.hash
        || block.header.palw_state_root != header.palw_state_root
        || block.header.daa_score != header.daa_score
        || kaspa_consensus_core::hashing::header::hash(&actual) != header.hash
        || !block.verbose_data.is_some_and(|v| v.is_chain_block && v.hash == header.hash && v.selected_parent_hash == parent)
        || misaka_palw_sdk::resident_job::checked_import(client, params).await? != epoch
    {
        return Err("observer publication changed or is no longer selected".into());
    }
    Ok((peer, epoch))
}

pub(super) fn comparison(submitted: &LocalOriginalBody, body: &LocalOriginalBody, counts_valid: bool) -> Value {
    let summary = |v: &LocalOriginalBody| json!({"roots":v.roots, "counts":v.counts.map(|n|n.to_string()), "ticket":hex(&v.ticket)});
    json!({"submitted":summary(submitted),"replayed":summary(body),"countsValid":counts_valid,
        "matches":body == submitted && counts_valid})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observation_has_no_payment_key_or_supplied_original() {
        let mut op = json!({"stage":"observe_original","claim":Hash64::from_u64_word(1),"observation_id":Hash64::from_u64_word(2)});
        assert!(matches!(
            serde_json::from_value::<Operation>(op.clone()).unwrap(),
            Operation::ObserveOriginal { original_block: SourceBody::Discover, .. }
        ));
        for name in ["fees", "panel_seed", "original_block", "responsibility"] {
            op[name] = json!("manual");
            assert!(serde_json::from_value::<Operation>(op.clone()).is_err());
            op.as_object_mut().unwrap().remove(name);
        }
    }

    #[test]
    fn watcher_compares_all_roots_counts_and_the_unique_ticket_without_approval() {
        let make = || LocalOriginalBody { counts: [1, 2, 3, 4], roots: [Hash64::from_u64_word(1); 4], ticket: [8; 32] };
        assert_eq!(comparison(&make(), &make(), true)["matches"], true);
        assert_eq!(comparison(&make(), &make(), false)["matches"], false);
        for i in 0..4 {
            let mut b = make();
            b.roots[i] = Hash64::from_u64_word(2);
            assert_eq!(comparison(&make(), &b, true)["matches"], false);
            let mut b = make();
            b.counts[i] += 1;
            assert_eq!(comparison(&make(), &b, true)["matches"], false);
        }
        let mut b = make();
        b.ticket[0] ^= 1;
        let doc = comparison(&make(), &b, true);
        assert_eq!(doc["matches"], false);
        for name in ["transactions", "approval", "answer", "inputTokens"] {
            assert!(doc.get(name).is_none());
        }
    }
}
