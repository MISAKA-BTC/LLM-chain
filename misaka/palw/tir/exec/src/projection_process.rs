//! Local, versioned projection-tile transport. No chain or artifact identifiers cross it.
use crate::kernels::matmul::{GpuProjectionKernel, ProjectionKernel};
use misaka_palw_tir::{TirError, TirErrorKind, TirResult};
use std::{
    io::{self, Read, Write},
    num::{NonZeroU64, NonZeroUsize},
    path::{Path, PathBuf},
    sync::Mutex,
};
#[cfg(unix)]
use std::{
    os::{fd::OwnedFd, unix::net::UnixStream},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

const READY: &[u8; 8] = b"PGMPRJ01";
/// Startup prefix sent after the cooperating device lease is held.
pub const DEVICE_LEASE_HELD: &[u8; 8] = b"PGMPRJDL";
const START_FAILED: &[u8; 8] = b"PGMPRJER";
mod device_info;
pub use device_info::{INFO_ENV, LIMITS_ENV, WorkerAdapterLimits, WorkerDeviceInfo};
pub const TIMING_ENV: &str = "MISAKA_TIR_PROJECTION_TIMING_V1";
pub const REUSE_ENV: &str = "MISAKA_TIR_PROJECTION_REUSE_V1";
const REUSE_READY: &[u8; 8] = b"PGMPRJA1";
const REPEAT_ACTIVATION: u32 = 1 << 31;
const TIMED_READY: &[u8; 8] = b"PGMPRJT1";
pub const SAMPLE_INTERVAL: u64 = 64;
const MAX_TILE: usize = 8 << 20;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid projection tile frame")
}

fn tile_limit(n: NonZeroUsize) -> io::Result<usize> {
    if n.get() > MAX_TILE {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "projection weight tile exceeds 8388608 bytes"));
    }
    Ok(n.get())
}

/// Conservative worker workspace, covering packed weights, widened activations,
/// outputs, upload/readback buffers and the fixed startup probes.
pub fn worker_workspace_bytes(limit: NonZeroUsize) -> io::Result<u64> {
    u64::try_from(limit.get())
        .ok()
        .and_then(|w| w.checked_mul(64))
        .and_then(|n| n.checked_add(1 << 20))
        .ok_or_else(|| io::Error::other("wgpu projection workspace overflow"))
}

/// Host and UMA tile allowance, including request and reply buffers on both sides.
pub fn workspace_bytes(limit: NonZeroUsize) -> io::Result<u64> {
    let tile = tile_limit(limit)? as u64;
    Ok(worker_workspace_bytes(limit)? + 32 * tile)
}

// i8 and u8 have the same layout and every byte is valid for both types.
fn signed_bytes(data: &[i8]) -> &[u8] {
    // SAFETY: the borrow and length are preserved and both element types have identical layout.
    unsafe { std::slice::from_raw_parts(data.as_ptr().cast(), data.len()) }
}
fn signed_bytes_mut(data: &mut [i8]) -> &mut [u8] {
    // SAFETY: the borrow and length are preserved and both element types have identical layout.
    unsafe { std::slice::from_raw_parts_mut(data.as_mut_ptr().cast(), data.len()) }
}

/// Borrow the native i16 bytes when their representation matches the wire.
#[cfg(unix)]
fn activation_bytes(values: &[i16]) -> std::borrow::Cow<'_, [u8]> {
    #[cfg(target_endian = "little")]
    {
        // SAFETY: i16 has no padding, u8 accepts every bit pattern, and the
        // immutable slice borrows exactly the initialized input storage.
        let bytes = unsafe { std::slice::from_raw_parts(values.as_ptr().cast::<u8>(), std::mem::size_of_val(values)) };
        std::borrow::Cow::Borrowed(bytes)
    }
    #[cfg(target_endian = "big")]
    std::borrow::Cow::Owned(values.iter().flat_map(|v| v.to_le_bytes()).collect())
}

// Keep transport buffers inside the negotiated tile bound as frame shapes change.
fn resize_frame<T: Copy + Default>(buffer: &mut Vec<T>, len: usize) -> io::Result<()> {
    buffer.try_reserve_exact(len.saturating_sub(buffer.len())).map_err(io::Error::other)?;
    buffer.resize(len, T::default());
    Ok(())
}

fn read_activation(reader: &mut impl Read, values: &mut [i16]) -> io::Result<()> {
    // SAFETY: the exclusive byte borrow covers this initialized allocation.
    // Every two-byte pattern is valid for i16, including on a partial read.
    let bytes = unsafe { std::slice::from_raw_parts_mut(values.as_mut_ptr().cast::<u8>(), std::mem::size_of_val(values)) };
    reader.read_exact(bytes)?;
    #[cfg(target_endian = "big")]
    for v in values {
        *v = i16::from_le(*v);
    }
    Ok(())
}

/// Report device initialization or budget refusal on the same bounded startup channel.
pub fn startup_refusal(writer: &mut impl Write, reason: &str) -> io::Result<()> {
    writer.write_all(START_FAILED)?;
    device_info::write_text(writer, reason)?;
    writer.flush()
}

pub fn serve(
    kernel: &dyn GpuProjectionKernel,
    limit: NonZeroUsize,
    reader: &mut impl Read,
    writer: &mut impl Write,
) -> io::Result<()> {
    serve_with_info(kernel, limit, None, reader, writer)
}

pub fn serve_with_info(
    kernel: &dyn GpuProjectionKernel,
    limit: NonZeroUsize,
    info: Option<&WorkerDeviceInfo>,
    reader: &mut impl Read,
    writer: &mut impl Write,
) -> io::Result<()> {
    serve_observed(kernel, limit, info, false, reader, writer)
}

pub fn serve_observed(
    kernel: &dyn GpuProjectionKernel,
    limit: NonZeroUsize,
    info: Option<&WorkerDeviceInfo>,
    timing: bool,
    reader: &mut impl Read,
    writer: &mut impl Write,
) -> io::Result<()> {
    serve_tiles(kernel, limit, info, timing, false, reader, writer)
}

/// Negotiated local protocol extensions. Reuse requires the timed metadata handshake.
pub fn serve_tiles(
    kernel: &dyn GpuProjectionKernel,
    limit: NonZeroUsize,
    info: Option<&WorkerDeviceInfo>,
    timing: bool,
    reuse: bool,
    reader: &mut impl Read,
    writer: &mut impl Write,
) -> io::Result<()> {
    let timing = info.is_some() && timing;
    let reuse = timing && reuse;
    let cap = tile_limit(limit)?;
    if let Err(reason) = kernel.check_ready() {
        startup_refusal(writer, &reason)?;
        return Err(io::Error::other(reason));
    }
    if let Some(info) = info {
        writer.write_all(if reuse {
            REUSE_READY
        } else if timing {
            TIMED_READY
        } else {
            device_info::INFO_READY
        })?;
        info.write(writer)?;
    } else {
        writer.write_all(READY)?;
    }
    writer.flush()?;
    let mut requests = 0u64;
    let mut weights = Vec::new();
    let mut activation = Vec::new();
    let mut output = Vec::new();
    loop {
        let mut header = [0; 8];
        if reader.read(&mut header[..1])? == 0 {
            return Ok(());
        }
        reader.read_exact(&mut header[1..])?;
        let width = u32::from_le_bytes(header[..4].try_into().unwrap());
        let repeated = width & REPEAT_ACTIVATION != 0;
        let k = (width & !REPEAT_ACTIVATION) as usize;
        if repeated && (!reuse || k != activation.len()) {
            return Err(invalid());
        }
        let rows = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
        let bytes = k.checked_mul(rows).filter(|n| *n > 0 && *n <= cap).ok_or_else(invalid)?;
        resize_frame(&mut weights, bytes)?;
        reader.read_exact(signed_bytes_mut(&mut weights))?;
        if !repeated {
            resize_frame(&mut activation, k)?;
            read_activation(reader, &mut activation)?;
        }
        output.clear();
        resize_frame(&mut output, rows)?;
        let (calls, sample_ns) = if timing && requests.is_multiple_of(SAMPLE_INTERVAL) {
            kernel.project_sample(&weights, &activation, &mut output, &|| Ok(()))
        } else {
            kernel.project(&weights, &activation, &mut output, &|| Ok(())).map(|calls| (calls, None))
        }
        .map_err(io::Error::other)?;
        requests = requests.wrapping_add(1);
        writer.write_all(&calls.to_le_bytes())?;
        if timing {
            writer.write_all(&sample_ns.unwrap_or(0).to_le_bytes())?;
        }
        if calls != 0 {
            #[cfg(target_endian = "big")]
            for value in &mut output {
                *value = value.to_le();
            }
            // SAFETY: initialized i64 rows have no padding and are in wire order.
            let encoded =
                unsafe { std::slice::from_raw_parts(output.as_ptr().cast::<u8>(), std::mem::size_of_val(output.as_slice())) };
            writer.write_all(encoded)?;
        }
        writer.flush()?;
    }
}

#[cfg(unix)]
#[derive(Default)]
struct WireBytes {
    sent: u64,
    received: u64,
}

#[cfg(unix)]
struct ControlledSocket<'a> {
    socket: &'a mut UnixStream,
    bytes: &'a mut WireBytes,
    check: &'a dyn Fn() -> TirResult<()>,
}

#[cfg(unix)]
fn transfer(check: &dyn Fn() -> TirResult<()>, mut operation: impl FnMut() -> io::Result<usize>) -> io::Result<usize> {
    let start = Instant::now();
    loop {
        check().map_err(io::Error::other)?;
        match operation() {
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) => {
                if start.elapsed() >= Duration::from_secs(30) {
                    return Err(io::Error::new(io::ErrorKind::TimedOut, "projection helper stopped responding"));
                }
            }
            result => return result,
        }
    }
}

#[cfg(unix)]
impl Read for ControlledSocket<'_> {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        let n = transfer(self.check, || self.socket.read(data))?;
        self.bytes.received += n as u64;
        Ok(n)
    }
}

#[cfg(unix)]
impl Write for ControlledSocket<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let n = transfer(self.check, || self.socket.write(data))?;
        self.bytes.sent += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.socket.flush()
    }
}

#[cfg(unix)]
fn transfer_error(error: io::Error) -> TirError {
    if let Some(control) = error.get_ref().and_then(|e| e.downcast_ref::<TirError>()) {
        return control.clone();
    }
    TirError::new(TirErrorKind::Missing, format!("projection helper: {error}"))
}

#[cfg(unix)]
struct TileObservation {
    width: usize,
    rows: usize,
    round_trip: Duration,
}

/// Estimate how many complete rows fit in half the remaining time. The round
/// trip includes transfer and queueing. No estimate is an upper bound on a driver.
#[cfg(unix)]
fn deadline_rows(maximum: usize, width: usize, remaining: Duration, previous: Option<&TileObservation>) -> usize {
    let Some(tile) = previous.filter(|tile| tile.width == width) else { return 1 };
    let rows = remaining.as_nanos().saturating_mul(tile.rows as u128) / (2 * tile.round_trip.as_nanos().max(1));
    rows.clamp(1, maximum as u128) as usize
}

#[cfg(all(unix, test))]
#[test]
fn deadline_tiles_keep_whole_rows_and_measure_each_new_width() {
    let measured = TileObservation { width: 128, rows: 16, round_trip: Duration::from_millis(8) };
    let rows = |ms, width| deadline_rows(64, width, Duration::from_millis(ms), Some(&measured));
    assert_eq!(rows(6, 128), 6);
    assert_eq!(rows(0, 128), 1);
    assert_eq!(rows(200, 128), 64);
    assert_eq!(rows(200, 129), 1);
    assert_eq!(deadline_rows(64, 128, Duration::MAX, None), 1);
}

#[cfg(unix)]
struct Connection {
    child: Child,
    socket: UnixStream,
    timing: bool,
    prior_activation: Option<Vec<u8>>,
    reply: Vec<u8>,
    previous_tile: Option<TileObservation>,
}

#[cfg(unix)]
impl Connection {
    fn start(
        path: &Path,
        cap: NonZeroUsize,
        pool_limit: Option<NonZeroU64>,
        pool_directory: Option<&Path>,
        check: &dyn Fn() -> TirResult<()>,
    ) -> io::Result<(Self, Option<(WorkerDeviceInfo, Option<WorkerAdapterLimits>)>)> {
        let (socket, remote) = UnixStream::pair()?;
        let timeout = Some(Duration::from_millis(50));
        socket.set_read_timeout(timeout)?;
        socket.set_write_timeout(timeout)?;
        let mut command = Command::new(path);
        command.args(["--projection-v1", &cap.to_string()]);
        if let Some(directory) = pool_directory {
            let capacity = pool_limit.ok_or_else(|| io::Error::other("shared device pool requires a capacity"))?;
            command.arg("--shared-device-pool").arg(directory).arg(capacity.to_string());
        }
        let pool_limit = if let Some(job) = pool_limit {
            let pool_env = "MISAKA_TIR_GPU_POOL_BYTES";
            let limit = match std::env::var_os(pool_env) {
                Some(value) => value
                    .to_str()
                    .and_then(|v| v.parse::<NonZeroU64>().ok())
                    .ok_or_else(|| io::Error::other("invalid inherited GPU pool limit"))?
                    .min(job),
                None => job,
            };
            command.env(pool_env, limit.to_string());
            Some(limit)
        } else {
            None
        };
        let child = command
            .env(INFO_ENV, "1")
            .env(LIMITS_ENV, "1")
            .env(TIMING_ENV, "1")
            .env(REUSE_ENV, "1")
            .stdin(Stdio::from(OwnedFd::from(remote.try_clone()?)))
            .stdout(Stdio::from(OwnedFd::from(remote)))
            .stderr(Stdio::null())
            .spawn()?;
        let mut connection = Self { child, socket, timing: false, prior_activation: None, reply: Vec::new(), previous_tile: None };
        let mut channel = ControlledSocket { socket: &mut connection.socket, bytes: &mut WireBytes::default(), check };
        let mut ready = [0; 8];
        channel.read_exact(&mut ready)?;
        if pool_directory.is_some() && &ready != START_FAILED {
            if &ready != DEVICE_LEASE_HELD {
                return Err(io::Error::other("worker did not confirm shared device reservation"));
            }
            channel.read_exact(&mut ready)?;
        }
        let limits = if &ready == device_info::LIMITS_FRAME {
            let limits = WorkerAdapterLimits::read(&mut channel)?;
            channel.read_exact(&mut ready)?;
            Some(limits)
        } else {
            None
        };
        if &ready == START_FAILED {
            let message = device_info::read_text(&mut channel)?;
            return Err(io::Error::other(format!("projection helper startup: {message}")));
        }
        if &ready == device_info::INFO_READY || &ready == TIMED_READY || &ready == REUSE_READY {
            connection.timing = &ready != device_info::INFO_READY;
            connection.prior_activation = (&ready == REUSE_READY).then(Vec::new);
            let info = WorkerDeviceInfo::read(&mut channel)?;
            if let Some(limit) = pool_limit {
                let required = worker_workspace_bytes(cap)?;
                if !info.separate_pool_bytes.is_some_and(|size| (required..=limit.get()).contains(&size)) {
                    return Err(io::Error::other("worker did not confirm sufficient capacity within the discrete GPU pool limit"));
                }
            }
            return Ok((connection, Some((info, limits))));
        }
        if &ready != READY || limits.is_some() {
            return Err(invalid());
        }
        if pool_limit.is_some() {
            return Err(io::Error::other("discrete GPU pool limit requires a worker with adapter reporting"));
        }
        Ok((connection, None))
    }

    fn tile(
        &mut self,
        weights: &[i8],
        x: &[u8],
        out: &mut [i64],
        bytes: &mut WireBytes,
        check: &dyn Fn() -> TirResult<()>,
    ) -> io::Result<(u64, u64, usize)> {
        let mut socket = ControlledSocket { socket: &mut self.socket, bytes, check };
        let repeated = self.prior_activation.as_deref() == Some(x);
        let width = (x.len() / 2) as u32 | if repeated { REPEAT_ACTIVATION } else { 0 };
        let mut header = [0; 8];
        header[..4].copy_from_slice(&width.to_le_bytes());
        header[4..].copy_from_slice(&(out.len() as u32).to_le_bytes());
        socket.write_all(&header)?;
        socket.write_all(signed_bytes(weights))?;
        if !repeated {
            socket.write_all(x)?;
        }
        let mut calls = [0; 8];
        socket.read_exact(&mut calls)?;
        let calls = u64::from_le_bytes(calls);
        if calls > out.len() as u64 {
            return Err(invalid());
        }
        let mut sample = [0; 8];
        if self.timing {
            socket.read_exact(&mut sample)?;
        }
        if calls > 0 {
            // A short reply must leave every caller-owned output row untouched.
            resize_frame(&mut self.reply, std::mem::size_of_val(out))?;
            socket.read_exact(&mut self.reply)?;
            for (dst, word) in out.iter_mut().zip(self.reply.chunks_exact(8)) {
                *dst = i64::from_le_bytes(word.try_into().unwrap());
            }
        }
        if !repeated && let Some(previous) = &mut self.prior_activation {
            previous.clear();
            previous.extend_from_slice(x);
        }
        Ok((calls, u64::from_le_bytes(sample), if repeated { x.len() } else { 0 }))
    }
}

#[cfg(unix)]
impl Drop for Connection {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Completed projection transactions, including work discarded after a position retry.
#[derive(Clone, Copy, Debug, Default)]
pub struct ProjectionTransfers {
    pub requests: u64,
    /// Dispatches acknowledged by complete replies, including abandoned positions.
    pub acknowledged_dispatches: u64,
    /// Tile exchanges that started but returned no complete reply.
    pub interrupted_requests: u64,
    /// Exchanges smaller than the available work and configured tile because of a deadline.
    pub deadline_limited_requests: u64,
    pub interrupted_request_bytes: u64,
    pub interrupted_reply_bytes: u64,
    pub last_tile_error_kind: Option<io::ErrorKind>,
    pub request_bytes: u64,
    pub activation_bytes_omitted: u64,
    pub reply_bytes: u64,
    pub elapsed_us: u64,
    pub slowest_us: u64,
    pub kernel_timing: SampledKernelTime,
}

/// Fixed-size histogram for elapsed GPU time of sampled single-dispatch passes.
#[derive(Clone, Copy, Debug)]
pub struct SampledKernelTime {
    pub samples: u64,
    pub total_ns: u64,
    pub max_ns: u64,
    buckets: [u64; 65],
}

impl Default for SampledKernelTime {
    fn default() -> Self {
        Self { samples: 0, total_ns: 0, max_ns: 0, buckets: [0; 65] }
    }
}

impl SampledKernelTime {
    fn record(&mut self, ns: u64) {
        self.samples += 1;
        self.total_ns = self.total_ns.saturating_add(ns);
        self.max_ns = self.max_ns.max(ns);
        let bucket = u64::BITS - ns.saturating_sub(1).leading_zeros();
        self.buckets[bucket as usize] += 1;
    }

    pub fn p95_upper_ns(&self) -> Option<u64> {
        if self.samples == 0 {
            return None;
        }
        let mut rank = self.samples - self.samples / 20;
        for (index, &count) in self.buckets.iter().enumerate() {
            if count >= rank {
                return Some(1u64.checked_shl(index as u32).unwrap_or(u64::MAX).min(self.max_ns));
            }
            rank -= count;
        }
        None
    }
}

/// Starts the local helper after QF1 admits the transfer workspace.
pub struct ProjectionProcess {
    path: PathBuf,
    cap: NonZeroUsize,
    pool_limit: Option<NonZeroU64>,
    pool_directory: Option<PathBuf>,
    active_jobs: Mutex<usize>,
    transfers: Mutex<ProjectionTransfers>,
    device_info: Mutex<Option<(WorkerDeviceInfo, Option<WorkerAdapterLimits>)>>,
    #[cfg(unix)]
    connection: Mutex<Option<Connection>>,
}

impl ProjectionProcess {
    #[cfg(unix)]
    fn connection_slot(&self, check: &dyn Fn() -> TirResult<()>) -> TirResult<std::sync::MutexGuard<'_, Option<Connection>>> {
        loop {
            check()?;
            match self.connection.try_lock() {
                Ok(slot) => return Ok(slot),
                Err(std::sync::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(10)),
                Err(std::sync::TryLockError::Poisoned(_)) => {
                    return Err(TirError::new(TirErrorKind::Missing, "projection connection poisoned"));
                }
            }
        }
    }

    /// Sample the current child without waiting for an in-flight projection. Holding
    /// its connection keeps its process identity from being reaped and reused.
    pub fn observe_worker<T>(&self, sample: impl FnOnce(u32) -> Option<T>) -> Option<T> {
        #[cfg(unix)]
        {
            let mut slot = self.connection.try_lock().ok()?;
            let child = &mut slot.as_mut()?.child;
            if child.try_wait().ok()?.is_some() {
                *slot = None;
                return None;
            }
            sample(child.id())
        }
        #[cfg(not(unix))]
        None
    }

    pub fn device_info(&self) -> Option<WorkerDeviceInfo> {
        self.device_info.lock().unwrap().as_ref().map(|(info, _)| info.clone())
    }

    /// Identity and optional limits from the same successful worker handshake.
    pub fn adapter_info(&self) -> Option<(WorkerDeviceInfo, Option<WorkerAdapterLimits>)> {
        self.device_info.lock().unwrap().clone()
    }

    pub fn transfers(&self) -> ProjectionTransfers {
        *self.transfers.lock().unwrap()
    }

    pub fn new(path: &Path, cap: NonZeroUsize) -> io::Result<Self> {
        Self::with_pool_limit(path, cap, None)
    }

    pub fn with_pool_limit(path: &Path, cap: NonZeroUsize, pool_limit: Option<NonZeroU64>) -> io::Result<Self> {
        Self::with_shared_pool(path, cap, pool_limit, None)
    }

    pub fn with_shared_pool(
        path: &Path,
        cap: NonZeroUsize,
        pool_limit: Option<NonZeroU64>,
        directory: Option<&Path>,
    ) -> io::Result<Self> {
        if directory.is_some() && pool_limit.is_none() {
            return Err(io::Error::other("shared device pool requires a capacity"));
        }
        #[cfg(not(unix))]
        return Err(io::Error::other("projection helper requires Unix sockets"));
        #[cfg(unix)]
        {
            tile_limit(cap)?;
            Ok(Self {
                path: path.to_owned(),
                cap,
                pool_limit,
                pool_directory: directory.map(Path::to_owned),
                active_jobs: Mutex::default(),
                transfers: Mutex::default(),
                device_info: Mutex::default(),
                connection: Mutex::new(None),
            })
        }
    }
}

struct WorkerJob<'a>(&'a ProjectionProcess);

impl Drop for WorkerJob<'_> {
    fn drop(&mut self) {
        let mut active = self.0.active_jobs.lock().unwrap();
        *active -= 1;
        #[cfg(unix)]
        if *active == 0 {
            // Keep the job count locked until the child's synchronous reap finishes.
            self.0.connection.lock().unwrap().take();
        }
    }
}

impl GpuProjectionKernel for ProjectionProcess {
    fn job_guard(&self) -> Option<Box<dyn Send + '_>> {
        *self.active_jobs.lock().unwrap() += 1;
        Some(Box::new(WorkerJob(self)))
    }

    fn project_before(
        &self,
        weights: &[i8],
        x: &[i16],
        out: &mut [i64],
        deadline: Option<std::time::Instant>,
        check: &dyn Fn() -> TirResult<()>,
    ) -> TirResult<u64> {
        self.project_tiles(weights, x, out, deadline, check)
    }

    fn host_workspace_bytes(&self) -> Result<u64, String> {
        // In-process provider (64W) plus encoded request/response and decoded
        // worker operands on both sides. Driver and compiler allocation is separate.
        workspace_bytes(self.cap).map_err(|e| e.to_string())
    }
    fn check_ready(&self) -> Result<(), String> {
        self.check_ready_controlled(&|| Ok(())).map_err(|error| error.msg)
    }

    fn check_ready_controlled(&self, check: &dyn Fn() -> TirResult<()>) -> TirResult<()> {
        #[cfg(unix)]
        {
            let mut slot = self.connection_slot(check)?;
            if let Some(connection) = slot.as_mut() {
                if connection.child.try_wait().map_err(transfer_error)?.is_none() {
                    return Ok(());
                }
                *slot = None;
            }
            *self.device_info.lock().unwrap() = None;
            let (connection, info) = Connection::start(&self.path, self.cap, self.pool_limit, self.pool_directory.as_deref(), check)
                .map_err(transfer_error)?;
            *self.device_info.lock().unwrap() = info;
            *slot = Some(connection);
            Ok(())
        }
        #[cfg(not(unix))]
        Err(TirError::new(TirErrorKind::Missing, "projection helper requires Unix sockets"))
    }
}

impl ProjectionKernel for ProjectionProcess {
    fn project(&self, weights: &[i8], x: &[i16], out: &mut [i64], check: &dyn Fn() -> TirResult<()>) -> TirResult<u64> {
        self.project_tiles(weights, x, out, None, check)
    }
}

impl ProjectionProcess {
    fn project_tiles(
        &self,
        weights: &[i8],
        x: &[i16],
        out: &mut [i64],
        deadline: Option<std::time::Instant>,
        check: &dyn Fn() -> TirResult<()>,
    ) -> TirResult<u64> {
        #[cfg(not(unix))]
        return Ok(0);
        #[cfg(unix)]
        {
            if x.is_empty() || x.len().checked_mul(out.len()) != Some(weights.len()) {
                return Err(TirError::new(TirErrorKind::Shape, "invalid projection geometry"));
            }
            let rows = self.cap.get() / x.len();
            if rows == 0 {
                return Ok(0);
            }
            let x_bytes = activation_bytes(x);
            let controlled = || {
                check()?;
                if deadline.is_some_and(|end| Instant::now() >= end) {
                    return Err(TirError::new(TirErrorKind::Operand, "QF1 execution deadline exceeded"));
                }
                Ok(())
            };
            let mut slot = self.connection_slot(&controlled)?;
            let connection = slot.as_mut().ok_or_else(|| TirError::new(TirErrorKind::Missing, "projection helper unavailable"))?;
            let mut total = 0;
            let mut first = 0;
            while first < out.len() {
                controlled()?;
                let start = Instant::now();
                let maximum = rows.min(out.len() - first);
                let count = deadline.map_or(maximum, |end| {
                    deadline_rows(maximum, x.len(), end.saturating_duration_since(start), connection.previous_tile.as_ref())
                });
                let end = first + count;
                let dst = &mut out[first..end];
                let w = &weights[first * x.len()..end * x.len()];
                let mut bytes = WireBytes::default();
                match connection.tile(w, &x_bytes, dst, &mut bytes, &controlled) {
                    Ok((calls, sample_ns, omitted)) => {
                        let round_trip = start.elapsed();
                        connection.previous_tile = Some(TileObservation { width: x.len(), rows: count, round_trip });
                        let elapsed = u64::try_from(round_trip.as_micros()).unwrap_or(u64::MAX);
                        let mut stats = self.transfers.lock().unwrap();
                        stats.deadline_limited_requests += u64::from(count < maximum);
                        stats.requests += 1;
                        stats.acknowledged_dispatches = stats.acknowledged_dispatches.saturating_add(calls);
                        stats.request_bytes += bytes.sent;
                        stats.activation_bytes_omitted += omitted as u64;
                        stats.reply_bytes += bytes.received;
                        if calls == 1 && sample_ns > 0 {
                            stats.kernel_timing.record(sample_ns);
                        }
                        stats.elapsed_us = stats.elapsed_us.saturating_add(elapsed);
                        stats.slowest_us = stats.slowest_us.max(elapsed);
                        if calls == 0 {
                            return Ok(0);
                        }
                        total += calls;
                        first = end;
                    }
                    Err(e) => {
                        {
                            let mut stats = self.transfers.lock().unwrap();
                            stats.interrupted_requests += 1;
                            stats.interrupted_request_bytes += bytes.sent;
                            stats.interrupted_reply_bytes += bytes.received;
                            stats.last_tile_error_kind = Some(e.kind());
                        }
                        *slot = None;
                        return Err(transfer_error(e));
                    }
                }
            }
            controlled()?;
            Ok(total)
        }
    }
}
