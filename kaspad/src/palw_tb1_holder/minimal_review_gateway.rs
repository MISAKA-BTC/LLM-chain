//! A replay requires a selected role allocation. Gate C is queried only
//! for compatibility with contracts that actually carry that allocation.
use super::gateway_delivery::{Delivery, prepare};
use super::*;
use kaspa_consensus_core::{Hash64, palw_minimal_review_v1::ReviewRoleV1};
use misaka_palw_remote::tb1_exposure::minimal_review_vote::MinimalReviewPoll;
use misaka_palw_remote::tb1_exposure::resident_authority::MinimalGatewaySettingsV1 as Settings;
use std::{net::SocketAddr, path::PathBuf};
pub(super) struct Gateway {
    root: PathBuf,
    collectors: Vec<SocketAddr>,
    authority: super::worker_authority::Authority,
    polled: Option<Instant>,
    warned: Option<Instant>,
}
impl Gateway {
    pub(super) fn open(root: &Path, params: &Params) -> io::Result<Option<Self>> {
        let Some(raw) = super::successor_exchange::funding::bounded_packet(&root.join("minimal-review-gateway.json"), 4096)? else {
            return Ok(None);
        };
        let cfg: Settings = serde_json::from_slice(&raw)?;
        cfg.validate(3)?;
        if cfg.version != 3
            || cfg.genesis != params.genesis.hash
            || params.palw_fast_final600.is_none_or(|p| p.id() != cfg.profile)
            || cfg.collectors.is_empty()
            || cfg.collectors.len() > 4
            || cfg
                .collectors
                .iter()
                .enumerate()
                .any(|(i, a)| !a.ip().is_loopback() || a.port() == 0 || cfg.collectors[..i].contains(a))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "minimal gateway requires adopted profile and bounded independent loopback collectors",
            ));
        }
        if super::successor_exchange::funding::bounded_packet(&root.join("minimal-review-worker.json"), 8192)?.is_none() {
            return Err(io::Error::new(io::ErrorKind::NotFound, "minimal gateway requires exact local replay settings"));
        }
        Ok(Some(Self {
            root: root.into(),
            collectors: cfg.collectors,
            authority: super::worker_authority::Authority::open_minimal(root, params)?,
            polled: None,
            warned: None,
        }))
    }
    pub(super) fn poll(&mut self, native: &dyn ConsensusApi, params: &Params, tip: Hash64) -> Option<Delivery> {
        if self.polled.is_some_and(|t| t.elapsed() < Duration::from_millis(500)) {
            return None;
        }
        self.polled = Some(Instant::now());
        match self.poll_one(native, params, tip) {
            Ok(delivery) => delivery,
            Err(e) => {
                if e.kind() != io::ErrorKind::WouldBlock && self.warned.is_none_or(|t| t.elapsed() >= Duration::from_secs(30)) {
                    warn!("[palw-minimal-review] replay or delivery preparation: {e}");
                    self.warned = Some(Instant::now());
                }
                None
            }
        }
    }
    fn poll_one(&mut self, native: &dyn ConsensusApi, params: &Params, tip: Hash64) -> io::Result<Option<Delivery>> {
        let (status, stable) = native.pruning_import_status().map_err(io::Error::other)?;
        if !stable || status.active.is_some() || status.utxos_started || status.utxos_imported {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let epoch = status.epoch;
        let lane = super::claim_scan::Lane::Review;
        let scope = params.genesis.hash;
        let cursor = lane.resume(&self.root, scope, native, tip)?;
        let mut page = None;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            page = Some(state.minimal_pending_reviews_after(cursor, 1)?);
            Ok(())
        })?;
        kaspa_consensus_core::palw_fast_worker_v1::current(native, tip, epoch)?;
        let page = page.ok_or(io::ErrorKind::WouldBlock)?;
        lane.save(&self.root, scope, tip, page.last().map(|set| set.source.claim))?;
        for set in page {
            for role in [ReviewRoleV1::G14, ReviewRoleV1::GateC] {
                let vote = match self.authority.poll_minimal(native, params, tip, set.source.claim, role, &self.root)? {
                    MinimalReviewPoll::Pending => continue,
                    MinimalReviewPoll::Mismatch { diagnostic, first_observation, persistence_error } => {
                        if let Some(kind) = persistence_error {
                            warn!(
                                "[palw-minimal-review] replay mismatch claim={} role={role:?} diagnostic write failed: {kind:?}",
                                set.source.claim
                            );
                        } else if first_observation {
                            warn!(
                                "[palw-minimal-review] complete replay mismatch claim={} role={role:?} journal={diagnostic}; awaiting independent Court evidence",
                                set.source.claim
                            );
                        }
                        continue;
                    }
                    MinimalReviewPoll::Approved(vote) => vote,
                };
                let frame = super::minimal_wire::Kind::Approval.encode(&vote.payload, 0)?;
                if let Some(work) = prepare(&self.root, &self.collectors, frame, native, tip, epoch, |bytes| {
                    self.authority.reserve_minimal_send(&self.root, bytes, kaspa_core::time::unix_now())
                })? {
                    return Ok(Some(work));
                }
            }
        }
        // Only use an idle turn, after all selected roles and any retained
        // delivery. An unallocated candidate never enters the signature path.
        self.authority.preload_minimal(native, params, tip, epoch, &self.root)?;
        Ok(None)
    }
}
