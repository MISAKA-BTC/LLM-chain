//! Read-only planning for one earned C payment. Rebuild after a change of
//! selected parent, archive import or competing spend. No signing authority.
use super::*;
use kaspa_consensus_core::{
    block::Block,
    config::params::Params,
    constants::TX_VERSION,
    hashing::tx::hash,
    header::{GC2_HEADER_VERSION, Header},
    mldsa87_primitives::{p2pkh_mldsa87_payload, p2pkh_mldsa87_spk},
    palw_positive_source_read_v2::PositiveSourcePaymentV2,
    palw_tb1::verify_accepted_body,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionInput, TransactionOutpoint, TransactionOutput, UtxoEntry},
};
use kaspa_rpc_core::{
    RpcDataVerbosityLevel,
    market_action::{ActionCheckpoint, sources::read_verified_source_slot},
    market_position::PositionPublication,
};
use std::sync::Arc;

fn held() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, "selected first response, funding or acceptance unavailable or changed")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaymentCandidate {
    pub carrier: Hash64,
    /// Some only when the GC2 ordered acceptance was reopened. Other
    /// observations are limited to the operator's own node.
    pub ordered_carrier_index: Option<u32>,
    pub debit: TransactionOutpoint,
    pub input_amount: u64,
    pub recipient: Hash64,
    pub amount: u64,
    pub continuation: u64,
    pub payload: Vec<u8>,
}

impl PaymentCandidate {
    /// Supply the actual creating transaction of the *current* C output
    /// (possibly a continuation). A separate ordinary coin funds fees.
    /// Signature checks, live inputs, any required R2 and admission remain
    /// the responsibility of the original native spend path.
    pub fn unsigned(
        &self,
        current: &Transaction,
        fee_input: TransactionOutpoint,
        coin: &UtxoEntry,
        fee: u64,
    ) -> io::Result<Transaction> {
        let locked = current.outputs.get(self.debit.index as usize).ok_or_else(held)?;
        if !current.id_is_current()
            || current.id() != self.debit.transaction_id
            || current.is_coinbase()
            || locked.value != self.input_amount
            || self.amount == 0
            || self.continuation == 0
            || self.amount.checked_add(self.continuation) != Some(locked.value)
            || p2pkh_mldsa87_payload(&locked.script_public_key).is_none()
            || self.debit == fee_input
            || fee == 0
            || fee > coin.amount
            || coin.amount.checked_add(locked.value).is_none()
            || p2pkh_mldsa87_payload(&coin.script_public_key).is_none()
        {
            return Err(held());
        }
        let inputs = vec![TransactionInput::new(self.debit, vec![], 0, 1), TransactionInput::new(fee_input, vec![], 0, 1)];
        let mut outputs = vec![
            TransactionOutput::new(self.amount, p2pkh_mldsa87_spk(&self.recipient.as_bytes())),
            TransactionOutput::new(self.continuation, locked.script_public_key.clone()),
        ];
        if fee < coin.amount {
            outputs.push(TransactionOutput::new(coin.amount - fee, coin.script_public_key.clone()));
        }
        Ok(Transaction::new(TX_VERSION, inputs, outputs, 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, self.payload.clone()))
    }
}

// A transport position, never a generated service receipt.
struct Position {
    accepting_block: Hash64,
    transaction: Hash64,
    accepted_daa: u64,
    accepted_blue_score: u64,
    tx_ordinal: u32,
}

impl Position {
    fn source(r: Receipt) -> io::Result<Self> {
        if r.event_ordinal != 0 || r.digest != r.transaction {
            return Err(held());
        }
        Ok(Self {
            accepting_block: r.accepting_block,
            transaction: r.transaction,
            accepted_daa: r.accepted_daa,
            accepted_blue_score: r.accepted_blue_score,
            tx_ordinal: r.tx_ordinal,
        })
    }
}

// Compare just the first selected edge. Later pages may have grown by
// the second RPC. The chained ID root alone does not commit to order.
async fn locate(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    parent_tip: Hash64,
    selected: &Selected,
    r: &Position,
) -> io::Result<(Hash64, Hash64, Option<u32>)> {
    let raw = client.get_block(r.accepting_block, false).await.map_err(|_| held())?;
    let h = Header::try_from(&raw.header).map_err(|_| held())?;
    let info = raw.verbose_data.as_ref().ok_or_else(held)?;
    if !info.is_chain_block
        || info.hash != r.accepting_block
        || raw.header.hash != info.hash
        || h.hash != info.hash
        || h.daa_score != r.accepted_daa
        || h.blue_score != r.accepted_blue_score
        || r.tx_ordinal == 0
    {
        return Err(held());
    }
    let parent = info.selected_parent_hash;
    let mut ids = client.get_virtual_chain_from_block(parent, true, Some(0)).await.map_err(|_| held())?;
    if ids.accepted_transaction_ids.len() != ids.added_chain_block_hashes.len()
        || !ids.removed_chain_block_hashes.is_empty()
        || ids.added_chain_block_hashes.first() != Some(&r.accepting_block)
        || ids.accepted_transaction_ids.first().and_then(|g| g.accepted_transaction_ids.get(r.tx_ordinal as usize))
            != Some(&r.transaction)
    {
        return Err(held());
    }
    ids.added_chain_block_hashes.truncate(1);
    ids.accepted_transaction_ids.truncate(1);
    let mut details =
        client.get_virtual_chain_from_block_v2(parent, Some(RpcDataVerbosityLevel::Low), Some(0)).await.map_err(|_| held())?;
    if details.added_chain_block_hashes.len() != details.chain_block_accepted_transactions.len()
        || !details.removed_chain_block_hashes.is_empty()
    {
        return Err(held());
    }
    Arc::make_mut(&mut details.added_chain_block_hashes).truncate(1);
    Arc::make_mut(&mut details.chain_block_accepted_transactions).truncate(1);
    let signed = details
        .chain_block_accepted_transactions
        .first()
        .and_then(|g| g.accepted_transactions.get(r.tx_ordinal as usize))
        .and_then(|tx| tx.verbose_data.as_ref()?.hash)
        .ok_or_else(held)?;
    let (accepting, carrier) = ActionCheckpoint::verify_history_page(client, parent, &ids, &details, Some((r.transaction, signed)))
        .await
        .map_err(|_| held())?
        .ok_or_else(held)?;
    if accepting != r.accepting_block {
        return Err(held());
    }
    // GC2 can include a direct EXEC suffix outside the raw mergeset. Its
    // committed effective order, never a raw merge-list hint, decides this.
    if h.version == GC2_HEADER_VERSION || params.isolated_gc2_profile_at(h.daa_score).is_some() {
        let view = PositionPublication::read(client, params.net, params.genesis.hash, parent_tip).await.map_err(|_| held())?;
        if view.import_epoch() != Some(selected.import_epoch) || view.virtual_generation() != Some(selected.generation) {
            return Err(held());
        }
        let (source, index) =
            read_verified_source_slot(client, &view, params, &h, &details, r.tx_ordinal, r.transaction).await.map_err(|_| held())?;
        if source != carrier {
            return Err(held());
        }
        return Ok((carrier, signed, Some(index)));
    }
    if carrier != parent && !info.merge_set_blues_hashes.contains(&carrier) && !info.merge_set_reds_hashes.contains(&carrier) {
        return Err(held());
    }
    Ok((carrier, signed, None))
}

async fn accepted_carrier<T>(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    report: &Observation,
    s: &Selected,
    r: &Position,
    inspect: impl FnOnce(Hash64, &Transaction) -> io::Result<T>,
) -> io::Result<(Hash64, Option<u32>, T)> {
    let (carrier, signed, ordered_carrier_index) = locate(client, params, report.query.selected_parent, s, r).await?;
    {
        let raw = client.get_block(carrier, true).await.map_err(|_| held())?;
        if raw.header.hash != carrier {
            return Err(held());
        }
        let block = Block::try_from(raw).map_err(|_| held())?;
        verify_accepted_body(&block, carrier).map_err(|_| held())?;
        let mut matches = block.transactions.iter().enumerate().filter(|(_, tx)| tx.id() == r.transaction);
        let (index, tx) = matches.next().ok_or_else(held)?;
        if matches.next().is_some()
            || !tx.id_is_current()
            || tx.is_coinbase()
            || tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
            || hash(tx) != signed
            || ordered_carrier_index.is_some_and(|n| n as usize != index)
        {
            return Err(held());
        }
        Ok((carrier, ordered_carrier_index, inspect(carrier, tx)?))
    }
}

/// Return no candidate for a reservation or a previously settled unit.
/// Missing/pruned evidence and selection changes are explicit holds.
/// Without GC2, cross-checked own-node observations are the only source
/// of ordinal information. The sorted ID root establishes membership only.
pub async fn selected_source_candidate(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    report: &Observation,
) -> io::Result<Option<PaymentCandidate>> {
    let Ok(s) = report.status else { return Ok(None) };
    let Charge::Unpaid { duty, response: r } = s.charge else { return Ok(None) };
    let b = s.basis.ok_or_else(held)?;
    let amount = s.accounting()?.unit;
    let debit = s.current.ok_or_else(held)?;
    let continuation = b.current_locked.checked_sub(amount).filter(|&v| v != 0).ok_or_else(held)?;
    if amount == 0 || amount > s.unpaid || amount > s.fee_remaining {
        return Err(held());
    }
    if params.genesis.hash != report.genesis {
        return Err(held());
    }
    // The receipt identifies its actual signed op3. A different request
    // covering the same unit can observe this debt but cannot replace it.
    let duty_position = Position::source(duty)?;
    let (_, _, original) = accepted_carrier(client, params, report, &s, &duty_position, |_, tx| {
        PositiveSourcePaymentV2::source_duty_for_unit_v2(s.case, tx, report.query.unit, b.catalog.units).ok_or_else(held)
    })
    .await?;
    let position = Position::source(r)?;
    let (carrier, ordered_carrier_index, payload) = accepted_carrier(client, params, report, &s, &position, |carrier, tx| {
        if PositiveSourcePaymentV2::source_response_duty_v2(s.case, tx) != Some(original) {
            return Err(held());
        }
        PositiveSourcePaymentV2::source_payment_payload_v2(
            s.assignment,
            s.case,
            tx,
            (carrier, r.accepting_block),
            (r.accepted_daa, r.accepted_blue_score, r.tx_ordinal),
            b.unit_opening_bytes,
        )
        .ok_or_else(held)
    })
    .await?;
    if selected_source_accounting(client, report.genesis, report.query).await? != *report {
        return Err(held());
    }
    Ok(Some(PaymentCandidate {
        carrier,
        ordered_carrier_index,
        debit,
        input_amount: b.current_locked,
        recipient: s.recipient,
        amount,
        continuation,
        payload,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_candidate_fixes_the_live_continuation_and_uses_only_external_fee_change() {
        let h = Hash64::from_u64_word;
        let owner = p2pkh_mldsa87_spk(&h(1).as_bytes());
        let fee_coin = UtxoEntry::new(15, p2pkh_mldsa87_spk(&h(2).as_bytes()), 10, false);
        let output = |amount| TransactionOutput::new(amount, owner.clone());
        let current = Transaction::new(TX_VERSION, vec![], vec![output(10), output(100)], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![2]);
        let mut c = PaymentCandidate {
            carrier: h(3),
            ordered_carrier_index: None,
            debit: TransactionOutpoint::new(current.id(), 1),
            input_amount: 100,
            recipient: h(4),
            amount: 12,
            continuation: 88,
            payload: vec![1, 0, 176],
        };
        let external = TransactionOutpoint::new(h(5), 0);
        let tx = c.unsigned(&current, external, &fee_coin, 3).unwrap();
        assert_eq!(tx.inputs[0].previous_outpoint, c.debit);
        assert_eq!(tx.inputs[1].previous_outpoint, external);
        assert_eq!(
            tx.outputs,
            vec![
                TransactionOutput::new(12, p2pkh_mldsa87_spk(&h(4).as_bytes())),
                output(88),
                TransactionOutput::new(12, fee_coin.script_public_key.clone())
            ]
        );
        assert_eq!(tx.payload, c.payload);
        assert!(tx.inputs.iter().all(|i| i.signature_script.is_empty()));
        assert!(c.unsigned(&current, c.debit, &fee_coin, 3).is_err());
        assert!(c.unsigned(&current, external, &fee_coin, 16).is_err());
        c.debit.index = 0;
        assert!(c.unsigned(&current, external, &fee_coin, 3).is_err());
        c.debit = TransactionOutpoint::new(h(9), 1);
        assert!(c.unsigned(&current, external, &fee_coin, 3).is_err());
    }
}

mod relay;
pub use relay::{
    CaseRelayArchive, CaseRelayPlan, CaseRelayRegistration, CaseRelayWindow, FUNDING_RELAY_REGISTER_CONTEXT_V2,
    check_selected_case_payment,
};
