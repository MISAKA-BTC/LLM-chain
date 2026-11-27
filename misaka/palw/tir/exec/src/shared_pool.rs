//! Reservations shared by cooperating local runtime processes.
use std::sync::Arc;

/// Cooperative stop check for a standalone process waiting on its shared admission ledger.
pub type AdmissionCheck = Arc<dyn Fn() -> Result<(), &'static str> + Send + Sync>;

/// Local scheduling priority assigned by the trusted worker supervisor.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(u8)]
pub enum HostPriority {
    #[default]
    New = 0,
    Ongoing = 1,
    Panel = 2,
    Court = 3,
}

/// Incremental host capacity reserved for ongoing work, Panel replay and Court
/// material supply, respectively. Higher priorities may use all lower bands.
#[derive(Clone, Copy, Debug, Default)]
pub struct SharedHostAdmission {
    pub priority: HostPriority,
    pub reserved_bytes: [u64; 3],
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) mod ledger;

/// Keep this guard alive until the worker releases its GPU resources.
pub fn reserve_device(
    directory: &std::path::Path,
    capacity: std::num::NonZeroU64,
    bytes: u64,
) -> std::io::Result<impl Send + Sync + use<>> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        ledger::SharedBudget::open_named(directory, "pgm1-device-pool-v1", capacity.get(), None, None)?.reserve(bytes)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (directory, capacity, bytes);
        Err::<(), _>(std::io::Error::other("shared GPU reservations require Linux or macOS"))
    }
}
