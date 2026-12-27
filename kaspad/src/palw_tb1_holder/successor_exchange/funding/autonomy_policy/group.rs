//! Local, single-writer holder journal. A crash can expose the old prefix
//! or the complete newly funded suffix, never a subset of that suffix.
//! Existing single records keep their filenames and encoding.
use super::{Hash64, Reservation, digest, invalid};
use std::io;

// Policy ID and checksum occupy the first two Hash64 fields. A zero
// source count there is impossible for a valid legacy reservation.
// One real JOIN plus a contingent budget, never two payment records.
const ENROLLMENT: &[u8; 8] = b"TB1FEE04";
const TAG: &[u8; 8] = b"TB1FEE01";
const ORDINARY: &[u8; 8] = b"TB1FEE03";
const BOOKING: &[u8; 8] = b"TB1FEE02";
pub(super) const MAX_BOOKING: usize = 32;

fn booking(records: &[Reservation]) -> bool {
    records.len() >= 2
        && records[0].source_class == super::SourceClass::SpendableNative
        && records[1..].iter().all(|r| r.source_class == super::SourceClass::NativeTb1Reservation)
}

const HEADER: usize = 128 + 4 + 8 + 1;
const ONE: usize = 3 * 64 + 4 + 68 + 1 + 5 * 8;

// Larger EXEC groups still fit the original bounded record. Never
// reinterpret the booking tag, which carries reserved TB1 inputs.
const MAX_ORDINARY: usize = (super::MAX_RESERVATION_BYTES - HEADER) / ONE;
const _: () = assert!(MAX_ORDINARY <= u8::MAX as usize);

pub(super) fn ordinary(records: &[Reservation]) -> bool {
    records.iter().all(|r| matches!(r.source_class, super::SourceClass::SpendableNative | super::SourceClass::EarnedServiceIncome))
}

fn format_for(records: &[Reservation]) -> (&'static [u8; 8], usize) {
    if booking(records) {
        (BOOKING, MAX_BOOKING)
    } else if records.len() > 4 && ordinary(records) {
        (ORDINARY, MAX_ORDINARY)
    } else {
        (TAG, 4)
    }
}

fn checksum(policy: Hash64, index: usize, body: &[u8]) -> Hash64 {
    digest(&[policy.as_byte_slice().as_slice(), &(index as u64).to_le_bytes(), body].concat())
}

pub(super) fn encode(policy: Hash64, index: usize, records: &[Reservation]) -> io::Result<Vec<u8>> {
    encode_rows(policy, index, records, format_for(records))
}

pub(super) fn encode_enrollment(policy: Hash64, index: usize, join: &Reservation, key: &Reservation) -> io::Result<Vec<u8>> {
    encode_rows(policy, index, &[join.clone(), key.clone()], (ENROLLMENT, 2))
}

fn encode_rows(policy: Hash64, index: usize, records: &[Reservation], (tag, limit): (&[u8; 8], usize)) -> io::Result<Vec<u8>> {
    if !(2..=limit).contains(&records.len()) || records.iter().any(|r| r.sources.len() != 1) {
        return Err(invalid("invalid resident fee group"));
    }
    let mut bytes = vec![0; HEADER];
    bytes[..64].copy_from_slice(policy.as_byte_slice());
    bytes[132..140].copy_from_slice(tag);
    bytes[140] = records.len() as u8;
    for record in records {
        borsh::to_writer(&mut bytes, record)?;
    }
    if bytes.len() != HEADER + ONE * records.len() {
        return Err(invalid("unexpected resident fee record size"));
    }
    let pin = checksum(policy, index, &bytes[128..]);
    bytes[64..128].copy_from_slice(pin.as_byte_slice());
    Ok(bytes)
}

#[cfg(test)]
fn decode(policy: Hash64, index: usize, bytes: &[u8]) -> io::Result<Vec<Reservation>> {
    let (records, hold) = restore(policy, index, bytes)?;
    if hold.is_some() { return Err(invalid("enrollment is not a payment group")); }
    Ok(records)
}

pub(super) fn restore(policy: Hash64, index: usize, bytes: &[u8]) -> io::Result<(Vec<Reservation>, Option<Reservation>)> {
    let bad = || invalid("SigningStateUncertain: corrupt autonomous reservation or group");
    let count = bytes.get(128..132).ok_or_else(bad)?;
    if count != [0; 4] {
        return Ok((vec![borsh::from_slice(bytes).map_err(|_| bad())?], None));
    }
    let n = *bytes.get(140).ok_or_else(bad)? as usize;
    if !(2..=MAX_ORDINARY.max(MAX_BOOKING)).contains(&n)
        || bytes.len() != HEADER + n * ONE
        || &bytes[..64] != policy.as_byte_slice()
        || &bytes[64..128] != checksum(policy, index, &bytes[128..]).as_byte_slice()
    {
        return Err(bad());
    }
    let mut records = bytes[HEADER..]
        .chunks_exact(ONE)
        .map(|raw| {
            if raw[128..132] != 1u32.to_le_bytes() {
                return Err(bad());
            }
            borsh::from_slice(raw).map_err(|_| bad())
        })
        .collect::<io::Result<Vec<Reservation>>>()?;
    if &bytes[132..140] == ENROLLMENT {
        if n != 2 { return Err(bad()); }
        let key = records.pop().ok_or_else(bad)?;
        return Ok((records, Some(key)));
    }
    let (tag, limit) = format_for(&records);
    if &bytes[132..140] != tag || n > limit {
        return Err(bad());
    }
    Ok((records, None))
}

#[cfg(test)]
mod tests {
    use super::super::SourceClass;
    use super::*;
    use kaspa_consensus_core::tx::TransactionOutpoint;

    #[test]
    fn reservation_group_is_indivisible_and_bound_to_policy_and_index() {
        let id = Hash64::from_u64_word;
        let rows = [1, 2, 3, 4].map(|n| Reservation {
            action: id(n),
            binding: id(8),
            sources: vec![TransactionOutpoint::new(id(n), 0)],
            source_class: SourceClass::SpendableNative,
            fee_sompi: 3,
            input_sompi: 5,
            signed_bytes: 100,
            selected_tip: id(9),
            import_epoch: 9,
            admitted_daa: 5,
        });
        assert_eq!(decode(id(1), 0, &borsh::to_vec(&rows[0]).unwrap()).unwrap(), rows[..1]);
        let mut batch = vec![rows[0].clone(); MAX_BOOKING];
        for (n, row) in batch.iter_mut().enumerate().skip(1) {
            row.source_class = SourceClass::NativeTb1Reservation;
            row.action = id(n as u64 + 1);
            row.sources[0].index = n as u32;
        }
        let packet = encode(id(1), 0, &batch).unwrap();
        assert_eq!(decode(id(1), 0, &packet).unwrap(), batch);
        assert!(decode(id(1), 0, &packet[..packet.len() - 1]).is_err());
        batch.push(batch[1].clone());
        assert!(encode(id(1), 0, &batch).is_err());
        batch[1].source_class = SourceClass::SpendableNative;
        assert!(encode(id(1), 0, &batch[..5]).is_err());
        for n in 2..=4 {
            let mut raw = encode(id(1), 1, &rows[..n]).unwrap();
            assert_eq!(decode(id(1), 1, &raw).unwrap(), rows[..n]);
            assert!(borsh::from_slice::<Reservation>(&raw).is_err());
            assert!(decode(id(2), 1, &raw).is_err());
            assert!(decode(id(1), 2, &raw).is_err());
            for end in 0..raw.len() {
                assert!(decode(id(1), 1, &raw[..end]).is_err());
            }
            for i in 0..raw.len() {
                raw[i] ^= 1;
                assert!(decode(id(1), 1, &raw).is_err());
                raw[i] ^= 1;
            }
        }
    }
}
