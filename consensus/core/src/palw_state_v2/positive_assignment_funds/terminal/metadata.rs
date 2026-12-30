//! RFC-0010 §11.3. Reprice the selected A and incremental J originals
//! before subtracting any previous payments. These borrowed views have
//! no transaction decoder and do not replace native journal authentication.
use super::super::successor::{Addition, Earlier};
use super::*;
use crate::palw_positive_assignment_funds_v2::{AssignmentPhysicalProfileV2, AssignmentPhysicalUsageV2};
use crate::palw_positive_assignment_resources_v2::{AssignmentWorkQuantitiesV2, AssignmentWorkScheduleV2};
use misaka_palw_positive_contract::rows::AcceptedOrigin;
use std::collections::BTreeSet;
mod receipt;
pub(super) mod selection;

pub(in super::super) struct Confirmation<'a> {
    pub before: AcceptedOrigin,
    pub first: AcceptedOrigin,
    pub parts: &'a [Part<'a>],
    pub max_parts: u32,
    // Mandatory work reconstructed by the native presentation owner.
    // It is checked against the writer receipt, never used as a price.
    pub checks: AssignmentWorkQuantitiesV2,
}

// A separately recorded admission receipt is evidence of the existing
// Open/Join charge. It does not confer a second service or choose a price.
#[derive(Clone, Copy)]
pub(in super::super) struct AdmissionReceipt {
    pub position: u64,
    pub accepted: AcceptedMaterial,
    pub checks: AssignmentWorkQuantitiesV2,
}

pub(in super::super) struct Original<'a> {
    pub join: Option<Earlier>,
    pub measured: Metadata<'a>,
    pub admission: &'a [u8],
    pub admission_receipt: Option<AdmissionReceipt>,
    // One canonical original per item, independent of transport boundaries.
    pub items: &'a [&'a [u8]],
    pub manifest: Digest,
    pub split: &'a [&'a [u8]],
    pub confirmation: Option<Confirmation<'a>>,
}

impl Original<'_> {
    // The Open and each accepted Join have exactly one admission. Their
    // transaction may have other native events; the *journal* has no gap.
    fn admission_position(&self) -> Option<u64> {
        let record = self.admission_receipt?;
        let ordinal = self.measured.admitted_position.checked_add(1)?;
        (record.position == ordinal).then_some(ordinal)
    }

    pub(super) fn check_admission_slot(&self, journal: Journal<'_>, rows: &PositiveRowsV2<'_>, id: AssignmentId) -> Option<()> {
        let ordinal = self.admission_position()?;
        let (open, controls) = journal.admissions();
        let at = usize::try_from(self.measured.admitted_position).ok()?;
        let parent = match at {
            0 => open,
            n => controls.get(n - 1)?.carriage(),
        };
        // Open is separate from controls. The Admission immediately
        // following physical ordinal n is at controls[n].
        let carrier = controls.get(at)?.carriage();
        let key = NativeRowKey::AssignmentJournalFrame { assignment: id, ordinal };
        let NativeRowBody::AssignmentJournalFrame(frame) = rows.read(key).ok()??.body else { return None };
        if frame.header.ordinal != ordinal
            || frame.header.assignment != id
            || frame.header.origin != carrier.origin()
            || frame.payload != self.admission_receipt?.accepted
            || self.measured.admission.origin != parent.origin()
            || !frame.header.is_receipt_of(parent.origin())
            || !parent.matches_signed_carrier_v2(carrier.transaction(), carrier.entries(), carrier.fee(), carrier.selected_parent())
        {
            return None;
        }
        Some(())
    }
}

// An unearned retention fee has no Unit or once marker. Retain the
// native negative finding itself so equal payouts cannot substitute a
// different manifest, event or decision position during recovery.
#[derive(Debug, PartialEq, Eq, borsh::BorshSerialize)]
pub(super) struct RetentionFailure {
    pub manifest: Digest,
    pub finding: AcceptedMaterial,
    pub position: u64,
}

impl Original<'_> {
    // Called after the selected journal and signed prices are reconciled.
    // Never infer a negative finding from a missing second payment.
    pub(super) fn retention_failure(&self, account: &Account<'_>) -> Option<Option<RetentionFailure>> {
        let m = &self.measured;
        let admission = account.service.first()?;
        if m.original != account.original || admission.proof != m.admission || admission.position != m.admitted_position {
            return None;
        }
        match (m.final_check, self.confirmation.is_some(), account.service) {
            (ServiceEnd::Supplied(proof), true, [_, retained]) if retained.proof == proof && retained.position == m.check_position => {
                Some(None)
            }
            (ServiceEnd::NotProvided(finding), false, [_]) => {
                Some(Some(RetentionFailure { manifest: self.manifest, finding, position: m.check_position }))
            }
            _ => None,
        }
    }

    /// Only the literal Open body, its verification count and its owned
    /// writes are exact quote inputs. Retention and replay reserve a
    /// maximum, never bill that maximum for a smaller actual manifest.
    pub(super) fn matches_open(&self, usage: &AssignmentPhysicalUsageV2) -> bool {
        let m = &self.measured;
        self.join.is_none()
            && m.admitted_position == 0
            && m.signatures == usage.signatures
            && m.writes == usage.utxo_writes
            && m.bytes == usage.admission_bytes
            && m.bytes == self.admission.len() as u64
            && m.retained_bytes > 0
            && m.retained_bytes <= usage.retained_bytes
            && m.replay > 0
            && m.replay <= usage.replay_bytes
    }
}

/// The three-party totals are for additions only. A and all J share the
/// same set of already billed originals, even across retired assignments.
#[derive(Clone, Copy)]
pub(in super::super) struct Originals<'a> {
    pub entries: &'a [Original<'a>],
    pub catalogues: &'a [Digest],
    pub limits: Addition,
}

pub(in super::super) fn check_items<'a>(
    seen: &mut BTreeSet<&'a [u8]>,
    items: &[&'a [u8]],
    split: &[&[u8]],
    retained: u64,
) -> Option<()> {
    let mut remaining = retained;
    if items.is_empty() || split.is_empty() || split.iter().any(|part| part.is_empty()) {
        return None;
    }
    for item in items {
        remaining = remaining.checked_sub(u64::try_from(item.len()).ok()?)?;
        if item.is_empty() || !seen.insert(*item) {
            return None;
        }
    }
    (remaining == 0 && items.iter().flat_map(|item| item.iter()).eq(split.iter().flat_map(|part| part.iter()))).then_some(())
}

// The journal counts the original Open at zero. Join positions are
// physical Assignment ordinals, not the order of bond keys or a dense
// sequence that silently drops intervening BindResult and settlement rows.
fn same_admission(origin: AcceptedOrigin, position: u64, bytes: &[u8], actual: AcceptedOrigin, ordinal: u64, body: &[u8]) -> bool {
    origin == actual && position == ordinal && bytes == body
}

impl Originals<'_> {
    /// Match each repriced unit against the independently selected
    /// originals before any paid amount can be deducted. A/J admissions
    /// use Open and Join themselves. Only a complete re-presentation
    /// can consume a native retention receipt, in actual journal order.
    pub(super) fn check_selected(
        &self,
        history: &History<'_>,
        rows: &PositiveRowsV2<'_>,
        accounts: &[Account<'_>],
        worker: (PrincipalId, Digest),
        window: Window,
        mut remaining_work: u64,
    ) -> Option<usize> {
        let (provider, recipient) = worker;
        let assignment = accounts.first()?.assignment;
        let (open, controls) = history.journal.admissions();
        let max_payload = history.open.assignment_policy.max_frame_bytes;
        let NativeRowBody::AssignmentJournalHead(head) = rows.read(NativeRowKey::AssignmentJournalHead(assignment)).ok()??.body else {
            return None;
        };
        let selected = selection::Selection::read(history, head, window)?;
        let schedule = &history.open.native_preimages.source_policy.work;
        // A and all J receipts share the original replay ceiling. A
        // reservation alone never certifies any completed checks.
        // Continue from the same allowance as the unused tenure replay.
        let mut positions = Vec::new();
        let confirmations = self.entries.iter().filter(|e| e.confirmation.is_some()).count();
        let count = confirmations.checked_add(self.entries.len())?;
        if count > controls.len() {
            return None;
        }
        positions.try_reserve_exact(count).ok()?;
        let mut fixed = self.entries.iter();
        for account in accounts {
            if account.purpose == Purpose::CaseC {
                continue;
            }
            let entry = fixed.next()?;
            positions.push((entry.admission_position()?, account.service.first()?, entry));
            if let Some(unit) = account.service.get(1) {
                entry.confirmation.as_ref()?;
                positions.push((unit.position, unit, entry));
            } else if !matches!(entry.measured.final_check, ServiceEnd::NotProvided(_)) || entry.confirmation.is_some() {
                return None;
            }
        }
        if fixed.next().is_some() {
            return None;
        }
        // Orders of joining and confirming need not agree. Never use
        // dense account numbers as Assignment journal ordinals.
        positions.sort_unstable_by_key(|(position, _, _)| *position);
        let mut due = positions.into_iter();
        let mut originals = self.entries.iter();
        let mut check = |ordinal: u64, carrier: &NativeAcceptedCaseCarriageV2| {
            let original = originals.next()?;
            let measured = &original.measured;
            let body = carrier.transaction().payload.strip_prefix(&[1, 0, 176])?;
            if measured.provider != provider
                || measured.recipient != recipient
                || measured.original.transaction != carrier.origin().carrier_transaction
                || original.join.is_some() != (ordinal != 0)
                || !same_admission(
                    measured.admission.origin,
                    measured.admitted_position,
                    original.admission,
                    carrier.origin(),
                    ordinal,
                    body,
                )
            {
                return None;
            }
            Some(())
        };
        let mut payments = 0usize;
        let mut prefix_bytes = 0u64;
        let mut joins = 0usize;
        let mut decision_pending = true;
        let carriers = std::iter::once(open).chain(controls.iter().map(|r| r.carriage()));
        for (index, carrier) in carriers.enumerate() {
            let ordinal = u64::try_from(index).ok()?;
            let key = NativeRowKey::AssignmentJournalFrame { assignment, ordinal };
            let NativeRowBody::AssignmentJournalFrame(frame) = rows.read(key).ok()??.body else { return None };
            if frame.header.origin != carrier.origin() || frame.header.assignment != assignment || frame.header.ordinal != ordinal {
                return None;
            }
            match frame.header.kind {
                AssignmentJournalEventKindV2::Open => check(ordinal, carrier)?,
                AssignmentJournalEventKindV2::JoinProver => {
                    joins = joins.checked_add(1)?;
                    let before = super::super::successor::catalogue::before_join(
                        history.open,
                        self.catalogues.len(),
                        joins,
                        decision_pending,
                        ordinal,
                        u64::from(frame.header.payload_bytes),
                    )?;
                    if prefix_bytes > before {
                        return None;
                    }
                    check(ordinal, carrier)?;
                }
                AssignmentJournalEventKindV2::BindResult => decision_pending = false,
                AssignmentJournalEventKindV2::Settlement => payments = payments.checked_add(1)?,
                AssignmentJournalEventKindV2::MetadataReceipt => {
                    let record = controls.get(index.checked_sub(1)?)?;
                    let (position, service, entry) = due.next()?;
                    if position != ordinal {
                        return None;
                    }
                    if service.purpose == 0 {
                        entry.check_admission_slot(history.journal, rows, assignment)?;
                    }
                    let receipt = receipt::retained(&frame, record, max_payload)?;
                    remaining_work = receipt::check(&frame, &receipt, entry, service, window, schedule, remaining_work)?;
                    if service.purpose == 1 {
                        selected.check(entry, Some((frame.payload, ordinal)))?;
                    }
                }
                _ => {}
            }
            prefix_bytes = prefix_bytes
                .checked_add(misaka_palw_positive_contract::assignment::journal::ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64)?
                .checked_add(u64::from(frame.header.payload_bytes))?;
        }
        if originals.next().is_some() || due.next().is_some() {
            return None;
        }
        // The entire prefix has now been matched, including confirmations
        // interleaved with different accounts' settlements and handovers.
        for entry in self.entries.iter().filter(|e| e.confirmation.is_none()) {
            selected.check(entry, None)?;
        }
        Some(payments)
    }

    pub(super) fn reconcile(
        &self,
        accounts: &[Account<'_>],
        window: Window,
        tariff: &AssignmentFeeScheduleV2,
        physical: &AssignmentPhysicalProfileV2,
    ) -> Option<()> {
        physical.validate().ok()?;
        tariff.validate().ok()?;
        let mut seen = BTreeSet::new();
        let mut entries = self.entries.iter();
        let mut left = self.limits;
        let mut ordinal = 0usize;
        let mut check_anchor = None;
        if accounts.first()?.purpose != Purpose::PosterA {
            return None;
        }
        for account in accounts {
            if account.purpose == Purpose::CaseC {
                continue;
            }
            let entry = entries.next()?;
            let m = &entry.measured;
            if m.original != account.original
                || m.tariff != tariff
                || m.bytes != u64::try_from(entry.admission.len()).ok()?
                || m.bytes > physical.max_admission_bytes
                || m.retained_bytes > physical.max_retained_bytes
                || window.check_at.checked_sub(m.admission.origin.accepted_daa)? > physical.max_retention_daa
                || m.signatures > physical.max_signatures
                || m.writes > physical.max_utxo_writes
                || m.replay > physical.max_replay_bytes
                || entry.manifest.0 == [0; 64]
            {
                return None;
            }
            check_items(&mut seen, entry.items, entry.split, m.retained_bytes)?;
            match (m.final_check, &entry.confirmation) {
                (ServiceEnd::Supplied(proof), Some(c)) => {
                    // A and all accepted J share one Open clock and the
                    // same first selected position crossing its threshold.
                    if c.checks.signatures == 0
                        || check_anchor.replace((c.before, c.first)).is_some_and(|anchor| anchor != (c.before, c.first))
                    {
                        return None;
                    }
                    let last = window.presentation(
                        account.original,
                        entry.manifest,
                        c.before,
                        c.first,
                        entry.split,
                        c.parts,
                        m.retained_bytes,
                        c.max_parts,
                    )?;
                    if last != proof {
                        return None;
                    }
                }
                // Only a complete native failure finding can omit the
                // retention unit. Never infer it from an empty part list.
                (ServiceEnd::NotProvided(proof), None)
                    if proof.origin == account.close.origin || precedes(proof.origin, account.close.origin) => {}
                _ => return None,
            }
            // A complete failure finding removes the retention payment,
            // not the original duty to fund it. Reprice under both caps.
            let funded = Metadata { fee_limit: m.fee_limit.min(account.legs[1].initial), ..*m };
            let (admission, retention) = funded.earned(window)?;
            if !account.service.iter().copied().eq(std::iter::once(admission).chain(retention)) {
                return None;
            }
            match (account.purpose, entry.join) {
                (Purpose::PosterA, None) => {}
                (Purpose::ProverJoin, Some(join)) => {
                    let usage = join.measured;
                    if join.catalogue != entry.manifest
                        || join.lease != account.reservation
                        || join.liability != account.liability
                        || join.lease.origin != m.admission.origin
                        || usage.signatures != m.signatures
                        || usage.bytes != m.bytes
                        || usage.retained_bytes != m.retained_bytes
                        || usage.writes != m.writes
                        || usage.replay != m.replay
                        || usage.reserved > physical.max_retained_bytes
                    {
                        return None;
                    }
                    // Charge the original join against the cumulative caps.
                    // A later failure to retain cannot refill these limits.
                    left = join.consume(
                        self.catalogues,
                        ordinal,
                        *tariff,
                        m.admission.origin.accepted_daa,
                        window.check_at,
                        account.legs[1].initial,
                        account.legs[2].initial,
                        left,
                    )?;
                    ordinal = ordinal.checked_add(1)?;
                }
                _ => return None,
            }
        }
        entries.next().is_none().then_some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admission_binds_same_daa_join_to_its_physical_ordinal_and_literal_body() {
        let (row, ..) = crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture();
        let mut joined = row.origin;
        joined.accepted_tx_ordinal += 2;
        let join = &[2u8, 0, 1, 0, 13, 8];
        let matches = |origin, position, bytes: &[u8]| same_admission(origin, position, bytes, joined, 2, join);
        assert!(matches(joined, 2, join));
        assert!(!matches(joined, 1, join));
        assert!(!matches(row.origin, 2, join));
        assert!(!matches(joined, 2, &[2, 0, 1, 0, 13, 9]));
        assert!(!matches(joined, 2, &join[..5]));
    }

    #[test]
    fn fixed_metadata_close_reprices_each_original_before_deducting_paid_units() {
        use crate::palw_positive_assignment_funds_v2::tentative_tests::fixture;
        use misaka_palw_positive_contract::identity::PUBKEY_BYTES;
        let (row, ..) = fixture(&[2; PUBKEY_BYTES]);
        let window = Window::new(30, 40, 10, 5, 40, 30, 29).unwrap();
        let tariff = AssignmentFeeScheduleV2 {
            version: 2,
            revision: 1,
            admission: 1,
            per_signature: 2,
            per_admission_byte: 3,
            per_retained_byte_daa: 4,
            per_replay_byte: 5,
            per_utxo_write: 6,
            capital_per_retained_byte: 7,
        };
        let physical = AssignmentPhysicalProfileV2 {
            version: 2,
            revision: 1,
            max_admission_bytes: 2,
            max_retained_bytes: 1,
            max_replay_bytes: 3,
            max_heap_bytes: 1000,
            max_utxo_writes: 4,
            max_signatures: 1,
            max_retention_daa: 15,
        };
        let mut close = row.reservation;
        close.origin.accepted_daa = 30;
        close.origin.accepted_blue_score += 2;
        close.origin.accepting_block.0[0] ^= 2;
        let mut anchor = row.reservation.origin;
        anchor.accepted_daa = 25;
        anchor.accepted_blue_score += 1;
        anchor.accepting_block.0[0] ^= 1;
        let mut proof = row.reservation;
        proof.origin = anchor;
        proof.origin.event_ordinal += 1;
        proof.digest.0[0] ^= 1;
        let part = Part {
            source: row.original_outpoint,
            manifest: Digest([8; 64]),
            anchor: anchor.accepting_block,
            index: 0,
            bytes: b"x",
            accepted: proof,
        };
        let parts = [part];
        let measured = Metadata {
            original: row.original_outpoint,
            provider: row.authorization.payer,
            recipient: row.authorization.refund_payload,
            tariff: &tariff,
            signed_tariff: tariff.id(),
            admission: row.reservation,
            admitted_position: 7,
            signatures: 1,
            bytes: 2,
            retained_bytes: 1,
            replay: 3,
            writes: 4,
            final_check: ServiceEnd::Supplied(proof),
            check_position: 8,
            fee_limit: 108,
        };
        let (first, second) = measured.earned(window).unwrap();
        let units = [first, second.unwrap()];
        assert_eq!((units[0].amount, units[1].amount), (48, 60));
        let leg = |initial| BalanceLeg { initial, remaining: initial, paid: 0, burned: 0, refunded: 0 };
        let mut account = Account {
            assignment: row.assignment,
            purpose: Purpose::PosterA,
            original: row.original_outpoint,
            current: row.original_outpoint,
            contract: Digest([1; 64]),
            reservation: row.reservation,
            liability: row.liability,
            owner: row.authorization.payer,
            refund: row.authorization.refund_payload,
            initial: 108,
            legs: [leg(0), leg(108), leg(0), leg(0)],
            service: &units,
            burn: [0; 4],
            outcome: Outcome::Failure,
            close,
        };
        let mut entry = Original {
            join: None,
            measured,
            admission: b"xy",
            admission_receipt: None,
            items: &[b"x"],
            manifest: part.manifest,
            split: &[b"x"],
            confirmation: Some(Confirmation {
                before: row.reservation.origin,
                first: anchor,
                parts: &parts,
                max_parts: 1,
                checks: receipt::checks(1),
            }),
        };
        let check = |account: &Account<'_>, entry: &Original<'_>| {
            Originals { entries: std::slice::from_ref(entry), catalogues: &[], limits: Addition::default() }.reconcile(
                std::slice::from_ref(account),
                window,
                &tariff,
                &physical,
            )
        };
        check(&account, &entry).unwrap();
        assert_eq!(entry.retention_failure(&account), Some(None));
        let usage = AssignmentPhysicalUsageV2 {
            signatures: 1,
            admission_bytes: 2,
            retained_bytes: 10,
            replay_bytes: 20,
            heap_bytes: 1024,
            utxo_writes: 4,
        };
        assert!(!entry.matches_open(&usage));
        entry.measured.admitted_position = 0;
        assert!(entry.matches_open(&usage));
        for wrong in [
            AssignmentPhysicalUsageV2 { signatures: 2, ..usage },
            AssignmentPhysicalUsageV2 { admission_bytes: 3, ..usage },
            AssignmentPhysicalUsageV2 { retained_bytes: 0, ..usage },
            AssignmentPhysicalUsageV2 { replay_bytes: 2, ..usage },
            AssignmentPhysicalUsageV2 { utxo_writes: 5, ..usage },
        ] {
            assert!(!entry.matches_open(&wrong));
        }
        entry.measured.admitted_position = 7;
        account.legs[1] = leg(107);
        assert!(check(&account, &entry).is_none());
        account.legs[1] = leg(108);
        entry.measured.replay = 2;
        assert!(check(&account, &entry).is_none());
        entry.measured.replay = 3;
        entry.confirmation = None;
        assert!(check(&account, &entry).is_none());
        entry.measured.final_check = ServiceEnd::NotProvided(close);
        assert!(check(&account, &entry).is_none());
        assert!(entry.retention_failure(&account).is_none());
        account.service = &units[..1];
        check(&account, &entry).unwrap();
        assert_eq!(
            entry.retention_failure(&account),
            Some(Some(RetentionFailure { manifest: part.manifest, finding: close, position: 8 }))
        );
        account.legs[1] = leg(107);
        assert!(check(&account, &entry).is_none());
        account.legs[1] = leg(108);
        entry.measured.final_check = ServiceEnd::Unavailable;
        assert!(check(&account, &entry).is_none());
        entry.measured.final_check = ServiceEnd::NotProvided(close);

        // An unearned retention unit does not restore the prior join's
        // reserved fee or its signed quantity allowance.
        use super::super::super::successor::Measured;
        let mut admitted = row.reservation;
        admitted.origin.accepted_daa += 1;
        admitted.origin.accepted_blue_score += 1;
        admitted.origin.accepting_block.0[0] ^= 3;
        admitted.origin.carrier_transaction.0[0] ^= 3;
        admitted.digest.0[0] ^= 3;
        let catalogue = Digest([7; 64]);
        let original = NativeOutpoint { transaction: admitted.origin.carrier_transaction, index: 1 };
        let join = Earlier {
            catalogue,
            lease: admitted,
            liability: admitted,
            measured: Measured { signatures: 1, bytes: 2, retained_bytes: 1, replay: 3, writes: 4, reserved: 1, liability: 1 },
        };
        let extra = Original {
            join: Some(join),
            measured: Metadata { original, admission: admitted, admitted_position: 8, check_position: 9, ..entry.measured },
            admission: b"yz",
            admission_receipt: None,
            items: &[b"y"],
            manifest: catalogue,
            split: &[b"y"],
            confirmation: None,
        };
        let (due, unpaid) = extra.measured.earned(window).unwrap();
        assert_eq!((due.amount, unpaid), (48, None));
        let added = Account {
            purpose: Purpose::ProverJoin,
            original,
            current: original,
            reservation: join.lease,
            liability: join.liability,
            service: std::slice::from_ref(&due),
            initial: 112,
            legs: [leg(0), leg(104), leg(8), leg(0)],
            ..account
        };
        let mut accounts = [account, added];
        let entries = [entry, extra];
        let limits = Addition {
            signatures: 1,
            bytes: 2,
            retained_bytes: 1,
            replay: 3,
            writes: 4,
            reserved: 1,
            liability: 1,
            fee: 104,
            capital: 8,
        };
        let both = |limits, catalogues: &[Digest]| {
            Originals { entries: &entries, catalogues, limits }.reconcile(&accounts, window, &tariff, &physical)
        };
        both(limits, &[catalogue]).unwrap();
        assert!(both(limits, &[part.manifest]).is_none());
        for changed in [Addition { retained_bytes: 0, ..limits }, Addition { fee: 103, ..limits }, Addition { capital: 7, ..limits }] {
            assert!(both(changed, &[catalogue]).is_none());
        }
        // A same-position replacement of either original must fail even
        // if it gives identical fees, increments and selected balances.
        let fixed = Originals { entries: &entries, catalogues: &[catalogue], limits };
        accounts[1].reservation.digest.0[0] ^= 1;
        assert!(fixed.reconcile(&accounts, window, &tariff, &physical).is_none());
        accounts[1].reservation = join.lease;
        accounts[1].liability.digest.0[0] ^= 1;
        assert!(fixed.reconcile(&accounts, window, &tariff, &physical).is_none());
        accounts[1].liability = join.liability;
        fixed.reconcile(&accounts, window, &tariff, &physical).unwrap();
    }

    #[test]
    fn fixed_metadata_replay_counts_distinct_originals_across_changes_of_split_and_payer() {
        let mut seen = BTreeSet::new();
        let originals: &[&[u8]] = &[b"north", b"west"];
        check_items(&mut seen, originals, &[b"no", b"rthw", b"est"], 9).unwrap();
        assert!(check_items(&mut seen, &[b"west"], &[b"w", b"est"], 4).is_none());
        assert!(check_items(&mut BTreeSet::new(), originals, &[b"westnorth"], 9).is_none());
        assert!(check_items(&mut BTreeSet::new(), originals, &[b"northwest"], 8).is_none());
        assert!(check_items(&mut BTreeSet::new(), originals, &[b"northwest"], 10).is_none());
        assert!(check_items(&mut BTreeSet::new(), &[b"x", b"x"], &[b"xx"], 2).is_none());
        assert!(check_items(&mut BTreeSet::new(), originals, &[b"", b"northwest"], 9).is_none());
    }
}
