//! Public-only enrollment, rotation and backup checks. No authority to
//! recover, sign or submit is conveyed by a public match or a candidate.
use super::{Authority, Hash64, LaunchRules, Snapshot};
use misaka_pq_auth::account::{AccountPolicy, KEY_PAIR_BYTES};

/// Immutable public facts from a wallet account checkpoint. Not a live
/// selection, a spending capability, or an independent recovery grant.
/// EVM-specific bindings are not part of the native recovery permission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SavedRegistration {
    pub genesis: Hash64,
    pub network: Hash64,
    pub block: Hash64,
    pub root: Hash64,
    pub daa: u64,
    pub account: AccountPolicy,
}

impl SavedRegistration {
    pub fn historical(genesis: Hash64, root: Hash64, row: &Snapshot) -> Result<Self, &'static str> {
        let authority = row.account.ok_or("registration unavailable")?;
        if [genesis, root, row.network, row.selected, row.owner, authority.key_commitment].contains(&Hash64::default())
            || !row.normal_active
            || row.address.as_bytes() != super::internal_address(row.network, row.owner)
        {
            return Err("invalid or inactive registration checkpoint");
        }
        Ok(Self { genesis, network: row.network, block: row.selected, root, daa: row.daa, account: policy(row.owner, authority) })
    }
}

fn policy(owner: Hash64, row: Authority) -> AccountPolicy {
    AccountPolicy { owner, generation: row.generation, key_commitment: row.key_commitment, require_both_for_spend: row.dual_required }
}

/// A retained public pair must be checked against the exact generation.
/// None denotes an observed vacant account, never unavailable history.
pub fn backup(
    owner: Hash64,
    committed: Option<Authority>,
    selected: Option<Authority>,
    keys: &[u8],
) -> Result<Option<bool>, &'static str> {
    if committed != selected {
        return Err("changed account authority");
    }
    selected_backup(owner, selected, keys)
}

/// Compare only a selected post-state. This weaker observation never
/// establishes the authority committed by the selected header.
pub fn selected_backup(owner: Hash64, selected: Option<Authority>, keys: &[u8]) -> Result<Option<bool>, &'static str> {
    if owner == Hash64::default() || keys.len() != KEY_PAIR_BYTES || selected.is_some_and(|a| a.key_commitment == Hash64::default()) {
        return Err("invalid public pair or account");
    }
    Ok(selected.map(|row| policy(owner, row).matches_keys(keys)))
}

/// A read-only projection of LMCAUTH1. The caller pins the snapshot, not
/// just a generation number. The normal dual authorization, successor
/// possession and carrier checks are still required at admission.
pub fn candidate(current: &Snapshot, profile: &LaunchRules, keys: &[u8], dual: bool) -> Result<(Authority, Hash64), &'static str> {
    current.check(current.selected, current.daa, current.network, current.owner, profile)?;
    if current.network == Hash64::default()
        || current.owner == Hash64::default()
        || current.selected == Hash64::default()
        || !current.normal_active
        || (current.account.is_none() && !current.enrollment_vacant(profile))
        || current.account.is_some_and(|a| a.key_commitment == Hash64::default())
    {
        return Err("ordinary registration or rotation unavailable");
    }
    let prior = current.account.map(|row| policy(current.owner, row));
    let (next, digest) = AccountPolicy::prepare(current.network, current.owner, prior.as_ref(), keys, dual)
        .ok_or("invalid ordinary public key pair or generation")?;
    Ok((
        Authority {
            generation: next.generation,
            key_commitment: next.key_commitment,
            dual_required: next.require_both_for_spend,
            falcon: None,
        },
        digest,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        evm::{EvmAddress, EvmU256},
        pq_accounts::internal_address,
    };
    use kaspa_hashes::blake2b_512_address_payload;

    #[test]
    fn public_enrollment_and_backup_follow_only_the_observed_generation() {
        let h = Hash64::from_u64_word;
        let keys = [7; KEY_PAIR_BYTES];
        let owner = blake2b_512_address_payload(&keys[..2592]);
        let network = h(1);
        let mut read = Snapshot {
            selected: h(2),
            daa: 10,
            network,
            owner,
            address: EvmAddress::from_bytes(internal_address(network, owner)),
            normal_active: true,
            account: None,
            evm_exists: false,
            balance: EvmU256::ZERO,
            nonce: 0,
            deposit_locked: false,
            position_or_settlement: false,
        };
        let rules = LaunchRules {
            activation_daa: 1,
            falcon: None,
            slh_verify_gas: 1u64.try_into().unwrap(),
            contracts: &[],
            legacy_reserved: &[],
            recovery_roster: &[[1; 64], [2; 64], [3; 64], [4; 64]],
            recovery_generation: 1,
        };
        assert_eq!(backup(owner, None, None, &keys), Ok(None));
        read.deposit_locked = true;
        assert!(candidate(&read, &rules, &keys, true).is_err());
        read.deposit_locked = false;
        let (registered, digest) = candidate(&read, &rules, &keys, true).unwrap();
        assert_eq!(registered.generation, 0);
        assert_eq!(AccountPolicy::prepare(network, owner, None, &keys, true).unwrap().1, digest);
        read.account = Some(registered);
        assert_eq!(backup(owner, read.account, read.account, &keys), Ok(Some(true)));
        let replacement = [8; KEY_PAIR_BYTES];
        let (next, _) = candidate(&read, &rules, &replacement, true).unwrap();
        assert_eq!(next.generation, 1);
        assert!(backup(owner, read.account, Some(next), &keys).is_err());
        assert!(backup(owner, read.account, Some(Authority { generation: 1, ..registered }), &keys).is_err());
        assert_eq!(selected_backup(owner, Some(next), &replacement), Ok(Some(true)));
        assert_eq!(backup(owner, Some(next), Some(next), &keys), Ok(Some(false)));
        read.normal_active = false;
        assert!(candidate(&read, &rules, &replacement, true).is_err());
        // Backup comparisons survive a freeze without authorizing a new command.
        assert_eq!(backup(owner, read.account, read.account, &keys), Ok(Some(true)));
    }
}
