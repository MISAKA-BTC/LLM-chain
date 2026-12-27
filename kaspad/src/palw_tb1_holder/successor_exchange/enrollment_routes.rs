//! Local, opt-in preflight for the first JOIN slot. A TCP accept is neither
//! an authenticated response nor a reservation from a future committee.
use super::{CommonPeers, Exchange, Hash64, Settings, dial, duty_keys};
use std::{
    collections::BTreeMap,
    io,
    net::SocketAddr,
    time::{Duration, Instant},
};
use tokio::{net::TcpStream, runtime::Handle, task::JoinSet};

const REQUIRED: usize = 3;
const LANES: usize = 4;
const FRESH: Duration = Duration::from_secs(30);
const CONNECT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq, Eq)]
struct Scope {
    mandate: Hash64,
    statement: Hash64,
    import: u64,
}

#[derive(Default)]
pub(super) struct Probe {
    scope: Option<Scope>,
    cursor: usize,
    retry: Option<Instant>,
    report: Option<Instant>,
    live: BTreeMap<SocketAddr, (SocketAddr, Instant)>,
    attempts: JoinSet<Option<(SocketAddr, Instant)>>,
}

fn canonical(addr: SocketAddr) -> SocketAddr {
    SocketAddr::new(addr.ip().to_canonical(), addr.port())
}

fn self_connection(listen: SocketAddr, source: SocketAddr, target: SocketAddr) -> bool {
    canonical(listen) == canonical(target)
        || (canonical(listen).ip().is_unspecified()
            && listen.port() == target.port()
            && canonical(source).ip() == canonical(target).ip())
}

impl Probe {
    fn collect(&mut self, scope: Scope, now: Instant) -> bool {
        if self.scope != Some(scope) {
            // Dropping the old JoinSet cancels its tasks and disconnects
            // even the already queued results from the new admission.
            *self = Self { scope: Some(scope), ..Self::default() };
        }
        while let Some(result) = self.attempts.try_join_next() {
            if let Ok(Some((addr, started))) = result {
                self.live.insert(canonical(addr), (addr, started));
            }
        }
        self.live.retain(|_, (_, started)| now.saturating_duration_since(*started) < FRESH);
        self.live.len() >= REQUIRED
    }

    fn batch(&mut self, peers: &CommonPeers, local: Hash64, now: Instant) -> Vec<SocketAddr> {
        if !self.attempts.is_empty() || self.retry.is_some_and(|at| now < at) {
            return Vec::new();
        }
        let mut batch = Vec::with_capacity(LANES);
        // Refresh at most two earlier contacts as we progress through a
        // long directory. The remaining lanes always advance the cursor.
        for &(addr, started) in self.live.values() {
            if now.saturating_duration_since(started) >= FRESH / 2 {
                batch.push(addr);
            }
        }
        for (&id, &addr) in peers.endpoints.iter().skip(self.cursor) {
            self.cursor += 1;
            let dest = canonical(addr);
            if id == local
                || dest == canonical(peers.listen)
                || dest.ip().is_unspecified()
                || dest.ip().is_multicast()
                || self.live.contains_key(&dest)
                || batch.iter().any(|&a| canonical(a) == dest)
            {
                continue;
            }
            batch.push(addr);
            if batch.len() == LANES {
                break;
            }
        }
        self.retry = Some(if self.cursor >= peers.endpoints.len() {
            self.cursor = 0;
            now + Duration::from_secs(10)
        } else {
            now + Duration::from_secs(1)
        });
        batch
    }

    fn poll(&mut self, scope: Scope, peers: &CommonPeers, local: Hash64, wake: &dial::Wake) -> io::Result<bool> {
        let now = Instant::now();
        if self.collect(scope, now) {
            return Ok(true);
        }
        let runtime = Handle::try_current().map_err(io::Error::other)?;
        for addr in self.batch(peers, local, now) {
            let signal = wake.clone();
            let listen = peers.listen;
            self.attempts.spawn_on(
                async move {
                    // Scheduling time counts. Never retain an open connection
                    // until the next consensus poll, or send any protocol bytes.
                    let until = now + CONNECT;
                    if Instant::now() >= until {
                        return None;
                    }
                    let socket = tokio::time::timeout_at(until.into(), TcpStream::connect(addr)).await.ok()?.ok()?;
                    if self_connection(listen, socket.local_addr().ok()?, addr) {
                        return None;
                    }
                    drop(socket);
                    if Instant::now() >= until {
                        return None;
                    }
                    signal.notify_one();
                    Some((addr, now))
                },
                &runtime,
            );
        }
        if self.report.is_none_or(|at| now >= at) {
            kaspa_core::info!("[palw-tb1-holder] new ROLE enrollment waiting for TCP routes ({}/{REQUIRED})", self.live.len());
            self.report = Some(now + FRESH);
        }
        Ok(false)
    }
}

impl Exchange {
    pub(super) fn check_first_enrollment(
        &mut self,
        worker: &duty_keys::Worker,
        mandate: Hash64,
        statement: Hash64,
        import: u64,
    ) -> io::Result<()> {
        let Settings::Follow(peers) = &self.settings else {
            return Err(io::Error::other("ROLE enrollment requires rotating peer routes"));
        };
        if peers.require_enrollment_tcp {
            let scope = Scope { mandate, statement, import };
            let probe = self.enrollment_routes.entry(worker.id()).or_default();
            if !probe.poll(scope, peers, worker.endpoint_id(), &self.dial_ready)? {
                return Err(io::ErrorKind::WouldBlock.into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, SocketAddrV6};

    fn id(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn addr(port: u16) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], port))
    }

    fn directory() -> CommonPeers {
        CommonPeers {
            listen: addr(9100),
            legacy_journal_slot: None,
            require_enrollment_tcp: true,
            recover_channel_openings: false,
            missing_channels: Default::default(),
            endpoints: (1..=9u16).map(|n| (id(n.into()), addr(9100 + n))).collect(),
        }
    }

    fn scope() -> Scope {
        Scope { mandate: id(12), statement: id(13), import: 14 }
    }

    #[test]
    fn old_directory_does_not_start_probes() {
        let peers: CommonPeers = serde_json::from_str(r#"{"listen":"127.0.0.1:9100","endpoints":{}}"#).unwrap();
        assert!(!peers.require_enrollment_tcp);
    }

    #[test]
    fn rotates_without_local_identity_or_repeated_polls() {
        let peers = directory();
        let mut probe = Probe::default();
        let now = Instant::now();
        let mut all = probe.batch(&peers, id(4), now);
        assert_eq!(all.len(), LANES);
        assert!(probe.batch(&peers, id(4), now).is_empty());
        all.extend(probe.batch(&peers, id(4), now + Duration::from_secs(1)));
        all.sort();
        assert_eq!(all, (9101..=9109).filter(|&n| n != 9104).map(addr).collect::<Vec<_>>());
        assert!(probe.batch(&peers, id(4), now + Duration::from_secs(2)).is_empty());
    }

    #[test]
    fn refresh_keeps_the_configured_ipv6_scope() {
        let now = Instant::now();
        let mut probe = Probe::default();
        let mut peers = directory();
        let scoped = SocketAddr::V6(SocketAddrV6::new("fe80::1".parse().unwrap(), 9101, 0, 17));
        peers.endpoints.insert(id(1), scoped);
        probe.live.insert(canonical(scoped), (scoped, now));
        let batch = probe.batch(&peers, id(4), now + FRESH / 2);
        assert_eq!(batch[0], scoped);
        assert_eq!(batch.len(), LANES);
    }

    #[test]
    fn wildcard_listener_does_not_count_its_own_port() {
        let listen = SocketAddr::from(([0, 0, 0, 0], 9100));
        assert!(self_connection(listen, addr(41000), addr(9100)));
        assert!(!self_connection(listen, addr(41000), addr(9101)));
        assert!(!self_connection(listen, addr(41000), SocketAddr::from(([192, 0, 2, 17], 9100))));
    }

    #[tokio::test]
    async fn loopback_connects_close_without_a_payload() {
        use tokio::{io::AsyncReadExt, net::TcpListener, time::timeout};
        let mut peers = directory();
        peers.endpoints.clear();
        let mut listeners = Vec::new();
        for n in 1..=3 {
            let listener = TcpListener::bind(addr(0)).await.unwrap();
            peers.endpoints.insert(id(n), listener.local_addr().unwrap());
            listeners.push(listener);
        }
        let wake = dial::Wake::default();
        let mut probe = Probe::default();
        assert!(!probe.poll(scope(), &peers, id(4), &wake).unwrap());
        timeout(Duration::from_secs(5), async {
            for l in listeners {
                let (mut stream, _) = l.accept().await.unwrap();
                assert_eq!(stream.read(&mut [0; 1]).await.unwrap(), 0);
            }
            while !probe.poll(scope(), &peers, id(4), &wake).unwrap() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn distinct_and_recent_in_the_same_admission_only() {
        let now = Instant::now();
        let mut probe = Probe::default();
        assert!(!probe.collect(scope(), now));
        let mapped = SocketAddr::new(Ipv4Addr::LOCALHOST.to_ipv6_mapped().into(), 9101);
        for a in [addr(9101), addr(9102), mapped] {
            probe.attempts.spawn(async move { Some((a, now)) });
        }
        while !probe.attempts.is_empty() {
            tokio::task::yield_now().await;
            assert!(!probe.collect(scope(), now));
        }
        assert_eq!(probe.live.len(), 2);
        probe.live.insert(addr(9103), (addr(9103), now));
        assert!(probe.collect(scope(), now));
        assert!(!probe.collect(scope(), now + FRESH));
        for changed in [Scope { import: 15, ..scope() }, Scope { mandate: id(20), ..scope() }, Scope { statement: id(21), ..scope() }]
        {
            probe.collect(scope(), now);
            for a in [addr(9101), addr(9102), addr(9103)] {
                probe.attempts.spawn(async move { Some((a, now)) });
            }
            tokio::task::yield_now().await;
            assert!(!probe.collect(changed, now));
            assert!(probe.live.is_empty() && probe.attempts.is_empty());
        }
    }
}
