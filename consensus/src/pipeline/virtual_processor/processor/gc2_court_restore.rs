//! Reopen the selected native Court sources while the exact
//! checkpoint is still owned by the startup/import caller. An archival DB or
//! local TRACE cache must not mask missing or inconsistent native obligations.
use super::bmr1_restore::material::TipInputs;
use super::super::{VirtualStateProcessor, gc2_history_checked_v1::check_history_header_v1};
use crate::{consensus::reader_store_io_error, model::stores::headers::HeaderStoreReader};
use kaspa_consensus_core::{
    Hash64,
    palw_model_market_v1::moe2::award_reference::Moe2AwardSource,
    palw_native_resource_v1::{NativeChainStateV1, NativeDecodeErrorV1},
    palw_tb1::{
        exec_registration::PostFinalTerms,
        qf1_terminal_carrier::HistoryWork,
        winner_clock::{Deadlines, Policy},
    },
};
use std::{io, sync::atomic::Ordering};

#[path = "gc2_court_restore_probe.rs"]
mod probe;
pub(super) use probe::report;

#[path = "gc2_court_restore_payments.rs"]
mod payments;
#[path = "gc2_court_restore_selected.rs"]
mod selected;

fn invalid(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

// A positive count is insufficient when two unresolved Claims own the
// same EXEC. A later release must not be able to erase another live owner's
// copy. A terminal Claim may still be awaiting its scheduled collection, so
// the live set is a lower bound, never permission to decrement the count.
#[derive(Default)]
struct LiveOwners(std::collections::BTreeMap<Hash64, OwnerCount>);
struct OwnerCount {
    declared: u64,
    live: u64,
    _lease: Option<kaspa_consensus_core::palw_native_resource_v1::NativeDemandLeaseV1>,
}
impl LiveOwners {
    fn record(&mut self, source: Hash64, declared: u64) -> io::Result<()> {
        use kaspa_consensus_core::palw_native_resource_v1::{btree_node_envelope_bytes_v1,reserve_native_pending_requests_v1};
        use std::collections::btree_map::Entry;
        let owner = match self.0.entry(source) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let lease = reserve_native_pending_requests_v1(btree_node_envelope_bytes_v1::<Hash64,OwnerCount>() as u64)
                    .map_err(|e|io::Error::new(io::ErrorKind::WouldBlock,e))?;
                let owner = entry.insert(OwnerCount { declared,live:0,_lease:lease });
                if let Some(lease)=&owner._lease { lease.materialized_v1(); }
                owner
            }
        };
        if owner.declared!=declared || owner.live>=declared {
            return Err(invalid("retained Court source has fewer owners than live obligations"));
        }
        owner.live+=1;
        Ok(())
    }
}

fn check_clock(
    stored: Deadlines, policy: Policy, accepted: u64, signed_end: u64, funded_until: u64,
    post_final: Option<(PostFinalTerms, u64)>,
) -> io::Result<()> {
    let mut expected = policy.deadlines(accepted, signed_end, funded_until)
        .ok_or_else(|| invalid("retained GC2 Court deadlines exceed the signed funding"))?;
    // The legacy PostFinal fold updates only this deadline. A Minimal
    // public window has its own opening and never rewrites the native clock.
    if let Some((terms, final_daa)) = post_final {
        expected.notice_until = terms.notice_until(final_daa)
            .filter(|end| final_daa >= accepted && *end <= expected.notice_until)
            .ok_or_else(|| invalid("retained GC2 Final notice exceeds the funded reservation"))?;
    }
    if expected != stored {
        return Err(invalid("retained GC2 Court clock differs from its signed Original and funding"));
    }
    Ok(())
}

fn check_event(
    accepted: u64, tip: u64, event: u64, blue: Option<u64>, header_daa: u64, header_blue: u64,
) -> io::Result<()> {
    if !(accepted..=tip).contains(&event) || event != header_daa || blue.is_some_and(|score| score != header_blue) {
        return Err(invalid("retained GC2 Court event differs from its historical block"));
    }
    Ok(())
}

// Only an absent, legitimately released source can use the block store.
// Corrupt native rows and temporary read failures must remain visible.
fn payment_body<T>(
    retained: io::Result<Option<T>>, released: bool, archived: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    match retained? {
        Some(body) => Ok(body),
        None if released => archived(),
        None => Err(io::Error::new(io::ErrorKind::WouldBlock, "Court payment source still under custody")),
    }
}

impl VirtualStateProcessor {
    /// Operator-only view of one selected Claim at the *parent* committed
    /// by the selected header, exactly like the state-carriage RPC. Reuse
    /// cold replay's carrier checks and coinbase walk, never the probe or a
    /// caller-supplied delta. Any gap invalidates the entire observation.
    pub(crate) fn gc2_court_service_ledger_v3(
        &self, tip: Hash64, parent: Hash64, claim: Hash64,
    ) -> io::Result<kaspa_consensus_core::api::CourtServiceLedgerV3> {
        self.read_court_history_v3(tip, parent, claim, |audit, state, root, daa| {
            audit.finish_ledger(state, claim, tip, root, daa)
        })
    }

    pub(crate) fn gc2_court_native_fees_v3(
        &self, tip: Hash64, parent: Hash64, claim: Hash64,
    ) -> io::Result<kaspa_consensus_core::api::CourtNativeFeesV3> {
        self.read_court_history_v3(tip, parent, claim, |audit, state, committed_root, parent_daa| {
            let (ordinary, material) = audit.finish_native(state, tip)?;
            Ok(kaspa_consensus_core::api::CourtNativeFeesV3 { committed_root, parent_daa, ordinary, material })
        })
    }

    pub(crate) fn gc2_court_material_fees_v3(
        &self, tip: Hash64, parent: Hash64, claim: Hash64,
    ) -> io::Result<(Hash64, u64, kaspa_consensus_core::palw_gc2::court_v3::MaterialFees)> {
        self.read_court_history_v3(tip, parent, claim, |audit, state, root, daa| {
            Ok((root, daa, audit.finish_material(state, tip)?))
        })
    }

    fn read_court_history_v3<T>(
        &self, tip: Hash64, parent: Hash64, claim: Hash64,
        finish: impl FnOnce(selected::History<'_>, &NativeChainStateV1, Hash64, u64) -> io::Result<T>,
    ) -> io::Result<T> {
        use super::round_restore;
        let missing = || io::Error::new(io::ErrorKind::WouldBlock, "Court payment history unavailable");
        let header = self.headers_store.get_header(tip).map_err(reader_store_io_error)?;
        check_history_header_v1(&header, tip)?;
        if tip == parent || round_restore::History::new(self)?.court_parent(tip)? != parent {
            return Err(invalid("Court payment query names a different selected parent"));
        }
        let (at, state, _) = self.palw_v2_state_at_with_undo_v1(parent).ok_or_else(missing)?;
        let point = state.last_point().ok_or_else(missing)?;
        if at != parent || point.block != parent || self.palw_committed_root_v1(&state) != header.palw_state_root {
            return Err(invalid("Court payment parent differs from the pinned carriage"));
        }
        let (origin, _) = state.qf1_original_receipt(claim).ok_or_else(missing)?;
        let close = state.qf1_source_close(claim).ok_or_else(missing)?;
        let released = state.gc2_released_payment_material_v3(claim)?;
        let limit = state.qf1_deadlines(claim).ok_or_else(missing)?.source_body_bytes;
        let load = |id| payment_body(state.qf1_retained_source_body(id), released.is_some(), || {
            let block = self.restored_body_v1(id)?;
            if kaspa_consensus_core::palw_tb1::winner_clock::source_body_size(&block).is_none_or(|size| size > limit) {
                return Err(invalid("historical Court source exceeds the original reservation"));
            }
            Ok(block)
        });
        let original = load(origin)?;
        let exec = load(close)?;
        let reference = Moe2AwardSource::from_transactions(original.transactions.iter()).map_err(|e| invalid(e.reason()))?.reference;
        if (reference.claim, reference.close) != (claim, close) {
            return Err(invalid("Court payment Original or EXEC differs from the selected subject"));
        }
        let (row, limits) = state.retained_gc2_court_v3(self.palw_network_domain_v2(), claim, &original, &exec)?.ok_or_else(missing)?;
        let mut audit = selected::History::single_claim(self, &state, claim)?;
        audit.claim(&state, row, limits, reference, &original, point.daa_score, released.as_ref())?;
        finish(audit, &state, header.palw_state_root, point.daa_score)
    }

    pub(super) fn check_retained_gc2_court_v1(
        &self, state: &NativeChainStateV1, inputs: TipInputs,
        diff: Option<&kaspa_consensus_core::utxo::utxo_diff::UtxoDiff>,
        selected: impl Fn(&kaspa_consensus_core::tx::TransactionOutpoint) -> io::Result<Option<kaspa_consensus_core::tx::UtxoEntry>>,
    ) -> io::Result<Option<serde_json::Value>> {
        if state.gc2_protocol_manifest()?.is_none() { return Ok(None); }
        let target = probe::target(self);
        let mut observed = None;
        let tip = state.last_point().ok_or_else(|| invalid("retained GC2 Court has no selected point"))?;
        let chain = self.palw_network_domain_v2();
        let mut owners=LiveOwners::default();
        let mut selected_history = None;
        let mut cursor = None;
        loop {
            if self.is_consensus_exiting.load(Ordering::Acquire) {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "GC2 Court restore interrupted"));
            }
            let (rows, next) = state.qf1_retained_original_page(cursor)?;
            for (claim, origin) in rows {
                // A shared close or a compact financial row may outlive this
                // claim's native material. Conversely, an unresolved duty can
                // last beyond material_until or the certificate's TRACE clock.
                if !state.qf1_material_required_at_tip(claim)? { continue; }
                let cycle = state.fast_final_cycle_terms(claim)?;
                let trace = state.gc2_trace_retention(claim, tip.daa_score)?;
                let Some(clock) = state.qf1_deadlines(claim) else {
                    if cycle.is_some() || trace.is_some() {
                        return Err(invalid("retained GC2 Original lost its signed Court clock"));
                    }
                    continue; // unclocked legacy contract
                };
                let close = state.qf1_source_close(claim).ok_or_else(|| invalid("retained Court lost its EXEC locator"))?;
                for source in [origin,close] {
                    let (length,count)=state.qf1_source_extent_v1(source)?.ok_or_else(||invalid("missing retained Court source extent"))?;
                    if length>clock.source_body_bytes {return Err(invalid("Court source exceeds original signed reservation"))}
                    owners.record(source,count)?;
                }
                let original = state.qf1_retained_source_body(origin)?.ok_or_else(|| invalid("missing retained Court Original"))?;
                let exec = state.qf1_retained_source_body(close)?.ok_or_else(|| invalid("missing retained Court EXEC close"))?;
                let reference = Moe2AwardSource::from_transactions(original.transactions.iter())
                    .map_err(|e| invalid(e.reason()))?.reference;
                if (reference.claim, reference.close) != (claim, close) {
                    return Err(invalid("retained Court source points to a different Original or EXEC close"));
                }
                let (_, registration, _) = state.execution_registration(&exec, reference.slot)?;
                if registration.gc2_terms.is_none() {
                    if cycle.is_some() || trace.is_some() {
                        return Err(invalid("retained GC2 responsibility has a legacy registration"));
                    }
                    continue;
                }
                let accepted = original.header.daa_score;
                let end = registration.deadline_exclusive_daa;
                let registration_id = Hash64::from_bytes(registration.key);
                if accepted > tip.daa_score || state.qf1_original_receipt(claim) != Some((origin, end))
                    || cycle != registration.fast_final.map(|terms| (terms, registration_id))
                    || trace.is_some_and(|record| record.original_deadline_exclusive_daa != end)
                {
                    return Err(invalid("retained GC2 registration, Original or cycle changed"));
                }
                let work = HistoryWork::for_retention_audit_v1(chain.as_bytes(), state, claim, &original, &exec)
                    .map_err(|error| match error {
                        NativeDecodeErrorV1::Resource(why) => io::Error::new(io::ErrorKind::WouldBlock, why),
                        NativeDecodeErrorV1::Decode(why) => invalid(why),
                    })?.ok_or_else(|| invalid("retained GC2 Original lost its authenticated numerical job"))?;
                // Match admission's decoder-adjusted evidence stock. Do not
                // project today's policy or impose a fresh admission window.
                let policy = work.decoder.winner_storage_policy(
                    registration.job_tokens, registration.court_policy, registration.local_evidence_policy,
                ).map_err(invalid)?.ok_or_else(|| invalid("missing GC2 Court storage policy"))?;
                let funding = registration.quote.ok_or_else(|| invalid("retained GC2 Court lost its funding quote"))?;
                // Read the original responsibility, including after legitimate
                // release or collection. A live balance is not historical proof.
                let producer = state.qf1_original_producer(claim, origin)
                    .ok_or_else(|| invalid("retained GC2 Original lost its producer"))?;
                if state.qf1_bmr1_offence(claim, false).is_none() {
                    return Err(invalid("retained GC2 Original lost its miner responsibility"));
                }
                let mut post_final = None;
                if let Some(subject) = state.qf1_post_final_subject(claim) {
                    let receipt = state.fow1_public_final_receipt(&subject.as_bytes())
                        .ok_or_else(|| invalid("missing retained public Final"))?;
                    if receipt.claim != claim || receipt.miner != producer || !(accepted..=tip.daa_score).contains(&receipt.final_daa) {
                        return Err(invalid("retained public Final changed the Original, miner or deadline"));
                    }
                    if state.minimal_review_candidate_set(claim)?.is_none() {
                        let terms = registration.post_final.ok_or_else(|| invalid("missing post-Final terms"))?;
                        post_final = Some((terms, receipt.final_daa));
                    }
                }
                check_clock(clock, policy, accepted, end, funding.deadline, post_final)?;
                let court = state.retained_gc2_court_v3(chain, claim, &original, &exec)?;
                if registration.court_v3.is_some() != court.is_some() {
                    return Err(invalid("retained GC2 registration lost its selected Court version"));
                }
                if state.qf1_local_evidence_policy(claim) != registration.local_evidence_policy
                    || state.qf1_split_filing_policy(claim) != registration.local_evidence_policy.and(registration.split_filing_policy)
                    || state.qf1_signed_local_registration(claim)
                        != registration.local_evidence_policy.and(registration.court_policy).map(|p| (p, registration_id))
                {
                    return Err(invalid("retained GC2 local evidence terms differ from the signed registration"));
                }
                let check_block = |block, daa, blue| {
                    let header = self.headers_store.get_header(block).map_err(reader_store_io_error)?;
                    check_history_header_v1(&header, block)?;
                    check_event(accepted, tip.daa_score, daa, blue, header.daa_score, header.blue_score)
                };
                if let Some((selected, limits)) = court {
                    if selected_history.is_none() {
                        selected_history = Some(selected::History::new(self, state)?);
                    }
                    let history = selected_history.as_mut().ok_or_else(|| invalid("Court restore lost its selected cursor"))?;
                    history.claim(state, selected, limits, reference, &original, tip.daa_score, None)?;
                }
                if cycle.is_some() {
                    // No opening is a legitimate pending approval/supply state.
                    // Its material remains required under the original lease.
                    if let Some(window) = state.fast_public_window(claim)? {
                        check_block(window.opened.block, window.opened.daa_score, Some(window.opened.blue_score))?;
                    }
                } else if let Some((block, daa)) = trace.and_then(|record| record.certified_block.zip(record.certified_daa)) {
                    check_block(block, daa, None)?;
                }
                if target == Some(claim) {
                    observed = probe::capture(self, state, reference, &registration, &work, clock);
                }
            }
            let Some(next) = next else {
                // The custody page intentionally omits released Originals.
                // Retired provider accounts still share the same payout keys
                // and must join this walk before the first drain is read.
                let mut released = |row, history: selected::Released<'_>| {
                    if self.is_consensus_exiting.load(Ordering::Acquire) {
                        return Err(io::ErrorKind::Interrupted.into());
                    }
                    if selected_history.is_none() {
                        selected_history = Some(selected::History::new(self, state)?);
                    }
                    let cursor = selected_history.as_mut().ok_or_else(|| invalid("missing Court payment cursor"))?;
                    cursor.post_custody(state, row, history, tip.daa_score)
                };
                state.visit_gc2_post_custody_holds_v3(|row, book, records, contract| {
                    released(row, selected::Released::Published(book, records, contract))
                })?;
                // No Publish means no docket row. Reopen the selected miss
                // and any material payments on the very same reverse walk.
                let mut after = None;
                loop {
                    if self.is_consensus_exiting.load(Ordering::Acquire) {
                        return Err(io::ErrorKind::Interrupted.into());
                    }
                    let next = state.visit_gc2_post_custody_unpublished_v3(after, |row, limits| {
                        released(row, selected::Released::Unpublished(limits))
                    })?;
                    let Some(next) = next else { break };
                    if after.is_some_and(|old| old >= next) {
                        return Err(invalid("released Court claim cursor did not advance"));
                    }
                    after = Some(next);
                }
                if let Some(history) = selected_history {
                    history.finish(state, inputs, &|point| {
                        if self.is_consensus_exiting.load(Ordering::Acquire) {
                            return Err(io::ErrorKind::Interrupted.into());
                        }
                        payments::check_retired(point, diff, &selected)
                    })?;
                }
                return Ok(observed);
            };
            if cursor.is_some_and(|previous| previous >= next) {
                return Err(invalid("retained GC2 Court restore cursor did not advance"));
            }
            cursor = Some(next);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy() -> Policy {
        Policy {
            from_daa: 0, notice: 8, hard: 15, material: 30, liability: 28,
            data: 1, reexecution: 1, filing: 1, adjudication: 1, inclusion: 1,
            daa_per_service_unit: 1, replay_units_per_daa: 1, network_stock_bytes: 1 << 30,
            evidence_bytes: 1024, source_body_bytes: 4096, max_position_tiles: 10,
        }
    }

    #[test]
    fn archived_payment_sources_resume_only_after_release_and_preserve_shared_exec() {
        // An Original may have been collected while another Claim still
        // pins its EXEC. Prefer that exact EXEC even with a usable archive.
        let reopen = |released, value| payment_body(Ok(None), released, || value);
        assert_eq!(reopen(false, Ok(41)).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(reopen(true, Err(io::ErrorKind::WouldBlock.into())).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(reopen(true, Ok(41)).unwrap(), 41);
        assert_eq!(payment_body(Ok(Some(42)), true, || panic!("shared EXEC remains live")).unwrap(), 42);
        for kind in [io::ErrorKind::InvalidData, io::ErrorKind::WouldBlock, io::ErrorKind::OutOfMemory] {
            let result = payment_body::<u64>(Err(kind.into()), true, || panic!("native read failure"));
            assert_eq!(result.unwrap_err().kind(), kind);
        }
    }

    #[test]
    fn retained_court_clock_reopens_original_stock_and_liability_even_after_deadlines() {
        let policy = policy();
        let clock = policy.deadlines(100, 120, 135).unwrap();
        check_clock(clock, policy, 100, 120, 135, None).unwrap();
        for changed in [
            Deadlines { accepted: 101, ..clock },
            Deadlines { notice_until: 109, ..clock },
            Deadlines { material_until: 129, ..clock },
            Deadlines { liability_until: 127, ..clock },
            Deadlines { evidence_bytes: 1023, ..clock },
            Deadlines { source_body_bytes: 4095, ..clock },
        ] {
            assert!(check_clock(changed, policy, 100, 120, 135, None).is_err());
        }
        assert!(check_clock(clock, policy, 100, 115, 135, None).is_err());
        assert!(check_clock(clock, policy, 100, 120, 129, None).is_err());
    }

    #[test]
    fn retained_court_only_legacy_final_changes_the_signed_notice() {
        let policy = policy();
        let clock = policy.deadlines(100, 120, 135).unwrap();
        let terms = PostFinalTerms {
            last_final_daa: 105, notice_width_daa: 3, miner_liability_sompi: 10, panel_liability_sompi: 5,
        };
        let after = Deadlines { notice_until: 106, ..clock };
        check_clock(after, policy, 100, 120, 135, Some((terms, 103))).unwrap();
        assert!(check_clock(clock, policy, 100, 120, 135, Some((terms, 103))).is_err());
        assert!(check_clock(after, policy, 100, 120, 135, None).is_err());
        assert!(check_clock(after, policy, 100, 120, 135, Some((terms, 106))).is_err());
    }

    #[test]
    fn retained_court_events_match_actual_block_clocks_including_equal_daa() {
        check_event(12, 12, 12, Some(40), 12, 40).unwrap();
        check_event(12, 22, 16, None, 16, 41).unwrap();
        for (event, blue, daa) in [(11, None, 11), (23, None, 23), (16, None, 17), (16, Some(40), 16)] {
            assert!(check_event(12, 22, event, blue, daa, 41).is_err());
        }
    }
}

#[cfg(test)]
#[test]
fn shared_source_count_covers_live_owners_across_page_boundaries() {
    let mut owners = LiveOwners::default();
    let close = Hash64::from_u64_word(11);
    for _ in 0..65 { owners.record(close,65).unwrap(); }
    assert!(owners.record(close,65).is_err());
    let other=Hash64::from_u64_word(12);
    owners.record(other,3).unwrap();
    assert!(owners.record(other,4).is_err());
    assert!(owners.record(Hash64::from_u64_word(13),0).is_err());
}
