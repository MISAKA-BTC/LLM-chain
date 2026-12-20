//! Registry rows on the selected kernel route. The old row remains readable
//! after recovery but never authorizes another account generation.
use super::*;
use misaka_pq_auth::evm::falcon512::{Binding, Registration, Schedule};
pub(crate) const PREFIX: &[u8] = b"PQ/evm/falcon512/v2/";
pub(crate) type Row = ((Hash64, u64, u64, u32), (u64, Hash64));

fn key(address: [u8; 20]) -> Vec<u8> {
    [PREFIX, address.as_slice()].concat()
}
fn decode(network: Hash64, k: &[u8], raw: &[u8]) -> Result<Row> {
    let row: Row = borsh::from_slice(raw)?;
    let ((owner, _, _, suite), (_, digest)) = row;
    if key(internal_address(network, owner)) != k || suite == 0 || digest == Hash64::default() {
        return Err(invalid("invalid Falcon registration"));
    }
    Ok(row)
}

pub(super) fn check_delta(
    network: Hash64,
    k: &[u8],
    old: Option<&[u8]>,
    new: Option<&[u8]>,
) -> Result<()> {
    let ((owner, account_generation, policy, suite), (seq, digest)) = decode(
        network,
        k,
        new.ok_or_else(|| invalid("Falcon key deletion"))?,
    )?;
    let valid = match old {
        None => seq == 0,
        Some(raw) => {
            let ((id, prev, old_policy, old_suite), (n, pk)) = decode(network, k, raw)?;
            id == owner
                && ((account_generation > prev && seq == 0)
                    || (account_generation == prev
                        && (policy, suite) == (old_policy, old_suite)
                        && n.checked_add(1) == Some(seq)
                        && pk != digest))
        }
    };
    if !valid {
        return Err(invalid("invalid Falcon key transition"));
    }
    Ok(())
}

impl PalwKernelRouteStateV1 {
    pub(super) fn check_falcon_rows(&self) -> Result<()> {
        let network = Hash64::from_bytes(self.header.policy.network_domain);
        for ((table, k), raw) in self.aux.range((TABLE, PREFIX.to_vec())..) {
            if *table != TABLE || !k.starts_with(PREFIX) {
                break;
            }
            let ((owner, generation, _, _), _) = decode(network, k, raw)?;
            let account = self
                .pq_account(owner, internal_address(network, owner))?
                .ok_or_else(|| invalid("orphan Falcon key"))?;
            if account.generation < generation
                || (account.generation == generation && account.require_both_for_spend)
            {
                return Err(invalid("invalid Falcon account generation"));
            }
        }
        Ok(())
    }

    pub fn evm_binding(
        &self,
        owner: Hash64,
        address: [u8; 20],
        schedule: Option<Schedule>,
    ) -> Result<Option<(AccountPolicy, Option<Binding>)>> {
        let Some(account) = self.pq_account(owner, address)? else {
            return Ok(None);
        };
        let mut binding = None;
        if let Some(schedule) = schedule
            && !account.require_both_for_spend
        {
            let k = key(address);
            if let Some(raw) = self.aux.get(&(TABLE, k.clone())) {
                let ((id, account_generation, policy, suite), (generation, key_digest)) = decode(
                    Hash64::from_bytes(self.header.policy.network_domain),
                    &k,
                    raw,
                )?;
                if id != owner || account_generation > account.generation {
                    return Err(invalid("inconsistent Falcon account"));
                }
                if account_generation == account.generation
                    && (policy, suite) == (schedule.generation, schedule.suite)
                {
                    binding = Some(Binding {
                        generation,
                        key_digest,
                    });
                }
            }
        }
        Ok(Some((account, binding)))
    }

    pub(super) fn register_falcon(
        &self,
        schedule: Schedule,
        daa: u64,
        raw: &[u8],
    ) -> Result<PalwDeltaEntryV2> {
        if !self.pq_normal_active(daa)? {
            return Err(invalid("registration frozen"));
        }
        let (owner, expires) =
            Registration::header(raw).ok_or_else(|| invalid("missing Falcon owner"))?;
        let network = Hash64::from_bytes(self.header.policy.network_domain);
        let address = internal_address(network, owner);
        let (account, prior) = self
            .evm_binding(owner, address, Some(schedule))?
            .ok_or_else(|| invalid("unknown Falcon account"))?;
        let cmd = Registration {
            schedule,
            network,
            account,
            prior,
            expires,
            address,
            chain_id: crate::evm::EVM_CHAIN_ID,
        };
        let binding = cmd
            .verify(raw, daa)
            .ok_or_else(|| invalid("invalid key authorization or possession"))?;
        let key = key(address);
        let old = self.aux.get(&(TABLE, key.clone())).cloned();
        let row: Row = (
            (
                owner,
                account.generation,
                schedule.generation,
                schedule.suite,
            ),
            (binding.generation, binding.key_digest),
        );
        let new = borsh::to_vec(&row)?;
        check_delta(network, &key, old.as_deref(), Some(&new))?;
        Ok(PalwDeltaEntryV2::KernelRouteRow {
            table: TABLE,
            key,
            old,
            new: Some(new),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registry_transitions_preserve_owner_and_invalidate_stale_keys() {
        let h = Hash64::from_u64_word;
        let k = key(internal_address(h(1), h(2)));
        let row =
            |g: u64, n: u64, d: u64| borsh::to_vec(&((h(2), g, 5u64, 9u32), (n, h(d)))).unwrap();
        let first = row(0, 0, 3);
        let next = row(0, 1, 4);
        let reset = row(1, 0, 5);
        let check = |old, new| check_delta(h(1), &k, old, new);
        assert!(check(None, Some(&first)).is_ok());
        assert!(check(None, Some(&next)).is_err());
        assert!(check(Some(&first), Some(&next)).is_ok());
        assert!(check(Some(&next), Some(&first)).is_err());
        assert!(check(Some(&next), Some(&reset)).is_ok());
        assert!(check(Some(&reset), Some(&first)).is_err());
        assert!(check(Some(&reset), None).is_err());
        assert!(check_delta(h(2), &k, None, Some(&first)).is_err());
    }
}
