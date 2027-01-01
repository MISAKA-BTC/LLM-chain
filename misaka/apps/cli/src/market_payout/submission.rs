//! A consumed P2 payment can enter transport once. Only a refusal before
//! the first poll may be recorded as withheld. Later losses require the
//! original transaction to be reconciled with all four readers.
use super::{CliError, Hash64, error};
use std::{future::Future, task::Poll};

pub(super) fn protected(anchors: [Option<(Hash64, u64)>; 4]) -> Result<bool, CliError> {
    if !anchors.iter().all(|anchor| *anchor == anchors[0]) {
        return Err(error("payout observers differ on the protected issuer"));
    }
    Ok(anchors[0].is_some())
}

pub(super) async fn once<T, P>(
    protected: bool,
    mut acquire: impl FnMut() -> Result<Option<P>, CliError>,
    dispatch: impl Future<Output = T>,
) -> Result<Option<T>, CliError> {
    let mut dispatch = std::pin::pin!(dispatch);
    let mut started = false;
    std::future::poll_fn(|cx| {
        let lease = match acquire() {
            Ok(lease) if lease.is_some() == protected => lease,
            _ if started => return Poll::Ready(Ok(None)),
            Err(e) => return Poll::Ready(Err(e)),
            Ok(_) => return Poll::Ready(Err(error("payout issuer differs from its local binding"))),
        };
        started = true;
        let result = dispatch.as_mut().poll(cx);
        drop(lease);
        if result.is_ready() && protected && !matches!(acquire(), Ok(Some(_))) {
            return Poll::Ready(Ok(None));
        }
        result.map(|reply| Ok(Some(reply)))
    })
    .await
}

// The four observer reads can span a local stop. A stale receipt leaves
// the consumed dispatch intact, without an acknowledgment or withholding.
pub(super) fn acknowledge<P>(
    protected: bool,
    acquire: impl FnOnce() -> Result<Option<P>, CliError>,
    write: impl FnOnce() -> Result<(), CliError>,
) -> Result<bool, CliError> {
    let Ok(lease) = acquire() else { return Ok(false) };
    if lease.is_some() != protected {
        return Ok(false);
    }
    write()?;
    drop(lease);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::task::{Context, Waker};

    #[test]
    fn payout_requires_one_anchor_across_four_independent_publications() {
        let digest = Hash64::from_u64_word(7);
        let anchor = Some((digest, 12));
        assert!(matches!(protected([anchor; 4]), Ok(true)));
        assert!(matches!(protected([None; 4]), Ok(false)));
        for changed in [None, Some((digest, 13)), Some((Hash64::from_u64_word(8), 12))] {
            assert!(protected([anchor, anchor, changed, anchor]).is_err());
        }
    }

    #[test]
    fn a_payout_reply_and_later_acknowledgment_each_require_the_same_live_binding() {
        let mut cx = Context::from_waker(Waker::noop());
        let mut lease = Some(());
        let result = once(true, || Ok(lease.take()), async { 7 });
        assert!(matches!(std::pin::pin!(result).as_mut().poll(&mut cx), Poll::Ready(Ok(None))));
        for missing in [Ok(None::<()>), Err(error("stopped"))] {
            assert!(matches!(acknowledge(true, || missing, || panic!("stale ack")), Ok(false)));
        }
        assert!(matches!(acknowledge(true, || Ok(Some(())), || Ok(())), Ok(true)));
        assert!(matches!(acknowledge(false, || Ok(None::<()>), || Ok(())), Ok(true)));
    }

    #[test]
    fn issuer_loss_withholds_only_before_transport_and_never_repolls_a_consumed_payment() {
        let mut cx = Context::from_waker(Waker::noop());
        let held = once(true, || Ok(None::<()>), async { panic!("unprotected dispatch") });
        assert!(matches!(std::pin::pin!(held).as_mut().poll(&mut cx), Poll::Ready(Err(_))));
        let mut polls = 0;
        {
            let mut first = Some(());
            let request = std::future::poll_fn(|_| {
                polls += 1;
                Poll::<()>::Pending
            });
            let mut send = std::pin::pin!(once(true, || Ok(first.take()), request));
            assert!(send.as_mut().poll(&mut cx).is_pending());
            assert!(matches!(send.as_mut().poll(&mut cx), Poll::Ready(Ok(None))));
        }
        assert_eq!(polls, 1);
        let live = once(true, || Ok(Some(())), async { 7 });
        assert!(matches!(std::pin::pin!(live).as_mut().poll(&mut cx), Poll::Ready(Ok(Some(7)))));
    }
}
