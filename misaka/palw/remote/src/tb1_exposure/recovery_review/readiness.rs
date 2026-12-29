//! Unsigned checks only. The inventory locates peers and fee UTXOs. It is
//! never an activation record and cannot install clocks or grant authority.
use super::*;
use kaspa_consensus_core::{config::params::Params, palw_tb1::common_rebootstrap as recovery};
use std::{collections::BTreeSet, io::Read, path::Path};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Seat {
    operator: Hash64,
    p2p_id: String,
    port: u16,
    fee: Funding,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Funding {
    address: String,
    transaction_id: Hash64,
    index: u32,
    minimum_sompi: u64,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Inventory {
    seats: Vec<Seat>,
    carrier: Funding,
}

fn read(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err("oversize recovery input".into());
    }
    Ok(bytes)
}

async fn funded(rpc: &KaspaRpcClient, params: &Params, fee: &Funding, daa: u64) -> Result<kaspa_addresses::Address> {
    let address = kaspa_addresses::Address::try_from(fee.address.as_str())?;
    if address.prefix != params.prefix() || fee.minimum_sompi == 0 {
        return Err("wrong recovery fee address or empty quote".into());
    }
    let mut cursor = String::new();
    let row = loop {
        let page = rpc.get_utxos_by_address_page(address.clone(), cursor.clone(), 256).await?;
        if let Some(row) =
            page.entries.into_iter().find(|r| r.outpoint.transaction_id == fee.transaction_id && r.outpoint.index == fee.index)
        {
            break row;
        }
        if page.next_cursor.is_empty() || page.next_cursor == cursor {
            return Err("unspent fee source missing".into());
        }
        cursor = page.next_cursor;
    };
    let u = &row.utxo_entry;
    if u.amount < fee.minimum_sompi
        || u.block_daa_score > daa
        || (u.is_coinbase && u.block_daa_score.checked_add(params.coinbase_maturity()).is_none_or(|end| end > daa))
        || kaspa_txscript::extract_script_pub_key_address(&u.script_public_key, params.prefix())? != address
    {
        return Err("immature, insufficient or mismatched recovery fee source".into());
    }
    Ok(address)
}

fn distinct(inventory: &Inventory, terms: &recovery::CommonRecovery) -> Result<()> {
    let mut peers = BTreeSet::new();
    let mut ports = BTreeSet::new();
    let mut coins = BTreeSet::from([(inventory.carrier.transaction_id, inventory.carrier.index)]);
    if inventory.seats.len() != terms.seats.len() {
        return Err("incomplete recovery inventory".into());
    }
    for (r, seat) in inventory.seats.iter().zip(terms.seats.iter()) {
        if r.operator != seat.operator
            || r.p2p_id.is_empty()
            || !peers.insert(&r.p2p_id)
            || r.port == 0
            || !ports.insert(r.port)
            || !coins.insert((r.fee.transaction_id, r.fee.index))
        {
            return Err("wrong seat or duplicate recovery endpoint or funding".into());
        }
    }
    Ok(())
}

pub(crate) async fn inspect(
    params: &Params,
    path: &Path,
    packet: &[u8],
    assignment: Hash64,
    revision: &str,
) -> Result<(Hash64, RecoveryCandidate, String)> {
    if revision.len() != 40 || !revision.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("missing pinned CLI revision".into());
    }
    let inventory: Inventory = serde_json::from_slice(&read(path, 65536)?)?;
    let (domain, size) = recovery::review_body(packet, params)?;
    if domain != recovery::KEY_BOUND_DOMAIN || recovery::approval_id(domain, &packet[..size]) != assignment {
        return Err("wrong recovery review identity".into());
    }
    let terms: recovery::CommonRecovery = borsh::from_slice(&packet[..recovery::BODY_LEN])?;
    distinct(&inventory, &terms)?;
    let sources: kaspa_consensus_core::palw_state_v2::recovery_funding::Sources = std::array::from_fn(|i| {
        let fee = if i == 0 { &inventory.carrier } else { &inventory.seats[i - 1].fee };
        (kaspa_consensus_core::tx::TransactionOutpoint::new(fee.transaction_id, fee.index), fee.minimum_sompi)
    });
    let checked = faster_hex::hex_string(&borsh::to_vec(&sources)?);
    // A single fan-out keeps all four observations within the same
    // template interval. Wait for disconnection on every branch on error.
    let observe = async |i: usize| -> Result<(Hash64, RecoveryCandidate)> {
        let seat = &inventory.seats[i];
        let rpc = connect_local(seat.port).await?;
        let check = tokio::time::timeout(Duration::from_secs(30), async {
            let info = rpc.get_info().await?;
            if info.p2p_id != seat.p2p_id || !info.is_synced || !info.is_utxo_indexed {
                return Err("different running peer, missing UTXO index or unsynchronized".into());
            }
            let (head, dag) = selected_review_header(&rpc, params).await?;
            let address = funded(&rpc, params, &inventory.carrier, head.daa_score).await?;
            funded(&rpc, params, &seat.fee, head.daa_score).await?;
            let tx = rpc.get_block_template(address.clone(), vec![]).await?;
            let candidate = checked_recovery_template(&head, &dag, &tx)?;
            let h = &tx.block.header;
            let (daa, blue) = (h.daa_score.max(terms.valid_from_daa), h.blue_score);
            let expected = terms.preview_window(daa, blue)?;
            let key = format!("{}/{}/{daa}/{blue}/{checked}", head.hash, faster_hex::hex_string(packet));
            let r = view(&rpc, "tb1-common-recovery-preview", key, head.daa_score).await?;
            check_preview(&r, head.hash, assignment, terms.ruleset, h.palw_state_root, daa, blue)?;
            if r["checkedFunding"].as_str() != Some(checked.as_str())
                || r["sourceCommit"].as_str() != Some(revision)
                || r["inclusionWindow"] != serde_json::to_value(expected)?
            {
                return Err("running node revision or remaining capacity differs".into());
            }
            let next = rpc.get_block_template(address, vec![]).await?;
            if checked_recovery_template(&head, &rpc.get_block_dag_info().await?, &next)? != candidate {
                return Err("recovery parent changed during fleet preflight".into());
            }
            Ok::<_, Box<dyn Error>>((head.hash, candidate))
        })
        .await;
        let _ = rpc.disconnect().await;
        check?.map_err(|e| format!("recovery seat {i}: {e}").into())
    };
    let (a, b, c, d) = tokio::join!(observe(0), observe(1), observe(2), observe(3));
    let first = a?;
    for observed in [b, c, d] {
        if observed? != first {
            return Err("recovery peers disagree on selected parent or template clocks".into());
        }
    }
    Ok((first.0, first.1, checked))
}

/// Produce only an unsigned proposal. Signers rerun the live checks over
/// the same bytes and their own selected parent before opening custody.
pub async fn prepare(
    params: &Params,
    inventory: &Path,
    revision: &str,
    template: &Path,
    output: &Path,
    daa: u64,
    blue: u64,
) -> Result<(Hash64, Hash64, Value)> {
    use std::io::Write;
    let mut packet = read(template, recovery::MAX_PREVIEW_BYTES)?;
    let (domain, size) = recovery::review_body(&packet, params)?;
    if domain != recovery::KEY_BOUND_DOMAIN {
        return Err("expected key-bound unsigned recovery".into());
    }
    let t: recovery::CommonRecovery = borsh::from_slice(&packet[..recovery::BODY_LEN])?;
    let next = t.shifted_unsigned(daa, blue)?;
    packet[..recovery::BODY_LEN].copy_from_slice(&borsh::to_vec(&next)?);
    let assignment = recovery::approval_id(domain, &packet[..size]);
    let (tip, observed, _) = inspect(params, inventory, &packet, assignment, revision).await?;
    let (selected, candidate) = observed.clocks();
    let evaluated = [candidate[0].max(next.valid_from_daa), candidate[1]];
    let status = serde_json::json!({
        "selectedClock":selected, "templateClock":candidate, "evaluatedClock":evaluated,
        "awaitingSelectedActivation":selected[0] < next.valid_from_daa,
        "inclusionWindow":next.preview_window(evaluated[0], evaluated[1])?,
    });
    let parent = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(&packet)?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(output)?;
    Ok((assignment, tip, status))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inventory_cannot_reuse_a_peer_port_outpoint_or_change_seat_order() {
        let mut terms: recovery::CommonRecovery = borsh::from_slice(&[0; recovery::BODY_LEN]).unwrap();
        let fee = |index| Funding { address: String::new(), transaction_id: Hash64::default(), index, minimum_sompi: 1 };
        let mut roster = Inventory {
            seats: terms
                .seats
                .iter_mut()
                .enumerate()
                .map(|(i, s)| {
                    s.operator = Hash64::from_bytes([i as u8 + 1; 64]);
                    Seat { operator: s.operator, p2p_id: i.to_string(), port: i as u16 + 1, fee: fee(i as u32) }
                })
                .collect(),
            carrier: fee(4),
        };
        distinct(&roster, &terms).unwrap();
        roster.seats.swap(1, 2);
        assert!(distinct(&roster, &terms).is_err());
        roster.seats.swap(1, 2);
        roster.seats[0].p2p_id = "1".into();
        assert!(distinct(&roster, &terms).is_err());
        roster.seats[0].p2p_id = "0".into();
        roster.seats[0].port = 2;
        assert!(distinct(&roster, &terms).is_err());
        roster.seats[0].port = 1;
        roster.seats[0].fee = fee(4);
        assert!(distinct(&roster, &terms).is_err());
    }
}
