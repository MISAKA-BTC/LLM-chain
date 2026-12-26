//! One owned batch per holder, no detached work or queue of stale snapshots.
//! Each item is prepared against a fresh selected view when it gets its turn.
use std::{future::Future, pin::Pin};

#[derive(Default)]
pub(super) struct MaterialLane(Option<Pin<Box<dyn Future<Output = ()> + Send>>>);

impl MaterialLane {
    pub(super) fn idle(&self) -> bool {
        self.0.is_none()
    }

    pub(super) fn start(&mut self, batch: impl Future<Output = ()> + Send + 'static) {
        assert!(self.idle());
        self.0 = Some(Box::pin(batch));
    }

    pub(super) async fn drive<T>(&mut self, duty: impl Future<Output = T>) -> T {
        let Some(batch) = &mut self.0 else { return duty.await };
        tokio::pin!(duty);
        tokio::select! {
            // Poll the batch even when the foreground job completes immediately.
            biased;
            () = batch => { self.0 = None; duty.await }
            result = &mut duty => result,
        }
    }

    pub(super) async fn drain(self) {
        if let Some(batch) = self.0 {
            batch.await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn delayed_pair_survives_multiple_duties_and_drains_once() {
        let mut lane = MaterialLane::default();
        let (release, wait) = tokio::sync::oneshot::channel();
        let (done, result) = tokio::sync::oneshot::channel();
        lane.start(async move {
            wait.await.unwrap();
            done.send(1).unwrap();
        });
        for i in 0..3 {
            assert_eq!(lane.drive(async { i }).await, i);
            assert!(!lane.idle());
        }
        release.send(()).unwrap();
        lane.drive(async {}).await;
        assert!(lane.idle());
        lane.drain().await;
        assert_eq!(result.await.unwrap(), 1);
    }
}

#[cfg(test)]
#[tokio::test]
async fn material_delay_comparison() {
    use std::time::{Duration, Instant};
    for delay in [0, 100] {
        for parallel in [false, true] {
            for _ in 0..5 {
                let start = Instant::now();
                let material = async move {
                    if delay > 0 {
                        tokio::time::sleep(Duration::from_millis(delay)).await;
                    }
                };
                let duty = async {
                    let begin = start.elapsed();
                    tokio::task::yield_now().await;
                    (begin, start.elapsed())
                };
                let (begin, end) = if parallel {
                    let mut lane = MaterialLane::default();
                    lane.start(material);
                    let times = lane.drive(duty).await;
                    lane.drain().await;
                    times
                } else {
                    material.await;
                    duty.await
                };
                println!(
                    "parallel={parallel} delay_ms={delay} start_us={} finish_us={} drain_us={}",
                    begin.as_micros(),
                    end.as_micros(),
                    start.elapsed().as_micros()
                );
            }
        }
    }
}
