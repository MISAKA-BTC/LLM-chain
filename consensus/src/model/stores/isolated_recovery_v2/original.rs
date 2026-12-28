//! Local original bytes for a registered isolated branch. These rows cannot
//! certify ancestry, eligibility, charges or signatures. Replay always uses
//! the independently authenticated source and compares canonical bytes.
use super::*;
use kaspa_consensus_core::hashing::tx::hash;
use kaspa_consensus_core::palw_mode_v2::PALW_STANDARD_TX_BYTES;
use registration::Layout;

pub(super) const REVERSE: &[u8] = b"isolated/PQ02/tx/";
pub(super) fn reverse(id: Hash64) -> Vec<u8> {
    [REVERSE, id.as_byte_slice()].concat()
}

pub(super) const ORIGINAL: &[u8] = b"isolated/PQ02/original/";

pub(super) fn key(id: Hash64) -> Vec<u8> {
    [ORIGINAL, id.as_byte_slice()].concat()
}

fn encode(origin: Origin, tx: &Transaction) -> io::Result<Vec<u8>> {
    if !tx.id_is_current() || borsh::object_length(tx)? as u64 > PALW_STANDARD_TX_BYTES {
        return Err(invalid());
    }
    borsh::to_vec(&(origin, tx))
}

// Exact payload identity and the signed registration scope travel
// together. The native txid alone does not include the signatures.
pub(super) struct Copies {
    pub block: Hash64,
    pub txid: Hash64,
    pub forward: Option<Vec<u8>>,
    pub inverse: Option<Vec<u8>>,
}

impl Copies {
    pub fn new(layout: Layout, origin: Origin, tx: &Transaction) -> io::Result<Self> {
        let forward = (layout != Layout::External).then(|| encode(origin, tx)).transpose()?;
        let inverse = match layout {
            Layout::Indexed(scope) => Some(borsh::to_vec(&(scope, origin, hash(tx)))?),
            _ => None,
        };
        Ok(Self { block: origin.accepting, txid: tx.id(), forward, inverse })
    }

    pub fn check(&self, journal: &Journal) -> io::Result<Gaps> {
        let forward = journal.db.get_pinned(key(self.block)).map_err(io::Error::other)?;
        let inverse = journal.db.get_pinned(reverse(self.txid)).map_err(io::Error::other)?;
        self.compare(forward.as_deref(), inverse.as_deref())
    }

    fn compare(&self, forward: Option<&[u8]>, inverse: Option<&[u8]>) -> io::Result<Gaps> {
        Ok(Gaps { forward: missing(self.forward.as_deref(), forward)?, inverse: missing(self.inverse.as_deref(), inverse)? })
    }

    pub fn stage(&self, batch: &mut WriteBatch, gaps: Gaps) -> io::Result<()> {
        if gaps.forward {
            batch.put(key(self.block), self.forward.as_ref().ok_or_else(invalid)?);
        }
        if gaps.inverse {
            batch.put(reverse(self.txid), self.inverse.as_ref().ok_or_else(invalid)?);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Gaps {
    pub forward: bool,
    pub inverse: bool,
}
impl Gaps {
    pub fn any(self) -> bool {
        self.forward || self.inverse
    }
}

fn missing(expected: Option<&[u8]>, saved: Option<&[u8]>) -> io::Result<bool> {
    match (expected, saved) {
        (Some(_), None) => Ok(true),
        (a, b) if a == b => Ok(false),
        _ => Err(invalid()),
    }
}

impl Journal {
    pub(super) fn append_original(&self, batch: &mut WriteBatch, origin: Origin, tx: &Transaction, retired: bool) -> io::Result<()> {
        let copies = Copies::new(self.layout()?, origin, tx)?;
        if self.db.get_pinned(key(origin.accepting)).map_err(io::Error::other)?.is_some()
            || self.db.get_pinned(reverse(tx.id())).map_err(io::Error::other)?.is_some() != (retired && copies.inverse.is_some())
        {
            return Err(invalid());
        }
        copies.stage(batch, Gaps { forward: copies.forward.is_some(), inverse: copies.inverse.is_some() })
    }

    /// Check the stored bytes even on a transport-only read. This verifies
    /// identity. Reopening owner authority still requires a full replay.
    pub(super) fn check_original(&self, origin: Origin, effect: &Effect) -> io::Result<()> {
        let bytes = self.db.get_pinned(key(origin.accepting)).map_err(io::Error::other)?;
        if !self.retains_originals()? {
            return if bytes.is_none() { Ok(()) } else { Err(invalid()) };
        }
        let bytes = bytes.ok_or_else(invalid)?;
        let prefix = borsh::to_vec(&origin)?;
        let body = bytes.strip_prefix(prefix.as_slice()).ok_or_else(invalid)?;
        if body.len() as u64 > PALW_STANDARD_TX_BYTES {
            return Err(invalid());
        }
        let tx: Transaction = borsh::from_slice(body)?;
        if borsh::to_vec(&tx)? != body {
            return Err(invalid());
        }
        check(origin, &tx, effect)?;
        self.match_original(origin, &tx)
    }

    pub(super) fn match_original(&self, origin: Origin, tx: &Transaction) -> io::Result<()> {
        if Copies::new(self.layout()?, origin, tx)?.check(self)?.any() {
            return Err(invalid());
        }
        Ok(())
    }

    pub(super) fn remove_original(&self, batch: &mut WriteBatch, origin: Origin, tx: &Transaction) -> io::Result<()> {
        self.match_original(origin, tx)?;
        let layout = self.layout()?;
        if layout != Layout::External {
            batch.delete(key(origin.accepting));
        }
        if matches!(layout, Layout::Indexed(_)) {
            batch.delete(reverse(tx.id()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        constants::TX_VERSION,
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        tx::{TransactionInput, TransactionOutpoint},
    };

    #[test]
    fn original_includes_signature_and_accepting_position() {
        let h = Hash64::from_u64_word;
        let at = Origin { parent: h(2), accepting: h(3), carrier: h(4), ordinal: 5 };
        let make = |byte| {
            let input = TransactionInput::new(TransactionOutpoint::new(h(6), 0), vec![byte], 0, 1);
            Transaction::new(TX_VERSION, vec![input], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![7])
        };
        let tx = make(1);
        let raw = encode(at, &tx).unwrap();
        assert_ne!(raw, encode(at, &make(2)).unwrap());
        assert_ne!(raw, encode(Origin { ordinal: 6, ..at }, &tx).unwrap());
        assert_ne!(raw, encode(Origin { accepting: h(8), ..at }, &tx).unwrap());
    }

    #[test]
    fn stale_transaction_cache_is_not_an_original() {
        let mut tx = Transaction::new(TX_VERSION, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![7]);
        tx.payload.push(9);
        let h = Hash64::from_u64_word;
        assert!(encode(Origin { parent: h(1), accepting: h(2), carrier: h(3), ordinal: 0 }, &tx).is_err());
    }
}

#[cfg(test)]
mod index_tests {
    use super::*;
    use kaspa_consensus_core::{
        constants::TX_VERSION,
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        tx::{TransactionInput, TransactionOutpoint},
    };
    use registration::Scope;

    fn h(value: u64) -> Hash64 {
        Hash64::from_u64_word(value)
    }
    fn scope() -> Scope {
        Scope { genesis: h(11), owner: h(12), generation: 7, consent: h(14) }
    }
    fn origin() -> Origin {
        Origin { parent: h(20), accepting: h(21), carrier: h(21), ordinal: 3 }
    }
    fn tx(byte: u8) -> Transaction {
        let input = TransactionInput::new(TransactionOutpoint::new(h(1), 0), vec![byte], 0, 1);
        Transaction::new(TX_VERSION, vec![input], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![8])
    }

    #[test]
    fn absent_copy_never_overrides_a_conflicting_peer() {
        let pair = Copies::new(Layout::Indexed(scope()), origin(), &tx(1)).unwrap();
        let (a, b) = (pair.forward.as_deref(), pair.inverse.as_deref());
        assert!(!pair.compare(a, b).unwrap().any());
        assert_eq!(pair.compare(None, b).unwrap(), Gaps { forward: true, inverse: false });
        assert_eq!(pair.compare(a, None).unwrap(), Gaps { forward: false, inverse: true });
        assert_eq!(pair.compare(None, None).unwrap(), Gaps { forward: true, inverse: true });
        assert!(pair.compare(None, Some(&[1])).is_err());
        assert!(pair.compare(Some(&[]), None).is_err());
    }

    #[test]
    fn reverse_index_binds_consent_generation_branch_and_signed_bytes() {
        let old = Copies::new(Layout::Indexed(scope()), origin(), &tx(1)).unwrap();
        for changed in [
            Scope { owner: h(9), ..scope() },
            Scope { genesis: h(6), ..scope() },
            Scope { generation: 8, ..scope() },
            Scope { consent: h(8), ..scope() },
        ] {
            let other = Copies::new(Layout::Indexed(changed), origin(), &tx(1)).unwrap();
            assert!(old.compare(other.forward.as_deref(), other.inverse.as_deref()).is_err());
        }
        let alternate = Origin { accepting: h(30), carrier: h(30), ..origin() };
        for (at, byte) in [(alternate, 1), (Origin { ordinal: 8, ..origin() }, 1), (origin(), 2)] {
            let other = Copies::new(Layout::Indexed(scope()), at, &tx(byte)).unwrap();
            assert_eq!(old.txid, other.txid);
            assert_ne!(old.inverse, other.inverse);
            assert!(old.compare(None, other.inverse.as_deref()).is_err());
        }
    }

    #[test]
    fn original_contract_determines_which_copies_may_be_repaired() {
        let external = Copies::new(Layout::External, origin(), &tx(1)).unwrap();
        let retained = Copies::new(Layout::Retained, origin(), &tx(1)).unwrap();
        let indexed = Copies::new(Layout::Indexed(scope()), origin(), &tx(1)).unwrap();
        assert!(!external.compare(None, None).unwrap().any());
        assert!(external.compare(indexed.forward.as_deref(), None).is_err());
        assert_eq!(retained.compare(None, None).unwrap(), Gaps { forward: true, inverse: false });
        assert!(retained.compare(None, indexed.inverse.as_deref()).is_err());
        assert_eq!(retained.forward, indexed.forward);
    }
}
