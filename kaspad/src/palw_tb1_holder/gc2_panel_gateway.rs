//! Independent selected P2 replay. The operator need not hold any TB1 dealer seat.
use super::*;
use kaspa_consensus_core::Hash64;
use misaka_palw_remote::tb1_exposure::gc2_panel_vote::SignedPanelVoteV2;
use std::{
    io::Write,
    net::{SocketAddr, TcpStream},
    path::PathBuf,
};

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
    cursor: Option<Hash64>,
    polled: Option<Instant>,
    warned: Option<Instant>,
}

impl Gateway {
    pub(super) fn open(root: &Path, params: &Params) -> io::Result<Option<Self>> {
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
        Ok(Some(Self {
            root: root.to_path_buf(),
            profile: cfg.profile,
            collectors: cfg.collectors,
            authority: super::worker_authority::Authority::open(root, params)?,
            cursor: None,
            polled: None,
            warned: None,
        }))
    }
    pub(super) fn poll(&mut self, native: &dyn ConsensusApi, params: &Params, tip: Hash64) {
        if self.polled.is_some_and(|t| t.elapsed() < Duration::from_millis(500)) {
            return;
        }
        self.polled = Some(Instant::now());
        if let Err(e) = self.poll_one(native, params, tip)
            && e.kind() != io::ErrorKind::WouldBlock
            && self.warned.is_none_or(|t| t.elapsed() >= Duration::from_secs(30))
        {
            warn!("[palw-gc2-panel] replay or vote delivery: {e}");
            self.warned = Some(Instant::now());
        }
    }
    fn poll_one(&mut self, native: &dyn ConsensusApi, params: &Params, tip: Hash64) -> io::Result<()> {
        let mut page = None;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            page = Some(state.gc2_certified_panel_slots_after_v2(tip, self.cursor, 1)?);
            Ok(())
        })?;
        let (slots, next) = page.ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "P2 slot page unavailable"))?;
        self.cursor = next;
        for slot in slots {
            let Some(vote) = self.authority.poll(native, params, tip, slot, &self.root)? else {
                continue;
            };
            if !self.authority.reserve_send(&self.root, self.profile, slot, &vote, kaspa_core::time::unix_now())? {
                continue;
            }
            let mut sent = false;
            let mut last = None;
            for peer in &self.collectors {
                match send_vote(*peer, self.profile, slot, &vote) {
                    Ok(()) => sent = true,
                    Err(e) => last = Some(e),
                }
            }
            if !sent && let Some(e) = last {
                return Err(e);
            }
        }
        Ok(())
    }
}

fn send_vote(peer: SocketAddr, profile: Hash64, slot: Hash64, vote: &SignedPanelVoteV2) -> io::Result<()> {
    let timeout = Duration::from_millis(250);
    let mut socket = TcpStream::connect_timeout(&peer, timeout)?;
    socket.set_write_timeout(Some(timeout))?;
    socket.write_all(b"TGC6")?;
    socket.write_all(profile.as_byte_slice())?;
    socket.write_all(slot.as_byte_slice())?;
    borsh::to_writer(&mut socket, vote)
}
