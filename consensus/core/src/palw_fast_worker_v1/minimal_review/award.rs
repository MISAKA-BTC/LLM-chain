//! Reopen a selected winning Final under its own contract. Never rerun the
//! miner, regenerate an attempt, or infer an award from an approved Final.
use super::*;
use crate::{
    config::params::Params,
    palw_model_market_v1::moe2::award_reference::{Moe2AwardReference, Moe2AwardSource},
    palw_state_v2::moe3_award,
    palw_tb1::qf1_work_carrier,
};

pub struct AwardWorkV1 {
    pub lease: Hash64,
    pub reference: Moe2AwardReference,
    pub deadline_exclusive: u64,
    pub payloads: [Vec<u8>; 3],
}

impl AwardWorkV1 {
    pub fn read(
        params: &Params,
        state: &PalwChainStateV2,
        claim: Hash64,
        daa: u64,
        load: impl FnOnce(Hash64, Hash64) -> io::Result<(Block, Block)>,
    ) -> io::Result<Option<Self>> {
        let Some(offer) = state.minimal_review_original_offer(claim)? else { return Ok(None) };
        if state.moe3_award_receipt(claim).is_some()
            || state.qf1_expired_award(claim).is_some()
            || state.verified_minimal_approval(claim)?.is_none()
        {
            return Ok(None);
        }
        let Some((origin, exec)) = original_locator(state, claim)? else { return Ok(None) };
        let source = state.gc2_original_source(claim)?.ok_or_else(|| invalid("missing selected award source"))?;
        if state.gc2_final_attempt_owner(source.subject.attempt)?.is_none() {
            return Ok(None);
        }
        let (original, close) = load(origin, exec)?;
        if original.hash() != origin || close.hash() != exec {
            return Err(invalid("award history locator changed"));
        }
        let (job, carrier) =
            Moe2AwardSource::from_transactions_with_carrier(original.transactions.iter()).map_err(|e| invalid(e.reason()))?;
        let reference = job.reference;
        if reference.claim != claim || reference.close != exec || job.registration_context().is_none() {
            return Err(invalid("minimal award lost its exact Original registration"));
        }
        match state.moe3_funding_status(reference, daa, params.palw_current_protocol_cut()) {
            Ok(block) if block == origin => (),
            Ok(_) => return Err(invalid("award belongs to another Original")),
            Err(e) => {
                let error = e.into_io();
                return if error.kind() == io::ErrorKind::InvalidData { Err(error) } else { Ok(None) };
            }
        }
        let deadline_exclusive = reference
            .parent_reservation(state, daa)
            .map_err(invalid)?
            .origin
            .moe2_exec_expiry()
            .ok_or_else(|| invalid("missing original EXEC expiry"))?;
        let history = HistoryWork::for_minimal_original_v2(state, claim, &original, &close)
            .map_err(history_error)?
            .ok_or_else(|| invalid("missing award history"))?;
        let tokens = history.selected_gc2_replay_tokens(source.subject.attempt, source.subject.work_key)?;
        let ids = tokens.get(crate::palw_gc2::runtime::SEED_TOKENS as usize..).ok_or_else(|| invalid("missing award input"))?;
        let mut disclosure = qf1_work_carrier::TAG.to_vec();
        for id in ids {
            disclosure.extend_from_slice(&id.to_le_bytes());
        }
        let work = qf1_work_carrier::resolve_moe3_award_work(
            &source.work.network_id.as_bytes(),
            state,
            job,
            &close,
            &original,
            &disclosure[qf1_work_carrier::TAG.len()..],
        )
        .map_err(|e| io::Error::other(format!("selected award disclosure: {e:?}")))?
        .key();
        if work != source.subject.work_key || state.moe3_work_consumed(work) {
            return Err(invalid("award changes or repeats the selected Final work"));
        }
        Ok(Some(Self {
            lease: offer.offer.lease,
            reference,
            deadline_exclusive,
            payloads: [moe3_award::TAG.to_vec(), carrier.payload.clone(), disclosure],
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_selected_job_cannot_trigger_history_or_source_requests() {
        let state = PalwChainStateV2::genesis();
        let params = crate::config::params::palw_t12_shipped_params();
        assert!(
            AwardWorkV1::read(&params, &state, Hash64::from_u64_word(1), 12, |_, _| panic!("unexpected history read"))
                .unwrap()
                .is_none()
        );
    }
}
