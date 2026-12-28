//! No payment contents, credentials or caller paths are needed by peers.
//! The payload belongs to the worker. An input may have one Job and one
//! matching payment, never two of either, even across home directories.
use super::*;
use borsh::{BorshDeserialize, BorshSerialize};
use std::collections::BTreeMap;

pub(super) const MAX_ROW: usize = 64 << 10;
pub(super) const MAX_INPUTS: usize = 64;

#[derive(Clone, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub(super) struct Entry {
    pub genesis: Hash64,
    pub owner: Hash64,
    pub member: Hash64,
    pub bytes: Vec<u8>, // empty only for standalone payment pins
    pub inputs: Vec<(Hash64, Hash64)>,
}

#[derive(Clone, BorshSerialize, BorshDeserialize)]
pub(super) enum Event {
    Entry(Entry),
    Bind { genesis: Hash64, owner: Hash64, key: Hash64, member: Hash64, action: Hash64 },
    Source { genesis: Hash64, owner: Hash64, key: Hash64, member: Hash64, action: Hash64 },
    // Only the free subset is owned. The excluded keys identify pre-existing
    // debits, not a new right to consume any of those inputs.
    Legacy(Entry, Vec<(Hash64, Hash64)>),
}

#[derive(Clone, Default)]
pub(super) struct Claim {
    pub job: Option<Hash64>,
    pub payment: Option<Hash64>,
    pub recipient: Option<(Hash64, Hash64)>,
}

#[derive(Clone, Default)]
pub(super) struct State {
    pub entries: BTreeMap<(Hash64, bool, Hash64), Entry>,
    pub retained: BTreeMap<(Hash64, Hash64), Vec<(Hash64, Hash64)>>,
    pub claims: BTreeMap<Hash64, Claim>,
    pub sources: BTreeMap<(Hash64, Hash64), (Hash64, Hash64, Hash64)>,
}

impl State {
    pub fn rows(&self, genesis: Hash64, member: Hash64) -> Vec<Row> {
        self.entries.values().filter(|e| e.genesis == genesis && !e.bytes.is_empty()).map(|e| Row {
            owner: e.owner, bytes: e.bytes.clone(), committed: true, local: e.member == member,
        }).collect()
    }

    // Ok(false) is exact replay. No changes are made while validating.
    pub fn validate(&self, event: &Event) -> io::Result<bool> {
        match event {
            Event::Legacy(e, retained) => {
                if e.bytes.is_empty() || retained.len() > MAX_INPUTS || e.inputs.len() > MAX_INPUTS - retained.len()
                    || retained.windows(2).any(|w| w[0].0.as_bytes() >= w[1].0.as_bytes())
                    || retained.iter().any(|(key, _)| e.inputs.iter().any(|p| p.0 == *key))
                {
                    return Err(invalid());
                }
                let fresh = self.validate(&Event::Entry(e.clone()))?;
                if !fresh && self.retained.get(&(e.genesis, e.owner)) != Some(retained) {
                    return Err(conflict());
                }
                return Ok(fresh);
            }
            Event::Entry(e) => {
                let payment = e.bytes.is_empty();
                if [e.genesis, e.owner].contains(&Hash64::default()) || e.bytes.len() > MAX_ROW
                    || e.inputs.len() > MAX_INPUTS || payment && e.inputs.is_empty()
                    || e.inputs.windows(2).any(|w| w[0].0.as_bytes() >= w[1].0.as_bytes())
                {
                    return Err(invalid());
                }
                if let Some(old) = self.entries.get(&(e.genesis, payment, e.owner)) {
                    return if old == e { Ok(false) } else { Err(conflict()) };
                }
                for &(key, action) in &e.inputs {
                    if payment && action == Hash64::default() {
                        return Err(invalid());
                    }
                    if let Some(prior) = self.claims.get(&key) {
                        if !payment || prior.payment.is_some() || prior.recipient != Some((e.member, action)) {
                            return Err(conflict());
                        }
                    }
                }
            }
            Event::Source { genesis, owner, key, member, action } => {
                if [*genesis, *owner, *key, *action].contains(&Hash64::default()) {
                    return Err(invalid());
                }
                if let Some(prior) = self.sources.get(&(*genesis, *owner)) {
                    return if *prior == (*key, *member, *action) { Ok(false) } else { Err(conflict()) };
                }
                if self.claims.contains_key(key) {
                    return Err(conflict());
                }
            }
            Event::Bind { genesis, owner, key, member, action } => {
                let job = self.entries.get(&(*genesis, false, *owner)).ok_or_else(invalid)?;
                let prior = self.claims.get(key).ok_or_else(invalid)?;
                if *action == Hash64::default() || prior.job != Some(*owner) || !job.inputs.iter().any(|p| p.0 == *key) {
                    return Err(invalid());
                }
                if let Some(bound) = prior.recipient {
                    return if bound == (*member, *action) { Ok(false) } else { Err(conflict()) };
                }
            }
        }
        Ok(true)
    }

    pub fn apply(&mut self, event: Event) -> io::Result<()> {
        if !self.validate(&event)? {
            return Err(invalid());
        }
        match event {
            Event::Legacy(e, retained) => {
                let id = (e.genesis, e.owner);
                self.apply(Event::Entry(e))?;
                self.retained.insert(id, retained);
            }
            Event::Entry(e) => {
                let payment = e.bytes.is_empty();
                for &(key, action) in &e.inputs {
                    let claim = self.claims.entry(key).or_default();
                    if payment {
                        claim.payment = Some(e.owner);
                    } else {
                        claim.job = Some(e.owner);
                    }
                    if action != Hash64::default() {
                        claim.recipient = Some((e.member, action));
                    }
                }
                self.entries.insert((e.genesis, payment, e.owner), e);
            }
            Event::Source { genesis, owner, key, member, action } => {
                self.sources.insert((genesis, owner), (key, member, action));
                self.claims.entry(key).or_default().recipient = Some((member, action));
            }
            Event::Bind { key, member, action, .. } => {
                self.claims.get_mut(&key).ok_or_else(invalid)?.recipient = Some((member, action));
            }
        }
        Ok(())
    }
}
