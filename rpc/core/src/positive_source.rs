//! Operator-only op 227 observation. Historical payments, even spent ones,
//! remain attached to the exact selected Case and first response.
use kaspa_consensus_core::{
    Hash64,
    palw_positive_source_read_v2::{
        PositiveSourceBasisV2, PositiveSourceChargeV2, PositiveSourceCloseV2, PositiveSourcePaymentV2, PositiveSourceReadErrorV2 as E,
        PositiveSourceViewIdV2, SourceAmountsV2, SourceCertificationV2 as P, source_ids,
    },
    tx::TransactionOutpoint,
};
use serde::{Deserialize, Serialize};
use std::io;

pub mod fee;
pub mod open;
pub mod relay;
pub const VIEW: &str = "positive-source-payment-v2";
/// Same op and query. Opt in so old strict readers never receive new fields.
pub const ACCOUNTING_VIEW: &str = "positive-source-accounting-v2";
pub const NEXT_VIEW: &str = "positive-source-next-unpaid-v2";
pub const MAX_BYTES: usize = 8192;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Query {
    pub selected_parent: Hash64,
    pub request: Hash64,
    pub result: Hash64,
    pub unit: u64,
}

fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "inconsistent selected source accounting")
}

impl Query {
    pub fn key(self) -> io::Result<String> {
        if [self.selected_parent, self.request, self.result].contains(&Hash64::default()) {
            return Err(bad());
        }
        Ok(format!("{}/{}/{}/{}", self.selected_parent, self.request, self.result, self.unit))
    }

    pub fn parse(key: &str) -> io::Result<Self> {
        if !(388..=407).contains(&key.len()) {
            return Err(bad());
        }
        let mut parts = key.split('/');
        let mut hash = || parts.next().filter(|s| s.len() == 128).and_then(|s| s.parse().ok()).ok_or_else(bad);
        let q = Self {
            selected_parent: hash()?,
            request: hash()?,
            result: hash()?,
            unit: parts.next().and_then(|s| s.parse().ok()).ok_or_else(bad)?,
        };
        if q.key()? != key {
            return Err(bad());
        }
        Ok(q)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Hold {
    Unavailable,
    Inactive,
    MissingOriginal,
    Mismatch,
    Changed,
    OutOfRange,
    Deadline,
    Budget,
    Unsupported,
}
impl From<E> for Hold {
    fn from(e: E) -> Self {
        match e {
            E::Unavailable => Self::Unavailable,
            E::Inactive => Self::Inactive,
            E::Missing => Self::MissingOriginal,
            E::Binding => Self::Mismatch,
            E::StaleView => Self::Changed,
            E::Range => Self::OutOfRange,
            E::Deadline => Self::Deadline,
            E::Budget => Self::Budget,
            E::UnsupportedSource => Self::Unsupported,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Receipt {
    pub digest: Hash64,
    pub accepting_block: Hash64,
    pub transaction: Hash64,
    pub accepted_daa: u64,
    pub accepted_blue_score: u64,
    pub tx_ordinal: u32,
    pub event_ordinal: u32,
}

impl Receipt {
    fn precedes(self, other: Self) -> bool {
        if self.transaction == other.transaction || self.accepted_daa > other.accepted_daa {
            return false;
        }
        if self.accepting_block == other.accepting_block {
            self.accepted_daa == other.accepted_daa
                && self.accepted_blue_score == other.accepted_blue_score
                && (self.tx_ordinal, self.event_ordinal) < (other.tx_ordinal, other.event_ordinal)
        } else {
            self.accepted_blue_score < other.accepted_blue_score
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Charge {
    Reserved,
    Unpaid { duty: Receipt, response: Receipt },
    Paid { duty: Receipt, response: Receipt, settlement: Receipt, debit: TransactionOutpoint, output: TransactionOutpoint },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Selected {
    pub state_root: Hash64,
    pub accepted_prefix: Hash64,
    pub generation: u64,
    pub import_epoch: u64,
    pub assignment: Hash64,
    pub case: Hash64,
    pub original: TransactionOutpoint,
    pub current: Option<TransactionOutpoint>,
    pub recipient: Hash64,
    pub schedule: Hash64,
    pub unit_amount: u64,
    pub charge: Charge,
    pub reserved: u64,
    pub unpaid: u64,
    pub paid: u64,
    pub fee_remaining: u64,
    pub close: PositiveSourceCloseV2,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basis: Option<PositiveSourceBasisV2>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClosureHold {
    Retention,
    Maturity,
    Fraud,
    NoTerminal,
    Prosecution,
    MissingCertification,
    CertificationPending,
    AttestorLiability,
    UnassignedServiceRights,
    NoFullClosureRecord,
}
impl Selected {
    /// One present blocker for display. Never infer readiness from a clock.
    pub fn closure_hold(&self) -> ClosureHold {
        use ClosureHold as H;
        let c = self.close;
        if c.now_daa < c.retention_until_daa {
            return H::Retention;
        }
        if c.now_daa < c.maturity_daa {
            return H::Maturity;
        }
        if c.pending_fraud {
            return H::Fraud;
        }
        let Some(end) = c.prosecution_through_daa else { return H::NoTerminal };
        if c.now_daa <= end {
            return H::Prosecution;
        }
        match c.certification {
            P::Unavailable => H::MissingCertification,
            P::Pending => H::CertificationPending,
            P::AwaitingRelease => H::AttestorLiability,
            _ if c.unassigned_admission || c.unassigned_record_bytes > 0 || c.unassigned_relations > 0 => H::UnassignedServiceRights,
            _ => H::NoFullClosureRecord,
        }
    }

    /// Recompute from the original rates and distinct canonical openings.
    /// A legacy observation has no such basis, even if the totals look plausible.
    pub fn accounting(&self) -> io::Result<SourceAmountsV2> {
        let b = self.basis.ok_or_else(bad)?;
        let group = match self.charge {
            Charge::Reserved => b.reserved,
            Charge::Unpaid { .. } => b.unpaid,
            Charge::Paid { .. } => b.paid,
        };
        let amounts = b.reprice(self.schedule, &self.close).ok_or_else(bad)?;
        // Each op12 writes one output per paid unit, then the continuation.
        // Count disjoint spends only. The original deposit index is unrelated.
        let current = self.current.ok_or_else(bad)?;
        let mut minimum_units = if current == self.original { 0 } else { u64::from(current.index) };
        if let Charge::Paid { debit, output, .. } = self.charge {
            if output.transaction_id != current.transaction_id {
                minimum_units += u64::from(output.index) + 1;
            } else if output.index >= current.index || (debit == self.original && minimum_units != b.paid.units) {
                return Err(bad());
            }
            if debit != self.original {
                if debit.index == 0 || debit.transaction_id == current.transaction_id || debit.transaction_id == output.transaction_id
                {
                    return Err(bad());
                }
                minimum_units += u64::from(debit.index);
            }
        }
        if !b.includes_unit(group)
            || minimum_units > b.paid.units
            || (amounts.unit, amounts.reserved, amounts.unpaid, amounts.paid, amounts.fee_remaining)
                != (self.unit_amount, self.reserved, self.unpaid, self.paid, self.fee_remaining)
        {
            return Err(bad());
        }
        self.check_reader(&b, &amounts).ok_or_else(bad)?;
        Ok(amounts)
    }

    /// Reader-side cross-check for the SDK. Price raw counts in a wider
    /// accumulator, independently of the node's quote and payment helpers.
    /// Unused openings and unassigned service capacity stay locked.
    fn check_reader(&self, b: &PositiveSourceBasisV2, a: &SourceAmountsV2) -> Option<()> {
        use kaspa_consensus_core::palw_positive_source_read_v2::SourceQuantityV2;
        if b.catalog.units > u64::from(u32::MAX) {
            return None;
        }
        let t = b.tariff;
        let product = |rate: u64, count: u64| u128::from(rate) * u128::from(count);
        let cost =
            |q: SourceQuantityV2| product(t.per_source_unit, q.units).checked_add(product(t.per_source_opening_byte, q.opening_bytes));
        for (q, amount) in [
            (SourceQuantityV2 { units: 1, opening_bytes: b.unit_opening_bytes }, self.unit_amount),
            (b.catalog, a.source_limit),
            (b.reserved, self.reserved),
            (b.unpaid, self.unpaid),
            (b.paid, self.paid),
        ] {
            if cost(q)? != u128::from(amount) {
                return None;
            }
        }
        let capital = u128::from(self.close.retained_capital);
        let current = u128::from(self.fee_remaining) + capital + u128::from(b.surplus);
        let original = current + u128::from(self.paid);
        // Check both envelopes against the opening fee once. A fee overage
        // cannot replace missing retention capital, or vice versa.
        let admission = u128::from(t.admission);
        let relations = product(t.per_checked_relation, self.close.unassigned_relations);
        let record = product(t.per_record_byte, self.close.unassigned_record_bytes);
        let service_limit = admission
            .checked_add(product(t.per_checked_relation, b.max_relations))?
            .checked_add(product(t.per_record_byte, b.max_record_bytes))?;
        let costs = a.service_costs;
        (current == u128::from(b.current_locked)
            && original == u128::from(b.original_locked)
            && capital >= product(t.capital_per_retained_byte, b.retained_bytes)
            && (admission, relations, record) == (u128::from(costs.admission), u128::from(costs.relations), u128::from(costs.record))
            && admission.checked_add(relations)?.checked_add(record)? == u128::from(a.unassigned)
            && service_limit == u128::from(a.service_limit)
            && u128::from(a.source_limit) + service_limit <= u128::from(self.fee_remaining) + u128::from(self.paid))
        .then_some(())
    }

    fn check(&self) -> io::Result<()> {
        if self.basis.is_some() {
            self.accounting()?;
        }
        let zero = Hash64::default();
        let valid = |r: Receipt| {
            r.accepted_daa <= self.close.now_daa
                && r.event_ordinal == 0
                && r.digest == r.transaction
                && ![r.transaction, r.accepting_block].contains(&zero)
        };
        let charged = match self.charge {
            Charge::Reserved => self.reserved,
            Charge::Unpaid { duty, response } if valid(duty) && valid(response) && duty.precedes(response) => self.unpaid,
            Charge::Paid { duty, response, settlement, debit, output }
                if valid(duty)
                    && valid(response)
                    && valid(settlement)
                    && duty.precedes(response)
                    && response.precedes(settlement)
                    && duty.precedes(settlement)
                    && output.transaction_id == settlement.transaction
                    && debit.transaction_id != zero
                    && debit.transaction_id != output.transaction_id
                    && output.transaction_id != self.original.transaction_id
                    && (debit.transaction_id != self.original.transaction_id || debit == self.original)
                    && self.current.is_none_or(|p| p.transaction_id != debit.transaction_id)
                    && self.current.is_none_or(|p| p.transaction_id != output.transaction_id || p.index > output.index) =>
            {
                self.paid
            }
            _ => return Err(bad()),
        };
        // The r1 tariff is strictly positive per unit. This is only a
        // lower bound. The selected node reopens the actual schedule.
        let minimum = self
            .reserved
            .checked_add(self.unpaid)
            .and_then(|n| n.checked_add(u64::from(self.close.unassigned_admission)))
            .and_then(|n| n.checked_add(self.close.unassigned_record_bytes))
            .and_then(|n| n.checked_add(self.close.unassigned_relations));
        if [
            self.state_root,
            self.accepted_prefix,
            self.assignment,
            self.case,
            self.original.transaction_id,
            self.recipient,
            self.schedule,
        ]
        .contains(&zero)
            || self.unit_amount == 0
            || charged < self.unit_amount
            || minimum.is_none_or(|n| n > self.fee_remaining)
            || self.fee_remaining.checked_add(self.paid).and_then(|n| n.checked_add(self.close.retained_capital)).is_none()
            || (self.paid == 0 && self.current != Some(self.original))
            || (self.paid != 0 && self.current.is_some_and(|p| p.transaction_id == self.original.transaction_id || p.index == 0))
            || self.current.is_none() && (self.fee_remaining != 0 || self.close.retained_capital != 0)
            || self.current.is_some_and(|p| p.transaction_id == zero)
        {
            return Err(bad());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Observation {
    kind: String,
    read_only: bool,
    pub genesis: Hash64,
    pub query: Query,
    pub status: Result<Selected, Hold>,
    pub closure_hold: Option<ClosureHold>,
}

impl Observation {
    pub fn derive(genesis: Hash64, query: Query, answer: Result<(PositiveSourceViewIdV2, PositiveSourcePaymentV2, u64), E>) -> Self {
        Self::derive_view(genesis, query, answer, false)
    }

    pub fn derive_view(
        genesis: Hash64,
        query: Query,
        answer: Result<(PositiveSourceViewIdV2, PositiveSourcePaymentV2, u64), E>,
        accounting: bool,
    ) -> Self {
        let status = answer.map_err(Hold::from).and_then(|(view, p, import_epoch)| {
            if query.selected_parent != view.selected_parent {
                return Err(Hold::Changed);
            }
            if (p.request.id(), p.result) != source_ids(query.request, query.result)
                || query.unit != p.unit
                || !(p.request.first..p.request.end).contains(&p.unit)
            {
                return Err(Hold::Mismatch);
            }
            macro_rules! receipt {
                ($r:expr) => {{
                    let a = $r;
                    Receipt {
                        digest: Hash64::from_bytes(a.digest.0),
                        transaction: Hash64::from_bytes(a.origin.carrier_transaction.0),
                        accepting_block: Hash64::from_bytes(a.origin.accepting_block.0),
                        accepted_daa: a.origin.accepted_daa,
                        accepted_blue_score: a.origin.accepted_blue_score,
                        tx_ordinal: a.origin.accepted_tx_ordinal,
                        event_ordinal: a.origin.event_ordinal,
                    }
                }};
            }
            let charge = match p.charge {
                PositiveSourceChargeV2::Reserved => Charge::Reserved,
                PositiveSourceChargeV2::Earned { duty, response, payment: None } => {
                    Charge::Unpaid { duty: receipt!(duty), response: receipt!(response) }
                }
                PositiveSourceChargeV2::Earned { duty, response, payment: Some(t) } => Charge::Paid {
                    duty: receipt!(duty),
                    response: receipt!(response),
                    settlement: receipt!(t.accepted),
                    debit: t.debit,
                    output: t.output,
                },
            };
            let s = Selected {
                state_root: view.state_root,
                accepted_prefix: view.accepted_prefix,
                generation: view.generation,
                import_epoch,
                assignment: Hash64::from_bytes(p.assignment.0.0),
                case: Hash64::from_bytes(p.request.case.0.0),
                original: p.original,
                current: p.current,
                recipient: p.recipient,
                schedule: Hash64::from_bytes(p.schedule.0),
                unit_amount: p.amount,
                charge,
                reserved: p.reserved,
                unpaid: p.unpaid,
                paid: p.paid,
                fee_remaining: p.fee_remaining,
                close: p.close,
                basis: accounting.then_some(p.basis),
            };
            s.check().map_err(|_| Hold::Mismatch)?;
            Ok(s)
        });
        Self {
            kind: if accounting { ACCOUNTING_VIEW } else { VIEW }.into(),
            read_only: true,
            genesis,
            query,
            closure_hold: status.as_ref().ok().map(Selected::closure_hold),
            status,
        }
    }

    pub fn envelope(&self) -> (bool, u64) {
        (self.status.is_ok(), self.status.as_ref().map_or(0, |s| s.close.now_daa))
    }

    pub fn decode(reply: &crate::GetPalwFenceScheduleResponse, genesis: Hash64, query: Query) -> io::Result<Self> {
        Self::decode_view(reply, genesis, query, false)
    }

    pub fn decode_view(
        reply: &crate::GetPalwFenceScheduleResponse,
        genesis: Hash64,
        query: Query,
        accounting: bool,
    ) -> io::Result<Self> {
        if !reply.available || reply.view_json.len() > MAX_BYTES || genesis == Hash64::default() {
            return Err(bad());
        }
        let o: Self = serde_json::from_str(&reply.view_json)?;
        o.check_view(genesis, query, accounting, (reply.found, reply.now_daa))?;
        Ok(o)
    }

    fn check_view(&self, genesis: Hash64, query: Query, accounting: bool, envelope: (bool, u64)) -> io::Result<()> {
        let o = self;
        query.key()?;
        let expected = if accounting { ACCOUNTING_VIEW } else { VIEW };
        if o.kind != expected
            || o.status.as_ref().is_ok_and(|s| s.basis.is_some() != accounting)
            || !o.read_only
            || o.genesis != genesis
            || o.query != query
            || o.envelope() != envelope
            || o.closure_hold != o.status.as_ref().ok().map(Selected::closure_hold)
        {
            return Err(bad());
        }
        if let Ok(s) = &o.status {
            s.check()?;
            // Ordinals are local to a source kind. The combined catalog
            // only gives an upper bound; the node checks the literal range.
            if s.basis.is_some_and(|b| query.unit >= b.catalog.units) {
                return Err(bad());
            }
        }
        Ok(())
    }
}

/// Operator discovery by Result. Empty means there is no unpaid first
/// response at this tip. It says nothing about pending work or release.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NextQuery {
    pub selected_parent: Hash64,
    pub result: Hash64,
}
impl NextQuery {
    pub fn key(self) -> io::Result<String> {
        if [self.selected_parent, self.result].contains(&Hash64::default()) {
            return Err(bad());
        }
        Ok(format!("{}/{}", self.selected_parent, self.result))
    }
    pub fn parse(key: &str) -> io::Result<Self> {
        if key.len() != 257 {
            return Err(bad());
        }
        let (p, r) = key.split_once('/').ok_or_else(bad)?;
        if p.len() != 128 || r.len() != 128 {
            return Err(bad());
        }
        let q = Self { selected_parent: p.parse().map_err(|_| bad())?, result: r.parse().map_err(|_| bad())? };
        if q.key()? != key {
            return Err(bad());
        }
        Ok(q)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NextObservation {
    kind: String,
    genesis: Hash64,
    query: NextQuery,
    pub status: Result<Option<Observation>, Hold>,
}

impl NextObservation {
    pub fn derive(
        genesis: Hash64,
        query: NextQuery,
        answer: Result<Option<(PositiveSourceViewIdV2, PositiveSourcePaymentV2, u64)>, E>,
    ) -> Self {
        let status = answer.map_err(Hold::from).and_then(|found| {
            let Some((v, p, epoch)) = found else { return Ok(None) };
            let exact = Query {
                selected_parent: query.selected_parent,
                result: query.result,
                request: Hash64::from_bytes(p.request.id().0.0),
                unit: p.unit,
            };
            let o = Observation::derive_view(genesis, exact, Ok((v, p, epoch)), true);
            if !matches!(o.status?.charge, Charge::Unpaid { .. }) {
                return Err(Hold::Mismatch);
            }
            Ok(Some(o))
        });
        Self { kind: NEXT_VIEW.into(), genesis, query, status }
    }

    pub fn envelope(&self) -> (bool, u64) {
        match &self.status {
            Ok(Some(o)) => o.envelope(),
            _ => (false, 0),
        }
    }

    pub fn decode(reply: &crate::GetPalwFenceScheduleResponse, genesis: Hash64, query: NextQuery) -> io::Result<Self> {
        query.key()?;
        if !reply.available || reply.view_json.len() > MAX_BYTES || genesis == Hash64::default() {
            return Err(bad());
        }
        let next: Self = serde_json::from_str(&reply.view_json)?;
        if next.kind != NEXT_VIEW || next.genesis != genesis || next.query != query || next.envelope() != (reply.found, reply.now_daa)
        {
            return Err(bad());
        }
        if let Ok(Some(o)) = &next.status {
            if o.query.selected_parent != query.selected_parent
                || o.query.result != query.result
                || !matches!(o.status, Ok(Selected { charge: Charge::Unpaid { .. }, .. }))
            {
                return Err(bad());
            }
            o.check_view(genesis, o.query, true, next.envelope())?;
        }
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn h(i: u8) -> Hash64 {
        Hash64::from_bytes([i; 64])
    }
    pub(super) fn query() -> Query {
        Query { selected_parent: h(1), request: h(2), result: h(3), unit: 0 }
    }
    fn selected() -> Selected {
        let event = |i: u8| Receipt {
            digest: h(i),
            transaction: h(i),
            accepting_block: h(9),
            accepted_daa: 19,
            accepted_blue_score: 42,
            tx_ordinal: u32::from(i),
            event_ordinal: 0,
        };
        Selected {
            state_root: h(8),
            accepted_prefix: h(7),
            generation: 3,
            import_epoch: 8,
            assignment: h(11),
            case: h(12),
            original: TransactionOutpoint::new(h(13), 2),
            current: Some(TransactionOutpoint::new(h(6), 2)),
            recipient: h(15),
            schedule: h(16),
            unit_amount: 7,
            charge: Charge::Paid {
                duty: event(4),
                response: event(5),
                settlement: event(6),
                debit: TransactionOutpoint::new(h(13), 2),
                output: TransactionOutpoint::new(h(6), 1),
            },
            reserved: 8,
            unpaid: 6,
            paid: 14,
            fee_remaining: 52,
            basis: None,
            close: PositiveSourceCloseV2 {
                now_daa: 31,
                retention_until_daa: 24,
                maturity_daa: 28,
                pending_fraud: false,
                prosecution_through_daa: Some(30),
                certification: P::AwaitingRelease,
                unassigned_admission: true,
                unassigned_record_bytes: 35,
                unassigned_relations: 2,
                retained_capital: 70,
            },
        }
    }

    fn reply(o: &Observation) -> crate::GetPalwFenceScheduleResponse {
        let (found, now_daa) = o.envelope();
        crate::GetPalwFenceScheduleResponse { available: true, found, now_daa, view_json: serde_json::to_string(o).unwrap() }
    }

    #[test]
    fn selected_source_identity_is_canonical_and_import_changes_remain_holds() {
        for unit in [0, u64::MAX] {
            let q = Query { unit, ..query() };
            let key = q.key().unwrap();
            assert_eq!(Query::parse(&key).unwrap(), q);
            assert!(Query::parse(&format!("{key}/")).is_err());
        }
        let q = query();
        let key = q.key().unwrap();
        assert!(Query::parse(&format!("{key}0")).is_err());
        let o = Observation::derive(h(22), q, Err(E::StaleView));
        let envelope = reply(&o);
        assert_eq!(Observation::decode(&envelope, h(22), q).unwrap().status, Err(Hold::Changed));
        assert!(Observation::decode(&envelope, h(21), q).is_err());
        assert!(Observation::decode(&envelope, h(22), Query { selected_parent: h(7), ..q }).is_err());
        assert!(Observation::decode(&envelope, h(22), Query { unit: 1, ..q }).is_err());
        let mut forged = envelope;
        forged.found = true;
        assert!(Observation::decode(&forged, h(22), q).is_err());
    }

    #[test]
    fn discovery_separates_empty_from_missing_and_rejects_another_result_or_paid_unit() {
        let q = query();
        let target = NextQuery { selected_parent: q.selected_parent, result: q.result };
        let key = target.key().unwrap();
        assert_eq!(NextQuery::parse(&key).unwrap(), target);
        assert!(NextQuery::parse(&q.key().unwrap()).is_err());
        assert!(Query::parse(&key).is_err());
        let wire = |n: &NextObservation| {
            let (found, now_daa) = n.envelope();
            crate::GetPalwFenceScheduleResponse { available: true, found, now_daa, view_json: serde_json::to_string(n).unwrap() }
        };
        let decode = |n: &NextObservation| NextObservation::decode(&wire(n), h(4), target);
        let mut n = NextObservation::derive(h(4), target, Err(E::Missing));
        assert_eq!(decode(&n).unwrap().status, Err(Hold::MissingOriginal));
        n.status = Ok(None);
        assert_eq!(decode(&n).unwrap().status, Ok(None));
        let mut s = priced();
        let mut o = Observation {
            kind: ACCOUNTING_VIEW.into(),
            read_only: true,
            genesis: h(4),
            query: q,
            status: Ok(s),
            closure_hold: Some(s.closure_hold()),
        };
        n.status = Ok(Some(o.clone()));
        assert!(decode(&n).is_err());
        let Charge::Paid { duty, response, .. } = s.charge else { unreachable!() };
        s.charge = Charge::Unpaid { duty, response };
        s.basis.as_mut().unwrap().unit_opening_bytes = 5;
        s.unit_amount = 6;
        o.status = Ok(s);
        o.closure_hold = Some(s.closure_hold());
        n.status = Ok(Some(o.clone()));
        assert_eq!(decode(&n).unwrap(), n);
        assert!(NextObservation::decode(&wire(&n), h(4), NextQuery { selected_parent: h(6), ..target }).is_err());
        for wrong in [Query { result: h(5), ..q }, Query { unit: 4, ..q }, Query { request: Hash64::default(), ..q }] {
            n.status = Ok(Some(Observation { query: wrong, ..o.clone() }));
            assert!(decode(&n).is_err());
        }
        o.status.as_mut().unwrap().basis = None;
        n.status = Ok(Some(o));
        assert!(decode(&n).is_err());
    }

    pub(super) fn priced() -> Selected {
        use kaspa_consensus_core::{
            palw_positive_assignment_resources_v2::AssignmentCaseFeeScheduleV2, palw_positive_source_read_v2::SourceQuantityV2,
        };
        let tariff = AssignmentCaseFeeScheduleV2 {
            version: 2,
            revision: 1,
            admission: 1,
            per_source_unit: 1,
            per_source_opening_byte: 1,
            per_checked_relation: 1,
            per_record_byte: 1,
            capital_per_retained_byte: 2,
        };
        let quantity = |units, opening_bytes| SourceQuantityV2 { units, opening_bytes };
        let basis = PositiveSourceBasisV2 {
            tariff,
            unit_opening_bytes: 6,
            catalog: quantity(4, 24),
            reserved: quantity(1, 7),
            unpaid: quantity(1, 5),
            paid: quantity(2, 12),
            max_record_bytes: 35,
            max_relations: 2,
            retained_bytes: 35,
            original_locked: 147,
            current_locked: 133,
            surplus: 11,
        };
        Selected { schedule: Hash64::from_bytes(tariff.id().0), basis: Some(basis), ..selected() }
    }

    #[test]
    fn original_case_rates_price_each_partition_and_surplus_without_counting_reservations_twice() {
        let s = priced();
        let amounts = s.accounting().unwrap();
        assert_eq!((amounts.source_limit, amounts.service_limit, amounts.unassigned), (28, 38, 38));
        assert_eq!((amounts.reserved, amounts.unpaid, amounts.paid, amounts.fee_remaining), (8, 6, 14, 52));
        let b = s.basis.unwrap();
        // A shorter final opening leaves spare bytes even with all units requested.
        let mut padded = b;
        padded.catalog.opening_bytes += 1;
        padded.original_locked += 1;
        padded.current_locked += 1;
        assert!(Selected { basis: Some(padded), fee_remaining: 53, ..s }.check().is_ok());
        let mut short = b;
        short.catalog.units -= 1;
        let mut moved = b;
        moved.paid.opening_bytes -= 1;
        moved.reserved.opening_bytes += 1;
        let mut hidden = b;
        hidden.paid.units = 1;
        hidden.paid.opening_bytes = 13; // same price, impossible single queried opening
        for wrong in [
            short,
            moved,
            hidden,
            PositiveSourceBasisV2 { surplus: 12, ..b },
            PositiveSourceBasisV2 { original_locked: 146, ..b },
            PositiveSourceBasisV2 { current_locked: 132, ..b },
            PositiveSourceBasisV2 { retained_bytes: 36, ..b },
            PositiveSourceBasisV2 { max_record_bytes: 34, ..b },
            PositiveSourceBasisV2 { max_relations: 1, ..b },
            PositiveSourceBasisV2 { max_record_bytes: u64::MAX, ..b },
        ] {
            assert!(Selected { basis: Some(wrong), ..s }.check().is_err());
        }
        assert!(Selected { schedule: h(16), ..s }.check().is_err());
        assert!(Selected { unit_amount: 6, ..s }.check().is_err());
        let mut changed = b;
        changed.tariff.per_checked_relation = 2;
        assert!(Selected { schedule: Hash64::from_bytes(changed.tariff.id().0), basis: Some(changed), ..s }.check().is_err());
    }

    #[test]
    fn repricing_distinguishes_earned_pending_and_paid_units_across_a_payment_reorg() {
        let mut s = priced();
        let mut b = s.basis.unwrap();
        b.tariff.admission = 7;
        b.tariff.per_source_unit = 9;
        b.tariff.per_source_opening_byte = 2;
        b.tariff.per_checked_relation = 5;
        b.tariff.per_record_byte = 2;
        s.schedule = Hash64::from_bytes(b.tariff.id().0);
        s.close.unassigned_record_bytes = 30;
        b.original_locked = 252;
        b.current_locked = 210;
        s.unit_amount = 21;
        s.paid = 42;
        s.reserved = 23;
        s.unpaid = 19;
        s.fee_remaining = 129;
        s.basis = Some(b);
        s.check().unwrap();
        let a = s.accounting().unwrap();
        assert_eq!((a.source_limit, a.service_limit, a.unassigned), (84, 87, 77));
        let costs = a.service_costs;
        assert_eq!((costs.admission, costs.record, costs.relations, costs.total), (7, 60, 10, 77));
        let Charge::Paid { duty, response, .. } = s.charge else { unreachable!() };
        let mut prior = s;
        prior.charge = Charge::Unpaid { duty, response };
        prior.current = Some(prior.original);
        prior.paid = 0;
        prior.unpaid = 61;
        prior.fee_remaining = 171;
        // Matching totals alone are insufficient if the old payment
        // quantities or the previous continuation are retained.
        assert!(prior.check().is_err());
        let previous = prior.basis.as_mut().unwrap();
        previous.paid = Default::default();
        previous.unpaid.units = 3;
        previous.unpaid.opening_bytes = 17;
        assert!(prior.check().is_err());
        prior.basis.as_mut().unwrap().current_locked = 252;
        prior.check().unwrap();
        assert_eq!(prior.accounting().unwrap().unassigned, 77);
        assert_eq!(s.accounting().unwrap(), a);
    }

    #[test]
    fn distinct_payment_outputs_and_continuations_fit_the_selected_paid_unit_count() {
        let mut s = priced();
        s.check().unwrap();
        // Two paid units cannot fund two outputs in a prior transaction
        // and a third in the current one, even at identical total cost.
        s.current = Some(TransactionOutpoint::new(h(20), 1));
        assert!(s.check().is_err());
        let Charge::Paid { ref mut output, .. } = s.charge else { unreachable!() };
        output.index = 0;
        s.check().unwrap();
        let Charge::Paid { ref mut debit, .. } = s.charge else { unreachable!() };
        *debit = TransactionOutpoint::new(h(21), 1);
        assert!(s.check().is_err());
        s.current = Some(TransactionOutpoint::new(h(6), 1));
        s.check().unwrap();
        let Charge::Paid { ref mut debit, .. } = s.charge else { unreachable!() };
        *debit = s.original;
        assert!(s.check().is_err());
        s.current = Some(TransactionOutpoint::new(h(6), 3));
        assert!(s.check().is_err());
    }

    #[test]
    fn source_reader_bounds_the_ordinal_and_rebuilds_the_coin_from_distinct_rate_classes() {
        let s = priced();
        let b = s.basis.unwrap();
        let a = s.accounting().unwrap();
        let decode = |unit| {
            let q = Query { unit, ..query() };
            let o = Observation {
                kind: ACCOUNTING_VIEW.into(),
                read_only: true,
                genesis: h(22),
                query: q,
                status: Ok(s),
                closure_hold: Some(s.closure_hold()),
            };
            Observation::decode_view(&reply(&o), h(22), q, true)
        };
        decode(0).unwrap();
        assert!(decode(b.catalog.units).is_err());
        assert!(decode(u64::MAX).is_err());
        // The same total and continuation can hide a shifted earned fee,
        // a capital shortfall or an underfunded full catalog.
        for wrong in [
            Selected { reserved: 7, unpaid: 7, ..s },
            Selected { fee_remaining: 53, close: PositiveSourceCloseV2 { retained_capital: 69, ..s.close }, ..s },
            Selected { fee_remaining: 51, close: PositiveSourceCloseV2 { retained_capital: 71, ..s.close }, ..s },
        ] {
            assert!(wrong.check_reader(&b, &a).is_none());
        }
        let mut wide = b;
        wide.tariff.per_checked_relation = u64::MAX;
        wide.tariff.per_record_byte = u64::MAX;
        wide.max_relations = u64::MAX;
        wide.max_record_bytes = u64::MAX;
        assert!(s.check_reader(&wide, &a).is_none());
        let mut swapped = a;
        std::mem::swap(&mut swapped.service_costs.record, &mut swapped.service_costs.relations);
        assert!(s.check_reader(&b, &swapped).is_none());
    }

    #[test]
    fn original_accounting_cannot_be_downgraded_to_a_legacy_fee_floor_or_another_view() {
        let q = query();
        let s = priced();
        let mut o = Observation {
            kind: ACCOUNTING_VIEW.into(),
            read_only: true,
            genesis: h(22),
            query: q,
            status: Ok(s),
            closure_hold: Some(s.closure_hold()),
        };
        let exact = |o: &Observation| Observation::decode_view(&reply(o), h(22), q, true);
        assert_eq!(exact(&o).unwrap(), o);
        assert!(Observation::decode(&reply(&o), h(22), q).is_err());
        o.status.as_mut().unwrap().basis = None;
        assert!(exact(&o).is_err());
        o.kind = VIEW.into();
        assert!(exact(&o).is_err());
        assert!(!reply(&o).view_json.contains("basis"));
        assert_eq!(Observation::decode(&reply(&o), h(22), q).unwrap(), o);
        let held = Observation::derive_view(h(22), q, Err(E::StaleView), true);
        assert_eq!(exact(&held).unwrap().status, Err(Hold::Changed));
    }

    #[test]
    fn recorded_transfer_is_not_an_unspent_test_or_capital_release() {
        let mut s = selected();
        let q = query();
        let o = Observation {
            kind: VIEW.into(),
            read_only: true,
            genesis: h(22),
            query: q,
            status: Ok(s),
            closure_hold: Some(ClosureHold::AttestorLiability),
        };
        assert_eq!(Observation::decode(&reply(&o), h(22), q).unwrap(), o);
        let mut swapped = o.clone();
        swapped.closure_hold = Some(ClosureHold::NoFullClosureRecord);
        assert!(Observation::decode(&reply(&swapped), h(22), q).is_err());
        s.close.now_daa = 30;
        assert_eq!(s.closure_hold(), ClosureHold::Prosecution);
        s.close.now_daa = 31;
        s.close.certification = P::ReleaseRecorded;
        assert_eq!(s.closure_hold(), ClosureHold::UnassignedServiceRights);
        let Charge::Paid { duty, response, settlement, debit, output } = s.charge else { unreachable!() };
        for wrong in [
            Charge::Paid { duty, response, settlement, debit, output: TransactionOutpoint::new(h(7), 1) },
            Charge::Paid { duty, response, settlement, debit, output: s.current.unwrap() },
            Charge::Paid { duty: response, response: duty, settlement, debit, output },
            Charge::Paid {
                duty: Receipt { transaction: settlement.transaction, digest: settlement.digest, ..duty },
                response,
                settlement,
                debit,
                output,
            },
            Charge::Paid { duty, response, settlement, debit: TransactionOutpoint::new(debit.transaction_id, 3), output },
            Charge::Unpaid { duty, response },
        ] {
            assert!(Selected { charge: wrong, ..s }.check().is_err());
        }
        assert!(Selected { fee_remaining: 51, ..s }.check().is_err());
        assert!(Selected { fee_remaining: u64::MAX, ..s }.check().is_err());
        assert!(Selected { current: Some(s.original), ..s }.check().is_err());
        assert!(Selected { current: Some(TransactionOutpoint::new(h(6), 0)), ..s }.check().is_err());
        let first = Selected { charge: Charge::Reserved, paid: 0, current: Some(s.original), ..s };
        assert!(first.check().is_ok());
        assert!(Selected { current: s.current, ..first }.check().is_err());
    }
}
