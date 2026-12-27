//! Explicit public KEY02/KEY06 Bond owner. Only public requests, responses
//! and the KEY06 schedule locator cross the exchange boundary.
use super::super::funding::CandidateGuard;
use super::*;
use std::{
    fs::{File, OpenOptions},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
};

fn directory(path: &Path) -> io::Result<File> {
    OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)
}

fn identity(dir: &File) -> io::Result<(u64, u64)> {
    let meta = dir.metadata()?;
    Ok((meta.dev(), meta.ino()))
}

struct Custody<'a> {
    root: &'a Path,
    exchange: PathBuf,
    lock: File,
    channel: File,
    id: Hash64,
    policy: Vec<u8>,
}

impl<'a> Custody<'a> {
    fn open(root: &'a Path) -> io::Result<Self> {
        let lock = directory(root)?;
        // Serialize even journal restoration. A waiter with a stale empty
        // intent list must never reserve a second slot after another process.
        misaka_palw_remote::monetary_material::try_exclusive_lease(&lock)?;
        let exchange = root.join("exchange");
        let channel = directory(&exchange)?;
        let policy =
            bounded_packet(&root.join(DUTY_KEY_POLICY_FILE), 65536)?.ok_or_else(|| invalid("missing owner duty authority"))?;
        let signed: SignedDutyKeyPolicyV1 = serde_json::from_slice(&policy)?;
        if !signed.terms.public_binding() {
            return Err(invalid("separate owner requires a public KEY02 or KEY06 mandate"));
        }
        let id = signed.terms.id()?;
        let me = Self { root, exchange, lock, channel, id, policy };
        me.check()?;
        Ok(me)
    }

    fn check(&self) -> io::Result<()> {
        if identity(&self.lock)? == identity(&self.channel)?
            || identity(&directory(self.root)?)? != identity(&self.lock)?
            || identity(&directory(&self.exchange)?)? != identity(&self.channel)?
            || bounded_packet(&self.root.join("owner-mode"), 64)?.as_deref() != Some(self.id.as_byte_slice())
            || bounded_packet(&self.exchange.join("policy-id"), 64)?.as_deref() != Some(self.id.as_byte_slice())
            || bounded_packet(&self.root.join(DUTY_KEY_POLICY_FILE), 65536)?.as_deref() != Some(self.policy.as_slice())
            || bounded_packet(&self.root.join("worker-mode"), 64)?.is_some()
            || bounded_packet(&self.root.join(format!("resident-duty-key-{}.worker-split", self.id)), 64)?.is_some()
        {
            return Err(invalid("separate owner custody, role or policy pin changed"));
        }
        Ok(())
    }

    fn request(&self, action: Hash64) -> io::Result<Option<Vec<u8>>> {
        bounded_packet(&self.exchange.join(format!("{action}.request")), local_keys::SCHEDULE_ROLE_KEY_PROOF_BYTES)
    }

    fn check_locator(&self, intent: &Intent) -> io::Result<()> {
        if !intent.proposal.is_empty()
            && bounded_packet(&self.exchange.join(Intent::schedule_locator(intent.parent_authority)), 2048)?
                != Some(borsh::to_vec(intent)?)
        {
            return Err(invalid("SigningStateUncertain: owner schedule changed in exchange"));
        }
        Ok(())
    }

    fn check_exchange(&self, action: Hash64, request: &[u8], original: Option<&[u8]>) -> io::Result<()> {
        self.check()?;
        let published = bounded_packet(&self.exchange.join(format!("{action}.packet")), common_keys::SCHEDULE_PAYLOAD_LEN)?;
        if self.request(action)?.as_deref() != Some(request) || published.as_deref().is_some_and(|p| Some(p) != original) {
            return Err(invalid("SigningStateUncertain: owner exchange differs from the original request or packet"));
        }
        Ok(())
    }
}

// Authenticate the four signatures and policy identities BEFORE reserving
// an intent or letting authorize_checked_public pin an owner-side body.
fn authenticate(request: &[u8], intent: &Intent, worker: &Worker) -> io::Result<CommonDutyKeyBinding> {
    let parsed = intent.public_request(request)?;
    let binding = CommonDutyKeyBinding::verify_possessions_for(parsed.body, parsed.possession, parsed.channels, parsed.consent)
        .map_err(invalid)?;
    if binding.assignment != intent.assignment
        || binding.seat != intent.seat
        || !worker.matches_operational_keys(&binding.signing_key, &binding.channels)
    {
        return Err(invalid("owner request differs from the authorized operational keys or duty"));
    }
    Ok(binding)
}

fn original(worker: &Worker, intent: &Intent, request: &[u8]) -> io::Result<Option<Vec<u8>>> {
    let Some(index) = worker.intents.iter().position(|old| old == intent) else {
        worker.check_unsigned_public(intent)?;
        return Ok(None);
    };
    if bounded_packet(&worker.root.join(worker.name(index, "intent")), 2048)? != Some(borsh::to_vec(intent)?) {
        return Err(invalid("SigningStateUncertain: missing original owner intent"));
    }
    let Some(packet) = bounded_packet(&worker.root.join(worker.name(index, "packet")), intent.wire_format().1)? else {
        if let Some(pending) = worker.pending_owner(index, intent, OwnerMode::Separate)? {
            if pending != request { return Err(invalid("separate owner request changed before signing")); }
        } else {
            // A legacy message or a consumed request can never be retried.
            worker.check_unsigned_public(intent)?;
        }
        return Ok(None);
    };
    let body = worker.root.join(format!("common-role-keys-{}-{}", intent.assignment, intent.seat));
    let parsed = intent.public_request(request)?;
    parsed.check_journal(&body)?;
    if worker.public_request_record(index)?.as_deref() != Some(request) || !parsed.matches(&packet) {
        return Err(invalid("SigningStateUncertain: missing or conflicting original owner records"));
    }
    Ok(Some(packet))
}

/// Never opens operational keys, constructs a payment or submits a transaction.
pub(crate) fn serve_owner(
    root: &Path,
    native: &dyn ConsensusApi,
    params: &Params,
    tip: Hash64,
    import: u64,
    admission: bool,
) -> io::Result<()> {
    let custody = Custody::open(root)?;
    let mut worker = Worker::open(root, params)?.ok_or_else(|| invalid("missing owner duty policy"))?;
    if worker.id() != custody.id || !worker.terms.public_binding() || worker.activation.is_some() {
        return Err(invalid("separate owner requires the pinned ordinary duty authority"));
    }
    let tag = if worker.terms.version == 6 { common_keys::SCHEDULE_TAG } else { common_keys::TAG };
    let clock = CandidateGuard::for_packet(tag, native.palw_producer_read_generation_v1())?;
    let Some(intent) = worker.selected_intent(native, tip, import, admission, Some(&custody.exchange))? else {
        if admission && let Some(plan)=worker.enrollment(native,tip,import)? {
            plan.serve(&worker,native,&custody.exchange,||custody.check())?;
        }
        return Ok(());
    };
    let action = intent.action()?;
    let Some(request) = custody.request(action)? else {
        return Ok(());
    };
    let binding = authenticate(&request, &intent, &worker)?;
    let saved = original(&worker, &intent, &request)?;
    let candidate = native.palw_tb1_candidate_clock(tip)?.1;
    let proposal: Option<DefaultScheduleProposal> =
        if intent.proposal.is_empty() { None } else { Some(borsh::from_slice(&intent.proposal)?) };
    let current = |worker: &Worker, state: &PalwChainStateV2, source: &PalwChainStateV2| -> io::Result<()> {
        if state.last_point().is_none_or(|pt| pt.block != tip) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        custody.check_exchange(action, &request, saved.as_deref())?;
        custody.check_locator(&intent)?;
        worker.check_live(native, state, &intent, proposal.as_ref(), source, Some(candidate))?;
        handover_votes::current(native, tip, import)?;
        worker.check_signing_window(native.get_virtual_daa_score(), admission, saved.is_some())?;
        clock.check(native)
    };
    let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
        params.net.to_string().as_bytes(),
        Some(params.genesis.hash),
    );
    let mut result = None;
    let mut sign_at = |state: &PalwChainStateV2, source: &PalwChainStateV2| {
        if result.is_some() {
            return Err(invalid("duplicate owner signing source"));
        }
        current(&worker, state, source)?;
        let daa = state.last_point().ok_or(io::ErrorKind::WouldBlock)?.daa_score;
        binding.check_selection(state, network, daa).map_err(invalid)?;
        let packet = if let Some(packet) = &saved {
            let checked = CommonDutyKeyBinding::verify_at_with_source(params, packet, state, network, daa,
                proposal.as_ref().map(|_| source)).map_err(invalid)?;
            if checked.binding() != &binding {
                return Err(invalid("owner binding differs from the original request"));
            }
            packet.clone()
        } else {
            let index = worker.reserve_intent(&intent, native.get_virtual_daa_score())?;
            match worker.pending_owner(index, &intent, OwnerMode::Separate)? {
                Some(pending) if pending != request => return Err(invalid("separate owner preparation changed")),
                Some(_) => (),
                None => {
                    worker.check_unsigned_public(&intent)?;
                    if owner_pending::SUPPORTED {
                        worker.stage_owner(index, &intent, OwnerMode::Separate, &request)?;
                    }
                }
            }
            let owner = root.join("resident-duty-owner-87.seed");
            let packet = local_keys::authorize_checked_public(
                params,
                state,
                intent.assignment,
                intent.seat,
                &owner,
                root,
                &request,
                proposal.as_ref().map(|p| (intent.terms, p, source)),
                |checked| {
                    if checked != &binding {
                        return Err(invalid("changed owner request"));
                    }
                    if owner_pending::SUPPORTED {
                        current(&worker, state, source)?;
                        worker.begin_owner(index, &intent, OwnerMode::Separate, &request)?;
                    } else {
                        retain_once(root, &worker.name(index, "request"), &request)?;
                    }
                    current(&worker, state, source)?;
                    worker.check_started_owner(index, &intent, OwnerMode::Separate, checked, &request)?;
                    clock.check(native)
                },
            )
            .map_err(invalid)?;
            // Preserve the signed original before the selected read can
            // report a tip change, and before any exchange write.
            retain_once(root, &worker.name(index, "packet"), &packet)?;
            packet
        };
        result = Some(packet);
        Ok(())
    };
    if let Some(bound) = &proposal {
        native.palw_tb1_read_schedule_state(tip, bound.source_parent, &mut |source| {
            native.palw_tb1_read_schedule_state(tip, tip, &mut |state| sign_at(state, source))
        })?;
    } else {
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| sign_at(state, state))?;
    }
    let packet = result.ok_or(io::ErrorKind::WouldBlock)?;
    if !native.palw_tb1_check_duty_key_packet(tip, intent.assignment, intent.seat, &packet)? {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    if original(&worker, &intent, &request)?.as_deref() != Some(packet.as_slice()) {
        return Err(invalid("SigningStateUncertain: lost the signed owner original before delivery"));
    }
    custody.check_locator(&intent)?;
    custody.check_exchange(action, &request, Some(&packet))?;
    handover_votes::current(native, tip, import)?;
    worker.check_signing_window(native.get_virtual_daa_score(), admission, saved.is_some())?;
    clock.check(native)?;
    retain_duty_record(&custody.exchange, &format!("{action}.packet"), &packet)
}

#[cfg(test)]
mod tests {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    mod pending;
    use super::*;
    use kaspa_consensus_core::{palw_state_v2::PalwBondKeyV2, tx::TransactionOutpoint};
    use libcrux_ml_dsa::ml_dsa_87;
    use misaka_palw_remote::tb1_exposure::resident_authority::duty_keys::{DUTY_KEY_OWNER_DOMAIN, DUTY_KEY_WORKER_DOMAIN};
    use std::{fs, os::unix::fs::symlink};

    fn h(i: u64) -> Hash64 {
        Hash64::from_u64_word(i)
    }

    fn fixture(root: &Path) -> (Params, Intent, Vec<u8>, Vec<u8>) {
        let overrides = serde_json::from_slice(include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../misaka/apps/dnsseeder/tests/t12-24618.json"
        )))
        .unwrap();
        let params = kaspa_consensus_core::config::params::palw_t12_shipped_params().override_params(overrides).unwrap();
        let owner = ml_dsa_87::generate_key_pair([31; 32]);
        let worker = ml_dsa_87::generate_key_pair([32; 32]);
        let channels = [33, 34, 35].map(|s| ml_dsa_87::generate_key_pair([s; 32]));
        let width = common_keys::SCHEDULE_PAYLOAD_LEN as u64;
        let terms = DutyKeyPolicyTermsV1 {
            version: 3,
            genesis: params.genesis.hash,
            consensus_params: params.consensus_params_id(),
            consensus_schedule: params.consensus_schedule_id(),
            profile: kaspa_consensus_core::palw_tb1::stage_capacity::TESTNET12_INITIAL_POLICY.id(),
            initial_assignment: h(1),
            initial_authority: h(2),
            owner: kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(owner.verification_key.as_slice()),
            worker: kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(worker.verification_key.as_slice()),
            channels: channels.each_ref().map(|k| common_keys::channel_commitment(k.verification_key.as_ref())),
            maximum_successor_generations: 2,
            maximum_bindings: 2,
            maximum_signed_bytes: 2 * width,
            maximum_retained_bytes: 4 * width,
            not_before_daa: 32_101,
            expires_daa: 33_000,
            drain_until_daa: 33_100,
            maximum_role_exposure_sompi: 100,
            maximum_service_until_daa: 34_000,
            maximum_evidence_until_daa: 35_000,
        };
        let message = borsh::to_vec(&terms).unwrap();
        let policy = SignedDutyKeyPolicyV1 {
            terms,
            owner_key_hex: faster_hex::hex_string(owner.verification_key.as_slice()),
            worker_key_hex: faster_hex::hex_string(worker.verification_key.as_slice()),
            owner_signature_hex: faster_hex::hex_string(
                ml_dsa_87::sign(&owner.signing_key, &message, DUTY_KEY_OWNER_DOMAIN, [0; 32]).unwrap().as_slice(),
            ),
            worker_signature_hex: faster_hex::hex_string(
                ml_dsa_87::sign(&worker.signing_key, &message, DUTY_KEY_WORKER_DOMAIN, [0; 32]).unwrap().as_slice(),
            ),
        };
        let id = policy.terms.id().unwrap();
        fs::create_dir(root.join("exchange")).unwrap();
        retain_once(root, DUTY_KEY_POLICY_FILE, &serde_json::to_vec(&policy).unwrap()).unwrap();
        retain_once(root, "owner-mode", id.as_byte_slice()).unwrap();
        retain_once(root, "exchange/policy-id", id.as_byte_slice()).unwrap();
        let intent = Intent {
            parent_assignment: h(1),
            parent_authority: h(2),
            generation: 1,
            assignment: h(3),
            seat: 2,
            terms: Hash64::default(),
            proposal: Vec::new(),
        };
        let binding = CommonDutyKeyBinding {
            network: h(4),
            assignment: intent.assignment,
            seat: intent.seat,
            operator: h(5),
            bond: PalwBondKeyV2(TransactionOutpoint::new(h(6), 0)),
            signing_key: *worker.verification_key.as_ref(),
            channels: policy.terms.channels,
        };
        let body = borsh::to_vec(&binding).unwrap();
        let proof = ml_dsa_87::sign(&worker.signing_key, &body, common_keys::POSSESSION_DOMAIN, [0; 32]).unwrap();
        let authorization = ml_dsa_87::sign(&owner.signing_key, &body, common_keys::OWNER_DOMAIN, [0; 32]).unwrap();
        let mut request = [b"TB1KPF01".as_slice(), &body, proof.as_slice()].concat();
        let mut packet = [common_keys::TAG.as_slice(), &body, proof.as_slice(), authorization.as_slice()].concat();
        for (channel, domain) in channels.iter().zip(common_keys::CHANNEL_DOMAINS) {
            let signature = ml_dsa_87::sign(&channel.signing_key, &body, domain, [0; 32]).unwrap();
            for wire in [&mut request, &mut packet] {
                wire.extend_from_slice(channel.verification_key.as_slice());
                wire.extend_from_slice(signature.as_slice());
            }
        }
        (params, intent, request, packet)
    }

    #[test]
    fn repeated_owner_records_do_not_rewrite_or_replace_existing_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let path = root.join("reply.packet");
        retain_duty_record(root, "reply.packet", b"original").unwrap();
        let handle = directory(root).unwrap();
        handle.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000)).unwrap();
        let modified = handle.metadata().unwrap().modified().unwrap();
        retain_duty_record(root, "reply.packet", b"original").unwrap();
        assert_eq!(handle.metadata().unwrap().modified().unwrap(), modified);
        assert!(retain_duty_record(root, "reply.packet", b"conflict").is_err());
        assert!(retain_duty_record(root, "reply.packet", b"short").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"original");
        symlink(&path, root.join("alias")).unwrap();
        assert!(retain_duty_record(root, "alias", b"original").is_err());
    }

    #[test]
    fn owner_requires_verified_authority_and_candidate_before_any_intent() {
        struct NoClock;
        impl ConsensusApi for NoClock {
            fn palw_producer_read_generation_v1(&self) -> Option<u64> {
                None
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (params, intent, request, _) = fixture(root);
        retain_once(&root.join("exchange"), &format!("{}.request", intent.action().unwrap()), &request).unwrap();
        let run = || serve_owner(root, &NoClock, &params, h(10), 0, true);
        assert_eq!(run().unwrap_err().kind(), io::ErrorKind::Unsupported);
        let worker = Worker::open(root, &params).unwrap().unwrap();
        assert!(worker.intents.is_empty());
        let policy_file = root.join(DUTY_KEY_POLICY_FILE);
        let mut signed: SignedDutyKeyPolicyV1 = serde_json::from_slice(&fs::read(&policy_file).unwrap()).unwrap();
        std::mem::swap(&mut signed.owner_signature_hex, &mut signed.worker_signature_hex);
        fs::write(policy_file, serde_json::to_vec(&signed).unwrap()).unwrap();
        assert_ne!(run().unwrap_err().kind(), io::ErrorKind::Unsupported);
        assert!(!root.join(worker.name(0, "intent")).exists());
        assert!(!root.join("exchange").join(format!("{}.packet", intent.action().unwrap())).exists());
    }

    #[test]
    fn owner_requires_exclusive_separate_directories_and_both_pins() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (_, intent, request, packet) = fixture(root);
        let custody = Custody::open(root).unwrap();
        assert_eq!(Custody::open(root).err().unwrap().kind(), io::ErrorKind::WouldBlock);
        let action = intent.action().unwrap();
        assert!(custody.request(action).unwrap().is_none());
        retain_once(&custody.exchange, &format!("{action}.request"), &request).unwrap();
        custody.check_exchange(action, &request, None).unwrap();
        retain_once(&custody.exchange, &format!("{action}.packet"), &packet).unwrap();
        assert!(custody.check_exchange(action, &request, None).is_err());
        custody.check_exchange(action, &request, Some(&packet)).unwrap();
        for path in [root.join("worker-mode"), root.join(format!("resident-duty-key-{}.worker-split", custody.id))] {
            fs::write(&path, []).unwrap();
            assert!(custody.check().is_err());
            fs::remove_file(path).unwrap();
        }
        for pin in [root.join("owner-mode"), root.join("exchange/policy-id")] {
            fs::write(&pin, h(100).as_byte_slice()).unwrap();
            assert!(custody.check().is_err());
            fs::remove_file(&pin).unwrap();
            assert!(custody.check().is_err());
            fs::write(pin, custody.id.as_byte_slice()).unwrap();
        }
        fs::rename(root.join("exchange"), root.join("moved")).unwrap();
        symlink(root.join("moved"), root.join("exchange")).unwrap();
        assert!(custody.check().is_err());
        drop(custody);
        assert!(Custody::open(root).is_err());
        let alias = root.join("alias");
        symlink(root, &alias).unwrap();
        assert!(directory(&alias).is_err());
    }

    #[test]
    fn owner_checks_every_possession_and_reuses_only_its_local_original() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (params, intent, request, packet) = fixture(root);
        let open = || Worker::open(root, &params).unwrap().unwrap();
        let mut worker = open();
        let binding = authenticate(&request, &intent, &worker).unwrap();
        let pos = 8 + common_keys::BODY_LEN;
        let channel = pos + 4627;
        for offset in [7, pos, channel, channel + common_keys::CHANNEL_ROW, channel + 2 * common_keys::CHANNEL_ROW] {
            let mut damaged = request.clone();
            damaged[offset] ^= 1;
            assert!(authenticate(&damaged, &intent, &worker).is_err());
        }
        assert!(authenticate(&request, &Intent { seat: 0, ..intent.clone() }, &worker).is_err());
        assert!(worker.intents.is_empty());
        let index = worker.reserve_intent(&intent, 32_101).unwrap();
        assert!(original(&open(), &intent, &request).unwrap().is_none());
        let body = format!("common-role-keys-{}-{}", intent.assignment, intent.seat);
        retain_once(root, &body, &borsh::to_vec(&binding).unwrap()).unwrap();
        assert!(original(&open(), &intent, &request).is_err());
        retain_once(root, &worker.name(index, "request"), &request).unwrap();
        worker.check_owner_request(index, &intent, &binding, &request).unwrap();
        assert!(original(&open(), &intent, &request).is_err());
        let name = worker.name(index, "packet");
        retain_once(root, &name, &packet).unwrap();
        let restored = open();
        assert_eq!(original(&restored, &intent, &request).unwrap(), Some(packet.clone()));
        assert!(restored.check_owner_request(index, &intent, &binding, &request).is_err());
        assert!(restored.check_signing_window(33_000, true, false).is_err());
        restored.check_signing_window(33_000, false, true).unwrap();
        assert!(restored.check_signing_window(33_100, false, true).is_err());
        assert!(!root.join("resident-duty-owner-87.seed").exists());
        assert!(!root.join("common-87-keys").exists());
        let output = root.join("exchange").join(format!("{}.packet", intent.action().unwrap()));
        fs::write(&output, &packet).unwrap();
        fs::remove_file(root.join(name)).unwrap();
        assert!(original(&open(), &intent, &request).is_err(), "exchange cannot replace lost custody");
    }

    #[test]
    fn split_worker_only_resumes_a_private_request_with_its_own_action_and_policy() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (params, intent, request, packet) = fixture(root);
        fs::rename(root.join("owner-mode"), root.join("worker-mode")).unwrap();
        let reopen = || Worker::open(root, &params).unwrap().unwrap();
        let mut worker = reopen();
        let keys = root.join("common-87-keys");
        fs::create_dir(&keys).unwrap();
        for (i, name) in [
            "common-signing-87.seed",
            "common-channel-EXEC-87.seed",
            "common-channel-PANEL-87.seed",
            "common-channel-ROLE-87.seed",
            "storage.key",
        ]
        .iter()
        .enumerate()
        {
            retain_once(&keys, name, &[32 + i as u8; 32]).unwrap();
        }
        assert!(worker.check_staged_custody().is_ok());
        assert_eq!(worker.signing_record(&intent, 32_101, true).unwrap(), (0, None));
        assert!(worker.arm_split(0, &intent).unwrap());
        let body = format!("common-role-keys-{}-{}", intent.assignment, intent.seat);
        retain_once(root, &body, &request[8..8 + common_keys::BODY_LEN]).unwrap();
        assert!(reopen().signing_record(&intent, 32_102, true).is_err());
        retain_once(root, &worker.name(0, "request"), &request).unwrap();
        let action = intent.action().unwrap();
        let out = root.join("exchange").join(format!("{action}.request"));
        let received = root.join("exchange").join(format!("{action}.packet"));
        assert!(reopen().signing_record(&intent, 32_102, false).is_err());
        assert!(!out.exists());
        assert_eq!(reopen().signing_record(&intent, 32_102, true).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(fs::read(&out).unwrap(), request);
        fs::write(&received, intent.quote_packet()).unwrap();
        assert_eq!(reopen().signing_record(&intent, 32_102, true).unwrap_err().kind(), io::ErrorKind::InvalidData);
        fs::write(&received, &packet).unwrap();
        assert!(reopen().signing_record(&intent, 33_000, true).is_err());
        assert_eq!(reopen().signing_record(&intent, 32_102, true).unwrap(), (0, Some(packet)));
        assert!(!root.join(worker.name(0, "packet")).exists(), "no local receipt before native validation");
        fs::remove_file(&out).unwrap();
        fs::remove_file(root.join("worker-mode")).unwrap();
        assert!(reopen().signing_record(&intent, 32_102, true).is_err());
        assert!(!out.exists());
    }

    #[test]
    fn split_worker_cannot_convert_an_uncertain_local_attempt_or_accept_a_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (params, intent, request, _) = fixture(root);
        let mut worker = Worker::open(root, &params).unwrap().unwrap();
        worker.reserve_intent(&intent, 32_101).unwrap();
        retain_once(root, &worker.name(0, "request"), &request).unwrap();
        fs::rename(root.join("owner-mode"), root.join("worker-mode")).unwrap();
        assert!(worker.arm_split(0, &intent).is_err());
        assert!(worker.split_reply(0, &intent, true).is_err());
        assert_eq!(fs::read_dir(root.join("exchange")).unwrap().count(), 1);
        retain_once(root, "resident-duty-owner-87.seed", &[31; 32]).unwrap();
        assert!(worker.split_worker().is_err());
        fs::remove_file(root.join("resident-duty-owner-87.seed")).unwrap();
        fs::rename(root.join("exchange"), root.join("elsewhere")).unwrap();
        symlink(root.join("elsewhere"), root.join("exchange")).unwrap();
        assert!(worker.split_worker().is_err());
    }
}
