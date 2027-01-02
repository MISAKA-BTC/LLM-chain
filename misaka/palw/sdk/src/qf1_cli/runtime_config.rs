//! Standalone QF1 resource policy, shared by header planning and execution.
use super::{Result, RunOptions};
use misaka_palw_tir_exec::node::memory::{HostPriority, SharedHostAdmission};
use serde::Deserialize;
use std::{
    fs,
    num::{NonZeroU32, NonZeroU64, NonZeroUsize},
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileConfig {
    schema: u32,
    projection_helper: Option<PathBuf>,
    projection_tile_bytes: Option<NonZeroUsize>,
    backend: Backend,
    #[serde(default)]
    metal_shared_weights: bool,
    host_budget_mib: NonZeroU64,
    host_pool: Option<HostPoolConfig>,
    scratch_pool: Option<DiskPoolConfig>,
    retained_pool: Option<DiskPoolConfig>,
    weight_budget_mib: NonZeroU64,
    device_budget_mib: Option<NonZeroU64>,
    device_pool_directory: Option<PathBuf>,
    projection_cache_mib: Option<u64>,
    prefill_chunk_positions: Option<NonZeroU32>,
    #[serde(default)]
    kv_ssd_spill: bool,
    kv_host_budget_mib: Option<NonZeroU64>,
    kv_disk_budget_mib: Option<NonZeroU64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DiskPoolConfig {
    directory: PathBuf,
    capacity_mib: NonZeroU64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HostPoolConfig {
    directory: PathBuf,
    ongoing_reserve_mib: u64,
    panel_reserve_mib: u64,
    court_reserve_mib: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Backend {
    Auto,
    Cpu,
    ScalarCpu,
    Metal,
    MetalGqa,
    GpuRequired,
    WgpuProjections,
}

pub(super) struct RuntimeConfig {
    pub backend: &'static str,
    pub scalar_cpu: bool,
    pub projection: Option<(PathBuf, NonZeroUsize)>,
    pub gpu_required: bool,
    pub metal_shared_weights: bool,
    pub host: NonZeroU64,
    host_pool: Option<(PathBuf, [u64; 3])>,
    pub scratch_pool: Option<(PathBuf, NonZeroU64)>,
    pub retained_pool: Option<(PathBuf, NonZeroU64)>,
    pub weight: u64,
    pub device: Option<u64>,
    pub device_pool_directory: Option<PathBuf>,
    pub projection_pool_limit: Option<NonZeroU64>,
    pub cache: Option<u64>,
    pub batch: NonZeroU32,
    pub kv: Option<(u64, u64)>,
}

fn bytes(mib: u64) -> Result<u64> {
    mib.checked_mul(1 << 20).ok_or_else(|| "runtime MiB budget exceeds byte range".into())
}

impl RuntimeConfig {
    pub fn open(path: &Path) -> Result<Self> {
        let mut config = Self::parse(&fs::read_to_string(path)?)?;
        if let Some((helper, _)) = &mut config.projection {
            *helper = path.parent().unwrap_or(Path::new(".")).join(&*helper);
            // Command::new treats a bare relative program name as a PATH lookup.
            if helper.is_relative() {
                *helper = std::env::current_dir()?.join(&*helper);
            }
        }
        if let Some(directory) = &mut config.device_pool_directory {
            *directory = path.parent().unwrap_or(Path::new(".")).join(&*directory);
        }
        for (directory, _) in [&mut config.scratch_pool, &mut config.retained_pool].into_iter().flatten() {
            *directory = path.parent().unwrap_or(Path::new(".")).join(&*directory);
        }
        if let Some((directory, _)) = &mut config.host_pool {
            *directory = path.parent().unwrap_or(Path::new(".")).join(&*directory);
        }
        Ok(config)
    }

    fn parse(source: &str) -> Result<Self> {
        let cfg: FileConfig = toml::from_str(source)?;
        if cfg.schema != 1 {
            return Err("unsupported PGM1 runtime configuration schema".into());
        }
        let gpu_required = matches!(cfg.backend, Backend::GpuRequired | Backend::WgpuProjections);
        let backend = match cfg.backend {
            Backend::Auto => "auto",
            Backend::Cpu | Backend::ScalarCpu | Backend::WgpuProjections => "cpu",
            Backend::Metal => "metal",
            Backend::MetalGqa | Backend::GpuRequired => "metal-gqa",
        };
        let projection = match (&cfg.backend, cfg.projection_helper, cfg.projection_tile_bytes) {
            (Backend::WgpuProjections, Some(path), Some(cap)) if !path.as_os_str().is_empty() => {
                misaka_palw_tir_exec::projection_process::workspace_bytes(cap)?;
                Some((path, cap))
            }
            (Backend::WgpuProjections, _, _) => {
                return Err("wgpu-projections requires projection_helper and projection_tile_bytes".into());
            }
            (_, None, None) => None,
            _ => return Err("projection helper options require the wgpu-projections backend".into()),
        };
        let host = cfg.host_budget_mib.get();
        if cfg.weight_budget_mib.get() > host {
            return Err("weight budget exceeds host budget".into());
        }
        match (backend, cfg.device_budget_mib) {
            ("cpu", Some(_)) if projection.is_none() => return Err("CPU backend cannot use a device budget".into()),
            ("metal" | "metal-gqa", None) => return Err("Metal backend requires a device budget".into()),
            _ => {}
        }
        if projection.is_none() && cfg.device_budget_mib.is_some_and(|n| n.get() > host) {
            return Err("shared Metal heap exceeds host budget".into());
        }
        if cfg.metal_shared_weights && !matches!(backend, "metal" | "metal-gqa") {
            return Err("metal_shared_weights requires an explicit native Metal backend".into());
        }
        let batch = cfg.prefill_chunk_positions.unwrap_or(NonZeroU32::MIN);
        let kv = match (cfg.kv_ssd_spill, cfg.kv_host_budget_mib, cfg.kv_disk_budget_mib) {
            (true, Some(h), Some(d)) => Some((bytes(h.get())?, bytes(d.get())?)),
            (false, None, None) if batch.get() == 1 => None,
            _ => return Err("paged prefill requires KV spill with host and disk budgets".into()),
        };
        let device_bytes = cfg.device_budget_mib.map(|n| bytes(n.get())).transpose()?;
        let (device, projection_pool_limit) = if let Some((_, cap)) = &projection {
            let required = misaka_palw_tir_exec::projection_process::worker_workspace_bytes(*cap)?;
            if device_bytes.is_some_and(|limit| limit < required) {
                return Err(format!("projection workspace requires {required} bytes, exceeds configured device budget").into());
            }
            (None, device_bytes.and_then(NonZeroU64::new))
        } else {
            (device_bytes, None)
        };
        if cfg.device_pool_directory.as_ref().is_some_and(|p| p.as_os_str().is_empty() || projection_pool_limit.is_none()) {
            return Err("device_pool_directory requires a directory and a capped wgpu-projections backend".into());
        }
        let disk_pool = |pool: DiskPoolConfig| -> Result<(PathBuf, NonZeroU64)> {
            if pool.directory.as_os_str().is_empty() {
                return Err("disk pool requires a directory".into());
            }
            Ok((pool.directory, NonZeroU64::new(bytes(pool.capacity_mib.get())?).unwrap()))
        };
        let scratch_pool = cfg.scratch_pool.map(disk_pool).transpose()?;
        let retained_pool = cfg.retained_pool.map(disk_pool).transpose()?;
        let host_pool = match cfg.host_pool {
            Some(pool) => {
                let reserves = [pool.ongoing_reserve_mib, pool.panel_reserve_mib, pool.court_reserve_mib];
                let total = reserves.iter().try_fold(0u64, |sum, n| sum.checked_add(*n));
                if pool.directory.as_os_str().is_empty() || total.is_none_or(|n| n > host) {
                    return Err("host_pool requires a directory and reserves within host_budget_mib".into());
                }
                Some((pool.directory, [bytes(reserves[0])?, bytes(reserves[1])?, bytes(reserves[2])?]))
            }
            None => None,
        };
        Ok(Self {
            backend,
            scalar_cpu: matches!(cfg.backend, Backend::ScalarCpu),
            projection,
            host_pool,
            scratch_pool,
            retained_pool,
            device_pool_directory: cfg.device_pool_directory,
            gpu_required,
            metal_shared_weights: cfg.metal_shared_weights,
            host: NonZeroU64::new(bytes(host)?).unwrap(),
            weight: bytes(cfg.weight_budget_mib.get())?,
            device,
            projection_pool_limit,
            cache: cfg.projection_cache_mib.map(bytes).transpose()?,
            batch,
            kv,
        })
    }

    /// Maximum available to one job of this class before other jobs acquire leases.
    pub fn host_ceiling(&self, priority: HostPriority) -> u64 {
        let protected = self.host_pool.as_ref().map_or(0, |(_, bands)| bands[priority as usize..].iter().sum());
        self.host.get() - protected
    }

    pub fn reserve_disclosure(
        &self,
        control: &misaka_palw_tir_exec::node::qf1::RunControl,
        bytes: u64,
    ) -> Result<misaka_palw_tir_exec::node::memory::TirMemoryLeaseV1> {
        use misaka_palw_tir_exec::node::memory::ProcessMemoryBudget;
        let pool = match &self.host_pool {
            Some((directory, bands)) => {
                let control = control.clone();
                ProcessMemoryBudget::install_shared_admission(
                    self.host,
                    directory,
                    Some(std::sync::Arc::new(move || control.check())),
                    Some(SharedHostAdmission { priority: HostPriority::Court, reserved_bytes: *bands }),
                )?
            }
            None => ProcessMemoryBudget::install(self.host)?,
        };
        // At most 16 authentication paths of 63 hashes, records <= 297 bytes,
        // one JSON row at a time, or a token vector of <= 8192 u32 values.
        Ok(pool.reserve("qf1-court-material", bytes)?)
    }

    pub fn configure_run<'a>(&'a self, options: &mut RunOptions<'a>) -> Result<()> {
        if self.host_pool.is_some() && (options.host_pool.is_some() || options.host_admission.is_some()) {
            return Err("shared host pool options overlap --runtime-config".into());
        }
        if options.metal_shared_weights
            || options.gpu_required
            || options.projection_helper.is_some()
            || options.kv.is_some()
            || options.host_bytes.is_some()
            || options.projection_cache.is_some()
            || options.metal_bytes.is_some()
            || options.prefill_batch.is_some()
        {
            return Err("resource options overlap --runtime-config".into());
        }
        options.metal_shared_weights = self.metal_shared_weights;
        options.gpu_required = self.gpu_required;
        options.scalar_cpu |= self.scalar_cpu;
        options.projection_helper = self.projection.as_ref().map(|(p, cap)| (p.as_path(), *cap));
        options.retained_pool = self.retained_pool.as_ref().map(|(dir, cap)| (dir.as_path(), *cap));
        options.scratch_pool = self.scratch_pool.as_ref().map(|(dir, cap)| (dir.as_path(), *cap));
        options.device_pool_directory = self.device_pool_directory.as_deref();
        options.projection_pool_limit = self.projection_pool_limit;
        options.kv = self.kv;
        options.host_bytes = Some(self.host);
        if let Some((directory, reserved_bytes)) = &self.host_pool {
            let priority = if options.worker_original_body || options.worker_evaluation_body {
                HostPriority::Panel
            } else if options.worker_retained_original {
                HostPriority::Ongoing
            } else {
                HostPriority::New
            };
            options.host_pool = Some(directory);
            options.host_admission = Some(SharedHostAdmission { priority, reserved_bytes: *reserved_bytes });
        }
        options.projection_cache = self.cache;
        options.metal_bytes = self.device;
        options.prefill_batch = Some(self.batch);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CPU: &str = "schema = 1\nbackend = 'auto'\nhost_budget_mib = 4096\nweight_budget_mib = 64\n";

    #[test]
    fn budgets_are_exact_and_malformed_resource_policies_are_refused() {
        let c = RuntimeConfig::parse(CPU).unwrap();
        assert_eq!((c.backend, c.host.get(), c.weight, c.kv), ("auto", 4u64 << 30, 64 << 20, None));
        for extra in [
            "schema = 1",
            "unknown_key = 1",
            "device_pool_directory = 'gpu0'",
            "metal_shared_weights = true",
            "kv_host_budget_mib = 4",
            "kv_ssd_spill = true",
            "prefill_chunk_positions = 2",
            "prefill_chunk_positions = 0",
        ] {
            assert!(RuntimeConfig::parse(&format!("{CPU}{extra}")).is_err(), "{extra}");
        }
        assert!(RuntimeConfig::parse(&format!("{CPU}device_budget_mib = 1")).is_ok());
        assert!(RuntimeConfig::parse(&format!("{}device_budget_mib = 1", CPU.replace("'auto'", "'cpu'"))).is_err());
        let shared = format!("{}device_budget_mib = 8\nmetal_shared_weights = true", CPU.replace("'auto'", "'metal-gqa'"));
        let mut options = RunOptions::default();
        let config = RuntimeConfig::parse(&shared).unwrap();
        config.configure_run(&mut options).unwrap();
        assert!(options.metal_shared_weights);
        for host in ["0", "-1", "32", "9223372036854775807"] {
            assert!(RuntimeConfig::parse(&CPU.replace("4096", host)).is_err(), "{host}");
        }
    }

    #[test]
    fn scalar_cpu_policy_selects_reference_execution_for_miner_and_panel() {
        let source = CPU.replace("'auto'", "'scalar-cpu'");
        let config = RuntimeConfig::parse(&source).unwrap();
        assert_eq!(config.backend, "cpu");
        for miner in [true, false] {
            let mut options = RunOptions { worker_retained_original: miner, worker_original_body: !miner, ..Default::default() };
            config.configure_run(&mut options).unwrap();
            assert!(options.scalar_cpu);
            assert!(!options.gpu_required);
        }
        assert!(RuntimeConfig::parse(&format!("{source}device_budget_mib = 1")).is_err());
    }

    #[test]
    fn scratch_and_retained_quotas_resolve_independent_paths_and_capacities() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config");
        let source =
            format!("{CPU}[scratch_pool]\ndirectory='quota'\ncapacity_mib=1\n[retained_pool]\ndirectory='archive'\ncapacity_mib=32");
        fs::write(&path, &source).unwrap();
        let cfg = RuntimeConfig::open(&path).unwrap();
        let mut options = RunOptions::default();
        cfg.configure_run(&mut options).unwrap();
        let (scratch, size) = options.scratch_pool.unwrap();
        assert_eq!(scratch, dir.path().join("quota"));
        assert_eq!(size.get(), 1 << 20);
        let (retained, size) = options.retained_pool.unwrap();
        assert_eq!(retained, dir.path().join("archive"));
        assert_eq!(size.get(), 32 << 20);
        for invalid in [source.replace("quota", ""), source.replace("capacity_mib=32", "capacity_mib=0")] {
            assert!(RuntimeConfig::parse(&invalid).is_err());
        }
    }

    #[test]
    fn discrete_pool_directory_follows_operator_config_and_requires_a_capacity() {
        let source = include_str!("../../../../../docs/design/palw/tir/examples/pgm1-discrete-runtime.toml");
        let source = format!("{source}\ndevice_pool_directory = 'gpu0'\n");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("runtime.toml");
        fs::write(&path, &source).unwrap();
        let config = RuntimeConfig::open(&path).unwrap();
        let mut options = RunOptions::default();
        config.configure_run(&mut options).unwrap();
        assert_eq!(options.device_pool_directory.unwrap(), dir.path().join("gpu0"));
        assert!(RuntimeConfig::parse(&source.replace("device_budget_mib = 128", "")).is_err());
    }

    #[test]
    fn bound_workers_use_role_reserves_from_the_same_local_policy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("runtime.toml");
        let source =
            format!("{CPU}[host_pool]\ndirectory='ledger'\nongoing_reserve_mib=128\npanel_reserve_mib=256\ncourt_reserve_mib=512");
        fs::write(&path, &source).unwrap();
        let cfg = RuntimeConfig::open(&path).unwrap();
        for (producer, verifier, evaluation, priority, mib) in [
            (false, false, false, HostPriority::New, 3200u64),
            (true, false, false, HostPriority::Ongoing, 3328),
            (false, true, false, HostPriority::Panel, 3584),
            (false, false, true, HostPriority::Panel, 3584),
        ] {
            let mut opts = RunOptions { worker_retained_original: producer, worker_original_body: verifier,
                worker_evaluation_body: evaluation, ..Default::default() };
            cfg.configure_run(&mut opts).unwrap();
            assert_eq!(cfg.host_ceiling(priority), mib << 20);
            assert_eq!(opts.host_pool.unwrap(), dir.path().join("ledger"));
            let policy = opts.host_admission.unwrap();
            assert_eq!(policy.priority, priority);
            assert_eq!(policy.reserved_bytes, [128 << 20, 256 << 20, 512 << 20]);
        }
        assert_eq!(cfg.host_ceiling(HostPriority::Court), 4096 << 20);
        let mut duplicate = RunOptions { host_pool: Some(dir.path()), ..Default::default() };
        assert!(cfg.configure_run(&mut duplicate).is_err());
        for invalid in [source.replace("512", "4096"), source.replace("ledger", ""), source.replace("panel_reserve", "other_reserve")]
        {
            assert!(RuntimeConfig::parse(&invalid).is_err());
        }
    }

    #[test]
    fn an_allowance_alone_does_not_promote_auto_to_gpu() {
        let config = RuntimeConfig::parse(&format!("{CPU}device_budget_mib = 1")).unwrap();
        let metal =
            misaka_palw_sdk::lineages::tir::select_budgeted_standalone_backend(config.backend, Some(config.host), config.device)
                .unwrap();
        assert!(!metal);
    }

    #[test]
    fn sample_config_and_job_options_share_one_run() {
        let c = RuntimeConfig::parse(include_str!("../../../../../docs/design/palw/tir/examples/pgm1-runtime.toml")).unwrap();
        let flags = ["--timeout-ms".to_owned(), "1000".to_owned()];
        let mut options = RunOptions::parse(&flags).unwrap();
        c.configure_run(&mut options).unwrap();
        assert_eq!(options.timeout_ms, Some(1000));
        assert_eq!(options.kv, Some((1 << 20, 2 << 20)));
        assert_eq!(options.metal_bytes, Some(1 << 20));
        assert!(c.configure_run(&mut options).is_err());
    }
}
