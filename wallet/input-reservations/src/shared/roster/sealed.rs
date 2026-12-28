//! Deny-only cache of immutable resident enrollment keys. Both ordinary
//! links may have disappeared since sealing. No entry here authorizes a
//! spend, releases a key, or substitutes for checking an existing hold.
//! Mutable wallet holds (which can be rejected) are never cached.
use super::*;
use std::sync::{Arc, Mutex};

type Keys = Arc<Vec<[u8; 64]>>;

// Keep only the last book in this process. Its seal commits to the header,
// all member claims and the ordered owner/key set of every initial policy.
static LAST: Mutex<Option<(Hash64, Keys)>> = Mutex::new(None);

fn snapshot(path: &Path, seal: Hash64) -> io::Result<Keys> {
    let mut cached = LAST.lock().map_err(|_| invalid())?;
    if let Some((id, keys)) = cached.as_ref()
        && *id == seal
    {
        return Ok(Arc::clone(keys));
    }
    // The caller holds the volume lock. Read only the immutable manifests
    // and verify the exact receipt digest. A damaged item link must still
    // deny this key without blocking independent work or requiring repair.
    // Never enter resolve or acquire shard locks from here.
    let header: Header = get(&path.join(HEADER))?.ok_or_else(waiting)?;
    if !(2..=64).contains(&header.homes) {
        return Err(invalid());
    }
    let mut keys = Vec::new();
    let mut receipts = Vec::new();
    for slot in 0..header.homes {
        let proof: Receipt = get(&path.join(receipt(slot)))?.ok_or_else(waiting)?;
        proof.visit(path, slot, |group| {
            keys.try_reserve(group.keys.len()).map_err(|_| invalid())?;
            keys.extend(group.keys.iter().copied().map(Hash64::as_bytes));
            Ok(())
        })?;
        receipts.push(proof);
    }
    if digest(&serde_json::to_vec(&(header, &receipts))?) != seal {
        return Err(invalid());
    }
    keys.sort_unstable();
    if keys.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(invalid());
    }
    let keys = Arc::new(keys);
    *cached = Some((seal, Arc::clone(&keys)));
    Ok(keys)
}

pub(in crate::shared) fn reserved(path: &Path, candidates: &[[u8; 64]]) -> io::Result<bool> {
    let Some(seal) = get::<Hash64>(&path.join(SEALED))? else { return Ok(false) };
    let keys = snapshot(path, seal)?;
    Ok(candidates.iter().any(|key| keys.binary_search(key).is_ok()))
}
