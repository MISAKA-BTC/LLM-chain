//! Evidence for contradictory common-duty ShareRelease messages.
//! The body after TAG is a two-row TB1REL03 or plan-bound SCHEDULE TB1REL01 batch. Publication replay, an
//! omitted response, and a different freeze are not contradictions.
mod native;
use super::{decode_successor_rows, release_message};
use crate::{
    Hash64,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        rebootstrap::RecoveryPurpose, releases::Tb1HolderRelease, signatures::COMMON_RELEASE_CONTEXT,
        vss_public::successor_ready::CommonVssEpoch,
    },
};
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey, portable};
pub use native::NativeEvidence;
use std::io;

pub const TAG: &[u8; 8] = b"TB1CEV02";
pub const MAX_PAYLOAD: usize = TAG.len() + MAX_BATCH;
const MAX_BATCH: usize = 12 + 2 * (4 + 204 + 4 * 70 + 4627);

/// Form a deterministic evidence carrier from two original message/signature packets.
pub fn compose_payload(first: &[u8], second: &[u8]) -> Option<Vec<u8>> {
    compose(first, second, super::COMMON_BATCH_TAG)
}

pub fn is_schedule_evidence(payload: &[u8]) -> bool {
    payload.strip_prefix(TAG).is_some_and(|batch| batch.starts_with(super::TAG))
}

/// Pair original SCHEDULE ShareRelease packets from the same holder.
pub fn compose_schedule_payload(first: &[u8], second: &[u8]) -> Option<Vec<u8>> {
    compose(first, second, super::TAG)
}

fn compose(first: &[u8], second: &[u8], tag: &[u8; 8]) -> Option<Vec<u8>> {
    let packet = |raw: &[u8]| {
        (raw.len() <= super::MAX_SUCCESSOR_PACKET_BYTES).then_some(())?;
        raw.len().checked_sub(super::SIGNATURE_BYTES)
    };
    let a = packet(first)?;
    let b = packet(second)?;
    let (left, left_len, right, right_len) = match first[..a].cmp(&second[..b]) {
        std::cmp::Ordering::Less => (first, a, second, b),
        std::cmp::Ordering::Greater => (second, b, first, a),
        std::cmp::Ordering::Equal => return None,
    };
    let batch =
        [tag.as_slice(), &2u32.to_be_bytes(), &(left_len as u32).to_be_bytes(), left, &(right_len as u32).to_be_bytes(), right]
            .concat();
    let rows = super::decode_bounded_rows(&batch, 2, MAX_BATCH, tag, super::SIGNATURE_BYTES).ok()?;
    let [a, b] = rows.as_slice() else { return None };
    if a.holder_slot != b.holder_slot || a.context != b.context || !a.shares.iter().map(|s| s.0).eq(b.shares.iter().map(|s| s.0)) {
        return None;
    }
    Some([TAG.as_slice(), &batch].concat())
}

/// The service lot has a single conflict liability even if the same evidence
/// is repackaged or the reporter uses another funding transaction.
pub fn offence_id(assignment: Hash64, seat: u8) -> Hash64 {
    use sha3::{Digest, Sha3_512};
    Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(b"MISAKA/TB1/common-duty/release-offence/v1")
            .chain_update(assignment.as_byte_slice())
            .chain_update([seat])
            .finalize()
            .into(),
    )
}

/// Selected-chain filing and actual disposition of its common service lot.
/// Evidence retained after the historical profile can have a filing without a judgement.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictStatus {
    pub offence: Hash64,
    pub filing_block: Hash64,
    pub filing_transaction: Option<Hash64>,
    pub retained_bytes: usize,
    pub collection: Option<crate::palw_state_v2::Qf1RecoveryReceipt>,
}

impl PalwChainStateV2 {
    pub fn tb1_conflict_status(&self, assignment: Hash64, seat: u8) -> io::Result<Option<ConflictStatus>> {
        if seat >= 4 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid TB1 seat"));
        }
        let Some(filing_block) = self.tb1_common_release_conflict(assignment, seat)? else { return Ok(None) };
        let filing = self.tb1_common_release_filing(assignment, seat)?;
        let offence = offence_id(assignment, seat);
        Ok(Some(ConflictStatus {
            offence,
            filing_block,
            filing_transaction: filing.as_ref().map(|(tx, _)| *tx),
            retained_bytes: filing.as_ref().map_or(0, |(_, bytes)| bytes.len()),
            collection: self.qf1_bmr1_recovery(offence),
        }))
    }
}

/// The constructor is local to signature and selected-state verification.
#[derive(Clone)]
pub struct VerifiedConflict {
    pub(crate) block: Hash64,
    pub(crate) parent: Hash64,
    pub(crate) assignment: Hash64,
    pub(crate) seat: u8,
    pub(crate) transaction: Hash64,
    pub(crate) payload: Vec<u8>,
    pub(crate) backing_value: Option<u64>,
    pub(crate) filing_payer: Option<Hash64>,
}

pub fn verify(
    state: &PalwChainStateV2,
    block: Hash64,
    parent: Hash64,
    daa: u64,
    tx: &crate::tx::Transaction,
    lookup: impl FnMut(&crate::tx::TransactionOutpoint) -> Option<crate::tx::UtxoEntry>,
) -> io::Result<Option<VerifiedConflict>> {
    if tx.subnetwork_id != crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE {
        return Ok(None);
    }
    let Some((assignment, seat)) = verify_payload(state, parent, daa, &tx.payload)? else { return Ok(None) };
    checked_transaction(state, block, parent, assignment, seat, tx, lookup)
}

fn checked_transaction(
    state: &PalwChainStateV2,
    block: Hash64,
    parent: Hash64,
    assignment: Hash64,
    seat: u8,
    tx: &crate::tx::Transaction,
    mut lookup: impl FnMut(&crate::tx::TransactionOutpoint) -> Option<crate::tx::UtxoEntry>,
) -> io::Result<Option<VerifiedConflict>> {
    let duty = state
        .tb1_common_service_duty(assignment)
        .map_err(io::Error::other)?
        .ok_or_else(|| io::Error::other("verified common service duty is missing"))?;
    let input = duty.seats[usize::from(seat)].1.0;
    let backing_value = lookup(&input).map(|entry| entry.amount);
    let filing = crate::palw_tb1::qf1_terminal_carrier::Qf1FilingSource::from_transaction(tx, lookup);
    Ok(Some(VerifiedConflict {
        backing_value,
        filing_payer: filing.funding.map(|(_, owner)| owner),
        block,
        parent,
        assignment,
        seat,
        transaction: tx.id(),
        payload: tx.payload.clone(),
    }))
}

/// Validate the signed evidence before an operator funds its carrier.
pub fn verify_payload(state: &PalwChainStateV2, parent: Hash64, daa: u64, payload: &[u8]) -> io::Result<Option<(Hash64, u8)>> {
    let Some(packet) = payload.strip_prefix(TAG) else { return Ok(None) };
    // Both a native block and the offline fee preview must use the selected
    // parent carrying the duty. A stale DAA must not reopen its evidence window.
    if state.last_point().is_none_or(|point| point.block != parent || daa < point.daa_score) {
        return Ok(None);
    }
    let Ok(rows) = decode_successor_rows(packet, 2, MAX_BATCH, true) else { return Ok(None) };
    let [left, right] = rows.as_slice() else { return Ok(None) };
    if left.holder_slot != right.holder_slot
        || left.context != right.context
        || left.shares.len() != right.shares.len()
        || left.shares == right.shares
    {
        return Ok(None);
    }
    let round = Hash64::from_bytes(left.context.round_ref.try_into().expect("bounded 64-byte release RoundRef"));
    let (epoch, qualified) = if let Some(freeze) = state.tb1_common_role_freeze(round)? {
        let Some(epoch) = CommonVssEpoch::for_role_round(state, round)? else { return Ok(None) };
        if freeze.round != round
            || epoch.round_ref(RecoveryPurpose::Role) != round
            || freeze.terms.policy_root() != epoch.plan.rounds[RecoveryPurpose::Role.ordinal() as usize].freeze_policy
            || left.context.freeze_id != freeze.id().as_bytes()
            || left.context.qual_root != freeze.qual_root.as_bytes()
            || freeze.qualified_dealer_mask > 15
            || freeze.qualified_dealer_mask.count_ones() < 3
        {
            return Ok(None);
        }
        (epoch, freeze.qualified_dealer_mask)
    } else {
        let Some([_, close, freeze]) = state.tb1_short_freeze(round)? else { return Ok(None) };
        if freeze.as_bytes() != left.context.freeze_id {
            return Ok(None);
        }
        let purpose = if state.tb1_exec_close_receipt(close).is_some() {
            RecoveryPurpose::Exec
        } else if state.tb1_panel_close(close).is_some() {
            RecoveryPurpose::Panel
        } else {
            return Ok(None);
        };
        let original = super::resolve_release(state, purpose, close, false)?;
        let crate::palw_tb1::common_role::RoleSource::Common(epoch) = original.source else { return Ok(None) };
        if original.round_ref != round || original.freeze_id != left.context.freeze_id || original.qual_root != left.context.qual_root
        {
            return Ok(None);
        }
        let mask = original.qualified.into_iter().fold(0u8, |bits, dealer| bits | (1 << dealer));
        (epoch, mask)
    };
    let assignment = epoch.assignment;
    let seat = left.holder_slot as u8; // decoder restricts both slots to 0..4
    let Some(duty) = state.tb1_common_service_duty(assignment).map_err(|_| io::Error::other("unreadable TB1 common duty"))? else {
        return Ok(None);
    };
    if daa >= duty.evidence_until_exclusive || state.tb1_common_release_conflict(assignment, seat)?.is_some() {
        return Ok(None);
    }
    if !signed_rows_match(&rows, qualified, &epoch.keys[left.holder_slot], COMMON_RELEASE_CONTEXT) {
        return Ok(None);
    }
    Ok(Some((assignment, seat)))
}

fn signed_rows_match(rows: &[super::RetainedRelease<'_, &[u8]>], mask: u8, public: &[u8; 2592], domain: &[u8]) -> bool {
    let dealers = || (0usize..4).filter(|&i| mask & (1u8 << i) != 0);
    let key = MLDSA87VerificationKey::new(*public);
    let mut previous = None;
    for record in rows.iter() {
        if !record.shares.iter().map(|(dealer, _)| *dealer).eq(dealers()) {
            return false;
        }
        let row = Tb1HolderRelease { context: record.context, holder_slot: record.holder_slot, shares: &record.shares };
        let Some(message) = release_message(&row, MAX_BATCH) else { return false };
        let Ok(sig) = record.signature.try_into() else { return false };
        // Canonical order uses signed messages and is independent of signature randomness.
        if previous.as_ref().is_some_and(|first| first >= &message)
            || portable::verify(&key, &message, domain, &MLDSA87Signature::new(sig)).is_err()
        {
            return false;
        }
        previous = Some(message);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_tb1::{Tb1Field, releases::Tb1ReleaseContext};
    use kaspa_math::Uint576;
    use libcrux_ml_dsa::ml_dsa_87::{generate_key_pair, sign};
    #[test]
    fn identical_messages_alternate_domains_and_different_dealer_sets_are_rejected() {
        let keys = generate_key_pair([13; 32]);
        let key = keys.verification_key.as_slice().try_into().unwrap();
        let context = Tb1ReleaseContext { round_ref: &[1; 64], qual_root: [2; 64], freeze_id: [3; 64] };
        let packet = |value, domain: &[u8]| {
            let shares = [1u64, 2, value].map(|v| Tb1Field(Uint576::from_u64(v)));
            let pairs = [(0, shares[0]), (1, shares[1]), (2, shares[2])];
            let row = Tb1HolderRelease { context, holder_slot: 2, shares: &pairs };
            let message = release_message(&row, MAX_BATCH).unwrap();
            let signature = sign(&keys.signing_key, &message, domain, [0; 32]).unwrap();
            [&(message.len() as u32).to_be_bytes()[..], &message, signature.as_slice()].concat()
        };
        let a = packet(3, COMMON_RELEASE_CONTEXT);
        let b = packet(4, COMMON_RELEASE_CONTEXT);
        let wrong = packet(4, b"other");
        let check = |first: &[u8], second: &[u8], mask| {
            let payload = [b"TB1REL03".as_slice(), &2u32.to_be_bytes(), first, second].concat();
            let rows = decode_successor_rows(&payload, 2, MAX_BATCH, true).unwrap();
            signed_rows_match(&rows, mask, key, COMMON_RELEASE_CONTEXT)
        };
        assert!(check(&a, &b, 7));
        assert!(!check(&a, &a, 7));
        assert!(!check(&b, &a, 7));
        assert!(!check(&a, &b, 11));
        assert!(!check(&a, &wrong, 7));

        let native_domain = crate::palw_tb1::signatures::RELEASE_CONTEXT;
        let first = packet(3, native_domain);
        let second = packet(4, native_domain);
        let encoded = compose_schedule_payload(&first[4..], &second[4..]).unwrap();
        assert_eq!(Some(encoded.clone()), compose_schedule_payload(&second[4..], &first[4..]));
        assert!(encoded.len() <= MAX_PAYLOAD);
        assert!(compose_schedule_payload(&first[4..], &first[4..]).is_none());
        let mut randomized = first[4..].to_vec();
        *randomized.last_mut().unwrap() ^= 1;
        assert!(compose_schedule_payload(&first[4..], &randomized).is_none());
        let batch = encoded.strip_prefix(TAG).unwrap();
        let rows = super::super::decode_bounded_rows(batch, 2, MAX_BATCH, super::super::TAG, super::super::SIGNATURE_BYTES).unwrap();
        assert!(signed_rows_match(&rows, 7, key, native_domain));
        assert!(!signed_rows_match(&rows, 7, key, COMMON_RELEASE_CONTEXT));
        assert!(!signed_rows_match(&rows, 15, key, native_domain));
        assert!(decode_successor_rows(batch, 2, MAX_BATCH, true).is_err());

        // Changing the signed qualification/freeze, holder or dealer-set does
        // not create a contradictory signature for the original context.
        for offset in [4 + 4, 4 + 4 + 64, 4 + 4 + 128, 4 + 4 + 192 + 3] {
            let mut other = second.clone();
            other[offset] ^= 1;
            assert!(compose_schedule_payload(&first[4..], &other[4..]).is_none());
        }
        let mut changed_dealer = second.clone();
        changed_dealer[4 + 204 + 2 * 70 + 3] = 3;
        assert!(compose_schedule_payload(&first[4..], &changed_dealer[4..]).is_none());
    }
}
