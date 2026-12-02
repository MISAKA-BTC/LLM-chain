//! Signed share-release preimages in a lifecycle transaction of the published
//! batch block. Qualification, signatures and acceptance timing are verified
//! independently by the reader of that block's branch.
use super::{
    Tb1Field,
    releases::{Tb1HolderRelease, Tb1ReleaseContext},
    signatures::release_message,
};
use crate::{block::Block, subnets::SUBNETWORK_ID_PALW_LIFECYCLE};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature;

pub(super) const TAG: &[u8; 8] = b"TB1REL01";
pub(super) const SIGNATURE_BYTES: usize = 4627;
const SHARE_BYTES: usize = 4 + 66;
const FIXED_RELEASE_FIELDS: usize = 64 + 64 + 4 + 4;
const MIN_MESSAGE_BYTES: usize = 4 + 1 + FIXED_RELEASE_FIELDS;

pub struct PublishedRelease<'a> {
    pub row: Tb1HolderRelease<'a>,
    pub signature: &'a MLDSA87Signature,
}

pub struct RetainedRelease<'a, S = MLDSA87Signature> {
    context: Tb1ReleaseContext<'a>,
    holder_slot: usize,
    shares: Vec<(usize, Tb1Field)>,
    signature: S,
}

impl RetainedRelease<'_> {
    pub fn view(&self) -> PublishedRelease<'_> {
        PublishedRelease {
            row: Tb1HolderRelease { context: self.context, holder_slot: self.holder_slot, shares: &self.shares },
            signature: &self.signature,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReleaseBatchCarrierError {
    Missing,
    Multiple,
    Limit,
    Encoding,
}

pub fn encode_release_batch(
    rows: &[PublishedRelease<'_>],
    max_records: usize,
    max_message_bytes: usize,
) -> Result<Vec<u8>, ReleaseBatchCarrierError> {
    use ReleaseBatchCarrierError::{Encoding, Limit};
    if rows.is_empty() || rows.len() > max_records {
        return Err(Limit);
    }
    let mut payload = TAG.to_vec();
    payload.extend_from_slice(&u32::try_from(rows.len()).map_err(|_| Limit)?.to_be_bytes());
    for signed in rows {
        let message = release_message(&signed.row, max_message_bytes).ok_or(Encoding)?;
        payload.extend_from_slice(&u32::try_from(message.len()).map_err(|_| Limit)?.to_be_bytes());
        payload.extend_from_slice(&message);
        payload.extend_from_slice(signed.signature.as_slice());
    }
    Ok(payload)
}

pub fn release_batch_from_block(
    block: &Block,
    max_records: usize,
    max_message_bytes: usize,
) -> Result<Vec<RetainedRelease<'_>>, ReleaseBatchCarrierError> {
    use ReleaseBatchCarrierError::{Missing, Multiple};
    let mut carriers =
        block.transactions.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(TAG));
    let carrier = carriers.next().ok_or(Missing)?;
    if carriers.next().is_some() {
        return Err(Multiple);
    }
    decode_release_batch(&carrier.payload, max_records, max_message_bytes)
}

pub fn decode_release_batch(
    payload: &[u8],
    max_records: usize,
    max_message_bytes: usize,
) -> Result<Vec<RetainedRelease<'_>>, ReleaseBatchCarrierError> {
    use ReleaseBatchCarrierError::{Encoding, Limit};
    let mut bytes = payload.strip_prefix(TAG).ok_or(Encoding)?;
    let count = take_count(&mut bytes)?;
    if count == 0 || count > max_records || count > bytes.len() / (4 + MIN_MESSAGE_BYTES + SIGNATURE_BYTES) {
        return Err(Limit);
    }
    let mut rows = Vec::with_capacity(count);
    for _ in 0..count {
        let len = take_count(&mut bytes)?;
        if !(MIN_MESSAGE_BYTES..=max_message_bytes).contains(&len) {
            return Err(Limit);
        }
        let message = take_bytes(&mut bytes, len)?;
        let signature = MLDSA87Signature::new(*take(&mut bytes)?);
        rows.push(decode_release(message, signature)?);
    }
    if !bytes.is_empty() {
        return Err(Encoding);
    }
    Ok(rows)
}

pub const SUCCESSOR_BATCH_TAG: &[u8; 8] = b"TB1REL02";

/// Verify the complete, bounded batch from the selected publication block.
/// The native caller resolves the freeze, qualification, stability and acceptance
/// positions independently. Each row reference is its ordinal in this batch.
pub(super) fn successor_certificate_from_batch(
    block: &Block,
    recovery: &super::rebootstrap::RecoveryReceipt,
    joint: &super::vss_public::successor_ready::JointReadyReceipt,
    purpose: super::rebootstrap::RecoveryPurpose,
    cut: &super::releases::Tb1ReleaseCut<'_>,
    limits: super::publication::PublicationLimits,
) -> std::io::Result<([u8; 64], super::releases::Tb1BeaconSeed)> {
    use std::{collections::BTreeMap, io};
    let bad = |msg| io::Error::new(io::ErrorKind::InvalidData, msg);
    let payload = successor_payload(&block.transactions).ok_or_else(|| bad("expected exactly one successor batch"))?;
    let rows = decode_successor_rows(payload, limits.records, limits.message_bytes)?;
    let marker = block.transactions.first().filter(|tx| tx.is_coinbase())
        .and_then(|tx| crate::coinbase::coinbase_payload_extra_data(&tx.payload))
        .and_then(crate::coinbase::palw_coinbase_marker);
    if marker != Some(successor_marker(payload)) {
        return Err(bad("successor batch differs from the coinbase commitment"));
    }
    let accepted_position = super::publication::position(block.header.daa_score, block.header.blue_score, 2)?;
    let signed: BTreeMap<_, _> = rows.iter().enumerate().map(|(index, r)| {
        let row = Tb1HolderRelease { context: r.context, holder_slot: r.holder_slot, shares: &r.shares };
        (index, super::releases::Tb1SignedRelease { row, accepted_position, signature: r.signature })
    }).collect();
    super::releases::verify_successor_certificate(block.hash(), recovery, joint, purpose, cut, &signed, limits)
        .map_err(|_| bad("successor release batch failed certificate verification"))
}

fn successor_payload(transactions: &[crate::tx::Transaction]) -> Option<&[u8]> {
    let mut carriers = transactions.iter()
        .filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE)
        .filter(|tx| tx.payload.starts_with(SUCCESSOR_BATCH_TAG) || tx.payload.starts_with(TAG));
    let payload = &carriers.next()?.payload;
    (payload.starts_with(SUCCESSOR_BATCH_TAG) && carriers.next().is_none()).then_some(payload.as_slice())
}

fn successor_marker(payload: &[u8]) -> [u8; 64] {
    use sha3::{Digest, Sha3_512};
    Sha3_512::new().chain_update(b"MISAKA/TB1/testnet12/release-batch/v1").chain_update(payload).finalize().into()
}

pub fn successor_batch_template_marker(transactions: &[crate::tx::Transaction], max_bytes: usize) -> Option<[u8; 64]> {
    let payload = successor_payload(transactions)?;
    decode_successor_rows(payload, max_bytes / 3309, max_bytes).ok()?;
    Some(successor_marker(payload))
}

fn decode_successor_rows(payload: &[u8], max_records: usize, max_bytes: usize)
    -> std::io::Result<Vec<RetainedRelease<'_, &[u8]>>> {
    let bad = |msg| std::io::Error::new(std::io::ErrorKind::InvalidData, msg);
    let mut bytes = payload.strip_prefix(SUCCESSOR_BATCH_TAG).ok_or_else(|| bad("wrong release suite"))?;
    let encoding = |_| bad("invalid successor release encoding");
    let count = take_count(&mut bytes).map_err(encoding)?;
    const MIN_ROW: usize = 4 + 4 + 64 + FIXED_RELEASE_FIELDS + 3 * SHARE_BYTES + 3309;
    if count == 0 || count > max_records || count > bytes.len() / MIN_ROW || payload.len() > max_bytes {
        return Err(bad("successor release batch exceeds its bound"));
    }
    let mut rows = Vec::with_capacity(count);
    for _ in 0..count {
        let len = take_count(&mut bytes).map_err(encoding)?;
        // RoundRef is 64 bytes. Three or four qualified dealers each add a slot and field.
        if !(4 + 64 + FIXED_RELEASE_FIELDS + 3 * SHARE_BYTES..=4 + 64 + FIXED_RELEASE_FIELDS + 4 * SHARE_BYTES).contains(&len) {
            return Err(bad("invalid successor release width"));
        }
        let message = take_bytes(&mut bytes, len).map_err(encoding)?;
        let signature = take_bytes(&mut bytes, 3309).map_err(encoding)?;
        let row = decode_release(message, signature).map_err(encoding)?;
        if row.context.round_ref.len() != 64 || row.holder_slot >= 4 || !(3..=4).contains(&row.shares.len())
            || row.shares.iter().any(|(dealer, _)| *dealer >= 4)
        {
            return Err(bad("release row differs from successor roster dimensions"));
        }
        rows.push(row);
    }
    if !bytes.is_empty() {
        return Err(bad("trailing successor release bytes"));
    }
    Ok(rows)
}

fn decode_release<S>(mut message: &[u8], signature: S) -> Result<RetainedRelease<'_, S>, ReleaseBatchCarrierError> {
    use ReleaseBatchCarrierError::Encoding;
    let round_len = take_count(&mut message)?;
    if round_len == 0 {
        return Err(Encoding);
    }
    let round_ref = take_bytes(&mut message, round_len)?;
    let context = Tb1ReleaseContext { round_ref, qual_root: *take(&mut message)?, freeze_id: *take(&mut message)? };
    let holder_slot = take_count(&mut message)?;
    let count = take_count(&mut message)?;
    if count.checked_mul(SHARE_BYTES) != Some(message.len()) {
        return Err(Encoding);
    }
    let mut shares = Vec::with_capacity(count);
    for _ in 0..count {
        let slot = take_count(&mut message)?;
        if shares.last().is_some_and(|(prior, _)| *prior >= slot) {
            return Err(Encoding);
        }
        let value = Tb1Field::from_bytes(take(&mut message)?).ok_or(Encoding)?;
        shares.push((slot, value));
    }
    Ok(RetainedRelease { context, holder_slot, shares, signature })
}

fn take_count(input: &mut &[u8]) -> Result<usize, ReleaseBatchCarrierError> {
    usize::try_from(u32::from_be_bytes(*take(input)?)).map_err(|_| ReleaseBatchCarrierError::Limit)
}

fn take<'a, const N: usize>(input: &mut &'a [u8]) -> Result<&'a [u8; N], ReleaseBatchCarrierError> {
    let (field, tail) = input.split_first_chunk::<N>().ok_or(ReleaseBatchCarrierError::Encoding)?;
    *input = tail;
    Ok(field)
}

fn take_bytes<'a>(input: &mut &'a [u8], len: usize) -> Result<&'a [u8], ReleaseBatchCarrierError> {
    let (field, tail) = input.split_at_checked(len).ok_or(ReleaseBatchCarrierError::Encoding)?;
    *input = tail;
    Ok(field)
}
