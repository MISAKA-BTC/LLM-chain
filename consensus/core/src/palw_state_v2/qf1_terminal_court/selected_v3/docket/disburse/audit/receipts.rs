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
}
