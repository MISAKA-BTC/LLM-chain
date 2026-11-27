//! Fixed host reservation pool for standalone TIR processes. The daemon installs
//! its host-wide ledger through the same executor hook.
use super::{SharedHostAdmission, HostReserver, RESERVER, TirMemoryLeaseV1};
use std::{
    num::NonZeroU64,
    sync::{Arc, Mutex},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProcessMemoryUsage {
    pub reserved_bytes: u64,
    pub peak_reserved_bytes: u64,
}

pub struct ProcessMemoryBudget {
    capacity: u64,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    shared: Option<crate::shared_pool::ledger::SharedBudget>,
    usage: Mutex<ProcessMemoryUsage>,
}

struct Reservation {
    pool: Arc<ProcessMemoryBudget>,
    bytes: u64,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    _shared: Option<tempfile::NamedTempFile>,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let mut usage = self.pool.usage.lock().unwrap();
        usage.reserved_bytes -= self.bytes;
    }
}

impl ProcessMemoryBudget {
    pub(in crate::node) fn local(capacity: u64) -> Arc<Self> {
        Arc::new(Self {
            capacity,
            usage: Mutex::default(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            shared: None,
        })
    }

    /// Install once, before opening models or starting execution threads.
    /// A mapped file reserves its descriptor length, a resident weight store
    /// its placement budget, and each executor its own working-storage quote.
    /// The snapshot measures outstanding reservations, not resident pages.
    /// Refuse to replace an existing host ledger.
    pub fn install(capacity: NonZeroU64) -> Result<Arc<Self>, String> {
        Self::install_pool(Self::local(capacity.get()))
    }

    /// Share the same total capacity with standalone workers using this directory.
    pub fn install_shared(capacity: NonZeroU64, directory: &std::path::Path) -> Result<Arc<Self>, String> {
        Self::install_shared_checked(capacity, directory, None)
    }

    /// Apply the process owner's control on shared-ledger initialization and on
    /// each later allocation. Dropping a lease always releases it.
    pub fn install_shared_checked(
        capacity: NonZeroU64,
        directory: &std::path::Path,
        check: Option<super::AdmissionCheck>,
    ) -> Result<Arc<Self>, String> {
        Self::install_shared_admission(capacity, directory, check, None)
    }

    /// The first caller fixes the shared pool's bands. A caller without an
    /// explicit policy joins an existing protected pool at the lowest priority.
    pub fn install_shared_admission(
        capacity: NonZeroU64,
        directory: &std::path::Path,
        check: Option<super::AdmissionCheck>,
        admission: Option<SharedHostAdmission>,
    ) -> Result<Arc<Self>, String> {
        Self::install_shared_policy(capacity, directory, check, admission, admission.unwrap_or_default().priority)
    }

    /// Join the configured reserve bands using the scheduling priority assigned by the local operator.
    pub fn join_shared_priority(
        capacity: NonZeroU64,
        directory: &std::path::Path,
        check: Option<super::AdmissionCheck>,
        priority: super::HostPriority,
    ) -> Result<Arc<Self>, String> {
        Self::install_shared_policy(capacity, directory, check, None, priority)
    }

    fn install_shared_policy(
        capacity: NonZeroU64,
        directory: &std::path::Path,
        check: Option<super::AdmissionCheck>,
        admission: Option<SharedHostAdmission>,
        priority: super::HostPriority,
    ) -> Result<Arc<Self>, String> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            let mut shared = crate::shared_pool::ledger::SharedBudget::open(directory, capacity.get(), check, admission)
                .map_err(|e| e.to_string())?;
            shared.admission.priority = priority;
            Self::install_pool(Arc::new(Self { capacity: capacity.get(), shared: Some(shared), usage: Mutex::default() }))
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = (capacity, directory, check, admission, priority);
            Err("shared standalone host pool requires Linux or macOS".into())
        }
    }

    fn install_pool(pool: Arc<Self>) -> Result<Arc<Self>, String> {
        let callback = pool.clone();
        let reserver = HostReserver {
            executor: Arc::new(move |role, _, _, bytes| callback.reserve(role, bytes)),
            standalone: Some(pool.clone()),
        };
        if RESERVER.set(reserver).is_err() {
            return Err("a TIR host memory reserver is already installed".into());
        }
        Ok(pool)
    }

    /// Hold a placement or scratch reservation for the owner's full lifetime.
    pub fn reserve(self: &Arc<Self>, role: &'static str, bytes: u64) -> Result<TirMemoryLeaseV1, String> {
        let mut usage = self.usage.lock().unwrap();
        let free = self.capacity - usage.reserved_bytes;
        if bytes > free {
            return Err(format!("TIR host budget refused {role}: requested {bytes} bytes, {free} available of {}", self.capacity));
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let shared = self.shared.as_ref().map(|p| p.reserve(bytes)).transpose().map_err(|e| format!("{role}: {e}"))?;
        usage.reserved_bytes += bytes;
        usage.peak_reserved_bytes = usage.peak_reserved_bytes.max(usage.reserved_bytes);
        Ok(Box::new(Reservation {
            pool: self.clone(),
            bytes,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            _shared: shared,
        }))
    }

    /// Configured scheduling bands for this worker, including inherited bands.
    pub fn shared_host_admission(&self) -> Option<SharedHostAdmission> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            self.shared.as_ref().map(|pool| pool.admission)
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            None
        }
    }

    pub fn usage(&self) -> ProcessMemoryUsage {
        *self.usage.lock().unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reservations_share_capacity_and_return_on_drop() {
        let pool = ProcessMemoryBudget::local(u64::MAX);
        let held = pool.reserve("model", u64::MAX - 8).unwrap();
        std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    assert!(pool.reserve("job", 9).is_err());
                    let _exact = pool.reserve("job", 8).unwrap();
                    assert!(pool.reserve("other", 1).is_err());
                })
                .join()
                .unwrap();
        });
        assert_eq!(pool.usage().reserved_bytes, u64::MAX - 8);
        drop(held);
        assert_eq!(pool.usage(), ProcessMemoryUsage { reserved_bytes: 0, peak_reserved_bytes: u64::MAX });
    }
}
