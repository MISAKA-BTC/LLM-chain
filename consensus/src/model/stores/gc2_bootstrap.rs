//! Read-only first-adoption audit for a fresh isolated profile. Each observation
//! reopens a distinct predecessor RocksDB at the exact legacy selected sink.
use super::{acceptance_data::DbAcceptanceDataStore,block_transactions::{BlockTransactionsStoreReader,DbBlockTransactionsStore},
    evm::{DbEvmHeaderStore,EvmHeaderStoreReader},headers::{DbHeadersStore,HeaderStoreReader},
    palw_state_v2::DbPalwStateV2Store,pruning_meta::PruningMetaStores,selected_chain::{DbSelectedChainStore,SelectedChainStoreReader},
    statuses::{DbStatusesStore,StatusesStoreReader},utxo_multisets::{DbUtxoMultisetsStore,UtxoMultisetsStoreReader},
    virtual_state::VirtualState};
use kaspa_consensus_core::{Hash64,block::Block,blockstatus::BlockStatus,config::params::Params,
    palw_gc2::{credit::CertifiedCreditIndex,profile::{BootstrapCommitments,Gc2Profile,HistoryLimits}},palw_mode_v2::PalwConsensusMode,
    palw_state_v2::PalwChainStateV2,palw_tb1::qf1_terminal_carrier::HistoryWork,
    palw_model_market_v1::moe2::award_reference::Moe2AwardSource};
use kaspa_consensus_core::{muhash::MuHashExtensions,utxo::utxo_view::{UtxoView,UtxoViewComposition}};
use super::utxo_set::DbUtxoSetStore;
use kaspa_database::{prelude::{CachePolicy::Empty,CachedDbItem,DB},registry::DatabaseStorePrefixes};
use sha3::{Digest,Sha3_512};
use std::{collections::BTreeSet,fs,io::{self,Read,Write},path::{Path,PathBuf},sync::{Arc,OnceLock}};

fn invalid(why:impl std::fmt::Display)->io::Error{io::Error::new(io::ErrorKind::InvalidData,why.to_string())}
fn unavailable(why:impl std::fmt::Display)->io::Error{io::Error::new(io::ErrorKind::WouldBlock,why.to_string())}
#[derive(Debug,Clone)]
pub struct VerifiedBootstrapV1 {
    profile: Hash64,
    public_activation: Option<Hash64>,
    commitments: BootstrapCommitments,
    inner_root: Hash64,
    // Local, process-only preimage. An import cannot reconstruct or mint it.
    legacy: Arc<Params>,
    window: Option<Arc<freshness::Window>>,
    anchor: Option<Arc<trust::Guard>>,
    pub(crate) recovery: Option<Arc<recovery::Generation>>,
    retained_originals: u64,
    retained_claim_captures: u64,
}
mod staged;
pub mod recovery;
pub(crate) mod freshness;
pub mod trust;
pub use freshness::Adoption;
impl VerifiedBootstrapV1 {
    pub fn profile_id(&self)->Hash64{self.profile}
    pub fn commitments(&self)->&BootstrapCommitments{&self.commitments}
    /// Exact inverse opening independently read from every audited predecessor.
    /// Its durable DB counterpart may no longer be present after a pruned import.
    pub(crate) fn inner_root_v1(&self) -> Hash64 { self.inner_root }

    /// The first Court edge was checked on all four original selected
    /// chains. Do not export an unaudited legacy parameter as an activation.
    pub(crate) fn includes_court_v1(
        &self, stage: &kaspa_consensus_core::palw_gc2::public_court_activation_v1::PublicCourtActivationV1,
    ) -> bool {
        self.public_activation.is_some() && self.legacy.palw_public_court.as_ref() == Some(stage)
            && self.commitments.daa_score >= stage.activation_daa
    }
}
static VERIFIED:OnceLock<VerifiedBootstrapV1>=OnceLock::new();

/// Versioned diagnostic stream. These observations are never consensus inputs.
#[derive(Debug,serde::Serialize)]
#[serde(rename_all="camelCase")]
pub struct InventoryEvent {
    pub version:u16, pub database:usize, pub class:&'static str, pub subject:Option<Hash64>,
    pub status:&'static str, pub source:serde_json::Value, pub observed:serde_json::Value,
}
struct Inventory<'a> {
    database:usize, failures:u64, emit:&'a mut dyn FnMut(InventoryEvent)->io::Result<()>,
}
impl Inventory<'_> {
    fn event(&mut self,class:&'static str,subject:Option<Hash64>,status:&'static str,source:serde_json::Value,observed:serde_json::Value)->io::Result<()> {
        (self.emit)(InventoryEvent{version:1,database:self.database,class,subject,status,source,observed})
    }
    fn inspect<T>(&mut self,class:&'static str,subject:Option<Hash64>,source:serde_json::Value,result:io::Result<T>,
        summary:impl FnOnce(&T)->serde_json::Value)->io::Result<Option<T>> {
        match result {
            Ok(value)=>{let observed=summary(&value);self.event(class,subject,"verified",source,observed)?;Ok(Some(value))}
            Err(error)=>{
                self.failures=self.failures.checked_add(1).ok_or_else(||invalid("diagnostic count overflow"))?;
                let status=match error.kind(){io::ErrorKind::NotFound=>"missing",io::ErrorKind::WouldBlock|io::ErrorKind::OutOfMemory|io::ErrorKind::PermissionDenied=>"unavailable",_=>"invalid"};
                self.event(class,subject,status,source,serde_json::json!({"error":error.to_string(),"errorKind":format!("{:?}",error.kind())}))?;
                Ok(None)
            }
        }
    }
}

/// Diagnostic only. Import always rechecks the original capability and
/// the actual staged state, even after this startup check passed.
pub fn has_audited_predecessor_v1(profile: Gc2Profile) -> bool {
    installed(profile).is_ok()
}

/// Let an already protected node reach the factory's read-only owner
/// check. This cannot authorize an import, staging commit, or upgrade.
pub fn require_pruned_start_v1(params: &Params) -> io::Result<()> {
    if trust::held_at_startup(params)? {
        return Ok(());
    }
    require_pruned_adoption_v1(params)
}

/// A read-only inventory is not authorization to start a pruned node.
pub fn require_pruned_adoption_v1(params: &Params) -> io::Result<()> {
    freshness::ready(params, true)
}

pub(crate) fn installed(profile:Gc2Profile)->io::Result<VerifiedBootstrapV1>{
    VERIFIED.get().filter(|proof|proof.profile_id()==profile.id() && proof.public_activation==profile.public_activation_id() && proof.commitments()==&profile.manifest().bootstrap)
        .cloned().ok_or_else(||unavailable("four native predecessor DBs and original journals have not been audited for this profile"))
}
#[derive(Clone,Debug,serde::Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub struct Source {
    pub consensus_db:PathBuf,pub journal:PathBuf,pub archive:PathBuf,
    #[serde(default)] pub legacy_material: Option<LegacyMaterialPaths>,
}
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(rename_all="camelCase", deny_unknown_fields)]
pub struct LegacyMaterialPaths {
    pub capture_directories: Vec<PathBuf>,
    pub class_artifacts: Vec<PathBuf>,
    #[serde(default)] pub provider_stores: Vec<ProviderMaterialFile>,
    pub max_read_bytes: u64,
}
pub type ClassCarriage = kaspa_consensus_core::palw_state_v2::PalwClassAdmissionCarriageV2;
pub trait CaptureReader {
    fn read_capture(&mut self, paths: &LegacyMaterialPaths, params: &Params, state: &PalwChainStateV2, claim: Hash64,
        block: &Block, carriage: Option<&ClassCarriage>) -> io::Result<Hash64>;
}
#[derive(serde::Serialize,Debug)]
#[serde(rename_all="camelCase")]
pub struct AuditReport {
    // Keep the native observation for same-process pin preparation. This is
    // never an activation witness and cannot be supplied via the report JSON.
    #[cfg(feature = "private-integration-config")]
    #[serde(skip)]
    observed: BootstrapCommitments,
    pub timestamp_ms: u64,
    pub point:Hash64,pub daa:u64,pub blue:u64,pub palw:Hash64,pub utxo:Hash64,pub evm:Hash64,
    pub effective_order:Hash64,pub certified_index:Hash64,pub pending_liabilities:Hash64,pub retained_material:Hash64,
    pub retained_originals:u64,pub retained_claim_captures:u64,pub state_collections:u64,pub state_rows:u64,
}

#[cfg(feature = "private-integration-config")]
impl AuditReport {
    pub fn observed_checkpoint(&self) -> BootstrapCommitments {
        self.observed
    }
}

struct Writer(Sha3_512);
impl Write for Writer {
    fn write(&mut self,value:&[u8])->io::Result<usize>{self.0.update(value);Ok(value.len())}
    fn flush(&mut self)->io::Result<()>{Ok(())}
}
fn liabilities(state:&PalwChainStateV2,inventory:&mut Inventory)->io::Result<(Hash64,u64,u64)> {
    liability_stream(state, Some(inventory))
}
fn liability_stream(state:&PalwChainStateV2,mut inventory:Option<&mut Inventory>)->io::Result<(Hash64,u64,u64)> {
    let mut writer=Writer(Sha3_512::new().chain_update(b"MISAKA/PALW/GC2/legacy-obligations/v1"));
    let (mut tables,mut rows)=(0u64,0u64);
    let (scalars,_)=state.visit_direct_state_root_collections_v1(|label,at,count,emit|{
        tables=tables.checked_add(1).ok_or_else(||invalid("collection count overflow"))?;
        rows=rows.checked_add(count).ok_or_else(||invalid("state row count overflow"))?;
        writer.write_all(&(label.len() as u64).to_le_bytes())?;writer.write_all(label)?;
        writer.write_all(&(at as u64).to_le_bytes())?;writer.write_all(&count.to_le_bytes())?;
        let Some(inventory)=inventory.as_deref_mut() else{return emit(&mut writer);};
        struct Tee<'a>(&'a mut Writer,Writer);
        impl Write for Tee<'_>{
            fn write(&mut self,bytes:&[u8])->io::Result<usize>{self.0.write_all(bytes)?;self.1.write_all(bytes)?;Ok(bytes.len())}
            fn flush(&mut self)->io::Result<()>{Ok(())}
        }
        let mut copies=Tee(&mut writer,Writer(Sha3_512::new()));
        emit(&mut copies)?;
        inventory.event("nativeStateCollection",None,"verified",serde_json::json!({"collection":String::from_utf8_lossy(label),"index":at,"rows":count}),
            serde_json::json!({"canonicalBytesSha3_512":Hash64::from_bytes(copies.1.0.finalize().into())}))
    })?;
    writer.write_all(&(scalars.len() as u64).to_le_bytes())?;writer.write_all(&scalars)?;
    Ok((Hash64::from_bytes(writer.0.finalize().into()),tables,rows))
}
fn legacy_binding(claim: Hash64, recorded: Hash64, close: Hash64, unclocked: bool) -> io::Result<Hash64> {
    if !unclocked || claim != recorded || close == Hash64::default() {
        return Err(invalid("legacy Original does not bind the requested claim and EXEC"));
    }
    Ok(close)
}

/// CLOCKS and SOURCE_CLOSE were introduced together. Missing either for
/// a funded winner must not turn it into a legacy unclocked contract.
pub(crate) fn legacy_close(db: &Arc<DB>, state: &PalwChainStateV2, claim: Hash64, origin: Hash64, params: &Params) -> io::Result<Hash64> {
    if state.qf1_deadlines(claim).is_some() || state.qf1_source_close(claim).is_some()
        || state.qf1_original_receipt(claim).map(|r|r.0) != Some(origin)
    {
        return Err(invalid("inconsistent legacy Court source identity"));
    }
    let original = body(db, state, origin)?;
    let close = body(db, state, legacy_locator(&original,claim)?)?;
    check_legacy_pair(state,claim,&original,&close,params)
}

pub(crate) fn legacy_locator(original:&Block,claim:Hash64)->io::Result<Hash64>{
    let reference = Moe2AwardSource::from_transactions(original.transactions.iter()).map_err(|e|invalid(e.reason()))?.reference;
    if reference.claim != claim || reference.close == original.hash() || reference.close == Hash64::default() {
        return Err(invalid("legacy Original receipt differs from award"));
    }
    Ok(reference.close)
}

pub(crate) fn check_legacy_pair(state:&PalwChainStateV2,claim:Hash64,original:&Block,close:&Block,params:&Params)->io::Result<Hash64>{
    if state.qf1_deadlines(claim).is_some() || state.qf1_source_close(claim).is_some()
        || state.qf1_original_receipt(claim).map(|v|v.0)!=Some(original.hash()) || legacy_locator(original,claim)?!=close.hash(){
        return Err(invalid("legacy source pair differs from retained contract"));
    }
    let domain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    let work = HistoryWork::for_retention_audit_v1(domain.as_bytes(), state, claim, original, close)
        .map_err(|err| match err {
            kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1::Resource(why) => recovery::availability::native(why),
            kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1::Decode(why) => invalid(why),
        })?.ok_or_else(||unavailable("legacy winner registration unavailable"))?;
    legacy_binding(claim, claim, close.hash(), work.unclocked_legacy_source_v1())
}

#[cfg(test)]
#[test]
fn legacy_close_cannot_replace_a_funded_clock_or_another_claim() {
    let h = Hash64::from_u64_word;
    assert_eq!(legacy_binding(h(1),h(1),h(2),true).unwrap(),h(2));
    assert!(legacy_binding(h(1),h(1),h(2),false).is_err());
    assert!(legacy_binding(h(1),h(3),h(2),true).is_err());
    assert!(legacy_binding(h(1),h(1),Hash64::default(),true).is_err());
}

fn verify_source_payload(db:&Arc<DB>,block:&Block)->io::Result<()> {
    source_payload(db, block, false)
}

fn source_payload(db:&Arc<DB>,block:&Block, complete: bool)->io::Result<()> {
    use super::evm::{DbEvmPayloadStore,EvmPayloadStoreReader};
    use kaspa_database::prelude::StoreResultExt;
    let payload=DbEvmPayloadStore::new(db.clone(),Empty).get(block.hash()).optional().map_err(recovery::availability::completed)?;
    let present=payload.is_some();
    if !kaspa_consensus_core::evm::evm_payload_matches_header(&block.header,&payload.unwrap_or_default()){
        return Err(if present {invalid("Court EVM payload differs from source header")}
            else if complete {invalid("completed Court inventory lacks a required EVM payload")}
            else {unavailable("Court source needs its retained EVM payload")})
    }
    Ok(())
}

pub(crate) fn available_body(db:&Arc<DB>,state:&PalwChainStateV2,block:Hash64)->io::Result<Option<Block>>{
    if let Some(body)=state.qf1_retained_source_body(block)?{return Ok(Some(body))}
    if let Some(body)=super::qf1_legacy::read(db,block)?{return Ok(Some(body))}
    let headers=DbHeadersStore::new(db.clone(),Empty,Empty);
    let txs=DbBlockTransactionsStore::new(db.clone(),Empty);
    let header=match headers.get_header(block){
        Ok(value)=>value,Err(kaspa_database::prelude::StoreError::KeyNotFound(_))=>return Ok(None),Err(e)=>return Err(recovery::availability::completed(e))
    };
    let transactions=match txs.get(block){
        Ok(value)=>value,Err(kaspa_database::prelude::StoreError::KeyNotFound(_))=>return Ok(None),Err(e)=>return Err(recovery::availability::completed(e))
    };
    let body=Block::from_arcs(header,transactions);
    super::qf1_legacy::verify_stored_body(&body, block)?;
    Ok(Some(body))
}
pub(crate) fn body(db:&Arc<DB>,state:&PalwChainStateV2,block:Hash64)->io::Result<Block>{
    available_body(db,state,block)?.ok_or_else(||unavailable("missing retained source body"))
}
#[derive(Clone,Debug,serde::Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub struct ProviderMaterialFile {
    pub transaction:Hash64,
    pub index:u32,
    pub file:PathBuf,
    pub ownership_signature:PathBuf,
}
pub fn provider_file_message(genesis:Hash64,checkpoint:Hash64,provider:kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,bytes:&[u8])->io::Result<Hash64>{
    let fields=borsh::to_vec(&(genesis,checkpoint,provider,bytes.len() as u64))?;
    Ok(Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/PALW/GC2/provider-file-inventory/v1").chain_update(fields).chain_update(bytes).finalize().into()))
}
/// The native row bytes are already owned by the selected state. Each event
/// copies at most one 4 KiB fragment regardless of the size of a value.
fn canonical_fragments(log:&mut Inventory,id:Hash64,class:&'static str,part:&'static str,bytes:&[u8])->io::Result<()>{
    for (i,chunk) in bytes.chunks(4096).enumerate(){
        log.event(class,Some(id),"canonicalBytes",serde_json::json!({"part":part,"byteOffset":(i as u64)*4096,"totalBytes":bytes.len()}),
            serde_json::json!({"hex":faster_hex::hex_string(chunk)}))?;
    }
    Ok(())
}
fn accepted_exec_entries(db:&Arc<DB>,state:&PalwChainStateV2,log:&mut Inventory,close:Hash64)->io::Result<()>{
    use kaspa_consensus_core::palw_tb1::exec_close_carrier::{ExecCloseCarrier,carrier_transaction};
    let r=state.tb1_exec_close_receipt(close).ok_or_else(||invalid("invalid original EXEC close receipt"))?;
    let block=body(db,state,close)?;
    let carrier=carrier_transaction(&block.transactions).map_err(|e|invalid(format!("{e:?}")))?;
    let carrier_id=carrier.id();
    ExecCloseCarrier::visit_accepted_registration_bytes_v1(&block,&r,|slot,funding,registered,context,signature,consent|{
        let id=Hash64::from_bytes(registered.key);
        let quote=registered.quote.as_ref();
        log.event("signedExecRegistration",Some(id),"verified",serde_json::json!({"close":close,"closeDaa":block.header.daa_score,"slot":slot,
            "carrier":carrier_id,"nativeParent":r.selected_parent(),"preparation":r.preparation,"originalFreeze":Hash64::from_bytes(r.freeze_id)}),
            serde_json::json!({"beneficiary":registered.beneficiary,"model":registered.model_root,"registeredClass":registered.class_id,
                "modelPolicy":registered.policy,"registrationAnchor":registered.registration_anchor,"job":registered.job,
                "openDaa":registered.open_daa,"deadlineExclusiveDaa":registered.deadline_exclusive_daa,"fundingReference":Hash64::from_bytes(funding),
                "fundingTransaction":quote.map(|q|q.funding_bond.0.transaction_id),"fundingIndex":quote.map(|q|q.funding_bond.0.index),
                "quoteValidFromDaa":quote.map(|q|q.valid_from),"quoteDeadlineDaa":quote.map(|q|q.deadline),
                "signedContextBytes":context.len(),"ownerSignatureBytes":signature.len(),"historicallyAcceptedQuoteSignatureBytes":consent.map(|x|x.len())}))?;
        canonical_fragments(log,id,"signedExecBytes","registrationContext",context)?;
        canonical_fragments(log,id,"signedExecBytes","ownerSignature",signature)?;
        if let Some(sig)=consent{canonical_fragments(log,id,"signedExecBytes","fundingConsent",sig)?;}
        Ok(())
    })
}
fn predecessor_entries(db:&Arc<DB>,state:&PalwChainStateV2,log:&mut Inventory)->io::Result<()>{
    for (key,bond) in state.bonds_iter(){
        log.event("nativeBond",Some(key.0.transaction_id),"verified",serde_json::json!({"outputIndex":key.0.index,"registeredDaa":bond.registered_daa}),
            serde_json::json!({"operator":bond.operator_id,"collateralSompi":bond.collateral,"slashedSompi":bond.slashed,
                "status":format!("{:?}",bond.status),"payout":bond.payout_payload}))?;
    }
    let Some(route)=state.kernel_route_state_v1()else{return Ok(());};
    for ((table,key),raw) in &route.aux{
        let id=Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/PALW/GC2/predecessor-aux-row/v1")
            .chain_update([*table]).chain_update(key).finalize().into());
        let committed=Hash64::from_bytes(Sha3_512::digest(raw).into());
        let facts=serde_json::json!({"table":table,"keyBytes":key.len(),"valueBytes":raw.len(),"storedCanonicalValueSha3_512":committed});
        let typed=state.predecessor_bmr1_row_v1(*table,key,raw);
        let class=match typed{
            Ok(Some((class,observed)))=>{log.event(class,Some(id),"verified",facts.clone(),observed)?;class},
            Ok(None)=>"nativeAuxiliaryRow",
            Err(e)=>{log.inspect("bmr1Entry",Some(id),facts.clone(),Err::<(),_>(e),|_|serde_json::Value::Null)?;"invalidBmr1Entry"},
        };
        // Retain the literal original key and value for every purpose/registration
        // family, including presently unknown tags. Decoding never discards a row.
        log.event("nativeAuxiliaryRow",Some(id),"committed",facts,serde_json::json!({"typedClass":class}))?;
        canonical_fragments(log,id,"nativeAuxiliaryBytes","key",key)?;
        canonical_fragments(log,id,"nativeAuxiliaryBytes","value",raw)?;
        if let Some(close)=state.predecessor_exec_close_key_v1(*table,key){
            let result=accepted_exec_entries(db,state,log,close);
            log.inspect("acceptedExecClose",Some(close),serde_json::json!({"storedNativeRow":id}),result,|_|serde_json::json!({"allSignedSlotsEnumerated":true}))?;
        }
    }
    Ok(())
}
fn provider_inventory(source:&Source,params:&Params,state:&PalwChainStateV2,out:&mut Sha3_512,inventory:&mut Inventory)->io::Result<BTreeSet<Hash64>> {
    use kaspa_consensus_core::{
        palw_material_capacity_v1::{PalwMaterialCapacityErrorV1,PalwMaterialNativeAuthorityV1,PalwMonetaryMaterialProviderStoreV1},
        palw_native_resource_v1::NativeRetainedV1,
        palw_routed_material_v2::PalwMaterialNativeAuthorityV2,
        palw_state_v2::PalwBondKeyV2,tx::TransactionOutpoint,
    };
    use kaspa_consensus_core::palw_monetary_material_v1::{PalwMonetaryMaterialRowV1,PALW_MONETARY_MATERIAL_TABLE_V1};
    let mut covered=BTreeSet::new();
    let Some(route)=state.kernel_route_state_v1() else{return Ok(covered)};
    let PalwConsensusMode::ConsensusV2(bundle)=&params.palw_consensus_mode else{return Err(invalid("missing predecessor terms"))};
    let mut seen_paths=std::collections::BTreeMap::new();
    let net=kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(),Some(params.genesis.hash));
    let ladder=|daa|kaspa_consensus_core::palw_court_v2::palw_refutation_leaf_cap_v2(&bundle.court,
        params.palw_court_ladder_fence().is_some_and(|f|f.is_active(daa)));
    for ((_,key),raw) in route.aux.range((PALW_MONETARY_MATERIAL_TABLE_V1,Vec::new())..)
        .take_while(|((table,_),_)|*table==PALW_MONETARY_MATERIAL_TABLE_V1) {
        let source_key=<&[u8;64]>::try_from(key.as_slice()).ok().map(|k|Hash64::from_bytes(*k));
        let decoded=borsh::from_slice::<PalwMonetaryMaterialRowV1>(raw).map_err(invalid).and_then(|r|{
            if source_key!=Some(r.terms.root){Err(invalid("provider key differs from original terms"))}else{Ok(r)}
        });
        let Some(row)=inventory.inspect("providerConsent",source_key,serde_json::json!({"table":PALW_MONETARY_MATERIAL_TABLE_V1,"rowBytes":raw.len()}),
            decoded,|r|serde_json::json!({"consent":r.consent,"sequence":r.sequence,"acceptedDaa":r.accepted_daa,"storedPolicy":r.terms.policy,
                "windowDaa":r.terms.window_daa,"enrollmentUntilDaa":r.terms.enrollment_until_daa,"paymentRelativeUntilFinality":r.terms.payment_relative_until_finality,
                "rootSeen":r.root_seen,"openPaymentEntitlements":r.queued_entitlements.len(),"challenges":r.challenges.len(),
                "lastTailUntil":r.last_tail_until,"tailBlock":r.tail_block,"tailBlueScore":r.tail_blue_score,
                "signedBytes":r.terms.max_material_bytes,"providers":r.providers.len()}))? else{continue;};
        let original=row.native_binding.as_ref().map(|b|&b.manifest).or(row.terms.material_manifest.as_ref());
        let Some(manifest)=original else {
            if row.terms.native_session.is_some() && !row.root_seen && row.challenges.is_empty() {
                out.update(b"unbound-prospective");out.update(row.consent.as_byte_slice());
                inventory.event("providerMaterial",Some(row.terms.root),"prospective",serde_json::json!({"consent":row.consent}),serde_json::Value::Null)?;
            }else{
                inventory.inspect("providerManifest",Some(row.terms.root),serde_json::json!({"consent":row.consent}),
                    Err::<(),_>(unavailable("missing original provider manifest")),|_|serde_json::Value::Null)?;
            }
            continue;
        };
        for scope in &manifest.scopes{
            inventory.event("providerScope",Some(scope.claim),"required",serde_json::json!({"contract":row.terms.root,"consent":row.consent,"manifest":manifest.id()}),
                serde_json::json!({"commitment":scope.commitment,"content":scope.content,"bytes":scope.bytes,"units":scope.units,"codec":format!("{:?}",scope.codec)}))?;
        }
        let mut complete=!row.providers.is_empty();
        if !complete{inventory.inspect("providerMembership",Some(row.terms.root),serde_json::json!({"consent":row.consent}),
            Err::<(),_>(invalid("provider contract has no original providers")),|_|serde_json::Value::Null)?;}
        for member in &row.providers {
            let files=source.legacy_material.as_ref().and_then(|paths|paths.provider_stores.iter().find(|item|PalwBondKeyV2(TransactionOutpoint::new(item.transaction,item.index))==member.provider));
            let facts=serde_json::json!({"transaction":member.provider.0.transaction_id,"index":member.provider.0.index,"consent":row.consent,
                "storedManifest":manifest.id(),"store":files.map(|s|&s.file),"signature":files.map(|s|&s.ownership_signature)});
            for (class,path) in [("providerStoreFile",files.map(|v|&v.file)),("providerOwnershipSignature",files.map(|v|&v.ownership_signature))]{
                let metadata=path.ok_or_else(||io::Error::new(io::ErrorKind::NotFound,"missing provider locator")).and_then(|p|{
                    let meta=fs::symlink_metadata(p)?;
                    if !meta.is_file() || p.canonicalize()?!=*p{return Err(invalid("provider locator is not canonical regular file"));}
                    Ok(meta.len())
                });
                inventory.inspect(class,Some(row.terms.root),serde_json::json!({"provider":member.provider.0.transaction_id,"index":member.provider.0.index,
                    "consent":row.consent,"path":path}),metadata,|size|serde_json::json!({"physicalBytes":size}))?;
            }
            let check=(||->io::Result<Hash64>{
            let paths=source.legacy_material.as_ref().ok_or_else(||io::Error::new(io::ErrorKind::NotFound,"missing provider locator list"))?;
            let policy=bundle.state.monetary_material_at_v1(row.accepted_daa).filter(|p|p.id()==row.terms.policy)
                .ok_or_else(||invalid("provider capacity policy differs from original consent"))?;
            manifest.validate(row.terms.max_material_bytes).map_err(invalid)?;
            let ledger=route.ledger().map_err(unavailable)?;
            let mut matching=paths.provider_stores.iter().filter(|item|PalwBondKeyV2(TransactionOutpoint::new(item.transaction,item.index))==member.provider);
            let item=matching.next().ok_or_else(||unavailable(format!("missing provider file at {}",row.terms.root)))?;
            let file=&item.file;
            if matching.next().is_some() || file.canonicalize()?!=*file || !fs::symlink_metadata(file)?.is_file() {
                return Err(invalid("duplicate provider or noncanonical file"));
            }
            if seen_paths.insert(file.clone(),member.provider).is_some_and(|other|other!=member.provider){return Err(invalid("a single source file was assigned to distinct providers"));}
            let opened=fs::File::open(file)?;let size=opened.metadata()?.len();
            if size==0 || size>paths.max_read_bytes || size>policy.max_bytes_per_provider.saturating_add(1<<20){return Err(unavailable("provider file exceeds verification budget"));}
            let mut bytes=Vec::new();
            bytes.try_reserve_exact(usize::try_from(size).map_err(invalid)?).map_err(unavailable)?;
            opened.take(size.checked_add(1).ok_or_else(||invalid("provider extent overflow"))?).read_to_end(&mut bytes)?;
            if bytes.len() as u64!=size{return Err(invalid("provider store changed while opening"));}
            // The store codec contains common contract bytes and no provider identity.
            // A detached audit signature binds the actual file to its retained provider at this exact checkpoint.
            let bond=state.bond(&member.provider).ok_or_else(||invalid("missing original provider signing key"))?;
            let checkpoint=state.last_point().ok_or_else(||invalid("missing selected checkpoint"))?.block;
            let signature_path=&item.ownership_signature;
            if signature_path.canonicalize()?!=*signature_path || !fs::symlink_metadata(signature_path)?.is_file(){return Err(invalid("invalid original provider evidence path"));}
            use kaspa_consensus_core::mldsa87_primitives::MLDSA87_SIGNATURE_LEN;
            let mut signature=Vec::new();
            fs::File::open(signature_path)?.take(MLDSA87_SIGNATURE_LEN as u64+1).read_to_end(&mut signature)?;
            let digest=provider_file_message(params.genesis.hash, checkpoint, member.provider, &bytes)?;
            if signature.len()!=MLDSA87_SIGNATURE_LEN || !kaspa_consensus_core::palw_attempt_material_v3::verify_ready_signature_v3(
                &bond.pubkey, digest.as_byte_slice(), &signature, b"MISAKA/GC2/provider-file-audit/v1") {
                return Err(invalid("provider evidence does not bind this physical store to its original bond and checkpoint"));
            }
            let checked=NativeRetainedV1::<PalwMonetaryMaterialProviderStoreV1>::recover_provider_routed_v2(
                &bytes,policy.max_bytes_per_contract,policy.max_bytes_per_provider,Some(&ledger),
                |id|{let c=state.claim(&id)?;let class=state.class(&c.class_id)?;
                    Some(PalwMaterialNativeAuthorityV1{execution_root:c.execution_root,class_id:c.class_id,artifact_root:class.artifact_root,
                        ladder:state.class_step_ladder_v1(&c.class_id,ladder(c.accepted_daa)),form:params.palw_prompt_ids_form_at(c.accepted_daa)})},
                |id|{let c=state.claim(&id).ok_or(PalwMaterialCapacityErrorV1::Incomplete)?;
                    Ok(PalwMaterialNativeAuthorityV2::from_native_claim(state,params,net,id,ladder(c.accepted_daa))?.into_retained_record())},None
            ).map_err(unavailable)?;
            if !checked.has_exact_original_manifest(row.consent,manifest){return Err(invalid("recovered provider bytes belong to a different signed generation"));}
            Ok(digest)
            })();
            if inventory.inspect("providerGeneration",Some(row.terms.root),facts,check,|digest|serde_json::json!({"verifiedStoreDigest":digest}))?.is_some(){
                out.update(b"verified-provider-generation");out.update(row.terms.root.as_byte_slice());out.update(row.consent.as_byte_slice());
                out.update(borsh::to_vec(&member.provider)?);out.update(manifest.id().as_byte_slice());
            }else{complete=false;}
        }
        if !complete{continue;}
        covered.insert(row.terms.root);covered.extend(manifest.scopes.iter().map(|s|s.claim));
    }
    Ok(covered)
}

fn legacy_capture_inventory(
    db:&Arc<DB>, source:&Source, params:&Params, state:&PalwChainStateV2, daa:u64, reader:&mut impl CaptureReader, out:&mut Sha3_512, inventory:&mut Inventory,
) -> io::Result<u64> {
    use kaspa_consensus_core::palw_da_rcore_v1::palw_capture_owed_v1;
    let PalwConsensusMode::ConsensusV2(bundle)=&params.palw_consensus_mode else{return Err(invalid("missing original claim retention terms"));};
    let providers=provider_inventory(source,params,state,out,inventory);
    let verified_providers=inventory.inspect("providerIndex",None,serde_json::Value::Null,providers,|v|serde_json::json!({"verifiedRoots":v.len()}))?.unwrap_or_default();
    use super::palw_class_carriage::DbPalwClassCarriageStore;
    let mut count=0u64;
    let store=DbPalwClassCarriageStore::new(db.clone(),Empty);
    for (id,claim) in state.claims_iter(){
        let required=palw_capture_owed_v1(state,params,*id,daa);
        let facts=serde_json::json!({"daa":daa,"acceptedBlock":claim.accepted_block,"acceptedDaa":claim.accepted_daa,"class":claim.class_id,
            "source":if matches!(&claim.source,kaspa_consensus_core::palw_state_v2::PalwClaimSourceV2::Attempt){"attempt"}else{"freePrompt"},
            "phase":format!("{:?}",claim.phase),"traceRetentionDaa":claim.trace_retention_daa,"openCourts":state.open_courts_of(id),
            "daSessions":state.da_sessions_of(id).count(),"materialIncomeHoldUntil":state.material_income_hold_until_v1(&bundle.state,*id),"executionRoot":claim.execution_root,"traceRoot":claim.trace_root,"outputRoot":claim.output_root,
            "captureDirectories":source.legacy_material.as_ref().map(|p|&p.capture_directories),"classArtifacts":source.legacy_material.as_ref().map(|p|&p.class_artifacts)});
        if !required{inventory.event("claimCapture",Some(*id),"notDue",facts,serde_json::Value::Null)?;continue;}
        if let Some(paths)=&source.legacy_material{
            for dir in &paths.capture_directories{
                let path=dir.join(format!("{id}.material"));
                let (status,observed)=match fs::symlink_metadata(&path){
                    Ok(meta)=>("located",serde_json::json!({"regularFile":meta.is_file(),"bytes":meta.len()})),
                    Err(e)=>("unavailable",serde_json::json!({"errorKind":format!("{:?}",e.kind()),"error":e.to_string()})),
                };
                inventory.event("candidateCaptureFile",Some(*id),status,serde_json::json!({"path":path}),observed)?;
            }
        }
        let check=(||->io::Result<Hash64>{
        let paths=source.legacy_material.as_ref().ok_or_else(|| unavailable(format!("missing original/foreign physical capture sources for {id}")))?;
        let class=state.class(&claim.class_id).ok_or_else(||invalid("missing retained claim class"))?;
        let carriage=store.get_checked(claim.class_id).map_err(unavailable)?.map(|row|{
            if row.artifact_root!=class.artifact_root || row.registered_daa!=class.registered_daa {return Err(invalid("retained class sidecar differs from native row"));}
            kaspa_consensus_core::palw_class_sync_v1::validate_class_declaration_v1(claim.class_id,class,state.class_semantics_v1(&claim.class_id),&row.carriage).map_err(invalid)
        }).transpose()?;
        let origin=body(db,state,claim.accepted_block)?;
        let actual=reader.read_capture(paths,params,state,*id,&origin,carriage.as_ref())?;
        if actual==Hash64::default(){return Err(invalid("missing authenticated capture"));}
        Ok(actual)
        })();
        let Some(actual)=inventory.inspect("claimCapture",Some(*id),facts,check,|actual|serde_json::json!({"verifiedCapture":actual}))? else {continue;};
        out.update(b"MISAKA/PALW/GC2/original-claim-capture/v1");out.update(id.as_byte_slice());
        out.update(claim.accepted_block.as_byte_slice());out.update(claim.trace_retention_daa.to_le_bytes());out.update(actual.as_byte_slice());
        count=count.checked_add(1).ok_or_else(||invalid("capture count overflow"))?;
    }
    // A held subject with no ordinary ClaimStateV2 needs its own material
    // codec. Its accounting row is insufficient to establish physical custody.
    let mut needs_capture=|class:&'static str,id:Hash64| -> io::Result<()> {
        if state.claim(&id).is_some(){return Ok(())}
        let required=palw_capture_owed_v1(state,params,id,daa);
        let result=if required && !verified_providers.contains(&id){Err(unavailable("no physical verifier for required legacy dependency"))}else{Ok(())};
        inventory.inspect(class,Some(id),serde_json::json!({"checkpointDaa":daa,"captureRequired":required,"originalClaimPresent":false,"incomeHoldUntil":state.material_income_hold_until_v1(&bundle.state,id),
            "openCourts":state.open_courts_of(&id),"daSessions":state.da_sessions_of(&id).count()}),result,
            |_|serde_json::json!({"verifiedProviderScope":verified_providers.contains(&id)}))?;
        Ok(())
    };
    for (_,v) in state.court_sessions_iter(){needs_capture("courtSession",v.claim)?;}
    for ((id,_),_) in state.da_sessions_iter(){needs_capture("daSession",*id)?;}
    if let Some(book)=state.material_monetary_ledger_v1(){
        for id in book.consumer_contracts.keys(){needs_capture("consumerContract",*id)?;}
        for id in book.claims.keys(){needs_capture("materialClaim",*id)?;}
        for id in book.material_income.values().filter_map(|m|m.root){needs_capture("materialIncome",id)?;}
    }
    for (id,v) in &state.exec_v2_state_v1().roots{needs_capture("execRoot",*id)?;needs_capture("execPrefix",v.prefix_claim)?;}
    for (_,v) in &state.exec_v2_state_v1().slices{needs_capture("execSlice",v.evidence_root)?;}
    Ok(count)
}
// Discovery never has a profile or an activation path. Both reads must use
// the same physical DB, archive, selected state and original journal checks.
#[derive(Clone, Copy)]
struct ReadScope<'a> {
    block: Hash64,
    activation_daa: u64,
    history: HistoryLimits,
    profile: Option<&'a Gc2Profile>,
}

#[cfg(feature = "private-integration-config")]
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FundingPoint {
    pub block: Hash64,
    pub activation_daa: u64,
    pub history: HistoryLimits,
}

#[cfg(feature = "private-integration-config")]
pub fn observe_funding(
    legacy: &Params, point: FundingPoint, sources: &[Source; 4],
    verify_journal: impl FnMut(usize, &Path, Hash64) -> io::Result<()>,
    verify_archive: impl FnMut(usize, &Path, Hash64, Hash64, u64, Hash64, &HistoryWork) -> io::Result<Hash64>,
    capture_reader: &mut impl CaptureReader,
    mut emit: impl FnMut(InventoryEvent) -> io::Result<()>,
) -> io::Result<Vec<AuditReport>> {
    let history = point.history;
    if !legacy.is_paid_devnet() || legacy.isolated_gc2_profile().is_some()
        || !legacy.palw_tb1_carriage.is_some_and(|r| r.reserved_control())
        || legacy.genesis.hash == point.block || point.block == Hash64::default()
        || point.activation_daa == 0 || point.activation_daa == u64::MAX
        || history.max_merge_groups < 2 || history.max_accepted_transactions == 0
        || history.max_parent_reads < history.max_merge_groups - 1 || history.max_parent_edges < history.max_parent_reads
    {
        return Err(invalid("invalid original W13 funding observation"));
    }
    let scope = ReadScope { block: point.block, activation_daa: point.activation_daa, history, profile: None };
    let (reports, common, failures) = read_originals(legacy, scope, sources, verify_journal, verify_archive, capture_reader, &mut emit)?;
    if common.is_none() || !complete_inventory(failures, reports.len(), false, false) {
        return Err(unavailable("incomplete or conflicting original W13 funding inventory"));
    }
    Ok(reports)
}

fn audit_one(
    legacy:&Params,scope:ReadScope<'_>,source:&Source,db:&Arc<DB>,
    verify_archive:&mut impl FnMut(&Path,Hash64,Hash64,u64,Hash64,&HistoryWork)->io::Result<Hash64>,
    capture_reader:&mut impl CaptureReader,inventory:&mut Inventory,
)->io::Result<(BootstrapCommitments,Hash64,AuditReport)> {
    let PalwConsensusMode::ConsensusV2(bundle)=&legacy.palw_consensus_mode else{return Err(invalid("missing PALW state rules"))};
    let meta=PruningMetaStores::new(db.clone(),Empty);
    if !meta.try_pruning_utxoset_stable_flag().map_err(unavailable)? || meta.import_session().map_err(unavailable)?.active.is_some(){
        return Err(unavailable("bootstrap source import is incomplete"));
    }
    let virt=CachedDbItem::<Arc<VirtualState>>::new(db.clone(),DatabaseStorePrefixes::VirtualState.into()).read().map_err(unavailable)?;
    let point=scope.block;
    if point!=virt.ghostdag_data.selected_parent || DbSelectedChainStore::new(db.clone(),Empty).get_tip().map_err(unavailable)?.1!=point
        || DbStatusesStore::new(db.clone(),Empty).get(point).map_err(unavailable)?!=BlockStatus::StatusUTXOValid {
        return Err(invalid("predecessor DB is not at the ordinarily accepted pinned sink"));
    }
    let store=DbPalwStateV2Store::new(db.clone(),Empty).with_uncertified_weightless(legacy.palw_uncertified_weightless)
        .with_canonical_work_daa(legacy.palw_canonical_work_daa()).with_native39_frontier_context_v1(legacy);
    let (at,state)=store.load_tip_cached(&bundle.state).map_err(unavailable)?.ok_or_else(||unavailable("missing native predecessor state"))?;
    let header_store=DbHeadersStore::new(db.clone(),Empty,Empty);
    let genesis=header_store.get_header(legacy.genesis.hash).map_err(unavailable)?;
    if genesis.hash!=legacy.genesis.hash || kaspa_consensus_core::hashing::header::hash(&genesis)!=legacy.genesis.hash {
        return Err(invalid("bootstrap DB has another predecessor genesis"));
    }
    let header=header_store.get_header(point).map_err(unavailable)?;
    let inner_root=state.state_root();
    if at!=point || state.last_point().map(|p|(p.block,p.daa_score,p.blue_score))!=Some((point,header.daa_score,header.blue_score))
        || kaspa_consensus_core::hashing::header::hash(&header)!=point || state.gc2_protocol_manifest()?.is_some()
        || header.daa_score>=scope.activation_daa || store.state_root_of(point).map_err(unavailable)?!=inner_root {
        return Err(invalid("bootstrap header, type, retained native root and original state differ"));
    }
    if let Some(activation) = scope.profile.and_then(|p|p.public_activation()) {
        state.check_public_court(legacy.palw_public_court)?;
        activation.check_bootstrap_state(&state)?;
        super::gc2_predecessor_court::audit(db, legacy, &state)?;
    }
    inventory.event("nativeSource",Some(point),"verified",serde_json::json!({"consensusDb":source.consensus_db,"daa":header.daa_score,"blue":header.blue_score}),
        serde_json::json!({"nativeInnerStateRoot":inner_root,"headerUtxoRoot":header.utxo_commitment,"headerEvmRoot":header.evm_commitment_root,
            "headerAcceptedIdRoot":header.accepted_id_merkle_root}))?;
    predecessor_entries(db,&state,inventory)?;
    let (pending_liabilities,collections,rows)=liabilities(&state,inventory)?;
    let mut material=Sha3_512::new().chain_update(b"MISAKA/PALW/GC2/retained-original-material/v1")
        .chain_update(point.as_byte_slice());
    let chain=kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(legacy.net.to_string().as_bytes(),Some(legacy.genesis.hash));
    let mut after=None;let mut retained=0u64;
    loop{
        let Some((originals,next))=inventory.inspect("qf1IndexPage",after,serde_json::json!({"checkpoint":point}),state.qf1_retained_original_page(after),
            |(list,next)|serde_json::json!({"rows":list.len(),"next":next}))? else{break;};
        for (claim,origin) in originals{
            let until=state.qf1_retention_end(claim);
            let clock=state.qf1_deadlines(claim);
            let close=if clock.is_none() {
                inventory.inspect("qf1LegacyOriginalBinding",Some(claim),serde_json::json!({"originalBlock":origin}),
                    legacy_close(db,&state,claim,origin,legacy), |id|serde_json::json!({"execClose":id}))?
            } else {state.qf1_source_close(claim)};
            let required=state.qf1_material_required_at_tip(claim);
            let facts=serde_json::json!({"checkpointDaa":header.daa_score,"originalBlock":origin,"execClose":close,"storedRetentionEnd":until,
                "acceptedDaa":clock.map(|r|r.accepted),"noticeUntil":clock.map(|r|r.notice_until),"hardUntil":clock.map(|r|r.hard_until),
                "materialUntilInclusive":clock.map(|r|r.material_until),"liabilityUntil":clock.map(|r|r.liability_until),
                "dueUnderOriginalClockOrUnsettledCourt":required.as_ref().ok(),"firstRefutation":state.qf1_first_refutation(claim).is_some(),
                "unresolvedHold":state.qf1_expired_hold(claim),"courtDecidingBlock":state.qf1_court_deciding_block(claim),
                "archiveDirectory":source.archive});
            let Some((until,close))=until.zip(close) else{
                inventory.inspect("qf1RetentionTerms",Some(claim),facts.clone(),Err::<(),_>(invalid("missing original retention end or EXEC close")),|_|serde_json::Value::Null)?;
                continue;
            };
            let need=inventory.inspect("qf1RetentionTerms",Some(claim),facts.clone(),required,|due|serde_json::json!({"required":due}))?;
            let original=inventory.inspect("qf1OriginalBody",Some(claim),serde_json::json!({"block":origin}),
                body(db,&state,origin),|block|serde_json::json!({"header":block.header.hash}))?;
            let closure=inventory.inspect("qf1ExecCloseBody",Some(claim),serde_json::json!({"block":close}),
                body(db,&state,close),|block|serde_json::json!({"header":block.header.hash}))?;
            let (Some(need),Some(original),Some(closure))=(need,original,closure) else {
                inventory.event("qf1Archive",Some(claim),"blocked",facts,serde_json::json!({"reason":"original source or terms did not open"}))?;continue;
            };
            let check=(||->io::Result<(u64,Option<Hash64>)>{
                let award=Moe2AwardSource::from_transactions(original.transactions.iter()).map_err(|e|invalid(e.reason()))?;
                if (award.reference.claim,award.reference.close)!=(claim,close){return Err(invalid("original material duty differs"));}
                if !need{return Ok((award.reference.slot,None));}
                verify_source_payload(db,&original)?;
                verify_source_payload(db,&closure)?;
                let work=HistoryWork::for_retention_audit_v1(chain.as_bytes(),&state,claim,&original,&closure)
                    .map_err(|e| match e {
                        kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1::Resource(why) => unavailable(format!("{why:?}")),
                        kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1::Decode(why) => invalid(why),
                    })?.ok_or_else(||unavailable("unavailable retained original opening"))?;
                let checked=verify_archive(&source.archive,legacy.genesis.hash,close,award.reference.slot,claim,&work)?;
                if checked==Hash64::default(){return Err(invalid("missing original material commitment"));}
                Ok((award.reference.slot,Some(checked)))
            })();
            let observed=inventory.inspect("qf1Archive",Some(claim),facts,check,|(slot,id)|serde_json::json!({"slot":slot,"archiveCommitment":id,"physicalBytesRequired":need}))?;
            let Some((slot,checked))=observed else{continue;};
            material.update(claim.as_byte_slice());material.update(origin.as_byte_slice());material.update(close.as_byte_slice());
            material.update(until.to_le_bytes());material.update(slot.to_le_bytes());
            if let Some(checked)=checked{material.update([1]);material.update(checked.as_byte_slice());}else{material.update([0]);}
            retained=retained.checked_add(1).ok_or_else(||invalid("retained original count overflow"))?;
        }
        match next{None=>break,Some(key) if after.is_none_or(|old|key>old)=>after=Some(key),_=>{inventory.inspect("qf1IndexPage",after,serde_json::Value::Null,Err::<(),_>(invalid("material cursor did not advance")),|_|serde_json::Value::Null)?;break;}}
    }
    material.update(retained.to_le_bytes());
    let capture_count = legacy_capture_inventory(db,source,legacy,&state,header.daa_score,capture_reader,&mut material,inventory)?;
    // Read the physical table, undo the actual virtual diff and compare the
    // independently rebuilt sink to both the saved multiset and its header.
    recovery::verify_utxos(db,legacy,&virt,&header)?;
    let utxo=header.utxo_commitment;
    let set=DbUtxoSetStore::new(db.clone(),Empty,DatabaseStorePrefixes::VirtualUtxoset.into());
    let reverse=virt.utxo_diff.as_reversed();
    let selected=(&set).compose(&reverse);
    state.check_moe3_maturity_utxos(legacy.genesis.hash,|outpoint|selected.get(&outpoint)).map_err(invalid)?;
    let evm=if point!=legacy.genesis.hash && legacy.is_evm_active(header.daa_score){
        DbEvmHeaderStore::new(db.clone(),Empty).get(point).map_err(unavailable)?.commitment_root()
    }else{Hash64::default()};
    if evm!=header.evm_commitment_root{return Err(invalid("bootstrap executed EVM commitment differs"))}
    let order=DbAcceptanceDataStore::new(db.clone(),Empty).with_gc2_acceptance_v1(point,scope.history,|groups|->io::Result<Hash64>{
        let mut digest=Sha3_512::new().chain_update(b"MISAKA/PALW/GC2/predecessor-acceptance/v1")
            .chain_update(point.as_byte_slice()).chain_update((groups.len() as u64).to_le_bytes());
        let mut ids=Vec::new();let mut seen=BTreeSet::new();let mut sources=BTreeSet::new();
        for group in groups {
            if !sources.insert(group.block_hash){return Err(invalid("duplicate bootstrap acceptance group"))}
            let body=body(db,&state,group.block_hash)?;
            digest.update(group.block_hash.as_byte_slice());digest.update((group.accepted_transactions.len() as u64).to_le_bytes());
            let mut previous=None;
            for entry in &group.accepted_transactions {
                if previous.is_some_and(|index|index>=entry.index_within_block) || !seen.insert(entry.transaction_id)
                    || body.transactions.get(entry.index_within_block as usize).map(|tx|tx.id())!=Some(entry.transaction_id) {
                    return Err(invalid("bootstrap accepted tx or source position differs"));
                }
                previous=Some(entry.index_within_block);ids.push(entry.transaction_id);
                digest.update(entry.index_within_block.to_le_bytes());digest.update(entry.transaction_id.as_byte_slice());
            }
        }
        let parent=groups.first().ok_or_else(||invalid("missing bootstrap effective parent"))?.block_hash;
        let parent=header_store.get_header(parent).map_err(unavailable)?;
        if kaspa_consensus_core::merkle::chained_accepted_id_root(parent.accepted_id_merkle_root,ids)!=header.accepted_id_merkle_root{
            return Err(invalid("predecessor acceptance does not open header acceptance root"));
        }
        Ok(Hash64::from_bytes(digest.finalize().into()))
    }).map_err(unavailable)??;
    let commitments=BootstrapCommitments{block:point,daa_score:header.daa_score,blue_score:header.blue_score,
        palw_state:kaspa_consensus_core::palw_fork_choice_rule_e_leaf_v3::palw_committed_state_root_v2(&state,legacy),
        utxo_state:utxo,evm_state:evm,effective_order:order,certified_index:CertifiedCreditIndex::default().root().map_err(|e|invalid(format!("{e:?}")))?,
        pending_liabilities,retained_material:Hash64::from_bytes(material.finalize().into()),legacy_identity:legacy.consensus_identity_id(),
        legacy_schedule:legacy.consensus_schedule_id()};
    let report=AuditReport{
        #[cfg(feature = "private-integration-config")]
        observed: commitments,
        timestamp_ms:header.timestamp,point,daa:header.daa_score,blue:header.blue_score,palw:commitments.palw_state,utxo,evm,effective_order:order,
        certified_index:commitments.certified_index,pending_liabilities,retained_material:commitments.retained_material,
        retained_originals:retained,retained_claim_captures:capture_count,state_collections:collections,state_rows:rows};
    Ok((commitments,inner_root,report))
}

fn read_originals(
    legacy: &Params, scope: ReadScope<'_>, sources: &[Source; 4],
    mut verify_journal: impl FnMut(usize, &Path, Hash64) -> io::Result<()>,
    mut verify_archive: impl FnMut(usize, &Path, Hash64, Hash64, u64, Hash64, &HistoryWork) -> io::Result<Hash64>,
    capture_reader: &mut impl CaptureReader,
    emit: &mut impl FnMut(InventoryEvent) -> io::Result<()>,
) -> io::Result<(Vec<AuditReport>, Option<(BootstrapCommitments, Hash64)>, u64)> {
    let point=scope.block;
    let mut physical=BTreeSet::new();
    let mut journals=BTreeSet::new();
    let mut common=None;
    let mut reports=Vec::with_capacity(4);
    let mut failures=0u64;
    for (index,source) in sources.iter().enumerate(){
        let mut log=Inventory{database:index+1,failures:0,emit:&mut *emit};
        let journal=verify_journal(index,&source.journal,point);
        let journal=(||->io::Result<()>{
            if source.journal.canonicalize()?!=source.journal || !journals.insert(source.journal.clone()){
                return Err(invalid("duplicate or noncanonical original journal"));
            }
            journal
        })();
        log.inspect("signingJournal",Some(point),serde_json::json!({"path":source.journal}),journal,|_|serde_json::Value::Null)?;
        let database=(||->io::Result<Arc<DB>>{
            let path=source.consensus_db.canonicalize()?;
            if path!=source.consensus_db{return Err(invalid("predecessor DB path is not canonical"));}
            let mut identity=Vec::new();fs::File::open(path.join("IDENTITY"))?.take(257).read_to_end(&mut identity)?;
            if identity.is_empty()||identity.len()>256||!physical.insert(identity){return Err(invalid("duplicate or absent native RocksDB identity"));}
            let guard=kaspa_utils::fd_budget::acquire_guard(32).map_err(unavailable)?;
            let mut options=rocksdb::Options::default();options.set_max_open_files(32);
            let inner=rocksdb::DBWithThreadMode::<rocksdb::MultiThreaded>::open_for_read_only(&options,&path,false).map_err(unavailable)?;
            Ok(Arc::new(DB::new(inner,guard)))
        })();
        if let Some(db)=log.inspect("predecessorDatabase",Some(point),serde_json::json!({"path":source.consensus_db}),database,|_|serde_json::Value::Null)?{
            let result=audit_one(legacy,scope,source,&db,
                &mut |dir,genesis,close,slot,claim,work|verify_archive(index,dir,genesis,close,slot,claim,work),capture_reader,&mut log);
            let result=log.inspect("executedCheckpoint",Some(point),serde_json::json!({"path":source.consensus_db}),result,
                |(_,_,r)|serde_json::json!({"palwRoot":r.palw,"utxoRoot":r.utxo,"evmRoot":r.evm,"effectiveOrder":r.effective_order,
                    "certifiedIndex":r.certified_index,"pendingLiabilities":r.pending_liabilities}))?;
            if let Some((actual,inner,report))=result && log.failures==0{
                let matched=checkpoint_matches(common, actual, inner);
                let equality=if matched{Ok(())}else{Err(invalid("complete predecessor inventories or execution roots disagree"))};
                log.inspect("fourDatabaseComparison",Some(point),serde_json::json!({"retainedMaterial":report.retained_material,
                    "materialOriginals":report.retained_originals,"claimCaptures":report.retained_claim_captures}),
                    equality,|_|serde_json::json!({"matchesPinnedBootstrap":scope.profile.is_some_and(|p|actual==p.manifest().bootstrap)}))?;
                if matched{common=Some((actual,inner));reports.push(report);}
            }
        }
        log.event("databaseComplete",Some(point),if log.failures==0{"complete"}else{"incomplete"},serde_json::Value::Null,
            serde_json::json!({"failures":log.failures}))?;
        failures=failures.checked_add(log.failures).ok_or_else(||invalid("inventory failure count overflow"))?;
    }
    Ok((reports, common, failures))
}

/// The private node supplies its existing signed-journal and provider archive
/// readers. A supplied digest or deserialized report cannot install a proof.
pub fn audit_four(
    legacy:&Params,profile:Gc2Profile,sources:&[Source;4],activate:bool,
    mut verify_journal:impl FnMut(usize,&Path,Hash64)->io::Result<()>,
    mut verify_archive:impl FnMut(&Path,Hash64,Hash64,u64,Hash64,&HistoryWork)->io::Result<Hash64>,
    mut capture_reader:impl CaptureReader,
)->io::Result<Vec<AuditReport>> {
    audit_four_with_inventory(legacy,profile,sources,activate,&mut verify_journal,
        |_,directory,genesis,close,slot,claim,work|verify_archive(directory,genesis,close,slot,claim,work),&mut capture_reader,|_|Ok(()))
}
/// Every independent journal, database and material is visited. An incomplete
/// comparison never produces or installs a bootstrap capability.
pub fn audit_four_with_inventory(
    legacy:&Params,profile:Gc2Profile,sources:&[Source;4],activate:bool,
    verify_journal:impl FnMut(usize,&Path,Hash64)->io::Result<()>,
    verify_archive:impl FnMut(usize,&Path,Hash64,Hash64,u64,Hash64,&HistoryWork)->io::Result<Hash64>,
    capture_reader:&mut impl CaptureReader,
    emit:impl FnMut(InventoryEvent)->io::Result<()>,
)->io::Result<Vec<AuditReport>> {
    audit_with_adoption(legacy,profile,sources,activate,None,verify_journal,verify_archive,capture_reader,emit)
}

pub fn audit_with_adoption(
    legacy:&Params,profile:Gc2Profile,sources:&[Source;4],activate:bool,adoption:Option<&Adoption>,
    verify_journal:impl FnMut(usize,&Path,Hash64)->io::Result<()>,
    verify_archive:impl FnMut(usize,&Path,Hash64,Hash64,u64,Hash64,&HistoryWork)->io::Result<Hash64>,
    capture_reader:&mut impl CaptureReader,
    emit:impl FnMut(InventoryEvent)->io::Result<()>,
)->io::Result<Vec<AuditReport>> {
    audit_with_installed_profile(legacy,None,profile,sources,activate,adoption,verify_journal,verify_archive,capture_reader,emit)
}

/// The isolated launcher retains its exact predecessor and installs the
/// prospective configuration from the same pinned manifest before audit.
pub fn audit_with_installed_profile(
    legacy:&Params,installed_params:Option<&Params>,profile:Gc2Profile,sources:&[Source;4],activate:bool,adoption:Option<&Adoption>,
    verify_journal:impl FnMut(usize,&Path,Hash64)->io::Result<()>,
    verify_archive:impl FnMut(usize,&Path,Hash64,Hash64,u64,Hash64,&HistoryWork)->io::Result<Hash64>,
    capture_reader:&mut impl CaptureReader,
    emit:impl FnMut(InventoryEvent)->io::Result<()>,
)->io::Result<Vec<AuditReport>> {
    audit_with_pinned_export(legacy, installed_params, profile, sources, activate, adoption, None,
        verify_journal, verify_archive, capture_reader, emit)
}

// An armed network may inspect a separately pinned export without installing
// VERIFIED. The ordinary import and activation paths always use check_input.
pub fn audit_with_pinned_export(
    legacy:&Params,installed_params:Option<&Params>,profile:Gc2Profile,sources:&[Source;4],activate:bool,adoption:Option<&Adoption>,
    export: Option<&recovery::Export>,
    verify_journal:impl FnMut(usize,&Path,Hash64)->io::Result<()>,
    verify_archive:impl FnMut(usize,&Path,Hash64,Hash64,u64,Hash64,&HistoryWork)->io::Result<Hash64>,
    capture_reader:&mut impl CaptureReader,
    mut emit:impl FnMut(InventoryEvent)->io::Result<()>,
)->io::Result<Vec<AuditReport>> {
    if export.is_some() && (activate || adoption.is_some() || installed_params.is_none()) {
        return Err(invalid("pinned export requires an isolated read-only v1 audit with installed settings"));
    }
    let recovery = adoption.map(|policy|policy.generation(legacy, profile,sources)).transpose()?.flatten();
    let (current, installed_profile) = if let Some(params) = installed_params {
        let installed = params.isolated_gc2_profile().ok_or_else(|| invalid("missing installed isolated profile"))?;
        if !params.is_paid_devnet() || params.net != legacy.net || params.genesis.hash != legacy.genesis.hash
            || legacy.isolated_gc2_profile().is_some() || installed.public_activation_id().is_some()
            || installed.id() != profile.id()
            || Gc2Profile::adopt(legacy, *installed.manifest()).ok() != Some(profile)
        {
            return Err(invalid("GC2 installed configuration does not descend from the audited predecessor"));
        }
        (params, installed)
    } else { (legacy, profile) };
    if let Some(generation) = recovery.as_ref()
        && (installed_params.is_some() || profile.public_activation_id().is_some())
    {
        generation.check_config(current, installed_profile)?;
    }
    let pending = export.map(|e| e.original(current, installed_profile, sources).map(|origin| (e, origin))).transpose()?;
    let anchor = if pending.is_some() {
        None
    } else {
        trust::check_input(current, adoption.and_then(|a|a.trust.as_ref()), installed_profile, recovery.is_some())?
    };
    let clock = adoption.map(|policy| policy.validate(legacy, profile)).transpose()?;
    if let Some(generation) = recovery.as_ref() {
        emit(InventoryEvent{version:1,database:0,class:"recoveryInventory",subject:Some(generation.block()),
            status:"pendingNativeRestore",source:serde_json::json!({"manifestSha256":generation.pin}),
            observed:serde_json::json!({"logicalBytes":generation.bytes,"pagesVerified":false,"active":false})})?;
    }
    if activate && profile.public_activation_id().is_some() && adoption.is_none() {
        return Err(invalid("public GC2 operation requires a pinned predecessor (v2) or recovery generation (v3)"));
    }
    // Public callers pass the installed prospective configuration. Its exact
    // validated historical preimage is retained by the normal override parser;
    // clearing selected fields here would invent a different predecessor.
    let legacy = if let Some(activation) = profile.public_activation() {
        activation.validate_current(legacy).map_err(|why| invalid(format!("{why:?}")))?;
        if legacy.isolated_gc2_profile() != Some(profile) {
            return Err(invalid("public bootstrap profile differs from the installed capability"));
        }
        legacy.verified_public_bootstrap_predecessor(profile).map_err(invalid)?
    } else {
        if !legacy.is_paid_devnet() || legacy.isolated_gc2_profile().is_some() || profile.manifest().version!=2 {
            return Err(invalid("four-DB predecessor audit requires original paid parameters or a validated public activation"));
        }
        legacy
    };
    let point=profile.manifest().bootstrap.block;
    let scope = ReadScope { block: point, activation_daa: profile.manifest().activation_daa,
        history: profile.manifest().history, profile: Some(&profile) };
    let (reports, common, failures) = read_originals(legacy, scope, sources, verify_journal, verify_archive, capture_reader, &mut emit)?;
    let pinned=common.is_some_and(|(observed,_)|observed==profile.manifest().bootstrap);
    // A public descriptor already commits exact roots. Even its audit-only
    // command must fail on a different checkpoint; isolated inventory discovery
    // keeps its existing read-only, unpinned report behavior.
    let require_pinned=activate || pending.is_some() || profile.public_activation_id().is_some();
    let complete=complete_inventory(failures,reports.len(),require_pinned,pinned);
    let window = if let (Some(policy), Some(start)) = (adoption, clock) {
        if !complete || !pinned { return Err(unavailable("GC2 adopted checkpoint lacks a complete matching inventory")); }
        let timestamp = reports.first().ok_or_else(|| unavailable("GC2 checkpoint header missing"))?.timestamp_ms;
        if reports.iter().any(|r| r.timestamp_ms != timestamp) { return Err(invalid("checkpoint timestamps disagree")); }
        let origin = recovery.as_ref().map_or(timestamp, |generation|generation.timestamp());
        if origin < timestamp {return Err(invalid("GC2 recovery predates the audited predecessor"));}
        if anchor.as_ref().is_some_and(|g| g.is_held()) {
            Some(policy.window(origin, start, true)?)
        } else {
            Some(policy.bind(origin, start)?)
        }
    } else { None };
    emit(InventoryEvent{version:1,database:0,class:"inventoryComplete",subject:Some(point),status:if complete{"complete"}else{"incomplete"},
        source:serde_json::json!({"profile":profile.id(),"requestedActivation":activate,"pinnedBootstrapRequired":require_pinned}),observed:serde_json::json!({"failures":failures,
            "completeMatchingDatabases":reports.len(),"matchesPinnedBootstrap":pinned,
            "scope":"predecessor","requiresSeparateNativeRecovery":recovery.is_some()})})?;
    if !complete_inventory(failures,reports.len(),false,pinned){return Err(unavailable(format!("four-database inventory incomplete: {failures} failed checks; {} complete matching databases",reports.len())));}
    if require_pinned && !pinned{return Err(invalid("four complete audits disagree with the operator-pinned bootstrap"));}
    if let Some((export, original)) = pending {
        let block = original.anchor.block;
        let digest = export.write_candidate(current, installed_profile, Some(original))?;
        emit(InventoryEvent { version: 1, database: 0, class: "recoveryExport", subject: Some(block),
            status: "candidateOnly", source: serde_json::json!({"profile": installed_profile.id()}),
            observed: serde_json::json!({"manifestSha256": digest, "active": false}) })?;
        return Ok(reports);
    }
    if activate{
        if !complete{return Err(invalid("four complete audits disagree with the operator-pinned bootstrap"));}
        let report=reports.first().ok_or_else(||unavailable("audited bootstrap summary unavailable"))?;
        let (commitments,inner_root)=common.ok_or_else(||unavailable("missing audited predecessor roots"))?;
        let proof=VerifiedBootstrapV1{
            profile:profile.id(), public_activation:profile.public_activation_id(), commitments, inner_root,
            window, anchor, recovery, legacy:Arc::new(legacy.clone()), retained_originals:report.retained_originals,
            retained_claim_captures:report.retained_claim_captures,
        };
        if let Err(duplicate) = VERIFIED.set(proof) && (duplicate.window.is_some() || installed(profile)?.inner_root_v1()!=inner_root) {
            return Err(invalid("cannot change the audited root or renew a GC2 adoption in process"));
        }
    }
    Ok(reports)
}


fn checkpoint_matches(
    common: Option<(BootstrapCommitments, Hash64)>, observed: BootstrapCommitments, inner: Hash64,
) -> bool {
    common.is_none_or(|prior| prior == (observed, inner))
}

fn complete_inventory(failures:u64,matching_databases:usize,activate:bool,pinned:bool)->bool {
    failures==0 && matching_databases==4 && (!activate || pinned)
}

#[cfg(test)]
mod inventory_tests{
    use super::*;
    #[cfg(feature = "private-integration-config")]
    #[test]
    fn funding_selector_never_accepts_an_observed_root_or_activation_argument() {
        let mut request = serde_json::json!({"block":Hash64::from_u64_word(10), "activation_daa":50,
            "history":{"max_merge_groups":2,"max_accepted_transactions":20,"max_parent_reads":6,"max_parent_edges":7}});
        let point: FundingPoint = serde_json::from_value(request.clone()).unwrap();
        assert_eq!(point.activation_daa, 50);
        for key in ["bootstrap","palw_state","utxo_state","sources","activate","export","adoption"] {
            request[key] = serde_json::json!(true);
            assert!(serde_json::from_value::<FundingPoint>(request.clone()).is_err());
            request.as_object_mut().unwrap().remove(key);
        }
    }

    #[test]
    fn independent_missing_resources_and_dbs_survive_the_first_failure(){
        let mut events=Vec::new();
        for db in 1..=4{
            let mut emit=|e|{events.push(e);Ok(())};
            let mut log=Inventory{database:db,failures:0,emit:&mut emit};
            for class in ["qf1OriginalBody","qf1ExecCloseBody"]{
                assert!(log.inspect(class,Some(Hash64::from_u64_word(db as u64)),serde_json::Value::Null,
                    Err::<(),_>(io::ErrorKind::NotFound.into()),|_|serde_json::Value::Null).unwrap().is_none());
            }
            assert_eq!(log.inspect("claimCapture",None,serde_json::Value::Null,Ok(2u32),|n|serde_json::json!({"bytes":n})).unwrap(),Some(2));
            assert_eq!(log.failures,2);
        }
        assert_eq!(events.iter().filter(|e|e.status=="missing").count(),8);
        assert_eq!(events.iter().filter(|e|e.status=="verified").count(),4);
        assert!(!complete_inventory(1,4,true,true));
        assert!(!complete_inventory(0,3,true,true));
        assert!(!complete_inventory(0,4,true,false));
        assert!(complete_inventory(0,4,false,false));
        assert!(complete_inventory(0,4,true,true));
    }
    #[test]
    fn purpose_entries_and_large_canonical_preimages_remain_separately_recoverable(){
        use kaspa_consensus_core::{palw_bmr1::{Source,Lot,Purpose},palw_state_v2::PalwBondKeyV2,tx::TransactionOutpoint};
        let h=Hash64::from_u64_word;
        let funding=PalwBondKeyV2(TransactionOutpoint::new(h(71),5));
        let source=Source{funding,owner:h(72),reserved:91,sequence:7};
        let lot=Lot{funding,owner:h(72),index:8,model:h(73),purpose:Purpose::Panel,remaining:70,liability_until:Some(307),held:true,sequence:3};
        let mut source_key=vec![b'F'];source_key.extend_from_slice(h(71).as_byte_slice());source_key.extend_from_slice(&5u32.to_be_bytes());
        let mut lot_key=source_key.clone();lot_key[0]=b'L';lot_key.extend_from_slice(&8u64.to_be_bytes());
        let state=PalwChainStateV2::genesis();
        let (_,facts)=state.predecessor_bmr1_row_v1(212,&source_key,&borsh::to_vec(&source).unwrap()).unwrap().unwrap();
        assert_eq!(facts["reservedSompi"],91);assert_eq!(facts["sequence"],7);
        let bytes=borsh::to_vec(&lot).unwrap();
        let (_,facts)=state.predecessor_bmr1_row_v1(212,&lot_key,&bytes).unwrap().unwrap();
        assert_eq!(facts["purpose"],"Panel");assert_eq!(facts["remainingSompi"],70);assert_eq!(facts["liabilityUntil"],307);
        lot_key[2]^=1;assert!(state.predecessor_bmr1_row_v1(212,&lot_key,&bytes).is_err());
        let bytes=vec![0xD3;9001];let mut restored=Vec::new();let mut offsets=Vec::new();
        let mut emit=|event:InventoryEvent|{
            let hex=event.observed["hex"].as_str().unwrap();
            assert!(hex.len()<=8192);
            let mut part=vec![0;hex.len()/2];faster_hex::hex_decode(hex.as_bytes(),&mut part).unwrap();
            offsets.push(event.source["byteOffset"].as_u64().unwrap());restored.extend_from_slice(&part);Ok(())
        };
        canonical_fragments(&mut Inventory{database:1,failures:0,emit:&mut emit},h(4),"test","value",&bytes).unwrap();
        assert_eq!(offsets,vec![0,4096,8192]);assert_eq!(restored,bytes);
    }
    #[test]
    fn reporting_native_collections_preserves_the_existing_liability_commitment(){
        let state=PalwChainStateV2::genesis();
        let mut original=Writer(Sha3_512::new().chain_update(b"MISAKA/PALW/GC2/legacy-obligations/v1"));
        let (scalars,_)=state.visit_direct_state_root_collections_v1(|label,index,count,emit|{
            original.write_all(&(label.len() as u64).to_le_bytes())?;original.write_all(label)?;
            original.write_all(&(index as u64).to_le_bytes())?;original.write_all(&count.to_le_bytes())?;emit(&mut original)
        }).unwrap();
        original.write_all(&(scalars.len() as u64).to_le_bytes()).unwrap();original.write_all(&scalars).unwrap();
        let mut events=Vec::new();let mut emit=|e|{events.push(e);Ok(())};
        let (digest,tables,_)=liabilities(&state,&mut Inventory{database:1,failures:0,emit:&mut emit}).unwrap();
        assert_eq!(digest,Hash64::from_bytes(original.0.finalize().into()));
        assert_eq!(tables as usize,events.len());
        assert!(events.iter().all(|e|e.observed.get("canonicalBytesSha3_512").is_some()));
    }
}
