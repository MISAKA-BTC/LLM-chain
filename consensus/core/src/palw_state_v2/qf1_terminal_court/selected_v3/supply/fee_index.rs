//! A late deposit replaces the empty slot, not the pending request.
//! Reverse only the existing material fee rows. The reservation check
//! must then reopen the selected delta, including the slot deletion.
use super::super::super::{OPENING_PART, SUPPLIER_INPUT_OWNER};
use super::*;
use court::accepted::source;
use std::ops::Deref;

type Origin = (Hash64, Hash64, u8);

impl Route {
    pub(crate) fn court_fee_key(table: u8, key: &[u8]) -> Option<(Hash64, u8)> {
        if table != TABLE || key.len() != 72 {
            return None;
        }
        let leg = if key.starts_with(MATERIAL_PAYMENT) {
            0
        } else if key.starts_with(REFERENCE_PAYMENT) {
            1
        } else {
            return None;
        };
        Some((Hash64::from_bytes(key[8..].try_into().ok()?), leg))
    }

    pub(crate) fn court_fee_origin(table: u8, key: &[u8], bytes: &[u8]) -> io::Result<Option<Origin>> {
        let Some((block, leg)) = Self::court_fee_key(table, key) else { return Ok(None) };
        let payment: MaterialPayment = borsh::from_slice(bytes)?;
        Ok(Some((source(payment.input)?, block, leg)))
    }

    // Called before changing the canonical row, in both directions.
    // A historical payment can be removed only from its own carrier.
    pub(crate) fn update_court_fee_origins(&mut self, key: &(u8, Vec<u8>), next: Option<&[u8]>) -> io::Result<()> {
        if Self::court_fee_key(key.0, &key.1).is_none() {
            return Ok(());
        }
        let read = |bytes: &[u8]| Self::court_fee_origin(key.0, &key.1, bytes);
        let before = self.aux.get(key).map(|row| read(row)).transpose()?.flatten();
        let after = next.map(read).transpose()?.flatten();
        if before.is_some_and(|old| !self.court_fee_origins.contains(&old))
            || after.is_some_and(|new| Some(new) != before && self.court_fee_origins.contains(&new))
        {
            return Err(invalid());
        }
        if before != after {
            if let Some(old) = before {
                self.court_fee_origins.remove(&old);
            }
            self.court_fee_origins.extend(after);
        }
        Ok(())
    }
}

// Only newly installed EXEC sources and GC2 supplier input reservations
// need the history reader. Do not apply this rule to legacy QF1 grants.
fn proposed(child: &Route, k: &[u8], bytes: &[u8]) -> io::Result<Option<Hash64>> {
    if k.len() == 73 && k.starts_with(court::TAG) && k[8] == SOURCE {
        return Ok(Some(Hash64::from_bytes(k[9..].try_into().map_err(|_| invalid())?)));
    }
    if k.len() == 76 && k.starts_with(SUPPLIER_INPUT_OWNER) {
        let claim = borsh::from_slice::<Hash64>(bytes)?;
        if child.aux.contains_key(&(TABLE, key(RESPONSE, claim))) {
            let tx = Hash64::from_bytes(k[8..72].try_into().map_err(|_| invalid())?);
            let n = u32::from_be_bytes(k[72..].try_into().map_err(|_| invalid())?);
            return source(TransactionOutpoint::new(tx, n)).map(Some);
        }
    }
    Ok(None)
}

fn conflicts<D: Deref<Target = PalwStateDeltaV2>>(
    parent: &Route,
    id: Hash64,
    read: &mut impl FnMut(Hash64) -> io::Result<D>,
) -> io::Result<bool> {
    // A spendable outpoint has one creating carrier and at most one
    // consuming payment. Do not choose an arbitrary one on ambiguity.
    let mut hits = parent.court_fee_origins.range((id, Hash64::default(), 0)..=(id, Hash64::from_bytes([255; 64]), u8::MAX));
    let Some(&(_, block, leg)) = hits.next() else { return Ok(false) };
    if hits.next().is_some() {
        return Err(invalid());
    }
    let delta = read(block)?;
    let tag = if leg == 0 { MATERIAL_PAYMENT } else { REFERENCE_PAYMENT };
    let receipt = public_key(tag, block);
    let expected = parent.aux.get(&(TABLE, receipt.clone())).ok_or_else(invalid)?;
    if delta.point.block != block
        || Route::court_fee_origin(TABLE, &receipt, expected)? != Some((id, block, leg))
        || !delta.entries.iter().any(|row| {
            matches!(row,
            Entry::KernelRouteRow {table: TABLE, key, old: None, new: Some(raw)} if key == &receipt && raw == expected)
        })
    {
        return Err(invalid());
    }
    // The actual fee pair survives resolution of a capacity notice.
    if exhaustion::written(parent, &delta.entries, block, delta.point.daa_score, false)?.is_some() {
        return Ok(true);
    }
    // Initial deliveries and timely replies already have their own
    // payment indices. An unrelated fee is not a replacement.
    let pending = |claim, actor| {
        parent.aux.contains_key(&(TABLE, key(CLAIM, claim)))
            && parent.aux.contains_key(&(TABLE, index(claim, actor)))
            && !parent.aux.contains_key(&(TABLE, public_key(OPENING_REPLY, actor)))
    };
    let Some((claim, actor, _)) = direct::replacement(parent, &delta.entries, block, pending)? else {
        // An erased supplier placeholder without its deposit record
        // is incomplete history. A bare fee never establishes delivery.
        for row in &delta.entries {
            let Entry::KernelRouteRow { table: TABLE, key, old: Some(old), new: None } = row else { continue };
            if key.len() == 136 && key.starts_with(OPENING_PART) && old.is_empty() {
                let claim = Hash64::from_bytes(key[8..72].try_into().map_err(|_| invalid())?);
                let actor = Hash64::from_bytes(key[72..].try_into().map_err(|_| invalid())?);
                if pending(claim, actor) {
                    return Err(invalid());
                }
            }
        }
        return Ok(false);
    };
    let duty: Duty = get(parent, index(claim, actor))?.ok_or_else(invalid)?;
    if duty.request.block == block || duty.deadline > delta.point.daa_score || duty.reply.is_some() {
        return Err(invalid());
    }
    Ok(true)
}

impl State {
    /// Only the new carrier of a successfully rehearsed prefix is
    /// incremental. Its ordinary input and (on First) the dedicated
    /// input and retired output are separate from all earlier notices.
    pub fn gc2_court_carrier_funding_v3<D: Deref<Target = PalwStateDeltaV2>>(
        &self,
        record: &court::accepted::Carrier,
        mut read: impl FnMut(Hash64) -> io::Result<D>,
    ) -> io::Result<bool> {
        let parent = self.kernel_route.as_ref().ok_or_else(invalid)?;
        for id in [Some(record.ordinary), record.locked.map(|p| p.0), record.retired_deposit_source()?].into_iter().flatten() {
            if conflicts(parent, id, &mut read)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Candidate preparation uses the parent index. A new deposit in
    /// this block is already checked against the final child by Spent.
    pub fn check_gc2_new_funding_v3<D: Deref<Target = PalwStateDeltaV2>>(
        &self,
        next: &Self,
        delta: &PalwStateDeltaV2,
        mut read: impl FnMut(Hash64) -> io::Result<D>,
    ) -> Result<(), Error> {
        use crate::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1 as Fault;
        let Some(parent) = &self.kernel_route else { return Ok(()) };
        if parent.court_fee_origins.is_empty() || rows(parent, CLAIM).next().is_none() {
            return Ok(());
        }
        let child = next.kernel_route.as_ref().ok_or_else(|| mismatch(invalid()))?;
        for row in &delta.entries {
            let Entry::KernelRouteRow { table: TABLE, key, old: None, new: Some(bytes) } = row else { continue };
            let Some(id) = proposed(child, key, bytes).map_err(mismatch)? else { continue };
            // An incomplete local journal cannot support a block refusal.
            let used = conflicts(parent, id, &mut read).map_err(|error| match error.kind() {
                io::ErrorKind::WouldBlock | io::ErrorKind::OutOfMemory => Error::NativeContextUnavailable(Fault::CapacityUnavailable),
                _ => Error::NativeContextUnavailable(Fault::HistoryUnavailable),
            })?;
            if used {
                return Err(Error::DeltaMismatch("GC2 funding reuses a selected material input"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
    use crate::palw_qf1::TreeKind;
    use crate::palw_state_v2::qf1_terminal_court::{shared_openings, supplier_input_key};
    use crate::palw_tb1::panel_material::PublicOpening;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn payment(n: u64, i: u32) -> MaterialPayment {
        MaterialPayment { transaction: h(n), input: TransactionOutpoint::new(h(n + 20), i), payer: h(61), fee: 10 }
    }
    fn empty() -> Route {
        Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default())
    }
    fn replace(r: &mut Route, k: Vec<u8>, bytes: Option<Vec<u8>>) {
        let key = (TABLE, k);
        r.update_court_fee_origins(&key, bytes.as_deref()).unwrap();
        if let Some(value) = bytes {
            r.aux.insert(key, value);
        } else {
            r.aux.remove(&key);
        }
    }

    #[test]
    fn material_origin_index_rebuilds_from_carriage_and_pages_without_changing_the_root() {
        let mut r = empty();
        let block = h(30);
        let row = public_key(MATERIAL_PAYMENT, block);
        let first = borsh::to_vec(&payment(3, 256)).unwrap();
        let second = borsh::to_vec(&payment(4, 8)).unwrap();
        replace(&mut r, row.clone(), Some(first.clone()));
        replace(&mut r, public_key(REFERENCE_PAYMENT, block), Some(borsh::to_vec(&payment(5, 1)).unwrap()));
        let original = r.clone();
        let wire = borsh::to_vec(&r).unwrap();
        let mut primary = r.clone();
        primary.court_fee_origins.clear();
        assert_eq!(wire, borsh::to_vec(&primary).unwrap());
        assert_eq!(primary.aux_root(), r.aux_root());
        assert_eq!(borsh::from_slice::<Route>(&wire).unwrap(), r);
        let rows = r.aux.iter().map(|((t, k), v)| (*t, k.clone(), v.clone()));
        let restored = Route::from_served_rows_v1(&borsh::to_vec(&r.header).unwrap(), rows, &r.ledger_root(), &r.aux_root()).unwrap();
        assert_eq!(restored, r);
        replace(&mut r, row.clone(), Some(second));
        assert!(!r.court_fee_origins.contains(&(source(payment(3, 256).input).unwrap(), block, 0)));
        replace(&mut r, row.clone(), None);
        assert_eq!(r.court_fee_origins.len(), 1);
        replace(&mut r, row.clone(), Some(first));
        assert_eq!(r, original);
        assert!(r.update_court_fee_origins(&(TABLE, row), Some(&[0])).is_err());
        assert_eq!(r, original);
    }

    #[test]
    fn new_exec_and_response_reservations_reopen_only_the_matching_selected_replacement() {
        let (block, claim, holder) = (h(21), h(41), h(42));
        let actor = PublicOpening { tree: TreeKind::Trace, index: 0, tile: None }.key(claim);
        let mut r = empty();
        let duty = Duty {
            owner: (h(10), PalwBondKeyV2(TransactionOutpoint::new(h(11), 0)), 2),
            deadline: 50,
            request: Observed { block: h(6), daa: 8, ms: 10 },
            paid: ((h(7), TransactionOutpoint::new(h(8), 0), h(9), 1), None),
            reply: None,
            inconclusive: None,
        };
        r.aux.insert((TABLE, key(CLAIM, claim)), Vec::new());
        r.aux.insert((TABLE, index(claim, actor)), borsh::to_vec(&duty).unwrap());
        r.aux.insert((TABLE, key(RESPONSE, holder)), Vec::new());
        let point = Point { block, daa_score: 50, blue_score: 18, subsidy: 0 };
        let mut delta = PalwStateDeltaV2 { point, entries: Vec::new() };
        let add = |key, value| Entry::KernelRouteRow { table: TABLE, key, old: None, new: Some(value) };
        let main = payment(3, 256);
        let extra = payment(4, 0);
        for (tag, fee) in [(REFERENCE_PAYMENT, extra), (MATERIAL_PAYMENT, main)] {
            let k = public_key(tag, block);
            let bytes = borsh::to_vec(&fee).unwrap();
            replace(&mut r, k.clone(), Some(bytes.clone()));
            delta.entries.push(add(k, bytes));
        }
        delta.entries.push(Entry::KernelRouteRow {
            table: TABLE,
            key: opening_part_key(claim, actor),
            old: Some(Vec::new()),
            new: None,
        });
        let record = [public_key(shared_openings::RECORD, claim).as_slice(), &[4], &[0; 12]].concat();
        delta.entries.push(add(record, vec![0, 1, 5]));
        let mut state = State::genesis();
        state.kernel_route = Some(r);
        let proposal = |key| PalwStateDeltaV2 {
            point: Point { block: h(88), daa_score: 51, blue_score: 19, subsidy: 0 },
            entries: vec![add(key, borsh::to_vec(&holder).unwrap())],
        };
        for fee in [main, extra] {
            let sibling = TransactionOutpoint::new(fee.input.transaction_id, fee.input.index + 1);
            state
                .check_gc2_new_funding_v3(
                    &state,
                    &proposal(supplier_input_key(sibling)),
                    |_| -> io::Result<&'static PalwStateDeltaV2> { unreachable!() },
                )
                .unwrap();
            for new in [proposal(key(SOURCE, source(fee.input).unwrap())), proposal(supplier_input_key(fee.input))] {
                let missing = |_: Hash64| -> io::Result<&'static PalwStateDeltaV2> { Err(io::ErrorKind::NotFound.into()) };
                assert!(matches!(state.check_gc2_new_funding_v3(&state, &new, missing), Err(Error::NativeContextUnavailable(_))));
                let mut partial = delta.clone();
                partial.entries.pop();
                assert!(matches!(
                    state.check_gc2_new_funding_v3(&state, &new, |_| Ok(&partial)),
                    Err(Error::NativeContextUnavailable(_))
                ));
                let mut probes = 0;
                let verdict = state.check_gc2_new_funding_v3(&state, &new, |id| {
                    assert_eq!(id, block);
                    probes += 1;
                    Ok(&delta)
                });
                assert_eq!(probes, 1);
                assert!(matches!(verdict, Err(Error::DeltaMismatch(_))));
            }
        }
    }
}
