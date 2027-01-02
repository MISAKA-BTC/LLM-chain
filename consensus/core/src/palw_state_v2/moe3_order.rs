//! Ordinary MOE3 orders from the accepted transaction stream. The native
//! payer's ALL signature binds its inputs, order, cash sink and refund owner.
mod activation;
#[cfg(test)]
pub(crate) use activation::tests::market_stage as fixture_market_stage;
pub mod provisional;
pub mod evidence;
pub mod batch;
use super::*;
use super::{moe3_award::{position, row}, qf1_terminal_court::{TABLE, key}};
use crate::palw_model_market_v1::moe3::trade::{Creator, Trade};
use crate::tx::{ScriptPublicKey, VerifiableTransaction};

use crate::palw_native_resource_v1::{NativeCoverageV1, NativeHeapV1, native_enum, native_struct, native_tuple_struct};
native_enum!(Side; Buy { gross, min_atoms, sink_index }, Sell { atoms, min_net }, ClaimLegacy, Transfer { recipient, atoms, nonce }, Approve { spender, atoms, nonce }, TransferFrom { owner, recipient, atoms, nonce }, Limit { buy, period, tick, lots, max_fee, expires_ms, nonce }, Cancel { period, target, nonce }, Replace { target, buy, period, tick, lots, max_fee, expires_ms, nonce });
native_struct!(Order; genesis, model, bond, deadline, side);
native_tuple_struct!(AcceptedOrder; action, source);
native_enum!(AuthenticatedAction; Trade { order, payer, txid }, Legacy { model, deadline, owner, payer });

/// Native payout row identity shared by the order fold and the committed-state reader.
pub(super) fn model_payout_key(daa: u64, move_index: u32, class_id: &Hash64, holder: &Hash64, leg: &[u8]) -> Hash64 {
    let mut h = keyed(PALW_STATE_V2_DOMAIN_MODEL_PAYOUT);
    h.update(class_id.as_byte_slice());
    h.update(holder.as_byte_slice());
    h.update(&daa.to_le_bytes());
    h.update(&move_index.to_le_bytes());
    h.update(leg);
    let mut key_bytes = finish(h).as_bytes();
    key_bytes[0] = PALW_STATE_V2_MODEL_PAYOUT_KEY_PREFIX;
    Hash64::from_bytes(key_bytes)
}

const SELL_LEG: &[u8] = b"moe3-sell";

pub fn sell_payout_key(daa: u64, move_index: u32, model: &Hash64, txid: &Hash64) -> Hash64 {
    model_payout_key(daa, move_index, model, txid, SELL_LEG)
}

/// Queue identities of the recipient legs created by distribute_model_leg for an order.
pub fn order_creator_keys(daa: u64, move_index: u32, model: &Hash64, txid: &Hash64) -> [Hash64; 2] {
    [b"moe3-trade-owner".as_slice(), b"moe3-trade-contributor".as_slice()]
        .map(|leg| model_payout_key(daa, move_index, model, txid, leg))
}

pub const POSITION_TAG: &[u8; 8] = b"MOE3POS1";
const CLAIM_TAG: &[u8; 8] = b"MOE3CL01";
pub const TAG: &[u8; 8] = b"MOE3AM01";
#[derive(Clone, Copy, Debug, Eq, PartialEq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub enum Side {
    Buy { gross: u64, min_atoms: u128, sink_index: u32 },
    Sell { atoms: u128, min_net: u64 },
    ClaimLegacy,
    Transfer { recipient: Hash64, atoms: u128, nonce: u64 },
    Approve { spender: Hash64, atoms: u128, nonce: u64 },
    TransferFrom { owner: Hash64, recipient: Hash64, atoms: u128, nonce: u64 },
    Limit { buy: bool, period: u64, tick:u32, lots:u64, max_fee:u64, expires_ms:u64, nonce:u64 },
    Cancel { period:u64, target:Hash64, nonce:u64 },
    /// Listing only. Supersede one same-side order, with fresh buy funding.
    Replace { target:Hash64, buy:bool, period:u64, tick:u32, lots:u64, max_fee:u64, expires_ms:u64, nonce:u64 },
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
pub struct AcceptedOrder(AuthenticatedAction, Option<Hash64>);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AuthenticatedAction {
    Trade { order: Order, payer: Hash64, txid: Hash64 },
    Legacy { model: Hash64, deadline: u64, owner: Hash64, payer: Hash64 },
}

/// The separately bounded refund journal is used only when the priority coinbase queue is full.
/// Native UTXO acceptance reserves one possible journal entry before consuming each buy's inputs.
pub(super) const DEFERRED: &[u8] = b"MOE3/funded-refund/v1/";
pub(super) const DEFERRED_COUNT: &[u8] = b"MOE3/funded-refund-count/v1";
const REFUND_KEY_LEN: usize = 8 + 64;

fn refund_key(score: u64, txid: Hash64) -> Vec<u8> {
    [DEFERRED, &score.to_be_bytes(), txid.as_byte_slice()].concat()
}

pub(super) fn pending_refunds(state: &PalwChainStateV2) -> impl Iterator<Item = (&(u8, Vec<u8>), &Vec<u8>)> {
    state.kernel_route.iter().flat_map(|r| {
        r.aux.range((TABLE, DEFERRED.to_vec())..).take_while(|((table, k), _)| *table == TABLE && k.starts_with(DEFERRED))
    })
}

/// Reconcile deferred funded refunds before restoring a checkpoint. Each accepted
/// buy may appear once across the deferred journal and the coinbase payout queue.
pub(crate) fn check_refund_snapshot(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    payouts: Option<&std::collections::BTreeMap<Hash64, PalwPayoutV2>>,
) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    let invalid = |why| Error::new(ErrorKind::InvalidData, why);
    let count = route.aux.get(&(TABLE, DEFERRED_COUNT.to_vec()))
        .map(|raw| borsh::from_slice::<u32>(raw)).transpose()?;
    if count.is_some_and(|n| n == 0 || n as usize > PALW_V2_MAX_PENDING_PAYOUTS) {
        return Err(invalid("invalid MOE3 funded refund count"));
    }
    let expected = count.unwrap_or(0) as usize;
    let mut seen = std::collections::BTreeSet::new();
    for ((_, key), value) in route.aux.range((TABLE, DEFERRED.to_vec())..)
        .take_while(|((table, key), _)| *table == TABLE && key.starts_with(DEFERRED)) {
        if seen.len() >= expected || key.len() != DEFERRED.len() + REFUND_KEY_LEN {
            return Err(invalid("MOE3 funded refund exceeds its reserved journal"));
        }
        let txid = Hash64::from_bytes(key[DEFERRED.len() + 8..].try_into().map_err(|_| invalid("invalid refund transaction id"))?);
        let row: PalwPayoutV2 = borsh::from_slice(value)?;
        let payout = palw_model_refund_payout_key_v1(&txid);
        if row.amount == 0 || !seen.insert(txid) || payouts.is_some_and(|queued| queued.contains_key(&payout)) {
            return Err(invalid("empty or duplicate funded MOE3 refund"));
        }
    }
    if seen.len() != expected { return Err(invalid("MOE3 funded refund journal is incomplete")); }
    batch::check_snapshot(route,&seen,payouts)
}

/// Cache namespace only. This reads the same MOE3 tags as the window
/// meter, without treating a prefix as an admitted or authorized order.
pub fn signature_cache_network(tx: &crate::tx::Transaction) -> Option<Hash64> {
    if !provisional::is_order(tx) {
        return None;
    }
    tx.payload.get(TAG.len()..TAG.len() + 64).map(Hash64::from_slice)
}

#[test]
fn script_and_native_payer_use_all_metered_market_namespaces() {
    use crate::{subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::Transaction};
    let genesis = Hash64::from_u64_word(13);
    for tag in [TAG, CLAIM_TAG, POSITION_TAG, batch::TAG] {
        let payload = [tag.as_slice(), genesis.as_byte_slice()].concat();
        let mut tx = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload);
        assert_eq!(signature_cache_network(&tx), Some(genesis));
        tx.subnetwork_id = crate::subnets::SUBNETWORK_ID_NATIVE;
        assert_eq!(signature_cache_network(&tx), None);
        tx.subnetwork_id = SUBNETWORK_ID_PALW_LIFECYCLE;
        tx.payload.pop();
        assert_eq!(signature_cache_network(&tx), None);
    }
}

pub fn buy_candidate(tx: &crate::tx::Transaction, genesis: Hash64) -> bool {
    tx.subnetwork_id == crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
        && tx
            .payload
            .strip_prefix(TAG)
            .and_then(|bytes| borsh::from_slice::<Order>(bytes).ok())
            .is_some_and(|order| order.genesis == genesis && matches!(order.side, Side::Buy { gross, .. } if gross > 0))
}

/// All consumers use the normal acceptance boundary, including the ALL signature and order-bound cash output.
pub fn funded_buy(tx: &impl VerifiableTransaction, genesis: Hash64) -> bool {
    buy_candidate(tx.tx(), genesis) && Order::accepted_at(tx, genesis, true).is_some()
}

pub fn funded_buy_in_view(tx: &crate::tx::Transaction, genesis: Hash64, view: &impl crate::utxo::utxo_view::UtxoView) -> bool {
    funded_buy_in_view_for_market(tx,genesis,view,false)
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum MarketMode { Pool, Batch, Listing }
impl From<Option<batch::Profile>> for MarketMode {
    fn from(active: Option<batch::Profile>) -> Self {
        match active {
            None => Self::Pool,
            Some(p) if p.listing.is_some() => Self::Listing,
            Some(_) => Self::Batch,
        }
    }
}
impl From<bool> for MarketMode {
    fn from(batch:bool) -> Self { if batch {Self::Batch} else {Self::Pool} }
}

pub fn funded_buy_in_view_for_market(tx:&crate::tx::Transaction,genesis:Hash64,view:&impl crate::utxo::utxo_view::UtxoView,mode:impl Into<MarketMode>)->bool{
    let mode=mode.into();
    let batch_active=mode!=MarketMode::Pool;
    if !buy_candidate(tx, genesis) && !(batch_active && tx.payload.starts_with(batch::TAG)) {
        return false;
    }
    let Some(entries) = tx.inputs.iter().map(|input| view.get(&input.previous_outpoint)).collect::<Option<Vec<_>>>() else {
        return false;
    };
    Order::accepted_for_market(&crate::tx::PopulatedTransaction::new(tx, entries),genesis,true,mode)
        .and_then(|order|order.buy_deposit()).is_some()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RefundSlots(usize);

impl RefundSlots {
    pub fn at_parent(state: &PalwChainStateV2) -> Self {
        if state.kernel_route.is_none() {
            return Self(0);
        }
        Self(palw_model_payout_room_v1(state).saturating_sub(deferred_count(state) as usize)
            .saturating_sub(batch::open_count(state)))
    }

    pub fn reserve(&mut self) -> Result<(), PalwStateV2Error> {
        let Some(left) = self.0.checked_sub(1) else {
            return Err(PalwStateV2Error::ModelPayoutQueueFull {
                held: PALW_V2_MAX_PENDING_PAYOUTS,
                want: 1,
                cap: PALW_V2_MAX_PENDING_PAYOUTS,
            });
        };
        self.0 = left;
        Ok(())
    }
}

/// Read-only adoption check. A market payout can have left the deferred
/// journal but still be waiting in the coinbase queue. The shared key prefix
/// is conservative: an ambiguous row delays rollout, never deletes a payout.
pub(crate) fn check_pq_market_drain(state: &PalwChainStateV2) -> Result<(), &'static str> {
    if !state.evm_settlements.is_empty() {
        return Err("parent still owes EVM MarketSettle operations");
    }
    let route = state.kernel_route.as_ref().ok_or("missing market refund state")?;
    if batch::open_count(state)!=0 {return Err("open auction reservations remain")}
    check_refund_snapshot(route, Some(&state.pending_payouts)).map_err(|_| "invalid funded refund journal")?;
    if pending_refunds(state).next().is_some() {
        return Err("deferred market refunds remain");
    }
    if state.pending_payouts_iter().any(|(k, _)| k.as_byte_slice()[0] == PALW_STATE_V2_MODEL_PAYOUT_KEY_PREFIX) {
        return Err("possible market payments remain in the payout queue");
    }
    Ok(())
}

fn deferred_count(state: &PalwChainStateV2) -> u32 {
    state.kernel_route.as_ref().and_then(|r| r.aux_row(TABLE, DEFERRED_COUNT)).unwrap_or(0)
}

fn set_deferred_count(builder: &mut TransitionBuilder<'_>, count: u32) -> Result<(), PalwStateV2Error> {
    builder.write_kernel_row_encoded_v1(TABLE, DEFERRED_COUNT, (count > 0).then_some(&count))
}

fn queue_refund(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    txid: Hash64,
    row: PalwPayoutV2,
) -> Result<(), PalwStateV2Error> {
    let payout = palw_model_refund_payout_key_v1(&txid);
    if builder.state.pending_payout(&payout).is_some() {
        return Err(PalwStateV2Error::DeltaMismatch("funded buy already has a refund payout"));
    }
    if builder.check_model_payout_room(1).is_ok() {
        return builder.write_payout(payout, Some(row));
    }
    let key = refund_key(point.blue_score, txid);
    // The parent-derived UTXO gate charged one possible row for this accepted transaction.
    let count = deferred_count(&builder.state);
    let route = builder.state.kernel_route.as_ref().ok_or(PalwStateV2Error::DeltaMismatch("missing refund journal"))?;
    if count as usize >= PALW_V2_MAX_PENDING_PAYOUTS || route.aux.contains_key(&(TABLE, key.clone())) {
        return Err(PalwStateV2Error::DeltaMismatch("invalid funded refund reservation"));
    }
    builder.write_kernel_row_encoded_v1(TABLE, &key, Some(&row))?;
    set_deferred_count(builder, count + 1)
}

pub(super) fn drain_refunds(builder: &mut TransitionBuilder<'_>) -> Result<(), PalwStateV2Error> {
    // Preserve claim/service queue priority and FIFO order between blocks. Movement creates no cash.
    for _ in 0..PALW_V2_MAX_PAYOUTS_PER_BLOCK {
        if builder.check_model_payout_room(1).is_err() {
            break;
        }
        let Some(((_, key), bytes)) = pending_refunds(&builder.state).next() else { break };
        let txid = key
            .strip_prefix(DEFERRED)
            .filter(|suffix| suffix.len() == REFUND_KEY_LEN)
            .and_then(|suffix| suffix[8..].try_into().ok())
            .map(Hash64::from_bytes)
            .ok_or(PalwStateV2Error::DeltaMismatch("invalid funded refund coordinate"))?;
        let row: PalwPayoutV2 = borsh::from_slice(bytes).map_err(|_| PalwStateV2Error::DeltaMismatch("invalid funded refund row"))?;
        let payout = palw_model_refund_payout_key_v1(&txid);
        if builder.state.pending_payout(&payout).is_some() {
            return Err(PalwStateV2Error::DeltaMismatch("funded refund already queued"));
        }
        let key = key.clone();
        let count =
            deferred_count(&builder.state).checked_sub(1).ok_or(PalwStateV2Error::DeltaMismatch("missing funded refund count"))?;
        builder.write_payout(payout, Some(row))?;
        builder.write_kernel_row(TABLE, key, None)?;
        set_deferred_count(builder, count)?;
    }
    Ok(())
}

impl Side {
    pub fn deposit(self) -> Option<(u64,u32)> {
        match self {
            Self::Buy{gross,sink_index,..}=>Some((gross,sink_index)),
            Self::Limit{buy:true,lots,tick,..}|Self::Replace{buy:true,lots,tick,..}=>Some((lots.checked_mul(100)?.checked_mul(u64::from(tick))?,0)),
            _=>None
        }
    }
}
impl AcceptedOrder {
    /// Attach the actual transaction body block during UTXO acceptance.
    /// Transient replay context only, never decoded from the order payload.
    pub fn with_source(self, source: Hash64) -> Self {
        Self(self.0, Some(source))
    }

    /// The validated transaction commits the complete deposit to either the
    /// native market or its payer's funded refund.
    pub fn buy_deposit(&self) -> Option<(crate::tx::TransactionOutpoint, u64, ScriptPublicKey)> {
        let AuthenticatedAction::Trade { order, payer, txid } = self.0 else { return None };
        let (gross,sink_index)=order.side.deposit()?;
        Some((crate::tx::TransactionOutpoint::new(txid, sink_index), gross, order.sink(payer)))
    }

    pub fn legacy_redemption(&self) -> Option<(Hash64, Hash64)> {
        match self.0 {
            AuthenticatedAction::Legacy { owner, payer, .. } => Some((owner, payer)),
            _ => None,
        }
    }
}

impl Order {
    fn tag(&self) -> &'static [u8; 8] {
        match self.side {
            Side::Buy { .. } | Side::Sell { .. } => TAG,
            Side::ClaimLegacy => CLAIM_TAG,
            Side::Limit{..}|Side::Cancel{..}|Side::Replace{..}=>batch::TAG,
            _ => POSITION_TAG,
        }
    }

    pub fn payload(&self) -> Vec<u8> {
        let mut bytes = self.tag().to_vec();
        borsh::to_writer(&mut bytes, self).expect("fixed MOE3 order");
        bytes
    }

    pub fn sink(&self, payer: Hash64) -> ScriptPublicKey {
        use sha3::{Digest, Sha3_512};
        let payload = Sha3_512::new().chain_update(b"MISAKA/private/MOE3/PQ-AMM-deposit/v1")
            .chain_update(self.payload()).chain_update(payer.as_bytes()).finalize().into();
        crate::mldsa87_primitives::p2pkh_mldsa87_spk(&payload)
    }

    /// Reopen the original cash output for a funded order. This check
    /// does not authenticate the payer or establish transaction acceptance.
    pub fn deposit_matches(&self, payer: Hash64, outputs: &[crate::tx::TransactionOutput]) -> bool {
        match self.side.deposit() {
            Some((gross, index)) => gross != 0 && outputs.get(index as usize).is_some_and(|out| {
                out.value == gross && out.script_public_key == self.sink(payer)
            }),
            // A failed multiplication on a bid cannot turn it into a sale.
            None => !matches!(self.side, Side::Limit { buy: true, .. } | Side::Replace { buy: true, .. }),
        }
    }

    pub fn accepted(tx: &impl VerifiableTransaction, genesis: Hash64) -> Option<AcceptedOrder> {
        Self::accepted_at(tx, genesis, false)
    }

    pub fn accepted_at(tx: &impl VerifiableTransaction, genesis: Hash64, migration_active: bool) -> Option<AcceptedOrder> {
        Self::accepted_for_market(tx,genesis,migration_active,false)
    }

    pub fn accepted_for_market(tx:&impl VerifiableTransaction,genesis:Hash64,migration_active:bool,mode:impl Into<MarketMode>)->Option<AcceptedOrder>{
        let mode=mode.into();
        let batch_active=mode!=MarketMode::Pool;
        if tx.tx().subnetwork_id != crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE { return None; }
        let payload = &tx.tx().payload;
        let claim = migration_active && payload.starts_with(CLAIM_TAG);
        let (tag, bytes) = payload.split_at_checked(TAG.len())?;
        if tag != TAG && !(migration_active && (claim || tag == POSITION_TAG || (batch_active && tag==batch::TAG))) { return None; }
        let order: Self = borsh::from_slice(bytes).ok()?;
        if tag != order.tag() || (matches!(order.side,Side::Replace{..}) && mode!=MarketMode::Listing) { return None; }
        if order.genesis != genesis { return None; }
        let (payer, signer) = crate::mldsa87_primitives::authenticated_first_payer_key(tx)?;
        if claim {
            if order.bond.is_some() { return None; }
            let owner = crate::palw_model_market_v1::palw_model_holder_of_pubkey_v1(signer);
            return Some(AcceptedOrder(AuthenticatedAction::Legacy { model: order.model, deadline: order.deadline, owner, payer }, None));
        }
        if !order.deposit_matches(payer, &tx.tx().outputs) { return None; }
        Some(AcceptedOrder(AuthenticatedAction::Trade { order, payer, txid: tx.tx().id() }, None))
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

    /// Authenticate model origin independently of the applicable fee schedule.
    pub fn moe3_creator(&self, model: Hash64, daa: u64, cut: Option<u64>) -> Option<Creator> {
        let class = self.class(&model)?;
        let route = self.kernel_route.as_ref()?;
        let genesis = route.aux.get(&(TABLE, key(b'z', model.as_byte_slice())));
        match (genesis, class.registrant_bond) {
            (Some(root), None) if !self.has_registration_identity_row(model) && root.as_slice() == class.artifact_root.as_byte_slice() => Some(Creator::Genesis),
            (None, _) if self.has_registration_origin(model) && self.effective_admission_at_cut(model, daa, cut).is_some_and(|vote| {
                vote.yes && vote.proposal.model == model && vote.proposal.artifact_root == class.artifact_root
            }) => Some(Creator::Registered),
            _ => None,
        }
    }

    pub(crate) fn moe3_trade_terms(&self, model: Hash64, daa: u64, cut: Option<u64>, burn_only: bool) -> Option<Creator> {
        let origin = self.moe3_creator(model, daa, cut)?;
        if self.has_registration_identity_row(model) {
            return Some(if self.hf_market_fee(model)?.is_some() { Creator::Developer } else { Creator::Registered });
        }
        Some(origin.for_contract(burn_only))
    }

    /// Only historical contracts require registered fee recipients before a trade.
    /// This also applies to small orders whose creator fee would round to zero.
    pub(super) fn moe3_registered_payees_known(&self, model: Hash64) -> bool {
        let Some(line) = self.model_line_or_founding(&model) else { return false };
        if !line.owner.is_some_and(|key| self.bond(&key).is_some()) { return false; }
        if line.contributor_permille_of_leg == 0 { return true; }
        let Some(version) = self.model_version(&model, line.current) else { return false };
        match version.adopted_from {
            None => true,
            Some(id) => self.model_proposals.get(&id).is_some_and(|proposal|
                proposal.line_id == model && self.bond(&proposal.by).is_some()),
        }
    }

    pub(crate) fn moe3_trade_payees_admitted(&self, model: Hash64, creator: Creator, daa: u64, cut: Option<u64>) -> bool {
        if creator == Creator::Developer { return self.hf_market_fee(model).flatten().is_some(); }
        creator != Creator::LegacyRegistered || !cut.is_some_and(|activation| daa >= activation) || self.moe3_registered_payees_known(model)
    }

    fn order_quote(&self, order: Order, payer: Hash64, daa: u64, cut: Option<u64>, burn_only: bool)
        -> Result<Option<(Trade, u128, Vec<u8>)>, PalwStateV2Error>
    {
        use crate::palw_model_market_v1::{PalwModelSellWindowV1, palw_model_sell_window_v1};
        if palw_model_sell_window_v1(daa, order.deadline) != PalwModelSellWindowV1::Live
            || !self.model_mining_authorized_at_cut(order.model, daa, cut) { return Ok(None); }
        let Some(market) = self.read_moe3_market(order.model)? else { return Ok(None) };
        let Some(creator) = self.moe3_trade_terms(order.model, daa, cut, burn_only) else { return Ok(None) };
        if !self.moe3_trade_payees_admitted(order.model, creator, daa, cut) { return Ok(None); }
        let Some(account) = self.position_source(order.model, payer, order.bond) else { return Ok(None) };
        let held: u128 = self.position_value(&account)?;
        let priced = match order.side {
            Side::Buy { gross, min_atoms, .. } => market.buy_atoms(gross, creator).ok()
                .filter(|quote| quote.atoms >= min_atoms)
                .and_then(|quote| Some((quote, held.checked_add(quote.atoms)?))),
            Side::Sell { atoms, min_net } => market.sell_atoms(atoms, creator).ok()
                .filter(|quote| quote.cash.net >= min_net)
                .and_then(|quote| Some((quote, held.checked_sub(atoms)?))),
            _ => None,
        };
        Ok(priced.map(|(quote, after)| (quote, after, account)))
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
    if order.tag()==batch::TAG {
        return batch::apply(builder,point,order,payer,txid,accepted.1);
    }
    if order.tag() == POSITION_TAG { return fold_position(builder, point, order, payer); }
    let refund = |builder: &mut TransitionBuilder<'_>| {
        if let Side::Buy { gross, .. } = order.side {
            // Source-specific queue key. A retry/reorg replays the same UTXO
            // acceptance once. No still-spendable output pays this refund.
            if builder.extras.current_protocol_cut.is_some_and(|cut| point.daa_score >= cut) {
                queue_refund(builder, point, txid, PalwPayoutV2 { payload: payer, amount: gross })?;
            } else {
                builder.write_model_fee(point, &order.model, &txid, b"moe3-buy-refund", Some(payer), gross)?;
            }
        }
        Ok(())
    };
    if builder.extras.batch_auction.is_some(){return refund(builder)}
    let Some((trade, held, out_key)) = builder.state.order_quote(order, payer, point.daa_score, builder.extras.current_protocol_cut, builder.extras.moe3_burn_only)? else { return refund(builder) };
    let selling = matches!(order.side, Side::Sell { .. });
    let developer = builder.state.has_registration_identity_row(order.model);
    let rows = if developer { usize::from(selling) + usize::from(trade.cash.registrant > 0) }
        else if builder.extras.moe3_burn_only { usize::from(selling) }
        else { TransitionBuilder::model_payout_rows_would_add(selling, false) };
    if builder.check_model_payout_room(rows).is_err() {
        return refund(builder);
    }
    if developer && trade.cash.registrant > 0 {
        pay_developer(builder, point, order.model, txid, b"moe3-developer-trade", trade.cash.registrant)?;
    } else if trade.cash.registrant > 0 {
        let Some(line) = builder.state.model_line_or_founding(&order.model) else { return refund(builder) };
        let fee = builder.distribute_model_leg(point, &order.model, &txid, b"moe3-trade", &line, trade.cash.registrant);
        match fee {
            Err(PalwStateV2Error::BondBudgetRefused(_)) => return refund(builder),
            Err(error) => return Err(error),
            Ok(_) => {}
        }
    }
    if selling {
        builder.write_model_fee(point, &order.model, &txid, SELL_LEG, Some(payer), trade.cash.net)?;
    }
    builder.write_kernel_row_encoded_v1(TABLE, &key(b'n', &order.model.as_bytes()), Some(&trade.after))?;
    if held == 0 { builder.write_kernel_row(TABLE, out_key, None)?; } else {
        builder.write_kernel_row_encoded_v1(TABLE, &out_key, Some(&held))?;
    }
    builder.model_moves += 1;
    Ok(())
}

fn pay_developer(
    b: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2, model: Hash64,
    event: Hash64, leg: &[u8], amount: u64,
) -> Result<(), PalwStateV2Error> {
    let grant = b.state.hf_market_fee(model).flatten()
        .ok_or(PalwStateV2Error::DeltaMismatch("missing approved developer"))?;
    let key = b.model_fee_key_v1(point, &model, &event, leg);
    if b.state.pending_payout(&key).is_some() {
        return Err(PalwStateV2Error::DeltaMismatch("duplicate developer payment"));
    }
    b.write_model_fee(point, &model, &event, leg, Some(grant.recipient), amount)?;
    Ok(())
}

#[cfg(test)]
mod refund_tests {
    use super::*;

    #[test]
    fn reopened_listing_and_replacement_require_their_own_funded_output() {
        use crate::tx::TransactionOutput;
        let h = Hash64::from_u64_word;
        let order = Order {
            genesis: h(1), model: h(2), bond: None, deadline: 9,
            side: Side::Limit { buy: true, period: 0, tick: 1, lots: 2, max_fee: 5, expires_ms: 8000, nonce: 1 },
        };
        let payer = h(3);
        let first = TransactionOutput::new(200, order.sink(payer));
        assert!(order.deposit_matches(payer, std::slice::from_ref(&first)));
        assert!(!order.deposit_matches(h(4), std::slice::from_ref(&first)));
        assert!(!order.deposit_matches(payer, &[]));
        assert!(!order.deposit_matches(payer, &[TransactionOutput::new(199, order.sink(payer))]));
        let replacement = |lots| Order {
            side: Side::Replace { target: h(7), buy: true, period: 0, tick: 1, lots, max_fee: 5, expires_ms: 8000, nonce: 2 },
            ..order
        };
        let second = TransactionOutput::new(200, replacement(2).sink(payer));
        assert!(!replacement(2).deposit_matches(payer, &[first, second.clone()]));
        assert!(replacement(2).deposit_matches(payer, &[second]));
        assert!(!replacement(u64::MAX).deposit_matches(payer, &[]));
        let cancellation = Order { side: Side::Cancel { period: 0, target: h(8), nonce: 3 }, ..order };
        assert!(cancellation.deposit_matches(payer, &[]));
    }

    #[test]
    fn replay_distinguishes_order_sources_without_changing_the_deposit() {
        let h = Hash64::from_u64_word;
        let order = Order {
            genesis: h(1),
            model: h(2),
            bond: None,
            deadline: 9,
            side: Side::Limit { buy: true, period: 0, tick: 1, lots: 2, max_fee: 5, expires_ms: 8000, nonce: 1 },
        };
        let raw = AcceptedOrder(AuthenticatedAction::Trade { order, payer: h(3), txid: h(4) }, None);
        let sourced = raw.with_source(h(5));
        assert_ne!(sourced, raw);
        assert_ne!(sourced, raw.with_source(h(6)));
        assert_eq!(sourced, raw.with_source(h(5)));
        assert_eq!(sourced.buy_deposit().unwrap().1, 200);
        assert_eq!(sourced.buy_deposit(), raw.buy_deposit());
    }

    #[test]
    fn funded_refund_waits_at_the_cap_then_pays_once_and_reverts() {
        use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};
        use misaka_palw_kernel::rows::LedgerScalarsV1;
        let id = Hash64::from_u64_word;
        let params = PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, id(1), 4, 1000, 100, 1000, 0).unwrap();
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route =
            Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(id(1), id(2)), None, LedgerScalarsV1 { daa: 7, burned: 0 }));
        for n in 0..PALW_V2_MAX_PENDING_PAYOUTS {
            state.pending_payouts.insert(id(n as u64), PalwPayoutV2 { payload: id(1), amount: 6 });
        }
        let root = state.state_root();
        let extras = PalwTransitionExtrasV1 { current_protocol_cut: Some(10), ..Default::default() };
        let mut b = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
        let point = PalwBlockContextV2 { block: id(50), daa_score: 11, blue_score: 10, subsidy: 0 };
        let txid = id(2001);
        let row = PalwPayoutV2 { payload: id(2002), amount: 73 };
        let order = Order {
            genesis: id(1),
            model: id(3),
            bond: None,
            deadline: 9,
            side: Side::Buy { gross: 73, min_atoms: 1, sink_index: 0 },
        };
        let action = AcceptedOrder(AuthenticatedAction::Trade { order, payer: row.payload, txid }, None);
        fold(&mut b, &point, action).unwrap();
        assert_eq!(b.state.pending_payouts.len(), PALW_V2_MAX_PENDING_PAYOUTS);
        assert_eq!(deferred_count(&b.state), 1);
        assert_eq!(check_pq_market_drain(&b.state), Err("deferred market refunds remain"));
        drain_refunds(&mut b).unwrap();
        assert_eq!(deferred_count(&b.state), 1);
        assert!(b.state.pending_payout(&palw_model_refund_payout_key_v1(&txid)).is_none());
        assert!(RefundSlots::at_parent(&b.state).reserve().is_err());
        b.write_payout(id(0), None).unwrap();
        assert!(RefundSlots::at_parent(&b.state).reserve().is_err(), "one free row already backs the outstanding refund");
        b.write_payout(id(1), None).unwrap();
        let mut virtual_slots = RefundSlots::at_parent(&b.state);
        let mut template_slots = virtual_slots;
        virtual_slots.reserve().unwrap();
        template_slots.reserve().unwrap();
        assert!(virtual_slots.reserve().is_err());
        assert!(template_slots.reserve().is_err());
        drain_refunds(&mut b).unwrap();
        drain_refunds(&mut b).unwrap();
        assert_eq!(deferred_count(&b.state), 0);
        let refund = palw_model_refund_payout_key_v1(&txid);
        assert_eq!(b.state.pending_payout(&refund), Some(&row));
        assert_eq!(check_pq_market_drain(&b.state), Err("possible market payments remain in the payout queue"));
        let mut paid_to_owner = 0;
        for _ in 0..(2 + PALW_V2_MAX_PENDING_PAYOUTS / PALW_V2_MAX_PAYOUTS_PER_BLOCK) {
            // Use the same parent prefix as the native coinbase builder and its journaled consumer.
            for (_, p) in b.state.pending_payouts_iter().take(PALW_V2_MAX_PAYOUTS_PER_BLOCK) {
                if p.payload == row.payload {
                    paid_to_owner += p.amount;
                }
            }
            super::super::block_preparation::queue_drain_workspace_v2::drain_consumed_queues_v2(&mut b, &point).unwrap();
            drain_refunds(&mut b).unwrap();
        }
        assert_eq!(paid_to_owner, row.amount);
        assert_eq!(check_pq_market_drain(&b.state), Ok(()));
        assert!(b.state.pending_payout(&refund).is_none());
        let paid = b.state.state_root();
        for entry in b.entries.iter().rev() {
            apply_delta_entry(&mut b.state, entry, true).unwrap();
        }
        assert_eq!(b.state.state_root(), root);
        for entry in &b.entries {
            apply_delta_entry(&mut b.state, entry, false).unwrap();
        }
        assert_eq!(b.state.state_root(), paid);

        let old_point = PalwBlockContextV2 { daa_score: 9, ..point };
        let mut old = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
        fold(&mut old, &old_point, action).unwrap();
        assert_eq!(deferred_count(&old.state), 0);
        assert_eq!(old.state.pending_payouts.len(), PALW_V2_MAX_PENDING_PAYOUTS + 1);
    }
}

fn account_key(kind: u8, model: Hash64, account: Hash64) -> Vec<u8> {
    let mut key = row(kind, model.as_byte_slice());
    key.extend_from_slice(account.as_byte_slice());
    key
}

fn allowance_key(source: &[u8], owner: Hash64, spender: Hash64) -> Vec<u8> {
    let mut key = row(b'A', source);
    key.extend_from_slice(owner.as_byte_slice());
    key.extend_from_slice(spender.as_byte_slice());
    key
}

impl PalwChainStateV2 {
    pub(super) fn read_moe3_market(&self, model: Hash64)
        -> Result<Option<crate::palw_model_market_v1::moe3::MarketAmounts>, PalwStateV2Error>
    {
        let Some(raw) = self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, key(b'n', &model.as_bytes())))) else {
            return Ok(None);
        };
        borsh::from_slice(raw).map(Some).map_err(|_| PalwStateV2Error::DeltaMismatch("corrupt MOE3 market row"))
    }

    pub(super) fn position_value<T: borsh::BorshDeserialize + Default>(&self, key: &[u8]) -> Result<T, PalwStateV2Error> {
        self.position_row(&(TABLE, key.to_vec()))
    }

    // The reservation planner already owns this key. Borrow it through
    // decoding so the same allocation can move into the staged index.
    fn position_row<T: borsh::BorshDeserialize + Default>(&self, key: &(u8, Vec<u8>)) -> Result<T, PalwStateV2Error> {
        let route = self.kernel_route.as_ref().ok_or(PalwStateV2Error::DeltaMismatch("missing MOE3 ledger"))?;
        match route.aux.get(key) {
            None => Ok(T::default()),
            Some(bytes) => borsh::from_slice(bytes).map_err(|_| PalwStateV2Error::DeltaMismatch("corrupt MOE3 position row")),
        }
    }

    pub fn moe3_next_nonce(&self, model: Hash64, signer: Hash64) -> Result<u64, PalwStateV2Error> {
        self.position_value(&account_key(b'N', model, signer))
    }

    pub fn moe3_allowance(
        &self, model: Hash64, owner: Hash64, bond: Option<PalwBondKeyV2>, spender: Hash64,
    ) -> Result<u128, PalwStateV2Error> {
        let Some(source) = self.position_source(model, owner, bond) else { return Ok(0) };
        self.position_value(&allowance_key(&source, owner, spender))
    }

    fn position_source(&self, model: Hash64, owner: Hash64, bond: Option<PalwBondKeyV2>) -> Option<Vec<u8>> {
        match bond {
            Some(bond) if self.bond(&bond)?.payout_payload == owner => Some(position(model, bond)),
            Some(_) => None,
            None => Some(wallet_position(model, owner)),
        }
    }
}

fn write_atoms(builder: &mut TransitionBuilder<'_>, key: Vec<u8>, atoms: u128) -> Result<(), PalwStateV2Error> {
    if atoms == 0 {
        builder.write_kernel_row(TABLE, key, None)
    } else {
        builder.write_kernel_row_encoded_v1(TABLE, &key, Some(&atoms))
    }
}

/// Only released atoms reach the wallet and bond position rows. Award installation
/// requires both the original liability horizon and settled-anchor maturity.
fn fold_position(builder: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2, order: Order, signer: Hash64)
    -> Result<(), PalwStateV2Error>
{
    let (owner, atoms, nonce) = match order.side {
        Side::Transfer { atoms, nonce, .. } | Side::Approve { atoms, nonce, .. } => (signer, atoms, nonce),
        Side::TransferFrom { owner, atoms, nonce, .. } => (owner, atoms, nonce),
        _ => unreachable!(),
    };
    if !matches!(crate::palw_model_market_v1::palw_model_sell_window_v1(point.daa_score, order.deadline),
        crate::palw_model_market_v1::PalwModelSellWindowV1::Live)
        || builder.state.read_moe3_market(order.model)?.is_none()
        || builder.state.moe3_next_nonce(order.model, signer)? != nonce { return Ok(()) }
    let Some(next) = nonce.checked_add(1) else { return Ok(()) };
    let Some(source) = builder.state.position_source(order.model, owner, order.bond) else { return Ok(()) };
    match order.side {
        Side::Approve { spender, .. } => write_atoms(builder, allowance_key(&source, owner, spender), atoms)?,
        Side::Transfer { recipient, .. } | Side::TransferFrom { recipient, .. } => {
            let held: u128 = builder.state.position_value(&source)?;
            let Some(left) = held.checked_sub(atoms) else { return Ok(()) };
            let dest = wallet_position(order.model, recipient);
            let credit = if dest == source { held } else {
                let balance: u128 = builder.state.position_value(&dest)?;
                let Some(credit) = balance.checked_add(atoms) else { return Ok(()) };
                credit
            };
            if matches!(order.side, Side::TransferFrom { .. }) {
                let key = allowance_key(&source, owner, signer);
                let allowed: u128 = builder.state.position_value(&key)?;
                let Some(remaining) = allowed.checked_sub(atoms) else { return Ok(()) };
                write_atoms(builder, key, remaining)?;
            }
            if source != dest && atoms != 0 {
                write_atoms(builder, source, left)?;
                write_atoms(builder, dest, credit)?;
            }
        }
        _ => unreachable!(),
    }
    builder.write_kernel_row_encoded_v1(TABLE, &account_key(b'N', order.model, signer), Some(&next))?;
    builder.model_moves += 1;
    Ok(())
}

pub struct PositionView {
    pub settlement: Option<crate::market_external_v1::PositionSettlement>,
    pub root: Hash64,
    pub market: crate::palw_model_market_v1::moe3::MarketAmounts,
    pub balance: u128,
    pub allowance: u128,
    pub next_nonce: u64,
}

impl PalwChainStateV2 {
    // Status can inspect a legacy Bond even after it leaves the roster.
    // Trading and allowance reads still require position_source authorization.
    pub(crate) fn moe3_wallet_status(&self, model: Hash64, payer: Hash64) -> Result<(bool, u128), PalwStateV2Error> {
        self.position_status(model, &wallet_position(model, payer), Some(payer))
    }

    pub(crate) fn moe3_bond_status(&self, model: Hash64, bond: PalwBondKeyV2) -> Result<(bool, u128), PalwStateV2Error> {
        self.position_status(model, &position(model, bond), None)
    }

    fn position_status(&self, model: Hash64, source: &[u8], wallet: Option<Hash64>) -> Result<(bool, u128), PalwStateV2Error> {
        let market = self.read_moe3_market(model)?;
        Ok((market.is_some(), self.checked_holdings(model, source, wallet, market.as_ref())?))
    }

    pub(super) fn checked_holdings(
        &self, model: Hash64, source: &[u8], wallet: Option<Hash64>,
        market: Option<&crate::palw_model_market_v1::moe3::MarketAmounts>,
    ) -> Result<u128, PalwStateV2Error> {
        let balance: u128 = self.position_value(source)?;
        // Open sells were debited from the Wallet. Never report them as
        // available twice or charge them against the legacy Bond balance.
        let reserved = match wallet {
            Some(owner) => batch::reserved_wallet_atoms(self, model, owner)?,
            None => 0,
        };
        let invalid = PalwStateV2Error::DeltaMismatch("POSITION holdings or backing inconsistent with market");
        let total = balance.checked_add(reserved).ok_or_else(|| invalid.clone())?;
        match market {
            Some(m) if m.effective_reserve().is_ok() && total <= m.holders => Ok(balance),
            None if total == 0 => Ok(0),
            _ => Err(invalid),
        }
    }

    pub fn moe3_position_view(
        &self, model: Hash64, owner: Hash64, spender: Hash64, bond: Option<PalwBondKeyV2>,
    ) -> std::io::Result<PositionView> {
        use std::io::{Error, ErrorKind};
        let route = self.kernel_route.as_ref().ok_or(ErrorKind::WouldBlock)?;
        let bytes = route.aux.get(&(TABLE, key(b'n', &model.as_bytes()))).ok_or(ErrorKind::NotFound)?;
        let market: crate::palw_model_market_v1::moe3::MarketAmounts =
            borsh::from_slice(bytes).map_err(|error| Error::new(ErrorKind::InvalidData, error))?;
        let source = self.position_source(model, owner, bond).ok_or(ErrorKind::PermissionDenied)?;
        let corrupt = |e: PalwStateV2Error| Error::new(ErrorKind::InvalidData, e.to_string());
        let balance = self.checked_holdings(model, &source, bond.is_none().then_some(owner), Some(&market)).map_err(corrupt)?;
        Ok(PositionView {
            settlement: None,
            market, root: self.state_root(),
            balance,
            allowance: self.position_value(&allowance_key(&source, owner, spender)).map_err(corrupt)?,
            next_nonce: self.moe3_next_nonce(model, owner).map_err(corrupt)?,
        })
    }
}
