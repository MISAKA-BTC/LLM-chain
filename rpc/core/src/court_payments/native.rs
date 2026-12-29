//! Combined operator observation. Older material-only replies remain a
//! different view. A missing ordinary history is never a zero payment.
use super::*;
use kaspa_consensus_core::{
    api::CourtNativeFeesV3,
    palw_gc2::court_v3::{
        MaterialFees,
        accepted::{OrdinaryBasis, OrdinaryFees},
    },
};

pub const NATIVE_VIEW: &str = "gc2-court-native-fees-v3";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Summary {
    basis: Hash64,
    count: String,
    total: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NativeWire {
    kind: String,
    genesis: Hash64,
    query: Query,
    committed_root: Hash64,
    parent_daa: String,
    generation: String,
    import_epoch: String,
    basis: Hash64,
    counts: [String; 3],
    amounts: [String; 3],
    total: String,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    material: Option<Summary>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeObservation {
    pub generation: u64,
    pub epoch: u64,
    pub parent_daa: u64,
    pub ordinary: OrdinaryFees,
    pub material: Option<MaterialFees>,
}

impl NativeObservation {
    pub fn encode(
        genesis: Hash64,
        query: Query,
        generation: u64,
        epoch: u64,
        fees: CourtNativeFeesV3,
    ) -> io::Result<GetPalwFenceScheduleResponse> {
        let w = NativeWire {
            kind: NATIVE_VIEW.into(),
            genesis,
            query,
            committed_root: fees.committed_root,
            parent_daa: fees.parent_daa.to_string(),
            generation: generation.to_string(),
            import_epoch: epoch.to_string(),
            basis: fees.ordinary.basis.id,
            counts: fees.ordinary.basis.counts.map(|x| x.to_string()),
            amounts: fees.ordinary.amounts.map(|x| x.to_string()),
            total: fees.ordinary.total()?.to_string(),
            material: fees.material.map(|m| Summary { basis: m.basis, count: m.count.to_string(), total: m.total.to_string() }),
        };
        let reply = GetPalwFenceScheduleResponse {
            available: true,
            found: true,
            now_daa: fees.parent_daa,
            view_json: serde_json::to_string(&w).map_err(|_| bad())?,
        };
        Self::decode(&reply, genesis, query, fees.committed_root)?;
        Ok(reply)
    }

    pub fn decode(reply: &GetPalwFenceScheduleResponse, genesis: Hash64, query: Query, root: Hash64) -> io::Result<Self> {
        query.key()?;
        if !reply.available || !reply.found || reply.view_json.len() > MAX_BYTES {
            return Err(bad());
        }
        let w: NativeWire = serde_json::from_str(&reply.view_json).map_err(|_| bad())?;
        let parent_daa = decimal(&w.parent_daa)?;
        let [a, b, c] = w.counts;
        let [x, y, z] = w.amounts;
        let ordinary = OrdinaryFees {
            basis: OrdinaryBasis { id: w.basis, counts: [decimal(&a)?, decimal(&b)?, decimal(&c)?] },
            amounts: [decimal(&x)?, decimal(&y)?, decimal(&z)?],
        };
        if w.kind != NATIVE_VIEW
            || w.genesis != genesis
            || w.query != query
            || w.committed_root != root
            || [genesis, root].contains(&Hash64::default())
            || parent_daa != reply.now_daa
            || ordinary.total()? != decimal::<u128>(&w.total)?
        {
            return Err(bad());
        }
        let material = w
            .material
            .map(|s| {
                let fees = MaterialFees { basis: s.basis, count: decimal(&s.count)?, total: decimal(&s.total)? };
                if fees.basis == Hash64::default() || fees.count == 0 || fees.total < fees.count {
                    return Err(bad());
                }
                Ok(fees)
            })
            .transpose()?;
        Ok(Self { parent_daa, generation: decimal(&w.generation)?, epoch: decimal(&w.import_epoch)?, ordinary, material })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_fee_view_requires_exact_integer_columns_and_separates_material_payments() {
        let h = Hash64::from_u64_word;
        let q = Query { tip: h(1), parent: h(2), claim: h(3) };
        let ordinary = OrdinaryFees { basis: OrdinaryBasis { id: h(4), counts: [2, 1, 3] }, amounts: [1u128 << 64, 7, 3] };
        for material in [None, Some(MaterialFees { basis: h(7), count: 8, total: 9 })] {
            let fees = CourtNativeFeesV3 { committed_root: h(6), parent_daa: 20, ordinary, material };
            let mut reply = NativeObservation::encode(h(5), q, 13, 15, fees).unwrap();
            let view = NativeObservation::decode(&reply, h(5), q, h(6)).unwrap();
            assert_eq!((view.ordinary, view.material, view.generation, view.epoch), (ordinary, material, 13, 15));
            assert!(NativeObservation::decode(&reply, h(5), Query { claim: h(9), ..q }, h(6)).is_err());
            let raw: serde_json::Value = serde_json::from_str(&reply.view_json).unwrap();
            for (path, value) in [
                ("/amounts/0", "1"),
                ("/counts/2", "4"),
                ("/counts/0", "1"),
                ("/counts/1", "01"),
                ("/generation", "-2"),
                ("/parentDaa", "21"),
                ("/kind", MATERIAL_VIEW),
                ("/total", "0"),
            ] {
                let mut changed = raw.clone();
                *changed.pointer_mut(path).unwrap() = serde_json::json!(value);
                reply.view_json = changed.to_string();
                assert!(NativeObservation::decode(&reply, h(5), q, h(6)).is_err());
            }
            let mut absent = raw;
            absent.as_object_mut().unwrap().remove("material");
            reply.view_json = absent.to_string();
            assert!(NativeObservation::decode(&reply, h(5), q, h(6)).is_err());
        }
    }
}
