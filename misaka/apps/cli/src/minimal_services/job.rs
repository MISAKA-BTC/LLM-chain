use super::*;
use kaspa_consensus_core::palw_fast_final600::offer::{JobOfferV1,MAX_BODY_BYTES};

#[derive(clap::Args, Debug)]
pub(crate) struct JobArgs {
    #[arg(long)] pub pinned_block:Hash64,
    /// Prepared immutable v2 JobOfferV1 Borsh.
    #[arg(long)] pub offer:PathBuf,
    /// Original v2 offer for an optional second Job after a selected Final in the same initial term.
    #[arg(long, requires="after_selected_id")] pub after_selected_offer:Option<PathBuf>,
    /// Immutable ID of --after-selected-offer. Never authorize a different Job after reorg.
    #[arg(long, requires="after_selected_offer")] pub after_selected_id:Option<Hash64>,
    #[command(flatten)] delivery:delivery::Consent,
    #[arg(long)] pub owner_key_file:PathBuf,
    #[arg(long)] pub reward_key_file:PathBuf,
    /// Signs the fee consent and, unless separately authorized, the carrier.
    #[arg(long)] pub payer_key_file:PathBuf,
    #[arg(long,value_name="TXID:INDEX")] pub fee_input:String,
    /// Require --fee-input to be a verified service payment for this Claim and the prepared Job's model.
    #[arg(long)] pub reinvest_claim:Option<Hash64>,
    /// Isolated service payment recipient. Signs this single carrier only.
    #[arg(long,requires_all=["income_carrier_grant","income_carrier_sha256","reinvest_claim"])]
    pub income_carrier_key_file:Option<PathBuf>,
    #[arg(long,requires="income_carrier_key_file")] pub income_carrier_grant:Option<PathBuf>,
    #[arg(long,requires="income_carrier_key_file")] pub income_carrier_sha256:Option<String>,
    #[arg(long)] pub max_fee:u64,
    #[arg(long)] pub out:PathBuf,
    #[arg(long)] pub submit:bool,
    #[arg(long)] pub json:bool,
}
pub(super) async fn prepared(ctx:&Ctx,node:Option<&NodeView>,tip:Hash64,bytes:&[u8],offer:&JobOfferV1)->Result<Value,CliError>{
    let view = "minimal-review-candidate-snapshot-v1";
    let query = format!("{tip}/{}",faster_hex::hex_string(bytes));
    let (found,mut d) = match node {
        Some(nv) => document_on(nv,view,query,tip,1).await?,
        None => document(ctx,view,query,tip,1).await?,
    };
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
#[cfg(unix)]
mod ordered;
#[cfg(unix)]
mod sponsor;
#[cfg(unix)]
pub(super) mod witness;

// Keep the old journal encoding for ordinary Job offers. A service
// payment, including its complete pooled output, has an explicit binding.
#[cfg(unix)]
#[derive(serde::Serialize)]
#[serde(untagged)]
enum FundingTerms<T> {
    Ordinary(T),
    Sponsored { terms: T, grant: sponsor::Grant, after_selected: Option<ordered::Previous> },
    Reinvestment { terms: T, claim: Hash64, income: Hash64 },
    Ordered { terms: T, after_selected: ordered::Previous, reinvestment: Option<(Hash64,Hash64)> },
}

fn check_selection(state: &Value, wallet: &Value, claim: Hash64, model: Hash64, profile: Hash64, recipient: Hash64) -> Result<Hash64, CliError> {
    if wallet["sourceSelectable"] != true || state["sourceLive"] != true
        || state["claim"] != claim.to_string() || state["class"] != model.to_string()
        || state["protocolProfile"] != profile.to_string() || state["recipient"] != recipient.to_string() || !state.get("directSpend").is_some_and(Value::is_null)
    {
        return Err(fail("the named service payment is unavailable or differs from the Job model, Claim or payer"));
    }
    state["incomeId"].as_str().and_then(|id| id.parse::<Hash64>().ok()).filter(|i| *i != Hash64::default())
        .ok_or_else(|| fail("missing service payment identity"))
}

pub(crate) async fn run(ctx:&Ctx,a:JobArgs)->CliResult{
    #[cfg(not(unix))]
    if a.reinvest_claim.is_some() || a.after_selected_offer.is_some() || a.after_selected_id.is_some() {
        return Err(fail("service reinvestment or ordered intake requires a durable local Job journal"));
    }
    let bytes=crate::natural_target::read_bounded(&a.offer,MAX_BODY_BYTES)?;
    let offer:JobOfferV1=decode(&bytes)?;
    let review=offer.review.as_ref().ok_or_else(||fail("v2 Job review terms are missing"))?;
    if offer.version!=2||offer.source_anchor!=a.pinned_block{return Err(fail("v2 Job must name the pinned parent"))}
    offer.job.validate().map_err(fail)?;review.validate().map_err(fail)?;
    #[cfg(unix)]
    let previous = ordered::open(a.after_selected_offer.as_deref(), a.after_selected_id, &offer)?;
    let nv=crate::wallet::connect(ctx).await?;
    let session = nv.client.read_session();
    let observation=prepared(ctx,Some(&nv),a.pinned_block,&bytes,&offer).await?;
    #[cfg(unix)]
    let destination = {
        let post = observation.get("residentIntake").map(|v| v["nativePostStateRoot"].as_str()
            .and_then(|raw| raw.parse::<Hash64>().ok()).ok_or_else(||fail("missing resident post-state root"))).transpose()?;
        let destination=crate::paid_submission::manual_job::Destination::capture(&nv,&session,"review-job-v2",offer.id(),a.pinned_block,post).await?;
        if let Some(intake)=observation.get("residentIntake") {
            destination.require_epoch(&intake["importEpoch"])?;
        }
        destination
    };
    #[cfg(unix)]
    let after_selected = ordered::observe(&nv, previous.as_deref(), &offer, &observation).await?;
    let capacity=a.delivery.check(&nv,&observation,&offer)?;
    let reward_public=reward_owner(&nv,&offer).await?;
    #[cfg(not(unix))]
    let mut output=create_output(&a.out)?;
    let owner=key(&a.owner_key_file)?;let reward=key(&a.reward_key_file)?;let payer=key(&a.payer_key_file)?;
    if owner.public_key()!=offer.job.owner||reward.public_key()!=reward_public||payer.public_key()!=offer.original_fee.payer_key{
        return Err(fail("explicit owner, native reward or payer key differs from the prepared Job"))
    }
    #[cfg(unix)]
    let grant = sponsor::read(&a)?;
    if a.income_carrier_key_file.is_some() && !nv.params.is_paid_split_genesis() {
        return Err(fail("recipient sponsorship requires an isolated split Genesis"));
    }
    let sponsor_key = a.income_carrier_key_file.as_deref().map(key).transpose()?;
    let carrier = sponsor_key.as_ref().unwrap_or(&payer);
    let (point,entry)=funding(&nv,carrier,&a.fee_input,
        &[offer.original_fee.input,review.fee_input,offer.job.quote.funding_bond.0,review.miner_bond.0]).await?;
    let unsigned_payload=offer.payload([&[0;4627];3]).map_err(fail)?;
    let fee=price(&nv,point,&entry,&unsigned_payload,a.max_fee)?;
    let investment = if let Some(claim) = a.reinvest_claim {
        let recipient = Hash64::from_bytes(carrier.reward_spk_payload());
        let (income, wallet) = crate::palw_position::review_service(&nv, a.pinned_block, claim, recipient, None).await?;
        income.check_reinvestment_intake(&observation["residentIntake"]).map_err(fail)?;
        let id = check_selection(&income.document()["state"], &wallet, claim, offer.job.class_id, offer.job.gc2.protocol_profile, recipient)?;
        let source = income.source();
        if source.point != point || source.amount != entry.amount || source.daa != entry.block_daa_score
            || source.coinbase != entry.is_coinbase || fee >= source.amount
            || nv.virtual_daa.checked_sub(source.daa).is_none_or(|age| age < nv.params.coinbase_maturity())
        {
            return Err(fail("service income differs from the named fee input, has no change or has not matured"));
        }
        Some((claim, id, income))
    } else { None };
    if prepared(ctx,Some(&nv),a.pinned_block,&bytes,&offer).await?!=observation||reward_owner(&nv,&offer).await?!=reward_public{
        return Err(fail("Job candidate snapshot or reward owner changed before signing"))
    }
    crate::wallet::ordinary_locks::lifecycle(&nv, [point]).await?;
    if let Some((_, _, income)) = &investment {
        income.recheck(&nv.client, &nv.params).await.map_err(fail)?;
    }
    let message=offer.message().map_err(fail)?;let domains=offer.signature_domains().map_err(fail)?;
    let sign = || -> Result<Transaction,CliError> {
        let _writer = nv.writer()?;
        let consent=[owner.sign_with_context(&message,domains[0]),reward.sign_with_context(&message,domains[1]),
            payer.sign_with_context(&message,domains[2])];
        carrier.build_minimal_review_job_tx(&offer,[&consent[0],&consent[1],&consent[2]],&reward_public,point,&entry,fee).map_err(fail)
    };
    #[cfg(unix)]
    let original = witness::Inputs {
        point, entry: entry.clone(), fee, maximum: a.max_fee, reward: reward_public.to_vec(),
        reinvestment: investment.as_ref().map(|(claim,id,_)| (*claim,*id)),
        after_selected, grant: grant.clone(),
    };
    #[cfg(unix)]
    if let Some(approved) = &grant {
        let daa = observation["candidateDaa"].as_u64().ok_or_else(||fail("missing sponsored Job DAA"))?;
        approved.check(&nv.params,&offer,&original,daa,carrier.public_key())?;
    }
    let delivery_offer=offer.id().to_string();
    let recheck=|| {
        #[cfg(unix)]
        if sponsor::read(&a)? != grant { return Err(fail("recipient authorization changed")); }
        let guard=a.delivery.recheck(&delivery_offer)?;
        if !nv.client.same_read_session(&session) {
            return Err(fail("connection changed while checking delivery inventory"));
        }
        Ok(guard)
    };
    #[cfg(unix)]
    destination.check(&nv,&session).await?;
    #[cfg(unix)]
    let binding = a.delivery.bind(original.terms(&offer));
    #[cfg(unix)]
    let (tx, handoff) = crate::paid_submission::manual_job::sign_or_restore_checked(
        &a.out,nv.params.genesis.hash,offer.job.id(),offer.cycle_sequence,observation.get("residentIntake").is_some(),
        [point,offer.original_fee.input,review.fee_input],
        destination,binding,|| {
            let guard = recheck()?;
            if a.delivery.mounted() {
                crate::paid_submission::manual_job::retain_delivery_inputs(&a.out, &original)?;
            }
            Ok((guard,nv.writer()?))
        },sign,
    )?;
    #[cfg(not(unix))]
    let tx = { let _guard = recheck()?; let tx=sign()?; save(&mut output,&tx)?; tx };
    if tx.subnetwork_id != kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
        || tx.payload.len() != unsigned_payload.len() || !tx.payload.starts_with(&message)
    {
        return Err(fail("saved Job carrier does not bind the prepared offer"));
    }
    {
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
    if let Some((_, _, income)) = &investment {
        if a.submit { income.recheck(&nv.client, &nv.params).await.map_err(fail)?; }
    }
    if tx.inputs.len() != 1 || tx.inputs[0].previous_outpoint != point || tx.outputs.len() != 1
        || tx.outputs[0].script_public_key != entry.script_public_key || tx.outputs[0].value.checked_add(fee) != Some(entry.amount)
    {
        return Err(fail("saved Job carrier differs from the reviewed fee input or change"));
    }
    let mut unsigned = tx.clone();
    unsigned.inputs[0].signature_script.clear();
    unsigned.finalize();
    kaspa_pq_validator_core::palw_carrier::verify_retained_funded_transaction(
        unsigned, vec![entry.clone()], &tx,
    ).map_err(fail)?;
    if a.submit && funding(&nv,carrier,&a.fee_input,&[]).await? != (point,entry.clone()) {
        return Err(fail("service fee input changed since the original review"));
    }
    #[cfg(unix)]
    if a.submit {
        if ordered::observe(&nv, previous.as_deref(), &offer, &observation).await? != after_selected {
            return Err(fail("first selected Final changed before the second Job handoff"));
        }
        handoff.send_checked(&nv,&session,&a.out,&tx,|| {
            let guard = recheck()?;
            if a.delivery.mounted() && crate::paid_submission::manual_job::delivery_inputs::<witness::Inputs>(&a.out)? != original {
                return Err(fail("delivery inputs changed since signing"));
            }
            Ok(guard)
        }).await?;
    }
    #[cfg(not(unix))]
    if a.submit { drop(recheck()?); submit(&nv,&tx,true).await?; }
    let mut report=serde_json::json!({"version":2,"kind":"minimal-review-job","selectedBlock":a.pinned_block,
        "delivery":capacity.document(),"offer":offer.id(),"candidateSnapshot":review.candidate_snapshot,"transaction":tx.id(),"feeSompi":fee.to_string(),
        "serviceFeeInput":format!("{}:{}",review.fee_input.transaction_id,review.fee_input.index),
        "fixedRoleFeeSompi":review.role_fee_sompi.map(|n|n.to_string()),"fixedReplacementFeeSompi":review.replacement_fee_sompi.map(|n|n.to_string()),
        "serviceFeeMaximumSompi":review.fee_maximum_sompi.to_string(),
        "serviceTransactionMaximumSompi":review.fee_transaction_maximum_sompi.to_string(),
        "feeFinalizationDaa":review.fee_finalization_daa.to_string(),
        "reimbursement":"min(original nominal reward / 20, actual service payments accepted by the signed cutoff)",
        "transactionFeesReimbursed":false,"lateServicePaymentsReimbursed":false,
        "savedTransaction":a.out.display().to_string(),"submitted":a.submit,"acceptanceConfirmed":false});
    if let Some((claim, id, income)) = &investment {
        report["reinvestment"] = serde_json::json!({"claim":claim, "incomeId":id,
            "recipient":Hash64::from_bytes(carrier.reward_spk_payload()),"successor":offer.id(),
            "paymentSompi":income.source().amount.to_string(),"changeSompi":tx.outputs[0].value.to_string(),
            "paymentTransaction":income.source().point.transaction_id,"paymentIndex":income.source().point.index,
            "paymentAcceptingBlock":income.progress()["paymentAcceptingBlock"],
            "coinbaseMaturityDaa":income.progress()["coinbaseMaturityDaa"],
            "maturityFloorReached":income.progress()["maturityFloorReached"],
            "successorTerms":kaspa_rpc_core::service_income::progress::successor_terms(&offer).map_err(fail)?,
            "waitReason":if a.submit {"awaiting-selected-spend"} else {"signed-not-submitted"},
            "acceptanceConfirmed":false,"resumeCondition":if a.submit {"verify-service-income-with-successor"} else {"review-retained-job-before-first-dispatch"}});
    }
    #[cfg(unix)]
    if grant.is_some() {
        report["reinvestment"]["carrierGrantSha256"] = serde_json::json!(a.income_carrier_sha256);
    }
    if let Some(intake)=observation.get("residentIntake"){report["residentIntake"]=intake.clone();}
    #[cfg(unix)]
    if let Some(previous) = after_selected {
        report["afterSelectedFinal"] = serde_json::json!(previous);
    }
    emit(ctx,a.json,report,
        |d|format!("Signed Job: {}\nLocal delivery plan: {} (delivery unconfirmed)\nFrozen candidates: {}\nTransaction: {}\nCarrier fee: {} sompi\nFixed role fees: {:?} sompi\nFixed replacement fees: {:?} sompi\nService budget: {} sompi; transaction cap: {} sompi\nFee finalization DAA: {}\nReimbursement after maturity: min(original reward / 20, actual service payments by cutoff). Transaction fees and late payments remain payer costs.\nSaved transaction: {}\nSubmitted: {}\nNative admission is not yet confirmed.\n",
            offer.id(),capacity.label(),review.candidate_snapshot,text(&d["transaction"]),fee,review.role_fee_sompi,review.replacement_fee_sompi,
            review.fee_maximum_sompi,review.fee_transaction_maximum_sompi,review.fee_finalization_daa,a.out.display(),a.submit));
    let _=nv.client.disconnect().await;Ok(())
}

#[cfg(test)]
mod income_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reinvestment_requires_an_unspent_selectable_payment_from_the_same_job_class_and_profile() {
        let h = Hash64::from_u64_word;
        let state = json!({"claim":h(1),"class":h(2),"protocolProfile":h(3),"recipient":h(4),
            "incomeId":h(5),"directSpend":null,"sourceLive":true});
        let wallet = json!({"sourceSelectable":true});
        let check = |row:&Value, view:&Value| check_selection(row,view,h(1),h(2),h(3),h(4));
        assert_eq!(check(&state,&wallet).unwrap(),h(5));
        for field in ["claim","class","protocolProfile","recipient","incomeId","sourceLive","directSpend"] {
            let mut changed = state.clone();
            changed.as_object_mut().unwrap().remove(field);
            assert!(check(&changed,&wallet).is_err());
        }
        assert!(check(&state,&json!({"sourceSelectable":false})).is_err());
        assert!(check(&state,&Value::Null).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn ordinary_job_binding_is_wire_compatible_and_cannot_replace_reinvestment() {
        let terms = (7, "terms");
        let original = serde_json::to_vec(&terms).unwrap();
        assert_eq!(serde_json::to_vec(&FundingTerms::Ordinary(terms)).unwrap(), original);
        let h = Hash64::from_u64_word;
        let investment = FundingTerms::Reinvestment { terms, claim:h(1), income:h(2) };
        assert_ne!(serde_json::to_vec(&investment).unwrap(), original);
    }
}
