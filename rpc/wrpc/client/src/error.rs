//! [`Error`](enum@Error) variants for the wRPC client library.

use thiserror::Error;
use wasm_bindgen::JsError;
use wasm_bindgen::JsValue;
use workflow_core::channel::ChannelError;
use workflow_core::sendable::*;
use workflow_http::error::Error as HttpError;
use workflow_rpc::client::error::Error as RpcError;
use workflow_rpc::client::error::WebSocketError;
use workflow_wasm::error::Error as WasmError;
use workflow_wasm::printable::*;

#[derive(Debug, Error)]
pub enum Error {
    #[error("{0}")]
    Custom(String),

    #[error("wRPC address error -> {0}")]
    UrlError(String),

    #[error("wRPC -> {0}")]
    RpcError(#[from] RpcError),

    #[error("Kaspa RpcApi -> {0}")]
    RpcApiError(#[from] kaspa_rpc_core::error::RpcError),

    #[error("Kaspa RpcApi -> {0}")]
    WebSocketError(#[from] WebSocketError),

    #[error("Notification subsystem -> {0}")]
    NotificationError(#[from] kaspa_notify::error::Error),

    #[error("Channel -> {0}")]
    ChannelError(String),

    #[error("Serde WASM bindgen serialization or deserialization error: {0}")]
    SerdeWasmBindgen(Sendable<Printable>),

    #[error("{0}")]
    JsValue(Sendable<Printable>),

    #[error("{0}")]
    ToValue(String),

    #[error("invalid network type: {0}")]
    NetworkType(#[from] kaspa_consensus_core::network::NetworkTypeError),

    #[error(transparent)]
    ConsensusWasm(#[from] kaspa_consensus_wasm::error::Error),

    #[error(transparent)]
    HttpError(#[from] HttpError),

    #[error(transparent)]
    WasmError(#[from] WasmError),

    #[error(transparent)]
    AddressError(#[from] kaspa_addresses::AddressError),

    #[error(transparent)]
    TomlError(#[from] toml::de::Error),

    #[error(transparent)]
    NetworkId(#[from] kaspa_consensus_core::network::NetworkIdError),
}

impl Error {
    pub fn custom<T: std::fmt::Display>(msg: T) -> Self {
        Error::Custom(msg.to_string())
    }
}

impl From<String> for Error {
    fn from(err: String) -> Self {
        Self::Custom(err)
    }
}

impl From<&str> for Error {
    fn from(err: &str) -> Self {
        Self::Custom(err.to_string())
    }
}

impl<T> From<ChannelError<T>> for Error {
    fn from(err: ChannelError<T>) -> Self {
        Error::ChannelError(err.to_string())
    }
}

impl From<serde_wasm_bindgen::Error> for Error {
    fn from(err: serde_wasm_bindgen::Error) -> Self {
        Error::SerdeWasmBindgen(Sendable(Printable::new(err.into())))
    }
}

impl From<JsValue> for Error {
    fn from(err: JsValue) -> Self {
        Error::JsValue(Sendable(Printable::new(err)))
    }
}

impl From<JsError> for Error {
    fn from(err: JsError) -> Self {
        Error::JsValue(Sendable(Printable::new(err.into())))
    }
}

impl From<Error> for JsValue {
    fn from(value: Error) -> Self {
        match value {
            Error::JsValue(err) => err.as_ref().into(),
            _ => JsValue::from(value.to_string()),
        }
    }
}

// impl From<workflow_wasm::serde::Error> for Error {
//     fn from(err: workflow_wasm::serde::Error) -> Self {
//         Self::ToValue(err.to_string())
//     }
// }

pub(crate) fn from_transport_error(error: RpcError) -> kaspa_rpc_core::error::RpcError {
    use kaspa_rpc_core::error::{DiagnosticCode, RetryClass, RpcDiagnostic, RpcError as CoreError};
    use workflow_rpc::error::ServerError;
    match &error {
        RpcError::Timeout => CoreError::ClientRequestTimeout,
        RpcError::Disconnect | RpcError::WebSocketError(WebSocketError::NotConnected) => {
            CoreError::Diagnostic(Box::new(RpcDiagnostic::new(DiagnosticCode::Disconnected, RetryClass::Reconnect, error.to_string())))
        }
        RpcError::RpcCall(ServerError::Text(text)) | RpcError::ServerError(ServerError::Text(text)) => {
            CoreError::from_wrpc_message(text).unwrap_or_else(|| CoreError::RpcSubsystem(error.to_string()))
        }
        RpcError::JsonServerError(json) => serde_json::to_value(json)
            .ok()
            .and_then(|v| CoreError::from_wrpc_message(v.get("message")?.as_str()?))
            .unwrap_or_else(|| CoreError::RpcSubsystem(error.to_string())),
        _ => CoreError::RpcSubsystem(error.to_string()),
    }
}

pub fn rpc_error_is_connection_loss(error: &kaspa_rpc_core::error::RpcError) -> bool {
    matches!(error, kaspa_rpc_core::error::RpcError::Diagnostic(d) if d.code == kaspa_rpc_core::error::DiagnosticCode::Disconnected)
}

/// Only locally classified transport errors are eligible for a read retry.
pub fn rpc_error_is_transient_transport(error: &kaspa_rpc_core::error::RpcError) -> bool {
    matches!(error, kaspa_rpc_core::error::RpcError::ClientRequestTimeout) || rpc_error_is_connection_loss(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_rpc_core::error::RpcError as KaspaRpcError;

    /// Flattened exactly as the generated `RpcApi` methods flatten a transport error.
    fn flattened(e: RpcError) -> KaspaRpcError {
        from_transport_error(e)
    }

    #[test]
    fn transaction_miss_retains_the_exact_id_in_the_wrpc_server_error() {
        let id = kaspa_rpc_core::RpcTransactionId::from_u64_word(13);
        let wire = KaspaRpcError::TransactionNotFound(id).wrpc_message();
        let error = flattened(RpcError::RpcCall(workflow_rpc::error::ServerError::Text(wire)));
        assert!(matches!(error, KaspaRpcError::TransactionNotFound(found) if found == id));
    }

    /// **A closed socket reads as lost; a timeout, a node's refusal and any other text do not.**
    #[test]
    fn a_closed_socket_is_a_connection_loss_and_nothing_else_is() {
        assert!(rpc_error_is_connection_loss(&flattened(RpcError::Disconnect)), "pending when the node closed the socket");
        assert!(
            rpc_error_is_connection_loss(&flattened(RpcError::WebSocketError(WebSocketError::NotConnected))),
            "issued after it closed"
        );
        assert!(matches!(flattened(RpcError::Timeout), KaspaRpcError::ClientRequestTimeout));
        assert!(!rpc_error_is_connection_loss(&flattened(RpcError::Timeout)), "a slow node is not an old node");
        assert!(!rpc_error_is_connection_loss(&KaspaRpcError::General("name at most one of bond, payoutAddress and claimId".into())));
        assert!(
            !rpc_error_is_connection_loss(&KaspaRpcError::General(RpcError::Disconnect.to_string())),
            "only the client's own flattening carries it"
        );
    }
}
