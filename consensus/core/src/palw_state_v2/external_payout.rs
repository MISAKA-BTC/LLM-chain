//! External payout V2. A primary record changes exactly once. Its three indexes
//! survive payment, so neither a nonce nor a source can be recycled.
use super::{external_settlement::selected, restore_scratch::Scratch};
use super::qf1_terminal_court::TABLE;
use super::*;
use crate::market_external_v2::{LockRow, PAY_TAG, Payment, Payout, PayoutPolicy, Prefix, Request};
use crate::palw_native_resource_v1::native_struct;
use crate::tx::{TransactionOutpoint as Point, VerifiableTransaction};
use std::io::{self, ErrorKind::InvalidData};

native_struct!(Request; network, genesis, owner, asset, amount, destination, nonce, source, policy);
native_struct!(PayoutPolicy; network, genesis, tx_profile, activation_daa, service, asset, destination, escrow, owner, max_amount, max_lock_fee, max_payout_fee, max_pending, max_rows, max_bytes);
native_struct!(AcceptedPayout; policy, row);
native_struct!(LockRow; request, source_tx, source_index, fee_tx, fee_index, fee, paid, intent_tx, block, daa);
native_struct!(Payment; tx, block, daa, fee_tx, fee_index, prefix, fee);
native_struct!(Prefix; block, root);

const ROOT: &[u8] = b"MXLOCK02/";
const TOTAL: &[u8] = b"MXLOCK02/total";
const ROW: &[u8] = b"MXLOCK02/r";
fn primary(id: Hash64) -> Vec<u8> {
    [ROW, id.as_byte_slice()].concat()
}
fn escrow(tx: Hash64) -> Vec<u8> {
    [b"MXLOCK02/e".as_slice(), tx.as_byte_slice()].concat()
}
fn unique(r: &Request) -> [Vec<u8>; 2] {
    [
        [b"MXLOCK02/s".as_slice(), r.source.as_byte_slice()].concat(),
        [b"MXLOCK02/n".as_slice(), r.owner.as_byte_slice(), &r.nonce.to_le_bytes()].concat(),
    ]
}
fn keys(row: &LockRow) -> [Vec<u8>; 3] {
    let [s, n] = unique(&row.request);
    [s, n, escrow(row.intent_tx)]
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, borsh::BorshSerialize, borsh::BorshDeserialize)]
struct Totals {
    rows: u32,
    pending: u32,
    held: u128,
    paid: u128,
    fees: u128,
}
impl Totals {
    fn valid(self, p: &PayoutPolicy) -> bool {
        let n = u128::from(self.rows);
        let pending = u128::from(self.pending);
        p.valid()
            && self.rows <= p.max_rows
            && self.pending <= p.max_pending
            && pending <= n
            && (pending..=pending * u128::from(p.max_amount)).contains(&self.held)
            && (n - pending..=(n - pending) * u128::from(p.max_amount)).contains(&self.paid)
            && (2 * n - pending..=n * u128::from(p.max_lock_fee) + (n - pending) * u128::from(p.max_payout_fee)).contains(&self.fees)
    }
    fn apply(&mut self, row: &LockRow) -> io::Result<()> {
        if let Some(paid) = row.paid {
            self.pending = self.pending.checked_sub(1).ok_or(InvalidData)?;
            self.held = self.held.checked_sub(row.request.amount).ok_or(InvalidData)?;
            self.paid = self.paid.checked_add(row.request.amount).ok_or(InvalidData)?;
            self.fees = self.fees.checked_add(paid.fee.into()).ok_or(InvalidData)?;
        } else {
            self.rows = self.rows.checked_add(1).ok_or(InvalidData)?;
            self.pending = self.pending.checked_add(1).ok_or(InvalidData)?;
            self.held = self.held.checked_add(row.request.amount).ok_or(InvalidData)?;
            self.fees = self.fees.checked_add(row.fee.into()).ok_or(InvalidData)?;
        }
        Ok(())
    }
}
/// Read-only arithmetic for replaying already opened V2 events. A paid
/// row consumes an earlier reservation. The caller must verify identities
/// and order separately. No policy, authorization or persisted codec is
/// derived from these counters.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ReplayTotals(Totals);

impl ReplayTotals {
    pub fn with_event(mut self, row: &LockRow) -> io::Result<Self> {
        self.0.apply(row)?;
        Ok(self)
    }

    pub fn rows(self) -> u32 {
        self.0.rows
    }

    pub fn pending(self) -> u32 {
        self.0.pending
    }

    pub fn held(self) -> u128 {
        self.0.held
    }

    pub fn paid(self) -> u128 {
        self.0.paid
    }

    pub fn fees(self) -> u128 {
        self.0.fees
    }
}

fn decode(bytes: &[u8]) -> io::Result<(PayoutPolicy, Totals)> {
    let (p, t): (PayoutPolicy, Totals) = borsh::from_slice(bytes)?;
    if t.rows == 0 || !t.valid(&p) {
        return Err(InvalidData.into());
    }
    Ok((p, t))
}
fn valid(p: &PayoutPolicy, row: &LockRow) -> bool {
    let source = Point::new(row.source_tx, row.source_index);
    let fee = Point::new(row.fee_tx, row.fee_index);
    p.matches(&row.request)
        && row.daa >= p.activation_daa
        && (1..=p.max_lock_fee).contains(&row.fee)
        && source != fee
        && row.request.source == Request::source_id(&source)
        && ![row.source_tx, row.fee_tx, row.block, row.intent_tx].contains(&Hash64::default())
        && ![row.source_tx, row.fee_tx].contains(&row.intent_tx)
        && row.paid.is_none_or(|m| {
            // The protected state used by the UTXO reader is strictly later
            // than both inputs. DAA may stay equal from that state to payment.
            m.daa > row.daa
                && m.prefix.block != row.block
                && m.block != row.block
                && m.prefix.block != m.block
                && ![m.tx, m.block, m.fee_tx, m.prefix.block, m.prefix.root].contains(&Hash64::default())
                && ![row.intent_tx, row.source_tx, row.fee_tx, m.fee_tx].contains(&m.tx)
                && ![source, fee, Point::new(row.intent_tx, 0)].contains(&Point::new(m.fee_tx, m.fee_index))
                && (1..=p.max_payout_fee).contains(&m.fee)
        })
}

impl PalwChainStateV2 {
    fn payout_value(&self, key: &[u8]) -> io::Result<Option<&[u8]>> {
        Ok(self.kernel_route.as_ref().ok_or(InvalidData)?.aux.get(&(TABLE, key.to_vec())).map(Vec::as_slice))
    }
    fn payout_totals(&self, p: &PayoutPolicy) -> io::Result<Totals> {
        let Some(bytes) = self.payout_value(TOTAL)? else { return Ok(Totals::default()) };
        let (stored, t) = decode(bytes)?;
        if stored != *p {
            return Err(InvalidData.into());
        }
        Ok(t)
    }
    pub fn external_payout_reserved(&self, point: &Point) -> io::Result<bool> {
        Ok(point.index == 0 && self.payout_value(&escrow(point.transaction_id))?.is_some())
    }
    pub fn external_payout_conflicts(&self, points: &[Point]) -> io::Result<bool> {
        self.payment_conflicts(points, true)
    }

    /// The dedicated Original payer opens its own FastJob lock separately.
    /// All other reservations still block relay of that transaction.
    pub(super) fn non_job_payment_conflicts(&self, points: &[Point]) -> io::Result<bool> {
        self.payment_conflicts(points, false)
    }

    fn payment_conflicts(&self, points: &[Point], include_fast_job: bool) -> io::Result<bool> {
        Ok(points.iter().any(|&pt| self.qf1_supplier_input_reserved(pt) || self.bond(&PalwBondKeyV2(pt)).is_some())
            || self.funded_escrows_v1().values().any(|e| e.settled_by.is_none() && points.contains(&e.funding_outpoint))
            || self.gc2_native_locked_fee_outpoints()?.iter().any(|pt| points.contains(pt))
            || (include_fast_job && self.fast_job_locked_fee_outpoints()?.iter().any(|pt| points.contains(pt)))
            || self.tb1_edge_locked_fee_outpoints()?.iter().any(|pt| points.contains(pt))
            || self.minimal_review_fee_locked_outpoints()?.iter().any(|pt| points.contains(pt)))
    }
    pub fn external_payout_lock(&self, id: Hash64) -> io::Result<Option<LockRow>> {
        let Some(bytes) = self.payout_value(&primary(id))? else { return Ok(None) };
        let row: LockRow = borsh::from_slice(bytes)?;
        let (p, _) = decode(self.payout_value(TOTAL)?.ok_or(InvalidData)?)?;
        if !valid(&p, &row) || row.request.id()? != id {
            return Err(InvalidData.into());
        }
        for key in keys(&row) {
            if self.payout_value(&key)? != Some(id.as_byte_slice()) {
                return Err(InvalidData.into());
            }
        }
        Ok(Some(row))
    }
    pub fn external_payout_available(&self, p: &PayoutPolicy, r: &Request) -> io::Result<bool> {
        let t = self.payout_totals(p)?;
        let [s, n] = unique(r);
        Ok(p.matches(r)
            && t.pending < p.max_pending
            && t.rows < p.max_rows
            && self.payout_value(&primary(r.id()?))?.is_none()
            && self.payout_value(&s)?.is_none()
            && self.payout_value(&n)?.is_none())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AcceptedPayout {
    policy: PayoutPolicy,
    row: LockRow,
}
impl AcceptedPayout {
    pub fn transaction(&self) -> Hash64 {
        self.row.paid.map_or(self.row.intent_tx, |m| m.tx)
    }
    /// Caller supplies a selected, authenticated historical state after
    /// checking confirmed ancestry and opening both UTXOs at this prefix.
    pub fn open(
        policy: PayoutPolicy,
        tx: &impl VerifiableTransaction,
        latest: &PalwChainStateV2,
        protected: &PalwChainStateV2,
    ) -> io::Result<Self> {
        let raw = tx.tx();
        let prefix = protected.last_point().ok_or(InvalidData)?;
        if raw.inputs.len() != 2 || prefix.daa_score < policy.activation_daa {
            return Err(InvalidData.into());
        }
        let source = raw.inputs[0].previous_outpoint;
        let fee_input = raw.inputs[1].previous_outpoint;
        if latest.external_payout_reserved(&fee_input)? || protected.external_payout_reserved(&fee_input)? {
            return Err(InvalidData.into());
        }
        let fee = tx.utxo(1).ok_or(InvalidData)?.amount.checked_sub(raw.outputs.get(1).map_or(0, |o| o.value)).ok_or(InvalidData)?;
        let row = if raw.payload.starts_with(PAY_TAG) {
            let pay = Payout::parse(&raw.payload)?;
            if prefix.block != pay.prefix.block || protected.state_root() != pay.prefix.root {
                return Err(InvalidData.into());
            }
            let mut row = protected.external_payout_lock(pay.request)?.ok_or(InvalidData)?;
            if row.daa >= prefix.daa_score || row.block == prefix.block || latest.external_payout_lock(pay.request)? != Some(row) {
                return Err(InvalidData.into());
            }
            policy.open_payout(tx, &row)?;
            row.paid = Some(Payment {
                tx: raw.id(),
                block: Hash64::default(),
                daa: 0,
                fee_tx: fee_input.transaction_id,
                fee_index: fee_input.index,
                prefix: pay.prefix,
                fee,
            });
            row
        } else {
            let request = policy.open(tx)?;
            if !latest.external_payout_available(&policy, &request)? || latest.external_payout_reserved(&source)? {
                return Err(InvalidData.into());
            }
            LockRow {
                request,
                source_tx: source.transaction_id,
                source_index: source.index,
                fee_tx: fee_input.transaction_id,
                fee_index: fee_input.index,
                fee,
                intent_tx: raw.id(),
                block: Hash64::default(),
                daa: 0,
                paid: None,
            }
        };
        let points = [
            Point::new(row.source_tx, row.source_index),
            Point::new(row.fee_tx, row.fee_index),
            Point::new(row.intent_tx, 0),
            fee_input,
        ];
        if latest.external_payout_conflicts(&points)? || protected.external_payout_conflicts(&points)? {
            return Err(InvalidData.into());
        }
        Ok(Self { policy, row })
    }
    pub fn admits(&self, state: &PalwChainStateV2, prior: &[Self], batch: &[Self]) -> io::Result<bool> {
        let mut t = state.payout_totals(&self.policy)?;
        for old in prior.iter().chain(batch) {
            if old.policy != self.policy
                || old.row.request.source == self.row.request.source
                || old.row.request.nonce == self.row.request.nonce
                || old.transaction() == self.transaction()
            {
                return Ok(false);
            }
            t.apply(&old.row)?;
        }
        t.apply(&self.row)?;
        Ok(t.valid(&self.policy))
    }
}
pub(super) fn fold(
    builder: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    batch: &[AcceptedPayout],
) -> Result<(), PalwStateV2Error> {
    let Some(first) = batch.first() else { return Ok(()) };
    let p = first.policy;
    let bad = PalwStateV2Error::DeltaMismatch("invalid protected market payout");
    let profile = builder.extras.gc2_protocol_profile.ok_or(bad.clone())?;
    let activation = profile.market_payment_contract_at(ctx.daa_score).ok_or(bad.clone())?;
    if let super::gc2_protocol_profile::MinimalContract::Public(minimal) = activation {
        let stage = builder.state.gc2_public_court().map_err(|_| bad.clone())?.ok_or(bad.clone())?;
        if stage.market.and_then(|m| m.tx.external_payout) != Some(p)
            || builder.state.gc2_public_activation().map_err(|_| bad.clone())? != profile.public_activation()
            || builder.state.gc2_minimal_contract().map_err(|_| bad.clone())? != Some(activation)
            || stage.schedule != minimal.schedule || stage.profile != minimal.profile
            || builder.extras.exec_schedule_policy.as_ref() != Some(&stage.schedule)
        {
            return Err(bad);
        }
    }
    if activation.network != p.network
        || activation.genesis != p.genesis
        || activation.schedule.purpose_domain != p.profile_id()
        || builder.state.gc2_consensus_fault_receipt(profile.id()).map_err(|_| bad.clone())?.is_some()
        || !builder.extras.private_common_admission
        || !builder
            .extras
            .exec_schedule_policy
            .as_ref()
            .is_some_and(|s| s.activation_daa == p.activation_daa && s.purpose_domain == p.profile_id())
    {
        return Err(bad);
    }
    let mut t = builder.state.payout_totals(&p).map_err(|_| bad.clone())?;
    for a in batch {
        let mut row = a.row;
        let id = row.request.id().map_err(|_| bad.clone())?;
        let points = [
            Point::new(row.source_tx, row.source_index),
            Point::new(row.fee_tx, row.fee_index),
            Point::new(row.intent_tx, 0),
            row.paid.map_or(Point::new(row.fee_tx, row.fee_index), |m| Point::new(m.fee_tx, m.fee_index)),
        ];
        // Catch a new hold or a fault introduced by this same transition.
        if a.policy != p || builder.state.external_payout_conflicts(&points).map_err(|_| bad.clone())? {
            return Err(bad);
        }
        if let Some(payment) = &mut row.paid {
            payment.block = ctx.block;
            payment.daa = ctx.daa_score;
            if builder.state.external_payout_lock(id).map_err(|_| bad.clone())? != Some(LockRow { paid: None, ..row }) {
                return Err(bad);
            }
        } else {
            row.block = ctx.block;
            row.daa = ctx.daa_score;
            if builder.state.payout_value(&primary(id)).map_err(|_| bad.clone())?.is_some() {
                return Err(bad);
            }
            for key in keys(&row) {
                if builder.state.payout_value(&key).map_err(|_| bad.clone())?.is_some() {
                    return Err(bad);
                }
                builder.write_kernel_row_encoded_v1(TABLE, &key, Some(&id))?;
            }
        }
        t.apply(&row).map_err(|_| bad.clone())?;
        if !valid(&p, &row) || !t.valid(&p) {
            return Err(bad);
        }
        builder.write_kernel_row_encoded_v1(TABLE, &primary(id), Some(&row))?;
    }
    builder.write_kernel_row_encoded_v1(TABLE, TOTAL, Some(&(p, t)))
}

// Reconstruct known output roles from the retained carriers. Every lock's
// output 0 belongs exclusively to its own payment, whose output 0 in turn
// belongs to the destination. Only change at index 1 can fund another
// operation, and the owner and escrow keys are distinct by construction.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Use {
    Carrier { escrow_change: bool },
    Spend { index: u32, escrow: bool },
}

type FundingUse = (Hash64, Use, u64);

/// Inputs and carrier roles from one selected V2 row. A recovered writer
/// can observe the same request in several approved archives. Keep only
/// this projection until the union of selected requests has been checked.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ReviewedFunding {
    reservation: [FundingUse; 3],
    payment: Option<[FundingUse; 2]>,
}

impl From<&LockRow> for ReviewedFunding {
    fn from(row: &LockRow) -> Self {
        Self {
            reservation: [
                (row.intent_tx, Use::Carrier { escrow_change: false }, row.daa),
                (row.source_tx, Use::Spend { index: row.source_index, escrow: false }, row.daa),
                (row.fee_tx, Use::Spend { index: row.fee_index, escrow: false }, row.daa),
            ],
            payment: row.paid.map(|m| [
                (m.tx, Use::Carrier { escrow_change: true }, m.daa),
                (m.fee_tx, Use::Spend { index: m.fee_index, escrow: true }, m.daa),
            ]),
        }
    }
}

impl ReviewedFunding {
    /// Check a deduplicated subset from one publication. Missing unrelated
    /// carriers have no inferred output roles. The caller still checks row
    /// identity, signatures, the actual UTXOs and complete cold inventory.
    pub fn check<'a>(rows: impl ExactSizeIterator<Item = &'a Self>) -> io::Result<()> {
        if rows.len() == 0 { return Ok(()); }
        let mut uses = PayoutUses::new(rows.len())?;
        for row in rows {
            uses.append(row)?;
        }
        uses.validate()
    }
}

struct PayoutUses(Scratch<FundingUse>);

impl PayoutUses {
    fn new(count: usize) -> io::Result<Self> {
        Ok(Self(Scratch::new(count.checked_mul(5).ok_or(InvalidData)?)?))
    }

    fn record(&mut self, row: &LockRow) -> io::Result<()> {
        self.append(&ReviewedFunding::from(row))
    }

    fn append(&mut self, row: &ReviewedFunding) -> io::Result<()> {
        for entry in row.reservation {
            self.0.push(entry)?;
        }
        if let Some(payment) = row.payment {
            for entry in payment {
                self.0.push(entry)?;
            }
        }
        Ok(())
    }

    fn validate(&mut self) -> io::Result<()> {
        let mut previous = None;
        let mut change = None;
        let mut last_index = None;
        for &(tx, usage, daa) in self.0.sorted() {
            if previous != Some(tx) {
                previous = Some(tx);
                change = None;
                last_index = None;
            }
            match usage {
                Use::Carrier { escrow_change } => {
                    if change.replace((escrow_change, daa)).is_some() { return Err(InvalidData.into()); }
                }
                Use::Spend { index, escrow } => {
                    if last_index.replace(index) == Some(index)
                        || change.is_some_and(|(owner, origin)| index != 1 || owner != escrow || origin >= daa)
                    {
                        return Err(InvalidData.into());
                    }
                }
            }
        }
        Ok(())
    }
}

/// Read-only replay of all retained V2 reservations and receipts. The
/// caller supplies the original policy and both sides of the branch join.
/// This does not authenticate a transaction or authorize a payment.
pub fn check_retained_rows(policy: &PayoutPolicy, rows: &[LockRow]) -> io::Result<()> {
    retained_totals(policy, rows).map(drop)
}

/// Same retained-row validation, returning its final checked counters
/// only after the original capacity, input and nonce checks have passed.
pub fn retained_totals(policy: &PayoutPolicy, rows: &[LockRow]) -> io::Result<ReplayTotals> {
    if rows.len() > policy.max_rows as usize || !policy.valid() {
        return Err(InvalidData.into());
    }
    let mut totals = Totals::default();
    for row in rows {
        if !valid(policy, row) {
            return Err(InvalidData.into());
        }
        totals.apply(&LockRow { paid: None, ..*row })?;
        if row.paid.is_some() {
            totals.apply(row)?;
        }
    }
    if !totals.valid(policy) {
        return Err(InvalidData.into());
    }
    check_retained_funding(rows)?;
    Ok(ReplayTotals(totals))
}

/// Check one original inventory before a recovery reader opens native
/// state. This does not authenticate the policy, branch or balances.
pub fn check_retained_funding(rows: &[LockRow]) -> io::Result<()> {
    if rows.is_empty() { return Ok(()); }
    let mut uses = PayoutUses::new(rows.len())?;
    for row in rows {
        uses.record(row)?;
    }
    uses.validate()?;
    drop(uses);
    // The policy check binds the owner and the request source. The
    // outpoint roles above also cover unpaid reservations.
    let mut nonces = Scratch::new(rows.len())?;
    for row in rows {
        nonces.push(row.request.nonce)?;
    }
    if nonces.sorted().windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(InvalidData.into());
    }
    Ok(())
}

impl PalwChainStateV2 {
    /// Cold-start / import only. Read the retained rows in primary-key order.
    /// The caller discards all observations if any row or the final totals fail.
    pub fn visit_external_payouts_v2(&self, visit: impl FnMut(&PayoutPolicy, &LockRow) -> io::Result<()>) -> io::Result<()> {
        self.review_external_payouts_v2(visit).map(drop)
    }

    /// Return the persisted totals only after the complete authenticated
    /// walk agrees with them. An aborted visitor never yields a balance.
    pub fn review_external_payouts_v2(
        &self,
        mut visit: impl FnMut(&PayoutPolicy, &LockRow) -> io::Result<()>,
    ) -> io::Result<ReplayTotals> {
        let Some(route) = &self.kernel_route else { return Ok(ReplayTotals::default()) };
        walk(route, |policy, row| {
            at_tip(self.last_point(), row)?;
            visit(policy, row)
        })
    }
}

fn at_tip(tip: Option<&PalwBlockContextV2>, row: &LockRow) -> io::Result<()> {
    selected(tip, row.block, row.daa)?;
    if let Some(m) = row.paid {
        selected(tip, m.block, m.daa)?;
    }
    Ok(())
}

pub(crate) fn check_selected_snapshot(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    tip: Option<&PalwBlockContextV2>,
) -> io::Result<()> {
    walk(route, |_, row| at_tip(tip, row)).map(drop)
}

pub(crate) fn check_snapshot(route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1) -> io::Result<()> {
    walk(route, |_, _| Ok(())).map(drop)
}

fn walk(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    mut visit: impl FnMut(&PayoutPolicy, &LockRow) -> io::Result<()>,
) -> io::Result<ReplayTotals> {
    let mut rows = route.aux.range((TABLE, ROOT.to_vec())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(ROOT)).peekable();
    if rows.peek().is_none() {
        return Ok(ReplayTotals::default());
    }
    let (p, expected) = decode(route.aux.get(&(TABLE, TOTAL.to_vec())).ok_or(InvalidData)?)?;
    if p.network.as_bytes() != route.header.policy.network_domain || 1 + 4 * u64::from(expected.rows) > route.aux.len() as u64 {
        return Err(InvalidData.into());
    }
    let mut t = Totals::default();
    let mut count = 0u64;
    if rows.clone().filter(|((_, k), _)| k.starts_with(ROW)).take(expected.rows as usize).count() != expected.rows as usize {
        return Err(InvalidData.into());
    }
    let mut uses = PayoutUses::new(expected.rows as usize)?;
    for ((_, key), bytes) in rows {
        count += 1;
        if count > 1 + 4 * u64::from(expected.rows) {
            return Err(InvalidData.into());
        }
        if !key.starts_with(ROW) {
            continue;
        }
        let row: LockRow = borsh::from_slice(bytes)?;
        let id = row.request.id()?;
        if !valid(&p, &row)
            || *key != primary(id)
            || keys(&row).iter().any(|k| route.aux.get(&(TABLE, k.clone())).map(Vec::as_slice) != Some(id.as_byte_slice()))
        {
            return Err(InvalidData.into());
        }
        uses.record(&row)?;
        visit(&p, &row)?;
        t.apply(&LockRow { paid: None, ..row })?;
        if row.paid.is_some() {
            t.apply(&row)?;
        }
    }
    uses.validate()?;
    if t != expected || count != 1 + 4 * u64::from(t.rows) {
        return Err(InvalidData.into());
    }
    Ok(ReplayTotals(expected))
}
pub(super) fn check_delta(delta: &PalwStateDeltaV2, network: Option<Hash64>) -> Result<(), PalwStateV2Error> {
    validate_delta(delta, network).map_err(|error| super::external_settlement::local_or_invalid(error, PalwStateV2Error::DeltaMismatch("market payout replay")))
}
fn validate_delta(delta: &PalwStateDeltaV2, network: Option<Hash64>) -> io::Result<()> {
    let mut changes = std::collections::BTreeMap::new();
    let mut ordered = Vec::new();
    for entry in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table, key, old, new } = entry else { continue };
        if !key.starts_with(ROOT) {
            continue;
        }
        if *table != TABLE || changes.insert(key.as_slice(), (old.as_deref(), new.as_deref().ok_or(InvalidData)?)).is_some() {
            return Err(InvalidData.into());
        }
        if key.starts_with(ROW) {
            ordered.push(key.as_slice());
        }
    }
    if changes.is_empty() {
        return Ok(());
    }
    let (prior, bytes) = changes.remove(TOTAL).ok_or(InvalidData)?;
    let (p, expected) = decode(bytes)?;
    let (prev, mut t) = prior.map(decode).transpose()?.unwrap_or((p, Totals::default()));
    if Some(p.network) != network || p != prev || ordered.is_empty() {
        return Err(InvalidData.into());
    }
    let mut uses = PayoutUses::new(ordered.len())?;
    for key in ordered {
        let (old, new) = changes.remove(key).ok_or(InvalidData)?;
        let row: LockRow = borsh::from_slice(new)?;
        let id = row.request.id()?;
        if !valid(&p, &row) || key != primary(id).as_slice() {
            return Err(InvalidData.into());
        }
        uses.record(&row)?;
        let point = if let Some(m) = row.paid {
            if borsh::from_slice::<LockRow>(old.ok_or(InvalidData)?)? != (LockRow { paid: None, ..row }) {
                return Err(InvalidData.into());
            }
            (m.block, m.daa)
        } else {
            if old.is_some() || keys(&row).iter().any(|k| changes.remove(k.as_slice()) != Some((None, id.as_byte_slice()))) {
                return Err(InvalidData.into());
            }
            (row.block, row.daa)
        };
        t.apply(&row)?;
        if point != (delta.point.block, delta.point.daa_score) || !t.valid(&p) {
            return Err(InvalidData.into());
        }
    }
    uses.validate()?;
    if !changes.is_empty() || t != expected {
        return Err(InvalidData.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};

    fn fixture() -> (PayoutPolicy, LockRow) {
        let h = Hash64::from_u64_word;
        let p = PayoutPolicy {
            network: h(1),
            genesis: h(2),
            tx_profile: h(3),
            activation_daa: 4,
            service: h(5),
            asset: h(6),
            destination: h(7),
            escrow: h(8),
            owner: h(9),
            max_amount: 100,
            max_lock_fee: 5,
            max_payout_fee: 7,
            max_pending: 1,
            max_rows: 2,
            max_bytes: 8192,
        };
        let request = Request {
            network: p.network,
            genesis: p.genesis,
            owner: p.owner,
            asset: p.asset,
            amount: 70,
            destination: p.destination,
            nonce: 1,
            source: Request::source_id(&Point::new(h(10), 1)),
            policy: p.id(),
        };
        let row = LockRow {
            request,
            source_tx: h(10),
            source_index: 1,
            fee_tx: h(10),
            fee_index: 2,
            fee: 3,
            intent_tx: h(11),
            block: h(12),
            daa: 10,
            paid: None,
        };
        (p, row)
    }

    #[test]
    fn tx09_reviewed_balances_release_the_held_amount_once_and_keep_both_fees() {
        let h = Hash64::from_u64_word;
        let (policy, lock) = fixture();
        let payment = Payment {
            tx: h(14),
            block: h(15),
            daa: 15,
            fee_tx: h(13),
            fee_index: 1,
            fee: 6,
            prefix: Prefix { block: h(16), root: h(17) },
        };
        let paid = LockRow { paid: Some(payment), ..lock };
        let empty = ReplayTotals::default();
        assert!(empty.with_event(&paid).is_err());
        let held = empty.with_event(&lock).unwrap();
        assert_eq!((held.rows(), held.pending(), held.held(), held.paid(), held.fees()), (1, 1, 70, 0, 3));
        assert_eq!(retained_totals(&policy, &[lock]).unwrap(), held);
        let settled = held.with_event(&paid).unwrap();
        assert_eq!((settled.rows(), settled.pending(), settled.held(), settled.paid(), settled.fees()), (1, 0, 0, 70, 9));
        assert_eq!(retained_totals(&policy, &[paid]).unwrap(), settled);
        assert!(settled.with_event(&paid).is_err());
        let excess_fee = Payment { fee: policy.max_payout_fee + 1, ..payment };
        assert!(retained_totals(&policy, &[LockRow { paid: Some(excess_fee), ..lock }]).is_err());
    }

    #[test]
    fn tx09_snapshot_and_replay_forbid_shared_payment_and_fee_inputs_across_distinct_locks() {
        let h = Hash64::from_u64_word;
        let (p, lock) = fixture();
        let p = PayoutPolicy { max_pending: 2, ..p };
        let one = LockRow { request: Request { policy: p.id(), ..lock.request }, ..lock };
        let two = LockRow {
            request: Request { nonce: 2, source: Request::source_id(&Point::new(h(10), 3)), ..one.request },
            source_index: 3,
            fee_index: 4,
            intent_tx: h(20),
            ..one
        };
        let first = Payment {
            tx: h(14),
            block: h(15),
            daa: 15,
            fee_tx: h(13),
            fee_index: 1,
            fee: 6,
            prefix: Prefix { block: h(16), root: h(17) },
        };
        let second = Payment { tx: h(21), fee_index: 2, ..first };
        // Both kinds of change can fund a later operation of their
        // respective owner. Reverse iteration must give the same answer.
        let mut uses = PayoutUses::new(2).unwrap();
        let later = LockRow {
            request: Request { source: Request::source_id(&Point::new(one.intent_tx, 1)), ..two.request },
            source_tx: one.intent_tx, source_index: 1, daa: 16, block: h(71),
            paid: Some(Payment { fee_tx: first.tx, fee_index: 1, daa: 19, block: h(72),
                prefix: Prefix { block: h(73), root: h(74) }, ..second }),
            ..two
        };
        uses.record(&later).unwrap();
        uses.record(&LockRow { paid: Some(first), ..one }).unwrap();
        uses.validate().unwrap();
        for (payment, independent) in [
            (second, true),
            (Payment { tx: first.tx, ..second }, false),
            (Payment { tx: one.intent_tx, ..second }, false),
            (Payment { fee_index: first.fee_index, ..second }, false),
            (Payment { fee_tx: one.intent_tx, fee_index: 0, ..second }, false),
            (Payment { fee_tx: one.intent_tx, fee_index: 1, ..second }, false),
            (Payment { fee_tx: first.tx, fee_index: 0, ..second }, false),
            (Payment { fee_tx: first.tx, fee_index: 1, ..second }, false),
            (Payment { fee_tx: first.tx, fee_index: 2, ..second }, false),
            (Payment { fee_tx: one.fee_tx, fee_index: one.fee_index, ..second }, false),
        ] {
            let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
            let mut entries = Vec::new();
            for (row, pay) in [(one, first), (two, payment)] {
                let id = row.request.id().unwrap();
                let paid = LockRow { paid: Some(pay), ..row };
                assert!(valid(&p, &paid));
                let bytes = borsh::to_vec(&paid).unwrap();
                route.aux.insert((TABLE, primary(id)), bytes.clone());
                for key in keys(&row) {
                    route.aux.insert((TABLE, key), borsh::to_vec(&id).unwrap());
                }
                entries.push(PalwDeltaEntryV2::KernelRouteRow {
                    table: TABLE,
                    key: primary(id),
                    old: Some(borsh::to_vec(&row).unwrap()),
                    new: Some(bytes),
                });
            }
            let start = Totals { rows: 2, pending: 2, held: 140, paid: 0, fees: 6 };
            let end = Totals { rows: 2, pending: 0, held: 0, paid: 140, fees: 18 };
            let end = borsh::to_vec(&(p, end)).unwrap();
            route.aux.insert((TABLE, TOTAL.to_vec()), end.clone());
            entries.push(PalwDeltaEntryV2::KernelRouteRow {
                table: TABLE,
                key: TOTAL.to_vec(),
                old: Some(borsh::to_vec(&(p, start)).unwrap()),
                new: Some(end),
            });
            let point = PalwBlockContextV2 { block: h(15), daa_score: 15, blue_score: 15, subsidy: 0 };
            let retained = [LockRow { paid: Some(first), ..one }, LockRow { paid: Some(payment), ..two }];
            let funding = retained.each_ref().map(ReviewedFunding::from);
            assert_eq!(ReviewedFunding::check(funding.iter().rev()).is_ok(), independent);
            assert_eq!(check_retained_funding(&retained).is_ok(), independent);
            assert_eq!(check_retained_rows(&p, &retained).is_ok(), independent);
            assert_eq!(check_snapshot(&route).is_ok(), independent);
            assert_eq!(check_delta(&PalwStateDeltaV2 { point, entries }, Some(p.network)).is_ok(), independent);
        }
    }

    #[test]
    fn tx09_payment_replay_rejects_duplicate_preserves_indexes_and_reverses_every_atom() {
        let h = Hash64::from_u64_word;
        let (p, row) = fixture();
        let request = row.request;
        let id = request.id().unwrap();
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default()));
        let before = state.state_root();
        let make = |key, old, new| PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new: Some(new) };
        let mut entries = vec![make(primary(id), None, borsh::to_vec(&row).unwrap())];
        for k in keys(&row) {
            entries.push(make(k, None, borsh::to_vec(&id).unwrap()));
        }
        let held = borsh::to_vec(&(p, Totals { rows: 1, pending: 1, held: 70, paid: 0, fees: 3 })).unwrap();
        entries.push(make(TOTAL.to_vec(), None, held.clone()));
        let lock = PalwStateDeltaV2 { point: PalwBlockContextV2 { block: h(12), daa_score: 10, blue_score: 10, subsidy: 0 }, entries };
        check_delta(&lock, Some(p.network)).unwrap();
        for e in &lock.entries {
            apply_delta_entry(&mut state, e, false).unwrap();
        }
        let locked = state.state_root();
        assert!(state.external_payout_reserved(&Point::new(h(11), 0)).unwrap());
        assert!(!state.external_payout_reserved(&Point::new(h(11), 1)).unwrap());
        let payment = Payment {
            tx: h(14),
            block: h(15),
            daa: 15,
            fee_tx: h(13),
            fee_index: 1,
            fee: 6,
            prefix: Prefix { block: h(16), root: locked },
        };
        let paid = LockRow { paid: Some(payment), ..row };
        let settled = borsh::to_vec(&(p, Totals { rows: 1, pending: 0, held: 0, paid: 70, fees: 9 })).unwrap();
        let mut pay = PalwStateDeltaV2 {
            point: PalwBlockContextV2 { block: h(15), daa_score: 15, blue_score: 15, subsidy: 0 },
            entries: vec![
                make(primary(id), Some(borsh::to_vec(&row).unwrap()), borsh::to_vec(&paid).unwrap()),
                make(TOTAL.to_vec(), Some(held), settled),
            ],
        };
        check_delta(&pay, Some(p.network)).unwrap();
        assert!(check_delta(&pay, Some(h(99))).is_err());
        for block in [row.block, payment.block] {
            let mut wrong = paid;
            wrong.paid.as_mut().unwrap().prefix.block = block;
            assert!(!valid(&p, &wrong));
        }
        let mut same_height = paid;
        same_height.paid.as_mut().unwrap().daa = row.daa;
        assert!(!valid(&p, &same_height));
        for e in &pay.entries {
            apply_delta_entry(&mut state, e, false).unwrap();
        }
        check_snapshot(state.kernel_route.as_ref().unwrap()).unwrap();
        assert_eq!(state.external_payout_lock(id).unwrap(), Some(paid));
        let mut imported = state.clone();
        imported.last_point = Some(pay.point);
        let mut seen = Vec::new();
        imported.visit_external_payouts_v2(|policy, item| { seen.push((*policy, *item)); Ok(()) }).unwrap();
        assert_eq!(seen, [(p, paid)]);
        let native = imported.review_external_payouts_v2(|_, _| Ok(())).unwrap();
        assert_eq!(native, retained_totals(&p, &[paid]).unwrap());
        assert_eq!(native, ReplayTotals::default().with_event(&row).unwrap().with_event(&paid).unwrap());
        assert!(imported.review_external_payouts_v2(|_, _| Err(InvalidData.into())).is_err());
        imported.last_point = Some(PalwBlockContextV2 { block: h(91), ..pay.point });
        imported.visit_external_payouts_v2(|_, _| Ok(())).unwrap();
        imported.last_point = Some(lock.point);
        assert!(imported.visit_external_payouts_v2(|_, _| Ok(())).is_err());
        imported.last_point = Some(pay.point);
        imported.kernel_route.as_mut().unwrap().header.policy.network_domain = h(98).as_bytes();
        assert!(imported.visit_external_payouts_v2(|_, _| Ok(())).is_err());
        assert!(!state.external_payout_available(&p, &Request { nonce: 2, ..request }).unwrap());
        assert!(!state.external_payout_available(&p, &Request { source: h(18), ..request }).unwrap());
        assert!(state.external_payout_available(&p, &Request { source: h(18), nonce: 2, ..request }).unwrap());
        for e in pay.entries.iter().rev() {
            apply_delta_entry(&mut state, e, true).unwrap();
        }
        assert_eq!(state.state_root(), locked);
        for e in lock.entries.iter().rev() {
            apply_delta_entry(&mut state, e, true).unwrap();
        }
        assert_eq!(state.state_root(), before);
        if let PalwDeltaEntryV2::KernelRouteRow { old, .. } = &mut pay.entries[0] {
            *old = Some(borsh::to_vec(&paid).unwrap());
        }
        assert!(check_delta(&pay, Some(p.network)).is_err());
        if let PalwDeltaEntryV2::KernelRouteRow { old, .. } = &mut pay.entries[0] {
            *old = Some(borsh::to_vec(&row).unwrap());
        }
        if let PalwDeltaEntryV2::KernelRouteRow { new, .. } = &mut pay.entries[1] {
            *new = Some(borsh::to_vec(&(p, Totals { rows: 1, pending: 0, held: 0, paid: 69, fees: 9 })).unwrap());
        }
        assert!(check_delta(&pay, Some(p.network)).is_err());
    }
}
