//! An opt-in, local, one-case handoff to a separately authorized reporter.
//! No signature, fee, salt, commitment or admission is inferred from these files.
use super::{ConsensusApi, Hash64, MAX_RESIDENT_RECORD, Worker, bounded_packet, digest, handover_votes, invalid, io, retain_once};
use kaspa_consensus_core::{palw_fast_worker_v1::minimal_review::FactsWorkV1, palw_state_v2::PalwBondKeyV2, tx::TransactionOutpoint};
use std::path::Path;

const REQUEST: &str = "resident-work-fault-v1.request";
const CASE: &str = "resident-work-fault-v1.bin";
const RECORD: &str = "resident-work-fault-v1.meta";
const META_LIMIT: usize = 4096;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    version: u16,
    genesis: Hash64,
    authority: Hash64,
    reporter: TransactionOutpoint,
    claim: Hash64,
    original_block: Hash64,
    lease: Hash64,
    maximum_bytes: u64,
    until_daa_exclusive: u64,
    until_selected_ms_exclusive: u64,
}

impl Request {
    fn permits_wait(&self, daa: u64, selected_ms: u64, last_daa: u64, end_ms: u64) -> bool {
        daa < self.until_daa_exclusive
            && self.until_daa_exclusive <= last_daa
            && selected_ms < self.until_selected_ms_exclusive
            && self.until_selected_ms_exclusive < end_ms
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Record {
    request_digest: Hash64,
    case_digest: Hash64,
    selected_parent: Hash64,
    candidate_daa: u64,
    selected_ms: u64,
    claim: Hash64,
    original_block: Hash64,
    lease: Hash64,
    offer: Hash64,
    deadline_exclusive: u64,
    offences: Vec<(Hash64, Hash64)>,
}

fn offer(
    root: &Path,
    record: &Record,
    bytes: &[u8],
    limit: u64,
    same_branch: impl FnOnce(Hash64) -> io::Result<bool>,
) -> io::Result<bool> {
    let encoded = serde_json::to_vec(record)?;
    if encoded.len() > META_LIMIT || bytes.len().checked_add(encoded.len()).is_none_or(|n| n > MAX_RESIDENT_RECORD || n as u64 > limit)
    {
        return Err(invalid("work fault proposal exceeds the local handoff allowance"));
    }
    if let Some(raw) = bounded_packet(&root.join(RECORD), META_LIMIT)? {
        let old: Record = serde_json::from_slice(&raw)?;
        let expected = Record {
            selected_parent: old.selected_parent,
            candidate_daa: old.candidate_daa,
            selected_ms: old.selected_ms,
            ..record.clone()
        };
        if expected != old
            || old.candidate_daa > record.candidate_daa
            || old.selected_ms > record.selected_ms
            || !same_branch(old.selected_parent)?
        {
            return Ok(false);
        }
        return Ok(bounded_packet(&root.join(CASE), bytes.len())?.as_deref() == Some(bytes));
    }
    // Publish the metadata last. A crash after the payload cannot authorize
    // replacing it, or a wait on a different statement.
    retain_once(root, CASE, bytes)?;
    retain_once(root, RECORD, &encoded)?;
    Ok(true)
}

pub(super) fn handoff(
    worker: &Worker,
    native: &dyn ConsensusApi,
    tip: Hash64,
    epoch: u64,
    fee_payer: &[u8],
    work: &FactsWorkV1,
    bytes: &[u8],
) -> io::Result<bool> {
    let Some(raw) = bounded_packet(&worker.root.join(REQUEST), META_LIMIT)? else { return Ok(false) };
    let request: Request = serde_json::from_slice(&raw)?;
    if request.version != 1
        || request.genesis != worker.settings.genesis
        || request.authority != worker.id
        || request.claim != work.claim
        || request.original_block != work.history.original_block
        || request.lease != work.lease
        || request.maximum_bytes == 0
        || request.maximum_bytes > MAX_RESIDENT_RECORD as u64
        || work.parent != tip
        || work.candidate_daa >= request.until_daa_exclusive
        || worker.groups.iter().any(|g| g.kind == 4 && g.subject == work.claim && g.payloads.len() == 1)
    {
        return Ok(false);
    }
    let mut proposal = None;
    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
        let Some(window) = state.fast_court_window(work.claim)? else { return Ok(()) };
        if window.terminal || state.qf1_original_receipt(work.claim).map(|row| row.0) != Some(request.original_block) {
            return Ok(());
        }
        let mut last_daa = work.deadline_exclusive.saturating_sub(1);
        let end_ms = if window.opened_ms.is_some() {
            if window.noticed { window.filing_end_ms } else { window.notice_end_ms }
        } else {
            let Some(set) = state.minimal_review_candidate_set(work.claim)? else { return Ok(()) };
            last_daa = last_daa.min(set.original_deadline_daa);
            Some(set.original_deadline_ms)
        };
        if !end_ms.is_some_and(|end| request.permits_wait(work.candidate_daa, window.selected_ms, last_daa, end)) {
            return Ok(());
        }
        // The same reporter must fund the actual evidence. A separate
        // reporter commitment still needs its own independent authority.
        let reporter = PalwBondKeyV2(request.reporter);
        if state.bond(&reporter).is_none_or(|bond| bond.pubkey.as_slice() != fee_payer) {
            return Ok(());
        }
        let offences = state.minimal_work_reporter_targets(bytes, Some(reporter))?;
        if offences.is_empty() {
            return Ok(());
        }
        if offences.len() > 3 {
            return Err(invalid("invalid CCU responsibility count"));
        }
        proposal = Some(Record {
            request_digest: digest(&raw),
            case_digest: digest(bytes),
            selected_parent: tip,
            candidate_daa: work.candidate_daa,
            selected_ms: window.selected_ms,
            claim: work.claim,
            original_block: work.history.original_block,
            lease: work.lease,
            offer: work.offer,
            deadline_exclusive: work.deadline_exclusive,
            offences,
        });
        Ok(())
    })?;
    let Some(proposal) = proposal else { return Ok(false) };
    handover_votes::current(native, tip, epoch)?;
    if native.palw_tb1_candidate_clock(tip)?.1 != work.candidate_daa {
        return Ok(false);
    }
    let offered = offer(&worker.root, &proposal, bytes, request.maximum_bytes, |prior| {
        if prior == tip { Ok(true) } else { native.is_chain_ancestor_of(prior, tip).map_err(io::Error::other) }
    })?;
    handover_votes::current(native, tip, epoch)?;
    Ok(offered && native.palw_tb1_candidate_clock(tip)?.1 == work.candidate_daa)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handoff_expires_at_either_local_limit_and_cannot_occupy_the_last_filing_opportunity() {
        let h = Hash64::from_u64_word;
        let request = Request {
            version: 1,
            genesis: h(1),
            authority: h(2),
            reporter: TransactionOutpoint::new(h(20), 1),
            claim: h(3),
            original_block: h(4),
            lease: h(5),
            maximum_bytes: 4096,
            until_daa_exclusive: 20,
            until_selected_ms_exclusive: 500,
        };
        assert!(request.permits_wait(19, 499, 20, 501));
        assert!(!request.permits_wait(20, 499, 20, 501));
        assert!(!request.permits_wait(19, 500, 20, 501));
        assert!(!request.permits_wait(19, 499, 19, 501));
        assert!(!request.permits_wait(19, 499, 20, 500));
    }

    #[test]
    fn handoff_is_bounded_private_and_requires_the_same_original_and_branch_on_restart() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let h = Hash64::from_u64_word;
        let bytes = b"case packet";
        let mut record = Record {
            request_digest: h(1),
            case_digest: digest(bytes),
            selected_parent: h(3),
            candidate_daa: 11,
            selected_ms: 100,
            claim: h(4),
            original_block: h(5),
            lease: h(6),
            offer: h(7),
            deadline_exclusive: 100,
            offences: vec![(h(8), h(9))],
        };
        assert!(offer(root, &record, bytes, 8, |_| Ok(true)).is_err());
        assert!(!root.join(CASE).exists());
        // Simulate restart after writing the case but before its metadata.
        retain_once(root, CASE, bytes).unwrap();
        assert!(offer(root, &record, bytes, 4096, |_| Ok(true)).unwrap());
        assert_eq!(std::fs::metadata(root.join(CASE)).unwrap().mode() & 0o077, 0);
        record.selected_parent = h(10);
        record.selected_ms = 101;
        assert!(!offer(root, &record, bytes, 4096, |_| Ok(false)).unwrap());
        assert!(offer(root, &record, bytes, 4096, |previous| Ok(previous == h(3))).unwrap());
        record.original_block = h(11);
        assert!(!offer(root, &record, bytes, 4096, |_| Ok(true)).unwrap());
        record.original_block = h(5);
        record.offences[0].1 = h(12);
        assert!(!offer(root, &record, bytes, 4096, |_| Ok(true)).unwrap());
        assert_eq!(std::fs::read(root.join(CASE)).unwrap(), bytes.as_slice());
    }
}
