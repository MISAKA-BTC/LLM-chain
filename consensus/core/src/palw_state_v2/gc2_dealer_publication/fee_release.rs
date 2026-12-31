//! Return the sponsor's unspent ordinary UTXOs only after its signed original
//! service/evidence horizon and outstanding Court obligations. Keep paid history.
use super::{
    invalid,
    payment::{self, BudgetCursor},
    record, transfer,
};
use crate::{
    Hash64,
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1},
    palw_state_v2::{
        PalwBlockContextV2, PalwChainStateV2, PalwStateV2Error, TransitionBuilder, bmr1,
        gc2_dealer_fold::USED_RESERVATION_PREFIX,
        gc2_dealer_lifecycle::plan2,
        gc2_shared_calendar::{PendingFunding, fee_lock_key, verify_fee_lock},
        qf1_terminal_court::TABLE,
    },
    tx::TransactionOutpoint,
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io::{self, Read};
const STATE: &[u8] = b"gc2/dealer-fee-close/v3/";
const DUE: &[u8] = b"gc2/dealer-fee-close-due/v3/";
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
struct Release {
    at: Option<u64>,
    original_index: u16,
    started: bool,
    next: Option<Hash64>,
    left: u32,
    audited: u64,
    last: Option<PalwBlockContextV2>,
}
fn due(r: Hash64, at: u64) -> Vec<u8> {
    [DUE, &at.to_be_bytes(), r.as_byte_slice()].concat()
}
fn bad() -> PalwStateV2Error {
    PalwStateV2Error::DeltaMismatch("GC2 terminal sponsor release changed its original funding or paid history")
}
fn map(e: io::Error) -> PalwStateV2Error {
    if e.kind() == io::ErrorKind::WouldBlock {
        PalwStateV2Error::NativeContextUnavailable(
            crate::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
        )
    } else {
        bad()
    }
}
pub(in crate::palw_state_v2) fn start(b: &mut TransitionBuilder<'_>, p: &PendingFunding) -> Result<(), PalwStateV2Error> {
    let r = p.grant.reserved_capacity;
    let at = p.until_daa.saturating_add(1);
    let status = Release { at: Some(at), original_index: 0, started: false, next: None, left: 0, audited: 0, last: None };
    let route = b.state.kernel_route.as_ref().ok_or_else(bad)?;
    if route.aux.contains_key(&(TABLE, record::key(STATE, r))) || route.aux.contains_key(&(TABLE, due(r, at))) {
        return Err(bad());
    }
    b.write_kernel_row_encoded_v1(TABLE, &record::key(STATE, r), Some(&status))?;
    b.write_kernel_row_encoded_v1(TABLE, &due(r, at), Some(&()))
}
fn held(s: &PalwChainStateV2, p: &PendingFunding, now: u64) -> Result<bool, PalwStateV2Error> {
    let r = p.grant.reserved_capacity;
    let route = s.kernel_route.as_ref().ok_or_else(bad)?;
    if now <= p.until_daa || transfer::pending(s, r).map_err(map)?.is_some() {
        return Ok(true);
    }
    let cases = [bmr1::common_tb1::OPEN_CASE, r.as_byte_slice()].concat();
    if route.aux.range((TABLE, cases.clone())..).next().is_some_and(|((t, k), _)| *t == TABLE && k.starts_with(&cases))
        || s.gc2_original_dealer_bonds_held_by_court(r, p.until_daa).map_err(map)?
        || s.court_service_holds_claim_v1(&r)
        || s.qf1_unresolved_post_final_duty(r)
    {
        return Ok(true);
    }
    let Some(close) = record::milestone(s, p.grant.round.slot, record::CLOSE).map_err(map)? else { return Ok(false) };
    if !record::check_paid(s, &close).map_err(map)? {
        return Ok(true);
    }
    let claim = close.claim;
    let orig = s.gc2_original_source(claim).map_err(map)?.ok_or_else(bad)?;
    if orig.work.registration_slot_key != p.grant.round.slot || orig.work.protocol_profile != close.profile {
        return Err(bad());
    }
    Ok(s.court_service_holds_claim_v1(&claim)
        || s.qf1_unresolved_post_final_duty(claim)
        || s.winner_material_retained(claim, now)?
        || s.qf1_hard_end(claim).is_none_or(|end| now < end)
        || s.qf1_retention_end(claim).is_none_or(|end| now < end))
}
pub(super) fn release_change(b: &mut TransitionBuilder<'_>, p: &payment::Gc2StagePayment) -> Result<bool, PalwStateV2Error> {
    let route = b.state.kernel_route.as_ref().ok_or_else(bad)?;
    let prefix = [payment::CHANGE, p.transaction_id().as_byte_slice()].concat();
    let Some(((_, key), value)) =
        route.aux.range((TABLE, prefix.clone())..).next().filter(|((t, k), _)| *t == TABLE && k.starts_with(&prefix))
    else {
        return Ok(false);
    };
    let coin: TransactionOutpoint = borsh::from_slice(&key[payment::CHANGE.len()..]).map_err(map)?;
    let (owner, amount): (Hash64, u64) = borsh::from_slice(value).map_err(map)?;
    if owner != p.budget || coin.transaction_id != p.transaction_id() || amount == 0 {
        return Err(bad());
    }
    verify_fee_lock(route, &coin, p.budget).map_err(map)?;
    let change = key.clone();
    b.write_kernel_row(TABLE, change, None)?;
    b.write_kernel_row(TABLE, fee_lock_key(&coin).map_err(map)?, None)?;
    Ok(true)
}
fn step(
    b: &mut TransitionBuilder<'_>,
    p: &PendingFunding,
    status: &mut Release,
    point: PalwBlockContextV2,
) -> Result<(), PalwStateV2Error> {
    let route = b.state.kernel_route.as_ref().ok_or_else(bad)?;
    let r = p.grant.reserved_capacity;
    let cursor = BudgetCursor::read(&b.state, route, r).map_err(map)?;
    if !status.started {
        status.started = true;
        status.next = cursor.last;
        status.left = cursor.units.iter().map(|n| u32::from(*n)).sum();
    }
    if let Some(coin) = p.fee_inputs.get(usize::from(status.original_index)) {
        let lock = fee_lock_key(coin).map_err(map)?;
        if let Some(value) = route.aux.get(&(TABLE, lock.clone())) {
            if value.as_slice() == p.payment_budget.as_byte_slice() {
                b.write_kernel_row(TABLE, lock, None)?;
            } else {
                return Err(bad());
            }
        }
        status.original_index = status.original_index.checked_add(1).ok_or_else(bad)?;
    } else if let Some(tx) = status.next {
        let receipt = b.state.gc2_dealer_stage_payment(tx).map_err(map)?.ok_or_else(bad)?;
        if status.left == 0 || receipt.budget != p.payment_budget || receipt.reservation() != r || receipt.slot() != p.grant.round.slot
        {
            return Err(bad());
        }
        if !release_change(b, &receipt)? {
            status.left -= 1;
            status.next = receipt.previous;
            status.audited = status.audited.checked_add(receipt.actual_fee()).ok_or_else(bad)?;
        }
    }
    if usize::from(status.original_index) == p.fee_inputs.len() && status.next.is_none() {
        if status.left != 0 || status.audited != cursor.paid {
            return Err(bad());
        }
        if super::super::gc2_dealer_economic::release_clean_gc2_dealer_principal(
            b,
            r,
            p.grant.round.slot,
            p.until_daa,
            point.daa_score,
        )? {
            status.last = Some(point);
        }
    }
    Ok(())
}
pub(in crate::palw_state_v2) fn sweep_one(b: &mut TransitionBuilder<'_>, point: PalwBlockContextV2) -> Result<(), PalwStateV2Error> {
    let Some(route) = b.state.kernel_route.as_ref() else { return Ok(()) };
    let Some(((_, key), raw)) =
        route.aux.range((TABLE, DUE.to_vec())..).next().filter(|((t, k), _)| *t == TABLE && k.starts_with(DUE))
    else {
        return Ok(());
    };
    let suffix = key.strip_prefix(DUE).filter(|s| s.len() == 72).ok_or_else(bad)?;
    let at = u64::from_be_bytes(suffix[..8].try_into().unwrap());
    if at > point.daa_score {
        return Ok(());
    }
    let r = Hash64::from_bytes(suffix[8..].try_into().unwrap());
    let mut st: Release = route.aux_row(TABLE, &record::key(STATE, r)).ok_or_else(bad)?;
    if !raw.is_empty() || st.at != Some(at) || st.last.is_some() {
        return Err(bad());
    }
    let p = plan2::read_pending(route, r).map_err(map)?.ok_or_else(bad)?;
    validate_opening(route, r, &p, &st).map_err(map)?;
    let old = key.clone();
    if !held(&b.state, &p, point.daa_score)? {
        step(b, &p, &mut st, point)?;
    }
    st.at = if st.last.is_some() { None } else { Some(point.daa_score.saturating_add(1)) };
    b.write_kernel_row(TABLE, old, None)?;
    if let Some(next) = st.at {
        b.write_kernel_row_encoded_v1(TABLE, &due(r, next), Some(&()))?;
    }
    b.write_kernel_row_encoded_v1(TABLE, &record::key(STATE, r), Some(&st))
}

fn validate_opening(route: &PalwKernelRouteStateV1, r: Hash64, p: &PendingFunding, s: &Release) -> io::Result<()> {
    if p.grant.reserved_capacity != r
        || plan2::opening(route, p)?.is_none_or(|v| !plan2::uses_conditional_funding(v.version))
        || route.aux.get(&(TABLE, record::key(USED_RESERVATION_PREFIX, r))).map(Vec::as_slice)
            != Some(p.grant.round.slot.as_byte_slice())
        || usize::from(s.original_index) > p.fee_inputs.len()
        || s.at.is_some() == s.last.is_some()
        || s.at.is_some_and(|at| at < p.until_daa.saturating_add(1))
        || s.last.is_some_and(|t| {
            t.daa_score <= p.until_daa
                || t.block == Hash64::default()
                || s.next.is_some()
                || s.left != 0
                || usize::from(s.original_index) != p.fee_inputs.len()
        })
        || !s.started && (s.original_index != 0 || s.next.is_some() || s.left != 0 || s.audited != 0 || s.last.is_some())
    {
        return Err(invalid("invalid GC2 bounded fee terminal opening"));
    }
    Ok(())
}
pub(super) fn scan<R: Read>(key: &[u8], frame: &mut NativeWireReaderV1<R>) -> Option<io::Result<NativeWireShapeV1>> {
    for (prefix, len) in [(STATE, 64), (DUE, 72)] {
        if let Some(s) = key.strip_prefix(prefix) {
            return Some(if s.len() != len {
                Err(invalid("GC2 sponsor terminal key width differs"))
            } else if prefix == STATE {
                Release::scan_native_wire_v1(frame)
            } else {
                <()>::scan_native_wire_v1(frame)
            });
        }
    }
    None
}
pub(super) fn validate_snapshot(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    let conditional = super::super::gc2_dealer_lifecycle::conditional::PREFIX;
    for ((_, k), _) in
        route.aux.range((TABLE, conditional.to_vec())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(conditional))
    {
        let r = Hash64::from_bytes(k[conditional.len()..].try_into().map_err(|_| invalid("invalid PLAN3 sponsor reservation"))?);
        if route.aux.contains_key(&(TABLE, record::key(USED_RESERVATION_PREFIX, r)))
            && !route.aux.contains_key(&(TABLE, record::key(STATE, r)))
        {
            return Err(invalid("activated GC2 sponsor budget lost bounded closeout"));
        }
    }
    for prefix in [STATE, DUE] {
        for ((_, k), v) in route.aux.range((TABLE, prefix.to_vec())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(prefix)) {
            let key = &k[prefix.len()..];
            if prefix == DUE {
                if key.len() != 72 || !v.is_empty() {
                    return Err(invalid("invalid GC2 sponsor release queue"));
                }
                let r = Hash64::from_bytes(key[8..].try_into().unwrap());
                let status: Release =
                    route.aux_row(TABLE, &record::key(STATE, r)).ok_or_else(|| invalid("orphan GC2 sponsor release queue"))?;
                if status.at != Some(u64::from_be_bytes(key[..8].try_into().unwrap())) {
                    return Err(invalid("GC2 release due time differs"));
                }
                continue;
            }
            let r = Hash64::from_bytes(key.try_into().map_err(|_| invalid("invalid GC2 sponsor release scope"))?);
            let p = plan2::read_pending(route, r)?.ok_or_else(|| invalid("GC2 sponsor release lost original plan"))?;
            let s: Release = borsh::from_slice(v)?;
            validate_opening(route, r, &p, &s)?;
            if s.at.is_some_and(|at| route.aux.get(&(TABLE, due(r, at))).is_none_or(|raw| !raw.is_empty())) {
                return Err(invalid("GC2 terminal lost its due queue"));
            }
            if s.last.is_some() {
                super::super::gc2_dealer_economic::check_closed_gc2_dealer_principal(route, r, p.until_daa)?;
            }
            if !s.started {
                continue;
            }
            for coin in &p.fee_inputs[..usize::from(s.original_index)] {
                if route.aux.get(&(TABLE, fee_lock_key(coin)?)).is_some_and(|v| v.as_slice() == p.payment_budget.as_byte_slice()) {
                    return Err(invalid("GC2 terminal skipped its original sponsor source"));
                }
            }
            let cursor =
                route.aux.get(&(TABLE, record::key(payment::CURSOR, r))).map(|v| borsh::from_slice::<BudgetCursor>(v)).transpose()?;
            let mut next = cursor.as_ref().and_then(|c| c.last);
            let mut units = cursor.as_ref().map_or(0, |c| c.units.iter().map(|u| u32::from(*u)).sum());
            let mut audited = 0u64;
            while next != s.next {
                let id = next.ok_or_else(|| invalid("GC2 fee release cursor leaves paid chain"))?;
                let row: payment::Gc2StagePayment = route
                    .aux_row(TABLE, &record::key(payment::PAID, id))
                    .ok_or_else(|| invalid("GC2 fee release lost paid transaction"))?;
                if row.tx != id || row.reservation != r || row.budget != p.payment_budget {
                    return Err(invalid("GC2 fee release reached another budget"));
                }
                let coins = [payment::CHANGE, id.as_byte_slice()].concat();
                if route.aux.range((TABLE, coins.clone())..).next().is_some_and(|((t, k), _)| *t == TABLE && k.starts_with(&coins)) {
                    return Err(invalid("GC2 terminal skipped held change"));
                }
                units = units.checked_sub(1).ok_or_else(|| invalid("GC2 fee release exceeds paid units"))?;
                audited = audited.checked_add(row.fee).ok_or_else(|| invalid("GC2 terminal paid sum overflow"))?;
                next = row.previous;
            }
            if units != s.left || audited != s.audited {
                return Err(invalid("GC2 terminal differs from retained paid history"));
            }
        }
    }
    Ok(())
}
pub(super) fn retained_bytes() -> u64 {
    // Table byte, two u32 extents, key, and largest fixed serialized values.
    (9 + STATE.len() + 64 + 9 + 2 + 1 + 65 + 4 + 8 + 89 + 9 + DUE.len() + 72) as u64
}
crate::palw_native_resource_v1::native_struct!(Release;at,original_index,started,next,left,audited,last);
crate::palw_native_resource_v1::wire::wire_struct!(Release;Option<u64>,u16,bool,Option<Hash64>,u32,u64,Option<PalwBlockContextV2>);
