//! Bootstrap has a single journal owner. A slow peer can retain one
//! conversation, never the thread or a borrow of either release journal.
use super::*;
use kaspa_consensus_core::Hash64;

const MAX_HEADERS: usize = 12;
const TIMEOUT: Duration = Duration::from_secs(2);

struct HeaderRead {
    stream: TimedStream,
    bytes: [u8; 5],
    filled: usize,
}

impl HeaderRead {
    fn ready(&mut self) -> io::Result<bool> {
        while self.filled < self.bytes.len() {
            match self.stream.read(&mut self.bytes[self.filled..]) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => self.filled += n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    // The framing thread has no local history work. All
                    // time between its read attempts is peer wait time.
                    self.stream.idle_since = None;
                    return Ok(false);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(true)
    }
}

#[derive(Default)]
struct Queue {
    ready: Vec<HeaderRead>,
    generation: u64,
    enabled: bool,
    closed: bool,
    error: Option<io::Error>,
}

// Only framing crosses the thread boundary. There is no key, branch
// reader, release journal, authenticated state or response writer here.
pub(super) struct Ingress {
    queue: Arc<Mutex<Queue>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Ingress {
    pub(super) fn start(listener: TcpListener, wake: Wake) -> io::Result<Self> {
        let queue = Arc::new(Mutex::new(Queue::default()));
        let shared = queue.clone();
        let thread = std::thread::Builder::new().name("tb1-bootstrap-rx".into()).spawn(move || {
            let mut pending = Vec::<HeaderRead>::with_capacity(MAX_HEADERS);
            let mut generation = 0;
            loop {
                let (enabled, capacity) = {
                    let Ok(mut state) = shared.lock() else { return };
                    if state.closed {
                        return;
                    }
                    if generation != state.generation {
                        pending.clear();
                        generation = state.generation;
                    }
                    state.ready.retain(|h| Instant::now() < h.stream.deadline);
                    (state.enabled, MAX_HEADERS - state.ready.len())
                };
                if !enabled {
                    std::thread::park();
                    continue;
                }
                let mut error = None;
                for _ in pending.len()..capacity {
                    match listener.accept().and_then(|(socket, _)| TimedStream::new(socket, TIMEOUT)) {
                        Ok(stream) => pending.push(HeaderRead { stream: stream.cooperative(), bytes: [0; 5], filled: 0 }),
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                        Err(e) => {
                            error = Some(e);
                            break;
                        }
                    }
                }
                for i in (0..pending.len()).rev() {
                    match pending[i].ready() {
                        Ok(false) => continue,
                        Err(_) => {
                            pending.swap_remove(i);
                        }
                        Ok(true) => {
                            let h = pending.swap_remove(i);
                            let Ok(mut state) = shared.lock() else { return };
                            if state.enabled && state.generation == generation && state.ready.len() < MAX_HEADERS {
                                state.ready.push(h);
                                wake.notify_one();
                            }
                        }
                    }
                }
                if let Some(e) = error {
                    let Ok(mut state) = shared.lock() else { return };
                    if state.generation == generation {
                        state.error = Some(e);
                    }
                }
                std::thread::park_timeout(Duration::from_millis(10));
            }
        })?;
        Ok(Self { queue, thread: Some(thread) })
    }

    fn drain(&self) -> (Vec<HeaderRead>, Option<io::Error>) {
        let mut state = self.queue.lock().unwrap();
        if !state.enabled {
            state.enabled = true;
            if let Some(task) = &self.thread {
                task.thread().unpark();
            }
        }
        (std::mem::take(&mut state.ready), state.error.take())
    }

    fn cancel(&self) {
        let mut state = self.queue.lock().unwrap();
        if !state.enabled {
            return;
        }
        state.generation = state.generation.wrapping_add(1);
        state.enabled = false;
        state.ready.clear();
        state.error = None;
        if let Some(task) = &self.thread {
            task.thread().unpark();
        }
    }
}

impl Drop for Ingress {
    fn drop(&mut self) {
        self.queue.lock().unwrap_or_else(|e| e.into_inner()).closed = true;
        if let Some(task) = self.thread.take() {
            task.thread().unpark();
            let _ = task.join();
        }
    }
}

pub(super) struct Transfer {
    route: usize,
    stream: TimedStream,
    written: usize,
    progress: Option<BootstrapProgress>,
}

impl Transfer {
    fn send_header(&mut self, header: &[u8; 5], current: &impl Fn() -> io::Result<()>) -> io::Result<bool> {
        if self.written > header.len() {
            return Err(invalid("invalid bootstrap VSS header offset"));
        }
        // Incoming headers and already-open dialogues have no pending write.
        if self.written == header.len() {
            return Ok(true);
        }
        let mut stream = Guarded { stream: &mut self.stream, current };
        while self.written < header.len() {
            match stream.write(&header[self.written..]) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => self.written += n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        self.stream.request_sent();
        Ok(true)
    }

    fn advance(
        &mut self,
        route: &Route,
        plan: &Tb1BootstrapPlan,
        params: &Params,
        duty: &mut BootstrapReleaseDuty,
        key: &MLDSA87KeyPair,
        storage: &[u8; 32],
        current: &impl Fn() -> io::Result<()>,
    ) -> io::Result<bool> {
        if !self.send_header(&route.header, current)? {
            return Ok(false);
        }
        let mut stream = Guarded { stream: &mut self.stream, current };
        current()?;
        self.progress = duty.advance_vss(&route.link, self.progress.take(), &mut stream, plan, params, key, storage)?;
        current()?;
        Ok(self.progress.is_none())
    }
}

impl VssExchange {
    fn incoming(&mut self) -> io::Result<()> {
        let (headers, mut error) = self.ingress.drain();
        for h in headers {
            if Instant::now() >= h.stream.deadline {
                continue;
            }
            let Some(route) = self.routes.iter().position(|r| r.peer < self.slot && r.header == h.bytes) else {
                error.get_or_insert_with(|| invalid("unknown bootstrap VSS route"));
                continue;
            };
            // Also accept a duplicate if the last receipt was lost.
            let lane = &mut self.active[self.routes[route].peer];
            if lane.is_none() {
                *lane = Some(Transfer { route, stream: h.stream, written: h.filled, progress: None });
            }
        }
        error.map_or(Ok(()), Err)
    }

    fn connect_next(&mut self) -> io::Result<()> {
        for _ in 0..self.routes.len() {
            let i = self.cursor;
            self.cursor = (i + 1) % self.routes.len();
            let Route { peer, sent, .. } = &self.routes[i];
            if *peer > self.slot && !*sent && self.active[*peer].is_none() && !self.dials.busy(*peer) {
                return self.dials.start(i, *peer, self.peers[*peer], TIMEOUT, self.wake.clone());
            }
        }
        Ok(())
    }

    pub(super) fn tick(
        &mut self,
        plan: &Tb1BootstrapPlan,
        duties: &mut [BootstrapReleaseDuty; 2],
        key: &MLDSA87KeyPair,
        storage: &[u8; 32],
        current: impl Fn() -> io::Result<()>,
    ) -> io::Result<()> {
        let result = self.drive_turn(plan, duties, key, storage, current);
        for lane in &mut self.active {
            if let Some(item) = lane
                && !item.stream.resume_after_history()
            {
                *lane = None;
            }
        }
        result
    }

    fn drive_turn(
        &mut self,
        plan: &Tb1BootstrapPlan,
        duties: &mut [BootstrapReleaseDuty; 2],
        key: &MLDSA87KeyPair,
        storage: &[u8; 32],
        current: impl Fn() -> io::Result<()>,
    ) -> io::Result<()> {
        current()?;
        let mut error = self.incoming().err();
        for _ in 0..self.peers.len() {
            let Some(dial) = self.dials.take(|_| true) else { break };
            let (peer, route) = (dial.peer, dial.key);
            if peer <= self.slot
                || self.peers.get(peer) != Some(&dial.address)
                || !self.routes.get(route).is_some_and(|r| r.peer == peer && !r.sent)
                || self.active[peer].is_some()
            {
                continue;
            }
            match dial.stream(TIMEOUT) {
                Ok(stream) => self.active[peer] = Some(Transfer { route, stream: stream.cooperative(), written: 0, progress: None }),
                Err(e) => {
                    error.get_or_insert(e);
                }
            }
        }

        let first = self.turn;
        self.turn = (first + 1) % self.peers.len();
        for offset in 0..self.peers.len() {
            let peer = (first + offset) % self.peers.len();
            current()?;
            let Some(mut transfer) = self.active[peer].take() else { continue };
            let route = &mut self.routes[transfer.route];
            let duty = &mut duties[route.header[0] as usize];
            match transfer.advance(route, plan, &self.params, duty, key, storage, &current) {
                Ok(false) => self.active[peer] = Some(transfer),
                Ok(true) if !route.sent => {
                    route.sent = true;
                    if self.complete() {
                        kaspa_core::info!(
                            "[palw-tb1-holder] slot {} completed {} authenticated VSS transfers",
                            self.slot,
                            self.routes.len()
                        );
                    }
                }
                Ok(true) => {}
                Err(e) => {
                    error.get_or_insert(e);
                }
            }
        }
        current()?;
        self.connect_next()?;
        error.map_or(Ok(()), Err)
    }

    pub(in crate::palw_tb1_holder) fn cancel(&mut self) {
        self.ingress.cancel();
        self.active = Default::default();
        self.dials = Default::default();
        self.selection = None;
        for route in &mut self.routes {
            route.sent = false;
        }
    }

    pub(in crate::palw_tb1_holder) fn poll_selected(
        &mut self,
        api: &dyn ConsensusApi,
        tip: Hash64,
        plan: &Tb1BootstrapPlan,
        duties: &mut [BootstrapReleaseDuty; 2],
        key: &MLDSA87KeyPair,
        storage: &[u8; 32],
        history: Instant,
    ) -> io::Result<()> {
        // A new block during journal observation is routine. A replacement
        // branch must first be observed by the journal owner on its own poll.
        let observed = tip;
        let tip = api.get_sink();
        let view = || -> io::Result<u64> {
            if observed != tip && !api.is_chain_ancestor_of(observed, tip).map_err(io::Error::other)? {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            let head = api.get_header(tip).map_err(io::Error::other)?;
            if head.hash != tip
                || head.blue_score >= plan.exchange_blue
                || holder_plan_at(&self.params, head.daa_score) != Some(plan.id())
            {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            let (status, stable) = api.pruning_import_status().map_err(io::Error::other)?;
            if !stable
                || status.active.is_some()
                || status.utxos_started
                || status.utxos_imported
                || api.is_consensus_in_transitional_ibd_state()
            {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            Ok(status.epoch)
        };
        let epoch = match view() {
            Ok(epoch) => epoch,
            Err(e) => {
                self.cancel();
                return Err(e);
            }
        };
        if let Some((previous, import)) = self.selection {
            if import != epoch || (previous != tip && !matches!(api.is_chain_ancestor_of(previous, tip), Ok(true))) {
                self.cancel();
            }
        }
        // Between polls a stalled socket spends budget. Exclude only
        // this measured local branch/journal inspection, never time before
        // it began. The remote first-write cut and Blue cut do not move.
        for lane in &mut self.active {
            if let Some(item) = lane
                && !item.stream.pause_for_history(history)
            {
                *lane = None;
            }
        }
        self.selection = Some((tip, epoch));
        self.tick(plan, duties, key, storage, || selected(api, tip, epoch))
    }
}

fn selected(api: &dyn ConsensusApi, tip: Hash64, epoch: u64) -> io::Result<()> {
    if api.is_consensus_in_transitional_ibd_state() {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    super::super::successor_exchange::current_view(api, tip, epoch)
}

#[test]
fn bootstrap_header_only_releases_the_dispatch_cut_on_the_last_guarded_write() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let socket = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (mut receiver, _) = listener.accept().unwrap();
    receiver.set_read_timeout(Some(TIMEOUT)).unwrap();
    let cut = Instant::now() + Duration::from_secs(30);
    let mut stream = TimedStream::new(socket, Duration::from_secs(60)).unwrap().first_write_by(cut);
    let header = [0, 1, 0, 0, 1];
    stream.write_all(&header[..1]).unwrap();
    let mut transfer = Transfer { route: 0, stream, written: 1, progress: None };
    assert!(transfer.send_header(&header, &|| Err(io::ErrorKind::WouldBlock.into())).is_err());
    assert_eq!(transfer.written, 1);
    assert!(transfer.stream.request_expired(cut));

    assert!(transfer.send_header(&header, &|| Ok(())).unwrap());
    assert_eq!(transfer.written, header.len());
    assert!(transfer.send_header(&header, &|| panic!("already consumed header")).unwrap());
    assert!(!transfer.stream.request_expired(cut));
    drop(transfer);
    let mut received = Vec::new();
    receiver.read_to_end(&mut received).unwrap();
    assert_eq!(received, header);
}
