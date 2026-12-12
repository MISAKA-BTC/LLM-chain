//! Query only the application's connected socket, immediately before and after its exchange.
use serde::Serialize;
use std::net::TcpStream;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Counters {
    stack_sent_bytes: Option<u64>,
    stack_received_bytes: Option<u64>,
    local_retransmitted_bytes: Option<u64>,
}

impl Counters {
    pub(super) fn delta(&self, start: &Self) -> Self {
        fn difference(end: Option<u64>, start: Option<u64>) -> Option<u64> {
            end?.checked_sub(start?)
        }
        Self {
            stack_sent_bytes: difference(self.stack_sent_bytes, start.stack_sent_bytes),
            stack_received_bytes: difference(self.stack_received_bytes, start.stack_received_bytes),
            local_retransmitted_bytes: difference(self.local_retransmitted_bytes, start.local_retransmitted_bytes),
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn tcp_option(stream: &TcpStream, option: libc::c_int, out: &mut [u8]) -> Option<usize> {
    use std::os::fd::AsRawFd;
    let mut len = libc::socklen_t::try_from(out.len()).ok()?;
    // SAFETY: the borrowed stream keeps the descriptor open, and out/len are
    // writable for the advertised capacity for this synchronous socket query.
    let result = unsafe { libc::getsockopt(stream.as_raw_fd(), libc::IPPROTO_TCP, option, out.as_mut_ptr().cast(), &mut len) };
    let len = usize::try_from(len).ok()?;
    (result == 0 && len <= out.len()).then_some(len)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn counter_at(raw: &[u8], offset: usize) -> Option<u64> {
    Some(u64::from_ne_bytes(raw.get(offset..offset + 8)?.try_into().ok()?))
}

#[cfg(target_os = "linux")]
pub(super) fn sample(stream: &TcpStream) -> Option<(&'static str, Counters)> {
    // Linux UAPI struct tcp_info (include/uapi/linux/tcp.h). Preserve the
    // append-only byte layout through tcpi_bytes_retrans even on libc versions
    // that expose only the older struct prefix. The kernel returns its actual
    // populated length, so an older kernel's missing counters stay null.
    const BYTES_RECEIVED: usize = 128;
    const BYTES_SENT: usize = 200;
    const BYTES_RETRANS: usize = 208;
    let mut raw = [0u8; BYTES_RETRANS + 8];
    let len = tcp_option(stream, libc::TCP_INFO, &mut raw)?;
    let raw = &raw[..len];
    Some((
        "linux-tcp-info",
        Counters {
            stack_sent_bytes: counter_at(raw, BYTES_SENT),
            stack_received_bytes: counter_at(raw, BYTES_RECEIVED),
            local_retransmitted_bytes: counter_at(raw, BYTES_RETRANS),
        },
    ))
}

#[cfg(target_os = "macos")]
pub(super) fn sample(stream: &TcpStream) -> Option<(&'static str, Counters)> {
    // XNU struct tcp_connection_info (netinet/tcp.h): the TFO flags
    // are C bitfields before an 8-aligned sequence of counters. The
    // locked libc describes the TFO flags as separate u32s, so use the
    // verified SDK C offsets rather than offsets of that Rust struct.
    const TX_BYTES: usize = 64;
    const TX_RETRANS_BYTES: usize = 72;
    const RX_BYTES: usize = 88;
    let mut raw = [0u8; RX_BYTES + 8];
    let len = tcp_option(stream, libc::TCP_CONNECTION_INFO, &mut raw)?;
    let raw = &raw[..len];
    Some((
        "darwin-tcp-connection-info",
        Counters {
            stack_sent_bytes: counter_at(raw, TX_BYTES),
            stack_received_bytes: counter_at(raw, RX_BYTES),
            local_retransmitted_bytes: counter_at(raw, TX_RETRANS_BYTES),
        },
    ))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) fn sample(_stream: &TcpStream) -> Option<(&'static str, Counters)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_delta_does_not_treat_missing_or_regressed_counters_as_zero() {
        let start = Counters { stack_sent_bytes: Some(5), stack_received_bytes: None, local_retransmitted_bytes: Some(9) };
        let end = Counters { stack_sent_bytes: Some(10), stack_received_bytes: Some(50), local_retransmitted_bytes: Some(1) };
        let result = end.delta(&start);
        assert_eq!(result.stack_sent_bytes, Some(5));
        assert_eq!(result.stack_received_bytes, None);
        assert_eq!(result.local_retransmitted_bytes, None);
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn counter_reader_preserves_short_kernel_result() {
        assert_eq!(counter_at(&[0; 7], 0), None);
        assert_eq!(counter_at(&23u64.to_ne_bytes(), 0), Some(23));
    }
}
