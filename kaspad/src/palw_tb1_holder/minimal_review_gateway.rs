//! Independent one-seat G14 and Gate C full replay workers.
use super::*;
use kaspa_consensus_core::{Hash64, palw_minimal_review_v1::ReviewRoleV1};
use std::{io::Write, net::{SocketAddr, TcpStream}, path::PathBuf};
use misaka_palw_remote::tb1_exposure::resident_authority::MinimalGatewaySettingsV1 as Settings;
use misaka_palw_remote::tb1_exposure::minimal_review_vote::MinimalReviewPoll;
pub(super) struct Gateway {
    root:PathBuf, collectors:Vec<SocketAddr>, authority:super::worker_authority::Authority,
    polled:Option<Instant>, warned:Option<Instant>,
}
impl Gateway {
    pub(super) fn open(root:&Path,params:&Params)->io::Result<Option<Self>> {
        let Some(raw)=super::successor_exchange::funding::bounded_packet(&root.join("minimal-review-gateway.json"),4096)? else{return Ok(None)};
        let cfg:Settings=serde_json::from_slice(&raw)?;
        cfg.validate(3)?;
        if cfg.version!=3 || cfg.genesis!=params.genesis.hash || params.palw_fast_final600.is_none_or(|p|p.id()!=cfg.profile)
            || cfg.collectors.is_empty() || cfg.collectors.len()>4
            || cfg.collectors.iter().enumerate().any(|(i,a)|!a.ip().is_loopback()||a.port()==0||cfg.collectors[..i].contains(a)) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput,"minimal gateway requires adopted profile and bounded independent loopback collectors"));
        }
        if super::successor_exchange::funding::bounded_packet(&root.join("minimal-review-worker.json"),8192)?.is_none(){
            return Err(io::Error::new(io::ErrorKind::NotFound,"minimal gateway requires exact local replay settings"));
        }
        Ok(Some(Self{root:root.into(),collectors:cfg.collectors,authority:super::worker_authority::Authority::open_minimal(root,params)?,polled:None,warned:None}))
    }
    pub(super) fn poll(&mut self,native:&dyn ConsensusApi,params:&Params,tip:Hash64){
        if self.polled.is_some_and(|t|t.elapsed()<Duration::from_millis(500)){return;}
        self.polled=Some(Instant::now());
        if let Err(e)=self.poll_one(native,params,tip)
            && e.kind()!=io::ErrorKind::WouldBlock && self.warned.is_none_or(|t|t.elapsed()>=Duration::from_secs(30)) {
            warn!("[palw-minimal-review] full replay or approval delivery: {e}");self.warned=Some(Instant::now());
        }
    }
    fn poll_one(&mut self,native:&dyn ConsensusApi,params:&Params,tip:Hash64)->io::Result<()> {
        let (status,stable)=native.pruning_import_status().map_err(io::Error::other)?;
        if !stable || status.active.is_some() || status.utxos_started || status.utxos_imported { return Err(io::ErrorKind::WouldBlock.into()); }
        let epoch=status.epoch;
        let lane=super::claim_scan::Lane::Review;
        let scope=params.genesis.hash;
        let cursor=lane.resume(&self.root,scope,native,tip)?;
        let mut page=None;
        native.palw_tb1_read_schedule_state(tip,tip,&mut |state|{
            page=Some(state.minimal_pending_reviews_after(cursor,1)?);Ok(())
        })?;
        kaspa_consensus_core::palw_fast_worker_v1::current(native,tip,epoch)?;
        let page=page.ok_or(io::ErrorKind::WouldBlock)?;
        lane.save(&self.root,scope,tip,page.last().map(|set|set.source.claim))?;
        for set in page {
            for role in [ReviewRoleV1::G14,ReviewRoleV1::GateC] {
                let vote = match self.authority.poll_minimal(native,params,tip,set.source.claim,role,&self.root)? {
                    MinimalReviewPoll::Pending => continue,
                    MinimalReviewPoll::Mismatch { diagnostic, first_observation, persistence_error } => {
                        if let Some(kind) = persistence_error {
                            warn!("[palw-minimal-review] replay mismatch claim={} role={role:?} diagnostic write failed: {kind:?}", set.source.claim);
                        } else if first_observation {
                            warn!("[palw-minimal-review] complete replay mismatch claim={} role={role:?} journal={diagnostic}; awaiting independent Court evidence", set.source.claim);
                        }
                        continue;
                    }
                    MinimalReviewPoll::Approved(vote) => vote,
                };
                let mut frame=b"MNR3".to_vec();
                frame.extend_from_slice(&(vote.payload.len() as u32).to_le_bytes());frame.extend_from_slice(&vote.payload);
                if !self.authority.reserve_minimal_send(&self.root,&frame,kaspa_core::time::unix_now())?{continue;}
                let mut sent=false;let mut last=None;
                for peer in &self.collectors {
                    let result=(||->io::Result<()>{
                        let timeout=Duration::from_millis(250);
                        let mut socket=TcpStream::connect_timeout(peer,timeout)?;socket.set_write_timeout(Some(timeout))?;
                        socket.write_all(&frame)
                    })();
                    match result{Ok(())=>sent=true,Err(e)=>last=Some(e)}
                }
                if !sent && let Some(e)=last{return Err(e)}
            }
        }
        Ok(())
    }
}
