//! RFC-0014. Native Final and actual paid startup supply are independent
//! transitions. A T13 provisional budget needs both, in either order.
use super::*;

#[derive(Clone, Copy, Debug)]
pub(in crate::palw_state_v2) enum Boundary {
    Final(Hash64),
    Supply(Hash64),
    Maturity(Hash64),
}

impl Boundary {
    pub(super) fn issues_for(self, provisional: bool) -> bool {
        match self {
            Self::Final(_) | Self::Supply(_) => provisional,
            Self::Maturity(_) => !provisional,
        }
    }

    pub(super) fn eligible_claim(self, state: &PalwChainStateV2, provisional: bool) -> io::Result<Option<Hash64>> {
        let claim = match self {
            Self::Maturity(claim) => return Ok(Some(claim)), // validate an existing grant, never backfill a provisional one
            Self::Supply(_) if !provisional => return Ok(None),
            Self::Final(claim) | Self::Supply(claim) => claim,
        };
        let market_1 = state.gc2_minimal_contract()?.is_some_and(|c| c.is_t13_market_1());
        // fast_public_window authenticates every native probe and fee
        // against the accepted approval. A mere payload pin is insufficient.
        let opened = if market_1 { state.fast_public_window(claim)?.map(|w| w.opened) } else { None };
        Ok(self.admits(market_1, opened, state.last_point().copied()).then_some(claim))
    }

    fn admits(self, market_1: bool, opened: Option<PalwBlockContextV2>, point: Option<PalwBlockContextV2>) -> bool {
        match self {
            Self::Final(_) => !market_1 || opened.is_some(),
            // Earlier partial probes and later ordinary disclosures cannot issue.
            Self::Supply(_) => market_1 && opened.is_some() && opened == point,
            Self::Maturity(_) => false,
        }
    }
}

pub(super) fn provisional_daa(state: &PalwChainStateV2, claim: Hash64, final_daa: u64, market_1: bool) -> io::Result<Option<u64>> {
    let opened = if market_1 { state.fast_public_window(claim)?.map(|w| w.opened) } else { None };
    Ok(first_eligible_daa(final_daa, market_1, opened))
}

fn first_eligible_daa(final_daa: u64, market_1: bool, opened: Option<PalwBlockContextV2>) -> Option<u64> {
    if market_1 { Some(final_daa.max(opened?.daa_score)) } else { Some(final_daa) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(n: u64, daa_score: u64) -> PalwBlockContextV2 {
        PalwBlockContextV2 { block: Hash64::from_u64_word(n), daa_score, blue_score: n, subsidy: 0 }
    }

    #[test]
    fn t13_waits_for_both_native_events_and_binds_the_last_daa() {
        let claim = Hash64::from_u64_word(1);
        let first = point(2, 40);
        let last = point(3, 43);
        assert!(!Boundary::Final(claim).admits(true, None, Some(first)));
        assert!(!Boundary::Supply(claim).admits(true, None, Some(last)));
        assert_eq!(first_eligible_daa(40, true, None), None);
        assert!(Boundary::Supply(claim).admits(true, Some(last), Some(last)));
        assert_eq!(first_eligible_daa(40, true, Some(last)), Some(43));
        assert!(Boundary::Final(claim).admits(true, Some(first), Some(last)));
        assert_eq!(first_eligible_daa(43, true, Some(first)), Some(43));
        assert!(!Boundary::Supply(claim).admits(true, Some(last), Some(point(4, 43))));
        assert!(!Boundary::Maturity(claim).issues_for(true));
        assert!(Boundary::Maturity(claim).issues_for(false));
        assert!(!Boundary::Supply(claim).issues_for(false));
        assert!(!Boundary::Final(claim).issues_for(false));
    }

    #[test]
    fn legacy_provisional_issuance_remains_final_only() {
        let claim = Hash64::from_u64_word(1);
        let later = point(4, 100);
        assert!(Boundary::Final(claim).admits(false, None, Some(point(3, 90))));
        assert!(!Boundary::Supply(claim).admits(false, Some(later), Some(later)));
        assert_eq!(first_eligible_daa(90, false, Some(later)), Some(90));
    }
}
