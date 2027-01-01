//! RFC-0018 §11.1. Only selected, signed custody counts. Local free space,
//! tentative writes and caller estimates never authorize a market.
//! No public transaction type: installers are for a funding-checked native
//! transition, before opening or attaching the corresponding lease.
pub mod batch;
pub mod opening;
pub mod payment;
use super::provisional::MarketLimitsV1;
use crate::{
    Hash64,
    config::params::Params,
    palw_fast_final600::cycle::CycleLeaseV1,
    palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1, wire::wire_struct},
    palw_state_v2::{PalwBlockContextV2, PalwChainStateV2, PalwStateV2Error, TransitionBuilder, fast_vss, qf1_terminal_court::TABLE},
    palw_tb1::{carriage::EDGE_MARKET_VERSION, fast_cycle_vss as crypto, signatures},
};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_hashes::blake2b_512_keyed as digest;
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use std::io;

pub(crate) const PREFIX: &[u8] = b"MOE3/listing/v7/TB1-evidence/";
pub const CAPACITY_CONTEXT: &[u8] = b"MISAKA/TB1/market-capacity/v1";
pub const TRANSFER_CONTEXT: &[u8] = b"MISAKA/TB1/market-custody/v1";
const BAD: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("unverified TB1 market custody");
const LIMITS: MarketLimitsV1 = MarketLimitsV1::T13_MARKET_1;
type Signatures = [[u8; crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN]; 4];
type Keys = [[u8; 2592]; 4];

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "missing or inconsistent selected TB1 market custody")
}
fn hash<T: BorshSerialize>(context: &[u8], row: &T) -> Hash64 {
    digest(context, &borsh::to_vec(row).expect("fixed custody row"))
}
fn read<'a>(s: &'a PalwChainStateV2, k: &[u8]) -> Option<&'a [u8]> {
    s.kernel_route.as_ref()?.aux.get(&(TABLE, k.to_vec())).map(Vec::as_slice)
}
fn index(kind: u8, lease: Option<Hash64>, id: Hash64) -> Vec<u8> {
    [PREFIX, &[kind], lease.unwrap_or_default().as_byte_slice(), id.as_byte_slice()].concat()
}
fn cap_key(lease: Option<Hash64>, model: Hash64, opening: Hash64, lane: u16) -> Vec<u8> {
    index(b'C', lease, hash(CAPACITY_CONTEXT, &(model, opening, lane)))
}

/// One nontransferable grant. A reservation for opening is not a grant
/// for a specific service generation. Terms apply separately to every
/// replica. The four original ROLE bindings authenticate owner and route.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Capacity {
    pub network: Hash64,
    pub genesis: Hash64,
    pub rules: Hash64,
    pub book: Hash64,
    pub parent: Hash64,
    pub root: Hash64,
    pub model: Hash64,
    pub opening: Hash64,
    pub lane: u16,
    pub lease: Option<Hash64>,
    pub assignment: Hash64,
    pub owners: [Hash64; 4],
    pub routes: [Hash64; 4],
    pub obligation: Hash64,
    pub funding: Hash64,
    pub fee_sompi: u64,
    pub max_bytes: u64,
    pub max_records: u64,
    pub until_daa: u64,
    pub until_ms: u64,
    pub fetch_ms: u64,
    pub handover_ms: u64,
    pub replicas: u8,
    pub tolerated_faults: u8,
}
wire_struct!(Capacity; Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,u16,Option<Hash64>,Hash64,[Hash64;4],[Hash64;4],Hash64,Hash64,u64,u64,u64,u64,u64,u64,u64,u8,u8);

#[derive(Clone, BorshSerialize, BorshDeserialize)]
pub struct SignedCapacity {
    pub terms: Capacity,
    pub signatures: Signatures,
}
wire_struct!(SignedCapacity;Capacity,Signatures);

fn verify(keys: &Keys, sigs: &Signatures, id: Hash64, domain: &[u8]) -> io::Result<()> {
    for (i, key) in keys.iter().enumerate() {
        if keys[..i].contains(key) || !signatures::verify(&MLDSA87VerificationKey::new(*key), &sigs[i], id.as_byte_slice(), domain) {
            return Err(invalid());
        }
    }
    Ok(())
}

impl Capacity {
    pub fn id(&self) -> Hash64 {
        hash(CAPACITY_CONTEXT, self)
    }
    fn key(&self) -> Vec<u8> {
        cap_key(self.lease, self.model, self.opening, self.lane)
    }
    fn check(&self) -> io::Result<()> {
        let ids = [
            self.network,
            self.genesis,
            self.rules,
            self.book,
            self.parent,
            self.root,
            self.model,
            self.opening,
            self.assignment,
            self.obligation,
            self.funding,
        ];
        if ids.contains(&Hash64::default())
            || self.lease == Some(Hash64::default())
            || self.lane >= 256
            || self.max_bytes < fast_vss::listing::stock_per_lane()
            || self.max_bytes > LIMITS.max_disk_bytes
            || self.max_records < required_records()
            || self.max_records > LIMITS.max_changed_keys
            || self.fee_sompi == 0
            || self.until_daa == 0
            || self.until_ms == 0
            || self.fetch_ms == 0
            || self.handover_ms == 0
            || self.fetch_ms.checked_add(self.handover_ms).is_none_or(|t| t > self.until_ms)
            || self.replicas != 4
            || self.tolerated_faults != 1
        {
            return Err(invalid());
        }
        for ids in [self.owners, self.routes] {
            for (i, id) in ids.iter().enumerate() {
                if *id == Hash64::default() || ids[..i].contains(id) {
                    return Err(invalid());
                }
            }
        }
        Ok(())
    }
    fn keys(&self, state: &PalwChainStateV2) -> io::Result<Keys> {
        self.check()?;
        self.duty_keys(state)
    }

    // Also used after Intent::prepare has validated the envelope whose
    // final opening block is not known until acceptance.
    fn duty_keys(&self, state: &PalwChainStateV2) -> io::Result<Keys> {
        let mut keys = [[0; 2592]; 4];
        let mut bonds = Vec::with_capacity(4);
        for (i, key) in keys.iter_mut().enumerate() {
            let b = state.tb1_common_duty_keys(self.assignment, i as u8)?.ok_or_else(invalid)?;
            if b.assignment != self.assignment
                || b.seat as usize != i
                || b.network != self.network
                || b.operator != self.owners[i]
                || bonds.contains(&b.bond)
            {
                return Err(invalid());
            }
            bonds.push(b.bond);
            *key = b.signing_key;
        }
        Ok(keys)
    }
    fn grant(&self, state: &PalwChainStateV2, lease: &CycleLeaseV1) -> io::Result<()> {
        if self.lease != Some(lease.id())
            || self.network != lease.network
            || self.assignment != lease.role_assignment
            || self.until_ms < lease.coverage_until_ms
            || self.until_daa < lease.original_evidence_until_exclusive_daa
            || self.keys(state)?.map(|k| crate::palw_fast_final600::permit::owner_key_commitment(&k)) != lease.operational_keys
        {
            return Err(invalid());
        }
        Ok(())
    }
}

fn capacity(state: &PalwChainStateV2, lease: Option<Hash64>, model: Hash64, opening: Hash64, lane: u16) -> io::Result<Capacity> {
    let key = cap_key(lease, model, opening, lane);
    let c = opening::lookup(state, &key, false)?;
    if c.key() != key || c.lease != lease || c.model != model || c.opening != opening || c.lane != lane {
        return Err(invalid());
    }
    c.check()?;
    Ok(c)
}

pub(crate) fn selected_capacity(
    state: &PalwChainStateV2,
    rules: Hash64,
    model: Hash64,
    opening: Hash64,
    lane: u16,
    lease: Option<Hash64>,
    minimum: u64,
) -> io::Result<u64> {
    let c = capacity(state, lease, model, opening, lane)?;
    // Old C/O rows remain decodable evidence. A new commitment needs
    // the actual payment and the four original delivery designations.
    payment::selected(state, &c)?;
    if c.rules != rules || c.max_bytes < minimum || state.last_point().is_some_and(|p| p.daa_score >= c.until_daa) {
        return Err(invalid());
    }
    if let Some(id) = lease {
        if let Some(row) = state.fast_cycle_lease(id)? {
            c.grant(state, &row.lease)?;
        }
    }
    Ok(c.max_bytes)
}

// Scan only the capacity namespace (never packet history). Signatures are
// checked once in the installing transition, like native lease consent.
fn visit(state: &PalwChainStateV2, lease: Option<Hash64>, mut f: impl FnMut(Capacity) -> io::Result<()>) -> io::Result<()> {
    let Some(route) = &state.kernel_route else { return Ok(()) };
    let mut total = 0u64;
    for kind in [b'C', b'O'] {
        let mut prefix = [PREFIX, &[kind]].concat();
        if let Some(id) = lease {
            prefix.extend_from_slice(id.as_byte_slice())
        }
        for ((table, k), _) in route.aux.range((TABLE, prefix.clone())..) {
            if *table != TABLE || !k.starts_with(&prefix) {
                break;
            }
            let c = opening::lookup(state, k, false)?;
            c.check()?;
            total = total.checked_add(c.max_bytes).filter(|n| *n <= LIMITS.max_disk_bytes).ok_or_else(invalid)?;
            if lease.is_some() && lease != c.lease {
                return Err(invalid());
            }
            f(c)?;
        }
    }
    Ok(())
}

pub(crate) fn selected_guard(state: &PalwChainStateV2, lease: Hash64) -> io::Result<Option<Hash64>> {
    if lease == Hash64::default() {
        return Err(invalid());
    }
    let mut rules = None;
    visit(state, Some(lease), |c| {
        if rules.replace(c.rules).is_some_and(|old| old != c.rules) {
            return Err(invalid());
        }
        Ok(())
    })?;
    Ok(rules)
}

pub(crate) fn check_grant(state: &PalwChainStateV2, lease: &CycleLeaseV1) -> io::Result<()> {
    let mut found = false;
    visit(state, Some(lease.id()), |c| {
        found = true;
        c.grant(state, lease)
    })?;
    found.then_some(()).ok_or_else(invalid)
}

/// Called only after the native transition authenticates the dedicated
/// funding lot, rule profile, retrieval routes and selected opening. Never
/// consult local disk usage while validating a previously accepted block.
fn install_capacity(
    b: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    params: &Params,
    point: &PalwBlockContextV2,
    receipt: &SignedCapacity,
) -> Result<(), PalwStateV2Error> {
    let c = receipt.terms;
    let rules = params.palw_tb1_carriage.filter(|r| r.version == EDGE_MARKET_VERSION).ok_or(BAD)?;
    rules.validate().map_err(|_| BAD)?;
    if c.rules != rules.id()
        || params.listing_contract_at(point.daa_score) != Some((c.network, c.genesis, c.book))
        || point.daa_score >= c.until_daa
        || b.state.last_point().map(|p| p.block) != Some(c.parent)
        || b.state.last_point() != parent.last_point()
        || c.root != parent.state_root()
    {
        return Err(BAD);
    }
    verify(&c.keys(&b.state).map_err(|_| BAD)?, &receipt.signatures, c.id(), CAPACITY_CONTEXT).map_err(|_| BAD)?;
    check_room(&b.state, c)?;
    b.write_kernel_row_encoded_v1(TABLE, &c.key(), Some(receipt))
}

fn check_room(state: &PalwChainStateV2, c: Capacity) -> Result<(), PalwStateV2Error> {
    let mut bytes = c.max_bytes;
    let mut records = c.max_records;
    visit(state, None, |old| {
        if old.obligation == c.obligation || old.funding == c.funding || old.key() == c.key() {
            return Err(invalid());
        }
        bytes = bytes.checked_add(old.max_bytes).ok_or_else(invalid)?;
        records = records.checked_add(old.max_records).ok_or_else(invalid)?;
        if bytes > LIMITS.max_disk_bytes || records > LIMITS.max_changed_keys {
            return Err(invalid());
        }
        Ok(())
    })
    .map_err(|_| BAD)
}

fn required_records() -> u64 {
    use crate::palw_fast_final600::{EXECUTION_CYCLE_MS, PAYLOAD_EXPIRE_MS, PREPARED_CYCLES_AHEAD};
    let epochs = PAYLOAD_EXPIRE_MS.div_ceil(EXECUTION_CYCLE_MS) + PREPARED_CYCLES_AHEAD + 1;
    epochs * u64::from(fast_vss::listing::PAIRS) * 2 * (crypto::MAX_PUBLIC_RECORDS + crypto::MAX_READY_RECORDS) as u64
}

const PUBLIC: &[u8] = b"FastVss/v1/public/";
const READY: &[u8] = b"FastVss/v1/ready/";
pub const MAX_ORIGINAL_BYTES: usize = crypto::MAX_PUBLIC_PACKET_BYTES + 256;
fn packet_id(key: &[u8]) -> Hash64 {
    digest(b"MISAKA/TB1/market-source/v1", key)
}
fn original_id(raw: &[u8]) -> Hash64 {
    digest(b"MISAKA/TB1/market-original/v1", raw)
}

/// Fields are reconstructed from the selected packet, never supplied as an
/// alternative statement of the VSS assignment. The immutable grant binds
/// owners, fees, retrieval times, replicas and deadlines to every reference.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Reference {
    pub grant: Hash64,
    pub lease: Hash64,
    pub model: Hash64,
    pub opening: Hash64,
    pub lane: u16,
    pub sequence: u64,
    pub boundary: u8,
    pub round: Hash64,
    pub accepted: fast_vss::PhaseCutV1,
    pub source: Hash64,
    pub original: Hash64,
    pub length: u32,
}
wire_struct!(Reference;Hash64,Hash64,Hash64,Hash64,u16,u64,u8,Hash64,fast_vss::PhaseCutV1,Hash64,Hash64,u32);
#[derive(Clone, BorshSerialize, BorshDeserialize)]
pub struct SignedTransfer {
    pub reference: Reference,
    pub signatures: Signatures,
}

/// Selected history retains the receipt commitment. The source carrier
/// retains all four signatures, not a duplicate copy per derived index.
#[derive(Clone, BorshSerialize, BorshDeserialize)]
struct Transfer {
    reference: Reference,
    receipt: Hash64,
}
wire_struct!(Transfer;Reference,Hash64);
#[derive(Clone, Copy, Default, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct Usage {
    records: u64,
    bytes: u64,
}
wire_struct!(Usage;u64,u64);

impl Reference {
    pub fn source_id(key: &[u8]) -> Hash64 {
        packet_id(key)
    }
    pub fn id(&self) -> Hash64 {
        hash(TRANSFER_CONTEXT, self)
    }
    pub fn matches(&self, key: &[u8], raw: &[u8]) -> bool {
        raw.len() <= MAX_ORIGINAL_BYTES
            && raw.len() == self.length as usize
            && self.source == packet_id(key)
            && self.original == original_id(raw)
    }

    /// Verify the bytes after a cold read just as before the initial receipt.
    /// This also checks the selected source position, including its clock.
    pub fn selected(state: &PalwChainStateV2, c: &Capacity, key: &[u8], raw: &[u8]) -> io::Result<Self> {
        if raw.is_empty() || raw.len() > MAX_ORIGINAL_BYTES || key.len() > 128 {
            return Err(invalid());
        }
        let lease = c.lease.ok_or_else(invalid)?;
        // Refill after service-side GC requires the selected handoff
        // and its original reclamation record. Missing live packets remain
        // pending even when another branch has identical bytes.
        let reclaimed = match read(state, key) {
            Some(actual) if actual == raw => false,
            None if selected_transfer(state, lease, key, raw)? => true,
            _ => return Err(invalid()),
        };
        let signed = capacity(state, Some(lease), c.model, c.opening, c.lane)?;
        if signed != *c {
            return Err(invalid());
        }
        c.grant(state, &state.fast_cycle_lease(lease)?.ok_or_else(invalid)?.lease)?;
        let keys = fast_vss::role_keys(state, lease)?;
        let packet: fast_vss::AcceptedCyclePacketV1 = borsh::from_slice(raw)?;
        let round = if key.starts_with(PUBLIC) {
            let h = crypto::verify_public_signature(&keys, &packet.payload)?;
            let slot = h.slot;
            if key != [PUBLIC, h.round.as_byte_slice(), &[slot.phase, slot.dealer, slot.sender, slot.destination]].concat().as_slice()
            {
                return Err(invalid());
            }
            h.round
        } else if key.starts_with(READY) {
            let h = crypto::inspect_ready(&packet.payload)?;
            let round = h.round;
            if reclaimed {
                // The selected handoff commits to the original validated
                // dealer end. After GC recheck the holder signature without
                // rebuilding a transcript from unrelated live packets.
                let (message, signature) = packet.payload.split_at(crypto::READY_MESSAGE_BYTES);
                if !signatures::verify(
                    &MLDSA87VerificationKey::new(keys[usize::from(h.holder)]),
                    signature,
                    message,
                    crypto::READY_CONTEXT,
                ) {
                    return Err(invalid());
                }
            } else {
                let ends = state.fast_vss_dealer_ends(round)?.ok_or_else(invalid)?;
                crypto::verify_ready(&keys, &packet.payload, round, &ends, packet.accepted.blue_score)?;
            }
            if key != [READY, round.as_byte_slice(), &[h.dealer, h.holder]].concat().as_slice() {
                return Err(invalid());
            }
            round
        } else {
            return Err(invalid());
        };
        let (cycle, purpose) = state.fast_vss_round(round)?.ok_or_else(invalid)?;
        let pair = cycle.plan.listing_pair().ok_or_else(invalid)?;
        let boundary = ((pair % fast_vss::listing::PAIRS) * 2) as u8 + purpose;
        let expiry = cycle
            .profile
            .cycle_start(cycle.plan.cycle_sequence)
            .map_err(|_| invalid())?
            .checked_add(crate::palw_fast_final600::PAYLOAD_EXPIRE_MS)
            .ok_or_else(invalid)?;
        if cycle.reclaimed_at.is_some() != reclaimed
            || cycle.plan.lease != lease
            || cycle.id() != packet.cycle
            || packet.purpose != purpose
            || pair / fast_vss::listing::PAIRS != c.lane
            || packet.accepted.daa_score >= c.until_daa
            || packet.accepted.clock_ms >= c.until_ms
            || expiry > c.until_ms
        {
            return Err(invalid());
        }
        let row = Self {
            grant: c.id(),
            lease,
            model: c.model,
            opening: c.opening,
            lane: c.lane,
            sequence: cycle.plan.cycle_sequence,
            boundary,
            round,
            accepted: packet.accepted,
            source: packet_id(key),
            original: original_id(raw),
            length: u32::try_from(raw.len()).map_err(|_| invalid())?,
        };
        if !selected_transfer(state, lease, key, raw)? {
            super::batch::venue::supply::check_evidence_scope(state, c.model, c.opening, c.lane, lease, row.sequence)?;
        } else if selected_record(state, lease, key)?.is_none_or(|record| record.reference != row) {
            return Err(invalid());
        }
        Ok(row)
    }
}

fn selected_record(state: &PalwChainStateV2, lease: Hash64, key: &[u8]) -> io::Result<Option<Transfer>> {
    let index = index(b'T', Some(lease), packet_id(key));
    read(state, &index).map(borsh::from_slice).transpose()
}

pub(crate) fn selected_transfer(state: &PalwChainStateV2, lease: Hash64, key: &[u8], raw: &[u8]) -> io::Result<bool> {
    if !key.starts_with(PUBLIC) && !key.starts_with(READY) {
        return Ok(false);
    }
    let Some(record) = selected_record(state, lease, key)? else { return Ok(false) };
    let r = record.reference;
    if record.receipt == Hash64::default()
        || r.lease != lease
        || !r.matches(key, raw)
        || r.grant != capacity(state, Some(lease), r.model, r.opening, r.lane)?.id()
    {
        return Err(invalid());
    }
    Ok(true)
}

pub(in crate::palw_state_v2) fn install_transfer(
    b: &mut TransitionBuilder<'_>,
    key: &[u8],
    signed: &SignedTransfer,
) -> Result<(), PalwStateV2Error> {
    let r = signed.reference;
    if key.len() > 128 {
        return Err(BAD);
    }
    let raw = read(&b.state, key).filter(|v| v.len() <= MAX_ORIGINAL_BYTES).ok_or(BAD)?.to_vec();
    let c = capacity(&b.state, Some(r.lease), r.model, r.opening, r.lane).map_err(|_| BAD)?;
    if b.extras.tb1_edge_rules.is_none_or(|v| v.version != EDGE_MARKET_VERSION || v.id() != c.rules)
        || Reference::selected(&b.state, &c, key, &raw).map_err(|_| BAD)? != r
    {
        return Err(BAD);
    }
    verify(&c.keys(&b.state).map_err(|_| BAD)?, &signed.signatures, r.id(), TRANSFER_CONTEXT).map_err(|_| BAD)?;
    if selected_transfer(&b.state, r.lease, key, &raw).map_err(|_| BAD)? {
        return Ok(());
    }
    batch::write_verified(b, &c, hash(TRANSFER_CONTEXT, signed), vec![(key.to_vec(), raw, r)])
}

pub(crate) fn scan<R: io::Read>(k: &[u8], r: &mut NativeWireReaderV1<R>) -> Option<io::Result<NativeWireShapeV1>> {
    let suffix = k.strip_prefix(PREFIX)?;
    if suffix.len() != 129 {
        return Some(Err(invalid()));
    }
    Some(match suffix[0] {
        b'C' => SignedCapacity::scan_native_wire_v1(r),
        b'O' => opening::Bound::scan_native_wire_v1(r),
        b'P' => payment::Receipt::scan_native_wire_v1(r),
        b'T' => Transfer::scan_native_wire_v1(r),
        b'U' => Usage::scan_native_wire_v1(r),
        _ => Err(invalid()),
    })
}

/// Validate authenticated snapshot indexes, including reservations whose
/// lane was later reused. Do not infer receipt validity from a local copy.
/// Selected block validation verifies each signed handoff before writing
/// the transfer digest. An unauthenticated snapshot is never an input.
pub(crate) fn check_snapshot(state: &PalwChainStateV2, expected: Option<(Hash64, Hash64, Hash64)>) -> Result<(), PalwStateV2Error> {
    use std::collections::{BTreeMap, BTreeSet};
    let Some(route) = &state.kernel_route else { return Ok(()) };
    let mut grants = BTreeMap::new();
    let mut obligations = BTreeSet::new();
    let mut funding = BTreeSet::new();
    let mut spent = BTreeSet::new();
    let mut slots = 0u64;
    visit(state, None, |c| {
        if expected != Some((c.network, c.genesis, c.book)) || !obligations.insert(c.obligation) || !funding.insert(c.funding) {
            return Err(invalid());
        }
        if opening::lookup(state, &c.key(), true)? != c {
            return Err(invalid());
        }
        slots = slots.checked_add(c.max_records).filter(|n| *n <= LIMITS.max_changed_keys).ok_or_else(invalid)?;
        if let Some(lease) = c.lease {
            if let Some(row) = state.fast_cycle_lease(lease)? {
                c.grant(state, &row.lease)?
            }
            if grants.insert(c.id(), (c, Usage::default())).is_some() {
                return Err(invalid());
            }
        }
        Ok(())
    })
    .map_err(|_| BAD)?;
    // At most max_disk_bytes / stock_per_lane() grants. Transfer records
    // sort before their usage rows. Stream without allocating a packet map.
    for ((table, k), v) in route.aux.range((TABLE, PREFIX.to_vec())..) {
        if *table != TABLE || !k.starts_with(PREFIX) {
            break;
        }
        match k.get(PREFIX.len()) {
            Some(b'C' | b'O') => continue,
            Some(b'P') => payment::restore(state, k, v, None, &mut spent)?,
            Some(b'T') => {
                let transfer: Transfer = borsh::from_slice(v).map_err(|_| BAD)?;
                let r = transfer.reference;
                let (c, used) = grants.get_mut(&r.grant).ok_or(BAD)?;
                if transfer.receipt == Hash64::default()
                    || r.source == Hash64::default()
                    || r.original == Hash64::default()
                    || r.length == 0
                    || r.length as usize > MAX_ORIGINAL_BYTES
                    || r.accepted.daa_score >= c.until_daa
                    || r.accepted.clock_ms >= c.until_ms
                    || c.lease != Some(r.lease)
                    || c.opening != r.opening
                    || c.model != r.model
                    || c.lane != r.lane
                    || *k != index(b'T', c.lease, r.source)
                {
                    return Err(BAD);
                }
                let (cycle, purpose) = state.fast_vss_round(r.round).map_err(|_| BAD)?.ok_or(BAD)?;
                let pair = cycle.plan.listing_pair().ok_or(BAD)?;
                if cycle.plan.lease != r.lease
                    || cycle.plan.cycle_sequence != r.sequence
                    || pair / fast_vss::listing::PAIRS != c.lane
                    || (pair % fast_vss::listing::PAIRS) * 2 + u16::from(purpose) != u16::from(r.boundary)
                {
                    return Err(BAD);
                }
                used.add(c, u64::from(r.length) + (k.len() + v.len()) as u64)?;
            }
            Some(b'U') => {
                let id = Hash64::from_bytes(k.get(PREFIX.len() + 65..).ok_or(BAD)?.try_into().map_err(|_| BAD)?);
                let (c, used) = grants.remove(&id).ok_or(BAD)?;
                if used.records == 0 || index(b'U', c.lease, id) != *k || borsh::from_slice::<Usage>(v).map_err(|_| BAD)? != used {
                    return Err(BAD);
                }
            }
            _ => return Err(BAD),
        }
    }
    if grants.values().any(|(_, used)| used.records != 0) {
        return Err(BAD);
    }
    Ok(())
}

impl Usage {
    fn add(&mut self, c: &Capacity, extent: u64) -> Result<(), PalwStateV2Error> {
        self.bytes = self.bytes.checked_add(extent).filter(|n| *n <= c.max_bytes).ok_or(BAD)?;
        self.records = self.records.checked_add(1).filter(|n| *n <= c.max_records).ok_or(BAD)?;
        Ok(())
    }
}

/// Redo destination or undo source. Validate the changed keys only. A
/// capacity or receipt is immutable. Usage is advanced in the same delta
/// immediately before the corresponding first selected transfer.
pub(crate) fn check_replay(
    state: &PalwChainStateV2,
    changes: &[crate::palw_state_v2::PalwDeltaEntryV2],
) -> Result<(), PalwStateV2Error> {
    use crate::palw_state_v2::PalwDeltaEntryV2;
    let mut pending = None;
    let mut openings = opening::Replay::default();
    let mut previous_grant = None;
    let mut spent = std::collections::BTreeSet::new();
    let mut latest = std::collections::BTreeMap::new();
    for change in changes {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = change else { continue };
        let prior = previous_grant.take();
        let Some(suffix) = k.strip_prefix(PREFIX) else { continue };
        let raw = new.as_deref().ok_or(BAD)?;
        if suffix.len() != 129 {
            return Err(BAD);
        }
        match suffix[0] {
            b'C' | b'O' if old.is_none() && pending.is_none() => {
                let c = opening::lookup(state, k, true).map_err(|_| BAD)?;
                if read(state, k) != Some(raw) {
                    return Err(BAD);
                }
                previous_grant = Some(c.id());
                if suffix[0] == b'O' {
                    openings.add(state, c)?;
                }
            }
            b'P' if old.is_none() && pending.is_none() => payment::restore(state, k, raw, Some(prior.ok_or(BAD)?), &mut spent)?,
            b'U' if pending.is_none() => {
                let before = old.as_deref().map(borsh::from_slice::<Usage>).transpose().map_err(|_| BAD)?.unwrap_or_default();
                let after = borsh::from_slice::<Usage>(raw).map_err(|_| BAD)?;
                if latest.insert(k, raw).is_some_and(|previous| Some(previous) != old.as_deref()) {
                    return Err(BAD);
                }
                pending = Some((k, before, after));
            }
            b'T' if old.is_none() => {
                let (usage, mut before, after) = pending.take().ok_or(BAD)?;
                let record: Transfer = borsh::from_slice(raw).map_err(|_| BAD)?;
                let r = record.reference;
                let c = capacity(state, Some(r.lease), r.model, r.opening, r.lane).map_err(|_| BAD)?;
                if read(state, k) != Some(raw)
                    || record.receipt == Hash64::default()
                    || r.grant != c.id()
                    || *k != index(b'T', c.lease, r.source)
                    || *usage != index(b'U', c.lease, r.grant)
                    || r.length == 0
                    || r.length as usize > MAX_ORIGINAL_BYTES
                {
                    return Err(BAD);
                }
                before.add(&c, u64::from(r.length) + (k.len() + raw.len()) as u64)?;
                if before != after {
                    return Err(BAD);
                }
            }
            _ => return Err(BAD),
        }
    }
    openings.finish(state, changes)?;
    if pending.is_some() || latest.into_iter().any(|(k, v)| read(state, k) != Some(v)) {
        return Err(BAD);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use libcrux_ml_dsa::ml_dsa_87;
    pub(super) fn h(n: u8) -> Hash64 {
        Hash64::from_bytes([n; 64])
    }
    pub(super) fn terms() -> Capacity {
        Capacity {
            network: h(1),
            genesis: h(2),
            rules: h(3),
            book: h(4),
            parent: h(5),
            root: h(6),
            model: h(7),
            opening: h(8),
            lane: 0,
            lease: Some(h(9)),
            assignment: h(10),
            owners: [h(11), h(12), h(13), h(14)],
            routes: [h(15), h(16), h(17), h(18)],
            obligation: h(19),
            funding: h(20),
            fee_sompi: 1,
            max_bytes: fast_vss::listing::stock_per_lane(),
            max_records: required_records(),
            until_daa: 1_000,
            until_ms: 32_000_000,
            fetch_ms: 2_000,
            handover_ms: 3_000,
            replicas: 4,
            tolerated_faults: 1,
        }
    }

    #[test]
    fn missing_selected_evidence_never_frees_service_stock() {
        let c = terms();
        let state = PalwChainStateV2::genesis();
        assert_eq!(selected_guard(&state, h(9)).unwrap(), None);
        for lease in [None, c.lease] {
            assert!(selected_capacity(&state, c.rules, c.model, c.opening, 0, lease, 1).is_err())
        }
        assert!(!selected_transfer(&state, h(9), PUBLIC, b"unsigned").unwrap());
        assert!(Reference::selected(&state, &c, PUBLIC, b"unsigned").is_err());
    }

    #[test]
    fn replay_rejects_standalone_credit_or_unauthorized_release() {
        use crate::palw_state_v2::PalwDeltaEntryV2;
        let state = PalwChainStateV2::genesis();
        check_snapshot(&state, None).unwrap();
        check_replay(&state, &[]).unwrap();
        let credit = PalwDeltaEntryV2::KernelRouteRow {
            table: TABLE,
            key: index(b'U', Some(h(9)), h(12)),
            old: None,
            new: Some(borsh::to_vec(&Usage { bytes: 30, records: 1 }).unwrap()),
        };
        let release = PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: terms().key(), old: Some(vec![1]), new: None };
        assert!(check_replay(&state, &[credit]).is_err());
        assert!(check_replay(&state, &[release]).is_err());
    }

    #[test]
    fn evidence_covers_39_epochs_and_disjoint_replicas() {
        let c = terms();
        c.check().unwrap();
        assert_eq!(c.max_records, 39 * 5 * 2 * 96);
        for bad in [
            Capacity { max_records: c.max_records - 1, ..c },
            Capacity { max_bytes: c.max_bytes - 1, ..c },
            Capacity { owners: [h(1); 4], ..c },
            Capacity { routes: [h(2); 4], ..c },
            Capacity { fetch_ms: u64::MAX, ..c },
            Capacity { replicas: 3, ..c },
            Capacity { fee_sompi: 0, ..c },
        ] {
            assert!(bad.check().is_err())
        }
        assert_ne!(c.key(), Capacity { opening: h(26), ..c }.key());
        assert_ne!(c.key(), Capacity { lease: None, ..c }.key());
    }

    #[test]
    fn replica_signatures_bind_root_contract_and_deadlines() {
        let c = terms();
        let actors: [_; 4] = std::array::from_fn(|i| ml_dsa_87::generate_key_pair([i as u8 + 121; 32]));
        let keys: Keys = std::array::from_fn(|i| actors[i].verification_key.as_slice().try_into().unwrap());
        let signatures: Signatures = std::array::from_fn(|i| {
            ml_dsa_87::sign(&actors[i].signing_key, c.id().as_byte_slice(), CAPACITY_CONTEXT, [0; 32])
                .unwrap()
                .as_slice()
                .try_into()
                .unwrap()
        });
        verify(&keys, &signatures, c.id(), CAPACITY_CONTEXT).unwrap();
        for bad in [Capacity { root: h(34), ..c }, Capacity { until_ms: c.until_ms - 1, ..c }, Capacity { lane: 1, ..c }] {
            assert!(verify(&keys, &signatures, bad.id(), CAPACITY_CONTEXT).is_err())
        }
        assert!(verify(&keys, &signatures, c.id(), TRANSFER_CONTEXT).is_err());
        let mut repeated = keys;
        repeated[3] = keys[0];
        assert!(verify(&repeated, &signatures, c.id(), CAPACITY_CONTEXT).is_err());
        let raw = borsh::to_vec(&SignedCapacity { terms: c, signatures }).unwrap();
        let mut reader = NativeWireReaderV1::new(raw.as_slice(), raw.len() as u64);
        scan(&c.key(), &mut reader).unwrap().unwrap();
        assert_eq!(reader.remaining(), 0);
        let mut short = NativeWireReaderV1::new(&raw[..raw.len() - 1], raw.len() as u64 - 1);
        assert!(scan(&c.key(), &mut short).unwrap().is_err());
    }
}
