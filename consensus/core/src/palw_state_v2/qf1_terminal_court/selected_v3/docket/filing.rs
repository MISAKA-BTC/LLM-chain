//! Produce the next existing carrier from the same originals as the
//! selected writer. A caller cannot supply a prior receipt or part index.
use super::*;
use crate::mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN, p2pkh_mldsa87_payload};
use court::{
    accepted::{FilingInputs, authorization_count, source},
    upload::{Approval, Start},
};

fn continuation(book: &Book, s: &Start, witness: &[u8], ms: u64) -> io::Result<(Record, u64)> {
    book.check_unreleased(s.case)?;
    let entry = book.entries.get(&s.case).ok_or_else(invalid)?;
    if entry.status != Status::Uploading || &entry.start != s || ms < book.times.clock || ms > entry.next_end {
        return Err(invalid());
    }
    let index = entry.parts.len();
    let chunk = s.checked_chunk(witness, entry.window.resolve_end, index)?;
    Ok((
        Record::Next {
            case: s.case,
            generation: s.generation,
            origin: entry.origin,
            index: index.try_into().map_err(|_| invalid())?,
            data: chunk.to_vec(),
        },
        entry.next_end,
    ))
}

struct Opening {
    scope: court::Scope,
    keys: BTreeMap<Hash64, Vec<u8>>,
    first: Vec<u8>,
    deadline: u64,
    size: usize,
}

pub(super) fn check_unspent(journal: &Journal, ordinary: Hash64, deposit: Option<Hash64>) -> io::Result<()> {
    for event in &journal.accepted {
        let retired = event.retired_deposit_source()?;
        if [Some(event.ordinary), event.locked.map(|v| v.0), retired]
            .into_iter()
            .flatten()
            .any(|id| id == ordinary || Some(id) == deposit)
        {
            return Err(invalid());
        }
    }
    Ok(())
}

impl State {
    /// Bound local input reads by the original release, before decoding a
    /// proposed lease, filing or witness. A current profile alone is insufficient.
    pub fn gc2_court_input_limits_v3(&self, claim: Hash64, reservation: Hash64) -> io::Result<(u32, u32)> {
        let checked = self.court_selection_with_commitment(claim)?.ok_or(io::ErrorKind::WouldBlock)?;
        if checked.row.reservation != reservation || checked.row.claim != claim || checked.row.locked.is_some() {
            return Err(invalid());
        }
        let authority =
            court::registration::by_id(checked.contract.scope.profile, checked.registered.accepted_daa)?.ok_or_else(invalid)?;
        Ok((authority.context_limit, checked.contract.limits.parts.witness_bytes))
    }

    pub(crate) fn gc2_court_reserved_input_v3(&self, point: crate::tx::TransactionOutpoint) -> bool {
        self.qf1_supplier_input_reserved(point) || self.bond(&crate::palw_state_v2::PalwBondKeyV2(point)).is_some()
    }

    /// Publicity and filing fees must never consume a service source.
    /// This check supplements the client's live UTXO and local lock checks.
    pub fn gc2_court_ordinary_input_v3(&self, point: crate::tx::TransactionOutpoint) -> io::Result<()> {
        self.check_court_inputs_v3(point, None)
    }

    fn check_court_inputs_v3(
        &self,
        point: crate::tx::TransactionOutpoint,
        deposit: Option<crate::tx::TransactionOutpoint>,
    ) -> io::Result<()> {
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        let ordinary = source(point)?;
        if self.gc2_court_reserved_input_v3(point) || read::<Hash64>(route, SOURCE, ordinary)?.is_some() {
            return Err(invalid());
        }
        supply::check_proposed(route, point, deposit)?;
        // A caller-supplied prospective coin is not evidence that this
        // output was never spent by another claim or a retired generation.
        let dedicated = deposit.map(source).transpose()?;
        for (_, raw) in rows(route, DOCKET) {
            check_unspent(&decode(raw)?, ordinary, dedicated)?;
        }
        Ok(())
    }

    fn filing_context(
        &self,
        reservation: Hash64,
        s: &Start,
        inputs: FilingInputs<'_>,
    ) -> io::Result<(CheckedSelection<'_>, Journal, Observed, Hash64, &'static court::registration::Release)> {
        let claim = s.case.violation.claim;
        let checked = self.court_selection_with_commitment(claim)?.ok_or(io::ErrorKind::WouldBlock)?;
        let row = &checked.row;
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        let now = Observed::new(self.last_point().ok_or_else(invalid)?, self)?;
        let authority =
            court::registration::by_id(checked.contract.scope.profile, checked.registered.accepted_daa)?.ok_or_else(invalid)?;
        let ordinary = source(inputs.ordinary.0)?;
        self.check_court_inputs_v3(inputs.ordinary.0, inputs.deposit.map(|(point, _)| point))?;
        if row.claim != claim
            || row.reservation != reservation
            || row.locked.is_some()
            || ordinary == s.source
            || inputs.deposit.is_some_and(|(point, _)| self.gc2_court_reserved_input_v3(point))
            || inputs.fee == 0
            || inputs.ordinary.1.amount < inputs.fee
            || read::<u64>(route, ACTIVE, reservation)?.is_none()
            || borsh::object_length(s)? > authority.context_limit as usize
        {
            return Err(invalid());
        }
        let (journal, contract) = self.checked_docket_v3(claim)?.ok_or(io::ErrorKind::WouldBlock)?;
        if contract != checked.contract || !journal.covers(now.ms) {
            return Err(invalid());
        }
        let (point, coin) = inputs.deposit.unwrap_or(inputs.ordinary);
        if p2pkh_mldsa87_payload(&coin.script_public_key) != Some(s.payer)
            || inputs.deposit.is_some() && source(point)? != s.source
            || !authority.signer_keys.iter().any(|(actor, pk)| *actor == s.payer && court::accepted::native_payer(*actor, pk))
        {
            return Err(invalid());
        }
        Ok((checked, journal, now, ordinary, authority))
    }

    fn opening(&self, reservation: Hash64, s: &Start, witness: &[u8], inputs: FilingInputs<'_>) -> io::Result<Opening> {
        let (_, deposit) = inputs.deposit.ok_or_else(invalid)?;
        let (checked, j, now, ordinary, authority) = self.filing_context(reservation, s, inputs)?;
        if checked.row.adverse.is_some() {
            return Err(invalid());
        }
        j.check_filing(&checked.contract, &checked.row, s, checked.commitment, ordinary, deposit.amount)?;
        let (window, _) = j.book.check_open_terms(s, ordinary, now.ms, None)?;
        let first = s.checked_chunk(witness, window.resolve_end, 0)?;
        let keys = principals(authority, [s.payer, s.claimant])?;
        let size = borsh::object_length(s)?
            .checked_add(court::TAG.len() + 1 + 4 + keys.len() * (64 + 4 + MLDSA87_SIGNATURE_LEN) + 4)
            .and_then(|n| n.checked_add(first.len()))
            .ok_or_else(invalid)?;
        if size > authority.context_limit as usize || keys.values().any(|k| k.len() != MLDSA87_PUBKEY_LEN) {
            return Err(invalid());
        }
        // Reserve the whole proposed interval alongside active calendars.
        // Only acceptance can test the actual block and same-second order.
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        capacity::check_proposed_start(route, &checked.contract.calendar, &s.booked)?;
        headroom::check_first(&checked.contract, &j, s, window, first.len(), size)?;
        origin::reopen_checked(&checked)?;
        Ok(Opening { scope: j.book.scope, keys, first: first.to_vec(), deadline: window.notice_end, size })
    }

    /// The claimant and payer sign the same Start. Return the original
    /// inclusive notice deadline, never a locally extended window.
    pub fn gc2_filing_statement_v3(
        &self,
        reservation: Hash64,
        s: &Start,
        witness: &[u8],
        inputs: FilingInputs<'_>,
    ) -> io::Result<(Hash64, u64)> {
        let before = self.opening(reservation, s, witness, inputs)?;
        Ok((court::hash(court::TAG, &(before.scope, s))?, before.deadline))
    }

    pub fn gc2_filing_payload_v3(
        &self,
        reservation: Hash64,
        s: &Start,
        witness: &[u8],
        inputs: FilingInputs<'_>,
        approvals: Vec<Approval>,
    ) -> io::Result<Vec<u8>> {
        let before = self.opening(reservation, s, witness, inputs)?;
        upload::authorize(&(before.scope, s), &before.keys, &approvals)?;
        let raw = Record::First(s.clone(), approvals, before.first).payload()?;
        if raw.len() != before.size || authorization_count(&raw)? != before.keys.len() {
            return Err(invalid());
        }
        Ok(raw)
    }

    pub fn gc2_continuation_payload_v3(
        &self,
        reservation: Hash64,
        s: &Start,
        witness: &[u8],
        inputs: FilingInputs<'_>,
    ) -> io::Result<(Vec<u8>, u64)> {
        if inputs.deposit.is_some() {
            return Err(invalid());
        }
        let (_, j, now, _, authority) = self.filing_context(reservation, s, inputs)?;
        let (record, deadline) = continuation(&j.book, s, witness, now.ms)?;
        let raw = record.payload()?;
        if raw.len() > authority.context_limit as usize || authorization_count(&raw)? != 0 {
            return Err(invalid());
        }
        Ok((raw, deadline))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issuer_reopens_the_original_generation_and_entire_witness_before_a_retry() {
        let (book, tail) = upload::test_filing_prefix();
        let entry = &book.entries[&tail.case];
        let s = &entry.start;
        let witness = [entry.parts[0].data.as_slice(), tail.data.as_slice()].concat();
        let restored: Book = borsh::from_slice(&borsh::to_vec(&book).unwrap()).unwrap();
        let (record, deadline) = continuation(&restored, s, &witness, entry.next_end).unwrap();
        assert_eq!(deadline, entry.next_end);
        assert_eq!(authorization_count(&record.payload().unwrap()).unwrap(), 0);
        assert_eq!(
            record,
            Record::Next { case: s.case, generation: s.generation, origin: entry.origin, index: 1, data: tail.data.clone() }
        );
        assert!(continuation(&restored, s, &witness, deadline + 1).is_err());
        for i in [0, witness.len() - 1] {
            let mut changed = witness.clone();
            changed[i] ^= 1;
            assert!(continuation(&restored, s, &changed, deadline).is_err());
        }
        let mut other = s.clone();
        other.generation += 1;
        assert!(continuation(&restored, &other, &witness, deadline).is_err());
        let mut advanced = restored.clone();
        advanced.append(tail).unwrap();
        assert!(continuation(&advanced, s, &witness, deadline).is_err());
        assert!(continuation(&restored, s, &witness, deadline).is_ok());
    }

    #[test]
    fn filing_preview_checks_both_sources_window_and_every_signed_digest() {
        let (mut book, tail) = upload::test_filing_prefix();
        let e = book.entries.remove(&tail.case).unwrap();
        let s = &e.start;
        let witness = [e.parts[0].data.as_slice(), tail.data.as_slice()].concat();
        book.spent.clear();
        book.slots.clear();
        let ms = e.window.notice_end;
        let preview = book.check_open_terms(s, e.ordinary_source, ms, None).unwrap();
        assert_eq!(preview, book.check_open_terms(s, e.ordinary_source, ms, Some(e.origin)).unwrap());
        assert!(book.check_open_terms(s, s.source, ms, None).is_err());
        assert!(book.check_open_terms(s, e.ordinary_source, ms + 1, None).is_err());
        assert_eq!(s.checked_chunk(&witness, e.window.resolve_end, 0).unwrap(), e.parts[0].data.as_slice());
        let mut wrong = s.clone();
        wrong.digests[1] = Hash64::default();
        assert!(wrong.checked_chunk(&witness, e.window.resolve_end, 0).is_err());
        assert!(s.checked_chunk(&witness, e.window.resolve_end, 2).is_err());
    }
}
