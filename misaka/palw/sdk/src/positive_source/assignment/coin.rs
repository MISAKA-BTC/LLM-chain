//! Read the original A coin by exact outpoint under the node's virtual
//! read lock (op 246). An address index cannot establish its absence.
use super::*;
use crate::resident_job::live_publication;
use kaspa_consensus_core::{
    mldsa87_primitives::p2pkh_mldsa87_spk,
    palw_positive_assignment_funds_v2::poster_funding_coin_matches_v2,
    palw_positive_rows_v2::PositiveRowsV2,
    tx::{ScriptPublicKey, TransactionOutpoint},
};
use kaspa_hashes::blake2b_512_address_payload;
use kaspa_rpc_core::{GetPalwAcceptanceReadsRequest, GetPalwAcceptanceReadsResponse, RpcPalwOutpointEntry};

pub(crate) fn expected_refund_entry(
    view: &PalwStateCarriageVerifiedV1,
    assignment: Hash64,
    quote: &UnusedAssignmentRefundQuoteV2,
) -> io::Result<UtxoEntry> {
    let id = AssignmentId(Digest(assignment.as_bytes()));
    let original = PositiveRowsV2::new(&view.state).assignment(id).map_err(|_| changed())?;
    let row = &original.funding;
    let owner = blake2b_512_address_payload(&row.payer_key);
    let entry = UtxoEntry::new(row.initial_locked, p2pkh_mldsa87_spk(&owner.as_bytes()), row.funding_origin.accepted_daa, false);
    if quote.assignment != id
        || owner != quote.recipient
        || row.last_settlement.is_some()
        || row.current_outpoint != Some(row.original_outpoint)
        || quote.returned.checked_add(quote.continued) != Some(row.initial_locked)
        || !poster_funding_coin_matches_v2(row, quote.debit, &entry)
    {
        return Err(changed());
    }
    Ok(entry)
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum VirtualCoins {
    Read { virtual_daa: u64, entries: Vec<Option<UtxoEntry>> },
    Unavailable,
    Unconfirmed,
}

fn decode_entry(key: &str, row: RpcPalwOutpointEntry, max_script: usize) -> Option<Option<UtxoEntry>> {
    if row.outpoint != key {
        return None;
    }
    if !row.present {
        return (row == RpcPalwOutpointEntry { outpoint: key.into(), ..Default::default() }).then_some(None);
    }
    if row.script_hex.len() > max_script.saturating_mul(2) || row.script_hex.len() % 2 != 0 {
        return None;
    }
    let script: ScriptPublicKey = format!("{:04x}{}", row.script_version, row.script_hex).parse().ok()?;
    if script.script_as_hex() != row.script_hex {
        return None;
    }
    Some(Some(UtxoEntry::new(row.amount, script, row.block_daa_score, row.is_coinbase)))
}

fn decode_coins(reply: GetPalwAcceptanceReadsResponse, tip: Hash64, keys: &[String], max_script: usize) -> VirtualCoins {
    if !reply.available {
        return VirtualCoins::Unavailable;
    }
    if reply.sink != tip.to_string() || !reply.reserve_balances.is_empty() || reply.outpoints.len() != keys.len() {
        return VirtualCoins::Unconfirmed;
    }
    let rows = keys.iter().zip(reply.outpoints).map(|(key, row)| decode_entry(key, row, max_script));
    match rows.collect::<Option<Vec<_>>>() {
        Some(entries) => VirtualCoins::Read { virtual_daa: reply.virtual_daa, entries },
        None => VirtualCoins::Unconfirmed,
    }
}

/// The caller captures the publication before reading the carriage, and
/// separately guards its connection and import session across the whole read.
/// Keep any external fee input in this same RPC, in the requested order.
pub(crate) async fn observed_virtual_coins(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    selected: &RpcHeader,
    publication: &PositionPublication,
    points: &[TransactionOutpoint],
) -> io::Result<VirtualCoins> {
    if !publication.matches_params(params)
        || publication.selected_block() != selected.hash
        || publication.selected_daa().is_some_and(|daa| daa != selected.daa_score)
        || !(1..=64).contains(&points.len())
        || points.iter().enumerate().any(|(i, point)| points[..i].contains(point))
    {
        return Err(changed());
    }
    if publication.virtual_generation().is_none() || publication.import_epoch().is_none() {
        return Ok(VirtualCoins::Unconfirmed);
    }
    let keys: Vec<_> = points.iter().map(|p| format!("{}:{}", p.transaction_id, p.index)).collect();
    let request = GetPalwAcceptanceReadsRequest { outpoints: keys.clone(), reserve_blocks: vec![] };
    let Ok(reply) = client.get_palw_acceptance_reads(request).await else {
        return Ok(VirtualCoins::Unavailable);
    };
    let after = live_publication(client, params, selected.hash).await?;
    if &after != publication {
        return Err(changed());
    }
    if reply.available && publication.check_again(&after, selected.daa_score, reply.virtual_daa).is_err() {
        return Ok(VirtualCoins::Unconfirmed);
    }
    Ok(decode_coins(reply, selected.hash, &keys, params.max_script_public_key_len))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Hash64, Vec<String>, GetPalwAcceptanceReadsResponse, UtxoEntry) {
        let tip = Hash64::from_u64_word(13);
        let key = format!("{}:1", Hash64::from_u64_word(11));
        let entry = UtxoEntry::new(250, p2pkh_mldsa87_spk(&[1; 64]), 90, false);
        let row = RpcPalwOutpointEntry {
            outpoint: key.clone(),
            present: true,
            amount: entry.amount,
            script_version: entry.script_public_key.version(),
            script_hex: entry.script_public_key.script_as_hex(),
            block_daa_score: entry.block_daa_score,
            is_coinbase: false,
        };
        (
            tip,
            vec![key],
            GetPalwAcceptanceReadsResponse {
                available: true,
                sink: tip.to_string(),
                virtual_daa: 94,
                outpoints: vec![row],
                ..Default::default()
            },
            entry,
        )
    }

    #[test]
    fn assignment_coin_compares_exact_original_owner_amount_clock_and_kind() {
        let (tip, keys, response, entry) = fixture();
        let read = |r| compare(decode_coins(r, tip, &keys, 100), entry.clone());
        assert_eq!(read(response.clone()), AssignmentRefundCoin::Matched { entry: entry.clone(), virtual_daa: 94 });
        for change in 0..5 {
            let mut other = response.clone();
            let row = &mut other.outpoints[0];
            match change {
                0 => row.amount += 1,
                1 => row.block_daa_score += 1,
                2 => row.is_coinbase = true,
                3 => row.script_version = 1,
                _ => row.script_hex = p2pkh_mldsa87_spk(&[2; 64]).script_as_hex(),
            }
            assert_eq!(read(other), AssignmentRefundCoin::Mismatch { virtual_daa: 94 });
        }
    }

    #[test]
    fn assignment_coin_requires_exact_tip_and_ordered_complete_virtual_batch() {
        let (tip, mut keys, mut response, entry) = fixture();
        assert_eq!(decode_coins(Default::default(), tip, &keys, 100), VirtualCoins::Unavailable);
        assert_eq!(decode_coins(response.clone(), Hash64::from_u64_word(14), &keys, 100), VirtualCoins::Unconfirmed);
        keys.push(format!("{}:2", Hash64::from_u64_word(11)));
        let read = |r| decode_coins(r, tip, &keys, 100);
        assert_eq!(read(response.clone()), VirtualCoins::Unconfirmed);
        response.outpoints.push(RpcPalwOutpointEntry { outpoint: keys[1].clone(), ..Default::default() });
        assert_eq!(read(response.clone()), VirtualCoins::Read { virtual_daa: 94, entries: vec![Some(entry), None] });
        response.outpoints[1].amount = 7;
        assert_eq!(read(response.clone()), VirtualCoins::Unconfirmed);
        response.outpoints[1].amount = 0;
        response.outpoints.reverse();
        assert_eq!(read(response), VirtualCoins::Unconfirmed);
    }
}
