//! Independent selected P2 replay. The operator need not hold any TB1 dealer seat.
use super::gateway_delivery::{Delivery, Publication, prepare};
use super::*;
use kaspa_consensus_core::Hash64;

use std::{net::SocketAddr, path::PathBuf};

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Settings {
    version: u16,
    genesis: Hash64,
    profile: Hash64,
    collectors: Vec<SocketAddr>,
}

pub(super) struct Gateway {
    root: PathBuf,
    profile: Hash64,
    collectors: Vec<SocketAddr>,
    authority: super::worker_authority::Authority,
    polled: Option<Instant>,
    warned: Option<Instant>,
}

impl Gateway {
    fn read_settings(root: &Path, params: &Params) -> io::Result<Option<Settings>> {
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(root.join("gc2-panel-gateway.json"))
        {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            other => other?,
        };
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() > 4096 {
            return Err(io::Error::other("invalid P2 panel gateway settings file"));
        }
        let mut bytes = Vec::new();
        file.take(4097).read_to_end(&mut bytes)?;
        if bytes.len() > 4096 {
            return Err(io::Error::other("oversized P2 gateway settings"));
        }
        let cfg: Settings = serde_json::from_slice(&bytes)?;
        if cfg.version != 2
            || params.genesis.hash != cfg.genesis
            || !params.isolated_gc2_profile().is_some_and(|p| p.manifest().version == 2 && p.id() == cfg.profile)
            || cfg.collectors.is_empty()
            || cfg.collectors.len() > 4
            || cfg
                .collectors
                .iter()
                .enumerate()
                .any(|(i, a)| !a.ip().is_loopback() || a.port() == 0 || cfg.collectors[..i].contains(a))
        {
            return Err(io::Error::other(
                "P2 gateway requires the installed isolated profile and one to four independent loopback collectors",
            ));
        }
        if !root.join("gc2-panel-worker.json").try_exists()? {
            return Err(io::Error::other("P2 gateway needs gc2-panel-worker.json"));
        }
        Ok(Some(cfg))
    }

    pub(super) fn preflight(root: &Path, params: &Params) -> io::Result<bool> {
        let configured = Self::read_settings(root, params)?.is_some();
        if configured {
            super::worker_authority::Authority::preflight(root, params, 1)?;
        }
        Ok(configured)
    }

    pub(super) fn open(root: &Path, params: &Params) -> io::Result<Option<Self>> {
        let Some(cfg) = Self::read_settings(root, params)? else { return Ok(None) };
        Ok(Some(Self {
            root: root.to_path_buf(),
            profile: cfg.profile,
            collectors: cfg.collectors,
            authority: super::worker_authority::Authority::open(root, params)?,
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
                    warn!("[palw-gc2-panel] replay or delivery preparation: {e}");
                    self.warned = Some(Instant::now());
                }
                None
            }
        }
    }
    fn poll_one(&mut self, native: &dyn ConsensusApi, params: &Params, tip: Hash64) -> io::Result<Option<Delivery>> {
        let epoch = native.pruning_import_status().map_err(io::Error::other)?.0.epoch;
        kaspa_consensus_core::palw_fast_worker_v1::current(native, tip, epoch)?;
        let lane = super::claim_scan::Lane::Panel;
        let cursor = lane.resume(&self.root, self.profile, native, tip)?;
        let mut page = None;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            page = Some(state.gc2_certified_panel_slots_after_v2(tip, cursor, 1)?);
            Ok(())
        })?;
        let (slots, next) = page.ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "P2 slot page unavailable"))?;
        kaspa_consensus_core::palw_fast_worker_v1::current(native, tip, epoch)?;
        lane.save(&self.root, self.profile, tip, next)?;
        for slot in slots {
            let publication = Publication::capture(native, tip, epoch)?;
            let Some(vote) = self.authority.poll(native, params, tip, slot, &self.root)? else {
                continue;
            };
            let mut frame = b"TGC6".to_vec();
            frame.extend_from_slice(self.profile.as_byte_slice());
            frame.extend_from_slice(slot.as_byte_slice());
            borsh::to_writer(&mut frame, &vote)?;
            return prepare(&self.root, &self.collectors, frame, native, publication, |_| {
                self.authority.reserve_send(&self.root, self.profile, slot, &vote, kaspa_core::time::unix_now())
            });
        }
        Ok(None)
    }
}
