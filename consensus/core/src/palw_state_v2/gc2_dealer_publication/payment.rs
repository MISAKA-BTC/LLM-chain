//! Fixed payment evidence. Only an exact, ordinary accepted stage transaction
//! may create this row. Its source, acceptance and fee are distinct facts.
use super::{invalid, record::key};
use crate::{
    Hash64,
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    palw_state_v2::{PalwBlockContextV2, PalwChainStateV2, qf1_terminal_court::TABLE},
    tx::TransactionOutpoint,
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io;

pub(in crate::palw_state_v2) const PAID: &[u8] = b"gc2/dealer-stage-payment/v3/";
pub(in crate::palw_state_v2) const CHANGE: &[u8] = b"gc2/dealer-stage-change/v3/";
pub(in crate::palw_state_v2) const CURSOR: &[u8] = b"gc2/dealer-stage-cursor/v3/";
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize)]
pub struct Gc2StagePayment {
    pub(super) version: u16,
    pub(super) profile: Hash64,
    pub(super) event: Hash64,
    pub(super) slot: Hash64,
    pub(super) reservation: Hash64,
    pub(super) budget: Hash64,
    pub(super) tx: Hash64,
    pub(super) tx_hash: Hash64,
    pub(super) source: PalwBlockContextV2,
    pub(super) accepted: PalwBlockContextV2,
    pub(super) stage: u8,
    pub(super) unit: u16,
    pub(super) fee: u64,
    pub(super) previous: Option<Hash64>,
}
impl Gc2StagePayment {
    pub fn transaction_id(&self) -> Hash64 {
        self.tx
    }
    pub fn signed_transaction_hash(&self) -> Hash64 {
        self.tx_hash
    }
    pub fn event_id(&self) -> Hash64 {
        self.event
    }
    pub fn slot(&self) -> Hash64 {
        self.slot
    }
    pub fn reservation(&self) -> Hash64 {
        self.reservation
    }
    pub fn source_block(&self) -> Hash64 {
        self.source.block
    }
    pub fn stage(&self) -> usize {
        usize::from(self.stage)
    }
    pub fn accepted_at(&self) -> PalwBlockContextV2 {
        self.accepted
    }
    pub fn actual_fee(&self) -> u64 {
        self.fee
    }
    pub(super) fn validate(&self) -> io::Result<()> {
        if self.version != 3
            || self.stage >= 7
            || self.fee == 0
            || self.source.block == self.accepted.block
            || self.source.blue_score >= self.accepted.blue_score
            || self.source.daa_score > self.accepted.daa_score
            || self.previous == Some(self.tx)
            || [
                self.profile,
                self.event,
                self.slot,
                self.reservation,
                self.budget,
                self.tx,
                self.tx_hash,
                self.source.block,
                self.accepted.block,
            ]
            .contains(&Hash64::default())
        {
            return Err(invalid("invalid GC2 paid native source and acceptance"));
        }
        Ok(())
    }
}
impl PalwChainStateV2 {
    /// Wallet hints from a bounded, rooted payment chain. Every selected coin
    /// must still be re-opened from the virtual UTXO and the original sponsor
    /// stage authorization before it can be signed.
    pub fn gc2_stage_wallet_sources(&self, context: &super::Gc2DealerContext) -> io::Result<Vec<TransactionOutpoint>> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(Vec::new()) };
        if self.last_point().is_none_or(|p| p.block != context.parent())
            || context
                .plan_authorization()
                .is_none_or(|p| !super::super::gc2_dealer_lifecycle::plan2::uses_conditional_funding(p.version))
            || super::transfer::pending(self, context.terms().reservation)?.is_some()
        {
            return Ok(Vec::new());
        }
        let budget = context.terms().payment_budget;
        let cap = context
            .policy()
            .stage
            .iter()
            .try_fold(0usize, |sum, s| sum.checked_add(usize::from(s.units)))
            .filter(|n| *n <= 16384)
            .ok_or_else(|| invalid("invalid PLAN3 wallet service count"))?;
        let mut selected = Vec::with_capacity(64);
        let cursor = BudgetCursor::read(self, route, context.terms().reservation)?;
        // Prefer the most recent confirmed change. An unspent row has its
        // direct lock and producing receipt until the next accepted debit.
        let mut next = cursor.last;
        for _ in 0..cap {
            let Some(tx) = next else { break };
            let p = self.gc2_dealer_stage_payment(tx)?.ok_or_else(|| invalid("GC2 wallet lost a paid source"))?;
            if p.budget != budget || p.reservation != context.terms().reservation || p.slot() != context.grant().round.slot {
                return Err(invalid("GC2 wallet receipt leaves original funding"));
            }
            let prefix = [CHANGE, tx.as_byte_slice()].concat();
            for ((_, key), v) in
                route.aux.range((TABLE, prefix.clone())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(&prefix))
            {
                let point: TransactionOutpoint = borsh::from_slice(&key[CHANGE.len()..])?;
                let (b, _): (Hash64, u64) = borsh::from_slice(v)?;
                if b != budget {
                    return Err(invalid("GC2 change owner differs from locked budget"));
                }
                super::super::gc2_shared_calendar::verify_fee_lock(route, &point, budget)?;
                selected.push(point);
                if selected.len() == 64 {
                    return Ok(selected);
                }
            }
            next = p.previous;
        }
        if next.is_some() {
            return Err(invalid("GC2 wallet chain exceeds original unit count"));
        }
        for point in context.original_fee_inputs() {
            let k = super::super::gc2_shared_calendar::fee_lock_key(point)?;
            if route.aux.get(&(TABLE, k)).is_some_and(|raw| raw.as_slice() == budget.as_byte_slice()) {
                selected.push(*point);
                if selected.len() == 64 {
                    break;
                }
            }
        }
        Ok(selected)
    }
    pub fn gc2_dealer_stage_payment(&self, tx: Hash64) -> io::Result<Option<Gc2StagePayment>> {
        let Some(route) = &self.kernel_route else { return Ok(None) };
        let Some(raw) = route.aux.get(&(TABLE, key(PAID, tx))) else { return Ok(None) };
        let row: Gc2StagePayment = borsh::from_slice(raw)?;
        row.validate()?;
        if row.tx != tx {
            return Err(invalid("GC2 payment key differs from accepted transaction"));
        }
        Ok(Some(row))
    }
}
pub(super) fn change_key(outpoint: &TransactionOutpoint) -> io::Result<Vec<u8>> {
    Ok([CHANGE, &borsh::to_vec(outpoint)?].concat())
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub(in crate::palw_state_v2) struct BudgetCursor {
    pub(super) last: Option<Hash64>,
    pub(super) last_stage: u8,
    pub(super) last_daa: u64,
    pub(super) paid: u64,
    pub(super) units: [u16; 7],
}
impl BudgetCursor {
    pub(super) fn read(state: &PalwChainStateV2, route: &PalwKernelRouteStateV1, reservation: Hash64) -> io::Result<Self> {
        let Some(raw) = route.aux.get(&(TABLE, key(CURSOR, reservation))) else {
            return Ok(Self { last: None, last_stage: 0, last_daa: 0, paid: 0, units: [0; 7] });
        };
        let cursor: Self = borsh::from_slice(raw)?;
        let last = cursor.last.ok_or_else(|| invalid("GC2 paid cursor lacks prior transaction"))?;
        let payment = state.gc2_dealer_stage_payment(last)?.ok_or_else(|| invalid("GC2 paid cursor lost receipt"))?;
        if payment.reservation != reservation
            || cursor.last_stage != payment.stage
            || cursor.last_daa != payment.source.daa_score
            || cursor.paid < payment.fee
            || cursor.units[payment.stage()] != payment.unit.checked_add(1).ok_or_else(|| invalid("GC2 unit overflow"))?
        {
            return Err(invalid("GC2 paid cursor differs from its preceding native receipt"));
        }
        Ok(cursor)
    }
}
crate::palw_native_resource_v1::native_struct!(Gc2StagePayment;version,profile,event,slot,reservation,budget,tx,tx_hash,source,accepted,stage,unit,fee,previous);
crate::palw_native_resource_v1::wire::wire_struct!(Gc2StagePayment;u16,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,PalwBlockContextV2,PalwBlockContextV2,u8,u16,u64,Option<Hash64>);
crate::palw_native_resource_v1::native_struct!(BudgetCursor;last,last_stage,last_daa,paid,units);
crate::palw_native_resource_v1::wire::wire_struct!(BudgetCursor;Option<Hash64>,u8,u64,u64,[u16;7]);

/// Maximum retained typed economic metadata for this exact PLAN3. All stage
/// outputs may need both a sponsor-change row and a direct budget lock until
/// they are spent. Charge the upper bound before committing the contract.
pub(crate) fn payment_retained_bytes(policy: &crate::palw_state_v2::gc2_dealer_funding::FundingPolicy) -> io::Result<u64> {
    let row = |prefix: &[u8], suffix: usize, value: usize| (1 + 4 + prefix.len() + suffix + 4 + value) as u64;
    // PalwBlockContextV2 serializes one 64-byte hash and three u64 values.
    let point = 88usize;
    let payment = row(PAID, 64, 2 + 7 * 64 + 2 * point + 1 + 2 + 8 + 65);
    let pending = row(b"gc2/dealer-stage-pending/v3/", 64, 2 + 8 * 64 + point + 1 + 2 + 8 + 65);
    let cursor = row(CURSOR, 64, 65 + 1 + 8 + 8 + 14);
    let fee_lock = crate::palw_state_v2::gc2_shared_calendar::SERVICE_FEE_LOCK;
    let change = row(CHANGE, 68, 72) + row(fee_lock, 68, 64);
    policy.stage.iter().try_fold(pending + cursor + super::fee_release::retained_bytes(), |stock, stage| {
        u64::from(stage.envelope.max_outputs)
            .checked_mul(change)
            .and_then(|bytes| bytes.checked_add(payment))
            .and_then(|bytes| bytes.checked_mul(u64::from(stage.units)))
            .and_then(|bytes| bytes.checked_add(stock))
            .ok_or_else(|| invalid("PLAN3 economic retention overflows"))
    })
}

pub(in crate::palw_state_v2) fn paid_event_units(route: &PalwKernelRouteStateV1, reservation: Hash64) -> io::Result<[u16; 7]> {
    route
        .aux
        .get(&(TABLE, key(CURSOR, reservation)))
        .map(|raw| borsh::from_slice::<BudgetCursor>(raw))
        .transpose()
        .map(|row| row.map_or([0; 7], |row| row.units))
}
