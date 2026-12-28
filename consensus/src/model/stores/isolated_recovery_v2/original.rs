//! Local original bytes for a registered isolated branch. These rows cannot
//! certify ancestry, eligibility, charges or signatures. Replay always uses
//! the independently authenticated source and compares canonical bytes.
use super::*;
use kaspa_consensus_core::palw_mode_v2::PALW_STANDARD_TX_BYTES;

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

impl Journal {
    pub(super) fn append_original(&self, batch: &mut WriteBatch, origin: Origin, tx: &Transaction) -> io::Result<()> {
        let k = key(origin.accepting);
        if self.db.get_pinned(&k).map_err(io::Error::other)?.is_some() {
            return Err(invalid());
        }
        if self.retains_originals()? {
            batch.put(k, encode(origin, tx)?);
        }
        Ok(())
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
        check(origin, &tx, effect)
    }

    pub(super) fn match_original(&self, origin: Origin, tx: &Transaction) -> io::Result<()> {
        let expected = self.retains_originals()?.then(|| encode(origin, tx)).transpose()?;
        let saved = self.db.get_pinned(key(origin.accepting)).map_err(io::Error::other)?;
        if saved.as_deref() != expected.as_deref() {
            return Err(invalid());
        }
        Ok(())
    }

    pub(super) fn remove_original(&self, batch: &mut WriteBatch, origin: Origin, tx: &Transaction) -> io::Result<()> {
        self.match_original(origin, tx)?;
        if self.retains_originals()? {
            batch.delete(key(origin.accepting));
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
