//! Selected-parent replay for the proposed T12 enrollment. The
//! local review also checks the live payer. Native spend validation remains mandatory.
//! The native dispatch remains inactive until a separate release. No signer here.
use super::{
    Draft, Parts, Review, TABLE, Transport, invalid,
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
    tx::{PopulatedTransaction, Transaction, TransactionOutpoint, UtxoEntry},
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io;

mod block;
pub mod consent;
pub(super) mod fold;
pub(super) mod native;
pub mod payments;
mod relay;
pub use fold::CheckedEnrollment;
pub use relay::check_local_relay;
pub(super) mod capacity;
mod checkpoint;
mod local;
mod snapshot;
pub use snapshot::SnapshotCodec;
pub use local::restore_local_state;
pub(crate) use local::{check as check_pinned_rpc, decode_pinned_rpc};
pub(super) mod history;
mod rows;
pub use checkpoint::RestoredEnrollment;
pub(crate) use checkpoint::SavedRoute;
pub(crate) use rows::IncidentFrames;
mod wire;
pub use wire::ReviewContract;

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
#[derive(Clone, Copy, BorshSerialize, BorshDeserialize, Debug, Eq, PartialEq)]
pub(super) struct Opening {
    pub(super) parent: Hash64,
    pub(super) points: [(Hash64, u64); 4],
    pub(super) tx: Hash64,
    pub(super) full: Hash64,
}
// Only called on a selected state produced by the native fold. Verify
// references to the exact original packets without repeating the twenty
// signature checks on every read. Import still requires the full review.
pub(super) fn bound_packets(
    state: &PalwChainStateV2,
    incident: &super::Incident,
    draft: &Draft,
    opening: Opening,
    refs: [Hash64; 5],
) -> io::Result<()> {
    rows::check(state, draft, Some(incident))?;
    let rows = &state.kernel_route.as_ref().ok_or_else(invalid)?.aux;
    for (i, point) in opening.points.iter().enumerate() {
        let raw = rows.get(&(TABLE, key(draft.incident, i as u8))).ok_or_else(invalid)?;
        if raw.len() != HEADER + PACKET {
            return Err(invalid());
        }
        let (head, packet) = raw.split_at(HEADER);
        let receipt: Receipt = borsh::from_slice(head)?;
        let row = state.tb1_common_duty_keys(refs[0], i as u8)?.ok_or_else(invalid)?;
        if *point != (receipt.block, receipt.blue)
            || !(draft.terms.valid_from_daa..draft.enrollment_end).contains(&receipt.daa)
            || super::parts::packet_id(refs[0], i, packet) != refs[i + 1]
            || borsh::to_vec(&row)? != packet[..BODY_LEN]
        {
            return Err(invalid());
        }
    }
    Ok(())
}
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

fn unique_payment(draft: &Draft, receipts: &[Option<Receipt>; 4], payment: Payment) -> io::Result<()> {
    if [payment.tx, payment.full, payment.input.transaction_id].contains(&Hash64::default())
        || payment.input.transaction_id == payment.tx
        || draft.terms.seats.iter().any(|s| s.bond.0 == payment.input)
        || receipts.iter().flatten().any(|r| {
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

impl<'a> Enrollment<'a> {
    fn unique(&self, payment: Payment) -> io::Result<()> {
        unique_payment(self.parts.draft, &self.receipts, payment)
    }

    fn restore(state: &PalwChainStateV2, parts: Parts<'a>) -> io::Result<Self> {
        rows::check(state, parts.draft, None)?;
        Self::verify_rows(state, parts)
    }

    // Only after checking the exact open/closed row set. A closed set can
    // be inspected on import but can never feed a second opening.
    fn verify_rows(state: &PalwChainStateV2, parts: Parts<'a>) -> io::Result<Self> {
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

    fn opening(&self, tx: &Transaction) -> io::Result<Opening> {
        self.close(tx)?;
        let [Some(a), Some(b), Some(c), Some(d)] = self.receipts else { return Err(invalid()) };
        Ok(Opening {
            parent: self.parts.parent.ok_or_else(invalid)?.block,
            points: [a, b, c, d].map(|r| (r.block, r.blue)),
            tx: tx.id(),
            full: crate::hashing::tx::hash(tx),
        })
    }

    fn close(&self, tx: &Transaction) -> io::Result<[&[u8]; 4]> {
        if tx.payload.len() != CLOSE.len() + DRAFT + 320 || tx.payload != self.parts.close_frame()? {
            return Err(invalid());
        }
        self.unique(Payment::from_tx(tx)?)?;
        self.parts.packets()
    }
}

// Do not derive a fresh quote from the new parent after the first spend.
// The preflight covers all five originals. Check the input on this branch
// again immediately before and after verification.
fn check_payment(
    params: &Params,
    parent: &PalwBlockContextV2,
    plan: &Transport,
    index: usize,
    tx: &Transaction,
    entry: UtxoEntry,
) -> io::Result<()> {
    let expected = plan.costs.get(index).ok_or_else(invalid)?;
    if plan.ids[index] != tx.id()
        || plan.parent.daa_score > parent.daa_score
        || plan.parent.blue_score > parent.blue_score
        || wire::measure(params, &plan.parent, tx, entry)? != *expected
    {
        return Err(invalid());
    }
    Ok(())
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
    plan: &Transport,
    tx: &Transaction,
) -> io::Result<EnrollmentReview> {
    review_at_tip(native, params, state, at, extras, rule, draft, Some(plan), tx)
}

// Only wallet preflight may report an already selected receipt as a no-op.
// A block candidate must have an independent, currently unspent input.
fn review_at_tip(
    native: &dyn crate::api::ConsensusApi,
    params: &Params,
    state: &PalwChainStateV2,
    at: &PalwBlockContextV2,
    extras: &PalwTransitionExtrasV1,
    rule: Hash64,
    draft: &Draft,
    wallet: Option<&Transport>,
    tx: &Transaction,
) -> io::Result<EnrollmentReview> {
    pinned(native, state, || {
        let set = Enrollment::restore(state, Parts::open(params, state, rule, draft, at)?)?;
        let parent = state.last_point().ok_or_else(invalid)?;
        if let Some(plan) = wallet {
            if draft.id()? != plan.reference[0]
                || (plan.parent.block != parent.block
                    && !native.is_chain_ancestor_of(plan.parent.block, parent.block).map_err(io::Error::other)?)
                || set.receipts.iter().enumerate().any(|(i, r)| r.is_some_and(|r| r.payment.tx != plan.ids[i]))
            {
                return Err(invalid());
            }
        }
        let index = if tx.payload.starts_with(CLOSE) {
            if let Some(plan) = wallet {
                if set.parts.reference()? != plan.reference {
                    return Err(invalid());
                }
            }
            if tx.payload.len() != CLOSE.len() + DRAFT + 320 {
                return Err(invalid());
            }
            4
        } else {
            let packet = tx.payload.strip_prefix(PART).filter(|p| p.len() == PACKET).ok_or_else(invalid)?;
            let row: CommonDutyKeyBinding = borsh::from_slice(&packet[..BODY_LEN])?;
            let i = usize::from(row.seat);
            if i >= 4 {
                return Err(invalid());
            }
            if let Some(receipt) = set.receipts[i] {
                // A selected input has already been spent. Only a byte-identical
                // local observation is a no-op; it cannot authorize submission.
                if wallet.is_none() || Payment::from_tx(tx)? != receipt.payment {
                    return Err(invalid());
                }
                return Ok(EnrollmentReview::AlreadySelected { seat: row.seat });
            }
            i
        };
        let source = Payment::from_tx(tx)?.input;
        let read = || -> io::Result<_> {
            let (point, daa, locked) = native.palw_locked_bond_outpoints_with_point_v1().map_err(io::Error::other)?;
            if point != parent.block
                || daa < parent.daa_score
                || locked.contains(&source)
                || state.bond(&crate::palw_state_v2::PalwBondKeyV2(source)).is_some()
                || native.palw_bond_payout_payload_v2(crate::palw_state_v2::PalwBondKeyV2(source)).is_some()
            {
                return Err(invalid());
            }
            Ok((daa, native.get_virtual_utxo_entry(source).ok_or_else(invalid)?))
        };
        let before = read()?;
        capacity::carrier(params, state, at, tx)?;
        if let Some(plan) = wallet {
            check_payment(params, parent, plan, index, tx, before.1.clone())?;
        } else {
            wire::measure(params, parent, tx, before.1.clone())?;
        }
        let result = set.trial(params, state, at, extras, rule, tx, |p| native.get_virtual_utxo_entry(*p).map(|e| e.amount))?;
        if read()? != before {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(result)
    })
}

#[cfg(test)]
pub(super) fn exercise(params: &Params, incident: &super::Incident, draft: &Draft, owners: [&[u8]; 4], verified: &Parts<'_>) {
    use crate::{
        mldsa87_primitives::p2pkh_mldsa87_spk,
        palw_state_v2::{
            apply_delta_v2,
            fast_cycle::tests::{finish, fixture},
            revert_delta_v2,
        },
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
    // Test-only fee key and outputs with the observed T12 sizes. Use the
    // native input verifier, not a mocked signature or a dummy payer script.
    use libcrux_ml_dsa::ml_dsa_87;
    let signer = ml_dsa_87::generate_key_pair([91; 32]);
    let public = signer.verification_key.as_slice();
    let payer = kaspa_hashes::blake2b_512_address_payload(public);
    let entry = UtxoEntry::new(6_081_608_351, p2pkh_mldsa87_spk(payer.as_byte_slice()), 21213, true);
    let point = |n: u64| TransactionOutpoint::new(h(900 + n), 0);
    let inputs = std::array::from_fn(|i| super::FeeInput { point: point(i as u64), payer, cap: 652062 });
    let plan = verified
        .preview_transport(
            params,
            || verified.parent,
            inputs,
            2863010,
            |_| Some(entry.clone()),
            |m| Some((10 * m + 10 * m / 4).max(250000)),
        )
        .unwrap();
    let tx = |n, payload| fee_tx(n, payload, &plan, &entry);
    let part = |i: usize, n: u64| tx(n, [PART.as_slice(), verified.packets().unwrap()[i]].concat());
    let close = tx(4, verified.close_frame().unwrap());
    let validate = |tx: &Transaction, index| check_payment(params, &at(6), &plan, index, tx, entry.clone());
    validate(&close, 4).unwrap();
    let mut changed = close.clone();
    changed.outputs[0].value -= 1;
    changed.finalize();
    assert!(validate(&changed, 4).is_err());
    let changed = close.clone();
    changed.set_mass(close.mass() + 1);
    assert!(validate(&changed, 4).is_err());
    let mut young = entry.clone();
    young.block_daa_score = 40000;
    assert!(check_payment(params, &at(6), &plan, 4, &close, young).is_err());
    let mut accepted = [false; 4];
    // Exercise the post-admission ledger boundary with test keys and
    // synthetic collateral only. No claim of public UTXO ownership.
    let t = &draft.terms;
    let history = super::tests::public_rows().kernel_route.unwrap().aux;
    parent.kernel_route.as_mut().unwrap().aux.extend(history.clone());
    let template = parent.bonds.values().next().unwrap().clone();
    for (i, seat) in t.seats.iter().enumerate() {
        let mut bond = template.clone();
        bond.operator_id = seat.operator;
        bond.pubkey = owners[i].to_vec();
        bond.collateral = 1_000_000_000;
        bond.payout_payload = seat.operator;
        assert!(parent.bonds.insert(seat.bond, bond).is_none());
    }
    let descriptor = borsh::to_vec(draft).unwrap();
    let id = draft.id().unwrap();
    let decode = |bytes: &[u8]| ReviewContract::decode(draft.rules, draft.fence, id, bytes);
    assert!(ReviewContract::decode(h(42), draft.fence, id, &descriptor).is_err());
    assert!(ReviewContract::decode(draft.rules, draft.fence + 1, id, &descriptor).is_err());
    assert!(ReviewContract::decode(draft.rules, draft.fence, h(42), &descriptor).is_err());
    assert!(decode(&descriptor[1..]).is_err());
    let mut altered = descriptor.clone();
    *altered.last_mut().unwrap() ^= 1;
    assert!(decode(&altered).is_err());
    assert!(decode(&[descriptor.as_slice(), &[0]].concat()).is_err());
    let contract = decode(&descriptor).unwrap();
    let configured = super::EnrollmentFence::candidate(params, &parent, draft.fence, id, &descriptor).unwrap();
    let mut chain = history::tests::Chain::default();
    let relay = |s: &PalwChainStateV2, at: &PalwBlockContextV2, t: &Transaction| {
        let view = crate::utxo::utxo_collection::UtxoCollection::from([(t.inputs[0].previous_outpoint, entry.clone())]);
        check_local_relay(&configured, s.last_point().unwrap().block, Some(s), at.blue_score, at.daa_score, t, &view)
    };
    let frames = verified.frames().unwrap();
    let pay = |s: &PalwChainStateV2, tip: &PalwBlockContextV2, points, limit| {
        payments::Payments::review(
            &configured,
            s,
            tip,
            id,
            std::array::from_fn(|i| frames[i].as_slice()),
            points,
            std::array::from_fn(|_| entry.clone()),
            limit,
            |m| Some((10 * m + 10 * m / 4).max(250000)),
        )
    };
    let start = parent.state_root();
    let mut changes = Vec::new();
    for (offset, i) in [2usize, 3, 0, 1].into_iter().enumerate() {
        let original = part(i, i as u64);
        let next = chain.append(params, &parent, Some(original.clone()));
        let batch = pay(&parent, &next, inputs, 2863010).unwrap();
        assert_eq!(batch.selected(), accepted);
        assert_eq!(batch.ids(), plan.ids);
        assert_eq!(batch.payload(4).unwrap(), close.payload);
        assert!(batch.verify(5, &close).is_err());
        assert!(batch.verify((i + 1) % 4, &original).is_err());
        batch.verify(i, &original).unwrap();
        if offset == 0 {
            assert!(pay(&parent, &next, inputs, 2863009).is_err());
            let mut collision = inputs;
            collision[4] = collision[2];
            assert!(pay(&parent, &next, collision, 2863010).is_err());
            let mut packets: [&[u8]; 4] = std::array::from_fn(|k| frames[k].as_slice());
            packets.swap(1, 2);
            assert!(
                payments::Payments::review(
                    &configured,
                    &parent,
                    &next,
                    id,
                    packets,
                    inputs,
                    std::array::from_fn(|_| entry.clone()),
                    2863010,
                    |_| Some(1)
                )
                .is_err()
            );
        } else {
            let mut alternate = inputs;
            alternate[2].point = point(19);
            assert!(pay(&parent, &next, alternate, 2863010).is_err());
        }
        validate(&original, i).unwrap();
        assert!(validate(&original, (i + 1) % 4).is_err());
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
        // A verifier with no wallet and no Transport sees the same transition.
        let parent_id = parent.last_point().unwrap().block;
        use crate::{block::Block, utxo::utxo_collection::UtxoCollection};
        let candidate = chain.candidate();
        assert_eq!(relay(&parent, &next, &original), Ok(()));
        assert!(relay(&parent, &next, &close).is_err());
        if offset == 0 {
            use crate::errors::tx::TxRuleError;
            let empty = UtxoCollection::new();
            let test =
                |network: &Params, tip, daa| check_local_relay(network, tip, Some(&parent), next.blue_score, daa, &original, &empty);
            assert!(test(params, parent_id, next.daa_score).is_ok()); // pre-existing opaque relay policy
            assert!(test(&configured, h(9999), next.daa_score).unwrap_err().is_local_native_retry_v1());
            assert_eq!(test(&configured, parent_id, next.daa_score), Err(TxRuleError::T12EnrollmentRefused));
            assert!(relay(&parent, &PalwBlockContextV2 { daa_score: draft.enrollment_end, ..next }, &original).is_err());
            assert!(relay(&parent, &PalwBlockContextV2 { daa_score: draft.fence - 1, ..next }, &original).is_err());
            let mut wrong = original.payload.clone();
            *wrong.last_mut().unwrap() ^= 1;
            // Authentic fee payer, wrong channel consent.
            assert_eq!(relay(&parent, &next, &tx(i as u64, wrong)), Err(TxRuleError::T12EnrollmentRefused));
        } else {
            assert!(relay(&parent, &next, &part(i, 2)).is_err());
        }
        let historical = |stable, ctx: &PalwBlockContextV2, blk: &Block, utxos: &UtxoCollection| {
            contract.review_block(&history::tests::Ancestry(parent_id, stable), params, &parent, parent_id, ctx, blk, &extras, utxos)
        };
        let mut unspent = UtxoCollection::new();
        assert!(historical(true, &next, candidate, &unspent).is_err());
        unspent.insert(original.inputs[0].previous_outpoint, entry.clone());
        assert!(historical(false, &next, candidate, &unspent).is_err());
        assert_eq!(historical(true, &next, candidate, &unspent).unwrap(), status);
        let pinned = |stable, block: &Block| {
            native::verify_pinned(
                &contract,
                &history::tests::Ancestry(parent_id, stable),
                params,
                &parent,
                parent_id,
                &next,
                block,
                &extras,
                &unspent,
            )
        };
        assert!(matches!(pinned(false, candidate), Err(native::EnrollmentFault::Refused)));
        let checked = pinned(true, candidate).unwrap();
        // Replay the stored body without access to the producer's candidate.
        let wire = borsh::to_vec(&candidate.transactions.to_vec()).unwrap();
        let stored: Vec<Transaction> = borsh::from_slice(&wire).unwrap();
        let replayed = Block::from_arcs(candidate.header.clone(), stored);
        let replay_checked = pinned(true, &replayed).unwrap();
        let mut enabled = extras.clone();
        enabled.testnet_common_tb1 = true;
        fold::test_fold(params, &parent, &next, &enabled, checked, &b.entries);
        fold::test_fold(params, &parent, &next, &enabled, replay_checked, &b.entries);
        enabled.common_role_release_v2 = configured.palw_common_role_release_v2_active_at(next.daa_score);
        let mut header = (*candidate.header).clone();
        header.palw_state_root = crate::palw_fork_choice_rule_e_leaf_v3::palw_committed_state_root_v2(&parent, &configured);
        header.finalize();
        let active = Block::new(header, candidate.transactions.to_vec());
        let point = PalwBlockContextV2 { block: active.hash(), ..next };
        assert!(native::native_enrollment(&configured, draft.fence - 1).is_none());
        let rule = native::native_enrollment(&configured, point.daa_score).unwrap();
        assert!(rule.selectable(&original, Some(&parent)));
        let resolve = |network| {
            rule.clone().verify(
                &history::tests::Ancestry(parent_id, true),
                network,
                &parent,
                parent_id,
                &point,
                &active,
                &enabled,
                &unspent,
            )
        };
        assert!(resolve(params).is_err());
        assert!(resolve(&configured).unwrap().is_some());
        if offset == 0 {
            let mut ctx = next;
            ctx.daa_score += 1;
            assert!(historical(true, &ctx, candidate, &unspent).is_err());
            let mut header = (*candidate.header).clone();
            let mut txs = candidate.transactions.to_vec();
            txs.push(original.clone());
            let stale = Block::new(header.clone(), txs.clone());
            assert!(historical(true, &next, &stale, &unspent).is_err());
            header.hash_merkle_root = crate::merkle::calc_hash_merkle_root(txs.iter());
            header.finalize();
            let duplicate = Block::new(header, txs);
            assert!(historical(true, &PalwBlockContextV2 { block: duplicate.hash(), ..next }, &duplicate, &unspent).is_err());
        }
        let mut view = history::tests::WireView::new(&parent, &original, &entry);
        let check = |v: &history::tests::WireView, t: &Transaction| contract.review_wire(v, params, parent_id, &next, &extras, t);
        assert_eq!(check(&view, &original).unwrap(), status);
        view.locked = true;
        assert!(check(&view, &original).is_err());
        view.locked = false;
        let mut altered = original.clone();
        altered.inputs[0].signature_script[100] ^= 1;
        altered.finalize();
        assert!(check(&view, &altered).is_err());
        assert!(check(&view, &close).is_err());
        let other = part((i + 1) % 4, 9);
        assert!(read(&parent).unwrap().stage(&mut b, &next, &other).is_err());
        let (after, delta) = finish(b, next, 11 + offset as u64);
        let replay = apply_delta_v2(&parent, &delta, &policy).unwrap();
        assert_eq!(replay.state_root(), after.state_root());
        assert_eq!(read(&replay).unwrap().parts.received(), accepted);
        let mut retry = TransitionBuilder::new(&replay, &policy, false, false, false, false, &extras);
        let later = PalwBlockContextV2 { blue_score: next.blue_score + 1, ..at(2 + offset as u64) };
        assert_eq!(
            read(&replay).unwrap().stage(&mut retry, &later, &original).unwrap(),
            EnrollmentReview::AlreadySelected { seat: i as u8 }
        );
        assert!(relay(&replay, &later, &original).is_err());
        let undo = revert_delta_v2(&replay, &delta, &policy).unwrap();
        assert_eq!(relay(&undo, &next, &original), Ok(()));
        let view = history::tests::WireView::new(&replay, &original, &entry);
        assert!(contract.review_wire(&view, params, next.block, &later, &extras, &original).is_err());
        let mut changed = original.clone();
        changed.inputs[0].signature_script[100] ^= 1;
        changed.finalize();
        assert_eq!(changed.id(), original.id());
        assert!(validate(&changed, i).is_err());
        assert!(read(&replay).unwrap().stage(&mut retry, &later, &changed).is_err());
        assert!(read(&replay).unwrap().stage(&mut retry, &later, &part(i, 13)).is_err());
        assert!(retry.entries.is_empty());
        assert!(!replay.kernel_route.as_ref().unwrap().aux.contains_key(&(TABLE, incident.consumption_key())));
        changes.push(delta);
        parent = replay;
    }
    let all = read(&parent).unwrap();
    assert_eq!(all.close(&close).unwrap(), verified.packets().unwrap());
    let activation = chain.append(params, &parent, Some(close.clone()));
    let batch = pay(&parent, &activation, inputs, 2863010).unwrap();
    assert_eq!(batch.selected(), [true; 4]);
    batch.verify(4, &close).unwrap();
    for i in 0..4 {
        batch.verify(i, &part(i, i as u64)).unwrap();
    }
    assert_eq!(relay(&parent, &activation, &close), Ok(()));
    let mut wrong = close.payload.clone();
    *wrong.last_mut().unwrap() ^= 1;
    assert!(relay(&parent, &activation, &tx(4, wrong)).is_err());
    assert!(relay(&parent, &activation, &tx(2, close.payload.clone())).is_err());
    let parent_id = parent.last_point().unwrap().block;
    let inputs = crate::utxo::utxo_collection::UtxoCollection::from([(close.inputs[0].previous_outpoint, entry.clone())]);
    assert!(
        contract
            .review_block(
                &history::tests::Ancestry(parent_id, true),
                params,
                &parent,
                parent_id,
                &activation,
                chain.candidate(),
                &extras,
                &inputs
            )
            .is_err()
    );
    let view = history::tests::WireView::new(&parent, &close, &entry);
    // Fee data alone cannot prove four fresh collateral lots.
    assert!(contract.review_wire(&view, params, parent.last_point().unwrap().block, &activation, &extras, &close).is_err());
    let restored = super::origin::exercise(
        params,
        incident,
        draft,
        &parent,
        activation,
        verified.reference().unwrap(),
        all.opening(&close).unwrap(),
        all.close(&close).unwrap(),
    );
    chain.exercise(params, &configured, draft, restored);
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

#[cfg(test)]
fn fee_tx(n: u64, payload: Vec<u8>, plan: &Transport, entry: &UtxoEntry) -> Transaction {
    use crate::{
        hashing::{
            sighash::{Mldsa87SigHashReusedValuesUnsync, calc_mldsa87_signature_hash},
            sighash_type::SIG_HASH_ALL,
        },
        tx::{TransactionInput, TransactionOutput},
    };
    use libcrux_ml_dsa::ml_dsa_87;
    let signer = ml_dsa_87::generate_key_pair([91; 32]);
    let public = signer.verification_key.as_slice();
    let point = |n: u64| TransactionOutpoint::new(Hash64::from_u64_word(900 + n), 0);
    let cost = plan.costs[if payload.starts_with(PART) { 0 } else { 4 }];
    let input = TransactionInput::new(point(n), vec![], MAX_TX_IN_SEQUENCE_NUM, 1);
    let output = TransactionOutput::new(entry.amount - cost.fee, entry.script_public_key.clone());
    let mut tx = Transaction::new(TX_VERSION, vec![input], vec![output], 0, SUBNETWORK_ID_PALW_LIFECYCLE.clone(), 0, payload);
    tx.set_mass(cost.storage);
    let digest = calc_mldsa87_signature_hash(
        &PopulatedTransaction::new(&tx, vec![entry.clone()]),
        0,
        SIG_HASH_ALL,
        &Mldsa87SigHashReusedValuesUnsync::new(),
    );
    let sig = ml_dsa_87::sign(&signer.signing_key, digest.as_byte_slice(), b"kaspa-pq-v2/tx/mldsa87", [0; 32]).unwrap();
    let mut script = vec![0x4d];
    script.extend(((sig.as_slice().len() + 1) as u16).to_le_bytes());
    script.extend(sig.as_slice());
    script.extend([SIG_HASH_ALL.to_u8(), 0x4d]);
    script.extend((public.len() as u16).to_le_bytes());
    script.extend(public);
    tx.inputs[0].signature_script = script;
    tx.finalize();
    tx
}
