use crate::BlockHash; // PR-9.5e: block-identifier positions widened to Hash64
use thiserror::Error;

use crate::{tx::TransactionIndexType, utxo::utxo_inquirer::UtxoInquirerError};

use super::{difficulty::DifficultyError, sync::SyncManagerError, traversal::TraversalError};

/// Local history read outcome. A pending read conveys no fact about the
/// presence, payment, expiration or canonicality of the object being read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryReadV1 {
    Continue,
    Memory,
    Storage,
    Source,
    GenerationChanged,
    Interrupted,
    InvalidData,
    Unavailable,
}

impl HistoryReadV1 {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Continue => "continue",
            Self::Memory => "memory",
            Self::Storage => "storage",
            Self::Source => "source",
            Self::GenerationChanged => "generationChanged",
            Self::Interrupted => "interrupted",
            Self::InvalidData => "invalidData",
            Self::Unavailable => "unavailable",
        }
    }

    /// Read recovery hint only. Never an instruction to retry a write.
    pub const fn resume_key(self) -> &'static str {
        match self {
            Self::Continue => "sameCursor",
            Self::Memory => "memoryAvailable",
            Self::Storage => "storageAvailable",
            Self::Source => "reacquireSource",
            Self::GenerationChanged => "refreshGeneration",
            Self::Interrupted => "restartRead",
            Self::InvalidData => "repairAndReverify",
            Self::Unavailable => "inspectAvailability",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        use HistoryReadV1::*;
        [Continue, Memory, Storage, Source, GenerationChanged, Interrupted, InvalidData, Unavailable]
            .into_iter().find(|value| value.as_str() == key)
    }
}

#[derive(Error, Debug, Clone)]
pub enum ConsensusError {
    #[error("history {0:?}: {1}")]
    History(HistoryReadV1, String),

    #[error("cannot find full block {0}")]
    BlockNotFound(BlockHash),

    #[error("cannot find header {0}")]
    HeaderNotFound(BlockHash),

    #[error("trying to query {0} txs in block {1}, but the block only holds {2} txs")]
    TransactionQueryTooLarge(usize, BlockHash, usize),

    #[error("index {0} out of max {1} in block {2} is out of bounds")]
    TransactionIndexOutOfBounds(TransactionIndexType, usize, BlockHash),

    #[error("block {0} is invalid")]
    InvalidBlock(BlockHash),

    #[error("some data is missing for block {0}")]
    MissingData(BlockHash),

    #[error("got unexpected pruning point")]
    UnexpectedPruningPoint,

    #[error("pruning point is not at sufficient depth from virtual, cannot obtain its final anticone at this stage")]
    PruningPointInsufficientDepth,

    #[error("sync manager error: {0}")]
    SyncManagerError(#[from] SyncManagerError),

    #[error("traversal error: {0}")]
    TraversalError(#[from] TraversalError),

    #[error("difficulty error: {0}")]
    DifficultyError(#[from] DifficultyError),

    #[error("{0}")]
    General(&'static str),

    #[error("utxo inquirer error: {0}")]
    UtxoInquirerError(UtxoInquirerError),

    #[error("{0}")]
    GeneralOwned(String),
}

pub type ConsensusResult<T> = std::result::Result<T, ConsensusError>;

impl From<UtxoInquirerError> for ConsensusError {
    fn from(error: UtxoInquirerError) -> Self {
        match error {
            UtxoInquirerError::History(kind) => Self::History(kind, "accepted history read failed".into()),
            other => Self::UtxoInquirerError(other),
        }
    }
}

impl ConsensusError {
    /// Retain the typed cause when crossing a local io::Result interface.
    pub fn into_history_io_v1(self) -> std::io::Error {
        use std::io::ErrorKind;
        let kind = match &self {
            Self::History(HistoryReadV1::Interrupted, _) => ErrorKind::Interrupted,
            Self::History(HistoryReadV1::InvalidData, _) => ErrorKind::InvalidData,
            Self::History(_, _) => ErrorKind::WouldBlock,
            _ => ErrorKind::Other,
        };
        std::io::Error::new(kind, self)
    }
}
