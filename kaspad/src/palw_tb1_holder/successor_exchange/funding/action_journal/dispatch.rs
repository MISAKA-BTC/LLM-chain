//! One durable send decision for an exact ordered group. Each old 8-byte
//! timestamp remains readable by legacy holders. The group decision is
//! authoritative if a crash interrupted the timestamp projections.
use super::super::super::retain_once;
use super::*;
use borsh::{BorshDeserialize, BorshSerialize};
use std::collections::BTreeSet;

#[derive(BorshSerialize, BorshDeserialize, Debug, PartialEq, Eq)]
struct Member {
    tag: [u8; 8],
    txid: Hash64,
    witness: Hash64,
    group: Hash64,
    position: u64,
    width: u64,
    destination: String,
    prior: u8,
    limit: u8,
    prefix: Hash64,
}

#[derive(BorshSerialize, BorshDeserialize)]
struct Attempt {
    tag: [u8; 8],
    group: Hash64,
    destination: String,
    parent: Option<Hash64>,
    index: u8,
    remaining: u8,
    at: u64,
}

fn bad() -> io::Error {
    uncertain("funded dispatch differs from its exact group, witness or retry history")
}
pub(super) fn pinned(root: &Path, txid: Hash64) -> io::Result<bool> {
    Ok(bounded_packet(&root.join(pin_name(txid)), 1024).map_err(journal_error)?.is_some()
        || bounded_packet(&root.join(forward_name(txid)), 64).map_err(journal_error)?.is_some())
}
fn pin_name(id: Hash64) -> String {
    format!("funded-member-{id}")
}
fn attempt_name(group: Hash64, index: usize) -> String {
    format!("funded-dispatch-{group}-{index}")
}
fn projection(witness: Hash64, index: usize) -> String {
    format!("funded-send-{witness}-{index}")
}

fn save(root: &Path, name: &str, value: &impl BorshSerialize) -> io::Result<()> {
    let bytes = borsh::to_vec(value)?;
    if bytes.len() > 960 {
        return Err(bad());
    }
    decide_once(root, name, &[digest(&bytes).as_slice(), &bytes].concat())
}
fn load<T: BorshDeserialize>(root: &Path, name: &str) -> io::Result<Option<T>> {
    let Some(raw) = bounded_packet(&root.join(name), 1024).map_err(journal_error)? else { return Ok(None) };
    let (sum, bytes) = raw.split_first_chunk::<64>().ok_or_else(bad)?;
    if sum != &digest(bytes) {
        return Err(bad());
    }
    borsh::from_slice(bytes).map(Some).map_err(|_| bad())
}

fn signed_hash(tx: &Transaction) -> io::Result<Hash64> {
    if !tx.id_is_current() {
        return Err(bad());
    }
    let tx = borsh::to_vec(tx)?;
    if tx.len() > MAX_SIGNED_BYTES - 64 {
        return Err(bad());
    }
    Ok(Hash64::from_bytes(digest(&tx)))
}

fn prefix(times: &[u64]) -> io::Result<Hash64> {
    Ok(Hash64::from_bytes(digest(&borsh::to_vec(&times)?)))
}

struct History {
    member: Option<Member>,
    times: Vec<u64>,
    missing: Vec<usize>,
}

impl History {
    fn read(root: &Path, txid: Hash64, witness: Hash64) -> io::Result<Self> {
        let member: Option<Member> = load(root, &pin_name(txid))?;
        let mut projected = [None; MAX_SENDS];
        for (index, slot) in projected.iter_mut().enumerate() {
            if let Some(bytes) = bounded_packet(&root.join(projection(witness, index)), 8).map_err(journal_error)? {
                *slot = Some(u64::from_le_bytes(bytes.try_into().map_err(|_| bad())?));
            }
        }
        let mut missing = Vec::new();
        let mut times = Vec::with_capacity(MAX_SENDS);
        let prior = member.as_ref().map_or_else(|| projected.iter().take_while(|v| v.is_some()).count(), |m| usize::from(m.prior));
        if prior > MAX_SENDS {
            return Err(bad());
        }
        for slot in &projected[..prior] {
            times.push(slot.ok_or_else(bad)?);
        }
        if let Some(m) = &member {
            if m.tag != *b"PALWMEM1"
                || m.txid != txid
                || m.witness != witness
                || m.position >= m.width
                || !(1..=MAX_SENDS).contains(&usize::from(m.limit))
                || usize::from(m.limit) <= prior
                || m.prefix != prefix(&times)?
                || m.destination.is_empty()
                || m.destination.len() > 255
            {
                return Err(bad());
            }
            for index in 0..MAX_SENDS {
                let Some(record) = load::<Attempt>(root, &attempt_name(m.group, index))? else { continue };
                if record.tag != *b"PALWATT1"
                    || record.group != m.group
                    || record.destination != m.destination
                    || usize::from(record.index) != index
                    || times.len() != prior + index
                    || times.len() >= MAX_SENDS
                    || times.len() + usize::from(record.remaining) >= usize::from(m.limit)
                {
                    return Err(bad());
                }
                match projected[times.len()] {
                    Some(at) if at != record.at => return Err(bad()),
                    None => missing.push(times.len()),
                    _ => (),
                }
                times.push(record.at);
            }
        }
        if projected[times.len()..].iter().any(Option::is_some) || times.windows(2).any(|w| w[0] > w[1]) {
            return Err(bad());
        }
        Ok(Self { member, times, missing })
    }

    fn permit(&self, now: u64) -> SendPermit {
        if self.times.len() >= self.member.as_ref().map_or(MAX_SENDS, |m| usize::from(m.limit)) {
            return SendPermit::Exhausted;
        }
        if let Some(last) = self.times.last()
            && now.checked_sub(*last).is_none_or(|delta| delta < BACKOFF_MS[self.times.len() - 1])
        {
            return SendPermit::Backoff;
        }
        SendPermit::Ready
    }
}

fn forward_name(id: Hash64) -> String {
    format!("funded-forward-{id}")
}

fn forwarded(root: &Path, tx: &Transaction) -> io::Result<bool> {
    let Some(bytes) = bounded_packet(&root.join(forward_name(tx.id())), 64).map_err(journal_error)? else { return Ok(false) };
    if bytes.as_slice() != signed_hash(tx)?.as_byte_slice() {
        return Err(bad());
    }
    Ok(true)
}

// The extra authority does not own a second send counter. Its local
// projection only protects against losing the holder's actual decision.
pub(in crate::palw_tb1_holder::successor_exchange::funding) fn forward(
    holder: &Path,
    signer: &Path,
    tx: &Transaction,
    publish: bool,
) -> io::Result<()> {
    if holder == signer {
        return Ok(());
    }
    if publish || forwarded(signer, tx)? {
        let hash = signed_hash(tx)?;
        if History::read(holder, tx.id(), hash)?.times.is_empty() {
            return Err(bad());
        }
        if publish {
            retain_once(signer, &forward_name(tx.id()), hash.as_byte_slice()).map_err(journal_error)?;
        }
    }
    Ok(())
}

pub(super) fn attempted(root: &Path, tx: &Transaction) -> io::Result<bool> {
    let local = History::read(root, tx.id(), signed_hash(tx)?)?;
    Ok(forwarded(root, tx)? || !local.times.is_empty())
}

pub(super) fn inspect(root: &Path, tx: &Transaction, now: u64) -> io::Result<SendPermit> {
    Ok(History::read(root, tx.id(), signed_hash(tx)?)?.permit(now))
}

fn group(members: &[(Hash64, Hash64)]) -> io::Result<Hash64> {
    Ok(Hash64::from_bytes(digest(&borsh::to_vec(&(b"PALW-GROUP-SEND-1", members))?)))
}

fn evaluate(root: &Path, txs: &[&Transaction], now: u64, limit: usize, target: Option<(Hash64, &str)>) -> io::Result<SendPermit> {
    if txs.is_empty() || !(1..=MAX_SENDS).contains(&limit) {
        return Err(bad());
    }
    let mut ids = BTreeSet::new();
    let mut members = Vec::with_capacity(txs.len());
    for tx in txs {
        if !ids.insert(tx.id()) {
            return Err(bad());
        }
        members.push((tx.id(), signed_hash(tx)?));
    }
    let group = group(&members)?;
    let mut rows = Vec::with_capacity(members.len());
    let mut next = None;
    let mut maximum_used = 0usize;
    let mut permit = SendPermit::Ready;
    for (position, (txid, witness)) in members.into_iter().enumerate() {
        let history = History::read(root, txid, witness)?;
        let attempts = match history.member.as_ref() {
            Some(m) => {
                if m.group != group
                    || usize::from(m.limit) != limit
                    || m.position != position as u64
                    || m.width != txs.len() as u64
                    || target.is_some_and(|(_, destination)| m.destination != destination)
                {
                    return Err(bad());
                }
                history.times.len() - usize::from(m.prior)
            }
            None => 0,
        };
        if next.replace(attempts).is_some_and(|old| old != attempts) {
            return Err(bad());
        }
        maximum_used = maximum_used.max(history.times.len());
        match history.permit(now) {
            SendPermit::Exhausted => permit = SendPermit::Exhausted,
            SendPermit::Backoff if permit == SendPermit::Ready => permit = SendPermit::Backoff,
            _ => (),
        }
        rows.push((txid, witness, history));
    }
    let index = next.ok_or_else(bad)?;
    // Missing every membership pin cannot convert an existing attempt to
    // a first send. The identity includes the original order and witnesses.
    if index == 0 && load::<Attempt>(root, &attempt_name(group, 0))?.is_some() {
        return Err(bad());
    }
    if maximum_used >= limit {
        permit = SendPermit::Exhausted;
    }
    let Some((parent, destination)) = target else { return Ok(permit) };
    if destination.is_empty() || destination.len() > 255 {
        return Err(bad());
    }
    if permit != SendPermit::Ready {
        return Ok(permit);
    }
    for (position, (txid, witness, history)) in rows.iter().enumerate() {
        if history.member.is_none() {
            let pin = Member {
                tag: *b"PALWMEM1",
                txid: *txid,
                witness: *witness,
                group,
                position: position as u64,
                width: rows.len() as u64,
                destination: destination.to_owned(),
                prior: history.times.len() as u8,
                limit: limit as u8,
                prefix: prefix(&history.times)?,
            };
            save(root, &pin_name(*txid), &pin)?;
        }
        for &slot in &history.missing {
            retain_once(root, &projection(*witness, slot), &history.times[slot].to_le_bytes()).map_err(journal_error)?;
        }
    }
    // From here the whole attempt counts, including an interrupted or
    // unanswered send. No caller receives Ready before every write is durable.
    let record = Attempt {
        tag: *b"PALWATT1",
        group,
        destination: destination.to_owned(),
        parent: (parent != Hash64::default()).then_some(parent),
        index: index as u8,
        remaining: (limit - maximum_used - 1) as u8,
        at: now,
    };
    save(root, &attempt_name(group, index), &record)?;
    for (_, witness, history) in rows {
        retain_once(root, &projection(witness, history.times.len()), &now.to_le_bytes()).map_err(journal_error)?;
    }
    Ok(SendPermit::Ready)
}

pub(super) fn reserve(root: &Path, txs: &[&Transaction], now: u64, parent: Hash64, destination: &str) -> io::Result<SendPermit> {
    evaluate(root, txs, now, MAX_SENDS, Some((parent, destination)))
}

pub(super) fn ready(root: &Path, txs: &[Transaction], now: u64) -> io::Result<bool> {
    Ok(evaluate(root, &txs.iter().collect::<Vec<_>>(), now, MAX_SENDS, None)? == SendPermit::Ready)
}

pub(super) fn key(root: &Path, tx: &Transaction, now: u64, sender: KeySender, parent: Option<Hash64>) -> io::Result<SendPermit> {
    let (limit, destination) = match sender {
        KeySender::Primary => (MAX_SENDS - 2, "key-primary"),
        KeySender::Relay => (2, "key-relay"),
    };
    evaluate(root, &[tx], now, limit, parent.map(|tip| (tip, destination)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primary_and_relay_persist_the_selected_parent_without_refunding_a_reorg() {
        let tx = Transaction::new(0, vec![], vec![], 0, kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![1; 21]);
        let id = group(&[(tx.id(), signed_hash(&tx).unwrap())]).unwrap();
        for (sender, destination, limit) in [(KeySender::Primary, "key-primary", 3usize), (KeySender::Relay, "key-relay", 2)] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            for index in 0..limit {
                let parent = Hash64::from_u64_word(50 + index as u64);
                let now = (index as u64 + 1) * 10_000;
                assert_eq!(reserve_key_at(root, &tx, now, sender, parent).unwrap(), SendPermit::Ready);
                let record: Attempt = load(root, &attempt_name(id, index)).unwrap().unwrap();
                assert_eq!(record.parent, Some(parent));
                assert_eq!(record.destination, destination);
                assert_eq!(usize::from(record.remaining), limit - index - 1);
                assert_eq!(record.at, now);
            }
            let other = Hash64::from_u64_word(88);
            assert_eq!(reserve_key_at(root, &tx, u64::MAX, sender, other).unwrap(), SendPermit::Exhausted);
            assert!(reserve_send_at(root, &tx, u64::MAX, other, "holder").is_err());
            assert!(!root.join(attempt_name(id, limit)).exists());
        }
    }
}
