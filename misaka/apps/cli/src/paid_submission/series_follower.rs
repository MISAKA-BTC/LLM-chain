//! A relative follower may start before the miner. Only a pinned finite
//! Individual series can supply a predecessor; no directory is searched.
use super::{
    Assignment, JobGuard, MinerInputs, Series, SeriesAssignment, Target, award_receipts, checked_assignment,
    error, follow_on, job_binding, registration_resume, signing_journal,
};
use crate::{CliError, CliResult, wallet};
use kaspa_consensus_core::{
    Hash64, hashing::tx::hash, palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1, palw_state_v2::PalwChainStateV2,
    palw_tb1::exec_close_carrier::{EXEC_CLOSE_CARRIER_TAG, ExecCloseCarrier}, tx::Transaction,
};
use misaka_cli::paid_hex64::AssignmentClaimAuthorization;
use serde_json::{Value, json};
use std::{os::unix::fs::MetadataExt, path::{Path, PathBuf}};

pub(crate) struct Selector {
    assignment: SeriesAssignment,
    series: Option<Box<Relative>>,
}

struct Relative {
    root: PathBuf,
    root_id: (u64, u64),
    sha: String,
    genesis: Hash64,
    binding: Value,
    authority: Value,
    chain: Vec<SeriesAssignment>,
    directory: PathBuf,
    miner: PathBuf,
    slot: u64,
    opening: misaka_cli::paid_hex64::JobOpening,
    registration_bytes: Vec<u8>,
    miner_bytes: Vec<u8>,
    signer_bytes: Option<Vec<u8>>,
}

pub(super) fn directory_id(path: &Path) -> Result<(u64, u64), CliError> {
    let meta = path.symlink_metadata().map_err(error)?;
    if !meta.is_dir() || meta.mode() & 0o022 != 0 || path.canonicalize().map_err(error)? != path {
        return Err(error("relative follower requires a canonical miner directory without group or other write access"));
    }
    Ok((meta.dev(), meta.ino()))
}

fn target_pin(directory: &Path, genesis: Hash64) -> Result<Option<super::AssignmentPin>, CliError> {
    if !directory.try_exists().map_err(error)? { return Ok(None); }
    directory_id(directory)?;
    JobGuard::recorded_assignment(directory, genesis)
}

fn matches_record(path: &Path, expected: &Value, limit: usize) -> Result<bool, CliError> {
    match signing_journal::read::<Value>(path, limit)? {
        None => Ok(false),
        Some(actual) if actual == *expected => Ok(true),
        Some(_) => Err(error("retained miner series differs from follower authorization")),
    }
}

fn parse_selector(raw: &str) -> Result<SeriesAssignment, CliError> {
    let Some(value) = raw.strip_prefix("successor-of-job:") else {
        return raw.parse().map(SeriesAssignment::Selected).map_err(error);
    };
    let prior = value.parse::<usize>().map_err(error)?;
    if prior.to_string() != value || prior >= super::MAX_SERIES_JOBS - 1 {
        return Err(error("invalid earlier series job index"));
    }
    Ok(SeriesAssignment::Prior { successor_of_job: prior })
}

impl Selector {
    pub(crate) fn load(raw: &str, manifest: Option<PathBuf>, digest: Option<String>, outbox: Option<PathBuf>,
        isolated: bool) -> Result<Self, CliError> {
        let assignment = parse_selector(raw)?;
        if let SeriesAssignment::Selected(_) = assignment {
            if manifest.is_some() || digest.is_some() || outbox.is_some() {
                return Err(error("series options require successor-of-job"));
            }
            return Ok(Self { assignment, series: None });
        }
        let (Some(manifest), Some(sha), Some(root)) = (manifest, digest, outbox) else {
            return Err(error("successor-of-job requires --series-manifest, --series-sha256 and --series-outbox"));
        };
        let root_id = directory_id(&root)?;
        if !manifest.is_absolute() || manifest.canonicalize().map_err(error)? != manifest {
            return Err(error("relative follower requires a canonical series manifest path"));
        }
        let bytes = misaka_cli::paid_hex64::read(&manifest, 4 << 20).map_err(error)?;
        if follow_on::sha(&bytes) != sha { return Err(error("follower series manifest digest differs")); }
        let series: Series = serde_json::from_slice(&bytes).map_err(error)?;
        series.validate(isolated)?;
        let genesis = series.genesis;
        let base = manifest.parent().ok_or_else(|| error("missing series directory"))?;
        let goal = series.follow_on.as_ref().ok_or_else(|| error("missing finite confirmation goal"))?;
        let target = Target::load(base, &root, genesis, goal)?;
        let cwd = std::env::current_dir().map_err(error)?;
        let binding = json!({"manifestSha256":sha,"genesis":genesis,"target":target.identity(),"workingDirectory":cwd});
        let mut jobs = Vec::new();
        let mut selected = None;
        for entry in &series.assignments {
            let miner = base.join(&entry.mine_request);
            let signers = entry.panel_signers.as_ref().map(|p| base.join(p));
            let inputs = MinerInputs::load(&base.join(&entry.request), &miner, signers.as_deref())?;
            jobs.push(job_binding(entry.assignment, &miner, &inputs, entry.panel_archive_provider)?);
            if entry.assignment == assignment { selected = Some((miner, inputs)); }
        }
        let (miner, inputs) = selected.ok_or_else(|| error("relative follower job not authorized in series"))?;
        let authority = json!({"version":1,"genesis":genesis,"manifest":signing_journal::digest(&bytes)?,"jobs":jobs,"cwd":cwd});
        // validate() ensures every link decreases and no selector repeats.
        let mut chain = Vec::new();
        let mut current = assignment;
        while let SeriesAssignment::Prior { successor_of_job } = current {
            current = series.assignments[successor_of_job].assignment;
            chain.push(current);
        }
        chain.reverse();
        let directory = root.join(assignment.directory_name());
        let opening = super::super::checked_miner_job(&inputs.intent, &inputs.miner)?;
        let relative = Relative { root, root_id, sha, genesis, binding, authority, chain, directory, miner,
            slot: inputs.miner.slot(), opening, registration_bytes: inputs.registration_bytes,
            miner_bytes: inputs.miner_bytes, signer_bytes: inputs.signer_bytes };
        relative.ready()?;
        Ok(Self { assignment, series: Some(Box::new(relative)) })
    }

    pub(crate) fn check_grant(&self, grant: &AssignmentClaimAuthorization) -> CliResult {
        let Some(series) = &self.series else { return Ok(()) };
        if grant.slot != series.slot { return Err(error("relative follower slot differs from miner")); }
        let opening = grant.job_opening().map_err(error)?;
        let value = json!(opening);
        let token_only = grant.actor.is_none() && value["source"].is_null() && value["tokenizer"].is_null();
        if opening != series.opening && !(token_only && value["tokenRoot"] == json!(series.opening)["tokenRoot"]) {
            return Err(error("relative follower job opening differs from miner"));
        }
        Ok(())
    }

    pub(crate) fn describe(&self, report: &mut Value) {
        report["assignment"] = json!(self.assignment);
        if let Some(series) = &self.series { report["seriesManifestSha256"] = json!(series.sha); }
    }

    /// Local readiness is independent of chain progression. This probe never
    /// authorizes work; resolve() checks every record against selected state.
    pub(crate) fn waiting_for_miner(&self, genesis: Hash64) -> Result<bool, CliError> {
        let Some(series) = &self.series else { return Ok(false) };
        if genesis != series.genesis { return Err(error("relative follower genesis differs from selected network")); }
        if !series.ready()? { return Ok(true); }
        let pins = resolve_chain(&series.root, genesis, &series.chain, |_, _, _| Ok(true))?;
        Ok(pins.is_none() || target_pin(&series.directory, genesis)?.is_none())
    }

    pub(crate) fn resolve(&self, state: &PalwChainStateV2, genesis: Hash64, output: &Path) -> Result<Option<Hash64>, CliError> {
        let Some(series) = &self.series else {
            return self.assignment.resolve(0, &[])?.resolve_retained(state, genesis, output);
        };
        if genesis != series.genesis { return Err(error("relative follower genesis differs from selected network")); }
        let Some(selector) = series.predecessor(state)? else { return Ok(None) };
        // A predecessor can have different successors across a reorg. Wait
        // for the miner to bind the target before pinning the follower.
        let Some(pin) = target_pin(&series.directory, genesis)? else { return Ok(None) };
        let (original, selected) = award_receipts::retained_assignment(state, genesis, selector,
            &series.directory.join("registration.json"), Some(&pin))?;
        if !selected { return Ok(None); }
        let follower = selector.resolve_retained(state, genesis, output)?;
        if follower.is_some_and(|id| id != original) {
            return Err(error("follower successor differs from the retained miner assignment"));
        }
        Ok(follower)
    }

    pub(crate) async fn verify_claim(&self, node: &wallet::NodeView, view: &PalwStateCarriageVerifiedV1,
        assignment: Hash64, close: Hash64, claim: Hash64, original: Hash64) -> CliResult {
        let Some(series) = &self.series else { return Ok(()) };
        let selector = series.predecessor(&view.state)?.ok_or_else(|| error("lost miner series authority"))?;
        directory_id(&series.directory)?;
        let registration = series.directory.join("registration.json");
        let pin = JobGuard::recorded_assignment(&series.directory, series.genesis)?
            .ok_or_else(|| error("selected relative claim lacks its miner assignment pin"))?;
        let selected = checked_assignment(&view.state, series.genesis, selector, &registration, Some(&pin))?;
        if selected != assignment { return Err(error("relative claim changed assignment")); }
        let journal = registration_resume::journal_path(&registration, series.genesis, assignment, &series.miner,
            &series.registration_bytes, &series.miner_bytes, series.signer_bytes.as_deref(), false)?;
        // A miner may have sealed the packet before publishing its link.
        // Require the same slot guards and selected body in either case.
        let stage = award_receipts::read_registration(&journal, &registration)?.stage;
        let native = stage.transactions.into_iter().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
        let mut carriers = native.iter().filter(|tx| tx.payload.starts_with(EXEC_CLOSE_CARRIER_TAG));
        let tx = carriers.next().ok_or_else(|| error("missing relative EXEC registration"))?;
        let proposed = ExecCloseCarrier::decode(&tx.payload, usize::from(u16::MAX), node.params.max_block_mass as usize)
            .map_err(|e| error(format!("invalid relative registration: {e:?}")))?;
        let (receipt, certificate) = view.state.read_certified_exec(view.parent, close).map_err(error)?;
        let slot = series.slot;
        let attempt = registration_resume::CertifiedAttempt::recorded(&registration, series.genesis, hash(tx), slot)?
            .ok_or_else(|| error("missing relative miner attempt"))?;
        if carriers.next().is_some() || stage.genesis != series.genesis || stage.pinned_block != receipt.selected_parent()
            || receipt.preparation_for(close) != Some(proposed.preparation)
            || view.state.tb1_common_preparation_assignment(proposed.preparation) != Some(assignment)
            || receipt.freeze_id != proposed.closure.commitment(stage.pinned_block)
            || (attempt.close, attempt.certificate) != (close, certificate.certificate())
        {
            return Err(error("relative follower registration differs from certified EXEC"));
        }
        let slot_id = registration_resume::slot_attempt_id(&proposed, slot)?;
        attempt.require_pair(&registration, slot_id)?;
        let body = super::super::qf1_source_body(node, &view.state, close).await?;
        if !super::super::contains_signed_group(&body.transactions, &native) {
            return Err(error("selected close lacks the relative miner registration"));
        }
        let (_, registered, _) = ExecCloseCarrier::read_accepted_registration(&body, &receipt, slot)
            .map_err(|e| error(format!("invalid selected relative slot: {e:?}")))?;
        let kaspa_consensus_core::palw_tb1::exec_registration::ExecRegistrationProfile::RegisteredPaidHex64 { accepted, .. } =
            registered.profile else { return Err(error("relative job lacks registered HEX64 terms")); };
        let request: misaka_cli::paid_registration::RegistrationRequest<Option<Hash64>> =
            serde_json::from_slice(&series.registration_bytes).map_err(error)?;
        if accepted != request.accepted {
            return Err(error("relative EXEC differs from the authorized model decision"));
        }
        let retained = attempt.retained_outcome(&registration, slot_id)?;
        let award_receipts::original::Local::Original { stage: saved, .. } =
            award_receipts::original::inspect(&series.directory.join("original.json"), retained)?
        else { return Err(error("selected claim lacks the relative miner Original")); };
        let group = saved.transactions.into_iter().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
        let job = Moe2AwardReference::from_transactions(&group).map_err(|e| error(e.reason()))?;
        let block = super::super::qf1_source_body(node, &view.state, original).await?;
        if saved.genesis != series.genesis || (job.claim, job.close, job.slot) != (claim, close, slot)
            || !super::super::contains_signed_group(&block.transactions, &group)
            || Moe2AwardReference::from_transactions(block.transactions.iter()).ok() != Some(job)
        {
            return Err(error("selected claim differs from the relative miner Original"));
        }
        Ok(())
    }
}

impl Relative {
    fn ready(&self) -> Result<bool, CliError> {
        if directory_id(&self.root)? != self.root_id { return Err(error("miner outbox replaced")); }
        let goal = matches_record(&self.root.join(".follow-on-series.json"), &self.binding, 16 << 10)?;
        let series = matches_record(&self.root.join("miner-series-authority.json"), &self.authority, 1 << 20)?;
        Ok(goal && series)
    }

    fn predecessor(&self, state: &PalwChainStateV2) -> Result<Option<Assignment>, CliError> {
        if !self.ready()? { return Ok(None); }
        resolve_chain(&self.root, self.genesis, &self.chain, |selector, registration, pin| {
            // An observing node may be behind the miner on the same chain.
            Ok(award_receipts::retained_assignment(state, self.genesis, selector, registration, Some(pin))?.1)
        })
    }
}

fn resolve_chain(
    root: &Path, genesis: Hash64, chain: &[SeriesAssignment],
    mut selected: impl FnMut(Assignment, &Path, &super::AssignmentPin) -> Result<bool, CliError>,
) -> Result<Option<Assignment>, CliError> {
    let mut predecessor = None;
    let mut assignments = std::collections::HashSet::new();
    for link in chain {
        let directory = root.join(link.directory_name());
        if !directory.try_exists().map_err(error)? { return Ok(None); }
        directory_id(&directory)?;
        let Some(pin) = JobGuard::recorded_assignment(&directory, genesis)? else { return Ok(None) };
        let selector = match *link {
            SeriesAssignment::Selected(selector) => selector,
            SeriesAssignment::Prior { .. } => predecessor.ok_or_else(|| error("missing earlier assignment"))?,
        };
        if matches!(selector, Assignment::Exact(id) if id != pin.assignment) {
            return Err(error("relative predecessor pin belongs to a different job"));
        }
        if !assignments.insert(pin.assignment) {
            return Err(error("relative predecessor chain repeats a retained assignment"));
        }
        if !selected(selector, &directory.join("registration.json"), &pin)? { return Ok(None); }
        predecessor = Some(Assignment::Successor { successor_of: pin.authority });
    }
    Ok(predecessor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_follower_waits_for_the_target_job_pin_without_writing_it() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap().join("next");
        let h = Hash64::from_u64_word;
        assert!(target_pin(&dir, h(1)).unwrap().is_none());
        assert!(!dir.exists());
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let path = dir.join(".follow-on-assignment.json");
        assert!(target_pin(&dir, h(1)).unwrap().is_none());
        assert!(!path.exists());
        let bytes = json!({"genesis":h(1),"assignment":h(2),"authority":h(3)}).to_string();
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(target_pin(&dir, h(1)).unwrap().unwrap().assignment, h(2));
        assert!(target_pin(&dir, h(4)).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), bytes);
    }

    #[test]
    fn empty_outbox_waits_for_each_predecessor_and_uses_its_selected_authority() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let h = Hash64::from_u64_word;
        let chain = [SeriesAssignment::Selected(Assignment::Exact(h(2))), SeriesAssignment::Prior { successor_of_job: 0 }];
        let write = |link: SeriesAssignment, assignment: Hash64, authority: Hash64| {
            let dir = root.join(link.directory_name());
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
            std::fs::write(dir.join(".follow-on-assignment.json"),
                json!({"genesis":h(1),"assignment":assignment,"authority":authority}).to_string()).unwrap();
        };
        let resolve = || resolve_chain(&root, h(1), &chain, |selector, _, pin| {
            let (id, authority) = match selector {
                Assignment::Exact(_) => (h(2), h(3)),
                Assignment::Successor { successor_of } if successor_of == h(3) => (h(4), h(5)),
                _ => return Err(error("unexpected predecessor")),
            };
            super::super::check_assignment_pin(pin, id, Some(authority))?;
            Ok(true)
        });
        assert_eq!(resolve().ok(), Some(None));
        write(chain[0], h(2), h(3));
        assert_eq!(resolve().ok(), Some(None));
        write(chain[1], h(4), h(5));
        assert_eq!(resolve().ok(), Some(Some(Assignment::Successor { successor_of: h(5) })));
        assert_eq!(resolve_chain(&root, h(1), &chain, |_, _, _| Ok(false)).ok(), Some(None));
        // Replaying an older Job's pin under another directory must not
        // release waiting followers, even before a node is connected.
        write(chain[1], h(2), h(3));
        assert!(resolve_chain(&root, h(1), &chain, |_, _, _| Ok(true)).is_err());
        write(chain[1], h(4), h(5));
        write(chain[0], h(2), h(9));
        assert!(resolve().is_err());
        write(chain[0], h(4), h(5));
        assert!(resolve().is_err());
    }

    #[test]
    fn relative_follower_requires_canonical_prior_and_all_series_options() {
        assert_eq!(parse_selector("successor-of-job:0").ok(), Some(SeriesAssignment::Prior { successor_of_job: 0 }));
        for bad in ["", "+1", "-1", "00", "63", "2.0", "false"] {
            assert!(parse_selector(&format!("successor-of-job:{bad}")).is_err());
        }
        assert!(Selector::load("successor-of-job:0", None, None, None, false).is_err());
        let predecessor = Hash64::from_u64_word(9);
        for raw in [predecessor.to_string(), format!("successor-of:{predecessor}")] {
            let selector = Selector::load(&raw, None, None, None, false).unwrap();
            let mut report = json!({});
            selector.describe(&mut report);
            assert_eq!(report, json!({"assignment":raw.parse::<Assignment>().unwrap()}));
            assert!(Selector::load(&raw, None, Some("a".repeat(64)), None, false).is_err());
        }
    }

    #[test]
    fn relative_follower_waits_without_creating_or_repairing_miner_records() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let record = root.join("miner-series-authority.json");
        let expected = json!({"version":1,"manifest":Hash64::from_u64_word(7)});
        assert_eq!(matches_record(&record, &expected, 4096).ok(), Some(false));
        assert!(!record.exists());
        std::fs::write(&record, serde_json::to_vec(&expected).unwrap()).unwrap();
        assert_eq!(matches_record(&record, &expected, 4096).ok(), Some(true));
        assert!(matches_record(&record, &json!({"version":1}), 4096).is_err());
        assert!(matches_record(&record, &expected, 1).is_err());
        let alias = root.join("other-authority");
        std::os::unix::fs::symlink(&record, &alias).unwrap();
        assert!(matches_record(&alias, &expected, 4096).is_err());
    }

    #[test]
    fn relative_follower_rejects_redirected_outboxes_and_wrong_manifest_hash() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let outbox = root.join("outbox");
        std::fs::create_dir(&outbox).unwrap();
        std::fs::set_permissions(&outbox, <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o700)).unwrap();
        let original = directory_id(&outbox).unwrap();
        let alias = root.join("other");
        std::os::unix::fs::symlink(&outbox, &alias).unwrap();
        assert!(directory_id(&alias).is_err());
        let manifest = root.join("series.json");
        std::fs::write(&manifest, b"{}").unwrap();
        let rejected = Selector::load("successor-of-job:0", Some(manifest), Some("0".repeat(64)), Some(outbox.clone()), false);
        assert!(matches!(rejected, Err(e) if e.msg.contains("manifest digest")));
        std::fs::rename(&outbox, root.join("prior")).unwrap();
        std::fs::create_dir(&outbox).unwrap();
        std::fs::set_permissions(&outbox, <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o700)).unwrap();
        assert_ne!(directory_id(&outbox).unwrap(), original);
    }
}
