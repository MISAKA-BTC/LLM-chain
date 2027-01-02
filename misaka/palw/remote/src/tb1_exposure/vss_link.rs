//! Bootstrap private transport for dealer distribution and holder cross-checks.
//! Both ends resolve the roster from their own node configuration. The stream
//! owner bounds I/O time and closes the connection after this one record.
use super::{Tb1ExposureJournal, binding, invalid, options};
use kaspa_consensus_core::{
    config::params::Params,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_tb1::{
        Tb1Field,
        bootstrap::Tb1BootstrapPlan,
        freeze::{Tb1MiningPurpose, Tb1MiningRound},
        vss_holder::{VssHolder, bootstrap_dealer_pair},
    },
};
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87KeyPair, MLDSA87VerificationKey};
pub use misaka_palw_tb1_channel::{Phase, Progress as BootstrapProgress};
use misaka_palw_tb1_channel::Record;
use ring::{
    aead,
    rand::{SecureRandom, SystemRandom},
};
use std::{
    io::{self, Read, Write},
    os::unix::fs::MetadataExt,
};
use zeroize::Zeroizing;

pub(super) fn fresh_dealer_coefficients() -> io::Result<Zeroizing<Vec<u8>>> {
    let entropy = SystemRandom::new();
    let mut plain = Zeroizing::new(vec![0; 4 * 66]);
    for chunk in plain.chunks_exact_mut(66) {
        loop {
            entropy.fill(chunk).map_err(|_| io::Error::other("TB1 dealer entropy unavailable"))?;
            chunk[0] &= 1;
            if Tb1Field::from_bytes((&*chunk).try_into().unwrap()).is_some() {
                break;
            }
        }
    }
    Ok(plain)
}

pub struct BootstrapVssLink {
    round: Tb1MiningRound,
    dealer: u32,
    sender: u32,
    recipient: u32,
    phase: Phase,
    sender_key: MLDSA87VerificationKey,
    recipient_key: MLDSA87VerificationKey,
    record: Record,
}

impl BootstrapVssLink {
    pub fn new(
        params: &Params,
        plan: &Tb1BootstrapPlan,
        purpose: Tb1MiningPurpose,
        dealer: u32,
        sender: u32,
        recipient: u32,
        phase: Phase,
    ) -> io::Result<Self> {
        if kaspa_consensus_core::palw_tb1::bootstrap::holder_plan_at(params, u64::MAX) != Some(plan.id())
            || dealer as usize >= plan.holder_keys.len()
        {
            return Err(invalid("VSS link differs from node bootstrap"));
        }
        let domain = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
        let round = plan
            .rounds(domain.as_bytes())?
            .into_iter()
            .find(|r| r.purpose == purpose)
            .ok_or_else(|| invalid("unsupported VSS bootstrap purpose"))?;
        let key = |i: u32| {
            plan.holder_keys
                .get(i as usize)
                .copied()
                .map(MLDSA87VerificationKey::new)
                .ok_or_else(|| invalid("VSS peer outside bootstrap roster"))
        };
        // Exactly one distribution and one cross-check per ordered pair and dealer.
        let record = Record::new(round.id(), dealer, sender, recipient, phase, 0, 1)?;
        Ok(Self { round, dealer, sender, recipient, phase, sender_key: key(sender)?, recipient_key: key(recipient)?, record })
    }

    // Never carry a journal or borrowed dealer row across a socket wait.
    // Reopen the original input when the authenticated answer is applied.
    fn with_holder<T>(
        &self, journal: &Tb1ExposureJournal, plan: &Tb1BootstrapPlan, params: &Params,
        key: &MLDSA87KeyPair, storage: &[u8; 32],
        apply: impl FnOnce(&mut VssHolder<'_>) -> io::Result<T>,
    ) -> io::Result<T> {
        let (row, column) = journal.stored_dealer_input(params, plan, self.round.purpose, self.dealer, key, storage)?;
        let coordinates = Tb1BootstrapPlan::coordinates();
        let keys = plan.holder_keys.map(MLDSA87VerificationKey::new);
        let roster = kaspa_consensus_core::palw_tb1::qualification::Tb1Roster { coordinates: &coordinates, holder_keys: &keys, f: 1 };
        let mut holder = VssHolder::new(roster, self.round.id(), self.dealer, journal.slot, &row, &column)?;
        if holder.dealer_slot() != self.dealer || !holder.matches_enrollment(&self.round, journal.slot, &key.verification_key) {
            return Err(invalid("wrong bootstrap VSS cross-check holder"));
        }
        apply(&mut holder)
    }

    pub(super) fn advance_bootstrap(
        &self, progress: Option<BootstrapProgress>, stream: &mut (impl Read + Write), journal: &mut Tb1ExposureJournal,
        plan: &Tb1BootstrapPlan, params: &Params, key: &MLDSA87KeyPair, storage: &[u8; 32],
    ) -> io::Result<Option<BootstrapProgress>> {
        let sending = journal.slot == self.sender;
        self.enroll(journal, key, sending)?;
        let peer = if sending { &self.recipient_key } else { &self.sender_key };
        let state = if let Some(progress) = progress {
            progress
        } else {
            let body = if sending {
                let mut encoded = Zeroizing::new(Vec::with_capacity(4 * 66));
                match self.phase {
                    Phase::Dealer => {
                        let (row, column) = self.dealer_pair_at(journal, key, storage, self.recipient)?;
                        for field in row.into_iter().chain(column) { encoded.extend_from_slice(&field.to_bytes()); }
                    }
                    Phase::CrossCheck => {
                        self.with_holder(journal, plan, params, key, storage, |holder| {
                            let (a, b) = holder.cross_check_to(self.recipient).ok_or_else(|| invalid("VSS cross-check recipient missing"))?;
                            for field in [a, b] { encoded.extend_from_slice(&field.to_bytes()); }
                            Ok(())
                        })?;
                    }
                }
                self.reserve(journal, storage, &encoded)?;
                Some(encoded)
            } else {
                if matches!(self.phase, Phase::CrossCheck) {
                    self.with_holder(journal, plan, params, key, storage, |_| Ok(()))?;
                }
                None
            };
            self.record.begin_bootstrap(key, peer, body)?
        };
        self.record.advance_bootstrap(state, stream, key, peer, sending, |body| {
            self.enroll(journal, key, false)?;
            match self.phase {
                Phase::Dealer => {
                    Self::fields::<4>(body)?;
                    self.reserve(journal, storage, body)
                }
                Phase::CrossCheck => {
                    let [a, b] = Self::fields(body)?;
                    self.with_holder(journal, plan, params, key, storage, |holder| {
                        self.reserve(journal, storage, body)?;
                        holder.receive_cross_check(self.sender, (a, b))
                    })
                }
            }
        })
    }

    fn enroll(&self, journal: &Tb1ExposureJournal, local: &MLDSA87KeyPair, sending: bool) -> io::Result<()> {
        journal.check_halt()?;
        journal.check_journal_path()?;
        let (slot, key) = if sending { (self.sender, &self.sender_key) } else { (self.recipient, &self.recipient_key) };
        if journal.slot != slot || binding(&self.round.id(), key)? != journal.id || local.verification_key.as_slice() != key.as_slice()
        {
            return Err(invalid("VSS local signing key differs from enrollment"));
        }
        Ok(())
    }

    fn location(&self, journal: &Tb1ExposureJournal) -> (std::path::PathBuf, Vec<u8>) {
        let phase = self.phase as u8;
        let path = journal.path.with_extension(format!("tb1-vss-{}-{}-{}-{phase}", self.dealer, self.sender, self.recipient));
        let mut aad = b"MISAKA/private/TB1/VSS/sequence-zero/v1".to_vec();
        aad.extend_from_slice(&journal.id);
        for slot in [self.dealer, self.sender, self.recipient] {
            aad.extend_from_slice(&slot.to_be_bytes());
        }
        aad.push(phase);
        (path, aad)
    }

    fn stored(&self, journal: &Tb1ExposureJournal, storage_key: &[u8; 32]) -> io::Result<Zeroizing<Vec<u8>>> {
        let (path, aad) = self.location(journal);
        Self::read_record(
            journal,
            storage_key,
            &path,
            &aad,
            match self.phase {
                Phase::Dealer => 4 * 66,
                Phase::CrossCheck => 2 * 66,
            },
        )
    }

    fn read_record(
        journal: &Tb1ExposureJournal,
        storage_key: &[u8; 32],
        path: &std::path::Path,
        aad: &[u8],
        size: usize,
    ) -> io::Result<Zeroizing<Vec<u8>>> {
        let mut file = options().open(path)?;
        let held = file.metadata()?;
        if !held.is_file() || held.len() != (32 + size + 16) as u64 {
            return Err(invalid("incomplete VSS sequence reservation"));
        }
        let mut salt = [0; 32];
        file.read_exact(&mut salt)?;
        let mut body = Zeroizing::new(vec![0; size + 16]);
        file.read_exact(&mut body)?;
        super::vss_shares::record_key(storage_key, &salt, aad)?
            .open_in_place(aead::Nonce::assume_unique_for_key([0; 12]), aead::Aad::from(aad), &mut body)
            .map_err(|_| invalid("VSS private record authentication failed"))?;
        body.truncate(size);
        file.sync_all()?;
        journal.directory.sync_all()?;
        let named = std::fs::symlink_metadata(path)?;
        if (held.dev(), held.ino()) != (named.dev(), named.ino()) {
            return Err(invalid("VSS sequence reservation replaced"));
        }
        journal.check_journal_path()?;
        Ok(body)
    }

    /// The journal lease serializes writers. A retry after a killed writer
    /// either recovers the published record or replaces only the staging file.
    fn reserve(&self, journal: &Tb1ExposureJournal, storage_key: &[u8; 32], body: &[u8]) -> io::Result<()> {
        let (path, aad) = self.location(journal);
        Self::reserve_record(journal, storage_key, &path, &aad, body)
    }

    fn reserve_record(
        journal: &Tb1ExposureJournal,
        storage_key: &[u8; 32],
        path: &std::path::Path,
        aad: &[u8],
        body: &[u8],
    ) -> io::Result<()> {
        let mut pending = path.as_os_str().to_os_string();
        pending.push(".pending");
        let clear = || -> io::Result<()> {
            match std::fs::remove_file(&pending) {
                Ok(()) => journal.directory.sync_all(),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e),
            }
        };
        match Self::read_record(journal, storage_key, path, aad, body.len()) {
            Ok(saved) if saved.as_slice() == body => return clear(),
            Ok(_) => return Err(invalid("conflicting VSS sequence reservation")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => clear()?,
            Err(e) => return Err(e),
        }
        let mut salt = [0; 32];
        SystemRandom::new().fill(&mut salt).map_err(|_| io::Error::other("VSS entropy unavailable"))?;
        let mut sealed = Zeroizing::new(body.to_vec());
        super::vss_shares::record_key(storage_key, &salt, aad)?
            .seal_in_place_append_tag(aead::Nonce::assume_unique_for_key([0; 12]), aead::Aad::from(aad), &mut *sealed)
            .map_err(|_| invalid("VSS private record encryption failed"))?;
        let mut file = options().create_new(true).open(&pending)?;
        file.write_all(&salt)?;
        file.write_all(&sealed)?;
        file.sync_all()?;
        std::fs::hard_link(&pending, path)?;
        if Self::read_record(journal, storage_key, path, aad, body.len())?.as_slice() != body {
            return Err(invalid("VSS sequence readback differs"));
        }
        clear()
    }

    fn send(
        &self,
        stream: &mut (impl Read + Write),
        journal: &mut Tb1ExposureJournal,
        key: &MLDSA87KeyPair,
        storage_key: &[u8; 32],
        fields: impl IntoIterator<Item = Tb1Field>,
    ) -> io::Result<()> {
        self.enroll(journal, key, true)?;
        let body = Zeroizing::new(fields.into_iter().flat_map(|x| x.to_bytes()).collect::<Vec<_>>());
        self.reserve(journal, storage_key, &body)?;
        self.record.send(stream, key, &self.recipient_key, &body)
    }

    fn fields<const N: usize>(body: &[u8]) -> io::Result<[Tb1Field; N]> {
        if body.len() != N * 66 {
            return Err(invalid("unexpected VSS payload width"));
        }
        let mut fields = [Tb1Field::from_bytes(&[0; 66]).unwrap(); N];
        for (f, b) in fields.iter_mut().zip(body.chunks_exact(66)) {
            *f = Tb1Field::from_bytes(b.try_into().unwrap()).ok_or_else(|| invalid("noncanonical VSS field"))?;
        }
        Ok(fields)
    }

    fn receive<const N: usize, T>(
        &self,
        stream: &mut (impl Read + Write),
        journal: &mut Tb1ExposureJournal,
        key: &MLDSA87KeyPair,
        storage_key: &[u8; 32],
        apply: impl FnOnce([Tb1Field; N]) -> io::Result<T>,
    ) -> io::Result<T> {
        self.enroll(journal, key, false)?;
        self.record.receive(stream, key, &self.sender_key, |body| {
            let fields = Self::fields(body)?;
            self.reserve(journal, storage_key, body)?;
            apply(fields)
        })
    }

    pub fn send_cross_check(
        &self,
        stream: &mut (impl Read + Write),
        journal: &mut Tb1ExposureJournal,
        key: &MLDSA87KeyPair,
        storage_key: &[u8; 32],
        holder: &VssHolder<'_>,
    ) -> io::Result<()> {
        if !matches!(self.phase, Phase::CrossCheck)
            || holder.dealer_slot() != self.dealer
            || !holder.matches_enrollment(&self.round, self.sender, &self.sender_key)
        {
            return Err(invalid("wrong outgoing VSS cross-check"));
        }
        let (row, column) = holder.cross_check_to(self.recipient).ok_or_else(|| invalid("VSS cross-check recipient missing"))?;
        self.send(stream, journal, key, storage_key, [row, column])
    }
    pub fn receive_cross_check(
        &self,
        stream: &mut (impl Read + Write),
        journal: &mut Tb1ExposureJournal,
        key: &MLDSA87KeyPair,
        storage_key: &[u8; 32],
        holder: &mut VssHolder<'_>,
    ) -> io::Result<()> {
        if !matches!(self.phase, Phase::CrossCheck)
            || holder.dealer_slot() != self.dealer
            || !holder.matches_enrollment(&self.round, self.recipient, &self.recipient_key)
        {
            return Err(invalid("wrong incoming VSS cross-check"));
        }
        self.receive(stream, journal, key, storage_key, |[row, column]| holder.receive_cross_check(self.sender, (row, column)))
    }
    fn polynomial_location(&self, journal: &Tb1ExposureJournal, key: &MLDSA87KeyPair) -> io::Result<(std::path::PathBuf, Vec<u8>)> {
        self.enroll(journal, key, true)?;
        if !matches!(self.phase, Phase::Dealer) || self.sender != self.dealer {
            return Err(invalid("expected own dealer enrollment"));
        }
        let mut aad = b"MISAKA/private/TB1/dealer-polynomial/v1".to_vec();
        aad.extend_from_slice(&journal.id);
        aad.extend_from_slice(&self.dealer.to_be_bytes());
        Ok((journal.path.with_extension("tb1-polynomial"), aad))
    }

    /// Initial setup only. Recovery reads the original polynomial and fails if
    /// storage is missing. Never rotate a dealer secret within its round.
    pub fn provision_dealer(&self, journal: &mut Tb1ExposureJournal, key: &MLDSA87KeyPair, storage_key: &[u8; 32]) -> io::Result<()> {
        let (path, aad) = self.polynomial_location(journal, key)?;
        match Self::read_record(journal, storage_key, &path, &aad, 4 * 66) {
            Ok(saved) => return Self::reserve_record(journal, storage_key, &path, &aad, &saved),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
        let plain = fresh_dealer_coefficients()?;
        Self::reserve_record(journal, storage_key, &path, &aad, &plain)
    }

    /// Recover the original polynomial, derive only the peer's pair, then
    /// reserve and transmit it on the authenticated dealer channel.
    pub fn send_stored_dealer_pair(
        &self,
        stream: &mut (impl Read + Write),
        journal: &mut Tb1ExposureJournal,
        key: &MLDSA87KeyPair,
        storage_key: &[u8; 32],
    ) -> io::Result<()> {
        let (row, column) = self.dealer_pair_at(journal, key, storage_key, self.recipient)?;
        self.send_dealer_pair(stream, journal, key, storage_key, row, column)
    }

    /// Local holder input needs no network loopback.
    pub fn local_dealer_pair(
        &self,
        journal: &Tb1ExposureJournal,
        key: &MLDSA87KeyPair,
        storage_key: &[u8; 32],
    ) -> io::Result<([Tb1Field; 2], [Tb1Field; 2])> {
        self.dealer_pair_at(journal, key, storage_key, self.dealer)
    }

    fn dealer_pair_at(
        &self,
        journal: &Tb1ExposureJournal,
        key: &MLDSA87KeyPair,
        storage_key: &[u8; 32],
        slot: u32,
    ) -> io::Result<([Tb1Field; 2], [Tb1Field; 2])> {
        let (path, aad) = self.polynomial_location(journal, key)?;
        let bytes = Self::read_record(journal, storage_key, &path, &aad, 4 * 66)?;
        Ok(bootstrap_dealer_pair(Self::fields(&bytes)?, Tb1BootstrapPlan::coordinates()[slot as usize]))
    }

    pub fn send_dealer_pair(
        &self,
        stream: &mut (impl Read + Write),
        journal: &mut Tb1ExposureJournal,
        key: &MLDSA87KeyPair,
        storage_key: &[u8; 32],
        row: [Tb1Field; 2],
        column: [Tb1Field; 2],
    ) -> io::Result<()> {
        if !matches!(self.phase, Phase::Dealer) {
            return Err(invalid("wrong dealer distribution phase"));
        }
        self.send(stream, journal, key, storage_key, row.into_iter().chain(column))
    }
    pub fn receive_dealer_pair(
        &self,
        stream: &mut (impl Read + Write),
        journal: &mut Tb1ExposureJournal,
        key: &MLDSA87KeyPair,
        storage_key: &[u8; 32],
    ) -> io::Result<([Tb1Field; 2], [Tb1Field; 2])> {
        if !matches!(self.phase, Phase::Dealer) {
            return Err(invalid("wrong dealer distribution phase"));
        }
        self.receive(stream, journal, key, storage_key, |[a, b, c, d]| Ok(([a, b], [c, d])))
    }
    pub fn reopen_dealer_pair(
        &self,
        journal: &Tb1ExposureJournal,
        key: &MLDSA87KeyPair,
        storage_key: &[u8; 32],
    ) -> io::Result<([Tb1Field; 2], [Tb1Field; 2])> {
        self.enroll(journal, key, false)?;
        if !matches!(self.phase, Phase::Dealer) {
            return Err(invalid("wrong stored dealer phase"));
        }
        let [a, b, c, d] = Self::fields(&self.stored(journal, storage_key)?)?;
        Ok(([a, b], [c, d]))
    }
    pub fn reopen_cross_check(
        &self,
        journal: &Tb1ExposureJournal,
        key: &MLDSA87KeyPair,
        storage_key: &[u8; 32],
        holder: &mut VssHolder<'_>,
    ) -> io::Result<()> {
        self.enroll(journal, key, false)?;
        if !matches!(self.phase, Phase::CrossCheck)
            || self.dealer != holder.dealer_slot()
            || !holder.matches_enrollment(&self.round, self.recipient, &self.recipient_key)
        {
            return Err(invalid("wrong stored VSS cross-check"));
        }
        let [row, column] = Self::fields(&self.stored(journal, storage_key)?)?;
        holder.receive_cross_check(self.sender, (row, column))
    }
}

impl Tb1ExposureJournal {
    pub(super) fn stored_dealer_input(
        &self,
        params: &Params,
        plan: &Tb1BootstrapPlan,
        purpose: Tb1MiningPurpose,
        dealer: u32,
        key: &MLDSA87KeyPair,
        storage: &[u8; 32],
    ) -> io::Result<([Tb1Field; 2], [Tb1Field; 2])> {
        let slot = self.slot;
        // A dealer holds its own polynomial; every other holder has a
        // receipt of the authenticated pair addressed to that holder.
        let peer = if slot == dealer { (slot + 1) % plan.holder_keys.len() as u32 } else { slot };
        let pair_link = BootstrapVssLink::new(params, plan, purpose, dealer, dealer, peer, Phase::Dealer)?;
        if slot == dealer { pair_link.local_dealer_pair(self, key, storage) } else { pair_link.reopen_dealer_pair(self, key, storage) }
    }
}
