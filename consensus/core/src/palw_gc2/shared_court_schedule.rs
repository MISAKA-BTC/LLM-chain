//! Isolated prospective shared Court/dealer calendar. The original dealer descriptor,
//! profile, retained authorizations and signed funding horizons remain immutable.
use crate::{
    Hash64,
    api::ConsensusApi,
    config::params::Params,
    palw_gc2::{court_schedule, profile::Gc2Profile},
    palw_state_v2::{
        PalwChainStateV2,
        gc2_dealer_funding::FundingPolicy,
        gc2_dealer_lifecycle::plan2::{PlanAuthorizationV2, uses_conditional_funding},
    },
};
use sha3::{Digest, Sha3_512};
use std::{io, sync::LazyLock};

// Filled from the verified R11 four-node checkpoint before candidate build.
pub const FROM_DAA: u64 = 1_974;
pub const UNIT_WIDTH: u64 = 10;
pub const UNIT_LIMIT: u16 = 128;
pub const PERIOD: u8 = 4;
pub(crate) const SHARED_SUPPLY: crate::palw_state_v2::gc2_shared_calendar::SharedSupply =
    crate::palw_state_v2::gc2_shared_calendar::SharedSupply {
        positions: UNIT_LIMIT,
        total: [1, 125_000, 500_000, 500_000, 500_000, 137_344_553_588],
        ordinary: [0, 25_000, 100_000, 100_000, 100_000, 27_468_910_718],
        retained_bytes: court_schedule::NETWORK_STOCK_BYTES,
        io_available: 134_217_728,
        transport_available: 4_194_304,
    };
const R11_ANCHOR: [u8; 64] = [
    0x25, 0xf4, 0x42, 0xe8, 0x8e, 0xbc, 0x9c, 0x8d, 0x96, 0xe6, 0xa2, 0x34, 0xb6, 0x21, 0x3d, 0x1a, 0xac, 0x7e, 0x24, 0xf6, 0x0d,
    0xb3, 0x62, 0x13, 0x39, 0x38, 0x81, 0xba, 0xb3, 0x44, 0x2d, 0x22, 0xd6, 0x12, 0x8d, 0xcf, 0x72, 0x57, 0x59, 0x35, 0x04, 0xbb,
    0xbd, 0xfc, 0x44, 0x7d, 0x63, 0x41, 0xb7, 0xd0, 0x16, 0xc6, 0xa0, 0x64, 0x7d, 0x9c, 0x53, 0xe1, 0x4b, 0xc0, 0x6c, 0xcf, 0xef,
    0xc9,
];
const PREDECESSOR: [u8; 64] = [
    0x1f, 0x77, 0x24, 0x5b, 0xc4, 0xec, 0x74, 0xcc, 0x5b, 0xa6, 0xbb, 0x79, 0x8b, 0x7a, 0xc9, 0x06, 0xae, 0x5c, 0x29, 0xbb, 0x19,
    0x81, 0xd1, 0xc1, 0xb7, 0x6c, 0x2c, 0xdf, 0x10, 0x92, 0xe4, 0x59, 0x71, 0x85, 0x27, 0xe6, 0x9d, 0x66, 0xb9, 0x41, 0x1b, 0xb2,
    0x09, 0x91, 0x32, 0xaa, 0xd2, 0xe2, 0x96, 0x72, 0xa2, 0xf5, 0x08, 0xef, 0x1a, 0x73, 0x33, 0xcf, 0xfe, 0xe9, 0xa4, 0x81, 0x6b,
    0xba,
];
const SHARED: [u8; 64] = [
    0xe1, 0xdd, 0xb4, 0xd6, 0x06, 0xec, 0x47, 0x88, 0x20, 0x73, 0xf1, 0xd7, 0xd0, 0x49, 0xad, 0x91, 0x53, 0xc1, 0xc4, 0x10, 0xfc,
    0x31, 0x7b, 0x4d, 0x56, 0xc0, 0xb2, 0x85, 0x3c, 0x71, 0x4e, 0x64, 0xf3, 0x0c, 0x45, 0x7e, 0x89, 0x70, 0xb0, 0x39, 0x9a, 0x41,
    0xca, 0x7b, 0x43, 0x7f, 0x53, 0xae, 0x5e, 0xdf, 0x2d, 0x99, 0x14, 0x2c, 0xf7, 0x06, 0xd4, 0xc1, 0x0d, 0xf8, 0xc8, 0xe2, 0x52,
    0xc3,
];

pub fn active(profile: Gc2Profile, daa: u64) -> bool {
    profile.public_activation().is_some_and(|activation| daa >= activation.manifest.activation_daa)
        || (FROM_DAA != u64::MAX && daa >= FROM_DAA && court_schedule::active(profile, daa))
}
pub fn selected(params: &Params, daa: u64) -> bool {
    params.isolated_court_schedule_active_at(daa) && params.isolated_gc2_profile_at(daa).is_some_and(|p| active(p, daa))
}
pub fn is_shared_id(id: Hash64) -> bool {
    id.as_bytes() == SHARED
}
/// Public policy identity is the explicitly adopted descriptor, never the
/// historical isolated predecessor-to-shared substitution.
pub fn is_shared_id_for_profile(profile: Gc2Profile, id: Hash64) -> bool {
    profile.capacity().is_some_and(|capacity| capacity.funding_policy_id == id)
        || profile.public_activation().map_or_else(|| is_shared_id(id), |activation| id == activation.manifest.dealer.capacity_policy)
}
pub fn is_shared_id_for_params(params: &Params, id: Hash64) -> bool {
    params.isolated_gc2_profile().is_some_and(|profile| is_shared_id_for_profile(profile, id))
}
pub(crate) fn is_shared_id_for_state(state: &PalwChainStateV2, id: Hash64) -> io::Result<bool> {
    Ok(state.gc2_capacity()?.is_some_and(|capacity| capacity.funding_policy_id == id)
        || state
            .gc2_public_activation()?
            .map_or_else(|| is_shared_id(id), |activation| id == activation.manifest.dealer.capacity_policy))
}
pub(crate) fn is_shared_id_for_route(route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1, id: Hash64) -> io::Result<bool> {
    Ok(crate::palw_state_v2::gc2_protocol_profile::read_capacity(route)?.is_some_and(|capacity| capacity.funding_policy_id == id)
        || crate::palw_state_v2::gc2_protocol_profile::read_public_activation(route)?
            .map_or_else(|| is_shared_id(id), |activation| id == activation.manifest.dealer.capacity_policy))
}
pub(crate) fn supply_for_params(params: &Params) -> crate::palw_state_v2::gc2_shared_calendar::SharedSupply {
    params.isolated_gc2_profile().and_then(Gc2Profile::public_activation).map_or(SHARED_SUPPLY, |activation| activation.rules.shared)
}
pub fn supply_for_params_at(params: &Params, daa: u64) -> crate::palw_state_v2::gc2_shared_calendar::SharedSupply {
    params
        .isolated_gc2_profile()
        .and_then(|profile| profile.capacity_at(daa))
        .map_or_else(|| supply_for_params(params), |capacity| capacity.rules.shared)
}
pub fn calendar_for_params_at(params: &Params, daa: u64) -> (u8, u64) {
    let Some(profile) = params.isolated_gc2_profile_at(daa) else {
        return (PERIOD, UNIT_WIDTH);
    };
    if let Some(capacity) = profile.capacity_at(daa) {
        return (capacity.period, capacity.width);
    }
    profile.public_activation().map_or((PERIOD, UNIT_WIDTH), |activation| activation.calendar())
}
pub(crate) fn calendar_for_state(state: &PalwChainStateV2) -> io::Result<(u8, u64)> {
    if let Some(capacity) = state.gc2_capacity()? {
        return Ok((capacity.period, capacity.width));
    }
    Ok(state.gc2_public_activation()?.map_or((PERIOD, UNIT_WIDTH), |activation| activation.calendar()))
}
pub(crate) fn supply_for_state(state: &PalwChainStateV2) -> io::Result<crate::palw_state_v2::gc2_shared_calendar::SharedSupply> {
    if let Some(capacity) = state.gc2_capacity()? {
        return Ok(capacity.rules.shared);
    }
    Ok(state.gc2_public_activation()?.map_or(SHARED_SUPPLY, |activation| activation.rules.shared))
}
pub(crate) fn id_for_profile(profile: Gc2Profile) -> Hash64 {
    profile.public_activation_id().map_or_else(id, |activation_id| {
        Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/testnet-12/GC2/shared-calendar/v1")
                .chain_update(activation_id.as_byte_slice())
                .finalize()
                .into(),
        )
    })
}
pub fn predecessor_id() -> Hash64 {
    Hash64::from_bytes(PREDECESSOR)
}
pub fn policy_id() -> Hash64 {
    Hash64::from_bytes(SHARED)
}
pub(crate) fn id() -> Hash64 {
    static ID: LazyLock<Hash64> = LazyLock::new(|| {
        Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/isolated/GC2/shared-calendar/v1")
                .chain_update(court_schedule::id().as_byte_slice())
                .chain_update(R11_ANCHOR)
                .chain_update(FROM_DAA.to_le_bytes())
                .chain_update(PREDECESSOR)
                .chain_update(SHARED)
                .chain_update(UNIT_WIDTH.to_le_bytes())
                .chain_update(UNIT_LIMIT.to_le_bytes())
                .chain_update([PERIOD, 2, 1])
                .chain_update(b"selected-unit-windows/ordinary+legacy/two-court-phases-including-existing/alternating-dealer-pairs/v1")
                .finalize()
                .into(),
        )
    });
    *ID
}
fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
pub fn funding_policy_id_for_manifest(manifest: &super::profile::IsolatedGc2Manifest, open: u64) -> io::Result<Hash64> {
    let profile = manifest.contract_id().map_err(|_| invalid("invalid isolated GC2 manifest"))?;
    if cfg!(feature = "private-integration-config") && open >= FROM_DAA && court_schedule::matches(manifest.genesis, profile, open) {
        if manifest.dealer.capacity_policy != predecessor_id() {
            return Err(invalid("shared calendar has a different predecessor policy"));
        }
        Ok(policy_id())
    } else {
        Ok(manifest.dealer.capacity_policy)
    }
}
/// Resolve an unsigned PLAN from its original cohort as well as its source
/// clock. Activation alone does not replace a predecessor cohort's policy.
pub fn funding_policy_id_for_cohort(profile: Gc2Profile, open: u64, generation: u64, assignment: Hash64) -> io::Result<Hash64> {
    if let Some(capacity) = profile.capacity_at(open) {
        if generation > capacity.rules.predecessor_generation {
            if generation == capacity.rules.predecessor_generation + 1 && assignment != capacity.rules.first_assignment {
                return Err(invalid("capacity funding names a different first successor"));
            }
            return Ok(capacity.funding_policy_id);
        }
    }
    funding_policy_id_for_manifest(profile.manifest(), open)
}

/// Build a policy for the exact cohort. The original template remains the
/// manifest's canonical bytes; only the explicitly adopted shared stock differs.
pub fn funding_policy_for_cohort(
    params: &Params,
    open: u64,
    generation: u64,
    assignment: Hash64,
    original: &FundingPolicy,
) -> io::Result<FundingPolicy> {
    let mut offer = funding_policy_for_plan(params, open, original)?;
    let Some(profile) = params.isolated_gc2_profile_at(open) else {
        return Ok(offer);
    };
    let expected = funding_policy_id_for_cohort(profile, open, generation, assignment)?;
    if let Some(capacity) = profile.capacity_at(open).filter(|c| c.funding_policy_id == expected) {
        offer.shared = capacity.rules.shared;
    }
    if offer.id()? != expected {
        return Err(invalid("cohort capacity differs from the signed funding template"));
    }
    offer.original_service_quote()?;
    Ok(offer)
}

/// Preserve the historical template choice when no cohort is available.
/// A new prospective agreement must use `funding_policy_for_cohort` instead.
pub fn funding_policy_for_plan(params: &Params, open: u64, original: &FundingPolicy) -> io::Result<FundingPolicy> {
    let desc = params.isolated_gc2_dealer_descriptor().ok_or_else(|| invalid("isolated dealer descriptor missing"))?;
    if original.id()? != desc.capacity_policy {
        return Err(invalid("dealer funding template differs from its original descriptor"));
    }
    let Some(profile) = params.isolated_gc2_profile_at(open) else {
        return Ok(original.clone());
    };
    // This historical helper has no cohort argument and retains its old
    // policy selection. Prospective callers use funding_policy_for_cohort.
    if let Some(activation) = profile.public_activation() {
        if !selected(params, open) || original.shared != activation.rules.shared {
            return Err(invalid("public dealer funding differs from the adopted shared supply"));
        }
        original.original_service_quote()?;
        return Ok(original.clone());
    }
    if !selected(params, open) || funding_policy_id_for_manifest(profile.manifest(), open)? != policy_id() {
        return Ok(original.clone());
    }
    if desc.capacity_policy != predecessor_id() {
        return Err(invalid("shared calendar has a different predecessor policy"));
    }
    let mut offer = original.clone();
    offer.shared.retained_bytes = court_schedule::NETWORK_STOCK_BYTES;
    if offer.shared != SHARED_SUPPLY || offer.id()? != policy_id() {
        return Err(invalid("shared dealer funding opening changes frozen policy terms"));
    }
    Ok(offer)
}
pub(crate) fn check_plan_source(
    params: &Params,
    native: &dyn ConsensusApi,
    signed_parent: Hash64,
    conditional: bool,
    id: Hash64,
    accepting_daa: u64,
) -> io::Result<()> {
    let desc = params.isolated_gc2_dealer_descriptor().ok_or_else(|| invalid("isolated dealer descriptor missing"))?;
    if !conditional || !selected(params, accepting_daa) {
        return if id == desc.capacity_policy { Ok(()) } else { Err(invalid("dealer policy outside shared PLAN3 activation")) };
    }
    let anchor = native.get_header(signed_parent).map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why.to_string()))?;
    if !selected(params, anchor.daa_score) {
        return if id == desc.capacity_policy { Ok(()) } else { Err(invalid("early signed original cannot change dealer policy")) };
    }
    if let Some(capacity) = params.isolated_gc2_profile().and_then(|profile| profile.capacity_at(anchor.daa_score)) {
        if id == capacity.funding_policy_id {
            if !on_held_history(params, native, signed_parent)?
                || !native.palw_gc2_checked_ancestor_v1(capacity.adoption_anchor.block, signed_parent)?
            {
                return Err(invalid("new capacity PLAN6 lacks its authenticated adoption ancestor"));
            }
            return Ok(());
        }
        // Old signed cohorts may finish under their exact R12 shared policy.
        // The PLAN6 cohort-consent check below still rejects cross-generation use.
    }
    if let Some(activation) = params.isolated_gc2_profile().and_then(Gc2Profile::public_activation) {
        if id != activation.manifest.dealer.capacity_policy || !on_held_history(params, native, signed_parent)? {
            return Err(invalid("public PLAN6 differs from its adopted policy or bootstrap history"));
        }
        return Ok(());
    }
    if desc.capacity_policy != predecessor_id() || id != policy_id() || !on_held_history(params, native, signed_parent)? {
        return Err(invalid("new PLAN3 must name the shared policy on its bound R11 history"));
    }
    Ok(())
}
pub(crate) fn on_held_history(params: &Params, native: &dyn ConsensusApi, anchor: Hash64) -> io::Result<bool> {
    let history = params
        .isolated_gc2_profile()
        .and_then(Gc2Profile::public_activation)
        .map_or_else(|| Hash64::from_bytes(R11_ANCHOR), |activation| activation.manifest.bootstrap.block);
    native.palw_gc2_checked_ancestor_v1(history, anchor)
}
pub(crate) fn retained_policy_matches(params: &Params, base: Hash64, id: Hash64, opening: Option<PlanAuthorizationV2>) -> bool {
    if id == base {
        return true;
    }
    if base != predecessor_id() {
        return false;
    }
    opening.is_some_and(|a| {
        uses_conditional_funding(a.version)
            && selected(params, a.accepted_daa)
            && params.isolated_gc2_profile_at(a.accepted_daa).is_some_and(|p| {
                p.id() == a.protocol_profile
                    && (is_shared_id(id) || p.capacity_at(a.accepted_daa).is_some_and(|c| c.funding_policy_id == id && a.version == 6))
            })
    })
}

#[cfg(test)]
mod capacity_cohort_tests {
    use super::*;

    #[test]
    fn capacity_policy_is_selected_by_original_cohort_and_clock() {
        let (base, capacity) = super::super::capacity_v1::fixture();
        let profile = base.with_capacity(capacity).unwrap();
        let at = capacity.activation_daa;
        let generation = capacity.rules.predecessor_generation;
        let old = funding_policy_id_for_manifest(base.manifest(), at).unwrap();
        assert_eq!(funding_policy_id_for_cohort(profile, at - 1, generation, capacity.rules.predecessor_assignment).unwrap(), old);
        assert_eq!(funding_policy_id_for_cohort(profile, at, generation, capacity.rules.predecessor_assignment).unwrap(), old);
        assert_eq!(
            funding_policy_id_for_cohort(profile, at, generation + 1, capacity.rules.first_assignment).unwrap(),
            capacity.funding_policy_id
        );
        assert!(funding_policy_id_for_cohort(profile, at, generation + 1, Hash64::from_u64_word(99)).is_err());
        assert_eq!(
            funding_policy_id_for_cohort(profile, at + 1, generation + 2, Hash64::from_u64_word(100)).unwrap(),
            capacity.funding_policy_id
        );
        // This stateless selector does not authenticate lineage. Ordinary
        // selected-state checks supply that separate proof before signatures.
    }
}
