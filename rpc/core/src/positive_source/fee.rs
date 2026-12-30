//! A single fee nomination for a still-unpaid Case. The service may
//! exclude it or withhold an answer. Neither outcome is a spend permit.
use super::*;
use kaspa_consensus_core::{mldsa87_primitives::p2pkh_mldsa87_payload, tx::UtxoEntry};

pub const VIEW_FEE: &str = "positive-source-fee-coin-v2";
pub const MAX_FEE_JSON: usize = MAX_BYTES + 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FeeQuery {
    pub source: Query,
    pub point: TransactionOutpoint,
}
impl FeeQuery {
    pub fn key(self) -> io::Result<String> {
        if self.point.transaction_id == Hash64::default() {
            return Err(bad());
        }
        Ok(format!("{}/{}/{}", self.source.key()?, self.point.transaction_id, self.point.index))
    }
    pub fn parse(key: &str) -> io::Result<Self> {
        if key.len() > 547 {
            return Err(bad());
        }
        let (rest, index) = key.rsplit_once('/').ok_or_else(bad)?;
        let (source, id) = rest.rsplit_once('/').ok_or_else(bad)?;
        if id.len() != 128 {
            return Err(bad());
        }
        let q = Self {
            source: Query::parse(source)?,
            point: TransactionOutpoint::new(id.parse().map_err(|_| bad())?, index.parse().map_err(|_| bad())?),
        };
        if q.key()? != key {
            return Err(bad());
        }
        Ok(q)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Response {
    kind: String,
    observation: Observation,
    point: TransactionOutpoint,
    decision: Decision,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Decision {
    Unavailable,
    Excluded,
    Available(UtxoEntry),
}

pub fn encode(q: FeeQuery, observation: Observation, coin: Option<UtxoEntry>) -> serde_json::Result<String> {
    let decision = match observation.status {
        Ok(Selected { charge: Charge::Unpaid { .. }, .. }) if observation.query == q.source => {
            coin.map_or(Decision::Excluded, Decision::Available)
        }
        _ => Decision::Unavailable,
    };
    serde_json::to_string(&Response { kind: VIEW_FEE.into(), observation, point: q.point, decision })
}

pub fn decode(
    reply: &crate::GetPalwFenceScheduleResponse,
    report: &Observation,
    point: TransactionOutpoint,
) -> io::Result<Option<UtxoEntry>> {
    if !reply.available || reply.view_json.len() > MAX_FEE_JSON {
        return Err(bad());
    }
    FeeQuery { source: report.query, point }.key()?;
    let r: Response = serde_json::from_str(&reply.view_json)?;
    if r.kind != VIEW_FEE || r.point != point {
        return Err(bad());
    }
    r.observation.check_view(report.genesis, report.query, true, (reply.found, reply.now_daa))?;
    let held = || io::Error::new(io::ErrorKind::WouldBlock, "selected source fee coin unavailable or publication changed");
    if r.observation != *report {
        return Err(held());
    }
    let s = report.status.as_ref().map_err(|_| held())?;
    if !matches!(s.charge, Charge::Unpaid { .. }) || s.current.is_none() {
        return Err(held());
    }
    match r.decision {
        Decision::Unavailable => Err(held()),
        Decision::Excluded => Ok(None),
        Decision::Available(c) => {
            if point == s.original
                || Some(point) == s.current
                || c.amount == 0
                || c.block_daa_score > s.close.now_daa
                || p2pkh_mldsa87_payload(&c.script_public_key).is_none()
            {
                return Err(bad());
            }
            Ok(Some(c))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::positive_source::tests::{h, priced, query};
    use kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk;
    #[test]
    fn source_fee_exclusion_and_unavailable_are_distinct_and_pin_the_full_publication() {
        let mut s = priced();
        let Charge::Paid { duty, response, .. } = s.charge else { unreachable!() };
        s.charge = Charge::Unpaid { duty, response };
        s.basis.as_mut().unwrap().unit_opening_bytes = 5;
        s.unit_amount = 6;
        let o = Observation {
            kind: ACCOUNTING_VIEW.into(),
            read_only: true,
            genesis: h(4),
            query: query(),
            status: Ok(s),
            closure_hold: Some(s.closure_hold()),
        };
        let point = TransactionOutpoint::new(h(42), 3);
        let q = FeeQuery { source: o.query, point };
        assert_eq!(FeeQuery::parse(&q.key().unwrap()).unwrap(), q);
        assert!(FeeQuery::parse(&q.key().unwrap().replace("/3", "/03")).is_err());
        let c = UtxoEntry::new(13, p2pkh_mldsa87_spk(&h(31).as_bytes()), 1, false);
        let wire = |point, obs: &Observation, coin| {
            let (found, now_daa) = obs.envelope();
            let view_json = encode(FeeQuery { point, ..q }, obs.clone(), coin).unwrap();
            crate::GetPalwFenceScheduleResponse { available: true, found, now_daa, view_json }
        };
        let ok = wire(point, &o, Some(c.clone()));
        assert_eq!(decode(&ok, &o, point).unwrap(), Some(c.clone()));
        assert_eq!(decode(&wire(point, &o, None), &o, point).unwrap(), None);
        assert!(decode(&ok, &o, s.original).is_err());
        assert!(decode(&wire(s.original, &o, Some(c.clone())), &o, s.original).is_err());
        let mut other = o.clone();
        other.status.as_mut().unwrap().import_epoch += 1;
        assert_eq!(decode(&wire(point, &other, None), &o, point).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        let stale = Observation::derive_view(o.genesis, q.source, Err(E::StaleView), true);
        let reply = wire(point, &stale, Some(c));
        let r: Response = serde_json::from_str(&reply.view_json).unwrap();
        assert!(matches!(r.decision, Decision::Unavailable));
        assert_eq!(decode(&reply, &o, point).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }
}
