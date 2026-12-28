//! A signed journal and its input hold can both outlive a transport attempt.
//! Keep positive evidence of preparation AND an independent one-use claim in
//! the enrolled book. Neither a missing link nor an old journal is a grant.
use super::{Mode, invalid, shared::{RequiredHold, occupied_read_only}, wallet::digest};
use kaspa_consensus_core::{Hash64, tx::Transaction};
use sha2::{Digest, Sha256};
use std::{io, path::Path};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryEvidence {
    Missing,
    Prepared,
    Consumed,
}

pub struct PaymentDelivery {
    prepared: RequiredHold,
    consumed: RequiredHold,
}

impl PaymentDelivery {
    fn key(genesis: Hash64, operation: Hash64, stage: &str) -> io::Result<Hash64> {
        digest(&("wallet/delivery/v1", genesis, operation, stage))
    }

    /// Check before reserving or signing a *new* payment. A previous
    /// rejection may have released the inputs but never its attempt.
    pub fn check_new(root: &Path, genesis: Hash64, operation: Hash64) -> io::Result<()> {
        for stage in ["prepared", "consumed"] {
            if occupied_read_only(root, &Self::key(genesis, operation, stage)?.as_bytes())? {
                return Err(invalid());
            }
        }
        Ok(())
    }

    /// The immutable original operation chooses the keys, the full signed
    /// bytes choose their owner. Changing the signature must not free a slot.
    pub fn new(genesis: Hash64, operation: Hash64, tx: &Transaction) -> io::Result<Self> {
        if genesis == Hash64::default() || operation == Hash64::default() || !tx.id_is_current()
            || tx.inputs.is_empty() || tx.inputs.iter().any(|i| i.signature_script.is_empty())
        {
            return Err(invalid());
        }
        let signed: [u8; 32] = Sha256::digest(borsh::to_vec(tx)?).into();
        let marker = |stage: &str| -> io::Result<RequiredHold> {
            let key = Self::key(genesis, operation, stage)?;
            let owner = digest(&("wallet/delivery-original/v1", key, tx.id(), signed))?;
            Ok(RequiredHold { owner, keys: vec![key] })
        };
        Ok(Self { prepared: marker("prepared")?, consumed: marker("consumed")? })
    }

    fn present(root: &Path, hold: &RequiredHold) -> io::Result<bool> {
        if !occupied_read_only(root, &hold.keys[0].as_bytes())? {
            return Ok(false);
        }
        hold.verify(root)?;
        Ok(true)
    }

    pub fn evidence(&self, root: &Path) -> io::Result<DeliveryEvidence> {
        let prepared = Self::present(root, &self.prepared)?;
        Ok(if Self::present(root, &self.consumed)? {
            DeliveryEvidence::Consumed
        } else if prepared {
            DeliveryEvidence::Prepared
        } else {
            DeliveryEvidence::Missing
        })
    }

    /// Only the original writer, immediately after durably sealing the
    /// signed bytes. Never called from a restart or a backup import.
    pub fn record_original(&self, root: &Path) -> io::Result<()> {
        if self.evidence(root)? != DeliveryEvidence::Missing {
            return Err(invalid());
        }
        self.prepared.prepare(root, Mode::Fresh)?.commit()
    }

    /// Only the winner of Fresh may enter the transport. No network work
    /// occurs under a book lock. An uncertain commit never permits sending.
    pub fn consume(&self, root: &Path) -> io::Result<()> {
        self.prepared.verify(root)?;
        self.consumed.prepare(root, Mode::Fresh)?.commit()?;
        // Re-resolve the enrolled volume after the durable transition.
        // Losing either side of the pair cannot authorize a transport.
        self.prepared.verify(root)?;
        self.consumed.verify(root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{subnets::SUBNETWORK_ID_NATIVE, tx::{TransactionInput, TransactionOutpoint}};
    use crate::shared::{initialize, enroll};

    #[test]
    fn payment_delivery_follows_enrollment_and_stale_prepare_never_renews_it() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let [left, right, common] = ["left", "right", "book"].map(|s| tmp.path().join(s));
        let h = Hash64::from_u64_word;
        let input = TransactionInput::new(TransactionOutpoint::new(h(1), 0), vec![1], 0, 1);
        let tx = Transaction::new(0, vec![input], vec![], 0, SUBNETWORK_ID_NATIVE, 0, vec![]);
        let restored = || PaymentDelivery::new(h(2), h(3), &tx);
        assert_eq!(restored()?.evidence(&left)?, DeliveryEvidence::Missing);
        assert!(restored()?.consume(&left).is_err());
        restored()?.record_original(&left)?;
        assert!(restored()?.record_original(&left).is_err());
        let header = initialize(&common, 2)?;
        assert!(!enroll(&left, &common, header.book, 0, |_| Ok(vec![]))?);
        assert!(restored()?.consume(&left).is_err());
        assert!(enroll(&right, &common, header.book, 1, |_| Ok(vec![]))?);
        assert!(restored()?.consume(&right).is_err());
        let stale = restored()?;
        assert_eq!(stale.evidence(&left)?, DeliveryEvidence::Prepared);
        let mut changed = tx.clone();
        changed.inputs[0].signature_script[0] = 2;
        assert_eq!(changed.id(), tx.id());
        let other = PaymentDelivery::new(h(2), h(3), &changed)?;
        assert!(other.evidence(&left).is_err());
        assert!(other.consume(&left).is_err());
        let start = std::sync::Barrier::new(2);
        let race = || {
            start.wait();
            stale.consume(&left)
        };
        let (first, second) = std::thread::scope(|s| {
            let other = s.spawn(race);
            let first = race();
            (first, other.join().unwrap())
        });
        assert_ne!(first.is_ok(), second.is_ok());
        assert!(stale.consume(&left).is_err());
        assert_eq!(restored()?.evidence(&left)?, DeliveryEvidence::Consumed);
        assert!(restored()?.record_original(&right).is_err());
        let consumed_key = stale.consumed.keys[0].as_bytes();
        std::fs::remove_file(common.join(crate::name(&consumed_key)))?;
        assert!(restored()?.evidence(&left).is_err());
        assert!(restored()?.consume(&left).is_err());
        assert!(PaymentDelivery::check_new(&left, h(2), h(3)).is_err());
        crate::repair_links(&left)?;
        assert_eq!(restored()?.evidence(&left)?, DeliveryEvidence::Consumed);
        assert!(restored()?.consume(&left).is_err());
        assert_eq!(PaymentDelivery::new(h(4), h(3), &tx)?.evidence(&left)?, DeliveryEvidence::Missing);
        Ok(())
    }
}
