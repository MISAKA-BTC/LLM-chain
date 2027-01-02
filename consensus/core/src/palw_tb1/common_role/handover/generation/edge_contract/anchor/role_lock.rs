//! Candidate-parent ROLE freeze. No virtual sink or local signing state is
//! consulted here. The original round remains the ledger lookup key.
use super::super::book::branch::{Branch, Prefix};
use super::*;
use crate::palw_tb1::{
    common_role::{CommonRoleFreeze, CommonRoleTerms, RoleSource},
    vss_public::successor_ready::{SuccessorReadyCut, review_edge_ready},
};
use crate::tx::TransactionOutpoint;

pub fn applies(params: &Params, state: &PalwChainStateV2, source: &RoleSource) -> io::Result<bool> {
    let Some(rules) = params.palw_tb1_generation.filter(|r| r.edge_commitments.is_some()) else { return Ok(false) };
    if !matches!(source, RoleSource::Common(_)) {
        return Ok(false);
    }
    Ok(state.tb1_generation_decision(source.plan_id())?.is_some_and(|d| d.rules == rules.id()))
}

pub(super) enum Target {
    Fees,
    Role,
    Joint,
    Exec,
    Panel(Hash64),
}

pub(super) fn replay_parent(
    params: &Params,
    state: &PalwChainStateV2,
    native: &dyn ConsensusApi,
    assignment: Hash64,
    target: Target,
) -> io::Result<Projection> {
    let tip = state.last_point().ok_or_else(invalid)?.block;
    let (fields, base_edge, saved, terms, charge) =
        state.tb1_edge_replay_input(assignment).map_err(|e| if e.kind() == io::ErrorKind::WouldBlock { invalid() } else { e })?;
    let bound = match target {
        Target::Fees => terms
            .paid
            .map(|(_, exec, panel)| exec.lane.max_edges.max(panel.lane.max_edges))
            .unwrap_or(0)
            .max(terms.role.lane.max_edges),
        Target::Role => terms.role.lane.max_edges,
        Target::Joint => terms.paid.ok_or_else(invalid)?.1.first_freeze.checked_sub(2).ok_or_else(invalid)?,
        Target::Exec => terms.paid.ok_or_else(invalid)?.1.lane.max_edges,
        Target::Panel(_) => terms.paid.ok_or_else(invalid)?.2.lane.max_edges,
    };
    if bound == 0 || bound > 1_000_000 {
        return Err(invalid());
    }
    let (child, path) =
        cursor::admission_path(fields[2].as_bytes(), tip.as_bytes(), bound, |bytes| selected_step(native, fields[2], bytes))?;
    if child != fields[3].as_bytes() {
        return Err(invalid());
    }
    let (prior, funding, paid) = saved.replay_inputs(assignment.as_bytes(), terms)?;
    let prefix = Prefix { genesis: fields[0].as_bytes(), accepting_child: child, handover_root: fields[4].as_bytes(), base_edge };
    let before = Branch::from_prefix(prefix, prior)?;
    let projection = replay_lanes(
        View::Parent(state),
        params,
        native,
        tip,
        assignment,
        fields[3],
        Some(before.snapshot()),
        Some(&path),
        |_, _, _| Ok((terms.role, funding, paid, false)),
        |block| {
            let mut occupied = role_occupancy(native, block, None)?;
            // Only the already accepted EXEC of this exact preparation can
            // occupy its own lane. Other service collisions remain visible.
            if let Target::Panel(exec) = target
                && block.hash() == exec
            {
                occupied[0] = false;
            }
            Ok(occupied)
        },
    )?;
    if projection.import_epoch.is_some()
        || projection.service_cursor.0 != tip
        || projection.progress.paid.is_err()
        || !projection.booking_fits(charge)
        || projection.book != saved
        || projection.receipt.selected.state_root != state.state_root()
        || projection.round(RecoveryPurpose::Role)? != fields[7]
    {
        return Err(invalid());
    }
    state.tb1_reopen_edge_booking(&projection)?;
    Ok(projection)
}

/// Reuse the authenticated parent replay, without requiring a freeze.
/// Past the bounded window the reservation stays locked but no longer
/// authorizes a VSS fee. A missing history read still propagates.
pub(crate) fn fee_parent(
    params: &Params,
    state: &PalwChainStateV2,
    native: &dyn ConsensusApi,
    assignment: Hash64,
) -> io::Result<Option<Projection>> {
    match replay_parent(params, state, native, assignment, Target::Fees) {
        Ok(projection) => Ok(Some(projection)),
        Err(e) if e.kind() == io::ErrorKind::InvalidData => Ok(None),
        Err(e) => Err(e),
    }
}

fn ready_at(
    projection: &Projection,
    native: &dyn ConsensusApi,
    source: &RoleSource,
    blue: u64,
    daa: u64,
    expected: Option<Hash64>,
) -> io::Result<SuccessorReadyCut> {
    let RoleSource::Common(epoch) = source else { return Err(invalid()) };
    let s = projection.receipt.selected;
    let cuts = &projection.progress.role;
    if epoch.assignment != s.assignment
        || epoch.epoch_number != s.generation
        || epoch.activated_at != s.handover_block
        || epoch.authority_id != Some(s.authority)
    {
        return Err(invalid());
    }
    let phases = cuts.freeze_prefix(s.state_block.as_bytes(), blue, daa).ok_or_else(invalid)?;
    // Never replay a different signed history from the one named by the
    // candidate and reserved in its authorization budget.
    if expected.is_some_and(|cut| cut.as_bytes() != phases[4].block) {
        return Err(invalid());
    }
    let purpose = RecoveryPurpose::Role;
    let lane = projection.terms[purpose.ordinal() as usize].ok_or_else(invalid)?.lane;
    let span = lane.phase_edges.into_iter().try_fold(0u64, u64::checked_add).ok_or_else(invalid)?;
    review_edge_ready(native, epoch, purpose, projection.round(purpose)?, phases, span)
}

/// Template hint only. No signing rights and no access to a live sink.
pub fn template_cut(
    params: &Params,
    state: &PalwChainStateV2,
    native: &dyn ConsensusApi,
    tip: Hash64,
    blue: u64,
    daa: u64,
) -> io::Result<Hash64> {
    let source = RoleSource::selected(state)?.ok_or_else(invalid)?;
    if !applies(params, state, &source)?
        || state.last_point().map(|p| p.block) != Some(tip)
        || state.tb1_common_role_freeze(source.round())?.is_some()
        || state.tb1_common_role_assignment(source.round())?.is_some()
        || daa >= source.schedule().release_from_daa
    {
        return Err(invalid());
    }
    let projection = replay_parent(params, state, native, source.plan_id(), Target::Role)?;
    let ready = ready_at(&projection, native, &source, blue, daa, None)?;
    if ready.qualified_dealers().count() < 3 {
        return Err(invalid());
    }
    Ok(ready.cut)
}

/// Only a complete, fresh reconstruction can create a ledger update.
#[derive(Clone)]
pub struct Checked {
    frozen: CommonRoleFreeze,
    parent_root: Hash64,
    blue: u64,
    daa: u64,
}

impl Checked {
    pub fn verify(
        params: &Params,
        state: &PalwChainStateV2,
        native: &dyn ConsensusApi,
        expected_cut: Hash64,
        terms: CommonRoleTerms,
        block: Hash64,
        blue: u64,
        daa: u64,
        unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
    ) -> io::Result<Self> {
        let source = RoleSource::selected(state)?.ok_or_else(invalid)?;
        if !applies(params, state, &source)?
            || state.tb1_common_role_freeze(source.round())?.is_some()
            || state.tb1_common_role_assignment(source.round())?.is_some()
        {
            return Err(invalid());
        }
        let projection = replay_parent(params, state, native, source.plan_id(), Target::Role)?;
        let ready = ready_at(&projection, native, &source, blue, daa, Some(expected_cut))?;
        let frozen = CommonRoleFreeze::from_qualified_parent(params, state, &source, &ready, terms, block, daa, unspent)
            .map_err(|_| invalid())?;
        Ok(Self { frozen, parent_root: state.state_root(), blue, daa })
    }

    pub(crate) fn check_parent(&self, state: &PalwChainStateV2) -> io::Result<()> {
        if self.parent_root != state.state_root() || state.last_point().map(|p| p.block) != Some(self.frozen.parent) {
            return Err(invalid());
        }
        Ok(())
    }

    pub(crate) fn take(self, blue: u64, daa: u64) -> io::Result<CommonRoleFreeze> {
        if self.blue != blue || self.daa != daa {
            return Err(invalid());
        }
        Ok(self.frozen)
    }
}

// The producer cannot use the result as a Checked update. Validation
// reconstructs the entire projection from its own literal candidate parent.
pub struct Preview {
    ready: SuccessorReadyCut,
    parent: Hash64,
    root: Hash64,
    assignment: Hash64,
    blue: u64,
    daa: u64,
}

impl Preview {
    pub fn read(projection: &Projection, native: &dyn ConsensusApi, source: &RoleSource, blue: u64, daa: u64) -> io::Result<Self> {
        projection.check_view(native)?;
        let ready = ready_at(projection, native, source, blue, daa, None)?;
        projection.check_view(native)?;
        let selected = projection.receipt.selected;
        Ok(Self { ready, parent: selected.state_block, root: selected.state_root, assignment: selected.assignment, blue, daa })
    }
    pub fn payload(
        self,
        params: &Params,
        state: &PalwChainStateV2,
        source: &RoleSource,
        terms: CommonRoleTerms,
        blue: u64,
        daa: u64,
        unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
    ) -> io::Result<Vec<u8>> {
        if (blue, daa) != (self.blue, self.daa)
            || state.state_root() != self.root
            || state.last_point().map(|p| p.block) != Some(self.parent)
            || source.plan_id() != self.assignment
            || !applies(params, state, source)?
        {
            return Err(invalid());
        }
        let freeze =
            CommonRoleFreeze::from_qualified_parent(params, state, source, &self.ready, terms, Hash64::default(), daa, unspent)
                .map_err(|_| invalid())?;
        let mut bytes = b"TB1CRF01".to_vec();
        bytes.extend_from_slice(self.ready.cut.as_byte_slice());
        borsh::to_writer(&mut bytes, &freeze.terms)?;
        Ok(bytes)
    }
}

fn check_frozen(
    native: &dyn ConsensusApi,
    epoch: &crate::palw_tb1::vss_public::successor_ready::CommonVssEpoch,
    freeze: &CommonRoleFreeze,
    round: Hash64,
    lane: super::super::Lane,
    positions: [super::super::Header; 6],
) -> io::Result<SuccessorReadyCut> {
    let [a, b, c, d, e, f] = positions;
    if f.block != freeze.block.as_bytes()
        || f.parent != freeze.parent.as_bytes()
        || e.block != freeze.ready_cut.as_bytes()
        || freeze.round != epoch.round_ref(RecoveryPurpose::Role)
        || round == freeze.round
        || freeze.terms.policy_root() != epoch.plan.rounds[2].freeze_policy
    {
        return Err(invalid());
    }
    let span = lane.phase_edges.into_iter().try_fold(0u64, u64::checked_add).ok_or_else(invalid)?;
    let ready = review_edge_ready(native, epoch, RecoveryPurpose::Role, round, [a, b, c, d, e], span)?;
    if crate::palw_tb1::common_role::qualification_root(&ready).map_err(|_| invalid())? != freeze.qual_root
        || ready.qualified_dealers().fold(0u8, |m, d| m | (1 << d)) != freeze.qualified_dealer_mask
    {
        return Err(invalid());
    }
    Ok(ready)
}

impl Projection {
    /// Release signing needs both the historic qualification and a current
    /// selected view. The live projection already checked marker acceptance.
    pub fn frozen_role_ready(
        &self,
        native: &dyn ConsensusApi,
        epoch: &crate::palw_tb1::vss_public::successor_ready::CommonVssEpoch,
        freeze: &CommonRoleFreeze,
    ) -> io::Result<SuccessorReadyCut> {
        self.check_view(native)?;
        let selected = self.receipt.selected;
        if self.admission_generation.is_some()
            || selected.assignment != epoch.assignment
            || selected.authority != epoch.authority_id.ok_or_else(invalid)?
            || selected.handover_block != epoch.activated_at
            || selected.generation != epoch.epoch_number
        {
            return Err(invalid());
        }
        let ready = check_frozen(
            native,
            epoch,
            freeze,
            self.round(RecoveryPurpose::Role)?,
            self.terms[2].ok_or_else(invalid)?.lane,
            self.progress.role.positions().ok_or_else(invalid)?,
        )?;
        self.check_view(native)?;
        Ok(ready)
    }
}

/// This value cannot be built by substituting a timing preview for a frozen
/// ledger entry. The caller must still verify the release batch and authority.
pub(crate) struct Reopened(pub(crate) SuccessorReadyCut);

pub(crate) fn reopen(
    params: &Params,
    state: &PalwChainStateV2,
    native: &dyn ConsensusApi,
    source: &RoleSource,
    freeze: &CommonRoleFreeze,
) -> io::Result<Reopened> {
    use super::super::{Cuts, Header, Status};
    use sha3::Digest;
    let RoleSource::Common(epoch) = source else { return Err(invalid()) };
    let tip = state.last_point().ok_or_else(invalid)?.block;
    let purpose = RecoveryPurpose::Role;
    if !applies(params, state, source)?
        || state.tb1_common_role_freeze(source.round())?.is_none_or(|r| r.id() != freeze.id() || r.block != freeze.block)
        || state.tb1_common_role_assignment(source.round())?.is_some()
        || (tip != freeze.block && !native.is_chain_ancestor_of(freeze.block, tip).map_err(io::Error::other)?)
    {
        return Err(invalid());
    }
    let (fields, _, _, terms, _) = state
        .tb1_edge_replay_input(epoch.assignment)
        .map_err(|e| if e.kind() == io::ErrorKind::WouldBlock { invalid() } else { e })?;
    let service = terms.role;
    let ids = params.palw_tb1_generation.and_then(|p| p.edge_commitments).ok_or_else(invalid)?;
    service.matches_opening(purpose, source.schedule(), ids[2])?;
    let bound = service.lane.max_edges;
    if bound == 0 || bound > 1_000_000 || fields[2] != epoch.activated_at {
        return Err(invalid());
    }
    let (first, path) =
        cursor::admission_path(fields[2].as_bytes(), freeze.block.as_bytes(), bound, |bytes| selected_step(native, fields[2], bytes))?;
    if first != fields[3].as_bytes() {
        return Err(invalid());
    }
    let (receipt, _, _) = accepted_with_opening(View::Parent(state), params, native, tip, epoch.assignment, fields[3], |_, _| Ok(()))?;
    let mut hash = receipt.round_prefix(purpose);
    schedule_key(&mut hash, service);
    if Hash64::from_bytes(hash.finalize().into()) != fields[7] {
        return Err(invalid());
    }
    let origin = Header { block: first, parent: fields[2].as_bytes(), blue: receipt.accepting_blue, daa: receipt.accepting_daa };
    let mut cuts = Cuts::with_floor(origin, service.lane, service.rates, service.first_freeze).map_err(|_| invalid())?;
    for id in path {
        let step = selected_step(native, fields[2], id)?;
        let status =
            cuts.advance(Header { block: id, parent: step.parent, blue: step.blue, daa: step.daa }, false).map_err(|_| invalid())?;
        if status != if id == freeze.block.as_bytes() { Status::TimingOnly } else { Status::Pending } {
            return Err(invalid());
        }
    }
    Ok(Reopened(check_frozen(native, epoch, freeze, fields[7], service.lane, cuts.positions().ok_or_else(invalid)?)?))
}
