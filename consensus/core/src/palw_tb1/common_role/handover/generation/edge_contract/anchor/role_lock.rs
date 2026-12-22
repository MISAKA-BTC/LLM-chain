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

fn pinned(params: &Params, state: &PalwChainStateV2, native: &dyn ConsensusApi, assignment: Hash64) -> io::Result<Projection> {
    let tip = state.last_point().ok_or_else(invalid)?.block;
    let (fields, base_edge, saved, terms, charge) =
        state.tb1_edge_replay_input(assignment).map_err(|e| if e.kind() == io::ErrorKind::WouldBlock { invalid() } else { e })?;
    let bound = terms.role.lane.max_edges;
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
        |block| role_occupancy(native, block, None),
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

fn ready_at(
    projection: &Projection,
    native: &dyn ConsensusApi,
    source: &RoleSource,
    blue: u64,
    daa: u64,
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
    let projection = pinned(params, state, native, source.plan_id())?;
    let ready = ready_at(&projection, native, &source, blue, daa)?;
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
        let projection = pinned(params, state, native, source.plan_id())?;
        let ready = ready_at(&projection, native, &source, blue, daa)?;
        if expected_cut != ready.cut {
            return Err(invalid());
        }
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
        let ready = ready_at(projection, native, source, blue, daa)?;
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
