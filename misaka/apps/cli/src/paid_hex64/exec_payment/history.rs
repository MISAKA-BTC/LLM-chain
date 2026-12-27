//! The chained root commits membership only. The V2 acceptance rows also
//! identify the original block, its order and the full signed hash.
use kaspa_consensus_core::{Hash64, merkle::chained_accepted_id_root};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug)]
pub(super) struct Row {
    pub origin: Hash64,
    pub id: Hash64,
    pub signed: Hash64,
}

/// Check only the immediate selected child's group. No later or merged
/// acceptance can repair a missing payment from the selected close.
pub(super) fn check(
    close: Hash64,
    parent_root: Hash64,
    child_root: Hash64,
    body: &[(Hash64, Hash64)],
    required: &[Hash64],
    rows: impl IntoIterator<Item = Result<Row, &'static str>>,
) -> Result<bool, &'static str> {
    if required.is_empty() || body.is_empty() || close == Hash64::default() {
        return Err("missing paid EXEC source");
    }
    let mut outstanding: HashSet<_> = required.iter().copied().collect();
    if outstanding.len() != required.len() || outstanding.contains(&body[0].0) {
        return Err("duplicate EXEC member or coinbase payment");
    }
    let mut seen = HashSet::new();
    let mut origins = HashSet::new();
    let mut previous = None;
    let mut source = body.iter();
    for (index, row) in rows.into_iter().enumerate() {
        let row = row?;
        if !seen.insert(row.id) || row.origin == Hash64::default() {
            return Err("repeated accepted transaction or missing EXEC origin");
        }
        if previous != Some(row.origin) && !origins.insert(row.origin) {
            return Err("non-contiguous EXEC acceptance origins");
        }
        previous = Some(row.origin);
        if index == 0 && (row.origin != close || (row.id, row.signed) != body[0]) {
            return Err("selected EXEC acceptance does not start with its coinbase");
        }
        if row.origin == close {
            let Some((_, signed)) = source.find(|entry| entry.0 == row.id) else {
                return Err("accepted EXEC transaction absent or out of source order");
            };
            if *signed != row.signed {
                return Err("accepted EXEC transaction has different signed bytes");
            }
            outstanding.remove(&row.id);
        }
    }
    if seen.is_empty() || chained_accepted_id_root(parent_root, seen.into_iter().collect()) != child_root {
        return Err("EXEC acceptance differs from the selected child root");
    }
    Ok(outstanding.is_empty())
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum Head {
    Moved,
    Unavailable,
    Child(Hash64),
}

// A short page may end before the sink. If the page does include the sink
// it must finish exactly at the header committing our selected state.
pub(super) fn first_child(
    close: Hash64,
    state_at: Hash64,
    tip: Hash64,
    detached: bool,
    added: &[Hash64],
    groups: usize,
    first_header: Option<Hash64>,
) -> Result<Head, &'static str> {
    if detached {
        return Ok(Head::Moved);
    }
    if added.len() != groups {
        return Err("inconsistent paid EXEC acceptance page");
    }
    let Some(&child) = added.first() else { return Ok(Head::Unavailable) };
    if first_header != Some(child) || child == Hash64::default() || added.contains(&close) {
        return Err("paid EXEC accepting header is inconsistent");
    }
    if let Some(index) = added.iter().position(|h| *h == tip) {
        if index + 1 != added.len() || index.checked_sub(1).map_or(close, |i| added[i]) != state_at {
            return Err("paid EXEC acceptance differs from the selected state parent");
        }
    } else if state_at == close {
        return Err("immediate paid EXEC child differs from the pinned sink");
    }
    Ok(Head::Child(child))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(n: u8) -> Hash64 {
        Hash64::from_bytes([n; 64])
    }
    fn row(n: u8) -> Row {
        Row { origin: h(1), id: h(n), signed: h(100 + n) }
    }
    fn merged(n: u8) -> Row {
        Row { origin: h(2), ..row(n) }
    }
    fn root(rows: &[Row]) -> Hash64 {
        chained_accepted_id_root(h(3), rows.iter().map(|r| r.id).collect())
    }
    fn inspect(rows: &[Row], child: Hash64) -> Result<bool, &'static str> {
        let body: Vec<_> = (10..=14).map(|n| (h(n), h(100 + n))).collect();
        check(h(1), h(3), child, &body, &[h(11), h(13), h(14)], rows.iter().copied().map(Ok))
    }

    #[test]
    fn exact_batch_allows_an_unrelated_source_rejection_and_other_merge_members() {
        let rows = [row(10), row(11), row(13), row(14), merged(15)];
        assert_eq!(inspect(&rows, root(&rows)), Ok(true));
        assert!(inspect(&rows, h(98)).is_err());
    }
    #[test]
    fn no_credit_for_partial_payment_or_same_id_from_a_merge() {
        let partial = [row(10), row(11), row(12), row(13)];
        assert_eq!(inspect(&partial, root(&partial)), Ok(false));
        let merged = [row(10), row(11), row(13), merged(14)];
        assert_eq!(inspect(&merged, root(&merged)), Ok(false));
    }
    #[test]
    fn equal_id_root_cannot_replace_origin_order_or_signed_hash() {
        let good = [row(10), row(11), row(13), row(14)];
        let wrong = Row { signed: h(88), ..row(11) };
        for bad in [
            [row(10), wrong, row(13), row(14)],
            [row(10), row(13), row(11), row(14)],
            [row(10), merged(11), row(13), row(14)],
            [merged(10), row(11), row(13), row(14)],
        ] {
            assert_eq!(root(&bad), root(&good));
            assert!(inspect(&bad, root(&good)).is_err());
        }
    }
    #[test]
    fn missing_coinbase_duplicate_or_foreign_member_cannot_pass() {
        for rows in [vec![], vec![row(11)], vec![row(10), row(11), row(11)], vec![row(10), row(16)]] {
            assert!(inspect(&rows, root(&rows)).is_err());
        }
    }

    #[test]
    fn a_missing_page_never_certifies_a_payment_or_revokes_a_receipt() {
        assert_eq!(first_child(h(1), h(2), h(3), false, &[], 0, None), Ok(Head::Unavailable));
        assert_eq!(first_child(h(1), h(2), h(3), true, &[h(4)], 1, Some(h(4))), Ok(Head::Moved));
        assert!(first_child(h(1), h(2), h(3), false, &[h(2)], 0, None).is_err());
        assert!(first_child(h(1), h(2), h(3), false, &[h(2)], 1, Some(h(9))).is_err());
    }

    #[test]
    fn page_is_anchored_at_the_immediate_child_and_the_committed_parent_when_visible() {
        assert_eq!(first_child(h(1), h(1), h(2), false, &[h(2)], 1, Some(h(2))), Ok(Head::Child(h(2))));
        assert_eq!(first_child(h(1), h(6), h(7), false, &[h(2), h(3)], 2, Some(h(2))), Ok(Head::Child(h(2))));
        assert_eq!(first_child(h(1), h(2), h(3), false, &[h(2), h(3)], 2, Some(h(2))), Ok(Head::Child(h(2))));
        assert!(first_child(h(1), h(9), h(3), false, &[h(2), h(3)], 2, Some(h(2))).is_err());
        assert!(first_child(h(1), h(1), h(3), false, &[h(2)], 1, Some(h(2))).is_err());
        assert!(first_child(h(1), h(2), h(3), false, &[h(2), h(3), h(4)], 3, Some(h(2))).is_err());
    }
}
