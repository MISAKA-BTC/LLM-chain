//! Bounded reinspection of the original signed inventory. Neither a log
//! entry nor a positive pre-issuance quote is a payment or a spending right.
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
    saved_after: Option<usize>,
    last: BTreeMap<Hash64, Hash64>,
}

impl Watch {
    fn take_turn(&mut self, tip: Hash64, epoch: u64, generation: Option<u64>, daa: Option<u64>) -> Option<Demand> {
        self.follow_on.take().and_then(|(parent, import, demand)| {
            (parent == tip && import == epoch && generation == Some(demand.generation) && daa == Some(demand.daa)).then_some(demand)
        })
    }

    // Only a rotation offset into the append-only signed inventory. This
    // inventory survives reorgs. No chain result or payment right survives
    // restart here, and every pass wraps around to retry unavailable rows.
    fn resume(&mut self, root: &Path, owner: Hash64, groups: &[Saved]) {
        if self.saved_after.is_some() || groups.is_empty() {
            return;
        }
        self.after = bounded_packet(&root.join(OFFSET_FILE), 256)
            .ok()
            .flatten()
            .and_then(|raw| borsh::from_slice::<(Hash64, u64, Hash64)>(&raw).ok())
            .and_then(|(scope, after, group)| {
                let after = usize::try_from(after).ok()?;
                let row = groups.get(after.checked_sub(1)?)?;
                (scope == owner && row.group == group).then_some(after)
            })
            .unwrap_or(0);
        self.saved_after = Some(self.after);
    }

    fn checkpoint(&mut self, root: &Path, owner: Hash64, groups: &[Saved]) -> io::Result<()> {
        if self.after == 0 || self.saved_after == Some(self.after) {
            return Ok(());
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
        borsh::to_writer(&mut file, &(owner, self.after as u64, row.group))?;
        file.as_file().sync_all()?;
        file.persist(path).map_err(|e| e.error)?;
        std::fs::File::open(root)?.sync_all()?;
        self.saved_after = Some(self.after);
        Ok(())
    }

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
            Some(at) => self.inspect_reward_at(native, params, tip, epoch, at),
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
                Ok(MinimalSourceWatchV1::Shortfall(plan)) => {
                    // Use the same signed slot, Attempt, reservation and origin.
                    // The funding checks on a selected parent alone do not
                    // establish validity on the candidate's DAA boundary.
                    let mut context = None;
                    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
                        if context.is_some() || state.state_root() != root {
                            return Err(io::ErrorKind::WouldBlock.into());
                        }
                        context = Some(state.moe3_confirmation_context(job.claim, tip)?);
                        Ok(())
                    })?;
                    let context = context.ok_or(io::ErrorKind::WouldBlock)?;
                    let applicable = context.is_some_and(|c| c.matches_unissued(job, tip, daa));
                    let selected = plan.confirmation_quantity();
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
        original_turn::current_view(native, tip, epoch, Some(generation))?;
        self.award_cursor.watch.follow_on = request.map(|d| (tip, epoch, d));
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
