//! Operator-only pages on op227. No page is an admission, a spend or
//! evidence of an absent registration on its own. Every page embeds the same exact
//! selected accounting observation, including import epoch and generation.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use kaspa_consensus_core::palw_positive_source_read_v2::{
    CASE_RELAY_PAGE_BYTES_V2 as PAGE, CASE_RELAY_READ_BYTES_V2 as LIMIT, CaseRelayPageV2,
};
pub const VIEW_RELAY: &str = "positive-source-relay-inputs-v2";
pub const MAX_RELAY_JSON: usize = MAX_BYTES + 1024 + 4 * PAGE.div_ceil(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RelayQuery {
    pub source: Query,
    pub pending: Option<TransactionOutpoint>,
    pub offset: usize,
}
impl RelayQuery {
    pub fn key(self) -> io::Result<String> {
        if self.offset >= LIMIT || self.offset % PAGE != 0 {
            return Err(bad());
        }
        let id = match self.pending {
            None => "-".into(),
            Some(p) if p.index == 1 && p.transaction_id != Hash64::default() => p.transaction_id.to_string(),
            _ => return Err(bad()),
        };
        Ok(format!("{}/{}/{}", self.source.key()?, self.offset, id))
    }
    pub fn parse(key: &str) -> io::Result<Self> {
        if key.len() > 550 {
            return Err(bad());
        }
        let (rest, id) = key.rsplit_once('/').ok_or_else(bad)?;
        let (source, offset) = rest.rsplit_once('/').ok_or_else(bad)?;
        let pending = match id {
            "-" => None,
            id if id.len() == 128 => Some(TransactionOutpoint::new(id.parse().map_err(|_| bad())?, 1)),
            _ => return Err(bad()),
        };
        let q = Self { source: Query::parse(source)?, pending, offset: offset.parse().map_err(|_| bad())? };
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
    pending: Option<TransactionOutpoint>,
    offset: usize,
    total: usize,
    data: String,
}

pub fn encode(query: RelayQuery, observation: Observation, page: Option<&CaseRelayPageV2>) -> serde_json::Result<String> {
    // Discard any bytes if post-read validation refused the observation.
    let page = page.filter(|_| matches!(observation.status, Ok(Selected { charge: Charge::Unpaid { .. }, .. })));
    serde_json::to_string(&Response {
        kind: VIEW_RELAY.into(),
        observation,
        pending: query.pending,
        offset: query.offset,
        total: page.map_or(0, CaseRelayPageV2::total),
        data: page.map_or_else(String::new, |p| STANDARD.encode(p.bytes())),
    })
}

/// Append one canonical page or fail the read. Only a matching selected
/// view can supply bytes, even if the old and new live coin are identical.
pub fn append(
    reply: &crate::GetPalwFenceScheduleResponse,
    report: &Observation,
    pending: Option<TransactionOutpoint>,
    total: Option<usize>,
    out: &mut Vec<u8>,
) -> io::Result<usize> {
    if !reply.available || reply.view_json.len() > MAX_RELAY_JSON {
        return Err(bad());
    }
    let r: Response = serde_json::from_str(&reply.view_json)?;
    let query = RelayQuery { source: report.query, pending, offset: out.len() };
    query.key()?;
    if r.kind != VIEW_RELAY || r.offset != query.offset || r.pending != query.pending {
        return Err(bad());
    }
    r.observation.check_view(report.genesis, query.source, true, (reply.found, reply.now_daa))?;
    if let Err(reason) = r.observation.status {
        if r.total != 0 || !r.data.is_empty() {
            return Err(bad());
        }
        return Err(io::Error::new(io::ErrorKind::WouldBlock, format!("selected Case relay originals held ({reason:?})")));
    }
    if r.observation != *report {
        return Err(io::Error::new(io::ErrorKind::WouldBlock, "selected Case relay publication changed"));
    }
    let Ok(Selected { charge: Charge::Unpaid { .. }, original, current: Some(current), .. }) = report.status else {
        return Err(bad());
    };
    if pending.is_some_and(|point| point == original || point == current) {
        return Err(bad());
    }
    append_bytes(r.data, r.total, total, out)
}

pub(super) fn append_bytes(data: String, size: usize, total: Option<usize>, out: &mut Vec<u8>) -> io::Result<usize> {
    if size > LIMIT || size <= out.len() || total.is_some_and(|n| n != size) || total.is_none() != out.is_empty() {
        return Err(bad());
    }
    let len = PAGE.min(size - out.len());
    if data.len() != 4 * len.div_ceil(3) {
        return Err(bad());
    }
    let bytes = STANDARD.decode(data).map_err(|_| bad())?;
    if bytes.len() != len {
        return Err(bad());
    }
    out.try_reserve(len).map_err(|_| io::ErrorKind::WouldBlock)?;
    out.extend_from_slice(&bytes);
    Ok(size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::positive_source::tests::{h, priced, query};

    #[test]
    fn relay_pages_require_the_same_publication_pending_coin_and_exact_suffix() {
        let mut s = priced();
        s.original.index = 1;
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
        let pending = Some(TransactionOutpoint::new(h(20), 1));
        let q = RelayQuery { source: o.query, pending, offset: PAGE };
        let key = q.key().unwrap();
        assert_eq!(RelayQuery::parse(&key).unwrap(), q);
        assert!(RelayQuery::parse(&key.replace(&format!("/{PAGE}/"), &format!("/0{PAGE}/"))).is_err());
        assert!(RelayQuery { offset: PAGE - 1, ..q }.key().is_err());
        let (found, now_daa) = o.envelope();
        let wire = |r: &Response| crate::GetPalwFenceScheduleResponse {
            available: true,
            found,
            now_daa,
            view_json: serde_json::to_string(r).unwrap(),
        };
        let mut r = Response {
            kind: VIEW_RELAY.into(),
            observation: o.clone(),
            pending,
            offset: 0,
            total: PAGE + 2,
            data: STANDARD.encode(vec![7; PAGE]),
        };
        let mut buf = Vec::new();
        r.pending = Some(s.original);
        assert!(append(&wire(&r), &o, r.pending, None, &mut buf).is_err());
        r.pending = pending;
        r.total = 0;
        let data = std::mem::take(&mut r.data);
        assert!(append(&wire(&r), &o, pending, None, &mut buf).is_err());
        assert!(buf.is_empty());
        r.total = PAGE + 2;
        r.data = data;
        let total = Some(append(&wire(&r), &o, pending, None, &mut buf).unwrap());
        assert_eq!(buf.len(), PAGE);
        assert!(append(&wire(&r), &o, pending, total, &mut buf).is_err());
        r.offset = PAGE;
        r.data = STANDARD.encode([1]);
        assert!(append(&wire(&r), &o, pending, total, &mut buf).is_err());
        r.data = STANDARD.encode([1, 2]);
        assert!(append(&wire(&r), &o, None, total, &mut buf).is_err());
        assert!(append(&wire(&r), &o, pending, Some(PAGE + 1), &mut buf).is_err());
        r.observation.status.as_mut().unwrap().generation += 1;
        assert_eq!(append(&wire(&r), &o, pending, total, &mut buf).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(buf.len(), PAGE);
        r.observation = o.clone();
        assert_eq!(append(&wire(&r), &o, pending, total, &mut buf).unwrap(), PAGE + 2);
        assert_eq!(&buf[PAGE..], &[1, 2]);
    }
}
