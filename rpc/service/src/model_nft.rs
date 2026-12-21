//! Optional display data. Only the current selected model and committee can authenticate a local bundle.
//! An unavailable icon has no effect on model admission, mining or settlement.
use crate::resident_observation::{check_point, import_epoch};
use base64::{Engine, engine::general_purpose::STANDARD};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    palw_tb1::mad2_admission::metadata::{Bundle, MAX_BUNDLE_BYTES},
};
use serde_json::json;
use std::{io, path::PathBuf};

mod files;
pub(crate) const VIEW: &str = "model-nft-metadata";
pub(crate) const SCOPE: &str = "model-nft-scope";

pub(crate) enum Query {
    Display(Hash64),
    Proposal(Hash64, Hash64),
}

pub(crate) fn parse(view: &str, key: &str) -> io::Result<Query> {
    let bad = || io::Error::new(io::ErrorKind::InvalidInput, "expected a full lowercase model ID and, for scope, :anchor");
    let id = |text: &str| -> io::Result<Hash64> {
        if !files::identifier(text) {
            return Err(bad());
        }
        text.parse().map_err(|_| bad())
    };
    match view {
        VIEW => Ok(Query::Display(id(key)?)),
        SCOPE => {
            let (model, anchor) = key.split_once(':').ok_or_else(bad)?;
            Ok(Query::Proposal(id(model)?, id(anchor)?))
        }
        _ => Err(bad()),
    }
}

fn display(api: &dyn ConsensusApi, tip: Hash64, model: Hash64) -> io::Result<Option<String>> {
    let Some(dir) = std::env::var_os("MISAKA_MODEL_NFT_DIR") else { return Ok(None) };
    let Some(raw) = files::bundle(&PathBuf::from(dir), &model.to_string(), MAX_BUNDLE_BYTES)? else { return Ok(None) };
    let bundle = Bundle::decode(&raw)?;
    let quorum = api.palw_verify_model_metadata(tip, model, &bundle)?;
    let d = &bundle.draft;
    let (png, digest) = d.display_image()?;
    Ok(Some(
        json!({
            "version":1, "verified":true, "modelId":model.to_string(), "selectedTip":tip.to_string(),
            "name":d.name, "symbol":d.symbol, "description":d.description, "revision":d.revision.to_string(),
            "validFromDaa":d.valid_from_daa.to_string(), "expiresAtDaa":d.valid_until_daa_exclusive.to_string(),
            "imageMime":"image/png", "imageBase64":STANDARD.encode(png),
            "imageSha3_512":digest.to_string(), "quorumDigest":quorum.to_string()
        })
        .to_string(),
    ))
}

pub(crate) fn read(api: &dyn ConsensusApi, query: Query) -> io::Result<(u64, Option<String>)> {
    let epoch = import_epoch(api)?;
    let sink = || api.get_checked_sink_v1().map_err(|_| io::Error::other("no selected tip"));
    let tip = sink()?;
    let daa = api.get_header(tip).map_err(|_| io::Error::other("no selected header"))?.daa_score;
    let row = match query {
        Query::Display(model) => display(api, tip, model)?,
        Query::Proposal(model, anchor) => api
            .palw_model_metadata_scope(tip, model, anchor)?
            .map(|scope| json!({"selectedTip":tip.to_string(),"scope":scope}).to_string()),
    };
    check_point(tip, sink()?, epoch, import_epoch(api)?)?;
    Ok((daa, row))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_and_display_are_separate_readers() {
        let id = "ab".repeat(64);
        let pair = format!("{id}:{id}");
        assert!(parse(VIEW, &id).is_ok());
        assert!(parse(SCOPE, &pair).is_ok());
        assert!(parse(SCOPE, &id).is_err());
        assert!(parse(VIEW, &pair).is_err());
        assert!(parse(SCOPE, &format!("{pair}:x")).is_err());
        assert!(parse("model", &id).is_err());
    }
}
