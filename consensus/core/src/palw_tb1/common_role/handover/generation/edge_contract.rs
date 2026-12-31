//! RFC-0006 §9.2 / RFC-0014. Branch-local projection for a new contract.
//! No marker, signature or spend is authorized by a successful projection.
pub mod anchor;
pub mod book;
pub mod cuts;
pub mod follow;
pub mod plan;

use super::selected_edges::{Header, Lane, Status};
use book::{Book, Id, Slot};
use cuts::Cuts;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Invalid,
    Clock(super::selected_edges::Error),
    Booking(book::Error),
    NoObservationRoom,
}

#[derive(Clone, Copy, Debug)]
pub struct Service {
    pub lane: Lane,
    pub rates: [u64; 4],
    /// Fixed before any VSS data. Ready and earliest freeze are distinct.
    pub first_freeze: u64,
    /// Simultaneous demand for each exchange stage, then exclusive close.
    pub demand: [[u64; 9]; 5],
}

pub struct Funding<'a> {
    pub owner: Id,
    pub coins: &'a [(Id, u32)],
    /// Other obligations at absolute edges (not offsets from the current tip).
    pub duties: &'a [Slot],
}

pub struct Paid<'a> {
    pub exec: Service,
    pub panel: Service,
    pub funding: Funding<'a>,
    /// Separate protected carriers for Original, G14 and Final.
    pub follow_on: [Slot; 3],
}

#[derive(Debug)]
pub struct Progress {
    pub role: Cuts,
    pub paid: Result<Option<[Cuts; 2]>, Error>,
}

fn plus(n: u64, value: u64) -> Result<u64, Error> {
    n.checked_add(value).ok_or(Error::Invalid)
}

fn prepare(origin: Header, base: u64, service: &Service, slots: &mut Vec<Slot>) -> Result<(Cuts, u64), Error> {
    let lane = service.lane;
    let cuts = Cuts::with_floor(origin, lane, service.rates, service.first_freeze).map_err(Error::Clock)?;
    if cuts.status() != Status::Pending || service.demand[4][0] != 1 {
        return Err(Error::Invalid);
    }
    let ready = service_slots(base, service, slots)?;
    Ok((cuts, ready))
}

fn service_slots(base: u64, service: &Service, slots: &mut Vec<Slot>) -> Result<u64, Error> {
    let lane = service.lane;
    let mut ready = lane.start_edges;
    for (i, len) in lane.phase_edges.into_iter().enumerate() {
        // (previous, end] expressed as [previous + 1, end + 1).
        let start = plus(base, plus(ready, 1)?)?;
        ready = plus(ready, len)?;
        slots.push(Slot { start, end: plus(start, len)?, load: service.demand[i] });
    }
    // No forecast of the Blue/DAA ratio. Protect every possible freeze.
    slots.push(Slot { start: plus(base, service.first_freeze)?, end: plus(base, plus(lane.max_edges, 1)?)?, load: service.demand[4] });
    Ok(ready)
}

fn partition_book(partition: [u64; 6], max_mass: u64) -> Result<Book, Error> {
    let [compute, transient, verify, io, transport, stock] = partition;
    // Raw byte limits remain enforced by the enclosing nine-axis book.
    let cap = [1, u64::MAX, compute.min(max_mass), transient.min(max_mass), max_mass, verify, io, transport, stock];
    Book::new(cap).map_err(Error::Booking)
}

// The branch book also contains non-TB1 work. Its aggregate ceiling cannot
// authorize borrowing the schedule partition for a new set of VSS lanes.
// Check the new service intervals together, without charging the branch twice.
fn service_partition(base: u64, partition: [u64; 6], max_mass: u64, role: &Service, paid: Option<&Paid<'_>>) -> Result<bool, Error> {
    let mut trial = partition_book(partition, max_mass)?;
    let mut slots = Vec::with_capacity(10);
    service_slots(base, role, &mut slots)?;
    trial.reserve([1; 64], &slots, &[]).map_err(Error::Booking)?;
    let Some(p) = paid else { return Ok(true) };
    slots.clear();
    // Scratch owner labels never enter a snapshot or authorize a payment.
    Ok(service_slots(base, &p.exec, &mut slots).is_ok()
        && service_slots(base, &p.panel, &mut slots).is_ok()
        && trial.reserve([2; 64], &slots, &[]).is_ok())
}

fn check_funding(base: u64, funding: &Funding<'_>, fixed: usize) -> Result<(), Error> {
    if funding.owner == [0; 64]
        || funding.coins.is_empty()
        || funding.coins.len() > book::MAX_COINS
        || funding.coins.iter().any(|(id, _)| *id == [0; 64])
        || funding.duties.is_empty()
        || funding.duties.len() > book::MAX_SLOTS - fixed
        || funding.duties.iter().any(|s| s.start <= base)
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

fn commit(book: &mut Book, base: u64, room: [u64; 9], funding: Funding<'_>, mut slots: Vec<Slot>) -> Result<(), Error> {
    check_funding(base, &funding, slots.len())?;
    slots.extend_from_slice(funding.duties);
    book.reserve_from(funding.owner, &slots, funding.coins, plus(base, 1)?, room).map_err(Error::Booking)
}

fn check_paid_windows(base: u64, paid: &Paid<'_>, exec_ready: u64, panel_ready: u64) -> Result<(), Error> {
    check_service_windows(base, &paid.exec, &paid.panel, paid.follow_on, exec_ready, panel_ready)
}

fn check_service_windows(
    base: u64,
    exec: &Service,
    panel: &Service,
    follow_on: [Slot; 3],
    exec_ready: u64,
    panel_ready: u64,
) -> Result<(), Error> {
    let [original, reply, final_slot] = follow_on;
    let exec_last = plus(base, exec.lane.max_edges)?;
    let panel_last = plus(base, panel.lane.max_edges)?;
    // Joint, its observation and EXEC close must be distinct. For the
    // ordinary three-edge stability contract, require eight edges before
    // Original, its observation, then PANEL. Windows are half open.
    // From the latest PANEL close allow short freeze (+4), release (+1),
    // certificate (+1), its observing child (+1), then G14 (+1). Even the
    // last G14 edge (end - 1) needs an observing child before Final.
    const CLOSE_TO_SUBMISSION: u64 = 4 + 1 + 1 + 1 + 1;
    if plus(exec_ready.max(panel_ready), 3)? > exec.first_freeze
        || plus(exec_last, CLOSE_TO_SUBMISSION)? > original.start
        || plus(original.end, 1)? > plus(base, panel.first_freeze)?
        || plus(panel_last, CLOSE_TO_SUBMISSION)? > reply.start
        || plus(reply.end, 1)? > final_slot.start
        || exec.lane.end_daa > panel.lane.release_daa
        || follow_on.iter().any(|s| s.load[0] != 1)
    {
        return Err(Error::NoObservationRoom);
    }
    Ok(())
}

fn reserve_paid(book: &mut Book, origin: Header, base: u64, room: [u64; 9], paid: Paid<'_>) -> Result<[Cuts; 2], Error> {
    let mut slots = Vec::new();
    let (exec, exec_ready) = prepare(origin, base, &paid.exec, &mut slots)?;
    let (panel, panel_ready) = prepare(origin, base, &paid.panel, &mut slots)?;
    check_paid_windows(base, &paid, exec_ready, panel_ready)?;
    slots.extend(paid.follow_on);
    commit(book, base, room, paid.funding, slots)?;
    Ok([exec, panel])
}

/// Preflight the exact replay body before installing any batch. Retained
/// obligations are never removed to make space for a new paid request.
fn storage_room(
    book: &Book,
    role: &Funding<'_>,
    paid: Option<&Paid<'_>>,
    with_grants: bool,
    fits: impl Fn(usize) -> bool,
) -> Result<bool, Error> {
    let slots = role.duties.len().checked_add(5).ok_or(Error::Invalid)?;
    let coins = role.coins.len();
    let sized = |owners, slots, coins| {
        // TB1EBL03 outer tag, u16 count and one exact transaction ID for
        // every new or retained outpoint, including prior generations.
        let Some(grant_bytes) =
            book.locked_inputs().len().checked_add(coins).and_then(|n| n.checked_mul(64)).and_then(|n| n.checked_add(10))
        else {
            return false;
        };
        book.projected_len(owners, slots, coins)
            .and_then(|n| n.checked_add(book::reopen::Terms::encoded_len(owners == 2)))
            .and_then(|n| n.checked_add(if with_grants { grant_bytes } else { 0 }))
            .is_some_and(&fits)
    };
    if !sized(1, slots, coins) {
        return Err(Error::Invalid);
    }
    let Some(p) = paid else { return Ok(true) };
    // Two sets of service slots and three follow-on slots.
    let all_slots = slots.checked_add(13).and_then(|n| n.checked_add(p.funding.duties.len()));
    let all_coins = coins.checked_add(p.funding.coins.len());
    Ok(all_slots.zip(all_coins).is_some_and(|(s, c)| sized(2, s, c)))
}

#[cfg(test)]
fn begin(
    book: &mut Book,
    origin: Header,
    base: u64,
    role: Service,
    funding: Funding<'_>,
    paid: Option<Paid<'_>>,
) -> Result<Progress, Error> {
    begin_limited(book, origin, base, role, funding, paid, [u64::MAX; 9])
}

fn begin_limited(
    book: &mut Book,
    origin: Header,
    base: u64,
    role: Service,
    funding: Funding<'_>,
    paid: Option<Paid<'_>>,
    room: [u64; 9],
) -> Result<Progress, Error> {
    if !book.exclusive_marker_limit() {
        return Err(Error::Invalid);
    }
    let mut slots = Vec::new();
    let (role, _) = prepare(origin, base, &role, &mut slots)?;
    commit(book, base, room, funding, slots)?;
    let paid = paid.map(|p| reserve_paid(book, origin, base, room, p)).transpose();
    Ok(Progress { role, paid })
}

/// Begin at the observed handover child, never at an arbitrary later tip.
/// Existing Court and retained duties must already be in this branch's book.
/// This projects successor terms without changing the accepted contract.
fn project(
    book: &mut Book,
    accepted: &anchor::AcceptedHandover,
    base: u64,
    role: Service,
    funding: Funding<'_>,
    paid: Option<Paid<'_>>,
    room: [u64; 9],
) -> Result<Progress, Error> {
    if funding.owner != accepted.selected.assignment.as_bytes() {
        return Err(Error::Invalid);
    }
    let origin = Header {
        block: accepted.accepting_child.as_bytes(),
        parent: accepted.selected.handover_block.as_bytes(),
        blue: accepted.accepting_blue,
        daa: accepted.accepting_daa,
    };
    begin_limited(book, origin, base, role, funding, paid, room)
}

#[cfg(test)]
mod tests;

impl Progress {
    // Same candidate for all lanes, in RecoveryPurpose order. Finished
    // lanes no longer advance, so their edge counts may lag the cursor.
    fn preview(&self, edges: u64, tip: Id, blue: u64, daa: u64) -> Result<[Option<Status>; 3], Error> {
        let next = |lane: &Cuts| {
            if lane.status() != Status::Pending {
                return Ok(None);
            }
            if lane.edges() != edges {
                return Err(Error::Invalid);
            }
            lane.next_status(tip, blue, daa, false).map(Some).map_err(Error::Clock)
        };
        let mut statuses = [None, None, next(&self.role)?];
        if let Ok(Some([exec, panel])) = &self.paid {
            statuses[0] = next(exec)?;
            statuses[1] = next(panel)?;
        }
        Ok(statuses)
    }

    // Never retime a missed, occupied or already consumed freeze. Both
    // phase transcripts must still lead to the cuts retained by Joint.
    fn exec_slot(&self, edges: u64, parent: Id, blue: u64, daa: u64, ready: [Id; 2]) -> Result<(), Error> {
        let [Some(Status::TimingOnly), Some(Status::Pending), role] = self.preview(edges, parent, blue, daa)? else {
            return Err(Error::Invalid);
        };
        if role == Some(Status::TimingOnly) {
            return Err(Error::Invalid);
        }
        let lanes = self.paid.as_ref().map_err(|_| Error::Invalid)?.as_ref().ok_or(Error::Invalid)?;
        for (lane, expected) in lanes.iter().zip(ready) {
            if lane.phase_positions()[4].is_none_or(|h| h.block != expected) {
                return Err(Error::Invalid);
            }
        }
        Ok(())
    }

    fn panel_slot(&self, edges: u64, parent: Id, blue: u64, daa: u64, ready: [Id; 2], exec: Id) -> Result<(), Error> {
        let [None, Some(Status::TimingOnly), role] = self.preview(edges, parent, blue, daa)? else { return Err(Error::Invalid) };
        if role == Some(Status::TimingOnly) {
            return Err(Error::Invalid);
        }
        let [prior, panel] = self.paid.as_ref().map_err(|_| Error::Invalid)?.as_ref().ok_or(Error::Invalid)?;
        let frozen = prior.positions().ok_or(Error::Invalid)?;
        if frozen[5].block != exec || frozen[4].block != ready[0] || panel.phase_positions()[4].is_none_or(|h| h.block != ready[1]) {
            return Err(Error::Invalid);
        }
        Ok(())
    }

    fn pending(&self) -> bool {
        self.role.status() == Status::Pending
            || matches!(&self.paid,Ok(Some(rows)) if rows.iter().any(|c| c.status()==Status::Pending))
    }

    /// A missed paid boundary is terminal only for that attempt. A malformed
    /// branch is an error and the caller must discard the entire projection.
    fn observe_lanes(&mut self, child: Header, occupied: [bool; 3]) -> Result<(), Error> {
        let advance = |lane: &mut Cuts, occupied: bool| -> Result<(), Error> {
            if lane.status() == Status::Pending {
                lane.advance(child, occupied).map_err(Error::Clock)?;
            }
            Ok(())
        };
        advance(&mut self.role, occupied[2])?;
        if let Ok(Some(rows)) = &mut self.paid {
            for (lane, used) in rows.iter_mut().zip(occupied) {
                advance(lane, used)?;
            }
        }
        Ok(())
    }
}
