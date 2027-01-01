//! Signed share-release preimages in a lifecycle transaction of the published
//! batch block. Qualification, signatures and acceptance timing are verified
//! independently by the reader of that block's branch.
pub mod common_conflict;

use super::{
    Tb1Field,
    releases::{Tb1HolderRelease, Tb1ReleaseContext},
    signatures::release_message,
};
use crate::{block::Block, subnets::SUBNETWORK_ID_PALW_LIFECYCLE};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature;

pub(super) const TAG: &[u8; 8] = b"TB1REL01";
pub(super) const SIGNATURE_BYTES: usize = crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN;
const SHARE_BYTES: usize = 4 + 66;
const FIXED_RELEASE_FIELDS: usize = 64 + 64 + 4 + 4;
/// Largest individual common-duty release, with the four qualified dealer shares.
pub const MAX_SUCCESSOR_PACKET_BYTES: usize = 4 + 64 + FIXED_RELEASE_FIELDS + 4 * SHARE_BYTES + SIGNATURE_BYTES;
const MIN_MESSAGE_BYTES: usize = 4 + 1 + FIXED_RELEASE_FIELDS;

pub struct PublishedRelease<'a> {
    pub row: Tb1HolderRelease<'a>,
    pub signature: &'a MLDSA87Signature,
}

pub struct RetainedRelease<'a, S = MLDSA87Signature> {
    context: Tb1ReleaseContext<'a>,
    holder_slot: usize,
    shares: Vec<(usize, Tb1Field)>,
    signature: S,
}

impl RetainedRelease<'_> {
    pub fn view(&self) -> PublishedRelease<'_> {
        PublishedRelease {
            row: Tb1HolderRelease { context: self.context, holder_slot: self.holder_slot, shares: &self.shares },
            signature: &self.signature,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReleaseBatchCarrierError {
    Missing,
    Multiple,
    Limit,
    Encoding,
}

pub fn encode_release_batch(
    rows: &[PublishedRelease<'_>],
    max_records: usize,
    max_message_bytes: usize,
) -> Result<Vec<u8>, ReleaseBatchCarrierError> {
    use ReleaseBatchCarrierError::{Encoding, Limit};
    if rows.is_empty() || rows.len() > max_records {
        return Err(Limit);
    }
    let mut payload = TAG.to_vec();
    payload.extend_from_slice(&u32::try_from(rows.len()).map_err(|_| Limit)?.to_be_bytes());
    for signed in rows {
        let message = release_message(&signed.row, max_message_bytes).ok_or(Encoding)?;
        payload.extend_from_slice(&u32::try_from(message.len()).map_err(|_| Limit)?.to_be_bytes());
        payload.extend_from_slice(&message);
        payload.extend_from_slice(signed.signature.as_slice());
    }
    Ok(payload)
}

pub fn release_batch_from_block(
    block: &Block,
    max_records: usize,
    max_message_bytes: usize,
) -> Result<Vec<RetainedRelease<'_>>, ReleaseBatchCarrierError> {
    use ReleaseBatchCarrierError::{Missing, Multiple};
    let mut carriers =
        block.transactions.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(TAG));
    let carrier = carriers.next().ok_or(Missing)?;
    if carriers.next().is_some() {
        return Err(Multiple);
    }
    decode_release_batch(&carrier.payload, max_records, max_message_bytes)
}

pub fn decode_release_batch(
    payload: &[u8],
    max_records: usize,
    max_message_bytes: usize,
) -> Result<Vec<RetainedRelease<'_>>, ReleaseBatchCarrierError> {
    use ReleaseBatchCarrierError::{Encoding, Limit};
    let mut bytes = payload.strip_prefix(TAG).ok_or(Encoding)?;
    let count = take_count(&mut bytes)?;
    if count == 0 || count > max_records || count > bytes.len() / (4 + MIN_MESSAGE_BYTES + SIGNATURE_BYTES) {
        return Err(Limit);
    }
    let mut rows = Vec::with_capacity(count);
    for _ in 0..count {
        let len = take_count(&mut bytes)?;
        if !(MIN_MESSAGE_BYTES..=max_message_bytes).contains(&len) {
            return Err(Limit);
        }
        let message = take_bytes(&mut bytes, len)?;
        let signature = MLDSA87Signature::new(*take(&mut bytes)?);
        rows.push(decode_release(message, signature)?);
    }
    if !bytes.is_empty() {
        return Err(Encoding);
    }
    Ok(rows)
}

/// Authenticate a single SCHEDULE row before retaining it as evidence or
/// combining it with the other selected seats.
pub fn schedule_release_row<'a>(
    prepared: &super::qualification::Tb1Qualification<'_>, freeze_id: crate::Hash64, seat: usize,
    packet: &'a [u8], max_message_bytes: usize,
) -> Option<RetainedRelease<'a>> {
    let length = packet.len().checked_sub(SIGNATURE_BYTES)?;
    if length > max_message_bytes || packet.len() > MAX_SUCCESSOR_PACKET_BYTES {return None;}
    let (message, sig) = packet.split_at(length);
    let signature = MLDSA87Signature::new(sig.try_into().ok()?);
    let release = decode_release(message, signature).ok()?;
    let signed = release.view();
    let key = prepared.roster().holder_keys.get(seat)?;
    if signed.row.holder_slot != seat || signed.row.context.freeze_id != freeze_id.as_bytes()
        || prepared.holder_release_message(&signed.row,key,max_message_bytes).ok()?.as_slice() != message
        || misaka_pq_auth::ml87::verify(key,message,super::signatures::RELEASE_CONTEXT,signed.signature).is_err() {
        return None;
    }
    Some(release)
}

/// Assemble the four-seat SCHEDULE publication in seat order. Acceptance and
/// certificate positions are determined later from the selected branch.
pub fn assemble_schedule_releases(
    prepared: &super::qualification::Tb1Qualification<'_>,
    freeze_id: crate::Hash64,
    packets: &[Option<&[u8]>; 4],
    limits: super::publication::PublicationLimits,
) -> Result<Vec<u8>, ReleaseBatchCarrierError> {
    use ReleaseBatchCarrierError::{Encoding, Limit};
    let roster = prepared.roster();
    let per_dealer = limits.matrix_cells.checked_div(prepared.dealers().len()).ok_or(Encoding)?;
    if roster.f != 1 || roster.holder_keys.len() != 4 || limits.records < 3 {
        return Err(Limit);
    }
    let mut releases = Vec::with_capacity(4);
    for (seat, packet) in packets.iter().enumerate() {
        let Some(packet) = packet else { continue };
        if let Some(release)=schedule_release_row(prepared,freeze_id,seat,packet,limits.message_bytes) {
            releases.push(release);
        }
    }
    // Prefer the complete set. With room for only three rows, a stale or
    // inconsistent fourth peer must not prevent a valid quorum publishing.
    let enough = |rows: &[PublishedRelease<'_>]| {
        (3..=limits.records).contains(&rows.len()) && (0..prepared.dealers().len()).all(|column| {
            let points: Vec<_> = rows.iter().map(|signed| super::Tb1DealerPoint {
                holder_slot: signed.row.holder_slot, value: signed.row.shares[column].1,
            }).collect();
            super::reconstruction::reconstruct_dealer(roster.coordinates, roster.f, &points, per_dealer).is_ok()
        })
    };
    let rows: Vec<_> = releases.iter().map(RetainedRelease::view).collect();
    if enough(&rows) {
        return encode_release_batch(&rows, limits.records, limits.message_bytes);
    }
    if releases.len() == 4 {
        for omitted in (0..4).rev() {
            let quorum: Vec<_> = releases.iter().enumerate().filter(|(seat, _)| *seat != omitted)
                .map(|(_, release)| release.view()).collect();
            if enough(&quorum) {
                return encode_release_batch(&quorum, limits.records, limits.message_bytes);
            }
        }
    }
    Err(Encoding)
}

pub const COMMON_BATCH_TAG: &[u8; 8] = b"TB1REL03";
fn batch_format(common: bool) -> (&'static [u8; 8], usize) {
    if common { (COMMON_BATCH_TAG, SIGNATURE_BYTES) } else { (SUCCESSOR_BATCH_TAG, 3309) }
}

pub const SUCCESSOR_BATCH_TAG: &[u8; 8] = b"TB1REL02";

/// Verify the complete, bounded batch from the selected publication block.
/// The native caller resolves the freeze, qualification, stability and acceptance
/// positions independently. Each row reference is its ordinal in this batch.
pub(super) fn successor_certificate_from_batch(
    block: &Block,
    source: &super::common_role::RoleSource,
    joint: &super::vss_public::successor_ready::JointReadyReceipt,
    purpose: super::rebootstrap::RecoveryPurpose,
    cut: &super::releases::Tb1ReleaseCut<'_>,
    limits: super::publication::PublicationLimits,
) -> std::io::Result<([u8; 64], super::releases::Tb1BeaconSeed)> {
    let rows = signed_successor_rows(block, limits, source.common_suite())?;
    let signed = release_views(block, &rows)?;
    super::releases::verify_successor_certificate(block.hash(), source, joint, purpose, cut, &signed, limits)
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "successor release batch failed certificate verification"))
}

impl RetainedRelease<'_, &'_ [u8]> {
    pub(crate) fn signed_at(&self, accepted_position: u64) -> super::releases::Tb1SignedRelease<'_, '_> {
        let row = Tb1HolderRelease { context: self.context, holder_slot: self.holder_slot, shares: &self.shares };
        super::releases::Tb1SignedRelease { row, accepted_position, signature: self.signature }
    }
}

pub(crate) fn signed_successor_rows(
    block: &Block, limits: super::publication::PublicationLimits, common: bool,
) -> std::io::Result<Vec<RetainedRelease<'_, &'_ [u8]>>> {
    use std::io;
    let bad = |msg| io::Error::new(io::ErrorKind::InvalidData, msg);
    let payload = successor_payload(&block.transactions, common).ok_or_else(|| bad("expected exactly one successor batch"))?;
    let rows = decode_successor_rows(payload, limits.records, limits.message_bytes, common)?;
    let marker = block.transactions.first().filter(|tx| tx.is_coinbase())
        .and_then(|tx| crate::coinbase::coinbase_payload_extra_data(&tx.payload))
        .and_then(crate::coinbase::palw_coinbase_marker);
    if marker != Some(successor_marker(payload)) {
        return Err(bad("successor batch differs from the coinbase commitment"));
    }
    Ok(rows)
}

fn release_views<'a>(
    block: &Block, rows: &'a [RetainedRelease<'a, &'a [u8]>],
) -> std::io::Result<std::collections::BTreeMap<usize, super::releases::Tb1SignedRelease<'a, 'a>>> {
    let accepted_position = super::publication::position(block.header.daa_score, block.header.blue_score, 2)?;
    Ok(rows.iter().enumerate().map(|(i, r)| (i, r.signed_at(accepted_position))).collect())
}

/// Replay may already have the authenticated selection. Permit only its
/// original certificate to reopen the marked batch. The native verifier
/// still checks the ancestor, body commitment, original clocks and shares.
pub(crate) fn direct_role_batch_turn(
    state: &crate::palw_state_v2::PalwChainStateV2, assignment: crate::Hash64, round: crate::Hash64,
    freeze: crate::Hash64, certificate: crate::Hash64, txs: &[crate::tx::Transaction],
) -> std::io::Result<bool> {
    let row = state.tb1_stage_reservation(assignment)?.ok_or(std::io::ErrorKind::InvalidData)?;
    if row.assignment != assignment || state.tb1_initial_capacity_start(&row)?.is_none()
        || round != super::vss_public::successor_ready::common_round_ref(assignment, super::rebootstrap::RecoveryPurpose::Role)
        || !single_lifecycle(txs)
    {
        return Ok(false);
    }
    Ok(state.tb1_common_role_assignment(round)?.is_none_or(|result| {
        result.block == certificate && result.freeze == freeze && result.round == round
    }))
}

/// Reconstruct the independent ROLE seed with the same signature and polynomial checks as EXEC/PANEL.
/// The native caller verifies the selected ancestry and stability of the candidate freeze.
pub fn verified_role_seed_at_parent(
    params:&crate::config::params::Params, native:&dyn crate::api::ConsensusApi,
    state:&crate::palw_state_v2::PalwChainStateV2,
    batch: &Block, source: &super::common_role::RoleSource,
    freeze: &super::common_role::CommonRoleFreeze, closed: &crate::header::Header, stable: &crate::header::Header,
    certificate: &crate::header::Header, max_mass: usize,
) -> std::io::Result<super::releases::Tb1BeaconSeed> {
    use super::common_role::handover::generation::edge_contract::anchor::role_lock;
    // Recheck the literal ancestral body, not just the template or its
    // marker. This also covers selection replay from a different parent.
    if params.palw_tb1_carriage.is_some_and(|r| r.per_edge())
        && state.tb1_common_direct_start()?.is_some_and(|s| s.assignment == source.plan_id())
        && !direct_role_batch_turn(state, source.plan_id(), source.round(), freeze.id(), certificate.hash, &batch.transactions)?
    {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid direct ROLE batch turn"));
    }
    if role_lock::applies(params,state,source)? {
        let opened=role_lock::reopen(params,state,native,source,freeze)?;
        return verify_role_batch(batch,source,&opened.0,freeze,closed,stable,certificate,max_mass);
    }
    let scores=source.schedule().vss_and_freeze_blue;
    let span=scores[4].checked_sub(scores[0]).ok_or(std::io::ErrorKind::InvalidData)?;
    let ready=source.read_ready(native, freeze.parent, freeze.ready_cut, span)?;
    verified_role_seed(batch,source,&ready,freeze,closed,stable,certificate,max_mass)
}

pub fn verified_role_seed(
    batch: &Block, source: &super::common_role::RoleSource, ready: &super::vss_public::successor_ready::SuccessorReadyCut,
    freeze: &super::common_role::CommonRoleFreeze, closed: &crate::header::Header, stable: &crate::header::Header,
    certificate: &crate::header::Header, max_mass: usize,
) -> std::io::Result<super::releases::Tb1BeaconSeed> {
    if ready.round != source.round() || closed.blue_score != source.schedule().vss_and_freeze_blue[5] {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    verify_role_batch(batch,source,ready,freeze,closed,stable,certificate,max_mass)
}

// Release signatures and exposure remain assignment-scoped. The qualified
// transcript digest inside every release binds its original VSS round.
fn verify_role_batch(
    batch: &Block, source: &super::common_role::RoleSource, ready: &super::vss_public::successor_ready::SuccessorReadyCut,
    freeze: &super::common_role::CommonRoleFreeze, closed: &crate::header::Header, stable: &crate::header::Header,
    certificate: &crate::header::Header, max_mass: usize,
) -> std::io::Result<super::releases::Tb1BeaconSeed> {
    use super::{publication::{PublicationLimits, daa_start, position}, releases::Tb1ReleaseCut};
    use std::io;
    let invalid = |why| io::Error::new(io::ErrorKind::InvalidData, why);
    let schedule = source.schedule();
    if source.round() != freeze.round || ready.cut != freeze.ready_cut
        || super::common_role::qualification_root(ready).map_err(invalid)? != freeze.qual_root
        || closed.hash != freeze.block
    {
        return Err(invalid("ROLE release does not open the frozen qualification"));
    }
    let closed_at = position(closed.daa_score, closed.blue_score, 0)?;
    let stable_at = position(stable.daa_score, stable.blue_score, 1)?;
    let cut = Tb1ReleaseCut {
        context: Tb1ReleaseContext { round_ref: freeze.round.as_byte_slice(), qual_root: freeze.qual_root.as_bytes(), freeze_id: freeze.id().as_bytes() },
        closed_at, stable_at,
        release_from: daa_start(schedule.release_from_daa)?.max(stable_at.checked_add(1).ok_or_else(|| invalid("ROLE position overflow"))?),
        deadline_exclusive: daa_start(schedule.deadline_exclusive_daa)?,
        certificate_at: position(certificate.daa_score, certificate.blue_score, 3)?,
    };
    let qualified: Vec<_> = ready.qualified_dealers().collect();
    let cells = super::reconstruction::matrix_cells(1, 1, 4).map_err(|_| invalid("invalid ROLE matrix"))?;
    let limits = PublicationLimits { records: 4, message_bytes: max_mass, matrix_cells: cells * 4 };
    let rows = signed_successor_rows(batch, limits, source.common_suite())?;
    let signed = release_views(batch, &rows)?;
    let (_, seed) = super::releases::verify_release_roster(batch.hash(), source.round(), schedule, source, &cut, &qualified, &signed, limits)
        .map_err(|_| invalid("invalid independent ROLE release certificate"))?;
    Ok(seed)
}

/// Original schedule, qualification and authority reconstructed from one selected state.
pub(super) struct SelectedRelease {
    pub source: super::common_role::RoleSource,
    pub round_ref: crate::Hash64,
    pub qual_root: [u8; 64],
    pub freeze_id: [u8; 64],
    pub qualified: Vec<usize>,
}

pub(super) fn selected_release(state: &crate::palw_state_v2::PalwChainStateV2, purpose: super::rebootstrap::RecoveryPurpose,
    close: crate::Hash64) -> std::io::Result<SelectedRelease> {
    resolve_release(state, purpose, close, true)
}

/// Evidence may arrive after publication or the release deadline. Resolve its
/// original qualification while the service lot is still liable.
fn resolve_release(state: &crate::palw_state_v2::PalwChainStateV2, purpose: super::rebootstrap::RecoveryPurpose,
    close: crate::Hash64, for_publication: bool) -> std::io::Result<SelectedRelease> {
    use super::{freeze::Tb1MiningPurpose, rebootstrap::RecoveryPurpose};
    use std::io;
    let bad = |msg| io::Error::new(io::ErrorKind::InvalidData, msg);
    let point = state.last_point().ok_or_else(|| bad("missing selected state"))?;
    let source = if matches!(purpose, RecoveryPurpose::Role) {
        super::common_role::RoleSource::selected(state)?
    } else {
        let exec_close = if matches!(purpose, RecoveryPurpose::Exec) { close } else {
            state.tb1_panel_close(close).ok_or_else(|| bad("missing PANEL close"))?.exec_close()
        };
        let prep = state.tb1_exec_close_receipt(exec_close).and_then(|r| r.preparation_for(exec_close))
            .ok_or_else(|| bad("missing mining PREPARED reference"))?;
        let rounds = state.tb1_prepared_mining_pair(prep, point.block)?.ok_or_else(|| bad("missing mining PREPARED pair"))?;
        super::common_role::RoleSource::for_schedule(state, crate::Hash64::from_bytes(rounds.exec().schedule_id))?
    }.ok_or_else(|| bad("missing original successor keys"))?;
    let index = purpose.ordinal() as usize;
    let schedule = &source.plan().rounds[index];
    let round_ref = source.round_for(purpose);
    let event = !matches!(purpose, RecoveryPurpose::Role) && state.tb1_event_service(source.plan_id())?;
    if for_publication && (point.daa_score >= schedule.deadline_exclusive_daa || (!event && point.daa_score < schedule.release_from_daa)) {
        return Err(bad("successor release outside the published interval"));
    }
    let (qual_root, freeze_id, qualified) = if matches!(purpose, RecoveryPurpose::Role) {
        let frozen = state.tb1_common_role_freeze(round_ref)?.ok_or_else(|| bad("missing selected ROLE freeze"))?;
        if frozen.block != close || frozen.round != round_ref || frozen.terms.policy_root() != schedule.freeze_policy
            || frozen.qualified_dealer_mask > 15 || frozen.qualified_dealer_mask.count_ones() < 3
            || state.tb1_common_role_assignment(round_ref)?.is_some()
        { return Err(bad("different, incomplete or consumed ROLE freeze")); }
        let qualified: Vec<usize> = (0..4).filter(|&dealer| frozen.qualified_dealer_mask & (1u8 << dealer) != 0).collect();
        (frozen.qual_root.as_bytes(), frozen.id().as_bytes(), qualified)
    } else {
        let joint = source.joint_ready(state)?.ok_or_else(|| bad("missing joint Ready"))?;
        let (exec_close, panel) = match purpose {
            RecoveryPurpose::Exec => {
                if for_publication && state.tb1_exec_certificate(close).is_some() { return Err(bad("EXEC already has a certificate")); }
                (close, None)
            }
            RecoveryPurpose::Panel => {
                if for_publication && state.tb1_panel_certificate(close).is_some() { return Err(bad("PANEL already has a certificate")); }
                let receipt = state.tb1_panel_close(close).ok_or_else(|| bad("missing selected PANEL close"))?;
                if receipt.block != close { return Err(bad("wrong PANEL close")); }
                (receipt.exec_close(), Some(receipt))
            }
            RecoveryPurpose::Role => unreachable!("mining branch excludes ROLE"),
        };
        let receipt = state.tb1_exec_close_receipt(exec_close).ok_or_else(|| bad("missing selected EXEC close"))?;
        let prep = receipt.preparation_for(exec_close).ok_or_else(|| bad("wrong EXEC close"))?;
        let pair = state.tb1_prepared_mining_pair(prep, point.block)?.ok_or_else(|| bad("missing retained PREPARED pair"))?;
        let (round, root, freeze, expected_purpose) = match panel {
            Some(p) => (pair.panel(), pair.panel_qual(), p.closure().commitment(p.parent), Tb1MiningPurpose::Panel),
            None => (pair.exec(), pair.exec_qual(), receipt.freeze_id, Tb1MiningPurpose::Exec),
        };
        let qualified: Vec<_> = joint.rounds[index].qualified_ends().map(|(dealer, _)| dealer).collect();
        match &source {
            super::common_role::RoleSource::Common(epoch) => {
                if joint.block != prep || state.tb1_common_preparation_assignment(prep) != Some(epoch.assignment) {
                    return Err(bad("common PREPARED differs from its retained Ready cut"));
                }
            }
            super::common_role::RoleSource::Legacy(_) => {
                let (exec, panel) = state.tb1_exec_panel_preparation(prep, point.block)
                    .ok_or_else(|| bad("missing historical prepared roster"))?;
                let prepared = if matches!(purpose, RecoveryPurpose::Exec) { exec } else { panel };
                if qualified.as_slice() != prepared.qualification().dealers() {
                    return Err(bad("historical release differs from the prepared dealer set"));
                }
            }
        }
        if round.purpose != expected_purpose || round.schedule_id != source.plan_id().as_bytes()
            || round.roster_root != source.plan().roster.as_bytes() || round.role_epoch != source.epoch_number()
            || round.logical_round != purpose.ordinal() || round.close_blue_score != schedule.vss_and_freeze_blue[5]
            || round.release_from_daa != schedule.release_from_daa || round.deadline_exclusive_daa != schedule.deadline_exclusive_daa
        {
            return Err(bad("release differs from the successor schedule, window or qualification"));
        }
        (root, freeze, qualified)
    };
    Ok(SelectedRelease { source, round_ref, qual_root, freeze_id, qualified })
}

fn checked_successor_row(source: &super::common_role::RoleSource, context: Tb1ReleaseContext<'_>,
    qualified: &[usize], packet: &[u8]) -> std::io::Result<(usize, usize, Vec<(usize, Tb1Field)>)> {
    let bad = |msg| std::io::Error::new(std::io::ErrorKind::InvalidData, msg);
    let common = source.common_suite();
    let (_, signature_bytes) = batch_format(common);
    let msg_len = packet.len().checked_sub(signature_bytes).ok_or_else(|| bad("short successor signature"))?;
    if msg_len > 4 + 64 + FIXED_RELEASE_FIELDS + 4 * SHARE_BYTES { return Err(bad("oversized holder packet")); }
    let (message, signature) = packet.split_at(msg_len);
    let decoded = decode_release(message, signature).map_err(|_| bad("invalid release message"))?;
    let row = Tb1HolderRelease { context: decoded.context, holder_slot: decoded.holder_slot, shares: &decoded.shares };
    if !super::releases::roster_signature_matches(source.release_key(row.holder_slot), common, context, qualified, row, signature, msg_len) {
        return Err(bad("incorrect successor holder release"));
    }
    Ok((decoded.holder_slot, msg_len, decoded.shares))
}

/// The balance, Court turn and selected short-freeze authority of a KEY05 release
/// belong to the parent of the mined batch, even if the certificate is prepared much later.
pub fn event_release_source_permits(native: &dyn crate::api::ConsensusApi, batch: &crate::header::Header,
    assignment: crate::Hash64, purpose: super::rebootstrap::RecoveryPurpose, close: crate::Hash64) -> std::io::Result<bool> {
    use std::io::{Error, ErrorKind};
    if matches!(purpose, super::rebootstrap::RecoveryPurpose::Role) || crate::hashing::header::hash(batch) != batch.hash {
        return Ok(false);
    }
    let parent = native.get_selected_parent_hash(batch.hash).map_err(Error::other)?;
    let round = super::vss_public::successor_ready::common_round_ref(assignment, purpose);
    let mut answer = None;
    native.palw_gc2_read_parent_state_v1(batch.hash, batch.hash, &mut |source| {
        if answer.is_some() || source.last_point().is_none_or(|p| p.block != parent) {
            return Err(Error::new(ErrorKind::InvalidData, "wrong selected parent for TB1 release batch"));
        }
        answer = Some(source.tb1_event_service(assignment)?
            && source.tb1_short_freeze(round)?.is_some_and(|[_, accepted_close, _]| accepted_close == close)
            && source.tb1_service_permits_at(assignment, purpose, super::split_windows::Service::Release,
                batch.blue_score, batch.daa_score)?);
        Ok(())
    })?;
    answer.ok_or_else(|| ErrorKind::WouldBlock.into())
}

pub fn release_source_permits(native: &dyn crate::api::ConsensusApi, state: &crate::palw_state_v2::PalwChainStateV2,
    purpose: super::rebootstrap::RecoveryPurpose, close: crate::Hash64, batch: &crate::header::Header) -> std::io::Result<bool> {
    let release = selected_release(state, purpose, close)?;
    let assignment = release.source.plan_id();
    if !matches!(purpose, super::rebootstrap::RecoveryPurpose::Role) && state.tb1_event_service(assignment)? {
        return event_release_source_permits(native, batch, assignment, purpose, close);
    }
    if purpose == super::rebootstrap::RecoveryPurpose::Role
        && let Some(row) = state.tb1_stage_reservation(assignment)?
        && state.tb1_initial_capacity_start(&row)?.is_some()
    {
        // A marker alone does not prove that this paid source occupied
        // its own turn. Reopen the same body before reusing its payment.
        let body = native.get_block(batch.hash).map_err(std::io::Error::other)?;
        let Some(payload) = successor_payload(&body.transactions, true) else { return Ok(false) };
        if !single_lifecycle(&body.transactions) || !matches_common_batch(&body, batch.hash, payload) {
            return Ok(false);
        }
    }
    state.tb1_service_permits_at(assignment, purpose, super::split_windows::Service::Release, batch.blue_score, batch.daa_score)
}

/// Preserve the legacy parent clock. Event and selected receipt contracts
/// charge the live virtual child of this same state, including ROLE for v2.
pub fn worker_service_point(params: &crate::config::params::Params, state: &crate::palw_state_v2::PalwChainStateV2,
    purpose: super::rebootstrap::RecoveryPurpose, close: crate::Hash64, virtual_parent: crate::Hash64, virtual_blue: u64, virtual_daa: u64) -> std::io::Result<(u64, u64)> {
    let point = state.last_point().ok_or(std::io::ErrorKind::WouldBlock)?;
    let receipt = params.palw_tb1_generation.is_some_and(|r| r.receipt_calendar)
        && super::common_role::handover::generation::receipt::active(params, state, selected_release(state, purpose, close)?.source.plan_id())?;
    if receipt || !matches!(purpose, super::rebootstrap::RecoveryPurpose::Role)
        && state.tb1_event_service(selected_release(state, purpose, close)?.source.plan_id())? {
        if receipt && virtual_parent != point.block || virtual_daa < point.daa_score || virtual_blue <= point.blue_score {
            return Err(std::io::ErrorKind::WouldBlock.into());
        }
        Ok((virtual_blue, virtual_daa))
    } else { Ok((point.blue_score.checked_add(1).ok_or(std::io::ErrorKind::InvalidData)?, point.daa_score)) }
}

/// Verify a peer's individual common-duty share against the same closed state as batch assembly.
pub fn verify_common_share(params: &crate::config::params::Params, state: &crate::palw_state_v2::PalwChainStateV2,
    assignment: crate::Hash64, purpose: super::rebootstrap::RecoveryPurpose, close: crate::Hash64,
    seat: usize, packet: &[u8]) -> std::io::Result<()> {
    let SelectedRelease { source, round_ref, qual_root, freeze_id, qualified } = selected_release(state, purpose, close)?;
    if !source.common_suite() || source.plan_id() != assignment {
        return Err(std::io::Error::other("common release assignment differs"));
    }
    super::short_freeze::ReleaseAuthority::at_close(params, state, &source, purpose, close, crate::Hash64::from_bytes(freeze_id))?;
    let ctx = Tb1ReleaseContext { round_ref: round_ref.as_byte_slice(), qual_root, freeze_id };
    if checked_successor_row(&source, ctx, &qualified, packet)?.0 != seat {
        return Err(std::io::Error::other("common release seat differs"));
    }
    Ok(())
}

/// Construct a batch for publication at the selected signing point.
pub fn assemble_successor_batch(
    params: &crate::config::params::Params, state: &crate::palw_state_v2::PalwChainStateV2, purpose: super::rebootstrap::RecoveryPurpose, close: crate::Hash64,
    packets: &[Vec<u8>],
) -> std::io::Result<Vec<u8>> {
    let daa = state.last_point().ok_or_else(|| std::io::Error::other("missing TB1 signing point"))?.daa_score;
    assemble_successor_batch_at(params, state, purpose, close, packets, super::split_windows::Service::Release, daa)
}

/// Reconstruct the batch while charging the action currently being prepared.
/// A certificate references an earlier release whose own block clock is checked separately.
pub fn assemble_successor_batch_at(
    params: &crate::config::params::Params, state: &crate::palw_state_v2::PalwChainStateV2, purpose: super::rebootstrap::RecoveryPurpose, close: crate::Hash64,
    packets: &[Vec<u8>], service: super::split_windows::Service, daa: u64,
) -> std::io::Result<Vec<u8>> {
    let blue = state.last_point().and_then(|p| p.blue_score.checked_add(1))
        .ok_or_else(|| std::io::Error::other("missing next TB1 service point"))?;
    assemble_successor_batch_at_point(params, state, purpose, close, packets, service, blue, daa)
}

pub fn assemble_successor_batch_at_point(
    params: &crate::config::params::Params, state: &crate::palw_state_v2::PalwChainStateV2,
    purpose: super::rebootstrap::RecoveryPurpose, close: crate::Hash64, packets: &[Vec<u8>],
    service: super::split_windows::Service, blue: u64, daa: u64,
) -> std::io::Result<Vec<u8>> {
    let selected = selected_release(state, purpose, close)?;
    if !super::common_role::handover::generation::receipt::permits(params, state, selected.source.plan_id(), purpose, service, blue, daa)?
        || !state.tb1_service_permits_at(selected.source.plan_id(), purpose, service, blue, daa)?
    {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "TB1 carrier outside its signed service window"));
    }
    authenticated_batch(params, state, purpose, close, selected, packets)
}

/// Independently reconstruct the exact KEY05 batch in the funding client's committed source opening.
/// The live worker preflight prices its candidate, then consensus prices the mined body at its own parent.
pub fn authenticate_event_batch(params: &crate::config::params::Params, state: &crate::palw_state_v2::PalwChainStateV2,
    purpose: super::rebootstrap::RecoveryPurpose, close: crate::Hash64, packets: &[Vec<u8>], payload: &[u8]) -> std::io::Result<()> {
    let selected = selected_release(state, purpose, close)?;
    if matches!(purpose, super::rebootstrap::RecoveryPurpose::Role) || !state.tb1_event_service(selected.source.plan_id())? {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    if authenticated_batch(params, state, purpose, close, selected, packets)? != payload {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "node substituted the original TB1 release packets"));
    }
    Ok(())
}

fn authenticated_batch(params: &crate::config::params::Params, state: &crate::palw_state_v2::PalwChainStateV2,
    purpose: super::rebootstrap::RecoveryPurpose, close: crate::Hash64, selected: SelectedRelease,
    packets: &[Vec<u8>]) -> std::io::Result<Vec<u8>> {
    let bad = |msg| std::io::Error::new(std::io::ErrorKind::InvalidData, msg);
    if !(3..=4).contains(&packets.len()) { return Err(bad("expected three or four distinct holder packets")); }
    let SelectedRelease { source, round_ref, qual_root, freeze_id, qualified } = selected;
    super::short_freeze::ReleaseAuthority::at_close(params, state, &source, purpose, close, crate::Hash64::from_bytes(freeze_id))?;
    let common = source.common_suite();
    let (tag, _) = batch_format(common);
    let context = Tb1ReleaseContext { round_ref: round_ref.as_byte_slice(), qual_root, freeze_id };
    let mut holders = std::collections::BTreeMap::new();
    for packet in packets {
        let (seat, length, shares) = checked_successor_row(&source, context, &qualified, packet)?;
        if holders.insert(seat, (length, packet, shares)).is_some() {
            return Err(bad("duplicate successor holder release"));
        }
    }
    let coordinates = super::bootstrap::Tb1BootstrapPlan::coordinates();
    let cells = super::reconstruction::matrix_cells(1, holders.len() - 3, holders.len())
        .map_err(|_| bad("invalid successor matrix dimensions"))?;
    for column in 0..qualified.len() {
        let points: Vec<_> = holders.iter().map(|(&holder_slot, (_, _, shares))| {
            super::Tb1DealerPoint { holder_slot, value: shares[column].1 }
        }).collect();
        super::reconstruction::reconstruct_dealer(&coordinates, 1, &points, cells)
            .map_err(|_| bad("holder releases do not reconstruct a qualified dealer"))?;
    }
    let mut payload = tag.to_vec();
    payload.extend_from_slice(&(holders.len() as u32).to_be_bytes());
    for (length, packet, _) in holders.into_values() {
        payload.extend_from_slice(&(length as u32).to_be_bytes());
        payload.extend_from_slice(packet);
    }
    Ok(payload)
}

fn successor_payload(transactions: &[crate::tx::Transaction], common: bool) -> Option<&[u8]> {
    let mut carriers = transactions.iter()
        .filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE)
        .filter(|tx| tx.payload.starts_with(SUCCESSOR_BATCH_TAG) || tx.payload.starts_with(TAG)
            || (common && tx.payload.starts_with(COMMON_BATCH_TAG)));
    let payload = &carriers.next()?.payload;
    (payload.starts_with(batch_format(common).0) && carriers.next().is_none()).then_some(payload.as_slice())
}

fn successor_marker(payload: &[u8]) -> [u8; 64] {
    use sha3::{Digest, Sha3_512};
    Sha3_512::new().chain_update(b"MISAKA/TB1/testnet12/release-batch/v1").chain_update(payload).finalize().into()
}

/// Match the previously authenticated common-duty packet to the body and coinbase of its mined block.
pub fn matches_common_batch(block: &Block, expected_hash: crate::Hash64, canonical_payload: &[u8]) -> bool {
    if super::verify_accepted_body(block, expected_hash).is_err()
        || successor_payload(&block.transactions, true) != Some(canonical_payload) {
        return false;
    }
    let marker = block.transactions.first().filter(|tx| tx.is_coinbase())
        .and_then(|tx| crate::coinbase::coinbase_payload_extra_data(&tx.payload))
        .and_then(crate::coinbase::palw_coinbase_marker);
    marker == Some(successor_marker(canonical_payload))
}

/// Open the canonical individual packets in a mined common-duty batch for
/// authentication against the original round, independently of the local quorum.
pub fn common_batch_packets(payload: &[u8]) -> std::io::Result<Vec<Vec<u8>>> {
    let rows = decode_successor_rows(payload, 4, 12 + 4 * (4 + MAX_SUCCESSOR_PACKET_BYTES), true)?;
    if rows.len() < 3 { return Err(std::io::Error::other("common batch lacks a quorum")); }
    rows.into_iter().map(|row| {
        let body = Tb1HolderRelease { context: row.context, holder_slot: row.holder_slot, shares: &row.shares };
        let mut packet = release_message(&body, MAX_SUCCESSOR_PACKET_BYTES)
            .ok_or_else(|| std::io::Error::other("invalid common release message"))?;
        packet.extend_from_slice(row.signature);
        Ok(packet)
    }).collect()
}

/// Physical capacity is reserved at the header of the block carrying a TB1 service.
/// The later acceptance of its fee transaction has its own receipt and cannot move this reservation.
pub fn has_timed_service(transactions: &[crate::tx::Transaction]) -> bool {
    transactions.iter().any(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.first_chunk::<8>().is_some_and(|tag| {
        matches!(tag, b"TB1REL03" | b"TB1SFR01" | b"TB1CRT01" | b"TB1PCF01" | b"TB1CRA01" | b"TB1HCR01")
    }))
}

/// Identify only EXEC/PANEL packets owned by the newly signed KEY05 contract.
pub fn event_service(state: &crate::palw_state_v2::PalwChainStateV2, tx: &crate::tx::Transaction)
    -> std::io::Result<Option<(crate::Hash64, super::rebootstrap::RecoveryPurpose, super::split_windows::Service)>> {
    use super::{rebootstrap::RecoveryPurpose, split_windows::Service, vss_public::successor_ready::common_round_ref};
    use crate::Hash64;
    if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE { return Ok(None); }
    let Some((tag, data)) = tx.payload.split_first_chunk::<8>() else { return Ok(None) };
    let (assignment, purpose, service) = match tag {
        b"TB1SFR01" if tx.payload.len() == super::short_freeze::CERTIFICATE_BYTES => {
            let Some(&purpose) = RecoveryPurpose::ORDERED.get(usize::from(data[192])) else { return Ok(None) };
            (Hash64::from_bytes(data[128..192].try_into().unwrap()), purpose, Service::ShortFreeze)
        }
        b"TB1CRT01" | b"TB1PCF01" if data.len() == 128 => {
            let close = Hash64::from_bytes(data[..64].try_into().unwrap());
            let (exec, purpose) = if tag == super::publication::EXEC_CERTIFICATE_TAG { (close, RecoveryPurpose::Exec) }
                else if let Some(panel) = state.tb1_panel_close(close) { (panel.exec_close(), RecoveryPurpose::Panel) } else { return Ok(None) };
            let Some(prep) = state.tb1_exec_close_receipt(exec).and_then(|r| r.preparation_for(exec)) else { return Ok(None) };
            let Some(id) = state.tb1_common_preparation_assignment(prep) else { return Ok(None) };
            (id, purpose, Service::Certificate)
        }
        b"TB1REL03" => {
            let Ok(rows) = decode_successor_rows(&tx.payload, 4, tx.payload.len(), true) else { return Ok(None) };
            for id in state.tb1_open_stage_assignments()? {
                for purpose in [RecoveryPurpose::Exec, RecoveryPurpose::Panel] {
                    let round = common_round_ref(id, purpose);
                    if rows.iter().any(|row| row.context.round_ref == round.as_byte_slice()) && state.tb1_event_service(id)? {
                        return Ok(Some((id, purpose, Service::Release)));
                    }
                }
            }
            return Ok(None);
        }
        _ => return Ok(None),
    };
    Ok((purpose != RecoveryPurpose::Role && state.tb1_event_service(assignment)?).then_some((assignment, purpose, service)))
}

fn single_lifecycle(txs: &[crate::tx::Transaction]) -> bool {
    txs.iter().filter(|t| t.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE).take(2).count() == 1
}

pub fn source_windows_permit(
    params: &crate::config::params::Params, state: &crate::palw_state_v2::PalwChainStateV2,
    txs: &[crate::tx::Transaction], blue: u64, daa: u64,
    mut fits: impl FnMut(&crate::tx::Transaction, &crate::palw_native_carriage_v22::NativeCarrierEnvelopeV22,
        crate::Hash64, super::rebootstrap::RecoveryPurpose, super::split_windows::Service) -> std::io::Result<bool>,
) -> std::io::Result<bool> {
    use super::{rebootstrap::RecoveryPurpose, split_windows::Service, vss_public::successor_ready::common_round_ref};
    use crate::Hash64;
    use super::common_role::handover::generation::receipt;
    let mut reservations = Vec::new();
    let mut direct = None;
    for assignment in state.tb1_open_stage_assignments()? {
        let reservation = state.tb1_stage_reservation(assignment)?.ok_or_else(|| std::io::Error::other("missing indexed TB1 reservation"))?;
        if state.tb1_initial_capacity_start(&reservation)?.is_some() {
            if reservation.assignment != assignment || direct.replace(assignment).is_some() {
                return Err(std::io::Error::other("ambiguous W12 ROLE reservation"));
            }
        }
        if reservation.event_linked() || reservation.split_windows()?.is_some()
            || receipt::active(params, state, assignment)? || direct == Some(assignment)
        {
            reservations.push((assignment, reservation.event_linked()));
        }
    }
    if reservations.is_empty() { return Ok(true); }
    let mut in_budget = |tx: &crate::tx::Transaction, assignment, purpose, service| -> std::io::Result<bool> {
        if purpose == RecoveryPurpose::Role {
            // The direct owner's marked release and unmarked short, CRA
            // and HCR carriers have distinct turns, including on retries.
            return Ok(direct != Some(assignment) || single_lifecycle(txs));
        }
        if !reservations.iter().any(|&(id,event)| id == assignment && event) {
            return Ok(true);
        }
        // The opt-in service consumes the candidate's single shared PALW position. Older contracts
        // keep their normal packet rules. Ordinary transactions keep their separately measured share.
        if !single_lifecycle(txs) { return Ok(false); }
        let row = state.tb1_stage_reservation(assignment)?.ok_or_else(|| std::io::Error::other("missing event service reservation"))?;
        let Some(envelope) = row.event_carrier_envelope(purpose, service) else { return Ok(false) };
        fits(tx, &envelope, assignment, purpose, service)
    };
    for tx in txs.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE) {
        let Some((tag, data)) = tx.payload.split_first_chunk::<8>() else { continue };
        match tag {
            b"TB1REL03" => {
                // Non-canonical packets cannot open a paid release. The existing parser owns their handling.
                let Ok(rows) = decode_successor_rows(&tx.payload, 4, tx.payload.len(), true) else { continue };
                for &(assignment, event) in &reservations {
                    for purpose in RecoveryPurpose::ORDERED {
                        let round = common_round_ref(assignment, purpose);
                        if !rows.iter().any(|row| row.context.round_ref == round.as_byte_slice()) { continue; }
                        if !receipt::permits(params, state, assignment, purpose, Service::Release, blue, daa)?
                            || !state.tb1_service_permits_at(assignment, purpose, Service::Release, blue, daa)?
                            || !in_budget(tx, assignment, purpose, Service::Release)? { return Ok(false); }
                        if event && !matches!(purpose, RecoveryPurpose::Role) {
                            let Some([_, close, _]) = state.tb1_short_freeze(round)? else { return Ok(false); };
                            let Ok(packets) = common_batch_packets(&tx.payload) else { return Ok(false); };
                            if successor_payload(txs, true) != Some(tx.payload.as_slice()) { return Ok(false); }
                            match assemble_successor_batch_at_point(params, state, purpose, close, &packets, Service::Release, blue, daa) {
                                Ok(payload) if payload == tx.payload => (),
                                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => return Err(err),
                                _ => return Ok(false),
                            }
                        }
                    }
                }
            }
            b"TB1SFR01" if tx.payload.len() == super::short_freeze::CERTIFICATE_BYTES => {
                let assignment = Hash64::from_bytes(data[128..192].try_into().expect("fixed freeze envelope"));
                if let Some(&purpose) = RecoveryPurpose::ORDERED.get(usize::from(data[192]))
                    && (!receipt::permits(params, state, assignment, purpose, Service::ShortFreeze, blue, daa)?
                        || !state.tb1_service_permits_at(assignment, purpose, Service::ShortFreeze, blue, daa)?
                        || !in_budget(tx, assignment, purpose, Service::ShortFreeze)?) { return Ok(false); }
            }
            b"TB1CRT01" | b"TB1PCF01" if data.len() == 128 => {
                let close = Hash64::from_bytes(data[..64].try_into().expect("fixed certificate reference"));
                let (exec, purpose) = if tag == super::publication::EXEC_CERTIFICATE_TAG {
                    (close, RecoveryPurpose::Exec)
                } else {
                    let Some(panel) = state.tb1_panel_close(close) else { continue };
                    (panel.exec_close(), RecoveryPurpose::Panel)
                };
                let Some(prepared) = state.tb1_exec_close_receipt(exec).and_then(|receipt| receipt.preparation_for(exec)) else { continue };
                if let Some(assignment) = state.tb1_common_preparation_assignment(prepared)
                    && (!receipt::permits(params, state, assignment, purpose, Service::Certificate, blue, daa)?
                        || !state.tb1_service_permits_at(assignment, purpose, Service::Certificate, blue, daa)?
                        || !in_budget(tx, assignment, purpose, Service::Certificate)?) { return Ok(false); }
            }
            b"TB1CRA01" | b"TB1HCR01" => {
                let Some(source) = super::common_role::RoleSource::selected(state)? else { continue };
                let service = if tag == b"TB1HCR01" { Service::Handover } else { Service::Certificate };
                let id = source.plan_id();
                if !receipt::permits(params, state, id, RecoveryPurpose::Role, service, blue, daa)? { return Ok(false); }
                if direct == Some(id) {
                    if !single_lifecycle(txs)
                        || !state.tb1_service_permits_at(id, RecoveryPurpose::Role, service, blue, daa)? { return Ok(false); }
                } else if !state.tb1_split_permits(id, RecoveryPurpose::Role, service, daa)? {
                    return Ok(false);
                }
            }
            _ => (),
        }
    }
    Ok(true)
}

pub fn successor_batch_template_marker(transactions: &[crate::tx::Transaction], max_bytes: usize, common_active: bool) -> Option<[u8; 64]> {
    let common = common_active && transactions.iter().any(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(COMMON_BATCH_TAG));
    let payload = successor_payload(transactions, common)?;
    decode_successor_rows(payload, max_bytes / batch_format(common).1, max_bytes, common).ok()?;
    Some(successor_marker(payload))
}

fn decode_successor_rows(payload: &[u8], max_records: usize, max_bytes: usize, common: bool)
    -> std::io::Result<Vec<RetainedRelease<'_, &[u8]>>> {
    let (tag, signature_bytes) = batch_format(common);
    decode_bounded_rows(payload, max_records, max_bytes, tag, signature_bytes)
}

fn decode_bounded_rows<'a>(payload: &'a [u8], max_records: usize, max_bytes: usize, tag: &[u8; 8], signature_bytes: usize)
    -> std::io::Result<Vec<RetainedRelease<'a, &'a [u8]>>> {
    let bad = |msg| std::io::Error::new(std::io::ErrorKind::InvalidData, msg);
    let mut bytes = payload.strip_prefix(tag).ok_or_else(|| bad("wrong release suite"))?;
    let encoding = |_| bad("invalid successor release encoding");
    let count = take_count(&mut bytes).map_err(encoding)?;
    let min_row = 4 + 4 + 64 + FIXED_RELEASE_FIELDS + 3 * SHARE_BYTES + signature_bytes;
    if count == 0 || count > max_records || count > bytes.len() / min_row || payload.len() > max_bytes {
        return Err(bad("successor release batch exceeds its bound"));
    }
    let mut rows = Vec::with_capacity(count);
    for _ in 0..count {
        let len = take_count(&mut bytes).map_err(encoding)?;
        // RoundRef is 64 bytes. Three or four qualified dealers each add a slot and field.
        if !(4 + 64 + FIXED_RELEASE_FIELDS + 3 * SHARE_BYTES..=4 + 64 + FIXED_RELEASE_FIELDS + 4 * SHARE_BYTES).contains(&len) {
            return Err(bad("invalid successor release width"));
        }
        let message = take_bytes(&mut bytes, len).map_err(encoding)?;
        let signature = take_bytes(&mut bytes, signature_bytes).map_err(encoding)?;
        let row = decode_release(message, signature).map_err(encoding)?;
        if row.context.round_ref.len() != 64 || row.holder_slot >= 4 || !(3..=4).contains(&row.shares.len())
            || row.shares.iter().any(|(dealer, _)| *dealer >= 4)
        {
            return Err(bad("release row differs from successor roster dimensions"));
        }
        rows.push(row);
    }
    if !bytes.is_empty() {
        return Err(bad("trailing successor release bytes"));
    }
    Ok(rows)
}

fn decode_release<S>(mut message: &[u8], signature: S) -> Result<RetainedRelease<'_, S>, ReleaseBatchCarrierError> {
    use ReleaseBatchCarrierError::Encoding;
    let round_len = take_count(&mut message)?;
    if round_len == 0 {
        return Err(Encoding);
    }
    let round_ref = take_bytes(&mut message, round_len)?;
    let context = Tb1ReleaseContext { round_ref, qual_root: *take(&mut message)?, freeze_id: *take(&mut message)? };
    let holder_slot = take_count(&mut message)?;
    let count = take_count(&mut message)?;
    if count.checked_mul(SHARE_BYTES) != Some(message.len()) {
        return Err(Encoding);
    }
    let mut shares = Vec::with_capacity(count);
    for _ in 0..count {
        let slot = take_count(&mut message)?;
        if shares.last().is_some_and(|(prior, _)| *prior >= slot) {
            return Err(Encoding);
        }
        let value = Tb1Field::from_bytes(take(&mut message)?).ok_or(Encoding)?;
        shares.push((slot, value));
    }
    Ok(RetainedRelease { context, holder_slot, shares, signature })
}

fn take_count(input: &mut &[u8]) -> Result<usize, ReleaseBatchCarrierError> {
    usize::try_from(u32::from_be_bytes(*take(input)?)).map_err(|_| ReleaseBatchCarrierError::Limit)
}

fn take<'a, const N: usize>(input: &mut &'a [u8]) -> Result<&'a [u8; N], ReleaseBatchCarrierError> {
    let (field, tail) = input.split_first_chunk::<N>().ok_or(ReleaseBatchCarrierError::Encoding)?;
    *input = tail;
    Ok(field)
}

fn take_bytes<'a>(input: &mut &'a [u8], len: usize) -> Result<&'a [u8], ReleaseBatchCarrierError> {
    let (field, tail) = input.split_at_checked(len).ok_or(ReleaseBatchCarrierError::Encoding)?;
    *input = tail;
    Ok(field)
}

#[cfg(test)]
mod schedule_batch_tests {
    use super::*;
    use crate::palw_tb1::{bootstrap::Tb1BootstrapPlan, publication::PublicationLimits, qualification::{Tb1Qualification, Tb1Roster}};
    use libcrux_ml_dsa::ml_dsa_87;

    #[test]
    fn schedule_publisher_retains_valid_quorum_within_certificate_budget() {
        let coordinates = Tb1BootstrapPlan::coordinates();
        let keys = [1, 2, 3, 4].map(|n| ml_dsa_87::generate_key_pair([n; 32]));
        let public = keys.each_ref().map(|key| key.verification_key.clone());
        let prepared = Tb1Qualification { round_ref: &[17; 64], qual_root: [18; 64], preparation_deadline: 6,
            roster: Tb1Roster { coordinates: &coordinates, holder_keys: &public, f: 1 }, dealers: &[0, 1, 2] };
        let freeze = crate::Hash64::from_bytes([19; 64]);
        let context = Tb1ReleaseContext { round_ref: prepared.round_ref(), qual_root: prepared.root(), freeze_id: freeze.as_bytes() };
        let limits = PublicationLimits { records: 3, message_bytes: 2048, matrix_cells: 27 };
        let mut packets = keys.each_ref().into_iter().enumerate().map(|(seat, key)| {
            let y = coordinates[seat];
            let shares = [(0, y), (1, y), (2, y)];
            let row = Tb1HolderRelease { context, holder_slot: seat, shares: &shares };
            let mut packet = release_message(&row, limits.message_bytes).unwrap();
            let sig = ml_dsa_87::sign(&key.signing_key, &packet, crate::palw_tb1::signatures::RELEASE_CONTEXT, [0; 32]).unwrap();
            packet.extend_from_slice(sig.as_slice());
            packet
        }).collect::<Vec<_>>();
        let assemble = |packets: &[Vec<u8>], limits| assemble_schedule_releases(&prepared, freeze,
            &std::array::from_fn(|i| Some(packets[i].as_slice())), limits);
        let seats = |payload: &[u8]| decode_release_batch(payload, 4, 2048).unwrap().iter()
            .map(|release| release.view().row.holder_slot).collect::<Vec<_>>();
        assert_eq!(seats(&assemble(&packets, limits).unwrap()), [0, 1, 2]);
        assert!(assemble(&packets, PublicationLimits { matrix_cells: 26, ..limits }).is_err());
        packets[1].pop();
        assert_eq!(seats(&assemble(&packets, limits).unwrap()), [0, 2, 3]);
        packets[2].clear();
        assert!(assemble(&packets, limits).is_err());
    }
}
