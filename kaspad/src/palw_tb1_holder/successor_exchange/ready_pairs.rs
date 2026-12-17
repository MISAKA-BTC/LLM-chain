//! A holder can read and authenticate two independent dealer histories together.
//! The caller alone owns the reservation, signing key and ordered publication.
use std::{io, thread};

pub(super) fn prepare<T: Send>(pending: [bool; 2], read: impl Fn(usize) -> T + Sync) -> [Option<T>; 2] {
    if pending != [true, true] {
        return std::array::from_fn(|i| pending[i].then(|| read(i)));
    }
    // At most one extra thread, only during the Ready cut. Never wait for a
    // free slot in a shared compute pool while holding the holder poll.
    thread::scope(|scope| {
        let helper = thread::Builder::new().name("tb1-ready".into()).spawn_scoped(scope, || read(1));
        let first = read(0);
        let second = match helper {
            Ok(worker) => worker.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            Err(_) => read(1),
        };
        [Some(first), Some(second)]
    })
}

/// Recheck the original selected view even between two successful preparations.
/// A failed publication or stale view must discard the remaining speculative work.
pub(super) fn publish<T>(
    pair: [Option<T>; 2],
    current: impl Fn() -> io::Result<()>,
    mut commit: impl FnMut(usize, T) -> io::Result<()>,
) -> io::Result<()> {
    for (offset, result) in pair.into_iter().enumerate() {
        if let Some(result) = result {
            current()?;
            commit(offset, result)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::atomic::{AtomicUsize, Ordering}, time::{Duration, Instant}};

    #[test]
    fn retries_read_only_pending_dealers_and_preserve_each_error() {
        for pending in [[false, false], [true, false], [false, true], [true, true]] {
            let calls = [AtomicUsize::new(0), AtomicUsize::new(0)];
            let results = prepare(pending, |i| {
                calls[i].fetch_add(1, Ordering::Relaxed);
                if i == 0 { Err("missing row") } else { Ok(1) }
            });
            assert_eq!(calls.map(AtomicUsize::into_inner), pending.map(usize::from));
            assert_eq!(results, [pending[0].then_some(Err("missing row")), pending[1].then_some(Ok(1))]);
        }
    }

    #[test]
    fn later_read_finishing_first_cannot_change_dealer_order() {
        let pair = prepare([true; 2], |i| {
            if i == 0 { thread::sleep(Duration::from_millis(5)); }
            i
        });
        assert_eq!(pair, [Some(0), Some(1)]);
    }

    #[test]
    fn stale_view_discards_the_second_preparation() {
        let mut saved = Vec::new();
        let checks = std::cell::Cell::new(0);
        let current = || {
            if checks.replace(1) == 0 { Ok(()) } else { Err(io::Error::from(io::ErrorKind::WouldBlock)) }
        };
        let result = publish([Some(2), Some(3)], current, |offset, dealer| {
            saved.push((offset, dealer));
            Ok(())
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(saved, [(0, 2)]);
    }

    // Compare only overlap of independent reads, including thread overhead.
    // Actual selected-chain and custody costs require the holder poll trace.
    #[test]
    #[ignore = "wall time comparison with simulated storage latency"]
    fn compare_ready_pair_latency() {
        let read = |dealer: usize| {
            thread::sleep(Duration::from_millis(5));
            dealer
        };
        let mut samples = [Vec::new(), Vec::new()];
        for round in 0..=100 {
            for lane in [round % 2, 1 - round % 2] {
                let start = Instant::now();
                let result = if lane == 0 {
                    [Some(read(0)), Some(read(1))]
                } else {
                    prepare([true; 2], read)
                };
                let elapsed = start.elapsed();
                assert_eq!(result, [Some(0), Some(1)]);
                if round != 0 {
                    samples[lane].push(elapsed.as_micros());
                }
            }
        }
        for (variant, times) in ["serial", "paired"].into_iter().zip(&mut samples) {
            times.sort_unstable();
            eprintln!(
                "tb1_simulated_io variant={variant} reads=2 samples=100 p50_us={} p95_us={} p99_us={}",
                times[49], times[94], times[98]
            );
        }
    }
}
