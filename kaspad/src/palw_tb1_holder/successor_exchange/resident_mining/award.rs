//! A source request and an Award are separate turns. Only the exact
//! selected coinbase can unlock the latter. Neither turn creates a Ticket.
mod queue;
mod watch;
use super::*;
use kaspa_consensus_core::{
    palw_minimal_reward_v1,
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_state_v2::moe3_award::{self, SourceContract},
};

#[derive(PartialEq, Eq)]
pub(super) struct Request {
    reference: Moe2AwardReference,
    daa: u64,
}

// Validate the actual body, including the extension carried after the
// source marker. A stale queue file is never evidence of a selected source.
fn selected_source(
    native: &dyn ConsensusApi,
    params: &Params,
    tip: Hash64,
) -> io::Result<Option<(Hash64, u64, u64, kaspa_consensus_core::tx::ScriptPublicKey)>> {
    let block = native.palw_qf1_source_body(tip).map_err(io::Error::other)?;
    if block.hash() != tip {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    let tx = block.transactions.first().filter(|tx| tx.is_coinbase()).ok_or_else(|| invalid("missing source coinbase"))?;
    kaspa_consensus_core::palw_tb1::verify_accepted_body(&block, tip)
        .map_err(|e| io::Error::other(format!("invalid selected source body: {e:?}")))?;
    let Some(claim) = palw_minimal_reward_v1::source_claim(&tx.payload)? else { return Ok(None) };
    let data = kaspa_consensus::processes::coinbase::CoinbaseManager::new(
        params.coinbase_payload_script_public_key_max_len,
        params.max_coinbase_payload_len,
        params.deflationary_phase_daa_score,
        params.pre_deflationary_phase_base_subsidy,
        params.target_time_per_block_history(),
    )
    .deserialize_coinbase_payload(&tx.payload)
    .map_err(io::Error::other)?;
    Ok(Some((claim, block.header.daa_score, data.subsidy, data.miner_data.script_public_key)))
}

fn contract(params: &Params, daa: u64) -> SourceContract {
    if params.moe3_market_burn_active(daa) { SourceContract::Expiry } else { SourceContract::Legacy }
}

fn source_matches(
    actual: (Hash64, u64, &kaspa_consensus_core::tx::ScriptPublicKey),
    claim: Hash64,
    nominal: u64,
    expected: &kaspa_consensus_core::tx::ScriptPublicKey,
) -> bool {
    nominal != 0 && actual == (claim, nominal, expected)
}

// A selected source can be consumed only by its immediate child. Always
// give it the first turn, then yield alternate polls on an unchanged tip.
#[derive(Default)]
pub(super) struct Turns {
    watch: watch::Watch,
    checked: Option<Hash64>,
    selected: Option<Hash64>,
    yield_next: bool,
}
impl Turns {
    // Only a verified read consumes the immediate turn. In particular an
    // unavailable body during import must be retried even at the same tip.
    fn probe(&mut self, tip: Hash64, read: impl FnOnce() -> io::Result<bool>) -> bool {
        if self.checked == Some(tip) {
            return false;
        }
        self.checked = None;
        if self.selected != Some(tip) {
            self.selected = None;
        }
        match read() {
            Ok(marked) => {
                self.checked = Some(tip);
                marked
            }
            Err(e) => {
                kaspa_core::debug!("[palw-tb1-holder] retry immediate reward source at {tip}: {e}");
                false
            }
        }
    }

    fn due(&mut self, tip: Hash64, marked: bool) -> bool {
        let first = marked && self.selected != Some(tip);
        self.selected = marked.then_some(tip);
        self.yield_next = first || !self.yield_next;
        self.yield_next
    }
}

impl Worker {
    // The native coinbase already identifies the only claim whose group
    // can use this parent. Let it run once independently of the regular
    // rotating fee lane, even during ROLE and Job backlogs.
    pub(in crate::palw_tb1_holder::successor_exchange) fn immediate_source(
        &mut self,
        native: &dyn ConsensusApi,
        params: &Params,
        tip: Hash64,
    ) -> bool {
        self.allows(5) && self.award_cursor.probe(tip, || {
            let (status, _) = native.pruning_import_status().map_err(io::Error::other)?;
            let generation = native.palw_producer_read_generation_v1();
            original_turn::current_view(native, tip, status.epoch, generation)?;
            let source = selected_source(native, params, tip)?;
            original_turn::current_view(native, tip, status.epoch, generation)?;
            Ok(source.is_some())
        })
    }

    // The discovery cursor is never an authorization. A body may remain
    // required after filing closes. Do not use the shorter live-Final scan.
    fn next_request(&self, native: &dyn ConsensusApi, tip: Hash64, epoch: u64) -> io::Result<Option<Hash64>> {
        let after = Lane::Award.resume(&self.root, self.id, native, tip)?;
        let mut result = None;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if result.is_some() || state.last_point().is_none_or(|p| p.block != tip) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            let (page, continuation) = state.qf1_award_original_page(after)?;
            let mut next = continuation;
            let mut candidate = None;
            for (claim, _) in page {
                if state.moe3_award_receipt(claim).is_some() || state.qf1_expired_award(claim).is_some() {
                    continue;
                }
                let Some(offer) = state.minimal_review_original_offer(claim)? else { continue };
                // Inventory must retain the body throughout a timely
                // dispute. A retained body cannot consume this turn while
                // the selected Court, split or a later hold blocks funding.
                if offer.offer.review.is_none()
                    || state.fast_final_court_terminal(claim)?.is_none()
                    || state.qf1_terminal_blocks_award(claim)
                    || (self.successors.is_none() && !self.settings.leases.contains(&offer.offer.lease))
                {
                    continue;
                }
                candidate = Some(claim);
                next = Some(claim);
                break;
            }
            result = Some((candidate, next));
            Ok(())
        })?;
        let (claim, next) = result.ok_or(io::ErrorKind::WouldBlock)?;
        handover_votes::current(native, tip, epoch)?;
        Lane::Award.save(&self.root, self.id, tip, next)?;
        Ok(claim)
    }

    pub(super) fn next_award(
        &mut self,
        native: &dyn ConsensusApi,
        params: &Params,
        tip: Hash64,
        epoch: u64,
    ) -> io::Result<Option<Plan>> {
        let (_, daa) = native.palw_tb1_candidate_clock(tip)?;
        if !moe3_award::public_source_active(params, daa) {
            return Ok(None);
        }
        let source = match selected_source(native, params, tip) {
            Ok(source) => source,
            Err(error) => {
                // Failed reads must not be interpreted as an empty source.
                // Unrelated duties can still run under their own guards.
                handover_votes::current(native, tip, epoch)?;
                kaspa_core::debug!("[palw-tb1-holder] unable to inspect Award parent {tip}: {error}");
                return Ok(None);
            }
        };
        if !self.award_cursor.due(tip, source.is_some()) {
            return Ok(None);
        }
        let claim = match source {
            Some((claim, ..)) => claim,
            None => {
                if !crate::palw_producer::resident_queue_ready(params.genesis.hash, tip, daa) {
                    return Ok(None);
                }
                let Some(claim) = self.next_request(native, tip, epoch)? else { return Ok(None) };
                claim
            }
        };
        let plan = match self.preview(native, params, tip, epoch, 5, claim) {
            Ok(Some(plan)) => plan,
            Ok(None) => return Ok(None),
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::NotFound) => {
                handover_votes::current(native, tip, epoch)?;
                kaspa_core::debug!("[palw-tb1-holder] award {claim} waits at {tip}: {e}");
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        if let Some(group) = self.saved_members(&plan)?
            && !action_journal::group_ready(&self.root, group, kaspa_core::time::unix_now())?
        {
            return Ok(None);
        }
        Ok(Some(plan))
    }

    pub(super) fn award_plan(
        &self,
        native: &dyn ConsensusApi,
        params: &Params,
        tip: Hash64,
        epoch: u64,
        claim: Hash64,
    ) -> io::Result<Option<Plan>> {
        let (_, daa) = native.palw_tb1_candidate_clock(tip)?;
        let Some(work) = native.palw_minimal_award_payloads_v1(tip, claim).map_err(final_source_error)? else { return Ok(None) };
        let job = work.reference;
        if job.claim != claim || daa >= work.deadline_exclusive || !self.permits_lease(native, tip, epoch, work.lease)? {
            return Ok(None);
        }
        let Some(quote) = native.palw_minimal_reward_source_quote_v1(tip, job)? else { return Ok(None) };
        quote.validate()?;
        if quote.claim != claim || quote.issued_sompi == 0 {
            return Ok(None);
        }
        let request = match selected_source(native, params, tip)? {
            Some((actual, at, subsidy, script)) => {
                let expected = contract(params, at).script(params.genesis.hash, job);
                if !source_matches((actual, subsidy, &script), claim, quote.nominal_sompi, &expected) {
                    return Ok(None);
                }
                None
            }
            None => {
                if !moe3_award::public_source_active(params, daa)
                    || !crate::palw_producer::resident_queue_ready(params.genesis.hash, tip, daa)
                {
                    return Ok(None);
                }
                native.palw_moe3_check_funding_source(tip, daa, job, contract(params, daa))?;
                Some(Request { reference: job, daa })
            }
        };
        let Some(mut plan) = self.plan(
            5,
            claim,
            work.lease,
            tip,
            work.deadline_exclusive,
            work.payloads.into(),
            serde_json::json!({"kind":"award","claim":claim}),
        )?
        else {
            return Ok(None);
        };
        plan.request = request;
        Ok(Some(plan))
    }

    // Funding has priced the whole three-carrier group and checked its
    // remaining monetary and storage limits. No spend is reserved for a draw.
    pub(in crate::palw_tb1_holder::successor_exchange) fn needs_source(
        &self,
        native: &dyn ConsensusApi,
        params: &Params,
        plan: &Plan,
        current: impl Fn() -> io::Result<()>,
    ) -> io::Result<bool> {
        let Some(request) = &plan.request else { return Ok(false) };
        let genesis = params.genesis.hash;
        let limits = self.settings.award_limits().ok_or_else(|| invalid("missing award grant"))?;
        let path = std::env::var_os("MISAKA_MOE3_SOURCE_REQUEST")
            .filter(|v| !v.is_empty())
            .ok_or_else(|| invalid("missing producer request queue"))?;
        let extra = moe3_award::source_template_request_at(genesis, request.reference, params.moe3_market_burn_active(request.daa));
        let packet = serde_json::json!({"parent":plan.parent,"extraData":std::str::from_utf8(&extra).map_err(io::Error::other)?});
        let published = queue::publish(
            Path::new(&path),
            &self.root,
            genesis,
            request.reference.reservation,
            plan.parent,
            limits,
            &packet,
            || {
                current()?;
                if !crate::palw_producer::resident_queue_ready(genesis, plan.parent, request.daa)
                    || native.palw_tb1_candidate_clock(plan.parent)?.1 != request.daa
                {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                Ok(())
            },
        )?;
        kaspa_core::debug!("[palw-tb1-holder] source request claim={} parent={} published={published}", plan.subject, plan.parent);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn immediate_source_retries_a_missing_body_and_reopens_a_restored_parent() {
        let h = Hash64::from_u64_word;
        let mut turn = Turns::default();
        assert!(!turn.probe(h(1), || Err(io::ErrorKind::WouldBlock.into())));
        assert!(turn.probe(h(1), || Ok(true)));
        assert!(turn.due(h(1), true));
        assert!(!turn.probe(h(1), || panic!("already checked")));
        assert!(!turn.probe(h(2), || Err(io::ErrorKind::InvalidData.into())));
        assert!(turn.probe(h(1), || Ok(true)));
        assert!(turn.due(h(1), true));
        assert!(!turn.probe(h(2), || Ok(false)));
        assert!(!turn.probe(h(2), || panic!("verified absence")));
    }

    #[test]
    fn immediate_child_preempts_request_rotation_but_retries_share_the_mailbox() {
        let h = Hash64::from_u64_word;
        let mut turn = Turns::default();
        assert!(turn.due(h(1), false));
        assert!(turn.due(h(2), true));
        assert!(!turn.due(h(2), true));
        assert!(turn.due(h(2), true));
        assert!(turn.due(h(3), true));
        assert!(!turn.due(h(4), false));
        assert!(turn.due(h(5), false));
    }

    #[test]
    fn source_requires_same_claim_amount_and_actual_destination() {
        let h = Hash64::from_u64_word;
        let script = |i| kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&h(i).as_bytes());
        let (a, b) = (script(1), script(2));
        assert!(source_matches((h(1), 42, &a), h(1), 42, &a));
        for row in [(h(2), 42, &a), (h(1), 41, &a), (h(1), 42, &b), (h(1), 0, &a)] {
            assert!(!source_matches(row, h(1), 42, &a));
        }
        assert!(!source_matches((h(1), 0, &a), h(1), 0, &a));
    }

    #[test]
    fn signed_final_authority_cannot_create_a_source_allowance() {
        let h = Hash64::from_u64_word;
        let mut cfg: Settings = serde_json::from_value(serde_json::json!({
            "version":2,"genesis":h(1),"profile":h(2),"packetName":"mining.json","leases":[h(3)],
            "maximumGroups":8,"maximumRetainedBytes":1000000,"maximumGroupFeeSompi":1000,
            "purposes":["final"],"maximumTrackedClaims":0
        }))
        .unwrap();
        cfg.validate().unwrap();
        assert_eq!(cfg.award_limits(), None);
        let id = digest(&borsh::to_vec(&cfg).unwrap());
        cfg.purposes.push(Purpose::Award { max_requests: 2, session_max_requests: 3 });
        cfg.validate().unwrap();
        assert_eq!(cfg.award_limits(), Some((2, 3)));
        assert_ne!(id, digest(&borsh::to_vec(&cfg).unwrap()));
        cfg.purposes.push(Purpose::Award { max_requests: 1, session_max_requests: 3 });
        assert!(cfg.validate().is_err());
        cfg.purposes.remove(1);
        cfg.purposes[1] = Purpose::Award { max_requests: 0, session_max_requests: 3 };
        assert!(cfg.validate().is_err());
    }
}
