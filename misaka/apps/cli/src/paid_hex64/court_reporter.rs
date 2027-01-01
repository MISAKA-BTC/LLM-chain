//! Local request file for mining paid-hex64. Only an explicitly supplied,
//! verified bond signature can produce a commit object. Fee signing and
//! transmission remain in palw submit-object, with its separate authorization.
use super::*;
use kaspa_consensus_core::{
    palw_minimal_review_v1::court::WORK_FAULT_TAG,
    palw_state_v2::{PALW_REPORTER_COMMIT_MLDSA87_CONTEXT, PalwConsensusObjectV2},
};
use kaspa_rpc_core::api::rpc::RpcApi;
use misaka_palw_sdk::paid_court::reporter::{self, Disclosure};
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    court_reporter: Action,
}

#[derive(Deserialize)]
#[serde(tag = "stage", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Review {
        claim: Hash64,
        offence: Hash64,
        #[serde(default)]
        prior_queued_sompi: u64,
    },
    Commit {
        claim: Hash64,
        reporter: TransactionOutpoint,
        disclosure: PathBuf,
        gc2_first: Option<Gc2First>,
        salt_file: PathBuf,
        signed: Option<Signed>,
    },
    Reveal {
        claim: Hash64,
        offence: Hash64,
        reporter: TransactionOutpoint,
        salt_file: PathBuf,
        output_object: PathBuf,
    },
}

// Same proposed coins and witness as the GC2 first-part issuer. In this
// explicit mode disclosure is the signed First payload, not a direct packet.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Gc2First {
    reservation: Hash64,
    witness: PathBuf,
    deposit: FilingCoin,
    ordinary: FilingCoin,
    fee: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FilingCoin {
    point: TransactionOutpoint,
    entry: UtxoEntry,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Signed {
    offence: Hash64,
    signature: PathBuf,
    output_object: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Opening {
    reporter_salt: [u8; 32],
}

fn opening(path: &Path) -> Result<[u8; 32], Box<dyn std::error::Error>> {
    // Refuse raw 32-byte key files. Only the dedicated opening is disclosed.
    let input: Opening = serde_json::from_slice(&read(path, 1024)?).map_err(|_| "expected a dedicated reporter_salt file")?;
    Ok(input.reporter_salt)
}

fn write_object(path: &Path, object: &PalwConsensusObjectV2) -> Result<(), Box<dyn std::error::Error>> {
    kaspa_consensus_core::palw_lifecycle_objects_v2::palw_lifecycle_object_may_ride_v2(object)
        .map_err(|e| format!("reporter object is not eligible for carriage: {e}"))?;
    let data = borsh::to_vec(object)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(&data)?;
    file.sync_all()?;
    Ok(())
}

async fn source(
    client: &kaspa_wrpc_client::KaspaRpcClient,
    state: &PalwChainStateV2,
    hash: Hash64,
) -> Result<kaspa_consensus_core::block::Block, Box<dyn std::error::Error>> {
    if let Some(body) = state.qf1_retained_source_body(hash)? {
        return Ok(body);
    }
    fetch_authenticated_body(client, hash).await
}

pub(super) async fn prepare(
    client: &kaspa_wrpc_client::KaspaRpcClient,
    params: &Params,
    state: &PalwChainStateV2,
    tip: Hash64,
    bytes: &[u8],
) -> Result<Value, Box<dyn std::error::Error>> {
    let input: Input = serde_json::from_slice(bytes)?;
    let point = state.last_point().ok_or("missing selected Court state")?;
    let dag = client.get_block_dag_info().await?;
    check_candidate_sink(tip, dag.sink)?;
    let daa = dag.virtual_daa_score;
    let mut write = None;
    let result = match input.court_reporter {
        Action::Review { claim, offence, prior_queued_sompi } => reporter::distribution(state, claim, offence, prior_queued_sompi)?,
        Action::Commit { claim, reporter, disclosure, gc2_first, salt_file, signed } => {
            let salt = opening(&salt_file)?;
            let (packet, witness, original, close);
            let proof = if let Some(filing) = &gc2_first {
                use kaspa_consensus_core::palw_gc2::court_v3::accepted::FilingInputs;
                let (context, maximum) = state.gc2_court_input_limits_v3(claim, filing.reservation)?;
                packet = read(&disclosure, context as usize)?;
                witness = read(&filing.witness, maximum as usize)?;
                let inputs = FilingInputs {
                    deposit: Some((filing.deposit.point, &filing.deposit.entry)),
                    ordinary: (filing.ordinary.point, &filing.ordinary.entry),
                    fee: filing.fee,
                };
                Disclosure::Gc2First { reservation: filing.reservation, first: &packet, witness: &witness, inputs }
            } else {
                packet = read(&disclosure, 64 << 20)?;
                if packet.starts_with(WORK_FAULT_TAG) {
                    Disclosure::Minimal(&packet)
                } else {
                    let (block, _) = state.qf1_original_receipt(claim).ok_or("missing selected Original")?;
                    original = source(client, state, block).await?;
                    let reference =
                        Moe2AwardSource::from_transactions(original.transactions.iter()).map_err(|e| e.reason())?.reference;
                    if reference.claim != claim {
                        return Err("Original references another Claim".into());
                    }
                    close = source(client, state, reference.close).await?;
                    Disclosure::Terminal { packet: &packet, original: &original, close: &close }
                }
            };
            let entries = reporter::commitments(params, state, daa, claim, PalwBondKeyV2(reporter), &salt, proof)?;
            if let Some(signed) = signed {
                let entry = entries
                    .iter()
                    .find(|e| e.offence() == signed.offence)
                    .ok_or("no selected responsibility matches this commitment")?;
                let signature = read(&signed.signature, kaspa_consensus_core::mldsa87_primitives::MLDSA87_SIGNATURE_LEN)?;
                write = Some((signed.output_object, entry.with_signature(&salt, &signature)?));
            }
            let targets: Vec<_> = entries
                .iter()
                .map(|e| {
                    json!({"offence":e.offence(),"evidence":e.evidence(),"commitment":e.commitment,
                "committedDaa":e.committed_daa,"mayCommit":e.may_commit,
                "messageHex":e.may_commit.then(||hex(&e.message))})
                })
                .collect();
            json!({"claim":claim,"reporter":reporter,"signatureContextHex":hex(PALW_REPORTER_COMMIT_MLDSA87_CONTEXT),
                "targets":targets,"eligible":entries.iter().any(|e|e.may_commit)})
        }
        Action::Reveal { claim, offence, reporter, salt_file, output_object } => {
            let object = reporter::reveal(params, state, daa, claim, offence, PalwBondKeyV2(reporter), opening(&salt_file)?)?;
            write = Some((output_object, object));
            json!({"claim":claim,"offence":offence,"reporter":reporter,"stage":"reveal"})
        }
    };
    let current = client.get_block_dag_info().await?;
    if (current.sink, current.virtual_daa_score) != (tip, daa) {
        return Err("selected Court view changed during reporter preparation".into());
    }
    let path = if let Some((path, object)) = write {
        write_object(&path, &object)?;
        Some(path)
    } else {
        None
    };
    Ok(json!({"pinnedBlock":tip,"stateParent":point.block,"reviewDaa":daa,"courtReporter":result,"objectFile":path}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_commit_requires_an_explicit_first_and_both_funding_inputs() {
        let h = Hash64::from_u64_word;
        let point = TransactionOutpoint::new(h(1), 0);
        let mut request = json!({"court_reporter":{"stage":"commit","claim":h(2),"reporter":point,
            "disclosure":"first.bin","salt_file":"opening.json"}});
        assert!(matches!(
            serde_json::from_value::<Input>(request.clone()).unwrap().court_reporter,
            Action::Commit { gc2_first: None, .. }
        ));
        let coin = UtxoEntry::new(20, kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&h(3).as_bytes()), 5, false);
        request["court_reporter"]["gc2_first"] = json!({"reservation":h(4),"witness":"witness.bin","fee":1,
            "deposit":{"point":TransactionOutpoint::new(h(5),0),"entry":coin}});
        assert!(serde_json::from_value::<Input>(request.clone()).is_err());
        request["court_reporter"]["gc2_first"]["ordinary"] = json!({"point":TransactionOutpoint::new(h(5),1),"entry":coin});
        assert!(matches!(
            serde_json::from_value::<Input>(request.clone()).unwrap().court_reporter,
            Action::Commit { gc2_first: Some(_), .. }
        ));
        request["court_reporter"]["gc2_first"]["recipient"] = json!(h(6));
        assert!(serde_json::from_value::<Input>(request).is_err());
    }

    #[test]
    fn reporting_does_not_accept_signing_seeds_or_unbound_payout_overrides() {
        assert!(serde_json::from_slice::<Opening>(&[42; 32]).is_err());
        assert!(serde_json::from_value::<Opening>(json!({"reporter_salt":[0]})).is_err());
        let claim = Hash64::from_u64_word(1);
        let mut request = json!({"court_reporter":{"stage":"review","claim":claim,"offence":claim}});
        assert!(serde_json::from_value::<Input>(request.clone()).is_ok());
        request["court_reporter"]["payout"] = json!(claim);
        assert!(serde_json::from_value::<Input>(request).is_err());
    }
}
