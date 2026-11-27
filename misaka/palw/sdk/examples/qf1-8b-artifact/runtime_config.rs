//! Standalone QF1 resource policy, shared by header planning and execution.
use super::{Result, RunOptions};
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
    weight_budget_mib: NonZeroU64,
    device_budget_mib: Option<NonZeroU64>,
    projection_cache_mib: Option<u64>,
    prefill_chunk_positions: Option<NonZeroU32>,
    #[serde(default)]
    kv_ssd_spill: bool,
    kv_host_budget_mib: Option<NonZeroU64>,
    kv_disk_budget_mib: Option<NonZeroU64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Backend {
    Auto,
    Cpu,
    Metal,
    MetalGqa,
    GpuRequired,
    WgpuProjections,
}

pub(super) struct RuntimeConfig {
    pub backend: &'static str,
    pub projection: Option<(PathBuf, NonZeroUsize)>,
    pub gpu_required: bool,
    pub metal_shared_weights: bool,
    pub host: NonZeroU64,
    pub weight: u64,
    pub device: Option<u64>,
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
            if helper.is_relative() { *helper = std::env::current_dir()?.join(&*helper); }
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
            Backend::Cpu | Backend::WgpuProjections => "cpu",
            Backend::Metal => "metal",
            Backend::MetalGqa | Backend::GpuRequired => "metal-gqa",
        };
        let projection = match (&cfg.backend, cfg.projection_helper, cfg.projection_tile_bytes) {
            (Backend::WgpuProjections, Some(path), Some(cap)) if !path.as_os_str().is_empty() => {
                misaka_palw_tir_exec::projection_process::workspace_bytes(cap)?;
                Some((path, cap))
            }
            (Backend::WgpuProjections, _, _) => return Err("wgpu-projections requires projection_helper and projection_tile_bytes".into()),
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
        Ok(Self {
            backend,
            projection,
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

    pub fn configure_run<'a>(&'a self, options: &mut RunOptions<'a>) -> Result<()> {
        if options.metal_shared_weights || options.gpu_required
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
        options.projection_helper = self.projection.as_ref().map(|(p, cap)| (p.as_path(), *cap));
        options.projection_pool_limit = self.projection_pool_limit;
        options.kv = self.kv;
        options.host_bytes = Some(self.host);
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
    fn an_allowance_alone_does_not_promote_auto_to_gpu() {
        let config = RuntimeConfig::parse(&format!("{CPU}device_budget_mib = 1")).unwrap();
        let metal = misaka_palw_sdk::lineages::tir::select_budgeted_standalone_backend(config.backend, Some(config.host), config.device)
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
