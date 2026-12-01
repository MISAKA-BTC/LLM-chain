//! Ordinary MOE3 orders from the accepted transaction stream. The native
//! payer's ALL signature binds its inputs, order, cash sink and refund owner.
use super::*;
use super::{moe3_award::{position, row}, qf1_terminal_court::{TABLE, key}};
use crate::palw_model_market_v1::moe3::trade::{Creator, Trade};
use crate::tx::{ScriptPublicKey, VerifiableTransaction};

use crate::palw_native_resource_v1::{NativeCoverageV1, NativeHeapV1, native_enum, native_struct, native_tuple_struct};
native_enum!(Side; Buy { gross, min_atoms, sink_index }, Sell { atoms, min_net }, ClaimLegacy);
native_struct!(Order; genesis, model, bond, deadline, side);
native_tuple_struct!(AcceptedOrder; action);
native_enum!(AuthenticatedAction; Trade { order, payer, txid }, Legacy { model, deadline, owner, payer });

const CLAIM_TAG: &[u8; 8] = b"MOE3CL01";
pub const TAG: &[u8; 8] = b"MOE3AM01";
#[derive(Clone, Copy, Debug, Eq, PartialEq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub enum Side {
    Buy { gross: u64, min_atoms: u128, sink_index: u32 },
    Sell { atoms: u128, min_net: u64 },
    ClaimLegacy,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct Order {
    pub genesis: Hash64,
    pub model: Hash64,
    /// None selects an ordinary address balance. A Miner can sell its vested
    /// award from its bond balance using the certified payout address.
    pub bond: Option<PalwBondKeyV2>,
    pub deadline: u64,
    pub side: Side,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AcceptedOrder(AuthenticatedAction);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AuthenticatedAction {
    Trade { order: Order, payer: Hash64, txid: Hash64 },
    Legacy { model: Hash64, deadline: u64, owner: Hash64, payer: Hash64 },
}

impl AcceptedOrder {
    pub fn legacy_redemption(&self) -> Option<(Hash64, Hash64)> {
        match self.0 {
            AuthenticatedAction::Legacy { owner, payer, .. } => Some((owner, payer)),
            _ => None,
        }
    }
}

impl Order {
    pub fn payload(&self) -> Vec<u8> {
        let mut bytes = if self.side == Side::ClaimLegacy { CLAIM_TAG } else { TAG }.to_vec();
        borsh::to_writer(&mut bytes, self).expect("fixed MOE3 order");
        bytes
    }

    pub fn sink(&self, payer: Hash64) -> ScriptPublicKey {
        use sha3::{Digest, Sha3_512};
        let payload = Sha3_512::new().chain_update(b"MISAKA/private/MOE3/PQ-AMM-deposit/v1")
            .chain_update(self.payload()).chain_update(payer.as_bytes()).finalize().into();
        crate::mldsa87_primitives::p2pkh_mldsa87_spk(&payload)
    }

    pub fn accepted(tx: &impl VerifiableTransaction, genesis: Hash64) -> Option<AcceptedOrder> {
        Self::accepted_at(tx, genesis, false)
    }

    pub fn accepted_at(tx: &impl VerifiableTransaction, genesis: Hash64, migration_active: bool) -> Option<AcceptedOrder> {
        if tx.tx().subnetwork_id != crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE { return None; }
        let payload = &tx.tx().payload;
        let claim = migration_active && payload.starts_with(CLAIM_TAG);
        let order: Self = borsh::from_slice(payload.strip_prefix(if claim { CLAIM_TAG } else { TAG })?).ok()?;
        if (order.side == Side::ClaimLegacy) != claim { return None; }
        if order.genesis != genesis { return None; }
        let (payer, signer) = crate::mldsa87_primitives::authenticated_first_payer_key(tx)?;
        if claim {
            if order.bond.is_some() { return None; }
            let owner = crate::palw_model_market_v1::palw_model_holder_of_pubkey_v1(signer);
            return Some(AcceptedOrder(AuthenticatedAction::Legacy { model: order.model, deadline: order.deadline, owner, payer }));
        }
        if let Side::Buy { gross, sink_index, .. } = order.side {
            let out = tx.tx().outputs.get(sink_index as usize)?;
            if gross == 0 || out.value != gross || out.script_public_key != order.sink(payer) { return None; }
        }
        Some(AcceptedOrder(AuthenticatedAction::Trade { order, payer, txid: tx.tx().id() }))
    }
}

pub(super) fn wallet_position(model: Hash64, payer: Hash64) -> Vec<u8> {
    let mut key = row(b'h', model.as_byte_slice());
    key.extend_from_slice(payer.as_byte_slice());
    key
}

impl PalwChainStateV2 {
    pub fn moe3_wallet_atoms(&self, model: Hash64, payer: Hash64) -> u128 {
        self.kernel_route.as_ref().and_then(|r| r.aux_row(TABLE, &wallet_position(model, payer))).unwrap_or(0)
    }

    /// Fee entitlement is bound to the admitted class and its immutable origin.
    pub fn moe3_creator(&self, model: Hash64, daa: u64, cut: Option<u64>) -> Option<Creator> {
        let class = self.class(&model)?;
        let genesis: Option<Hash64> = self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'z', &model.as_bytes()));
        match (genesis, class.registrant_bond) {
            (Some(root), None) if root == class.artifact_root => Some(Creator::Genesis),
            (None, Some(_)) if self.effective_admission_at_cut(model, daa, cut).is_some() => Some(Creator::Registered),
            _ => None,
        }
    }

    fn order_quote(&self, order: Order, payer: Hash64, daa: u64, cut: Option<u64>) -> Option<(Trade, u128, Vec<u8>)> {
        if !matches!(crate::palw_model_market_v1::palw_model_sell_window_v1(daa, order.deadline),
            crate::palw_model_market_v1::PalwModelSellWindowV1::Live)
            || !self.model_mining_authorized_at_cut(order.model, daa, cut) { return None; }
        let market = self.moe3_market(order.model)?;
        let creator = self.moe3_creator(order.model, daa, cut)?;
        let (held, out_key) = if let Some(bond) = order.bond {
            if self.bond(&bond)?.payout_payload != payer { return None; }
            (self.moe3_position_atoms(order.model, bond), position(order.model, bond))
        } else {
            (self.moe3_wallet_atoms(order.model, payer), wallet_position(order.model, payer))
        };
        match order.side {
            Side::ClaimLegacy => None,
            Side::Buy { gross, min_atoms, .. } => {
                let quote = market.buy_atoms(gross, creator).ok()?;
                (quote.atoms >= min_atoms).then_some((quote, held.checked_add(quote.atoms)?, out_key))
            }
            Side::Sell { atoms, min_net } => {
                let quote = market.sell_atoms(atoms, creator).ok()?;
                (quote.cash.net >= min_net).then_some((quote, held.checked_sub(atoms)?, out_key))
            }
        }
    }
}

pub(super) fn fold(builder: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2, accepted: AcceptedOrder) -> Result<(), PalwStateV2Error> {
    let (order, payer, txid) = match accepted.0 {
        AuthenticatedAction::Legacy { model, deadline, owner, payer } => {
            use crate::palw_model_market_v1::{palw_model_sell_window_v1, PalwModelSellWindowV1};
            if palw_model_sell_window_v1(point.daa_score, deadline) == PalwModelSellWindowV1::Live
                && super::moe3_migration::claim_legacy_position(builder, model, owner, payer)? > 0 {
                builder.model_moves += 1;
            }
            return Ok(());
        }
        AuthenticatedAction::Trade { order, payer, txid } => (order, payer, txid),
    };
    let refund = |builder: &mut TransitionBuilder<'_>| {
        if let Side::Buy { gross, .. } = order.side {
            // Source-specific queue key. A retry/reorg replays the same UTXO
            // acceptance once. No still-spendable output pays this refund.
            builder.write_model_fee(point, &order.model, &txid, b"moe3-buy-refund", Some(payer), gross)?;
        }
        Ok(())
    };
    let Some((trade, held, out_key)) = builder.state.order_quote(order, payer, point.daa_score, builder.extras.current_protocol_cut) else { return refund(builder) };
    let selling = matches!(order.side, Side::Sell { .. });
    if builder.check_model_payout_room(TransitionBuilder::model_payout_rows_would_add(selling, false)).is_err() {
        return refund(builder);
    }
    if trade.cash.registrant > 0 {
        let Some(line) = builder.state.model_line_or_founding(&order.model) else { return refund(builder) };
        let fee = builder.distribute_model_leg(point, &order.model, &txid, b"moe3-trade", &line, trade.cash.registrant);
        match fee {
            Err(PalwStateV2Error::BondBudgetRefused(_)) => return refund(builder),
            Err(error) => return Err(error),
            Ok(_) => {}
        }
    }
    if selling {
        builder.write_model_fee(point, &order.model, &txid, b"moe3-sell", Some(payer), trade.cash.net)?;
    }
    builder.write_kernel_row_encoded_v1(TABLE, &key(b'n', &order.model.as_bytes()), Some(&trade.after))?;
    if held == 0 { builder.write_kernel_row(TABLE, out_key, None)?; } else {
        builder.write_kernel_row_encoded_v1(TABLE, &out_key, Some(&held))?;
    }
    builder.model_moves += 1;
    Ok(())
}
