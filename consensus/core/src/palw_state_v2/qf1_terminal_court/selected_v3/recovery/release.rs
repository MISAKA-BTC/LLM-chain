//! Reopen the exact P2 sweep after a retained adverse certificate. The
//! permanent signer archive prevents vote and union pruning in this sweep.
//! No comparison to a block's net change: another duty can share the bond.
use super::*;
use crate::{
    palw_bmr1::{Lot, Purpose, Source},
    palw_gc2::panel_v2::PanelEnrollmentTermsV2,
    palw_state_v2::bmr1::{self, Duty},
};

// The exact signed slot must disappear in this sweep, not just any
// pointer for the same bond and amount. Votes and releases are both
// ordered by enrollment key and then by local position. Advance once.
pub(super) fn signed_pointer(rows: &mut &[Entry], slot: Hash64, debit: &RecoveryReceipt) -> io::Result<()> {
    let pointer = Duty::Gc2GateC.key(slot, debit.funding);
    while let Some((entry, next)) = (*rows).split_first() {
        *rows = next;
        if let Entry::KernelRouteRow { table: TABLE, key: k, old: Some(raw), new: None } = entry
            && *k == pointer
        {
            if crate::palw_bmr1::duty_pointer(k, raw)?.0 != (debit.funding, debit.lot) {
                return Err(invalid());
            }
            return Ok(());
        }
    }
    Err(invalid())
}

pub(in super::super) fn check(
    entries: &[Entry],
    row: &Selected,
    scope: Hash64,
    count: u32,
    mut debits: &[Collection],
) -> io::Result<()> {
    let Some((Entry::KernelRouteRow { table: TABLE, key: active, old: Some(_), new: None }, mut rest)) = entries.split_first() else {
        return Err(invalid());
    };
    if *active != key(ACTIVE, row.reservation) {
        return Err(invalid());
    }
    let prefix = panel::key(panel::ENROLLMENT, scope);
    let mut previous = None;
    for _ in 0..count {
        let end = rest
            .iter()
            .position(|e| matches!(e, Entry::KernelRouteRow { table: TABLE, key: k, .. } if k.starts_with(&prefix)))
            .ok_or_else(invalid)?;
        let (group, tail) = rest.split_at(end);
        let Some((Entry::KernelRouteRow { table: TABLE, key: k, old: Some(raw), new: None }, next)) = tail.split_first() else {
            return Err(invalid());
        };
        let terms = panel::PanelEnrollmentOpeningV2::decode(raw)?.packet.terms;
        let id = terms.enrollment_id()?;
        if *k != panel::member_key(panel::ENROLLMENT, scope, id)
            || panel::scope(terms.protocol_profile, terms.registration_id, terms.exec_slot)? != scope
            || previous.is_some_and(|p: Hash64| p.as_byte_slice() >= id.as_byte_slice())
        {
            return Err(invalid());
        }
        let Some((Entry::KernelRouteRow { table: TABLE, key: mk, old: Some(bytes), new: None }, changes)) = group.split_last() else {
            return Err(invalid());
        };
        if *mk != panel::member_key(panel::MEMBER, scope, id) {
            return Err(invalid());
        }
        member(changes, row.claim, scope, &terms, borsh::from_slice(bytes)?, &mut debits)?;
        previous = Some(id);
        rest = next;
    }
    if !rest.is_empty() || !debits.is_empty() {
        return Err(invalid());
    }
    Ok(())
}

fn member(
    mut changes: &[Entry],
    claim: Hash64,
    scope: Hash64,
    terms: &PanelEnrollmentTermsV2,
    m: panel::MemberBookingV2,
    debits: &mut &[Collection],
) -> io::Result<()> {
    if m.version != 2
        || m.panel != terms.enrollment_id()?
        || m.model != terms.model
        || m.bond != terms.bond
        || m.g14_capital != terms.g14_liability
        || m.gate_c_capital != terms.gate_c_capital
        || m.gate_c_positions != terms.gate_c_positions
        || m.g14_lot == 0
        || m.g14_lot.checked_add(1) != Some(m.gate_c_first_lot)
    {
        return Err(invalid());
    }
    let assignment = panel::member_key(panel::G14_CLAIM, scope, m.panel);
    let mut freed = 0u64;
    if let Some((Entry::KernelRouteRow { table: TABLE, key: k, old: Some(raw), new: None }, next)) = changes.split_first()
        && *k == assignment
    {
        // The transfer already reduced the panel balance. QF1 alone
        // controls that lot; removing its reference releases no money.
        if borsh::from_slice::<Hash64>(raw)? != claim {
            return Err(invalid());
        }
        changes = next;
    } else {
        let pointer = Duty::Gc2G14.key(m.panel, m.bond);
        release(&mut changes, m, m.g14_lot, pointer, Purpose::Panel, m.g14_capital, 0)?;
        freed = m.g14_capital;
    }
    for j in 0..m.gate_c_positions {
        let index = m.gate_c_first_lot.checked_add(u64::from(j)).ok_or_else(invalid)?;
        let cap = terms.position_liability(j)?;
        let mut debit = 0;
        // Votes and enrollments use the same panel-key order, then local
        // position. Unsigned capacity incurs no debit. Require every signed
        // recovery, even one for zero, to match a distinct released position.
        if let Some((c, tail)) = (*debits).split_first()
            && (c.funding, c.lot) == (m.bond, index)
        {
            if c.owner != m.operator || c.cap != cap || c.sequence != 0 {
                return Err(invalid());
            }
            debit = c.debit;
            *debits = tail;
        }
        let remaining = cap.checked_sub(debit).ok_or_else(invalid)?;
        let pointer = Duty::Gc2GateC.key(terms.reservation_slot(j)?, m.bond);
        release(&mut changes, m, index, pointer, Purpose::GateC, remaining, u64::from(debit != 0))?;
        freed = freed.checked_add(remaining).ok_or_else(invalid)?;
    }
    // The kernel journal omits unchanged rows.
    if freed == 0 && changes.is_empty() {
        return Ok(());
    }
    let [Entry::KernelRouteRow { table: TABLE, key: k, old: Some(raw), new }] = changes else {
        return Err(invalid());
    };
    let balance = borsh::from_slice::<u64>(raw)?.checked_sub(freed).ok_or_else(invalid)?;
    if freed == 0
        || *k != bmr1::panel_v2::balance_key(m.bond)
        || new.as_deref().map(borsh::from_slice::<u64>).transpose()? != (balance != 0).then_some(balance)
    {
        return Err(invalid());
    }
    Ok(())
}

fn release(
    changes: &mut &[Entry],
    m: panel::MemberBookingV2,
    index: u64,
    pointer: Vec<u8>,
    purpose: Purpose,
    remaining: u64,
    sequence: u64,
) -> io::Result<()> {
    let lot = Lot {
        funding: m.bond,
        owner: m.operator,
        index,
        model: m.model,
        purpose,
        remaining,
        liability_until: None,
        held: true,
        sequence,
    };
    let closed = if remaining == 0 {
        Lot { held: false, sequence: sequence.checked_add(1).ok_or_else(invalid)?, ..lot }
    } else {
        let [Entry::KernelRouteRow { table: TABLE, key: k, old: Some(old), new: Some(new) }, rest @ ..] = *changes else {
            return Err(invalid());
        };
        let source: Source = borsh::from_slice(old)?;
        let (expected, closed) = source.end_native_hold(lot).map_err(|_| invalid())?;
        if *k != bmr1::source_key(m.bond) || borsh::from_slice::<Source>(new)? != expected {
            return Err(invalid());
        }
        *changes = rest;
        closed
    };
    let [
        Entry::KernelRouteRow { table: TABLE, key: k, old: Some(old), new: Some(new) },
        Entry::KernelRouteRow { table: TABLE, key: p, old: Some(raw), new: None },
        rest @ ..,
    ] = *changes
    else {
        return Err(invalid());
    };
    if *k != bmr1::lot_key(m.bond, index)
        || borsh::from_slice::<Lot>(old)? != lot
        || borsh::from_slice::<Lot>(new)? != closed
        || *p != pointer
        || crate::palw_bmr1::duty_pointer(p, raw)?.0 != (m.bond, index)
    {
        return Err(invalid());
    }
    *changes = rest;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::tests::{debit, observed};
    use super::*;

    fn row<T: BorshSerialize>(key: Vec<u8>, old: T, new: Option<T>) -> Entry {
        Entry::KernelRouteRow {
            table: TABLE,
            key,
            old: Some(borsh::to_vec(&old).unwrap()),
            new: new.map(|x| borsh::to_vec(&x).unwrap()),
        }
    }

    fn setup() -> (PanelEnrollmentTermsV2, panel::MemberBookingV2, Collection) {
        let c = Collection { sequence: 0, ..observed(debit()).unwrap() };
        let h = Hash64::from_u64_word;
        let terms = PanelEnrollmentTermsV2 {
            version: 2,
            protocol_profile: h(11),
            registration_id: h(12),
            exec_slot: 1,
            model: h(13),
            bond: c.funding,
            worker_key: [1; 2592],
            role_generation: 1,
            gate_c_capital: c.cap,
            g14_liability: 12,
            not_before_daa: 2,
            until_daa_exclusive: 5,
            retention_until_daa: 10,
            resource_envelope: h(14),
            gate_c_positions: 1,
        };
        let m = panel::MemberBookingV2 {
            version: 2,
            panel: terms.enrollment_id().unwrap(),
            bond: terms.bond,
            operator: c.owner,
            model: terms.model,
            g14_lot: c.lot - 1,
            gate_c_first_lot: c.lot,
            gate_c_positions: 1,
            g14_capital: 12,
            gate_c_capital: c.cap,
        };
        (terms, m, c)
    }

    fn check_member(changes: &[Entry], terms: &PanelEnrollmentTermsV2, m: panel::MemberBookingV2, c: Collection) -> io::Result<()> {
        let entries = [c];
        let mut pending = &entries[..];
        member(changes, debit().claim, m.panel, terms, m, &mut pending)?;
        assert!(pending.is_empty());
        Ok(())
    }

    #[test]
    fn archived_release_returns_only_the_signers_uncollected_principal_to_shared_capacity() {
        let (t, m, c) = setup();
        let slot = t.reservation_slot(0).unwrap();
        let left = c.cap - c.debit;
        let src = Source { funding: c.funding, owner: c.owner, reserved: 300, sequence: c.lot + 2 };
        let lot = Lot {
            funding: c.funding,
            owner: c.owner,
            index: c.lot,
            model: t.model,
            purpose: Purpose::GateC,
            remaining: left,
            liability_until: None,
            held: true,
            sequence: 1,
        };
        let mut changes = vec![
            row(panel::member_key(panel::G14_CLAIM, m.panel, m.panel), debit().claim, None),
            row(bmr1::source_key(m.bond), src, Some(Source { reserved: 300 - left, ..src })),
            row(bmr1::lot_key(m.bond, c.lot), lot, Some(Lot { remaining: 0, held: false, sequence: 2, ..lot })),
            row(Duty::Gc2GateC.key(slot, m.bond), (m.bond, c.lot), None),
            row(bmr1::panel_v2::balance_key(m.bond), 200u64, Some(200 - left)),
        ];
        let mut cursor = &changes[..];
        signed_pointer(&mut cursor, slot, &debit()).unwrap();
        assert!(signed_pointer(&mut cursor, slot, &debit()).is_err());
        assert!(signed_pointer(&mut &changes[..], m.panel, &debit()).is_err());
        check_member(&changes, &t, m, c).unwrap();
        changes[1] = row(bmr1::source_key(m.bond), src, Some(Source { reserved: 300 - c.cap, ..src }));
        assert!(check_member(&changes, &t, m, c).is_err());
        changes[1] = row(bmr1::source_key(m.bond), src, Some(Source { reserved: 300 - left, ..src }));
        changes[4] = row(bmr1::panel_v2::balance_key(m.bond), 200u64, Some(200 - left - m.g14_capital));
        assert!(check_member(&changes, &t, m, c).is_err());
        assert!(check_member(&changes[..4], &t, m, c).is_err());
    }

    #[test]
    fn exhausted_signed_position_unlinks_without_releasing_a_transferred_g14_lot_twice() {
        let (t, m, c) = setup();
        let c = Collection { debit: c.cap, ..c };
        let lot = Lot {
            funding: c.funding,
            owner: c.owner,
            index: c.lot,
            model: t.model,
            purpose: Purpose::GateC,
            remaining: 0,
            liability_until: None,
            held: true,
            sequence: 1,
        };
        let mut changes = vec![
            row(panel::member_key(panel::G14_CLAIM, m.panel, m.panel), debit().claim, None),
            row(bmr1::lot_key(m.bond, c.lot), lot, Some(Lot { held: false, sequence: 2, ..lot })),
            row(Duty::Gc2GateC.key(t.reservation_slot(0).unwrap(), m.bond), (m.bond, c.lot), None),
        ];
        check_member(&changes, &t, m, c).unwrap();
        assert!(check_member(&changes[1..], &t, m, c).is_err());
        changes.push(row(bmr1::panel_v2::balance_key(m.bond), m.g14_capital, None));
        assert!(check_member(&changes, &t, m, c).is_err());
        changes.pop();
        let g14 = Lot { index: m.g14_lot, remaining: m.g14_capital, purpose: Purpose::Panel, sequence: 0, ..lot };
        let src = Source { funding: c.funding, owner: c.owner, reserved: 200, sequence: c.lot };
        changes[0] = row(Duty::Gc2G14.key(m.panel, m.bond), (m.bond, m.g14_lot), None);
        changes.insert(0, row(bmr1::lot_key(m.bond, m.g14_lot), g14, Some(Lot { held: false, sequence: 1, remaining: 0, ..g14 })));
        changes.insert(0, row(bmr1::source_key(m.bond), src, Some(Source { reserved: 200 - m.g14_capital, ..src })));
        changes.push(row(bmr1::panel_v2::balance_key(m.bond), m.g14_capital, None));
        check_member(&changes, &t, m, c).unwrap();
    }
}
