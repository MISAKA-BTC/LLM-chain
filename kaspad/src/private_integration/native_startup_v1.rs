//! One cold-validated native owner for private marker adoption and clock resume.
//! Called after Consensus::new has checked retained profile/history/UTXOs and
//! before any private worker, heartbeat service or consensus processor starts.
//! No JSON, command file or caller-supplied root can construct this witness.
use super::probe_marker;
use crate::args::Args;
use kaspa_consensus_core::{
    Hash64, api::ConsensusApi, blockstatus::BlockStatus, config::Config, hashing::header::hash,
    palw_unified_carrier_and_eligibility_v1::schedule::NativeRateClockPolicy,
};
use kaspa_consensusmanager::ConsensusManager;
use std::io;

pub(super) struct NativeStartupWitnessV1 {
    genesis: Hash64,
    consensus_params: kaspa_hashes::Hash,
    consensus_schedule: kaspa_hashes::Hash,
    minimal_activation_id: Option<Hash64>,
    tip: Hash64,
    import_epoch: u64,
    daa_score: u64,
    native_state_root: Hash64,
    accepted_timestamp_ms: u64,
    selected_clock_ms: Option<u64>,
}

impl NativeStartupWitnessV1 {
    pub(super) fn genesis(&self) -> Hash64 {
        self.genesis
    }
    pub(super) fn consensus_params(&self) -> kaspa_hashes::Hash {
        self.consensus_params
    }
    pub(super) fn consensus_schedule(&self) -> kaspa_hashes::Hash {
        self.consensus_schedule
    }
    pub(super) fn minimal_activation_id(&self) -> Option<Hash64> {
        self.minimal_activation_id
    }
    pub(super) fn tip(&self) -> Hash64 {
        self.tip
    }
    pub(super) fn import_epoch(&self) -> u64 {
        self.import_epoch
    }
    pub(super) fn daa_score(&self) -> u64 {
        self.daa_score
    }
    pub(super) fn native_state_root(&self) -> Hash64 {
        self.native_state_root
    }
    pub(super) fn clock_floor_ms(&self) -> u64 {
        self.selected_clock_ms.map_or(self.accepted_timestamp_ms, |clock| clock.max(self.accepted_timestamp_ms))
    }
    fn check_current(&self, native: &dyn ConsensusApi) -> io::Result<()> {
        if import_epoch(native)? != self.import_epoch || native.get_checked_sink_v1().map_err(other)? != self.tip {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "native startup point or import generation changed"));
        }
        Ok(())
    }
}
fn other(error: impl std::fmt::Display) -> io::Error {
    io::Error::other(error.to_string())
}
fn invalid(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}
fn import_epoch(native: &dyn ConsensusApi) -> io::Result<u64> {
    // The ordinary IBD-readiness predicate deliberately holds before processors
    // start. This hook already follows cold validation and checks the actual
    // durable import owner directly; it must not bypass or weaken that runtime gate.
    let (status, stable) = native.pruning_import_status().map_err(other)?;
    if !stable
        || status.active.is_some()
        || status.utxos_started
        || status.utxos_imported
        || !native.is_pruning_point_anticone_fully_synced()
    {
        return Err(io::Error::new(io::ErrorKind::WouldBlock, "native startup import is incomplete"));
    }
    Ok(status.epoch)
}

fn capture(native: &dyn ConsensusApi, config: &Config) -> io::Result<NativeStartupWitnessV1> {
    let epoch = import_epoch(native)?;
    let tip = native.get_checked_sink_v1().map_err(other)?;
    let header = native.get_header(tip).map_err(other)?;
    if hash(&header) != tip || header.hash != tip {
        return Err(invalid("native startup selected header identity differs"));
    }
    if native.get_block_status(tip) != Some(BlockStatus::StatusUTXOValid) {
        return Err(io::Error::new(io::ErrorKind::WouldBlock, "native startup selected header is not ordinarily accepted"));
    }
    let mut witness = None;
    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
        if witness.is_some() {
            return Err(invalid("native startup state callback repeated"));
        }
        let point = state.last_point().ok_or_else(|| invalid("native startup state point is missing"))?;
        if point.block != tip || point.daa_score != header.daa_score || point.blue_score != header.blue_score {
            return Err(invalid("native startup state and accepted header differ"));
        }
        // The same exact state proves the predecessor/adopted marker and clock.
        // Durable effects must wait until the checked native reader returns.
        probe_marker::validate_minimal_native_state_v1(&config.params, state)?;
        let elapsed = state.selected_rate_clock_ms()?;
        let selected_clock_ms = match (config.params.palw_exec_schedule, elapsed) {
            (Some(schedule), Some(elapsed)) => match schedule.rate_clock {
                NativeRateClockPolicy::SelectedPrefixMonotonicV2 { origin_ms } => {
                    Some(origin_ms.checked_add(elapsed).ok_or_else(|| invalid("native startup clock overflow"))?)
                }
                _ => return Err(invalid("native startup cursor differs from configured native clock")),
            },
            (Some(schedule), None)
                if point.daa_score >= schedule.activation_daa
                    && matches!(schedule.rate_clock, NativeRateClockPolicy::SelectedPrefixMonotonicV2 { .. }) =>
            {
                return Err(invalid("active native startup clock cursor is missing"));
            }
            (None, Some(_)) => return Err(invalid("native startup cursor has no adopted schedule")),
            (_, None) => None, // An ordinarily accepted predecessor before the clock activation.
        };
        let minimal_activation_id = config
            .params
            .isolated_gc2_profile()
            .and_then(|profile| profile.minimal_activation())
            .map(|activation| activation.id())
            .transpose()?;
        witness = Some(NativeStartupWitnessV1 {
            genesis: config.params.genesis.hash,
            consensus_params: config.params.consensus_params_id(),
            consensus_schedule: config.params.consensus_schedule_id(),
            minimal_activation_id,
            tip,
            import_epoch: epoch,
            daa_score: point.daa_score,
            native_state_root: state.state_root(),
            accepted_timestamp_ms: header.timestamp,
            selected_clock_ms,
        });
        Ok(())
    })?;
    let witness = witness.ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "native startup callback unavailable"))?;
    witness.check_current(native)?;
    Ok(witness)
}

pub(crate) fn finish_private_native_startup_v1(args: &Args, config: &Config, manager: &ConsensusManager) -> Result<(), String> {
    let marker_needed = config.params.isolated_gc2_profile().and_then(|profile| profile.minimal_activation()).is_some();
    #[cfg(feature = "private-integration-clock")]
    let clock_needed = super::historical_clock::native_resume_armed_v1()?;
    #[cfg(not(feature = "private-integration-clock"))]
    let clock_needed = false;
    if !marker_needed && !clock_needed {
        return Ok(());
    }

    let instance = manager.consensus();
    let native = instance.unguarded_session_blocking();
    let witness = capture(&*native, config).map_err(|error| error.to_string())?;
    #[cfg(feature = "private-integration-clock")]
    let clock = super::historical_clock::prepare_native_resume_v1(&witness)?;
    let marker = probe_marker::prepare_minimal_marker_transition_v1(args, config, &witness)?;
    witness.check_current(&*native).map_err(|error| error.to_string())?;
    if !manager.is_current_consensus_v1(&*native) {
        return Err("native startup consensus instance changed".into());
    }
    // All native, clock-bound and marker-file checks precede either side effect.
    #[cfg(feature = "private-integration-clock")]
    if let Some(clock) = clock {
        clock.apply()?;
    }
    if let Some(marker) = marker {
        probe_marker::commit_minimal_marker_transition_v1(marker)?;
    }
    kaspa_core::info!(
        "[private-native-startup] accepted tip={} DAA={} import_epoch={} state={} clock_floor_ms={}",
        witness.tip(),
        witness.daa_score(),
        witness.import_epoch(),
        witness.native_state_root(),
        witness.clock_floor_ms()
    );
    Ok(())
}
