//! One asynchronous model open, followed by a new selected-state poll.
//! The loaded artifact is a local resource. It never grants a draw.
use super::{ProducerWorkV1, Running, execution, invalid};
use crate::registered_artifact::LocalSelection;
use kaspa_consensus_core::Hash64;
use misaka_palw_tir_exec::node::TirArtifactV1;
use std::{
    io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, OnceLock},
    thread::JoinHandle,
};

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Key {
    root: PathBuf,
    path: PathBuf,
    offer: Hash64,
    binding: Hash64,
    epoch: u64,
    close: Hash64,
    child: Hash64,
    reservation: Hash64,
    actor: Hash64,
}

impl Key {
    // selected_header is deliberately not cached. A later tip may retain
    // this exact accepted close, authority, reservation and numerical input.
    pub(super) fn new(root: &Path, path: PathBuf, epoch: u64, binding: Hash64, work: &ProducerWorkV1) -> Self {
        Self {
            root: root.into(),
            path,
            offer: work.offer.id(),
            binding,
            epoch,
            close: work.proposal.execution_close,
            child: work.proposal.accepted_child,
            reservation: work.proposal.reservation,
            actor: work.producer_operator,
        }
    }
}

#[derive(PartialEq, Eq)]
struct Source {
    path: PathBuf,
    policy: Option<Hash64>,
    device: u64,
    inode: u64,
    size: u64,
    changed: (i64, i64),
    modified: (i64, i64),
}
impl Source {
    fn read(path: &Path, work: &ProducerWorkV1) -> io::Result<Option<Self>> {
        let row = kaspa_consensus_core::palw_tb1::exec_registration::ExecRegistration::inspect_context(&work.context)
            .map_err(|_| invalid("invalid producer model reference"))?;
        let Some((path, policy)) =
            LocalSelection::read(path).and_then(|lookup| lookup.resolve(work.offer.offer.network, row.class_id, row.model_root))
        else {
            return Ok(None);
        };
        let m = std::fs::symlink_metadata(&path)?;
        if !m.is_file() {
            return Ok(None);
        }
        Ok(Some(Self {
            path,
            policy,
            device: m.dev(),
            inode: m.ino(),
            size: m.len(),
            changed: (m.ctime(), m.ctime_nsec()),
            modified: (m.mtime(), m.mtime_nsec()),
        }))
    }
}

pub(super) struct Prepared {
    source: Source,
    artifact: TirArtifactV1,
}
impl Prepared {
    fn open(path: &Path, work: &ProducerWorkV1, delivery: Option<&crate::delivery::DeliveryRun>) -> io::Result<Self> {
        // Missing local material still follows the ordinary, bounded operator
        // fetch policy. Acquired material needs a fresh selection and open.
        let before = Source::read(path, work)?;
        if before.is_none() && std::env::var_os(crate::registered_artifact::POLICY).is_none() {
            // A local file may arrive on a later pass. Do not treat an
            // absent file as invalid bytes, or conceal actual open errors.
            std::fs::symlink_metadata(path)?;
        }
        let artifact = execution::load(path, work, delivery)?;
        let source = before.ok_or(io::ErrorKind::WouldBlock)?;
        let ready = Self { source, artifact };
        ready.check(path, work)?;
        Ok(ready)
    }

    pub(super) fn check(&self, path: &Path, work: &ProducerWorkV1) -> io::Result<()> {
        if self.artifact.container().path != self.source.path || Source::read(path, work)?.as_ref() != Some(&self.source) {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "producer model source changed during preparation"));
        }
        self.artifact.check_weights_unmodified().map_err(invalid)
    }

    pub(super) fn reopen(self, path: &Path, work: &ProducerWorkV1) -> io::Result<TirArtifactV1> {
        self.check(path, work)?;
        Ok(self.artifact)
    }
}

struct Pending<T> {
    key: Key,
    hinted: bool,
    yielded: bool,
    job: JoinHandle<io::Result<T>>,
}
impl<T> Pending<T> {
    fn hint(&mut self, root: &Path) -> Option<Hash64> {
        if self.hinted || self.key.root != root || !self.job.is_finished() {
            return None;
        }
        self.hinted = true;
        Some(self.key.offer)
    }

    fn take(slot: &mut Option<Self>, key: &Key) -> io::Result<Next<T>> {
        let Some(p) = slot.as_mut() else { return Ok(Next::Load) };
        if !p.job.is_finished() {
            return Ok(Next::Busy);
        }
        if p.key != *key && !p.hinted && !p.yielded {
            // Completion raced the scheduler's last read. Give that offer
            // one turn, never an unlimited veto over other Jobs.
            p.yielded = true;
            return Ok(Next::Busy);
        }
        let old = slot.take().unwrap();
        let completed = old.job.join();
        if old.key != *key {
            // Neither another Job's artifact nor its error (including
            // a failed thread) belongs to the selected Job.
            return Ok(Next::Load);
        }
        completed.map_err(|_| io::Error::other("producer model preparation stopped"))?.map(Next::Ready)
    }
}

pub(super) enum Next<T> {
    Busy,
    Load,
    Ready(T),
}
#[derive(Default)]
pub(super) struct Workers {
    pub(super) executing: Running,
    running_key: Option<(Key, Hash64)>,
    finished: Option<Completion>,
    loading: Option<Pending<Prepared>>,
}

// Only a routing hint and the last worker status. No retained artifact,
// numerical body, key material or permission to publish.
struct Completion {
    key: Key,
    scope: Hash64,
    status: io::Result<()>,
    hinted: bool,
}

pub(super) fn workers() -> io::Result<Option<MutexGuard<'static, Workers>>> {
    static WORKERS: OnceLock<Mutex<Workers>> = OnceLock::new();
    match WORKERS.get_or_init(Default::default).try_lock() {
        Ok(slot) => Ok(Some(slot)),
        Err(std::sync::TryLockError::WouldBlock) => Ok(None),
        Err(_) => Err(invalid("production worker lock failed")),
    }
}

impl Workers {
    pub(super) fn computing(&self) -> bool {
        self.executing.job.as_ref().is_some_and(|job| !job.is_finished())
            || self.loading.as_ref().is_some_and(|pending| !pending.job.is_finished())
    }

    pub(super) fn started(&mut self, key: Key, scope: Hash64) {
        self.running_key = Some((key, scope));
    }

    fn reap(&mut self) -> bool {
        if self.running_key.is_none() {
            return self.executing.job.is_none();
        }
        let status = match self.executing.idle() {
            Ok(false) => return false,
            Ok(true) => Ok(()),
            Err(error) => Err(error),
        };
        self.finished = self.running_key.take().map(|(key, scope)| Completion { key, scope, status, hinted: false });
        true
    }

    pub(super) fn next(&mut self, key: &Key) -> io::Result<Next<Prepared>> {
        if !self.reap() {
            return Ok(Next::Busy);
        }
        // A hard failure remains local to the exact attempt. The duty
        // journal, not the completion slot, governs any future resumption.
        if self.finished.as_ref().is_some_and(|done| done.key == *key) {
            self.finished.take().unwrap().status?;
        }
        Pending::take(&mut self.loading, key)
    }
    pub(super) fn load(&mut self, key: Key, work: ProducerWorkV1, writer: std::fs::File, delivery: Option<crate::delivery::DeliveryRun>) -> io::Result<()> {
        let path = key.path.clone();
        let job = std::thread::Builder::new().name("palw-original-model".into()).spawn(move || {
            let _writer = writer;
            Prepared::open(&path, &work, delivery.as_ref())
        })?;
        self.loading = Some(Pending { key, hinted: false, yielded: false, job });
        Ok(())
    }
}

/// At most one hint for the same operator. The caller still checks selected
/// ownership and pending status, and the worker reopens all authorizations.
pub fn prepared_offer(root: &Path) -> Option<Hash64> {
    routing_hint(root, true)
}

/// A preparation turn can consume a loaded model, but cannot publish
/// a numerical result. Leave that one-shot hint for the next signing turn.
pub fn prepared_model(root: &Path) -> Option<Hash64> {
    routing_hint(root, false)
}

fn routing_hint(root: &Path, can_publish: bool) -> Option<Hash64> {
    let mut workers = workers().ok()??;
    workers.reap();
    if let Some(p) = workers.loading.as_mut() {
        if p.key.root == root && p.hinted && p.job.is_finished() {
            workers.loading.take();
        } else if let Some(offer) = p.hint(root) {
            return Some(offer);
        }
    }
    if !can_publish {
        return None;
    }
    let done = workers.finished.as_mut()?;
    if done.hinted || done.key.root != root || done.status.is_err() {
        return None;
    }
    done.hinted = true;
    let (offer, scope) = (done.key.offer, done.scope);
    drop(workers);
    // A transient miss also releases the worker. Without a published
    // result it must wait its normal turn, not repeatedly jump the FIFO.
    std::fs::symlink_metadata(root.join(format!("minimal-original-{scope}.numerical")))
        .is_ok_and(|metadata| metadata.is_file()).then_some(offer)
}

// The proposal uses the semantic parent. The current tip may already have
// spent/released its fee or changed the pending offer. Reconcile BOTH views.
pub(super) fn check_selected(
    native: &dyn kaspa_consensus_core::api::ConsensusApi,
    params: &kaspa_consensus_core::config::params::Params,
    state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    tip: Hash64,
    work: &ProducerWorkV1,
    job: &super::Job,
    row: &kaspa_consensus_core::palw_tb1::exec_registration::ExecRegistration<'_>,
    candidate_daa: u64,
) -> io::Result<()> {
    use kaspa_consensus_core::{
        mldsa87_primitives::p2pkh_mldsa87_payload, palw_fast_worker_v1::producer::producer_locator,
        palw_mode_v2::PalwConsensusMode,
        palw_model_market_v1::moe2::{award_reference::Moe2AwardReference, settlement::Moe2ExecSlot},
        palw_state_v2::fast_jobs::inclusion_clock,
        palw_tb1::{
            exec_registration::ExecRegistrationProfile,
            qf1_original_carrier::{check_winner_funding, check_winner_intake_authority},
        },
    };
    let proposal = &work.proposal;
    let context = proposal.context().map_err(|e| invalid(format!("producer work context: {e:?}")))?;
    if work.offer.id() != job.offer
        || proposal.genesis != params.genesis.hash
        || context.registration_id != Hash64::from_bytes(row.key)
        || context.execution_anchor != proposal.execution_close
    {
        return Err(invalid("producer source differs from requested Job, registration or EXEC"));
    }
    if proposal.selected_header != tip
        || producer_locator(state, job.offer)? != Some((proposal.execution_close, context.exec_slot, proposal.reservation))
        || state.fast_cycle_offer(job.offer)?.as_ref() != Some(&work.offer)
    {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    let body = &work.offer.offer;
    let review = body.review.as_ref().ok_or_else(|| invalid("missing original review deadlines"))?;
    let lease = state.fast_cycle_lease(body.lease)?.ok_or(io::ErrorKind::WouldBlock)?;
    if lease.profile.id() != body.profile {
        return Err(invalid("producer lease profile differs"));
    }
    state.selected_rate_clock_ms()?.ok_or(io::ErrorKind::WouldBlock)?;
    let clock = inclusion_clock(params, native, state, &lease.profile)?;
    check_deadlines(candidate_daa, clock.0, review.original_deadline_daa, review.original_deadline_ms)?;
    // ProducerWorkV1 authenticated the semantic parent. A model decision,
    // pause, Bond or funding window can change before candidate admission.
    // Only check a pending new Original here, never an accepted Claim.
    let ExecRegistrationProfile::RegisteredPaidHex64 { accepted, descriptor, .. } = row.profile else {
        return Err(invalid("producer EXEC lost its registered HEX64 profile"));
    };
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
        return Err(invalid("producer needs native consensus authority"));
    };
    let slot = Moe2ExecSlot {
        registration: row.key,
        slot: context.exec_slot,
        close: proposal.execution_close,
        close_daa: work.close_daa,
        quote: row.quote.ok_or_else(|| invalid("producer lost its signed funding quote"))?,
    };
    let reference = Moe2AwardReference::for_slot(Hash64::default(), work.input.container_label(), &slot);
    if reference.reservation != proposal.reservation || work.producer != review.miner_bond {
        return Err(invalid("producer reservation or Bond differs from committed Job"));
    }
    check_winner_intake_authority(
        state,
        &bundle.state,
        params.palw_current_protocol_cut(),
        candidate_daa,
        (row.class_id, accepted, descriptor),
        work.producer,
    )
    .map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why))?;
    check_winner_funding(reference, state, candidate_daa, row, work.close_daa)
        .map_err(|why| funding_error(candidate_daa, slot.quote.deadline, why))?;
    let input = body.original_fee.input;
    if !state.fast_job_locked_fee_outpoints()?.contains(&input) {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    let coin = spendable(native, input)?;
    if coin.amount != work.offer.fee_source_amount || p2pkh_mldsa87_payload(&coin.script_public_key) != Some(work.offer.fee_payer) {
        return Err(invalid("producer Original input differs from selected fee grant"));
    }
    Ok(())
}

// A signed quote covers its deadline inclusively. Do not treat a broken
// booking inside that window as ordinary expiry.
fn funding_error(daa: u64, deadline: u64, why: &'static str) -> io::Error {
    if daa > deadline { io::Error::new(io::ErrorKind::WouldBlock, why) } else { invalid(why) }
}

// Recheck publication even on missing or invalid input. A mixed read
// cannot establish that durable Job data is inconsistent.
pub(super) fn checked_read<T>(current: impl Fn() -> io::Result<()>, read: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    current()?;
    let result = read();
    current()?;
    result
}

fn check_deadlines(daa: u64, clock_ms: u64, until_daa: u64, until_ms: u64) -> io::Result<()> {
    if daa >= until_daa || clock_ms >= until_ms {
        return Err(io::Error::new(io::ErrorKind::WouldBlock, "selected Original review deadline closed; retain existing duty"));
    }
    Ok(())
}

pub(super) fn same_generation(before: Option<u64>, after: Option<u64>) -> io::Result<()> {
    if before.is_none() || before != after {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(())
}

pub(super) fn spendable(
    native: &dyn kaspa_consensus_core::api::ConsensusApi,
    point: kaspa_consensus_core::tx::TransactionOutpoint,
) -> io::Result<kaspa_consensus_core::tx::UtxoEntry> {
    let entry = native.get_checked_virtual_utxo_entry_v1(point)?.ok_or(io::ErrorKind::WouldBlock)?;
    if native.get_checked_selected_utxo_entry_v1(point)?.as_ref() != Some(&entry) {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(entry)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidate_quote_is_inclusive_and_preserves_booking_errors() {
        assert_eq!(funding_error(99, 100, "booking").kind(), io::ErrorKind::InvalidData);
        assert_eq!(funding_error(100, 100, "booking").kind(), io::ErrorKind::InvalidData);
        assert_eq!(funding_error(101, 100, "expired").kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    fn changed_publication_supersedes_missing_invalid_and_successful_reads() {
        for result in [Ok(Some(1)), Ok(None), Err(invalid("transient mismatch"))] {
            let generation = std::cell::Cell::new(Some(1));
            let read = checked_read(
                || same_generation(Some(1), generation.get()),
                || {
                    generation.set(Some(3));
                    result
                },
            );
            assert_eq!(read.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
        let stable = checked_read(|| Ok(()), || Err::<(), _>(invalid("real mismatch")));
        assert_eq!(stable.unwrap_err().kind(), io::ErrorKind::InvalidData);
        let stale = checked_read::<()>(|| same_generation(Some(1), None), || panic!("stale read"));
        assert_eq!(stale.unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }

    fn key() -> Key {
        let h = Hash64::from_u64_word;
        Key {
            root: "operator".into(),
            path: "model".into(),
            offer: h(1),
            binding: h(2),
            epoch: 3,
            close: h(4),
            child: h(5),
            reservation: h(6),
            actor: h(7),
        }
    }

    fn complete(value: io::Result<u64>) -> Option<Pending<u64>> {
        let job = std::thread::spawn(move || value);
        while !job.is_finished() {
            std::thread::yield_now()
        }
        Some(Pending { key: key(), hinted: false, yielded: false, job })
    }

    #[test]
    fn matching_work_can_consume_the_preparation_once() {
        let mut slot = complete(Ok(11));
        let p = slot.as_mut().unwrap();
        assert_eq!(p.hint(Path::new("other")), None);
        assert_eq!(p.hint(&key().root), Some(key().offer));
        assert_eq!(p.hint(&key().root), None);
        assert!(matches!(Pending::take(&mut slot, &key()).unwrap(), Next::Ready(11)));
        assert!(matches!(Pending::take(&mut slot, &key()).unwrap(), Next::Load));
    }

    #[test]
    fn fork_import_or_changed_authority_must_reopen() {
        let h = Hash64::from_u64_word(8);
        for changed in [
            Key { close: h, ..key() },
            Key { child: h, ..key() },
            Key { epoch: 8, ..key() },
            Key { binding: h, ..key() },
            Key { offer: h, ..key() },
            Key { reservation: h, ..key() },
            Key { actor: h, ..key() },
            Key { path: "other".into(), ..key() },
            Key { root: "other".into(), ..key() },
        ] {
            let mut slot = complete(Ok(11));
            assert!(matches!(Pending::take(&mut slot, &changed).unwrap(), Next::Busy));
            assert!(matches!(Pending::take(&mut slot, &changed).unwrap(), Next::Load));
            assert!(slot.is_none());
        }
    }

    #[test]
    fn missing_source_only_defers_the_job_that_requested_it() {
        let mut slot = complete(Err(io::ErrorKind::NotFound.into()));
        assert!(matches!(Pending::take(&mut slot,&key()),Err(e) if e.kind()==io::ErrorKind::NotFound));
        assert!(matches!(Pending::take(&mut slot, &key()).unwrap(), Next::Load));
        let mut slot = complete(Err(io::ErrorKind::WouldBlock.into()));
        assert_eq!(slot.as_mut().unwrap().hint(&key().root), Some(key().offer));
        let other = Key { offer: Hash64::from_u64_word(10), ..key() };
        assert!(matches!(Pending::take(&mut slot, &other).unwrap(), Next::Load));
    }

    #[test]
    fn require_stable_generation_and_both_original_clocks_open() {
        assert!(same_generation(Some(5), Some(5)).is_ok());
        for (a, b) in [(None, None), (Some(5), None), (None, Some(5)), (Some(5), Some(6))] {
            assert_eq!(same_generation(a, b).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
        assert!(check_deadlines(9, 999, 10, 1000).is_ok());
        for (daa, ms) in [(10, 999), (9, 1000), (10, 1000), (u64::MAX, 0), (0, u64::MAX)] {
            assert_eq!(check_deadlines(daa, ms, 10, 1000).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
    }
}
