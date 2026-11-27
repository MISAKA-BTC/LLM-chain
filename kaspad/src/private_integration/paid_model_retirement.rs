//! Two controller-requested BFT carriers for a disposable model on the local paid v9.
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    config::{
        Config,
        drill::{PalwDrillKeyRoleV1, PalwDrillKeyV1, PalwDrillSaltV1},
    },
    palw_mode_v2::PalwConsensusMode,
    palw_tb1::mad2_admission::{retirement, review},
    tx::TransactionOutpoint,
};
use libcrux_ml_dsa::ml_dsa_65;
use misaka_palw_remote::tb1_exposure::mad2_ballot::{AdmissionEnrollment, AdmissionRoster, AdmissionSignature};
use serde::Deserialize;
use std::{error::Error, fs::File, io::Read, path::Path};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    genesis: Hash64,
    parent: Hash64,
    model: Hash64,
    case_id: Hash64,
    fee: TransactionOutpoint,
    fee_cap: u64,
    max_burn_sompi: String,
}
type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn packet(api: &dyn ConsensusApi, cfg: &Config, dir: &Path, req: &Request, close: bool) -> Result<serde_json::Value> {
    let PalwConsensusMode::ConsensusV2(bundle) = &cfg.params.palw_consensus_mode else {
        return Err("missing PALW rules".into());
    };
    if !cfg.params.private_paid_qf1()
        || req.genesis != cfg.params.genesis.hash
        || api.get_sink() != req.parent
        || req.model == bundle.base_class_id
        || req.model.to_string() == kaspa_consensus_core::palw_qf1::private_paid::CLASS
        || req.case_id == Hash64::default()
        || req.fee.index != if close { 19 } else { 18 }
    {
        return Err("retirement request differs from isolated paid profile, model or fee allocation".into());
    }
    let authority = api.palw_mad2_admission_authority(req.parent)?.ok_or("missing selected BFT authority")?;
    let daa = api.get_header(req.parent)?.daa_score;
    let chain = cfg.params.net.to_string();
    let keys = (170..174u8).map(|i| ml_dsa_65::generate_key_pair([i; 32])).collect::<Vec<_>>();
    let public = keys.iter().map(|k| k.verification_key.clone()).collect::<Vec<_>>();
    let roster = AdmissionRoster { chain_id: &chain, genesis: req.genesis, epoch: 1, keys: &public, fault_budget: 1 };
    let enrollment = AdmissionEnrollment { accepting_block: authority.block, authorized_marker: authority.marker, max_roster: 64 };
    if roster.commitment(64)? != authority.marker {
        return Err("different BFT assignment".into());
    }
    let cap = req.max_burn_sompi.parse::<u128>()?;
    let payload = if close {
        let assets = api.palw_bmr1_review_collateral(req.parent, req.case_id)?.ok_or("no active funded retirement review")?;
        let ballot = retirement::Ballot::from_review(req.genesis, &assets).ok_or("invalid review sequence")?;
        let burn = ballot
            .lots
            .registrant_sompi
            .checked_add(ballot.lots.mining_sompi)
            .and_then(|v| v.checked_add(ballot.market.real_cash))
            .ok_or("retirement burn overflow")?;
        if ballot.parent != req.parent || ballot.case_id != req.case_id || ballot.model != req.model || burn > cap {
            return Err("retirement cut or authorized burn cap differs".into());
        }
        let mut sigs = Vec::new();
        for (slot, key) in keys[..3].iter().enumerate() {
            let mut random = [0u8; 32];
            File::open("/dev/urandom")?.read_exact(&mut random)?;
            sigs.push(roster.sign_model_retirement(api, &enrollment, &ballot, dir, slot as u32, key, random)?);
        }
        let rows = sigs.iter().enumerate().map(|(i, signature)| AdmissionSignature { slot: i as u32, signature }).collect::<Vec<_>>();
        roster.model_retirement_payload(api, &enrollment, req.case_id, &rows)?
    } else {
        let facts = api.palw_producer_facts_v2(req.model, None).ok_or("missing disposable model")?;
        if facts.class_id != req.model || facts.chain_point != req.parent {
            return Err("model parent changed".into());
        }
        let terms = review::Terms {
            action: review::Action::Open,
            parent: req.parent,
            model: req.model,
            artifact: facts.artifact_root,
            case_id: req.case_id,
            predecessor: None,
            sequence: 1,
            deadline: daa.checked_add(40).ok_or("review deadline overflow")?,
        };
        let mut sigs = Vec::new();
        for (slot, key) in keys[..3].iter().enumerate() {
            let mut random = [0; 32];
            File::open("/dev/urandom")?.read_exact(&mut random)?;
            sigs.push(roster.sign_model_review(api, &enrollment, &terms, dir, slot as u32, key, random)?);
        }
        let rows = sigs.iter().enumerate().map(|(i, signature)| AdmissionSignature { slot: i as u32, signature }).collect::<Vec<_>>();
        roster.retirement_review_payload(api, &enrollment, &terms, &rows)?
    };
    let salt = PalwDrillSaltV1::from_bytes([31; 32]).unwrap();
    let key = PalwDrillKeyV1::derive(&salt, PalwDrillKeyRoleV1::Bond, 4);
    let fee = api.get_virtual_utxo_entry(req.fee).ok_or("missing assigned split fee")?;
    let tx = kaspa_pq_validator_core::palw_carrier::fund_holder_carrier(cfg, &key.keypair(), req.fee, &fee, payload, req.fee_cap)?;
    if api.get_sink() != req.parent {
        return Err("tip changed during signing".into());
    }
    Ok(serde_json::json!({"model":req.model,"genesis":req.genesis,"parent":req.parent,"caseId":req.case_id,"id":tx.id(),
        "transaction":kaspa_rpc_core::RpcTransaction::from(&tx)}))
}

/// Invoked only by the isolated clock profile's designated local floor producer.
pub(crate) fn serve(api: &dyn ConsensusApi, cfg: &Config) -> Result<()> {
    let Some(dir) = std::env::var_os("MISAKA_PRIVATE_MOE3_LAUNCH_DIR").map(std::path::PathBuf::from) else { return Ok(()) };
    for (name, close) in [("open", false), ("close", true)] {
        let out = dir.join(format!("retirement-{name}-packet.json"));
        if out.exists() {
            continue;
        }
        let request = match File::open(dir.join(format!("retirement-{name}-request.json"))) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        let result = (|| -> Result<_> {
            let mut bytes = Vec::new();
            request.take(4097).read_to_end(&mut bytes)?;
            if bytes.len() > 4096 {
                return Err("oversize retirement request".into());
            }
            packet(api, cfg, &dir, &serde_json::from_slice(&bytes)?, close)
        })()
        .unwrap_or_else(|e| serde_json::json!({"error":e.to_string()}));
        let tmp = tempfile::NamedTempFile::new_in(&dir)?;
        serde_json::to_writer(tmp.as_file(), &result)?;
        tmp.as_file().sync_all()?;
        tmp.persist_noclobber(out)?;
    }
    Ok(())
}
