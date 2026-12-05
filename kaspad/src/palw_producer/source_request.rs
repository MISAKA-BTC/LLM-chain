//! Operator-selected subsidy source for one job at one selected parent.
use kaspa_consensus_core::{
    Hash64, palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_state_v2::moe3_award::{SourceContract, source_template_reference},
};
use std::{fs::File, io::{self, Read}, path::Path};

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request { parent: Hash64, extra_data: String }

fn decode(genesis: Hash64, parent: Hash64, bytes: &[u8]) -> io::Result<Option<(Moe2AwardReference, SourceContract)>> {
    let request: Request = serde_json::from_slice(bytes)?;
    if request.parent != parent { return Ok(None); }
    let data = request.extra_data.as_bytes();
    let job = source_template_reference(genesis, data).map_err(io::Error::other)?;
    let contract = SourceContract::from_request(data).ok_or_else(|| io::Error::other("unknown MOE3 source contract"))?;
    Ok(Some((job, contract)))
}

pub(super) fn read(path: &Path, genesis: Hash64, parent: Hash64) -> io::Result<Option<(Moe2AwardReference, SourceContract)>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(4097).read_to_end(&mut bytes)?;
    if bytes.len() > 4096 { return Err(io::Error::other("oversize MOE3 source request")); }
    decode(genesis, parent, &bytes)
}

#[cfg(test)]
mod source_contract_tests {
    use super::*;
    use kaspa_consensus_core::palw_state_v2::moe3_award::source_template_request_at;

    #[test]
    fn local_source_preserves_the_requested_contract_and_parent() {
        let id = Hash64::from_u64_word;
        let job = Moe2AwardReference { claim: id(1), attempt: [2; 32], close: id(3), slot: 4, reservation: id(5) };
        for v2 in [false, true] {
            let extra = String::from_utf8(source_template_request_at(id(6), job, v2)).unwrap();
            let wire = serde_json::to_vec(&serde_json::json!({"parent":id(7),"extraData":extra})).unwrap();
            assert_eq!(decode(id(6), id(7), &wire).unwrap(), Some((job, if v2 { SourceContract::Expiry } else { SourceContract::Legacy })));
            assert!(decode(id(6), id(8), &wire).unwrap().is_none());
        }
    }
}
