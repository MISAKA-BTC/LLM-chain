//! GC2 dealer polynomial custody outside chain undo. The native owner passes
//! the selected authorization, roster and channel keys before VSS exchange.

use super::*;
use crate::tb1_exposure::Tb1ExposureJournal;
use kaspa_consensus_core::palw_tb1::{publication::gc2::GateCRound, qualification::Tb1Roster};
use sha3::{Digest, Sha3_512};
use std::{os::unix::fs::PermissionsExt, path::PathBuf};

mod publication;

const STORAGE_BINDING: &str = "gc2-tb1-storage-binding";

pub struct DealerPlan<'a> {
    pub protocol_profile: Hash64,
    pub round: &'a GateCRound,
    pub exchange_until_blue: u64,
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
    exchange_until_blue: u64,
    seat: usize,
    holder_key: &'a MLDSA87VerificationKey,
    channel_keys: &'a [[u8; 2592]; 4],
}

impl<'a> DealerCustody<'a> {
    fn for_plan(root: &Path, plan: &DealerPlan<'a>, seat: usize) -> io::Result<Self> {
        let holder_key = plan.roster_keys.get(seat).ok_or_else(|| invalid("invalid GC2 dealer seat"))?;
        let roster = Tb1Roster { coordinates: &Tb1BootstrapPlan::coordinates(), holder_keys: plan.roster_keys, f: 1 };
        if roster.root().map_err(|_| invalid("invalid GC2 holder roster"))? != plan.round.roster_root.as_bytes()
            || plan.channel_keys.iter().any(|key| *key == [0; 2592])
            || plan.channel_keys.iter().collect::<std::collections::BTreeSet<_>>().len() != plan.channel_keys.len()
            || plan.exchange_until_blue == 0
            || plan.exchange_until_blue >= plan.round.close_blue_score
            || plan.round.release_from_daa == 0
            || plan.round.release_from_daa >= plan.round.deadline_exclusive_daa
            || plan.protocol_profile == Hash64::default()
            || plan.round.genesis == Hash64::default()
            || plan.round.slot == Hash64::default()
            || plan.round.authorization == Hash64::default()
            || plan.round.profile == Hash64::default()
            || plan.round.network == Hash64::default()
        {
            return Err(invalid("invalid GC2 dealer plan"));
        }
        let round = plan.round.round_ref()?;
        let slot = Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/PALW/GC2/TB1/local-dealer-slot/v1")
                .chain_update(plan.round.genesis.as_byte_slice())
                .chain_update(plan.round.slot.as_byte_slice())
                .finalize()
                .into(),
        );
        let mut binding = Sha3_512::new()
            .chain_update(b"MISAKA/PALW/GC2/TB1/local-dealer-assignment/v2")
            .chain_update(plan.protocol_profile.as_byte_slice())
            .chain_update(round.as_byte_slice())
            .chain_update(plan.exchange_until_blue.to_be_bytes())
            .chain_update([seat as u8]);
        for key in plan.channel_keys {
            binding.update(key);
        }
        Ok(Self {
            directory: root.join(format!("gc2-tb1-{slot}")),
            round,
            private_scope: Hash64::from_bytes(
                Sha3_512::new()
                    .chain_update(b"MISAKA/PALW/GC2/TB1/private-exchange/v2")
                    .chain_update(plan.protocol_profile.as_byte_slice())
                    .chain_update(round.as_byte_slice())
                    .finalize()
                    .into(),
            ),
            roster_keys: plan.roster_keys,
            binding: binding.finalize().into(),
            exchange_until_blue: plan.exchange_until_blue,
            seat,
            holder_key,
            channel_keys: plan.channel_keys,
        })
    }

    /// Initial enrollment only. The same exact assignment may resume a
    /// partially provisioned directory, even after the exchange cutoff.
    pub fn prepare(root: &Path, plan: &DealerPlan<'a>, seat: usize, blue: u64, storage: &[u8; 32]) -> io::Result<Self> {
        let custody = Self::for_plan(root, plan, seat)?;
        custody.open(root, storage, Some(blue))?;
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
        blue: u64,
        sender: usize,
        recipient: usize,
        key: &MLDSA87KeyPair,
        storage: &[u8; 32],
        stream: &mut (impl Read + Write),
    ) -> io::Result<()> {
        if blue >= self.exchange_until_blue {
            return Err(invalid("GC2 dealer exchange deadline elapsed"));
        }
        self.open(self.custody_root(), storage, None)?;
        let sender_key = *self.channel_keys.get(sender).ok_or_else(|| invalid("invalid GC2 dealer sender"))?;
        let receiver_key = *self.channel_keys.get(recipient).ok_or_else(|| invalid("invalid GC2 dealer recipient"))?;
        transfer_bound_in_scope(
            &self.directory,
            self.round,
            self.private_scope,
            None,
            sender,
            recipient,
            self.seat,
            [MLDSA87VerificationKey::new(sender_key), MLDSA87VerificationKey::new(receiver_key)],
            key,
            storage,
            stream,
        )
    }

    /// Transfer the authenticated cross-check for one original dealer. The
    /// private record is bound to the full isolated protocol, not merely the
    /// narrower dealer descriptor shared by another possible profile.
    pub fn transfer_cross_check(
        &self,
        blue: u64,
        dealer: usize,
        sender: usize,
        recipient: usize,
        key: &MLDSA87KeyPair,
        storage: &[u8; 32],
        stream: &mut (impl Read + Write),
    ) -> io::Result<()> {
        if blue >= self.exchange_until_blue || dealer >= 4 {
            return Err(invalid("GC2 cross-check is outside the original dealer window"));
        }
        self.open(self.custody_root(), storage, None)?;
        let sender_key = *self.channel_keys.get(sender).ok_or_else(|| invalid("invalid GC2 cross-check sender"))?;
        let receiver_key = *self.channel_keys.get(recipient).ok_or_else(|| invalid("invalid GC2 cross-check recipient"))?;
        transfer_bound_in_scope(
            &self.directory,
            self.round,
            self.private_scope,
            Some(dealer),
            sender,
            recipient,
            self.seat,
            [MLDSA87VerificationKey::new(sender_key), MLDSA87VerificationKey::new(receiver_key)],
            key,
            storage,
            stream,
        )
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
        use kaspa_consensus_core::palw_native_resource_v1::reserve_native_pending_requests_v1;
        use kaspa_consensus_core::palw_tb1::vss_holder::VssHolder;
        if dealer >= 4 {
            return Err(invalid("unknown GC2 private dealer"));
        }
        self.open(self.custody_root(), storage, None)?;
        let lease = reserve_native_pending_requests_v1((4 * size_of::<Option<(Tb1Field, Tb1Field)>>()) as u64)
            .map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why.to_string()))?;
        let (row, column) = pair(&self.directory, self.round, dealer, self.seat, storage)?;
        let coordinates = Tb1BootstrapPlan::coordinates();
        let roster = Tb1Roster { coordinates: &coordinates, holder_keys: self.roster_keys, f: 1 };
        let mut holder = VssHolder::new(roster, self.round.as_bytes(), dealer as u32, self.seat as u32, &row, &column)?;
        for peer in (0..4).filter(|&peer| peer != self.seat) {
            match entry(&self.directory, self.round, b"cross", dealer, self.seat, peer).read::<2>(storage) {
                Ok([row, column]) => holder.receive_cross_check(peer as u32, (row, column))?,
                Err(why) if why.kind() == io::ErrorKind::NotFound => (),
                Err(why) => return Err(why),
            }
        }
        let coefficients = if dealer == self.seat {
            Some(entry(&self.directory, self.round, b"coeff", dealer, dealer, dealer).read::<4>(storage)?)
        } else {
            None
        };
        if let Some(lease) = &lease {
            lease.materialized_v1();
        }
        action(&holder, coefficients)
    }

    fn custody_root(&self) -> &Path {
        self.directory.parent().expect("GC2 custody directory has its enrollment root")
    }

    fn open(&self, root: &Path, storage: &[u8; 32], provision_at: Option<u64>) -> io::Result<()> {
        if *storage == [0; 32] {
            return Err(invalid("invalid GC2 dealer storage key"));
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
            Ok(_) => return Err(invalid("invalid GC2 dealer custody directory")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                match std::fs::symlink_metadata(&marker) {
                    Ok(_) => return Err(invalid("previously provisioned GC2 dealer custody is missing")),
                    Err(error) if error.kind() == io::ErrorKind::NotFound => (),
                    Err(error) => return Err(error),
                }
                if provision_at.is_none_or(|blue| blue >= self.exchange_until_blue) {
                    return Err(invalid("GC2 dealer custody is missing or new enrollment has expired"));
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
        let index = format!("gc2-tb1-material-{tag}");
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
    *blake2b_simd::Params::new().key(storage).hash(b"MISAKA/PALW/GC2/TB1/dealer-root-binding/v1").as_array()
}

/// A local, keyed index of the dealer constant. It intentionally omits
/// RoundRef so a renamed assignment cannot use the same constant. The index
/// is never published and does not authenticate previously exposed rounds.
fn dealer_secret_tag(storage: &[u8; 32], constant: &[u8; 66]) -> Hash64 {
    let tag = blake2b_simd::Params::new()
        .key(storage)
        .to_state()
        .update(b"MISAKA/PALW/GC2/TB1/local-dealer-constant/v1")
        .update(constant)
        .finalize();
    Hash64::from_bytes(*tag.as_array())
}

#[cfg(test)]
mod tests {
    use super::*;
    use libcrux_ml_dsa::ml_dsa_87;

    fn id(word: u64) -> Hash64 {
        Hash64::from_u64_word(word)
    }

    struct Fixture {
        round: GateCRound,
        roster: [MLDSA87VerificationKey; 4],
        channels: [[u8; 2592]; 4],
    }

    impl Fixture {
        fn new() -> Self {
            let roster = [1, 2, 3, 4].map(|n| ml_dsa_87::generate_key_pair([n; 32]).verification_key);
            let channels = [5, 6, 7, 8].map(|n| ml_dsa_87::generate_key_pair([n; 32]).verification_key.as_slice().try_into().unwrap());
            let roster_root = Tb1Roster { coordinates: &Tb1BootstrapPlan::coordinates(), holder_keys: &roster, f: 1 }.root().unwrap();
            let round = GateCRound {
                network: id(1),
                genesis: id(2),
                profile: id(3),
                authorization: id(4),
                slot: id(5),
                roster_root: Hash64::from_bytes(roster_root),
                close_blue_score: 20,
                release_from_daa: 30,
                deadline_exclusive_daa: 40,
            };
            Self { round, roster, channels }
        }

        fn plan<'a>(&'a self, round: &'a GateCRound) -> DealerPlan<'a> {
            DealerPlan {
                protocol_profile: id(91),
                round,
                exchange_until_blue: 12,
                roster_keys: &self.roster,
                channel_keys: &self.channels,
            }
        }
    }

    #[test]
    fn full_profile_change_does_not_reopen_original_polynomial_or_private_channel() {
        let root = tempfile::tempdir().unwrap();
        let fixture = Fixture::new();
        let plan = fixture.plan(&fixture.round);
        let storage = [19; 32];
        let original = DealerCustody::prepare(root.path(), &plan, 0, 10, &storage).unwrap();
        let another = DealerPlan { protocol_profile: id(92), ..plan };
        let replacement = DealerCustody::for_plan(root.path(), &another, 0).unwrap();
        assert_eq!(original.round, replacement.round);
        assert_ne!(original.private_scope, replacement.private_scope);
        assert_ne!(original.binding, replacement.binding);
        assert!(DealerCustody::prepare(root.path(), &another, 0, 10, &storage).is_err());
        assert!(DealerCustody::resume(root.path(), &another, 0, &storage).is_err());
        DealerCustody::resume(root.path(), &fixture.plan(&fixture.round), 0, &storage).unwrap();
    }

    #[test]
    fn keeps_original_assignment_across_restart_or_conflicting_fork() {
        let root = tempfile::tempdir().unwrap();
        let fixture = Fixture::new();
        let plan = fixture.plan(&fixture.round);
        let storage = [15; 32];
        let first = DealerCustody::prepare(root.path(), &plan, 0, 10, &storage).unwrap();
        first.resume_release_journal(&storage).unwrap();
        let stored = entry(&first.directory, first.round, b"coeff", 0, 0, 0).read::<4>(&storage).unwrap();
        let reopened = DealerCustody::resume(root.path(), &plan, 0, &storage).unwrap();
        assert_eq!(reopened.round, first.round);
        assert_eq!(entry(&reopened.directory, reopened.round, b"coeff", 0, 0, 0).read::<4>(&storage).unwrap(), stored);
        assert!(DealerCustody::prepare(root.path(), &plan, 0, 17, &storage).is_ok());

        let replaced = GateCRound { authorization: id(99), ..fixture.round };
        assert_ne!(replaced.round_ref().unwrap(), first.round);
        assert!(DealerCustody::prepare(root.path(), &fixture.plan(&replaced), 0, 10, &storage).is_err());
        assert!(DealerCustody::resume(root.path(), &plan, 1, &storage).is_err());
        assert!(DealerCustody::resume(root.path(), &plan, 0, &[16; 32]).is_err());
    }

    #[test]
    fn interrupted_publish_reopens_same_polynomial_and_never_recreates_missing_custody() {
        let root = tempfile::tempdir().unwrap();
        let fixture = Fixture::new();
        let plan = fixture.plan(&fixture.round);
        let storage = [17; 32];
        let custody = DealerCustody::for_plan(root.path(), &plan, 0).unwrap();
        let original = fresh_dealer_coefficients().unwrap();
        retain_once(root.path(), STORAGE_BINDING, &storage_binding(&storage)).unwrap();
        custody.stage(root.path(), &storage, &original).unwrap();
        let marker = custody.directory.with_extension("provisioned");
        assert!(!marker.exists());

        let resumed = DealerCustody::resume(root.path(), &plan, 0, &storage).unwrap();
        assert!(marker.exists());
        assert_eq!(
            entry(&resumed.directory, resumed.round, b"coeff", 0, 0, 0).read::<4>(&storage).unwrap(),
            decode_fields::<4>(&original).unwrap()
        );
        std::fs::remove_dir_all(&resumed.directory).unwrap();
        assert!(DealerCustody::prepare(root.path(), &plan, 0, 10, &storage).is_err());
    }

    #[test]
    fn rejects_same_dealer_constant_at_a_different_slot_and_round_ref() {
        let root = tempfile::tempdir().unwrap();
        let fixture = Fixture::new();
        let storage = [18; 32];
        let plan = fixture.plan(&fixture.round);
        let first = DealerCustody::for_plan(root.path(), &plan, 0).unwrap();
        let mut coefficients = fresh_dealer_coefficients().unwrap();
        retain_once(root.path(), STORAGE_BINDING, &storage_binding(&storage)).unwrap();
        first.stage(root.path(), &storage, &coefficients).unwrap();
        DealerCustody::resume(root.path(), &plan, 0, &storage).unwrap();

        let another = GateCRound { slot: id(100), ..fixture.round };
        let other_plan = fixture.plan(&another);
        let other = DealerCustody::for_plan(root.path(), &other_plan, 0).unwrap();
        assert_ne!(other.round, first.round);
        let replaced = if coefficients[66..132] == [0; 66] { 1 } else { 0 };
        coefficients[66..132].fill(0);
        coefficients[131] = replaced;
        other.stage(root.path(), &storage, &coefficients).unwrap();
        assert!(DealerCustody::resume(root.path(), &other_plan, 0, &storage).is_err());
        assert!(DealerCustody::prepare(root.path(), &other_plan, 0, 10, &storage).is_err());
        assert!(!other.directory.with_extension("provisioned").exists());
        assert!(DealerCustody::resume(root.path(), &plan, 0, &storage).is_ok());
    }
}
