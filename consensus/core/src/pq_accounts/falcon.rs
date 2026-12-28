//! Registry rows on the selected kernel route. The old row remains readable
//! after recovery but never authorizes another account generation.
use super::*;
use misaka_pq_auth::evm::falcon512::{Binding, Registration, Schedule};
pub(crate) const PREFIX: &[u8] = b"PQ/evm/falcon512/v2/";
pub(crate) type Row = ((Hash64, u64, u64, u32), (u64, Hash64));

pub(super) fn key(address: [u8; 20]) -> Vec<u8> {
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

fn check_retained(account: AccountPolicy, row: Row) -> Result<()> {
    let ((owner, generation, _, _), _) = row;
    if account.owner != owner || account.generation < generation
        || (account.generation == generation && account.require_both_for_spend)
    {
        return Err(invalid("invalid Falcon account generation"));
    }
    Ok(())
}

pub(super) fn check_installation(
    registry: &PalwKernelRouteStateV1,
    network: Hash64,
    k: &[u8],
    raw: &[u8],
) -> Result<()> {
    let ((owner, generation, _, _), _) = decode(network, k, raw)?;
    let account = registry.pq_account(owner, internal_address(network, owner))?
        .ok_or_else(|| invalid("orphan Falcon installation"))?;
    if account.generation != generation || account.require_both_for_spend {
        return Err(invalid("Falcon installation requires the current normal account"));
    }
    Ok(())
}

impl PalwKernelRouteStateV1 {
    pub(crate) fn has_falcon_rows(&self) -> bool {
        self.aux.range((TABLE, PREFIX.to_vec())..).next()
            .is_some_and(|((t, k), _)| *t == TABLE && k.starts_with(PREFIX))
    }

    pub(super) fn checked_falcon_row(&self, address: [u8; 20], account: Option<AccountPolicy>) -> Result<Option<Row>> {
        let k = key(address);
        let Some(raw) = self.aux.get(&(TABLE, k.clone())) else { return Ok(None) };
        let row = decode(Hash64::from_bytes(self.header.policy.network_domain), &k, raw)?;
        check_retained(account.ok_or_else(|| invalid("orphan Falcon key"))?, row)?;
        Ok(Some(row))
    }

    pub(super) fn check_falcon_rows(&self, first_launch: Option<(u64, Schedule)>) -> Result<()> {
        let network = Hash64::from_bytes(self.header.policy.network_domain);
        for ((table, k), raw) in self.aux.range((TABLE, PREFIX.to_vec())..) {
            if *table != TABLE || !k.starts_with(PREFIX) {
                break;
            }
            let row = decode(network, k, raw)?;
            let ((owner, _, policy, suite), _) = row;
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
            check_retained(account, row)?;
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
            && let Some(((_, account_generation, policy, suite), (generation, key_digest))) =
                self.checked_falcon_row(address, Some(account))?
            && account_generation == account.generation
            && (policy, suite) == (schedule.generation, schedule.suite)
        {
            binding = Some(Binding { generation, key_digest });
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
        super::check_registry_delta(self, TABLE, &key, old.as_deref(), Some(&new))?;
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
    fn journal_requires_the_matching_account_in_both_replay_directions() {
        use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
        let h = Hash64::from_u64_word;
        let owner = h(2);
        let policy = palw_kernel_route_policy_v1(h(1), owner);
        let network = Hash64::from_bytes(policy.network_domain);
        let address = internal_address(network, owner);
        let mut route = PalwKernelRouteStateV1::new(policy, None, Default::default());
        let account = AccountPolicy { owner, generation: 0, key_commitment: h(3), require_both_for_spend: false };
        let account_key = super::super::key(address);
        let binding_key = key(address);
        let schedule = Schedule { genesis: h(1), generation: 5, suite: 9, register_from: 10, spend_from: 20 };
        let encode_key = |generation: u64, n: u64| {
            let row: Row = ((owner, generation, 5, 9), (n, h(10 + generation + n)));
            borsh::to_vec(&row).unwrap()
        };
        let first = encode_key(0, 0);
        let next = encode_key(1, 0);
        let normal = encode(account).unwrap();
        let successor = AccountPolicy { generation: 1, key_commitment: h(4), ..account };
        let rotated = encode(successor).unwrap();
        let install = |r: &PalwKernelRouteStateV1, raw: &[u8]| check_registry_delta(r, TABLE, &binding_key, None, Some(raw));
        assert!(install(&route, &first).is_err());
        route.aux.insert((TABLE, binding_key.clone()), first.clone());
        assert!(check_registry_delta(&route, TABLE, &account_key, None, Some(&normal)).is_err());
        assert!(wallet::Authority::read(&route, owner, schedule).is_err());
        route.aux.remove(&(TABLE, binding_key.clone()));
        route.aux.insert((TABLE, account_key.clone()), normal.clone());
        install(&route, &first).unwrap();
        assert!(install(&route, &next).is_err());
        route.aux.insert((TABLE, binding_key.clone()), first.clone());
        let root = route.aux_root();
        check_registry_delta(&route, TABLE, &account_key, Some(&normal), Some(&rotated)).unwrap();
        route.aux.insert((TABLE, account_key.clone()), rotated.clone());
        let stale_root = route.aux_root();
        let mut restored: PalwKernelRouteStateV1 = borsh::from_slice(&borsh::to_vec(&route).unwrap()).unwrap();
        assert_eq!(restored.evm_binding(owner, address, Some(schedule)).unwrap(), Some((successor, None)));
        assert!(install(&restored, &first).is_err());
        assert!(check_registry_delta(&restored, TABLE, &binding_key, Some(&first), Some(&encode_key(1, 1))).is_err());
        check_registry_delta(&restored, TABLE, &binding_key, Some(&first), Some(&next)).unwrap();
        restored.aux.insert((TABLE, binding_key.clone()), next.clone());
        assert_eq!(restored.evm_binding(owner, address, Some(schedule)).unwrap().unwrap().1.unwrap().generation, 0);
        // Undoing the account change first would leave a future key live.
        assert!(check_registry_delta(&restored, TABLE, &account_key, Some(&normal), Some(&rotated)).is_err());
        check_registry_delta(&restored, TABLE, &binding_key, Some(&first), Some(&next)).unwrap();
        restored.aux.insert((TABLE, binding_key.clone()), first.clone());
        assert_eq!(restored.aux_root(), stale_root);
        check_registry_delta(&restored, TABLE, &account_key, Some(&normal), Some(&rotated)).unwrap();
        restored.aux.insert((TABLE, account_key.clone()), normal);
        assert_eq!(restored.aux_root(), root);
        restored.aux.insert((TABLE, account_key), encode(AccountPolicy { require_both_for_spend: true, ..account }).unwrap());
        assert!(install(&restored, &first).is_err());
        assert!(restored.evm_binding(owner, address, Some(schedule)).is_err());
        assert!(restored.check_pq_accounts().is_err());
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
            super::super::check_registry_delta(r, table, &key, old.as_deref(), Some(&new)).unwrap();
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
        // A key-only exchange keeps the same address, account generation and
        // next EVM nonce. Only the binding selected on each branch may sign it.
        let original = ctx(&reopened);
        let queued = crate::pq_accounts::pool::Permit::for_context(&original, &wire).unwrap();
        let exchange = Registration { prior: original.falcon_key, ..reg };
        let replacement = WalletKey::generate().unwrap();
        let approval = sign(exchange.management_digest(replacement.public()).unwrap(), MANAGE);
        let update = exchange.command(&replacement, &keys, &approval).unwrap();
        super::super::history::tests::signed_sequence(&reopened, &rules, &payload, &raw, &update);
        let mut sibling = load(&reopened);
        stage(&mut sibling, 8, &update);
        let sibling = load(&sibling);
        let changed = ctx(&sibling);
        assert_eq!((changed.sender, changed.policy), (original.sender, original.policy));
        assert_eq!(changed.falcon_key.unwrap().generation, 1);
        assert!(sibling.pq_authority_change(&rules, genesis, 8, &update, |_| Ok(false)).is_err());
        assert!(!queued.still_valid(&changed, &wire));
        assert!(evm::authorize(&wire, &changed, 8192).is_none());
        let new_wire = replacement.sign_call(&changed, &request, 18, 8192).unwrap();
        assert_eq!(evm::authorize(&new_wire, &changed, 8192).unwrap().nonce, 37);
        assert!(evm::authorize(&new_wire, &original, 8192).is_none());
        assert!(queued.still_valid(&ctx(&load(&reopened)), &wire));

        let row = reopened.aux.remove(&(TABLE, k.clone())).unwrap();
        assert_eq!(reopened.aux_root(), old_root);
        assert!(evm::authorize(&wire, &ctx(&load(&reopened)), 8192).is_none());
        reopened.aux.insert((TABLE, k), row);
        assert_eq!(reopened.aux_root(), route.aux_root());
        assert!(evm::authorize(&wire, &ctx(&load(&reopened)), 8192).is_some());

        // A dual-authorized account update retires the EVM binding even
        // when its public key and the owner's address stay in the journal.
        use misaka_pq_auth::account::{POSSESSION, ROTATE};
        let (next, digest) = AccountPolicy::prepare(network, owner, Some(&account), &keys, true).unwrap();
        let mut rotate = COMMAND_MAGIC.to_vec();
        rotate.push(1);
        rotate.extend(owner.as_bytes());
        rotate.push(1);
        rotate.extend(&keys);
        rotate.extend(sign(digest, ROTATE));
        rotate.extend(&keys);
        rotate.extend(sign(digest, POSSESSION));
        let prior = reopened.aux_root();
        let policy_key = stage(&mut reopened, 9, &rotate);
        let restored = load(&reopened);
        assert_eq!(restored.evm_binding(owner, address, Some(schedule)).unwrap(), Some((next, None)));
        assert!(evm::authorize(&wire, &ctx(&restored), 8192).is_none());
        assert!(restored.pq_authority_change(&rules, genesis, 9, &rotate, |_| Ok(false)).is_err());
        let old = encode(account).unwrap();
        let current = encode(next).unwrap();
        check_registry_delta(&restored, TABLE, &policy_key, Some(&old), Some(&current)).unwrap();
        reopened.aux.insert((TABLE, policy_key), old);
        assert_eq!(reopened.aux_root(), prior);
        assert_eq!(evm::authorize(&wire, &ctx(&load(&reopened)), 8192).unwrap().nonce, 37);
    }
}
