//! Native shutdown diagnostics. The clock is process-local, including across
//! changes of consensus instance. No disk paths, headers or network identities.
use std::sync::OnceLock;
use std::time::Instant;

const TARGET: &str = "kaspa_utils::shutdown_trace";

pub fn enabled() -> bool {
    log::log_enabled!(target: TARGET, log::Level::Debug)
}

pub fn record(fields: std::fmt::Arguments<'_>) {
    if enabled() {
        static START: OnceLock<Instant> = OnceLock::new();
        let elapsed = START.get_or_init(Instant::now).elapsed().as_nanos();
        log::debug!(target: TARGET, "shutdown mono_ns={elapsed} thread={:?} {fields}", std::thread::current().id());
    }
}

/// Keep the original join result. Never infer a successful join from a
/// worker's own exit message, a drained queue, or a vanished weak reference.
pub fn join(handle: std::thread::JoinHandle<()>, owner: &'static str) -> std::thread::Result<()> {
    let worker = handle.thread().id();
    record(format_args!("event=join_start owner={owner} worker={worker:?}"));
    let result = handle.join();
    record(format_args!("event=join_end owner={owner} worker={worker:?} ok={}", result.is_ok()));
    result
}
