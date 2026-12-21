//! One bounded raster, no auxiliary chunks, animation or external sources.
use super::{MAX_PNG_BYTES, invalid};
use flate2::{Crc, Decompress, FlushDecompress, Status};
use std::io;

fn malformed() -> io::Error {
    invalid("invalid metadata PNG")
}

fn chunk<'a>(bytes: &mut &'a [u8]) -> io::Result<(&'a [u8; 4], &'a [u8])> {
    let (len, tail) = bytes.split_first_chunk().ok_or_else(malformed)?;
    let len = u32::from_be_bytes(*len) as usize;
    let (kind, tail) = tail.split_first_chunk::<4>().ok_or_else(malformed)?;
    let (data, tail) = tail.split_at_checked(len).ok_or_else(malformed)?;
    let (checksum, tail) = tail.split_first_chunk().ok_or_else(malformed)?;
    let mut crc = Crc::new();
    crc.update(kind);
    crc.update(data);
    if crc.sum() != u32::from_be_bytes(*checksum) {
        return Err(malformed());
    }
    *bytes = tail;
    Ok((kind, data))
}

pub(super) fn validate(bytes: &[u8]) -> io::Result<()> {
    if bytes.len() > MAX_PNG_BYTES {
        return Err(malformed());
    }
    let mut remaining = bytes.strip_prefix(b"\x89PNG\r\n\x1a\n").ok_or_else(malformed)?;
    let (kind, header) = chunk(&mut remaining)?;
    if kind != b"IHDR" || header.len() != 13 || header[8] != 8 || header[10..] != [0, 0, 0] {
        return Err(malformed());
    }
    let width = u32::from_be_bytes(header[..4].try_into().unwrap());
    let height = u32::from_be_bytes(header[4..8].try_into().unwrap());
    if !(1..=512).contains(&width) || !(1..=512).contains(&height) {
        return Err(malformed());
    }
    let channels = match header[9] {
        0 => 1,
        2 => 3,
        4 => 2,
        6 => 4,
        _ => return Err(malformed()),
    };
    let mut compressed = Vec::new();
    loop {
        match chunk(&mut remaining)? {
            (b"IDAT", data) => compressed.extend_from_slice(data),
            (b"IEND", []) if remaining.is_empty() => break,
            _ => return Err(malformed()),
        }
    }
    // One extra byte distinguishes an overlong stream from a full final row.
    let stride = 1 + width as usize * channels;
    let expected = stride * height as usize;
    let mut pixels = vec![0; expected + 1];
    let mut decoder = Decompress::new(true);
    let status = decoder.decompress(&compressed, &mut pixels, FlushDecompress::Finish).map_err(|_| malformed())?;
    if status != Status::StreamEnd
        || decoder.total_in() != compressed.len() as u64
        || decoder.total_out() != expected as u64
        || pixels[..expected].chunks_exact(stride).any(|row| row[0] > 4)
    {
        return Err(malformed());
    }
    Ok(())
}
