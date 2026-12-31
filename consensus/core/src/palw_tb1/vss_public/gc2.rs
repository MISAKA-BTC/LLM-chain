//! Selected GC2 VSS phases, bounded in the original signed DAA windows.
//! The native owner first authenticates the grant and funding reservation.
//! This reader opens their public history; it cannot enroll a dealer or
//! replace a missing receipt with a body entry or a caller-provided cut.
use super::{PublicRoster, PublicTranscript, decode_frame};
use crate::{
    Hash64,
    api::ConsensusApi,
    palw_gc2::profile::HistoryLimits,
    palw_native_resource_v1::{
        NativeCoverageV1, NativeDecodeErrorV1, NativeDemandLeaseV1, btree_node_envelope_bytes_v1, reserve_native_pending_requests_v1,
    },
    palw_state_v2::{gc2_dealer_funding::FundingTerms, gc2_dealer_reader::DealerGrant},
    palw_tb1::{
        Tb1Field, Tb1PolynomialError,
        bootstrap::Tb1BootstrapPlan,
        qualification::{Tb1DealerEnd, Tb1PreparationCut, Tb1Qualification, Tb1Ready, Tb1Roster, Tb1VssEnd},
        ready_carrier::{self, READY_MESSAGE_BYTES},
    },
};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use std::io;

pub type Gc2VssError = NativeDecodeErrorV1<io::Error>;
type Result<T> = std::result::Result<T, Gc2VssError>;

/// Local history/read budgets and the original adopted acceptance bounds.
/// Local exhaustion defers work; it does not invalidate an otherwise valid
/// grant, signed packet, or block. Never shrink the adopted profile bounds
/// to a remaining local budget: those two failures have different meanings.
#[derive(Clone, Copy, Debug)]
pub struct Gc2VssLimits {
    pub max_blocks: usize,
    pub max_records: usize,
    pub acceptance: HistoryLimits,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Gc2VssStage {
    Complaint,
    Reveal,
    Consistent,
    Ready,
    Qualified,
}
impl Gc2VssStage {
    /// A public sender may resume only inside an original signed phase, after
    /// private exchange and every earlier deadline have actually closed.
    pub fn public_at(grant: &DealerGrant, funding: &FundingTerms, blue: u64, daa: u64) -> Option<Self> {
        if blue < grant.exchange_until_blue || daa >= grant.round.release_from_daa {
            return None;
        }
        [Self::Complaint, Self::Reveal, Self::Consistent, Self::Ready].into_iter().enumerate().find_map(|(i, stage)| {
            let window = funding.stages[i];
            ((window.earliest_daa..=window.deadline_daa).contains(&daa) && (i == 0 || daa > funding.stages[i - 1].deadline_daa))
                .then_some(stage)
        })
    }
    fn index(self) -> usize {
        match self {
            Self::Complaint => 0,
            Self::Reveal => 1,
            Self::Consistent => 2,
            Self::Ready => 3,
            Self::Qualified => 4,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Point {
    hash: Hash64,
    blue: u64,
    daa: u64,
}
impl Point {
    fn position(self, phase: u32) -> Result<u64> {
        crate::palw_tb1::publication::position(self.daa, self.blue, phase).map_err(Gc2VssError::Decode)
    }
}

struct OwnedReady {
    dealer: usize,
    holder: usize,
    end: Tb1VssEnd,
    signature: [u8; crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN],
    position: u64,
}

/// An owned opening of a bounded native acceptance history. No Deserialize or
/// constructor from a list of unverified public messages is provided.
pub struct Gc2VssHistory {
    parent: Hash64,
    stage: Gc2VssStage,
    round: [u8; 64],
    resources: [u8; 64],
    keys: [MLDSA87VerificationKey; 4],
    coordinates: [Tb1Field; 4],
    cuts: [Point; 5],
    event_cuts: bool,
    pub(in crate::palw_tb1) transcripts: [PublicTranscript; 4],
    ready: Vec<OwnedReady>,
    _lease: Option<NativeDemandLeaseV1>,
}

fn invalid(reason: &'static str) -> Gc2VssError {
    Gc2VssError::Decode(io::Error::new(io::ErrorKind::InvalidData, reason))
}
fn pending(reason: &'static str) -> Gc2VssError {
    Gc2VssError::Decode(io::Error::new(io::ErrorKind::WouldBlock, reason))
}
fn resource(reason: &str) -> Gc2VssError {
    Gc2VssError::Resource(NativeCoverageV1::unsupported::<Gc2VssHistory>("GC2 VSS history", reason))
}

/// Reserve all simultaneously retained paths, fixed four-seat transcripts,
/// Ready signatures and the qualification's temporary rows before allocating.
fn workspace(limits: Gc2VssLimits, indexed: bool) -> Result<Option<NativeDemandLeaseV1>> {
    let a = |count: usize, width: usize| count.checked_mul(width);
    let transcripts = a(4 * 12, btree_node_envelope_bytes_v1::<(usize, usize), (Tb1Field, Tb1Field)>())
        .and_then(|n| n.checked_add(a(4 * 4, btree_node_envelope_bytes_v1::<usize, Vec<Tb1Field>>())?))
        .and_then(|n| n.checked_add(a(4 * 4 * 4, size_of::<Tb1Field>())?))
        .and_then(|n| n.checked_add(a(4 * 4, btree_node_envelope_bytes_v1::<usize, ()>())?));
    let bytes = transcripts
        .and_then(|n| n.checked_add(a(limits.max_blocks, size_of::<Point>())?))
        .and_then(|n| {
            if indexed {
                n.checked_add(a(
                    usize::from(crate::palw_gc2::shared_court_schedule::UNIT_LIMIT),
                    size_of::<(crate::palw_state_v2::gc2_dealer_publication::Gc2StagePayment, bool)>(),
                )?)
            } else {
                Some(n)
            }
        })
        .and_then(|n| n.checked_add(a(16, size_of::<OwnedReady>() + size_of::<Tb1Ready<'static>>())?))
        .and_then(|n| n.checked_add(a(16, btree_node_envelope_bytes_v1::<(usize, usize), ()>())?))
        .and_then(|n| n.checked_add(a(4, size_of::<usize>())?))
        .ok_or_else(|| resource("GC2 VSS workspace size overflow"))?;
    reserve_native_pending_requests_v1(bytes as u64).map_err(Gc2VssError::Resource)
}

fn read_point(native: &dyn ConsensusApi, hash: Hash64) -> Result<Point> {
    let header = native.get_header(hash).map_err(|why| resource(&format!("GC2 semantic header unavailable: {why}")))?;
    if header.hash != hash || crate::hashing::header::hash(&header) != hash {
        return Err(invalid("GC2 VSS header commitment differs"));
    }
    Ok(Point { hash, daa: header.daa_score, blue: header.blue_score })
}

fn acceptance_phase(funding: &FundingTerms, cuts: &[Point; 5], through: usize, blue: u64, daa: u64) -> Option<usize> {
    (0..through).find(|&phase| {
        let window = funding.stages[phase];
        (window.earliest_daa..=window.deadline_daa).contains(&daa) && blue > cuts[phase].blue
    })
}

fn validate_terms(grant: &DealerGrant, funding: &FundingTerms, event_calendar: bool) -> Result<()> {
    if grant.round.authorization == Hash64::default()
        || grant.round.authorization != grant.authorization_id().map_err(Gc2VssError::Decode)?
        || funding.grant != grant.round.authorization
        || funding.reservation != grant.reserved_capacity
        || funding.reservation != funding.reservation_id(grant.round.genesis, grant.round.slot).map_err(Gc2VssError::Decode)?
        || grant.exchange_from_blue >= grant.exchange_until_blue
        || grant.exchange_until_blue >= grant.round.close_blue_score
        || grant.round.release_from_daa >= grant.round.deadline_exclusive_daa
    {
        return Err(invalid("GC2 VSS grant differs from the original funded assignment"));
    }
    for (i, window) in funding.stages[..4].iter().enumerate() {
        if window.earliest_daa > window.deadline_daa
            || window.deadline_daa >= grant.round.release_from_daa
            || !event_calendar && i > 0 && window.deadline_daa <= funding.stages[i - 1].deadline_daa
        {
            return Err(invalid("GC2 VSS phases have no ordered room within the signed deadlines"));
        }
    }
    Ok(())
}

impl Gc2VssHistory {
    /// Read only accepted lifecycle transactions. The first semantic crossing
    /// closes each original DAA deadline, including repeated or skipped DAA
    /// values. A later arrival never slides that cut or extends the contract.
    pub fn read(
        native: &dyn ConsensusApi,
        parent: Hash64,
        grant: &DealerGrant,
        funding: &FundingTerms,
        stage: Gc2VssStage,
        limits: Gc2VssLimits,
    ) -> Result<Self> {
        Self::read_with_events(native, parent, grant, funding, stage, limits, None)
    }

    pub(crate) fn read_with_events(
        native: &dyn ConsensusApi,
        parent: Hash64,
        grant: &DealerGrant,
        funding: &FundingTerms,
        stage: Gc2VssStage,
        limits: Gc2VssLimits,
        events: Option<&crate::palw_state_v2::gc2_dealer_lifecycle::event_stages::Gc2EventStageState>,
    ) -> Result<Self> {
        validate_terms(grant, funding, events.is_some())?;
        if limits.max_blocks < 2 || limits.max_records == 0 {
            return Err(resource("GC2 VSS local read budget unavailable"));
        }
        let at = read_point(native, parent)?;
        let through = stage.index();
        if through < 4 {
            let window = funding.stages[through];
            if at.daa > window.deadline_daa {
                return Err(Gc2VssError::Decode(io::Error::new(io::ErrorKind::TimedOut, "GC2 VSS original stage deadline elapsed")));
            }
            if at.daa < window.earliest_daa
                || events.is_none() && through > 0 && at.daa <= funding.stages[through - 1].deadline_daa
                || at.blue < grant.exchange_until_blue
            {
                return Err(pending("GC2 VSS preceding phase has not closed"));
            }
        } else if events.is_none() && at.daa <= funding.stages[3].deadline_daa {
            return Err(pending("GC2 Ready acceptance window is still open"));
        }
        // PLAN6 always obtains its exact funding cursor from the native owner.
        // Event records request that checked path; they do not authorize a
        // cursor, which the native visitor verifies against selected state.
        let indexed = events.is_some()
            || (cfg!(feature = "private-integration-config")
                && crate::palw_gc2::shared_court_schedule::is_shared_id(funding.capacity_policy));
        if events.is_some() && !indexed {
            return Err(invalid("event VSS requires the authenticated payment index"));
        }
        let lease = workspace(limits, indexed)?;
        let keys = grant.holder_verification_keys();
        let coordinates = Tb1BootstrapPlan::coordinates();
        let roster = Tb1Roster { coordinates: &coordinates, holder_keys: &keys, f: 1 };
        if roster.root().map_err(|_| invalid("invalid GC2 VSS roster"))? != grant.round.roster_root.as_bytes() {
            return Err(invalid("GC2 VSS keys differ from the funded roster"));
        }
        let mut path = Vec::new();
        path.try_reserve_exact(limits.max_blocks).map_err(|_| resource("GC2 VSS path allocation unavailable"))?;
        let mut ready = Vec::new();
        ready.try_reserve_exact(16).map_err(|_| resource("GC2 Ready allocation unavailable"))?;
        let mut history = Self {
            parent,
            stage,
            round: grant.round.round_ref().map_err(Gc2VssError::Decode)?.as_bytes(),
            resources: grant.reserved_capacity.as_bytes(),
            keys,
            coordinates,
            cuts: [Point::default(); 5],
            event_cuts: events.is_some(),
            transcripts: Default::default(),
            ready,
            _lease: lease,
        };
        // The state owner supplies selected phase terminal records. Check the actual
        // header on this branch; a plan edge alone cannot close a VSS phase.
        if let Some(events) = events {
            for (i, entry) in events.closed.iter().take(through).enumerate() {
                let cut = entry.ok_or_else(|| pending("GC2 preceding VSS stage has no accepted terminal"))?;
                if cut.block == Hash64::default() || cut.blue_score > at.blue || cut.daa_score > at.daa {
                    return Err(invalid("GC2 VSS terminal is outside the selected read point"));
                }
                history.cuts[i + 1] = Point { hash: cut.block, blue: cut.blue_score, daa: cut.daa_score };
            }
        }
        let mut remaining = limits.max_records;
        // The selected paid cursor is an exhaustive index for this exact signed PLAN3.
        // The accepting block may differ from the source, including delayed mergeset entries.
        let mut locations = Vec::new();
        if indexed {
            let cap = usize::from(crate::palw_gc2::shared_court_schedule::UNIT_LIMIT);
            locations.try_reserve_exact(cap).map_err(|_| resource("GC2 VSS payment index allocation unavailable"))?;
            remaining = remaining.checked_sub(3).ok_or_else(|| resource("GC2 VSS paid cursor exceeds local record budget"))?;
            let mut indexed_rows = 0usize;
            native
                .palw_gc2_visit_shared_vss_payments(parent, grant.round.slot, funding, &mut |paid| {
                    indexed_rows += 1;
                    if indexed_rows > cap {
                        return Err(io::Error::new(io::ErrorKind::InvalidData, "too many original VSS payments"));
                    }
                    remaining = remaining
                        .checked_sub(2)
                        .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "GC2 VSS paid records exceed local budget"))?;
                    let acceptance = paid.accepted_at();
                    let phase = paid.stage();
                    if acceptance.blue_score > at.blue || acceptance.daa_score > at.daa {
                        return Err(io::Error::new(io::ErrorKind::InvalidData, "VSS payment is later than the selected state"));
                    }
                    // A paid action of the current public phase authenticates a location;
                    // it never contributes to that phase's still-open transcript below.
                    if (phase <= through || through == 4) && acceptance.blue_score >= grant.exchange_until_blue {
                        locations.push((paid, false));
                    }
                    Ok(())
                })
                .map_err(Gc2VssError::Decode)?;
        }
        let mut current = at;
        let mut reads = 1usize;
        loop {
            path.push(current);
            if reads >= limits.max_blocks {
                return Err(resource("GC2 VSS semantic walk exceeds local block budget"));
            }
            // A native PAID row is written at the actual accepting block in the
            // selected parent's rooted funding cursor. Never navigate to its mergeset source.
            // Keep the next relevant acceptance in the walk; do not jump across a cut.
            if indexed {
                let next = locations
                    .iter()
                    .map(|(paid, _)| paid.accepted_at())
                    .filter(|accepted| accepted.blue_score < current.blue)
                    .max_by_key(|accepted| accepted.blue_score);
                if let Some(target) = next
                    && target.blue_score.saturating_add(1) < current.blue
                    && target.daa_score <= current.daa
                    && (0..through).all(|i| {
                        if events.is_some() {
                            let cut = history.cuts[i + 1].blue;
                            !(target.blue_score < cut && cut < current.blue)
                        } else {
                            let end = funding.stages[i].deadline_daa;
                            (current.daa > end) == (target.daa_score > end)
                        }
                    })
                {
                    // Both points are on/after the private Blue cut, even when Blue jumps.
                    // Monotone DAA implies equal threshold predicates throughout an interval
                    // with two proven endpoints. All threshold crossings still use actual
                    // adjacent authenticated SecurityParents in the loop below.
                    let target_header = read_point(native, target.block)?;
                    reads += 1;
                    if (target_header.blue, target_header.daa) != (target.blue_score, target.daa_score) {
                        return Err(invalid("indexed accepting block differs from its hashed header"));
                    }
                    current = target_header;
                    continue;
                }
            }
            let predecessor = native
                .get_selected_parent_hash(current.hash)
                .map_err(|why| resource(&format!("GC2 semantic predecessor unavailable: {why}")))?;
            let prior = read_point(native, predecessor)?;
            reads += 1;
            if prior.hash == current.hash || prior.blue >= current.blue || prior.daa > current.daa {
                return Err(invalid("GC2 VSS semantic history is not ordered"));
            }
            for i in 0..through {
                if events.is_none() && current.daa > funding.stages[i].deadline_daa && prior.daa <= funding.stages[i].deadline_daa {
                    history.cuts[i + 1] = current;
                }
            }
            if current.blue >= grant.exchange_until_blue && prior.blue < grant.exchange_until_blue {
                history.cuts[0] = current;
                break;
            }
            if prior.blue < grant.exchange_until_blue {
                return Err(resource("GC2 VSS exchange boundary is unavailable"));
            }
            current = prior;
        }
        if history.cuts[..=through].iter().any(|cut| cut.hash == Hash64::default()) {
            return Err(resource("GC2 VSS original phase cut is unavailable"));
        }
        if events.is_some()
            && history.cuts[1..1 + through].iter().any(|cut| {
                path.binary_search_by(|header| cut.blue.cmp(&header.blue))
                    .ok()
                    .is_none_or(|i| (path[i].hash, path[i].daa) != (cut.hash, cut.daa))
            })
        {
            return Err(invalid("GC2 VSS terminal differs from the bounded selected history"));
        }
        for pair in history.cuts[..=through].windows(2) {
            if pair[0].position(3)? >= pair[1].position(0)? {
                return Err(invalid("GC2 VSS signed phases do not leave an ordered public cut"));
            }
        }
        for point in path.into_iter().rev() {
            if indexed && !locations.iter().any(|(p, _)| p.accepted_at().block == point.hash) {
                continue;
            }
            let phase = if events.is_some() {
                (0..through).find(|&i| {
                    point.blue > history.cuts[i].blue
                        && point.blue <= history.cuts[i + 1].blue
                        && point.daa <= funding.stages[i].deadline_daa
                })
            } else {
                acceptance_phase(funding, &history.cuts, through, point.blue, point.daa)
            };
            if !indexed && phase.is_none() {
                continue;
            }
            visit_accepted(native, point.hash, limits.acceptance, &mut remaining, indexed, |(source, transaction)| {
                let tx = transaction.id();
                let payload = transaction.payload.as_slice();
                let scoped = |phase: usize| {
                    if phase < 3 {
                        payload.starts_with(b"TB1VSP01") && payload.get(8..72) == Some(history.round.as_slice())
                    } else {
                        payload.starts_with(b"TB1RDY01") && payload.get(12..76) == Some(history.round.as_slice())
                    }
                };
                let paid_at = |stage: usize| {
                    native
                        .palw_gc2_paid_vss_action_v1(
                            parent,
                            point.hash,
                            source,
                            tx,
                            grant.round.slot,
                            funding.reservation,
                            stage as u8,
                        )
                        .map_err(Gc2VssError::Decode)
                };
                if indexed
                    && let Some((paid, found)) =
                        locations.iter_mut().find(|(p, _)| p.accepted_at().block == point.hash && p.transaction_id() == tx)
                {
                    let acceptance = paid.accepted_at();
                    if *found
                        || acceptance.daa_score != point.daa
                        || acceptance.blue_score != point.blue
                        || paid.source_block() != source
                        || paid.signed_transaction_hash() != crate::hashing::tx::hash(transaction)
                        || (paid.stage() < 4 && (!scoped(paid.stage()) || !paid_at(paid.stage())?))
                    {
                        return Err(invalid("indexed VSS payment differs from selected acceptance or its signed source body"));
                    }
                    // PREP/Close/consent/release/CERT are navigation only. Their immutable
                    // paid event and original slot were verified by the same native cursor.
                    if events.is_some() && paid.stage() < through && phase != Some(paid.stage()) {
                        return Err(invalid("GC2 VSS payment falls outside its original event phase"));
                    }
                    *found = true;
                    return if phase == Some(paid.stage()) { history.apply_payload(paid.stage(), point, payload) } else { Ok(()) };
                }
                if let Some(phase) = phase
                    && scoped(phase)
                    && paid_at(phase)?
                {
                    if indexed {
                        return Err(invalid("qualified VSS action is absent from the selected paid index"));
                    }
                    history.apply_payload(phase, point, payload)?;
                }
                Ok(())
            })?;
        }
        if locations.iter().any(|(_, found)| !found) {
            return Err(invalid("indexed VSS payment has no matching selected acceptance and source body"));
        }
        if let Some(lease) = &mut history._lease {
            lease.materialized_v1();
        }
        Ok(history)
    }

    pub fn parent(&self) -> Hash64 {
        self.parent
    }
    pub fn stage(&self) -> Gc2VssStage {
        self.stage
    }
    pub fn round_ref(&self) -> [u8; 64] {
        self.round
    }
    pub fn preceding_cut(&self) -> Hash64 {
        self.cuts[self.stage.index().min(3)].hash
    }
    pub fn qualified_cut(&self) -> Option<Hash64> {
        (self.stage == Gc2VssStage::Qualified).then_some(self.cuts[4].hash)
    }
    pub(in crate::palw_tb1) fn cuts(&self) -> [Hash64; 4] {
        std::array::from_fn(|i| self.cuts[i].hash)
    }
    pub(in crate::palw_tb1) fn end_position(&self) -> Result<u64> {
        self.cuts[3].position(3)
    }
    pub(in crate::palw_tb1) fn matches(&self, round: &[u8; 64], roster: Tb1Roster<'_>) -> bool {
        round == &self.round && roster.root().ok() == self.roster().root().ok()
    }
    fn roster(&self) -> Tb1Roster<'_> {
        Tb1Roster { coordinates: &self.coordinates, holder_keys: &self.keys, f: 1 }
    }

    /// Verify an original locally retained Ready against the actual native
    /// public end. This opens a share; it does not count the packet as accepted
    /// Ready or grant qualification to a body-only publication.
    pub fn verify_retained_ready<'a>(&self, packet: &'a [u8], dealer: usize, holder: usize) -> Result<Option<Tb1Ready<'a>>> {
        if dealer >= 4 || holder >= 4 {
            return Err(invalid("GC2 retained Ready seat is outside the roster"));
        }
        if !matches!(self.stage, Gc2VssStage::Ready | Gc2VssStage::Qualified) {
            return Err(pending("GC2 native VSS public end has not been read completely"));
        }
        let Some(end) = self.dealer_end(dealer)? else { return Ok(None) };
        Ok(ready_carrier::verify_ready_packet(packet, &self.round, holder as u32, dealer as u32, &self.keys[holder])
            .filter(|row| row.end == end.end))
    }

    fn dealer_end(&self, dealer: usize) -> Result<Option<Tb1DealerEnd>> {
        Ok(self.transcripts[dealer].dealer_end(self.roster(), &self.round, dealer, &self.cuts(), self.end_position()?))
    }
    fn apply_payload(&mut self, phase: usize, point: Point, payload: &[u8]) -> Result<()> {
        if phase < 3 {
            let roster = PublicRoster::Bootstrap(Tb1Roster { coordinates: &self.coordinates, holder_keys: &self.keys, f: 1 });
            for (dealer, transcript) in self.transcripts.iter_mut().enumerate() {
                if let Some(frame) = decode_frame(roster, payload, &self.round, dealer, phase as u8, self.cuts[phase].hash) {
                    let _ = transcript.apply(phase as u8, dealer, roster, frame);
                    break;
                }
            }
            return Ok(());
        }
        let position = point.position(1)?;
        let Some(row) = ready_carrier::decode_ready(payload, position) else { return Ok(()) };
        if row.round_ref != self.round
            || row.dealer_slot >= 4
            || row.holder_slot >= 4
            || self.ready.iter().any(|prior| prior.dealer == row.dealer_slot && prior.holder == row.holder_slot)
        {
            return Ok(());
        }
        let Some(end) = self.dealer_end(row.dealer_slot)? else { return Ok(()) };
        if row.end != end.end
            || row.position <= end.position
            || ready_carrier::verify_ready_packet(
                payload,
                &self.round,
                row.holder_slot as u32,
                row.dealer_slot as u32,
                &self.keys[row.holder_slot],
            )
            .is_none()
        {
            return Ok(());
        }
        self.ready.push(OwnedReady {
            dealer: row.dealer_slot,
            holder: row.holder_slot,
            end: row.end,
            signature: row.signature.try_into().map_err(|_| invalid("GC2 Ready signature extent differs"))?,
            position,
        });
        Ok(())
    }

    /// Verify the prospective sender signature and the original phase semantics
    /// before identifying a fee-bearing action. Its identity is stable across
    /// re-signing or carrier replacement. The temporary history owns all data.
    pub fn authenticate_public_carrier(&mut self, daa: u64, blue: u64, payload: &[u8]) -> Result<Option<Hash64>> {
        let phase = self.stage.index();
        if phase >= 4 {
            return Err(invalid("qualified GC2 cut has no public sender action"));
        }
        let point = Point { hash: self.parent, daa, blue };
        let identity = |dealer, sender, destination| public_action_identity(self.round, phase, dealer, sender, destination);
        if phase < 3 {
            let roster = PublicRoster::Bootstrap(Tb1Roster { coordinates: &self.coordinates, holder_keys: &self.keys, f: 1 });
            for (dealer, transcript) in self.transcripts.iter_mut().enumerate() {
                let Some(frame) = decode_frame(roster, payload, &self.round, dealer, phase as u8, self.cuts[phase].hash) else {
                    continue;
                };
                if frame.sender >= 4 || !roster.verify(&frame) {
                    return Ok(None);
                }
                let sender = frame.sender;
                let destination = if phase < 2 {
                    let Some(bytes) = frame.body.first_chunk::<4>() else { return Ok(None) };
                    u32::from_be_bytes(*bytes)
                } else {
                    0
                };
                let prior = (transcript.complaints.len(), transcript.reveals.len(), transcript.consistent.len());
                transcript.apply(phase as u8, dealer, roster, frame);
                let current = (transcript.complaints.len(), transcript.reveals.len(), transcript.consistent.len());
                return Ok((prior != current).then(|| identity(dealer, sender, destination)));
            }
            return Ok(None);
        }
        let Some(row) = ready_carrier::decode_ready(payload, point.position(1)?) else { return Ok(None) };
        if row.round_ref != self.round || row.dealer_slot >= 4 || row.holder_slot >= 4 {
            return Ok(None);
        }
        let id = identity(row.dealer_slot, row.holder_slot, 0);
        let prior = self.ready.len();
        self.apply_payload(phase, point, payload)?;
        Ok((self.ready.len() != prior).then_some(id))
    }

    /// Borrow qualification only while its real bounded opening is retained.
    /// A complete cut that did not reach the original threshold returns None.
    pub fn with_qualification<T>(&self, visit: impl FnOnce(&Tb1Qualification<'_>) -> io::Result<T>) -> Result<Option<T>> {
        if self.stage != Gc2VssStage::Qualified {
            return Err(pending("GC2 Ready cut has not been read completely"));
        }
        let end_position = self.end_position()?;
        let ends: [Option<Tb1DealerEnd>; 4] = std::array::from_fn(|dealer| {
            self.transcripts[dealer].dealer_end(self.roster(), &self.round, dealer, &self.cuts(), end_position)
        });
        let mut rows = Vec::new();
        rows.try_reserve_exact(self.ready.len()).map_err(|_| resource("GC2 qualification row allocation unavailable"))?;
        for row in &self.ready {
            rows.push(Tb1Ready {
                round_ref: &self.round,
                dealer_slot: row.dealer,
                holder_slot: row.holder,
                signature: &row.signature,
                position: row.position,
                end: row.end,
            });
        }
        // A terminal block can also accept the last Ready at position 1.
        let deadline = self.cuts[4].position(if self.event_cuts { 2 } else { 0 })?;
        let cut = Tb1PreparationCut {
            round_ref: &self.round,
            deadline_position: deadline,
            observed_through: self.cuts[4].position(3)?,
            dealer_ends: &ends,
            ready: &rows,
        };
        let q = match Tb1Qualification::resolve_set(self.roster(), &self.round, self.resources, None, &cut, 16, READY_MESSAGE_BYTES) {
            Ok(q) => q,
            Err(Tb1PolynomialError::QualifiedSet) => return Ok(None),
            Err(_) => return Err(invalid("GC2 native Ready qualification differs")),
        };
        visit(&q).map(Some).map_err(Gc2VssError::Decode)
    }
}

pub(crate) fn public_action_identity(round: [u8; 64], phase: usize, dealer: usize, sender: usize, destination: u32) -> Hash64 {
    use sha3::{Digest, Sha3_512};
    Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(b"MISAKA/PALW/GC2/TB1/public-action/v1")
            .chain_update(round)
            .chain_update([phase as u8, dealer as u8, sender as u8])
            .chain_update(destination.to_le_bytes())
            .finalize()
            .into(),
    )
}

/// This deliberately has no body-only or SCHEDULE-cache fallback. Missing
/// native acceptance is local incomplete history, never a fabricated success.
fn visit_accepted(
    native: &dyn ConsensusApi,
    accepting: Hash64,
    limits: HistoryLimits,
    remaining: &mut usize,
    indexed: bool,
    mut visit: impl FnMut((Hash64, &crate::tx::Transaction)) -> Result<()>,
) -> Result<()> {
    let mut result = None;
    native
        .palw_with_gc2_acceptance_v1(accepting, limits, &mut |groups| {
            if result.is_some() {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "GC2 acceptance visitor invoked more than once"));
            }
            // The native provider already checked framing and allocation bounds.
            // Charge the whole borrowed record before reading any body or mutating
            // the transcript; this local count never changes the adopted limits.
            result = Some((|| {
                if groups.len() > limits.max_merge_groups as usize {
                    return Err(invalid("GC2 VSS acceptance exceeds its original group bound"));
                }
                let transactions = groups
                    .iter()
                    .try_fold(0usize, |n, group| n.checked_add(group.accepted_transactions.len()))
                    .ok_or_else(|| invalid("GC2 VSS acceptance transaction count overflow"))?;
                if transactions > limits.max_accepted_transactions as usize {
                    return Err(invalid("GC2 VSS acceptance exceeds its original transaction bound"));
                }
                let charge = groups.len().checked_add(transactions).ok_or_else(|| resource("GC2 VSS acceptance size overflow"))?;
                // The shared reader also pays for the acceptance opening, both possible
                // body reads per group (native and archived), and the payment/event/payment
                // lookups of the ordinary native paid check per accepted transaction.
                let charge = if indexed {
                    groups
                        .len()
                        .checked_mul(3)
                        .and_then(|n| n.checked_add(transactions.checked_mul(4)?))
                        .and_then(|n| n.checked_add(1))
                        .ok_or_else(|| resource("GC2 VSS indexed acceptance charge overflow"))?
                } else {
                    charge
                };
                *remaining =
                    remaining.checked_sub(charge).ok_or_else(|| resource("GC2 VSS acceptance exceeds local record budget"))?;
                for group in groups {
                    if group.accepted_transactions.is_empty()
                        || matches!(group.accepted_transactions.as_slice(), [entry] if entry.index_within_block == 0)
                    {
                        continue;
                    }
                    let body = match native.get_block(group.block_hash) {
                        Err(crate::errors::consensus::ConsensusError::BlockNotFound(_)) => {
                            native.palw_qf1_source_body(group.block_hash)
                        }
                        result => result,
                    }
                    .map_err(|why| resource(&format!("GC2 VSS accepted body unavailable: {why}")))?;
                    crate::palw_tb1::verify_accepted_body(&body, group.block_hash).map_err(|why| match why {
                        NativeDecodeErrorV1::Decode(()) => invalid("GC2 VSS accepted body commitment differs"),
                        NativeDecodeErrorV1::Resource(reason) => Gc2VssError::Resource(reason),
                    })?;
                    for entry in &group.accepted_transactions {
                        let tx = body
                            .transactions
                            .get(entry.index_within_block as usize)
                            .filter(|tx| tx.id_is_current() && tx.id() == entry.transaction_id)
                            .ok_or_else(|| invalid("GC2 VSS acceptance differs from its actual transaction"))?;
                        if tx.subnetwork_id == crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE && !tx.inputs.is_empty() {
                            visit((group.block_hash, tx))?;
                        }
                    }
                }
                Ok(())
            })());
            Ok(())
        })
        .map_err(Gc2VssError::Decode)?;
    result.unwrap_or_else(|| Err(invalid("GC2 acceptance visitor was not invoked")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        acceptance_data::{AcceptanceData, AcceptedTxEntry, MergesetBlockAcceptanceData},
        block::Block,
        config::genesis::PALW_T12_GENESIS,
        errors::consensus::{ConsensusError, ConsensusResult},
        header::Header,
        palw_state_v2::{PalwBondKeyV2, gc2_dealer_funding::StageWindow},
        palw_tb1::{signatures, vss_holder::VssHolder},
        tx::{Transaction, TransactionInput, TransactionOutpoint},
    };
    use libcrux_ml_dsa::ml_dsa_87;
    use std::{collections::BTreeMap, sync::Arc};

    struct History {
        blocks: Vec<Block>,
        acceptance: BTreeMap<Hash64, AcceptanceData>,
        paid: bool,
        shared_payments: Vec<crate::palw_state_v2::gc2_dealer_publication::Gc2StagePayment>,
    }
    impl ConsensusApi for History {
        fn palw_gc2_visit_shared_vss_payments(
            &self,
            _tip: Hash64,
            _slot: Hash64,
            _terms: &FundingTerms,
            visit: &mut dyn FnMut(crate::palw_state_v2::gc2_dealer_publication::Gc2StagePayment) -> io::Result<()>,
        ) -> io::Result<()> {
            if self.paid {
                for row in &self.shared_payments {
                    visit(*row)?;
                }
            }
            Ok(())
        }
        fn palw_gc2_paid_vss_action_v1(
            &self,
            _tip: Hash64,
            accepting: Hash64,
            source: Hash64,
            tx: Hash64,
            _slot: Hash64,
            _reservation: Hash64,
            _phase: u8,
        ) -> io::Result<bool> {
            Ok(self.paid
                && self.acceptance.get(&accepting).is_some_and(|groups| {
                    groups.iter().any(|group| {
                        group.block_hash == source && group.accepted_transactions.iter().any(|entry| entry.transaction_id == tx)
                    })
                }))
        }
        fn get_header(&self, hash: Hash64) -> ConsensusResult<Arc<Header>> {
            self.blocks.iter().find(|b| b.hash() == hash).map(|b| b.header.clone()).ok_or(ConsensusError::MissingData(hash))
        }
        fn get_selected_parent_hash(&self, hash: Hash64) -> ConsensusResult<Hash64> {
            let index = self.blocks.iter().position(|b| b.hash() == hash).ok_or(ConsensusError::MissingData(hash))?;
            index.checked_sub(1).map(|i| self.blocks[i].hash()).ok_or(ConsensusError::MissingData(hash))
        }
        fn get_block(&self, hash: Hash64) -> ConsensusResult<Block> {
            self.blocks.iter().find(|b| b.hash() == hash).cloned().ok_or(ConsensusError::BlockNotFound(hash))
        }
        fn get_block_acceptance_data(&self, _hash: Hash64) -> ConsensusResult<Arc<AcceptanceData>> {
            panic!("GC2 VSS must not use the unbounded acceptance getter")
        }
        fn palw_with_gc2_acceptance_v1(
            &self,
            hash: Hash64,
            limits: HistoryLimits,
            visit: &mut dyn FnMut(&AcceptanceData) -> io::Result<()>,
        ) -> io::Result<()> {
            let data =
                self.acceptance.get(&hash).ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "acceptance unavailable"))?;
            let transactions = data
                .iter()
                .try_fold(0usize, |n, group| n.checked_add(group.accepted_transactions.len()))
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "acceptance count overflow"))?;
            if data.len() > limits.max_merge_groups as usize || transactions > limits.max_accepted_transactions as usize {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "acceptance exceeds original profile"));
            }
            visit(data)
        }
    }
    fn fixture() -> (DealerGrant, FundingTerms, [ml_dsa_87::MLDSA87KeyPair; 4]) {
        let id = Hash64::from_u64_word;
        let signers = [1, 2, 3, 4].map(|seed| ml_dsa_87::generate_key_pair([seed; 32]));
        let keys = std::array::from_fn(|i| signers[i].verification_key.as_slice().try_into().unwrap());
        let public = keys.map(MLDSA87VerificationKey::new);
        let coordinates = Tb1BootstrapPlan::coordinates();
        let roster = Tb1Roster { coordinates: &coordinates, holder_keys: &public, f: 1 };
        let mut grant = DealerGrant {
            round: crate::palw_tb1::publication::gc2::GateCRound {
                network: id(1),
                genesis: id(2),
                profile: id(3),
                authorization: Hash64::default(),
                slot: id(4),
                roster_root: Hash64::from_bytes(roster.root().unwrap()),
                close_blue_score: 20,
                release_from_daa: 30,
                deadline_exclusive_daa: 50,
            },
            authority_anchor: id(5),
            reserved_capacity: Hash64::default(),
            exchange_from_blue: 0,
            exchange_until_blue: 1,
            holder_keys: keys,
            channel_keys: [5, 6, 7, 8].map(|s| ml_dsa_87::generate_key_pair([s; 32]).verification_key.as_slice().try_into().unwrap()),
        };
        let mut funding = FundingTerms {
            parent: id(6),
            grant: Hash64::default(),
            reservation: Hash64::default(),
            capacity_policy: id(7),
            payment_budget: id(8),
            bonds: std::array::from_fn(|i| PalwBondKeyV2(TransactionOutpoint::new(id(9), i as u32))),
            until_daa: 60,
            stages: [[2, 3], [4, 5], [6, 7], [8, 11], [12, 20], [30, 40], [41, 49]]
                .map(|[earliest_daa, deadline_daa]| StageWindow { earliest_daa, deadline_daa }),
        };
        funding.reservation = funding.reservation_id(grant.round.genesis, grant.round.slot).unwrap();
        grant.reserved_capacity = funding.reservation;
        grant.round.authorization = grant.authorization_id().unwrap();
        funding.grant = grant.round.authorization;
        (grant, funding, signers)
    }
    #[test]
    fn gc2_public_worker_obeys_original_windows_and_private_cutoff() {
        let (grant, mut funding, _) = fixture();
        assert_eq!(Gc2VssStage::public_at(&grant, &funding, 0, 2), None);
        funding.stages[1].earliest_daa = 3;
        for (daa, expected) in [
            (1, None),
            (2, Some(Gc2VssStage::Complaint)),
            (3, Some(Gc2VssStage::Complaint)),
            (4, Some(Gc2VssStage::Reveal)),
            (7, Some(Gc2VssStage::Consistent)),
            (11, Some(Gc2VssStage::Ready)),
            (12, None),
            (30, None),
        ] {
            assert_eq!(Gc2VssStage::public_at(&grant, &funding, 1, daa), expected);
        }
    }

    fn chain(daas: &[u64]) -> History {
        let mut blocks = Vec::new();
        let mut acceptance = BTreeMap::new();
        for (index, &daa) in daas.iter().enumerate() {
            let base = Block::from(&PALW_T12_GENESIS);
            let mut header = (*base.header).clone();
            header.daa_score = daa;
            header.blue_score = index as u64;
            header.timestamp = index as u64;
            header.parents_by_level = if let Some(prior) = blocks.last() {
                vec![vec![Block::hash(prior)]].try_into().unwrap()
            } else {
                vec![vec![]].try_into().unwrap()
            };
            header.finalize();
            let block = Block::new(header, base.transactions.as_ref().clone());
            acceptance.insert(block.hash(), Vec::new());
            blocks.push(block);
        }
        History { blocks, acceptance, paid: true, shared_payments: Vec::new() }
    }
    fn limits() -> Gc2VssLimits {
        Gc2VssLimits {
            max_blocks: 64,
            max_records: 128,
            acceptance: HistoryLimits {
                max_merge_groups: 64,
                max_accepted_transactions: 128,
                max_parent_reads: 64,
                max_parent_edges: 64,
            },
        }
    }

    #[test]
    fn gc2_vss_deadline_crossings_preserve_repeated_daa_and_semantic_parent() {
        let (grant, funding, _) = fixture();
        let native = chain(&[0, 1, 2, 3, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
        let h = Gc2VssHistory::read(&native, native.blocks[13].hash(), &grant, &funding, Gc2VssStage::Qualified, limits()).unwrap();
        assert_eq!(h.cuts.iter().map(|p| p.blue).collect::<Vec<_>>(), [1, 5, 7, 9, 13]);
        assert_eq!(h.with_qualification(|_| Ok(())).unwrap(), None);
        // The mock provides only the semantic predecessor API. A raw GHOSTDAG
        // walk would use its unsupported default and fail this test.
        let limited = Gc2VssLimits { max_blocks: 3, ..limits() };
        assert!(matches!(
            Gc2VssHistory::read(&native, native.blocks[13].hash(), &grant, &funding, Gc2VssStage::Qualified, limited),
            Err(Gc2VssError::Resource(_))
        ));
    }

    #[test]
    fn gc2_vss_missing_acceptance_is_pending_and_complete_private_exchange_is_required() {
        let (grant, funding, _) = fixture();
        let mut native = chain(&(0..=12).collect::<Vec<_>>());
        let h = Gc2VssHistory::read(&native, native.blocks[8].hash(), &grant, &funding, Gc2VssStage::Ready, limits()).unwrap();
        let poly = [Tb1BootstrapPlan::coordinates()[0]; 2];
        let mut holder = VssHolder::new(h.roster(), h.round, 0, 0, &poly, &poly).unwrap();
        assert!(holder.gc2_ready(&h).is_err());
        for peer in 1..4 {
            holder.receive_cross_check(peer, holder.cross_check_to(peer).unwrap()).unwrap();
        }
        assert!(holder.gc2_ready(&h).unwrap().is_some());
        native.acceptance.remove(&native.blocks[3].hash());
        assert!(matches!(Gc2VssHistory::read(&native,native.blocks[12].hash(),&grant,&funding,Gc2VssStage::Qualified,limits()),
            Err(Gc2VssError::Decode(why)) if why.kind() == io::ErrorKind::WouldBlock));
    }

    fn ready_packet(round: &[u8; 64], dealer: usize, holder: usize, end: Tb1VssEnd, key: &ml_dsa_87::MLDSA87KeyPair) -> Vec<u8> {
        let row = Tb1Ready { round_ref: round, dealer_slot: dealer, holder_slot: holder, end, signature: &[], position: 0 };
        let message = signatures::ready_message(&row, READY_MESSAGE_BYTES).unwrap();
        let signature = ml_dsa_87::sign(&key.signing_key, &message, signatures::READY_CONTEXT, [1; 32]).unwrap();
        ready_carrier::encode_ready(&Tb1Ready { signature: signature.as_slice(), ..row }).unwrap()
    }

    #[test]
    fn gc2_public_ready_action_rejects_wrong_signer_and_repeat() {
        let (grant, funding, signers) = fixture();
        let native = chain(&(0..=12).collect::<Vec<_>>());
        let mut h = Gc2VssHistory::read(&native, native.blocks[8].hash(), &grant, &funding, Gc2VssStage::Ready, limits()).unwrap();
        let end = h.dealer_end(0).unwrap().unwrap().end;
        let forged = ready_packet(&h.round, 0, 1, end, &signers[2]);
        let original = ready_packet(&h.round, 0, 1, end, &signers[1]);
        assert!(h.authenticate_public_carrier(9, 9, &forged).unwrap().is_none());
        assert!(h.authenticate_public_carrier(9, 9, &original).unwrap().is_some());
        assert!(h.authenticate_public_carrier(9, 9, &original).unwrap().is_none());
    }

    #[test]
    fn gc2_vss_ready_requires_native_acceptance_of_the_exact_signed_body() {
        check_paid_ready(false);
    }

    #[cfg(feature = "private-integration-config")]
    #[test]
    fn shared_vss_payment_index_reopens_late_acceptance_and_literal_source() {
        check_paid_ready(true);
    }

    fn check_paid_ready(indexed: bool) {
        let (mut grant, mut funding, signers) = fixture();
        if indexed {
            funding.capacity_policy = crate::palw_gc2::shared_court_schedule::policy_id();
            funding.reservation = funding.reservation_id(grant.round.genesis, grant.round.slot).unwrap();
            grant.reserved_capacity = funding.reservation;
            grant.round.authorization = grant.authorization_id().unwrap();
            funding.grant = grant.round.authorization;
        }
        let scores = if indexed {
            (0..=9).chain(std::iter::repeat_n(9, 35)).chain(10..=12).collect::<Vec<_>>()
        } else {
            (0..=12).collect::<Vec<_>>()
        };
        let mut native = chain(&scores);
        let last = scores.len() - 1;
        let h = Gc2VssHistory::read(&native, native.blocks[8].hash(), &grant, &funding, Gc2VssStage::Ready, limits()).unwrap();
        let mut txs = native.blocks[9].transactions.as_ref().clone();
        for dealer in 0..4 {
            let end = h.dealer_end(dealer).unwrap().unwrap().end;
            for holder in 0..4 {
                let mut tx = txs[0].clone();
                tx.subnetwork_id = crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE;
                tx.inputs.push(TransactionInput::new(
                    TransactionOutpoint::new(Hash64::from_u64_word(123), (dealer * 4 + holder) as u32),
                    vec![],
                    0,
                    0,
                ));
                tx.payload = ready_packet(&h.round, dealer, holder, end, &signers[holder]);
                tx.finalize();
                txs.push(tx);
            }
        }
        let mut header = (*native.blocks[9].header).clone();
        header.hash_merkle_root = crate::merkle::calc_hash_merkle_root(txs.iter());
        header.finalize();
        native.blocks[9] = Block::new(header, txs);
        for index in 10..=last {
            let mut header = (*native.blocks[index].header).clone();
            header.parents_by_level = vec![vec![native.blocks[index - 1].hash()]].try_into().unwrap();
            header.finalize();
            native.blocks[index] = Block::new(header, native.blocks[index].transactions.as_ref().clone());
        }
        native.acceptance = native.blocks.iter().map(|b| (b.hash(), Vec::new())).collect();
        let parent = native.blocks[last].hash();
        // Merely finding every signed Ready in a selected block body grants no qualification.
        let h = Gc2VssHistory::read(&native, parent, &grant, &funding, Gc2VssStage::Qualified, limits()).unwrap();
        assert_eq!(h.with_qualification(|_| Ok(())).unwrap(), None);
        let carrier = &native.blocks[9];
        let entries = carrier
            .transactions
            .iter()
            .enumerate()
            .skip(1)
            .map(|(i, tx)| AcceptedTxEntry { transaction_id: Transaction::id(tx), index_within_block: i as u32 })
            .collect();
        let accepting = if indexed { 11 } else { 10 };
        native.acceptance.insert(
            native.blocks[accepting].hash(),
            vec![MergesetBlockAcceptanceData { block_hash: carrier.hash(), accepted_transactions: entries }],
        );
        if indexed {
            use crate::palw_state_v2::PalwBlockContextV2;
            let point = |block: &Block| PalwBlockContextV2 {
                block: block.hash(),
                daa_score: block.header.daa_score,
                blue_score: block.header.blue_score,
                subsidy: 0,
            };
            for (unit, tx) in carrier.transactions.iter().skip(1).enumerate() {
                let id = tx.id();
                let raw = borsh::to_vec(&(
                    3u16,
                    grant.round.profile,
                    id,
                    grant.round.slot,
                    funding.reservation,
                    funding.payment_budget,
                    id,
                    crate::hashing::tx::hash(tx),
                    point(carrier),
                    point(&native.blocks[accepting]),
                    3u8,
                    unit as u16,
                    1u64,
                    None::<Hash64>,
                ))
                .unwrap();
                native.shared_payments.push(borsh::from_slice(&raw).unwrap());
            }
            // An unrelated heartbeat's acceptance is unnecessary once the complete
            // paid chain has identified every required native acceptance opening.
            native.acceptance.remove(&native.blocks[3].hash());
        }
        let h = Gc2VssHistory::read(&native, parent, &grant, &funding, Gc2VssStage::Qualified, limits()).unwrap();
        assert_eq!(h.with_qualification(|q| Ok(q.dealers().len())).unwrap(), Some(4));
        if indexed {
            // An authenticated accepting block in Ready spans many repeated DAA
            // blocks without skipping any original crossing or signed source.
            let short = Gc2VssLimits { max_blocks: 16, ..limits() };
            let open_ready =
                Gc2VssHistory::read(&native, native.blocks[last - 1].hash(), &grant, &funding, Gc2VssStage::Ready, short).unwrap();
            assert!(open_ready.ready.is_empty());
            let jumped = Gc2VssHistory::read(&native, parent, &grant, &funding, Gc2VssStage::Qualified, short).unwrap();
            assert_eq!(open_ready.cuts[3].hash, jumped.cuts[3].hash);
            assert_eq!(jumped.cuts.map(|p| (p.hash, p.blue, p.daa)), h.cuts.map(|p| (p.hash, p.blue, p.daa)));
            assert_eq!(jumped.with_qualification(|q| Ok(q.dealers().len())).unwrap(), Some(4));
            native.paid = false;
            assert!(matches!(
                Gc2VssHistory::read(&native, parent, &grant, &funding, Gc2VssStage::Qualified, short),
                Err(Gc2VssError::Resource(_))
            ));
        }
        native.paid = false;
        let unpaid = Gc2VssHistory::read(&native, parent, &grant, &funding, Gc2VssStage::Qualified, limits()).unwrap();
        assert_eq!(unpaid.with_qualification(|_| Ok(())).unwrap(), None);
        native.paid = true;
        if indexed {
            let saved = native.acceptance.remove(&native.blocks[accepting].hash()).unwrap();
            assert!(matches!(Gc2VssHistory::read(&native,parent,&grant,&funding,Gc2VssStage::Qualified,limits()),
                Err(Gc2VssError::Decode(why)) if why.kind()==io::ErrorKind::WouldBlock));
            native.acceptance.insert(native.blocks[accepting].hash(), saved);
            let no_budget = Gc2VssLimits { max_records: 2, ..limits() };
            assert!(Gc2VssHistory::read(&native, parent, &grant, &funding, Gc2VssStage::Qualified, no_budget).is_err());
        }
        native.acceptance.get_mut(&native.blocks[accepting].hash()).unwrap()[0].accepted_transactions[0].transaction_id =
            Hash64::default();
        assert!(matches!(
            Gc2VssHistory::read(&native, parent, &grant, &funding, Gc2VssStage::Qualified, limits()),
            Err(Gc2VssError::Decode(_))
        ));
    }

    #[test]
    fn gc2_retained_ready_opens_only_the_original_native_public_end() {
        let (grant, funding, signers) = fixture();
        let native = chain(&(0..=12).collect::<Vec<_>>());
        let h = Gc2VssHistory::read(&native, native.blocks[12].hash(), &grant, &funding, Gc2VssStage::Qualified, limits()).unwrap();
        let end = h.dealer_end(0).unwrap().unwrap().end;
        let packet = ready_packet(&h.round, 0, 1, end, &signers[1]);
        assert!(h.verify_retained_ready(&packet, 0, 1).unwrap().is_some());
        assert!(h.verify_retained_ready(&packet, 0, 0).unwrap().is_none());
        let mut other = end;
        other.end_anchor[0] ^= 1;
        let changed = ready_packet(&h.round, 0, 1, other, &signers[1]);
        assert!(h.verify_retained_ready(&changed, 0, 1).unwrap().is_none());
        // A valid local opening has no effect on accepted qualification.
        assert_eq!(h.with_qualification(|q| Ok(q.dealers().len())).unwrap(), None);
        assert!(h.verify_retained_ready(&packet, 4, 1).is_err());
    }
    #[test]
    fn gc2_vss_bounded_acceptance_does_not_reclassify_native_failures_or_fall_back() {
        struct Failure(io::ErrorKind);
        impl ConsensusApi for Failure {
            fn palw_with_gc2_acceptance_v1(
                &self,
                _: Hash64,
                _: HistoryLimits,
                _: &mut dyn FnMut(&AcceptanceData) -> io::Result<()>,
            ) -> io::Result<()> {
                Err(self.0.into())
            }
        }
        let mut remaining = 3;
        for kind in [io::ErrorKind::WouldBlock, io::ErrorKind::InvalidData, io::ErrorKind::Unsupported] {
            assert!(matches!(visit_accepted(&Failure(kind), Hash64::from_u64_word(1), limits().acceptance, &mut remaining, false,
                |_| panic!("failed acceptance must not yield a payload")), Err(Gc2VssError::Decode(why)) if why.kind() == kind));
            assert_eq!(remaining, 3);
        }
        struct Unsupported;
        impl ConsensusApi for Unsupported {}
        assert!(matches!(visit_accepted(&Unsupported, Hash64::from_u64_word(1), limits().acceptance, &mut remaining, false,
            |_| panic!("unsupported acceptance must not yield a payload")), Err(Gc2VssError::Decode(why))
                if why.kind() == io::ErrorKind::Unsupported));
    }

    #[test]
    fn gc2_vss_bounded_acceptance_charges_local_records_before_source_body_reads() {
        struct Borrowed {
            data: AcceptanceData,
        }
        impl ConsensusApi for Borrowed {
            fn palw_with_gc2_acceptance_v1(
                &self,
                _: Hash64,
                bounds: HistoryLimits,
                visit: &mut dyn FnMut(&AcceptanceData) -> io::Result<()>,
            ) -> io::Result<()> {
                // A local count must not rewrite the original profile's limits.
                assert_eq!(bounds, limits().acceptance);
                visit(&self.data)
            }
            fn get_block(&self, _: Hash64) -> ConsensusResult<Block> {
                panic!("local record exhaustion must precede source body reads")
            }
        }
        let h = Hash64::from_u64_word;
        let native = Borrowed {
            data: vec![MergesetBlockAcceptanceData {
                block_hash: h(2),
                accepted_transactions: vec![AcceptedTxEntry { transaction_id: h(3), index_within_block: 1 }],
            }],
        };
        let mut remaining = 1;
        assert!(matches!(
            visit_accepted(&native, h(1), limits().acceptance, &mut remaining, false, |_| panic!(
                "exhausted read must not yield a payload"
            )),
            Err(Gc2VssError::Resource(_))
        ));
        assert_eq!(remaining, 1);
    }
}
