//! Resolve the unique unpaid GC2 source before ordinary mergeset validation.
//! Virtual calculation can classify a booked transaction but owns no debit.
use super::*;
use kaspa_consensus_core::palw_state_v2::{PalwBlockContextV2, PalwChainStateV2, gc2_dealer_publication as paid};

pub(super) enum Admission {
    Preview(paid::VerifiedGc2StageTransfer),
    Actual(paid::Gc2StageDebit),
}
impl Admission {
    pub(super) fn transfer(&self) -> &paid::VerifiedGc2StageTransfer {
        match self {
            Self::Preview(proof) => proof,
            Self::Actual(proof) => proof.transfer(),
        }
    }
}

impl VirtualStateProcessor {
    pub(super) fn gc2_stage_admission(
        &self,
        state: &PalwChainStateV2,
        parent: BlockHash,
        accepting: Option<PalwBlockContextV2>,
        source: BlockHash,
        transactions: &[Transaction],
        view: &impl UtxoView,
        declared: &std::collections::HashSet<TransactionOutpoint>,
    ) -> Result<Option<Admission>, NativeCoverageV1> {
        let unavailable = |why: &str| NativeCoverageV1::unsupported::<Self>("GC2 original stage UTXO acceptance", why);
        let Some(id) = state.gc2_pending_stage_transaction(source).map_err(|why| unavailable(&why.to_string()))? else {
            return Ok(None);
        };
        let Some((index, tx)) = transactions.iter().enumerate().skip(1).find(|(_, tx)| tx.id() == id) else { return Ok(None) };
        if tx.inputs.iter().any(|input| declared.contains(&input.previous_outpoint)) {
            return Ok(None);
        }
        let bytes = tx
            .inputs
            .len()
            .checked_mul(std::mem::size_of::<UtxoEntry>() + 256)
            .and_then(|n| u64::try_from(n).ok())
            .ok_or_else(|| unavailable("GC2 source input count overflows"))?;
        let _owner = kaspa_consensus_core::palw_native_resource_v1::reserve_native_pending_requests_v1(bytes)?;
        let Some(entries) = tx.inputs.iter().map(|input| view.get(&input.previous_outpoint)).collect::<Option<Vec<_>>>() else {
            return Ok(None);
        };
        let index = u32::try_from(index).map_err(|_| unavailable("GC2 original transaction index overflows"))?;
        let carrier = PopulatedTransaction::new(tx, entries);
        let params = &self.native_redemption_params_v33;
        let result = self.with_carrier_history(state, |native| -> std::io::Result<Option<Admission>> {
            if let Some(point) = accepting {
                let Some(event) = paid::authenticate_gc2_stage_acceptance(params, native, state, parent, &point, source, index, id)?
                else {
                    return Ok(None);
                };
                paid::verify_stage_debit(params, state, &event, &carrier).map(|v| Some(Admission::Actual(v)))
            } else {
                let Some(event) = paid::authenticate_gc2_stage_source(params, native, state, parent, source, index, id)? else {
                    return Ok(None);
                };
                paid::verify_pending_stage_transfer(params, state, &event, &carrier).map(|v| Some(Admission::Preview(v)))
            }
        });
        match result {
            Ok(proof) => Ok(proof),
            Err(why) if why.kind() == std::io::ErrorKind::WouldBlock => Err(unavailable(&why.to_string())),
            Err(_) => Ok(None),
        }
    }
}
