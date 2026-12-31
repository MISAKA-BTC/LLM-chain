//! Bounded, content-pinned local inputs shared by normal and isolated native audits.
use sha2::{Digest, Sha256};
use std::{fs::File, io::Read, path::Path};

pub fn sha256_reader(mut reader: impl Read) -> std::io::Result<String> {
    let mut hash = Sha256::new();
    let mut buf = [0; 32768];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(faster_hex::hex_string(&hash.finalize()))
}

pub fn read_pinned_bytes(path: &Path, digest: &str, maximum: usize) -> Result<Vec<u8>, String> {
    if !path.is_absolute() || digest.len() != 64 {
        return Err("pinned consensus input requires an absolute path and a 64-hex SHA256 pin".into());
    }
    let mut pin = [0u8; 32];
    faster_hex::hex_decode(digest.as_bytes(), &mut pin).map_err(|e| e.to_string())?;
    let mut bytes = Vec::with_capacity(maximum.min(65536));
    File::open(path)
        .and_then(|file| file.take(maximum as u64 + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("cannot read pinned consensus input: {e}"))?;
    if bytes.len() > maximum || <[u8; 32]>::from(Sha256::digest(&bytes)) != pin {
        return Err("pinned consensus input size or SHA256 pin mismatch".into());
    }
    Ok(bytes)
}
