//! Offline migration inventory for reviewed Solidity address mappings.
//!
//! Optional `--audit-evm selectedBlockHash header.borsh execution.borsh snapshot.borsh layouts.txt openings.txt`
//! checks a selected checkpoint supplied independently by the operator. This
//! covers the EVM balance ledger and reviewed slots only. It does not establish
//! branch selection, owner consent, native rights, or cross-chain settlement.
//! --audit-frozen-evm frozen.txt layouts.txt <before> <after> compares
//! independently pinned checkpoints. Each group is selectedHash header.borsh
//! execution.borsh snapshot.borsh openings.txt. The frozen list is one
//! strictly increasing address per line, from an independent rights census.
//! This tool only checks coverage and preservation for that declared subset.
use kaspa_consensus_core::{
    constants::EVM_HEADER_VERSION,
    evm::{EVM_CHAIN_ID, EvmExecutionHeader, EvmStateSnapshot},
    hashing,
    header::Header,
};
use kaspa_evm::{snapshot::seed_cachedb, state::state_root};
use kaspa_hashes::{Hash64, blake2b_512_keyed};
use revm::primitives::{Address, B256, U256, keccak256};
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

type Rights = BTreeMap<(Address, B256), (B256, [u8; 32])>;

fn reconcile(snapshot: &EvmStateSnapshot, root: B256, reviewed: &str, openings: &str) -> Result<BTreeSet<Address>, String> {
    reconcile_with_rights(snapshot, root, reviewed, openings, &BTreeSet::new()).map(|r| r.0)
}

fn reconcile_with_rights(
    snapshot: &EvmStateSnapshot,
    root: B256,
    reviewed: &str,
    openings: &str,
    frozen: &BTreeSet<Address>,
) -> Result<(BTreeSet<Address>, Rights), String> {
    let mut rights = Rights::new();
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
        let mut protected = false;
        let mut slot = base;
        for key in keys {
            let key = addr(key)?;
            slot = mapping_slot(slot, key);
            reserved.insert(key);
            protected |= frozen.contains(&key);
        }
        let (hash, value) =
            remaining.remove(&(contract, slot)).ok_or_else(|| format!("absent or duplicate opening at {contract:#x} {slot:#x}"))?;
        match (layouts.get(&(hash, base)).copied(), mapping_layout) {
            (Some("uint256"), None) => {}
            (Some("addressValue"), None) if value[..12] == [0; 12] => {
                let beneficiary = Address::from_slice(&value[12..]);
                reserved.insert(beneficiary);
                protected |= frozen.contains(&beneficiary);
            }
            (Some(actual), Some(expected)) if actual == expected => {}
            _ => return Err(format!("unreviewed or mismatched layout at {contract:#x} {base:#x}")),
        }
        if protected {
            rights.insert((contract, slot), (hash, value));
        }
    }
    if let Some(((contract, slot), _)) = remaining.first_key_value() {
        return Err(format!("{} unresolved storage slots, first {contract:#x} {slot:#x}", remaining.len()));
    }
    Ok((reserved, rights))
}

fn word(s: &str) -> Result<B256, String> {
    B256::from_str(s).map_err(|e| e.to_string())
}
fn addr(s: &str) -> Result<Address, String> {
    Address::from_str(s).map_err(|e| e.to_string())
}

// Only called after reconcile has verified the syntax and the opening of
// every nonzero slot. Keep the order of address keys inside each opening.
fn normalized_rows(input: &str) -> Vec<Vec<String>> {
    let mut rows: Vec<_> = input
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.split_whitespace().map(|s| s.trim_start_matches("0x").to_ascii_lowercase()).collect::<Vec<_>>())
        .collect();
    rows.sort_unstable();
    rows
}

fn audit_evm(
    selected: Hash64,
    header: &Header,
    execution: &EvmExecutionHeader,
    snapshot: &EvmStateSnapshot,
    reviewed: &str,
    openings: &str,
) -> Result<(Hash64, usize), String> {
    let (digest, count, _) = audit_checkpoint(selected, header, execution, snapshot, reviewed, openings, &BTreeSet::new())?;
    Ok((digest, count))
}

#[derive(Debug, Eq, PartialEq)]
struct FrozenView {
    // Missing and present are distinct even for an address with no native balance.
    accounts: BTreeMap<Address, Option<Hash64>>,
    rights: Rights,
}

fn audit_checkpoint(
    selected: Hash64,
    header: &Header,
    execution: &EvmExecutionHeader,
    snapshot: &EvmStateSnapshot,
    reviewed: &str,
    openings: &str,
    frozen: &BTreeSet<Address>,
) -> Result<(Hash64, usize, FrozenView), String> {
    // Earlier versions do not hash the EVM fields. A cached hash alone is
    // insufficient even when it matches the independently selected block.
    if header.version < EVM_HEADER_VERSION || header.hash != selected || hashing::header::hash(header) != selected {
        return Err("expected an EVM header matching the selected block hash".into());
    }
    if execution.evm_chain_id != EVM_CHAIN_ID || execution.commitment_root() != header.evm_commitment_root {
        return Err("EVM execution header does not match the chain or block commitment".into());
    }
    let (reserved, rights) = reconcile_with_rights(snapshot, B256::from(execution.state_root.as_bytes()), reviewed, openings, frozen)?;
    let mut view = FrozenView { accounts: frozen.iter().map(|a| (*a, None)).collect(), rights };
    let mut total = U256::ZERO;
    // Hash each canonical account directly, including nonce, code bytes, and
    // nonzero slots, without allocating a second serialized snapshot.
    let mut accounts = Vec::with_capacity(snapshot.accounts.len());
    for row in &snapshot.accounts {
        total = total.checked_add(U256::from_be_bytes(row.balance.to_be_bytes())).ok_or("EVM balance sum exceeds U256")?;
        let bytes = borsh::to_vec(row).map_err(|e| e.to_string())?;
        let hash = blake2b_512_keyed(b"MISAKA/offline/evm-account/v1", &bytes);
        if let Some(entry) = view.accounts.get_mut(&Address::from(row.address.as_bytes())) {
            *entry = Some(hash);
        }
        accounts.push(hash);
    }
    if total.to_be_bytes::<32>() != execution.evm_total_native_balance.to_be_bytes() {
        return Err("sum of EVM account balances differs from the committed native ledger".into());
    }
    if view.accounts.iter().any(|(address, value)| value.is_none() && !reserved.contains(address)) {
        return Err("frozen address missing from accounts and reviewed rights".into());
    }
    // Local evidence only. Bind the reviewed interpretations as well as the
    // snapshot, since identical storage can be assigned different meanings.
    let inputs = (selected, header.evm_commitment_root, accounts, normalized_rows(reviewed), normalized_rows(openings));
    let bytes = borsh::to_vec(&inputs).map_err(|e| e.to_string())?;
    Ok((blake2b_512_keyed(b"MISAKA/offline/evm-inventory/v1", &bytes), reserved.len(), view))
}

fn frozen_addresses(text: &str) -> Result<BTreeSet<Address>, String> {
    let mut frozen = BTreeSet::new();
    for line in text.lines() {
        let address = addr(line.trim())?;
        if frozen.last().is_some_and(|last| *last >= address) {
            return Err("duplicate or unordered frozen account".into());
        }
        frozen.insert(address);
    }
    if frozen.is_empty() {
        return Err("no frozen EVM rights supplied".into());
    }
    Ok(frozen)
}

fn load_view(args: &[String], layouts: &str, frozen: &BTreeSet<Address>) -> Result<(Hash64, FrozenView), Box<dyn std::error::Error>> {
    let [selected, block, execution, snapshot, openings] = args else { return Err("incomplete frozen checkpoint".into()) };
    let selected = Hash64::from_str(selected).map_err(|e| io::Error::other(e.to_string()))?;
    let (digest, _, view) = audit_checkpoint(
        selected,
        &borsh::from_reader(&mut BufReader::new(fs::File::open(block)?))?,
        &borsh::from_reader(&mut BufReader::new(fs::File::open(execution)?))?,
        &borsh::from_reader(&mut BufReader::new(fs::File::open(snapshot)?))?,
        layouts,
        &fs::read_to_string(openings)?,
        frozen,
    )?;
    Ok((digest, view))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    if let [flag, list, layouts, checkpoints @ ..] = args.as_slice()
        && flag == "--audit-frozen-evm"
    {
        if checkpoints.len() != 10 {
            return Err("expected frozen.txt layouts.txt and two groups of hash, header, execution, snapshot, openings".into());
        }
        let frozen = frozen_addresses(&fs::read_to_string(list)?)?;
        let layouts = fs::read_to_string(layouts)?;
        let (a, b) = checkpoints.split_at(5);
        let (before, old) = load_view(a, &layouts, &frozen)?;
        let (after, new) = load_view(b, &layouts, &frozen)?;
        if before == after || Hash64::from_str(&a[0])? == Hash64::from_str(&b[0])? || old != new {
            return Err("identical checkpoint or changed frozen account, allowance, storage or authority".into());
        }
        let addresses = frozen.iter().map(|a| a.into_array()).collect::<Vec<_>>();
        let digest = blake2b_512_keyed(b"MISAKA/offline/frozen-evm/v1", &borsh::to_vec(&(before, after, addresses))?);
        println!(
            "scope=declared_frozen_evm_subset before={before} after={after} addresses={} slots={} digest={digest}",
            frozen.len(),
            old.rights.len()
        );
        return Ok(());
    }
    if let [flag, selected, block, execution, snapshot, layouts, openings] = args.as_slice()
        && flag == "--audit-evm"
    {
        let selected = Hash64::from_str(selected).map_err(|e| io::Error::other(e.to_string()))?;
        let header = borsh::from_reader(&mut BufReader::new(fs::File::open(block)?))?;
        let execution = borsh::from_reader(&mut BufReader::new(fs::File::open(execution)?))?;
        let snapshot = borsh::from_reader(&mut BufReader::new(fs::File::open(snapshot)?))?;
        let (digest, reserved) =
            audit_evm(selected, &header, &execution, &snapshot, &fs::read_to_string(layouts)?, &fs::read_to_string(openings)?)
                .map_err(io::Error::other)?;
        println!(
            "scope=evm_accounts_and_reviewed_storage selected_block={selected} accounts={} reserved={reserved} digest={digest}",
            snapshot.accounts.len()
        );
        return Ok(());
    }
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
    fn audit_checks_selected_header_balances_and_reviewed_interpretation() {
        let address = Address::repeat_byte(3);
        let hash = keccak256([0x00]);
        let mut snapshot = EvmStateSnapshot {
            accounts: vec![
                EvmAccountSnapshot {
                    address: EvmAddress::from_bytes(address.into_array()),
                    nonce: 1,
                    balance: EvmU256::from_u128(17),
                    code: vec![0x00],
                    code_hash: EvmH256::from_bytes(hash.0),
                    storage: vec![(EvmU256::default(), EvmU256::from_u128(100))],
                },
                EvmAccountSnapshot {
                    address: EvmAddress::from_bytes([0x44; 20]),
                    code_hash: EvmH256::from_bytes(keccak256([]).0),
                    balance: EvmU256::from_u128(25),
                    ..Default::default()
                },
            ],
        };
        let execution = EvmExecutionHeader {
            evm_chain_id: EVM_CHAIN_ID,
            state_root: EvmH256::from_bytes(state_root(&seed_cachedb(&snapshot).unwrap()).0),
            evm_total_native_balance: EvmU256::from_u128(42),
            ..Default::default()
        };
        let mut header = Header::from_precomputed_hash(Hash64::default(), vec![]);
        header.version = EVM_HEADER_VERSION;
        header.evm_commitment_root = execution.commitment_root();
        header.finalize();
        let selected = header.hash;
        let base = B256::ZERO;
        let layout = format!("{hash:#x} {base:#x} addressValue");
        let opening = format!("{address:#x} {base:#x}");
        let result = audit_evm(selected, &header, &execution, &snapshot, &layout, &opening).unwrap();
        assert_eq!(result.1, 1);
        assert_eq!(audit_evm(selected, &header, &execution, &snapshot, &layout, &format!(" {opening}  ")).unwrap(), result);
        let frozen = frozen_addresses(&format!("{:#x}", Address::repeat_byte(0x44))).unwrap();
        let fingerprint = |s: &EvmStateSnapshot| {
            let mut e = execution.clone();
            e.state_root = EvmH256::from_bytes(state_root(&seed_cachedb(s).unwrap()).0);
            let h = header.clone().with_evm_commitment(e.commitment_root());
            audit_checkpoint(h.hash, &h, &e, s, &layout, &opening, &frozen).unwrap().2
        };
        let old = fingerprint(&snapshot);
        let mut changed = snapshot.clone();
        changed.accounts[1].nonce += 1;
        assert_ne!(old, fingerprint(&changed));
        changed = snapshot.clone();
        changed.accounts[0].balance = EvmU256::from_u128(18);
        changed.accounts[1].balance = EvmU256::from_u128(24);
        assert_ne!(old, fingerprint(&changed));
        assert!(
            audit_checkpoint(selected, &header, &execution, &snapshot, &layout, &opening, &BTreeSet::from([Address::repeat_byte(99)]))
                .is_err()
        );
        let scalar = format!("{hash:#x} {base:#x} uint256");
        assert_ne!(audit_evm(selected, &header, &execution, &snapshot, &scalar, &opening).unwrap().0, result.0);
        assert!(audit_evm(selected, &header, &execution, &snapshot, &layout, "").is_err());
        let mut altered = execution.clone();
        altered.evm_total_native_balance = EvmU256::from_u128(41);
        assert!(audit_evm(selected, &header, &altered, &snapshot, &layout, &opening).is_err());
        let mut inconsistent = header.clone();
        inconsistent.evm_commitment_root = altered.commitment_root();
        inconsistent.finalize();
        assert!(audit_evm(inconsistent.hash, &inconsistent, &altered, &snapshot, &layout, &opening).is_err());
        let mut wrong_chain = execution.clone();
        wrong_chain.evm_chain_id += 1;
        let other = header.clone().with_evm_commitment(wrong_chain.commitment_root());
        assert!(audit_evm(other.hash, &other, &wrong_chain, &snapshot, &layout, &opening).is_err());
        header.nonce += 1;
        assert!(audit_evm(selected, &header, &execution, &snapshot, &layout, &opening).is_err());
        header.nonce -= 1;
        header.version = EVM_HEADER_VERSION - 1;
        header.finalize();
        assert!(audit_evm(header.hash, &header, &execution, &snapshot, &layout, &opening).is_err());
        header.version = EVM_HEADER_VERSION;
        header.finalize();
        snapshot.accounts[0].balance = EvmU256::from_u128(18);
        snapshot.accounts[1].balance = EvmU256::from_u128(24);
        assert!(audit_evm(selected, &header, &execution, &snapshot, &layout, &opening).is_err());

        // A wrapping sum would match 23 and incorrectly accept this checkpoint.
        snapshot.accounts[0].balance = EvmU256::from_be_bytes([0xff; 32]);
        altered.state_root = EvmH256::from_bytes(state_root(&seed_cachedb(&snapshot).unwrap()).0);
        altered.evm_total_native_balance = EvmU256::from_u128(23);
        let overflow = header.with_evm_commitment(altered.commitment_root());
        assert!(audit_evm(overflow.hash, &overflow, &altered, &snapshot, &layout, &opening).is_err());
    }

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
        assert!(frozen_addresses("").is_err());
        assert!(frozen_addresses(&format!("{spender:#x}\n{owner:#x}")).is_err());
        assert!(frozen_addresses(&format!("{owner:#x}\n{owner:#x}")).is_err());
        for frozen in [owner, spender] {
            let keys = BTreeSet::from([frozen]);
            let (_, old) = reconcile_with_rights(&snapshot, root, &layout, &opening, &keys).unwrap();
            assert_eq!(old.len(), 1);
            let mut altered = snapshot.clone();
            altered.accounts[0].storage[0].1 = EvmU256::from_u128(101);
            let after = state_root(&seed_cachedb(&altered).unwrap());
            let (_, changed) = reconcile_with_rights(&altered, after, &layout, &opening, &keys).unwrap();
            assert_ne!(old, changed);
        }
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
