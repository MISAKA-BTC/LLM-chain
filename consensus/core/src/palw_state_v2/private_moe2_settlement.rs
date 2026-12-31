//! Private post-block accounting. The caller owns the block delta, the branch's
//! settlement book and the authenticated claim release. No public object dispatch.
//! Only the integration harness may mutate a detached settlement book. Native
//! replay uses fold_exec_award_v1 and the complete transition delta, including GC2.
use super::*;
use crate::block::Block;
use crate::coinbase::{MOE2_EXEC_AWARD_MARKER_TAG, coinbase_payload_extra_data, private_moe2_award_marker};
use crate::config::params::Params;
use crate::palw_bond_budget_v1::{PALW_BUDGET_TABLE_CLAIMS_V1, PalwBudgetClaimRowV1, palw_bond_budget_export_cap_v1};
use crate::palw_mode_v2::PalwConsensusMode;
use crate::palw_model_market_v1::moe2::{
    Moe2ModelAllocation, Moe2RegisteredModel, Moe2RewardSplit,
    award_reference::{Moe2AwardReference, Moe2AwardSource},
    settlement::{
        Moe2ExecSlot, Moe2NativeExecSettlement, Moe2Position, Moe2PreDrawQuote, Moe2SettledReward, Moe2SettlementBook,
        Moe2SettlementError, Moe2SettlementFunding, Moe2SettlementUndo, Moe2WorkerRelease,
    },
};
use crate::palw_settlement_liability_v1::PalwSettlementTermsSourcedV1;
use crate::palw_tb1::qf1_work_carrier::{CertifiedQf1Work, work_disclosure};
use crate::tx::TransactionOutput;

mod gc2;
pub(super) use gc2::{assert_gc2_settlement_consistency, check_gc2_settlement_record};

/// Block-owned input. The owner verifies the closure, signed set and effective
/// mining eligibility before constructing it. The fold binds it to its exact
/// parent and candidate and journals all reservations or refuses the block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moe2ExecCloseV1 {
    pub gc2_panel_reservations: std::collections::BTreeMap<u64, super::gc2_panel_v2::PanelExecReservationV2>,
    pub selected_parent: Hash64,
    pub parent_state_root: Hash64,
    pub block: Hash64,
    pub blue_score: u64,
    pub daa_score: u64,
    pub private_from: u64,
    pub slots: Vec<Moe2ExecSlot>,
    pub timed_winner_contracts: bool,
    pub winner_service_windows: std::collections::BTreeMap<u64, (u64, u64, crate::palw_tb1::winner_capacity::ServiceVector)>,
    pub winner_slots: std::collections::BTreeMap<u64, u64>,
    /// (combined old-opening demand, original signed stock limit), only in a
    /// post-fence close. This is verified candidate input, never a stored row.
    pub preceding_stock: Option<(u64, u64)>,
    pub shared_court_slots: std::collections::BTreeSet<u64>,
    pub winner_periodic_stages: std::collections::BTreeMap<u64, crate::palw_tb1::winner_capacity::PeriodicCourtStages>,
    pub planned_court_close_bound: Option<u64>,
    pub winner_marker_calendars: std::collections::BTreeMap<u64, (u8, u64)>,
}

impl Moe2ExecCloseV1 {
    pub(super) fn all_slots_are_winners(&self) -> bool {
        !self.slots.is_empty()
            && self.slots.len() == self.winner_slots.len()
            && self.slots.iter().all(|slot| self.winner_slots.get(&slot.slot).is_some_and(|bytes| *bytes > 0))
    }
}

pub(super) fn fold_exec_close_v1(
    builder: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    point: &PalwBlockContextV2,
    close: &Moe2ExecCloseV1,
) -> Result<(), PalwStateV2Error> {
    use super::palw_bond_budget_fold_v1::PalwBudgetGrowthV1;
    let public_winners = builder.extras.testnet_winner_contracts
        && close.all_slots_are_winners()
        && builder.state.tb1_winner_close_assignment(close.block).is_some();
    if !(builder.extras.private_moe2_registration || public_winners)
        || point.daa_score < close.private_from
        || (point.block, point.blue_score, point.daa_score) != (close.block, close.blue_score, close.daa_score)
        || parent.last_point().map(|p| p.block) != Some(close.selected_parent)
        || parent.state_root() != close.parent_state_root
        || (close.timed_winner_contracts && !close.winner_service_windows.keys().eq(close.winner_slots.keys()))
        || (!close.timed_winner_contracts && !close.winner_service_windows.is_empty())
        || close
            .shared_court_slots
            .iter()
            .any(|slot| !close.gc2_panel_reservations.contains_key(slot) || !close.winner_marker_calendars.contains_key(slot))
        || close.gc2_panel_reservations.keys().any(|slot| !close.winner_service_windows.contains_key(slot))
        || close.winner_periodic_stages.keys().any(|slot| !close.winner_marker_calendars.contains_key(slot))
        || close
            .winner_marker_calendars
            .keys()
            .any(|slot| !close.winner_slots.contains_key(slot) || !close.winner_service_windows.contains_key(slot))
        || close.winner_slots.keys().any(|slot| close.slots.binary_search_by_key(slot, |s| s.slot).is_err())
        || close.slots.windows(2).any(|pair| pair[0].slot >= pair[1].slot)
        || close.slots.iter().any(|slot| (slot.close, slot.close_daa) != (close.block, close.daa_score))
    {
        return Err(PalwStateV2Error::DeltaMismatch("MOE2 EXEC close differs from candidate context or slot order"));
    }
    let policy = &builder.params.bond_budget().ok_or(PalwStateV2Error::DeltaMismatch("MOE2 EXEC has no budget policy"))?.policy;
    if !close.winner_slots.is_empty() {
        let stock = if close.timed_winner_contracts {
            builder.extras.winner_material_stock
        } else {
            builder.extras.winner_material_stock_bytes
        };
        if let Some((demand, ceiling)) = close.preceding_stock {
            builder
                .state
                .check_winner_material_stock(point.daa_score, [demand].into_iter(), Some(ceiling))
                .map_err(PalwStateV2Error::DeltaMismatch)?;
        }
        builder
            .state
            .check_winner_material_stock(point.daa_score, close.winner_slots.values().copied(), stock)
            .map_err(PalwStateV2Error::DeltaMismatch)?;
    }
    let mut planned_turns = std::collections::BTreeMap::new();
    if close.timed_winner_contracts {
        let mut batch = Vec::new();
        for slot in &close.slots {
            if !close.winner_slots.contains_key(&slot.slot) {
                continue;
            }
            let Some(&(period, width)) = close.winner_marker_calendars.get(&slot.slot) else {
                continue;
            };
            let (_, last_hard, demand) = close.winner_service_windows[&slot.slot];
            batch.push((last_hard, demand, period, width));
        }
        if !batch.is_empty() {
            let capacity = builder
                .extras
                .winner_service_capacity
                .ok_or(PalwStateV2Error::DeltaMismatch("clocked EXEC has no adopted Court service capacity"))?;
            let limit = builder
                .state
                .winner_service_room_at(point.blue_score, point.daa_score, capacity, builder.extras.winner_tb1_mass_partition)
                .map_err(|why| PalwStateV2Error::CourtCapacityRefused(why.into()))?;
            let use_shared = !close.shared_court_slots.is_empty();
            let mut turns = if use_shared {
                // Pending pre-fence originals keep their historical acceptance
                // path, including the complete dealer exclusion interval.
                for (slot_id, (last, demand, period, width)) in close.winner_marker_calendars.keys().zip(&batch) {
                    if !close.shared_court_slots.contains(slot_id) {
                        builder
                            .state
                            .admit_shared_winner_service(point.daa_score, *last, *demand, limit, *period, *width)
                            .map_err(|why| PalwStateV2Error::CourtCapacityRefused(why.into()))?;
                    }
                }
                let stages: Vec<_> = close
                    .winner_marker_calendars
                    .keys()
                    .map(|id| close.winner_periodic_stages.get(id).map(|s| (*s, close.winner_service_windows[id].0)))
                    .collect();
                let bytes = close
                    .winner_slots
                    .values()
                    .try_fold(0u64, |n, &b| n.checked_add(b))
                    .ok_or(PalwStateV2Error::DeltaMismatch("shared Court stock overflows"))?;
                builder.state.preview_shared_court_admission(
                    point.blue_score,
                    point.daa_score,
                    limit,
                    bytes,
                    &batch,
                    &stages,
                    close.planned_court_close_bound,
                )
            } else {
                builder.state.preview_shared_winner_slots(point.daa_score, limit, &batch)
            }
            .map_err(|why| PalwStateV2Error::CourtCapacityRefused(why.into()))?;
            if !use_shared && !close.winner_periodic_stages.is_empty() {
                let (_, _, period, width) = batch[0];
                let slots: Vec<_> = close
                    .winner_marker_calendars
                    .keys()
                    .map(|slot| close.winner_periodic_stages.get(slot).map(|stages| (*stages, close.winner_service_windows[slot].0)))
                    .collect();
                turns = builder
                    .state
                    .plan_court_phases(point.blue_score, point.daa_score, period, width, &slots, close.planned_court_close_bound)
                    .map_err(|why| PalwStateV2Error::CourtCapacityRefused(why.into()))?;
            }
            planned_turns.extend(close.winner_marker_calendars.keys().copied().zip(turns));
        }
    }
    let staged_original_cutoff = if close.winner_periodic_stages.is_empty() {
        None
    } else {
        let receipt = builder
            .state
            .tb1_exec_close_receipt(close.block)
            .filter(|receipt| receipt.selected_parent() == close.selected_parent)
            .ok_or(PalwStateV2Error::DeltaMismatch("staged Original window has no EXEC close receipt"))?;
        let rounds = parent
            .tb1_prepared_mining_pair(receipt.preparation, close.selected_parent)
            .map_err(|_| PalwStateV2Error::DeltaMismatch("invalid staged Original preparation"))?
            .ok_or(PalwStateV2Error::DeltaMismatch("missing staged Original preparation"))?;
        let cutoff = rounds.panel().close_blue_score;
        if cutoff <= point.blue_score {
            return Err(PalwStateV2Error::DeltaMismatch("staged Original cutoff does not follow EXEC close"));
        }
        Some(cutoff)
    };
    for slot in &close.slots {
        if let Some(&material_bytes) = close.winner_slots.get(&slot.slot) {
            // The signed close was checked on its selected parent. Recheck the
            // decision identity after this block's accepted model operations.
            let cut = builder.extras.current_protocol_cut;
            let accepted = parent.effective_admission_receipt_at_cut(slot.quote.model, point.daa_score, cut);
            if !accepted.is_some_and(|(_, vote)| vote.yes)
                || builder.state.effective_admission_receipt_at_cut(slot.quote.model, point.daa_score, cut) != accepted
            {
                return Err(PalwStateV2Error::DeltaMismatch("winner model decision changed before reserving funds"));
            }
            if close.timed_winner_contracts {
                let (first_hard, last_hard, demand) = close.winner_service_windows[&slot.slot];
                let capacity = builder
                    .extras
                    .winner_service_capacity
                    .ok_or(PalwStateV2Error::DeltaMismatch("clocked EXEC has no adopted Court service capacity"))?;
                super::palw_court_capacity_fold_v1::reserve_winner_stock(
                    builder,
                    point,
                    slot.quote.model,
                    slot.quote.deadline,
                    slot.reservation_key(),
                    material_bytes,
                    first_hard,
                    last_hard,
                )?;
                super::palw_court_capacity_fold_v1::reserve_winner_service_vector_with_calendar(
                    builder,
                    point,
                    slot.quote.deadline,
                    slot.reservation_key(),
                    last_hard,
                    demand,
                    capacity,
                    planned_turns.get(&slot.slot).copied(),
                    close.winner_periodic_stages.get(&slot.slot).copied(),
                    close.planned_court_close_bound,
                    close.shared_court_slots.contains(&slot.slot),
                )?;
                if let Some(cutoff) = staged_original_cutoff.filter(|_| close.winner_periodic_stages.contains_key(&slot.slot)) {
                    super::palw_court_capacity_fold_v1::record_original_cutoff(
                        builder,
                        slot.quote.deadline,
                        slot.reservation_key(),
                        cutoff,
                    )?;
                }
            } else {
                super::palw_court_capacity_fold_v1::reserve_winner_court_bucket(
                    builder,
                    point,
                    slot.quote.model,
                    slot.quote.deadline,
                    slot.reservation_key(),
                    material_bytes,
                )?;
            }
        }
        let refuse = |why| PalwStateV2Error::BondBudgetRefused(format!("MOE2 EXEC slot {}: {why:?}", slot.slot));
        let (capital, ask) = slot
            .quote
            .budget_ask_at_state(
                builder.params,
                close.private_from,
                &builder.state,
                point.daa_score,
                builder.extras.current_protocol_cut,
            )
            .map_err(refuse)?;
        builder
            .bond_budget_op(PalwBudgetGrowthV1::point(), |budget, _, writes| {
                slot.reserve_budget(budget, policy, capital, ask, writes)
            })?
            .ok_or(PalwStateV2Error::DeltaMismatch("MOE2 EXEC has no native budget"))?
            .map_err(refuse)?;
        if let Some(booking) = close.gc2_panel_reservations.get(&slot.slot) {
            super::gc2_panel_v2::fold_exec_reservation_v2(builder, parent, point, slot, booking)?;
        }
    }
    if !close.winner_marker_calendars.is_empty()
        && let Some(route) = builder.state.kernel_route.as_ref()
    {
        super::palw_court_capacity_fold_v1::validate_service_vector_snapshot(route).map_err(PalwStateV2Error::DeltaMismatch)?;
    }
    Ok(())
}

/// Recipient bonds and amounts selected by the accepted claim's worker plan.
/// The block owner supplies the authenticated Miner and Panel legs in plan order.
#[derive(Clone, Copy)]
pub struct Moe2ExecWorkerPayees<'a> {
    pub miner: PalwBondKeyV2,
    pub panel: &'a [(PalwBondKeyV2, u64)],
}

/// An award resolved by the block owner on the candidate's selected-parent
/// history. The owner authenticates eligibility, Gate C and the winning right,
/// derives the canonical work identity and validates the distinct coinbase
/// output range assigned to each award.
pub struct Moe2ExecAwardV1<'a> {
    pub claim: Hash64,
    pub position: Moe2Position,
    pub release: Moe2WorkerRelease,
    pub slot: &'a Moe2ExecSlot,
    pub work: Hash64,
    pub payees: Moe2ExecWorkerPayees<'a>,
    pub worker_start: usize,
}

impl Moe2ExecAwardV1<'_> {
    /// Candidate intent for an independently authenticated winning right.
    /// The block hash is finalized after placing this marker in the coinbase.
    pub fn coinbase_marker(&self, genesis: Hash64, selected_parent: Hash64, attempt: &[u8; 32]) -> [u8; 72] {
        let mut hash = blake2b_simd::Params::new().hash_length(64).key(b"misaka-palw/private/moe2/award-marker/v1").to_state();
        hash.update(genesis.as_byte_slice())
            .update(selected_parent.as_byte_slice())
            .update(&self.position.point.blue_score.to_le_bytes())
            .update(&self.position.point.daa_score.to_le_bytes())
            .update(&self.position.ordinal.to_le_bytes())
            .update(self.claim.as_byte_slice())
            .update(attempt)
            .update(self.work.as_byte_slice())
            .update(self.slot.reservation_key().as_byte_slice())
            .update(&(self.worker_start as u64).to_le_bytes());
        let release = self.release;
        for value in [
            release.reward,
            release.miner_now,
            release.panel_now,
            release.liability_until,
            release.signed_hard_deadline,
            release.material_ttl_until,
            release.retire_not_before,
        ] {
            hash.update(&value.to_le_bytes());
        }
        hash.update(&[u8::from(release.vest_until.is_some())]);
        if let Some(until) = release.vest_until {
            hash.update(&until.to_le_bytes());
        }
        let miner = self.payees.miner.0;
        hash.update(miner.transaction_id.as_byte_slice())
            .update(&miner.index.to_le_bytes())
            .update(&(self.payees.panel.len() as u64).to_le_bytes());
        for (bond, amount) in self.payees.panel {
            hash.update(bond.0.transaction_id.as_byte_slice()).update(&bond.0.index.to_le_bytes()).update(&amount.to_le_bytes());
        }
        let mut marker = [0; 72];
        marker[..MOE2_EXEC_AWARD_MARKER_TAG.len()].copy_from_slice(MOE2_EXEC_AWARD_MARKER_TAG);
        marker[MOE2_EXEC_AWARD_MARKER_TAG.len()..].copy_from_slice(hash.finalize().as_bytes());
        marker
    }
}

/// Branch-owned evidence and the authenticated price-anchor state for the
/// ordinary retaining fold. It borrows the validated candidate body directly.
pub struct Moe2ExecAwardInputV1<'a> {
    pub config: &'a Params,
    pub quote_anchor: &'a PalwChainStateV2,
    pub price: Moe2QuoteAnchorV1,
    pub block: &'a Block,
    /// Canonical attempt from the independently authenticated winning Original.
    pub attempt: [u8; 32],
    pub award: Moe2ExecAwardV1<'a>,
    /// Mandatory for a recorded TB1 close. Carries the work identity only.
    pub certified_work: Option<CertifiedQf1Work<'a>>,
}

/// Price-state commitment resolved on the award candidate's own branch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Moe2QuoteAnchorV1 {
    parent: Hash64,
    preparation: Hash64,
    anchor: Hash64,
    root: Hash64,
    reservation: Hash64,
    minimal: bool,
}

impl Moe2QuoteAnchorV1 {
    pub fn is_minimal(&self) -> bool {
        self.minimal
    }
    /// New Jobs freeze price before Ready. The accepted child authenticates
    /// that original post-state independently of the later execution entropy.
    pub fn resolve_minimal(
        params: &crate::config::params::Params,
        parent: &PalwChainStateV2,
        anchor: &PalwChainStateV2,
        path: &crate::palw_gc2::header::Gc2AcceptedAncestryV1,
        reference: &Moe2AwardReference,
        slot: &Moe2ExecSlot,
    ) -> std::io::Result<Self> {
        let bad = || {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "minimal price differs from its original signed Job or accepted history",
            )
        };
        let point = parent.last_point().ok_or_else(bad)?;
        let child = path.child();
        if path.tip() != point.block
            || path.anchor().block() != slot.quote.quote_anchor
            || child.parent() != slot.quote.quote_anchor
            || anchor.last_point().map(|p| p.block) != Some(slot.quote.quote_anchor)
            || crate::palw_fork_choice_rule_e_leaf_v3::palw_committed_state_root_v2(anchor, params) != child.parent_palw_commitment()
        {
            return Err(bad());
        }
        let close = parent.fast_exec_close(slot.close)?.ok_or_else(bad)?;
        let entry = close.close.rows.get(usize::try_from(slot.slot).map_err(|_| bad())?).ok_or_else(bad)?;
        let registration = crate::palw_tb1::exec_registration::ExecRegistration::inspect_context(&entry.context).map_err(|_| bad())?;
        let offer = parent.fast_cycle_offer(entry.offer)?.ok_or_else(bad)?;
        let held = reference.parent_reservation(parent, point.daa_score).map_err(|_| bad())?;
        if registration.key != slot.registration
            || registration.quote != Some(slot.quote)
            || offer.offer.version != 2
            || offer.offer.review.is_none()
            || offer.offer.source_anchor != slot.quote.quote_anchor
            || offer.offer.job.quote != slot.quote
            || !slot.matches_budget_acceptance(held).map_err(|_| bad())?
            || reference.close != slot.close
            || reference.slot != slot.slot
            || reference.reservation != slot.reservation_key()
        {
            return Err(bad());
        }
        Ok(Self {
            parent: point.block,
            preparation: child.block(),
            anchor: slot.quote.quote_anchor,
            root: anchor.state_root(),
            reservation: slot.reservation_key(),
            minimal: true,
        })
    }
    pub fn state_block_for(&self, selected_parent: Hash64) -> Option<Hash64> {
        (self.parent == selected_parent).then_some(self.anchor)
    }

    /// Validate and retain the recovered price state under its allocation owner.
    pub fn retain_price_state(
        &self,
        state: crate::palw_native_resource_v1::NativeChainStateV1,
    ) -> Result<crate::palw_native_resource_v1::NativeChainStateV1, PalwStateV2Error> {
        use crate::palw_native_resource_v1::NativeTransitionReservationV1;
        if state.last_point().map(|point| point.block) != Some(self.anchor) {
            return Err(PalwStateV2Error::DeltaMismatch("MOE2 price state is at a different block"));
        }
        let (state, mut reservation) =
            NativeTransitionReservationV1::take_state_v1(state).map_err(PalwStateV2Error::NativeResource)?;
        let previous = reservation.requests_v1();
        if reservation.state_root_v2(&state).map_err(PalwStateV2Error::NativeResource)? != self.root {
            return Err(PalwStateV2Error::DeltaMismatch("MOE2 price state differs from the preparation header"));
        }
        reservation.restore_requests_v1(previous).map_err(PalwStateV2Error::NativeResource)?;
        Ok(reservation.finish_state_envelope_v1(state))
    }

    /// The EXEC owner supplies the preparation block committed by the
    /// authenticated allocation. Its selected parent's post-state set the quote.
    pub fn resolve(
        native: &dyn crate::api::ConsensusApi,
        parent: Hash64,
        preparation: Hash64,
        slot: &Moe2ExecSlot,
    ) -> std::io::Result<Self> {
        use std::io::Error;
        let header = native.get_header(preparation).map_err(Error::other)?;
        let anchor = native.get_ghostdag_data(preparation).map_err(Error::other)?.selected_parent;
        Self::resolve_on_history(parent, preparation, &header, anchor, slot, |ancestor, descendant| {
            native.is_chain_ancestor_of(ancestor, descendant).map_err(Error::other)
        })
    }

    /// Pin the price to the original preparation header using the caller's
    /// local header, selected-parent data, and branch reachability reader.
    pub fn resolve_on_history(
        parent: Hash64,
        preparation: Hash64,
        header: &crate::header::Header,
        anchor: Hash64,
        slot: &Moe2ExecSlot,
        mut is_chain_ancestor: impl FnMut(Hash64, Hash64) -> std::io::Result<bool>,
    ) -> std::io::Result<Self> {
        use std::io::{Error, ErrorKind};
        if anchor != slot.quote.quote_anchor || !is_chain_ancestor(preparation, slot.close)? || !is_chain_ancestor(slot.close, parent)?
        {
            return Err(Error::new(ErrorKind::InvalidData, "MOE2 preparation or close outside the award's selected-parent history"));
        }
        let root = crate::palw_state_proof_v1::state_root_of_pinned_header_v1(header, preparation)
            .map_err(|error| Error::new(ErrorKind::InvalidData, error))?;
        Ok(Self { parent, preparation, anchor, root, reservation: slot.reservation_key(), minimal: false })
    }
}

/// Check the selected parent's certified right and the Court state at the actual payment position.
pub(super) fn check_award_court(
    parent: &PalwChainStateV2,
    current: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    daa: u64,
    claim: Hash64,
    subject: Option<crate::palw_security_certification_v1::Fow1CertificationSubjectV1>,
    miner: PalwBondKeyV2,
) -> Result<Option<crate::palw_security_certification_v1::Fow1CertifiedPaymentV1>, PalwStateV2Error> {
    let mismatch = PalwStateV2Error::DeltaMismatch;
    if current.qf1_terminal_blocks_award(claim) {
        return Err(PalwStateV2Error::DeltaMismatch("native QF1 terminal Court blocks this MOE2 award"));
    }
    match current.qf1_court_outcome_at(claim, daa) {
        Some(Qf1CourtOutcome::ReplayVerified) => {
            let subject = subject
                .filter(|subject| subject.source.claim == claim)
                .ok_or(mismatch("native QF1 Original has no successful Final"))?;
            let payment = subject
                .certified_payment(parent, params, daa)
                .ok_or(mismatch("MOE2 award has no independently certified parent payee"))?;
            if miner != payment.miner || subject.certified_payment(current, params, daa) != Some(payment) {
                return Err(mismatch("MOE2 award miner differs from certified EXEC beneficiary"));
            }
            Ok(Some(payment))
        }
        Some(Qf1CourtOutcome::Pending)
            if current.qf1_original_verification_at(claim, daa) == Some(Qf1OriginalVerification::ReplayApproved) =>
        {
            Err(PalwStateV2Error::DeltaMismatch("native QF1 Original has no successful Final"))
        }
        Some(_) => Err(PalwStateV2Error::DeltaMismatch("native QF1 Original has no authenticated replay")),
        None if subject.is_some() => Err(mismatch("MOE2 award has no admitted QF1 Original")),
        None => Ok(None),
    }
}

pub(super) fn fold_exec_award_v1(
    builder: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    point: &PalwBlockContextV2,
    input: Moe2ExecAwardInputV1<'_>,
) -> Result<(), PalwStateV2Error> {
    use super::{native_writers::NativeWriteQuoteV1, palw_bond_budget_fold_v1::PalwBudgetGrowthV1};
    let Moe2ExecAwardInputV1 { config, quote_anchor, price, block, attempt, award, certified_work } = input;
    let PalwConsensusMode::ConsensusV2(bundle) = &config.palw_consensus_mode else {
        return Err(PalwStateV2Error::DeltaMismatch("MOE2 EXEC award has no consensus configuration"));
    };
    if !builder.extras.private_moe2_registration || &bundle.state != builder.params || award.position.point != *point {
        return Err(PalwStateV2Error::DeltaMismatch("MOE2 EXEC award differs from candidate context"));
    }
    if parent.last_point().map(|point| point.block) != Some(price.parent)
        || quote_anchor.last_point().map(|point| point.block) != Some(price.anchor)
        || award.slot.reservation_key() != price.reservation
        || builder.native_reservation.state_root_v2(quote_anchor).map_err(PalwStateV2Error::NativeResource)? != price.root
    {
        return Err(PalwStateV2Error::DeltaMismatch("MOE2 EXEC award differs from the committed price anchor"));
    }
    let mismatch = PalwStateV2Error::DeltaMismatch;
    let recorded_close = parent.tb1_exec_close_receipt(award.slot.close).is_some();
    let reference = Moe2AwardReference::for_slot(award.claim, attempt, award.slot);
    if recorded_close {
        let work = certified_work.as_ref().ok_or_else(|| mismatch("MOE2 award is missing verified QF1 work"))?;
        let disclosure = work_disclosure(&block.transactions).map_err(mismatch)?;
        work.check_binding(price.parent, reference, disclosure, award.work).map_err(mismatch)?;
        let expected = work.panel_reward_outputs(parent, award.release.panel_now).map_err(mismatch)?;
        if expected != award.payees.panel
            || expected != work.panel_reward_outputs(&builder.state, award.release.panel_now).map_err(mismatch)?
        {
            return Err(mismatch("MOE2 PANEL outputs differ from approved replay seats"));
        }
    } else if certified_work.is_some() {
        return Err(mismatch("MOE2 award has QF1 work without a recorded EXEC close"));
    }
    let refuse = |why| PalwStateV2Error::BondBudgetRefused(format!("MOE2 EXEC award: {why:?}"));
    let payment = check_award_court(
        parent,
        &builder.state,
        builder.params,
        point.daa_score,
        award.claim,
        certified_work.as_ref().map(CertifiedQf1Work::certification_subject),
        award.payees.miner,
    )?;
    if gc2::attempt_consumed(&builder.state, reference)? {
        return Err(refuse(Moe2SettlementError::AttemptAlreadyConsumed));
    }
    if builder.native_writers_tracking_v1() {
        let payees = award.payees.panel.len().saturating_add(1);
        if payees > PALW_V2_MAX_PAYOUTS_PER_BLOCK.saturating_add(1) {
            return Err(refuse(Moe2SettlementError::WorkerOutputsMismatch));
        }
        let leaves = block.transactions.len() as u64;
        let nodes = leaves
            .checked_next_power_of_two()
            .and_then(|width| width.checked_mul(2))
            .ok_or(PalwStateV2Error::DeltaMismatch("MOE2 EXEC transaction Merkle length overflow"))?;
        let mut q = NativeWriteQuoteV1::new("private MOE2 EXEC award");
        q.member::<Hash64, Moe2NativeExecSettlement>(1)?
            .member::<Hash64, ()>(1)?
            .member::<Hash64, Hash64>(1)?
            .member::<[u8; 32], Hash64>(1)?
            .member::<PalwBondKeyV2, ()>(payees as u64)?
            .exact::<Moe2NativeExecSettlement>(1)?
            .exact::<TransactionOutput>(payees as u64)?
            .exact::<u8>((2 * 69 * payees) as u64)?
            .exact::<Hash64>(leaves)?
            .exact::<Hash64>(crate::palw_exec_v2_anchor::PALW_EXEC_V2_MAX_HEADS as u64)?
            .exact::<Option<Hash64>>(nodes)?;
        builder.admit_native_write_v1(q)?;
        builder
            .native_reservation
            .grow_v1(Moe2SettlementBook::native_award_scratch_bytes().map_err(PalwStateV2Error::NativeResource)?)
            .map_err(PalwStateV2Error::NativeResource)?;
    }
    let marker = block
        .transactions
        .first()
        .filter(|tx| tx.is_coinbase())
        .and_then(|tx| coinbase_payload_extra_data(&tx.payload))
        .map(private_moe2_award_marker)
        .transpose()
        .map_err(PalwStateV2Error::DeltaMismatch)?
        .flatten();
    let expected = award.coinbase_marker(config.genesis.hash, price.parent, &attempt);
    if marker.as_ref().map(|hash| hash.as_slice()) != Some(&expected[MOE2_EXEC_AWARD_MARKER_TAG.len()..]) {
        return Err(PalwStateV2Error::DeltaMismatch("MOE2 EXEC award differs from the candidate coinbase marker"));
    }
    let source = Moe2AwardSource::from_transactions(block.transactions.iter())
        .map_err(|error| PalwStateV2Error::DeltaMismatch(error.reason()))?;
    source.reference.check_execution_slot(award.claim, attempt, award.slot).map_err(PalwStateV2Error::DeltaMismatch)?;
    source.reference.check_parent_reservation(parent, point.daa_score).map_err(PalwStateV2Error::DeltaMismatch)?;
    if source
        .open_registration(award.slot.close_daa)
        .map_err(|error| PalwStateV2Error::DeltaMismatch(error.reason()))?
        .is_some_and(|(preparation, slot)| (preparation, &slot) != (price.preparation, award.slot))
    {
        return Err(PalwStateV2Error::DeltaMismatch("private MOE2 award context differs from its resolved slot or preparation"));
    }
    let parent_root = builder.native_reservation.state_root_v2(parent).map_err(PalwStateV2Error::NativeResource)?;
    let model = project_award_model(config, &builder.state, &award.slot.quote, point.daa_score).map_err(refuse)?;
    if let Some(payment) = payment {
        let split = Moe2RewardSplit::additional(award.release.reward);
        let market_export =
            matches!(model.allocation, Moe2ModelAllocation::Additional(_)) && (split.purchase != 0 || split.liquidity != 0);
        payment.check_release(point.daa_score, &award.release, market_export).map_err(mismatch)?;
        if payment.exports_vested_value(&award.release, market_export) {
            let depth = super::palw_settled_anchor_depth_v1(builder.extras);
            for state in [parent, &builder.state] {
                payment.check_anchor_maturity(state, point.daa_score, builder.params.window_court(), depth).map_err(mismatch)?;
            }
        }
    }
    let mut book = Moe2SettlementBook::for_native_award(model, prior_exec_settlement(&builder.entries));
    let slot = award.slot;
    let claim = award.claim;
    let work = award.work;
    builder
        .state
        .admit_private_moe2_exec_award(
            config,
            &mut book,
            *point,
            &builder.entries,
            parent,
            parent_root,
            quote_anchor,
            claim,
            slot,
            work,
            block,
        )
        .map_err(refuse)?;
    builder
        .state
        .check_moe2_award_coinbase(config, *point, award.position, award.release, award.payees, block, award.worker_start)
        .map_err(refuse)?;
    let (before, funding) = builder
        .state
        .private_moe2_funding(config, &book, *point, &builder.entries, claim, award.position, award.release, Some(slot), Some(work))
        .map_err(refuse)?;
    let anchor = slot.quote.quote_anchor;
    let (reward, undo) = builder
        .bond_budget_op(PalwBudgetGrowthV1::point(), |budget, _, writes| {
            book.settle_from_reservation(claim, award.position, anchor, &funding, budget, writes, Some(slot))
        })?
        .ok_or_else(|| refuse(Moe2SettlementError::ReservationMismatch))?
        .map_err(refuse)?;
    super::moe3_order::batch::mdc::history::old_award(
        builder,
        claim,
        work,
        slot.reservation_key(),
        award.payees.miner,
        award.release.reward,
    )?;
    // Full-width consumption is a separate authenticated aux row in this
    // same native journal. Its position precedes the work receipt for redo/undo.
    let gc2 = super::gc2_original_receipt::retain_attempt_consumption(builder, source.reference, work)?;
    builder.reserve_final_journal_v1(2)?;
    builder.state.write_private_moe2_settlement(
        &mut builder.entries,
        before,
        &book,
        &undo,
        reward,
        Some(slot),
        Some(work),
        (!gc2).then_some(attempt),
    );
    Ok(())
}

fn prior_exec_settlement(prefix: &[PalwDeltaEntryV2]) -> Option<Moe2Position> {
    prefix.iter().rev().find_map(|entry| match entry {
        PalwDeltaEntryV2::PrivateMoe2ExecSettlement { record }
        | PalwDeltaEntryV2::PrivateMoe2ExecWorkSettlement { record, .. }
        | PalwDeltaEntryV2::PrivateMoe2AttemptSettlement { record, .. } => Some(record.position),
        _ => None,
    })
}

fn project_award_model(
    config: &Params,
    state: &PalwChainStateV2,
    quote: &Moe2PreDrawQuote,
    daa: u64,
) -> Result<Moe2RegisteredModel, Moe2SettlementError> {
    let class = state.class(&quote.model).ok_or(Moe2SettlementError::UnknownRegistration)?;
    Ok(Moe2RegisteredModel {
        model: quote.model,
        artifact_root: class.artifact_root,
        registration_daa: class.registered_daa,
        owner: class.registrant_bond,
        allocation: quote.allocation_at(config, state, daa)?,
    })
}

// The ordinary clock can release window capacity independently of the
// outstanding liability. Every other funding field must survive until debit.
pub(super) fn same_exec_reservation(original: &PalwBudgetClaimRowV1, current: &PalwBudgetClaimRowV1) -> bool {
    (original.in_window || !current.in_window) && *original == (PalwBudgetClaimRowV1 { in_window: original.in_window, ..*current })
}

pub(super) fn exec_reservation_from_parent(prefix: &[PalwDeltaEntryV2], reservation: Hash64, current: &PalwBudgetClaimRowV1) -> bool {
    for entry in prefix {
        let PalwDeltaEntryV2::BondBudgetRow { table: PALW_BUDGET_TABLE_CLAIMS_V1, key, old, .. } = entry else { continue };
        if key.as_slice() == reservation.as_byte_slice() {
            return old
                .as_deref()
                .and_then(|bytes| borsh::from_slice::<PalwBudgetClaimRowV1>(bytes).ok())
                .is_some_and(|original| same_exec_reservation(&original, current));
        }
    }
    // No earlier write in the block changed this row.
    true
}

/// The private fold journals the one-shot EXEC debit, any market change,
/// and the receipt together. Replay must see that exact debit in this block.
pub(super) fn check_exec_settlement_debit_v1(
    entry: &PalwDeltaEntryV2,
    point: PalwBlockContextV2,
    prefix: &[PalwDeltaEntryV2],
) -> Result<(), PalwStateV2Error> {
    let (record, keyed) = match entry {
        PalwDeltaEntryV2::PrivateMoe2ExecSettlement { record } => (record, false),
        PalwDeltaEntryV2::PrivateMoe2ExecWorkSettlement { record, .. }
        | PalwDeltaEntryV2::PrivateMoe2AttemptSettlement { record, .. } => (record, true),
        _ => return Ok(()),
    };
    let mismatch = || PalwStateV2Error::DeltaMismatch("private MOE2 EXEC settlement lacks its same-block debit");
    if record.position.point != point {
        return Err(mismatch());
    }
    if !record.has_matching_reservation_key() {
        return Err(PalwStateV2Error::DeltaMismatch("private MOE2 EXEC slot does not bind the consumed reservation"));
    }
    let allocation = &record.reward.allocation;
    let total = record.total_reward().ok_or_else(mismatch)?;
    let (through_debit, before_market) = match allocation.market {
        Some(quote) if quote.split.purchase != 0 || quote.split.liquidity != 0 => {
            let Some((PalwDeltaEntryV2::ModelMarket { key, old: Some(old), new: Some(new) }, preceding)) = prefix.split_last() else {
                return Err(mismatch());
            };
            if *key != record.model || *new != quote.after {
                return Err(mismatch());
            }
            (preceding, Some(*old))
        }
        market => (prefix, market.map(|quote| quote.after)),
    };
    if let Some((market, quote)) = before_market.zip(allocation.market)
        && (!quote.reproduced_by(&market, total) || record.permanent_liquidity.is_some_and(|lp| lp.before != market))
    {
        return Err(mismatch());
    }
    let Some((debit, before_debit)) = through_debit.split_last() else { return Err(mismatch()) };
    let PalwDeltaEntryV2::BondBudgetRow { table: PALW_BUDGET_TABLE_CLAIMS_V1, key, old: Some(old), new: Some(new) } = debit else {
        return Err(mismatch());
    };
    if key.as_slice() != record.reservation.as_byte_slice() {
        return Err(mismatch());
    }
    let before = borsh::from_slice::<PalwBudgetClaimRowV1>(old).map_err(|_| mismatch())?;
    let after = borsh::from_slice::<PalwBudgetClaimRowV1>(new).map_err(|_| mismatch())?;
    let expected = before.after_exec_slot_reward(total).ok();
    if before.model.map(|(model, _)| model) != Some(record.model)
        || before.origin.moe2_exec_expiry().is_some_and(|expires_at| expires_at <= point.daa_score)
        || expected != Some(after)
    {
        return Err(mismatch());
    }
    if keyed && !exec_reservation_from_parent(before_debit, record.reservation, &before) {
        return Err(PalwStateV2Error::DeltaMismatch("private MOE2 EXEC reservation differs from selected parent"));
    }
    Ok(())
}

impl PalwChainStateV2 {
    pub fn private_moe2_exec_settlement(&self, claim: &Hash64) -> Option<&Moe2NativeExecSettlement> {
        self.private_moe2_exec_settlements.get(claim)
    }

    pub fn private_moe2_attempt_work(&self, attempt: &[u8; 32]) -> Option<&Hash64> {
        self.private_moe2_attempt_uses.get(attempt)
    }

    pub fn private_moe2_work_claim(&self, work: &Hash64) -> Option<&Hash64> {
        self.private_moe2_work_uses.get(work)
    }

    /// Recover outputs from a historical award that actually journaled the slot,
    /// work and attempt. The marker binds the original vesting and liability
    /// preimage as well as the worker range. This read grants no new entitlement.
    pub fn recover_private_moe2_worker_outputs(
        &self,
        config: &Params,
        selected_parent: Hash64,
        block: &Block,
        attempt: [u8; 32],
        award: &Moe2ExecAwardV1<'_>,
    ) -> Result<Vec<(crate::tx::TransactionOutpoint, TransactionOutput)>, Moe2SettlementError> {
        use Moe2SettlementError::{ReservationMismatch, WorkerOutputsMismatch};
        let record = self.private_moe2_exec_settlement(&award.claim).ok_or(ReservationMismatch)?;
        let source = Moe2AwardReference::from_transactions(block.transactions.iter()).map_err(|_| ReservationMismatch)?;
        source.check_execution_slot(award.claim, attempt, award.slot).map_err(|_| ReservationMismatch)?;
        let attempt_work = gc2::attempt_work(self, source).map_err(|_| ReservationMismatch)?;
        if record.position != award.position
            || record.reservation != source.reservation
            || !record.has_matching_reservation_key()
            || !record.has_consistent_reward()
            || record.total_reward() != Some(award.release.reward)
            || (record.reward.miner_now, record.reward.panel_now, record.reward.vest_until)
                != (award.release.miner_now, award.release.panel_now, award.release.vest_until)
            || attempt_work != Some(award.work)
            || self.private_moe2_work_claim(&award.work) != Some(&award.claim)
            || !self.private_moe2_settled_reservations.contains(&source.reservation)
            || self
                .bond_budget()
                .and_then(|budget| budget.claim_row(&source.reservation))
                .is_some_and(|r| !record.matches_consumed_reservation(r))
        {
            return Err(ReservationMismatch);
        }
        let expected = award.coinbase_marker(config.genesis.hash, selected_parent, &attempt);
        let coinbase = block.transactions.first().filter(|tx| tx.is_coinbase()).ok_or(WorkerOutputsMismatch)?;
        if coinbase_payload_extra_data(&coinbase.payload)
            .and_then(|extra| private_moe2_award_marker(extra).ok().flatten())
            .as_ref()
            .map(|marker| marker.as_slice())
            != Some(&expected[MOE2_EXEC_AWARD_MARKER_TAG.len()..])
        {
            return Err(WorkerOutputsMismatch);
        }
        self.check_moe2_award_coinbase(
            config,
            record.position.point,
            award.position,
            award.release,
            award.payees,
            block,
            award.worker_start,
        )?;
        let count = usize::from(award.release.miner_now > 0) + award.payees.panel.len();
        let end = award.worker_start.checked_add(count).ok_or(WorkerOutputsMismatch)?;
        (award.worker_start..end)
            .map(|i| {
                let index = u32::try_from(i).map_err(|_| WorkerOutputsMismatch)?;
                Ok((crate::tx::TransactionOutpoint::new(coinbase.id(), index), coinbase.outputs[i].clone()))
            })
            .collect()
    }

    /// Render the immediately payable worker section of the award coinbase.
    /// Construction and settlement compare use the same native payout payloads.
    pub fn private_moe2_exec_worker_outputs(
        &self,
        config: &Params,
        award_daa: u64,
        release: Moe2WorkerRelease,
        payees: Moe2ExecWorkerPayees<'_>,
    ) -> Result<Vec<TransactionOutput>, Moe2SettlementError> {
        use Moe2SettlementError::{UnknownClaimContext, WorkerOutputsMismatch};
        if config.private_moe2_registration_from().is_none_or(|from| award_daa < from) {
            return Err(UnknownClaimContext);
        }
        let count = usize::from(release.miner_now > 0).saturating_add(payees.panel.len());
        let mut recipients = BTreeSet::from([payees.miner]);
        if count > PALW_V2_MAX_PAYOUTS_PER_BLOCK
            || payees.panel.iter().any(|(bond, amount)| !recipients.insert(*bond) || *amount == 0)
            || payees.panel.iter().try_fold(0u64, |sum, (_, amount)| sum.checked_add(*amount)) != Some(release.panel_now)
        {
            return Err(WorkerOutputsMismatch);
        }
        let mut outputs = Vec::with_capacity(count);
        for (bond, amount) in std::iter::once((payees.miner, release.miner_now)).chain(payees.panel.iter().copied()) {
            let row = self.bond(&bond).ok_or(WorkerOutputsMismatch)?;
            if amount != 0 {
                outputs.push(TransactionOutput::new(
                    amount,
                    crate::mldsa87_primitives::p2pkh_mldsa87_spk(&row.payout_payload.as_bytes()),
                ));
            }
        }
        Ok(outputs)
    }

    /// Append both monetary legs at the end of this block's current delta.
    /// The budget engine sources its own funds and liability from the post-state
    /// at this position, including other activity earlier in the same block.
    #[cfg(any(test, feature = "private-integration-config"))]
    pub fn settle_private_moe2(
        &mut self,
        config: &Params,
        book: &mut Moe2SettlementBook,
        delta: &mut PalwStateDeltaV2,
        claim: Hash64,
        position: Moe2Position,
        release: Moe2WorkerRelease,
    ) -> Result<(Moe2SettledReward, Moe2SettlementUndo), Moe2SettlementError> {
        self.settle_private_moe2_funding(config, book, delta, claim, position, release, None, None)
    }

    /// Legacy private settlement for a claim without a canonical work identity.
    #[cfg(any(test, feature = "private-integration-config"))]
    #[expect(clippy::too_many_arguments, reason = "Preserve the existing call signature and its separately validated inputs.")]
    pub fn settle_private_moe2_exec_slot(
        &mut self,
        config: &Params,
        book: &mut Moe2SettlementBook,
        delta: &mut PalwStateDeltaV2,
        claim: Hash64,
        position: Moe2Position,
        release: Moe2WorkerRelease,
        slot: &Moe2ExecSlot,
        payees: Moe2ExecWorkerPayees<'_>,
        block: &Block,
        worker_start: usize,
    ) -> Result<(Moe2SettledReward, Moe2SettlementUndo), Moe2SettlementError> {
        self.settle_private_moe2_exec(config, book, delta, claim, position, release, slot, None, payees, block, worker_start)
    }

    /// Settle an independently authenticated award on a private MOE2 genesis.
    /// The block owner derives `work` from the winning claim's authenticated
    /// EXEC input and resolves equivalent profiles to the same canonical key.
    /// It also validates the other coinbase outputs, the worker plan and its
    /// placement before entering this accounting fold.
    #[cfg(any(test, feature = "private-integration-config"))]
    #[expect(clippy::too_many_arguments, reason = "Preserve the existing call signature and its separately validated inputs.")]
    pub fn settle_private_moe2_exec_work(
        &mut self,
        config: &Params,
        book: &mut Moe2SettlementBook,
        delta: &mut PalwStateDeltaV2,
        claim: Hash64,
        position: Moe2Position,
        release: Moe2WorkerRelease,
        slot: &Moe2ExecSlot,
        work: Hash64,
        payees: Moe2ExecWorkerPayees<'_>,
        block: &Block,
        worker_start: usize,
    ) -> Result<(Moe2SettledReward, Moe2SettlementUndo), Moe2SettlementError> {
        self.settle_private_moe2_exec(config, book, delta, claim, position, release, slot, Some(work), payees, block, worker_start)
    }

    /// Attach a resolved award to the candidate's ordinary state transition.
    /// Use the live fold state for the execution price and the native parent
    /// for the reservation. The native delta is the complete undo record.
    #[cfg(any(test, feature = "private-integration-config"))]
    pub fn fold_private_moe2_exec_award(
        &mut self,
        config: &Params,
        delta: &mut PalwStateDeltaV2,
        parent: &PalwChainStateV2,
        quote_anchor: &PalwChainStateV2,
        block: &Block,
        award: Moe2ExecAwardV1<'_>,
    ) -> Result<Moe2SettledReward, Moe2SettlementError> {
        let model = project_award_model(config, self, &award.slot.quote, award.position.point.daa_score)?;
        let mut book = Moe2SettlementBook::for_native_award(model, prior_exec_settlement(&delta.entries));
        self.settle_private_moe2_exec_award(
            config,
            &mut book,
            delta,
            parent,
            quote_anchor,
            award.claim,
            award.position,
            award.release,
            award.slot,
            award.work,
            award.payees,
            block,
            award.worker_start,
        )
        .map(|(reward, _)| reward)
    }

    /// Admit and settle an authenticated award using its selected-parent
    /// reservation. The block owner supplies the authenticated price-anchor
    /// state, signed slot, claim/work binding and worker allocation. The
    /// candidate header and ordinary delta must both name the supplied parent.
    #[cfg(any(test, feature = "private-integration-config"))]
    #[expect(clippy::too_many_arguments, reason = "Preserve the existing call signature and its separately validated inputs.")]
    pub fn settle_private_moe2_exec_award(
        &mut self,
        config: &Params,
        book: &mut Moe2SettlementBook,
        delta: &mut PalwStateDeltaV2,
        parent: &PalwChainStateV2,
        quote_anchor: &PalwChainStateV2,
        claim: Hash64,
        position: Moe2Position,
        release: Moe2WorkerRelease,
        slot: &Moe2ExecSlot,
        work: Hash64,
        payees: Moe2ExecWorkerPayees<'_>,
        block: &Block,
        worker_start: usize,
    ) -> Result<(Moe2SettledReward, Moe2SettlementUndo), Moe2SettlementError> {
        self.admit_private_moe2_exec_award(
            config,
            book,
            delta.point,
            &delta.entries,
            parent,
            parent.state_root(),
            quote_anchor,
            claim,
            slot,
            work,
            block,
        )?;
        let result =
            self.settle_private_moe2_exec_work(config, book, delta, claim, position, release, slot, work, payees, block, worker_start);
        if result.is_err() {
            book.revert_exec_admission(claim, slot).expect("failed settlement leaves the new admission intact");
        }
        result
    }

    #[expect(clippy::too_many_arguments, reason = "Preserve the existing call signature and its separately validated inputs.")]
    fn admit_private_moe2_exec_award(
        &self,
        config: &Params,
        book: &mut Moe2SettlementBook,
        point: PalwBlockContextV2,
        prefix: &[PalwDeltaEntryV2],
        parent: &PalwChainStateV2,
        parent_root: Hash64,
        quote_anchor: &PalwChainStateV2,
        claim: Hash64,
        slot: &Moe2ExecSlot,
        work: Hash64,
        block: &Block,
    ) -> Result<(), Moe2SettlementError> {
        use Moe2SettlementError::*;
        let parent_point = parent.last_point().ok_or(UnknownClaimContext)?;
        let anchor_point = quote_anchor.last_point().ok_or(UnknownClaimContext)?;
        if anchor_point.block != slot.quote.quote_anchor
            || anchor_point.blue_score > parent_point.blue_score
            || !(anchor_point.daa_score..=parent_point.daa_score).contains(&slot.close_daa)
            || !(slot.quote.valid_from..=slot.quote.deadline).contains(&anchor_point.daa_score)
            || !prefix.iter().any(|entry| {
                matches!(entry, PalwDeltaEntryV2::LastPoint { old: Some(old), new: Some(new) }
                    if old == parent_point && *new == point)
            })
            || crate::palw_state_proof_v1::state_root_of_pinned_header_v1(&block.header, point.block)
                .map_err(|_| UnknownClaimContext)?
                != parent_root
        {
            return Err(UnknownClaimContext);
        }
        if self.private_moe2_work_claim(&work).is_some() || self.moe3_work_consumed(work) {
            return Err(WorkAlreadyConsumed);
        }
        let key = slot.reservation_key();
        if self.private_moe2_settled_reservations.contains(&key) {
            return Err(AlreadySettled);
        }
        let historical = project_award_model(config, quote_anchor, &slot.quote, anchor_point.daa_score)?;
        if book.model(&slot.quote.model).ok_or(UnknownRegistration)?.allocation == Moe2ModelAllocation::Core
            && historical.allocation != Moe2ModelAllocation::Core
        {
            return Err(UnknownRegistration);
        }
        let budget = parent.bond_budget().ok_or(ReservationMismatch)?;
        let original = budget.claim_row(&key).ok_or(ReservationMismatch)?;
        let current = self.bond_budget().and_then(|budget| budget.claim_row(&key)).ok_or(ReservationMismatch)?;
        if !same_exec_reservation(original, current) {
            return Err(ReservationMismatch);
        }
        book.admit_exec_slot(claim, slot, budget, |_, _| Some(historical))
    }

    /// Disconnect a settlement whose admission was created in the award block.
    #[cfg(any(test, feature = "private-integration-config"))]
    pub fn revert_private_moe2_exec_award(
        &mut self,
        config: &Params,
        book: &mut Moe2SettlementBook,
        delta: &mut PalwStateDeltaV2,
        slot: &Moe2ExecSlot,
        undo: &Moe2SettlementUndo,
    ) -> Result<(), Moe2SettlementError> {
        if !book.has_exec_binding(undo.claim(), slot) {
            return Err(Moe2SettlementError::UndoMismatch);
        }
        self.revert_private_moe2_exec_slot(config, book, delta, slot, undo)?;
        book.revert_exec_admission(undo.claim(), slot).expect("settlement rollback restores the verified admission");
        Ok(())
    }

    #[cfg(any(test, feature = "private-integration-config"))]
    #[expect(clippy::too_many_arguments, reason = "Preserve the existing call signature and its separately validated inputs.")]
    fn settle_private_moe2_exec(
        &mut self,
        config: &Params,
        book: &mut Moe2SettlementBook,
        delta: &mut PalwStateDeltaV2,
        claim: Hash64,
        position: Moe2Position,
        release: Moe2WorkerRelease,
        slot: &Moe2ExecSlot,
        work: Option<Hash64>,
        payees: Moe2ExecWorkerPayees<'_>,
        block: &Block,
        worker_start: usize,
    ) -> Result<(Moe2SettledReward, Moe2SettlementUndo), Moe2SettlementError> {
        self.check_moe2_award_coinbase(config, delta.point, position, release, payees, block, worker_start)?;
        // A reopened book can still describe the additional market after a fork
        // designation. Check it against the same selected view as the native award fold.
        let selected = project_award_model(config, self, &slot.quote, position.point.daa_score)?;
        if book.model(&slot.quote.model) != Some(&selected) {
            return Err(Moe2SettlementError::UnknownRegistration);
        }
        self.settle_private_moe2_funding(config, book, delta, claim, position, release, Some(slot), work)
    }

    fn check_moe2_award_coinbase(
        &self,
        config: &Params,
        point: PalwBlockContextV2,
        position: Moe2Position,
        release: Moe2WorkerRelease,
        payees: Moe2ExecWorkerPayees<'_>,
        block: &Block,
        worker_start: usize,
    ) -> Result<(), Moe2SettlementError> {
        use Moe2SettlementError::{UnknownClaimContext, WorkerOutputsMismatch};
        if position.point != point
            || self.last_point() != Some(&point)
            || (block.hash(), block.header.daa_score, block.header.blue_score) != (point.block, point.daa_score, point.blue_score)
            || crate::hashing::header::hash(&block.header) != block.hash()
        {
            return Err(UnknownClaimContext);
        }
        let expected = self.private_moe2_exec_worker_outputs(config, position.point.daa_score, release, payees)?;
        let coinbase = block.transactions.first().filter(|tx| tx.is_coinbase()).ok_or(WorkerOutputsMismatch)?;
        let worker_end = worker_start.checked_add(expected.len()).ok_or(WorkerOutputsMismatch)?;
        if coinbase.outputs.get(worker_start..worker_end) != Some(expected.as_slice())
            || crate::merkle::calc_hash_merkle_root(block.transactions.iter()) != block.header.hash_merkle_root
        {
            return Err(WorkerOutputsMismatch);
        }
        Ok(())
    }

    /// Remove an EXEC settlement from this block before disconnecting its
    /// ordinary native delta. Unwind multiple settlements newest first.
    /// A journal from another branch, or a later write in this block, must
    /// leave both the native state and the accounting book untouched.
    #[cfg(any(test, feature = "private-integration-config"))]
    pub fn revert_private_moe2_exec_slot(
        &mut self,
        config: &Params,
        book: &mut Moe2SettlementBook,
        delta: &mut PalwStateDeltaV2,
        slot: &Moe2ExecSlot,
        undo: &Moe2SettlementUndo,
    ) -> Result<(), Moe2SettlementError> {
        use Moe2SettlementError::UndoMismatch;
        // A GC2 native settlement disconnects through its complete block
        // delta, including the full-width consumption row.
        if self.gc2_original_source(undo.claim()).map_err(|_| UndoMismatch)?.is_some() {
            return Err(UndoMismatch);
        }
        if config.private_moe2_registration_from().is_none_or(|from| delta.point.daa_score < from)
            || self.last_point() != Some(&delta.point)
            || delta.point != undo.point()
        {
            return Err(UndoMismatch);
        }
        let reward = *book.entitlement(&undo.claim()).ok_or(UndoMismatch)?;
        let model = slot.quote.model;
        let before = undo.market_before();
        let after = reward.allocation.market.map(|quote| quote.after);
        if self.model_market(&model) != after.as_ref() {
            return Err(UndoMismatch);
        }
        let mut suffix = vec![PalwDeltaEntryV2::from(undo.exec_debit(slot)?)];
        if before != after {
            suffix.push(PalwDeltaEntryV2::ModelMarket { key: model, old: before, new: after });
        }
        let record = Moe2NativeExecSettlement::from_settlement(slot, book, undo, reward);
        if self.private_moe2_exec_settlement(&undo.claim()) != Some(&record)
            || !self.private_moe2_settled_reservations.contains(&record.reservation)
        {
            return Err(UndoMismatch);
        }
        let work = match delta.entries.last() {
            Some(PalwDeltaEntryV2::PrivateMoe2ExecWorkSettlement { work, .. }) => {
                if self.private_moe2_work_claim(work) != Some(&undo.claim())
                    || self.private_moe2_attempt_uses.values().any(|used| used == work)
                {
                    return Err(UndoMismatch);
                }
                suffix.push(PalwDeltaEntryV2::PrivateMoe2ExecWorkSettlement { work: *work, record: Box::new(record) });
                Some(*work)
            }
            _ => {
                if self.private_moe2_work_uses.values().any(|claim| *claim == undo.claim()) {
                    return Err(UndoMismatch);
                }
                suffix.push(PalwDeltaEntryV2::PrivateMoe2ExecSettlement { record: Box::new(record) });
                None
            }
        };
        if !delta.entries.ends_with(&suffix) {
            return Err(UndoMismatch);
        }

        let budget = self.bond_budget.as_mut().ok_or(UndoMismatch)?;
        book.revert_exec_settlement(slot, undo, budget, &mut Vec::new())?;
        if let Some(market) = before {
            self.model_markets.insert(model, market);
        }
        if let Some(work) = work {
            self.private_moe2_work_uses.remove(&work);
        }
        self.private_moe2_exec_settlements.remove(&undo.claim());
        self.private_moe2_settled_reservations.remove(&slot.reservation_key());
        delta.entries.truncate(delta.entries.len() - suffix.len());
        Ok(())
    }

    #[cfg(any(test, feature = "private-integration-config"))]
    fn settle_private_moe2_funding(
        &mut self,
        config: &Params,
        book: &mut Moe2SettlementBook,
        delta: &mut PalwStateDeltaV2,
        claim: Hash64,
        position: Moe2Position,
        release: Moe2WorkerRelease,
        slot: Option<&Moe2ExecSlot>,
        work: Option<Hash64>,
    ) -> Result<(Moe2SettledReward, Moe2SettlementUndo), Moe2SettlementError> {
        // These legacy accounting helpers do not own a TransitionBuilder or
        // its authenticated GC2 aux journal. GC2 uses fold_exec_award_v1.
        if self.gc2_original_source(claim).map_err(|_| Moe2SettlementError::ReservationMismatch)?.is_some() {
            return Err(Moe2SettlementError::UnknownClaimContext);
        }
        let (before, funding) =
            self.private_moe2_funding(config, book, delta.point, &delta.entries, claim, position, release, slot, work)?;
        let mut writes = Vec::new();
        let budget = self.bond_budget.as_mut().ok_or(Moe2SettlementError::ReservationMismatch)?;
        let anchor = book.admitted_terms(&claim).ok_or(Moe2SettlementError::UnknownClaimContext)?.quote_anchor;
        let (reward, undo) = book.settle_from_reservation(claim, position, anchor, &funding, budget, &mut writes, slot)?;
        delta.entries.extend(writes.into_iter().map(PalwDeltaEntryV2::from));
        self.write_private_moe2_settlement(&mut delta.entries, before, book, &undo, reward, slot, work, None);
        Ok((reward, undo))
    }

    fn private_moe2_funding(
        &self,
        config: &Params,
        book: &Moe2SettlementBook,
        point: PalwBlockContextV2,
        prefix: &[PalwDeltaEntryV2],
        claim: Hash64,
        position: Moe2Position,
        release: Moe2WorkerRelease,
        slot: Option<&Moe2ExecSlot>,
        work: Option<Hash64>,
    ) -> Result<(Option<crate::palw_model_market_v1::PalwModelMarketV1>, Moe2SettlementFunding), Moe2SettlementError> {
        use Moe2SettlementError::*;
        let from = config.private_moe2_registration_from().ok_or(UnknownClaimContext)?;
        let PalwConsensusMode::ConsensusV2(bundle) = &config.palw_consensus_mode else { return Err(UnknownClaimContext) };
        if position.point != point || self.last_point() != Some(&point) || !bundle.state.bond_budget_active_at(point.daa_score) {
            return Err(UnknownClaimContext);
        }
        if book.entitlement(&claim).is_some()
            || self.moe3_award_receipt(claim).is_some()
            || (slot.is_some() && self.private_moe2_exec_settlement(&claim).is_some())
        {
            return Err(AlreadySettled);
        }
        if work.is_some_and(|key| self.private_moe2_work_claim(&key).is_some() || self.moe3_work_consumed(key)) {
            return Err(WorkAlreadyConsumed);
        }
        let terms = *book.admitted_terms(&claim).ok_or(UnknownClaimContext)?;
        if crate::palw_model_pause_v1::blocks_new_effect(self, &bundle.state, terms.model, point.daa_score) {
            return Err(ModelBurnPaused);
        }
        let model = *book.model(&terms.model).ok_or(UnknownRegistration)?;
        let class = self.class(&terms.model).ok_or(UnknownRegistration)?;
        if terms.valid_from < from
            || (matches!(model.allocation, Moe2ModelAllocation::Additional(_)) && class.registered_daa < from)
            || (class.artifact_root, class.registered_daa, class.registrant_bond)
                != (terms.artifact_root, model.registration_daa, model.owner)
        {
            return Err(UnknownRegistration);
        }
        let (before, market_export) = match model.allocation {
            Moe2ModelAllocation::Core => (None, 0),
            Moe2ModelAllocation::Additional(market) => {
                let split = Moe2RewardSplit::additional(release.reward);
                (Some(market), split.purchase + split.liquidity)
            }
        };
        if self.model_market(&terms.model) != before.as_ref() {
            return Err(UnknownRegistration);
        }
        let budget = self.bond_budget().ok_or(ReservationMismatch)?;
        let policy = &bundle.state.bond_budget().ok_or(ReservationMismatch)?.policy;
        if budget.header.policy_digest != policy.digest() {
            return Err(ReservationMismatch);
        }
        let reservation = slot.map_or_else(|| terms.reservation_key(), Moe2ExecSlot::reservation_key);
        if slot.is_some() && self.private_moe2_settled_reservations.contains(&reservation) {
            return Err(AlreadySettled);
        }
        let row = budget.claim_row(&reservation).ok_or(ReservationMismatch)?;
        if work.is_some() && !exec_reservation_from_parent(prefix, reservation, row) {
            return Err(ReservationMismatch);
        }
        let (bond_collateral, other_live_liability, bond_locked_until) =
            self.bond_liability_terms_v1(&terms.funding_bond, row.liability_sompi);
        let paid_now =
            market_export.checked_add(release.miner_now).and_then(|v| v.checked_add(release.panel_now)).ok_or(ReservationMismatch)?;
        let funding = Moe2SettlementFunding {
            claim,
            position,
            liability: PalwSettlementTermsSourcedV1 {
                reserved_reward: Ok(row.reserved.reward_sompi),
                consumed_reward: Ok(row.consumed.reward_sompi),
                draw: release.reward,
                payment: release.reward,
                paid_now,
                exported_before: Ok(row.consumed.reward_sompi),
                export_cap: Ok(palw_bond_budget_export_cap_v1(policy, row.liability_sompi)),
                liability_sompi: Ok(row.liability_sompi),
                bond_collateral,
                other_live_liability,
                bond_locked_until,
                liability_until: Ok(release.liability_until),
                signed_hard_deadline: Ok(release.signed_hard_deadline),
                material_ttl_until: Ok(release.material_ttl_until),
                vest_until: release.vest_until,
                retire_not_before: Ok(release.retire_not_before),
                now: point.daa_score,
            },
            miner_now: release.miner_now,
            panel_now: release.panel_now,
        };
        Ok((before, funding))
    }

    fn write_private_moe2_settlement(
        &mut self,
        entries: &mut Vec<PalwDeltaEntryV2>,
        before: Option<crate::palw_model_market_v1::PalwModelMarketV1>,
        book: &Moe2SettlementBook,
        undo: &Moe2SettlementUndo,
        reward: Moe2SettledReward,
        slot: Option<&Moe2ExecSlot>,
        work: Option<Hash64>,
        attempt: Option<[u8; 32]>,
    ) {
        let claim = undo.claim();
        let model = undo.model();
        if let Some(q) = reward.allocation.market
            && before != Some(q.after)
        {
            self.model_markets.insert(model, q.after);
            entries.push(PalwDeltaEntryV2::ModelMarket { key: model, old: before, new: Some(q.after) });
        }
        if let Some(slot) = slot {
            let record = Moe2NativeExecSettlement::from_settlement(slot, book, undo, reward);
            self.private_moe2_settled_reservations.insert(record.reservation);
            self.private_moe2_exec_settlements.insert(claim, record.clone());
            let entry = if let Some(work) = work {
                self.private_moe2_work_uses.insert(work, claim);
                if let Some(attempt) = attempt {
                    self.private_moe2_attempt_uses.insert(attempt, work);
                    PalwDeltaEntryV2::PrivateMoe2AttemptSettlement { attempt, work, record: Box::new(record) }
                } else {
                    PalwDeltaEntryV2::PrivateMoe2ExecWorkSettlement { work, record: Box::new(record) }
                }
            } else {
                PalwDeltaEntryV2::PrivateMoe2ExecSettlement { record: Box::new(record) }
            };
            entries.push(entry);
        }
    }
}
