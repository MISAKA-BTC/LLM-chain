//! Offline only. After checking all four peers and excluding pending spends
//! and existing mandates, stage one self-split in the fresh session directory.
//! No RPC, alternate recipient, arbitrary input or retry signing path.
use kaspa_consensus_core::{
    config::{genesis::DEVNET_GENESIS, paid_devnet::GenesisManifest, params::DEVNET_PARAMS},
    mass::MassCalculator,
    mldsa87_primitives::p2pkh_mldsa87_spk,
    tx::{PopulatedTransaction, Transaction, TransactionOutpoint, UtxoEntry},
};
use kaspa_pq_validator_core::ValidatorKey;
use kaspa_rpc_core::RpcTransaction;
use std::{
    error::Error,
    fs::{File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
};
use zeroize::Zeroizing;

const FEE: u64 = 1_000_000;
const OUTPUTS: usize = 16;
type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn stage(dir: &Path, point: TransactionOutpoint, entry: UtxoEntry, mut input: impl Read) -> Result<()> {
    if dir.canonicalize()? != dir || dir.metadata()?.permissions().mode() & 0o077 != 0 || !dir.is_dir() {
        return Err("expected an absolute private session directory".into());
    }
    if !(41..49).contains(&point.index) || entry.amount != 10_000_000_000 || entry.is_coinbase || entry.block_daa_score != 0 {
        return Err("expected an intact operating float".into());
    }
    let mut seed = Zeroizing::new([0u8; 32]);
    input.read_exact(seed.as_mut())?;
    if input.read(&mut [0])? != 0 {
        return Err("expected one raw seed".into());
    }
    let key = ValidatorKey::from_seed(*seed);
    if entry.script_public_key != p2pkh_mldsa87_spk(&key.reward_spk_payload()) {
        return Err("wrong owner for private float".into());
    }
    // Reserve the outpoint durably before signing. An empty or partial file
    // after a crash blocks further signatures and must never be submitted.
    let path = dir.join(format!("tb1-split-{}-{}.json", point.transaction_id, point.index));
    let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    file.sync_all()?;
    File::open(dir)?.sync_all()?;
    let p = &DEVNET_PARAMS;
    let mut tx = key.build_funded_split_tx(point, &entry, FEE, OUTPUTS, p.storage_mass_parameter)?;
    tx.finalize();
    let calc = MassCalculator::new(p.mass_per_tx_byte, p.mass_per_script_pub_key_byte, p.mass_per_sig_op, p.storage_mass_parameter);
    let contextual = calc.calc_contextual_masses(&PopulatedTransaction::new(&tx, vec![entry.clone()])).ok_or("invalid split mass")?;
    let mass = contextual.max(calc.calc_non_contextual_masses(&tx));
    if mass > kaspa_mining::MAXIMUM_STANDARD_TRANSACTION_MASS
        || contextual.storage_mass != tx.mass()
        || tx.outputs.len() != OUTPUTS
        || tx
            .outputs
            .iter()
            .any(|o| o.value != (entry.amount - FEE) / OUTPUTS as u64 || o.script_public_key != entry.script_public_key)
    {
        return Err("split differs from private fee plan".into());
    }
    let packet = serde_json::json!({"transactionId": tx.id(), "transaction": RpcTransaction::from(&tx),
                                   "feeSompi": FEE, "mass": mass});
    let restored = Transaction::try_from(serde_json::from_value::<RpcTransaction>(packet["transaction"].clone())?)?;
    if restored.id() != tx.id() || restored.mass() != tx.mass() || restored.inputs != tx.inputs || restored.outputs != tx.outputs {
        return Err("native split RPC round trip failed".into());
    }
    file.write_all(&serde_json::to_vec(&packet)?)?;
    file.sync_all()?;
    Ok(())
}

fn main() -> Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let [manifest, pin, genesis, bond] = args.as_slice() else {
        return Err("expected ABSOLUTE_MANIFEST SHA256 DEVNET_GENESIS BOND and owner seed on stdin".into());
    };
    let path = Path::new(manifest);
    let profile = GenesisManifest::load_pinned("devnet-1", path, pin)?;
    let block = profile.genesis()?;
    if path.canonicalize()? != path
        || block.hash.to_string() != *genesis
        || !block.coinbase_payload.strip_prefix(DEVNET_GENESIS.coinbase_payload).is_some_and(|p| p.starts_with(b"MSKPDV02"))
    {
        return Err("expected pinned MSKPDV02 genesis".into());
    }
    let bond = bond.parse::<u32>()?;
    if bond >= 8 {
        return Err("unknown private bond".into());
    }
    let (point, entry) = profile.utxos().into_iter().find(|(point, _)| point.index == 41 + bond).ok_or("missing float")?;
    stage(path.parent().ok_or("missing session directory")?, point, entry, std::io::stdin().lock())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offline_self_split_is_exclusive_and_round_trips() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path().canonicalize()?;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
        let seed = [23; 32];
        let key = ValidatorKey::from_seed(seed);
        let entry = UtxoEntry::new(10_000_000_000, p2pkh_mldsa87_spk(&key.reward_spk_payload()), 0, false);
        let mut point = TransactionOutpoint::new(kaspa_consensus_core::Hash64::from_bytes([5; 64]), 40);
        assert!(stage(&dir, point, entry.clone(), &seed[..]).is_err());
        point.index = 41;
        assert!(stage(&dir, point, entry.clone(), &[1; 32][..]).is_err());
        assert_eq!(dir.read_dir()?.count(), 0);
        stage(&dir, point, entry.clone(), &seed[..])?;
        let path = dir.read_dir()?.next().unwrap()?.path();
        let original = std::fs::read(&path)?;
        let packet: serde_json::Value = serde_json::from_slice(&original)?;
        assert_eq!(packet["transaction"]["outputs"][15]["value"], 624937500);
        assert_eq!(packet["transaction"]["inputs"][0]["previousOutpoint"]["index"], 41);
        assert!(stage(&dir, point, entry.clone(), &seed[..]).is_err());
        assert_eq!(std::fs::read(&path)?, original);
        File::create(&path)?;
        assert!(stage(&dir, point, entry, &seed[..]).is_err());
        assert_eq!(path.metadata()?.len(), 0);
        Ok(())
    }
}
