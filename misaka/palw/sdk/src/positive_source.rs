//! Own-node operator read for one accepted request and unit. Call again
//! after every new tip or import. Never use a report as payment authority.
use kaspa_consensus_core::Hash64;
pub use kaspa_consensus_core::palw_positive_source_read_v2::{SourceScopeKindV2, SourceScopeV2};
pub use kaspa_rpc_core::positive_source::{
    Charge, ClosureHold, Hold, NextObservation, NextQuery, Observation, Query, Receipt, Selected,
};
use kaspa_rpc_core::{
    GetPalwFenceScheduleRequest,
    api::rpc::RpcApi,
    positive_source::{ACCOUNTING_VIEW, NEXT_VIEW, VIEW},
};
use std::io;

pub async fn selected_source_payment(client: &(impl RpcApi + ?Sized), genesis: Hash64, query: Query) -> io::Result<Observation> {
    read(client, genesis, query, false).await
}

/// Require the exact Case funding breakdown. Do not silently accept a reply
/// from the older amount-only view when the operator requests repricing.
pub async fn selected_source_accounting(client: &(impl RpcApi + ?Sized), genesis: Hash64, query: Query) -> io::Result<Observation> {
    read(client, genesis, query, true).await
}

async fn read(client: &(impl RpcApi + ?Sized), genesis: Hash64, query: Query, accounting: bool) -> io::Result<Observation> {
    let view = if accounting { ACCOUNTING_VIEW } else { VIEW };
    let request = GetPalwFenceScheduleRequest { view: view.into(), key: query.key()? };
    let reply = protected_read(client, genesis, query.selected_parent, request).await?;
    Observation::decode_view(&reply, genesis, query, accounting)
}

/// Resolve exactly one still-unpaid first delivery on the current C coin.
/// Refresh on each selection change or confirmed spend. An empty result
/// never authorizes release of other service reserves.
pub async fn selected_next_source_payment(
    client: &(impl RpcApi + ?Sized),
    genesis: Hash64,
    query: NextQuery,
) -> io::Result<NextObservation> {
    let request = GetPalwFenceScheduleRequest { view: NEXT_VIEW.into(), key: query.key()? };
    let reply = protected_read(client, genesis, query.selected_parent, request).await?;
    NextObservation::decode(&reply, genesis, query)
}

// Older op227 dispatchers reject the view name before reading state.
// Do not classify an unrelated RPC failure as a missing original.
fn unknown_open_view(error: &kaspa_rpc_core::error::RpcError) -> bool {
    use kaspa_rpc_core::{error::RpcError, positive_source::open::VIEW_OPEN};
    matches!(error, RpcError::General(text) | RpcError::RpcSubsystem(text)
        if text.contains(&format!("unknown view '{VIEW_OPEN}' (fence-schedule,")))
}

#[test]
fn only_the_original_open_view_dispatch_error_signals_an_old_reader() {
    use kaspa_rpc_core::{error::RpcError, positive_source::open::VIEW_OPEN};
    let old = format!("unknown view '{VIEW_OPEN}' (fence-schedule, claim-lifecycle)");
    assert!(unknown_open_view(&RpcError::General(old.clone())));
    assert!(unknown_open_view(&RpcError::RpcSubsystem(old)));
    assert!(!unknown_open_view(&RpcError::General("unknown view 'other' (fence-schedule, claim-lifecycle)".into())));
    assert!(!unknown_open_view(&RpcError::General(format!("unavailable view '{VIEW_OPEN}'"))));
}

async fn protected_read(
    client: &(impl RpcApi + ?Sized),
    genesis: Hash64,
    parent: Hash64,
    request: GetPalwFenceScheduleRequest,
) -> io::Result<kaspa_rpc_core::GetPalwFenceScheduleResponse> {
    let protection = || kaspa_rpc_core::gc2_protection::selected(client, parent, Some(genesis));
    let held = |_| io::Error::new(io::ErrorKind::WouldBlock, "selected source publication unavailable");
    let before = protection().await.map_err(held)?;
    let open = request.view == kaspa_rpc_core::positive_source::open::VIEW_OPEN;
    let reply = match client.get_palw_fence_schedule(request).await {
        Ok(response) => Ok(response),
        Err(e) if open && unknown_open_view(&e) => Err(io::Error::from(io::ErrorKind::Unsupported)),
        Err(e) => return Err(io::Error::other(e.to_string())),
    };
    if before != protection().await.map_err(held)? {
        return Err(io::Error::new(io::ErrorKind::WouldBlock, "selected source publication changed"));
    }
    reply
}

// Only the candidate verifier consumes these bytes. No individual page
// or decoded row proves acceptance of a carrier or owns a payment right.
async fn selected_relay_inputs(
    client: &(impl RpcApi + ?Sized),
    report: &Observation,
    pending: Option<kaspa_consensus_core::tx::TransactionOutpoint>,
) -> io::Result<kaspa_consensus_core::palw_positive_source_read_v2::CaseRelayInputsV2> {
    use kaspa_consensus_core::palw_positive_source_read_v2::CaseRelayInputsV2;
    use kaspa_rpc_core::positive_source::relay::{self, RelayQuery, VIEW_RELAY};
    let held = || io::Error::new(io::ErrorKind::WouldBlock, "unpaid selected Case accounting required");
    let s = report.status.as_ref().map_err(|_| held())?;
    if !matches!(s.charge, Charge::Unpaid { .. }) {
        return Err(held());
    }
    let paid_units = s.basis.as_ref().ok_or_else(held)?.paid.units;
    let mut bytes = Vec::new();
    let mut total = None;
    loop {
        let q = RelayQuery { source: report.query, pending, offset: bytes.len() };
        let request = GetPalwFenceScheduleRequest { view: VIEW_RELAY.into(), key: q.key()? };
        let reply = protected_read(client, report.genesis, report.query.selected_parent, request).await?;
        let n = relay::append(&reply, report, pending, total, &mut bytes)?;
        if n == bytes.len() {
            break;
        }
        total = Some(n);
    }
    CaseRelayInputsV2::decode(&bytes, pending, paid_units)
}

/// Caller still verifies the nominated key, transaction mass, fee and
/// change. A stale response is never evidence that the coin was spent.
async fn selected_fee_coin(
    client: &(impl RpcApi + ?Sized),
    report: &Observation,
    point: kaspa_consensus_core::tx::TransactionOutpoint,
) -> io::Result<Option<kaspa_consensus_core::tx::UtxoEntry>> {
    use kaspa_rpc_core::positive_source::fee::{self, FeeQuery, VIEW_FEE};
    let q = FeeQuery { source: report.query, point };
    let request = GetPalwFenceScheduleRequest { view: VIEW_FEE.into(), key: q.key()? };
    let reply = protected_read(client, report.genesis, report.query.selected_parent, request).await?;
    fee::decode(&reply, report, point)
}

pub(crate) mod assignment;
pub use assignment::{AssignmentRefundCoin, AssignmentStatusV2, committed_assignment_refund_quote, observed_assignment_refund_quote};

mod candidate;
pub use candidate::{
    AssignmentJoinFull, AssignmentJoinObservation, AssignmentRefundDraft, AssignmentRefundFees, AssignmentRefundReceipt,
    AssignmentRefundSpend, AssignmentRegistrationPlan, CasePaymentFees, CasePaymentLine, CaseRelayArchive, CaseRelayPlan,
    CaseRelayRegistration, CaseRelayWindow, FUNDING_RELAY_REGISTER_CONTEXT_V2, PaymentCandidate, SavedAssignmentRegistration,
    check_selected_batch_payment, check_selected_case_payment, check_selected_scoped_case_payment,
    check_selected_scoped_case_payment_with_fee, check_selected_scoped_case_payment_with_fees, observed_assignment_join,
    plan_assignment_refund, plan_assignment_registration, resume_assignment_refund, selected_assignment_refund_receipt,
    selected_scoped_source_candidate, selected_source_batch, selected_source_candidate, selected_source_scope,
    source_history_unavailable,
};
