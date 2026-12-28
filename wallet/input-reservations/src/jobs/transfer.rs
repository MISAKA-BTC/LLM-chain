use super::*;
use std::collections::BTreeMap;

pub(crate) struct Transfer {
    recipient: Hash64,
    actions: BTreeMap<Hash64, Hash64>,
}

fn action_key(genesis: Hash64, policy: Hash64, action: Hash64) -> io::Result<Hash64> {
    Ok(Hash64::from_bytes(*blake2b_simd::blake2b(&borsh::to_vec(&(b"MISAKA/resident-action/v1", genesis, policy, action))?).as_array()))
}

impl Transfer {
    pub(crate) fn for_grant(
        t: &shared::Target,
        group: &shared::RequiredHold,
        genesis: Hash64,
        policy: Hash64,
        points: &[(TransactionOutpoint, Hash64, Hash64)],
    ) -> io::Result<Self> {
        if points.is_empty() || points.len() > state::MAX_INPUTS || [genesis, policy].contains(&Hash64::default()) {
            return Err(invalid());
        }
        let mut actions = BTreeMap::new();
        for &(point, action, binding) in points {
            let key = input_key(genesis, point)?;
            if [action, binding].contains(&Hash64::default()) || !group.keys.contains(&action_key(genesis, policy, action)?)
                || actions.insert(key, action).is_some()
            {
                return Err(invalid());
            }
        }
        Ok(Self { recipient: member(Some(t)), actions })
    }
}

// Called under the same input shard locks used by prepare and the resident
// writer. A display-only lookup is never substituted for this check.
pub(crate) fn check_inputs(path: &Path, keys: &[[u8; 64]], transfer: Option<&Transfer>) -> io::Result<()> {
    store::inspect(path, |s| {
        for &raw in keys {
            let key = Hash64::from_bytes(raw);
            if let Some(claim) = s.claims.get(&key) {
                let t = transfer.ok_or_else(conflict)?;
                let action = t.actions.get(&key).ok_or_else(conflict)?;
                if claim.payment.is_some() || claim.recipient != Some((t.recipient, *action)) {
                    return Err(conflict());
                }
            }
        }
        Ok(())
    })
}

pub(crate) fn inventory_file(label: &str) -> bool {
    label == store::DIR || label == store::LINK || label == store::CONFIRMED
}

// Detect incompatible histories while both homes still have their
// original identities. No migration file or slot is created in this pass.
pub(crate) fn preflight(home: &Path, path: &Path) -> io::Result<()> {
    let src = store::inspect(home, |s| Ok(s.clone()))?;
    if src.entries.is_empty() && src.sources.is_empty() {
        return Ok(());
    }
    for key in src.claims.keys() {
        if occupied_base(path, &key.as_bytes())? {
            return Err(conflict());
        }
    }
    store::inspect(path, |dst| {
        if src.entries.keys().any(|key| dst.entries.contains_key(key))
            || src.sources.keys().any(|key| dst.sources.contains_key(key))
            || src.claims.keys().any(|key| dst.claims.contains_key(key))
        {
            return Err(conflict());
        }
        Ok(())
    })
}

// Both original directory locks are held exclusively by enrollment. Replay
// complete records into the shared identity before publishing the slot.
// The old log remains untouched and cannot be re-imported by a joined home.
pub(crate) fn enroll(
    home: &Path,
    path: &Path,
    slot: Hash64,
    allows: impl Fn(Hash64, Hash64, Hash64) -> io::Result<bool>,
) -> io::Result<()> {
    let src = store::inspect(home, |s| Ok(s.clone()))?;
    if src.entries.is_empty() && src.sources.is_empty() {
        return Ok(());
    }
    let scope = Hash64::from_bytes(shared::scoped(slot, [0; 64]));
    let mut dst = Store::open(path)?;
    let mut publish = |event: Event| -> io::Result<()> {
        if store::inspect(path, |s| s.validate(&event))? {
            dst.append(&event)?;
        }
        Ok(())
    };
    for (&(genesis, owner), &(key, who, action)) in &src.sources {
        if who != Hash64::default() || occupied_base(path, &key.as_bytes())? && !allows(genesis, key, action)? {
            return Err(conflict());
        }
        publish(Event::Source { genesis, owner, key, member: scope, action })?;
    }
    // Jobs first, then delayed action bindings, then payment pins. Preserve
    // the exact input list from initial commit (including unset actions).
    for payment in [false, true] {
        for e in src.entries.values().filter(|e| e.bytes.is_empty() == payment) {
            if e.member != Hash64::default() {
                return Err(invalid());
            }
            let mut row = e.clone();
            row.member = scope;
            for &(key, _) in &e.inputs {
                let claim = src.claims.get(&key).ok_or_else(invalid)?;
                if occupied_base(path, &key.as_bytes())? {
                    let (who, action) = claim.recipient.ok_or_else(conflict)?;
                    if who != Hash64::default() || !allows(e.genesis, key, action)? {
                        return Err(conflict());
                    }
                }
            }
            if !payment && let Some(retained) = src.retained.get(&(e.genesis, e.owner)) {
                publish(Event::Legacy(row, retained.clone()))?;
            } else {
                publish(Event::Entry(row))?;
            }
            if !payment {
                for &(key, action) in &e.inputs {
                    if action == Hash64::default()
                        && let Some((_, bound)) = src.claims.get(&key).ok_or_else(invalid)?.recipient
                    {
                        publish(Event::Bind { genesis: e.genesis, owner: e.owner, key, member: scope, action: bound })?;
                    }
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn matches_group(
    genesis: Hash64, policy: Hash64, key: Hash64, action: Hash64, groups: &[shared::RequiredHold],
) -> io::Result<bool> {
    let marker = action_key(genesis, policy, action)?;
    Ok(groups.iter().any(|g| g.keys.contains(&key) && g.keys.contains(&marker)))
}
