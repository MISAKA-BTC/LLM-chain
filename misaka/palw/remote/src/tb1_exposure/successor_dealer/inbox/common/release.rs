//! Keep exposed common duty journals under observation across selected-plan rollback and restart.
use super::*;
use crate::tb1_exposure::{HolderJournal, Tb1HolderFreeze, stable_import_epoch};
use kaspa_consensus_core::palw_tb1::{
    common_role::{RoleSource, qualification_root},
    releases::{Tb1HolderRelease, Tb1ReleaseContext},
    signatures,
    vss_public::successor_ready::resolve_common_ready_cut,
};
use sha3::{Digest, Sha3_512};
use std::collections::BTreeMap;

mod short_vote;

use kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::schedule::{
    SCHEDULE_FREEZE_DOMAIN, ScheduleFreeze, SchedulePreparation, ScheduleRound, ScheduleTimingPlan,
};

// Keep this in the seat's persistent custody root. A branch, plan or key
// change for the same network/generation/round must find the same lock.
fn schedule_vote_lock(round: &ScheduleRound) -> Hash64 {
    Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/TB1/SCHEDULE/vote-lock/v1")
        .chain_update(round.network.as_bytes()).chain_update(round.generation.to_be_bytes())
        .chain_update(round.round.to_be_bytes()).finalize().into())
}

pub fn provision_schedule_vote(root: &Path, round: &ScheduleRound) -> io::Result<()> {
    short_vote::provision(root, schedule_vote_lock(round))
}

pub fn record_schedule_vote(
    root: &Path, native: &dyn ConsensusApi, tip: Hash64, import_epoch: u64,
    state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    round: &ScheduleRound, timing: &ScheduleTimingPlan, freeze: &ScheduleFreeze, block: Hash64,
    prepared: &SchedulePreparation<'_>,
    seat: u8, key: &MLDSA87KeyPair,
) -> io::Result<Vec<u8>> {
    let roster = prepared.qualification().roster();
    if roster.f != 1 || roster.holder_keys.len() != 4 ||
        roster.holder_keys.get(usize::from(seat)).is_none_or(|k| k.as_slice() != key.verification_key.as_slice()) {
        return Err(invalid("SCHEDULE signing key differs from the prepared seat"));
    }
    let id = round.freeze_vote_id(native, tip, state, freeze, block, timing, prepared)?;
    short_vote::record_bound(root, schedule_vote_lock(round), seat, key, id.as_byte_slice(), SCHEDULE_FREEZE_DOMAIN, || {
        if native.get_sink() != tip || stable_import_epoch(native)? != import_epoch {
            return Err(invalid("SCHEDULE signing view changed"));
        }
        Ok(())
    })
}

/// Assemble peer votes only for the locally pinned preparation and tip.
pub fn collect_schedule_votes(
    native: &dyn ConsensusApi, tip: Hash64, import_epoch: u64,
    state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    round: &ScheduleRound, timing: &ScheduleTimingPlan, freeze: &ScheduleFreeze, block: Hash64,
    prepared: &SchedulePreparation<'_>,
    votes: [Option<&[u8]>; 4],
) -> io::Result<Option<Vec<u8>>> {
    let roster = prepared.qualification().roster();
    if roster.f != 1 { return Err(invalid("unexpected SCHEDULE fault threshold")); }
    let keys = roster.holder_keys.try_into().map_err(|_| invalid("unexpected SCHEDULE roster size"))?;
    let id = round.freeze_vote_id(native, tip, state, freeze, block, timing, prepared)?;
    let packet = kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::schedule::schedule_freeze_packet(keys, id, votes);
    if native.get_sink() != tip || stable_import_epoch(native)? != import_epoch {
        return Err(invalid("SCHEDULE freeze assembly view changed"));
    }
    Ok(packet)
}

/// Provision alongside the fresh round secret, before making the custody
/// directory discoverable. Resuming custody must never recreate a missing lock.
pub fn provision_schedule_exposure(root: &Path, round: &ScheduleRound) -> io::Result<()> {
    short_vote::provision(root, schedule_exposure_lock(round))
}

fn schedule_exposure_lock(round: &ScheduleRound) -> Hash64 {
    Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/TB1/SCHEDULE/exposure-lock/v1")
        .chain_update(schedule_vote_lock(round).as_bytes()).finalize().into())
}

pub fn sign_schedule_release(
    root: &Path, native: &dyn ConsensusApi, tip: Hash64, import_epoch: u64,
    state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    round: &ScheduleRound, timing: &ScheduleTimingPlan, freeze: &ScheduleFreeze, block: Hash64,
    stability: &kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::schedule::ScheduleStability,
    prepared: &SchedulePreparation<'_>,
    seat: u8, key: &MLDSA87KeyPair, shares: &[(usize, kaspa_consensus_core::palw_tb1::Tb1Field)], byte_limit: usize,
) -> io::Result<Vec<u8>> {
    use libcrux_ml_dsa::ml_dsa_87;
    let current = || -> io::Result<()> {
        if native.get_sink() != tip || stable_import_epoch(native)? != import_epoch {
            return Err(invalid("SCHEDULE share release view changed"));
        }
        Ok(())
    };
    current()?;
    let round_ref = round.round_ref();
    if prepared.qualification().round_ref() != round_ref.as_byte_slice() { return Err(invalid("wrong SCHEDULE custody round")); }
    let id = stability.release_id(native, tip, state, freeze, block, round.suite, timing, prepared)?;
    let context = Tb1ReleaseContext { round_ref: round_ref.as_byte_slice(), qual_root: prepared.qualification().root(), freeze_id: id.as_bytes() };
    let row = Tb1HolderRelease { context, holder_slot: usize::from(seat), shares };
    let mut packet = prepared.qualification().holder_release_message(&row, &key.verification_key, byte_limit)
        .map_err(|_| invalid("SCHEDULE share vector or seat differs from qualification"))?;
    current()?;
    short_vote::reserve(root, schedule_vote_lock(round), id.as_byte_slice())?;
    let digest = Sha3_512::digest(&packet);
    // The holder already persists released-{freeze}-{seat}. Recover
    // that exact authenticated packet under the independent exposure lock.
    let lock = schedule_exposure_lock(round);
    let name = format!("released-{id}-{seat}");
    let saved = crate::tb1_exposure::minimal_review_vote::optional_file(&root.join(&name), packet.len() + 4627)?;
    let fresh = short_vote::check_reservation(root, lock, &digest, saved.is_none())?;
    current()?;
    let signature = match saved {
        Some(row) => {
            let raw = row.strip_prefix(packet.as_slice()).ok_or_else(|| invalid("different SCHEDULE release statement"))?;
            ml_dsa_87::MLDSA87Signature::new(raw.try_into().map_err(|_| invalid("invalid SCHEDULE release extent"))?)
        }
        None if fresh => kaspa_consensus_core::pq_accounts::trust_anchor::sign_leaf(&key.signing_key, &packet, signatures::RELEASE_CONTEXT, [0; 32])
            .map_err(|_| invalid("SCHEDULE release signing failed"))?,
        None => return Err(invalid("SigningStateUncertain: missing signed SCHEDULE release")),
    };
    kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify(&key.verification_key, &packet, signatures::RELEASE_CONTEXT, &signature)
        .map_err(|_| invalid("SCHEDULE release signature mismatch"))?;
    packet.extend_from_slice(signature.as_slice());
    retain_once(root, &name, &packet)?;
    current()?;
    Ok(packet)
}

pub fn collect_schedule_releases(
    native: &dyn ConsensusApi, tip: Hash64, import_epoch: u64,
    state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    round: &ScheduleRound, timing: &ScheduleTimingPlan, freeze: &ScheduleFreeze, block: Hash64,
    stability: &kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::schedule::ScheduleStability,
    prepared: &SchedulePreparation<'_>,
    packets: &[Option<&[u8]>; 4], limits: kaspa_consensus_core::palw_tb1::publication::PublicationLimits,
) -> io::Result<Vec<u8>> {
    let check_view = || -> io::Result<()> {
        if native.get_sink() != tip || stable_import_epoch(native)? != import_epoch
            || prepared.qualification().round_ref() != round.round_ref().as_byte_slice() {
            return Err(invalid("SCHEDULE batch view or round changed"));
        }
        Ok(())
    };
    check_view()?;
    let id = stability.release_id(native, tip, state, freeze, block, round.suite, timing, prepared)?;
    let payload = kaspa_consensus_core::palw_tb1::release_batch_carrier::assemble_schedule_releases(prepared.qualification(), id, packets, limits)
        .map_err(|_| invalid("SCHEDULE release batch failed verification"))?;
    check_view()?;
    Ok(payload)
}

type CommonJournal = HolderJournal<Vec<u8>>;

fn binding(assignment: Hash64, round: Hash64, seat: u8, key: &[u8], short: bool) -> [u8; 64] {
    Sha3_512::new()
        .chain_update(if short { b"MISAKA/TB1/common-duty/short-exposure/ML-DSA-87/v1".as_slice() }
                      else if key.len() == 1952 { b"MISAKA/TB1/common-duty/role-exposure/v2".as_slice() }
                      else { b"MISAKA/TB1/common-duty/role-exposure/ML-DSA-87/v3".as_slice() })
        .chain_update(assignment.as_bytes())
        .chain_update(round.as_bytes())
        .chain_update([seat])
        .chain_update(key)
        .finalize()
        .into()
}

fn handover_lock(authority: Hash64) -> Hash64 {
    Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/TB1/testnet12/successor-vote-lock/v1")
        .chain_update(authority.as_byte_slice()).finalize().into())
}

pub fn successor_vote_intent(root: &Path, epoch: &CommonVssEpoch,
    statement: &kaspa_consensus_core::palw_tb1::common_role::handover::authorization::Statement,
    already_signed: bool) -> io::Result<()> {
    if epoch.authority_id != Some(statement.parent_authority) || epoch.assignment != statement.parent_assignment {
        return Err(invalid("successor authorization differs from original custody"));
    }
    let fresh = short_vote::check_reservation(&directory(root, epoch), handover_lock(statement.parent_authority),
        &statement.message(), !already_signed)?;
    if !fresh && !already_signed {
        return Err(invalid("SigningStateUncertain: successor reservation without a ballot"));
    }
    Ok(())
}

/// A conditional ballot consumes the same pre-provisioned signer slot as a
/// legacy ballot by this authority. Never create the journal during recovery.
pub fn record_conditional_vote(
    root: &Path, epoch: &CommonVssEpoch, seat: usize, key: &MLDSA87KeyPair,
    statement: &kaspa_consensus_core::palw_tb1::common_role::handover::conditional::Statement,
    current: impl Fn() -> io::Result<()>,
) -> io::Result<Vec<u8>> {
    use kaspa_consensus_core::palw_tb1::common_role::handover::conditional::DOMAIN;
    if epoch.authority_id != Some(statement.parent_authority) || epoch.assignment != statement.parent_assignment
        || epoch.keys.get(seat).is_none_or(|k| k.as_slice() != key.verification_key.as_slice())
    {
        return Err(invalid("conditional handover differs from original custody"));
    }
    let dir = directory(root, epoch);
    verify_marker(&dir.with_extension("provisioned"), &epoch.assignment.as_bytes())?;
    let intent = root.join(format!("conditional-intent-{}", statement.transition.key()));
    let check = || {
        current()?;
        verify_marker(&intent, &statement.id().as_bytes())
    };
    let vote = short_vote::record_bound(
        &dir, handover_lock(statement.parent_authority), seat as u8, key, &statement.message(), DOMAIN, check,
    )?;
    statement.verify_vote(&epoch.keys, seat, &vote)?;
    Ok(vote)
}

pub(super) fn provision(dir: &Path, epoch: &CommonVssEpoch, seat: usize, short: bool) -> io::Result<()> {
    let key = epoch.keys.get(seat).ok_or_else(|| invalid("unknown common custody seat"))?;
    let mut manifest = OpenOptions::new().create_new(true).write(true).mode(0o600).open(dir.join("role-journal"))?;
    for purpose in RecoveryPurpose::ORDERED {
        let round = epoch.round_ref(purpose);
        let id = binding(epoch.assignment, round, seat as u8, key, short);
        CommonJournal::provision_bound(dir, id, seat as u32)?;
        // Provision with the secret material; never manufacture a missing vote journal on restart.
        if short { short_vote::provision(dir, round)?; }
        manifest.write_all(&round.as_bytes())?;
    }
    if let Some(authority) = epoch.authority_id {
        short_vote::provision(dir, handover_lock(authority))?;
    }
    manifest.write_all(&[seat as u8])?;
    manifest.write_all(key)?;
    if short { manifest.write_all(b"TB1SFR01")?; }
    manifest.sync_all()?;
    File::open(dir)?.sync_all()
}

// Same durable name used by the native relay, including before this worker
// learned to restore the signed share after an interrupted publication.
pub fn packet_name(round: Hash64, close: Hash64, seat: usize) -> String {
    let locator = format!("common-role-release-{round}-{close}-{seat}");
    format!("release-packet-{}", blake2b_simd::blake2b(locator.as_bytes()).to_hex())
}

fn retained_signature(
    dir: &Path, name: &str, reserved: bool, message: &[u8], key: &MLDSA87VerificationKey,
) -> io::Result<Option<Vec<u8>>> {
    use libcrux_ml_dsa::ml_dsa_87;
    let saved = crate::tb1_exposure::minimal_review_vote::optional_file(&dir.join(name), message.len() + 4627)?;
    let Some(packet) = saved else {
        return if reserved { Err(invalid("SigningStateUncertain: reserved release lacks original packet")) } else { Ok(None) };
    };
    if !reserved { return Err(invalid("SigningStateUncertain: release without exposure reservation")); }
    let raw = packet.strip_prefix(message).ok_or_else(|| invalid("different retained release message"))?;
    let signature = ml_dsa_87::MLDSA87Signature::new(raw.try_into().map_err(|_| invalid("incorrect release signature width"))?);
    kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify(key, message, signatures::COMMON_RELEASE_CONTEXT, &signature)
        .map_err(|_| invalid("invalid retained release signature"))?;
    Ok(Some(raw.to_vec()))
}

#[derive(Default)]
pub struct CommonRoleJournals {
    journals: BTreeMap<Hash64, Vec<(Hash64, CommonJournal)>>,
    isolated: bool,
}

impl CommonRoleJournals {
    pub fn new(isolated: bool) -> Self {
        Self { isolated, ..Self::default() }
    }

    pub fn isolated(&self) -> bool { self.isolated }

    /// Discover durable assignment markers even when the assignment has left native state.
    pub fn observe(&mut self, native: &dyn ConsensusApi, root: &Path) -> io::Result<()> {
        let mut result = Ok(());
        for file in std::fs::read_dir(root)? {
            let path = file?.path();
            if path.extension() != Some(std::ffi::OsStr::new("provisioned")) {
                continue;
            }
            let Some(name) = path.file_stem().and_then(|v| v.to_str()).and_then(|n| n.strip_prefix("common-tb1-")) else { continue };
            let assignment = name.parse::<Hash64>().map_err(|_| invalid("invalid common custody marker"))?;
            if let std::collections::btree_map::Entry::Vacant(row) = self.journals.entry(assignment) {
                let dir = path.with_extension("");
                let load = || -> io::Result<Vec<(Hash64, CommonJournal)>> {
                    let mut bytes = Vec::new();
                    let manifest = OpenOptions::new()
                        .read(true)
                        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                        .open(dir.join("role-journal"))?;
                    if !manifest.metadata()?.is_file() {
                        return Err(invalid("invalid common journal manifest"));
                    }
                    manifest.take(2794).read_to_end(&mut bytes)?;
                    // Previous installations provisioned only the ROLE round. No journal is manufactured on resume.
                    let short = bytes.len() == 2793;
                    let bytes = if short {
                        bytes.strip_suffix(b"TB1SFR01").ok_or_else(|| invalid("invalid short duty manifest tag"))?
                    } else { bytes.as_slice() };
                    if !matches!(bytes.len(), 2017 | 2145 | 2785) {
                        return Err(invalid("invalid common duty journal dimensions"));
                    }
                    let key_len = if bytes.len() == 2785 { 2592 } else { 1952 };
                    let (rounds, seat_and_key) = bytes.split_at(bytes.len() - 1 - key_len);
                    let seat = seat_and_key[0];
                    if seat >= 4 {
                        return Err(invalid("invalid common duty journal seat"));
                    }
                    let key = &seat_and_key[1..];
                    let mut journals = Vec::new();
                    for r in rounds.chunks_exact(64) {
                        let round = Hash64::from_bytes(r.try_into().unwrap());
                        if journals.iter().any(|(v, _)| v == &round) {
                            return Err(invalid("repeated common duty journal"));
                        }
                        let id = binding(assignment, round, seat, key, short);
                        let (journal, _) = CommonJournal::resume_bound_with_policy(&dir, id, key.to_vec(), seat as u32, short.then_some(round))?;
                        journals.push((round, journal));
                    }
                    Ok(journals)
                };
                match load() {
                    Ok(j) => {
                        row.insert(j);
                    }
                    Err(error) => {
                        result = result.and(Err(error));
                    }
                }
            }
        }
        for (_, journal) in self.journals.values_mut().flatten() {
            let observation = journal.observe_branch(native);
            if journal.short_round.is_some() && matches!(journal.halt, Some(Ok(()))) {
                continue;
            }
            result = result.and(observation);
        }
        result
    }

    /// A relay may forward an already disclosed mining share only in the original
    /// assignment's seat. Resolve the persisted seat without opening a signing key.
    pub fn mining_seat(&self, epoch: &CommonVssEpoch) -> Option<usize> {
        let journals = self.journals.get(&epoch.assignment)?;
        let [(exec, journal), (panel, _), _] = journals.as_slice() else { return None };
        let seat = journal.slot as usize;
        (*exec == epoch.round_ref(RecoveryPurpose::Exec) && *panel == epoch.round_ref(RecoveryPurpose::Panel)
            && epoch.keys.get(seat)?.as_slice() == journal.key.as_slice()).then_some(seat)
    }

    /// Resume only the named cohort. The holder still has to check the
    /// selected epoch and its original seat before using either journal.
    pub fn mining_cohort(&self, id: Hash64) -> Option<(Hash64, usize, [Hash64; 2])> {
        let journals = self.journals.get(&id)?;
        if journals.len() != 3 || journals[0].1.key.len() != 2592 { return None; }
        Some((id, journals[0].1.slot as usize, [journals[0].0, journals[1].0]))
    }

    /// Process at most one durable cohort per worker tick. Legacy single-ROLE
    /// manifests carry no mining journal and never become mining authority.
    pub fn next_mining_cohort(&self, after: Option<Hash64>) -> Option<(Hash64, usize, [Hash64; 2])> {
        use std::ops::Bound::{Excluded, Unbounded};
        let bounds = (after.map_or(Unbounded, Excluded), Unbounded);
        let (id, journals) = self.journals.range(bounds).chain(self.journals.iter()).find(|(_, journals)| journals.len() == 3 && journals[0].1.key.len() == 2592)?;
        Some((*id, journals[0].1.slot as usize, [journals[0].0, journals[1].0]))
    }

    pub fn release(
        &mut self,
        native: &dyn ConsensusApi,
        root: &Path,
        expected: Hash64,
        purpose: RecoveryPurpose,
        close: Hash64,
        seat: usize,
        key: &MLDSA87KeyPair,
        storage: &[u8; 32],
        network: Hash64,
        short_freeze_policy: Option<Hash64>,
        authenticated_policy: Option<Hash64>,
        on_reserved_vote: impl FnOnce(Hash64, u64, kaspa_consensus_core::palw_tb1::short_freeze::ShortFreeze, Vec<u8>),
    ) -> io::Result<Option<(Hash64, Hash64, Vec<u8>)>> {
        self.observe(native, root)?;
        let import_epoch = stable_import_epoch(native)?;
        let tip = native.get_sink();
        let (epoch, mining_joint) = if matches!(purpose, RecoveryPurpose::Role) {
            let Some(RoleSource::Common(epoch)) = native.palw_tb1_role_source(tip)? else { return Ok(None) };
            (epoch, None)
        } else {
            let Some((epoch, joint)) = native.palw_tb1_funded_mining_duty(tip, expected, seat, close, purpose)? else { return Ok(None) };
            (epoch, Some(joint))
        };
        if epoch.assignment != expected || epoch.keys.get(seat).map(|k| k.as_slice()) != Some(key.verification_key.as_slice()) {
            return Err(invalid("common ROLE release key or assignment differs"));
        }
        let round = epoch.round_ref(purpose);
        let journal = self
            .journals
            .get_mut(&expected)
            .and_then(|js| js.iter_mut().find(|(r, _)| *r == round))
            .map(|(_, j)| j)
            .ok_or_else(|| invalid("missing persistent journal for the selected common duty"))?;
        epoch.uses_authenticated_policy(authenticated_policy)?;
        let short = short_freeze_policy.filter(|id| epoch.capacity_policy == Some(*id));
        if journal.short_round != short.map(|_| round)
            || journal.id != binding(expected, round, seat as u8, &epoch.keys[seat], short.is_some())
            || journal.slot as usize != seat
            || journal.key.as_slice() != key.verification_key.as_slice()
        {
            return Err(invalid("common ROLE journal binding differs"));
        }
        journal.check_halt()?;
        let schedule = &epoch.plan.rounds[purpose.ordinal() as usize];
        let head = native.get_header(tip).map_err(io::Error::other)?;
        let event = !matches!(purpose, RecoveryPurpose::Role) && native.palw_tb1_event_service(tip, expected)?;
        if head.hash != tip || head.daa_score >= schedule.deadline_exclusive_daa || !event && head.daa_score < schedule.release_from_daa
            || event && short.is_none() {
            return Ok(None);
        }
        if short.is_none() && (!native.is_chain_ancestor_of(close, head.pruning_point).map_err(io::Error::other)?
            || !native.is_chain_ancestor_of(close, native.finality_point()).map_err(io::Error::other)?)
        {
            return Ok(None);
        }
        let mut custody_round = round;
        let (mut freeze, ends, limit) = if matches!(purpose, RecoveryPurpose::Role) {
            let Some((selected, limit)) = native.palw_tb1_open_role_freeze(tip, round)? else { return Ok(None) };
            if selected.block != close {
                return Err(invalid("different common ROLE close"));
            }
            if selected.round != round
                || selected.terms.policy_root() != schedule.freeze_policy
                || !native.is_chain_ancestor_of(epoch.activated_at, selected.ready_cut).map_err(io::Error::other)?
                || !native.is_chain_ancestor_of(selected.ready_cut, close).map_err(io::Error::other)?
            {
                return Ok(None);
            }
            let ready = if let Some(view) = native.palw_tb1_edge_projection(tip, expected)? {
                let verified = view.frozen_role_ready(native, &epoch, &selected)?;
                custody_round = view.round(purpose)?;
                verified
            } else {
                let scores = schedule.vss_and_freeze_blue;
                let span = scores[4].checked_sub(scores[0]).ok_or_else(|| invalid("invalid ROLE Ready range"))?;
                resolve_common_ready_cut(native, tip, selected.ready_cut, RecoveryPurpose::Role, span, &epoch)?
            };
            let mask = ready.qualified_dealers().fold(0u8, |m, d| m | (1 << d));
            if ready.round != custody_round
                || mask != selected.qualified_dealer_mask
                || qualification_root(&ready).map_err(invalid)? != selected.qual_root
            {
                return Err(invalid("qualified common dealers differ from ROLE freeze"));
            }
            let freeze = Tb1HolderFreeze {
                accepting_block: close,
                qual_root: selected.qual_root.as_bytes(),
                freeze_id: selected.id().as_bytes(),
                release_from_daa: schedule.release_from_daa,
                deadline_exclusive_daa: schedule.deadline_exclusive_daa,
            };
            let ends = ready
                .qualified_dealers()
                .map(|d| ready.ends[d].map(|end| (d, end)).ok_or_else(|| invalid("missing qualified ROLE end")))
                .collect::<io::Result<Vec<_>>>()?;
            (freeze, ends, limit)
        } else {
            use kaspa_consensus_core::palw_tb1::freeze::Tb1MiningPurpose;
            let mining = if matches!(purpose, RecoveryPurpose::Exec) { Tb1MiningPurpose::Exec } else { Tb1MiningPurpose::Panel };
            let selected = native.palw_tb1_holder_freeze(tip, close, mining)?;
            let joint = mining_joint.ok_or_else(|| invalid("missing original common joint Ready"))?;
            let r = selected.prepared.round();
            let cut = &joint.rounds[purpose.ordinal() as usize];
            custody_round = epoch.paid_round(purpose);
            if selected.close != close
                || !joint.matches_common(&epoch)
                || r.purpose != mining
                || r.schedule_id != expected.as_bytes()
                || r.logical_round != purpose.ordinal()
                || r.role_epoch != epoch.epoch_number
                || r.roster_root != epoch.plan.roster.as_bytes()
                || r.close_blue_score != schedule.vss_and_freeze_blue[5]
                || r.release_from_daa != schedule.release_from_daa
                || r.deadline_exclusive_daa != schedule.deadline_exclusive_daa
                || cut.round != custody_round
                || !native.is_chain_ancestor_of(joint.block, close).map_err(io::Error::other)?
                || !cut.qualified_ends().map(|(d, _)| d).eq(selected.prepared.dealers().iter().copied())
            {
                return Err(invalid("common mining freeze differs from selected schedule or qualification"));
            }
            (Tb1HolderFreeze::from_selected(native, close, &selected)?, cut.qualified_ends().collect(), selected.message_limit)
        };
        let service_daa = if event { native.get_virtual_daa_score() } else { head.daa_score };
        let isolated = self.isolated;
        let service_allowed = |service| -> io::Result<bool> {
            if isolated {
                let before = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
                let (_, next) = native.palw_tb1_candidate_clock(tip)?;
                if next.max(native.get_virtual_daa_score()) >= schedule.deadline_exclusive_daa
                    || native.get_sink() != tip || stable_import_epoch(native)? != import_epoch
                    || native.palw_producer_read_generation_v1() != Some(before) {
                    return Ok(false);
                }
            }
            if event && (native.get_sink() != tip || native.get_virtual_daa_score() != service_daa) { return Ok(false); }
            native.palw_tb1_service_permits(tip, expected, purpose, service, service_daa)
        };
        use kaspa_consensus_core::palw_tb1::split_windows::Service;
        let dir = directory(root, &epoch);
        if let Some(policy) = short {
            use kaspa_consensus_core::palw_tb1::short_freeze::ShortFreeze;
            let statement = ShortFreeze { network, ruleset: policy, assignment: expected,
                purpose, round, close, freeze_id: Hash64::from_bytes(freeze.freeze_id) };
            if !statement.depth_reached(native, tip, event)? { return Ok(None); }
            if !statement.cohort_is_stable(native, &epoch, head.pruning_point, authenticated_policy)? {
                return Ok(None);
            }
            match native.palw_tb1_short_freeze(tip, round)? {
                None => {
                    if !service_allowed(Service::ShortFreeze)? || journal.read_record()?.is_some() { return Ok(None); }
                    let vote = short_vote::record(&dir, &statement, seat as u8, key, || {
                        journal.check_halt()?;
                        journal.check_journal_path()?;
                        if native.get_sink() != tip || stable_import_epoch(native)? != import_epoch || !service_allowed(Service::ShortFreeze)? {
                            return Err(invalid("short freeze vote view changed"));
                        }
                        Ok(())
                    })?;
                    on_reserved_vote(tip, import_epoch, statement, vote);
                    return Ok(None);
                }
                Some([certificate, accepted_close, accepted_id]) if accepted_close == close && accepted_id == statement.freeze_id => {
                    if event {
                        let cert = native.get_header(certificate).map_err(io::Error::other)?;
                        if cert.hash != certificate || kaspa_consensus_core::hashing::header::hash(&cert) != certificate
                            || !native.is_chain_ancestor_of(certificate, tip).map_err(io::Error::other)? {
                            return Err(invalid("TB1 release lost its selected short-freeze certificate"));
                        }
                        freeze.release_from_daa = cert.daa_score;
                    }
                    // Also binds the fourth seat when its vote was not included in the certificate.
                    short_vote::reserve(&dir, round, &statement.message())?;
                    journal.certified_window(native, freeze, import_epoch)?;
                }
                Some(_) => return Err(invalid("accepted short freeze differs from selected release")),
            }
        }
        if !service_allowed(Service::Release)? { return Ok(None); }
        let custody_dir = if custody_round == round {
            dir.clone()
        } else {
            let path = root.join(format!("edge-vss-{custody_round}"));
            let meta = std::fs::symlink_metadata(&path)?;
            if !meta.is_dir() || meta.mode() & 0o077 != 0 {return Err(invalid("invalid release custody"));}
            verify_marker(&path.with_extension("provisioned"), &custody_round.as_bytes())?;
            path
        };
        let mut shares = Vec::new();
        for (dealer, end) in ends {
            let [value] = ready_output(&custody_dir, custody_round, dealer, seat, end).read::<1>(storage)?;
            shares.push((dealer, value));
        }
        let context = Tb1ReleaseContext { round_ref: round.as_byte_slice(), qual_root: freeze.qual_root, freeze_id: freeze.freeze_id };
        let body = signatures::release_message(&Tb1HolderRelease { context, holder_slot: seat, shares: &shares }, limit)
            .ok_or_else(|| invalid("oversized common ROLE release"))?;
        let name = packet_name(round, close, seat);
        let retained = if isolated {
            retained_signature(&dir, &name, journal.read_record()?.is_some(), &body, &key.verification_key)?
        } else { None };
        let packet = super::super::reserve_and_sign_with(native, tip, import_epoch, freeze, body, journal, |message, saved_key| {
            if (event || isolated) && !service_allowed(Service::Release)? { return Err(io::ErrorKind::WouldBlock.into()); }
            if key.verification_key.as_slice() != saved_key.as_slice() {
                return Err(invalid("common release signer differs from exposure journal"));
            }
            // reserve_and_sign_with has rechecked the original exposure,
            // branch and message before invoking this closure on a retry.
            if let Some(signature) = retained { return Ok(signature); }
            let signature = kaspa_consensus_core::pq_accounts::trust_anchor::sign_leaf(&key.signing_key, message, signatures::COMMON_RELEASE_CONTEXT, [0; 32])
                .map_err(|_| invalid("common release signing failed"))?;
            kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify(&key.verification_key, message, signatures::COMMON_RELEASE_CONTEXT, &signature)
                .map_err(|_| invalid("common release signature verification failed"))?;
            if isolated {
                // Persist before the post-sign tip check. A view change must
                // never turn a signed share into a new signing opportunity.
                retain_once(&dir, &name, &[message, signature.as_slice()].concat())?;
            }
            Ok(signature.as_slice().to_vec())
        })?;
        Ok(Some((round, close, packet)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conditional_and_legacy_authority_cannot_sign_against_the_same_custody_slot() {
        use kaspa_consensus_core::palw_tb1::common_role::handover::conditional::DOMAIN;
        let key = libcrux_ml_dsa::ml_dsa_87::generate_key_pair([8; 32]);
        let dir = tempfile::tempdir().unwrap();
        let slot = handover_lock(Hash64::from_u64_word(1));
        let vote = || short_vote::record_bound(dir.path(), slot, 0, &key, b"conditional", DOMAIN, || Ok(()));
        assert!(vote().is_err());
        short_vote::provision(dir.path(), slot).unwrap();
        let original = vote().unwrap();
        assert!(short_vote::check_reservation(dir.path(), slot, b"legacy", true).is_err());
        assert_eq!(vote().unwrap(), original);
        let other = tempfile::tempdir().unwrap();
        short_vote::provision(other.path(), slot).unwrap();
        assert!(short_vote::check_reservation(other.path(), slot, b"legacy", true).unwrap());
        assert!(short_vote::record_bound(other.path(), slot, 0, &key, b"conditional", DOMAIN, || Ok(())).is_err());
    }

    #[test]
    fn isolated_release_recovery_requires_the_reserved_signed_message() {
        use libcrux_ml_dsa::ml_dsa_87;
        let dir = tempfile::tempdir().unwrap();
        let h = Hash64::from_u64_word;
        let name = packet_name(h(1), h(2), 0);
        let key = ml_dsa_87::generate_key_pair([37; 32]);
        let message = b"isolated-release-fixture".as_slice();
        let recover = |reserved, bytes: &[u8]| retained_signature(dir.path(), &name, reserved, bytes, &key.verification_key);
        assert!(recover(false, message).unwrap().is_none());
        assert!(recover(true, message).is_err());
        let signature = ml_dsa_87::sign(&key.signing_key, message, signatures::COMMON_RELEASE_CONTEXT, [0; 32]).unwrap();
        let mut original = [message, signature.as_slice()].concat();
        retain_once(dir.path(), &name, &original).unwrap();
        assert!(recover(false, message).is_err());
        assert!(recover(true, b"changed-role-obligation").is_err());
        assert_eq!(recover(true, message).unwrap().unwrap(), signature.as_slice());
        *original.last_mut().unwrap() ^= 1;
        std::fs::write(dir.path().join(&name), original).unwrap();
        assert!(recover(true, message).is_err());
    }

    #[test]
    fn role_journal_is_scoped_to_original_assignment_round_seat_and_operational_key() {
        let a = Hash64::from_bytes([1; 64]);
        let b = Hash64::from_bytes([2; 64]);
        let k = [3; 2592];
        let id = binding(a, b, 1, &k, false);
        assert_ne!(id, binding(a, b, 1, &k, true));
        assert_ne!(id, binding(b, b, 1, &k, false));
        assert_ne!(id, binding(a, a, 1, &k, false));
        assert_ne!(id, binding(a, b, 2, &k, false));
        assert_ne!(id, binding(a, b, 1, &[4; 2592], false));
    }
}
