//! Isolated direct acceptance only, one paid operation per accepting block.
//! A single writer holds the selected view until commit or batch discard.
//! Owner checkpoints are compared, never decoded into authority.
use super::*;
use kaspa_consensus_core::pq_accounts::native::recovery_fee::transport_v2::owner::{
    Enrollment, Ledger, Receipt, checkpoint_id, is_frame,
};

pub(super) const OWNER: &[u8] = b"isolated/PQ02/owner/";
const MAX_CHECKPOINT: usize = 2048;

pub(super) fn key(block: Hash64) -> Vec<u8> {
    [OWNER, block.as_byte_slice()].concat()
}

fn validate(origin: Origin, tx: &Transaction, receipt: &Receipt) -> io::Result<()> {
    let position = receipt.position();
    if !is_frame(tx)
        || origin.accepting != position.block
        || origin.carrier != position.block
        || origin.ordinal != position.index
        || receipt.txid() != tx.id()
        || receipt.checkpoint().len() > MAX_CHECKPOINT
    {
        return Err(invalid());
    }
    check(origin, tx, receipt.transport())
}

impl Journal {
    pub(super) fn owner_link(&self, block: Hash64) -> io::Result<Option<Hash64>> {
        let Some(row) = self.db.get_pinned(key(block)).map_err(io::Error::other)? else {
            return Ok(None);
        };
        if row.is_empty() || row.len() > MAX_CHECKPOINT {
            return Err(invalid());
        }
        Ok(Some(checkpoint_id(&row)))
    }

    fn predecessor(&self, previous: Hash64, receipt: &Receipt) -> io::Result<()> {
        self.check_grant(receipt.grant())?;
        let (header, prior) = self.record(previous)?;
        let expected = receipt.transport().previous_state();
        let activation = expected.successor().ok_or_else(invalid)?;
        let (link, _) = receipt.links();
        if prior.accepted_state() != expected
            || self.owner_link(previous)? != link
            || prior.previous_state().successor().is_some() != link.is_some()
            || (link.is_none() && (header.origin.carrier != activation.block || activation.block != previous))
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub fn attach_owner(&mut self, origin: Origin, tx: &Transaction, receipt: &Receipt, limit: u64) -> io::Result<WriteBatch> {
        validate(origin, tx, receipt)?;
        let previous = self.tip()?.ok_or_else(invalid)?;
        self.predecessor(previous, receipt)?;
        let mut batch = WriteBatch::default();
        batch.put(key(origin.accepting), receipt.checkpoint());
        self.append(origin, tx, receipt.transport(), Some(previous), batch, limit)
    }

    pub fn detach_owner(&mut self, origin: Origin, tx: &Transaction, replay: &Receipt, limit: u64) -> io::Result<WriteBatch> {
        validate(origin, tx, replay)?;
        let (header, _) = self.record(origin.accepting)?;
        self.predecessor(header.previous.ok_or_else(invalid)?, replay)?;
        if self.owner_link(origin.accepting)? != Some(replay.links().1) {
            return Err(invalid());
        }
        let mut batch = WriteBatch::default();
        batch.delete(key(origin.accepting));
        self.pop(origin, tx, replay.transport(), batch, limit)
    }

    /// Rebuild the entire accepted prefix from the host's original signed
    /// sources and historical selected views. An activation row read from
    /// the DB cannot bootstrap a successor or a pending request by itself.
    /// If a local copy alone is absent, pass the returned error to
    /// repair_originals under this same writer guard. Commit at most the
    /// returned page, then restart here with freshly authenticated views.
    /// A repair page never authorizes reuse of an earlier replay result.
    pub fn resume_owner(
        &self,
        source: RegisteredHistory<'_>,
        committee: impl FnMut(&State, &UtxoCollection, Origin, &Transaction) -> io::Result<Replayed<Effect>>,
        initialize: impl FnOnce(&Enrollment, State) -> io::Result<Ledger>,
        suffix: &[(Origin, &Transaction)],
        mut replay: impl FnMut(&Enrollment, &mut Ledger, &mut UtxoCollection, Origin, &Transaction) -> io::Result<Replayed<Receipt>>,
        spends: &[(Origin, &Transaction)],
        change: Option<SpendSwitch<'_>>,
        mut verify_spend: impl FnMut(&Enrollment, &Ledger, &UtxoCollection, Origin, &Transaction) -> io::Result<Replayed<Spent>>,
    ) -> io::Result<(Ledger, UtxoCollection, notice::OwnerHistory, Option<WriteBatch>)> {
        let (enrollment, state, mut funds, mut audit) = self.replay_committee(source, suffix, spends, committee)?;
        let mut previous = state.successor().ok_or_else(invalid)?.block;
        let mut ledger = initialize(&enrollment, state.clone())?;
        if ledger.grant() != source.grant
            || ledger.history().is_some()
            || ledger.transport() != &state
            || source.committee.last().map(|(o, _)| o.accepting) != Some(previous)
        {
            return Err(invalid());
        }
        let mut receipts = notice::OwnerHistory::new(&enrollment, &ledger);
        for &(origin, tx) in suffix {
            if !is_frame(tx) {
                return Err(invalid());
            }
            let link = ledger.history();
            let receipt = replay(&enrollment, &mut ledger, &mut funds, origin, tx)?.at(origin)?;
            validate(origin, tx, &receipt)?;
            audit.observe(self, origin, tx)?;
            self.match_row(origin, Some(previous), receipt.transport())?;
            let checkpoint = self.db.get_pinned(key(origin.accepting)).map_err(io::Error::other)?.ok_or_else(invalid)?;
            if receipt.links().0 != link
                || Some(receipt.links().1) != ledger.history()
                || receipt.transport().accepted_state() != ledger.transport()
                || &checkpoint[..] != receipt.checkpoint()
            {
                return Err(invalid());
            }
            previous = origin.accepting;
            receipts.push(&ledger, receipt);
        }
        // Counter and generation checks precede any proposal to repair a
        // missing copy. Even a repair page must not mask a broken ledger.
        let observation = ledger.observation()?;
        let mut payments = None;
        let reading = change.is_none();
        let (coins, batch) =
            self.reconcile_spends(previous, &ledger, funds, spends, change, audit, |previous_paid, coins, origin, tx| {
                let spent = verify_spend(&enrollment, &ledger, coins, origin, tx)?.after(origin, previous_paid)?;
                let payment = spent.read_receipt();
                if payment.genesis != source.terms.genesis || payment.owner != source.terms.account.owner {
                    return Err(invalid());
                }
                if reading {
                    payments = Some(notice::SuccessorPayments::advance(payments, payment)?);
                }
                Ok(spent)
            })?;
        if batch.is_none() {
            receipts.seal(spends.last().map_or(previous, |(origin, _)| origin.accepting), payments, observation);
        }
        Ok((ledger, coins, receipts, batch))
    }
}
