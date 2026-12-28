//! Static checks for the opt-in resident BASE + heartbeat arrangement.
//! The selected producer, authority and available coins are checked again
//! by their own workers. An old Final-only holder needs none of this.
use super::successor_exchange::funding::bounded_packet;
use crate::args::Args;
use kaspa_consensus_core::{Hash64, config::params::Params, palw_mode_v2::PalwConsensusMode};
use misaka_palw_remote::tb1_exposure::resident_authority::ResidentMiningSettingsV2;
use std::{io, path::Path};

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, reason)
}

fn check_services(args: &Args, base: Hash64, queue: &Path, legacy: bool) -> io::Result<()> {
    if !args.palw_produce
        || args.palw_producer_key.is_none()
        || args.palw_riders != 0
        || legacy
        || args.palw_producer_class.as_ref().is_some_and(|class| class.parse::<Hash64>().ok() != Some(base))
    {
        return Err(invalid("resident Award requires the ordinary local BASE producer, its signing key and zero riders"));
    }
    if args.palw_heartbeat_miner_address.is_none() {
        return Err(invalid("resident Award requires the local heartbeat publisher"));
    }
    if !queue.symlink_metadata()?.is_dir() {
        return Err(invalid("resident Award requires a producer queue directory"));
    }
    Ok(())
}

pub(crate) fn inspect(args: &Args, params: &Params, root: &Path) -> io::Result<()> {
    let Some(raw) = bounded_packet(&root.join("resident-mining-publication-v2.json"), 16384)? else { return Ok(()) };
    let cfg: ResidentMiningSettingsV2 = serde_json::from_slice(&raw)?;
    cfg.validate()?;
    if cfg.award_limits().is_none() {
        return Ok(());
    }
    if bounded_packet(&root.join("successor-peers.json"), 65536)?.is_none() {
        return Err(invalid("resident Award requires the configured common holder exchange"));
    }
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
        return Err(invalid("resident Award requires an adopted PALW profile"));
    };
    if args.palw_producer_bond.is_none()
        && !kaspa_consensus_core::config::params::palw_genesis_objects_have_no_bond_v1(&bundle.genesis_objects)
    {
        return Err(invalid("resident Award producer lacks its required bond"));
    }
    if cfg.genesis != params.genesis.hash
        || params.palw_fast_final600.is_none_or(|profile| profile.id() != cfg.profile)
        || params.palw_heartbeat_lane_fence().is_none()
        || params.palw_common_admission_v1_fence().is_none()
    {
        return Err(invalid("resident Award lacks the configured heartbeat, profile or common admission schedule"));
    }
    let path = std::env::var_os("MISAKA_MOE3_SOURCE_REQUEST")
        .filter(|p| !p.is_empty())
        .ok_or_else(|| invalid("resident Award lacks MISAKA_MOE3_SOURCE_REQUEST"))?;
    check_services(args, bundle.base_class_id, Path::new(&path), std::env::var_os("MISAKA_PRIVATE_SOURCE_ONLY").is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_grant_can_make_a_missing_or_incompatible_producer_ready() {
        let dir = tempfile::tempdir().unwrap();
        let base = Hash64::from_u64_word(1);
        let mut args = Args::default();
        assert!(check_services(&args, base, dir.path(), false).is_err());
        args.palw_produce = true;
        args.palw_producer_key = Some("key".into());
        assert!(check_services(&args, base, dir.path(), false).is_err());
        args.palw_heartbeat_miner_address = Some("address".into());
        check_services(&args, base, dir.path(), false).unwrap();
        assert!(check_services(&args, base, dir.path(), true).is_err());
        let file = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
        assert!(check_services(&args, base, file.path(), false).is_err());
        args.palw_riders = 1;
        assert!(check_services(&args, base, dir.path(), false).is_err());
        args.palw_riders = 0;
        args.palw_producer_class = Some(Hash64::from_u64_word(2).to_string());
        assert!(check_services(&args, base, dir.path(), false).is_err());
    }
}
