//! Read-only reconciliation of one selected state. Imported flat
//! state and archived snapshots must open the very same execution header.
//! A trie location is never an authority or a recipient mapping.
use kaspa_consensus_core::{
    Hash64,
    evm::{EVM_CHAIN_ID, EvmAccountSnapshot, EvmExecutionHeader, EvmStateSnapshot},
};
use revm::primitives::U256;

pub struct SelectedAccounts<'a> {
    execution: &'a EvmExecutionHeader,
    accounts: &'a [EvmAccountSnapshot],
    total: U256,
}

impl<'a> SelectedAccounts<'a> {
    pub fn read(commitment: Hash64, execution: &'a EvmExecutionHeader, snapshot: &'a EvmStateSnapshot) -> Result<Self, &'static str> {
        if execution.evm_chain_id != EVM_CHAIN_ID || execution.commitment_root() != commitment {
            return Err("selected EVM execution differs from selected chain or header");
        }
        // Reject duplicate or unsorted addresses, empty rows, noncanonical
        // slots and partial or substituted runtime code before trie folding.
        let db = crate::snapshot::seed_cachedb(snapshot).map_err(|_| "invalid selected EVM account or code snapshot")?;
        if crate::state::state_root(&db).0 != execution.state_root.as_bytes() {
            return Err("selected EVM accounts differ from executed state root");
        }
        // The bridge ledger is a backing check, never a second asset or
        // a way to infer missing per-owner rows. Include protocol escrow
        // exactly once. Do not assign any excess or deficit to a user.
        let total = snapshot.accounts.iter().try_fold(U256::ZERO, |sum, row| {
            sum.checked_add(U256::from_be_bytes(row.balance.to_be_bytes())).ok_or("selected EVM balance overflow")
        })?;
        Ok(Self { execution, accounts: &snapshot.accounts, total })
    }

    pub fn total_wei(&self) -> kaspa_consensus_core::evm::EvmU256 {
        kaspa_consensus_core::evm::EvmU256::from_be_bytes(self.total.to_be_bytes::<32>())
    }

    /// Fresh PQ blocks bar SELFDESTRUCT. Earlier Shanghai execution could
    /// destroy the sender's balance without debiting the bridge. Its surplus
    /// is neither a new spendable account nor a beneficiary assignment.
    pub fn check_backing(&self, pq_from_first_block: bool) -> Result<(), &'static str> {
        let backing = U256::from_be_bytes(self.execution.evm_total_native_balance.to_be_bytes());
        if self.total > backing || (pq_from_first_block && self.total != backing) {
            return Err("selected EVM balances differ from bridge backing");
        }
        Ok(())
    }

    /// A stored account cannot serve as a registered sender and also
    /// carry contract authority. Keep unregistered locations and their
    /// original data intact. This read does not authorize future calls.
    pub fn check_bindings(&self, authority: &crate::executor::PqExecutionAuthority<'_>) -> Result<(), &'static str> {
        for row in self.accounts {
            let address = row.address.as_bytes();
            let pin = authority.fixed_contracts.get(&revm::primitives::Address::from(address));
            if pin.is_some_and(|pin| row.code_hash.as_bytes() != pin.code_hash.0) {
                return Err("selected EVM contract differs from approved runtime");
            }
            let bound = authority.registry.pq_address_bound(address).map_err(|_| "malformed selected EVM owner")?;
            if bound
                && (pin.is_some()
                    || !row.code.is_empty()
                    || !row.storage.is_empty()
                    || authority.legacy_reserved.binary_search(&address).is_ok()
                    || kaspa_consensus_core::pq_accounts::protocol_address(address))
            {
                return Err("EVM account registration overlaps an occupied location");
            }
        }
        Ok(())
    }

    pub fn execution(&self) -> &EvmExecutionHeader {
        self.execution
    }

    /// Includes nonce-only locations and the original code and storage.
    /// Opaque storage remains with the original contract.
    pub fn accounts(&self) -> &[EvmAccountSnapshot] {
        self.accounts
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::evm::{EVM_EMPTY_CODE_HASH, EvmAddress, EvmU256};
    use kaspa_hashes::EvmH256;

    fn row(id: u8, balance: u64) -> EvmAccountSnapshot {
        EvmAccountSnapshot {
            address: EvmAddress::from_bytes([id; 20]),
            balance: EvmU256::from_be_bytes(U256::from(balance).to_be_bytes::<32>()),
            nonce: 1,
            code_hash: EVM_EMPTY_CODE_HASH,
            ..Default::default()
        }
    }

    fn header(snapshot: &EvmStateSnapshot, total: u64) -> EvmExecutionHeader {
        let db = crate::snapshot::seed_cachedb(snapshot).unwrap();
        EvmExecutionHeader {
            evm_chain_id: EVM_CHAIN_ID,
            evm_total_native_balance: row(1, total).balance,
            state_root: EvmH256::from_bytes(crate::state::state_root(&db).0),
            ..Default::default()
        }
    }

    #[test]
    fn reopening_requires_original_account_split_and_nonce_even_with_identical_backing() {
        let source = EvmStateSnapshot { accounts: vec![row(1, 3), row(2, 7), row(3, 0)] };
        let parent = header(&source, 10);
        let pin = parent.commitment_root();
        let bytes = borsh::to_vec(&source).unwrap();
        let mut restored: EvmStateSnapshot = borsh::from_slice(&bytes).unwrap();
        assert_eq!(SelectedAccounts::read(pin, &parent, &restored).unwrap().accounts(), source.accounts.as_slice());
        restored.accounts[2].nonce += 1;
        assert!(SelectedAccounts::read(pin, &parent, &restored).is_err());
        restored.accounts = vec![row(1, 7), row(2, 3), row(3, 0)];
        assert!(SelectedAccounts::read(pin, &parent, &restored).is_err());
        let fork = header(&restored, 10);
        assert!(SelectedAccounts::read(pin, &fork, &restored).is_err());
        assert!(SelectedAccounts::read(fork.commitment_root(), &fork, &restored).is_ok());
        restored.accounts.pop();
        assert!(SelectedAccounts::read(fork.commitment_root(), &fork, &restored).is_err());
    }

    #[test]
    fn committed_storage_does_not_become_a_registered_sender_balance() {
        use kaspa_consensus_core::{
            palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1},
            pq_accounts::internal_address,
        };
        let domain = Hash64::from_u64_word(1);
        let owner = Hash64::from_u64_word(7);
        let sender = internal_address(domain, owner);
        let mut registry = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(domain, domain), None, Default::default());
        let mut account = row(1, 30);
        account.address = EvmAddress::from_bytes(sender);
        account.code = vec![0];
        account.code_hash = EvmH256::from_bytes(revm::primitives::keccak256(&account.code).0);
        account.storage.push((EvmU256::from_u128(1), EvmU256::from_u128(8)));
        let snapshot = EvmStateSnapshot { accounts: vec![account] };
        let executed = header(&snapshot, 30);
        let selected = SelectedAccounts::read(executed.commitment_root(), &executed, &snapshot).unwrap();
        let check = |r: &PalwKernelRouteStateV1| {
            selected.check_bindings(&crate::executor::PqExecutionAuthority {
                falcon: None,
                registry: r,
                legacy_reserved: &[],
                fixed_contracts: Default::default(),
                slh_verify_gas: std::num::NonZeroU64::new(1).unwrap(),
                genesis: domain,
            })
        };
        check(&registry).unwrap();
        let key = [b"PQ/account/v1/".as_slice(), sender.as_slice()].concat();
        registry.aux.insert((212, key), borsh::to_vec(&(owner, 0u64, domain, false)).unwrap());
        assert!(check(&registry).is_err());
        assert_eq!(selected.accounts()[0].storage[0].1, EvmU256::from_u128(8));
    }

    #[test]
    fn wrong_backing_duplicate_account_and_missing_code_cannot_enter_inventory() {
        let mut source = EvmStateSnapshot { accounts: vec![row(1, 10)] };
        let wrong = header(&source, 9);
        let snapshot = SelectedAccounts::read(wrong.commitment_root(), &wrong, &source).unwrap();
        assert!(snapshot.check_backing(false).is_err());
        assert!(snapshot.check_backing(true).is_err());
        let surplus = header(&source, 11);
        let snapshot = SelectedAccounts::read(surplus.commitment_root(), &surplus, &source).unwrap();
        assert_eq!(snapshot.total_wei(), source.accounts[0].balance);
        snapshot.check_backing(false).unwrap();
        assert!(snapshot.check_backing(true).is_err());
        let parent = header(&source, 10);
        source.accounts.push(row(1, 10));
        assert!(SelectedAccounts::read(parent.commitment_root(), &parent, &source).is_err());
        source.accounts.pop();
        source.accounts[0].code_hash = EvmH256::from_bytes([3; 32]);
        assert!(SelectedAccounts::read(parent.commitment_root(), &parent, &source).is_err());
    }
}
