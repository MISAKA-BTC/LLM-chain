//! Authenticated minimal replay collector. Receipt previews grant no signing authority.
use super::timing;
use super::super::claim_scan::Lane;
use super::{funding::{bounded_packet,action_journal},handover_votes,retain_once};
use kaspa_consensus_core::{Hash64,api::ConsensusApi,config::params::Params,
    palw_minimal_review_v1::{self as review,ReplayVerdictV1}};
use std::{io,path::{Path,PathBuf}};
use super::super::minimal_wire::{self, Kind};
use super::ingress::minimal::{Limits, Material};
use kaspa_consensus_core::palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_requests_v1};
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum Disposition{Waiting,Ready,Complete,Obsolete}
pub(super) const TAG:&[u8;4]=minimal_wire::REVIEW;
pub(super) const MINER_TAG:&[u8;4]=minimal_wire::MINER;
use misaka_palw_remote::tb1_exposure::resident_authority::MinimalCollectorSettingsV2 as Settings;
#[derive(Clone,borsh::BorshDeserialize,borsh::BorshSerialize)]
pub(super) struct Pending{pub action:Hash64,pub payload:Vec<u8>}
impl Pending{pub(super) fn is_miner(&self)->bool{self.payload.starts_with(review::miner::MINER_ADMISSION_TAG)}}
pub(super) struct Worker{root:PathBuf,id:Hash64,settings:Settings,max_facts:u32,rows:Vec<Pending>,credits:Vec<Vec<u8>>,bytes:u64,cursor:Option<usize>,credit_cursor:Option<usize>,
    params: Box<Params>,
    pub(super) receipts: super::response::Replies<()>,
    row_memory: Vec<NativeDemandLeaseV1>,
    // Parallel to the bounded journal. Never persisted or used for admission.
    observations: std::collections::BTreeMap<Hash64, Observation>,
}
#[derive(Default)]
struct Observation {
    queued: timing::Wait,
    ready: timing::Wait,
    dispatch: timing::Wait,
    submitted: timing::Wait,
    epoch: u64,
}
impl Observation {
    fn queued(epoch: u64) -> Self {
        let mut queued = timing::Wait::default();
        queued.begin();
        Self { queued, ready: queued, dispatch: queued, epoch, ..Default::default() }
    }

    fn observe_scan(&mut self, epoch: u64, result: &io::Result<Disposition>) -> bool {
        if self.epoch != epoch {
            self.cut_off("minimal_epoch_changed_count");
            return true;
        }
        match result {
            Ok(state) => self.scan(*state),
            Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                // The current view no longer accepts this row. This is a
                // censored observation, not a claim about chain finality.
                self.cut_off("minimal_invalid_scan_count");
                true
            }
            Err(_) => {
                timing::sample("minimal_scan_error_count", 1);
                false
            }
        }
    }

    fn scan(&mut self, state: Disposition) -> bool {
        if state == Disposition::Obsolete {
            self.cut_off("minimal_obsolete_count");
            return true;
        }
        // Keep the original first-scan sample. A Waiting result does not
        // end the wait for a fundable packet or for a submission attempt.
        self.queued.finish("minimal_queue_us");
        match state {
            Disposition::Waiting => {
                timing::sample("minimal_waiting_scan_count", 1);
            }
            Disposition::Ready => {
                self.ready.finish("minimal_queue_to_ready_us");
            }
            Disposition::Complete => {
                if self.dispatch.is_pending() {
                    timing::sample("minimal_complete_without_submit_count", 1);
                }
                self.submitted.finish("minimal_submit_to_selected_us");
                self.cut_off_unsubmitted();
                return true;
            }
            Disposition::Obsolete => unreachable!(),
        }
        false
    }

    fn submit(&mut self) {
        // This hook runs when dispatch can actually attempt submission.
        // Funding and send-queue waits after Ready still count here.
        self.dispatch.finish("minimal_queue_to_submit_us");
        self.submitted.begin();
        timing::sample("minimal_submit_attempt", 1);
    }

    fn cut_off_unsubmitted(&mut self) {
        self.queued.finish("minimal_queue_censored_us");
        self.ready.finish("minimal_queue_to_ready_censored_us");
        self.dispatch.finish("minimal_queue_to_submit_censored_us");
    }

    fn cut_off(&mut self, reason: &'static str) {
        timing::sample(reason, 1);
        self.cut_off_unsubmitted();
        self.submitted.finish("minimal_submit_to_selected_censored_us");
    }
}

fn invalid(s:&str)->io::Error{io::Error::new(io::ErrorKind::InvalidData,s)}
fn hash(b:&[u8])->Hash64{Hash64::from_bytes(*blake2b_simd::blake2b(b).as_array())}
// Journal entries are append-only. Restore by authenticated action identity,
// never by a raw file index. Missing anchors wrap to the first retained row.
fn resume_index(rows:&[Pending],after:Option<Hash64>)->usize{
    after.and_then(|a|rows.iter().position(|r|r.action==a)).map_or(0,|i|i+1)
}
// A retained statement may be for an earlier selected allocation. Only
// native allocation history can establish succession. A missing history row
// on a sibling is a wait, never authority to move the old signature.
fn replaced_duty(
    retained: bool,
    previous: impl FnOnce() -> io::Result<Option<(u16, Option<Hash64>)>>,
    position: u16,
    panel: Hash64,
) -> io::Result<Disposition> {
    if !retained {
        return Err(invalid("incoming minimal approval is not for the current allocation"));
    }
    match previous()? {
        None => Ok(Disposition::Waiting),
        Some(old) if old == (position, Some(panel)) => Ok(Disposition::Obsolete),
        Some(_) => Err(invalid("retained approval differs from its original seat")),
    }
}

// Candidate-only failures must not retire an authenticated approval. The
// same selected parent may later publish another template after a merge.
fn candidate_disposition(candidate: io::Result<Option<u64>>) -> io::Result<Disposition> {
    match candidate {
        Ok(Some(_)) => Ok(Disposition::Ready),
        Ok(None) => Ok(Disposition::Waiting),
        Err(error) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Unsupported) => Ok(Disposition::Waiting),
        Err(error) => Err(error),
    }
}

// Only a transient *funding preview* for an already verified owner
// statement may yield to another packet. History, signature and storage
// errors are never converted into a successful readiness determination.
fn owner_preview(
    room: io::Result<bool>,
    generation: Option<u64>,
    recheck: impl FnOnce() -> io::Result<Option<u64>>,
) -> io::Result<Disposition> {
    match room {
        Ok(true) => Ok(Disposition::Ready),
        Ok(false) => Ok(Disposition::Waiting),
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
            let expected = generation.ok_or(io::ErrorKind::WouldBlock)?;
            if recheck()? != Some(expected) { return Err(e); }
            Ok(Disposition::Waiting)
        }
        Err(e) => Err(e),
    }
}

// Only the read-only collector scan can yield a transient history miss to
// another claim. The outer cursor write and the final funding/signing
// callback are deliberately outside this conversion.
fn scan_disposition(
    generation: Option<u64>,
    result: io::Result<Disposition>,
    recheck: impl FnOnce() -> io::Result<Option<u64>>,
) -> io::Result<Disposition> {
    let state = match result {
        Err(e) if e.kind() == io::ErrorKind::WouldBlock && generation.is_some() => Disposition::Waiting,
        other => other?,
    };
    // A replay reader may itself have returned Waiting after a publication
    // change. Neither that case nor a stale Ready may advance this pass.
    if recheck()? != generation {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(state)
}

impl Worker{
    pub(super) fn open(root:&Path,params:&Params)->io::Result<Option<Self>>{
        let Some(raw)=bounded_packet(&root.join("minimal-review-collector-v2.json"),4096)? else{return Ok(None)};
        let cfg:Settings=serde_json::from_slice(&raw)?;
        if cfg.version!=2||cfg.genesis!=params.genesis.hash||params.palw_fast_final600.is_none_or(|p|p.id()!=cfg.profile)
            ||cfg.maximum_packets==0||cfg.maximum_packets>4096||cfg.maximum_bytes<review::MAX_APPROVAL_BYTES as u64||cfg.maximum_bytes > minimal_wire::STORAGE_LIMIT as u64 {
            return Err(invalid("minimal collector needs an adopted profile and finite storage limits"));
        }
        // The payer must name this exact new purpose/configuration ID in its signed fee plan.
        cfg.validate()?;
        let id=cfg.configuration_id(params.consensus_params_id(),params.consensus_schedule_id())?;
        let max_facts=params.palw_fast_final600.and_then(|p|p.meter).ok_or_else(||invalid("minimal collector canonical meter unavailable"))?.max_facts_bytes;
        let mut me=Self{root:root.into(),id,settings:cfg,params:Box::new(params.clone()),max_facts,receipts:Default::default(),row_memory:Vec::new(),rows:Vec::new(),credits:Vec::new(),bytes:0,cursor:None,credit_cursor:None,observations:Default::default()};
        for kind in ["approval","credit"]{
            let mut missing=false;
            for i in 0..me.settings.maximum_packets{
                let limit=if kind=="approval"{Kind::Miner.limit(me.max_facts)}else{16<<20};
                let name=format!("minimal-collected-{id}-{kind}-{i}");
                match bounded_packet(&root.join(name),limit)?{
                    Some(raw)=>{
                        if missing{return Err(invalid("SigningStateUncertain: minimal collector journal has a gap"));}
                        me.charge(raw.len())?;
                        if kind=="approval"{
                            let(action,_)=me.identity(&raw)?;
                            if me.rows.iter().any(|p|p.action==action){return Err(invalid("duplicate minimal statement journal"));}
                            if let Some(memory) = reserve_native_requests_v1(raw.len() as u64).map_err(|_| io::ErrorKind::WouldBlock)? {
                                me.row_memory.push(memory);
                            }
                            me.rows.push(Pending{action,payload:raw});
                        }else{
                            if me.credits.contains(&raw){return Err(invalid("duplicate minimal credit journal"));}
                            me.credits.push(raw);
                        }
                    },None=>missing=true,
                }
            }
        }
        Ok(Some(me))
    }
    fn charge(&mut self,n:usize)->io::Result<()>{
        self.bytes=self.bytes.checked_add(n as u64).filter(|n|*n<=self.settings.maximum_bytes)
            .ok_or_else(||invalid("minimal collector original byte authority exhausted"))?;Ok(())
    }
    pub(super) fn id(&self)->Hash64{self.id}
    fn identity(&self,payload:&[u8])->io::Result<(Hash64,Hash64)>{
        if payload.starts_with(review::miner::MINER_ADMISSION_TAG){
            let body=review::miner::MinimalMinerAdmissionV1::decode(payload,self.max_facts)?;let row=body.unverified_statement()?;
            Ok((row.id(),row.claim))
        }else{let(row,_)=review::decode_approval(payload)?;Ok((row.id(),row.claim))}
    }
    fn miner_disposition(&self,native:&dyn ConsensusApi,tip:Hash64,epoch:u64,payload:&[u8],funding:bool)->io::Result<Disposition>{
        let body=review::miner::MinimalMinerAdmissionV1::decode(payload,self.max_facts)?;
        let row=body.unverified_statement()?;let mut result=None;let mut preview=None;
        native.palw_tb1_read_schedule_state(tip,tip,&mut|state|{
            if let Some(old)=state.minimal_review_miner_statement(row.claim)?{
                result=Some(if old==body.signed_statement{Disposition::Complete}else{Disposition::Obsolete});return Ok(());
            }
            let Some(scope)=kaspa_consensus_core::palw_fast_worker_v1::minimal_review::owner_scope(state,row.claim)? else{
                result=Some(Disposition::Waiting);return Ok(())};
            if scope.profile!=self.settings.profile||row.miner_operator!=scope.miner_operator||row.result_commitment!=scope.claim
                ||review::miner::verify_miner_work(&body.signed_statement,&scope.owner)?!=row{
                return Err(invalid("owner accounting changes exact Original signing key or result"));
            }
            let checked=state.verify_retained_canonical_job_work(row.claim,&body.facts)?;
            row.check_node_work(&checked)?;
            // Preserve valid signed bytes while full. Defer new owner funding
            // only, so pending approvals can release their own native slots.
            if funding {preview=Some(checked);}
            result=Some(Disposition::Ready);Ok(())
        })?;
        // Read the candidate after releasing the schedule history guard.
        // Signed retries and already accepted statements never seek funding.
        if let Some(checked)=preview {
            let generation = native.palw_producer_read_generation_v1();
            let room = native.palw_minimal_review_funding_room_v1(tip, &checked, &body);
            result = Some(owner_preview(room, generation, || {
                kaspa_consensus_core::palw_fast_worker_v1::current(native, tip, epoch)?;
                Ok(native.palw_producer_read_generation_v1())
            })?);
        }
        handover_votes::current(native,tip,epoch)?;result.ok_or(io::ErrorKind::WouldBlock.into())
    }
    pub(super) fn disposition(&self,native:&dyn ConsensusApi,tip:Hash64,epoch:u64,payload:&[u8],funding:bool)->io::Result<Disposition>{
        handover_votes::current(native,tip,epoch)?;
        if payload.starts_with(review::miner::MINER_ADMISSION_TAG){return self.miner_disposition(native,tip,epoch,payload,funding)}
        let(row,_)=review::decode_approval(payload)?;
        let mut result=None;
        let read = misaka_palw_remote::tb1_exposure::minimal_review_vote::read_replay_state(native,tip,epoch,&mut|state|{
            if let Some(old)=state.minimal_review_signed_approval(row.claim,row.role)?{
                result=Some(if old==payload{Disposition::Complete}else{Disposition::Obsolete});return Ok(());
            }
            let Some(set)=state.minimal_review_candidate_set(row.claim)? else{result=Some(Disposition::Waiting);return Ok(())};
            let Some((allocation, allocated_ms))=state.minimal_review_allocation_with_clock(row.claim,row.role)? else{result=Some(Disposition::Waiting);return Ok(())};
            if set.source.profile!=self.settings.profile||!row.matches_source(&set.source)||row.verdict!=ReplayVerdictV1::Matches
            {
                return Err(invalid("minimal approval changes its actual source or verdict"));
            }
            let candidate=set.candidates.iter().find(|c|c.panel_id==row.panel_id).ok_or_else(||invalid("minimal candidate missing"))?;
            if candidate.operator_id!=row.operator_id||review::verify_approval(payload,&candidate.signing_key)?!=row{
                return Err(invalid("minimal approval changes its selected signer"));
            }
            if allocation.id() != row.allocation {
                result = Some(replaced_duty(funding, || {
                    let Some(old) = state.minimal_review_allocation_by_id(row.allocation)? else { return Ok(None) };
                    review::check_replacement_scope(&set.policy, &old, &allocation)?;
                    Ok(Some((old.position, old.selected())))
                }, row.selected_position, row.panel_id)?);
                return Ok(());
            }
            if allocation.position != row.selected_position || allocation.selected() != Some(row.panel_id) {
                return Err(invalid("minimal approval changes its assigned seat"));
            }
            result=Some(if kaspa_consensus_core::palw_fast_worker_v1::minimal_review::replay_locator(state,row.claim,row.role,row.allocation)?.is_some(){
                candidate_disposition(misaka_palw_remote::tb1_exposure::minimal_review_vote::replay_candidate_daa(
                    native, &self.params, state, &allocation, allocated_ms, set.policy.response_timeout_ms,
                ))?
            }else{Disposition::Obsolete});Ok(())
        });
        match read {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(Disposition::Waiting),
            Err(error) => Err(error),
            Ok(()) => result.ok_or(io::ErrorKind::WouldBlock.into()),
        }
    }
    pub(super) fn limits(&self) -> Limits {
        Limits::new(self.max_facts, self.settings.maximum_bytes)
    }

    pub(super) fn receive(
        &mut self, native: &dyn ConsensusApi, tip: Hash64, epoch: u64,
        header: &[u8; 4], stream: super::TimedStream, body: Material,
    ) -> io::Result<()> {
        // The listener supplied the complete body, with its native memory
        // lease. Only this owner can authenticate or persist it.
        let payload = body.payload()?;
        Kind::from_tag(header)?.check(payload, self.max_facts)?;
        timing::sample("minimal_material_bytes", payload.len() as u128);
        if self.disposition(native, tip, epoch, payload, false)? != Disposition::Ready {
            return Ok(());
        }
        let (action, _) = self.identity(payload)?;
        if let Some(old) = self.rows.iter().find(|p| p.action == action) {
            if old.payload.as_slice() != payload {
                return Err(invalid("minimal approval action changed original bytes"));
            }
        } else {
            if self.rows.len() >= self.settings.maximum_packets as usize {
                return Err(invalid("minimal collector packet authority exhausted"));
            }
            let new_bytes = self.bytes.checked_add(payload.len() as u64)
                .filter(|n| *n <= self.settings.maximum_bytes)
                .ok_or_else(|| invalid("minimal collector bytes exhausted"))?;
            handover_votes::current(native, tip, epoch)?;
            retain_once(&self.root, &format!("minimal-collected-{}-approval-{}", self.id, self.rows.len()), payload)?;
            // Commit in-memory accounting even when the view changes during
            // fsync. A retry must reopen the same action and pay only once.
            self.bytes = new_bytes;
            let (payload, memory) = body.into_journal();
            if let Some(memory) = memory { self.row_memory.push(memory); }
            self.rows.push(Pending { action, payload });
            if timing::enabled() { self.observations.insert(action, Observation::queued(epoch)); }
        }
        self.receipts.dispatch(native, stream, [&[super::super::gateway_delivery::RETAINED]], None,
            move |api| handover_votes::current(api, tip, epoch))
    }
    fn next_index(&self,lane:Lane,cursor:Option<usize>,native:&dyn ConsensusApi,tip:Hash64)->io::Result<usize>{
        let next=match cursor {
            Some(index)=>index,
            None=>resume_index(&self.rows,lane.resume(&self.root,self.id,native,tip)?),
        }%self.rows.len();
        if self.rows.len()>1 {
            lane.save(&self.root,self.id,tip,Some(self.rows[next].action))?;
        }
        Ok(next)
    }
    pub(super) fn fundable_packet(&mut self,native:&dyn ConsensusApi,tip:Hash64,epoch:u64)->io::Result<Option<Pending>>{
        if self.rows.is_empty() { return Ok(None); }
        let generation = native.palw_producer_read_generation_v1();
        kaspa_consensus_core::palw_fast_worker_v1::current(native, tip, epoch)?;
        // Keep the last examined action as the restart cursor. A full owner
        // queue or a superseded seat must yield to independent live approvals.
        for _ in 0..self.rows.len().min(8) {
            let index = self.next_index(Lane::Collector, self.cursor, native, tip)?;
            self.cursor = Some(index + 1);
            let row = &self.rows[index];
            let probe = self.disposition(native, tip, epoch, &row.payload, true);
            let result = scan_disposition(generation, probe, || {
                kaspa_consensus_core::palw_fast_worker_v1::current(native, tip, epoch)?;
                Ok(native.palw_producer_read_generation_v1())
            });
            if let Some(sample) = self.observations.get_mut(&row.action)
                && sample.observe_scan(epoch, &result)
            {
                self.observations.remove(&row.action);
            }
            if result? == Disposition::Ready {
                return Ok(Some(row.clone()));
            }
        }
        Ok(None)
    }
    // Only the last examined row can be returned for dispatch. Bind the
    // attempt to exact bytes. Retrying must not reset the first start.
    pub(super) fn observe_submit(&mut self, payload: &[u8], epoch: u64) {
        if !timing::enabled() { return; }
        let Some(index) = self.cursor.and_then(|i|i.checked_sub(1)) else { return };
        let Some(row) = self.rows.get(index).filter(|row| row.payload.as_slice() == payload) else { return };
        let sample = self.observations.entry(row.action).or_insert_with(|| Observation { epoch, ..Default::default() });
        if sample.epoch != epoch {
            sample.cut_off("minimal_epoch_changed_count");
            *sample = Observation { epoch, ..Default::default() };
        }
        sample.submit();
    }
    pub(super) fn poll_credit(&mut self,native:&dyn ConsensusApi,tip:Hash64,epoch:u64)->io::Result<()>{
        if self.rows.is_empty(){return Ok(())}
        let index=self.next_index(Lane::Credit,self.credit_cursor,native,tip)?;
        self.credit_cursor=Some(index+1);
        let(_,claim)=self.identity(&self.rows[index].payload)?;
        let mut credit=None;
        timing::timed("court_credit_read_us", || native.palw_tb1_read_schedule_state(tip,tip,&mut|state|{
            if let Some(proof)=state.minimal_confirmed_credit(claim)?{credit=Some((proof.original_block(),proof.frame_bytes()?));}Ok(())
        }))?;
        let Some((original,frame))=credit else{return Ok(())};
        handover_votes::current(native,tip,epoch)?;
        if !self.credits.contains(&frame){
            if self.credits.len()>=self.settings.maximum_packets as usize{return Err(invalid("minimal credit relay budget exhausted"));}
            let new_bytes=self.bytes.checked_add(frame.len()as u64).filter(|n|*n<=self.settings.maximum_bytes).ok_or_else(||invalid("minimal credit byte budget exhausted"))?;
            retain_once(&self.root,&format!("minimal-collected-{}-credit-{}",self.id,self.credits.len()),&frame)?;
            self.credits.push(frame.clone());self.bytes=new_bytes;
        }
        if action_journal::reserve_worker_send(&self.root,&frame,kaspa_core::time::unix_now())?==action_journal::SendPermit::Ready{
            native.gc2_submit_certificate_v1(original,&frame)?;
        }
        Ok(())
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        for observation in self.observations.values_mut() {
            observation.cut_off("minimal_shutdown_count");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn owner_history_wait_yields_to_a_ready_review_and_preserves_the_original_observation() {
        let mut sample = Observation { epoch: 5, ..queued_observation() };
        let mut selected = None;
        for (index, probe) in [Err(io::ErrorKind::WouldBlock.into()), Ok(Disposition::Ready)].into_iter().enumerate() {
            let result = scan_disposition(Some(7), probe, || Ok(Some(7)));
            if index == 0 {
                assert!(!sample.observe_scan(5, &result));
                assert!(sample.ready.is_pending());
            }
            if result.unwrap() == Disposition::Ready {
                selected = Some(index);
                break;
            }
        }
        assert_eq!(selected, Some(1));
    }

    #[test]
    fn changed_publication_or_import_stops_even_a_ready_or_already_deferred_scan() {
        for state in [Disposition::Waiting, Disposition::Ready, Disposition::Complete, Disposition::Obsolete] {
            for observed in [None, Some(8)] {
                let result = scan_disposition(Some(7), Ok(state), || Ok(observed));
                assert_eq!(result.unwrap_err().kind(), io::ErrorKind::WouldBlock);
            }
            let moved = scan_disposition(Some(7), Ok(state), || Err(io::ErrorKind::WouldBlock.into()));
            assert_eq!(moved.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
        let blocked = || Err(io::Error::from(io::ErrorKind::WouldBlock));
        assert!(scan_disposition(None, blocked(), || unreachable!()).is_err());
        assert!(scan_disposition(Some(7), blocked(), || Ok(Some(8))).is_err());
        for kind in [io::ErrorKind::InvalidData, io::ErrorKind::PermissionDenied, io::ErrorKind::Unsupported] {
            let failed = scan_disposition(Some(7), Err(kind.into()), || unreachable!());
            assert_eq!(failed.unwrap_err().kind(), kind);
        }
    }

    #[test]
    fn waiting_owner_funding_leaves_the_current_scan_open_for_an_independent_approval() {
        let waiting = owner_preview(Err(io::ErrorKind::WouldBlock.into()), Some(7), || Ok(Some(7))).unwrap();
        assert_eq!(waiting, Disposition::Waiting);
        assert_eq!(owner_preview(Ok(false), Some(7), || unreachable!()).unwrap(), Disposition::Waiting);
        assert_eq!(owner_preview(Ok(true), Some(7), || unreachable!()).unwrap(), Disposition::Ready);
        let mut observation = Observation::queued(5);
        assert!(!observation.observe_scan(5, &Ok(waiting)));
    }

    #[test]
    fn owner_funding_does_not_swallow_changed_views_or_permanent_errors() {
        let blocked = || Err(io::Error::from(io::ErrorKind::WouldBlock));
        for observed in [None, Some(8)] {
            assert!(owner_preview(blocked(), Some(7), || Ok(observed)).is_err());
        }
        assert!(owner_preview(blocked(), None, || unreachable!()).is_err());
        assert!(owner_preview(blocked(), Some(7), || Err(io::ErrorKind::WouldBlock.into())).is_err());
        for kind in [io::ErrorKind::Unsupported, io::ErrorKind::InvalidData, io::ErrorKind::PermissionDenied] {
            assert_eq!(owner_preview(Err(kind.into()), Some(7), || unreachable!()).unwrap_err().kind(), kind);
        }
    }

    #[test]
    fn collector_defers_unavailable_or_closed_candidates_without_retiring_the_seat() {
        for kind in [io::ErrorKind::WouldBlock, io::ErrorKind::Unsupported] {
            assert_eq!(candidate_disposition(Err(kind.into())).unwrap(), Disposition::Waiting);
        }
        assert_eq!(candidate_disposition(Ok(None)).unwrap(), Disposition::Waiting);
        assert_eq!(candidate_disposition(Ok(Some(100))).unwrap(), Disposition::Ready);
        assert!(candidate_disposition(Err(invalid("wrong clock profile"))).is_err());
    }

    #[test]
    fn retired_seat_never_transfers_an_approval_to_a_replacement() {
        let seat = Hash64::from_u64_word(1);
        let history = || Ok(Some((0, Some(seat))));
        assert_eq!(replaced_duty(true, history, 0, seat).unwrap(), Disposition::Obsolete);
        assert_eq!(replaced_duty(true, || Ok(None), 0, seat).unwrap(), Disposition::Waiting);
        assert!(replaced_duty(false, || panic!("remote stale packet"), 0, seat).is_err());
        assert!(replaced_duty(true, history, 1, seat).is_err());
        assert!(replaced_duty(true, history, 0, Hash64::from_u64_word(2)).is_err());
        assert!(replaced_duty(true, || Err(invalid("changed original deadline")), 0, seat).is_err());
    }

    #[test]
    fn collector_resumes_after_exact_action_across_append_and_wrap() {
        let h=Hash64::from_u64_word;
        let rows=[4,1,3].map(|i|Pending{action:h(i),payload:vec![]});
        assert_eq!(resume_index(&rows,None),0);
        assert_eq!(resume_index(&rows,Some(h(12))),0);
        let next=resume_index(&rows[..2],Some(h(1)));
        assert_eq!(next%2,0);
        assert_eq!(rows[next%rows.len()].action,h(3));
    }

    fn queued_observation() -> Observation {
        let mut wait = timing::Wait::default();
        wait.start_at(Instant::now());
        Observation { queued: wait, ready: wait, dispatch: wait, ..Default::default() }
    }

    #[test]
    fn first_scan_does_not_end_the_wait_for_a_fundable_packet_or_dispatch() {
        let mut observation = queued_observation();
        assert!(!observation.scan(Disposition::Waiting));
        assert!(!observation.queued.is_pending());
        assert!(observation.ready.is_pending());
        assert!(observation.dispatch.is_pending());

        assert!(!observation.scan(Disposition::Waiting));
        assert!(!observation.scan(Disposition::Ready));
        assert!(!observation.ready.is_pending());
        assert!(observation.dispatch.is_pending());
        observation.submit();
        assert!(!observation.dispatch.is_pending());
    }

    #[test]
    fn obsolete_waits_and_out_of_band_completion_end_pending_observations() {
        for disposition in [Disposition::Obsolete, Disposition::Complete] {
            let mut observation = queued_observation();
            assert!(!observation.scan(Disposition::Waiting));
            observation.submitted.start_at(Instant::now());
            assert!(observation.scan(disposition));
            assert!(!observation.ready.is_pending());
            assert!(!observation.dispatch.is_pending());
            assert!(!observation.submitted.is_pending());
        }
    }

    #[test]
    fn timing_distinguishes_transient_errors_from_ended_observations() {
        let mut observation = queued_observation();
        let temporary = Err(io::Error::from(io::ErrorKind::WouldBlock));
        assert!(!observation.observe_scan(0, &temporary));
        assert!(observation.dispatch.is_pending());
        assert!(observation.observe_scan(1, &temporary));
        assert!(!observation.dispatch.is_pending());
        let mut observation = queued_observation();
        assert!(observation.observe_scan(0, &Err(invalid("allocation changed"))));
        assert!(!observation.ready.is_pending());
    }

    #[test]
    fn an_unobserved_journal_entry_has_no_elapsed_time() {
        let mut observation = Observation::default();
        assert!(!observation.scan(Disposition::Ready));
        assert!(!observation.queued.is_pending());
        assert!(!observation.ready.is_pending());
        assert!(!observation.dispatch.is_pending());
    }
}
