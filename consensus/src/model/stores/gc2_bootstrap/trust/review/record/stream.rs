//! The release decoder only sees bytes from the independently pinned body.
//! Large records retain one page and a short-lived checksum per page. These
//! checksums never leave this call or replace the full release SHA256.
use super::{Original, Read, invalid, io};
use sha2::{Digest, Sha256};
use std::io::Seek;

const PAGE: usize = 32 * 1024;

struct Pages<R> {
    source: R,
    bytes: usize,
    position: usize,
    buffer: Vec<u8>,
    checksums: Vec<[u8; 32]>,
    failure: Option<io::Error>,
}

impl<R: Read + Seek> Pages<R> {
    fn open(mut source: R, original: Original<'_>) -> io::Result<Self> {
        let bytes = usize::try_from(original.bytes).map_err(|_| invalid("unrepresentable recovery record"))?;
        if bytes == 0 {
            return Err(invalid("empty recovery record"));
        }
        let memory = |e| io::Error::new(io::ErrorKind::OutOfMemory, e);
        let mut buffer = Vec::new();
        buffer.try_reserve_exact(bytes.min(PAGE)).map_err(memory)?;
        buffer.resize(bytes.min(PAGE), 0);
        let mut checksums = Vec::new();
        if bytes > PAGE {
            checksums.try_reserve_exact(bytes.div_ceil(PAGE)).map_err(memory)?;
        }
        let mut digest = Sha256::new();
        let mut left = bytes;
        while left > 0 {
            let page = &mut buffer[..left.min(PAGE)];
            source.read_exact(page)?;
            digest.update(&*page);
            if bytes > PAGE {
                checksums.push(Sha256::digest(&*page).into());
            }
            left -= page.len();
        }
        if source.read(&mut [0])? != 0 || faster_hex::hex_string(&digest.finalize()) != original.sha256 {
            return Err(invalid("independent record differs from its approved original"));
        }
        // A single page is already in memory. Otherwise rewind the same
        // handle and verify each page before supplying even its first byte.
        if bytes > PAGE {
            source.rewind()?;
        }
        Ok(Self { source, bytes, position: 0, buffer, checksums, failure: None })
    }
}

impl<R: Read> Read for Pages<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.failure.is_some() {
            return Err(invalid("interrupted recovery record read"));
        }
        let left = self.bytes - self.position;
        if left == 0 || out.is_empty() {
            return Ok(0);
        }
        let offset = self.position % PAGE;
        if offset == 0 && !self.checksums.is_empty() {
            // A short read can already have advanced the underlying file.
            // A new review must start from the complete original.
            let page = &mut self.buffer[..left.min(PAGE)];
            if let Err(error) = self.source.read_exact(page) {
                // Keep the exact typed failure even if a release decoder
                // translates an I/O error into a generic parse error.
                let kind = error.kind();
                self.failure = Some(error);
                return Err(io::Error::new(kind, "cannot read independently pinned page"));
            }
            if <[u8; 32]>::from(Sha256::digest(&*page)) != self.checksums[self.position / PAGE] {
                self.failure = Some(invalid("independent recovery record changed between reads"));
                return Err(invalid("changed independently pinned page"));
            }
        }
        let count = out.len().min(left).min(PAGE - offset);
        out[..count].copy_from_slice(&self.buffer[offset..offset + count]);
        self.position += count;
        Ok(count)
    }
}

pub(super) fn decode<T>(
    source: impl Read + Seek,
    original: Original<'_>,
    decoder: impl FnOnce(&mut dyn Read) -> io::Result<T>,
) -> io::Result<T> {
    let mut reader = Pages::open(source, original)?;
    let result = decoder(&mut reader);
    if let Some(error) = reader.failure {
        return Err(error);
    }
    let facts = result?;
    if reader.position != reader.bytes {
        return Err(invalid("independent record reader did not consume the complete original"));
    }
    Ok(facts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::stores::gc2_bootstrap::recovery::availability::Wait;
    use kaspa_consensus_core::config::gc2_input::sha256_reader;
    use std::io::{Cursor, SeekFrom};

    #[test]
    fn pinned_record_reads_complete_pages_and_short_tails_without_retaining_the_body() {
        for len in [1, PAGE - 1, PAGE, PAGE + 1, PAGE * 2, PAGE * 2 + 17] {
            let bytes: Vec<_> = (0..len).map(|n| (n % 251) as u8).collect();
            let sha256 = sha256_reader(bytes.as_slice()).unwrap();
            let original = Original { sha256: &sha256, bytes: len as u64 };
            let mut reader = Pages::open(Cursor::new(&bytes), original).unwrap();
            assert_eq!(reader.buffer.len(), len.min(PAGE));
            assert_eq!(reader.checksums.len(), if len > PAGE { len.div_ceil(PAGE) } else { 0 });
            assert_eq!(reader.source.position(), if len > PAGE { 0 } else { len as u64 });
            let mut chunk = [0u8; 113];
            for expected in bytes.chunks(chunk.len()) {
                assert_eq!(reader.read(&mut []).unwrap(), 0);
                reader.read_exact(&mut chunk[..expected.len()]).unwrap();
                assert_eq!(&chunk[..expected.len()], expected);
            }
            assert_eq!(reader.read(&mut chunk).unwrap(), 0);
            assert!(decode(Cursor::new(&bytes), original, |_| Ok(())).is_err());
            let wrong = Original { sha256: "other", ..original };
            assert!(decode::<()>(Cursor::new(&bytes), wrong, |_| panic!("unverified original")).is_err());
            let short = Original { bytes: original.bytes - 1, ..original };
            assert!(decode::<()>(Cursor::new(&bytes), short, |_| panic!("trailing data")).is_err());
        }
    }

    #[test]
    fn changed_or_partial_pages_never_reach_the_release_reader_and_a_retry_reopens_the_entire_record() {
        let bytes = vec![47u8; PAGE * 2 + 11];
        let sha256 = sha256_reader(bytes.as_slice()).unwrap();
        let original = Original { sha256: &sha256, bytes: bytes.len() as u64 };
        for at in [PAGE - 1, PAGE, bytes.len() - 1] {
            for truncate in [false, true] {
                let mut stream = Pages::open(Cursor::new(bytes.clone()), original).unwrap();
                let prefix = at / PAGE * PAGE;
                let mut checked = vec![0; prefix];
                stream.read_exact(&mut checked).unwrap();
                assert_eq!(checked, bytes[..prefix]);
                if truncate {
                    stream.source.get_mut().truncate(at);
                } else {
                    stream.source.get_mut()[at] = 48;
                }
                // Withhold even an unchanged prefix of a changed page.
                let mut first = [99];
                assert!(stream.read(&mut first).is_err());
                assert!(stream.read(&mut first).is_err());
                assert_eq!(first, [99]);
            }
        }
        let retried = decode(Cursor::new(&bytes), original, |reader| sha256_reader(reader)).unwrap();
        assert_eq!(retried, sha256);
    }

    #[test]
    fn a_resource_wait_during_pinned_record_decode_is_retryable_only_as_a_fresh_read() {
        struct Busy(Cursor<Vec<u8>>, bool);
        impl Read for Busy {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                if self.1 && self.0.position() >= PAGE as u64 {
                    return Err(Wait::Storage.error("original read unavailable"));
                }
                self.0.read(out)
            }
        }
        impl Seek for Busy {
            fn seek(&mut self, at: SeekFrom) -> io::Result<u64> {
                self.1 = true;
                self.0.seek(at)
            }
        }
        let bytes = vec![9; PAGE + 1];
        let sha256 = sha256_reader(bytes.as_slice()).unwrap();
        let original = Original { sha256: &sha256, bytes: bytes.len() as u64 };
        let busy = || Busy(Cursor::new(bytes.clone()), false);
        let error = decode(busy(), original, |reader| sha256_reader(reader)).unwrap_err();
        assert_eq!(Wait::classify(&error), Some(Wait::Storage));
        for ignore in [false, true] {
            let error = decode(busy(), original, |reader| {
                assert!(sha256_reader(reader).is_err());
                if ignore { Ok(()) } else { Err(invalid("short record")) }
            })
            .unwrap_err();
            assert_eq!(Wait::classify(&error), Some(Wait::Storage));
        }
        assert_eq!(decode(Cursor::new(bytes), original, |reader| sha256_reader(reader)).unwrap(), sha256);
    }
}
