//! Values stay in the existing forward old/new orientation. The child
//! supplies the same post-acceptance rows before undo and after redo.
use super::*;
use crate::palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1};

pub(in crate::palw_state_v2::qf1_terminal_court) fn scan<R: io::Read>(
    k: &[u8],
    frame: &mut NativeWireReaderV1<R>,
) -> Option<io::Result<NativeWireShapeV1>> {
    if supply::is_row(k) {
        return Some(supply::scan(frame));
    }
    if k.len() != 73 || !k.starts_with(court::TAG) {
        return None;
    }
    Some(match k[8] {
        REGISTER => <((Hash64, Hash64, u64, u64), Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>)>::scan_native_wire_v1(frame),
        ACTIVE => u64::scan_native_wire_v1(frame),
        DOCKET => Vec::<u8>::scan_native_wire_v1(frame),
        RESPONSE => supply::funding::Frozen::scan_native_wire_v1(frame),
        ARCHIVE => <(Hash64, u64, u64, panel::PoolBookingV2)>::scan_native_wire_v1(frame),
        ISSUED | SOURCE => Hash64::scan_native_wire_v1(frame),
        CLAIM => {
            let n = frame.remaining();
            // Three IDs, the original point, five Option tags, two
            // approvals, first refutation (including funding), missed cut.
            const MAX: usize = 3 * 64 + 80 + 4 + 2 * (80 + 64) + 80 + 389 + 80 + 1 + 81;
            if n > MAX as u64 || n == 0 {
                return Some(Err(invalid()));
            }
            let mut raw = [0u8; MAX];
            io::Read::read_exact(frame, &mut raw[..n as usize])
                .and_then(|()| borsh::from_slice::<Selected>(&raw[..n as usize]))
                .map(|_| NativeWireShapeV1::default())
        }
        _ => Err(invalid()),
    })
}

fn unpack(k: &[u8]) -> io::Result<Option<(u8, Hash64)>> {
    if k.len() != 73 || !k.starts_with(court::TAG) {
        return Ok(None);
    }
    if !matches!(k[8], REGISTER | CLAIM | ACTIVE | SOURCE | ISSUED | ARCHIVE | RESPONSE | DOCKET) {
        return Err(invalid());
    }
    Ok(Some((k[8], Hash64::from_bytes(k[9..].try_into().map_err(|_| invalid())?))))
}

pub(in crate::palw_state_v2) fn validate_snapshot(route: &Route) -> io::Result<()> {
    if rows(route, CLAIM).next().is_some() {
        crate::palw_state_v2::bmr1::qf1::check_supplier_expiries(route, |claim| tracks_supplier(route, claim))?;
    }
    let mut expected_supply = 0usize;
    let mut actual_supply = 0usize;
    let mut spent = supply::Spent::default();
    let mut held_pairs = 0usize;
    let mut claims = BTreeSet::new();
    let mut sources = BTreeSet::new();
    let mut slots = BTreeSet::new();
    for ((_, k), raw) in
        route.aux.range((TABLE, court::TAG.to_vec())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(court::TAG))
    {
        if supply::is_row(k) {
            actual_supply += 1;
            continue;
        }
        let (kind, id) = unpack(k)?.ok_or_else(invalid)?;
        match kind {
            REGISTER => {
                let (reg, contract) = registration(route, id)?;
                if !slots.insert((reg.block, reg.slot)) || contract.sources.iter().any(|s| !sources.insert(s.id)) {
                    return Err(invalid());
                }
            }
            DOCKET => docket::snapshot(route, id, raw, &mut spent)?,
            ARCHIVE => {
                let (_, contract) = registration(route, id)?;
                let (at, _): (Observed, panel::PoolBookingV2) = borsh::from_slice(raw)?;
                let _ = check_archived_claim(route, id, contract.limits, at)?;
            }
            CLAIM => {
                let row = borsh::from_slice::<Selected>(raw)?;
                check_selected(route, id, &row)?;
                recovery::read_selected(route, &row, None)?;
                let (duties, held) = supply::check_snapshot(route, &row, registration(route, row.reservation)?.1.limits, &mut spent)?;
                expected_supply = expected_supply.checked_add(duties).ok_or_else(invalid)?;
                if held {
                    held_pairs = held_pairs.checked_add(1).ok_or_else(invalid)?;
                }
                if !claims.insert(row.reservation) {
                    return Err(invalid());
                }
            }
            _ => {}
        }
    }
    spent.seal()?;
    drop(spent);
    if actual_supply != expected_supply
        || rows(route, REGISTER).count() != rows(route, ACTIVE).count() + rows(route, ARCHIVE).count()
        || claims.len() != rows(route, ISSUED).count()
        || claims.len() != rows(route, RESPONSE).count()
        || sources.len() != rows(route, SOURCE).count()
    {
        return Err(invalid());
    }
    if !claims.is_empty() {
        supply::funding::check_owner_count(route, held_pairs)?;
        supply::funding::check_assessments(route)?;
    }
    capacity::check_live(route)?;
    if !slots.is_empty() || court::registration::has_releases() {
        for (_, raw) in
            route.aux.range((TABLE, panel::POOL.to_vec())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(panel::POOL))
        {
            let pool = borsh::from_slice::<panel::PoolBookingV2>(raw)?;
            if court::registration::by_id(pool.protocol_profile, pool.close.daa_score)?.is_some()
                && !slots.contains(&(pool.close.block, pool.exec_slot))
            {
                return Err(invalid());
            }
        }
    }
    if slots.is_empty() {
        return Ok(());
    }
    // Read the independent owner too: removing the entire Claim side must
    // not make a paid registration appear unused.
    for ((_, k), _) in route
        .aux
        .range((TABLE, originals::SOURCE_PREFIX.to_vec())..)
        .take_while(|((t, k), _)| *t == TABLE && k.starts_with(originals::SOURCE_PREFIX))
    {
        let claim = Hash64::from_bytes(k[originals::SOURCE_PREFIX.len()..].try_into().map_err(|_| invalid())?);
        if let Some((source, _)) = original(route, claim)?
            && read::<Hash64>(route, ISSUED, source.reservation)? != Some(claim)
        {
            return Err(invalid());
        }
    }
    Ok(())
}

// A snapshot has no adjacent LastPoint delta. Require the archived
// parent to cover the actual selected lock, publication and docket too.
fn check_archived_claim(route: &Route, id: Hash64, limits: court::Limits, at: Observed) -> io::Result<Option<Selected>> {
    let Some(claim) = read::<Hash64>(route, ISSUED, id)? else { return Ok(None) };
    let row = read::<Selected>(route, CLAIM, claim)?.ok_or_else(invalid)?;
    if row.reservation != id || row.claim != claim {
        return Err(invalid());
    }
    row.checked_publication(at, limits, docket::published(route, claim)?)?;
    docket::checked_through(route, &row, at)?;
    Ok(Some(row))
}

fn changed(delta: &PalwStateDeltaV2, prefix: &[u8], id: Hash64) -> bool {
    delta.entries.iter().any(|e| {
        matches!(e,Entry::KernelRouteRow{table:TABLE,key:k,old:None,new:Some(_)}
        if k.strip_prefix(prefix)==Some(id.as_byte_slice().as_slice()))
    })
}

pub(super) fn replay_row(
    row: Selected,
    before: Option<Selected>,
    now: Observed,
    limits: court::Limits,
    delta: &PalwStateDeltaV2,
) -> io::Result<()> {
    replay_publication(row, before, now, limits, delta, false)
}

fn replay_publication(
    row: Selected,
    before: Option<Selected>,
    now: Observed,
    limits: court::Limits,
    delta: &PalwStateDeltaV2,
    published: bool,
) -> io::Result<()> {
    let mut expected = if let Some(old) = before {
        old
    } else {
        if !changed(delta, originals::SOURCE_PREFIX, row.claim) {
            return Err(invalid());
        }
        Selected {
            claim: row.claim,
            reservation: row.reservation,
            original: now,
            work: row.work,
            g14: None,
            certificate: None,
            adverse: None,
            missed: None,
            locked: None,
        }
    };
    let g14 = row.g14.map(|(p, id)| (p.block, id));
    if expected.g14 != row.g14 && !changed(delta, originals::PREFIX, row.claim)
        || expected.certificate != row.certificate && !changed(delta, credit::WORK, row.work)
        || expected.adverse != row.adverse && !changed(delta, b"F", row.claim)
    {
        return Err(invalid());
    }
    expected.advance(now, g14, row.certificate.map(|(_, id)| id), row.adverse.map(|(_, a)| a), limits)?;
    expected.keep_publication(before, published)?;
    if expected != row || before == Some(row) {
        return Err(invalid());
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn check_child(state: &State, delta: &PalwStateDeltaV2) -> Result<(), Error> {
    check(state, delta).map_err(origin::failure)
}
fn check(state: &State, delta: &PalwStateDeltaV2) -> io::Result<()> {
    let Some(route) = &state.kernel_route else { return Ok(()) };
    recovery::distribution::check(state, &delta.entries, &delta.point)?;
    if !court::registration::has_releases()
        && !delta
            .entries
            .iter()
            .any(|e| matches!(e,Entry::KernelRouteRow{table:TABLE,key:k,..} if supply::is_row(k) || k.len()==73 && k.starts_with(court::TAG)))
    {
        return Ok(());
    }
    if rows(route, CLAIM).next().is_some() || rows(route, RESPONSE).next().is_some() {
        crate::palw_state_v2::bmr1::qf1::check_supplier_edges(state, delta)?;
    }
    for entry in &delta.entries {
        if let Entry::KernelRouteRow { table: TABLE, key: k, new: Some(raw), old: None } = entry
            && k.starts_with(panel::POOL)
        {
            let pool = borsh::from_slice::<panel::PoolBookingV2>(raw)?;
            if court::registration::by_id(pool.protocol_profile, pool.close.daa_score)?.is_some()
                && !delta.entries.iter().any(|e| {
                    matches!(e,Entry::KernelRouteRow{table:TABLE,key:row,old:None,new:Some(_)}
                    if row==&key(REGISTER,pool.reservation))
                })
            {
                return Err(invalid());
            }
        }
    }
    // The native holder can release a lot after its calendar was
    // archived. Check that edge before the inactive-docket fast path.
    supply::funding::check_edge(route, delta)?;
    if rows(route, ACTIVE).next().is_none()
        && !delta
            .entries
            .iter()
            .any(|e| matches!(e,Entry::KernelRouteRow{table:TABLE,key:k,..} if supply::is_row(k) || k.len()==73 && k.starts_with(court::TAG)))
    {
        return Ok(());
    }
    let now = Observed::new(&delta.point, state)?;
    let previous = clocks::previous(&delta.entries, &delta.point, now)?;
    supply::replay(state, delta, now)?;
    let mut debits = recovery::debits::Edges::default();
    let mut inserted = BTreeMap::new();
    let mut required = BTreeSet::new();
    let mut writes = BTreeSet::new();
    for (index, entry) in delta.entries.iter().enumerate() {
        let Entry::KernelRouteRow { table: TABLE, key: k, old, new } = entry else { continue };
        if let Some(raw) = k.strip_prefix(originals::SOURCE_PREFIX) {
            let claim = Hash64::from_bytes(raw.try_into().map_err(|_| invalid())?);
            if original(route, claim)?.is_some() {
                required.insert(claim);
            }
        }
        let Some((kind, id)) = unpack(k)? else { continue };
        if kind == ACTIVE && new.is_none() {
            if !writes.contains(&(ARCHIVE, id))
                || !writes.insert((ACTIVE, id))
                || old.as_deref().map(borsh::from_slice::<u64>).transpose()?
                    != Some(registration(route, id)?.1.limits.protected_until_ms)
            {
                return Err(invalid());
            }
            continue;
        }
        let raw = new.as_ref().ok_or_else(invalid)?;
        if !writes.insert((kind, id))
            || route.aux.get(&(TABLE, k.clone())) != Some(raw)
            || !matches!(kind, CLAIM | DOCKET) && old.is_some()
        {
            return Err(invalid());
        }
        match kind {
            REGISTER => {
                let (reg, contract) = registration(route, id)?;
                let (slot, _, _) = reg.reopen()?;
                let budget = state.bond_budget.as_ref().and_then(|b| b.claims.get(&id)).ok_or_else(invalid)?;
                if reg.block != now.block
                    || reg.parent != previous.block
                    || reg.accepted_daa != now.daa
                    || now.ms > contract.limits.exec_ms
                    || !slot.matches_budget_origin(budget.origin).map_err(|_| invalid())?
                    || budget.bond != slot.quote.funding_bond
                    || !slot.matches_budget_acceptance(budget).map_err(|_| invalid())?
                    || !delta.entries[..index].iter().any(|e| {
                        matches!(e,Entry::BondBudgetRow{
                        table:crate::palw_bond_budget_v1::PALW_BUDGET_TABLE_CLAIMS_V1,key:k,old:None,new:Some(_)
                    } if k.as_slice()==id.as_byte_slice())
                    })
                {
                    return Err(invalid());
                }
                inserted.insert(id, contract);
            }
            ARCHIVE => {
                let (at, pool): (Observed, panel::PoolBookingV2) = borsh::from_slice(raw)?;
                let (_, contract) = registration(route, id)?;
                let scope = panel::scope(pool.protocol_profile, pool.registration, pool.exec_slot)?;
                let deleted = super::super::public_key(panel::POOL, scope);
                let before = borsh::to_vec(&pool)?;
                let tail = &delta.entries[index + 1..];
                let end = tail
                    .iter()
                    .position(|e| {
                        matches!(e,Entry::KernelRouteRow{table:TABLE,key:k,old:Some(prior),new:None}
                        if k==&deleted && prior==&before)
                    })
                    .ok_or_else(invalid)?;
                if at != previous || !contract.limits.past_reservations(at.ms, &contract.reservations) || pool.reservation != id {
                    return Err(invalid());
                }
                // Release need not rewrite CLAIM. Reopen the child and
                // the actual intermediate writes after redo and before undo.
                if let Some(row) = check_archived_claim(route, id, contract.limits, previous)?
                    && row.certificate.is_some()
                    && row.adverse.is_some()
                {
                    let (all, p2) = recovery::selected_debits(route, &row, Some(state), Some(&tail[..end]))?;
                    recovery::release::check(&tail[..end], &row, scope, pool.member_count, &all[p2..])?;
                }
            }
            SOURCE => {
                let reservation = borsh::from_slice::<Hash64>(raw)?;
                if !inserted.get(&reservation).is_some_and(|c| c.sources.iter().any(|s| s.id == id)) {
                    return Err(invalid());
                }
            }
            ACTIVE => {
                if inserted.get(&id).is_none_or(|c| Some(c.limits.protected_until_ms) != borsh::from_slice::<u64>(raw).ok()) {
                    return Err(invalid());
                }
            }
            RESPONSE => {
                let row = read::<Selected>(route, CLAIM, id)?.ok_or_else(invalid)?;
                if !required.contains(&id)
                    || row.original != now
                    || !supply::funding::issued_here(delta, index, id)
                    || raw != &borsh::to_vec(&supply::funding::capture(state, &row)?)?
                {
                    return Err(invalid());
                }
            }
            ISSUED => {
                let claim = borsh::from_slice::<Hash64>(raw)?;
                if !required.contains(&claim) || read::<Selected>(route, CLAIM, claim)?.is_none_or(|c| c.reservation != id) {
                    return Err(invalid());
                }
            }
            DOCKET => docket::step(state, id, old.as_deref(), raw, previous, now, &delta.entries[..index])?,
            CLAIM => {
                let row = borsh::from_slice::<Selected>(raw)?;
                check_selected(route, id, &row)?;
                if old.is_none() != required.contains(&id)
                    || old.is_none() && (!writes.contains(&(ISSUED, row.reservation)) || !writes.contains(&(RESPONSE, id)))
                {
                    return Err(invalid());
                }
                let (_, contract) = registration(route, row.reservation)?;
                let actual = recovery::read_selected(route, &row, Some(state))?;
                let before = old.as_deref().map(borsh::from_slice::<Selected>).transpose()?;
                if row.adverse.is_some() && before.is_none_or(|parent| parent.adverse.is_none()) {
                    let filing = crate::palw_state_v2::bmr1::qf1::filing_from_route(route, id)?;
                    debits.expect(id, filing, actual)?;
                }
                if let Some(parent) = before {
                    parent.checked_publication(
                        previous,
                        contract.limits,
                        docket::published(route, id)? && parent.certificate.is_some(),
                    )?;
                }
                replay_publication(row, before, now, contract.limits, delta, docket::published(route, id)?)?;
                if origin::changed(before, &row) {
                    origin::reopen(state, &row)?;
                }
            }
            _ => return Err(invalid()),
        }
    }
    if writes.iter().any(|&(kind, _)| kind == DOCKET) {
        docket::check_docket_edges(state, delta)?;
    }
    debits.check(delta)?;
    if !inserted.is_empty() {
        capacity::check_live(route)?;
    }
    for (id, contract) in &inserted {
        if !writes.contains(&(ACTIVE, *id)) || contract.sources.iter().any(|s| !writes.contains(&(SOURCE, s.id))) {
            return Err(invalid());
        }
    }
    if writes.iter().any(|&(kind, id)| kind == ARCHIVE && !writes.contains(&(ACTIVE, id))) {
        return Err(invalid());
    }
    if required.iter().any(|c| !writes.contains(&(CLAIM, *c))) {
        return Err(invalid());
    }
    for (id, _) in rows(route, ACTIVE) {
        let Some(claim) = read::<Hash64>(route, ISSUED, id)? else { continue };
        let row = read::<Selected>(route, CLAIM, claim)?.ok_or_else(invalid)?;
        check_selected(route, claim, &row)?;
        supply::funding::check_source(state, route, &row)?;
        let (_, contract) = registration(route, id)?;
        if !writes.contains(&(CLAIM, claim)) {
            row.checked_publication(previous, contract.limits, docket::published(route, row.claim)?)?;
        }
        row.checked_publication(now, contract.limits, docket::published(route, claim)?)?;
        docket::checked_through(route, &row, now)?;
        if row.reservation != id {
            return Err(invalid());
        }
    }
    Ok(())
}
