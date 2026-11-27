//! Per-invocation observations outside the consensus result.
use super::{CpuRetry, Hash64, KvSpillUsage, LocalInstance};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunPhase {
    Preflight,
    Prefill,
    Decision,
    RetryCpu,
    StopReadout,
    TraceRecords,
    MerkleSeal,
    Publish,
    CompareOriginal,
    ResultReady,
}

impl RunPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Preflight => "preflight",
            Self::Prefill => "prefill",
            Self::Decision => "decision",
            Self::RetryCpu => "retry_cpu",
            Self::StopReadout => "stop_readout",
            Self::TraceRecords => "trace_records",
            Self::MerkleSeal => "merkle_seal",
            Self::Publish => "publish",
            Self::CompareOriginal => "compare_original",
            Self::ResultReady => "result_ready",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct BodyIndexProgress {
    pub records_indexed: u64,
    pub records_total: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct RunProgress {
    pub job: Hash64,
    pub attempt: [u8; 32],
    pub phase: RunPhase,
    /// Count, including any imported verified prefix. A retried position counts once.
    pub position_committed: u32,
    /// Output tokens committed by this invocation, including a terminal EOS.
    pub output_tokens_committed: u32,
    pub host_quote_bytes: u64,
    pub host_reserved_bytes: u64,
    pub trace_spool_bytes: u64,
    /// Last observed body spool, including physical allocation at reservation.
    pub trace_spool: Option<super::trace::TraceSpoolUsage>,
    /// Producer indexing of numerical records after Stop fixes the tree geometry.
    pub body_index: Option<BodyIndexProgress>,
    /// Cumulative pager operations, including work performed by failed attempts.
    pub kv_spill: Option<KvSpillUsage>,
    pub cpu_retry: Option<CpuRetry>,
    pub root_sealed: bool,
    pub material_durable: bool,
}

type Observer<'a> = dyn Fn(&RunProgress, Option<&str>) + Send + Sync + 'a;

pub(super) struct Progress<'a> {
    observer: Option<&'a Observer<'a>>,
    pub(super) started: std::time::Instant,
    pub(super) state: RunProgress,
}

impl Progress<'_> {
    pub(super) fn observe_spool(&mut self, trace: &super::Trace) {
        self.state.trace_spool = trace.spool_usage();
        self.state.trace_spool_bytes = self.state.trace_spool.map_or(0, |s| s.written_bytes);
    }

    pub(super) fn record(&mut self, phase: RunPhase) {
        self.state.phase = phase;
        if let Some(observer) = self.observer {
            observer(&self.state, None);
        }
    }
}

impl<'a> LocalInstance<'a> {
    /// Observe local stage transitions and committed positions synchronously.
    /// The terminal notification carries the execution error or ResultReady.
    pub fn with_progress_observer(mut self, observer: impl Fn(&RunProgress, Option<&str>) + Send + Sync + 'a) -> Self {
        self.observer = Some(Box::new(observer));
        self
    }

    pub(super) fn tracked<T>(
        &self,
        job: Hash64,
        attempt: [u8; 32],
        run: impl FnOnce(&mut Progress<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut progress = Progress {
            observer: self.observer.as_deref(),
            started: std::time::Instant::now(),
            state: RunProgress {
                job,
                attempt,
                phase: RunPhase::Preflight,
                position_committed: 0,
                output_tokens_committed: 0,
                host_quote_bytes: 0,
                host_reserved_bytes: 0,
                trace_spool_bytes: 0,
                trace_spool: None,
                body_index: None,
                kv_spill: None,
                cpu_retry: None,
                root_sealed: false,
                material_durable: false,
            },
        };
        progress.record(RunPhase::Preflight);
        let result = run(&mut progress);
        progress.state.host_reserved_bytes = 0;
        match &result {
            Ok(_) => progress.record(RunPhase::ResultReady),
            Err(error) => {
                if let Some(observer) = progress.observer {
                    observer(&progress.state, Some(error));
                }
            }
        }
        result
    }
}

pub(super) type ProgressObserver<'a> = Box<Observer<'a>>;

#[cfg(test)]
mod tests {
    use super::super::*;

    #[test]
    fn ticket_comparison_precedes_ready_and_does_not_require_retained_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fixture.palwtir");
        let norm = prediction_fixture::write(&path, false, true, [8; 64]);
        let artifact = TirArtifactV1::open(&path).unwrap();
        let id = Hash64::from_u64_word(5);
        let events = std::sync::Mutex::new(Vec::new());
        let instance = LocalInstance::bind(&artifact, id, norm, &[id; ROLES]).unwrap().with_progress_observer(|state, reason| {
            events.lock().unwrap().push((*state, reason.map(ToOwned::to_owned)));
        });
        let original = instance.produce_trace(&[9, 2], 3, 400000, id, [3; 32], id, None).unwrap();
        {
            let events = events.lock().unwrap();
            let first = events.iter().find_map(|(s, _)| s.trace_spool).unwrap();
            let last = events.last().unwrap().0.trace_spool.unwrap();
            assert_eq!(first.reserved_bytes, last.reserved_bytes);
            assert!(first.written_bytes < last.written_bytes && last.written_bytes <= last.reserved_bytes);
            assert_eq!(last.written_bytes, original.spool.unwrap().written_bytes);
            assert!(events.iter().all(|(s, _)| s.trace_spool_bytes == s.trace_spool.map_or(0, |v| v.written_bytes)));
        }
        let request = TraceRequest { context_digest: id, answer_len: original.answer.tokens.len() as u32, open: None };
        events.lock().unwrap().clear();
        let expected = OriginalExpectation { ticket: original.ticket, trace_count: Some(original.roots[3].count() + 1) };
        let mismatch = instance.replay_trace_with_original(&[9, 2], 3, 400000, id, [3; 32], request, Some(expected));
        assert!(mismatch.is_err());
        {
            let events = events.lock().unwrap();
            assert!(events.iter().all(|(s, _)| s.phase == RunPhase::Preflight && s.position_committed == 0));
            assert!(events.last().unwrap().1.as_ref().unwrap().contains("TRACE count"));
        }
        for matching in [false, true] {
            events.lock().unwrap().clear();
            let mut ticket = original.ticket;
            if !matching {
                ticket[0] ^= 1;
            }
            let result = instance.replay_trace_with_ticket(&[9, 2], 3, 400000, id, [3; 32], request, Some(ticket));
            assert_eq!(result.is_ok(), matching);
            let events = events.lock().unwrap();
            let (state, reason) = events.last().unwrap();
            assert!(events.iter().all(|(s, _)| s.trace_spool.is_none()));
            assert!(state.root_sealed && !state.material_durable);
            assert_eq!(state.host_reserved_bytes, 0);
            if matching {
                assert_eq!(state.phase, RunPhase::ResultReady);
                assert_eq!(events[events.len() - 2].0.phase, RunPhase::CompareOriginal);
            } else {
                assert_eq!(state.phase, RunPhase::CompareOriginal);
                assert_eq!(reason.as_deref(), Some("complete replay differs from external Original ticket"));
                assert!(!events.iter().any(|(p, _)| p.phase == RunPhase::ResultReady));
            }
        }
    }
}
