//! Isolated GC2 dealer activation and admission into ordinary PALW state.
//! Financing and resource reservation are owned by the native GC2 scheduler.
//! The dealer fold requires its dedicated, already accepted reservation.

use super::{
    PalwBlockContextV2, PalwChainStateV2, PalwStateV2Error, TransitionBuilder,
    gc2_dealer_reader::{ACTIVE_SLOT_PREFIX, DealerGrant, DealerProfile, PROFILE_KEY},
    qf1_terminal_court::TABLE,
};
use crate::{Hash64, api::ConsensusApi, config::params::Params};
use borsh::{BorshDeserialize, BorshSerialize};
use sha3::{Digest, Sha3_512};
use std::{collections::BTreeSet, io};

pub const CAPACITY_RESERVATION_PREFIX: &[u8] = b"gc2/dealer-capacity-reservation/v1/";
pub(super) const USED_SLOT_PREFIX: &[u8] = b"gc2/used-dealer-slot/v1/";
pub(super) const USED_RESERVATION_PREFIX: &[u8] = b"gc2/used-dealer-capacity/v1/";
pub(super) const TRIALS_KEY: &[u8] = b"gc2/dealer-trials/v1";

/// Opening pinned by a subsequent, explicitly selected isolated genesis
/// manifest. None of these terms has a shipped or public default.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize)]
#[cfg_attr(feature = "private-integration-config", derive(serde::Deserialize))]
#[cfg_attr(feature = "private-integration-config", serde(deny_unknown_fields))]
pub struct IsolatedDealerDescriptor {
    pub from_daa: u64,
    pub enroll_until_daa: u64,
    pub max_active_slots: u16,
    pub max_trials: u32,
    pub capacity_policy: Hash64,
}

crate::palw_native_resource_v1::native_struct!(IsolatedDealerDescriptor; from_daa, enroll_until_daa, max_active_slots, max_trials, capacity_policy);

impl IsolatedDealerDescriptor {
    pub fn validate(&self, native_paid_from_daa: u64) -> io::Result<()> {
        if self.from_daa < native_paid_from_daa
            || self.from_daa >= self.enroll_until_daa
            || self.max_active_slots == 0
            || u32::from(self.max_active_slots) > self.max_trials
            || self.capacity_policy == Hash64::default()
        {
            return Err(invalid("invalid isolated GC2 dealer activation bounds"));
        }
        Ok(())
    }

    pub(super) fn profile(&self, genesis: Hash64, network: Hash64) -> io::Result<DealerProfile> {
        let id = Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/PALW/GC2/TB1/isolated-dealer-profile/v1")
                .chain_update(genesis.as_byte_slice())
                .chain_update(network.as_byte_slice())
                .chain_update(borsh::to_vec(self)?)
                .finalize()
                .into(),
        );
        Ok(DealerProfile { genesis, network, id, from_daa: self.from_daa, max_active_slots: self.max_active_slots })
    }
}

/// The future dedicated capacity writer creates this receipt only after
/// locking the original GC2 funding and reserving compute, storage, transport,
/// liability and intermediate windows on the same branch.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize)]
pub struct DealerCapacityReservation {
    pub reservation: Hash64,
    pub authorization: Hash64,
    pub capacity_policy: Hash64,
    pub slot: Hash64,
    pub until_daa: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DealerFoldInput {
    genesis: Hash64,
    profile: DealerProfile,
    parent: Hash64,
    context: PalwBlockContextV2,
    expire: Vec<Hash64>,
    admitted: Vec<DealerGrant>,
    trials: u32,
}

impl PalwChainStateV2 {
    pub(super) fn gc2_dealer_slot_was_activated(&self, slot: Hash64) -> bool {
        self.kernel_route.as_ref().is_some_and(|route| {
            route.aux.contains_key(&(TABLE, row_key(USED_SLOT_PREFIX, slot)))
                || route.aux.contains_key(&(TABLE, row_key(ACTIVE_SLOT_PREFIX, slot)))
        })
    }

    pub(super) fn gc2_dealer_funding_ready(&self, slot: Hash64, reservation: Hash64) -> bool {
        self.kernel_route.as_ref().is_some_and(|route| {
            route.aux.contains_key(&(TABLE, row_key(CAPACITY_RESERVATION_PREFIX, reservation)))
                && !route.aux.contains_key(&(TABLE, row_key(USED_SLOT_PREFIX, slot)))
                && !route.aux.contains_key(&(TABLE, row_key(USED_RESERVATION_PREFIX, reservation)))
        })
    }
}

fn row_key(prefix: &[u8], id: Hash64) -> Vec<u8> {
    [prefix, id.as_byte_slice()].concat()
}

/// Native selected-parent preflight. The caller only proposes this candidate's
/// grants. Adoption comes from the manifest and money/resource acceptance
/// comes from the parent's dedicated reservation rows.
pub fn authorize_dealer_fold(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    parent: Hash64,
    context: &PalwBlockContextV2,
    proposed: Vec<DealerGrant>,
) -> io::Result<Option<DealerFoldInput>> {
    let descriptor = params.isolated_gc2_dealer_descriptor();
    let Some(descriptor) = descriptor.filter(|descriptor| context.daa_score >= descriptor.from_daa) else {
        return if proposed.is_empty() { Ok(None) } else { Err(invalid("GC2 dealer activation is absent")) };
    };
    if state.last_point().is_none_or(|point| point.block != parent) {
        return Err(io::Error::new(io::ErrorKind::WouldBlock, "GC2 dealer parent state unavailable"));
    }
    if !proposed.is_empty() && context.daa_score >= descriptor.enroll_until_daa {
        return Err(invalid("GC2 bootstrap enrollment window is closed"));
    }
    let genesis = params.genesis.hash;
    let network = crate::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(genesis));
    let profile = descriptor.profile(genesis, network)?;
    let route = state.kernel_route.as_ref().ok_or_else(|| invalid("GC2 native accounting state unavailable"))?;
    let stored_profile: Option<DealerProfile> =
        route.aux.get(&(TABLE, PROFILE_KEY.to_vec())).map(|raw| borsh::from_slice(raw)).transpose()?;
    if stored_profile.is_some_and(|old| old != profile) {
        return Err(invalid("GC2 dealer activation cannot replace its original profile"));
    }
    let mut expire = Vec::new();
    let mut remaining = 0usize;
    let limit = usize::from(profile.max_active_slots);
    for (index, ((_, key), raw)) in route
        .aux
        .range((TABLE, ACTIVE_SLOT_PREFIX.to_vec())..)
        .take_while(|((table, key), _)| *table == TABLE && key.starts_with(ACTIVE_SLOT_PREFIX))
        .enumerate()
    {
        if index == limit {
            return Err(invalid("GC2 active dealer slots exceed adopted capacity"));
        }
        let grant: DealerGrant = borsh::from_slice(raw)?;
        grant.validate(profile, &key[ACTIVE_SLOT_PREFIX.len()..])?;
        if context.daa_score >= grant.round.deadline_exclusive_daa {
            expire.push(grant.round.slot);
        } else {
            remaining += 1;
        }
    }
    if proposed.len() > limit - remaining {
        return Err(invalid("GC2 dealer active capacity exhausted"));
    }
    let used: u32 = route.aux.get(&(TABLE, TRIALS_KEY.to_vec())).map(|raw| borsh::from_slice(raw)).transpose()?.unwrap_or(0);
    let trials = used
        .checked_add(u32::try_from(proposed.len()).map_err(|_| invalid("oversized GC2 dealer batch"))?)
        .filter(|count| *count <= descriptor.max_trials)
        .ok_or_else(|| invalid("GC2 dealer bootstrap trial budget exhausted"))?;

    let mut claimed = BTreeSet::new();
    let mut reservations = BTreeSet::new();
    for grant in &proposed {
        let slot = grant.round.slot;
        grant.validate(profile, slot.as_byte_slice())?;
        if context.blue_score >= grant.exchange_from_blue
            || context.daa_score >= grant.round.release_from_daa
            || !native.is_chain_ancestor_of(grant.authority_anchor, parent).map_err(io::Error::other)?
            || !claimed.insert(slot)
            || !reservations.insert(grant.reserved_capacity)
            || route.aux.contains_key(&(TABLE, row_key(ACTIVE_SLOT_PREFIX, slot)))
            || route.aux.contains_key(&(TABLE, row_key(USED_SLOT_PREFIX, slot)))
            || route.aux.contains_key(&(TABLE, row_key(USED_RESERVATION_PREFIX, grant.reserved_capacity)))
        {
            return Err(invalid("GC2 dealer grant is late, duplicated or outside selected history"));
        }
        let raw = route
            .aux
            .get(&(TABLE, row_key(CAPACITY_RESERVATION_PREFIX, grant.reserved_capacity)))
            .ok_or_else(|| invalid("dedicated GC2 dealer reservation missing"))?;
        let reservation: DealerCapacityReservation = borsh::from_slice(raw)?;
        if reservation.reservation != grant.reserved_capacity
            || reservation.authorization != grant.round.authorization
            || !crate::palw_gc2::shared_court_schedule::retained_policy_matches(
                params,
                descriptor.capacity_policy,
                reservation.capacity_policy,
                super::gc2_dealer_lifecycle::plan2::opening_for_funding(route, grant)?,
            )
            || reservation.slot != slot
            || reservation.until_daa < grant.round.deadline_exclusive_daa
        {
            return Err(invalid("GC2 dealer grant differs from reserved funding and service contract"));
        }
    }
    if stored_profile.is_some() && proposed.is_empty() && expire.is_empty() {
        return Ok(None);
    }
    Ok(Some(DealerFoldInput { genesis, profile, parent, context: *context, expire, admitted: proposed, trials }))
}

/// Native transition writer, journaled by the same builder that owns all
/// auxiliary rows and undo. Even an uncompleted trial keeps its spent slot
/// and reservation IDs. Expiry only retires the active worker row.
pub(super) fn fold_dealer_activation(
    builder: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    context: &PalwBlockContextV2,
    input: &DealerFoldInput,
) -> Result<(), PalwStateV2Error> {
    if &input.context != context
        || parent.last_point().is_none_or(|point| point.block != input.parent)
        || input.profile.genesis != input.genesis
    {
        return Err(PalwStateV2Error::DeltaMismatch("GC2 dealer input differs from authorized native transition"));
    }
    builder.write_kernel_row_encoded_v1(TABLE, PROFILE_KEY, Some(&input.profile))?;
    builder.write_kernel_row_encoded_v1(TABLE, TRIALS_KEY, Some(&input.trials))?;
    for &slot in &input.expire {
        builder.write_kernel_row_encoded_v1::<DealerGrant>(TABLE, &row_key(ACTIVE_SLOT_PREFIX, slot), None)?;
    }
    for grant in &input.admitted {
        super::gc2_dealer_lifecycle::mark_activated(builder, grant)?;
        let slot = grant.round.slot;
        builder.write_kernel_row_encoded_v1(TABLE, &row_key(ACTIVE_SLOT_PREFIX, slot), Some(grant))?;
        builder.write_kernel_row_encoded_v1(TABLE, &row_key(USED_SLOT_PREFIX, slot), Some(&grant.round.authorization))?;
        builder.write_kernel_row_encoded_v1(TABLE, &row_key(USED_RESERVATION_PREFIX, grant.reserved_capacity), Some(&slot))?;
    }
    Ok(())
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activation_descriptor_binds_finite_scope_and_budgets() {
        let id = Hash64::from_u64_word;
        let descriptor = IsolatedDealerDescriptor {
            from_daa: 20,
            enroll_until_daa: 40,
            max_active_slots: 3,
            max_trials: 6,
            capacity_policy: id(3),
        };
        descriptor.validate(10).unwrap();
        assert!(descriptor.validate(21).is_err());
        for invalid in [
            IsolatedDealerDescriptor { max_trials: 2, ..descriptor },
            IsolatedDealerDescriptor { max_active_slots: 0, ..descriptor },
            IsolatedDealerDescriptor { capacity_policy: Hash64::default(), ..descriptor },
            IsolatedDealerDescriptor { enroll_until_daa: 20, ..descriptor },
        ] {
            assert!(invalid.validate(10).is_err());
        }
        let profile = descriptor.profile(id(1), id(2)).unwrap();
        assert_ne!(profile.id, descriptor.profile(id(1), id(3)).unwrap().id);
        assert_ne!(profile.id, IsolatedDealerDescriptor { max_trials: 7, ..descriptor }.profile(id(1), id(2)).unwrap().id);
    }
}

crate::palw_native_resource_v1::native_struct!(DealerFoldInput; genesis, profile, parent, context, expire, admitted, trials);
crate::palw_native_resource_v1::native_struct!(DealerCapacityReservation; reservation, authorization, capacity_policy, slot, until_daa);
