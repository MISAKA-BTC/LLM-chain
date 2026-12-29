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
        meter.reserve_existing_evm(raw).map_err(|why| RuleError::EvmPayloadTxInadmissible(i, why.to_string()))?;
    }
    Ok(())
}

impl VirtualStateProcessor {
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
        ctx: &UtxoProcessingContext<'_>,
        daa: u64,
        accepting: Option<&Header>,
        template: Option<&EvmExecutionPayload>,
    ) -> Result<(), RuleError> {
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
        let ordered = if let Some(order) = ctx.gc2_order() {
            order.blocks().to_vec()
        } else {
            self.acceptance_ordered_mergeset(&ctx.ghostdag_data, daa)
        };
        if ordered.first() != Some(&ctx.selected_parent()) {
            return Err(unavailable());
        }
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
            reserve_member(&mut meter, native.as_slice(), &self.auth_payload(&header)?, coinbase_only)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE;

    fn tx(payload: Vec<u8>) -> Transaction {
        Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload)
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
        reserve_member(&mut meter, &body, &EvmExecutionPayload::default(), true).unwrap();
        assert_eq!(meter.used().checks, 0);
        reserve_member(&mut meter, &body, &EvmExecutionPayload::default(), false).unwrap();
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
                reserve_member(&mut meter, body, payload, false).unwrap();
            }
            assert_eq!(meter.used().auth_bytes, 45 * (37075 + 7219 + 1563));
            reserve_member(&mut meter, &[replies(4)], &EvmExecutionPayload::default(), false).unwrap();
            for _ in 0..3 {
                reserve_member(&mut meter, &[], payload, false).unwrap();
            }
            let before = meter.used();
            assert_eq!(before.auth_bytes, 2_097_130);
            assert!(matches!(reserve_member(&mut meter, &[], payload, false), Err(RuleError::EvmPayloadTxInadmissible(..))));
            assert_eq!(meter.used(), before);
            before
        };
        let reopened: Vec<Transaction> = borsh::from_slice(&borsh::to_vec(&native).unwrap()).unwrap();
        let reopened_evm = borsh::from_slice(&borsh::to_vec(&evm).unwrap()).unwrap();
        assert_eq!(run(&native, &evm), run(&reopened, &reopened_evm));
    }
}
