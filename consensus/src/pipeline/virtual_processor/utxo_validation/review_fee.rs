//! Dedicated service payments remain ordinary script-validated transactions.
//! This supplies only an exact native locked-input permission. Every successful
//! ordinary acceptance, never a preview or mempool sighting, creates a debit.
use super::*;
use kaspa_consensus_core::palw_state_v2::{PalwBlockContextV2, PalwChainStateV2, minimal_review_fee as paid};

pub(super) enum Admission {
    Preview(paid::VerifiedReviewFeeTransferV1),
    Actual(paid::MinimalReviewFeeDebitV1),
}
impl Admission {
    pub(super) fn transfer(&self) -> &paid::VerifiedReviewFeeTransferV1 {
        match self {
            Self::Preview(p) => p,
            Self::Actual(p) => p.transfer(),
        }
    }
}
impl VirtualStateProcessor {
    pub(super) fn review_fee_admissions(
        &self,
        state: &PalwChainStateV2,
        parent: BlockHash,
        accepting: Option<PalwBlockContextV2>,
        source: BlockHash,
        transactions: &[Transaction],
        view: &impl UtxoView,
        declared: &std::collections::HashSet<TransactionOutpoint>,
    ) -> Result<Vec<Admission>, NativeCoverageV1> {
        let unavailable = |why: &str| NativeCoverageV1::unsupported::<Self>("minimal review ordinary service payment", why);
        let mut result = Vec::new();
        for (index, tx) in transactions.iter().enumerate().skip(1) {
            if !tx.payload.starts_with(kaspa_consensus_core::palw_minimal_review_v1::fees::TAG) {
                continue;
            }
            if tx.inputs.len() != 1 || tx.inputs.iter().any(|i| declared.contains(&i.previous_outpoint)) {
                continue;
            }
            let Some(entry) = view.get(&tx.inputs[0].previous_outpoint) else { continue };
            let index = u32::try_from(index).map_err(|_| unavailable("review fee source index overflows"))?;
            let carrier = PopulatedTransaction::new(tx, vec![entry]);
            let proof = self.with_carrier_history(state, |native| -> std::io::Result<Option<Admission>> {
                if let Some(accepted) = accepting {
                    paid::verify_debit(&self.native_redemption_params_v33, native, state, parent, accepted, source, index, &carrier)
                        .map(|p| p.map(Admission::Actual))
                } else {
                    paid::verify_transfer(&self.native_redemption_params_v33, native, state, source, index, &carrier)
                        .map(|p| p.map(Admission::Preview))
                }
            });
            match proof {
                Ok(Some(p)) => result.push(p),
                Ok(None) => (),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Err(unavailable(&e.to_string())),
                Err(_) => (),
            }
        }
        Ok(result)
    }
}
