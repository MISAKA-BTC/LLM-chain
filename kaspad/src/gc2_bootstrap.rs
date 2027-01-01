//! Native bootstrap reader shared by normal public and isolated nodes. Inputs contain paths and content pins.
//! Actual bytes are read from each of the four predecessor DB and journal directories.
use kaspa_consensus::model::stores::gc2_bootstrap::{self,AuditReport,InventoryEvent,Source};
use kaspa_consensus_core::{Hash64,config::{params::Params,gc2_input::{read_pinned_bytes,sha256_reader}},
    palw_gc2::profile::Gc2Profile};
use misaka_palw_remote::tb1_exposure::exec_input::opening_journal::provider_archive::ProviderArchiveV1;
use serde::Deserialize;
pub(crate) use gc2_bootstrap::trust::require_local_issuer;
use std::{cell::RefCell,io::Write};
use std::{collections::{BTreeMap,BTreeSet},fs,io,path::{Component,Path,PathBuf}};

#[derive(Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
struct Inputs {
    #[serde(default)] adoption: Option<gc2_bootstrap::Adoption>,
    #[serde(default)] export:Option<gc2_bootstrap::recovery::Export>,
    #[serde(default)] inventory_report:Option<PathBuf>,
    version:u16, journal_baseline:PathBuf,journal_baseline_sha256:String,sources:[Source;4],
}
#[derive(Deserialize)]
#[serde(rename_all="camelCase")]
struct Baseline {checkpoint:Point,verified_peers:usize,journals:BTreeMap<String,Vec<Entry>>}
#[derive(Deserialize)]
struct Point {block:Hash64,genesis:Hash64,params:String,schedule:String}
impl Point {
    fn matches_predecessor(&self, block: Hash64, legacy: &Params) -> bool {
        self.block == block && self.genesis == legacy.genesis.hash
            && self.params == legacy.consensus_params_id().to_string()
            && self.schedule == legacy.consensus_schedule_id().to_string()
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {path:PathBuf,bytes:u64,sha256:String}
fn bad(why:impl ToString)->io::Error{io::Error::new(io::ErrorKind::InvalidData,why.to_string())}
fn visit(root:&Path,dir:&Path,seen:&mut BTreeSet<PathBuf>)->io::Result<()>{
    for entry in fs::read_dir(dir)?{
        let entry=entry?;let ty=entry.file_type()?;let path=entry.path();
        if ty.is_dir(){visit(root,&path,seen)?}else if ty.is_file(){
            let rel=path.strip_prefix(root).map_err(bad)?;
            if !seen.insert(rel.to_owned()){return Err(bad("duplicate journal path"))}
        }else{return Err(bad("source journal contains a link or unsupported file"))}
    }
    Ok(())
}
#[cfg(test)]
fn verify_journal(root:&Path,rows:&[Entry])->io::Result<()>{
    journal_files(root,rows,|_,_,_|Ok(()))
}
fn journal_files(root:&Path,rows:&[Entry],mut emit:impl FnMut(&Path,&'static str,serde_json::Value)->io::Result<()>)->io::Result<()>{
    let mut failures=0usize;
    let mut files=BTreeSet::new();
    let scan=root.canonicalize().and_then(|p|if p==root{visit(root,root,&mut files)}else{Err(bad("noncanonical journal root"))});
    if let Err(e)=scan{failures+=1;emit(root,"unavailable",serde_json::json!({"error":e.to_string()}))?;}
    if rows.is_empty(){return Err(bad("original baseline has no signing journal files"));}
    let mut expected=BTreeSet::new();
    for row in rows{
        let safe=row.path.components().all(|p|matches!(p,Component::Normal(_))) && !row.path.as_os_str().is_empty();
        let check=(||->io::Result<(u64,String)>{
            if !safe || !expected.insert(row.path.clone()){return Err(bad("invalid or duplicate original journal path"));}
            files.remove(&row.path);
            let path=root.join(&row.path);
            if path.canonicalize()?!=path{return Err(bad("original journal file is noncanonical"));}
            let file=fs::File::open(&path)?;let meta=file.metadata()?;
            if !meta.is_file(){return Err(bad("journal member is not a regular file"));}
            Ok((meta.len(),sha256_reader(file)?))
        })();
        let (status,observed)=match check{
            Ok((size,digest))=>{
                let ok=size==row.bytes && digest==row.sha256;
                (if ok{"verified"}else{"invalid"},serde_json::json!({"bytes":size,"sha256":digest}))
            }
            Err(e)=>(if e.kind()==io::ErrorKind::NotFound{"missing"}else{"unavailable"},serde_json::json!({"error":e.to_string()})),
        };
        if status!="verified"{failures+=1;}
        emit(&row.path,status,serde_json::json!({"expectedBytes":row.bytes,"expectedSha256":row.sha256,"observed":observed}))?;
    }
    for extra in files{failures+=1;emit(&extra,"unexpected",serde_json::Value::Null)?;}
    if failures==0{Ok(())}else{Err(bad(format!("{failures} original journal checks failed")))}
}
/// New files only. Without a named destination the existing aggregate JSON stays
/// on stdout and the versioned per-obligation stream goes to stderr.
enum Output{File(fs::File),Stderr(io::Stderr)}
impl Output{
    fn emit(&mut self,event:&InventoryEvent)->io::Result<()>{
        let dest:&mut dyn Write=match self{Self::File(f)=>f,Self::Stderr(s)=>s};
        serde_json::to_writer(&mut *dest,event)?;dest.write_all(b"\n")?;
        if matches!(event.class,"inventoryComplete"|"recoveryExport"){dest.flush()?;if let Self::File(f)=self{f.sync_all()?;}}
        Ok(())
    }
}
fn check_inventory_version(version:u16, post:Option<bool>, export:bool, activate:bool) -> Result<(),String> {
    if !matches!((version,post),(1,None)|(2,Some(false))|(3,Some(true))) {
        return Err("GC2 inventory v1 is original, v2 requires predecessor adoption, v3 requires pinned recovery".into());
    }
    if export && (activate || version!=1) {
        return Err("generation export requires a read-only v1 inventory".into());
    }
    Ok(())
}

// Shared by both launchers, populated only by an in-process activating audit.
// This list is not a trust anchor. It can only veto deletion or reuse.
static AUDIT_PATHS: std::sync::OnceLock<Vec<PathBuf>> = std::sync::OnceLock::new();

mod custody;

pub(crate) fn validate_custody_paths(
    params: &Params, args: &crate::args::Args, db: &Path, network: &Path, standby: Option<&Path>, transfer: Option<[PathBuf; 3]>,
) -> io::Result<()> {
    // A reset, resync or schema upgrade can remove a journal even on a
    // network without a bootstrap activation or a pinned generation.
    let mut paths = AUDIT_PATHS.get().cloned().unwrap_or_default();
    paths.extend(["palw-panel", "palw-retention", "palw-redemptions"].map(|dir| network.join(dir)));
    let (providers, _, _) = misaka_palw_remote::transport::split_verifier_evidence_sources_v1(
        args.palw_evidence_provider_dir.as_deref().unwrap_or(""));
    paths.extend(providers);
    paths.extend(standby.map(Path::to_owned));
    paths.extend(transfer.into_iter().flatten());
    paths.extend([
        args.palw_tb1_duty_transfer.as_deref(),
        args.palw_tb1_holder_dir.as_deref(),
        args.palw_tb1_enroll_dir.as_deref(),
        args.palw_court_worker_dir.as_deref(),
        args.palw_kernel_export_dir.as_deref(),
        args.palw_kernel_relay_dir.as_deref(),
        args.palw_redemption_auth_dir.as_deref(),
        args.palw_canonical_capture_dir.as_deref(),
        args.palw_host_ledger_dir.as_deref(),
        #[cfg(feature = "private-integration-config")]
        args.private_extra_tb1_holder_dir.as_deref(),
    ].into_iter().flatten().map(PathBuf::from));
    for root in [
        args.palw_tb1_holder_dir.as_deref(),
        #[cfg(feature = "private-integration-config")]
        args.private_extra_tb1_holder_dir.as_deref(),
    ].into_iter().flatten() {
        custody::worker_paths(Path::new(root), &mut paths)?;
    }
    if let Some(wal) = args.rocksdb_wal_dir.as_deref() {
        gc2_bootstrap::recovery::check_managed_paths(params, Path::new(wal), &paths)?;
    }
    gc2_bootstrap::recovery::check_managed_paths(params, db, &paths)?;
    gc2_bootstrap::recovery::check_managed_paths(params, &network.join(kaspa_utils::storage_budget::STORAGE_TMP_DIR), &paths)
}

pub fn audit(
    configured:&Params,profile:Gc2Profile,path:&Path,pin:&str,activate:bool,
)->Result<Vec<AuditReport>,String>{
    audit_with_installed_profile(configured, None, profile, path, pin, activate)
}

pub fn audit_with_installed_profile(
    configured: &Params, installed: Option<&Params>, profile: Gc2Profile, path: &Path, pin: &str, activate: bool,
) -> Result<Vec<AuditReport>, String> {
    read_sources(configured, Target::Profile { installed, profile: &profile, activate }, path, pin)
}

enum Target<'a> {
    Profile { installed: Option<&'a Params>, profile: &'a Gc2Profile, activate: bool },
    #[cfg(feature = "private-integration-config")]
    Funding(gc2_bootstrap::FundingPoint),
}

/// A fresh W13 predecessor has no signed P2 inventory to compare yet. Never
/// allow activation, adoption, or export through this original-only read.
#[cfg(feature = "private-integration-config")]
pub fn observe_funding(configured: &Params, selection: &Path, digest: &str, sources: &Path, pin: &str)
    -> Result<Vec<AuditReport>, String>
{
    let raw = read_pinned_bytes(selection, digest, 4096)?;
    let target = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
    read_sources(configured, Target::Funding(target), sources, pin)
}

fn read_sources(configured: &Params, target: Target<'_>, path: &Path, pin: &str) -> Result<Vec<AuditReport>, String> {
    let (legacy, point, activate) = match &target {
        Target::Profile { profile, activate, .. } => {
            let legacy = if let Some(activation) = profile.public_activation() {
                activation.validate_current(configured).map_err(|why| format!("invalid public bootstrap configuration: {why:?}"))?;
                configured.public_gc2_predecessor().ok_or("missing exact public predecessor")?
            } else { configured };
            (legacy, profile.manifest().bootstrap.block, *activate)
        }
        #[cfg(feature = "private-integration-config")]
        Target::Funding(request) => (configured, request.block, false),
    };
    let raw=read_pinned_bytes(path,pin,128<<10)?;
    let input:Inputs=serde_json::from_slice(&raw).map_err(|e|e.to_string())?;
    check_inventory_version(input.version,input.adoption.as_ref().map(|a|a.post_activation()),input.export.is_some(),activate)?;
    #[cfg(feature = "private-integration-config")]
    if matches!(&target, Target::Funding(_)) && (input.version != 1 || input.export.is_some() || input.inventory_report.is_some()) {
        return Err("funding inspection requires original v1 sources without export or report destinations".into());
    }
    let output=RefCell::new(match &input.inventory_report{
        Some(path)=>Output::File(fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(|e|format!("create inventory report {}: {e}",path.display()))?),
        None=>Output::Stderr(io::stderr()),
    });
    let prior=(||->Result<Baseline,String>{
        let raw=read_pinned_bytes(&input.journal_baseline,&input.journal_baseline_sha256,64<<20)?;
        let prior:Baseline=serde_json::from_slice(&raw).map_err(|e|e.to_string())?;
        if prior.verified_peers!=4 || prior.journals.len()!=4 || !prior.checkpoint.matches_predecessor(point, legacy){
            return Err("signing journal baseline differs from original four-DB checkpoint/schedule".into());
        }
        Ok(prior)
    })();
    let chain=kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(legacy.net.to_string().as_bytes(),Some(legacy.genesis.hash));
    let pinned_export = input.export.as_ref().filter(|export| export.pinned_origin());
    let journal = |index: usize, dir: &Path, checkpoint: Hash64| {
        let prior=prior.as_ref().map_err(bad)?;
        let entries=prior.journals.get(&(index+1).to_string()).ok_or_else(||bad("original journal inventory missing"))?;
        journal_files(dir,entries,|path,status,observed|output.borrow_mut().emit(&InventoryEvent{
            version:1,database:index+1,class:"journalMember",subject:Some(checkpoint),status,
            source:serde_json::json!({"directory":dir,"member":path}),observed}))
    };
    let archive = |index: usize, dir: &Path, genesis: Hash64, close: Hash64, slot: u64, claim: Hash64,
                   work: &kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::HistoryWork| {
        let mut record=|class,status,source,observed|output.borrow_mut().emit(&InventoryEvent{version:1,database:index+1,class,subject:Some(claim),status,source,observed});
        for (class,name) in [("qf1OpeningJournal",Some(format!("original-{claim}.jsonl"))),
            ("qf1OpeningTiles",work.local_cache_until.map(|_|format!("original-{claim}.tiles")))]{
            let Some(name)=name else{continue;};
            let path=dir.join(name);
            let (status,found)=match fs::symlink_metadata(&path){
                Ok(m)=>("located",serde_json::json!({"bytes":m.len(),"regularFile":m.is_file()})),
                Err(e)=>(if e.kind()==io::ErrorKind::NotFound{"missing"}else{"unavailable"},serde_json::json!({"error":e.to_string()}))
            };
            record(class,status,serde_json::json!({"path":path,"sourceClose":close,"slot":slot,"counts":work.counts,"roots":work.roots,
                "originalBlock":work.original_block,"localCacheUntil":work.local_cache_until}),found)?;
        }
        if dir.canonicalize()?!=dir{return Err(bad("provider archive is not at the specified canonical location"))}
        let archive=ProviderArchiveV1::from_local(dir,genesis,close,slot,claim,work)?;
        archive.validate(dir,chain,work)?;
        record("qf1VerifiedArchiveFiles","verified",serde_json::json!({"directory":dir,"close":close,"slot":slot}),serde_json::json!({
            "journalBytes":archive.journal.bytes,"journalDigest":archive.journal.digest,
            "tileBytes":archive.tiles.as_ref().map(|r|r.bytes),"tileDigest":archive.tiles.as_ref().map(|r|r.digest)}))?;
        Ok(archive.commitment())
    };
    let reader = &mut crate::palw_panel::gc2_predecessor_capture::OriginalCaptureReader;
    let emit = |event: InventoryEvent| output.borrow_mut().emit(&event);
    let reports = match target {
        Target::Profile { installed, profile, .. } => gc2_bootstrap::audit_with_pinned_export(
            configured, installed, *profile, &input.sources, activate, input.adoption.as_ref(),
            pinned_export, journal, archive, reader, emit),
        #[cfg(feature = "private-integration-config")]
        Target::Funding(request) => gc2_bootstrap::observe_funding(configured, request, &input.sources, journal, archive, reader, emit),
    }.map_err(|e|e.to_string())?;
    if activate {
        let mut protected = gc2_bootstrap::recovery::audit_paths(&input.sources);
        protected.extend([path.to_owned(), input.journal_baseline]);
        protected.extend(input.inventory_report);
        AUDIT_PATHS.set(protected).map_err(|_| "GC2 bootstrap paths already installed")?;
    }
    if pinned_export.is_none() && configured.isolated_gc2_profile().is_some() {
        export_candidate(configured,input.export)?;
    }
    Ok(reports)
}

fn export_candidate(params:&Params,export:Option<gc2_bootstrap::recovery::Export>)->Result<(),String>{
    if let Some(export)=export {
        let profile=params.isolated_gc2_profile().ok_or("GC2 export requires installed profile")?;
        let digest=export.candidate(params,profile).map_err(|e|e.to_string())?;
        eprintln!("GC2 candidate inventory SHA256 {digest} (not adopted)");
    }
    Ok(())
}

pub fn export_after_audit(params:&Params,path:&Path,pin:&str)->Result<(),String>{
    let raw=read_pinned_bytes(path,pin,128<<10)?;
    let input:Inputs=serde_json::from_slice(&raw).map_err(|e|e.to_string())?;
    check_inventory_version(input.version,input.adoption.as_ref().map(|a|a.post_activation()),input.export.is_some(),false)?;
    export_candidate(params,input.export)
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn predecessor_journals_reject_the_live_configuration_even_at_the_same_block() {
        use kaspa_consensus_core::config::params::{DEVNET_PARAMS, ForkActivation};
        let old = DEVNET_PARAMS;
        let mut current = old.clone();
        current.max_tx_inputs ^= 1;
        let block = Hash64::from_u64_word(19);
        let point = Point { block, genesis: old.genesis.hash, params: old.consensus_params_id().to_string(),
            schedule: old.consensus_schedule_id().to_string() };
        assert!(point.matches_predecessor(block, &old));
        assert!(!point.matches_predecessor(block, &current));
        current.utxo_commitment_v2 = Some(ForkActivation::new(17));
        let mixed = Point { params: current.consensus_params_id().to_string(), ..point };
        assert!(!mixed.matches_predecessor(block, &current));
    }
    #[test]
    fn inventory_modes_never_downgrade_or_install_export_candidates() {
        for v in 0..=4 {
            for kind in [None,Some(false),Some(true)] {
                let valid = (v==1 && kind.is_none()) || (v==2 && kind==Some(false)) || (v==3 && kind==Some(true));
                for activate in [true,false] {
                    assert_eq!(check_inventory_version(v,kind,false,activate).is_ok(),valid);
                    assert_eq!(check_inventory_version(v,kind,true,activate).is_ok(),valid && v==1 && !activate);
                }
            }
        }
    }

    #[test]
    fn public_bootstrap_refuses_drill_before_any_key_export() {
        for requested in 0..3 {
            let mut public = crate::args::Args::default();
            match requested {
                0 => public.palw_gc2_bootstrap_inputs = Some("/tmp/reviewed-input.json".into()),
                1 => public.palw_gc2_bootstrap_inputs_sha256 = Some("aa".repeat(32)),
                _ => public.palw_gc2_bootstrap_audit_only = true,
            }
            assert!(validate_startup_args(&public).is_ok());
            let mut salt = public.clone();
            salt.palw_drill_genesis_salt = Some("01".repeat(32));
            assert!(validate_startup_args(&salt).is_err());
            let mut export = public;
            export.palw_drill_write_keyring = Some("/tmp/existing-drill-export".into());
            assert!(validate_startup_args(&export).is_err());
        }
        let mut ordinary_drill = crate::args::Args::default();
        ordinary_drill.palw_drill_genesis_salt = Some("01".repeat(32));
        ordinary_drill.palw_drill_write_keyring = Some("/tmp/existing-drill-export".into());
        assert!(validate_startup_args(&ordinary_drill).is_ok());
    }

    #[test]
    fn four_db_audit_requires_exact_original_journal_files(){
        let dir=tempfile::tempdir().unwrap();let root=dir.path().canonicalize().unwrap();
        fs::write(root.join("saved"),b"abc").unwrap();
        let row=Entry{path:"saved".into(),bytes:3,sha256:sha256_reader(&b"abc"[..]).unwrap()};
        assert!(verify_journal(&root,std::slice::from_ref(&row)).is_ok());
        fs::write(root.join("saved"),b"abd").unwrap();
        assert!(verify_journal(&root,std::slice::from_ref(&row)).is_err());
        fs::write(root.join("saved"),b"abc").unwrap();fs::write(root.join("new"),b"").unwrap();
        assert!(verify_journal(&root,std::slice::from_ref(&row)).is_err());
    }

    #[test]
    fn every_missing_changed_and_unexpected_journal_member_is_reported(){
        let dir=tempfile::tempdir().unwrap();let root=dir.path().canonicalize().unwrap();
        fs::write(root.join("changed"),b"bad").unwrap();fs::write(root.join("extra"),b"bytes").unwrap();
        let rows:Vec<_>=["first","second","changed"].iter().map(|path|Entry{path:PathBuf::from(*path),bytes:3,sha256:sha256_reader(&b"abc"[..]).unwrap()}).collect();
        let mut observed=BTreeMap::new();
        assert!(journal_files(&root,&rows,|p,status,_|{observed.insert(p.to_owned(),status);Ok(())}).is_err());
        for name in ["first","second"]{assert_eq!(observed.get(Path::new(name)),Some(&"missing"));}
        assert_eq!(observed.get(Path::new("changed")),Some(&"invalid"));assert_eq!(observed.get(Path::new("extra")),Some(&"unexpected"));
    }
}

/// Reject a mixed public audit/drill invocation before the existing drill
/// preflight can export keys or exit successfully without doing this audit.
pub(crate) fn validate_startup_args(args: &crate::args::Args) -> Result<(), String> {
    let requested = args.palw_gc2_bootstrap_inputs.is_some()
        || args.palw_gc2_bootstrap_inputs_sha256.is_some()
        || args.palw_gc2_bootstrap_audit_only;
    if requested && (args.palw_drill_genesis_salt.is_some() || args.palw_drill_write_keyring.is_some()) {
        return Err("public GC2 bootstrap inputs/audit cannot be combined with drill genesis or keyring export".into());
    }
    Ok(())
}

/// Check the binding without opening or installing a bootstrap inventory.
pub(crate) fn bootstrap_request<'a>(params: &Params, input: Option<&'a str>, pin: Option<&'a str>, audit_only: bool)
    -> Result<Option<(Gc2Profile, &'a str, &'a str)>, String> {
    let profile = params.isolated_gc2_profile().filter(|p| p.public_activation_id().is_some());
    let Some(profile) = profile else {
        if input.is_some() || pin.is_some() || audit_only {
            return Err("public GC2 bootstrap inputs require an explicitly validated public activation".into());
        }
        return Ok(None);
    };
    let (Some(input), Some(pin)) = (input, pin) else {
        return Err("configured public GC2 activation requires both bootstrap inputs and their SHA256 pin in this node process".into());
    };
    kaspa_consensus_core::config::gc2_input::parse_pin(Path::new(input), pin).map_err(|e| e.to_string())?;
    Ok(Some((profile, input, pin)))
}

/// Normal startup owns the bootstrap proof in the same process that will open
/// consensus. Neither an earlier report nor another process can install it.
/// Returns true only after a requested read-only inventory has completed.
pub(crate) fn audit_startup(params: &Params, input: Option<&str>, pin: Option<&str>, audit_only: bool)
    -> Result<bool, String> {
    let Some((profile, input, pin)) = bootstrap_request(params, input, pin, audit_only)? else {
        return Ok(false);
    };
    let reports = audit(params, profile, Path::new(input), pin, !audit_only)?;
    kaspa_core::info!("public GC2 predecessor inventory completed for {} independent native databases; activation proof installed: {}",
        reports.len(), !audit_only);
    Ok(audit_only)
}

pub(crate) use kaspa_consensus_core::pq_accounts::trust_anchor::sign_leaf;
