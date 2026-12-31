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
    if source != bond
        || lot.funding != bond
        || lot.index != index
        || lot.purpose != Purpose::Mining
        || route.duty_lot_owners.get(&(source, index)) != Some(&(Duty::Producer.tag(), claim))
        || state.bmr1_source(bond).is_none_or(|row| row.funding != bond || row.owner != lot.owner)
        || state.bond(&bond).is_none_or(|row| row.operator_id != lot.owner)
    {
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
            formula::supplement(self, bond, now)?,
            |sum, ((_, k), v)| {
                let id: [u8; 64] = k[69..].try_into().map_err(|_| mismatch("invalid pending producer key"))?;
                let (model, amount): (Hash64, u64) = borsh::from_slice(v).map_err(|_| mismatch("invalid pending producer balance"))?;
                let until: Option<u64> = route.aux_row(TABLE, &key(b'i', &id));
                if self.bmr1_retirement(model).is_some() {
                    return Ok(sum);
                }
                if until.is_some_and(|d| d <= now) && !self.retirement_review(model).is_some_and(|r| r.active(now)) {
                    return Ok(sum);
                }
                sum.checked_add(amount.into()).ok_or(PalwStateV2Error::Overflow("pending mining principal"))
            },
        )
    }
}

/// Before formula pricing the variable escrow is held solely by the claim.
/// Keep the last index across a licence release so a rebound can restore a
/// still-frozen lot, and historical claims never acquire a retrospective tag.
fn escrow_amount(builder: &TransitionBuilder<'_>, claim: &PalwClaimStateV2) -> u128 {
    if claim.rcore.escrow_released {
        0
    } else {
        builder.params.claim_escrow_term_v2(claim.accepted_daa, claim.escrowed_reward, &claim.class_id)
    }
}

pub(in crate::palw_state_v2) fn move_escrow(
    builder: &mut TransitionBuilder<'_>,
    id: Hash64,
    before: Option<&PalwClaimStateV2>,
    after: Option<&PalwClaimStateV2>,
) -> Result<(), PalwStateV2Error> {
    let claim = before.or(after).expect("claim lifecycle edge");
    if !builder.extras.private_common_admission {
        return Ok(());
    }
    if builder.state.bmr1_retirement(claim.class_id).is_some() {
        if before.is_none() {
            return Err(PalwStateV2Error::DeltaMismatch("new producer escrow after retirement"));
        }
        // Existing claims can finish their Court and retention lifecycle.
        // Their retired escrow cannot be reattached by a later claim edge.
        if after.is_none() {
            builder.write_kernel_row(TABLE, key(b'x', &id.as_bytes()), None)?;
            builder.write_kernel_row(TABLE, Duty::Escrow.key(id, claim.bond), None)?;
        }
        return Ok(());
    }
    if builder.params.bond_formula_v2_applies_at(claim.accepted_daa) {
        let amount =
            |c: &PalwClaimStateV2| u64::try_from(escrow_amount(builder, c)).map_err(|_| PalwStateV2Error::Overflow("priced escrow"));
        let old = before.map(amount).transpose()?;
        let new = after.map(amount).transpose()?;
        return formula::claim_change(builder, claim.bond, id, claim.class_id, old, new);
    }
    let marker = key(b'x', &id.as_bytes());
    let index: Option<u64> = builder
        .state
        .kernel_route
        .as_ref()
        .and_then(|route| route.aux.get(&(TABLE, marker.clone())))
        .map(|raw| borsh::from_slice(raw).map_err(|_| PalwStateV2Error::DeltaMismatch("invalid BMR1 escrow marker")))
        .transpose()?;
    let old = before.map_or(0, |c| escrow_amount(builder, c));
    let new = after.map_or(0, |c| escrow_amount(builder, c));
    if before.is_some() && index.is_none() {
        // Escrow opened before common admission has no lot. A reservation that
        // should have opened one cannot disappear on release.
        if super::duty_pointer_present(&builder.state, Duty::Escrow, id, claim.bond)
            || old > 0 && super::bmr1_reservation_required_v1(builder.extras, Some(claim.accepted_daa))
        {
            return Err(PalwStateV2Error::DeltaMismatch("BMR1 missing escrow marker"));
        }
        if !super::bmr1_reservation_required_v1(builder.extras, Some(claim.accepted_daa)) {
            return Ok(());
        }
    }
    if old != new {
        if old > 0 {
            duty_exposure(builder, Duty::Escrow, id, claim.class_id, claim.bond, old, false)?;
        }
        if new > 0 {
            let pointer = Duty::Escrow.key(id, claim.bond);
            let frozen = index.and_then(|n| builder.state.bmr1_lot(claim.bond, n)).filter(|l| !l.held && l.remaining > 0);
            if let Some(lot) = frozen {
                let case = review_hold::scheduled_case(&builder.state, claim.class_id)
                    .ok_or(PalwStateV2Error::DeltaMismatch("detached escrow outside review"))?;
                if lot.model != claim.class_id || lot.purpose != Purpose::Mining || u128::from(lot.remaining) != new {
                    return Err(PalwStateV2Error::DeltaMismatch("changed frozen escrow"));
                }
                let restored = review_hold::reattach(builder, case, lot)?;
                builder.write_kernel_row(TABLE, lot_key(claim.bond, lot.index), Some(borsh::to_vec(&restored).expect("fixed lot")))?;
                builder.write_kernel_row(TABLE, pointer, Some(borsh::to_vec(&(claim.bond, lot.index)).expect("fixed lot pointer")))?;
            } else {
                duty_exposure(builder, Duty::Escrow, id, claim.class_id, claim.bond, new, true)?;
                let (_, n): (PalwBondKeyV2, u64) = builder
                    .state
                    .kernel_route
                    .as_ref()
                    .and_then(|r| r.aux_row(TABLE, &pointer))
                    .ok_or(PalwStateV2Error::DeltaMismatch("missing escrow lot"))?;
                builder.write_kernel_row(TABLE, marker.clone(), Some(borsh::to_vec(&n).expect("fixed lot index")))?;
            }
        }
    }
    if after.is_none() && index.is_some() {
        builder.write_kernel_row(TABLE, marker, None)?;
    }
    Ok(())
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
    if take {
        super::qf1::bind_producer(builder, id, claim.accepted_daa)?;
        move_escrow(builder, id, None, Some(claim))?;
    } else {
        move_escrow(builder, id, Some(claim), None)?;
    }
    let formula = builder.params.bond_formula_v2_applies_at(claim.accepted_daa);
    let mut principal = claim.reserved;
    if formula {
        principal = principal.checked_add(claim.rights_reserved).ok_or(PalwStateV2Error::Overflow("mining principal and rights"))?;
    } else if claim.rights_reserved != 0 {
        let pointer_present = super::duty_pointer_present(&builder.state, Duty::ReceiptRights, id, claim.bond);
        let required = super::bmr1_reservation_required_v1(&builder.extras, Some(claim.accepted_daa));
        if take || pointer_present {
            duty_exposure(builder, Duty::ReceiptRights, id, claim.class_id, claim.bond, claim.rights_reserved, take)?;
        } else if required {
            return Err(PalwStateV2Error::DeltaMismatch("BMR1 missing active lot pointer"));
        }
    }
    if take {
        duty_exposure(builder, Duty::Producer, id, claim.class_id, claim.bond, principal, true)?;
        // A zero lot cannot identify its contract at Final.
        if principal == 0 {
            remember_contract(builder, id)?;
        }
        return Ok(());
    }
    // A producer lot is opened at claim acceptance. One accepted before common
    // admission completes on the ordinary ledger. One accepted after it must still name its lot.
    let Some(row) = lot(&builder.state, id, claim.bond)? else {
        if !super::bmr1_reservation_required_v1(&builder.extras, Some(claim.accepted_daa))
            || (principal == 0 && indexed_contract(&builder.state, id))
        {
            return Ok(());
        }
        return Err(PalwStateV2Error::DeltaMismatch("BMR1 missing active lot pointer"));
    };
    // Retain attribution beyond release only while Court can still name the claim.
    remember_surviving_contract(builder, id)?;
    if row.remaining == 0 && builder.state.bmr1_retirement(claim.class_id).is_some() {
        let clock = key(b'i', &id.as_bytes());
        if builder.state.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, clock))) {
            // The original release event still authenticates the model via
            // this pointer. Keep its identity with zero economic exposure.
            return builder.write_kernel_row_encoded_v1(TABLE, &pending_key(claim.bond, id), Some(&(claim.class_id, 0u64)));
        }
        return duty_exposure(builder, Duty::Producer, id, claim.class_id, claim.bond, principal, false);
    }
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

fn contract_key(id: Hash64) -> Vec<u8> {
    [b"BMR1/producer-contract/".as_slice(), id.as_byte_slice()].concat()
}

pub(in crate::palw_state_v2) fn indexed_contract(state: &PalwChainStateV2, id: Hash64) -> bool {
    state.kernel_route.as_ref().is_some_and(|route| route.aux.contains_key(&(TABLE, contract_key(id))))
}

fn remember_contract(builder: &mut TransitionBuilder<'_>, id: Hash64) -> Result<(), PalwStateV2Error> {
    if !indexed_contract(&builder.state, id) {
        builder.write_kernel_row_encoded_v1(TABLE, &contract_key(id), Some(&true))?;
    }
    Ok(())
}

fn remember_surviving_contract(builder: &mut TransitionBuilder<'_>, id: Hash64) -> Result<(), PalwStateV2Error> {
    if builder.state.claim(&id).is_some()
        || builder.state.panel_liabilities.contains_key(&id)
        || builder.state.vesting.contains_key(&id)
    {
        remember_contract(builder, id)?;
    }
    Ok(())
}

/// Called when the last claim, liability or vesting row is removed. No later
/// post-Final conviction can use this claim's producer tier.
pub(in crate::palw_state_v2) fn forget_contract(builder: &mut TransitionBuilder<'_>, id: Hash64) -> Result<(), PalwStateV2Error> {
    if indexed_contract(&builder.state, id) {
        builder.write_kernel_row(TABLE, contract_key(id), None)?;
    }
    Ok(())
}

pub(super) const COLLECTION_PREFIX: &[u8] = b"BMR1/court-collection/";
pub(super) const LOT_PAIR_PREFIX: &[u8] = b"BMR1/court-collection-lots/";

pub(super) fn collection_key(judgement: Hash64) -> Vec<u8> {
    [COLLECTION_PREFIX, judgement.as_byte_slice()].concat()
}

impl PalwChainStateV2 {
    pub fn bmr1_court_collection(&self, judgement: Hash64) -> Option<crate::palw_bmr1::CourtCollection> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &collection_key(judgement))
    }
}

/// Collect the post-Final Court tier from this claim's outstanding budget
/// principal. The ordinary conviction owner computes and pays its finder
/// share from the observed collateral delta under the same offence ID.
pub(in crate::palw_state_v2) fn collect_post_final(
    builder: &mut TransitionBuilder<'_>,
    id: Hash64,
    bond: PalwBondKeyV2,
    offence: Hash64,
    challenger: PalwBondKeyV2,
    tier: u128,
    now: u64,
) -> Result<Option<u64>, PalwStateV2Error> {
    if palw_court_conviction_offence_id_v1(&bond.0, &id) != offence {
        return Err(PalwStateV2Error::DeltaMismatch("BMR1 Court debit differs from producer offence"));
    }
    let fixed = lot(&builder.state, id, bond)?;
    let priced = formula::court_budget_lot(&builder.state, bond, id)?;
    let Some(first) = fixed.or(priced.map(|(lot, _)| lot)) else {
        return Ok(indexed_contract(&builder.state, id).then_some(0));
    };
    let invalid = || PalwStateV2Error::DeltaMismatch("inconsistent BMR1 post-Final Court principal");
    let k = pending_key(bond, id);
    let route = builder.state.kernel_route.as_ref().ok_or_else(invalid)?;
    let until: Option<u64> = route.aux_row(TABLE, &key(b'i', &id.as_bytes()));
    let model = first.model;
    if until.is_some_and(|expiry| now >= expiry)
        || builder.state.bmr1_retirement(model).is_some()
        || builder.state.consumed_offence(&offence).is_some()
        || builder.state.bmr1_court_collection(offence).is_some()
    {
        return Ok(Some(0));
    }
    let ceiling = u64::try_from(tier).unwrap_or(u64::MAX);
    let mut source = builder.state.bmr1_source(bond).ok_or_else(invalid)?;
    let collateral = builder.state.bond(&bond).ok_or_else(invalid)?.collateral;
    let mut lots = Vec::with_capacity(2);
    if let Some((pending_model, amount)) = route.aux_row::<(Hash64, u64)>(TABLE, &k) {
        let lot = fixed.ok_or_else(invalid)?;
        if pending_model != model || amount != lot.remaining || !lot.held {
            return Err(invalid());
        }
        lots.push((Duty::Producer, lot, amount));
    }
    if let Some((lot, budget)) = priced {
        lots.push((Duty::Escrow, lot, budget));
    }
    let mut balance = ceiling;
    let mut debits = Vec::with_capacity(lots.len());
    let mut duties = Vec::with_capacity(lots.len());
    for (duty, lot, maximum) in lots {
        let debit = source.collectible(lot, collateral).map_err(|_| invalid())?.min(maximum).min(balance);
        if debit > 0 {
            duties.push(CourtLot { duty, bond, index: lot.index, maximum: debit });
            debits.push((duty, lot, debit));
            balance -= debit;
        }
    }
    let Some(&(_, opening, _)) = debits.first() else { return Ok(Some(0)) };
    // Bind the named Court reporter used by the reward fold to this source authorization.
    use sha3::{Digest, Sha3_512};
    let distribution = Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(b"MISAKA/private/BMR1/court-named-finder/v1")
            .chain_update(borsh::to_vec(&challenger).expect("fixed Court challenger"))
            .finalize()
            .into(),
    );
    let (plan, mut settled) = builder
        .state
        .bmr1_court_recovery_plan(offence, distribution, id, model, first.owner, first.purpose, ceiling, &duties)
        .map_err(|_| invalid())?;
    let mut finder_allocation = 0;
    let mut initial_burn = 0;
    let mut evidence = Vec::with_capacity(debits.len());
    for (duty, lot, debit) in debits {
        let (offence, next_source, mut next_lot, split) =
            settled.collect(&plan, source, lot, lot.sequence, debit).map_err(|_| invalid())?;
        if let Some(review) = review_hold::scheduled_case(&builder.state, model) {
            review_hold::collect_held(builder, review, lot, debit)?;
        }
        if matches!(duty, Duty::Escrow) {
            next_lot = formula::settle_court_budget_lot(builder, id, next_lot, debit)?;
        } else {
            builder.write_kernel_row_encoded_v1(TABLE, &k, Some(&(model, next_lot.remaining)))?;
        }
        builder.write_kernel_row_encoded_v1(TABLE, &lot_key(bond, lot.index), Some(&next_lot))?;
        evidence.push((lot.index, lot.sequence, debit));
        source = next_source;
        settled = offence;
        finder_allocation += split.finder_reserve;
        initial_burn += split.burn;
    }
    if builder.slash_bond(bond, settled.collected.into())? != settled.collected {
        return Err(invalid());
    }
    builder.write_kernel_row_encoded_v1(TABLE, &source_key(bond), Some(&source))?;
    if let [fixed, escrow] = evidence.as_slice() {
        let key = [LOT_PAIR_PREFIX, offence.as_byte_slice()].concat();
        builder.write_kernel_row_encoded_v1(TABLE, &key, Some(&(*fixed, *escrow)))?;
    }
    let collection = crate::palw_bmr1::CourtCollection {
        claim: id,
        funding: bond,
        lot_index: opening.index,
        lot_sequence: opening.sequence,
        offence: settled,
        finder_allocation,
        initial_burn,
    };
    builder.write_kernel_row_encoded_v1(TABLE, &collection_key(offence), Some(&collection))?;
    Ok(Some(settled.collected))
}

pub(in crate::palw_state_v2) fn budget_closed(
    builder: &mut TransitionBuilder<'_>,
    id: Hash64,
    bond: PalwBondKeyV2,
    now: u64,
    until: u64,
) -> Result<(), PalwStateV2Error> {
    let Some(model) = lot(&builder.state, id, bond)?.map(|l| l.model).or(formula::model(&builder.state, bond, id)?) else {
        return Ok(());
    };
    let clock = key(b'i', &id.as_bytes());
    if builder.state.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, clock.clone()))) {
        return Ok(()); // Only the original closure sets the clock.
    }
    if until <= now {
        return release_pending(builder, id, bond);
    }
    builder.write_kernel_row(TABLE, clock, Some(borsh::to_vec(&until).expect("fixed horizon")))?;
    builder.write_kernel_row(TABLE, due(until, id), Some(borsh::to_vec(&(model, bond)).expect("fixed funding")))
}

pub(in crate::palw_state_v2) fn release_pending(
    builder: &mut TransitionBuilder<'_>,
    id: Hash64,
    bond: PalwBondKeyV2,
) -> Result<(), PalwStateV2Error> {
    formula::end_budget(builder, bond, id)?;
    let index = pending_key(bond, id);
    let Some((model, amount)) = builder.state.kernel_route.as_ref().and_then(|r| r.aux_row::<(Hash64, u64)>(TABLE, &index)) else {
        return Ok(());
    };
    remember_surviving_contract(builder, id)?;
    if amount == 0 {
        let saved = lot(&builder.state, id, bond)?.ok_or(PalwStateV2Error::DeltaMismatch("missing exhausted producer lot"))?;
        if saved.remaining != 0 || saved.model != model {
            return Err(PalwStateV2Error::DeltaMismatch("exhausted producer balance changed"));
        }
        builder.write_kernel_row(TABLE, Duty::Producer.key(id, bond), None)?;
    } else {
        duty_exposure(builder, Duty::Producer, id, model, bond, amount.into(), false)?;
    }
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
        if *k != due(until, id)
            || lot(&builder.state, id, bond)?.map(|l| l.model).or(formula::model(&builder.state, bond, id)?) != Some(model)
        {
            return Err(invalid());
        }
        builder.write_kernel_row(TABLE, due(until, id), None)?;
        builder.write_kernel_row(TABLE, clock, None)?;
        release_pending(builder, id, bond)?;
    }
}
