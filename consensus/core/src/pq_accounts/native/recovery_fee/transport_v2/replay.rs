//! Consistency checks for authenticated replay rows. They are deliberately
//! weaker than admission. A row cannot establish signature, quorum or ancestry.
use super::*;
use std::collections::BTreeSet;

impl State {
    pub(super) fn check_rows(&self) -> io::Result<()> {
        let zero = Hash64::default();
        if self.last_block == Some(zero)
            || self.enrolment.is_some_and(|(plan, roster, descriptor)| [plan, roster, descriptor].contains(&zero))
            || self.freeze.is_some() != self.enrolment.is_some()
            || (self.successor.is_some() && (self.freeze.is_none() || self.pending.is_some()))
            || (self.last_block.is_none() && (self.freeze.is_some() || self.pending.is_some()))
        {
            return Err(invalid());
        }
        // A transport block has at most one paid committee operation.
        let mut blocks = BTreeSet::new();
        let mut ids = BTreeSet::new();
        for decision in self.freeze.iter().chain(self.successor.iter()) {
            // V2 consumes exactly 2f+1 seats from the same fixed 3f+1
            // roster. These are structural bounds only, not authentication.
            let q = decision.votes.len();
            let n = 3 * (q / 2) + 1;
            if q < 3
                || q % 2 == 0
                || n > 64
                || decision.votes.keys().any(|&k| usize::from(k) >= n)
                || [decision.id, decision.anchor, decision.block, decision.tx, decision.policy].contains(&zero)
                || !blocks.insert(decision.block)
                || !ids.insert(decision.tx)
                || decision.generation == 0
            {
                return Err(invalid());
            }
        }
        if let (Some(first), Some(next)) = (&self.freeze, &self.successor) {
            if first.generation.checked_add(1) != Some(next.generation)
                || first.votes.len() != next.votes.len()
                || first.id == next.id
                || first.anchor == next.anchor
                || first.activation_daa >= next.activation_daa
            {
                return Err(invalid());
            }
        }
        if let Some(pending) = &self.pending
            && (pending.ballot == zero
                || pending.votes.is_empty()
                || !pending.votes.values().any(|v| Some(v.block) == self.last_block))
        {
            return Err(invalid());
        }
        for votes in self.freeze.iter().chain(self.successor.iter()).map(|d| &d.votes).chain(self.pending.iter().map(|p| &p.votes)) {
            for (&seat, vote) in votes {
                if seat >= 64
                    || [vote.block, vote.tx, vote.signature].contains(&zero)
                    || !blocks.insert(vote.block)
                    || !ids.insert(vote.tx)
                {
                    return Err(invalid());
                }
            }
        }
        // Expired seats and earlier owner operations need not remain in this
        // snapshot. Every retained carrier, however, consumed a distinct fee.
        if self.nonce < blocks.len() as u64 {
            return Err(invalid());
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Step<'a> {
    Owner,
    Vote(&'a Pending, u8, &'a VoteRef),
    Apply(&'a Decision),
}

impl Effect {
    /// A restored effect contains exactly one debit. It can append a seat,
    /// consume an accepted set, or leave both decisions intact for an owner
    /// transition. Only the owner window can order steps in the same block.
    fn step(&self) -> io::Result<Step<'_>> {
        let prev = &self.before;
        let next = &self.after;
        prev.check_rows()?;
        next.check_rows()?;
        let block = next.last_block.ok_or_else(invalid)?;
        let input = &self.input.1;
        if self.selected_parent == Hash64::default()
            || self.selected_parent == block
            || self.signed_tx_hash == Hash64::default()
            || prev.nonce.checked_add(1) != Some(next.nonce)
            || self.fee == 0
            || input.amount > MAX_SOMPI
            || p2pkh_mldsa87_payload(&input.script_public_key).is_none()
            || input.amount.checked_sub(self.change.as_ref().map_or(0, |(_, u)| u.amount)) != Some(self.fee)
            || self.change.as_ref().is_some_and(|(point, u)| {
                *point == self.input.0
                    || point.index != 0
                    || u.is_coinbase
                    || u.amount == 0
                    || u.script_public_key != input.script_public_key
                    || u.block_daa_score < input.block_daa_score
            })
            || self.required.0.contains(&0)
            || self.required.0[3] != self.required.0[4]
            || self.required.0[4] != self.required.0[5]
            || self.required.0[3] > PALW_STANDARD_TX_BYTES
        {
            return Err(invalid());
        }
        if prev.successor.is_some() {
            if prev.freeze != next.freeze
                || prev.successor != next.successor
                || prev.enrolment != next.enrolment
                || prev
                    .freeze
                    .iter()
                    .chain(prev.successor.iter())
                    .any(|d| d.block == block || d.votes.values().any(|v| v.block == block))
                || self
                    .change
                    .as_ref()
                    .is_some_and(|(_, u)| prev.successor.as_ref().is_some_and(|d| u.block_daa_score < d.activation_daa))
            {
                return Err(invalid());
            }
            return Ok(Step::Owner);
        }
        if prev.last_block == Some(block) {
            return Err(invalid());
        }
        if let Some(pending) = &next.pending {
            if prev.freeze != next.freeze || prev.enrolment != next.enrolment {
                return Err(invalid());
            }
            let (&seat, vote) = pending.votes.iter().find(|(_, v)| v.block == block).ok_or_else(invalid)?;
            // A different ballot may start after the old slot expired. It
            // starts with exactly one seat, never an inherited partial set.
            let prior = prev.pending.as_ref().filter(|p| p.ballot == pending.ballot);
            if pending.votes.len() != prior.map_or(0, |p| p.votes.len()) + 1
                || prior.is_some_and(|p| {
                    p.expires != pending.expires
                        || p.votes.contains_key(&seat)
                        || p.votes.iter().any(|(i, v)| pending.votes.get(i) != Some(v))
                })
                || self.change.as_ref().is_some_and(|(point, u)| {
                    point.transaction_id != vote.tx
                        || u.block_daa_score > pending.expires
                        || prev.pending.as_ref().is_some_and(|p| p.ballot != pending.ballot && u.block_daa_score <= p.expires)
                })
            {
                return Err(invalid());
            }
            return Ok(Step::Vote(pending, seat, vote));
        }
        let pending = prev.pending.as_ref().ok_or_else(invalid)?;
        let decision = match (&prev.freeze, &next.freeze, &next.successor) {
            (None, Some(freeze), None) => freeze,
            (Some(old), Some(freeze), Some(next_decision)) if old == freeze && prev.enrolment == next.enrolment => next_decision,
            _ => return Err(invalid()),
        };
        if decision.block != block
            || decision.id != pending.ballot
            || decision.votes.iter().any(|(i, v)| pending.votes.get(i) != Some(v))
            || self
                .change
                .as_ref()
                .is_some_and(|(point, u)| point.transaction_id != decision.tx || u.block_daa_score > pending.expires)
        {
            return Err(invalid());
        }
        Ok(Step::Apply(decision))
    }

    pub(super) fn check_rows(&self) -> io::Result<()> {
        self.step().map(|_| ())
    }

    /// Bind the archive's full transaction to this debit and operation.
    /// Admission and replay must still authenticate the selected policy.
    pub fn matches_transaction(&self, tx: &Transaction) -> bool {
        let Ok(step) = self.step() else { return false };
        let frame = match step {
            Step::Owner => owner::is_frame(tx),
            _ => is_frame(tx),
        };
        if !frame
            || !tx.id_is_current()
            || hash(tx) != self.signed_tx_hash
            || tx.inputs[0].previous_outpoint != self.input.0
            || tx.outputs.len() != usize::from(self.change.is_some())
            || self.change.as_ref().is_some_and(|(point, entry)| {
                point.transaction_id != tx.id()
                    || tx.outputs[0].value != entry.amount
                    || tx.outputs[0].script_public_key != entry.script_public_key
            })
        {
            return false;
        }
        let Ok(size) = borsh::object_length(tx) else { return false };
        if self.required.0[3] != transaction_estimated_serialized_size(tx).max(size as u64) {
            return false;
        }
        let tag = match step {
            Step::Owner => b"PQWFEE01".as_slice(),
            _ => FEE_TAG,
        };
        let Ok(w) = FeeWitness::decode_tagged(&tx.inputs[0].signature_script, tag) else { return false };
        if w.nonce != self.before.nonce
            || self.fee > w.fee_limit
            || self.change.as_ref().is_some_and(|(_, u)| u.block_daa_score > w.expires_daa)
        {
            return false;
        }
        match step {
            Step::Owner => owner::matches_expiry(tx, w.expires_daa, self.change.as_ref().map(|(_, u)| u.block_daa_score)),
            Step::Vote(pending, seat, vote) => {
                vote.tx == tx.id()
                    && w.expires_daa == pending.expires
                    && matches!(decode(&tx.payload,pending.ballot), Ok(Action::Vote(i,s)) if i == seat
                    && blake2b_512_keyed(b"MISAKA/isolated/recovery-v2/vote-bytes",s)==vote.signature)
            }
            Step::Apply(d) => {
                d.tx == tx.id()
                    && self.before.pending.as_ref().is_some_and(|p| p.expires == w.expires_daa)
                    && matches!(decode(&tx.payload,d.id), Ok(Action::Apply(mask)) if mask == d.votes.keys().fold(0u64,|bits,&i|bits | (1u64<<i)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mldsa87_primitives::p2pkh_mldsa87_spk;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    // Structural restoration only. No untrusted row can establish authority.
    fn vote() -> Effect {
        let before = State::new(7);
        let mut after = before.clone();
        let reference = VoteRef { block: h(11), tx: h(12), signature: h(13) };
        after.pending = Some(Pending { ballot: h(10), expires: 20, votes: BTreeMap::from([(0, reference)]) });
        after.last_block = Some(reference.block);
        after.nonce += 1;
        let payer = p2pkh_mldsa87_spk(&h(14).as_bytes());
        Effect {
            selected_parent: h(1),
            before,
            after,
            input: (TransactionOutpoint::new(h(2), 0), UtxoEntry::new(100, payer.clone(), 8, false)),
            change: Some((TransactionOutpoint::new(reference.tx, 0), UtxoEntry::new(91, payer, 10, false))),
            fee: 9,
            required: Resources([100, 400, 2, 100, 100, 100]),
            signed_tx_hash: h(21),
        }
    }

    #[test]
    fn retained_paid_vote_cannot_restore_an_unspent_counter() {
        let mut state = vote().after;
        state.nonce = 0;
        assert!(State::restore(&borsh::to_vec(&state).unwrap()).is_err());
        state.nonce = 1;
        assert_eq!(State::restore(&borsh::to_vec(&state).unwrap()).unwrap(), state);
    }

    #[test]
    fn damaged_payment_or_vote_refuses_restore_and_leaves_both_views_unchanged() {
        for mutate in [
            (|e: &mut Effect| e.fee += 1) as fn(&mut Effect),
            |e| e.change.as_mut().unwrap().1.amount += 1,
            |e| e.change.as_mut().unwrap().1.script_public_key = p2pkh_mldsa87_spk(&h(3).as_bytes()),
            |e| e.change.as_mut().unwrap().1.is_coinbase = true,
            |e| e.change.as_mut().unwrap().0.transaction_id = h(5),
            |e| e.after.pending.as_mut().unwrap().votes.get_mut(&0).unwrap().block = h(6),
            |e| e.after.pending.as_mut().unwrap().expires = 9,
            |e| e.after.pending = None,
            |e| e.required.0[5] -= 1,
        ] {
            let mut effect = vote();
            let mut state = effect.before.clone();
            let mut funds = UtxoCollection::from([effect.input.clone()]);
            let saved = funds.clone();
            mutate(&mut effect);
            assert!(Effect::restore(&borsh::to_vec(&effect).unwrap()).is_err());
            assert!(effect.apply(&mut state, &mut funds).is_err());
            assert_eq!(state, effect.before);
            assert_eq!(funds, saved);
        }
    }

    #[test]
    fn expired_pending_vote_keeps_its_paid_change_and_does_not_reopen_nonce() {
        let effect = Effect::restore(&borsh::to_vec(&vote()).unwrap()).unwrap();
        let mut state = effect.before.clone();
        let mut funds = UtxoCollection::from([effect.input.clone()]);
        let saved = funds.clone();
        effect.apply(&mut state, &mut funds).unwrap();
        assert_eq!(state.expired_at(20), state);
        let mut closed = state.expired_at(21);
        assert!(closed.pending.is_none());
        assert_eq!(closed.nonce(), 8);
        assert!(effect.apply(&mut closed, &mut funds).is_err());
        assert!(effect.undo(&mut closed, &mut funds).is_err());
        assert_eq!(funds, UtxoCollection::from([effect.change.clone().unwrap()]));
        effect.undo(&mut state, &mut funds).unwrap();
        assert_eq!(funds, saved);
        effect.apply(&mut state, &mut funds).unwrap();
        assert_eq!(state, effect.after);
    }

    #[test]
    fn decision_cannot_replace_a_paid_seat_even_at_same_nonce() {
        let mut effect = vote();
        let mut before = effect.after.clone();
        let pending = before.pending.as_mut().unwrap();
        for i in [1, 2] {
            pending.votes.insert(i, VoteRef { block: h(30 + i as u64), tx: h(40 + i as u64), signature: h(50 + i as u64) });
        }
        let decision = Decision {
            id: pending.ballot,
            anchor: h(3),
            block: h(60),
            tx: h(61),
            activation_daa: 25,
            policy: h(62),
            generation: 1,
            votes: pending.votes.clone(),
        };
        effect.before = before;
        effect.after.nonce = 9;
        effect.after.last_block = Some(decision.block);
        effect.after.pending = None;
        effect.change.as_mut().unwrap().0.transaction_id = decision.tx;
        effect.after.enrolment = Some((h(80), h(81), h(82)));
        effect.after.freeze = Some(decision);
        assert!(Effect::restore(&borsh::to_vec(&effect).unwrap()).is_ok());
        effect.after.freeze.as_mut().unwrap().votes.get_mut(&2).unwrap().signature = h(90);
        assert!(Effect::restore(&borsh::to_vec(&effect).unwrap()).is_err());
    }
}
