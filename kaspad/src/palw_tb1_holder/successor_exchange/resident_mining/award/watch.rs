//! Bounded reinspection of the original signed inventory. Neither a log
//! entry nor a positive pre-issuance quote is a payment or a spending right.
use super::*;
use kaspa_consensus_core::palw_state_v2::PalwChainStateV2;
use serde_json::{Value, json};

#[derive(Default)]
pub(super) struct Watch {
    after: usize,
    last: BTreeMap<Hash64, Hash64>,
}

impl Watch {
    fn next(&mut self, groups: &[Saved]) -> Option<usize> {
        for _ in 0..groups.len().min(64) {
            let at = self.after % groups.len();
            self.after = at + 1;
            if matches!(groups[at].kind, 1 | 3 | 5) {
                return Some(at);
            }
        }
        None
    }

    // Reorg A -> B -> A must emit the restored state even at equal DAA.
    fn changed(&mut self, claim: Hash64, facts: &Value) -> io::Result<bool> {
        let key = digest(&serde_json::to_vec(facts)?);
        Ok(self.last.insert(claim, key) != Some(key))
    }
}

fn inspect(state: &PalwChainStateV2, params: &Params, job: Moe2AwardReference, lease: Hash64, daa: u64) -> io::Result<(Value, bool)> {
    let claim = job.claim;
    let Some(offer) = state.minimal_review_original_offer(claim)? else {
        return Ok((json!({"phase":"originalAbsent"}), false));
    };
    if offer.offer.lease != lease || offer.offer.review.is_none() {
        return Err(invalid("selected reward changed the signed Job lease"));
    }
    let profile = state.gc2_protocol_manifest()?.ok_or_else(|| invalid("selected reward lost GC2 profile"))?;
    let finality = state.minimal_native_final_receipt(claim)?;
    let terminal = state.fast_final_court_terminal(claim)?;
    let mut row = json!({
        "version":offer.offer.version,"offer":offer.id(),"model":offer.offer.job.class_id,
        "profile":offer.offer.profile,"lastExecDaa":offer.offer.job.quote.deadline,
        "requiredWorkLe":Hash64::from_bytes(profile.confirmation_work_le),"requiredDepth":profile.confirmation_depth,
        "finalBlock":finality.as_ref().map(|f|f.block()), "work":finality.as_ref().map(|f|f.work()),
        "court":terminal,"feeFinalized":state.minimal_review_fee_finalization(offer.id())?.is_some()
    });
    if let Some((owner, end, amount)) = state.qf1_expired_award(claim) {
        if owner != job.reservation || state.moe3_award_receipt(claim).is_some() {
            return Err(invalid("ambiguous award expiry"));
        }
        row["phase"] = json!("expired");
        row["expiryDaa"] = json!(end);
        row["returnedSompi"] = json!(amount.to_string());
        return Ok((row, false));
    }
    if let Some(award) = state.moe3_award_receipt(claim) {
        let issued = state.moe3_minimal_review_award(claim)?.ok_or_else(|| invalid("missing original issuance record"))?;
        if award.reservation != job.reservation
            || finality.as_ref().is_none_or(|f| f.work() != award.work)
            || !state.moe3_award_owns_consumption(job, award.work)?
        {
            return Err(invalid("selected Award lost its single Work or Ticket owner"));
        }
        row["phase"] = json!("issued");
        row["award"] = json!(award.block);
        row["source"] = json!(award.source);
        row["quote"] = json!(issued.quote);
        row["economics"] =
            state.moe3_gc2_award_observation(claim).map_err(invalid)?.ok_or_else(|| invalid("missing selected custody"))?;
        return Ok((row, false));
    }
    if finality.is_none() {
        row["phase"] = json!("awaitingFinal");
        return Ok((row, false));
    }
    match state.moe3_funding_status(job, daa, params.palw_current_protocol_cut()) {
        Ok(_) => Ok((row, true)),
        Err(reason) => {
            row["phase"] = json!("held");
            row["reason"] = json!(reason.to_string());
            Ok((row, false))
        }
    }
}

impl Worker {
    pub(in crate::palw_tb1_holder::successor_exchange::resident_mining) fn watch_reward(
        &mut self,
        native: &dyn ConsensusApi,
        params: &Params,
        tip: Hash64,
        epoch: u64,
    ) -> io::Result<()> {
        let Some(at) = self.award_cursor.watch.next(&self.groups) else { return Ok(()) };
        let row = &self.groups[at];
        let job = Moe2AwardReference::from_transactions(row.transactions.iter()).map_err(|e| invalid(e.reason()))?;
        let generation = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
        let (_, daa) = native.palw_tb1_candidate_clock(tip)?;
        let mut result = None;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if result.is_some() || state.last_point().is_none_or(|p| p.block != tip) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            result = Some((state.state_root(), inspect(state, params, job, row.lease, daa)?));
            Ok(())
        })?;
        let (root, (mut facts, quote)) = result.ok_or(io::ErrorKind::WouldBlock)?;
        if quote {
            // Continue the native paged search even if the producer has
            // no turn or its queue is full. Never manufacture a new Job.
            facts["phase"] = match native.palw_minimal_reward_source_quote_v1(tip, job) {
                Ok(Some(q)) => {
                    q.validate()?;
                    if q.claim != job.claim {
                        return Err(invalid("changed confirmation owner"));
                    }
                    if q.issued_sompi == 0 {
                        json!("zeroIssuance")
                    } else if crate::palw_producer::resident_queue_ready(params.genesis.hash, tip, daa) {
                        json!("sourceReady")
                    } else {
                        json!("awaitingProducerOrSource")
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => json!("awaitingConfirmationOrHistory"),
                Err(e) => return Err(e),
                Ok(None) => return Err(invalid("selected reward contract unavailable")),
            };
        }
        original_turn::current_view(native, tip, epoch, Some(generation))?;
        if self.award_cursor.watch.changed(job.claim, &facts)? {
            kaspa_core::info!(
                "[palw-tb1-holder] reward claim={} reservation={} close={} slot={} parent={} root={} epoch={} generation={} daa={} facts={}",
                job.claim,
                job.reservation,
                job.close,
                job.slot,
                tip,
                root,
                epoch,
                generation,
                daa,
                facts
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reward_watch_reopens_at_restored_or_disconnected_award_without_producing_a_spend() {
        let h = Hash64::from_u64_word;
        let mut watch = Watch::default();
        let issued = json!({"phase":"issued","award":h(3)});
        assert!(watch.changed(h(1), &issued).unwrap());
        assert!(!watch.changed(h(1), &issued).unwrap());
        assert!(watch.changed(h(1), &json!({"phase":"held"})).unwrap());
        assert!(watch.changed(h(1), &issued).unwrap());
        assert!(Watch::default().changed(h(1), &issued).unwrap());
        assert_eq!(watch.next(&[]), None);
        let mut groups = vec![Saved { group: h(1), kind: 0, subject: h(2), lease: h(3), payloads: vec![], transactions: vec![] }; 66];
        groups[64].kind = 1;
        groups[65].kind = 5;
        assert_eq!(watch.next(&groups), None);
        assert_eq!(watch.next(&groups), Some(64));
        assert_eq!(watch.next(&groups), Some(65));
    }
}
