//! Reopen the actual First and the actual release once per source during
//! the existing selected reverse walk. A release with no refund or judgment
//! has no payout leg at all. Its retained custody obligations still matter.
use super::*;
use upload::ServiceIds;

#[derive(Default)]
pub(super) struct Receipts(BTreeMap<Hash64, ServiceIds>);

impl Receipts {
    pub(super) fn register(&mut self, source: Hash64, ids: ServiceIds) -> io::Result<()> {
        if self.0.insert(source, ids).is_some() {
            return Err(invalid());
        }
        Ok(())
    }

    // A slot number is reusable, its provider account is not. At a
    // successor First the previous release must already be in the parent
    // and still be outstanding in this reverse walk. This also covers
    // quiet releases, equal clocks and a release with no payout leg.
    fn check_predecessor(&self, before: Option<&Book>, after: &Book, balances: &Accounts, entry: &upload::Entry) -> io::Result<()> {
        let s = &entry.start;
        if after.latest_generation(s.case)? != s.generation {
            return Err(invalid());
        }
        let Some((parent, old)) = before.and_then(|b| Some((b, b.slots.get(&s.slot)?))) else {
            return if s.generation == 1 { Ok(()) } else { Err(invalid()) };
        };
        let release = parent.releases.get(&old.case).ok_or_else(invalid)?;
        if parent.latest_generation(old.case)? != old.generation
            || old.generation.checked_add(1) != Some(s.generation)
            || entry.origin.ms / 1000 <= old.first_second
            || release.slot != s.slot
            || release.generation != old.generation
            || old.released != Some(release.accepted.block)
            || release.accepted.block == entry.origin.block
            || release.accepted.ms > entry.origin.ms
            || release.source == s.source
            || after.releases.get(&old.case) != Some(release)
            || parent.entries.get(&old.case) != after.entries.get(&old.case)
            || self.0.get(&release.source) != Some(&parent.service_ids(old.case)?)
            || balances.get(&release.source).is_none_or(|b| b.refund.is_none() || b.storage != release.fees.storage)
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub(super) fn rewind(&mut self, block: Hash64, before: Option<&Book>, after: &Book, balances: &Accounts) -> io::Result<()> {
        if before.is_some_and(|b| b.scope != after.scope || b.times.claim != after.times.claim)
            || after.entries.len() != balances.len()
        {
            return Err(invalid());
        }
        for (&case, e) in &after.entries {
            let first = before.is_none_or(|b| !b.entries.contains_key(&case));
            let release = after.releases.get(&case).filter(|_| before.is_none_or(|b| !b.releases.contains_key(&case)));
            if !first && release.is_none() {
                continue;
            }
            if first {
                self.check_predecessor(before, after, balances, e)?;
            }
            let source = e.start.source;
            let pending = self.0.get_mut(&source).ok_or_else(invalid)?;
            let actual = after.service_ids(case)?;
            if pending.deposit != actual.deposit
                || first && e.origin.block != block
                || release.is_some_and(|r| r.accepted.block != block)
                || balances.get(&source) != Some(&ServiceBalance::derive(after, case)?)
            {
                return Err(invalid());
            }
            if release.is_some() {
                if pending.terminal.is_none() || actual.terminal != pending.terminal {
                    return Err(invalid());
                }
                pending.terminal = None;
            }
            if first {
                if pending.terminal.is_some() {
                    return Err(invalid());
                }
                self.0.remove(&source);
            }
        }
        Ok(())
    }

    pub(super) fn finish(self) -> io::Result<()> {
        if !self.0.is_empty() {
            return Err(invalid());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_release_must_reopen_its_provider_split_even_if_the_payer_and_total_match() {
        let h = Hash64::from_u64_word;
        let (first, part) = court::upload::test_filing_prefix();
        let mut end = first.clone();
        let at = Position { block: h(700), group: u32::MAX, order: u32::MAX, ms: part.accepted.ms + 1 };
        end.sweep(at, &BTreeMap::from([(part.case, BTreeSet::new())])).unwrap();
        let opened = first.entries[&part.case].origin.block;
        let key = first.entries[&part.case].start.source;
        let start = money::derive(&first).unwrap();
        let closing = money::derive(&end).unwrap();
        let setup = || {
            let mut r = Receipts::default();
            r.register(key, end.service_ids(part.case).unwrap()).unwrap();
            r
        };
        let mut valid = setup();
        valid.rewind(at.block, Some(&first), &end, &closing).unwrap();
        valid.rewind(opened, None, &first, &start).unwrap();
        valid.finish().unwrap();
        let mut skip = setup();
        assert!(skip.rewind(opened, None, &first, &start).is_err());
        assert!(setup().rewind(h(701), Some(&first), &end, &closing).is_err());
        let mut changed = closing.clone();
        let shares = &mut changed.get_mut(&key).unwrap().storage;
        let amount = shares.values().copied().sum::<u64>();
        assert!(amount > 0);
        shares.clear();
        shares.insert(h(999), amount);
        assert!(setup().rewind(at.block, Some(&first), &end, &changed).is_err());
        let mut different = end.clone();
        different.entries.get_mut(&part.case).unwrap().start.refund = h(991);
        different.releases.get_mut(&part.case).unwrap().refund = h(991);
        let other = money::derive(&different).unwrap();
        assert!(setup().rewind(at.block, Some(&first), &different, &other).is_err());
        let mut repeated = setup();
        repeated.rewind(at.block, Some(&first), &end, &closing).unwrap();
        assert!(repeated.rewind(at.block, Some(&first), &end, &closing).is_err());
    }

    #[test]
    fn reused_first_reopens_the_previous_generation_provider_reserve_on_the_parent() {
        let h = Hash64::from_u64_word;
        let (parent, next, last) = court::upload::test_reused_slot();
        let old = &parent.entries[&last.case];
        let block = next.entries[&next.slots[&0].case].origin.block;
        let balances = money::derive(&next).unwrap();
        let setup = || {
            let mut receipts = Receipts::default();
            for (&case, e) in &next.entries {
                receipts.register(e.start.source, next.service_ids(case).unwrap()).unwrap();
            }
            receipts
        };
        let mut valid = setup();
        valid.rewind(block, Some(&parent), &next, &balances).unwrap();
        assert_eq!(valid.0.len(), 1);
        assert_eq!(valid.0[&old.start.source], parent.service_ids(last.case).unwrap());
        let mut changed = balances.clone();
        let shares = &mut changed.get_mut(&old.start.source).unwrap().storage;
        let held = shares.remove(&h(31)).unwrap();
        shares.insert(h(56), held);
        assert!(setup().rewind(block, Some(&parent), &next, &changed).is_err());
        let mut early = parent.clone();
        early.slots.get_mut(&0).unwrap().released = None;
        assert!(setup().rewind(block, Some(&early), &next, &balances).is_err());
        let mut detached = setup();
        detached.0.get_mut(&old.start.source).unwrap().terminal = None;
        assert!(detached.rewind(block, Some(&parent), &next, &balances).is_err());
    }
}
