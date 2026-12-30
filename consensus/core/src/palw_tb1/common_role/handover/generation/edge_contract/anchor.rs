//! Read-only provenance for a selected TB1 handover. No wire format or
//! permission to sign, start a duty, change a clock or reinterpret old rules.
//! A CHO row describes its inclusion. Only the selected child's acceptance
//! data can identify the actual transaction and first accepting child.

use crate::{
    Hash64,
    acceptance_data::AcceptanceData,
    api::ConsensusApi,
    config::params::Params,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        common_role::handover::{self, authorization::Statement, restart::ledger},
        rebootstrap::RecoveryPurpose,
        vss_public::successor_ready::common_round_ref,
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
};
use std::io;

mod cursor;
pub mod role_lock;
pub mod paid_close;
mod submission;
pub mod request;
pub mod fees;
pub mod consent;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "missing or inconsistent selected TB1 handover provenance")
}

/// Snapshot of a single original contract at a selected PALW post-state.
/// `rules_id` is the original decision's rule. It cannot select a new rule.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct SelectedHandover {
    pub genesis: Hash64,
    pub assignment: Hash64,
    pub generation: u64,
    pub predecessor: Hash64,
    pub source_round: Hash64,
    pub role_result_block: Hash64,
    pub predecessor_authority: Hash64,
    pub authority: Hash64,
    pub certificate_block: Hash64,
    pub rules_id: Hash64,
    pub opening: Hash64,
    pub reservation: Hash64,
    pub handover_block: Hash64,
    pub handover_parent: Hash64,
    pub handover_blue: u64,
    pub handover_daa: u64,
    pub service_from: u64,
    pub max_candidates: u32,
    pub state_block: Hash64,
    pub state_blue: u64,
    pub state_daa: u64,
    pub state_root: Hash64,
}

/// Call on the selected parent's checked state. A retained former assignment,
/// initial recovery, refused decision or missing archive is not a substitute.
pub fn selected(params: &Params, state: &PalwChainStateV2, assignment: Hash64) -> io::Result<SelectedHandover> {
    let point = state.last_point().ok_or_else(invalid)?;
    let round = common_round_ref(assignment, RecoveryPurpose::Role);
    if assignment == Hash64::default() || state.tb1_current_common_handover()? != Some(round) {
        return Err(invalid());
    }
    let rules = params.palw_tb1_generation.filter(|r| r.receipt_calendar && r.genesis == params.genesis.hash).ok_or_else(invalid)?;
    let decision = state.tb1_generation_decision(assignment)?.ok_or_else(invalid)?;
    let hand = state.tb1_common_handover(round)?.ok_or_else(invalid)?;
    let row = state.tb1_stage_reservation(assignment)?.ok_or_else(invalid)?;
    let source = common_round_ref(decision.predecessor, RecoveryPurpose::Role);
    let result = state.tb1_common_role_assignment(source)?.ok_or_else(invalid)?;
    let freeze = state.tb1_common_role_freeze(source)?.ok_or_else(invalid)?;
    let valid_from = if let Some(start) = state.tb1_common_direct_start()? {
        let config = crate::palw_tb1::direct::Config::selected(params)?;
        start.validate(config, params)?;
        if config.resolve(params)? != start.seats || params.palw_fast_final600_at(start.daa).is_none_or(|p| p.network != start.network) {
            return Err(invalid());
        }
        start.service_from_daa
    } else {
        let origin = state.tb1_common_initial_recovery()?.ok_or_else(invalid)?;
        if params.palw_tb1_direct.is_some() || origin.terms.genesis != rules.genesis { return Err(invalid()); }
        origin.terms.valid_from_daa
    };
    if valid_from < rules.activation_daa
        || decision.rules != rules.id()
        || decision.restart_enabled() != rules.restart.is_some()
        || decision.predecessor == assignment
        || decision.predecessor == Hash64::default()
        || decision.source == Hash64::default()
        || decision.source != result.block
        || decision.opening()?.commitment() != hand.opening.commitment()
        || hand.assignment != assignment
        || hand.source_round != source
        || hand.seats != result.seats
        || result.round != source
        || result.freeze != assignment
        || freeze.round != source
        || freeze.id() != assignment
        || freeze.terms.next_schedule != decision.rules
        || row.assignment != assignment
        || row.accepted_daa < rules.activation_daa
        || !(freeze.terms.service_from_daa..freeze.terms.service_until_exclusive).contains(&row.accepted_daa)
        || row.accepted_blue > point.blue_score
        || row.accepted_daa > point.daa_score
        || hand.block == Hash64::default()
        || hand.parent == Hash64::default()
        || hand.block == hand.parent
        || hand.block == result.block
        || (hand.block == point.block) != (row.accepted_blue == point.blue_score)
        || (hand.block == point.block && row.accepted_daa != point.daa_score)
    {
        return Err(invalid());
    }

    // Reopen the predecessor and successor duty/key rows and verify the
    // retained predecessor quorum certificate, including its signed opening.
    let (statement, voters) = Statement::audit_handover(params, state, round)?;
    let authority = statement.id();
    let [slot, cohort, certificate] = state.tb1_cohort_successor(statement.parent_authority)?.ok_or_else(invalid)?;
    if statement.parent_assignment != decision.predecessor
        || statement.freeze != assignment
        || statement.generation != hand.epoch_number
        || statement.policy != row.policy
        || (slot, cohort) != (assignment, authority)
        || [Hash64::default(), result.block, hand.block].contains(&certificate)
    {
        return Err(invalid());
    }
    match (rules.restart, state.tb1_restart_record(ledger::consumption_key(&statement))?) {
        (None, None) => {}
        (Some(windows), Some(record)) => {
            let unused = ledger::Record { consumed_block: Hash64::default(), consumed_at: 0, ..record };
            if record.certified_block != certificate
                || record.voters != voters.into_iter().fold(0u8, |bits, seat| bits | (1 << seat))
                || record.calendar != rules.calendar_id()
                || record.windows != windows
                || record.service_from != freeze.terms.service_from_daa
                || !record.matches_decision(&statement, &decision, &result)?
                || !unused.allows(&statement, row.accepted_daa)?
                || unused.consume(hand.block, row.accepted_daa)? != record
            {
                return Err(invalid());
            }
        }
        _ => return Err(invalid()),
    }
    Ok(SelectedHandover {
        genesis: rules.genesis,
        assignment,
        generation: hand.epoch_number,
        predecessor: decision.predecessor,
        source_round: source,
        role_result_block: result.block,
        predecessor_authority: statement.parent_authority,
        authority,
        certificate_block: certificate,
        rules_id: decision.rules,
        opening: statement.schedule,
        reservation: row.id(),
        handover_block: hand.block,
        handover_parent: hand.parent,
        handover_blue: row.accepted_blue,
        handover_daa: row.accepted_daa,
        service_from: freeze.terms.service_from_daa,
        max_candidates: freeze.terms.max_candidates,
        state_block: point.block,
        state_blue: point.blue_score,
        state_daa: point.daa_score,
        state_root: state.state_root(),
    })
}

/// The child carries the commitment to the CHO post-state. Its own state
/// root and the tip's state root are separate facts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct AcceptedHandover {
    pub selected: SelectedHandover,
    pub transaction_id: Hash64,
    pub signed_hash: Hash64,
    pub accepting_child: Hash64,
    pub accepting_blue: u64,
    pub accepting_daa: u64,
    pub handover_committed_root: Hash64,
}

fn accepted_once(data: &AcceptanceData, source: Hash64, index: u32, id: Hash64) -> bool {
    let mut seen = false;
    for group in data {
        for entry in &group.accepted_transactions {
            let same_position = group.block_hash == source && entry.index_within_block == index;
            if same_position != (entry.transaction_id == id) || (same_position && seen) {
                return false;
            }
            seen |= same_position;
        }
    }
    seen
}

/// Verify the first direct accepting child on one pinned selected history.
/// The child hash is only a lookup hint. No inferred Blue+1 or body-only
/// fallback. Re-read on a new tip or after an import, restart or rollback.
pub fn accepted(
    params: &Params,
    native: &dyn ConsensusApi,
    tip: Hash64,
    assignment: Hash64,
    child: Hash64,
) -> io::Result<AcceptedHandover> {
    accepted_with_opening(View::Live, params, native, tip, assignment, child, |_, _| Ok(())).map(|(receipt, _, _)| receipt)
}

// Keep the checked preimage from the CHO body. A second lookup can cross
// a state import or return a different branch while the tip is unchanged.
fn accepted_with_opening<T>(
    view: View<'_>,
    params: &Params,
    native: &dyn ConsensusApi,
    tip: Hash64,
    assignment: Hash64,
    child: Hash64,
    read: impl Fn(&PalwChainStateV2, Hash64) -> io::Result<T>,
) -> io::Result<(AcceptedHandover, handover::ScheduleOpening, T)> {
    let epoch = view.epoch(native, tip)?;
    let anchor = view.read_tip(native, tip, |state| selected(params, state, assignment))?;
    let source = anchor.handover_block;
    let header = native.get_header(child).map_err(io::Error::other)?;
    if anchor.state_block != tip
        || child == source
        || header.hash != child
        || crate::hashing::header::hash(&header) != child
        || !header.direct_parents().contains(&source)
        || native.get_selected_parent_hash(child).map_err(io::Error::other)? != source
        || native.get_selected_parent_hash(source).map_err(io::Error::other)? != anchor.handover_parent
        || (child != tip && !native.is_chain_ancestor_of(child, tip).map_err(io::Error::other)?)
        || header.blue_score <= anchor.handover_blue
        || header.daa_score < anchor.handover_daa
        || header.blue_score > anchor.state_blue
        || header.daa_score > anchor.state_daa
    {
        return Err(invalid());
    }
    let mut payload = None;
    native.palw_tb1_read_schedule_state(tip, source, &mut |state| {
        let at_source = selected(params, state, assignment)?;
        let expected = SelectedHandover {
            state_block: source,
            state_blue: anchor.handover_blue,
            state_daa: anchor.handover_daa,
            state_root: state.state_root(),
            ..anchor
        };
        if payload.is_some()
            || at_source != expected
            || crate::palw_fork_choice_rule_e_leaf_v3::palw_committed_state_root_v2(state, params) != header.palw_state_root
        {
            return Err(invalid());
        }
        let round = common_round_ref(assignment, RecoveryPurpose::Role);
        let receipt = state.tb1_common_handover(round)?.ok_or_else(invalid)?;
        let mut bytes = handover::TAG.to_vec();
        bytes.extend_from_slice(receipt.source_round.as_byte_slice());
        bytes.extend_from_slice(&borsh::to_vec(&receipt.opening)?);
        payload = Some((bytes, receipt.opening, read(state, anchor.predecessor)?));
        Ok(())
    })?;
    let (payload, opening, previous) = payload.ok_or_else(invalid)?;
    if opening.commitment() != anchor.opening {
        return Err(invalid());
    }
    let block = native.get_block(source).map_err(io::Error::other)?;
    crate::palw_tb1::verify_accepted_body(&block, source).map_err(|error| match error {
        crate::palw_native_resource_v1::NativeDecodeErrorV1::Decode(()) => invalid(),
        crate::palw_native_resource_v1::NativeDecodeErrorV1::Resource(reason) => io::Error::other(reason.to_string()),
    })?;
    let mut carriers = block.transactions.iter().enumerate().filter(|(_, tx)| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE);
    let (index, tx) = carriers.next().ok_or_else(invalid)?;
    if carriers.next().is_some()
        || index == 0
        || tx.inputs.is_empty()
        || !tx.id_is_current()
        || tx.payload != payload
        || block.header.blue_score != anchor.handover_blue
        || block.header.daa_score != anchor.handover_daa
        || !block.header.direct_parents().contains(&anchor.handover_parent)
    {
        return Err(invalid());
    }
    let acceptance = native.get_block_acceptance_data(child).map_err(io::Error::other)?;
    let coinbase = block.transactions.first().filter(|t| t.is_coinbase() && t.id_is_current()).ok_or_else(invalid)?;
    initial::check_acceptance(
        &acceptance, source, index.try_into().map_err(io::Error::other)?, tx.id(), coinbase.id(),
        block.header.accepted_id_merkle_root, header.accepted_id_merkle_root,
    )?;
    if view.epoch(native, tip)? != epoch { return Err(io::ErrorKind::WouldBlock.into()); }
    let receipt = AcceptedHandover {
        selected: anchor,
        transaction_id: tx.id(),
        signed_hash: crate::hashing::tx::hash(tx),
        accepting_child: child,
        accepting_blue: header.blue_score,
        accepting_daa: header.daa_score,
        handover_committed_root: header.palw_state_root,
    };
    Ok((receipt, opening, previous))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acceptance_data::{AcceptedTxEntry, MergesetBlockAcceptanceData};

    #[test]
    fn empty_state_has_no_successor_origin() {
        let state = PalwChainStateV2::genesis();
        assert!(selected(&crate::config::params::TESTNET_PARAMS, &state, Hash64::from_u64_word(1)).is_err());
    }

    #[test]
    fn a_merge_sibling_or_duplicate_cannot_supply_the_handover_receipt() {
        let source = Hash64::from_u64_word(1);
        let sibling = Hash64::from_u64_word(2);
        let tx = Hash64::from_u64_word(3);
        let row = |block_hash| MergesetBlockAcceptanceData {
            block_hash,
            accepted_transactions: vec![AcceptedTxEntry { transaction_id: tx, index_within_block: 1 }],
        };
        assert!(accepted_once(&vec![row(source)], source, 1, tx));
        assert!(!accepted_once(&vec![], source, 1, tx));
        assert!(!accepted_once(&vec![row(sibling)], source, 1, tx));
        assert!(!accepted_once(&vec![row(source)], source, 2, tx));
        assert!(!accepted_once(&vec![row(source)], source, 1, sibling));
        assert!(!accepted_once(&vec![row(source), row(source)], source, 1, tx));
        assert!(!accepted_once(&vec![row(source), row(sibling)], source, 1, tx));
    }
}

/// A validation reader is scoped to the actual candidate parent. It must
/// never acquire the local producer's sink, import epoch or signing rights.
#[derive(Clone, Copy)]
enum View<'a> {
    Live,
    Parent(&'a PalwChainStateV2),
}

impl View<'_> {
    fn epoch(self, native: &dyn ConsensusApi, tip: Hash64) -> io::Result<Option<u64>> {
        match self {
            Self::Live => stable(native, tip).map(Some),
            Self::Parent(state) if state.last_point().map(|p| p.block) == Some(tip) => Ok(None),
            Self::Parent(_) => Err(invalid()),
        }
    }

    fn read_tip<T>(self, native: &dyn ConsensusApi, tip: Hash64,
        read: impl Fn(&PalwChainStateV2) -> io::Result<T>) -> io::Result<T> {
        match self {
            Self::Live => initial::at(native, tip, tip, read),
            Self::Parent(state) => {
                self.epoch(native, tip)?;
                read(state)
            }
        }
    }
}

/// Refuse a mixed selected snapshot even when the tip returned to the
/// original hash during an import.
fn stable(native: &dyn ConsensusApi, tip: Hash64) -> io::Result<u64> {
    let (status, good) = native.pruning_import_status().map_err(io::Error::other)?;
    if native.get_checked_sink_v1().map_err(io::Error::other)? != tip
        || native.is_consensus_in_transitional_ibd_state()
        || !good
        || status.active.is_some()
        || status.utxos_started
        || status.utxos_imported
    {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(status.epoch)
}

#[derive(Debug)]
pub struct Projection {
    receipt: AcceptedHandover,
    before: super::book::branch::Snapshot,
    book: super::Book,
    progress: super::Progress,
    terms: [Option<super::Service>; 3],
    paid_owner: Option<super::book::Id>,
    import_epoch: Option<u64>,
    admission_generation: Option<u64>,
    follow_plan: Option<super::super::FollowPlan>,
    // Last authenticated service edge, possibly before the paid submission.
    service_cursor: (Hash64, u64),
    capacity: Box<crate::palw_tb1::stage_capacity::Policy>,
    coinbase_maturity: u64,
    release_index: bool,
    restart: bool,
    intent_bytes: u64,
}

/// Called outside the state reader. Use the same selected-parent
/// semantics as the receipt. A local header-store index can reset at
/// a pruning point and must never determine the reservation axis.
fn ordinal(
    view: View<'_>,
    params: &Params,
    native: &dyn ConsensusApi,
    tip: Hash64,
    predecessor: Hash64,
    previous: (Hash64, Option<Hash64>, u64),
    source: Hash64,
) -> io::Result<u64> {
    let (carrier, child, base) = previous;
    if !native.is_chain_ancestor_of(carrier, source).map_err(io::Error::other)? {
        return Err(invalid());
    }
    let prior = cursor::Prior { carrier: carrier.as_bytes(), child: child.map(|h| h.as_bytes()), base };
    let (ordinal, first) = cursor::advance(prior, source.as_bytes(), |bytes| selected_step(native, carrier, bytes))?;
    if child.is_none() {
        // Only the initial predecessor lacks a stored accepting child.
        // Ancestry alone does not prove that its transaction was accepted.
        initial::check_origin(view, params, native, tip, predecessor, carrier, Hash64::from_bytes(first))?;
    }
    Ok(ordinal)
}

fn selected_step(native: &dyn ConsensusApi, carrier: Hash64, bytes: [u8; 64]) -> io::Result<cursor::Step> {
    let id = Hash64::from_bytes(bytes);
    let h = native.get_header(id).map_err(io::Error::other)?;
    if h.hash != id || crate::hashing::header::hash(&h) != id {
        return Err(invalid());
    }
    // Never require history behind the retained predecessor.
    let parent = if id == carrier {
        Hash64::default()
    } else {
        let parent = native.get_selected_parent_hash(id).map_err(io::Error::other)?;
        if !h.direct_parents().contains(&parent) { return Err(invalid()); }
        parent
    };
    Ok(cursor::Step { parent: parent.as_bytes(), blue: h.blue_score, daa: h.daa_score })
}

/// Rebuild the projection after a restart or reorg. The supplied base book
/// must already be reconstructed at the named handover's original prefix.
/// Never mutate it on a changed tip, an unverified body, or missing history.
/// Occupancy is evaluated on the same verified block for all three lanes.
pub fn replay(
    params: &Params,
    native: &dyn ConsensusApi,
    tip: Hash64,
    assignment: Hash64,
    checkpoint: super::book::branch::Snapshot,
    role: super::Service,
    funding: super::Funding<'_>,
    paid: Option<super::Paid<'_>>,
    mut occupied: impl FnMut(&crate::block::Block) -> io::Result<bool>,
) -> io::Result<Projection> {
    replay_lanes(View::Live, params, native, tip, assignment, Hash64::from_bytes(checkpoint.prefix().accepting_child), Some(checkpoint), None,
        |_, _, _| Ok((role, funding, paid, false)), |block| {
        Ok([occupied(block)?; 3])
    })
}

/// Resolve the booking from the accepted CHO and its immediate selected
/// child. A caller may reuse a writer token only for the same complete
/// preimage; neither capacity nor the absolute ordinal comes from that token.
fn selected_prefix(
    view: View<'_>,
    params: &Params, native: &dyn ConsensusApi, tip: Hash64, assignment: Hash64, child: Hash64,
    prior: Option<super::book::branch::Snapshot>,
) -> io::Result<(
    AcceptedHandover, handover::ScheduleOpening, super::book::branch::Snapshot,
    crate::palw_tb1::stage_capacity::Resources, [u64; 9],
)> {
    use super::book::branch::{Branch, Prefix};
    let (receipt, opening, (previous, book, partition, supply)) =
        accepted_with_opening(view, params, native, tip, assignment, child, |state, pred| {
            let (ceiling, supply) = state.tb1_edge_supply(params)?;
            let (previous, book) = state.tb1_edge_predecessor(pred, ceiling)?;
            let partition = crate::palw_tb1::stage_capacity::successor_room(params, state, assignment)?;
            Ok((previous, book, partition, supply))
        })?;
    let s = receipt.selected;
    let prefix = Prefix {
        genesis: s.genesis.as_bytes(),
        accepting_child: child.as_bytes(),
        handover_root: receipt.handover_committed_root.as_bytes(),
        base_edge: ordinal(view, params, native, tip, s.predecessor, previous, s.handover_block)?,
    };
    let checkpoint = match prior {
        Some(read) => read.checked(prefix, &book)?,
        None => Branch::from_prefix(prefix, book)?.snapshot(),
    };
    Ok((receipt, opening, checkpoint, partition, supply))
}

/// First admission and restart before publication. Nothing supplied by the
/// funding planner can initialize the prior book, choose the branch, mark
/// a block unoccupied, or substitute a different first accepting child.
pub fn prepare_booking(
    params: &Params, native: &dyn ConsensusApi, tip: Hash64, assignment: Hash64,
    request: request::BookingRequest<'_>,
) -> io::Result<Projection> {
    prepare_booking_from(params, native, tip, assignment, request.role, |_| Ok((request.funding, request.paid)))
}

/// Price obligations at the authenticated handover ordinal. The planner is
/// called once outside the state reader. Its result is still subject to the
/// same admission path, capacity, original deadlines and import guards.
/// The wire and replay formats always contain absolute slots.
pub fn prepare_booking_from<'a>(
    params: &Params, native: &dyn ConsensusApi, tip: Hash64, assignment: Hash64,
    role: request::ServiceTemplate,
    funding: impl FnOnce(u64) -> io::Result<(super::Funding<'a>, Option<request::PaidRequest<'a>>)>,
) -> io::Result<Projection> {
    let epoch = stable(native, tip)?;
    let generation = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
    let mut projection = prepare_in_view(View::Live, params, native, tip, assignment, role, funding)?;
    if projection.import_epoch != Some(epoch) || native.palw_producer_read_generation_v1() != Some(generation) {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    projection.check_view(native)?;
    projection.admission_generation = Some(generation);
    Ok(projection)
}

/// Reconstruct independently of any producer quote or node's current tip.
/// Only the native admission checker may consume this unsigned projection.
pub(crate) fn booking_at_parent(
    params: &Params, native: &dyn ConsensusApi, parent: &PalwChainStateV2,
    assignment: Hash64, request: request::BookingRequest<'_>,
) -> io::Result<Projection> {
    let tip = parent.last_point().ok_or_else(invalid)?.block;
    let projection = prepare_in_view(View::Parent(parent), params, native, tip, assignment, request.role,
        |_| Ok((request.funding, request.paid)))?;
    if projection.receipt.selected.state_root != parent.state_root() || projection.import_epoch.is_some() {
        return Err(invalid());
    }
    Ok(projection)
}

fn prepare_in_view<'a>(
    view: View<'_>, params: &Params, native: &dyn ConsensusApi, tip: Hash64,
    assignment: Hash64, role: request::ServiceTemplate,
    funding: impl FnOnce(u64) -> io::Result<(super::Funding<'a>, Option<request::PaidRequest<'a>>)>,
) -> io::Result<Projection> {
    let source = view.read_tip(native, tip, |state| {
        let s = selected(params, state, assignment)?;
        if state.tb1_common_role_freeze(common_round_ref(assignment, RecoveryPurpose::Role))?.is_some() {
            return Err(invalid());
        }
        state.tb1_edge_admission_open(s.predecessor)?;
        Ok(s.handover_block)
    })?;
    // Use the selected path even when Blue jumps or DAA is stationary.
    // The earliest public VSS carrier is start_edges + 1. Bound the walk
    // before reading any unverified template's full history.
    let start = role.start_edges;
    if start == 0 || start >= role.max_edges || role.max_edges > 1_000_000 {
        return Err(invalid());
    }
    let (child, path) = cursor::admission_path(source.as_bytes(), tip.as_bytes(), start,
        |bytes| selected_step(native, source, bytes))?;
    let elapsed = u64::try_from(path.len()).map_err(|_| invalid())?;
    let projection = replay_lanes(view, params, native, tip, assignment, Hash64::from_bytes(child), None, Some(&path),
        |receipt, opening, base| {
            let (funding, paid) = funding(base)?;
            request::BookingRequest { role, funding, paid }.resolve(params, receipt, opening, base, elapsed)
        }, |block| {
        role_occupancy(native, block, None)
    })?;
    if projection.receipt.selected.handover_block != source { return Err(invalid()); }
    if projection.service_cursor != (tip, projection.prior().prefix().base_edge.checked_add(elapsed).ok_or_else(invalid)?)
        || projection.progress.role.status() != super::Status::Pending {
        return Err(invalid());
    }
    Ok(projection)
}

fn replay_lanes<'a>(
    view: View<'_>,
    params: &Params,
    native: &dyn ConsensusApi,
    tip: Hash64,
    assignment: Hash64,
    child: Hash64,
    prior: Option<super::book::branch::Snapshot>,
    mut admission_path: Option<&[[u8; 64]]>,
    inputs: impl FnOnce(&AcceptedHandover, &handover::ScheduleOpening, u64)
        -> io::Result<(super::Service, super::Funding<'a>, Option<super::Paid<'a>>, bool)>,
    mut occupied: impl FnMut(&crate::block::Block) -> io::Result<[bool; 3]>,
) -> io::Result<Projection> {
    let admitting = admission_path.is_some() && prior.is_none();
    let epoch = view.epoch(native, tip)?;
    if epoch.is_none() && admission_path.is_none() { return Err(invalid()); }
    let rules = params.palw_tb1_generation.ok_or_else(invalid)?;
    let ids = rules.edge_commitments.ok_or_else(invalid)?;
    let (receipt, opening, checkpoint, partition, supply) = selected_prefix(view, params, native, tip, assignment, child, prior)?;
    let prefix = checkpoint.prefix();
    let base = prefix.base_edge;
    let (role, funding, paid, refused) = inputs(&receipt, &opening, base)?;
    let (paid, rejected) = checked_services(ids, &opening.rounds, role, paid)?;
    let rejected = rejected || refused;
    // Only a new opt-in contract has deterministic follow-on windows.
    // A submitted or restored batch must already contain the exact slots.
    let (paid, rejected) = match (rules.follow_plan, paid) {
        (Some(plan), Some(p)) if !submission::matches_plan(plan, &receipt, base, &p) => (None, true),
        (_, paid) => (paid, rejected),
    };
    let capacity = params.palw_tb1_stage_capacity_policy().ok_or_else(invalid)?;
    // A matching digest alone cannot justify a placeholder demand or a
    // rate that cannot carry the signed VSS transactions. Recheck on replay.
    let priced = |purpose, service: &super::Service| {
        capacity.successor_demand(params, purpose, service.rates) == Some(service.demand)
    };
    if !priced(RecoveryPurpose::Role, &role) { return Err(invalid()); }
    let (paid, rejected) = match paid {
        Some(p) if !priced(RecoveryPurpose::Exec, &p.exec) || !priced(RecoveryPurpose::Panel, &p.panel) => (None, true),
        paid => (paid, rejected),
    };
    let admitted = super::service_partition(base, partition.0, params.max_block_mass, &role, paid.as_ref())
        .map_err(|_| invalid())?;
    let (paid, rejected) = if admitted { (paid, rejected) } else { (None, true) };
    let release_index = params.palw_common_role_release_v2.is_some();
    let restart = rules.restart.is_some();
    let intent_bytes = rules.intent_bytes(receipt.selected.max_candidates);
    let fits = super::storage_room(checkpoint.book(), &funding, paid.as_ref(), admitting, |body| {
        Projection::projected_charge(body).and_then(|bytes| bytes.checked_add(intent_bytes)).is_some_and(|bytes|
            capacity.reserves_generation_booking(receipt.selected.max_candidates, release_index, restart, bytes))
    }).map_err(|_| invalid())?;
    let (paid, rejected) = if fits { (paid, rejected) } else { (None, true) };
    let paid_owner = paid.as_ref().map(|p| p.funding.owner);
    let terms = [paid.as_ref().map(|p| p.exec), paid.as_ref().map(|p| p.panel), Some(role)];
    if prefix.genesis != receipt.selected.genesis.as_bytes() || prefix.handover_root != receipt.handover_committed_root.as_bytes() {
        return Err(invalid());
    }
    let mut book = checkpoint.book().clone();
    let mut progress = super::project(&mut book, &receipt, base, role, funding, paid, supply).map_err(|_| invalid())?;
    if rejected {
        progress.paid = Err(super::Error::Invalid);
    }
    let mut parent = child;
    let mut edge = base;
    // Read bounded pages, stopping as soon as no cut can still be filled.
    // In particular there is no history scan from genesis on restart.
    while parent != tip && progress.pending() {
        let page = if let Some(rest) = admission_path {
            if rest.is_empty() { return Err(invalid()); }
            let (page, tail) = rest.split_at(rest.len().min(64));
            admission_path = Some(tail);
            page.iter().copied().map(Hash64::from_bytes).collect::<Vec<_>>()
        } else {
            let path = native.get_virtual_chain_from_block(parent, Some(64)).map_err(io::Error::other)?;
            if !path.removed.is_empty() || path.added.is_empty() || path.added.len() > 64 {
                return Err(invalid());
            }
            path.added.into_iter().collect()
        };
        for id in page {
            let block = native.get_block(id).map_err(io::Error::other)?;
            crate::palw_tb1::verify_accepted_body(&block, id).map_err(|_| invalid())?;
            if native.get_selected_parent_hash(id).map_err(io::Error::other)? != parent
                || !block.header.direct_parents().contains(&parent)
                || crate::hashing::header::hash(&block.header) != id
            {
                return Err(invalid());
            }
            let header = super::Header {
                block: id.as_bytes(),
                parent: parent.as_bytes(),
                blue: block.header.blue_score,
                daa: block.header.daa_score,
            };
            progress.observe_lanes(header, occupied(&block)?).map_err(|_| invalid())?;
            edge = edge.checked_add(1).ok_or_else(invalid)?;
            parent = id;
            if parent == tip || !progress.pending() {
                break;
            }
        }
    }
    if admission_path.is_some_and(|rest| !rest.is_empty() || parent != tip) {
        return Err(invalid());
    }
    if (parent != tip && !native.is_chain_ancestor_of(parent, tip).map_err(io::Error::other)?) || view.epoch(native, tip)? != epoch {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(Projection {
        before: checkpoint, receipt, book, progress, terms, paid_owner, import_epoch: epoch, admission_generation: None,
        follow_plan: rules.follow_plan, service_cursor: (parent, edge),
        coinbase_maturity: params.coinbase_spend_maturity(),
        capacity: Box::new(capacity.clone()), release_index, restart, intent_bytes,
    })
}

/// Commit to the rules before reading any VSS outcome. A future Blue score
/// and an operator-selected replacement freeze never enter this identity.
fn schedule_key(hash: &mut sha3::Sha3_512, terms: super::Service) {
    use sha3::Digest;
    hash.update(terms.service_bytes());
}

impl Projection {
    /// Publish to the single local writer only while holding the selected
    /// state guard. A stale worker must re-read all obligations and replay.
    /// This is not a database commit or permission to sign.
    pub fn install(
        self,
        native: &dyn ConsensusApi,
        branch: &mut super::book::branch::Branch,
    ) -> io::Result<super::book::branch::Undo> {
        if stable(native, self.receipt.selected.state_block)? != self.import_epoch.ok_or_else(invalid)? {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        branch.install(&self.before, self.book)
    }

    pub fn progress(&self) -> &super::Progress {
        &self.progress
    }
    pub fn book(&self) -> &super::Book {
        &self.book
    }
    pub fn receipt(&self) -> &AcceptedHandover {
        &self.receipt
    }

    /// A rejected paid reservation has no round. ROLE never depends on
    /// whether paid work was attempted or what its outcomes were.
    pub fn round(&self, purpose: RecoveryPurpose) -> io::Result<Hash64> {
        use sha3::Digest;
        let mut hash = self.receipt.round_prefix(purpose);
        if purpose == RecoveryPurpose::Role {
            schedule_key(&mut hash, self.terms[2].ok_or_else(invalid)?);
        } else {
            if !matches!(self.progress.paid, Ok(Some(_))) {
                return Err(invalid());
            }
            for term in &self.terms {
                schedule_key(&mut hash, term.ok_or_else(invalid)?);
            }
        }
        Ok(Hash64::from_bytes(hash.finalize().into()))
    }

    /// Authenticate a live, persisted reservation before opening the private
    /// exchange. A projected admission (including an unsigned rehearsal) is
    /// insufficient. Order is EXEC, PANEL, ROLE. Each tuple is the scoped
    /// round, first selected cut ordinal and exclusive release DAA.
    pub fn exchange_windows(
        &self, native: &dyn ConsensusApi,
        epoch: &crate::palw_tb1::vss_public::successor_ready::CommonVssEpoch,
    ) -> io::Result<[Option<(Hash64, u64, u64)>; 3]> {
        self.check_view(native)?;
        let selected = self.receipt.selected;
        let tip = selected.state_block;
        if self.admission_generation.is_some() || epoch.assignment != selected.assignment
            || epoch.epoch_number != selected.generation || epoch.activated_at != selected.handover_block
            || epoch.authority_id != Some(selected.authority) || !epoch.authenticated_at(native, tip)? {
            return Err(invalid());
        }
        let mut confirmed = false;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if confirmed || state.state_root() != selected.state_root { return Err(invalid()); }
            state.tb1_reopen_edge_booking(self)?;
            let original = crate::palw_tb1::vss_public::successor_ready::CommonVssEpoch::from_state(state)?.ok_or_else(invalid)?;
            if original.keys != epoch.keys || original.channels != epoch.channels || original.key_blocks != epoch.key_blocks
                || original.assignment != epoch.assignment || original.authority_id != epoch.authority_id {
                return Err(invalid());
            }
            confirmed = true;
            Ok(())
        })?;
        if !confirmed { return Err(invalid()); }
        let mut windows = [None; 3];
        for purpose in RecoveryPurpose::ORDERED {
            let p = purpose.ordinal() as usize;
            let cuts = if purpose == RecoveryPurpose::Role {
                &self.progress.role
            } else if let Ok(Some(pair)) = &self.progress.paid {
                &pair[p]
            } else {
                continue;
            };
            let lane = self.terms[p].ok_or_else(invalid)?.lane;
            if lane.release_daa != epoch.plan.rounds[p].release_from_daa { return Err(invalid()); }
            if cuts.exchange_open(selected.state_daa, lane.release_daa) {
                windows[p] = Some((self.round(purpose)?, lane.start_edges, lane.release_daa));
            }
        }
        self.check_view(native)?;
        Ok(windows)
    }

    /// Review the native template clock without inventing a block ID.
    /// This is timing only, before template occupancy and signing checks.
    pub fn next_service_clock(&self, native: &dyn ConsensusApi) -> io::Result<Option<(u64, u64, [Option<super::Status>; 3])>> {
        self.check_view(native)?;
        if !self.progress.pending() {
            return Ok(None);
        }
        let tip = self.receipt.selected.state_block;
        let edges = self.service_cursor.1.checked_sub(self.before.prefix().base_edge).ok_or_else(invalid)?;
        if self.service_cursor.0 != tip || !self.book.contains(self.receipt.selected.assignment.as_bytes()) {
            return Err(invalid());
        }
        let (blue, daa) = native.palw_tb1_candidate_clock(tip)?;
        let next = self.progress.preview(edges, tip.as_bytes(), blue, daa).map_err(|_| invalid())?;
        self.check_view(native)?;
        if !native.palw_producer_view_current_v1(tip, daa, self.import_epoch.ok_or_else(invalid)?) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(Some((blue, daa, next)))
    }

    pub fn next_role_clock(&self, native: &dyn ConsensusApi) -> io::Result<Option<(u64, u64, super::Status)>> {
        Ok(self.next_service_clock(native)?.and_then(|(blue, daa, lanes)| lanes[2].map(|status| (blue, daa, status))))
    }

    /// Reconstruct the dealer set from the actual five phase headers.
    /// No historical Joint receipt or credit can be produced by this read.
    pub fn ready_dealers(&self, native: &dyn ConsensusApi, purpose: RecoveryPurpose) -> io::Result<Vec<usize>> {
        use crate::palw_tb1::vss_public::successor_ready::{CommonVssEpoch, review_edge_ready};
        let selected = self.receipt.selected;
        let tip = selected.state_block;
        let index = purpose.ordinal() as usize;
        let lane = self.terms[index].ok_or_else(invalid)?.lane;
        let cuts = if purpose == RecoveryPurpose::Role {
            &self.progress.role
        } else {
            &self.progress.paid.as_ref().map_err(|_| invalid())?.as_ref().ok_or_else(invalid)?[index]
        };
        let phases = cuts.phase_positions().map(|h| h.ok_or(io::ErrorKind::WouldBlock));
        let [a, b, c, d, e] = phases;
        let headers = [a?, b?, c?, d?, e?];
        if stable(native, tip)? != self.import_epoch.ok_or_else(invalid)? {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let mut epoch = None;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if epoch.is_some() || state.state_root() != selected.state_root {
                return Err(invalid());
            }
            epoch = Some(CommonVssEpoch::from_state(state)?.ok_or_else(invalid)?);
            Ok(())
        })?;
        let epoch = epoch.ok_or_else(invalid)?;
        if epoch.assignment != selected.assignment
            || epoch.epoch_number != selected.generation
            || epoch.activated_at != selected.handover_block
        {
            return Err(invalid());
        }
        let span = lane.phase_edges.into_iter().try_fold(0u64, u64::checked_add).ok_or_else(invalid)?;
        let proof = review_edge_ready(native, &epoch, purpose, self.round(purpose)?, headers, span)?;
        if stable(native, tip)? != self.import_epoch.ok_or_else(invalid)? {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(proof.qualified_dealers().collect())
    }
}

pub mod observed_joint;

impl Projection {
    pub(crate) fn prior(&self) -> &super::book::branch::Snapshot {
        &self.before
    }

    pub(crate) fn booking_fits(&self, bytes: u64) -> bool {
        bytes.checked_add(self.intent_bytes).is_some_and(|total|
            self.capacity.reserves_generation_booking(self.receipt.selected.max_candidates, self.release_index, self.restart, total))
    }

    pub(crate) fn stored_terms(&self) -> io::Result<super::book::reopen::Terms> {
        use super::book::reopen::Terms;
        let role = self.terms[2].ok_or_else(invalid)?;
        let paid = if matches!(self.progress.paid, Ok(Some(_))) {
            Some((self.paid_owner.ok_or_else(invalid)?, self.terms[0].ok_or_else(invalid)?, self.terms[1].ok_or_else(invalid)?))
        } else { None };
        Ok(Terms { role, paid })
    }

    /// An observed or replayed book never authorizes a new ledger write.
    pub(crate) fn check_admission_view(&self, native: &dyn ConsensusApi) -> io::Result<()> {
        let generation = self.admission_generation.ok_or_else(invalid)?;
        self.check_view(native)?;
        if native.palw_producer_read_generation_v1() != Some(generation) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    }

    pub fn check_view(&self, native: &dyn ConsensusApi) -> io::Result<()> {
        if stable(native, self.receipt.selected.state_block)? != self.import_epoch.ok_or_else(invalid)? {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    }
}
pub mod initial;
pub mod holder;

impl AcceptedHandover {
    fn round_prefix(&self, purpose: RecoveryPurpose) -> sha3::Sha3_512 {
        use sha3::Digest;
        let s = self.selected;
        let mut hash = sha3::Sha3_512::new();
        hash.update(b"MISAKA/TB1/observed-handover/round/v1");
        for id in [
            s.genesis,
            s.assignment,
            s.predecessor,
            s.authority,
            s.rules_id,
            s.opening,
            s.reservation,
            s.handover_parent,
            s.handover_block,
            self.transaction_id,
            self.signed_hash,
            self.accepting_child,
            self.handover_committed_root,
        ] {
            hash.update(id.as_byte_slice());
        }
        hash.update(s.generation.to_le_bytes());
        hash.update(purpose.ordinal().to_le_bytes());
        hash
    }
}

impl super::Service {
    /// Bind the invariant part of a service to its profile. The absolute
    /// floors and DAA deadlines come from the already signed opening. Bind
    /// the lead before release rather than a particular generation's date.
    pub fn edge_commitment(self, purpose: RecoveryPurpose) -> io::Result<Hash64> {
        use sha3::{Digest, Sha3_512};
        let mut template = self;
        let lane = &mut template.lane;
        lane.freeze_from_daa = lane.release_daa.checked_sub(lane.freeze_from_daa)
            .filter(|lead| *lead > 0).ok_or_else(invalid)?;
        lane.release_daa = 0;
        lane.end_daa = 0;
        lane.min_blue = [0; 6];
        let mut hash = Sha3_512::new();
        hash.update(b"MISAKA/TB1/selected-edge-service/v1");
        hash.update(purpose.ordinal().to_le_bytes());
        schedule_key(&mut hash, template);
        Ok(Hash64::from_bytes(hash.finalize().into()))
    }

    fn matches_opening(
        self, purpose: RecoveryPurpose, round: &crate::palw_tb1::rebootstrap::RecoveryRound, required: Hash64,
    ) -> io::Result<()> {
        if self.lane.min_blue != round.vss_and_freeze_blue || self.lane.release_daa != round.release_from_daa
            || self.lane.end_daa != round.deadline_exclusive_daa || self.edge_commitment(purpose)? != required {
            return Err(invalid());
        }
        Ok(())
    }
}

/// Check before the first reservation as well as on restart. Never adjust
/// the supplied calendar to make a mismatching booking fit. Invalid paid
/// terms reserve nothing and cannot stop an independent ROLE handover.
fn checked_services<'a>(
    ids: [Hash64; 3],
    rounds: &[crate::palw_tb1::rebootstrap::RecoveryRound; 3],
    role: super::Service,
    paid: Option<super::Paid<'a>>,
) -> io::Result<(Option<super::Paid<'a>>, bool)> {
    role.matches_opening(RecoveryPurpose::Role, &rounds[2], ids[2])?;
    if let Some(p) = &paid {
        if p.exec.matches_opening(RecoveryPurpose::Exec, &rounds[0], ids[0]).is_err()
            || p.panel.matches_opening(RecoveryPurpose::Panel, &rounds[1], ids[1]).is_err()
        {
            return Ok((None, true));
        }
    }
    Ok((paid, false))
}

/// The retained freeze can explain its own exclusive ROLE marker only.
/// It remains an occupied block for both paid services. Never infer a
/// receipt from the marker tag or the block's inclusion alone.
fn role_occupancy(
    native: &dyn ConsensusApi,
    block: &crate::block::Block,
    freeze: Option<&crate::palw_tb1::common_role::CommonRoleFreeze>,
) -> io::Result<[bool; 3]> {
    let source = block.header.hash;
    let mut carriers = block.transactions.iter().enumerate().skip(1)
        .filter(|(_, tx)| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE);
    let first = carriers.next();
    let Some(f) = freeze.filter(|f| f.block == source) else {
        return Ok([first.is_some(); 3]);
    };
    let (index, tx) = first.ok_or_else(invalid)?;
    let mut expected = b"TB1CRF01".to_vec();
    expected.extend_from_slice(f.ready_cut.as_byte_slice());
    borsh::to_writer(&mut expected, &f.terms)?;
    if carriers.next().is_some() || tx.inputs.is_empty() || !tx.id_is_current() || tx.payload != expected
        || native.get_selected_parent_hash(source).map_err(io::Error::other)? != f.parent
    {
        return Err(invalid());
    }
    let path = native.get_virtual_chain_from_block(source, Some(1)).map_err(io::Error::other)?;
    let [child] = path.added.as_slice() else { return Err(invalid()) };
    let header = native.get_header(*child).map_err(io::Error::other)?;
    if !path.removed.is_empty() || crate::hashing::header::hash(&header) != *child
        || native.get_selected_parent_hash(*child).map_err(io::Error::other)? != source
        || !header.direct_parents().contains(&source)
    {
        return Err(invalid());
    }
    let data = native.get_block_acceptance_data(*child).map_err(io::Error::other)?;
    let coinbase = block.transactions.first().filter(|t| t.is_coinbase() && t.id_is_current()).ok_or_else(invalid)?;
    initial::check_acceptance(&data, source, index.try_into().map_err(io::Error::other)?, tx.id(), coinbase.id(),
        block.header.accepted_id_merkle_root, header.accepted_id_merkle_root)?;
    Ok([true, true, false])
}

/// Load from one selected view, then release its history guard before
/// consulting ancestry or VSS. None denotes an original contract only.
/// An unmaterialized or stale booking cannot authorize legacy signing.
pub fn from_selected(
    params: &Params, native: &dyn ConsensusApi, tip: Hash64, assignment: Hash64,
) -> io::Result<Option<Projection>> {
    // Compatibility for callers asking specifically for the successor
    // booking. A live G1 still owns its signed cuts, never a synthetic CHO.
    Ok(match read_selected(params, native, tip, assignment, false)? {
        Some(holder::Evidence::Successor(projection)) => Some(projection),
        Some(holder::Evidence::Initial(..) | holder::Evidence::Direct(..)) | None => None,
    })
}

fn read_selected(
    params: &Params, native: &dyn ConsensusApi, tip: Hash64, assignment: Hash64, require_live: bool,
) -> io::Result<Option<holder::Evidence>> {
    use super::book::branch::{Branch, Prefix};
    let Some(rules) = params.palw_tb1_generation else { return Ok(None) };
    if rules.edge_commitments.is_none() { return Ok(None); }
    let epoch = stable(native, tip)?;
    let mut live_initial = None;
    let mut snapshot = None;
    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
        if snapshot.is_some() || state.last_point().is_none_or(|p| p.block != tip) {
            return Err(invalid());
        }
        let round = common_round_ref(assignment, RecoveryPurpose::Role);
        let decision = state.tb1_generation_decision(assignment)?;
        if let Some(first) = state.tb1_common_direct_start()? {
            if params.palw_tb1_direct.is_none() { return Err(invalid()); }
            if first.assignment == assignment {
                if decision.is_some() || first.service_from_daa < rules.activation_daa { return Err(invalid()); }
                live_initial = initial::live_source(
                    rules.activation_daa, first.service_from_daa, first.service_until_exclusive,
                    state.last_point().ok_or_else(invalid)?.daa_score, state.tb1_current_common_handover()?.is_some(), first.block,
                )?;
                if require_live && live_initial.is_none() { return Err(io::ErrorKind::WouldBlock.into()); }
                snapshot = Some(None);
                return Ok(());
            }
        } else if params.palw_tb1_direct.is_some() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        // G1 predates successor decisions. Retained legacy successors may
        // also lack a decision, but need a receipt and pre-Fence reservation.
        if decision.is_none()
            && let Some(first) = state.tb1_common_initial_recovery()?.filter(|r| r.terms.assignment() == assignment)
        {
            live_initial = initial::live_source(
                rules.activation_daa, first.terms.valid_from_daa, first.terms.terms.service_until_exclusive,
                state.last_point().ok_or_else(invalid)?.daa_score, state.tb1_current_common_handover()?.is_some(), first.block,
            )?;
            if require_live && first.terms.valid_from_daa >= rules.activation_daa && live_initial.is_none() {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            snapshot = Some(None);
            return Ok(());
        }
        let Some(_) = decision.filter(|d| d.rules == rules.id()) else {
            let hand = state.tb1_common_handover(round)?.ok_or_else(invalid)?;
            let reservation = state.tb1_stage_reservation(assignment)?.ok_or_else(invalid)?;
            if hand.assignment != assignment || reservation.accepted_daa >= rules.activation_daa {
                return Err(invalid());
            }
            snapshot = Some(None);
            return Ok(());
        };
        let (fields, base, saved, terms, charge) = state.tb1_edge_replay_input(assignment)?;
        // replay authenticates the signed opening and checks all three
        // commitments. Its rejected paid result invalidates a stored row.
        let freeze = state.tb1_common_role_freeze(round)?;
        if freeze.as_ref().is_some_and(|f| f.round != round) { return Err(invalid()); }
        snapshot = Some(Some((fields, base, saved, terms, freeze, charge)));
        Ok(())
    })?;
    if stable(native, tip)? != epoch { return Err(io::ErrorKind::WouldBlock.into()); }
    if let Some(source) = live_initial {
        if params.palw_tb1_direct.is_some() {
            return initial::verify_direct(params, native, tip, assignment, source, epoch).map(Some);
        }
        let (receipt, keys) = initial::verify_live(params, native, tip, assignment, source, epoch)?;
        return Ok(Some(holder::Evidence::Initial(receipt, keys)));
    }
    let Some((fields, base_edge, saved, terms, freeze, charge)) = snapshot.ok_or_else(invalid)? else { return Ok(None) };
    let (prior, funding, paid) = saved.replay_inputs(assignment.as_bytes(), terms)?;
    let prefix = Prefix { genesis: fields[0].as_bytes(), accepting_child: fields[3].as_bytes(),
        handover_root: fields[4].as_bytes(), base_edge };
    let before = Branch::from_prefix(prefix, prior)?;
    let projection = replay_lanes(View::Live, params, native, tip, assignment, fields[3], Some(before.snapshot()), None,
        |_, _, _| Ok((terms.role, funding, paid, false)), |block| {
        role_occupancy(native, block, freeze.as_ref())
    })?;
    if projection.import_epoch != Some(epoch) || !projection.booking_fits(charge) || projection.book != saved
        || projection.receipt.selected.handover_block != fields[2]
        || projection.receipt.selected.rules_id != fields[5]
        || projection.receipt.selected.reservation != fields[6]
        || projection.round(RecoveryPurpose::Role)? != fields[7]
        || matches!(projection.progress.paid, Err(_))
    {
        return Err(invalid());
    }
    projection.check_view(native)?;
    Ok(Some(holder::Evidence::Successor(projection)))
}

#[cfg(test)]
mod profile_tests {
    use super::*;
    use crate::palw_tb1::rebootstrap::RecoveryRound;
    use super::super::{Funding, Lane, Paid, Service, Slot};

    fn candidate() -> Paid<'static> {
        let service = Service {
            lane: Lane {
                start_edges: 1, phase_edges: [48, 16, 16, 16], min_blue: [11, 12, 13, 14, 15, 16],
                freeze_from_daa: 60, release_daa: 63, end_daa: 70, max_edges: 122,
            },
            first_freeze: 112, rates: [1; 4], demand: [[1; 9]; 5],
        };
        Paid {
            exec: service, panel: service,
            funding: Funding { owner: [7; 64], coins: &[], duties: &[] },
            follow_on: [Slot { start: 1, end: 2, load: [1; 9] }; 3],
        }
    }

    #[test]
    fn first_booking_checks_signed_dates_and_profile_before_reserving() {
        let role = candidate().exec;
        let ids = [RecoveryPurpose::Exec, RecoveryPurpose::Panel, RecoveryPurpose::Role]
            .map(|purpose| role.edge_commitment(purpose).unwrap());
        let rounds = std::array::from_fn(|_| RecoveryRound {
            vss_and_freeze_blue: role.lane.min_blue, release_from_daa: 63,
            deadline_exclusive_daa: 70, freeze_policy: ids[0],
        });
        let check = |role, paid| checked_services(ids, &rounds, role, paid);
        assert!(matches!(check(role, Some(candidate())), Ok((Some(_), false))));
        assert!(matches!(check(role, None), Ok((None, false))));
        let mut wrong = role;
        wrong.lane.min_blue[5] += 1;
        assert!(check(wrong, None).is_err());
        let mut wrong = role;
        wrong.lane.freeze_from_daa -= 1;
        assert!(check(wrong, None).is_err());
        let mut wrong = role;
        wrong.demand[0][3] += 1;
        assert!(check(wrong, None).is_err());
        let mut swapped = ids;
        swapped.swap(0, 2);
        assert!(checked_services(swapped, &rounds, role, None).is_err());
        for change in 0..4 {
            let mut p = candidate();
            match change {
                0 => p.exec.rates[1] += 1,
                1 => p.panel.lane.end_daa += 1,
                2 => {
                    p.exec.lane.release_daa += 1;
                    p.exec.lane.freeze_from_daa += 1;
                }
                _ => p.panel.first_freeze += 1,
            }
            assert!(matches!(check(role, Some(p)), Ok((None, true))));
        }
    }
}
