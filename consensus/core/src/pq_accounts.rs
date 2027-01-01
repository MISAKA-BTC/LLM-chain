//! Canonical PQ account rows. One row stores both the full owner and its current
//! policy, so a branch delta cannot update a reverse index independently.
use crate::{Hash64, palw_kernel_route_v1::PalwKernelRouteStateV1, palw_state_v2::PalwDeltaEntryV2};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_hashes::blake2b_512_keyed;
pub use misaka_pq_auth::account::AccountPolicy;
use std::io::{Error, ErrorKind, Result};

pub mod wallet;
pub mod trust_anchor;
pub mod auth_limits;
pub mod pool;
pub mod native;
pub(crate) mod falcon;
mod history;
pub use history::{FreshPqHistory, check_falcon_history, check_fresh_falcon_restore, fresh_falcon_profile, has_authority_delta};
pub use misaka_pq_auth::evm::falcon512::Schedule as FalconSchedule;

pub use misaka_pq_auth::evm::{SpendContext, claimed_binding};

/// Maximum single PQ envelope after the fixed payload and one Borsh
/// length prefix. Producers still account for all transactions and ops.
pub fn call_limit() -> usize {
    use crate::evm::{EvmExecutionPayload, MAX_EVM_PAYLOAD_BYTES_PER_DAG_BLOCK};
    MAX_EVM_PAYLOAD_BYTES_PER_DAG_BLOCK - EvmExecutionPayload::default().payload_bytes().len() - 4
}

/// Compiled network rules. The fixed runtime code embeds its approved admin;
/// every permissible delegate has its own reviewed address and runtime hash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContractPin {
    pub address: [u8; 20],
    pub runtime_hash: [u8; 32],
    pub delegates: &'static [[u8; 20]],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LaunchRules {
    /// No implicit upgrade on historical V1 networks.
    pub falcon: Option<FalconSchedule>,
    pub activation_daa: u64,
    pub slh_verify_gas: std::num::NonZeroU64,
    pub contracts: &'static [ContractPin],
    /// Sorted internal addresses encumbered by legacy rights at migration,
    /// including rights held in reviewed contracts' own storage.
    pub legacy_reserved: &'static [[u8; 20]],
    /// Ordered, independently pre-enrolled SLH recovery keys committed by the network profile.
    pub recovery_roster: &'static [[u8; 64]],
    pub recovery_generation: u64,
}

impl LaunchRules {
    /// Reject malformed profiles before the first PQ block. Keep the contract
    /// checks aligned with kaspa_evm::pq_assets::reviewed_contracts. Actual
    /// runtime code and branch occupancy still require selected-state checks.
    pub fn validate_pins(&self) -> std::result::Result<(), &'static str> {
        use std::collections::BTreeSet;
        if self.falcon.is_some_and(|f| !f.valid(self.activation_daa)) {
            return Err("invalid Falcon registration and spending boundaries");
        }

        if !misaka_pq_auth::freeze::valid_roster(self.recovery_roster) || self.recovery_roster.contains(&[0; 64]) {
            return Err("PQ launch requires a fixed 3f+1 recovery roster with distinct nonzero SLH keys");
        }
        if self.legacy_reserved.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err("PQ legacy reservations must be unique and sorted");
        }
        let mut addresses = BTreeSet::new();
        for pin in self.contracts {
            if !addresses.insert(pin.address) || protocol_address(pin.address) {
                return Err("PQ contract pin duplicates an address or overlaps a protocol handler");
            }
            if self.legacy_reserved.binary_search(&pin.address).is_ok() {
                return Err("PQ contract pin overlaps a legacy reservation");
            }
            if pin.runtime_hash == [0; 32] || pin.runtime_hash == crate::evm::EVM_EMPTY_CODE_HASH.as_bytes() {
                return Err("PQ contract pin requires a nonempty runtime code hash");
            }
        }
        // Resolve forward references only after collecting every reviewed address.
        for pin in self.contracts {
            let mut delegates = BTreeSet::new();
            for &target in pin.delegates {
                if !addresses.contains(&target) || !delegates.insert(target) {
                    return Err("PQ delegates must be distinct reviewed contracts");
                }
            }
        }
        Ok(())
    }
}

/// Leased exact-block state for read-only execution. Its registry lives for
/// the whole call, including all gas-estimation probes.
pub struct SimulationState {
    pub state: crate::palw_native_resource_v1::NativeChainStateV1,
    pub rules: LaunchRules,
    pub genesis: Hash64,
}

const FREEZE_MAGIC: &[u8; 8] = b"LMCFRZ01";

/// Accepted-order native lifecycle carriers recognized by the launch profile.
pub fn is_authority_carrier(payload: &[u8]) -> bool {
    payload.starts_with(misaka_pq_auth::evm::falcon512::BIND) || payload.starts_with(FREEZE_MAGIC) || payload.starts_with(misaka_pq_auth::account::COMMAND_MAGIC)
}

/// Legacy command 2 can change policy immediately under a freeze. It
/// cannot stand in for the fixed profile's independent request and wait.
pub fn legacy_direct_recovery(payload: &[u8]) -> bool {
    payload.strip_prefix(misaka_pq_auth::account::COMMAND_MAGIC).and_then(|body| body.first()) == Some(&2)
}

/// Locate a structurally complete enrollment for batched vacancy lookups. The
/// state writer independently verifies the owner, both signatures and generation.
pub fn registration_address(network: Hash64, payload: &[u8]) -> Option<[u8; 20]> {
    use misaka_pq_auth::account::{COMMAND_MAGIC, KEY_PAIR_BYTES, SIGNATURE_PAIR_BYTES};
    let body = payload.strip_prefix(COMMAND_MAGIC)?;
    if body.len() != 66 + KEY_PAIR_BYTES + SIGNATURE_PAIR_BYTES || body[0] != 0 || body[65] > 1 {
        return None;
    }
    Some(internal_address(network, Hash64::from_slice(&body[1..65])))
}

const TABLE: u8 = 212;
pub(crate) const T12_RECEIPT: &[u8] = b"PQ/testnet-12/adoption/v1";
pub(crate) const FREEZE: &[u8] = b"PQ/emergency-freeze/mldsa87/v1";
pub(crate) const PREFIX: &[u8] = b"PQ/account/v1/";

#[derive(BorshSerialize, BorshDeserialize)]
struct Record {
    owner: Hash64,
    generation: u64,
    commitment: Hash64,
    require_both: bool,
}

fn encode(policy: AccountPolicy) -> Result<Vec<u8>> {
    borsh::to_vec(&Record {
        owner: policy.owner,
        generation: policy.generation,
        commitment: policy.key_commitment,
        require_both: policy.require_both_for_spend,
    })
}

pub fn internal_address(network: Hash64, owner: Hash64) -> [u8; 20] {
    let mut data = [0; 128];
    data[..64].copy_from_slice(network.as_byte_slice());
    data[64..].copy_from_slice(owner.as_byte_slice());
    let digest = blake2b_512_keyed(b"MISAKA/evm/account-index/v1", &data);
    let mut address = [0; 20];
    address.copy_from_slice(&digest.as_byte_slice()[..20]);
    address
}

/// The launch EVM uses Shanghai. Its nine standard precompiles, the MISAKA
/// protocol handlers and model facade namespace are never user accounts.
pub fn protocol_address(bytes: [u8; 20]) -> bool {
    use crate::evm::{EvmAddress, MISAKA_MLDSA_VERIFY_PRECOMPILE, MISAKA_WITHDRAW_PRECOMPILE,
        model_market::{MISAKA_MODEL_REGISTRY_PRECOMPILE, MISAKA_MODEL_AMM_PRECOMPILE,
            MISAKA_MODEL_POSITION_PRECOMPILE, MISAKA_MODEL_WRITER, is_facade_shaped}};
    let address = EvmAddress::from_bytes(bytes);
    bytes[..19] == [0; 19] && bytes[19] <= 9 || is_facade_shaped(&address)
        || [MISAKA_WITHDRAW_PRECOMPILE, MISAKA_MLDSA_VERIFY_PRECOMPILE, MISAKA_MODEL_REGISTRY_PRECOMPILE,
            MISAKA_MODEL_AMM_PRECOMPILE, MISAKA_MODEL_POSITION_PRECOMPILE, MISAKA_MODEL_WRITER].contains(&address)
}

fn key(address: [u8; 20]) -> Vec<u8> {
    [PREFIX, &address].concat()
}

fn invalid(reason: &'static str) -> Error {
    Error::new(ErrorKind::InvalidData, reason)
}

fn decode(network: Hash64, key: &[u8], raw: &[u8]) -> Result<AccountPolicy> {
    let record: Record = borsh::from_slice(raw)?;
    if key.strip_prefix(PREFIX) != Some(internal_address(network, record.owner).as_slice()) {
        return Err(invalid("PQ policy owner does not match its internal address"));
    }
    Ok(AccountPolicy {
        owner: record.owner,
        generation: record.generation,
        key_commitment: record.commitment,
        require_both_for_spend: record.require_both,
    })
}

/// Retained for historical verification. The v1 emergency authority can
/// only stop new uses of the normal scheme and has no unfreeze operation.
#[derive(BorshSerialize, BorshDeserialize)]
struct FreezeRecord {
    roster_generation: u64,
    signed_parent: Hash64,
    boundary: u64,
    decision: Hash64,
}

/// Network, fence ID, activation DAA, parent block and root, first child.
/// Fixed-width tuple is also the native snapshot scanner's wire layout.
pub(crate) type Adoption = (Hash64, Hash64, u64, Hash64, Hash64, Hash64);

fn adoption(network: Hash64, bytes: &[u8]) -> Result<Adoption> {
    let row: Adoption = borsh::from_slice(bytes)?;
    if row.0 != network || [row.0, row.1, row.3, row.4, row.5].contains(&Hash64::default())
        || row.3 == row.5 || matches!(row.2, 0 | u64::MAX)
    {
        return Err(invalid("malformed T12 PQ adoption"));
    }
    Ok(row)
}

/// Verify the original forward edge on both replay and rollback. Only the
/// authenticated pre-state has the parent root. Snapshot import must still
/// authenticate its own root and check the approved ID separately.
pub(crate) fn check_adoption(
    parent: &crate::palw_state_v2::PalwChainStateV2,
    delta: &crate::palw_state_v2::PalwStateDeltaV2,
) -> std::result::Result<(), crate::palw_state_v2::PalwStateV2Error> {
    if !has_authority_delta(delta) {
        return Ok(());
    }
    history::check_edge(parent, delta)
        .map_err(|_| crate::palw_state_v2::PalwStateV2Error::DeltaMismatch("PQ journal parent or freeze boundary"))?;
    let bad = crate::palw_state_v2::PalwStateV2Error::DeltaMismatch("PQ adoption edge");
    let mut rows = delta.entries.iter().filter_map(|e| match e {
        PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } if key == T12_RECEIPT => Some((old, new)),
        _ => None,
    });
    let Some((old, new)) = rows.next() else { return Ok(()) };
    let mut points = delta.entries.iter().filter_map(|e| match e {
        PalwDeltaEntryV2::LastPoint { old, new } => Some((old.as_ref(), new.as_ref())),
        _ => None,
    });
    let (Some((Some(prev), Some(next))), Some(route), Some(raw)) =
        (points.next(), parent.kernel_route_state_v1(), new.as_deref()) else { return Err(bad) };
    let Ok((_, _, at, block, root, child)) = adoption(Hash64::from_bytes(route.header.policy.network_domain), raw) else { return Err(bad) };
    if rows.next().is_some() || old.is_some() || points.next().is_some()
        || Some(prev) != parent.last_point() || *next != delta.point || prev.block != block
        || next.block != child || prev.daa_score >= at || next.daa_score < at || next.daa_score == u64::MAX
        || next.blue_score <= prev.blue_score || parent.state_root() != root
    {
        return Err(bad);
    }
    Ok(())
}

/// Only one of the two rows changes at a time. The unchanged counterpart
/// therefore authenticates the same forward edge on both replay and undo.
pub(crate) fn check_registry_delta(
    registry: &PalwKernelRouteStateV1,
    table: u8,
    key: &[u8],
    old: Option<&[u8]>,
    new: Option<&[u8]>,
) -> Result<()> {
    if table != TABLE {
        return Ok(());
    }
    let network = Hash64::from_bytes(registry.header.policy.network_domain);
    check_delta(network, table, key, old, new)?;
    if key.starts_with(falcon::PREFIX) {
        // Replaying a key installation must target the CURRENT normal
        // generation. A stale row may be retained but never newly installed.
        falcon::check_installation(registry, network, key, new.ok_or_else(|| invalid("missing Falcon key"))?)?;
    } else if let Some(address) = key.strip_prefix(PREFIX) {
        let address = address.try_into().map_err(|_| invalid("invalid PQ account slot"))?;
        let prior = old.map(|raw| decode(network, key, raw)).transpose()?;
        registry.checked_falcon_row(address, prior)?;
    }
    Ok(())
}

/// Validate a journal's forward transition, including while reverting it.
pub(crate) fn check_delta(network: Hash64, table: u8, key: &[u8], old: Option<&[u8]>, new: Option<&[u8]>) -> Result<()> {
    if table == TABLE && key.starts_with(falcon::PREFIX) {
        return falcon::check_delta(network,key,old,new);
    }
    if table == TABLE && key == T12_RECEIPT {
        if old.is_some() {
            return Err(invalid("immutable PQ adoption"));
        }
        adoption(network, new.ok_or_else(|| invalid("missing PQ adoption"))?)?;
        return Ok(());
    }
    if table == TABLE && key == FREEZE {
        if old.is_some() {
            return Err(invalid("PQ emergency freeze must be an immutable insertion"));
        }
        borsh::from_slice::<FreezeRecord>(new.ok_or_else(|| invalid("missing PQ freeze record"))?)?;
        return Ok(());
    }
    if table != TABLE || !key.starts_with(PREFIX) {
        return Ok(());
    }
    let next = decode(network, key, new.ok_or_else(|| invalid("PQ policy deletion"))?)?;
    let valid = match old {
        None => next.generation == 0,
        Some(raw) => {
            let prior = decode(network, key, raw)?;
            prior.owner == next.owner && prior.generation.checked_add(1) == Some(next.generation)
        }
    };
    if !valid {
        return Err(invalid("invalid PQ policy generation transition"));
    }
    Ok(())
}

impl PalwKernelRouteStateV1 {
    /// Branch-local read only. Never import a receipt from peer metadata
    /// or infer it from the current time, node settings or virtual tip.
    pub(crate) fn pq_t12_receipt(&self) -> Result<Option<Hash64>> {
        self.pq_t12_adoption().map(|row| row.map(|adoption| adoption.1))
    }

    pub(crate) fn pq_t12_adoption(&self) -> Result<Option<Adoption>> {
        self.aux.get(&(TABLE, T12_RECEIPT.to_vec()))
            .map(|raw| adoption(Hash64::from_bytes(self.header.policy.network_domain), raw)).transpose()
    }

    pub fn pq_normal_active(&self, daa: u64) -> Result<bool> {
        match self.aux.get(&(TABLE, FREEZE.to_vec())) {
            Some(raw) => Ok(daa < borsh::from_slice::<FreezeRecord>(raw)?.boundary),
            None => Ok(true),
        }
    }

    pub(crate) fn pq_authority_change(
        &self, profile: &LaunchRules, parent: Hash64, daa: u64, payload: &[u8],
        vacant: impl FnOnce([u8; 20]) -> Result<bool>,
    ) -> Result<PalwDeltaEntryV2> {
        if daa < profile.activation_daa {
            return Err(invalid("PQ authority profile is inactive"));
        }
        // Check the original typed shape before materializing votes or
        // entering the verifier. No V1 quota is imposed on prior formats.
        auth_limits::authority_static(payload)?;
        if payload.starts_with(FREEZE_MAGIC) {
            return self.pq_freeze_certificate(profile, parent, daa, payload);
        }
        if let Some(schedule) = profile.falcon && payload.starts_with(misaka_pq_auth::evm::falcon512::BIND) {
            return self.register_falcon(schedule, daa, payload);
        }
        self.pq_account_command(daa, payload, |address| {
            if profile.legacy_reserved.binary_search(&address).is_ok() || profile.contracts.iter().any(|pin| pin.address == address) {
                return Ok(false);
            }
            vacant(address)
        })
    }

    /// Compact certificate carried by an accepted lifecycle transaction.
    /// Signatures have their FIPS 205 size; no wire length is used to allocate.
    pub fn pq_freeze_certificate(
        &self, profile: &LaunchRules, parent: Hash64, daa: u64, payload: &[u8],
    ) -> Result<PalwDeltaEntryV2> {
        let (boundary, signatures) = payload.strip_prefix(FREEZE_MAGIC)
            .and_then(|bytes| bytes.split_first_chunk::<8>())
            .ok_or_else(|| invalid("missing PQ freeze boundary"))?;
        let rows = signatures.chunks_exact(1 + 29_792);
        if !rows.remainder().is_empty() || rows.len() > profile.recovery_roster.len() || rows.len() > 64 {
            return Err(invalid("invalid PQ freeze certificate size"));
        }
        let votes: Vec<_> = rows.map(|row| (row[0], &row[1..])).collect();
        self.pq_freeze_delta(profile, parent, daa, u64::from_be_bytes(*boundary), &votes)
    }

    /// The fixed roster comes exclusively from the consensus profile. The
    /// certificate carries seat indices and signatures, never authority keys.
    pub fn pq_freeze_delta(
        &self,
        profile: &LaunchRules,
        selected_parent: Hash64,
        daa: u64,
        boundary: u64,
        votes: &[(u8, &[u8])],
    ) -> Result<PalwDeltaEntryV2> {
        let authority = misaka_pq_auth::freeze::FreezeContext {
            network: Hash64::from_bytes(self.header.policy.network_domain),
            parent: selected_parent,
            generation: profile.recovery_generation,
            recovery_keys: profile.recovery_roster,
        };
        if daa < profile.activation_daa
            || self.aux.contains_key(&(TABLE, FREEZE.to_vec()))
            || !authority.authorizes_mldsa_freeze(daa, boundary, votes)
        {
            return Err(invalid("invalid or repeated PQ emergency freeze"));
        }
        let record = FreezeRecord {
            roster_generation: authority.generation,
            signed_parent: selected_parent,
            boundary,
            decision: authority.message(boundary).ok_or_else(|| invalid("invalid recovery roster"))?,
        };
        Ok(PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: FREEZE.to_vec(), old: None, new: Some(borsh::to_vec(&record)?) })
    }

    /// At migration, a reserved legacy right or contract may never be
    /// reinterpreted as an enrolled sender, even in an imported registry.
    pub(crate) fn check_t12_occupancy(&self, reserved: &[[u8; 20]], contracts: &[ContractPin]) -> Result<()> {
        for address in reserved.iter().copied().chain(contracts.iter().map(|pin| pin.address)) {
            if self.pq_address_bound(address)? {
                return Err(invalid("T12 owner collides with a frozen right or contract"));
            }
        }
        Ok(())
    }

    /// Reverse lookup for a recipient of a protected asset. Decode verifies the
    /// full owner against the internal address on the same branch.
    pub fn pq_address_bound(&self, address: [u8; 20]) -> Result<bool> {
        let k = (TABLE, key(address));
        let Some(raw) = self.aux.get(&k) else { return Ok(false) };
        decode(Hash64::from_bytes(self.header.policy.network_domain), &k.1, raw)?;
        Ok(true)
    }

    /// A truncated-address collision never confers control over the occupant.
    pub fn pq_account(&self, owner: Hash64, address: [u8; 20]) -> Result<Option<AccountPolicy>> {
        let network = Hash64::from_bytes(self.header.policy.network_domain);
        if internal_address(network, owner) != address {
            return Ok(None);
        }
        let k = (TABLE, key(address));
        self.aux.get(&k).map(|raw| decode(network, &k.1, raw)).transpose().map(|p| p.filter(|p| p.owner == owner))
    }

    /// Include freezes, receipts and unknown versions. An absent launch
    /// cannot establish the meaning of any of these rows.
    #[cfg(feature = "private-integration-config")]
    pub(crate) fn has_pq_authority_rows(&self) -> bool {
        self.aux.range((TABLE, b"PQ/".to_vec())..).next().is_some_and(|((table, k), _)| *table == TABLE && k.starts_with(b"PQ/"))
    }

    /// A fresh network card cannot inherit enrollments or a T12 migration.
    /// Only the registered PQ namespaces belong to this first-launch contract.
    pub(crate) fn check_fresh_registry(&self, profile: &LaunchRules, daa: u64) -> Result<()> {
        self.check_fresh_accounts(profile, daa)?;
        self.check_first_falcon_registry(profile, daa)
    }

    pub(crate) fn check_fresh_native_registry(&self, profile: &LaunchRules, daa: u64) -> Result<()> {
        if profile.falcon.is_some() || self.has_falcon_rows() {
            return Err(invalid("unexpected Falcon authority in native PQ registry"));
        }
        self.check_fresh_accounts(profile, daa)?;
        self.check_occupancy_and_freeze(profile, daa)
    }

    fn check_fresh_accounts(&self, profile: &LaunchRules, daa: u64) -> Result<()> {
        profile.validate_pins().map_err(invalid)?;
        let domain = Hash64::from_bytes(self.header.policy.network_domain);
        for ((table, k), raw) in self.aux.range((TABLE, b"PQ/".to_vec())..) {
            if *table != TABLE || !k.starts_with(b"PQ/") {
                break;
            }
            if daa < profile.activation_daa {
                return Err(invalid("premature authority at fresh PQ launch"));
            }
            if k.starts_with(PREFIX) {
                let account = decode(domain, k, raw)?;
                let address = internal_address(domain, account.owner);
                if protocol_address(address) || address == crate::evm::WMISAKA_ADDRESS.as_bytes() {
                    return Err(invalid("PQ account occupies a protocol address"));
                }
            } else if !k.starts_with(falcon::PREFIX) && k != FREEZE {
                return Err(invalid("unexpected PQ receipt or row version at fresh launch"));
            }
        }
        Ok(())
    }

    /// Additional profile checks for an authenticated first-launch Falcon
    /// snapshot. Historical serializers do not know the accepted schedule.
    pub(crate) fn check_first_falcon_registry(&self, profile: &LaunchRules, daa: u64) -> Result<()> {
        let schedule = profile.falcon.ok_or_else(|| invalid("missing first Falcon schedule"))?;
        if !schedule.valid(profile.activation_daa) {
            return Err(invalid("invalid first Falcon schedule"));
        }
        self.check_falcon_rows(Some((daa, schedule)))?;
        self.check_occupancy_and_freeze(profile, daa)
    }

    fn check_occupancy_and_freeze(&self, profile: &LaunchRules, daa: u64) -> Result<()> {
        if daa >= profile.activation_daa {
            self.check_t12_occupancy(profile.legacy_reserved, profile.contracts)?;
        }
        if let Some(raw) = self.aux.get(&(TABLE, FREEZE.to_vec())) {
            let record: FreezeRecord = borsh::from_slice(raw)?;
            let authority = misaka_pq_auth::freeze::FreezeContext {
                network: Hash64::from_bytes(self.header.policy.network_domain),
                parent: record.signed_parent,
                generation: profile.recovery_generation,
                recovery_keys: profile.recovery_roster,
            };
            // A freeze can already be in effect at restore time. Its
            // boundary had to be in the future at issuance, not at restore.
            if daa < profile.activation_daa
                || record.roster_generation != authority.generation
                || record.signed_parent == Hash64::default()
                || record.boundary <= profile.activation_daa
                // A freeze no later than the first permitted registration
                // leaves no possible installation window, even for stale keys.
                || (profile.falcon.is_some_and(|s| record.boundary <= s.register_from) && self.has_falcon_rows())
                || authority.message(record.boundary) != Some(record.decision)
            {
                return Err(invalid("restored freeze differs from the recovery profile"));
            }
        }
        Ok(())
    }

    pub(crate) fn check_pq_accounts(&self) -> Result<()> {
        self.pq_normal_active(0)?;
        self.pq_t12_receipt()?;
        self.check_falcon_rows(None)?;
        let network = Hash64::from_bytes(self.header.policy.network_domain);
        for ((table, key), value) in self.aux.range((TABLE, PREFIX.to_vec())..) {
            if *table != TABLE || !key.starts_with(PREFIX) {
                break;
            }
            decode(network, key, value)?;
        }
        Ok(())
    }

    /// Decode the complete account command from an accepted native carrier.
    /// Key and witness sizes are fixed by the v1 suite. No trailing bytes or
    /// wire-supplied key lengths are permitted.
    pub fn pq_account_command(
        &self,
        daa: u64,
        payload: &[u8],
        vacant: impl FnOnce([u8; 20]) -> Result<bool>,
    ) -> Result<PalwDeltaEntryV2> {
        use misaka_pq_auth::account::{COMMAND_MAGIC, KEY_PAIR_BYTES as KEY_PAIR, SIGNATURE_PAIR_BYTES as SIGNATURE_PAIR};
        let body = payload.strip_prefix(COMMAND_MAGIC).ok_or_else(|| invalid("unknown PQ command format"))?;
        let (&op, rest) = body.split_first().ok_or_else(|| invalid("missing PQ command tag"))?;
        let (owner, rest) = rest.split_first_chunk::<64>().ok_or_else(|| invalid("missing PQ owner"))?;
        let (&flag, rest) = rest.split_first().ok_or_else(|| invalid("missing PQ policy flag"))?;
        if flag > 1 {
            return Err(invalid("invalid PQ policy flag"));
        }
        let owner = Hash64::from_bytes(*owner);
        let (keys, rest) = rest.split_at_checked(KEY_PAIR).ok_or_else(|| invalid("short PQ public keys"))?;
        let normal_active = self.pq_normal_active(daa)?;
        if op == 2 {
            if normal_active || rest.len() != 29792 + KEY_PAIR + SIGNATURE_PAIR {
                return Err(invalid("PQ recovery is unavailable or incorrectly sized"));
            }
            let (authorization, rest) = rest.split_at(29792);
            let (new_keys, possession) = rest.split_at(KEY_PAIR);
            let network = Hash64::from_bytes(self.header.policy.network_domain);
            let address = internal_address(network, owner);
            let prior = self.pq_account(owner, address)?.ok_or_else(|| invalid("no pre-enrolled PQ recovery key"))?;
            if prior.require_both_for_spend != (flag == 1) {
                return Err(invalid("emergency recovery cannot change the spend policy"));
            }
            let next = prior
                .recover(network, keys, authorization, new_keys, possession)
                .ok_or_else(|| invalid("invalid PQ recovery authorization or possession"))?;
            return self.replace_pq_policy(address, prior, next);
        }
        if !normal_active {
            return Err(invalid("normal PQ enrollment and rotation are frozen"));
        }
        let (signatures, rest) = rest.split_at_checked(SIGNATURE_PAIR).ok_or_else(|| invalid("short PQ authorization"))?;
        match op {
            0 if rest.is_empty() => self.enroll_pq_account(owner, keys, signatures, flag == 1, vacant),
            1 if rest.len() == KEY_PAIR + SIGNATURE_PAIR => {
                let (next_keys, possession) = rest.split_at(KEY_PAIR);
                self.rotate_pq_account(owner, keys, signatures, next_keys, possession, flag == 1)
            }
            _ => Err(invalid("invalid PQ command operation or payload length")),
        }
    }

    /// The caller checks the launch fence and supplies a selected-branch
    /// vacancy lookup covering balances, code, legacy obligations and protocol
    /// addresses. Fail closed if that lookup has no authoritative result.
    fn enroll_pq_account(
        &self,
        owner: Hash64,
        keys: &[u8],
        signatures: &[u8],
        require_both: bool,
        vacant: impl FnOnce([u8; 20]) -> Result<bool>,
    ) -> Result<PalwDeltaEntryV2> {
        let network = Hash64::from_bytes(self.header.policy.network_domain);
        let address = internal_address(network, owner);
        let key = key(address);
        if protocol_address(address) || address == crate::evm::WMISAKA_ADDRESS.as_bytes()
            || self.aux.contains_key(&(TABLE, key.clone())) || !vacant(address)? {
            return Err(invalid("PQ internal address already occupied or reserved"));
        }
        self.checked_falcon_row(address, None)?;
        let policy = AccountPolicy::enroll(network, owner, None, keys, signatures, require_both)
            .ok_or_else(|| invalid("invalid PQ enrollment"))?;
        Ok(PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old: None, new: Some(encode(policy)?) })
    }

    fn rotate_pq_account(
        &self,
        owner: Hash64,
        old_keys: &[u8],
        authorization: &[u8],
        new_keys: &[u8],
        possession: &[u8],
        require_both: bool,
    ) -> Result<PalwDeltaEntryV2> {
        let network = Hash64::from_bytes(self.header.policy.network_domain);
        let address = internal_address(network, owner);
        let previous = self.pq_account(owner, address)?.ok_or_else(|| invalid("missing PQ owner binding"))?;
        let next = previous
            .rotate(network, old_keys, authorization, new_keys, possession, require_both)
            .ok_or_else(|| invalid("invalid PQ key rotation"))?;
        self.replace_pq_policy(address, previous, next)
    }

    fn replace_pq_policy(&self, address: [u8; 20], previous: AccountPolicy, next: AccountPolicy) -> Result<PalwDeltaEntryV2> {
        // Advancing the policy must not bring a future registration to life.
        self.checked_falcon_row(address, Some(previous))?;
        Ok(PalwDeltaEntryV2::KernelRouteRow {
            table: TABLE,
            key: key(address),
            old: Some(encode(previous)?),
            new: Some(encode(next)?),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
    use misaka_palw_kernel::rows::LedgerScalarsV1;

    #[test]
    fn launch_pins_check_roster_reservations_and_all_delegate_targets_at_startup() {
        const EMPTY: [u8; 32] = crate::evm::EVM_EMPTY_CODE_HASH.as_bytes();
        const TARGET: ContractPin = ContractPin { address: [12; 20], runtime_hash: [1; 32], delegates: &[] };
        const PROXY: ContractPin = ContractPin { address: [13; 20], runtime_hash: [2; 32], delegates: &[TARGET.address] };
        let profile = LaunchRules {
            falcon: None,
            activation_daa: 50,
            slh_verify_gas: 100u64.try_into().unwrap(),
            contracts: &[PROXY, TARGET],
            legacy_reserved: &[[10; 20], [11; 20]],
            recovery_roster: &[[1; 64], [2; 64], [3; 64], [4; 64]],
            recovery_generation: 1,
        };
        assert_eq!(profile.validate_pins(), Ok(()));
        assert_eq!(LaunchRules { contracts: &[], ..profile }.validate_pins(), Ok(()));
        for invalid in [
            LaunchRules { recovery_roster: &[[0; 64], [2; 64], [3; 64], [4; 64]], ..profile },
            LaunchRules { recovery_roster: &[[1; 64], [1; 64], [3; 64], [4; 64]], ..profile },
            LaunchRules { recovery_roster: &[[1; 64], [2; 64], [3; 64]], ..profile },
            LaunchRules { legacy_reserved: &[[11; 20], [10; 20]], ..profile },
            LaunchRules { legacy_reserved: &[[10; 20], [10; 20]], ..profile },
            LaunchRules { legacy_reserved: &[TARGET.address], ..profile },
            LaunchRules { contracts: &[TARGET, TARGET], ..profile },
            LaunchRules { contracts: &[PROXY], ..profile },
            LaunchRules { contracts: &[TARGET, ContractPin { delegates: &[TARGET.address, TARGET.address], ..PROXY }], ..profile },
            LaunchRules { contracts: &[ContractPin { address: [0; 20], ..TARGET }], ..profile },
            LaunchRules { contracts: &[ContractPin { runtime_hash: [0; 32], ..TARGET }], ..profile },
            LaunchRules { contracts: &[ContractPin { runtime_hash: EMPTY, ..TARGET }], ..profile },
        ] {
            assert!(invalid.validate_pins().is_err(), "accepted invalid launch profile {invalid:?}");
        }
    }

    #[test]
    fn snapshot_scans_only_exact_account_and_freeze_rows() {
        use crate::palw_native_resource_v1::NativeWireReaderV1;
        let accepts = |key: &[u8], bytes: &[u8]| {
            let mut frame = NativeWireReaderV1::new(bytes, bytes.len() as u64);
            crate::palw_state_v2::qf1_terminal_court::scan_row(key, &mut frame).is_ok() && frame.remaining() == 0
        };
        let owner = Hash64::from_u64_word(1);
        let commitment = Hash64::from_u64_word(2);
        let key = [PREFIX, &internal_address(commitment, owner)].concat();
        let mut account = borsh::to_vec(&Record { owner, generation: 1, commitment, require_both: true }).unwrap();
        let freeze = borsh::to_vec(&FreezeRecord { roster_generation: 1, signed_parent: owner, boundary: 42, decision: commitment }).unwrap();
        let raw = borsh::to_vec(&(owner, commitment, 42u64, owner, commitment, commitment)).unwrap();
        assert!(check_delta(owner, TABLE, T12_RECEIPT, None, Some(&raw)).is_ok());
        assert!(check_delta(commitment, TABLE, T12_RECEIPT, None, Some(&raw)).is_err());
        assert!(check_delta(owner, TABLE, T12_RECEIPT, Some(&raw), Some(&raw)).is_err());
        assert!(check_delta(owner, TABLE, T12_RECEIPT, None, None).is_err());
        for (k, row) in [(key.as_slice(), &account), (FREEZE, &freeze), (T12_RECEIPT, &raw)] {
            assert!(accepts(k, row));
            assert!(!accepts(&k[..k.len() - 1], row));
            assert!(!accepts(&[k, &[0]].concat(), row));
            assert!(!accepts(k, &row[..row.len() - 1]));
            assert!(!accepts(k, &[row.as_slice(), &[0]].concat()));
        }
        *account.last_mut().unwrap() = 2;
        assert!(!accepts(&key, &account));
    }

    #[test]
    fn freeze_applies_at_boundary_and_rejects_replacement() {
        let network = Hash64::from_u64_word(1);
        let parent = Hash64::from_u64_word(2);
        let policy = palw_kernel_route_policy_v1(network, parent);
        let mut route = PalwKernelRouteStateV1::new(policy, None, LedgerScalarsV1::default());
        let record = FreezeRecord { roster_generation: 1, signed_parent: parent, boundary: 42, decision: network };
        let raw = borsh::to_vec(&record).unwrap();
        assert!(route.pq_normal_active(42).unwrap());
        assert!(check_delta(network, TABLE, FREEZE, None, Some(&raw)).is_ok());
        assert!(check_delta(network, TABLE, FREEZE, Some(&raw), Some(&raw)).is_err());
        route.aux.insert((TABLE, FREEZE.to_vec()), raw);
        assert!(route.pq_normal_active(41).unwrap());
        assert!(!route.pq_normal_active(42).unwrap());
        let restored: PalwKernelRouteStateV1 = borsh::from_slice(&borsh::to_vec(&route).unwrap()).unwrap();
        assert!(!restored.pq_normal_active(43).unwrap());
    }

    #[test]
    fn native_restore_binds_retained_freeze_and_rejects_foreign_authority_rows() {
        let h = Hash64::from_u64_word;
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, LedgerScalarsV1::default());
        let profile = LaunchRules {
            falcon: None,
            activation_daa: 10,
            slh_verify_gas: std::num::NonZeroU64::MAX,
            contracts: &[],
            legacy_reserved: &[],
            recovery_generation: 5,
            recovery_roster: &[[1; 64], [2; 64], [3; 64], [4; 64]],
        };
        let authority = misaka_pq_auth::freeze::FreezeContext {
            network: h(1),
            parent: h(9),
            generation: profile.recovery_generation,
            recovery_keys: profile.recovery_roster,
        };
        let freeze = |boundary| FreezeRecord {
            roster_generation: authority.generation,
            signed_parent: authority.parent,
            boundary,
            decision: authority.message(boundary).unwrap(),
        };
        let store = |route: &mut PalwKernelRouteStateV1, record: FreezeRecord| {
            route.aux.insert((TABLE, FREEZE.to_vec()), borsh::to_vec(&record).unwrap());
        };
        store(&mut route, freeze(20));
        for daa in [10, 19, 20, 21] {
            route.check_fresh_native_registry(&profile, daa).unwrap();
        }
        assert!(route.check_fresh_native_registry(&profile, 9).is_err());
        assert!(route.check_first_falcon_registry(&profile, 21).is_err());
        let owner = h(2);
        let address = internal_address(h(1), owner);
        let account = AccountPolicy { owner, generation: 0, key_commitment: h(3), require_both_for_spend: true };
        route.aux.insert((TABLE, key(address)), encode(account).unwrap());
        static RESERVED: std::sync::OnceLock<[[u8; 20]; 1]> = std::sync::OnceLock::new();
        let reserved = LaunchRules { legacy_reserved: RESERVED.get_or_init(|| [address]), ..profile };
        assert!(route.check_fresh_native_registry(&reserved, 21).is_err());
        route.check_fresh_native_registry(&profile, 21).unwrap();
        let foreign = LaunchRules { recovery_roster: &[[1; 64], [2; 64], [3; 64], [5; 64]], ..profile };
        assert!(route.check_fresh_native_registry(&foreign, 21).is_err());
        for invalid in [
            freeze(10),
            FreezeRecord { roster_generation: 6, ..freeze(20) },
            FreezeRecord { signed_parent: h(10), ..freeze(20) },
            FreezeRecord { decision: h(11), ..freeze(20) },
        ] {
            store(&mut route, invalid);
            assert!(route.check_fresh_native_registry(&profile, 21).is_err());
        }
        store(&mut route, freeze(20));
        for k in [T12_RECEIPT, falcon::PREFIX, b"PQ/unknown"] {
            route.aux.insert((TABLE, k.to_vec()), vec![0]);
            assert!(route.check_fresh_native_registry(&profile, 21).is_err());
            route.aux.remove(&(TABLE, k.to_vec()));
        }
        route.check_fresh_native_registry(&profile, 21).unwrap();
    }

    #[test]
    fn t12_restored_registry_binds_the_original_schedule_and_recovery_roster() {
        let h = Hash64::from_u64_word;
        let owner = h(2);
        let policy = palw_kernel_route_policy_v1(h(1), owner);
        let network = Hash64::from_bytes(policy.network_domain);
        let address = internal_address(network, owner);
        let mut route = PalwKernelRouteStateV1::new(policy, None, LedgerScalarsV1::default());
        let account = AccountPolicy { owner, generation: 0, key_commitment: h(3), require_both_for_spend: false };
        let schedule = FalconSchedule { genesis: h(1), generation: 7, suite: 42, register_from: 12, spend_from: 15 };
        let profile = LaunchRules {
            falcon: Some(schedule), activation_daa: 10, slh_verify_gas: 100.try_into().unwrap(),
            contracts: &[], legacy_reserved: &[], recovery_generation: 5,
            recovery_roster: &[[1; 64], [2; 64], [3; 64], [4; 64]],
        };
        profile.validate_pins().unwrap();
        route.aux.insert((TABLE, key(address)), encode(account).unwrap());
        assert!(route.check_first_falcon_registry(&profile, 11).is_ok());
        let k = [falcon::PREFIX, address.as_slice()].concat();
        let binding: falcon::Row = ((owner, 0, schedule.generation, schedule.suite), (0, h(4)));
        route.aux.insert((TABLE, k), borsh::to_vec(&binding).unwrap());
        let mut restored: PalwKernelRouteStateV1 = borsh::from_slice(&borsh::to_vec(&route).unwrap()).unwrap();
        assert!(restored.check_first_falcon_registry(&profile, 11).is_err());
        assert!(restored.check_first_falcon_registry(&profile, 12).is_ok());
        for foreign in [FalconSchedule { generation: 8, ..schedule }, FalconSchedule { suite: 43, ..schedule }] {
            assert!(restored.check_first_falcon_registry(&LaunchRules { falcon: Some(foreign), ..profile }, 15).is_err());
        }
        // A stale key remains readable after rotation but cannot authorize the new generation.
        let rotated = AccountPolicy { generation: 1, key_commitment: h(5), ..account };
        restored.aux.insert((TABLE, key(address)), encode(rotated).unwrap());
        assert!(restored.check_first_falcon_registry(&profile, 15).is_ok());
        assert_eq!(restored.evm_binding(owner, address, Some(schedule)).unwrap(), Some((rotated, None)));
        let authority = misaka_pq_auth::freeze::FreezeContext {
            network, parent: h(9), generation: profile.recovery_generation, recovery_keys: profile.recovery_roster,
        };
        let mut record = FreezeRecord {
            roster_generation: authority.generation, signed_parent: authority.parent, boundary: 20,
            decision: authority.message(20).unwrap(),
        };
        restored.aux.insert((TABLE, FREEZE.to_vec()), borsh::to_vec(&record).unwrap());
        for daa in [19, 20, 21] {
            assert!(restored.check_first_falcon_registry(&profile, daa).is_ok());
            assert_eq!(restored.pq_normal_active(daa).unwrap(), daa < 20);
        }
        let other = LaunchRules { recovery_roster: &[[1; 64], [2; 64], [3; 64], [5; 64]], ..profile };
        assert!(restored.check_first_falcon_registry(&other, 21).is_err());
        record.boundary += 1;
        restored.aux.insert((TABLE, FREEZE.to_vec()), borsh::to_vec(&record).unwrap());
        assert!(restored.check_first_falcon_registry(&profile, 21).is_err());
        // A valid certificate that closes registration before the first
        // admissible installation cannot coexist even with a retired key.
        record.boundary = schedule.register_from;
        record.decision = authority.message(record.boundary).unwrap();
        restored.aux.insert((TABLE, FREEZE.to_vec()), borsh::to_vec(&record).unwrap());
        assert!(restored.check_first_falcon_registry(&profile, 21).is_err());
        restored.aux.remove(&(TABLE, [falcon::PREFIX, address.as_slice()].concat()));
        restored.check_first_falcon_registry(&profile, 21).unwrap();
    }

    #[test]
    fn selected_branch_binding_survives_restore_and_rejects_occupied_slots() {
        let network = Hash64::from_u64_word(1);
        let owner = Hash64::from_u64_word(2);
        let policy = palw_kernel_route_policy_v1(network, owner);
        let network = Hash64::from_bytes(policy.network_domain);
        let mut route = PalwKernelRouteStateV1::new(policy, None, LedgerScalarsV1::default());
        let address = internal_address(network, owner);
        let row = AccountPolicy { owner, generation: 0, key_commitment: network, require_both_for_spend: true };
        let raw = encode(row).unwrap();
        let key = key(address);
        assert!(check_delta(network, TABLE, &key, None, Some(&raw)).is_ok());
        assert!(check_delta(network, TABLE, &key, Some(&raw), Some(&raw)).is_err());
        let successor = encode(AccountPolicy { generation: 1, ..row }).unwrap();
        assert!(check_delta(network, TABLE, &key, Some(&raw), Some(&successor)).is_ok());
        assert!(check_delta(network, TABLE, &key, Some(&raw), None).is_err());
        route.aux.insert((TABLE, key.clone()), raw.clone());
        assert!(route.enroll_pq_account(owner, &[], &[], false, |_| panic!("occupied address")).is_err());
        let restored: PalwKernelRouteStateV1 = borsh::from_slice(&borsh::to_vec(&route).unwrap()).unwrap();
        let served = PalwKernelRouteStateV1::from_served_rows_v1(
            &borsh::to_vec(&route.header).unwrap(),
            route.rows.iter().chain(&route.aux).map(|((table, key), value)| (*table, key.clone(), value.clone())),
            &route.ledger_root(),
            &route.aux_root(),
        )
        .unwrap();
        assert_eq!(served.pq_account(owner, address).unwrap(), Some(row));
        assert!(served.check_t12_occupancy(&[[9; 20]], &[]).is_ok());
        assert!(served.check_t12_occupancy(&[address], &[]).is_err());
        let contract = ContractPin { address, runtime_hash: [1; 32], delegates: &[] };
        assert!(served.check_t12_occupancy(&[], &[contract]).is_err());
        assert_eq!(restored.aux_root(), route.aux_root());
        assert_eq!(restored.pq_account(owner, address).unwrap(), Some(row));
        assert!(restored.pq_account(network, address).unwrap().is_none());
        route.aux.insert((TABLE, key), encode(AccountPolicy { owner: network, ..row }).unwrap());
        assert!(borsh::from_slice::<PalwKernelRouteStateV1>(&borsh::to_vec(&route).unwrap()).is_err());
    }
}
