//! Direct reads are local to the paid client. Only the missing coordinates
//! can enter the ordinary paid request builder. No implicit transfer of funds.
use super::{Hash64, PalwChainStateV2, Params, ml_dsa_87, randomness};
use kaspa_consensus_core::{
    block::Block,
    palw_tb1::{
        panel_material::{PublicOpening, authenticate_direct_opening},
        panel_policy::{panel_policy_for_accepted_exec, public_panel_policy_by_id},
        qf1_terminal_carrier::HistoryWork,
    },
};
use misaka_palw_remote::tb1_exposure::exec_input::opening_journal::{
    self,
    provider_archive::transport::{
        SignedArchiveMessage, Signer,
        ranges::{Batch, Scope, TAG},
    },
};
use std::{
    collections::HashMap,
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    path::Path,
    time::{Duration, Instant},
};

fn invalid(s: impl ToString) -> io::Error {
    io::Error::other(s.to_string())
}

#[derive(Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Options {
    providers: Vec<SocketAddr>,
    timeout_ms: u64,
    max_bytes: u64,
    public_reserve_ms: u64,
}

pub struct Source {
    pub scope: Scope,
    pub provider: Vec<u8>,
    work: HistoryWork,
    remaining: u64,
    interval: u64,
}

impl Source {
    pub fn selected(params: &Params, state: &PalwChainStateV2, claim: Hash64, original: &Block, close: &Block) -> io::Result<Self> {
        let receipt = state.fast_public_window(claim)?.ok_or_else(|| invalid("no authenticated paid supply"))?;
        let clock = state.fast_court_window(claim)?.ok_or_else(|| invalid("no selected Court clock"))?;
        if !clock.public_open()
            || !receipt.contains(clock.selected_ms)
            || receipt.original_block != original.hash()
            || receipt.claim != claim
            || clock.profile != receipt.profile
            || clock.opened_ms != Some(receipt.opened_ms)
            || state.tb1_exec_close_receipt(close.hash()).and_then(|r| r.preparation_for(close.hash())).is_none()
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
            close.hash(),
            params.palw_tb1_panel_policy_at(daa).ok_or_else(|| invalid("inactive PANEL"))?,
        );
        let provider = public_panel_policy_by_id(params, policy).map_err(invalid)?.material_provider.to_vec();
        let work = HistoryWork::from_original_native_v1(chain.as_bytes(), state, claim, original, close)
            .map_err(|e| invalid(format!("Court Original: {e:?}")))?
            .ok_or_else(|| invalid("expired Original"))?;
        let scope = Scope {
            chain,
            claim,
            original: work.original_block,
            roots: work.roots,
            profile: receipt.profile,
            window: receipt.id()?,
            deadline_ms: receipt.closed_ms,
            provider: Scope::provider_id(&provider),
        };
        let remaining = clock.data_end_ms.unwrap_or(receipt.closed_ms).min(receipt.closed_ms).saturating_sub(clock.selected_ms);
        Ok(Self { scope, provider, work, remaining, interval: clock.service_interval_ms })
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

pub(super) fn fetch(
    src: Source,
    options: Options,
    positions: Vec<PublicOpening>,
    isolated: bool,
) -> io::Result<(Vec<PublicOpening>, serde_json::Value)> {
    use kaspa_consensus_core::palw_carriage::PALW_CARRIAGE_MAX_OPENINGS_PER_CALL as MAX;
    if !(1..=8).contains(&options.providers.len())
        || options
            .providers
            .iter()
            .enumerate()
            .any(|(i, p)| p.port() == 0 || (isolated && !p.ip().is_loopback()) || options.providers[..i].contains(p))
        || PublicOpening::retained_batch(src.scope.claim, &positions).is_none()
        || options.public_reserve_ms == 0
        || options.timeout_ms == 0
        || options.max_bytes == 0
    {
        return Err(invalid("invalid direct Court coordinates, providers or budget"));
    }
    let all = wanted(&positions);
    let reserve = options.public_reserve_ms.max(src.interval.saturating_mul(all.len() as u64 + 2));
    let allowance = options.timeout_ms.min(src.remaining.saturating_sub(reserve));
    let end = Instant::now().checked_add(Duration::from_millis(allowance)).ok_or_else(|| invalid("Court time overflow"))?;
    let mut left = options.max_bytes;
    let mut received = 0;
    let mut sent = 0;
    let mut attempts = 0;
    let mut cache = HashMap::<PublicOpening, (Vec<u8>, Vec<u8>)>::new();
    let reader = ml_dsa_87::generate_key_pair(randomness()?);
    let sign = |bytes: &[u8], domain: &[u8]| {
        ml_dsa_87::sign(&reader.signing_key, bytes, domain, randomness()?)
            .map(|s| s.as_slice().to_vec())
            .map_err(|_| invalid("Court reader signature failed"))
    };
    for (i, addr) in options.providers.iter().enumerate() {
        let missing = all.iter().copied().filter(|q| !cache.contains_key(q)).collect::<Vec<_>>();
        if missing.is_empty() || left == 0 || Instant::now() >= end {
            break;
        }
        let now = Instant::now();
        let until = now + end.saturating_duration_since(now) / (options.providers.len() - i) as u32;
        for part in missing.chunks(MAX) {
            let Ok(wait) = timeout(until) else {
                break;
            };
            attempts += 1;
            let Ok(stream) = TcpStream::connect_timeout(addr, wait) else {
                break;
            };
            let mut meter = Meter { stream, until: until.min(end), left: &mut left, sent: 0, received: 0 };
            let (batch, request) = Batch::request(&src.scope, part, randomness()?, reader.verification_key.as_slice(), &sign)?;
            let result = (|| {
                meter.write_all(TAG)?;
                request.write_frame(&mut meter)?;
                batch.verify(&SignedArchiveMessage::read_frame(&mut meter)?, &src.provider)
            })();
            received += meter.received;
            sent += meter.sent;
            let Ok(items) = result else {
                break;
            };
            for (&q, item) in part.iter().zip(items) {
                let Some(raw) = item else {
                    continue;
                };
                let parent = cache.get(&PublicOpening { tile: None, ..q }).map(|p| p.0.as_slice());
                if let Some((record, _)) = authenticate_direct_opening(&src.work, q, parent, &raw) {
                    cache.insert(q, (record, raw));
                }
            }
        }
    }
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
    Ok((
        unresolved,
        serde_json::json!({"window":src.scope.window,"attempts":attempts,"sentBytes":sent,
        "receivedBytes":received,"reservedMs":reserve,"directBudgetMs":allowance,"verified":local}),
    ))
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
        assert!(batch.verify(&accepted.answer(items, &ask).unwrap(), pk).is_err());
        assert!(Batch::request(&scope, &positions, [8; 32], rk, &ask).unwrap().0.verify(&reply, pk).is_err());
        assert!(batch.verify(&msg, pk).is_err());
        *encoded.last_mut().unwrap() ^= 1;
        let corrupted = SignedArchiveMessage::read_frame(&mut encoded.as_slice()).unwrap();
        assert!(Batch::accept(&scope, &corrupted).is_err());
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
