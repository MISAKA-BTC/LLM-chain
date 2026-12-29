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
    let mut raw = payload.strip_prefix(TAG).ok_or_else(invalid)?;
    let n = match u8::deserialize(&mut raw)? {
        0 => {
            take(&mut raw, 6 * 64 + 16)?;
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
            providers
        }
        1 => {
            Case::deserialize(&mut raw)?;
            take(&mut raw, 5 * 64 + 16)?;
            SplitFilingPolicy::deserialize(&mut raw)?;
            vector(&mut raw, 64)?;
            quote(&mut raw)?;
            Booking::deserialize(&mut raw)?;
            bool::deserialize(&mut raw)?;
            let n = approvals(&mut raw)?;
            if n > 2 || vector(&mut raw, 1)? == 0 {
                return Err(invalid());
            }
            n
        }
        2 => {
            Case::deserialize(&mut raw)?;
            take(&mut raw, 12)?;
            Position::deserialize(&mut raw)?;
            if vector(&mut raw, 1)? == 0 {
                return Err(invalid());
            }
            0
        }
        _ => return Err(invalid()),
    };
    if !raw.is_empty() {
        return Err(invalid());
    }
    Ok(n)
}
#[cfg(test)]
mod tests {
    use super::super::settlement::Provider;
    use super::*;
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
        assert!(authorization_count(&raw[..raw.len() - 1]).is_err());
        let at = TAG.len() + 1 + 6 * 64 + 16;
        raw[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(authorization_count(&raw).is_err());
    }
}
