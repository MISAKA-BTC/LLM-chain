//! Material debits are independent of a filing, service payout or
//! reporter reward. A request can have several coordinates but one fee.
use super::*;
use kaspa_consensus_core::palw_gc2::court_v3::MaterialFees;

pub const MATERIAL_VIEW: &str = "gc2-court-material-fees-v3";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MaterialWire {
    kind: String,
    genesis: Hash64,
    query: Query,
    committed_root: Hash64,
    parent_daa: String,
    generation: String,
    import_epoch: String,
    basis: Hash64,
    count: String,
    total: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MaterialObservation {
    pub generation: u64,
    pub epoch: u64,
    pub parent_daa: u64,
    pub fees: MaterialFees,
}

impl MaterialObservation {
    pub fn encode(
        genesis: Hash64,
        query: Query,
        generation: u64,
        epoch: u64,
        (committed_root, daa, fees): (Hash64, u64, MaterialFees),
    ) -> io::Result<GetPalwFenceScheduleResponse> {
        let w = MaterialWire {
            kind: MATERIAL_VIEW.into(),
            genesis,
            query,
            committed_root,
            parent_daa: daa.to_string(),
            generation: generation.to_string(),
            import_epoch: epoch.to_string(),
            basis: fees.basis,
            count: fees.count.to_string(),
            total: fees.total.to_string(),
        };
        let reply = GetPalwFenceScheduleResponse {
            available: true,
            found: true,
            now_daa: daa,
            view_json: serde_json::to_string(&w).map_err(|_| bad())?,
        };
        Self::decode(&reply, genesis, query, committed_root)?;
        Ok(reply)
    }
    pub fn decode(reply: &GetPalwFenceScheduleResponse, genesis: Hash64, query: Query, root: Hash64) -> io::Result<Self> {
        query.key()?;
        if !reply.available || !reply.found || reply.view_json.len() > MAX_BYTES {
            return Err(bad());
        }
        let w: MaterialWire = serde_json::from_str(&reply.view_json).map_err(|_| bad())?;
        let fees = MaterialFees { basis: w.basis, count: decimal(&w.count)?, total: decimal(&w.total)? };
        let daa = decimal::<u64>(&w.parent_daa)?;
        if w.kind != MATERIAL_VIEW
            || w.genesis != genesis
            || w.query != query
            || w.committed_root != root
            || [fees.basis, genesis, root].contains(&Hash64::default())
            || fees.count == 0
            || fees.total < fees.count
            || daa != reply.now_daa
        {
            return Err(bad());
        }
        Ok(Self { generation: decimal(&w.generation)?, epoch: decimal(&w.import_epoch)?, parent_daa: daa, fees })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn material_observation_binds_the_entire_query_without_requiring_a_filing() {
        let h = Hash64::from_u64_word;
        let q = Query { tip: h(1), parent: h(2), claim: h(3) };
        let fees = MaterialFees { basis: h(4), count: 33, total: 9007199254740995 };
        let mut r = MaterialObservation::encode(h(5), q, 9, 2, (h(6), 8, fees)).unwrap();
        assert_eq!(
            MaterialObservation::decode(&r, h(5), q, h(6)).unwrap(),
            MaterialObservation { generation: 9, epoch: 2, parent_daa: 8, fees }
        );
        for other in [Query { claim: h(7), ..q }, Query { tip: h(7), ..q }, Query { parent: h(7), ..q }] {
            assert!(MaterialObservation::decode(&r, h(5), other, h(6)).is_err());
        }
        let raw: serde_json::Value = serde_json::from_str(&r.view_json).unwrap();
        for (field, wrong) in
            [("count", "034"), ("total", "32"), ("generation", "-1"), ("parentDaa", "7"), ("kind", VIEW), ("unverified", "1")]
        {
            let mut changed = raw.clone();
            changed[field] = serde_json::json!(wrong);
            r.view_json = changed.to_string();
            assert!(MaterialObservation::decode(&r, h(5), q, h(6)).is_err());
        }
    }
}
