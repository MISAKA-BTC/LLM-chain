//!
//! [`RpcError`] enum used by RPC primitives.
//!

use kaspa_consensus_core::{
    errors::header::CompressedParentsError, subnets::SubnetworkConversionError, tx::TransactionId,
    utxo::utxo_inquirer::UtxoInquirerError,
};
use kaspa_utils::networking::IpAddress;
use std::{net::AddrParseError, num::TryFromIntError};
use thiserror::Error;
use workflow_core::channel::ChannelError;

use crate::{RpcHash, RpcTransactionId, SubmitBlockRejectReason, api::ctl::RpcState};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[repr(i32)]
pub enum DiagnosticCode {
    Unknown = 0,
    Halted = 1,
    Corrupt = 2,
    NotFinalized = 3,
    OutsideWindow = 4,
    AlreadyConsumed = 5,
    Conflict = 6,
    NativeUnavailable = 7,
    FundingMismatch = 8,
    Disconnected = 9,
    RouteIsFull = 10,
    Unsupported = 11,
    InvalidRequest = 12,
}

impl DiagnosticCode {
    pub fn from_wire(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::Unknown),
            1 => Some(Self::Halted),
            2 => Some(Self::Corrupt),
            3 => Some(Self::NotFinalized),
            4 => Some(Self::OutsideWindow),
            5 => Some(Self::AlreadyConsumed),
            6 => Some(Self::Conflict),
            7 => Some(Self::NativeUnavailable),
            8 => Some(Self::FundingMismatch),
            9 => Some(Self::Disconnected),
            10 => Some(Self::RouteIsFull),
            11 => Some(Self::Unsupported),
            12 => Some(Self::InvalidRequest),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[repr(i32)]
pub enum RetryClass {
    Never = 0,
    AfterStateChange = 1,
    AfterRecovery = 2,
    Reconnect = 3,
    Replan = 4,
}

impl RetryClass {
    pub fn from_wire(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::Never),
            1 => Some(Self::AfterStateChange),
            2 => Some(Self::AfterRecovery),
            3 => Some(Self::Reconnect),
            4 => Some(Self::Replan),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, Error)]
#[error("{code:?}: {message}")]
pub struct RpcDiagnostic {
    pub code: DiagnosticCode,
    pub retry: RetryClass,
    pub message: String,
    pub claim: Option<RpcHash>,
    pub case_id: Option<RpcHash>,
    pub parent: Option<RpcHash>,
    pub root: Option<RpcHash>,
    pub sources: Vec<String>,
}

impl RpcDiagnostic {
    pub fn new(code: DiagnosticCode, retry: RetryClass, message: String) -> Self {
        Self { code, retry, message, claim: None, case_id: None, parent: None, root: None, sources: Vec::new() }
    }
}

#[derive(Clone, Debug, Error)]
pub enum RpcError {
    #[error(transparent)]
    Diagnostic(#[from] Box<RpcDiagnostic>),

    #[error("Not implemented")]
    NotImplemented,

    #[error("Integer downsize conversion error {0}")]
    IntConversionError(#[from] TryFromIntError),

    #[error("Hex parsing error: {0}")]
    HexParsingError(#[from] faster_hex::Error),

    #[error("Blue work parsing error {0}")]
    RpcBlueWorkTypeParseError(std::num::ParseIntError),

    #[error("Integer parsing error: {0}")]
    ParseIntError(#[from] std::num::ParseIntError),

    #[error("Ip address parsing error {0}")]
    ParseIpAddressError(#[from] AddrParseError),

    #[error("Wrong rpc api version format")]
    RpcApiVersionFormatError,

    #[error("Invalid script class: {0}")]
    InvalidRpcScriptClass(String),

    #[error("Missing required field {0}.{1}")]
    MissingRpcFieldError(String, String),

    #[error("Feature not supported")]
    UnsupportedFeature,

    #[error("Primitive to enum conversion error")]
    PrimitiveToEnumConversionError,

    #[error("Coinbase payload is above max length ({0}). Try to shorten the extra data.")]
    CoinbasePayloadLengthAboveMax(usize),

    #[error("Rejected transaction {0}: {1}")]
    RejectedTransaction(RpcTransactionId, String),

    #[error("Block {0} is invalid. No verbose data can be built.")]
    InvalidBlock(RpcHash),

    #[error("If includeTransactions is set, then includeBlockVerboseData must be set as well.")]
    InvalidGetBlocksRequest,

    #[error("Transaction {0} not found")]
    TransactionNotFound(TransactionId),

    #[error("Method unavailable. Run the node with the --utxoindex argument.")]
    NoUtxoIndex,

    #[error("Method unavailable. No connection manager is currently available.")]
    NoConnectionManager,

    #[error("Requested window size {0} is larger than max {1} allowed in RPC safe mode.")]
    WindowSizeExceedingMaximum(u32, u32),

    #[error("Requested window size {0} is larger than pruning point depth {1}.")]
    WindowSizeExceedingPruningDepth(u32, u64),

    #[error("Method unavailable in safe mode. Run the node with --unsaferpc argument.")]
    UnavailableInSafeMode,

    #[error("Cannot ban IP {0} because it has some permanent connection.")]
    IpHasPermanentConnection(IpAddress),

    #[error("IP {0} is not registered as banned.")]
    IpIsNotBanned(IpAddress),

    #[error("Block {0} doesn't have any merger block.")]
    MergerNotFound(RpcHash),

    #[error("Block was not submitted: {0}")]
    SubmitBlockError(SubmitBlockRejectReason),

    #[error(transparent)]
    AddressError(#[from] kaspa_addresses::AddressError),

    #[error(transparent)]
    NetworkTypeError(#[from] kaspa_consensus_core::network::NetworkTypeError),

    #[error(transparent)]
    NetworkIdError(#[from] kaspa_consensus_core::network::NetworkIdError),

    #[error(transparent)]
    NotificationError(#[from] kaspa_notify::error::Error),

    #[error(transparent)]
    MiningManagerError(#[from] kaspa_mining_errors::manager::MiningManagerError),

    #[error(transparent)]
    ConsensusError(#[from] kaspa_consensus_core::errors::consensus::ConsensusError),

    #[error(transparent)]
    ScriptClassError(#[from] kaspa_txscript::script_class::Error),

    #[error(transparent)]
    NodeIdError(#[from] uuid::Error),

    /// Local client timer elapsed before a reply. The server may still have
    /// completed the request, including any submitted transaction.
    #[error("RPC request timed out")]
    ClientRequestTimeout,

    #[error("RPC Server (remote error) -> {0}")]
    RpcSubsystem(String),

    #[error("{0}")]
    General(String),

    #[error("RpcCtl dispatch error")]
    RpcCtlDispatchError,

    #[error("transaction query must either not filter transactions or include orphans")]
    InconsistentMempoolTxQuery,

    #[error(transparent)]
    SubnetParsingError(#[from] SubnetworkConversionError),

    #[error(transparent)]
    WasmError(#[from] workflow_wasm::error::Error),

    #[error("{0}")]
    SerdeWasmBindgen(String),

    #[error(transparent)]
    ConsensusClient(#[from] kaspa_consensus_client::error::Error),

    #[error("utxo return address could not be found -> {0}")]
    UtxoReturnAddressNotFound(UtxoInquirerError),

    #[error("consensus converter required {0} - but was not found")]
    ConsensusConverterNotFound(String),

    #[error("consensus is currently in a transitional ibd state")]
    ConsensusInTransitionalIbdState,

    #[error(transparent)]
    CompressedParentsError(#[from] CompressedParentsError),
}

impl From<String> for RpcError {
    fn from(value: String) -> Self {
        RpcError::General(value)
    }
}

impl From<&str> for RpcError {
    fn from(value: &str) -> Self {
        RpcError::General(value.to_string())
    }
}

impl From<ChannelError<RpcState>> for RpcError {
    fn from(_: ChannelError<RpcState>) -> Self {
        RpcError::RpcCtlDispatchError
    }
}

impl From<serde_wasm_bindgen::Error> for RpcError {
    fn from(value: serde_wasm_bindgen::Error) -> Self {
        RpcError::SerdeWasmBindgen(value.to_string())
    }
}

pub type RpcResult<T> = std::result::Result<T, crate::RpcError>;


impl RpcError {
    pub fn diagnostic(&self) -> Option<RpcDiagnostic> {
        let (code, retry) = match self {
            Self::Diagnostic(detail) => return Some((**detail).clone()),
            Self::SubmitBlockError(SubmitBlockRejectReason::RouteIsFull) => (DiagnosticCode::RouteIsFull, RetryClass::AfterRecovery),
            Self::ConsensusInTransitionalIbdState => (DiagnosticCode::NativeUnavailable, RetryClass::AfterStateChange),
            Self::UnsupportedFeature | Self::NotImplemented => (DiagnosticCode::Unsupported, RetryClass::Never),
            _ => return None,
        };
        Some(RpcDiagnostic::new(code, retry, self.to_string()))
    }

    // Both wRPC encodings preserve the server's text field. The JSON envelope
    // is identified by its versioned key, independently of the display message.
    pub fn wrpc_message(&self) -> String {
        match self.diagnostic() {
            Some(detail) => serde_json::json!({ "misakaRpcErrorV1": detail }).to_string(),
            None => self.to_string(),
        }
    }

    pub fn from_wrpc_message(message: &str) -> Option<Self> {
        #[derive(serde::Deserialize)]
        struct Envelope {
            #[serde(rename = "misakaRpcErrorV1")]
            detail: RpcDiagnostic,
        }
        let envelope = serde_json::from_str::<Envelope>(message).ok()?;
        Some(Self::Diagnostic(Box::new(envelope.detail)))
    }
}
