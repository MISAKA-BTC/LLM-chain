//! Offline pre-cut reader. Recover the selected parent's UTXOs before
//! filtering by script. An incomplete native list is never an empty scope.
use super::{PrecutPointV1, UTXOS_UNAVAILABLE, p2pkh_mldsa87_payload};
use crate::{
    muhash::MuHashExtensions,
    tx::{TransactionOutpoint, UtxoEntry},
    utxo::utxo_diff::UtxoDiff,
};
use kaspa_muhash::{MuHash, MuHashScheme};
use std::{borrow::Borrow, collections::HashSet};

const BAD_DIFF: &str = "precut virtual UTXOs disagree with the virtual diff";
const CAPACITY: &str = "precut scope exceeds available workspace";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ScopeTotalsV1 {
    pub native_count: u64,
    pub native_sompi: u128,
    // Coinbase and other scripts need their own authority and review.
    pub other_count: u64,
    pub other_sompi: u128,
}

/// Private fields prevent mixing a checked parent with caller-selected rows.
/// A measurement carries no spend or migration authority.
#[derive(Debug)]
pub struct NativeScopeV1 {
    pub(super) parent: PrecutPointV1,
    pub(super) scheme: MuHashScheme,
    pub(super) rows: Option<Vec<(TransactionOutpoint, UtxoEntry)>>,
    totals: ScopeTotalsV1,
}

impl NativeScopeV1 {
    pub fn totals(&self) -> ScopeTotalsV1 {
        self.totals
    }

    /// None measures only, Some(limit) retains at most that many native rows
    /// for reconciliation. The limit is local and never truncates a result.
    pub fn from_virtual<T: Borrow<UtxoEntry>>(
        parent: PrecutPointV1,
        scheme: MuHashScheme,
        diff: &UtxoDiff,
        virtual_rows: impl IntoIterator<Item = Result<(TransactionOutpoint, T), &'static str>>,
        retain_limit: Option<usize>,
    ) -> Result<Self, &'static str> {
        let mut scope = Self { parent, scheme, rows: retain_limit.map(|_| Vec::new()), totals: ScopeTotalsV1::default() };
        let mut commitment = MuHash::new_with_scheme(scheme);
        let mut include = |point: TransactionOutpoint, entry: &UtxoEntry| -> Result<(), &'static str> {
            if entry.block_daa_score > parent.daa_score {
                return Err("precut output postdates selected parent");
            }
            commitment.add_utxo(&point, entry);
            let totals = &mut scope.totals;
            let (count, amount) = if !entry.is_coinbase && p2pkh_mldsa87_payload(&entry.script_public_key).is_some() {
                if let (Some(rows), Some(limit)) = (&mut scope.rows, retain_limit) {
                    if rows.len() >= limit {
                        return Err(CAPACITY);
                    }
                    rows.try_reserve(1).map_err(|_| CAPACITY)?;
                    rows.push((point, entry.clone()));
                }
                (&mut totals.native_count, &mut totals.native_sompi)
            } else {
                (&mut totals.other_count, &mut totals.other_sompi)
            };
            *count = count.checked_add(1).ok_or(CAPACITY)?;
            *amount = amount.checked_add(u128::from(entry.amount)).ok_or(CAPACITY)?;
            Ok(())
        };

        // Removing and adding the same outpoint is a replacement. Require
        // the exact new row in virtual and restore only the old one below.
        let mut seen = HashSet::new();
        seen.try_reserve(diff.add.len()).map_err(|_| CAPACITY)?;
        for row in virtual_rows {
            let (point, entry) = row.map_err(|_| UTXOS_UNAVAILABLE)?;
            let entry = entry.borrow();
            if let Some(added) = diff.add.get(&point) {
                if added != entry || !seen.insert(point) {
                    return Err(BAD_DIFF);
                }
            } else if diff.remove.contains_key(&point) {
                return Err(BAD_DIFF);
            } else {
                include(point, entry)?;
            }
        }
        if seen.len() != diff.add.len() {
            return Err(BAD_DIFF);
        }
        for (&point, entry) in &diff.remove {
            include(point, entry)?;
        }
        if commitment.finalize() != parent.utxo_commitment {
            return Err("precut full selected UTXO commitment differs");
        }
        Ok(scope)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Hash64,
        mldsa87_primitives::p2pkh_mldsa87_spk,
        tx::{ScriptPublicKey, ScriptVec},
    };

    fn point(i: u32) -> TransactionOutpoint {
        TransactionOutpoint::new(Hash64::from_u64_word(8), i)
    }
    fn entry(amount: u64) -> UtxoEntry {
        UtxoEntry::new(amount, p2pkh_mldsa87_spk(&[5; 64]), 10, false)
    }
    fn parent(scheme: MuHashScheme, rows: &[(TransactionOutpoint, UtxoEntry)]) -> PrecutPointV1 {
        let mut set = MuHash::new_with_scheme(scheme);
        for (p, e) in rows {
            set.add_utxo(p, e);
        }
        PrecutPointV1 { block: Hash64::from_u64_word(77), daa_score: 10, utxo_commitment: set.finalize() }
    }

    #[test]
    fn precut_scope_inverts_virtual_replacements_before_filtering() {
        let reward = UtxoEntry { is_coinbase: true, ..entry(17) };
        let other = UtxoEntry::new(9, ScriptPublicKey::new(0, ScriptVec::from_slice(&[0x51])), 9, false);
        let new = UtxoEntry { block_daa_score: 11, ..entry(73) };
        let prior = [(point(1), entry(11)), (point(2), entry(13)), (point(3), reward.clone()), (point(4), other.clone())];
        let mut diff = UtxoDiff::default();
        diff.remove.extend([prior[0].clone(), prior[2].clone()]);
        diff.add.extend([(point(3), new.clone()), (point(5), entry(55))]);
        let current = [(point(5), entry(55)), (point(4), other), (point(3), new), (point(2), entry(13))];
        for scheme in [MuHashScheme::LegacyV1, MuHashScheme::Shake256V2] {
            let anchor = parent(scheme, &prior);
            let read = |limit| NativeScopeV1::from_virtual(anchor, scheme, &diff, current.iter().cloned().map(Ok), limit);
            let expected = ScopeTotalsV1 { native_count: 2, native_sompi: 24, other_count: 2, other_sompi: 26 };
            let stats = read(None).unwrap();
            assert_eq!(stats.totals(), expected);
            assert!(stats.rows.is_none());
            assert_eq!(read(Some(1)).unwrap_err(), CAPACITY);
            let retained = read(Some(2)).unwrap();
            assert_eq!(retained.totals(), expected);
            let mut native = retained.rows.unwrap();
            native.sort_unstable_by_key(|(p, _)| p.index);
            assert_eq!(native.as_slice(), &prior[..2]);
            for i in 0..current.len() {
                let mut truncated = current.to_vec();
                truncated.remove(i);
                assert!(NativeScopeV1::from_virtual(anchor, scheme, &diff, truncated.into_iter().map(Ok), None).is_err());
            }
            // Also verify missing non-native rows on a straight, zero-diff scan.
            assert!(
                NativeScopeV1::from_virtual(anchor, scheme, &UtxoDiff::default(), prior[..2].iter().cloned().map(Ok), Some(2))
                    .is_err()
            );
        }
    }

    #[test]
    fn precut_scope_rejects_bad_diffs_and_partial_reads_even_when_parent_would_match() {
        let scheme = MuHashScheme::Shake256V2;
        let anchor = parent(scheme, &[(point(1), entry(10))]);
        let mut diff = UtxoDiff::default();
        diff.add.insert(point(2), entry(20));
        diff.remove.insert(point(1), entry(10));
        let read = |rows: Vec<Result<(TransactionOutpoint, UtxoEntry), &'static str>>| {
            NativeScopeV1::from_virtual(anchor, scheme, &diff, rows, None)
        };
        let add = Ok((point(2), entry(20)));
        assert_eq!(read(vec![add.clone(), Err("iterator failed")]).unwrap_err(), UTXOS_UNAVAILABLE);
        assert_eq!(read(vec![]).unwrap_err(), BAD_DIFF);
        assert_eq!(read(vec![add.clone(), add.clone()]).unwrap_err(), BAD_DIFF);
        assert_eq!(read(vec![Ok((point(2), entry(21)))]).unwrap_err(), BAD_DIFF);
        assert_eq!(read(vec![add, Ok((point(1), entry(10)))]).unwrap_err(), BAD_DIFF);
        let intact = [(point(1), entry(10))];
        assert!(
            NativeScopeV1::from_virtual(anchor, MuHashScheme::LegacyV1, &UtxoDiff::default(), intact.into_iter().map(Ok), None)
                .is_err()
        );
        let later = [(point(9), UtxoEntry { block_daa_score: 11, ..entry(1) })];
        assert!(
            NativeScopeV1::from_virtual(parent(scheme, &later), scheme, &UtxoDiff::default(), later.into_iter().map(Ok), None)
                .is_err()
        );
    }
}
