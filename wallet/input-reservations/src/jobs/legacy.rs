//! Import an earlier offer when its Original or review debit may already
//! exist. Never overwrite that debit or turn a missing link into a new grant.
use super::*;

fn held(path: &Path, key: Hash64) -> io::Result<bool> {
    let raw = key.as_bytes();
    if !occupied_base(path, &raw)? {
        return Ok(false);
    }
    let (_, owner) = record(&path.join(name(&raw)))?.ok_or_else(invalid)?;
    let keys = index::enrollment_keys(path, &owner)?;
    if !keys.contains(&key) {
        return Err(invalid());
    }
    shared::RequiredHold { owner: Hash64::from_bytes(owner), keys }.verify_bounded(path, owner, 65_536)?;
    Ok(true)
}

impl Ledger {
    /// Acquire every shard before classifying any input. Commit persists
    /// both the acquired and excluded sets in one event. A retry may not
    /// reconstruct a different partition from the current wallet state.
    pub fn reserve_legacy(&mut self, owner: Hash64, bytes: &[u8], points: &[(TransactionOutpoint, Hash64)]) -> io::Result<()> {
        self.check()?;
        if bytes.is_empty() || self.pending.is_some() {
            return Err(invalid());
        }
        let mut e = self.entry(owner, bytes, points)?;
        let keys = e.inputs.iter().map(|p| p.0.as_bytes()).collect::<Vec<_>>();
        let locks = if keys.is_empty() { Vec::new() } else { lock_shards(&self.path, &keys)?.1 };
        let retained = store::inspect(&self.path, |s| {
            if let Some(prior) = s.entries.get(&(self.genesis, false, owner)) {
                let mut all = prior.inputs.clone();
                all.extend_from_slice(s.retained.get(&(self.genesis, owner)).ok_or_else(conflict)?);
                all.sort_unstable_by_key(|p| p.0.as_bytes());
                if prior.bytes != e.bytes || prior.member != e.member || all != e.inputs {
                    return Err(conflict());
                }
                return Ok(None);
            }
            let mut retained = Vec::new();
            let mut free = Vec::new();
            for &(key, action) in &e.inputs {
                if let Some(claim) = s.claims.get(&key) {
                    if claim.job.is_some() || claim.payment.is_none()
                        || action != Hash64::default() && claim.recipient != Some((e.member, action))
                    {
                        return Err(conflict());
                    }
                    retained.push((key, action));
                } else if held(&self.path, key)? {
                    retained.push((key, action));
                } else {
                    free.push((key, action));
                }
            }
            e.inputs = free;
            s.validate(&Event::Legacy(e.clone(), retained.clone()))?;
            Ok(Some(retained))
        })?;
        self.check()?;
        if let Some(retained) = retained {
            self.rows.push(Row { owner, bytes: bytes.to_vec(), committed: false, local: true });
            self.pending = Some(Pending { entry: e, retained: Some(retained), _locks: locks });
        }
        Ok(())
    }

    /// An old physical hold has its own original authorization and cannot
    /// be rebound here. The payer still verifies it under the original grant.
    pub(super) fn retained_debit(&self, owner: Hash64, key: Hash64, action: Hash64) -> io::Result<bool> {
        if action == Hash64::default() {
            return Err(invalid());
        }
        let retained = store::inspect(&self.path, |s| {
            Ok(s.retained.get(&(self.genesis, owner)).and_then(|items| items.iter().find(|p| p.0 == key)).copied())
        })?;
        let Some((_, prior)) = retained else { return Ok(false) };
        if prior != Hash64::default() && prior != action {
            return Err(conflict());
        }
        let (_dir, _locks) = lock_shards(&self.path, &[key.as_bytes()])?;
        store::inspect(&self.path, |s| {
            if let Some(c) = s.claims.get(&key) {
                if c.job.is_some() || c.payment.is_none() || c.recipient != Some((member(self.volume.as_ref()), action)) {
                    return Err(conflict());
                }
            } else if !held(&self.path, key)? {
                return Err(invalid());
            }
            Ok(true)
        })
    }
}
