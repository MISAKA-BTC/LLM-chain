//! ADR-0125: the execution lane's producer — a round block in every one-second round this node's bond
//! holds a permit for.
//!
//! The lane is permissioned by the chain, not by work: each span's schedule — the attempt claims that
//! reached `Final` two spans before, seeded at the span's first chain block by the latest
//! attempt-carrying chain block of the span between (ADR-0130) — grants each round's permits to bonds,
//! at most one an operator and never in two consecutive rounds of the span. This service
//! asks the node's own consensus which permits the current round has
//! (`ConsensusApi::palw_round_view_v1`), and when one names the producer's bond and has not been used,
//! it takes an ordinary template (the mining manager's transaction selection), has consensus re-shape
//! it into a round block (`round_adapt_block_template`: the lane's parents, algo 10, a zero-subsidy
//! coinbase naming the bond's registered payout), solves the lane's constant PoW, signs the permit
//! envelope over the solved header and submits the block.
//!
//! It holds the same credentials the attempt producer does — `--palw-producer-key` and
//! `--palw-producer-bond` — because a permit is the bond's, and the signature the header stage checks
//! is the bond's key's. The fees the round block's transactions pay reach the bond's payout when a
//! chain block merges it and grants the permit.
//!
//! Opt-in realtime EXEC checks the current round against the selected schedule.
//! The native template chooses the anchor under the active contract. The following backfill behavior belongs to the legacy ticket path.
//!
//! **Where the schedule's permits are TICKETS, it signs every one of its bond's that it can see —
//! past rounds included** (the 2026-09-23 route-matrix re-audit's #1). Past ADR-0151's bundle a
//! span's tickets sit on consecutive rounds from the round of the block that OPENS the span, plus a
//! three-round lead. But a round block anchors at the sink's SELECTED PARENT, so this node reads span
//! `n`'s schedule only once the next chain block on top of the opening block has arrived — on
//! testnet-12, where the DAA moves only on 120 s heartbeats, often a whole heartbeat later. Signing
//! only the wall clock's current round then used a span's tickets from the moment the view flipped:
//! about 38% of them at an exponential 120 s gap, none at all when the next chain block came 123 s or
//! more after the opener. Consensus takes a backdated round — a round block's timestamp need only be
//! its round's and past the median time (`round_adapt_block_template` stamps
//! `max(round start, MTP + 1)` and refuses a round the median time has passed) — so each visible
//! ticket of this bond on a round after the last one signed and not after the current one is signed,
//! oldest first. The residual moves to the window's TAIL: a ticket whose round is still ahead when
//! the view flips to the next span is lost, and the head of the window, which was the whole loss, is
//! not.

mod counters;
mod import;
use import::{ImportEpoch, ImportWatch};
mod realtime;
use realtime::{Interrupted, Production};
use kaspa_consensus_core::coinbase::MinerData;
use kaspa_consensus_core::network::NetworkId;
use kaspa_consensus_core::palw_execution_lane_v1::{
    PALW_EXEC_ENVELOPE_VERSION_V1, PALW_EXEC_MLDSA87_CONTEXT, PALW_EXEC_ROUND_MS, PalwExecEnvelopeV1, PalwExecScheduleV1,
    palw_exec_signing_message_v1, palw_execution_round_v1,
};
use kaspa_consensus_core::palw_state_v2::PalwBondKeyV2;
use kaspa_consensusmanager::ConsensusManager;
use kaspa_core::task::service::{AsyncService, AsyncServiceFuture};
use kaspa_core::{info, trace, warn};
use kaspa_mining::manager::MiningManagerProxy;
use kaspa_p2p_flows::flow_context::FlowContext;
use std::sync::Arc;

pub const PALW_ROUND_PRODUCER: &str = "palw-round-producer";

/// The most nonces one round block's search tries. The lane's target is `2⁻¹⁶`, so this is sixteen
/// times the expected work — enough that a miss means something is wrong rather than unlucky.
const NONCES_PER_ROUND_BLOCK: u64 = 1 << 20;

/// The refusal text of a round the chain's clock floor would refuse (`round_adapt_block_template` asks the header stage's
/// own predicate): the ticket is passed over without a signature, as an expired one is.
const ROUND_PAST_THE_CLOCK_FLOOR: &str = "the round is past the clock floor (not signed)";

/// How often the worker looks at the clock between rounds.
const POLL_MS: u64 = realtime::POLL_MS;

pub struct PalwRoundProducerConfig {
    /// Path to the 32-byte hex ML-DSA-87 seed whose verification key the bond registered.
    pub key_path: String,
    /// `<txid>:<index>` of the bond output.
    pub bond: String,
    pub network_id: NetworkId,
    /// The chain this producer signs for — bound into the network domain, as the attempt producer's is.
    pub genesis_hash: kaspa_hashes::Hash64,
    /// Rounds are whole seconds since this.
    pub genesis_timestamp_ms: u64,
    /// Where the last round this producer signed for survives a restart (ADR-0125 §7.3): a permit is
    /// one block, and a node restarted inside a round must not sign a second block for it.
    pub last_signed_round_path: std::path::PathBuf,
    /// **RFC-0008 v2**: the chain's `palw_exec_payload_v2` fence (`Params::palw_exec_payload_v2_fence`), `None` on every shipped
    /// ruleset. From it a round block carries a `PXE2` `EXEC_TX` envelope — the `PXR1` one is refused by name past the fence — so a
    /// producer that kept signing `PXR1` would stop the permit lane at the fence.
    pub exec_v2_fence: Option<kaspa_consensus_core::config::params::ForkActivation>,
}

pub struct PalwRoundProducerService {
    pub(crate) realtime: bool,
    pub(crate) local_publish: Option<crate::palw_producer::local_publish::LocalPublish>,
    config: PalwRoundProducerConfig,
    consensus_manager: Arc<ConsensusManager>,
    mining_manager: MiningManagerProxy,
    flow_context: Arc<FlowContext>,
    key: Option<kaspa_pq_validator_core::ValidatorKey>,
    bond: Option<PalwBondKeyV2>,
    shutdown: kaspa_utils::triggers::SingleTrigger,
}

impl PalwRoundProducerService {
    pub fn new(
        config: PalwRoundProducerConfig,
        consensus_manager: Arc<ConsensusManager>,
        mining_manager: MiningManagerProxy,
        flow_context: Arc<FlowContext>,
    ) -> Self {
        let key = match crate::palw_producer::identity::load_seed(&config.key_path, Some(&config.bond), &flow_context.config.params) {
            Ok(seed) => Some(kaspa_pq_validator_core::ValidatorKey::from_seed(seed)),
            Err(err) => {
                warn!("[{PALW_ROUND_PRODUCER}] {err} — the round lane is not produced");
                None
            }
        };
        let bond = match crate::palw_producer::parse_outpoint(&config.bond) {
            Ok(outpoint) => Some(PalwBondKeyV2(outpoint)),
            Err(err) => {
                warn!("[{PALW_ROUND_PRODUCER}] {err} — the round lane is not produced");
                None
            }
        };
        Self { realtime: false, local_publish: None, config, consensus_manager, mining_manager, flow_context, key, bond, shutdown: Default::default() }
    }

    /// Whether the bond's key and outpoint loaded — the worker produces nothing otherwise, and the
    /// daemon says so in one `PALW duties NOT as planned` line (`crate::palw_duties`).
    pub fn bond_identity_loaded(&self) -> bool {
        self.key.is_some() && self.bond.is_some()
    }

    async fn tick(&self, timer: &mut Option<tokio::time::Interval>) -> bool {
        let wait = async {
            match timer {
                Some(interval) => { interval.tick().await; }
                None => tokio::time::sleep(std::time::Duration::from_millis(POLL_MS)).await,
            }
        };
        tokio::select! {
            _ = wait => true,
            _ = self.shutdown.listener.clone() => false,
        }
    }

    pub async fn worker(self: &Arc<Self>) {
        let (Some(key), Some(bond)) = (self.key.as_ref(), self.bond) else {
            info!("[{PALW_ROUND_PRODUCER}] not producing (see the startup warning above)");
            return;
        };
        info!("[{PALW_ROUND_PRODUCER}] starting — ADR-0125 execution lane, bond {}:{}", bond.0.transaction_id, bond.0.index);
        // A fresh direct Genesis has no earlier ticket contract. Losing
        // activation (including on reorg) must never trigger a back-scan.
        let params = &self.flow_context.config.params;
        let direct = params.palw_tb1_direct.is_some() && params.is_paid_devnet();
        if direct && !self.realtime {
            info!("[{PALW_ROUND_PRODUCER}] direct Genesis requires explicit realtime EXEC. No legacy rounds will be signed.");
            return;
        }
        // A Mainnet market annex is always current-round only. Opting out
        // must never turn a missed slot into a legacy back-signing request.
        let public_exec = self.flow_context.config.params.palw_public_gc2.as_ref()
            .and_then(|profile| profile.exec_annex_activation_daa());
        if let Some(at) = public_exec {
            info!("[{PALW_ROUND_PRODUCER}] Mainnet market EXEC cut {at}, realtime producer enabled: {}", self.realtime);
        }
        if self.realtime {
            if direct {
                info!("[{PALW_ROUND_PRODUCER}] realtime EXEC_TX requires a selected assignment. Round blocks supply no TB1 selected edges or confirmation work.");
            }
            let Some(schedule) = params.palw_winner_schedule_policy() else {
                warn!("[{PALW_ROUND_PRODUCER}] missing validated EXEC schedule");
                return;
            };
            let Some((slots, longest)) = realtime::calendar(schedule.exec_slot_mask) else {
                warn!("[{PALW_ROUND_PRODUCER}] invalid protected slot calendar");
                return;
            };
            info!("[{PALW_ROUND_PRODUCER}] realtime EXEC schedule DAA {}: at most {slots}/64 slots, longest run {longest}, \
                publication lead {}, lifetime {} slots, schedule horizon {} slots",
                schedule.activation_daa, schedule.publication_lead_slots, schedule.permit_lifetime_slots, schedule.max_schedule_slots);
        }
        let network_domain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            self.config.network_id.to_string().as_bytes(),
            Some(self.config.genesis_hash),
        );
        // ADR-0125 §7.3: never sign a round at or below the last one signed before a restart — two
        // blocks for one permit burn the permit and slash the bond, whoever's crash caused them. Past
        // it, the highest round this run TRIED: a round refused once (the median time passed it) is
        // not tried again. An empty unsigned template can be refreshed on
        // demand. Interrupted unsigned reads can retry before reservation.
        let mut last_round = match last_signed_round(&self.config.last_signed_round_path) {
            Ok(round) => round,
            Err(err) => {
                warn!("[{PALW_ROUND_PRODUCER}] cannot read permit signing journal: {err}");
                return;
            }
        };
        // Legacy lane only. Realtime reads use the bounded dispatch below.
        let mut polled_round = 0u64;
        let mut polled_tip = None;
        let mut dispatch = realtime::Dispatch::default();
        let mut clock = realtime::clock::Clock::default();
        let mut imports = ImportWatch::default();
        let track_import = self.realtime || public_exec.is_some();
        let mut recent = realtime::Recent::default();
        let mut produced = 0u64;
        // A slow template must not add a full sleep to every subsequent
        // phase. Skip missed wakeups; never enumerate past EXEC rounds.
        let mut timer = self.realtime.then(|| {
            let delay = realtime::first_delay(kaspa_core::time::unix_now(), self.config.genesis_timestamp_ms);
            let start = tokio::time::Instant::now() + std::time::Duration::from_millis(delay);
            let mut interval = tokio::time::interval_at(start, std::time::Duration::from_millis(POLL_MS));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            interval
        });
        loop {
            if !self.tick(&mut timer).await {
                break;
            }
            let session = self.consensus_manager.consensus().unguarded_session();
            let Ok(epoch) = session.clone().spawn_blocking(move |api| ImportEpoch::capture(api, track_import)).await else {
                dispatch.observe_parent(None, &mut recent);
                clock = Default::default();
                continue;
            };
            // A replacement or a completed import can resume at the same
            // sink and generation. Retire local hints, never the journals,
            // signed-round high-water mark, deadline or probe budget.
            if imports.changed(session.weak_consensus_api_v1(), epoch) {
                dispatch.import_changed(&mut recent);
                clock = Default::default();
                polled_tip = None;
                polled_round = 0;
            }
            // get_sink reads the already published virtual state. Avoid a
            // second blocking-pool queue after the IBD store check. This is
            // only a poll hint. The permit lookup still checks the current
            // instance, selected parent, score and publication on both sides.
            let published_tip = || session.with_consensus_api_v1(|api| api.get_sink());
            // A round block nobody hears is a permit spent on nothing, and one on a chain this node
            // may not extend is a block the network refuses — the heartbeat miner's two holds.
            if !(self.flow_context.hub().has_peers() && self.flow_context.is_consensus_participation_allowed()) {
                if self.realtime {
                    // A handover or a changed score can leave the sink
                    // unchanged and reverse again before peers return.
                    let tip = published_tip();
                    dispatch.observe_view(tip, session.get_virtual_daa_score(), session.weak_consensus_api_v1(), &mut recent);
                }
                continue;
            }
            let tip = if self.realtime { published_tip() } else { session.async_get_sink().await };
            let observed = (self.realtime || public_exec.is_some()).then(|| session.get_virtual_daa_score());
            let active_daa = observed.filter(|&daa| self.realtime && self.realtime_active(daa));
            if active_daa.is_none() && !legacy_rounds_allowed(direct, public_exec, observed) {
                dispatch.observe_parent(None, &mut recent);
                clock = Default::default();
                continue;
            }
            let realtime = active_daa.is_some();
            // Before a configured cut the old ticket scan is still legal.
            // Its physical header can remain below the cut even as the
            // candidate DAA advances at the very same selected parent.
            let legacy = if let Some(daa) = observed.filter(|_| !realtime) {
                let Ok(generation) = session.with_consensus_api_v1(|api| self.selected_generation(api, epoch, tip, daa)) else {
                    continue;
                };
                Some(LegacyScan { tip, daa, generation })
            } else {
                None
            };
            // Sample after the peer, IBD and selected-parent checks. Those
            // reads can span the boundary of a one-second entitlement.
            let sampled = std::time::Instant::now();
            let now_ms = kaspa_core::time::unix_now();
            let now_round = palw_execution_round_v1(now_ms, self.config.genesis_timestamp_ms);
            if let Some(daa) = active_daa {
                dispatch.observe_view(tip, daa, session.weak_consensus_api_v1(), &mut recent);
            } else if self.realtime {
                dispatch.observe_parent(None, &mut recent);
            }
            if realtime && !dispatch.due(now_round, now_ms.saturating_sub(self.config.genesis_timestamp_ms)) {
                continue;
            }
            let arrivals = if realtime {
                // Snapshot before reading the template, or a transaction that
                // arrives during the read could be mistaken for old demand.
                let stats = self.mining_manager.snapshot();
                (stats.high_priority_tx_counts, stats.low_priority_tx_counts, self.mining_manager.template_revision())
            } else { (0, 0, 0) };
            let mut publication_change = None;
            let rounds = if let Some(candidate_daa) = active_daa {
                // Both anchor policies use the same bounded poll. Only a
                // selected, unused permit can reach template production.
                session.with_consensus_api_v1(|api| {
                    dispatch.revalidate_empty(now_round, &mut recent,
                        || self.selected_generation(api, epoch, tip, candidate_daa),
                        |id| realtime::candidate_status(api, id));
                });
                publication_change = dispatch.refresh_empty(tip, candidate_daa, now_round, || {
                    (session.weak_consensus_api_v1(), session.with_consensus_api_v1(|api| api.palw_producer_read_generation_v1()))
                });
                if !dispatch.poll(tip, candidate_daa, now_round, last_round, arrivals) { continue; }
                vec![now_round]
            } else {
                match session.async_palw_schedule_signing_rounds(tip).await {
                    Ok(Some(rounds)) => {
                        if polled_tip == Some(tip) { continue; }
                        polled_tip = Some(tip);
                        rounds
                    }
                    Ok(None) => {
                        if now_round <= last_round || now_round <= polled_round { continue; }
                        let Some(status) = session.async_palw_round_lane_status_v1(now_round).await else { continue; };
                        polled_round = now_round;
                        rounds_to_sign_v1(status.tickets_only.then_some(status.schedule.as_ref()).flatten(), &bond, last_round, now_round)
                    }
                    Err(_) => continue,
                }
            };
            for round in rounds {
                // A pre-cut scan can restart after an intervening publication.
                // Never revisit its completed prefix or a prior journal entry.
                if legacy.is_some() && round <= last_round { continue; }
                let reads = dispatch.reads();
                let wake = dispatch.wake();
                let probe = |outcome: &'static str, empty_generation: Option<u64>, observation| {
                    if let Some(daa) = active_daa {
                        self.record_poll(&session, epoch, tip, daa, round, reads, wake, arrivals, outcome, publication_change, empty_generation, observation);
                    }
                };
                // Start the monotonic budget on the first read, even if the
                // view moves or is unavailable before we find a permit.
                let window = active_daa.map(|daa| {
                    let end = dispatch.limit_deadline(sampled, now_ms.saturating_sub(self.config.genesis_timestamp_ms));
                    (daa, end)
                });
                let (view, unsigned, observation) = if let Some((daa, end)) = window {
                    // A permit lookup may have to restore selected history.
                    // Wait for this single worker, with queue time charged to
                    // the same round. Do not abandon a reader on each tick.
                    let producer = Arc::clone(self);
                    let Some(policy) = self.flow_context.config.params.palw_exec_schedule else {
                        probe(dispatch.interrupted(Interrupted::Unavailable, &mut recent, &mut last_round), None, None);
                        continue;
                    };
                    let owner = session.weak_consensus_api_v1();
                    let mut prior = std::mem::take(&mut clock);
                    let (lookup, returned) = session.clone().spawn_blocking(move |api| {
                        let result = prior.lookup(
                            owner, tip, daa,
                            || producer.check_current_round(round, end).is_ok(),
                            || producer.selected_generation(api, epoch, tip, daa),
                            |cached| {
                                realtime::clock::Sample::at(&policy, producer.config.genesis_timestamp_ms, round, || {
                                    cached.or_else(|| api.palw_schedule_rate_clock_ms(tip, daa).ok().flatten())
                                })
                            },
                            || api.palw_round_view_for_candidate_v1(tip, daa, round),
                        );
                        (result, prior)
                    }).await;
                    clock = returned;
                    if let Some(tx) = self.flow_context.config.params.palw_tx_profile_at(daa).filter(|p| p.t13_market_1.is_some()) {
                        if let Some(idle) = clock.monitor(policy.rate_clock.origin_ms(), now_ms, tx.recovery.max_inactivity_ms) {
                            warn!("[{PALW_ROUND_PRODUCER}] selected clock idle for {idle} ms at {tip} DAA {daa}, refreshing on next eligible poll");
                        }
                    }
                    match lookup {
                        Ok((realtime::clock::Lookup::Held(sample), publication)) => {
                            probe("clock-held", None, Some((sample, publication)));
                            continue;
                        }
                        Ok((realtime::clock::Lookup::Checked(view, sample), publication)) => {
                            (view, Some((daa, end, publication)), Some((sample, publication)))
                        }
                        Err(reason) => {
                            probe(dispatch.interrupted(reason, &mut recent, &mut last_round), None, None);
                            continue;
                        }
                    }
                } else {
                    let view = if let Some(scan) = legacy {
                        let Ok(view) = session.with_consensus_api_v1(|api| scan.read(
                            || self.selected_generation(api, epoch, scan.tip, scan.daa),
                            || api.palw_round_view_for_candidate_v1(scan.tip, scan.daa, round),
                        )) else {
                            polled_tip = None;
                            polled_round = 0;
                            break;
                        };
                        view
                    } else {
                        if session.async_get_sink().await != tip {
                            dispatch.observe_parent(None, &mut recent);
                            break;
                        }
                        session.palw_round_view_v1(round)
                    };
                    (view, None, None)
                };
                let Some(view) = view else {
                    if realtime {
                        dispatch.unavailable();
                        probe("view-unavailable", None, observation);
                        trace!("[{PALW_ROUND_PRODUCER}] round {round}: selected permit view unavailable");
                    }
                    continue;
                };
                // The signed round starts at genesis. Its global SCHEDULE
                // slot has a separate origin and owns the TX/SLICE journal.
                let expected_slot = observation.and_then(|(sample, _)| sample.slot);
                let matches = |plan: &kaspa_consensus_core::palw_state_v2::exec_carrier::PlannedPermit| {
                    realtime::matches_plan(tip, round, expected_slot, plan.selected_parent, plan.signed_round, plan.slot)
                };
                let Some(permit) = view.permits.iter().find(|permit| permit.bond == bond && !view.used.contains(&permit.index)) else {
                    if realtime {
                        probe(if view.permits.is_empty() && view.scheduled.as_ref().is_some_and(|plan|
                            matches(plan) && plan.hold.purpose == kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::schedule::ExecPurpose::Slice)
                        {
                            "slice-slot"
                        } else if view.permits.is_empty() {
                            "no-tx-permit"
                        } else if view.permits.iter().any(|p| p.bond == bond) {
                            "already-used"
                        } else {
                            "other-bond"
                        }, None, observation);
                        trace!("[{PALW_ROUND_PRODUCER}] round {round}: no unused permit for this bond");
                    }
                    continue;
                };
                if realtime && !view.scheduled.as_ref().is_some_and(matches) {
                    probe("plan-mismatch", None, observation);
                    trace!("[{PALW_ROUND_PRODUCER}] round {round}: selected plan mismatch");
                    continue;
                }
                let result = self.produce(&session, epoch, key, bond, network_domain, round, permit, view.scheduled.as_ref(),
                    unsigned.map(|(daa, end, publication)| (daa, end, publication, &mut recent)), legacy).await;
                if !realtime && !finish_legacy_scan(round, &result, &mut last_round) {
                    polled_tip = None;
                    polled_round = 0;
                    break;
                }
                if realtime {
                    let outcome = dispatch.finish(&result, arrivals, &mut recent, &mut last_round);
                    let empty_generation = unsigned.and_then(|(_, _, publication)| {
                        dispatch.remember_empty(session.weak_consensus_api_v1(), publication)
                    });
                    // A subsequent successful read cannot undo an observed
                    // change during the attempt, even at the original sink.
                    let confirmed = match &result {
                        Ok(Production::InterruptedUnsigned(Interrupted::Parent | Interrupted::Daa
                            | Interrupted::Publication | Interrupted::Unavailable)) => None,
                        _ => observation,
                    };
                    probe(outcome, empty_generation, confirmed);
                }
                match result {
                    Ok(Production::EmptyUnsigned | Production::DeferredUnsigned | Production::CandidateLostUnsigned
                        | Production::InterruptedUnsigned(_)) => continue,
                    Ok(Production::Submitted(hash)) => {
                        produced += 1;
                        trace!("[{PALW_ROUND_PRODUCER}] round {round} permit {} → {hash} (#{produced})", permit.index);
                        if produced.is_power_of_two() {
                            info!("[{PALW_ROUND_PRODUCER}] {produced} round blocks produced (latest round {round})");
                        }
                    }
                    Err(err) if err.starts_with(ROUND_PAST_THE_CLOCK_FLOOR) => {
                        trace!("[{PALW_ROUND_PRODUCER}] round {round} not signed: {err}")
                    }
                    Err(err) => warn!("[{PALW_ROUND_PRODUCER}] round {round}: {err}"),
                }
            }
        }
        info!("[{PALW_ROUND_PRODUCER}] stopping ({produced} round blocks this run)");
    }

    // A preflight hold already carries its stable sample. For later
    // outcomes, reject stale post-attempt diagnostics independently.
    fn record_poll(
        &self, session: &kaspa_consensusmanager::ConsensusProxy, epoch: ImportEpoch, tip: kaspa_consensus_core::BlockHash,
        daa: u64, round: u64, reads: u8, wake: &str, arrivals: realtime::Arrivals, outcome: &'static str,
        publication_change: Option<realtime::PublicationChange>, empty_generation: Option<u64>,
        observation: Option<(realtime::clock::Sample, realtime::Publication)>,
    ) {
        let Some(policy) = self.flow_context.config.params.palw_exec_schedule else { return };
        crate::palw_producer::generation::exec_poll(|| {
            let confirmed = realtime::clock::Sample::for_report(observation, || {
                session.with_consensus_api_v1(|api| self.selected_generation(api, epoch, tip, daa))
            });
            let stable = confirmed.is_some();
            let sample = confirmed.unwrap_or_else(|| realtime::clock::Sample::at(&policy, self.config.genesis_timestamp_ms, round, || None));
            let elapsed = sample.elapsed;
            let (slot, clock) = (sample.slot, sample.status.label());
            serde_json::json!({
                "parent": tip.to_string(), "daa": daa, "round": round, "read": reads, "slot": slot,
                "wake": wake, "arrivals": arrivals,
                "publicationChange": publication_change, "emptyGeneration": empty_generation,
                "genesisMs": self.config.genesis_timestamp_ms, "originMs": policy.rate_clock.origin_ms(),
                "execMask": format!("{:016x}", policy.exec_slot_mask), "lifetime": policy.permit_lifetime_slots,
                "stable": stable, "rateClockMs": elapsed, "clock": clock, "outcome": outcome
            })
        });
    }

    fn realtime_active(&self, daa: u64) -> bool {
        self.config.exec_v2_fence.is_some_and(|fence| fence.is_active(daa))
            && self.flow_context.config.params.realtime_exec_active_at(daa)
    }

    fn selected_generation(
        &self,
        api: &dyn kaspa_consensus_core::api::ConsensusApi,
        epoch: ImportEpoch,
        tip: kaspa_consensus_core::BlockHash,
        daa: u64,
    ) -> Result<u64, Interrupted> {
        let generation = api.palw_producer_read_generation_v1().ok_or(Interrupted::Unavailable)?;
        let current = || self.consensus_manager.is_current_consensus_v1(api) && !api.is_consensus_in_transitional_ibd_state();
        if !current() { return Err(Interrupted::Unavailable); }
        let parent = api.get_checked_sink_v1().map_err(|_| Interrupted::Unavailable)?;
        if parent != tip { return Err(Interrupted::Parent); }
        if api.get_virtual_daa_score() != daa { return Err(Interrupted::Daa); }
        // The native metadata observation also checks the stable and
        // anticone flags together. No stale epoch may authorize a permit.
        epoch.confirm(api)?;
        checked_publication(generation, api.palw_producer_read_generation_v1(), current())
    }

    fn check_current_round(&self, round: u64, deadline: std::time::Instant) -> Result<(), String> {
        if std::time::Instant::now() >= deadline {
            return Err(format!("{ROUND_PAST_THE_CLOCK_FLOOR}: realtime build deadline"));
        }
        let now = palw_execution_round_v1(kaspa_core::time::unix_now(), self.config.genesis_timestamp_ms);
        if now != round { return Err(format!("{ROUND_PAST_THE_CLOCK_FLOOR}: expected {round}, observed {now}")); }
        Ok(())
    }

    /// One round block: template, adapt, solve, sign, submit.
    async fn produce(
        &self,
        session: &kaspa_consensusmanager::ConsensusProxy,
        epoch: ImportEpoch,
        key: &kaspa_pq_validator_core::ValidatorKey,
        bond: PalwBondKeyV2,
        network_domain: kaspa_hashes::Hash64,
        round: u64,
        permit: &kaspa_consensus_core::palw_execution_lane_v1::PalwExecPermitV1,
        scheduled: Option<&kaspa_consensus_core::palw_state_v2::exec_carrier::PlannedPermit>,
        poll: Option<(u64, std::time::Instant, realtime::Publication, &mut realtime::Recent)>,
        legacy: Option<LegacyScan>,
    ) -> Result<Production, String> {
        // One monotonic budget covers the view lookup, every template
        // attempt, nonce search and publication queue. It can only stop work.
        let (unsigned, mut recent) = match poll {
            Some((daa, end, publication, cache)) => {
                let plan = scheduled.ok_or("realtime EXEC requires a selected permit")?;
                (Some((daa, end, publication, plan.selected_parent)), Some(cache))
            }
            None => (None, None),
        };
        let candidate_daa = unsigned.map(|(daa, ..)| daa);
        let deadline = unsigned.map(|(_, end, ..)| end);
        // A stale unsigned template can be discarded and looked up again
        // within this slot. Never translate an error from the journal,
        // signing or submission into an unsigned outcome.
        let interrupted = || {
            if let Some(scan) = legacy {
                return scan.check(session.with_consensus_api_v1(|api| self.selected_generation(api, epoch, scan.tip, scan.daa))).err();
            }
            let (daa, end, publication, tip) = unsigned?;
            publication.recheck(
                || self.check_current_round(round, end).is_ok(),
                || session.with_consensus_api_v1(|api| self.selected_generation(api, epoch, tip, daa)),
            ).err()
        };
        let journal = &self.config.last_signed_round_path;
        if recent.is_some() {
            let plan = scheduled.ok_or("realtime EXEC requires a selected permit")?;
            // An interrupted reservation may have advanced the shared
            // TX/SLICE journal without advancing the round journal.
            check_scheduled_round(journal, round, plan.slot)?;
        }
        let read = match unsigned.map(|(_, _, _, parent)| parent).or_else(|| legacy.map(|scan| scan.tip)) {
            Some(parent) => session.palw_checked_bond_payout_v2(parent, bond),
            None => Ok(session.palw_bond_payout_payload_v2(bond)),
        };
        let payload = match bond_payout(read, interrupted())? {
            BondPayout::Registered(payload) => payload,
            BondPayout::Interrupted(reason) => return Ok(Production::InterruptedUnsigned(reason)),
        };
        let payout = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&payload.as_bytes());
        let marker = scheduled.map(|plan| plan.tx_binding()
            .map(|binding| binding.marker()).ok_or("SCHEDULE permit has the wrong purpose")).transpose()?;
        let extra = marker.map(|id| id.to_vec()).unwrap_or_default();
        let data = MinerData::new(payout.clone(), extra);
        let carrier_status = |hash| session.with_consensus_api_v1(|api| realtime::candidate_status(api, hash));
        let built = if let (Some(cache), Some(end)) = (recent.as_deref_mut(), deadline) {
            self.check_current_round(round, end)?;
            let plan = scheduled.ok_or("realtime EXEC requires a selected permit")?;
            // Expired carriers must not hold up a fresh slot on a missing store read.
            cache.retain_live(plan.selected_parent, round);
            // An unreadable local carrier authorizes no exclusions. Preserve
            // the original evidence and try the unfiltered selector once.
            let mut unfiltered = realtime::Recent::default();
            let verified = match cache.revalidate_checked(carrier_status, interrupted) {
                Ok(_) => cache,
                Err(Interrupted::CandidateStatus) => &mut unfiltered,
                Err(reason) => return Ok(Production::InterruptedUnsigned(reason)),
            };
            let refill = verified.refill_while(plan.selected_parent, round, move || std::time::Instant::now() < end);
            self.mining_manager.clone().get_realtime_exec_template(session, data, refill, end).await
        } else if scheduled.is_some() {
            self.mining_manager.clone().get_scheduled_exec_template(session, data).await.map(|template| (template, false))
        } else {
            self.mining_manager.clone().get_block_template(session, data).await.map(|template| (template, false))
        };
        if let Some(reason) = interrupted() { return Ok(Production::InterruptedUnsigned(reason)); }
        // A temporarily busy cache or missing capacity snapshot does
        // not close an otherwise live unsigned slot. Share the original
        // single view retry, deadline and attempt cap with permit reads.
        if deadline.is_some() && built.as_ref().is_err_and(kaspa_mining::manager::exec_template_wait) {
            return Ok(Production::InterruptedUnsigned(Interrupted::Unavailable));
        }
        let (mut template, refill_deferred) = built.map_err(|e| {
            if deadline.is_some_and(|end| std::time::Instant::now() >= end) {
                format!("{ROUND_PAST_THE_CLOCK_FLOOR}: expired building template: {e}")
            } else {
                format!("no block template: {e}")
            }
        })?;
        if let (Some(cache), Some(end)) = (recent.as_deref_mut(), deadline) {
            self.check_current_round(round, end)?;
            let plan = scheduled.ok_or("realtime EXEC requires a selected permit")?;
            if template.selected_parent_hash != plan.selected_parent {
                return Ok(Production::InterruptedUnsigned(Interrupted::Parent));
            }
            let (lost, mut partial) = match cache.revalidate_for_body(
                carrier_status, interrupted, &template.block.transactions, refill_deferred, || std::time::Instant::now() < end,
            ) {
                Ok(result) => result,
                Err(reason) => return Ok(Production::InterruptedUnsigned(reason)),
            };
            let Some(dropped) = partial.as_mut().unwrap_or(cache).filter_while(
                plan.selected_parent, round, &mut template.block.transactions, &mut template.calculated_fees,
                || std::time::Instant::now() < end,
            )? else {
                return Ok(Production::InterruptedUnsigned(Interrupted::Expired));
            };
            // A long dependency scan can outlive either clock or the pinned
            // publication, even when only the coinbase remains.
            if let Some(reason) = interrupted() { return Ok(Production::InterruptedUnsigned(reason)); }
            if dropped != 0 {
                trace!("[{PALW_ROUND_PRODUCER}] round {round}: deferred {dropped} repeated market transactions");
            }
            if template.block.transactions.len() == 1 {
                trace!("[{PALW_ROUND_PRODUCER}] round {round}: no new transactions");
                return Ok(if refill_deferred && lost {
                    Production::CandidateLostUnsigned
                } else if refill_deferred || dropped != 0 {
                    Production::DeferredUnsigned
                } else {
                    Production::EmptyUnsigned
                });
            }
        }
        let adapted = session.round_adapt_block_template(template, round, payout);
        if let Some(reason) = interrupted() { return Ok(Production::InterruptedUnsigned(reason)); }
        let mut adapted = adapted.map_err(|e| match e {
            // A round whose start the clock floor (H5) has passed: nothing is solved or signed for it (the 986 refused
            // back-signed rounds of 2026-10-01). Said once as a short line by the caller, not as a warning per ticket.
            kaspa_consensus_core::errors::block::RuleError::ClockStepBeforeItsSlot(..) => {
                format!("{ROUND_PAST_THE_CLOCK_FLOOR}: {e}")
            }
            e => format!("the lane refused the template: {e}"),
        })?;
        if recent.is_none() && self.flow_context.config.params.palw_public_gc2.as_ref()
            .is_some_and(|profile| profile.exec_annex_at(adapted.block.header.daa_score))
        {
            return Err("Mainnet market EXEC requires a current-round permit and realtime producer".into());
        }
        if self.realtime && self.realtime_active(adapted.block.header.daa_score) != recent.is_some() {
            return Err("realtime EXEC crossed its activation boundary".into());
        }
        if let Some(expected) = marker {
            let carried = adapted.block.transactions.first()
                .and_then(|tx| kaspa_consensus_core::coinbase::coinbase_payload_extra_data(&tx.payload))
                .and_then(kaspa_consensus_core::coinbase::palw_coinbase_marker);
            if carried != Some(expected) {
                return Err("adapted template lost its SCHEDULE permit commitment".into());
            }
        }
        // Already signed submissions run to completion even if late.
        if let Some(end) = deadline { self.check_current_round(round, end)?; }
        let header0 = adapted.block.header.clone();
        let network_id = self.config.network_id;
        let nonce = tokio::task::spawn_blocking(move || {
            let expired = || deadline.is_some_and(|end| std::time::Instant::now() >= end);
            if expired() { return None; }
            let state = kaspa_pow::StateLayer0::new(&header0, network_id.to_string().as_bytes());
            for nonce in 0..NONCES_PER_ROUND_BLOCK {
                if nonce % 64 == 0 && expired() { break; }
                if state.check_pow_layer0(nonce).is_ok_and(|(ok, _)| ok) { return Some(nonce); }
            }
            None
        })
        .await
        .map_err(|e| format!("the nonce search task did not finish: {e}"))?;
        // Never wait behind another publisher with a stale unsigned
        // template. The gate and the reservation still recheck independently.
        if let Some(reason) = interrupted() { return Ok(Production::InterruptedUnsigned(reason)); }
        let nonce = nonce.ok_or_else(|| format!("no nonce in {NONCES_PER_ROUND_BLOCK} tries"))?;
        // ADR-0125 §7.3: the round is recorded BEFORE it is signed. A crash between the two costs this
        // round's permit; the other order could sign one permit twice across a restart.
        // Serialize only the final publication window. The round template's
        // physical anchor can differ from the sink named by its signed plan.
        let _turn = if let (Some(gate), Some(plan)) = (&self.local_publish, scheduled)
            && (recent.is_some() || self.flow_context.config.params.palw_tx_profile_at(adapted.block.header.daa_score).is_some())
        {
            let turn = async {
                if let Some(end) = deadline {
                    // No blocking-pool sink task while holding the turn. The
                    // pinned check below reads the authoritative sink, DAA,
                    // generation and both clocks immediately after acquisition.
                    gate.exec_before(end).await
                } else {
                    gate.enter(async { session.async_get_sink().await == plan.selected_parent }).await
                }
            };
            let guard = crate::palw_producer::palw_until_exit_v1(&self.shutdown.listener, turn).await
                .ok_or_else(|| format!("{}: waiting for EXEC publication", crate::palw_producer::PALW_PRODUCER_EXITING))?;
            if guard.is_none() && deadline.is_some() {
                return Ok(Production::InterruptedUnsigned(Interrupted::Expired));
            }
            Some(guard.ok_or("SCHEDULE parent changed before acquiring publication turn")?)
        } else { None };
        if let Some(reason) = interrupted() { return Ok(Production::InterruptedUnsigned(reason)); }
        if scheduled.is_none() {
            let view = session.palw_round_view_v1(round);
            if let Some(reason) = interrupted() { return Ok(Production::InterruptedUnsigned(reason)); }
            let view = view.ok_or("permit view unavailable before signing")?;
            if view.scheduled.is_some() || !view.permits.contains(permit) || view.used.contains(&permit.index) {
                return Err("permit or schedule changed before signing".into());
            }
        }
        let permit_index = permit.index;
        let exec_v2 = self.config.exec_v2_fence.is_some_and(|fence| fence.is_active(adapted.block.header.daa_score));
        if let Some(plan) = scheduled {
            // In the ordinary lane the signed anchor is one block below
            // the selected parent. In the annex they coincide.
            // The signed preflight selects its anchor rules at the adapted
            // header DAA, which can straddle an activation boundary.
            let header = &adapted.block.header;
            let annex = self.flow_context.config.params.isolated_gc2_profile_at(header.daa_score)
                .is_some_and(|profile| profile.exec_annex_at(header.daa_score));
            if !exec_v2 || adapted.selected_parent_hash != plan.template_anchor
                || annex != (plan.template_anchor == plan.selected_parent)
                || (annex && header.direct_parents() != [plan.selected_parent])
                || plan.producer != bond || plan.index != permit_index || plan.signed_round != round {
                return Err("scheduled permit differs from the template signing context".into());
            }
        }
        // The virtual candidate DAA is the one sampled by dispatch. The
        // adapted round header can have a different DAA at its anchor.
        let original = unsigned.map(|(_, _, publication, _)| publication);
        let current_schedule = |pending: Option<realtime::Publication>| scheduled.map_or(ScheduleCheck::Allowed, |plan| session.with_consensus_api_v1(|api| {
            let allowed = || {
                let grant = match candidate_daa.or_else(|| legacy.map(|scan| scan.daa)) {
                    Some(daa) => api.palw_round_view_for_candidate_v1(plan.selected_parent, daa, round),
                    None => api.palw_round_view_v1(round),
                };
                grant.map(|view|
                    view.scheduled.as_ref() == Some(plan) && view.permits.contains(permit) && !view.used.contains(&permit.index)
                )
            };
            if let Some(scan) = legacy {
                return scan.grant(plan.selected_parent, || self.selected_generation(api, epoch, scan.tip, scan.daa), allowed);
            }
            if let Some((daa, end, ..)) = unsigned {
                return ScheduleCheck::realtime(
                    pending,
                    || self.check_current_round(round, end).is_ok(),
                    || self.selected_generation(api, epoch, plan.selected_parent, daa),
                    || self.flow_context.hub().has_peers() && self.flow_context.chain_participation().allows_participation(),
                    allowed,
                );
            }
            let current = || self.consensus_manager.is_current_consensus_v1(api)
                && !api.is_consensus_in_transitional_ibd_state()
                && api.get_checked_sink_v1().ok() == Some(plan.selected_parent);
            if !current() { return ScheduleCheck::Denied; }
            ScheduleCheck::classify(allowed(), current())
        }));
        if let Some(plan) = scheduled {
            let recheck = || {
                // Counter reads may themselves outlast the original view or slot.
                // Avoid a fresh history lookup if the unsigned work is stale.
                if let Some(reason) = interrupted() { return Err(ReservationError::BeforeWrite(reason)); }
                let check = current_schedule(original);
                // This live schedule read can itself span a publication.
                let retry = unsigned.is_some() || (legacy.is_some() && matches!(check, ScheduleCheck::Interrupted(_)));
                check.before_write(retry, interrupted())?;
                if let Some(end) = deadline { self.check_current_round(round, end)?; }
                Ok(())
            };
            let reservation = if unsigned.is_some() {
                counters::reserve_live(journal, round, plan.slot, recheck, interrupted)
            } else {
                reserve_scheduled_round(journal, round, plan.slot, recheck)
            };
            match reservation {
                Err(ReservationError::BeforeWrite(reason)) => return Ok(Production::InterruptedUnsigned(reason)),
                Err(ReservationError::Closed(err)) => return Err(err),
                Ok(()) => {}
            }
        } else {
            if let Some(reason) = interrupted() { return Ok(Production::InterruptedUnsigned(reason)); }
            record_signed_round(journal, round)?;
        }
        // The anchor a v2 envelope signs is the chain block the round block hangs from: the template's own selected parent.
        let anchor = adapted.selected_parent_hash;
        let header = &mut adapted.block.header;
        header.nonce = nonce;
        let pre_pow = kaspa_consensus_core::hashing::header::pre_pow_hash_64(header);
        // A stable new schedule with the same parent, DAA and permit
        // cannot authorize an older transaction view after journal I/O.
        current_schedule(original).after_write(interrupted())?;
        {
            let _permit = kaspa_consensus_core::pq_accounts::trust_anchor::signing_permit().map_err(|e| e.to_string())?;
            header.palw_commitment = signed_round_commitment(
                key,
                network_domain,
                bond,
                RoundHeaderFacts {
                    round,
                    permit_index,
                    pre_pow,
                    timestamp: header.timestamp,
                    nonce,
                    hash_merkle_root: header.hash_merkle_root,
                    anchor,
                },
                exec_v2,
            );
        }
        header.finalize();
        crate::palw_producer::generation::record(header, if exec_v2 { "execTx" } else { "round" }, scheduled);
        let block: kaspa_consensus_core::block::Block =
            adapted.into_immutable_v3().map_err(|e| format!("local coinbase export capacity unavailable: {e:?}"))?;
        if let Some(plan) = scheduled {
            session.async_palw_preflight_common_carrier(plan.selected_parent,&block).await.map_err(|e| format!("signed SCHEDULE carrier: {e}"))?;
        }
        let hash = block.hash();
        // Only the signed block may finish late under its live grant.
        // Observe the actual hand-off after preflight and ID normalization.
        // An adapted timestamp can be later than the start of its round.
        let mut submitted = None;
        let mut late = false;
        // T12-049: a submit past the exit signal waits on a stopped pipeline forever.
        let accepted = crate::palw_producer::palw_until_exit_v1(
            &self.shutdown.listener,
            self.flow_context.submit_rpc_block_if_current(session, block, |normalized| {
                if crate::gc2_bootstrap::require_local_issuer().is_err() { return false; }
                // Scope to the selected parent, not the ordinary signed anchor.
                // No entry reaches Recent until submission actually succeeds.
                if let Some((_, _, _, parent)) = unsigned {
                    submitted = Some(realtime::Submitted::capture(hash, parent, round, &normalized.transactions));
                    if current_schedule(None) != ScheduleCheck::Allowed { return false; }
                } else if legacy.is_some() && (current_schedule(None) != ScheduleCheck::Allowed || interrupted().is_some()) {
                    return false;
                }
                late = palw_execution_round_v1(kaspa_core::time::unix_now(), self.config.genesis_timestamp_ms) > round;
                true
            }),
        ).await
            .ok_or_else(|| format!("{}: round block {hash} was not submitted", crate::palw_producer::PALW_PRODUCER_EXITING))?
            .map_err(|e| format!("the chain refused a round block: {e}"))?;
        if !accepted {
            let lane = if legacy.is_some() { "pre-cut" } else { "realtime" };
            return Err(format!("{lane} EXEC selected view changed before submission"));
        }
        if let (Some(cache), Some(entry)) = (recent, submitted) {
            cache.submitted(entry);
        }
        if late {
            trace!("[{PALW_ROUND_PRODUCER}] round {round} submitted after its second");
        }
        Ok(Production::Submitted(hash))
    }
}

/// What a round block's envelope signs over besides the producer's own key and bond.
struct RoundHeaderFacts {
    round: u64,
    permit_index: u16,
    pre_pow: kaspa_hashes::Hash64,
    timestamp: u64,
    nonce: u64,
    hash_merkle_root: kaspa_hashes::Hash64,
    anchor: kaspa_consensus_core::BlockHash,
}

/// **The signed `palw_commitment` of a round block**: a `PXR1` envelope below `palw_exec_payload_v2` (byte for byte what this producer
/// has always signed), and from it a `PXE2` `EXEC_TX` envelope — the permit, the anchor the block hangs from, the header's own
/// transaction merkle root as the payload commitment, signed in the TX domain and ML-DSA context. Pure, so both are testable.
fn signed_round_commitment(
    key: &kaspa_pq_validator_core::ValidatorKey,
    network_domain: kaspa_hashes::Hash64,
    bond: PalwBondKeyV2,
    facts: RoundHeaderFacts,
    exec_v2: bool,
) -> Vec<u8> {
    let RoundHeaderFacts { round, permit_index, pre_pow, timestamp, nonce, hash_merkle_root, anchor } = facts;
    if exec_v2 {
        use kaspa_consensus_core::palw_exec_v2::{
            PALW_EXEC_V2_WIRE_VERSION, PalwExecSubtypeV2, PalwExecTxPermitV2, PalwExecV2Envelope,
        };
        let mut envelope = PalwExecV2Envelope {
            version: PALW_EXEC_V2_WIRE_VERSION,
            network_domain,
            anchor,
            subtype: PalwExecSubtypeV2::Tx,
            tx_permit: Some(PalwExecTxPermitV2 { round, permit_index }),
            work_slice: None,
            payload_root: hash_merkle_root,
            executor_bond: bond,
            pubkey: key.public_key().to_vec(),
            signature: vec![0; kaspa_consensus_core::palw_execution_lane_v1::PALW_EXEC_MLDSA87_SIGNATURE_LEN],
        };
        let message = envelope.signing_message(pre_pow, timestamp, nonce).expect("a permit envelope has a message to sign");
        envelope.signature = key.sign_with_context(message.as_byte_slice(), envelope.mldsa87_context()).to_vec();
        return envelope.encode();
    }
    let message = palw_exec_signing_message_v1(network_domain, pre_pow, timestamp, nonce, round, permit_index, &bond);
    PalwExecEnvelopeV1 {
        version: PALW_EXEC_ENVELOPE_VERSION_V1,
        network_domain,
        round,
        permit_index,
        bond,
        pubkey: key.public_key().to_vec(),
        signature: key.sign_with_context(message.as_byte_slice(), PALW_EXEC_MLDSA87_CONTEXT).to_vec(),
    }
    .encode()
}

/// **The rounds to try now, oldest first**: this bond's tickets in `schedule` on rounds after
/// `last_round` and before `now_round` (the ones the view could not show while they were current —
/// see the module doc), then `now_round` itself. `schedule` is `None` where permits are not tickets
/// (the ADR-0125 lottery): there only the current round is tried, as before.
fn rounds_to_sign_v1(schedule: Option<&PalwExecScheduleV1>, bond: &PalwBondKeyV2, last_round: u64, now_round: u64) -> Vec<u64> {
    let mut rounds: Vec<u64> = schedule
        .map(|schedule| {
            schedule
                .quanta
                .iter()
                .filter(|ticket| ticket.bond == *bond && ticket.scheduled_round > last_round && ticket.scheduled_round < now_round)
                .map(|ticket| ticket.scheduled_round)
                .collect()
        })
        .unwrap_or_default();
    rounds.sort_unstable();
    rounds.dedup();
    if now_round > last_round {
        rounds.push(now_round);
    }
    rounds
}

fn counter_lock_path(path: &std::path::Path) -> std::path::PathBuf {
    let mut lock = path.as_os_str().to_owned();
    lock.push(".lock");
    lock.into()
}

/// A missing counter beside an existing lock is not a virgin journal.
/// Mirror the locked writer's refusal before consuming the other counter.
fn read_counter(path: &std::path::Path) -> std::io::Result<Option<u64>> {
    use std::io::{Error, ErrorKind};
    match std::fs::read_to_string(path) {
        Ok(text) => text.trim().parse().map(Some).map_err(|e| Error::new(ErrorKind::InvalidData, e)),
        Err(e) if e.kind() == ErrorKind::NotFound => match std::fs::symlink_metadata(counter_lock_path(path)) {
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err),
            Ok(_) => Err(Error::new(ErrorKind::InvalidData, "missing signing counter for existing lock")),
        },
        Err(e) => Err(e),
    }
}

/// The last round this producer recorded before signing, or 0 when nothing was.
fn last_signed_round(path: &std::path::Path) -> std::io::Result<u64> {
    Ok(read_counter(path)?.unwrap_or(0))
}

fn global_slot_path(path: &std::path::Path) -> std::path::PathBuf {
    let mut slot_path = path.as_os_str().to_owned();
    slot_path.push(".global-slot");
    slot_path.into()
}

pub(super) fn last_global_slot(path: &std::path::Path) -> Result<Option<u64>, String> {
    read_counter(&global_slot_path(path)).map_err(|err| format!("cannot read signed global slot: {err}"))
}

pub(super) fn reserve_global_slot(path: &std::path::Path, slot: u64) -> Result<(), String> {
    reserve_counter(&global_slot_path(path), slot)
}

fn check_scheduled_round(path: &std::path::Path, round: u64, slot: u64) -> Result<(), String> {
    if round <= last_signed_round(path).map_err(|err| format!("cannot read permit signing journal: {err}"))? {
        return Err("permit round already reserved".into());
    }
    if last_global_slot(path)?.is_some_and(|last| slot <= last) {
        return Err("global permit slot already reserved".into());
    }
    Ok(())
}

// An inactive or unavailable realtime lane never grants historical slots on
// a direct Genesis. Other contracts retain their original pre-cut scan.
fn legacy_rounds_allowed(direct: bool, public_cut: Option<u64>, observed: Option<u64>) -> bool {
    !direct && !public_cut.zip(observed).is_some_and(|(cut, daa)| daa >= cut)
}

// Only for the pre-cut scan on a node configured for realtime EXEC or
// a public annex. The original grant and both journals remain mandatory.
#[derive(Clone, Copy)]
struct LegacyScan {
    tip: kaspa_consensus_core::BlockHash,
    daa: u64,
    generation: u64,
}

impl LegacyScan {
    fn check(self, current: Result<u64, Interrupted>) -> Result<(), Interrupted> {
        if current? == self.generation { Ok(()) } else { Err(Interrupted::Publication) }
    }

    fn read<T>(
        self, mut generation: impl FnMut() -> Result<u64, Interrupted>, read: impl FnOnce() -> T,
    ) -> Result<T, Interrupted> {
        self.check(generation())?;
        let result = read();
        self.check(generation())?;
        Ok(result)
    }

    fn grant(
        self, parent: kaspa_consensus_core::BlockHash, generation: impl FnMut() -> Result<u64, Interrupted>,
        read: impl FnOnce() -> Option<bool>,
    ) -> ScheduleCheck {
        if self.tip != parent { return ScheduleCheck::Denied; }
        match self.read(generation, read) {
            Ok(grant) => ScheduleCheck::classify(grant, true),
            Err(reason) => ScheduleCheck::Interrupted(reason),
        }
    }
}

// A change before any write must not suppress the first current-round
// lookup after activation. Never reopen an attempted or uncertain write.
fn finish_legacy_scan(round: u64, result: &Result<Production, String>, last: &mut u64) -> bool {
    if matches!(result, Ok(Production::InterruptedUnsigned(_))) {
        return false;
    }
    *last = (*last).max(round);
    true
}

// A missing generation or a non-current manager read can also be a
// transient lock or shutdown. It cannot prove a publication change.
fn checked_publication(before: u64, after: Option<u64>, current: bool) -> Result<u64, Interrupted> {
    match after {
        Some(now) if current && now == before => Ok(now),
        Some(_) if current => Err(Interrupted::Publication),
        _ => Err(Interrupted::Unavailable),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum BondPayout {
    Registered(kaspa_consensus_core::Hash64),
    Interrupted(Interrupted),
}

// Only before reservation. A temporary reader failure shares the permit
// view's single retry. A missing bond in a complete view closes the round.
fn bond_payout(
    read: kaspa_consensus_core::errors::consensus::ConsensusResult<Option<kaspa_consensus_core::Hash64>>,
    interrupted: Option<Interrupted>,
) -> Result<BondPayout, String> {
    use kaspa_consensus_core::errors::consensus::{ConsensusError, HistoryReadV1 as H};
    if let Some(reason) = interrupted {
        return Ok(BondPayout::Interrupted(reason));
    }
    match read {
        Ok(Some(payload)) => Ok(BondPayout::Registered(payload)),
        Ok(None) => Err("the bond is not registered on this node's chain".into()),
        Err(ConsensusError::History(H::GenerationChanged, _)) => Ok(BondPayout::Interrupted(Interrupted::Parent)),
        Err(ConsensusError::History(H::Memory | H::Storage | H::Source | H::Unavailable, _)) => {
            Ok(BondPayout::Interrupted(Interrupted::Unavailable))
        }
        Err(error) => Err(format!("cannot read registered bond payout: {error}")),
    }
}

// A missing native reader can cost the final unsigned probe even when
// the selected parent is unchanged. Only a positive result authorizes work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScheduleCheck {
    Allowed,
    Denied,
    MissingView,
    Interrupted(Interrupted),
}

impl ScheduleCheck {
    // Keep the observed reason even when the parent or score returns to its
    // earlier value by the caller's next check. No permit or publication is
    // cached here. Signed submission also checks the live grant, even if late.
    fn realtime(
        pending: Option<realtime::Publication>,
        mut within_round: impl FnMut() -> bool,
        generation: impl FnMut() -> Result<u64, Interrupted>,
        mut participating: impl FnMut() -> bool,
        read: impl FnOnce() -> Option<bool>,
    ) -> Self {
        if !participating() { return Self::Denied; }
        // A journal write can consume the remaining slot. Do not start
        // another history scan on an expired or replaced unsigned view.
        // A signed hand-off still needs a stable current view and grant.
        let grant = realtime::read_current(|| pending.is_none() || within_round(), generation, |published| {
            if pending.is_some_and(|original| original != published) {
                return Err(Interrupted::Publication);
            }
            Ok(read())
        });
        if !participating() { return Self::Denied; }
        match grant {
            Ok((Ok(allowed), _)) => Self::classify(allowed, true),
            Ok((Err(reason), _)) | Err(reason) => Self::Interrupted(reason),
        }
    }

    fn classify(allowed: Option<bool>, stable: bool) -> Self {
        match (stable, allowed) {
            (true, Some(true)) => Self::Allowed,
            (true, None) => Self::MissingView,
            _ => Self::Denied,
        }
    }

    // Both counters have already advanced. No outcome here can re-enter
    // the unsigned retry path, even if the original view becomes available.
    fn after_write(self, interrupted: Option<Interrupted>) -> Result<(), String> {
        match (self, interrupted) {
            (Self::Interrupted(Interrupted::Expired), _) | (_, Some(Interrupted::Expired)) => {
                Err(format!("{ROUND_PAST_THE_CLOCK_FLOOR}: expired after slot reservation"))
            }
            (_, Some(reason)) => Err(format!("EXEC view changed after slot reservation: {reason:?}")),
            (Self::Allowed, None) => Ok(()),
            _ => Err("SCHEDULE changed while reserving the transaction slot".into()),
        }
    }

    fn before_write(self, retry: bool, interrupted: Option<Interrupted>) -> Result<(), ReservationError> {
        // Expiry and changes detected across this read take precedence.
        if let Some(reason) = interrupted { return Err(ReservationError::BeforeWrite(reason)); }
        match self {
            Self::Allowed => Ok(()),
            Self::MissingView if retry => Err(ReservationError::BeforeWrite(Interrupted::MissingPermitView)),
            Self::Interrupted(reason) if retry => Err(ReservationError::BeforeWrite(reason)),
            _ => Err(ReservationError::Closed("SCHEDULE unavailable before reserving the transaction slot".into())),
        }
    }
}

#[derive(Debug)]
enum ReservationError {
    BeforeWrite(Interrupted),
    Closed(String),
}

// Never infer retryability from an I/O error or its text. Even the first
// write can report an error after advancing the shared slot counter.
impl From<String> for ReservationError {
    fn from(error: String) -> Self {
        Self::Closed(error)
    }
}

/// Do not burn the shared TX/SLICE slot for a stale view or a known old
/// round. The locked counters below remain authoritative and irreversible.
fn reserve_scheduled_round(
    path: &std::path::Path,
    round: u64,
    slot: u64,
    recheck: impl FnOnce() -> Result<(), ReservationError>,
) -> Result<(), ReservationError> {
    check_scheduled_round(path, round, slot)?;
    recheck()?;
    reserve_global_slot(path, slot)?;
    record_signed_round(path, round)?;
    Ok(())
}

fn record_signed_round(path: &std::path::Path, round: u64) -> Result<(), String> {
    if round == 0 {
        return Err("permit round zero cannot be signed".into());
    }
    reserve_counter(path, round)
}

use counters::reserve_counter;

impl AsyncService for PalwRoundProducerService {
    fn ident(self: Arc<Self>) -> &'static str {
        PALW_ROUND_PRODUCER
    }

    fn start(self: Arc<Self>) -> AsyncServiceFuture {
        Box::pin(async move {
            self.worker().await;
            Ok(())
        })
    }

    fn signal_exit(self: Arc<Self>) {
        trace!("sending an exit signal to {}", PALW_ROUND_PRODUCER);
        self.shutdown.trigger.trigger();
    }

    fn stop(self: Arc<Self>) -> AsyncServiceFuture {
        Box::pin(async move {
            trace!("{} stopped", PALW_ROUND_PRODUCER);
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_realtime_hold_never_opens_a_legacy_round_even_after_reorg() {
        for daa in [None, Some(7), Some(8), Some(9), Some(7)] {
            assert!(!legacy_rounds_allowed(true, None, daa));
            assert!(!legacy_rounds_allowed(true, Some(8), daa));
            assert!(legacy_rounds_allowed(false, None, daa));
            assert_eq!(legacy_rounds_allowed(false, Some(8), daa), daa.is_none_or(|score| score < 8));
        }
    }

    #[test]
    fn direct_market_calendar_is_not_tb1_selected_edge_supply() {
        use kaspa_consensus_core::{palw_tx_profile::TxProfile, pow_layer0::*};
        // Even a completely assigned calendar cannot create an EXEC or
        // PANEL freeze-to-certificate path in the selected parent chain.
        assert_eq!(realtime::calendar(TxProfile::MARKET_1_EXEC_MASK), Some((56, 7)));
        assert!(algo_id_carries_no_chain_position(POW_ALGO_ID_PALW_ROUND_V1));
        assert!(!algo_id_carries_no_chain_position(POW_ALGO_ID_HEARTBEAT_V1));
    }

    #[test]
    fn pre_cut_ticket_lookup_discards_a_changed_candidate_even_under_the_same_tip() {
        let tip = kaspa_consensus_core::Hash64::from_u64_word(5);
        let scan = LegacyScan { tip, daa: 19, generation: 2 };
        assert_eq!(scan.grant(tip, || Ok(2), || Some(true)), ScheduleCheck::Allowed);
        assert_eq!(scan.grant(tip, || Ok(2), || Some(false)), ScheduleCheck::Denied);
        assert_eq!(scan.grant(tip, || Ok(2), || None), ScheduleCheck::MissingView);
        assert_eq!(scan.grant(Default::default(), || Ok(2), || panic!("foreign plan")), ScheduleCheck::Denied);
        for (changed, reason) in [
            (Err(Interrupted::Daa), Interrupted::Daa),
            (Err(Interrupted::Parent), Interrupted::Parent),
            (Err(Interrupted::Unavailable), Interrupted::Unavailable),
            (Ok(3), Interrupted::Publication),
        ] {
            assert_eq!(scan.grant(tip, || changed, || panic!("stale scan")), ScheduleCheck::Interrupted(reason));
            let mut generation = [Ok(2), changed].into_iter();
            assert_eq!(scan.grant(tip, || generation.next().unwrap(), || Some(true)), ScheduleCheck::Interrupted(reason));
        }
    }

    #[test]
    fn crossing_the_cut_before_reservation_leaves_the_live_round_available() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("round");
        let tip = kaspa_consensus_core::Hash64::from_u64_word(5);
        let scan = LegacyScan { tip, daa: 19, generation: 2 };
        let mut last = 9;
        let mut daa = [19, 20].into_iter();
        let check = scan.grant(tip, || {
            if daa.next() == Some(scan.daa) { Ok(2) } else { Err(Interrupted::Daa) }
        }, || Some(true));
        let result = reserve_scheduled_round(&path, 10, 20, || check.before_write(true, None));
        let Err(ReservationError::BeforeWrite(reason)) = result else { panic!("unexpected reservation") };
        assert_eq!(reason, Interrupted::Daa);
        assert!(!finish_legacy_scan(10, &Ok(Production::InterruptedUnsigned(reason)), &mut last));
        assert_eq!(last, 9);
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
        assert!(realtime::Dispatch::default().poll(tip, 20, 10, last, (1, 0, 0)));
    }

    #[test]
    fn crossing_the_cut_after_reservation_cannot_reopen_the_round_or_sign_again() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("round");
        let tip = kaspa_consensus_core::Hash64::from_u64_word(5);
        let scan = LegacyScan { tip, daa: 19, generation: 2 };
        let mut last = 9;
        reserve_scheduled_round(&path, 10, 20, || scan.grant(tip, || Ok(2), || Some(true)).before_write(false, None)).unwrap();
        let stale = scan.grant(tip, || Err(Interrupted::Daa), || panic!("cut already crossed"));
        let error = stale.after_write(None).unwrap_err();
        assert!(finish_legacy_scan(10, &Err(error), &mut last));
        assert_eq!(last, 10);
        assert!(!realtime::Dispatch::default().poll(tip, 20, 10, last, (1, 0, 0)));
        assert_eq!(last_signed_round(&path).unwrap(), 10);
        assert_eq!(last_global_slot(&path).unwrap(), Some(20));
        assert!(check_scheduled_round(&path, 10, 21).is_err());
        assert!(check_scheduled_round(&path, 11, 20).is_err());
    }

    #[test]
    fn payout_read_distinguishes_absence_corruption_and_stale_parent() {
        use kaspa_consensus_core::errors::consensus::{ConsensusError, HistoryReadV1 as H};
        let payload = kaspa_consensus_core::Hash64::from_u64_word(9);
        assert_eq!(bond_payout(Ok(Some(payload)), None), Ok(BondPayout::Registered(payload)));
        assert!(bond_payout(Ok(None), None).unwrap_err().contains("not registered"));
        let error = |kind| Err(ConsensusError::History(kind, "payout".into()));
        assert!(bond_payout(error(H::InvalidData), None).unwrap_err().contains("InvalidData"));
        assert_eq!(bond_payout(error(H::GenerationChanged), None), Ok(BondPayout::Interrupted(Interrupted::Parent)));
        // The closing check applies to positive and negative reads alike.
        for read in [Ok(Some(payload)), Ok(None), error(H::Storage)] {
            for reason in [Interrupted::Expired, Interrupted::Daa, Interrupted::Publication] {
                assert_eq!(bond_payout(read.clone(), Some(reason)), Ok(BondPayout::Interrupted(reason)));
            }
        }
    }

    #[test]
    fn unavailable_payout_shares_the_single_unsigned_permit_retry() {
        use kaspa_consensus_core::errors::consensus::{ConsensusError, HistoryReadV1 as H};
        let parent = kaspa_consensus_core::Hash64::from_u64_word(1);
        let arrivals = (1, 2, 3);
        for kind in [H::Memory, H::Storage, H::Source, H::Unavailable] {
            let read = Err(ConsensusError::History(kind, "pending".into()));
            let BondPayout::Interrupted(reason) = bond_payout(read, None).unwrap() else { panic!("unexpected payout") };
            assert_eq!(reason, Interrupted::Unavailable);
            for first in [Interrupted::MissingPermitView, reason] {
                let mut dispatch = realtime::Dispatch::default();
                let mut recent = realtime::Recent::default();
                let mut last = 7;
                for (attempt, failure) in [first, reason].into_iter().enumerate() {
                    assert!(dispatch.poll(parent, 90, 8, last, arrivals));
                    if attempt == 1 { assert_eq!(dispatch.wake(), "retry-view"); }
                    let outcome = Ok(Production::InterruptedUnsigned(failure));
                    assert_eq!(dispatch.finish(&outcome, arrivals, &mut recent, &mut last), "view-unavailable");
                    assert_eq!(last, 7);
                }
                assert!(!dispatch.poll(parent, 90, 8, last, (2, 3, 4)));
                assert_eq!(dispatch.reads(), 2);
                assert!(dispatch.poll(parent, 90, 9, last, arrivals));
            }
        }
    }

    fn facts_at(genesis_ms: u64, round: u64) -> RoundHeaderFacts {
        RoundHeaderFacts {
            round,
            permit_index: 2,
            pre_pow: kaspa_hashes::Hash64::from_u64_word(11),
            timestamp: genesis_ms + round * PALW_EXEC_ROUND_MS,
            nonce: 99,
            hash_merkle_root: kaspa_hashes::Hash64::from_u64_word(12),
            anchor: kaspa_hashes::Hash64::from_u64_word(13),
        }
    }

    /// **The producer's envelope follows the fence** (RFC-0008 v2). Below `palw_exec_payload_v2` it signs the `PXR1` envelope it
    /// always did; from it, a `PXE2` `EXEC_TX` envelope — the permit, the anchor, the header's own transaction root as the payload,
    /// the bond — that the header stage's stateless check accepts, and the `PXR1` decoder does not. A producer that kept signing
    /// `PXR1` past the fence would stop the permit lane.
    #[test]
    fn transaction_and_slice_share_the_persistent_global_slot_lock() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("palw-round-last-signed");
        assert_eq!(last_global_slot(&path).unwrap(), None);
        reserve_global_slot(&path, 0).unwrap();
        assert!(reserve_global_slot(&path, 0).is_err());
        reserve_global_slot(&path, 11).unwrap();
        assert_eq!(last_global_slot(&path).unwrap(), Some(11));
        assert!(reserve_global_slot(&path, 10).is_err());
        std::fs::remove_file(global_slot_path(&path)).unwrap();
        assert!(reserve_global_slot(&path, 12).is_err());
    }

    #[test]
    fn missing_round_counter_does_not_advance_the_shared_slot_after_restart() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("palw-round-last-signed");
        reserve_scheduled_round(&path, 10, 20, || Ok(())).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(last_signed_round(&path).is_err());
        assert!(reserve_scheduled_round(&path, 11, 21, || panic!("missing journal")).is_err());
        assert_eq!(last_global_slot(&path).unwrap(), Some(20));
        assert!(!path.exists());
    }

    #[test]
    fn restart_checks_the_shared_slot_even_when_round_write_was_interrupted() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("palw-round-last-signed");
        reserve_scheduled_round(&path, 10, 20, || Ok(())).unwrap();
        reserve_global_slot(&path, 21).unwrap();
        assert_eq!(last_signed_round(&path).unwrap(), 10);
        assert!(check_scheduled_round(&path, 11, 21).is_err());
        assert!(reserve_scheduled_round(&path, 11, 21, || panic!("reserved slot")).is_err());
        reserve_scheduled_round(&path, 12, 22, || Ok(())).unwrap();
        std::fs::remove_file(global_slot_path(&path)).unwrap();
        assert!(last_global_slot(&path).is_err());
        assert!(reserve_scheduled_round(&path, 13, 23, || panic!("missing slot")).is_err());
        assert_eq!(last_signed_round(&path).unwrap(), 12);
    }

    #[test]
    fn interrupted_final_view_read_preserves_both_counters_for_a_fresh_probe() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("palw-round-last-signed");
        reserve_scheduled_round(&path, 9, 19, || Ok(())).unwrap();
        let changed = || Err(ReservationError::BeforeWrite(Interrupted::Publication));
        assert!(matches!(reserve_scheduled_round(&path, 10, 20, changed),
            Err(ReservationError::BeforeWrite(Interrupted::Publication))));
        assert_eq!(last_signed_round(&path).unwrap(), 9);
        assert_eq!(last_global_slot(&path).unwrap(), Some(19));
        reserve_scheduled_round(&path, 10, 20, || Ok(())).unwrap();
        assert!(matches!(reserve_scheduled_round(&path, 10, 20, changed), Err(ReservationError::Closed(_))));
    }

    #[tokio::test]
    async fn queued_exec_rechecks_both_clocks_and_the_pinned_view_after_a_local_winner() {
        use crate::palw_producer::local_publish::Lanes;
        use std::time::{Duration, Instant};
        let lanes = Lanes::new(false, true, true, true, false);
        let producer = lanes.producer.unwrap();
        let exec = lanes.exec.unwrap();
        let end = Instant::now() + Duration::from_secs(30);
        for (same_round, now, reason) in [
            (false, Ok(7), Interrupted::Expired),
            (true, Ok(8), Interrupted::Publication),
            (true, Err(Interrupted::Daa), Interrupted::Daa),
            (true, Err(Interrupted::Parent), Interrupted::Parent),
        ] {
            let (_, publication) = realtime::read_current(|| true, || Ok(7), |_| ()).unwrap();
            let winner = producer.ordinary().await;
            let queued = exec.exec_before(end);
            tokio::pin!(queued);
            tokio::select! {
                biased;
                _ = &mut queued => panic!("EXEC passed the competing publisher"),
                _ = std::future::ready(()) => {}
            }
            drop(winner);
            let _turn = queued.await.unwrap();
            assert_eq!(publication.recheck(|| same_round && Instant::now() < end, || now), Err(reason));
        }
    }

    #[test]
    fn observed_view_change_survives_a_return_to_the_initial_view_before_reservation() {
        let (_, original) = realtime::read_current(|| true, || Ok(7), |_| ()).unwrap();
        for (after, reason) in [
            (Err(Interrupted::Parent), Interrupted::Parent),
            (Err(Interrupted::Daa), Interrupted::Daa),
            (Ok(8), Interrupted::Publication),
            (Err(Interrupted::Unavailable), Interrupted::Unavailable),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("round");
            let mut samples = [Ok(7), after].into_iter();
            let check = ScheduleCheck::realtime(Some(original), || true, || samples.next().unwrap(), || true, || Some(true));
            // The separate caller-side recheck succeeded again. The earlier
            // observation must still discard the stale candidate before I/O.
            let reserved = reserve_scheduled_round(&path, 10, 20, || check.before_write(true, None));
            assert!(matches!(reserved, Err(ReservationError::BeforeWrite(r)) if r == reason));
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
            assert!(matches!(check.before_write(true, Some(Interrupted::Expired)),
                Err(ReservationError::BeforeWrite(Interrupted::Expired))));
            assert!(check.after_write(None).is_err());
            assert!(matches!(check.before_write(false, None), Err(ReservationError::Closed(_))));

            let (_, fresh) = realtime::read_current(|| true, || Ok(9), |_| ()).unwrap();
            let allowed = ScheduleCheck::realtime(Some(fresh), || true, || Ok(9), || true, || Some(true));
            reserve_scheduled_round(&path, 10, 20, || allowed.before_write(true, None)).unwrap();
            assert_eq!(last_signed_round(&path).unwrap(), 10);
            assert_eq!(last_global_slot(&path).unwrap(), Some(20));
        }
    }

    #[test]
    fn generation_gap_is_not_evidence_for_a_changed_view_retry() {
        let (_, original) = realtime::read_current(|| true, || Ok(2), |_| ()).unwrap();
        assert_eq!(checked_publication(2, Some(2), true), Ok(2));
        assert_eq!(checked_publication(2, Some(3), true), Err(Interrupted::Publication));
        for (after, current) in [(None, true), (Some(2), false), (Some(3), false)] {
            let probe = || checked_publication(2, after, current);
            let check = ScheduleCheck::realtime(Some(original), || true, probe, || true, || panic!("no grant on an unavailable reader"));
            assert!(matches!(check.before_write(true, None), Err(ReservationError::BeforeWrite(Interrupted::Unavailable))));
            assert!(check.after_write(None).is_err());
        }
    }

    #[test]
    fn an_explicit_refusal_or_lost_participation_does_not_reopen_the_round() {
        let (_, original) = realtime::read_current(|| true, || Ok(7), |_| ()).unwrap();
        let mut peers = [true, false].into_iter();
        for check in [
            ScheduleCheck::realtime(Some(original), || true, || Ok(7), || true, || Some(false)),
            ScheduleCheck::realtime(Some(original), || true, || Ok(7), || peers.next().unwrap(), || Some(true)),
            ScheduleCheck::realtime(Some(original), || true, || panic!(), || false, || panic!()),
        ] {
            assert_eq!(check, ScheduleCheck::Denied);
            assert!(matches!(check.before_write(true, None), Err(ReservationError::Closed(_))));
            assert!(check.after_write(None).is_err());
        }
        let missing = ScheduleCheck::realtime(Some(original), || true, || Ok(7), || true, || None);
        assert_eq!(missing, ScheduleCheck::MissingView);
    }

    #[test]
    fn unchanged_permit_does_not_reauthorize_an_older_template_after_both_writes() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("palw-round-last-signed");
        let (_, original) = realtime::read_current(|| true, || Ok(8), |_| ()).unwrap();
        let allowed = ScheduleCheck::classify(Some(true), true);
        reserve_scheduled_round(&path, 10, 20, || allowed.before_write(true, None)).unwrap();
        let stale = original.recheck(|| true, || Ok(10)).err();
        assert_eq!(stale, Some(Interrupted::Publication));
        assert!(allowed.after_write(stale).is_err());
        assert_eq!(last_signed_round(&path).unwrap(), 10);
        assert_eq!(last_global_slot(&path).unwrap(), Some(20));
        assert!(matches!(reserve_scheduled_round(&path, 10, 20, || Ok(())), Err(ReservationError::Closed(_))));
    }

    #[test]
    fn journal_delay_or_replaced_publication_skips_the_final_unsigned_lookup() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("round");
        let (_, original) = realtime::read_current(|| true, || Ok(7), |_| ()).unwrap();
        reserve_scheduled_round(&path, 10, 20, || Ok(())).unwrap();
        let skip = || -> Option<bool> { panic!("stale work must not open grant history") };
        let expired = ScheduleCheck::realtime(Some(original), || false, || panic!(), || true, skip);
        assert_eq!(expired, ScheduleCheck::Interrupted(Interrupted::Expired));
        assert!(expired.after_write(None).unwrap_err().starts_with(ROUND_PAST_THE_CLOCK_FLOOR));
        let replaced = ScheduleCheck::realtime(Some(original), || true, || Ok(9), || true, skip);
        assert_eq!(replaced, ScheduleCheck::Interrupted(Interrupted::Publication));
        assert!(replaced.after_write(None).is_err());
        assert_eq!(last_signed_round(&path).unwrap(), 10);
        assert_eq!(last_global_slot(&path).unwrap(), Some(20));
        assert!(check_scheduled_round(&path, 10, 20).is_err());
        check_scheduled_round(&path, 11, 21).unwrap();
    }

    #[test]
    fn expiry_during_grant_read_prevents_signing_but_a_signed_handoff_checks_the_live_grant() {
        let (_, original) = realtime::read_current(|| true, || Ok(7), |_| ()).unwrap();
        let open = std::cell::Cell::new(true);
        let expired = ScheduleCheck::realtime(Some(original), || open.get(), || Ok(7), || true, || {
            open.set(false);
            Some(true)
        });
        assert_eq!(expired, ScheduleCheck::Interrupted(Interrupted::Expired));
        assert!(expired.after_write(None).is_err());
        for (grant, expected) in [
            (Some(true), ScheduleCheck::Allowed),
            (Some(false), ScheduleCheck::Denied),
            (None, ScheduleCheck::MissingView),
        ] {
            assert_eq!(ScheduleCheck::realtime(None, || panic!(), || Ok(8), || true, || grant), expected);
        }
        let mut generations = [8, 9].into_iter();
        let changed = ScheduleCheck::realtime(None, || panic!(), || Ok(generations.next().unwrap()), || true, || Some(true));
        assert_eq!(changed, ScheduleCheck::Interrupted(Interrupted::Publication));
    }

    #[test]
    fn final_signature_needs_both_a_current_quote_and_a_live_grant() {
        for check in [ScheduleCheck::Allowed, ScheduleCheck::Denied, ScheduleCheck::MissingView] {
            assert_eq!(check.after_write(None).is_ok(), check == ScheduleCheck::Allowed);
            for reason in [Interrupted::Daa, Interrupted::Parent, Interrupted::Publication, Interrupted::Unavailable,
                Interrupted::MissingPermitView, Interrupted::Expired] {
                let err = check.after_write(Some(reason)).unwrap_err();
                assert_eq!(err.starts_with(ROUND_PAST_THE_CLOCK_FLOOR), reason == Interrupted::Expired);
            }
        }
    }

    #[test]
    fn error_after_global_slot_write_is_never_an_unsigned_retry() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("palw-round-last-signed");
        // Model a competing round writer after the initial read. The
        // shared counter advances before our own round write is refused.
        let other_writer = || {
            record_signed_round(&path, 10)?;
            Ok(())
        };
        assert!(matches!(reserve_scheduled_round(&path, 10, 20, other_writer), Err(ReservationError::Closed(_))));
        assert_eq!(last_global_slot(&path).unwrap(), Some(20));
        assert_eq!(last_signed_round(&path).unwrap(), 10);
    }

    #[test]
    fn unavailable_final_unsigned_lookup_leaves_both_counters_for_one_live_retry() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("palw-round-last-signed");
        let missing = ScheduleCheck::classify(None, true);
        let retry = || missing.before_write(true, None);
        assert!(matches!(reserve_scheduled_round(&path, 10, 20, retry),
            Err(ReservationError::BeforeWrite(Interrupted::MissingPermitView))));
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
        let granted = ScheduleCheck::classify(Some(true), true);
        reserve_scheduled_round(&path, 10, 20, || granted.before_write(true, None)).unwrap();
        assert_eq!(last_global_slot(&path).unwrap(), Some(20));
        assert_eq!(last_signed_round(&path).unwrap(), 10);
        assert!(matches!(reserve_scheduled_round(&path, 10, 20, retry), Err(ReservationError::Closed(_))));
    }

    #[test]
    fn a_missing_view_is_not_a_refusal_and_never_overrides_expiry_or_view_changes() {
        let missing = ScheduleCheck::classify(None, true);
        assert_ne!(missing, ScheduleCheck::Allowed);
        assert!(matches!(missing.before_write(false, None), Err(ReservationError::Closed(_))));
        for check in [ScheduleCheck::classify(Some(false), true), ScheduleCheck::classify(None, false),
            ScheduleCheck::classify(Some(true), false)] {
            assert!(matches!(check.before_write(true, None), Err(ReservationError::Closed(_))));
        }
        for reason in [Interrupted::Expired, Interrupted::Publication, Interrupted::Parent, Interrupted::Daa] {
            assert!(matches!(missing.before_write(true, Some(reason)), Err(ReservationError::BeforeWrite(r)) if r == reason));
        }
    }

    #[test]
    fn closed_or_stale_schedule_cannot_consume_either_journal() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("palw-round-last-signed");
        let stale = || Err(ReservationError::Closed("no longer mergeable".to_owned()));
        assert!(reserve_scheduled_round(&path, 10, 20, stale).is_err());
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
        reserve_scheduled_round(&path, 10, 20, || Ok(())).unwrap();
        assert!(reserve_scheduled_round(&path, 11, 21, stale).is_err());
        assert!(reserve_scheduled_round(&path, 10, 21, || Ok(())).is_err());
        assert!(reserve_scheduled_round(&path, 11, 20, || Ok(())).is_err());
        assert_eq!(last_global_slot(&path).unwrap(), Some(20));
        assert_eq!(last_signed_round(&path).unwrap(), 10);
        reserve_scheduled_round(&path, 11, 21, || Ok(())).unwrap();
        assert_eq!(last_global_slot(&path).unwrap(), Some(21));
        assert_eq!(last_signed_round(&path).unwrap(), 11);
    }

    #[test]
    fn the_round_commitment_is_pxr1_below_the_fence_and_a_valid_pxe2_exec_tx_from_it() {
        use kaspa_consensus_core::palw_exec_v2::{PalwExecSubtypeV2, PalwExecV2Envelope};
        use kaspa_consensus_core::tx::{TransactionId, TransactionOutpoint};
        let key = kaspa_pq_validator_core::ValidatorKey::from_seed([7u8; kaspa_pq_validator_core::VALIDATOR_SEED_LEN]);
        let bond = PalwBondKeyV2(TransactionOutpoint::new(TransactionId::from_u64_word(5), 0));
        let domain = kaspa_hashes::Hash64::from_u64_word(1);
        let genesis_ms = 1_700_000_000_000;

        let v1 = signed_round_commitment(&key, domain, bond, facts_at(genesis_ms, 40), false);
        assert!(!PalwExecV2Envelope::is_v2_carriage(&v1));
        let old = PalwExecEnvelopeV1::decode(&v1).expect("below the fence: the PXR1 envelope");
        assert_eq!((old.round, old.permit_index, old.bond), (40, 2, bond));

        let v2 = signed_round_commitment(&key, domain, bond, facts_at(genesis_ms, 40), true);
        assert!(PalwExecV2Envelope::is_v2_carriage(&v2));
        assert!(PalwExecEnvelopeV1::decode(&v2).is_err(), "the v1 decoder does not take a PXE2 envelope");
        let envelope = PalwExecV2Envelope::decode(&v2).expect("from the fence: a PXE2 envelope");
        let facts = facts_at(genesis_ms, 40);
        assert_eq!(envelope.subtype, PalwExecSubtypeV2::Tx);
        assert_eq!(envelope.tx_permit.map(|permit| (permit.round, permit.permit_index)), Some((40, 2)));
        assert_eq!((envelope.anchor, envelope.payload_root, envelope.executor_bond), (facts.anchor, facts.hash_merkle_root, bond));
        envelope
            .validate_stateless(
                domain,
                facts.pre_pow,
                facts.hash_merkle_root,
                facts.timestamp,
                facts.nonce,
                genesis_ms,
                |pk, msg, sig, ctx| kaspa_txscript::verify_mldsa87_with_context(pk, msg, sig, ctx).unwrap_or(false),
            )
            .expect("the header stage's stateless check accepts what the producer signs");
        // Signed over the position it was solved at: a different nonce does not verify.
        assert!(
            envelope
                .validate_stateless(
                    domain,
                    facts.pre_pow,
                    facts.hash_merkle_root,
                    facts.timestamp,
                    facts.nonce + 1,
                    genesis_ms,
                    |pk, msg, sig, ctx| { kaspa_txscript::verify_mldsa87_with_context(pk, msg, sig, ctx).unwrap_or(false) }
                )
                .is_err()
        );
    }

    /// **ADR-0125 §7.3: a restart resumes after the last round it recorded**, so a producer never
    /// signs a second block for a permit it already signed — and a round it cannot record is a
    /// round it does not sign.
    #[test]
    fn a_restart_resumes_after_the_last_signed_round() {
        let dir = std::env::temp_dir().join(format!("palw-round-producer-test-{}", std::process::id()));
        let path = dir.join("state").join("palw-round-last-signed");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(last_signed_round(&path).unwrap(), 0, "nothing recorded");
        record_signed_round(&path, 41).expect("recorded");
        record_signed_round(&path, 42).expect("recorded");
        assert!(record_signed_round(&path, 42).is_err());
        assert!(record_signed_round(&path, 41).is_err());
        assert_eq!(last_signed_round(&path).unwrap(), 42, "the last round signed survives the restart");
        std::fs::write(&path, "not a round").unwrap();
        assert!(last_signed_round(&path).is_err());
        assert!(record_signed_round(&path, 43).is_err());
        let blocked = dir.join("a-file");
        std::fs::write(&blocked, "").unwrap();
        assert!(record_signed_round(&blocked.join("under-a-file"), 43).is_err(), "no record, no signature");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// **The route-matrix re-audit's #1: a span's tickets are signed from the moment the schedule is
    /// visible, the head of the window included.** The view flips to span `n` only once a chain block
    /// on top of the opening block arrives; by then the first tickets' rounds have passed. The rounds
    /// tried are this bond's tickets after the last one signed and before now — ascending, so the
    /// restart record stays monotone — then the current round; another bond's tickets and those
    /// already signed are not; and where permits are not tickets only the current round is tried.
    #[test]
    fn the_rounds_to_sign_are_every_visible_ticket_of_this_bond_then_the_current_round() {
        use kaspa_consensus_core::palw_execution_quanta_v1::PalwExecQuantumV1;
        use kaspa_consensus_core::tx::{TransactionId, TransactionOutpoint};
        use kaspa_hashes::Hash64;
        let bond = |n: u64| PalwBondKeyV2(TransactionOutpoint::new(TransactionId::from_u64_word(n), 0));
        let (mine, theirs) = (bond(1), bond(2));
        let ticket = |owner: PalwBondKeyV2, round: u64| PalwExecQuantumV1 {
            quantum_id: Hash64::from_u64_word(round),
            final_id: Hash64::from_u64_word(7),
            index: 0,
            bond: owner,
            operator_id: Hash64::from_u64_word(9),
            domain: Hash64::from_u64_word(3),
            scheduled_round: round,
        };
        // A span opened at round 1,000: tickets from 1,003, interleaved between two bonds.
        let schedule = PalwExecScheduleV1 {
            span_index: 5,
            seed: Hash64::from_u64_word(1),
            domains: Vec::new(),
            finals: Vec::new(),
            quanta: (1_003..1_123).map(|r| ticket(if r % 3 == 0 { theirs } else { mine }, r)).collect(),
        };
        // The view flipped at round 1,090 (a heartbeat 90 s after the opener): the 58 of this bond's
        // tickets on rounds 1,003..1,089 were invisible while current, and are signed now.
        let now = 1_090;
        let rounds = rounds_to_sign_v1(Some(&schedule), &mine, 0, now);
        let expected: Vec<u64> = (1_003..now).filter(|r| r % 3 != 0).chain([now]).collect();
        assert_eq!(rounds, expected, "every visible ticket of this bond, oldest first, then the current round");
        assert_eq!(rounds.len(), 58 + 1);
        assert!(rounds.windows(2).all(|w| w[0] < w[1]), "ascending: the restart record never goes back");
        // Resumed after signing through 1,050: only what follows.
        assert_eq!(rounds_to_sign_v1(Some(&schedule), &mine, 1_050, now)[0], 1_051 + u64::from(1_051 % 3 == 0));
        // Nothing past the current round is signed ahead.
        assert!(rounds_to_sign_v1(Some(&schedule), &mine, 0, 1_010).iter().all(|r| *r <= 1_010));
        // The lottery (no tickets) tries the current round alone, as before; a round already signed, none.
        assert_eq!(rounds_to_sign_v1(None, &mine, 0, now), vec![now]);
        assert!(rounds_to_sign_v1(Some(&schedule), &mine, now, now).is_empty());
    }
}
