//! Keep the first signed packet for an initial miner authorization across
//! restart. The public outbox remains in the existing SignedStage format.
use super::{
    PaidCheckpoint, SignedStage, check_new_miner_output, error, follow_registration_stage, selected_carriage, submit_saved_using,
    worker_sink,
};
use crate::{CliError, CliResult, node::Ctx, wallet};
use kaspa_consensus_core::{
    Hash64,
    palw_tb1::exec_close_carrier::{EXEC_CLOSE_CARRIER_TAG, ExecCloseCarrier},
    tx::Transaction,
};
use misaka_cli::paid_hex64::MinerAuthorization;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{ErrorKind, Read},
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

fn directory(path: &Path) -> &Path {
    path.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new("."))
}

pub(super) fn journal_path(
    output: &Path,
    genesis: Hash64,
    assignment: Hash64,
    miner_path: &Path,
    registration: &[u8],
    miner: &[u8],
    signers: Option<&[u8]>,
    shared_exec: bool,
) -> Result<PathBuf, CliError> {
    let cwd = std::env::current_dir().map_err(error)?;
    let miner_directory = directory(miner_path).canonicalize().map_err(error)?;
    let mut digest = blake2b_simd::State::new();
    digest.update(b"MISAKA/miner/local-registration/v1");
    for field in [
        genesis.as_byte_slice(),
        assignment.as_byte_slice(),
        cwd.as_os_str().as_bytes(),
        miner_directory.as_os_str().as_bytes(),
        registration,
        miner,
        signers.unwrap_or_default(),
    ] {
        digest.update(&(field.len() as u64).to_be_bytes());
        digest.update(field);
    }
    if shared_exec {
        digest.update(b"shared-exec");
    }
    Ok(directory(output).join(format!(".palw-registration-{}.json", digest.finalize().to_hex())))
}

pub(super) fn restore(journal: &Path, output: &Path) -> Result<Option<SignedStage>, CliError> {
    let file = match fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(journal) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            check_new_miner_output(output)?;
            return Ok(None);
        }
        Err(e) => return Err(error(e)),
    };
    let expected = file.metadata().map_err(error)?;
    const LIMIT: u64 = 64 << 20;
    if !expected.is_file() || expected.len() > LIMIT {
        return Err(error("registration journal is not a bounded regular file"));
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes).map_err(error)?;
    if bytes.len() as u64 > LIMIT {
        return Err(error("registration journal exceeds its bound"));
    }
    let stage = serde_json::from_slice(&bytes).map_err(error)?;
    match fs::hard_link(journal, output) {
        Ok(()) => (),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => (),
        Err(e) => return Err(error(e)),
    }
    let actual = fs::symlink_metadata(output).map_err(error)?;
    if !actual.is_file() || (actual.dev(), actual.ino()) != (expected.dev(), expected.ino()) {
        return Err(error("registration output belongs to a different authorization"));
    }
    File::open(directory(output)).and_then(|dir| dir.sync_all()).map_err(error)?;
    Ok(Some(stage))
}

#[derive(Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct CertifiedAttempt {
    pub(super) genesis: Hash64,
    pub(super) registration_tx: Hash64,
    pub(super) slot: u64,
    pub(super) close: Hash64,
    pub(super) certificate: Hash64,
}

/// A funded wrapper can change when an EXEC close is assembled. Keep a
/// branch guard shared by all wrappers for the same signed registration slot.
pub(super) fn slot_attempt_id(close: &ExecCloseCarrier<'_>, slot: u64) -> Result<Hash64, CliError> {
    let (_, row) = close.proposed_registration(slot).map_err(|e| error(format!("invalid proposed miner slot: {e:?}")))?;
    let mut digest = blake2b_simd::State::new();
    digest.update(b"MISAKA/miner/certified-registration-key/v1");
    digest.update(&row.key);
    Ok(Hash64::from_bytes(*digest.finalize().as_array()))
}

fn attempt_path(registration: &Path, genesis: Hash64, signed_tx: Hash64, slot: u64) -> PathBuf {
    // Keep the name below the filesystem component limit for 64-byte hashes.
    let mut hash = blake2b_simd::State::new();
    hash.update(b"MISAKA/miner/certified-attempt/v1");
    hash.update(genesis.as_byte_slice());
    hash.update(signed_tx.as_byte_slice());
    hash.update(&slot.to_be_bytes());
    directory(registration).join(format!(".palw-attempt-{}.json", hash.finalize().to_hex()))
}

impl CertifiedAttempt {
    pub(super) fn recorded(registration: &Path, genesis: Hash64, signed_tx: Hash64, slot: u64) -> Result<Option<Self>, CliError> {
        let path = attempt_path(registration, genesis, signed_tx, slot);
        let Some(saved) = super::signing_journal::read::<Self>(&path, 4096)? else { return Ok(None) };
        if (saved.genesis, saved.registration_tx, saved.slot) != (genesis, signed_tx, slot) {
            return Err(error("recorded attempt belongs to another registration"));
        }
        Ok(Some(saved))
    }

    // A selected Original must already have both guards. The general
    // check_recorded() also runs before the first reservation, so absence is
    // allowed there but is not evidence of a completed mining attempt.
    pub(super) fn require_recorded(&self, registration: &Path) -> CliResult {
        let path = attempt_path(registration, self.genesis, self.registration_tx, self.slot);
        let saved = super::signing_journal::read::<Self>(&path, 4096)?;
        if saved.as_ref() != Some(self) {
            return Err(error("missing or different certified attempt for selected Original"));
        }
        Ok(())
    }

    // A durable outcome can only follow both reservations. Missing evidence
    // must not be recreated from the branch observed after a restart.
    pub(super) fn require_pair(&self, registration: &Path, slot_id: Hash64) -> CliResult {
        if self.registration_tx == slot_id {
            return Err(error("attempt guard identifiers coincide"));
        }
        self.require_recorded(registration)?;
        Self { registration_tx: slot_id, ..*self }.require_recorded(registration)
    }

    pub(super) fn check_recorded(&self, registration: &Path) -> CliResult {
        if Self::recorded(registration, self.genesis, self.registration_tx, self.slot)?.as_ref().is_some_and(|v| v != self) {
            return Err(error("certified EXEC changed after this registration's mining attempt began"));
        }
        Ok(())
    }

    pub(super) fn reserve(&self, registration: &Path) -> CliResult {
        let path = attempt_path(registration, self.genesis, self.registration_tx, self.slot);
        let dir = directory(&path);
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(error)?;
        serde_json::to_writer(tmp.as_file_mut(), self).map_err(error)?;
        tmp.as_file().sync_all().map_err(error)?;
        if let Err(e) = tmp.persist_noclobber(&path) {
            if e.error.kind() != ErrorKind::AlreadyExists {
                return Err(error(e));
            }
            self.require_recorded(registration)?;
        }
        File::open(dir).and_then(|dir| dir.sync_all()).map_err(error)
    }
}

pub(super) async fn drive(
    ctx: &Ctx,
    node: &wallet::NodeView,
    stage: SignedStage,
    selector: super::assignment::Assignment,
    assignment: Hash64,
    registration: &Path,
    miner: MinerAuthorization,
    output: &Path,
    checkpoint: Option<PaidCheckpoint>,
    route: &super::ExecDraftRoute,
) -> CliResult {
    if stage.genesis != node.params.genesis.hash {
        return Err(error("saved registration belongs to another genesis"));
    }
    let transactions = stage.transactions.iter().cloned().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
    let mut closes = transactions.iter().filter(|tx| tx.payload.starts_with(EXEC_CLOSE_CARRIER_TAG));
    let tx = closes.next().ok_or_else(|| error("missing signed registration"))?;
    if closes.next().is_some() {
        return Err(error("ambiguous saved EXEC registration"));
    }
    let close = ExecCloseCarrier::decode(&tx.payload, usize::from(u16::MAX), node.params.max_block_mass as usize)
        .map_err(|e| error(format!("invalid saved EXEC registration: {e:?}")))?;
    let signed_tx = kaspa_consensus_core::hashing::tx::hash(tx);
    let slot_id = slot_attempt_id(&close, miner.slot())?;
    let mut last_tip = None;
    let (tip, view, header) = loop {
        let tip = worker_sink(node).await?;
        if last_tip == Some(tip) {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            continue;
        }
        let (view, header) = selected_carriage(node, tip).await?;
        if let Some(anchor) = checkpoint {
            anchor.check(node).await?;
            if worker_sink(node).await? != tip {
                continue;
            }
        }
        let selected = selector.resolve(&view.state, stage.genesis, registration)?;
        let prepared = view.state.tb1_common_prepared_epoch(close.preparation).map_err(error)?.map(|epoch| epoch.assignment);
        if selected.is_some_and(|id| id != assignment) || prepared.is_some_and(|id| id != assignment) {
            return Err(error("saved registration differs from the selected assignment"));
        }
        if selected.is_some() && prepared.is_some() {
            break (tip, view, header);
        }
        if view.parent_daa >= close.closure.round.deadline_exclusive_daa {
            if worker_sink(node).await? != tip {
                continue;
            }
            ensure_unattempted(registration, stage.genesis, signed_tx, miner.slot(), output)?;
            if CertifiedAttempt::recorded(registration, stage.genesis, slot_id, miner.slot())?.is_some() {
                return Err(error("saved mining attempt lost its PREPARED assignment"));
            }
            return Err(super::expired_mining_window(
                "preparation_absent",
                serde_json::json!({"registrationTx":signed_tx,
                "slot":miner.slot(),"stateDaa":view.parent_daa}),
                &header,
                view.parent,
                None,
                Some(close.closure.round.deadline_exclusive_daa),
            ));
        }
        last_tip = Some(tip);
    };
    if tip == stage.pinned_block
        && CertifiedAttempt::recorded(registration, stage.genesis, signed_tx, miner.slot())?.is_none()
        && CertifiedAttempt::recorded(registration, stage.genesis, slot_id, miner.slot())?.is_none()
    {
        if let Some(anchor) = checkpoint {
            anchor.check(node).await?;
        }
        // A reorg back to the signing parent cannot authorize sending a
        // registration again when an outcome survived but its guards did not.
        check_empty_outcome(output)?;
        miner.check_proposed_slot(&node.params, &view.state, &close).map_err(error)?;
        miner
            .check_registration_funding(&view.state, transactions.iter().flat_map(|tx| tx.inputs.iter().map(|i| i.previous_outpoint)))
            .map_err(error)?;
        let result = match route {
            super::ExecDraftRoute::Individual => submit_saved_using(ctx, &stage, Some(node)).await,
            super::ExecDraftRoute::ConnectedNode => {
                send_exec_draft(node, node, &stage, &transactions, tx, &header, &view.state, &close, miner.slot()).await
            }
            super::ExecDraftRoute::Producer(endpoint) => {
                let producer_ctx = Ctx { rpc: Some(endpoint.clone()), ..ctx.clone() };
                let producer = wallet::connect(&producer_ctx).await?;
                super::check_paid_profile(&producer).await?;
                if let Some(anchor) = checkpoint {
                    anchor.check(&producer).await?;
                }
                send_exec_draft(node, &producer, &stage, &transactions, tx, &header, &view.state, &close, miner.slot()).await
            }
        };
        if let Err(e) = result {
            if worker_sink(node).await? == tip {
                return Err(e);
            }
        }
    }
    follow_registration_stage(ctx, stage, registration, miner, output, checkpoint, route.shared()).await
}

async fn send_exec_draft(
    node: &wallet::NodeView,
    producer: &wallet::NodeView,
    stage: &SignedStage,
    transactions: &[Transaction],
    carrier: &Transaction,
    header: &kaspa_rpc_core::RpcHeader,
    selected: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    close: &ExecCloseCarrier<'_>,
    slot: u64,
) -> CliResult {
    use kaspa_consensus_core::palw_tb1::moe2_exec_close::BALLOT_PROGRAM_TAG;
    use kaspa_rpc_core::{RpcTransaction, SubmitPaidExecDraftRequest, api::rpc::RpcApi};
    let programs: Vec<_> = transactions.iter().filter(|tx| tx.payload.starts_with(BALLOT_PROGRAM_TAG)).collect();
    let [program] = programs.as_slice() else {
        return Err(error("shared EXEC draft requires one signed program"));
    };
    let (blue, daa) = super::lifecycle_inclusion_clock(node, header, carrier).await?;
    super::first_exec::review_saved(node, selected, header, close, blue, daa).await?;
    if super::first_exec::configured(&node.params) {
        if stage.pinned_block != header.hash || selected.last_point().map(|point| point.block) != Some(stage.source_parent) {
            return Err(error("saved EXEC draft differs from its pinned state parent"));
        }
        if super::lifecycle_inclusion_clock(node, header, carrier).await? != (blue, daa)
            || worker_sink(node).await? != stage.pinned_block
        {
            return Err(error("shared EXEC draft candidate changed during budget review"));
        }
    }
    let request = SubmitPaidExecDraftRequest {
        genesis: stage.genesis,
        pinned_block: stage.pinned_block,
        source_parent: stage.source_parent,
        candidate_daa: daa,
        close: RpcTransaction::from(carrier),
        program: RpcTransaction::from(*program),
    };
    let accepted =
        misaka_palw_sdk::state_carriage_rpc::read_with_transport_retry(|| producer.client.submit_paid_exec_draft(request.clone()))
            .await
            .map_err(error)?;
    let row = close.proposed_registration(slot).map_err(|e| error(format!("invalid shared EXEC draft slot: {e:?}")))?.1;
    if (accepted.slot, accepted.registration_key) != (slot, Hash64::from_bytes(row.key)) {
        return Err(error("producer acknowledgement differs from the signed EXEC registration"));
    }
    Ok(())
}

pub(super) fn miss_path(output: &Path) -> PathBuf {
    let mut miss = output.as_os_str().to_owned();
    miss.push(".miss.json");
    PathBuf::from(miss)
}

pub(super) fn check_empty_outcome(output: &Path) -> CliResult {
    check_new_miner_output(output)?;
    check_new_miner_output(&miss_path(output))
}

/// Losing the PREPARED row on a replacement branch cannot authorize another draw.
pub(super) fn ensure_unattempted(registration: &Path, genesis: Hash64, signed_tx: Hash64, slot: u64, output: &Path) -> CliResult {
    let attempt = attempt_path(registration, genesis, signed_tx, slot);
    let miss = miss_path(output);
    for path in [attempt.as_path(), output, miss.as_path()] {
        match fs::symlink_metadata(path) {
            Ok(_) => return Err(error("saved mining attempt lost its PREPARED assignment")),
            Err(e) if e.kind() == ErrorKind::NotFound => (),
            Err(e) => return Err(error(e)),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_attempt_requires_its_own_bounded_regular_record() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("registration.json");
        let id = Hash64::from_u64_word;
        let mut attempt = CertifiedAttempt { genesis: id(1), registration_tx: id(2), slot: 3, close: id(4), certificate: id(5) };
        assert!(attempt.require_recorded(&path).is_err());
        attempt.reserve(&path).unwrap();
        assert!(attempt.require_recorded(&path).is_ok());
        attempt.certificate = id(6);
        assert!(attempt.require_recorded(&path).is_err());
        let file = attempt_path(&path, id(1), id(2), 3);
        std::fs::rename(&file, tmp.path().join("other")).unwrap();
        std::os::unix::fs::symlink("other", file).unwrap();
        attempt.certificate = id(5);
        assert!(attempt.require_recorded(&path).is_err());
    }

    #[test]
    fn saved_outcome_requires_both_guards_without_repair() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("registration.json");
        let id = Hash64::from_u64_word;
        let attempt = CertifiedAttempt { genesis: id(1), registration_tx: id(2), slot: 3, close: id(4), certificate: id(5) };
        let slot = CertifiedAttempt { registration_tx: id(6), ..attempt };
        let check = || attempt.require_pair(&path, id(6));
        assert!(check().is_err());
        attempt.reserve(&path).unwrap();
        assert!(check().is_err());
        assert!(!attempt_path(&path, id(1), id(6), 3).exists());
        assert!(attempt.require_pair(&path, id(2)).is_err());
        slot.reserve(&path).unwrap();
        check().unwrap();
        fs::remove_file(attempt_path(&path, id(1), id(2), 3)).unwrap();
        assert!(check().is_err());
        attempt.reserve(&path).unwrap();
        let stale = CertifiedAttempt { certificate: id(7), ..slot };
        fs::write(attempt_path(&path, id(1), id(6), 3), serde_json::to_vec(&stale).unwrap()).unwrap();
        assert!(check().is_err());
    }

    #[test]
    fn stale_miss_and_dangling_original_block_fresh_registration() {
        let tmp = tempfile::tempdir().unwrap();
        let original = tmp.path().join("out.1.json");
        check_empty_outcome(&original).unwrap();
        let miss = tmp.path().join("out.1.json.miss.json");
        fs::write(&miss, []).unwrap();
        assert!(check_empty_outcome(&original).is_err());
        fs::remove_file(miss).unwrap();
        std::os::unix::fs::symlink("missing", &original).unwrap();
        assert!(check_empty_outcome(&original).is_err());
    }

    #[test]
    fn recovery_rejects_indirect_or_oversize_attempts_and_registrations() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("registration.json");
        let id = Hash64::from_u64_word;
        let attempt = CertifiedAttempt { genesis: id(1), registration_tx: id(2), slot: 3, close: id(4), certificate: id(5) };
        let guard = attempt_path(&path, id(1), id(2), 3);
        let other = tmp.path().join("other");
        fs::write(&other, serde_json::to_vec(&attempt).unwrap()).unwrap();
        std::os::unix::fs::symlink(&other, &guard).unwrap();
        assert!(attempt.check_recorded(&path).is_err());
        assert!(attempt.reserve(&path).is_err());
        fs::remove_file(&guard).unwrap();
        let mut oversized = serde_json::to_vec(&attempt).unwrap();
        oversized.resize(4097, b' ');
        fs::write(&guard, oversized).unwrap();
        assert!(attempt.check_recorded(&path).is_err());
        let journal = tmp.path().join("journal");
        let stage = serde_json::json!({"genesis":id(1),"pinned_block":id(2),"source_parent":id(3),"transactions":[]});
        fs::write(&other, serde_json::to_vec(&stage).unwrap()).unwrap();
        std::os::unix::fs::symlink(&other, &journal).unwrap();
        assert!(restore(&journal, &path).is_err());
        assert!(path.symlink_metadata().is_err());
    }

    #[test]
    fn reorg_cannot_start_a_second_draw_for_the_same_registration() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("registered.json");
        let id = Hash64::from_u64_word;
        let mut attempt = CertifiedAttempt { genesis: id(1), registration_tx: id(2), slot: 3, close: id(4), certificate: id(5) };
        attempt.reserve(&path).unwrap();
        attempt.reserve(&path).unwrap();
        let saved = CertifiedAttempt::recorded(&path, id(1), id(2), 3).unwrap().unwrap();
        assert_eq!(saved.close, id(4));
        assert_eq!(saved.certificate, id(5));
        let stable_slot = CertifiedAttempt { registration_tx: id(10), ..attempt };
        stable_slot.reserve(&path).unwrap();
        let repackaged = tmp.path().join("repackaged.json");
        assert!(CertifiedAttempt::recorded(&repackaged, id(1), id(11), 3).unwrap().is_none());
        assert!(CertifiedAttempt::recorded(&repackaged, id(1), id(10), 3).unwrap().is_some());
        let replacement_branch = CertifiedAttempt { close: id(12), ..stable_slot };
        assert!(replacement_branch.reserve(&repackaged).is_err());
        assert!(CertifiedAttempt::recorded(&path, id(1), id(2), 4).unwrap().is_none());
        attempt.certificate = id(6);
        assert!(attempt.reserve(&path).is_err());
        attempt.close = id(7);
        assert!(attempt.reserve(&path).is_err());
        attempt.registration_tx = id(8);
        attempt.reserve(&path).unwrap();
    }

    #[test]
    fn missing_preparation_cannot_retire_a_saved_attempt_original_or_miss() {
        let directory = tempfile::tempdir().unwrap();
        let registration = directory.path().join("registration.json");
        let original = directory.path().join("original.json");
        let id = Hash64::from_u64_word;
        let check = || ensure_unattempted(&registration, id(1), id(2), 0, &original);
        check().unwrap();
        for path in [attempt_path(&registration, id(1), id(2), 0), original.clone(), original.with_extension("json.miss.json")] {
            fs::write(&path, []).unwrap();
            assert!(check().is_err());
            fs::remove_file(path).unwrap();
        }
        check().unwrap();
    }

    #[test]
    fn recovery_links_only_the_original_signed_stage() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("registered.json");
        let id = Hash64::default();
        let key = |reg: &[u8], miner: &[u8]| journal_path(&path, id, id, &path, reg, miner, None, false).unwrap();
        let journal = key(b"a", b"bc");
        let other = key(b"ab", b"c");
        assert_ne!(journal, other);
        assert!(restore(&journal, &path).unwrap().is_none());
        let stage = serde_json::json!({"genesis":id,"pinned_block":id,"source_parent":id,"transactions":[]});
        fs::write(&journal, serde_json::to_vec(&stage).unwrap()).unwrap();
        assert!(restore(&journal, &path).unwrap().is_some());
        assert!(restore(&journal, &path).unwrap().is_some());
        assert!(restore(&other, &path).is_err());
        fs::write(&other, serde_json::to_vec(&stage).unwrap()).unwrap();
        assert!(restore(&other, &path).is_err());
        fs::remove_file(&path).unwrap();
        assert!(restore(&journal, &path).unwrap().is_some());
        assert_eq!(fs::metadata(path).unwrap().ino(), fs::metadata(journal).unwrap().ino());
    }
}
