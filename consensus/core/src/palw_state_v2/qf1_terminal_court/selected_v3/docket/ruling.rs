//! Order completed, paid refutations by the last selected input. The
//! terminal journal is installed only after the final RateClock is known.
//! A failure in either half rejects the entire reversible transition.
use super::*;
use crate::{
    palw_bmr1::CourtSplit,
    palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_pending_requests_v1},
    palw_state_v2::{bmr1::qf1, gc2_fault_receipt, qf1_terminal_court as native},
    palw_tb1::qf1_terminal_carrier::Qf1FilingSource,
    tx::TransactionOutpoint,
};
use sha3::{Digest, Sha3_512};

mod commitments;

struct Prepared {
    parent: Observed,
    now: Observed,
    reservation: Hash64,
    commitment: Hash64,
    prior: Option<Hash64>,
    bytes: Vec<u8>,
    _lease: Option<NativeDemandLeaseV1>,
}
#[derive(Default)]
pub(in crate::palw_state_v2) struct PaidCases(BTreeMap<Hash64, Prepared>);

fn fingerprint(route: &Route, claim: Hash64) -> Option<Hash64> {
    route.aux.get(&(TABLE, key(DOCKET, claim))).map(|raw| Hash64::from_bytes(Sha3_512::digest(raw).into()))
}

// Borsh omits the populated input. Before enqueue, reconcile every new
// receipt with the actual admissions, including filings that never win.
// The authenticated parent prefix has already lost its transient inputs.
fn check_admissions(claim: Hash64, added: &[Carrier], records: &[Carrier]) -> io::Result<()> {
    let mut saved = added.iter();
    for event in records.iter().filter(|event| event.claim() == claim) {
        let receipt = saved.next().ok_or_else(invalid)?;
        if !receipt.same_retained(event) {
            return Err(invalid());
        }
        let input = event.authenticated_input.ok_or_else(invalid)?;
        match &receipt.record {
            Record::Publish(..) => {
                if receipt.locked.is_some() || receipt.ordinary != court::accepted::source(input)? {
                    return Err(invalid());
                }
            }
            Record::First(..) | Record::Next { .. } => {
                funding(receipt, input)?;
            }
        }
    }
    if added.is_empty() || saved.next().is_some() {
        return Err(invalid());
    }
    Ok(())
}

impl PaidCases {
    pub(super) fn take(
        &mut self,
        route: &Route,
        row: &Selected,
        parent: Observed,
        now: Observed,
        commitment: Hash64,
        old: Option<Journal>,
        records: &[Carrier],
    ) -> io::Result<(Journal, BTreeMap<Hash64, ServiceBalance>)> {
        let p = self.0.remove(&row.claim).ok_or_else(invalid)?;
        if (p.parent, p.now, p.reservation, p.commitment, p.prior)
            != (parent, now, row.reservation, commitment, fingerprint(route, row.claim))
        {
            return Err(invalid());
        }
        let prior = old.as_ref().map_or(&[][..], |j| j.accepted.as_slice());
        project_carriers(route, row.claim, now.block, records, prior, |_| false)?;
        for event in records.iter().filter(|e| e.claim() == row.claim) {
            if read::<Hash64>(route, SOURCE, event.ordinary)?.is_some() {
                return Err(invalid());
            }
        }
        let prefix = prior.len();
        let old_len = old.as_ref().map(borsh::object_length).transpose()?.unwrap_or(0);
        let previous = old.map(|j| j.balances).unwrap_or_default();
        let mut next: Journal = borsh::from_slice(&p.bytes)?;
        check_admissions(row.claim, next.accepted.get(prefix..).ok_or_else(invalid)?, records)?;
        if let Some((id, at)) = row.certificate_position()
            && next.book.times.certified.is_none()
        {
            if row.certificate != Some((now, id)) {
                return Err(invalid());
            }
            next.book.times.certify(id, at)?;
        }
        if next.book.times.certified != row.certificate_position() {
            return Err(invalid());
        }
        next.book.check_snapshot()?;
        selected::check_dispositions(&next.book, row)?;
        capacity_for_journal(&registration(route, row.reservation)?.1, old_len, &next, &previous)?;
        Ok((next, previous))
    }
    pub(in crate::palw_state_v2) fn finish(self) -> Result<(), Error> {
        if self.0.is_empty() { Ok(()) } else { Err(mismatch(invalid())) }
    }
}

// No caller outside this module can construct a paid judgment.
pub(in crate::palw_state_v2) struct PaidRuling {
    claim: Hash64,
    receipt: Qf1RefutationReceipt,
    evidence: Hash64,
    claimant: Hash64,
    prover: Hash64,
}
impl PaidRuling {
    pub(in crate::palw_state_v2) fn binding(&self) -> (Hash64, Qf1RefutationReceipt) {
        (self.claim, self.receipt)
    }
}

fn first(j: &Journal) -> io::Result<Option<(&Carrier, Case)>> {
    for event in &j.accepted {
        let (id, generation) = match &event.record {
            Record::Publish(..) => continue,
            Record::First(s, ..) => (s.case, s.generation),
            Record::Next { case, generation, .. } => (*case, *generation),
        };
        let e = j.book.entries.get(&id).ok_or_else(invalid)?;
        if e.status != Status::Refuted || e.parts.last().is_none_or(|p| p.accepted != event.at) {
            continue;
        }
        let release = j.book.checked_release(id)?;
        if release.status != Status::Refuted
            || release.ruling.is_none()
            || release.accepted != judgment_position(event.at)
            || release.generation != generation
            || e.start.payer != event.actor
        {
            return Err(invalid());
        }
        return Ok(Some((event, id)));
    }
    if j.book.has_selected_refutation()? {
        return Err(invalid());
    }
    Ok(None)
}

pub(super) fn funding(event: &Carrier, input: TransactionOutpoint) -> io::Result<Qf1FilingSource> {
    let source = court::accepted::source(input)?;
    match &event.record {
        Record::First(s, ..) if s.source == source && s.payer == event.actor && event.locked.is_some_and(|v| v.0 == source) => (),
        Record::Next { .. } if event.locked.is_none() && event.ordinary == source => (),
        _ => return Err(invalid()),
    }
    Ok(Qf1FilingSource { transaction: event.tx, funding: Some((input, event.actor)) })
}

fn derive(route: &Route, j: &Journal, event: &Carrier, id: Case, input: TransactionOutpoint) -> io::Result<PaidRuling> {
    let claim = id.violation.claim;
    let clock: native::Deadlines = route.aux_row(TABLE, &native::public_key(native::CLOCKS, claim)).ok_or_else(invalid)?;
    let e = j.book.entries.get(&id).ok_or_else(invalid)?;
    let m = e.start.manifest(clock.hard_until)?;
    let evidence = commitments::evidence(&m, e.parts.iter().map(|p| p.data.as_slice()));
    let block = event.at.block;
    let receipt = Qf1RefutationReceipt {
        case: block,
        decision: block,
        verdict_marker: m.verdict(&j.book.scope.network.as_bytes(), block),
        filing: funding(event, input)?,
    };
    Ok(PaidRuling { claim, receipt, evidence, claimant: e.start.claimant, prover: e.start.prover })
}

fn prepare(parent: &State, point: &Point, records: &[Carrier]) -> io::Result<(PaidCases, BTreeMap<(u32, u32), PaidRuling>)> {
    let mut cases = PaidCases::default();
    let mut rulings = BTreeMap::new();
    let Some(event) = records.first() else { return Ok((cases, rulings)) };
    let route = parent.kernel_route.as_ref().ok_or_else(invalid)?;
    let previous = Observed::new(parent.last_point().ok_or_else(invalid)?, parent)?;
    let now = Observed { block: point.block, daa: point.daa_score, ms: event.at.ms };
    for claim in records.iter().map(Carrier::claim).collect::<BTreeSet<_>>() {
        let checked = parent.court_selection_with_commitment(claim)?.ok_or(io::ErrorKind::NotFound)?;
        let row = checked.row;
        if row.locked.is_some() {
            return Err(invalid());
        }
        let (j, _) =
            plan(Pass::Candidate(parent, route), &row, (previous, now), read_book(route, claim)?, records, checked.commitment)?
                .ok_or_else(invalid)?;
        if row.adverse.is_none()
            && let Some((last, id)) = first(&j)?
        {
            if last.at.block != now.block {
                return Err(invalid());
            }
            let ruling = derive(route, &j, last, id, last.authenticated_input.ok_or_else(invalid)?)?;
            if ruling.claim != claim || rulings.insert((last.at.group, last.at.order), ruling).is_some() {
                return Err(invalid());
            }
        }
        let width = borsh::object_length(&j)?;
        let lease = reserve_native_pending_requests_v1(width as u64).map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why))?;
        let bytes = borsh::to_vec(&j)?;
        if let Some(ref held) = lease {
            held.materialized_v1()
        }
        cases.0.insert(
            claim,
            Prepared {
                parent: previous,
                now,
                reservation: row.reservation,
                commitment: checked.commitment,
                prior: fingerprint(route, claim),
                bytes,
                _lease: lease,
            },
        );
    }
    Ok((cases, rulings))
}

pub(in crate::palw_state_v2) fn prepare_paid(
    builder: &mut TransitionBuilder<'_>,
    parent: &State,
    point: &Point,
) -> Result<PaidCases, Error> {
    let (cases, rulings) = prepare(parent, point, &builder.extras.gc2_court_records).map_err(origin::failure)?;
    for ruling in rulings.into_values() {
        let (claim, receipt) = ruling.binding();
        let route = builder.state.kernel_route.as_ref().ok_or_else(|| mismatch(invalid()))?;
        if checked_first_refutation(route, claim).map_err(Error::DeltaMismatch)?.is_some() {
            continue;
        }
        let mut status = native::CourtStatus::read(route, claim).map_err(Error::DeltaMismatch)?;
        let (_, payer) = receipt.filing.funding.ok_or_else(|| mismatch(invalid()))?;
        let (filing, submitted) = qf1::split_filing_keys(claim, ruling.evidence, payer);
        if status.refuted
            || !builder.state.qf1_bmr1_requires_consent(claim)
            || qf1::split_from_route(route, claim).map_err(mismatch)? != CourtSplit::Finder40
            || [&filing, &submitted].iter().any(|k| route.aux.contains_key(&(TABLE, (**k).clone())))
        {
            return Err(mismatch(invalid()));
        }
        builder.write_kernel_row_encoded_v1(TABLE, &filing, Some(&(ruling.evidence, point.block, point.daa_score)))?;
        builder.write_kernel_row_encoded_v1(TABLE, &submitted, Some(&true))?;
        qf1::settle(builder, point, claim, point.block)?;
        status.refuted = true;
        builder.write_kernel_row_encoded_v1(TABLE, &native::key(b'F', claim.as_byte_slice()), Some(&receipt))?;
        builder.write_kernel_row_encoded_v1(TABLE, &native::key(b'O', claim.as_byte_slice()), Some(&status))?;
        gc2_fault_receipt::commit_paid(builder, parent, *point, &ruling)?;
    }
    Ok(cases)
}

// A direct Court filing may already have won, including earlier in the
// same block. Its own authenticated transaction remains authoritative.
fn disclosed(route: &Route, row: &Selected, j: &Journal) -> io::Result<Option<PaidRuling>> {
    let Some((event, id)) = first(j)? else { return Ok(None) };
    let (at, actual) = row.adverse.ok_or_else(invalid)?;
    if actual.decision != at.block || checked_first_refutation(route, row.claim).map_err(|_| invalid())? != Some(actual) {
        return Err(invalid());
    }
    if at.ms > event.at.ms || (at.block == event.at.block && at.ms != event.at.ms) {
        return Err(invalid());
    }
    let (input, payer) = actual.filing.funding.ok_or_else(invalid)?;
    if actual.filing.transaction != event.tx {
        // Never treat another paid part (or a later decision at equal time)
        // as the first, even if its inputs and fee happen to agree.
        if j.accepted.iter().any(|r| r.tx == actual.filing.transaction)
            || (at.block != event.at.block && j.accepted.iter().skip_while(|r| r.at != event.at).any(|r| r.at.block == at.block))
        {
            return Err(invalid());
        }
        let clock: native::Deadlines = route.aux_row(TABLE, &native::public_key(native::CLOCKS, row.claim)).ok_or_else(invalid)?;
        let m = j.book.entries.get(&id).ok_or_else(invalid)?.start.manifest(clock.hard_until)?;
        if actual.verdict_marker == m.verdict(&j.book.scope.network.as_bytes(), event.at.block) {
            return Err(invalid());
        }
        return Ok(None);
    }
    let r = derive(route, j, event, id, input)?;
    let (_, submitted) = qf1::split_filing_keys(row.claim, r.evidence, payer);
    if r.claim != row.claim
        || r.receipt != actual
        || qf1::filing_from_route(route, row.claim)? != (r.evidence, at.block, at.daa)
        || route.aux_row::<bool>(TABLE, &submitted) != Some(true)
    {
        return Err(invalid());
    }
    Ok(Some(r))
}

pub(super) fn check_disclosure(route: &Route, row: &Selected, j: &Journal) -> io::Result<()> {
    disclosed(route, row, j).map(|_| ())
}

// The selected child alone cannot establish that the fee and its
// disclosure arrived together. Both redo and pre-undo see the original
// forward delta, including the exact prefix before this journal write.
fn check_prefix(entries: &[Entry], expected: &[(Vec<u8>, Vec<u8>)]) -> io::Result<()> {
    let mut cursor = 0;
    for entry in entries {
        let Entry::KernelRouteRow { table: TABLE, key, old, new } = entry else { continue };
        if let Some(index) = expected.iter().position(|(k, _)| k == key) {
            if index != cursor || old.is_some() || new.as_ref() != Some(&expected[index].1) {
                return Err(invalid());
            }
            cursor += 1;
        }
    }
    if cursor != expected.len() {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn replay(route: &Route, row: &Selected, j: &Journal, now: Observed, entries: &[Entry]) -> io::Result<()> {
    let Some(r) = disclosed(route, row, j)? else { return Ok(()) };
    if r.receipt.decision != now.block {
        return Ok(());
    }
    if row.adverse != Some((now, r.receipt)) {
        return Err(invalid());
    }
    let (_, payer) = r.receipt.filing.funding.ok_or_else(invalid)?;
    let (filing, submitted) = qf1::split_filing_keys(row.claim, r.evidence, payer);
    check_prefix(
        entries,
        &[
            (filing, borsh::to_vec(&(r.evidence, now.block, now.daa))?),
            (submitted, borsh::to_vec(&true)?),
            (native::key(b'F', row.claim.as_byte_slice()), borsh::to_vec(&r.receipt)?),
        ],
    )
}

pub(in crate::palw_state_v2) fn reporter_for_paid(
    state: &State,
    receipt: qf1::RecoveryReceipt,
    actor: Hash64,
    payload: Hash64,
) -> io::Result<Option<bool>> {
    let Some(route) = state.kernel_route.as_ref() else { return Ok(None) };
    let Some(row) = read::<Selected>(route, CLAIM, receipt.claim)? else { return Ok(None) };
    let Some(j) = read_book(route, receipt.claim)? else { return Ok(None) };
    let Some(r) = disclosed(route, &row, &j)? else { return Ok(None) };
    if receipt.evidence != r.evidence {
        return Ok(None);
    }
    Ok(Some(
        receipt.decision == r.receipt.decision
            && receipt.evidence_case == r.receipt.case
            && commitments::recipient(r.claimant, r.prover, actor, payload),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paid_replay_requires_one_fresh_ordered_filing_disclosure_and_ruling() {
        let expected = [(vec![1], vec![4]), (vec![2], vec![5]), (vec![3], vec![6])];
        let write =
            |n: usize, old| Entry::KernelRouteRow { table: TABLE, key: expected[n].0.clone(), old, new: Some(expected[n].1.clone()) };
        assert!(check_prefix(&[write(0, None), write(1, None), write(2, None)], &expected).is_ok());
        assert!(check_prefix(&[write(0, None), write(2, None)], &expected).is_err());
        assert!(check_prefix(&[write(1, None), write(0, None), write(2, None)], &expected).is_err());
        assert!(check_prefix(&[write(0, None), write(1, Some(vec![5])), write(2, None)], &expected).is_err());
        assert!(check_prefix(&[write(0, None), write(1, None), write(2, None), write(2, None)], &expected).is_err());
    }

    fn paid_first() -> (Carrier, TransactionOutpoint, TransactionOutpoint, Part) {
        let (book, last) = upload::test_filing_prefix();
        let mut start = book.entries[&last.case].start.clone();
        let deposit = TransactionOutpoint::new(start.source, 0);
        let fee = TransactionOutpoint::new(start.source, 1);
        start.source = court::accepted::source(deposit).unwrap();
        let event = Carrier {
            profile: book.scope.profile,
            source_daa: 6,
            at: last.accepted,
            source_block: last.origin.block,
            tx: last.accepted.block,
            actor: start.payer,
            ordinary: court::accepted::source(fee).unwrap(),
            receiver: last.fee_recipient,
            locked: Some((start.source, start.quote.total().unwrap())),
            authenticated_input: Some(deposit),
            record: Record::First(start, vec![], vec![]),
        };
        (event, deposit, fee, last)
    }

    #[test]
    fn prepared_receipts_match_the_exact_populated_first_and_continuation_before_enqueue() {
        let (first, deposit, fee, last) = paid_first();
        let claim = first.claim();
        let mut next = first.clone();
        next.tx = Hash64::from_u64_word(128);
        next.at.order += 1;
        next.locked = None;
        let ordinary = TransactionOutpoint::new(deposit.transaction_id, 2);
        next.ordinary = court::accepted::source(ordinary).unwrap();
        next.authenticated_input = Some(ordinary);
        next.record =
            Record::Next { case: last.case, generation: last.generation, index: last.index, origin: last.origin, data: last.data };
        let mut live = [first, next];
        let mut saved: [Carrier; 2] = borsh::from_slice(&borsh::to_vec(&live).unwrap()).unwrap();
        assert!(saved.iter().all(|c| c.authenticated_input.is_none()));
        check_admissions(claim, &saved, &live).unwrap();
        assert!(check_admissions(claim, &saved, &live[..1]).is_err());
        assert!(check_admissions(claim, &saved[..1], &live).is_err());
        assert!(check_admissions(claim, &saved, &saved).is_err());
        saved.swap(0, 1);
        assert!(check_admissions(claim, &saved, &live).is_err());
        saved.swap(0, 1);
        live[0].authenticated_input = Some(fee);
        assert!(check_admissions(claim, &saved, &live).is_err());
        live[0].authenticated_input = Some(deposit);
        live[1].authenticated_input = Some(deposit);
        assert!(check_admissions(claim, &saved, &live).is_err());
        live[1].authenticated_input = Some(ordinary);
        // Only the newly admitted suffix needs an input witness.
        check_admissions(claim, &saved[1..], &live[1..]).unwrap();
        saved[1].receiver = Hash64::from_u64_word(129);
        assert!(check_admissions(claim, &saved, &live).is_err());
    }

    #[test]
    fn paid_refutation_reopens_the_locked_first_input_and_the_ordinary_continuation() {
        let (mut event, deposit, fee, last) = paid_first();
        assert!(funding(&event, fee).is_err());
        let raw = borsh::to_vec(&event).unwrap();
        let retained = borsh::from_slice::<Carrier>(&raw).unwrap();
        assert!(retained.authenticated_input.is_none());
        assert!(retained.same_retained(&event));
        assert_eq!(funding(&retained, deposit).unwrap().funding, Some((deposit, event.actor)));
        event.locked = None;
        event.record =
            Record::Next { case: last.case, generation: last.generation, index: last.index, origin: last.origin, data: last.data };
        assert!(funding(&event, deposit).is_err());
        assert_eq!(funding(&event, fee).unwrap().funding, Some((fee, event.actor)));
    }
}
