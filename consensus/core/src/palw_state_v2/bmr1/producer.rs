//! The producer's fixed reservation is jointly held by the claim and its
//! original budget. A free-prompt Final can precede the last paid quantum.
use super::*;

fn pending_key(bond: PalwBondKeyV2, claim: Hash64) -> Vec<u8> {
    let mut bytes = source_key(bond);
    bytes[0] = b'a';
    bytes.extend_from_slice(claim.as_byte_slice());
    bytes
}

fn due(until: u64, claim: Hash64) -> Vec<u8> {
    let mut bytes = vec![b'Q'];
    bytes.extend_from_slice(&until.to_be_bytes());
    bytes.extend_from_slice(claim.as_byte_slice());
    bytes
}

fn lot(state: &PalwChainStateV2, claim: Hash64, bond: PalwBondKeyV2) -> Result<Option<Lot>, PalwStateV2Error> {
    let Some(route) = &state.kernel_route else { return Ok(None) };
    let Some(raw) = route.aux.get(&(TABLE, Duty::Producer.key(claim, bond))) else { return Ok(None) };
    let invalid = || PalwStateV2Error::DeltaMismatch("invalid BMR1 producer lot pointer");
    let (source, index): (PalwBondKeyV2, u64) = borsh::from_slice(raw).map_err(|_| invalid())?;
    let lot = state.bmr1_lot(source, index).ok_or_else(invalid)?;
    if source != bond || lot.funding != bond || lot.index != index || lot.purpose != Purpose::Mining {
        return Err(invalid());
    }
    Ok(Some(lot))
}

impl PalwChainStateV2 {
    /// Supplemental capital only after the ordinary claim exposure ends.
    /// An active review still holds a principal crossing its budget deadline.
    pub(crate) fn bmr1_producer_tail(&self, bond: PalwBondKeyV2, now: u64) -> Result<u128, PalwStateV2Error> {
        let Some(route) = &self.kernel_route else { return Ok(0) };
        if route.retirement_lots.is_empty() {
            return Ok(0);
        }
        let mut prefix = source_key(bond);
        prefix[0] = b'a';
        let mismatch = PalwStateV2Error::DeltaMismatch;
        route.aux.range((TABLE, prefix.clone())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(&prefix)).try_fold(
            0u128,
            |sum, ((_, k), v)| {
                let id: [u8; 64] = k[69..].try_into().map_err(|_| mismatch("invalid pending producer key"))?;
                let (model, amount): (Hash64, u64) = borsh::from_slice(v).map_err(|_| mismatch("invalid pending producer balance"))?;
                let until: Option<u64> = route.aux_row(TABLE, &key(b'i', &id));
                if until.is_some_and(|d| d <= now) && !self.retirement_review(model).is_some_and(|r| r.active(now)) {
                    return Ok(sum);
                }
                sum.checked_add(amount.into()).ok_or(PalwStateV2Error::Overflow("pending mining principal"))
            },
        )
    }
}

pub(in crate::palw_state_v2) fn principal(
    builder: &mut TransitionBuilder<'_>,
    id: Hash64,
    claim: &PalwClaimStateV2,
    take: bool,
) -> Result<(), PalwStateV2Error> {
    if !builder.extras.private_common_admission {
        return Ok(());
    }
    let formula = builder.params.bond_formula_v2_applies_at(claim.accepted_daa);
    let mut principal = claim.reserved;
    if formula {
        principal = principal.checked_add(claim.rights_reserved).ok_or(PalwStateV2Error::Overflow("mining principal and rights"))?;
    } else if claim.rights_reserved != 0
        && (take
            || builder
                .state
                .kernel_route
                .as_ref()
                .is_some_and(|r| r.aux.contains_key(&(TABLE, Duty::ReceiptRights.key(id, claim.bond)))))
    {
        duty_exposure(builder, Duty::ReceiptRights, id, claim.class_id, claim.bond, claim.rights_reserved, take)?;
    }
    if take {
        return duty_exposure(builder, Duty::Producer, id, claim.class_id, claim.bond, principal, true);
    }
    // Untagged historical claims complete under their original contract.
    let Some(row) = lot(&builder.state, id, claim.bond)? else { return Ok(()) };
    if row.funding != claim.bond
        || row.model != claim.class_id
        || row.purpose != Purpose::Mining
        || u128::from(row.remaining) != principal
    {
        return Err(PalwStateV2Error::DeltaMismatch("BMR1 producer release scope mismatch"));
    }
    let retained = builder.state.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, key(b'i', &id.as_bytes()))))
        || builder.state.bond_budget().and_then(|b| b.claim_row(&id)).is_some_and(|c| c.open && c.liability_sompi > 0);
    if retained {
        return builder.write_kernel_row(
            TABLE,
            pending_key(claim.bond, id),
            Some(borsh::to_vec(&(row.model, row.remaining)).expect("fixed producer balance")),
        );
    }
    duty_exposure(builder, Duty::Producer, id, claim.class_id, claim.bond, principal, false)
}

pub(in crate::palw_state_v2) fn budget_closed(
    builder: &mut TransitionBuilder<'_>,
    id: Hash64,
    bond: PalwBondKeyV2,
    now: u64,
    until: u64,
) -> Result<(), PalwStateV2Error> {
    let Some(row) = lot(&builder.state, id, bond)? else { return Ok(()) };
    let clock = key(b'i', &id.as_bytes());
    if builder.state.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, clock.clone()))) {
        return Ok(()); // Only the original closure sets the clock.
    }
    if until <= now {
        return release_pending(builder, id, bond);
    }
    builder.write_kernel_row(TABLE, clock, Some(borsh::to_vec(&until).expect("fixed horizon")))?;
    builder.write_kernel_row(TABLE, due(until, id), Some(borsh::to_vec(&(row.model, bond)).expect("fixed funding")))
}

pub(in crate::palw_state_v2) fn release_pending(
    builder: &mut TransitionBuilder<'_>,
    id: Hash64,
    bond: PalwBondKeyV2,
) -> Result<(), PalwStateV2Error> {
    let index = pending_key(bond, id);
    let Some((model, amount)) = builder.state.kernel_route.as_ref().and_then(|r| r.aux_row::<(Hash64, u64)>(TABLE, &index)) else {
        return Ok(());
    };
    duty_exposure(builder, Duty::Producer, id, model, bond, amount.into(), false)?;
    builder.write_kernel_row(TABLE, index, None)
}

pub(in crate::palw_state_v2) fn sweep(builder: &mut TransitionBuilder<'_>, now: u64) -> Result<(), PalwStateV2Error> {
    let end = due(now, Hash64::from_bytes([255; 64]));
    let invalid = || PalwStateV2Error::DeltaMismatch("invalid BMR1 producer deadline");
    loop {
        let Some(route) = &builder.state.kernel_route else { return Ok(()) };
        let Some(((_, k), v)) = route.aux.range((TABLE, vec![b'Q'])..=(TABLE, end.clone())).next() else { return Ok(()) };
        let id = Hash64::from_bytes(k.get(9..).and_then(|k| k.try_into().ok()).ok_or_else(invalid)?);
        let (model, bond): (Hash64, PalwBondKeyV2) = borsh::from_slice(v).map_err(|_| invalid())?;
        let clock = key(b'i', &id.as_bytes());
        let until = route.aux_row(TABLE, &clock).ok_or_else(invalid)?;
        if *k != due(until, id) || !lot(&builder.state, id, bond)?.is_some_and(|l| l.funding == bond && l.model == model) {
            return Err(invalid());
        }
        builder.write_kernel_row(TABLE, due(until, id), None)?;
        builder.write_kernel_row(TABLE, clock, None)?;
        release_pending(builder, id, bond)?;
    }
}
