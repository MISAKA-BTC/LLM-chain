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
    pub(super) fn check_falcon_rows(&self, first_launch: Option<(u64, Schedule)>) -> Result<()> {
        let network = Hash64::from_bytes(self.header.policy.network_domain);
        for ((table, k), raw) in self.aux.range((TABLE, PREFIX.to_vec())..) {
            if *table != TABLE || !k.starts_with(PREFIX) {
                break;
            }
            let ((owner, generation, policy, suite), _) = decode(network, k, raw)?;
            // Only a first Falcon launch can assert this. Its predecessor
            // has no EVM registry. A later account recovery can leave a
            // stale key, but cannot change the schedule that admitted it.
            if let Some((daa, schedule)) = first_launch
                && (daa < schedule.register_from
                    || (policy, suite) != (schedule.generation, schedule.suite))
            {
                return Err(invalid("Falcon registration differs from first launch schedule"));
            }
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
    #[test]
    fn devnet_dual_authorization_to_falcon_carriage_and_rollback() {
        use crate::evm::EVM_CHAIN_ID;
        use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
        use fips205::{
            slh_dsa_shake_256s::KG,
            traits::{KeyGen, SerDes, Signer},
        };
        use libcrux_ml_dsa::ml_dsa_87;
        use misaka_pq_auth::{
            account::{COMMAND_MAGIC, REGISTER},
            evm::{
                self, EvmRequest,
                falcon512::{MANAGE, WalletKey},
            },
        };
        use rand::{SeedableRng, rngs::StdRng};
        let genesis = Hash64::from_u64_word(73);
        let ml = ml_dsa_87::generate_key_pair([7; 32]);
        let (pk, sk) = KG::keygen_from_seed(&[8; 32], &[9; 32], &[10; 32]);
        let owner = kaspa_hashes::blake2b_512_address_payload(ml.verification_key.as_slice());
        let keys = [ml.verification_key.as_slice(), &pk.into_bytes()].concat();
        let mut rng = StdRng::from_seed([41; 32]);
        let mut sign = |digest: Hash64, domain: &[u8]| {
            let a =
                ml_dsa_87::sign(&ml.signing_key, digest.as_byte_slice(), domain, [13; 32]).unwrap();
            let b = sk
                .try_sign_with_rng(&mut rng, digest.as_byte_slice(), domain, false)
                .unwrap();
            [a.as_slice(), &b].concat()
        };
        let policy = palw_kernel_route_policy_v1(genesis, owner);
        let network = Hash64::from_bytes(policy.network_domain);
        let address = internal_address(network, owner);
        let mut route = PalwKernelRouteStateV1::new(policy, None, Default::default());
        let schedule = Schedule {
            genesis,
            generation: 4,
            suite: 42,
            register_from: 5,
            spend_from: 9,
        };
        let rules = LaunchRules {
            activation_daa: 1,
            falcon: Some(schedule),
            slh_verify_gas: 500000u64.try_into().unwrap(),
            contracts: &[],
            legacy_reserved: &[],
            recovery_roster: &[[1; 64], [2; 64], [3; 64], [4; 64]],
            recovery_generation: 1,
        };
        rules.validate_pins().unwrap();
        let (account, msg) = AccountPolicy::prepare(network, owner, None, &keys, false).unwrap();
        let mut payload = COMMAND_MAGIC.to_vec();
        payload.push(0);
        payload.extend(owner.as_bytes());
        payload.push(0);
        payload.extend(&keys);
        payload.extend(sign(msg, REGISTER));
        let mut params = crate::config::params::DEVNET_PARAMS;
        params.native_pq_v1 = Some(crate::config::params::pq_fence::NativePqV1 {
            activation_daa: 2,
            recovery_generation: rules.recovery_generation,
            recovery_roster: rules.recovery_roster,
        });
        let native = params.native_pq_launch().unwrap();
        assert!(params.evm_pq_launch.is_none() && native.falcon.is_none());
        assert!(route.pq_authority_change(&native, genesis, 1, &payload, |_| Ok(true)).is_err());
        assert!(route.pq_authority_change(&native, genesis, 2, &payload, |_| Ok(false)).is_err());
        assert!(route.pq_authority_change(&native, genesis, 2, &payload, |a| Ok(a == address)).is_ok());
        let stage = |r: &mut PalwKernelRouteStateV1, daa, bytes: &[u8]| {
            let delta = r
                .pq_authority_change(&rules, genesis, daa, bytes, |a| Ok(a == address))
                .unwrap();
            let PalwDeltaEntryV2::KernelRouteRow {
                table,
                key,
                old,
                new: Some(new),
            } = delta
            else {
                panic!("expected registry transition")
            };
            assert_eq!(table, TABLE);
            super::super::check_delta(network, table, &key, old.as_deref(), Some(&new)).unwrap();
            assert_eq!(r.aux.insert((table, key.clone()), new), old);
            key
        };
        stage(&mut route, 1, &payload);
        let old_root = route.aux_root();
        let wallet = WalletKey::generate().unwrap();
        let reg = Registration {
            schedule,
            network,
            chain_id: EVM_CHAIN_ID,
            account,
            address,
            prior: None,
            expires: 8,
        };
        let authorization = sign(reg.management_digest(wallet.public()).unwrap(), MANAGE);
        let raw = reg.command(&wallet, &keys, &authorization).unwrap();
        assert!(
            route
                .pq_authority_change(&rules, genesis, 4, &raw, |_| Ok(true))
                .is_err()
        );
        // Exactly the same valid EVM key binding must have no effect under native-only rules.
        assert!(route.pq_authority_change(&native, genesis, 5, &raw, |_| Ok(true)).is_err());
        let k = stage(&mut route, 5, &raw);
        assert!(
            route
                .pq_authority_change(&rules, genesis, 6, &raw, |_| Ok(true))
                .is_err()
        );
        let load = |r: &PalwKernelRouteStateV1| {
            PalwKernelRouteStateV1::from_served_rows_v1(
                &borsh::to_vec(&r.header).unwrap(),
                r.rows
                    .iter()
                    .chain(&r.aux)
                    .map(|((t, k), v)| (*t, k.clone(), v.clone())),
                &r.ledger_root(),
                &r.aux_root(),
            )
            .unwrap()
        };
        let mut reopened = load(&route);
        assert!(reopened.check_first_falcon_registry(&rules, schedule.register_from - 1).is_err());
        assert!(reopened.check_first_falcon_registry(&rules, schedule.register_from).is_ok());
        let ctx = |r: &PalwKernelRouteStateV1| {
            let (policy, falcon_key) = r
                .evm_binding(owner, address, Some(schedule))
                .unwrap()
                .unwrap();
            SpendContext {
                genesis,
                daa: 9,
                chain_id: EVM_CHAIN_ID,
                sender: address,
                policy,
                normal_active: true,
                falcon: Some(schedule),
                falcon_key,
            }
        };
        let request = EvmRequest {
            nonce: 37,
            destination: Some(address),
            value: [0; 32],
            gas_limit: 50000,
            max_fee: 99,
            priority_fee: 1,
            data: &[],
        };
        let wire = wallet
            .sign_call(&ctx(&reopened), &request, 18, 8192)
            .unwrap();
        assert_eq!(
            evm::authorize(&wire, &ctx(&reopened), 8192).unwrap().nonce,
            37
        );
        let row = reopened.aux.remove(&(TABLE, k.clone())).unwrap();
        assert_eq!(reopened.aux_root(), old_root);
        assert!(evm::authorize(&wire, &ctx(&load(&reopened)), 8192).is_none());
        reopened.aux.insert((TABLE, k), row);
        assert_eq!(reopened.aux_root(), route.aux_root());
        assert!(evm::authorize(&wire, &ctx(&load(&reopened)), 8192).is_some());
    }
}
