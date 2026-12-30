//! Derive the first closure's issued set from selected native rows. The
//! response identifier used for the once marker and the manifest unit's
//! (purpose, id) need not coincide, e.g. a later retention confirmation.
mod join;
mod poster;
mod spends;
use super::*;
use crate::palw_positive_rows_v2::{PositiveRowErrorV2, assignment::PositiveAssignmentRowsV2, restore::visit_assigned_sources_v2};
use misaka_palw_positive_contract::identity::principal;
pub(super) use spends::Spends;

// The same fixed A or J account may have earned a later retention
// confirmation by closure. It cannot fund an earlier payment.
fn unpaid_fixed(a: &Account<'_>, at: misaka_palw_positive_contract::rows::AcceptedOrigin, paid: u64) -> Option<u64> {
    a.service
        .iter()
        .filter(|u| precedes(u.proof.origin, at) || u.proof.origin == at && at == a.close.origin)
        .try_fold(0u64, |n, u| n.checked_add(u.amount))?
        .checked_sub(paid)
}

fn subject(id: AssignmentId, proof: AcceptedMaterial, party: PrincipalId) -> [u8; 64] {
    PalwSettlementObligationV1::assignment_service_v2(id, proof.digest, party).id_v1()
}

// Internal comparison discriminator after admission and fixed retention.
// Never encoded into a transaction, receipt or persisted row.
pub(super) const FIRST_RESPONSE: u8 = 2;

struct Services<'a> {
    pending: BTreeMap<[u8; 64], (usize, &'a Unit)>,
    issued: Vec<Issued>,
}

impl<'a> Services<'a> {
    fn new(id: AssignmentId, services: impl Iterator<Item = &'a [Unit]>) -> Option<Self> {
        let mut pending = BTreeMap::new();
        let mut issued = Vec::new();
        for (i, units) in services.enumerate() {
            issued.push(Issued::new());
            for u in units {
                if pending.insert(subject(id, u.proof, u.party), (i, u)).is_some() {
                    return None;
                }
            }
        }
        Some(Self { pending, issued })
    }

    #[allow(clippy::too_many_arguments)]
    fn source(
        &mut self,
        id: AssignmentId,
        account: NativeOutpoint,
        position: u64,
        proof: AcceptedMaterial,
        party: PrincipalId,
        recipient: Digest,
        amount: u64,
        paid: bool,
    ) -> Option<()> {
        let (_, unit) = self.pending.get(&subject(id, proof, party))?;
        if unit.account != account || unit.position != position || unit.purpose != FIRST_RESPONSE || unit.id != proof.digest {
            return None;
        }
        self.observe(id, 1, proof, party, recipient, amount, paid)
    }

    fn case_complete(&self) -> Option<()> {
        (!self.pending.values().any(|(index, _)| *index == 1)).then_some(())
    }

    fn observe(
        &mut self,
        id: AssignmentId,
        expected: usize,
        proof: AcceptedMaterial,
        party: PrincipalId,
        recipient: Digest,
        amount: u64,
        paid: bool,
    ) -> Option<()> {
        let (index, unit) = self.pending.remove(&subject(id, proof, party))?;
        if index != expected
            || unit.proof != proof
            || unit.party != party
            || unit.recipient != recipient
            || unit.amount != amount
            || amount == 0
            || (paid && !self.issued.get_mut(index)?.insert((unit.purpose, unit.id.0)))
        {
            return None;
        }
        Some(())
    }
}

// Only the original data-source worker earns fixed metadata charges.
// An accepted Open/Join has an admission charge even when the final
// retention check fails. Other services belong to the separate Case.
pub(super) fn fixed_units(
    units: &[Unit],
    admitted: AcceptedMaterial,
    provider: PrincipalId,
    recipient: Digest,
    window: Window,
) -> Option<()> {
    let start = admitted.origin;
    let admission = units.first()?;
    if start.accepted_daa >= window.check_at
        || units.len() > 2
        || admission.purpose != 0
        || admission.proof != admitted
        || admission.id != admission.proof.digest
        || units.iter().any(|u| u.party != provider || u.recipient != recipient || u.id != admission.id)
    {
        return None;
    }
    if let Some(check) = units.get(1) {
        if check.purpose != 1
            || check.account != admission.account
            || check.proof.digest == admission.proof.digest
            || check.position <= admission.position
            || !precedes(start, check.proof.origin)
            || !(window.check_at..window.refund_at).contains(&check.proof.origin.accepted_daa)
        {
            return None;
        }
    }
    Some(())
}

type Aux = BTreeMap<(u8, Vec<u8>), Vec<u8>>;

// Full spends have separate fixed slots. Neither their order nor a reorg
// may silently substitute an older partial payment or a different journal.
fn retained(prefix: &Aux, selected: &Aux, key: (u8, Vec<u8>)) -> Option<()> {
    (prefix.get(&key)? == selected.get(&key)?).then_some(())
}

// A partial debit replaces the spend cursor, not the identity of its
// original R. Compare the selected bytes with the authenticated closing
// prefix and, when available, the actual pre-Full image. A consumed pair
// may have been collected together. It cannot reappear in a later image.
// J additionally needs the original personal undertaking at close and
// at its own debit, including after retirement (selected_join_capital).
pub(super) fn retained_initial(
    prefix: &Aux,
    selected: &Aux,
    funding: NativeOutpoint,
    purpose: Purpose,
    debit: Option<&Aux>,
) -> Option<()> {
    let auth = (KERNEL_AUX_TABLE, NativeRowKey::FundingRelayAuthorization { funding, purpose }.encode());
    let custody = (KERNEL_AUX_TABLE, NativeRowKey::FundingRelayCustody { funding, purpose }.encode());
    let absent = |aux: &Aux| !aux.contains_key(&auth) && !aux.contains_key(&custody);
    let personal = purpose == Purpose::ProverJoin;
    if !personal && absent(prefix) {
        return (absent(selected) && debit.is_none_or(absent)).then_some(());
    }
    if let Some(before) = debit {
        // The inventory pass has checked the selected pair independently.
        // If it still exists, it must also exist immediately before Full.
        spends::retained_pair(prefix, before, funding, purpose, personal || !absent(selected))
    } else {
        spends::retained_pair(prefix, selected, funding, purpose, false)
    }
}

// Re-read every account on resumption, not just the next debit. Its R
// pair is the exact original verified by at_close, even after that cursor
// drained. The other pending accounts must retain their full preimages too.
// Frozen::next and the selected locks check the completed cursors separately.
pub(super) fn retained_cursor(
    prefix: &Aux,
    selected: &Aux,
    id: AssignmentId,
    funding: NativeOutpoint,
    purpose: Purpose,
    settled: bool,
) -> Option<()> {
    let auth = NativeRowKey::FundingRelayAuthorization { funding, purpose };
    // Frozen closure history also retains the pair after a Full payment.
    spends::retained_pair(prefix, selected, funding, purpose, true)?;
    if settled {
        return Some(());
    }
    let original = |key: NativeRowKey| {
        let key = (KERNEL_AUX_TABLE, key.encode());
        Some(NativeRowValue::decode(&key.1, prefix.get(&key)?).ok()?.body)
    };
    let key = match purpose {
        Purpose::PosterA => NativeRowKey::AssignmentFunding(id),
        Purpose::CaseC => {
            let NativeRowBody::AssignmentUse(u) = original(NativeRowKey::AssignmentUse(id))? else { return None };
            NativeRowKey::Funding(u.case)
        }
        Purpose::ProverJoin => {
            let NativeRowBody::FundingRelayAuthorization(a) = original(auth)? else { return None };
            NativeRowKey::AssignmentProverFunding { assignment: id, prover: a.terms.payer_bond }
        }
    };
    retained(prefix, selected, (KERNEL_AUX_TABLE, key.encode()))
}

fn prefix_rows<'a>(aux: &'a Aux, start: &'a [u8]) -> impl Iterator<Item = (&'a (u8, Vec<u8>), &'a Vec<u8>)> {
    aux.range((KERNEL_AUX_TABLE, start.to_vec())..)
        .take_while(move |((table, key), _)| *table == KERNEL_AUX_TABLE && key.starts_with(start))
}

fn same_partials(prefix: &Aux, selected: &Aux, start: &[u8]) -> bool {
    prefix_rows(prefix, start).eq(prefix_rows(selected, start))
}

// Full C spends can add settlement references to existing responses.
// Compare the complete selected key range before opening each original
// below, so a new receipt cannot hide outside the frozen inventory.
fn retained_sources(prefix: &Aux, selected: &Aux, case: misaka_palw_positive_contract::identity::CaseId) -> Option<()> {
    use misaka_palw_positive_contract::messages::SourceKind;
    let kind = SourceKind::ArtifactInventory;
    let source = Digest([0; 64]);
    let mut union = NativeRowKey::SourceUnion { case, kind, source }.encode();
    union.truncate(union.len().checked_sub(1 + 64)?);
    if !same_partials(prefix, selected, &union) {
        return None;
    }
    let mut start = NativeRowKey::ServiceReceipt { case, kind, source, unit: 0 }.encode();
    start.truncate(start.len().checked_sub(1 + 64 + 8)?);
    let before = prefix_rows(prefix, &start).map(|(key, _)| key);
    let now = prefix_rows(selected, &start).map(|(key, _)| key);
    before.eq(now).then_some(())
}

// A later full C spend can set the settlement reference, never
// substitute a different provider, service, unit or first response.
// Frozen::next independently checks the completed debit and once marker.
fn retains_response(
    original: &misaka_palw_positive_contract::rows::ServiceReceiptRow,
    selected: misaka_palw_positive_contract::rows::ServiceReceiptRow,
    full: Option<misaka_palw_positive_contract::rows::AcceptedOrigin>,
) -> bool {
    let mut expected = *original;
    if expected.settlement.is_none() {
        expected.settlement = full.map(|origin| AcceptedMaterial { origin, digest: Digest(origin.carrier_transaction.0) });
    }
    expected == selected
}

impl Closed<'_> {
    pub(super) fn prior_payments(
        &self,
        rooted: &PositiveAssignmentRowsV2,
        window: Window,
        service_end: Option<&super::super::super::positive_assignment_case::CaseServicesV2>,
        selected: &Aux,
        completed: &[(NativeOutpoint, misaka_palw_positive_contract::rows::AcceptedOrigin)],
        mut spends: Spends<'_>,
    ) -> Option<(Vec<Issued>, batch::Ordinals)> {
        use AssignmentSettlementFundingV2 as F;
        use AssignmentSettlementLegV2 as L;
        let a = &rooted.assignment;
        let id = a.id();
        let route = self.prefix.kernel_route_state_v1()?;
        let poster = self.accounts.first()?;
        let provider = principal(&a.worker_key);
        let recipient = Digest(kaspa_hashes::blake2b_512_address_payload(&a.worker_key).as_bytes());
        fixed_units(poster.service, a.admission_material, provider, recipient, window)?;
        let mut joins = BTreeMap::new();
        for (i, account) in self.accounts.iter().enumerate().filter(|(_, acc)| acc.purpose == Purpose::ProverJoin) {
            let key = (account.original.transaction.0, account.original.index);
            if joins.insert(key, (i, join::Paid::default())).is_some() {
                return None;
            }
        }
        let mut services = Services::new(id, self.accounts.iter().map(|a| a.service))?;
        let mut worker = 0u64;
        let mut partials = poster::Paid::default();
        let mut ordinals = batch::Ordinals::default();
        if rooted.use_row.is_some() != service_end.is_some() || rooted.use_row.is_none() != spends.unused_close.is_some() {
            return None;
        }
        let prefix = settlement_prefix(id);
        // Closed accounts can settle independently. The paid balance
        // changes, but the original roles (including retired ones) and
        // historical frames used to derive their dues must remain fixed.
        let mut roles = NativeRowKey::AssignmentRole {
            assignment: id,
            role: misaka_palw_positive_contract::assignment::AssignmentRoleV2::Poster,
            bond: a.bundle.terms.poster,
        }
        .encode();
        roles.truncate(roles.len().checked_sub(1 + 64 + 4)?);
        let mut frames = NativeRowKey::AssignmentJournalFrame { assignment: id, ordinal: 0 }.encode();
        frames.truncate(frames.len().checked_sub(8)?);
        if !same_partials(&route.aux, selected, &prefix)
            || !same_partials(&route.aux, selected, &roles)
            || !same_partials(&route.aux, selected, &frames)
        {
            return None;
        }
        for key in [NativeRowKey::Assignment(id), NativeRowKey::AssignmentJournalHead(id)] {
            retained(&route.aux, selected, (KERNEL_AUX_TABLE, key.encode()))?;
        }
        let use_key = (KERNEL_AUX_TABLE, NativeRowKey::AssignmentUse(id).encode());
        if selected.get(&use_key) != route.aux.get(&use_key) {
            return None;
        }
        let rows = PositiveRowsV2::new(self.prefix);
        for ((table, key), bytes) in route.aux.range((KERNEL_AUX_TABLE, prefix.clone())..) {
            if *table != KERNEL_AUX_TABLE || !key.starts_with(&prefix) {
                break;
            }
            let NativeRowBody::AssignmentSettlement(s) = NativeRowValue::decode(key, bytes).ok()?.body else { return None };
            validate_assignment_once_reference_v2(&route.aux, &s).ok()?;
            retained(&route.aux, selected, (PALW_SETTLEMENT_ONCE_TABLE_V1, s.once.digest.0.to_vec()))?;
            if s.assignment != id || !precedes(s.origin, poster.close.origin) {
                return None;
            }
            // Physical keys encode little-endian ordinals. An exact numeric
            // predecessor also proves there is no hole in this prefix.
            if let Some(ordinal) = s.ordinal.checked_sub(1) {
                let key = NativeRowKey::AssignmentSettlement { assignment: id, leg: s.leg, party: s.party, ordinal };
                let NativeRowBody::AssignmentSettlement(prev) = rows.read(key).ok()??.body else { return None };
                if !crate::palw_positive_assignment_funds_v2::assignment_payment_follows_v2(&prev, &s) {
                    return None;
                }
            }
            ordinals.issue(s.leg, s.party)?;
            if s.funding == F::Poster {
                partials.add(s)?;
            }
            match s.leg {
                L::ServiceFee => {
                    let (i, start) = match s.funding {
                        F::Poster => (0, a.origin),
                        F::Prover(prover) => {
                            let NativeRowBody::AssignmentProverFunding(f) =
                                rows.read(NativeRowKey::AssignmentProverFunding { assignment: id, prover }).ok()??.body
                            else {
                                return None;
                            };
                            let (index, paid) = joins.get_mut(&(f.original_outpoint.transaction.0, f.original_outpoint.index))?;
                            paid.add(s.ordinal)?;
                            (*index, f.funding_origin)
                        }
                    };
                    if !crate::palw_positive_assignment_funds_v2::service_belongs_to_interval_v2(start, s.receipt.origin, s.origin) {
                        return None;
                    }
                    services.observe(id, i, s.receipt, s.party, s.recipient, s.amount, true)?;
                }
                L::WorkerPayment => {
                    // The approved destination comes from the worker bond at
                    // Result acceptance, not the provider's source-fee script.
                    if s.funding != F::Poster
                        || s.ordinal != 0
                        || s.party != principal(&a.worker_key)
                        || poster.outcome != Outcome::Success(s.recipient)
                        || s.amount != a.bundle.terms.worker_reward
                        || !precedes(rooted.use_row?.origin, s.receipt.origin)
                        || !precedes(s.receipt.origin, s.origin)
                    {
                        return None;
                    }
                    worker = worker.checked_add(s.amount)?;
                }
                L::CapitalReturn | L::Refund | L::Burn => {
                    if s.funding != F::Poster
                        || (s.leg == L::Refund
                            && rooted.use_row.is_none()
                            && !crate::palw_positive_assignment_funds_v2::unused_return_matches_v2(
                                a.status,
                                a.bundle.terms.result_before_daa,
                                spends.unused_close.as_ref()?,
                                &s,
                            ))
                    {
                        return None;
                    }
                }
            }
        }
        partials.check(rooted, poster, &mut spends, &route.aux)?;
        for (_, (index, paid)) in joins {
            paid.check(self.accounts.get(index)?, &rows, &mut spends, provider, window.refund_before)?;
        }
        if spends.remaining != 0 || worker != rooted.funding.worker.paid {
            return None;
        }

        if let Some(u) = rooted.use_row {
            use super::super::super::positive_assignment_case::source::closing_source_due_v2;
            use misaka_palw_positive_contract::messages::MinerDataStatus;
            let case = self.accounts.get(1)?;
            let archive = self.consumed?;
            for key in [NativeRowKey::JournalHead(u.case), NativeRowKey::Case(u.case), NativeRowKey::Result(u.result)] {
                retained(&route.aux, selected, (KERNEL_AUX_TABLE, key.encode()))?;
            }
            let NativeRowBody::Case(c) = rows.read(NativeRowKey::Case(u.case)).ok()??.body else { return None };
            let NativeRowBody::Result(result) = rows.read(NativeRowKey::Result(u.result)).ok()??.body else { return None };
            let subject_p = misaka_palw_positive_contract::native::certification_subject(&result.result);
            use crate::palw_positive_certification_v2::{POSITIVE_CERTIFICATION_TABLE_V2, positive_certification_key_v2};
            retained(&route.aux, selected, (POSITIVE_CERTIFICATION_TABLE_V2, positive_certification_key_v2(subject_p)))?;
            // Only a complete terminal replay can distinguish a proven
            // unfilled request from a missing source response.
            let end = service_end?;
            if case.purpose != Purpose::CaseC
                || (c.miner_data == MinerDataStatus::Pending) != (end.unfilled_units != 0)
                || end.unresolved_admission
                || end.unresolved_record_bytes != 0
                || end.unresolved_relations != 0
                || end.released_capital != case.legs[2].remaining
                || end.paid != case.legs[1].paid
                || end.paid.checked_add(end.unpaid)? != end.earned
                || end.unpaid > case.legs[1].remaining
            {
                return None;
            }
            retained_sources(&route.aux, selected, u.case)?;
            let completed_case = completed.iter().find(|r| r.0 == case.original).map(|r| r.1);
            let mut fees = 0u64;
            let mut units = 0u64;
            visit_assigned_sources_v2(&route.aux, &u, provider, |r, debit| {
                let wrong = PositiveRowErrorV2::InconsistentLinks;
                let position = services.pending.get(&subject(id, r.response, provider)).ok_or(wrong)?.1.position;
                let amount = closing_source_due_v2(archive, position, r).ok_or(wrong)?;
                if !precedes(r.response.origin, poster.close.origin)
                    || r.settlement.is_some_and(|paid| !precedes(paid.origin, poster.close.origin))
                    || debit.is_some_and(|(_, n)| n != amount)
                {
                    return Err(wrong);
                }
                units = units.checked_add(1).ok_or(wrong)?;
                fees = fees.checked_add(amount).ok_or(wrong)?;
                let receipt = NativeRowKey::ServiceReceipt { case: u.case, kind: r.kind, source: r.source, unit: r.unit };
                let key = (KERNEL_AUX_TABLE, receipt.encode());
                let NativeRowBody::ServiceReceipt(now) =
                    NativeRowValue::decode(&key.1, selected.get(&key).ok_or(PositiveRowErrorV2::MissingRequiredRow)?)?.body
                else {
                    return Err(wrong);
                };
                if !retains_response(r, now, completed_case) {
                    return Err(wrong);
                }
                if debit.is_some() {
                    // Case debits have a distinct receipt and no duplicate
                    // AssignmentSettlement row. Count each paid unit once.
                    let key = (PALW_SETTLEMENT_ONCE_TABLE_V1, subject(id, r.response, provider).to_vec());
                    retained(&route.aux, selected, key).ok_or(wrong)?;
                    ordinals.issue(L::ServiceFee, provider).ok_or(wrong)?;
                }
                services.source(id, case.original, position, r.response, provider, recipient, amount, debit.is_some()).ok_or(wrong)
            })
            .ok()?;
            if fees != c.usage.fee || fees != end.earned || units != end.source_units {
                return None;
            }
            // This reader currently authenticates source responses only.
            // Other C fees need their own verified completion records.
            services.case_complete()?;
        }
        // A surviving once marker without the corresponding settlement
        // row is a missing original, not an outstanding new entitlement.
        if services.pending.keys().any(|key| route.aux.contains_key(&(PALW_SETTLEMENT_ONCE_TABLE_V1, key.to_vec()))) {
            return None;
        }
        Some((services.issued, ordinals))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_assignment_funds_v2::tentative_tests::fixture;
    use misaka_palw_positive_contract::identity::PUBKEY_BYTES;

    #[test]
    fn rotated_full_preserves_the_original_pair_and_personal_undertaking_across_collection() {
        let (f, ..) = fixture(&[7; PUBKEY_BYTES]);
        let funding = f.original_outpoint;
        let current = NativeOutpoint { index: funding.index ^ 1, ..funding };
        for purpose in [Purpose::PosterA, Purpose::CaseC, Purpose::ProverJoin] {
            let pair = |funding| {
                [
                    (KERNEL_AUX_TABLE, NativeRowKey::FundingRelayAuthorization { funding, purpose }.encode()),
                    (KERNEL_AUX_TABLE, NativeRowKey::FundingRelayCustody { funding, purpose }.encode()),
                ]
            };
            let [auth, custody] = pair(funding);
            let [r2, hold] = pair(current);
            let collected = Aux::from([(r2, vec![3]), (hold, vec![4])]);
            let mut close = collected.clone();
            close.insert(auth.clone(), vec![1]);
            close.insert(custody.clone(), vec![2]);
            let check = |prefix: &Aux, before: &Aux, now: &Aux| {
                spends::retained_pair(prefix, now, current, purpose, true)?;
                retained_initial(prefix, now, funding, purpose, None)?;
                retained_initial(prefix, now, funding, purpose, Some(before))
            };
            check(&close, &close, &close).unwrap();
            check(&close, &close, &collected).unwrap();
            assert_eq!(check(&close, &collected, &collected).is_some(), purpose != Purpose::ProverJoin);
            assert_eq!(check(&collected, &collected, &collected).is_some(), purpose != Purpose::ProverJoin);
            assert!(check(&collected, &close, &collected).is_none());
            assert!(check(&close, &collected, &close).is_none());
            for key in [auth, custody] {
                let mut changed = close.clone();
                changed.insert(key.clone(), vec![5]);
                assert!(check(&close, &close, &changed).is_none());
                assert!(check(&close, &changed, &collected).is_none());
                changed.remove(&key);
                assert!(check(&close, &close, &changed).is_none());
                assert!(check(&close, &changed, &collected).is_none());
                assert!(check(&changed, &collected, &collected).is_none());
            }
            // Undo returns to the original projection. No new R is issued.
            check(&close, &close, &close).unwrap();
        }
    }

    #[test]
    fn settled_and_pending_cursors_cannot_lose_their_selected_relay_pair() {
        let (f, ..) = fixture(&[7; PUBKEY_BYTES]);
        let funding = f.original_outpoint;
        for purpose in [Purpose::PosterA, Purpose::CaseC, Purpose::ProverJoin] {
            let auth = (KERNEL_AUX_TABLE, NativeRowKey::FundingRelayAuthorization { funding, purpose }.encode());
            let custody = (KERNEL_AUX_TABLE, NativeRowKey::FundingRelayCustody { funding, purpose }.encode());
            let account = (KERNEL_AUX_TABLE, NativeRowKey::AssignmentFunding(f.assignment).encode());
            let mut initial = Aux::from([(auth.clone(), vec![4]), (custody.clone(), vec![7])]);
            initial.insert(account.clone(), vec![2]);
            let check = |now: &Aux, settled| retained_cursor(&initial, now, f.assignment, funding, purpose, settled);
            for key in [auth, custody] {
                let mut now = initial.clone();
                now.remove(&key);
                assert!(check(&now, true).is_none());
                now.insert(key.clone(), vec![8]);
                assert!(check(&now, true).is_none());
                now.insert(key.clone(), initial[&key].clone());
                check(&now, true).unwrap();
                if purpose == Purpose::PosterA {
                    check(&now, false).unwrap();
                    now.insert(account.clone(), vec![9]);
                    assert!(check(&now, false).is_none());
                }
            }
        }
    }

    #[test]
    fn selected_prefix_cannot_swap_partial_rows_or_detach_once_markers_after_closure() {
        let start = [3, 7, 10];
        let first = (KERNEL_AUX_TABLE, vec![3, 7, 10, 1]);
        let extra = (KERNEL_AUX_TABLE, vec![3, 7, 10, 2]);
        let marker = (PALW_SETTLEMENT_ONCE_TABLE_V1, vec![9; 64]);
        let before = Aux::from([(first.clone(), vec![2]), (marker.clone(), vec![5])]);
        let mut selected = before.clone();
        selected.insert((KERNEL_AUX_TABLE, vec![3, 7, 11]), vec![3]);
        assert!(same_partials(&before, &selected, &start));
        retained(&before, &selected, marker.clone()).unwrap();
        selected.insert(extra.clone(), vec![3]);
        assert!(!same_partials(&before, &selected, &start));
        selected.remove(&extra);
        selected.insert(first.clone(), vec![3]);
        assert!(!same_partials(&before, &selected, &start));
        selected.remove(&first);
        assert!(!same_partials(&before, &selected, &start));
        selected.remove(&marker);
        assert!(retained(&before, &selected, marker.clone()).is_none());
        assert!(retained(&selected, &selected, marker).is_none());
    }

    #[test]
    fn resumed_case_cannot_add_a_response_or_change_an_unfilled_request_after_closure() {
        use misaka_palw_positive_contract::{identity::CaseId, messages::SourceKind};
        let case = CaseId(Digest([1; 64]));
        let source = Digest([2; 64]);
        let kind = SourceKind::Input;
        let receipt = |case, unit| (KERNEL_AUX_TABLE, NativeRowKey::ServiceReceipt { case, kind, source, unit }.encode());
        let union = (KERNEL_AUX_TABLE, NativeRowKey::SourceUnion { case, kind, source }.encode());
        let before = Aux::from([(union.clone(), vec![1]), (receipt(case, 1), vec![2])]);
        let mut selected = before.clone();
        selected.insert(receipt(CaseId(Digest([3; 64])), 2), vec![4]);
        // The caller separately checks the exact settlement-only value change.
        selected.insert(receipt(case, 1), vec![3]);
        retained_sources(&before, &selected, case).unwrap();
        selected.insert(receipt(case, 2), vec![2]);
        assert!(retained_sources(&before, &selected, case).is_none());
        selected.remove(&receipt(case, 1));
        assert!(retained_sources(&before, &selected, case).is_none());
        selected = before.clone();
        selected.insert(union.clone(), vec![9]);
        assert!(retained_sources(&before, &selected, case).is_none());
        selected.remove(&union);
        assert!(retained_sources(&before, &selected, case).is_none());
        retained_sources(&before, &before, case).unwrap();
    }

    #[test]
    fn retained_first_response_matches_only_its_own_full_debit_or_prior_payment() {
        use misaka_palw_positive_contract::{
            identity::{CaseId, ResultId},
            messages::SourceKind,
            rows::ServiceReceiptRow,
        };
        let (f, ..) = fixture(&[2; PUBKEY_BYTES]);
        let mut r = ServiceReceiptRow {
            case: CaseId(Digest([1; 64])),
            kind: SourceKind::Input,
            source: Digest([2; 64]),
            unit: 2,
            result: ResultId(Digest([3; 64])),
            duty: f.reservation,
            response: f.liability,
            provider: f.authorization.payer,
            bytes: 25,
            additional_work: 3,
            settlement: None,
        };
        let mut full = f.funding_origin;
        full.accepted_tx_ordinal += 1;
        full.carrier_transaction.0[0] ^= 1;
        let paid =
            ServiceReceiptRow { settlement: Some(AcceptedMaterial { origin: full, digest: Digest(full.carrier_transaction.0) }), ..r };
        assert!(retains_response(&r, r, None));
        assert!(!retains_response(&r, paid, None));
        assert!(retains_response(&r, paid, Some(full)));
        assert!(!retains_response(&r, r, Some(full)));
        assert!(!retains_response(&r, ServiceReceiptRow { unit: 3, ..paid }, Some(full)));
        r.settlement = Some(f.reservation);
        assert!(retains_response(&r, r, Some(full)));
        assert!(!retains_response(&r, paid, Some(full)));
    }

    #[test]
    fn fixed_metadata_remains_with_the_initial_worker_across_every_join() {
        let (row, ..) = fixture(&[2; PUBKEY_BYTES]);
        let start = row.reservation;
        let window = Window::new(30, 40, 10, 5, 40, 30, 29).unwrap();
        let first = Unit {
            account: row.original_outpoint,
            purpose: 0,
            id: row.reservation.digest,
            party: row.authorization.payer,
            recipient: row.authorization.refund_payload,
            amount: 4,
            proof: row.reservation,
            position: 5,
        };
        let mut retained = Unit { purpose: 1, position: 6, ..first };
        retained.proof.digest = Digest([21; 64]);
        retained.proof.origin.accepting_block.0[0] ^= 1;
        retained.proof.origin.accepted_blue_score += 1;
        retained.proof.origin.accepted_daa = window.check_at;
        let valid = |units: &[Unit]| fixed_units(units, start, first.party, first.recipient, window).is_some();
        assert!(valid(&[first]));
        assert!(valid(&[first, retained]));
        let mut alias = first;
        alias.proof.digest.0[0] ^= 1;
        alias.id = alias.proof.digest;
        assert!(!valid(&[alias]));
        let mut wrong = retained;
        wrong.account.index += 1;
        assert!(!valid(&[first, wrong]));
        wrong = retained;
        wrong.proof.digest = first.proof.digest;
        assert!(!valid(&[first, wrong]));
        assert!(!valid(&[]));
        assert!(!valid(&[retained]));
        assert!(!valid(&[first, Unit { party: PrincipalId(Digest([88; 64])), ..retained }]));
        assert!(!valid(&[first, Unit { recipient: Digest([88; 64]), ..retained }]));
        assert!(!valid(&[first, Unit { id: Digest([88; 64]), ..retained }]));
        retained.proof.origin.accepted_daa = window.refund_at;
        assert!(!valid(&[first, retained]));
    }

    #[test]
    fn case_close_matches_exact_order_and_rejects_unearned_or_extra_units() {
        let (row, ..) = fixture(&[2; PUBKEY_BYTES]);
        let id = row.assignment;
        let original = Unit {
            account: row.original_outpoint,
            purpose: FIRST_RESPONSE,
            id: row.reservation.digest,
            party: row.authorization.payer,
            recipient: row.authorization.refund_payload,
            amount: 5,
            proof: row.reservation,
            position: 12,
        };
        let mut other = original;
        other.proof.digest = Digest([77; 64]);
        other.id = other.proof.digest;
        other.position += 1;
        other.proof.origin.accepted_tx_ordinal += 1;
        let consume = |index: &mut Services<'_>, u: Unit, paid| {
            index.source(id, u.account, u.position, u.proof, u.party, u.recipient, u.amount, paid)
        };
        let rows = [original, other];
        let mut index = Services::new(id, [&[][..], rows.as_slice()].into_iter()).unwrap();
        consume(&mut index, original, true).unwrap();
        assert!(index.case_complete().is_none());
        assert!(consume(&mut index, original, false).is_none());
        consume(&mut index, other, false).unwrap();
        index.case_complete().unwrap();
        assert_eq!(index.issued[1], Issued::from([(FIRST_RESPONSE, original.id.0)]));
        for fake in [
            Unit { position: other.position, ..original },
            Unit { purpose: 1, ..original },
            Unit { id: other.id, ..original },
            Unit { amount: 6, ..original },
            Unit { recipient: Digest([78; 64]), ..original },
        ] {
            let mut index = Services::new(id, [&[][..], std::slice::from_ref(&fake)].into_iter()).unwrap();
            assert!(consume(&mut index, original, false).is_none());
        }
    }

    #[test]
    fn prior_service_payment_cannot_be_moved_to_an_equal_value_unit_or_a_join() {
        let (row, ..) = fixture(&[2; PUBKEY_BYTES]);
        let id = row.assignment;
        let first = Unit {
            account: row.original_outpoint,
            purpose: 1,
            id: Digest([7; 64]),
            party: row.authorization.payer,
            recipient: row.authorization.refund_payload,
            amount: 4,
            proof: row.reservation,
            position: 5,
        };
        let next =
            Unit { id: Digest([9; 64]), proof: AcceptedMaterial { digest: Digest([10; 64]), ..first.proof }, position: 6, ..first };
        let a = [first, next];
        let make = || Services::new(id, [a.as_slice(), &[]].into_iter()).unwrap();
        let mut prior = make();
        let record = |s: &mut Services<'_>, i, u: Unit, paid| s.observe(id, i, u.proof, u.party, u.recipient, u.amount, paid);
        record(&mut prior, 0, first, true).unwrap();
        record(&mut prior, 0, next, false).unwrap();
        assert_eq!(prior.issued[0], Issued::from([(first.purpose, first.id.0)]));
        assert!(prior.issued[1].is_empty());
        assert!(record(&mut prior, 0, first, true).is_none());
        assert!(record(&mut make(), 1, first, true).is_none());
        let mut other = first;
        other.proof.origin.accepted_tx_ordinal += 1;
        for wrong in [
            other,
            Unit { amount: 3, ..first },
            Unit { recipient: Digest([42; 64]), ..first },
            Unit { party: PrincipalId(Digest([43; 64])), ..first },
        ] {
            assert!(record(&mut make(), 0, wrong, true).is_none());
        }
        let alias = Unit { id: next.id, ..first };
        assert!(Services::new(id, [a.as_slice(), std::slice::from_ref(&alias)].into_iter()).is_none());
    }
}
