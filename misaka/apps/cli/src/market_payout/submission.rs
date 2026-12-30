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
        let _lease = match acquire() {
            Ok(lease) if lease.is_some() == protected => lease,
            _ if started => return Poll::Ready(Ok(None)),
            Err(e) => return Poll::Ready(Err(e)),
            Ok(_) => return Poll::Ready(Err(error("payout issuer differs from its local binding"))),
        };
        started = true;
        dispatch.as_mut().poll(cx).map(|reply| Ok(Some(reply)))
    })
    .await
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
