//! One debit for a complete authenticated archive exchange, including
//! reconnects that fail before a single frame is transferred.
use super::*;
use crate::tb1_exposure::exec_input::opening_journal::provider_archive::ProviderArchiveV1;
use kaspa_hashes::Hash64;
use std::net::SocketAddr;

const PLAN: &str = "archive-delivery-v1.json";

pub struct ArchiveAttempt {
    grant: Option<Grant>,
    sample: Measurement,
}

impl DeliveryRun {
    /// Invoked after rechecking the accepted Original and before connecting.
    /// No synthetic local rate, provider identity or fresh retry allowance.
    pub fn archive_attempt(
        directory: &Path,
        reservation: Hash64,
        manifest: &ProviderArchiveV1,
        chain: Hash64,
        provider: &[u8],
        peer: SocketAddr,
    ) -> io::Result<ArchiveAttempt> {
        let path = directory.join(PLAN);
        let grant = match fs::symlink_metadata(&path) {
            Ok(m) if m.is_file() => {
                let run = Self::open_site(&path)?;
                let binding = digest(&borsh::to_vec(&(2u8, chain, reservation, manifest.commitment(), digest(provider)))?);
                let bytes = manifest.journal.bytes.checked_add(manifest.tiles.as_ref().map_or(0, |file| file.bytes)).ok_or_else(bad)?;
                Some(run.reserve_archive(
                    &reservation.to_string(), &manifest.commitment().to_string(), binding, &peer.to_string(), bytes, now,
                )?)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                // A lost plan is not authority to bypass a provisioned meter.
                match fs::symlink_metadata(directory.join(format!("{PLAN}.delivery-usage"))) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => None,
                    Err(e) => return Err(e),
                    Ok(_) => return Err(bad()),
                }
            }
            Ok(_) => return Err(bad()),
            Err(e) => return Err(e),
        };
        Ok(ArchiveAttempt { grant, sample: Measurement::default() })
    }

    fn reserve_archive(
        &self,
        job: &str,
        material: &str,
        binding: [u8; 32],
        peer: &str,
        bytes: u64,
        clock: impl Fn() -> io::Result<u64>,
    ) -> io::Result<Grant> {
        let site = self.0.site.as_ref().ok_or_else(bad)?;
        let mut found = false;
        for (i, path) in site.shared.paths.iter().enumerate() {
            let row = &site.shared.cold[path.cold];
            if site.owners[i] == site.id && row.material == material && row.receiver == peer {
                if row.job != job || row.kind != "archive" || row.bytes != bytes || !site.matches(i, true, binding) {
                    return Err(bad());
                }
                found = true;
            }
        }
        if !found {
            return Err(bad());
        }
        self.reserve_at(material, binding, peer, true, bytes, clock)
    }
}

impl ArchiveAttempt {
    pub fn stream<'a, S: Read + Write>(&'a mut self, stream: &'a mut S) -> impl Read + Write + 'a {
        ArchiveStream { attempt: self, stream }
    }

    /// A receipt already verified by the exchange must not be thrown away
    /// or trigger a new signature merely because local telemetry failed.
    pub fn finish<T>(self, result: io::Result<T>) -> io::Result<T> {
        if let Some(grant) = self.grant {
            if let Err(e) = now().and_then(|at| grant.finish(self.sample, result.is_ok(), at)) {
                eprintln!("archive delivery debit retained; observation incomplete or late: {e}");
            }
        }
        result
    }

    fn limit(&self, len: usize, reverse: bool) -> io::Result<usize> {
        let Some(grant) = &self.grant else { return Ok(len) };
        grant.check(now()?)?;
        let (sent, received) = (self.sample.sent, self.sample.received);
        let left = grant.wire.checked_sub(u128::from(sent) + u128::from(received)).ok_or_else(bad)?;
        let direction = if reverse {
            grant.site_reverse.ok_or_else(bad)?.checked_sub(received).ok_or_else(bad)?
        } else {
            u64::MAX - sent
        };
        let cap = usize::try_from(left.min(u128::from(direction))).unwrap_or(usize::MAX);
        if cap == 0 && len != 0 {
            return Err(io::Error::other("archive frame exceeds original delivery allowance"));
        }
        Ok(len.min(cap))
    }
}

struct ArchiveStream<'a, S> {
    attempt: &'a mut ArchiveAttempt,
    stream: &'a mut S,
}
impl<S: Read> Read for ArchiveStream<'_, S> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.attempt.limit(buf.len(), true)?;
        let read = self.stream.read(&mut buf[..n])?;
        self.attempt.sample.received = self.attempt.sample.received.checked_add(read as u64).ok_or_else(bad)?;
        Ok(read)
    }
}
impl<S: Write> Write for ArchiveStream<'_, S> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.attempt.limit(buf.len(), false)?;
        let sent = self.stream.write(&buf[..n])?;
        self.attempt.sample.sent = self.attempt.sample.sent.checked_add(sent as u64).ok_or_else(bad)?;
        Ok(sent)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.attempt.limit(0, false)?;
        self.stream.flush()
    }
}
