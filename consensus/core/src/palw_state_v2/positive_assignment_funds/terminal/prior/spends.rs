//! Shared physical controls for poster and joined-prover partial payments.
//! A Case source payment belongs to its separate Case journal.
use super::*;
use misaka_palw_positive_contract::assignment::{
    funding_relay_rows::{FundingRelayAuthorizationRowV2, FundingRelayCustodyRowV2},
    journal::{ASSIGNMENT_JOURNAL_HEADER_BYTES_V2, AssignmentJournalRecordViewV2},
};

pub(in super::super) struct Spends<'a> {
    pub(in super::super) prefix: &'a PalwChainStateV2,
    pub(in super::super) controls: &'a [NativeCommittedAssignmentRecordV2],
    pub(in super::super) max_payload: u64,
    pub(in super::super) remaining: usize,
}

pub(super) struct Event<'a> {
    pub prior: PositiveRowsV2<'a>,
    pub post: PositiveRowsV2<'a>,
    pub after_aux: &'a Aux,
    pub a: PositiveAssignmentRowsV2,
    pub carrier: &'a NativeAcceptedCaseCarriageV2,
    pub payload: AcceptedMaterial,
}

impl<'a> Spends<'a> {
    // Every selected Settlement must have an actual debit, including if
    // the supplied account and journal could otherwise both omit it.
    #[inline(never)]
    pub(super) fn reopen(&mut self, group: &[AssignmentSettlementRow]) -> Option<Event<'a>> {
        let first = group.first()?;
        let at = first.origin;
        let assignment = first.assignment;
        let i = self.controls.partition_point(|c| precedes(c.carriage().origin(), at));
        let record = self.controls.get(i)?;
        let ordinal = u64::try_from(i).ok()?.checked_add(1)?;
        let key = NativeRowKey::AssignmentJournalFrame { assignment, ordinal };
        let NativeRowBody::AssignmentJournalFrame(frame) = PositiveRowsV2::new(self.prefix).read(key).ok()??.body else { return None };
        let limit = self.max_payload.checked_add(ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64)?;
        let data = AssignmentJournalRecordViewV2::decode(record.raw(), limit).ok()?;
        if frame.header.kind != AssignmentJournalEventKindV2::Settlement || frame.header.origin != at || data.frame() != frame {
            return None;
        }
        let (boundary, body) = AssignmentControlBoundaryV2::native_body_from_record_data_v2(&data, self.max_payload).ok()?;
        let carrier = record.carriage();
        let before = carrier.prefix_state().ok()?;
        if carrier.origin() != at
            || boundary.selected_parent.0 != carrier.selected_parent().as_bytes()
            || carrier.selected_parent() != before.last_point()?.block
            || boundary.pre_event_root.0 != before.state_root().as_bytes()
            || carrier.transaction().subnetwork_id != crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
            || carrier.transaction().payload.strip_prefix(&[1, 0, 176])? != body
        {
            return None;
        }
        boundary.check_populated_data(carrier.transaction(), carrier.entries(), carrier.fee()).ok()?;
        // A partial payment, just like Full, has exactly one selected
        // locked input. A second A, C, J, bond or escrow cannot fund fees.
        let purpose = match first.funding {
            AssignmentSettlementFundingV2::Poster => Purpose::PosterA,
            AssignmentSettlementFundingV2::Prover(_) => Purpose::ProverJoin,
        };
        if selected_input(before, carrier.transaction(), carrier.entries().len())? != purpose {
            return None;
        }
        let prior = PositiveRowsV2::new(before);
        let a = prior.assignment(assignment).ok()?;
        let expected = frame.append_to(Some(&a.journal), a.journal.retention_until_daa).ok()?;
        // The first subsequent Assignment control still owns the post-spend
        // cursor. A further payment may replace it before closure.
        let after = match self.controls.get(i.checked_add(1)?) {
            Some(next) => next.carriage().prefix_state().ok()?,
            None => self.prefix,
        };
        let post = PositiveRowsV2::new(after);
        let mut advanced = a.assignment.clone();
        if advanced.last_event != a.journal.origin || !precedes(advanced.last_event, at) {
            return None;
        }
        advanced.last_event = at;
        if post.read(NativeRowKey::Assignment(assignment)).ok()??.body != NativeRowBody::Assignment(advanced)
            || post.read(NativeRowKey::AssignmentJournalHead(assignment)).ok()??.body != NativeRowBody::AssignmentJournalHead(expected)
            || post.read(key).ok()??.body != NativeRowBody::AssignmentJournalFrame(frame)
            || prior.read(key).ok()?.is_some()
        {
            return None;
        }
        let after_aux = &after.kernel_route_state_v1()?.aux;
        check_group(&before.kernel_route_state_v1()?.aux, after_aux, &self.prefix.kernel_route_state_v1()?.aux, group)?;
        self.remaining = self.remaining.checked_sub(1)?;
        Some(Event { prior, post, after_aux, a, carrier, payload: frame.payload })
    }
}

// The ordinal belongs to (Assignment, leg, party), not to one payer.
// In particular a J service can follow an A service or another J's.
// Compare the actual preceding debit and its once marker, even when the
// accounts are replayed separately and their coins have since rotated.
fn check_group(before: &Aux, after: &Aux, selected: &Aux, group: &[AssignmentSettlementRow]) -> Option<()> {
    let first = group.first()?;
    let key = |ordinal| {
        (
            KERNEL_AUX_TABLE,
            NativeRowKey::AssignmentSettlement { assignment: first.assignment, leg: first.leg, party: first.party, ordinal }.encode(),
        )
    };
    let once = |row: &AssignmentSettlementRow| (PALW_SETTLEMENT_ONCE_TABLE_V1, row.once.digest.0.to_vec());

    // Only the first row can depend on the old tail. A second refund
    // tranche or service in the same carrier has no independent prefix.
    settlement::check_selected_payment_tail(before, first).ok()?;
    if let Some(ordinal) = first.ordinal.checked_sub(1) {
        let prev = key(ordinal);
        let NativeRowBody::AssignmentSettlement(row) = NativeRowValue::decode(&prev.1, selected.get(&prev)?).ok()?.body else {
            return None;
        };
        for entry in [prev, once(&row)] {
            retained(before, selected, entry.clone())?;
            retained(after, selected, entry)?;
        }
    }
    let mut previous = None;
    for row in group {
        if row.assignment != first.assignment
            || row.funding != first.funding
            || row.origin != first.origin
            || row.debit != first.debit
            || previous.is_some_and(|p| !crate::palw_positive_assignment_funds_v2::assignment_payment_follows_v2(p, row))
        {
            return None;
        }
        // Each input row was decoded from the closure prefix. Match its
        // original bytes on the first post-spend image, never a later tip.
        for entry in [key(row.ordinal), once(row)] {
            if before.contains_key(&entry) {
                return None;
            }
            retained(after, selected, entry)?;
        }
        previous = Some(row);
    }
    settlement::check_payment_tail(after, group.last()?).ok()
}

// A bound registration is immutable until spent. A different reservation
// or binding can share the same material id, so compare both native rows.
pub(super) fn retained_pair(origin: &Aux, later: &Aux, funding: NativeOutpoint, purpose: Purpose, live: bool) -> Option<()> {
    let bound = origin.get(&(KERNEL_AUX_TABLE, NativeRowKey::FundingRelayCustody { funding, purpose }.encode()))?;
    settlement::archive::retained_relay(origin, later, funding, purpose, bound, live).ok()
}

// Compare the prior continuation with the next spend's actual prefix,
// then follow the consumed pair to closure. A spent pair may have been
// collected together, but cannot reappear. J's initial package remains
// required by selected_join_capital even after retirement.
pub(super) fn retained_rotation(
    active: Option<&Aux>,
    before: &Aux,
    after: &Aux,
    closed: &Aux,
    funding: NativeOutpoint,
    purpose: Purpose,
) -> Option<()> {
    if let Some(bound) = active {
        retained_pair(bound, before, funding, purpose, true)?;
    }
    retained_pair(before, closed, funding, purpose, active.is_none() && purpose == Purpose::ProverJoin)?;
    let retained = closed.contains_key(&(KERNEL_AUX_TABLE, NativeRowKey::FundingRelayCustody { funding, purpose }.encode()));
    retained_pair(before, after, funding, purpose, retained)
}

pub(super) fn relay(
    rows: &PositiveRowsV2<'_>,
    funding: NativeOutpoint,
    purpose: Purpose,
) -> Option<(FundingRelayAuthorizationRowV2, FundingRelayCustodyRowV2)> {
    let NativeRowBody::FundingRelayAuthorization(r) =
        rows.read(NativeRowKey::FundingRelayAuthorization { funding, purpose }).ok()??.body
    else {
        return None;
    };
    let NativeRowBody::FundingRelayCustody(c) = rows.read(NativeRowKey::FundingRelayCustody { funding, purpose }).ok()??.body else {
        return None;
    };
    Some((r, c))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_assignment_funds_v2::tentative_tests::fixture;
    use misaka_palw_positive_contract::{identity::PUBKEY_BYTES, rows::NativeHash64};

    fn add(aux: &mut Aux, row: AssignmentSettlementRow) {
        let value = NativeRowValue::new(NativeRowBody::AssignmentSettlement(row)).unwrap();
        let obligation = PalwSettlementObligationV1::assignment_service_v2(row.assignment, row.receipt.digest, row.party);
        let marker = assignment_marker(obligation, row.debit, row.amount, row.origin.accepted_daa);
        aux.insert((KERNEL_AUX_TABLE, value.body.key().encode()), value.encode().unwrap());
        aux.insert((PALW_SETTLEMENT_ONCE_TABLE_V1, row.once.digest.0.to_vec()), borsh::to_vec(&marker).unwrap());
    }

    #[test]
    fn closure_reopens_both_relay_rows_across_partial_debits_and_allows_only_complete_collection() {
        let (f, ..) = fixture(&[19; PUBKEY_BYTES]);
        let point = f.original_outpoint;
        let empty = Aux::new();
        for purpose in [Purpose::PosterA, Purpose::ProverJoin] {
            let auth = (KERNEL_AUX_TABLE, NativeRowKey::FundingRelayAuthorization { funding: point, purpose }.encode());
            let hold = (KERNEL_AUX_TABLE, NativeRowKey::FundingRelayCustody { funding: point, purpose }.encode());
            let pair = Aux::from([(auth.clone(), vec![1]), (hold.clone(), vec![2])]);
            let continued =
                |before: &Aux, after: &Aux, closed: &Aux| retained_rotation(Some(&pair), before, after, closed, point, purpose);
            continued(&pair, &pair, &pair).unwrap();
            continued(&pair, &pair, &empty).unwrap();
            continued(&pair, &empty, &empty).unwrap();
            assert!(continued(&pair, &empty, &pair).is_none());
            assert!(continued(&empty, &empty, &empty).is_none());
            assert_eq!(retained_rotation(None, &pair, &empty, &empty, point, purpose).is_some(), purpose == Purpose::PosterA);
            for key in [auth, hold] {
                let mut changed = pair.clone();
                changed.insert(key.clone(), vec![3]);
                // Swapping only custody leaves the authorization and
                // material id unchanged at the next pre-spend snapshot.
                assert!(continued(&changed, &empty, &empty).is_none());
                assert!(continued(&pair, &changed, &empty).is_none());
                assert!(continued(&pair, &pair, &changed).is_none());
                assert!(retained_pair(&pair, &changed, point, purpose, true).is_none());
                changed.remove(&key);
                assert!(continued(&pair, &changed, &empty).is_none());
                assert!(continued(&pair, &pair, &changed).is_none());
            }
        }
    }

    #[test]
    fn historical_partial_cannot_use_another_selected_payer_to_cover_the_fee() {
        use crate::{
            palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1},
            palw_positive_assignment_funds_v2::tentative_tests::journal_fixture,
        };
        let (a, role, join) = posting::tests::retired_join();
        let (_, poster, mut tx, _) = journal_fixture();
        let j = native_assignment_outpoint_v2(join.original_outpoint);
        let mut state = PalwChainStateV2::genesis();
        let mut route = PalwKernelRouteStateV1::new(
            palw_kernel_route_policy_v1(Hash64::from_u64_word(7), Hash64::from_u64_word(8)),
            None,
            misaka_palw_kernel::rows::LedgerScalarsV1::default(),
        );
        for body in [
            NativeRowBody::Assignment(a),
            NativeRowBody::AssignmentFunding(poster),
            NativeRowBody::AssignmentRole(role),
            NativeRowBody::AssignmentProverFunding(join),
        ] {
            let value = NativeRowValue::new(body).unwrap();
            route.aux.insert((KERNEL_AUX_TABLE, value.body.key().encode()), value.encode().unwrap());
        }
        state.kernel_route = Some(route);
        let a = tx.inputs[0].previous_outpoint;
        assert_eq!(selected_input(&state, &tx, 2), Some(Purpose::PosterA));
        tx.inputs[0].previous_outpoint = j;
        tx.finalize();
        assert_eq!(selected_input(&state, &tx, 2), Some(Purpose::ProverJoin));
        tx.inputs[1].previous_outpoint = a;
        tx.finalize();
        assert!(selected_input(&state, &tx, 2).is_none());
        assert!(state.check_assignment_debit_points_v2(&tx, None).is_err());
        tx.inputs.swap(0, 1);
        tx.finalize();
        assert!(selected_input(&state, &tx, 2).is_none());
        assert!(state.check_assignment_debit_points_v2(&tx, None).is_err());
    }

    #[test]
    fn joined_service_reopens_the_actual_poster_tail_and_both_debits_across_ordinal_rollover() {
        let (f, _, _, auth) = fixture(&[21; PUBKEY_BYTES]);
        let worker = auth.dues[0].party;
        let coin = |n| NativeOutpoint { transaction: NativeHash64([n; 64]), index: 0 };
        let service = |ordinal, tx: u8, unit, funding, debit| {
            let mut origin = f.funding_origin;
            origin.accepted_tx_ordinal = tx.into();
            origin.carrier_transaction = NativeHash64([tx; 64]);
            let receipt = AcceptedMaterial { digest: Digest([unit; 64]), ..f.reservation };
            AssignmentSettlementRow {
                assignment: f.assignment,
                leg: AssignmentSettlementLegV2::ServiceFee,
                funding,
                debit,
                origin,
                ordinal,
                party: worker,
                recipient: auth.dues[0].recipient,
                amount: 5,
                receipt,
                once: AcceptedMaterial { origin, digest: Digest(subject(f.assignment, receipt, worker)) },
            }
        };
        let old = service(255, 9, 3, AssignmentSettlementFundingV2::Poster, f.original_outpoint);
        let joined = |ordinal, unit| service(ordinal, 10, unit, AssignmentSettlementFundingV2::Prover(coin(7)), coin(8));
        let first = joined(256, 4);
        let last = joined(257, 5);
        let group = [first, last];
        let mut before = Aux::new();
        add(&mut before, old);
        let mut after = before.clone();
        add(&mut after, first);
        add(&mut after, last);
        let mut selected = after.clone();
        // A later payment is present only at closure, never at this boundary.
        let later = service(258, 11, 6, AssignmentSettlementFundingV2::Poster, coin(9));
        add(&mut selected, later);
        check_group(&before, &after, &selected, &group).unwrap();
        assert!(check_group(&before, &selected, &selected, &group).is_none());
        assert!(check_group(&before, &after, &selected, &[first]).is_none());
        assert!(check_group(&before, &after, &selected, &[last, first]).is_none());
        assert!(check_group(&Aux::new(), &after, &selected, &group).is_none());
        let mut wrong = before.clone();
        add(&mut wrong, AssignmentSettlementRow { recipient: f.authorization.refund_payload, ..old });
        assert!(check_group(&wrong, &after, &selected, &group).is_none());
        let prior_marker = (PALW_SETTLEMENT_ONCE_TABLE_V1, old.once.digest.0.to_vec());
        before.remove(&prior_marker);
        assert!(check_group(&before, &after, &selected, &group).is_none());
        add(&mut before, old);
        after.remove(&prior_marker);
        assert!(check_group(&before, &after, &selected, &group).is_none());
    }
}
