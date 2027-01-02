use crate::protowire;
use kaspa_rpc_core::error::{DiagnosticCode, RetryClass, RpcDiagnostic, RpcError};

impl From<&RpcError> for protowire::RpcError {
    fn from(error: &RpcError) -> Self {
        let detail = error.diagnostic();
        Self {
            message: detail.as_ref().map_or_else(|| error.to_string(), |d| d.message.clone()),
            diagnostic: detail.map(|d| protowire::RpcDiagnostic {
                code: d.code as i32,
                retry: d.retry as i32,
                claim: d.claim.map(|v| v.to_string()),
                case_id: d.case_id.map(|v| v.to_string()),
                parent: d.parent.map(|v| v.to_string()),
                root: d.root.map(|v| v.to_string()),
                sources: d.sources,
            }),
        }
    }
}

impl From<RpcError> for protowire::RpcError {
    fn from(error: RpcError) -> Self {
        (&error).into()
    }
}

impl From<&protowire::RpcError> for RpcError {
    fn from(error: &protowire::RpcError) -> Self {
        let Some(d) = &error.diagnostic else { return Self::General(error.message.clone()) };
        let decode = || {
            Some(RpcDiagnostic {
                code: DiagnosticCode::from_wire(d.code)?,
                retry: RetryClass::from_wire(d.retry)?,
                message: error.message.clone(),
                claim: d.claim.as_deref().map(str::parse).transpose().ok()?,
                case_id: d.case_id.as_deref().map(str::parse).transpose().ok()?,
                parent: d.parent.as_deref().map(str::parse).transpose().ok()?,
                root: d.root.as_deref().map(str::parse).transpose().ok()?,
                sources: d.sources.clone(),
            })
        };
        decode().map_or(Self::PrimitiveToEnumConversionError, |detail| Self::Diagnostic(Box::new(detail)))
    }
}

#[cfg(test)]
mod history_tests {
    use super::*;
    use kaspa_consensus_core::errors::consensus::{ConsensusError, HistoryReadV1::*};

    #[test]
    fn history_causes_survive_grpc_without_extending_the_wire_enums() {
        for kind in [Continue, Memory, Storage, Source, GenerationChanged, Interrupted, InvalidData, Unavailable] {
            let local = RpcError::from(ConsensusError::History(kind, "same message".into()));
            let mut wire = protowire::RpcError::from(&local);
            wire.message.clear();
            let remote = RpcError::from(&wire);
            assert_eq!(remote.history_read_v1(), Some(kind));
            let d = remote.diagnostic().unwrap();
            match kind {
                GenerationChanged => assert_eq!((d.code, d.retry), (DiagnosticCode::Conflict, RetryClass::Replan)),
                InvalidData => assert_eq!((d.code, d.retry), (DiagnosticCode::Corrupt, RetryClass::AfterRecovery)),
                Continue => assert_eq!((d.code, d.retry), (DiagnosticCode::NativeUnavailable, RetryClass::AfterStateChange)),
                _ => assert_eq!((d.code, d.retry), (DiagnosticCode::NativeUnavailable, RetryClass::AfterRecovery)),
            }
        }
    }
}
