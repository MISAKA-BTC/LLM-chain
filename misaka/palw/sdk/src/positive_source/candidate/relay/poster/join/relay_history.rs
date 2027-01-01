//! Reopen the first and the spending relay separately. A longer-lived
//! successor never repairs a short or absent original personal commitment.
use super::*;
use kaspa_consensus_core::palw_state_v2::check_bound_join_relay_v2;

pub(super) type Pair = (Box<Authorization>, Box<Custody>);

// Derive both half-open windows from the authenticated Open. Timing
// corroborates an attributed receipt, never a missing-part finding.
pub(super) fn check_period(
    end: u64,
    refund_width: u64,
    check_width: u64,
    retention: u64,
    admitted: u64,
    mut proofs: impl Iterator<Item = u64>,
) -> io::Result<(u64, u64)> {
    let refund = end.checked_sub(refund_width).ok_or_else(missing)?;
    let start = refund.checked_sub(check_width).ok_or_else(missing)?;
    if refund_width == 0
        || check_width == 0
        || refund != retention
        || admitted >= start
        || proofs.any(|at| !(start..refund).contains(&at))
    {
        return Err(missing());
    }
    Ok((start, refund))
}

pub(super) fn pair(view: &PalwStateCarriageVerifiedV1, funding: NativeOutpoint) -> io::Result<Option<Pair>> {
    pair_for(view, funding, RelayFundingPurposeV2::ProverJoin)
}

pub(super) fn pair_for(
    view: &PalwStateCarriageVerifiedV1,
    funding: NativeOutpoint,
    purpose: RelayFundingPurposeV2,
) -> io::Result<Option<Pair>> {
    let rows = PositiveRowsV2::new(&view.state);
    let read = |key| rows.read(key).map(|r| r.map(|v| v.body)).map_err(|_| missing());
    match (
        read(NativeRowKey::FundingRelayAuthorization { funding, purpose })?,
        read(NativeRowKey::FundingRelayCustody { funding, purpose })?,
    ) {
        (Some(NativeRowBody::FundingRelayAuthorization(auth)), Some(NativeRowBody::FundingRelayCustody(c))) => {
            Ok(Some((Box::new(auth), Box::new(c))))
        }
        (None, None) => Ok(None),
        _ => Err(missing()),
    }
}

pub(super) fn retained(view: &PalwStateCarriageVerifiedV1, auth: &Authorization, c: &Custody, required: bool) -> io::Result<bool> {
    match pair(view, c.funding_outpoint)? {
        Some((r, h)) if r.as_ref() == auth && h.as_ref() == c => Ok(true),
        None if !required => Ok(false),
        _ => Err(missing()),
    }
}

// Missing both halves of J is not by itself a pre-relay contract.
// Reopen the original profile where available. A bound live A also
// rules out a cooperative-only Open on a pre-view node.
pub(super) async fn unregistered(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    publication: &PositionPublication,
    view: &PalwStateCarriageVerifiedV1,
    a: &PositiveAssignmentRowsV2,
) -> io::Result<()> {
    let rows = PositiveRowsV2::new(&view.state);
    let read = |key| rows.read(key).map_err(|_| missing()).map(|r| r.map(|v| v.body));
    if let Some(funding) = a.funding.current_outpoint {
        let purpose = RelayFundingPurposeV2::PosterA;
        if read(NativeRowKey::FundingRelayAuthorization { funding, purpose })?.is_some()
            || read(NativeRowKey::FundingRelayCustody { funding, purpose })?.is_some()
        {
            return Err(missing());
        }
    }
    let key = NativeRowKey::AssignmentJournalFrame { assignment: a.assignment.id(), ordinal: 0 };
    let Some(NativeRowBody::AssignmentJournalFrame(frame)) = read(key)? else { return Err(missing()) };
    if let Some(raw) = Box::pin(open::selected(client, params, publication, &frame)).await? {
        let record = AssignmentJournalRecordViewV2::decode(&raw, raw.len() as u64).map_err(|_| missing())?;
        let (original, _) =
            AssignmentAdmissionMaterialViewV2::from_selected_open_v2(&a.assignment, &frame, &record).map_err(|_| missing())?;
        if original.relay_open().is_some() {
            return Err(missing());
        }
    }
    Ok(())
}

pub(super) async fn read(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    publication: &PositionPublication,
    before: &PalwStateCarriageVerifiedV1,
    a: &AssignmentRow,
    old: &AssignmentProverFundingRow,
    point: NativeOutpoint,
    end: Option<u64>,
) -> io::Result<Pair> {
    let (auth, c) = pair(before, point)?.ok_or_else(missing)?;
    let binding = c.binding.ok_or_else(missing)?;
    if auth.terms.funding_outpoint != point || (binding.predecessor.is_none() != (point == old.original_outpoint)) {
        return Err(missing());
    }
    selected_pair(params, &auth, &c, &old.payer_key, before.parent_daa)?;
    check_bound_join_relay_v2(a, old, &auth, &c, end).map_err(|_| missing())?;
    let (pin, _) = position(publication, auth.origin)?;
    Box::pin(sponsor::registered_carrier(client, params, pin, &auth, &c, None)).await?;
    Ok((auth, c))
}

#[test]
fn join_full_holds_retention_receipts_outside_the_original_check_window() {
    let window = |admitted, at| check_period(110, 10, 5, 100, admitted, std::iter::once(at));
    assert_eq!(window(94, 95).unwrap(), (95, 100));
    assert_eq!(window(94, 99).unwrap(), (95, 100));
    assert!(window(95, 96).is_err());
    assert!(window(94, 94).is_err());
    assert!(window(94, 100).is_err());
    assert!(check_period(110, 10, 5, 101, 94, std::iter::empty()).is_err());
    assert!(check_period(110, 10, 101, 100, 94, std::iter::empty()).is_err());
}
