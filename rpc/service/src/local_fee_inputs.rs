//! Local admission only. This service has no signing authority. The holder
//! submits its own journal-checked packets through the internal flow path.
use kaspa_consensus_core::{
    Hash64,
    tx::{Transaction, TransactionOutpoint},
};
use kaspa_rpc_core::{RpcError, RpcResult};
use std::io;

pub type SubmissionLease = Box<dyn Send + Sync>;

/// Install the read and submit sides together before serving requests.
#[derive(Clone, Copy)]
pub struct LocalFeeInputs {
    pub snapshot: fn(Hash64) -> io::Result<Vec<TransactionOutpoint>>,
    pub hold: fn(Hash64, &Transaction) -> io::Result<SubmissionLease>,
}

pub(crate) fn acquire(source: Option<LocalFeeInputs>, genesis: Hash64, tx: &Transaction) -> RpcResult<Option<SubmissionLease>> {
    source
        .map(|provider| {
            (provider.hold)(genesis, tx).map_err(|e| {
                let reason = if e.kind() == io::ErrorKind::InvalidInput {
                    "transaction spends an exclusive local service input"
                } else {
                    "local service input protection unavailable"
                };
                RpcError::RejectedTransaction(tx.id(), reason.into())
            })
        })
        .transpose()
}

/// The second set is always a subset of the first. Capture once after the
/// rolling fee projection so a successor cannot hide an exclusive input.
pub(crate) fn wallet_locks(
    source: Option<LocalFeeInputs>,
    genesis: Hash64,
    prior: impl IntoIterator<Item = TransactionOutpoint>,
) -> RpcResult<(Vec<String>, Vec<String>)> {
    let points = match source {
        Some(provider) => {
            (provider.snapshot)(genesis).map_err(|_| RpcError::General("local service input protection unavailable".into()))?
        }
        None => Vec::new(),
    };
    let wire = |point: TransactionOutpoint| format!("{}:{}", point.transaction_id, point.index);
    let mut exclusive = points.into_iter().map(wire).collect::<Vec<_>>();
    exclusive.sort_unstable();
    exclusive.dedup();
    let mut locked = prior.into_iter().map(wire).chain(exclusive.iter().cloned()).collect::<Vec<_>>();
    locked.sort_unstable();
    locked.dedup();
    Ok((locked, exclusive))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(n: u32) -> TransactionOutpoint {
        TransactionOutpoint::new(Hash64::from_u64_word(7), n)
    }
    fn provider() -> LocalFeeInputs {
        LocalFeeInputs {
            snapshot: |g| {
                if g != Hash64::from_u64_word(1) {
                    return Err(io::Error::other("private journal error"));
                }
                Ok(vec![point(2), point(1), point(2)])
            },
            hold: |_, _| Err(io::Error::new(io::ErrorKind::InvalidInput, "private journal error")),
        }
    }

    #[test]
    fn exclusive_inputs_survive_projection_and_are_in_the_legacy_union() {
        let g = Hash64::from_u64_word(1);
        let (locked, exclusive) = wallet_locks(Some(provider()), g, [point(2), point(0), point(0)]).unwrap();
        let wire = |i| format!("{}:{i}", point(i).transaction_id);
        assert_eq!(locked, [wire(0), wire(1), wire(2)]);
        assert_eq!(exclusive, [wire(1), wire(2)]);
        let (old, empty) = wallet_locks(None, g, [point(0), point(0)]).unwrap();
        assert_eq!(old, [wire(0)]);
        assert!(empty.is_empty());
    }

    #[test]
    fn failed_local_snapshot_cannot_report_an_empty_or_partial_list() {
        let err = wallet_locks(Some(provider()), Hash64::default(), [point(1)]).unwrap_err();
        assert!(!err.to_string().contains("private journal"));
    }

    #[test]
    fn raw_rpc_payload_never_grants_a_service_exception() {
        let tx = Transaction::new(
            0,
            vec![],
            vec![],
            0,
            kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            b"TB1KEY02".to_vec(),
        );
        let err = acquire(Some(provider()), Hash64::default(), &tx).err().unwrap();
        assert!(!err.to_string().contains("private journal"));
        assert!(matches!(err, RpcError::RejectedTransaction(id, _) if id == tx.id()));
        assert!(acquire(None, Hash64::default(), &tx).unwrap().is_none());
    }
}
