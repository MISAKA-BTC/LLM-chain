//! A single Claim can spend the change of a different one. During the
//! existing reverse walk, open only carriers whose native receipt names
//! an input of the subject. Do not follow the foreign Claim recursively.
use super::super::{PalwChainStateV2, check_history_header_v1, material_pair};
use super::*;

struct Demand {
    debit: Leg,
    creation: u64,
    lease: Option<NativeDemandLeaseV1>,
}

pub(super) struct Sources {
    subject: Hash64,
    pending: BTreeMap<Hash64, Demand>,
}

impl Sources {
    pub(super) fn new(subject: Hash64) -> Self {
        Self { subject, pending: BTreeMap::new() }
    }

    // Only a physically reopened debit can identify a source. Material
    // charges always have a single output, at index zero. Unmatched
    // ordinary inputs need not have a Court receipt.
    pub(super) fn remember(&mut self, debit: Leg, creation: Option<u64>) -> io::Result<()> {
        let Some(creation) = creation.filter(|_| debit.input.index == 0) else { return Ok(()) };
        let std::collections::btree_map::Entry::Vacant(slot) = self.pending.entry(debit.input.transaction_id) else {
            return Err(invalid("duplicate material source in a single Claim"));
        };
        let lease = reserve_native_pending_requests_v1(btree_node_envelope_bytes_v1::<Hash64, Demand>() as u64)
            .map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e))?;
        let saved = slot.insert(Demand { debit, creation, lease });
        if let Some(lease) = &saved.lease {
            lease.materialized_v1();
        }
        Ok(())
    }

    pub(super) fn attach(&mut self, turn: &mut Turn) -> io::Result<()> {
        for (n, leg) in std::iter::once(turn.main).chain(turn.reference).enumerate() {
            if let Some(demand) = self.pending.remove(&leg.id) {
                if !leg.funds(demand.debit) {
                    return Err(invalid("external material change does not fund this Claim"));
                }
                turn.change[n] = Change::Required(Some(demand.creation));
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
