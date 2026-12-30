//! Borrow the canonical Borsh transaction. No vector or script is
//! allocated according to an untrusted count. This only checks the
//! recorded bytes, not the signature or accepted input preimages.
use crate::{
    hashing::{
        HasherExtensions,
        tx::{TxEncodingFlags, write_input, write_output_fields},
    },
    palw_positive_assignment_funds_v2::native_assignment_outpoint_v2,
    subnets::{SUBNETWORK_ID_PALW_LIFECYCLE, SUBNETWORK_ID_SIZE},
    tx::TransactionInput,
};
use kaspa_hashes::{HasherBase, TransactionId64};
use misaka_palw_positive_contract::rows::NativeOutpoint;

pub(super) struct Carrier<'a> {
    pub(super) inputs: usize,
    pub(super) first: NativeOutpoint,
    pub(super) outputs: Outputs<'a>,
    pub(super) payload: &'a [u8],
    pub(super) id: &'a [u8; 64],
}

#[derive(Clone, Copy)]
pub(super) struct Outputs<'a> {
    remaining: usize,
    bytes: &'a [u8],
}

impl<'a> Outputs<'a> {
    pub(super) fn next(&mut self) -> Option<(u64, u16, &'a [u8])> {
        self.remaining = self.remaining.checked_sub(1)?;
        let (value, rest) = self.bytes.split_first_chunk::<8>()?;
        let (version, mut tail) = rest.split_first_chunk::<2>()?;
        let script = read_vec(&mut tail)?;
        self.bytes = tail;
        Some((u64::from_le_bytes(*value), u16::from_le_bytes(*version), script))
    }

    pub(super) fn pays(&mut self, amount: u64, recipient: &[u8; 64]) -> bool {
        let Some((actual, version, script)) = self.next() else { return false };
        amount != 0
            && amount == actual
            && crate::mldsa87_primitives::p2pkh_mldsa87_script_payload(version, script).is_some_and(|key| key.as_bytes() == *recipient)
    }
}

pub fn retained_case_transaction_v2(raw: &[u8]) -> Option<(&[u8], &[u8; 64])> {
    let tx = parse(raw)?;
    Some((tx.payload, tx.id))
}

fn read_count(raw: &mut &[u8]) -> Option<usize> {
    let (count, remaining) = raw.split_first_chunk::<4>()?;
    *raw = remaining;
    usize::try_from(u32::from_le_bytes(*count)).ok()
}
fn read_vec<'a>(raw: &mut &'a [u8]) -> Option<&'a [u8]> {
    let count = read_count(raw)?;
    let (value, remaining) = raw.split_at_checked(count)?;
    *raw = remaining;
    Some(value)
}

pub(super) fn parse(raw: &[u8]) -> Option<Carrier<'_>> {
    // Only lifecycle transactions are admitted below. For non-coinbase
    // IDs the input scripts, sigop counts and mass are excluded. Borsh
    // uses u32 lengths; the transaction hash writer uses u64 lengths.
    let (version, mut rest) = raw.split_first_chunk::<2>()?;
    let mut hash = TransactionId64::new();
    let inputs = read_count(&mut rest)?;
    if inputs == 0 {
        return None;
    }
    hash.update(version).write_len(inputs);
    let point_bytes = rest.get(..68)?;
    let first: NativeOutpoint = borsh::from_slice(point_bytes).ok()?;
    for index in 0..inputs {
        let (point, remaining) = rest.split_at_checked(68)?;
        if index != 0 && point == point_bytes {
            return None;
        }
        rest = remaining;
        read_vec(&mut rest)?;
        let (sequence, after) = rest.split_first_chunk::<8>()?;
        rest = after.get(1..)?;
        let outpoint = if index == 0 { first } else { borsh::from_slice(point).ok()? };
        let input = TransactionInput::new(native_assignment_outpoint_v2(outpoint), Vec::new(), u64::from_le_bytes(*sequence), 0);
        write_input(&mut hash, &input, TxEncodingFlags::EXCLUDE_SIGNATURE_SCRIPT);
    }
    let remaining = read_count(&mut rest)?;
    hash.write_len(remaining);
    let outputs = Outputs { remaining, bytes: rest };
    let mut scan = outputs;
    for _ in 0..remaining {
        let (value, version, script) = scan.next()?;
        write_output_fields(&mut hash, value, version, script);
    }
    let (subnetwork, tail) = scan.bytes.get(8..)?.split_at_checked(SUBNETWORK_ID_SIZE)?;
    let lifecycle: &[u8] = SUBNETWORK_ID_PALW_LIFECYCLE.as_ref();
    if subnetwork != lifecycle {
        return None;
    }
    rest = tail.get(8..)?;
    let payload = read_vec(&mut rest)?;
    hash.update(scan.bytes.get(..8)?).update(subnetwork).update(tail.get(..8)?).write_var_bytes(payload);
    let id: &[u8; 64] = rest.get(8..)?.try_into().ok()?;
    if hash.finalize().as_bytes() != *id {
        return None;
    }
    Some(Carrier { inputs, first, outputs, payload, id })
}
