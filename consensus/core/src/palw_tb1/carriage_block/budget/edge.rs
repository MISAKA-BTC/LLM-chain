//! RFC-0014 W12. Only the caller holding one authenticated branch snapshot
//! can supply eligible positions, booked loads and funded originals. Slots,
//! forecasts and local arrival order never establish a selected position.
use super::{Charge, ConsensusApi, Hash64, Params, Resources, TransactionOutpoint};
use crate::{
    palw_gc2::{header::PinnedGc2Header, selected_calendar::MAX_SELECTED_EDGES},
    palw_tb1::common_role::handover::generation::edge_contract::book::{self, Book, Slot},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt, io,
};

#[cfg(test)]
mod tests;

/// New policy version must be bound before these parameters may change.
pub const SEARCH_LIMIT: u64 = MAX_SELECTED_EDGES;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "inconsistent TB1 selected position")
}

fn pending() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, "TB1 requires authenticated selected history back to Genesis")
}

/// Walk the actual selected path. Blue/DAA are cross-checks only. Before
/// GC2 the original selected-parent rule applies. After activation the same
/// native reader verifies the accepted link, including the ordered fold.
pub fn absolute_position(params: &Params, history: &dyn ConsensusApi, parent: Hash64) -> io::Result<u64> {
    let profile = params.isolated_gc2_profile().ok_or_else(pending)?;
    if profile.manifest().genesis != params.genesis.hash {
        return Err(invalid());
    }
    let limits = profile.manifest().history;
    let bound = u64::from(limits.max_parent_reads.min(limits.max_parent_edges)).min(MAX_SELECTED_EDGES);
    count_from_genesis(params.genesis.hash, params.genesis.daa_score, parent, bound, |id| {
        let header = history.get_header(id).map_err(|_| pending())?;
        if crate::pow_layer0::algo_id_carries_no_chain_position(header.pow_algo_id) {
            return Err(invalid());
        }
        let prev = history.get_selected_parent_hash(id).map_err(|_| pending())?;
        if profile.active_at(header.daa_score) {
            let pinned = PinnedGc2Header::read(profile, &header, id).map_err(|_| invalid())?;
            if pinned.declared_security_parent() != prev {
                return Err(invalid());
            }
        } else if header.version == crate::header::GC2_HEADER_VERSION
            || header.hash != id
            || crate::hashing::header::hash(&header) != id
            || !header.direct_parents().contains(&prev)
        {
            return Err(invalid());
        }
        Ok((prev, header.blue_score, header.daa_score))
    })
}

fn count_from_genesis(
    genesis: Hash64,
    genesis_daa: u64,
    mut cursor: Hash64,
    bound: u64,
    mut parent: impl FnMut(Hash64) -> io::Result<(Hash64, u64, u64)>,
) -> io::Result<u64> {
    if genesis == Hash64::default() {
        return Err(invalid());
    }
    let mut child = None;
    for distance in 0..=bound {
        if cursor == genesis {
            return Ok(distance);
        }
        if cursor == Hash64::default() {
            return Err(invalid());
        }
        if distance == bound {
            break;
        }
        let (prev, blue, daa) = parent(cursor)?;
        if prev == Hash64::default()
            || prev == cursor
            || blue == 0
            || daa < genesis_daa
            || child.is_some_and(|(b, d)| blue >= b || daa > d)
        {
            return Err(invalid());
        }
        child = Some((blue, daa));
        cursor = prev;
    }
    Err(pending())
}

/// Per-position usage plus two nonrenewing axes: retained bytes and fees.
/// One control marker covers all transactions of an indivisible group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Load {
    pub resources: Resources,
    pub storage_mass: u64,
    pub signatures: u64,
    pub markers: u64,
    pub fee_sompi: u64,
}

impl Load {
    pub const ZERO: Self = Self { resources: Resources([0; 6]), storage_mass: 0, signatures: 0, markers: 0, fee_sompi: 0 };

    /// Same storage bound as Charge::within. Stage policy has no spending
    /// authority. The aggregate fee budget and owner mandates are separate.
    pub fn stage(resources: Resources) -> Self {
        let [compute, transient, signatures, ..] = resources.0;
        Self { resources, storage_mass: compute.max(transient), signatures, markers: 1, fee_sompi: u64::MAX }
    }

    fn axes(self) -> [u64; 10] {
        let [compute, transient, verify, io, transport, stock] = self.resources.0;
        [compute, transient, verify, io, transport, stock, self.storage_mass, self.signatures, self.markers, self.fee_sompi]
    }

    fn from_axes([c, t, v, i, b, s, storage_mass, signatures, markers, fee_sompi]: [u64; 10]) -> Self {
        Self { resources: Resources([c, t, v, i, b, s]), storage_mass, signatures, markers, fee_sompi }
    }

    fn subtract(self, edge: u64, other: Self) -> Result<Self, Shortage> {
        const AXES: [&str; 10] = [
            "computeMass",
            "transientMass",
            "verification",
            "io",
            "transport",
            "retained",
            "storageMass",
            "signatures",
            "markers",
            "feeSompi",
        ];
        let mut room = self.axes();
        for ((remaining, required), axis) in room.iter_mut().zip(other.axes()).zip(AXES) {
            *remaining = remaining.checked_sub(required).ok_or_else(|| shortage(edge, axis, required, *remaining))?;
        }
        Ok(Self::from_axes(room))
    }
}

impl From<Charge> for Load {
    fn from(c: Charge) -> Self {
        Self { resources: c.resources, storage_mass: c.storage_mass, signatures: c.signatures, markers: 1, fee_sompi: c.fee_sompi }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortage {
    pub edge: u64,
    pub axis: &'static str,
    pub required: u64,
    pub remaining: u64,
}

fn shortage(edge: u64, axis: &'static str, required: u64, remaining: u64) -> Shortage {
    Shortage { edge, axis, required, remaining }
}

impl fmt::Display for Shortage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "TB1 edge {} {} requires {}, remaining {}. Recheck the selected reservations before the original deadline",
            self.edge, self.axis, self.required, self.remaining
        )
    }
}

impl std::error::Error for Shortage {}

/// Subtract in protection order. Never add unchecked intermediates even
/// when the original ceiling is u64::MAX.
pub fn check(position: u64, limits: Load, protected: Load, reserved: Load, demand: Load) -> Result<Load, Shortage> {
    limits.subtract(position, protected)?.subtract(position, reserved)?.subtract(position, demand)
}

/// Only incremental, previously unbooked work is charged here. A pre-existing
/// mass-bearing stage cannot be presumed marker-free. For exact shared loads
/// use check() and the native owner of the ordinary/Court packet calendar.
pub fn check_charge(
    position: u64,
    limit: Resources,
    protected: Resources,
    reserved: Resources,
    charge: Charge,
) -> io::Result<Resources> {
    if position == 0 {
        return Err(invalid());
    }
    let prior = |resources: Resources| Load {
        markers: u64::from(resources.0[0] != 0 || resources.0[1] != 0),
        signatures: resources.0[2],
        resources,
        ..Load::ZERO
    };
    check(position, Load::stage(limit), prior(protected), prior(reserved), charge.into())
        .map(|left| left.resources)
        .map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e))
}

#[derive(Clone, Copy, Debug)]
pub struct Position {
    pub edge: u64,
    /// Court and ordinary protections, including all possible overlaps
    /// when independent DAA, Blue or clock bounds cannot disprove them.
    pub protected: Load,
    /// Non-overlapping ownership with protected. Includes existing duties
    /// and unreleased stock even after the last service marker.
    pub reserved: Load,
}

#[derive(Clone, Copy, Debug)]
pub struct Owner {
    pub id: Hash64,
    pub fee_remaining: u64,
}

#[derive(Clone, Debug)]
pub struct Demand {
    pub id: Hash64,
    pub owner: Hash64,
    /// Effective ledger order first (including ROLE priority), then ID.
    pub priority: u32,
    /// Strictly increasing exact carriers guaranteed by the signed windows
    /// for every admitted clock progression, including the accepting child.
    pub eligible: Vec<u64>,
    /// Each named predecessor must be accepted in the carrier's parent.
    pub after: Vec<Hash64>,
    pub inputs: Vec<TransactionOutpoint>,
    pub cost: Load,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub id: Hash64,
    pub edge: u64,
    pub child: u64,
}

fn coin(input: &TransactionOutpoint) -> (book::Id, u32) {
    (input.transaction_id.as_bytes(), input.index)
}

/// Validate all prerequisites that cannot be changed by moving a marker.
/// Lock stock from preparation onwards. Passing an edge cannot make the
/// money or held evidence of an earlier booking available again.
fn prepare<'a>(
    limits: Load,
    positions: &[Position],
    owners: &[Owner],
    held: &[TransactionOutpoint],
    demands: &'a [Demand],
) -> Result<Vec<&'a Demand>, Shortage> {
    let base = positions.first().map_or(0, |p| p.edge);
    let size = shortage(base, "batch bounds", 1, 0);
    if base == 0
        || positions.len() < 2
        || positions.len() > MAX_SELECTED_EDGES as usize
        || owners.len() > book::MAX_OWNERS
        || held.len() > book::MAX_COINS
        || demands.is_empty()
        || demands.len() > book::MAX_SLOTS
        || limits.markers != 1
        || positions.windows(2).any(|w| w[0].edge.checked_add(1) != Some(w[1].edge))
    {
        return Err(size);
    }
    let mut payers = BTreeMap::new();
    for owner in owners {
        if owner.id == Hash64::default() || payers.insert(owner.id, owner.fee_remaining).is_some() {
            return Err(shortage(base, "owner", 1, 0));
        }
    }
    let mut coins = BTreeSet::new();
    for input in held {
        if input.transaction_id == Hash64::default() || !coins.insert(coin(input)) {
            return Err(shortage(base, "reserved payment input", 1, 0));
        }
    }
    let mut ordered: Vec<_> = demands.iter().collect();
    ordered.sort_unstable_by_key(|d| (d.priority, d.id));
    let mut seen = BTreeSet::new();
    let mut headroom = limits;
    let mut rows = SEARCH_LIMIT as usize;
    for d in &ordered {
        let cost = d.cost;
        let at = d.eligible.first().copied().unwrap_or(base);
        rows = rows.checked_sub(d.eligible.len()).and_then(|r| r.checked_sub(d.after.len())).ok_or(size)?;
        if d.id == Hash64::default()
            || seen.contains(&d.id)
            || d.eligible.is_empty()
            || d.eligible.windows(2).any(|w| w[0] >= w[1])
            || d.after.iter().any(|id| !seen.contains(id))
            || cost.markers != 1
            || cost.signatures == 0
            || cost.fee_sompi == 0
            || cost.resources.0[2] < cost.signatures
            || d.inputs.is_empty()
        {
            return Err(shortage(at, "complete authorized original", 1, 0));
        }
        seen.insert(d.id);
        let payer = payers.get_mut(&d.owner).ok_or_else(|| shortage(at, "payment authority", 1, 0))?;
        *payer = payer.checked_sub(cost.fee_sompi).ok_or_else(|| shortage(at, "owner fee", cost.fee_sompi, *payer))?;
        if d.inputs.len() > book::MAX_COINS - coins.len() {
            return Err(size);
        }
        for input in &d.inputs {
            if input.transaction_id == Hash64::default() || !coins.insert(coin(input)) {
                return Err(shortage(at, "payment input", 1, 0));
            }
        }
        let mut held = Load::ZERO;
        held.resources.0[5] = cost.resources.0[5];
        held.fee_sompi = cost.fee_sompi;
        headroom = headroom.subtract(at, held)?;
    }
    let aggregate = limits.subtract(base, headroom)?;
    for p in positions {
        check(p.edge, limits, p.protected, p.reserved, aggregate)?;
    }
    Ok(ordered)
}

/// Deterministic bounded depth-first enumeration in lexicographic order.
/// Accepted earlier reservations are immutable. Backtracking changes only
/// the current request. A child may carry an independent paid original, but
/// cannot yet use the authority whose acceptance it observes.
pub fn plan(
    limits: Load,
    positions: &[Position],
    owners: &[Owner],
    held: &[TransactionOutpoint],
    demands: &[Demand],
) -> Result<Vec<Placement>, Shortage> {
    search(limits, positions, owners, held, demands, None)
}

type Calendar = BTreeMap<u64, [u64; 9]>;

fn packet(edge: u64, cost: Load) -> Result<[u64; 9], Shortage> {
    let [c, t, v, i, b, _] = cost.resources.0;
    let work = b.checked_add(v).ok_or_else(|| shortage(edge, "packet work overflow", v, u64::MAX - b))?;
    Ok([1, b, c, t, cost.storage_mass, work, i, b, 0])
}

fn search(
    limits: Load,
    positions: &[Position],
    owners: &[Owner],
    held: &[TransactionOutpoint],
    demands: &[Demand],
    calendar: Option<&Calendar>,
) -> Result<Vec<Placement>, Shortage> {
    let ordered = prepare(limits, positions, owners, held, demands)?;
    let mut visits = SEARCH_LIMIT;
    let mut next = vec![0; ordered.len()];
    let mut assigned = BTreeMap::new();
    let mut used = BTreeSet::new();
    let mut result: Vec<Placement> = Vec::with_capacity(ordered.len());
    let mut first = None;
    while result.len() < ordered.len() {
        let i = result.len();
        let d = ordered[i];
        let Some(&edge) = d.eligible.get(next[i]) else {
            next[i] = 0;
            let Some(previous) = result.pop() else {
                return Err(first.unwrap_or_else(|| shortage(positions[0].edge, "eligible position", 1, 0)));
            };
            assigned.remove(&previous.id);
            used.remove(&previous.edge);
            continue;
        };
        next[i] += 1;
        visits = visits
            .checked_sub(1 + d.after.len() as u64)
            .ok_or_else(|| shortage(edge, "search bound", 1 + d.after.len() as u64, visits))?;
        let trial = || {
            let child = edge.checked_add(1).ok_or_else(|| shortage(edge, "child overflow", 1, 0))?;
            if d.after.iter().any(|id| assigned.get(id).is_none_or(|&accepted| accepted >= edge)) {
                return Err(shortage(edge, "predecessor acceptance", 1, 0));
            }
            if used.contains(&edge) {
                return Err(shortage(edge, "markers", 1, 0));
            }
            let index = edge
                .checked_sub(positions[0].edge)
                .and_then(|n| usize::try_from(n).ok())
                .filter(|i| *i < positions.len() - 1)
                .ok_or_else(|| shortage(edge, "accepting child", 1, 0))?;
            let p = positions[index];
            // The aggregate fee and retained stock have already been
            // checked for the complete batch across all positions.
            let mut load = d.cost;
            load.fee_sompi = 0;
            load.resources.0[5] = 0;
            check(edge, limits, p.protected, p.reserved, load)?;
            // The selected book has independent caps (including packet
            // work). Test them during enumeration, not only when writing
            // the first provisional tuple. Do not add the same hold twice.
            if let Some(calendar) = calendar {
                let (_, room) = calendar.range(..=edge).next_back().ok_or_else(|| shortage(edge, "selected book", 1, 0))?;
                for (required, &remaining) in packet(edge, load)?.into_iter().zip(room) {
                    if required > remaining {
                        return Err(shortage(edge, "selected book capacity", required, remaining));
                    }
                }
            }
            Ok(child)
        };
        match trial() {
            Ok(child) => {
                used.insert(edge);
                assigned.insert(d.id, child);
                result.push(Placement { id: d.id, edge, child });
            }
            Err(e) => {
                first.get_or_insert(e);
            }
        }
    }
    Ok(result)
}

/// Bind a complete projection to the existing selected-edge book. Invoke
/// on the same authenticated snapshot that supplied the position holds.
/// The writer persists this batch with its payment, duty and stock receipts.
/// Nothing is inserted if any slot or original outpoint has since changed.
pub fn reserve(
    book: &mut Book,
    batch: Hash64,
    limits: Load,
    positions: &[Position],
    owners: &[Owner],
    held: &[TransactionOutpoint],
    demands: &[Demand],
) -> Result<Vec<Placement>, Shortage> {
    let base = positions.first().map_or(0, |p| p.edge);
    if batch == Hash64::default() || !book.exclusive_marker_limit() {
        return Err(shortage(base, "batch identity", 1, 0));
    }
    let calendar = book.remaining_by_edge().map_err(|_| shortage(base, "selected book capacity", 1, 0))?;
    let placements = search(limits, positions, owners, held, demands, Some(&calendar))?;
    let charges: BTreeMap<_, _> = demands.iter().map(|d| (d.id, d)).collect();
    let mut slots = Vec::with_capacity(placements.len() + 1);
    let mut inputs = Vec::new();
    let mut stock = 0u64;
    for placement in &placements {
        let d = charges[&placement.id];
        let s = d.cost.resources.0[5];
        slots.push(Slot { start: placement.edge, end: placement.child, load: packet(placement.edge, d.cost)? });
        inputs.extend(d.inputs.iter().map(coin));
        stock = stock.checked_add(s).ok_or_else(|| shortage(placement.edge, "retained", s, u64::MAX - stock))?;
    }
    if stock > 0 {
        // Evidence lasts until explicit authenticated release. No forecast
        // of the last DAA, Court closure or physical collection contributes.
        slots.push(Slot { start: base, end: u64::MAX, load: [0, 0, 0, 0, 0, 0, 0, 0, stock] });
    }
    book.reserve(batch.as_bytes(), &slots, &inputs).map_err(|e| match e {
        book::Error::Capacity { edge, .. } => shortage(edge, "selected book capacity", 1, 0),
        book::Error::CoinInUse => shortage(base, "payment input", 1, 0),
        _ => shortage(base, "selected book reservation", 1, 0),
    })?;
    Ok(placements)
}
