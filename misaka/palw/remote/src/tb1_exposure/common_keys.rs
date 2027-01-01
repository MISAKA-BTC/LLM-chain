//! Bind custody keys to one already-assigned duty using its existing bond owner.
pub mod intent;
use super::successor_dealer::common::retain_once;
use std::{fs::OpenOptions, io::{self, Read}, os::unix::fs::{MetadataExt, OpenOptionsExt}};
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    palw_tb1::common_rebootstrap::calendar::OwnerView,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::common_keys::{BODY_LEN, CHANNEL_DOMAINS, CHANNEL_ROW, BindingConsent, CommonDutyKeyBinding, channel_commitment},
};
use kaspa_consensus_core::palw_tb1::split_contract::default_schedule::{DefaultScheduleProposal, PROPOSAL_BYTES};
use libcrux_ml_dsa::ml_dsa_87;
use std::{error::Error, path::Path};

fn private_key_file(path: &Path) -> io::Result<std::fs::File> {
    let file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.mode() & 0o077 != 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "expected a private regular key file"));
    }
    Ok(file)
}

pub fn read_key(path: &Path) -> io::Result<[u8; 32]> {
    let mut file = private_key_file(path)?;
    if file.metadata()?.len() != 32 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "expected a 32-byte TB1 custody key"));
    }
    let mut bytes = [0; 32];
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// Bond owners and fee payers may use the hex file written by the operator CLI.
pub fn read_operator_seed(path: &Path) -> io::Result<[u8; 32]> {
    let mut input = Vec::new();
    private_key_file(path)?.take(67).read_to_end(&mut input)?;
    if let Ok(raw) = <[u8; 32]>::try_from(input.as_slice()) {
        return Ok(raw);
    }
    let line = input.strip_suffix(b"\r\n").or_else(|| input.strip_suffix(b"\n")).unwrap_or(&input);
    let mut seed = [0; 32];
    if line.len() != 64 || faster_hex::hex_decode(line, &mut seed).is_err() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "expected a raw or hexadecimal 32-byte operator seed"));
    }
    Ok(seed)
}

pub fn sign_common_role_keys(
    params: &Params,
    state: &PalwChainStateV2,
    assignment: Hash64,
    seat: u8,
    owner_seed: &Path,
    custody: &Path,
) -> Result<Vec<u8>, Box<dyn Error>> {
    sign_common_role_keys_for(params, state, assignment, seat, owner_seed, custody, None)
}

pub fn sign_common_role_keys_for(params: &Params, state: &PalwChainStateV2, assignment: Hash64, seat: u8,
    owner_seed: &Path, custody: &Path, terms: Option<Hash64>) -> Result<Vec<u8>, Box<dyn Error>> {
    sign_common_role_keys_with_proposal(params, state, assignment, seat, owner_seed, custody, terms, None, None)
}

pub fn sign_common_role_keys_with_proposal(
    params: &Params, state: &PalwChainStateV2, assignment: Hash64, seat: u8,
    owner_seed: &Path, custody: &Path, terms: Option<Hash64>, proposal: Option<&DefaultScheduleProposal>, source: Option<&PalwChainStateV2>,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let owner = selected_owner(state, assignment, seat, owner_seed)?;
    let proofs = prepare_common_role_key_proofs_with_proposal(params, state, assignment, seat, custody, terms, proposal, source)?;
    // The same durable journal locked this seat to its original body and consent.
    authorize_proofs(params, OwnerView::Local(state), assignment, seat, &owner, None, &proofs, terms, proposal, source, |_| Ok(()))
}

// This envelope is exchanged between the duty host and its Bond owner off chain.
const PROOF_TAG: &[u8; 8] = b"TB1KPF01";
fn proof_tag(consent: BindingConsent) -> &'static [u8; 8] {
    match consent {
        BindingConsent::Original => PROOF_TAG,
        BindingConsent::Split(_) => b"TB1KPF03",
        BindingConsent::Event(_) => b"TB1KPF05",
        BindingConsent::Schedule(_) => b"TB1KPF06",
    }
}
pub const COMMON_ROLE_KEY_PROOF_BYTES: usize = 8 + BODY_LEN + 4627 + 3 * CHANNEL_ROW;
pub const SCHEDULE_ROLE_KEY_PROOF_BYTES: usize = COMMON_ROLE_KEY_PROOF_BYTES + PROPOSAL_BYTES;

/// Lock the role keyset to the selected duty and return its four proofs of possession.
pub fn prepare_common_role_key_proofs(
    params: &Params, state: &PalwChainStateV2, assignment: Hash64, seat: u8, custody: &Path,
) -> Result<Vec<u8>, Box<dyn Error>> {
    prepare_common_role_key_proofs_for(params, state, assignment, seat, custody, None)
}

pub fn prepare_common_role_key_proofs_for(params: &Params, state: &PalwChainStateV2, assignment: Hash64,
    seat: u8, custody: &Path, terms: Option<Hash64>) -> Result<Vec<u8>, Box<dyn Error>> {
    prepare_common_role_key_proofs_with_proposal(params, state, assignment, seat, custody, terms, None, None)
}

pub fn prepare_common_role_key_proofs_with_proposal(
    params: &Params, state: &PalwChainStateV2, assignment: Hash64,
    seat: u8, custody: &Path, terms: Option<Hash64>, proposal: Option<&DefaultScheduleProposal>, source: Option<&PalwChainStateV2>,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let daa = state.last_point().ok_or("missing selected state")?.daa_score;
    if !params.palw_tb1_common_roles_active_at(daa) {
        return Err("common ROLE duties are inactive".into());
    }
    let duty = state.tb1_common_service_duty(assignment)?.ok_or("missing selected duty")?;
    let &(operator, bond) = duty.seats.get(usize::from(seat)).ok_or("invalid duty seat")?;
    let registered = state.bond(&bond).ok_or("missing duty bond")?;
    if registered.operator_id != operator {
        return Err("operator differs from selected duty bond".into());
    }
    let signer = ml_dsa_87::generate_key_pair(read_key(&custody.join("common-87-keys/common-signing-87.seed"))?);
    let mut channel_keys = Vec::with_capacity(3);
    let mut channels = [Hash64::default(); 3];
    for (dest, purpose) in channels.iter_mut().zip(["EXEC", "PANEL", "ROLE"]) {
        let key = ml_dsa_87::generate_key_pair(read_key(&custody.join(format!("common-87-keys/common-channel-{purpose}-87.seed")))?);
        *dest = channel_commitment(key.verification_key.as_slice().try_into()?);
        channel_keys.push(key);
    }
    let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    let binding = CommonDutyKeyBinding {
        network,
        assignment,
        seat,
        operator,
        bond,
        channels,
        signing_key: signer.verification_key.as_slice().try_into()?,
    };
    binding.check_selection(state, network, daa)?;
    let body: [u8; BODY_LEN] = borsh::to_vec(&binding)?.try_into().map_err(|_| "invalid TB1 duty key length")?;
    let consent = BindingConsent::requested_with_proposal(params, state, assignment, daa, terms, proposal, source)?;
    let message = consent.message(&body);
    // Using the same assignment/seat journal prevents switching the offer after signing.
    retain_once(custody, &format!("common-role-keys-{assignment}-{seat}"), &message)?;
    let possession = kaspa_consensus_core::pq_accounts::trust_anchor::sign_leaf(&signer.signing_key, &message, consent.worker_domain(), [0; 32]).map_err(|_| "role key signing failed")?;
    let schedule = proposal.map(borsh::to_vec).transpose()?.unwrap_or_default();
    let mut proofs = [proof_tag(consent).as_slice(), body.as_slice(), schedule.as_slice(), possession.as_slice()].concat();
    for (key, context) in channel_keys.iter().zip(CHANNEL_DOMAINS) {
        let proof = kaspa_consensus_core::pq_accounts::trust_anchor::sign_leaf(&key.signing_key, &body, context, [0; 32]).map_err(|_| "TB1 channel signing failed")?;
        proofs.extend_from_slice(key.verification_key.as_slice());
        proofs.extend_from_slice(proof.as_slice());
    }
    Ok(proofs)
}

fn selected_owner(
    state: &PalwChainStateV2, assignment: Hash64, seat: u8, owner_seed: &Path,
) -> Result<ml_dsa_87::MLDSA87KeyPair, Box<dyn Error>> {
    let duty = state.tb1_common_service_duty(assignment)?.ok_or("missing selected duty")?;
    let &(operator, bond) = duty.seats.get(usize::from(seat)).ok_or("invalid duty seat")?;
    let registered = state.bond(&bond).ok_or("missing duty bond")?;
    let owner = ml_dsa_87::generate_key_pair(read_operator_seed(owner_seed)?);
    if registered.operator_id != operator || registered.pubkey.as_slice() != owner.verification_key.as_slice() {
        return Err("key differs from selected duty owner".into());
    }
    Ok(owner)
}

/// On the Bond owner's host, authenticate the proof packet, lock its body in
/// the owner's durable journal, then produce the ordinary TB1KEY02 payload.
pub fn authorize_common_role_key_proofs(
    params: &Params, state: &PalwChainStateV2, assignment: Hash64, seat: u8,
    owner_seed: &Path, owner_journal: &Path, proofs: &[u8],
) -> Result<Vec<u8>, Box<dyn Error>> {
    authorize_common_role_key_proofs_for(params, state, assignment, seat, owner_seed, owner_journal, proofs, None)
}

pub fn authorize_common_role_key_proofs_for(params: &Params, state: &PalwChainStateV2, assignment: Hash64,
    seat: u8, owner_seed: &Path, owner_journal: &Path, proofs: &[u8], terms: Option<Hash64>) -> Result<Vec<u8>, Box<dyn Error>> {
    authorize_common_role_key_proofs_with_proposal(params, state, assignment, seat, owner_seed, owner_journal, proofs, terms, None, None)
}

pub fn authorize_common_role_key_proofs_with_proposal(
    params: &Params, state: &PalwChainStateV2, assignment: Hash64, seat: u8,
    owner_seed: &Path, owner_journal: &Path, proofs: &[u8], terms: Option<Hash64>, proposal: Option<&DefaultScheduleProposal>, source: Option<&PalwChainStateV2>,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let owner = selected_owner(state, assignment, seat, owner_seed)?;
    authorize_proofs(params, OwnerView::Local(state), assignment, seat, &owner, Some(owner_journal), proofs, terms, proposal, source, |_| Ok(()))
}

/// Only the original KEY02 contract. The Holder rechecks its finite mandate
/// after the selected request and all four operational signatures are verified,
/// immediately before the Bond owner's signature.
pub fn authorize_checked_key02(
    params: &Params, state: &PalwChainStateV2, assignment: Hash64, seat: u8,
    owner_seed: &Path, owner_journal: &Path, proofs: &[u8],
    before_sign: impl FnOnce(&CommonDutyKeyBinding) -> io::Result<()>,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let owner = selected_owner(state, assignment, seat, owner_seed)?;
    authorize_proofs(params, OwnerView::Local(state), assignment, seat, &owner, Some(owner_journal), proofs, None, None, None, before_sign)
}

/// Keep the last-moment recheck on both public contracts. A schedule
/// requires all three inputs from the same reviewed obligation.
pub fn authorize_checked_public(
    params: &Params, state: &PalwChainStateV2, assignment: Hash64, seat: u8,
    owner_seed: &Path, owner_journal: &Path, proofs: &[u8],
    schedule: Option<(Hash64, &DefaultScheduleProposal, &PalwChainStateV2)>,
    before_sign: impl FnOnce(&CommonDutyKeyBinding) -> io::Result<()>,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let Some((terms, proposal, source)) = schedule else {
        return authorize_checked_key02(params, state, assignment, seat, owner_seed, owner_journal, proofs, before_sign);
    };
    let owner = selected_owner(state, assignment, seat, owner_seed)?;
    authorize_proofs(params, OwnerView::Local(state), assignment, seat, &owner, Some(owner_journal), proofs,
        Some(terms), Some(proposal), Some(source), before_sign)
}

/// Compare a retained TB1KPF01 request with a natively verified KEY02.
/// The only additional field after the worker signature is the owner's signature.
pub fn matches_key02_request(proofs: &[u8], packet: &[u8]) -> bool {
    use kaspa_consensus_core::palw_tb1::common_keys::{TAG, PAYLOAD_LEN};
    let Ok((body, possession, channels)) = open_key_proofs(proofs, BindingConsent::Original, None) else { return false; };
    if packet.len() != PAYLOAD_LEN { return false; }
    packet.strip_prefix(TAG.as_slice())
        .and_then(|p| p.strip_prefix(body.as_slice()))
        .and_then(|p| p.strip_prefix(possession.as_slice()))
        .and_then(|p| p.get(4627..)) == Some(channels)
}

/// Both local custody and detached possession proofs use the selected
/// child's clocks while the signing terms come from its committed parent.
pub fn sign_carried_role_keys(
    params: &Params, view: &kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    child: &kaspa_consensus_core::header::Header, assignment: Hash64, seat: u8,
    owner_seed: &Path, directory: &Path, detached: Option<&[u8]>, terms: Option<Hash64>,
    proposal: Option<&DefaultScheduleProposal>, source: Option<&PalwChainStateV2>,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let selected = OwnerView::Carried(view, child);
    selected.check(params, assignment, seat)?;
    let owner = selected_owner(&view.state, assignment, seat, owner_seed)?;
    let generated;
    let (proofs, journal) = match detached {
        Some(bytes) => (bytes, Some(directory)),
        None => {
            generated = prepare_common_role_key_proofs_with_proposal(
                params, &view.state, assignment, seat, directory, terms, proposal, source,
            )?;
            (generated.as_slice(), None)
        }
    };
    authorize_proofs(params, selected, assignment, seat, &owner, journal, proofs, terms, proposal, source, |_| Ok(()))
}

fn authorize_proofs(
    params: &Params, selected: OwnerView<'_>, assignment: Hash64, seat: u8,
    owner: &ml_dsa_87::MLDSA87KeyPair, owner_journal: Option<&Path>, proofs: &[u8], terms: Option<Hash64>,
    proposal: Option<&DefaultScheduleProposal>, source: Option<&PalwChainStateV2>,
    before_sign: impl FnOnce(&CommonDutyKeyBinding) -> io::Result<()>,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let state = selected.state();
    let daa = state.last_point().ok_or("missing selected state")?.daa_score;
    if !params.palw_tb1_common_roles_active_at(daa) {
        return Err("common ROLE duties are inactive".into());
    }
    let consent = BindingConsent::requested_with_proposal(params, state, assignment, daa, terms, proposal, source)?;
    let (body, possession, channels) = open_key_proofs(proofs, consent, proposal)?;
    let binding = CommonDutyKeyBinding::verify_possessions_for(body, possession, channels, consent)?;
    if binding.assignment != assignment || binding.seat != seat {
        return Err("TB1 duty proof differs from the requested assignment or seat".into());
    }
    let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    binding.check_selection(state, network, daa)?;
    selected.check(params, assignment, seat)?;
    let message = consent.message(body);
    if let Some(journal) = owner_journal {
        retain_once(journal, &format!("common-role-keys-{assignment}-{seat}"), &message)?;
    }
    before_sign(&binding)?;
    let authorization = kaspa_consensus_core::pq_accounts::trust_anchor::sign_leaf(&owner.signing_key, &message, consent.owner_domain(), [0; 32]).map_err(|_| "owner signing failed")?;
    let schedule = proposal.map(borsh::to_vec).transpose()?.unwrap_or_default();
    let wire = [consent.tag().as_slice(), body.as_slice(), schedule.as_slice(),
        possession.as_slice(), authorization.as_slice(), channels].concat();
    CommonDutyKeyBinding::verify_at_with_source(params, &wire, state, network, daa, source)?;
    Ok(wire)
}

/// Parse the exact transport envelope. Verify all possessions and the native
/// schedule separately before treating the request as authenticated.
pub fn open_key_proofs<'a>(
    proofs: &'a [u8], consent: BindingConsent, proposal: Option<&DefaultScheduleProposal>,
) -> Result<(&'a [u8; BODY_LEN], &'a [u8; 4627], &'a [u8]), Box<dyn Error>> {
    let schedule = proposal.map(borsh::to_vec).transpose()?.unwrap_or_default();
    if proofs.len() != COMMON_ROLE_KEY_PROOF_BYTES + schedule.len()
        || matches!(consent, BindingConsent::Schedule(_)) != proposal.is_some()
        || (proposal.is_some() && schedule.len() != PROPOSAL_BYTES)
    {
        return Err("invalid TB1 duty proof length or schedule mode".into());
    }
    let (body, rest) = proofs.strip_prefix(proof_tag(consent)).and_then(|p| p.split_first_chunk::<BODY_LEN>())
        .ok_or("invalid TB1 duty proof envelope")?;
    let (proposed, rest) = rest.split_at(schedule.len());
    if proposed != schedule {
        return Err("TB1 duty proof differs from the reviewed successor schedule".into());
    }
    let (possession, channels) = rest.split_first_chunk::<4627>().ok_or("missing TB1 operational possession")?;
    Ok((body, possession, channels))
}

const COMMON_KEY_FILES: [&str; 4] =
    ["common-signing-87.seed", "common-channel-EXEC-87.seed", "common-channel-PANEL-87.seed", "common-channel-ROLE-87.seed"];

/// Prepare one operator's independent ML-DSA-87 duty and channel keys. The CLI
/// returns only public routing material. Existing keysets are never regenerated.
pub fn prepare_common_role_keys(custody: &Path) -> Result<serde_json::Value, Box<dyn Error>> {
    use std::{
        fs,
        io::{Read, Write},
        os::unix::fs::{OpenOptionsExt, PermissionsExt},
    };
    let directory = custody.join("common-87-keys");
    match fs::symlink_metadata(&directory) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let staging = tempfile::Builder::new().prefix(".tb1-common-87-").tempdir_in(custody)?;
            fs::set_permissions(staging.path(), fs::Permissions::from_mode(0o700))?;
            let mut source = fs::File::open("/dev/urandom")?;
            for name in COMMON_KEY_FILES.into_iter().chain(["storage.key"]) {
                let mut seed = [0; 32];
                source.read_exact(&mut seed)?;
                let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(staging.path().join(name))?;
                file.write_all(&seed)?;
                file.sync_all()?;
            }
            fs::File::open(staging.path())?.sync_all()?;
            if let Err(e) = fs::rename(staging.path(), &directory) {
                if !matches!(e.raw_os_error(), Some(libc::EEXIST) | Some(libc::ENOTEMPTY)) {
                    return Err(e.into());
                }
            }
        }
        Err(e) => return Err(e.into()),
        Ok(_) => {}
    }
    let public = existing_common_role_keys(custody)?;
    fs::File::open(custody)?.sync_all()?;
    Ok(public)
}

/// Export an existing seat's public material without creating or repairing custody.
pub fn existing_common_role_keys(custody: &Path) -> Result<serde_json::Value, Box<dyn Error>> {
    use std::{fs, os::unix::fs::PermissionsExt};
    let directory = custody.join("common-87-keys");
    let meta = fs::symlink_metadata(&directory)?;
    if !meta.is_dir() || meta.permissions().mode() & 0o077 != 0 {
        return Err("expected private common key directory".into());
    }
    let storage = read_key(&directory.join("storage.key"))?;
    let mut public = Vec::new();
    let mut commitments = Vec::new();
    for name in COMMON_KEY_FILES {
        let seed = read_key(&directory.join(name))?;
        if seed == storage {
            return Err("storage and signing keys must differ".into());
        }
        let key = ml_dsa_87::generate_key_pair(seed);
        let bytes = key.verification_key.as_slice();
        let commitment = channel_commitment(bytes.try_into()?);
        if commitments.contains(&commitment) {
            return Err("common duty keys must be distinct".into());
        }
        public.push(faster_hex::hex_string(bytes));
        commitments.push(commitment);
    }
    let channels: Vec<_> = ["EXEC", "PANEL", "ROLE"].iter().enumerate().map(|(i, purpose)| {
        serde_json::json!({"purpose": purpose, "publicKeyHex": public[i + 1], "commitment": commitments[i + 1].to_string()})
    }).collect();
    Ok(serde_json::json!({"algorithm": "ML-DSA-87", "signingKeyHex": public[0],
        "endpointKey": commitments[0].to_string(), "channels": channels}))
}

/// Explicitly enroll or inspect the independent fourth channel. Existing three-purpose
/// bindings keep their original serialization and commitments.
pub fn schedule_channel_key(custody: &Path, existing_only: bool) -> Result<serde_json::Value, Box<dyn Error>> {
    use std::{fs, io::{Read, Write}, os::unix::io::AsRawFd};
    let keys = existing_common_role_keys(custody)?;
    let directory = custody.join("common-87-keys");
    let lock = fs::File::open(&directory)?;
    // SAFETY: lock stays open until both the seed and its public commitment are durable.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) } != 0 {return Err(std::io::Error::last_os_error().into());}
    let path = directory.join("common-channel-SCHEDULE-87.seed");
    let marker = directory.join("schedule-channel.commitment");
    if let Err(e) = fs::symlink_metadata(&path) {
        if e.kind() != std::io::ErrorKind::NotFound || existing_only { return Err(e.into()); }
        match fs::symlink_metadata(&marker) {
            Ok(_) => return Err("enrolled SCHEDULE channel seed missing".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
        let mut fresh = tempfile::NamedTempFile::new_in(&directory)?;
        let mut seed = [0;32];
        fs::File::open("/dev/urandom")?.read_exact(&mut seed)?;
        fresh.write_all(&seed)?;
        fresh.as_file().sync_all()?;
        fresh.persist_noclobber(&path)?;
        lock.sync_all()?;
    }
    let seed = read_key(&path)?;
    let public = ml_dsa_87::generate_key_pair(seed).verification_key;
    let commitment = channel_commitment(public.as_slice().try_into()?);
    let hex = faster_hex::hex_string(public.as_slice());
    if keys["signingKeyHex"].as_str() == Some(&hex)
        || keys["channels"].as_array().unwrap().iter().any(|key| key["publicKeyHex"].as_str() == Some(&hex))
        || seed == read_key(&directory.join("storage.key"))? {
        return Err("SCHEDULE requires an independent communication key".into());
    }
    if existing_only {
        let mut saved = [0;64];
        let mut marker_file = fs::File::open(marker)?;
        if marker_file.metadata()?.len()!=64 {return Err("invalid SCHEDULE channel commitment".into());}
        marker_file.read_exact(&mut saved)?;
        if saved!=commitment.as_bytes() {return Err("SCHEDULE channel differs from enrollment".into());}
    } else {retain_once(&directory,"schedule-channel.commitment",commitment.as_byte_slice())?;}
    Ok(serde_json::json!({"purpose":"SCHEDULE","algorithm":"ML-DSA-87","publicKeyHex":hex,"commitment":commitment.to_string()}))
}

use kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::schedule::{SchedulePlanBody, SEAT_DOMAIN, CHANNEL_DOMAIN};

pub const SCHEDULE_ENROLLMENT_BYTES: usize = 2 * kaspa_consensus_core::mldsa87_primitives::MLDSA87_SIGNATURE_LEN;

fn schedule_roster(params: &Params, state: &PalwChainStateV2, body: &SchedulePlanBody)
    -> Result<[ml_dsa_87::MLDSA87VerificationKey; 4], Box<dyn Error>> {
    use kaspa_consensus_core::palw_tb1::{bootstrap::Tb1BootstrapPlan, common_role::RoleSource, qualification::Tb1Roster};
    let Some(RoleSource::Common(epoch)) = RoleSource::for_schedule(state, body.assignment)? else {
        return Err("missing selected SCHEDULE service cohort".into());
    };
    let point = state.last_point().ok_or("missing selected service point")?;
    // Direct enrollment and plan assembly can precede selection of the
    // funded anchor. Check before opening custody or authenticating votes.
    kaspa_consensus_core::pq_accounts::auth_limits::check_schedule_creation(params, point.daa_score)?;
    let duty = state.tb1_common_service_duty(body.assignment)?.ok_or("missing original service duty")?;
    if !params.palw_tb1_common_roles_active_at(point.daa_score) || duty.service_until_exclusive<=point.daa_score
        || duty.evidence_until_exclusive < body.evidence_until_exclusive_daa || duty.exposure_sompi==0
        || epoch.authority_id!=Some(body.cohort_authority) || epoch.epoch_number!=body.generation
        || epoch.plan.suite!=body.suite
        || body.network!=palw_network_domain_v2_for(params.net.to_string().as_bytes(),Some(params.genesis.hash)) {
        return Err("SCHEDULE enrollment differs from selected service".into());
    }
    let channels=body.channel_keys.each_ref().map(channel_commitment);
    if channels.iter().enumerate().any(|(index,key)|channels[..index].contains(key))
        || epoch.channels.iter().flatten().any(|key|channels.contains(key))
        || epoch.keys.iter().any(|key|channels.contains(&channel_commitment(key))) {
        return Err("SCHEDULE channels must be distinct from each other and the existing service keys".into());
    }
    let keys = epoch.keys.map(ml_dsa_87::MLDSA87VerificationKey::new);
    let roster = Tb1Roster { coordinates: &Tb1BootstrapPlan::coordinates(), holder_keys: &keys, f: 1 };
    if roster.root().map_err(|_| "invalid SCHEDULE roster")? != body.roster.as_bytes() {return Err("SCHEDULE roster mismatch".into());}
    Ok(keys)
}

/// Enroll one independently provisioned channel under the selected operational key.
pub fn sign_schedule_enrollment(params: &Params, state: &PalwChainStateV2, body: &SchedulePlanBody, seat: u8, custody: &Path)
    -> Result<Vec<u8>, Box<dyn Error>> {
    let keys = schedule_roster(params,state,body)?;
    let statement = body.signing_statement(seat)?;
    let _public = schedule_channel_key(custody,true)?;
    let duty = ml_dsa_87::generate_key_pair(read_key(&custody.join("common-87-keys/common-signing-87.seed"))?);
    let channel = ml_dsa_87::generate_key_pair(read_key(&custody.join("common-87-keys/common-channel-SCHEDULE-87.seed"))?);
    if duty.verification_key.as_slice()!=keys[usize::from(seat)].as_slice()
        || channel.verification_key.as_slice()!=body.channel_keys[usize::from(seat)].as_slice() {
        return Err("SCHEDULE enrollment differs from custody".into());
    }
    retain_once(custody,&format!("schedule-channel-{}-{seat}",body.assignment),&statement)?;
    let vote=kaspa_consensus_core::pq_accounts::trust_anchor::sign_leaf(&duty.signing_key,&statement,SEAT_DOMAIN,[0;32]).map_err(|_|"SCHEDULE delegation signing failed")?;
    let proof=kaspa_consensus_core::pq_accounts::trust_anchor::sign_leaf(&channel.signing_key,&statement,CHANNEL_DOMAIN,[0;32]).map_err(|_|"SCHEDULE channel signing failed")?;
    body.verify_enrollment(seat,&duty.verification_key,vote.as_slice(),proof.as_slice())?;
    Ok([vote.as_slice(),proof.as_slice()].concat())
}

pub fn assemble_schedule_plan(params: &Params, candidate: Option<&kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::schedule::SchedulePolicy>, state: &PalwChainStateV2, blue:u64, body:&SchedulePlanBody, proofs:[&[u8];4])
    -> Result<Vec<u8>, Box<dyn Error>> {
    let keys=schedule_roster(params,state,body)?;
    let policy=candidate.or(params.palw_exec_schedule.as_ref()).ok_or("missing SCHEDULE candidate profile")?;
    if !params.palw_schedule_candidate_valid(policy) {return Err("invalid SCHEDULE candidate profile".into());}
    body.check_candidate(policy,blue,&kaspa_consensus_core::palw_native_carriage_v22::NativeCarriageMassParamsV22::from_consensus_params(params))?;
    if proofs.iter().any(|p|p.len()!=SCHEDULE_ENROLLMENT_BYTES){return Err("invalid SCHEDULE enrollment length".into());}
    let halves=proofs.map(|p|p.split_at(SCHEDULE_ENROLLMENT_BYTES/2));
    for (index,(vote,proof)) in halves.iter().enumerate(){
        body.verify_enrollment(index as u8,&keys[index],vote,proof)?;
    }
    Ok(body.encode(halves.map(|pair|pair.0),halves.map(|pair|pair.1))?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn schedule_enrollment_does_not_replace_a_missing_seed() {
        let dir=tempfile::tempdir().unwrap();
        let ordinary=prepare_common_role_keys(dir.path()).unwrap();
        assert!(schedule_channel_key(dir.path(),true).is_err());
        let fourth=schedule_channel_key(dir.path(),false).unwrap();
        assert_eq!(schedule_channel_key(dir.path(),true).unwrap(),fourth);
        assert_eq!(existing_common_role_keys(dir.path()).unwrap(),ordinary);
        assert!(ordinary["channels"].as_array().unwrap().iter().all(|key|key["commitment"]!=fourth["commitment"]));
        let seed=dir.path().join("common-87-keys/common-channel-SCHEDULE-87.seed");
        std::fs::remove_file(&seed).unwrap();
        assert!(schedule_channel_key(dir.path(),false).is_err());
        assert!(!seed.exists());
    }

    #[test]
    fn key02_must_return_the_exact_request_with_only_the_owner_signature_inserted() {
        use kaspa_consensus_core::palw_tb1::common_keys::TAG;
        // Framing only. The native verifier authenticates all five signatures.
        let mut request = vec![7; COMMON_ROLE_KEY_PROOF_BYTES];
        request[..8].copy_from_slice(PROOF_TAG);
        let cut = 8 + BODY_LEN + 4627;
        let packet = [TAG.as_slice(), &request[8..cut], &[9; 4627], &request[cut..]].concat();
        assert!(matches_key02_request(&request, &packet));
        for offset in [0, 8, 8 + BODY_LEN, cut, cut + CHANNEL_ROW, cut + 2 * CHANNEL_ROW, request.len() - 1] {
            let mut changed = request.clone();
            changed[offset] ^= 1;
            assert!(!matches_key02_request(&changed, &packet));
        }
        assert!(!matches_key02_request(&request[1..], &packet));
        assert!(!matches_key02_request(&request, &packet[..packet.len() - 1]));
        let mut other = packet.clone();
        other[7] = b'3';
        assert!(!matches_key02_request(&request, &other));
    }

    #[test]
    fn schedule_proof_framing_binds_source_rules_and_opening() {
        let proposal: DefaultScheduleProposal = borsh::from_slice(&[0; PROPOSAL_BYTES]).unwrap();
        let consent = BindingConsent::Schedule(Hash64::from_u64_word(7));
        let mut packet = Vec::with_capacity(SCHEDULE_ROLE_KEY_PROOF_BYTES);
        packet.extend_from_slice(proof_tag(consent));
        packet.extend_from_slice(&[0; BODY_LEN]);
        packet.extend_from_slice(&borsh::to_vec(&proposal).unwrap());
        packet.resize(SCHEDULE_ROLE_KEY_PROOF_BYTES, 0);
        assert!(open_key_proofs(&packet, consent, Some(&proposal)).is_ok());
        assert!(open_key_proofs(&packet, consent, None).is_err());
        assert!(open_key_proofs(&packet, BindingConsent::Original, Some(&proposal)).is_err());
        assert!(open_key_proofs(&packet[..packet.len() - 1], consent, Some(&proposal)).is_err());
        let mut changed = proposal.clone();
        changed.opening.rounds[2].vss_and_freeze_blue[5] = 1;
        assert!(open_key_proofs(&packet, consent, Some(&changed)).is_err());
        changed = proposal.clone();
        changed.source_parent = Hash64::from_u64_word(11);
        assert!(open_key_proofs(&packet, consent, Some(&changed)).is_err());
        changed = proposal.clone();
        changed.rules_version = 2;
        assert!(open_key_proofs(&packet, consent, Some(&changed)).is_err());
        packet[7] = b'5';
        assert!(open_key_proofs(&packet, consent, Some(&proposal)).is_err());
        let old = [PROOF_TAG.as_slice(), vec![0; COMMON_ROLE_KEY_PROOF_BYTES - PROOF_TAG.len()].as_slice()].concat();
        assert!(open_key_proofs(&old, BindingConsent::Original, None).is_ok());
        assert!(open_key_proofs(&old, consent, Some(&proposal)).is_err());
    }

    #[test]
    fn schedule_signing_journal_keeps_one_contract_after_reopen() {
        let body = [3; BODY_LEN];
        let selected = BindingConsent::Schedule(Hash64::from_u64_word(11)).message(&body);
        let changed = BindingConsent::Schedule(Hash64::from_u64_word(12)).message(&body);
        let event = BindingConsent::Event(Hash64::from_u64_word(13)).message(&body);
        let journal = tempfile::tempdir().unwrap();
        let name = format!("common-role-keys-{}-0", Hash64::from_u64_word(7));
        retain_once(journal.path(), &name, &selected).unwrap();
        retain_once(journal.path(), &name, &selected).unwrap();
        assert!(retain_once(journal.path(), &name, &changed).is_err());
        assert!(retain_once(journal.path(), &name, &event).is_err());
        assert_eq!(std::fs::read(journal.path().join(name)).unwrap(), selected.as_ref());
    }

    #[test]
    fn operator_seed_accepts_deployed_hex_and_custody_stays_raw() {
        use std::{fs, os::unix::fs::{PermissionsExt, symlink}};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("owner");
        let seed = [0xab; 32];
        fs::write(&path, seed).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(read_operator_seed(&path).unwrap(), seed);
        for ending in ["", "\n", "\r\n"] {
            fs::write(&path, format!("{}{ending}", faster_hex::hex_string(&seed))).unwrap();
            assert_eq!(read_operator_seed(&path).unwrap(), seed);
            assert!(read_key(&path).is_err());
        }
        for invalid in ["f".repeat(63), "z".repeat(64), "f".repeat(67)] {
            fs::write(&path, invalid).unwrap();
            assert!(read_operator_seed(&path).is_err());
        }
        fs::write(&path, seed).unwrap();
        let link = dir.path().join("link");
        symlink(&path, &link).unwrap();
        assert!(read_operator_seed(&link).is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(read_operator_seed(&path).is_err());
    }

    #[test]
    fn provision_reuses_published_keys_and_refuses_partial_keysets() {
        let custody = tempfile::tempdir().unwrap();
        assert!(existing_common_role_keys(custody.path()).is_err());
        assert!(std::fs::read_dir(custody.path()).unwrap().next().is_none());
        let public = prepare_common_role_keys(custody.path()).unwrap();
        assert_eq!(public, existing_common_role_keys(custody.path()).unwrap());
        assert_eq!(public["signingKeyHex"].as_str().unwrap().len(), 2592 * 2);
        assert_eq!(public, prepare_common_role_keys(custody.path()).unwrap());
        let missing = custody.path().join("common-87-keys/common-channel-ROLE-87.seed");
        std::fs::remove_file(&missing).unwrap();
        assert!(prepare_common_role_keys(custody.path()).is_err());
        assert!(!missing.exists());
    }
}
