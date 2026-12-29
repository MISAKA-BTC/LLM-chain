//! Bounded, content-pinned local inputs shared by normal and isolated native audits.
use sha2::{Digest, Sha256};
use std::{fs::File, io::Read, path::Path};

pub fn sha256_reader(mut reader: impl Read)->std::io::Result<String>{
    let mut hash=Sha256::new();let mut buf=[0;32768];
    loop {let n=reader.read(&mut buf)?;if n==0{break}hash.update(&buf[..n]);}
    Ok(faster_hex::hex_string(&hash.finalize()))
}

pub fn read_pinned_bytes(path:&Path,digest:&str,maximum:usize)->Result<Vec<u8>,String>{
    read_pinned_bytes_io(path, digest, maximum).map_err(|e| e.to_string())
}

/// Validate the request before a read-only startup check or a full inventory audit.
/// The digest is checked against actual bytes only by read_pinned_bytes_io.
pub fn parse_pin(path: &Path, digest: &str) -> std::io::Result<[u8; 32]> {
    use std::io::{Error, ErrorKind};
    if !path.is_absolute() || digest.len() != 64 {
        return Err(Error::new(ErrorKind::InvalidInput, "pinned consensus input requires an absolute path and a 64-hex SHA256 pin"));
    }
    let mut pin = [0u8; 32];
    faster_hex::hex_decode(digest.as_bytes(), &mut pin).map_err(|e| Error::new(ErrorKind::InvalidInput, e.to_string()))?;
    Ok(pin)
}

pub fn read_pinned_bytes_io(path: &Path, digest: &str, maximum: usize) -> std::io::Result<Vec<u8>> {
    use std::io::{Error, ErrorKind};
    let pin = parse_pin(path, digest)?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(maximum.min(65536)).map_err(|e| Error::new(ErrorKind::OutOfMemory, e))?;
    File::open(path)?.take((maximum as u64).saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() > maximum || <[u8; 32]>::from(Sha256::digest(&bytes)) != pin {
        return Err(Error::new(ErrorKind::InvalidData, "pinned consensus input size or SHA256 pin mismatch"));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_inventory_pin_validation_needs_no_file() {
        let absolute = std::env::temp_dir().join("offline-gc2-missing-inventory");
        assert_eq!(parse_pin(&absolute, &"af".repeat(32)).unwrap(), [0xaf; 32]);
        assert!(parse_pin(Path::new("relative"), &"af".repeat(32)).is_err());
        assert!(parse_pin(&absolute, &"af".repeat(31)).is_err());
        assert!(parse_pin(&absolute, &"gg".repeat(32)).is_err());
    }
}
