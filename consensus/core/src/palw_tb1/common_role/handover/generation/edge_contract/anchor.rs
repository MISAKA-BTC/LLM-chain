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
    let origin = state.tb1_common_initial_recovery()?.ok_or_else(invalid)?;
    if origin.terms.genesis != rules.genesis
        || origin.terms.valid_from_daa < rules.activation_daa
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
    let check_tip = || -> io::Result<()> {
        if native.get_checked_sink_v1().map_err(io::Error::other)? != tip {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    };
    check_tip()?;
    let mut observed = None;
    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
        if observed.is_some() {
            return Err(invalid());
        }
        observed = Some(selected(params, state, assignment)?);
        Ok(())
    })?;
    let anchor = observed.ok_or_else(invalid)?;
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
        payload = Some(bytes);
        Ok(())
    })?;
    let payload = payload.ok_or_else(invalid)?;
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
    check_tip()?;
    Ok(AcceptedHandover {
        selected: anchor,
        transaction_id: tx.id(),
        signed_hash: crate::hashing::tx::hash(tx),
        accepting_child: child,
        accepting_blue: header.blue_score,
        accepting_daa: header.daa_score,
        handover_committed_root: header.palw_state_root,
    })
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
    import_epoch: u64,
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
    let epoch = stable(native, tip)?;
    let prefix = checkpoint.prefix();
    let child = Hash64::from_bytes(prefix.accepting_child);
    let base = prefix.base_edge;
    let receipt = accepted(params, native, tip, assignment, child)?;
    let terms = [paid.as_ref().map(|p| p.exec), paid.as_ref().map(|p| p.panel), Some(role)];
    if prefix.genesis != receipt.selected.genesis.as_bytes() || prefix.handover_root != receipt.handover_committed_root.as_bytes() {
        return Err(invalid());
    }
    let mut book = checkpoint.book().clone();
    let mut progress = super::project(&mut book, &receipt, base, role, funding, paid).map_err(|_| invalid())?;
    let mut parent = child;
    // Read bounded pages, stopping as soon as no cut can still be filled.
    // In particular there is no history scan from genesis on restart.
    while parent != tip && progress.pending() {
        let path = native.get_virtual_chain_from_block(parent, Some(64)).map_err(io::Error::other)?;
        if !path.removed.is_empty() || path.added.is_empty() || path.added.len() > 64 {
            return Err(invalid());
        }
        for id in path.added {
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
            progress.observe(header, occupied(&block)?).map_err(|_| invalid())?;
            parent = id;
            if parent == tip || !progress.pending() {
                break;
            }
        }
    }
    if (parent != tip && !native.is_chain_ancestor_of(parent, tip).map_err(io::Error::other)?) || stable(native, tip)? != epoch {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(Projection { before: checkpoint, receipt, book, progress, terms, import_epoch: epoch })
}

/// Commit to the rules before reading any VSS outcome. A future Blue score
/// and an operator-selected replacement freeze never enter this identity.
fn schedule_key(hash: &mut sha3::Sha3_512, terms: super::Service) {
    use sha3::Digest;
    let lane = terms.lane;
    for n in [lane.start_edges, terms.first_freeze, lane.freeze_from_daa, lane.release_daa, lane.end_daa, lane.max_edges]
        .into_iter()
        .chain(lane.phase_edges)
        .chain(lane.min_blue)
        .chain(terms.rates)
        .chain(terms.demand.into_iter().flatten())
    {
        hash.update(n.to_le_bytes());
    }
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
        if stable(native, self.receipt.selected.state_block)? != self.import_epoch {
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
        let a = self.receipt;
        let s = a.selected;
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
            a.transaction_id,
            a.signed_hash,
            a.accepting_child,
            a.handover_committed_root,
        ] {
            hash.update(id.as_byte_slice());
        }
        hash.update(s.generation.to_le_bytes());
        hash.update(purpose.ordinal().to_le_bytes());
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
        if stable(native, tip)? != self.import_epoch {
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
        if stable(native, tip)? != self.import_epoch {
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

    pub(crate) fn check_view(&self, native: &dyn ConsensusApi) -> io::Result<()> {
        if stable(native, self.receipt.selected.state_block)? != self.import_epoch {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    }
}
pub mod initial;
