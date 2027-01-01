//! Local-evidence Claims share Merkle siblings by their authenticated tree coordinate.
//! Both HEX64 work and position tile trees promote an unpaired last node.
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1;
use crate::palw_qf1::TreeKind;
use crate::palw_tb1::panel_material::{MAX_TRACE_PATH_DEPTH, MAX_TRACE_RECORD_BYTES, PublicOpening};

pub(super) const RECORD: &[u8; 8] = b"G14OSRC1";
pub(super) const NODE: &[u8; 8] = b"G14OSND1";
pub(super) const RECORD_KEY_LEN: usize = 8 + 64 + 1 + 4 + 8;
pub(super) const NODE_KEY_LEN: usize = RECORD_KEY_LEN + 1;

#[derive(Clone, Copy)]
struct Tree {
    kind: u8,
    position: u32,
}

impl Tree {
    fn of(p: PublicOpening) -> Option<(Self, u64)> {
        match p.tile {
            None => Some((Self { kind: p.tree as u8, position: 0 }, p.index)),
            Some(tile) if p.tree == TreeKind::Trace => Some((Self { kind: 5, position: p.index.try_into().ok()? }, tile.into())),
            Some(_) => None,
        }
    }

    fn opening(self, index: u64) -> Option<PublicOpening> {
        let tree = match self.kind {
            1 => TreeKind::Input,
            2 => TreeKind::Answer,
            3 => TreeKind::Readout,
            4 | 5 => TreeKind::Trace,
            _ => return None,
        };
        if self.kind == 5 {
            Some(PublicOpening { tree, index: self.position.into(), tile: Some(index.try_into().ok()?) })
        } else {
            (self.position == 0).then_some(PublicOpening { tree, index, tile: None })
        }
    }

    fn record(self, claim: Hash64, index: u64) -> Vec<u8> {
        [RECORD.as_slice(), claim.as_byte_slice(), &[self.kind], &self.position.to_be_bytes(), &index.to_be_bytes()].concat()
    }

    fn node(self, claim: Hash64, level: u8, index: u64) -> Vec<u8> {
        [NODE.as_slice(), claim.as_byte_slice(), &[self.kind], &self.position.to_be_bytes(), &[level], &index.to_be_bytes()].concat()
    }
}

/// Decode only canonical shared leaves. Nodes do not identify a
/// particular supplier and can be shared by several disclosures.
pub(super) fn record_position(key: &[u8]) -> Option<PublicOpening> {
    if key.len() != RECORD_KEY_LEN || !key.starts_with(RECORD) {
        return None;
    }
    let tree = Tree { kind: key[72], position: u32::from_be_bytes(key[73..77].try_into().ok()?) };
    tree.opening(u64::from_be_bytes(key[77..].try_into().ok()?))
}

fn walk(mut at: u64, mut count: u64, mut visit: impl FnMut(u8, u64) -> Result<(), &'static str>) -> Result<(), &'static str> {
    if at >= count || count > (1u64 << MAX_TRACE_PATH_DEPTH) {
        return Err("invalid shared opening tree shape");
    }
    let mut level = 0;
    while count > 1 {
        if (at ^ 1) < count {
            visit(level, at ^ 1)?;
        }
        at /= 2;
        count = count.div_ceil(2);
        level += 1;
    }
    Ok(())
}

/// Return the unique bytes introduced by this leaf; verify every already
/// present sibling before any mutation. The caller authenticated the wire path.
fn inspect(
    route: &PalwKernelRouteStateV1,
    claim: Hash64,
    actor: Hash64,
    case: &PanelMaterialCase,
    bytes: &[u8],
    missing: impl FnMut(Vec<u8>, &[u8]),
) -> Result<(Vec<u8>, usize, u64), &'static str> {
    let opening = case.public_position(claim, actor).ok_or("unindexed shared opening")?;
    inspect_at(route, claim, opening, case.count, bytes, missing)
}

fn inspect_at(
    route: &PalwKernelRouteStateV1,
    claim: Hash64,
    opening: PublicOpening,
    count: u64,
    bytes: &[u8],
    mut missing: impl FnMut(Vec<u8>, &[u8]),
) -> Result<(Vec<u8>, usize, u64), &'static str> {
    let (length, body) = bytes.split_first_chunk::<2>().ok_or("truncated shared opening")?;
    let len = usize::from(u16::from_be_bytes(*length));
    let (_, mut path) =
        body.split_at_checked(len).filter(|_| len <= MAX_TRACE_RECORD_BYTES).ok_or("invalid shared opening record size")?;
    let (tree, index) = Tree::of(opening).ok_or("invalid shared opening coordinate")?;
    let key = tree.record(claim, index);
    if route.aux.contains_key(&(TABLE, key.clone())) {
        return Err("duplicate shared opening");
    }
    let mut charge = (len + 2) as u64;
    walk(index, count, |level, sibling_index| {
        let (sibling, rest) = path.split_first_chunk::<64>().ok_or("short shared opening path")?;
        path = rest;
        let key = tree.node(claim, level, sibling_index);
        match route.aux.get(&(TABLE, key.clone())) {
            Some(stored) if stored.as_slice() != sibling.as_slice() => return Err("inconsistent shared opening sibling"),
            Some(_) => {}
            None => {
                charge += 64;
                missing(key, sibling);
            }
        }
        Ok(())
    })?;
    if !path.is_empty() {
        return Err("extra shared opening path");
    }
    Ok((key, len + 2, charge))
}

impl PalwChainStateV2 {
    // Simulate only missing siblings in the proposed order. A signed amount
    // permits a previously reserved reply to release bytes for the next leaf.
    pub(crate) fn qf1_quote_shared_opening_delta(
        &self,
        claim: Hash64,
        opening: PublicOpening,
        count: u64,
        bytes: &[u8],
        staged: &mut std::collections::BTreeMap<Vec<u8>, [u8; 64]>,
    ) -> Result<i128, &'static str> {
        let route = self.kernel_route.as_ref().ok_or("missing selected local Court")?;
        let mut reused = 0i128;
        let mut conflict = false;
        let (_, _, charge) = inspect_at(route, claim, opening, count, bytes, |key, sibling| {
            let hash: [u8; 64] = sibling.try_into().expect("bounded shared path");
            if let Some(prior) = staged.insert(key, hash) {
                conflict |= prior != hash;
                reused += 64;
            }
        })?;
        if conflict {
            return Err("inconsistent shared opening in proposed filing");
        }
        let actor = opening.key(claim);
        let reserved = if let Some(case) = route.aux_row::<PanelMaterialCase>(TABLE, &material_key(claim, actor)) {
            if !case.pending
                || case.count != count
                || !route.aux.get(&(TABLE, opening_part_key(claim, actor))).is_some_and(Vec::is_empty)
            {
                return Err("supplied coordinate has no retained reply reservation");
            }
            case.reserved_reply_bytes()
        } else {
            0
        };
        Ok(i128::from(charge) - reused - i128::from(reserved))
    }
}

pub(super) fn charge(state: &PalwChainStateV2, claim: Hash64, actor: Hash64, case: &PanelMaterialCase, bytes: &[u8]) -> Option<u64> {
    let route = state.kernel_route.as_ref()?;
    inspect(route, claim, actor, case, bytes, |_, _| ()).ok().map(|(_, _, n)| n)
}

pub(super) fn store(
    builder: &mut TransitionBuilder<'_>,
    claim: Hash64,
    actor: Hash64,
    case: &PanelMaterialCase,
    bytes: &[u8],
) -> Result<(), PalwStateV2Error> {
    let bad = PalwStateV2Error::DeltaMismatch;
    if builder.state.qf1_local_evidence_policy(claim).is_none() {
        return builder.write_kernel_row(TABLE, opening_part_key(claim, actor), Some(bytes.to_vec()));
    }
    let route = builder.state.kernel_route.as_ref().ok_or(bad("shared opening has no route"))?;
    let mut missing = Vec::new();
    let (record, len, _) = inspect(route, claim, actor, case, bytes, |key, sibling| {
        missing.push((key, <[u8; 64]>::try_from(sibling).expect("checked shared hash")));
    })
    .map_err(bad)?;
    let placeholder = opening_part_key(claim, actor);
    if let Some(prior) = route.aux.get(&(TABLE, placeholder.clone())) {
        if !prior.is_empty() {
            return Err(bad("shared opening duplicates a stored legacy opening"));
        }
        builder.write_kernel_row(TABLE, placeholder, None)?;
    }
    for (key, sibling) in missing {
        builder.write_kernel_row_encoded_v1(TABLE, &key, Some(&sibling))?;
    }
    builder.write_kernel_row(TABLE, record, Some(bytes[..len].to_vec()))
}

fn material<'a>(
    route: &'a PalwKernelRouteStateV1,
    claim: Hash64,
    opening: PublicOpening,
    case: &PanelMaterialCase,
) -> Option<(&'a [u8], Vec<u8>)> {
    let (tree, index) = Tree::of(opening)?;
    let bytes = route.aux.get(&(TABLE, tree.record(claim, index)))?;
    let (len, record) = bytes.split_first_chunk::<2>()?;
    if usize::from(u16::from_be_bytes(*len)) != record.len() || record.len() > MAX_TRACE_RECORD_BYTES {
        return None;
    }
    let mut path = Vec::new();
    walk(index, case.count, |level, at| {
        let raw = route.aux.get(&(TABLE, tree.node(claim, level, at))).ok_or("missing shared opening sibling")?;
        let sibling: &[u8; 64] = raw.as_slice().try_into().map_err(|_| "invalid shared opening sibling")?;
        path.extend(sibling);
        Ok(())
    })
    .ok()?;
    Some((record, path))
}

pub(super) fn read(route: &PalwKernelRouteStateV1, claim: Hash64, opening: PublicOpening) -> Option<(&[u8], Vec<u8>)> {
    let case: PanelMaterialCase = route.aux_row(TABLE, &material_key(claim, opening.key(claim)))?;
    material(route, claim, opening, &case)
}

/// Reconstruct a FastCourt Claim's signed stock consumption during cold
/// import. Each shared node occupies one row within this Claim. A shared
/// MODEL fragment consumes its full per-Claim reservation until release.
pub(in crate::palw_state_v2) fn check_fast_material_bytes(route: &PalwKernelRouteStateV1, claim: Hash64) -> std::io::Result<()> {
    check_material_bytes(route, claim, false)
}

pub(super) fn check_gc2_material_bytes(route: &PalwKernelRouteStateV1, claim: Hash64) -> std::io::Result<()> {
    check_material_bytes(route, claim, true)
}

fn check_material_bytes(route: &PalwKernelRouteStateV1, claim: Hash64, gc2: bool) -> std::io::Result<()> {
    let Some((_, root)) = local_evidence_contract(route, claim) else { return Ok(()) };
    let reason = if gc2 { "invalid GC2 material byte reservation" } else { "invalid FastCourt material byte reservation" };
    let bad = || std::io::Error::new(std::io::ErrorKind::InvalidData, reason);
    let mut used = 0u64;
    for tag in [RECORD, NODE, shared_parameters::LINK] {
        let prefix = public_key(tag, claim);
        for ((_, k), raw) in route.aux.range((TABLE, prefix.clone())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(&prefix))
        {
            let charge = if tag == shared_parameters::LINK {
                let index = u32::from_be_bytes(k[72..].try_into().map_err(|_| bad())?);
                let bytes = shared_parameters::owned(route, claim, root, index).ok_or_else(bad)?;
                (bytes.len() as u64)
                    .checked_add(crate::palw_tb1::qf1_terminal_carrier::SHARED_PARAMETER_OVERHEAD_BYTES)
                    .ok_or_else(bad)?
            } else {
                raw.len() as u64
            };
            used = used.checked_add(charge).ok_or_else(bad)?;
        }
    }
    let prefix = super::key(b'M', &claim.as_bytes());
    for ((_, k), raw) in route.aux.range((TABLE, prefix.clone())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(&prefix)) {
        // Ordinary 80-byte PANEL rows sharing this prefix are not
        // indexed public openings (as in validate_snapshot below).
        if k.len() != 129 || (gc2 && raw.len() == 80) {
            continue;
        }
        let actor = Hash64::from_bytes(k[65..].try_into().map_err(|_| bad())?);
        let case: PanelMaterialCase = borsh::from_slice(raw)?;
        if !case.pending {
            continue;
        }
        let Some(position) = case.public_position(claim, actor) else { continue };
        let (tree, index) = Tree::of(position).ok_or_else(bad)?;
        // A separate evidentiary deposit can replace a placeholder without
        // discharging the original supplier. Count the retained bytes once.
        let stored = route.aux.contains_key(&(TABLE, tree.record(claim, index)));
        if gc2 {
            let owner = [REQUEST_SUPPLIER.as_slice(), claim.as_byte_slice(), actor.as_byte_slice()].concat();
            if route.aux.contains_key(&(TABLE, owner)) {
                let slot = route.aux.get(&(TABLE, opening_part_key(claim, actor)));
                if (stored && slot.is_some()) || (!stored && !slot.is_some_and(Vec::is_empty)) {
                    return Err(bad());
                }
            }
        }
        if stored {
            continue;
        }
        if case.count == 0 || case.count > (1u64 << MAX_TRACE_PATH_DEPTH) || index >= case.count {
            return Err(bad());
        }
        used = used.checked_add(case.reserved_reply_bytes()).ok_or_else(bad)?;
    }
    let recorded = route.aux.get(&(TABLE, public_key(OPENING_BYTES, claim))).map(|raw| borsh::from_slice::<u64>(raw)).transpose()?;
    if recorded != (used != 0).then_some(used)
        || (used != 0 && route.aux_row::<Deadlines>(TABLE, &public_key(CLOCKS, claim)).is_none_or(|c| used > c.evidence_bytes))
    {
        return Err(bad());
    }
    Ok(())
}

pub(super) fn validate_snapshot(route: &PalwKernelRouteStateV1) -> std::io::Result<()> {
    let bad = || std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid shared Court opening");
    // The cumulative counter controls admission even after bulk records are
    // released. Indexed public case rows survive both GC and case compaction.
    for ((_, contract_key), _) in route
        .aux
        .range((TABLE, LOCAL_EVIDENCE_CONTRACT.to_vec())..)
        .take_while(|((table, k), _)| *table == TABLE && k.starts_with(LOCAL_EVIDENCE_CONTRACT))
    {
        let claim = Hash64::try_from_slice(&contract_key[8..]).map_err(|_| bad())?;
        let policy = super::local_evidence_contract(route, claim).ok_or_else(bad)?.0;
        let prefix = super::key(b'M', &claim.as_bytes());
        let mut count = 0u64;
        for ((_, k), raw) in
            route.aux.range((TABLE, prefix.clone())..).take_while(|((table, k), _)| *table == TABLE && k.starts_with(&prefix))
        {
            if k.len() != 129 || raw.len() == 80 {
                continue;
            }
            let actor = Hash64::try_from_slice(&k[65..]).map_err(|_| bad())?;
            let case: PanelMaterialCase = borsh::from_slice(raw)?;
            if case.public_position(claim, actor).is_some() {
                count = count.checked_add(1).ok_or_else(bad)?;
            }
        }
        let stored = route.aux_row::<u64>(TABLE, &public_key(OPENING_COUNT, claim));
        if stored != (count > 0).then_some(count) || count > u64::from(policy.concurrent_cases) * u64::from(policy.openings_per_case) {
            return Err(bad());
        }
    }
    for tag in [OPENING_COUNT, OPENING_EXHAUSTED, OPENING_PART] {
        for ((_, k), raw) in
            route.aux.range((TABLE, tag.to_vec())..).take_while(|((table, k), _)| *table == TABLE && k.starts_with(tag))
        {
            let claim = Hash64::try_from_slice(k.get(8..72).ok_or_else(bad)?).map_err(|_| bad())?;
            let local = super::local_evidence_contract(route, claim).is_some();
            if tag == OPENING_PART {
                if local && !raw.is_empty() {
                    return Err(bad());
                }
            } else if !local || k.len() != 72 {
                return Err(bad());
            }
            if tag == OPENING_EXHAUSTED {
                let (case, actor, daa): (PanelMaterialCase, Hash64, u64) = borsh::from_slice(raw)?;
                let clock: Deadlines = route.aux_row(TABLE, &public_key(CLOCKS, claim)).ok_or_else(bad)?;
                let opening = case.public_position(claim, actor).ok_or_else(bad)?;
                let (tree, leaf) = Tree::of(opening).ok_or_else(bad)?;
                let idx = if opening.tile.is_some() { leaf } else { case.index };
                let payment: MaterialPayment = route.aux_row(TABLE, &public_key(MATERIAL_PAYMENT, case.request)).ok_or_else(bad)?;
                let reference: MaterialPayment = route.aux_row(TABLE, &public_key(REFERENCE_PAYMENT, case.request)).ok_or_else(bad)?;
                let hold = route.aux_row::<(Hash64, u64, u8)>(TABLE, &public_key(EXPIRED_HOLD, claim));
                if daa < clock.accepted
                    || daa > clock.hard_until
                    || case.deadline != clock.hard_until.checked_add(1).ok_or_else(bad)?
                    || !case.pending
                    || idx >= case.count
                    || reference.fee == 0
                    || payment.input == reference.input
                    || payment.transaction == reference.transaction
                    || payment.fee == 0
                    || route.aux_row::<Hash64>(TABLE, &public_key(HARD_CLOSED, claim)).is_some()
                    || hold.is_some_and(|(_, hard, flags)| hard != clock.hard_until || flags & 8 == 0)
                    || route.aux.contains_key(&(TABLE, tree.record(claim, leaf)))
                {
                    return Err(bad());
                }
            }
        }
    }
    for ((_, k), raw) in
        route.aux.range((TABLE, EXPIRED_HOLD.to_vec())..).take_while(|((table, k), _)| *table == TABLE && k.starts_with(EXPIRED_HOLD))
    {
        let (_, _, flags): (Hash64, u64, u8) = borsh::from_slice(raw)?;
        if flags & 8 != 0 {
            let claim = Hash64::try_from_slice(&k[8..]).map_err(|_| bad())?;
            if !route.aux.contains_key(&(TABLE, public_key(OPENING_EXHAUSTED, claim))) {
                return Err(bad());
            }
        }
    }
    for tag in [RECORD, NODE] {
        for ((_, key), raw) in
            route.aux.range((TABLE, tag.to_vec())..).take_while(|((table, key), _)| *table == TABLE && key.starts_with(tag))
        {
            if key.len() != if tag == RECORD { RECORD_KEY_LEN } else { NODE_KEY_LEN } {
                return Err(bad());
            }
            let claim = Hash64::from_bytes(key[8..72].try_into().map_err(|_| bad())?);
            if super::local_evidence_contract(route, claim).is_none() {
                return Err(bad());
            }
            if tag == RECORD {
                let opening = record_position(key).ok_or_else(bad)?;
                let actor = opening.key(claim);
                if route.aux.contains_key(&(TABLE, opening_part_key(claim, actor))) {
                    return Err(bad());
                }
                let case: PanelMaterialCase = route.aux_row(TABLE, &material_key(claim, actor)).ok_or_else(bad)?;
                if case.public_position(claim, actor) != Some(opening) {
                    return Err(bad());
                }
                let (record, path) = material(route, claim, opening, &case).ok_or_else(bad)?;
                let descriptor: Hash64 = route.aux_row(TABLE, &public_key(WINNER_TRACE_DESCRIPTOR, claim)).ok_or_else(bad)?;
                let mut payload = [
                    crate::palw_tb1::panel_material::REPLY_TAG.as_slice(),
                    actor.as_byte_slice(),
                    &(record.len() as u16).to_be_bytes(),
                    record,
                ]
                .concat();
                payload.extend(path);
                case.check_public_reply(claim, actor, Some(descriptor), &payload).ok_or_else(bad)?;
            } else {
                let tree = Tree { kind: key[72], position: u32::from_be_bytes(key[73..77].try_into().map_err(|_| bad())?) };
                let index = u64::from_be_bytes(key[key.len() - 8..].try_into().map_err(|_| bad())?);
                let level = key[77];
                if raw.len() != 64 || usize::from(level) >= MAX_TRACE_PATH_DEPTH || (index ^ 1) > (u64::MAX >> level) {
                    return Err(bad());
                }
                // Every retained sibling is used by a record in its opposite subtree.
                let first = (index ^ 1) << level;
                let last = first | ((1u64 << level) - 1);
                let Some(((_, reader_key), _)) =
                    route.aux.range((TABLE, tree.record(claim, first))..=(TABLE, tree.record(claim, last))).next()
                else {
                    return Err(bad());
                };
                let leaf = u64::from_be_bytes(reader_key.get(77..).ok_or_else(bad)?.try_into().map_err(|_| bad())?);
                let actor = tree.opening(leaf).ok_or_else(bad)?.key(claim);
                let case: PanelMaterialCase = route.aux_row(TABLE, &material_key(claim, actor)).ok_or_else(bad)?;
                // Opposite leaf by itself is insufficient for a promoted odd node.
                if index >= case.count.div_ceil(1u64 << level) {
                    return Err(bad());
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::walk;

    #[test]
    fn adjacent_records_reuse_the_same_upper_nodes_and_odd_leaves_promote() {
        let path = |at, count| {
            let mut nodes = Vec::new();
            walk(at, count, |level, sibling| {
                nodes.push((level, sibling));
                Ok(())
            })
            .unwrap();
            nodes
        };
        assert_eq!(path(0, 5), vec![(0, 1), (1, 1), (2, 1)]);
        assert_eq!(path(1, 5), vec![(0, 0), (1, 1), (2, 1)]);
        assert_eq!(path(4, 5), vec![(2, 0)]);
        assert!(path(0, 1).is_empty());
        assert!(walk(5, 5, |_, _| Ok(())).is_err());
    }
}

#[cfg(test)]
mod fast_storage_tests {
    use super::*;
    use crate::palw_tb1::winner_capacity::LocalEvidencePolicy;

    fn pending_stock() -> (PalwKernelRouteStateV1, PanelMaterialCase, PublicOpening, u64) {
        let id = Hash64::from_u64_word;
        let root = id(5);
        let mut route = PalwKernelRouteStateV1::new(
            crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(id(80), id(81)),
            None,
            Default::default(),
        );
        let policy = LocalEvidencePolicy {
            from_daa: 0,
            concurrent_cases: 1,
            openings_per_case: 4,
            parameter_pieces_per_case: 2,
            parallel_openings: 2,
        };
        let clock = Deadlines {
            accepted: 1,
            notice_until: 2,
            hard_until: 3,
            material_until: 4,
            liability_until: 5,
            evidence_bytes: u64::MAX,
            source_body_bytes: 1,
            max_position_tiles: 2,
        };
        let case =
            PanelMaterialCase { request: id(7), deadline: 10, attempt: [8; 32], root: id(9), count: 4, index: 0, pending: true };
        let position = PublicOpening { tree: TreeKind::Input, index: 0, tile: None };
        let body = vec![0u8, 0, 0, 0, 8];
        let bytes = body.len() as u64 + crate::palw_tb1::qf1_terminal_carrier::SHARED_PARAMETER_OVERHEAD_BYTES;
        let part = |tag: &[u8], owner: Hash64| [tag, owner.as_byte_slice(), &0u32.to_be_bytes()].concat();
        let hash = Hash64::from_bytes(*blake2b_simd::blake2b(&body).as_array());
        route.aux.insert((TABLE, part(shared_parameters::BODY, root)), body);
        route.aux.insert((TABLE, part(shared_parameters::META, root)), borsh::to_vec(&(2u64, hash)).unwrap());
        for claim in [id(1), id(2)] {
            route.aux.insert((TABLE, public_key(LOCAL_EVIDENCE_CONTRACT, claim)), borsh::to_vec(&(policy, root)).unwrap());
            route.aux.insert((TABLE, public_key(CLOCKS, claim)), borsh::to_vec(&clock).unwrap());
            route.aux.insert((TABLE, part(shared_parameters::LINK, claim)), borsh::to_vec(&root).unwrap());
            route.aux.insert((TABLE, material_key(claim, position.key(claim))), borsh::to_vec(&case).unwrap());
            let key = (TABLE, public_key(OPENING_BYTES, claim));
            route.aux.insert(key.clone(), borsh::to_vec(&bytes).unwrap());
            assert!(check_fast_material_bytes(&route, claim).is_err());
            let total = bytes + case.reserved_reply_bytes();
            route.aux.insert(key.clone(), borsh::to_vec(&total).unwrap());
            check_fast_material_bytes(&route, claim).unwrap();
        }
        (route, case, position, bytes)
    }

    #[test]
    fn gc2_paid_slot_becomes_stored_bytes_without_crediting_a_late_deposit() {
        let (mut route, case, position, bytes) = pending_stock();
        let claim = Hash64::from_u64_word(1);
        let actor = position.key(claim);
        let owner = [REQUEST_SUPPLIER.as_slice(), claim.as_byte_slice(), actor.as_byte_slice()].concat();
        let slot = (TABLE, opening_part_key(claim, actor));
        let total = (TABLE, public_key(OPENING_BYTES, claim));
        let ordinary = material_key(claim, Hash64::from_u64_word(80));
        route.aux.insert((TABLE, ordinary), borsh::to_vec(&(claim, 1u64, 2u64)).unwrap());
        check_gc2_material_bytes(&route, claim).unwrap();
        let bond = crate::palw_state_v2::PalwBondKeyV2(crate::tx::TransactionOutpoint::new(claim, 0));
        route.aux.insert((TABLE, owner), borsh::to_vec(&(claim, bond, 1u64)).unwrap());
        assert!(check_gc2_material_bytes(&route, claim).is_err());
        route.aux.insert(slot.clone(), Vec::new());
        check_gc2_material_bytes(&route, claim).unwrap();

        let (tree, index) = Tree::of(position).unwrap();
        route.aux.insert((TABLE, tree.record(claim, index)), vec![1; 10]);
        route.aux.insert(total.clone(), borsh::to_vec(&(bytes + 10)).unwrap());
        assert!(check_gc2_material_bytes(&route, claim).is_err());
        route.aux.remove(&slot);
        check_gc2_material_bytes(&route, claim).unwrap();
        assert_eq!(route.aux[&(TABLE, material_key(claim, actor))], borsh::to_vec(&case).unwrap());
        assert!(!route.aux.contains_key(&(TABLE, public_key(OPENING_REPLY, actor))));
        route.aux.insert(total, borsh::to_vec(&(bytes + 10 + case.reserved_reply_bytes())).unwrap());
        assert!(check_gc2_material_bytes(&route, claim).is_err());
    }

    #[test]
    fn cold_meter_keeps_pending_turns_and_shared_bytes_in_each_claim() {
        let (mut route, case, position, bytes) = pending_stock();
        let id = Hash64::from_u64_word;
        // The same retained sibling supports adjacent disclosures. Charge
        // that physical row once and keep the other Claim's counter intact.
        let tree = Tree::of(position).unwrap().0;
        route.aux.insert((TABLE, tree.node(id(1), 1, 1)), vec![0; 64]);
        let key = (TABLE, public_key(OPENING_BYTES, id(1)));
        let total = bytes + case.reserved_reply_bytes() + 64;
        route.aux.insert(key.clone(), borsh::to_vec(&total).unwrap());
        check_fast_material_bytes(&route, id(1)).unwrap();
        route.aux.insert(key, borsh::to_vec(&(total + 64)).unwrap());
        assert!(check_fast_material_bytes(&route, id(1)).is_err());
        check_fast_material_bytes(&route, id(2)).unwrap();
    }
}
