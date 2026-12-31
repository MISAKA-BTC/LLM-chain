//! Process-local historical time for real isolated native integration. This
//! never constructs a block, changes DAA, skips work, or advances a deadline.
//! The controller must wait for every peer before requesting another slot.
use super::{PrivateProtectedClaimProfileV3, validate_private_probe};
use crate::args::Args;
use kaspa_consensus_core::{config::Config, palw_heartbeat_v1::HEARTBEAT_RECOVERY_INTERVAL_MS};
use std::{
    fs,
    io::Read,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

// Each node has one heartbeat worker. A retained notification also covers a
// command that arrives between reading the consensus slot and entering its wait.
pub(crate) static HEARTBEAT_CLOCK_CHANGED: tokio::sync::Notify = tokio::sync::Notify::const_new();

// This weak registry is only the already-validated, process-local clock scope.
// It is not persistent state and cannot be initialized by a runtime JSON root.
// The guard below owns the controller until shutdown; startup shares its lock
// with command polling so both paths can only advance one process clock.
static NATIVE_CLOCK: std::sync::Mutex<Option<std::sync::Weak<NativeClockControlV1>>> = std::sync::Mutex::new(None);

#[derive(Clone, Copy, PartialEq, Eq)]
struct ClockIdentityV1 {
    genesis: kaspa_consensus_core::Hash64,
    consensus_params: kaspa_hashes::Hash,
    consensus_schedule: kaspa_hashes::Hash,
}
struct NativeClockControlV1 {
    identity: ClockIdentityV1,
    genesis_ms: u64,
    initial_command_ms: u64,
    accelerated_origin: Option<u64>,
    mutation: std::sync::Mutex<()>,
}

fn clock_upper_bound_v1(now: u64, accelerated_origin: Option<u64>) -> u64 {
    accelerated_origin.map_or(now, |origin| origin.saturating_add(now.saturating_sub(origin).saturating_mul(100)))
}
fn checked_native_resume_target_v1(
    initial_command_ms: u64,
    accepted_native_ms: u64,
    genesis_ms: u64,
    upper_bound: u64,
) -> Result<u64, String> {
    let target = initial_command_ms.max(accepted_native_ms);
    if accepted_native_ms < genesis_ms || target < genesis_ms || target > upper_bound {
        return Err("accepted native clock is outside this isolated process's original time bound".into());
    }
    Ok(target)
}
fn active_native_control_v1() -> Result<Option<Arc<NativeClockControlV1>>, String> {
    let control = NATIVE_CLOCK.lock().map_err(|_| "private clock registry is poisoned")?.as_ref().and_then(std::sync::Weak::upgrade);
    if kaspa_core::time::test_clock::active() != control.is_some() {
        return Err("isolated process clock is not owned by its validated private clock guard".into());
    }
    Ok(control)
}
pub(super) fn native_resume_armed_v1() -> Result<bool, String> {
    Ok(active_native_control_v1()?.is_some())
}

pub(super) struct NativeClockResumeV1 {
    control: Arc<NativeClockControlV1>,
    target_ms: u64,
}
pub(super) fn prepare_native_resume_v1(
    witness: &super::native_startup_v1::NativeStartupWitnessV1,
) -> Result<Option<NativeClockResumeV1>, String> {
    let Some(control) = active_native_control_v1()? else {
        return Ok(None);
    };
    let identity = ClockIdentityV1 {
        genesis: witness.genesis(),
        consensus_params: witness.consensus_params(),
        consensus_schedule: witness.consensus_schedule(),
    };
    if control.identity != identity {
        return Err("native startup witness differs from the private clock's exact profile identity".into());
    }
    let target_ms = checked_native_resume_target_v1(
        control.initial_command_ms,
        witness.clock_floor_ms(),
        control.genesis_ms,
        clock_upper_bound_v1(real_now(), control.accelerated_origin),
    )?;
    Ok(Some(NativeClockResumeV1 { control, target_ms }))
}
impl NativeClockResumeV1 {
    pub(super) fn apply(self) -> Result<(), String> {
        let _serial = self.control.mutation.lock().map_err(|_| "private clock mutation lock is poisoned")?;
        let live = active_native_control_v1()?.ok_or("private clock guard ended before native startup")?;
        if !Arc::ptr_eq(&live, &self.control) {
            return Err("private clock guard changed before native startup".into());
        }
        // Recheck the existing bound before changing process time. Wall-clock
        // rollback cannot silently enlarge it; ordinary elapsed time is kept.
        if self.target_ms > clock_upper_bound_v1(real_now(), self.control.accelerated_origin) {
            return Err("native startup clock now exceeds its original isolated time bound".into());
        }
        kaspa_core::time::test_clock::advance_to(self.target_ms);
        HEARTBEAT_CLOCK_CHANGED.notify_one();
        Ok(())
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ClockCommand {
    version: u16,
    genesis: String,
    timestamp_ms: u64,
}

fn read_command(path: &Path, genesis: &str, genesis_ms: u64, last: Option<u64>, real_now: u64) -> Result<u64, String> {
    if !path.is_absolute() || !fs::symlink_metadata(path).map_err(|e| e.to_string())?.file_type().is_file() {
        return Err("historical clock requires an absolute regular file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path).map_err(|e| e.to_string())?.take(1025).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() > 1024 {
        return Err("historical clock command exceeds 1024 bytes".into());
    }
    let command: ClockCommand = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if command.version != 1 || command.genesis != genesis || !(genesis_ms..=real_now).contains(&command.timestamp_ms) {
        return Err("historical clock must name this genesis and a time within the allowed observation window".into());
    }
    if last.is_some_and(|prior| command.timestamp_ms < prior || command.timestamp_ms - prior > HEARTBEAT_RECOVERY_INTERVAL_MS) {
        return Err("historical clock update moved backwards or skipped more than one heartbeat interval".into());
    }
    Ok(command.timestamp_ms)
}

fn real_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).expect("clock after UNIX epoch").as_millis() as u64
}

/// Keeping this guard alive holds only this process's clock offset. Monotonic
/// timeouts and the host clock remain real. Invalid updates leave the last
/// offset in place and report refusal; they cannot advance chain observation.
pub struct PrivateHistoricalClockV1 {
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
    _clock: kaspa_core::time::test_clock::ClockGuard,
    _native_control: Arc<NativeClockControlV1>,
}

impl PrivateHistoricalClockV1 {
    pub fn start(args: &Args, config: &Config, path: &Path) -> Result<Self, String> {
        // Both checks precede clock activation: no caller can use this helper
        // on public genesis, an override, a PoW-skipping node or remote peers.
        validate_private_probe(args, config)?;
        // validate_private_probe reconstructs the TB1 profile from the salt
        // and both genesis commitments and compares the full consensus ID.
        if config.params.private_tb1_bootstrap_plan().zip(config.params.private_tb1_panel_policy()).is_none() {
            PrivateProtectedClaimProfileV3::of_params(&config.params)?
                .ok_or("historical clock requires protected-v3 or a TB1 profile")?
                .check_config_v3(config)?;
        }
        Self::start_clock(config, path, None)
    }

    /// Only the manifest-authenticated private node can pair this clock with its owned loopback DB.
    /// The persisted wall origin lets all peers resume the same bounded time range on restart.
    pub fn start_paid_devnet(args: &Args, config: &Config, path: &Path, origin_ms: u64) -> Result<Self, String> {
        if !config.params.is_paid_devnet()
            || !args.paid_devnet_manifest_selected
            || origin_ms < config.params.genesis.timestamp
            || origin_ms > real_now()
        {
            return Err("invalid paid Devnet clock identity or wall origin".into());
        }
        super::prepare_private_integration_probe(args, config)?;
        Self::start_clock(config, path, Some(origin_ms))
    }

    fn start_clock(config: &Config, path: &Path, accelerated_origin: Option<u64>) -> Result<Self, String> {
        let upper_bound = move || {
            let wall = real_now();
            clock_upper_bound_v1(wall, accelerated_origin)
        };
        if std::env::var("KASPA_TEST_CLOCK_ISOLATED").as_deref() != Ok("1") || kaspa_core::time::test_clock::active() {
            return Err("historical clock requires an exclusive isolated process scope".into());
        }
        let genesis = config.params.genesis.hash.to_string();
        let genesis_ms = config.params.genesis.timestamp;
        let initial = read_command(path, &genesis, genesis_ms, None, upper_bound())?;
        let clock = kaspa_core::time::test_clock::start_at(initial);
        let native_control = Arc::new(NativeClockControlV1 {
            identity: ClockIdentityV1 {
                genesis: config.params.genesis.hash,
                consensus_params: config.params.consensus_params_id(),
                consensus_schedule: config.params.consensus_schedule_id(),
            },
            genesis_ms,
            initial_command_ms: initial,
            accelerated_origin,
            mutation: std::sync::Mutex::new(()),
        });
        *NATIVE_CLOCK.lock().map_err(|_| "private clock registry is poisoned")? = Some(Arc::downgrade(&native_control));
        let thread_native_control = native_control.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let path = path.to_owned();
        let worker = thread::Builder::new()
            .name("private-historical-clock".into())
            .spawn(move || {
                let mut last = initial;
                let mut last_error = None;
                while !thread_stop.load(Ordering::SeqCst) {
                    match read_command(&path, &genesis, genesis_ms, Some(last), upper_bound()) {
                        Ok(next) => {
                            if next != last {
                                let Ok(_serial) = thread_native_control.mutation.lock() else {
                                    eprintln!("[private-historical-clock] mutation lock is poisoned");
                                    break;
                                };
                                kaspa_core::time::test_clock::advance_to(next);
                                HEARTBEAT_CLOCK_CHANGED.notify_one();
                                let acknowledgement = format!(
                                    "[private-historical-clock] requested_ms={next} observed_ms={}\n",
                                    kaspa_core::time::unix_now()
                                );
                                // Format the complete record before writing to the shared log.
                                eprint!("{acknowledgement}");
                                last = next;
                            }
                            last_error = None;
                        }
                        Err(error) => {
                            if last_error.as_ref() != Some(&error) {
                                eprintln!("[private-historical-clock] update refused: {error}");
                                last_error = Some(error);
                            }
                        }
                    }
                    // The isolated controller waits for all four acknowledgements before the next slot.
                    thread::sleep(Duration::from_millis(25));
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { stop, worker: Some(worker), _clock: clock, _native_control: native_control })
    }
}

impl Drop for PrivateHistoricalClockV1 {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_keep_genesis_time_bounds_and_single_slot_progression() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("clock.json");
        let genesis = "b9".repeat(64);
        let start = 1_000_000;
        let real = start + 10 * HEARTBEAT_RECOVERY_INTERVAL_MS;
        let write = |id: &str, at| {
            fs::write(&path, serde_json::to_vec(&serde_json::json!({"version": 1, "genesis": id, "timestampMs": at})).unwrap())
                .unwrap();
        };
        for (id, at, last, accepted) in [
            (genesis.as_str(), start, None, true),
            (genesis.as_str(), start + HEARTBEAT_RECOVERY_INTERVAL_MS, Some(start), true),
            (genesis.as_str(), start, Some(start), true),
            (genesis.as_str(), start, Some(start + 1), false),
            (genesis.as_str(), start + HEARTBEAT_RECOVERY_INTERVAL_MS + 1, Some(start), false),
            (genesis.as_str(), start - 1, None, false),
            (genesis.as_str(), real + 1, None, false),
            ("another-genesis", start, None, false),
        ] {
            write(id, at);
            assert_eq!(read_command(&path, &genesis, start, last, real).is_ok(), accepted, "{id} {at} {last:?}");
        }
        fs::write(&path, vec![b' '; 1025]).unwrap();
        assert!(read_command(&path, &genesis, start, None, real).is_err());
        fs::write(&path, b"{\"version\":1").unwrap();
        assert!(read_command(&path, &genesis, start, None, real).is_err());
    }
}

#[cfg(test)]
mod native_resume_tests {
    use super::*;

    #[test]
    fn cold_restart_uses_the_retained_accepted_clock_without_rewriting_static_command() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("clock.json");
        let genesis = "native-genesis";
        let initial = 1_700_000_000_000u64;
        let accepted_after_six_hours = initial + 6 * 60 * 60 * 1000;
        let real = initial + 6 * 60 * 1000;
        let bytes = serde_json::to_vec(&serde_json::json!({
            "version": 1, "genesis": genesis, "timestampMs": initial
        }))
        .unwrap();
        fs::write(&path, &bytes).unwrap();
        let bound = clock_upper_bound_v1(real, Some(initial));
        // A cold process reads exactly the same original command on each run.
        for _restart in 0..2 {
            let command = read_command(&path, genesis, initial, None, bound).unwrap();
            assert_eq!(command, initial);
            let resumed = checked_native_resume_target_v1(command, accepted_after_six_hours, initial, bound).unwrap();
            assert_eq!(resumed, accepted_after_six_hours);
            // Polling still compares commands to the prior command, never to
            // the newer native floor: the unchanged static command is valid.
            assert_eq!(read_command(&path, genesis, initial, Some(command), bound).unwrap(), initial);
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
    }

    #[test]
    fn native_resume_does_not_create_a_time_bound_or_lower_a_later_command() {
        let genesis = 1_700_000_000_000u64;
        let bound = genesis + 60_000;
        assert!(checked_native_resume_target_v1(genesis, bound + 1, genesis, bound).is_err());
        assert!(checked_native_resume_target_v1(genesis, genesis - 1, genesis, bound).is_err());
        assert_eq!(checked_native_resume_target_v1(genesis + 40_000, genesis + 20_000, genesis, bound).unwrap(), genesis + 40_000);
        assert_eq!(clock_upper_bound_v1(genesis + 600, Some(genesis)), genesis + 60_000);
        assert_eq!(clock_upper_bound_v1(genesis + 600, None), genesis + 600);
    }
}
