//! Diagnostic prefix of the quoted fee choices. The same sequence must
//! keep its original ordinal and independent carrier through every stage.
//! This is neither authorization nor a projection of confirmed Work.
use super::*;
use kaspa_consensus_core::palw_state_v2::fast_jobs::PreparedJobRoomV1;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(super) enum Stop {
    Expired,
    OwnerLimit,
    EndOfAuthority,
    ScanLimit,
    FeeChoice,
    SharedClaim,
    CarrierRead,
    CarrierWindow,
    Carrier,
    ServiceRead,
    Release,
    Preparing,
    Ready,
    Capacity,
    DeliveryPlan,
    MeterRead,
    MeterSpent,
    Inconsistent,
}

impl Stop {
    pub(super) fn resume(self) -> &'static str {
        match self {
            Self::Expired | Self::OwnerLimit | Self::EndOfAuthority => {
                "use independent authorized work within its original budget and deadline"
            }
            Self::ScanLimit => "repeat the bounded fee scan as the selected intake advances",
            Self::FeeChoice => "recheck distinct selected Original and review inputs within their fee limits",
            Self::SharedClaim => "reload the original holder reservations and selected receipts",
            Self::CarrierRead | Self::Inconsistent | Self::ServiceRead => "reload one selected publication and the original offer",
            Self::CarrierWindow => "recheck the remaining explicit inputs at the next ordinary quote",
            Self::Carrier => "recheck an independent carrier against cumulative payer limits and locks",
            Self::Release => "recheck current release quorum and seat backing",
            Self::Preparing | Self::Ready => "wait for selected independent Ready and backed holders before the original cut",
            Self::Capacity => "recheck the reported native budget, review and retention hold after selected release",
            Self::DeliveryPlan => "recheck all original and replacement turns for this exact ordinal",
            Self::MeterRead => "reload the pinned transfer plan and unchanged meter",
            Self::MeterSpent => "recheck unused cold transfer windows within the original deadline",
        }
    }
}

pub(super) struct Coverage {
    pub sequences: Vec<u64>,
    pub at: Option<u64>,
    pub stop: Stop,
}

impl Forecast {
    // Independent intake can still consider a later fee choice after a miss.
    // Do not substitute it into an earlier row of this cumulative quote.
    pub(super) fn coverage(
        &self,
        current: (u64, u64),
        daa: u64,
        fees: &BTreeSet<u64>,
        direct: Option<&[u64]>,
        room: Option<&PreparedJobRoomV1>,
        metered: Option<&BTreeSet<u64>>,
    ) -> Coverage {
        let mut sequences = Vec::new();
        let mut previous = current;
        let mut at = None;
        let stop = (|| {
            if daa >= self.expires {
                return Stop::Expired;
            }
            if self.remaining == 0 {
                return Stop::OwnerLimit;
            }
            if self.slots.len() > MAX_PROBES || self.slots.len() as u64 > self.remaining {
                return Stop::Inconsistent;
            }
            for (i, &(seq, ordinal)) in self.slots.iter().enumerate() {
                at = Some(seq);
                if seq <= previous.0
                    || ordinal <= previous.1
                    || seq >= self.end
                    || self.pairs.first_unchecked.is_some_and(|cut| seq >= cut)
                {
                    return Stop::Inconsistent;
                }
                if !fees.contains(&seq) {
                    return Stop::SharedClaim;
                }
                let Some(rows) = direct else { return Stop::CarrierRead };
                if rows.get(i) != Some(&seq) {
                    return if self.direct.as_ref().is_some_and(|v| v.len() > i) {
                        Stop::SharedClaim
                    } else if self.truncated_roots == Some(true) {
                        Stop::CarrierWindow
                    } else {
                        Stop::Carrier
                    };
                }
                let Some(plan) = room else { return Stop::ServiceRead };
                if plan.current_release_support != Some(true) {
                    return Stop::Release;
                }
                if plan.preparing.contains(&seq) {
                    return Stop::Preparing;
                }
                if !plan.sequences.contains(&seq) {
                    return Stop::Ready;
                }
                if i >= plan.additional {
                    return Stop::Capacity;
                }
                if self.delivery.as_ref().and_then(|d| d.ordinals.get(&seq)) != Some(&ordinal) {
                    return Stop::DeliveryPlan;
                }
                let Some(fresh) = metered else { return Stop::MeterRead };
                if !fresh.contains(&seq) {
                    return Stop::MeterSpent;
                }
                sequences.push(seq);
                previous = (seq, ordinal);
            }
            at = None;
            if sequences.len() as u64 >= self.remaining {
                Stop::OwnerLimit
            } else if let Some(cut) = self.pairs.first_unchecked {
                at = Some(cut);
                Stop::ScanLimit
            } else if previous.0.checked_add(1).is_none_or(|next| next >= self.end) {
                Stop::EndOfAuthority
            } else {
                Stop::FeeChoice
            }
        })();
        Coverage { sequences, at, stop }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Forecast, PreparedJobRoomV1) {
        let slots = vec![(7, 20), (8, 22)];
        let ordinals = slots.iter().copied().collect();
        let forecast = Forecast {
            generation: 1,
            daa: 40,
            expires: 41,
            carrier_fee: 5,
            review_inputs: BTreeMap::from([(6, 31), (7, 47), (8, 59)]),
            later_fees: BTreeMap::from([(7, 3), (8, 4)]),
            review: kaspa_consensus_core::palw_minimal_review_v1::job::ReviewPaymentEnvelope {
                actions: 4,
                service_sompi: 17,
                transaction_sompi: 12,
            },
            remaining: 3,
            end: 9,
            pairs: Pairs::default(),
            slots,
            delivery: Some(DeliveryProjection { booking: Vec::new(), ordinals }),
            truncated_roots: Some(false),
            direct: Some(vec![]),
        };
        let plan =
            PreparedJobRoomV1 { sequences: vec![7, 8], additional: 2, current_release_support: Some(true), ..Default::default() };
        (forecast, plan)
    }

    #[test]
    fn series_uses_each_original_carrier_quote_and_repeats_only_fixed_prices() {
        let (mut f, plan) = fixture();
        let prefix = assess(&f, &plan).sequences;
        let costs = f.requirements(6, &prefix, u64::MAX).unwrap();
        assert_eq!((costs.jobs, costs.job_carrier_at_quote_sompi), (3, 5 + 3 + 4));
        assert_eq!(costs.input_bound_sompi, Some((31 + 47 + 59) * 4));
        f.review_inputs.remove(&8);
        assert_eq!(f.requirements(6, &prefix, 10).unwrap().input_bound_sompi, None);
        assert_eq!(costs.original_cap_sompi, u128::from(u64::MAX) * 3);
        assert_eq!((costs.actions, costs.service_sompi, costs.transport_cap_sompi), (12, 51, 36));
        assert!(f.requirements(6, &[8], 10).is_none());
        assert!(f.requirements(6, &[7, 7], 10).is_none());
        f.later_fees.remove(&8);
        assert!(f.requirements(6, &prefix, 10).is_none());
        assert_eq!(f.requirements(6, &[7], 10).unwrap().job_carrier_at_quote_sompi, 8);
        assert_eq!(f.requirements(6, &[], 10).unwrap().job_carrier_at_quote_sompi, 5);
    }

    fn assess(f: &Forecast, plan: &PreparedJobRoomV1) -> Coverage {
        let both = BTreeSet::from([7, 8]);
        f.coverage((6, 19), 40, &both, Some(&[7, 8]), Some(plan), Some(&both))
    }

    #[test]
    fn conditional_prefix_never_adds_preparing_capacity_or_jumps_a_missing_turn() {
        let (mut f, mut plan) = fixture();
        assert_eq!(assess(&f, &plan).sequences, [7, 8]);
        plan.additional = 1;
        let prefix = assess(&f, &plan);
        assert_eq!((prefix.sequences, prefix.stop, prefix.at), (vec![7], Stop::Capacity, Some(8)));
        plan.preparing = vec![7];
        plan.projected_additional = 1;
        plan.sequences = vec![8];
        let prefix = assess(&f, &plan);
        assert_eq!((prefix.sequences, prefix.stop, prefix.at), (vec![], Stop::Preparing, Some(7)));
        plan.current_release_support = None;
        assert_eq!(assess(&f, &plan).stop, Stop::Release);
        f.expires = 40;
        assert_eq!(assess(&f, &plan).stop, Stop::Expired);
    }

    #[test]
    fn conditional_prefix_requires_same_ordinal_unused_windows_and_unique_carriers() {
        let (mut f, plan) = fixture();
        let both = BTreeSet::from([7, 8]);
        let last = BTreeSet::from([8]);
        let prefix = |fees: &BTreeSet<u64>, carriers: Option<&[u64]>, fresh: Option<&BTreeSet<u64>>| {
            f.coverage((6, 19), 40, fees, carriers, Some(&plan), fresh)
        };
        assert_eq!(prefix(&last, Some(&[7, 8]), Some(&both)).stop, Stop::SharedClaim);
        assert_eq!(prefix(&both, None, Some(&both)).stop, Stop::CarrierRead);
        assert_eq!(prefix(&both, Some(&[7]), Some(&both)).sequences, [7]);
        assert_eq!(prefix(&both, Some(&[8]), Some(&both)).stop, Stop::Carrier);
        assert_eq!(prefix(&both, Some(&[7, 8]), None).stop, Stop::MeterRead);
        let spent = prefix(&both, Some(&[7, 8]), Some(&last));
        assert_eq!((spent.sequences, spent.stop), (vec![], Stop::MeterSpent));
        f.delivery.as_mut().unwrap().ordinals.insert(7, 21);
        assert_eq!(assess(&f, &plan).stop, Stop::DeliveryPlan);
    }

    #[test]
    fn conditional_prefix_distinguishes_ledger_limits_from_unexamined_inputs() {
        let (mut f, plan) = fixture();
        f.slots.truncate(1);
        f.pairs.first_unchecked = Some(8);
        let partial = assess(&f, &plan);
        assert_eq!((partial.sequences, partial.stop, partial.at), (vec![7], Stop::ScanLimit, Some(8)));
        f.remaining = 1;
        assert_eq!(assess(&f, &plan).stop, Stop::OwnerLimit);
        f.truncated_roots = Some(true);
        let missing = f.coverage((6, 19), 40, &BTreeSet::from([7]), Some(&[]), Some(&plan), None);
        assert_eq!(missing.stop, Stop::CarrierWindow);
        f.slots[0].1 = 19;
        assert_eq!(assess(&f, &plan).stop, Stop::Inconsistent);
    }
}
