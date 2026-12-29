//! Acceptance executes the selected parent's and every merged source's
//! transactions, but only the accepting block's system operations. Rebuild a
//! single reservation on each candidate/replay, before its UTXO walk. No
//! partial reservation or cached outcome escapes a rejected pass.
use super::*;
use crate::model::stores::evm::EvmPayloadStoreReader;
use kaspa_consensus_core::{
    constants::EVM_HEADER_VERSION, errors::tx::TxRuleError, evm::EvmExecutionPayload, merkle::calc_hash_merkle_root,
    palw_native_resource_v1::NativeCoverageV1, pq_accounts::auth_limits::Block as AuthBlock,
};
use kaspa_consensus_core::{
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_state_v2::{PalwChainStateV2, moe3_award},
    palw_tb1::{qf1_original_carrier as original, qf1_terminal_carrier as court, qf1_work_carrier as work, split_filing},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
};

fn unavailable() -> RuleError {
    RuleError::LocalNativeCapacityUnavailable(NativeCoverageV1::unsupported::<AuthBlock>(
        "AUTH_LIMITS_V1 selected sources",
        "committed header, native body or EVM payload unavailable",
    ))
}

/// A missing committed body cannot be interpreted as an overfull
/// candidate. With the selected parent alone there is nothing to trim.
pub(super) fn retry_single_parent(why: RuleError, parents: usize) -> Result<(), RuleError> {
    if matches!(&why, RuleError::LocalNativeCapacityUnavailable(_)) {
        return Err(why);
    }
    if parents <= 1 {
        return Err(RuleError::LocalNativeCapacityUnavailable(NativeCoverageV1::unsupported::<AuthBlock>(
            "AUTH_LIMITS_V1 virtual candidate",
            &why.to_string(),
        )));
    }
    Ok(())
}

fn reserve_member(
    meter: &mut AuthBlock,
    native: &[Transaction],
    evm: &EvmExecutionPayload,
    coinbase_only: bool,
    (genesis, source_daa, accepting_daa): (kaspa_consensus_core::Hash64, u64, u64),
) -> Result<(), RuleError> {
    // A non-permitted round contributes only the coinbase to the native
    // walk. The EVM executor always walks its own full ordered source list.
    let admitted = if coinbase_only { native.get(..1).ok_or_else(unavailable)? } else { native };
    for tx in admitted {
        meter
            .reserve_native(tx)
            .map_err(|_| RuleError::TxInIsolationValidationFailed(tx.id(), TxRuleError::AuthorizationResourceLimit))?;
    }
    for (i, raw) in evm.transactions.iter().enumerate() {
        meter.reserve_evm_at(raw, genesis, source_daa, accepting_daa).map_err(|why| RuleError::EvmPayloadTxInadmissible(i, why.to_string()))?;
    }
    Ok(())
}

/// A source reference alone (including the reference attached to the
/// Original itself) does not reopen a signature. A standalone disclosure
/// with its reference can be a legacy award. The explicit request, if
/// present, owns the check and the disclosure is then only a preimage.
fn recheck_owner(txs: &[Transaction]) -> Option<&Transaction> {
    let mut disclosure = None;
    for tx in txs.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE) {
        match tx.payload.first_chunk::<8>() {
            Some(work::FINAL_TAG | moe3_award::TAG | court::TAG | court::PARAMETER_TAG | split_filing::TAG) => return Some(tx),
            Some(work::TAG) => disclosure = Some(tx),
            _ => {}
        }
    }
    disclosure
}

pub(super) fn original_at(
    body: &kaspa_consensus_core::block::Block,
    block: kaspa_consensus_core::Hash64,
    reference: Moe2AwardReference,
) -> Result<Option<&Transaction>, RuleError> {
    kaspa_consensus_core::palw_tb1::verify_accepted_body(body, block).map_err(|_| unavailable())?;
    let saved = Moe2AwardReference::from_transactions(body.transactions.iter()).map_err(|_| unavailable())?;
    if saved.claim != reference.claim {
        return Err(unavailable());
    }
    if saved != reference {
        return Ok(None);
    }
    let mut rows = body
        .transactions
        .iter()
        .filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(original::TAG));
    let row = rows.next().ok_or_else(unavailable)?;
    if rows.next().is_some() || original::Qf1OriginalCarrier::decode(&row.payload).is_err() {
        return Err(unavailable());
    }
    Ok(Some(row))
}

impl VirtualStateProcessor {
    pub(super) fn reserve_qf1_recheck(
        &self,
        source: &mut AuthBlock,
        selected: Option<&mut AuthBlock>,
        state: Option<&PalwChainStateV2>,
        txs: &[Transaction],
    ) -> Result<(), RuleError> {
        let Some(trigger) = recheck_owner(txs) else { return Ok(()) };
        let Ok(reference) = Moe2AwardReference::from_transactions(txs.iter()) else {
            // An incomplete group cannot enter the Original verifier.
            return Ok(());
        };
        let state = state.ok_or_else(unavailable)?;
        let Some((block, _)) = state.qf1_original_receipt(reference.claim) else {
            // No admitted winner at this parent. The existing admission
            // decision owns refusal or deferral for this case.
            return Ok(());
        };
        let body = self.qf1_source_block_at(state, block).map_err(|_| unavailable())?;
        let Some(row) = original_at(&body, block, reference)? else { return Ok(()) };
        let charge = |m: &mut AuthBlock| {
            m.reserve_reopened_original(trigger, row)
                .map_err(|_| RuleError::TxInIsolationValidationFailed(trigger.id(), TxRuleError::AuthorizationResourceLimit))
        };
        charge(source)?;
        if let Some(meter) = selected {
            charge(meter)?;
        }
        Ok(())
    }

    fn auth_payload(&self, header: &Header) -> Result<EvmExecutionPayload, RuleError> {
        if header.version < EVM_HEADER_VERSION {
            return Ok(Default::default());
        }
        let payload = match self.evm_payload_store.get(header.hash) {
            Ok(body) => body,
            Err(StoreError::KeyNotFound(_)) => EvmExecutionPayload::default(),
            Err(_) => return Err(unavailable()),
        };
        // Empty payloads have no row. A missing nonempty payload must
        // never become zero cost or disqualify a block on this node alone.
        if payload.payload_hash() != header.evm_payload_hash {
            return Err(unavailable());
        }
        Ok(payload)
    }

    pub(super) fn check_selected_auth(
        &self,
        ctx: &mut UtxoProcessingContext<'_>,
        daa: u64,
        accepting: Option<&Header>,
        template: Option<&EvmExecutionPayload>,
        body: Option<&[Transaction]>,
        state: Option<&PalwChainStateV2>,
    ) -> Result<(), RuleError> {
        // The payee belongs to the ACCEPTING block. Its tx body, not
        // a merged contributor, also supplies the template/replay payee.
        ctx.gc2_court_receiver = None;
        ctx.selected_auth = None;
        if let Some(header) = accepting
            && let Some(profile) = self.native_redemption_params_v33.isolated_gc2_profile_at(daa)
            && kaspa_consensus_core::palw_gc2::court_v3::registration::release(profile, daa).map_err(|_| unavailable())?.is_some()
        {
            let retained;
            let txs = if let Some(txs) = body {
                txs
            } else {
                retained = self.block_transactions_store.get(header.hash).map_err(|_| unavailable())?;
                retained.as_slice()
            };
            let first = txs.first().filter(|tx| tx.is_coinbase()).ok_or_else(unavailable)?;
            if calc_hash_merkle_root(txs.iter()) != header.hash_merkle_root {
                return Err(unavailable());
            }
            let payee = self.coinbase_manager.deserialize_coinbase_payload(&first.payload).map_err(|_| unavailable())?;
            ctx.gc2_court_receiver = Some((header.hash, payee.miner_data.script_public_key));
        }
        let Some(mut meter) = self.transaction_validator.source_auth_meter(daa) else {
            return Ok(());
        };
        // Virtual has no own payload yet. Both existing system operations
        // are signature-free. Templates and committed blocks price them here.
        let stored;
        let own = if let Some(own) = template {
            Some(own)
        } else if let Some(header) = accepting {
            stored = self.auth_payload(header)?;
            Some(&stored)
        } else {
            None
        };
        if let Some(own) = own {
            for (i, op) in own.system_ops.iter().enumerate() {
                meter.reserve_system(op).map_err(|why| RuleError::EvmPayloadTxInadmissible(i, why.to_string()))?;
            }
        }
        if let Some(header) = accepting {
            let retained;
            let txs = if let Some(txs) = body {
                txs
            } else {
                retained = self.block_transactions_store.get(header.hash).map_err(|_| unavailable())?;
                if retained.is_empty() || calc_hash_merkle_root(retained.iter()) != header.hash_merkle_root {
                    return Err(unavailable());
                }
                retained.as_slice()
            };
            meter
                .reserve_header(header)
                .map_err(|why| RuleError::BadPalwCarriageAdmission { algo_id: header.pow_algo_id, reason: why.to_string() })?;
            if recheck_owner(txs).is_some() {
                // Source validation had no selected state. Rebuild its
                // original reservation and extend it before re-verifying.
                let mut source = AuthBlock::default();
                source.reserve_header(header).map_err(|_| unavailable())?;
                let payload = own.ok_or_else(unavailable)?;
                reserve_member(&mut source, txs, payload, false, (self.genesis.hash, header.daa_score, daa))?;
                for (i, op) in payload.system_ops.iter().enumerate() {
                    source.reserve_system(op).map_err(|why| RuleError::EvmPayloadTxInadmissible(i, why.to_string()))?;
                }
                self.reserve_qf1_recheck(&mut source, Some(&mut meter), state, txs)?;
            }
        }
        let ordered = if let Some(order) = ctx.gc2_order() {
            order.blocks().to_vec()
        } else {
            self.acceptance_ordered_mergeset(&ctx.ghostdag_data, daa)
        };
        if ordered.first() != Some(&ctx.selected_parent()) {
            return Err(unavailable());
        }
        let mut court_prefix = std::collections::BTreeMap::new();
        for (i, hash) in ordered.into_iter().enumerate() {
            let header = self.headers_store.get_header(hash).map_err(|_| unavailable())?;
            let native = self.block_transactions_store.get(hash).map_err(|_| unavailable())?;
            if header.hash != hash
                || !native.first().is_some_and(Transaction::is_coinbase)
                || calc_hash_merkle_root(native.iter()) != header.hash_merkle_root
            {
                return Err(unavailable());
            }
            let coinbase_only = i != 0
                && ctx.palw_round_verdicts.as_ref().is_some_and(|r| r.round_blocks.contains(&hash) && !r.permitted.contains(&hash));
            reserve_member(
                &mut meter, native.as_slice(), &self.auth_payload(&header)?, coinbase_only,
                (self.genesis.hash, header.daa_score, daa),
            )?;
            if !coinbase_only && ctx.gc2_court_receiver.is_some() {
                for tx in native.iter().filter(|tx| kaspa_consensus_core::palw_gc2::court_v3::accepted::matches(tx)) {
                    let count = state
                        .ok_or_else(unavailable)?
                        .gc2_court_prefix_recheck_v3(tx, &mut court_prefix)
                        .map_err(|_| unavailable())?;
                    meter
                        .reserve_court_recheck(tx, count)
                        .map_err(|_| RuleError::TxInIsolationValidationFailed(tx.id(), TxRuleError::AuthorizationResourceLimit))?;
                }
            }
        }
        ctx.selected_auth = Some(meter);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source_context() -> (kaspa_consensus_core::Hash64, u64, u64) {
        (kaspa_consensus_core::Hash64::from_u64_word(1), 20, 21)
    }
    use kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE;

    fn tx(payload: Vec<u8>) -> Transaction {
        Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload)
    }

    #[test]
    fn only_one_explicit_work_or_court_request_owns_the_reopen() {
        for tag in [work::FINAL_TAG, moe3_award::TAG, court::TAG, court::PARAMETER_TAG, split_filing::TAG] {
            let mut group = [tx(work::TAG.to_vec()), tx(tag.to_vec())];
            for _ in 0..2 {
                assert_eq!(recheck_owner(&group).unwrap().payload.as_slice(), tag);
                group.reverse();
            }
        }
        assert!(recheck_owner(&[tx(original::TAG.to_vec())]).is_none());
    }

    fn replies(n: usize) -> Transaction {
        use kaspa_consensus_core::palw_tb1::panel_reply_carrier::{PANEL_REPLY_KEY_BYTES, PANEL_REPLY_SIGNATURE_BYTES, TAG};
        let mut bytes = TAG.to_vec();
        bytes.resize(bytes.len() + n * (PANEL_REPLY_KEY_BYTES + PANEL_REPLY_SIGNATURE_BYTES), 0);
        tx(bytes)
    }

    fn falcon() -> Vec<u8> {
        let mut raw = b"LMC-EVM2".to_vec();
        raw.resize(raw.len() + 64 + 8 + 12 + 64 + 8 + 8 + 20 + 16, 0);
        raw.push(1);
        raw.extend([0; 20 + 32]);
        raw.extend(61_000u64.to_be_bytes());
        raw.extend([0; 32]);
        raw.extend(3u32.to_be_bytes());
        raw.extend([4, 5, 6]);
        raw.resize(raw.len() + 897 + 666, 0);
        raw
    }

    #[test]
    fn retry_only_a_prospective_merge_with_optional_parents_and_complete_sources() {
        let over = || RuleError::EvmPayloadTxInadmissible(3, "source authorization limit".into());
        assert!(retry_single_parent(over(), 2).is_ok());
        assert!(matches!(retry_single_parent(over(), 1), Err(RuleError::LocalNativeCapacityUnavailable(_))));
        assert!(matches!(retry_single_parent(unavailable(), 2), Err(RuleError::LocalNativeCapacityUnavailable(_))));
        let mut meter = AuthBlock::default();
        let coinbase = Transaction::new(0, vec![], vec![], 0, kaspa_consensus_core::subnets::SUBNETWORK_ID_COINBASE, 0, vec![]);
        let body = [coinbase, replies(1)];
        reserve_member(&mut meter, &body, &EvmExecutionPayload::default(), true, source_context()).unwrap();
        assert_eq!(meter.used().checks, 0);
        reserve_member(&mut meter, &body, &EvmExecutionPayload::default(), false, source_context()).unwrap();
        assert_eq!(meter.used().checks, 1);
    }

    #[test]
    fn merged_accounts_panel_and_evm_replay_the_same_physical_prefix() {
        let mut command = misaka_pq_auth::account::COMMAND_MAGIC.to_vec();
        command.resize(command.len() + 66 + 2592 + 64 + 4627 + 29792, 0);
        let native = vec![tx(command), replies(1)];
        let evm = EvmExecutionPayload { transactions: vec![falcon()], ..Default::default() };
        let run = |body: &[Transaction], payload: &EvmExecutionPayload| {
            let mut meter = AuthBlock::default();
            for _ in 0..45 {
                reserve_member(&mut meter, body, payload, false, source_context()).unwrap();
            }
            assert_eq!(meter.used().auth_bytes, 45 * (37075 + 7219 + 1563));
            reserve_member(&mut meter, &[replies(4)], &EvmExecutionPayload::default(), false, source_context()).unwrap();
            for _ in 0..3 {
                reserve_member(&mut meter, &[], payload, false, source_context()).unwrap();
            }
            let before = meter.used();
            assert_eq!(before.auth_bytes, 2_097_130);
            assert!(matches!(reserve_member(&mut meter, &[], payload, false, source_context()), Err(RuleError::EvmPayloadTxInadmissible(..))));
            assert_eq!(meter.used(), before);
            before
        };
        let reopened: Vec<Transaction> = borsh::from_slice(&borsh::to_vec(&native).unwrap()).unwrap();
        let reopened_evm = borsh::from_slice(&borsh::to_vec(&evm).unwrap()).unwrap();
        assert_eq!(run(&native, &evm), run(&reopened, &reopened_evm));
    }
}
