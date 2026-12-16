use http_body_util::BodyExt;
use kaspa_core::memory_budget::{MemoryBudget, MemoryClass};
use kaspa_utils_tower::transport::{BudgetedProstCodec, Outbound, RetainedSize, convert_preallocated};
use prost::Message;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use tonic::codec::{Codec, EncodeBody};

#[derive(Clone, PartialEq, Message)]
struct Blob {
    #[prost(bytes = "vec", tag = "1")]
    value: Vec<u8>,
}
impl RetainedSize for Blob {
    fn retained_heap_bytes(&self) -> u64 {
        self.value.capacity() as u64
    }
}
struct Session(Arc<AtomicUsize>);
impl Drop for Session {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}
fn bank(bytes: u64) -> Arc<MemoryBudget> {
    MemoryBudget::new(bytes, [bytes; 4])
}

#[derive(Debug)]
struct DropCheckedMessage {
    blob: Blob,
    bank: Arc<MemoryBudget>,
    observed: Arc<AtomicUsize>,
}
impl Message for DropCheckedMessage {
    fn encode_raw(&self, dst: &mut impl prost::bytes::BufMut) {
        self.blob.encode_raw(dst);
    }
    fn merge_field(
        &mut self,
        tag: u32,
        wire: prost::encoding::WireType,
        src: &mut impl prost::bytes::Buf,
        ctx: prost::encoding::DecodeContext,
    ) -> Result<(), prost::DecodeError> {
        self.blob.merge_field(tag, wire, src, ctx)
    }
    fn encoded_len(&self) -> usize {
        self.blob.encoded_len()
    }
    fn clear(&mut self) {
        self.blob.clear();
    }
}
impl RetainedSize for DropCheckedMessage {
    fn retained_heap_bytes(&self) -> u64 {
        self.blob.retained_heap_bytes()
    }
}
impl Drop for DropCheckedMessage {
    fn drop(&mut self) {
        self.observed.store(self.bank.snapshot().reserved_bytes as usize, Ordering::SeqCst);
    }
}

#[test]
fn failed_admission_drops_backing_before_releasing_generation_ticket() {
    let shared = bank(8192);
    let lease = shared.try_reserve(MemoryClass::Snapshot, 4096).unwrap();
    lease.materialized();
    let observed = Arc::new(AtomicUsize::new(0));
    let message =
        DropCheckedMessage { blob: Blob { value: vec![7; 128] }, bank: Arc::clone(&shared), observed: Arc::clone(&observed) };
    assert!(Outbound::with_preallocated(message, &bank(0), lease, Vec::new()).is_err());
    assert!(observed.load(Ordering::SeqCst) > 0, "ticket returned before backing destructor");
    assert_eq!(shared.snapshot().reserved_bytes, 0);
}

#[test]
fn conversion_unwind_drops_source_before_its_retained_ticket() {
    let shared = bank(8192);
    let retained = shared.try_reserve(MemoryClass::Native, 4096).unwrap();
    retained.materialized();
    let observed = Arc::new(AtomicUsize::new(0));
    let source = DropCheckedMessage { blob: Blob { value: vec![1; 128] }, bank: Arc::clone(&shared), observed: Arc::clone(&observed) };
    let failure = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        convert_preallocated(source, Some(retained), None, |_| -> () { panic!("intentional conversion failure") });
    }));
    assert!(failure.is_err());
    assert!(observed.load(Ordering::SeqCst) > 0);
    assert_eq!(shared.snapshot().reserved_bytes, 0);
}

#[tokio::test]
async fn slow_transport_slices_hold_snapshot_session_after_dequeue_and_codec_drop() {
    let local = bank(64 << 20);
    let dropped = Arc::new(AtomicUsize::new(0));
    let blob = Blob { value: vec![7; 4 << 20] };
    let expected = blob.encode_to_vec();
    let queued = Outbound::with_resources(blob, &local, vec![Box::new(Session(Arc::clone(&dropped)))]).unwrap();
    let mut codec = BudgetedProstCodec::<Blob, Blob>::default();
    let mut body = EncodeBody::new_client(codec.encoder(), futures::stream::iter([Ok(queued)]), None, None);
    let bytes = body.frame().await.unwrap().unwrap().into_data().unwrap();
    assert_eq!(&bytes[5..], expected);
    let shared_transport_slice = bytes.slice(5..);
    drop(bytes);
    drop(body);
    assert_eq!(dropped.load(Ordering::SeqCst), 0);
    assert!(local.snapshot().reserved_bytes > 4 << 20);
    drop(shared_transport_slice);
    assert_eq!(dropped.load(Ordering::SeqCst), 1);
    assert_eq!(local.snapshot().reserved_bytes, 0);
}

#[tokio::test]
async fn cancelled_queue_returns_session_and_unused_capacity_tickets() {
    let local = bank(1 << 20);
    let dropped = Arc::new(AtomicUsize::new(0));
    let (sender, receiver) = tokio::sync::mpsc::channel(1);
    let value = Vec::with_capacity(512 << 10); // zero wire payload, large retained allocation
    let queued = Outbound::with_resources(Blob { value }, &local, vec![Box::new(Session(Arc::clone(&dropped)))]).unwrap();
    sender.try_send(queued).unwrap();
    assert!(local.snapshot().reserved_bytes >= 512 << 10);
    assert!(Outbound::try_new(Blob { value: Vec::with_capacity(512 << 10) }, &local).is_err());
    drop(receiver);
    assert_eq!(local.snapshot().reserved_bytes, 0);
    assert_eq!(dropped.load(Ordering::SeqCst), 1);
    // Capacity is usable again immediately; no wait/deadlock to wake.
    assert!(Outbound::try_new(Blob { value: Vec::with_capacity(512 << 10) }, &local).is_ok());
}

#[tokio::test]
async fn codec_peak_is_admitted_before_queue_acceptance_without_waiting() {
    let local = bank(512 << 10);
    assert!(Outbound::try_new(Blob { value: vec![1; 128 << 10] }, &local).is_err());
    assert_eq!(local.snapshot().reserved_bytes, 0);
    assert_eq!(local.snapshot().pending_bytes, 0);
}

#[test]
fn codec_refusal_releases_the_connection_for_smaller_frames() {
    // Match the observed T12 request at the codec layer. This synthetic
    // frame does not assume which of the live host's limits refused it.
    let bytes = 5_503_628;
    let whole = Blob { value: vec![1; bytes] };
    assert_eq!((whole.encoded_len() + (64 << 10)) * 3, 16_707_507);
    let retained = std::mem::size_of::<Blob>() as u64 + whole.retained_heap_bytes() + 128;
    let local = bank(retained + 7_057_408);
    let err = Outbound::try_new(whole, &local).unwrap_err();
    assert!(err.message().contains("16707507 bytes (7057408 available)"));
    assert_eq!(local.snapshot().reserved_bytes, 0);
    assert_eq!(local.snapshot().pending_bytes, 0);
    for _ in 0..2 {
        let smaller = Outbound::try_new(Blob { value: vec![1; bytes / 2] }, &local).unwrap();
        drop(smaller);
        assert_eq!(local.snapshot().reserved_bytes, 0);
        assert_eq!(local.snapshot().pending_bytes, 0);
    }
}

#[tokio::test]
async fn all_accepted_large_items_encode_without_needing_more_admission() {
    let local = bank(34 << 20);
    let mut items = Vec::new();
    while let Ok(item) = Outbound::try_new(Blob { value: vec![1; 4 << 20] }, &local) {
        items.push(Ok(item));
    }
    assert_eq!(items.len(), 2);
    let mut codec = BudgetedProstCodec::<Blob, Blob>::default();
    let mut body = EncodeBody::new_client(codec.encoder(), futures::stream::iter(items), None, None);
    for _ in 0..2 {
        drop(body.frame().await.unwrap().unwrap());
    }
    drop(body);
    assert_eq!(local.snapshot().reserved_bytes, 0);
}

#[test]
fn many_connections_share_one_process_bank_and_return_all_leases() {
    let shared = bank(1024);
    let mut seats = Vec::new();
    for _ in 0..8 {
        seats.push(shared.try_reserve(MemoryClass::Transport, 128).unwrap());
    }
    assert!(shared.try_reserve(MemoryClass::Transport, 1).is_err());
    drop(seats.pop());
    assert!(shared.try_reserve(MemoryClass::Snapshot, 128).is_ok());
    drop(seats);
    assert_eq!(shared.snapshot().reserved_bytes, 0);
}

#[tokio::test]
async fn reply_conversion_keeps_both_owners_then_transfers_to_http_frame() {
    let shared = bank(8 << 20);
    let source = shared.try_reserve(MemoryClass::Native, 128 << 10).unwrap();
    let original = vec![27u8; 128 << 10];
    source.materialized();
    let conversion = shared.try_reserve(MemoryClass::Transport, 256 << 10).unwrap();
    let (message, conversion) = convert_preallocated(original, Some(source), Some(conversion), |original| {
        let usage = shared.snapshot();
        assert_eq!(usage.class_bytes[MemoryClass::Native as usize], 128 << 10);
        assert_eq!(usage.pending_bytes, 256 << 10);
        Blob { value: original.clone() }
    });
    assert_eq!(shared.snapshot().class_bytes[MemoryClass::Native as usize], 0);
    assert_eq!(shared.snapshot().pending_bytes, 0);
    let local = bank(4 << 20);
    let queued = Outbound::with_preallocated(message, &local, conversion.unwrap(), Vec::new()).unwrap();
    let actual = shared.snapshot().reserved_bytes;
    assert!(actual < 256 << 10);
    let mut codec = BudgetedProstCodec::<Blob, Blob>::default();
    let mut body = EncodeBody::new_client(codec.encoder(), futures::stream::iter([Ok(queued)]), None, None);
    let frame = body.frame().await.unwrap().unwrap().into_data().unwrap();
    drop(body);
    assert_eq!(shared.snapshot().reserved_bytes, actual);
    drop(frame);
    assert_eq!(shared.snapshot().reserved_bytes, 0);
    assert_eq!(local.snapshot().reserved_bytes, 0);
}

// window50 does not identify the owners behind a refusal. Recreate overlapping
// owners deterministically and exercise the real codec on a small common body.
#[tokio::test]
async fn window50_two_connections_preserve_the_other_frame_across_reconnect() {
    let shared = bank(3 << 30);
    let first = bank(4 << 20);
    let second = bank(4 << 20);
    let payload = vec![0x5a; 128 << 10];
    let queue = |connection| {
        let lease = shared.try_reserve(MemoryClass::Transport, 256 << 10).unwrap();
        let item = Outbound::with_preallocated(Blob { value: payload.clone() }, connection, lease, Vec::new()).unwrap();
        let mut codec = BudgetedProstCodec::<Blob, Blob>::default();
        EncodeBody::new_client(codec.encoder(), futures::stream::iter([Ok(item)]), None, None)
    };
    let mut left = queue(&first);
    let one = shared.snapshot().reserved_bytes;
    let combined = first.snapshot().reserved_bytes;
    assert!(one >= payload.len() as u64 && combined > one);
    let mut right = queue(&second);
    assert_eq!(shared.snapshot().reserved_bytes, 2 * one);
    assert_eq!(second.snapshot().reserved_bytes, combined);
    let frame = right.frame().await.unwrap().unwrap().into_data().unwrap();
    let view = frame.slice(5..);
    drop((frame, right));
    let left_frame = left.frame().await.unwrap().unwrap().into_data().unwrap();
    assert_eq!(&left_frame[5..], &view[..]);
    drop((left_frame, left));
    assert_eq!(first.snapshot().reserved_bytes, 0);
    assert_eq!(shared.snapshot().reserved_bytes, one);
    assert_eq!(second.snapshot().reserved_bytes, combined);

    let reconnected = bank(4 << 20);
    let mut again = queue(&reconnected);
    assert_eq!(shared.snapshot().reserved_bytes, 2 * one);
    let retry = again.frame().await.unwrap().unwrap().into_data().unwrap();
    assert_eq!(&retry[5..], &view[..]);
    assert_eq!(Blob::decode(view).unwrap().value, payload);
    assert_eq!(second.snapshot().reserved_bytes, 0);
    assert_eq!(shared.snapshot().reserved_bytes, one);
    drop((retry, again));
    assert_eq!(reconnected.snapshot().reserved_bytes, 0);
    assert_eq!(shared.snapshot().reserved_bytes, 0);
}

// Restrict collection to this test's current-thread executor. Other parallel
// tests may allocate leases but must not contribute to these event counts.
thread_local! {
    static EVENTS: std::cell::RefCell<Option<Vec<String>>> = const { std::cell::RefCell::new(None) };
}

struct TransportTrace;
impl log::Log for TransportTrace {
    fn enabled(&self, meta: &log::Metadata<'_>) -> bool {
        meta.target() == "kaspa_core::memory_budget::transport" && EVENTS.with(|events| events.borrow().is_some())
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            EVENTS.with(|events| events.borrow_mut().as_mut().unwrap().push(record.args().to_string()));
        }
    }

    fn flush(&self) {}
}

struct TraceGuard;
impl Drop for TraceGuard {
    fn drop(&mut self) {
        EVENTS.with(|events| *events.borrow_mut() = None);
    }
}
fn start_trace() -> TraceGuard {
    static INSTALL: std::sync::Once = std::sync::Once::new();
    INSTALL.call_once(|| {
        log::set_logger(&TransportTrace).unwrap();
        log::set_max_level(log::LevelFilter::Debug);
    });
    EVENTS.with(|events| assert!(events.replace(Some(Vec::new())).is_none()));
    TraceGuard
}
fn read() -> Vec<String> {
    EVENTS.with(|events| std::mem::take(events.borrow_mut().as_mut().unwrap()))
}
fn field(line: &str, name: &str) -> u64 {
    line.split_ascii_whitespace().find_map(|part| part.strip_prefix(name)).unwrap().parse::<u64>().unwrap()
}

#[tokio::test(flavor = "current_thread")]
async fn trace_follows_admission_discard_reconnect_and_last_frame_owner() {
    let _trace = start_trace();
    let local = bank(1 << 20);
    let message = || Blob { value: b"never log this payload".to_vec() };
    let tiny = bank(1);
    let mut rejected_send = None;
    assert!(Outbound::with_traced_resources(message(), &tiny, Vec::new(), |send, _| rejected_send = Some(send)).is_err());
    let raw = read();
    let send = rejected_send.unwrap();
    let estimate = raw.iter().find(|line| line.contains("event=estimate ")).unwrap();
    assert_eq!(field(estimate, "send="), send);
    assert_eq!(field(estimate, "encoded="), prost::Message::encoded_len(&message()) as u64);
    let reject = raw.iter().find(|line| line.contains("scope=connection phase=retained requested=")).unwrap();
    assert_eq!(field(reject, "send="), send);
    assert_eq!(field(reject, "available="), 1);
    assert_eq!(field(reject, "requested="), field(estimate, "retained="));
    assert_eq!(tiny.snapshot().reserved_bytes, 0);

    assert!(Outbound::try_new(Blob { value: vec![0; 512 << 10] }, &local).is_err());
    let refused = read();
    assert!(refused.iter().any(|line| line.contains("scope=connection phase=codec requested=")));
    assert_eq!(local.snapshot().reserved_bytes, 0);

    let (tx, rx) = tokio::sync::mpsc::channel(1);
    tx.try_send(Outbound::try_new(message(), &local).unwrap()).unwrap();
    drop(rx);
    let cancelled = read();
    assert!(cancelled.iter().any(|line| line.contains("event=discard_before_encode")));
    assert_eq!(cancelled.iter().filter(|line| line.contains("event=release")).count(), 4);
    assert_eq!(local.snapshot().reserved_bytes, 0);

    let next = bank(1 << 20);
    assert_ne!(next.trace_id(), local.trace_id());
    let item = Outbound::try_new(message(), &next).unwrap();
    let mut codec = BudgetedProstCodec::<Blob, Blob>::default();
    let mut body = EncodeBody::new_client(codec.encoder(), futures::stream::iter([Ok(item)]), None, None);
    let frame = body.frame().await.unwrap().unwrap().into_data().unwrap();
    let slice = frame.slice(5..);
    drop(frame);
    drop(body);
    let encoded = read();
    assert!(encoded.iter().all(|line| line.contains("mono_us=") && !line.contains("never log")));
    let start = encoded.iter().find(|line| line.contains("event=start ")).unwrap();
    assert_eq!(field(start, "connection="), next.trace_id());
    let send = field(start, "send=");
    assert!(encoded.iter().any(|line| line.contains("event=encode ") && field(line, "send=") == send));
    let mut leases = Vec::new();
    for line in encoded.iter().filter(|line| line.contains("event=assign ")) {
        assert_eq!(field(line, "send="), send);
        leases.push(field(line, "lease="));
    }
    assert_eq!(leases.len(), 4);
    let mut remaining = 1 << 20;
    for lease in &leases {
        let reserve = encoded.iter().find(|line| line.contains("event=reserve ") && field(line, "lease=") == *lease).unwrap();
        let available = field(reserve, "available_before=");
        assert!(available >= field(reserve, "bytes="));
        if field(reserve, "bank=") == next.trace_id() {
            assert_eq!(available, remaining);
            remaining -= field(reserve, "bytes=");
        }
    }
    assert_eq!(remaining, (1 << 20) - next.snapshot().reserved_bytes);
    assert_eq!(encoded.iter().filter(|line| line.contains("event=to_tonic ")).count(), 2);
    assert!(!encoded.iter().any(|line| line.contains("event=release")));
    drop(slice);
    let mut released: Vec<_> =
        read().iter().filter(|line| line.contains("event=release ")).map(|line| field(line, "lease=")).collect();
    leases.sort_unstable();
    released.sort_unstable();
    assert_eq!(released, leases);
    assert_eq!(next.snapshot().reserved_bytes, 0);
}

#[test]
fn window58_trace_links_native_owners_and_transport_refusal_in_one_bank() {
    let _trace = start_trace();
    let local = MemoryBudget::new(1000, [15, 1000, 1000, 1000]);
    let mut owner = local.try_reserve(MemoryClass::Native, 800).unwrap();
    let parent = owner.trace_id();
    let page = owner.split(300).unwrap();
    let child = page.trace_id();
    assert!(parent != 0 && child != 0 && parent != child);
    owner.merge(page).unwrap();
    let last = owner.clone();
    owner.materialized();
    last.materialized();
    drop(owner);
    assert_eq!(local.snapshot().reserved_bytes, 800);
    assert_eq!(local.snapshot().pending_bytes, 0);

    // Use real outbound admission. The process reservation is a separate
    // bank and must not contribute to the connection's Native balance.
    let mut send = None;
    let message = Blob { value: vec![1] };
    assert!(Outbound::with_traced_resources(message, &local, Vec::new(), |id, _| send = Some(id)).is_err());
    let events = read();
    let start = events.iter().find(|line| line.contains("event=start ")).unwrap();
    assert_eq!(field(start, "connection="), local.trace_id());
    assert_eq!(field(start, "send="), send.unwrap());
    let rejected = events.iter().find(|line| line.contains("scope=connection phase=retained requested=")).unwrap();
    assert_eq!(field(rejected, "send="), send.unwrap());
    assert_eq!(field(rejected, "available="), 15);
    let bank_tag = format!("bank={} ", local.trace_id());
    let rows: Vec<_> = events.iter().filter(|line| line.contains(&bank_tag)).collect();
    let &[reserve, split, merge, emptied, materialized, refusal] = rows.as_slice() else {
        panic!("unexpected local trace: {rows:?}");
    };
    assert!(reserve.contains("event=reserve ") && reserve.contains("class=Native "));
    assert_eq!(field(reserve, "lease="), parent);
    assert_eq!(field(reserve, "bytes="), 800);
    assert!(split.contains("event=split ") && merge.contains("event=merge "));
    for (row, from, to) in [(split, parent, child), (merge, child, parent)] {
        assert_eq!(field(row, "source="), from);
        assert_eq!(field(row, "lease="), to);
        assert_eq!(field(row, "bytes="), 300);
        assert_eq!(field(row, "pending_bytes="), 300);
    }
    assert!(emptied.contains("event=release "));
    assert_eq!(field(emptied, "lease="), child);
    assert_eq!(field(emptied, "bytes="), 0);
    assert_eq!(field(emptied, "reserved_after="), 800);
    assert_eq!(field(emptied, "pending_after="), 800);
    assert!(materialized.contains("event=materialized "));
    assert_eq!(field(materialized, "lease="), parent);
    assert_eq!(field(materialized, "pending_released="), 800);
    assert_eq!(field(materialized, "pending_after="), 0);
    assert!(refusal.contains("event=budget_refused ") && refusal.contains("class=Transport "));
    assert!(refusal.contains("min_total=false min_class=true min_live=false"));
    assert_eq!(field(refusal, "bytes="), field(rejected, "requested="));
    assert_eq!(field(refusal, "class_left="), 15);
    assert_eq!(field(refusal, "total_left="), 200);
    assert_eq!(field(refusal, "native_bytes="), 800);
    assert_eq!(field(refusal, "transport_bytes="), 0);
    assert_eq!(local.snapshot().reserved_bytes, 800);
    drop(last);
    let released = read();
    assert_eq!(released.len(), 1);
    let release = &released[0];
    assert!(release.contains("event=release ") && release.contains(&bank_tag));
    assert_eq!(field(release, "lease="), parent);
    assert_eq!(field(release, "bytes="), 800);
    assert_eq!(field(release, "reserved_after="), 0);
    assert_eq!(field(release, "pending_after="), 0);
    assert_eq!(local.snapshot().reserved_bytes, 0);
    let seq = [reserve, emptied, materialized, refusal, release].map(|row| field(row, "seq="));
    assert!(seq.windows(2).all(|pair| pair[0] < pair[1]));
}
