//! Selected-state migration of authenticated genesis markets. Legacy holders keep their
//! original identity until they redeem from that identity into a native wallet.
use super::qf1_terminal_court::{TABLE, key};
use super::*;
use crate::palw_model_market_v1::{
    PALW_MODEL_SUPPLY_UNITS_V1, PalwModelMarketV1,
    moe3::{MarketAmounts, POSITION_ATOMS_PER_WHOLE},
};
use std::ops::Bound::{Excluded, Included, Unbounded};

pub(super) const PENDING: &[u8] = b"PALW/whole-market/pending/";
pub(super) const HISTORICAL: &[u8] = b"PALW/whole-market/history/";
pub(super) const ACTIVE: &[u8] = b"PALW/whole-market/active/";
pub(super) const CURSOR: &[u8] = b"PALW/whole-market/scheduler";
/// A page is an existing BMR1 native-state inspection budget. Only one model is visited per block.
const PAGE: usize = super::bmr1::review_hold::PRIVATE_UNWIND_UNITS as usize;

#[derive(Clone, Copy, Debug, Eq, PartialEq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub(super) struct Progress {
    started_block: Hash64,
    artifact: Hash64,
    holders_done: bool,
    after: Option<Hash64>,
    holder_units: u64,
}
fn row(prefix: &[u8], model: Hash64) -> Vec<u8> {
    [prefix, model.as_byte_slice()].concat()
}

impl PalwChainStateV2 {
    pub fn moe3_legacy_market_migrated(&self, model: Hash64) -> bool {
        self.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, row(ACTIVE, model))))
    }

    pub fn moe3_legacy_market_history(&self, model: Hash64) -> Option<PalwModelMarketV1> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &row(HISTORICAL, model))
    }

    pub fn moe3_legacy_market_pending(&self, model: Hash64) -> bool {
        self.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, row(PENDING, model))))
    }

    fn migration_progress(&self, model: Hash64) -> Option<Progress> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &row(PENDING, model))
    }

    pub(super) fn legacy_market_order_closed(&self, model: Hash64, at_block: Hash64) -> bool {
        self.moe3_legacy_market_migrated(model) || self.migration_progress(model).is_some_and(|p| p.started_block != at_block)
    }
}

/// The caller has authenticated the genesis manifest using the accepted CommonAuthority.
pub(super) fn begin_genesis_market(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    model: Hash64,
    artifact: Hash64,
) -> Result<(), PalwStateV2Error> {
    let class = builder.state.class(&model).ok_or(PalwStateV2Error::TirRegistrationRefused("missing genesis class"))?;
    if class.artifact_root != artifact || class.registrant_bond.is_some() || builder.state.moe3_market(model).is_some() {
        return Err(PalwStateV2Error::TirRegistrationRefused("invalid or already initialized genesis market"));
    }
    let progress = Progress { started_block: point.block, artifact, holders_done: false, after: None, holder_units: 0 };
    builder.write_kernel_row_encoded_v1(TABLE, &row(PENDING, model), Some(&progress))
}

fn next_pending(state: &PalwChainStateV2) -> Option<Hash64> {
    let route = state.kernel_route.as_ref()?;
    let last: Option<Hash64> = route.aux_row(TABLE, CURSOR);
    let first = (TABLE, row(PENDING, Hash64::default()));
    let last_key = (TABLE, row(PENDING, Hash64::from_bytes([0xff; 64])));
    let start = last.map(|id| Excluded((TABLE, row(PENDING, id)))).unwrap_or_else(|| Included(first.clone()));
    let ((_, key), _) =
        route.aux.range((start, Included(last_key.clone()))).next().or_else(|| route.aux.range(first..=last_key).next())?;
    Some(Hash64::from_bytes(key.strip_prefix(PENDING)?.try_into().ok()?))
}

fn converted(old: Option<PalwModelMarketV1>, held: u64) -> Result<MarketAmounts, PalwStateV2Error> {
    let scale = |units: u64| u128::from(units) * POSITION_ATOMS_PER_WHOLE;
    let invalid = || PalwStateV2Error::DeltaMismatch("legacy market migration does not conserve reserve or POSITION supply");
    let mut new = MarketAmounts::at_registration();
    match old {
        Some(old) if old.is_open() => {
            new = MarketAmounts {
                virtual_cash: old.virtual_sompi.into(),
                real_cash: old.msk_reserve.into(),
                seed_floor: old.seed_sompi.into(),
                inventory: scale(old.position_units),
                holders: scale(held),
                retired: scale(old.retired_units),
                issued: scale(PALW_MODEL_SUPPLY_UNITS_V1),
            };
        }
        Some(pledge) => {
            if held != 0
                || pledge.position_units != 0
                || pledge.retired_units != 0
                || pledge.sold_units != 0
                || pledge.msk_reserve != pledge.seed_pledged_sompi
                || pledge.seed_sompi != 0
                || pledge.virtual_sompi != 0
            {
                return Err(invalid());
            }
            new.real_cash = pledge.msk_reserve.into();
            new.seed_floor = pledge.seed_pledged_sompi.into();
        }
        None if held != 0 => return Err(invalid()),
        None => {}
    }
    new.effective_reserve().map_err(|_| invalid())?;
    Ok(new)
}

/// A claim can enter Final and debit the old market once. That spend is already in the
/// old reserve for a Final, and a void cannot re-enter Final on the selected branch.
fn can_change_legacy_reserve(claim: &PalwClaimStateV2, model: Hash64) -> bool {
    claim.class_id == model
        && claim.escrowed_reward > 0
        && matches!(claim.source, PalwClaimSourceV2::Attempt)
        && !matches!(claim.phase, PalwClaimPhaseV2::Final { .. } | PalwClaimPhaseV2::Voided { .. })
}

pub(super) fn advance(builder: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2) -> Result<(), PalwStateV2Error> {
    let Some(model) = next_pending(&builder.state) else { return Ok(()) };
    let mut p = builder.state.migration_progress(model).ok_or(PalwStateV2Error::DeltaMismatch("invalid market migration cursor"))?;
    if p.started_block == point.block {
        return Ok(());
    }
    builder.write_kernel_row_encoded_v1(TABLE, CURSOR, Some(&model))?;
    if !p.holders_done {
        let start = p.after.map(|id| Excluded((model, id))).unwrap_or(Included((model, Hash64::default())));
        for ((_, owner), units) in
            builder.state.model_positions.range((start, Included((model, Hash64::from_bytes([0xff; 64]))))).take(PAGE)
        {
            p.holder_units =
                p.holder_units.checked_add(*units).ok_or(PalwStateV2Error::DeltaMismatch("legacy holder total overflow"))?;
            p.after = Some(*owner);
        }
        let more = p.after.is_some_and(|id| {
            builder.state.model_positions.range((Excluded((model, id)), Unbounded)).next().is_some_and(|((line, _), _)| *line == model)
        });
        if !more {
            p.holders_done = true;
            p.after = None;
        }
        return builder.write_kernel_row_encoded_v1(TABLE, &row(PENDING, model), Some(&p));
    }
    let start = p.after.map(Excluded).unwrap_or(Unbounded);
    let mut claims = builder.state.claims.range((start, Unbounded));
    for (id, claim) in claims.by_ref().take(PAGE) {
        if can_change_legacy_reserve(claim, model) {
            // Resume at the same claim until its original entitlement has reached a terminal state.
            return builder.write_kernel_row_encoded_v1(TABLE, &row(PENDING, model), Some(&p));
        }
        p.after = Some(*id);
    }
    if claims.next().is_some() {
        return builder.write_kernel_row_encoded_v1(TABLE, &row(PENDING, model), Some(&p));
    }
    let old = builder.state.model_market(&model).copied();
    let amounts = converted(old, p.holder_units)?;
    builder.write_kernel_row_encoded_v1(TABLE, &key(b'n', &model.as_bytes()), Some(&amounts))?;
    builder.write_kernel_row_encoded_v1(TABLE, &key(b'z', &model.as_bytes()), Some(&p.artifact))?;
    // Retain the complete old row (pledge, cumulative fees and buybacks included)
    // outside the live AMM. Unredeemed holder rows remain under their original identities.
    if let Some(old) = old {
        builder.write_kernel_row_encoded_v1(TABLE, &row(HISTORICAL, model), Some(&old))?;
        builder.write_model_market(model, None)?;
    }
    builder.write_kernel_row_encoded_v1(TABLE, &row(ACTIVE, model), Some(&point.block))?;
    builder.write_kernel_row(TABLE, row(PENDING, model), None)
}

pub(super) fn claim_legacy_position(
    builder: &mut TransitionBuilder<'_>,
    line: Hash64,
    owner: Hash64,
    recipient: Hash64,
) -> Result<u64, PalwStateV2Error> {
    if !builder.state.moe3_legacy_market_migrated(line) {
        return Ok(0);
    }
    let whole = builder.state.model_position(&line, &owner);
    if whole == 0 {
        return Ok(0);
    }
    let atoms = u128::from(whole) * POSITION_ATOMS_PER_WHOLE;
    let credited = builder
        .state
        .moe3_wallet_atoms(line, recipient)
        .checked_add(atoms)
        .ok_or(PalwStateV2Error::DeltaMismatch("legacy POSITION redemption overflow"))?;
    builder.write_model_position((line, owner), 0)?;
    builder.write_kernel_row_encoded_v1(TABLE, &super::moe3_order::wallet_position(line, recipient), Some(&credited))?;
    Ok(whole)
}
