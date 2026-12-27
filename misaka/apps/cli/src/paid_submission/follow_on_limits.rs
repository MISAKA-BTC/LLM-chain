//! Checked per-job ceilings for a finite follow-on manifest. An allocation
//! stays with its position in the manifest across expiry, restart and reorg.

pub(super) fn total(limits: Option<&[u64]>, count: usize) -> Result<Option<u64>, &'static str> {
    let Some(limits) = limits else { return Ok(None) };
    if limits.len() != count || limits.is_empty() || limits.contains(&0) {
        return Err("follow-on requires one positive spending limit per authorized job");
    }
    limits.iter().copied().try_fold(0u64, u64::checked_add).map(Some).ok_or("follow-on series spending limit overflows")
}

#[derive(Debug, Eq, PartialEq)]
pub(super) struct Envelope {
    pub fees: u64,
    pub service: u64,
    pub supplier: u64,
    pub bound: u128,
    pub shortage: u128,
}

pub(super) fn measure(
    fees: impl Iterator<Item = (u64, u64)>,
    service: u64,
    supplier: u64,
    limit: Option<u64>,
) -> Result<Envelope, &'static str> {
    // An exact carrier input cannot authorize more than its full face value.
    // Count the whole GC2 service principal once, including its stage reserves.
    let fees = fees.map(|(value, cap)| value.min(cap)).try_fold(0u64, |sum, cost| {
        if cost == 0 {
            return Err("empty follow-on carrier authorization");
        }
        sum.checked_add(cost).ok_or("follow-on carrier budget overflows")
    })?;
    let bound = u128::from(fees) + u128::from(service) + u128::from(supplier);
    let shortage = bound.saturating_sub(u128::from(limit.unwrap_or(u64::MAX)));
    Ok(Envelope { fees, service, supplier, bound, shortage })
}

/// Preserve the strict failure for a serial plan. Only a complete set of
/// matching public input IDs in an independent pipeline can report a local
/// shortfall instead. The caller must withhold admission until it is zero.
pub(super) fn service_shortfall(required: Option<u64>, total: u64, independent: bool) -> Result<u64, &'static str> {
    let missing = required.ok_or("PLAN6 lacks the original service budget")?.saturating_sub(total);
    if missing > 0 && !independent {
        return Err("PLAN6 lacks the required authorized service principal");
    }
    Ok(missing)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_principal_shortage_never_uses_the_other_jobs_surplus() {
        let inputs = [(Some(101), 100), (Some(150), 151)];
        assert_eq!(inputs.map(|(need, total)| service_shortfall(need, total, true)), [Ok(1), Ok(0)]);
        assert_eq!(service_shortfall(Some(u64::MAX), 0, true), Ok(u64::MAX));
        assert!(service_shortfall(Some(101), 100, false).is_err());
        assert!(service_shortfall(None, u64::MAX, true).is_err());
    }

    #[test]
    fn immutable_manifest_slots_prevent_borrowing_an_expired_jobs_allowance() {
        let limits = [200, 100];
        assert_eq!(total(Some(&limits), 2), Ok(Some(300)));
        let next = || measure([(10, 9), (6, 10)].into_iter(), 75, 11, Some(limits[1])).unwrap();
        assert_eq!(next().bound, 101);
        assert_eq!(next().shortage, 1);
        assert_eq!(next(), next());
        assert_eq!(measure([(10, 9), (6, 10)].into_iter(), 75, 10, Some(limits[1])).unwrap().shortage, 0);
    }

    #[test]
    fn missing_late_and_overflowing_authorizations() {
        assert_eq!(total(None, 3), Ok(None));
        assert!(total(Some(&[50]), 2).is_err());
        assert!(total(Some(&[50, 0]), 2).is_err());
        assert!(total(Some(&[u64::MAX, 1]), 2).is_err());
        assert!(measure([(1, 0)].into_iter(), 2, 3, None).is_err());
        assert!(measure([(0, 1)].into_iter(), 2, 3, None).is_err());
        assert!(measure([(u64::MAX, u64::MAX), (1, 1)].into_iter(), 0, 0, None).is_err());
        assert_eq!(measure([(1, 1)].into_iter(), u64::MAX, 1, None).unwrap().shortage, 2);
        let quote = |funded| measure([(5, 10)].into_iter(), funded, 2, Some(10)).unwrap();
        assert_eq!(quote(0).shortage, 0);
        assert_eq!(quote(6).shortage, 3);
    }
}
