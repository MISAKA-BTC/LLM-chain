//! A selected receipt ends a watch only for its retained packet and read session.
use super::{AssignmentClaimAuthorization, CliError, Hash64, Moe2AwardReference, Path, SignedStage, Transaction,
    error, wallet, worker_sink};
use super::super::{selected_award, signing_journal};
use kaspa_rpc_core::market_position::PositionPublication;
use kaspa_wrpc_client::client::ReadSession;
use misaka_palw_sdk::resident_job::live_publication;
use std::sync::atomic::{AtomicBool, Ordering};

fn must_refresh(same_session: bool, same_import: bool, same_tip: bool, same_publication: bool) -> bool {
    !same_session || !same_import || (same_tip && !same_publication)
}

pub(crate) struct Review {
    invalidated: AtomicBool,
    pub(super) tip: Hash64,
    pub(super) session: ReadSession,
    pub(super) publication: PositionPublication,
}

impl Review {
    pub(in crate::paid_submission) async fn open(node: &wallet::NodeView, tip: Hash64) -> Result<Option<Self>, CliError> {
        let session = node.client.read_session();
        let result = live_publication(&node.client, &node.params, tip).await;
        if !node.client.same_read_session(&session) { return Ok(None); }
        let publication = match result {
            Ok(publication) => publication,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Ok(None),
            Err(e) if e.kind() == std::io::ErrorKind::NotConnected =>
                return Err(CliError::new(crate::exit::CONNECTION, e.to_string())),
            Err(e) => {
                if worker_sink(node).await? != tip { return Ok(None); }
                return Err(error(e));
            }
        };
        Ok(Some(Self { tip, session, publication, invalidated: AtomicBool::new(false) }))
    }

    pub(in crate::paid_submission) fn changed(&self, node: &wallet::NodeView, next: &Self) -> bool {
        self.invalidated.load(Ordering::Relaxed) || must_refresh(
            node.client.same_read_session(&self.session),
            self.publication.import_epoch() == next.publication.import_epoch(),
            self.tip == next.tip, self.publication == next.publication,
        )
    }

    pub(in crate::paid_submission) fn matches_header(&self, header: &kaspa_rpc_core::RpcHeader) -> bool {
        self.tip == header.hash && self.publication.selected_daa().is_none_or(|daa| daa == header.daa_score)
    }

    async fn unchanged(&self, node: &wallet::NodeView) -> Result<bool, CliError> {
        if !node.client.same_read_session(&self.session) || worker_sink(node).await? != self.tip {
            return Ok(false);
        }
        let Some(after) = Self::open(node, self.tip).await? else { return Ok(false) };
        Ok(!self.changed(node, &after))
    }

    pub(crate) async fn current(&self, node: &wallet::NodeView) -> Result<bool, CliError> {
        match self.unchanged(node).await {
            Ok(true) => return Ok(true),
            Err(e) if e.code != crate::exit::CONNECTION => return Err(e),
            _ => (),
        }
        // Even an immediate return to the previous tip must reopen the
        // entire selected review. Never re-enter submission on this read.
        self.invalidated.store(true, Ordering::Relaxed);
        Ok(false)
    }
}

pub(super) fn read(output: &Path, previous: Option<&SignedStage>) -> Result<Option<SignedStage>, CliError> {
    let stage: Option<SignedStage> = signing_journal::read(output, 64 << 20)?;
    if let Some(prior) = previous {
        let loaded = stage.as_ref().ok_or_else(|| error("retained claim packet disappeared during review"))?;
        if signing_journal::digest(prior)? != signing_journal::digest(loaded)? {
            return Err(error("retained claim packet changed during review"));
        }
    }
    Ok(stage)
}

#[derive(Clone, Copy)]
pub(super) struct Retained {
    pub(super) job: Moe2AwardReference,
    deadline: Option<u64>,
}

impl Retained {
    pub(super) fn load(stage: &SignedStage, genesis: Hash64, auth: &AssignmentClaimAuthorization) -> Result<Self, CliError> {
        if stage.genesis != genesis || stage.model_admission.is_some() || stage.fresh_commitment.is_some()
            || stage.common_panel_close.is_some() {
            return Err(error("retained packet is not a claim stage for this network"));
        }
        let group = stage.transactions.iter().cloned().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
        let job = Moe2AwardReference::from_transactions(&group).map_err(|why| error(why.reason()))?;
        if job.slot != auth.slot {
            return Err(error("retained claim belongs to a different authorized slot"));
        }
        let deadline = match (auth.award, auth.actor, stage.g14_approval, stage.public_final) {
            (true, None, None, None) if group.len() == 3
                && group[0].payload.as_slice() == kaspa_consensus_core::palw_state_v2::moe3_award::TAG => {
                let peer = auth.source_authority.as_ref().and_then(|a| a.expected_producer_peer.as_deref());
                selected_award::check_saved_peer(stage, peer)?;
                None
            }
            (false, Some(_), Some(terms), None) if (2..=3).contains(&group.len()) => {
                terms.check_group(&group[..2]).map_err(error)?;
                Some(terms.deadline_exclusive)
            }
            (false, None, None, Some(terms)) => {
                terms.check_group(&group).map_err(error)?;
                Some(terms.deadline_exclusive)
            }
            _ => return Err(error("retained packet differs from the authorized claim operation")),
        };
        Ok(Self { job, deadline })
    }

    pub(super) fn mismatch(&self, close: Option<Hash64>, claim: Option<Hash64>) -> Option<&'static str> {
        if close != Some(self.job.close) {
            Some("exec-close-detached")
        } else if claim != Some(self.job.claim) {
            Some("original-detached")
        } else {
            None
        }
    }

    pub(super) fn wait(&self, reason: &str, review: &Review, until: u64,
        view: &kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1) {
        println!("{}", serde_json::json!({"outcome":"claim_reconciliation_pending","waitReason":reason,
            "claim":self.job.claim,"execClose":self.job.close,"slot":self.job.slot,"reservation":self.job.reservation,
            "signedDeadlineExclusiveDaa":self.deadline.map(|v|v.to_string()),"watchUntilDaa":until.to_string(),
            "sink":review.tip,"stateAt":view.parent,"stateDaa":view.parent_daa.to_string(),"stateRoot":view.committed_root,
            "importEpoch":review.publication.import_epoch().map(|v|v.to_string()),
            "virtualGeneration":review.publication.virtual_generation().map(|v|v.to_string()),
            "nextAction":"wait_for_same_selected_original_and_review_saved_packet"}));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_url_and_tip_cannot_keep_a_superseded_claim_review() {
        for (session, import, tip, publication, refresh) in [
            (true, true, true, true, false), (false, true, true, true, true),
            (true, false, true, true, true), (true, true, true, false, true),
            // A descendant re-reads its own carriage; cached close ancestry
            // is reusable only when the new state confirms it.
            (true, true, false, false, false), (true, false, false, false, true),
        ] {
            assert_eq!(must_refresh(session, import, tip, publication), refresh);
        }
    }

    #[test]
    fn reconnect_cannot_lose_or_replace_the_signed_source_parent() {
        let h = Hash64::from_u64_word;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("packet");
        let mut packet = serde_json::json!({
            "genesis":h(1), "pinned_block":h(2), "source_parent":h(3), "transactions":[]
        });
        let write = |v: &serde_json::Value| std::fs::write(&path, serde_json::to_vec(v).unwrap()).unwrap();
        write(&packet);
        let original = read(&path, None).unwrap().unwrap();
        assert!(read(&path, Some(&original)).unwrap().is_some());
        packet["source_parent"] = serde_json::json!(h(4));
        write(&packet);
        assert!(read(&path, Some(&original)).is_err());
        assert!(read(&dir.path().join("missing"), Some(&original)).is_err());
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(read(&link, None).is_err());
    }

    #[test]
    fn competing_close_and_claim_cannot_finish_a_retained_watch() {
        let h = Hash64::from_u64_word;
        let job = Moe2AwardReference { claim: h(1), close: h(2), slot: 3, reservation: h(4), attempt: [5; 32] };
        let packet = Retained { job, deadline: Some(55) };
        for (close, claim, reason) in [
            (None, None, Some("exec-close-detached")),
            (Some(h(7)), Some(job.claim), Some("exec-close-detached")),
            (Some(job.close), None, Some("original-detached")),
            (Some(job.close), Some(h(8)), Some("original-detached")),
            (Some(job.close), Some(job.claim), None),
        ] {
            assert_eq!(packet.mismatch(close, claim), reason);
            assert_eq!(packet.deadline, Some(55));
        }
    }
}
