//! Local producer eligibility only. The accepted link has already verified
//! effective order, record bounds and unique IDs across all merge groups.
use kaspa_consensus_core::{
    Hash64,
    acceptance_data::{AcceptedTxEntry, MergesetBlockAcceptanceData},
};
use std::io;

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

/// Both streams are in original body order. No lookup table, later
/// accepting block or transaction from a different origin is needed.
/// A valid child may have rejected one or more of the required spends.
pub(super) fn check(
    close: Hash64,
    required: &[AcceptedTxEntry],
    groups: &[MergesetBlockAcceptanceData],
    mut source_id: impl FnMut(u32) -> Option<Hash64>,
) -> io::Result<()> {
    if required.is_empty()
        || required[0].index_within_block == 0
        || required.windows(2).any(|w| w[0].index_within_block >= w[1].index_within_block)
    {
        return Err(invalid("invalid native EXEC payment locators"));
    }
    let Some((first, rest)) = groups.split_first() else {
        return Err(invalid("missing native EXEC source group"));
    };
    if first.block_hash != close
        || rest.iter().any(|group| group.block_hash == close)
        || first.accepted_transactions.first().is_none_or(|row| row.index_within_block != 0)
    {
        return Err(invalid("native EXEC must be the unique selected parent group"));
    }
    let mut remaining = required;
    let mut previous = None;
    for entry in &first.accepted_transactions {
        let index = entry.index_within_block;
        if previous.is_some_and(|old| old >= index) || source_id(index) != Some(entry.transaction_id) {
            return Err(invalid("native EXEC acceptance differs from source body or order"));
        }
        previous = Some(index);
        if let Some((next, tail)) = remaining.split_first() {
            if next.index_within_block == index {
                if next.transaction_id != entry.transaction_id {
                    return Err(invalid("native EXEC payment ID differs at original index"));
                }
                remaining = tail;
            }
        }
    }
    if !remaining.is_empty() {
        return Err(io::Error::new(io::ErrorKind::WouldBlock, "selected child did not accept the complete native EXEC payment group"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::ErrorKind::{InvalidData, WouldBlock};
    fn h(i: u32) -> Hash64 {
        Hash64::from_u64_word(u64::from(i))
    }
    fn entry(i: u32) -> AcceptedTxEntry {
        AcceptedTxEntry { index_within_block: i, transaction_id: h(10 + i) }
    }
    fn group(origin: u32, members: &[u32]) -> MergesetBlockAcceptanceData {
        MergesetBlockAcceptanceData { block_hash: h(origin), accepted_transactions: members.iter().copied().map(entry).collect() }
    }
    fn inspect(groups: &[MergesetBlockAcceptanceData]) -> Result<(), io::ErrorKind> {
        check(h(1), &[entry(2), entry(4), entry(5)], groups, |index| (index < 7).then(|| h(index + 10))).map_err(|e| e.kind())
    }
    #[test]
    fn exact_payment_ignores_non_members_and_unrelated_rejections() {
        assert_eq!(inspect(&[group(1, &[0, 2, 4, 5]), group(2, &[3])]), Ok(()));
        assert_eq!(inspect(&[group(1, &[0, 1, 2, 3, 4, 5, 6])]), Ok(()));
    }
    #[test]
    fn missing_member_or_same_id_in_a_merge_never_counts() {
        for members in [&[0, 4, 5], &[0, 2, 5], &[0, 2, 4]] {
            assert_eq!(inspect(&[group(1, members)]), Err(WouldBlock));
        }
        assert_eq!(inspect(&[group(1, &[0, 2, 5]), group(2, &[4])]), Err(WouldBlock));
    }
    #[test]
    fn receipt_on_a_replaced_child_cannot_be_reused() {
        assert!(inspect(&[group(1, &[0, 2, 4, 5])]).is_ok());
        assert_eq!(inspect(&[group(1, &[0, 2, 5])]), Err(WouldBlock));
        assert_eq!(inspect(&[group(2, &[0, 2, 4, 5])]), Err(InvalidData));
        assert_eq!(inspect(&[group(1, &[0, 2, 4, 5]), group(1, &[6])]), Err(InvalidData));
    }
    #[test]
    fn invalid_origin_indices_or_id_are_not_treated_as_temporary_nonpayment() {
        for members in [vec![], vec![2, 4, 5], vec![0, 2, 2, 4, 5], vec![0, 4, 2, 5], vec![0, 2, 4, 5, 7]] {
            assert_eq!(inspect(&[group(1, &members)]), Err(InvalidData));
        }
        let mut bad = group(1, &[0, 2, 4, 5]);
        bad.accepted_transactions[2].transaction_id = h(77);
        assert_eq!(inspect(&[bad]), Err(InvalidData));
        for required in [vec![], vec![entry(0)], vec![entry(2), entry(2)], vec![entry(4), entry(2)]] {
            assert_eq!(check(h(1), &required, &[group(1, &[0, 2, 4, 5])], |i| Some(h(10 + i))).unwrap_err().kind(), InvalidData);
        }
    }
}
