//! Source custody for an explicitly authenticated private owner. The source
//! DB and the effects DB are separate, exclusive, pre-opened handles. The
//! signer roster, private parent choice, credential health and approvals
//! always come from the live external lease, never from either database.
mod context;
use super::*;
use archive::log::position;
use kaspa_consensus_core::{
    hashing,
    header::Header,
    palw_native_resource_v1::reserve_native_requests_v1,
    pq_accounts::native::recovery_fee::{
        ledger::Window,
        transport_capacity::Reservations,
        transport_v2::{Policy, owner},
    },
    tx::Transaction,
};
use parking_lot::RwLock;
use std::path::Path;

/// Both orders originate at the private selector. On restart only their
/// independently authenticated signed hashes need to be supplied again.
#[derive(Clone, Copy)]
pub enum Sequence<'a> {
    Signed(&'a [Transaction]),
    Retained(&'a [Hash64]),
}

pub struct Accepted<'a> {
    pub header: &'a Header,
    pub parent: &'a Prefix<'a>,
    pub after: &'a Prefix<'a>,
    pub body: Sequence<'a>,
    pub direct: Sequence<'a>,
    pub window: Window,
    pub reserved: Reservations,
    pub policy: &'a Policy<'a>,
    pub walk: Option<DirectWalk<'a>>,
}

pub struct Branch<'a> {
    pub stamp: Stamp,
    pub base: &'a Prefix<'a>,
    pub initial: &'a Policy<'a>,
    pub registration: &'a Registration<'a>,
    pub pages: &'a [Accepted<'a>],
    pub opening: Option<Hash64>,
}

pub struct Authority<'a> {
    pub live: Branch<'a>,
    pub retired: Option<Branch<'a>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Record the initial pre-freeze enrollment with an empty suffix.
    Enroll,
    /// Retain a newly selected generation, conditional on the previous
    /// publication. Never accepts an existing effects DB as an origin.
    Publish { previous: Stamp },
    /// Do not populate even a single missing source row.
    Resume,
}

pub struct Launch<'n, 'a> {
    pub genesis: Hash64,
    pub source: Arc<DB>,
    pub effects: Arc<DB>,
    pub authority: &'n RwLock<Authority<'a>>,
    pub expected: Stamp,
    pub mode: Mode,
    pub limits: Limits,
    pub source_bytes: u64,
    pub max_writes: usize,
    pub wallet_directory: Option<&'n Path>,
}

const PREFIX: &[u8] = b"private-owner-source/v1/";
const HEAD: &[u8] = b"private-owner-source/v1/head";
const REGISTRATION: &[u8] = b"private-owner-source/v1/registration";
type Identity = (u64, Hash64, Hash64, u64);
type PageId = (Hash64, Hash64, Hash64, Vec<Hash64>, Vec<Hash64>);

fn identity(s: Stamp) -> Identity {
    (s.generation, s.tip, s.root, s.daa)
}

fn manifest_key(s: Stamp) -> Vec<u8> {
    [PREFIX, b"generation/", &s.generation.to_be_bytes()].concat()
}

fn tx_key(hash: Hash64) -> Vec<u8> {
    [PREFIX, b"signed/", hash.as_byte_slice()].concat()
}

fn check_mode(mode: Mode, selected: Stamp, current: Option<Identity>) -> io::Result<bool> {
    if let Mode::Publish { previous } = mode
        && previous.generation >= selected.generation
    {
        return Err(conflict());
    }
    if current == Some(identity(selected)) {
        return Ok(false);
    }
    match (mode, current) {
        (Mode::Enroll, None) => Ok(true),
        (Mode::Publish { previous }, Some(prior)) if prior == identity(previous) => Ok(true),
        _ => Err(missing()),
    }
}

fn take(budget: &mut u64, amount: u64) -> io::Result<()> {
    *budget = budget.checked_sub(amount).ok_or_else(missing)?;
    Ok(())
}

fn allocate<T>(length: usize) -> io::Result<Vec<T>> {
    let mut v = Vec::new();
    v.try_reserve_exact(length).map_err(|_| missing())?;
    Ok(v)
}

struct SourceBatch {
    db: DB,
    batch: rocksdb::WriteBatch,
    remaining: u64,
    limit: u64,
}
impl SourceBatch {
    fn open(source: Arc<DB>, limit: u64) -> io::Result<(Self, Option<Identity>)> {
        let db = Arc::try_unwrap(source).map_err(|_| missing())?;
        let head = db.get_pinned(HEAD).map_err(io::Error::other)?.map(|bytes| borsh::from_slice::<Identity>(&bytes)).transpose()?;
        {
            let mut iter = db.raw_iterator();
            iter.seek_to_first();
            if iter.key().is_some_and(|k| !k.starts_with(PREFIX)) || iter.key().is_some() != head.is_some() {
                return Err(conflict());
            }
            iter.status().map_err(io::Error::other)?;
            iter.seek_to_last();
            if iter.key().is_some_and(|k| !k.starts_with(PREFIX)) {
                return Err(conflict());
            }
            iter.status().map_err(io::Error::other)?;
        }
        Ok((Self { db, batch: rocksdb::WriteBatch::default(), remaining: limit, limit }, head))
    }

    fn immutable(&mut self, key: &[u8], bytes: &[u8], allow_new: bool) -> io::Result<()> {
        if let Some(held) = self.db.get_pinned(key).map_err(io::Error::other)? {
            if &held[..] != bytes {
                return Err(conflict());
            }
        } else if allow_new {
            self.batch.put(key, bytes);
            if self.batch.size_in_bytes() as u64 > self.limit {
                return Err(missing());
            }
        } else {
            return Err(missing());
        }
        Ok(())
    }

    fn sequence(&mut self, input: Sequence<'_>, count: &mut usize, allow_new: bool) -> io::Result<(Vec<Transaction>, Vec<Hash64>)> {
        let length = match input {
            Sequence::Signed(rows) => rows.len(),
            Sequence::Retained(order) => order.len(),
        };
        *count = count.checked_sub(length).ok_or_else(missing)?;
        take(&mut self.remaining, u64::try_from(length).map_err(|_| missing())?.checked_mul(64).ok_or_else(missing)?)?;
        let mut signed = allocate(length)?;
        let mut order = allocate(length)?;
        for i in 0..length {
            let (tx, hash) = match input {
                Sequence::Signed(rows) => {
                    let tx = &rows[i];
                    take(&mut self.remaining, borsh::object_length(tx)? as u64)?;
                    if !tx.id_is_current() {
                        return Err(conflict());
                    }
                    let hash = hashing::tx::hash(tx);
                    self.immutable(&tx_key(hash), &borsh::to_vec(tx)?, allow_new)?;
                    (tx.clone(), hash)
                }
                Sequence::Retained(hashes) => {
                    let hash = hashes[i];
                    let held = self.db.get_pinned(tx_key(hash)).map_err(io::Error::other)?.ok_or_else(missing)?;
                    take(&mut self.remaining, held.len() as u64)?;
                    (decode_signed(hash, &held)?, hash)
                }
            };
            signed.push(tx);
            order.push(hash);
        }
        Ok((signed, order))
    }

    fn commit(&mut self, selected: Stamp) -> io::Result<()> {
        let head = borsh::to_vec(&identity(selected))?;
        self.batch.put(HEAD, &head);
        if self.batch.size_in_bytes() as u64 > self.limit || !kaspa_utils::storage_budget::global_writable() {
            return Err(missing());
        }
        let mut options = rocksdb::WriteOptions::default();
        options.set_sync(true);
        self.db.write_opt(std::mem::take(&mut self.batch), &options).map_err(io::Error::other)?;
        if self.db.get_pinned(HEAD).map_err(io::Error::other)?.as_deref() != Some(head.as_slice()) {
            return Err(missing());
        }
        Ok(())
    }
}

fn decode_signed(hash: Hash64, bytes: &[u8]) -> io::Result<Transaction> {
    let tx = borsh::from_slice::<Transaction>(bytes)?;
    if !tx.id_is_current() || hashing::tx::hash(&tx) != hash || borsh::to_vec(&tx)? != bytes {
        return Err(conflict());
    }
    Ok(tx)
}

struct Retained {
    ids: Vec<PageId>,
    pages: Vec<(Vec<Transaction>, Vec<Transaction>)>,
}

impl Branch<'_> {
    fn retain(
        &self,
        store: &mut SourceBatch,
        limits: &Limits,
        allow_new: bool,
        bound: bool,
        prior: Option<Hash64>,
    ) -> io::Result<Retained> {
        if self.pages.len() > limits.pages {
            return Err(missing());
        }
        take(&mut store.remaining, (self.pages.len() as u64).checked_mul(std::mem::size_of::<PageId>() as u64).ok_or_else(missing)?)?;
        let mut count = limits.transactions;
        let mut ids = allocate(self.pages.len())?;
        let mut pages = allocate(self.pages.len())?;
        let mut parent = self.base.parent();
        let mut root = self.base.native.state_root();
        let mut daa = self.base.daa;
        // A simple extension does not carry a retired branch. Every row
        // up to and including the old tip must already exist, including
        // transaction originals submitted again as Signed.
        let mut extending = prior.is_none_or(|tip| tip == parent);
        for next in self.pages {
            let h = next.header;
            if next.parent.parent() != parent
                || next.parent.native.state_root() != root
                || !h.direct_parents().contains(&parent)
                || hashing::header::hash(h) != h.hash
                || next.after.parent() != h.hash
                || next.after.daa != h.daa_score
                || h.daa_score < daa
            {
                return Err(conflict());
            }
            let append = allow_new && extending;
            let (body, physical) = store.sequence(next.body, &mut count, append)?;
            let (direct, order) = store.sequence(next.direct, &mut count, append)?;
            if bound {
                context::pin(store, next, self.opening == Some(h.hash), (&physical, &order), append)?;
            }
            extending |= prior == Some(h.hash);
            if !body.first().is_some_and(Transaction::is_coinbase) || position(&body, &direct)?.is_some() != next.walk.is_some() {
                return Err(conflict());
            }
            parent = h.hash;
            daa = h.daa_score;
            root = next.after.native.state_root();
            ids.push((parent, next.parent.native.state_root(), root, physical, order));
            pages.push((body, direct));
        }
        if !extending
            || (parent, root, daa) != (self.stamp.tip, self.stamp.root, self.stamp.daa)
            || self.opening.is_some_and(|id| !ids.iter().any(|row| row.0 == id))
        {
            return Err(missing());
        }
        let retained = Retained { ids, pages };
        let bytes = retained.manifest(self.stamp, self.opening)?;
        store.immutable(&manifest_key(self.stamp), &bytes, allow_new)?;
        Ok(retained)
    }

    fn originals<'s>(&'s self, rows: &'s Retained) -> io::Result<Vec<DirectPage<'s>>> {
        if rows.pages.len() != self.pages.len() {
            return Err(missing());
        }
        let mut pages = allocate(self.pages.len())?;
        for (row, (body, direct)) in self.pages.iter().zip(&rows.pages) {
            pages.push(DirectPage {
                header: row.header,
                parent: row.parent,
                after: row.after,
                body,
                accepted: direct,
                window: row.window,
                reserved: row.reserved,
                policy: row.policy,
                walk: row.walk,
            });
        }
        Ok(pages)
    }

    fn selected<'s>(&'s self, pages: &'s [DirectPage<'s>]) -> DirectBranch<'s> {
        DirectBranch {
            stamp: self.stamp,
            base: self.base,
            initial: self.initial,
            registration: self.registration,
            pages,
            opening: self.opening,
        }
    }
}

impl Retained {
    fn manifest(&self, stamp: Stamp, opening: Option<Hash64>) -> io::Result<Vec<u8>> {
        borsh::to_vec(&(identity(stamp), opening, self.ids.as_slice()))
    }

    // Extension is the only replacement that needs no retired branch.
    // Compare every original order, including quiet blocks before the fork.
    fn prior(&self, prior: Stamp, base: &Prefix<'_>, opening: Option<Hash64>) -> io::Result<Vec<u8>> {
        let end = if base.parent() == prior.tip {
            if base.native.state_root() != prior.root || base.daa != prior.daa {
                return Err(conflict());
            }
            0
        } else {
            self.ids.iter().position(|row| row.0 == prior.tip && row.2 == prior.root).ok_or_else(missing)? + 1
        };
        let prefix = &self.ids[..end];
        let old_opening = opening.filter(|h| prefix.iter().any(|row| row.0 == *h));
        borsh::to_vec(&(identity(prior), old_opening, prefix))
    }
}

fn registration(node: &Consensus, store: &mut SourceBatch, branch: &Branch<'_>, initial: bool, limits: &Limits) -> io::Result<bool> {
    let r = branch.registration;
    if r.funding.len() > limits.coin_visits || branch.pages.len() > limits.pages {
        return Err(missing());
    }
    let terms = r.terms;
    if terms.genesis != node.config.params.genesis.hash
        || r.grant.anchor != branch.base.parent()
        || r.grant.payment != owner::payment_id(branch.initial, r.grant.consent)?
    {
        return Err(conflict());
    }
    let proof =
        (terms.genesis, terms.account.owner, terms.account.generation, r.grant, r.payer_nonce, r.keys, r.signatures, r.cancellation);
    take(&mut store.remaining, borsh::object_length(&proof)? as u64)?;
    if terms.enroll(r.keys, r.signatures, r.cancellation).map_err(|_| conflict())?.id() != r.grant.consent {
        return Err(conflict());
    }
    let signed = borsh::to_vec(&proof)?;
    if !initial && store.db.get_pinned(REGISTRATION).map_err(io::Error::other)?.as_deref() == Some(signed.as_slice()) {
        return Ok(false);
    }
    let scheme = node.config.params.utxo_commitment_scheme_at(branch.base.daa);
    let bound = context::registration_image(&signed, scheme, r.funding, branch.base.policy)?;
    take(&mut store.remaining, (bound.len() - signed.len()) as u64)?;
    store.immutable(REGISTRATION, &bound, initial)?;
    Ok(true)
}

/// Issued just once by the active factory, never by staging or a store.
pub struct ColdOwner(pub(in crate::consensus) Arc<Consensus>);

impl ColdOwner {
    pub fn active(&self) -> &Consensus {
        &self.0
    }

    pub fn install(self, launch: Launch<'_, '_>) -> io::Result<ResultPage> {
        self.0.retain_private_owner(launch, Phase::Cold)
    }
}

impl Consensus {
    /// The external selection lease spans source generation, retention and
    /// the effects replay. No private parent is selected by inspecting a
    /// public rejection or by comparing two unauthenticated local copies.
    pub fn start_private_owner(&self, launch: Launch<'_, '_>) -> io::Result<ResultPage> {
        self.retain_private_owner(launch, Phase::Running)
    }

    fn retain_private_owner(&self, launch: Launch<'_, '_>, phase: Phase) -> io::Result<ResultPage> {
        self.check_isolated_owner_profile()?;
        let publication = self.owner_publication(phase)?;
        let Launch { genesis, source, effects, authority, mode, expected, limits, source_bytes, max_writes, wallet_directory } =
            launch;
        if !self.config.params.is_paid_devnet() || genesis != self.config.params.genesis.hash || max_writes == 0 || source_bytes == 0 {
            return Err(conflict());
        }
        let auth = authority.try_read().ok_or_else(missing)?;
        let live = &auth.live;
        if live.stamp != expected {
            return Err(missing());
        }
        if mode == Mode::Enroll && (!live.pages.is_empty() || live.opening.is_some() || auth.retired.is_some()) {
            return Err(conflict());
        }
        let _space = reserve_native_requests_v1(source_bytes.checked_mul(3).ok_or_else(missing)?).map_err(|_| missing())?;
        let (mut store, current) = SourceBatch::open(source, source_bytes)?;
        let advance = check_mode(mode, expected, current)?;
        let bound = registration(self, &mut store, live, mode == Mode::Enroll && advance, &limits)?;
        let retired = auth.retired.as_ref();
        let old = if let Some(branch) = retired {
            if branch.stamp.generation >= expected.generation {
                return Err(conflict());
            }
            if registration(self, &mut store, branch, false, &limits)? != bound
                || live.registration.funding != branch.registration.funding
            {
                return Err(conflict());
            }
            Some(branch.retain(&mut store, &limits, false, bound, None)?)
        } else {
            None
        };
        let prior = match mode {
            Mode::Publish { previous } if retired.is_none() => Some(previous.tip),
            _ => None,
        };
        let rows = live.retain(&mut store, &limits, advance, bound, prior)?;
        if let Mode::Publish { previous } = mode {
            if let Some(branch) = retired {
                if branch.stamp != previous {
                    return Err(missing());
                }
            } else {
                store.immutable(&manifest_key(previous), &rows.prior(previous, live.base, live.opening)?, false)?;
            }
        }
        let pages = live.originals(&rows)?;
        let old_pages = retired.zip(old.as_ref()).map(|(b, rows)| b.originals(rows)).transpose()?;
        let selection = RwLock::new(SelectedLog {
            live: live.selected(&pages),
            retired: retired.zip(old_pages.as_ref()).map(|(b, pages)| b.selected(pages)),
        });
        let mut host = self.open_private_owner(effects, &selection, limits)?;
        host.phase = phase;
        host.check_source(expected, publication)?;
        if advance {
            host.preflight_source(expected, mode == Mode::Enroll)?;
            self.with_owner_cut(publication, || store.commit(expected))?;
        }
        let start = if mode == Mode::Enroll { Start::Enroll } else { Start::Resume };
        host.drive(expected, start, max_writes, wallet_directory)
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
    fn cold_source_requires_an_explicit_first_publication_and_exact_previous_generation() {
        let h = Hash64::from_u64_word;
        let a = Stamp { generation: 1, tip: h(3), root: h(4), daa: 10 };
        let b = Stamp { generation: 2, tip: h(5), root: h(6), daa: 12 };
        let publish = Mode::Publish { previous: a };
        assert!(check_mode(Mode::Enroll, a, None).unwrap());
        assert!(!check_mode(Mode::Enroll, a, Some(identity(a))).unwrap());
        assert!(check_mode(Mode::Resume, a, None).is_err());
        assert!(check_mode(publish, b, None).is_err());
        assert!(check_mode(publish, b, Some(identity(a))).unwrap());
        // The source is durable, but effects may still need replay.
        assert!(!check_mode(publish, b, Some(identity(b))).unwrap());
        assert!(!check_mode(Mode::Resume, b, Some(identity(b))).unwrap());
        assert!(check_mode(Mode::Resume, a, Some(identity(b))).is_err());
        assert!(check_mode(publish, a, Some(identity(a))).is_err());
        assert!(check_mode(publish, b, Some(identity(Stamp { root: h(9), ..a }))).is_err());
        assert!(check_mode(Mode::Enroll, b, Some(identity(a))).is_err());
        assert!(check_mode(Mode::Resume, Stamp { generation: 3, ..a }, Some(identity(a))).is_err());
    }

    #[test]
    fn retained_originals_require_the_signed_hash_and_canonical_bytes() {
        let make = |byte| {
            Transaction::new(
                TX_VERSION,
                vec![TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(7), 0), vec![byte], 0, 1)],
                vec![],
                0,
                SUBNETWORK_ID_PALW_LIFECYCLE,
                0,
                vec![9],
            )
        };
        let a = make(1);
        let b = make(2);
        let id = hashing::tx::hash(&a);
        let mut bytes = borsh::to_vec(&a).unwrap();
        assert_eq!(hashing::tx::hash(&decode_signed(id, &bytes).unwrap()), id);
        assert_eq!(a.id(), b.id());
        assert!(decode_signed(id, &borsh::to_vec(&b).unwrap()).is_err());
        assert!(decode_signed(id, &bytes[..bytes.len() - 1]).is_err());
        bytes.push(0);
        assert!(decode_signed(id, &bytes).is_err());
    }

    #[test]
    fn retained_manifest_commits_quiet_gaps_and_the_two_orders_separately() {
        let h = Hash64::from_u64_word;
        let at = Stamp { generation: 8, tip: h(5), root: h(6), daa: 20 };
        let mut history = Retained {
            ids: vec![(h(3), h(1), h(4), vec![h(7)], vec![]), (h(5), h(4), h(6), vec![h(8), h(9)], vec![h(9), h(8)])],
            pages: vec![],
        };
        let expected = history.manifest(at, Some(h(3))).unwrap();
        assert_ne!(expected, history.manifest(at, None).unwrap());
        history.ids[1].4.reverse();
        assert_ne!(expected, history.manifest(at, Some(h(3))).unwrap());
        history.ids[1].4.reverse();
        history.ids[1].3.reverse();
        assert_ne!(expected, history.manifest(at, Some(h(3))).unwrap());
        history.ids[1].3.reverse();
        history.ids.remove(0);
        assert_ne!(expected, history.manifest(at, Some(h(3))).unwrap());
    }

    #[test]
    fn retained_byte_limit_never_resets_for_a_second_order_or_retired_branch() {
        let mut limit = 32;
        take(&mut limit, 20).unwrap();
        assert!(take(&mut limit, u64::MAX).is_err());
        assert_eq!(limit, 12);
        take(&mut limit, 12).unwrap();
        assert!(take(&mut limit, 1).is_err());
    }
}
