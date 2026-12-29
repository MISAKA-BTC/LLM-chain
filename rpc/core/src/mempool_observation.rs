//! A pool lookup is a transient observation of one node. It cannot prove
//! selected acceptance, rejection, permission to send, or release of an input.
use crate::{DiagnosticCode, RetryClass, RpcDiagnostic, RpcError, RpcMempoolEntry, RpcResult};
use kaspa_consensus_core::tx::{Transaction, TransactionId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolObservation {
    Present,
    Missing,
    Unsupported,
    LegacyUnknown,
}

fn mismatch() -> RpcError {
    RpcError::Diagnostic(Box::new(RpcDiagnostic::new(
        DiagnosticCode::Corrupt,
        RetryClass::AfterRecovery,
        "mempool reply differs from the requested transaction, signed bytes or pool".into(),
    )))
}

// The native address query creates one row per distinct script, including
// empty rows. One transaction can be visible to multiple owners, or both
// send and return change. Such copies must describe the same packet.
pub(crate) fn check_inventory(
    addresses: &[crate::RpcAddress],
    include_orphans: bool,
    only_orphans: bool,
    entries: &[crate::RpcMempoolEntryByAddress],
) -> RpcResult<()> {
    use std::collections::{HashMap, HashSet};
    let mut expected: HashSet<_> = addresses.iter().collect();
    if expected.len() != entries.len() {
        return Err(mismatch());
    }
    let mut packets = HashMap::new();
    let owners: HashMap<_, _> =
        entries.iter().enumerate().map(|(index, group)| (kaspa_txscript::pay_to_address_script(&group.address), index)).collect();
    if owners.len() != entries.len() {
        return Err(mismatch());
    }
    let mut outputs = HashSet::new();
    let mut credited = HashSet::new();
    for (index, group) in entries.iter().enumerate() {
        if !expected.remove(&group.address) {
            return Err(mismatch());
        }
        for (receiving, items) in [(false, &group.sending), (true, &group.receiving)] {
            let mut ids = HashSet::new();
            for item in items {
                if (item.is_orphan && !include_orphans) || (!item.is_orphan && only_orphans) {
                    return Err(mismatch());
                }
                let tx = Transaction::try_from(item.transaction.clone())?;
                let id = tx.id();
                let hash = kaspa_consensus_core::hashing::tx::hash(&tx);
                let packet = (hash, tx.mass(), item.is_orphan, item.fee);
                if !ids.insert(id)
                    || (!receiving && tx.inputs.is_empty())
                    || item.transaction.verbose_data.as_ref().is_some_and(|v| v.transaction_id != id || v.hash != hash)
                    || packets.insert(id, packet).is_some_and(|other| other != packet)
                {
                    return Err(mismatch());
                }
                if receiving {
                    credited.insert((index, id));
                }
                for out in &tx.outputs {
                    if let Some(owner) = owners.get(&out.script_public_key) {
                        outputs.insert((*owner, id));
                    }
                }
            }
        }
    }
    // Cross-check every observed output. An omitted entire transaction
    // cannot be detected here. Senders require separate outpoint reads.
    if outputs != credited {
        return Err(mismatch());
    }
    Ok(())
}

impl PoolObservation {
    /// Only use for an ID-only search. A local signed original requires signed().
    pub fn by_id(id: TransactionId, include_orphans: bool, reply: RpcResult<RpcMempoolEntry>) -> RpcResult<Self> {
        Self::read(id, include_orphans, None, reply)
    }

    /// Compare the complete original, including the witness and mass. The
    /// transaction ID alone does not identify a particular signed packet.
    pub fn signed(tx: &Transaction, reply: RpcResult<RpcMempoolEntry>) -> RpcResult<Self> {
        if !tx.id_is_current() {
            return Err(mismatch());
        }
        Self::read(tx.id(), false, Some(tx), reply)
    }

    /// An orphan still proves the signed bytes have left local custody.
    /// Return the pool flag only after checking the complete original.
    pub fn exposure(tx: &Transaction, reply: RpcResult<RpcMempoolEntry>) -> RpcResult<(Self, Option<bool>)> {
        if !tx.id_is_current() {
            return Err(mismatch());
        }
        let orphan = reply.as_ref().ok().map(|entry| entry.is_orphan);
        Ok((Self::read(tx.id(), true, Some(tx), reply)?, orphan))
    }

    fn read(
        id: TransactionId,
        orphans: bool,
        original: Option<&Transaction>,
        reply: RpcResult<RpcMempoolEntry>,
    ) -> RpcResult<Self> {
        let entry = match reply {
            Ok(entry) => entry,
            Err(RpcError::TransactionNotFound(other)) if other == id => return Ok(Self::Missing),
            Err(RpcError::TransactionNotFound(_)) => return Err(mismatch()),
            // A pre-envelope server may flatten both "not found" and a refusal.
            Err(RpcError::RpcSubsystem(_)) => return Ok(Self::LegacyUnknown),
            Err(e) if e.diagnostic().is_some_and(|d| d.code == DiagnosticCode::Unsupported) => return Ok(Self::Unsupported),
            Err(e) => return Err(e),
        };
        let current = Self::checked_packet(id, orphans, entry)?;
        if let Some(original) = original
            && borsh::to_vec(&current).map_err(|_| mismatch())? != borsh::to_vec(original).map_err(|_| mismatch())?
        {
            return Err(mismatch());
        }
        Ok(Self::Present)
    }

    /// Resolve an input from a pending parent. This validates the packet
    /// against the requested ID, never the availability of its outputs.
    pub fn checked_packet(id: TransactionId, orphans: bool, entry: RpcMempoolEntry) -> RpcResult<Transaction> {
        if (!orphans && entry.is_orphan) || entry.transaction.verbose_data.as_ref().is_some_and(|v| v.transaction_id != id) {
            return Err(mismatch());
        }
        let advertised = entry.transaction.verbose_data.as_ref().map(|v| v.hash);
        let current = Transaction::try_from(entry.transaction)?;
        if !current.id_is_current()
            || current.id() != id
            || advertised.is_some_and(|hash| hash != kaspa_consensus_core::hashing::tx::hash(&current))
        {
            return Err(mismatch());
        }
        Ok(current)
    }

    pub fn reason(self) -> &'static str {
        match self {
            Self::Present => "present",
            Self::Missing => "notFound",
            Self::Unsupported => "unsupported",
            Self::LegacyUnknown => "unobserved",
        }
    }

    /// Keep the distinction between typed absence and an unknown observation.
    pub fn presence(self) -> Option<bool> {
        match self {
            Self::Present => Some(true),
            Self::Missing => Some(false),
            Self::Unsupported | Self::LegacyUnknown => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RpcTransaction;
    use kaspa_consensus_core::{
        subnets::SUBNETWORK_ID_NATIVE,
        tx::{TransactionInput, TransactionOutpoint},
    };

    #[test]
    fn owner_rows_must_cover_every_distinct_address_even_when_empty() {
        use crate::{RpcAddress, RpcMempoolEntryByAddress};
        use kaspa_addresses::{Prefix, Version};
        let address = |n| RpcAddress::new(Prefix::Mainnet, Version::PubKeyHashMlDsa87, &[n; 64]);
        let row = |n| RpcMempoolEntryByAddress::new(address(n), vec![], vec![]);
        let owners = [address(1), address(2), address(1)];
        assert!(check_inventory(&owners, true, false, &[row(2), row(1)]).is_ok());
        for rows in [vec![], vec![row(1)], vec![row(1), row(1)], vec![row(1), row(3)]] {
            assert!(check_inventory(&owners, true, false, &rows).is_err());
        }
    }

    #[test]
    fn shared_pool_change_must_reuse_the_same_signed_packet() {
        use crate::{RpcAddress, RpcMempoolEntryByAddress};
        use kaspa_addresses::{Prefix, Version};
        use kaspa_consensus_core::tx::TransactionOutput;
        let owner = RpcAddress::new(Prefix::Mainnet, Version::PubKeyHashMlDsa87, &[9; 64]);
        let point = TransactionOutpoint::new(TransactionId::from_u64_word(1), 0);
        let input = TransactionInput::new(point, vec![1], 0, 1);
        let change = TransactionOutput::new(5, kaspa_txscript::pay_to_address_script(&owner));
        let tx = Transaction::new(0, vec![input], vec![change], 0, SUBNETWORK_ID_NATIVE, 0, vec![]);
        let packet = RpcMempoolEntry::new(3, RpcTransaction::from(&tx), false);
        let mut group = RpcMempoolEntryByAddress::new(owner.clone(), vec![packet.clone()], vec![packet.clone()]);
        let check = |row| check_inventory(std::slice::from_ref(&owner), true, false, &[row]);
        assert!(check(group.clone()).is_ok());
        let mut omitted = group.clone();
        omitted.receiving.clear();
        assert!(check(omitted).is_err());
        group.receiving[0].transaction.inputs[0].signature_script = vec![2];
        assert!(check(group.clone()).is_err());
        group.receiving[0] = packet.clone();
        group.sending.push(packet);
        assert!(check(group).is_err());
    }

    #[test]
    fn only_the_named_transaction_miss_can_report_absence() {
        let id = TransactionId::from_u64_word(7);
        let read = |error| PoolObservation::by_id(id, true, Err(error));
        let miss = RpcError::TransactionNotFound(id);
        assert_eq!(read(RpcError::from_wrpc_message(&miss.wrpc_message()).unwrap()).unwrap().presence(), Some(false));
        assert_eq!(read(RpcError::RpcSubsystem(miss.to_string())).unwrap().presence(), None);
        assert_eq!(read(RpcError::NotImplemented).unwrap(), PoolObservation::Unsupported);
        assert!(read(RpcError::TransactionNotFound(TransactionId::from_u64_word(8))).is_err());
        assert!(matches!(read(RpcError::ClientRequestTimeout), Err(RpcError::ClientRequestTimeout)));
        for code in
            [DiagnosticCode::Disconnected, DiagnosticCode::Halted, DiagnosticCode::NativeUnavailable, DiagnosticCode::Corrupt]
        {
            let reason = RpcDiagnostic::new(code, RetryClass::AfterRecovery, miss.to_string());
            assert_eq!(read(RpcError::Diagnostic(Box::new(reason))).unwrap_err().diagnostic().unwrap().code, code);
        }
    }

    #[test]
    fn signed_pool_read_checks_an_unchanged_id_against_the_saved_bytes() {
        let point = TransactionOutpoint::new(TransactionId::from_u64_word(1), 0);
        let input = TransactionInput::new(point, vec![1], 0, 1);
        let tx = Transaction::new(0, vec![input], vec![], 0, SUBNETWORK_ID_NATIVE, 0, vec![]);
        let entry = |orphan| RpcMempoolEntry::new(0, RpcTransaction::from(&tx), orphan);
        assert_eq!(PoolObservation::signed(&tx, Ok(entry(false))).unwrap(), PoolObservation::Present);
        assert!(PoolObservation::signed(&tx, Ok(entry(true))).is_err());
        assert_eq!(PoolObservation::exposure(&tx, Ok(entry(true))).unwrap(), (PoolObservation::Present, Some(true)));
        assert_eq!(PoolObservation::exposure(&tx, Err(RpcError::TransactionNotFound(tx.id()))).unwrap(), (PoolObservation::Missing, None));
        assert_eq!(PoolObservation::by_id(tx.id(), true, Ok(entry(true))).unwrap(), PoolObservation::Present);
        let mut other = entry(false);
        other.transaction.inputs[0].signature_script = vec![2];
        assert_eq!(Transaction::try_from(other.transaction.clone()).unwrap().id(), tx.id());
        assert!(PoolObservation::signed(&tx, Ok(other)).is_err());
        let mut changed = entry(false);
        changed.transaction.mass = 1;
        assert!(PoolObservation::signed(&tx, Ok(changed)).is_err());
    }
}
