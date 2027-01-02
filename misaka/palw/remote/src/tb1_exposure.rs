//! RFC-0061 §9 holder custody for the private TB1 profile. Provision once with
//! fresh round material in the holder's durable directory outside chain undo.
//! Reopening never provisions. This local reservation precedes the signature
//! and transport. This isolated policy checks the native finalized head for
//! the accepting block on every reservation. The private close block commits to the
//! round, fixed consumer set, policy and qualification at the scheduled score.
use crate::monetary_material::try_exclusive_lease;
use kaspa_consensus_core::errors::pruning::PruningImportError;
use kaspa_consensus_core::palw_tb1::{Tb1PolynomialError, qualification::Tb1Qualification, releases::Tb1HolderRelease};
use kaspa_consensus_core::{
    Hash64, api::ConsensusApi, errors::consensus::ConsensusError, palw_native_settlement_v1::SettlementStopV1,
};
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87KeyPair, MLDSA87Signature, MLDSA87VerificationKey};
use sha3::{Digest, Sha3_512};
use std::{
    fs::{File, OpenOptions},
    io::{self, Error, ErrorKind, Read, Seek, SeekFrom, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::Arc,
};

mod signed_original;
pub mod common_keys;
pub mod delivery;
pub mod exec_input;
pub mod gc2_panel_vote;
pub mod gc2_release;
pub mod holder_key;
pub mod mad2_ballot;
pub mod mas1_control;
pub mod minimal_miner_vote;
pub mod minimal_producer;
pub mod minimal_review_vote;
pub mod model_audit;
pub mod publication;
pub mod qf1;
#[cfg(feature = "tb1-recovery-rpc")]
pub mod recovery_authorization;
#[cfg(feature = "tb1-recovery-rpc")]
pub mod recovery_review;
mod replay_slots;
pub mod resident_authority;
pub mod runtime_events;
pub mod successor_dealer;
pub mod vss_link;
pub mod vss_shares;
pub mod worker;

const MAGIC: &[u8; 8] = b"TB1EXP01";
const HEADER: usize = 8 + 64 + 4;
const BODY: usize = 4 * 64 + 2 * 8; // accepting block, roots, signing message digest, original DAA window
const RECORD: usize = BODY + 64;

/// Failures encountered while opening or reserving durable TB1 holder custody.
#[derive(Debug, thiserror::Error)]
pub enum Tb1CustodyError {
    #[error("TB1 exposed round halted after native reorg")]
    Halted,
    #[error("TB1 exposed round halted; marker durability unconfirmed: {0}")]
    HaltPersistenceFailed(#[source] Arc<io::Error>),
    #[error("TB1 custody is corrupt: {0}")]
    Corrupt(&'static str),
    #[error("TB1 enrollment differs from custody")]
    EnrollmentMismatch,
    #[error("TB1 exposure record checksum mismatch")]
    ChecksumMismatch,
    #[error("TB1 custody is leased by another holder process")]
    JournalInUse,
    #[error("TB1 RoundRef is empty or oversized")]
    InvalidRound,
    #[error("TB1 freeze has not reached the native finalized head")]
    NotFinalized,
    #[error("TB1 close is outside selected history")]
    DifferentBranch,
    #[error("native tip precedes the original TB1 release window")]
    BeforeWindow,
    #[error("TB1 original release deadline elapsed")]
    DeadlineElapsed,
    #[error("TB1 round already reserved for a different exposure")]
    Conflict,
    #[error("TB1 release rejected: {0:?}")]
    InvalidRelease(Tb1PolynomialError),
    #[error("TB1 release differs from holder enrollment")]
    ReleaseEnrollmentMismatch,
    #[error("{0}")]
    NativeUnavailable(&'static str),
    #[error("selected native state unavailable during pruning import")]
    ImportInProgress,
    #[error("native view changed during TB1 read ({tip})")]
    ViewChanged { tip: Hash64 },
    #[error("native custody read failed: {0}")]
    NativeRead(#[source] ConsensusError),
    #[error("TB1 custody could not read pruning import status: {0}")]
    ImportRead(#[source] PruningImportError),
    #[error(transparent)]
    Io(#[from] io::Error),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tb1CustodyAction {
    WaitForFinality,
    WaitForWindow,
    WaitForLease,
    ReadNewView,
    RestoreNativeData,
    EndRound,
    RejectInput,
    KeepHalted,
    InspectStorage,
}

impl Tb1CustodyError {
    pub fn action(&self) -> Tb1CustodyAction {
        use Tb1CustodyAction::*;
        match self {
            Self::NotFinalized => WaitForFinality,
            Self::BeforeWindow => WaitForWindow,
            Self::JournalInUse => WaitForLease,
            Self::ImportInProgress | Self::ViewChanged { .. } => ReadNewView,
            Self::NativeUnavailable(_) | Self::NativeRead(_) | Self::ImportRead(_) => RestoreNativeData,
            Self::DeadlineElapsed => EndRound,
            Self::Halted | Self::HaltPersistenceFailed(_) => KeepHalted,
            Self::Corrupt(_) | Self::ChecksumMismatch | Self::Io(_) => InspectStorage,
            Self::DifferentBranch
            | Self::EnrollmentMismatch
            | Self::InvalidRound
            | Self::Conflict
            | Self::InvalidRelease(_)
            | Self::ReleaseEnrollmentMismatch => RejectInput,
        }
    }
}

// The adjoining publication API uses io::Result. Preserve its existing error kinds.
impl From<Tb1CustodyError> for io::Error {
    fn from(error: Tb1CustodyError) -> Self {
        let kind = match error {
            Tb1CustodyError::Io(source) => return source,
            Tb1CustodyError::NativeUnavailable(_) | Tb1CustodyError::NotFinalized | Tb1CustodyError::ViewChanged { .. } => {
                ErrorKind::WouldBlock
            }
            Tb1CustodyError::BeforeWindow | Tb1CustodyError::JournalInUse | Tb1CustodyError::ImportInProgress => ErrorKind::WouldBlock,
            Tb1CustodyError::DeadlineElapsed => ErrorKind::TimedOut,
            Tb1CustodyError::NativeRead(_) | Tb1CustodyError::ImportRead(_) => ErrorKind::Other,
            Tb1CustodyError::Halted
            | Tb1CustodyError::HaltPersistenceFailed(_)
            | Tb1CustodyError::Corrupt(_)
            | Tb1CustodyError::EnrollmentMismatch
            | Tb1CustodyError::ChecksumMismatch
            | Tb1CustodyError::InvalidRound
            | Tb1CustodyError::DifferentBranch
            | Tb1CustodyError::Conflict
            | Tb1CustodyError::InvalidRelease(_)
            | Tb1CustodyError::ReleaseEnrollmentMismatch => ErrorKind::InvalidData,
        };
        Self::new(kind, error)
    }
}

fn invalid(message: &'static str) -> Error {
    Error::new(ErrorKind::InvalidData, message)
}

fn read_accepted_block(native: &dyn ConsensusApi, hash: Hash64) -> io::Result<kaspa_consensus_core::block::Block> {
    let block = match native.get_block(hash) {
        Err(ConsensusError::BlockNotFound(_)) => native.palw_qf1_source_body(hash),
        result => result,
    }
    .map_err(|e| match e {
        ConsensusError::BlockNotFound(_) | ConsensusError::MissingData(_) => io::Error::new(io::ErrorKind::WouldBlock, e),
        other => io::Error::other(other),
    })?;
    verify_accepted_block(block, hash)
}

fn verify_accepted_block(block: kaspa_consensus_core::block::Block, hash: Hash64) -> io::Result<kaspa_consensus_core::block::Block> {
    use kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1::{Decode, Resource};
    kaspa_consensus_core::palw_tb1::verify_accepted_body(&block, hash).map_err(|error| match error {
        Resource(why) => io::Error::new(io::ErrorKind::WouldBlock, why),
        Decode(()) => io::Error::new(io::ErrorKind::InvalidData, "retained history differs from the accepted block"),
    })?;
    Ok(block)
}

fn binding(round: &[u8], key: &MLDSA87VerificationKey) -> Result<[u8; 64], Tb1CustodyError> {
    let length = u32::try_from(round.len()).map_err(|_| Tb1CustodyError::InvalidRound)?;
    if length == 0 {
        return Err(Tb1CustodyError::InvalidRound);
    }
    Ok(Sha3_512::new()
        .chain_update(b"MISAKA/private/TB1/holder-journal/v1")
        .chain_update(length.to_be_bytes())
        .chain_update(round)
        .chain_update(key.as_slice())
        .finalize()
        .into())
}

fn location(dir: &Path, id: &[u8; 64]) -> PathBuf {
    dir.join(format!("{}.tb1-exposure", faster_hex::hex_string(id)))
}

fn header(id: &[u8; 64], slot: u32) -> [u8; HEADER] {
    let mut bytes = [0; HEADER];
    bytes[..8].copy_from_slice(MAGIC);
    bytes[8..72].copy_from_slice(id);
    bytes[72..].copy_from_slice(&slot.to_be_bytes());
    bytes
}

fn options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.read(true).write(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).mode(0o600);
    options
}

/// The native row owner supplies the accepting block and original TimingPlan for this FreezeId.
/// DAA is the release clock for this isolated profile.
#[derive(Clone, Copy)]
pub struct Tb1HolderFreeze {
    accepting_block: Hash64,
    qual_root: [u8; 64],
    freeze_id: [u8; 64],
    release_from_daa: u64,
    deadline_exclusive_daa: u64,
}

impl Tb1HolderFreeze {
    fn from_selected(
        native: &dyn ConsensusApi,
        close: Hash64,
        selected: &kaspa_consensus_core::palw_tb1::publication::SelectedHolderFreeze,
    ) -> io::Result<Self> {
        let tip = native.get_sink();
        let on_branch = native.is_chain_ancestor_of(close, tip);
        if native.get_sink() != tip {
            return Err(Tb1CustodyError::ViewChanged { tip }.into());
        }
        if selected.close != close || !on_branch.map_err(Error::other)? {
            return Err(Tb1CustodyError::DifferentBranch.into());
        }
        let round = selected.prepared.round();
        Ok(Self {
            accepting_block: close,
            qual_root: selected.prepared.root(),
            freeze_id: selected.freeze_id,
            release_from_daa: round.release_from_daa,
            deadline_exclusive_daa: round.deadline_exclusive_daa,
        })
    }

    /// Resolve a published closure at the unique selected-chain score fixed by
    /// the round. The finality and tip-window checks run again just before signing.
    pub fn resolve(
        native: &dyn ConsensusApi,
        accepting_block: Hash64,
        closure: &kaspa_consensus_core::palw_tb1::freeze::Tb1MiningClosure,
        qualified: &Tb1Qualification<'_>,
    ) -> io::Result<Self> {
        let tip = native.get_sink();
        let freeze = Self::resolve_in_branch(native, accepting_block, closure, qualified)?;
        let selected = native.is_chain_ancestor_of(accepting_block, tip).map_err(Error::other)?;
        if native.get_sink() != tip {
            return Err(Tb1CustodyError::ViewChanged { tip }.into());
        }
        if !selected {
            return Err(Tb1CustodyError::DifferentBranch.into());
        }
        Ok(freeze)
    }

    // Verify the closure in a block whose DAG context is already available.
    // Only the live holder API may use the selected tip as publication authority.
    fn resolve_in_branch(
        native: &dyn ConsensusApi,
        accepting_block: Hash64,
        closure: &kaspa_consensus_core::palw_tb1::freeze::Tb1MiningClosure,
        qualified: &Tb1Qualification<'_>,
    ) -> io::Result<Self> {
        let round = &closure.round;
        let freeze_id =
            kaspa_consensus_core::palw_tb1::publication::resolve_published_freeze(native, accepting_block, closure, qualified)?;
        Ok(Self {
            accepting_block,
            qual_root: qualified.root(),
            freeze_id,
            release_from_daa: round.release_from_daa,
            deadline_exclusive_daa: round.deadline_exclusive_daa,
        })
    }

    fn check_deadline(self, daa: u64) -> Result<(), Tb1CustodyError> {
        if daa >= self.deadline_exclusive_daa {
            return Err(Tb1CustodyError::DeadlineElapsed);
        }
        Ok(())
    }

    // Finality may still be unavailable at expiry. A coherent selected tip
    // supplies the deadline clock without granting permission to release.
    fn check_tip_deadline(self, native: &dyn ConsensusApi) -> Result<(), Tb1CustodyError> {
        let tip = native.get_sink();
        let daa = native.get_header(tip).map_err(Tb1CustodyError::NativeRead)?.daa_score;
        if native.get_sink() != tip {
            return Err(Tb1CustodyError::ViewChanged { tip });
        }
        self.check_deadline(daa)
    }

    fn check_window(self, daa: u64) -> Result<(), Tb1CustodyError> {
        self.check_deadline(daa)?;
        if daa < self.release_from_daa {
            return Err(Tb1CustodyError::BeforeWindow);
        }
        Ok(())
    }
}

enum AnchorState {
    Finalized,
    Pending,
    Detached,
}

// Snapshot generation names the selected sink. Missing native data gives no
// verdict; it cannot establish either stability or a deep reorg.
fn anchor_state(native: &dyn ConsensusApi, anchor: Hash64) -> Result<(AnchorState, u64, Hash64), Tb1CustodyError> {
    let snapshot = native
        .get_native_settlement_snapshot()
        .map_err(Tb1CustodyError::NativeRead)?
        .ok_or(Tb1CustodyError::NativeUnavailable("native settlement unavailable"))?;
    let sink = snapshot.generation;
    if native.get_sink() != sink {
        return Err(Tb1CustodyError::ViewChanged { tip: sink });
    }
    let state = if !native.is_chain_ancestor_of(anchor, sink).map_err(Tb1CustodyError::NativeRead)? {
        AnchorState::Detached
    } else if let Some(head) = snapshot.finalized {
        if native.is_chain_ancestor_of(anchor, head).map_err(Tb1CustodyError::NativeRead)? {
            AnchorState::Finalized
        } else {
            AnchorState::Pending
        }
    } else if snapshot.stop == Some(SettlementStopV1::FinalizedConflict) {
        AnchorState::Pending
    } else {
        // A heavier branch may keep the freeze block but withdraw the work
        // that finalized it. Distinguish a named withdrawal from missing data.
        let prior = native
            .get_native_safe_readiness()
            .map_err(Tb1CustodyError::NativeRead)?
            .filter(|r| r.generation == sink && r.stop == snapshot.stop)
            .and_then(|r| r.finalized.withdrawn_from)
            .ok_or(Tb1CustodyError::NativeUnavailable("native finalized head unavailable"))?;
        if !native.is_chain_ancestor_of(anchor, prior).map_err(Tb1CustodyError::NativeRead)? {
            return Err(Tb1CustodyError::NativeUnavailable("native withdrawal does not identify this freeze"));
        }
        AnchorState::Pending
    };
    let sink_daa = native.get_header(sink).map_err(Tb1CustodyError::NativeRead)?.daa_score;
    if native.get_native_settlement_snapshot().map_err(Tb1CustodyError::NativeRead)?.as_ref() != Some(&snapshot)
        || native.get_sink() != sink
    {
        return Err(Tb1CustodyError::ViewChanged { tip: sink });
    }
    Ok((state, sink_daa, sink))
}

// A pruning import can replace local state without changing the selected hash.
// A transient view must neither authorize a release nor permanently halt custody.
fn stable_import_epoch(native: &dyn ConsensusApi) -> Result<u64, Tb1CustodyError> {
    let (session, stable) = native.pruning_import_status().map_err(Tb1CustodyError::ImportRead)?;
    if !stable || session.active.is_some() || session.utxos_started || session.utxos_imported {
        return Err(Tb1CustodyError::ImportInProgress);
    }
    Ok(session.epoch)
}

fn custody_anchor_state(native: &dyn ConsensusApi, anchor: Hash64, epoch: u64) -> Result<(AnchorState, u64, Hash64), Tb1CustodyError> {
    if stable_import_epoch(native)? != epoch {
        return Err(Tb1CustodyError::ViewChanged { tip: native.get_sink() });
    }
    let view = anchor_state(native, anchor)?;
    if stable_import_epoch(native)? != epoch {
        return Err(Tb1CustodyError::ViewChanged { tip: native.get_sink() });
    }
    Ok(view)
}

/// Per holder key and RoundRef. Slot, qualification and freeze cannot select
/// a different journal file. Only a digest of the private shares is retained.
///
/// Once a withdrawal is observed this handle stays halted. Cross-process
/// recovery requires the marker to survive. If its persistence fails and no
/// bytes survive, a reopened journal cannot distinguish a return to the
/// original branch from uninterrupted finality. Keep this holder/round
/// quarantined across close, restart and restore using independent durable
/// state in that case. A partial marker makes the journal unreadable.
pub struct HolderJournal<K> {
    short_round: Option<Hash64>,
    halt: Option<Result<(), Arc<io::Error>>>,
    file: File,
    path: PathBuf,
    directory: File,
    id: [u8; 64],
    key: K,
    slot: u32,
}

pub type Tb1ExposureJournal = HolderJournal<MLDSA87VerificationKey>;
pub type SuccessorExposureJournal = HolderJournal<libcrux_ml_dsa::ml_dsa_65::MLDSA65VerificationKey>;

impl Tb1ExposureJournal {
    /// Called at fresh enrollment, never as recovery from a missing journal.
    /// The custody directory must already exist and survive chain restoration.
    pub fn provision(dir: &Path, round: &[u8], key: &MLDSA87VerificationKey, slot: u32) -> io::Result<()> {
        let id = binding(round, key)?;
        Self::provision_bound(dir, id, slot)
    }

    pub fn resume(dir: &Path, round: &[u8], key: &MLDSA87VerificationKey, slot: u32) -> io::Result<Self> {
        Self::resume_with_anchor(dir, round, key, slot).map(|(journal, _)| journal)
    }

    fn resume_with_anchor(dir: &Path, round: &[u8], key: &MLDSA87VerificationKey, slot: u32) -> io::Result<(Self, Option<Hash64>)> {
        let id = binding(round, key)?;
        Self::resume_bound(dir, id, key.clone(), slot)
    }
}

impl<K> HolderJournal<K> {
    fn provision_bound(dir: &Path, id: [u8; 64], slot: u32) -> io::Result<()> {
        let directory = File::open(dir)?;
        let mut file = options().create_new(true).open(location(dir, &id))?;
        file.write_all(&header(&id, slot))?;
        file.sync_all()?;
        directory.sync_all()?;
        Ok(())
    }

    fn resume_bound(dir: &Path, id: [u8; 64], key: K, slot: u32) -> io::Result<(Self, Option<Hash64>)> {
        Self::resume_bound_with_policy(dir, id, key, slot, None)
    }

    fn resume_bound_with_policy(
        dir: &Path,
        id: [u8; 64],
        key: K,
        slot: u32,
        short_round: Option<Hash64>,
    ) -> io::Result<(Self, Option<Hash64>)> {
        let path = std::path::absolute(location(dir, &id))?;
        let file = options().open(&path)?;
        if !file.metadata()?.is_file() {
            return Err(Tb1CustodyError::Corrupt("TB1 custody is not a regular file").into());
        }
        try_exclusive_lease(&file)
            .map_err(|error| if error.kind() == ErrorKind::WouldBlock { Tb1CustodyError::JournalInUse } else { error.into() })?;
        let mut journal = Self { short_round, halt: None, file, path, directory: File::open(dir)?, id, key, slot };
        let anchor = match journal.read_record() {
            Ok(record) => record.as_ref().map(Self::record_anchor),
            // A durably aborted short round stays leased and halted while other rounds resume.
            Err(Tb1CustodyError::Halted) if short_round.is_some() => None,
            Err(error) => return Err(error.into()),
        };
        Ok((journal, anchor))
    }

    fn check_journal_path(&self) -> io::Result<()> {
        let named = std::fs::symlink_metadata(&self.path)?;
        let held = self.file.metadata()?;
        if (named.dev(), named.ino()) != (held.dev(), held.ino()) {
            return Err(invalid("TB1 custody path no longer names the leased journal"));
        }
        Ok(())
    }

    fn check_halt(&self) -> Result<(), Tb1CustodyError> {
        match &self.halt {
            Some(Ok(())) => Err(Tb1CustodyError::Halted),
            Some(Err(source)) => Err(Tb1CustodyError::HaltPersistenceFailed(source.clone())),
            None => Ok(()),
        }
    }

    fn read_record(&mut self) -> Result<Option<[u8; BODY]>, Tb1CustodyError> {
        self.check_halt()?;
        self.check_journal_path()?;
        self.file.rewind()?;
        let mut stored_header = [0; HEADER];
        self.file.read_exact(&mut stored_header).map_err(|error| {
            if error.kind() == ErrorKind::UnexpectedEof {
                Tb1CustodyError::Corrupt("incomplete TB1 enrollment header")
            } else {
                error.into()
            }
        })?;
        if &stored_header[..MAGIC.len()] != MAGIC {
            return Err(Tb1CustodyError::Corrupt("invalid TB1 custody header"));
        }
        if stored_header != header(&self.id, self.slot) {
            return Err(Tb1CustodyError::EnrollmentMismatch);
        }
        let size = self.file.metadata()?.len();
        if size == HEADER as u64 {
            return Ok(None);
        }
        if size != (HEADER + RECORD) as u64 && size != (HEADER + RECORD + 64) as u64 {
            return Err(Tb1CustodyError::Corrupt("incomplete or oversized TB1 exposure record"));
        }
        let mut body = [0; BODY];
        let mut checksum = [0; 64];
        self.file.read_exact(&mut body)?;
        self.file.read_exact(&mut checksum)?;
        if Self::checksum(&stored_header, &body) != checksum {
            return Err(Tb1CustodyError::ChecksumMismatch);
        }
        if size > (HEADER + RECORD) as u64 {
            let mut abort = [0; 64];
            self.file.read_exact(&mut abort)?;
            if abort != Self::abort_marker(&checksum) {
                return Err(Tb1CustodyError::Corrupt("invalid TB1 exposure abort record"));
            }
            // The writer may have failed after the append and before a sync.
            return Err(self.halt_round(None));
        }
        Ok(Some(body))
    }

    // Latch before any fallible I/O. Even an unsuccessful first append must
    // prevent both observation and reservation from consulting branch A again.
    fn halt_round(&mut self, append: Option<[u8; 64]>) -> Tb1CustodyError {
        self.halt = Some(Ok(()));
        let mut persist = || -> io::Result<()> {
            if let Some(marker) = append {
                self.file.seek(SeekFrom::End(0))?;
                self.file.write_all(&marker)?;
            }
            self.file.sync_all()?;
            self.directory.sync_all()?;
            self.check_journal_path()
        };
        match persist() {
            Ok(()) => Tb1CustodyError::Halted,
            Err(error) => {
                let source = Arc::new(error);
                self.halt = Some(Err(source.clone()));
                Tb1CustodyError::HaltPersistenceFailed(source)
            }
        }
    }

    fn checksum(header: &[u8; HEADER], body: &[u8; BODY]) -> [u8; 64] {
        Sha3_512::new().chain_update(header).chain_update(body).finalize().into()
    }

    fn abort_marker(checksum: &[u8; 64]) -> [u8; 64] {
        Sha3_512::new().chain_update(b"MISAKA/private/TB1/exposed-aborted/v1").chain_update(checksum).finalize().into()
    }

    /// Observe the recorded accepting block even if the replacement branch
    /// has no release to send. Observed finality loss halts this handle. A
    /// durable abort marker carries the halt across restart and branch return.
    pub fn observe_branch(&mut self, native: &dyn ConsensusApi) -> io::Result<()> {
        if let Some(body) = self.read_record()? {
            self.check_exposed(native, &body, stable_import_epoch(native)?)?;
        }
        Ok(())
    }

    fn record_anchor(body: &[u8; BODY]) -> Hash64 {
        Hash64::from_bytes(body[..64].try_into().expect("fixed anchor width"))
    }

    /// A selected close survives loss of an including certificate. Its share may only be
    /// emitted again after a matching certificate has been accepted on the current branch.
    fn short_branch(native: &dyn ConsensusApi, close: Hash64, epoch: u64) -> Result<(bool, u64, Hash64), Tb1CustodyError> {
        let tip = native.get_sink();
        if stable_import_epoch(native)? != epoch {
            return Err(Tb1CustodyError::ViewChanged { tip });
        }
        let selected = native.is_chain_ancestor_of(close, tip).map_err(Tb1CustodyError::NativeRead)?;
        let daa = native.get_header(tip).map_err(Tb1CustodyError::NativeRead)?.daa_score;
        if native.get_sink() != tip || stable_import_epoch(native)? != epoch {
            return Err(Tb1CustodyError::ViewChanged { tip });
        }
        Ok((selected, daa, tip))
    }

    fn certified_window(&self, native: &dyn ConsensusApi, freeze: Tb1HolderFreeze, epoch: u64) -> Result<(), Tb1CustodyError> {
        if let Some(round) = self.short_round {
            let (selected, daa, tip) = Self::short_branch(native, freeze.accepting_block, epoch)?;
            if !selected {
                return Err(Tb1CustodyError::DifferentBranch);
            }
            let receipt = native.palw_tb1_short_freeze(tip, round)?;
            if native.get_sink() != tip || stable_import_epoch(native)? != epoch {
                return Err(Tb1CustodyError::ViewChanged { tip });
            }
            if !receipt.is_some_and(|[_, close, id]| close == freeze.accepting_block && id.as_bytes() == freeze.freeze_id) {
                return Err(Tb1CustodyError::NativeUnavailable("matching TB1 short freeze certificate unavailable"));
            }
            freeze.check_window(daa)?;
        }
        Ok(())
    }

    fn check_exposed(&mut self, native: &dyn ConsensusApi, body: &[u8; BODY], epoch: u64) -> Result<u64, Tb1CustodyError> {
        let anchor = Self::record_anchor(body);
        if self.short_round.is_some() {
            let (selected, daa, _) = Self::short_branch(native, anchor, epoch)?;
            if selected {
                return Ok(daa);
            }
            let checksum = Self::checksum(&header(&self.id, self.slot), body);
            return Err(self.halt_round(Some(Self::abort_marker(&checksum))));
        }
        let (state, daa, _) = custody_anchor_state(native, anchor, epoch)?;
        match state {
            AnchorState::Finalized => Ok(daa),
            AnchorState::Pending | AnchorState::Detached => {
                let checksum = Self::checksum(&header(&self.id, self.slot), body);
                Err(self.halt_round(Some(Self::abort_marker(&checksum))))
            }
        }
    }
}

impl Tb1ExposureJournal {
    /// Sign a holder release under its enrollment and check the selected branch again
    /// after signing, before the signature leaves custody.
    pub fn sign_release(
        &mut self,
        native: &dyn ConsensusApi,
        freeze: Tb1HolderFreeze,
        qualified: &Tb1Qualification<'_>,
        row: &Tb1HolderRelease<'_>,
        byte_limit: usize,
        key: &MLDSA87KeyPair,
        randomness: [u8; 32],
    ) -> io::Result<MLDSA87Signature> {
        use kaspa_consensus_core::palw_tb1::signatures::RELEASE_CONTEXT;
        self.check_halt()?;
        if key.verification_key.as_slice() != self.key.as_slice() {
            return Err(invalid("TB1 signing key differs from holder enrollment"));
        }
        let epoch = stable_import_epoch(native)?;
        let message = self.reserve_at_epoch(native, freeze, qualified, row, byte_limit, epoch)?;
        // Only a separately recorded pre-sign stage may precede the
        // first signature. A legacy digest alone grants no new attempt.
        let dir = self.path.parent().ok_or_else(|| invalid("missing holder directory"))?;
        let name = format!("tb1-release-{}", faster_hex::hex_string(&self.id));
        let file = format!("{name}.signature");
        let signature = match minimal_review_vote::optional_file(&dir.join(&file), 4627)? {
            Some(raw) => MLDSA87Signature::new(raw.try_into().map_err(|_| invalid("invalid saved TB1 signature length"))?),
            None => {
                signed_original::prepare(dir, &name, &message, true)?;
                signed_original::begin(dir, &name, &message)?;
                let signed = kaspa_consensus_core::pq_accounts::trust_anchor::sign_leaf(&key.signing_key, &message, RELEASE_CONTEXT, randomness)
                    .map_err(|_| invalid("TB1 holder release signing failed"))?;
                successor_dealer::common::retain_once(dir, &file, signed.as_slice())?;
                signed
            }
        };
        kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify(&self.key, &message, RELEASE_CONTEXT, &signature)
            .map_err(|_| invalid("TB1 holder release signature differs from enrollment"))?;
        signed_original::pin(dir, &name, &message, signature.as_slice())?;
        let saved = self.read_record()?.ok_or_else(|| invalid("missing TB1 release reservation"))?;
        freeze.check_window(self.check_exposed(native, &saved, epoch)?)?;
        self.check_journal_path()?;
        Ok(signature)
    }

    /// Return the exact private-profile signing preimage only after the file
    /// and its directory entry are durable. A failed sync is retried even
    /// for an identical reservation. Never overwrite a torn or different row.
    pub fn reserve_signing_message(
        &mut self,
        native: &dyn ConsensusApi,
        freeze: Tb1HolderFreeze,
        qualified: &Tb1Qualification<'_>,
        row: &Tb1HolderRelease<'_>,
        byte_limit: usize,
    ) -> io::Result<Vec<u8>> {
        self.check_halt()?;
        Ok(self.reserve_at_epoch(native, freeze, qualified, row, byte_limit, stable_import_epoch(native)?)?)
    }

    fn reserve_at_epoch(
        &mut self,
        native: &dyn ConsensusApi,
        freeze: Tb1HolderFreeze,
        qualified: &Tb1Qualification<'_>,
        row: &Tb1HolderRelease<'_>,
        byte_limit: usize,
        epoch: u64,
    ) -> Result<Vec<u8>, Tb1CustodyError> {
        let previous = self.read_record()?;
        if let Some(saved) = &previous {
            let daa = self.check_exposed(native, saved, epoch)?;
            freeze.check_window(daa)?;
        }
        let message = qualified.holder_release_message(row, &self.key, byte_limit).map_err(Tb1CustodyError::InvalidRelease)?;
        if row.context.qual_root != freeze.qual_root
            || row.context.freeze_id != freeze.freeze_id
            || row.holder_slot != self.slot as usize
            || binding(row.context.round_ref, &self.key)? != self.id
        {
            return Err(Tb1CustodyError::ReleaseEnrollmentMismatch);
        }
        if previous.is_none() {
            let dir = self.path.parent().ok_or(Tb1CustodyError::Corrupt("missing holder directory"))?;
            let name = format!("tb1-release-{}", faster_hex::hex_string(&self.id));
            if !signed_original::missing(&dir.join(format!("{name}.signature")))? {
                return Err(Tb1CustodyError::Corrupt("signed TB1 release lacks original exposure"));
            }
            signed_original::unused(dir, &name, false)?;
        }
        self.reserve_message(native, freeze, &message, epoch, previous)?;
        if previous.is_none() {
            let dir = self.path.parent().ok_or(Tb1CustodyError::Corrupt("missing holder directory"))?;
            let name = format!("tb1-release-{}", faster_hex::hex_string(&self.id));
            signed_original::prepare(dir, &name, &message, false)?;
        }
        Ok(message)
    }
}

impl<K> HolderJournal<K> {
    fn reserve_message(
        &mut self,
        native: &dyn ConsensusApi,
        freeze: Tb1HolderFreeze,
        message: &[u8],
        epoch: u64,
        previous: Option<[u8; BODY]>,
    ) -> Result<(), Tb1CustodyError> {
        let mut body = [0; BODY];
        body[..64].copy_from_slice(freeze.accepting_block.as_byte_slice());
        body[64..128].copy_from_slice(&freeze.qual_root);
        body[128..192].copy_from_slice(&freeze.freeze_id);
        body[192..256].copy_from_slice(&Sha3_512::digest(message));
        body[256..264].copy_from_slice(&freeze.release_from_daa.to_be_bytes());
        body[264..].copy_from_slice(&freeze.deadline_exclusive_daa.to_be_bytes());
        self.certified_window(native, freeze, epoch)?;
        match previous {
            Some(previous) if previous != body => return Err(Tb1CustodyError::Conflict),
            Some(_) => {}
            None => {
                freeze.check_tip_deadline(native)?;
                if self.short_round.is_none() {
                    let (state, daa, _) = custody_anchor_state(native, freeze.accepting_block, epoch)?;
                    freeze.check_window(daa)?;
                    if !matches!(state, AnchorState::Finalized) {
                        return Err(Tb1CustodyError::NotFinalized);
                    }
                }
                let checksum = Self::checksum(&header(&self.id, self.slot), &body);
                self.file.seek(SeekFrom::End(0))?;
                self.file.write_all(&body)?;
                self.file.write_all(&checksum)?;
            }
        }
        self.file.sync_all()?;
        self.directory.sync_all()?;
        freeze.check_window(self.check_exposed(native, &body, epoch)?)?;
        self.check_journal_path()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
