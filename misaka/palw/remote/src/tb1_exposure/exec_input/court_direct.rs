//! Direct reads are private to the caller. Only the missing coordinates
//! can enter the ordinary paid request builder. No implicit transfer of funds.
use super::opening_journal::{
    self,
    provider_archive::transport::{
        SignedArchiveMessage, Signer,
        ranges::{Batch, Scope, TAG},
    },
};
use kaspa_consensus_core::{Hash64, config::params::Params, palw_state_v2::PalwChainStateV2};
use kaspa_consensus_core::{
    block::Block,
    palw_tb1::{
        panel_material::{PublicOpening, authenticate_direct_opening},
        panel_policy::{panel_policy_for_accepted_exec, public_panel_policy_by_id},
        qf1_terminal_carrier::HistoryWork,
    },
};
use libcrux_ml_dsa::ml_dsa_87;
use std::borrow::Borrow;
use std::{
    collections::HashMap,
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    path::Path,
    time::{Duration, Instant},
};

fn randomness() -> io::Result<[u8; 32]> {
    let mut bytes = [0; 32];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn invalid(s: impl ToString) -> io::Error {
    io::Error::other(s.to_string())
}

#[derive(Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    providers: Vec<Endpoint>,
    timeout_ms: u64,
    max_bytes: u64,
    public_reserve_ms: u64,
}

/// Bare addresses retain their original PANEL meaning. A route may name a
/// role, never a caller-supplied signing key or a new payment beneficiary.
#[derive(Clone, Copy, serde::Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Endpoint {
    Panel(SocketAddr),
    Miner { miner: SocketAddr },
}
impl Endpoint {
    fn address(self) -> SocketAddr {
        match self {
            Self::Panel(addr) | Self::Miner { miner: addr } => addr,
        }
    }
}

pub struct Source<W = HistoryWork> {
    pub scope: Scope,
    pub provider: Vec<u8>,
    miner: Option<Vec<u8>>,
    work: W,
    remaining: u64,
    sampled: Instant,
    interval: u64,
}

impl Source {
    pub fn selected(params: &Params, state: &PalwChainStateV2, claim: Hash64, original: &Block, close: &Block) -> io::Result<Self> {
        Self::bound(params, state, claim, original.hash(), close.hash(), |chain| {
            HistoryWork::from_original_native_v1(chain.as_bytes(), state, claim, original, close)
                .map_err(|e| invalid(format!("Court Original: {e:?}")))?
                .ok_or_else(|| invalid("expired Original"))
        })
    }
}

impl<W: Borrow<HistoryWork>> Source<W> {
    fn bind_miner(&mut self, params: &Params, state: &PalwChainStateV2, close: Hash64) -> io::Result<()> {
        use kaspa_consensus_core::palw_fast_worker_v1::minimal_review::original_locator;
        let scope = &self.scope;
        if !params.palw_tb1_carriage.as_ref().is_some_and(|r| r.reserved_control())
            || original_locator(state, scope.claim)? != Some((scope.original, close))
        {
            return Err(invalid("direct Miner requires the selected reserved-control Original"));
        }
        let job = state.minimal_review_original_offer(scope.claim)?.ok_or_else(|| invalid("missing selected Miner Job"))?.offer;
        let terms = job.review.as_ref().ok_or_else(|| invalid("missing Miner terms"))?;
        let snapshot =
            state.minimal_review_candidate_snapshot(terms.candidate_snapshot)?.ok_or_else(|| invalid("missing Miner snapshot"))?;
        let set = state.minimal_review_candidate_set(scope.claim)?.ok_or_else(|| invalid("missing selected Miner work"))?;
        set.validate()?;
        let work = &set.source;
        if work.claim != scope.claim
            || work.result_commitment != scope.claim
            || work.original_block != scope.original
            || work.four_roots != scope.roots
            || work.profile != scope.profile
            || work.profile != job.profile
            || work.network != job.network
            || snapshot.network != job.network
            || snapshot.profile != job.profile
            || snapshot.lease != job.lease
            || snapshot.parent.block != terms.snapshot_parent
            || job.source_anchor != terms.snapshot_parent
            || snapshot.job_scope != job.job.id()
            || snapshot.miner_owner_key != job.job.owner
            || snapshot.miner_bond != terms.miner_bond
            || snapshot.miner_operator != work.miner_operator
            || snapshot.commitment() != work.review_candidates
            || snapshot.model != work.model
            || snapshot.execution_contract != work.execution_contract
            || state.qf1_original_producer(scope.claim, scope.original) != Some(snapshot.miner_bond)
            || snapshot.miner_signing_key.as_slice() == self.provider
        {
            return Err(invalid("different selected Court Miner or Original"));
        }
        self.miner = Some(snapshot.miner_signing_key.to_vec());
        Ok(())
    }

    fn bound(
        params: &Params,
        state: &PalwChainStateV2,
        claim: Hash64,
        original: Hash64,
        close: Hash64,
        history: impl FnOnce(Hash64) -> io::Result<W>,
    ) -> io::Result<Self> {
        let sampled = Instant::now();
        let receipt = state.fast_public_window(claim)?.ok_or_else(|| invalid("no authenticated paid supply"))?;
        let clock = state.fast_court_window(claim)?.ok_or_else(|| invalid("no selected Court clock"))?;
        if !clock.public_open()
            || !receipt.contains(clock.selected_ms)
            || receipt.original_block != original
            || receipt.claim != claim
            || clock.profile != receipt.profile
            || clock.opened_ms != Some(receipt.opened_ms)
            || state.tb1_exec_close_receipt(close).and_then(|r| r.preparation_for(close)).is_none()
        {
            return Err(invalid("inactive or different Court supply"));
        }
        let daa = state.last_point().ok_or_else(|| invalid("missing selected point"))?.daa_score;
        let chain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            params.net.to_string().as_bytes(),
            Some(params.genesis.hash),
        );
        let policy = panel_policy_for_accepted_exec(
            state,
            close,
            params.palw_tb1_panel_policy_at(daa).ok_or_else(|| invalid("inactive PANEL"))?,
        );
        let provider = public_panel_policy_by_id(params, policy).map_err(invalid)?.material_provider.to_vec();
        let work = history(chain)?;
        let authenticated = work.borrow();
        if authenticated.original_block != original {
            return Err(invalid("different direct Original"));
        }
        let scope = Scope {
            chain,
            claim,
            original: authenticated.original_block,
            roots: authenticated.roots,
            profile: receipt.profile,
            window: receipt.id()?,
            deadline_ms: receipt.closed_ms,
            provider: Scope::provider_id(&provider),
        };
        let remaining = state.fast_material_unreserved_ms(claim)?.ok_or_else(|| invalid("missing active service window"))?;
        Ok(Self { scope, provider, miner: None, work, remaining, sampled, interval: clock.service_interval_ms })
    }
}

impl Source {
    pub fn selected_for_read(
        params: &Params,
        state: &PalwChainStateV2,
        claim: Hash64,
        original: &Block,
        close: &Block,
        options: &Options,
    ) -> io::Result<Self> {
        let mut source = Self::selected(params, state, claim, original, close)?;
        if options.needs_miner() {
            source.bind_miner(params, state, close.hash())?;
        }
        Ok(source)
    }

    /// The server must explicitly opt into the original Miner's authority.
    /// Do not infer a role from the seed or share a PANEL signing key.
    pub fn selected_miner(
        params: &Params,
        state: &PalwChainStateV2,
        claim: Hash64,
        original: &Block,
        close: &Block,
    ) -> io::Result<Self> {
        let mut source = Self::selected(params, state, claim, original, close)?;
        source.bind_miner(params, state, close.hash())?;
        source.provider = source.miner.take().ok_or_else(|| invalid("missing selected Miner"))?;
        source.scope.provider = Scope::provider_id(&source.provider);
        Ok(source)
    }

    pub fn serve(
        &self,
        stream: &mut TcpStream,
        dir: &Path,
        model: Option<&Path>,
        sign: Signer<'_>,
        current: impl Fn() -> io::Result<()>,
    ) -> io::Result<()> {
        let mut tag = [0; 8];
        stream.read_exact(&mut tag)?;
        if &tag != TAG {
            return Err(invalid("expected direct Court read"));
        }
        let batch = Batch::accept(&self.scope, &SignedArchiveMessage::read_frame(stream)?)?;
        current()?;
        let mut records = HashMap::new();
        let mut items = Vec::new();
        for &q in batch.positions() {
            if q.index >= self.work.counts[q.tree as usize - 1] {
                return Err(invalid("outside signed Original"));
            }
            let parent = PublicOpening { tile: None, ..q };
            if q.tile.is_some() && !records.contains_key(&parent) {
                if let Ok(raw) = opening_journal::opening(dir, self.scope.claim, &self.work, parent, None)
                    && let Some((record, _)) = authenticate_direct_opening(&self.work, parent, None, &raw)
                {
                    records.insert(parent, record);
                }
            }
            let data = opening_journal::opening(dir, self.scope.claim, &self.work, q, model).ok().and_then(|raw| {
                let (record, _) = authenticate_direct_opening(&self.work, q, records.get(&parent).map(Vec::as_slice), &raw)?;
                if q.tile.is_none() {
                    records.insert(q, record);
                }
                Some(raw)
            });
            items.push(data);
        }
        current()?;
        batch.answer(items, sign)?.write_frame(stream)
    }
}

// Absolute time and cumulative bidirectional byte budget include failed attempts.
struct Meter<'a> {
    stream: TcpStream,
    until: Instant,
    left: &'a mut u64,
    sent: u64,
    received: u64,
}
fn timeout(until: Instant) -> io::Result<Duration> {
    until.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()).ok_or_else(|| io::ErrorKind::TimedOut.into())
}
impl Meter<'_> {
    fn limit(&self, n: usize) -> io::Result<usize> {
        if *self.left == 0 {
            return Err(invalid("direct transfer budget exhausted"));
        }
        Ok((*self.left).min(n as u64) as usize)
    }
}
impl Read for Meter<'_> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        self.stream.set_read_timeout(Some(timeout(self.until)?))?;
        let n = self.limit(b.len())?;
        let got = self.stream.read(&mut b[..n])?;
        self.received += got as u64;
        *self.left -= got as u64;
        Ok(got)
    }
}
impl Write for Meter<'_> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.stream.set_write_timeout(Some(timeout(self.until)?))?;
        let n = self.limit(b.len())?;
        let sent = self.stream.write(&b[..n])?;
        self.sent += sent as u64;
        *self.left -= sent as u64;
        Ok(sent)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

fn wanted(positions: &[PublicOpening]) -> Vec<PublicOpening> {
    let mut all = positions.to_vec();
    for &q in positions {
        if q.tile.is_some() {
            all.push(PublicOpening { tile: None, ..q });
        }
    }
    all.sort_by_key(|q| (q.tile.is_some(), q.tree as u8, q.wire_index()));
    all.dedup();
    all
}

impl Options {
    fn needs_miner(&self) -> bool {
        self.providers.iter().any(|p| matches!(p, Endpoint::Miner { .. }))
    }

    pub fn validate(&self, isolated: bool) -> io::Result<()> {
        if !(1..=8).contains(&self.providers.len())
            || self.providers.iter().enumerate().any(|(i, route)| {
                let p = route.address();
                p.port() == 0 || (isolated && !p.ip().is_loopback()) || self.providers[..i].iter().any(|other| other.address() == p)
            })
            || self.public_reserve_ms == 0
            || self.timeout_ms == 0
            || self.max_bytes == 0
        {
            return Err(invalid("invalid direct Court coordinates, providers or budget"));
        }

        Ok(())
    }
}

enum Route<'a> {
    Direct(Source<&'a HistoryWork>),
    FilingOnly,
    Deferred,
}

// Resident reads do not hold a consensus snapshot across network I/O.
// The native FactsWork has already recovered the retained source on this tip;
// no second copy of a pruned block, model, or journal is required here.
pub(super) fn probe(
    native: &dyn kaspa_consensus_core::api::ConsensusApi,
    params: &Params,
    work: &kaspa_consensus_core::palw_fast_worker_v1::minimal_review::FactsWorkV1,
    options: &Options,
    report: &dyn Fn(&Traffic),
    queries: &[PublicOpening],
    parent: Option<(PublicOpening, &[u8])>,
) -> io::Result<Option<HashMap<PublicOpening, Vec<u8>>>> {
    use kaspa_consensus_core::palw_fast_worker_v1::minimal_review::original_locator;
    let rules = params
        .palw_tb1_carriage
        .as_ref()
        .filter(|r| r.reserved_control())
        .ok_or_else(|| invalid("direct audit requires the reserved-control profile"))?;
    let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
    let mut selected = None;
    native.palw_tb1_read_schedule_state(work.parent, work.parent, &mut |state| {
        if selected.is_some() || state.last_point().map(|p| p.block) != Some(work.parent) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let (original, close) = original_locator(state, work.claim)?.ok_or(io::ErrorKind::WouldBlock)?;
        let offer = state.minimal_review_original_offer(work.claim)?.ok_or(io::ErrorKind::WouldBlock)?;
        if offer.id() != work.offer
            || offer.offer.lease != work.lease
            || state.minimal_review_facts(work.claim)?.as_ref() != Some(&work.facts)
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        // Before actual supply, absence is neither a failure nor permission to
        // request publicly. After timely notice the native filing tail survives
        // the end of direct service. Neither case needs a network connection.
        let window = state.fast_court_window(work.claim)?.ok_or_else(|| invalid("missing Court clock"))?;
        if !window.public_open() {
            selected = Some(if window.filing_open() { Route::FilingOnly } else { Route::Deferred });
            return Ok(());
        }
        // FactsWorkV1::read authenticated the exact Original, four roots,
        // ticket and job on this selected parent, including pruned sources.
        let mut source = Source::bound(params, state, work.claim, original, close, |_| Ok(&work.history))?;
        if options.needs_miner() {
            source.bind_miner(params, state, close)?;
        }
        selected = Some(Route::Direct(source));
        Ok(())
    })?;
    super::check_audit_view(native, work.parent, epoch)?;
    let mut options = options.clone();
    // One local poll must not allocate a second carriage slot to peer I/O.
    options.timeout_ms = options.timeout_ms.min(rules.interval_ms);
    let src = match selected.ok_or(io::ErrorKind::WouldBlock)? {
        Route::Direct(src) => src,
        Route::FilingOnly => return Ok(Some(HashMap::new())),
        Route::Deferred => return Ok(None),
    };
    let read = read_ranges(src, &options, queries, params.net.to_string().starts_with("devnet"), parent)?;
    // A stale import still consumed bytes. Its data cannot enter the checker.
    report(&read.traffic);
    super::check_audit_view(native, work.parent, epoch)?;
    Ok(Some(read.cache.into_iter().map(|(q, (_, raw))| (q, raw)).collect()))
}

struct Readings {
    // The decoded record authenticates dependent tiles. Keep the original path
    // only for the duration of this one private read.
    cache: HashMap<PublicOpening, (Vec<u8>, Vec<u8>)>,
    traffic: Traffic,
}

/// Local physical frame counts only. No coordinates, addresses, signatures,
/// model data or payment authority are exported to the observer.
#[derive(Default, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Traffic {
    window: Hash64,
    attempts: u64,
    contacted_routes: u64,
    sent_bytes: u64,
    received_bytes: u64,
    reserved_ms: u64,
    direct_budget_ms: u64,
    verified_items: u64,
    missing_items: u64,
    bad_openings: u64,
    bad_signatures: u64,
    malformed_replies: u64,
    transport_errors: u64,
    timeouts: u64,
    byte_limit: bool,
}

impl Traffic {
    fn failed(&mut self, error: io::ErrorKind, exhausted: bool) {
        match error {
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => self.timeouts += 1,
            io::ErrorKind::InvalidData => self.malformed_replies += 1,
            _ if exhausted => self.byte_limit = true,
            _ => self.transport_errors += 1,
        }
    }
}

fn budget(options: &Options, remaining: u64, elapsed: Duration, interval: u64, count: u64) -> (u64, u64) {
    // Each coordinate may require its own public batch (+1ms exclusive
    // deadline). Preserve the existing two additional turns for handoff.
    let service = interval.saturating_mul(count.saturating_add(2)).saturating_add(count);
    let reserve = options.public_reserve_ms.max(service);
    let spent = u64::try_from(elapsed.as_nanos().div_ceil(1_000_000)).unwrap_or(u64::MAX);
    (reserve, options.timeout_ms.min(remaining.saturating_sub(spent).saturating_sub(reserve)))
}

fn read_ranges<W: Borrow<HistoryWork>>(
    src: Source<W>,
    options: &Options,
    positions: &[PublicOpening],
    isolated: bool,
    parent_record: Option<(PublicOpening, &[u8])>,
) -> io::Result<Readings> {
    options.validate(isolated)?;
    if PublicOpening::retained_batch(src.scope.claim, positions).is_none() {
        return Err(invalid("invalid direct Court coordinates"));
    }
    let mut all = wanted(positions);
    if let Some((parent, _)) = parent_record {
        all.retain(|&q| q != parent);
    }
    let (reserve, allowance) = budget(options, src.remaining, src.sampled.elapsed(), src.interval, all.len() as u64);
    exchange(&src.scope, &src.provider, src.miner.as_deref(), options, all, reserve, allowance, parent_record, |q, parent, raw| {
        authenticate_direct_opening(src.work.borrow(), q, parent, raw).map(|(record, _)| record)
    })
}

fn exchange(
    scope: &Scope,
    provider: &[u8],
    miner: Option<&[u8]>,
    options: &Options,
    all: Vec<PublicOpening>,
    reserve: u64,
    allowance: u64,
    parent_record: Option<(PublicOpening, &[u8])>,
    authenticate: impl Fn(PublicOpening, Option<&[u8]>, &[u8]) -> Option<Vec<u8>>,
) -> io::Result<Readings> {
    use kaspa_consensus_core::palw_carriage::PALW_CARRIAGE_MAX_OPENINGS_PER_CALL as MAX;
    if Scope::provider_id(provider) != scope.provider || options.needs_miner() && miner.is_none() {
        return Err(invalid("direct Court authority changed"));
    }
    let mut traffic = Traffic { window: scope.window, reserved_ms: reserve, direct_budget_ms: allowance, ..Default::default() };
    if allowance == 0 {
        return Ok(Readings { cache: HashMap::new(), traffic });
    }
    let end = Instant::now().checked_add(Duration::from_millis(allowance)).ok_or_else(|| invalid("Court time overflow"))?;
    let mut left = options.max_bytes;
    let mut cache = HashMap::<PublicOpening, (Vec<u8>, Vec<u8>)>::new();
    let reader = ml_dsa_87::generate_key_pair(randomness()?);
    let sign = |bytes: &[u8], domain: &[u8]| {
        ml_dsa_87::sign(&reader.signing_key, bytes, domain, randomness()?)
            .map(|s| s.as_slice().to_vec())
            .map_err(|_| invalid("Court reader signature failed"))
    };
    for (i, endpoint) in options.providers.iter().enumerate() {
        let missing = all.iter().copied().filter(|q| !cache.contains_key(q)).collect::<Vec<_>>();
        if missing.is_empty() || left == 0 || Instant::now() >= end {
            break;
        }
        let provider = match endpoint {
            Endpoint::Panel(_) => provider,
            Endpoint::Miner { .. } => miner.ok_or_else(|| invalid("missing original Miner authority"))?,
        };
        let route = Scope { provider: Scope::provider_id(provider), ..scope.clone() };
        let now = Instant::now();
        let until = now + end.saturating_duration_since(now) / (options.providers.len() - i) as u32;
        for (batch_index, part) in missing.chunks(MAX).enumerate() {
            if left == 0 {
                break;
            }
            let Ok(wait) = timeout(until) else {
                traffic.timeouts += 1;
                break;
            };
            traffic.attempts += 1;
            if batch_index == 0 {
                traffic.contacted_routes += 1;
            }
            let stream = match TcpStream::connect_timeout(&endpoint.address(), wait) {
                Ok(stream) => stream,
                Err(e) => {
                    traffic.failed(e.kind(), false);
                    break;
                }
            };
            let mut meter = Meter { stream, until: until.min(end), left: &mut left, sent: 0, received: 0 };
            let (batch, request) = Batch::request(&route, part, randomness()?, reader.verification_key.as_slice(), &sign)?;
            let result = (|| {
                meter.write_all(TAG)?;
                request.write_frame(&mut meter)?;
                SignedArchiveMessage::read_frame(&mut meter)
            })();
            traffic.received_bytes += meter.received;
            traffic.sent_bytes += meter.sent;
            let reply = match result {
                Ok(reply) => reply,
                Err(e) => {
                    traffic.failed(e.kind(), left == 0);
                    break;
                }
            };
            let items = match batch.verify(&reply, provider) {
                Ok(items) => items,
                Err(e) => {
                    if e.kind() == io::ErrorKind::PermissionDenied {
                        traffic.bad_signatures += 1;
                    } else {
                        traffic.malformed_replies += 1;
                    }
                    break;
                }
            };
            for (&q, item) in part.iter().zip(items) {
                let Some(raw) = item else {
                    traffic.missing_items += 1;
                    continue;
                };
                let key = PublicOpening { tile: None, ..q };
                let parent =
                    cache.get(&key).map(|p| p.0.as_slice()).or_else(|| parent_record.filter(|(p, _)| *p == key).map(|(_, data)| data));
                if q.tile.is_some() && parent.is_none() {
                    // The missing parent might still arrive on the next route.
                    // Do not label this tile a false opening.
                    continue;
                }
                if let Some(record) = authenticate(q, parent, &raw) {
                    cache.insert(q, (record, raw));
                } else {
                    traffic.bad_openings += 1;
                }
            }
        }
    }
    traffic.verified_items = cache.len() as u64;
    traffic.byte_limit |= left == 0 && cache.len() < all.len();
    Ok(Readings { cache, traffic })
}

pub fn fetch(
    src: Source,
    options: Options,
    positions: Vec<PublicOpening>,
    isolated: bool,
) -> io::Result<(Vec<PublicOpening>, serde_json::Value)> {
    let all = wanted(&positions);
    let Readings { cache, traffic } = read_ranges(src, &options, &positions, isolated, None)?;
    let unresolved = positions.iter().copied().filter(|q| !cache.contains_key(q)).collect();
    let local: Vec<_> = all
        .iter()
        .filter_map(|q| {
            cache.get(q).map(|(_, raw)| {
                serde_json::json!({
                    "tree":q.tree,"index":q.index,"tile":q.tile,"openingHex":faster_hex::hex_string(raw)
                })
            })
        })
        .collect();
    let mut result = serde_json::to_value(traffic)?;
    result["verified"] = serde_json::Value::Array(local);
    Ok((unresolved, result))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_qf1::TreeKind;
    fn query(i: u64, t: Option<u32>) -> PublicOpening {
        PublicOpening { tree: TreeKind::Trace, index: i, tile: t }
    }
    #[test]
    fn adjacent_tiles_request_one_parent_and_only_canonical_ranges() {
        let h = Hash64::from_u64_word;
        let q = query(4, None);
        let a = query(4, Some(7));
        let b = query(4, Some(8));
        let c = query(5, Some(1));
        assert_eq!(wanted(&[q, a, b, c]), [q, query(5, None), a, b, c]);
        assert!(PublicOpening::retained_batch(h(1), &[a, a]).is_none());
        assert!(PublicOpening::retained_batch(h(1), &[b, a]).is_none());
    }

    #[test]
    fn signed_direct_ranges_bind_authorities_window_and_explicit_missing_status() {
        let h = Hash64::from_u64_word;
        let reader = ml_dsa_87::generate_key_pair([1; 32]);
        let provider = ml_dsa_87::generate_key_pair([2; 32]);
        let pk = provider.verification_key.as_slice();
        let rk = reader.verification_key.as_slice();
        let ask = |d: &[u8], c: &[u8]| Ok(ml_dsa_87::sign(&reader.signing_key, d, c, [3; 32]).unwrap().as_slice().to_vec());
        let answer = |d: &[u8], c: &[u8]| Ok(ml_dsa_87::sign(&provider.signing_key, d, c, [4; 32]).unwrap().as_slice().to_vec());
        let scope = Scope {
            chain: h(1),
            claim: h(2),
            original: h(3),
            roots: [h(4), h(5), h(6), h(7)],
            profile: h(8),
            window: h(9),
            deadline_ms: 21_600_000,
            provider: Scope::provider_id(pk),
        };
        let positions = [query(1, None), query(2, None)];
        let (batch, msg) = Batch::request(&scope, &positions, [5; 32], rk, &ask).unwrap();
        assert!(Batch::request(&scope, &positions, [5; 32], pk, &answer).is_err());
        assert!(Batch::request(&scope, &positions, [0; 32], rk, &ask).is_err());
        let mut encoded = vec![];
        msg.write_frame(&mut encoded).unwrap();
        let read = SignedArchiveMessage::read_frame(&mut encoded.as_slice()).unwrap();
        for changed in [
            Scope { deadline_ms: scope.deadline_ms + 1, ..scope.clone() },
            Scope { window: h(10), ..scope.clone() },
            Scope { roots: [h(4); 4], ..scope.clone() },
            Scope { original: h(12), ..scope.clone() },
        ] {
            assert!(Batch::accept(&changed, &read).is_err());
        }
        let accepted = Batch::accept(&scope, &read).unwrap();
        assert_eq!(accepted.positions(), positions);
        let items = vec![Some(vec![1, 2, 3]), None];
        assert!(accepted.answer(vec![None], &answer).is_err());
        assert!(accepted.answer(vec![Some(vec![]), None], &answer).is_err());
        let reply = accepted.answer(items.clone(), &answer).unwrap();
        assert_eq!(batch.verify(&reply, pk).unwrap(), items);
        assert!(batch.verify(&reply, rk).is_err());
        assert_eq!(batch.verify(&accepted.answer(items, &ask).unwrap(), pk).unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert!(Batch::request(&scope, &positions, [8; 32], rk, &ask).unwrap().0.verify(&reply, pk).is_err());
        assert!(batch.verify(&msg, pk).is_err());
        *encoded.last_mut().unwrap() ^= 1;
        let corrupted = SignedArchiveMessage::read_frame(&mut encoded.as_slice()).unwrap();
        assert!(Batch::accept(&scope, &corrupted).is_err());
    }

    #[test]
    fn signed_loopback_retries_only_the_unresolved_item_and_respects_deadline() {
        use std::net::TcpListener;
        let key = ml_dsa_87::generate_key_pair([19; 32]);
        let pk = key.verification_key.as_slice();
        let h = Hash64::from_u64_word;
        let scope = Scope {
            chain: h(1),
            claim: h(2),
            original: h(3),
            roots: [h(4), h(5), h(6), h(7)],
            profile: h(8),
            window: h(9),
            deadline_ms: 21_600_000,
            provider: Scope::provider_id(pk),
        };
        let first = query(7, None);
        let second = query(8, None);
        let listeners = [TcpListener::bind("127.0.0.1:0").unwrap(), TcpListener::bind("127.0.0.1:0").unwrap()];
        let options = Options {
            providers: listeners.iter().map(|l| Endpoint::Panel(l.local_addr().unwrap())).collect(),
            max_bytes: 1 << 20,
            timeout_ms: 10000,
            public_reserve_ms: 30000,
        };
        let expired = exchange(&scope, pk, None, &options, vec![first], 30000, 0, None, |_, _, _| panic!()).unwrap();
        assert_eq!((expired.traffic.attempts, expired.traffic.sent_bytes, expired.traffic.received_bytes), (0, 0, 0));
        let replies = std::thread::scope(|threads| {
            let sign = |d: &[u8], c: &[u8]| Ok(ml_dsa_87::sign(&key.signing_key, d, c, [28; 32]).unwrap().as_slice().to_vec());
            let server_scope = scope.clone();
            let server = threads.spawn(move || {
                for (index, listener) in listeners.into_iter().enumerate() {
                    listener.set_nonblocking(true).unwrap();
                    let until = Instant::now() + Duration::from_secs(12);
                    let mut stream = loop {
                        match listener.accept() {
                            Ok((stream, _)) => break stream,
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < until => {
                                std::thread::sleep(Duration::from_millis(5))
                            }
                            Err(e) => panic!("missing private reader: {e}"),
                        }
                    };
                    stream.set_nonblocking(false).unwrap();
                    stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                    let mut tag = [0; 8];
                    stream.read_exact(&mut tag).unwrap();
                    assert_eq!(&tag, TAG);
                    let request = SignedArchiveMessage::read_frame(&mut stream).unwrap();
                    let batch = Batch::accept(&server_scope, &request).unwrap();
                    let items = if index == 0 {
                        assert_eq!(batch.positions(), [first, second]);
                        vec![Some(vec![7]), None]
                    } else {
                        assert_eq!(batch.positions(), [second]);
                        vec![Some(vec![8])]
                    };
                    batch.answer(items, &sign).unwrap().write_frame(&mut stream).unwrap();
                }
            });
            let result = exchange(&scope, pk, None, &options, vec![first, second], 30000, 10000, None, |q, _, bytes| {
                (bytes == [q.index as u8]).then(|| bytes.to_vec())
            })
            .unwrap();
            server.join().unwrap();
            result
        });
        assert_eq!((replies.traffic.attempts, replies.cache.len()), (2, 2));
        assert_eq!(replies.traffic.contacted_routes, 2);
        assert_eq!((replies.traffic.missing_items, replies.traffic.verified_items), (1, 2));
        assert_eq!((replies.traffic.bad_signatures, replies.traffic.bad_openings), (0, 0));
        let local = serde_json::to_value(&replies.traffic).unwrap();
        assert_eq!(local["window"], serde_json::json!(scope.window));
        assert_eq!(local["sentBytes"], replies.traffic.sent_bytes);
        assert!(local.get("providers").is_none() && local.get("openingHex").is_none());
        assert!(
            replies.traffic.sent_bytes > 0
                && replies.traffic.received_bytes > 0
                && replies.traffic.sent_bytes + replies.traffic.received_bytes < options.max_bytes
        );
        println!("synthetic direct frames sent={} received={}", replies.traffic.sent_bytes, replies.traffic.received_bytes);
    }

    #[test]
    fn provider_configuration_cannot_replace_a_selected_key_or_repeat_an_endpoint() {
        let parse = |providers: serde_json::Value| {
            let options = serde_json::from_value::<Options>(serde_json::json!({
                "providers": providers, "timeout_ms": 3000, "max_bytes": 65536, "public_reserve_ms": 30000
            }))
            .ok()?;
            options.validate(true).ok()?;
            Some(options.needs_miner())
        };
        use serde_json::json;
        let local = "127.0.0.1:8110";
        assert_eq!(parse(json!([local])), Some(false));
        assert_eq!(parse(json!([local, {"miner":"[::1]:8111"}])), Some(true));
        for bad in [
            json!([local, {"miner":local}]),
            json!([{"miner":"192.0.2.1:8111"}]),
            json!([{"miner":local,"key":"x"}]),
            json!([{"owner":local}]),
            json!([{"miner":"[::1]:0"}]),
            json!([{"miner":[local]}]),
        ] {
            assert_eq!(parse(bad), None);
        }
    }

    #[test]
    fn selected_miner_retries_only_unverified_ranges_across_interrupted_and_wrong_signer_routes() {
        use std::net::TcpListener;
        let panel = ml_dsa_87::generate_key_pair([20; 32]);
        let miner = ml_dsa_87::generate_key_pair([21; 32]);
        let pk: &[u8] = panel.verification_key.as_slice();
        let mk: &[u8] = miner.verification_key.as_slice();
        let h = Hash64::from_u64_word;
        let scope = Scope {
            chain: h(1),
            claim: h(2),
            original: h(3),
            roots: [h(4), h(5), h(6), h(7)],
            profile: h(8),
            window: h(9),
            deadline_ms: 21_600_000,
            provider: Scope::provider_id(pk),
        };
        let parent = query(7, None);
        let tile = query(7, Some(9));
        let listeners = std::array::from_fn::<_, 4, _>(|_| TcpListener::bind("127.0.0.1:0").unwrap());
        let options = Options {
            providers: listeners
                .iter()
                .enumerate()
                .map(|(i, l)| {
                    let addr = l.local_addr().unwrap();
                    if i < 2 { Endpoint::Panel(addr) } else { Endpoint::Miner { miner: addr } }
                })
                .collect(),
            timeout_ms: 12000,
            max_bytes: 65536,
            public_reserve_ms: 30000,
        };
        options.validate(true).unwrap();
        // No connection before both roles have been resolved on the same selection.
        for (wrong_panel, absent_miner) in [(mk, Some(mk)), (pk, None)] {
            assert!(
                exchange(&scope, wrong_panel, absent_miner, &options, wanted(&[tile]), 30000, 12000, None, |_, _, _| panic!())
                    .is_err()
            );
        }
        let replies = std::thread::scope(|threads| {
            let server = threads.spawn(|| {
                let mut served = 0;
                let until = Instant::now() + Duration::from_secs(14);
                for (i, listener) in listeners.iter().enumerate() {
                    listener.set_nonblocking(true).unwrap();
                    let mut stream = loop {
                        match listener.accept() {
                            Ok((stream, _)) => break stream,
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < until => {
                                std::thread::sleep(Duration::from_millis(5))
                            }
                            Err(e) => panic!("expected route {i}: {e}"),
                        }
                    };
                    stream.set_nonblocking(false).unwrap();
                    stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                    let mut tag = [0; 8];
                    stream.read_exact(&mut tag).unwrap();
                    assert_eq!(&tag, TAG);
                    let msg = SignedArchiveMessage::read_frame(&mut stream).unwrap();
                    let route = Scope { provider: Scope::provider_id(if i < 2 { pk } else { mk }), ..scope.clone() };
                    let batch = Batch::accept(&route, &msg).unwrap();
                    let items = if i == 0 {
                        assert_eq!(batch.positions(), [parent, tile]);
                        vec![Some(vec![7]), None]
                    } else {
                        assert_eq!(batch.positions(), [tile]);
                        if i == 1 {
                            continue;
                        }
                        assert!(Batch::accept(&scope, &msg).is_err());
                        vec![Some(vec![9])]
                    };
                    // Route 2 returns valid content signed by the wrong party.
                    let key = if i == 3 { &miner.signing_key } else { &panel.signing_key };
                    let sign = |d: &[u8], c: &[u8]| Ok(ml_dsa_87::sign(key, d, c, [29; 32]).unwrap().as_slice().to_vec());
                    batch.answer(items, &sign).unwrap().write_frame(&mut stream).unwrap();
                    served += 1;
                }
                served
            });
            let read = exchange(&scope, pk, Some(mk), &options, wanted(&[tile]), 30000, 12000, None, |q, record, raw| {
                if q == parent && raw == [7] || q == tile && record == Some([7].as_slice()) && raw == [9] {
                    Some(raw.to_vec())
                } else {
                    None
                }
            })
            .unwrap();
            assert_eq!(server.join().unwrap(), 3);
            read
        });
        let t = replies.traffic;
        assert_eq!((t.attempts, t.contacted_routes, t.verified_items, t.missing_items), (4, 4, 2, 1));
        assert_eq!((t.bad_signatures, t.bad_openings, t.transport_errors, t.timeouts), (1, 0, 1, 0));
        assert_eq!(replies.cache[&tile].0, [9]);
        assert!(t.sent_bytes + t.received_bytes <= options.max_bytes && !t.byte_limit);
        println!("mixed direct routes sent={} received={} attempts={}", t.sent_bytes, t.received_bytes, t.attempts);
    }

    #[test]
    fn direct_budget_protects_split_response_deadlines_and_elapsed_review() {
        let options = Options {
            providers: vec![Endpoint::Panel("127.0.0.1:10001".parse().unwrap())],
            timeout_ms: 5000,
            max_bytes: 65536,
            public_reserve_ms: 300,
        };
        options.validate(true).unwrap();
        assert_eq!(budget(&options, 500, Duration::ZERO, 100, 2), (402, 98));
        assert_eq!(budget(&options, 500, Duration::from_micros(97_001), 100, 2), (402, 0));
        assert_eq!(budget(&options, 300, Duration::ZERO, 1, 1), (300, 0));
        assert_eq!(budget(&options, u64::MAX, Duration::ZERO, u64::MAX, 1), (u64::MAX, 0));
        assert_eq!(budget(&options, 10000, Duration::ZERO, 1, 1), (300, 5000));
    }

    #[test]
    fn private_failures_are_local_and_distinct() {
        let mut counts = Traffic::default();
        counts.failed(io::ErrorKind::ConnectionRefused, false);
        counts.failed(io::ErrorKind::WouldBlock, false);
        counts.failed(io::ErrorKind::InvalidData, false);
        counts.failed(io::ErrorKind::Other, true);
        assert_eq!((counts.transport_errors, counts.timeouts, counts.malformed_replies), (1, 1, 1));
        assert!(counts.byte_limit);
        assert_eq!((counts.bad_signatures, counts.bad_openings, counts.verified_items), (0, 0, 0));
    }

    #[test]
    fn private_transfer_meter_does_not_refill_on_reconnect() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut left = 7;
        for i in [4u64, 3] {
            let stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            let (mut peer, _) = listener.accept().unwrap();
            let mut meter = Meter { stream, left: &mut left, until: Instant::now() + Duration::from_secs(2), sent: 0, received: 0 };
            peer.write_all(b"abc").unwrap();
            meter.write_all(b"!").unwrap();
            let mut bytes = [0; 3];
            assert_eq!(meter.read_exact(&mut bytes).is_ok(), i == 4);
            assert_eq!(meter.sent + meter.received, i);
        }
        assert_eq!(left, 0);
        assert!(timeout(Instant::now()).is_err());
    }
}
