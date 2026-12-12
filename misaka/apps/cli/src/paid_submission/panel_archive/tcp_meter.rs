//! Counters at the client's TCP stream boundary, including protocol framing.
//! Interface headers, ACKs and retransmissions require a separate capture.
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
    let result = TcpStream::connect_timeout(&address, Duration::from_secs(5)).and_then(|socket| {
        local = socket.local_addr().ok();
        configure(&socket)?;
        let mut stream = MeteredStream { socket, read: 0, written: 0 };
        let result = exchange(&mut stream, &mut initial_receipt);
        read = stream.read;
        written = stream.written;
        result
    });
    let event = json!({
        "event":"paid-archive-tcp-attempt-v1", "operation":operation, "genesis":genesis, "claim":claim,
        "processId":std::process::id(), "startedUnixMs":utc_ms, "elapsedMicros":start.elapsed().as_micros() as u64,
        "local":local, "peer":address, "tcpStreamReadBytes":read, "tcpStreamWrittenBytes":written,
        "initialProviderReceipt":initial_receipt, "completed":result.is_ok(),
        "errorKind":result.as_ref().err().map(|e| format!("{:?}", e.kind())),
    });
    let _ = writeln!(io::stderr().lock(), "{event}");
    result
}
