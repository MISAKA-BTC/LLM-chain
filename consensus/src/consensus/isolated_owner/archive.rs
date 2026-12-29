//! Feature-only embedding for an independently authenticated private branch.
//! The selection owner must retain complete signed bodies and direct order,
//! including a retired suffix until undo is durable. These are trusted host
//! inputs, never accepted from RPC, the public block queue or the repair DB.
pub mod log;
use super::*;
use crate::model::stores::{
    ghostdag::GhostdagData,
    isolated_recovery_v2::{Origin, RegisteredHistory, adapter::Opening},
};
use kaspa_consensus_core::{
    BlockHashSet,
    dns_finality::ActiveBondView,
    hashing,
    header::Header,
    palw_gc2::order::EffectiveAcceptanceOrder,
    pq_accounts::native::recovery_fee::{
        IsolatedCarrier, isolated_carrier,
        ledger::Window,
        transport_capacity::Reservations,
        transport_v2::{
            FrozenDecision, Policy, State,
            owner::{Grant, OwnerRead, SuccessorReceipt, Terms},
        },
    },
    tx::Transaction,
    utxo::utxo_collection::UtxoCollection,
};
use parking_lot::RwLock;
use std::path::Path;

/// Complete native inputs at the selected parent. Coins include locked
/// entries; the sponsor's filtered account inventory cannot replace them.
pub struct NativeView<'a> {
    pub parent: Hash64,
    pub accepting: Hash64,
    pub dag: &'a GhostdagData,
    pub order: Option<&'a EffectiveAcceptanceOrder>,
    pub coins: &'a UtxoCollection,
    pub bonds: &'a ActiveBondView,
    pub non_daa: &'a BlockHashSet,
}

pub struct Registration<'a> {
    pub grant: Grant,
    pub terms: Terms,
    pub keys: &'a [u8],
    pub signatures: &'a [u8],
    pub cancellation: &'a [u8],
    pub payer_nonce: u64,
    /// Complete native set at the registration anchor, including all
    /// encumbered and unrelated outputs covered by the header.
    pub original_coins: &'a UtxoCollection,
    pub funding: &'a UtxoCollection,
}

/// Original position comes from the direct log. The signed copy and its
/// signed hash must both agree with the physical transaction at body_index.
pub struct Entry<'a> {
    pub accepting: Hash64,
    pub parent: Hash64,
    pub ordinal: u32,
    pub body_index: usize,
    pub original: &'a Transaction,
    pub accepted_hashes: &'a [Hash64],
    pub decision: Option<&'a FrozenDecision<'a>>,
    pub median: u64,
    pub native: NativeView<'a>,
}

pub struct Page<'a> {
    pub header: &'a Header,
    pub parent: &'a Prefix<'a>,
    /// Independently retained state immediately after this accepted page.
    pub after: &'a Prefix<'a>,
    pub body: &'a [Transaction],
    pub entry: Option<Entry<'a>>,
    pub window: Window,
    pub reserved: Reservations,
    pub policy: &'a Policy<'a>,
}

/// The opening position may be a quiet direct block.
#[derive(Clone, Copy)]
pub struct Archive<'a> {
    pub base: &'a Prefix<'a>,
    pub initial: &'a Policy<'a>,
    pub registration: &'a Registration<'a>,
    pub pages: &'a [Page<'a>],
    pub opening: Option<Hash64>,
    pub tip: &'a Header,
    pub current: &'a Prefix<'a>,
}

pub use kaspa_consensus_core::pq_accounts::wallet::isolated_owner::Stamp;
use kaspa_consensus_core::pq_accounts::wallet::isolated_owner as client;

/// A retired cut ends at the last operation to undo or a quiet descendant.
/// The owner must advance generation on every republication, even A→B→A.
pub struct Cut<'a> {
    pub stamp: Stamp,
    pub archive: &'a Archive<'a>,
}
pub struct Selection<'a> {
    pub live: Cut<'a>,
    pub retired: Option<Cut<'a>>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Enroll,
    Resume,
    Undo { retired: Stamp, last: Hash64 },
}

/// Local resource limits for a single private replay. They never increase
/// the signed operation budgets or relax validation of a long history.
pub struct Limits {
    pub pages: usize,
    pub transactions: usize,
    pub coin_visits: usize,
    pub batch_bytes: u64,
}

pub enum ResultPage {
    Stored,
    Waiting(State),
    /// Private observations only. The externally selected branch and
    /// the native publication have distinct generations.
    Ready {
        original: client::Original,
        selected: Stamp,
        native_generation: u64,
        import_epoch: u64,
        native_tip: Hash64,
        owner: OwnerRead,
        first: Option<SuccessorReceipt>,
        last: Option<SuccessorReceipt>,
        count: u64,
        fees: u64,
    },
}

pub struct Host<'n, 'a> {
    node: &'n Consensus,
    selection: Source<'n, 'a>,
    writer: Writer,
    limits: Limits,
    seen: Option<Stamp>,
    pub(super) phase: Phase,
}

impl Consensus {
    /// No implicit path creation. The store must be dedicated and exclusive.
    pub fn open_private_owner<'n, 'a: 'n>(
        &'n self,
        db: Arc<DB>,
        selection: impl Into<Source<'n, 'a>>,
        limits: Limits,
    ) -> io::Result<Host<'n, 'a>> {
        if limits.pages == 0 || limits.transactions == 0 || limits.coin_visits == 0 || limits.batch_bytes == 0 {
            return Err(conflict());
        }
        Ok(Host {
            node: self,
            selection: selection.into(),
            writer: self.isolated_owner_writer(db)?,
            limits,
            seen: None,
            phase: Phase::Running,
        })
    }
}

fn signed_at(order: &[Hash64], ordinal: u32, original: &Transaction, body: &[Transaction], index: usize) -> io::Result<()> {
    let tx = body.get(index).ok_or_else(missing)?;
    let signed = hashing::tx::hash(original);
    if index == 0
        || !original.id_is_current()
        || !tx.id_is_current()
        || signed != hashing::tx::hash(tx)
        || order.get(ordinal as usize) != Some(&signed)
        || order.iter().filter(|h| **h == signed).count() != 1
    {
        return Err(conflict());
    }
    Ok(())
}

fn charge(remaining: &mut usize, n: usize) -> io::Result<()> {
    *remaining = remaining.checked_sub(n).ok_or_else(missing)?;
    Ok(())
}

impl Cut<'_> {
    fn check(&self, expected: Stamp, limits: &Limits) -> io::Result<()> {
        let a = self.archive;
        if self.stamp != expected {
            return Err(missing());
        }
        if a.pages.len() > limits.pages {
            return Err(missing());
        }
        if expected.tip != a.tip.hash
            || a.current.parent() != expected.tip
            || expected.daa != a.tip.daa_score
            || expected.root != a.current.native.state_root()
            || hashing::header::hash(a.tip) != expected.tip
        {
            return Err(conflict());
        }
        let mut transactions = limits.transactions;
        let mut visits = limits.coin_visits;
        charge(&mut visits, a.registration.original_coins.len())?;
        charge(&mut visits, a.registration.funding.len())?;
        let mut parent = a.base.parent();
        let mut root = a.base.native.state_root();
        let mut daa = a.base.daa;
        let mut lane = Lane::Committee;
        let mut opened = false;
        for page in a.pages {
            charge(&mut transactions, page.body.len())?;
            if page.parent.parent() != parent
                || page.parent.native.state_root() != root
                || page.parent.native.last_point().is_none_or(|v| v.daa_score != daa)
                || page.header.daa_score < daa
                || page.after.parent() != page.header.hash
                || page.after.daa != page.header.daa_score
                || page.after.native.last_point().is_none_or(|v| v.daa_score != page.header.daa_score)
                || !page.header.direct_parents().contains(&parent)
                || page.header.daa_score != page.parent.daa
                || !page.body.first().is_some_and(Transaction::is_coinbase)
                || hashing::header::hash(page.header) != page.header.hash
            {
                return Err(conflict());
            }
            if a.opening == Some(page.header.hash) {
                if opened {
                    return Err(conflict());
                }
                opened = true;
            }
            let mut physical = page.body.iter().enumerate().skip(1).filter_map(|(i, t)| isolated_carrier(t).map(|kind| (i, kind)));
            match (physical.next(), page.entry.as_ref()) {
                (None, None) => (),
                (Some(_), None) => return Err(missing()),
                (Some((idx, kind)), Some(e)) if kind.uses_v2_funds() && idx == e.body_index && physical.next().is_none() => {
                    lane = lane.next(kind, opened, e.decision.is_some())?;
                    // Reserve both mappings even when this page does not cross a fork.
                    charge(&mut visits, e.native.coins.len())?;
                    charge(&mut visits, e.native.coins.len())?;
                    charge(&mut transactions, e.accepted_hashes.len())?;
                    if e.parent != parent
                        || e.accepting != page.header.hash
                        || e.native.parent != parent
                        || e.native.accepting != e.accepting
                    {
                        return Err(conflict());
                    }
                    signed_at(e.accepted_hashes, e.ordinal, e.original, page.body, idx)?;
                }
                _ => return Err(conflict()),
            }
            parent = page.header.hash;
            root = page.after.native.state_root();
            daa = page.header.daa_score;
        }
        if parent != expected.tip || root != expected.root || daa != expected.daa || opened != a.opening.is_some() {
            return Err(missing());
        }
        Ok(())
    }
}

fn undoable(live: Stamp, retired: Stamp, last: Hash64, old_tail: Option<Hash64>, still_live: bool) -> io::Result<()> {
    if retired.generation >= live.generation || last == Hash64::default() || old_tail != Some(last) || still_live {
        return Err(missing());
    }
    Ok(())
}

impl Selection<'_> {
    fn route(&self, last: Option<Hash64>) -> io::Result<Request> {
        match last {
            Some(last) if !self.live.archive.pages.iter().any(|p| p.entry.as_ref().is_some_and(|e| e.accepting == last)) => {
                Ok(Request::Undo { retired: self.retired.as_ref().ok_or_else(missing)?.stamp, last })
            }
            _ => Ok(Request::Resume),
        }
    }

    fn pin(
        &self,
        expected: Stamp,
        request: Request,
        limits: &Limits,
        params: &kaspa_consensus_core::config::params::Params,
    ) -> io::Result<(Archive<'_>, Update)> {
        self.live.check(expected, limits)?;
        match request {
            Request::Enroll => Ok((*self.live.archive, Update::Enroll)),
            Request::Resume => Ok((*self.live.archive, Update::Resume)),
            Request::Undo { retired, last } => {
                let cut = self.retired.as_ref().ok_or_else(missing)?;
                cut.check(retired, limits)?;
                let a = self.live.archive;
                let old = cut.archive;
                if a.base.parent() != old.base.parent()
                    || a.base.native.state_root() != old.base.native.state_root()
                    || a.registration.grant != old.registration.grant
                    || a.registration.terms.account != old.registration.terms.account
                {
                    return Err(conflict());
                }
                // The writer checks only the retired prefix during undo. A
                // missing paid row hidden in a substituted quiet body on the
                // live branch must never authorize detaching the old cursor.
                for page in a.pages {
                    crate::model::stores::isolated_recovery_v2::adapter::check_private_link(
                        params,
                        &Link { header: page.header, selected: page.parent, body: page.body },
                    )?;
                }
                let pos = old.pages.iter().position(|p| p.entry.as_ref().is_some_and(|e| e.accepting == last)).ok_or_else(missing)?;
                let pages = &old.pages[..=pos];
                let tail = &pages[pos];
                undoable(
                    expected,
                    retired,
                    last,
                    tail.entry.as_ref().map(|e| e.accepting),
                    a.pages.iter().any(|p| p.header.hash == last),
                )?;
                let opening = old.opening.filter(|id| pages.iter().any(|p| p.header.hash == *id));
                Ok((Archive { pages, opening, tip: tail.header, current: tail.after, ..*old }, Update::Undo(last)))
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lane {
    Committee,
    Owner,
    Spend,
}
impl Lane {
    fn next(self, kind: IsolatedCarrier, opened: bool, decision: bool) -> io::Result<Self> {
        use IsolatedCarrier::*;
        match kind {
            VoteV2 | ApplyV2 if self == Self::Committee && !opened && decision => Ok(Self::Committee),
            OwnerWindow if self != Self::Spend && opened && !decision => Ok(Self::Owner),
            SuccessorSpend if self != Self::Committee && opened && !decision => Ok(Self::Spend),
            _ => Err(conflict()),
        }
    }
}

fn reserve<T>(v: &mut Vec<T>, n: usize) -> io::Result<()> {
    v.try_reserve_exact(n).map_err(|_| missing())
}

fn registration_inventory(
    scheme: kaspa_muhash::MuHashScheme,
    commitment: Hash64,
    original: &UtxoCollection,
    funding: &UtxoCollection,
) -> io::Result<()> {
    use kaspa_consensus_core::muhash::MuHashExtensions;
    let mut all = kaspa_muhash::MuHash::new_with_scheme(scheme);
    for (point, coin) in original {
        all.add_utxo(point, coin);
    }
    if all.finalize() != commitment || funding.iter().any(|(point, coin)| original.get(point) != Some(coin)) {
        return Err(conflict());
    }
    Ok(())
}

impl Archive<'_> {
    fn check_inventory(&self, node: &Consensus) -> io::Result<()> {
        let anchor = node.get_header(self.base.parent()).map_err(|_| missing())?;
        if anchor.hash != self.base.parent() || hashing::header::hash(&anchor) != self.base.parent() || anchor.daa_score != self.base.daa {
            return Err(conflict());
        }
        registration_inventory(
            node.config.params.utxo_commitment_scheme_at(anchor.daa_score),
            anchor.utxo_commitment,
            self.registration.original_coins,
            self.registration.funding,
        )
    }

    fn replay(
        &self,
        node: &Consensus,
        writer: &mut Writer,
        publication: OwnerCut,
        update: Update,
        limit: u64,
        allow_write: bool,
    ) -> io::Result<Outcome> {
        self.check_inventory(node)?;
        let mut branch = Vec::new();
        let mut committee = Vec::new();
        let mut owners = Vec::new();
        let mut spends = Vec::new();
        let mut originals = Vec::new();
        let count = self.pages.iter().filter(|p| p.entry.is_some()).count();
        reserve(&mut branch, self.pages.len())?;
        reserve(&mut originals, count)?;
        reserve(&mut committee, count)?;
        reserve(&mut owners, count)?;
        reserve(&mut spends, count)?;
        let mut opening = None;
        let mut lane = Lane::Committee;
        for page in self.pages {
            let header = page.header;
            let selected = page.parent;
            branch.push(Link { header, selected, body: page.body });
            let Page { window, reserved, policy, .. } = *page;
            if Some(header.hash) == self.opening {
                if opening.is_some() {
                    return Err(conflict());
                }
                opening = Some(Opening { header, selected, policy, window, reserved });
            }
            let Some(e) = &page.entry else { continue };
            let kind = isolated_carrier(e.original).ok_or_else(conflict)?;
            lane = lane.next(kind, opening.is_some(), e.decision.is_some())?;
            let at = Origin { parent: e.parent, accepting: e.accepting, carrier: e.accepting, ordinal: e.ordinal };
            let rows = match lane {
                Lane::Committee => &mut committee,
                Lane::Owner => &mut owners,
                Lane::Spend => &mut spends,
            };
            rows.push((at, e.original));
            originals.push(Operation { window, reserved, policy, median: e.median, decision: e.decision });
        }
        if opening.is_some() != self.opening.is_some() {
            return Err(missing());
        }
        let r = self.registration;
        let registration = RegisteredHistory {
            grant: r.grant,
            terms: r.terms,
            keys: r.keys,
            signatures: r.signatures,
            cancellation: r.cancellation,
            payer_nonce: r.payer_nonce,
            funding: r.funding,
            committee: &committee,
        };
        let source = Replay {
            base: self.base,
            initial_policy: self.initial,
            branch: &branch,
            registration,
            owners: &owners,
            spends: &spends,
            originals: &originals,
            opening,
            tip: self.tip,
            current: self.current,
        };
        let mut entries = self.pages.iter().filter_map(|p| p.entry.as_ref());
        node.replay_isolated_owner(
            writer,
            publication,
            &source,
            |link| {
                let Some(e) = entries.next() else {
                    return Err(crate::errors::RuleError::LocalNativeStateContextUnavailable(
                        kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
                    ));
                };
                node.virtual_processor.walk_owner_funds(link, &e.native, e.median)
            },
            update,
            limit,
            allow_write,
        )
    }
}

// The authenticated replay checked every interior receipt. Never infer
// absence or an aggregate fee from the endpoints alone.
fn receipt_range(count: u64, fees: u64, same: bool, first_fee: u64, last_fee: u64) -> bool {
    match count {
        0 => false,
        1 => same && fees == first_fee && first_fee == last_fee,
        _ => !same && first_fee.checked_add(last_fee).is_some_and(|pair| if count == 2 { pair == fees } else { pair <= fees }),
    }
}

fn observe_stamp(seen: &mut Option<Stamp>, expected: Stamp) -> io::Result<()> {
    if let Some(previous) = *seen {
        if previous.generation > expected.generation {
            return Err(missing());
        }
        if previous.generation == expected.generation && previous != expected {
            return Err(conflict());
        }
    }
    *seen = Some(expected);
    Ok(())
}

fn drive_pages(
    start: Start,
    mut remaining: usize,
    mut visit: impl FnMut(Option<Request>, bool) -> io::Result<ResultPage>,
) -> io::Result<ResultPage> {
    if remaining == 0 {
        return Err(conflict());
    }
    let mut request = (start == Start::Enroll).then_some(Request::Enroll);
    loop {
        let allow_write = remaining != 0;
        match visit(request.take(), allow_write)? {
            ResultPage::Stored if allow_write => remaining -= 1,
            outcome => return Ok(outcome),
        }
    }
}

impl client::Source for Host<'_, '_> {
    fn replay_selected(&mut self, expected: Stamp) -> io::Result<client::Replay> {
        let mut page = None;
        self.visit_read(expected, None, false, None, |ready| page = Some(ready))?;
        page.ok_or_else(missing)
    }
}

impl Host<'_, '_> {
    /// This is the concrete host type required by the private SDK/Wallet
    /// observation. A notice, public RPC response or mock source cannot
    /// be substituted for this replay.
    pub fn review_pinned(&mut self, expected: Stamp, original: client::Original) -> io::Result<client::Observation<Self>> {
        client::observe(self, expected, original)
    }

    /// Pair a previously retained wallet registration with the native
    /// anchor independently rechecked under this private selection lease.
    pub fn review_registered(
        &mut self, expected: Stamp, original: client::Original, saved: client::SavedRegistration,
    ) -> io::Result<client::Observation<Self>> {
        self.review_pinned(expected, original)?.bind_registration(saved)
    }

    /// Reauthenticate the durable owner and successor receipts without
    /// enrolling, advancing a journal or publishing a wallet notice.
    /// Stored means a writable synchronization is still required.
    pub fn review(&mut self, expected: Stamp) -> io::Result<ResultPage> {
        self.visit(expected, None, false, None)
    }

    /// Resume from the durable head. Never implicitly enroll. The last
    /// write gets a fresh, read-only pass even if the write budget ran out.
    /// Stored means that the read-back found work for a subsequent call.
    pub fn synchronize(&mut self, expected: Stamp, max_writes: usize, wallet_directory: Option<&Path>) -> io::Result<ResultPage> {
        self.drive(expected, Start::Resume, max_writes, wallet_directory)
    }

    pub(super) fn preflight_source(&mut self, expected: Stamp, initial: bool) -> io::Result<()> {
        if initial {
            // Loss of the whole archive is never a first enrollment.
            self.writer.require_vacant_origin()?;
        }
        // Exercise the actual next writer transition without permitting a
        // commit or publishing a notice before the source batch is durable.
        self.visit(expected, initial.then_some(Request::Enroll), false, None)?;
        Ok(())
    }

    pub(super) fn check_source(&self, expected: Stamp, publication: OwnerCut) -> io::Result<()> {
        let _session = self.node.acquire_session();
        let last = self.writer.paid_tip()?;
        self.selection.read(self.node, expected, &self.limits, last, |lease| {
            let request = lease.route(last)?;
            lease.pin(expected, request, &self.limits, &self.node.config.params)?;
            self.node.check_owner_anchor(publication, lease.live.archive.base)?;
            lease.live.archive.check_inventory(self.node)?;
            if !matches!(request, Request::Undo { .. }) {
                for page in lease.live.archive.pages {
                    crate::model::stores::isolated_recovery_v2::adapter::check_private_link(
                        &self.node.config.params,
                        &Link { header: page.header, selected: page.parent, body: page.body },
                    )?;
                }
            }
            Ok(())
        })
    }

    pub(super) fn drive(
        &mut self,
        expected: Stamp,
        start: Start,
        max_writes: usize,
        wallet_directory: Option<&Path>,
    ) -> io::Result<ResultPage> {
        drive_pages(start, max_writes, |request, allow_write| self.visit(expected, request, allow_write, wallet_directory))
    }

    /// One explicit step. Reenter after Stored with a fresh selection.
    pub fn step(&mut self, expected: Stamp, request: Request, wallet_directory: Option<&Path>) -> io::Result<ResultPage> {
        self.visit(expected, Some(request), true, wallet_directory)
    }

    /// Blocking integration-host entry. Never call from a consensus callback.
    /// One external lease covers routing, original lookup and publication.
    fn visit(
        &mut self,
        expected: Stamp,
        requested: Option<Request>,
        allow_write: bool,
        wallet_directory: Option<&Path>,
    ) -> io::Result<ResultPage> {
        self.visit_read(expected, requested, allow_write, wallet_directory, drop)
    }

    fn visit_read(
        &mut self,
        expected: Stamp,
        requested: Option<Request>,
        allow_write: bool,
        wallet_directory: Option<&Path>,
        retain: impl FnOnce(client::Replay),
    ) -> io::Result<ResultPage> {
        let _session = self.node.acquire_session();
        let last = match requested {
            Some(Request::Undo { last, .. }) => Some(last),
            Some(_) => None,
            None => self.writer.paid_tip()?,
        };
        self.selection.read(self.node, expected, &self.limits, last, |lease| {
            observe_stamp(&mut self.seen, expected)?;
            let request = match requested {
                Some(request) => request,
                None => lease.route(last)?,
            };
            let (archive, update) = lease.pin(expected, request, &self.limits, &self.node.config.params)?;
            let publication = self.node.owner_publication(self.phase)?;
            let result = archive.replay(self.node, &mut self.writer, publication, update, self.limits.batch_bytes, allow_write)?;
            match result {
                Outcome::Stored | Outcome::Pending => Ok(ResultPage::Stored),
                Outcome::Waiting(s) => Ok(ResultPage::Waiting(s)),
                Outcome::Ready(view) => {
                    let terms = &archive.registration.terms;
                    if matches!(request, Request::Undo { .. })
                        || (view.owner.tip, view.owner.daa) != (expected.tip, expected.daa)
                        || (view.owner.genesis, view.owner.owner, view.owner.original_generation)
                            != (terms.genesis, terms.account.owner, terms.account.generation)
                        || view.payments.is_some_and(|p| !view.owner.matches_successor(&p.first)
                            || !view.owner.matches_successor(&p.last)
                            || !receipt_range(p.count, p.fees, p.first == p.last, p.first.fee, p.last.fee))
                    {
                        return Err(conflict());
                    }
                    let original = client::Original {
                        network: terms.network,
                        genesis: terms.genesis,
                        account: terms.account,
                        successor_policy: terms.successor_policy,
                        grant: archive.registration.grant,
                    };
                    let replay = client::Replay {
                        original,
                        anchor_root: archive.base.native.state_root(),
                        anchor_daa: archive.base.daa,
                        selected: expected,
                        native_generation: publication.at.0,
                        import_epoch: publication.at.1,
                        native_tip: publication.at.2,
                        owner: view.owner,
                        first: view.payments.map(|p| p.first),
                        last: view.payments.map(|p| p.last),
                        count: view.payments.map_or(0, |p| p.count),
                        fees: view.payments.map_or(0, |p| p.fees),
                    };
                    replay.validate(expected, original)?;
                    let staged = wallet_directory.map(|dir| view.notices.stage(dir)).transpose()?;
                    self.node.with_owner_cut(publication, || match staged {
                        Some(pending) => pending.install(archive.tip),
                        None => Ok(()),
                    })?;
                    let ready = ResultPage::Ready {
                        original,
                        selected: replay.selected,
                        native_generation: replay.native_generation,
                        import_epoch: replay.import_epoch,
                        native_tip: replay.native_tip,
                        owner: replay.owner,
                        first: replay.first,
                        last: replay.last,
                        count: replay.count,
                        fees: replay.fees,
                    };
                    retain(replay);
                    Ok(ready)
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        constants::TX_VERSION,
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        tx::{TransactionInput, TransactionOutpoint},
    };

    #[test]
    fn private_successor_endpoints_do_not_hide_duplicates_or_an_inconsistent_fee_total() {
        assert!(receipt_range(1, 3, true, 3, 3));
        assert!(receipt_range(2, 8, false, 3, 5));
        assert!(receipt_range(3, 12, false, 3, 5));
        assert!(!receipt_range(0, 0, true, 0, 0));
        assert!(!receipt_range(2, 6, true, 3, 3));
        assert!(!receipt_range(2, 9, false, 3, 5));
        assert!(!receipt_range(3, 6, false, 3, 5));
        assert!(!receipt_range(3, 6, false, u64::MAX, 7));
    }

    #[test]
    fn registration_requires_the_whole_set_and_the_original_funding_entry() {
        use kaspa_consensus_core::{
            muhash::MuHashExtensions,
            tx::{ScriptPublicKey, UtxoEntry},
        };
        use kaspa_muhash::{MuHash, MuHashScheme};
        let p = TransactionOutpoint::new(Hash64::from_u64_word(1), 0);
        let q = TransactionOutpoint::new(Hash64::from_u64_word(2), 0);
        let coin = |value| UtxoEntry::new(value, ScriptPublicKey::new(0, vec![1].into()), 3, false);
        let mut funding = UtxoCollection::new();
        funding.insert(p, coin(5));
        let mut all = funding.clone();
        all.insert(q, coin(7));
        for scheme in [MuHashScheme::LegacyV1, MuHashScheme::Shake256V2] {
            let mut set = MuHash::new_with_scheme(scheme);
            for (point, coin) in &all {
                set.add_utxo(point, coin);
            }
            let root = set.finalize();
            registration_inventory(scheme, root, &all, &funding).unwrap();
            assert!(registration_inventory(scheme, root, &funding, &funding).is_err());
            let mut changed = funding.clone();
            changed.insert(p, coin(6));
            assert!(registration_inventory(scheme, root, &all, &changed).is_err());
        }
    }

    #[test]
    fn private_order_is_not_body_order_and_another_witness_is_not_the_original() {
        let h = Hash64::from_u64_word;
        let signed = |w| {
            Transaction::new(
                TX_VERSION,
                vec![TransactionInput::new(TransactionOutpoint::new(h(7), 1), vec![w], 0, 1)],
                vec![],
                0,
                SUBNETWORK_ID_PALW_LIFECYCLE,
                0,
                vec![1],
            )
        };
        let original = signed(2);
        let body = [signed(9), signed(1), signed(2)];
        let digest = hashing::tx::hash(&original);
        signed_at(&[digest], 0, &original, &body, 2).unwrap();
        for (order, ordinal, index) in [(vec![digest], 2, 2), (vec![digest], 0, 1), (vec![digest, digest], 1, 2), (vec![digest], 0, 0)]
        {
            assert_eq!(signed_at(&order, ordinal, &original, &body, index).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
        assert_eq!(signed_at(&[digest], 0, &original, &body, 3).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    fn retired_owner_does_not_undo_a_shared_operation_or_a_stale_generation() {
        let h = Hash64::from_u64_word;
        let live = Stamp { generation: 9, tip: h(8), root: h(7), daa: 101 };
        let retired = Stamp { generation: 8, tip: h(5), root: h(4), ..live };
        undoable(live, retired, h(3), Some(h(3)), false).unwrap();
        assert!(undoable(live, retired, h(3), Some(h(3)), true).is_err());
        assert!(undoable(live, retired, h(2), Some(h(3)), false).is_err());
        assert!(undoable(live, retired, h(3), None, false).is_err());
        assert!(undoable(live, Stamp { generation: 9, ..retired }, h(3), Some(h(3)), false).is_err());
        assert!(undoable(retired, live, h(3), Some(h(3)), false).is_err());
    }

    #[test]
    fn direct_owner_handoff_cannot_reopen_committee_or_skip_owner_history() {
        use IsolatedCarrier::*;
        let committee = Lane::Committee.next(VoteV2, false, true).unwrap().next(ApplyV2, false, true).unwrap();
        assert!(committee.next(VoteV2, false, false).is_err());
        assert!(committee.next(ApplyV2, true, true).is_err());
        assert!(committee.next(OwnerWindow, false, false).is_err());
        assert!(committee.next(SuccessorSpend, true, false).is_err());
        let owner = committee.next(OwnerWindow, true, false).unwrap();
        assert!(owner.next(OwnerWindow, true, true).is_err());
        assert!(owner.next(ApplyV2, false, true).is_err());
        let spent = owner.next(SuccessorSpend, true, false).unwrap();
        assert!(spent.next(OwnerWindow, true, false).is_err());
        assert!(spent.next(SuccessorSpend, true, false).is_ok());
        for kind in [OwnerV1, FreezeV1, ActivateV1, Invalid] {
            assert!(committee.next(kind, false, true).is_err());
        }
    }

    #[test]
    fn whole_replay_capacity_is_not_refilled_by_a_quiet_page() {
        let mut left = 5;
        charge(&mut left, 3).unwrap();
        assert!(charge(&mut left, usize::MAX).is_err());
        assert_eq!(left, 2);
        charge(&mut left, 2).unwrap();
        assert_eq!(charge(&mut left, 1).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }
}
