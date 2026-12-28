//! Local RFC-0012 §3.5 observations. Never use a tip seen on a later poll,
//! a quote anchor alone, or a failed quote to assert the first usable P.
//! Correlate the worker's signed trial and the independently selected J by
//! opening, source and offer. A gap in the log remains a gap.
use super::{Hash64, JobOfferV1, PalwChainStateV2, Trial};
use kaspa_consensus_core::palw_state_v2::fast_jobs::AcceptedJobOfferV1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Point {
    block: Hash64,
    daa: u64,
    blue: u64,
}

impl Point {
    fn includes(self, other: Self) -> bool {
        if self.block == other.block { self == other } else { other.blue < self.blue && other.daa <= self.daa }
    }
}

#[derive(Clone, Copy)]
struct Listing {
    model: Hash64,
    proposal: Hash64,
    opening: Hash64,
    decision: Hash64,
}

impl Listing {
    fn read(state: &PalwChainStateV2, body: &JobOfferV1) -> Option<Self> {
        let model = body.job.class_id;
        let (_, proposal, decision, opening) = state.first_exec_selected_opening(model)?;
        (model == body.job.quote.model && decision == body.job.accepted_model).then_some(Self { model, proposal, opening, decision })
    }
}

#[derive(Clone, Copy)]
pub(super) struct Probe {
    listing: Listing,
    parent: Point,
    lease: Hash64,
    cycle: u64,
    clock: u64,
    cut: u64,
    epoch: u64,
}

impl Probe {
    pub(super) fn capture(state: &PalwChainStateV2, trial: &Trial, epoch: u64, clock: u64, cut: Option<u64>) -> Option<Self> {
        let listing = Listing::read(state, &trial.offer)?;
        let at = state.last_point()?;
        let cut = cut?;
        if at.block != trial.offer.source_anchor || clock >= cut {
            return None;
        }
        Some(Self {
            listing,
            parent: Point { block: at.block, daa: at.daa_score, blue: at.blue_score },
            lease: trial.offer.lease,
            cycle: trial.offer.cycle_sequence,
            clock,
            cut,
            epoch,
        })
    }

    pub(super) fn report(&self, trial: &Trial, reason: Option<&'static str>) {
        let a = self.listing;
        let p = self.parent;
        if p.block != trial.offer.source_anchor
            || a.model != trial.offer.job.class_id
            || a.decision != trial.offer.job.accepted_model
            || self.cycle != trial.offer.cycle_sequence
            || self.lease != trial.offer.lease
        {
            return;
        }
        // A signed original at the opening cannot have an earlier eligible
        // parent. Later observations require comparison with earlier polls.
        let status = match reason {
            Some(why) => {
                kaspa_core::debug!(
                    "[palw-tb1-holder] firstExec stage={} model={} A={} parent={} parentDaa={} parentBlue={} epoch={} lease={} cycle={} intakeMs={} cutExclusiveMs={} template={} ordinal={}",
                    why, a.model, a.opening, p.block, p.daa, p.blue, self.epoch, self.lease, self.cycle,
                    self.clock, self.cut, trial.template, trial.ordinal
                );
                return;
            }
            None if p.block == a.opening => "preparedAtOpening",
            None => "preparedAfterOpening",
        };
        kaspa_core::info!(
            "[palw-tb1-holder] firstExec stage={} model={} proposal={} decision={} A={} parent={} parentDaa={} parentBlue={} epoch={} lease={} cycle={} intakeMs={} cutExclusiveMs={} template={} ordinal={} offer={}",
            status,
            a.model,
            a.proposal,
            a.decision,
            a.opening,
            p.block,
            p.daa,
            p.blue,
            self.epoch,
            self.lease,
            self.cycle,
            self.clock,
            self.cut,
            trial.template,
            trial.ordinal,
            trial.offer.id()
        );
    }
}

pub(super) struct Registration {
    listing: Listing,
    point: Point,
    reservation: Hash64,
    clock: u64,
}

impl Registration {
    pub(super) fn read(state: &PalwChainStateV2, tip: Hash64, body: &JobOfferV1, row: &AcceptedJobOfferV1) -> Option<Self> {
        let at = state.last_point()?;
        let selected = Point { block: at.block, daa: at.daa_score, blue: at.blue_score };
        let point = Point { block: row.accepted.block, daa: row.accepted.daa_score, blue: row.accepted.blue_score };
        let listing = Listing::read(state, body)?;
        if at.block != tip
            || &row.offer != body
            || row.reward_reservation != body.reward_reservation()
            || point.block == body.source_anchor
            || point.block == listing.opening
            || !selected.includes(point)
        {
            return None;
        }
        Some(Self { listing, point, reservation: row.reward_reservation, clock: row.accepted_clock_ms })
    }

    pub(super) fn report(self, body: &JobOfferV1, tip: Hash64, epoch: u64) {
        let a = self.listing;
        let j = self.point;
        kaspa_core::debug!(
            "[palw-tb1-holder] firstExec stage=accepted model={} proposal={} decision={} A={} parent={} offer={} J={} registrationDaa={} registrationBlue={} acceptedClockMs={} reservation={} tip={} epoch={}",
            a.model,
            a.proposal,
            a.decision,
            a.opening,
            body.source_anchor,
            body.id(),
            j.block,
            j.daa,
            j.blue,
            self.clock,
            self.reservation,
            tip,
            epoch
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_registration_distinguishes_order_and_exact_tip_even_when_daa_is_unchanged() {
        let tip = Point { block: Hash64::from_u64_word(2), daa: 105, blue: 12 };
        let other = Point { block: Hash64::from_u64_word(1), ..tip };
        assert!(tip.includes(tip));
        assert!(tip.includes(Point { blue: 11, ..other }));
        assert!(!tip.includes(other));
        assert!(!tip.includes(Point { blue: 13, ..other }));
        assert!(!tip.includes(Point { daa: 106, blue: 11, ..other }));
        assert!(!tip.includes(Point { blue: 11, ..tip }));
    }
}
