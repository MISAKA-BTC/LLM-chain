//! One delay budget per capture. An attempt borrows the last verified
//! state and drops the decoded delta before waiting. No guards span a wait.
use super::{NativeCoverageV1, PalwPruningCaptureFaultV1 as Fault, PalwStateWalkError as Walk};

pub(super) fn replay<T>(
    delays: &mut impl Iterator<Item = u32>,
    checkpoint: &impl Fn() -> Result<(), Fault>,
    mut attempt: impl FnMut() -> Result<T, Walk>,
) -> Result<T, Fault> {
    loop {
        checkpoint()?;
        let error = match attempt() {
            Ok(value) => return Ok(value),
            Err(error) => error,
        };
        // Only retry reservation failures from demand.rs. Unknown components,
        // malformed rows, missing history and arithmetic errors fail immediately.
        let transient = matches!(
            &error, Walk::Resource(NativeCoverageV1::Unsupported { component, .. })
                if matches!(component.as_str(),
                    "logical native capacity" | "process-wide native byte budget" | "aggregate physical quota headroom")
        );
        if !transient {
            return Err(Fault::walk(error));
        }
        let Some(ticks) = delays.next() else {
            return Err(Fault::walk(error));
        };
        kaspa_core::info!("PALW: retrying pruning delta after {} ms of capacity backoff: {error}", ticks * 100);
        for _ in 0..ticks {
            checkpoint()?;
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn full() -> Walk {
        Walk::Resource(NativeCoverageV1::unsupported::<u64>("process-wide native byte budget", "full"))
    }

    #[test]
    fn pruning_capture_pressure_budget_is_shared_and_fails_closed() {
        let mut delays = [0].into_iter();
        let calls = Cell::new(0);
        let pressure = || {
            calls.set(calls.get() + 1);
            Err::<(), _>(full())
        };
        assert!(matches!(replay(&mut delays, &|| Ok(()), pressure), Err(Fault::NativeResource(_))));
        assert_eq!(calls.get(), 2);
        assert!(replay(&mut delays, &|| Ok(()), pressure).is_err());
        assert_eq!(calls.get(), 3);
        let mut delays = [1, 2].into_iter();
        let stop = || if calls.get() == 4 { Err(Fault::Context("generation changed")) } else { Ok(()) };
        assert!(matches!(replay(&mut delays, &stop, pressure), Err(Fault::Context(_))));
        assert_eq!(calls.get(), 4);
        for error in [
            Walk::NoAnchor,
            Walk::Resource(NativeCoverageV1::overflow::<u64>("overflow")),
            Walk::Resource(NativeCoverageV1::unsupported::<u64>("unknown layout", "unsupported")),
            Walk::Store(kaspa_database::prelude::StoreError::DataInconsistency("bad root".into())),
        ] {
            let mut once = Some(error);
            assert!(replay(&mut delays, &|| Ok(()), || Err::<(), _>(once.take().unwrap())).is_err());
        }
        assert_eq!(delays.next(), Some(2));
    }

    #[test]
    fn pruning_capture_pressure_retry_rechecks_before_resuming() {
        let checks = Cell::new(0);
        let checkpoint = || {
            checks.set(checks.get() + 1);
            Ok(())
        };
        let result = replay(&mut [1].into_iter(), &checkpoint, || match checks.get() {
            1 => Err(full()),
            3 => Ok(42),
            _ => panic!("missing generation check"),
        });
        assert_eq!(result.unwrap(), 42);
    }
}
