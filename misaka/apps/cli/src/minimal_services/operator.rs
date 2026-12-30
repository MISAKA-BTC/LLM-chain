use super::*;
use kaspa_consensus_core::palw_minimal_review_v1::operator::{self,MinimalOperatorRegistrationV1};

#[derive(clap::Args, Debug)]
pub(crate) struct OperatorArgs {
    #[arg(long)] pub pinned_block:Hash64,
    /// Canonical unsigned MinimalOperatorRegistrationV1 Borsh.
    #[arg(long)] pub registration:PathBuf,
    #[arg(long)] pub operator_key_file:PathBuf,
    #[arg(long)] pub bond_key_file:PathBuf,
    #[arg(long)] pub payer_key_file:PathBuf,
    #[arg(long,value_name="TXID:INDEX")] pub fee_input:String,
    #[arg(long)] pub max_fee:u64,
    /// New transaction Borsh file; an existing file is never overwritten.
    #[arg(long)] pub out:PathBuf,
    #[arg(long)] pub submit:bool,
    #[arg(long)] pub json:bool,
}
async fn preflight(node:&NodeView,tip:Hash64,bytes:&[u8],body:&MinimalOperatorRegistrationV1)
    ->Result<(Value,[u8;2592]),CliError>{
    let (found,d)=document_on(node,"minimal-operator-preflight-v2",
        format!("{tip}/{}",faster_hex::hex_string(bytes)),tip,2).await?;
    let bond_key:[u8;2592]=hex(&d["bondKeyHex"],2592)?.try_into().map_err(|_|fail("native Bond public key extent differs"))?;
    if !found||hex(&d["canonicalBodyHex"],operator::MAX_PAYLOAD_BYTES)?!=bytes
        ||d["registration"]!=body.id().to_string()||d["operator"]!=body.operator_id.to_string()
        ||d["profile"]!=body.profile.to_string()||d["reviewPolicy"]!=body.review_policy.to_string()
        ||d["bond"]!=format!("{}:{}",body.bond.0.transaction_id,body.bond.0.index)
        ||d["generation"].as_u64()!=Some(body.generation)||d["previous"]!=body.previous.to_string()
        ||d["workerKeyHex"]!=faster_hex::hex_string(&body.worker_key)
        ||d["signed"]!=false||d["admissionProven"]!=false||d["fundsReserved"]!=false{
        return Err(fail("native enrollment preflight changes the requested contract or claims admission"))
    }
    Ok((d,bond_key))
}
// Only the pinned direct Devnet enrollment can reference the raw
// Genesis operator and owner files. Other callers retain KeySource.
fn enrollment_key(path: &Path, direct: bool) -> Result<ValidatorKey, CliError> {
    if direct {
        misaka_palw_remote::tb1_exposure::common_keys::read_operator_seed(path)
            .map(ValidatorKey::from_seed)
            .map_err(fail)
    } else {
        key(path)
    }
}

#[cfg(all(test, unix))]
#[test]
fn enrollment_key_reads_the_original_private_seed_and_hex() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("owner.seed");
    let seed = [0x91u8; 32];
    let mut file = create_output(&path).unwrap();
    file.write_all(&seed).unwrap();
    drop(file);
    let expected = ValidatorKey::from_seed(seed);
    assert_eq!(enrollment_key(&path, true).unwrap().public_key(), expected.public_key());
    assert!(enrollment_key(&path, false).is_err());
    std::fs::write(&path, faster_hex::hex_string(&seed)).unwrap();
    assert_eq!(enrollment_key(&path, true).unwrap().public_key(), expected.public_key());
    std::fs::write(&path, [0x91u8; 33]).unwrap();
    assert!(enrollment_key(&path, true).is_err());
}

pub(crate) async fn run(ctx:&Ctx,a:OperatorArgs)->CliResult{
    let bytes=crate::natural_target::read_bounded(&a.registration,operator::MAX_PAYLOAD_BYTES)?;
    let body:MinimalOperatorRegistrationV1=decode(&bytes)?;
    body.validate().map_err(fail)?;
    if body.source_parent!=a.pinned_block{return Err(fail("enrollment source differs from pinned parent"))}
    let nv=crate::wallet::connect(ctx).await?;
    let session=nv.client.read_session();
    let (observation,bond_public)=preflight(&nv,a.pinned_block,&bytes,&body).await?;
    #[cfg(unix)]
    let destination = crate::paid_submission::manual_job::Destination::capture(
        &nv,&session,"operator-enrollment-v2",body.id(),a.pinned_block,None,
    ).await?;
    #[cfg(not(unix))]
    let mut output=create_output(&a.out)?;
    let direct = nv.params.is_paid_devnet() && nv.params.palw_tb1_direct.as_deref().is_some_and(|c|
        c.version == kaspa_consensus_core::palw_tb1::direct::AUTHENTICATED);
    let operator_key=enrollment_key(&a.operator_key_file,direct)?;
    let bond_key=enrollment_key(&a.bond_key_file,direct)?;
    let payer=enrollment_key(&a.payer_key_file,direct)?;
    if operator_key.public_key()!=body.operator_pubkey||bond_key.public_key()!=bond_public{
        return Err(fail("explicit operator or Bond key does not match native ownership"))
    }
    let (point,entry)=funding(&nv,&payer,&a.fee_input,&[body.bond.0]).await?;
    let unsigned_payload=body.encode(&[0;4627],&[0;4627]).map_err(fail)?;
    let fee=price(&nv,point,&entry,&unsigned_payload,a.max_fee)?;
    let fresh=preflight(&nv,a.pinned_block,&bytes,&body).await?;
    if fresh.0!=observation||fresh.1!=bond_public{return Err(fail("enrollment parent or ownership moved before signing"))}
    crate::wallet::ordinary_locks::lifecycle(&nv, [point]).await?;
    let message=body.message().map_err(fail)?;
    let sign = || {
        let _writer = nv.writer()?;
        let operator_sig=operator_key.sign_with_context(&message,operator::OPERATOR_DOMAIN);
        let bond_sig=bond_key.sign_with_context(&message,operator::BOND_DOMAIN);
        payer.build_minimal_operator_registration_tx(&body,&operator_sig,&bond_sig,&bond_public,point,&entry,fee).map_err(fail)
    };
    #[cfg(unix)]
    let (tx, handoff) = {
        use crate::paid_submission::{manual_job::sign_or_restore_checked,signing_journal::digest};
        destination.check(&nv,&session).await?;
        // Keep the operation stable across outboxes, funding and parent changes.
        let operation = digest(&("minimal-operator-v2",body.operator_id,body.generation))?;
        sign_or_restore_checked(&a.out,nv.params.genesis.hash,operation,body.generation,true,[point],destination,
            (body.id(),a.pinned_block,point,&entry,fee,a.max_fee,bond_public.as_slice()),|| nv.writer(),sign)?
    };
    #[cfg(not(unix))]
    let tx = { let tx = sign()?; save(&mut output,&tx)?; tx };
    if tx.subnetwork_id != kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
        || operator::verify(&tx.payload,&bond_public).map_err(fail)? != body
        || tx.inputs.len() != 1 || tx.inputs[0].previous_outpoint != point || tx.outputs.len() != 1
        || tx.outputs[0].script_public_key != entry.script_public_key || tx.outputs[0].value.checked_add(fee) != Some(entry.amount)
    {
        return Err(fail("retained enrollment differs from the exact registration or reviewed payment"));
    }
    let mut unsigned = tx.clone();
    unsigned.inputs[0].signature_script.clear();
    unsigned.finalize();
    kaspa_pq_validator_core::palw_carrier::verify_retained_funded_transaction(unsigned,vec![entry.clone()],&tx).map_err(fail)?;
    if a.submit && preflight(&nv,a.pinned_block,&bytes,&body).await?!=fresh{
        return Err(fail("enrollment parent changed; saved transaction was not submitted"))
    }
    if a.submit && funding(&nv,&payer,&a.fee_input,&[]).await? != (point,entry.clone()) {
        return Err(fail("service fee input changed since the original review"));
    }
    #[cfg(unix)]
    if a.submit { handoff.send(&nv,&session,&a.out,&tx).await?; }
    #[cfg(not(unix))]
    submit(&nv,&tx,a.submit).await?;
    emit(ctx,a.json,serde_json::json!({"version":2,"kind":"minimal-operator-registration",
        "selectedBlock":a.pinned_block,"registration":body.id(),"transaction":tx.id(),
        "operator":body.operator_id,"generation":body.generation,"feeSompi":fee.to_string(),
        "savedTransaction":a.out.display().to_string(),"submitted":a.submit,"acceptanceConfirmed":false}),
        |d|format!("Signed enrollment: {}\nTransaction: {}\nFee: {} sompi\nSaved transaction: {}\nSubmitted: {}\nNative acceptance is not yet confirmed.\n",
            body.id(),text(&d["transaction"]),fee,a.out.display(),a.submit));
    let _=nv.client.disconnect().await;Ok(())
}
