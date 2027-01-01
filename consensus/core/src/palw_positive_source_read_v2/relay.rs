//! Local, bounded operator projection of existing native Case rows.
//! Not a new lifecycle carrier or authority. The SDK must still reopen the
//! original accepted transactions and check each signed commitment.
use super::PositiveSourceReadErrorV2 as E;
use crate::{
    palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_pending_requests_v1},
    palw_positive_assignment_funds_v2::{
        assignment_tx_precedes_v2, case_service_position_v2, check_case_relay_continuation_account_v2, native_assignment_outpoint_v2,
    },
    palw_positive_court_v2::coordinator::assignment_body::MAX_ASSIGNMENT_DECODE_HEAP_BYTES_V2,
    tx::TransactionOutpoint,
};
use borsh::BorshDeserialize;
use misaka_palw_positive_contract::{
    assignment::{
        funding_relay::RelayFundingPurposeV2,
        funding_relay_rows::{
            FUNDING_RELAY_CHARGE_BYTES_V2, FundingRelayAuthorizationRowV2 as Auth, FundingRelayCarrierFeesV2 as Fees,
            FundingRelayCustodyRowV2 as Custody,
        },
        rows::AssignmentRow,
    },
    rows::{AcceptedOrigin, CaseRow, FundingRow},
};
use std::io::{self, Write};

// Response size limits only. No change to the accepted contract or DB.
pub const CASE_RELAY_PAGE_BYTES_V2: usize = 512 * 1024;
pub const CASE_RELAY_READ_BYTES_V2: usize = MAX_ASSIGNMENT_DECODE_HEAP_BYTES_V2 as usize;
pub type CaseRelayPairV2 = (Auth, Custody, Fees);

pub struct CaseRelayInputsV2 {
    pub assignment: AssignmentRow,
    pub case: CaseRow,
    pub funding: FundingRow,
    pub open_raw: Vec<u8>,
    pub bound: CaseRelayPairV2,
    pub pending: Option<CaseRelayPairV2>,
    /// Both CaseC rows absent for this exact point in the same selected
    /// read. Neither a missing page nor an unqueried point sets this.
    pub vacant: Option<TransactionOutpoint>,
    pub spends: Vec<AcceptedOrigin>,
}

fn bad() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

fn pair(input: &mut &[u8]) -> io::Result<CaseRelayPairV2> {
    let auth = Auth::deserialize_reader(input)?;
    let custody = Custody::deserialize_reader(input)?;
    custody.check_pair(&auth).map_err(|_| bad())?;
    let fees = Fees::from_archive_bytes(&<[u8; FUNDING_RELAY_CHARGE_BYTES_V2]>::deserialize_reader(input)?).map_err(|_| bad())?;
    if auth.terms.funding_purpose != RelayFundingPurposeV2::CaseC
        || auth.carrier_charge_material(fees).ok() != Some(auth.metadata_charge)
    {
        return Err(bad());
    }
    Ok((auth, custody, fees))
}

// Read the length before allocating. The remaining suffix has exactly one
// fixed-width position per op12, not one entry per paid opening.
fn variable(
    input: &[u8],
    mut previous: AcceptedOrigin,
    last: AcceptedOrigin,
    paid_units: u64,
) -> io::Result<(Vec<u8>, Vec<AcceptedOrigin>)> {
    let mut raw = input;
    let len = u32::deserialize_reader(&mut raw)? as usize;
    let (open, mut suffix) = raw.split_at_checked(len).ok_or_else(bad)?;
    const ORIGIN: usize = 3 * 64 + 2 * 4 + 2 * 8;
    let count = suffix.len() / ORIGIN;
    if len == 0 || suffix.len() % ORIGIN != 0 || count as u64 > paid_units || (count == 0) != (paid_units == 0) {
        return Err(bad());
    }
    let mut spends = Vec::new();
    spends.try_reserve_exact(count).map_err(|_| io::ErrorKind::WouldBlock)?;
    for _ in 0..count {
        let at = AcceptedOrigin::deserialize_reader(&mut suffix)?;
        if at.event_ordinal != 0 || at.accepted_tx_ordinal == 0 || !assignment_tx_precedes_v2(previous, at) {
            return Err(bad());
        }
        previous = at;
        spends.push(at);
    }
    if previous != last || !suffix.is_empty() {
        return Err(bad());
    }
    let mut copy = Vec::new();
    copy.try_reserve_exact(len).map_err(|_| io::ErrorKind::WouldBlock)?;
    copy.extend_from_slice(open);
    Ok((copy, spends))
}

// Preserve the two Borsh Option encodings. An older reader rejects tag
// 2 as an invalid Option instead of silently treating it as unqueried.
const VACANT: u8 = 2;

fn lookup(
    input: &mut &[u8],
    queried: Option<TransactionOutpoint>,
) -> io::Result<(Option<CaseRelayPairV2>, Option<TransactionOutpoint>)> {
    match (u8::deserialize_reader(input)?, queried) {
        (0, None) => Ok((None, None)),
        (1, Some(point)) => {
            let pending = pair(input)?;
            if native_assignment_outpoint_v2(pending.0.terms.funding_outpoint) != point {
                return Err(bad());
            }
            Ok((Some(pending), None))
        }
        (VACANT, Some(point)) if point.index == 1 && point.transaction_id != crate::Hash64::default() => {
            if TransactionOutpoint::deserialize_reader(input)? != point {
                return Err(bad());
            }
            Ok((None, Some(point)))
        }
        _ => Err(bad()),
    }
}

impl CaseRelayInputsV2 {
    pub fn decode(mut input: &[u8], pending_point: Option<TransactionOutpoint>, paid_units: u64) -> io::Result<Self> {
        if input.len() > CASE_RELAY_READ_BYTES_V2 {
            return Err(bad());
        }
        let assignment = AssignmentRow::deserialize_reader(&mut input)?;
        let case = CaseRow::deserialize_reader(&mut input)?;
        let funding = FundingRow::deserialize_reader(&mut input)?;
        let bound = pair(&mut input)?;
        let (pending, vacant) = lookup(&mut input, pending_point)?;
        let last = case_service_position_v2(&funding).map_err(|_| bad())?;
        if bound.0.terms.assignment != assignment.id()
            || Some(bound.0.terms.funding_outpoint) != funding.current_outpoint
            || bound.1.binding.is_none_or(|b| {
                b.origin != last || b.original_funding != funding.original_outpoint || b.original_contract != funding.consent.id().0
            })
            || vacant.is_some_and(|p| {
                p == native_assignment_outpoint_v2(funding.original_outpoint)
                    || p == native_assignment_outpoint_v2(bound.0.terms.funding_outpoint)
            })
        {
            return Err(bad());
        }
        if let Some((auth, custody, _)) = &pending {
            if custody.binding.is_some() {
                return Err(bad());
            }
            check_case_relay_continuation_account_v2(&auth.terms, &assignment, &funding, auth.origin).map_err(|_| bad())?;
        }
        let (open_raw, spends) = variable(input, funding.funding_origin, last, paid_units)?;
        Ok(Self { assignment, case, funding, bound, pending, vacant, open_raw, spends })
    }
}

/// Project a single range directly from borrowed records. Retain no
/// multi-page cursor or duplicate of the complete original Open at the node.
pub struct CaseRelayPageV2 {
    bytes: Vec<u8>,
    offset: usize,
    total: usize,
    _lease: NativeDemandLeaseV1,
}
impl CaseRelayPageV2 {
    /// Only the owner of the selected read can supply an explicit vacancy.
    pub fn write_lookup(
        out: &mut impl Write,
        pending: Option<&CaseRelayPairV2>,
        vacant: Option<TransactionOutpoint>,
    ) -> io::Result<()> {
        match (pending, vacant) {
            (value, None) => borsh::to_writer(out, &value),
            (None, Some(point)) if point.index == 1 && point.transaction_id != crate::Hash64::default() => {
                borsh::to_writer(out, &(VACANT, point))
            }
            _ => Err(bad()),
        }
    }

    pub fn project(offset: usize, emit: impl FnOnce(&mut Self) -> io::Result<()>) -> Result<Self, E> {
        if offset >= CASE_RELAY_READ_BYTES_V2 || offset % CASE_RELAY_PAGE_BYTES_V2 != 0 {
            return Err(E::Range);
        }
        let lease = reserve_native_pending_requests_v1(CASE_RELAY_PAGE_BYTES_V2 as u64).map_err(|_| E::Budget)?.ok_or(E::Budget)?;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(CASE_RELAY_PAGE_BYTES_V2).map_err(|_| E::Budget)?;
        if bytes.capacity() != CASE_RELAY_PAGE_BYTES_V2 {
            return Err(E::Budget);
        }
        lease.materialized_v1();
        let mut page = Self { bytes, offset, total: 0, _lease: lease };
        emit(&mut page).map_err(|_| E::Budget)?;
        if page.bytes.is_empty() {
            return Err(E::Range);
        }
        Ok(page)
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn total(&self) -> usize {
        self.total
    }
}
fn slice(out: &mut Vec<u8>, start: usize, total: &mut usize, input: &[u8]) -> io::Result<usize> {
    let end = total.checked_add(input.len()).filter(|n| *n <= CASE_RELAY_READ_BYTES_V2).ok_or_else(bad)?;
    let lo = start.max(*total);
    let hi = (start + CASE_RELAY_PAGE_BYTES_V2).min(end);
    if hi > lo {
        out.extend_from_slice(&input[lo - *total..hi - *total])
    }
    *total = end;
    Ok(input.len())
}
impl Write for CaseRelayPageV2 {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        slice(&mut self.bytes, self.offset, &mut self.total, b)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use misaka_palw_positive_contract::rows::NativeHash64;
    #[test]
    fn relay_vacancy_requires_an_explicit_lookup_of_the_exact_continuation() {
        let p = TransactionOutpoint::new(crate::Hash64::from_u64_word(12), 1);
        let other = TransactionOutpoint::new(crate::Hash64::from_u64_word(13), 1);
        let mut raw = Vec::new();
        CaseRelayPageV2::write_lookup(&mut raw, None, None).unwrap();
        assert_eq!(raw, [0]);
        assert!(lookup(&mut raw.as_slice(), None).unwrap().1.is_none());
        assert!(lookup(&mut raw.as_slice(), Some(p)).is_err());
        raw.clear();
        CaseRelayPageV2::write_lookup(&mut raw, None, Some(p)).unwrap();
        assert!(bool::deserialize_reader(&mut raw.as_slice()).is_err());
        assert!(lookup(&mut raw.as_slice(), Some(other)).is_err());
        assert!(lookup(&mut raw.as_slice(), None).is_err());
        assert!(lookup(&mut &raw[..raw.len() - 1], Some(p)).is_err());
        let mut bytes = raw.as_slice();
        let (pair, vacant) = lookup(&mut bytes, Some(p)).unwrap();
        assert!(pair.is_none());
        assert_eq!(vacant, Some(p));
        assert!(bytes.is_empty());
        assert!(CaseRelayPageV2::write_lookup(&mut raw, None, Some(TransactionOutpoint::new(p.transaction_id, 0))).is_err());
    }

    #[test]
    fn relay_pages_keep_the_exact_crossing_and_refuse_oversized_open_lengths() {
        let mut bytes = vec![];
        let mut total = 0;
        let n = CASE_RELAY_PAGE_BYTES_V2;
        slice(&mut bytes, n, &mut total, &vec![7; n - 1]).unwrap();
        slice(&mut bytes, n, &mut total, &[8, 1, 2]).unwrap();
        slice(&mut bytes, n, &mut total, &[3]).unwrap();
        assert_eq!((bytes, total), (vec![1, 2, 3], n + 3));
        total = CASE_RELAY_READ_BYTES_V2;
        assert!(slice(&mut vec![], n, &mut total, &[9]).is_err());
    }
    #[test]
    fn case_archive_checks_the_paid_transaction_count_order_and_end_without_equating_units() {
        let at = |i: u32| AcceptedOrigin {
            accepting_block: NativeHash64([1; 64]),
            carrier_block: NativeHash64([2; 64]),
            carrier_transaction: NativeHash64([i as u8; 64]),
            accepted_tx_ordinal: i,
            event_ordinal: 0,
            accepted_daa: 7,
            accepted_blue_score: 9,
        };
        let raw = borsh::to_vec(&(vec![1u8, 2], at(2), at(3))).unwrap();
        assert_eq!(variable(&raw, at(1), at(3), 5).unwrap().1, vec![at(2), at(3)]);
        assert!(variable(&raw, at(1), at(3), 1).is_err());
        assert!(variable(&raw, at(1), at(4), 5).is_err());
        assert!(variable(&raw[..raw.len() - 1], at(1), at(3), 5).is_err());
        assert!(variable(&u32::MAX.to_le_bytes(), at(1), at(1), 0).is_err());
        let reversed = borsh::to_vec(&(vec![1u8], at(3), at(2))).unwrap();
        assert!(variable(&reversed, at(1), at(2), 5).is_err());
    }
}
