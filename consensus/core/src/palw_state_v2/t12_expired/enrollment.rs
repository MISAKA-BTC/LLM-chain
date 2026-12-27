//! Selected-parent replay for the proposed T12 enrollment. This is the
//! receipt layer *after* native spend validation, not a payment verifier.
//! There is no admission dispatch, signer or published profile here.
use super::{
    Draft, Parts, Review, TABLE, invalid,
    proposal::{PACKET, pinned, review_inner},
    transport::{CLOSE, DRAFT, PART},
};
use crate::{
    Hash64,
    config::params::Params,
    constants::{MAX_TX_IN_SEQUENCE_NUM, TX_VERSION},
    palw_mode_v2::PalwConsensusMode,
    palw_state_v2::{PalwBlockContextV2, PalwChainStateV2, PalwTransitionExtrasV1, TransitionBuilder},
    palw_tb1::{
        common_keys::{BODY_LEN, CommonDutyKeyBinding},
        winner_capacity::funded_control_envelope,
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionOutpoint},
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io;

const SEAT: &[u8] = b"TB1/T12/expired-keys/seat/v1/";
// At most four rows in this incident, independent of the number of submitted
// drafts. The contract is in the signed packet; changing it cannot create a
// second set of slots.
fn key(incident: Hash64, seat: u8) -> Vec<u8> {
    [SEAT, incident.as_byte_slice(), &[seat]].concat()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize)]
struct Payment {
    tx: Hash64,
    full: Hash64,
    input: TransactionOutpoint,
}
impl Payment {
    fn from_tx(tx: &Transaction) -> io::Result<Self> {
        let [input] = tx.inputs.as_slice() else { return Err(invalid()) };
        let [output] = tx.outputs.as_slice() else { return Err(invalid()) };
        let envelope = funded_control_envelope();
        if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
            || tx.version != TX_VERSION
            || tx.lock_time != 0
            || tx.gas != 0
            || input.sequence != MAX_TX_IN_SEQUENCE_NUM
            || input.sig_op_count != 1
            || input.signature_script.len() as u64 != envelope.max_signature_script_bytes
            || output.value == 0
            || crate::mldsa87_primitives::p2pkh_mldsa87_payload(&output.script_public_key).is_none()
            || !tx.id_is_current()
        {
            return Err(invalid());
        }
        Ok(Self { tx: tx.id(), full: crate::hashing::tx::hash(tx), input: input.previous_outpoint })
    }
}
#[derive(Clone, Copy, Debug, BorshDeserialize, BorshSerialize)]
struct Receipt {
    block: Hash64,
    daa: u64,
    blue: u64,
    payment: Payment,
}
const HEADER: usize = 64 + 8 + 8 + 64 + 64 + 68;
struct Enrollment<'a> {
    parts: Parts<'a>,
    receipts: [Option<Receipt>; 4],
}

#[derive(Debug, Eq, PartialEq)]
pub enum EnrollmentReview {
    Part { seat: u8, received: [bool; 4] },
    AlreadySelected { seat: u8 },
    Close(Review),
}

impl<'a> Enrollment<'a> {
    fn unique(&self, payment: Payment) -> io::Result<()> {
        if [payment.tx, payment.full, payment.input.transaction_id].contains(&Hash64::default())
            || payment.input.transaction_id == payment.tx
            || self.parts.draft.terms.seats.iter().any(|s| s.bond.0 == payment.input)
            || self.receipts.iter().flatten().any(|r| {
                let prior = r.payment;
                prior.tx == payment.tx
                    || prior.full == payment.full
                    || prior.input == payment.input
                    || prior.tx == payment.input.transaction_id
                    || prior.input.transaction_id == payment.tx
            })
        {
            return Err(invalid());
        }
        Ok(())
    }

    fn restore(state: &PalwChainStateV2, parts: Parts<'a>) -> io::Result<Self> {
        let parent = parts.parent.ok_or_else(invalid)?;
        if state.last_point() != Some(&parent) || parts.received() != [false; 4] {
            return Err(invalid());
        }
        let rows = &state.kernel_route.as_ref().ok_or_else(invalid)?.aux;
        let mut set = Self { parts, receipts: [None; 4] };
        for i in 0..4 {
            let Some(row) = rows.get(&(TABLE, key(set.parts.draft.incident, i as u8))) else { continue };
            if row.len() != HEADER + PACKET {
                return Err(invalid());
            }
            let (head, packet) = row.split_at(HEADER);
            let r: Receipt = borsh::from_slice(head)?;
            if r.block == Hash64::default()
                || r.daa < set.parts.draft.terms.valid_from_daa
                || r.daa >= set.parts.draft.enrollment_end
                || r.daa > parent.daa_score
                || r.blue > parent.blue_score
                || (r.blue == parent.blue_score) != (r.block == parent.block)
                || (r.block == parent.block && r.daa != parent.daa_score)
                || set.receipts.iter().flatten().any(|old| {
                    old.block == r.block
                        || old.blue == r.blue
                        || (old.daa < r.daa && old.blue > r.blue)
                        || (old.daa > r.daa && old.blue < r.blue)
                })
            {
                return Err(invalid());
            }
            set.unique(r.payment)?;
            if !set.parts.insert(i, packet)? {
                return Err(invalid());
            }
            set.receipts[i] = Some(r);
        }
        Ok(set)
    }

    // No changes to authority, bond or capacity until the separately funded close.
    fn stage(mut self, b: &mut TransitionBuilder<'_>, at: &PalwBlockContextV2, tx: &Transaction) -> io::Result<EnrollmentReview> {
        let parent = self.parts.parent.ok_or_else(invalid)?;
        let draft = self.parts.draft;
        if b.state.last_point() != Some(&parent)
            || at.block == Hash64::default()
            || at.block == parent.block
            || at.daa_score < parent.daa_score
            || at.blue_score <= parent.blue_score
            || at.daa_score < draft.terms.valid_from_daa
            || at.daa_score >= draft.enrollment_end
            || tx.payload.len() != PART.len() + PACKET
        {
            return Err(invalid());
        }
        let packet = tx.payload.strip_prefix(PART).ok_or_else(invalid)?;
        let row: CommonDutyKeyBinding = borsh::from_slice(&packet[..BODY_LEN])?;
        let i = usize::from(row.seat);
        let payment = Payment::from_tx(tx)?;
        if !self.parts.insert(i, packet)? {
            if self.receipts[i].map(|r| r.payment) != Some(payment) {
                return Err(invalid());
            }
            return Ok(EnrollmentReview::AlreadySelected { seat: row.seat });
        }
        self.unique(payment)?;
        let k = key(draft.incident, row.seat);
        let rows = &b.state.kernel_route.as_ref().ok_or_else(invalid)?.aux;
        if (0..4).any(|s| rows.contains_key(&(TABLE, key(draft.incident, s))) != self.receipts[s as usize].is_some()) {
            return Err(invalid());
        }
        let receipt = Receipt { block: at.block, daa: at.daa_score, blue: at.blue_score, payment };
        let body: [u8; HEADER] = borsh::to_vec(&receipt)?.try_into().map_err(|_| invalid())?;
        let value = [body.as_slice(), packet].concat();
        b.write_kernel_row(TABLE, k, Some(value)).map_err(io::Error::other)?;
        Ok(EnrollmentReview::Part { seat: row.seat, received: self.parts.received() })
    }

    fn close(&self, tx: &Transaction) -> io::Result<[&[u8]; 4]> {
        if tx.payload.len() != CLOSE.len() + DRAFT + 320 || tx.payload != self.parts.close_frame()? {
            return Err(invalid());
        }
        self.unique(Payment::from_tx(tx)?)?;
        self.parts.packets()
    }
}

/// Review a carrier against the four selected receipts only. The profile must
/// supply the draft independently of the carrier. Never use the return value
/// as authorization to dispatch, sign or change the selected state.
pub fn review_carrier(
    native: &dyn crate::api::ConsensusApi,
    params: &Params,
    state: &PalwChainStateV2,
    at: &PalwBlockContextV2,
    extras: &PalwTransitionExtrasV1,
    rule: Hash64,
    draft: &Draft,
    tx: &Transaction,
    unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
) -> io::Result<EnrollmentReview> {
    pinned(native, state, || {
        let set = Enrollment::restore(state, Parts::open(params, state, rule, draft, at)?)?;
        if tx.payload.starts_with(CLOSE) {
            let packets = set.close(tx)?;
            return review_inner(params, state, at, extras, rule, draft, packets, unspent).map(EnrollmentReview::Close);
        }
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return Err(invalid()) };
        let mut b = TransitionBuilder::try_new(state, &bundle.state, false, false, false, false, extras).map_err(io::Error::other)?;
        set.stage(&mut b, at, tx)
    })
}

#[cfg(test)]
pub(super) fn exercise(incident: &super::Incident, draft: &Draft, owners: [&[u8]; 4], verified: &Parts<'_>) {
    use crate::{
        mldsa87_primitives::p2pkh_mldsa87_spk,
        palw_state_v2::{
            apply_delta_v2,
            fast_cycle::tests::{finish, fixture},
            revert_delta_v2,
        },
        tx::{TransactionInput, TransactionOutput},
    };
    let (policy, mut parent, _, extras) = fixture();
    let h = Hash64::from_u64_word;
    let at = |n: u64| PalwBlockContextV2 { block: h(5000 + n), daa_score: 40000 + n, blue_score: 150000 + n, subsidy: 0 };
    parent.last_point = Some(at(0));
    let read = |state: &PalwChainStateV2| {
        let mut p = Parts::new(incident, draft, draft.id().unwrap(), owners).unwrap();
        p.parent = state.last_point().copied();
        Enrollment::restore(state, p)
    };
    // Synthetic outer spend after the native validation boundary. All inner
    // owner, worker and channel signatures are checked afresh on every read.
    let tx = |n: u64, payload: Vec<u8>| {
        let input = TransactionInput::new(
            TransactionOutpoint::new(h(900 + n), 0),
            vec![1; funded_control_envelope().max_signature_script_bytes as usize],
            MAX_TX_IN_SEQUENCE_NUM,
            1,
        );
        let output = TransactionOutput::new(10000, p2pkh_mldsa87_spk(&[1; 64]));
        Transaction::new(TX_VERSION, vec![input], vec![output], 0, SUBNETWORK_ID_PALW_LIFECYCLE.clone(), 0, payload)
    };
    let part = |i: usize, n: u64| tx(n, [PART.as_slice(), verified.packets().unwrap()[i]].concat());
    let close = tx(4, verified.close_frame().unwrap());
    let mut accepted = [false; 4];
    let start = parent.state_root();
    let mut changes = Vec::new();
    for (offset, i) in [2usize, 3, 0, 1].into_iter().enumerate() {
        let next = at(1 + offset as u64);
        let original = part(i, i as u64);
        let mut b = TransitionBuilder::new(&parent, &policy, false, false, false, false, &extras);
        assert!(read(&parent).unwrap().close(&close).is_err());
        assert!(read(&parent).unwrap().stage(&mut b, &at(16), &original).is_err());
        if offset != 0 {
            assert!(read(&parent).unwrap().stage(&mut b, &next, &part(i, 2)).is_err());
        }
        assert!(b.entries.is_empty());
        accepted[i] = true;
        let status = read(&parent).unwrap().stage(&mut b, &next, &original).unwrap();
        assert_eq!(status, EnrollmentReview::Part { seat: i as u8, received: accepted });
        let other = part((i + 1) % 4, 9);
        assert!(read(&parent).unwrap().stage(&mut b, &next, &other).is_err());
        let (after, delta) = finish(b, next, 11 + offset as u64);
        let replay = apply_delta_v2(&parent, &delta, &policy).unwrap();
        assert_eq!(replay.state_root(), after.state_root());
        assert_eq!(read(&replay).unwrap().parts.received(), accepted);
        let mut retry = TransitionBuilder::new(&replay, &policy, false, false, false, false, &extras);
        let later = at(2 + offset as u64);
        assert_eq!(
            read(&replay).unwrap().stage(&mut retry, &later, &original).unwrap(),
            EnrollmentReview::AlreadySelected { seat: i as u8 }
        );
        let mut changed = original.clone();
        changed.inputs[0].signature_script[100] ^= 1;
        changed.finalize();
        assert_eq!(changed.id(), original.id());
        assert!(read(&replay).unwrap().stage(&mut retry, &later, &changed).is_err());
        assert!(read(&replay).unwrap().stage(&mut retry, &later, &part(i, 13)).is_err());
        assert!(retry.entries.is_empty());
        assert!(!replay.kernel_route.as_ref().unwrap().aux.contains_key(&(TABLE, incident.consumption_key())));
        changes.push(delta);
        parent = replay;
    }
    let all = read(&parent).unwrap();
    assert_eq!(all.close(&close).unwrap(), verified.packets().unwrap());
    let reused = tx(2, verified.close_frame().unwrap());
    assert!(all.close(&reused).is_err());
    let mut wrong = close.clone();
    *wrong.payload.last_mut().unwrap() ^= 1;
    wrong.finalize();
    assert!(all.close(&wrong).is_err());
    for i in 0..4u8 {
        let mut corrupt = parent.clone();
        let rows = &mut corrupt.kernel_route.as_mut().unwrap().aux;
        let k = (TABLE, key(incident.id, i));
        let row = rows.get_mut(&k).unwrap();
        *row.last_mut().unwrap() ^= 1;
        assert!(read(&corrupt).is_err());
        corrupt.kernel_route.as_mut().unwrap().aux.remove(&k);
        assert!(read(&corrupt).unwrap().close(&close).is_err());
    }
    for delta in changes.iter().rev() {
        parent = revert_delta_v2(&parent, delta, &policy).unwrap();
        assert!(read(&parent).unwrap().close(&close).is_err());
    }
    assert_eq!(parent.state_root(), start);
    for delta in &changes {
        parent = apply_delta_v2(&parent, delta, &policy).unwrap();
    }
    assert_eq!(read(&parent).unwrap().close(&close).unwrap(), verified.packets().unwrap());
}
