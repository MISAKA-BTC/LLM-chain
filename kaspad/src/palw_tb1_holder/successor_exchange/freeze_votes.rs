//! A freeze can participate in peer exchange only after the original custody
//! worker has durably reserved and signed the selected close on this view.
use super::{TimedStream, handover_votes::read_record, retain_once};
use kaspa_consensus_core::{
    Hash64,
    palw_tb1::short_freeze::{CERTIFICATE_BYTES, ShortFreeze, VOTE_BYTES},
};
use std::{
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub(super) const TAG: &[u8; 4] = b"SFV1";

struct Ballot {
    view: (Hash64, u64),
    statement: ShortFreeze,
    own_vote: Vec<u8>,
}

#[derive(Default)]
pub(super) struct Exchange {
    ballots: [Option<Ballot>; 3],
    next_route: usize,
    last_send: Option<Instant>,
}

impl Exchange {
    pub fn reserved(&mut self, tip: Hash64, epoch: u64, statement: ShortFreeze, own_vote: Vec<u8>) {
        let index = statement.purpose.ordinal() as usize;
        self.ballots[index] = Some(Ballot { view: (tip, epoch), statement, own_vote });
    }

    pub fn funded_packet(&self, view: (Hash64, u64),
        epoch: &kaspa_consensus_core::palw_tb1::vss_public::successor_ready::CommonVssEpoch,
        purpose: kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose, dir: &Path) -> io::Result<Option<Vec<u8>>> {
        let Some(ballot) = &self.ballots[purpose.ordinal() as usize] else { return Ok(None) };
        if ballot.view != view || ballot.statement.assignment != epoch.assignment || ballot.statement.round != epoch.round_ref(purpose) {
            return Ok(None);
        }
        let name = format!("freeze-certificate-{}.packet", ballot.statement.round);
        let Some(raw) = read_record::<CERTIFICATE_BYTES>(&dir.join(name))? else { return Ok(None) };
        ballot.statement.verify_packet(&epoch.keys, &raw)?;
        Ok(Some(raw.to_vec()))
    }

    pub fn receive(
        &self,
        stream: &mut impl Read,
        root: &Path,
        view: (Hash64, u64),
        assignment: Hash64,
        local: usize,
        keys: &[[u8; 2592]; 4],
        current: impl Fn() -> io::Result<()>,
    ) -> io::Result<()> {
        let bad = || io::Error::new(io::ErrorKind::InvalidData, "wrong TB1 freeze ballot route or local reservation");
        let mut route = [0; 2];
        let mut round = [0; 64];
        stream.read_exact(&mut route)?;
        stream.read_exact(&mut round)?;
        let signer = usize::from(route[0]);
        if signer >= 4 || signer == local || usize::from(route[1]) != local {
            return Err(bad());
        }
        let ballot = self
            .ballots
            .iter()
            .flatten()
            .find(|b| b.view == view && b.statement.assignment == assignment && b.statement.round == Hash64::from_bytes(round))
            .ok_or_else(bad)?;
        let mut vote = [0; VOTE_BYTES];
        stream.read_exact(&mut vote)?;
        ballot.statement.verify_vote(keys, signer, &vote)?;
        let directory = ballot.directory(root);
        current()?;
        retain_once(&directory, &ballot.filename(signer), &vote)?;
        ballot.collect(&directory, keys, current)
    }

    pub fn poll(
        &mut self,
        root: &Path,
        view: (Hash64, u64),
        assignment: Hash64,
        seat: usize,
        peers: &[SocketAddr; 4],
        keys: &[[u8; 2592]; 4],
        current: impl Fn() -> io::Result<()>,
    ) -> io::Result<()> {
        if self.last_send.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
            return Ok(());
        }
        let route = (0..12).map(|offset| (self.next_route + offset) % 12).find(|i| {
            i % 4 != seat && self.ballots[i / 4].as_ref().is_some_and(|b| b.view == view && b.statement.assignment == assignment)
        });
        let Some(route) = route else { return Ok(()) };
        self.next_route = (route + 1) % 12;
        self.last_send = Some(Instant::now());
        let ballot = self.ballots[route / 4].as_ref().unwrap();
        let peer = route % 4;
        let directory = ballot.directory(root);
        let quorum = ballot.collect(&directory, keys, &current);
        current()?;
        let timeout = Duration::from_millis(500);
        let sent =
            TcpStream::connect_timeout(&peers[peer], timeout).and_then(|s| TimedStream::new(s, timeout)).and_then(|mut stream| {
                stream.write_all(TAG)?;
                stream.write_all(&[seat as u8, peer as u8])?;
                stream.write_all(ballot.statement.round.as_byte_slice())?;
                stream.write_all(&ballot.own_vote)
            });
        quorum.and(sent)
    }
}

impl Ballot {
    fn directory(&self, root: &Path) -> PathBuf {
        root.join(format!("common-tb1-{}", self.statement.assignment))
    }
    fn filename(&self, seat: usize) -> String {
        format!("freeze-vote-{}-{seat}", self.statement.round)
    }

    fn collect(&self, directory: &Path, keys: &[[u8; 2592]; 4], current: impl Fn() -> io::Result<()>) -> io::Result<()> {
        let filename = format!("freeze-certificate-{}.packet", self.statement.round);
        if let Some(packet) = read_record::<CERTIFICATE_BYTES>(&directory.join(&filename))? {
            return self.statement.verify_packet(keys, &packet);
        }
        let mut rows = [None; 4];
        for (seat, row) in rows.iter_mut().enumerate() {
            *row = match read_record::<VOTE_BYTES>(&directory.join(self.filename(seat))) {
                Ok(record) => record,
                Err(e) if e.kind() == io::ErrorKind::InvalidData => None,
                Err(e) => return Err(e),
            };
        }
        let Some(packet) = self.statement.packet_from_votes(keys, rows.each_ref().map(|r| r.as_ref().map(|v| v.as_slice())))? else {
            return Ok(());
        };
        current()?;
        retain_once(directory, &filename, &packet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_tb1::{rebootstrap::RecoveryPurpose, short_freeze::DOMAIN};
    use libcrux_ml_dsa::ml_dsa_87;

    #[test]
    fn each_reserved_purpose_collects_matching_peers_and_recovers_the_first_quorum() {
        let h = Hash64::from_u64_word;
        let view = (h(9), 11);
        let assignment = h(14);
        let local = 1;
        let keys = [1, 2, 3, 4].map(|seed| ml_dsa_87::generate_key_pair([seed; 32]));
        let public = keys.each_ref().map(|k| k.verification_key.as_slice().try_into().unwrap());
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join(format!("common-tb1-{assignment}"));
        std::fs::create_dir(&directory).unwrap();
        let mut exchange = Exchange::default();
        for purpose in RecoveryPurpose::ORDERED {
            let round = h(20 + purpose.ordinal());
            let statement = ShortFreeze { network: h(1), ruleset: h(2), assignment, purpose, round, close: h(61), freeze_id: h(91) };
            let vote = |seat: usize| {
                let mut v = vec![seat as u8];
                v.extend_from_slice(
                    ml_dsa_87::sign(&keys[seat].signing_key, &statement.message(), DOMAIN, [0; 32]).unwrap().as_slice(),
                );
                v
            };
            let mut rows: [Vec<u8>; 4] = std::array::from_fn(vote);
            let own = std::mem::take(&mut rows[local]);
            retain_once(&directory, &format!("freeze-vote-{round}-{local}"), &own).unwrap();
            exchange.reserved(view.0, view.1, statement, own);
            let send = |seat: usize, label: usize, wanted_view, succeed| {
                let wire = [[label as u8, local as u8].as_slice(), round.as_byte_slice(), &rows[seat]].concat();
                exchange.receive(&mut wire.as_slice(), root.path(), wanted_view, assignment, local, &public, || {
                    if succeed { Ok(()) } else { Err(io::Error::other("tip changed")) }
                })
            };
            let packet = directory.join(format!("freeze-certificate-{round}.packet"));
            assert!(send(2, 2, (h(8), view.1), true).is_err());
            assert!(send(2, 2, (view.0, view.1 + 1), true).is_err());
            assert!(send(2, 0, view, true).is_err());
            assert!(send(2, 2, view, false).is_err());
            assert!(!directory.join(format!("freeze-vote-{round}-2")).exists());
            send(2, 2, view, true).unwrap();
            assert!(!packet.exists());
            send(3, 3, view, true).unwrap();
            let saved = std::fs::read(&packet).unwrap();
            send(0, 0, view, true).unwrap();
            assert_eq!(saved, std::fs::read(&packet).unwrap());
            let ballot = exchange.ballots[purpose.ordinal() as usize].as_ref().unwrap();
            ballot.collect(&directory, &public, || Ok(())).unwrap();
            let mut corrupt = saved;
            corrupt[0] ^= 1;
            std::fs::write(&packet, corrupt).unwrap();
            assert!(ballot.collect(&directory, &public, || Ok(())).is_err());
        }
    }
}
