//! Counters at the client's TCP stream boundary, including protocol framing.
//! Socket statistics describe the owning TCP stack. They do not count
//! interface-layer bytes or establish wire throughput.
#[path = "tcp_socket_stats.rs"]
mod socket_stats;
use kaspa_consensus_core::Hash64;
use serde_json::{Value, json};
use std::{
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub(in crate::paid_submission) struct MeteredStream {
    socket: TcpStream,
    read: u64,
    written: u64,
}

impl Read for MeteredStream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let size = self.socket.read(buffer)?;
        self.read += size as u64;
        Ok(size)
    }
}

impl Write for MeteredStream {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let size = self.socket.write(buffer)?;
        self.written += size as u64;
        Ok(size)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.socket.flush()
    }
}

pub(in crate::paid_submission) fn observe<T>(
    operation: &str,
    genesis: Hash64,
    claim: Hash64,
    address: SocketAddr,
    configure: impl FnOnce(&TcpStream) -> io::Result<()>,
    exchange: impl FnOnce(&mut MeteredStream, &mut Option<Value>) -> io::Result<T>,
) -> io::Result<T> {
    let utc_ms = SystemTime::now().duration_since(UNIX_EPOCH).ok().map(|d| d.as_millis() as u64);
    let start = Instant::now();
    let mut local = None;
    let mut initial_receipt = None;
    let mut read = 0;
    let mut written = 0;
    let mut kernel_tcp = None;
    let result = TcpStream::connect_timeout(&address, Duration::from_secs(5)).and_then(|socket| {
        local = socket.local_addr().ok();
        let before = socket_stats::sample(&socket);
        let mut stream = MeteredStream { socket, read: 0, written: 0 };
        let result = configure(&stream.socket).and_then(|()| exchange(&mut stream, &mut initial_receipt));
        read = stream.read;
        written = stream.written;
        let after = socket_stats::sample(&stream.socket);
        if let Some((source, _)) = after.as_ref().or(before.as_ref()) {
            let delta = before.as_ref().zip(after.as_ref()).map(|((_, start), (_, end))| end.delta(start));
            kernel_tcp = Some(json!({
                "source":source, "scope":"own-socket-only",
                "before":before.as_ref().map(|(_, counters)| counters),
                "after":after.as_ref().map(|(_, counters)| counters),
                "delta":delta,
            }));
        }
        result
    });
    let event = json!({
        "event":"paid-archive-tcp-attempt-v1", "operation":operation, "genesis":genesis, "claim":claim,
        "processId":std::process::id(), "startedUnixMs":utc_ms, "elapsedMicros":start.elapsed().as_micros() as u64,
        "local":local, "peer":address, "tcpStreamReadBytes":read, "tcpStreamWrittenBytes":written,
        "kernelTcp":kernel_tcp, "initialProviderReceipt":initial_receipt, "completed":result.is_ok(),
        "errorKind":result.as_ref().err().map(|e| format!("{:?}", e.kind())),
    });
    let _ = writeln!(io::stderr().lock(), "{event}");
    result
}
