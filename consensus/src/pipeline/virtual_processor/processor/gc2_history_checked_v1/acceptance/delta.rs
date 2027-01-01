//! Recover a candidate from the exact historical delta, even after the
//! matching virtual publication has rotated. This is not an acceptance
//! decision: the caller verifies BOTH header commitments before use.
use super::{
    AcceptanceData, Block, BlockHash, Group, Header, VirtualStateProcessor, check_history_header_v1, invalid, reader_store_io_error,
    reserve_native_pending_requests_v1, verify_stored_body,
};
use crate::model::stores::{headers::HeaderStoreReader, utxo_multisets::UtxoMultisetsStoreReader};
use kaspa_consensus_core::tx::{TransactionInput, TransactionOutpoint};
use std::io::{self, ErrorKind};

struct Source {
    id: BlockHash,
    group: usize,
    index: u32,
    selected: bool,
}

type Debit = ((BlockHash, u32), BlockHash);

// A consumed coin can be the second or later input of a paid transfer.
// Keep all competing users of every outpoint, including transactions
// that were ultimately omitted. The first authenticated pass sized this
// array before either the body or its sources were reopened.
fn index_inputs(debits: &mut Vec<Debit>, maximum: usize, id: BlockHash, inputs: &[TransactionInput]) -> io::Result<()> {
    if inputs.len() > maximum.saturating_sub(debits.len()) {
        return Err(invalid("GC2 projection input inventory grew during replay"));
    }
    for input in inputs {
        let at = input.previous_outpoint;
        debits.push(((at.transaction_id, at.index), id));
    }
    Ok(())
}

fn source(rows: &mut [Source], id: BlockHash) -> Option<&mut Source> {
    let at = rows.partition_point(|r| r.id < id);
    rows.get_mut(at).filter(|r| r.id == id)
}

// A surviving output identifies its creator. A removed input can also
// identify a fee-only or fully retired transaction. Never break a tie
// between competing spends by arrival order.
fn mark(rows: &mut [Source], debits: &[Debit], removed: bool, point: TransactionOutpoint) {
    let id = if removed {
        let key = (point.transaction_id, point.index);
        let at = debits.partition_point(|d| d.0 < key);
        let Some(&(_, id)) = debits.get(at).filter(|d| d.0 == key) else { return };
        if debits.get(at + 1).is_some_and(|d| d.0 == key) {
            return;
        }
        id
    } else {
        point.transaction_id
    };
    if let Some(row) = source(rows, id) {
        row.selected = true;
    }
}

fn chosen(rows: &mut [Source], group: usize, index: u32, id: BlockHash) -> bool {
    source(rows, id).is_some_and(|row| row.group == group && row.index == index && row.selected)
}

fn follow(rows: &mut [Source], group: usize, id: BlockHash) {
    if let Some(row) = source(rows, id)
        && row.group < group
    {
        row.selected = true;
    }
}

// A full candidate list must still name every entry in the original
// body. A committed subset keeps the original indices but may omit
// unaccepted transactions. Both paths charge and verify the whole body.
pub(in super::super::super) fn read_group(
    vp: &VirtualStateProcessor,
    group: &Group,
    full_group: Option<usize>,
    remaining_bytes: &mut u64,
    mut visit: impl FnMut(u32, &kaspa_consensus_core::tx::Transaction) -> io::Result<()>,
) -> io::Result<()> {
    if vp.is_consensus_exiting.load(std::sync::atomic::Ordering::Acquire) {
        return Err(ErrorKind::Interrupted.into());
    }
    let hash = group.block_hash;
    let header = vp.headers_store.get_header(hash).map_err(reader_store_io_error)?;
    check_history_header_v1(&header, hash)?;
    let count = full_group.map(|n| group.accepted_transactions.len() as u64 + u64::from(n != 0));
    vp.block_transactions_store
        .with_acceptance_body_v1(hash, count.unwrap_or(u64::MAX), remaining_bytes, |body| {
            verify_stored_body(&Block::from_arcs(header, body.clone()), hash)?;
            if count.is_some_and(|n| body.len() as u64 != n) {
                return Err(invalid("GC2 projection body length changed"));
            }
            for entry in &group.accepted_transactions {
                let tx = body
                    .get(entry.index_within_block as usize)
                    .filter(|tx| tx.id() == entry.transaction_id)
                    .ok_or_else(|| invalid("GC2 projection source changed"))?;
                visit(entry.index_within_block, tx)?;
            }
            Ok(())
        })
        .map_err(reader_store_io_error)?
        .ok_or_else(|| invalid("GC2 projection body grew"))?
}

pub(super) fn project(
    vp: &VirtualStateProcessor,
    groups: &mut AcceptanceData,
    header: &Header,
    remaining_bytes: &mut u64,
    input_count: usize,
) -> io::Result<()> {
    // The caller has already verified and bounded every source body,
    // including every omitted transaction, against the installed profile.
    let parent = groups.first().ok_or_else(|| invalid("GC2 lacks a parent group"))?.block_hash;
    let base = vp.headers_store.get_header(parent).map_err(reader_store_io_error)?;
    check_history_header_v1(&base, parent)?;
    let mut sum = vp.utxo_multisets_store.get(parent).map_err(reader_store_io_error)?;
    if sum.finalize() != base.utxo_commitment || sum.scheme() != vp.utxo_commitment_scheme_at(base.daa_score) {
        return Err(invalid("GC2 projection parent UTXO commitment differs"));
    }
    if sum.scheme() != vp.utxo_commitment_scheme_at(header.daa_score) {
        // No delta across a mapping change can authenticate both tables.
        return Ok(());
    }
    let count = groups.iter().try_fold(0usize, |n, g| n.checked_add(g.accepted_transactions.len())).ok_or(ErrorKind::OutOfMemory)?;
    let bytes = count
        .checked_mul(size_of::<Source>())
        .and_then(|rows| rows.checked_add(input_count.checked_mul(size_of::<Debit>())?))
        .ok_or(ErrorKind::OutOfMemory)?;
    let owner = reserve_native_pending_requests_v1(bytes as u64).map_err(super::super::pending)?;
    let mut rows = Vec::new();
    let mut debits = Vec::new();
    rows.try_reserve_exact(count).map_err(|_| ErrorKind::OutOfMemory)?;
    debits.try_reserve_exact(input_count).map_err(|_| ErrorKind::OutOfMemory)?;
    for (group, g) in groups.iter().enumerate() {
        read_group(vp, g, Some(group), remaining_bytes, |index, tx| {
            rows.push(Source { id: tx.id(), group, index, selected: group == 0 && index == 0 });
            index_inputs(&mut debits, input_count, tx.id(), &tx.inputs)
        })?;
    }
    if debits.len() != input_count {
        return Err(invalid("GC2 projection input inventory shrank during replay"));
    }
    if let Some(owner) = &owner {
        owner.materialized_v1();
    }
    rows.sort_unstable_by_key(|r| (r.id, r.group, r.index));
    debits.sort_unstable();
    debits.dedup();
    vp.utxo_diffs_store
        .with_debit_archive_v3(header.hash, Some(*remaining_bytes), |view| {
            // Admitted against this same pinned row before parsing.
            *remaining_bytes -= view.byte_len_v2();
            view.replay_debits_v3(sum, true, header.utxo_commitment, |removed, point, _| {
                mark(&mut rows, &debits, removed, point);
                Ok(())
            })
        })
        .map_err(reader_store_io_error)?
        .map_err(reader_store_io_error)?;
    // Outputs spent by later groups disappear from the net delta. Walk
    // the earlier sources once, without recursive reads or subset search.
    for (group, g) in groups.iter_mut().enumerate().rev() {
        if group > 0 && g.accepted_transactions.iter().any(|e| chosen(&mut rows, group, e.index_within_block, e.transaction_id)) {
            read_group(vp, g, Some(group), remaining_bytes, |index, tx| {
                if chosen(&mut rows, group, index, tx.id()) {
                    for input in &tx.inputs {
                        follow(&mut rows, group, input.previous_outpoint.transaction_id);
                    }
                }
                Ok(())
            })?;
        }
        g.accepted_transactions.retain(|e| chosen(&mut rows, group, e.index_within_block, e.transaction_id));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{AcceptedTxEntry, HeaderBindingError, chained_accepted_id_root, historical};
    use super::*;

    fn h(i: u64) -> BlockHash {
        BlockHash::from_u64_word(i)
    }

    fn row(id: u64, group: usize, index: u32) -> Source {
        Source { id: h(id), group, index, selected: group == 0 && index == 0 }
    }
    fn point(id: u64, index: u32) -> TransactionOutpoint {
        TransactionOutpoint::new(h(id), index)
    }

    #[test]
    fn historical_projection_uses_spent_sources_and_never_breaks_a_conflicting_debit_tie() {
        let mut rows = [row(1, 0, 0), row(2, 0, 1), row(3, 1, 1), row(4, 2, 1), row(5, 2, 2), row(6, 2, 3)];
        rows.sort_unstable_by_key(|r| r.id);
        let mut debits = [((h(7), 0), h(4)), ((h(7), 0), h(5)), ((h(7), 1), h(6))];
        debits.sort_unstable();
        mark(&mut rows, &debits, true, point(7, 0));
        assert!(!chosen(&mut rows, 2, 1, h(4)) && !chosen(&mut rows, 2, 2, h(5)));
        mark(&mut rows, &debits, false, point(5, 0));
        mark(&mut rows, &debits, true, point(7, 1));
        assert!(chosen(&mut rows, 2, 2, h(5)) && chosen(&mut rows, 2, 3, h(6)));
        follow(&mut rows, 2, h(4));
        assert!(!chosen(&mut rows, 2, 1, h(4)));
        follow(&mut rows, 2, h(3));
        follow(&mut rows, 1, h(2));
        assert!(chosen(&mut rows, 0, 0, h(1)) && chosen(&mut rows, 0, 1, h(2)) && chosen(&mut rows, 1, 1, h(3)));
    }

    #[test]
    fn historical_projection_reopens_multi_input_payments_without_selecting_a_shared_debit() {
        let input = |id| TransactionInput::new(point(id, 0), vec![], 0, 0);
        let mut rows = [row(2, 0, 1), row(3, 1, 1), row(4, 1, 2)];
        rows.sort_unstable_by_key(|r| r.id);
        let mut debits = Vec::with_capacity(5);
        index_inputs(&mut debits, 5, h(2), &[input(10), input(11)]).unwrap();
        index_inputs(&mut debits, 5, h(3), &[input(10)]).unwrap();
        index_inputs(&mut debits, 5, h(4), &[input(12), input(13)]).unwrap();
        assert!(index_inputs(&mut debits, 5, h(3), &[input(11)]).is_err());
        assert_eq!(debits.len(), 5);
        debits.sort_unstable();
        mark(&mut rows, &debits, true, point(10, 0));
        assert!(!chosen(&mut rows, 0, 1, h(2)) && !chosen(&mut rows, 1, 1, h(3)));
        mark(&mut rows, &debits, true, point(11, 0));
        assert!(chosen(&mut rows, 0, 1, h(2)));
        assert!(!chosen(&mut rows, 1, 1, h(3)));
        // A first input can also collide with another transfer's later input.
        let mut competing = vec![((h(13), 0), h(3))];
        index_inputs(&mut competing, 3, h(4), &[input(12), input(13)]).unwrap();
        competing.sort_unstable();
        mark(&mut rows, &competing, true, point(13, 0));
        assert!(!chosen(&mut rows, 1, 1, h(3)) && !chosen(&mut rows, 1, 2, h(4)));
    }

    #[test]
    fn historical_projection_needs_the_original_source_after_recovering_the_id_root() {
        let missing = || io::Error::from(ErrorKind::NotFound);
        let group = |id, ids: &[u64]| Group {
            block_hash: h(id),
            accepted_transactions: ids
                .iter()
                .enumerate()
                .map(|(i, n)| AcceptedTxEntry { transaction_id: h(*n), index_within_block: i as u32 + u32::from(id != 10) })
                .collect(),
        };
        let mut groups = vec![group(10, &[1, 2]), group(11, &[3]), group(12, &[3])];
        let root = chained_accepted_id_root(h(9), vec![h(1), h(3)]);
        let bind = |g: &AcceptanceData| {
            if g[1].accepted_transactions.is_empty() && g[2].accepted_transactions.len() == 1 {
                Ok(())
            } else {
                Err(HeaderBindingError::WrongFoldOrder)
            }
        };
        for removed in [1usize, 2] {
            let result = historical(
                &mut groups.clone(),
                h(9),
                root,
                missing(),
                |g| {
                    g[0].accepted_transactions.truncate(1);
                    g[removed].accepted_transactions.clear();
                    Ok(())
                },
                bind,
            );
            assert_eq!(result.is_ok(), removed == 1);
        }
        let full = chained_accepted_id_root(h(9), vec![h(1), h(2), h(3), h(3)]);
        assert!(historical(&mut groups, h(9), full, missing(), |_| panic!(), bind).is_err());
        assert_eq!(
            historical::<()>(&mut groups, h(9), root, missing(), |_| Err(ErrorKind::WouldBlock.into()), |_| panic!())
                .unwrap_err()
                .kind(),
            ErrorKind::WouldBlock
        );
        assert_eq!(
            historical::<()>(&mut groups, h(9), root, missing(), |_| Ok(()), |_| panic!()).unwrap_err().kind(),
            ErrorKind::NotFound
        );
    }
}
