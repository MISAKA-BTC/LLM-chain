//! Offline migration inventory for reviewed Solidity address mappings.
use kaspa_consensus_core::evm::EvmStateSnapshot;
use kaspa_evm::{snapshot::seed_cachedb, state::state_root};
use revm::primitives::{Address, B256, keccak256};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    io::{self, BufReader},
    str::FromStr,
};

fn mapping_slot(base: B256, address: Address) -> B256 {
    let mut key = [0u8; 64];
    key[12..32].copy_from_slice(address.as_slice());
    key[32..].copy_from_slice(base.as_slice());
    keccak256(key)
}

fn reconcile(snapshot: &EvmStateSnapshot, root: B256, reviewed: &str, openings: &str) -> Result<BTreeSet<Address>, String> {
    let db = seed_cachedb(snapshot).map_err(|e| format!("invalid snapshot: {e:?}"))?;
    if state_root(&db) != root {
        return Err("snapshot differs from selected block EVM state root".into());
    }
    // Layout authority is the operator's reviewed (runtime hash, base slot, mapping depth).
    let mut layouts = BTreeMap::new();
    for line in reviewed.lines().filter(|l| !l.trim().is_empty()) {
        let cols: Vec<_> = line.split_whitespace().collect();
        let [code, base, depth] = cols.as_slice() else {
            return Err("expected codeHash baseSlot address|allowance|uint256|addressValue".into());
        };
        let pair = (word(code)?, word(base)?);
        if !matches!(*depth, "address" | "allowance" | "uint256" | "addressValue") || layouts.insert(pair, *depth).is_some() {
            return Err("unknown or duplicate reviewed layout".into());
        }
    }
    let mut remaining = BTreeMap::new();
    for acc in &snapshot.accounts {
        let addr = Address::from(acc.address.as_bytes());
        for (slot, value) in &acc.storage {
            remaining.insert((addr, B256::from(slot.to_be_bytes())), (B256::from(acc.code_hash.as_bytes()), value.to_be_bytes()));
        }
    }
    let mut reserved = BTreeSet::new();
    for line in openings.lines().filter(|l| !l.trim().is_empty()) {
        let cols: Vec<_> = line.split_whitespace().collect();
        let [contract, base, keys @ ..] = cols.as_slice() else { return Err("malformed opening".into()) };
        let contract = addr(contract)?;
        let base = word(base)?;
        let mapping_layout = match keys.len() {
            0 => None,
            1 => Some("address"),
            2 => Some("allowance"),
            _ => return Err("invalid mapping key count".into()),
        };
        let mut slot = base;
        for key in keys {
            let key = addr(key)?;
            slot = mapping_slot(slot, key);
            reserved.insert(key);
        }
        let (hash, value) =
            remaining.remove(&(contract, slot)).ok_or_else(|| format!("absent or duplicate opening at {contract:#x} {slot:#x}"))?;
        match (layouts.get(&(hash, base)).copied(), mapping_layout) {
            (Some("uint256"), None) => {}
            (Some("addressValue"), None) if value[..12] == [0; 12] => {
                reserved.insert(Address::from_slice(&value[12..]));
            }
            (Some(actual), Some(expected)) if actual == expected => {}
            _ => return Err(format!("unreviewed or mismatched layout at {contract:#x} {base:#x}")),
        }
    }
    if let Some(((contract, slot), _)) = remaining.first_key_value() {
        return Err(format!("{} unresolved storage slots, first {contract:#x} {slot:#x}", remaining.len()));
    }
    Ok(reserved)
}

fn word(s: &str) -> Result<B256, String> {
    B256::from_str(s).map_err(|e| e.to_string())
}
fn addr(s: &str) -> Result<Address, String> {
    Address::from_str(s).map_err(|e| e.to_string())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    let [snapshot, root, layouts, openings] = args.as_slice() else {
        return Err("usage: pq_legacy_mapping_inventory snapshot.borsh stateRoot layouts.txt openings.txt".into());
    };
    let snapshot = borsh::from_reader(&mut BufReader::new(fs::File::open(snapshot)?))?;
    for reserved in
        reconcile(&snapshot, word(root)?, &fs::read_to_string(layouts)?, &fs::read_to_string(openings)?).map_err(io::Error::other)?
    {
        println!("{reserved:#x}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::evm::{EvmAccountSnapshot, EvmAddress, EvmU256};
    use kaspa_hashes::EvmH256;

    #[test]
    fn allowance_reserves_both_parties_only_after_complete_authenticated_coverage() {
        let (owner, spender, contract) = (Address::repeat_byte(1), Address::repeat_byte(2), Address::repeat_byte(3));
        let base = B256::ZERO;
        let slot = mapping_slot(mapping_slot(base, owner), spender);
        let hash = keccak256([0x00]);
        let snapshot = EvmStateSnapshot {
            accounts: vec![EvmAccountSnapshot {
                address: EvmAddress::from_bytes(contract.into_array()),
                nonce: 1,
                code: vec![0x00],
                code_hash: EvmH256::from_bytes(hash.0),
                storage: vec![(EvmU256::from_be_bytes(slot.0), EvmU256::from_u128(100))],
                ..Default::default()
            }],
        };
        let root = state_root(&seed_cachedb(&snapshot).unwrap());
        let layout = format!("{hash:#x} {base:#x} allowance");
        let opening = format!("{contract:#x} {base:#x} {owner:#x} {spender:#x}");
        assert_eq!(reconcile(&snapshot, root, &layout, &opening).unwrap(), [owner, spender].into());
        assert!(reconcile(&snapshot, B256::ZERO, &layout, &opening).is_err());
        assert!(reconcile(&snapshot, root, &layout, "").is_err());
        assert!(reconcile(&snapshot, root, "", &opening).is_err());
        assert!(reconcile(&snapshot, root, &layout, &format!("{opening}\n{opening}")).is_err());
        assert!(reconcile(&snapshot, root, &layout, &format!("{contract:#x} {base:#x} {spender:#x} {owner:#x}")).is_err());
        let mut with_admin = snapshot.clone();
        let admin_slot = B256::ZERO;
        let admin = Address::repeat_byte(9);
        let mut admin_value = [0u8; 32];
        admin_value[12..].copy_from_slice(admin.as_slice());
        with_admin.accounts[0].storage.insert(0, (EvmU256::from_be_bytes(admin_slot.0), EvmU256::from_be_bytes(admin_value)));
        let admin_root = state_root(&seed_cachedb(&with_admin).unwrap());
        // A separate reviewed fixed slot must not alias a mapping declaration.
        assert!(reconcile(&with_admin, admin_root, &format!("{layout}\n{hash:#x} {admin_slot:#x} addressValue"), &opening).is_err());
        let admin_only = format!("{hash:#x} {admin_slot:#x} addressValue");
        with_admin.accounts[0].storage.pop();
        let admin_root = state_root(&seed_cachedb(&with_admin).unwrap());
        let direct = format!("{contract:#x} {admin_slot:#x}");
        assert_eq!(reconcile(&with_admin, admin_root, &admin_only, &direct).unwrap(), [admin].into());
        admin_value[0] = 1;
        with_admin.accounts[0].storage[0].1 = EvmU256::from_be_bytes(admin_value);
        let packed_root = state_root(&seed_cachedb(&with_admin).unwrap());
        assert!(reconcile(&with_admin, packed_root, &admin_only, &direct).is_err());
    }
}
