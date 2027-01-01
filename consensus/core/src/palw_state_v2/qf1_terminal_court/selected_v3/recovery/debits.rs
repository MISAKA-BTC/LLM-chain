//! Reopen the original debit, not the block's net change. QF1 roles and
//! P2 signers can share a bond with other claims and other purposes.
use super::*;
use crate::{
    palw_bmr1::{Lot, Purpose, Source},
    palw_native_resource_v1::{NativeDemandLeaseV1, btree_node_envelope_bytes_v1, reserve_native_pending_requests_v1},
    palw_offence_v1::PalwOffenceKindV1 as Kind,
    palw_state_v2::bmr1,
};

/// Called on the forward pre-slash state, including after undoing the bond
/// on detach. Only look ahead within the supplied prefix. Edges::check
/// separately requires the complete journal for every first ruling.
pub(in crate::palw_state_v2) fn check_recovery_prefix(state: &State, rows: &[Entry]) -> Result<(), Error> {
    use crate::palw_bmr1::duty_pointer;
    use bmr1::Duty;
    let [
        Entry::Bond { key: bond, old: Some(_), new: Some(_) },
        _,
        _,
        _,
        Entry::ConsumedOffence { key: offence, old: None, new: Some(mark) },
        Entry::KernelRouteRow { table: TABLE, key: receipt_key, old: None, new: Some(raw) },
        ..,
    ] = rows
    else {
        return Ok(());
    };
    if mark.collected == 0
        || !matches!(mark.kind, Kind::ExecutorRefuted | Kind::PanelFalseValidV2)
        || *receipt_key != qf1::recovery_key(*offence)
        || !protected(state, mark.claim_id)
    {
        return Ok(());
    }
    const WRONG: Error = Error::DeltaMismatch("GC2CRT03 recovery exceeds its original duty or shared collateral");
    let r: RecoveryReceipt = borsh::from_slice(raw).map_err(mismatch)?;
    if r.claim != mark.claim_id || r.funding != *bond || r.principal_debit != mark.collected {
        return Err(WRONG);
    }
    let backing = state.bond(bond).ok_or(WRONG)?;
    let lot = state.bmr1_lot_checked_v1(*bond, r.lot)?.ok_or(WRONG)?;
    let source = state.bmr1_source_checked_v1(*bond)?.ok_or(WRONG)?;
    let available = source.collectible(lot, backing.collateral).map_err(|_| WRONG)?.min(r.cap);
    if !lot.held || lot.sequence != r.opening_sequence || available < mark.collected {
        return Err(WRONG);
    }
    let route = state.kernel_route.as_ref().ok_or(WRONG)?;
    let id = (*bond, r.lot);
    let owner = *route.duty_lot_owners.get(&id).ok_or(WRONG)?;
    // A P2 position's resource slot is its own pointer, not the Claim's
    // reservation. The signed position-to-lot link is checked in detail().
    let (role, pointer) = match (mark.kind, lot.purpose) {
        (Kind::ExecutorRefuted, Purpose::Mining) => (Duty::Qf1Miner, r.claim),
        (Kind::PanelFalseValidV2, Purpose::Panel) => (Duty::Qf1Panel, r.claim),
        (Kind::PanelFalseValidV2, Purpose::GateC) => (Duty::Gc2GateC, owner.1),
        _ => return Err(WRONG),
    };
    let k = (TABLE, role.key(pointer, *bond));
    let value = route.aux.get(&k).ok_or(WRONG)?;
    if duty_pointer(&k.1, value).map_err(mismatch)? != (id, owner) {
        return Err(WRONG);
    }

    // These journaled counters form a lower bound on committed_at.
    // The kernel ledger row is net of deposits and signer locks. Read
    // it once at the actual debit, without consulting derived accuser
    // indices rebuilt after replay. Source::collectible is a separate
    // bound. Adding its reserved amount here would double count.
    let committed = [
        state.reserved_exposure(bond),
        state.registration_exposure(bond),
        u128::from(route.checked_ledger_reserved_of(bond).map_err(mismatch)?),
        u128::from(state.tb1_holder_balance(*bond)?),
        u128::from(qf1::balance(state, *bond)?),
        u128::from(panel::balance(state, *bond)?),
    ]
    .into_iter()
    .try_fold(0u128, u128::checked_add)
    .ok_or(WRONG)?;
    let others = committed.saturating_sub(u128::from(lot.remaining));
    if u128::from(backing.collateral).saturating_sub(others) < u128::from(mark.collected) {
        return Err(WRONG);
    }
    Ok(())
}

struct Expected {
    claim: Hash64,
    filing: (Hash64, Hash64, u64),
    item: Option<Collection>,
    lease: Option<NativeDemandLeaseV1>,
}

#[derive(Default)]
pub(in super::super) struct Edges(BTreeMap<Hash64, Expected>);

impl Edges {
    pub(in super::super) fn expect(
        &mut self,
        claim: Hash64,
        filing: (Hash64, Hash64, u64),
        actual: Vec<Collection>,
    ) -> io::Result<()> {
        for item in actual {
            let lease = reserve_native_pending_requests_v1(btree_node_envelope_bytes_v1::<Hash64, Expected>() as u64)
                .map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why))?;
            let std::collections::btree_map::Entry::Vacant(slot) = self.0.entry(item.offence) else { return Err(invalid()) };
            let expected = slot.insert(Expected { claim, filing, item: Some(item), lease });
            if let Some(lease) = &expected.lease {
                lease.materialized_v1();
            }
        }
        Ok(())
    }

    // One pass across all first rulings on this edge. Detach and reattach
    // both supply the forward journal. Later awards never debit a lot again.
    pub(in super::super) fn check(mut self, delta: &PalwStateDeltaV2) -> io::Result<()> {
        if self.0.is_empty() {
            return Ok(());
        }
        for (index, entry) in delta.entries.iter().enumerate() {
            let Entry::ConsumedOffence { key, old, new } = entry else { continue };
            let Some(expected) = self.0.get_mut(key) else { continue };
            let item = expected.item.take().ok_or_else(invalid)?;
            let record = new.as_ref().ok_or_else(invalid)?;
            if old.is_some()
                || record.claim_id != expected.claim
                || record.accepted_daa != delta.point.daa_score
                || record.accused != item.funding.0
                || record.amount != item.cap
                || record.collected != item.debit
            {
                return Err(invalid());
            }
            // Both collectors open the reserve immediately after the
            // consumed offence. Even a same-block award or forfeiture
            // cannot replace this first, unallocated receipt.
            let Some(Entry::KernelRouteRow { table: TABLE, key: k, old: None, new: Some(raw) }) = delta.entries.get(index + 1) else {
                return Err(invalid());
            };
            let opened: RecoveryReceipt = borsh::from_slice(raw)?;
            if *k != qf1::recovery_key(*key)
                || opened.claim != expected.claim
                || opened.decision != delta.point.block
                || opened.case != opened.evidence_case
                || (opened.evidence, opened.evidence_case, opened.filing_daa) != expected.filing
                || (opened.funding, opened.lot, opened.opening_sequence) != (item.funding, item.lot, item.sequence)
                || (opened.cap, opened.principal_debit, opened.initial_burn) != (item.cap, item.debit, item.initial_burn)
                || opened.remaining_reserve() != Some(opened.finder_reserve)
            {
                return Err(invalid());
            }
            // A retired lot can have no principal left. The offence is
            // still consumed, but there is no synthetic zero-valued slash.
            if item.debit != 0 {
                charge(item, record.kind, &delta.entries[index.checked_sub(4).ok_or_else(invalid)?..index])?;
            }
        }
        if self.0.values().any(|e| e.item.is_some()) {
            return Err(invalid());
        }
        Ok(())
    }
}

fn change<T: BorshDeserialize>(entry: &Entry, expected: Vec<u8>) -> io::Result<(T, Option<T>)> {
    let Entry::KernelRouteRow { table: TABLE, key, old: Some(old), new } = entry else { return Err(invalid()) };
    if *key != expected {
        return Err(invalid());
    }
    Ok((borsh::from_slice(old)?, new.as_deref().map(borsh::from_slice).transpose()?))
}

// Both native collectors write these four rows immediately before their
// offence. Only this local cut fixes how much the other reservations held.
fn charge(item: Collection, kind: Kind, rows: &[Entry]) -> io::Result<()> {
    check_journal_debit((item.funding, item.lot, item.sequence), item.owner, item.debit, rows, |lot| {
        Ok(match (kind, lot.purpose) {
            (Kind::ExecutorRefuted, Purpose::Mining) | (Kind::PanelFalseValidV2, Purpose::Panel) => qf1::balance_key(item.funding),
            (Kind::PanelFalseValidV2, Purpose::GateC) if lot.held && lot.remaining == item.cap => {
                bmr1::panel_v2::balance_key(item.funding)
            }
            _ => return Err(invalid()),
        })
    })
}

// Both Court contracts write the same native collateral, source, lot and
// counter. The caller supplies its own role and original-contract checks.
pub(in crate::palw_state_v2) fn check_journal_debit(
    (funding, index, sequence): (crate::palw_state_v2::PalwBondKeyV2, u64, u64),
    owner: Hash64,
    debit: u64,
    rows: &[Entry],
    counter: impl FnOnce(Lot) -> io::Result<Vec<u8>>,
) -> io::Result<()> {
    let [Entry::Bond { key, old: Some(old), new: Some(new) }, source, lot, balance] = rows else { return Err(invalid()) };
    if *key != funding
        || old.operator_id != owner
        || old.collateral.checked_sub(debit) != Some(new.collateral)
        || old.slashed.checked_add(debit) != Some(new.slashed)
        || old.operator_id != new.operator_id
        || old.pubkey != new.pubkey
        || old.status != new.status
        || old.registered_daa != new.registered_daa
        || old.payout_payload != new.payout_payload
        || old.capable_classes != new.capable_classes
    {
        return Err(invalid());
    }
    let (source, after) = change::<Source>(source, bmr1::source_key(*key))?;
    let (lot, spent) = change::<Lot>(lot, bmr1::lot_key(*key, index))?;
    if source.funding != *key
        || source.owner != owner
        || lot.index != index
        || lot.sequence != sequence
        || source.collectible(lot, old.collateral).map_err(|_| invalid())? < debit
        || after != Some(Source { reserved: source.reserved.checked_sub(debit).ok_or_else(invalid)?, ..source })
        || spent
            != Some(Lot {
                remaining: lot.remaining.checked_sub(debit).ok_or_else(invalid)?,
                sequence: lot.sequence.checked_add(1).ok_or_else(invalid)?,
                ..lot
            })
    {
        return Err(invalid());
    }
    let counter = counter(lot)?;
    let (held, remaining) = change::<u64>(balance, counter)?;
    let expected = held.checked_sub(debit).ok_or_else(invalid)?;
    if remaining != (expected != 0).then_some(expected) {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::tests::{debit, observed};
    use super::*;
    use crate::{
        palw_offence_v1::PalwConsumedOffenceV1,
        palw_state_v2::{PalwBondStateV2, PalwBondStatusV2},
    };

    fn row<T: BorshSerialize>(key: Vec<u8>, before: T, after: Option<T>) -> Entry {
        Entry::KernelRouteRow {
            table: TABLE,
            key,
            old: Some(borsh::to_vec(&before).unwrap()),
            new: after.map(|v| borsh::to_vec(&v).unwrap()),
        }
    }

    fn mark(c: Collection, kind: Kind) -> Entry {
        Entry::ConsumedOffence {
            key: c.offence,
            old: None,
            new: Some(PalwConsumedOffenceV1 {
                kind,
                accused: c.funding.0,
                amount: c.cap,
                collected: c.debit,
                accepted_daa: 44,
                execution_root: Hash64::from_u64_word(17),
                claim_id: debit().claim,
            }),
        }
    }

    fn filing() -> (Hash64, Hash64, u64) {
        let r = debit();
        (r.evidence, r.evidence_case, r.filing_daa)
    }

    fn open(c: Collection) -> Entry {
        let r = RecoveryReceipt {
            funding: c.funding,
            lot: c.lot,
            opening_sequence: c.sequence,
            cap: c.cap,
            principal_debit: c.debit,
            finder_reserve: c.debit - c.initial_burn,
            initial_burn: c.initial_burn,
            ..debit()
        };
        Entry::KernelRouteRow { table: TABLE, key: qf1::recovery_key(c.offence), old: None, new: Some(borsh::to_vec(&r).unwrap()) }
    }

    fn journal(entries: Vec<Entry>) -> PalwStateDeltaV2 {
        PalwStateDeltaV2 { point: Point { block: debit().decision, daa_score: 44, blue_score: 1, subsidy: 0 }, entries }
    }

    fn mixed(c: Collection, purpose: Purpose, collateral: u64) -> PalwStateDeltaV2 {
        let key = c.funding;
        let bond = PalwBondStateV2 {
            pubkey: vec![5],
            operator_id: c.owner,
            collateral,
            slashed: 2,
            registered_daa: 1,
            status: PalwBondStatusV2::Active,
            payout_payload: Hash64::from_u64_word(11),
            capable_classes: Default::default(),
        };
        // At this debit 30 remains reserved for another lot. Its releases
        // on either side must not change the amount available here.
        let source = Source { funding: key, owner: c.owner, reserved: c.cap + 30, sequence: 9 };
        let after = Source { reserved: source.reserved - c.debit, ..source };
        let lot = Lot {
            funding: key,
            owner: c.owner,
            index: c.lot,
            model: Hash64::from_u64_word(12),
            purpose,
            remaining: c.cap,
            sequence: c.sequence,
            held: true,
            liability_until: None,
        };
        let (counter, kind) = match purpose {
            Purpose::Mining => (qf1::balance_key(key), Kind::ExecutorRefuted),
            Purpose::Panel => (qf1::balance_key(key), Kind::PanelFalseValidV2),
            Purpose::GateC => (bmr1::panel_v2::balance_key(key), Kind::PanelFalseValidV2),
            _ => unreachable!(),
        };
        let left = c.cap - c.debit;
        journal(vec![
            row(bmr1::source_key(key), Source { reserved: source.reserved + 10, ..source }, Some(source)),
            Entry::Bond {
                key,
                old: Some(bond.clone()),
                new: Some(PalwBondStateV2 { collateral: collateral - c.debit, slashed: 2 + c.debit, ..bond }),
            },
            row(bmr1::source_key(key), source, Some(after)),
            row(bmr1::lot_key(key, c.lot), lot, Some(Lot { remaining: left, sequence: lot.sequence + 1, ..lot })),
            row(counter, c.cap, (left != 0).then_some(left)),
            mark(c, kind),
            open(c),
            row(bmr1::source_key(key), after, Some(Source { reserved: after.reserved - 30, ..after })),
        ])
    }

    fn verify(c: Collection, delta: &PalwStateDeltaV2) -> io::Result<()> {
        let mut edges = Edges::default();
        edges.expect(debit().claim, filing(), vec![c])?;
        edges.check(delta)
    }

    fn before_slash(rows: &[Entry], duty: bmr1::Duty, pointer: Hash64) -> State {
        use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
        let mut state = State::genesis();
        let r = debit();
        let mut route = Route::new(palw_kernel_route_policy_v1(r.claim, r.decision), None, Default::default());
        let selected = Selected {
            claim: r.claim,
            reservation: r.evidence,
            original: Observed { block: r.case, daa: 1, ms: 100 },
            work: r.evidence_case,
            g14: None,
            certificate: None,
            adverse: None,
            missed: None,
            locked: None,
        };
        route.aux.insert((TABLE, key(CLAIM, r.claim)), borsh::to_vec(&selected).unwrap());
        let k = (TABLE, duty.key(pointer, r.funding));
        let v = borsh::to_vec(&(r.funding, r.lot)).unwrap();
        route.update_bmr1_indexes(&k, Some(&v)).unwrap();
        route.aux.insert(k, v);
        for entry in &rows[1..4] {
            let Entry::KernelRouteRow { key, old: Some(raw), .. } = entry else { unreachable!() };
            let k = (TABLE, key.clone());
            route.update_bmr1_indexes(&k, Some(raw)).unwrap();
            route.aux.insert(k, raw.clone());
        }
        let Entry::Bond { old: Some(old), .. } = &rows[0] else { unreachable!() };
        state.bonds.insert(r.funding, old.clone());
        state.kernel_route = Some(route);
        state
    }

    #[test]
    fn recovery_uses_journaled_exposure_at_the_slash_on_redo_and_undo() {
        use crate::palw_state_v2::{apply_delta_entry, bmr1::Duty};
        let c = observed(debit()).unwrap();
        for (purpose, duty, pointer) in [
            (Purpose::Mining, Duty::Qf1Miner, debit().claim),
            (Purpose::Panel, Duty::Qf1Panel, debit().claim),
            (Purpose::GateC, Duty::Gc2GateC, Hash64::from_u64_word(81)),
        ] {
            let delta = mixed(c, purpose, 43);
            let rows = &delta.entries[1..7];
            let mut state = before_slash(rows, duty, pointer);
            state.reserved_exposure.insert(c.funding, 30);
            let other = Entry::RegistrationExposure { key: c.funding, old: None, new: Some(1) };
            apply_delta_entry(&mut state, &other, false).unwrap();
            // The source still permits 13. An independent reservation
            // preceding the debit leaves only 12, even if released later.
            verify(c, &delta).unwrap();
            assert!(check_recovery_prefix(&state, rows).is_err());
            apply_delta_entry(&mut state, &other, true).unwrap();
            check_recovery_prefix(&state, rows).unwrap();
            apply_delta_entry(&mut state, &rows[0], false).unwrap();
            apply_delta_entry(&mut state, &rows[0], true).unwrap();
            check_recovery_prefix(&state, rows).unwrap();
            apply_delta_entry(&mut state, &other, false).unwrap();
            assert!(check_recovery_prefix(&state, rows).is_err());
        }
    }

    #[test]
    fn recovery_reopens_kernel_reservations_at_the_debit_and_never_counts_unreadable_rows_as_free() {
        use crate::{
            palw_kernel_route_v1::palw_kernel_bond_id_v1,
            palw_state_v2::{apply_delta_entry, bmr1::Duty},
        };
        use misaka_palw_kernel::{ledger::BondRowV1, rows::TABLE_BONDS_V1};
        let c = observed(debit()).unwrap();
        let delta = mixed(c, Purpose::Mining, 43);
        let rows = &delta.entries[1..7];
        let mut state = before_slash(rows, Duty::Qf1Miner, debit().claim);
        state.reserved_exposure.insert(c.funding, 30);
        let key = borsh::to_vec(&palw_kernel_bond_id_v1(&c.funding)).unwrap();
        let value = BondRowV1 { collateral: 13, reserved: 1, exit_requested: None };
        let other =
            Entry::KernelRouteRow { table: TABLE_BONDS_V1, key: key.clone(), old: None, new: Some(borsh::to_vec(&value).unwrap()) };
        check_recovery_prefix(&state, rows).unwrap();
        apply_delta_entry(&mut state, &other, false).unwrap();
        assert!(check_recovery_prefix(&state, rows).is_err());
        apply_delta_entry(&mut state, &other, true).unwrap();
        check_recovery_prefix(&state, rows).unwrap();
        state.kernel_route.as_mut().unwrap().rows.insert((TABLE_BONDS_V1, key), vec![0]);
        assert!(check_recovery_prefix(&state, rows).is_err());
    }

    #[test]
    fn recovery_requires_the_claim_pointer_only_for_a_complete_registered_debit() {
        let c = observed(debit()).unwrap();
        let delta = mixed(c, Purpose::Mining, 43);
        let rows = &delta.entries[1..7];
        let mut state = before_slash(rows, bmr1::Duty::Qf1Miner, debit().evidence);
        for end in 0..rows.len() {
            check_recovery_prefix(&state, &rows[..end]).unwrap();
        }
        assert!(check_recovery_prefix(&state, rows).is_err());
        state.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, key(CLAIM, debit().claim)));
        check_recovery_prefix(&state, rows).unwrap();
    }

    #[test]
    fn mixed_bond_uses_the_debit_cut_on_detach_and_reapply_even_if_later_released() {
        let c = observed(debit()).unwrap();
        for purpose in [Purpose::Mining, Purpose::Panel, Purpose::GateC] {
            let original = mixed(c, purpose, 43);
            verify(c, &original).unwrap();
            let stored = borsh::to_vec(&original).unwrap();
            let restored = borsh::from_slice::<PalwStateDeltaV2>(&stored).unwrap();
            verify(c, &restored).unwrap();
            // Even with matching debits on all four rows, 42 - 30 < 13.
            assert!(verify(c, &mixed(c, purpose, 42)).is_err());
            verify(c, &original).unwrap();
        }
    }

    #[test]
    fn mixed_debit_requires_one_matching_slash_source_lot_and_role_counter() {
        let c = observed(debit()).unwrap();
        for index in 1..=5 {
            let mut delta = mixed(c, Purpose::GateC, 43);
            delta.entries.remove(index);
            assert!(verify(c, &delta).is_err());
        }
        let mut delta = mixed(c, Purpose::GateC, 43);
        delta.entries[4] = row(qf1::balance_key(c.funding), c.cap, Some(77));
        assert!(verify(c, &delta).is_err());
        delta.entries[4] = row(bmr1::panel_v2::balance_key(c.funding), c.cap, Some(78));
        assert!(verify(c, &delta).is_err());
        let mut delta = mixed(c, Purpose::Mining, 43);
        if let Entry::Bond { new: Some(b), .. } = &mut delta.entries[1] {
            b.slashed -= 1;
        }
        assert!(verify(c, &delta).is_err());
        let mut delta = mixed(c, Purpose::Mining, 43);
        if let Entry::KernelRouteRow { new: Some(bytes), .. } = &mut delta.entries[2] {
            let mut after = borsh::from_slice::<Source>(bytes).unwrap();
            after.reserved -= 1;
            *bytes = borsh::to_vec(&after).unwrap();
        }
        assert!(verify(c, &delta).is_err());
        let mut delta = mixed(c, Purpose::Mining, 43);
        if let Entry::KernelRouteRow { new: Some(bytes), .. } = &mut delta.entries[3] {
            let mut spent = borsh::from_slice::<Lot>(bytes).unwrap();
            spent.sequence += 1;
            *bytes = borsh::to_vec(&spent).unwrap();
        }
        assert!(verify(c, &delta).is_err());
        let full = observed(RecoveryReceipt { cap: 13, ..debit() }).unwrap();
        verify(full, &mixed(full, Purpose::GateC, 43)).unwrap();
    }

    #[test]
    fn a_later_award_or_burn_cannot_replace_the_original_lot_receipt() {
        let c = observed(debit()).unwrap();
        let r = debit();
        for replaced in [
            RecoveryReceipt { decision: Hash64::from_u64_word(50), ..r },
            RecoveryReceipt { evidence: Hash64::from_u64_word(51), ..r },
            RecoveryReceipt { lot: r.lot + 1, ..r },
            RecoveryReceipt { opening_sequence: r.opening_sequence + 1, ..r },
            RecoveryReceipt { initial_burn: 9, finder_reserve: 4, ..r },
            RecoveryReceipt { terminal_burn: r.finder_reserve, ..r },
            RecoveryReceipt { finder_output: Some(Hash64::from_u64_word(52)), awarded: r.finder_reserve, ..r },
        ] {
            let mut delta = mixed(c, Purpose::Mining, 43);
            let Entry::KernelRouteRow { new, .. } = &mut delta.entries[6] else { unreachable!() };
            *new = Some(borsh::to_vec(&replaced).unwrap());
            assert!(verify(c, &delta).is_err());
        }
        let mut delta = mixed(c, Purpose::Panel, 43);
        delta.entries.remove(6);
        assert!(verify(c, &delta).is_err());
        verify(c, &mixed(c, Purpose::Panel, 43)).unwrap();
    }

    #[test]
    fn exhausted_lot_consumes_one_offence_without_reusing_another_roles_debit() {
        let c = observed(RecoveryReceipt { principal_debit: 0, initial_burn: 0, finder_reserve: 0, ..debit() }).unwrap();
        let entry = mark(c, Kind::ExecutorRefuted);
        assert!(verify(c, &journal(vec![])).is_err());
        assert!(verify(c, &journal(vec![entry.clone()])).is_err());
        verify(c, &journal(vec![entry.clone(), open(c)])).unwrap();
        assert!(verify(c, &journal(vec![entry.clone(), open(c), entry.clone(), open(c)])).is_err());
        let second = Collection { offence: Hash64::from_u64_word(20), lot: 9, ..observed(debit()).unwrap() };
        let mut delta = mixed(second, Purpose::Panel, 43);
        delta.entries.extend([entry, open(c)]);
        let mut edges = Edges::default();
        edges.expect(debit().claim, filing(), vec![c, second]).unwrap();
        edges.check(&delta).unwrap();
    }
}
