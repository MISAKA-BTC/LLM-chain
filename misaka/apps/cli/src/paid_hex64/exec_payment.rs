//! Fresh paid HEX64 work must be backed by the selected child's native
//! acceptance of the actual assembled close, not by a local registration draft.
mod history;

use super::{ExecCloseCarrier, Hash64, PalwChainStateV2, Params, read_with_transport_retry};
use kaspa_consensus_core::{block::Block, hashing, header::Header};
use kaspa_rpc_core::{RpcDataVerbosityLevel, api::rpc::RpcApi, error::DiagnosticCode};
use kaspa_wrpc_client::KaspaRpcClient;
use std::error::Error;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Payment {
    Accepted,
    WaitingForChild,
    HistoryUnavailable,
    SelectionChanged,
    Incomplete,
}

impl Payment {
    pub fn reason(self) -> &'static str {
        match self {
            Self::Accepted => "exec_payments_accepted",
            Self::WaitingForChild => "exec_waiting_for_selected_child",
            Self::HistoryUnavailable => "exec_acceptance_history_unavailable",
            Self::SelectionChanged => "exec_selection_changed",
            Self::Incomplete => "exec_incomplete_payment_in_selected_child",
        }
    }
}

/// The service cuts a page only between accepting blocks. A single first
/// group suffices even for a long-lived close. The chain RPC rechecks its
/// prefix before returning; the client also pins the sink around the read.
pub async fn observe(
    client: &KaspaRpcClient,
    params: &Params,
    state: &PalwChainStateV2,
    close: &Block,
    tip: Hash64,
) -> Result<Payment, Box<dyn Error>> {
    if read_with_transport_retry(|| client.get_block_dag_info()).await?.sink != tip {
        return Ok(Payment::SelectionChanged);
    }
    let result = selected_child(client, params, state, close, tip).await;
    if read_with_transport_retry(|| client.get_block_dag_info()).await?.sink != tip {
        return Ok(Payment::SelectionChanged);
    }
    match result {
        Err(e)
            if e.downcast_ref::<kaspa_rpc_core::error::RpcError>()
                .and_then(|rpc| rpc.diagnostic())
                .is_some_and(|d| d.code == DiagnosticCode::NativeUnavailable) =>
        {
            Ok(Payment::HistoryUnavailable)
        }
        other => other,
    }
}

async fn selected_child(
    client: &KaspaRpcClient,
    params: &Params,
    state: &PalwChainStateV2,
    close: &Block,
    tip: Hash64,
) -> Result<Payment, Box<dyn Error>> {
    let origin = close.hash();
    if tip == origin {
        return Ok(Payment::WaitingForChild);
    }
    let receipt = state.tb1_exec_close_receipt(origin).ok_or("paid EXEC has no selected receipt")?;
    let packet = ExecCloseCarrier::accepted_paid_transactions_v1(close, &receipt, state, params)?;
    let ids: Vec<_> = packet.iter().map(|tx| tx.id()).collect();
    Ok(match selected_acceptance(client, params, state, close, tip, &ids).await? {
        Acceptance::Child(_) => Payment::Accepted,
        Acceptance::Hold(reason) => reason,
    })
}

pub enum Acceptance {
    Child(Hash64),
    Hold(Payment),
}

/// Bind the selected parent's actual signed transactions to its immediate
/// accepting child. The caller verifies the origin body and pins the tip
/// and import session across all reads.
pub async fn selected_acceptance(
    client: &KaspaRpcClient,
    params: &Params,
    state: &PalwChainStateV2,
    close: &Block,
    tip: Hash64,
    ids: &[Hash64],
) -> Result<Acceptance, Box<dyn Error>> {
    let origin = close.hash();
    if origin == tip {
        return Ok(Acceptance::Hold(Payment::WaitingForChild));
    }
    let page = read_with_transport_retry(|| client.get_virtual_chain_from_block_v2(origin, Some(RpcDataVerbosityLevel::Low), Some(0)))
        .await?;
    let parent = state.last_point().ok_or("missing paid EXEC selected point")?.block;
    let child = match history::first_child(
        origin,
        parent,
        tip,
        !page.removed_chain_block_hashes.is_empty(),
        &page.added_chain_block_hashes,
        page.chain_block_accepted_transactions.len(),
        page.chain_block_accepted_transactions.first().and_then(|g| g.chain_block_header.hash),
    )? {
        history::Head::Moved => return Ok(Acceptance::Hold(Payment::SelectionChanged)),
        history::Head::Unavailable => return Ok(Acceptance::Hold(Payment::HistoryUnavailable)),
        history::Head::Child(hash) => hash,
    };
    let first = &page.chain_block_accepted_transactions[0];
    let accepting = read_with_transport_retry(|| client.get_block(child, false)).await?;
    let header = Header::try_from(&accepting.header)?;
    header.check_gc2_extension_shape()?;
    let context = accepting.verbose_data.ok_or("paid EXEC child lacks selected context")?;
    if accepting.header.hash != child || hashing::header::hash(&header) != child || context.hash != child {
        return Err("paid EXEC child hash mismatch".into());
    }
    if !context.is_chain_block {
        return Ok(Acceptance::Hold(Payment::SelectionChanged));
    }
    if context.selected_parent_hash != origin {
        return Err("paid EXEC payment does not follow the close".into());
    }
    // Each accepted transaction consumes at least one mass unit in its
    // source block. Use the history limit so previous profiles remain readable.
    let bound = params
        .mergeset_size_limit_history()
        .upper_bound()
        .checked_add(1)
        .and_then(|n| n.checked_mul(params.max_block_mass))
        .ok_or("EXEC acceptance limit overflow")?;
    if first.accepted_transactions.len() as u64 > bound {
        return Err("paid EXEC acceptance exceeds the native block bound".into());
    }
    let body: Vec<_> = close.transactions.iter().map(|tx| (tx.id(), hashing::tx::hash(tx))).collect();
    let rows = first.accepted_transactions.iter().map(|tx| {
        let row = tx.verbose_data.as_ref().ok_or("missing paid EXEC acceptance details")?;
        Ok(history::Row {
            origin: row.block_hash.ok_or("missing paid EXEC origin")?,
            id: row.transaction_id.ok_or("missing paid EXEC id")?,
            signed: row.hash.ok_or("missing signed EXEC hash")?,
        })
    });
    let complete = history::check(origin, close.header.accepted_id_merkle_root, header.accepted_id_merkle_root, &body, ids, rows)?;
    Ok(if complete { Acceptance::Child(child) } else { Acceptance::Hold(Payment::Incomplete) })
}

#[derive(Debug)]
pub struct PaymentHold(pub(super) Payment);

impl std::fmt::Display for PaymentHold {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0.reason())
    }
}
impl Error for PaymentHold {}
