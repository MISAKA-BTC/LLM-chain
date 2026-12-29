//! Physical fee payments, response capacity and finder entitlements have
//! different owners. Preserve all three even after a late inconclusive cut.
use super::*;
use kaspa_consensus_core::palw_gc2::court_v3::{
    ResponseFunding,
    settlement::{AwardPayments, Collection},
};

pub(super) fn responses(f: &ResponseFunding) -> Value {
    json!({"payer":f.payer,"original":f.original.map(output),"current":f.current.map(output),
        "maximumSompi":f.maximum.to_string(),"remainingSompi":f.remaining.to_string(),
        "supplierPaidSompi":f.supplier_paid.to_string(),"thirdPartyPaidSompi":f.third_party_paid.to_string(),
        "held":f.held})
}

pub(super) fn recoveries(debits: &[(Collection, AwardPayments)]) -> io::Result<Value> {
    let mut rows = Vec::new();
    let mut totals = [0u128; 9];
    for (c, p) in debits {
        let parts = [c.debit, c.initial_burn, c.reserved, c.awarded, c.terminal_burn, p.unqueued, p.queued, p.paid, p.unconfirmed];
        if parts[1..5].iter().copied().try_fold(0u64, u64::checked_add) != Some(c.debit)
            || parts[5..].iter().copied().try_fold(0u64, u64::checked_add) != Some(c.awarded)
        {
            return Err(bad("Court recovery does not balance"));
        }
        for (sum, v) in totals.iter_mut().zip(parts) {
            *sum = sum.checked_add(u128::from(v)).ok_or_else(|| bad("Court recovery overflow"))?;
        }
        if rows.len() < DISPLAY {
            rows.push(json!({"offence":c.offence,"owner":c.owner,"funding":output(c.funding.0),
                "lot":c.lot.to_string(),"sequence":c.sequence.to_string(),"capSompi":c.cap.to_string(),
                "beneficiary":c.beneficiary,"amounts":amounts(parts.map(u128::from))}));
        }
    }
    Ok(json!({"count":debits.len().to_string(),"totals":amounts(totals),"entries":rows}))
}

fn amounts(values: [u128; 9]) -> Value {
    let [debit, initial, reserved, awarded, terminal, unqueued, queued, paid, unknown] = values.map(|v| v.to_string());
    json!({"debit":debit,"initialBurn":initial,"reserved":reserved,"awarded":awarded,"terminalBurn":terminal,
           "unqueued":unqueued,"queued":queued,"paid":paid,"unconfirmed":unknown})
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_state_v2::PalwBondKeyV2;
    #[test]
    fn entitlement_and_restored_payment_are_disjoint_even_for_omitted_lots() {
        let h = Hash64::from_u64_word;
        let rows: Vec<_> = (1..=33)
            .map(|i| {
                (
                    Collection {
                        offence: h(i),
                        owner: h(34),
                        funding: PalwBondKeyV2(TransactionOutpoint::new(h(35), 1)),
                        lot: i,
                        sequence: 0,
                        cap: 21,
                        debit: 21,
                        initial_burn: 13,
                        reserved: 0,
                        awarded: 8,
                        beneficiary: Some(h(36)),
                        terminal_burn: 0,
                    },
                    AwardPayments { unqueued: 1, queued: 2, paid: 3, unconfirmed: 2 },
                )
            })
            .collect();
        let view = recoveries(&rows).unwrap();
        assert_eq!(view["entries"].as_array().unwrap().len(), DISPLAY);
        assert_eq!(view["totals"]["awarded"], "264");
        assert_eq!(view["totals"]["paid"], "99");
        let mut broken = rows;
        broken[32].1.paid += 1;
        assert!(recoveries(&broken).is_err());
    }
}
