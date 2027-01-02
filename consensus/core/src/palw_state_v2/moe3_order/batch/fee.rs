//! Contract selection is by book activation, never by a later fill's DAA.
//! No new journal format: old books have no pin, new ones carry one u64.
use super::*;
use crate::{config::params::Params, palw_kernel_route_v1::PalwKernelRouteStateV1 as Route};

const MISMATCH: PalwStateV2Error = DeltaMismatch("book fee contract differs from the selected opening");

pub(super) fn pinned(route: &Route, activation: u64) -> Result<bool, PalwStateV2Error> {
    match route.aux.get(&(TABLE, BURN_ONLY.to_vec())) {
        None => Ok(false),
        Some(raw) if raw.as_slice() == activation.to_le_bytes() => Ok(true),
        Some(_) => Err(MISMATCH),
    }
}

fn expected_pin(raw: Option<&[u8]>, profile: Option<Profile>, params: &Params) -> io::Result<()> {
    let expected = profile.filter(|p| params.moe3_burn_only_at(p.activation_daa)).map(|p| p.activation_daa.to_le_bytes());
    if raw != expected.as_ref().map(|bytes| bytes.as_slice()) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "missing or unexpected original book fee contract"));
    }
    Ok(())
}

impl PalwChainStateV2 {
    /// Cold restore and state carriage also know the release. This catches a
    /// missing pin even with no OPEN orders or only fee-free Genesis origins.
    pub fn check_market_fee_history(&self, params: &Params) -> io::Result<()> {
        self.check_hf_market_history(params.bondless_model_registration())?;
        let expected =
            self.last_point().filter(|tip| tip.block != params.genesis.hash).and_then(|tip| params.palw_market_book_at(tip.daa_score));
        let route = self.kernel_route.as_ref();
        let contract = self.last_point().filter(|tip| tip.block != params.genesis.hash)
            .and_then(|tip| params.listing_contract_at(tip.daa_score));
        if !route.map_or_else(|| contract.is_none(), |r| venue::control::check_contract(r, contract).is_ok()) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "missing or foreign T13 listing contract"));
        }
        let pin = route.and_then(|r| r.aux.get(&(TABLE, BURN_ONLY.to_vec())));
        expected_pin(pin.map(Vec::as_slice), expected, params)?;
        let saved =
            route.and_then(|r| r.aux.get(&(TABLE, CLOCK.to_vec()))).map(|bytes| borsh::from_slice::<Clock>(bytes)).transpose()?;
        if saved.map(|(_, _, p)| p) != expected {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "market clock differs from original book profile"));
        }
        Ok(())
    }
}

// The legacy pending bit only records a surcharge. HF markets pin their
// split independently and retain the same net tick as Genesis.
pub(super) fn rate(r: &Route, model: Hash64) -> Result<Creator, PalwStateV2Error> {
    Ok(match crate::palw_state_v2::common_admission::hf_fee(r, model)? {
        Some(Some(_)) => Creator::Developer,
        Some(None) => Creator::Genesis,
        None if burn_only_book(r) || r.aux.contains_key(&(TABLE, key(b'z', model.as_byte_slice()))) => Creator::Genesis,
        None => Creator::LegacyRegistered,
    })
}

/// Authority can stop or change after admission. The original model origin
/// and the book fee bit still determine the old 1% leg on outstanding rows.
pub(super) fn pending(route: &Route, row: Pending) -> Result<(), PalwStateV2Error> {
    let model = row.0.0;
    let genesis = route.aux.get(&(TABLE, key(b'z', model.as_byte_slice())));
    if genesis.is_some_and(|bytes| bytes.len() != 64) || row.2.1 != (rate(route, model)? == Creator::LegacyRegistered) {
        return Err(MISMATCH);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::params::{ForkActivation, MAINNET_PARAMS};
    use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
    use crate::palw_model_market_v1::moe3::MarketAmounts;

    fn h(i: u64) -> Hash64 {
        Hash64::from_u64_word(i)
    }

    fn route() -> Route {
        Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default())
    }

    fn profile() -> Profile {
        Profile {
            activation_daa: 10,
            max_step_ms: PERIOD_MS,
            lot_atoms: 1,
            max_tick: 150,
            max_orders: 8,
            max_lots: 50,
            listing: None,
            mdc: None,
        }
    }

    #[test]
    fn an_empty_book_restores_the_fee_at_its_start_not_the_remote_tip() {
        let mut p = MAINNET_PARAMS;
        let book = profile();
        let pin = 10u64.to_le_bytes();
        for cut in [9, 10, 11] {
            p.palw_moe3_burn_only = Some(ForkActivation::new(cut));
            assert!(p.moe3_burn_only_at(12));
            assert_eq!(expected_pin(Some(&pin), Some(book), &p).is_ok(), cut <= 10);
            assert_eq!(expected_pin(None, Some(book), &p).is_ok(), cut > 10);
            assert!(expected_pin(Some(&pin), None, &p).is_err());
            assert!(expected_pin(Some(&9u64.to_le_bytes()), Some(book), &p).is_err());
        }
        p.palw_moe3_burn_only = None;
        expected_pin(None, Some(book), &p).unwrap();
    }

    #[test]
    fn pending_creator_bit_cannot_silently_change_at_checkpoint_or_replay() {
        let mut r = route();
        let model = h(3);
        let mut order: Pending = ((model, h(4), 0, false), (100, 1, 1000, 10), (20, true));
        pending(&r, order).unwrap();
        order.2.1 = false;
        assert!(pending(&r, order).is_err());
        let z = (TABLE, key(b'z', model.as_byte_slice()));
        r.aux.insert(z.clone(), borsh::to_vec(&h(5)).unwrap());
        pending(&r, order).unwrap();
        r.aux.insert(z.clone(), vec![]);
        assert!(pending(&r, order).is_err());
        r.aux.remove(&z);
        r.aux.insert((TABLE, BURN_ONLY.to_vec()), 10u64.to_le_bytes().to_vec());
        pending(&r, order).unwrap();
        order.2.1 = true;
        assert!(pending(&r, order).is_err());
        assert!(pinned(&r, 11).is_err());
    }

    #[test]
    fn hf_share_is_pinned_separately_from_the_old_surcharge_bit() {
        use crate::palw_tb1::mad2_admission::identity::Grant;
        let mut r = route();
        let m = h(3);
        let key = |prefix: &[u8]| (TABLE, [prefix, m.as_byte_slice()].concat());
        let origin = key(b"\xFE/MAD2/registrant/v1/");
        let pin = key(b"\xFE/MAD2/market-fee/v1/");
        r.aux.insert(origin.clone(), vec![]);
        assert!(rate(&r, m).is_err());
        r.aux.insert(pin.clone(), borsh::to_vec(&None::<Grant>).unwrap());
        assert_eq!(rate(&r, m).unwrap(), Creator::Genesis);
        r.aux.insert(pin.clone(), borsh::to_vec(&Some(Grant { recipient: h(4), evidence: h(5) })).unwrap());
        assert_eq!(rate(&r, m).unwrap(), Creator::Developer);
        let mut row: Pending = ((m, h(4), 0, false), (100, 1, 1000, 10), (20, false));
        pending(&r, row).unwrap();
        row.2.1 = true;
        assert!(pending(&r, row).is_err());
        r.aux.remove(&origin);
        assert!(rate(&r, m).is_err());
    }

    #[test]
    fn book_fee_pin_can_only_be_created_with_its_original_clock() {
        let point = PalwBlockContextV2 { block: h(8), daa_score: 10, blue_score: 10, subsidy: 0 };
        let mut state = PalwChainStateV2::genesis();
        let mut ledger = route();
        let mut entries = Vec::new();
        for (k, v) in [(BURN_ONLY, 10u64.to_le_bytes().to_vec()), (CLOCK, borsh::to_vec(&(31u64, 31u64, profile())).unwrap())] {
            ledger.aux.insert((TABLE, k.to_vec()), v.clone());
            entries.push(PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k.to_vec(), old: None, new: Some(v) });
        }
        state.kernel_route = Some(ledger);
        checkpoint::check_replay(&state, point, &entries).unwrap();
        assert!(checkpoint::check_replay(&state, point, &entries[..1]).is_err());
        assert!(checkpoint::check_replay(&state, point, &entries[1..]).is_err());
        assert!(checkpoint::check_replay(&state, PalwBlockContextV2 { daa_score: 9, ..point }, &entries).is_err());
        if let PalwDeltaEntryV2::KernelRouteRow { old, .. } = &mut entries[0] {
            *old = Some(9u64.to_le_bytes().to_vec());
        }
        assert!(checkpoint::check_replay(&state, point, &entries).is_err());
    }

    #[test]
    fn direct_position_transfer_and_undo_never_move_trade_fees_or_reserve() {
        let mut parent = PalwChainStateV2::genesis();
        let mut ledger = route();
        let (model, owner, other) = (h(3), h(4), h(5));
        let initial = MarketAmounts::at_registration();
        let market = MarketAmounts { inventory: initial.inventory - 100, holders: 100, ..initial };
        ledger.aux.insert((TABLE, key(b'n', model.as_byte_slice())), borsh::to_vec(&market).unwrap());
        ledger.aux.insert((TABLE, wallet_position(model, owner)), borsh::to_vec(&100u128).unwrap());
        parent.kernel_route = Some(ledger);
        let params = PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let point = PalwBlockContextV2 { block: h(8), daa_score: 10, blue_score: 10, subsidy: 0 };
        let order =
            Order { genesis: h(1), model, bond: None, deadline: 20, side: Side::Transfer { recipient: other, atoms: 100, nonce: 0 } };
        for burn in [true, false] {
            let extras = PalwTransitionExtrasV1 { moe3_burn_only: burn, ..Default::default() };
            let mut b = TransitionBuilder::new(&parent, &params, false, false, false, false, &extras);
            fold_position(&mut b, &point, order, owner).unwrap();
            let n = b.entries.len();
            fold_position(&mut b, &point, order, owner).unwrap();
            assert_eq!(n, b.entries.len());
            let mut selected = b.state.clone();
            assert_eq!(selected.moe3_market(model), Some(market));
            assert_eq!(selected.moe3_wallet_atoms(model, other), 100);
            assert_eq!(selected.moe3_wallet_atoms(model, owner), 0);
            assert!(selected.pending_payouts.is_empty());
            for row in b.entries.iter().rev() {
                apply_delta_entry(&mut selected, row, true).unwrap();
            }
            assert_eq!(selected.moe3_wallet_atoms(model, owner), 100);
            assert_eq!(selected.moe3_next_nonce(model, owner).unwrap(), 0);
            for row in &b.entries {
                apply_delta_entry(&mut selected, row, false).unwrap();
            }
            assert_eq!(selected.moe3_market(model), Some(market));
            assert_eq!(selected.moe3_wallet_atoms(model, other), 100);
            assert_eq!(selected.moe3_next_nonce(model, owner).unwrap(), 1);
        }
    }
}
