//! A single Claim can observe or spend change from another. During the
//! existing reverse walk, open only carriers whose native receipt names
//! an input of the subject. Do not follow the foreign Claim recursively.
use super::super::{PalwChainStateV2, check_history_header_v1, material_pair};
use super::*;

// The original payer and amount persist across all observations of one
// still-live output. A turn sees the post-mergeset view of its own block.
struct Observation {
    payer: Hash64,
    gross: u64,
    first: u64,
    waiting: usize,
    reached: bool,
}

type Lease = Option<NativeDemandLeaseV1>;
struct Demand {
    spent: Option<(Leg, u64)>,
    observed: Option<Observation>,
    lease: Lease,
}

// At most two external inputs are visible at one funded turn.
struct Position {
    first: Hash64,
    second: Option<Hash64>,
    lease: Lease,
}

fn reserve<T>() -> io::Result<Lease> {
    reserve_native_pending_requests_v1(btree_node_envelope_bytes_v1::<Hash64, T>() as u64)
        .map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e))
}

pub(super) struct Sources {
    subject: Hash64,
    pending: BTreeMap<Hash64, Demand>,
    positions: BTreeMap<Hash64, Position>,
}

impl Sources {
    pub(super) fn new(subject: Hash64) -> Self {
        Self { subject, pending: BTreeMap::new(), positions: BTreeMap::new() }
    }

    fn demand(&mut self, id: Hash64) -> io::Result<&mut Demand> {
        use std::collections::btree_map::Entry;
        match self.pending.entry(id) {
            Entry::Occupied(row) => Ok(row.into_mut()),
            Entry::Vacant(slot) => {
                let saved = slot.insert(Demand { spent: None, observed: None, lease: reserve::<Demand>()? });
                if let Some(lease) = &saved.lease {
                    lease.materialized_v1();
                }
                Ok(saved)
            }
        }
    }

    pub(super) fn observe(&mut self, at: Hash64, daa: u64, point: TransactionOutpoint, payer: Hash64, gross: u64) -> io::Result<()> {
        use std::collections::btree_map::Entry;
        // A material payment always has exactly one output.
        if point.index != 0 {
            return Ok(());
        }
        let id = point.transaction_id;
        let seen = self.demand(id)?.observed.get_or_insert(Observation { payer, gross, first: daa, waiting: 0, reached: false });
        if (seen.payer, seen.gross) != (payer, gross) {
            return Err(invalid("inconsistent observations of external material change"));
        }
        seen.first = seen.first.min(daa);
        seen.waiting = seen.waiting.checked_add(1).ok_or_else(|| invalid("material observation count overflow"))?;
        match self.positions.entry(at) {
            Entry::Occupied(mut row) => {
                let pair = row.get_mut();
                if id == pair.first || pair.second.is_some() {
                    return Err(invalid("external material observation is not a distinct pair"));
                }
                pair.second = Some(id);
            }
            Entry::Vacant(slot) => {
                let saved = slot.insert(Position { first: id, second: None, lease: reserve::<Position>()? });
                if let Some(lease) = &saved.lease {
                    lease.materialized_v1();
                }
            }
        }
        Ok(())
    }

    // Visit the observation before undoing the incoming edge. That edge
    // may create this coin, but must not already have spent it. DAA alone
    // cannot distinguish these cases on a plateau.
    pub(super) fn reach(&mut self, child: Hash64) -> io::Result<()> {
        let Some(pair) = self.positions.remove(&child) else { return Ok(()) };
        for id in std::iter::once(pair.first).chain(pair.second) {
            let seen = self
                .pending
                .get_mut(&id)
                .and_then(|d| d.observed.as_mut())
                .ok_or_else(|| invalid("external material observation lost its source"))?;
            seen.waiting = seen.waiting.checked_sub(1).ok_or_else(|| invalid("duplicate material observation edge"))?;
            seen.reached = true;
        }
        Ok(())
    }

    // An observation is never a debit. A real later spend joins the same
    // demand when walking backwards, before the first observation is met.
    pub(super) fn remember(&mut self, debit: Leg, creation: Option<u64>) -> io::Result<()> {
        let Some(creation) = creation.filter(|_| debit.input.index == 0) else { return Ok(()) };
        let demand = self.demand(debit.input.transaction_id)?;
        if demand.spent.is_some() {
            return Err(invalid("duplicate material source in a single Claim"));
        }
        if demand.observed.as_ref().is_some_and(|o| o.reached || creation > o.first || !debit.matches_input(o.payer, o.gross)) {
            return Err(invalid("external material input was not live at the observed turn"));
        }
        demand.spent = Some((debit, creation));
        Ok(())
    }

    pub(super) fn attach(&mut self, turn: &mut Turn) -> io::Result<()> {
        for (n, leg) in std::iter::once(turn.main).chain(turn.reference).enumerate() {
            let Some(demand) = self.pending.remove(&leg.id) else { continue };
            if let Some(seen) = demand.observed {
                if seen.waiting != 0 || !leg.provides(TransactionOutpoint::new(leg.id, 0), seen.payer, seen.gross) {
                    return Err(invalid("external material change differs from the original supplier turn"));
                }
                turn.observed_by[n] = Some(seen.first);
            }
            if let Some((debit, creation)) = demand.spent {
                if !leg.funds(debit) {
                    return Err(invalid("external material change does not fund this Claim"));
                }
                turn.change[n] = Change::Required(Some(creation));
            }
        }
        Ok(())
    }

    pub(super) fn open(&mut self, vp: &VirtualStateProcessor, state: &PalwChainStateV2, parent: Hash64) -> io::Result<Option<Turn>> {
        if self.pending.is_empty() {
            return Ok(None);
        }
        let paid = state.qf1_material_payment(parent);
        let extra = state.qf1_material_reference_payment(parent);
        if !paid.into_iter().chain(extra).any(|p| self.pending.contains_key(&p.transaction)) {
            return Ok(None);
        }
        let body = vp.restored_court_body_v3(state, parent)?;
        check_history_header_v1(&body.header, parent)?;
        let txs = &body.transactions;
        let (reference, main, other) = material_pair(txs)?;
        let claim = reference.claim;
        // Older material contracts share the native receipt tags.
        let Some(row) = state.gc2_selected_court_v3(claim)? else { return Ok(None) };
        if claim == self.subject {
            return Err(invalid("subject material payment absent from its restored history"));
        }
        let paid = paid.ok_or_else(|| invalid("external material reference without its primary payment"))?;
        if reference != state.gc2_material_reference_v3(&row)? {
            return Err(invalid("external material payment differs from its Original"));
        }
        let reopen = |tx: &Transaction, payment: MaterialPayment| {
            payment.check_gc2_signed_debit(tx)?;
            let i = txs.iter().position(|t| std::ptr::eq(t, tx)).ok_or_else(|| invalid("external material debit outside its body"))?;
            Leg::read(i, tx, payment)
        };
        let mut turn = Turn::new(body.header.daa_score, reopen(main, paid)?, extra.map(|p| reopen(other, p)).transpose()?)?;
        self.attach(&mut turn)?;
        Ok(Some(turn))
    }
}
