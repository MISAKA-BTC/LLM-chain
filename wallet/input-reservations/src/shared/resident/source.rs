//! A continuation owner must know its exact input before the final payer
//! binding exists. The first hold is permanent. The final grant still binds
//! the complete original group and consumes its ordinary action and slot.
use super::*;
use kaspa_consensus_core::tx::TransactionOutpoint;

fn digest(raw: &[u8]) -> Hash64 {
    Hash64::from_bytes(*blake2b_simd::blake2b(raw).as_array())
}

impl Membership {
    pub fn source_slot(genesis: Hash64, policy: Hash64, index: usize) -> io::Result<Hash64> {
        let index = u64::try_from(index).map_err(|_| invalid())?;
        Ok(digest(&borsh::to_vec(&(b"MISAKA/resident-source-slot/v1", genesis, policy, index))?))
    }

    pub fn source_hold(
        genesis: Hash64,
        policy: Hash64,
        index: usize,
        pin: (Hash64, TransactionOutpoint, u64),
    ) -> io::Result<RequiredHold> {
        if pin.2 == 0 || [pin.0, policy, genesis].contains(&Hash64::default()) {
            return Err(invalid());
        }
        let mut keys = vec![input_key(genesis, pin.1)?, Self::source_slot(genesis, policy, index)?];
        keys.sort_unstable_by_key(|k| k.as_bytes());
        let owner = digest(&borsh::to_vec(&(b"MISAKA/resident-source/v1", pin, &keys))?);
        Ok(RequiredHold { owner, keys })
    }

    /// Callers must always check both grants. The final owner is still
    /// derived from ALL the keys, including the already committed input.
    pub fn after_source(grant: &mut RequiredHold, genesis: Hash64, point: TransactionOutpoint) -> io::Result<()> {
        let input = input_key(genesis, point)?;
        if grant.keys.len() != 3 {
            return Err(invalid());
        }
        grant.keys.retain(|key| *key != input);
        if grant.keys.len() != 2 {
            return Err(invalid());
        }
        Ok(())
    }
}
