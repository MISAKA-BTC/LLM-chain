//! Exact encoded row stock shared by accepted offers and repeated VSS.
//! Closed compact records keep consuming the partition until their rows leave.
use super::*;
const STOCK: &[u8] = b"FastCycle/v1/stock/";
const TOTAL: &[u8] = b"FastCycle/v1/stock-total";
#[derive(Clone, Copy, BorshSerialize, BorshDeserialize)]
struct Stock {
    initial: u64,
    used: u64,
}
pub(super) const GLOBAL_OVERHEAD: u64 = 9 + TOTAL.len() as u64 + 8;
pub(super) fn owned_key(k: &[u8]) -> bool {
    k == TOTAL || k.starts_with(STOCK)
}
fn size(k: &[u8], raw: Option<&[u8]>) -> Result<u64, PalwStateV2Error> {
    match raw {
        None => Ok(0),
        Some(raw) => u64::try_from(k.len())
            .ok()
            .and_then(|n| n.checked_add(u64::try_from(raw.len()).ok()?))
            .and_then(|n| n.checked_add(9))
            .ok_or(INVALID),
    }
}
fn minimum(row: &FastCycleLeaseReceipt) -> Result<u64, PalwStateV2Error> {
    let receipt = borsh::to_vec(row).map_err(|_| INVALID)?;
    let id = row.id();
    [
        size(&key(LEASE, id), Some(&receipt))?,
        size(&key(INTENT, row.lease.funding_intent), Some(&[0; 64]))?,
        size(&key(CAPACITY, row.lease.capacity_reservation), Some(&[0; 64]))?,
        size(&key(STOCK, id), Some(&[0; 16]))?,
    ]
    .into_iter()
    .try_fold(0u64, |a, b| a.checked_add(b).ok_or(INVALID))
}
/// Project the new rows before signing. The original four service lots are
/// live and backed at this point. A new service lot and its owner pointer use
/// the same fixed-width codec (including an absent liability deadline).
/// Existing source counters and holder balances are fixed-width overwrites.
pub(in crate::palw_state_v2) fn first_preparation_stock(
    state: &PalwChainStateV2, row: &FastCycleLeaseReceipt,
) -> io::Result<u64> {
    let assignment = row.lease.role_assignment;
    let mut indices = [0; 4];
    for (i, &(owner, bond)) in row.seats.iter().enumerate() {
        let lot = state.gc2_held_service_lot(assignment, bond).ok_or_else(|| invalid("missing original service hold"))?;
        let balance = state.tb1_holder_balance(bond).map_err(io::Error::other)?;
        if lot.owner != owner || lot.liability_until.is_some() || balance < lot.remaining
            || balance.checked_add(row.lease.per_seat_exposure_sompi).is_none()
        {
            return Err(invalid("inconsistent original service stock"));
        }
        indices[i] = lot.index;
    }
    let seats = super::super::bmr1::common_tb1::cycle_retained_bytes(state, assignment, &row.seats, &indices)
        .map_err(io::Error::other)?;
    let id = row.id();
    [
        minimum(row).map_err(io::Error::other)?,
        size(&key(ACTIVE, id), Some(&[1])).map_err(io::Error::other)?,
        size(&due(&row.lease), Some(id.as_byte_slice())).map_err(io::Error::other)?,
        seats,
        super::super::fast_vss::independent_stock_floor(),
    ].into_iter().try_fold(0u64, |total, bytes| total.checked_add(bytes).ok_or_else(|| invalid("first preparation stock overflow")))
}

fn read(state: &PalwChainStateV2, id: Hash64) -> io::Result<Stock> {
    let route = state.kernel_route.as_ref().ok_or_else(|| invalid("missing cycle stock owner"))?;
    let raw = route.aux.get(&(TABLE, key(STOCK, id))).ok_or_else(|| invalid("missing cycle retained-stock counter"))?;
    borsh::from_slice(raw).map_err(|_| invalid("malformed cycle retained-stock counter"))
}
pub(super) fn outstanding(state: &PalwChainStateV2, row: &FastCycleLeaseReceipt) -> io::Result<u64> {
    let court = super::protected::remaining(state, row.id())?;
    if !row.lease.independent() { return Ok(court); }
    let market=super::super::moe3_order::batch::venue::supply::reserved_bytes(state,row.id())?;
    court.checked_add(super::super::fast_vss::prepared_stock(state, row.id())?).and_then(|v|v.checked_add(market))
        .ok_or_else(|| invalid("outstanding lease reservations overflow"))
}
pub fn retained_stock(state: &PalwChainStateV2, lease: Hash64) -> io::Result<u64> {
    let row = state.fast_cycle_lease(lease)?.ok_or_else(|| invalid("missing retained-stock lease"))?;
    let stock = read(state, lease)?;
    if stock.initial == 0 || stock.used < minimum(&row).map_err(io::Error::other)?
        || stock.used.checked_add(outstanding(state, &row)?)
            .is_none_or(|n|n>row.lease.resources.0[5]) {
        return Err(invalid("cycle retained stock differs from exact minimum or signed ceiling"));
    }
    Ok(stock.used)
}
/// Reconstruct every owned native frame. Counters are a bounded admission
/// cache; they never establish that uncounted child rows do not exist.
fn actual(state: &PalwChainStateV2, row: &FastCycleLeaseReceipt) -> Result<u64, PalwStateV2Error> {
    let route = state.kernel_route.as_ref().ok_or(INVALID)?;
    let id = row.id();
    let direct = [
        key(LEASE, id),
        key(ACTIVE, id),
        key(INTENT, row.lease.funding_intent),
        key(CAPACITY, row.lease.capacity_reservation),
        due(&row.lease),
        key(STOCK, id),
    ];
    let mut sum = 0u64;
    for k in direct {
        sum = sum.checked_add(size(&k, route.aux.get(&(TABLE, k.clone())).map(Vec::as_slice))?).ok_or(INVALID)?;
    }
    for p in [key(CASE, id), key(PENDING, id)] {
        for ((table, k), raw) in route.aux.range((TABLE, p.clone())..) {
            if *table != TABLE || !k.starts_with(&p) {
                break;
            }
            sum = sum.checked_add(size(k, Some(raw))?).ok_or(INVALID)?;
        }
    }
    sum = sum
        .checked_add(super::super::bmr1::common_tb1::cycle_retained_bytes(state, id, &row.seats, &row.lot_indices)?)
        .ok_or(INVALID)?;
    sum = sum.checked_add(super::super::fast_jobs::retained_bytes(state, id).map_err(|_| INVALID)?).ok_or(INVALID)?;
    sum = sum.checked_add(super::super::fast_vss::retained_bytes(state, id).map_err(|_| INVALID)?).ok_or(INVALID)?;
    sum = sum.checked_add(super::super::natural_target::retained_bytes(state, id).map_err(|_| INVALID)?).ok_or(INVALID)?;
    sum = sum.checked_add(super::super::minimal_review::retained_bytes(state, id).map_err(|_| INVALID)?).ok_or(INVALID)?;
    sum = sum.checked_add(super::super::minimal_review_fee::retained_bytes(state, id).map_err(|_| INVALID)?).ok_or(INVALID)?;
    sum = sum.checked_add(super::protected::retained_bytes(state,id)?).ok_or(INVALID)?;
    Ok(sum)
}
pub(super) fn total(state: &PalwChainStateV2) -> io::Result<u64> {
    state
        .kernel_route
        .as_ref()
        .and_then(|r| r.aux.get(&(TABLE, TOTAL.to_vec())))
        .map(|raw| borsh::from_slice(raw).map_err(|_| invalid("malformed total cycle stock")))
        .transpose()
        .map(|n| n.unwrap_or(0))
}
fn delta_bytes(entries: &[super::super::PalwDeltaEntryV2]) -> Result<i64, PalwStateV2Error> {
    let mut result = 0i128;
    for entry in entries {
        let super::super::PalwDeltaEntryV2::KernelRouteRow { table, key: k, old, new } = entry else { continue };
        if *table == TABLE && owned_key(k) {
            continue;
        }
        result = result.checked_add(i128::from(size(k, new.as_deref())?) - i128::from(size(k, old.as_deref())?)).ok_or(INVALID)?;
    }
    i64::try_from(result).map_err(|_| INVALID)
}
pub(super) fn initialize(builder: &mut TransitionBuilder<'_>, lease: Hash64, start: usize) -> Result<(), PalwStateV2Error> {
    let row = builder.state.fast_cycle_lease(lease).map_err(|_| INVALID)?.ok_or(INVALID)?;
    if builder.state.kernel_route.as_ref().ok_or(INVALID)?.aux.contains_key(&(TABLE, key(STOCK, lease))) {
        return Err(INVALID);
    }
    let growth = u64::try_from(delta_bytes(builder.entries.get(start..).ok_or(INVALID)?)?).map_err(|_| INVALID)?;
    let used = growth.checked_add(size(&key(STOCK, lease), Some(&[0; 16]))?).ok_or(INVALID)?;
    if used < minimum(&row)? || used > row.lease.resources.0[5] {
        return Err(INVALID);
    }
    let total = total(&builder.state).map_err(|_| INVALID)?.checked_add(used).ok_or(INVALID)?;
    builder.write_kernel_row_encoded_v1(TABLE, &key(STOCK, lease), Some(&Stock { initial: used, used }))?;
    builder.write_kernel_row_encoded_v1(TABLE, TOTAL, Some(&total))
}
pub(in crate::palw_state_v2) fn charge_retained_stock(
    builder: &mut TransitionBuilder<'_>,
    lease: Hash64,
    delta: i64,
) -> Result<(), PalwStateV2Error> {
    if delta == 0 {
        return Ok(());
    }
    let row = builder.state.fast_cycle_lease(lease).map_err(|_| INVALID)?.ok_or(INVALID)?;
    let previous = read(&builder.state, lease).map_err(|_| INVALID)?;
    let change = |value: u64| if delta >= 0 { value.checked_add(delta as u64) } else { value.checked_sub(delta.unsigned_abs()) };
    let used = change(previous.used).ok_or(INVALID)?;
    let protected=outstanding(&builder.state, &row).map_err(|_|INVALID)?;
    if used < minimum(&row)? || used.checked_add(protected).is_none_or(|n|n>row.lease.resources.0[5])
        || (row.closed() && delta > 0) {
        return Err(INVALID);
    }
    let total = change(total(&builder.state).map_err(|_| INVALID)?).ok_or(INVALID)?;
    builder.write_kernel_row_encoded_v1(TABLE, &key(STOCK, lease), Some(&Stock { used, ..previous }))?;
    builder.write_kernel_row_encoded_v1(TABLE, TOTAL, Some(&total))
}
pub(in crate::palw_state_v2) fn charge_retained_rows(
    builder: &mut TransitionBuilder<'_>,
    lease: Hash64,
    start_delta_entry: usize,
) -> Result<(), PalwStateV2Error> {
    let delta = delta_bytes(builder.entries.get(start_delta_entry..).ok_or(INVALID)?)?;
    charge_retained_stock(builder, lease, delta)
}
pub(super) fn validate_snapshot(state: &PalwChainStateV2) -> Result<(), PalwStateV2Error> {
    super::protected::validate(state)?;
    let Some(route) = &state.kernel_route else { return Ok(()) };
    let mut sum = 0u64;
    for ((table, k), _) in route.aux.range((TABLE, STOCK.to_vec())..) {
        if *table != TABLE || !k.starts_with(STOCK) {
            break;
        }
        let id = Hash64::from_bytes(k[STOCK.len()..].try_into().map_err(|_| INVALID)?);
        let stored = retained_stock(state, id).map_err(|_| INVALID)?;
        let row = state.fast_cycle_lease(id).map_err(|_| INVALID)?.ok_or(INVALID)?;
        if stored != actual(state, &row)? {
            return Err(INVALID);
        }
        sum = sum.checked_add(stored).ok_or(INVALID)?;
    }
    if total(state).map_err(|_| INVALID)? != sum {
        return Err(INVALID);
    }
    for ((table, k), _) in route.aux.range((TABLE, LEASE.to_vec())..) {
        if *table != TABLE || !k.starts_with(LEASE) {
            break;
        }
        let id = Hash64::from_bytes(k[LEASE.len()..].try_into().map_err(|_| INVALID)?);
        retained_stock(state, id).map_err(|_| INVALID)?;
    }
    Ok(())
}
pub(super) fn check_delta(delta: &super::super::PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
    let mut stock_change = 0i128;
    let mut total_change = 0i128;
    for entry in &delta.entries {
        let super::super::PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = entry else { continue };
        if k == TOTAL {
            let next: u64 = borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_| INVALID)?;
            let before: u64 = old.as_ref().map(|raw| borsh::from_slice(raw)).transpose().map_err(|_| INVALID)?.unwrap_or(0);
            total_change = total_change.checked_add(i128::from(next) - i128::from(before)).ok_or(INVALID)?;
        } else if k.starts_with(STOCK) {
            if k.len() != STOCK.len() + 64 {
                return Err(INVALID);
            }
            let next: Stock = borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_| INVALID)?;
            let before: Option<Stock> = old.as_ref().map(|raw| borsh::from_slice(raw)).transpose().map_err(|_| INVALID)?;
            if next.initial == 0
                || before.is_some_and(|p| p.initial != next.initial || p.used == next.used)
                || before.is_none() && next.initial != next.used
            {
                return Err(INVALID);
            }
            stock_change =
                stock_change.checked_add(i128::from(next.used) - i128::from(before.map_or(0, |p| p.used))).ok_or(INVALID)?;
        }
    }
    if stock_change != total_change {
        return Err(INVALID);
    }
    Ok(())
}
pub(super) fn scan<R: io::Read>(k: &[u8], frame: &mut NativeWireReaderV1<R>) -> Option<io::Result<NativeWireShapeV1>> {
    if k == TOTAL {
        return Some(u64::scan_native_wire_v1(frame));
    }
    if let Some(s) = k.strip_prefix(STOCK) {
        return Some(if s.len() == 64 { Stock::scan_native_wire_v1(frame) } else { Err(invalid("bad stock key")) });
    }
    None
}
crate::palw_native_resource_v1::native_struct!(Stock;initial,used);
crate::palw_native_resource_v1::wire::wire_struct!(Stock;u64,u64);
