//! Local, per-consensus-instance telemetry. A successful import still needs
//! the ordinary selected-state scan. No counter below grants authority.
use crate::BlockHash;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Step {
    Sending,
    AwaitingBody,
    CheckingBody,
    Importing,
}

#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Latest {
    attempt: u64,
    import_epoch: u64,
    tip: BlockHash,
    claim: BlockHash,
    source: BlockHash,
    step: Step,
    // None while the flow still owns the attempt. A canceled blocking
    // import may eventually write data, but the flow has not confirmed it.
    confirmed: Option<bool>,
}

#[derive(Default, Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Counts {
    attempts: u64,
    in_flight: u64,
    confirmed_imports: u64,
    unconfirmed: u64,
    latest: Option<Latest>,
}

#[derive(Default)]
pub struct Transfers(Mutex<Counts>);

impl Transfers {
    fn lock(&self) -> std::sync::MutexGuard<'_, Counts> {
        self.0.lock().unwrap_or_else(|err| err.into_inner())
    }

    pub fn snapshot(&self) -> serde_json::Value {
        let counts = *self.lock();
        serde_json::json!(counts)
    }

    pub fn begin(self: &Arc<Self>, import_epoch: u64, tip: BlockHash, claim: BlockHash, source: BlockHash) -> Option<Attempt> {
        let mut s = self.lock();
        let attempt = s.attempts.checked_add(1)?;
        s.attempts = attempt;
        s.in_flight += 1;
        s.latest = Some(Latest { attempt, import_epoch, tip, claim, source, step: Step::Sending, confirmed: None });
        Some(Attempt { owner: self.clone(), attempt, confirmed: false })
    }
}

#[must_use]
pub struct Attempt {
    owner: Arc<Transfers>,
    attempt: u64,
    confirmed: bool,
}

impl Attempt {
    pub fn step(&self, step: Step) {
        if let Some(row) = self.owner.lock().latest.as_mut().filter(|row| row.attempt == self.attempt) {
            row.step = step;
        }
    }

    pub fn confirm(mut self) {
        self.confirmed = true;
    }
}

impl Drop for Attempt {
    fn drop(&mut self) {
        let mut s = self.owner.lock();
        s.in_flight -= 1;
        if self.confirmed {
            s.confirmed_imports += 1;
        } else {
            s.unconfirmed += 1;
        }
        if let Some(row) = s.latest.as_mut().filter(|row| row.attempt == self.attempt) {
            row.confirmed = Some(self.confirmed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn material_transfer_cancellation_records_the_stage_and_respects_a_newer_reader() {
        let h = BlockHash::from_u64_word;
        let metrics = Arc::new(Transfers::default());
        let old = metrics.begin(4, h(1), h(2), h(3)).unwrap();
        old.step(Step::AwaitingBody);
        let current = metrics.begin(5, h(4), h(5), h(6)).unwrap();
        current.step(Step::CheckingBody);
        old.step(Step::Importing);
        old.confirm();
        let active = metrics.snapshot();
        assert_eq!(active["inFlight"], 1);
        assert_eq!(active["latest"]["importEpoch"], 5);
        assert_eq!(active["latest"]["step"], "checkingBody");
        assert!(active["latest"]["confirmed"].is_null());
        drop(current);
        let ended = metrics.snapshot();
        assert_eq!(ended["attempts"], 2);
        assert_eq!(ended["inFlight"], 0);
        assert_eq!(ended["confirmedImports"], 1);
        assert_eq!(ended["unconfirmed"], 1);
        assert_eq!(ended["latest"]["confirmed"], false);
        let retry = metrics.begin(5, h(4), h(5), h(6)).unwrap();
        retry.step(Step::Importing);
        retry.confirm();
        assert_eq!(metrics.snapshot()["latest"]["confirmed"], true);
        assert_eq!(metrics.snapshot()["unconfirmed"], 1);
    }
}
