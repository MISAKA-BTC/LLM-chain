//! Live checks for the unactivated succession contract. Only this path may
//! construct a new event. Snapshot replay does not confer admission authority.
//! Native callers resolve the candidate, parent, stable clocks and UTXOs on
//! one branch, after ordinary transaction and witness validation.
use super::*;
use crate::{
    api::ConsensusApi,
    mass::{UtxoCell, calc_storage_mass},
    palw_mode_v2::{PALW_MIRRORED_STANDARD_TX_MASS, PalwConsensusMode},
    palw_native_carriage_v22::{NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22},
    palw_native_resource_v1::NativeDecodeErrorV1,
    palw_state_v2::{PalwRcoreGateV1, palw_bond_may_take_work_v2, palw_rcore_gate_room_v1},
    palw_tb1::{
        common_role::{
            handover::{
                conditional,
                restart::succession::{election::Publication, registration},
            },
            intent::succession::Scope,
        },
        publication::PublicationLimits,
        qualification::Tb1Qualification,
        rebootstrap::RecoveryPurpose,
        release_batch_carrier::signed_successor_rows,
        releases::{Tb1ReleaseContext, Tb1ReleaseCut},
        verify_accepted_body,
        winner_capacity::funded_control_envelope,
    },
    tx::PopulatedTransaction,
};
use std::collections::BTreeMap;

fn body_error(error: NativeDecodeErrorV1<()>) -> io::Error {
    match error {
        NativeDecodeErrorV1::Decode(()) => invalid(),
        NativeDecodeErrorV1::Resource(reason) => io::Error::other(reason.to_string()),
    }
}

fn ancestor(native: &dyn ConsensusApi, low: Hash64, high: Hash64) -> io::Result<()> {
    ensure(low == high || native.is_chain_ancestor_of(low, high).map_err(io::Error::other)?)
}

/// A paired or returning intake is built only by validating selected native
/// carriers in order. No conversion from a deserialized Roster is provided.
/// The owner must feed every accepted carrier and discard orphaned prefixes.
pub(crate) struct AdmissionIndex {
    roster: Roster,
    last: Option<Edge>,
}

impl AdmissionIndex {
    pub(crate) fn new(normal: Scope, independent: Option<Scope>) -> io::Result<Self> {
        Ok(Self { roster: Roster::new(normal, independent)?, last: None })
    }

    /// Read-only access for fee reservations and generating the candidate
    /// roots on the same stable UTXO view. No roster replacement is possible.
    pub(crate) fn roster(&self) -> &Roster {
        &self.roster
    }

    pub(crate) fn admit(
        &mut self,
        params: &Params,
        state: &PalwChainStateV2,
        native: &dyn ConsensusApi,
        edge: Edge,
        tx: &Transaction,
        lookup: impl FnMut(&TransactionOutpoint) -> io::Result<Option<UtxoEntry>>,
    ) -> io::Result<()> {
        let scope = self.roster.scope(0)?;
        let t = scope.transition();
        edge.selected(params, state, t)?;
        edge.valid(self.last)?;
        let block = native.get_block(edge.child.block).map_err(io::Error::other)?;
        verify_accepted_body(&block, edge.child.block).map_err(body_error)?;
        ensure(
            native.get_selected_parent_hash(edge.child.block).map_err(io::Error::other)? == edge.parent
                && block.header.daa_score == edge.child.at.daa
                && block.header.blue_score == edge.child.at.blue
                && block.transactions.iter().filter(|candidate| candidate.id() == tx.id()).eq(std::iter::once(tx)),
        )?;
        if let Some(last) = self.last {
            ancestor(native, last.child.block, edge.parent)?;
        }
        if self.roster.scope(1).is_ok() {
            ensure(!state.tb1_succession_claimed(scope.authority) && state.tb1_succession(t)?.is_none())?;
        } else {
            let selected = CheckedSuccession::selected(params, state, t, edge)?;
            let State::Recovering(start) = selected.record.state else { return Err(invalid()) };
            ensure(
                scope.authority == start.assignment
                    && scope.rules == selected.contract().rules
                    && scope.window.open.reached(start.at)
                    && covers(edge.stable.at, start.at)
                    && selected.contract().calendar.recovery_term.contains(edge.child.at),
            )?;
        }
        self.roster.admit(params, state, edge.child.at, tx, lookup)?;
        self.last = Some(edge);
        Ok(())
    }

    /// The stable UTXO view must refer to the same cut as the native state.
    /// Recompute both intersections before publishing either candidate root.
    fn population(
        self,
        params: &Params,
        native: &dyn ConsensusApi,
        edge: Edge,
        roots: &[Hash64],
        mut lookup: impl FnMut(&TransactionOutpoint) -> io::Result<Option<UtxoEntry>>,
    ) -> io::Result<Population> {
        let last = self.last.ok_or_else(invalid)?;
        ensure(covers(edge.stable.at, last.child.at) && roots.len() == 1 + usize::from(self.roster.scope(1).is_ok()))?;
        ancestor(native, last.child.block, edge.stable.block)?;
        ancestor(native, edge.stable.block, edge.parent)?;
        let mut candidates: [Vec<CommonRoleSeat>; 2] = Default::default();
        let mut root = None;
        native.palw_tb1_read_schedule_state(edge.parent, edge.stable.block, &mut |cut| {
            ensure(root.is_none() && cut.last_point().is_some_and(|p| p.block == edge.stable.block))?;
            let mut rows: [Vec<CommonRoleSeat>; 2] = Default::default();
            for (i, expected) in roots.iter().enumerate() {
                let frozen = self.roster.freeze(params, cut, edge.stable.at, i == 1, &mut lookup)?;
                ensure(frozen.root == *expected)?;
                rows[i] = frozen.candidates.clone();
            }
            candidates = rows;
            root = Some(cut.state_root());
            Ok(())
        })?;
        Ok(Population { roster: self.roster, candidates, root: root.ok_or_else(invalid)?, cut: edge.stable })
    }
}

/// Reject an unserviceable registration promise before either draw.
fn registration_envelope(params: &Params, budget: &Budget) -> io::Result<(NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22)> {
    let native = NativeCarriageMassParamsV22::from_consensus_params(params);
    let mut envelope = NativeCarrierEnvelopeV22 { max_payload_bytes: registration::BYTES as u64, ..funded_control_envelope() };
    let mass = native.non_contextual_envelope(&envelope).map_err(|_| invalid())?;
    envelope.max_storage_mass = mass.max();
    let bytes = mass.transient_mass.checked_div(native.transient_byte_to_mass_factor).ok_or_else(invalid)?;
    let cost = Resources([mass.compute_mass, mass.transient_mass, 7, bytes, bytes, StoredRegistration::BYTES as u64]);
    ensure(
        budget.demand.subtract(cost).is_some()
            && native.packet_mass(&envelope).map_err(|_| invalid())? <= PALW_MIRRORED_STANDARD_TX_MASS,
    )?;
    Ok((native, envelope))
}

fn incumbent(params: &Params, state: &PalwChainStateV2, c: &Contract) -> io::Result<CommonVssEpoch> {
    let epoch = CommonVssEpoch::from_state(state)?.ok_or_else(invalid)?;
    let policy = params.palw_tb1_stage_capacity_policy().filter(|p| p.authenticated_handover).ok_or_else(invalid)?;
    let duty = state.tb1_common_service_duty(epoch.assignment).map_err(io::Error::other)?.ok_or_else(invalid)?;
    ensure(
        epoch.assignment == c.transition.predecessor
            && epoch.epoch_number.checked_add(1) == Some(c.transition.generation)
            && epoch.authority_id == Some(c.authority)
            && epoch.capacity_policy == Some(policy.id())
            && conditional::holder_root(&epoch.keys)? == c.holder_root
            && c.calendar.certification.close.daa <= duty.service_until_exclusive
            && state.tb1_cohort_successor(c.authority)?.is_none(),
    )?;
    Ok(epoch)
}

impl CheckedSuccession {
    /// Always reopen the exact selected prefix. No method accepts a supplied
    /// SelectedSuccession, Record, Action or cached authorization receipt.
    fn selected(params: &Params, state: &PalwChainStateV2, t: Transition, edge: Edge) -> io::Result<SelectedSuccession> {
        edge.selected(params, state, t)?;
        let selected = state.tb1_succession(t)?.ok_or_else(invalid)?;
        edge.valid(Some(selected.last))?;
        ensure(selected.contract().transition == t && state.tb1_cohort_successor(selected.contract().authority)?.is_none())?;
        Ok(selected)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn freeze(
        params: &Params,
        state: &PalwChainStateV2,
        native: &dyn ConsensusApi,
        edge: Edge,
        contract: Contract,
        budget: Budget,
        index: AdmissionIndex,
        lookup: impl FnMut(&TransactionOutpoint) -> io::Result<Option<UtxoEntry>>,
    ) -> io::Result<Self> {
        edge.selected(params, state, contract.transition)?;
        contract.validate().map_err(|_| invalid())?;
        ensure(
            state.tb1_succession(contract.transition)?.is_none()
                && contract.closed == edge.child.at.daa
                && budget.id(contract.transition, contract.rules) == contract.reservations,
        )?;
        budget.check_live(params, state, edge.child.at.daa)?;
        registration_envelope(params, &budget)?;
        let epoch = incumbent(params, state, &contract)?;
        ensure(epoch.authenticated_at(native, edge.parent)?)?;
        let roots = [contract.ordinary.candidates, contract.independent.candidates];
        let population = index.population(params, native, edge, &roots, lookup)?;
        Self::open_origin(state, Origin { edge, contract, population, budget })
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare_return(
        params: &Params,
        state: &PalwChainStateV2,
        native: &dyn ConsensusApi,
        t: Transition,
        edge: Edge,
        freeze: ReturnFreeze,
        index: AdmissionIndex,
        lookup: impl FnMut(&TransactionOutpoint) -> io::Result<Option<UtxoEntry>>,
    ) -> io::Result<Self> {
        let selected = Self::selected(params, state, t, edge)?;
        let State::Recovering(start) = selected.record.state else { return Err(invalid()) };
        ensure(covers(edge.stable.at, start.at) && freeze.closed == edge.child.at.daa)?;
        freeze.plan(selected.contract(), start.assignment).map_err(|_| invalid())?;
        selected.origin.budget.check_live(params, state, edge.child.at.daa)?;
        let pool = index.population(params, native, edge, &[freeze.lane.candidates], lookup)?;
        Self::append(state, t, Event { edge, action: Action::PrepareReturn(Box::new((freeze, pool))) })
    }

    /// Resolve the batch from its selected block, not from a holder-supplied
    /// list. The earlier stability point must already authenticate the close
    /// before the original release floor. The qualification is the native VSS
    /// verifier's output for that round, including all qualified dealers.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn publish(
        params: &Params,
        state: &PalwChainStateV2,
        native: &dyn ConsensusApi,
        t: Transition,
        edge: Edge,
        p: Purpose,
        stable_before_release: Hash64,
        batch: Hash64,
        q: &Tb1Qualification<'_>,
    ) -> io::Result<Self> {
        let selected = Self::selected(params, state, t, edge)?;
        let c = selected.contract();
        ensure(selected.lanes[p as usize].is_none() && q.roster_root().ok() == Some(selected.active(p)?.as_bytes()))?;
        let (lane, close, freeze) = match (&selected.record.state, p) {
            (State::Pending, Purpose::Ordinary | Purpose::Independent) => {
                let lane = if p == Purpose::Ordinary { &c.ordinary } else { &c.independent };
                (lane, selected.origin.edge.child, c.freeze(p).map_err(|_| invalid())?)
            }
            (State::Preparing(_, plan), Purpose::Return) => {
                let f = &selected.returning.as_ref().ok_or_else(invalid)?.0;
                // PrepareReturn is the last legitimate event before this release.
                ensure(selected.last.child.at.daa == f.closed && c.calendar.recovery_term.contains(edge.child.at))?;
                (&f.lane, selected.last.child, plan.freeze)
            }
            _ => return Err(invalid()),
        };
        ensure(covers(edge.stable.at, close.at) && (lane.release_from..lane.release_until).contains(&edge.child.at.daa))?;
        ancestor(native, close.block, stable_before_release)?;
        ancestor(native, stable_before_release, batch)?;
        ancestor(native, batch, edge.parent)?;
        let stable = native.get_header(stable_before_release).map_err(io::Error::other)?;
        let block = native.get_block(batch).map_err(io::Error::other)?;
        verify_accepted_body(&block, batch).map_err(body_error)?;
        let header = &block.header;
        ensure(
            stable.daa_score < lane.release_from
                && (lane.release_from..edge.child.at.daa).contains(&header.daa_score)
                && native.palw_tb1_batch_parent_stable(edge.parent, stable_before_release, close.block, RecoveryPurpose::Role)?,
        )?;
        let (pool, i) = selected.population(p)?;
        let candidates = pool.roster.reopen_frozen(i, &pool.candidates[i], pool.cut.block, pool.root, pool.cut.at, lane.candidates)?;
        let mut limits = PublicationLimits::for_native_batch(usize::try_from(params.max_block_mass).map_err(|_| invalid())?, q)?;
        limits.records = limits.records.min(4);
        let cut = Tb1ReleaseCut {
            context: Tb1ReleaseContext { round_ref: q.round_ref(), freeze_id: freeze.as_bytes(), qual_root: q.root() },
            closed_at: close.at.daa,
            stable_at: stable.daa_score,
            release_from: lane.release_from,
            deadline_exclusive: lane.release_until,
            certificate_at: edge.child.at.daa,
        };
        let releases = signed_successor_rows(&block, limits, true)?;
        let rows: BTreeMap<_, _> =
            releases.iter().enumerate().map(|(ordinal, row)| (ordinal, row.signed_at(header.daa_score))).collect();
        let source = Publication { candidates: &candidates, batch, cut, qualification: q, rows: &rows, limits };
        let proof = match p {
            Purpose::Ordinary | Purpose::Independent => c.elect_stored(p, source),
            Purpose::Return => selected.returning.as_ref().ok_or_else(invalid)?.0.elect_stored(c, &selected.record, source),
        }
        .map_err(|_| invalid())?;
        Self::append(state, t, Event { edge, action: Action::Publish(Box::new(proof)) })
    }

    pub(crate) fn approve(
        params: &Params,
        state: &PalwChainStateV2,
        t: Transition,
        edge: Edge,
        p: Purpose,
        packet: &[u8],
        mut unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
    ) -> io::Result<Self> {
        let selected = Self::selected(params, state, t, edge)?;
        let c = selected.contract();
        let lane = selected.lane(p)?;
        ensure(lane.approval.is_none() && covers(edge.stable.at, lane.publication.at))?;
        let statement = lane.draw.statement(c, &selected.record.state).map_err(|_| invalid())?;
        let root = selected.active(p)?;
        let proof = match (&selected.record.state, p) {
            (State::Pending, Purpose::Ordinary) => {
                let epoch = incumbent(params, state, c)?;
                let receipt =
                    Accepted::at_parent(params, state, &statement, edge.child.block, edge.parent, edge.child.at, packet, unspent)?;
                StoredApproval::from_accepted(receipt, &epoch.keys, root)?
            }
            (State::Preparing(start, _), Purpose::Return) => {
                ensure(c.calendar.recovery_term.contains(edge.child.at) && covers(edge.stable.at, start.at))?;
                let recovery = selected.lane(Purpose::Independent)?;
                let mut keys = [[0; 2592]; 4];
                let duty = state.tb1_common_service_duty(start.assignment).map_err(io::Error::other)?.ok_or_else(invalid)?;
                ensure(statement.certification.close.daa <= duty.service_until_exclusive)?;
                for (i, row) in start.seats.iter().enumerate() {
                    ensure(usize::from(row.slot) == i && duty.seats[i] == (row.seat.operator, row.seat.bond))?;
                    let index = recovery.registrations.iter().position(|r| r == row).ok_or_else(invalid)?;
                    keys[i] = recovery.originals.get(index).ok_or_else(invalid)?.binding().signing_key;
                }
                ensure(conditional::holder_root(&keys)? == start.holder_root)?;
                let receipt = Accepted::from_quorum(&statement, &keys, edge.child.block, edge.parent, edge.child.at, packet, |i| {
                    state.tb1_mining_duty_backed(start.assignment, i, edge.child.at.daa, &mut unspent).map_err(io::Error::other)
                })?;
                StoredApproval::from_accepted(receipt, &keys, root)?
            }
            _ => return Err(invalid()),
        };
        Self::append(state, t, Event { edge, action: Action::Approve(p, Box::new(proof)) })
    }

    /// The native witness spends the original registration coin. Lookup for
    /// that input is pre-debit, and for the service bond is post-debit.
    pub(crate) fn register(
        params: &Params,
        state: &PalwChainStateV2,
        t: Transition,
        edge: Edge,
        p: Purpose,
        tx: &Transaction,
        mut lookup: impl FnMut(&TransactionOutpoint) -> io::Result<Option<UtxoEntry>>,
    ) -> io::Result<Self> {
        let selected = Self::selected(params, state, t, edge)?;
        selected.active(p)?;
        let lane = selected.lane(p)?;
        ensure(covers(edge.stable.at, lane.publication.at))?;
        let ([input], [change]) = (tx.inputs.as_slice(), tx.outputs.as_slice()) else { return Err(invalid()) };
        let entry = lookup(&input.previous_outpoint)?.ok_or_else(invalid)?;
        let (native, envelope) = registration_envelope(params, &selected.origin.budget)?;
        ensure(
            input.signature_script.len() as u64 == envelope.max_signature_script_bytes
                && calc_storage_mass(
                    false,
                    std::iter::once(UtxoCell::from(&entry)),
                    std::iter::once(UtxoCell::from(change)),
                    native.storage_mass_parameter,
                ) == Some(tx.mass()),
        )?;
        native.check_transaction(&envelope, &PopulatedTransaction::new(tx, vec![entry.clone()])).map_err(|_| invalid())?;
        let history = History { accepted: &lane.registrations, root: lane.root, stable: edge.stable.at };
        let receipt = selected.record.register(
            selected.contract(),
            &lane.draw,
            history,
            &selected.population(p)?.0.roster,
            params,
            state,
            edge.child.block,
            edge.child.at,
            tx,
            |point| {
                if *point == input.previous_outpoint { Ok(Some(entry.clone())) } else { lookup(point) }
            },
        )?;
        let root = receipt.new_root;
        let saved = StoredRegistration::capture(receipt, tx, state)?;
        Self::append(state, t, Event { edge, action: Action::Register(p, Box::new(saved), root) })
    }

    /// Replay the original promotion decisions and certificate first. Then
    /// check the four exact lots at this parent, without needing the former
    /// signers online or spending a registration input for a second time.
    pub(crate) fn start(
        params: &Params,
        state: &PalwChainStateV2,
        t: Transition,
        edge: Edge,
        mut unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
    ) -> io::Result<Self> {
        let selected = Self::selected(params, state, t, edge)?;
        selected.origin.budget.check_live(params, state, edge.child.at.daa)?;
        let (_, start, terms) = selected.start(edge)?;
        ensure(
            state.tb1_common_service_duty(start.assignment).map_err(io::Error::other)?.is_none()
                && state.tb1_stage_reservation(start.assignment)?.is_none(),
        )?;
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return Err(invalid()) };
        let parent = state.last_point().ok_or_else(invalid)?;
        for row in &start.seats {
            let seat = row.seat;
            let bond = state.bond(&seat.bond).ok_or_else(invalid)?;
            let reserved = state.bmr1_source_checked_v1(seat.bond).map_err(io::Error::other)?.map_or(0, |s| s.reserved);
            ensure(
                bond.operator_id == seat.operator
                    && bond.registered_daa <= parent.daa_score
                    && palw_bond_may_take_work_v2(bond, bundle.state.min_collateral_sompi())
                    && state.bond_freeze_of_v1(&seat.bond).is_none()
                    && bond.collateral.checked_sub(reserved).is_some_and(|n| n >= terms.exposure_sompi)
                    && unspent(&seat.bond.0).is_some_and(|amount| amount >= bond.collateral)
                    && palw_rcore_gate_room_v1(
                        state,
                        &bundle.state,
                        &seat.bond,
                        edge.child.at.daa,
                        params.palw_settled_anchor_depth,
                        PalwRcoreGateV1::Work,
                    ) >= u128::from(terms.exposure_sompi),
            )?;
        }
        Self::append(state, t, Event { edge, action: Action::Start(Box::new(start)) })
    }

    pub(crate) fn expire(params: &Params, state: &PalwChainStateV2, t: Transition, edge: Edge) -> io::Result<Self> {
        let selected = Self::selected(params, state, t, edge)?;
        selected.record.expire(selected.contract(), edge.stable.at).map_err(|_| invalid())?;
        Self::append(state, t, Event { edge, action: Action::Expire })
    }
}
