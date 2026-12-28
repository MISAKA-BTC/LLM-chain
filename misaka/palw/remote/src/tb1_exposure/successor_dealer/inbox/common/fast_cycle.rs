//! Fresh repeated-cycle custody, isolated from every prior ROLE purpose.
//! A lost or fork-conflicting directory never samples a replacement polynomial.

use super::*;
use crate::tb1_exposure::Tb1ExposureJournal;
use kaspa_consensus_core::{
    palw_fast_final600::{ConsensusTimeMs, ExecutionRoundRefV2, PurposeV2},
    palw_tb1::qualification::Tb1Roster,
};
use sha3::{Digest, Sha3_512};
use std::{os::unix::fs::PermissionsExt, path::PathBuf};

mod publication;

const STORAGE_BINDING: &str = "fast-cycle-tb1-storage-binding";

pub struct DealerPlan<'a> {
    pub lease: Hash64,
    /// Native Original claim; excludes fork-specific candidate/freezing hashes from the local lock.
    pub review_claim: Option<Hash64>,
    pub round: &'a ExecutionRoundRefV2,
    pub phases_ms: [u64; 6],
    pub roster_keys: &'a [MLDSA87VerificationKey; 4],
    pub channel_keys: &'a [[u8; 2592]; 4],
}

/// Access to a pinned local assignment. Polynomial bytes stay in encrypted
/// custody and are used by the existing authenticated private dealer transfer.
pub struct DealerCustody<'a> {
    directory: PathBuf,
    round: Hash64,
    private_scope: Hash64,
    roster_keys: &'a [MLDSA87VerificationKey; 4],
    binding: [u8; 64],
    exchange_until_ms: u64,
    seat: usize,
    holder_key: &'a MLDSA87VerificationKey,
    channel_keys: &'a [[u8; 2592]; 4],
}

impl<'a> DealerCustody<'a> {
    fn for_plan(root: &Path, plan: &DealerPlan<'a>, seat: usize) -> io::Result<Self> {
        plan.round.validate().map_err(invalid)?;
        let holder_key = plan.roster_keys.get(seat).ok_or_else(|| invalid("invalid cycle dealer seat"))?;
        let roster = Tb1Roster { coordinates: &Tb1BootstrapPlan::coordinates(), holder_keys: plan.roster_keys, f: 1 };
        roster.root().map_err(|_| invalid("invalid cycle holder roster"))?;
        let purpose_and_time = if let Some(claim) = plan.review_claim {
            claim != Hash64::default() && matches!(plan.round.purpose, PurposeV2::Panel | PurposeV2::GateC)
                && plan.phases_ms[0] == plan.round.start_ms && plan.phases_ms[5] < plan.round.end_exclusive_ms
        } else {
            matches!(plan.round.purpose, PurposeV2::Exec | PurposeV2::Panel | PurposeV2::Market(0..=2559)) && plan.phases_ms[5] < plan.round.start_ms
        };
        if plan.lease == Hash64::default()
            || !purpose_and_time
            || !plan.phases_ms.windows(2).all(|w| w[0] < w[1])
            || plan.channel_keys.iter().any(|key| *key == [0; 2592])
            || plan.channel_keys.iter().collect::<std::collections::BTreeSet<_>>().len() != 4
        {
            return Err(invalid("invalid original repeated-cycle dealer plan"));
        }
        let round = plan.round.id();
        // Slot excludes fork-specific plan hashes: another fork cannot obtain
        // new coefficients for the same signed lease/sequence/purpose.
        let slot = if let Some(claim) = plan.review_claim {
            Hash64::from_bytes(Sha3_512::new()
                .chain_update(b"MISAKA/PALW/MinimalGC2/local-dealer-slot/v2")
                .chain_update(plan.lease.as_byte_slice()).chain_update(claim.as_byte_slice())
                .chain_update(plan.round.purpose.domain()).finalize().into())
        } else if let PurposeV2::Market(index) = plan.round.purpose {
            Hash64::from_bytes(Sha3_512::new()
                .chain_update(b"MISAKA/T13-MARKET-1/local-dealer-slot")
                .chain_update(plan.lease.as_byte_slice()).chain_update(plan.round.cycle_sequence.to_be_bytes())
                .chain_update(index.to_be_bytes()).finalize().into())
        } else {
            Hash64::from_bytes(Sha3_512::new()
                .chain_update(b"MISAKA/PALW/FastFinal600/local-dealer-slot/v1")
                .chain_update(plan.lease.as_byte_slice()).chain_update(plan.round.cycle_sequence.to_be_bytes())
                .chain_update(plan.round.purpose.domain()).finalize().into())
        };
        let mut binding = Sha3_512::new()
            .chain_update(b"MISAKA/PALW/FastFinal600/local-dealer-binding/v1")
            .chain_update(plan.lease.as_byte_slice())
            .chain_update(round.as_byte_slice())
            .chain_update(borsh::to_vec(&plan.phases_ms)?)
            .chain_update([seat as u8]);
        for key in plan.roster_keys {
            binding.update(key.as_slice());
        }
        for key in plan.channel_keys {
            binding.update(key);
        }
        Ok(Self {
            directory: root.join(format!("fast-cycle-tb1-{slot}")),
            round,
            private_scope: Hash64::from_bytes(
                Sha3_512::new()
                    .chain_update(b"MISAKA/PALW/FastFinal600/private-channel/v1")
                    .chain_update(plan.lease.as_byte_slice())
                    .chain_update(round.as_byte_slice())
                    .chain_update(plan.round.purpose.domain())
                    .finalize()
                    .into(),
            ),
            roster_keys: plan.roster_keys,
            binding: binding.finalize().into(),
            exchange_until_ms: plan.phases_ms[1],
            seat,
            holder_key,
            channel_keys: plan.channel_keys,
        })
    }

    /// Initial enrollment only. The same exact assignment may resume a
    /// partially provisioned directory, even after the exchange cutoff.
    pub fn prepare(root: &Path, plan: &DealerPlan<'a>, seat: usize, now: ConsensusTimeMs, storage: &[u8; 32]) -> io::Result<Self> {
        let custody = Self::for_plan(root, plan, seat)?;
        if now.0 < plan.phases_ms[0] {
            return Err(invalid("cycle private exchange has not opened"));
        }
        custody.open(root, storage, Some(now.0))?;
        Ok(custody)
    }

    /// Resume is unable to replace lost custody or sample fresh coefficients.
    pub fn resume(root: &Path, plan: &DealerPlan<'a>, seat: usize, storage: &[u8; 32]) -> io::Result<Self> {
        let custody = Self::for_plan(root, plan, seat)?;
        custody.open(root, storage, None)?;
        Ok(custody)
    }

    pub fn resume_release_journal(&self, storage: &[u8; 32]) -> io::Result<Tb1ExposureJournal> {
        self.open(self.custody_root(), storage, None)?;
        Tb1ExposureJournal::resume(&self.directory, self.round.as_byte_slice(), self.holder_key, self.seat as u32)
    }

    pub fn transfer_dealer_pair(
        &self,
        now: ConsensusTimeMs,
        sender: usize,
        recipient: usize,
        key: &MLDSA87KeyPair,
        storage: &[u8; 32],
        stream: &mut (impl Read + Write),
    ) -> io::Result<()> {
        finished(self.advance_transfer(now, None, sender, recipient, key, storage, stream, None)?)
    }

    /// Transfer the authenticated cross-check for one original dealer. The
    /// private record is bound to the full isolated protocol, not merely the
    /// narrower dealer descriptor shared by another possible profile.
    pub fn transfer_cross_check(
        &self,
        now: ConsensusTimeMs,
        dealer: usize,
        sender: usize,
        recipient: usize,
        key: &MLDSA87KeyPair,
        storage: &[u8; 32],
        stream: &mut (impl Read + Write),
    ) -> io::Result<()> {
        finished(self.advance_transfer(now, Some(dealer), sender, recipient, key, storage, stream, None)?)
    }

    /// Reopen the pinned custody on every step. The continuation is bound
    /// to the private scope including the lease, full round and purpose.
    pub fn advance_transfer(
        &self, now: ConsensusTimeMs, dealer: Option<usize>, sender: usize, recipient: usize,
        key: &MLDSA87KeyPair, storage: &[u8; 32], stream: &mut (impl Read + Write),
        progress: Option<CommonProgress>,
    ) -> io::Result<Option<CommonProgress>> {
        if now.0 > self.exchange_until_ms || dealer.is_some_and(|i| i >= 4) {
            return Err(invalid("Fast cycle private transfer outside the original dealer window"));
        }
        self.open(self.custody_root(), storage, None)?;
        let sender_key = *self.channel_keys.get(sender).ok_or_else(|| invalid("invalid Fast cycle dealer sender"))?;
        let receiver_key = *self.channel_keys.get(recipient).ok_or_else(|| invalid("invalid Fast cycle dealer recipient"))?;
        transfer_bound_in_scope(
            &self.directory, self.round, self.private_scope, dealer, sender, recipient, self.seat,
            [MLDSA87VerificationKey::new(sender_key), MLDSA87VerificationKey::new(receiver_key)],
            key, storage, stream, progress,
        )
    }

    /// Scheduling only. A cross-check cannot be sent until this seat has
    /// received the dealer row. Never infer availability from the TCP receipt
    /// alone; the transfer will independently reopen the exact row.
    pub fn cross_source_present(&self, dealer: usize, storage: &[u8; 32]) -> io::Result<bool> {
        if dealer >= 4 {
            return Err(invalid("unknown Fast cycle cross-check dealer"));
        }
        self.open(self.custody_root(), storage, None)?;
        Ok(self.received_pair(dealer, storage, true)?.is_some())
    }

    fn received_pair(
        &self, dealer: usize, storage: &[u8; 32], defer_missing: bool,
    ) -> io::Result<Option<([Tb1Field; 2], [Tb1Field; 2])>> {
        match pair(&self.directory, self.round, dealer, self.seat, storage) {
            // Missing local coefficients or custody metadata are always
            // errors. Only a not-yet-delivered remote row can yield.
            Err(e) if defer_missing && dealer != self.seat && e.kind() == io::ErrorKind::NotFound => Ok(None),
            other => other.map(Some),
        }
    }

    /// Borrow decrypted private material only while the native phase callback
    /// is active. Missing cross-checks remain absent; VssHolder requires them
    /// before any complaint, Consistent, or Ready can claim completion.
    pub fn with_holder<T>(
        &self,
        dealer: usize,
        storage: &[u8; 32],
        action: impl FnOnce(&kaspa_consensus_core::palw_tb1::vss_holder::VssHolder<'_>, Option<[Tb1Field; 4]>) -> io::Result<T>,
    ) -> io::Result<T> {
        self.inspect_holder(dealer, storage, false, action)?.ok_or_else(|| invalid("missing required Fast cycle private input"))
    }

    // In independent rounds a missing delivery may block this dealer only.
    // Never skip malformed material, a failed storage check or a native error.
    fn inspect_holder<T>(
        &self,
        dealer: usize,
        storage: &[u8; 32],
        defer_missing: bool,
        action: impl FnOnce(&kaspa_consensus_core::palw_tb1::vss_holder::VssHolder<'_>, Option<[Tb1Field; 4]>) -> io::Result<T>,
    ) -> io::Result<Option<T>> {
        use kaspa_consensus_core::palw_native_resource_v1::reserve_native_pending_requests_v1;
        use kaspa_consensus_core::palw_tb1::vss_holder::VssHolder;
        if dealer >= 4 {
            return Err(invalid("unknown Fast cycle private dealer"));
        }
        self.open(self.custody_root(), storage, None)?;
        let lease = reserve_native_pending_requests_v1((4 * size_of::<Option<(Tb1Field, Tb1Field)>>()) as u64)
            .map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why.to_string()))?;
        let Some((row, column)) = self.received_pair(dealer, storage, defer_missing)? else { return Ok(None) };
        let coordinates = Tb1BootstrapPlan::coordinates();
        let roster = Tb1Roster { coordinates: &coordinates, holder_keys: self.roster_keys, f: 1 };
        let mut holder = VssHolder::new(roster, self.round.as_bytes(), dealer as u32, self.seat as u32, &row, &column)?;
        let mut complete = true;
        for peer in (0..4).filter(|&peer| peer != self.seat) {
            match receipt::read::<2>(&entry(&self.directory, self.round, b"cross", dealer, self.seat, peer), storage) {
                Ok([row, column]) => holder.receive_cross_check(peer as u32, (row, column))?,
                Err(why) if why.kind() == io::ErrorKind::NotFound => complete = false,
                Err(why) => return Err(why),
            }
        }
        if defer_missing && !complete {
            return Ok(None);
        }
        let coefficients = if dealer == self.seat {
            Some(entry(&self.directory, self.round, b"coeff", dealer, dealer, dealer).read::<4>(storage)?)
        } else {
            None
        };
        if let Some(lease) = &lease {
            lease.materialized_v1();
        }
        action(&holder, coefficients).map(Some)
    }

    fn custody_root(&self) -> &Path {
        self.directory.parent().expect("Fast cycle custody directory has its enrollment root")
    }

    fn open(&self, root: &Path, storage: &[u8; 32], provision_at: Option<u64>) -> io::Result<()> {
        if *storage == [0; 32] {
            return Err(invalid("invalid Fast cycle dealer storage key"));
        }
        let root_fd = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY).open(root)?;
        // SAFETY: root_fd remains open until all slot and index mutations complete.
        if unsafe { libc::flock(root_fd.as_raw_fd(), libc::LOCK_EX) } != 0 {
            return Err(io::Error::last_os_error());
        }

        let root_binding = storage_binding(storage);
        let marker = self.directory.with_extension("provisioned");
        match std::fs::symlink_metadata(&self.directory) {
            Ok(info) if info.is_dir() && info.mode() & 0o077 == 0 => verify_marker(&root.join(STORAGE_BINDING), &root_binding)?,
            Ok(_) => return Err(invalid("invalid Fast cycle dealer custody directory")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                match std::fs::symlink_metadata(&marker) {
                    Ok(_) => return Err(invalid("previously provisioned Fast cycle dealer custody is missing")),
                    Err(error) if error.kind() == io::ErrorKind::NotFound => (),
                    Err(error) => return Err(error),
                }
                if provision_at.is_none_or(|now| now > self.exchange_until_ms) {
                    return Err(invalid("Fast cycle dealer custody is missing or new enrollment has expired"));
                }
                retain_once(root, STORAGE_BINDING, &root_binding)?;
                self.stage(root, storage, &fresh_dealer_coefficients()?)?;
            }
            Err(error) => return Err(error),
        }
        self.finish(root, &root_fd, storage)
    }

    fn stage(&self, root: &Path, storage: &[u8; 32], bytes: &[u8]) -> io::Result<()> {
        let temporary = tempfile::tempdir_in(root)?;
        std::fs::set_permissions(temporary.path(), std::fs::Permissions::from_mode(0o700))?;
        let record = entry(temporary.path(), self.round, b"coeff", self.seat, self.seat, self.seat);
        save(&record, storage, bytes, decode_fields::<4>(bytes)?)?;
        Tb1ExposureJournal::provision(temporary.path(), self.round.as_byte_slice(), self.holder_key, self.seat as u32)?;
        retain_once(temporary.path(), PENDING_MARKER, &self.binding)?;
        std::fs::rename(temporary.path(), &self.directory)
    }

    fn finish(&self, root: &Path, root_fd: &File, storage: &[u8; 32]) -> io::Result<()> {
        let marker = self.directory.with_extension("provisioned");
        let complete = match verify_marker(&marker, &self.binding) {
            Ok(()) => true,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                verify_marker(&self.directory.join(PENDING_MARKER), &self.binding)?;
                false
            }
            Err(error) => return Err(error),
        };
        let coeff = entry(&self.directory, self.round, b"coeff", self.seat, self.seat, self.seat).read::<4>(storage)?;
        let secret = Zeroizing::new(coeff[0].to_bytes());
        let tag = dealer_secret_tag(storage, &secret);
        let index = format!("fast-cycle-tb1-material-{tag}");
        if complete {
            verify_marker(&root.join(&index), &self.binding)?;
        } else {
            // A partially restored directory without its original exposure
            // journal cannot become an active dealer.
            drop(Tb1ExposureJournal::resume(&self.directory, self.round.as_byte_slice(), self.holder_key, self.seat as u32)?);
            // First make the staged assignment durable. An interrupted
            // publication always resumes with this ciphertext and identity.
            root_fd.sync_all()?;
            retain_once(root, &index, &self.binding)?;
        }
        finish_publication(root_fd, &self.directory, &marker, &self.binding)
    }
}

fn storage_binding(storage: &[u8; 32]) -> [u8; 64] {
    *blake2b_simd::Params::new().key(storage).hash(b"MISAKA/PALW/FastFinal600/dealer-root-binding/v1").as_array()
}

/// A local, keyed index of the dealer constant. It intentionally omits
/// RoundRef so a renamed assignment cannot use the same constant. The index
/// is never published and does not authenticate previously exposed rounds.
fn dealer_secret_tag(storage: &[u8; 32], constant: &[u8; 66]) -> Hash64 {
    let tag = blake2b_simd::Params::new()
        .key(storage)
        .to_state()
        .update(b"MISAKA/PALW/FastFinal600/local-dealer-constant/v1")
        .update(constant)
        .finalize();
    Hash64::from_bytes(*tag.as_array())
}

// These records use a new AEAD associated-data domain. The full v2 round
// binds network, profile, lease context, purpose, cycle and original anchor.
fn entry(dir: &Path, round: Hash64, kind: &[u8], dealer: usize, holder: usize, peer: usize) -> Delivery {
    let mut aad = b"MISAKA/PALW/FastFinal600/private-custody/v1".to_vec();
    aad.extend(round.as_bytes());
    aad.extend(kind);
    aad.extend([dealer as u8, holder as u8, peer as u8]);
    Delivery { path: dir.join(blake2b_simd::blake2b(&aad).to_hex().as_str()), aad }
}
fn pair(dir: &Path, round: Hash64, dealer: usize, holder: usize, storage: &[u8; 32]) -> io::Result<([Tb1Field; 2], [Tb1Field; 2])> {
    if dealer == holder {
        Ok(bootstrap_dealer_pair(
            entry(dir, round, b"coeff", dealer, holder, holder).read(storage)?,
            Tb1BootstrapPlan::coordinates()[holder],
        ))
    } else {
        let [a, b, c, d] = receipt::read(&entry(dir, round, b"row", dealer, holder, dealer), storage)?;
        Ok(([a, b], [c, d]))
    }
}
fn transfer_bound_in_scope(
    dir: &Path,
    round: Hash64,
    wire_scope: Hash64,
    cross_dealer: Option<usize>,
    sender: usize,
    recipient: usize,
    local: usize,
    keys: [MLDSA87VerificationKey; 2],
    own: &MLDSA87KeyPair,
    storage: &[u8; 32],
    stream: &mut (impl Read + Write),
    progress: Option<CommonProgress>,
) -> io::Result<Option<CommonProgress>> {
    let dealer = cross_dealer.unwrap_or(sender);
    if dealer >= 4
        || sender >= 4
        || recipient >= 4
        || sender == recipient
        || (local != sender && local != recipient)
        || own.verification_key.as_slice() != keys[usize::from(local == recipient)].as_slice()
    {
        return Err(invalid("invalid new-cycle authenticated private route"));
    }
    let cross = cross_dealer.is_some();
    let record = Record::new(
        wire_scope.as_bytes(),
        dealer as u32,
        sender as u32,
        recipient as u32,
        if cross { Phase::CrossCheck } else { Phase::Dealer },
        0,
        1,
    )?;
    let sending = local == sender;
    record.advance_common(progress, stream, own, &keys[usize::from(sending)], sending, || {
        let mut body = Zeroizing::new(Vec::new());
        if cross {
            for v in cross_values(pair(dir, round, dealer, sender, storage)?, recipient) {
                body.extend(v.to_bytes());
            }
        } else {
            let coeff = entry(dir, round, b"coeff", dealer, dealer, dealer).read(storage)?;
            let (row, col) = bootstrap_dealer_pair(coeff, Tb1BootstrapPlan::coordinates()[recipient]);
            for v in row.into_iter().chain(col) {
                body.extend(v.to_bytes());
            }
        }
        Ok(body)
    }, |body| {
        let out = entry(dir, round, if cross { b"cross" } else { b"row" }, dealer, recipient, sender);
        receipt::retain_inbound(&out, storage, body, cross)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use libcrux_ml_dsa::ml_dsa_87;
    struct Fixture {
        keys: [MLDSA87VerificationKey; 4],
        channels: [[u8; 2592]; 4],
        round: ExecutionRoundRefV2,
    }
    impl Fixture {
        fn new() -> Self {
            let h = Hash64::from_u64_word;
            Self {
                keys: [1, 2, 3, 4].map(|s| ml_dsa_87::generate_key_pair([s; 32]).verification_key),
                channels: [5, 6, 7, 8].map(|s| *ml_dsa_87::generate_key_pair([s; 32]).verification_key.as_ref()),
                round: ExecutionRoundRefV2 {
                    version: 2,
                    network: h(1),
                    profile: h(2),
                    role_assignment: h(3),
                    role_epoch: 1,
                    cycle_sequence: 2,
                    purpose: PurposeV2::Exec,
                    source_anchor: h(4),
                    context_commitment: h(5),
                    start_ms: 700,
                    end_exclusive_ms: 1240,
                },
            }
        }
        fn plan<'a>(&'a self, round: &'a ExecutionRoundRefV2) -> DealerPlan<'a> {
            DealerPlan {
                lease: Hash64::from_u64_word(6),
                review_claim: None,
                round,
                phases_ms: [100, 200, 300, 400, 500, 600],
                roster_keys: &self.keys,
                channel_keys: &self.channels,
            }
        }
    }
    #[test]
    fn fresh_cycle_and_purpose_are_isolated_but_the_same_slot_cannot_resample_after_a_fork() {
        let root = tempfile::tempdir().unwrap();
        let f = Fixture::new();
        let storage = [22; 32];
        let first = DealerCustody::prepare(root.path(), &f.plan(&f.round), 0, ConsensusTimeMs(101), &storage).unwrap();
        let coeff = entry(&first.directory, first.round, b"coeff", 0, 0, 0).read::<4>(&storage).unwrap();
        let resumed = DealerCustody::resume(root.path(), &f.plan(&f.round), 0, &storage).unwrap();
        assert_eq!(coeff, entry(&resumed.directory, resumed.round, b"coeff", 0, 0, 0).read::<4>(&storage).unwrap());
        let fork = ExecutionRoundRefV2 { source_anchor: Hash64::from_u64_word(99), ..f.round };
        assert!(DealerCustody::prepare(root.path(), &f.plan(&fork), 0, ConsensusTimeMs(101), &storage).is_err());
        let panel = ExecutionRoundRefV2 { purpose: PurposeV2::Panel, ..f.round };
        let next = ExecutionRoundRefV2 { cycle_sequence: 3, ..f.round };
        for round in [panel, next] {
            let other = DealerCustody::prepare(root.path(), &f.plan(&round), 0, ConsensusTimeMs(101), &storage).unwrap();
            assert_ne!(first.private_scope, other.private_scope);
            assert_ne!(coeff, entry(&other.directory, other.round, b"coeff", 0, 0, 0).read::<4>(&storage).unwrap());
        }
        std::fs::remove_dir_all(&first.directory).unwrap();
        assert!(DealerCustody::prepare(root.path(), &f.plan(&f.round), 0, ConsensusTimeMs(102), &storage).is_err());
    }
    #[test]
    fn market_custody_separates_concurrent_boundaries_and_refuses_a_new_branch_binding() {
        let root = tempfile::tempdir().unwrap();
        let f = Fixture::new();
        let storage = [31;32];
        let make = |i| ExecutionRoundRefV2 { purpose: PurposeV2::Market(i), ..f.round };
        let mut paths = std::collections::BTreeSet::new();
        for r in [f.round,make(0),make(1),make(10)] {
            let custody = DealerCustody::prepare(root.path(), &f.plan(&r), 0, ConsensusTimeMs(101), &storage).unwrap();
            assert!(paths.insert(custody.directory.clone()));
        }
        let altered = ExecutionRoundRefV2 { source_anchor: Hash64::from_u64_word(17), ..make(1) };
        assert!(DealerCustody::prepare(root.path(), &f.plan(&altered), 0, ConsensusTimeMs(102), &storage).is_err());
        assert!(DealerCustody::resume(root.path(), &f.plan(&make(1)), 0, &storage).is_ok());
    }
    #[test]
    fn wall_phase_bounds_and_cross_round_aead_fail_closed() {
        let root = tempfile::tempdir().unwrap();
        let f = Fixture::new();
        let storage = [23; 32];
        assert!(DealerCustody::prepare(root.path(), &f.plan(&f.round), 0, ConsensusTimeMs(99), &storage).is_err());
        assert!(DealerCustody::prepare(root.path(), &f.plan(&f.round), 0, ConsensusTimeMs(201), &storage).is_err());
        let first = DealerCustody::prepare(root.path(), &f.plan(&f.round), 0, ConsensusTimeMs(200), &storage).unwrap();
        let source = entry(&first.directory, first.round, b"coeff", 0, 0, 0);
        let foreign = entry(&first.directory, Hash64::from_u64_word(102), b"coeff", 0, 0, 0);
        std::fs::copy(source.path, &foreign.path).unwrap();
        assert!(foreign.read::<4>(&storage).is_err());
    }
}
