//! Initial booking inputs. Templates are preimages, never authority. The
//! selected opening supplies absolute dates and the signed plan owns the
//! Original, G14 and Final windows. Restart replays the saved rows verbatim.
use super::super::{Funding, Lane, Paid, Service};
use super::{AcceptedHandover, Params, RecoveryPurpose, handover, invalid, submission};
use crate::palw_tb1::{rebootstrap::RecoveryRound, stage_capacity::Policy};
use std::io;

#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize, borsh::BorshSerialize, borsh::BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceTemplate {
    pub start_edges: u64,
    pub phase_edges: [u64; 4],
    pub first_freeze: u64,
    pub max_edges: u64,
    pub freeze_lead_daa: u64,
    pub rates: [u64; 4],
}

impl ServiceTemplate {
    /// Also usable before signing to compute the purpose-specific digest.
    /// Admission independently compares that digest with the installed rule.
    pub fn resolve(self, params: &Params, policy: &Policy, purpose: RecoveryPurpose, round: &RecoveryRound) -> io::Result<Service> {
        let lane = Lane {
            start_edges: self.start_edges,
            phase_edges: self.phase_edges,
            max_edges: self.max_edges,
            min_blue: round.vss_and_freeze_blue,
            freeze_from_daa: round.release_from_daa.checked_sub(self.freeze_lead_daa).ok_or_else(invalid)?,
            release_daa: round.release_from_daa,
            end_daa: round.deadline_exclusive_daa,
        };
        let (cuts, short) = super::super::super::selected_edges::Clock::layout(lane, self.rates).map_err(|_| invalid())?;
        if short || self.first_freeze <= cuts[4] || self.first_freeze > lane.max_edges {
            return Err(invalid());
        }
        let demand = policy.successor_demand(params, purpose, self.rates).ok_or_else(invalid)?;
        Ok(Service { lane, first_freeze: self.first_freeze, rates: self.rates, demand })
    }
}

pub struct PaidRequest<'a> {
    pub exec: ServiceTemplate,
    pub panel: ServiceTemplate,
    pub funding: Funding<'a>,
}

pub struct BookingRequest<'a> {
    pub role: ServiceTemplate,
    pub funding: Funding<'a>,
    pub paid: Option<PaidRequest<'a>>,
}

// The booking candidate follows the pinned parent. It must precede
// public VSS traffic, and no newly charged duty may lie in the past.
fn available(base: u64, elapsed: u64, service: &Service, funding: &Funding<'_>, daa: u64) -> bool {
    elapsed < service.lane.start_edges
        && daa < service.lane.release_daa
        && base.checked_add(elapsed).is_some_and(|parent| funding.duties.iter().all(|s| s.start > parent))
}

impl<'a> BookingRequest<'a> {
    pub(super) fn resolve(
        self,
        params: &Params,
        receipt: &AcceptedHandover,
        opening: &handover::ScheduleOpening,
        base: u64,
        elapsed: u64,
    ) -> io::Result<(Service, Funding<'a>, Option<Paid<'a>>, bool)> {
        let policy = params.palw_tb1_stage_capacity_policy().ok_or_else(invalid)?;
        let resolve = |template: ServiceTemplate, purpose: RecoveryPurpose| {
            template.resolve(params, policy, purpose, &opening.rounds[purpose.ordinal() as usize])
        };
        let role = resolve(self.role, RecoveryPurpose::Role)?;
        let daa = receipt.selected.state_daa;
        if !available(base, elapsed, &role, &self.funding, daa) {
            return Err(invalid());
        }
        let paid = self
            .paid
            .map(|request| -> io::Result<_> {
                let plan = params.palw_tb1_generation.and_then(|r| r.follow_plan).ok_or_else(invalid)?;
                let exec = resolve(request.exec, RecoveryPurpose::Exec)?;
                let panel = resolve(request.panel, RecoveryPurpose::Panel)?;
                if !available(base, elapsed, &exec, &request.funding, daa) || !available(base, elapsed, &panel, &request.funding, daa)
                {
                    return Err(invalid());
                }
                let follow_on = submission::derive_plan(plan, receipt, base, &exec, &panel)?;
                Ok(Paid { exec, panel, follow_on, funding: request.funding })
            })
            .transpose();
        // Refusal of the paid opening must not suppress independent ROLE.
        let rejected = paid.is_err();
        Ok((role, self.funding, paid.ok().flatten(), rejected))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Hash64, config::params::TESTNET_PARAMS, palw_tb1::stage_capacity::TESTNET12_INITIAL_POLICY};

    #[test]
    fn template_uses_the_signed_dates_and_real_transport_budget() {
        let template = ServiceTemplate {
            start_edges: 22,
            phase_edges: [49, 17, 17, 17],
            rates: [1; 4],
            first_freeze: 275,
            max_edges: 277,
            freeze_lead_daa: 3,
        };
        let mut round = RecoveryRound {
            vss_and_freeze_blue: [2820, 2869, 2886, 2903, 2920, 3076],
            release_from_daa: 1547,
            deadline_exclusive_daa: 1555,
            freeze_policy: Hash64::default(),
        };
        let resolve =
            |t: ServiceTemplate, r: &RecoveryRound| t.resolve(&TESTNET_PARAMS, &TESTNET12_INITIAL_POLICY, RecoveryPurpose::Panel, r);
        let first = resolve(template, &round).unwrap();
        assert_eq!(first.lane.freeze_from_daa, 1544);
        assert_eq!(first.lane.min_blue, round.vss_and_freeze_blue);
        assert_eq!(first.demand[3][1], 12330);
        let duty = super::super::super::book::Slot { start: 122, end: 125, load: [1; 9] };
        let funds = Funding { owner: [1; 64], coins: &[([2; 64], 0)], duties: &[duty] };
        assert!(available(100, 21, &first, &funds, 1546));
        assert!(!available(100, 22, &first, &funds, 1546));
        assert!(!available(101, 21, &first, &funds, 1546));
        assert!(!available(100, 0, &first, &funds, 1547));
        assert!(!available(u64::MAX, 1, &first, &funds, 1546));
        for bad in [
            ServiceTemplate { first_freeze: 122, ..template },
            ServiceTemplate { first_freeze: 278, ..template },
            ServiceTemplate { phase_edges: [47, 17, 17, 17], ..template },
            ServiceTemplate { rates: [2; 4], ..template },
            ServiceTemplate { freeze_lead_daa: 0, ..template },
            ServiceTemplate { freeze_lead_daa: 1548, ..template },
        ] {
            assert!(resolve(bad, &round).is_err());
        }
        round.release_from_daa += 316;
        round.deadline_exclusive_daa += 316;
        round.vss_and_freeze_blue = round.vss_and_freeze_blue.map(|n| n + 631);
        let next = resolve(template, &round).unwrap();
        assert_eq!(next.lane.freeze_from_daa, 1860);
        assert_eq!(next.lane.min_blue, round.vss_and_freeze_blue);
    }
}
