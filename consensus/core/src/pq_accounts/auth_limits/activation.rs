//! RFC 0001 §11.7.2 is adopted, not activated. No operator flag, public
//! network name, Falcon registration or current tip selects a new table.
use super::F003_TX_MAX;
use crate::{
    Hash64,
    config::params::Params,
    evm::{F003_VERIFY_GAS, MAX_EVM_ACCEPTED_GAS_PER_CHAIN_BLOCK},
    network::NetworkId,
};
use kaspa_hashes::Hash;

#[derive(Clone, Copy, Debug)]
struct Release {
    network: NetworkId,
    genesis: Hash64,
    params: Hash,
    from_daa: u64,
    version: u16,
}
// Scope is the whole source block (native + system + EVM), not an
// individually switchable lane. Only an approved contract can add a row.
const RELEASES: &[Release] = &[];

fn legacy_capacity(gas: u64) -> Result<(), &'static str> {
    if gas / F003_VERIFY_GAS > F003_TX_MAX.checks {
        return Err("legacy EVM gas permits more than eight internal verifications");
    }
    if gas >= F003_VERIFY_GAS {
        return Err("legacy F003 has no proven bound for failed call bytes or nested checks");
    }
    Ok(())
}

pub fn scheduled(params: &Params) -> Result<Option<u64>, &'static str> {
    let mut rows = RELEASES.iter().filter(|r| r.network == params.net && r.genesis == params.genesis.hash);
    let Some(row) = rows.next() else { return Ok(None) };
    if rows.next().is_some()
        || row.version != 1
        || row.params != params.consensus_params_id()
        || params.evm_activation_daa_score > row.from_daa
        || crate::pq_accounts::fresh_falcon_profile(params).is_none_or(|p| p.activation_daa > row.from_daa)
    {
        return Err("AUTH_LIMITS_V1 requires one approved fresh network, genesis, parameters and boundary");
    }
    legacy_capacity(MAX_EVM_ACCEPTED_GAS_PER_CHAIN_BLOCK)?;
    Ok(Some(row.from_daa))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_never_reinterprets_wide_legacy_f003_as_zero() {
        assert!(legacy_capacity(F003_VERIFY_GAS - 1).is_ok());
        assert!(legacy_capacity(F003_VERIFY_GAS).is_err());
        assert!(legacy_capacity(MAX_EVM_ACCEPTED_GAS_PER_CHAIN_BLOCK).is_err());
        assert_eq!(scheduled(&crate::config::params::MAINNET_PARAMS), Ok(None));
    }
}
