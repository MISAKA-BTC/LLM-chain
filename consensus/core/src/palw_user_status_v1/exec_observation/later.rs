//! A first eligible preparation can follow listing. Only a gap-free
//! selected history can exclude earlier opportunities. In particular,
//! an empty budget or a missing body is never a reason to skip a point.
use super::*;
use crate::{config::params::Params, palw_tb1::moe2_exec_close::check_quote_window};
use std::io::{self, ErrorKind::InvalidData};

type Opening = (u64, Hash64, Hash64, Hash64);

pub(super) struct Trace<'a> {
    pub tip: &'a PalwBlockContextV2,
    pub model: Hash64,
    pub opening: Opening,
    pub history: &'a FirstExecHistoryV1<'a>,
    pub resolve: &'a dyn Fn(Hash64) -> Option<Header>,
    pub remaining: usize,
}

// All observations are local to one ModelAllocation request. Even if
// the callback completed, a changed generation invalidates its result.
pub(super) fn confirmed<T>(read: io::Result<()>, visits: usize, staged: Option<T>) -> Result<T, &'static str> {
    if let Err(e) = read {
        return Err(if e.kind() == InvalidData { "inconsistentSelectedHistory" } else { "selectedHistoryUnavailable" });
    }
    if visits != 1 {
        return Err("inconsistentSelectedHistory");
    }
    staged.ok_or("inconsistentSelectedHistory")
}

impl Trace<'_> {
    pub fn visit<T>(
        &mut self,
        block: Hash64,
        prior: Option<Header>,
        mut inspect: impl FnMut(&PalwChainStateV2, &PalwBlockContextV2, Hash64) -> io::Result<T>,
    ) -> Result<(T, Header, Hash64), &'static str> {
        self.remaining = self.remaining.checked_sub(1).ok_or("firstExecHistoryLimit")?;
        let mut visits = 0;
        let mut staged = None;
        let read = (self.history)(self.tip.block, block, &mut |at, child| {
            visits += 1;
            let point = at.last_point().ok_or(InvalidData)?;
            let child = child.ok_or(InvalidData)?;
            let stamp = (point.daa_score, point.blue_score);
            if visits != 1
                || point.block != block
                || child == block
                || child == self.opening.3
                || (self.resolve)(block) != Some(stamp)
                || !within_tip(block, stamp, self.tip)
                || prior.is_some_and(|(d, b)| d > stamp.0 || b >= stamp.1)
                || at.first_exec_selected_opening(self.model) != Some(self.opening)
            {
                return Err(InvalidData.into());
            }
            staged = Some((inspect(at, point, child)?, stamp, child));
            Ok(())
        });
        confirmed(read, visits, staged)
    }
}

/// A joint PREPARED at the listing itself was fixed against an earlier
/// parent. It cannot contain this newly authorized model. Independently,
/// a FastJob could have used the listing itself as source, so check every
/// live independent cycle and every still-authorized older lease.
fn prior_clear(at: &PalwChainStateV2, point: &PalwBlockContextV2, opening: Hash64) -> io::Result<bool> {
    if point.block != opening && at.tb1_prepared_mining_pair(point.block, point.block)?.is_some() {
        return Ok(false);
    }
    let leases = at.fast_cycle_leases()?;
    if leases.is_empty() {
        return Ok(true);
    }
    let cycles = at.fast_vss_active()?;
    for duty in leases {
        let lease = &duty.lease;
        if duty.released_seats != 0 || !at.fast_job_authority_active(lease)? {
            continue;
        }
        if !lease.independent() {
            return Ok(false);
        }
        if point.daa_score >= lease.original_service_until_exclusive_daa {
            continue;
        }
        // An independent Job requires an actual Ready at the source.
        // Reclaimed VSS rows have already passed the original intake cut.
        for ready in cycles.iter().filter_map(|row| row.ready()).filter(|r| r.lease == duty.id()) {
            let clock = duty.elapsed_clock(at.selected_rate_clock_ms()?.ok_or(InvalidData)?)?;
            let cutoff = lease.intake_cut(&duty.profile, ready.cycle_sequence).map_err(|_| InvalidData)?;
            if clock.0 < cutoff {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

pub(super) enum Evidence {
    Ordinary(Box<PaidPreparation>),
    Fast(Box<opening::Retained>),
}

impl Evidence {
    fn target(&self) -> (Hash64, Hash64) {
        match self {
            Self::Ordinary(p) => (p.preparation, p.slot.close),
            Self::Fast(f) => (f.row.offer.source_anchor, f.row.accepted.block),
        }
    }
}

fn eligible_parent(at: &PalwChainStateV2, source: &PaidPreparation, params: &Params, prep_daa: u64) -> bool {
    let q = source.slot.quote;
    let Some(parent) = at.last_point() else { return false };
    let Some((block, vote)) = at.effective_admission_receipt_at_cut(q.model, prep_daa, params.palw_current_protocol_cut()) else {
        return false;
    };
    source.decision == block
        && vote.yes
        && vote.proposal.descriptor == source.descriptor
        && vote.proposal.artifact_root == q.artifact_root
        && at.paid_decision_matches(params, q.model, prep_daa, block, &vote)
        && check_quote_window(&q, parent.block, prep_daa).is_ok()
        && q.limits.max_reward > 0
        && q.budget_ask_at(params, at, prep_daa).is_ok()
}

fn ordinary_window(at: &PalwChainStateV2, source: &PaidPreparation, params: &Params, close_blue: u64) -> Option<Value> {
    let point = at.last_point()?;
    let epoch = at.tb1_common_prepared_epoch(point.block).ok()??;
    let ready = at.tb1_common_joint_ready(epoch.assignment).ok()??;
    let pair = at.tb1_prepared_mining_pair(point.block, point.block).ok()??;
    let exec = pair.exec();
    let close_daa = source.slot.close_daa;
    let edge = epoch.has_selected_joint();
    if ready.block != point.block
        || ready.parent != source.slot.quote.quote_anchor
        || !ready.matches_common(&epoch)
        || source.qualified.as_bytes() != pair.commitment()
        || source.closure.round.id() != exec.id()
        || source.closure.qual_root != pair.exec_qual()
        || point.daa_score >= exec.release_from_daa
        || close_daa >= exec.release_from_daa
        || close_daa < source.open_daa
        || close_daa >= source.deadline
        || !(source.slot.quote.valid_from..=source.slot.quote.deadline).contains(&close_daa)
        || (edge && close_blue < exec.close_blue_score)
        || (!edge
            && (!exec.registration_open_at(point.blue_score, point.daa_score) || !exec.accepts_exec_close_at(close_blue, close_daa)))
    {
        return None;
    }
    epoch.check_paid_window(params, point.blue_score, point.daa_score).ok()?;
    epoch.check_paid_window(params, close_blue, close_daa).ok()?;
    Some(json!({
        "basis":"selectedPaidPreparation", "assignment":epoch.assignment,
        "stateParent":ready.parent,"qualification":source.qualified,"modelDecisionBlock":source.decision,
        "registrationBlock":source.slot.close,"slot":source.slot.slot,
        "registration":Hash64::from_bytes(source.slot.registration),
        "serviceWindow":{"closeBlueScore":exec.close_blue_score,"releaseFromDaa":exec.release_from_daa,
            "originalDeadlineExclusiveDaa":source.deadline,"selectedJoint":edge},
        "delayReason":"firstQualifiedPreparationAfterListing",
    }))
}

fn delayed_order(
    opening: Hash64,
    first: Header,
    target: Hash64,
    p: Header,
    close: Hash64,
    j: Header,
    tip: &PalwBlockContextV2,
) -> bool {
    within_tip(opening, first, tip)
        && ordered(opening, Some(first), target, p.0, Some(p.1), tip)
        && ordered(target, Some(p), close, j.0, Some(j.1), tip)
}

pub(super) fn measure(
    trace: &mut Trace<'_>,
    network: &Params,
    evidence: &Evidence,
    observation: &Value,
) -> Result<Value, &'static str> {
    let (target, close) = evidence.target();
    let (model, opening) = (trace.model, trace.opening);
    let start = opening.3;
    let resolve = trace.resolve;
    let (p, j) = (resolve(target).ok_or("preparationHeaderUnavailable")?, resolve(close).ok_or("registrationHeaderUnavailable")?);
    let first = resolve(start).ok_or("openingHeaderUnavailable")?;
    if !same_point(&observation["A"], start, first)
        || !same_point(&observation["J"], close, j)
        || !delayed_order(start, first, target, p, close, j, trace.tip)
    {
        return Err("inconsistentPreparationOrder");
    }
    if let Evidence::Ordinary(source) = evidence
        && (source.decision != opening.2 || source.slot.quote.model != model || source.slot.close_daa != j.0)
    {
        return Err("inconsistentPaidPreparation");
    }
    let mut block = start;
    let mut prior = None;
    let mut skipped = 0usize;
    loop {
        let (step, stamp, child) = trace.visit(block, prior, |at, point, next| {
            if block == start
                && ((point.daa_score, point.blue_score) != first
                    || observation["openingBudget"]["stateRoot"] != at.state_root().to_string())
            {
                return Err(InvalidData.into());
            }
            if block == target {
                let item = match evidence {
                    Evidence::Ordinary(source) => ordinary_window(at, source, network, j.1),
                    Evidence::Fast(row) if next == close => {
                        opening::direct_preparation(row, at, network, model, opening.2).map(|mut value| {
                            value["basis"] = json!("selectedDelayedJobParent");
                            value["delayReason"] = json!("firstReadyJobSourceAfterListing");
                            value
                        })
                    }
                    _ => None,
                };
                return Ok(item.map(Some).ok_or("preparationEvidenceUnavailable"));
            }
            if point.blue_score >= p.1 || point.daa_score > p.0 {
                return Err(InvalidData.into());
            }
            if !prior_clear(at, point, start)? {
                return Ok(Err("earlierServiceWindowUnconfirmed"));
            }
            if next == target
                && let Evidence::Ordinary(source) = evidence
                && !eligible_parent(at, source, network, p.0)
            {
                return Ok(Err("originalPreparationAuthorityUnavailable"));
            }
            Ok(Ok(None))
        })?;
        if let Some(mut point) = step? {
            if stamp != p {
                return Err("inconsistentPreparationOrder");
            }
            point["block"] = json!(target);
            point["daa"] = json!(p.0);
            point["blueScore"] = json!(p.1);
            point["checkedEarlierPoints"] = json!(skipped);
            return Ok(point);
        }
        skipped += 1;
        prior = Some(stamp);
        block = child;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delayed_exec_requires_distinct_ordered_blocks_at_flat_daa() {
        let h = Hash64::from_u64_word;
        let tip = PalwBlockContextV2 { block: h(5), daa_score: 7, blue_score: 40, subsidy: 0 };
        let legal = |block, stamp| delayed_order(h(1), (7, 19), block, stamp, h(4), (7, 32), &tip);
        assert!(legal(h(3), (7, 27)));
        assert!(!legal(h(1), (7, 27)));
        assert!(!legal(h(4), (7, 27)));
        assert!(!legal(h(3), (7, 19)));
        assert!(!legal(h(3), (7, 32)));
        assert!(!legal(h(3), (6, 27)));
        assert!(!legal(h(3), (8, 27)));
    }

    #[test]
    fn incomplete_or_reorganized_preparation_cannot_advance_a_trace() {
        let h = Hash64::from_u64_word;
        let tip = PalwBlockContextV2 { block: h(5), daa_score: 7, blue_score: 40, subsidy: 0 };
        let reader = |_: Hash64, _: Hash64, _: &mut dyn FnMut(&PalwChainStateV2, Option<Hash64>) -> io::Result<()>| {
            Err(io::ErrorKind::WouldBlock.into())
        };
        let mut trace =
            Trace { tip: &tip, model: h(7), opening: (0, h(8), h(9), h(1)), history: &reader, resolve: &|_| None, remaining: 1 };
        assert_eq!(trace.visit(h(1), None, |_, _, _| Ok(())), Err("selectedHistoryUnavailable"));
        assert_eq!(trace.visit(h(1), None, |_, _, _| Ok(())), Err("firstExecHistoryLimit"));
        for visits in [0, 2] {
            assert_eq!(confirmed(Ok(()), visits, Some(h(2))), Err("inconsistentSelectedHistory"));
        }
        let stale = Err(io::ErrorKind::WouldBlock.into());
        assert_eq!(confirmed(stale, 1, Some(h(2))), Err("selectedHistoryUnavailable"));
        assert_eq!(confirmed(Ok(()), 1, Some(h(3))), Ok(h(3)));
    }
}
