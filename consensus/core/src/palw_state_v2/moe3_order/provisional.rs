//! Market-only admission policy. No consensus delta, carriage or account is
//! duplicated. Restart and branch changes always rebuild from accepted records.
use super::{Order, POSITION_TAG, Side, TABLE, TAG};
use crate::{
    BlockHash, Hash64,
    palw_state_v2::{PalwDeltaEntryV2, PalwStateDeltaV2},
    tx::Transaction,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, borsh::BorshSerialize, borsh::BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct MarketLimitsV1 {
    pub max_blocks: u64,
    pub max_orders: u64,
    pub max_cash_flows: u64,
    pub max_account_orders: u64,
    pub max_model_orders: u64,
    pub max_delta_bytes: u64,
    pub max_changed_keys: u64,
    pub max_ram_bytes: u64,
    pub max_disk_bytes: u64,
    pub max_io_bytes: u64,
    pub max_replay_ops: u64,
    pub max_replay_millis: u64,
    pub reserve_bytes_per_order: u64,
    pub reserve_keys_per_order: u64,
}

impl MarketLimitsV1 {
    pub fn valid(&self) -> bool {
        [
            self.max_blocks,
            self.max_orders,
            self.max_cash_flows,
            self.max_account_orders,
            self.max_model_orders,
            self.max_io_bytes,
            self.max_replay_ops,
            self.max_replay_millis,
            self.reserve_bytes_per_order,
            self.reserve_keys_per_order,
        ]
        .into_iter()
        .all(|v| v > 0)
            && self.reserve_bytes_per_order <= self.max_delta_bytes
            && self.reserve_keys_per_order <= self.max_changed_keys
            && self.max_delta_bytes <= self.max_disk_bytes
            // Fixed logical floor for the two counter arrays. Native object
            // layout and allocation checks are local reader concerns.
            && self.max_ram_bytes > 2 * 256 * 8
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarketCheckpointV1 {
    pub profile: Hash64,
    pub block: BlockHash,
    pub state_root: Hash64,
    pub utxo_root: Hash64,
    pub evm_root: Hash64,
    pub accounting: Hash64,
}

/// The native state root commits to all accounting, including model payouts.
/// The ledger root also permits a separate reconciliation of the kernel burn.
pub fn accounting_root(state: &super::PalwChainStateV2) -> Option<Hash64> {
    state.kernel_route.as_ref().map(|r| r.ledger_root())
}

pub fn is_order(tx: &Transaction) -> bool {
    tx.subnetwork_id == crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
        && (tx.payload.starts_with(TAG) || tx.payload.starts_with(POSITION_TAG) || tx.payload.starts_with(super::batch::TAG))
}

#[derive(Clone, Copy)]
struct Charge {
    model: Hash64,
    accounts: [Option<Hash64>; 3],
    cash: bool,
}

impl Charge {
    // This only meters traffic. The ordinary accepted_at + fold still check
    // signatures, inputs, deposits, original price limits and allowance.
    fn parse(tx: &Transaction, genesis: Hash64) -> Option<Self> {
        use crate::mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN, push_data2};
        let (tag, payload) = tx.payload.split_at_checked(TAG.len())?;
        let order: Order = borsh::from_slice(payload).ok()?;
        if tag != order.tag() || order.genesis != genesis {
            return None;
        }
        let (_, tail) = push_data2::<{ MLDSA87_SIGNATURE_LEN + 1 }>(&tx.inputs.first()?.signature_script)?;
        let (key, tail) = push_data2::<MLDSA87_PUBKEY_LEN>(tail)?;
        if !tail.is_empty() {
            return None;
        }
        let signer = kaspa_hashes::blake2b_512_address_payload(key);
        let (other, third) = match order.side {
            Side::TransferFrom { owner, recipient, .. } => (Some(owner), Some(recipient)),
            Side::Approve { spender, .. } => (Some(spender), None),
            Side::Transfer { recipient, .. } => (Some(recipient), None),
            _ => (None, None),
        };
        Some(Self {
            model: order.model,
            accounts: [Some(signer), other, third],
            cash: matches!(
                order.side,
                Side::Buy { .. } | Side::Sell { .. } | Side::Limit { .. } | Side::Replace { .. } | Side::Cancel { .. }
            ),
        })
    }
}

/// Fixed counters can conservatively defer an unrelated order on collision.
/// They never undercount an account, grow with chain length or change validity.
pub struct MarketWindowV1 {
    pub checkpoint: MarketCheckpointV1,
    limits: MarketLimitsV1,
    accounts: [u64; 256],
    models: [u64; 256],
    blocks: u64,
    orders: u64,
    cash: u64,
    bytes: u64,
    keys: u64,
    disk: u64,
    template_started: bool,
}

impl MarketWindowV1 {
    pub fn new(limits: MarketLimitsV1, checkpoint: MarketCheckpointV1) -> Option<Self> {
        limits.valid().then_some(Self {
            checkpoint,
            limits,
            accounts: [0; 256],
            models: [0; 256],
            blocks: 0,
            orders: 0,
            cash: 0,
            bytes: 0,
            keys: 0,
            disk: 0,
            template_started: false,
        })
    }

    fn charge(&mut self, order: Charge, reserve: bool) -> bool {
        let l = self.limits;
        let model = order.model.as_byte_slice()[0] as usize;
        let slots = order.accounts.map(|id| id.map(|h| h.as_byte_slice()[0] as usize));
        if self.orders >= l.max_orders
            || self.models[model] >= l.max_model_orders
            || (order.cash && self.cash >= l.max_cash_flows)
            || slots.iter().flatten().any(|&i| self.accounts[i] >= l.max_account_orders)
        {
            return false;
        }
        if reserve && !self.record_usage(!self.template_started, l.reserve_bytes_per_order, l.reserve_keys_per_order) {
            return false;
        }
        self.template_started |= reserve;
        self.orders += 1;
        self.cash += u64::from(order.cash);
        self.models[model] += 1;
        for (index, slot) in slots.iter().enumerate() {
            if let Some(i) = slot
                && !slots[..index].contains(slot)
            {
                self.accounts[*i] += 1;
            }
        }
        true
    }

    pub fn record_accepted(&mut self, tx: &Transaction, genesis: Hash64) -> bool {
        !is_order(tx) || Charge::parse(tx, genesis).is_none_or(|order| self.charge(order, false))
    }

    pub fn reserve_template_order(&mut self, tx: &Transaction, genesis: Hash64) -> bool {
        !is_order(tx) || Charge::parse(tx, genesis).is_some_and(|order| self.charge(order, true))
    }

    fn record_usage(&mut self, block: bool, bytes: u64, keys: u64) -> bool {
        if (block && self.blocks >= self.limits.max_blocks)
            || bytes > self.limits.max_delta_bytes - self.bytes
            || keys > self.limits.max_changed_keys - self.keys
            || !self.retain_disk(bytes)
        {
            return false;
        }
        self.blocks += u64::from(block);
        self.bytes += bytes;
        self.keys += keys;
        true
    }

    // Pinned acceptance and transaction archive extents on blocks carrying
    // market orders. Repeated references can only overestimate the live set.
    pub fn retain_disk(&mut self, extent: u64) -> bool {
        if extent > self.limits.max_disk_bytes - self.disk {
            return false;
        }
        self.disk += extent;
        true
    }

    /// Charge the full serialized native row on market-bearing blocks,
    /// including its fee, reward, nonce and refund entries. Other history
    /// only consumes the common reader's work and I/O budgets.
    pub fn record_delta(&mut self, delta: &PalwStateDeltaV2, extent: u64, has_order: bool) -> bool {
        let market = has_order
            || delta.entries.iter().any(|entry| match entry {
                PalwDeltaEntryV2::KernelRouteRow { table, key, .. } if *table == TABLE => {
                    key.starts_with(b"MOE3") || (key.len() == 65 && key[0] == b'n')
                }
                PalwDeltaEntryV2::ModelMarket { .. } | PalwDeltaEntryV2::ModelPosition { .. } => true,
                _ => false,
            });
        !market || self.record_usage(true, extent, delta.entries.len() as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};
    use crate::palw_model_market_v1::moe3::{MarketAmounts, trade::Creator};
    use crate::palw_state_v2::{
        moe3_order::{AcceptedOrder, AuthenticatedAction, fold},
        qf1_terminal_court::key,
        *,
    };
    use misaka_palw_kernel::rows::LedgerScalarsV1;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn limits() -> MarketLimitsV1 {
        MarketLimitsV1 {
            max_blocks: 2,
            max_orders: 5,
            max_cash_flows: 2,
            max_account_orders: 4,
            max_model_orders: 4,
            max_delta_bytes: 1024,
            max_changed_keys: 20,
            max_ram_bytes: 32768,
            max_disk_bytes: 4096,
            max_io_bytes: 10240,
            max_replay_ops: 50,
            max_replay_millis: 1000,
            reserve_bytes_per_order: 256,
            reserve_keys_per_order: 4,
        }
    }

    #[test]
    fn tx08_reservation_is_atomic_and_branch_local() {
        let checkpoint =
            MarketCheckpointV1 { profile: h(1), block: h(2), state_root: h(3), utxo_root: h(4), evm_root: h(5), accounting: h(6) };
        let charge = Charge { model: h(1), accounts: [Some(h(2)), Some(h(2)), None], cash: true };
        let mut window = MarketWindowV1::new(limits(), checkpoint).unwrap();
        assert!(window.charge(charge, false));
        assert!(window.record_usage(true, 512, 12));
        assert!(window.charge(charge, true));
        assert!(!window.charge(charge, true));
        assert!(window.charge(Charge { cash: false, ..charge }, true));
        assert_eq!((window.blocks, window.bytes, window.orders, window.keys), (2, 1024, 3, 20));
        assert!(!window.record_usage(true, u64::MAX, 0));
        assert!(window.retain_disk(3072));
        assert!(!window.retain_disk(1));
        assert!(!window.charge(Charge { cash: false, ..charge }, true));
        let mut next = MarketWindowV1::new(limits(), checkpoint).unwrap();
        assert!(next.charge(charge, true));
        assert_eq!((next.blocks, next.orders, next.bytes), (1, 1, 256));
        assert!(MarketWindowV1::new(MarketLimitsV1 { max_ram_bytes: 1, ..limits() }, checkpoint).is_none());
    }

    /// Native fold regression. The buy's accepted input and the second
    /// market's funding are supplied at the already-authenticated boundary.
    /// UTXO provenance and EVM execution remain integration test obligations.
    #[test]
    fn tx06_native_two_market_suffix_reverts_prices_allowance_nonce_and_payout() {
        let params = PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let mut state = PalwChainStateV2::genesis();
        let mut route =
            PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, LedgerScalarsV1 { daa: 7, burned: 0 });
        let (first, second) = (h(10), h(11));
        let initial = MarketAmounts::at_registration();
        for model in [first, second] {
            state.classes.insert(
                model,
                PalwClassStateV2 {
                    artifact_root: model,
                    slash_value_per_pwu: 1,
                    pwu_rule: PalwPwuRuleV2::MaxPerAttempt(1),
                    status: PalwClassStatusV2::Active,
                    registered_daa: 0,
                    registrant_bond: None,
                    fused_attention: false,
                },
            );
            route.aux.insert((TABLE, key(b'z', model.as_byte_slice())), borsh::to_vec(&model).unwrap());
            route.aux.insert((TABLE, key(b'n', model.as_byte_slice())), borsh::to_vec(&initial).unwrap());
        }
        state.kernel_route = Some(route);
        let root = state.state_root();
        let extras = PalwTransitionExtrasV1 { current_protocol_cut: Some(1), ..Default::default() };
        let point = PalwBlockContextV2 { block: h(50), daa_score: 11, blue_score: 10, subsidy: 0 };
        let mut builder = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
        let (a, b, c, d) = (h(21), h(22), h(23), h(24));
        let gross = 1000 * 100_000_000u64;
        let buy = initial.buy_atoms(gross, Creator::Genesis).unwrap();
        let atoms = buy.atoms;
        let sale = buy.after.sell_atoms(atoms, Creator::Genesis).unwrap();
        let next = initial.buy_atoms(sale.cash.net, Creator::Genesis).unwrap();
        let orders = [
            (a, first, Side::Buy { gross, min_atoms: atoms, sink_index: 1 }),
            (a, first, Side::Approve { spender: b, atoms, nonce: 0 }),
            (b, first, Side::TransferFrom { owner: a, recipient: c, atoms, nonce: 0 }),
            (c, first, Side::Transfer { recipient: d, atoms, nonce: 0 }),
            (d, first, Side::Sell { atoms, min_net: sale.cash.net }),
            (d, second, Side::Buy { gross: sale.cash.net, min_atoms: next.atoms, sink_index: 1 }),
        ];
        let action = |idx: usize| {
            let (payer, model, side) = orders[idx];
            AcceptedOrder(AuthenticatedAction::Trade {
                order: Order { genesis: h(1), model, bond: None, deadline: 12, side },
                payer,
                txid: h(idx as u64 + 100),
            })
        };
        for i in 0..orders.len() {
            fold(&mut builder, &point, action(i)).unwrap();
            if i == 2 {
                let once = builder.state.state_root();
                fold(&mut builder, &point, action(i)).unwrap();
                assert_eq!(once, builder.state.state_root());
            }
        }
        assert_eq!(builder.state.moe3_market(first), Some(sale.after));
        assert_eq!(builder.state.moe3_market(second), Some(next.after));
        assert_eq!(builder.state.moe3_wallet_atoms(second, d), next.atoms);
        assert_eq!(builder.state.moe3_next_nonce(first, b), Ok(1));
        let payout = super::super::sell_payout_key(point.daa_score, 4, &first, &h(104));
        assert_eq!(builder.state.pending_payout(&payout).unwrap().amount, sale.cash.net);
        let latest = builder.state.state_root();
        let encoded = borsh::to_vec(&builder.entries).unwrap();
        let journal = borsh::from_slice::<Vec<PalwDeltaEntryV2>>(&encoded).unwrap();
        for entry in journal.iter().rev() {
            apply_delta_entry(&mut builder.state, entry, true).unwrap();
        }
        assert_eq!(builder.state.state_root(), root);
        assert_eq!(builder.state.moe3_next_nonce(first, b), Ok(0));
        assert!(builder.state.pending_payout(&payout).is_none());

        // With the original funding removed, a stale transfer and sale
        // have no source. A competing buy moves the price, so the unchanged
        // original limit must refund rather than fill at the new price.
        let mut branch = TransitionBuilder::new(&builder.state, &params, false, false, false, false, &extras);
        fold(&mut branch, &point, action(2)).unwrap();
        fold(&mut branch, &point, action(4)).unwrap();
        assert_eq!(branch.state.state_root(), root);
        let competitor = AcceptedOrder(AuthenticatedAction::Trade {
            order: Order { genesis: h(1), model: first, bond: None, deadline: 12, side: orders[0].2 },
            payer: c,
            txid: h(200),
        });
        fold(&mut branch, &point, competitor).unwrap();
        fold(&mut branch, &point, action(0)).unwrap();
        assert_eq!(branch.state.moe3_wallet_atoms(first, a), 0);
        assert_eq!(branch.state.moe3_wallet_atoms(first, c), atoms);
        assert_eq!(branch.state.moe3_market(first), Some(buy.after));
        assert_eq!(branch.state.moe3_market(second), Some(initial));
        assert_eq!(branch.state.pending_payout(&palw_model_refund_payout_key_v1(&h(100))).unwrap().amount, gross);
        drop(branch);
        for entry in &journal {
            apply_delta_entry(&mut builder.state, entry, false).unwrap();
        }
        assert_eq!(builder.state.state_root(), latest);
    }
}
