//! Read-only planning for one earned C payment. Rebuild after a change of
//! selected parent, archive import or competing spend. No signing authority.
mod overlap;
mod payments;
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
    market_action::{ActionCheckpoint, sources::read_verified_source_scope},
    market_position::PositionPublication,
};
pub use payments::{CasePaymentLine, selected_source_batch};
use std::sync::Arc;

fn held() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, "selected first response, funding or acceptance unavailable or changed")
}

#[derive(Debug)]
struct HistoryUnavailable;

impl std::fmt::Display for HistoryUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("selected source history could not be obtained")
    }
}
impl std::error::Error for HistoryUnavailable {}

fn missing_history() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, HistoryUnavailable)
}

/// A verified history read was unavailable, including incomplete Full
/// inputs or a checkpoint the node could not supply in verifiable form.
/// Retry observation only. This never establishes nonpayment.
pub fn source_history_unavailable(error: &io::Error) -> bool {
    error.get_ref().is_some_and(|cause| cause.is::<HistoryUnavailable>())
}

// Keep the typed read failure across account-specific diagnostics.
// A conflicting row, signature or selected position must stay unconfirmed,
// even when the account reader represents that condition as WouldBlock.
fn history_context(error: io::Error, unconfirmed: fn() -> io::Error) -> io::Error {
    if source_history_unavailable(&error) { error } else { unconfirmed() }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaymentCandidate {
    /// Empty for the legacy one-unit candidate. A batch retains the
    /// complete ordered list, including the first selected unit.
    lines: Vec<CasePaymentLine>,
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
        {
            return Err(held());
        }
        let mut tx = unsigned_partial(
            (self.debit, locked.value, &locked.script_public_key),
            (self.recipient, self.amount, self.continuation),
            &self.payload,
            (fee_input, coin, fee),
        )?;
        self.expand_payments(&mut tx)?;
        Ok(tx)
    }
}

// The r1 C delivery and unused A return have the same output order.
// Do not infer a payment decision from this unsigned construction.
fn unsigned_partial(
    (debit, locked_amount, script): (TransactionOutpoint, u64, &kaspa_consensus_core::tx::ScriptPublicKey),
    (recipient, amount, continuation): (Hash64, u64, u64),
    payload: &[u8],
    (fee_input, coin, fee): (TransactionOutpoint, &UtxoEntry, u64),
) -> io::Result<Transaction> {
    if amount == 0
        || continuation == 0
        || amount.checked_add(continuation) != Some(locked_amount)
        || p2pkh_mldsa87_payload(script).is_none()
        || debit == fee_input
        || fee == 0
        || fee > coin.amount
        || coin.amount.checked_add(locked_amount).is_none()
        || p2pkh_mldsa87_payload(&coin.script_public_key).is_none()
    {
        return Err(held());
    }
    let inputs = vec![TransactionInput::new(debit, vec![], 0, 1), TransactionInput::new(fee_input, vec![], 0, 1)];
    let mut outputs = vec![
        TransactionOutput::new(amount, p2pkh_mldsa87_spk(&recipient.as_bytes())),
        TransactionOutput::new(continuation, script.clone()),
    ];
    if fee < coin.amount {
        outputs.push(TransactionOutput::new(coin.amount - fee, coin.script_public_key.clone()));
    }
    Ok(Transaction::new(TX_VERSION, inputs, outputs, 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload.to_vec()))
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

// Wallet-built payments pin one or two inputs. Earlier native op12
// transactions can use several ordinary sponsors, within the network cap.
#[derive(Clone, Copy)]
enum InputScope {
    Exact(usize),
    HistoricalCase(u64),
}

impl InputScope {
    fn allows(self, count: usize, cap: usize) -> bool {
        match self {
            Self::Exact(n) => (1..=2).contains(&n) && n == count,
            Self::HistoricalCase(_) => (1..=cap).contains(&count),
        }
    }
}

// A High projection can carry a coin without its creation DAA. Detect
// all four missing Full fields before checking same-acceptance outputs,
// so an omitted field is not reported as a conflicting amount or owner.
fn require_history_coins(row: &kaspa_rpc_core::RpcOptionalTransaction) -> io::Result<()> {
    for input in &row.inputs {
        let coin = input.verbose_data.as_ref().and_then(|data| data.utxo_entry.as_ref()).ok_or_else(missing_history)?;
        if coin.block_daa_score.is_none() || coin.amount.is_none() || coin.is_coinbase.is_none() || coin.script_public_key.is_none() {
            return Err(missing_history());
        }
    }
    Ok(())
}

// Compare just the first selected edge. Later pages may have grown by
// the second RPC. The chained ID root alone does not commit to order.
async fn locate(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    (parent_tip, import_epoch, generation): (Hash64, u64, u64),
    r: &Position,
    populated: Option<InputScope>,
) -> io::Result<(Hash64, Hash64, Option<u32>, Option<overlap::sources::Full>)> {
    let raw = client.get_block(r.accepting_block, false).await.map_err(|_| missing_history())?;
    let h = Header::try_from(&raw.header).map_err(|_| held())?;
    let info = raw.verbose_data.as_ref().ok_or_else(missing_history)?;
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
    let mut ids = client.get_virtual_chain_from_block(parent, true, Some(0)).await.map_err(|_| missing_history())?;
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
    let verbosity = if populated.is_some() { RpcDataVerbosityLevel::Full } else { RpcDataVerbosityLevel::Low };
    let mut details = client.get_virtual_chain_from_block_v2(parent, Some(verbosity), Some(0)).await.map_err(|_| missing_history())?;
    if details.added_chain_block_hashes.len() != details.chain_block_accepted_transactions.len()
        || !details.removed_chain_block_hashes.is_empty()
    {
        return Err(held());
    }
    Arc::make_mut(&mut details.added_chain_block_hashes).truncate(1);
    Arc::make_mut(&mut details.chain_block_accepted_transactions).truncate(1);
    let accepted = details
        .chain_block_accepted_transactions
        .first()
        .and_then(|g| g.accepted_transactions.get(r.tx_ordinal as usize))
        .ok_or_else(held)?;
    let signed = accepted.verbose_data.as_ref().and_then(|v| v.hash).ok_or_else(missing_history)?;
    if let Some(scope) = populated {
        if accepted.inputs.is_empty() {
            return Err(missing_history());
        }
        if !scope.allows(accepted.inputs.len(), params.max_tx_inputs) {
            return Err(held());
        }
        accepted.mass.ok_or_else(missing_history)?;
        require_history_coins(accepted)?;
    }
    // Bound the Full row retained for input reconstruction. The raw
    // block below must still match all signed fields.
    if let Some(InputScope::HistoricalCase(max_body)) = populated {
        let body = accepted.payload.as_deref().and_then(|p| p.strip_prefix(&[1, 0, 176])).ok_or_else(held)?;
        if body.len() as u64 > max_body
            || accepted.outputs.len() > params.max_tx_outputs
            || accepted
                .outputs
                .iter()
                .any(|o| o.script_public_key.as_ref().is_none_or(|pk| pk.script().len() > params.max_script_public_key_len))
            || accepted.inputs.iter().any(|i| {
                i.signature_script.as_ref().is_none_or(|v| v.len() > params.max_signature_script_len)
                    || i.verbose_data
                        .as_ref()
                        .and_then(|v| v.utxo_entry.as_ref())
                        .and_then(|e| e.script_public_key.as_ref())
                        .is_none_or(|pk| pk.script().len() > params.max_script_public_key_len)
            })
        {
            return Err(held());
        }
    }
    let (accepting, carrier) = ActionCheckpoint::verify_history_page(client, parent, &ids, &details, Some((r.transaction, signed)))
        .await
        .map_err(|_| held())?
        .ok_or_else(held)?;
    if accepting != r.accepting_block {
        return Err(held());
    }
    // GC2 can include a direct EXEC suffix outside the raw mergeset. Its
    // committed effective order, never a raw merge-list hint, decides this.
    let (ordered, scope) = if h.version == GC2_HEADER_VERSION || params.isolated_gc2_profile_at(h.daa_score).is_some() {
        let view = PositionPublication::read(client, params.net, params.genesis.hash, parent_tip).await.map_err(|_| held())?;
        if view.import_epoch() != Some(import_epoch) || view.virtual_generation() != Some(generation) {
            return Err(held());
        }
        let ((source, index), blocks, locations) =
            read_verified_source_scope(client, &view, params, &h, &details, r.tx_ordinal, r.transaction).await.map_err(|_| held())?;
        if source != carrier {
            return Err(held());
        }
        (Some(index), populated.map(|_| overlap::sources::Scope::ordered(blocks, locations)))
    } else {
        if carrier != parent && !info.merge_set_blues_hashes.contains(&carrier) && !info.merge_set_reds_hashes.contains(&carrier) {
            return Err(held());
        }
        let scope = if populated.is_some() {
            let rows = &details.chain_block_accepted_transactions.first().ok_or_else(missing_history)?.accepted_transactions;
            Some(overlap::sources::Scope::legacy(
                params,
                parent,
                r.accepting_block,
                &info.merge_set_blues_hashes,
                &info.merge_set_reds_hashes,
                rows,
            )?)
        } else {
            None
        };
        (None, scope)
    };
    drop(raw);
    let row = if let Some(scope) = scope {
        // Both pages and the ordered GC2 membership walk have finished.
        // Reuse their already bounded Full image without cloning a page.
        let page = Arc::try_unwrap(details.chain_block_accepted_transactions).map_err(|_| held())?.pop().ok_or_else(held)?;
        let (payment, created) = overlap::payment(params, r, page.accepted_transactions)?;
        drop(ids);
        if !created.points.is_empty() {
            Box::pin(relay::check_same_block_sponsors(client, params, r, &created)).await?;
        }
        Some(Box::pin(scope.siblings(client, carrier, payment, created.origins)).await?)
    } else {
        None
    };
    Ok((carrier, signed, ordered, row))
}

// Full history supplies the inputs at acceptance, never the virtual
// unspent set. Require every attribute and the literal signed body.
fn populated_entries(row: kaspa_rpc_core::RpcOptionalTransaction, tx: &Transaction) -> io::Result<Vec<UtxoEntry>> {
    // The reader checks the applicable count bound before cloning the
    // Full row. Require the same input order and signed body from the block.
    if row.inputs.len() != tx.inputs.len() || row.inputs.is_empty() || row.mass != Some(tx.mass()) {
        return Err(held());
    }
    let entries = row
        .inputs
        .iter()
        .map(|input| {
            let entry = input.verbose_data.as_ref().and_then(|data| data.utxo_entry.as_ref()).ok_or_else(missing_history)?;
            UtxoEntry::try_from(entry.clone()).map_err(|_| held())
        })
        .collect::<io::Result<Vec<_>>>()?;
    if &Transaction::try_from(row).map_err(|_| held())? != tx {
        return Err(held());
    }
    Ok(entries)
}

async fn accepted_carrier<T>(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    report: &Observation,
    s: &Selected,
    r: &Position,
    inspect: impl FnOnce(Hash64, &Transaction) -> io::Result<T>,
) -> io::Result<(Hash64, Option<u32>, T)> {
    accepted_at(client, params, (report.query.selected_parent, s.import_epoch, s.generation), r, inspect).await
}

async fn accepted_at<T>(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    pin: (Hash64, u64, u64),
    r: &Position,
    inspect: impl FnOnce(Hash64, &Transaction) -> io::Result<T>,
) -> io::Result<(Hash64, Option<u32>, T)> {
    accepted_with_inputs(client, params, pin, r, None, |carrier, tx, _| inspect(carrier, tx)).await
}

async fn accepted_with_inputs<T>(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    pin: (Hash64, u64, u64),
    r: &Position,
    count: Option<usize>,
    inspect: impl FnOnce(Hash64, &Transaction, Vec<UtxoEntry>) -> io::Result<T>,
) -> io::Result<(Hash64, Option<u32>, T)> {
    accepted_with_scope(client, params, pin, r, count.map(InputScope::Exact), inspect).await
}

async fn accepted_with_scope<T>(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    pin: (Hash64, u64, u64),
    r: &Position,
    scope: Option<InputScope>,
    inspect: impl FnOnce(Hash64, &Transaction, Vec<UtxoEntry>) -> io::Result<T>,
) -> io::Result<(Hash64, Option<u32>, T)> {
    let (carrier, signed, ordered_carrier_index, full) = locate(client, params, pin, r, scope).await?;
    {
        let block = Box::pin(overlap::sources::load(client, carrier)).await?;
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
        let inputs =
            if let Some(full) = full { populated_entries(full.finish(carrier, &block.transactions, index)?, tx)? } else { Vec::new() };
        Ok((carrier, ordered_carrier_index, inspect(carrier, tx, inputs)?))
    }
}

struct Delivery {
    duty_carrier: Hash64,
    scope: SourceScopeV2,
    carrier: Hash64,
    ordered_carrier_index: Option<u32>,
    payload: Vec<u8>,
}

fn receipts(charge: Charge) -> io::Result<(Receipt, Receipt)> {
    match charge {
        Charge::Unpaid { duty, response } | Charge::Paid { duty, response, .. } => Ok((duty, response)),
        Charge::Reserved => Err(held()),
    }
}

async fn selected_delivery(client: &(impl RpcApi + ?Sized), params: &Params, report: &Observation) -> io::Result<Delivery> {
    if params.genesis.hash != report.genesis {
        return Err(held());
    }
    let s = report.status.as_ref().map_err(|_| held())?;
    let (duty, r) = receipts(s.charge)?;
    let b = s.basis.as_ref().ok_or_else(held)?;
    // The receipt identifies its actual signed op3. A different request
    // covering the same unit can observe this debt but cannot replace it.
    let duty_position = Position::source(duty)?;
    let (duty_carrier, _, (original, scope)) = accepted_carrier(client, params, report, s, &duty_position, |_, tx| {
        PositiveSourcePaymentV2::source_scope_for_unit_v2(s.case, tx, report.query.unit, b.catalog.units).ok_or_else(held)
    })
    .await?;
    let position = Position::source(r)?;
    let (carrier, ordered_carrier_index, payload) = accepted_carrier(client, params, report, s, &position, |carrier, tx| {
        if !PositiveSourcePaymentV2::source_delivery_matches_unit_v2(
            &original,
            tx,
            report.query.unit,
            b.catalog.units,
            b.unit_opening_bytes,
            params.palw_prompt_ids_form_v1(),
        ) {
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
    Ok(Delivery { duty_carrier, scope, carrier, ordered_carrier_index, payload })
}

/// Resolve the local unit's kind and source from the duty actually cited by
/// the first response, including when the unit has since been paid. This
/// requires the accounting view and the original carriers. It does not
/// establish the debit or authorize payment. Recheck on selection changes.
pub async fn selected_source_scope(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    report: &Observation,
) -> io::Result<SourceScopeV2> {
    let s = report.status.as_ref().map_err(|_| held())?;
    s.accounting()?;
    Ok(selected_delivery(client, params, report).await?.scope)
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
    Ok(selected_scoped_source_candidate(client, params, report).await?.map(|(candidate, _)| candidate))
}

/// Resolve both values in a single pass over the same accepted op3/op4.
/// The unit ordinal is local to the returned scope.
pub async fn selected_scoped_source_candidate(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    report: &Observation,
) -> io::Result<Option<(PaymentCandidate, SourceScopeV2)>> {
    let Ok(s) = report.status.as_ref() else { return Ok(None) };
    let Charge::Unpaid { .. } = s.charge else { return Ok(None) };
    let b = s.basis.as_ref().ok_or_else(held)?;
    let amount = s.accounting()?.unit;
    let debit = s.current.ok_or_else(held)?;
    let continuation = b.current_locked.checked_sub(amount).filter(|&v| v != 0).ok_or_else(held)?;
    if amount == 0 || amount > s.unpaid || amount > s.fee_remaining {
        return Err(held());
    }
    let Delivery { scope, carrier, ordered_carrier_index, payload, .. } = selected_delivery(client, params, report).await?;
    let candidate = PaymentCandidate {
        lines: Vec::new(),
        carrier,
        ordered_carrier_index,
        debit,
        input_amount: b.current_locked,
        recipient: s.recipient,
        amount,
        continuation,
        payload,
    };
    Ok(Some((candidate, scope)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_scope_preserves_the_first_delivery_after_the_debit_and_excludes_reservations() {
        let h = Hash64::from_u64_word;
        let receipt = |i| Receipt {
            digest: h(i),
            accepting_block: h(5),
            transaction: h(i),
            accepted_daa: 9,
            accepted_blue_score: 11,
            tx_ordinal: i as u32,
            event_ordinal: 0,
        };
        let (duty, response) = (receipt(1), receipt(2));
        let paid = Charge::Paid {
            duty,
            response,
            settlement: receipt(3),
            debit: TransactionOutpoint::new(h(4), 0),
            output: TransactionOutpoint::new(h(3), 0),
        };
        assert_eq!(receipts(paid).unwrap(), (duty, response));
        assert_eq!(receipts(Charge::Unpaid { duty, response }).unwrap(), (duty, response));
        assert!(receipts(Charge::Reserved).is_err());
    }

    #[test]
    fn source_scope_separates_equal_ordinals_and_matches_the_literal_response_request() {
        use kaspa_consensus_core::palw_positive_court_v2::coordinator::native_body::{
            PositiveNativeBodyV2, PositiveNativeOperationV2,
        };
        use misaka_palw_positive_contract::{
            identity::{CaseId, Digest, PrincipalId, SIGNATURE_BYTES},
            messages::{SourceKind, SourceRequest},
        };
        let h = Hash64::from_u64_word;
        use kaspa_consensus_core::palw_prompt_ids_v1::{
            PALW_PROMPT_IDS_TILE_LEN as TILE, PalwPromptIdsFormV1, prompt_ids_opening_v1, prompt_token_ids_root_v1,
        };
        let ids: Vec<_> = (0..4 * TILE).collect();
        let root = prompt_token_ids_root_v1(&ids).unwrap();
        let case = CaseId(Digest(h(1).as_bytes()));
        let request = SourceRequest {
            version: 2,
            revision: 1,
            case,
            contract: Digest(h(2).as_bytes()),
            source: Digest(root.as_bytes()),
            kind: SourceKind::Input,
            first: 1,
            end: 4,
        };
        // Literal carrier framing only. The fixture supplies no authority.
        let tx = |operation| {
            let mut raw = vec![1, 0, 176];
            borsh::to_writer(&mut raw, &PositiveNativeBodyV2 { version: 2, revision: 1, operation }).unwrap();
            Transaction::new(TX_VERSION, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, raw)
        };
        let read = |request| {
            let duty = tx(PositiveNativeOperationV2::SourceRequest {
                request,
                requester: PrincipalId(Digest(h(4).as_bytes())),
                signature: [1; SIGNATURE_BYTES],
            });
            PositiveSourcePaymentV2::source_scope_for_unit_v2(h(1), &duty, 2, 8).unwrap()
        };
        let opening = |n| borsh::to_vec(&prompt_ids_opening_v1(&ids, n * TILE).unwrap()).unwrap();
        let raw = opening(2);
        let len = raw.len() as u64;
        let response = |response| tx(PositiveNativeOperationV2::SourceResponse { case, request: request.id(), response });
        let valid = |duty, bytes| {
            PositiveSourcePaymentV2::source_delivery_matches_unit_v2(&duty, &response(bytes), 2, 8, len, PalwPromptIdsFormV1::MerkleV1)
        };
        let (original, scope) = read(request);
        assert_eq!(scope.kind, SourceScopeKindV2::Input);
        assert_eq!(scope.source, root);
        assert!(valid(original, raw.clone()));
        assert_eq!(opening(1).len(), raw.len());
        assert!(!valid(original, opening(1)));
        let mut changed = raw.clone();
        *changed.last_mut().unwrap() ^= 1;
        assert!(!valid(original, changed));
        let (overlap, same) = read(SourceRequest { first: 2, ..request });
        assert_eq!(scope, same);
        assert!(!valid(overlap, raw.clone()));
        let (other, inventory) = read(SourceRequest { kind: SourceKind::ArtifactInventory, ..request });
        assert_eq!(inventory.kind, SourceScopeKindV2::ArtifactInventory);
        assert_ne!(scope, inventory);
        assert!(!valid(other, raw.clone()));
        let (different, other_source) = read(SourceRequest { source: Digest(h(5).as_bytes()), ..request });
        assert_ne!(scope, other_source);
        assert!(!valid(different, raw));
    }

    #[test]
    fn source_candidate_fixes_the_live_continuation_and_uses_only_external_fee_change() {
        let h = Hash64::from_u64_word;
        let owner = p2pkh_mldsa87_spk(&h(1).as_bytes());
        let fee_coin = UtxoEntry::new(15, p2pkh_mldsa87_spk(&h(2).as_bytes()), 10, false);
        let output = |amount| TransactionOutput::new(amount, owner.clone());
        let current = Transaction::new(TX_VERSION, vec![], vec![output(10), output(100)], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![2]);
        let mut c = PaymentCandidate {
            lines: Vec::new(),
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
    AssignmentJoinFull, AssignmentJoinObservation, AssignmentRefundDraft, AssignmentRefundFees, AssignmentRefundReceipt,
    AssignmentRefundSpend, AssignmentRegistrationPlan, CasePaymentFees, CaseRelayArchive, CaseRelayPlan, CaseRelayRegistration,
    CaseRelayWindow, FUNDING_RELAY_REGISTER_CONTEXT_V2, SavedAssignmentRegistration, check_selected_batch_payment,
    check_selected_case_payment, check_selected_scoped_case_payment, check_selected_scoped_case_payment_with_fee,
    check_selected_scoped_case_payment_with_fees, observed_assignment_join, plan_assignment_refund, plan_assignment_registration,
    resume_assignment_refund, selected_assignment_refund_receipt,
};

#[cfg(test)]
#[test]
fn history_read_failure_is_not_a_general_retry_for_invalid_receipts() {
    let missing = missing_history();
    assert_eq!(missing.kind(), io::ErrorKind::WouldBlock);
    assert!(source_history_unavailable(&missing));
    assert!(!source_history_unavailable(&held()));
    assert!(!source_history_unavailable(&io::Error::new(missing.kind(), missing.to_string())));
}

#[cfg(test)]
#[test]
fn nested_account_reads_preserve_only_the_typed_history_hold() {
    let wrap = |error| history_context(history_context(error, held), held);
    assert!(source_history_unavailable(&wrap(missing_history())));
    for error in [held(), io::Error::new(io::ErrorKind::WouldBlock, missing_history().to_string()), io::ErrorKind::NotFound.into()] {
        let context = wrap(error);
        assert_eq!(context.kind(), io::ErrorKind::WouldBlock);
        assert!(!source_history_unavailable(&context));
    }
}
