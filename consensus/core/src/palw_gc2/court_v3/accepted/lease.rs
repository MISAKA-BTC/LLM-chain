//! Necessary conditions for one native First at the last signed
//! opportunity. No slot, source or future acceptance is assigned here.
use super::*;

pub(super) struct FilingRoom {
    free: Resources,
    amounts: BTreeSet<u64>,
}

impl FilingRoom {
    pub(super) fn from_grant(c: &registration::Contract, lease: &Lease, payer: impl Fn(Hash64) -> bool) -> io::Result<Self> {
        let calendar = &c.calendar;
        let first = c.limits.publication_ms.checked_add(NOTICE).ok_or_else(invalid)?;
        let through =
            first.checked_add(c.limits.upload_span()?).and_then(|n| n.checked_add(JUDGMENT + INCLUSION)).ok_or_else(invalid)?;
        if calendar.intervals.first().is_none_or(|i| i.0 > first)
            || calendar.intervals.last().is_none_or(|i| i.1 < through)
            || through >= c.limits.lock_ms
        {
            return Err(invalid());
        }
        // The signed direct lane and each distinct EXEC booking are
        // already charged by this projection. A native First always has
        // its own booking ID (check_selected_upload). Never add a second
        // copy for a publication or service referencing an existing ID.
        let (mut free, intervals) = calendar.remaining_rows(&c.reservations, false, std::iter::empty())?;
        for (&(a, b, _), room) in calendar.intervals.iter().zip(intervals) {
            if a <= through && first <= b {
                for (available, n) in free.iter_mut().zip(room) {
                    *available = (*available).min(n);
                }
            }
        }
        // The signed registration already checks all owners and cap
        // identities. No combining deposits and no conversion between
        // currencies or burn rules. Only First can spend a specific ID.
        let amounts = c
            .sources
            .iter()
            .filter(|s| {
                s.asset == settlement::Asset::Service
                    && s.currency == lease.currency
                    && s.burn == lease.burn
                    && s.opening != 0
                    && s.opening <= s.cap
                    && payer(s.owner)
            })
            .map(|s| s.opening)
            .collect();
        Ok(Self { free, amounts })
    }

    pub(super) fn permits(&self, bytes: u32, q: &Quote) -> io::Result<bool> {
        let total = q.total()?;
        // Lengths are alternatives, not simultaneous First records. These
        // are exactly the lower bounds from Book::check_open_terms. The
        // selected writer still checks the full signed booking, all live
        // cases, prior starts, other calendars and the actual fee inputs.
        let minimum = [1, 1, u64::from(bytes), 1, 1, 1, q.verification, q.storage, total];
        Ok(self.amounts.contains(&total) && self.free.iter().zip(minimum).all(|(&free, n)| free >= n))
    }
}

/// Exact Borsh widths only. Do not synthesize a Start, claimant, slot,
/// witness, signatures or an acceptance position. If the claimant is
/// also the payer the native map requires one approval; independent
/// actors still have to fit both signatures when Start is presented.
pub(super) fn part_widths(bytes: u32, p: SplitFilingPolicy, q: &Quote, approvals: usize) -> io::Result<[usize; 2]> {
    opening_widths(bytes, p, q, approvals).map(|(frames, _)| frames)
}

/// Returns the First/Next frame ceilings and the Start size retained
/// independently of the carrier by the selected book.
pub(crate) fn opening_widths(bytes: u32, p: SplitFilingPolicy, q: &Quote, approvals: usize) -> io::Result<([usize; 2], usize)> {
    if bytes == 0 || p.chunk_bytes == 0 || !(1..=2).contains(&approvals) {
        return Err(invalid());
    }
    let parts = bytes.div_ceil(p.chunk_bytes) as usize;
    if parts != q.delivery.len() {
        return Err(invalid());
    }
    // Case = Violation + digest. Hash values and positions below are
    // width markers, not committed fields.
    let h = Hash64::default();
    let case = ([h; 2], *TAG, [h; 2], 0u8, 0u32, 0u16, 0u16, 0u32, h, h);
    let booking = (h, 0u64, 0u64, [0u64; 9]);
    let start = (case, [h; 5], 0u32, 0u64, bytes, p, 0u32, q, booking, false);
    let header = TAG.len() + 1;
    let first_data = bytes.min(p.chunk_bytes);
    let start_len = borsh::object_length(&start)?.checked_add(parts.checked_mul(64).ok_or_else(invalid)?).ok_or_else(invalid)?;
    let first = [header, start_len, 4 + approvals * (64 + 4 + MLDSA87_SIGNATURE_LEN), 4, first_data as usize]
        .into_iter()
        .try_fold(0usize, usize::checked_add)
        .ok_or_else(invalid)?;
    let mut next = 0;
    if parts > 1 {
        let position = (h, 0u32, 0u32, 0u64);
        let suffix = borsh::object_length(&(case, 0u64, 0u32, position, 0u32))?;
        next = header
            .checked_add(suffix)
            .and_then(|n| n.checked_add((bytes - first_data).min(p.chunk_bytes) as usize))
            .ok_or_else(invalid)?;
    }
    Ok(([first, next], start_len))
}

#[cfg(test)]
mod tests {
    use super::*;
    use settlement::{Asset, Plan, Provider, Source};

    fn grant() -> (registration::Contract, Lease) {
        let h = Hash64::from_u64_word;
        let mut limits = Limits {
            exec_ms: 100,
            latest_g14_ms: 200,
            publication_ms: 300,
            lock_ms: 30_000_000,
            protected_until_ms: 31_000_000,
            lease_until_ms: 31_000_000,
            retained_until_ms: 31_000_000,
            parts: SplitFilingPolicy { from_daa: 5, cases_per_claim: 1, witness_bytes: 60, chunk_bytes: 40, min_fee_per_part: 5 },
            case_receipt_bytes: 100,
            live_case_bytes: 200,
            body_and_undo_bytes: 100,
            reserved_history: 0,
        };
        limits.reserved_history = limits.history_bytes().unwrap();
        let units = split_verification_units().unwrap();
        let q = Quote::new(5, &[5], units, 50, vec![Provider { recipient: h(7), bytes: 50 }]).unwrap();
        let total = q.total().unwrap();
        let lease = Lease {
            manifest: h(2),
            until_ms: limits.lease_until_ms,
            retained_until_ms: limits.retained_until_ms,
            currency: h(3),
            burn: h(4),
            providers: vec![h(7)],
            quotes: vec![(20, q.clone()), (40, q)],
        };
        let s = Source {
            id: h(5),
            owner: h(6),
            currency: lease.currency,
            asset: Asset::Service,
            opening: total,
            recipient: h(7),
            refund: h(8),
            burn: lease.burn,
            cap: total,
        };
        let scope = Scope {
            network: h(9),
            genesis: h(10),
            profile: h(11),
            job: h(12),
            contract: h(13),
            rules: h(14),
            input: h(15),
            manifest: lease.manifest,
            violations: h(16),
            verifier: h(17),
            reservation: h(18),
            funding: h(19),
            suppliers: lease.commitment().unwrap(),
            failure_plan: h(20),
        };
        let through = limits.publication_ms + NOTICE + limits.upload_span().unwrap() + JUDGMENT + INCLUSION;
        let capacity = [3, 3, 42, 3, 3, 3, units + 2, 52, total + 2];
        let calendar = Calendar {
            total: capacity,
            direct: [1; 9],
            intervals: vec![(100, through - 1, capacity), (through, limits.lease_until_ms, capacity)],
        };
        let booked = Booking { id: h(21), start: 100, end: limits.lease_until_ms, remaining: [1; 9] };
        let c = registration::Contract {
            scope,
            limits,
            calendar,
            reservations: vec![booked.clone(), booked],
            sources: vec![s],
            failure: Plan { variants: std::array::from_fn(|_| vec![s]) },
            notice: notice::Bounds { fields: [1; notice::FIELDS] },
            g14_publication: h(21),
            economic_publication: h(22),
            service: h(23),
        };
        (c, lease)
    }

    #[test]
    fn every_offer_must_fit_the_issuer_limit_and_a_native_payer() {
        let (c, lease) = grant();
        let actor = c.sources[0].owner;
        let [first, next] = part_widths(40, c.limits.parts, &lease.quotes[1].1, 1).unwrap();
        assert_eq!(next, 0);
        let cap = u32::try_from(first).unwrap();
        lease.check_terms(&c, cap, |id| id == actor).unwrap();
        assert!(lease.check_terms(&c, cap - 1, |id| id == actor).is_err());
        assert!(lease.check_terms(&c, cap, |id| id != actor).is_err());
        // A second distinct principal changes the actual First footprint.
        assert_eq!(part_widths(40, c.limits.parts, &lease.quotes[1].1, 2).unwrap()[0] - first, 64 + 4 + MLDSA87_SIGNATURE_LEN);
    }

    #[test]
    fn lease_checks_alternatives_and_every_inclusive_filing_dimension_before_start() {
        let (c, lease) = grant();
        lease.check_terms(&c, u32::MAX, |_| true).unwrap();
        for axis in 0..9 {
            let mut short = c.clone();
            short.calendar.total[axis] -= 1;
            assert!(lease.check_terms(&short, u32::MAX, |_| true).is_err());
            let mut late = c.clone();
            late.calendar.intervals[1].2[axis] -= 1;
            assert!(lease.check_terms(&late, u32::MAX, |_| true).is_err());
        }
        let mut conflict = c.clone();
        conflict.reservations[1].remaining[7] += 1;
        assert!(lease.check_terms(&conflict, u32::MAX, |_| true).is_err());
    }

    #[test]
    fn lease_requires_a_matching_source_for_each_alternative_without_summing_them() {
        let (mut c, mut lease) = grant();
        lease.quotes[0].1.delivery[0] += 1;
        c.scope.suppliers = lease.commitment().unwrap();
        c.calendar.total[8] += 1;
        for (_, _, room) in &mut c.calendar.intervals {
            room[8] += 1;
        }
        assert!(lease.check_terms(&c, u32::MAX, |_| true).is_err());
        let s = c.sources[0];
        c.sources.push(Source { id: Hash64::from_u64_word(79), opening: s.opening + 1, cap: s.cap + 1, ..s });
        lease.check_terms(&c, u32::MAX, |_| true).unwrap();
        c.sources.remove(0);
        assert!(lease.check_terms(&c, u32::MAX, |_| true).is_err());
    }

    #[test]
    fn lease_cannot_combine_sources_change_asset_or_replace_the_burn_rule() {
        let (mut c, lease) = grant();
        let s = c.sources[0];
        for bad in [
            Source { asset: Asset::Principal, ..s },
            Source { currency: Hash64::from_u64_word(55), ..s },
            Source { burn: Hash64::from_u64_word(55), ..s },
            Source { cap: s.opening - 1, ..s },
            Source { opening: s.opening + 1, cap: s.cap + 1, ..s },
        ] {
            c.sources = vec![bad];
            assert!(lease.check_terms(&c, u32::MAX, |_| true).is_err());
        }
        c.sources = vec![Source { opening: 1, ..s }, Source { id: Hash64::from_u64_word(77), opening: s.opening - 1, ..s }];
        assert!(lease.check_terms(&c, u32::MAX, |_| true).is_err());
        c.sources.push(Source { id: Hash64::from_u64_word(78), ..s });
        lease.check_terms(&c, u32::MAX, |_| true).unwrap();
    }
}
