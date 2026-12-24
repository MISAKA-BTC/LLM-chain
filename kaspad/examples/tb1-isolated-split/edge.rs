//! Fresh isolated standby changes only. Generate every extra recipient here.
//! No supplied address or key, no additional input, fee, or treasury spend.
use super::*;
use kaspa_consensus_core::{
    constants::{MAX_TX_IN_SEQUENCE_NUM, TX_VERSION},
    hashing::{
        sighash::{Mldsa87SigHashReusedValuesUnsync, calc_mldsa87_signature_hash},
        sighash_type::SIG_HASH_ALL,
    },
    subnets::SUBNETWORK_ID_NATIVE,
    tx::{MutableTransaction, TransactionInput, TransactionOutput},
};
use kaspa_txscript::{MLDSA87_TX_CONTEXT, script_builder::ScriptBuilder};
use rand::{RngCore, rngs::OsRng};

// One booking plus four Consistent frames per purpose. G5/G6 carry paid work.
fn width(bond: u32) -> usize {
    if bond < 6 { 5 } else { 13 }
}
const FLOAT: u64 = 155_000_000;
const RESIDENT_ACTIONS: u64 = 490;

pub(super) fn groups(bond: u32) -> Result<&'static [u32]> {
    match bond {
        4 => Ok(&[2, 4]),
        5 => Ok(&[3, 7]),
        6 => Ok(&[5]),
        7 => Ok(&[6]),
        _ => Err("expected standby change for successor funding".into()),
    }
}

pub(super) fn build(
    dir: &Path,
    bond: u32,
    key: &ValidatorKey,
    point: TransactionOutpoint,
    entry: &UtxoEntry,
    calc: &MassCalculator,
    producer: Option<[u8; 64]>,
) -> Result<Transaction> {
    let generations = groups(bond)?;
    if entry.amount != 10_000_000_000 - 652_062
        || entry.block_daa_score == 0
        || point.index != 0
        || entry.script_public_key != p2pkh_mldsa87_spk(&key.reward_spk_payload())
        || entry.is_coinbase
    {
        return Err("unexpected selected standby change".into());
    }
    let n = generations.len() * width(bond);
    if producer.is_some() && bond != 4 {
        return Err("source reserve belongs only to standby 4".into());
    }
    let net = entry.amount - FEE - (n as u64 + u64::from(producer.is_some())) * FLOAT;
    let per = net / OUTPUTS as u64;
    if per <= RESIDENT_ACTIONS * FEE || RESIDENT_ACTIONS + n as u64 > 535 {
        return Err("standby action envelope exceeded".into());
    }
    let mut outputs: Vec<_> = (0..OUTPUTS)
        .map(|i| TransactionOutput::new(per + if i == 0 { net % OUTPUTS as u64 } else { 0 }, entry.script_public_key.clone()))
        .collect();
    for generation in generations {
        let path = dir.join(format!("tb1-edge-generation-{generation}.seed"));
        let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
        let mut seed = Zeroizing::new([0u8; 32]);
        OsRng.try_fill_bytes(seed.as_mut())?;
        let payer = ValidatorKey::from_seed(*seed);
        let script = p2pkh_mldsa87_spk(&payer.reward_spk_payload());
        if outputs.iter().any(|o| o.script_public_key == script) {
            return Err("reused sponsor".into());
        }
        file.write_all(seed.as_ref())?;
        file.sync_all()?;
        File::open(dir)?.sync_all()?;
        outputs.extend((0..width(bond)).map(|_| TransactionOutput::new(FLOAT, script.clone())));
    }
    if let Some(payload) = producer {
        let script = p2pkh_mldsa87_spk(&payload);
        if outputs.iter().any(|o| o.script_public_key == script) {
            return Err("overlapping producer reserve".into());
        }
        outputs.push(TransactionOutput::new(FLOAT, script));
    }
    let input = TransactionInput::new(point, vec![], MAX_TX_IN_SEQUENCE_NUM, 1);
    let tx = Transaction::new(TX_VERSION, vec![input], outputs, 0, SUBNETWORK_ID_NATIVE, 0, vec![]);
    let storage = calc
        .calc_contextual_masses(&PopulatedTransaction::new(&tx, vec![entry.clone()]))
        .ok_or("invalid edge split mass")?
        .storage_mass;
    tx.set_mass(storage);
    let mut probe = tx.clone();
    probe.inputs[0].signature_script = vec![0; 7226];
    let mass = calc
        .calc_contextual_masses(&PopulatedTransaction::new(&probe, vec![entry.clone()]))
        .ok_or("invalid signed split mass")?
        .max(calc.calc_non_contextual_masses(&probe));
    if mass > kaspa_mining::MAXIMUM_STANDARD_TRANSACTION_MASS {
        return Err(format!("edge split exceeds standard mass {mass}, storage {storage}").into());
    }
    let unsigned = MutableTransaction::with_entries(tx, vec![entry.clone()]);
    let digest = calc_mldsa87_signature_hash(&unsigned.as_verifiable(), 0, SIG_HASH_ALL, &Mldsa87SigHashReusedValuesUnsync::new());
    let mut sig = key.sign_with_context(digest.as_byte_slice(), MLDSA87_TX_CONTEXT).to_vec();
    sig.push(SIG_HASH_ALL.to_u8());
    let mut signed = unsigned.tx.clone();
    signed.inputs[0].signature_script = ScriptBuilder::new().add_data(&sig)?.add_data(key.public_key())?.drain();
    signed.finalize();
    let public = libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey::new(key.public_key().try_into()?);
    kaspa_pq_validator_core::palw_carrier::verify_retained_fee_carrier(unsigned.tx, entry.clone(), &public, &signed)?;
    Ok(signed)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn six_independent_sponsor_groups_preserve_resident_and_mass_limits() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let key = ValidatorKey::from_seed([75; 32]);
        let p = &DEVNET_PARAMS;
        let calc =
            MassCalculator::new(p.mass_per_tx_byte, p.mass_per_script_pub_key_byte, p.mass_per_sig_op, p.storage_mass_parameter);
        let mut scripts = vec![];
        for bond in 4..8 {
            let point = TransactionOutpoint::new(kaspa_consensus_core::Hash64::from_bytes([bond as u8; 64]), 0);
            let entry = UtxoEntry::new(9_999_347_938, p2pkh_mldsa87_spk(&key.reward_spk_payload()), 12, false);
            let reserve = tempfile::tempdir()?;
            let pay = ValidatorKey::from_seed([76; 32]).reward_spk_payload();
            let funded = build(reserve.path(), bond, &key, point, &entry, &calc, Some(pay));
            if bond == 4 {
                let paid = funded?;
                assert_eq!(paid.outputs.len(), 27);
                assert_eq!(paid.outputs[26], TransactionOutput::new(FLOAT, p2pkh_mldsa87_spk(&pay)));
                assert_eq!(paid.outputs.iter().map(|o| o.value).sum::<u64>() + FEE, entry.amount);
                assert!(paid.outputs[..OUTPUTS].iter().all(|o| o.value > RESIDENT_ACTIONS * FEE));
            } else {
                assert!(funded.is_err());
            }
            let tx = build(tmp.path(), bond, &key, point, &entry, &calc, None)?;
            assert_eq!(tx.outputs.iter().map(|o| o.value).sum::<u64>() + FEE, entry.amount);
            assert_eq!(tx.outputs.len(), OUTPUTS + width(bond) * groups(bond)?.len());
            assert!(
                tx.outputs[..OUTPUTS]
                    .iter()
                    .all(|o| o.value > RESIDENT_ACTIONS * FEE && o.script_public_key == entry.script_public_key)
            );
            let mass = calc
                .calc_contextual_masses(&PopulatedTransaction::new(&tx, vec![entry.clone()]))
                .unwrap()
                .max(calc.calc_non_contextual_masses(&tx));
            eprintln!("bond={bond} mass={mass}");
            assert!(mass <= kaspa_mining::MAXIMUM_STANDARD_TRANSACTION_MASS);
            for (slot, generation) in groups(bond)?.iter().enumerate() {
                let mut seed = Zeroizing::new([0u8; 32]);
                File::open(tmp.path().join(format!("tb1-edge-generation-{generation}.seed")))?.read_exact(seed.as_mut())?;
                let script = p2pkh_mldsa87_spk(&ValidatorKey::from_seed(*seed).reward_spk_payload());
                assert!(!scripts.contains(&script));
                let start = OUTPUTS + slot * width(bond);
                assert!(tx.outputs[start..start + width(bond)].iter().all(|o| o.script_public_key == script && o.value == FLOAT));
                scripts.push(script);
            }
            assert!(build(tmp.path(), bond, &key, point, &entry, &calc, None).is_err());
        }
        assert_eq!(scripts.len(), 6);
        assert!(groups(3).is_err() && groups(8).is_err());
        Ok(())
    }
}
