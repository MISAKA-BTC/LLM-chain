//! Check every nested count against the bytes at hand, before Borsh
//! opens any Vec and before calling the signature verifier.
use super::*;
fn take(raw: &mut &[u8], n: usize) -> io::Result<()> {
    *raw = raw.get(n..).ok_or_else(invalid)?;
    Ok(())
}
fn vector(raw: &mut &[u8], width: usize) -> io::Result<usize> {
    let n = u32::deserialize(raw)? as usize;
    take(raw, n.checked_mul(width).ok_or_else(invalid)?)?;
    Ok(n)
}
fn quote(raw: &mut &[u8]) -> io::Result<()> {
    take(raw, 8)?;
    vector(raw, 8)?;
    take(raw, 16)?;
    vector(raw, 64 + 8)?;
    Ok(())
}
fn approvals(raw: &mut &[u8]) -> io::Result<usize> {
    let n = u32::deserialize(raw)? as usize;
    if n == 0 || n > raw.len() / (64 + 4 + MLDSA87_SIGNATURE_LEN) {
        return Err(invalid());
    }
    for _ in 0..n {
        take(raw, 64)?;
        if vector(raw, 1)? != MLDSA87_SIGNATURE_LEN {
            return Err(invalid());
        }
    }
    Ok(n)
}
pub(crate) fn authorization_count(payload: &[u8]) -> io::Result<usize> {
    Ok(authorization_shape(payload)?.approvals)
}

pub(crate) struct Authorization {
    pub claim: Hash64,
    approvals: usize,
    pub reopen_origin: bool,
    pub may_judge: bool,
}

/// No vector allocation or signature verification. In particular, the
/// number of digests is available even before a First has been selected.
pub(crate) fn authorization_shape(payload: &[u8]) -> io::Result<Authorization> {
    let mut raw = payload.strip_prefix(TAG).ok_or_else(invalid)?;
    let shape = match u8::deserialize(&mut raw)? {
        0 => {
            let claim = Hash64::deserialize(&mut raw)?;
            take(&mut raw, 5 * 64 + 16)?;
            let providers = vector(&mut raw, 64)?;
            let count = u32::deserialize(&mut raw)? as usize;
            if count == 0 || count > raw.len() / 4 {
                return Err(invalid());
            }
            for _ in 0..count {
                take(&mut raw, 4)?;
                quote(&mut raw)?;
            }
            Option::<(Hash64, Position)>::deserialize(&mut raw)?;
            if approvals(&mut raw)? != providers {
                return Err(invalid());
            }
            Authorization { claim, approvals: providers, reopen_origin: true, may_judge: false }
        }
        1 => {
            let claim = Case::deserialize(&mut raw)?.violation.claim;
            take(&mut raw, 5 * 64 + 16)?;
            SplitFilingPolicy::deserialize(&mut raw)?;
            let parts = vector(&mut raw, 64)?;
            quote(&mut raw)?;
            Booking::deserialize(&mut raw)?;
            bool::deserialize(&mut raw)?;
            let n = approvals(&mut raw)?;
            if parts == 0 || n > 2 || vector(&mut raw, 1)? == 0 {
                return Err(invalid());
            }
            Authorization { claim, approvals: n, reopen_origin: true, may_judge: parts == 1 }
        }
        2 => {
            let claim = Case::deserialize(&mut raw)?.violation.claim;
            take(&mut raw, 12)?;
            Position::deserialize(&mut raw)?;
            if vector(&mut raw, 1)? == 0 {
                return Err(invalid());
            }
            // The matching First may itself be in this accepting block.
            // Next carries no part count and the last chunk may be full.
            Authorization { claim, approvals: 0, reopen_origin: false, may_judge: true }
        }
        _ => return Err(invalid()),
    };
    if !raw.is_empty() {
        return Err(invalid());
    }
    Ok(shape)
}
#[cfg(test)]
mod tests {
    use super::super::settlement::Provider;
    use super::*;
    #[test]
    fn quote_reserves_the_codec_ceiling_and_refunds_unused_judgment_units() {
        let units = split_verification_units().unwrap();
        let limits = crate::palw_qf1::hex64_history::LIMITS;
        assert_eq!(units, limits.max_terms + limits.max_elements);
        check_verification(units).unwrap();
        assert!(check_verification(units - 1).is_err());
        assert!(check_verification(units + 1).is_err());
        let q = Quote::new(5, &[5], units, 20, vec![Provider { recipient: Hash64::from_u64_word(4), bytes: 20 }]).unwrap();
        let remaining = q.total().unwrap() - q.occupation().unwrap() - q.delivery[0];
        let actual = q.settle_prefix(remaining, 1, 1025, 20, &BTreeSet::new()).unwrap();
        assert_eq!(actual.adjudication, 10);
        assert_eq!(actual.refund, 5 * units.div_ceil(1024) - 10);
        assert!(q.settle_prefix(remaining, 1, units + 1, 20, &BTreeSet::new()).is_err());
    }

    #[test]
    fn full_last_parts_and_singletons_reserve_a_fresh_judgment() {
        let h = Hash64::from_u64_word;
        let case = Case {
            violation: upload::Violation {
                genesis: h(1),
                profile: h(2),
                version: *TAG,
                claim: h(3),
                original: h(4),
                kind: 1,
                position: 2,
                layer: 3,
                node: 4,
                lane: 5,
                commitment: h(6),
            },
            digest: h(7),
        };
        let approvals = vec![Approval { actor: h(8), signature: vec![0; MLDSA87_SIGNATURE_LEN] }];
        for parts in [1, 2] {
            let bytes = 20 * parts as u32;
            let quote = Quote::new(
                5,
                &vec![5; parts],
                split_verification_units().unwrap(),
                u64::from(bytes),
                vec![Provider { recipient: h(9), bytes: u64::from(bytes) }],
            )
            .unwrap();
            let start = Start {
                case,
                claimant: h(8),
                payer: h(8),
                source: h(10),
                refund: h(8),
                prover: h(8),
                slot: 0,
                generation: 1,
                bytes,
                policy: SplitFilingPolicy { from_daa: 1, cases_per_claim: 1, witness_bytes: 40, chunk_bytes: 20, min_fee_per_part: 5 },
                digests: vec![h(11); parts],
                quote,
                booked: Booking { id: h(12), start: 10, end: 20, remaining: [1; 9] },
                economic: false,
            };
            let [projected, next] = lease::part_widths(start.bytes, start.policy, &start.quote, approvals.len()).unwrap();
            let payload = Record::First(start, approvals.clone(), vec![1; 20]).payload().unwrap();
            assert_eq!(projected, payload.len());
            if parts == 1 {
                assert_eq!(next, 0);
            } else {
                let origin = Position { block: h(13), group: 0, order: 1, ms: 20 };
                let raw = Record::Next { case, generation: 1, index: 1, origin, data: vec![2; 20] }.payload().unwrap();
                assert_eq!(next, raw.len());
            }
            let shape = authorization_shape(&payload).unwrap();
            assert_eq!((shape.claim, shape.approvals, shape.reopen_origin, shape.may_judge), (h(3), 1, true, parts == 1));
        }
        let origin = Position { block: h(13), group: 0, order: 1, ms: 20 };
        let payload = Record::Next { case, generation: 1, index: 1, origin, data: vec![2; 20] }.payload().unwrap();
        let shape = authorization_shape(&payload).unwrap();
        assert_eq!((shape.claim, shape.approvals, shape.reopen_origin, shape.may_judge), (h(3), 0, false, true));
        assert!(authorization_shape(&payload[..payload.len() - 1]).is_err());
    }

    #[test]
    fn signed_supply_counts_are_bounded_before_borsh_or_key_lookup() {
        let id = Hash64::from_u64_word;
        let lease = Lease {
            manifest: id(3),
            until_ms: 100,
            retained_until_ms: 110,
            currency: id(5),
            burn: id(6),
            providers: vec![id(7)],
            quotes: vec![(20, Quote::new(5, &[5], 4, 20, vec![Provider { recipient: id(7), bytes: 20 }]).unwrap())],
        };
        let a = Announcement { claim: id(1), original: id(2), g14: id(4), lease, economic: None };
        let record = Record::Publish(a, vec![Approval { actor: id(7), signature: vec![0; MLDSA87_SIGNATURE_LEN] }]);
        assert!(record.native_members_v1().unwrap() >= 4);
        let mut raw = record.payload().unwrap();
        assert_eq!(authorization_count(&raw).unwrap(), 1);
        let shape = authorization_shape(&raw).unwrap();
        assert_eq!((shape.claim, shape.reopen_origin, shape.may_judge), (id(1), true, false));
        assert!(authorization_count(&raw[..raw.len() - 1]).is_err());
        let at = TAG.len() + 1 + 6 * 64 + 16;
        raw[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(authorization_count(&raw).is_err());
    }
}
