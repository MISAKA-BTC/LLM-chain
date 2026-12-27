//! A cursor exists only within one checked read session. An on-disk
//! comparison or a page token supplied by a peer cannot skip any prefix.
use super::*;
use kaspa_wrpc_client::client::ReadSession;

// Request and allocation budgets for one pass. Each RPC independently
// enforces its acceptance-data cap. Retain only hashes, never page bodies.
const BATCH: usize = 16;
const MAX_PAGES: usize = 16 * BATCH;
const MAX_BLOCKS: usize = 262_144;

fn changed(tip: Hash64) -> CliError {
    let mut d = kaspa_rpc_core::error::RpcDiagnostic::new(
        DiagnosticCode::Conflict,
        RetryClass::Replan,
        "POSITION history changed during review".into(),
    );
    d.parent = Some(tip);
    rpc_failure(kaspa_rpc_core::RpcError::Diagnostic(Box::new(d)))
}

async fn ancestry(node: &NodeView, id: Hash64) -> Result<(bool, Hash64), CliError> {
    let rpc = node.client.get_block(id, false).await.map_err(rpc_failure)?;
    let header = kaspa_consensus_core::header::Header::try_from(&rpc.header).map_err(rpc_failure)?;
    let details = rpc.verbose_data.ok_or_else(|| error("missing POSITION chain membership"))?;
    if id == Hash64::default() || rpc.header.hash != id || header.hash != id || details.hash != id {
        return Err(error("POSITION history header identity mismatch"));
    }
    if header.version == kaspa_consensus_core::header::GC2_HEADER_VERSION
        && header.gc2_extension.security_parent != details.selected_parent_hash
    {
        return Err(error("POSITION security parent differs from the authenticated header"));
    }
    Ok((details.is_chain_block, details.selected_parent_hash))
}

async fn selected(node: &NodeView, id: Hash64) -> Result<bool, CliError> {
    Ok(ancestry(node, id).await?.0)
}

// The native acceptance converter puts the selected parent's coinbase
// first in each group. This links successive pages even when their two
// RPC projections agree with each other but start after a gap.
fn check_links(mut parent: Hash64, page: &Page, stamp: &Stamp) -> CliResult {
    for group in page.chain_block_accepted_transactions.iter() {
        let first = group
            .accepted_transactions
            .first()
            .and_then(|tx| tx.verbose_data.as_ref())
            .ok_or_else(|| error("missing POSITION parent acceptance"))?;
        if parent == Hash64::default() || first.block_hash != Some(parent) || first.transaction_id == Some(stamp.txid) {
            return Err(error("POSITION acceptance page skips the verified frontier"));
        }
        parent = group.chain_block_header.hash.ok_or_else(|| error("missing POSITION accepting header"))?;
    }
    Ok(())
}

fn bound(count: usize, rows: usize, ids: &IdPage) -> CliResult {
    let entries = rows.saturating_add(ids.removed_chain_block_hashes.len()).saturating_add(ids.added_chain_block_hashes.len());
    if count >= MAX_PAGES || entries > MAX_BLOCKS {
        return Err(error("POSITION history budget exhausted; preserve the packet and comparison, acceptance unknown"));
    }
    Ok(())
}

impl History {
    fn ingest(&mut self, start: Hash64, ids: &IdPage, page: &Page, stamp: &Stamp) -> CliResult {
        let cursor = self.through.unwrap_or(start);
        let include_start = self.pages == 0 && ids.removed_chain_block_hashes.is_empty();
        bound(self.pages, self.seen.len() + usize::from(include_start), ids)?;
        check_ids(cursor, ids, page)?;
        if ids.added_chain_block_hashes.is_empty() {
            return Err(error("incomplete POSITION history; a selected successor is required"));
        }
        if include_start {
            self.seen.insert(start);
        }
        self.append(page, stamp)?;
        self.pages += 1;
        Ok(())
    }

    fn checkpoint(&self, target: Hash64) -> bool {
        self.pages.is_multiple_of(BATCH) || self.seen.contains(&target)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Boundary {
    origin_selected: bool,
    epoch: Option<u64>,
}

impl Boundary {
    fn validate(self, now: Self, history: &History, target_selected: bool, cursor_selected: bool, tip: Hash64) -> CliResult {
        if self != now || history.review_removed == self.origin_selected || !target_selected || !cursor_selected {
            return Err(changed(tip));
        }
        Ok(())
    }
}

pub(super) async fn walk(
    node: &NodeView,
    start: Hash64,
    stamp: &Stamp,
    tip: Hash64,
    session: &ReadSession,
    import: Option<u64>,
) -> Result<(History, Hash64), CliError> {
    let mut history = History::default();
    let initial = Boundary { origin_selected: selected(node, start).await?, epoch: import };
    let mut target = tip;
    let mut cursor = start;
    loop {
        if !node.client.same_read_session(session) {
            return Err(error("POSITION history disconnected; reconnect and repeat from the signed review"));
        }
        if cursor != target {
            if history.pages >= MAX_PAGES {
                return Err(error("POSITION history exceeds the page budget; acceptance unknown, preserve the original packet"));
            }
            // Both projections use one resumable history walk. Concurrent
            // requests can cancel each other on a busy reader or continuation.
            let ids = node.client.get_virtual_chain_from_block(cursor, true, Some(0)).await.map_err(rpc_failure)?;
            if !node.client.same_read_session(session) {
                return Err(changed(tip));
            }
            let page = node.client.get_virtual_chain_from_block_v2(cursor, Some(RpcDataVerbosityLevel::Low), Some(0))
                .await.map_err(rpc_failure)?;
            if !node.client.same_read_session(session) {
                return Err(changed(tip));
            }
            if ids.removed_chain_block_hashes.as_slice() != page.removed_chain_block_hashes.as_slice()
                || ids.added_chain_block_hashes.as_slice() != page.added_chain_block_hashes.as_slice()
                || (history.pages != 0 && !ids.removed_chain_block_hashes.is_empty())
            {
                return Err(changed(tip));
            }
            let join = match ids.removed_chain_block_hashes.last() {
                None => cursor,
                Some(&last) => {
                    let (still_selected, parent) = ancestry(node, last).await?;
                    if still_selected || !selected(node, parent).await? {
                        return Err(changed(tip));
                    }
                    parent
                }
            };
            check_links(join, &page, stamp)?;
            history.ingest(start, &ids, &page, stamp)?;
            cursor = history.through.ok_or_else(|| error("missing POSITION acceptance frontier"))?;
            if !history.checkpoint(target) {
                continue;
            }
        }
        // The peer may append to the same branch during a long read. A
        // reorg, even at a batch boundary, invalidates the *whole* prefix.
        let (current, origin_selected, target_selected, cursor_selected, current_epoch) =
            tokio::try_join!(sink(node), selected(node, start), selected(node, target), selected(node, cursor), publication_epoch(node),)?;
        if !node.client.same_read_session(session) {
            return Err(error("POSITION history session changed; repeat the review"));
        }
        initial.validate(Boundary { origin_selected, epoch: current_epoch }, &history, target_selected, cursor_selected, tip)?;
        if current == cursor {
            return Ok((history, cursor));
        }
        if current == Hash64::default() || history.seen.contains(&current) || current == start {
            return Err(changed(tip));
        }
        target = current;
    }
}

// The former accepting block can itself be many pages from the new tip.
// Failure to prove its withdrawal does not authorize a new comparison.
pub(super) async fn withdrawal(node: &NodeView, from: Hash64, tip: Hash64) -> Option<IdPage> {
    let mut path = IdPage::new(vec![], vec![], vec![]);
    let mut seen = std::collections::BTreeSet::new();
    let mut cursor = from;
    for i in 0..MAX_PAGES {
        let ids = node.client.get_virtual_chain_from_block(cursor, false, Some(0)).await.ok()?;
        bound(i, seen.len(), &ids).ok()?;
        if !ids.accepted_transaction_ids.is_empty()
            || (i == 0 && ids.removed_chain_block_hashes.first() != Some(&from))
            || (i != 0 && !ids.removed_chain_block_hashes.is_empty())
            || ids
                .removed_chain_block_hashes
                .iter()
                .chain(&ids.added_chain_block_hashes)
                .any(|&h| h == Hash64::default() || !seen.insert(h))
        {
            return None;
        }
        cursor = *ids.added_chain_block_hashes.last()?;
        path.removed_chain_block_hashes.extend(ids.removed_chain_block_hashes);
        path.added_chain_block_hashes.extend(ids.added_chain_block_hashes);
        if cursor == tip {
            return Some(path);
        }
        if seen.contains(&tip) {
            return None;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::super::tests::{h, page, stamp};
    use super::*;

    fn sample(i: u64, matching: bool) -> (IdPage, Page) {
        let mut details = page(i, 4);
        let id = if matching { h(3) } else { h(1000 + i) };
        let groups = std::sync::Arc::make_mut(&mut details.chain_block_accepted_transactions);
        groups[0].accepted_transactions[0].verbose_data.as_mut().unwrap().transaction_id = Some(id);
        let ids = IdPage::new(
            vec![],
            vec![h(i)],
            vec![kaspa_rpc_core::RpcAcceptedTransactionIds { accepting_block_hash: h(i), accepted_transaction_ids: vec![id] }],
        );
        (ids, details)
    }

    fn prefix(n: u64) -> History {
        let mut history = History::default();
        for i in 1..=n {
            let (ids, details) = sample(i, i == 5);
            history.ingest(h(900), &ids, &details, &stamp()).unwrap();
        }
        history
    }

    #[test]
    fn old_acceptance_does_not_pin_the_cursor_across_two_batches() {
        let mut history = History::default();
        for i in 1..=33 {
            let (ids, details) = sample(i, i == 5);
            history.ingest(h(900), &ids, &details, &stamp()).unwrap();
            assert_eq!(history.through, Some(h(i)));
            assert_eq!(history.checkpoint(h(33)), matches!(i, 16 | 32 | 33));
        }
        assert_eq!(history.accepted, Some((h(5), h(9))));
        assert_eq!(history.pages, 33);
    }

    #[test]
    fn matching_rpc_projections_cannot_skip_the_frontier_or_claim_a_coinbase() {
        let (_, mut page) = sample(17, false);
        check_links(h(9), &page, &stamp()).unwrap();
        assert!(check_links(h(16), &page, &stamp()).is_err());
        let rows = std::sync::Arc::make_mut(&mut page.chain_block_accepted_transactions);
        rows[0].accepted_transactions[0].verbose_data.as_mut().unwrap().transaction_id = Some(stamp().txid);
        assert!(check_links(h(9), &page, &stamp()).is_err());
    }

    #[test]
    fn first_removed_parent_must_be_the_review_point_and_later_rollbacks_abort() {
        let (mut ids, mut page) = sample(1, false);
        ids.removed_chain_block_hashes = vec![h(900)];
        page.removed_chain_block_hashes = vec![h(900)].into();
        let mut history = History::default();
        assert!(history.ingest(h(901), &ids, &page, &stamp()).is_err());
        history.ingest(h(900), &ids, &page, &stamp()).unwrap();
        assert!(history.review_removed);
        let (mut next, mut details) = sample(17, false);
        next.removed_chain_block_hashes = vec![h(16)];
        details.removed_chain_block_hashes = vec![h(16)].into();
        assert!(prefix(16).ingest(h(900), &next, &details, &stamp()).is_err());
    }

    #[test]
    fn first_page_after_a_boundary_rejects_a_duplicate_or_inconsistent_group() {
        for (i, matched) in [(17, true), (16, false), (2, false)] {
            let (ids, details) = sample(i, matched);
            assert!(prefix(16).ingest(h(900), &ids, &details, &stamp()).is_err());
        }
        let (mut ids, details) = sample(17, false);
        ids.accepted_transaction_ids.clear();
        assert!(prefix(16).ingest(h(900), &ids, &details, &stamp()).is_err());
    }

    #[test]
    fn changing_import_or_selected_ancestry_invalidates_the_prefix() {
        let history = prefix(16);
        let initial = Boundary { origin_selected: true, epoch: Some(7) };
        initial.validate(initial, &history, true, true, h(33)).unwrap();
        for (now, target, cursor) in [
            (Boundary { epoch: Some(8), ..initial }, true, true),
            (Boundary { epoch: None, ..initial }, true, true),
            (Boundary { origin_selected: false, ..initial }, true, true),
            (initial, false, true),
            (initial, true, false),
        ] {
            let err = initial.validate(now, &history, target, cursor, h(33)).unwrap_err();
            assert_eq!(err.diagnostic.unwrap().retry, RetryClass::Replan);
        }
    }

    #[test]
    fn gaps_and_exhaustion_cannot_become_a_complete_observation() {
        let (mut ids, mut details) = sample(17, false);
        assert!(bound(MAX_PAGES, 0, &ids).is_err());
        assert!(bound(0, MAX_BLOCKS, &ids).is_err());
        ids.accepted_transaction_ids.clear();
        ids.added_chain_block_hashes.clear();
        details.added_chain_block_hashes = vec![].into();
        details.chain_block_accepted_transactions = vec![].into();
        assert!(prefix(16).ingest(h(900), &ids, &details, &stamp()).is_err());
    }
}
