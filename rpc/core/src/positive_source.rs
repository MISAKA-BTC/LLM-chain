//! Operator-only op 227 observation. Historical payments, even spent ones,
//! remain attached to the exact selected Case and first response.
use kaspa_consensus_core::{
    Hash64,
    palw_positive_source_read_v2::{
        PositiveSourceChargeV2, PositiveSourceCloseV2, PositiveSourcePaymentV2, PositiveSourceReadErrorV2 as E,
        PositiveSourceViewIdV2, SourceCertificationV2 as P, source_ids,
    },
    tx::TransactionOutpoint,
};
use serde::{Deserialize, Serialize};
use std::io;

pub const VIEW: &str = "positive-source-payment-v2";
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

    fn check(&self) -> io::Result<()> {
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
            };
            s.check().map_err(|_| Hold::Mismatch)?;
            Ok(s)
        });
        Self {
            kind: VIEW.into(),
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
        if !reply.available || reply.view_json.len() > MAX_BYTES || genesis == Hash64::default() {
            return Err(bad());
        }
        query.key()?;
        let o: Self = serde_json::from_str(&reply.view_json)?;
        if o.kind != VIEW
            || !o.read_only
            || o.genesis != genesis
            || o.query != query
            || o.envelope() != (reply.found, reply.now_daa)
            || o.closure_hold != o.status.as_ref().ok().map(Selected::closure_hold)
        {
            return Err(bad());
        }
        if let Ok(s) = &o.status {
            s.check()?;
        }
        Ok(o)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(i: u8) -> Hash64 {
        Hash64::from_bytes([i; 64])
    }
    fn query() -> Query {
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
