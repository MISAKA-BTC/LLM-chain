//! Follow each C cursor from the selected state before its spend. R2 must
//! already be pending in that state. Compare it with the next bound pair,
//! even if the first relay has since been collected at the current tip.
use super::*;
mod confirmed;
use kaspa_consensus_core::{
    palw_positive_assignment_material_v2::AssignmentRelayOpenV2, palw_positive_rows_v2::PositiveRowsV2,
    palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
};
use misaka_palw_positive_contract::{
    native::NativeRowKey,
    rows::{AcceptedMaterial, BalanceLeg, NativeRowBody},
};
use sponsor::{installed, order};

type Pair = (Authorization, Custody);

pub(super) struct Trace {
    open: AssignmentRelayOpenV2,
    pending: Option<Box<Pair>>,
}

// The r1 continuation spends only the service leg. The amount of the
// earlier output follows from its literal payees plus the continuation.
fn prior_fee(mut latest: BalanceLeg, initial: u64, amount: u64) -> io::Result<BalanceLeg> {
    latest.validate().map_err(|_| held())?;
    let paid = initial.checked_sub(amount).ok_or_else(held)?;
    if latest.refunded != 0 || latest.burned != 0 || paid >= latest.paid {
        return Err(held());
    }
    latest.remaining = latest.initial.checked_sub(paid).ok_or_else(held)?;
    latest.paid = paid;
    Ok(latest)
}

impl Trace {
    pub(super) fn new(
        open: AssignmentRelayOpenV2,
        count: usize,
        room: &mut Room,
        schedule: &AssignmentWorkScheduleV2,
    ) -> io::Result<Self> {
        if count != 0 {
            // Carry one pending pair across the boundary. At a single
            // step the previous bound and next pending images overlap.
            let bytes = size_of::<Pair>() as u64;
            let signatures = (count as u64).checked_mul(2).ok_or_else(capacity)?;
            let work = schedule
                .charge(AssignmentWorkQuantitiesV2 {
                    codec_steps: 0,
                    hash_bytes: 0,
                    signatures,
                    elements: 0,
                    terms: 0,
                    io_bytes: 0,
                    controls: 0,
                })
                .map_err(|_| capacity())?;
            room.reserve(bytes, 2 * bytes + 2 * size_of::<FundingRow>() as u64, 0, work, 0)?;
        }
        Ok(Self { open, pending: None })
    }

    fn connect(&mut self, auth: &Authorization, custody: &Custody, last: bool) -> io::Result<()> {
        let bound = custody.binding.ok_or_else(held)?;
        if let Some(mut pending) = self.pending.take() {
            if pending.0 != *auth {
                return Err(held());
            }
            if last {
                // The final bound pair was matched with the committed
                // state when the original response index was built.
                installed(&mut pending.1, custody)?;
            } else if pending.1 != *custody {
                // Every intermediate binding must have been installed
                // in the immediate child, before this later snapshot.
                return Err(held());
            }
        } else if bound.predecessor.is_some() {
            return Err(held());
        }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn read(
        &mut self,
        params: &Params,
        before: &PalwStateCarriageVerifiedV1,
        input: &CaseRelayInputsV2,
        (created, paid): (AcceptedOrigin, AcceptedOrigin),
        tx: &Transaction,
        payees: usize,
    ) -> io::Result<Box<Pair>> {
        let rows = PositiveRowsV2::new(&before.state);
        let read = |key| rows.read(key).map_err(|_| held())?.map(|r| r.body).ok_or_else(missing_history);
        let a = &input.assignment;
        let NativeRowBody::Assignment(accepted) = read(NativeRowKey::Assignment(a.id()))? else { return Err(held()) };
        // A later role change may update the journal position. Only
        // the original contract and its participation in C are relevant.
        if accepted.origin != a.origin
            || accepted.bundle != a.bundle
            || accepted.status != a.status
            || accepted.admission_material != a.admission_material
            || accepted.reservation != a.reservation
            || accepted.source_consent != a.source_consent
            || accepted.worker_key != a.worker_key
        {
            return Err(held());
        }
        let NativeRowBody::AssignmentUse(used) = read(NativeRowKey::AssignmentUse(a.id()))? else { return Err(held()) };
        let NativeRowBody::Case(case) = read(NativeRowKey::Case(used.case))? else { return Err(held()) };
        let NativeRowBody::Funding(f) = read(NativeRowKey::Funding(used.case))? else { return Err(held()) };
        if used.case != input.case.case
            || used.result != input.case.result
            || used.origin != input.funding.funding_origin
            || case.result != used.result
            || case.service != input.case.service
            || case.reservation != input.case.reservation
        {
            return Err(held());
        }
        // No mutable status, usage or head from today's Case is copied
        // backwards. Recover the exact historical funding fields instead.
        let predecessor = f.current_outpoint.ok_or_else(held)?;
        let debit = tx.inputs.first().ok_or_else(held)?.previous_outpoint;
        let outputs = tx.outputs.get(..=payees).filter(|_| payees > 0).ok_or_else(held)?;
        let amount = outputs.iter().try_fold(0u64, |n, o| n.checked_add(o.value)).ok_or_else(held)?;
        let mut expected = input.funding.clone();
        expected.current_outpoint = Some(predecessor);
        expected.last_settlement = (created != expected.funding_origin)
            .then_some(AcceptedMaterial { origin: created, digest: Digest(created.carrier_transaction.0) });
        expected.fee = prior_fee(expected.fee, expected.initial_locked, amount)?;
        if expected != f || native_assignment_outpoint_v2(predecessor) != debit {
            return Err(held());
        }

        let funding = point(tx, u32::try_from(payees).map_err(|_| capacity())?);
        let purpose = RelayFundingPurposeV2::CaseC;
        let NativeRowBody::FundingRelayAuthorization(auth) = read(NativeRowKey::FundingRelayAuthorization { funding, purpose })?
        else {
            return Err(held());
        };
        let NativeRowBody::FundingRelayCustody(custody) = read(NativeRowKey::FundingRelayCustody { funding, purpose })? else {
            return Err(held());
        };
        order(created, auth.origin, paid)?;
        let t = &auth.terms;
        if t.funding_outpoint != funding
            || t.expected_amount != outputs[payees].value
            || auth.payer_key != f.payer_key
            || auth.origin.accepted_daa > before.parent_daa
            || !custody.pending_slot_occupied(&auth, paid.accepted_daa).map_err(|_| held())?
        {
            return Err(held());
        }
        check_registered_at(auth.origin.accepted_daa, paid.accepted_daa, t.register_before_daa, t.funding_admission_before_daa)?;
        check_case_relay_continuation_account_v2(t, a, &f, auth.origin).map_err(|_| held())?;
        check_cutoff(
            custody.covered_until_daa(&auth),
            auth.policy.rollback_margin_daa,
            a.source_consent.budget.retention_until,
            self.open.refund_before_daa(),
        )?;
        let old = registration::case::predecessor(params, before, &f, t, amount)?;
        self.open.check_case_predecessor_v2(a, &case, &f, &old.0, &old.1).map_err(|_| held())?;
        self.connect(&old.0, &old.1, false)?;
        self.pending = Some(Box::new((auth, custody)));
        Ok(old)
    }

    // The last bound pair is re-opened by plan_case_relay with the
    // archived fee partition. Never fetch or authenticate it twice.
    pub(super) fn finish(mut self, input: &CaseRelayInputsV2) -> io::Result<()> {
        if self.pending.is_none() != input.spends.is_empty() {
            return Err(held());
        }
        self.connect(&input.bound.0, &input.bound.1, true)
    }
}

// Charge this additional historical RPC read to the same finite work and
// replay limits as the payment. No per-generation list of inputs is kept.
pub(super) fn reserve(
    room: &mut Room,
    schedule: &AssignmentWorkScheduleV2,
    tx: &Transaction,
    entries: &Vec<UtxoEntry>,
    receipts: &[AcceptedMaterial],
) -> io::Result<()> {
    let bytes = (borsh::object_length(entries).map_err(|_| capacity())? as u64)
        .checked_add(transaction_estimated_serialized_size(tx))
        .ok_or_else(capacity)?;
    let points = entries.len().checked_mul(size_of::<TransactionOutpoint>()).ok_or_else(capacity)?;
    let heap = entries
        .native_heap_v1("prior registration inputs")
        .bytes()
        .and_then(|n| n.checked_add(tx.native_heap_v1("prior registration").bytes()?))
        .and_then(|n| n.checked_add(points as u64))
        .and_then(|n| n.checked_add(std::mem::size_of_val(receipts) as u64))
        .and_then(|n| n.checked_add(size_of::<Pair>() as u64))
        .ok_or_else(capacity)?;
    let signatures =
        tx.inputs.iter().try_fold(0u64, |n, input| n.checked_add(u64::from(input.sig_op_count.max(1)))).ok_or_else(capacity)?;
    let work = schedule
        .charge(AssignmentWorkQuantitiesV2 {
            codec_steps: bytes,
            hash_bytes: bytes,
            signatures,
            elements: entries.len() as u64,
            terms: 0,
            io_bytes: bytes,
            controls: 1,
        })
        .map_err(|_| capacity())?;
    room.reserve(0, heap, bytes, work, 0)
}

#[test]
fn historical_rotation_debits_only_earlier_literal_service_charges() {
    let latest = BalanceLeg { initial: 46, paid: 30, remaining: 16, refunded: 0, burned: 0 };
    let initial = prior_fee(latest, 100, 100).unwrap();
    assert_eq!((initial.paid, initial.remaining), (0, 46));
    let second = prior_fee(latest, 100, 88).unwrap();
    assert_eq!((second.paid, second.remaining), (12, 34));
    assert!(prior_fee(latest, 100, 70).is_err());
    assert!(prior_fee(latest, 100, 101).is_err());
    assert!(prior_fee(BalanceLeg { burned: 1, remaining: 15, ..latest }, 100, 88).is_err());
    assert!(prior_fee(BalanceLeg { refunded: 1, remaining: 15, ..latest }, 100, 88).is_err());
}

#[test]
fn historical_rotation_requires_registration_before_the_binding_block() {
    let created = AcceptedOrigin {
        accepting_block: NativeHash64([1; 64]),
        carrier_block: NativeHash64([2; 64]),
        carrier_transaction: NativeHash64([3; 64]),
        accepted_tx_ordinal: 4,
        event_ordinal: 0,
        accepted_daa: 12,
        accepted_blue_score: 14,
    };
    let registered = AcceptedOrigin { carrier_transaction: NativeHash64([4; 64]), accepted_tx_ordinal: 5, ..created };
    let payment = AcceptedOrigin {
        accepting_block: NativeHash64([5; 64]),
        carrier_transaction: NativeHash64([6; 64]),
        accepted_tx_ordinal: 1,
        accepted_blue_score: 15,
        ..created
    };
    order(created, registered, payment).unwrap();
    assert!(order(created, AcceptedOrigin { accepted_tx_ordinal: 3, ..registered }, payment).is_err());
    assert!(order(created, registered, AcceptedOrigin { accepted_tx_ordinal: 6, ..registered }).is_err());
    assert!(order(created, registered, AcceptedOrigin { carrier_transaction: registered.carrier_transaction, ..payment }).is_err());
}

#[test]
fn historical_rotation_preserves_every_pending_custody_field_when_bound() {
    use misaka_palw_positive_contract::assignment::funding_relay_rows::FundingRelayBindingV2;
    let at = AcceptedOrigin {
        accepting_block: NativeHash64([7; 64]),
        carrier_block: NativeHash64([8; 64]),
        carrier_transaction: NativeHash64([9; 64]),
        accepted_tx_ordinal: 2,
        event_ordinal: 0,
        accepted_daa: 15,
        accepted_blue_score: 19,
    };
    let point = |n, index| NativeOutpoint { transaction: NativeHash64([n; 64]), index };
    let material = AcceptedMaterial { origin: at, digest: Digest([3; 64]) };
    let pending = Custody {
        funding_outpoint: point(9, 2),
        purpose: RelayFundingPurposeV2::CaseC,
        terms: Digest([5; 64]),
        relay_signature: [1; SIGNATURE_BYTES],
        material,
        reservation: material,
        retention_until_daa: 60,
        binding: None,
    };
    let bound = Custody {
        binding: Some(FundingRelayBindingV2 {
            origin: at,
            original_funding: point(1, 0),
            predecessor: Some(point(2, 1)),
            original_contract: Digest([2; 64]),
            reservation: material,
        }),
        ..pending.clone()
    };
    installed(&mut pending.clone(), &bound).unwrap();
    assert!(installed(&mut pending.clone(), &pending).is_err());
    assert!(installed(&mut bound.clone(), &bound).is_err());
    let mut changed = bound.clone();
    changed.relay_signature[42] ^= 1;
    assert!(installed(&mut pending.clone(), &changed).is_err());
    let mut changed = bound.clone();
    changed.retention_until_daa += 1;
    assert!(installed(&mut pending.clone(), &changed).is_err());
    let mut changed = bound;
    changed.funding_outpoint.index = 1;
    assert!(installed(&mut pending.clone(), &changed).is_err());
}

// Reuse the already opened child only when it is the next accepting
// header itself. A score match alone cannot identify a selected edge.
pub(super) fn adjacent((hash, daa, blue): (Hash64, u64, u64), parent_daa: u64, next: AcceptedOrigin) -> io::Result<bool> {
    if hash.as_bytes() != next.accepting_block.0 {
        return Ok(false);
    }
    if daa != next.accepted_daa || blue != next.accepted_blue_score || parent_daa > daa {
        return Err(held());
    }
    Ok(true)
}

#[test]
fn intermediate_child_reuse_requires_the_exact_accepting_block_and_both_scores() {
    let next = AcceptedOrigin {
        accepting_block: NativeHash64([22; 64]),
        carrier_block: NativeHash64([21; 64]),
        carrier_transaction: NativeHash64([20; 64]),
        accepted_tx_ordinal: 3,
        event_ordinal: 0,
        accepted_daa: 17,
        accepted_blue_score: 25,
    };
    let block = Hash64::from_bytes(next.accepting_block.0);
    assert!(adjacent((block, 17, 25), 17, next).unwrap());
    assert!(!adjacent((Hash64::from_bytes(next.carrier_block.0), 17, 25), 17, next).unwrap());
    assert!(adjacent((block, 16, 25), 16, next).is_err());
    assert!(adjacent((block, 17, 24), 16, next).is_err());
    assert!(adjacent((block, 17, 25), 18, next).is_err());
}
