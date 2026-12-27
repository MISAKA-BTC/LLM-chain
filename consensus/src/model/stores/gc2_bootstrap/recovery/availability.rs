//! Only positive, typed evidence of a temporary admission or transport
//! failure may drive a retry. In particular WouldBlock also describes
//! changed owners, a stale checkpoint and unfulfilled protocol conditions.
use kaspa_database::prelude::StoreError;
use kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1;
use std::{fmt, io};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wait {
    Memory,
    Storage,
    Source,
}

#[derive(Debug, thiserror::Error)]
#[error("{0:?}: {1}")]
struct Temporary(Wait, String);

impl Wait {
    pub(crate) fn error(self, reason: impl fmt::Display) -> io::Error {
        io::Error::new(io::ErrorKind::WouldBlock, Temporary(self, reason.to_string()))
    }

    pub(crate) fn classify(error: &io::Error) -> Option<Self> {
        match error.kind() {
            io::ErrorKind::OutOfMemory => return Some(Self::Memory),
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => return Some(Self::Storage),
            _ => {}
        }
        let cause = error.get_ref()?;
        if cause.is::<kaspa_utils::fd_budget::Error>() {
            return Some(Self::Storage);
        }
        if matches!(cause.downcast_ref::<NativeCoverageV1>(), Some(NativeCoverageV1::Unsupported { .. }))
            && error.kind() == io::ErrorKind::WouldBlock
        {
            return Some(Self::Memory);
        }
        if let Some(reason) = cause.downcast_ref::<Temporary>() {
            return Some(reason.0);
        }
        if let Some(store) = cause.downcast_ref::<StoreError>() {
            return match store {
                StoreError::LocalResourceUnavailable(_) => Some(Self::Memory),
                StoreError::DbError(db) => database_wait(db),
                _ => None,
            };
        }
        cause.downcast_ref::<rocksdb::Error>().and_then(database_wait)
    }
}

pub(crate) fn native(error: NativeCoverageV1) -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, error)
}

fn database_wait(error: &rocksdb::Error) -> Option<Wait> {
    use rocksdb::ErrorKind::*;
    matches!(error.kind(), IOError | Busy | TimedOut | TryAgain | Incomplete | MergeInProgress)
        .then_some(Wait::Storage)
}

pub(crate) fn database(error: rocksdb::Error) -> io::Error {
    if let Some(wait) = database_wait(&error) {
        return wait.error(error);
    }
    match error.kind() {
        rocksdb::ErrorKind::Corruption | rocksdb::ErrorKind::NotFound => super::invalid(error),
        _ => io::Error::other(error),
    }
}

/// Only after transfer. A missing required key inside a fully pinned
/// generation cannot be repaired by waiting for another mirror.
pub(crate) fn completed(error: StoreError) -> io::Error {
    match error {
        StoreError::DbError(db) => database(db),
        StoreError::KeyNotFound(_) => io::Error::new(io::ErrorKind::InvalidData, error),
        _ => crate::consensus::reader_store_io_error(error),
    }
}

pub(crate) fn iterator(error: Box<dyn std::error::Error>) -> io::Error {
    match error.downcast::<StoreError>() {
        Ok(store) => completed(*store),
        Err(error) => match error.downcast::<rocksdb::Error>() {
            Ok(db) => database(*db),
            Err(error) => super::invalid(error),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn complete_inventory_retries_only_typed_waits() {
        assert_eq!(Wait::classify(&native(NativeCoverageV1::zero())), None);
        assert_eq!(Wait::classify(&native(NativeCoverageV1::overflow::<u64>("limit"))), None);
        assert_eq!(Wait::classify(&native(NativeCoverageV1::unsupported::<u64>("lease", "busy"))), Some(Wait::Memory));
        let fd = kaspa_utils::fd_budget::Error { acquired: 32, limit: 32 };
        assert_eq!(Wait::classify(&io::Error::other(fd)), Some(Wait::Storage));
        let denied = completed(StoreError::LocalResourceUnavailable("lease".into()));
        assert_eq!(denied.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(Wait::classify(&denied), Some(Wait::Memory));
        for e in [StoreError::KeyNotFound(kaspa_database::prelude::DbKey::new(&[1], &[2u8][..])),
                  StoreError::DataInconsistency("digest".into())] {
            let failure = completed(e);
            assert_eq!(failure.kind(), io::ErrorKind::InvalidData);
            assert_eq!(Wait::classify(&failure), None);
        }
        assert_eq!(Wait::classify(&super::super::unavailable("generation changed")), None);
        assert_eq!(Wait::classify(&io::ErrorKind::StorageFull.into()), Some(Wait::Storage));
        assert_eq!(Wait::classify(&Wait::Source.error("offline")), Some(Wait::Source));
    }
}
