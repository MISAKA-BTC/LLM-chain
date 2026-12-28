//! Queue only the stateless read, before opening a consensus session. One
//! native reader at a time, with room for a full simultaneous worker sweep.
use kaspa_rpc_core::error::{DiagnosticCode, RetryClass, RpcDiagnostic, RpcError};
use std::{sync::OnceLock, time::Duration};
use tokio::sync::{Semaphore, SemaphorePermit};

const MAX_WAITERS: usize = 16;
const WAIT: Duration = Duration::from_millis(750);

struct Readers {
    waiting: Semaphore,
    native: Semaphore,
}

impl Readers {
    fn new() -> Self {
        Self { waiting: Semaphore::new(MAX_WAITERS), native: Semaphore::new(1) }
    }

    async fn enter(&self, wait: Duration) -> Result<SemaphorePermit<'_>, RpcError> {
        // FIFO acquisition. Dropping a pending request releases its queue
        // slot. The native permit travels with the blocking callback.
        let _slot = self.waiting.try_acquire().map_err(|_| busy())?;
        tokio::time::timeout(wait, self.native.acquire()).await.map_err(|_| busy())?.map_err(|_| busy())
    }
}

fn busy() -> RpcError {
    RpcError::Diagnostic(Box::new(RpcDiagnostic::new(
        DiagnosticCode::RouteIsFull,
        RetryClass::AfterRecovery,
        "resident native observation is busy; retry without changing the chain".into(),
    )))
}

pub(crate) async fn enter() -> Result<SemaphorePermit<'static>, RpcError> {
    static READERS: OnceLock<Readers> = OnceLock::new();
    READERS.get_or_init(Readers::new).enter(WAIT).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::{Future, poll_fn};

    #[test]
    fn queued_readers_serialize_cancel_and_preserve_the_native_bound() {
        tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap().block_on(async {
            let readers = Readers::new();
            let active = readers.enter(WAIT).await.unwrap();
            let mut pending: Vec<_> = (0..MAX_WAITERS).map(|_| Box::pin(readers.enter(WAIT))).collect();
            poll_fn(|cx| {
                for read in &mut pending {
                    assert!(read.as_mut().poll(cx).is_pending());
                }
                std::task::Poll::Ready(())
            }).await;
            let full = readers.enter(WAIT).await.err().unwrap();
            let decoded = RpcError::from_wrpc_message(&full.wrpc_message()).unwrap();
            assert!(matches!(decoded, RpcError::Diagnostic(d) if d.code == DiagnosticCode::RouteIsFull && d.retry == RetryClass::AfterRecovery));
            drop(pending.remove(0));
            assert_eq!(readers.waiting.available_permits(), 1);
            assert!(readers.native.try_acquire().is_err());
            drop(active);
            for read in pending {
                let permit = read.await.unwrap();
                assert!(readers.native.try_acquire().is_err());
                drop(permit);
            }
            assert_eq!(readers.native.available_permits(), 1);
            assert_eq!(readers.waiting.available_permits(), MAX_WAITERS);
        });
    }

    #[test]
    fn timed_out_observer_does_not_displace_the_active_reader() {
        tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap().block_on(async {
            let readers = Readers::new();
            let active = readers.enter(WAIT).await.unwrap();
            assert!(readers.enter(Duration::ZERO).await.is_err());
            assert_eq!(readers.waiting.available_permits(), MAX_WAITERS);
            assert!(readers.native.try_acquire().is_err());
            drop(active);
            assert!(readers.enter(WAIT).await.is_ok());
        });
    }
}
