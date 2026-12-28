//! Reopen a single non-paying contradiction on the selected history. A
//! historical candidate reader may not consult the node's live sink.
use super::*;
use crate::tb1_exposure::{qf1::Qf1Use, stable_import_epoch, verify_accepted_block};
use kaspa_consensus_core::{block::Block, errors::consensus::ConsensusError};

pub(in crate::tb1_exposure::exec_input) fn history(error: ConsensusError) -> io::Error {
    match error {
        ConsensusError::BlockNotFound(_) | ConsensusError::MissingData(_) | ConsensusError::HeaderNotFound(_) => {
            io::Error::new(io::ErrorKind::WouldBlock, error)
        }
        ConsensusError::InvalidBlock(_) => io::Error::new(io::ErrorKind::InvalidData, error),
        other => other.into_history_io_v1(),
    }
}

pub(in crate::tb1_exposure::exec_input) fn body(native: &dyn ConsensusApi, hash: Hash64) -> io::Result<Block> {
    let block = match native.get_block(hash) {
        Err(ConsensusError::BlockNotFound(missing)) if missing == hash => native.palw_qf1_source_body(hash),
        Err(ConsensusError::BlockNotFound(_)) => return Err(invalid("QF1 history returned another missing block")),
        other => other,
    }
    .map_err(history)?;
    verify_accepted_block(block, hash)
}

pub(super) fn header(native: &dyn ConsensusApi, id: Hash64) -> io::Result<Arc<Header>> {
    let header = native.get_header(id).map_err(history)?;
    if header.hash != id || kaspa_consensus_core::hashing::header::hash(&header) != id {
        return Err(invalid("QF1 terminal history header hash differs"));
    }
    Ok(header)
}

pub(super) fn marker(block: &Block) -> io::Result<Option<[u8; 64]>> {
    let extra = block
        .transactions
        .first()
        .filter(|tx| tx.is_coinbase())
        .and_then(|tx| coinbase_payload_extra_data(&tx.payload))
        .ok_or_else(|| invalid("QF1 terminal history coinbase missing or malformed"))?;
    Ok(palw_coinbase_marker(extra))
}

// Even a negative answer or failure belongs to the publication that
// produced it. Historical adapters can expose only immutable block reads.
pub(super) fn published<T>(native: &dyn ConsensusApi, parent: Hash64, read: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    let generation = native.palw_producer_read_generation_v1();
    let result = read();
    if native.palw_producer_read_generation_v1() != generation {
        return Err(Tb1HistoryError::ViewChanged { parent }.into());
    }
    // Older Original readers wrap typed consensus failures in Other.
    // Preserve their history class when joining them to the Court scan.
    result.map_err(|error| match error.downcast::<ConsensusError>() {
        Ok(source) => history(source),
        Err(error) => error,
    })
}

fn selected<T>(native: &dyn ConsensusApi, parent: Hash64, read: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    published(native, parent, || {
        let epoch = stable_import_epoch(native)?;
        let current = || {
            if native.is_consensus_in_transitional_ibd_state() || native.get_sink() != parent || stable_import_epoch(native)? != epoch
            {
                return Err(io::Error::from(Tb1HistoryError::ViewChanged { parent }));
            }
            Ok(())
        };
        current()?;
        let result = read();
        current()?;
        result
    })
}

impl BranchExecInput<'_> {
    /// Only the exact, independently adjudicated opening can match. The
    /// returned verdict marker identifies the first matching inclusion. It
    /// conveys neither spending authority nor a successful Court decision.
    /// None requires a complete scan from this receipt to the current parent.
    pub fn observe_evaluation_case(
        &self,
        native: &dyn ConsensusApi,
        original: Hash64,
        receipt: Hash64,
        expected_marker: [u8; 64],
        payload: &[u8],
        max_blocks: usize,
    ) -> io::Result<Option<(PublishedTerminalCase, [u8; 64])>> {
        selected(native, self.parent, || {
            if !matches!(self.input.terms.qf1, Some(Qf1Use::LocalInference(_))) {
                return Err(invalid("QF1 terminal observation requires a non-paying evaluation"));
            }
            let carrier = Qf1TerminalCarrier::decode(payload).map_err(|_| invalid("invalid QF1 evaluation case"))?;
            if carrier.original_block != receipt {
                return Err(invalid("different QF1 evaluation receipt"));
            }
            let checked = self.resolve_case(native, original, carrier)?;
            if checked.marker() != expected_marker || checked.outcome != TerminalOutcome::ComputationRefuted {
                return Err(invalid("QF1 evaluation case does not establish the original contradiction"));
            }
            // The exact disclosure is bound to one receipt. Earlier copies
            // of the same Original are immaterial to this narrow query.
            let blocks = self.timely_blocks(native, receipt, max_blocks)?;
            find_case(
                carrier,
                expected_marker,
                blocks.into_iter().rev().map(|id| body(native, id)),
                |previous, id, commitment| checked.included(native, self.parent, previous, id, commitment),
                |id| checked.recorded_verdict_marker(id),
            )
        })
    }

    pub(super) fn timely_blocks(&self, native: &dyn ConsensusApi, stop: Hash64, max_blocks: usize) -> io::Result<Vec<Hash64>> {
        let window = self.input.terms.open_daa..self.input.terms.deadline_exclusive_daa;
        let mut cursor = self.parent;
        let mut budget = HistoryScanBudget::new("qf1_terminal", self.parent, max_blocks);
        let mut timely = Vec::new();
        while cursor != stop {
            budget.visit(cursor)?;
            let header = header(native, cursor)?;
            if window.contains(&header.daa_score) {
                timely.push(cursor);
            }
            let parent = native.get_ghostdag_data(cursor).map_err(history)?.selected_parent;
            if parent == cursor || !header.direct_parents().contains(&parent) {
                return Err(invalid("QF1 selected parent differs from the accepted header"));
            }
            cursor = parent;
        }
        Ok(timely)
    }
}

// Input is ordered strictly after the original receipt. Repeated publication
// cannot rebind a pending decision to a later copy of the same disclosure.
fn find_case(
    carrier: Qf1TerminalCarrier<'_>,
    expected_marker: [u8; 64],
    blocks: impl IntoIterator<Item = io::Result<Block>>,
    included: impl Fn(Hash64, Hash64, [u8; 64]) -> io::Result<()>,
    verdict_marker: impl FnOnce(Hash64) -> [u8; 64],
) -> io::Result<Option<(PublishedTerminalCase, [u8; 64])>> {
    let mut blocks = blocks.into_iter();
    while let Some(item) = blocks.next() {
        let block = item?;
        if marker(&block)? != Some(expected_marker) || Qf1TerminalCarrier::from_block(&block).ok() != Some(carrier) {
            continue;
        }
        let receipt = carrier.original_block;
        let id = block.hash();
        included(receipt, id, expected_marker)?;
        let mut case = PublishedTerminalCase { block: id, receipt, relation: carrier.relation, verdict: None };
        let verdict = verdict_marker(id);
        for decision in blocks {
            let decision = decision?;
            if marker(&decision)? == Some(verdict) {
                included(id, decision.hash(), verdict)?;
                case.verdict = Some((decision.hash(), TerminalOutcome::ComputationRefuted));
                break;
            }
        }
        return Ok(Some((case, verdict)));
    }
    Ok(None)
}

#[cfg(test)]
mod tests;
