//! A freeze can participate in peer exchange only after the original custody
//! worker has durably reserved and signed the selected close on this view.
use super::{RecoveryPurpose, dial::{Dials, Push}, handover_votes::read_record, retain_once};
use kaspa_consensus_core::{
    Hash64,
    palw_tb1::short_freeze::{CERTIFICATE_BYTES, ShortFreeze, VOTE_BYTES},
};
use std::{
    io::{self, Read},
    net::SocketAddr,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub(super) const TAG: &[u8; 4] = b"SFV1";
pub(super) const ORIGINAL_TAG: &[u8; 4] = b"SFV2";

struct Ballot {
    view: (Hash64, u64),
    statement: ShortFreeze,
    own_vote: Vec<u8>,
}

#[derive(Default)]
pub(super) struct Exchange {
    ballots: std::collections::BTreeMap<(Hash64, u64), Ballot>,
    view: Option<(Hash64, u64)>,
    routes: std::collections::BTreeMap<Hash64, (usize, Instant)>,
    dials: [Dials<Push>; 2],
}

impl Exchange {
    pub fn reserved(&mut self, tip: Hash64, epoch: u64, statement: ShortFreeze, own_vote: Vec<u8>) {
        let view = (tip, epoch);
        if self.view != Some(view) {
            self.routes.retain(|id, _| self.ballots.range((*id, 0)..=(*id, u64::MAX)).next().is_some());
            self.ballots.clear();
            self.view = Some(view);
        }
        self.ballots.insert((statement.assignment, statement.purpose.ordinal()), Ballot { view, statement, own_vote });
    }

    pub fn funded_packet(&self, view: (Hash64, u64),
        epoch: &kaspa_consensus_core::palw_tb1::vss_public::successor_ready::CommonVssEpoch,
        purpose: kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose, dir: &Path) -> io::Result<Option<Vec<u8>>> {
        let Some(ballot) = self.ballots.get(&(epoch.assignment, purpose.ordinal())) else { return Ok(None) };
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
        check: impl Fn(RecoveryPurpose) -> io::Result<()>,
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
        let ballot = self.ballots.range((assignment, 0)..=(assignment, u64::MAX))
            .map(|(_, ballot)| ballot)
            .find(|b| b.view == view && b.statement.round == Hash64::from_bytes(round))
            .ok_or_else(bad)?;
        let mut vote = [0; VOTE_BYTES];
        stream.read_exact(&mut vote)?;
        ballot.statement.verify_vote(keys, signer, &vote)?;
        let directory = ballot.directory(root);
        let current = || check(ballot.statement.purpose);
        current()?;
        retain_once(&directory, &ballot.filename(signer), &vote)?;
        ballot.collect(&directory, keys, current)
    }

    pub(super) fn cancel_original(&mut self) { self.dials[1] = Default::default(); }
    pub(super) fn cancel_current(&mut self) { self.dials[0] = Default::default(); }
    pub(super) fn reap(&mut self) { for dials in &mut self.dials { dials.reap(); } }
    pub(super) fn finished(&self) -> bool { self.dials.iter().any(Dials::finished) }
    pub(super) fn original_pending(&self) -> bool { self.dials[1].pending() }

    pub fn poll(
        &mut self,
        root: &Path,
        native: &dyn kaspa_consensus_core::api::ConsensusApi,
        view: (Hash64, u64),
        epoch: &kaspa_consensus_core::palw_tb1::vss_public::successor_ready::CommonVssEpoch,
        seat: usize,
        peers: &[SocketAddr; 4],
        original: bool,
        resume_only: bool,
        wake: &super::dial::Wake,
        writes: &mut super::response::OneWay,
    ) -> io::Result<()> {
        let assignment = epoch.assignment;
        let dials = &mut self.dials[usize::from(original)];
        let routes = if original { 8 } else { 12 };
        dials.retain(|k, peer, address| k.assignment == assignment && k.import == view.1 && k.seat == seat
            && k.route < routes && k.route % 4 == peer && peer != seat && peers[peer] == address);
        let connected = dials.take(|_| true);
        let prior = self.routes.get(&assignment).copied();
        let route = if let Some(ready) = &connected {
            ready.key.route
        } else {
            if resume_only || prior.is_some_and(|(_, t)| t.elapsed() < Duration::from_secs(1)) {
                return Ok(());
            }
            let Some(route) = (0..routes).map(|offset| (prior.map_or(0, |(next, _)| next) + offset) % routes)
                .find(|&route| route % 4 != seat && !dials.busy(route % 4) && !writes.busy(route % 4)
                    && self.ballots.get(&(assignment, RecoveryPurpose::ORDERED[route / 4].ordinal()))
                        .is_some_and(|b| b.view == view)) else { return Ok(()) };
            route
        };
        let peer = route % 4;
        let Some(ballot) = self.ballots.get(&(assignment, RecoveryPurpose::ORDERED[route / 4].ordinal()))
            .filter(|b| b.view == view) else { return Ok(()) };
        let key = Push { assignment, import: view.1, seat, route, round: ballot.statement.round,
            close: ballot.statement.close, freeze: Some(ballot.statement.freeze_id) };
        let directory = ballot.directory(root);
        let end = epoch.plan.rounds[route / 4].deadline_exclusive_daa;
        let generation = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
        let check = move |api: &dyn kaspa_consensus_core::api::ConsensusApi| {
            super::Exchange::ballot_current(api, view.0, view.1, generation, end)
        };
        let current = || check(native);
        let quorum = ballot.collect(&directory, &epoch.keys, &current);
        current()?;
        let timeout = Duration::from_millis(500);
        let Some(ready) = connected else {
            self.routes.insert(assignment, ((route + 1) % routes, Instant::now()));
            return quorum.and(dials.start(key, peer, peers[peer], timeout, wake.clone()));
        };
        if ready.key != key { return quorum; }
        let sent = super::timing::timed("freeze_vote_connect_write_us", || {
            let stream = ready.stream(timeout)?;
            let (tag, id): (&[u8], &[u8]) = if original { (ORIGINAL_TAG, assignment.as_byte_slice()) } else { (TAG, &[][..]) };
            writes.dispatch(native, peer, stream, [tag, id, &[seat as u8, peer as u8],
                ballot.statement.round.as_byte_slice(), &ballot.own_vote], check)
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
                exchange.receive(&mut wire.as_slice(), root.path(), wanted_view, assignment, local, &public, |checked| {
                    assert!(checked == purpose, "freeze vote checked against the wrong recovery purpose");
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
            let ballot = exchange.ballots.get(&(assignment, purpose.ordinal())).unwrap();
            ballot.collect(&directory, &public, || Ok(())).unwrap();
            let mut corrupt = saved;
            corrupt[0] ^= 1;
            std::fs::write(&packet, corrupt).unwrap();
            assert!(ballot.collect(&directory, &public, || Ok(())).is_err());
        }
    }
}
