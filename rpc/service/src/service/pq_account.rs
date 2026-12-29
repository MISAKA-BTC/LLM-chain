//! Join selected PALW settlement rows to the writer's logs in block order.
//! An accepted EVM call alone cannot identify a credit, amount or recipient.
use crate::resident_observation::{check_point, import_epoch};
use kaspa_consensus_core::{
    Hash64, api::ConsensusApi, config::params::Params,
    evm::{EVM_CHAIN_ID, EvmAddress, EvmLogEntry, model_market::*},
    pq_accounts::{internal_address, wallet::{Authority, Freeze, Reader, action_queued_topic}},
};
use kaspa_rpc_core::pq_account::{Detail, MAX_BYTES, MAX_POSITIONS, Migration, Outcome, Position};
use std::io;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "inconsistent selected PQ account material")
}

fn migrations(
    block: Hash64, evm_number: u64, source: EvmAddress, settlements: &[PalwEvmSettlementV1], logs: &[EvmLogEntry],
) -> io::Result<Vec<Migration>> {
    let mut rows = Vec::new();
    let mut seq = 0;
    let topic = action_queued_topic();
    for (index, log) in logs.iter().enumerate() {
        if log.block_l1_hash != block || log.block_number != evm_number || log.log_index as usize != index
            || index > 0 && logs[index - 1].tx_index > log.tx_index
        {
            return Err(invalid());
        }
        if log.address != MISAKA_MODEL_WRITER || log.topics.first() != Some(&topic) {
            continue;
        }
        let settlement = settlements.get(seq).ok_or_else(invalid)?;
        let account = settlement.account;
        let data = &log.data;
        let mut owner_topic = [0u8; 32];
        owner_topic[12..].copy_from_slice(&account.as_bytes());
        // ABI(uint8,bytes), exact normalized 132-byte action, zero padding.
        let mut prefix = [0u8; 100];
        prefix[31] = u8::try_from(settlement.action).map_err(|_| invalid())?;
        prefix[63] = 64;
        prefix[95] = 132;
        prefix[96] = PALW_EVM_MARKET_ACTION_ENCODING_V1;
        prefix[99] = prefix[31];
        if log.topics.len() != 2 || log.topics[1].as_bytes() != owner_topic
            || settlement.seq as usize != seq || log.tx_hash.is_zero()
            || data.len() != 256 || data[..100] != prefix || &data[100..164] != settlement.line_id.as_byte_slice()
            || data[228..].iter().any(|byte| *byte != 0)
        {
            return Err(invalid());
        }
        seq += 1;
        if account != source || settlement.action != PALW_EVM_ACTION_CLAIM_LEGACY_POSITION {
            continue;
        }
        let recipient = Hash64::from_bytes(data[164..228].try_into().map_err(|_| invalid())?);
        if recipient == Hash64::default() || settlement.escrow_sompi != 0 {
            return Err(invalid());
        }
        let outcome = match settlement.outcome {
            PalwEvmSettlementOutcomeV1::Filled { units, gross_sompi: 0, net_sompi: 0, price_after_sompi: 0 }
                if units > 0 => Outcome::Credited(units),
            PalwEvmSettlementOutcomeV1::Refused { reason } if reason == refusal::RELEASES_NOTHING => Outcome::Refused(reason),
            _ => return Err(invalid()),
        };
        rows.push(Migration {
            transaction: log.tx_hash, transaction_index: log.tx_index, log_index: log.log_index, sequence: settlement.seq,
            model: settlement.line_id, recipient, outcome,
        });
    }
    if seq != settlements.len() || rows.len() > MAX_MARKET_ACTIONS_PER_EVM_BLOCK_PER_ACCOUNT {
        return Err(invalid());
    }
    Ok(rows)
}

pub(super) fn read(
    api: &dyn ConsensusApi, params: &Params, reader: Reader, view: String, tip: Hash64, owner: Hash64, block: Hash64,
) -> io::Result<(u64, String)> {
    let rules = reader.launch(params).ok_or_else(invalid)?;
    let epoch = import_epoch(api)?;
    let publication @ (generation, selected, _) = api.palw_order_publication_v1()?;
    if selected != tip {
        return Err(io::Error::other("selected account publication changed"));
    }
    let sink = || api.get_checked_sink_v1().map_err(|_| invalid());
    if sink()? != tip || [tip, owner, block].contains(&Hash64::default()) {
        return Err(invalid());
    }
    let header = api.get_header(block).map_err(|_| invalid())?;
    let daa = header.daa_score;
    if header.hash != block || kaspa_consensus_core::hashing::header::hash(&header) != block || daa < rules.activation_daa {
        return Err(invalid());
    }
    if view == kaspa_rpc_core::pq_account::credentials::VIEW {
        use kaspa_rpc_core::pq_account::credentials::{Credentials, Selected};
        let schedule = rules.falcon.ok_or_else(invalid)?;
        let mut result = None;
        api.palw_tb1_read_schedule_state(tip, block, &mut |state| {
            if result.is_some() || !state.last_point().is_some_and(|p| (p.block,p.daa_score)==(block,daa)) {
                return Err(invalid());
            }
            let registry = state.kernel_route().ok_or_else(invalid)?;
            let credentials = Credentials::read(registry, owner, schedule)?;
            result = Some(Selected {genesis:params.genesis.hash, owner, tip, block, root:state.state_root(), epoch,
                generation, daa, credentials});
            Ok(())
        })?;
        let data = serde_json::to_string(&result.ok_or_else(invalid)?).map_err(|_| invalid())?;
        check_point(tip, sink()?, epoch, import_epoch(api)?)?;
        if api.palw_order_publication_v1()? != publication {
            return Err(io::Error::new(io::ErrorKind::WouldBlock,"selected registration publication changed"));
        }
        return Ok((daa,data));
    }
    let mut result = None;
    api.palw_tb1_read_schedule_state(tip, block, &mut |state| {
        if result.is_some() || !state.last_point().is_some_and(|p| p.block == block && p.daa_score == daa) {
            return Err(invalid());
        }
        let registry = state.kernel_route().ok_or_else(invalid)?;
        let network = Hash64::from_bytes(registry.header.policy.network_domain);
        let address = EvmAddress::from_bytes(internal_address(network, owner));
        // Reject a truncated-address collision with another owner.
        Authority::read_for(registry, owner, rules.falcon)?;
        let positions = state.model_positions_of(&evm_holder_v1(EVM_CHAIN_ID, &address));
        if positions.len() > MAX_POSITIONS {
            return Err(io::Error::other("PQ position detail exceeds display capacity"));
        }
        let mut positions = positions.into_iter().map(|(model, whole)| Position {
            model, whole, market_migrated:state.moe3_legacy_market_migrated(model), market_pending:state.moe3_legacy_market_pending(model),
        }).collect::<Vec<_>>();
        positions.sort_by_key(|p| p.model);
        let settlements = state.evm_settlements();
        let detail = Detail {
            import_epoch:epoch, virtual_generation:generation,
            view:view.clone(), genesis:params.genesis.hash, selected:tip, owner, address, block, daa,
            state_root:state.state_root(), header_palw_root:header.palw_state_root, header_evm_root:header.evm_commitment_root,
            normal_active:registry.pq_normal_active(daa)?, freeze:Freeze::read(registry, &rules)?,
            positions, migrations:vec![],
        };
        result = Some((detail, settlements));
        Ok(())
    })?;
    let (mut detail, settlements) = result.ok_or_else(invalid)?;
    if settlements.iter().any(|s| s.account == detail.address && s.action == PALW_EVM_ACTION_CLAIM_LEGACY_POSITION) {
        let evm = api.get_evm_header_of(block).map_err(|_| invalid())?.ok_or_else(invalid)?;
        if evm.commitment_root() != header.evm_commitment_root || settlements.len() > MAX_MARKET_ACTIONS_PER_EVM_BLOCK {
            return Err(invalid());
        }
        let logs = api.get_evm_block_logs(block).map_err(|_| invalid())?;
        detail.migrations = migrations(block, evm.evm_number, detail.address, &settlements, &logs)?;
    }
    let data = serde_json::to_string(&detail).map_err(|_| invalid())?;
    if data.len() > MAX_BYTES {
        return Err(invalid());
    }
    check_point(tip, sink()?, epoch, import_epoch(api)?)?;
    if api.palw_order_publication_v1()? != publication {
        return Err(io::Error::other("selected account publication changed"));
    }
    Ok((daa, data))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_hashes::EvmH256;

    #[test]
    fn selected_position_migrations_follow_all_writer_logs_including_other_owners() {
        let h = Hash64::from_u64_word;
        let source = EvmAddress::from_bytes([2; 20]);
        let mut settlements = vec![];
        let mut logs = vec![];
        for (seq, account, recipient) in [(0, EvmAddress::from_bytes([8; 20]), h(4)), (1, source, h(5)), (2, source, h(6))] {
            let outcome = if seq == 2 {
                PalwEvmSettlementOutcomeV1::Refused { reason:refusal::RELEASES_NOTHING }
            } else {
                PalwEvmSettlementOutcomeV1::Filled { units:10_000, gross_sompi:0, net_sompi:0, price_after_sompi:0 }
            };
            settlements.push(PalwEvmSettlementV1 {
                seq, account, line_id:h(3), action:PALW_EVM_ACTION_CLAIM_LEGACY_POSITION, escrow_sompi:0, outcome,
            });
            let mut sender = [0; 32];
            sender[12..].copy_from_slice(&account.as_bytes());
            let call = send_action_claim_legacy_position_calldata(&h(3), &recipient);
            let mut data = vec![0; 64];
            data[31] = PALW_EVM_ACTION_CLAIM_LEGACY_POSITION as u8;
            data[63] = 64;
            data.extend_from_slice(&call[36..]);
            logs.push(EvmLogEntry {
                address:MISAKA_MODEL_WRITER, topics:vec![action_queued_topic(), EvmH256::from_bytes(sender)],
                data, block_number:7, block_l1_hash:h(1), tx_hash:EvmH256::from_bytes([seq as u8 + 1; 32]),
                tx_index:seq + 2, log_index:seq,
            });
        }
        let rows = migrations(h(1), 7, source, &settlements, &logs).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].recipient, h(5));
        assert_eq!(rows[0].sequence, 1);
        assert_eq!(rows[0].display()["creditedAtoms"], "1000000000000");
        assert_eq!(rows[1].recipient, h(6));
        assert!(rows[1].display()["creditedAtoms"].is_null());
        assert!(rows[1].display()["creditedRecipient"].is_null());
        assert!(migrations(h(9), 7, source, &settlements, &logs).is_err());
        assert!(migrations(h(1), 7, source, &settlements, &logs[..2]).is_err());
        settlements[1].seq = 0;
        assert!(migrations(h(1), 7, source, &settlements, &logs).is_err());
        settlements[1].seq = 1;
        logs[1].data[100] ^= 1;
        assert!(migrations(h(1), 7, source, &settlements, &logs).is_err());
    }
}
