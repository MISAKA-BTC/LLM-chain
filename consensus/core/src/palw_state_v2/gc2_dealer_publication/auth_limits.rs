//! Upper bound of signature checks reopened by prepare_candidate_gc2_stage.
//! The static carrier (including input scripts) has a separate reservation.
//! Never infer approval from the number of rows or permit a partial stage.
use super::{invalid, owner, payment::BudgetCursor, record};
use crate::{config::params::Params, palw_state_v2::PalwChainStateV2, tx::Transaction};
use std::io;

const ORIGIN: u64 = 5 + 8; // PLAN dealers+sponsor, DEAL dealer+owner for each seat

// At four dealers with f=1, even one verification per distinct
// authorization (no repeated reads) needs three Ready per qualified
// dealer for three dealers. Neither the signed plan nor the independent
// funding consent can stand in for those Ready signatures.
pub(crate) const MINIMUM_QUALIFICATION_CHECKS: u64 = ORIGIN + 3 * 3;

fn reopened(kind: u8, units: [u16; 7]) -> io::Result<u64> {
    let (through, extra) = match kind {
        // authenticate_public_carrier checks a current broadcast once
        // directly (static) and once inside PublicTranscript::apply.
        0..=2 => (usize::from(kind), 1),
        3 => (3, 0),
        // Each paid Ready is checked at apply_payload and resolve_set.
        // A valid qualification needs at least 3 x 3 Ready. With ORIGIN
        // this already exceeds the transaction byte limit before any
        // frozen panel or certificate could be opened.
        record::PREPARATION | record::CLOSE | record::CONSENT => (4, u64::from(units[3])),
        // An authenticated publication requires both qualification
        // and the three earlier freeze votes. Its distinct signatures
        // alone exceed V1. Stop before opening the frozen panel.
        record::BATCH | record::CERTIFICATE => return Ok(MINIMUM_QUALIFICATION_CHECKS + 3),
        _ => return Err(invalid("unknown GC2 dealer stage")),
    };
    // Input units are u16 and there are at most four earlier phases.
    Ok(ORIGIN + extra + units[..through].iter().copied().map(u64::from).sum::<u64>())
}

impl PalwChainStateV2 {
    /// On delayed acceptance call this on the authenticated parent of the
    /// original source. Later payments must not change the replay budget.
    pub fn gc2_dealer_rechecks_v1(&self, params: &Params, tx: &Transaction) -> io::Result<Option<u64>> {
        let parent = self.last_point().ok_or_else(|| super::pending("missing GC2 publication parent"))?.block;
        let Some((context, kind)) = owner::context_for(params, self, parent, tx)? else { return Ok(None) };
        let route = self.kernel_route.as_ref().ok_or_else(|| super::pending("missing GC2 publication state"))?;
        let cursor = BudgetCursor::read(self, route, context.terms().reservation)?;
        if cursor.units.iter().zip(&context.policy().stage).any(|(used, stage)| *used > stage.units) {
            return Err(invalid("GC2 accepted service count exceeds original plan"));
        }
        // The economic snapshot verifies the entire predecessor chain.
        // This cursor counts only paid actions for this reservation. The
        // open phase is not replayed by Gc2VssHistory::read_with_events.
        reopened(kind, cursor.units).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pq_accounts::auth_limits::{Scheme, TX_MAX};

    #[test]
    fn source_cursor_only_reopens_closed_phases_and_rechecks_current_broadcast() {
        let units = [1, 2, 3, 9, 3, 1, 1];
        assert_eq!(reopened(0, units).unwrap(), 14);
        assert_eq!(reopened(1, units).unwrap(), 15);
        assert_eq!(reopened(2, units).unwrap(), 17);
        assert_eq!(reopened(3, units).unwrap(), 19);
        assert_eq!(reopened(record::PREPARATION, units).unwrap(), 37);
        assert!(reopened(9, units).is_err());
    }

    #[test]
    fn original_plan_funding_and_quorum_exceed_one_transaction_before_publication() {
        let fits = |n| Scheme::MlDsa87.cost().times(n).unwrap().fits(TX_MAX);
        assert!(fits(reopened(0, [0; 7]).unwrap() + 1 + 1));
        assert!(!fits(MINIMUM_QUALIFICATION_CHECKS));
        for stage in [record::PREPARATION, record::CLOSE, record::CONSENT, record::BATCH, record::CERTIFICATE] {
            assert!(!fits(reopened(stage, [0, 0, 0, 9, 0, 0, 0]).unwrap()));
        }
        assert!(!fits(reopened(3, [u16::MAX; 7]).unwrap()));
    }
}
