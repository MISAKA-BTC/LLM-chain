//! Reopen the original debit, not the block's net change. QF1 roles and
//! P2 signers can share a bond with other claims and other purposes.
use super::*;
use crate::{
    palw_bmr1::{Lot, Purpose, Source},
    palw_native_resource_v1::{NativeDemandLeaseV1, btree_node_envelope_bytes_v1, reserve_native_pending_requests_v1},
    palw_offence_v1::PalwOffenceKindV1 as Kind,
    palw_state_v2::bmr1,
};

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
    let [Entry::Bond { key, old: Some(old), new: Some(new) }, source, lot, balance] = rows else { return Err(invalid()) };
    if *key != item.funding
        || old.operator_id != item.owner
        || old.collateral.checked_sub(item.debit) != Some(new.collateral)
        || old.slashed.checked_add(item.debit) != Some(new.slashed)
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
    let (lot, spent) = change::<Lot>(lot, bmr1::lot_key(*key, item.lot))?;
    if source.funding != *key
        || source.owner != item.owner
        || lot.index != item.lot
        || lot.sequence != item.sequence
        || source.collectible(lot, old.collateral).map_err(|_| invalid())? < item.debit
        || after != Some(Source { reserved: source.reserved.checked_sub(item.debit).ok_or_else(invalid)?, ..source })
        || spent
            != Some(Lot {
                remaining: lot.remaining.checked_sub(item.debit).ok_or_else(invalid)?,
                sequence: lot.sequence.checked_add(1).ok_or_else(invalid)?,
                ..lot
            })
    {
        return Err(invalid());
    }
    let counter = match (kind, lot.purpose) {
        (Kind::ExecutorRefuted, Purpose::Mining) | (Kind::PanelFalseValidV2, Purpose::Panel) => qf1::balance_key(*key),
        (Kind::PanelFalseValidV2, Purpose::GateC) if lot.held && lot.remaining == item.cap => bmr1::panel_v2::balance_key(*key),
        _ => return Err(invalid()),
    };
    let (held, remaining) = change::<u64>(balance, counter)?;
    let expected = held.checked_sub(item.debit).ok_or_else(invalid)?;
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
