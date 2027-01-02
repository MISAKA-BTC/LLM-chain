//! Shared-bond duties for a verified independent ROLE assignment. Only native
//! selection may bind the four seats. No holder lease transaction is involved.
use super::*;
mod release_v2;
pub(in crate::palw_state_v2) use release_v2::{DUE_V2, VERSION_V2, finish_delta, validate_restored_state, validate_snapshot};

pub(in crate::palw_state_v2) const ASSIGNMENT: &[u8] = b"TB1/common-service/v1/";
pub(in crate::palw_state_v2) const DUE: &[u8] = b"TB1/common-service-due/v1/";
pub(in crate::palw_state_v2) const OPEN_CASE: &[u8] = b"TB1/common-service-case/v1/";
const INVALID: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("inconsistent TB1 common service duty");

#[derive(Clone, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct CommonServiceDuty {
    pub seats: [(Hash64, PalwBondKeyV2); 4],
    pub service_until_exclusive: u64,
    pub evidence_until_exclusive: u64,
    pub exposure_sompi: u64,
}

fn due(v2: bool, end: u64, id: Hash64, seat: u8) -> Vec<u8> {
    [if v2 { DUE_V2 } else { DUE }, &end.to_be_bytes(), id.as_byte_slice(), &[seat]].concat()
}

impl PalwChainStateV2 {
    pub fn tb1_common_service_duty(&self, id: Hash64) -> Result<Option<CommonServiceDuty>, PalwStateV2Error> {
        let key = [ASSIGNMENT, id.as_byte_slice()].concat();
        self.kernel_route
            .as_ref()
            .and_then(|route| route.aux.get(&(TABLE, key)))
            .map(|raw| borsh::from_slice(raw).map_err(|_| INVALID))
            .transpose()
    }

    /// A past cohort can still serve its original close while the selected
    /// operator's service lot and underlying UTXO fully cover the obligation.
    pub fn tb1_mining_duty_backed(
        &self,
        id: Hash64,
        seat: usize,
        daa: u64,
        mut unspent: impl FnMut(&crate::tx::TransactionOutpoint) -> Option<u64>,
    ) -> Result<bool, PalwStateV2Error> {
        let Some(duty) = self.tb1_common_service_duty(id)? else { return Ok(false) };
        let Some(&(owner, key)) = duty.seats.get(seat) else { return Ok(false) };
        if daa >= duty.service_until_exclusive || duty.exposure_sompi == 0 {
            return Ok(false);
        }
        let Some(route) = &self.kernel_route else { return Ok(false) };
        let Some((funding, index)) = route.aux_row::<(PalwBondKeyV2, u64)>(TABLE, &Duty::CommonService.key(id, key)) else {
            return Ok(false);
        };
        let (Some(bond), Some(lot), Some(source)) = (self.bond(&key), self.bmr1_lot(key, index), self.bmr1_source(key)) else {
            return Ok(false);
        };
        Ok(funding == key
            && bond.operator_id == owner
            && source.funding == key
            && source.owner == owner
            && lot.funding == key
            && lot.owner == owner
            && lot.model == id
            && lot.index == index
            && lot.held
            && lot.purpose == Purpose::CommonService
            && lot.remaining == duty.exposure_sompi
            && source.sequence >= index
            && source.reserved >= lot.remaining
            && source.reserved <= bond.collateral
            && unspent(&key.0).is_some_and(|amount| amount >= bond.collateral))
    }

    /// The shared court can authorize recovery only against the selected
    /// signer's still-held service lot, preserving other liabilities.
    pub fn tb1_common_court_lot(&self, id: Hash64, seat: u8, case: Hash64) -> Result<Option<CourtLot>, PalwStateV2Error> {
        let Some(duty) = self.tb1_common_service_duty(id)? else { return Ok(None) };
        let Some(&(operator, bond)) = duty.seats.get(usize::from(seat)) else { return Ok(None) };
        let case_key = [OPEN_CASE, id.as_byte_slice(), &[seat], case.as_byte_slice()].concat();
        let route = self.kernel_route.as_ref().ok_or(INVALID)?;
        let Some(raw) = route.aux.get(&(TABLE, case_key)) else { return Ok(None) };
        if borsh::from_slice::<Hash64>(raw).map_err(|_| INVALID)? != case {
            return Err(INVALID);
        }
        let (funding, index): (PalwBondKeyV2, u64) = route.aux_row(TABLE, &Duty::CommonService.key(id, bond)).ok_or(INVALID)?;
        let lot = self.bmr1_lot(bond, index).ok_or(INVALID)?;
        if funding != bond
            || lot.funding != funding
            || lot.index != index
            || lot.owner != operator
            || lot.model != id
            || lot.purpose != Purpose::CommonService
            || !lot.held
            || lot.remaining > duty.exposure_sompi
        {
            return Err(INVALID);
        }
        Ok(Some(CourtLot { duty: Duty::CommonService, bond, index, maximum: lot.remaining }))
    }
}

pub(in crate::palw_state_v2) fn bind(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    id: Hash64,
    seats: &[(Hash64, PalwBondKeyV2); 4],
    service_until_exclusive: u64,
    evidence_until_exclusive: u64,
    exposure_sompi: u64,
) -> Result<(), PalwStateV2Error> {
    if id == Hash64::default()
        || point.daa_score >= service_until_exclusive
        || service_until_exclusive > evidence_until_exclusive
        || exposure_sompi == 0
        || builder.state.tb1_common_service_duty(id)?.is_some()
    {
        return Err(INVALID);
    }
    for (i, &(owner, bond)) in seats.iter().enumerate() {
        let backing = builder.state.bond(&bond).ok_or(INVALID)?;
        if owner == Hash64::default()
            || backing.operator_id != owner
            || seats[..i].iter().any(|&(prev_owner, prev_bond)| owner == prev_owner || bond == prev_bond)
            || !palw_bond_may_take_work_v2(backing, builder.params.min_collateral_sompi)
            || builder.gate_room(&bond, point.daa_score, PalwRcoreGateV1::Work)? < u128::from(exposure_sompi)
        {
            return Err(INVALID);
        }
    }
    super::qf1::bind_service(builder, id, point.daa_score)?;
    for &(_, bond) in seats {
        reserve_service_seat(builder, id, bond, exposure_sompi)?;
    }
    let duty = CommonServiceDuty { seats: *seats, service_until_exclusive, evidence_until_exclusive, exposure_sompi };
    builder.write_kernel_row_encoded_v1(TABLE, &[ASSIGNMENT, id.as_byte_slice()].concat(), Some(&duty))?;
    let v2 = builder.extras.common_role_release_v2;
    if v2 {
        release_v2::record(builder, id, point.daa_score, &duty)?;
    }
    for seat in 0..4 {
        builder.write_kernel_row_encoded_v1(TABLE, &due(v2, evidence_until_exclusive, id, seat), Some(&(id, seat)))?;
    }
    Ok(())
}

/// Called only on verified native Court opening or terminal transitions.
/// Multiple timely cases keep just their own seat's reservation outstanding.
pub(in crate::palw_state_v2) fn evidence_case(
    builder: &mut TransitionBuilder<'_>,
    daa: u64,
    id: Hash64,
    seat: u8,
    case: Hash64,
    open: bool,
) -> Result<(), PalwStateV2Error> {
    let duty = builder.state.tb1_common_service_duty(id)?.ok_or(INVALID)?;
    if seat >= 4 || case == Hash64::default() || (open && daa >= duty.evidence_until_exclusive) {
        return Err(INVALID);
    }
    let prefix = [OPEN_CASE, id.as_byte_slice(), &[seat]].concat();
    let key = [prefix.as_slice(), case.as_byte_slice()].concat();
    let route = builder.state.kernel_route.as_ref().ok_or(INVALID)?;
    if route.aux.contains_key(&(TABLE, key.clone())) == open {
        return Err(INVALID);
    }
    let v2 = release_v2::case_namespace(route, id, seat, duty.evidence_until_exclusive, builder.extras.common_role_release_v2)?;
    let index_key = due(v2, duty.evidence_until_exclusive, id, seat);
    builder.write_kernel_row_encoded_v1(TABLE, &key, open.then_some(&case))?;
    if open {
        builder.write_kernel_row(TABLE, index_key, None)
    } else {
        let outstanding = builder
            .state
            .kernel_route
            .as_ref()
            .ok_or(INVALID)?
            .aux
            .range((TABLE, prefix.clone())..)
            .next()
            .is_some_and(|((table, k), _)| *table == TABLE && k.starts_with(&prefix));
        if !outstanding {
            builder.write_kernel_row_encoded_v1(TABLE, &index_key, Some(&(id, seat)))?;
        }
        Ok(())
    }
}

/// Drain up to one roster per transition. Open cases are absent from the
/// release queue. Each frozen row remains available for historical replay.
pub(in crate::palw_state_v2) fn sweep(builder: &mut TransitionBuilder<'_>, daa: u64) -> Result<(), PalwStateV2Error> {
    let v2 = builder.extras.common_role_release_v2;
    let end = due(v2, daa, Hash64::from_bytes([255; 64]), u8::MAX);
    let mut start = if v2 { DUE_V2 } else { DUE }.to_vec();
    for _ in 0..4 {
        let Some(route) = builder.state.kernel_route.as_ref() else { return Ok(()) };
        let Some(((_, key), value)) = route.aux.range((TABLE, start.clone())..=(TABLE, end.clone())).next() else { return Ok(()) };
        let (id, seat) = borsh::from_slice(value).map_err(|_| INVALID)?;
        let duty = builder.state.tb1_common_service_duty(id)?.ok_or(INVALID)?;
        let index_key = due(v2, duty.evidence_until_exclusive, id, seat);
        if *key != index_key || daa < duty.evidence_until_exclusive {
            return Err(INVALID);
        }
        let &(operator, bond) = duty.seats.get(usize::from(seat)).ok_or(INVALID)?;
        let remaining = if v2 {
            match release_v2::release_amount(&builder.state, id, seat, daa)? {
                Some(amount) => amount,
                None => {
                    // Keep the original queue row while an associated supply
                    // duty remains open. Inspect at most four rows in this block.
                    start = index_key;
                    start.push(0);
                    continue;
                }
            }
        } else {
            let offence = crate::palw_tb1::release_batch_carrier::common_conflict::offence_id(id, seat);
            let debit = builder.state.qf1_bmr1_recovery(offence).map_or(0, |receipt| receipt.principal_debit);
            duty.exposure_sompi.checked_sub(debit).ok_or(INVALID)?
        };
        let filing = [super::super::qf1_terminal_court::COMMON_CONFLICT_FILING, id.as_byte_slice(), &[seat]].concat();
        if let Some(raw) = route.aux.get(&(TABLE, filing.clone())) {
            let (tx, payload): (Hash64, Vec<u8>) = borsh::from_slice(raw).map_err(|_| INVALID)?;
            if !payload.starts_with(crate::palw_tb1::release_batch_carrier::common_conflict::TAG)
                || payload.len() > crate::palw_tb1::release_batch_carrier::common_conflict::MAX_PAYLOAD
                || builder.state.tb1_common_release_conflict(id, seat).map_err(|_| INVALID)?.is_none()
            {
                return Err(INVALID);
            }
            // Keep the filing transaction reference after the seat's final case
            // and evidence window close. The write participates in branch undo.
            builder.write_kernel_row_encoded_v1(TABLE, &filing, Some(&(tx, Vec::<u8>::new())))?;
        }
        release_service_seat(builder, id, operator, bond, remaining)?;
        builder.write_kernel_row(TABLE, index_key, None)?;
    }
    Ok(())
}

impl PalwChainStateV2 {
    pub(in crate::palw_state_v2) fn gc2_held_service_lot(&self, id: Hash64, bond: PalwBondKeyV2) -> Option<Lot> {
        let route = self.kernel_route.as_ref()?;
        let (funding, index): (PalwBondKeyV2, u64) = route.aux_row(TABLE, &Duty::CommonService.key(id, bond))?;
        let lot = self.bmr1_lot(funding, index)?;
        let source = self.bmr1_source(funding)?;
        let backing = self.bond(&funding)?;
        (funding == bond
            && lot.funding == bond
            && lot.index == index
            && lot.model == id
            && lot.purpose == Purpose::CommonService
            && lot.held
            && lot.owner == source.owner
            && lot.owner == backing.operator_id
            && source.funding == bond
            && source.sequence >= index
            && source.reserved >= lot.remaining)
            .then_some(lot)
    }
}

pub(in crate::palw_state_v2) fn reserve_service_seat(
    builder: &mut TransitionBuilder<'_>,
    id: Hash64,
    bond: PalwBondKeyV2,
    exposure: u64,
) -> Result<(), PalwStateV2Error> {
    let total = builder.state.tb1_holder_balance(bond)?.checked_add(exposure).ok_or(INVALID)?;
    move_hold(builder, id, bond, Purpose::CommonService, Duty::CommonService.key(id, bond), exposure, true)?;
    builder.write_kernel_row_encoded_v1(TABLE, &holder_lease_balance_key(bond), Some(&total))
}

/// Bounded snapshot check for the original four PLAN3 service positions.
pub(in crate::palw_state_v2) fn gc2_closed_service_lot(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    id: Hash64,
    bond: PalwBondKeyV2,
    owner: Hash64,
    index: u64,
) -> bool {
    route.aux_row::<Lot>(TABLE, &lot_key(bond, index)).is_some_and(|lot| {
        lot.funding == bond
            && lot.owner == owner
            && lot.index == index
            && lot.model == id
            && lot.purpose == Purpose::CommonService
            && !lot.held
            && lot.remaining == 0
            && lot.liability_until.is_none()
    }) && !route.aux.contains_key(&(TABLE, Duty::CommonService.key(id, bond)))
}
pub(in crate::palw_state_v2) fn release_service_seat(
    builder: &mut TransitionBuilder<'_>,
    id: Hash64,
    operator: Hash64,
    bond: PalwBondKeyV2,
    exposure: u64,
) -> Result<(), PalwStateV2Error> {
    let route = builder.state.kernel_route.as_ref().ok_or(INVALID)?;
    let pointer = Duty::CommonService.key(id, bond);
    let (funding, index): (PalwBondKeyV2, u64) = route.aux_row(TABLE, &pointer).ok_or(INVALID)?;
    let lot = builder.state.bmr1_lot(bond, index).ok_or(INVALID)?;
    if funding != bond || lot.owner != operator || !lot.held || lot.purpose != Purpose::CommonService || lot.model != id {
        return Err(INVALID);
    }
    let total = builder.state.tb1_holder_balance(bond)?.checked_sub(exposure).ok_or(INVALID)?;
    if lot.remaining == 0 {
        // Collection already debited the source. Clear its obligation and
        // ownership index without asking the ledger to debit zero again.
        let mut closed = lot;
        closed.held = false;
        closed.sequence = closed.sequence.checked_add(1).ok_or(INVALID)?;
        builder.write_kernel_row_encoded_v1(TABLE, &lot_key(bond, index), Some(&closed))?;
        builder.write_kernel_row(TABLE, pointer, None)?;
    } else {
        move_hold(builder, id, bond, Purpose::CommonService, pointer, lot.remaining, false)?;
    }
    builder.write_kernel_row_encoded_v1(TABLE, &holder_lease_balance_key(bond), (total != 0).then_some(&total))?;
    Ok(())
}

/// Exact retained rows owned by a new cycle service reservation. Existing
/// source balances belong to their original source and have fixed-width value
/// updates; each new duty owns its own immutable lot and live duty pointer.
pub(in crate::palw_state_v2) fn cycle_retained_bytes(
    state: &PalwChainStateV2,
    id: Hash64,
    seats: &[(Hash64, PalwBondKeyV2); 4],
    indices: &[u64; 4],
) -> Result<u64, PalwStateV2Error> {
    let route = state.kernel_route.as_ref().ok_or(INVALID)?;
    let mut total = 0u64;
    for ((_, bond), index) in seats.iter().zip(indices) {
        for key in [lot_key(*bond, *index), Duty::CommonService.key(id, *bond)] {
            if let Some(raw) = route.aux.get(&(TABLE, key.clone())) {
                let bytes = u64::try_from(key.len())
                    .ok()
                    .and_then(|n| n.checked_add(raw.len() as u64))
                    .and_then(|n| n.checked_add(9))
                    .ok_or(INVALID)?;
                total = total.checked_add(bytes).ok_or(INVALID)?;
            }
        }
        let lot = state.bmr1_lot(*bond, *index).ok_or(INVALID)?;
        if lot.model != id || lot.funding != *bond || lot.purpose != Purpose::CommonService {
            return Err(INVALID);
        }
    }
    Ok(total)
}
