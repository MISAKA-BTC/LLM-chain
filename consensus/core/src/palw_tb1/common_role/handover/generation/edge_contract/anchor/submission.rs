//! Offline checks for the opt-in paid booking. Neither a signature authority
//! nor a replacement for the selected ledger's input and duty checks.
use super::super::super::FollowPlan;
use super::super::{
    Paid,
    book::{Id, Slot},
    follow,
    plan::Timing,
};
use super::{AcceptedHandover, ConsensusApi, Hash64, Projection, invalid};
use std::io;

/// The same recorded load is used for an unsigned check and at the
/// literal candidate parent, including a retained earlier generation.
pub(super) fn follow_room(
    state: &crate::palw_state_v2::PalwChainStateV2,
    slots: &[Slot; 3],
    stage: follow::Stage,
    blue: u64,
    daa: u64,
    background: [u64; 2],
) -> io::Result<bool> {
    let slot = match stage {
        follow::Stage::Original => slots[0],
        follow::Stage::G14 => slots[1],
        follow::Stage::Final => slots[2],
    };
    let [marker, bytes, compute, transient, storage, verify, io, transport, _] = slot.load;
    state.tb1_conditional_packet_room(blue, daa, [marker, bytes, compute, transient, storage, verify], io, transport, background)
}

pub(super) fn matches_plan(plan: FollowPlan, receipt: &AcceptedHandover, base: u64, paid: &Paid<'_>) -> bool {
    derive_plan(plan, receipt, base, &paid.exec, &paid.panel).is_ok_and(|slots| slots == paid.follow_on)
}

pub(super) fn derive_plan(
    plan: FollowPlan,
    receipt: &AcceptedHandover,
    base: u64,
    exec: &super::super::Service,
    panel: &super::super::Service,
) -> io::Result<[Slot; 3]> {
    let at = Timing {
        base,
        service_from: receipt.selected.service_from,
        cho_daa: receipt.selected.handover_daa,
        accepting_daa: receipt.accepting_daa,
    };
    plan.terms()?.derive(at, exec, panel).map_err(|_| invalid())
}

impl Projection {
    fn paid_inputs(&self) -> io::Result<([Slot; 3], &[(Id, u32)])> {
        self.follow_plan.ok_or_else(invalid)?;
        self.book.funded_follow_on(
            self.receipt.selected.assignment.as_bytes(),
            self.before.prefix().base_edge,
            self.stored_terms()?,
            self.paid_owner.ok_or_else(invalid)?,
        )
    }

    /// New reservations only. Retained duties can have already spent inputs.
    pub(crate) fn check_new_funding(&self, native: &dyn ConsensusApi, budget: super::fees::HolderBudget<'_>) -> io::Result<()> {
        self.with_available_fees(native, |daa, available| self.check_funding_at(daa, budget, available))
    }

    // Both quotation modes must observe the same locks, import epoch and
    // UTXO generation before and after reading the complete batch.
    pub(crate) fn with_available_fees<T>(
        &self,
        native: &dyn ConsensusApi,
        inspect: impl FnOnce(u64, &mut dyn FnMut(crate::tx::TransactionOutpoint) -> io::Result<crate::tx::UtxoEntry>) -> io::Result<T>,
    ) -> io::Result<T> {
        let generation = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
        self.check_view(native)?;
        let (tip, daa, locks) = native.palw_locked_bond_outpoints_with_point_v1().map_err(|_| invalid())?;
        let check = || -> io::Result<()> {
            if tip != self.receipt.selected.state_block
                || daa < self.receipt.selected.state_daa
                || !native.palw_producer_view_current_v1(tip, daa, self.import_epoch.ok_or_else(invalid)?)
                || native.palw_producer_read_generation_v1() != Some(generation)
            {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            Ok(())
        };
        check()?;
        let locked: std::collections::HashSet<_> = locks.into_iter().collect();
        let result = inspect(daa, &mut |out| {
            if locked.contains(&out) || native.palw_bond_payout_payload_v2(crate::palw_state_v2::PalwBondKeyV2(out)).is_some() {
                return Err(invalid());
            }
            native.get_virtual_utxo_entry(out).ok_or_else(invalid)
        });
        self.check_view(native)?;
        check()?;
        result
    }

    /// Validation supplies the branch-local UTXO view, excluding conflicting
    /// inputs in the candidate. No fallback to the producer's virtual UTXOs.
    pub(crate) fn check_funding_at(
        &self,
        daa: u64,
        mut budget: super::fees::HolderBudget<'_>,
        mut available: impl FnMut(crate::tx::TransactionOutpoint) -> io::Result<crate::tx::UtxoEntry>,
    ) -> io::Result<()> {
        if daa < self.receipt.selected.state_daa {
            return Err(invalid());
        }
        self.book.check_new_inputs(
            self.receipt.selected.assignment.as_bytes(),
            self.before.prefix().base_edge,
            self.stored_terms()?,
            |owner, id, index| {
                let out = crate::tx::TransactionOutpoint::new(Hash64::from_bytes(id), index);
                budget.consume(Hash64::from_bytes(owner), out, &available(out)?, daa, self.coinbase_maturity)
            },
        )?;
        budget.finish()
    }

    /// Reopen the live booking and the native marker calendar at the same
    /// parent. The caller authenticates receipts and supplies actual candidate
    /// header scores and ordinary I/O and transport from the same template.
    /// A successful check grants no signing or spending authority.
    pub fn check_follow_on_candidate(
        &self,
        native: &dyn ConsensusApi,
        stage: follow::Stage,
        candidate_blue: u64,
        candidate_daa: u64,
        background: [u64; 2],
        occupied: bool,
        seen: &follow::Seen,
        limits: &follow::Limits,
        registration: &crate::palw_tb1::exec_registration::ExecRegistration<'_>,
    ) -> io::Result<u64> {
        // A parent can remain selected while its virtual DAA advances. A
        // caller's previous clock must not authorize a later submission.
        let generation = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
        let current = || -> io::Result<()> {
            self.check_view(native)?;
            if !native.palw_producer_view_current_v1(
                self.receipt.selected.state_block,
                candidate_daa,
                self.import_epoch.ok_or_else(invalid)?,
            ) || native.palw_producer_read_generation_v1() != Some(generation)
            {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            Ok(())
        };
        current()?;
        // The caller authenticates the registration against this same Job.
        // This path covers ordinary, ticket-qualified PostFinal only.
        let terms = registration.post_final.ok_or_else(invalid)?;
        let quote = registration.quote.ok_or_else(invalid)?;
        let clock = registration.court_policy.ok_or_else(invalid)?;
        let end = registration.deadline_exclusive_daa;
        if registration.gc2_terms.is_some()
            || registration.fast_final.is_some()
            || registration.deferred_award.is_some()
            || !registration.ticket_qualified_panel
            || registration.open_daa < quote.valid_from
            || registration.open_daa > seen.exec_certificate.included.daa
            || !terms.fits(registration.open_daa, end, quote.deadline, clock)
        {
            return Err(invalid());
        }
        let limits = limits.registered(terms.last_final_daa, end, quote.deadline).map_err(|_| invalid())?;
        let (slots, _) = self.paid_inputs()?;
        for (i, (start, end)) in [limits.exec, limits.panel].into_iter().enumerate() {
            let lane = self.terms[i].ok_or_else(invalid)?.lane;
            if start < lane.release_daa || end > lane.end_daa {
                return Err(invalid());
            }
        }
        let parent = follow::Point {
            edge: super::cursor::submission_parent(
                (self.service_cursor.0.as_bytes(), self.service_cursor.1),
                self.receipt.selected.state_block.as_bytes(),
                slots[2].end,
                |bytes| super::selected_step(native, self.service_cursor.0, bytes),
            )?,
            daa: self.receipt.selected.state_daa,
        };
        let edge = follow::check(&slots, stage, parent, candidate_daa, occupied, seen, &limits).map_err(|_| invalid())?;
        let tip = self.receipt.selected.state_block;
        let free = super::initial::at(native, tip, tip, |state| {
            if state.state_root() != self.receipt.selected.state_root {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            state.tb1_reopen_edge_booking(self)?;
            follow_room(state, &slots, stage, candidate_blue, candidate_daa, background)
        })?;
        current()?;
        if !free {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(edge)
    }
}
