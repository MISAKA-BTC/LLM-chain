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

/// Capacity observed under the ledger lock. A growing lease asks for additional
/// bytes, while its final size determines whether releasing other leases could help.
#[derive(Debug)]
pub struct PoolCapacityError {
    pub pool: &'static str,
    pub priority: Option<HostPriority>,
    pub requested_bytes: u64,
    pub resulting_lease_bytes: u64,
    pub available_bytes: u64,
    pub capacity_bytes: u64,
    pub priority_limit_bytes: u64,
}

impl std::fmt::Display for PoolCapacityError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "shared TIR {} pool", self.pool)?;
        if let Some(priority) = self.priority {
            write!(f, " priority {priority:?}")?;
        }
        write!(f, " requested {} bytes, {} available of {}", self.requested_bytes, self.available_bytes, self.capacity_bytes)
    }
}

impl std::error::Error for PoolCapacityError {}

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
    reserve_device_checked(directory, capacity, bytes, None)
}

/// As above, allowing a managed worker to cancel while waiting on the ledger lock.
pub fn reserve_device_checked(
    directory: &std::path::Path,
    capacity: std::num::NonZeroU64,
    bytes: u64,
    check: Option<AdmissionCheck>,
) -> std::io::Result<impl Send + Sync + use<>> {
    reserve_named(directory, "pgm1-device-pool-v1", capacity, bytes, check)
}

pub(crate) const SCRATCH_POOL: &str = "pgm1-scratch-pool-v1";

/// Reserve logical scratch-file bytes in the same ledger used by QF1 jobs.
pub fn reserve_scratch(
    directory: &std::path::Path,
    capacity: std::num::NonZeroU64,
    bytes: u64,
    check: AdmissionCheck,
) -> std::io::Result<impl Send + Sync + use<>> {
    reserve_named(directory, SCRATCH_POOL, capacity, bytes, Some(check))
}

pub(crate) const RETAINED_POOL: &str = "pgm1-retained-pool-v1";
pub const DECODER_RETAINED_LEASE: &str = ".palw-retained-quota-v1";

/// Charge the finalized decoder payload in the same local ledger used by QF1 generations.
/// The staged directory owns the reservation across rename and worker exit.
pub fn retain_decoder_output(
    directory: &std::path::Path,
    capacity: std::num::NonZeroU64,
    bytes: u64,
    staged: &std::path::Path,
    check: AdmissionCheck,
) -> std::io::Result<()> {
    let record = reserve_named(directory, RETAINED_POOL, capacity, bytes, Some(check))?;
    transfer_retained(record, &staged.join(DECODER_RETAINED_LEASE))
}

pub(crate) fn transfer_retained(record: tempfile::NamedTempFile, marker: &std::path::Path) -> std::io::Result<()> {
    record.as_file().sync_all()?;
    std::fs::hard_link(record.path(), marker)?;
    // Persist the ledger name before the generation's own publication sync.
    let (_fd, path) = record.keep()?;
    let ledger = path.parent().expect("ledger record has a parent");
    std::fs::File::open(ledger)?.sync_all()?;
    std::fs::File::open(ledger.parent().expect("pool has a parent"))?.sync_all()
}

/// A scratch file whose final length is unknown until its input reaches EOF.
pub struct GrowingScratch {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pool: ledger::SharedBudget,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    lease: Option<tempfile::NamedTempFile>,
    bytes: u64,
}

impl GrowingScratch {
    pub fn open(directory: &std::path::Path, capacity: std::num::NonZeroU64, check: AdmissionCheck) -> std::io::Result<Self> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            let pool = ledger::SharedBudget::open_named(directory, SCRATCH_POOL, capacity.get(), Some(check), None)?;
            Ok(Self { pool, lease: None, bytes: 0 })
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = (directory, capacity, check);
            Err(std::io::Error::other("shared scratch requires Linux or macOS"))
        }
    }

    pub fn grow(&mut self, additional: u64) -> std::io::Result<()> {
        if additional != 0 {
            let total = self.bytes.checked_add(additional).ok_or_else(|| std::io::Error::other("scratch size overflow"))?;
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            self.pool.grow(&mut self.lease, additional, total)?;
            self.bytes = total;
        }
        Ok(())
    }
}

pub(crate) fn reserve_named(
    directory: &std::path::Path,
    name: &str,
    capacity: std::num::NonZeroU64,
    bytes: u64,
    check: Option<AdmissionCheck>,
) -> std::io::Result<tempfile::NamedTempFile> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        ledger::SharedBudget::open_named(directory, name, capacity.get(), check, None)?.reserve(bytes)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (directory, name, capacity, bytes, check);
        Err(std::io::Error::other("shared reservations require Linux or macOS"))
    }
}
