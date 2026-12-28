//! RFC-0016 §§11.4, 11.8. The pending tail can outlive a block and
//! consecutive blocks can have the same DAA and move ordinal. Use only
//! identities already available in the selected clearing or fill rows.
use super::*;
use crate::palw_gc2::{
    public_activation::PublicActivationV1,
    public_court_activation_v1::{MAINNET_MARKET_VERSION, MAINNET_MDC_VERSION, PublicCourtActivationV1},
};

#[derive(Clone, Copy)]
pub enum SellerLeg {
    Auction { receipt: Hash64 },
    Continuous { block: Hash64, taker: Hash64 },
}

impl SellerLeg {
    /// For the Court-bound market only. Aggregate fills for this owner
    /// within one auction receipt or one incoming order. One fill alone
    /// does not identify the total amount paid or prove payment.
    pub fn payout_key(self, model: Hash64, seller: Hash64) -> Hash64 {
        let mut h = keyed(b"misaka-palw/state-v2/market-seller/v1");
        h.update(model.as_byte_slice());
        match self {
            Self::Auction { receipt } => {
                h.update(&[0]);
                h.update(receipt.as_byte_slice());
            }
            Self::Continuous { block, taker } => {
                h.update(&[1]);
                h.update(block.as_byte_slice());
                h.update(taker.as_byte_slice());
            }
        }
        h.update(seller.as_byte_slice());
        let mut bytes = finish(h).as_bytes();
        bytes[0] = PALW_STATE_V2_MODEL_PAYOUT_KEY_PREFIX;
        Hash64::from_bytes(bytes)
    }

    pub(super) fn queue(
        self,
        b: &mut TransitionBuilder<'_>,
        ctx: &PalwBlockContextV2,
        model: Hash64,
        seller: Hash64,
        amount: u64,
    ) -> Result<(), PalwStateV2Error> {
        if amount == 0 {
            return Ok(());
        }
        // The block preflight below checks the selected Court/P2 pair
        // once before the expiry pass, auctions and continuous orders.
        if b.extras.public_court_activation.is_none() {
            let leg: &[u8] = match self {
                Self::Auction { .. } => b"moe3-batch-sell",
                Self::Continuous { .. } => b"moe3-clob-sell",
            };
            b.write_model_fee(ctx, &model, &seller, leg, Some(seller), amount)?;
            return Ok(());
        }
        let key = self.payout_key(model, seller);
        if b.state.pending_payout(&key).is_some() {
            return Err(DeltaMismatch("duplicate market seller payment"));
        }
        b.check_model_payout_room(1)?;
        b.write_payout(key, Some(PalwPayoutV2 { payload: seller, amount }))
    }
}

// Both the transition and the read-only queue projection use the same
// market contract. No selection by DAA alone, trial amounts or local flags.
fn receipt_terms(
    stage: Option<&PublicCourtActivationV1>,
    public: Option<&PublicActivationV1>,
    profile: Profile,
) -> Result<bool, PalwStateV2Error> {
    match (stage, public) {
        (None, None) => Ok(false),
        (Some(stage), Some(public))
            if matches!(stage.version, MAINNET_MARKET_VERSION | MAINNET_MDC_VERSION)
                && stage.market.as_ref().map(|m| m.book) == Some(profile)
                && profile.activation_daa == public.manifest.activation_daa
                && public.validate_court_stage(stage).is_ok() =>
        {
            Ok(true)
        }
        _ => Err(DeltaMismatch("market seller settlement contract")),
    }
}

// fold_stage and the selected GC2 fold authenticated the immutable rows.
pub(super) fn check_contract(extras: &PalwTransitionExtrasV1, profile: Profile, daa: u64) -> Result<(), PalwStateV2Error> {
    if extras.batch_auction != Some(profile) || daa < profile.activation_daa {
        return Err(DeltaMismatch("market seller settlement boundary"));
    }
    let public = extras.gc2_protocol_profile.and_then(|p| p.public_activation());
    receipt_terms(extras.public_court_activation.as_ref(), public.as_ref(), profile).map(|_| ())
}

/// Read only the selected descriptors, including on a historical branch.
pub(super) fn selected(state: &PalwChainStateV2, profile: Profile) -> Result<bool, PalwStateV2Error> {
    let bad = |_| DeltaMismatch("inconsistent selected seller settlement");
    let stage = state.gc2_public_court().map_err(bad)?;
    let public = state.gc2_public_activation().map_err(bad)?;
    receipt_terms(stage.as_ref(), public.as_ref(), profile)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_gc2::mainnet_contract_tests::{market_exec_chain, market_exec_profile};
    use crate::palw_state_v2::block_preparation::queue_drain_workspace_v2::drain_consumed_queues_v2;

    fn terms() -> PalwTransitionExtrasV1 {
        let (stage, _, _) = market_exec_chain();
        PalwTransitionExtrasV1 {
            public_court_activation: Some(stage),
            gc2_protocol_profile: Some(market_exec_profile()),
            batch_auction: Some(stage.market.unwrap().book),
            ..Default::default()
        }
    }

    #[test]
    fn payout_identity_matches_fixed_bytes_from_the_order_observation() {
        // Independently encoded from the raw observation fields, without
        // serializing a Rust enum, presentation text, DAA or move count.
        let h = |byte| Hash64::from_bytes([byte; 64]);
        let auction = SellerLeg::Auction { receipt: h(3) };
        let fill = SellerLeg::Continuous { block: h(4), taker: h(5) };
        assert_eq!(
            auction.payout_key(h(1), h(2)).to_string(),
            "ff31986474ca305c6beca479a01ff88e91371dbc11b3b049592e740bfc8b6ae1bbee6733ad9276240b9704ab1f4778273ad387d7dc62ff79b0c78a28285d553c"
        );
        assert_eq!(
            fill.payout_key(h(1), h(2)).to_string(),
            "ff6a3b595551cb3e19bc6b0e1340787dfb74a2b2c4d7480c56d5a58501ff3e2533431b775316d52f48f666c21e0121fb77c9f12411963331e7656995131529ee"
        );
    }

    #[test]
    fn seller_keys_require_the_selected_market_and_original_p2_boundary() {
        let mut extras = terms();
        let p = extras.batch_auction.unwrap();
        let at = p.activation_daa;
        check_contract(&extras, p, at).unwrap();
        assert!(check_contract(&extras, p, at - 1).is_err());
        let altered = Profile { max_step_ms: p.max_step_ms + 1, ..p };
        assert!(check_contract(&extras, altered, at).is_err());
        let mut changed = extras.clone();
        changed.batch_auction = Some(altered);
        assert!(check_contract(&changed, altered, at).is_err());
        let stage = extras.public_court_activation.take();
        assert!(check_contract(&extras, p, at).is_err());
        extras.public_court_activation = stage;
        extras.gc2_protocol_profile = None;
        assert!(check_contract(&extras, p, at).is_err());
        extras.public_court_activation = None;
        check_contract(&extras, p, at).unwrap();
    }

    #[test]
    fn standalone_contract_keeps_the_original_model_move_keys() {
        let h = Hash64::from_u64_word;
        let params = PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let extras = PalwTransitionExtrasV1::default();
        let ctx = PalwBlockContextV2 { block: h(8), daa_score: 9, blue_score: 10, subsidy: 0 };
        let mut b = TransitionBuilder::new(&PalwChainStateV2::genesis(), &params, false, false, false, false, &extras);
        let (model, seller) = (h(61), h(62));
        for (source, leg) in [
            (SellerLeg::Auction { receipt: h(10) }, b"moe3-batch-sell".as_slice()),
            (SellerLeg::Continuous { block: ctx.block, taker: h(11) }, b"moe3-clob-sell".as_slice()),
        ] {
            let old = model_payout_key(ctx.daa_score, b.model_moves, &model, &seller, leg);
            source.queue(&mut b, &ctx, model, seller, 100).unwrap();
            assert_eq!(b.state.pending_payout(&old), Some(&PalwPayoutV2 { payload: seller, amount: 100 }));
            assert!(b.state.pending_payout(&source.payout_key(model, seller)).is_none());
            b.model_moves += 1;
        }
    }

    #[test]
    fn equal_daa_and_move_leave_two_seller_rows_across_a_full_payout_prefix() {
        let h = Hash64::from_u64_word;
        let params = PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let extras = terms();
        let daa = extras.batch_auction.unwrap().activation_daa;
        let point = |block| PalwBlockContextV2 { block: h(block), daa_score: daa, blue_score: block, subsidy: 0 };
        let (model, seller) = (h(50), h(51));
        let (a, b) = (point(10), point(11));
        let auction = |block| SellerLeg::Auction { receipt: receipt_id(block, model, venue::ROUND_BASE, h(80)) };
        let fill = |block, taker| SellerLeg::Continuous { block, taker };
        assert_ne!(auction(a.block).payout_key(model, seller), fill(a.block, h(80)).payout_key(model, seller));
        assert_ne!(fill(a.block, h(81)).payout_key(model, seller), fill(a.block, h(80)).payout_key(model, seller));
        for (one, two) in [(auction(a.block), auction(b.block)), (fill(a.block, h(80)), fill(b.block, h(81)))] {
            let mut first = TransitionBuilder::new(&PalwChainStateV2::genesis(), &params, false, false, false, false, &extras);
            // These ordinary keys precede every market key.
            for i in 0..PALW_V2_MAX_PAYOUTS_PER_BLOCK {
                first.write_payout(h(i as u64 + 1), Some(PalwPayoutV2 { payload: h(55), amount: 1 })).unwrap();
            }
            let old = one.payout_key(model, seller);
            let new = two.payout_key(model, seller);
            assert_ne!(old, new);
            assert_eq!(old.as_bytes()[0], PALW_STATE_V2_MODEL_PAYOUT_KEY_PREFIX);
            assert_ne!(new, two.payout_key(h(52), seller));
            assert_ne!(new, two.payout_key(model, h(53)));
            one.queue(&mut first, &a, model, seller, 9025).unwrap();
            let start = first.state.state_root();
            let mut next = TransitionBuilder::new(&first.state, &params, false, false, false, false, &extras);
            drain_consumed_queues_v2(&mut next, &b).unwrap();
            assert_eq!(next.state.pending_payouts_iter().count(), 1);
            assert_eq!(first.model_moves, next.model_moves);
            two.queue(&mut next, &b, model, seller, 18050).unwrap();
            two.queue(&mut next, &b, model, h(53), 77).unwrap();
            let end = next.state.state_root();
            let edits = next.entries.len();
            for amount in [18050, 1] {
                assert!(two.queue(&mut next, &b, model, seller, amount).is_err());
            }
            assert_eq!(next.entries.len(), edits);
            assert_eq!(next.state.state_root(), end);
            assert_eq!(next.state.pending_payout(&old), Some(&PalwPayoutV2 { payload: seller, amount: 9025 }));
            assert_eq!(next.state.pending_payout(&new), Some(&PalwPayoutV2 { payload: seller, amount: 18050 }));
            assert_eq!(next.state.pending_payouts_iter().count(), 3);
            for entry in next.entries.iter().rev() {
                apply_delta_entry(&mut next.state, entry, true).unwrap();
            }
            assert_eq!(next.state.state_root(), start);
            for entry in &next.entries {
                apply_delta_entry(&mut next.state, entry, false).unwrap();
            }
            assert_eq!(next.state.state_root(), end);
            drain_consumed_queues_v2(&mut next, &point(12)).unwrap();
            assert_eq!(next.state.pending_payouts_iter().count(), 0);
        }
    }
}
