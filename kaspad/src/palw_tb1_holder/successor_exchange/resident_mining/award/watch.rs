//! Bounded reinspection of the original signed inventory. Neither a log
//! entry nor a positive pre-issuance quote is a payment or a spending right.
mod progress;
use super::*;
use crate::palw_tb1_holder::successor_exchange::funding::Demand;
use kaspa_consensus_core::palw_state_v2::PalwChainStateV2;
use serde_json::{Value, json};

use kaspa_consensus_core::palw_state_v2::moe3_award::gc2_confirmation::MinimalSourceWatchV1;

const OFFSET_FILE: &str = "resident-reward-watch-v1.cursor";

#[derive(Default)]
pub(super) struct Watch {
    // One local scheduling hint, never a grant, spend or durable reservation.
    // Only the same Group turn may pass it to the existing Job lane.
    follow_on: Option<(Hash64, u64, Demand)>,
    after: usize,
    // Freeze the exclusive end for one sweep. Appends must not keep a
    // held claim behind an ever-growing tail, even across worker restarts.
    end: usize,
    saved_range: Option<(usize, usize)>,
    last: BTreeMap<Hash64, progress::Seen>,
}

impl Watch {
    fn take_turn(&mut self, tip: Hash64, epoch: u64, generation: Option<u64>, daa: Option<u64>) -> Option<Demand> {
        self.follow_on.take().and_then(|(parent, import, demand)| {
            (parent == tip && import == epoch && generation == Some(demand.generation) && daa == Some(demand.daa)).then_some(demand)
        })
    }

    // A cursor only schedules a read. The v1 tuple carried the same
    // exclusive offset without the high-water mark. Retain that offset
    // after checking its owner and anchor, then freeze the present length.
    fn decode(raw: &[u8], owner: Hash64, groups: &[Saved]) -> Option<(usize, usize)> {
        let anchor = |n: usize| groups.get(n.checked_sub(1)?).map(|row| row.group);
        let (scope, after, group, end) =
            if let Ok((version, scope, after, group, end, tail)) = borsh::from_slice::<(u8, Hash64, u64, Hash64, u64, Hash64)>(raw) {
                let end = usize::try_from(end).ok()?;
                if version != 2 || anchor(end)? != tail {
                    return None;
                }
                (scope, after, group, end)
            } else {
                let (scope, after, group) = borsh::from_slice::<(Hash64, u64, Hash64)>(raw).ok()?;
                (scope, after, group, groups.len())
            };
        let after = usize::try_from(after).ok()?;
        (scope == owner && after <= end && anchor(after)? == group).then_some((after, end))
    }

    fn resume(&mut self, root: &Path, owner: Hash64, groups: &[Saved]) {
        if self.saved_range.is_some() || groups.is_empty() {
            return;
        }
        (self.after, self.end) = bounded_packet(&root.join(OFFSET_FILE), 256)
            .ok()
            .flatten()
            .and_then(|raw| Self::decode(&raw, owner, groups))
            .unwrap_or((0, groups.len()));
        self.saved_range = Some((self.after, self.end));
    }

    fn checkpoint(&mut self, root: &Path, owner: Hash64, groups: &[Saved]) -> io::Result<()> {
        if self.after == 0 || self.saved_range == Some((self.after, self.end)) {
            return Ok(());
        }
        if self.after > self.end || self.end > groups.len() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let path = root.join(OFFSET_FILE);
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if !meta.is_file() => return Err(io::ErrorKind::InvalidData.into()),
            Ok(_) => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
        let row = groups.get(self.after - 1).ok_or(io::ErrorKind::InvalidData)?;
        let mut file = tempfile::NamedTempFile::new_in(root)?;
        let tail = groups[self.end - 1].group;
        borsh::to_writer(&mut file, &(2u8, owner, self.after as u64, row.group, self.end as u64, tail))?;
        file.as_file().sync_all()?;
        file.persist(path).map_err(|e| e.error)?;
        std::fs::File::open(root)?.sync_all()?;
        self.saved_range = Some((self.after, self.end));
        Ok(())
    }

    fn next(&mut self, groups: &[Saved]) -> Option<usize> {
        // An empty page or an unavailable read must never replay the
        // previous hint, including when the parent has not advanced.
        self.follow_on = None;
        if self.after >= self.end || self.end > groups.len() {
            self.after = 0;
            self.end = groups.len();
        }
        for at in self.after..self.end.min(self.after.saturating_add(64)) {
            self.after = at + 1;
            if matches!(groups[at].kind, 1 | 3 | 5) {
                return Some(at);
            }
        }
        None
    }
}

fn signed_subject_matches(row: &Saved, claim: Hash64, offer: Hash64) -> bool {
    match row.kind {
        1 | 5 => row.subject == claim,
        3 => row.subject == offer,
        _ => false,
    }
}

fn inspect(state: &PalwChainStateV2, params: &Params, job: Moe2AwardReference, signed: &Saved, daa: u64) -> io::Result<(Value, bool)> {
    let claim = job.claim;
    let Some(offer) = state.minimal_review_original_offer(claim)? else {
        return Ok((json!({"phase":"originalAbsent"}), false));
    };
    if !signed_subject_matches(signed, claim, offer.id()) || offer.offer.lease != signed.lease || offer.offer.review.is_none() {
        return Err(invalid("selected reward changed the signed Job subject or lease"));
    }
    let profile = state.gc2_protocol_manifest()?.ok_or_else(|| invalid("selected reward lost GC2 profile"))?;
    let finality = state.minimal_native_final_receipt(claim)?;
    let terminal = state.fast_final_court_terminal(claim)?;
    let fees = state.selected_minimal_fee_hold(&offer.offer)?.ok_or_else(|| invalid("reward watch lost original fee hold"))?;
    let mut row = json!({
        "version":offer.offer.version,"offer":offer.id(),"model":offer.offer.job.class_id,
        "profile":offer.offer.profile,"lastExecDaa":offer.offer.job.quote.deadline,
        "requiredWorkLe":Hash64::from_bytes(profile.confirmation_work_le),"requiredDepth":profile.confirmation_depth,
        "finalBlock":finality.as_ref().map(|f|f.block()), "work":finality.as_ref().map(|f|f.work()),
        "court":terminal,"feeFinalized":fees.finalized,
        "originalHeldSompi":fees.original_held.map(|(_,n)|n),
        "reviewHeldSompi":fees.review_held.map(|(_,n)|n),
        "reviewReleased":fees.review_held.is_none(),
        "remainingReviewUpperBound":fees.unpaid_envelope.map(|v|json!({
            "actions":v.actions,"serviceSompi":v.service_sompi,"transportSompi":v.transaction_sompi
        })),
        "reviewServicePaidSompi":fees.service_paid,"reviewTransportPaidSompi":fees.transaction_fees,
        "terminalFundingProven":false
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
            row["resumeWhen"] = json!(progress::retry_for_funding(&reason));
            Ok((row, false))
        }
    }
}

fn purchase_required(applicable: bool, selected_shortfall: bool, projected_covered: bool) -> bool {
    applicable && selected_shortfall && !projected_covered
}

impl Worker {
    pub(in crate::palw_tb1_holder::successor_exchange) fn discard_follow_on_turn(&mut self) {
        self.award_cursor.watch.follow_on = None;
    }

    pub(in crate::palw_tb1_holder::successor_exchange) fn take_follow_on_turn(
        &mut self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        epoch: u64,
    ) -> Option<Demand> {
        let watch = &mut self.award_cursor.watch;
        watch.follow_on?;
        let daa = native.palw_tb1_candidate_clock(tip).ok().map(|(_, daa)| daa);
        watch.take_turn(tip, epoch, native.palw_producer_read_generation_v1(), daa)
    }

    pub(in crate::palw_tb1_holder::successor_exchange::resident_mining) fn watch_reward(
        &mut self,
        native: &dyn ConsensusApi,
        params: &Params,
        tip: Hash64,
        epoch: u64,
    ) -> io::Result<()> {
        self.award_cursor.watch.resume(&self.root, self.id, &self.groups);
        let result = match self.award_cursor.watch.next(&self.groups) {
            Some(at) => self.inspect_reward_at(native, params, tip, epoch, at).map_err(|error| {
                let row = &self.groups[at];
                io::Error::new(error.kind(), format!(
                    "reward group={} purpose={} subject={} shortage=unknown; retry signed inventory against selected history next sweep: {error}",
                    row.group, row.kind, row.subject
                ))
            }),
            None => Ok(()),
        };
        // Save even a page without matches or an unavailable claim. A bad
        // hint must not block in-memory progress or hide a failed read.
        if let Err(e) = self.award_cursor.watch.checkpoint(&self.root, self.id, &self.groups) {
            kaspa_core::debug!("[palw-tb1-holder] reward scan offset not saved: {e}");
        }
        result
    }

    fn inspect_reward_at(&mut self, native: &dyn ConsensusApi, params: &Params, tip: Hash64, epoch: u64, at: usize) -> io::Result<()> {
        let row = &self.groups[at];
        let job = Moe2AwardReference::from_transactions(row.transactions.iter()).map_err(|e| invalid(e.reason()))?;
        let result = self.read_reward(native, params, tip, epoch, at, job);
        if let Err(error) = &result {
            let mut facts = json!({
                "phase":"selectedReadUnavailable", "attemptedParent":tip, "attemptedEpoch":epoch,
                "errorKind":format!("{:?}", error.kind()), "terminalFundingProven":false
            });
            progress::annotate(&mut facts, None);
            if self.award_cursor.watch.changed(job.claim, None, &mut facts)? {
                kaspa_core::info!(
                    "[palw-tb1-holder] reward claim={} reservation={} close={} slot={} facts={}",
                    job.claim,
                    job.reservation,
                    job.close,
                    job.slot,
                    facts
                );
            }
        }
        result
    }

    fn read_reward(
        &mut self,
        native: &dyn ConsensusApi,
        params: &Params,
        tip: Hash64,
        epoch: u64,
        at: usize,
        job: Moe2AwardReference,
    ) -> io::Result<()> {
        let row = &self.groups[at];
        let generation = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
        let (blue, daa) = native.palw_tb1_candidate_clock(tip)?;
        let mut result = None;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            let selected = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
            if result.is_some() || selected.block != tip || selected.daa_score > daa || selected.blue_score >= blue {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            let point = progress::Point {
                parent: tip,
                root: state.state_root(),
                selected_daa: selected.daa_score,
                selected_blue: selected.blue_score,
                candidate_daa: daa,
                epoch,
                generation,
            };
            result = Some((point, inspect(state, params, job, row, daa)?));
            Ok(())
        })?;
        let (point, (mut facts, quote)) = result.ok_or(io::ErrorKind::WouldBlock)?;
        let root = point.root;
        let mut missing = None;
        let mut request = None;
        if quote {
            // Continue the native paged search even if the producer has
            // no turn or its queue is full. Never manufacture a new Job.
            let phase = match native.palw_minimal_reward_source_watch_v1(tip, job) {
                Ok(MinimalSourceWatchV1::Ready(q)) => {
                    q.validate()?;
                    if q.claim != job.claim {
                        return Err(invalid("changed confirmation owner"));
                    }
                    missing = Some((0, Hash64::default()));
                    if q.issued_sompi == 0 {
                        json!("zeroIssuance")
                    } else if crate::palw_producer::resident_queue_ready(params.genesis.hash, tip, daa) {
                        json!("sourceReady")
                    } else {
                        json!("awaitingProducerOrSource")
                    }
                }
                Ok(MinimalSourceWatchV1::AwaitingBasis) => json!("awaitingOriginalContractOrCertificate"),
                Ok(MinimalSourceWatchV1::Scanning) => json!("scanningConfirmations"),
                Ok(MinimalSourceWatchV1::ScanningProjection { selected, retained, after }) => {
                    facts["followOnScan"] = json!({
                        "selectedInspected":selected, "retainedCount":retained, "lastActiveClaim":after
                    });
                    json!("scanningConfirmations")
                }
                Ok(MinimalSourceWatchV1::Shortfall(plan)) => {
                    // Use the same signed slot, Attempt, reservation and origin.
                    // The funding checks on a selected parent alone do not
                    // establish validity on the candidate's DAA boundary.
                    let mut context = None;
                    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
                        if context.is_some() || state.last_point().is_none_or(|p| p.block != tip) || state.state_root() != root {
                            return Err(io::ErrorKind::WouldBlock.into());
                        }
                        context = Some(state.moe3_confirmation_context(job.claim, tip)?);
                        Ok(())
                    })?;
                    let context = context.ok_or(io::ErrorKind::WouldBlock)?;
                    let applicable = context.is_some_and(|c| c.matches_unissued(job, tip, daa));
                    let selected = plan.confirmation_quantity();
                    if applicable {
                        missing = selected.work.map(|w| (selected.missing_depth, w.missing_le_hex));
                    }
                    let purchase = purchase_required(applicable, selected.needs_follow_on(), plan.wait_for_work());
                    if purchase {
                        let (depth, work_le) = plan.projected_shortfall();
                        request = Some(Demand { job, root, selected, depth, work_le, generation, daa });
                    }
                    facts["confirmationContext"] = json!(context);
                    facts["confirmationApplicable"] = json!(applicable);
                    facts["purchaseEstimate"] = json!(plan);
                    facts["terminalFundingProven"] = json!(false);
                    if !applicable {
                        json!("awaitingMatchingUnissuedReservation")
                    } else if !selected.needs_follow_on() {
                        json!("awaitingSourceRecheck")
                    } else if request.is_some() {
                        json!("needsIndependentAuthorizedWork")
                    } else {
                        json!("awaitingSelectedJobCertification")
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => json!("awaitingHistoryOrCapacity"),
                Err(e) => return Err(e),
            };
            facts["phase"] = phase;
        }
        progress::annotate(&mut facts, missing);
        if native.palw_tb1_candidate_clock(tip)? != (blue, daa) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        original_turn::current_view(native, tip, epoch, Some(generation))?;
        let changed = self.award_cursor.watch.changed(job.claim, Some(point), &mut facts)?;
        self.award_cursor.watch.follow_on = request.map(|d| (tip, epoch, d));
        if changed {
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
    fn shortfall_turn_is_consumed_once_even_on_a_reorg_or_import_change() {
        let h = Hash64::from_u64_word;
        for (parent, epoch, generation, daa, ok) in [
            (1, 2, Some(3), Some(4), true),
            (9, 2, Some(3), Some(4), false),
            (1, 9, Some(3), Some(4), false),
            (1, 2, Some(9), Some(4), false),
            (1, 2, Some(3), Some(9), false),
            (1, 2, None, Some(4), false),
            (1, 2, Some(3), None, false),
        ] {
            let job = Moe2AwardReference { claim: h(5), reservation: h(8), close: h(9), slot: 1, attempt: [3; 32] };
            let selected = kaspa_consensus_core::palw_state_v2::confirmation_quantity::ConfirmationQuantity {
                required_depth: 6,
                certified_depth: 1,
                missing_depth: 5,
                work: None,
            };
            let demand = Demand { job, root: h(10), selected, depth: 3, work_le: h(6), generation: 3, daa: 4 };
            let mut watch = Watch { follow_on: Some((h(1), 2, demand)), ..Default::default() };
            let selected = watch.take_turn(h(parent), epoch, generation, daa);
            assert_eq!(
                selected.map(|d| (d.job, d.root, d.selected.missing_depth, d.depth, d.work_le)),
                ok.then_some((job, h(10), 5, 3, h(6)))
            );
            assert!(watch.take_turn(h(1), 2, Some(3), Some(4)).is_none());
            watch.follow_on = Some((h(1), 2, demand));
            assert_eq!(watch.next(&[]), None);
            assert!(watch.take_turn(h(1), 2, Some(3), Some(4)).is_none());
        }
    }

    #[test]
    fn projected_work_only_suppresses_demand_for_a_matching_unissued_claim() {
        for applicable in [true, false] {
            for needs in [true, false] {
                assert!(!purchase_required(applicable, needs, true));
                assert_eq!(purchase_required(applicable, needs, false), applicable && needs);
            }
        }
    }

    fn inventory(len: usize) -> Vec<Saved> {
        let h = Hash64::from_u64_word;
        (0..len)
            .map(|i| Saved { group: h(i as u64 + 1), kind: 0, subject: h(2), lease: h(3), payloads: vec![], transactions: vec![] })
            .collect()
    }

    #[test]
    fn reward_rotation_survives_restart_empty_pages_append_and_wrap() {
        let owner = Hash64::from_u64_word(82);
        for len in [0, 1, 63, 64, 65, 127, 128, 129] {
            let dir = tempfile::tempdir().unwrap();
            let mut groups = inventory(len + 1);
            groups[len].kind = 5;
            let poll = |rows: &[Saved]| {
                let mut watch = Watch::default();
                watch.resume(dir.path(), owner, rows);
                let at = watch.next(rows);
                watch.checkpoint(dir.path(), owner, rows).unwrap();
                at
            };
            assert_eq!(poll(&groups[..len]), None);
            for _ in 1..len.div_ceil(64) {
                assert_eq!(poll(&groups[..len]), None);
            }
            // For a partial page the cursor may have wrapped before append.
            assert!((0..=len.div_ceil(64)).any(|_| poll(&groups) == Some(len)));
            groups[0].kind = 1;
            assert_eq!(poll(&groups), Some(0));
        }
    }

    #[test]
    fn reward_rotation_rechecks_the_head_despite_continuous_appends_and_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let owner = Hash64::from_u64_word(7);
        let mut groups = inventory(9);
        for row in &mut groups {
            row.kind = 3;
        }
        // The first sweep has one row. The second freezes two even
        // though the first matched offset is again 1. New rows only
        // extend the next sweep. Every probe is a fresh process.
        for (len, at, end) in [(1, 0, 1), (2, 0, 2), (3, 1, 2), (4, 0, 4), (5, 1, 4), (6, 2, 4), (7, 3, 4), (8, 0, 8)] {
            let mut watch = Watch::default();
            let rows = &groups[..len];
            watch.resume(dir.path(), owner, rows);
            assert!(watch.follow_on.is_none());
            assert_eq!(watch.next(rows), Some(at));
            assert_eq!(watch.end, end);
            watch.checkpoint(dir.path(), owner, rows).unwrap();
        }
    }

    #[test]
    fn reward_sweep_rejects_replaced_truncated_or_invalid_cursor_boundaries() {
        let h = Hash64::from_u64_word;
        let groups = inventory(4);
        let read = |version: u8, cursor: u64, after: u64, tail: u64, end: u64, len: usize| {
            let raw = borsh::to_vec(&(version, h(90), after, h(cursor), end, h(tail))).unwrap();
            assert!(raw.len() <= 256);
            Watch::decode(&raw, h(90), &groups[..len])
        };
        assert_eq!(read(2, 2, 2, 3, 3, 4), Some((2, 3)));
        assert_eq!(read(3, 2, 2, 3, 3, 4), None);
        assert_eq!(read(2, 2, 2, 3, 3, 2), None);
        assert_eq!(read(2, 2, 2, 1, 1, 4), None);
        assert_eq!(read(2, 2, 2, 9, 3, 4), None);
        assert_eq!(read(2, 9, 2, 3, 3, 4), None);
        assert_eq!(read(2, 2, 2, 3, u64::MAX, 4), None);
        assert_eq!(read(2, 2, 0, 3, 3, 4), None);
        assert_eq!(read(2, 2, 2, 3, 0, 4), None);
        let prior = borsh::to_vec(&(h(90), 2u64, h(2))).unwrap();
        assert_eq!(Watch::decode(&prior, h(90), &groups), Some((2, 4)));
    }

    #[test]
    fn reward_hint_must_match_the_signed_offer_or_claim_for_its_group_kind() {
        let h = Hash64::from_u64_word;
        let mut row = inventory(1).pop().unwrap();
        for kind in 0..=5 {
            row.kind = kind;
            assert_eq!(signed_subject_matches(&row, h(2), h(4)), matches!(kind, 1 | 5));
            assert_eq!(signed_subject_matches(&row, h(4), h(2)), kind == 3);
            assert!(!signed_subject_matches(&row, h(4), h(5)));
        }
    }

    #[test]
    fn reward_offset_requires_matching_owner_index_and_inventory() {
        let h = Hash64::from_u64_word;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(OFFSET_FILE);
        let groups = inventory(2);
        let read = || {
            let mut watch = Watch::default();
            watch.resume(dir.path(), h(90), &groups);
            watch.after
        };
        for (scope, after, group, expected) in [(90, 1u64, 1, 1), (91, 1, 1, 0), (90, 1, 2, 0), (90, 0, 1, 0), (90, u64::MAX, 2, 0)] {
            std::fs::write(&path, borsh::to_vec(&(h(scope), after, h(group))).unwrap()).unwrap();
            assert_eq!(read(), expected);
        }
        std::fs::write(&path, [0; 7]).unwrap();
        assert_eq!(read(), 0);
    }

    #[test]
    fn reward_scan_survives_unwritable_offset_and_never_follows_a_link() {
        let owner = Hash64::from_u64_word(7);
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("original");
        std::fs::write(&original, b"unchanged").unwrap();
        std::os::unix::fs::symlink(&original, dir.path().join(OFFSET_FILE)).unwrap();
        let mut groups = inventory(65);
        groups[64].kind = 3;
        let mut watch = Watch::default();
        watch.resume(dir.path(), owner, &groups);
        assert_eq!(watch.next(&groups), None);
        assert!(watch.checkpoint(dir.path(), owner, &groups).is_err());
        watch.resume(dir.path(), owner, &groups);
        assert_eq!(watch.next(&groups), Some(64));
        assert_eq!(std::fs::read(original).unwrap(), b"unchanged");
    }

    #[test]
    fn reward_watch_reopens_at_restored_or_disconnected_award_without_producing_a_spend() {
        let h = Hash64::from_u64_word;
        let mut watch = Watch::default();
        let point = Some(progress::Point {
            parent: h(20),
            root: h(21),
            selected_daa: 2,
            selected_blue: 4,
            candidate_daa: 3,
            epoch: 1,
            generation: 2,
        });
        let mut issued = json!({"phase":"issued","award":h(3)});
        assert!(watch.changed(h(1), point, &mut issued).unwrap());
        assert!(!watch.changed(h(1), point, &mut issued).unwrap());
        assert!(watch.changed(h(1), point, &mut json!({"phase":"held"})).unwrap());
        assert!(watch.changed(h(1), point, &mut issued).unwrap());
        assert!(Watch::default().changed(h(1), point, &mut issued).unwrap());
        assert_eq!(watch.next(&[]), None);
        let mut groups = vec![Saved { group: h(1), kind: 0, subject: h(2), lease: h(3), payloads: vec![], transactions: vec![] }; 66];
        groups[64].kind = 1;
        groups[65].kind = 5;
        assert_eq!(watch.next(&groups), None);
        assert_eq!(watch.next(&groups), Some(64));
        assert_eq!(watch.next(&groups), Some(65));
    }
}
