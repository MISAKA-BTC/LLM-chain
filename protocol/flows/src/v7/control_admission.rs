use kaspa_p2p_lib::common::ProtocolError;
use std::{future::Future, time::Duration};

// Only byte admission failures precede insertion here. Never retry a
// successful enqueue, a disconnected route or a missing peer response.
pub(super) async fn enqueue<F, Fut>(mut send: F) -> Result<(), ProtocolError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<(), ProtocolError>>,
{
    for ms in [100, 200, 400] {
        match send().await {
            Err(ProtocolError::LocalTransportCapacityUnavailable(_)) => tokio::time::sleep(Duration::from_millis(ms)).await,
            result => return result,
        }
    }
    send().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::ready;

    #[tokio::test]
    async fn retries_only_before_admission() {
        let mut calls = 0;
        enqueue(|| {
            calls += 1;
            ready(if calls == 1 { Err(ProtocolError::LocalTransportCapacityUnavailable("busy".into())) } else { Ok(()) })
        })
        .await
        .unwrap();
        assert_eq!(calls, 2);
        let result = enqueue(|| {
            calls += 1;
            ready(Err(ProtocolError::ConnectionClosed))
        })
        .await;
        assert!(matches!(result, Err(ProtocolError::ConnectionClosed)));
        assert_eq!(calls, 3);
    }

    #[tokio::test]
    async fn persistent_pressure_returns_last_error() {
        let mut calls = 0;
        let result = enqueue(|| {
            calls += 1;
            ready(Err(ProtocolError::LocalTransportCapacityUnavailable(calls.to_string())))
        })
        .await;
        assert!(matches!(result, Err(ProtocolError::LocalTransportCapacityUnavailable(s)) if s == "4"));
    }
}
