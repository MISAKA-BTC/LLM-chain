//! The exact transaction ID is invariant under addition of the witness.
//! Each approval is associated with one canonical, ordered book input.
//! The normal script, maturity, fee, DNS and double-spend rules still run.
use super::{Book, HolderBudget, REPLAY_TAG, invalid};
use crate::{
    Hash64,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionOutpoint},
};
use std::{collections::BTreeMap, io};

pub(super) const TAG: &[u8; 8] = b"TB1EBL03";
type Key = ([u8; 64], u32);
type Grants = BTreeMap<Key, Hash64>;

pub(super) fn split(raw: &[u8]) -> io::Result<(&[u8], Option<&[u8]>)> {
    let Some(rest) = raw.strip_prefix(TAG) else { return Ok((raw, None)) };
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
    if old.starts_with(TAG) != new.starts_with(TAG) {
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
    if by_coin.is_empty() || by_coin.len() != book.locked_inputs().len() || !raw.starts_with(REPLAY_TAG) {
        return Err(invalid());
    }
    let mut out = TAG.to_vec();
    out.extend(u16::try_from(by_coin.len()).map_err(|_| invalid())?.to_le_bytes());
    for coin in book.locked_inputs() {
        out.extend(by_coin.get(&coin).ok_or_else(invalid)?.as_byte_slice());
    }
    out.extend_from_slice(raw);
    Ok(out)
}

/// Only an exact, one-input ordinary holder transaction. A signature is
/// required here for shape and checked independently by the script engine.
#[derive(Default, Debug, Clone)]
pub struct Tb1FeeGrants(Grants);
impl Tb1FeeGrants {
    pub(super) fn read(raw: &[u8], book: &Book) -> io::Result<Self> {
        Ok(Self(grants(raw, book)?))
    }
    pub fn exclude(&mut self, points: &std::collections::HashSet<TransactionOutpoint>) {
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
        self.0.get(&(p.transaction_id.as_bytes(), p.index)) == Some(&tx.id())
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
