use super::*;
use kaspa_consensus_core::palw_fast_final600::offer::{JobOfferV1,MAX_BODY_BYTES};

#[derive(clap::Args, Debug)]
pub(crate) struct JobArgs {
    #[arg(long)] pub pinned_block:Hash64,
    /// Prepared immutable v2 JobOfferV1 Borsh.
    #[arg(long)] pub offer:PathBuf,
    #[arg(long)] pub owner_key_file:PathBuf,
    #[arg(long)] pub reward_key_file:PathBuf,
    /// Signs both the complete fee consent and the ordinary carrier.
    #[arg(long)] pub payer_key_file:PathBuf,
    #[arg(long,value_name="TXID:INDEX")] pub fee_input:String,
    #[arg(long)] pub max_fee:u64,
    #[arg(long)] pub out:PathBuf,
    #[arg(long)] pub submit:bool,
    #[arg(long)] pub json:bool,
}
pub(super) async fn prepared(ctx:&Ctx,node:Option<&NodeView>,tip:Hash64,bytes:&[u8],offer:&JobOfferV1)->Result<Value,CliError>{
    let (found,mut d)=document(ctx,"minimal-review-candidate-snapshot-v1",
        format!("{tip}/{}",faster_hex::hex_string(bytes)),tip,1).await?;
    if !found||crate::minimal_review_job::observe(ctx,node,&mut d,tip,offer).await?!=bytes{
        return Err(fail("prepared Job or native frozen candidates changed before consent"))
    }Ok(d)
}
pub(super) async fn reward_owner(nv:&NodeView,offer:&JobOfferV1)->Result<[u8;2592],CliError>{
    let bond=offer.job.quote.funding_bond.0;
    let lookup=crate::bond::bond_lookup_class(nv)?;
    let facts=nv.client.get_palw_producer_facts(lookup.clone(),bond.transaction_id.to_string(),bond.index,true)
        .await.map_err(|e|CliError::connection(e.to_string()))?;
    crate::bond::bond_facts_answered(facts.available,&lookup,&format!("{}:{}",bond.transaction_id,bond.index))?;
    if !facts.bond_known{return Err(fail("native reward responsibility Bond is unavailable"))}
    hex(&Value::String(facts.bond_registered_pubkey),2592)?.try_into().map_err(|_|fail("native reward owner key extent differs"))
}
pub(crate) async fn run(ctx:&Ctx,a:JobArgs)->CliResult{
    let bytes=crate::natural_target::read_bounded(&a.offer,MAX_BODY_BYTES)?;
    let offer:JobOfferV1=decode(&bytes)?;
    let review=offer.review.as_ref().ok_or_else(||fail("v2 Job review terms are missing"))?;
    if offer.version!=2||offer.source_anchor!=a.pinned_block{return Err(fail("v2 Job must name the pinned parent"))}
    offer.job.validate().map_err(fail)?;review.validate().map_err(fail)?;
    let nv=crate::wallet::connect(ctx).await?;
    let observation=prepared(ctx,Some(&nv),a.pinned_block,&bytes,&offer).await?;
    let reward_public=reward_owner(&nv,&offer).await?;
    #[cfg(not(unix))]
    let mut output=create_output(&a.out)?;
    let owner=key(&a.owner_key_file)?;let reward=key(&a.reward_key_file)?;let payer=key(&a.payer_key_file)?;
    if owner.public_key()!=offer.job.owner||reward.public_key()!=reward_public||payer.public_key()!=offer.original_fee.payer_key{
        return Err(fail("explicit owner, native reward or payer key differs from the prepared Job"))
    }
    let (point,entry)=funding(&nv,&payer,&a.fee_input,
        &[offer.original_fee.input,review.fee_input,offer.job.quote.funding_bond.0,review.miner_bond.0]).await?;
    let unsigned_payload=offer.payload([&[0;4627];3]).map_err(fail)?;
    let fee=price(&nv,point,&entry,&unsigned_payload,a.max_fee)?;
    if prepared(ctx,Some(&nv),a.pinned_block,&bytes,&offer).await?!=observation||reward_owner(&nv,&offer).await?!=reward_public{
        return Err(fail("Job candidate snapshot or reward owner changed before signing"))
    }
    crate::wallet::ordinary_locks::lifecycle(&nv, [point]).await?;
    let message=offer.message().map_err(fail)?;let domains=offer.signature_domains().map_err(fail)?;
    let sign = || -> Result<Transaction,CliError> {
        let consent=[owner.sign_with_context(&message,domains[0]),reward.sign_with_context(&message,domains[1]),
            payer.sign_with_context(&message,domains[2])];
        payer.build_minimal_review_job_tx(&offer,[&consent[0],&consent[1],&consent[2]],&reward_public,point,&entry,fee).map_err(fail)
    };
    #[cfg(unix)]
    let tx = crate::paid_submission::manual_job::sign_or_restore(
        &a.out,nv.params.genesis.hash,offer.job.id(),offer.cycle_sequence,observation.get("residentIntake").is_some(),
        [point,offer.original_fee.input,review.fee_input],
        (offer.id(),a.pinned_block,offer.lease,point,&entry,fee,a.max_fee,reward_public.as_slice()),sign,
    )?;
    #[cfg(not(unix))]
    let tx = { let tx=sign()?; save(&mut output,&tx)?; tx };
    if tx.subnetwork_id != kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
        || tx.payload.len() != unsigned_payload.len() || !tx.payload.starts_with(&message)
    {
        return Err(fail("saved Job carrier does not bind the prepared offer"));
    }
    if observation.get("residentIntake").is_some() {
        let daa=observation["candidateDaa"].as_u64().ok_or_else(||fail("missing Job admission DAA"))?;
        let profile=nv.params.palw_fast_final600_at(daa).ok_or_else(||fail("missing resident Job profile"))?;
        let signed=kaspa_consensus_core::palw_fast_final600::offer::decode_and_verify(
            &tx.payload,&profile,|bond| (*bond==offer.job.quote.funding_bond).then_some(reward_public),
        ).map_err(fail)?;
        if signed!=offer {return Err(fail("saved resident Job consents differ from the original offer"))}
    }
    if a.submit&&(prepared(ctx,Some(&nv),a.pinned_block,&bytes,&offer).await?!=observation||reward_owner(&nv,&offer).await?!=reward_public){
        return Err(fail("Job parent changed; saved transaction was not submitted"))
    }
    submit(&nv,&tx,a.submit).await?;
    let mut report=serde_json::json!({"version":2,"kind":"minimal-review-job","selectedBlock":a.pinned_block,
        "offer":offer.id(),"candidateSnapshot":review.candidate_snapshot,"transaction":tx.id(),"feeSompi":fee.to_string(),
        "serviceFeeInput":format!("{}:{}",review.fee_input.transaction_id,review.fee_input.index),
        "fixedRoleFeeSompi":review.role_fee_sompi.map(|n|n.to_string()),"fixedReplacementFeeSompi":review.replacement_fee_sompi.map(|n|n.to_string()),
        "serviceFeeMaximumSompi":review.fee_maximum_sompi.to_string(),
        "serviceTransactionMaximumSompi":review.fee_transaction_maximum_sompi.to_string(),
        "feeFinalizationDaa":review.fee_finalization_daa.to_string(),
        "reimbursement":"min(original nominal reward / 20, actual service payments accepted by the signed cutoff)",
        "transactionFeesReimbursed":false,"lateServicePaymentsReimbursed":false,
        "savedTransaction":a.out.display().to_string(),"submitted":a.submit,"acceptanceConfirmed":false});
    if let Some(intake)=observation.get("residentIntake"){report["residentIntake"]=intake.clone();}
    emit(ctx,a.json,report,
        |d|format!("Signed Job: {}\nFrozen candidates: {}\nTransaction: {}\nCarrier fee: {} sompi\nFixed role fees: {:?} sompi\nFixed replacement fees: {:?} sompi\nService budget: {} sompi; transaction cap: {} sompi\nFee finalization DAA: {}\nReimbursement after maturity: min(original reward / 20, actual service payments by cutoff). Transaction fees and late payments remain payer costs.\nSaved transaction: {}\nSubmitted: {}\nNative admission is not yet confirmed.\n",
            offer.id(),review.candidate_snapshot,text(&d["transaction"]),fee,review.role_fee_sompi,review.replacement_fee_sompi,
            review.fee_maximum_sompi,review.fee_transaction_maximum_sompi,review.fee_finalization_daa,a.out.display(),a.submit));
    let _=nv.client.disconnect().await;Ok(())
}
