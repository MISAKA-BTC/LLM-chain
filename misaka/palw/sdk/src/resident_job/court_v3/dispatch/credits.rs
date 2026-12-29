//! Rebuild the source order and every charge independently of the RPC.
//! Display only a bounded prefix. The totals still cover all prior slots.
use super::*;
use kaspa_consensus_core::{
    api::CourtCreditsV3,
    palw_gc2::court_v3::upload::{Book, ServiceCredit, ServicePurpose},
};

#[derive(Default)]
pub(super) struct ExpectedCredits {
    count: u64,
    totals: [u128; 3],
    shown: Vec<(Hash64, Hash64, ServiceCredit)>,
}

impl ExpectedCredits {
    pub(super) fn new(book: &Book) -> io::Result<Self> {
        let mut result = Self::default();
        book.visit_identified_credits(|ids, key, credit| {
            let error = || bad("Court service credit overflow");
            result.count = result.count.checked_add(1).ok_or_else(error)?;
            let amount = &mut result.totals[credit.purpose.column()];
            *amount = amount.checked_add(credit.amount.into()).ok_or_else(error)?;
            if result.shown.len() < DISPLAY {
                result.shown.push((ids.deposit, key, credit));
            }
            Ok(())
        })?;
        Ok(result)
    }

    pub(super) fn project(&self, data: &CourtCreditsV3) -> Option<Value> {
        if self.count != data.count
            || self.shown.len() != data.visible.len()
            || (0..3).any(|i| data.paid[i].checked_add(data.queued[i]) != Some(self.totals[i]))
        {
            return None;
        }
        let mut rows = Vec::new();
        for ((deposit, key, expected), leg) in self.shown.iter().zip(&data.visible) {
            if *expected != leg.credit {
                return None;
            }
            let c = leg.credit;
            let (purpose, part) = match c.purpose {
                ServicePurpose::Delivery(i) => ("delivery", Some(i)),
                ServicePurpose::Judgment => ("adjudication", None),
                ServicePurpose::Refund => ("refund", None),
            };
            let drain = leg.drain.map(|o| {
                json!({"block":o.block,"transactionId":o.transaction,"outputIndex":o.index,
                "valueSompi":o.value.to_string()})
            });
            rows.push(json!({"depositId":deposit,"creditId":key,"source":c.source,"block":c.block,"recipient":c.recipient,
                "purpose":purpose,"partIndex":part,"amountSompi":c.amount.to_string(),"drain":drain}));
        }
        let column = |i: usize| json!({"paidSompi":data.paid[i].to_string(),"queuedSompi":data.queued[i].to_string()});
        Some(json!({"count":data.count.to_string(),"delivery":column(0),"adjudication":column(1),"refund":column(2),"rows":rows}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::api::CourtLegV3;
    #[test]
    fn a_matching_total_does_not_replace_the_original_part_payee_or_its_hidden_fee() {
        let h = Hash64::from_u64_word;
        let c = ServiceCredit { source: h(1), block: h(2), recipient: h(3), purpose: ServicePurpose::Delivery(0), amount: 7 };
        let shown: Vec<_> = (0..DISPLAY)
            .map(|i| (h(8), h(i as u64 + 20), ServiceCredit { purpose: ServicePurpose::Delivery(i as u32), ..c }))
            .collect();
        let expected = ExpectedCredits { count: DISPLAY as u64 + 1, totals: [7 * DISPLAY as u128, 0, 3], shown };
        let mut data = CourtCreditsV3 {
            count: expected.count,
            paid: [0; 3],
            queued: expected.totals,
            visible: expected.shown.iter().map(|&(_, _, credit)| CourtLegV3 { credit, drain: None }).collect(),
        };
        let result = expected.project(&data).unwrap();
        assert_eq!(result["rows"][0]["creditId"], json!(h(20)));
        assert_eq!(result["rows"][0]["depositId"], json!(h(8)));
        assert_eq!(result["refund"]["queuedSompi"], "3");
        data.visible[0].credit.recipient = h(4);
        assert!(expected.project(&data).is_none());
        data.visible[0].credit.recipient = h(3);
        data.queued[2] -= 1;
        data.queued[1] += 1;
        assert!(expected.project(&data).is_none());
    }
}
