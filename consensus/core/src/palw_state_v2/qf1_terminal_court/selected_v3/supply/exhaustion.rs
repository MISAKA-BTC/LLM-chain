//! A paid capacity notice has two debits, no stored part and no newly
//! assigned turn. A later opening can remove the notice but cannot
//! reverse either debit. Only detaching its accepting block can do so.
use super::super::super::{CLOCKS, OPENING_EXHAUSTED};
use super::*;
use crate::palw_tb1::{panel_material::PublicOpening, winner_clock::Deadlines};

pub(super) struct Notice {
    case: PanelMaterialCase,
    position: PublicOpening,
    daa: u64,
    main: MaterialPayment,
    reference: MaterialPayment,
}

impl Notice {
    fn read(route: &Route, claim: Hash64, raw: &[u8]) -> io::Result<Self> {
        let (case, actor, daa): (PanelMaterialCase, Hash64, u64) = borsh::from_slice(raw)?;
        let end: Deadlines = get(route, public_key(CLOCKS, claim))?.ok_or_else(invalid)?;
        let position = case.public_position(claim, actor).ok_or_else(invalid)?;
        if !case.pending || daa < end.accepted || daa > end.hard_until || Some(case.deadline) != end.hard_until.checked_add(1) {
            return Err(invalid());
        }
        let main: MaterialPayment = get(route, public_key(MATERIAL_PAYMENT, case.request))?.ok_or_else(invalid)?;
        let reference: MaterialPayment = get(route, public_key(REFERENCE_PAYMENT, case.request))?.ok_or_else(invalid)?;
        if main.input == reference.input || main.transaction == reference.transaction {
            return Err(invalid());
        }
        debit(main)?;
        debit(reference)?;
        Ok(Self { case, position, daa, main, reference })
    }

    pub(super) fn fees(&self) -> io::Result<Charges> {
        Ok((debit(self.main)?, Some(debit(self.reference)?)))
    }
}

pub(super) fn current(route: &Route, claim: Hash64) -> io::Result<Option<Notice>> {
    route.aux.get(&(TABLE, public_key(OPENING_EXHAUSTED, claim))).map(|v| Notice::read(route, claim, v)).transpose()
}

// Lookup only the native notice prefix. It need not have a single
// OPENING_COUNT, OPENING_PART or supplier row.
pub(super) fn visit(route: &Route, mut inspect: impl FnMut(Hash64, Hash64, MaterialPayment) -> io::Result<()>) -> io::Result<()> {
    let first = (TABLE, OPENING_EXHAUSTED.to_vec());
    for ((_, k), raw) in route.aux.range(first..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(OPENING_EXHAUSTED)) {
        let claim = Hash64::from_bytes(k[8..].try_into().map_err(|_| invalid())?);
        if !route.aux.contains_key(&(TABLE, key(CLAIM, claim))) {
            continue;
        }
        let notice = Notice::read(route, claim, raw)?;
        for leg in [notice.main, notice.reference] {
            inspect(claim, notice.case.request, leg)?;
        }
    }
    Ok(())
}

// The selected writer emits both fee rows before the notice. A historical
// lookup after resolution must not require the notice in the current tip.
pub(super) fn written(
    route: &Route,
    entries: &[Entry],
    block: Hash64,
    daa: u64,
    current: bool,
) -> io::Result<Option<(Hash64, Charges)>> {
    let mut result = None;
    for (i, entry) in entries.iter().enumerate() {
        let Entry::KernelRouteRow { table: TABLE, key: k, old, new: Some(raw) } = entry else { continue };
        if k.len() != 72 || !k.starts_with(OPENING_EXHAUSTED) {
            continue;
        }
        let claim = Hash64::from_bytes(k[8..].try_into().map_err(|_| invalid())?);
        if !route.aux.contains_key(&(TABLE, key(CLAIM, claim))) {
            continue;
        }
        if old.is_some() || result.is_some() || current && route.aux.get(&(TABLE, k.clone())) != Some(raw) {
            return Err(invalid());
        }
        let notice = Notice::read(route, claim, raw)?;
        if (notice.case.request, notice.daa) != (block, daa) {
            return Err(invalid());
        }
        let fees = notice.fees()?;
        payments::check_capacity_fees(entries, i, block, claim, fees)?;
        result = Some((claim, fees));
    }
    Ok(result)
}

fn removed(claim: Hash64, delivery: &PalwStateDeltaV2) -> io::Result<Option<(usize, &[u8])>> {
    let key = public_key(OPENING_EXHAUSTED, claim);
    let mut found = None;
    for (i, entry) in delivery.entries.iter().enumerate() {
        let Entry::KernelRouteRow { table: TABLE, key: k, old, new } = entry else { continue };
        if k == &key {
            let raw = old.as_deref().ok_or_else(invalid)?;
            if new.is_some() || found.replace((i, raw)).is_some() {
                return Err(invalid());
            }
        }
    }
    Ok(found)
}

impl State {
    /// Each successful delivery can clear at most one paid notice. The
    /// signed carrier's coordinate was installed immediately before the
    /// deletion. A later notice for this Claim is a different receipt.
    #[cfg(test)]
    fn gc2_resolved_capacity_v3(
        &self,
        claim: Hash64,
        delivery: &PalwStateDeltaV2,
    ) -> io::Result<Option<(PanelMaterialCase, PublicOpening, MaterialPayment, MaterialPayment, u64)>> {
        self.gc2_resolved_capacity_record_v3(claim, delivery, |_, _| Ok(()))
    }

    /// Compare the selected leaf with the actual signed delivery even
    /// after the bulk record and siblings have been released.
    pub fn gc2_resolved_capacity_record_v3(
        &self,
        claim: Hash64,
        delivery: &PalwStateDeltaV2,
        check: impl FnOnce(PublicOpening, &[u8]) -> io::Result<()>,
    ) -> io::Result<Option<(PanelMaterialCase, PublicOpening, MaterialPayment, MaterialPayment, u64)>> {
        use crate::palw_state_v2::qf1_terminal_court::shared_openings;
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        let Some((i, raw)) = removed(claim, delivery)? else { return Ok(None) };
        let notice = Notice::read(route, claim, raw)?;
        let Some(Entry::KernelRouteRow { table: TABLE, key: k, old: None, new: Some(record) }) =
            i.checked_sub(1).and_then(|j| delivery.entries.get(j))
        else {
            return Err(invalid());
        };
        let (len, bytes) = record.split_first_chunk::<2>().ok_or_else(invalid)?;
        if shared_openings::record_position(k) != Some(notice.position)
            || &k[8..72] != claim.as_byte_slice()
            || usize::from(u16::from_be_bytes(*len)) != bytes.len()
            || notice.case.request == delivery.point.block
            || !(notice.daa..notice.case.deadline).contains(&delivery.point.daa_score)
            || !route.aux.contains_key(&(TABLE, key(CLAIM, claim)))
        {
            return Err(invalid());
        }
        check(notice.position, record)?;
        Ok(Some((notice.case, notice.position, notice.main, notice.reference, notice.daa)))
    }

    /// Match the exact deleted receipt, not just a pair of similar fees.
    pub fn check_gc2_capacity_origin_v3(
        &self,
        claim: Hash64,
        delivery: &PalwStateDeltaV2,
        delta: &PalwStateDeltaV2,
    ) -> io::Result<()> {
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        let (_, raw) = removed(claim, delivery)?.ok_or_else(invalid)?;
        let n = Notice::read(route, claim, raw)?;
        let k = public_key(OPENING_EXHAUSTED, claim);
        if delta.point.blue_score >= delivery.point.blue_score
            || (delta.point.block, delta.point.daa_score) != (n.case.request, n.daa)
            || written(route, &delta.entries, n.case.request, n.daa, false)? != Some((claim, n.fees()?))
            || !delta.entries.iter().any(|entry| {
                matches!(entry,
                Entry::KernelRouteRow {table: TABLE, key, old: None, new: Some(v)} if key == &k && v.as_slice() == raw)
            })
        {
            return Err(invalid());
        }
        Ok(())
    }

    /// Match the pending receipt at the floor without its incoming
    /// journal. Only a notice lodged on the floor spends on its child.
    pub fn check_gc2_capacity_snapshot_v3(&self, claim: Hash64, delivery: &PalwStateDeltaV2, snapshot: &Self) -> io::Result<()> {
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        let (_, raw) = removed(claim, delivery)?.ok_or_else(invalid)?;
        let pin = snapshot.kernel_route.as_ref().ok_or_else(invalid)?;
        if snapshot.qf1_deadlines(claim) != self.qf1_deadlines(claim)
            || snapshot.qf1_winner_trace_descriptor(claim) != self.qf1_winner_trace_descriptor(claim)
            || pin.aux.get(&(TABLE, public_key(OPENING_EXHAUSTED, claim))).map(Vec::as_slice) != Some(raw)
            || current(pin, claim)?.ok_or_else(invalid)?.fees()? != Notice::read(route, claim, raw)?.fees()?
        {
            return Err(invalid());
        }
        Ok(())
    }

    /// Visit only actual signed fee pairs. A capacity notice carries the
    /// lodging DAA and never entitles its payer to a delivery payment.
    pub fn visit_gc2_non_supplier_fees_v3(
        &self,
        claim: Hash64,
        mut inspect: impl FnMut(&PanelMaterialCase, PublicOpening, MaterialPayment, Option<MaterialPayment>, Option<u64>) -> io::Result<()>,
    ) -> io::Result<()> {
        self.visit_gc2_direct_deposits_v3(claim, |case, position, main, extra| inspect(case, position, main, extra, None))?;
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        if let Some(n) = current(route, claim)? {
            inspect(&n.case, n.position, n.main, Some(n.reference), Some(n.daa))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
    use crate::palw_qf1::TreeKind;
    use court::accepted::{Carrier, Record};

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn input(n: u64) -> TransactionOutpoint {
        TransactionOutpoint::new(h(n), 0)
    }
    fn fee(n: u64) -> MaterialPayment {
        MaterialPayment { transaction: h(10 + n), input: input(n), payer: h(60), fee: 25 }
    }
    fn fixture() -> (State, PalwStateDeltaV2) {
        let claim = h(4);
        let block = h(7);
        let mut r = Route::new(palw_kernel_route_policy_v1(h(8), h(9)), None, Default::default());
        let clock = Deadlines {
            accepted: 4,
            notice_until: 55,
            hard_until: 70,
            material_until: 80,
            liability_until: 90,
            evidence_bytes: 4096,
            source_body_bytes: 45,
            max_position_tiles: 2,
        };
        let case =
            PanelMaterialCase { request: block, deadline: 71, attempt: [11; 32], root: h(42), count: 2, index: 0, pending: true };
        let actor = PublicOpening { tree: TreeKind::Trace, index: 0, tile: None }.key(claim);
        r.aux.insert((TABLE, key(CLAIM, claim)), Vec::new());
        r.aux.insert((TABLE, public_key(CLOCKS, claim)), borsh::to_vec(&clock).unwrap());
        let mut entries = Vec::new();
        for (k, v) in [
            (public_key(MATERIAL_PAYMENT, block), borsh::to_vec(&fee(30)).unwrap()),
            (public_key(REFERENCE_PAYMENT, block), borsh::to_vec(&fee(31)).unwrap()),
            (public_key(OPENING_EXHAUSTED, claim), borsh::to_vec(&(case, actor, 20u64)).unwrap()),
        ] {
            r.update_court_fee_origins(&(TABLE, k.clone()), Some(&v)).unwrap();
            r.aux.insert((TABLE, k.clone()), v.clone());
            entries.push(Entry::KernelRouteRow { table: TABLE, key: k, old: None, new: Some(v) });
        }
        let mut state = State::genesis();
        state.kernel_route = Some(r);
        (state, PalwStateDeltaV2 { point: Point { block, daa_score: 20, blue_score: 40, subsidy: 0 }, entries })
    }

    #[test]
    fn resolved_capacity_reopens_the_removed_coordinate_and_both_original_fees_on_a_tied_daa() {
        use crate::palw_state_v2::qf1_terminal_court::shared_openings::RECORD;
        let (pin, original) = fixture();
        let (mut state, _) = fixture();
        let claim = h(4);
        let k = public_key(OPENING_EXHAUSTED, claim);
        let raw = state.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, k.clone())).unwrap();
        let leaf = [RECORD.as_slice(), claim.as_byte_slice(), &[TreeKind::Trace as u8], &[0; 12]].concat();
        let mut delivery = PalwStateDeltaV2 {
            point: Point { block: h(8), daa_score: 20, blue_score: 41, subsidy: 0 },
            entries: vec![
                Entry::KernelRouteRow { table: TABLE, key: leaf, old: None, new: Some(vec![0, 1, 5]) },
                Entry::KernelRouteRow { table: TABLE, key: k, old: Some(raw), new: None },
            ],
        };
        let (case, pos, main, extra, daa) = state.gc2_resolved_capacity_v3(claim, &delivery).unwrap().unwrap();
        assert_eq!((case.request_block(), pos.index, main.input, extra.input, daa), (h(7), 0, input(30), input(31), 20));
        state.check_gc2_capacity_origin_v3(claim, &delivery, &original).unwrap();
        state.check_gc2_capacity_snapshot_v3(claim, &delivery, &pin).unwrap();
        let (mut shifted, _) = fixture();
        let mut clock = shifted.qf1_deadlines(claim).unwrap();
        clock.notice_until -= 1;
        shifted.kernel_route.as_mut().unwrap().aux.insert((TABLE, public_key(CLOCKS, claim)), borsh::to_vec(&clock).unwrap());
        assert!(state.check_gc2_capacity_snapshot_v3(claim, &delivery, &shifted).is_err());
        let compare = |at: PublicOpening, record: &[u8]| if at == pos && record == [0, 1, 5] { Ok(()) } else { Err(invalid()) };
        state.gc2_resolved_capacity_record_v3(claim, &delivery, compare).unwrap().unwrap();
        let mut changed = delivery.clone();
        let Entry::KernelRouteRow { new: Some(bytes), .. } = &mut changed.entries[0] else { unreachable!() };
        bytes[2] ^= 1;
        assert!(state.gc2_resolved_capacity_record_v3(claim, &changed, compare).is_err());
        let missing = state.gc2_resolved_capacity_record_v3(claim, &delivery, |_, _| Err(io::ErrorKind::WouldBlock.into()));
        assert_eq!(missing.err().unwrap().kind(), io::ErrorKind::WouldBlock);
        assert!(state.check_gc2_capacity_snapshot_v3(claim, &delivery, &state).is_err());
        assert!(state.gc2_resolved_capacity_v3(h(5), &delivery).unwrap().is_none());
        for i in 0..3 {
            let mut missing = original.clone();
            missing.entries.remove(i);
            assert!(state.check_gc2_capacity_origin_v3(claim, &delivery, &missing).is_err());
        }
        delivery.point.blue_score = 40;
        assert!(state.check_gc2_capacity_origin_v3(claim, &delivery, &original).is_err());
        delivery.point.blue_score = 41;
        delivery.point.daa_score = 71;
        assert!(state.gc2_resolved_capacity_v3(claim, &delivery).is_err());
        delivery.point.daa_score = 70;
        state.gc2_resolved_capacity_v3(claim, &delivery).unwrap().unwrap();
        delivery.entries.swap(0, 1);
        assert!(state.gc2_resolved_capacity_v3(claim, &delivery).is_err());
        delivery.entries.swap(0, 1);
        let Entry::KernelRouteRow { key, .. } = &mut delivery.entries[0] else { unreachable!() };
        *key.last_mut().unwrap() = 1;
        assert!(state.gc2_resolved_capacity_v3(claim, &delivery).is_err());
        delivery.entries.pop();
        assert!(state.gc2_resolved_capacity_v3(claim, &delivery).unwrap().is_none());
    }

    #[test]
    fn paid_exhaustion_reopens_two_fees_without_creating_supply_or_a_delivery() {
        let (state, delta) = fixture();
        let r = state.kernel_route.as_ref().unwrap();
        let now = Observed { block: h(7), daa: 20, ms: 500 };
        let mut edge = Spent::default();
        check_material_changes(r, &delta.entries, now, &mut edge).unwrap();
        edge.check_edge(r, now).unwrap();
        assert!(check_material_changes(r, &delta.entries[1..], now, &mut Spent::default()).is_err());
        assert!(check_material_changes(r, &delta.entries, Observed { daa: 21, ..now }, &mut Spent::default()).is_err());
        let mut reversed = delta.entries.clone();
        reversed.swap(1, 2);
        assert!(check_material_changes(r, &reversed, now, &mut Spent::default()).is_err());
        let mut current = Spent::default();
        current.append_snapshot(r, h(4), &court::MaterialAccount::default()).unwrap();
        current.seal().unwrap();
        for n in [30, 31] {
            assert!(check_proposed(r, input(n), None).is_err());
            assert!(check_proposed(r, input(32), Some(input(n))).is_err());
        }
        check_proposed(r, input(32), None).unwrap();
        state.visit_gc2_direct_deposits_v3(h(4), |_, _, _, _| panic!("no paid delivery")).unwrap();
        let mut count = 0;
        state
            .visit_gc2_non_supplier_fees_v3(h(4), |case, _, main, extra, at| {
                assert_eq!((case.request_block(), main.input, extra.unwrap().input, at), (h(7), input(30), input(31), Some(20)));
                count += 1;
                Ok(())
            })
            .unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn resolving_a_capacity_notice_does_not_release_its_fees_for_another_first() {
        let (mut state, delta) = fixture();
        let key = (TABLE, public_key(OPENING_EXHAUSTED, h(4)));
        state.kernel_route.as_mut().unwrap().aux.remove(&key).unwrap();
        let (book, last) = court::upload::test_filing_prefix();
        let e = &book.entries[&last.case];
        let id = |n| court::accepted::source(input(n)).unwrap();
        let carrier = |ordinary, locked| {
            let mut start = e.start.clone();
            start.source = locked;
            Carrier {
                authenticated_input: None,
                profile: book.scope.profile,
                source_daa: 40,
                at: e.origin,
                source_block: h(91),
                tx: h(90),
                actor: start.payer,
                ordinary,
                receiver: e.parts[0].fee_recipient,
                locked: Some((locked, start.quote.total().unwrap())),
                record: Record::First(start, Vec::new(), e.parts[0].data.clone()),
            }
        };
        for n in [30, 31] {
            for event in [carrier(id(n), id(81)), carrier(id(82), id(n))] {
                assert!(
                    state
                        .gc2_court_carrier_funding_v3(&event, |_| -> io::Result<&'static PalwStateDeltaV2> {
                            Err(io::ErrorKind::NotFound.into())
                        })
                        .is_err()
                );
                let mut partial = delta.clone();
                partial.entries.remove(usize::from(n == 30));
                assert!(state.gc2_court_carrier_funding_v3(&event, |_| Ok(&partial)).is_err());
                assert!(
                    !state
                        .gc2_court_carrier_funding_v3(&event, |block| {
                            assert_eq!(block, h(7));
                            Ok(&delta)
                        })
                        .unwrap()
                );
            }
        }
        let sibling = court::accepted::source(TransactionOutpoint::new(h(30), 1)).unwrap();
        let unused = |_| -> io::Result<&'static PalwStateDeltaV2> { unreachable!() };
        assert!(state.gc2_court_carrier_funding_v3(&carrier(sibling, id(80)), unused).unwrap());
        let r = state.kernel_route.as_mut().unwrap();
        for tag in [MATERIAL_PAYMENT, REFERENCE_PAYMENT] {
            let k = (TABLE, public_key(tag, h(7)));
            r.update_court_fee_origins(&k, None).unwrap();
            r.aux.remove(&k).unwrap();
        }
        assert!(state.gc2_court_carrier_funding_v3(&carrier(id(30), id(31)), unused).unwrap());
    }
}
