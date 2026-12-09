//! Explicit, size-bounded operator pin for prospective rules on an existing
//! paid genesis. Reading this file neither connects nor activates any network.
use crate::palw_gc2::profile::{IsolatedGc2Manifest, MAX_MANIFEST_BYTES};
use sha2::{Digest, Sha256};
use std::{fs::File, io::Read, path::Path};

pub fn load_pinned(path: &Path, digest: &str) -> Result<IsolatedGc2Manifest, String> {
    let bytes=read_pinned_bytes(path,digest,MAX_MANIFEST_BYTES)?;
    IsolatedGc2Manifest::from_bytes(&bytes).map_err(|e| e.to_string())
}

pub fn sha256_reader(mut reader: impl Read)->std::io::Result<String>{
    let mut hash=Sha256::new();let mut buf=[0;32768];
    loop {let n=reader.read(&mut buf)?;if n==0{break}hash.update(&buf[..n]);}
    Ok(faster_hex::hex_string(&hash.finalize()))
}

pub fn read_pinned_bytes(path:&Path,digest:&str,maximum:usize)->Result<Vec<u8>,String>{
    if !path.is_absolute() || digest.len() != 64 {
        return Err("isolated GC2 profile requires an absolute path and a 64-hex SHA256 pin".into());
    }
    let mut pin = [0u8; 32];
    faster_hex::hex_decode(digest.as_bytes(), &mut pin).map_err(|e| e.to_string())?;
    let mut bytes=Vec::with_capacity(maximum.min(65536));
    File::open(path).and_then(|file| file.take(maximum as u64 + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("cannot read isolated GC2 profile: {e}"))?;
    if bytes.len() > maximum || <[u8; 32]>::from(Sha256::digest(&bytes)) != pin {
        return Err("isolated GC2 profile size or SHA256 pin mismatch".into());
    }
    Ok(bytes)
}
