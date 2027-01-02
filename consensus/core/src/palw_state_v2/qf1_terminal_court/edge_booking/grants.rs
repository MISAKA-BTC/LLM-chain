//! The exact transaction ID is invariant under addition of the witness.
//! Each approval is associated with one canonical, ordered book input.
//! The normal script, maturity, fee, DNS and double-spend rules still run.
use super::{Book, HolderBudget, REPLAY_TAG, invalid};
use crate::palw_tb1::common_role::handover::generation::edge_contract::anchor::fees::consistency::{Duty, PACKET_BYTES};
use crate::{
    Hash64,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionOutpoint},
};
use std::{collections::BTreeMap, io};

pub(super) const TAG: &[u8; 8] = b"TB1EBL03";
// A whole lineage is either exact IDs or selected-phase commitments.
// In particular, an EBL04 digest must never pass the EBL03 ID check.
pub(super) const SCOPED: &[u8; 8] = b"TB1EBL04";

fn version(raw: &[u8]) -> Option<&'static [u8; 8]> {
    [TAG, SCOPED].into_iter().find(|tag| raw.starts_with(*tag))
}

type Key = ([u8; 64], u32);
type Grants = BTreeMap<Key, Hash64>;

pub(super) fn split(raw: &[u8]) -> io::Result<(&[u8], Option<&[u8]>)> {
    let Some(tag) = version(raw) else { return Ok((raw, None)) };
    let rest = &raw[tag.len()..];
    let (n, rest) = rest.split_first_chunk::<2>().ok_or_else(invalid)?;
    let count = u16::from_le_bytes(*n) as usize;
    if count == 0 || count > crate::palw_tb1::common_role::handover::generation::edge_contract::book::MAX_COINS {
        return Err(invalid());
    }
    let (ids, inner) = rest.split_at_checked(count * 64).ok_or_else(invalid)?;
    if !inner.starts_with(REPLAY_TAG) || ids.chunks_exact(64).any(|id| id == [0; 64]) {
        return Err(invalid());
    }
    Ok((inner, Some(ids)))
}

fn grants(raw: &[u8], book: &Book) -> io::Result<Grants> {
    let (_, ids) = split(raw)?;
    let Some(ids) = ids else { return Ok(Grants::new()) };
    if ids.len() != book.locked_inputs().len() * 64 {
        return Err(invalid());
    }
    book.locked_inputs()
        .zip(ids.chunks_exact(64))
        .map(|(key, id)| Ok((key, Hash64::from_bytes(id.try_into().map_err(|_| invalid())?))))
        .collect()
}

pub(super) fn preserves(old: &[u8], prior: &Book, new: &[u8], book: &Book) -> io::Result<()> {
    if version(old) != version(new) {
        return Err(invalid());
    }
    let retained = grants(old, prior)?;
    let next = grants(new, book)?;
    if retained.iter().any(|(point, id)| next.get(point) != Some(id)) {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn encode(raw: &[u8], book: &Book, prior: Option<(&[u8], &Book)>, budget: &HolderBudget<'_>) -> io::Result<Vec<u8>> {
    let mut by_coin = match prior {
        Some((old, b)) if old.starts_with(TAG) => grants(old, b)?,
        Some(_) => return Err(invalid()),
        None => Grants::new(),
    };
    for quote in budget.quotes {
        let tx = quote.unsigned;
        let [input] = tx.inputs.as_slice() else { return Err(invalid()) };
        let p = input.previous_outpoint;
        if !tx.id_is_current()
            || tx.id() == Hash64::default()
            || by_coin.insert((p.transaction_id.as_bytes(), p.index), tx.id()).is_some()
        {
            return Err(invalid());
        }
    }
    wrap(TAG, raw, book, by_coin)
}

pub(super) fn encode_scoped(
    raw: &[u8],
    book: &Book,
    prior: Option<(&[u8], &Book)>,
    scopes: &[(TransactionOutpoint, Hash64)],
) -> io::Result<Vec<u8>> {
    let mut by_coin = match prior {
        Some((old, b)) if old.starts_with(SCOPED) => grants(old, b)?,
        Some(_) => return Err(invalid()),
        None => Grants::new(),
    };
    if scopes.is_empty() {
        return Err(invalid());
    }
    for &(point, digest) in scopes {
        if digest == Hash64::default() || by_coin.insert((point.transaction_id.as_bytes(), point.index), digest).is_some() {
            return Err(invalid());
        }
    }
    wrap(SCOPED, raw, book, by_coin)
}

fn wrap(tag: &[u8; 8], raw: &[u8], book: &Book, by_coin: Grants) -> io::Result<Vec<u8>> {
    if by_coin.is_empty() || by_coin.len() != book.locked_inputs().len() || !raw.starts_with(REPLAY_TAG) {
        return Err(invalid());
    }
    let mut out = tag.to_vec();
    out.extend(u16::try_from(by_coin.len()).map_err(|_| invalid())?.to_le_bytes());
    for coin in book.locked_inputs() {
        out.extend(by_coin.get(&coin).ok_or_else(invalid)?.as_byte_slice());
    }
    out.extend_from_slice(raw);
    Ok(out)
}

/// Immutable selected-parent information, never decoded from the candidate.
#[derive(Clone, Debug)]
struct Live {
    keys: Box<[[u8; 2592]; 4]>,
    windows: Vec<(Hash64, Hash64)>,
}

impl Live {
    fn permits(&self, digest: Hash64, tx: &Transaction, signed: bool) -> bool {
        if tx.payload.len() != PACKET_BYTES {
            return false;
        }
        let Some(&(round, cut)) = self.windows.iter().find(|(round, _)| round.as_byte_slice() == &tx.payload[8..72]) else {
            return false;
        };
        let Some(dealer) = tx.payload[136..140].try_into().ok().map(u32::from_be_bytes) else { return false };
        let Some(sender) = tx.payload[140..144].try_into().ok().map(u32::from_be_bytes) else { return false };
        Duty::new(round, dealer as usize, sender as usize).is_some_and(|d| d.matches(digest, cut, &self.keys, tx, signed))
    }
}

/// The script engine still verifies the actual input witness. A scoped
/// cohort never falls through to the exact-ID comparison.
#[derive(Default, Debug, Clone)]
pub struct Tb1FeeGrants(
    Grants, Option<std::sync::Arc<Live>>,
    // Local UTXO pass only. Keep new bond declarations excluded while
    // waiting for the combined authorization budget. Never persisted.
    Option<std::collections::HashSet<TransactionOutpoint>>,
);
impl Tb1FeeGrants {
    pub(super) fn read(raw: &[u8], book: &Book) -> io::Result<Self> {
        if raw.starts_with(SCOPED) {
            return Err(invalid());
        }
        Ok(Self(grants(raw, book)?, None, None))
    }
    pub(super) fn live(
        raw: &[u8],
        book: &Book,
        keys: [[u8; 2592]; 4],
        windows: Vec<(Hash64, Hash64)>,
        current: &std::collections::HashSet<TransactionOutpoint>,
    ) -> io::Result<Self> {
        if !raw.starts_with(SCOPED)
            || windows.is_empty()
            || windows.len() > 3
            || windows.iter().any(|(r, c)| *r == Hash64::default() || *c == Hash64::default())
        {
            return Err(invalid());
        }
        let mut selected = grants(raw, book)?;
        selected.retain(|(id, index), _| current.contains(&TransactionOutpoint::new(Hash64::from_bytes(*id), *index)));
        if selected.len() != current.len() {
            return Err(invalid());
        }
        Ok(Self(selected, Some(std::sync::Arc::new(Live { keys: Box::new(keys), windows })), None))
    }
    /// The checked direct receipt contains the exact authenticated Start
    /// transaction. The block which accepts it still runs UTXO validation.
    pub fn with_initial_start(
        mut self,
        state: &crate::palw_state_v2::PalwChainStateV2,
        params: &crate::config::params::Params,
        daa: u64,
    ) -> io::Result<Self> {
        let holds = crate::palw_tb1::direct::funding::read(params,state,daa)?;
        if holds.points().is_empty() { return Ok(self); }
        self.exclude(&holds.points().iter().copied().collect());
        if let Some((payer, id)) = holds.selected() {
            if self.1.is_some() || self.2.is_some() || id == Hash64::default()
                || crate::palw_tb1::direct::fee_conflict(state, &[payer])?
            {
                return Err(invalid());
            }
            self.0.insert((payer.transaction_id.as_bytes(),payer.index),id);
        }
        Ok(self)
    }
    pub fn deferred_for_auth() -> Self {
        Self(Grants::new(), None, Some(Default::default()))
    }
    pub fn deferred_exclusions(&self) -> Option<&std::collections::HashSet<TransactionOutpoint>> {
        self.2.as_ref()
    }
    /// A delayed fee review must retain exclusions through the actual
    /// verification. The UTXO context owns the matching memory reservation.
    pub fn try_reserve_deferred_exclusions(&mut self, count: usize) -> Result<(), std::collections::TryReserveError> {
        if let Some(deferred) = self.2.as_mut() {
            deferred.try_reserve(count)?;
        }
        Ok(())
    }
    pub fn exclude(&mut self, points: &std::collections::HashSet<TransactionOutpoint>) {
        if let Some(deferred) = self.2.as_mut() {
            deferred.extend(points.iter().copied());
            return;
        }
        for p in points {
            self.0.remove(&(p.transaction_id.as_bytes(), p.index));
        }
    }
    /// Pre-signing check only. Never use this to admit a spend.
    pub fn permits_unsigned(&self, tx: &Transaction) -> bool {
        self.matches(tx, false)
    }
    pub fn permits(&self, tx: &Transaction) -> bool {
        self.matches(tx, true)
    }
    fn matches(&self, tx: &Transaction, signed: bool) -> bool {
        let [input] = tx.inputs.as_slice() else { return false };
        let p = input.previous_outpoint;
        let Some(&digest) = self.0.get(&(p.transaction_id.as_bytes(), p.index)) else { return false };
        if let Some(live) = &self.1 {
            return live.permits(digest, tx, signed);
        }
        digest == tx.id()
            && tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
            && input.sig_op_count == 1
            && input.signature_script.is_empty() != signed
            && tx.id_is_current()
    }
}

#[cfg(test)]
mod tests {
    use super::super::anchor::fees::HolderQuote;
    use super::*;
    use crate::palw_tb1::common_role::handover::generation::edge_contract::book::Slot;
    use crate::{
        mldsa87_primitives::p2pkh_mldsa87_spk,
        tx::{TransactionInput, TransactionOutput},
    };

    fn quote(tx: &Transaction) -> HolderQuote<'_> {
        HolderQuote {
            reservation: Hash64::from_bytes([7; 64]),
            payer_address: Hash64::from_bytes([8; 64]),
            packet: &tx.payload,
            unsigned: tx,
            fee: 2,
            change: 9,
            cap: 3,
        }
    }

    #[test]
    fn only_current_consistent_cut_can_unlock_the_reserved_input() {
        use crate::palw_tb1::vss_public::{COMMON_PUBLIC_CONTEXT, VssBroadcast, common_broadcast_message};
        use libcrux_ml_dsa::ml_dsa_87;
        let id = |n| Hash64::from_bytes([n; 64]);
        let point = TransactionOutpoint::new(id(1), 9);
        let key = ml_dsa_87::generate_key_pair([28; 32]);
        let mut keys = [[0; 2592]; 4];
        keys[1].copy_from_slice(key.verification_key.as_slice());
        let mut packet = common_broadcast_message(&id(5).as_bytes(), 2, 1, id(6), VssBroadcast::Consistent);
        let sig = ml_dsa_87::sign(&key.signing_key, &packet, COMMON_PUBLIC_CONTEXT, [0; 32]).unwrap();
        packet.extend_from_slice(sig.as_slice());
        let mut tx = Transaction::new(
            crate::constants::TX_VERSION,
            vec![TransactionInput::new(point, vec![], crate::constants::MAX_TX_IN_SEQUENCE_NUM, 1)],
            vec![TransactionOutput::new(9, p2pkh_mldsa87_spk(&[8; 64]))],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            packet,
        );
        let digest = Duty::new(id(5), 2, 1).unwrap().commitment(point, id(8), 9, 0).unwrap();
        let mut book = Book::new([1; 9]).unwrap();
        book.reserve([9; 64], &[Slot { start: 4, end: 5, load: [1; 9] }], &[([1; 64], 9)]).unwrap();
        let raw = encode_scoped(REPLAY_TAG, &book, None, &[(point, digest)]).unwrap();
        let active = [point].into_iter().collect();
        let live = |cut, points| Tb1FeeGrants::live(&raw, &book, keys, vec![(id(5), cut)], points).unwrap();
        let mut grants = live(id(6), &active);
        assert!(grants.permits_unsigned(&tx));
        assert!(!grants.permits(&tx));
        tx.inputs[0].signature_script.push(1);
        assert!(grants.permits(&tx));
        assert!(!live(id(7), &active).permits(&tx));
        let empty = Default::default();
        assert!(!live(id(6), &empty).permits(&tx));
        assert!(live(id(6), &active).permits(&tx));
        grants.exclude(&active);
        assert!(!grants.permits(&tx));
    }

    #[test]
    fn scoped_history_preserves_each_input_without_granting_transaction_ids() {
        let point = |index| TransactionOutpoint::new(Hash64::from_bytes([1; 64]), index);
        let reserve = |b: &mut Book, n: u8| {
            b.reserve([n; 64], &[Slot { start: n.into(), end: u64::from(n) + 1, load: [1; 9] }], &[([1; 64], n.into())]).unwrap()
        };
        let mut book = Book::new([1; 9]).unwrap();
        reserve(&mut book, 9);
        let first = (point(9), Hash64::from_bytes([6; 64]));
        let second = (point(2), Hash64::from_bytes([7; 64]));
        let old = encode_scoped(REPLAY_TAG, &book, None, &[first]).unwrap();
        assert!(Tb1FeeGrants::read(&old, &book).is_err());
        let mut next = book.clone();
        reserve(&mut next, 2);
        let prior = Some((old.as_slice(), &book));
        let new = encode_scoped(REPLAY_TAG, &next, prior, &[second]).unwrap();
        preserves(&old, &book, &new, &next).unwrap();
        assert_eq!(split(&new).unwrap().0, REPLAY_TAG);
        assert_eq!(grants(&new, &next).unwrap()[&([1; 64], 9)], first.1);
        assert_eq!(grants(&old, &book).unwrap().len(), 1);
        assert!(encode_scoped(REPLAY_TAG, &next, prior, &[first, second]).is_err());
        assert!(encode_scoped(REPLAY_TAG, &next, prior, &[(point(2), Hash64::default())]).is_err());
        assert!(encode_scoped(REPLAY_TAG, &next, prior, &[(point(3), second.1)]).is_err());
        let mut changed = new.clone();
        changed[74] ^= 1;
        assert!(preserves(&old, &book, &changed, &next).is_err());
        changed = new.clone();
        changed[..8].copy_from_slice(TAG);
        assert!(preserves(&old, &book, &changed, &next).is_err());
        let mut exact = old.clone();
        exact[..8].copy_from_slice(TAG);
        assert!(encode_scoped(REPLAY_TAG, &next, Some((&exact, &book)), &[second]).is_err());
        assert!(grants(&new[..new.len() - 1], &next).is_err());
    }

    #[test]
    fn fee_grant_matches_only_the_authorized_transaction_and_survives_sorted_insert() {
        let point = |index| TransactionOutpoint::new(Hash64::from_bytes([1; 64]), index);
        let make = |index| {
            Transaction::new(
                0,
                vec![TransactionInput::new(point(index), vec![], u64::MAX, 1)],
                vec![TransactionOutput::new(9, p2pkh_mldsa87_spk(&[8; 64]))],
                0,
                SUBNETWORK_ID_PALW_LIFECYCLE,
                0,
                b"TB1VSP03".to_vec(),
            )
        };
        let mut first = make(9);
        let mut second = make(2);
        let mut book = Book::new([1; 9]).unwrap();
        let reserve = |b: &mut Book, n: u8| {
            b.reserve([n; 64], &[Slot { start: n as u64, end: n as u64 + 1, load: [1; 9] }], &[([1; 64], n as u32)]).unwrap()
        };
        reserve(&mut book, 9);
        let old = encode(REPLAY_TAG, &book, None, &HolderBudget { quotes: &[quote(&first)], total_cap: 4 }).unwrap();
        let mut next = book.clone();
        reserve(&mut next, 2);
        let new = encode(REPLAY_TAG, &next, Some((&old, &book)), &HolderBudget { quotes: &[quote(&second)], total_cap: 4 }).unwrap();
        preserves(&old, &book, &new, &next).unwrap();
        let mut bad = new.clone();
        bad[10 + 64] ^= 1;
        assert!(preserves(&old, &book, &bad, &next).is_err());
        assert!(preserves(&old, &book, REPLAY_TAG, &next).is_err());
        assert!(Tb1FeeGrants::read(&new, &book).is_err());
        assert!(Tb1FeeGrants::read(&new[..new.len() - 1], &next).is_err());
        let mut grants = Tb1FeeGrants::read(&new, &next).unwrap();
        assert!(!grants.permits(&first));
        assert!(grants.permits_unsigned(&first) && grants.permits_unsigned(&second));
        let mut pending = Tb1FeeGrants::deferred_for_auth();
        assert!(!pending.permits_unsigned(&first) && !pending.permits_unsigned(&second));
        pending.exclude(&[first.inputs[0].previous_outpoint].into());
        let mut reopened = Tb1FeeGrants::read(&new, &next).unwrap();
        reopened.exclude(pending.deferred_exclusions().unwrap());
        assert!(!reopened.permits_unsigned(&first) && reopened.permits_unsigned(&second));
        assert!(reopened.deferred_exclusions().is_none());
        first.inputs[0].signature_script = vec![1];
        second.inputs[0].signature_script = vec![2];
        assert!(grants.permits(&first) && grants.permits(&second));
        assert!(!grants.permits_unsigned(&first));
        for change in 0..5 {
            let mut tx = first.clone();
            match change {
                0 => tx.payload.push(1),
                1 => tx.outputs[0].value += 1,
                2 => tx.inputs[0].sig_op_count = 0,
                3 => tx.inputs[0].previous_outpoint = point(5),
                _ => tx.inputs.push(tx.inputs[0].clone()),
            }
            assert!(!grants.permits(&tx));
            tx.inputs[0].signature_script.clear();
            assert!(!grants.permits_unsigned(&tx));
            tx.finalize();
            assert!(!grants.permits_unsigned(&tx));
            tx.inputs[0].signature_script = vec![1];
            assert!(!grants.permits(&tx));
        }
        grants.exclude(&[point(9)].into_iter().collect());
        assert!(!grants.permits(&first) && grants.permits(&second));
        let restored = Tb1FeeGrants::read(&old, &book).unwrap();
        assert!(restored.permits(&first) && !restored.permits(&second));
        assert!(!Tb1FeeGrants::read(REPLAY_TAG, &book).unwrap().permits(&first));
    }
}
