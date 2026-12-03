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
            let tree = Tree { kind: key[72], position: u32::from_be_bytes(key[73..77].try_into().map_err(|_| bad())?) };
            let index = u64::from_be_bytes(key[key.len() - 8..].try_into().map_err(|_| bad())?);
            if tag == RECORD {
                let opening = tree.opening(index).ok_or_else(bad)?;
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
