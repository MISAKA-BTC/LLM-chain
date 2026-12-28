//! A replay requires a selected role allocation. Gate C is queried only
//! for compatibility with contracts that actually carry that allocation.
use super::gateway_delivery::{Delivery, Publication, prepare};
use super::*;
use kaspa_consensus_core::{
    Hash64, palw_minimal_review_v1::{MinimalCandidateSetV1, ReviewRoleV1}, palw_state_v2::PalwChainStateV2,
};
use misaka_palw_remote::tb1_exposure::minimal_review_vote::{
    MinimalReviewPoll, MinimalReviewSettingsV2, read_replay_state, replay_candidate_daa,
};
use misaka_palw_remote::tb1_exposure::resident_authority::MinimalGatewaySettingsV1 as Settings;
use std::{net::SocketAddr, path::PathBuf};

// Probe at most eight selected Claims, one at a time. Only one Claim
// can enter the full replay / delivery path on this poll.
const SCAN_LIMIT: usize = 8;

struct Probe {
    claim: Hash64,
    roles: io::Result<Vec<ReviewRoleV1>>,
}

fn scan(
    mut after: Option<Hash64>,
    mut read: impl FnMut(Option<Hash64>) -> io::Result<Option<Probe>>,
) -> io::Result<(Option<Hash64>, Option<Probe>)> {
    for _ in 0..SCAN_LIMIT {
        let Some(probe) = read(after)? else { return Ok((None, None)) };
        if after.is_some_and(|last| probe.claim <= last) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "non-advancing minimal review cursor"));
        }
        after = Some(probe.claim);
        // Persist progress before reporting a per-Claim failure, as for
        // replay failures. No error or completion is written to the cursor.
        match &probe.roles {
            Ok(roles) if roles.is_empty() => continue,
            // A per-row wait can yield. read_replay_state still rejects
            // the *whole* scan on a changed parent, epoch or generation.
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
            _ => return Ok((after, Some(probe))),
        }
    }
    Ok((after, None))
}

fn local_roles(
    native: &dyn ConsensusApi, params: &Params, state: &PalwChainStateV2, set: &MinimalCandidateSetV1, operator: Hash64,
) -> io::Result<Vec<ReviewRoleV1>> {
    let mut roles = Vec::new();
    if params.palw_fast_final600.is_none_or(|p| p.id() != set.source.profile) {
        return Ok(roles);
    }
    let claim = set.source.claim;
    for role in [ReviewRoleV1::G14, ReviewRoleV1::GateC] {
        let Some((seat, start)) = state.minimal_review_allocation_with_clock(claim, role)? else { continue };
        if state.minimal_review_signed_approval(claim, role)?.is_some() { continue; }
        let Some(selected) = seat.selected() else { continue };
        let candidate = set.candidates.iter().find(|c| c.panel_id == selected)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing selected review candidate"))?;
        if candidate.operator_id != operator { continue; }
        let locator = kaspa_consensus_core::palw_fast_worker_v1::minimal_review::replay_locator(state, claim, role, seat.id())?;
        if locator.is_none() { continue; }
        match replay_candidate_daa(native, params, state, &seat, start, set.policy.response_timeout_ms) {
            Ok(Some(_)) => roles.push(role),
            Ok(None) => (),
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Unsupported) => (),
            Err(e) => return Err(e),
        }
    }
    Ok(roles)
}

pub(super) struct Gateway {
    operator: Hash64,
    root: PathBuf,
    collectors: Vec<SocketAddr>,
    authority: super::worker_authority::Authority,
    polled: Option<Instant>,
    warned: Option<Instant>,
}
impl Gateway {
    fn read_settings(root: &Path, params: &Params) -> io::Result<Option<(Settings, MinimalReviewSettingsV2)>> {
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
        let raw = super::successor_exchange::funding::bounded_packet(&root.join("minimal-review-worker.json"), 8192)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "minimal gateway requires exact local replay settings"))?;
        let worker: MinimalReviewSettingsV2 = serde_json::from_slice(&raw)?;
        if worker.version != 3 || worker.genesis != cfg.genesis || worker.profile != cfg.profile || worker.operator == Hash64::default() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "minimal review worker differs from the gateway"));
        }
        Ok(Some((cfg, worker)))
    }

    pub(super) fn preflight(root: &Path, params: &Params) -> io::Result<bool> {
        let configured = Self::read_settings(root, params)?.is_some();
        if configured {
            super::worker_authority::Authority::preflight(root, params, 2)?;
        }
        Ok(configured)
    }

    pub(super) fn open(root: &Path, params: &Params) -> io::Result<Option<Self>> {
        let Some((cfg, worker)) = Self::read_settings(root, params)? else { return Ok(None) };
        Ok(Some(Self {
            operator: worker.operator,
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
        read_replay_state(native, tip, epoch, &mut |state| {
            if page.is_some() || state.last_point().is_none_or(|p| p.block != tip) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            page = Some(scan(cursor, |after| {
                let Some(set) = state.minimal_pending_reviews_after(after, 1)?.pop() else { return Ok(None) };
                let claim = set.source.claim;
                let roles = local_roles(native, params, state, &set, self.operator);
                Ok(Some(Probe { claim, roles }))
            })?);
            Ok(())
        })?;
        let (after, selected) = page.ok_or(io::ErrorKind::WouldBlock)?;
        lane.save(&self.root, scope, tip, after)?;
        if let Some(Probe { claim, roles }) = selected {
            // The probe authorizes nothing. The ordinary worker rereads the
            // selected seat, clocks, signed policy and exact journal bytes.
            for role in roles? {
                let publication = Publication::capture(native, tip, epoch)?;
                let vote = match self.authority.poll_minimal(native, params, tip, claim, role, &self.root)? {
                    MinimalReviewPoll::Pending => continue,
                    MinimalReviewPoll::Mismatch { diagnostic, first_observation, persistence_error } => {
                        if let Some(kind) = persistence_error {
                            warn!(
                                "[palw-minimal-review] replay mismatch claim={} role={role:?} diagnostic write failed: {kind:?}",
                                claim
                            );
                        } else if first_observation {
                            warn!(
                                "[palw-minimal-review] complete replay mismatch claim={} role={role:?} journal={diagnostic}; awaiting independent Court evidence",
                                claim
                            );
                        }
                        continue;
                    }
                    MinimalReviewPoll::Approved(vote) => vote,
                };
                let frame = super::minimal_wire::Kind::Approval.encode(&vote.payload, 0)?;
                if let Some(work) = prepare(&self.root, &self.collectors, frame, native, publication, |bytes| {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn h(n: u64) -> Hash64 { Hash64::from_u64_word(n) }

    #[test]
    fn scan_yields_to_a_later_local_job_without_advancing_past_it() {
        let mut n = 0;
        let (after, selected) = scan(None, |_| {
            n += 1;
            Ok(Some(Probe { claim: h(n), roles: Ok(if n < 3 { vec![] } else { vec![ReviewRoleV1::G14] }) }))
        }).unwrap();
        assert_eq!(after, Some(h(3)));
        assert_eq!(selected.unwrap().roles.unwrap(), vec![ReviewRoleV1::G14]);
        assert_eq!(n, 3);
    }

    #[test]
    fn row_material_wait_does_not_consume_a_later_claim_or_retire_the_first() {
        let (after, selected) = scan(None, |cursor| {
            Ok(Some(match cursor {
                None => Probe { claim: h(1), roles: Err(io::ErrorKind::WouldBlock.into()) },
                Some(id) if id == h(1) => Probe { claim: h(2), roles: Ok(vec![ReviewRoleV1::G14]) },
                _ => unreachable!(),
            }))
        }).unwrap();
        assert_eq!(selected.unwrap().claim, h(2));
        let (wrap, none) = scan(after, |_| Ok(None)).unwrap();
        assert!(none.is_none());
        let (_, restored) = scan(wrap, |cursor| {
            assert!(cursor.is_none());
            Ok(Some(Probe { claim: h(1), roles: Ok(vec![ReviewRoleV1::G14]) }))
        }).unwrap();
        assert_eq!(restored.unwrap().claim, h(1));
    }

    #[test]
    fn bounded_scan_rotates_after_waiting_and_revisits_failed_work_on_wrap() {
        let mut n = 0;
        let (after, selected) = scan(None, |_| {
            n += 1;
            Ok(Some(Probe { claim: h(n), roles: Ok(vec![]) }))
        }).unwrap();
        assert_eq!(n, 8);
        assert_eq!(after, Some(h(8)));
        assert!(selected.is_none());
        let (after, selected) = scan(after, |cursor| {
            assert_eq!(cursor, Some(h(8)));
            Ok(Some(Probe { claim: h(9), roles: Err(io::ErrorKind::InvalidData.into()) }))
        }).unwrap();
        assert_eq!(selected.unwrap().roles.unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(after, Some(h(9)));
        assert!(scan(after, |_| Ok(Some(Probe { claim: h(9), roles: Ok(vec![]) }))).is_err());
        assert_eq!(scan(after, |_| Ok(None)).unwrap().0, None);
        assert!(scan(None, |_| Err(io::ErrorKind::WouldBlock.into())).is_err());
    }
}
