//! A writer event supplies the recipient. Its PALW settlement supplies the
//! amount or refusal. Neither one, or the EVM success bit, suffices alone.
use super::*;
use crate::{GetEvmTransactionReceiptResponse, GetEvmTxInclusionStatusResponse};
use kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1;

// A locator is not a credit. The caller must still read the selected
// account detail, including the corresponding receipt and writer logs.
fn location(status: &GetEvmTxInclusionStatusResponse) -> Result<Option<(Hash64, u32)>, &'static str> {
    if status.accepted_in.is_empty() {
        return if status.receipt_index == 0 { Ok(None) } else { Err(INVALID) };
    }
    let block = status.accepted_in.parse::<Hash64>().map_err(|_| INVALID)?;
    if block == Hash64::default() || block.to_string() != status.accepted_in || status.last_skip_class != 0 {
        return Err(INVALID);
    }
    Ok(Some((block, status.receipt_index)))
}

impl Migration {
    /// Locate a previously observed transaction after its original acceptance
    /// detached. Pending or merely included payloads do not locate a receipt.
    pub async fn selected_location(&self, api: &dyn RpcApi) -> Result<Option<(Hash64, u32)>, &'static str> {
        if !self.valid() {
            return Err(INVALID);
        }
        match api.get_evm_tx_inclusion_status(format!("0x{}", self.transaction)).await {
            Ok(status) => location(&status),
            Err(crate::RpcError::UnsupportedFeature | crate::RpcError::NotImplemented) => Ok(None),
            Err(_) => Err(INVALID),
        }
    }

    pub fn valid(&self) -> bool {
        !self.transaction.is_zero() && (self.sequence as usize) < MAX_MARKET_ACTIONS_PER_EVM_BLOCK
            && self.sequence <= self.log_index && self.recipient != Hash64::default() && self.model != Hash64::default()
            && match self.outcome {
                Outcome::Credited(n) => (1..=PALW_MODEL_SUPPLY_UNITS_V1).contains(&n),
                Outcome::Refused(code) => code == refusal::RELEASES_NOTHING,
            }
    }

    fn matches_settlement(&self, row: &PalwEvmSettlementV1) -> bool {
        if self.sequence != row.seq || self.model != row.line_id || row.escrow_sompi != 0
            || row.action != PALW_EVM_ACTION_CLAIM_LEGACY_POSITION
        {
            return false;
        }
        match (self.outcome, row.outcome) {
            (Outcome::Credited(n), PalwEvmSettlementOutcomeV1::Filled {
                units, gross_sompi:0, net_sompi:0, price_after_sompi:0,
            }) => n == units,
            (Outcome::Refused(code), PalwEvmSettlementOutcomeV1::Refused { reason }) => code == reason,
            _ => false,
        }
    }
}

impl Detail {
    /// Enforce the same bounds and transaction grouping on a reopened
    /// observation as on a fresh reply before following any saved IDs.
    pub fn valid_migration_rows(&self) -> bool {
        self.migrations.len() <= MAX_MARKET_ACTIONS_PER_EVM_BLOCK_PER_ACCOUNT
            && (self.migrations.is_empty() || self.header_evm_root != Hash64::default())
            && self.migrations.windows(2).all(|m| {
                m[0].transaction_index <= m[1].transaction_index && m[0].sequence < m[1].sequence
                    && m[1].log_index.checked_sub(m[0].log_index).is_some_and(|gap| gap >= m[1].sequence - m[0].sequence)
            })
            && self.migrations.iter().enumerate().all(|(i, m)| m.valid()
                && self.migrations[..i].iter().all(|p| (p.transaction == m.transaction) == (p.transaction_index == m.transaction_index)))
    }

    // RPC receipt logs are transaction-local. The asset view indexes logs
    // across the whole EVM block. All matching rows must imply one offset.
    pub fn migration_receipts(
        &self, id: &str, receipt: &GetEvmTransactionReceiptResponse,
    ) -> Result<Vec<Migration>, &'static str> {
        if !receipt.found || !receipt.succeeded || receipt.accepting_block != self.block.to_string()
            || receipt.gas_used > receipt.cumulative_gas_used
        {
            return Err(INVALID);
        }
        let topic = action_queued_topic().to_string();
        let source = format!("{:024}{}", 0, self.address);
        let action = format!("{PALW_EVM_ACTION_CLAIM_LEGACY_POSITION:064x}");
        let mut logs = receipt.logs.iter().enumerate().filter(|(_, log)| log.address == MISAKA_MODEL_WRITER.to_string()
            && log.topics.first() == Some(&topic) && log.topics.get(1) == Some(&source) && log.data.starts_with(&action));
        let mut offset = None;
        let mut effects = vec![];
        for row in &self.migrations {
            let same = format!("0x{}", row.transaction) == id;
            if same != (row.transaction_index == receipt.receipt_index) {
                return Err(INVALID);
            }
            if same {
                let (index, log) = logs.next().ok_or(INVALID)?;
                let start = row.log_index.checked_sub(u32::try_from(index).map_err(|_| INVALID)?).ok_or(INVALID)?;
                if !row.valid() || !row.matches_log(self.address, log) || offset.replace(start).is_some_and(|old| old != start) {
                    return Err(INVALID);
                }
                effects.push(*row);
            }
        }
        if logs.next().is_some() {
            return Err(INVALID);
        }
        Ok(effects)
    }

    pub(super) async fn verify_receipts(&self, api: &dyn RpcApi) -> Result<(), &'static str> {
        let mut number = None;
        // check() limits this to the existing per-account action cap.
        for group in self.migrations.chunk_by(|a, b| a.transaction == b.transaction) {
            let id = format!("0x{}", group[0].transaction);
            let receipt = api.get_evm_transaction_receipt(id.clone()).await.map_err(|_| INVALID)?;
            if group[0].selected_location(api).await? != Some((self.block, receipt.receipt_index))
                || number.replace(receipt.evm_number).is_some_and(|n| n != receipt.evm_number)
                || self.migration_receipts(&id, &receipt)?.as_slice() != group
            {
                return Err(INVALID);
            }
        }
        Ok(())
    }

    /// An accepting header commits its parent. Use the selected child's
    /// verified carriage for post-state settlement and inventory checks.
    pub fn check_position_carriage(&self, child: &PalwStateCarriageVerifiedV1) -> Result<(), &'static str> {
        if child.parent != self.block || child.parent_daa != self.daa || child.state_root != self.state_root
            || child.state.last_point().is_none_or(|p| p.block != self.block || p.daa_score != self.daa)
        {
            return Err(INVALID);
        }
        let holder = evm_holder_v1(kaspa_consensus_core::evm::EVM_CHAIN_ID, &self.address);
        let mut positions = child.state.model_positions_of(&holder);
        positions.sort_by_key(|p| p.0);
        if positions.len() != self.positions.len() || positions.into_iter().zip(&self.positions).any(|((model, whole), row)| {
            model != row.model || whole != row.whole
                || child.state.moe3_legacy_market_migrated(model) != row.market_migrated
                || child.state.moe3_legacy_market_pending(model) != row.market_pending
        }) {
            return Err(INVALID);
        }
        let mut receipts = self.migrations.iter();
        for row in child.state.evm_settlements() {
            if row.account == self.address && row.action == PALW_EVM_ACTION_CLAIM_LEGACY_POSITION
                && !receipts.next().is_some_and(|claim| claim.valid() && claim.matches_settlement(&row))
            {
                return Err(INVALID);
            }
        }
        if receipts.next().is_some() {
            return Err(INVALID);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_locator_needs_canonical_acceptance_not_payload_visibility() {
        let h = Hash64::from_u64_word;
        let mut status = GetEvmTxInclusionStatusResponse {
            pending:true, included_in:vec![h(3).to_string()], ..Default::default()
        };
        assert_eq!(location(&status), Ok(None));
        status.receipt_index = 4;
        assert!(location(&status).is_err());
        status.accepted_in = Hash64::default().to_string();
        assert!(location(&status).is_err());
        status.accepted_in = h(7).to_string();
        status.pending = false;
        assert_eq!(location(&status), Ok(Some((h(7), 4))));
        status.last_skip_class = 1;
        assert!(location(&status).is_err());
    }

    fn event(owner: EvmAddress, row: Migration) -> RpcEvmLog {
        let call = send_action_claim_legacy_position_calldata(&row.model, &row.recipient);
        let mut data = vec![0; 64];
        data[31] = PALW_EVM_ACTION_CLAIM_LEGACY_POSITION as u8;
        data[63] = 64;
        data.extend_from_slice(&call[36..]);
        RpcEvmLog {
            address:MISAKA_MODEL_WRITER.to_string(),
            topics:vec![action_queued_topic().to_string(), format!("{:024}{}",0,owner)],
            data:faster_hex::hex_string(&data),
        }
    }

    #[test]
    fn selected_migrations_bind_receipt_and_absolute_log_order_across_unrelated_events() {
        let h = Hash64::from_u64_word;
        let address = EvmAddress::from_bytes([8;20]);
        let first = Migration {
            transaction:[1;32].into(), transaction_index:2, log_index:5, sequence:1,
            model:h(9), recipient:h(10), outcome:Outcome::Credited(12),
        };
        let second = Migration { log_index:7, sequence:2, recipient:h(11), outcome:Outcome::Refused(refusal::RELEASES_NOTHING), ..first };
        let mut detail = Detail {
            import_epoch:42, virtual_generation:3, view:VIEW.into(), genesis:h(5), selected:h(1), owner:h(3), address,
            block:h(2), daa:55, state_root:h(6), header_palw_root:h(7), header_evm_root:h(8), normal_active:true,
            freeze:None, positions:vec![], migrations:vec![first,second],
        };
        let mut receipt = GetEvmTransactionReceiptResponse {
            found:true, succeeded:true, accepting_block:h(2).to_string(), receipt_index:2,
            logs:vec![event(address,first), RpcEvmLog::default(), event(address,second)], ..Default::default()
        };
        let id = format!("0x{}",first.transaction);
        assert_eq!(detail.migration_receipts(&id,&receipt).unwrap(), vec![first,second]);
        detail.migrations[1].log_index = 6;
        assert!(detail.migration_receipts(&id,&receipt).is_err());
        detail.migrations[1] = second;
        receipt.logs.swap(0,2);
        assert!(detail.migration_receipts(&id,&receipt).is_err());
        receipt.logs.swap(0,2);
        receipt.receipt_index = 3;
        assert!(detail.migration_receipts(&id,&receipt).is_err());
        receipt.receipt_index = 2;
        receipt.accepting_block = h(4).to_string();
        assert!(detail.migration_receipts(&id,&receipt).is_err());
        receipt.accepting_block = h(2).to_string();
        detail.migrations.pop();
        assert!(detail.migration_receipts(&id,&receipt).is_err());
    }

    #[test]
    fn position_migration_requires_the_original_settlement_units_or_exact_refusal() {
        let h = Hash64::from_u64_word;
        let claim = Migration {
            transaction:[1;32].into(), transaction_index:2, log_index:5, sequence:1,
            model:h(9), recipient:h(10), outcome:Outcome::Credited(12),
        };
        let mut paid = PalwEvmSettlementV1 {
            seq:1, account:EvmAddress::from_bytes([4;20]), line_id:claim.model, action:PALW_EVM_ACTION_CLAIM_LEGACY_POSITION,
            escrow_sompi:0, outcome:PalwEvmSettlementOutcomeV1::Filled {
                units:12, gross_sompi:0, net_sompi:0, price_after_sompi:0,
            },
        };
        assert!(claim.matches_settlement(&paid));
        assert!(!(Migration { outcome:Outcome::Credited(13), ..claim }).matches_settlement(&paid));
        paid.outcome = PalwEvmSettlementOutcomeV1::Refused { reason:refusal::RELEASES_NOTHING };
        assert!(!claim.matches_settlement(&paid));
        let denied = Migration { outcome:Outcome::Refused(refusal::RELEASES_NOTHING), ..claim };
        assert!(denied.matches_settlement(&paid));
        paid.seq = 0;
        assert!(!denied.matches_settlement(&paid));
    }
}
