//! Purpose-separated P2 lots backed by the same ordinary committed balance.
//! G14 transfer moves one existing lot into the original claim obligation; it
//! does not reserve another seat or take a second source debit.
use super::*;
use crate::palw_gc2::panel_v2::PanelEnrollmentTermsV2;
use crate::palw_state_v2::gc2_panel_v2::{self as panel, MemberBookingV2};

const INVALID: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("P2 native lot, owner or combined collateral differs");

pub(in crate::palw_state_v2) fn balance_key(bond: PalwBondKeyV2) -> Vec<u8> {
    [panel::HELD, bond.0.transaction_id.as_byte_slice(), &bond.0.index.to_be_bytes()].concat()
}
pub(in crate::palw_state_v2) fn balance(state: &PalwChainStateV2, bond: PalwBondKeyV2) -> Result<u64, PalwStateV2Error> {
    state
        .kernel_route
        .as_ref()
        .and_then(|r| r.aux.get(&(TABLE, balance_key(bond))))
        .map(|raw| borsh::from_slice(raw).map_err(|_| INVALID))
        .transpose()
        .map(|v| v.unwrap_or(0))
}
pub(in crate::palw_state_v2) fn change_balance(
    builder: &mut TransitionBuilder<'_>,
    bond: PalwBondKeyV2,
    take: bool,
    amount: u64,
) -> Result<(), PalwStateV2Error> {
    let old = balance(&builder.state, bond)?;
    let new = if take { old.checked_add(amount) } else { old.checked_sub(amount) }.ok_or(INVALID)?;
    builder.write_kernel_row_encoded_v1(TABLE, &balance_key(bond), (new != 0).then_some(&new))
}
fn pointer_lot(
    state: &PalwChainStateV2,
    duty: Duty,
    id: Hash64,
    bond: PalwBondKeyV2,
    index: u64,
    model: Hash64,
) -> Result<Lot, PalwStateV2Error> {
    let route = state.kernel_route.as_ref().ok_or(INVALID)?;
    let raw = route.aux.get(&(TABLE, duty.key(id, bond))).ok_or(INVALID)?;
    let (actual, owner) = crate::palw_bmr1::duty_pointer(&duty.key(id, bond), raw).map_err(|_| INVALID)?;
    if actual != (bond, index) || owner != (duty.tag(), id) || route.duty_lot_owners.get(&actual) != Some(&owner) {
        return Err(INVALID);
    }
    let lot = state.bmr1_lot_checked_v1(bond, index)?.ok_or(INVALID)?;
    if lot.model != model || lot.purpose != duty.purpose() {
        return Err(INVALID);
    }
    Ok(lot)
}

pub(in crate::palw_state_v2) fn reserve_member(
    builder: &mut TransitionBuilder<'_>,
    scope: Hash64,
    id: Hash64,
    terms: &PanelEnrollmentTermsV2,
    now: u64,
) -> Result<MemberBookingV2, PalwStateV2Error> {
    let total = terms.g14_liability.checked_add(terms.gate_c_capital).ok_or(INVALID)?;
    let profile = builder
        .extras
        .gc2_protocol_profile
        .filter(|p| p.manifest().version == 2 && p.id() == terms.protocol_profile)
        .ok_or(INVALID)?;
    terms.check_profile_positions(profile).map_err(|_| INVALID)?;
    if !builder.extras.private_common_admission
        || total == 0
        || terms.enrollment_id().map_err(|_| INVALID)? != id
        || super::super::gc2_panel_v2::scope(profile.id(), terms.registration_id, terms.exec_slot).map_err(|_| INVALID)? != scope
        || builder.gate_room(&terms.bond, now, PalwRcoreGateV1::Work)? < u128::from(total)
    {
        return Err(INVALID);
    }
    let backing = builder.state.bond(&terms.bond).ok_or(INVALID)?;
    if !palw_bond_may_take_work_v2(backing, builder.params.min_collateral_sompi)
        || !palw_bond_may_judge_class_v2(backing, &terms.model)
    {
        return Err(INVALID);
    }
    let operator = backing.operator_id;
    let first = builder.state.bmr1_source_checked_v1(terms.bond)?.map_or(0, |s| s.sequence).checked_add(1).ok_or(INVALID)?;
    move_hold(builder, terms.model, terms.bond, Purpose::Panel, Duty::Gc2G14.key(id, terms.bond), terms.g14_liability, true)?;
    for position in 0..terms.gate_c_positions {
        let reservation = terms.reservation_slot(position).map_err(|_| INVALID)?;
        let amount = terms.position_liability(position).map_err(|_| INVALID)?;
        move_hold(builder, terms.model, terms.bond, Purpose::GateC, Duty::Gc2GateC.key(reservation, terms.bond), amount, true)?;
    }
    change_balance(builder, terms.bond, true, total)?;
    let result = MemberBookingV2 {
        version: 2,
        panel: id,
        bond: terms.bond,
        operator,
        model: terms.model,
        g14_lot: first,
        gate_c_first_lot: first.checked_add(1).ok_or(INVALID)?,
        gate_c_positions: terms.gate_c_positions,
        g14_capital: terms.g14_liability,
        gate_c_capital: terms.gate_c_capital,
    };
    checked_member(&builder.state, terms, result)?;
    for position in 0..terms.gate_c_positions {
        checked_position(&builder.state, terms, result, position)?;
    }
    Ok(result)
}

pub(in crate::palw_state_v2) fn checked_member(
    state: &PalwChainStateV2,
    terms: &PanelEnrollmentTermsV2,
    member: MemberBookingV2,
) -> Result<Lot, PalwStateV2Error> {
    let backing = state.bond(&terms.bond).ok_or(INVALID)?;
    if member.version != 2
        || member.panel != terms.enrollment_id().map_err(|_| INVALID)?
        || member.bond != terms.bond
        || member.operator != backing.operator_id
        || member.model != terms.model
        || member.g14_capital != terms.g14_liability
        || member.gate_c_capital != terms.gate_c_capital
        || member.gate_c_positions != terms.gate_c_positions
        || member.g14_lot == 0
        || member.g14_lot.checked_add(1) != Some(member.gate_c_first_lot)
    {
        return Err(INVALID);
    }
    let scope = panel::scope(terms.protocol_profile, terms.registration_id, terms.exec_slot).map_err(|_| INVALID)?;
    let claim: Option<Hash64> = state
        .kernel_route
        .as_ref()
        .ok_or(INVALID)?
        .aux
        .get(&(TABLE, panel::member_key(panel::G14_CLAIM, scope, member.panel)))
        .map(|raw| borsh::from_slice(raw).map_err(|_| INVALID))
        .transpose()?;
    let lot = match claim {
        Some(claim) => pointer_lot(state, Duty::Qf1Panel, claim, terms.bond, member.g14_lot, terms.model)?,
        None => pointer_lot(state, Duty::Gc2G14, member.panel, terms.bond, member.g14_lot, terms.model)?,
    };
    if lot.owner != member.operator || !lot.held || lot.remaining > terms.g14_liability {
        return Err(INVALID);
    }
    Ok(lot)
}
pub(in crate::palw_state_v2) fn checked_position(
    state: &PalwChainStateV2,
    terms: &PanelEnrollmentTermsV2,
    member: MemberBookingV2,
    position: u16,
) -> Result<Lot, PalwStateV2Error> {
    if position >= terms.gate_c_positions
        || member.bond != terms.bond
        || member.panel != terms.enrollment_id().map_err(|_| INVALID)?
        || member.gate_c_positions != terms.gate_c_positions
    {
        return Err(INVALID);
    }
    let reservation = terms.reservation_slot(position).map_err(|_| INVALID)?;
    let index = member.gate_c_first_lot.checked_add(u64::from(position)).ok_or(INVALID)?;
    let lot = pointer_lot(state, Duty::Gc2GateC, reservation, terms.bond, index, terms.model)?;
    if lot.owner != member.operator || !lot.held || lot.remaining > terms.position_liability(position).map_err(|_| INVALID)? {
        return Err(INVALID);
    }
    Ok(lot)
}

/// Existing native Original source and single ordinary G14 draw select the
/// prebooked P2 member. Old P1/legacy sources return None without reinterpretation.
pub(in crate::palw_state_v2) fn selected_g14_lot_v2(
    state: &PalwChainStateV2,
    claim: Hash64,
    bond: PalwBondKeyV2,
) -> Result<Option<(Hash64, Hash64, Lot, u64)>, PalwStateV2Error> {
    let route = state.kernel_route.as_ref().ok_or(INVALID)?;
    let Some(source) = super::super::gc2_original_receipt::read_source(route, claim).map_err(|_| INVALID)? else {
        return Ok(None);
    };
    let manifest = state.gc2_protocol_manifest().map_err(|_| INVALID)?.ok_or(INVALID)?;
    if manifest.version != 2 {
        return Ok(None);
    }
    let scope = panel::scope(source.work.protocol_profile, source.work.registration_id, source.work.exec_slot).map_err(|_| INVALID)?;
    let booking: panel::PoolBookingV2 = route
        .aux
        .get(&(TABLE, panel::key(panel::POOL, scope)))
        .map(|raw| borsh::from_slice(raw).map_err(|_| INVALID))
        .transpose()?
        .ok_or(INVALID)?;
    if booking.close.block != source.work.execution_anchor
        || booking.protocol_profile != source.work.protocol_profile
        || booking.reservation != source.reservation
    {
        return Err(INVALID);
    }
    let draw = state.qf1_panel_draw(claim).ok_or(INVALID)?;
    let [actor] = draw.selected.as_slice() else {
        return Err(INVALID);
    };
    let prefix = panel::key(panel::ENROLLMENT, scope);
    let mut selected = None;
    let mut count = 0u32;
    for ((_, key), raw) in
        route.aux.range((TABLE, prefix.clone())..).take_while(|((table, key), _)| *table == TABLE && key.starts_with(&prefix))
    {
        count = count.checked_add(1).filter(|n| *n <= manifest.certification.max_population).ok_or(INVALID)?;
        let opening = panel::PanelEnrollmentOpeningV2::decode(raw).map_err(|_| INVALID)?;
        let terms = &opening.packet.terms;
        if terms.bond != bond {
            continue;
        }
        let id = terms.enrollment_id().map_err(|_| INVALID)?;
        if key != &panel::member_key(panel::ENROLLMENT, scope, id)
            || crate::palw_tb1::panel_reply_carrier::actor_id(&libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey::new(
                terms.worker_key,
            )) != *actor
        {
            return Err(INVALID);
        }
        let member: MemberBookingV2 = route
            .aux
            .get(&(TABLE, panel::member_key(panel::MEMBER, scope, id)))
            .map(|raw| borsh::from_slice(raw).map_err(|_| INVALID))
            .transpose()?
            .ok_or(INVALID)?;
        let lot = checked_member(state, terms, member)?;
        if selected.replace((scope, id, lot, terms.retention_until_daa)).is_some() {
            return Err(INVALID);
        }
    }
    if count != booking.member_count {
        return Err(INVALID);
    }
    selected.map(Some).ok_or(INVALID)
}

/// Return true only after transferring this exact prebooked G14 lot. The caller
/// journals the existing QF1 contract and adds its ordinary QF1 balance next.
/// The total committed principal is therefore unchanged across the transfer.
pub(in crate::palw_state_v2) fn transfer_g14_v2(
    builder: &mut TransitionBuilder<'_>,
    claim: Hash64,
    bond: PalwBondKeyV2,
    index: u64,
    model: Hash64,
    amount: u64,
    until_exclusive: u64,
) -> Result<bool, PalwStateV2Error> {
    let Some((scope, panel_id, lot, retention)) = selected_g14_lot_v2(&builder.state, claim, bond)? else {
        return Ok(false);
    };
    let route = builder.state.kernel_route.as_ref().ok_or(INVALID)?;
    let assignment = panel::member_key(panel::G14_CLAIM, scope, panel_id);
    if lot.index != index
        || lot.model != model
        || lot.remaining != amount
        || !lot.held
        || until_exclusive > retention
        || route.aux.contains_key(&(TABLE, assignment.clone()))
        || route.aux.contains_key(&(TABLE, Duty::Qf1Panel.key(claim, bond)))
    {
        return Err(INVALID);
    }
    // Unlink before relinking: the ordinary reverse owner index rejects two
    // simultaneous owners for one lot and is restored by the same undo delta.
    builder.write_kernel_row(TABLE, Duty::Gc2G14.key(panel_id, bond), None)?;
    builder.write_kernel_row_encoded_v1(TABLE, &Duty::Qf1Panel.key(claim, bond), Some(&(bond, index)))?;
    builder.write_kernel_row_encoded_v1(TABLE, &assignment, Some(&claim))?;
    change_balance(builder, bond, false, amount)?;
    Ok(true)
}

pub(in crate::palw_state_v2) fn under_review(state: &PalwChainStateV2, model: Hash64) -> bool {
    review_hold::scheduled_case(state, model).is_some()
}

pub(in crate::palw_state_v2) fn release_member(
    builder: &mut TransitionBuilder<'_>,
    scope: Hash64,
    terms: &PanelEnrollmentTermsV2,
    member: MemberBookingV2,
    original: Option<Hash64>,
) -> Result<(), PalwStateV2Error> {
    let assignment = panel::member_key(panel::G14_CLAIM, scope, member.panel);
    let transferred: Option<Hash64> = builder
        .state
        .kernel_route
        .as_ref()
        .ok_or(INVALID)?
        .aux
        .get(&(TABLE, assignment.clone()))
        .map(|raw| borsh::from_slice(raw).map_err(|_| INVALID))
        .transpose()?;
    let mut freed = 0u64;
    if let Some(claim) = transferred {
        if Some(claim) != original {
            return Err(INVALID);
        }
        // The ordinary QF1 duty owner now exclusively controls this lot.
        builder.write_kernel_row(TABLE, assignment, None)?;
    } else {
        let lot = checked_member(&builder.state, terms, member)?;
        if lot.remaining != terms.g14_liability {
            return Err(INVALID);
        }
        move_hold(builder, terms.model, terms.bond, Purpose::Panel, Duty::Gc2G14.key(member.panel, terms.bond), lot.remaining, false)?;
        freed = lot.remaining;
    }
    for i in 0..terms.gate_c_positions {
        let lot = checked_position(&builder.state, terms, member, i)?;
        let debit = panel::position_debit(builder.state.kernel_route.as_ref().ok_or(INVALID)?, original, member.panel, i)
            .map_err(|_| INVALID)?;
        if lot.remaining.checked_add(debit) != Some(terms.position_liability(i).map_err(|_| INVALID)?) {
            return Err(INVALID);
        }
        let id = terms.reservation_slot(i).map_err(|_| INVALID)?;
        let pointer = Duty::Gc2GateC.key(id, terms.bond);
        if lot.remaining == 0 {
            if debit == 0 || !lot.held {
                return Err(INVALID);
            }
            builder.write_kernel_row_encoded_v1(
                TABLE,
                &lot_key(terms.bond, lot.index),
                Some(&Lot { held: false, sequence: lot.sequence.checked_add(1).ok_or(INVALID)?, ..lot }),
            )?;
            builder.write_kernel_row(TABLE, pointer, None)?;
        } else {
            move_hold(builder, terms.model, terms.bond, Purpose::GateC, pointer, lot.remaining, false)?;
        }
        freed = freed.checked_add(lot.remaining).ok_or(INVALID)?;
    }
    change_balance(builder, terms.bond, false, freed)
}

fn restored_lot(route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1, bond: PalwBondKeyV2, index: u64) -> std::io::Result<Lot> {
    route.aux.get(&(TABLE, lot_key(bond, index))).ok_or(std::io::ErrorKind::InvalidData.into()).and_then(|v| borsh::from_slice(v))
}
pub(in crate::palw_state_v2) fn restore_pointer_count(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
) -> std::io::Result<u64> {
    let mut n = 0u64;
    for tag in [Duty::Gc2G14.tag(), Duty::Gc2GateC.tag()] {
        let prefix = vec![b'K', tag];
        for ((_, k), v) in route.aux.range((TABLE, prefix.clone())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(&prefix)) {
            if !crate::palw_bmr1::is_duty_pointer(TABLE, k) {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            let (lot, owner) = crate::palw_bmr1::duty_pointer(k, v)?;
            if route.duty_lot_owners.get(&lot) != Some(&owner) {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            n = n.checked_add(1).ok_or(std::io::ErrorKind::InvalidData)?;
        }
    }
    Ok(n)
}
pub(in crate::palw_state_v2) fn restore_balance(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    bond: PalwBondKeyV2,
    declared: u64,
) -> std::io::Result<()> {
    let mut actual = 0u64;
    for (&(_, idx), &(tag, _)) in route.duty_lot_owners.range((bond, 0)..=(bond, u64::MAX)) {
        if tag == Duty::Gc2G14.tag() || tag == Duty::Gc2GateC.tag() {
            actual = actual.checked_add(restored_lot(route, bond, idx)?.remaining).ok_or(std::io::ErrorKind::InvalidData)?;
        }
    }
    if declared == 0 || actual != declared {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(())
}
pub(in crate::palw_state_v2) fn restore_member(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    scope: Hash64,
    terms: &PanelEnrollmentTermsV2,
    m: MemberBookingV2,
    claim: Option<Hash64>,
) -> std::io::Result<u64> {
    let invalid = std::io::ErrorKind::InvalidData;
    let source: Source = route.aux_row(TABLE, &source_key(m.bond)).ok_or(invalid)?;
    if source.owner != m.operator || source.funding != m.bond {
        return Err(invalid.into());
    }
    let check = |d: Duty, id: Hash64, idx: u64, amount: u64| -> std::io::Result<()> {
        if amount > 0 && route.aux_row::<u64>(TABLE, &balance_key(m.bond)).unwrap_or(0) == 0 {
            return Err(invalid.into());
        }
        let raw = route.aux.get(&(TABLE, d.key(id, m.bond))).ok_or(invalid)?;
        let (lot_id, owner) = crate::palw_bmr1::duty_pointer(&d.key(id, m.bond), raw)?;
        let lot = restored_lot(route, m.bond, idx)?;
        if lot_id != (m.bond, idx)
            || owner != (d.tag(), id)
            || route.duty_lot_owners.get(&lot_id) != Some(&owner)
            || !lot.held
            || lot.purpose != d.purpose()
            || lot.index != idx
            || lot.funding != m.bond
            || lot.owner != m.operator
            || lot.model != m.model
            || lot.remaining != amount
            || source.sequence < idx
        {
            return Err(invalid.into());
        }
        Ok(())
    };
    let mut n = u64::from(terms.gate_c_positions);
    let transferred: Option<Hash64> =
        route.aux.get(&(TABLE, panel::member_key(panel::G14_CLAIM, scope, m.panel))).map(|r| borsh::from_slice(r)).transpose()?;
    if transferred.is_none() {
        check(Duty::Gc2G14, m.panel, m.g14_lot, terms.g14_liability)?;
        n += 1;
    } else {
        let lot = restored_lot(route, m.bond, m.g14_lot)?;
        if lot.purpose != Purpose::Panel
            || lot.owner != m.operator
            || lot.model != m.model
            || lot.funding != m.bond
            || lot.index != m.g14_lot
            || lot.remaining > terms.g14_liability
            || (lot.held
                && route.duty_lot_owners.get(&(m.bond, m.g14_lot))
                    != transferred.as_ref().map(|claim| (Duty::Qf1Panel.tag(), *claim)).as_ref())
        {
            return Err(invalid.into());
        }
    }
    for i in 0..terms.gate_c_positions {
        let index = m.gate_c_first_lot.checked_add(u64::from(i)).ok_or(invalid)?;
        let debit = panel::position_debit(route, claim, m.panel, i)?;
        check(Duty::Gc2GateC, terms.reservation_slot(i)?, index, terms.position_liability(i)?.checked_sub(debit).ok_or(invalid)?)?;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};
    use crate::palw_state_v2::{PalwStateDeltaV2, apply_delta_v2, revert_delta_v2};
    #[test]
    fn p2_combined_source_holds_exact_positions_and_releases_without_touching_an_older_owner() {
        let h = Hash64::from_u64_word;
        let p = crate::palw_gc2::profile::fixture_profile_p2(h(1));
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let mut extras = PalwTransitionExtrasV1::default();
        extras.gc2_protocol_profile = Some(p);
        extras.private_common_admission = true;
        let mut parent = PalwChainStateV2::genesis();
        parent.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(2), h(3)), None, Default::default()));
        let mut b = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
        let bond = PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(4), 0));
        let model = h(6);
        b.write_bond(
            bond,
            Some(PalwBondStateV2 {
                pubkey: vec![],
                operator_id: h(7),
                collateral: 1_000_000,
                slashed: 0,
                status: PalwBondStatusV2::Active,
                registered_daa: 0,
                payout_payload: h(8),
                capable_classes: [model].into_iter().collect(),
            }),
        )
        .unwrap();
        let old = Duty::Qf1Panel.key(h(19), bond);
        move_hold(&mut b, model, bond, Purpose::Panel, old.clone(), 29, true).unwrap();
        let t = PanelEnrollmentTermsV2 {
            version: 2,
            protocol_profile: p.id(),
            registration_id: h(11),
            exec_slot: 1,
            model,
            bond,
            worker_key: [8; 2592],
            role_generation: 1,
            gate_c_capital: 403,
            g14_liability: 40,
            not_before_daa: 10,
            until_daa_exclusive: 20,
            retention_until_daa: 30,
            resource_envelope: h(12),
            gate_c_positions: 4,
        };
        let scope = panel::scope(p.id(), t.registration_id, t.exec_slot).unwrap();
        let m = reserve_member(&mut b, scope, t.enrollment_id().unwrap(), &t, 12).unwrap();
        assert_eq!((m.g14_lot, m.gate_c_first_lot), (2, 3));
        assert_eq!(balance(&b.state, bond).unwrap(), 443);
        assert_eq!(
            (0..4).map(|i| checked_position(&b.state, &t, m, i).unwrap().remaining).collect::<Vec<_>>(),
            vec![101, 101, 101, 100]
        );
        let route = b.state.kernel_route.as_ref().unwrap();
        assert_eq!(restore_member(route, scope, &t, m, None).unwrap(), 5);
        assert_eq!(restore_pointer_count(route).unwrap(), 5);
        assert!(restore_balance(route, bond, 442).is_err());
        restore_balance(route, bond, 443).unwrap();
        assert!(reserve_member(&mut b, scope, t.enrollment_id().unwrap(), &t, 12).is_err());
        assert_eq!(balance(&b.state, bond).unwrap(), 443);
        release_member(&mut b, scope, &t, m, None).unwrap();
        assert_eq!(balance(&b.state, bond).unwrap(), 0);
        let source = b.state.bmr1_source(bond).unwrap();
        assert_eq!((source.sequence, source.reserved), (6, 29));
        assert!(b.state.bmr1_lot(bond, 1).unwrap().held);
        for i in 2..=6 {
            assert!(!b.state.bmr1_lot(bond, i).unwrap().held);
        }
        let point = PalwBlockContextV2 { block: h(16), daa_score: 32, blue_score: 32, subsidy: 0 };
        let delta = PalwStateDeltaV2 { point, entries: b.entries };
        let state = apply_delta_v2(&parent, &delta, &params).unwrap();
        assert_eq!(state.bmr1_source(bond).unwrap(), source);
        assert_eq!(revert_delta_v2(&state, &delta, &params).unwrap().kernel_route, parent.kernel_route);
    }
}
