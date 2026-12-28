//! RFC-0006 planned stops. Direct emergency signals do not traverse this
//! gate. The diagnostic response cannot authorize a future shutdown.
use super::{
    Config, ConsensusManager, ConsensusSessionOwned, DaaScoreTimestamp, FlowContext, GetPalwFenceScheduleResponse, MiningRuleEngine,
    RpcCoreService, RpcError, RpcResult, Shutdown, ShutdownResponse,
};
use crate::{resident_observation::import_epoch, tb1_committee::maintenance::hold};
use kaspa_consensus_core::{Hash64, api::ConsensusApi};
use std::{
    io,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

pub(super) const VIEW: &str = "tb1-maintenance-v1";
const MAX_AGE: Duration = Duration::from_secs(5);
const GRACE: Duration = Duration::from_secs(1);

pub(super) struct Gate {
    pub(super) protected: bool,
    // Correlates a supervised local process with a read. No signal, key
    // access, RPC privilege or right to bypass a hold is granted by this ID.
    supervisor: Option<String>,
    reads: Arc<Semaphore>,
    stops: Arc<Semaphore>,
}

fn denied(reason: &str) -> RpcError {
    RpcError::General(format!("TB1 maintenance hold ({reason})"))
}

fn canonical(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

impl Gate {
    pub(super) fn new(protected: bool, id: Option<String>) -> Self {
        Self {
            protected,
            supervisor: id.filter(|s| canonical(s, 64) && s.bytes().any(|b| b != b'0')),
            reads: Arc::new(Semaphore::new(1)),
            stops: Arc::new(Semaphore::new(1)),
        }
    }

    fn expected(&self, key: &str) -> RpcResult<Hash64> {
        let invalid = || denied("supervisor or selection unavailable");
        let (tip, id) = key.split_once('/').ok_or_else(invalid)?;
        if !canonical(tip, 128) || !canonical(id, 64) || self.supervisor.as_deref() != Some(id) {
            return Err(invalid());
        }
        tip.parse().map_err(|_| invalid())
    }

    fn reserve(&self) -> RpcResult<OwnedSemaphorePermit> {
        self.stops.clone().try_acquire_owned().map_err(|_| denied("stop already pending"))
    }
}

#[derive(Clone)]
struct Reader {
    session: ConsensusSessionOwned,
    manager: Arc<ConsensusManager>,
    config: Arc<Config>,
    flow: Arc<FlowContext>,
    mining: Arc<MiningRuleEngine>,
    reads: Arc<Semaphore>,
    protected: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Point {
    tip: Hash64,
    daa: u64,
    timestamp: u64,
    epoch: u64,
    generation: u64,
}

struct Observation {
    point: Point,
    reason: Option<&'static str>,
    started: Instant,
}

fn changed() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, "unstable maintenance view")
}

impl Observation {
    // Generation alone does not reflect a lost peer or a participation hold.
    // Re-evaluate the live mining gate using the already verified header.
    fn check_delivery(&self, current: bool, connected: impl FnOnce(DaaScoreTimestamp) -> bool, now: Instant) -> RpcResult<()> {
        let sink = DaaScoreTimestamp { daa_score: self.point.daa, timestamp: self.point.timestamp };
        if !current || !connected(sink) || now < self.started || now.duration_since(self.started) >= MAX_AGE {
            return Err(denied("stale observation"));
        }
        Ok(())
    }

    fn admit(&self, expected_epoch: Option<u64>, now: Instant) -> RpcResult<()> {
        if let Some(reason) = self.reason {
            return Err(denied(reason));
        }
        if expected_epoch.is_some_and(|epoch| epoch != self.point.epoch) || now.saturating_duration_since(self.started) >= MAX_AGE {
            return Err(denied("observation expired or import changed"));
        }
        Ok(())
    }
}

// Consuming the sole reservation is a local decision. It is never
// serialized, and only a fresh second native observation may commit it.
fn commit_stop(
    reservation: OwnedSemaphorePermit,
    first: &Observation,
    last: &Observation,
    now: Instant,
    close: impl FnOnce() -> RpcResult<()>,
    signal: impl FnOnce(),
) -> RpcResult<()> {
    first.admit(None, now)?;
    last.admit(Some(first.point.epoch), now)?;
    if now < last.started || last.started.saturating_duration_since(first.started) < GRACE {
        return Err(denied("missing final observation"));
    }
    close()?;
    reservation.forget();
    signal();
    Ok(())
}

impl Reader {
    fn point(&self, api: &dyn ConsensusApi) -> io::Result<Point> {
        if !self.manager.is_current_consensus_v1(api) {
            return Err(changed());
        }
        let generation = api.palw_producer_read_generation_v1().ok_or_else(changed)?;
        let epoch = import_epoch(api)?;
        let tip = api.get_checked_sink_v1().map_err(io::Error::other)?;
        let header = api.get_header(tip).map_err(io::Error::other)?;
        if header.hash != tip
            || kaspa_consensus_core::hashing::header::hash(&header) != tip
            || api.get_virtual_daa_score() < header.daa_score
        {
            return Err(changed());
        }
        let daa = header.daa_score;
        let timestamp = header.timestamp;
        // The sync predicates of getSyncStatus, without a mining override.
        if !self.flow.is_consensus_participation_allowed()
            || !self.mining.is_sink_recent_and_connected(header.into())
            || api.is_consensus_in_transitional_ibd_state()
            || (self.config.params.isolated_gc2_profile().is_some() && api.gc2_publication_ready_v1()? != generation)
            || api.palw_producer_read_generation_v1() != Some(generation)
            || !self.manager.is_current_consensus_v1(api)
        {
            return Err(changed());
        }
        Ok(Point { tip, daa, timestamp, epoch, generation })
    }

    // No signal or shutdown side effect in the blocking worker, even if
    // the caller times out or disconnects during a native history read.
    async fn read(&self, expected: Option<Hash64>) -> RpcResult<Observation> {
        let started = Instant::now();
        let permit = self.reads.clone().try_acquire_owned().map_err(|_| denied("observation busy"))?;
        let reader = self.clone();
        let result = self.session.clone().spawn_blocking(move |api| {
            let _permit = permit;
            let point = reader.point(api)?;
            if expected.is_some_and(|tip| tip != point.tip) {
                return Err(changed());
            }
            let reason = if reader.protected { hold(api, &reader.config.params, point.tip, point.daa)? } else { None };
            if point != reader.point(api)? {
                return Err(changed());
            }
            Ok(Observation { point, reason, started })
        });
        let row = tokio::time::timeout(MAX_AGE, result)
            .await
            .map_err(|_| denied("observation timed out"))?
            .map_err(|_: io::Error| denied("selection, sync or duty history unavailable"))?;
        self.fresh(&row)?;
        Ok(row)
    }

    // No async yield between this final publication check and the signal.
    fn fresh(&self, row: &Observation) -> RpcResult<()> {
        let valid = self.session.with_consensus_api_v1(|api| {
            self.manager.is_current_consensus_v1(api)
                && api.palw_producer_read_generation_v1() == Some(row.point.generation)
                && self.manager.is_current_consensus_v1(api)
        });
        row.check_delivery(valid, |sink| self.mining.is_sink_recent_and_connected(sink), Instant::now())
    }
}

impl RpcCoreService {
    pub fn with_tb1_maintenance(mut self, protected: bool, supervisor: Option<String>) -> Self {
        self.maintenance = Gate::new(protected, supervisor);
        self
    }

    fn maintenance_reader(&self) -> Reader {
        Reader {
            session: self.consensus_manager.consensus().unguarded_session(),
            manager: self.consensus_manager.clone(),
            flow: self.flow_context.clone(),
            mining: self.mining_rule_engine.clone(),
            config: self.config.clone(),
            reads: self.maintenance.reads.clone(),
            protected: self.maintenance.protected,
        }
    }

    pub(super) async fn tb1_maintenance_view(&self, key: &str) -> RpcResult<GetPalwFenceScheduleResponse> {
        let expected = self.maintenance.expected(key)?;
        let reader = self.maintenance_reader();
        let row = reader.read(Some(expected)).await?;
        let view_json = serde_json::json!({
            "kind":VIEW, "version":1, "readOnly":true,
            "network":self.config.params.net.to_string(), "genesis":self.config.params.genesis.hash,
            "selectedTip":row.point.tip, "selectedDaa":row.point.daa.to_string(),
            "virtualGeneration":row.point.generation.to_string(), "importEpoch":row.point.epoch.to_string(),
            "pid":std::process::id(), "protectedHolder":reader.protected,
            "canStop":row.reason.is_none(), "reason":row.reason.unwrap_or("quiet"),
        })
        .to_string();
        reader.fresh(&row)?;
        Ok(GetPalwFenceScheduleResponse { available: true, found: true, now_daa: row.point.daa, view_json })
    }

    // The unsafe-RPC permission check stays at the ordinary entry point.
    // Receipt acknowledges the request. A new duty during response delivery
    // cancels the planned stop, including the core shutdown notification.
    pub(super) async fn request_tb1_shutdown(&self) -> RpcResult<ShutdownResponse> {
        let reservation = self.maintenance.reserve()?;
        let reader = self.maintenance_reader();
        let first = reader.read(None).await?;
        first.admit(None, Instant::now())?;
        let core = self.core.clone();
        let trigger = self.core_shutdown_request.trigger.clone();
        tokio::spawn(async move {
            tokio::time::sleep(GRACE).await;
            let result = async {
                first.admit(None, Instant::now())?;
                let last = reader.read(None).await?;
                commit_stop(
                    reservation,
                    &first,
                    &last,
                    Instant::now(),
                    || {
                        reader.fresh(&last)?;
                        first.admit(None, Instant::now())
                    },
                    || {
                        trigger.trigger();
                        core.shutdown();
                    },
                )
            }
            .await;
            if let Err(error) = result {
                kaspa_core::warn!("Planned TB1 shutdown deferred: {error}");
            }
        });
        Ok(ShutdownResponse {})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn observed(started: Instant, n: u64) -> Observation {
        Observation {
            point: Point { tip: Hash64::from_u64_word(n), daa: 12, timestamp: 55, epoch: 7, generation: n },
            reason: None,
            started,
        }
    }

    #[test]
    fn supervised_observation_requires_the_right_run_and_canonical_tip() {
        let id = "ca".repeat(32);
        let tip = Hash64::from_u64_word(23);
        let gate = Gate::new(true, Some(id.clone()));
        let key = format!("{tip}/{id}");
        assert_eq!(gate.expected(&key).unwrap(), tip);
        for invalid in [
            tip.to_string(),
            format!("{tip}/{}", "cd".repeat(32)),
            format!("{key}/"),
            format!("{tip}/{}", id.to_uppercase()),
            format!("{}/{}", "aa".repeat(63), id),
        ] {
            assert!(gate.expected(&invalid).is_err());
        }
        for missing in [None, Some("0".repeat(64)), Some("ab".repeat(31))] {
            assert!(Gate::new(true, missing).expected(&key).is_err());
        }
        let permit = gate.reserve().unwrap();
        assert!(gate.reserve().is_err());
        drop(permit);
        assert!(gate.reserve().is_ok());
    }

    #[test]
    fn loss_of_participation_after_history_read_cancels_delivery_even_at_the_same_tip() {
        let start = Instant::now();
        let row = observed(start, 10);
        assert!(row.check_delivery(true, |sink| (sink.daa_score, sink.timestamp) == (12, 55), start).is_ok());
        assert!(row.check_delivery(true, |_| false, start).is_err());
        assert!(row.check_delivery(false, |_| true, start).is_err());
        assert!(row.check_delivery(true, |_| true, start + MAX_AGE).is_err());
    }

    #[test]
    fn delayed_duty_import_replacement_and_late_reads_cannot_trigger_shutdown() {
        let gate = Gate::new(true, None);
        let start = Instant::now();
        let never = || -> () { panic!("stale request must not signal shutdown") };
        for case in 0..7 {
            let mut first = observed(start, 10);
            let mut last = observed(start + GRACE, 11);
            let mut now = last.started;
            match case {
                0 => first.reason = Some("activeRole"),
                1 => last.reason = Some("independentRound"),
                2 => last.point.epoch += 1,
                3 => now = start + MAX_AGE,
                4 => last.started = start,
                5 => now = start,
                _ => (),
            }
            let result = commit_stop(
                gate.reserve().unwrap(),
                &first,
                &last,
                now,
                || {
                    assert_eq!(case, 6);
                    Err(denied("same-tip publication changed"))
                },
                never,
            );
            assert!(result.is_err());
        }
        // A new selected block after the grace is allowed only after its
        // own complete successful read. The previous point did not grant it.
        let first = observed(start, 10);
        let last = observed(start + GRACE, 11);
        let mut triggered = 0;
        commit_stop(gate.reserve().unwrap(), &first, &last, last.started, || Ok(()), || triggered += 1).unwrap();
        assert_eq!(triggered, 1);
        assert!(gate.reserve().is_err());
    }
}
