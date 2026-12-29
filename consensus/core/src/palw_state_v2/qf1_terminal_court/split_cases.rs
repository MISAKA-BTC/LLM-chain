//! Separately reserved paid local counterevidence. Partial disclosure is the
//! filer's own obligation. Only a fully authenticated successful ruling can
//! affect the Original or its bond.
use super::*;
use sha3::Digest as _;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1;
use crate::palw_tb1::split_filing::{Manifest, Update};
use crate::palw_tb1::winner_capacity::SplitFilingPolicy;

mod progress;
pub(super) mod replay;
#[cfg(test)]
mod recovery_tests;

const CASE: &[u8; 8] = b"G14SCAS1";
const CHUNK: &[u8; 8] = b"G14SPCE1";
const COUNTS: &[u8; 8] = b"G14SCNT2";
// Even a zero count or a detached piece is not a valid GC2CRT03
// reservation. The old and new rows have different payers and deadlines.
pub(super) fn retained(route: &PalwKernelRouteStateV1, claim: Hash64) -> bool {
    [CASE, CHUNK, COUNTS].into_iter().any(|tag| {
        let prefix = public_key(tag, claim);
        route.aux.range((TABLE, prefix.clone())..).next().is_some_and(|((t,k),_)| *t == TABLE && k.starts_with(&prefix))
    })
}

const OPEN: u8 = 0;
const DISMISSED: u8 = 1;
const REFUTED: u8 = 2;
const ABANDONED: u8 = 3;

// Four 64-byte digests, bytes/parts, relation + coordinates, hard DAA, fee.
const MANIFEST_BYTES: usize = 4 * 64 + 4 + 4 + 1 + 4 + 2 + 2 + 4 + 8 + 8;
const HEADER_BYTES: usize = MANIFEST_BYTES + 64 + 64 + 64 + 8 + 8 + 4 + 1 + 8 + 16;
// Block, DAA, paid tx, its prevout, actual fee, then raw evidence.
const PART_META: usize = 64 + 8 + 2 * (64 + 64 + 4 + 64 + 8);

#[derive(Clone, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
struct Header {
    manifest: Manifest,
    chain: [u8; 64],
    opened: Hash64,
    last: Hash64,
    opened_daa: u64,
    last_daa: u64,
    next: u32,
    status: u8,
    released_daa: u64,
    fees: u128,
}

type Payment = (Hash64, u64, MaterialPayment, MaterialPayment);

pub(crate) fn split_case_stock_bytes(witness_bytes: u32, chunk_bytes: u32) -> Option<u64> {
    if witness_bytes == 0 || chunk_bytes == 0 {
        return None;
    }
    let chunks = u64::from(witness_bytes.div_ceil(chunk_bytes));
    Some(72 + 8 + 136 + HEADER_BYTES as u64 + chunks * (140 + PART_META as u64) + u64::from(witness_bytes))
}

fn case_key(tag: &[u8; 8], claim: Hash64, case: Hash64) -> Vec<u8> {
    [tag.as_slice(), claim.as_byte_slice(), case.as_byte_slice()].concat()
}
fn piece_key(claim: Hash64, case: Hash64, index: u32) -> Vec<u8> {
    [case_key(CHUNK, claim, case), index.to_be_bytes().to_vec()].concat()
}
pub(super) fn counts(route: &PalwKernelRouteStateV1, claim: Hash64) -> Result<(u32, u32), &'static str> {
    match route.aux.get(&(TABLE, public_key(COUNTS, claim))) {
        Some(raw) => {
            let (used, open) = borsh::from_slice(raw).map_err(|_| "invalid split case counts")?;
            if open > used { return Err("open split cases exceed accepted cases"); }
            Ok((used, open))
        }
        None => Ok((0, 0)),
    }
}
fn closed(route: &PalwKernelRouteStateV1, claim: Hash64) -> bool {
    [HARD_CLOSED, EXPIRED_HOLD].into_iter().any(|tag| route.aux.contains_key(&(TABLE, public_key(tag, claim))))
}
fn header(route: &PalwKernelRouteStateV1, claim: Hash64, case: Hash64) -> Result<Option<Header>, &'static str> {
    route
        .aux
        .get(&(TABLE, case_key(CASE, claim, case)))
        .map(|raw| borsh::from_slice(raw).map_err(|_| "invalid split case header"))
        .transpose()
}
fn shape(m: &Manifest, p: SplitFilingPolicy) -> bool {
    p.valid()
        && m.bytes >= 20
        && m.bytes <= p.witness_bytes
        && m.parts == m.bytes.div_ceil(p.chunk_bytes)
        && m.min_fee == p.min_fee_per_part
        && m.min_fee > 0
}
fn part_size(m: &Manifest, p: SplitFilingPolicy, index: u32) -> Option<usize> {
    (index < m.parts).then_some(())?;
    Some(usize::try_from(m.bytes.checked_sub(index.checked_mul(p.chunk_bytes)?)?.min(p.chunk_bytes)).ok()?)
}
fn decode_part(raw: &[u8]) -> Result<(Payment, &[u8]), &'static str> {
    let (meta, bytes) = raw.split_at_checked(PART_META).ok_or("short split evidence payment")?;
    Ok((borsh::from_slice(meta).map_err(|_| "invalid split evidence payment")?, bytes))
}
fn part<'a>(route: &'a PalwKernelRouteStateV1, m: &Manifest, case: Hash64, index: u32) -> Result<(Payment, &'a [u8]), &'static str> {
    let raw = route.aux.get(&(TABLE, piece_key(m.claim, case, index))).ok_or("missing split evidence part")?;
    decode_part(raw)
}

fn refutation_notice(route: &PalwKernelRouteStateV1, claim: Hash64, refutation: &Qf1RefutationReceipt) -> Result<Option<u64>, PalwStateV2Error> {
    let bad = || PalwStateV2Error::DeltaMismatch("P2 split refutation differs from its original paid opening");
    let prefix = public_key(CASE, claim);
    let mut eligible = None;
    for ((_, k), raw) in route.aux.range((TABLE, prefix.clone())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(&prefix)) {
        let h: Header = borsh::from_slice(raw).map_err(|_| bad())?;
        if h.status != REFUTED || h.last != refutation.decision { continue; }
        let case = h.manifest.case(&h.chain);
        if k != &case_key(CASE, claim, case) || h.manifest.claim != claim || h.next != h.manifest.parts || h.next == 0
            || refutation.case != h.last || refutation.verdict_marker != h.manifest.verdict(&h.chain, h.last)
            || h.opened_daa > h.last_daa || h.last_daa > h.manifest.hard_until { return Err(bad()); }
        let ((block, daa, paid, _), _) = part(route, &h.manifest, case, h.next - 1).map_err(|_| bad())?;
        if block != refutation.decision || daa != h.last_daa || paid.transaction != refutation.filing.transaction
            || paid.payer != h.manifest.payer || refutation.filing.funding != Some((paid.input, paid.payer))
            || eligible.replace(h.opened_daa).is_some() { return Err(bad()); }
    }
    Ok(eligible)
}

impl PalwChainStateV2 {
    /// Recover the notice opening for the exact fully paid split witness whose last
    /// authenticated transaction caused this selected computational refutation.
    pub(in crate::palw_state_v2) fn qf1_split_refutation_notice(
        &self, claim: Hash64, refutation: &Qf1RefutationReceipt,
    ) -> Result<Option<u64>, PalwStateV2Error> {
        self.kernel_route.as_ref().map(|r| refutation_notice(r, claim, refutation)).transpose().map(Option::flatten)
    }

    pub(crate) fn qf1_split_usage(&self, claim: Hash64) -> Result<(u32, u32, u32, u64, impl serde::Serialize), &'static str> {
        if selected_v3::protected(self, claim) {
            return Err("GC2CRT03 uploads require the original dedicated fee and progress records");
        }
        let p = self.qf1_split_filing_policy(claim).ok_or("missing signed split filing contract")?;
        let route = self.kernel_route.as_ref().ok_or("missing split filing state")?;
        let work = progress::remaining(route, claim, p, true)?;
        Ok((work.used, work.open, work.unused, p.reserved_bytes()?, work))
    }

    pub fn qf1_split_open(&self, claim: Hash64) -> bool {
        self.kernel_route.as_ref().is_some_and(|r| counts(r, claim).map_or(true, |(_, active)| active > 0))
    }

    pub fn qf1_split_room(&self, claim: Hash64, p: SplitFilingPolicy) -> bool {
        !selected_v3::protected(self, claim) && self.qf1_split_filing_policy(claim) == Some(p)
            && self.kernel_route.as_ref().and_then(|r| progress::remaining(r, claim, p, false).ok()).is_some_and(|w| w.unused > 0)
    }
    pub fn qf1_split_next(&self, claim: Hash64, case: Hash64) -> Result<Option<(Manifest, Hash64, u32)>, &'static str> {
        let Some(route) = &self.kernel_route else { return Ok(None) };
        if selected_v3::protected_route(route, claim) {
            return Err("GC2CRT03 is not an independently paid G14SPLT1 prefix");
        }
        let Some(h) = header(route, claim, case)? else { return Ok(None) };
        let policy = self.qf1_split_filing_policy(claim).ok_or("missing split contract")?;
        if h.status != OPEN || h.released_daa != 0 || closed(route, claim) || h.next == 0 || h.next >= h.manifest.parts
            || h.manifest.claim != claim || h.manifest.case(&h.chain) != case || !shape(&h.manifest, policy)
            || progress::remaining(route, claim, policy, false)?.open == 0
        {
            return Err("split upload closed or inconsistent");
        }
        Ok(Some((h.manifest, h.manifest.payer, h.next)))
    }
    // The payer resumes from exactly the same ordered payments and bytes
    // used on final admission, cold import and compaction undo. Do not
    // reassemble or hash an extra copy just to compare an open prefix.
    fn visit_paid_split_prefix(
        &self, claim: Hash64, case: Hash64, m: &Manifest, mut visit: impl FnMut(&[u8]),
    ) -> Result<(), &'static str> {
        let route = self.kernel_route.as_ref().ok_or("missing split state")?;
        let (saved, _, _) = self.qf1_split_next(claim, case)?.ok_or("missing partial witness")?;
        let h = header(route, claim, case)?.ok_or("missing partial witness")?;
        let p = self.qf1_split_filing_policy(claim).ok_or("missing split contract")?;
        let clock = self.qf1_deadlines(claim).ok_or("missing split clock")?;
        if saved != *m || m.hard_until != clock.hard_until || h.opened_daa < clock.accepted
            || self.qf1_original_receipt(claim).map(|r| r.0) != Some(m.original)
            || (!super::super::court6h::split_uses_rate_clock(route, claim)
                && (h.opened_daa > clock.notice_until || h.last_daa > clock.hard_until))
        {
            return Err("invalid open split case");
        }
        validate_parts(&h, p, None, |i| {
            let raw = route.aux.get(&(TABLE, piece_key(claim, case, i)))?;
            let bytes = raw.get(PART_META..)?;
            if bytes.len() != part_size(m, p, i)? { return None; }
            visit(bytes);
            Some(raw.as_slice())
        }).map_err(|_| "invalid paid split witness prefix")?;
        Ok(())
    }

    pub(crate) fn qf1_split_prefix_matches(&self, m: &Manifest, case: Hash64, prefix: &[u8]) -> Result<bool, &'static str> {
        let mut tail = Some(prefix);
        self.visit_paid_split_prefix(m.claim, case, m, |bytes| {
            tail = tail.and_then(|rest| rest.strip_prefix(bytes));
        })?;
        Ok(tail == Some(&[][..]))
    }

    pub fn qf1_split_witness_prefix(&self, claim: Hash64, case: Hash64, m: &Manifest) -> Result<Vec<u8>, &'static str> {
        let mut out = Vec::new();
        self.visit_paid_split_prefix(claim, case, m, |bytes| out.extend_from_slice(bytes))?;
        Ok(out)
    }
}

// Returning the existing funded ruling lets the enclosing Court fold perform
// its normal attribution and economic settlement in this same reversible delta.
pub(super) fn fold(
    builder: &mut TransitionBuilder<'_>,
    parent: Option<Hash64>,
    point: &PalwBlockContextV2,
    u: Update,
) -> Result<Option<(Qf1TerminalRuling, Qf1FilingSource)>, PalwStateV2Error> {
    let bad = PalwStateV2Error::DeltaMismatch;
    let m = &u.manifest;
    let reference = u.reference_payment;
    let p = builder.state.qf1_split_filing_policy(m.claim).ok_or(bad("missing signed split filing contract"))?;
    let clock = builder.state.qf1_deadlines(m.claim).ok_or(bad("missing split filing clocks"))?;
    if builder.state.fast_court_window(m.claim).map_err(|_|bad("invalid ms Court contract"))?.is_some_and(|w|!w.filing_open()){
        return Err(bad("split filing after its signed ms stage"));
    }
    let (source, signer) = u.filing.funding.ok_or(bad("split filing has no authenticated payer"))?;
    if parent != Some(u.parent)
        || u.block != point.block
        || signer != u.payer
        || reference.payer != signer
        || reference.fee == 0
        || reference.input == source
        || reference.transaction == u.filing.transaction
        || signer != m.payer
        || u.fee < p.min_fee_per_part
        || !shape(m, p)
        || u.case != m.case(&u.chain)
        || m.hard_until != clock.hard_until
        || !builder.state.qf1_case_window_open_at(m.claim,clock.hard_until.saturating_add(1),point.daa_score)
        || builder.state.qf1_original_receipt(m.claim).map(|r| r.0) != Some(m.original)
        || builder.state.qf1_court_status(m.claim).refuted
        || Qf1TerminalRelation::from_code(m.relation) != Some(Qf1TerminalRelation::TirLane)
        || Some(u.part.len()) != part_size(m, p, u.index)
    {
        return Err(bad("split filing differs from signed contract"));
    }
    let route = builder.state.kernel_route.as_ref().ok_or(bad("missing split state"))?;
    if closed(route, m.claim) {
        return Err(bad("split filing against a closed Court"));
    }
    let work = progress::remaining(route, m.claim, p, false).map_err(bad)?;
    let (mut used, mut active) = (work.used, work.open);
    let mut h = match header(route, m.claim, u.case).map_err(bad)? {
        Some(h)
            if h.manifest == *m && h.chain == u.chain && h.status == OPEN && h.released_daa == 0 && h.last_daa <= point.daa_score =>
        {
            h
        }
        Some(_) => return Err(bad("split filing changed or ended")),
        None => {
            if u.index != 0 || !builder.state.qf1_notice_open_at(m.claim,point.daa_score) || used >= p.cases_per_claim {
                return Err(bad("split case admission closed"));
            }
            used = used.checked_add(1).ok_or(bad("split case count overflow"))?;
            active = active.checked_add(1).ok_or(bad("split case count overflow"))?;
            Header {
                manifest: m.clone(),
                chain: u.chain,
                opened: point.block,
                last: point.block,
                opened_daa: point.daa_score,
                last_daa: point.daa_score,
                next: 0,
                status: OPEN,
                released_daa: 0,
                fees: 0,
            }
        }
    };
    if h.next != u.index || route.aux.contains_key(&(TABLE, piece_key(m.claim, u.case, u.index))) {
        return Err(bad("repeated or out-of-order split part"));
    }
    h.next += 1;
    let complete = h.next == m.parts;
    if !complete && u.ruling.is_some() {
        return Err(bad("premature split ruling"));
    }
    if complete {
        if let Some(r) = &u.ruling
            && (!r.refuted
                || r.original != m.claim
                || r.case != point.block
                || r.deadline != clock.hard_until.checked_add(1).ok_or(bad("split deadline overflow"))?)
        {
            return Err(bad("split ruling mismatch"));
        }
        // The native verifier checked the digest and deterministically replayed
        // this exact final stream prior to constructing the opaque update.
        active = active.checked_sub(1).ok_or(bad("split active count underflow"))?;
        h.status = if u.ruling.is_some() { REFUTED } else { DISMISSED };
    }
    h.last = point.block;
    h.last_daa = point.daa_score;
    h.fees = h.fees.checked_add(u128::from(u.fee) + u128::from(reference.fee)).ok_or(bad("split fee overflow"))?;
    let mut raw = borsh::to_vec(&(
        point.block,
        point.daa_score,
        MaterialPayment { transaction: u.filing.transaction, input: source, payer: signer, fee: u.fee },
        reference,
    ))
    .map_err(|_| bad("split fee encoding"))?;
    raw.extend_from_slice(&u.part);
    builder.write_kernel_row(TABLE, piece_key(m.claim, u.case, u.index), Some(raw))?;
    builder.write_kernel_row_encoded_v1(TABLE, &case_key(CASE, m.claim, u.case), Some(&h))?;
    builder.write_kernel_row_encoded_v1(TABLE, &public_key(COUNTS, m.claim), Some(&(used, active)))?;
    Ok(u.ruling.map(|r| (r, u.filing)))
}

fn cases(route: &PalwKernelRouteStateV1, claim: Hash64) -> Vec<Vec<u8>> {
    let prefix = public_key(CASE, claim);
    route
        .aux
        .range((TABLE, prefix.clone())..)
        .take_while(|((t, k), _)| *t == TABLE && k.starts_with(&prefix))
        .map(|((_, k), _)| k.clone())
        .collect()
}

pub(super) fn expire(builder: &mut TransitionBuilder<'_>, claim: Hash64) -> Result<(), PalwStateV2Error> {
    let bad = PalwStateV2Error::DeltaMismatch;
    let Some(route) = &builder.state.kernel_route else { return Ok(()) };
    let (used, active) = counts(route, claim).map_err(bad)?;
    if active == 0 {
        return Ok(());
    }
    let mut closed = 0;
    for key in cases(route, claim) {
        let mut h: Header =
            builder.state.kernel_route.as_ref().and_then(|r| r.aux_row(TABLE, &key)).ok_or(bad("invalid split header"))?;
        if h.status == OPEN {
            h.status = ABANDONED;
            closed += 1;
            builder.write_kernel_row_encoded_v1(TABLE, &key, Some(&h))?;
        }
    }
    if closed != active {
        return Err(bad("split active count differs from expiring cases"));
    }
    builder.write_kernel_row_encoded_v1(TABLE, &public_key(COUNTS, claim), Some(&(used, 0u32)))
}

pub(super) fn release(builder: &mut TransitionBuilder<'_>, claim: Hash64, now: u64) -> Result<(), PalwStateV2Error> {
    let bad = PalwStateV2Error::DeltaMismatch;
    let Some(route) = &builder.state.kernel_route else { return Ok(()) };
    for k in cases(route, claim) {
        let r = builder.state.kernel_route.as_ref().ok_or(bad("missing split state"))?;
        let mut h: Header = r.aux_row(TABLE, &k).ok_or(bad("invalid split header"))?;
        if h.status == OPEN {
            return Err(bad("premature split evidence release"));
        }
        if h.released_daa != 0 {
            continue;
        }
        let id = h.manifest.case(&h.chain);
        for n in 0..h.next {
            builder.write_kernel_row(TABLE, piece_key(claim, id, n), None)?;
        }
        h.released_daa = now;
        builder.write_kernel_row_encoded_v1(TABLE, &k, Some(&h))?;
    }
    Ok(())
}

pub(super) fn scan<R: std::io::Read>(k: &[u8], frame: &mut NativeWireReaderV1<R>) -> Option<std::io::Result<NativeWireShapeV1>> {
    let n = frame.remaining();
    let ok = if k.starts_with(CASE) {
        k.len() == 136 && n == HEADER_BYTES as u64
    } else if k.starts_with(COUNTS) {
        k.len() == 72 && n == 8
    } else if k.starts_with(CHUNK) {
        k.len() == 140 && n > PART_META as u64 && n <= (PART_META + crate::palw_qf1::hex64_history::PARAM_FRAGMENT_BYTES) as u64
    } else {
        return None;
    };
    Some(if ok { frame.skip(n).map(|_| NativeWireShapeV1::default()) } else { Err(std::io::ErrorKind::InvalidData.into()) })
}

// One part per marker. Replaying an adjacent marker or either of its
// prevouts cannot extend a prefix, even with identical DAA scores. The
// complete selected UTXO check remains authoritative across all blocks.
fn new_payment_pair(prior: Payment, block: Hash64, filing: MaterialPayment, reference: MaterialPayment) -> bool {
    let (previous, _, first, second) = prior;
    previous != block && [first, second].into_iter().all(|old| {
        [filing, reference].into_iter().all(|new| old.transaction != new.transaction && old.input != new.input)
    })
}

/// The selected prefix, the last paid update and the reverse of a
/// compaction must all reconstruct the same ordered witness and fee total.
fn validate_parts<'a>(
    h: &Header,
    p: SplitFilingPolicy,
    receipt: Option<Qf1RefutationReceipt>,
    mut read: impl FnMut(u32) -> Option<&'a [u8]>,
) -> std::io::Result<Option<Hash64>> {
    let err = || std::io::Error::new(std::io::ErrorKind::InvalidData, "split witness differs from paid parts");
    let m = &h.manifest;
    let mut fees = 0u128;
    let complete = h.next == m.parts;
    let mut stream = crate::palw_tb1::split_filing::WitnessDigest::new();
    let mut evidence = (h.status == REFUTED).then(|| m.evidence_hasher());
    let mut previous = h.opened_daa;
    let mut preceding: Option<Payment> = None;
    for i in 0..h.next {
        let ((block, daa, filing, reference), data) = decode_part(read(i).ok_or_else(err)?).map_err(|_| err())?;
        if filing.payer != m.payer
            || reference.payer != m.payer
            || reference.fee == 0
            || reference.transaction == filing.transaction
            || reference.input == filing.input
            || filing.fee < m.min_fee
            || part_size(m, p, i) != Some(data.len())
            || (i != 0 && block == h.opened)
            || (i + 1 != h.next && block == h.last)
            || preceding.is_some_and(|prior| !new_payment_pair(prior, block, filing, reference))
            || daa < previous
            || daa > h.last_daa
            || (i == 0 && (block != h.opened || daa != h.opened_daa))
            || (i == h.next - 1 && (block != h.last || daa != h.last_daa))
        {
            return Err(err());
        }
        if i == h.next - 1 && h.status == REFUTED {
            let expected = Qf1RefutationReceipt {
                case: block, decision: block, verdict_marker: m.verdict(&h.chain, block),
                filing: Qf1FilingSource { transaction: filing.transaction, funding: Some((filing.input, m.payer)) },
            };
            if receipt != Some(expected) { return Err(err()); }
        }
        preceding = Some((block, daa, filing, reference));
        previous = daa;
        fees += u128::from(filing.fee) + u128::from(reference.fee);
        if complete { stream.push(data); }
        if let Some(digest) = &mut evidence { digest.update(data); }
    }
    if fees != h.fees || (complete && !stream.matches(m)) { return Err(err()); }
    Ok(evidence.map(|digest| Hash64::from_bytes(digest.finalize().into())))
}

/// A clocked split verdict enters the first filing and its paid source in
/// the same transition. A later release retains that original entitlement.
fn check_evidence(
    route: &PalwKernelRouteStateV1, h: &Header, digest: Option<Hash64>, delta: Option<&PalwStateDeltaV2>,
) -> std::io::Result<()> {
    if h.status != REFUTED { return Ok(()); }
    let invalid = || std::io::Error::new(std::io::ErrorKind::InvalidData, "split filing differs from selected BMR1 evidence");
    let claim = h.manifest.claim;
    let evidence = match digest {
        Some(id) => id,
        None if h.released_daa != 0 => super::super::bmr1::qf1::filing_from_route(route, claim)?.0,
        None => return Err(invalid()),
    };
    let (filing, submitted) = super::super::bmr1::qf1::split_filing_keys(claim, evidence, h.manifest.payer);
    let expected = (evidence, h.last, h.last_daa);
    if let Some(delta) = delta.filter(|d| d.point.block == h.last) {
        let mut found = (false, false);
        for entry in &delta.entries {
            let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } = entry else { continue };
            if *key == filing {
                if found.0 || old.is_some() || borsh::from_slice::<(Hash64, Hash64, u64)>(new.as_deref().ok_or_else(invalid)?)? != expected {
                    return Err(invalid());
                }
                found.0 = true;
            } else if *key == submitted {
                if found.1 || old.is_some() || !borsh::from_slice::<bool>(new.as_deref().ok_or_else(invalid)?)? {
                    return Err(invalid());
                }
                found.1 = true;
            }
        }
        if found != (true, true) { return Err(invalid()); }
    } else if route.aux_row::<(Hash64, Hash64, u64)>(TABLE, &filing) != Some(expected)
        || route.aux_row::<bool>(TABLE, &submitted) != Some(true)
    {
        return Err(invalid());
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn validate_snapshot(r: &PalwKernelRouteStateV1) -> std::io::Result<()> {
    let err = || std::io::Error::new(std::io::ErrorKind::InvalidData, "inconsistent funded split witness");
    // CASE keys sort by claim. Keep a single running total and count
    // distinct owners so that even orphan COUNTS rows cannot survive.
    let mut current = None;
    let mut total = (0u32, 0u32);
    let mut owners = 0usize;
    for tag in [CASE, CHUNK, COUNTS] {
        for ((_, k), raw) in r.aux.range((TABLE, tag.to_vec())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(tag)) {
            let claim = Hash64::try_from_slice(k.get(8..72).ok_or_else(err)?).map_err(|_| err())?;
            if selected_v3::protected_route(r, claim) { return Err(err()); }
            let p = super::split_filing_policy(r, claim).ok_or_else(err)?;
            if tag == COUNTS {
                if k.len() != 72 { return Err(err()); }
                owners = owners.checked_sub(1).ok_or_else(err)?;
                continue;
            }
            let id = Hash64::try_from_slice(k.get(72..136).ok_or_else(err)?).map_err(|_| err())?;
            if tag == CHUNK {
                let index = u32::from_be_bytes(k.get(136..).and_then(|s| s.try_into().ok()).ok_or_else(err)?);
                let h = header(r, claim, id).map_err(|_| err())?.ok_or_else(err)?;
                if h.released_daa != 0 || index >= h.next {
                    return Err(err());
                }
                continue;
            }
            if k.len() != 136 || raw.len() != HEADER_BYTES {
                return Err(err());
            }
            let h: Header = borsh::from_slice(raw)?;
            let m = &h.manifest;
            let clock: Deadlines = r.aux_row(TABLE, &public_key(CLOCKS, claim)).ok_or_else(err)?;
            let (original, _): (Hash64, u64) = r.aux_row(TABLE, &key(b'R', &claim.as_bytes())).ok_or_else(err)?;
            let fast = super::super::court6h::split_snapshot_clock(r, claim, h.opened_daa, h.released_daa != 0)?;
            let receipt = super::checked_first_refutation(r, claim).map_err(|_| err())?;
            if m.claim != claim
                || m.original != original
                || m.case(&h.chain) != id
                || !shape(m, p)
                || m.hard_until != clock.hard_until
                || Qf1TerminalRelation::from_code(m.relation) != Some(Qf1TerminalRelation::TirLane)
                || h.opened_daa < clock.accepted
                || h.last_daa < h.opened_daa
                || (h.released_daa != 0 && h.released_daa < h.last_daa)
                || (!fast && (h.opened_daa > clock.notice_until || h.last_daa > clock.hard_until
                    || (h.released_daa != 0 && (h.released_daa <= clock.material_until || h.released_daa <= clock.hard_until))))
                || h.next == 0
                || h.next > m.parts
                || h.fees < u128::from(h.next) * (u128::from(m.min_fee) + 1)
                || (h.next == 1 && (h.opened != h.last || h.opened_daa != h.last_daa))
                || match h.status {
                    OPEN => h.next == m.parts || h.released_daa != 0 || closed(r, claim) || receipt.is_some(),
                    ABANDONED => h.next == m.parts || (receipt.is_none() && (fast || !closed(r, claim))),
                    DISMISSED | REFUTED => h.next != m.parts,
                    _ => true,
                }
            {
                return Err(err());
            }
            if current != Some(claim) {
                if let Some(previous) = current
                    && counts(r, previous).map_err(|_| err())? != total { return Err(err()); }
                current = Some(claim);
                total = (0, 0);
                owners += 1;
            }
            total.0 = total.0.checked_add(1).ok_or_else(err)?;
            if total.0 > p.cases_per_claim {
                return Err(err());
            }
            if h.status == OPEN {
                total.1 += 1;
            }
            if h.status == REFUTED {
                let receipt = receipt.ok_or_else(err)?;
                if receipt.decision != h.last
                    || receipt.case != h.last
                    || receipt.verdict_marker != m.verdict(&h.chain, h.last)
                    || receipt.filing.funding.map(|(_, payer)| payer) != Some(m.payer)
                {
                    return Err(err());
                }
            }
            let evidence = if h.released_daa != 0 {
                None
            } else {
                validate_parts(&h, p, receipt, |i| r.aux.get(&(TABLE, piece_key(claim, id, i))).map(Vec::as_slice))?
            };
            check_evidence(r, &h, evidence, None)?;
        }
    }
    if owners != 0 || current.is_some_and(|last| counts(r, last) != Ok(total)) {
        return Err(err());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreadable_or_impossible_split_counts_hold_awards_until_reconciled() {
        let h = Hash64::from_u64_word;
        let claim = h(1);
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(crate::palw_kernel_route_v1::PalwKernelRouteStateV1::new(
            crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(h(7), h(8)), None, Default::default()));
        for (bytes, held) in [
            (vec![255], true),
            (borsh::to_vec(&(0u32, 1u32)).unwrap(), true),
            (borsh::to_vec(&(1u32, 1u32)).unwrap(), true),
            (borsh::to_vec(&(1u32, 0u32)).unwrap(), false),
        ] {
            state.kernel_route.as_mut().unwrap().aux.insert((TABLE, public_key(COUNTS, claim)), bytes);
            assert_eq!(state.qf1_split_open(claim), held);
            assert_eq!(state.qf1_terminal_blocks_award(claim), held);
            assert!(!state.qf1_terminal_blocks_award(h(2)));
        }
    }

    #[test]
    fn split_prefix_restores_with_both_fee_sources_and_preserves_independent_quota() {
        let id = |n| Hash64::from_bytes([n; 64]);
        let (claim, original, payer) = (id(1), id(2), id(3));
        let p = SplitFilingPolicy { from_daa: 1, cases_per_claim: 1, witness_bytes: 100, chunk_bytes: 20, min_fee_per_part: 10 };
        let clock = Deadlines {
            accepted: 3,
            notice_until: 10,
            hard_until: 20,
            material_until: 30,
            liability_until: 40,
            evidence_bytes: 1,
            source_body_bytes: 1,
            max_position_tiles: 1,
        };
        let m = Manifest {
            claim,
            original,
            digest: id(4),
            bytes: 40,
            parts: 2,
            relation: Qf1TerminalRelation::TirLane.code(),
            position: 1,
            layer: 1,
            node: 1,
            lane: 1,
            hard_until: 20,
            payer,
            min_fee: 10,
        };
        let case = m.case(&[6; 64]);
        let mut route = PalwKernelRouteStateV1::new(
            crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(id(5), id(6)),
            None,
            Default::default(),
        );
        let h = Header {
            manifest: m,
            chain: [6; 64],
            opened: id(7),
            last: id(7),
            opened_daa: 4,
            last_daa: 4,
            next: 1,
            status: OPEN,
            released_daa: 0,
            fees: 12,
        };
        let hraw = borsh::to_vec(&h).unwrap();
        assert_eq!(hraw.len(), HEADER_BYTES);
        let paid =
            |n, fee| MaterialPayment { input: crate::tx::TransactionOutpoint::new(id(n), 0), transaction: id(n + 1), payer, fee };
        let mut part = borsh::to_vec(&(id(7), 4u64, paid(8, 10), paid(10, 2))).unwrap();
        assert_eq!(part.len(), PART_META);
        part.extend([0; 20]);
        let k = piece_key(claim, case, 0);
        for (key, raw) in [
            (public_key(COUNTS, claim), borsh::to_vec(&(1u32, 1u32)).unwrap()),
            (key(b'R', &claim.as_bytes()), borsh::to_vec(&(original, 10u64)).unwrap()),
            (public_key(CLOCKS, claim), borsh::to_vec(&clock).unwrap()),
            (public_key(SPLIT_FILING_CONTRACT, claim), borsh::to_vec(&p).unwrap()),
            (case_key(CASE, claim, case), hraw),
            (k.clone(), part.clone()),
            (public_key(OPENING_COUNT, claim), borsh::to_vec(&u64::MAX).unwrap()),
        ] {
            route.aux.insert((TABLE, key), raw);
        }
        validate_snapshot(&route).unwrap();
        assert_eq!(split_case_stock_bytes(40, 20), Some((80 + 136 + HEADER_BYTES + 2 * (140 + PART_META) + 40) as u64));
        let work = progress::remaining(&route, claim, p, true).unwrap();
        assert_eq!((work.used, work.open, work.unused), (1, 1, 0));
        assert_eq!((work.retained_body_bytes, work.open_body_bytes_left), (20, 20));
        assert_eq!((work.reserved_fragment_turns_left, work.reserved_decision_turns_left), (1, 1));
        assert_eq!(work.open_final_stream_verification_units, 40 + 2 * crate::palw_tb1::split_filing::SPLIT_HEADER_BYTES as u64);
        let more = SplitFilingPolicy { cases_per_claim: 2, ..p };
        let work = progress::remaining(&route, claim, more, false).unwrap();
        assert_eq!((work.unused_fragment_allowance, work.reserved_fragment_turns_left, work.reserved_decision_turns_left), (5, 6, 2));
        let mut sibling = route.clone();
        let abandoned = Header { status: ABANDONED, ..h.clone() };
        sibling.aux.insert((TABLE, case_key(CASE, claim, case)), borsh::to_vec(&abandoned).unwrap());
        sibling.aux.insert((TABLE, public_key(COUNTS, claim)), borsh::to_vec(&(1u32, 0u32)).unwrap());
        let closed = progress::remaining(&sibling, claim, p, false).unwrap();
        assert_eq!((closed.open, closed.unused, closed.reserved_fragment_turns_left, closed.retained_body_bytes), (0, 0, 0, 20));
        let mut sibling = route.clone();
        sibling.aux.remove(&(TABLE, k.clone()));
        assert!(progress::remaining(&sibling, claim, p, true).is_err());
        sibling.aux.insert((TABLE, public_key(COUNTS, claim)), borsh::to_vec(&(0u32, 0u32)).unwrap());
        assert!(progress::remaining(&sibling, claim, p, false).is_err());
        let before = route.clone();
        let mut terminal = h.clone();
        terminal.status = REFUTED;
        terminal.next = terminal.manifest.parts;
        terminal.last = id(15);
        terminal.last_daa = clock.hard_until;
        let last_paid = paid(21, 10);
        let reference = paid(23, 2);
        let mut last_chunk = borsh::to_vec(&(terminal.last, terminal.last_daa, last_paid, reference)).unwrap();
        last_chunk.extend([0; 20]);
        let mut receipt = Qf1RefutationReceipt {
            case: terminal.last, decision: terminal.last, verdict_marker: m.verdict(&terminal.chain, terminal.last),
            filing: crate::palw_tb1::qf1_terminal_carrier::Qf1FilingSource {
                transaction: last_paid.transaction, funding: Some((last_paid.input, payer)),
            },
        };
        assert_eq!(refutation_notice(&route, claim, &receipt).unwrap(), None);
        let header_key = (TABLE, case_key(CASE, claim, case));
        let last_key = (TABLE, piece_key(claim, case, 1));
        route.aux.insert(header_key.clone(), borsh::to_vec(&terminal).unwrap());
        assert!(refutation_notice(&route, claim, &receipt).is_err());
        route.aux.insert(last_key.clone(), last_chunk);
        assert_eq!(refutation_notice(&route, claim, &receipt).unwrap(), Some(h.opened_daa));
        let replay = route.clone();
        receipt.filing.funding = Some((last_paid.input, id(99)));
        assert!(refutation_notice(&replay, claim, &receipt).is_err());
        receipt.filing.funding = Some((last_paid.input, payer));
        terminal.last_daa += 1;
        route.aux.insert(header_key, borsh::to_vec(&terminal).unwrap());
        assert!(refutation_notice(&route, claim, &receipt).is_err());
        assert_eq!(refutation_notice(&replay, claim, &receipt).unwrap(), Some(h.opened_daa));
        route = before.clone();
        route.aux.remove(&(TABLE, k.clone()));
        assert!(validate_snapshot(&route).is_err());
        route.aux.insert((TABLE, k), part);
        validate_snapshot(&route).unwrap();
        assert_eq!(route.aux, before.aux);
        route.aux.insert((TABLE, public_key(COUNTS, claim)), borsh::to_vec(&(0u32, 0u32)).unwrap());
        assert!(validate_snapshot(&route).is_err());
    }
}
