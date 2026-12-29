//! Explicit native common-Panel enrollment, immutable Job consent, and earned fee views.
use crate::{CliError,CliResult,exit,node::Ctx,palw_user::{emit,text},keys::KeySource,wallet::NodeView};
use kaspa_consensus_core::{Hash64,config::Config,tx::{Transaction,TransactionOutpoint,UtxoEntry},
    palw_native_resource_v1::{NativeWireReaderV1,NativeWireScanV1}};
use kaspa_pq_validator_core::ValidatorKey;
use kaspa_rpc_core::api::rpc::RpcApi;
use serde_json::Value;
use std::{path::{Path,PathBuf},io::Write};
mod operator;
mod job;
mod delivery;
pub(crate) use delivery::{Consent as DeliveryObservation,InspectArgs as DeliveryArgs,inspect as review_delivery};
mod authority;
pub(crate) use authority::{AuthorityArgs,run as resident_authority};
pub(crate) use operator::{OperatorArgs,run as register_operator};
pub(crate) use job::{JobArgs,run as sign_job};

fn fail(why:impl ToString)->CliError {CliError::new(exit::GENERIC,why.to_string())}
fn decode<T:borsh::BorshSerialize+borsh::BorshDeserialize+NativeWireScanV1>(bytes:&[u8])->Result<T,CliError>{
    let mut scanner=NativeWireReaderV1::new(bytes,bytes.len() as u64);
    T::scan_native_wire_v1(&mut scanner).map_err(fail)?;
    if scanner.remaining()!=0{return Err(fail("trailing native contract bytes"))}
    let value:T=borsh::from_slice(bytes).map_err(fail)?;
    if borsh::to_vec(&value).map_err(fail)?!=bytes{return Err(fail("noncanonical native contract"))}
    Ok(value)
}
fn hex(value:&Value,limit:usize)->Result<Vec<u8>,CliError>{
    let s=value.as_str().ok_or_else(||fail("missing canonical hex field"))?;
    if s.is_empty()||s.len()%2!=0||s.len()>2*limit{return Err(fail("invalid canonical field extent"))}
    let mut b=vec![0;s.len()/2];faster_hex::hex_decode(s.as_bytes(),&mut b).map_err(fail)?;Ok(b)
}
fn key(path:&Path)->Result<ValidatorKey,CliError>{
    let name=path.to_str().ok_or_else(||fail("key path is not UTF-8"))?;
    KeySource{key_file:Some(name.to_string()),key_stdin:false}.load_key()
}
fn create_output(path:&Path)->Result<std::fs::File,CliError>{
    let mut o=std::fs::OpenOptions::new();o.write(true).create_new(true);
    #[cfg(unix)] {use std::os::unix::fs::OpenOptionsExt;o.mode(0o600).custom_flags(libc::O_NOFOLLOW|libc::O_NONBLOCK);}
    o.open(path).map_err(fail)
}
async fn document(ctx:&Ctx,view:&str,query:String,tip:Hash64,version:u64)->Result<(bool,Value),CliError>{
    if tip==Hash64::default(){return Err(fail("nonzero pinned selected parent is required"))}
    let (available,found,raw)=crate::palw_status::status_view(ctx,view,query).await?;
    checked_document(available, found, raw, tip, version)
}

// A signing review must use the exact socket that will receive the packet.
// The separate read-only observer remains available to offline planners.
async fn document_on(node: &NodeView, view: &str, key: String, tip: Hash64, version: u64) -> Result<(bool,Value),CliError> {
    if tip == Hash64::default() { return Err(fail("nonzero pinned selected parent is required")); }
    let reply = node.client.get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest { view:view.into(), key })
        .await.map_err(|e| CliError::connection(e.to_string()))?;
    checked_document(reply.available,reply.found,reply.view_json,tip,version)
}

fn checked_document(available:bool, found:bool, raw:String, tip:Hash64, version:u64)->Result<(bool,Value),CliError>{
    if !available||raw.len()>8*1024*1024{return Err(fail("bounded native service view unavailable"))}
    let doc:Value=serde_json::from_str(&raw).map_err(fail)?;
    if doc["version"].as_u64()!=Some(version)||doc["selectedBlock"]!=tip.to_string(){
        return Err(fail("native response differs from the pinned selected parent"))
    }
    Ok((found,doc))
}
async fn funding(nv:&NodeView,payer:&ValidatorKey,named:&str,excluded:&[TransactionOutpoint])
    ->Result<(TransactionOutpoint,UtxoEntry),CliError>{
    let point=crate::bond::parse_outpoint(named)?;
    if excluded.contains(&point){return Err(fail("carrier fee input reuses a native responsibility or Job source"))}
    let rows=crate::palw_fp::service_candidates(nv,&payer.funding_address(nv.params.prefix())).await?;
    rows.into_iter().find(|(p,_)|*p==point).ok_or_else(||fail("named carrier fee input is unavailable or locked"))
}
fn price(nv:&NodeView,point:TransactionOutpoint,entry:&UtxoEntry,payload:&[u8],cap:u64)->Result<u64,CliError>{
    if cap==0{return Err(fail("--max-fee must be positive"))}
    kaspa_pq_validator_core::palw_carrier::quote_holder_carrier(
        &Config::new(nv.params.clone()),point,entry,payload,cap,0).map(|q|q.fee_sompi).map_err(fail)
}
#[cfg(not(unix))]
fn save(file:&mut std::fs::File,tx:&Transaction)->Result<(),CliError>{
    file.write_all(&borsh::to_vec(tx).map_err(fail)?).map_err(fail)?;
    file.sync_all().map_err(fail)
}
#[cfg(not(unix))]
async fn submit(nv:&NodeView,tx:&Transaction,enabled:bool)->Result<(),CliError>{
    if !enabled{return Ok(())}
    crate::wallet::ordinary_locks::lifecycle_signed(nv, tx).await?;
    let id=nv.client.submit_transaction(tx.into(),false).await.map_err(|e|CliError::connection(format!(
        "submission result unknown for transaction {}: {e}; inspect the saved transaction before retrying",tx.id())))?;
    if id!=tx.id(){return Err(fail("submission returned another transaction identity"))}
    Ok(())
}

#[derive(clap::Args, Debug)]
pub(crate) struct QuoteArgs {
    #[arg(long)] pub pinned_block:Hash64,
    #[arg(long)] pub offer:Hash64,
    #[arg(long)] pub allocation:Hash64,
    /// Zero is an unsigned mass-estimate request, never a payable carrier.
    #[arg(long)] pub transaction_fee:u64,
    #[arg(long)] pub json:bool,
}
pub(crate) async fn quote(ctx:&Ctx,a:QuoteArgs)->CliResult{
    use kaspa_consensus_core::palw_minimal_review_v1::fees::MinimalReviewFeeQuoteV1;
    let (found,mut d)=document(ctx,"minimal-review-fee-quote-v2",
        format!("{}/{}/{}/{}",a.pinned_block,a.offer,a.allocation,a.transaction_fee),a.pinned_block,2).await?;
    if d["offer"]!=a.offer.to_string()||d["allocation"]!=a.allocation.to_string()
        ||d["transactionFeeSompi"]!=a.transaction_fee.to_string()||d["paid"]!=false{
        return Err(fail("fee response changes the requested contract or claims payment"))
    }
    if found{
        let q:MinimalReviewFeeQuoteV1=decode(&hex(&d["payment"]["canonicalQuoteHex"],8192)?)?;
        q.instruction.validate().map_err(fail)?;
        if q.parent!=a.pinned_block||q.instruction.offer!=a.offer||q.instruction.allocation!=a.allocation
            ||q.transaction_fee_sompi!=a.transaction_fee||q.service_sompi==0||q.change_sompi==0
            ||q.service_sompi.checked_add(q.change_sompi).and_then(|n|n.checked_add(q.transaction_fee_sompi))!=Some(q.input_amount)
            ||d["payment"]["claim"]!=q.instruction.claim.to_string()
            ||d["payment"]["role"]!=format!("{:?}",q.instruction.role)
            ||d["payment"]["position"]!=q.instruction.position
            ||d["payment"]["sequence"]!=q.instruction.sequence
            ||d["payment"]["inputAmountSompi"]!=q.input_amount.to_string()
            ||d["payment"]["massEstimateOnly"]!=(a.transaction_fee==0)
            ||d["payment"]["serviceSompi"]!=q.service_sompi.to_string()
            ||d["payment"]["changeSompi"]!=q.change_sompi.to_string()
            ||d["payment"]["recipient"]!=q.recipient.to_string()
            ||d["payment"]["input"]!=format!("{}:{}",q.input.transaction_id,q.input.index)
            ||d["payment"]["payerKeyHex"]!=faster_hex::hex_string(&q.payer_key){
            return Err(fail("fee quote display or conservation differs from canonical instruction"))
        }
    }else if !d["payment"].is_null(){return Err(fail("absent payment contains an instruction"))}
    d["found"]=found.into();
    emit(ctx,a.json,d,|v|if found{format!("Offer: {}\nAllocation: {}\nRecipient: {}\nFixed service fee: {} sompi\nTransaction fee: {} sompi\nPayer change: {} sompi\nUnsigned instruction; payment is not yet confirmed.\n",
        a.offer,a.allocation,text(&v["payment"]["recipient"]),text(&v["payment"]["serviceSompi"]),a.transaction_fee,text(&v["payment"]["changeSompi"]))
        }else{format!("No pending earned fee for offer {} and allocation {} at {}.\n",a.offer,a.allocation,a.pinned_block)});
    Ok(())
}
#[derive(clap::Args, Debug)]
pub(crate) struct PendingArgs {
    #[arg(long)] pub pinned_block:Hash64,
    #[arg(long)] pub after:Option<Hash64>,
    #[arg(long)] pub limit:u32,
    #[arg(long)] pub json:bool,
}
pub(crate) async fn pending(ctx:&Ctx,a:PendingArgs)->CliResult{
    if a.limit==0{return Err(fail("--limit must be positive"))}
    let (found,mut d)=document(ctx,"minimal-review-fees-v2",format!("{}/{}/{}",a.pinned_block,
        a.after.map_or_else(||"-".into(),|x|x.to_string()),a.limit),a.pinned_block,2).await?;
    check_pending(&a,found,&d)?;
    d["found"]=found.into();
    d["resumeCondition"]=Value::String(if found {"review-fee-at-same-parent"} else {"repeat-after-selected-state-change"}.into());
    emit(ctx,a.json,d,|v|format!("Selected parent: {}\nPending earned payments: {}\nNext allocation cursor: {}\n",
        a.pinned_block,v["pending"].as_array().map_or(0,Vec::len),text(&v["nextAfter"])));
    Ok(())
}
fn check_pending(a:&PendingArgs,found:bool,d:&Value)->CliResult {
    let rows=d["pending"].as_array().ok_or_else(||fail("pending fee response lacks bounded rows"))?;
    if found==rows.is_empty() || d.get("nextAfter").is_none() {
        return Err(fail("pending fee response is incomplete or disagrees with its presence flag"))
    }
    if rows.len()>a.limit as usize||d["paid"]!=false{return Err(fail("pending fee response exceeds requested bound"))}
    let mut previous=a.after;
    for row in rows {
        let allocation:Hash64=row["allocation"].as_str().ok_or_else(||fail("missing allocation"))?.parse().map_err(fail)?;
        let offer:Hash64=row["offer"].as_str().ok_or_else(||fail("missing offer"))?.parse().map_err(fail)?;
        if allocation==Hash64::default()||offer==Hash64::default()||previous.is_some_and(|p|allocation<=p){
            return Err(fail("pending fee cursor is not a strictly increasing native sequence"))
        }previous=Some(allocation);
    }
    if d["nextAfter"]!=rows.last().map_or(Value::Null,|r|r["allocation"].clone()){
        return Err(fail("pending fee cursor differs from returned allocations"))
    }
    Ok(())
}

#[cfg(test)]
mod fee_tests {
    use super::*;

    #[test]
    fn missing_or_conflicting_fee_page_never_reports_no_work() {
        let h = Hash64::from_u64_word;
        let args = PendingArgs { pinned_block:h(1), after:None, limit:1, json:true };
        let empty = serde_json::json!({"pending":[],"paid":false,"nextAfter":null});
        assert!(check_pending(&args,false,&empty).is_ok());
        assert!(check_pending(&args,true,&empty).is_err());
        assert!(check_pending(&args,false,&serde_json::json!({"pending":[],"paid":false})).is_err());
        let rows = serde_json::json!({"pending":[{"offer":h(2),"allocation":h(3)}],"paid":false,"nextAfter":h(3)});
        assert!(check_pending(&args,true,&rows).is_ok());
        assert!(check_pending(&args,false,&rows).is_err());
        assert!(check_pending(&PendingArgs { after:Some(h(3)), ..args },true,&rows).is_err());
    }
}
