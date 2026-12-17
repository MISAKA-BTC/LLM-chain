//! A dedicated locked fee is exempt only for the exact sealed Original.
//! Preview owns no ledger debit; actual acceptance receives a distinct proof.
use super::*;
use kaspa_consensus_core::palw_state_v2::{PalwBlockContextV2, PalwChainStateV2, fast_jobs::funding as paid};

pub(super) enum Admission {
    Preview(paid::VerifiedFastJobOriginalTransfer),
    Actual(paid::FastJobOriginalDebit),
}
impl Admission {
    pub(super) fn transfer(&self) -> &paid::VerifiedFastJobOriginalTransfer {
        match self {
            Self::Preview(proof) => proof,
            Self::Actual(proof) => proof.transfer(),
        }
    }
}
impl VirtualStateProcessor {
    pub(super) fn fast_job_admission(
        &self,
        state: &PalwChainStateV2,
        parent: BlockHash,
        accepting: Option<PalwBlockContextV2>,
        source: BlockHash,
        transactions: &[Transaction],
        view: &impl UtxoView,
        declared: &std::collections::HashSet<TransactionOutpoint>,
    ) -> Result<Option<Admission>, NativeCoverageV1> {
        let unavailable = |why: &str| NativeCoverageV1::unsupported::<Self>("FastFinal600 Original fee acceptance", why);
        let Some(id) = state.fast_job_pending_original_transaction(source).map_err(|why| unavailable(&why.to_string()))? else {
            return Ok(None);
        };
        let Some((index, tx)) = transactions.iter().enumerate().skip(1).find(|(_, tx)| tx.id() == id) else { return Ok(None) };
        if tx.inputs.len() != 1 || tx.inputs.iter().any(|input| declared.contains(&input.previous_outpoint)) {
            return Ok(None);
        }
        let point = tx.inputs[0].previous_outpoint;
        let Some(entry) = view.get(&point) else { return Ok(None) };
        let index = u32::try_from(index).map_err(|_| unavailable("Original source index overflows"))?;
        let carrier = PopulatedTransaction::new(tx, vec![entry]);
        let params = &self.native_redemption_params_v33;
        let result = self.with_carrier_history(state, |native| -> std::io::Result<Option<Admission>> {
            if let Some(accepted) = accepting {
                paid::verify_original_debit(params, native, state, parent, &accepted, source, index, &carrier)
                    .map(|proof| proof.map(Admission::Actual))
            } else {
                paid::verify_pending_original_transfer(params, native, state, parent, source, index, &carrier)
                    .map(|proof| proof.map(Admission::Preview))
            }
        });
        match result {
            Ok(proof) => Ok(proof),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => Err(unavailable(&error.to_string())),
            Err(_) => Ok(None),
        }
    }
}
