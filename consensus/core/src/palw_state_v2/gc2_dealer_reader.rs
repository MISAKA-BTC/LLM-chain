//! Read GC2 dealer grants from the exact selected PALW checkpoint.
//! These keys are reserved for the future GC2 consensus fold. No legacy
//! transaction, operator config, or local transport peer can write a grant.

use super::{PalwChainStateV2, qf1_terminal_court::TABLE};
use crate::{
    Hash64,
    palw_tb1::{bootstrap::Tb1BootstrapPlan, publication::gc2::GateCRound, qualification::Tb1Roster},
};
use borsh::{BorshDeserialize, BorshSerialize};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use sha3::{Digest, Sha3_512};
use std::io;

/// This version is reserved for an independently authorized isolated genesis.
pub const PROFILE_KEY: &[u8] = b"gc2/dealer-profile/v1";
pub const ACTIVE_SLOT_PREFIX: &[u8] = b"gc2/active-dealer-slot/v1/";

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize)]
pub struct DealerProfile {
    pub genesis: Hash64,
    pub network: Hash64,
    pub id: Hash64,
    pub from_daa: u64,
    pub max_active_slots: u16,
}

/// The retained native grant opens a policy-authorized slot, ties both key
/// rosters to it, and names the original exchange window and capacity term.
#[derive(Clone, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize)]
pub struct DealerGrant {
    pub round: GateCRound,
    pub authority_anchor: Hash64,
    pub reserved_capacity: Hash64,
    pub exchange_from_blue: u64,
    pub exchange_until_blue: u64,
    pub holder_keys: [[u8; 2592]; 4],
    pub channel_keys: [[u8; 2592]; 4],
}

impl DealerGrant {
    pub fn authorization_id(&self) -> io::Result<Hash64> {
        let round_terms = GateCRound { authorization: Hash64::default(), ..self.round };
        let terms = (
            round_terms,
            self.authority_anchor,
            self.reserved_capacity,
            self.exchange_from_blue,
            self.exchange_until_blue,
            &self.holder_keys,
            &self.channel_keys,
        );
        Ok(Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/PALW/GC2/TB1/dealer-authorization/v1")
                .chain_update(borsh::to_vec(&terms)?)
                .finalize()
                .into(),
        ))
    }

    pub fn holder_verification_keys(&self) -> [MLDSA87VerificationKey; 4] {
        self.holder_keys.map(MLDSA87VerificationKey::new)
    }

    pub(super) fn validate(&self, profile: DealerProfile, index_key: &[u8]) -> io::Result<()> {
        let roster = Tb1Roster { coordinates: &Tb1BootstrapPlan::coordinates(), holder_keys: &self.holder_verification_keys(), f: 1 };
        if index_key != self.round.slot.as_byte_slice()
            || self.round.slot == Hash64::default()
            || self.round.authorization != self.authorization_id()?
            || self.round.network != profile.network
            || self.round.genesis != profile.genesis
            || self.round.profile != profile.id
            || self.authority_anchor == Hash64::default()
            || self.reserved_capacity == Hash64::default()
            || self.exchange_from_blue >= self.exchange_until_blue
            || self.exchange_until_blue >= self.round.close_blue_score
            || self.round.release_from_daa >= self.round.deadline_exclusive_daa
            || self.round.release_from_daa <= profile.from_daa
            || roster.root().ok() != Some(self.round.roster_root.as_bytes())
            || self.holder_keys.contains(&[0; 2592])
            || self.channel_keys.contains(&[0; 2592])
            || self.channel_keys.iter().collect::<std::collections::BTreeSet<_>>().len() != self.channel_keys.len()
        {
            return Err(invalid("invalid GC2 selected dealer grant"));
        }
        Ok(())
    }
}

impl PalwChainStateV2 {
    /// Must be called under the native selected-state read. The absence of an
    /// activated profile disables the worker. A malformed active grant fails
    /// the whole read before any local key is loaded or material allocated.
    pub fn selected_gc2_dealer_grants(&self, genesis: Hash64, network: Hash64, tip: Hash64) -> io::Result<Vec<DealerGrant>> {
        self.gc2_dealer_grants_at(genesis, network, tip, false)
    }

    /// The worker must rediscover an already provisioned original round after
    /// private exchange closes. Native PLAN2/DEAL2 and phase history are
    /// independently checked before opening that round's publication custody.
    pub fn selected_gc2_worker_grants(&self, genesis: Hash64, network: Hash64, tip: Hash64) -> io::Result<Vec<DealerGrant>> {
        self.gc2_dealer_grants_at(genesis, network, tip, true)
    }

    fn gc2_dealer_grants_at(&self, genesis: Hash64, network: Hash64, tip: Hash64, public: bool) -> io::Result<Vec<DealerGrant>> {
        let Some(route) = &self.kernel_route else { return Ok(Vec::new()) };
        let Some(profile) = route.aux.get(&(TABLE, PROFILE_KEY.to_vec())) else { return Ok(Vec::new()) };
        let profile: DealerProfile = borsh::from_slice(profile)?;
        if profile.genesis != genesis || profile.network != network || profile.id == Hash64::default() || profile.max_active_slots == 0
        {
            return Err(invalid("invalid GC2 isolated dealer profile"));
        }
        let point = self
            .last_point()
            .filter(|point| point.block == tip)
            .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "GC2 checkpoint differs from selected tip"))?;
        if point.daa_score < profile.from_daa {
            return Ok(Vec::new());
        }
        let mut grants = Vec::new();
        let limit = usize::from(profile.max_active_slots);
        for (index, ((_, key), row)) in route
            .aux
            .range((TABLE, ACTIVE_SLOT_PREFIX.to_vec())..)
            .take_while(|((table, key), _)| *table == TABLE && key.starts_with(ACTIVE_SLOT_PREFIX))
            .enumerate()
        {
            if index == limit {
                return Err(invalid("GC2 active dealer slots exceed adopted capacity"));
            }
            let grant: DealerGrant = borsh::from_slice(row)?;
            grant.validate(profile, &key[ACTIVE_SLOT_PREFIX.len()..])?;
            if grant.in_worker_window(point.blue_score, point.daa_score, public) {
                grants.push(grant);
            }
        }
        Ok(grants)
    }
}

impl DealerGrant {
    fn in_worker_window(&self, blue: u64, daa: u64, public: bool) -> bool {
        blue >= self.exchange_from_blue
            && if public {
                daa < self.round.deadline_exclusive_daa
            } else {
                blue < self.exchange_until_blue && daa < self.round.release_from_daa
            }
    }
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

#[cfg(test)]
mod tests {
    use super::*;
    use libcrux_ml_dsa::ml_dsa_87;

    fn id(value: u64) -> Hash64 {
        Hash64::from_u64_word(value)
    }

    #[test]
    fn selected_grant_binds_profile_slot_capacity_and_keys() {
        let keys = |nonces: [u8; 4]| {
            nonces.map(|nonce| ml_dsa_87::generate_key_pair([nonce; 32]).verification_key.as_slice().try_into().unwrap())
        };
        let holder_keys = keys([1, 2, 3, 4]);
        let roster = holder_keys.map(MLDSA87VerificationKey::new);
        let root = Tb1Roster { coordinates: &Tb1BootstrapPlan::coordinates(), holder_keys: &roster, f: 1 }.root().unwrap();
        let profile = DealerProfile { genesis: id(1), network: id(9), id: id(2), from_daa: 10, max_active_slots: 1 };
        let slot = id(3);
        let mut grant = DealerGrant {
            round: GateCRound {
                network: profile.network,
                genesis: profile.genesis,
                profile: profile.id,
                authorization: Hash64::default(),
                slot,
                roster_root: Hash64::from_bytes(root),
                close_blue_score: 40,
                release_from_daa: 50,
                deadline_exclusive_daa: 60,
            },
            authority_anchor: id(4),
            reserved_capacity: id(5),
            exchange_from_blue: 20,
            exchange_until_blue: 30,
            holder_keys,
            channel_keys: keys([5, 6, 7, 8]),
        };
        for (blue, daa, public, private) in [
            (19, 29, false, false),
            (20, 29, true, true),
            (29, 49, true, true),
            (30, 49, true, false),
            (40, 50, true, false),
            (41, 50, true, false),
            (42, 59, true, false),
            (42, 60, false, false),
        ] {
            assert_eq!(grant.in_worker_window(blue, daa, true), public);
            assert_eq!(grant.in_worker_window(blue, daa, false), private);
        }
        grant.round.authorization = grant.authorization_id().unwrap();
        let authenticated = borsh::to_vec(&grant).unwrap();
        let mut opened = borsh::from_slice::<DealerGrant>(&authenticated).unwrap();
        opened.validate(profile, slot.as_byte_slice()).unwrap();
        assert!(opened.validate(profile, id(6).as_byte_slice()).is_err());
        assert!(opened.validate(DealerProfile { id: id(6), ..profile }, slot.as_byte_slice()).is_err());
        opened.channel_keys[0][0] ^= 1;
        assert!(opened.validate(profile, slot.as_byte_slice()).is_err());
        grant.reserved_capacity = Hash64::default();
        grant.round.authorization = grant.authorization_id().unwrap();
        assert!(grant.validate(profile, slot.as_byte_slice()).is_err());
    }
}

crate::palw_native_resource_v1::native_struct!(DealerProfile; genesis, network, id, from_daa, max_active_slots);
crate::palw_native_resource_v1::native_struct!(DealerGrant; round, authority_anchor, reserved_capacity, exchange_from_blue, exchange_until_blue, holder_keys, channel_keys);
