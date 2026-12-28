//! Reopen a selected winning Final under its own contract. Never rerun the
//! miner, regenerate an attempt, or infer an award from an approved Final.
use super::*;
use crate::{
    config::params::Params,
    palw_model_market_v1::moe2::award_reference::{Moe2AwardReference, Moe2AwardSource},
    palw_native_resource_v1::NativeDecodeErrorV1,
    palw_state_v2::moe3_award,
    palw_tb1::qf1_work_carrier,
};

pub struct AwardWorkV1 {
    pub lease: Hash64,
    pub reference: Moe2AwardReference,
    pub deadline_exclusive: u64,
    pub payloads: [Vec<u8>; 3],
}

fn original_end(owner: Hash64, exec: u64, window: Option<(Hash64, u64)>) -> io::Result<u64> {
    match window {
        Some((id, _)) if id != owner => Err(invalid("award deadline belongs to another reservation")),
        Some((_, end)) => Ok(exec.min(end)),
        None => Ok(exec),
    }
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
        if !state.qf1_award_source_pending(claim)? || !state.fast_final_confirmation_allowed(claim)? {
            return Ok(None);
        }
        // Require the actual selected Final (including its replay owners)
        // before loading any pruned body or considering a source.
        let Some(finality) = state.minimal_native_final_receipt(claim)? else { return Ok(None) };
        let Some((origin, exec)) = original_locator(state, claim)? else { return Ok(None) };
        let source = state.gc2_original_source(claim)?.ok_or_else(|| invalid("missing selected award source"))?;
        let reference = Moe2AwardReference {
            claim,
            close: exec,
            slot: source.work.exec_slot,
            reservation: source.reservation,
            attempt: crate::palw_gc2::container_attempt_label(source.subject.attempt),
        };
        if finality.claim() != claim || finality.work() != source.subject.work_key {
            return Err(invalid("minimal award lost the selected Final"));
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
        let deadline_exclusive = original_end(reference.reservation, deadline_exclusive, state.qf1_deferred_award_window(claim))?;
        if daa >= deadline_exclusive {
            return Ok(None);
        }
        let (original, close) = load(origin, exec)?;
        if original.hash() != origin || close.hash() != exec {
            return Err(invalid("award history locator changed"));
        }
        let (job, carrier) =
            Moe2AwardSource::from_transactions_with_carrier(original.transactions.iter()).map_err(|e| invalid(e.reason()))?;
        if job.reference != reference || job.registration_context().is_none() {
            return Err(invalid("minimal award lost its exact Original registration"));
        }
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
        .map_err(|e| match e {
            NativeDecodeErrorV1::Resource(e) => io::Error::new(io::ErrorKind::WouldBlock, e.to_string()),
            NativeDecodeErrorV1::Decode(e) => io::Error::new(io::ErrorKind::InvalidData, format!("selected award disclosure: {e:?}")),
        })?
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
    fn award_cannot_outlive_either_original_deadline_or_borrow_a_sibling_window() {
        let h = Hash64::from_u64_word;
        assert_eq!(original_end(h(1), 12, None).unwrap(), 12);
        assert_eq!(original_end(h(1), 12, Some((h(1), 9))).unwrap(), 9);
        assert_eq!(original_end(h(1), 12, Some((h(1), 13))).unwrap(), 12);
        assert!(original_end(h(1), 12, Some((h(2), 9))).is_err());
    }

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
