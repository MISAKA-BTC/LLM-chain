//! Re-run a complete, authenticated direct-acceptance history. A host
//! supplies the old branch before changing its selected view. No cached
//! transport state, inferred transaction order or head taken from disk.
use super::*;
use kaspa_consensus_core::pq_accounts::native::recovery_fee::transport_v2::{
    is_frame,
    owner::{Enrollment, Grant, Terms},
};

#[derive(Clone, Copy)]
pub(crate) struct RegisteredHistory<'a> {
    pub grant: Grant,
    pub terms: Terms,
    pub keys: &'a [u8],
    pub signatures: &'a [u8],
    pub cancellation: &'a [u8],
    pub payer_nonce: u64,
    pub funding: &'a UtxoCollection,
    pub committee: &'a [(Origin, &'a Transaction)],
}

impl Journal {
    /// Compare only this journal's dedicated namespace. The host's signed
    /// source bounds the scan even if an unrelated branch left stale rows.
    pub(super) fn exact_keys(&self, prefix: &[u8], expected: impl Iterator<Item = Vec<u8>>) -> io::Result<()> {
        self.check_keys(prefix, expected, false)
    }

    // A replay may defer missing copies until after checking every
    // authoritative effect. Duplicate expectations and orphans are fatal.
    pub(super) fn check_keys(&self, prefix: &[u8], expected: impl Iterator<Item = Vec<u8>>, allow_missing: bool) -> io::Result<()> {
        let mut keys = std::collections::HashSet::new();
        for k in expected {
            if !keys.insert(k) {
                return Err(invalid());
            }
        }
        let mut rows = self.db.raw_iterator();
        rows.seek(prefix);
        while let Some(k) = rows.key().filter(|k| k.starts_with(prefix)) {
            if !keys.remove(k) {
                return Err(invalid());
            }
            rows.next();
        }
        rows.status().map_err(io::Error::other)?;
        if !allow_missing && !keys.is_empty() {
            return Err(invalid());
        }
        Ok(())
    }

    pub(super) fn check_funds(&self, expected: &UtxoCollection) -> io::Result<()> {
        let mut count = 0;
        for item in self.funds.iterator() {
            let (point, entry) = item.map_err(|_| invalid())?;
            if expected.get(&point) != Some(entry.as_ref()) {
                return Err(invalid());
            }
            count += 1;
        }
        if count != expected.len() {
            return Err(invalid());
        }
        Ok(())
    }

    pub(super) fn match_row(&self, origin: Origin, previous: Option<Hash64>, effect: &Effect) -> io::Result<()> {
        let expected = encode(origin, previous, effect)?;
        let saved = self.db.get_pinned(row_key(origin.accepting)).map_err(io::Error::other)?.ok_or_else(invalid)?;
        if &saved[..] != expected.as_slice() {
            return Err(invalid());
        }
        Ok(())
    }

    pub(super) fn replay_committee(
        &self,
        source: RegisteredHistory<'_>,
        suffix: &[(Origin, &Transaction)],
        spends: &[(Origin, &Transaction)],
        mut validate: impl FnMut(&State, &UtxoCollection, Origin, &Transaction) -> io::Result<Replayed<Effect>>,
    ) -> io::Result<(Enrollment, State, UtxoCollection, repair::Audit)> {
        let sequence = self.db.latest_sequence_number();
        let prefix = source.committee;
        let head = spends.last().or_else(|| suffix.last()).or_else(|| prefix.last()).map(|(origin, _)| origin.accepting);
        if self.tip()? != head {
            return Err(invalid());
        }
        self.exact_keys(RECORD, prefix.iter().chain(suffix).map(|(o, _)| row_key(o.accepting)))?;
        self.exact_keys(owner::OWNER, suffix.iter().map(|(o, _)| owner::key(o.accepting)))?;
        self.exact_keys(spend::SPEND, spends.iter().map(|(o, _)| spend::key(o.accepting)))?;
        let enrollment = self.match_enrollment(source)?;
        let mut audit = repair::Audit::begin(self, sequence, head, prefix, suffix, spends)?;
        let mut funds = source.funding.clone();
        let mut state = State::new(source.payer_nonce);
        let mut previous = None;
        for &(origin, tx) in prefix {
            if state.successor().is_some() || origin.accepting != origin.carrier || !is_frame(tx) {
                return Err(invalid());
            }
            let effect = validate(&state, &funds, origin, tx)?.at(origin)?;
            check(origin, tx, &effect)?;
            audit.observe(self, origin, tx)?;
            self.match_row(origin, previous, &effect)?;
            effect.apply(&mut state, &mut funds)?;
            if state.freeze().is_some_and(|decision| decision.anchor != source.grant.anchor) {
                return Err(invalid());
            }
            previous = Some(origin.accepting);
        }
        Ok((enrollment, state, funds, audit))
    }

    /// This operation is for detaching the original registration itself.
    /// First detach all owner operations using their fresh replay receipts.
    /// The host serializes staging through commit and retains signed source
    /// materials independently. Never clear a DB or a signing journal here.
    pub fn detach_registration(
        &mut self,
        source: RegisteredHistory<'_>,
        validate: impl FnMut(&State, &UtxoCollection, Origin, &Transaction) -> io::Result<Replayed<Effect>>,
        limit: u64,
    ) -> io::Result<WriteBatch> {
        let (_, _, current, audit) = self.replay_committee(source, &[], &[], validate)?;
        self.check_funds(&current)?;
        audit.finish(self)?;
        let mut batch = WriteBatch::default();
        batch.delete(registration::REGISTRY);
        if !source.committee.is_empty() {
            batch.delete(TIP);
        }
        for &(origin, tx) in source.committee {
            self.remove_original(&mut batch, origin, tx)?;
            batch.delete(row_key(origin.accepting));
            if batch.size_in_bytes() as u64 > limit {
                return Err(invalid());
            }
        }
        self.stage_funds(batch, current, source.funding, limit)
    }

    /// Compare full entries. A reaccepted transaction may have the same
    /// outpoint but a different accepting score. In that case overwrite it.
    pub(super) fn stage_funds(
        &self,
        mut batch: WriteBatch,
        current: UtxoCollection,
        target: &UtxoCollection,
        limit: u64,
    ) -> io::Result<WriteBatch> {
        let mut restore = UtxoCollection::new();
        let mut remove = UtxoCollection::new();
        for (point, original) in target {
            if current.get(point) != Some(original) {
                restore.insert(*point, original.clone());
            }
        }
        for (point, entry) in current {
            if !target.contains_key(&point) {
                remove.insert(point, entry);
            }
        }
        let mut writer = self.funds.clone_with_new_cache(CachePolicy::Empty);
        writer.write_diff_batch(&mut batch, &UtxoDiff::new(restore, remove)).map_err(io::Error::other)?;
        if batch.size_in_bytes() as u64 > limit {
            return Err(invalid());
        }
        Ok(batch)
    }
}
