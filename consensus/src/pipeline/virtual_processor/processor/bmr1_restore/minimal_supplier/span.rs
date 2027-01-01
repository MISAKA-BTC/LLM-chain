//! Fixed-size projection of an authenticated segment. Traverse newest
//! first to avoid gathering a forward path. Keep even a create-then-spend
//! pair with empty endpoints: both physical anchors must show absence.
use super::*;
#[path = "replay.rs"]
mod replay;
use kaspa_consensus_core::header::Header;

pub(in super::super::super) type Coins<const N: usize> = [Option<UtxoEntry>; N];

pub(in super::super::super) struct Keys<'a, const N: usize> {
    pub points: [TransactionOutpoint; N],
    // A one-output transaction cannot materialize a second output.
    pub unique_outputs: &'a [Hash64],
}

impl<const N: usize> Keys<'_, N> {
    pub fn record(&self, rows: &mut Coins<N>, point: TransactionOutpoint, coin: impl FnOnce() -> UtxoEntry) -> Result<(), StoreError> {
        if point.index != 0 && self.unique_outputs.contains(&point.transaction_id) {
            return Err(StoreError::DataInconsistency("supplier transfer has an unexpected output".into()));
        }
        if let Some(i) = self.points.iter().position(|p| *p == point)
            && rows[i].replace(coin()).is_some()
        {
            return Err(StoreError::DataInconsistency("duplicate supplier outpoint in one table or delta".into()));
        }
        Ok(())
    }
}

struct Change<const N: usize> {
    before: Coins<N>,
    after: Coins<N>,
}

impl<const N: usize> Change<N> {
    fn empty() -> Self {
        Self { before: [const { None }; N], after: [const { None }; N] }
    }
}

pub(super) struct Span<const N: usize> {
    seen: [bool; N],
    net: Change<N>,
}

impl<const N: usize> Span<N> {
    fn empty() -> Self {
        Self { seen: [false; N], net: Change::empty() }
    }

    fn prepend(mut self, mut earlier: Change<N>) -> io::Result<Self> {
        for i in 0..N {
            if earlier.before[i].is_none() && earlier.after[i].is_none() {
                continue;
            }
            if self.seen[i] {
                if earlier.after[i] != self.net.before[i] {
                    return Err(invalid("supplier history does not join at the same physical coin"));
                }
            } else {
                self.seen[i] = true;
                self.net.after[i] = earlier.after[i].take();
            }
            self.net.before[i] = earlier.before[i].take();
        }
        Ok(self)
    }

    pub fn open(self, mut table: Coins<N>, reverse: bool) -> io::Result<Coins<N>> {
        let Change { before, after } = self.net;
        let (source, mut target) = if reverse { (after, before) } else { (before, after) };
        for i in 0..N {
            if self.seen[i] {
                if table[i] != source[i] {
                    return Err(invalid("supplier history differs from the complete boundary table"));
                }
                table[i] = target[i].take();
            }
        }
        Ok(table)
    }
}

// No incumbent or staged table may stand in for an earlier coin on
// import. Consume only a complete projection of the selected child.
pub(super) fn replay_pair(
    vp: &VirtualStateProcessor,
    edge: Edge,
    link: Gc2AcceptedLink,
    daa: u64,
    limit: u32,
    guard: &impl Fn() -> io::Result<()>,
) -> io::Result<Option<[Option<u64>; 2]>> {
    let parent = vp.headers_store.get_header(link.parent()).map_err(reader_store_io_error)?;
    let child = vp.headers_store.get_header(link.block()).map_err(reader_store_io_error)?;
    check_history_header_v1(&parent, link.parent())?;
    check_history_header_v1(&child, link.block())?;
    if child.daa_score != daa || parent.daa_score > daa || parent.blue_score >= child.blue_score {
        return Err(invalid("supplier import differs from its accepting edge"));
    }
    if vp.native_redemption_params_v33.isolated_gc2_profile_at(parent.daa_score).is_none_or(|p| p.id() != link.profile())
        || vp.utxo_commitment_scheme_at(parent.daa_score) != vp.utxo_commitment_scheme_at(daa)
    {
        return Ok(None);
    }
    let keys = Keys { points: watch(edge), unique_outputs: &edge.legs.map(|leg| leg.id) };
    if keys.points.iter().enumerate().any(|(i, key)| keys.points[..i].contains(key)) {
        return Err(invalid("duplicate supplier outpoint on an imported edge"));
    }
    let change = replay::project(vp, &keys, None, &parent, &child, link, limit, guard)?;
    finish_import(edge, daa, change)
}

fn finish_import(edge: Edge, daa: u64, change: Option<Change<4>>) -> io::Result<Option<[Option<u64>; 2]>> {
    let Some(change) = change else { return Ok(None) };
    let seen = bind(edge, daa, true, change.before)?;
    finish_snapshot(bind(seen, daa, false, change.after)?, daa)
}

// Reopen the authenticated delta first. If that exact row is absent,
// replay the existing accepted bodies without recursively opening tables.
// An incomplete reconstruction keeps the original missing-row hold.
pub(super) fn walk<const N: usize>(
    vp: &VirtualStateProcessor,
    keys: &Keys<'_, N>,
    served: &DbUtxoSetStore,
    profile: kaspa_consensus_core::palw_gc2::profile::Gc2Profile,
    low: &Header,
    high: Arc<Header>,
    limit: u32,
    guard: impl Fn() -> io::Result<()>,
) -> io::Result<Option<Span<N>>> {
    follow(low, high, limit, |high| {
        if !profile.active_at(high.daa_score) {
            return Ok(None);
        }
        guard()?;
        let link = vp.gc2_accepted_link_inner_checked_v1(high.hash)?;
        let parent = vp.headers_store.get_header(link.parent()).map_err(reader_store_io_error)?;
        check_history_header_v1(&parent, link.parent())?;
        if link.profile() != profile.id() || link.block() != high.hash {
            return Err(invalid("supplier history left its accepted profile or order"));
        }
        // A remapping validates the new multiset owner but does not fold
        // this archive into the old mapping. It cannot attest these rows.
        if vp.utxo_commitment_scheme_at(parent.daa_score) != vp.utxo_commitment_scheme_at(high.daa_score) {
            return Ok(None);
        }
        let change = vp
            .reopen_debits_v3(
                link,
                high.daa_score,
                None,
                Change::empty(),
                |delta, removed, point, coin| keys.record(if removed { &mut delta.before } else { &mut delta.after }, point, || coin),
                Ok,
            )
            .or_else(|error| {
                if !missing_delta(&error, high.hash) {
                    return Err(error);
                }
                replay::project(vp, keys, Some(served), &parent, high, link, limit, &guard)?.ok_or(error)
            })?;
        Ok(Some((parent, change)))
    })
}

fn follow<const N: usize>(
    low: &Header,
    mut high: Arc<Header>,
    limit: u32,
    mut read: impl FnMut(&Header) -> io::Result<Option<(Arc<Header>, Change<N>)>>,
) -> io::Result<Option<Span<N>>> {
    if limit == 0 {
        return Err(invalid("zero supplier history work budget"));
    }
    let mut span = Span::empty();
    let mut left = limit;
    while high.hash != low.hash {
        if high.blue_score <= low.blue_score {
            return Ok(None);
        }
        let Some((parent, change)) = read(&high)? else { return Ok(None) };
        if parent.blue_score >= high.blue_score || parent.daa_score > high.daa_score {
            return Err(invalid("supplier history did not descend"));
        }
        span = span.prepend(change)?;
        high = parent;
        left -= 1;
        if left == 0 {
            std::thread::yield_now();
            left = limit;
        }
    }
    Ok(Some(span))
}

#[cfg(test)]
mod tests {
    use super::super::super::tests::{coin, h, paid_edge};
    use super::*;

    #[test]
    fn supplier_span_stops_at_another_gap_or_a_different_equal_score_branch() {
        let header = |id, blue| {
            let mut header = Header::from_precomputed_hash(h(id), vec![h(10)]);
            header.blue_score = blue;
            Arc::new(header)
        };
        let low = header(1, 1);
        let mut reads = 0;
        let result = follow::<1>(&low, header(3, 3), 1, |row| {
            reads += 1;
            if row.hash == h(3) {
                return Ok(Some((header(2, 2), Change::empty())));
            }
            Err(reader_store_io_error(StoreError::KeyNotFound(DbKey::new(&[DatabaseStorePrefixes::UtxoDiffs as u8], row.hash))))
        });
        assert!(missing_delta(&result.err().unwrap(), h(2)));
        assert_eq!(reads, 2);
        let other = follow::<1>(&low, header(2, 2), 1, |_| Ok(Some((header(9, 1), Change::empty()))));
        assert!(other.unwrap().is_none());
        assert!(follow::<1>(&low, header(2, 2), 1, |_| Ok(Some((header(8, 2), Change::empty())))).is_err());
        assert!(follow::<1>(&low, header(2, 2), 1, |_| Ok(Some((low.clone(), Change::empty())))).unwrap().is_some());
    }

    #[test]
    fn supplier_gap_joins_earlier_funding_and_later_spends_across_quiet_edges() {
        let edge = paid_edge();
        let mut prefix = Span::<4>::empty();
        let mut suffix = Span::<4>::empty();
        for i in [1, 0] {
            let mut grant = Change::empty();
            grant.after[i] = Some(coin(14, 8));
            prefix = prefix.prepend(grant).unwrap().prepend(Change::empty()).unwrap();
            let mut paid = Change::empty();
            paid.before[2 + i] = Some(coin(11, 15));
            suffix = suffix.prepend(paid).unwrap().prepend(Change::empty()).unwrap();
        }
        let absent = || [const { None }; 4];
        let before = prefix.open(absent(), false).unwrap();
        let after = suffix.open(absent(), true).unwrap();
        let seen = bind(edge, 15, true, before).unwrap();
        assert_eq!(bind(seen, 15, false, after).unwrap().finish(15).unwrap(), [Some(8); 2]);
    }

    fn one(before: Option<UtxoEntry>, after: Option<UtxoEntry>) -> Change<1> {
        Change { before: [before], after: [after] }
    }

    #[test]
    fn supplier_span_keeps_empty_endpoints_and_checks_exact_intermediate_coins() {
        let spent = || Span::empty().prepend(one(Some(coin(14, 8)), None)).unwrap();
        for wrong in [None, Some(coin(13, 8)), Some(coin(14, 9)), Some(UtxoEntry { is_coinbase: true, ..coin(14, 8) })] {
            assert!(spent().prepend(one(Some(coin(14, 7)), wrong)).is_err());
        }
        let transient = || spent().prepend(Change::empty()).unwrap().prepend(one(None, Some(coin(14, 8)))).unwrap();
        for reverse in [true, false] {
            assert!(transient().open([Some(coin(14, 8))], reverse).is_err());
            assert_eq!(transient().open([None], reverse).unwrap(), [None]);
        }
    }

    #[test]
    fn supplier_span_replacement_requires_the_same_anchor_in_each_direction() {
        let replay = || {
            Span::empty()
                .prepend(one(Some(coin(14, 8)), Some(coin(14, 10))))
                .unwrap()
                .prepend(one(Some(coin(14, 6)), Some(coin(14, 8))))
                .unwrap()
        };
        for (from, to, reverse) in [(6, 10, false), (10, 6, true)] {
            assert_eq!(replay().open([Some(coin(14, from))], reverse).unwrap(), [Some(coin(14, to))]);
            assert!(replay().open([Some(coin(14, to))], reverse).is_err());
            assert!(replay().open([None], reverse).is_err());
        }
    }

    #[test]
    fn supplier_span_rejects_duplicate_or_extra_outputs_in_retained_rows() {
        let point = TransactionOutpoint::new(h(9), 0);
        let keys = Keys { points: [point], unique_outputs: &[h(9)] };
        let mut rows = [None];
        keys.record(&mut rows, TransactionOutpoint::new(h(8), 1), || panic!("unrelated coin retained")).unwrap();
        keys.record(&mut rows, point, || coin(11, 15)).unwrap();
        assert!(keys.record(&mut rows, point, || coin(11, 15)).is_err());
        assert!(keys.record(&mut rows, TransactionOutpoint::new(h(9), 1), || coin(11, 15)).is_err());
    }
}
