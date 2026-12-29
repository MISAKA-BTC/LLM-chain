//! Use a verified carriage and a separate account observation from the same
//! pinned RPC session. The caller must recheck publication before and after
//! this local comparison. No private keys or detached signatures are inputs.
use super::{Hash64, PalwStateCarriageVerifiedV1};
use kaspa_consensus_core::pq_accounts::{
    LaunchRules,
    wallet::{Authority, Freeze, Snapshot, public_keys},
};
use std::io;

#[derive(Clone, Copy, Debug)]
pub struct Pin {
    pub tip: Hash64,
    pub daa: u64,
    pub owner: Hash64,
}

pub fn committed_authority(
    pin: Pin,
    view: &PalwStateCarriageVerifiedV1,
    current: &Snapshot,
    profile: &LaunchRules,
) -> io::Result<Option<Authority>> {
    let registry = view.state.kernel_route().ok_or(io::ErrorKind::WouldBlock)?;
    if !view.state.last_point().is_some_and(|p| (p.block, p.daa_score) == (view.parent, view.parent_daa))
        || view.state.state_root() != view.state_root
        || view.parent_daa < profile.activation_daa
        || current.daa < view.parent_daa
        || current.selected == Hash64::default()
        || current.owner == Hash64::default()
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let network = Hash64::from_bytes(registry.header.policy.network_domain);
    current.check(pin.tip, pin.daa, network, pin.owner, profile).map_err(io::Error::other)?;
    let committed = Authority::read_for(registry, current.owner, profile.falcon)?;
    if current.account != committed {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(committed)
}

/// Verify an existing public backup even during an ordinary stop.
pub fn review_backup(
    pin: Pin,
    view: &PalwStateCarriageVerifiedV1,
    current: &Snapshot,
    profile: &LaunchRules,
    keys: &[u8],
) -> io::Result<Option<bool>> {
    let prior = committed_authority(pin, view, current, profile)?;
    public_keys::backup(current.owner, prior, current.account, keys).map_err(io::Error::other)
}

/// Return the ordinary enrollment or rotation digest for comparison with
/// the detached signer's manifest. This never prepares emergency recovery.
pub fn prepare(
    pin: Pin,
    view: &PalwStateCarriageVerifiedV1,
    current: &Snapshot,
    profile: &LaunchRules,
    keys: &[u8],
    dual: bool,
) -> io::Result<(Authority, Hash64)> {
    let committed = committed_authority(pin, view, current, profile)?;
    let registry = view.state.kernel_route().ok_or(io::ErrorKind::WouldBlock)?;
    if !Freeze::normal_active(registry, profile, current.daa)?
        || committed.is_none() && view.state.pq_position_or_settlement(current.address)
    {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    public_keys::candidate(current, profile, keys, dual).map_err(io::Error::other)
}
