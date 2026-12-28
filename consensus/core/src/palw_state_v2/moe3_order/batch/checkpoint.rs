//! Reconcile the authenticated owner rows with the market supply on cold
//! import. Never scan all accounts when processing an individual order.
use super::*;
mod authority;
pub(super) mod holdings;
mod replay;
pub(super) use replay::check as check_replay;
pub(super) use authority::verify as verify_journal;
use crate::palw_model_market_v1::moe3::POSITION_ATOMS_PER_WHOLE;
use crate::palw_state_v2::moe3_migration::ACTIVE;

const RETIRED: &[u8] = b"BMR1/retired-model/";
const BAD: PalwStateV2Error = DeltaMismatch("inconsistent selected POSITION supply");
const CLOCK_ERROR: PalwStateV2Error = DeltaMismatch("market clock outside selected contract");

impl PalwChainStateV2 {
    /// Check the contract selected by the caller's chain parameters, including
    /// the absence of a book before activation. Only for cold checkpoints.
    pub fn check_market_checkpoint_v1(&self, expected: Option<Profile>) -> Result<(), PalwStateV2Error> {
        if let Some(route) = &self.kernel_route {
            // Rebuild reservation indexes from OPEN before counting locks.
            check_refund_snapshot(route, Some(&self.pending_payouts)).map_err(|e| {
                if e.kind() == io::ErrorKind::OutOfMemory {
                    PalwStateV2Error::NativeResource(NativeCoverageV1::unsupported::<Self>(
                        "restored market journal", "allocator refused checkpoint workspace",
                    ))
                } else {
                    DeltaMismatch("invalid restored market journal")
                }
            })?;
        }
        self.check_market_clock(expected)?;
        self.check_position_supply()?;
        mdc::history::validate_state(self)
    }

    fn check_market_clock(&self, expected: Option<Profile>) -> Result<(), PalwStateV2Error> {
        let raw = self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, CLOCK.to_vec())));
        let Some(raw) = raw else {
            return if expected.is_none() { Ok(()) } else { Err(CLOCK_ERROR) };
        };
        let (origin, current, p): Clock = borsh::from_slice(raw).map_err(|_| CLOCK_ERROR)?;
        let tip = self.last_point().ok_or(CLOCK_ERROR)?.daa_score;
        if expected != Some(p)
            || !p.valid()
            || p.activation_daa > tip
            || current < origin
            || self.selected_rate_clock_ms().map_err(|_| CLOCK_ERROR)?.is_none_or(|ms| current > ms)
        {
            return Err(CLOCK_ERROR);
        }
        if p.listing.is_some() {
            // The route-only snapshot checks the listing clock and RANK
            // bijection. Only the selected checkpoint also has the tip DAA.
            venue::check_deadlines(self.kernel_route.as_ref().ok_or(CLOCK_ERROR)?, p, tip)?;
        }
        Ok(())
    }

    // All four namespaces are ordered by raw model id. Merge their cursors
    // with the active and retired book streams using constant extra space.
    pub(in crate::palw_state_v2) fn check_position_supply(&self) -> Result<(), PalwStateV2Error> {
        let Some(route) = &self.kernel_route else { return Ok(()) };
        let mut live = mdc::rows(route, b"n").peekable();
        let mut retired = mdc::rows(route, RETIRED).peekable();
        let mut balances =
            [b"MOE3h".as_slice(), b"MOE3p", reservations::ACCOUNT, ACTIVE].map(|prefix| mdc::rows(route, prefix).peekable());
        loop {
            let id = match (live.peek(), retired.peek()) {
                (None, None) => break,
                (Some((a, _)), Some((b, _))) if a == b => return Err(BAD),
                (Some((a, _)), Some((b, _))) if a < b => live.next(),
                (Some(_), Some(_)) | (None, Some(_)) => retired.next(),
                (Some(_), None) => live.next(),
            }
            .ok_or(BAD)?
            .0;
            let model = Hash64::from_bytes(id.try_into().map_err(|_| BAD)?);
            let market = match self.read_moe3_market(model)? {
                Some(m) => m,
                None => self.bmr1_retirement(model).filter(|r| r.ballot.model == model).ok_or(BAD)?.ballot.market,
            };
            market.effective_reserve().map_err(|_| BAD)?;
            let mut total = 0u128;
            for (kind, rows) in balances.iter_mut().enumerate() {
                while let Some((k, raw)) = rows.next_if(|(k, _)| k.starts_with(id)) {
                    let atoms = match (kind, k.len()) {
                        (0, 128) | (1, 132) => borsh::from_slice::<u128>(raw).map_err(|_| BAD)?,
                        // Only the account index represents sell escrow. Do
                        // not count OPEN, price levels or allowances again.
                        (2, 128) => borsh::from_slice::<(u64, u64, u128)>(raw).map_err(|_| BAD)?.2,
                        (3, 64) => {
                            borsh::from_slice::<Hash64>(raw).map_err(|_| BAD)?;
                            self.model_positions
                                .range((model, Hash64::default())..)
                                .take_while(|((m, _), _)| m == &model)
                                .try_fold(0u128, |sum, (_, units)| {
                                    sum.checked_add(u128::from(*units) * POSITION_ATOMS_PER_WHOLE).ok_or(BAD)
                                })?
                        }
                        _ => return Err(BAD),
                    };
                    total = total.checked_add(atoms).ok_or(BAD)?;
                }
            }
            if total != market.holders {
                return Err(BAD);
            }
        }
        // Includes orphan accounts, broken keys, and migration markers with
        // no market. Retirement freezes the signed book rather than deleting
        // individual owner records.
        if balances.iter_mut().any(|rows| rows.next().is_some()) {
            return Err(BAD);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};
    use crate::palw_model_market_v1::moe3::MarketAmounts;

    #[test]
    fn migrated_whole_positions_count_once_until_redeemed() {
        let h = Hash64::from_u64_word;
        let (model, owner) = (h(10), h(11));
        let mut s = PalwChainStateV2::genesis();
        let mut r = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let atoms = POSITION_ATOMS_PER_WHOLE;
        let book = MarketAmounts {
            virtual_cash: 100,
            real_cash: 0,
            seed_floor: 0,
            inventory: atoms,
            holders: atoms,
            retired: 0,
            issued: 2 * atoms,
        };
        r.aux.insert((TABLE, key(b'n', model.as_byte_slice())), borsh::to_vec(&book).unwrap());
        r.aux.insert((TABLE, index(ACTIVE, model)), borsh::to_vec(&h(12)).unwrap());
        s.kernel_route = Some(r);
        s.model_positions.insert((model, owner), 1);
        // An unrelated unconverted position has its own legacy reserve.
        s.model_positions.insert((h(13), owner), 10);
        s.check_position_supply().unwrap();
        s.kernel_route.as_mut().unwrap().aux.insert((TABLE, wallet_position(model, owner)), borsh::to_vec(&atoms).unwrap());
        assert!(s.check_position_supply().is_err());
        s.model_positions.remove(&(model, owner));
        s.check_position_supply().unwrap();
        s.kernel_route.as_mut().unwrap().aux.insert((TABLE, wallet_position(model, owner)), vec![0u8; 15]);
        assert!(s.check_position_supply().is_err());
    }
}
