//! Two controller-requested BFT carriers for a disposable model on the local paid v9.
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    config::{
        Config,
        drill::{PalwDrillKeyRoleV1, PalwDrillKeyV1, PalwDrillSaltV1, palw_t12_drill_fee_float_outpoint_v1},
    },
    palw_mode_v2::PalwConsensusMode,
    palw_tb1::mad2_admission::{retirement, review},
    tx::{Transaction, TransactionOutpoint, TransactionOutput},
};
use libcrux_ml_dsa::ml_dsa_87;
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

#[derive(Deserialize)]
struct FeeSplit {
    id: Hash64,
    transaction: kaspa_rpc_core::RpcTransaction,
}

/// The archived v9 split spent seat 4's genesis float. Output 19 belongs to
/// verifier seat 4; after opening, only the selected opening's change is usable.
fn open_funding(dir: &Path, salt: &PalwDrillSaltV1) -> Result<(TransactionOutpoint, TransactionOutput)> {
    let mut bytes = Vec::new();
    File::open(dir.join("retirement-fee-split.json"))?.take(65_537).read_to_end(&mut bytes)?;
    if bytes.len() > 65_536 {
        return Err("oversize retirement fee split".into());
    }
    let split: FeeSplit = serde_json::from_slice(&bytes)?;
    let tx: Transaction = split.transaction.try_into()?;
    if tx.id() != split.id || tx.inputs.len() != 1 || tx.inputs[0].previous_outpoint != palw_t12_drill_fee_float_outpoint_v1(salt, 4) {
        return Err("retirement does not use the retained seat 4 fee split".into());
    }
    Ok((TransactionOutpoint::new(split.id, 18), tx.outputs.get(18).ok_or("missing retirement opening fee")?.clone()))
}

fn open_change(
    txs: &[Transaction],
    opening: review::Record,
    split_fee: TransactionOutpoint,
    split_output: &TransactionOutput,
    cap: u64,
) -> Result<(TransactionOutpoint, TransactionOutput)> {
    use borsh::BorshDeserialize;
    use kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE;
    let mut rows = txs.iter().filter(|tx| tx.inputs.iter().any(|input| input.previous_outpoint == split_fee));
    let tx = rows.next().ok_or("selected retirement opening carrier missing")?;
    if rows.next().is_some() || tx.inputs.len() != 1 || tx.outputs.len() != 1 || tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
        return Err("selected retirement opening has conflicting funding or unexpected carrier shape".into());
    }
    let mut body = tx.payload.strip_prefix(review::TAG).ok_or("assigned funding did not open a retirement case")?;
    let terms = <review::Terms as BorshDeserialize>::deserialize(&mut body)?;
    if terms != opening.terms || terms.action != review::Action::Open {
        return Err("selected retirement opening differs from its case or assigned funding".into());
    }
    let change = &tx.outputs[0];
    let fee = split_output.value.checked_sub(change.value).ok_or("opening change exceeds funding")?;
    if change.script_public_key != split_output.script_public_key || change.value == 0 || fee == 0 || fee > cap {
        return Err("selected retirement opening changed its payer or authorized fee".into());
    }
    Ok((TransactionOutpoint::new(tx.id(), 0), change.clone()))
}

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
    {
        return Err("retirement request differs from isolated paid profile, model or fee allocation".into());
    }
    let authority = api.palw_mad2_admission_authority(req.parent)?.ok_or("missing selected BFT authority")?;
    let daa = api.get_header(req.parent)?.daa_score;
    let chain = cfg.params.net.to_string();
    let keys = (170..174u8).map(|i| ml_dsa_87::generate_key_pair([i; 32])).collect::<Vec<_>>();
    let public = keys.iter().map(|k| k.verification_key.clone()).collect::<Vec<_>>();
    let roster = AdmissionRoster { chain_id: &chain, genesis: req.genesis, epoch: 1, keys: &public, fault_budget: 1 };
    let enrollment = AdmissionEnrollment { accepting_block: authority.block, authorized_marker: authority.marker, max_roster: 64 };
    if roster.commitment(64)? != authority.marker {
        return Err("different BFT assignment".into());
    }
    let cap = req.max_burn_sompi.parse::<u128>()?;
    let salt = PalwDrillSaltV1::from_bytes([31; 32]).unwrap();
    let key = PalwDrillKeyV1::derive(&salt, PalwDrillKeyRoleV1::Bond, 4);
    let (split_fee, split_output) = open_funding(dir, &salt)?;
    let review = if close {
        Some(api.palw_bmr1_review_collateral(req.parent, req.case_id)?.ok_or("no active funded retirement review")?)
    } else {
        None
    };
    let (assigned, output) = if let Some(assets) = &review {
        let opening = assets.opening.review;
        if opening.terms.case_id != req.case_id || opening.terms.model != req.model || !api.is_chain_block(opening.block)? {
            return Err("retirement opening is outside the selected case or model".into());
        }
        open_change(&api.get_block(opening.block)?.transactions, opening, split_fee, &split_output, req.fee_cap)?
    } else {
        (split_fee, split_output)
    };
    if req.fee != assigned {
        return Err("retirement fee is not the assigned opening input or its selected change".into());
    }
    let fee = api.get_virtual_utxo_entry(assigned).ok_or("assigned retirement funding already spent")?;
    if fee.is_coinbase
        || fee.amount != output.value
        || fee.script_public_key != output.script_public_key
        || fee.script_public_key != kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&key.payload)
    {
        return Err("retirement UTXO differs from its original payer or selected output".into());
    }
    let payload = if let Some(assets) = review {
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

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        tx::{ScriptPublicKey, TransactionInput},
    };

    #[test]
    fn selected_open_change_is_identified_by_the_authorized_input() {
        let hash = |n| Hash64::from_bytes([n; 64]);
        let opening = review::Record {
            block: hash(9),
            terms: review::Terms {
                action: review::Action::Open,
                case_id: hash(1),
                model: hash(2),
                artifact: hash(3),
                parent: hash(4),
                predecessor: None,
                sequence: 1,
                deadline: 50,
            },
        };
        let funding = TransactionOutpoint::new(hash(5), 18);
        let original = TransactionOutput::new(1000, ScriptPublicKey::from_vec(0, vec![0x51]));
        let create = |fee, terms| {
            let mut payload = review::TAG.to_vec();
            payload.extend(borsh::to_vec(&terms).unwrap());
            Transaction::new(
                0,
                vec![TransactionInput::new(fee, vec![], 0, 0)],
                vec![TransactionOutput::new(990, original.script_public_key.clone())],
                0,
                SUBNETWORK_ID_PALW_LIFECYCLE.clone(),
                0,
                payload,
            )
        };
        let target = create(funding, opening.terms);
        let other = create(TransactionOutpoint::new(hash(6), 0), review::Terms { case_id: hash(7), ..opening.terms });
        let (change, output) = open_change(&[other.clone(), target.clone()], opening, funding, &original, 10).unwrap();
        assert_eq!(change, TransactionOutpoint::new(target.id(), 0));
        assert_eq!(output, target.outputs[0]);
        assert!(open_change(&[target.clone(), target], opening, funding, &original, 10).is_err());
        assert!(open_change(&[other], opening, funding, &original, 10).is_err());
        let wrong_case = create(funding, review::Terms { case_id: hash(7), ..opening.terms });
        assert!(open_change(&[wrong_case], opening, funding, &original, 10).is_err());
    }
}
