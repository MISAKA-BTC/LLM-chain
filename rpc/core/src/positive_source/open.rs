//! Operator-only frame zero. The selected journal identity, not the
//! presence of an unpaid Case, determines which Open can be returned.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use kaspa_consensus_core::palw_positive_source_read_v2::{
    CASE_RELAY_PAGE_BYTES_V2 as PAGE, CASE_RELAY_READ_BYTES_V2 as LIMIT, CaseRelayPageV2,
};
pub const VIEW_OPEN: &str = "positive-assignment-open-v2";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpenQuery {
    pub selected_parent: Hash64,
    pub generation: u64,
    pub import_epoch: u64,
    pub assignment: Hash64,
    pub frame: Hash64,
    pub offset: usize,
}
impl OpenQuery {
    pub fn key(self) -> io::Result<String> {
        if self.offset >= LIMIT
            || self.offset % PAGE != 0
            || [self.selected_parent, self.assignment, self.frame].contains(&Hash64::default())
        {
            return Err(bad());
        }
        Ok(format!(
            "{}/{}/{}/{}/{}/{}",
            self.selected_parent, self.generation, self.import_epoch, self.assignment, self.frame, self.offset
        ))
    }
    pub fn parse(key: &str) -> io::Result<Self> {
        if key.len() > 456 {
            return Err(bad());
        }
        let mut parts = key.split('/');
        let mut next = || parts.next().ok_or_else(bad);
        let hash = |s: &str| if s.len() == 128 { s.parse::<Hash64>().map_err(|_| bad()) } else { Err(bad()) };
        let q = Self {
            selected_parent: hash(next()?)?,
            generation: next()?.parse().map_err(|_| bad())?,
            import_epoch: next()?.parse().map_err(|_| bad())?,
            assignment: hash(next()?)?,
            frame: hash(next()?)?,
            offset: next()?.parse().map_err(|_| bad())?,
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
    genesis: Hash64,
    query: OpenQuery,
    parent_daa: u64,
    hold: Option<Hold>,
    total: usize,
    data: String,
}

pub fn encode(
    genesis: Hash64,
    query: OpenQuery,
    answer: Result<(u64, CaseRelayPageV2), E>,
) -> ((bool, u64), serde_json::Result<String>) {
    let (parent_daa, hold, total, data) = match answer {
        Ok((daa, page)) => (daa, None, page.total(), STANDARD.encode(page.bytes())),
        Err(e) => (0, Some(Hold::from(e)), 0, String::new()),
    };
    (
        (hold.is_none(), parent_daa),
        serde_json::to_string(&Response { kind: VIEW_OPEN.into(), genesis, query, parent_daa, hold, total, data }),
    )
}

pub fn append(
    reply: &crate::GetPalwFenceScheduleResponse,
    genesis: Hash64,
    parent_daa: u64,
    q: OpenQuery,
    total: Option<usize>,
    out: &mut Vec<u8>,
) -> io::Result<usize> {
    q.key()?;
    if !reply.available || reply.view_json.len() > relay::MAX_RELAY_JSON || q.offset != out.len() || total.is_none() != out.is_empty()
    {
        return Err(bad());
    }
    let r: Response = serde_json::from_str(&reply.view_json)?;
    if r.kind != VIEW_OPEN || r.genesis != genesis || r.query != q || reply.now_daa != r.parent_daa || reply.found != r.hold.is_none()
    {
        return Err(bad());
    }
    if let Some(reason) = r.hold {
        if r.parent_daa != 0 || r.total != 0 || !r.data.is_empty() {
            return Err(bad());
        }
        let kind = match reason {
            Hold::MissingOriginal if q.offset == 0 => io::ErrorKind::NotFound,
            Hold::Unsupported if q.offset == 0 => io::ErrorKind::Unsupported,
            Hold::Mismatch | Hold::OutOfRange => return Err(bad()),
            _ => io::ErrorKind::WouldBlock,
        };
        return Err(io::Error::new(kind, format!("selected Open held ({reason:?})")));
    }
    if r.parent_daa != parent_daa {
        return Err(bad());
    }
    relay::append_bytes(r.data, r.total, total, out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{GetPalwFenceScheduleResponse as Reply, positive_source::tests::h};

    fn query() -> OpenQuery {
        OpenQuery { selected_parent: h(1), generation: 2, import_epoch: 3, assignment: h(4), frame: h(5), offset: 0 }
    }

    #[test]
    fn selected_open_pages_bind_frame_parent_clock_and_both_generations_before_appending() {
        let first = query();
        assert_eq!(OpenQuery::parse(&first.key().unwrap()).unwrap(), first);
        assert!(OpenQuery::parse(&format!("{}0", first.key().unwrap())).is_err());
        assert!(OpenQuery { offset: 1, ..first }.key().is_err());
        assert!(OpenQuery { frame: Hash64::default(), ..first }.key().is_err());
        let size = PAGE + 1;
        let reply = |query, bytes: &[u8]| Reply {
            available: true,
            found: true,
            now_daa: 7,
            view_json: serde_json::to_string(&Response {
                query,
                kind: VIEW_OPEN.into(),
                genesis: h(6),
                parent_daa: 7,
                hold: None,
                total: size,
                data: STANDARD.encode(bytes),
            })
            .unwrap(),
        };
        let mut out = Vec::new();
        assert_eq!(append(&reply(first, &vec![8; PAGE]), h(6), 7, first, None, &mut out).unwrap(), size);
        let q = OpenQuery { offset: PAGE, ..first };
        let last = reply(q, &[9]);
        for changed in [
            first,
            OpenQuery { selected_parent: h(8), ..q },
            OpenQuery { generation: 9, ..q },
            OpenQuery { import_epoch: 8, ..q },
            OpenQuery { frame: h(2), ..q },
            OpenQuery { assignment: h(3), ..q },
        ] {
            assert!(append(&last, h(6), 7, changed, Some(size), &mut out).is_err());
        }
        assert!(append(&last, h(6), 8, q, Some(size), &mut out).is_err());
        assert!(append(&last, h(6), 7, q, Some(size + 1), &mut out).is_err());
        assert!(append(&reply(q, &[9, 9]), h(6), 7, q, Some(size), &mut out).is_err());
        assert_eq!(out.len(), PAGE);
        assert_eq!(append(&last, h(6), 7, q, Some(size), &mut out).unwrap(), size);
        assert_eq!(out[PAGE], 9);
        assert!(append(&last, h(6), 7, q, Some(size), &mut out).is_err());
    }

    #[test]
    fn selected_open_hold_never_returns_bytes_or_restarts_a_partial_read() {
        use io::ErrorKind::*;
        let mut out = Vec::new();
        for (offset, reason, expected) in
            [(0, E::Missing, NotFound), (0, E::StaleView, WouldBlock), (0, E::Binding, InvalidData), (PAGE, E::Missing, WouldBlock)]
        {
            let q = OpenQuery { offset, ..query() };
            out.resize(offset, 2);
            let ((found, now_daa), s) = encode(h(6), q, Err(reason));
            let mut reply = Reply { available: true, found, now_daa, view_json: s.unwrap() };
            let total = (offset != 0).then_some(PAGE + 1);
            assert_eq!(append(&reply, h(6), 7, q, total, &mut out).unwrap_err().kind(), expected);
            let mut r: Response = serde_json::from_str(&reply.view_json).unwrap();
            r.data = STANDARD.encode([9]);
            reply.view_json = serde_json::to_string(&r).unwrap();
            assert_eq!(append(&reply, h(6), 7, q, total, &mut out).unwrap_err().kind(), InvalidData);
            assert_eq!(out.len(), offset);
        }
    }
}
