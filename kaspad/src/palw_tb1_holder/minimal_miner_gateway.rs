//! Original owner numerical accounting gateway; no role or payer key is delegated.
use super::gateway_delivery::{Delivery, Publication, prepare};
use super::*;
use kaspa_consensus_core::Hash64;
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
    fn read_settings(root: &Path, params: &Params) -> io::Result<Option<Settings>> {
        let Some(raw) = super::successor_exchange::funding::bounded_packet(&root.join("minimal-miner-gateway.json"), 4096)? else {
            return Ok(None);
        };
        let cfg: Settings = serde_json::from_slice(&raw)?;
        cfg.validate(2)?;
        if cfg.version != 2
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
        if super::successor_exchange::funding::bounded_packet(&root.join("minimal-miner-worker.json"), 8192)?.is_none() {
            return Err(io::Error::new(io::ErrorKind::NotFound, "minimal gateway requires exact local replay settings"));
        }
        Ok(Some(cfg))
    }

    pub(super) fn preflight(root: &Path, params: &Params) -> io::Result<bool> {
        let configured = Self::read_settings(root, params)?.is_some();
        if configured {
            super::worker_authority::Authority::preflight(root, params, 3)?;
        }
        Ok(configured)
    }

    pub(super) fn open(root: &Path, params: &Params) -> io::Result<Option<Self>> {
        let Some(cfg) = Self::read_settings(root, params)? else { return Ok(None) };
        Ok(Some(Self {
            root: root.into(),
            collectors: cfg.collectors,
            authority: super::worker_authority::Authority::open_miner(root, params)?,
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
                    warn!("[palw-minimal-owner] replay or delivery preparation: {e}");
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
        let lane = super::claim_scan::Lane::Owner;
        let scope = params.genesis.hash;
        let cursor = lane.resume(&self.root, scope, native, tip)?;
        let (page, next) = native.palw_qf1_live_original_page(tip, cursor)?;
        kaspa_consensus_core::palw_fast_worker_v1::current(native, tip, epoch)?;
        // A failed delivery must not skip every later row on a single-page chain.
        // Resume after the attempted claim on error, then wrap at the page end.
        let mut attempted = None;
        let result = (|| -> io::Result<Option<Delivery>> {
            for (claim, _) in page {
                attempted = Some(claim);
                let publication = Publication::capture(native, tip, epoch)?;
                let Some(vote) = self.authority.poll_miner(native, params, tip, claim, &self.root)? else { continue };
                let frame = super::minimal_wire::Kind::Miner.encode(&vote.payload, params.palw_fast_final600.and_then(|p| p.meter).ok_or(io::ErrorKind::InvalidInput)?.max_facts_bytes)?;
                if let Some(work) = prepare(&self.root, &self.collectors, frame, native, publication, |bytes| {
                    self.authority.reserve_miner_send(&self.root, bytes, kaspa_core::time::unix_now())
                })? {
                    return Ok(Some(work));
                }
            }
            Ok(None)
        })();
        // Continue after this exact claim on partial pages, including a
        // local reservation failure. Wrap at the next empty page.
        let after = match &result {
            Ok(None) => next,
            _ => attempted,
        };
        lane.save(&self.root, scope, tip, after)?;
        result
    }
}
