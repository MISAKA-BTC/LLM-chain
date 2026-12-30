//! Authenticate the selected direct start or the original key-bound recovery (TB1RCV03).
//! The bootstrap manifest, original recovery ruleset and first schedule are
//! distinct from a CHO predecessor, generation rules and a new edge contract.
//! RFC 0006 §9.2 public G1 parameters are unadopted. Nothing here selects
//! them, authorizes signing, starts a service, or changes the original cuts.

use super::{accepted_once, stable};
use crate::{
    Hash, Hash64,
    acceptance_data::AcceptanceData,
    api::ConsensusApi,
    config::params::Params,
    palw_fork_choice_rule_e_leaf_v3::palw_committed_state_root_v2,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        common_rebootstrap::{self, CommonRecovery, KEY_BOUND_BODY_LEN, MAX_FUNDING_CARRIER_BYTES},
        direct::{StartReceipt, start_payload},
        rebootstrap::RecoveryPurpose,
        stage_capacity::Allocation,
        vss_public::successor_ready::{CommonVssEpoch, common_round_ref},
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
};
use std::io;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "missing or inconsistent selected TB1 initial recovery")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct SelectedInitial {
    pub genesis: Hash64,
    pub assignment: Hash64,
    pub generation: u64,
    pub bootstrap_plan: Hash64,
    pub stable_anchor: Hash64,
    pub recovery_ruleset: Hash,
    pub first_schedule: Hash64,
    pub policy: Hash64,
    pub reservation: Hash64,
    pub authority: Hash64,
    pub key_commitments: [Hash64; 4],
    pub recovery_block: Hash64,
    pub recovery_parent: Hash64,
    pub recovery_blue: u64,
    pub recovery_daa: u64,
    pub state_block: Hash64,
    pub state_blue: u64,
    pub state_daa: u64,
    pub state_root: Hash64,
}

/// Read a selected post-state. This alone identifies neither acceptance
/// by a child nor completion of the four subsequent owner key bindings.
pub fn selected(params: &Params, state: &PalwChainStateV2, assignment: Hash64) -> io::Result<SelectedInitial> {
    read(params, state, assignment).map(|(anchor, _, _)| anchor)
}

fn check_initial_only(state: &PalwChainStateV2, assignment: Hash64) -> io::Result<()> {
    let round = common_round_ref(assignment, RecoveryPurpose::Role);
    if assignment == Hash64::default()
        || state.tb1_initial_recovery()?.is_some()
        || state.tb1_current_common_handover()?.is_some()
        || state.tb1_common_handover(round)?.is_some()
        || state.tb1_generation_decision(assignment)?.is_some()
    {
        return Err(invalid());
    }
    Ok(())
}

fn read(params: &Params, state: &PalwChainStateV2, assignment: Hash64) -> io::Result<(SelectedInitial, CommonRecovery, Vec<u8>)> {
    let point = state.last_point().ok_or_else(invalid)?;
    check_initial_only(state, assignment)?;
    if params.palw_tb1_direct.is_some() || state.tb1_common_direct_start()?.is_some() {
        return Err(invalid());
    }
    let receipt = state.tb1_common_initial_recovery()?.ok_or_else(invalid)?;
    let terms = receipt.terms;
    let row = state.tb1_stage_reservation(assignment)?.ok_or_else(invalid)?;
    let policy = params
        .palw_tb1_stage_capacity_policy()
        .filter(|p| p.authenticated_handover && p.short_freeze)
        .ok_or_else(invalid)?;
    let duty = state
        .tb1_common_service_duty(assignment)
        .map_err(io::Error::other)?
        .ok_or_else(invalid)?;
    let keys = state.tb1_initial_successor_keys(assignment)?.ok_or_else(invalid)?;
    let certificate = state.tb1_cohort_certificate(assignment)?.ok_or_else(invalid)?;
    if terms.generation != 1
        || terms.assignment() != assignment
        || terms.genesis != params.genesis.hash
        || terms.predecessor == Hash64::default()
        || terms.predecessor == assignment
        || receipt.block == Hash64::default()
        || receipt.parent == Hash64::default()
        || receipt.block == receipt.parent
        || row.assignment != assignment
        || row.policy != policy.id()
        || row.accepted_blue > point.blue_score
        || row.accepted_daa > point.daa_score
        || (receipt.block == point.block) != (row.accepted_blue == point.blue_score)
        || (receipt.block == point.block && row.accepted_daa != point.daa_score)
        || duty.seats != terms.seats.map(|seat| (seat.operator, seat.bond))
        || duty.service_until_exclusive != terms.terms.service_until_exclusive
        || duty.evidence_until_exclusive != terms.terms.evidence_until_exclusive
        || duty.exposure_sompi != terms.terms.exposure_sompi
        || certificate.len() > MAX_FUNDING_CARRIER_BYTES
    {
        return Err(invalid());
    }
    // Verify the original bootstrap manifest and quorum at INCLUSION, not
    // the accepting child's DAA, the latest key opening, or today's tip.
    let (authority, packet) = common_rebootstrap::key_bound_signed_preview(&certificate, params, row.accepted_daa, row.accepted_blue)
        .map_err(|_| invalid())?;
    let body = borsh::to_vec(&(&terms, &keys))?;
    if packet.get(..KEY_BOUND_BODY_LEN) != Some(body.as_slice())
        || authority == Hash64::default()
        || state.tb1_cohort_authority(assignment)? != Some(authority)
    {
        return Err(invalid());
    }
    let anchor = SelectedInitial {
        genesis: terms.genesis,
        assignment,
        generation: terms.generation,
        bootstrap_plan: terms.predecessor,
        stable_anchor: terms.stable_anchor,
        recovery_ruleset: terms.ruleset,
        first_schedule: terms.terms.next_schedule,
        policy: row.policy,
        reservation: row.id(),
        authority,
        key_commitments: keys,
        recovery_block: receipt.block,
        recovery_parent: receipt.parent,
        recovery_blue: row.accepted_blue,
        recovery_daa: row.accepted_daa,
        state_block: point.block,
        state_blue: point.blue_score,
        state_daa: point.daa_score,
        state_root: state.state_root(),
    };
    Ok((anchor, terms, certificate))
}

pub(super) fn at<T>(native: &dyn ConsensusApi, tip: Hash64, block: Hash64, read: impl Fn(&PalwChainStateV2) -> io::Result<T>) -> io::Result<T> {
    let mut result = None;
    native.palw_tb1_read_schedule_state(tip, block, &mut |state| {
        if result.is_some() || state.last_point().is_none_or(|p| p.block != block) {
            return Err(invalid());
        }
        result = Some(read(state)?);
        Ok(())
    })?;
    result.ok_or_else(invalid)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct AcceptedInitial {
    pub selected: SelectedInitial,
    pub transaction_id: Hash64,
    pub signed_hash: Hash64,
    pub accepting_child: Hash64,
    pub accepting_blue: u64,
    pub accepting_daa: u64,
    pub parent_committed_root: Hash64,
    pub recovery_committed_root: Hash64,
    import_epoch: Option<u64>,
}

fn child_clock(source: (u64, u64), child: (u64, u64), tip: (u64, u64), child_is_tip: bool) -> bool {
    source.0 < child.0
        && source.1 <= child.1
        && if child_is_tip {
            child == tip
        } else {
            child.0 < tip.0 && child.1 <= tip.1
        }
}

// Native acceptance data supplies position and attribution. The header
// commits the sorted IDs (including the selected parent's coinbase).
pub(super) fn check_acceptance(
    data: &AcceptanceData,
    source: Hash64,
    index: u32,
    tx: Hash64,
    coinbase: Hash64,
    parent_root: Hash64,
    child_root: Hash64,
) -> io::Result<()> {
    let group = data.first().filter(|g| g.block_hash == source).ok_or_else(invalid)?;
    if index == 0
        || group
            .accepted_transactions
            .first()
            .is_none_or(|t| t.index_within_block != 0 || t.transaction_id != coinbase)
        || data.iter().skip(1).any(|g| g.block_hash == source)
        || !accepted_once(data, source, index, tx)
    {
        return Err(invalid());
    }
    let count = data
        .iter()
        .try_fold(0usize, |n, g| n.checked_add(g.accepted_transactions.len()))
        .ok_or_else(invalid)?;
    let bytes = count
        .checked_next_power_of_two()
        .and_then(|n| n.checked_mul(2 * size_of::<Option<Hash64>>()))
        .and_then(|n| n.checked_add(count.checked_mul(size_of::<Hash64>())?))
        .ok_or_else(invalid)?;
    let _lease = crate::palw_native_resource_v1::reserve_native_requests_v1(bytes as u64)
        .map_err(|reason| io::Error::other(reason.to_string()))?;
    let ids = data
        .iter()
        .flat_map(|g| g.accepted_transactions.iter().map(|t| t.transaction_id))
        .collect();
    if crate::merkle::chained_accepted_id_root(parent_root, ids) != child_root {
        return Err(invalid());
    }
    Ok(())
}

/// The historical funded selection comes from the native accepted transition
/// and its committed BMR1 duties. Never substitute a synthetic unspent view
/// or re-price that transition against today's UTXOs.
pub fn accepted(
    params: &Params,
    native: &dyn ConsensusApi,
    tip: Hash64,
    assignment: Hash64,
    child: Hash64,
) -> io::Result<AcceptedInitial> {
    accepted_at(super::View::Live, params, native, tip, assignment, child, tip)
}

/// Once G2 is selected the live tip no longer describes a G1-only state.
/// Reopen G1 at its actual first child under the current tip's history guard.
pub(super) fn check_origin(
    view: super::View<'_>,
    params: &Params,
    native: &dyn ConsensusApi,
    tip: Hash64,
    assignment: Hash64,
    source: Hash64,
    child: Hash64,
) -> io::Result<()> {
    if params.palw_tb1_direct.is_some() {
        return direct_at(view, params, native, tip, assignment, source, child).map(|_| ());
    }
    let initial = accepted_at(view, params, native, tip, assignment, child, child)?;
    if initial.selected.recovery_block != source {
        return Err(invalid());
    }
    Ok(())
}

struct Carriage {
    transaction_id: Hash64,
    signed_hash: Hash64,
    accepting_blue: u64,
    accepting_daa: u64,
    parent_root: Hash64,
    committed_root: Hash64,
}

// Both contracts require a single native lifecycle transaction, its precise
// index, the selected child and the complete chained accepted-ID commitment.
#[allow(clippy::too_many_arguments)]
fn carriage(
    native: &dyn ConsensusApi, tip: Hash64, parent: Hash64, source: Hash64, source_clock: (u64, u64),
    child: Hash64, observation: Hash64, observation_clock: (u64, u64), certificate: &[u8],
) -> io::Result<Carriage> {
    let header = native.get_header(child).map_err(io::Error::other)?;
    if [Hash64::default(), source, parent].contains(&child)
        || header.hash != child
        || crate::hashing::header::hash(&header) != child
        || !header.direct_parents().contains(&source)
        || native.get_selected_parent_hash(child).map_err(io::Error::other)? != source
        || native.get_selected_parent_hash(source).map_err(io::Error::other)? != parent
        || (child != tip && !native.is_chain_ancestor_of(child, tip).map_err(io::Error::other)?)
        || !child_clock(
            source_clock,
            (header.blue_score, header.daa_score),
            observation_clock,
            child == observation,
        )
    {
        return Err(invalid());
    }
    let block = native.get_block(source).map_err(io::Error::other)?;
    crate::palw_tb1::verify_accepted_body(&block, source).map_err(|error| match error {
        crate::palw_native_resource_v1::NativeDecodeErrorV1::Decode(()) => invalid(),
        crate::palw_native_resource_v1::NativeDecodeErrorV1::Resource(reason) => io::Error::other(reason.to_string()),
    })?;
    let coinbase = block
        .transactions
        .first()
        .filter(|t| t.is_coinbase() && t.id_is_current())
        .ok_or_else(invalid)?;
    let mut carriers = block
        .transactions
        .iter()
        .enumerate()
        .filter(|(_, tx)| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE);
    let (index, tx) = carriers.next().ok_or_else(invalid)?;
    if carriers.next().is_some()
        || index == 0
        || tx.inputs.is_empty()
        || !tx.id_is_current()
        || tx.payload != certificate
        || block.header.blue_score != source_clock.0
        || block.header.daa_score != source_clock.1
        || !block.header.direct_parents().contains(&parent)
    {
        return Err(invalid());
    }
    let data = native.get_block_acceptance_data(child).map_err(io::Error::other)?;
    check_acceptance(
        &data,
        source,
        index.try_into().map_err(io::Error::other)?,
        tx.id(),
        coinbase.id(),
        block.header.accepted_id_merkle_root,
        header.accepted_id_merkle_root,
    )?;
    Ok(Carriage {
        transaction_id: tx.id(),
        signed_hash: crate::hashing::tx::hash(tx),
        accepting_blue: header.blue_score,
        accepting_daa: header.daa_score,
        parent_root: block.header.palw_state_root,
        committed_root: header.palw_state_root,
    })
}

fn check_cursor_child(parent: u64, child: u64) -> io::Result<()> {
    if parent.checked_add(1) != Some(child) { return Err(invalid()); }
    Ok(())
}

#[test]
fn w12_accepting_origin_cannot_skip_or_reset_a_selected_edge() {
    check_cursor_child(71,72).unwrap();
    for (parent,child) in [(71,71),(71,73),(71,0),(u64::MAX,0)] {
        assert!(check_cursor_child(parent,child).is_err());
    }
}

// For direct G1 the seat openings precede the single start carrier. Its
// selected child authenticates the post-state, even when G2 is already live.
// Never interpret a registration, activation Blue or old recovery as that edge.
fn direct_at(
    view: super::View<'_>, params: &Params, native: &dyn ConsensusApi, tip: Hash64,
    assignment: Hash64, source: Hash64, child: Hash64,
) -> io::Result<(StartReceipt, Carriage, [Hash64; 4])> {
    let import = view.epoch(native, tip)?;
    let edge = params.palw_tb1_carriage.filter(|r| r.per_edge());
    let position = |s: &PalwChainStateV2| {
        edge.map(|r| s.tb1_selected_position(params.genesis.hash, r.id())).transpose()
    };
    let (start, registrations, root, source_edge) = at(native, tip, source, |state| {
        check_initial_only(state, assignment)?;
        let start = state.tb1_common_direct_start()?.ok_or_else(invalid)?;
        let epoch = CommonVssEpoch::from_state(state)?.ok_or_else(invalid)?;
        if !epoch.direct_initial() || start.assignment != assignment
            || crate::palw_tb1::publication::initial::source_block(state, params, &epoch)? != source
            || state.tb1_cohort_certificate(assignment)?.is_some()
        {
            return Err(invalid());
        }
        Ok((start, epoch.key_blocks, palw_committed_state_root_v2(state, params), position(state)?))
    })?;
    let child_clock = at(native, tip, child, |state| {
        let point = state.last_point().ok_or_else(invalid)?;
        if let Some(source) = source_edge {
            check_cursor_child(source, position(state)?.ok_or_else(invalid)?)?;
        }
        Ok((point.blue_score, point.daa_score))
    })?;
    let proof = carriage(native, tip, start.parent, source, (start.blue, start.daa),
        child, child, child_clock, &start_payload(assignment, start.registrations))?;
    if proof.transaction_id != start.transaction || proof.committed_root != root {
        return Err(invalid());
    }
    at(native, tip, start.parent, |state| {
        check_initial_only(state, assignment)?;
        let point = state.last_point().ok_or_else(invalid)?;
        if let Some(source) = source_edge {
            check_cursor_child(position(state)?.ok_or_else(invalid)?, source)?;
        }
        if point.blue_score >= start.blue || point.daa_score > start.daa
            || palw_committed_state_root_v2(state, params) != proof.parent_root
            || state.tb1_common_initial_recovery()?.is_some() || state.tb1_common_direct_start()?.is_some()
            || state.tb1_cohort_authority(assignment)?.is_some() || state.tb1_cohort_certificate(assignment)?.is_some()
            || state.tb1_initial_successor_keys(assignment)?.is_some() || state.tb1_stage_reservation(assignment)?.is_some()
            || state.tb1_common_service_duty(assignment).map_err(io::Error::other)?.is_some()
        {
            return Err(invalid());
        }
        for (i, &block) in registrations.iter().enumerate() {
            let seat = i as u8;
            let row = state.tb1_direct_registration(seat)?.ok_or_else(invalid)?;
            if row.id() != start.registrations[i] || row.block != block || registrations[..i].contains(&block)
                || row.blue > point.blue_score || row.daa > point.daa_score
                || state.tb1_common_key_point(assignment, seat)?.is_some()
                || state.tb1_common_duty_keys(assignment, seat)?.is_some()
            {
                return Err(invalid());
            }
        }
        let original = Allocation::check(params, state, assignment, &start.plan, start.blue, start.daa,
            start.evidence_until_exclusive)?.ok_or_else(invalid)?;
        if original.reservation.id() != start.reservations { return Err(invalid()); }
        Ok(())
    })?;
    for block in registrations {
        // The W12 seat was authorized by the authenticated registration
        // cut, not the old recovery anchor. Reproduce exactly that check
        // at the immutable start parent, even after the next handover.
        let covered = if edge.is_some() {
            let config = crate::palw_tb1::direct::Config::selected(params)?;
            if !native.palw_gc2_checked_ancestor_v1(start.parent, tip)? { return Err(invalid()); }
            config.registration_cut(native, start.parent, block)?.1
        } else {
            native.palw_tb1_batch_parent_stable(tip, start.parent, block, RecoveryPurpose::Role)?
        };
        if !covered {
            return Err(invalid());
        }
    }
    if view.epoch(native, tip)? != import { return Err(io::ErrorKind::WouldBlock.into()); }
    Ok((start, proof, registrations))
}

pub(super) fn verify_direct(
    params: &Params, native: &dyn ConsensusApi, tip: Hash64, assignment: Hash64, source: Hash64, import: u64,
) -> io::Result<super::holder::Evidence> {
    let publication = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
    let path = native.get_virtual_chain_from_block(source, Some(1)).map_err(io::Error::other)?;
    let child = accepting_child(source, &path.removed, &path.added)?;
    let (start, proof, registrations) = direct_at(super::View::Live, params, native, tip, assignment, source, child)?;
    let (epoch, state_root) = at(native, tip, tip, |state| {
        check_initial_only(state, assignment)?;
        let selected = state.tb1_common_direct_start()?.ok_or_else(invalid)?;
        let epoch = CommonVssEpoch::from_state(state)?.ok_or_else(invalid)?;
        let point = state.last_point().ok_or_else(invalid)?;
        if borsh::to_vec(&selected)? != borsh::to_vec(&start)? || epoch.key_blocks != registrations
            || !epoch.direct_initial() || crate::palw_tb1::publication::initial::source_block(state, params, &epoch)? != source
            || !child_clock((start.blue, start.daa), (proof.accepting_blue, proof.accepting_daa),
                (point.blue_score, point.daa_score), child == tip)
        {
            return Err(invalid());
        }
        Ok((epoch, state.state_root()))
    })?;
    if !epoch.authenticated_at(native, tip)? || !native.palw_schedule_service_backed(tip, assignment)? {
        return Err(invalid());
    }
    if stable(native, tip)? != import || native.palw_producer_read_generation_v1() != Some(publication) {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(super::holder::Evidence::Direct(super::holder::Edge {
        assignment, generation: 1, authority: start.authority,
        successor_rules: params.palw_tb1_generation.ok_or_else(invalid)?.id(),
        reservation: start.reservations, transaction_id: proof.transaction_id, signed_hash: proof.signed_hash,
        source_parent: start.parent, source, source_blue: start.blue, source_daa: start.daa,
        accepting_child: child, accepting_blue: proof.accepting_blue, accepting_daa: proof.accepting_daa,
        committed_root: proof.committed_root, tip, state_root, import_epoch: import, publication,
    }, registrations))
}

fn accepted_at(
    view: super::View<'_>,
    params: &Params,
    native: &dyn ConsensusApi,
    tip: Hash64,
    assignment: Hash64,
    child: Hash64,
    observation: Hash64,
) -> io::Result<AcceptedInitial> {
    let import_epoch = view.epoch(native, tip)?;
    let (anchor, terms, certificate) = at(native, tip, observation, |state| read(params, state, assignment))?;
    let source = anchor.recovery_block;
    let parent = anchor.recovery_parent;
    let proof = carriage(native, tip, parent, source, (anchor.recovery_blue, anchor.recovery_daa),
        child, observation, (anchor.state_blue, anchor.state_daa), &certificate)?;
    if !native.palw_tb1_batch_parent_stable(tip, parent, anchor.stable_anchor, RecoveryPurpose::Role)? {
        return Err(invalid());
    }
    at(native, tip, parent, |state| {
        check_initial_only(state, assignment)?;
        let point = state.last_point().ok_or_else(invalid)?;
        terms.check_activation_parent(params, Some(point.daa_score)).map_err(|_| invalid())?;
        if point.blue_score >= anchor.recovery_blue
            || point.daa_score > anchor.recovery_daa
            || palw_committed_state_root_v2(state, params) != proof.parent_root
            || state.tb1_common_initial_recovery()?.is_some()
            || state.tb1_bootstrap_prepared_block(parent, terms.predecessor)?.is_some()
            || state.tb1_cohort_authority(assignment)?.is_some()
            || state.tb1_cohort_certificate(assignment)?.is_some()
            || state.tb1_initial_successor_keys(assignment)?.is_some()
            || state.tb1_common_service_duty(assignment).map_err(io::Error::other)?.is_some()
            || state.tb1_stage_reservation(assignment)?.is_some()
        {
            return Err(invalid());
        }
        let original = Allocation::check(
            params,
            state,
            assignment,
            &terms.plan,
            anchor.recovery_blue,
            anchor.recovery_daa,
            terms.terms.evidence_until_exclusive,
        )?
        .ok_or_else(invalid)?;
        if original.reservation.id() != anchor.reservation {
            return Err(invalid());
        }
        Ok(())
    })?;
    at(native, tip, source, |state| {
        let (original, _, raw) = read(params, state, assignment)?;
        let expected = SelectedInitial {
            state_block: source,
            state_blue: anchor.recovery_blue,
            state_daa: anchor.recovery_daa,
            state_root: state.state_root(),
            ..anchor
        };
        if original != expected || raw != certificate || palw_committed_state_root_v2(state, params) != proof.committed_root {
            return Err(invalid());
        }
        for seat in 0..4 {
            if state.tb1_common_duty_keys(assignment, seat)?.is_some() || state.tb1_common_key_point(assignment, seat)?.is_some() {
                return Err(invalid());
            }
        }
        Ok(())
    })?;
    if view.epoch(native, tip)? != import_epoch {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(AcceptedInitial {
        selected: anchor,
        transaction_id: proof.transaction_id,
        signed_hash: proof.signed_hash,
        accepting_child: child,
        accepting_blue: proof.accepting_blue,
        accepting_daa: proof.accepting_daa,
        parent_committed_root: proof.parent_root,
        recovery_committed_root: proof.committed_root,
        import_epoch,
    })
}

/// Separate observation for consumers that also need all four owner
/// bindings and live collateral. The last key opening is NOT the recovery
/// block. This does not decide any exchange, Ready, or publication window.
pub fn funded_bindings(
    params: &Params,
    native: &dyn ConsensusApi,
    tip: Hash64,
    assignment: Hash64,
    child: Hash64,
) -> io::Result<(AcceptedInitial, [Hash64; 4])> {
    let receipt = accepted(params, native, tip, assignment, child)?;
    let anchor = receipt.selected;
    let (epoch, blues) = at(native, tip, tip, |state| {
        if state.state_root() != anchor.state_root {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let epoch = CommonVssEpoch::from_state(state)?.ok_or(io::ErrorKind::WouldBlock)?;
        if epoch.assignment != assignment
            || epoch.epoch_number != 1
            || epoch.capacity_policy != Some(anchor.policy)
            || epoch.authority_id != Some(anchor.authority)
            || epoch.activated_at == anchor.recovery_block
        {
            return Err(invalid());
        }
        let mut blues = [0; 4];
        for (i, block) in epoch.key_blocks.iter().enumerate() {
            let (origin, blue) = state.tb1_common_key_point(assignment, i as u8)?.ok_or_else(invalid)?;
            if *block != origin
                || epoch.key_blocks[..i].contains(block)
                || blues[..i].contains(&blue)
                || blue <= anchor.recovery_blue
                || blue > anchor.state_blue
            {
                return Err(invalid());
            }
            blues[i] = blue;
        }
        Ok((epoch, blues))
    })?;
    if !epoch.authenticated_at(native, tip)? || !native.palw_schedule_service_backed(tip, assignment)? {
        return Err(invalid());
    }
    for (block, blue) in epoch.key_blocks.into_iter().zip(blues) {
        let header = native.get_header(block).map_err(io::Error::other)?;
        if header.hash != block
            || crate::hashing::header::hash(&header) != block
            || header.blue_score != blue
            || header.daa_score < receipt.accepting_daa
            || header.daa_score > anchor.state_daa
            || (block != child && !native.is_chain_ancestor_of(child, block).map_err(io::Error::other)?)
        {
            return Err(invalid());
        }
    }
    if Some(stable(native, tip)?) != receipt.import_epoch {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok((receipt, epoch.key_blocks))
}

/// G1 keeps its signed cuts even when successors use selected edges. Confirm
/// live service only; retained historical publications and expired recovery
/// must not acquire a new requirement for four still-funded seats.
pub(super) fn live_source(
    activation: u64, valid_from: u64, until: u64, now: u64, replaced: bool, carrier: Hash64,
) -> io::Result<Option<Hash64>> {
    if replaced || valid_from < activation || now >= until { return Ok(None); }
    if carrier == Hash64::default() || now < valid_from { return Err(invalid()); }
    Ok(Some(carrier))
}

pub(super) fn accepting_child(source: Hash64, removed: &[Hash64], added: &[Hash64]) -> io::Result<Hash64> {
    if !removed.is_empty() || added.is_empty() { return Err(io::ErrorKind::WouldBlock.into()); }
    let [child] = added else { return Err(invalid()) };
    if [Hash64::default(), source].contains(child) { return Err(invalid()); }
    Ok(*child)
}

/// Called outside the selected-state callback, before returning the live G1
/// contract to the holder, fee and delegated-key workers.
pub(super) fn verify_live(
    params: &Params, native: &dyn ConsensusApi, tip: Hash64, assignment: Hash64, source: Hash64, import: u64,
) -> io::Result<(AcceptedInitial, [Hash64; 4])> {
    let generation = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
    let path = native.get_virtual_chain_from_block(source, Some(1)).map_err(io::Error::other)?;
    let child = accepting_child(source, &path.removed, &path.added)?;
    let (receipt, keys) = funded_bindings(params, native, tip, assignment, child)?;
    if receipt.selected.recovery_block != source || receipt.import_epoch != Some(import)
        || native.palw_producer_read_generation_v1() != Some(generation)
        || stable(native, tip)? != import
    {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok((receipt, keys))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acceptance_data::{AcceptedTxEntry, MergesetBlockAcceptanceData};

    #[test]
    fn only_live_post_activation_g1_needs_current_collateral() {
        let h = Hash64::from_u64_word(1);
        assert_eq!(live_source(10, 10, 30, 10, false, h).unwrap(), Some(h));
        assert_eq!(live_source(10, 10, 30, 29, false, h).unwrap(), Some(h));
        assert_eq!(live_source(10, 10, 30, 30, false, h).unwrap(), None);
        assert_eq!(live_source(10, 9, 30, 15, false, h).unwrap(), None);
        assert_eq!(live_source(10, 10, 30, 15, true, h).unwrap(), None);
        assert!(live_source(10, 11, 30, 10, false, h).is_err());
        assert!(live_source(10, 10, 30, 15, false, Hash64::default()).is_err());
    }

    #[test]
    fn g1_requires_exactly_one_selected_child_without_reversal() {
        let [source, child, sibling] = [1, 2, 3].map(Hash64::from_u64_word);
        assert_eq!(accepting_child(source, &[], &[child]).unwrap(), child);
        assert_eq!(accepting_child(source, &[], &[]).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(accepting_child(source, &[sibling], &[child]).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(accepting_child(source, &[], &[source]).is_err());
        assert!(accepting_child(source, &[], &[Hash64::default()]).is_err());
        assert!(accepting_child(source, &[], &[child, sibling]).is_err());
    }

    #[test]
    fn no_bootstrap_or_unsigned_packet_can_replace_selected_recovery() {
        let params = &crate::config::params::TESTNET_PARAMS;
        let state = PalwChainStateV2::genesis();
        assert!(selected(params, &state, Hash64::from_u64_word(1)).is_err());
        for tag in [common_rebootstrap::TAG, common_rebootstrap::KEY_BOUND_TAG] {
            let packet = [tag.as_slice(), &vec![0; KEY_BOUND_BODY_LEN + 10520]].concat();
            assert!(common_rebootstrap::key_bound_signed_preview(&packet, params, 5, 10).is_err());
        }
    }

    #[test]
    fn blue_jumps_and_flat_daa_are_valid_but_do_not_identify_the_child() {
        let source = (17, 42);
        let child = (39, 42);
        assert!(child_clock(source, child, child, true));
        assert!(child_clock(source, child, (50, 42), false));
        assert!(!child_clock(source, child, child, false));
        assert!(!child_clock(source, child, (50, 42), true));
        assert!(!child_clock(source, source, child, false));
        assert!(!child_clock(source, (39, 41), child, true));
        assert!(!child_clock(source, child, (50, 41), false));
    }

    #[test]
    fn acceptance_requires_native_position_and_complete_chained_root() {
        let [source, coinbase, tx, sibling, other, parent] = [1, 2, 3, 4, 5, 6].map(Hash64::from_u64_word);
        let root = crate::merkle::chained_accepted_id_root(parent, vec![coinbase, tx, other]);
        let row = |block_hash, entries: &[(u32, Hash64)]| MergesetBlockAcceptanceData {
            block_hash,
            accepted_transactions: entries
                .iter()
                .map(|&(index_within_block, transaction_id)| AcceptedTxEntry {
                    transaction_id,
                    index_within_block,
                })
                .collect(),
        };
        let valid = vec![row(source, &[(0, coinbase), (2, tx)]), row(sibling, &[(1, other)])];
        let check = |data: &AcceptanceData| check_acceptance(data, source, 2, tx, coinbase, parent, root);
        assert!(check(&valid).is_ok());
        assert!(check(&vec![]).is_err());
        assert!(check(&vec![valid[0].clone()]).is_err());
        // The ID tree is sorted, so exchanging the bodies leaves the root unchanged.
        assert!(check(&vec![row(source, &[(0, coinbase), (2, other)]), row(sibling, &[(1, tx)])]).is_err());
        assert!(check(&vec![row(source, &[(0, coinbase), (1, tx)]), valid[1].clone()]).is_err());
        assert!(check(&vec![valid[0].clone(), row(source, &[(3, other)])]).is_err());
        assert!(check_acceptance(&valid, source, 2, tx, coinbase, other, root).is_err());
        let duplicates = vec![valid[0].clone(), row(sibling, &[(1, tx)])];
        let duplicate_root = crate::merkle::chained_accepted_id_root(parent, vec![coinbase, tx, tx]);
        assert!(check_acceptance(&duplicates, source, 2, tx, coinbase, parent, duplicate_root).is_err());
    }
}
