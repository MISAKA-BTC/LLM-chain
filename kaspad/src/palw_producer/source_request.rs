//! Operator-selected subsidy source for one job at one selected parent.
use kaspa_consensus_core::{
    Hash64,
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_state_v2::moe3_award::{SourceContract, source_template_reference},
};
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

pub(super) type Source = (Moe2AwardReference, SourceContract);

pub(super) fn require_matching(requested: Option<Source>, selected: Option<Source>) -> Result<(), String> {
    if requested.is_some() && requested != selected {
        return Err("MOE3 source request changed after producer readiness check".into());
    }
    Ok(())
}

pub(super) fn draw_phase(class_won: bool, network: Option<bool>) -> &'static str {
    match (class_won, network) {
        (false, _) => "class_lost",
        (true, None) => "network_check_error",
        (true, Some(false)) => "network_lost",
        (true, Some(true)) => "draw_won",
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    parent: Hash64,
    extra_data: String,
}

fn decode(genesis: Hash64, parent: Hash64, bytes: &[u8]) -> io::Result<Option<Source>> {
    let request: Request = serde_json::from_slice(bytes)?;
    if request.parent != parent {
        return Ok(None);
    }
    let data = request.extra_data.as_bytes();
    let job = source_template_reference(genesis, data).map_err(io::Error::other)?;
    let contract = SourceContract::from_request(data).ok_or_else(|| io::Error::other("unknown MOE3 source contract"))?;
    Ok(Some((job, contract)))
}

pub(super) fn read(path: &Path, genesis: Hash64, parent: Hash64) -> io::Result<Option<Source>> {
    let mut bytes = Vec::new();
    let file = if path.is_dir() { File::open(path.join(format!("{parent}.json")))? } else { File::open(path)? };
    file.take(4097).read_to_end(&mut bytes)?;
    if bytes.len() > 4096 {
        return Err(io::Error::other("oversize MOE3 source request"));
    }
    decode(genesis, parent, &bytes)
}

#[cfg(test)]
mod source_contract_tests {
    use super::*;
    use kaspa_consensus_core::palw_state_v2::moe3_award::source_template_request_at;

    #[test]
    fn a_source_cannot_turn_into_new_work_after_debt_clearance() {
        let id = Hash64::from_u64_word;
        let job = Moe2AwardReference { claim: id(1), attempt: [2; 32], close: id(3), slot: 4, reservation: id(5) };
        let source = Some((job, SourceContract::Expiry));
        assert!(require_matching(source, source).is_ok());
        assert!(require_matching(source, None).is_err());
        assert!(require_matching(source, Some((job, SourceContract::Legacy))).is_err());
        assert!(require_matching(source, Some((Moe2AwardReference { claim: id(6), ..job }, SourceContract::Expiry))).is_err());
        let replacement = Moe2AwardReference { reservation: id(6), ..job };
        assert!(require_matching(source, Some((replacement, SourceContract::Expiry))).is_err());
        assert!(require_matching(None, None).is_ok());
    }

    #[test]
    fn a_network_check_error_is_not_a_losing_ticket() {
        assert_eq!(draw_phase(false, None), "class_lost");
        assert_eq!(draw_phase(true, None), "network_check_error");
        assert_eq!(draw_phase(true, Some(false)), "network_lost");
        assert_eq!(draw_phase(true, Some(true)), "draw_won");
    }

    #[test]
    fn local_source_preserves_the_requested_contract_and_parent() {
        let id = Hash64::from_u64_word;
        let job = Moe2AwardReference { claim: id(1), attempt: [2; 32], close: id(3), slot: 4, reservation: id(5) };
        for v2 in [false, true] {
            let extra = String::from_utf8(source_template_request_at(id(6), job, v2)).unwrap();
            let wire = serde_json::to_vec(&serde_json::json!({"parent":id(7),"extraData":extra})).unwrap();
            assert_eq!(
                decode(id(6), id(7), &wire).unwrap(),
                Some((job, if v2 { SourceContract::Expiry } else { SourceContract::Legacy }))
            );
            assert!(decode(id(6), id(8), &wire).unwrap().is_none());
        }
    }
}
