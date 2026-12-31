//! Archival preflight under the old T12 rules. Never run a history walk from
//! child validation. Order pricing, burns and fee splitting belong to the
//! original UTXO-valid fold. Reopen its actual liabilities and match each
//! discharge to an authenticated coinbase or EVM execution.
use super::{CapacityAnchorV1, Hash64, MarketCloseV1, Params, check_pq_market_drain};
use crate::{
    acceptance_data::AcceptanceData,
    api::ConsensusApi,
    block::Block,
    blockstatus::BlockStatus,
    evm::{EVM_CHAIN_ID, EvmSystemOp, MISAKA_EVM_SYSTEM_OPS_CONTEXT, evm_payload_matches_header},
    hashing, merkle,
    mldsa87_primitives::p2pkh_mldsa87_spk,
    palw_fork_choice_rule_e_leaf_v3::palw_committed_state_root_v2,
    palw_native_resource_v1::{NativeChainStateV1, NativeStateDeltaV1},
    palw_state_v2::{
        PALW_STATE_V2_MODEL_PAYOUT_KEY_PREFIX, PALW_V2_MAX_PAYOUTS_PER_BLOCK, PalwChainStateV2, PalwDeltaEntryV2, PalwPayoutV2,
        PalwStateParamsV2, palw_model_refund_payout_key_v1, qf1_terminal_court::TABLE,
    },
    tx::TransactionOutput,
};
use kaspa_hashes::{EvmH256, blake2b_256_keyed};
use sha3::{Digest, Sha3_512};
use std::io;

// Private journal tag in palw_state_v2::moe3_order.
const DEFERRED: &[u8] = b"MOE3/funded-refund/v1/";

fn checked_block(api: &dyn ConsensusApi, id: Hash64) -> Result<Block, String> {
    let block = api.get_block(id).map_err(|e| e.to_string())?;
    if block.hash() != id
        || hashing::header::hash(&block.header) != id
        || merkle::calc_hash_merkle_root(block.transactions.iter()) != block.header.hash_merkle_root
        || !evm_payload_matches_header(&block.header, &block.evm_payload)
        || !block.transactions.first().is_some_and(|tx| tx.is_coinbase() && tx.id_is_current())
    {
        return Err(format!("missing or inconsistent market history body at {id}"));
    }
    Ok(block)
}

// A payout in block B becomes a UTXO only when the next selected block
// accepts B's coinbase. A queue deletion in the last block alone is not cash.
fn check_acceptance(
    data: &AcceptanceData,
    block: &Block,
    parent: &Block,
    source: impl Fn(Hash64) -> Result<Block, String>,
) -> Result<(), String> {
    let mut ids = Vec::new();
    let mut paid = false;
    for group in data {
        if group.accepted_transactions.is_empty() {
            continue;
        }
        let merged;
        let body = if group.block_hash == parent.hash() {
            parent
        } else {
            merged = source(group.block_hash)?;
            &merged
        };
        for tx in &group.accepted_transactions {
            let raw = body.transactions.get(tx.index_within_block as usize).ok_or("missing accepted market source")?;
            if !raw.id_is_current() || raw.id() != tx.transaction_id {
                return Err("accepted transaction differs from the original source body".into());
            }
            if tx.index_within_block == 0 {
                if paid || group.block_hash != parent.hash() || tx.transaction_id != parent.transactions[0].id() {
                    return Err("wrong or duplicate accepted parent coinbase".into());
                }
                paid = true;
            }
            ids.push(tx.transaction_id);
        }
    }
    if !paid || merkle::chained_accepted_id_root(parent.header.accepted_id_merkle_root, ids) != block.header.accepted_id_merkle_root {
        return Err("incomplete or mixed accepted transaction history".into());
    }
    Ok(())
}

fn verify_acceptance(api: &dyn ConsensusApi, params: &Params, block: &Block, parent: &Block) -> Result<(), String> {
    if let Some(profile) = params.isolated_gc2_profile_at(block.header.daa_score) {
        let mut seen = false;
        api.palw_with_gc2_acceptance_v1(block.hash(), profile.manifest().history, &mut |data| {
            if seen {
                return Err(io::Error::other("duplicate retained acceptance"));
            }
            seen = true;
            check_acceptance(data, block, parent, |id| checked_block(api, id)).map_err(io::Error::other)
        })
        .map_err(|e| e.to_string())?;
        if !seen {
            return Err("missing retained acceptance".into());
        }
    } else {
        let data = api.get_block_acceptance_data(block.hash()).map_err(|e| e.to_string())?;
        check_acceptance(&data, block, parent, |id| checked_block(api, id))?;
    }
    Ok(())
}

fn check_payouts(
    prefix: &[(Hash64, PalwPayoutV2)],
    entries: &[PalwDeltaEntryV2],
    outputs: &[TransactionOutput],
    is_anchor: bool,
) -> Result<(), &'static str> {
    let removed = entries.iter().filter_map(|entry| match entry {
        PalwDeltaEntryV2::Payout { key, old: Some(value), new: None } => Some((*key, *value)),
        _ => None,
    });
    if !removed.eq(prefix.iter().copied()) {
        return Err("queue deletions differ from the selected parent's payable prefix");
    }
    let market = |key: &Hash64| key.as_byte_slice()[0] == PALW_STATE_V2_MODEL_PAYOUT_KEY_PREFIX;
    if is_anchor && prefix.iter().any(|(key, _)| market(key)) {
        return Err("market coinbase still awaits acceptance");
    }
    // The same ordered prefix as palw_pending_payout_outputs_v2. At most
    // one inclusion bounty follows it in the validated coinbase.
    let matches = |tail: usize| {
        outputs.len().checked_sub(prefix.len() + tail).is_some_and(|start| {
            prefix.iter().zip(&outputs[start..]).all(|((_, row), output)| {
                output.value == row.amount && output.script_public_key == p2pkh_mldsa87_spk(&row.payload.as_bytes())
            })
        })
    };
    if !matches(0) && !matches(1) {
        return Err("coinbase does not discharge the complete payable prefix");
    }
    for entry in entries {
        match entry {
            PalwDeltaEntryV2::Payout { key, old: Some(_), new: Some(_) } if market(key) => {
                return Err("ambiguous market payout replacement");
            }
            // The funded-refund journal moves a row into the regular queue
            // under the source transaction key, with the original payee and amount.
            PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old: Some(bytes), new } if key.starts_with(DEFERRED) => {
                let suffix = &key[DEFERRED.len()..];
                if new.is_some() || suffix.len() != 8 + 64 {
                    return Err("malformed deferred refund discharge");
                }
                let txid = Hash64::from_slice(&suffix[8..]);
                let key = palw_model_refund_payout_key_v1(&txid);
                let row: PalwPayoutV2 = borsh::from_slice(bytes).map_err(|_| "invalid deferred refund amount or payee")?;
                if row.amount == 0
                    || entries
                        .iter()
                        .filter(|e| {
                            matches!(
                                e, PalwDeltaEntryV2::Payout { key: k, old: None, new: Some(p) } if *k == key && *p == row
                            )
                        })
                        .count()
                        != 1
                {
                    return Err("deferred refund lost or paid to a different recipient");
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn check_evm(
    api: &dyn ConsensusApi,
    params: &Params,
    parent: &PalwChainStateV2,
    block: &Block,
    entries: &[PalwDeltaEntryV2],
) -> Result<(), String> {
    let expected = parent.evm_settlements();
    let ops = &block.evm_payload.system_ops;
    check_settlements(&expected, ops, entries)?;
    if params.is_evm_active(block.header.daa_score) {
        let execution = api.get_evm_header_of(block.hash()).map_err(|e| e.to_string())?.ok_or("missing EVM execution history")?;
        let bytes = borsh::to_vec(ops).map_err(|e| e.to_string())?;
        if block.header.version < crate::constants::EVM_HEADER_VERSION
            || execution.evm_chain_id != EVM_CHAIN_ID
            || execution.commitment_root() != block.header.evm_commitment_root
            || execution.system_ops_root != EvmH256::from_bytes(blake2b_256_keyed(MISAKA_EVM_SYSTEM_OPS_CONTEXT, &bytes))
        {
            return Err("uncommitted EVM settlement history".into());
        }
    } else if !ops.is_empty() {
        return Err("EVM settlement outside its execution profile".into());
    }
    Ok(())
}

fn check_settlements(
    expected: &[crate::evm::model_market::PalwEvmSettlementV1],
    ops: &[EvmSystemOp],
    entries: &[PalwDeltaEntryV2],
) -> Result<(), &'static str> {
    let paid = ops.iter().filter_map(|op| match op {
        EvmSystemOp::MarketSettle(row) => Some(row),
        EvmSystemOp::DepositClaim(_) => None,
    });
    let drained = entries.iter().filter_map(|entry| match entry {
        PalwDeltaEntryV2::EvmSettlement { key, old: Some(row), new: None } => Some((*key, row)),
        _ => None,
    });
    if !paid.eq(expected.iter()) || !drained.eq(expected.iter().map(|row| (row.seq, row))) {
        return Err("missing, altered or duplicate MarketSettle");
    }
    Ok(())
}

const PROGRESS_INTERVAL: u64 = 4_096;

/// Supply the independently authenticated pre-cut state and the archive's
/// fallible status and `delta_of_retained_v1` readers. There is no arbitrary starting checkpoint,
/// aggregate-count input or pruned-history fallback. Errors hold the cut.
pub fn reconcile_market_close_v1(
    api: &dyn ConsensusApi,
    params: &Params,
    state_params: &PalwStateParamsV2,
    anchor: CapacityAnchorV1,
    state: NativeChainStateV1,
    delta_of: impl FnMut(Hash64) -> Result<(BlockStatus, Hash64, NativeStateDeltaV1), String>,
) -> Result<MarketCloseV1, String> {
    reconcile_market_close_with_progress_v1(api, params, state_params, anchor, state, delta_of, |_, _, _| {})
}

/// Report only fully checked steps. Reaching the last cursor alone never
/// substitutes for success of the selected-tip checks in the caller.
pub fn reconcile_market_close_with_progress_v1(
    api: &dyn ConsensusApi,
    params: &Params,
    state_params: &PalwStateParamsV2,
    anchor: CapacityAnchorV1,
    mut state: NativeChainStateV1,
    mut delta_of: impl FnMut(Hash64) -> Result<(BlockStatus, Hash64, NativeStateDeltaV1), String>,
    mut report: impl FnMut(u64, Hash64, u64),
) -> Result<MarketCloseV1, String> {
    let genesis = params.genesis.hash;
    if !params.is_palw_testnet12_genesis()
        || params.evm_pq_launch.is_some()
        || params.t12_pq_rules.is_some()
        || anchor.block == genesis
        || state.state_root() != anchor.palw_state
        || !api.is_chain_block(anchor.block).map_err(|e| e.to_string())?
    {
        return Err("expected the verified T12 pre-cut selected parent".into());
    }
    check_pq_market_drain(&state).map_err(|e| format!("market drain at {} DAA {}: {e}", anchor.block, anchor.daa_score))?;
    let mut block =
        checked_block(api, anchor.block).map_err(|e| format!("read market anchor {} DAA {}: {e}", anchor.block, anchor.daa_score))?;
    if (block.header.daa_score, block.header.blue_score) != (anchor.daa_score, anchor.blue_score) {
        return Err("selected parent clock mismatch".into());
    }
    let mut digest = Sha3_512::new();
    digest.update(b"MISAKA/T12/PQ/market-close/v1");
    digest.update(genesis.as_bytes());
    digest.update(params.consensus_params_id().as_bytes());
    let mut checked = 0;
    while block.hash() != genesis {
        let id = block.hash();
        let daa = block.header.daa_score;
        if checked % PROGRESS_INTERVAL == 0 {
            report(checked, id, daa);
        }
        let at = |stage: &str, error: &str| format!("{stage} at {id} DAA {daa}: {error}");
        let (status, root, delta) = delta_of(id).map_err(|e| at("read market status and PALW delta", &e))?;
        if status != BlockStatus::StatusUTXOValid {
            return Err(at("verify market status", "block is not UTXO-valid"));
        }
        let parent_id = api.get_selected_parent_hash(id).map_err(|e| at("read market selected parent", &e.to_string()))?;
        let parent = checked_block(api, parent_id).map_err(|e| at("read market parent body", &format!("{parent_id}: {e}")))?;
        if root != state.state_root()
            || state.last_point() != Some(&delta.point)
            || (delta.point.block, delta.point.daa_score, delta.point.blue_score)
                != (id, block.header.daa_score, block.header.blue_score)
            || parent.header.blue_score >= block.header.blue_score
            || parent.header.daa_score > block.header.daa_score
        {
            return Err(at("verify market PALW delta", "mixed or incomplete delta"));
        }
        verify_acceptance(api, params, &block, &parent).map_err(|e| at("verify market acceptance", &e))?;
        state = state.into_delta_v1(&delta, state_params, true).map_err(|e| at("revert market PALW delta", &format!("{e:?}")))?;
        if hashing::header::committed_palw_parent_root(&block.header) != Some(palw_committed_state_root_v2(&state, params))
            || state.last_point().map(|p| p.block).unwrap_or(genesis) != parent_id
        {
            return Err(at("verify historical PALW parent", "parent state or commitment differs"));
        }
        let prefix: Vec<_> = state.pending_payouts_iter().take(PALW_V2_MAX_PAYOUTS_PER_BLOCK).map(|(k, v)| (*k, *v)).collect();
        check_payouts(&prefix, &delta.entries, &block.transactions[0].outputs, id == anchor.block)
            .map_err(|e| at("verify market native payments", e))?;
        check_evm(api, params, &state, &block, &delta.entries).map_err(|e| at("verify market EVM settlements", &e))?;
        // The block hash binds the accepted IDs, coinbase bytes, EVM
        // execution and parent root. The last result root is pinned separately.
        digest.update(id.as_bytes());
        digest.update(root.as_bytes());
        block = parent;
        checked += 1;
    }
    if !api.is_chain_block(anchor.block).map_err(|e| e.to_string())? {
        return Err("audited market parent was detached".into());
    }
    report(checked, genesis, block.header.daa_score);
    Ok(MarketCloseV1 {
        reconciliation: Hash64::from_bytes(digest.finalize().into()),
        open_orders: 0,
        unpaid_refunds: 0,
        unpaid_sales: 0,
        unsettled_legs: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        acceptance_data::{AcceptedTxEntry, MergesetBlockAcceptanceData},
        config::genesis::PALW_T12_GENESIS,
        palw_state_v2::moe3_order::{order_creator_keys, sell_payout_key},
    };

    #[test]
    fn market_close_requires_the_complete_sale_and_fee_prefix_and_its_next_acceptance() {
        let h = Hash64::from_u64_word;
        let [owner, contributor] = order_creator_keys(18, 2, &h(7), &h(9));
        let mut prefix = vec![
            (sell_payout_key(18, 2, &h(7), &h(9)), PalwPayoutV2 { payload: h(40), amount: 100 }),
            (owner, PalwPayoutV2 { payload: h(41), amount: 3 }),
            (contributor, PalwPayoutV2 { payload: h(42), amount: 1 }),
        ];
        prefix.sort_by_key(|(key, _)| *key);
        let entries: Vec<_> = prefix.iter().map(|&(key, row)| PalwDeltaEntryV2::Payout { key, old: Some(row), new: None }).collect();
        let outputs: Vec<_> =
            prefix.iter().map(|(_, row)| TransactionOutput::new(row.amount, p2pkh_mldsa87_spk(&row.payload.as_bytes()))).collect();
        assert!(check_payouts(&prefix, &entries, &outputs, false).is_ok());
        assert!(check_payouts(&prefix, &entries, &outputs, true).is_err());
        for i in 0..prefix.len() {
            let mut missing = outputs.clone();
            missing.remove(i);
            assert!(check_payouts(&prefix, &entries, &missing, false).is_err());
            let mut short = outputs.clone();
            short[i].value -= 1;
            assert!(check_payouts(&prefix, &entries, &short, false).is_err());
            let mut wrong = outputs.clone();
            wrong[i].script_public_key = p2pkh_mldsa87_spk(&h(99).as_bytes());
            assert!(check_payouts(&prefix, &entries, &wrong, false).is_err());
        }
        assert!(check_payouts(&prefix, &entries[1..], &outputs, false).is_err());
    }

    #[test]
    fn market_close_deferred_refund_must_be_queued_once_for_the_original_payer() {
        let txid = Hash64::from_u64_word(22);
        let row = PalwPayoutV2 { payload: Hash64::from_u64_word(99), amount: 123 };
        let removal = PalwDeltaEntryV2::KernelRouteRow {
            table: TABLE,
            key: [b"MOE3/funded-refund/v1/".as_slice(), &44u64.to_be_bytes(), txid.as_byte_slice()].concat(),
            old: Some(borsh::to_vec(&row).unwrap()),
            new: None,
        };
        let queue = |value| PalwDeltaEntryV2::Payout { key: palw_model_refund_payout_key_v1(&txid), old: None, new: Some(value) };
        let check = |entries: &[PalwDeltaEntryV2]| check_payouts(&[], entries, &[], false);
        assert!(check(&[queue(row), removal.clone()]).is_ok());
        assert!(check(std::slice::from_ref(&removal)).is_err());
        assert!(check(&[queue(PalwPayoutV2 { amount: 122, ..row }), removal.clone()]).is_err());
        assert!(check(&[queue(PalwPayoutV2 { payload: txid, ..row }), removal.clone()]).is_err());
        assert!(check(&[queue(row), queue(row), removal]).is_err());
    }

    #[test]
    fn market_close_matches_the_parent_evm_queue_and_committed_system_ops() {
        use crate::evm::{
            EvmAddress,
            model_market::{PALW_EVM_ACTION_SELL, PalwEvmSettlementOutcomeV1, PalwEvmSettlementV1},
        };
        let row = PalwEvmSettlementV1 {
            seq: 0,
            account: EvmAddress::from_bytes([7; 20]),
            line_id: Hash64::from_u64_word(3),
            action: PALW_EVM_ACTION_SELL,
            escrow_sompi: 0,
            outcome: PalwEvmSettlementOutcomeV1::Filled { units: 2, gross_sompi: 4, net_sompi: 3, price_after_sompi: 90 },
        };
        let entries = [PalwDeltaEntryV2::EvmSettlement { key: 0, old: Some(row), new: None }];
        let paid = EvmSystemOp::MarketSettle(row);
        assert!(check_settlements(&[row], std::slice::from_ref(&paid), &entries).is_ok());
        assert!(check_settlements(&[row], &[], &entries).is_err());
        assert!(check_settlements(&[row], std::slice::from_ref(&paid), &[]).is_err());
        assert!(check_settlements(&[row], &[paid.clone(), paid], &entries).is_err());
        let other = EvmSystemOp::MarketSettle(PalwEvmSettlementV1 { account: EvmAddress::from_bytes([8; 20]), ..row });
        assert!(check_settlements(&[row], &[other], &entries).is_err());
    }

    #[test]
    fn market_close_rejects_truncated_acceptance_and_detached_coinbase() {
        let parent = Block::from(&PALW_T12_GENESIS);
        let coinbase = parent.transactions[0].id();
        let mut child = (*parent.header).clone();
        child.accepted_id_merkle_root = merkle::chained_accepted_id_root(parent.header.accepted_id_merkle_root, vec![coinbase]);
        child.finalize();
        let block = Block::from_header(child);
        let mut data = vec![MergesetBlockAcceptanceData {
            block_hash: parent.hash(),
            accepted_transactions: vec![AcceptedTxEntry { transaction_id: coinbase, index_within_block: 0 }],
        }];
        let check = |rows: &AcceptanceData| check_acceptance(rows, &block, &parent, |_| Err("source absent".into()));
        assert!(check(&data).is_ok());
        data[0].block_hash = Hash64::from_u64_word(13);
        assert!(check(&data).is_err());
        data[0].block_hash = parent.hash();
        data[0].accepted_transactions.push(AcceptedTxEntry { transaction_id: coinbase, index_within_block: 1 });
        assert!(check(&data).is_err());
        data[0].accepted_transactions.pop();
        data[0].accepted_transactions.pop();
        assert!(check(&data).is_err());
        data.clear();
        assert!(check(&data).is_err());
    }
}
