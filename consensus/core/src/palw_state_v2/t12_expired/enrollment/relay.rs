//! Tip-dependent node policy for the two T12 registration carriers.
//! Consult only the already guarded virtual view. Do not acquire another
//! history lock, simulate a block, reserve money, or interpret a peer's
//! proposed calendar here. The block verifier still replays all approvals.
use super::*;
use crate::{
    errors::tx::{TxResult, TxRuleError},
    palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1,
    utxo::utxo_view::UtxoView,
};

/// Run after regular script, input and escrow checks. A changed tip is
/// retryable. A missing pin must leave historical opaque payload rules alone.
pub fn check_local_relay(
    params: &Params,
    selected_parent: Hash64,
    state: Option<&PalwChainStateV2>,
    blue: u64,
    daa: u64,
    tx: &Transaction,
    view: &impl UtxoView,
) -> TxResult<()> {
    if params.palw_t12_enrollment.is_none() || !native::tagged(tx) {
        return Ok(());
    }
    let refused = TxRuleError::T12EnrollmentRefused;
    let rule = native::native_enrollment(params, daa).ok_or(refused.clone())?;
    let missing = || TxRuleError::LocalNativeStateContextUnavailable(PalwSourceBootstrapContextFaultV1::HistoryUnavailable);
    let state = state.ok_or_else(missing)?;
    let point =
        state.last_point().filter(|p| p.block == selected_parent && p.daa_score <= daa && p.blue_score < blue).ok_or_else(missing)?;
    if !rule.selectable(tx, Some(state)) {
        return Err(refused);
    }
    let payment = Payment::from_tx(tx).map_err(|_| refused.clone())?;
    let entry = view.get(&payment.input).ok_or(refused.clone())?;
    wire::measure(params, point, tx, entry).map_err(|_| refused.clone())?;
    check_body(params, state, blue, tx, payment).map_err(|_| refused)
}

fn check_body(params: &Params, state: &PalwChainStateV2, blue: u64, tx: &Transaction, payment: Payment) -> io::Result<()> {
    let fence = params.palw_t12_enrollment.as_ref().ok_or_else(invalid)?;
    let draft = &fence.terms().draft;
    let incident = super::super::selected(params, state)?.ok_or_else(invalid)?;
    crate::palw_tb1::common_rebootstrap::review_edge_calendar(&draft.terms, params, blue).map_err(io::Error::other)?;
    if draft.terms.plan.rounds.iter().any(|r| r.vss_and_freeze_blue[0].saturating_sub(blue) < 2) {
        return Err(invalid());
    }
    let mut parts = Parts::from_parent(state, &incident, draft, fence.id())?;
    let rows = &state.kernel_route.as_ref().ok_or_else(invalid)?.aux;
    let mut receipts = [None; 4];
    let mut refs = [fence.id(); 5];
    let closing = tx.payload.starts_with(CLOSE);
    for i in 0..4 {
        let Some(raw) = rows.get(&(TABLE, key(draft.incident, i as u8))) else {
            if closing {
                return Err(invalid());
            }
            continue;
        };
        if raw.len() != HEADER + PACKET {
            return Err(invalid());
        }
        let (head, packet) = raw.split_at(HEADER);
        let receipt: Receipt = borsh::from_slice(head)?;
        unique_payment(draft, &receipts, receipt.payment)?;
        receipts[i] = Some(receipt);
        parts.exclude_selected_keys(i, &packet[..BODY_LEN])?;
        if closing {
            refs[i + 1] = super::super::parts::packet_id(fence.id(), i, packet);
        }
    }
    unique_payment(draft, &receipts, payment)?;
    if closing {
        // selectable already checked the full draft and the exact length.
        if tx.payload.get(CLOSE.len() + DRAFT..) != Some(borsh::to_vec(&refs)?.as_slice()) {
            return Err(invalid());
        }
    } else {
        let packet = tx.payload.strip_prefix(PART).filter(|p| p.len() == PACKET).ok_or_else(invalid)?;
        let row: CommonDutyKeyBinding = borsh::from_slice(&packet[..BODY_LEN])?;
        if !parts.insert(row.seat as usize, packet)? {
            return Err(invalid());
        }
    }
    Ok(())
}
