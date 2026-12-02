//! The lower seat opens each bounded exchange. A receiver may request a
//! delivery again after restart; custody verifies the original private record.
use super::{read_configuration, read_key, vss_exchange::TimedStream};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    config::{genesis::PALW_T12_GENESIS, params::Params},
    palw_tb1::rebootstrap::{HolderLease, RecoveryPurpose, RecoveryReceipt},
};
use libcrux_ml_dsa::ml_dsa_65::{self, MLDSA65VerificationKey};
use misaka_palw_remote::tb1_exposure::successor_dealer::DealerChannel;
use std::{
    fs::OpenOptions,
    io::{self, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    slot: usize,
    peers: [SocketAddr; 4],
    successor: Hash64,
}

pub(super) struct Exchange {
    settings: Settings,
    root: PathBuf,
    listener: TcpListener,
    cursor: usize,
    done: [bool; 24],
    accept_first: bool,
    last_warning: Option<Instant>,
}

impl Exchange {
    pub(super) fn open(root: &Path, params: &Params) -> io::Result<Option<Self>> {
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(root.join("successor-peers.json"))
        {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        if !file.metadata()?.is_file() || file.metadata()?.len() > 4096 || params.genesis.hash != PALW_T12_GENESIS.hash {
            return Err(io::Error::other("invalid testnet-12 successor configuration"));
        }
        let settings: Settings = serde_json::from_reader(file.take(4097))?;
        if settings.slot >= 4 || settings.peers.iter().enumerate().any(|(i, p)| p.port() == 0 || settings.peers[..i].contains(p)) {
            return Err(io::Error::other("expected four distinct successor endpoints"));
        }
        let listener = TcpListener::bind(settings.peers[settings.slot])?;
        listener.set_nonblocking(true)?;
        Ok(Some(Self { settings, root: root.into(), listener, cursor: 0, done: [false; 24], accept_first: true, last_warning: None }))
    }

    pub(super) fn poll(&mut self, native: &dyn ConsensusApi) {
        if let Err(e) = self.tick(native) {
            if self.last_warning.is_none_or(|t| t.elapsed() >= Duration::from_secs(30)) {
                kaspa_core::warn!("[palw-tb1-holder] successor dealer exchange: {e}");
                self.last_warning = Some(Instant::now());
            }
        }
    }

    fn tick(&mut self, native: &dyn ConsensusApi) -> io::Result<()> {
        let (status, stable) = native.pruning_import_status().map_err(io::Error::other)?;
        if !stable || status.active.is_some() || status.utxos_started || status.utxos_imported {
            return Ok(());
        }
        let tip = native.get_sink();
        let Some(receipt) = native.palw_tb1_initial_recovery(tip)? else { return Ok(()) };
        if receipt.statement.successor != self.settings.successor
            || !native.is_chain_ancestor_of(receipt.block, native.finality_point()).map_err(io::Error::other)?
        {
            return Ok(());
        }
        let head = native.get_header(tip).map_err(io::Error::other)?;
        let eligible = |p: usize| {
            head.blue_score < receipt.plan.rounds[p].vss_and_freeze_blue[0] && head.daa_score < receipt.plan.rounds[p].release_from_daa
        };
        if !(0..3).any(eligible) {
            return Ok(());
        }
        let slot = self.settings.slot;
        let next = (0..24).map(|n| (self.cursor + n) % 24).find(|&i| i % 4 > slot && !self.done[i] && eligible(i / 8));
        let incoming = if self.accept_first || next.is_none() {
            match self.listener.accept() {
                Ok((s, _)) => Some(s),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => None,
                Err(e) => return Err(e),
            }
        } else {
            None
        };
        self.accept_first = !self.accept_first;
        let timeout = Duration::from_secs(2);
        let (mut stream, header, index) = if let Some(socket) = incoming {
            let mut stream = TimedStream::new(socket, timeout)?;
            let mut h = [0u8; 3];
            stream.read_exact(&mut h)?;
            (stream, h, None)
        } else if let Some(i) = next {
            self.cursor = (i + 1) % 24;
            let peer = i % 4;
            let (dealer, recipient) = if i % 8 < 4 { (slot, peer) } else { (peer, slot) };
            let h = [(i / 8) as u8, dealer as u8, recipient as u8];
            let mut stream = TimedStream::new(TcpStream::connect_timeout(&self.settings.peers[peer], timeout)?, timeout)?;
            stream.write_all(&h)?;
            (stream, h, Some(i))
        } else {
            return Ok(());
        };
        let [p, d, r] = header.map(usize::from);
        if p >= 3 || d >= 4 || r >= 4 || d == r || (d != slot && r != slot) || (index.is_none() && d.min(r) >= slot) || !eligible(p) {
            return Err(io::Error::other("invalid or closed successor dealer route"));
        }
        let (current, stable) = native.pruning_import_status().map_err(io::Error::other)?;
        if !stable
            || current.active.is_some()
            || current.utxos_started
            || current.utxos_imported
            || current.epoch != status.epoch
            || native.get_sink() != tip
        {
            return Ok(());
        }
        self.transfer(&receipt, RecoveryPurpose::ORDERED[p], d, r, &mut stream)?;
        if let Some(i) = index {
            self.done[i] = true;
        }
        Ok(())
    }

    fn transfer(
        &self,
        receipt: &RecoveryReceipt,
        purpose: RecoveryPurpose,
        d: usize,
        r: usize,
        stream: &mut TimedStream,
    ) -> io::Result<()> {
        let lease = |s| read_configuration::<HolderLease>(&self.root.join(format!("lease-{s}.borsh")));
        let public = |s| -> io::Result<MLDSA65VerificationKey> {
            let bytes: [u8; 1952] = read_configuration(&self.root.join(format!("channel-{s}-{}.pub", purpose.name())))?;
            Ok(MLDSA65VerificationKey::new(bytes))
        };
        let (dl, rl) = (lease(d)?, lease(r)?);
        let link = DealerChannel::open(receipt, purpose, (d, &dl, public(d)?), (r, &rl, public(r)?))?;
        let key = ml_dsa_65::generate_key_pair(read_key(&self.root.join(format!("channel-{}.seed", purpose.name())))?);
        let storage = read_key(&self.root.join("storage.key"))?;
        if self.settings.slot == d {
            link.send(stream, &key, &self.root, &storage)
        } else {
            link.receive(stream, &key, &self.root, &storage)
        }
    }
}
