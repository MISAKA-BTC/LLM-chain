//! Verify retained Court admissions against the restored acceptance fold.
//! Only the accepting block belongs to the selected path. A contributor
//! can be a different block of the actual mergeset.
use super::super::{
    palw_historical_state_v1::{PalwHistoricalStateV1, missing_history_v1},
    round_restore,
};
use super::{VirtualStateProcessor, check_event, check_history_header_v1, invalid, reader_store_io_error};
use crate::model::stores::headers::HeaderStoreReader;
use kaspa_consensus_core::{
    Hash64,
    block::Block,
    palw_gc2::court_v3::{
        FailureRecord, Limits, MaterialAccount, MaterialCharge, MaterialFees, Position,
        accepted::{Carrier, OrdinaryFees, OrdinaryMeter},
        registration::Contract,
        upload::{Book, Status},
    },
    palw_model_market_v1::moe2::award_reference::{Moe2AwardReference, Moe2AwardSource},
    palw_native_resource_v1::NativeDecodeErrorV1,
    palw_state_v2::{CourtPaymentAuditV3, CourtPointV3, PalwChainStateV2, SelectedCourtV3},
    palw_tb1::panel_material::{OriginalMaterial, PUBLIC_END_REQUEST_TAG, REPLY_TAG, REQUEST_TAG},
    palw_unified_carrier_and_eligibility_v1::schedule::NativeRateClockPolicy as Clock,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionOutpoint},
};
use kaspa_database::{
    prelude::{DbKey, StoreError},
    registry::DatabaseStorePrefixes,
};
use std::io;

#[path = "gc2_court_restore_capacity.rs"]
mod capacity;
#[path = "gc2_court_restore_direct.rs"]
mod direct;
#[path = "gc2_court_restore_funding.rs"]
mod funding;
#[path = "gc2_court_restore_material.rs"]
mod material;
#[path = "gc2_court_restore_replacements.rs"]
mod replacements;

pub(super) struct History<'a> {
    vp: &'a VirtualStateProcessor,
    selected: round_restore::History<'a>,
    tip: Hash64,
    clock: u64,
    payments: super::payments::Span,
    materials: material::Trail,
    replacements: replacements::Pending,
    subject: Option<Hash64>,
    fee_basis: Option<MaterialFees>,
    ordinary: Option<OrdinaryFees>,
    cash: CourtPaymentAuditV3,
    // Only opened for a released Publish before the retained interval.
    // Share this detached owner across the whole restore.
    publication_floor: Option<PalwHistoricalStateV1>,
}

// At equal DAA use the actual Blue score. A conflicting block at the
// floor is never an older, already-pruned event. A missing tied header
// must be reacquired before deciding which side owns the observation.
fn service_history_retained(
    point: CourtPointV3,
    floor: (Hash64, u64, u64),
    blue: impl FnOnce() -> io::Result<u64>,
) -> io::Result<bool> {
    after_floor(point.block, point.daa, floor, blue)
}

// An observed empty turn has a block and DAA, but no separate RateClock.
fn after_floor(block: Hash64, daa: u64, floor: (Hash64, u64, u64), blue: impl FnOnce() -> io::Result<u64>) -> io::Result<bool> {
    if block == floor.0 {
        if daa != floor.1 {
            return Err(invalid("Court event disagrees with the payment history boundary"));
        }
        return Ok(false);
    }
    if daa != floor.1 {
        return Ok(daa > floor.1);
    }
    let score = blue()?;
    if score == floor.2 {
        return Err(invalid("Court event conflicts with the payment history boundary"));
    }
    Ok(score > floor.2)
}

// A ruling can survive even when Original, Publish and the first
// deposit are outside the retained interval. Only its own position
// determines whether we can cross the incoming award and offence.
fn retained_ruling(
    original: CourtPointV3,
    decision: CourtPointV3,
    floor: (Hash64, u64, u64),
    header: impl FnOnce(Hash64) -> io::Result<(u64, u64)>,
) -> io::Result<bool> {
    if decision.daa < original.daa || decision.ms < original.ms || decision.block == original.block && decision != original {
        return Err(invalid("Court ruling precedes its released Original"));
    }
    let retained = service_history_retained(decision, floor, || {
        let (daa, blue) = header(decision.block)?;
        if daa != decision.daa {
            return Err(invalid("Court ruling differs from its selected DAA"));
        }
        Ok(blue)
    })?;
    if !retained && original.block == floor.0 && decision.block != floor.0 {
        return Err(invalid("Court ruling precedes its pinned Original"));
    }
    Ok(retained)
}

// All signed publications are downstream of the selected G14 approval.
// An older Original does not place that approval below the pinned floor.
fn retained_supplier_start(
    row: SelectedCourtV3,
    floor: (Hash64, u64, u64),
    blue: impl FnOnce(CourtPointV3) -> io::Result<u64>,
) -> io::Result<Option<CourtPointV3>> {
    let (at, _) = row.g14.ok_or_else(|| invalid("Court publication lacks its G14 approval"))?;
    if at.daa < row.original.daa || at.ms < row.original.ms || at.block == row.original.block && at != row.original {
        return Err(invalid("Court approval precedes its Original"));
    }
    Ok(service_history_retained(at, floor, || blue(at))?.then_some(at))
}

// A signed publication can follow the committed floor. An unpublished
// claim needs the incoming Original edge even when G14 was approved.
fn service_from_boundary(row: SelectedCourtV3, floor: (Hash64, u64, u64), published: bool) -> bool {
    published
        && (row.original.block, row.original.daa) == (floor.0, floor.1)
        && row.g14.is_some()
        && [row.g14.map(|p| p.0), row.certificate.map(|p| p.0), row.adverse.map(|p| p.0), row.missed.map(|p| p.0), row.locked]
            .into_iter()
            .flatten()
            .all(|at| at.block != floor.0)
}

// G14 itself may be the pinned state. Its incoming approval is not
// available, so no financial carrier may share that endpoint.
fn supplier_boundary(row: SelectedCourtV3, floor: (Hash64, u64, u64), publication: Position) -> Option<CourtPointV3> {
    let (start, _) = row.g14?;
    ((start.block, start.daa) == (floor.0, floor.1)
        && publication.block != start.block
        && publication.ms >= start.ms
        && row.certificate.is_none_or(|(at, _)| at.block != start.block || at == start))
    .then_some(start)
}

// The selected journal attests G14 and C1 even if their incoming
// blocks are already pruned. Do not invent a Blue score for either.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ServiceOrder {
    BeforeFloor,
    At(u64),
}

// A deleted header carries no chronology. Only the identical signed
// prefix in the pinned post-state can put it outside the rewind. Resource
// refusals and corrupt headers must never take the alternate read.
fn publication_header(
    block: Hash64,
    read: io::Result<(u64, u64)>,
    included: impl FnOnce() -> io::Result<bool>,
) -> io::Result<Option<(u64, u64)>> {
    match read {
        Ok(pair) => Ok(Some(pair)),
        Err(error) => {
            if error.kind() == io::ErrorKind::WouldBlock
                && let Some(StoreError::KeyNotFound(key)) = error.get_ref().and_then(|e| e.downcast_ref::<StoreError>())
                && [DatabaseStorePrefixes::Headers, DatabaseStorePrefixes::CompressedHeaders]
                    .into_iter()
                    .any(|tag| key.as_ref() == DbKey::new(&[tag as u8], block).as_ref())
                && included()?
            {
                return Ok(None);
            }
            Err(error)
        }
    }
}

fn check_publication_generation(row: SelectedCourtV3, prior: SelectedCourtV3) -> io::Result<()> {
    if prior.claim != row.claim
        || prior.reservation != row.reservation
        || prior.original != row.original
        || prior.work != row.work
        || prior.g14 != row.g14
        || prior.certificate.is_some_and(|c| Some(c) != row.certificate)
        || prior.adverse.is_some_and(|a| Some(a) != row.adverse)
        || prior.missed.is_some_and(|m| Some(m) != row.missed)
        || prior.locked.is_some_and(|l| Some(l) != row.locked)
    {
        return Err(invalid("Court publication differs from its pinned generation"));
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PinnedBook {
    Outside,
    BeforeFirst { point: CourtPointV3, publications: usize, certified: bool },
}

// The floor owns the entire accepting block, not just the carriers
// before a particular transaction. Equal clocks on a later block are
// valid and still require their own physical debit and selected edge.
fn funded_boundary(point: CourtPointV3, last: Position, next: Option<Position>) -> io::Result<()> {
    if last.ms > point.ms
        || last.block == point.block && last.ms != point.ms
        || next.is_some_and(|at| at.block == point.block || at.ms < point.ms || at.block == last.block)
    {
        return Err(invalid("Court funded prefix crosses the selected checkpoint"));
    }
    Ok(())
}

// Only the signed advertisements may be in the older prefix. A preexisting
// First, miss or lock needs the earlier source ledger as well. A publication
// clock is never a substitute for the selected clock of the checkpoint.
fn pinned_book(
    point: CourtPointV3,
    prior: SelectedCourtV3,
    publication: Position,
    economic: Option<Position>,
    has_filing: bool,
    mut accepted: impl Iterator<Item = Position>,
) -> io::Result<PinnedBook> {
    if has_filing || prior.missed.is_some() || prior.locked.is_some() {
        return Ok(PinnedBook::Outside);
    }
    let (approval, _) = prior.g14.ok_or_else(|| invalid("pinned publication lost its approval"))?;
    if publication.ms < approval.ms
        || publication.ms > point.ms
        || publication.block == approval.block && publication.ms != approval.ms
        || accepted.next() != Some(publication)
    {
        return Err(invalid("pinned Court book has a different first publication"));
    }
    let mut publications = 1;
    if let Some(at) = economic {
        if at.ms < publication.ms
            || at.ms > point.ms
            || at.block == point.block && at.ms != point.ms
            || accepted.next() != Some(at)
            || prior.certificate.is_none_or(|(c, _)| c.block == at.block || c.block == point.block || c.ms > at.ms)
        {
            return Err(invalid("pinned economic publication lacks an earlier certificate"));
        }
        publications += 1;
    }
    if accepted.next().is_some() {
        return Err(invalid("pinned Court book has an unaccounted payment"));
    }
    Ok(PinnedBook::BeforeFirst { point, publications, certified: prior.certificate.is_some() })
}

// Both signed publications and C1 are already in the checked checkpoint.
// A strict monotonic time difference orders them without any older header.
// For ties, resolve the accepting blocks, never the source transactions.
// Missing pruned evidence leaves this book outside the full payment walk.
fn earlier_economic(
    floor: (Hash64, u64, u64),
    certificate: CourtPointV3,
    publication: Position,
    notice_end: u64,
    account: &MaterialAccount,
    mut header: impl FnMut(Hash64) -> io::Result<(u64, u64)>,
) -> io::Result<bool> {
    if certificate.block == publication.block
        || certificate.block == floor.0
        || publication.block == floor.0
        || certificate.ms > publication.ms
        || certificate.daa > floor.1
    {
        return Err(invalid("pinned Court economic opening precedes certification"));
    }
    let mut requests = account
        .charges
        .values()
        .filter(|fee| publication.ms > notice_end && tied_opening(publication, fee) && fee.block != floor.0 && fee.daa <= floor.1)
        .peekable();
    if certificate.ms < publication.ms && requests.peek().is_none() {
        return Ok(true);
    }
    let Some((daa, blue)) = publication_header(publication.block, header(publication.block), || Ok(true))? else {
        return Ok(false);
    };
    if daa < certificate.daa || daa > floor.1 || blue >= floor.2 {
        return Err(invalid("pinned economic acceptance falls outside its selected interval"));
    }
    if certificate.ms == publication.ms && certificate.daa == daa {
        let Some((issued, prior)) = publication_header(certificate.block, header(certificate.block), || Ok(true))? else {
            return Ok(false);
        };
        if issued != daa || prior >= blue {
            return Err(invalid("pinned economic publication did not follow end-of-block certification"));
        }
    }
    for fee in requests {
        if fee.daa < daa {
            return Err(invalid("pinned material request predates the economic publication"));
        }
        if fee.daa == daa {
            let Some((paid, score)) = publication_header(fee.block, header(fee.block), || Ok(daa < floor.1))? else {
                return Ok(false);
            };
            if paid != daa || score <= blue || score == floor.2 || daa < floor.1 && score > floor.2 {
                return Err(invalid("tied Court request precedes its pinned economic publication"));
            }
        }
    }
    Ok(true)
}

// A complete signed book can outlive its approval block. The first
// Publish is an accepting position, not the contributor's source DAA.
// Do not ask for old carriers when even the ending cut is outside.
fn retained_publication(
    row: SelectedCourtV3,
    floor: (Hash64, u64, u64),
    publication: Position,
    mut header: impl FnMut(Hash64) -> io::Result<(u64, u64)>,
    included: impl FnOnce() -> io::Result<bool>,
) -> io::Result<Option<(CourtPointV3, u64)>> {
    let (approval, _) = row.g14.ok_or_else(|| invalid("Court publication lacks its original approval"))?;
    if approval.block == floor.0 || publication.block == floor.0 {
        return Ok(None);
    }
    for cut in [row.missed.map(|p| p.0), row.locked].into_iter().flatten() {
        if !service_history_retained(cut, floor, || {
            let (daa, blue) = header(cut.block)?;
            if daa != cut.daa {
                return Err(invalid("Court payment cut differs from its selected DAA"));
            }
            Ok(blue)
        })? {
            return Ok(None);
        }
    }
    if publication.block == approval.block {
        if !included()? {
            return Err(missing_history_v1("pinned Court history lacks its earlier publication"));
        }
        return Ok(None);
    }
    let (daa, blue) = match header(publication.block) {
        Ok(pair) => pair,
        Err(error) => return publication_header(publication.block, Err(error), included).map(|_| None),
    };
    let point = CourtPointV3 { block: publication.block, daa, ms: publication.ms };
    let retained = service_history_retained(point, floor, || Ok(blue))?;
    if blue == floor.2 || retained != (blue > floor.2) || retained && (daa < approval.daa || publication.ms < approval.ms) {
        return Err(invalid("Court publication conflicts with its retained payment interval"));
    }
    if !retained && !included()? {
        return Err(missing_history_v1("pinned Court history lacks its earlier publication"));
    }
    Ok(retained.then_some((point, blue)))
}

// The exact floor has a committed clock but no incoming debit. The
// authenticated docket can skip its Publish records only when no First
// (and therefore no part, balance or release) has crossed that boundary.
fn boundary_publications(
    floor: (Hash64, u64, u64),
    publication: Position,
    economic: Option<Position>,
    first_at_floor: impl FnOnce() -> bool,
    mut accepted: impl Iterator<Item = Position>,
) -> io::Result<Option<(CourtPointV3, usize)>> {
    if publication.block != floor.0 || first_at_floor() {
        return Ok(None);
    }
    if accepted.next() != Some(publication) {
        return Err(invalid("Court boundary lost its first signed publication"));
    }
    let mut count = 1;
    if let Some(next) = economic.filter(|p| p.block == floor.0) {
        if next.ms != publication.ms || accepted.next() != Some(next) {
            return Err(invalid("Court boundary lost its economic publication"));
        }
        count += 1;
    }
    if accepted.next().is_some_and(|p| p.block == floor.0) {
        return Ok(None);
    }
    Ok(Some((CourtPointV3 { block: floor.0, daa: floor.1, ms: publication.ms }, count)))
}

struct FilingClock {
    row: SelectedCourtV3,
    // Original for full history, pinned lower bound for a released
    // service-only replay. A lower bound is never a payment receipt.
    history_start: u64,
    boundary_publications: usize,
    // Only populated after the checkpoint receipt and tied requests
    // have independently opened. It is not an invented Blue score.
    checked_economic: Option<Position>,
    approval: Option<ServiceOrder>,
    certified: Option<ServiceOrder>,
    through: u64,
}

pub(super) enum Released<'a> {
    Published(&'a Book, &'a [Carrier], &'a Contract),
    Unpublished(Limits),
}

// Reopen the same selected request and answer (or first unresolved
// lock) even after the live material cache was legitimately released.
// The pinned Original can itself be the first retained observation.
fn check_material_order(
    original: CourtPointV3,
    origin: u64,
    locked: Option<CourtPointV3>,
    account: &MaterialAccount,
    mut position: impl FnMut(CourtPointV3) -> io::Result<u64>,
) -> io::Result<()> {
    for duty in account.duties.values() {
        let request = if duty.requested == original { origin } else { position(duty.requested)? };
        if request < origin
            || duty.reply.is_none() && duty.inconclusive != locked
            || duty.reply.is_some() && duty.inconclusive.is_some()
            || duty.reply.or(duty.inconclusive).map(&mut position).transpose()?.is_some_and(|b| b <= request)
        {
            return Err(invalid("Court duty differs from its selected request or unresolved cut"));
        }
    }
    Ok(())
}

fn absolute(clock: Clock, ms: u64) -> io::Result<u64> {
    clock.origin_ms().checked_add(ms).ok_or_else(|| invalid("Court schedule clock overflow"))
}

fn next_group(last: u64, blue: u64) -> io::Result<u64> {
    if blue <= last {
        return Err(invalid("Court carrier order differs from selected blocks"));
    }
    Ok(blue)
}

fn check_publication_order(
    g14: ServiceOrder,
    published: ServiceOrder,
    certified: Option<ServiceOrder>,
    economic: Option<u64>,
) -> io::Result<()> {
    // A C1 marker is written at the end of an accepting block. Its
    // economic publication must therefore use a later acceptance.
    if published < g14
        || certified.is_some_and(|at| at < g14)
        || economic.is_some_and(|at| ServiceOrder::At(at) < published || certified.is_none_or(|cut| ServiceOrder::At(at) <= cut))
    {
        return Err(invalid("Court publication crosses its approval or certificate"));
    }
    Ok(())
}

fn tied_opening(publication: Position, fee: &MaterialCharge) -> bool {
    !fee.response && !fee.reference && fee.ms == publication.ms && fee.block != publication.block
}

// A paid request need not have a docket carrier. For ties that the
// compact journal cannot order, recover the same notice cutoff that
// MaterialOpened saw before the economic publication. Reopen one
// selected main debit per request, not one header per coordinate.
fn check_tied_openings(
    notice_end: u64,
    publication: Position,
    blue: u64,
    account: &MaterialAccount,
    mut score: impl FnMut(Hash64) -> io::Result<u64>,
) -> io::Result<()> {
    if publication.ms <= notice_end {
        return Ok(());
    }
    for fee in account.charges.values() {
        if tied_opening(publication, fee) && score(fee.block)? <= blue {
            return Err(invalid("Court request preceded the publication needed to admit it"));
        }
    }
    Ok(())
}

fn check_reference(main: &MaterialCharge, reference: &MaterialCharge) -> io::Result<()> {
    if main.reference
        || !reference.reference
        || main.input == reference.input
        || (main.block, main.daa, main.ms, main.response) != (reference.block, reference.daa, reference.ms, reference.response)
    {
        return Err(invalid("Court material reference differs from its paid turn"));
    }
    Ok(())
}

// The request and its separately charged reference may cover several
// coordinates. Deduct their exact pair once, using the actual selected
// order even when the DAA and millisecond clocks tie across the cut.
fn charge_failure(balances: &mut [u64; 2], cut: (u64, Hash64), block: (u64, Hash64), amount: u64) -> io::Result<()> {
    if amount == 0 || (cut.0 == block.0) != (cut.1 == block.1) {
        return Err(invalid("Court fee differs from selected failure edge"));
    }
    let slot = &mut balances[usize::from(block.0 > cut.0)];
    *slot = slot.checked_sub(amount).ok_or_else(|| invalid("Court fee exceeds its original failure balance"))?;
    Ok(())
}

fn empty_supplier_body(body: &Block) -> bool {
    body.transactions.len() == 1
        && body.transactions[0].is_coinbase()
        && kaspa_consensus_core::coinbase::coinbase_payload_extra_data(&body.transactions[0].payload)
            .is_some_and(|extra| extra.is_empty())
}

// The original assignment starts strictly after the request DAA.
// Only an answer sharing the turn DAA needs its precise order. A
// missing pre-floor header cannot attest to that order.
fn check_released_turn(
    request: CourtPointV3,
    end: u64,
    turn: (Hash64, u64, u64),
    reply: Option<CourtPointV3>,
    free: bool,
    tied_score: impl FnOnce(Hash64) -> io::Result<Option<u64>>,
) -> io::Result<()> {
    let (block, daa, blue) = turn;
    if !free || request.block == block || request.daa >= daa || daa >= end {
        return Err(invalid("released Court observation is not an empty original turn"));
    }
    if let Some(at) = reply
        && (at.block == block || at.daa < daa || at.daa == daa && tied_score(at.block)?.is_some_and(|score| score <= blue))
    {
        return Err(invalid("released Court answer does not follow its empty turn"));
    }
    Ok(())
}

// A retained empty service observation describes the original turn only.
// Both the request and a later answer can be in the same clock plateau.
fn check_empty_turn(request: u64, empty: u64, reply: Option<u64>, free: bool) -> io::Result<()> {
    if !free || empty <= request || reply.is_some_and(|b| b <= empty) {
        return Err(invalid("Court supplier turn differs from selected request, empty block or answer"));
    }
    Ok(())
}

fn paid_before_empty_turn(turn: (u64, Hash64), block: Hash64, score: impl FnOnce() -> io::Result<u64>) -> io::Result<bool> {
    let paid = score()?;
    if paid == turn.0 || block == turn.1 {
        return Err(invalid("Court response charge conflicts with an empty supplier turn"));
    }
    Ok(paid < turn.0)
}

// Below the pinned floor only compare headers for the exact IDs already
// committed in the selected account. Above it join the ordinary branch
// walk, including a different block at the floor DAA.
fn released_turn_score(
    floor: (Hash64, u64, u64),
    block: Hash64,
    daa: u64,
    checked: impl FnOnce() -> io::Result<u64>,
    retained: impl FnOnce() -> io::Result<u64>,
) -> io::Result<u64> {
    if block == floor.0 {
        return if daa == floor.1 { Ok(floor.2) } else { Err(invalid("Court supplier turn differs from the history floor")) };
    }
    if daa > floor.1 {
        let score = retained()?;
        return if score > floor.2 { Ok(score) } else { Err(invalid("Court supplier turn precedes its retained interval")) };
    }
    let score = checked()?;
    if score < floor.2 {
        return Ok(score);
    }
    if daa == floor.1 && score > floor.2 && retained()? == score {
        return Ok(score);
    }
    Err(invalid("Court supplier event conflicts with the pinned history floor"))
}

fn check_material_totals(
    account: &MaterialAccount,
    remaining: Option<[u64; 2]>,
    charges: usize,
    requests: usize,
    replies: usize,
) -> io::Result<()> {
    if remaining.is_some_and(|due| due != [0; 2])
        || charges != account.charges.len()
        || requests != account.duties.len()
        || replies != account.duties.values().filter(|d| d.reply.is_some()).count()
    {
        return Err(invalid("Court material archive does not cover the exact paid turns"));
    }
    Ok(())
}

// A material payment is spent on the outgoing edge of its carrier.
// Unlike an accepted First, the exact floor still has that edge if a
// selected child exists. Without one the tip custody check owns its
// unspent input. Never ask for an incoming edge below the floor.
fn material_fee_boundary(
    account: &MaterialAccount,
    floor: (Hash64, u64, u64),
    tip: Hash64,
    anchor: impl FnOnce(CourtPointV3) -> io::Result<bool>,
) -> io::Result<Option<CourtPointV3>> {
    let Some(fee) = account.charges.values().find(|fee| fee.block == floor.0) else { return Ok(None) };
    if fee.daa != floor.1 {
        return Err(invalid("Court material carrier differs from the pinned clock"));
    }
    let at = CourtPointV3 { block: fee.block, daa: fee.daa, ms: fee.ms };
    Ok((tip != floor.0 && anchor(at)?).then_some(at))
}

// An old Original may still have a paid request or reply in the
// retained suffix. An older request is not recharged for a later reply.
fn retained_material_fees(
    account: &MaterialAccount,
    floor: (Hash64, u64, u64),
    boundary: Option<CourtPointV3>,
    mut header: impl FnMut(Hash64) -> io::Result<(u64, u64)>,
    mut archived: impl FnMut(Hash64, &MaterialCharge, CourtPointV3) -> io::Result<()>,
    mut inspect: impl FnMut(Hash64, &MaterialCharge, CourtPointV3) -> io::Result<(usize, usize)>,
) -> io::Result<()> {
    let mut retained = |at: CourtPointV3| {
        if at.block == floor.0
            && let Some(pinned) = boundary
        {
            if at != pinned {
                return Err(invalid("Court material turn changed its pinned position"));
            }
            return Ok(true);
        }
        service_history_retained(at, floor, || {
            let (daa, blue) = header(at.block)?;
            if daa != at.daa {
                return Err(invalid("Court material payment differs from the boundary DAA"));
            }
            Ok(blue)
        })
    };
    let (mut charges, mut requests, mut replies) = (0usize, 0usize, 0usize);
    for duty in account.duties.values() {
        requests += usize::from(retained(duty.requested)?);
        if let Some(reply) = duty.reply {
            replies += usize::from(retained(reply)?);
        }
    }
    let (mut paid, mut opened, mut answered) = (0usize, 0usize, 0usize);
    for (&id, fee) in &account.charges {
        let at = CourtPointV3 { block: fee.block, daa: fee.daa, ms: fee.ms };
        if !retained(at)? {
            // A floor turn without its outgoing edge belongs to the
            // pre-spend checkpoint. Only older charges are archival.
            if at.block != floor.0 {
                archived(id, fee, at)?;
            }
            continue;
        }
        charges += 1;
        // The main body reopens its matching reference in the same
        // authenticated acceptance. A reference is never a second turn.
        if !fee.reference {
            let (legs, positions) = inspect(id, fee, at)?;
            paid = paid.checked_add(legs).ok_or_else(|| invalid("Court payment count overflow"))?;
            opened = opened.checked_add(positions).ok_or_else(|| invalid("Court opening count overflow"))?;
            answered += usize::from(fee.response);
        }
    }
    if (paid, opened, answered) != (charges, requests, replies) {
        return Err(invalid("Court material suffix does not cover the retained paid turns"));
    }
    Ok(())
}

fn material_pair(transactions: &[Transaction]) -> io::Result<(Moe2AwardReference, &Transaction, &Transaction)> {
    let mut records = transactions.iter().filter(|tx| {
        tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
            && [REQUEST_TAG, PUBLIC_END_REQUEST_TAG, REPLY_TAG].iter().any(|tag| tx.payload.starts_with(tag.as_slice()))
    });
    let main = records.next().ok_or_else(|| invalid("missing Court material transaction"))?;
    let (source, reference) = Moe2AwardSource::from_transactions_with_carrier(transactions.iter()).map_err(|e| invalid(e.reason()))?;
    if records.next().is_some() {
        return Err(invalid("multiple Court material transactions"));
    }
    Ok((source.reference, main, reference))
}

fn material_transactions(
    expected: Moe2AwardReference,
    transactions: &[Transaction],
    response: bool,
) -> io::Result<(&Transaction, &Transaction)> {
    let (source, main, reference) = material_pair(transactions)?;
    if main.payload.starts_with(REPLY_TAG) != response || source != expected {
        return Err(invalid("Court material request or response differs from claim"));
    }
    Ok((main, reference))
}

fn check_material_fee<'a>(
    expected: Moe2AwardReference,
    transactions: &'a [Transaction],
    account: &MaterialAccount,
    id: Hash64,
    fee: &MaterialCharge,
    trail: &mut material::Trail,
) -> io::Result<(&'a [u8], usize, u64)> {
    let (main, reference) = material_transactions(expected, transactions, fee.response)?;
    fee.check_signed_debit(main, id)?;
    // A reference is charged only if admission recorded its own native
    // payment. A bare reference remains a locator, never a second fee.
    let pair = account.charges.get(&reference.id());
    if let Some(other) = pair {
        check_reference(fee, other)?;
        other.check_signed_debit(reference, reference.id())?;
    }
    let debit = material::leg(transactions, main, id, fee)?;
    let extra = pair.map(|other| material::leg(transactions, reference, reference.id(), other)).transpose()?;
    if fee.response {
        trail.remember_as(fee.block, fee.daa, debit, extra, material::Purpose::Delivery(expected.claim))?;
    } else {
        trail.remember(fee.block, fee.daa, debit, extra)?;
    }
    let amount = fee.amount.checked_add(pair.map_or(0, |other| other.amount)).ok_or_else(|| invalid("Court fee overflow"))?;
    Ok((&main.payload, 1 + usize::from(pair.is_some()), amount))
}

enum Settlement<'a> {
    Accepted(Hash64),
    Pending(&'a super::TipInputs, &'a dyn Fn(TransactionOutpoint) -> io::Result<()>),
}

impl<'a> History<'a> {
    pub(super) fn new(vp: &'a VirtualStateProcessor, state: &PalwChainStateV2) -> io::Result<Self> {
        let tip = state.last_point().ok_or_else(|| invalid("Court restore missing selected tip"))?;
        let policy = vp.exec_schedule_policy_at(tip.daa_score).ok_or_else(|| invalid("Court restore missing selected schedule"))?;
        let elapsed = state.selected_rate_clock_ms()?.ok_or_else(|| invalid("Court restore missing selected cursor"))?;
        let clock = absolute(policy.rate_clock, elapsed)?;
        Ok(Self {
            vp,
            selected: round_restore::History::new(vp)?,
            tip: tip.block,
            clock,
            payments: Default::default(),
            materials: Default::default(),
            replacements: Default::default(),
            subject: None,
            fee_basis: None,
            ordinary: None,
            cash: Default::default(),
            publication_floor: None,
        })
    }

    pub(super) fn finish(
        self,
        state: &super::NativeChainStateV1,
        inputs: super::TipInputs,
        retired: &dyn Fn(TransactionOutpoint) -> io::Result<()>,
    ) -> io::Result<()> {
        self.walk(state, Settlement::Pending(&inputs, retired))?.finish()
    }

    pub(super) fn single_claim(vp: &'a VirtualStateProcessor, state: &PalwChainStateV2, claim: Hash64) -> io::Result<Self> {
        let mut audit = Self::new(vp, state)?;
        audit.cash = CourtPaymentAuditV3::for_claim(claim);
        audit.subject = Some(claim);
        audit.materials.scope(claim);
        Ok(audit)
    }

    pub(super) fn finish_native(
        self,
        state: &super::NativeChainStateV1,
        carriage: Hash64,
    ) -> io::Result<(OrdinaryFees, Option<MaterialFees>)> {
        let ordinary = self.ordinary.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no Court publication for this Claim"))?;
        let materials = self.fee_basis;
        self.walk(state, Settlement::Accepted(carriage))?.finish()?;
        Ok((ordinary, materials))
    }

    pub(super) fn finish_material(self, state: &super::NativeChainStateV1, carriage: Hash64) -> io::Result<MaterialFees> {
        let basis = self.fee_basis.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no material fees for this Claim"))?;
        self.walk(state, Settlement::Accepted(carriage))?.finish()?;
        Ok(basis)
    }

    pub(super) fn finish_ledger(
        self,
        state: &super::NativeChainStateV1,
        claim: Hash64,
        carriage: Hash64,
        committed_root: Hash64,
        parent_daa: u64,
    ) -> io::Result<kaspa_consensus_core::api::CourtServiceLedgerV3> {
        self.walk(state, Settlement::Accepted(carriage))?.finish_ledger(claim, committed_root, parent_daa)
    }

    fn walk(mut self, state: &super::NativeChainStateV1, settlement: Settlement<'_>) -> io::Result<CourtPaymentAuditV3> {
        let retired = match settlement {
            Settlement::Pending(_, check) => Some(check),
            // A historical query has no right to substitute today's
            // UTXOs. Its own selected edges still prove acceptance.
            Settlement::Accepted(_) => None,
        };
        if let Err(error) = self.reopen_replacements(state, retired) {
            if let Some(owner) = &self.publication_floor {
                self.vp.check_palw_historical_state_v1(owner)?;
            }
            return Err(error);
        }
        let mut cash = self.cash;
        let mut payments = self.payments.open(self.vp, state);
        let mut trail = self.materials;
        // The same supplier can reuse the change of a different Claim.
        // Join only after all live and released books have registered.
        let floor = self.selected.court_history_floor_v3();
        trail.connect(floor.1, || self.vp.gc2_declared_parent_inner_checked_v1(floor.0), |observe| {
            let visit = |block, daa, payer, points, gross| {
                if self.vp.is_consensus_exiting.load(std::sync::atomic::Ordering::Acquire) {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                observe(block, daa, payer, points, gross)
            };
            match self.subject {
                Some(claim) => state.visit_gc2_claim_funded_turns_v3(claim, visit),
                None => state.visit_gc2_funded_turns_v3(visit),
            }
        })?;
        // The block we undo carries the payment, but its immediate
        // selected child accepted it. Delay that child's UTXO read by
        // one step to join all payouts and material inputs in one scan.
        let mut accepting = match settlement {
            Settlement::Accepted(child) => Some(child),
            Settlement::Pending(inputs, _) => {
                trail.unspent_tip(self.tip, inputs)?;
                None // No synthetic child for a checkpoint or the virtual tip.
            }
        };
        let result = self.selected.finish_with_edges(self.tip, self.clock, |block, parent| {
            let additions = match parent {
                Some(prior) => payments.revert(block, prior, &mut cash)?,
                None => None, // The floor may supply a carrier but has no incoming journal.
            };
            if let Some(next) = accepting {
                trail.edge(self.vp, state, next, block, additions)?;
            }
            accepting = Some(block);
            Ok(())
        });
        if let Some(owner) = &self.publication_floor {
            self.vp.check_palw_historical_state_v1(owner)?;
        }
        result?;
        trail.finish()?;
        payments.finish()?;
        Ok(cash)
    }

    fn position(&mut self, at: CourtPointV3, from: u64, through: u64) -> io::Result<u64> {
        let header = self.vp.headers_store.get_header(at.block).map_err(reader_store_io_error)?;
        check_history_header_v1(&header, at.block)?;
        check_event(from, through, at.daa, None, header.daa_score, header.blue_score)?;
        let policy = self.vp.exec_schedule_policy_at(at.daa).ok_or_else(|| invalid("Court position precedes its schedule"))?;
        let when = match policy.rate_clock {
            Clock::SelectedPrefixMonotonicV2 { .. } => Some(round_restore::CutClock::Schedule(absolute(policy.rate_clock, at.ms)?)),
            Clock::SelectedParentTimestampV1 { .. } => {
                let parent = self.selected.court_parent(at.block)?;
                let prior = self.vp.headers_store.get_header(parent).map_err(reader_store_io_error)?;
                check_history_header_v1(&prior, parent)?;
                if policy.rate_clock.fold_elapsed_ms(None, prior.timestamp) != Some(at.ms) {
                    return Err(invalid("Court event differs from parent timestamp"));
                }
                Some(round_restore::CutClock::Raw(prior.timestamp))
            }
        };
        self.selected.court_event(at.block, at.daa, when)
    }

    fn first_at(&mut self, at: CourtPointV3, due: u64) -> io::Result<()> {
        if at.ms < due {
            return Err(invalid("Court sweep before deadline"));
        }
        let policy = self.vp.exec_schedule_policy_at(at.daa).ok_or_else(|| invalid("missing Court sweep clock"))?;
        match policy.rate_clock {
            Clock::SelectedPrefixMonotonicV2 { .. } => self.selected.crossing(at.block, at.daa, absolute(policy.rate_clock, due)?),
            Clock::SelectedParentTimestampV1 { .. } => {
                let prior = self.selected.court_parent(at.block)?;
                let before = self.selected.court_parent(prior)?;
                let h = self.vp.headers_store.get_header(before).map_err(reader_store_io_error)?;
                check_history_header_v1(&h, before)?;
                if policy.rate_clock.fold_elapsed_ms(None, h.timestamp).is_none_or(|p| p >= due) {
                    return Err(invalid("Court sweep follows an expired parent"));
                }
                Ok(())
            }
        }
    }

    pub(super) fn claim(
        &mut self,
        state: &PalwChainStateV2,
        row: SelectedCourtV3,
        limits: Limits,
        reference: Moe2AwardReference,
        original: &Block,
        through: u64,
        released: Option<&kaspa_consensus_core::palw_gc2::court_v3::ReleasedPaymentMaterial<'_>>,
    ) -> io::Result<()> {
        let from = row.original.daa;
        let origin = self.position(row.original, from, through)?;
        let close = reference.close;
        let exec_daa = self.vp.headers_store.get_daa_score(close).map_err(reader_store_io_error)?;
        let exec = self.selected.court_event(close, exec_daa, None)?;
        let receipt = state.tb1_exec_close_receipt(close).ok_or_else(|| invalid("Court lost its selected EXEC receipt"))?;
        if exec >= origin || exec_daa > from || self.selected.court_parent(close)? != receipt.selected_parent() {
            return Err(invalid("Court EXEC receipt differs from Original ancestry"));
        }
        let clock = self.filing_clock(row, limits, through, origin)?;
        let account = state
            .gc2_court_material_account_v3(row.claim)?
            .ok_or_else(|| invalid("retained GC2 Court lost its paid material account"))?;
        let mut material = None;
        let single = self.subject == Some(row.claim);
        let vp = self.vp;
        self.reconcile_payments(state, &clock, reference, &account, released.is_none(), |fee, at, body, packet| {
            if fee.response {
                match released {
                    Some(cut) if single => cut.check_reply_v3(&account, at, body)?,
                    Some(_) => return Err(invalid("archive lookup is restricted to one selected payment history")),
                    None => account.check_retained_reply_v3(state, row.claim, at, body)?,
                }
                Ok(0)
            } else {
                if material.is_none() {
                    material = OriginalMaterial::from_accepted(original, row.original.block).map_err(|e| match e {
                        NativeDecodeErrorV1::Resource(why) => io::Error::new(io::ErrorKind::WouldBlock, why),
                        NativeDecodeErrorV1::Decode(()) => invalid("Court material Original differs from its header"),
                    })?;
                }
                let source = material.as_ref().ok_or_else(|| invalid("Court material Original is unavailable"))?;
                let chain = vp.palw_network_domain_v2().as_bytes();
                account.check_retained_request_v3(state, source, &row, at, chain, body, packet)
            }
        })?;
        if let Some(claim) = self.subject {
            if claim != row.claim || self.fee_basis.is_some() {
                return Err(invalid("material history contains another Claim"));
            }
            self.fee_basis = account.fee_basis_v3(claim)?;
        }
        let mut published = false;
        state.visit_gc2_court_funding_v3(row.claim, |book, records, contract| {
            published = true;
            self.filings(state, &clock, &account, book, records, contract)
        })?;
        if !published && let Some(fixed) = account.failure {
            self.unpublished(state, &clock, fixed)?;
        }
        Ok(())
    }

    fn unpublished(&mut self, state: &PalwChainStateV2, clock: &FilingClock, fixed: FailureRecord) -> io::Result<()> {
        // Only the incoming Original delta proves that this Claim started
        // without a journal. Rewind even if the payout queue is empty.
        self.cash.include_unpublished(state, clock.row, fixed)?;
        self.payments.include(clock.history_start, clock.row.original.block)
    }

    // Selected G14 fees and funded reporter awards outlive the payload
    // lease. Use the same physical payment trails and original failure cut
    // on both sides of release. They never fund a provider's storage hold.
    fn reconcile_payments(
        &mut self,
        state: &PalwChainStateV2,
        clock: &FilingClock,
        reference: Moe2AwardReference,
        account: &MaterialAccount,
        retained: bool,
        mut inspect: impl FnMut(&MaterialCharge, CourtPointV3, &Block, &[u8]) -> io::Result<usize>,
    ) -> io::Result<()> {
        let FilingClock { row, history_start: origin, through, .. } = *clock;
        self.replacements.include(state, row, account, through, retained)?;
        self.direct_deposits(state, row, through, Some((reference, origin)), retained)?;
        // Each selected block has exactly one material transaction. Its
        // distinct ID and the canonical ordering within a request make
        // these counts exact without a second unbounded coordinate index.
        let mut failure = if let Some(f) = account.failure {
            let score = self.vp.headers_store.get_blue_score(f.fixed.block).map_err(reader_store_io_error)?;
            Some(((score, f.fixed.block), [f.native_fees_at_cut, f.native_fees_after_cut]))
        } else {
            None
        };
        let (mut charges, mut requests, mut replies) = (0usize, 0usize, 0usize);
        for (&id, fee) in account.charges.iter().filter(|(_, p)| !p.reference) {
            let at = CourtPointV3 { block: fee.block, daa: fee.daa, ms: fee.ms };
            let blue = if at == row.original { origin } else { self.position(at, row.original.daa, through)? };
            if blue < origin {
                return Err(invalid("Court charge precedes Original"));
            }
            let body = self.vp.restored_court_body_v3(state, at.block)?;
            let (packet, count, amount) = check_material_fee(reference, &body.transactions, account, id, fee, &mut self.materials)?;
            if let Some((cut, remaining)) = &mut failure {
                charge_failure(remaining, *cut, (blue, at.block), amount)?;
            }
            charges = charges.checked_add(count).ok_or_else(|| invalid("Court payment count overflow"))?;
            let count = inspect(fee, at, &body, packet)?;
            if fee.response {
                replies += 1;
            } else {
                requests = requests.checked_add(count).ok_or_else(|| invalid("Court opening count overflow"))?;
            }
        }
        check_material_totals(account, failure.map(|(_, remaining)| remaining), charges, requests, replies)?;
        check_material_order(row.original, origin, row.locked, account, |at| self.position(at, row.original.daa, through))?;
        // The native writer records a turn only for a selected coinbase-only
        // block with empty extra data. Never infer a charge from that block.
        let mut last_funded = None;
        for (&actor, duty) in &account.duties {
            let Some((block, daa)) = state.qf1_material_empty_block(row.claim, actor) else { continue };
            let body = self.vp.restored_court_body_v3(state, block)?;
            let blue = self.selected.court_event(block, daa, None)?;
            check_event(row.original.daa, through, daa, Some(blue), body.header.daa_score, body.header.blue_score)?;
            let score = |p: CourtPointV3| self.vp.headers_store.get_blue_score(p.block).map_err(reader_store_io_error);
            check_empty_turn(score(duty.requested)?, blue, duty.reply.map(score).transpose()?, empty_supplier_body(&body))?;
            if let Some((observed, _, _)) = state.qf1_material_turn_funding(row.claim, actor) {
                if observed != block {
                    return Err(invalid("Court funded turn refers to another observation"));
                }
                if last_funded.is_none_or(|(prior, _, _)| blue > prior) {
                    last_funded = Some((blue, block, daa));
                }
            }
        }
        if let Some((blue, block, daa)) = last_funded {
            let grant = state.qf1_supplier_funding(row.claim).ok_or_else(|| invalid("Court funded turn lost its fee grant"))?;
            account.check_funded_response_allowance_v3(grant, daa, |paid| {
                paid_before_empty_turn((blue, block), paid, || {
                    self.vp.headers_store.get_blue_score(paid).map_err(reader_store_io_error)
                })
            })?;
        }
        if let Some((decision, _)) = row.adverse {
            let blue = self.vp.headers_store.get_blue_score(decision.block).map_err(reader_store_io_error)?;
            self.include_ruling(state, row.claim, decision, blue)?;
        }
        Ok(())
    }

    fn include_ruling(&mut self, state: &PalwChainStateV2, claim: Hash64, decision: CourtPointV3, blue: u64) -> io::Result<()> {
        // The lot and consumed offence precede the reporter sweep.
        // Always include their actual edge, even with no funded debt.
        self.cash.include_reporters(state, claim, decision)?;
        self.payments.include(blue, decision.block)
    }

    fn filing_clock(&mut self, row: SelectedCourtV3, limits: Limits, through: u64, origin: u64) -> io::Result<FilingClock> {
        let from = row.original.daa;
        // C1 may precede the first supplier receipt, never panel approval.
        // DAA and RateClock can both tie across selected blocks.
        let approval = row.g14.map(|(p, _)| self.position(p, from, through)).transpose()?;
        let certified = row.certificate.map(|(p, _)| self.position(p, from, through)).transpose()?;
        if approval.is_some_and(|at| at < origin) || certified.is_some_and(|at| approval.is_none_or(|g| at < g)) {
            return Err(invalid("Court approval or certificate precedes its selected prerequisite"));
        }
        if let Some((at, _)) = row.adverse
            && self.position(at, from, through)? < origin
        {
            return Err(invalid("Court decision precedes Original on the selected branch"));
        }
        self.service_cuts(row, limits, through, origin)?;
        Ok(FilingClock {
            row,
            history_start: origin,
            boundary_publications: 0,
            checked_economic: None,
            approval: approval.map(ServiceOrder::At),
            certified: certified.map(ServiceOrder::At),
            through,
        })
    }

    fn service_cuts(&mut self, row: SelectedCourtV3, limits: Limits, through: u64, earliest: u64) -> io::Result<()> {
        for at in [row.missed.map(|p| p.0), row.locked].into_iter().flatten() {
            if self.position(at, row.original.daa, through)? < earliest {
                return Err(invalid("Court decision precedes retained service history"));
            }
        }
        // A newly accepted Original is itself the first possible cut.
        if let Some((at, _)) = row.missed
            && at.block != row.original.block
        {
            self.first_at(at, limits.publication_ms.checked_add(1).ok_or_else(|| invalid("Court publication boundary overflow"))?)?;
        }
        if let Some(at) = row.locked
            && at.block != row.original.block
        {
            self.first_at(at, limits.lock_ms)?;
        }
        Ok(())
    }

    fn anchor_service(&mut self, floor: (Hash64, u64, u64), point: CourtPointV3) -> io::Result<bool> {
        if (point.block, point.daa) != (floor.0, floor.1) {
            return Err(invalid("Court payment endpoint differs from the pinned floor"));
        }
        let policy = self.vp.exec_schedule_policy_at(floor.1).ok_or_else(|| invalid("missing Court boundary schedule"))?;
        // A raw V1 timestamp would require a parent below the floor.
        if !matches!(policy.rate_clock, Clock::SelectedPrefixMonotonicV2 { .. }) {
            return Ok(false);
        }
        if self.payments.anchor(point, floor.2)? {
            self.selected.court_payment_floor_v3(floor, absolute(policy.rate_clock, point.ms)?)?;
        }
        Ok(true)
    }

    // A retired material cache is neither a payout nor a requirement to
    // recover old EXEC tensors. Only reopen the signed filings, selected
    // funding, deadlines, physical deposit and native payment history.
    pub(super) fn post_custody(
        &mut self,
        state: &PalwChainStateV2,
        row: SelectedCourtV3,
        history: Released<'_>,
        through: u64,
    ) -> io::Result<()> {
        if self.subject.is_some() {
            return Err(invalid("unexpected Court service history outside custody"));
        }
        let limits = match &history {
            Released::Published(book, records, contract) if row.claim == book.times.claim && !records.is_empty() => contract.limits,
            Released::Unpublished(limits) if row.missed.is_some() && row.locked.is_some() => *limits,
            _ => return Err(invalid("missing Court publication or selected failure")),
        };
        let floor = self.selected.court_history_floor_v3();
        let origin = if service_history_retained(row.original, floor, || {
            let header = self.vp.headers_store.get_header(row.original.block).map_err(reader_store_io_error)?;
            check_history_header_v1(&header, row.original.block)?;
            if header.daa_score != row.original.daa {
                return Err(invalid("released Court Original disagrees with its selected DAA"));
            }
            Ok(header.blue_score)
        })? {
            self.position(row.original, row.original.daa, through)?
        } else if service_from_boundary(row, floor, matches!(&history, Released::Published(..))) {
            if !self.anchor_service(floor, row.original)? {
                return self.retained_suppliers(state, row, history, through);
            }
            floor.2
        } else {
            return self.retained_suppliers(state, row, history, through);
        };
        let clock = self.filing_clock(row, limits, through, origin)?;
        let account = state.gc2_court_material_account_v3(row.claim)?.ok_or_else(|| invalid("missing Court release account"))?;
        let reference = state.gc2_post_custody_reference_v3(&row)?;
        let chain = self.vp.palw_network_domain_v2().as_bytes();
        self.reconcile_payments(state, &clock, reference, &account, false, |_, at, body, packet| {
            account.check_post_custody_turn_v3(state, &row, at, chain, body, packet)
        })?;
        match history {
            Released::Published(book, records, contract) => self.filings(state, &clock, &account, book, records, contract),
            Released::Unpublished(_) => {
                let fixed = account.failure.ok_or_else(|| invalid("released Court lacks its original failure cut"))?;
                // A live claim already opens EXEC before Original. Once
                // custody ends, Original itself can be the oldest event.
                // Include its incoming edge even if the miss and lock
                // were in the very same selected update.
                self.selected.court_debit_parent_v3(row.original.block, origin)?;
                self.unpublished(state, &clock, fixed)
            }
        }
    }

    // Publications and direct replacements share one authenticated
    // floor owner. The caller rechecks the historical generation before
    // releasing any results.
    fn court_floor_snapshot(&mut self) -> io::Result<&PalwHistoricalStateV1> {
        let floor = self.selected.court_history_floor_v3();
        if self.publication_floor.is_none() {
            self.publication_floor = Some(self.vp.palw_historical_state_checked_v1(floor.0)?);
        }
        let owner = self.publication_floor.as_ref().ok_or_else(|| invalid("missing Court history floor owner"))?;
        if owner.state().last_point().map(|p| (p.block, p.daa_score, p.blue_score)) != Some(floor)
            || self.vp.gc2_palw_inner_root_checked_v1(floor.0)? != owner.inner_root()
        {
            return Err(invalid("Court snapshot differs from the retained floor"));
        }
        Ok(owner)
    }

    fn published_by_floor(
        &mut self,
        tip: &PalwChainStateV2,
        row: SelectedCourtV3,
        book: &Book,
        records: &[Carrier],
        contract: &Contract,
        failure: Option<FailureRecord>,
        through: u64,
    ) -> io::Result<Option<PinnedBook>> {
        let floor = self.selected.court_history_floor_v3();
        let vp = self.vp;
        let owner = self.court_floor_snapshot()?;
        let state = owner.state_owner();
        let result = (|| {
            let mut present = None;
            state.visit_gc2_court_funding_v3(row.claim, |old, prefix, terms| {
                if terms != contract
                    || old.times.g14 != book.times.g14
                    || old.times.economic.is_some_and(|w| Some(w) != book.times.economic)
                    || prefix.is_empty()
                    || !records.starts_with(prefix)
                {
                    return Err(invalid("Court publication differs from its signed prefix at the retained floor"));
                }
                let prior =
                    state.gc2_selected_court_v3(row.claim)?.ok_or_else(|| invalid("Court publication lost its selected origin"))?;
                check_publication_generation(row, prior)?;
                let ms =
                    state.selected_rate_clock_ms()?.ok_or_else(|| missing_history_v1("pinned Court book lacks its selected clock"))?;
                let point = CourtPointV3 { block: floor.0, daa: floor.1, ms };
                if !old.entries.is_empty() && self.tip != floor.0 {
                    if old.releases.iter().any(|(case, release)| book.releases.get(case) != Some(release)) {
                        return Err(invalid("Court payment changed a previously released generation"));
                    }
                    if self.anchor_service(floor, point)? {
                        let retained = &records[prefix.len()..];
                        funded_boundary(point, prefix[prefix.len() - 1].position(), retained.first().map(Carrier::position))?;
                        self.payments.funded_boundary(point)?.include_funded_suffix(tip, book, records, terms, &prior, failure)?;
                        if !retained.is_empty() {
                            self.carrier_debits(tip, retained, floor.2, floor.1, through)?.finish_after_funded_prefix(prefix)?;
                        }
                        // Previously committed cuts have no incoming
                        // edge. Verify every later quiet sweep, including
                        // the release of an upload started before pruning.
                        let mut later = row;
                        if prior.missed.is_some() {
                            later.missed = None;
                        }
                        if prior.locked.is_some() {
                            later.locked = None;
                        }
                        self.service_cuts(later, terms.limits, through, floor.2)?;
                        self.release_history(row, book, through, Some(old))?;
                    }
                    // No incoming debit for the earlier First. Never add
                    // this book to the complete source/payment totals.
                    present = Some(PinnedBook::Outside);
                    return Ok(());
                }
                present = Some(pinned_book(
                    point,
                    prior,
                    old.times.g14.ok_or_else(|| invalid("pinned Court book lost its publication"))?.origin,
                    old.times.economic.map(|w| w.origin),
                    !old.entries.is_empty() || !old.releases.is_empty(),
                    prefix.iter().map(Carrier::position),
                )?);
                Ok(())
            })?;
            Ok(present)
        })();
        let owner = self.publication_floor.as_ref().ok_or_else(|| invalid("missing Court history floor owner"))?;
        vp.check_palw_historical_state_v1(owner)?;
        result
    }

    // The signed lease and approvals were checked at the docket boundary.
    // A retained G14 approval covers the entire later service ledger,
    // even when earlier Original and material history are out of range.
    fn retained_suppliers(
        &mut self,
        state: &PalwChainStateV2,
        row: SelectedCourtV3,
        history: Released<'_>,
        through: u64,
    ) -> io::Result<()> {
        let floor = self.selected.court_history_floor_v3();
        let account = state.gc2_court_material_account_v3(row.claim)?.ok_or_else(|| invalid("missing Court release account"))?;
        let vp = self.vp;
        let header = |id| -> io::Result<(u64, u64)> {
            let h = vp.headers_store.get_header(id).map_err(reader_store_io_error)?;
            check_history_header_v1(&h, id)?;
            Ok((h.daa_score, h.blue_score))
        };
        if self.tip != floor.0 {
            let owner = self.court_floor_snapshot()?.state_owner();
            let result = state.check_gc2_supplier_prefix_v3(&row, &owner, |block, daa, ms| {
                if self.vp.is_consensus_exiting.load(std::sync::atomic::Ordering::Acquire) {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                if block == floor.0 || daa < floor.1 || daa > through {
                    return Err(invalid("new supplier observation is outside the retained suffix"));
                }
                // The fee and empty-turn readers below already queue each
                // physical event once. Only the cuts can lack a carrier.
                let point = ms.map(|ms| CourtPointV3 { block, daa, ms });
                let score = if let Some(at) = point
                    && (row.locked == Some(at) || row.missed.is_some_and(|m| m.0 == at))
                {
                    self.position(at, floor.1, through)?
                } else {
                    let (actual, score) = header(block)?;
                    if actual != daa {
                        return Err(invalid("supplier observation changed its original DAA"));
                    }
                    score
                };
                if score <= floor.2 {
                    return Err(invalid("new supplier observation precedes its pinned account"));
                }
                Ok(score)
            });
            let pin = self.publication_floor.as_ref().ok_or_else(|| invalid("missing supplier checkpoint owner"))?;
            self.vp.check_palw_historical_state_v1(pin)?;
            result?;
        }
        self.replacements.include(state, row, &account, through, false)?;
        self.direct_deposits(state, row, through, None, false)?;
        // Even a claim without a Publish can own paid material turns.
        // Keep them on the shared selected walk: payment occurs on the
        // next selected child, not in the block carrying the request.
        let boundary = material_fee_boundary(&account, floor, self.tip, |at| self.anchor_service(floor, at))?;
        let reference = std::cell::Cell::new(None);
        let original = || -> io::Result<Moe2AwardReference> {
            if let Some(value) = reference.get() {
                return Ok(value);
            }
            let value = state.gc2_post_custody_reference_v3(&row)?;
            reference.set(Some(value));
            Ok(value)
        };
        let mut archived = std::mem::take(&mut self.materials.archived);
        retained_material_fees(
            &account,
            floor,
            boundary,
            header,
            |id, fee, at| {
                // Even if its accepting child is no longer available, the
                // charge still names a signed debit in the original body.
                // Verify each distinct leg once, never add it to the debit
                // trail, and never infer payment from the signature.
                let Some(body) = vp.archived_court_body_v3(state, at.block)? else { return Ok(()) };
                check_history_header_v1(&body.header, at.block)?;
                check_event(row.original.daa, through, at.daa, None, body.header.daa_score, body.header.blue_score)?;
                if body.header.blue_score >= floor.2 {
                    return Err(invalid("archived Court charge does not precede the retained boundary"));
                }
                let (main, extra) = material_transactions(original()?, &body.transactions, fee.response)?;
                let tx = if fee.reference {
                    let paired = account.charges.get(&main.id()).ok_or_else(|| invalid("archived reference lacks its main charge"))?;
                    check_reference(paired, fee)?;
                    fee.check_signed_debit(extra, id)?;
                    extra
                } else {
                    fee.check_signed_debit(main, id)?;
                    let chain = vp.palw_network_domain_v2().as_bytes();
                    account.check_post_custody_turn_v3(state, &row, at, chain, &body, &main.payload)?;
                    main
                };
                archived.remember(material::leg(&body.transactions, tx, id, fee)?, at.block, at.daa, body.header.blue_score)
            },
            |id, fee, at| {
                if Some(at) != boundary && self.position(at, row.original.daa, through)? <= floor.2 {
                    return Err(invalid("Court material payment precedes the retained interval"));
                }
                let original = original()?;
                let body = vp.restored_court_body_v3(state, at.block)?;
                let (packet, charges, _) = check_material_fee(original, &body.transactions, &account, id, fee, &mut self.materials)?;
                let chain = vp.palw_network_domain_v2().as_bytes();
                let requests = account.check_post_custody_turn_v3(state, &row, at, chain, &body, packet)?;
                Ok((charges, requests))
            },
        )?;
        self.materials.archived = archived;
        // Neither an unpublished failure nor an older funded book can
        // exclude a later selected ruling. No earlier carrier is assured
        // on this branch, so retain its predecessor as the stopping point.
        if let Some((decision, _)) = row.adverse
            && retained_ruling(row.original, decision, floor, header)?
        {
            let blue = self.position(decision, row.original.daa, through)?;
            self.selected.court_debit_parent_v3(decision.block, blue)?;
            self.include_ruling(state, row.claim, decision, blue)?;
        }
        // Keep the observation separate from the later fee. Even an
        // unfunded empty turn has an original body; an assignment or
        // payment alone cannot establish that the slot was free.
        for (&actor, duty) in &account.duties {
            let Some((block, daa)) = state.qf1_material_empty_block(row.claim, actor) else { continue };
            let retained = after_floor(block, daa, floor, || {
                let (actual, score) = header(block)?;
                if actual != daa {
                    return Err(invalid("supplier turn disagrees with the history boundary DAA"));
                }
                Ok(score)
            })?;
            let body = if retained {
                vp.restored_court_body_v3(state, block)?
            } else {
                let Some(body) = vp.archived_court_body_v3(state, block)? else { continue };
                body
            };
            check_history_header_v1(&body.header, block)?;
            let blue =
                released_turn_score(floor, block, daa, || Ok(body.header.blue_score), || self.selected.court_event(block, daa, None))?;
            check_event(row.original.daa, through, daa, Some(blue), body.header.daa_score, body.header.blue_score)?;
            check_released_turn(
                duty.requested,
                duty.deadline_exclusive_daa,
                (block, daa, blue),
                duty.reply,
                empty_supplier_body(&body),
                |id| {
                    let Some((actual, score)) = publication_header(id, header(id), || Ok(daa < floor.1))? else { return Ok(None) };
                    if actual != daa {
                        return Err(invalid("supplier answer changed its tied DAA"));
                    }
                    Ok(Some(score))
                },
            )?;
        }
        if let Some((block, daa)) = account.released_funded_tie_v3(state, row.claim)? {
            let grant = state.qf1_supplier_funding(row.claim).ok_or_else(|| invalid("Court funded turn lost its fee grant"))?;
            let mut score = |id| {
                released_turn_score(
                    floor,
                    id,
                    daa,
                    || {
                        let header = vp.headers_store.get_header(id).map_err(reader_store_io_error)?;
                        check_history_header_v1(&header, id)?;
                        check_event(row.original.daa, through, daa, None, header.daa_score, header.blue_score)?;
                        Ok(header.blue_score)
                    },
                    || self.selected.court_event(id, daa, None),
                )
            };
            let turn = (score(block)?, block);
            account.check_funded_response_allowance_v3(grant, daa, |paid| paid_before_empty_turn(turn, paid, || score(paid)))?;
        }
        let Released::Published(book, records, contract) = history else { return Ok(()) };
        // The exact checkpoint has no incoming delta or later drain.
        // Its own newly admitted credits must still be on the queue.
        if self.tip == floor.0 && !book.entries.is_empty() {
            let ms = state.selected_rate_clock_ms()?.ok_or_else(|| missing_history_v1("funded checkpoint lacks its clock"))?;
            let point = CourtPointV3 { block: floor.0, daa: floor.1, ms };
            if self.anchor_service(floor, point)? {
                self.payments.funded_boundary(point)?.include(state, book, records, contract, None)?;
            }
        }
        let score = |at: CourtPointV3| -> io::Result<u64> {
            let (daa, blue) = header(at.block)?;
            check_event(row.original.daa, through, at.daa, None, daa, blue)?;
            Ok(blue)
        };
        let publication = book.times.g14.ok_or_else(|| invalid("missing G14 publication"))?.origin;
        let mut pinned = None;
        let mut checked_economic = None;
        let (start, earliest, approval, boundary_publications) = if let Some(start) = retained_supplier_start(row, floor, score)? {
            let blue = self.position(start, row.original.daa, through)?;
            (start, blue, ServiceOrder::At(blue), 0)
        } else if let Some(start) = supplier_boundary(row, floor, publication) {
            if !self.anchor_service(floor, start)? {
                return Ok(());
            }
            (start, floor.2, ServiceOrder::At(floor.2), 0)
        } else if let Some((start, count)) = boundary_publications(
            floor,
            publication,
            book.times.economic.map(|w| w.origin),
            || book.entries.values().any(|entry| entry.origin.block == floor.0),
            records.iter().map(Carrier::position),
        )? {
            let (at, _) = row.g14.ok_or_else(|| invalid("Court boundary lacks its G14 approval"))?;
            if at.ms > start.ms || at.block == start.block && at != start {
                return Err(invalid("Court boundary publication precedes its G14 approval"));
            }
            if book.entries.is_empty() && account.failure.is_none()
                || [row.missed.map(|p| p.0), row.locked].into_iter().flatten().any(|cut| cut.block == floor.0)
                || !self.anchor_service(floor, start)?
            {
                return Ok(());
            }
            let approval = if at == start { ServiceOrder::At(floor.2) } else { ServiceOrder::BeforeFloor };
            (start, floor.2, approval, count)
        } else if let Some((start, blue)) = retained_publication(row, floor, publication, header, || {
            pinned = self.published_by_floor(state, row, book, records, contract, account.failure, through)?;
            Ok(pinned.is_some())
        })? {
            (start, blue, ServiceOrder::BeforeFloor, 0)
        } else if let Some(PinnedBook::BeforeFirst { point, publications, .. }) = pinned {
            if book.entries.is_empty() && account.failure.is_none() {
                return Ok(());
            }
            if publications == 2
                && let Some(window) = book.times.economic
                && window.origin.block != floor.0
            {
                let (cert, _) = row.certificate.ok_or_else(|| invalid("pinned economic opening lost its C1 marker"))?;
                let notice = book.times.g14.ok_or_else(|| invalid("missing G14 publication"))?.notice_end;
                if !earlier_economic(floor, cert, window.origin, notice, &account, header)? {
                    return Ok(());
                }
                checked_economic = Some(window.origin);
            }
            if !self.anchor_service(floor, point)? {
                return Ok(());
            }
            (point, floor.2, ServiceOrder::BeforeFloor, publications)
        } else {
            // A First can share the floor with Publish. A prior decision
            // can also end the full-ledger search before it opens the
            // snapshot. In both cases check the retained suffix once.
            if pinned.is_none() && !book.entries.is_empty() && self.tip != floor.0 {
                let present = self.published_by_floor(state, row, book, records, contract, account.failure, through)?;
                if present.is_none()
                    && (publication.block == floor.0 || book.entries.values().any(|entry| entry.origin.block == floor.0))
                {
                    return Err(missing_history_v1("Court payment boundary lacks its signed publication"));
                }
            }
            return Ok(());
        };
        // C1 may precede the first Publish. Only the already checked
        // pre-floor approval branch permits a certificate in that prefix.
        let certified = if let Some((at, _)) = row.certificate {
            let known = matches!(pinned, Some(PinnedBook::BeforeFirst { certified: true, .. }));
            if known && at.block == floor.0 && at != start {
                return Err(invalid("pinned certificate differs from its selected boundary clock"));
            }
            Some(if known && at.block != floor.0 {
                if at.daa > floor.1 || at.ms > start.ms {
                    return Err(invalid("pinned Court certificate follows the retained boundary"));
                }
                ServiceOrder::BeforeFloor
            } else if at == start {
                ServiceOrder::At(earliest)
            } else if approval == ServiceOrder::BeforeFloor && !service_history_retained(at, floor, || score(at))? {
                if at.block == floor.0 { ServiceOrder::At(floor.2) } else { ServiceOrder::BeforeFloor }
            } else {
                let from = if approval == ServiceOrder::BeforeFloor { row.original.daa } else { start.daa };
                ServiceOrder::At(self.position(at, from, through)?)
            })
        } else {
            None
        };
        if let Some(PinnedBook::BeforeFirst { certified: present, .. }) = pinned
            && present != certified.is_some_and(|order| order <= ServiceOrder::At(floor.2))
        {
            return Err(invalid("Court certificate is missing from the pinned prefix"));
        }
        // Only a retained start can have an incoming First debit. The
        // boundary case above has already excluded every such deposit.
        self.service_cuts(row, contract.limits, through, earliest)?;
        if book.entries.values().any(|entry| entry.origin.block == start.block) {
            self.selected.court_debit_parent_v3(start.block, earliest)?;
        }
        let clock = FilingClock {
            row,
            history_start: floor.2,
            boundary_publications,
            checked_economic,
            approval: Some(approval),
            certified,
            through,
        };
        self.filings(state, &clock, &account, book, records, contract)
    }

    fn check_publications(&self, book: &Book, clock: &FilingClock, account: &MaterialAccount) -> io::Result<()> {
        let FilingClock { boundary_publications, checked_economic, approval, certified, .. } = *clock;
        let g14 = approval.ok_or_else(|| invalid("Court docket lacks G14 approval"))?;
        let score = |block| self.vp.headers_store.get_blue_score(block).map_err(reader_store_io_error);
        let start = book.times.g14.ok_or_else(|| invalid("Court docket lost its first G14 publication"))?;
        let economic = if let Some(checked) = checked_economic {
            if boundary_publications != 2
                || book.times.economic.map(|w| w.origin) != Some(checked)
                || certified != Some(ServiceOrder::BeforeFloor)
                || g14 != ServiceOrder::BeforeFloor
            {
                return Err(invalid("pinned economic order differs from the selected receipt"));
            }
            // Both publications precede this rewind. Their actual prefix
            // and ordering were verified before the payment anchor opened.
            None
        } else if let Some(window) = book.times.economic {
            let blue = score(window.origin.block)?;
            check_tied_openings(start.notice_end, window.origin, blue, account, &score)?;
            Some(blue)
        } else {
            None
        };
        // A pruned first Publish is already authenticated in the signed
        // prefix. Never use the checkpoint's score as its acceptance.
        let publication = if boundary_publications != 0 && start.origin.block != self.selected.court_history_floor_v3().0 {
            ServiceOrder::BeforeFloor
        } else {
            ServiceOrder::At(score(start.origin.block)?)
        };
        check_publication_order(g14, publication, certified, economic)
    }

    fn carrier_debits<'r>(
        &mut self,
        state: &PalwChainStateV2,
        records: &'r [Carrier],
        after: u64,
        from: u64,
        through: u64,
    ) -> io::Result<OrdinaryMeter<'r>> {
        let mut meter = OrdinaryMeter::new(records)?;
        let mut last = after;
        for group in records.chunk_by(|a, b| a.position().block == b.position().block) {
            let at = group[0].position();
            let daa = self.vp.headers_store.get_daa_score(at.block).map_err(reader_store_io_error)?;
            let blue = self.position(CourtPointV3 { block: at.block, daa, ms: at.ms }, from, through)?;
            last = next_group(last, blue)?;
            self.carriers(state, at.block, group, &mut meter)?;
        }
        Ok(meter)
    }

    fn filings(
        &mut self,
        state: &PalwChainStateV2,
        clock: &FilingClock,
        account: &MaterialAccount,
        book: &Book,
        records: &[Carrier],
        contract: &Contract,
    ) -> io::Result<()> {
        let FilingClock { row, history_start, boundary_publications, through, .. } = *clock;
        let from = row.original.daa;
        let score = |block| self.vp.headers_store.get_blue_score(block).map_err(reader_store_io_error);
        self.check_publications(book, clock, account)?;
        let failure = account.failure;
        self.cash.include(state, book, records, contract, failure)?;
        // Even if every First came later, the empty inventory at the
        // original miss must be reopened on this same selected path.
        if let Some(f) = failure {
            self.payments.include(score(f.fixed.block)?, f.fixed.block)?;
        }
        for entry in book.entries.values() {
            self.payments.include(score(entry.origin.block)?, entry.origin.block)?;
        }
        if boundary_publications == 0 {
            let ordinary = self.carrier_debits(state, records, history_start, from, through)?.finish()?;
            if self.subject.is_some() && self.ordinary.replace(ordinary).is_some() {
                return Err(invalid("duplicate native Court fee inventory"));
            }
        } else {
            let retained = records.get(boundary_publications..).ok_or_else(|| invalid("Court boundary exceeds signed book"))?;
            if !retained.is_empty() {
                self.carrier_debits(state, retained, history_start, from, through)?
                    .finish_after_publications(boundary_publications as u64)?;
            }
        }
        self.release_history(row, book, through, None)
    }

    fn release_history(&mut self, row: SelectedCourtV3, book: &Book, through: u64, prior: Option<&Book>) -> io::Result<()> {
        for release in book.releases.values() {
            if prior.is_some_and(|old| old.releases.contains_key(&release.case)) {
                continue;
            }
            let at = release.accepted;
            let daa = self.vp.headers_store.get_daa_score(at.block).map_err(reader_store_io_error)?;
            let blue = self.position(CourtPointV3 { block: at.block, daa, ms: at.ms }, row.original.daa, through)?;
            let entry = book.entries.get(&release.case).ok_or_else(|| invalid("Court release missing original filing"))?;
            let part = entry.parts.last().ok_or_else(|| invalid("Court release missing paid prefix"))?;
            let cut = CourtPointV3 { block: at.block, daa, ms: at.ms };
            match release.status {
                Status::Abandoned => {
                    self.first_at(cut, entry.next_end.checked_add(1).ok_or_else(|| invalid("Court upload boundary overflow"))?)?
                }
                Status::Inconclusive if Some(cut) != row.locked => {
                    return Err(invalid("Court release differs from locked decision"));
                }
                _ => {}
            }
            // A last part already in the signed prefix necessarily
            // precedes this selected release. Its header may be pruned.
            if prior.and_then(|old| old.entries.get(&release.case)).and_then(|e| e.parts.last()) == Some(part) {
                continue;
            }
            let head = self.vp.headers_store.get_header(part.accepted.block).map_err(reader_store_io_error)?;
            if blue < head.blue_score {
                return Err(invalid("Court release precedes last paid part"));
            }
        }
        Ok(())
    }

    fn carriers(&self, state: &PalwChainStateV2, block: Hash64, records: &[Carrier], meter: &mut OrdinaryMeter<'_>) -> io::Result<()> {
        let read = |id| self.vp.restored_court_body_v3(state, id);
        let accepting = read(block)?;
        let coinbase = accepting
            .transactions
            .first()
            .filter(|tx| tx.is_coinbase() && tx.id_is_current())
            .ok_or_else(|| invalid("Court accepting block has no valid coinbase"))?;
        let _lease = self.vp.coinbase_manager.reserve_coinbase_payload_decode_v2(&coinbase.payload).map_err(|e| match e {
            NativeDecodeErrorV1::Resource(why) => io::Error::new(io::ErrorKind::WouldBlock, why),
            NativeDecodeErrorV1::Decode(_) => invalid("Court accepting coinbase malformed"),
        })?;
        let data = self
            .vp
            .coinbase_manager
            .deserialize_coinbase_payload(&coinbase.payload)
            .map_err(|_| invalid("Court accepting payee malformed"))?;
        self.vp.with_accepted_link_inner_v1(block, |link, accepted| {
            let mut originals = funding::Funding::new(records.len())?;
            for group in records.chunk_by(|a, b| a.position().group == b.position().group) {
                let source = group[0].accepted_source(link.profile(), block, accepted)?;
                let body = read(source)?;
                check_history_header_v1(&body.header, source)?;
                for record in group {
                    if record.accepted_source(link.profile(), block, accepted)? != source {
                        return Err(invalid("Court contributor changed within acceptance group"));
                    }
                    let tx = body
                        .transactions
                        .get(record.position().order as usize)
                        .ok_or_else(|| invalid("Court transaction outside contributor body"))?;
                    record.check_retained_transaction(source, body.header.daa_score, tx, &data.miner_data.script_public_key)?;
                    originals.remember(record, tx)?;
                }
            }
            originals.check(self.vp, link, accepted, records, meter, accepting.header.daa_score, read)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn post_custody_payments_reopen_only_on_the_retained_side_of_the_pinned_floor() {
        let h = Hash64::from_u64_word;
        let floor = (h(50), 40, 90);
        let at = |n, daa| CourtPointV3 { block: h(n), daa, ms: 900 };
        assert!(!service_history_retained(at(49, 39), floor, || panic!("pruned header")).unwrap());
        assert!(!service_history_retained(at(50, 40), floor, || panic!("floor itself")).unwrap());
        assert!(service_history_retained(at(50, 41), floor, || Ok(90)).is_err());
        assert!(service_history_retained(at(51, 41), floor, || panic!("strictly newer")).unwrap());
        // DAA ties allow both an older generation and a newer one.
        assert!(!service_history_retained(at(49, 40), floor, || Ok(89)).unwrap());
        let tied = at(51, 40);
        let missing = service_history_retained(tied, floor, || Err(io::ErrorKind::WouldBlock.into()));
        assert_eq!(missing.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        let sibling = service_history_retained(tied, floor, || Ok(90));
        assert_eq!(sibling.unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert!(service_history_retained(tied, floor, || Ok(91)).unwrap());
    }

    #[test]
    fn released_ruling_reopens_after_pruned_original_even_without_a_retained_filing() {
        let h = Hash64::from_u64_word;
        let floor = (h(50), 40, 90);
        let at = |n, daa| CourtPointV3 { block: h(n), daa, ms: 900 };
        let original = at(38, 37);
        let boundary = at(50, 40);
        let tied = at(51, 40);
        assert!(!retained_ruling(original, at(39, 38), floor, |_| panic!("pruned ruling")).unwrap());
        assert!(!retained_ruling(original, boundary, floor, |_| panic!("no incoming award")).unwrap());
        assert!(retained_ruling(original, at(52, 41), floor, |_| panic!("strict DAA")).unwrap());
        let read = |result| {
            retained_ruling(original, tied, floor, |block| {
                assert_eq!(block, tied.block);
                result
            })
        };
        assert_eq!(read(Err(io::ErrorKind::WouldBlock.into())).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(read(Ok((41, 91))).is_err());
        assert!(read(Ok((40, 90))).is_err());
        assert!(!read(Ok((40, 89))).unwrap());
        assert!(read(Ok((40, 91))).unwrap());
        assert!(retained_ruling(boundary, tied, floor, |_| Ok((40, 89))).is_err());
        assert!(retained_ruling(original, CourtPointV3 { ms: 899, ..tied }, floor, |_| panic!()).is_err());
    }

    #[test]
    fn pruned_original_still_reopens_a_retained_supplier_approval_without_creating_a_payment_anchor() {
        let h = Hash64::from_u64_word;
        let floor = (h(50), 40, 90);
        let at = |n, daa| CourtPointV3 { block: h(n), daa, ms: 900 };
        let original = at(38, 37);
        let row = SelectedCourtV3 {
            reservation: h(1),
            claim: h(2),
            original,
            work: h(3),
            g14: Some((at(51, 40), h(4))),
            certificate: None,
            adverse: None,
            missed: None,
            locked: Some(at(57, 50)),
        };
        assert!(!service_history_retained(original, floor, || panic!("pruned Original")).unwrap());
        assert!(!service_from_boundary(row, floor, true));
        let read = |score| {
            retained_supplier_start(row, floor, |point| {
                assert_eq!(point, at(51, 40));
                score
            })
        };
        assert_eq!(read(Ok(91)).unwrap(), Some(at(51, 40)));
        assert_eq!(read(Ok(89)).unwrap(), None);
        assert_eq!(read(Ok(90)).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(read(Err(io::ErrorKind::WouldBlock.into())).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        let untied = |g14| retained_supplier_start(SelectedCourtV3 { g14, ..row }, floor, |_| panic!("unexpected header read"));
        assert_eq!(untied(Some((at(51, 41), h(4)))).unwrap(), Some(at(51, 41)));
        assert_eq!(untied(Some((at(50, 40), h(4)))).unwrap(), None);
        assert_eq!(untied(Some((at(49, 39), h(4)))).unwrap(), None);
        assert!(untied(Some((at(50, 41), h(4)))).is_err());
        assert!(untied(Some((at(39, 36), h(4)))).is_err());
        assert!(untied(None).is_err());
    }

    #[test]
    fn supplier_approval_can_anchor_later_service_payments_but_not_its_own_incoming_debit() {
        let h = Hash64::from_u64_word;
        let floor = (h(50), 40, 90);
        let start = CourtPointV3 { block: h(50), daa: 40, ms: 900 };
        let publication = Position { block: h(51), ms: 900, group: 1, order: 2 };
        let row = SelectedCourtV3 {
            reservation: h(1),
            claim: h(2),
            original: CourtPointV3 { block: h(37), daa: 34, ms: 800 },
            work: h(3),
            g14: Some((start, h(4))),
            certificate: Some((start, h(5))),
            adverse: None,
            missed: None,
            locked: None,
        };
        assert_eq!(supplier_boundary(row, floor, publication), Some(start));
        assert_eq!(supplier_boundary(row, floor, Position { block: start.block, ..publication }), None);
        assert_eq!(supplier_boundary(row, floor, Position { ms: 899, ..publication }), None);
        assert_eq!(supplier_boundary(row, (h(49), 40, 90), publication), None);
        assert_eq!(supplier_boundary(row, (h(50), 39, 90), publication), None);
        assert_eq!(supplier_boundary(SelectedCourtV3 { g14: None, ..row }, floor, publication), None);
    }

    #[test]
    fn pruned_first_publication_reopens_unfunded_prefix_only_at_its_verified_checkpoint_clock() {
        let h = Hash64::from_u64_word;
        let at = |n, ms| CourtPointV3 { block: h(n), daa: n, ms };
        let prior = SelectedCourtV3 {
            reservation: h(1),
            claim: h(2),
            original: at(30, 700),
            work: h(3),
            g14: Some((at(32, 720), h(4))),
            certificate: None,
            adverse: None,
            missed: None,
            locked: None,
        };
        let point = at(40, 850);
        let first = Position { block: h(34), ms: 770, group: 1, order: 2 };
        let reopen = |row, has_first, records: &[Position]| pinned_book(point, row, first, None, has_first, records.iter().copied());
        assert_eq!(reopen(prior, false, &[first]).unwrap(), PinnedBook::BeforeFirst { point, publications: 1, certified: false });
        assert_eq!(reopen(prior, true, &[first]).unwrap(), PinnedBook::Outside);
        assert_eq!(reopen(SelectedCourtV3 { locked: Some(point), ..prior }, false, &[first]).unwrap(), PinnedBook::Outside);
        let missed = Some((point, kaspa_consensus_core::palw_gc2::court_v3::Failure::NotCertified));
        assert_eq!(reopen(SelectedCourtV3 { missed, ..prior }, false, &[first]).unwrap(), PinnedBook::Outside);
        assert!(reopen(prior, false, &[]).is_err());
        assert!(reopen(prior, false, &[first, first]).is_err());
        assert!(pinned_book(at(40, 769), prior, first, None, false, [first].into_iter()).is_err());
        let economic = Position { block: point.block, ms: point.ms, ..first };
        let second = |row| pinned_book(point, row, first, Some(economic), false, [first, economic].into_iter());
        assert!(second(prior).is_err());
        assert!(second(SelectedCourtV3 { certificate: Some((point, h(5))), ..prior }).is_err());
        let certified = SelectedCourtV3 { certificate: Some((at(38, 850), h(5))), ..prior };
        assert_eq!(second(certified).unwrap(), PinnedBook::BeforeFirst { point, publications: 2, certified: true });
    }

    #[test]
    fn two_older_publications_resume_only_after_the_original_certificate_order_is_known() {
        let h = Hash64::from_u64_word;
        let point = |n, ms| CourtPointV3 { block: h(n), daa: 38, ms };
        let prior = SelectedCourtV3 {
            reservation: h(1),
            claim: h(2),
            original: point(30, 700),
            work: h(3),
            g14: Some((point(32, 720), h(4))),
            certificate: Some((point(35, 800), h(5))),
            adverse: None,
            missed: None,
            locked: None,
        };
        let floor = (h(40), 40, 90);
        let boundary = CourtPointV3 { block: floor.0, daa: floor.1, ms: 900 };
        let first = Position { block: h(34), ms: 770, group: 1, order: 2 };
        let economic = Position { block: h(36), ms: 800, ..first };
        let open = |has_first| pinned_book(boundary, prior, first, Some(economic), has_first, [first, economic].into_iter());
        assert_eq!(open(false).unwrap(), PinnedBook::BeforeFirst { point: boundary, publications: 2, certified: true });
        assert_eq!(open(true).unwrap(), PinnedBook::Outside);
        let account = MaterialAccount::default();
        assert!(earlier_economic(floor, point(35, 799), economic, 780, &account, |_| panic!("strict clock")).unwrap());
        assert!(earlier_economic(floor, point(36, 800), economic, 780, &account, |_| panic!("same block")).is_err());
        let missing = |id| reader_store_io_error(StoreError::KeyNotFound(DbKey::new(&[DatabaseStorePrefixes::Headers as u8], id)));
        let cert = point(35, 800);
        assert!(!earlier_economic(floor, cert, economic, 780, &account, |id| Err(missing(id))).unwrap());
        for old_score in [84, 85, 86] {
            let result = earlier_economic(floor, cert, economic, 780, &account, |id| {
                if id == economic.block {
                    Ok((38, 85))
                } else {
                    assert_eq!(id, cert.block);
                    Ok((38, old_score))
                }
            });
            if old_score < 85 {
                assert!(result.unwrap());
            } else {
                assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
            }
        }
    }

    #[test]
    fn pinned_economic_retry_checks_each_paid_opening_without_charging_replies_or_references() {
        let h = Hash64::from_u64_word;
        let floor = (h(40), 40, 90);
        let cert = CourtPointV3 { block: h(35), daa: 37, ms: 780 };
        let economic = Position { block: h(36), ms: 800, group: 1, order: 2 };
        let fee = MaterialCharge {
            block: h(37),
            daa: 38,
            ms: 800,
            response: false,
            reference: false,
            input: TransactionOutpoint::new(h(50), 0),
            payer: h(51),
            amount: 5,
        };
        let mut account = MaterialAccount::default();
        account.charges.insert(h(1), MaterialCharge { response: true, ..fee });
        account.charges.insert(h(2), MaterialCharge { reference: true, ..fee });
        account.charges.insert(h(3), MaterialCharge { block: economic.block, ..fee });
        account.charges.insert(h(4), MaterialCharge { block: h(45), daa: 42, ..fee });
        assert!(earlier_economic(floor, cert, economic, 790, &account, |_| panic!("unrelated fee")).unwrap());
        account.charges.insert(h(5), fee);
        assert!(earlier_economic(floor, cert, economic, 800, &account, |_| panic!("first notice still open")).unwrap());
        let retry = |reply| {
            let mut reply = Some(reply);
            earlier_economic(floor, cert, economic, 790, &account, |id| {
                if id == economic.block {
                    Ok((38, 85))
                } else {
                    assert_eq!(id, fee.block);
                    reply.take().expect("one original request")
                }
            })
        };
        assert_eq!(retry(Err(io::ErrorKind::WouldBlock.into())).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(retry(Ok((38, 86))).unwrap());
        for pair in [(38, 84), (38, 85), (39, 86), (38, 90), (38, 91)] {
            assert_eq!(retry(Ok(pair)).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
    }

    #[test]
    fn older_publication_requires_the_pinned_journal_even_if_its_header_survives() {
        use ServiceOrder::{At, BeforeFloor};
        let h = Hash64::from_u64_word;
        let point = |n| CourtPointV3 { block: h(n), daa: n, ms: 1000 };
        let row = SelectedCourtV3 {
            reservation: h(1),
            claim: h(2),
            original: point(30),
            work: h(3),
            g14: Some((point(32), h(4))),
            certificate: None,
            adverse: None,
            missed: None,
            locked: Some(point(50)),
        };
        let floor = (h(40), 40, 90);
        let mut reads = 0;
        let mut read = |n, result| {
            retained_publication(
                row,
                floor,
                Position { block: h(n), ms: 1000, group: 1, order: 2 },
                |_| Ok((34, 81)),
                || {
                    reads += 1;
                    result
                },
            )
        };
        assert_eq!(read(34, Ok(false)).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(read(32, Err(io::ErrorKind::Interrupted.into())).unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert_eq!(read(34, Ok(true)).unwrap(), None);
        assert_eq!(reads, 3);
        check_publication_order(BeforeFloor, BeforeFloor, Some(At(90)), Some(91)).unwrap();
        assert!(check_publication_order(BeforeFloor, BeforeFloor, Some(At(90)), Some(90)).is_err());
        assert!(check_publication_order(At(90), BeforeFloor, None, None).is_err());
    }

    #[test]
    fn funded_checkpoint_owns_the_entire_first_block_but_not_a_later_tied_extension() {
        let h = Hash64::from_u64_word;
        let point = CourtPointV3 { block: h(4), daa: 11, ms: 680 };
        let first = Position { block: point.block, ms: point.ms, group: 2, order: 3 };
        let next = Position { block: h(5), ..first };
        funded_boundary(point, first, None).unwrap();
        funded_boundary(point, first, Some(next)).unwrap();
        let older = Position { block: h(2), ms: 500, ..first };
        funded_boundary(point, older, Some(next)).unwrap();
        for (last, later) in [
            (first, Position { order: 4, ..first }),
            (older, first),
            (Position { ms: 679, ..first }, next),
            (Position { ms: 681, ..older }, next),
            (older, Position { ms: 679, ..next }),
            (older, Position { block: older.block, ..next }),
        ] {
            assert_eq!(funded_boundary(point, last, Some(later)).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
    }

    #[test]
    fn publication_only_payment_boundary_preserves_every_later_first_and_never_skips_a_deposit() {
        let h = Hash64::from_u64_word;
        let floor = (h(40), 35, 90);
        let g14 = Position { block: floor.0, group: 1, order: 2, ms: 700 };
        let economic = Position { order: 4, ..g14 };
        let same = Position { order: 3, ..g14 };
        let later = Position { block: h(41), ..same };
        let point = CourtPointV3 { block: floor.0, daa: floor.1, ms: g14.ms };
        let open = |second, first, records: &[Position]| boundary_publications(floor, g14, second, || first, records.iter().copied());
        assert_eq!(open(None, false, &[g14, later]).unwrap(), Some((point, 1)));
        assert_eq!(open(Some(economic), false, &[g14, economic, later]).unwrap(), Some((point, 2)));
        let after = Position { block: h(42), ..economic };
        assert_eq!(open(Some(after), false, &[g14, later, after]).unwrap(), Some((point, 1)));
        // A non-economic First can precede the economic Publish.
        assert_eq!(open(Some(economic), true, &[g14, same, economic, later]).unwrap(), None);
        assert_eq!(open(None, true, &[g14, same]).unwrap(), None);
        assert_eq!(open(None, false, &[g14, same]).unwrap(), None);
        assert!(open(None, false, &[later]).is_err());
        assert!(open(Some(economic), false, &[g14, later]).is_err());
        let changed = Position { ms: 701, ..economic };
        assert!(open(Some(changed), false, &[g14, changed]).is_err());
        assert_eq!(boundary_publications(floor, later, None, || panic!("not at the floor"), [later].into_iter()).unwrap(), None);
    }

    #[test]
    fn deleted_publish_header_needs_same_pinned_generation_and_positive_prefix_evidence() {
        let h = Hash64::from_u64_word;
        let at = |n| CourtPointV3 { block: h(n), daa: n, ms: 900 };
        let row = SelectedCourtV3 {
            reservation: h(1),
            claim: h(2),
            original: at(30),
            work: h(3),
            g14: Some((at(32), h(4))),
            certificate: Some((at(47), h(5))),
            adverse: None,
            missed: None,
            locked: Some(at(55)),
        };
        let prior = SelectedCourtV3 { certificate: None, locked: None, ..row };
        let floor = (h(40), 40, 90);
        let publication = Position { block: h(34), group: 1, order: 2, ms: 900 };
        let read = |prior: Option<SelectedCourtV3>| {
            retained_publication(
                row,
                floor,
                publication,
                |block| {
                    assert_eq!(block, publication.block);
                    Err(reader_store_io_error(StoreError::KeyNotFound(DbKey::new(&[DatabaseStorePrefixes::Headers as u8], block))))
                },
                || {
                    let Some(previous) = prior else { return Ok(false) };
                    check_publication_generation(row, previous)?;
                    Ok(true)
                },
            )
        };
        assert_eq!(read(Some(prior)).unwrap(), None);
        assert_eq!(read(None).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        for other in [
            SelectedCourtV3 { reservation: h(8), ..prior },
            SelectedCourtV3 { claim: h(9), ..prior },
            SelectedCourtV3 { original: at(31), ..prior },
            SelectedCourtV3 { work: h(10), ..prior },
            SelectedCourtV3 { g14: Some((at(33), h(4))), ..prior },
            SelectedCourtV3 { certificate: Some((at(35), h(6))), ..prior },
            SelectedCourtV3 { locked: Some(at(39)), ..prior },
        ] {
            assert_eq!(read(Some(other)).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
    }

    #[test]
    fn publication_floor_never_substitutes_for_resource_failures_or_other_missing_rows() {
        let h = Hash64::from_u64_word;
        let missing = |tag: DatabaseStorePrefixes, id| reader_store_io_error(StoreError::KeyNotFound(DbKey::new(&[tag as u8], h(id))));
        let no_read = || -> io::Result<bool> { panic!("unrelated floor read") };
        assert_eq!(publication_header(h(34), Ok((48, 105)), no_read).unwrap(), Some((48, 105)));
        for error in [
            missing(DatabaseStorePrefixes::Headers, 35),
            missing(DatabaseStorePrefixes::UtxoDiffs, 34),
            reader_store_io_error(StoreError::LocalResourceUnavailable("pending".into())),
            io::ErrorKind::Interrupted.into(),
            invalid("corrupt header"),
        ] {
            let kind = error.kind();
            assert_eq!(publication_header(h(34), Err(error), no_read).unwrap_err().kind(), kind);
        }
        let pending = publication_header(h(34), Err(missing(DatabaseStorePrefixes::CompressedHeaders, 34)), || {
            Err(io::ErrorKind::Interrupted.into())
        });
        assert_eq!(pending.unwrap_err().kind(), io::ErrorKind::Interrupted);
    }

    #[test]
    fn pruned_supplier_approval_still_reopens_the_first_publish_above_the_pinned_floor() {
        let h = Hash64::from_u64_word;
        let floor = (h(50), 40, 90);
        let at = |n, daa| CourtPointV3 { block: h(n), daa, ms: 900 };
        let publication = Position { block: h(51), group: 1, order: 2, ms: 900 };
        let row = SelectedCourtV3 {
            reservation: h(1),
            claim: h(2),
            original: at(38, 35),
            work: h(3),
            g14: Some((at(40, 37), h(4))),
            certificate: Some((at(42, 38), h(5))),
            adverse: None,
            missed: None,
            locked: Some(at(57, 50)),
        };
        assert_eq!(retained_supplier_start(row, floor, |_| panic!("pruned G14")).unwrap(), None);
        assert_eq!(supplier_boundary(row, floor, publication), None);
        let no_read = || -> io::Result<bool> { panic!("unexpected floor read") };
        let read = |pair: io::Result<(u64, u64)>| {
            let old = pair.as_ref().is_ok_and(|&(daa, blue)| daa <= floor.1 && blue < floor.2);
            let mut reply = Some(pair);
            retained_publication(
                row,
                floor,
                publication,
                |block| {
                    assert_eq!(block, publication.block);
                    reply.take().expect("single accepting header")
                },
                || {
                    assert!(old);
                    Ok(true)
                },
            )
        };
        let missing = read(Err(io::ErrorKind::WouldBlock.into())).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(read(Ok((40, 91))).unwrap(), Some((at(51, 40), 91)));
        assert_eq!(read(Ok((41, 95))).unwrap(), Some((at(51, 41), 95)));
        assert_eq!(read(Ok((40, 89))).unwrap(), None);
        assert_eq!(read(Ok((39, 89))).unwrap(), None);
        for pair in [(40, 90), (41, 89), (39, 91)] {
            assert_eq!(read(Ok(pair)).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
        assert!(retained_publication(row, floor, Position { ms: 899, ..publication }, |_| Ok((40, 91)), no_read).is_err());
        let pruned = |row, block| {
            retained_publication(row, floor, Position { block, ..publication }, |_| panic!("unavailable old publication"), no_read)
                .unwrap()
        };
        assert_eq!(
            retained_publication(row, floor, Position { block: h(40), ..publication }, |_| panic!("old approval"), || Ok(true))
                .unwrap(),
            None
        );
        assert_eq!(pruned(row, h(50)), None);
        assert_eq!(pruned(SelectedCourtV3 { locked: Some(at(49, 39)), ..row }, h(43)), None);
        let tied = SelectedCourtV3 { locked: Some(at(52, 40)), ..row };
        assert_eq!(
            retained_publication(
                tied,
                floor,
                publication,
                |id| {
                    assert_eq!(id, h(52));
                    Ok((40, 89))
                },
                no_read
            )
            .unwrap(),
            None
        );
        assert!(retained_publication(tied, floor, publication, |_| Ok((41, 91)), no_read).is_err());
    }

    #[test]
    fn pruned_approval_keeps_retained_certificate_cut_separate_from_publication() {
        use ServiceOrder::{At, BeforeFloor};
        check_publication_order(BeforeFloor, At(91), Some(BeforeFloor), Some(91)).unwrap();
        check_publication_order(BeforeFloor, At(91), Some(At(90)), Some(91)).unwrap();
        check_publication_order(BeforeFloor, At(91), Some(At(91)), Some(92)).unwrap();
        assert!(check_publication_order(BeforeFloor, At(91), Some(At(91)), Some(91)).is_err());
        assert!(check_publication_order(BeforeFloor, At(91), None, Some(92)).is_err());
        assert!(check_publication_order(At(91), At(92), Some(BeforeFloor), None).is_err());
    }

    #[test]
    fn post_custody_boundary_keeps_the_first_receipt_and_decisions_above_the_anchor() {
        let h = Hash64::from_u64_word;
        let floor = (h(50), 40, 90);
        let original = CourtPointV3 { block: h(50), daa: 40, ms: 900 };
        let later = CourtPointV3 { block: h(51), ..original };
        let row = SelectedCourtV3 {
            reservation: h(1),
            claim: h(2),
            original,
            work: h(3),
            g14: Some((later, h(4))),
            certificate: None,
            adverse: None,
            missed: None,
            locked: Some(later),
        };
        assert!(service_from_boundary(row, floor, true));
        assert!(!service_from_boundary(SelectedCourtV3 { g14: None, ..row }, floor, true));
        assert!(!service_from_boundary(SelectedCourtV3 { g14: Some((original, h(4))), ..row }, floor, true));
        assert!(!service_from_boundary(SelectedCourtV3 { locked: Some(original), ..row }, floor, true));
        assert!(!service_from_boundary(row, (h(49), 40, 90), true));
        assert!(!service_from_boundary(row, (h(50), 39, 90), true));
        let missed = SelectedCourtV3 { missed: Some((later, kaspa_consensus_core::palw_gc2::court_v3::Failure::NotCertified)), ..row };
        assert!(!service_from_boundary(missed, floor, false));
    }

    #[test]
    fn released_request_without_a_carrier_must_follow_the_publication_that_reopened_notice() {
        use kaspa_consensus_core::tx::TransactionOutpoint;
        let h = Hash64::from_u64_word;
        let publication = Position { block: h(8), ms: 101, group: 0, order: 1 };
        let request = MaterialCharge {
            block: h(7),
            daa: 9,
            ms: 101,
            response: false,
            reference: false,
            input: TransactionOutpoint::new(h(40), 0),
            payer: h(41),
            amount: 5,
        };
        let mut account = MaterialAccount::default();
        account.charges.insert(h(20), request);
        account.charges.insert(h(21), MaterialCharge { reference: true, input: TransactionOutpoint::new(h(42), 0), ..request });
        account
            .charges
            .insert(h(22), MaterialCharge { response: true, block: h(10), input: TransactionOutpoint::new(h(43), 0), ..request });
        check_tied_openings(101, publication, 8, &account, |_| panic!("old notice still open")).unwrap();
        let missing = check_tied_openings(100, publication, 8, &account, |_| Err(io::ErrorKind::WouldBlock.into()));
        assert_eq!(missing.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        for prior in [7, 8] {
            let bad = check_tied_openings(100, publication, 8, &account, |_| Ok(prior));
            assert_eq!(bad.unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
        let mut reads = 0;
        check_tied_openings(100, publication, 8, &account, |block| {
            assert_eq!(block, request.block);
            reads += 1;
            Ok(9)
        })
        .unwrap();
        assert_eq!(reads, 1);
        check_tied_openings(100, Position { block: request.block, ..publication }, 8, &account, |_| panic!("same block")).unwrap();
    }

    #[test]
    fn released_supplier_requires_the_original_selected_request_before_a_reply_or_lock() {
        use kaspa_consensus_core::{palw_gc2::court_v3::MaterialDuty, palw_state_v2::PalwBondKeyV2, tx::TransactionOutpoint};
        let h = Hash64::from_u64_word;
        let point = |n| CourtPointV3 { block: h(n), daa: 10, ms: 100 };
        let original = point(1);
        let lock = CourtPointV3 { ms: 200, ..point(4) };
        let mut account = MaterialAccount::default();
        let duty = MaterialDuty {
            offence: h(7),
            bond: PalwBondKeyV2(TransactionOutpoint::new(h(8), 0)),
            lot: 1,
            requested: point(2),
            deadline_exclusive_daa: 13,
            reply: Some(point(3)),
            inconclusive: None,
        };
        account.duties.insert(h(6), duty);
        let order = |p| Ok(if p == point(2) { 11 } else { 12 });
        check_material_order(original, 10, Some(lock), &account, order).unwrap();
        assert!(check_material_order(original, 10, Some(lock), &account, |_| Ok(11)).is_err());
        let missing = check_material_order(original, 10, Some(lock), &account, |_| Err(io::ErrorKind::WouldBlock.into()));
        assert_eq!(missing.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        account.duties.insert(h(6), MaterialDuty { reply: None, ..duty });
        assert!(check_material_order(original, 10, Some(lock), &account, order).is_err());
        check_material_order(original, 10, None, &account, order).unwrap();
        let held = MaterialDuty { reply: None, inconclusive: Some(lock), ..duty };
        account.duties.insert(h(6), held);
        assert!(check_material_order(original, 10, Some(point(5)), &account, order).is_err());
        check_material_order(original, 10, Some(lock), &account, order).unwrap();
        account.duties.insert(h(6), MaterialDuty { requested: original, ..held });
        check_material_order(original, 10, Some(lock), &account, |p| {
            assert_eq!(p, lock);
            Ok(12)
        })
        .unwrap();
    }

    #[test]
    fn supplier_turn_observation_requires_an_empty_selected_block_before_the_actual_reply() {
        check_empty_turn(30, 32, Some(33), true).unwrap();
        check_empty_turn(30, 32, None, true).unwrap();
        assert!(check_empty_turn(30, 30, None, true).is_err());
        assert!(check_empty_turn(30, 32, Some(31), true).is_err());
        assert!(check_empty_turn(30, 32, Some(32), true).is_err());
        assert!(check_empty_turn(30, 32, Some(33), false).is_err());
    }

    #[test]
    fn released_empty_turn_requires_the_original_slot_and_a_later_same_daa_reply() {
        let h = Hash64::from_u64_word;
        let at = |n, daa| CourtPointV3 { block: h(n), daa, ms: 80 };
        let request = at(1, 7);
        let turn = (h(2), 9, 42);
        let check = |reply, score| {
            check_released_turn(request, 10, turn, Some(reply), true, |id| {
                assert_eq!(id, h(3));
                score
            })
        };
        check(at(3, 9), Ok(Some(43))).unwrap();
        assert!(check(at(3, 9), Ok(Some(42))).is_err());
        assert!(check(at(3, 9), Ok(Some(41))).is_err());
        let busy = check(at(3, 9), Err(io::ErrorKind::WouldBlock.into()));
        assert_eq!(busy.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(check(at(2, 9), Ok(Some(43))).is_err());
        assert!(check(at(3, 8), Ok(Some(43))).is_err());
        check_released_turn(request, 12, turn, Some(at(3, 10)), true, |_| unreachable!()).unwrap();
        check_released_turn(request, 10, turn, None, true, |_| unreachable!()).unwrap();
        assert!(check_released_turn(request, 10, turn, None, false, |_| unreachable!()).is_err());
        assert!(check_released_turn(request, 9, turn, None, true, |_| unreachable!()).is_err());
        assert!(check_released_turn(at(1, 9), 10, turn, None, true, |_| unreachable!()).is_err());
    }

    #[test]
    fn archived_material_fees_reopen_the_original_reservation_and_exact_turn_kind() {
        let h = Hash64::from_u64_word;
        let original = Moe2AwardReference { claim: h(1), attempt: [2; 32], close: h(3), slot: 4, reservation: h(5) };
        let tx = |payload| Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload);
        let mut body = vec![tx(original.encode().to_vec()), tx(REPLY_TAG.to_vec())];
        let (main, reference) = material_transactions(original, &body, true).unwrap();
        assert_eq!((main.id(), reference.id()), (body[1].id(), body[0].id()));
        assert!(material_transactions(original, &body, false).is_err());
        assert!(material_transactions(Moe2AwardReference { reservation: h(6), ..original }, &body, true).is_err());
        assert!(material_transactions(original, &body[1..], true).is_err());
        body.push(tx(REQUEST_TAG.to_vec()));
        assert!(material_transactions(original, &body, true).is_err());
    }

    #[test]
    fn released_material_reopens_only_the_retained_reply_and_its_charged_reference() {
        use kaspa_consensus_core::{palw_gc2::court_v3::MaterialDuty, palw_state_v2::PalwBondKeyV2, tx::TransactionOutpoint};
        let h = Hash64::from_u64_word;
        let floor = (h(2), 10, 12);
        let point = |n| CourtPointV3 { block: h(n), daa: 10, ms: 99 };
        let fee = |n, index, reference| MaterialCharge {
            block: h(n),
            daa: 10,
            ms: 99,
            response: n == 3,
            reference,
            input: TransactionOutpoint::new(h(5), index),
            payer: h(6),
            amount: 3,
        };
        let mut account = MaterialAccount::default();
        account.charges.insert(h(11), fee(1, 0, false));
        account.charges.insert(h(12), fee(3, 1, false));
        account.charges.insert(h(13), fee(3, 2, true));
        let duty = MaterialDuty {
            offence: h(8),
            bond: PalwBondKeyV2(TransactionOutpoint::new(h(9), 0)),
            lot: 1,
            requested: point(1),
            deadline_exclusive_daa: 15,
            reply: Some(point(3)),
            inconclusive: None,
        };
        account.duties.insert(h(7), duty);
        let header = |block| Ok((10, if block == h(1) { 11 } else { 13 }));
        let prior_request = |id, charge: &MaterialCharge, at| {
            assert_eq!((id, charge, at), (h(11), &fee(1, 0, false), point(1)));
            Ok(())
        };
        let mut opened = Vec::new();
        retained_material_fees(&account, floor, None, header, prior_request, |id, charge, at| {
            assert!(!charge.reference && charge.response);
            opened.push((id, at));
            Ok((2, 0))
        })
        .unwrap();
        assert_eq!(opened, vec![(h(12), point(3))]);
        assert!(retained_material_fees(&account, floor, None, header, prior_request, |_, _, _| Ok((1, 0))).is_err());
        assert!(retained_material_fees(&account, floor, None, header, prior_request, |_, _, _| Ok((2, 1))).is_err());
        let missing =
            retained_material_fees(&account, floor, None, header, prior_request, |_, _, _| Err(io::ErrorKind::WouldBlock.into()));
        assert_eq!(missing.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        let missing_tie = retained_material_fees(
            &account,
            floor,
            None,
            |_| Err(io::ErrorKind::WouldBlock.into()),
            prior_request,
            |_, _, _| unreachable!(),
        );
        assert_eq!(missing_tie.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        // Two coordinates sharing a later request still own one debit.
        account.duties.insert(h(10), MaterialDuty { reply: None, ..duty });
        let earlier = (h(4), 9, 10);
        retained_material_fees(
            &account,
            earlier,
            None,
            |_| unreachable!(),
            |_, _, _| unreachable!(),
            |_, charge, _| Ok(if charge.response { (2, 0) } else { (1, 2) }),
        )
        .unwrap();
        let old = (h(14), 11, 15);
        let mut archived = Vec::new();
        retained_material_fees(
            &account,
            old,
            None,
            |_| unreachable!(),
            |id, fee, at| {
                archived.push((id, fee.reference, at));
                Ok(())
            },
            |_, _, _| panic!("no retained debit"),
        )
        .unwrap();
        assert_eq!(archived.len(), 3);
        for expected in [(h(11), false, point(1)), (h(12), false, point(3)), (h(13), true, point(3))] {
            assert!(archived.contains(&expected));
        }
        for kind in [io::ErrorKind::WouldBlock, io::ErrorKind::InvalidData] {
            let failed = retained_material_fees(
                &account,
                old,
                None,
                |_| unreachable!(),
                |_, fee, _| {
                    if fee.reference { Err(kind.into()) } else { Ok(()) }
                },
                |_, _, _| unreachable!(),
            );
            assert_eq!(failed.unwrap_err().kind(), kind);
        }
    }

    #[test]
    fn material_response_on_the_floor_needs_its_selected_child_and_exact_paid_pair() {
        use kaspa_consensus_core::{palw_gc2::court_v3::MaterialDuty, palw_state_v2::PalwBondKeyV2, tx::TransactionOutpoint};
        let h = Hash64::from_u64_word;
        let floor = (h(2), 10, 12);
        let at = CourtPointV3 { block: h(2), daa: 10, ms: 99 };
        let mut account = MaterialAccount::default();
        let fee = MaterialCharge {
            block: at.block,
            daa: at.daa,
            ms: at.ms,
            response: true,
            reference: false,
            input: TransactionOutpoint::new(h(5), 0),
            payer: h(6),
            amount: 3,
        };
        account.charges.insert(h(11), fee);
        account.charges.insert(h(12), MaterialCharge { input: TransactionOutpoint::new(h(5), 1), reference: true, ..fee });
        account.duties.insert(
            h(7),
            MaterialDuty {
                offence: h(8),
                bond: PalwBondKeyV2(TransactionOutpoint::new(h(9), 0)),
                lot: 1,
                requested: CourtPointV3 { block: h(1), daa: 9, ms: 90 },
                deadline_exclusive_daa: 15,
                reply: Some(at),
                inconclusive: None,
            },
        );
        let pending = material_fee_boundary(&account, floor, floor.0, |_| unreachable!()).unwrap();
        assert_eq!(pending, None);
        retained_material_fees(&account, floor, pending, |_| unreachable!(), |_, _, _| unreachable!(), |_, _, _| unreachable!())
            .unwrap();
        assert_eq!(material_fee_boundary(&account, floor, h(3), |_| Ok(false)).unwrap(), None);
        let busy = material_fee_boundary(&account, floor, h(3), |_| Err(io::ErrorKind::WouldBlock.into()));
        assert_eq!(busy.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        let pinned = material_fee_boundary(&account, floor, h(3), |point| Ok(point == at)).unwrap();
        assert_eq!(pinned, Some(at));
        let mut reopened = 0;
        retained_material_fees(
            &account,
            floor,
            pinned,
            |_| unreachable!(),
            |_, _, _| unreachable!(),
            |id, charge, point| {
                assert_eq!((id, charge, point), (h(11), &fee, at));
                reopened += 1;
                Ok((2, 0))
            },
        )
        .unwrap();
        assert_eq!(reopened, 1);
        assert!(
            retained_material_fees(&account, floor, pinned, |_| unreachable!(), |_, _, _| unreachable!(), |_, _, _| Ok((1, 0)))
                .is_err()
        );
        account.charges.get_mut(&h(12)).unwrap().ms += 1;
        assert!(
            retained_material_fees(&account, floor, pinned, |_| unreachable!(), |_, _, _| unreachable!(), |_, _, _| Ok((2, 0)))
                .is_err()
        );
    }

    #[test]
    fn post_custody_rewind_cannot_drop_a_paid_reference_or_move_a_balance_across_the_miss() {
        use kaspa_consensus_core::{palw_gc2::court_v3::MaterialDuty, palw_state_v2::PalwBondKeyV2, tx::TransactionOutpoint};
        let h = Hash64::from_u64_word;
        let requested = CourtPointV3 { block: h(1), daa: 9, ms: 30 };
        let reply = CourtPointV3 { block: h(2), ..requested };
        let mut account = MaterialAccount::default();
        let main = MaterialCharge {
            block: requested.block,
            daa: requested.daa,
            ms: requested.ms,
            response: false,
            reference: false,
            input: TransactionOutpoint::new(h(3), 0),
            payer: h(4),
            amount: 3,
        };
        account.charges.insert(h(5), main);
        account.charges.insert(h(6), MaterialCharge { reference: true, input: TransactionOutpoint::new(h(3), 1), ..main });
        account
            .charges
            .insert(h(7), MaterialCharge { response: true, block: reply.block, input: TransactionOutpoint::new(h(3), 2), ..main });
        account.duties.insert(
            h(8),
            MaterialDuty {
                offence: h(9),
                bond: PalwBondKeyV2(TransactionOutpoint::new(h(10), 0)),
                lot: 1,
                requested,
                deadline_exclusive_daa: 15,
                reply: Some(reply),
                inconclusive: None,
            },
        );
        let check = |due, charges, requests, replies| check_material_totals(&account, Some(due), charges, requests, replies);
        let cut = (7, requested.block);
        let mut due = [6, 3];
        charge_failure(&mut due, cut, cut, 6).unwrap();
        assert!(check(due, 3, 1, 1).is_err());
        charge_failure(&mut due, cut, (8, reply.block), 3).unwrap();
        check(due, 3, 1, 1).unwrap();
        assert!(check([1, 0], 3, 1, 1).is_err());
        assert!(check(due, 2, 1, 1).is_err());
        assert!(check(due, 3, 2, 1).is_err());
        assert!(check(due, 3, 1, 0).is_err());
    }

    #[test]
    fn released_response_charge_at_the_floor_reopens_only_the_retained_side_of_a_tie() {
        let h = Hash64::from_u64_word;
        let floor = (h(3), 10, 21);
        let unused = || -> io::Result<u64> { panic!("unnecessary history read") };
        assert_eq!(released_turn_score(floor, h(1), 9, || Ok(19), unused).unwrap(), 19);
        assert_eq!(released_turn_score(floor, h(2), 10, || Ok(20), unused).unwrap(), 20);
        assert_eq!(released_turn_score(floor, h(3), 10, unused, unused).unwrap(), 21);
        assert_eq!(released_turn_score(floor, h(4), 10, || Ok(22), || Ok(22)).unwrap(), 22);
        assert_eq!(released_turn_score(floor, h(5), 11, unused, || Ok(23)).unwrap(), 23);
        assert!(released_turn_score(floor, h(3), 9, unused, unused).is_err());
        assert!(released_turn_score(floor, h(1), 9, || Ok(22), unused).is_err());
        assert!(released_turn_score(floor, h(2), 10, || Ok(21), unused).is_err());
        assert!(released_turn_score(floor, h(4), 10, || Ok(22), || Ok(23)).is_err());
        let missing = released_turn_score(floor, h(2), 10, || Err(io::ErrorKind::WouldBlock.into()), unused);
        assert_eq!(missing.unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    fn same_daa_response_fees_follow_selected_order_around_the_funded_empty_turn() {
        let h = Hash64::from_u64_word;
        let cut = (70, h(4));
        assert!(paid_before_empty_turn(cut, h(8), || Ok(69)).unwrap());
        assert!(!paid_before_empty_turn(cut, h(2), || Ok(71)).unwrap());
        assert!(paid_before_empty_turn(cut, h(3), || Ok(70)).is_err());
        assert!(paid_before_empty_turn(cut, h(4), || Ok(68)).is_err());
        let missing = paid_before_empty_turn(cut, h(8), || Err(io::ErrorKind::WouldBlock.into()));
        assert_eq!(missing.unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    fn physical_material_pair_is_counted_once_on_its_own_side_of_the_miss() {
        let h = Hash64::from_u64_word;
        let cut = (90, h(1));
        let mut unpaid = [18, 7];
        charge_failure(&mut unpaid, cut, (89, h(8)), 7).unwrap();
        charge_failure(&mut unpaid, cut, cut, 11).unwrap();
        assert!(charge_failure(&mut unpaid, cut, cut, 7).is_err());
        assert!(charge_failure(&mut unpaid, cut, (90, h(2)), 7).is_err());
        assert!(charge_failure(&mut unpaid, cut, (91, h(1)), 7).is_err());
        charge_failure(&mut unpaid, cut, (91, h(2)), 7).unwrap();
        assert_eq!(unpaid, [0, 0]);
    }

    #[test]
    fn selected_reference_fee_cannot_move_to_another_request_or_reply_at_the_same_clock() {
        use kaspa_consensus_core::tx::TransactionOutpoint;
        let h = Hash64::from_u64_word;
        let main = MaterialCharge {
            block: h(1),
            daa: 4,
            ms: 15,
            response: false,
            reference: false,
            input: TransactionOutpoint::new(h(2), 0),
            payer: h(3),
            amount: 7,
        };
        let reference = MaterialCharge { reference: true, input: TransactionOutpoint::new(h(2), 1), payer: h(4), ..main };
        check_reference(&main, &reference).unwrap();
        for other in [
            MaterialCharge { block: h(5), ..reference },
            MaterialCharge { daa: 5, ..reference },
            MaterialCharge { ms: 16, ..reference },
            MaterialCharge { response: true, ..reference },
            MaterialCharge { reference: false, ..reference },
            MaterialCharge { input: main.input, ..reference },
        ] {
            assert!(check_reference(&main, &other).is_err());
        }
        assert!(check_reference(&reference, &main).is_err());
    }

    #[test]
    fn court_equal_milliseconds_preserve_g14_and_end_of_block_certificate_order() {
        use ServiceOrder::At;
        check_publication_order(At(5), At(5), None, None).unwrap();
        check_publication_order(At(5), At(7), Some(At(7)), Some(8)).unwrap();
        assert!(check_publication_order(At(7), At(5), None, None).is_err());
        check_publication_order(At(5), At(7), Some(At(6)), None).unwrap();
        check_publication_order(At(5), At(7), Some(At(6)), Some(7)).unwrap();
        assert!(check_publication_order(At(5), At(7), Some(At(4)), None).is_err());
        assert!(check_publication_order(At(5), At(7), Some(At(5)), Some(6)).is_err());
        assert!(check_publication_order(At(5), At(7), Some(At(8)), Some(8)).is_err());
        assert!(check_publication_order(At(5), At(7), None, Some(9)).is_err());
    }

    #[test]
    fn court_keeps_original_clock_origin_and_separates_repeated_accepting_blocks() {
        let v2 = Clock::SelectedPrefixMonotonicV2 { origin_ms: 400 };
        assert_eq!(absolute(v2, 100).unwrap(), 500);
        assert!(absolute(v2, u64::MAX).is_err());
        assert_eq!(next_group(10, 17).unwrap(), 17);
        assert!(next_group(17, 17).is_err());
        assert!(next_group(17, 10).is_err());
    }
}
