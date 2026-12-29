//! One direct, private selected history. The writer owns the sole DB handle.
//! A committed registration or effect is its own recovery cursor. Future
//! operations and proposed batches never count as an observed owner state.
use super::super::{DB, SpendSwitch, WriteBatch, registration};
use super::*;
use kaspa_consensus_core::pq_accounts::native::recovery_fee::{isolated_carrier, transport_v2::State};
use std::sync::Arc;

pub(crate) struct Writer {
    journal: Journal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Update {
    /// Only with a pre-freeze grant and empty selected suffix.
    Enroll,
    Resume,
    /// A stale retry cannot detach another row.
    Undo(Hash64),
}

pub(crate) enum Outcome {
    // The host must reacquire the selected guard and replay after every page.
    Stored,
    // Read-back after the final permitted write found another batch.
    Pending,
    Waiting(State),
    Ready(Observation),
}

enum Page {
    Commit(WriteBatch),
    Return(Outcome),
}

// Enrollment pins the complete private funding view. Later top-ups are
// not inferred from a wallet. Require at least one currently available
// sponsor coin, without mistaking the successor's separate inventory for
// a fee authorization. Each actual debit still checks all native locks,
// fresh maturity, per-operation cost and the signed maximum.
fn payer_coin(coin: &UtxoEntry, payer: Hash64, at: u64, maturity: u64) -> bool {
    use kaspa_consensus_core::{constants::MAX_SOMPI, mldsa87_primitives::p2pkh_mldsa87_payload};
    (1..=MAX_SOMPI).contains(&coin.amount)
        && p2pkh_mldsa87_payload(&coin.script_public_key) == Some(payer)
        && at.checked_sub(coin.block_daa_score).is_some_and(|age| !coin.is_coinbase || age >= maturity)
}

impl Replay<'_> {
    pub(super) fn check_branch(&self, params: &Params) -> io::Result<()> {
        let base = self.base;
        base.check(params)?;
        let initial = base.native.last_point().ok_or_else(missing)?;
        let registration = self.registration;
        let grant = registration.grant;
        if grant.anchor != initial.block
            || base.daa != initial.daa_score
            || base.daa < params.pq_activation_daa_score
            || params.native_pq_launch().is_none_or(|rules| rules.activation_daa > base.daa || rules.validate_pins().is_err())
        {
            return Err(invalid());
        }
        let owner = registration.terms.account.owner;
        let terms = registration.terms;
        let policy = self.initial_policy;
        let payer = policy.payer;
        if terms.network != palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash))
            || terms.network != payer.network
            || terms.genesis != payer.genesis
            || terms.plan != policy.enrolled
            || terms.plan != payer.plan
            || terms.successor_policy != policy.plan.successor_policy
            || policy.restrictions()? != policy.plan.restrictions
            || payer.account != payer.pre_enrolled
            || payer.next_nonce != registration.payer_nonce
            || base.payer_account(payer.account.owner)? != Some(payer.account)
            || base.active_successor(owner)?.is_some()
            || owner::payment_id(policy, grant.consent)? != grant.payment
        {
            return Err(invalid());
        }
        let row = base.owner_registration(owner, grant.anchor)?.ok_or_else(missing)?;
        if row.consent != grant.consent
            || row.initial_nonce != grant.initial_nonce
            || row.payment != grant.payment
            || !row.active
            || !row.dependencies_healthy
            || !row.payer_healthy
            || !row.recovery_healthy
            || !row.cancellation_healthy
            || base.payer_account(owner)? != Some(registration.terms.account)
            || registration.funding.iter().any(|(point, coin)| base.ordinary.get(point) != Some(coin))
        {
            return Err(invalid());
        }
        let mut parent = initial.block;
        let mut daa = initial.daa_score;
        let mut index = 0;
        let mut opened = false;
        let mut seen = BTreeMap::from([(parent, daa)]);
        for link in self.branch {
            let prefix = link.selected;
            let header = link.header;
            prefix.check(params)?;
            if prefix.parent() != parent
                || prefix.daa != header.daa_score
                || header.daa_score < daa
                || prefix.native.last_point().is_none_or(|p| p.daa_score != daa)
                || (parent == initial.block && prefix.native.state_root() != base.native.state_root())
                || !header.direct_parents().contains(&parent)
                || hashing::header::hash(header) != header.hash
                || PalwCommittedOpeningV2::of(prefix.native, params).ok_or_else(missing)?.committed_root() != header.palw_state_root
                || !link.body.first().is_some_and(Transaction::is_coinbase)
            {
                return Err(invalid());
            }
            for (anchor, row) in prefix.anchors {
                if seen.get(anchor) != Some(&row.1) || self.current.anchors.get(anchor) != Some(row) {
                    return Err(invalid());
                }
            }
            if let Some(opening) = &self.opening
                && opening.header.hash == header.hash
            {
                if index != registration.committee.len() || !std::ptr::eq(opening.selected, prefix) {
                    return Err(invalid());
                }
                opened = true;
            }
            let mut paid = false;
            for (slot, tx) in link.body.iter().enumerate().skip(1) {
                let Some(kind) = isolated_carrier(tx) else { continue };
                if paid || !kind.uses_v2_funds() {
                    return Err(invalid());
                }
                let source = self.originals.get(index).ok_or_else(missing)?;
                if self.opening.as_ref().is_some_and(|opening| {
                    opening.header.hash == header.hash
                        && (opening.window != source.window
                            || opening.reserved != source.reserved
                            || !std::ptr::eq(opening.policy, source.policy))
                }) || owner::payment_id(source.policy, grant.consent)? != grant.payment
                    || !std::ptr::eq(source.selected, prefix)
                    || !std::ptr::eq(source.body, link.body)
                    || source.at.accepting != header.hash
                    || source.body_index != slot
                    || source.decision.is_some() != (index < registration.committee.len())
                    || (source.decision.is_none() && !opened)
                {
                    return Err(invalid());
                }
                index += 1;
                paid = true;
            }
            // A quiet block must not hide a paid row behind a different body.
            if !paid {
                check_body_root(params.crescendo_activation.is_active(header.daa_score), header, link.body)?;
            }
            parent = header.hash;
            daa = header.daa_score;
            if seen.insert(parent, daa).is_some() {
                return Err(invalid());
            }
        }
        if parent != self.tip.hash
            || daa != self.tip.daa_score
            || index != self.originals.len()
            || opened != self.opening.is_some()
            || self.current.anchors.iter().any(|(block, row)| seen.get(block) != Some(&row.1))
            || (self.branch.is_empty() && self.current.native.state_root() != base.native.state_root())
        {
            return Err(invalid());
        }
        Ok(())
    }
}

fn cursor(tip: Option<Hash64>, history: impl ExactSizeIterator<Item = Hash64>, update: Update) -> io::Result<usize> {
    if let Update::Undo(expected) = update {
        let count = history.len();
        if tip != Some(expected) || history.last() != Some(expected) {
            return Err(missing());
        }
        // The entire retired history must be pinned, including its last row.
        return Ok(count);
    }
    let Some(tip) = tip else { return Ok(0) };
    history.enumerate().find_map(|(i, id)| (id == tip).then_some(i + 1)).ok_or_else(|| {
        io::Error::new(io::ErrorKind::WouldBlock, "pin the retained branch and reverse its last isolated operation first")
    })
}

impl Writer {
    /// A routing hint only. step() re-authenticates the complete prefix.
    pub(crate) fn paid_tip(&self) -> io::Result<Option<Hash64>> {
        self.journal.tip()
    }

    pub(crate) fn require_vacant_origin(&self) -> io::Result<()> {
        let mut rows = self.journal.db.raw_iterator();
        rows.seek_to_first();
        rows.status().map_err(io::Error::other)?;
        if rows.key().is_some() {
            return Err(invalid());
        }
        Ok(())
    }

    pub(crate) fn open(private_db: Arc<DB>) -> io::Result<Self> {
        // Move the DB into a new allocation. This also invalidates any old
        // Weak handle. The DB's own writer lock excludes other processes.
        let db = Arc::try_unwrap(private_db).map_err(|_| missing())?;
        {
            let mut rows = db.raw_iterator();
            // Bytewise order makes the prefix a single interval. Never write
            // even the first enrollment alongside any other store.
            rows.seek_to_first();
            if rows.key().is_some_and(|k| !k.starts_with(b"isolated/PQ02/")) {
                return Err(invalid());
            }
            rows.status().map_err(io::Error::other)?;
            rows.seek_to_last();
            if rows.key().is_some_and(|k| !k.starts_with(b"isolated/PQ02/")) {
                return Err(invalid());
            }
            rows.status().map_err(io::Error::other)?;
        }
        Ok(Self { journal: Journal::new(Arc::new(db)) })
    }

    pub(crate) fn step(
        &mut self,
        params: &Params,
        validator: &TransactionValidator,
        source: &Replay<'_>,
        update: Update,
        limit: u64,
        allow_write: bool,
        mut guard: impl FnMut() -> io::Result<()>,
        commit: impl FnOnce(&DB, WriteBatch) -> io::Result<()>,
    ) -> io::Result<Outcome> {
        let journal = &mut self.journal;
        let db = journal.db.clone();
        let page = guarded_read(
            || {
                guard()?;
                Ok(db.latest_sequence_number())
            },
            || {
                source.validate(params)?;
                journal.page(params, validator, source, update, limit)
            },
        );
        let batch = match page {
            Ok(Page::Return(outcome)) => return Ok(outcome),
            Ok(Page::Commit(batch)) => batch,
            Err(e) => match journal.repair_originals(&e, limit) {
                Ok(repair) => repair,
                Err(_) => return Err(e),
            },
        };
        if batch.size_in_bytes() as u64 > limit {
            return Err(missing());
        }
        guard()?;
        if !allow_write {
            return Ok(Outcome::Pending);
        }
        // The immutable private selection is still pinned by the caller.
        // Enter the native publication guard only for the synchronous write.
        commit(&journal.db, batch)?;
        Ok(Outcome::Stored)
    }
}

impl Journal {
    fn page(
        &mut self,
        params: &Params,
        validator: &TransactionValidator,
        input: &Replay<'_>,
        update: Update,
        limit: u64,
    ) -> io::Result<Page> {
        let mut registration = input.registration;
        if update == Update::Enroll {
            if !input.branch.is_empty() || !registration.committee.is_empty() || !input.originals.is_empty() {
                return Err(invalid());
            }
            if self.db.get_pinned(registration::REGISTRY).map_err(io::Error::other)?.is_none() {
                let mut keys = self.db.raw_iterator();
                keys.seek_to_first();
                if keys.key().is_some() {
                    return Err(invalid());
                }
                keys.status().map_err(io::Error::other)?;
                drop(keys);
                let payer = input.initial_policy.payer;
                if payer.max_inputs == 0
                    || payer.max_fee == 0
                    || payer.next_nonce == u64::MAX
                    || !registration
                        .funding
                        .values()
                        .any(|coin| payer_coin(coin, payer.account.owner, input.base.daa, params.coinbase_maturity()))
                {
                    return Err(missing());
                }
                let batch = self.register_owner(
                    registration.grant,
                    registration.terms,
                    registration.keys,
                    registration.signatures,
                    registration.cancellation,
                    limit,
                )?;
                return self.stage_funds(batch, UtxoCollection::new(), registration.funding, limit).map(Page::Commit);
            }
        }
        let n = cursor(self.tip()?, input.originals.iter().map(|o| o.at.accepting), update)?;
        let undo = matches!(update, Update::Undo(_));
        let votes = registration.committee;
        if n > votes.len() || (n == votes.len() && !undo && input.opening.is_some()) {
            return self.owner_page(params, validator, input, n, undo, limit);
        }

        registration.committee = &votes[..n];
        let mut offset = 0;
        let (_, state, coins, audit) = self.replay_committee(registration, &[], &[], |state, coins, at, tx| {
            let row = input.originals.get(offset).ok_or_else(missing)?;
            offset += 1;
            row.view(params, validator, |v| v.committee(at, tx, state, coins, row.decision.ok_or_else(missing)?))
        })?;
        self.check_funds(&coins)?;
        audit.finish(self)?;
        if undo {
            let &(at, tx) = registration.committee.last().ok_or_else(invalid)?;
            // The exact serialized effect, original transaction and prior
            // link have just matched this fresh replay under the same lock.
            let (_, effect) = self.record(at.accepting)?;
            return self.detach(at, tx, &effect, limit).map(Page::Commit);
        }
        if let Some(&(at, tx)) = votes.get(n) {
            let row = &input.originals[n];
            let effect =
                row.view(params, validator, |v| v.committee(at, tx, &state, &coins, row.decision.ok_or_else(missing)?))?.at(at)?;
            if effect.accepted_state().freeze().is_some_and(|d| d.anchor != registration.grant.anchor) {
                return Err(invalid());
            }
            return self.attach(at, tx, &state, &effect, limit).map(Page::Commit);
        }
        Ok(Page::Return(Outcome::Waiting(state.expired_at(input.tip.daa_score))))
    }

    fn owner_page(
        &mut self,
        params: &Params,
        validator: &TransactionValidator,
        input: &Replay<'_>,
        n: usize,
        undo: bool,
        limit: u64,
    ) -> io::Result<Page> {
        let suffix = n.checked_sub(input.registration.committee.len()).ok_or_else(invalid)?;
        let owners = suffix.min(input.owners.len());
        let spends = suffix - owners;
        let owner_rows = &input.owners[..owners];
        let spend_rows = input.spends.get(..spends).ok_or_else(invalid)?;
        let append_spend = !undo && owners == input.owners.len() && spends < input.spends.len();
        let change = if undo && spends > 0 {
            Some(SpendSwitch { keep: spends - 1, replacement: &[], limit })
        } else if append_spend {
            Some(SpendSwitch { keep: spends, replacement: &input.spends[spends..spends + 1], limit })
        } else {
            None
        };
        let tip = input.tip;
        let current = input.current;
        let index = Cell::new(0usize);
        let next = |at: Origin, committee: bool| {
            let i = index.get();
            let row = input.originals.get(i).ok_or_else(missing)?;
            if row.at != at || row.decision.is_some() != committee {
                return Err(invalid());
            }
            index.set(i + 1);
            Ok(row)
        };
        let opening = input.opening.as_ref().ok_or_else(missing)?;
        opening.selected.check(params)?;
        let header = opening.header;
        if !current.contains(header.hash)?
            || hashing::header::hash(header) != header.hash
            || opening.selected.daa != header.daa_score
            || !header.direct_parents().contains(&opening.selected.parent())
            || PalwCommittedOpeningV2::of(opening.selected.native, params).ok_or_else(missing)?.committed_root()
                != header.palw_state_root
        {
            return Err(invalid());
        }
        let start = Block {
            selected: opening.selected,
            block: header.hash,
            window: opening.window,
            containing_daa: header.daa_score,
            accepting_daa: header.daa_score,
            reserved: opening.reserved,
        };
        let (mut ledger, mut funds, mut history, batch) = self.resume_owner(
            input.registration,
            |state, coins, at, tx| {
                let row = next(at, true)?;
                row.view(params, validator, |view| view.committee(at, tx, state, coins, row.decision.ok_or_else(missing)?))
            },
            |enrolled, state| owner::Ledger::open(params, opening.policy, &start, state, enrolled),
            owner_rows,
            |enrolled, ledger, coins, at, tx| {
                let row = next(at, false)?;
                row.view(params, validator, |view| view.owner(at, tx, enrolled, ledger, coins))
            },
            spend_rows,
            change,
            |enrolled, ledger, coins, at, tx| {
                let row = next(at, false)?;
                let previous = input.originals.get(index.get().checked_sub(2).ok_or_else(invalid)?).ok_or_else(invalid)?.at.accepting;
                row.view(params, validator, |view| view.spend_after(previous, at, tx, enrolled, ledger, coins))
            },
        )?;

        if index.get() != n + usize::from(append_spend) {
            return Err(invalid());
        }
        if let Some(batch) = batch {
            return Ok(Page::Commit(batch));
        }
        if undo {
            let &(at, tx) = owner_rows.last().ok_or_else(invalid)?;
            let receipt = history.receipts.last().ok_or_else(invalid)?;
            return self.detach_owner(at, tx, receipt, limit).map(Page::Commit);
        }
        if let Some(&(at, tx)) = input.owners.get(owners) {
            let enrolled = self.match_enrollment(input.registration)?;
            let receipt = next(at, false)?.view(params, validator, |v| v.owner(at, tx, &enrolled, &mut ledger, &mut funds))?.at(at)?;
            return self.attach_owner(at, tx, &receipt, limit).map(Page::Commit);
        }
        if n != input.originals.len() {
            return Err(invalid());
        }
        Ok(Page::Return(Outcome::Ready(Observation {
            owner: history.read_owner_at(tip, current)?,
            payments: history.successor_payments_at(tip, current)?,
            notices: history.take_notices(tip, current)?,
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn enrollment_needs_an_ordinary_spendable_sponsor_output_at_the_anchor() {
        use kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk;
        let payer = Hash64::from_u64_word(3);
        let coin = |amount, mined| UtxoEntry::new(amount, p2pkh_mldsa87_spk(&payer.as_bytes()), 8, mined);
        assert!(!payer_coin(&coin(2, false), Hash64::from_u64_word(4), 9, 2));
        assert!(!payer_coin(&coin(0, false), payer, 9, 2));
        assert!(!payer_coin(&coin(u64::MAX, false), payer, 9, 2));
        assert!(!payer_coin(&coin(2, false), payer, 7, 2));
        assert!(payer_coin(&coin(2, false), payer, 8, 2));
        assert!(!payer_coin(&coin(2, true), payer, 9, 2));
        assert!(payer_coin(&coin(2, true), payer, 10, 2));
    }

    #[test]
    fn restart_requires_a_pinned_prefix_and_undo_requires_the_same_retired_head() {
        let h = Hash64::from_u64_word;
        let history = || [h(1), h(2), h(3)].into_iter();
        assert_eq!(cursor(None, history(), Update::Resume).unwrap(), 0);
        assert_eq!(cursor(Some(h(2)), history(), Update::Resume).unwrap(), 2);
        assert_eq!(cursor(Some(h(3)), history(), Update::Resume).unwrap(), 3);
        assert_eq!(cursor(Some(h(4)), history(), Update::Resume).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(cursor(Some(h(3)), history(), Update::Undo(h(3))).unwrap(), 3);
        assert!(cursor(Some(h(2)), history(), Update::Undo(h(3))).is_err());
        assert!(cursor(Some(h(2)), history(), Update::Undo(h(2))).is_err());
        assert!(cursor(None, history(), Update::Undo(h(3))).is_err());
    }
}
