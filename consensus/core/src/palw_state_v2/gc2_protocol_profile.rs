//! The full GC2 protocol scope is independent of the narrower TB1 dealer
//! scope. A native checkpoint pins raw terms, never a locally reinterpreted ID.
use super::{
    PalwBlockContextV2, PalwChainStateV2, PalwDeltaEntryV2, PalwStateDeltaV2, PalwStateV2Error, TransitionBuilder,
    gc2_dealer_reader::{DealerProfile, PROFILE_KEY as DEALER_PROFILE_KEY},
    qf1_terminal_court::TABLE,
};
use crate::{
    Hash64,
    palw_gc2::{
        WorkContext,
        profile::{Gc2Profile, IsolatedGc2Manifest},
    },
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io;

mod public_court;
pub(super) use public_court::fold_stage;
pub const PUBLIC_COURT_KEY: &[u8] = b"gc2/public-court-cycle/v1";
pub const PROFILE_KEY: &[u8] = b"gc2/protocol-profile/v1";
pub const PUBLIC_ACTIVATION_KEY: &[u8] = b"gc2/public-activation/v1";
pub const CAPACITY_KEY: &[u8] = b"gc2/isolated-capacity/v1";
pub const MINIMAL_ACTIVATION_KEY: &[u8] = b"gc2/isolated-minimal-activation/v1";
pub const PUBLIC_MINIMAL_KEY: &[u8] = b"gc2/public-minimal-activation/v1";
use crate::palw_gc2::minimal_activation_v1::IsolatedMinimalActivationV1;
use crate::palw_gc2::public_minimal_activation_v1::PublicMinimalActivationV1;
use crate::palw_gc2::capacity_v1::IsolatedCapacityV1;
use crate::palw_gc2::public_activation::PublicActivationV1;

/// The public activation is separate from the historical profile row so old
/// manifests, Originals and carriage bytes retain their original framing.
pub(crate) fn read_public_activation(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
) -> io::Result<Option<PublicActivationV1>> {
    let Some(raw) = route.aux.get(&(TABLE, PUBLIC_ACTIVATION_KEY.to_vec())) else { return Ok(None) };
    if raw.len() > crate::palw_gc2::public_activation::MAX_BYTES { return Err(invalid()) }
    let activation: PublicActivationV1 = borsh::from_slice(raw)?;
    activation.validate().map_err(|_| invalid())?;
    if read(route)?.map(|row| row.manifest) != Some(activation.manifest) { return Err(invalid()) }
    if activation.is_mainnet() {
        let stage = public_court::read_stage(route)?.ok_or_else(invalid)?;
        activation.validate_court_stage(&stage).map_err(|_| invalid())?;
    }
    Ok(Some(activation))
}

/// One immutable prospective descriptor is retained independently of the base
/// manifest. Snapshot decoding cannot promote it to an unconfigured capability.
pub(crate) fn read_capacity(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
) -> io::Result<Option<IsolatedCapacityV1>> {
    let Some(raw) = route.aux.get(&(TABLE, CAPACITY_KEY.to_vec())) else { return Ok(None) };
    if raw.len() > crate::palw_gc2::capacity_v1::MAX_BYTES { return Err(invalid()) }
    let capacity: IsolatedCapacityV1 = borsh::from_slice(raw)?;
    let manifest = read(route)?.ok_or_else(invalid)?.manifest;
    capacity.validate_for_profile(&manifest)?;
    if route.aux.contains_key(&(TABLE, PUBLIC_ACTIVATION_KEY.to_vec())) { return Err(invalid()) }
    Ok(Some(capacity))
}

pub(crate) fn read_minimal_activation(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
) -> io::Result<Option<IsolatedMinimalActivationV1>> {
    let Some(raw) = route.aux.get(&(TABLE, MINIMAL_ACTIVATION_KEY.to_vec())) else { return Ok(None) };
    if raw.len() > crate::palw_gc2::minimal_activation_v1::MAX_BYTES { return Err(invalid()) }
    let value: IsolatedMinimalActivationV1 = borsh::from_slice(raw)?;
    let manifest = read(route)?.ok_or_else(invalid)?.manifest;
    value.validate_for_profile(&manifest)?;
    if route.aux.contains_key(&(TABLE, PUBLIC_ACTIVATION_KEY.to_vec())) { return Err(invalid()) }
    Ok(Some(value))
}

/// Runtime scope only. The two consensus rows have distinct keys, canonical
/// bytes and identity domains. No enum tag is persisted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MinimalContract {
    Isolated(IsolatedMinimalActivationV1),
    Public(PublicMinimalActivationV1),
}

impl std::ops::Deref for MinimalContract {
    type Target = IsolatedMinimalActivationV1;
    fn deref(&self) -> &Self::Target {
        match self { Self::Isolated(value) => value, Self::Public(value) => &value.common }
    }
}

impl MinimalContract {
    pub fn configured(profile: Gc2Profile) -> Option<Self> {
        profile.public_minimal_activation().map(Self::Public)
            .or_else(|| profile.minimal_activation().map(Self::Isolated))
    }

    pub fn at(profile: Gc2Profile, daa: u64) -> Option<Self> {
        Self::configured(profile).filter(|value| daa >= value.activation_daa)
    }

    pub fn id(&self) -> io::Result<Hash64> {
        match self { Self::Isolated(v) => v.id(), Self::Public(v) => v.id() }
    }

    pub(super) fn check_parent(&self, state: &PalwChainStateV2) -> io::Result<()> {
        match self { Self::Isolated(v) => v.check_adoption_parent(state), Self::Public(v) => v.check_adoption_parent(state) }
    }

    fn decode(key: &[u8], raw: &[u8]) -> io::Result<Self> {
        if raw.len() > crate::palw_gc2::minimal_activation_v1::MAX_BYTES { return Err(invalid()); }
        match key {
            MINIMAL_ACTIVATION_KEY => {
                let value: IsolatedMinimalActivationV1 = borsh::from_slice(raw)?;
                value.validate()?;
                Ok(Self::Isolated(value))
            }
            PUBLIC_MINIMAL_KEY => {
                let value: PublicMinimalActivationV1 = borsh::from_slice(raw)?;
                value.validate()?;
                Ok(Self::Public(value))
            }
            _ => Err(invalid()),
        }
    }
}

pub(crate) fn read_minimal_contract(route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1) -> io::Result<Option<MinimalContract>> {
    let isolated = read_minimal_activation(route)?;
    let Some(raw) = route.aux.get(&(TABLE, PUBLIC_MINIMAL_KEY.to_vec())) else { return Ok(isolated.map(MinimalContract::Isolated)); };
    let Some(public) = read_public_activation(route)? else { return Err(invalid()); };
    if isolated.is_some() { return Err(invalid()); }
    let value = MinimalContract::decode(PUBLIC_MINIMAL_KEY, raw)?;
    let MinimalContract::Public(descriptor) = value else { return Err(invalid()); };
    descriptor.validate_for_public(&public)?;
    if descriptor.version == crate::palw_gc2::public_minimal_activation_v1::MAINNET_EXEC_VERSION {
        descriptor.check_exec_market(&public, public_court::read_stage(route)?.as_ref())?;
    }
    Ok(Some(value))
}

/// Both replay directions consume the original forward journal. A reorg may
/// undo its insertion; it cannot replace or delete an adopted descriptor.
pub(super) fn check_minimal_activation_journal(
    table: u8, key: &[u8], old: &Option<Vec<u8>>, new: &Option<Vec<u8>>,
) -> Result<(), PalwStateV2Error> {
    if table == TABLE && key == PUBLIC_COURT_KEY {
        public_court::decode_insertion(old, new)?;
    }
    if table == TABLE && (key == MINIMAL_ACTIVATION_KEY || key == PUBLIC_MINIMAL_KEY) {
        if old.is_some() || new.is_none() {
            return Err(PalwStateV2Error::DeltaMismatch("MinimalGC2 activation journal must be an immutable insertion"));
        }
        let raw = new.as_ref().unwrap();
        MinimalContract::decode(key, raw).map_err(|_| PalwStateV2Error::DeltaMismatch("invalid MinimalGC2 activation journal"))?;
    }
    Ok(())
}

/// Replaying a decoded journal cannot promote its embedded adoption anchor
/// into authority. Check the whole real parent before forward replay and after
/// undo, and the whole child point/descriptor at the other boundary. Prefix
/// replay uses the parent check before applying any recorded entries.
/// No historical row or old delta acquires a new requirement without this key.
pub(super) fn check_minimal_activation_replay_boundary(
    state: &PalwChainStateV2,
    delta: &PalwStateDeltaV2,
    expect_child: bool,
) -> Result<(), PalwStateV2Error> {
    let bad = || PalwStateV2Error::DeltaMismatch("MinimalGC2 replay does not bind its actual adoption parent and child");
    let mut adopted = None;
    let mut stage = None;
    for entry in &delta.entries {
        if let PalwDeltaEntryV2::KernelRouteRow { table, key, old, new } = entry
            && *table == TABLE && key.as_slice() == PUBLIC_COURT_KEY
        {
            if stage.is_some() { return Err(bad()); }
            stage = Some(public_court::decode_insertion(old, new)?);
        }
        if let PalwDeltaEntryV2::KernelRouteRow { table, key, old, new } = entry
            && *table == TABLE && (key.as_slice() == MINIMAL_ACTIVATION_KEY || key.as_slice() == PUBLIC_MINIMAL_KEY)
        {
            check_minimal_activation_journal(*table, key, old, new)?;
            if adopted.is_some() { return Err(bad()); }
            let raw = new.as_deref().ok_or_else(bad)?;
            if raw.len() > crate::palw_gc2::minimal_activation_v1::MAX_BYTES { return Err(bad()); }
            adopted = Some(MinimalContract::decode(key, raw).map_err(|_| bad())?);
        }
    }
    if let Some(stage) = stage {
        if adopted.is_some() { return Err(bad()); }
        return public_court::check_boundary(stage, state, delta, expect_child);
    }
    let Some(value) = adopted else { return Ok(()) };
    if delta.point.daa_score < value.activation_daa
        || delta.point.blue_score <= value.adoption_anchor.blue_score
        || delta.point.block == value.adoption_anchor.block
    { return Err(bad()); }
    if let MinimalContract::Public(v) = value { v.check_child_daa(delta.point.daa_score).map_err(|_| bad())?; }
    let mut saw_point = false;
    for entry in &delta.entries {
        if let PalwDeltaEntryV2::LastPoint { old, new } = entry {
            let old = old.as_ref().ok_or_else(bad)?;
            if saw_point || *new != Some(delta.point)
                || (old.block, old.daa_score, old.blue_score)
                    != (value.adoption_anchor.block, value.adoption_anchor.daa_score, value.adoption_anchor.blue_score)
            { return Err(bad()); }
            saw_point = true;
        }
    }
    if !saw_point { return Err(bad()); }
    if expect_child {
        if state.last_point() != Some(&delta.point)
            || state.gc2_minimal_contract().map_err(|_| bad())? != Some(value)
        { return Err(bad()); }
    } else {
        if state.gc2_minimal_contract().map_err(|_| bad())?.is_some() { return Err(bad()); }
        value.check_parent(state).map_err(|_| bad())?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub(super) struct ProtocolProfileRow {
    pub version: u16,
    pub manifest: IsolatedGc2Manifest,
}
fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "inconsistent GC2 protocol profile checkpoint",
    )
}

impl ProtocolProfileRow {
    pub fn check(&self) -> io::Result<()> {
        if self.version != 1 {
            return Err(invalid());
        }
        self.manifest.validate().map_err(|_| invalid())
    }
    pub fn id(&self) -> io::Result<Hash64> {
        self.manifest.contract_id().map_err(|_| invalid())
    }
    pub fn matches_work(&self, work: &WorkContext) -> io::Result<bool> {
        Ok(work.protocol_profile == self.id()?
            && work.network_id == self.manifest.network
            && work.genesis_hash == self.manifest.genesis)
    }
}

pub(super) fn read(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
) -> io::Result<Option<ProtocolProfileRow>> {
    let Some(raw) = route.aux.get(&(TABLE, PROFILE_KEY.to_vec())) else {
        return Ok(None);
    };
    if raw.len() > crate::palw_gc2::profile::MAX_MANIFEST_BYTES {
        return Err(invalid());
    }
    let row: ProtocolProfileRow = borsh::from_slice(raw)?;
    row.check()?;
    if let Some(raw) = route.aux.get(&(TABLE, DEALER_PROFILE_KEY.to_vec())) {
        let dealer: DealerProfile = borsh::from_slice(raw)?;
        let descriptor = row.manifest.dealer;
        if dealer.genesis != row.manifest.genesis
            || dealer.network != row.manifest.network
            || dealer.id != row.manifest.dealer_profile_id().map_err(|_| invalid())?
            || dealer.from_daa != descriptor.from_daa
            || dealer.max_active_slots != descriptor.max_active_slots
        {
            return Err(invalid());
        }
    }
    Ok(Some(row))
}

pub(super) fn validate_snapshot(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
) -> io::Result<()> {
    let profile = read(route)?;
    let public = read_public_activation(route)?;
    read_capacity(route)?;
    read_minimal_contract(route)?;
    let court = public_court::read_stage(route)?;
    if public.is_some_and(|a| a.is_mainnet()) && court.is_none() { return Err(invalid()); }
    if let Some(stage) = court {
        if profile.is_some() {
            public.ok_or_else(invalid)?.validate_court_stage(&stage).map_err(|_| invalid())?;
        }
    }
    if profile.is_some_and(|row| row.manifest.genesis == crate::config::genesis::PALW_T12_GENESIS.hash
        || crate::palw_gc2::public_activation::mainnet_scope(row.manifest.network, row.manifest.genesis))
        && public.is_none()
    {
        return Err(invalid());
    }
    Ok(())
}

impl PalwChainStateV2 {
    /// Startup/import owners call this before exposing a decoded checkpoint.
    /// A raw manifest row is not authority to enable an unconfigured profile.
    pub fn check_gc2_protocol_profile(&self, expected: Option<Gc2Profile>) -> io::Result<()> {
        let retained = self.gc2_protocol_manifest()?;
        let public = self.gc2_public_activation()?;
        let capacity = self.gc2_capacity()?;
        let minimal = self.gc2_minimal_contract()?;
        match expected {
            None if retained.is_none() && public.is_none() && capacity.is_none() && minimal.is_none() => Ok(()),
            None => Err(invalid()),
            Some(profile) => {
                let active = self.last_point().is_some_and(|point| profile.active_at(point.daa_score));
                let exact_capacity = self.last_point().and_then(|point| profile.capacity_at(point.daa_score));
                let exact_minimal = self.last_point().and_then(|point| MinimalContract::at(profile, point.daa_score));
                if (active && retained == Some(*profile.manifest()) && public == profile.public_activation()
                    && capacity == exact_capacity && minimal == exact_minimal)
                    || (!active && retained.is_none() && public.is_none() && capacity.is_none() && minimal.is_none()) {
                    Ok(())
                } else { Err(invalid()) }
            }
        }
    }

    pub fn gc2_minimal_contract(&self) -> io::Result<Option<MinimalContract>> {
        self.kernel_route.as_ref().map_or(Ok(None), read_minimal_contract)
    }

    pub fn gc2_minimal_activation(&self) -> io::Result<Option<IsolatedMinimalActivationV1>> {
        self.kernel_route.as_ref().map_or(Ok(None), read_minimal_activation)
    }

    pub fn gc2_capacity(&self) -> io::Result<Option<IsolatedCapacityV1>> {
        self.kernel_route.as_ref().map_or(Ok(None), read_capacity)
    }

    pub fn gc2_public_activation(&self) -> io::Result<Option<PublicActivationV1>> {
        self.kernel_route.as_ref().map_or(Ok(None), read_public_activation)
    }

    pub fn gc2_protocol_manifest(&self) -> io::Result<Option<IsolatedGc2Manifest>> {
        self.kernel_route
            .as_ref()
            .map_or(Ok(None), |route| Ok(read(route)?.map(|row| row.manifest)))
    }
}

/// The full native fold supplies the real selected parent before accepting
/// any new registration or enrollment. An unconfigured/pre-boundary block
/// writes nothing; the first active child must extend the exact audited state.
pub(super) fn fold_capacity(
    builder: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    point: &PalwBlockContextV2,
    profile: Option<Gc2Profile>,
) -> Result<(), PalwStateV2Error> {
    let mismatch = || PalwStateV2Error::DeltaMismatch("GC2 capacity differs from its selected activation parent");
    if let Some(activation) = profile.filter(|p| p.active_at(point.daa_score)).and_then(Gc2Profile::public_activation)
        .filter(|a| a.adoption_v2.is_some())
    {
        match parent.gc2_public_activation().map_err(|_| mismatch())? {
            None => activation.check_adoption_parent(parent).map_err(|_| mismatch())?,
            Some(old) if old == activation => (),
            Some(_) => return Err(mismatch()),
        }
    }
    let retained = builder.state.gc2_capacity().map_err(|_| mismatch())?;
    let expected = profile.and_then(|profile| profile.capacity_at(point.daa_score));
    match (retained, expected) {
        (None, Some(capacity)) => {
            // DAA can skip a coordinate, but the original adoption parent may
            // not be skipped or replaced by an unaudited later checkpoint.
            capacity.check_adoption_parent(parent).map_err(|_| mismatch())?;
            builder.write_kernel_row_encoded_v1(TABLE, CAPACITY_KEY, Some(&capacity))?;
        }
        (old, expected) if old == expected => (),
        _ => return Err(mismatch()),
    }
    let retained = builder.state.gc2_minimal_contract().map_err(|_| mismatch())?;
    let expected = profile.and_then(|profile| MinimalContract::at(profile, point.daa_score));
    match (retained, expected) {
        (None, Some(value)) => {
            if let MinimalContract::Public(v) = value {
                v.check_child_daa(point.daa_score).map_err(|_| mismatch())?;
                if point.blue_score <= v.adoption_anchor.blue_score || point.block == v.adoption_anchor.block { return Err(mismatch()); }
            }
            value.check_parent(parent).map_err(|_| mismatch())?;
            match value {
                MinimalContract::Isolated(v) => builder.write_kernel_row_encoded_v1(TABLE, MINIMAL_ACTIVATION_KEY, Some(&v))?,
                MinimalContract::Public(v) => builder.write_kernel_row_encoded_v1(TABLE, PUBLIC_MINIMAL_KEY, Some(&v))?,
            }
        }
        (old, expected) if old == expected => (),
        _ => return Err(mismatch()),
    }
    Ok(())
}

/// Called only by the ordinary accepting fold under its independently pinned
/// manifest and audited bootstrap. Legacy/default transitions write no row.
pub(super) fn fold(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    profile: Gc2Profile,
) -> Result<(), PalwStateV2Error> {
    let mismatch = || {
        PalwStateV2Error::DeltaMismatch("GC2 protocol profile differs from the original activation")
    };
    if !profile.active_at(point.daa_score) {
        return Err(mismatch());
    }
    let expected = ProtocolProfileRow {
        version: 1,
        manifest: *profile.manifest(),
    };
    let route = builder.state.kernel_route.as_ref().ok_or_else(mismatch)?;
    let retained = read(route).map_err(|_| mismatch())?;
    let public = read_public_activation(route).map_err(|_| mismatch())?;
    if retained.is_some_and(|old| old != expected)
        || public.is_some_and(|old| Some(old) != profile.public_activation())
        || retained.is_some() && public != profile.public_activation()
    {
        return Err(mismatch());
    }
    let retained_capacity = read_capacity(route).map_err(|_| mismatch())?;
    let expected_capacity = profile.capacity_at(point.daa_score);
    if retained_capacity != expected_capacity { return Err(mismatch()); }
    if read_minimal_contract(route).map_err(|_| mismatch())? != MinimalContract::at(profile, point.daa_score) {
        return Err(mismatch());
    }
    if retained.is_some() { return Ok(()) }
    if let Some(raw) = route.aux.get(&(TABLE, DEALER_PROFILE_KEY.to_vec())) {
        let old: DealerProfile = borsh::from_slice(raw).map_err(|_| mismatch())?;
        if (
            old.genesis,
            old.network,
            old.id,
            old.from_daa,
            old.max_active_slots,
        ) != (
            profile.manifest().genesis,
            profile.manifest().network,
            profile.dealer_id(),
            profile.manifest().dealer.from_daa,
            profile.manifest().dealer.max_active_slots,
        ) {
            return Err(mismatch());
        }
    }
    builder.write_kernel_row_encoded_v1(TABLE, PROFILE_KEY, Some(&expected))?;
    if let Some(public) = profile.public_activation() {
        builder.write_kernel_row_encoded_v1(TABLE, PUBLIC_ACTIVATION_KEY, Some(&public))?;
    }
    Ok(())
}

crate::palw_native_resource_v1::native_struct!(ProtocolProfileRow; version, manifest);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::params::palw_t12_shipped_params,
        palw_gc2::profile::fixture_profile,
        palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1},
        palw_mode_v2::PalwConsensusMode,
        palw_state_v2::{
            PalwStateDeltaV2, PalwTransitionExtrasV1, apply_delta_v2, revert_delta_v2,
        },
    };

    #[test]
    fn gc2_protocol_profile_has_separate_scope_and_is_not_a_dealer_alias() {
        let h = Hash64::from_u64_word;
        let profile = fixture_profile(h(42));
        let mut route = PalwKernelRouteStateV1::new(
            palw_kernel_route_policy_v1(h(41), h(42)),
            None,
            Default::default(),
        );
        let mut dealer = DealerProfile {
            genesis: profile.manifest().genesis,
            network: profile.manifest().network,
            id: profile.dealer_id(),
            from_daa: profile.manifest().dealer.from_daa,
            max_active_slots: profile.manifest().dealer.max_active_slots,
        };
        route.aux.insert(
            (TABLE, DEALER_PROFILE_KEY.to_vec()),
            borsh::to_vec(&dealer).unwrap(),
        );
        assert_eq!(read(&route).unwrap(), None);
        let row = ProtocolProfileRow {
            version: 1,
            manifest: *profile.manifest(),
        };
        route
            .aux
            .insert((TABLE, PROFILE_KEY.to_vec()), borsh::to_vec(&row).unwrap());
        assert_eq!(read(&route).unwrap(), Some(row));
        dealer.id = profile.id();
        route.aux.insert(
            (TABLE, DEALER_PROFILE_KEY.to_vec()),
            borsh::to_vec(&dealer).unwrap(),
        );
        assert!(validate_snapshot(&route).is_err());
        route.aux.remove(&(TABLE, DEALER_PROFILE_KEY.to_vec()));
        assert_eq!(read(&route).unwrap(), Some(row));
        route
            .aux
            .get_mut(&(TABLE, PROFILE_KEY.to_vec()))
            .unwrap()
            .push(0);
        assert!(validate_snapshot(&route).is_err());
    }

    #[test]
    fn gc2_protocol_profile_journal_is_prospective_immutable_and_reversible() {
        let h = Hash64::from_u64_word;
        let profile = fixture_profile(h(42));
        let params = palw_t12_shipped_params();
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
            panic!("expected v2")
        };
        let extras = PalwTransitionExtrasV1::default();
        let mut parent = PalwChainStateV2::genesis();
        parent.kernel_route = Some(PalwKernelRouteStateV1::new(
            palw_kernel_route_policy_v1(h(41), h(42)),
            None,
            Default::default(),
        ));
        let mut builder =
            TransitionBuilder::new(&parent, &bundle.state, false, false, false, false, &extras);
        let point = PalwBlockContextV2 {
            block: h(50),
            daa_score: 20,
            blue_score: 20,
            subsidy: 0,
        };
        assert!(
            fold(
                &mut builder,
                &PalwBlockContextV2 {
                    daa_score: 19,
                    ..point
                },
                profile
            )
            .is_err()
        );
        assert!(builder.entries.is_empty());
        fold(&mut builder, &point, profile).unwrap();
        fold(&mut builder, &point, profile).unwrap();
        assert_eq!(builder.entries.len(), 1);
        assert_eq!(
            builder.state.gc2_protocol_manifest().unwrap(),
            Some(*profile.manifest())
        );
        let delta = PalwStateDeltaV2 {
            point,
            entries: builder.entries,
        };
        let child = apply_delta_v2(&parent, &delta, &bundle.state).unwrap();
        assert_eq!(
            child.gc2_protocol_manifest().unwrap(),
            Some(*profile.manifest())
        );
        let reverted = revert_delta_v2(&child, &delta, &bundle.state).unwrap();
        assert_eq!(reverted.kernel_route, parent.kernel_route);
        assert_eq!(reverted.gc2_protocol_manifest().unwrap(), None);
    }
    #[test]
    fn gc2_checkpoint_requires_local_profile_and_the_exact_activation_side() {
        let h = Hash64::from_u64_word;
        let profile = fixture_profile(h(42));
        let mut state = PalwChainStateV2::genesis();
        state.check_gc2_protocol_profile(None).unwrap();
        state.check_gc2_protocol_profile(Some(profile)).unwrap();
        state.last_point = Some(PalwBlockContextV2 { block: h(50), daa_score: 20, blue_score: 20, subsidy: 0 });
        assert!(state.check_gc2_protocol_profile(Some(profile)).is_err());
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(41), h(42)), None, Default::default());
        let row = ProtocolProfileRow { version: 1, manifest: *profile.manifest() };
        route.aux.insert((TABLE, PROFILE_KEY.to_vec()), borsh::to_vec(&row).unwrap());
        state.kernel_route = Some(route);
        state.check_gc2_protocol_profile(Some(profile)).unwrap();
        assert!(state.check_gc2_protocol_profile(None).is_err());
        assert!(state.check_gc2_protocol_profile(Some(fixture_profile(h(43)))).is_err());
        state.last_point.as_mut().unwrap().daa_score = 19;
        assert!(state.check_gc2_protocol_profile(Some(profile)).is_err());
    }


    #[test]
    fn public_profile_rows_require_exact_capability_across_restart_and_rollback() {
        let (params, activation) = crate::palw_gc2::public_activation::fixture();
        let profile = activation.adopt(&params).unwrap();
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!("expected v2") };
        let h = Hash64::from_u64_word;
        let extras = PalwTransitionExtrasV1::default();
        let mut parent = PalwChainStateV2::genesis();
        parent.kernel_route = Some(PalwKernelRouteStateV1::new(
            palw_kernel_route_policy_v1(activation.manifest.network, activation.manifest.genesis), None, Default::default()));
        let mut builder = TransitionBuilder::new(&parent, &bundle.state, false, false, false, false, &extras);
        let point = PalwBlockContextV2 { block: h(950), daa_score: activation.manifest.activation_daa, blue_score: 3_000, subsidy: 0 };
        assert!(fold(&mut builder, &PalwBlockContextV2 { daa_score: point.daa_score - 1, ..point }, profile).is_err());
        assert!(builder.entries.is_empty());
        fold(&mut builder, &point, profile).unwrap();
        fold(&mut builder, &point, profile).unwrap();
        assert_eq!(builder.entries.len(), 2);
        builder.entries.push(super::super::PalwDeltaEntryV2::LastPoint { old: parent.last_point, new: Some(point) });
        let delta = PalwStateDeltaV2 { point, entries: builder.entries };
        let child = apply_delta_v2(&parent, &delta, &bundle.state).unwrap();
        child.check_gc2_protocol_profile(Some(profile)).unwrap();
        assert_eq!(child.gc2_public_activation().unwrap(), Some(activation));

        let route = child.kernel_route.as_ref().unwrap();
        let restored: PalwKernelRouteStateV1 = borsh::from_slice(&borsh::to_vec(route).unwrap()).unwrap();
        let mut cold = child.clone();
        cold.kernel_route = Some(restored);
        cold.check_gc2_protocol_profile(Some(profile)).unwrap();
        assert_eq!(cold.state_root(), child.state_root());
        assert!(cold.check_gc2_protocol_profile(None).is_err());

        cold.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, PUBLIC_ACTIVATION_KEY.to_vec()));
        assert!(cold.check_gc2_protocol_profile(Some(profile)).is_err());
        assert!(validate_snapshot(cold.kernel_route.as_ref().unwrap()).is_err());
        let mut substituted = activation;
        substituted.rules.first_assignment = h(999);
        cold.kernel_route.as_mut().unwrap().aux.insert(
            (TABLE, PUBLIC_ACTIVATION_KEY.to_vec()), borsh::to_vec(&substituted).unwrap());
        assert!(cold.check_gc2_protocol_profile(Some(profile)).is_err());
        let mut orphan = route.clone();
        orphan.aux.remove(&(TABLE, PROFILE_KEY.to_vec()));
        assert!(validate_snapshot(&orphan).is_err());

        let reverted = revert_delta_v2(&child, &delta, &bundle.state).unwrap();
        reverted.check_gc2_protocol_profile(Some(profile)).unwrap();
        assert_eq!(reverted.kernel_route, parent.kernel_route);
        assert_eq!(reverted.gc2_protocol_manifest().unwrap(), None);
        assert_eq!(reverted.gc2_public_activation().unwrap(), None);
    }
    #[test]
    fn capacity_checkpoint_requires_exact_scope_and_journal_round_trips() {
        let (base, mut capacity) = crate::palw_gc2::capacity_v1::fixture();
        let params = palw_t12_shipped_params();
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!("expected v2") };
        let h = Hash64::from_u64_word;
        let mut parent = PalwChainStateV2::genesis();
        parent.last_point = Some(PalwBlockContextV2 { block: capacity.adoption_anchor.block,
            daa_score: capacity.adoption_anchor.daa_score, blue_score: capacity.adoption_anchor.blue_score, subsidy: 0 });
        let mut route = PalwKernelRouteStateV1::new(
            palw_kernel_route_policy_v1(base.manifest().network, base.manifest().genesis), None, Default::default());
        let row = ProtocolProfileRow { version: 1, manifest: *base.manifest() };
        route.aux.insert((TABLE, PROFILE_KEY.to_vec()), borsh::to_vec(&row).unwrap());
        parent.kernel_route = Some(route);
        capacity.adoption_anchor.palw_state = parent.state_root();
        let profile = base.with_capacity(capacity).unwrap();
        parent.check_gc2_protocol_profile(Some(profile)).unwrap();
        let extras = PalwTransitionExtrasV1::default();
        let mut builder = TransitionBuilder::new(&parent, &bundle.state, false, false, false, false, &extras);
        let point = PalwBlockContextV2 { block: h(950), daa_score: capacity.activation_daa, blue_score: 101, subsidy: 0 };
        fold(&mut builder, &PalwBlockContextV2 { daa_score: point.daa_score - 1, ..point }, profile).unwrap();
        assert!(builder.entries.is_empty());
        // An exact block/root is insufficient without the real unsigned ROLE.
        assert!(fold_capacity(&mut builder, &parent, &point, Some(profile)).is_err());
        assert!(fold(&mut builder, &point, profile).is_err());
        assert!(builder.entries.is_empty());

        // Exercise the allocated row codec and journal independently of the
        // ROLE acceptance test: this fixture does not claim an adopted chain.
        builder.write_kernel_row_encoded_v1(TABLE, CAPACITY_KEY, Some(&capacity)).unwrap();
        builder.entries.push(super::super::PalwDeltaEntryV2::LastPoint { old: parent.last_point, new: Some(point) });
        let delta = PalwStateDeltaV2 { point, entries: builder.entries };
        let child = apply_delta_v2(&parent, &delta, &bundle.state).unwrap();
        child.check_gc2_protocol_profile(Some(profile)).unwrap();
        assert_eq!(child.gc2_capacity().unwrap(), Some(capacity));
        assert!(child.check_gc2_protocol_profile(Some(base)).is_err());
        assert!(child.check_gc2_protocol_profile(None).is_err());
        let mut ongoing = TransitionBuilder::new(&child, &bundle.state, false, false, false, false, &extras);
        fold(&mut ongoing, &point, profile).unwrap();
        assert!(ongoing.entries.is_empty());
        assert!(fold(&mut ongoing, &PalwBlockContextV2 { daa_score: point.daa_score - 1, ..point }, profile).is_err());

        let route = child.kernel_route.as_ref().unwrap();
        let restored: PalwKernelRouteStateV1 = borsh::from_slice(&borsh::to_vec(route).unwrap()).unwrap();
        validate_snapshot(&restored).unwrap();
        let mut cold = child.clone(); cold.kernel_route = Some(restored);
        cold.check_gc2_protocol_profile(Some(profile)).unwrap();
        assert_eq!(cold.state_root(), child.state_root());
        cold.last_point.as_mut().unwrap().daa_score = capacity.activation_daa - 1;
        assert!(cold.check_gc2_protocol_profile(Some(profile)).is_err());
        let mut wrong = route.clone();
        wrong.aux.get_mut(&(TABLE, CAPACITY_KEY.to_vec())).unwrap().push(0);
        assert!(validate_snapshot(&wrong).is_err());
        let mut wrong = route.clone(); wrong.aux.remove(&(TABLE, PROFILE_KEY.to_vec()));
        assert!(validate_snapshot(&wrong).is_err());
        let mut wrong = capacity; wrong.rules.first_assignment = h(999);
        let mut substituted = child.clone();
        substituted.kernel_route.as_mut().unwrap().aux.insert((TABLE, CAPACITY_KEY.to_vec()), borsh::to_vec(&wrong).unwrap());
        assert!(substituted.check_gc2_protocol_profile(Some(profile)).is_err());

        let reverted = revert_delta_v2(&child, &delta, &bundle.state).unwrap();
        reverted.check_gc2_protocol_profile(Some(profile)).unwrap();
        assert_eq!(reverted.state_root(), parent.state_root());
        assert_eq!(reverted.gc2_capacity().unwrap(), None);
        assert_eq!(apply_delta_v2(&reverted, &delta, &bundle.state).unwrap().state_root(), child.state_root());
    }

}

#[cfg(test)]
mod minimal_activation_tests;
