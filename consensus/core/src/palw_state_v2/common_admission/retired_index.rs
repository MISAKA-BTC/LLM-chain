//! Retirement and artifact exclusion have the same lifetime. The former
//! market preserved in the ballot is no longer a live pool.
use super::{TABLE, key, retirement, retirement_key};
use crate::{Hash64, palw_kernel_route_v1::PalwKernelRouteStateV1};
use std::io;

pub(super) const MODEL: &[u8] = b"BMR1/retired-model/";
pub(super) const ARTIFACT: &[u8] = b"BMR1/retired-root/";

pub(in crate::palw_state_v2) fn validate_snapshot(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    let corrupt = || io::Error::new(io::ErrorKind::InvalidData, "inconsistent BMR1 retirement record, retired artifact or live pool");
    for prefix in [MODEL, ARTIFACT] {
        for ((_, id), raw) in
            route.aux.range((TABLE, prefix.to_vec())..).take_while(|((table, id), _)| *table == TABLE && id.starts_with(prefix))
        {
            let subject = Hash64::from_bytes(id[prefix.len()..].try_into().map_err(|_| corrupt())?);
            if prefix == MODEL {
                let record: retirement::Record = borsh::from_slice(raw)?;
                if record.ballot.model != subject
                    || record.daa >= record.ballot.deadline
                    || record.burned_misaka_sompi().is_none()
                    || route.aux.contains_key(&(TABLE, key(b'n', &subject.as_bytes())))
                    || route.aux_row::<Hash64>(TABLE, &retirement_key(ARTIFACT, record.ballot.artifact)) != Some(subject)
                {
                    return Err(corrupt());
                }
            } else {
                let model: Hash64 = borsh::from_slice(raw)?;
                if route
                    .aux_row::<retirement::Record>(TABLE, &retirement_key(MODEL, model))
                    .is_none_or(|record| record.ballot.artifact != subject || record.ballot.model != model)
                {
                    return Err(corrupt());
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        palw_bmr1::{ReceiptScope, RetirementLotScope},
        palw_kernel_route_v1::palw_kernel_route_policy_v1,
        palw_model_market_v1::moe3::MarketAmounts,
    };
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    #[test]
    fn retirement_snapshot_requires_both_indexes_exact_deadline_and_no_live_pool() {
        let mut route = PalwKernelRouteStateV1::new(
            palw_kernel_route_policy_v1(h(1), h(2)),
            None,
            misaka_palw_kernel::rows::LedgerScalarsV1 { daa: 15, burned: 0 },
        );
        let model = h(3);
        let artifact = h(4);
        let mut record = retirement::Record {
            ballot: retirement::Ballot {
                genesis: h(1),
                parent: h(2),
                state_root: h(5),
                case_id: h(6),
                opening: h(7),
                model,
                artifact,
                sequence: 1,
                deadline: 15,
                lots: RetirementLotScope { digest: h(8), count: 0, registrant_sompi: 0, mining_sompi: 0 },
                market: MarketAmounts {
                    virtual_cash: 10,
                    real_cash: 4,
                    seed_floor: 2,
                    inventory: 3,
                    holders: 1,
                    retired: 0,
                    issued: 4,
                },
                receipts: ReceiptScope { digest: h(9), claims: 0, remaining_quanta: 0, unissued_budget_sompi: 0 },
            },
            quorum: [1; 64],
            block: h(10),
            daa: 14,
        };
        let forward = (TABLE, retirement_key(MODEL, model));
        let reverse = (TABLE, retirement_key(ARTIFACT, artifact));
        let market = (TABLE, key(b'n', &model.as_bytes()));
        validate_snapshot(&route).unwrap();
        route.aux.insert(forward.clone(), borsh::to_vec(&record).unwrap());
        assert!(validate_snapshot(&route).is_err());
        route.aux.insert(reverse.clone(), borsh::to_vec(&model).unwrap());
        validate_snapshot(&route).unwrap();
        route.aux.insert(market.clone(), borsh::to_vec(&record.ballot.market).unwrap());
        assert!(validate_snapshot(&route).is_err());
        route.aux.remove(&market);
        let extra = (TABLE, retirement_key(ARTIFACT, h(11)));
        route.aux.insert(extra.clone(), borsh::to_vec(&model).unwrap());
        assert!(validate_snapshot(&route).is_err());
        route.aux.remove(&extra);
        record.daa = 15;
        route.aux.insert(forward.clone(), borsh::to_vec(&record).unwrap());
        assert!(validate_snapshot(&route).is_err());
        route.aux.remove(&forward);
        assert!(validate_snapshot(&route).is_err());
        route.aux.remove(&reverse);
        validate_snapshot(&route).unwrap();
    }
}
