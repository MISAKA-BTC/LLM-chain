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
                    || record.ballot.market.effective_reserve().is_err()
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

// This ledger starts with the bond policy. A pre-policy ballot is
// historical evidence, never a fresh debit of an old pool at startup.
fn retirement_amounts(
    route: &PalwKernelRouteStateV1,
    genesis: Hash64,
    tip_daa: u64,
    policy_from: Option<u64>,
) -> io::Result<(u128, u128)> {
    let mut burned = 0u128;
    let mut unissued = 0u128;
    for ((table, key), raw) in route.aux.range((TABLE, MODEL.to_vec())..) {
        if *table != TABLE || !key.starts_with(MODEL) {
            break;
        }
        let record: retirement::Record = borsh::from_slice(raw)?;
        if record.ballot.genesis != genesis || record.daa > tip_daa {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "retirement outside selected history"));
        }
        if policy_from.is_some_and(|cut| record.daa >= cut) {
            burned = burned.checked_add(record.burned_misaka_sompi().ok_or(io::ErrorKind::InvalidData)?)
                .ok_or(io::ErrorKind::InvalidData)?;
            unissued = unissued.checked_add(record.ballot.receipts.unissued_budget_sompi).ok_or(io::ErrorKind::InvalidData)?;
        }
    }
    Ok((burned, unissued))
}

impl crate::palw_state_v2::PalwChainStateV2 {
    /// The former pool may identify frozen POSITION and release escrow.
    /// Never expose it as tradable liquidity or recreate the live row.
    pub(in crate::palw_state_v2) fn frozen_market(
        &self, model: Hash64, at: u64,
    ) -> Option<crate::palw_model_market_v1::moe3::MarketAmounts> {
        let route = self.kernel_route.as_ref()?;
        let record = self.bmr1_retirement(model)?;
        if record.ballot.model != model || record.daa > at || record.daa >= record.ballot.deadline
            || route.aux.contains_key(&(TABLE, key(b'n', model.as_byte_slice())))
            || route.aux_row::<Hash64>(TABLE, &retirement_key(ARTIFACT, record.ballot.artifact)) != Some(model)
        {
            return None;
        }
        record.ballot.market.effective_reserve().ok()?;
        record.burned_misaka_sompi()?;
        Some(record.ballot.market)
    }

    pub fn check_retired_pool_history(&self, params: &crate::config::params::Params) -> io::Result<()> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(()) };
        validate_snapshot(route)?;
        let totals = self.bmr1_supply_totals().map_err(|_| io::ErrorKind::InvalidData)?;
        let expected = retirement_amounts(
            route, params.genesis.hash, self.last_point().map_or(0, |p| p.daa_score), params.palw_bmr1_policy.map(|p| p.from_daa),
        )?;
        if expected != (totals.retirement_burn, totals.cancelled_unissued) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "retired pool burn or unissued budget differs from the ballots"));
        }
        Ok(())
    }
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
        // The current four sompi include two locked seed sompi. Neither
        // the ten virtual sompi nor unissued quanta are actual burns.
        assert_eq!(retirement_amounts(&route, h(1), 14, Some(14)).unwrap(), (4, 0));
        assert_eq!(retirement_amounts(&route, h(1), 14, Some(15)).unwrap(), (0, 0));
        assert!(retirement_amounts(&route, h(1), 13, Some(14)).is_err());
        assert!(retirement_amounts(&route, h(2), 14, Some(14)).is_err());
        let mut other = record.clone();
        other.ballot.receipts.unissued_budget_sompi = 31;
        other.ballot.lots.registrant_sompi = 3;
        other.ballot.lots.mining_sompi = 7;
        route.aux.insert(forward.clone(), borsh::to_vec(&other).unwrap());
        assert_eq!(retirement_amounts(&route, h(1), 15, Some(0)).unwrap(), (14, 31));
        other.ballot.market.seed_floor = 5;
        route.aux.insert(forward.clone(), borsh::to_vec(&other).unwrap());
        assert!(validate_snapshot(&route).is_err());
        route.aux.insert(forward.clone(), borsh::to_vec(&record).unwrap());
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
