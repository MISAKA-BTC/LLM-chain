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
impl Progress {
    /// Reopen the exact holder prefix consumed by advance(). New orders
    /// are closed before page one. Once the holder pass finishes, after
    /// is a claim id and no longer a holder id.
    pub(super) fn check_holdings(&self, state: &PalwChainStateV2, model: Hash64) -> Result<(), PalwStateV2Error> {
        const BAD: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("inconsistent legacy POSITION migration page");
        if state.class(&model).is_none_or(|class| class.artifact_root != self.artifact)
            || state.last_point().is_some_and(|p| p.block == self.started_block && (self.holders_done || self.after.is_some()))
        {
            return Err(BAD);
        }
        if !self.holders_done && self.after.is_none() {
            return if self.holder_units == 0 { Ok(()) } else { Err(BAD) };
        }
        let mut positions = state.model_positions.range((model, Hash64::default())..)
            .take_while(|((line, _), _)| *line == model).peekable();
        let mut units = 0u64;
        let mut count = 0usize;
        let mut last = None;
        while let Some(((_, owner), n)) = positions.next_if(|((_, owner), _)| self.holders_done || Some(*owner) <= self.after) {
            units = units.checked_add(*n).ok_or(BAD)?;
            count += 1;
            last = Some(*owner);
        }
        if units != self.holder_units
            || (!self.holders_done && (last != self.after || count % PAGE != 0 || positions.peek().is_none()))
        {
            return Err(BAD);
        }
        Ok(())
    }
}

/// Pass once over the claims, not once per migrating market. A terminal
/// claim may disappear during the scan. Only a still-open reserve right
/// at or before the completed claim cursor contradicts the writer.
pub(super) fn check_claim_cursors(state: &PalwChainStateV2) -> Result<(), PalwStateV2Error> {
    for (id, claim) in &state.claims {
        if claim.can_change_legacy_reserve(claim.class_id)
            && state.migration_progress(claim.class_id).is_some_and(|p| p.holders_done && p.after.is_some_and(|last| *id <= last))
        {
            return Err(PalwStateV2Error::DeltaMismatch("legacy migration cursor bypasses unsettled claim"));
        }
    }
    Ok(())
}

pub(super) fn check_historical_backing(old: PalwModelMarketV1) -> Result<(), PalwStateV2Error> {
    converted(Some(old), old.positions_out()).map(|_| ())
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

    /// New orders read the selected parent's markers. An order already in its settlement queue uses its original terms.
    pub(crate) fn legacy_market_closed_for_new_order(&self, line: Hash64) -> bool {
        self.moe3_legacy_market_pending(line) || self.moe3_legacy_market_migrated(line)
    }

    /// A registered HEX64 decision may initialize an empty atom market or reuse its live one.
    /// The same legacy-state checks protect the published vote and the eventual market write.
    pub fn check_registered_hex64_market(&self, model: Hash64) -> Result<(), PalwStateV2Error> {
        if self.moe3_market(model).is_some() {
            return Ok(());
        }
        if self.has_registration_origin(model)
            && (self.model_market(&model).is_some() || self.moe3_legacy_market_pending(model))
            && !self.moe3_legacy_market_migrated(model) {
            return Ok(());
        }
        self.check_unused_whole_market(model)
    }

    /// A Final can create the first stored whole-market row from a virtual pair.
    /// Larger claim books use the existing paged migration instead of an unbounded vote-time scan.
    pub(super) fn registered_market_requires_migration(&self, model: Hash64) -> bool {
        self.model_market(&model).is_some()
            || self.claims.len() > PAGE
            || self.claims.values().any(|claim| claim.can_change_legacy_reserve(model))
    }

    fn check_unused_whole_market(&self, model: Hash64) -> Result<(), PalwStateV2Error> {
        let has_holder = self.model_positions.range((model, Hash64::default())..).next().is_some_and(|((line, _), _)| *line == model);
        if has_holder || self.model_market(&model).is_some() || self.moe3_legacy_market_pending(model) {
            return Err(PalwStateV2Error::TirRegistrationRefused("whole market requires authenticated migration"));
        }
        Ok(())
    }

    /// First outstanding claim the migration worker will reach in its next bounded claim page.
    pub fn moe3_migration_waiting_claim(&self, model: Hash64) -> Option<Hash64> {
        let progress = self.migration_progress(model)?;
        if !progress.holders_done { return None; }
        self.claims.range((progress.after.map(Excluded).unwrap_or(Unbounded), Unbounded)).take(PAGE)
            .find_map(|(id, claim)| claim.can_change_legacy_reserve(model).then_some(*id))
    }

    fn migration_progress(&self, model: Hash64) -> Option<Progress> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &row(PENDING, model))
    }

    pub(super) fn genesis_migration_matches(&self, model: Hash64, artifact: Hash64, installed: bool) -> bool {
        if self.moe3_legacy_market_pending(model) {
            return !installed && !self.moe3_legacy_market_migrated(model)
                && self.migration_progress(model).is_some_and(|progress| progress.artifact == artifact);
        }
        if !installed {
            return !self.moe3_legacy_market_migrated(model);
        }
        self.model_market(&model).is_none() && self.kernel_route.as_ref()
            .and_then(|route| route.aux_row::<Hash64>(TABLE, &row(ACTIVE, model))).is_some()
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
    builder.state.check_admission_genesis_market(model, artifact, true)?;
    if builder.state.check_unused_whole_market(model).is_ok() && builder.state.claims.is_empty() {
        super::common_admission::install_genesis_market(builder, model, artifact)?;
        return close_unused_whole_market(builder, point, model);
    }
    begin_whole_market(builder, point, model, artifact)
}

pub(super) fn begin_whole_market(
    builder: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2, model: Hash64, artifact: Hash64,
) -> Result<(), PalwStateV2Error> {
    if builder.state.moe3_legacy_market_pending(model) || builder.state.moe3_legacy_market_migrated(model)
        || builder.state.moe3_market(model).is_some() {
        return Err(PalwStateV2Error::DeltaMismatch("duplicate MOE3 migration"));
    }
    let progress = Progress { started_block: point.block, artifact, holders_done: false, after: None, holder_units: 0 };
    builder.write_kernel_row_encoded_v1(TABLE, &row(PENDING, model), Some(&progress))
}

/// A newly approved model with no old market, balance or scheduled migration uses only its atom market.
pub(super) fn close_unused_whole_market(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    model: Hash64,
) -> Result<(), PalwStateV2Error> {
    builder.state.check_unused_whole_market(model)?;
    builder.write_kernel_row_encoded_v1(TABLE, &row(ACTIVE, model), Some(&point.block))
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
impl PalwClaimStateV2 {
    pub fn can_change_legacy_reserve(&self, model: Hash64) -> bool {
        self.class_id == model
            && self.escrowed_reward > 0
            && matches!(self.source, PalwClaimSourceV2::Attempt)
            && !matches!(self.phase, PalwClaimPhaseV2::Final { .. } | PalwClaimPhaseV2::Voided { .. })
    }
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
        if claim.can_change_legacy_reserve(model) {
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
    super::common_admission::note_opening(builder, point, model)?;
    builder.write_kernel_row_encoded_v1(TABLE, &key(b'n', &model.as_bytes()), Some(&amounts))?;
    let class = builder.state.class(&model).ok_or(PalwStateV2Error::DeltaMismatch("migration class disappeared"))?;
    if class.artifact_root != p.artifact { return Err(PalwStateV2Error::DeltaMismatch("migration artifact changed")); }
    if class.registrant_bond.is_none() && !builder.state.has_registration_identity_row(model) {
        builder.write_kernel_row_encoded_v1(TABLE, &key(b'z', &model.as_bytes()), Some(&p.artifact))?;
    }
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
    let account = super::moe3_order::wallet_position(line, recipient);
    let balance: u128 = builder.state.position_value(&account)?;
    let credited = balance
        .checked_add(atoms)
        .ok_or(PalwStateV2Error::DeltaMismatch("legacy POSITION redemption overflow"))?;
    builder.write_model_position((line, owner), 0)?;
    // Zero closes the legacy tenure; the terminal zero branch does not use the DAA argument.
    builder.touch_model_position_tenure((line, owner), whole, 0, 0)?;
    builder.write_kernel_row_encoded_v1(TABLE, &account, Some(&credited))?;
    Ok(whole)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::params::Params;
    use crate::network::{NetworkId, NetworkType};
    use crate::palw_mode_v2::PalwConsensusMode;

    #[test]
    fn registered_hex64_market_checks_its_own_legacy_holdings_before_a_yes() {
        let mut state = PalwChainStateV2::genesis();
        let model = Hash64::from_u64_word(2);
        let other = Hash64::from_u64_word(3);
        let owner = Hash64::from_u64_word(4);
        state.model_positions.insert((other, owner), 1);
        assert!(state.check_registered_hex64_market(model).is_ok());
        state.model_positions.insert((model, owner), 1);
        assert!(state.check_registered_hex64_market(model).is_err());
        state.model_positions.remove(&(model, owner));
        state.model_markets.insert(model, PalwModelMarketV1::pledge_v1(1, 37, owner));
        assert!(state.check_registered_hex64_market(model).is_err());
    }

    #[test]
    fn selected_migration_revalidates_holder_pages_and_cannot_skip_pending_claims() {
        use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};
        let h = Hash64::from_u64_word;
        let (model, artifact, block) = (h(7), h(8), h(9));
        let mut s = PalwChainStateV2::genesis();
        s.last_point = Some(PalwBlockContextV2 { block, daa_score: 7, blue_score: 9, subsidy: 0 });
        s.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default()));
        s.classes.insert(model, PalwClassStateV2 {
            artifact_root: artifact, slash_value_per_pwu: 1, pwu_rule: PalwPwuRuleV2::MaxPerAttempt(100),
            status: PalwClassStatusV2::Active, registered_daa: 1, registrant_bond: None, fused_attention: false,
        });
        let mut old = PalwModelMarketV1::seed_v1(1, 100_000, h(12));
        old.position_units -= (PAGE + 1) as u64;
        s.model_markets.insert(model, old);
        for i in 0..=PAGE {
            s.model_positions.insert((model, h(100 + i as u64)), 1);
        }
        let mark = s.model_positions.keys().nth(PAGE - 1).unwrap().1;
        let install = |s: &mut PalwChainStateV2, p: Progress| {
            s.kernel_route.as_mut().unwrap().aux.insert((TABLE, row(PENDING, model)), borsh::to_vec(&p).unwrap());
            s.selected_holdings_v1(block, None).map(|r| r.whole_positions().count())
        };
        let p = Progress { started_block: h(6), artifact, holders_done: false, after: Some(mark), holder_units: PAGE as u64 };
        assert_eq!(install(&mut s, p).unwrap(), PAGE + 1);
        for wrong in [Progress { after: None, ..p }, Progress { holder_units: 1, ..p }, Progress { artifact: h(4), ..p },
            Progress { started_block: block, ..p }, Progress { holders_done: true, ..p }] {
            assert!(install(&mut s, wrong).is_err());
        }
        let claim = h(20);
        let bond = PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(21), 0));
        s.claims.insert(claim, palw_claim_template_v1(model, bond, 1, 0, 17));
        let claims = Progress { holders_done: true, after: None, holder_units: (PAGE + 1) as u64, ..p };
        assert_eq!(install(&mut s, claims).unwrap(), PAGE + 1);
        assert!(install(&mut s, Progress { after: Some(claim), ..claims }).is_err());
        // The last completed claim may already have been collected.
        s.claims.remove(&claim);
        assert_eq!(install(&mut s, Progress { after: Some(claim), ..claims }).unwrap(), PAGE + 1);
        let cursor = (TABLE, CURSOR.to_vec());
        s.kernel_route.as_mut().unwrap().aux.insert(cursor.clone(), borsh::to_vec(&h(88)).unwrap());
        assert!(install(&mut s, claims).is_err());
        s.kernel_route.as_mut().unwrap().aux.insert(cursor, borsh::to_vec(&model).unwrap());
        assert!(install(&mut s, claims).is_ok());
    }

    #[test]
    fn converted_supply_and_partial_pledge_preserve_each_independent_leg() {
        let mut old = PalwModelMarketV1::seed_v1(1, 100_000, Hash64::from_u64_word(2));
        old.position_units -= 14;
        old.retired_units = 4;
        let m = converted(Some(old), 10).unwrap();
        assert_eq!((m.real_cash, m.virtual_cash, m.seed_floor), (100_000, 0, 100_000));
        assert_eq!(m.holders, 10 * POSITION_ATOMS_PER_WHOLE);
        assert_eq!(m.retired, 4 * POSITION_ATOMS_PER_WHOLE);
        assert!(converted(Some(old), 9).is_err());
        let pledge = PalwModelMarketV1::pledge_v1(1, 37, Hash64::from_u64_word(3));
        let partial = converted(Some(pledge), 0).unwrap();
        assert_eq!((partial.real_cash, partial.seed_floor), (37, 37));
        assert_eq!(partial.inventory, partial.issued);
        assert!(converted(Some(pledge), 1).is_err());
        assert!(converted(None, 1).is_err());
    }

    /// Local journal simulation on an authenticated pre-cut state. No voting, signing or live transactions.
    #[test]
    #[ignore = "requires the authenticated testnet-12 DAA 22933 carriage (PALW_MARKET_CARRIAGE)"]
    fn testnet12_existing_qwen_and_base_migration_journal() {
        let path = std::env::var_os("PALW_MARKET_CARRIAGE").expect("set PALW_MARKET_CARRIAGE to the DAA 22933 carriage");
        let f = std::fs::File::open(path).unwrap();
        let c: PalwStateCarriageV2 = borsh::from_reader(&mut std::io::BufReader::new(f)).unwrap();
        let network = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
        let PalwConsensusMode::ConsensusV2(bundle) = &network.palw_consensus_mode else { panic!("expected testnet-12 PALW") };
        let root: Hash64 = "f12d809d048705e75674678094e33470de2dd54fb789b27fea7f86b7c4a18c42d4c6ea52dd56d5d2cad1c49f4ab2b701be999fce6debb8540b5908efc019e96e".parse().unwrap();
        let last = *c.last_point.as_ref().unwrap();
        assert_eq!(last.daa_score, 22933);
        let weightless = network.palw_uncertified_weightless.is_some_and(|f| f.is_active(last.daa_score));
        let state = c.into_state_v3(&bundle.state, Some(root), weightless, network.palw_canonical_work_daa()).unwrap();
        let qwen: Hash64 = "ebf44d0aa09ff7d1310a7855ab4005c275cdce557e32c269b0f3a984ea80ca73ad1ea0c9b1c0539c8ae04abb5fe24399e67e05bb0895a3dee82253e772246d01".parse().unwrap();
        let base: Hash64 = "f1c5635c6e47e96e7af864789c94523335dc56584af297cb8cc19021c228b897bee1a50145597e45f8ca2727349bf4aa352a98cc05274b7f059a176642f623c8".parse().unwrap();
        let owner: Hash64 = "6967a71212a1c4e68fde1628b9206a18b2ca7ce88e207b72f37e3ac88b0bb7974b55cf21f34551c386e84c21aa2f53fa3b2893f67612c5449e6933aa74333079".parse().unwrap();
        assert_eq!((state.model_position(&qwen, &owner), state.model_position(&base, &owner)), (10_000, 198));
        let clock = crate::palw_user_views_v1::PalwUserViewClockV1 {
            next_daa: last.daa_score + 1, raw_depth: None, objective_offence: false,
        };
        for (model, expected) in [(base, 21), (qwen, 0)] {
            let mut after = None;
            let mut ids = std::collections::BTreeSet::new();
            loop {
                use crate::palw_user_status_v1::{PalwStatusViewV1, palw_status_view_json_v1};
                let view = PalwStatusViewV1::Moe3MigrationClaimsPage(model, after);
                let page = palw_status_view_json_v1(&state, &bundle.state, view, &clock).unwrap();
                for row in page["claims"].as_array().unwrap() {
                    let id: Hash64 = serde_json::from_value(row["claimId"].clone()).unwrap();
                    assert!(ids.insert(id));
                    assert!(state.claims[&id].can_change_legacy_reserve(model));
                }
                let next: Option<Hash64> = serde_json::from_value(page["nextAfter"].clone()).unwrap();
                if next.is_none() { break; }
                assert!(next > after);
                after = next;
            }
            assert_eq!(ids.len(), expected);
        }
        let extras = PalwTransitionExtrasV1 { model_benefits_active: true, ..Default::default() };
        let mut b = TransitionBuilder::new(&state, &bundle.state, false, false, weightless, false, &extras);
        let mut point = PalwBlockContextV2 {
            block: Hash64::from_u64_word(1),
            daa_score: last.daa_score + 1,
            blue_score: last.blue_score + 1,
            subsidy: 0,
        };
        for m in [qwen, base] {
            let artifact = state.class(&m).unwrap().artifact_root;
            assert!(b.state.check_admission_genesis_market(m, artifact, true).is_ok());
            begin_genesis_market(&mut b, &point, m, artifact).unwrap();
            assert!(b.state.moe3_legacy_market_pending(m));
            assert!(b.state.check_admission_genesis_market(m, artifact, true).is_err());
        }
        for i in 2..12 {
            point.block = Hash64::from_u64_word(i);
            point.daa_score += 1;
            advance(&mut b, &point).unwrap();
        }
        assert!(b.state.check_registered_hex64_market(qwen).is_ok());
        assert!(b.state.check_registered_hex64_market(base).is_err());
        let m = b.state.moe3_market(qwen).unwrap();
        assert_eq!((m.virtual_cash, m.real_cash, m.seed_floor), (0, 161246540513507, 100000000000000));
        assert_eq!((m.inventory, m.holders, m.retired), (31158700000000, 1000000000000, 17841300000000));
        assert_eq!(b.state.moe3_legacy_market_history(qwen).as_ref(), state.model_market(&qwen));
        assert!(b.state.model_market(&qwen).is_none());
        assert!(b.state.moe3_legacy_market_pending(base));
        assert!(b.state.moe3_migration_waiting_claim(qwen).is_none());
        let waiting = b.state.moe3_migration_waiting_claim(base).expect("migration must preserve the old claim entitlement");
        assert!(b.state.claims[&waiting].can_change_legacy_reserve(base));
        assert!(b.state.moe3_market(base).is_none());
        assert_eq!(b.state.model_market(&base), state.model_market(&base));
        assert_eq!(b.state.model_positions, state.model_positions);
        assert_eq!(b.state.model_position_since, state.model_position_since);
        assert_eq!(b.state.claims, state.claims);
        assert_eq!(b.state.pending_payouts, state.pending_payouts);
        let migrated = b.state.state_root();
        assert_ne!(migrated, root);
        // Redeem an actual pre-migration holding once, then replay its own delta separately.
        let recipient = Hash64::from_u64_word(71);
        let wallet = super::super::moe3_order::wallet_position(qwen, recipient);
        let before: u128 = b.state.position_value(&wallet).unwrap();
        let migration_entries = b.entries.len();
        assert_eq!(claim_legacy_position(&mut b, base, owner, recipient).unwrap(), 0);
        assert_eq!(b.entries.len(), migration_entries);
        assert_eq!(claim_legacy_position(&mut b, qwen, owner, recipient).unwrap(), 10_000);
        assert_eq!(b.state.position_value::<u128>(&wallet).unwrap(), before + 1_000_000_000_000);
        assert_eq!(b.state.model_position(&qwen, &owner), 0);
        assert!(!b.state.model_position_since.contains_key(&(qwen, owner)));
        assert_eq!(b.state.model_position(&base, &owner), 198);
        assert_eq!(b.state.moe3_market(qwen), Some(m));
        let redeemed = b.state.state_root();
        let redeemed_entries = b.entries.len();
        assert_eq!(claim_legacy_position(&mut b, qwen, owner, recipient).unwrap(), 0);
        assert_eq!(b.entries.len(), redeemed_entries);
        for entry in b.entries[migration_entries..].iter().rev() {
            apply_delta_entry(&mut b.state, entry, true).unwrap();
        }
        assert_eq!(b.state.state_root(), migrated);
        assert_eq!(b.state.model_position(&qwen, &owner), 10_000);
        assert_eq!(b.state.position_value::<u128>(&wallet).unwrap(), before);
        for entry in b.entries[..migration_entries].iter().rev() {
            apply_delta_entry(&mut b.state, entry, true).unwrap();
        }
        assert_eq!(b.state.state_root(), root);
        for entry in &b.entries {
            apply_delta_entry(&mut b.state, entry, false).unwrap();
        }
        assert_eq!(b.state.state_root(), redeemed);
        eprintln!(
            "selected={root} migrated={migrated} redeemed={redeemed} qwen_units=10000 base_units=198 base_pending_claims=21 journal_entries={}",
            b.entries.len()
        );
    }
}
