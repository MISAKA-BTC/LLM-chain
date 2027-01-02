//! Bounded publication through the existing authorized local heartbeat packet.
mod award;
mod execution_turn;
mod journal;
mod reporter;
mod original_funding;
mod original_turn;
mod room;
mod supply;
use super::super::claim_scan::Lane;
use super::{funding::{bounded_packet,action_journal},handover_votes,retain_once};
use kaspa_consensus_core::{Hash64,api::ConsensusApi,config::params::Params,tx::{Transaction, TransactionOutpoint}};
use misaka_palw_remote::tb1_exposure::exec_input::registered_audit::minimal_facts::{self,Cursor,Probe};
use std::{collections::{VecDeque,BTreeMap},io::{self,Write},path::{Path,PathBuf},fs::OpenOptions,os::unix::fs::OpenOptionsExt};
use misaka_palw_remote::tb1_exposure::resident_authority::{ResidentMiningPurposeV2 as Purpose,ResidentMiningSettingsV2 as Settings};
#[derive(Clone,borsh::BorshDeserialize,borsh::BorshSerialize)]
struct Saved{group:Hash64,kind:u8,subject:Hash64,lease:Hash64,payloads:Vec<Vec<u8>>,transactions:Vec<Transaction>}
pub(super) struct Plan{
    pub id:Hash64,pub kind:u8,pub subject:Hash64,pub lease:Hash64,pub parent:Hash64,pub deadline:u64,
    pub payloads:Vec<Vec<u8>>,pub stage:serde_json::Value,pub group_cap:u64,
    request:Option<award::Request>,
    pub original:Option<misaka_palw_remote::tb1_exposure::minimal_producer::PreparedOriginalV2>,
}
impl Plan {
    fn window_open(&self, native: &dyn ConsensusApi) -> io::Result<bool> {
        let (_, daa) = native.palw_tb1_candidate_clock(self.parent)?;
        Ok(!matches!(self.deadline, 0 | u64::MAX)
            && self.original.as_ref().is_none_or(|packet| self.deadline == packet.deadline_exclusive)
            && daa.max(native.get_virtual_daa_score()) < self.deadline)
    }

    // Called again by funding before every reservation and signature.
    pub(super) fn check_original_window(&self, native: &dyn ConsensusApi) -> io::Result<()> {
        if !self.window_open(native)? {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "resident publication window closed; retain signed group and inputs"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OriginalUse {
    Fresh,
    Replay(Hash64),
    Hold,
}

use misaka_palw_remote::tb1_exposure::exec_input::court_direct;
const DIRECT_FILE: &str = "resident-court-direct-v1.json";

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DirectReads {
    version: u16,
    genesis: Hash64,
    authority: Hash64,
    options: court_direct::Options,
}

impl DirectReads {
    fn check(self, genesis: Hash64, authority: Hash64, isolated: bool) -> io::Result<court_direct::Options> {
        if self.version != 1 || self.genesis != genesis || self.authority != authority {
            return Err(invalid("direct Court reader belongs to another publisher"));
        }
        self.options.validate(isolated)?;
        Ok(self.options)
    }
}

pub(super) struct Worker{
    direct_reads:Option<court_direct::Options>,
    signed: journal::SignedGroups,
    award_cursor: award::Turns,
    // The notification itself stays pinned until the publication path
    // releases it. A bounded independent computation can still make progress.
    active_turn: Option<(Hash64, Hash64, u8)>,
    resume_job: bool,
    original_watch: Option<misaka_palw_remote::tb1_exposure::runtime_events::OriginalWatch>,
    pub(super) archive_controller:Option<std::sync::Arc<std::sync::Mutex<super::super::managed_gc::Controller>>>,
    root:PathBuf,settings:Settings,id:Hash64,successors:Option<super::successor_scope::SignedPublication>,groups:Vec<Saved>,retained:u64,claims:VecDeque<Hash64>,
    resume_scans:bool,reap_after:Option<Hash64>,defer_stale:bool,claim_cursor:Option<Hash64>,cycle_cursor:Option<Hash64>,job_cursor:Option<Hash64>,supply_cursor:Option<Hash64>,turn:u8,new_payload_admission:bool,
    fault_page:VecDeque<Hash64>,fault_cursor:Option<Hash64>,fault_checks:BTreeMap<Hash64,Cursor>,fault_pending:Option<(Hash64,Hash64,Vec<Vec<u8>>)> ,
}
// Both the indexed Borsh journal and the JSON outbox must remain readable
// after a crash, regardless of the aggregate retention grant.
const MAX_RESIDENT_RECORD: usize = 64 << 20;

fn check_record_size(size: usize) -> io::Result<()> {
    if size > MAX_RESIDENT_RECORD {
        return Err(invalid("resident record exceeds restart read bound"));
    }
    Ok(())
}

fn invalid(s:&str)->io::Error{io::Error::new(io::ErrorKind::InvalidData,s)}
fn digest(raw:&[u8])->Hash64{Hash64::from_bytes(*blake2b_simd::blake2b(raw).as_array())}
// Skip disabled lanes without consuming a tick. Keep the existing order:
// close, Final, Original, supply, objective evidence.
fn next_turn(last: u8, enabled: impl Fn(u8) -> bool) -> Option<u8> {
    const KINDS: [u8; 5] = [0, 1, 3, 2, 4];
    (1..=5).map(|step| (last + step) % 5).find(|&turn| enabled(KINDS[turn as usize]))
}

type LiveOriginalPage = (Vec<(Hash64, Hash64)>, Option<Hash64>);

// A saved cursor can outlive the last active Claim in its suffix. Retry
// once from the head without wasting the entire Final turn. An empty
// filtered page with a continuation still has unvisited rows ahead.
fn final_page(
    after: Option<Hash64>,
    mut read: impl FnMut(Option<Hash64>) -> io::Result<LiveOriginalPage>,
    current: impl Fn() -> io::Result<()>,
) -> io::Result<LiveOriginalPage> {
    let mut fetch = |cursor: Option<Hash64>| {
        let page = read(cursor)?;
        if page.0.len() > 256 {
            return Err(invalid("native Original page exceeds resident polling bound"));
        }
        // R keys are ordered by raw bytes. The continuation can also
        // refer to a filtered-out row, but must advance beyond the cursor.
        let mut previous = cursor;
        for &(claim, _) in &page.0 {
            if previous.is_some_and(|id| id.as_bytes() >= claim.as_bytes()) {
                return Err(invalid("unordered native Original page"));
            }
            previous = Some(claim);
        }
        if let Some(next) = page.1
            && (cursor.is_some_and(|id| id.as_bytes() >= next.as_bytes())
                || previous.is_some_and(|id| id.as_bytes() > next.as_bytes()))
        {
            return Err(invalid("non-advancing native Original continuation"));
        }
        current()?;
        Ok(page)
    };
    let page = fetch(after)?;
    if after.is_some() && page.0.is_empty() && page.1.is_none() {
        return fetch(None);
    }
    Ok(page)
}

// Bound the amount of disclosure work per Final turn. Only retain one plan.
// Cursor mutation happens after every preview has succeeded on the same view.
fn select_final<T>(
    queue: &mut VecDeque<Hash64>,
    mut preview: impl FnMut(Hash64) -> io::Result<Option<(u64, T)>>,
) -> io::Result<Option<T>> {
    let mut best = None;
    let mut ready = Vec::new();
    let n = queue.len().min(8);
    for &claim in queue.iter().take(n) {
        if let Some((deadline, plan)) = preview(claim)? {
            ready.push(claim);
            let key = (deadline, claim.as_bytes());
            if best.as_ref().is_none_or(|(k, _, _)| key < *k) {
                best = Some((key, claim, plan));
            }
        }
    }
    queue.drain(..n);
    if let Some((_, chosen, plan)) = best {
        // Revisit the other ready claims before paging. Always preview anew.
        for claim in ready.into_iter().rev().filter(|id| *id != chosen) {
            queue.push_front(claim);
        }
        return Ok(Some(plan));
    }
    Ok(None)
}

// This is only a scheduling hint. The exact pinned spender and selected
// UTXO are checked again by funding before any signature and publication.
fn saved_final_available(
    txs: &[Transaction], available: &impl Fn(TransactionOutpoint, &Transaction) -> bool,
) -> io::Result<bool> {
    if txs.len() != 3 {
        return Err(invalid("resident Final lost its three signed members"));
    }
    let mut ready = true;
    for (index, tx) in txs.iter().enumerate() {
        let [input] = tx.inputs.as_slice() else {
            return Err(invalid("resident Final changed its pinned input count"));
        };
        let point = input.previous_outpoint;
        if txs[..index].iter().any(|prior| prior.inputs[0].previous_outpoint == point) {
            return Err(invalid("resident Final repeated a pinned input"));
        }
        ready &= available(point, tx);
    }
    Ok(ready)
}

// A stable cursor over local offers avoids giving another owner a polling
// turn when the native pending list changes. No inference or funding here.
fn next_owned_offer<'a, T>(
    after: Option<Hash64>, prepared: Option<Hash64>, owner: &[u8],
    offers: impl Iterator<Item = (Hash64, T, &'a [u8])>,
    explicitly_configured: impl Fn(Hash64) -> bool,
) -> io::Result<Option<(Hash64, T)>> {
    let mut next = None;
    for (id, index, actual) in offers {
        if actual != owner {
            if explicitly_configured(id) {
                return Err(invalid("configured Original differs from the authorized Job owner"));
            }
            continue;
        }
        let key = (prepared != Some(id), after.is_some_and(|cursor| id.as_bytes() <= cursor.as_bytes()), id.as_bytes());
        if next.as_ref().is_none_or(|(best, _)| key < *best) {
            next = Some((key, (id, index)));
        }
    }
    Ok(next.map(|(_, offer)| offer))
}

// The producer opens the state committed by the selected child. The
// latest post-state can already have consumed or released this Original.
// Apply the same live check to a saved packet, even after a restart.
fn original_pending(
    native: &dyn ConsensusApi, tip: Hash64, epoch: u64, offer: Hash64,
    mut check: impl FnMut(&kaspa_consensus_core::palw_state_v2::PalwChainStateV2) -> io::Result<bool>,
) -> io::Result<bool> {
    use kaspa_consensus_core::palw_fast_worker_v1::producer::producer_locator;
    let mut pending = None;
    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
        if pending.is_some() { return Err(invalid("repeated Original post-state read")); }
        if state.last_point().is_none_or(|point| point.block != tip) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        pending = Some(producer_locator(state, offer)?.is_some() && check(state)?);
        Ok(())
    }).map_err(final_source_error)?;
    let live = pending.ok_or(io::ErrorKind::WouldBlock)?;
    handover_votes::current(native, tip, epoch)?;
    Ok(live)
}

// An unavailable source is not a completed duty. Persist only a round-robin
// hint, after checking the view again. Never mask an invalid packet or journal.
fn original_poll<T>(
    chosen: Option<Hash64>, result: io::Result<Option<T>>, offer: impl FnOnce(&T) -> Hash64,
    current: impl FnOnce() -> io::Result<()>, save: impl FnOnce(Hash64) -> io::Result<()>,
) -> io::Result<Option<T>> {
    let packet = match result {
        Err(error) if chosen.is_some() && matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::NotFound) => {
            kaspa_core::debug!("[palw-tb1-holder] Original probe deferred for {chosen:?}: {error}");
            None
        }
        other => other?,
    };
    if packet.as_ref().is_some_and(|row| Some(offer(row)) != chosen) {
        return Err(invalid("Original polling returned another Job"));
    }
    current()?;
    if let Some(id) = chosen { save(id)?; }
    Ok(packet)
}

// Probe one claim with a private cursor. Only publish progress on a stable
// parent. A missing opening records a reclaimable ordering hint. A proof
// keeps its exact coordinate retryable until selected acceptance.
fn poll_probe<T:Clone+Default>(
    checks:&mut BTreeMap<Hash64,T>,claim:Hash64,
    poll:impl FnOnce(&mut T)->io::Result<Probe>,
    current:impl FnOnce()->io::Result<()>,
)->io::Result<Probe>{
    let mut next=checks.get(&claim).cloned().unwrap_or_default();
    let result=poll(&mut next)?;
    current()?;
    if !matches!(result,Probe::Proof(_)){checks.insert(claim,next);}
    Ok(result)
}

fn permitted_work<T>(
    work: Option<T>,
    permits: impl FnOnce(&T) -> io::Result<bool>,
    current: impl FnOnce() -> io::Result<()>,
) -> io::Result<Option<T>> {
    let permitted = match work {
        Some(row) if permits(&row)? => Some(row),
        _ => None,
    };
    // A negative snapshot cannot retire a cursor after a branch change.
    current()?;
    Ok(permitted)
}

fn scope_permits(settings: &Settings, successors: Option<&super::successor_scope::SignedPublication>,
    native: &dyn ConsensusApi, tip: Hash64, epoch: u64, lease: Hash64) -> io::Result<bool> {
    if settings.leases.contains(&lease) { return Ok(true); }
    successors.map(|s| s.terms.scope.permits_version(native, tip, epoch, settings.profile, lease, s.terms.version))
        .transpose().map(|v| v.unwrap_or(false))
}

// The live page omits closed claims. Under saturation explicitly check one
// cached probe per turn so a disappeared claim cannot pin the last slot.
// This reclaims a local scan cursor only, never a payment or a Court pin.
fn reap_probe<T>(
    checks: &mut BTreeMap<Hash64, T>,
    after: &mut Option<Hash64>,
    mut complete: impl FnMut(&T) -> bool,
    mut live: impl FnMut(Hash64) -> io::Result<bool>,
) -> io::Result<bool> {
    let done = checks.iter().find_map(|(id, row)| complete(row).then_some(*id));
    let next = after.and_then(|id| checks.range((std::ops::Bound::Excluded(id), std::ops::Bound::Unbounded)).next())
        .or_else(|| checks.first_key_value()).map(|(id, _)| *id);
    let Some(id) = done.or(next) else { return Ok(false) };
    *after = Some(id);
    if done.is_none() && live(id)? { return Ok(false) }
    checks.remove(&id);
    Ok(true)
}

// The native Final, supply and objective readers wrap qf1_source_block_at errors with io::Error::other.
// Only typed missing bodies and local capacity holds are retryable here. A
// corrupt body or an unrelated Other error must stop this read.
fn final_source_error(error: io::Error) -> io::Error {
    use kaspa_database::prelude::StoreError;
    if error.kind() != io::ErrorKind::Other {
        return error;
    }
    let kind = match error.get_ref().and_then(|cause| cause.downcast_ref::<StoreError>()) {
        Some(StoreError::KeyNotFound(_)) => io::ErrorKind::NotFound,
        Some(StoreError::LocalResourceUnavailable(_)) => io::ErrorKind::WouldBlock,
        _ => return error,
    };
    io::Error::new(kind, error)
}

// A restart after choosing a plan must also give the next independent
// Claim a turn if the chosen plan cannot be funded. Never skip a ready
// runner-up that select_final put back at the front of this page.
fn final_checkpoint(
    before: &VecDeque<Hash64>, remaining: &VecDeque<Hash64>, next_page: Option<Hash64>,
) -> Option<Option<Hash64>> {
    let Some(first) = remaining.front() else { return Some(next_page) };
    before.iter().take_while(|id| *id != first).last().copied().map(Some)
}

// An unavailable disclosure belongs to one claim. Other previews may proceed
// only if the original selected state and import epoch are still current.
fn final_preview<T>(
    result: io::Result<Option<T>>,
    unavailable: &mut Option<io::Error>,
    current: impl FnOnce() -> io::Result<()>,
) -> io::Result<Option<T>> {
    match result {
        Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::NotFound) => {
            current()?;
            *unavailable = Some(e);
            Ok(None)
        }
        other => other,
    }
}

// A temporary gap in the Original/EXEC history cannot retire a live probe.
// Advance the polling turn, but preserve its exact coordinate on retry.
fn probe_work<T, C>(
    checks: &mut BTreeMap<Hash64, C>, claim: Hash64, selected: io::Result<Option<T>>,
    current: impl FnOnce() -> io::Result<()>,
) -> io::Result<Option<T>> {
    let mut unavailable = None;
    let work = final_preview(selected, &mut unavailable, current)?;
    if let Some(error) = unavailable {
        kaspa_core::debug!("[palw-tb1-holder] objective history deferred for {claim}: {error}");
    } else if work.is_none() {
        // permitted_work has rechecked the selected parent and authority.
        checks.remove(&claim);
    }
    Ok(work)
}

// Match funding's original-input exception without giving an unrelated
// pooled spend the exact-spender exemption reserved for a signed Final or Award.
fn active_inputs_available(
    kind: u8, txs: &[Transaction],
    available: &impl Fn(TransactionOutpoint, Option<&Transaction>, bool) -> bool,
) -> io::Result<bool> {
    if matches!(kind, 1 | 5) {
        return saved_final_available(txs, &|point, tx| available(point, Some(tx), false));
    }
    let mut ready = true;
    let mut seen = std::collections::HashSet::new();
    for (i, tx) in txs.iter().enumerate() {
        let [input] = tx.inputs.as_slice() else {
            return Err(invalid("resident group changed its pinned input count"));
        };
        if !seen.insert(input.previous_outpoint) {
            return Err(invalid("resident group repeated a pinned input"));
        }
        ready &= available(input.previous_outpoint, None, kind == 3 && i == 0);
    }
    Ok(ready && !txs.is_empty())
}

fn active_priority(defer_stale: &mut bool, current: bool) -> bool {
    if current {
        *defer_stale = false;
        return true;
    }
    *defer_stale = !*defer_stale;
    *defer_stale
}

impl Worker{
    pub(super) fn read_settings(
        root: &Path, params: &Params,
    ) -> io::Result<Option<(Settings, Hash64, Option<super::successor_scope::SignedPublication>)>> {
        let Some(raw)=bounded_packet(&root.join("resident-mining-publication-v2.json"),16384)? else{return Ok(None)};
        let cfg:Settings=serde_json::from_slice(&raw)?;
        cfg.validate()?;
        if cfg.genesis != params.genesis.hash || params.palw_fast_final600.is_none_or(|p| p.id() != cfg.profile) {
            return Err(invalid("resident mining publication differs from the adopted network or profile"));
        }
        let resident = crate::palw_heartbeat_miner::resident_mailbox();
        let operator = std::env::var_os("MISAKA_HEARTBEAT_MAD2_PACKET").map(PathBuf::from);
        if let Some(path) = resident.as_deref() {
            let legacy = operator.clone().or_else(|| std::env::var_os("MISAKA_T12_HEARTBEAT_MAD2_PACKET").map(PathBuf::from));
            if legacy.as_deref().is_some_and(|other| crate::palw_heartbeat_miner::same_mailbox(path, other)) {
                return Err(invalid("resident and governance publication journals overlap"));
            }
        }
        let path = resident.or(operator);
        if path.as_deref()!=Some(root.join(&cfg.packet_name).as_path()){
            return Err(invalid("resident group publisher requires the same explicitly configured heartbeat packet path"));
        }
        // Direct Genesis installs the signed Original only after Joint Ready.
        // Its own evidence root must already have been reserved at startup.
        if bounded_packet(&root.join("minimal-original-producer-v2.json"),8<<20)?.is_some()
            || (params.is_paid_devnet() && params.palw_tb1_direct.is_some() && cfg.purposes.contains(&Purpose::Original)) {
            let raw=bounded_packet(&root.join("managed-court-archives-v1.json"),32<<10)?.ok_or_else(||invalid("resident producer requires its explicit managed evidence retention authority"))?;
            let gc:serde_json::Value=serde_json::from_slice(&raw)?;let current=root.canonicalize()?;
            let covered=gc.get("pairs").and_then(serde_json::Value::as_array).is_some_and(|pairs|pairs.iter().any(|pair|
                pair.get("directory").and_then(serde_json::Value::as_str).is_some_and(|dir|root.join(dir).canonicalize().ok().as_ref()==Some(&current))));
            if !covered{return Err(invalid("producer evidence directory is outside the explicit managed archive roots"))}
        }
        let id=cfg.configuration_id(params.consensus_params_id(),params.consensus_schedule_id())?;
        let successors=bounded_packet(&root.join("resident-mining-successors-v3.json"),32768)?
            .map(|raw|serde_json::from_slice::<super::successor_scope::SignedPublication>(&raw)).transpose()?;
        if let Some(s)=&successors {
            s.terms.scope.validate()?;
            if !matches!(s.terms.version,3|4)||s.terms.genesis!=cfg.genesis||s.terms.profile!=cfg.profile||s.terms.base_configuration!=id {
                return Err(invalid("resident successor scope changes its exact original publication configuration"));
            }
        }
        Ok(Some((cfg, id, successors)))
    }

    pub(super) fn open(root:&Path,params:&Params)->io::Result<Option<Self>>{
        let Some((cfg, id, successors)) = Self::read_settings(root, params)? else { return Ok(None) };
        // The extension consumes the original journal and group/byte limits.
        // Its payer signature is checked at the funding boundary; no new ID
        // resets already spent local or monetary authority.
        let direct_reads = bounded_packet(&root.join(DIRECT_FILE),4096)?.map(|raw| {
            if !cfg.purposes.contains(&Purpose::WorkFault) || cfg.packet_name==DIRECT_FILE
                || !params.palw_tb1_carriage.as_ref().is_some_and(|r|r.reserved_control()) {
                return Err(invalid("direct Court reader outside the resident audit scope"));
            }
            serde_json::from_slice::<DirectReads>(&raw)?.check(cfg.genesis,id,params.net.to_string().starts_with("devnet"))
        }).transpose()?;
        let mut me=Self{direct_reads,award_cursor:Default::default(),signed:Default::default(),active_turn:None,resume_job:true,original_watch:None,archive_controller:None,root:root.into(),settings:cfg,id,successors,groups:Vec::new(),retained:0,claims:VecDeque::new(),resume_scans:true,reap_after:None,defer_stale:false,claim_cursor:None,cycle_cursor:None,job_cursor:None,supply_cursor:None,turn:0,new_payload_admission:false,fault_page:VecDeque::new(),fault_cursor:None,fault_checks:BTreeMap::new(),fault_pending:None};
        let mut missing=false;
        for i in 0..me.settings.maximum_groups{
            match bounded_packet(&root.join(format!("resident-mining-group-{id}-{i}")),me.settings.maximum_retained_bytes.min(MAX_RESIDENT_RECORD as u64)as usize)?{
                Some(raw)=>{
                    if missing{return Err(invalid("SigningStateUncertain: resident group journal has a gap"));}
                    let row:Saved=borsh::from_slice(&raw)?;me.check_saved(&row)?;
                    me.retained=me.retained.checked_add(raw.len()as u64).filter(|n|*n<=me.settings.maximum_retained_bytes)
                        .ok_or_else(||invalid("resident group retained byte limit exceeded"))?;
                    me.signed.remember(&row);
                    me.groups.push(row);
                },None=>missing=true,
            }
        }
        me.active_group()?;
        Ok(Some(me))
    }
    pub(super) fn id(&self)->Hash64{self.id}
    pub(super) fn check_successor_payer(&self,payer:&libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey)->io::Result<()> {
        if let Some(scope)=&self.successors {
            scope.verify(payer)?;
            retain_once(&self.root,&format!("resident-mining-successor-authority-{}",self.id),&borsh::to_vec(&scope.terms)?)?;
        }Ok(())
    }
    fn permits_lease(&self,native:&dyn ConsensusApi,tip:Hash64,epoch:u64,lease:Hash64)->io::Result<bool>{
        scope_permits(&self.settings, self.successors.as_ref(), native, tip, epoch, lease)
    }
    fn allows(&self, kind: u8) -> bool {
        if kind == 5 { return self.settings.award_limits().is_some(); }
        Purpose::for_kind(kind).is_some_and(|p| self.settings.purposes.contains(&p))
    }
    pub(super) fn set_new_payload_admission(&mut self,allowed:bool){self.new_payload_admission=allowed;}
    fn group_id(&self,kind:u8,subject:Hash64,lease:Hash64,payloads:&[Vec<u8>])->Hash64{
        digest(&borsh::to_vec(&(b"MISAKA/resident-mining-group/v2".as_slice(),self.id,kind,subject,lease,payloads)).expect("bounded resident group"))
    }
    fn check_saved(&self,row:&Saved)->io::Result<()>{
        if !self.allows(row.kind)||row.group!=self.group_id(row.kind,row.subject,row.lease,&row.payloads)||row.lease==Hash64::default()||(!self.settings.leases.contains(&row.lease)&&self.successors.is_none())
            ||row.payloads.len()!=row.transactions.len()||row.payloads.is_empty()||self.groups.iter().any(|g|g.group==row.group)
            ||row.transactions.iter().zip(&row.payloads).any(|(tx,payload)|tx.payload!=*payload||!tx.id_is_current()){
            return Err(invalid("resident group changes its original exact carrier set"));
        }
        if row.kind == 5 {
            crate::palw_heartbeat_miner::check_resident_award(row.subject, &row.transactions)?;
        }
        self.signed.check(row)
    }
    fn plan(&self,kind:u8,subject:Hash64,lease:Hash64,parent:Hash64,deadline:u64,payloads:Vec<Vec<u8>>,stage:serde_json::Value)->io::Result<Option<Plan>>{
        if !self.allows(kind){return Ok(None)}
        if payloads.is_empty()||deadline==0||deadline==u64::MAX{return Err(invalid("resident plan lacks finite original scope"));}
        let id = self.group_id(kind, subject, lease, &payloads);
        if !self.signed.permits(kind, subject, id) { return Ok(None); }
        Ok(Some(Plan{request:None,id,kind,subject,lease,parent,deadline,payloads,stage,group_cap:self.settings.maximum_group_fee_sompi,original:None}))
    }
    pub(super) fn preview(&self,native:&dyn ConsensusApi,params:&Params,tip:Hash64,epoch:u64,kind:u8,subject:Hash64)->io::Result<Option<Plan>>{
        if !self.allows(kind){return Ok(None)}
        let generation = native.palw_producer_read_generation_v1();
        let current = || original_turn::current_view(native, tip, epoch, generation);
        current()?;
        let plan=match kind{
            0=>{
                // Read the same virtual child used by native EXEC preparation
                // outside the selected-state guard. Never price it at tip DAA.
                let (_, close_daa) = native.palw_tb1_candidate_clock(tip)?;
                let mut scope = None;
                native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
                    if scope.is_some() || state.last_point().is_none_or(|point| point.block != tip) {
                        return Err(io::ErrorKind::WouldBlock.into());
                    }
                    scope = Some(execution_turn::CloseScope::read(state, subject, params, native, close_daa)?);
                    Ok(())
                })?;
                current()?;
                let Some(scope) = scope.ok_or(io::ErrorKind::WouldBlock)? else { return Ok(None) };
                let (lease, deadline) = (scope.lease, scope.deadline);
                // A rotating committee does not replace the accepted queue's
                // lease. Check that exact authority before gathering programs.
                if !self.permits_lease(native,tip,epoch,lease)? { return Ok(None); }
                let Some(work)=native.palw_fast_exec_close_v2(tip,subject).map_err(final_source_error)? else{return Ok(None)};
                current()?;
                scope.check(tip, subject, &work.payload)?;
                let mut payloads=vec![work.payload];payloads.extend(work.program_payloads);
                self.plan(0,subject,lease,tip,deadline,payloads,serde_json::json!({"kind":"exec","cycle":subject}))?
            },
            1=>{
                let Some(work)=native.palw_minimal_final_payloads_v1(tip,subject).map_err(final_source_error)? else{return Ok(None)};
                if work.parent!=tip||work.claim!=subject{return Err(io::ErrorKind::WouldBlock.into())}
                self.plan(1,subject,work.lease,tip,work.terms.deadline_exclusive,work.payloads.into(),serde_json::json!({"kind":"final","terms":work.terms}))?
            },
            2=>{
                let Some(work)=native.palw_minimal_supply_work_v1(tip,subject).map_err(final_source_error)? else{return Ok(None)};
                if work.parent != tip || work.claim != subject { return Err(io::ErrorKind::WouldBlock.into()); }
                // An unrelated lease must not trigger a local archive read.
                if !self.permits_lease(native, tip, epoch, work.lease)? { return Ok(None); }
                let Some(coordinate)=work.coordinates.first().copied() else{return Ok(None)};
                let opening=misaka_palw_remote::tb1_exposure::exec_input::opening_journal::opening(&self.root,subject,&work.history,coordinate,None)?;
                let payloads=work.payloads(coordinate,&opening)?;
                let Some(mut plan)=self.plan(2,subject,work.lease,tip,work.deadline_exclusive,payloads.into(),
                    serde_json::json!({"kind":"supply","claim":subject}))? else{return Ok(None)};
                plan.group_cap=plan.group_cap.min(work.maximum_pair_fee_sompi);Some(plan)
            },
            3=>{
                if !original_pending(native, tip, epoch, subject, |_| Ok(true))? { return Ok(None); }
                let Some(packet)=misaka_palw_remote::tb1_exposure::minimal_producer::retained_local_original(native,params,tip,subject,&self.root)? else{return Ok(None)};
                if packet.offer!=subject{return Err(invalid("Original resident packet changes offer"))}
                let Some(mut plan)=self.plan(3,subject,packet.lease,tip,packet.deadline_exclusive,packet.payloads.clone(),
                    serde_json::json!({"kind":"original","offer":subject}))? else{return Ok(None)};
                plan.original=Some(packet);Some(plan)
            },
            4=>{
                let Some(work)=native.palw_minimal_facts_work_v1(tip,subject).map_err(final_source_error)? else{return Ok(None)};
                if work.parent!=tip||work.claim!=subject{return Err(io::ErrorKind::WouldBlock.into())}
                let payloads=if let Some((claim,lease,payloads))=&self.fault_pending && (*claim,*lease)==(subject,work.lease){payloads.clone()}
                    else if let Some(row)=self.groups.iter().rev().find(|row|row.kind==4&&row.subject==subject&&row.lease==work.lease){row.payloads.clone()}
                    else{return Ok(None)};
                let stage=if payloads.len()==1{
                    if !minimal_facts::verify_packet(native,tip,&work,&payloads[0])?{return Ok(None)}
                    serde_json::json!({"kind":"work_fault","claim":subject})
                }else if payloads.len()==2{
                    let coordinate=minimal_facts::requested_coordinate(&payloads[0],subject)?;
                    let Some(current)=native.palw_qf1_public_opening_request(tip,subject,&[coordinate])? else{return Ok(None)};
                    if current.as_slice()!=payloads.as_slice(){return Ok(None)}
                    serde_json::json!({"kind":"material_request","claim":subject})
                }else{return Err(invalid("objective evidence group has the wrong carrier count"))};
                self.plan(4,subject,work.lease,tip,work.deadline_exclusive,payloads,stage)?
            },
            5=>self.award_plan(native,params,tip,epoch,subject)?,
            _=>return Err(invalid("unknown resident publication purpose")),
        };
        let allowed = match &plan {
            Some(p) => self.permits_lease(native, tip, epoch, p.lease)? && p.window_open(native)?,
            None => false,
        };
        current()?;
        Ok(if allowed { plan } else { None })
    }
    pub(super) fn saved_members(&self, plan: &Plan) -> io::Result<Option<&[Transaction]>> {
        let saved = self.groups.iter().find(|g| g.group == plan.id);
        if let Some(row) = saved {
            if (row.subject, row.kind, row.lease) != (plan.subject, plan.kind, plan.lease)
                || row.payloads != plan.payloads || row.transactions.len() != plan.payloads.len()
            {
                return Err(invalid("SigningStateUncertain: resident replay changed its group"));
            }
        }
        Ok(saved.map(|row| row.transactions.as_slice()))
    }

    fn active_group(&self)->io::Result<Option<(Hash64, Hash64)>>{
        let Some(raw)=bounded_packet(&self.root.join(&self.settings.packet_name),MAX_RESIDENT_RECORD)? else{return Ok(None)};
        let packet:serde_json::Value=serde_json::from_slice(&raw)?;
        let owner=packet.get("payerPolicy").cloned().map(serde_json::from_value::<Hash64>).transpose()?;
        let group=packet.get("groupId").cloned().map(serde_json::from_value::<Hash64>).transpose()?;
        let row = self.groups.iter().find(|r| Some(r.group) == group).filter(|_| owner == Some(self.id))
            .ok_or_else(|| invalid("resident packet path contains a different publication authority"))?;
        let parent = journal::check_notice(&packet, row, self.settings.genesis, self.settings.profile)?;
        Ok(Some((row.group, parent)))
    }
    pub(super) fn next_plan(
        &mut self, native: &dyn ConsensusApi, params: &Params, tip: Hash64, epoch: u64,
        fee_payer: &[u8], usage: impl Fn([TransactionOutpoint; 4], u64) -> io::Result<OriginalUse>,
        available: impl Fn(TransactionOutpoint, Option<&Transaction>, bool) -> bool,
    ) -> io::Result<Option<Plan>> {
        let generation = native.palw_producer_read_generation_v1();
        let current = || original_turn::current_view(native, tip, epoch, generation);
        current()?;
        // Check a restored or externally changed mailbox before selecting
        // anything that could reserve a new fee, including an Award.
        let active = self.active_group()?;
        current()?;
        if self.allows(5) && let Some(plan) = self.next_award(native, params, tip, epoch)? {
            current()?;
            return Ok(Some(plan));
        }
        if let Err(error) = self.watch_reward(native, params, tip, epoch) {
            // This read owns no payment authority. An unavailable old reward
            // must not stall other contracts or count as a released input.
            kaspa_core::debug!("[palw-tb1-holder] reward history unavailable at {tip}: {error}");
        }
        current()?;
        if self.original_watch.as_mut().is_some_and(|watch| watch.poll(native, tip, epoch)) {
            self.original_watch = None;
        }
        let mut unavailable = None;
        if let Some((id, parent)) = active {
            let saved = self.groups.iter().find(|r| r.group == id)
                .ok_or_else(|| invalid("active group lost immutable signed journal"))?;
            // The mempool can change even when tip does not. Keep a usable
            // current packet in place, but let any blocked group yield the turn.
            // After a sibling switch offer the old packet alternating turns.
            if active_priority(&mut self.defer_stale, parent == tip)
                && (parent == tip || action_journal::group_ready(&self.root, &saved.transactions, kaspa_core::time::unix_now())?)
                && active_inputs_available(saved.kind, &saved.transactions, &available)?
            {
                // A claim may have several requests and a proof in its journal.
                // Revalidate the exact active group, not the newest sibling.
                if saved.kind == 4 {
                    self.fault_pending = Some((saved.subject, saved.lease, saved.payloads.clone()));
                }
                if let Some(plan) = final_preview(self.preview(native, params, tip, epoch, saved.kind, saved.subject),
                    &mut unavailable, current)?
                    && plan.id == id && plan.request.is_none()
                {
                    // The same live notice can outlast many poll cycles.
                    // Keep servicing it, but yield a bounded turn to an
                    // independent V3 computation without publishing over it.
                    if parent == tip && self.preparation_due(id, tip) {
                        return self.original_turn(native, params, tip, epoch, fee_payer, &usage, true);
                    }
                    return Ok(Some(plan));
                }
            }
        }
        self.active_turn = None;
        if self.resume_scans {
            if self.allows(1) { self.claim_cursor = Lane::Final.resume(&self.root, self.id, native, tip)?; }
            if self.allows(4) { self.fault_cursor = Lane::Fault.resume(&self.root, self.id, native, tip)?; }
            if self.allows(2) { self.supply_cursor = Lane::Supply.resume(&self.root, self.id, native, tip)?; }
            if self.allows(0) {
                self.cycle_cursor = Lane::ExecClose.resume(&self.root, self.id, native, tip)?;
            }
            current()?;
            self.resume_scans = false;
        }
        let Some(next) = next_turn(self.turn, |purpose| self.allows(purpose)) else { return Ok(None) };
        self.turn = next;
        if self.turn==4{
            if !self.allows(4){return Ok(None)}
            if self.fault_page.is_empty(){
                let (page, next) = final_page(self.fault_cursor, |after| native.palw_qf1_live_original_page(tip, after), current)?;
                self.fault_cursor=next;self.fault_page.extend(page.into_iter().map(|(claim,_)|claim));
            }
            let offset = if self.fault_page.len() > 1 { self.fault_page.front().copied() } else { self.fault_cursor };
            current()?;
            Lane::Fault.save(&self.root, self.id, tip, offset)?;
            let Some(claim)=self.fault_page.pop_front() else{return Ok(None)};
            let settings = &self.settings;
            let successors = self.successors.as_ref();
            let selected_work = |id| permitted_work(
                native.palw_minimal_facts_work_v1(tip, id).map_err(final_source_error)?,
                |work| scope_permits(settings, successors, native, tip, epoch, work.lease),
                current,
            );
            let Some(work) = probe_work(&mut self.fault_checks, claim, selected_work(claim),
                current)? else { return Ok(None) };
            if work.parent!=tip||work.claim!=claim{return Err(io::ErrorKind::WouldBlock.into())}
            let resume = !self.fault_checks.contains_key(&claim);
            if resume&&self.fault_checks.len()>=self.settings.maximum_tracked_claims as usize{
                if !reap_probe(&mut self.fault_checks, &mut self.reap_after, Cursor::reclaimable, |id| {
                    Ok(selected_work(id)?.is_some())
                })? {
                    return Err(io::Error::new(io::ErrorKind::WouldBlock,format!(
                        "objective probe claim={claim} tip={tip} used={} missing=1 retry after completed, blocked or retired probe",
                        self.fault_checks.len())));
                }
            }
            let previous = if resume {
                self.groups.iter().rev().find(|row| row.kind == 4 && row.subject == claim
                    && row.lease == work.lease && row.payloads.len() == 2)
                    .map(|row| minimal_facts::requested_coordinate(&row.payloads[0], claim)).transpose()?
            } else { None };
            let report = |traffic: &court_direct::Traffic| {
                if let Ok(counts) = serde_json::to_string(traffic) {
                    kaspa_core::info!("[palw-tb1-holder] court-direct claim={claim} tip={tip} counts={counts}");
                }
            };
            let direct: Option<minimal_facts::DirectRead<'_>> = self.direct_reads.as_ref()
                .map(|options|(params,options,&report as &dyn Fn(&court_direct::Traffic)));
            let result=poll_probe(&mut self.fault_checks,claim,
                |cursor|minimal_facts::poll_with_direct(native,tip,&work,cursor,&self.root,previous,direct),
                current)?;
            let payloads=match result{
                Probe::Proof(bytes) => {
                    // Only a separately requested, finite local handoff may
                    // defer the ordinary proof. Attribution never gates it.
                    match reporter::handoff(self, native, tip, epoch, fee_payer, &work, &bytes) {
                        Ok(true) => return Ok(None),
                        Ok(false) => (),
                        Err(e) => kaspa_core::warn!("[palw-tb1-holder] work-fault handoff unavailable for {claim}: {e}"),
                    }
                    vec![bytes]
                }
                Probe::Request(q)=>{
                    // Without a configured route, absence of local evidence
                    // is not a supply dispute. A real discrepancy still goes
                    // through Proof above. Replay of signed groups is unchanged.
                    if direct.is_none() && params.palw_tb1_carriage.as_ref().is_some_and(|r|r.reserved_control()){
                        return Ok(None);
                    }
                    let Some(pair)=native.palw_qf1_public_opening_request(tip,claim,&[q])? else{return Ok(None)};
                    minimal_facts::check_request_quote(&pair[0],claim,q)?;
                    pair.into()
                },
                Probe::Waiting|Probe::Complete=>return Ok(None),
            };
            current()?;
            self.fault_pending=Some((claim,work.lease,payloads));return self.preview(native,params,tip,epoch,4,claim)
        }
        if self.turn==3{
            if !self.allows(2){return Ok(None)}
            return self.next_supply(native, params, tip, epoch, &available);
        }
        if self.turn == 2 {
            return self.original_turn(native, params, tip, epoch, fee_payer, &usage, false);
        }
        if self.turn==1{
            if !self.allows(1){return Ok(None)}
            // A same-tip publication can change between a predecessor's
            // disclosure and a successor's preview. Keep the old cursor then.
            if self.claims.is_empty(){
                let (page, next) = final_page(self.claim_cursor, |after| native.palw_qf1_live_original_page(tip, after), current)?;
                self.claim_cursor=next;self.claims.extend(page.into_iter().map(|(claim,_)|claim));
            }
            // Stage only bounded Claim IDs. Keep the original queue on a
            // transient branch change or a failed durable cursor write.
            let mut queue = self.claims.clone();
            let choice = select_final(&mut queue, |claim| {
                let Some(plan) = final_preview(self.preview(native, params, tip, epoch, 1, claim),
                    &mut unavailable, current)? else { return Ok(None) };
                if let Some(txs) = self.saved_members(&plan)?
                    && (!action_journal::group_ready(&self.root, txs, kaspa_core::time::unix_now())?
                        || !active_inputs_available(1, txs, &available)?)
                {
                    return Ok(None);
                }
                Ok(Some((plan.deadline, plan)))
            })?;
            current()?;
            if let Some(after) = final_checkpoint(&self.claims, &queue, self.claim_cursor) {
                Lane::Final.save(&self.root, self.id, tip, after)?;
            }
            self.claims = queue;
            if choice.is_none() && let Some(e) = unavailable {
                // Let independent G14 payments and approvals run this pass.
                kaspa_core::debug!("[palw-tb1-holder] Final preview deferred at {tip}: {e}");
            }
            return Ok(choice);
        }
        if !self.allows(0){return Ok(None)}
        self.next_execution(native, params, tip, epoch, &available)
    }
    pub(super) fn publish(&mut self,native:&dyn ConsensusApi,params:&Params,tip:Hash64,epoch:u64,plan:&Plan,txs:Vec<Transaction>,
        check_shared: impl Fn(&Transaction) -> io::Result<()>)->io::Result<bool>{
        let generation = native.palw_producer_read_generation_v1();
        let current_view = || original_turn::current_view(native, tip, epoch, generation);
        current_view()?;
        if plan.request.is_some() { return Err(invalid("source request cannot publish an award")); }
        let current=self.preview(native,params,tip,epoch,plan.kind,plan.subject)?.ok_or(io::ErrorKind::WouldBlock)?;
        if current.request.is_some() { return Err(io::ErrorKind::WouldBlock.into()); }
        current_view()?;
        if current.id!=plan.id||current.group_cap!=plan.group_cap||current.lease!=plan.lease||current.payloads!=plan.payloads||current.parent!=plan.parent||current.deadline!=plan.deadline||current.stage!=plan.stage{return Err(io::ErrorKind::WouldBlock.into())}
        let row=Saved{group:plan.id,kind:plan.kind,subject:plan.subject,lease:plan.lease,payloads:plan.payloads.clone(),transactions:txs};
        if let Some(old)=self.groups.iter().find(|old|old.group==row.group){
            if borsh::to_vec(old)?!=borsh::to_vec(&row)?{return Err(invalid("SigningStateUncertain: resident group signature bytes changed"));}
        }else{
            self.check_saved(&row)?;
            let raw=borsh::to_vec(&row)?;
            check_record_size(raw.len())?;
            let total=self.retained.checked_add(raw.len()as u64).filter(|n|*n<=self.settings.maximum_retained_bytes).ok_or_else(||invalid("resident group bytes exhausted"))?;
            if self.groups.len()>=self.settings.maximum_groups as usize{return Err(invalid("resident group count exhausted"));}
            retain_once(&self.root,&format!("resident-mining-group-{}-{}",self.id,self.groups.len()),&raw)?;
            self.signed.remember(&row);
            self.groups.push(row.clone());self.retained=total;
        }
        let recheck = || -> io::Result<()> {
            for tx in &row.transactions {
                check_shared(tx)?;
            }
            plan.check_original_window(native)?;
            current_view()
        };
        recheck()?;
        let transactions=row.transactions.iter().map(kaspa_rpc_core::RpcTransaction::from).collect::<Vec<_>>();
        let bytes = serde_json::to_vec(&self.notice(params, &current, &transactions))?;
        check_record_size(bytes.len())?;
        let path=self.root.join(&self.settings.packet_name);
        self.active_group()?;
        current_view()?;
        plan.check_original_window(native)?;
        if bounded_packet(&path,MAX_RESIDENT_RECORD)?.as_deref()==Some(bytes.as_slice()){return Ok(true)}
        let profile=params.palw_fast_final600.ok_or_else(||invalid("resident publication lost its profile"))?;
        let members:Vec<_>=row.transactions.iter().collect();
        plan.check_original_window(native)?;
        current_view()?;
        let permit=action_journal::reserve_group_at(&self.root,&members,kaspa_core::time::unix_now(),
            profile.max_jobs_per_cycle.saturating_add(3),tip,&self.settings.packet_name)?;
        if permit!=action_journal::SendPermit::Ready{return Ok(false)}
        // The redundant Final copy is already external exposure. The same
        // durable group decision covers it and the primary mailbox rename.
        recheck()?;
        if row.kind == 1 {
            let terms = serde_json::from_value(current.stage["terms"].clone())?;
            if let Err(e) = crate::palw_heartbeat_miner::replicate_resident_final(
                &self.root, params.genesis.hash, self.settings.profile, self.id, row.group, terms, &row.transactions,
            ) {
                kaspa_core::warn!("[palw-tb1-holder] Final redundancy unavailable for {}: {e}", row.subject);
            }
        }
        let temporary=self.root.join(format!(".resident-mining-{}.pending",self.id));
        if temporary.try_exists()?{std::fs::remove_file(&temporary)?;}
        let mut file=OpenOptions::new().write(true).create_new(true).mode(0o600).custom_flags(libc::O_NOFOLLOW|libc::O_NONBLOCK).open(&temporary)?;
        file.write_all(&bytes)?;file.sync_all()?;
        recheck()?;
        std::fs::rename(&temporary,path)?;std::fs::File::open(&self.root)?.sync_all()?;
        if let Some(packet) = &plan.original {
            self.original_watch = misaka_palw_remote::tb1_exposure::runtime_events::original_carriage(
                Some((packet.offer, packet.claim)), tip, plan.deadline, &row.transactions);
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests{
    use super::*;

    #[test]
    fn direct_reader_is_local_and_bound_to_the_current_publisher() {
        let genesis = Hash64::from_u64_word(1);
        let authority = Hash64::from_u64_word(2);
        let parse = |providers: Vec<&str>| {
            serde_json::from_value::<DirectReads>(serde_json::json!({
                "version":1,"genesis":genesis,"authority":authority,
                "options":{"providers":providers,"timeout_ms":500,"max_bytes":65536,"public_reserve_ms":30000}
            }))
            .unwrap()
        };
        assert!(parse(vec!["127.0.0.1:32100"]).check(genesis, authority, true).is_ok());
        assert!(parse(vec!["[::1]:32100"]).check(authority, genesis, true).is_err());
        for bad in [vec![], vec!["192.0.2.1:32100"], vec!["127.0.0.1:0"], vec!["127.0.0.1:1", "127.0.0.1:1"]] {
            assert!(parse(bad).check(genesis, authority, true).is_err());
        }
    }

    #[test]
    fn every_publication_stops_at_either_exclusive_clock() {
        struct View(u64, u64);
        impl ConsensusApi for View {
            fn palw_tb1_candidate_clock(&self, tip: Hash64) -> io::Result<(u64,u64)> {
                assert_eq!(tip, Hash64::from_u64_word(4));
                Ok((0, self.0))
            }
            fn get_virtual_daa_score(&self) -> u64 { self.1 }
        }
        let h = Hash64::from_u64_word;
        for kind in 0..=5 {
            let plan = Plan { request: None, id: h(1), kind, subject: h(2), lease: h(3), parent: h(4), deadline: 10,
                payloads: vec![], stage: serde_json::Value::Null, group_cap: 1, original: None };
            plan.check_original_window(&View(9, 9)).unwrap();
            for closed in [View(10, 9), View(9, 10), View(11, 11)] {
                assert_eq!(plan.check_original_window(&closed).unwrap_err().kind(), io::ErrorKind::WouldBlock);
            }
        }
    }

    #[test]
    fn enabled_turns_rotate_without_spending_ticks_on_disabled_lanes() {
        let mut turn = 0;
        for expected in [2, 4, 0, 2, 4, 0] {
            turn = next_turn(turn, |kind| matches!(kind, 0 | 3 | 4)).unwrap();
            assert_eq!(turn, expected);
        }
        assert_eq!(next_turn(3, |kind| kind == 2), Some(3));
        assert_eq!(next_turn(3, |_| false), None);
    }

    #[test]
    fn live_claim_pages_cannot_repeat_a_cursor_or_a_duty() {
        let h = Hash64::from_u64_word;
        for page in [(vec![], Some(h(1))), (vec![(h(2), h(8)), (h(2), h(9))], None)] {
            assert!(final_page(Some(h(1)), |_| Ok(page.clone()), || Ok(())).is_err());
        }
    }

    #[test]
    fn failed_material_and_stale_parent_do_not_occupy_or_advance_another_claim() {
        let h=Hash64::from_u64_word;
        let mut checks=BTreeMap::from([(h(1),2u64)]);
        let step=|c:&mut u64|{*c+=1;Ok(Probe::Waiting)};
        assert!(poll_probe(&mut checks,h(1),step,||Err(io::ErrorKind::WouldBlock.into())).is_err());
        assert!(poll_probe(&mut checks,h(2),|_|Err(io::ErrorKind::NotFound.into()),||Ok(())).is_err());
        assert_eq!(checks, BTreeMap::from([(h(1),2)]));
        poll_probe(&mut checks,h(1),|c|{*c+=1;Ok(Probe::Proof(vec![9]))},||Ok(())).unwrap();
        assert_eq!(checks[&h(1)],2);
        poll_probe(&mut checks,h(2),step,||Ok(())).unwrap();
        assert_eq!(checks[&h(2)],1);
    }

    #[test]
    fn blocked_probe_rotates_only_on_a_stable_parent_and_can_yield_its_slot() {
        use kaspa_consensus_core::{palw_qf1::TreeKind, palw_tb1::panel_material::PublicOpening};
        let id = Hash64::from_u64_word(7);
        let q = PublicOpening { tree: TreeKind::Answer, index: 12, tile: None };
        let mut rows = BTreeMap::new();
        let blocked = |turn: &mut usize| { *turn += 1; Ok(Probe::Request(q)) };
        assert!(poll_probe(&mut rows, id, blocked, || Err(io::ErrorKind::WouldBlock.into())).is_err());
        assert!(rows.is_empty());
        assert!(matches!(poll_probe(&mut rows, id, blocked, || Ok(())).unwrap(), Probe::Request(request) if request == q));
        assert_eq!(rows[&id], 1);
        assert!(reap_probe(&mut rows, &mut None, |turn| *turn == 1, |_| panic!("no re-read needed")).unwrap());
        assert!(rows.is_empty());
    }

    #[test]
    fn objective_capacity_retires_only_stable_out_of_scope_work() {
        let id = Hash64::from_u64_word(7);
        let mut rows = BTreeMap::from([(id, false)]);
        let mut cursor = None;
        for (allowed, stable) in [(true, true), (false, false), (false, true)] {
            let result = reap_probe(&mut rows, &mut cursor, |done| *done, |claim| {
                Ok(permitted_work(Some(claim), |_| Ok(allowed), || {
                    if stable { Ok(()) } else { Err(io::ErrorKind::WouldBlock.into()) }
                })?.is_some())
            });
            if stable { assert_eq!(result.unwrap(), !allowed); } else { assert!(result.is_err()); }
            assert_eq!(rows.contains_key(&id), allowed || !stable);
        }
    }

    #[test]
    fn objective_capacity_rechecks_one_retired_probe_and_keeps_live_work() {
        let h = Hash64::from_u64_word;
        let mut rows = BTreeMap::from([(h(1), false), (h(2), false)]);
        let mut cursor = None;
        assert!(!reap_probe(&mut rows, &mut cursor, |done| *done, |_| Ok(true)).unwrap());
        let old = cursor.unwrap();
        assert!(reap_probe(&mut rows, &mut cursor, |done| *done, |id| Ok(id == old)).unwrap());
        assert_eq!(rows, BTreeMap::from([(old, false)]));
        assert!(reap_probe(&mut rows, &mut cursor, |done| *done, |_| Err(io::ErrorKind::WouldBlock.into())).is_err());
        assert_eq!(rows.len(), 1);
        rows.insert(old, true);
        assert!(reap_probe(&mut rows, &mut cursor, |done| *done, |_| panic!("completed")).unwrap());
        assert!(rows.is_empty());
    }

    #[test]
    fn missing_objective_history_keeps_the_coordinate_and_yields_only_on_a_stable_view() {
        let h = Hash64::from_u64_word;
        let mut cursors = BTreeMap::from([(h(1), 7), (h(2), 8)]);
        let missing = || Err::<Option<u8>, _>(io::Error::from(io::ErrorKind::NotFound));
        assert_eq!(probe_work(&mut cursors, h(1), missing(), || Ok(())).unwrap(), None);
        assert_eq!(probe_work(&mut cursors, h(2), Ok(Some(5)), || Ok(())).unwrap(), Some(5));
        assert!(probe_work(&mut cursors, h(1), missing(), || Err(io::ErrorKind::WouldBlock.into())).is_err());
        assert!(probe_work::<u8, _>(&mut cursors, h(1), Err(io::ErrorKind::InvalidData.into()), || Ok(())).is_err());
        assert_eq!(cursors, BTreeMap::from([(h(1), 7), (h(2), 8)]));
        probe_work::<u8, _>(&mut cursors, h(1), Ok(None), || Ok(())).unwrap();
        assert_eq!(cursors, BTreeMap::from([(h(2), 8)]));
    }

    #[test]
    fn missing_final_history_yields_to_an_independent_claim_but_corruption_stops() {
        use kaspa_database::prelude::{DbKey, StoreError};
        let h = Hash64::from_u64_word;
        let missing = || io::Error::other(StoreError::KeyNotFound(DbKey::prefix_only(&[1])));
        let mut queue = VecDeque::from([h(1), h(2), h(3)]);
        let mut deferred = None;
        let mut checks = 0;
        let selected = select_final(&mut queue, |id| {
            let result = if id == h(1) {
                Err(missing())
            } else if id == h(2) {
                Err(io::Error::other(StoreError::LocalResourceUnavailable("retained source".into())))
            } else {
                Ok(Some((10, id)))
            };
            final_preview(result.map_err(final_source_error), &mut deferred, || {
                checks += 1;
                Ok(())
            })
        }).unwrap();
        assert_eq!((selected, checks), (Some(h(3)), 2));
        assert_eq!(deferred.take().unwrap().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(final_source_error(missing()).kind(), io::ErrorKind::NotFound);
        for error in [
            io::Error::other(StoreError::DataInconsistency("retained source".into())),
            io::Error::other("key not found in store"),
        ] {
            assert!(final_preview::<()>(Err(final_source_error(error)), &mut deferred, || Ok(())).is_err());
        }
        let stale = final_preview::<()>(Err(final_source_error(missing())), &mut deferred,
            || Err(io::ErrorKind::WouldBlock.into()));
        assert_eq!(stale.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(deferred.is_none());
    }

    #[test]
    fn missing_original_post_state_is_not_a_terminal_observation() {
        use kaspa_consensus_core::palw_state_v2::PalwChainStateV2;
        struct Missing;
        impl ConsensusApi for Missing {
            fn palw_tb1_read_schedule_state(
                &self, tip: Hash64, block: Hash64, _: &mut dyn FnMut(&PalwChainStateV2) -> io::Result<()>,
            ) -> io::Result<()> {
                assert_eq!(block, tip);
                Ok(())
            }
        }
        let h = Hash64::from_u64_word;
        assert_eq!(original_pending(&Missing, h(1), 0, h(2), |_| panic!("missing state")).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    fn original_gap_yields_on_restart_but_stale_or_inconsistent_result_never_advances() {
        struct Dag;
        impl ConsensusApi for Dag {
            fn is_chain_ancestor_of(&self, _: Hash64, _: Hash64)
                -> kaspa_consensus_core::errors::consensus::ConsensusResult<bool> { Ok(false) }
        }
        let tmp = tempfile::tempdir().unwrap();
        let h = Hash64::from_u64_word;
        let (scope, tip) = (h(70), h(71));
        let jobs = [(h(1), h(3), b"a".as_slice()), (h(2), h(4), b"a".as_slice())];
        let next = |after| next_owned_offer(after, None, b"a", jobs.iter().copied(), |_| false).unwrap().unwrap().0;
        let first = next(None);
        let second = next(Some(first));
        let save = |id| Lane::Job.save(tmp.path(), scope, tip, Some(id));
        let read = || Lane::Job.resume(tmp.path(), scope, &Dag, tip).unwrap();
        for kind in [io::ErrorKind::WouldBlock, io::ErrorKind::NotFound] {
            assert_eq!(original_poll(Some(first), Err(kind.into()), |p: &Hash64| *p, || Ok(()), save).unwrap(), None);
            assert_eq!(next(read()), second);
        }
        for result in [Ok(Some(second)), Ok(None), Err(io::ErrorKind::WouldBlock.into())] {
            assert_eq!(original_poll(Some(second), result, |p| *p, || Err(io::ErrorKind::WouldBlock.into()), save)
                .unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
        for result in [Ok(Some(first)), Err(io::ErrorKind::InvalidData.into())] {
            assert_eq!(original_poll(Some(second), result, |p| *p, || Ok(()), save).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
        assert_eq!(read(), Some(first));
        assert_eq!(original_poll(Some(second), Ok(Some(second)), |p| *p, || Ok(()), save).unwrap(), Some(second));
        assert_eq!(next(read()), first);
        assert_eq!(Lane::Job.resume(tmp.path(), scope, &Dag, h(72)).unwrap(), None);
        assert_eq!(original_poll(None, Err(io::ErrorKind::NotFound.into()), |p: &Hash64| *p, || Ok(()), save)
            .unwrap_err().kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn final_resumes_at_live_head_after_empty_terminal_suffix_with_one_preview_budget() {
        let h = Hash64::from_u64_word;
        let mut reads = vec![];
        let (page, next) = final_page(Some(h(90)), |cursor| {
            reads.push(cursor);
            if cursor.is_some() {
                return Ok((vec![], None));
            }
            Ok(((1..=9).map(|i| (h(i), h(100))).collect(), Some(h(10))))
        }, || Ok(())).unwrap();
        assert_eq!(reads, [Some(h(90)), None]);
        assert_eq!(next, Some(h(10)));
        let mut queue: VecDeque<_> = page.into_iter().map(|(id, _)| id).collect();
        let mut seen = vec![];
        let plan = select_final(&mut queue, |id| {
            seen.push(id);
            Ok((id == h(1)).then_some((5, id)))
        }).unwrap();
        assert_eq!(plan, Some(h(1)));
        assert_eq!(seen.len(), 8);
        assert_eq!(queue, VecDeque::from([h(9)]));
    }

    #[test]
    fn final_does_not_wrap_on_continuation_or_after_a_view_change() {
        let h = Hash64::from_u64_word;
        for (start, next) in [(Some(h(1)), Some(h(2))), (None, None)] {
            let mut reads = 0;
            let page = final_page(start, |cursor| {
                reads += 1;
                assert_eq!(cursor, start);
                Ok((vec![], next))
            }, || Ok(())).unwrap();
            assert_eq!(reads, 1);
            assert_eq!(page, (vec![], next));
        }
        let stale = final_page(Some(h(1)), |cursor| {
            assert!(cursor.is_some());
            Ok((vec![], None))
        }, || Err(io::ErrorKind::WouldBlock.into()));
        assert_eq!(stale.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        let failed = final_page(Some(h(1)), |cursor| {
            if cursor.is_some() { Ok((vec![], None)) } else { Err(io::ErrorKind::InvalidData.into()) }
        }, || Ok(()));
        assert_eq!(failed.unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn final_restart_resumes_before_the_first_unserved_ready_claim() {
        struct SameTip;
        impl ConsensusApi for SameTip {}
        let tmp = tempfile::tempdir().unwrap();
        let h = Hash64::from_u64_word;
        let (scope, tip) = (h(100), h(101));
        let before = VecDeque::from([h(1), h(2), h(3), h(4)]);
        let mut queue = before.clone();
        // A chosen group that subsequently waits for funding must not be
        // first on every restart. The pending approval is retried on wrap.
        let selected = select_final(&mut queue, |id| Ok((id != h(2)).then_some((10, id)))).unwrap();
        assert_eq!(selected, Some(h(1)));
        let after = final_checkpoint(&before, &queue, None).unwrap();
        Lane::Final.save(tmp.path(), scope, tip, after).unwrap();
        assert_eq!(Lane::Final.resume(tmp.path(), scope, &SameTip, tip).unwrap(), Some(h(2)));
        assert_eq!(queue.front(), Some(&h(3)));
        // A later Claim with an earlier deadline must leave the first
        // eligible one visible even after restart.
        let mut urgent = before.clone();
        assert_eq!(select_final(&mut urgent, |id| Ok(Some((if id == h(4) { 8 } else { 10 }, id)))).unwrap(), Some(h(4)));
        assert_eq!(final_checkpoint(&before, &urgent, None), None);
        assert_eq!(final_checkpoint(&before, &VecDeque::new(), Some(h(5))), Some(Some(h(5))));
        assert_eq!(final_checkpoint(&before, &VecDeque::new(), None), Some(None));
    }

    #[test]
    fn unavailable_disclosure_yields_only_on_the_same_selection() {
        let h = Hash64::from_u64_word;
        let mut queue = VecDeque::from([h(1), h(2)]);
        let mut unavailable = None;
        let ready = select_final(&mut queue, |id| {
            let result = if id == h(1) { Err(io::ErrorKind::NotFound.into()) } else { Ok(Some((5,id))) };
            final_preview(result, &mut unavailable, || Ok(()))
        }).unwrap();
        assert_eq!(ready, Some(h(2)));
        assert_eq!(unavailable.take().unwrap().kind(), io::ErrorKind::NotFound);
        assert!(final_preview::<()>(Err(io::ErrorKind::WouldBlock.into()), &mut unavailable,
            || Err(io::ErrorKind::WouldBlock.into())).is_err());
        assert!(final_preview::<()>(Err(io::ErrorKind::InvalidData.into()), &mut unavailable, || Ok(())).is_err());
        assert!(unavailable.is_none());
    }

    #[test]
    fn prepared_original_only_prioritizes_its_pending_owner_then_returns_to_rotation() {
        let h = Hash64::from_u64_word;
        let jobs = [(h(1), 0, b"a".as_slice()), (h(2), 1, b"b".as_slice()), (h(3), 2, b"a".as_slice())];
        let choose = |after, hint| next_owned_offer(after, hint, b"a", jobs.iter().copied(), |_| false).unwrap().unwrap();
        assert_eq!(choose(None, Some(h(3))), (h(3), 2));
        assert_eq!(choose(Some(h(3)), None), (h(1), 0));
        assert_eq!(choose(None, Some(h(2))), (h(1), 0));
        assert_eq!(choose(Some(h(1)), Some(h(8))), (h(3), 2));
        assert!(next_owned_offer(None, Some(h(1)), b"a", jobs.iter().copied(), |id| id == h(2)).is_err());
    }

    #[test]
    fn dag_original_turn_ignores_other_owners_and_rotates_on_a_changing_page() {
        let h = Hash64::from_u64_word;
        let local = &[1u8; 32][..];
        let other = &[2u8; 32][..];
        for n in [2, 4, 8, 16, 32] {
            let mut jobs: Vec<_> = (1..=n).map(|i| (h(i), h(100+i), other)).collect();
            assert_eq!(next_owned_offer(None, None, local, jobs.iter().copied(), |_| false).unwrap(), None);
            assert!(next_owned_offer(None, None, local, jobs.iter().copied(), |id| id == h(1)).is_err());
            jobs.last_mut().unwrap().2 = local;
            let a = next_owned_offer(None, None, local, jobs.iter().copied(), |_| false).unwrap().unwrap();
            assert_eq!(a, (h(n), h(100+n)));
            jobs[0].2 = local;
            jobs.reverse();
            let b = next_owned_offer(Some(a.0), None, local, jobs.iter().copied(), |_| false).unwrap().unwrap();
            assert_eq!(b, (h(1), h(101)));
            jobs.pop();
            assert_eq!(next_owned_offer(Some(b.0), None, local, jobs.into_iter(), |_| false).unwrap(), Some(a));
        }
    }

    #[test]
    fn dag_sibling_switch_keeps_new_turns_available_without_displacing_current_packet() {
        let mut defer = false;
        for _ in 0..4 {
            assert!(active_priority(&mut defer, false));
            assert!(!active_priority(&mut defer, false));
        }
        assert!(active_priority(&mut defer, false));
        assert!(active_priority(&mut defer, true));
        assert!(active_priority(&mut defer, true));
        assert!(active_priority(&mut defer, false));
    }

    #[test]
    fn dag_final_turn_skips_unready_and_rechecks_other_ready_work() {
        let h = Hash64::from_u64_word;
        let mut queue: VecDeque<_> = (1..=32).map(h).collect();
        let before = queue.clone();
        let failed = select_final(&mut queue, |id| {
            if id == h(7) { return Err(io::ErrorKind::WouldBlock.into()); }
            Ok(Some((20, id)))
        });
        assert_eq!(failed.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(queue, before);
        let mut calls = 0;
        let choice = select_final(&mut queue, |id| {
            calls += 1;
            Ok(if id == h(5) { Some((12, id)) } else if id == h(3) { Some((18, id)) } else { None })
        }).unwrap();
        assert_eq!((calls, choice), (8, Some(h(5))));
        assert_eq!(queue.front(), Some(&h(3)));
        assert_eq!(select_final(&mut queue, |id| Ok((id == h(9)).then_some((15,id)))).unwrap(), Some(h(9)));
        assert_eq!(queue.front(), Some(&h(16)));
    }

    #[test]
    fn resident_records_cannot_outgrow_the_restart_reader() {
        check_record_size(64 << 20).unwrap();
        assert!(check_record_size((64 << 20) + 1).is_err());
    }

    #[test]
    fn same_parent_blocked_original_yields_without_exempting_its_pooled_spend() {
        use kaspa_consensus_core::tx::TransactionInput;
        let mut group = (0..2).map(|i| {
            let mut tx = Transaction::default();
            tx.inputs.push(TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(42), i), vec![1], 0, 0));
            tx.finalize();
            tx
        }).collect::<Vec<_>>();
        for kind in [0, 2, 3, 4] {
            for blocked in [Some(0), Some(1), None] {
                let ready = active_inputs_available(kind, &group, &|point, spender, native| {
                    assert!(spender.is_none());
                    assert_eq!(native, kind == 3 && point.index == 0);
                    Some(point.index) != blocked
                }).unwrap();
                assert_eq!(ready, blocked.is_none());
            }
        }
        group[1] = group[0].clone();
        assert!(active_inputs_available(3, &group, &|_, _, _| false).is_err());
    }

    #[test]
    fn dag_same_parent_conflicted_final_yields_then_reuses_only_its_own_inputs() {
        use kaspa_consensus_core::tx::TransactionInput;
        let h = Hash64::from_u64_word;
        let group = |key| (0..3).map(|i| {
            let mut tx = Transaction::default();
            tx.inputs.push(TransactionInput::new(TransactionOutpoint::new(h(key), i), vec![1], 0, 0));
            tx.finalize();
            tx
        }).collect::<Vec<_>>();
        let a = group(1);
        let b = group(2);
        let blocked = a[1].inputs[0].previous_outpoint;
        let available = |point, tx: &Transaction| {
            assert_eq!(point, tx.inputs[0].previous_outpoint);
            point != blocked
        };
        let mut turn = false;
        assert!(!(active_priority(&mut turn, true) && saved_final_available(&a, &available).unwrap()));
        let choose = |clear| {
            let mut queue = VecDeque::from([h(1), h(2)]);
            select_final(&mut queue, |claim| {
                let first = claim == h(1);
                let ready = saved_final_available(if first { &a } else { &b }, &|p, t| clear || available(p, t))?;
                Ok(ready.then_some((if first { 10 } else { 11 }, claim)))
            }).unwrap()
        };
        assert_eq!(choose(false), Some(h(2)));
        assert_eq!(choose(true), Some(h(1)));
        assert!(saved_final_available(&a[..2], &available).is_err());
        // A competing spend must not hide a corrupt later member.
        let mut corrupt = a.clone();
        corrupt[2] = a[0].clone();
        assert!(saved_final_available(&corrupt, &available).is_err());
        corrupt[2].inputs.clear();
        assert!(saved_final_available(&corrupt, &available).is_err());
    }

    fn configuration()->serde_json::Value{
        let h=Hash64::from_u64_word;
        serde_json::json!({"version":2,"genesis":h(1),"profile":h(2),"packetName":"mining.json","leases":[h(3)],
            "maximumGroups":4,"maximumRetainedBytes":1000000,"maximumGroupFeeSompi":1000,
            "purposes":["exec","original"],"maximumTrackedClaims":0})
    }
    #[test]
    fn new_publication_purpose_requires_new_exact_configuration_authority(){
        let mut raw=configuration();
        let original:Settings=serde_json::from_value(raw.clone()).unwrap();
        assert!(!original.purposes.contains(&Purpose::WorkFault));
        raw["purposes"]=serde_json::json!(["exec","original","work_fault"]);raw["maximumTrackedClaims"]=serde_json::json!(4);
        let changed:Settings=serde_json::from_value(raw.clone()).unwrap();
        assert_ne!(digest(&borsh::to_vec(&original).unwrap()),digest(&borsh::to_vec(&changed).unwrap()));
        raw.as_object_mut().unwrap().remove("purposes");
        assert!(serde_json::from_value::<Settings>(raw).is_err());
    }
}
