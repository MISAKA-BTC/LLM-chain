//! Market-only admission policy. No consensus delta, carriage or account is
//! duplicated. Restart and branch changes always rebuild from accepted records.
use super::{Order, POSITION_TAG, Side, TABLE, TAG, batch::venue};
use crate::{
    BlockHash, Hash64,
    palw_native_resource_v1::NativeChainStateV1,
    palw_state_v2::{PalwDeltaEntryV2, PalwStateDeltaV2},
    tx::Transaction,
};
use std::sync::Arc;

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
    /// RFC-0018 §11.1. A release must select the complete envelope explicitly.
    /// This constant is never a fallback for absent or older transaction terms.
    pub const T13_MARKET_1: Self = Self {
        max_blocks: 43_200,
        max_orders: 131_072,
        max_cash_flows: 131_072,
        max_account_orders: 4_096,
        max_model_orders: 65_536,
        max_delta_bytes: 4_294_967_296,
        max_changed_keys: 8_388_608,
        max_ram_bytes: 134_217_728,
        max_disk_bytes: 17_179_869_184,
        max_io_bytes: 34_359_738_368,
        max_replay_ops: 2_147_483_648,
        max_replay_millis: 120_000,
        reserve_bytes_per_order: 32_768,
        reserve_keys_per_order: 64,
    };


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

    pub fn require_t13_market_1(self) -> Result<(), &'static str> {
        if self != Self::T13_MARKET_1 || !self.valid() {
            return Err("T13-MARKET-1 requires the complete RFC-0018 provisional resource limits");
        }
        Ok(())
    }

    /// Count every retained block, including blocks without market activity.
    /// Only a reader can inspect a full suffix without a new candidate.
    pub fn suffix_allowance(self, candidate: bool) -> Option<u64> {
        self.max_blocks.checked_sub(u64::from(candidate))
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
        && (tx.payload.starts_with(TAG)
            || tx.payload.starts_with(POSITION_TAG)
            || tx.payload.starts_with(super::CLAIM_TAG)
            || tx.payload.starts_with(super::batch::TAG))
}

#[derive(Clone, Copy)]
struct Charge {
    model: Hash64,
    accounts: [Option<Hash64>; 3],
    cash: bool,
}

pub(crate) fn order_input(tx: &Transaction, genesis: Option<Hash64>) -> Option<(Order, &[u8; crate::mldsa87_primitives::MLDSA87_PUBKEY_LEN])> {
    use crate::mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN, push_data2};
    let (tag, payload) = tx.payload.split_at_checked(TAG.len())?;
    let order: Order = borsh::from_slice(payload).ok()?;
    if tag != order.tag() || genesis.is_some_and(|expected| order.genesis != expected) {
        return None;
    }
    let (_, tail) = push_data2::<{ MLDSA87_SIGNATURE_LEN + 1 }>(&tx.inputs.first()?.signature_script)?;
    let (key, tail) = push_data2::<MLDSA87_PUBKEY_LEN>(tail)?;
    if !tail.is_empty() {
        return None;
    }
    Some((order, key))
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct TemplateNonce {
    genesis: Hash64,
    model: Hash64,
    payer: Hash64,
    nonce: u64,
}

impl TemplateNonce {
    pub fn previous(self) -> Option<Self> {
        Some(Self { nonce: self.nonce.checked_sub(1)?, ..self })
    }
}

/// Local dependency hint only. Both rows must name the same genesis, market
/// and first payer. This shape check neither authenticates the payer nor
/// reserves a nonce. Admission still uses the configured genesis and state.
pub fn template_nonce_hint(tx: &Transaction) -> Option<TemplateNonce> {
    template_nonce_period_hint(tx).map(|(key, _)| key)
}

/// A market has a single effective phase/period throughout its block fold.
/// POSITION shares the payer sequence but does not sign an auction period.
/// The period qualifies a possible edge, never the ledger's nonce key.
pub fn template_nonce_period_hint(tx: &Transaction) -> Option<(TemplateNonce, Option<u64>)> {
    if tx.subnetwork_id != crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
        || !(tx.payload.starts_with(super::batch::TAG) || tx.payload.starts_with(POSITION_TAG))
    {
        return None;
    }
    let (order, key) = order_input(tx, None)?;
    let (nonce, period) = match order.side {
        // Continuous cancels execute before all new limits. No candidate
        // limit can satisfy their nonce, even if it precedes them on wire.
        Side::Cancel { period, .. }
            if venue::internal_period(venue::period_v7(period), period) == Some(venue::CONTINUOUS) => return None,
        // Keep the signed word for dependencies. Two versions naming the
        // same internal auction slot cannot unblock one another.
        Side::Limit { period, nonce, .. } | Side::Replace { period, nonce, .. } | Side::Cancel { period, nonce, .. } => (nonce, Some(period)),
        Side::Transfer { nonce, .. } | Side::Approve { nonce, .. } | Side::TransferFrom { nonce, .. } => (nonce, None),
        _ => return None,
    };
    (nonce != u64::MAX).then(|| {
        let payer = kaspa_hashes::blake2b_512_address_payload(key);
        (TemplateNonce { genesis: order.genesis, model: order.model, payer, nonce }, period)
    })
}

impl Charge {
    // This only meters traffic. The ordinary accepted_at + fold still check
    // signatures, inputs, deposits, original price limits and allowance.
    fn parse(tx: &Transaction, genesis: Hash64) -> Option<(Self, Order)> {
        let (order, key) = order_input(tx, Some(genesis))?;
        let signer = kaspa_hashes::blake2b_512_address_payload(key);
        let (other, third) = match order.side {
            Side::TransferFrom { owner, recipient, .. } => (Some(owner), Some(recipient)),
            Side::Approve { spender, .. } => (Some(spender), None),
            // Migration consumes the old holder record and credits the payer's wallet.
            Side::ClaimLegacy => (Some(crate::palw_model_market_v1::palw_model_holder_of_pubkey_v1(key)), None),
            Side::Transfer { recipient, .. } => (Some(recipient), None),
            _ => (None, None),
        };
        let charge = Self {
            model: order.model,
            accounts: [Some(signer), other, third],
            cash: matches!(
                order.side,
                Side::Buy { .. } | Side::Sell { .. } | Side::Limit { .. } | Side::Replace { .. } | Side::Cancel { .. }
            ),
        };
        Some((charge, order))
    }
}

/// Only successful local candidates occupy this list. Accepted history
/// remains charged until the protected checkpoint advances, even when an
/// order has since filled or been cancelled.
struct ListingCandidate {
    model: Hash64,
    owner: Hash64,
    nonce: u64,
    target: Option<Hash64>,
}

impl ListingCandidate {
    fn conflicts(&self, other: &Self) -> bool {
        (self.model, self.owner, self.nonce) == (other.model, other.owner, other.nonce)
            || (self.target.is_some() && self.target == other.target)
    }
}

/// Fixed counters can conservatively defer an unrelated order on collision.
/// They never undercount an account, grow with chain length or change validity.
pub struct MarketWindowV1 {
    pub checkpoint: MarketCheckpointV1,
    // Share the native owner, including its allocation lease, for one selection.
    // The settled checkpoint alone cannot tell whether a round is still open.
    selected: Option<Arc<NativeChainStateV1>>,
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
    candidates: Vec<ListingCandidate>,
}

/// Accepted suffix only. No pending mempool holds or candidate charges.
/// Account/model counters are conservative hash buckets, never balances.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MarketCapacityV1 {
    pub checkpoint: MarketCheckpointV1,
    pub latest_root: Hash64,
    pub suffix_blocks: u64,
    pub market_blocks: u64,
    pub orders: u64,
    pub cash_flows: u64,
    pub delta_bytes: u64,
    pub changed_keys: u64,
    pub disk_bytes: u64,
    pub peak_account_bucket: u64,
    pub peak_model_bucket: u64,
    pub carriers: Option<crate::palw_state_v2::exec_carrier::throughput::CarrierCounts>,
}

impl crate::palw_state_v2::PalwChainStateV2 {
    /// Hot-path identity check for a tip restored from the selected history.
    /// Check the parent's own DAA, even if this candidate is the first at H.
    /// The full cycle/assignment audit belongs to cold restore.
    pub fn market_window_contract_matches_v1(&self, params: &crate::config::params::Params) -> bool {
        let Some(point) = self.last_point() else { return false };
        // The Genesis parent has no auction clock yet, including at H=0.
        let expected = if point.block == params.genesis.hash { None } else { params.listing_contract_at(point.daa_score) };
        let Some(route) = self.kernel_route.as_ref() else { return expected.is_none() };
        venue::control::check_contract(route, expected).is_ok()
    }
}

impl MarketWindowV1 {
    pub fn accepted_capacity(
        &self, suffix_blocks: u64, latest_root: Hash64,
        carriers: Option<crate::palw_state_v2::exec_carrier::throughput::CarrierCounts>,
    ) -> Option<MarketCapacityV1> {
        if self.template_started || suffix_blocks < self.blocks || suffix_blocks > self.limits.max_blocks
            || latest_root == Hash64::default() || (suffix_blocks == 0 && latest_root != self.checkpoint.state_root)
        {
            return None;
        }
        Some(MarketCapacityV1 {
            checkpoint: self.checkpoint, latest_root, suffix_blocks, market_blocks: self.blocks,
            orders: self.orders, cash_flows: self.cash, delta_bytes: self.bytes, changed_keys: self.keys, disk_bytes: self.disk,
            peak_account_bucket: *self.accounts.iter().max()?, peak_model_bucket: *self.models.iter().max()?, carriers,
        })
    }


    pub fn new(limits: MarketLimitsV1, checkpoint: MarketCheckpointV1) -> Option<Self> {
        Self::with_selected_tip(limits, checkpoint, None)
    }

    pub fn with_selected_tip(
        limits: MarketLimitsV1,
        checkpoint: MarketCheckpointV1,
        selected: Option<Arc<NativeChainStateV1>>,
    ) -> Option<Self> {
        limits.valid().then_some(Self {
            checkpoint,
            selected,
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
            candidates: Vec::new(),
        })
    }

    fn charge(&mut self, order: Charge, reserve: bool) -> bool {
        self.charge_if(order, reserve, || true)
    }

    fn charge_if(&mut self, order: Charge, reserve: bool, reserve_payout: impl FnOnce() -> bool) -> bool {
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
        let prior = (self.blocks, self.bytes, self.keys, self.disk);
        if reserve && !self.record_usage(!self.template_started, l.reserve_bytes_per_order, l.reserve_keys_per_order) {
            return false;
        }
        // Check the payout only after all cheap local bounds. Its refusal
        // restores the provisional counters before another order is tried.
        if !reserve_payout() {
            (self.blocks, self.bytes, self.keys, self.disk) = prior;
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
        !is_order(tx) || Charge::parse(tx, genesis).is_none_or(|(charge, _)| self.charge(charge, false))
    }

    /// The signed T13 profile cannot drop traffic whose cost is unknown.
    /// Refuse the local read, without rejecting an accepted block or changing
    /// the legacy reader's classification of unrecognized envelopes.
    pub fn record_t13_accepted(&mut self, tx: &Transaction, genesis: Hash64) -> bool {
        !self.template_started
            && self.limits == MarketLimitsV1::T13_MARKET_1
            && (!is_order(tx) || Charge::parse(tx, genesis).is_some_and(|(order, _)| self.charge(order, false)))
    }

    /// Enter the candidate phase only after complete replay. The immutable
    /// tip may still have open orders predating the checkpoint. Reserve their
    /// possible settlement plus all fixed work once, in addition to history.
    /// Subsequent charges for new actions share this block and each reserve
    /// only the incremental signed amount. A dropped window releases both.
    pub fn reserve_t13_template(&mut self, book: super::batch::Profile) -> Option<()> {
        if self.template_started || self.limits != MarketLimitsV1::T13_MARKET_1 {
            return None;
        }
        let selected = self.selected.as_deref()?;
        let held = book.t13_obligations(selected)?;
        self.record_usage(true, held.delta_bytes, held.changed_keys).then_some(())?;
        self.template_started = true;
        Some(())
    }

    pub fn reserve_template_order(&mut self, tx: &Transaction, genesis: Hash64) -> bool {
        !is_order(tx) || Charge::parse(tx, genesis).is_some_and(|(charge, _)| self.charge(charge, true))
    }

    /// Local candidate screening only. Never reclassify a historical order
    /// or spend a provisional slot on a limit outside the signed phase.
    pub fn reserve_template_order_at(
        &mut self,
        tx: &Transaction,
        genesis: Hash64,
        daa: u64,
        batch: Option<super::batch::Profile>,
    ) -> bool {
        self.reserve_template_order_if(tx, genesis, daa, batch, || true)
    }

    /// The payout check must leave its own counter untouched on refusal.
    /// A successful payout reservation is the last fallible operation.
    pub fn reserve_template_order_if(
        &mut self,
        tx: &Transaction,
        genesis: Hash64,
        daa: u64,
        batch: Option<super::batch::Profile>,
        reserve_payout: impl FnOnce() -> bool,
    ) -> bool {
        if !is_order(tx) {
            return reserve_payout();
        }
        let Some((charge, order)) = Charge::parse(tx, genesis) else { return false };
        if order.tag() != super::batch::TAG {
            return self.charge_if(charge, true, reserve_payout);
        }
        let Some(profile) = batch.filter(|p| p.activation_daa <= daa && p.valid()) else { return false };
        if profile.listing.is_none() {
            let (Side::Limit { period, .. } | Side::Cancel { period, .. }) = order.side else { return false };
            return !venue::period_v7(period) && self.charge_if(charge, true, reserve_payout);
        }
        let Some(owner) = charge.accounts[0] else { return false };
        let Some(tip) = self.selected.as_ref() else { return false };
        let (nonce, target) = match order.side {
            Side::Limit { nonce, .. } => (nonce, None),
            Side::Cancel { nonce, target, period } | Side::Replace { nonce, target, period, .. } => {
                if !tip.batch_order_owned_by(order.model, target, owner, period) {
                    return false;
                }
                (nonce, Some(target))
            }
            _ => return false,
        };
        // A preceding order in the same effective block may advance the
        // nonce. An already consumed nonce can never become valid here.
        let candidate = ListingCandidate { model: order.model, owner, nonce, target };
        if self.candidates.len() >= profile.max_orders as usize
            || self.candidates.iter().any(|reserved| reserved.conflicts(&candidate))
            || !tip.moe3_next_nonce(order.model, owner).is_ok_and(|next| nonce >= next)
            || !tip.selected_listing_accepts(profile, order, daa).unwrap_or(false)
        {
            return false;
        }
        // Allocate only after suffix replay. The native fold admits at most
        // max_orders listing actions, including continuous cancellations.
        // No allocation or other fallible work follows payout reservation.
        if self.candidates.is_empty() {
            let free = self.limits.max_ram_bytes.saturating_sub(size_of::<Self>() as u64);
            let capacity = u64::from(profile.max_orders)
                .min(self.limits.max_orders - self.orders)
                .min(self.limits.max_cash_flows - self.cash)
                .min(free / size_of::<ListingCandidate>() as u64);
            if capacity == 0 || self.candidates.try_reserve_exact(capacity as usize).is_err() {
                return false;
            }
        }
        if self.candidates.len() == self.candidates.capacity() || !self.charge_if(charge, true, reserve_payout) {
            return false;
        }
        self.candidates.push(candidate);
        true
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
        if self.template_started {
            return false;
        }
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
    fn t13_market_one_binds_every_axis_and_protects_the_full_checkpoint_suffix() {
        let limits = MarketLimitsV1::T13_MARKET_1;
        limits.require_t13_market_1().unwrap();
        let raw = borsh::to_vec(&limits).unwrap();
        assert_eq!(raw.len(), 14 * 8);
        for i in 0..14 {
            let mut altered = raw.clone();
            altered[i * 8] ^= 1;
            let changed: MarketLimitsV1 = borsh::from_slice(&altered).unwrap();
            assert!(changed.require_t13_market_1().is_err());
        }
        assert_eq!(limits.suffix_allowance(true), Some(43_199));
        assert_eq!(limits.suffix_allowance(false), Some(43_200));
        let checkpoint = MarketCheckpointV1 {
            profile: h(1), block: h(2), state_root: h(3), utxo_root: h(4), evm_root: h(5), accounting: h(6),
        };
        let mut w = MarketWindowV1::new(limits, checkpoint).unwrap();
        assert!(w.accepted_capacity(43_200, h(9), None).is_some());
        for count in [43_201, 86_400] {
            assert!(w.accepted_capacity(count, h(9), None).is_none());
        }
        let charge = Charge { model: h(1), accounts: [Some(h(2)), None, None], cash: true };
        let bytes = limits.max_delta_bytes - limits.reserve_bytes_per_order;
        let keys = limits.max_changed_keys - limits.reserve_keys_per_order;
        assert!(w.record_usage(true, bytes, keys));
        assert!(!w.charge_if(charge, true, || false));
        assert_eq!((w.bytes, w.keys, w.disk), (bytes, keys, bytes));
        assert!(w.charge(charge, true));
        assert!(!w.charge(charge, true));
        assert_eq!((w.orders, w.bytes, w.keys), (1, limits.max_delta_bytes, limits.max_changed_keys));
    }

    #[test]
    fn capacity_distinguishes_full_suffix_and_candidate_reservations() {
        let checkpoint = MarketCheckpointV1 { profile:h(1),block:h(2),state_root:h(3),utxo_root:h(4),evm_root:h(5),accounting:h(6) };
        let mut window = MarketWindowV1::new(limits(),checkpoint).unwrap();
        assert!(window.accepted_capacity(0, h(9), None).is_none());
        assert!(window.accepted_capacity(0, h(3), None).is_some());
        assert!(window.record_usage(true, 16, 1));
        assert!(window.accepted_capacity(0, h(3), None).is_none());
        assert!(window.accepted_capacity(3, h(9), None).is_none());
        let full=window.accepted_capacity(2, h(9), None).unwrap();
        assert_eq!((full.suffix_blocks,full.market_blocks,full.delta_bytes,full.disk_bytes),(2,1,16,16));
        assert!(window.charge(Charge {model:h(9),accounts:[Some(h(1)),None,None],cash:true},true));
        assert!(window.accepted_capacity(2, h(9), None).is_none());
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

    #[test]
    fn t13_template_replaces_history_charges_once_and_defers_only_new_operations() {
        use crate::palw_model_market_v1::moe3::auction::listing::SWITCH_MS;
        use crate::palw_state_v2::moe3_order::batch::{Profile, venue};
        let book = Profile {
            activation_daa: 10,
            max_step_ms: 500,
            max_tick: 150,
            max_lots: 50,
            max_orders: 64,
            lot_atoms: 1,
            listing: Some(venue::Policy { low: 95, reference: 100, high: 105, max_matches: 4 }),
            mdc: None,
        };
        let checkpoint =
            MarketCheckpointV1 { profile: h(1), block: h(2), state_root: h(3), utxo_root: h(4), evm_root: h(5), accounting: h(6) };
        let selected = Arc::new(NativeChainStateV1::from_owner_reserved_v1(
            venue::tests::metering_tip(h(7), book, SWITCH_MS, h(8)), None,
        ));
        let limits = MarketLimitsV1::T13_MARKET_1;
        let window = || MarketWindowV1::with_selected_tip(limits, checkpoint, Some(selected.clone())).unwrap();
        let fixed = book.t13_market_budget(0).unwrap();
        let mut prior = window();
        assert!(prior.accepted_capacity(limits.max_blocks, h(11), None).is_some());
        assert!(prior.accepted_capacity(limits.max_blocks + 1, h(11), None).is_none());
        assert!(prior.record_usage(false, limits.max_delta_bytes - fixed.delta_bytes + 1, 0));
        let before = (prior.blocks, prior.bytes, prior.keys, prior.disk);
        assert_eq!(prior.reserve_t13_template(book), None);
        assert_eq!((prior.blocks, prior.bytes, prior.keys, prior.disk), before);
        assert!(!prior.template_started);

        let mut next = window();
        let bytes = limits.max_delta_bytes - fixed.delta_bytes - limits.reserve_bytes_per_order;
        let keys = limits.max_changed_keys - fixed.changed_keys - limits.reserve_keys_per_order;
        assert!(next.record_usage(false, bytes, keys));
        assert_eq!(next.reserve_t13_template(book), Some(()));
        assert_eq!(next.reserve_t13_template(book), None);
        assert!(next.accepted_capacity(1, h(11), None).is_none());
        let action = Charge { model: h(7), accounts: [Some(h(8)), None, None], cash: true };
        assert!(!next.charge_if(action, true, || false));
        assert_eq!((next.blocks, next.orders, next.bytes, next.keys), (1, 0, bytes + fixed.delta_bytes, keys + fixed.changed_keys));
        assert!(next.charge(action, true));
        assert!(!next.charge_if(action, true, || panic!("exhausted history charged payout")));
        assert_eq!((next.blocks, next.orders, next.cash), (1, 1, 1));
        assert_eq!((next.bytes, next.keys, next.disk), (limits.max_delta_bytes, limits.max_changed_keys, limits.max_delta_bytes));
        let mut reopened = window();
        assert_eq!(reopened.reserve_t13_template(book), Some(()));
        assert_eq!((reopened.bytes, reopened.keys, reopened.orders), (fixed.delta_bytes, fixed.changed_keys, 0));
    }

    #[test]
    fn historical_suffix_cannot_be_appended_to_a_candidate_after_a_reorg() {
        let checkpoint = MarketCheckpointV1 {
            profile: h(1), block: h(2), state_root: h(3), utxo_root: h(4), evm_root: h(5), accounting: h(6),
        };
        let mut window = MarketWindowV1::new(limits(), checkpoint).unwrap();
        let point = PalwBlockContextV2 { block: h(7), daa_score: 8, blue_score: 11, subsidy: 9 };
        let delta = PalwStateDeltaV2 { point, entries: Vec::new() };
        let market = Charge { model: h(1), accounts: [Some(h(2)), None, None], cash: true };
        assert!(window.charge(market, true));
        let before = (window.blocks, window.bytes, window.keys, window.disk);
        assert!(!window.record_delta(&delta, 32, true));
        assert_eq!((window.blocks, window.bytes, window.keys, window.disk), before);
        let mut restored = MarketWindowV1::new(limits(), checkpoint).unwrap();
        assert!(restored.record_delta(&delta, 32, true));
        assert_eq!((restored.blocks, restored.bytes, restored.orders), (1, 32, 0));
    }

    #[test]
    fn listing_template_reserves_only_eligible_orders_and_rolls_back_payout_refusal() {
        use crate::{
            mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN},
            palw_model_market_v1::moe3::auction::listing::{ROUND_MS, SWITCH_MS},
            palw_state_v2::moe3_order::batch::{
                Profile,
                venue::{CONTINUOUS, Policy, ROUND_BASE},
            },
            subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
            tx::{TransactionInput, TransactionOutpoint},
        };
        let checkpoint =
            MarketCheckpointV1 { profile: h(1), block: h(2), state_root: h(3), utxo_root: h(4), evm_root: h(5), accounting: h(6) };
        let p = Profile {
            activation_daa: 10,
            max_step_ms: 500,
            lot_atoms: 1,
            max_tick: 150,
            max_orders: 8,
            max_lots: 50,
            mdc: None,
            listing: Some(Policy { low: 95, reference: 100, high: 105, max_matches: 4 }),
        };
        // Metering fixture only. Neither relay authentication nor spending
        // authority is inferred from the push-data shape.
        let mut script = Vec::new();
        for n in [MLDSA87_SIGNATURE_LEN + 1, MLDSA87_PUBKEY_LEN] {
            script.extend([0x4d, n as u8, (n >> 8) as u8]);
            script.resize(script.len() + n, 0);
        }
        let tx = |side| {
            let input = TransactionInput::new(TransactionOutpoint::new(h(9), 0), script.clone(), 0, 1);
            let order = Order { genesis: h(1), model: h(7), bond: None, deadline: 20, side };
            Transaction::new(0, vec![input], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, order.payload())
        };
        let last = ROUND_BASE + 39;
        let bid =
            |period, tick, expires_ms| tx(Side::Limit { period, buy: true, tick, lots: 1, max_fee: 10000, expires_ms, nonce: 0 });
        let cancel = tx(Side::Cancel { period: last, target: h(11), nonce: 1 });
        let window_at = |elapsed, next: u64, limits| {
            let owner = kaspa_hashes::blake2b_512_address_payload(&[0; MLDSA87_PUBKEY_LEN]);
            let mut state = crate::palw_state_v2::moe3_order::batch::venue::tests::metering_tip(h(7), p, elapsed, owner);
            if next != 0 {
                let key = super::super::account_key(b'N', h(7), owner);
                state.kernel_route.as_mut().unwrap().aux.insert((TABLE, key), borsh::to_vec(&next).unwrap());
            }
            let tip = Arc::new(NativeChainStateV1::from_owner_reserved_v1(state, None));
            MarketWindowV1::with_selected_tip(limits, checkpoint, Some(tip)).unwrap()
        };
        let at = |elapsed| window_at(elapsed, 0, MarketLimitsV1 { max_orders: 1, ..limits() });
        let start = 39 * ROUND_MS;
        let mut window = at(start + 599_999);
        for (order, daa) in [
            (bid(last, 94, SWITCH_MS), 20),
            (bid(last, 106, SWITCH_MS), 20),
            (bid(last + 1, 100, SWITCH_MS), 20),
            (bid(last, 100, 39 * ROUND_MS - 1), 20),
            (bid(CONTINUOUS, 70, SWITCH_MS - 1), 20),
            (
                tx(Side::Replace {
                    target: h(11),
                    buy: false,
                    period: CONTINUOUS,
                    tick: 100,
                    lots: 1,
                    max_fee: 10000,
                    expires_ms: SWITCH_MS,
                    nonce: 1,
                }),
                20,
            ),
            (cancel.clone(), 21),
        ] {
            assert!(!window.reserve_template_order_if(&order, h(1), daa, Some(p), || panic!("premature payout reservation")));
        }
        let valid = bid(last, 95, SWITCH_MS);
        let v7 = venue::signed_period(true, last).unwrap();
        for request in [
            bid(v7, 95, SWITCH_MS),
            tx(Side::Cancel { period: v7, target: h(11), nonce: 1 }),
            tx(Side::Replace { period: v7, target: h(11), buy: true, tick: 100, lots: 1, max_fee: 10000, expires_ms: SWITCH_MS, nonce: 1 }),
        ] {
            for book in [p, Profile { listing: None, ..p }] {
                assert!(!window.reserve_template_order_if(&request, h(1), 20, Some(book), || panic!("v7 charged on old book")));
            }
        }
        for book in [None, Some(Profile { activation_daa: 21, ..p }), Some(Profile { lot_atoms: 0, ..p })] {
            assert!(!window.reserve_template_order_if(&valid, h(1), 20, book, || panic!("unavailable book charged")));
        }
        let previous = Some(Profile { listing: None, ..p });
        let replacement = tx(Side::Replace {
            target: h(11), buy: false, period: 0, tick: 100, lots: 1, max_fee: 10000, expires_ms: SWITCH_MS, nonce: 1,
        });
        assert!(!window.reserve_template_order_if(&replacement, h(1), 20, previous, || panic!("legacy replacement charged")));
        assert!(at(start).reserve_template_order_at(&bid(0, 100, SWITCH_MS), h(1), 20, previous));
        let mut attempted = false;
        assert!(!window.reserve_template_order_if(&valid, h(1), 20, Some(p), || {
            attempted = true;
            false
        }));
        assert!(attempted);
        assert_eq!((window.blocks, window.bytes, window.disk, window.keys, window.orders, window.cash), (0, 0, 0, 0, 0, 0));
        assert!(window.candidates.is_empty());
        assert!(!window.template_started);
        assert!(window.reserve_template_order_at(&cancel, h(1), 20, Some(p)));
        assert!(!window.reserve_template_order_if(&valid, h(1), 20, Some(p), || panic!("full template")));
        assert_eq!((window.blocks, window.orders, window.cash), (1, 1, 1));
        let mut locked = at(start + 600_000);
        assert!(!locked.reserve_template_order_if(&cancel, h(1), 20, Some(p), || panic!("locked cancel charged")));
        assert!(!locked.reserve_template_order_at(&bid(last, 105, start + 599_999), h(1), 20, Some(p)));
        assert!(locked.reserve_template_order_at(&bid(last, 105, start + 600_000), h(1), 20, Some(p)));
        assert!(at(start + 749_999).reserve_template_order_at(&valid, h(1), 20, Some(p)));
        assert!(!at(start + 750_000).reserve_template_order_at(&valid, h(1), 20, Some(p)));
        let continuous = bid(CONTINUOUS, 70, SWITCH_MS);
        assert!(!at(start).reserve_template_order_at(&continuous, h(1), 20, Some(p)));
        let mut next = at(SWITCH_MS);
        assert!(!next.reserve_template_order_if(&valid, h(1), 20, Some(p), || panic!("old round charged")));
        assert!(next.reserve_template_order_at(&continuous, h(1), 20, Some(p)));
        assert!(!at(SWITCH_MS + 1).reserve_template_order_at(&continuous, h(1), 20, Some(p)));

        // Leave room for two orders so neither quota nor a failed payout
        // can mask a duplicate nonce or a second action on the same lock.
        let replace = |buy, nonce| tx(Side::Replace {
            target: h(11), buy, period: last, tick: 100, lots: 1, max_fee: 10000, expires_ms: SWITCH_MS, nonce,
        });
        let mut selection = window_at(start, 0, limits());
        for invalid in [
            tx(Side::Cancel { period: last, target: h(12), nonce: 1 }),
            tx(Side::Cancel { period: last, target: h(99), nonce: 1 }),
            replace(false, 1),
        ] {
            assert!(!selection.reserve_template_order_if(&invalid, h(1), 20, Some(p), || panic!("invalid target reserved")));
        }
        assert!(!selection.reserve_template_order_if(&valid, h(1), 20, Some(p), || false));
        assert!(selection.reserve_template_order_at(&valid, h(1), 20, Some(p)));
        for duplicate in [valid.clone(), bid(last, 96, SWITCH_MS)] {
            assert!(!selection.reserve_template_order_if(&duplicate, h(1), 20, Some(p), || panic!("nonce charged twice")));
        }
        assert!(selection.reserve_template_order_at(&cancel, h(1), 20, Some(p)));
        assert_eq!((selection.orders, selection.bytes, selection.keys, selection.cash, selection.candidates.len()), (2, 512, 8, 2, 2));
        let mut consumed = window_at(start, 1, limits());
        assert!(!consumed.reserve_template_order_if(&valid, h(1), 20, Some(p), || panic!("consumed nonce")));
        assert!(consumed.reserve_template_order_at(&cancel, h(1), 20, Some(p)));
        assert!(!consumed.reserve_template_order_if(&replace(true, 2), h(1), 20, Some(p), || panic!("target reserved twice")));
        assert_eq!((consumed.orders, consumed.cash, consumed.candidates.len()), (1, 1, 1));
        // A replacement and a previously consumed nonce are eligible again
        // if the selected branch no longer contains the competing actions.
        let mut restored = window_at(start, 0, limits());
        assert!(restored.reserve_template_order_at(&valid, h(1), 20, Some(p)));
        assert!(restored.reserve_template_order_at(&replace(true, 1), h(1), 20, Some(p)));
        // A tight memory limit can admit one action without allocating
        // the entire configured order cap or touching another payout.
        let one = (size_of::<MarketWindowV1>() + size_of::<ListingCandidate>()) as u64;
        let mut small = window_at(start, 0, MarketLimitsV1 { max_ram_bytes: one, ..limits() });
        assert!(small.reserve_template_order_at(&valid, h(1), 20, Some(p)));
        assert!(!small.reserve_template_order_if(&cancel, h(1), 20, Some(p), || panic!("candidate RAM exceeded")));
        let mut book = window_at(SWITCH_MS, 0, limits());
        assert!(book.reserve_template_order_at(&continuous, h(1), 20, Some(p)));
        assert!(!book.reserve_template_order_if(&continuous, h(1), 20, Some(p), || panic!("continuous order repeated")));

        let mut missing = MarketWindowV1::new(limits(), checkpoint).unwrap();
        assert!(!missing.reserve_template_order_at(&valid, h(1), 20, Some(p)));
        assert!(!at(start).reserve_template_order_at(&valid, h(1), 20, Some(Profile { max_step_ms: 501, ..p })));
        let claim = tx(Side::ClaimLegacy);
        let mut migrated = MarketWindowV1::new(MarketLimitsV1 { max_orders: 1, ..limits() }, checkpoint).unwrap();
        assert!(is_order(&claim));
        let (charge, _) = Charge::parse(&claim, h(1)).unwrap();
        assert_eq!(charge.accounts[1], Some(crate::palw_model_market_v1::palw_model_holder_of_pubkey_v1(&[0; MLDSA87_PUBKEY_LEN])));
        assert!(migrated.record_accepted(&claim, h(1)));
        assert_eq!((migrated.orders, migrated.cash), (1, 0));
        assert!(!migrated.reserve_template_order_if(&claim, h(1), 20, None, || panic!("claim bypassed window")));
        // Historical resources are still charged without the new template filter.
        let mut replay = MarketWindowV1::new(limits(), checkpoint).unwrap();
        assert!(replay.record_accepted(&bid(last, 94, SWITCH_MS), h(1)));
        assert_eq!(replay.orders, 1);

        let mut strict = MarketWindowV1::new(MarketLimitsV1::T13_MARKET_1, checkpoint).unwrap();
        assert!(!strict.record_t13_accepted(&valid, h(2)));
        let mut malformed = valid.clone();
        malformed.payload.truncate(super::super::batch::TAG.len());
        assert!(!strict.record_t13_accepted(&malformed, h(1)));
        assert_eq!(strict.orders, 0);
        assert!(strict.record_t13_accepted(&valid, h(1)));
        assert_eq!((strict.orders, strict.bytes, strict.keys), (1, 0, 0));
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
            }, None)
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
        }, None);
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
