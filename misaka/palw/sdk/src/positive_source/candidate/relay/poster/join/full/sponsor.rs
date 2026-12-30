//! The accepted transaction, not a later fee coin discovery, supplies
//! every input. Replay ordinary scripts against its selected parent. The
//! intra-block reservation overlay still belongs to the native validator.
use super::*;
use kaspa_consensus_core::{
    constants::{SEQUENCE_LOCK_TIME_DISABLED, SEQUENCE_LOCK_TIME_MASK},
    dns_finality::coinbase_spend_settled,
    hashing::sighash::{Mldsa87SigHashReusedValuesUnsync, SigHashReusedValuesUnsync},
    mass::MassCalculator,
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    pq_accounts::{auth_limits, internal_address, native},
    tx::PopulatedTransaction,
};
use kaspa_txscript::{
    ScriptPolicy, SigCacheKey, TxScriptEngine,
    caches::Cache,
    script_class::{ScriptClass, parse_evm_deposit_lock},
};

fn windows(tx: &Transaction, entries: &[UtxoEntry], daa: u64, maturity: u64) -> io::Result<()> {
    if tx.inputs.is_empty() || tx.inputs.len() != entries.len() {
        return Err(missing());
    }
    let mut points = Vec::new();
    points.try_reserve_exact(entries.len()).map_err(|_| missing())?;
    for (input, entry) in tx.inputs.iter().zip(entries) {
        let age = daa.checked_sub(entry.block_daa_score).ok_or_else(missing)?;
        // The consensus path supplies no node-local DNS acceleration.
        if entry.amount == 0
            || entry.is_coinbase && !coinbase_spend_settled(entry.block_daa_score, daa, maturity, None)
            || input.sequence & SEQUENCE_LOCK_TIME_DISABLED == 0 && age < (input.sequence & SEQUENCE_LOCK_TIME_MASK)
        {
            return Err(missing());
        }
        points.push(input.previous_outpoint);
    }
    points.sort_unstable_by_key(|p| (p.transaction_id.as_bytes(), p.index));
    if points.windows(2).any(|w| w[0] == w[1]) {
        return Err(missing());
    }
    Ok(())
}

fn scripts(tx: &PopulatedTransaction<'_>, daa: u64, pq: bool, registry: Option<&PalwKernelRouteStateV1>) -> io::Result<usize> {
    let policy = if registry.is_some() || pq { ScriptPolicy::PQ_ONLY } else { ScriptPolicy::LEGACY };
    let sig_cache = Cache::<SigCacheKey, bool>::new(0);
    let legacy = SigHashReusedValuesUnsync::new();
    let registered = Mldsa87SigHashReusedValuesUnsync::new();
    let mut registered_sponsors = 0;
    for (index, (input, entry)) in tx.tx.inputs.iter().zip(&tx.entries).enumerate() {
        let script = &entry.script_public_key;
        let lock = if policy.pq_only {
            let class = ScriptClass::from_script(script);
            if class == ScriptClass::EvmDepositLock {
                Some(parse_evm_deposit_lock(script).filter(|v| daa >= v.timeout_daa_score).ok_or_else(missing)?)
            } else if class.is_pq_standard() {
                None
            } else {
                return Err(missing());
            }
        } else {
            None
        };
        if let Some(registry) = registry {
            let network = Hash64::from_bytes(registry.header.policy.network_domain);
            let owner = p2pkh_mldsa87_payload(lock.as_ref().map_or(script, |v| &v.refund_script_public_key)).ok_or_else(missing)?;
            if let Some(account) = registry.pq_account(owner, internal_address(network, owner)).map_err(|_| missing())? {
                auth_limits::registered_input(input, account.require_both_for_spend).map_err(|_| missing())?;
                if !native::verify(account, native::digest(network, tx, index, &registered), &input.signature_script) {
                    return Err(missing());
                }
                registered_sponsors += usize::from(index != 0);
                continue;
            }
        }
        // The caller already verified the exact P2PKH relay template,
        // signature and unlock bytes of input zero. Only ordinary suffix
        // inputs may carry a different signer or script.
        if index != 0 {
            TxScriptEngine::from_transaction_input(tx, input, index, entry, &legacy, &sig_cache)
                .with_script_policy(policy)
                .execute()
                .map_err(|_| missing())?;
        }
    }
    Ok(registered_sponsors)
}

pub(super) fn verify(
    params: &Params,
    before: &PalwStateCarriageVerifiedV1,
    daa: u64,
    tx: &Transaction,
    entries: Vec<UtxoEntry>,
) -> io::Result<(usize, usize)> {
    windows(tx, &entries, daa, params.coinbase_spend_maturity())?;
    let populated = PopulatedTransaction::new(tx, entries);
    let mass = MassCalculator::new_with_consensus_params(params).calc_contextual_masses(&populated).ok_or_else(missing)?;
    if mass.storage_mass != tx.mass() {
        return Err(missing());
    }
    let registry = if params.native_pq_launch().is_some_and(|rules| daa >= rules.activation_daa) {
        let registry = before.state.kernel_route_state_v1().ok_or_else(missing)?;
        if !registry.pq_normal_active(daa).map_err(|_| missing())? {
            return Err(missing());
        }
        Some(registry)
    } else {
        None
    };
    let registered = scripts(&populated, daa, params.is_pq_active(daa), registry)?;
    Ok((tx.inputs.len() - 1, registered))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> (Transaction, Vec<UtxoEntry>) {
        let inputs =
            [1, 2, 3].map(|n| TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(n), 0), vec![], 0, 1)).to_vec();
        let owner = p2pkh_mldsa87_spk(&Hash64::from_u64_word(4).as_bytes());
        let entries = vec![
            UtxoEntry::new(90, owner.clone(), 5, false),
            UtxoEntry::new(10, owner.clone(), 10, true),
            UtxoEntry::new(10, owner.clone(), 19, false),
        ];
        let tx = Transaction::new(
            TX_VERSION,
            inputs,
            vec![TransactionOutput::new(90, owner)],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            assignment_relay_payload_v2(AssignmentId(Digest([8; 64]))).to_vec(),
        );
        (tx, entries)
    }

    #[test]
    fn join_full_enforces_each_historical_sponsor_clock_and_unique_point() {
        let (mut tx, coins) = example();
        assert!(windows(&tx, &coins, 19, 10).is_err());
        assert!(windows(&tx, &coins[..2], 20, 10).is_err());
        tx.inputs[2].sequence = 1;
        windows(&tx, &coins, 20, 10).unwrap();
        tx.inputs[2].sequence = 2;
        assert!(windows(&tx, &coins, 20, 10).is_err());
        tx.inputs[2].sequence |= SEQUENCE_LOCK_TIME_DISABLED;
        windows(&tx, &coins, 20, 10).unwrap();
        assert!(windows(&tx, &coins, 18, 0).is_err());
        tx.inputs[2].previous_outpoint = tx.inputs[0].previous_outpoint;
        assert!(windows(&tx, &coins, 20, 10).is_err());
    }

    #[test]
    fn join_full_replays_all_ordinary_sponsor_scripts_on_the_signed_transaction() {
        use kaspa_consensus_core::hashing::{sighash::calc_mldsa87_signature_hash, sighash_type::SIG_HASH_ALL};
        use kaspa_txscript::{MLDSA87_TX_CONTEXT, script_builder::ScriptBuilder};
        use libcrux_ml_dsa::ml_dsa_87;
        let (mut tx, mut entries) = example();
        let pair = ml_dsa_87::generate_key_pair([15; 32]);
        let key = pair.verification_key.as_slice();
        for entry in &mut entries[1..] {
            entry.script_public_key = p2pkh_mldsa87_spk(&kaspa_hashes::blake2b_512_address_payload(key).as_bytes());
        }
        let cache = Mldsa87SigHashReusedValuesUnsync::new();
        let unsigned = PopulatedTransaction::new(&tx, entries.clone());
        let hashes = [1, 2].map(|i| calc_mldsa87_signature_hash(&unsigned, i, SIG_HASH_ALL, &cache));
        for (input, digest) in tx.inputs[1..].iter_mut().zip(hashes) {
            let sig = ml_dsa_87::sign(&pair.signing_key, digest.as_byte_slice(), MLDSA87_TX_CONTEXT, [2; 32]).unwrap();
            let mut data = sig.as_ref().to_vec();
            data.push(SIG_HASH_ALL.to_u8());
            input.signature_script = ScriptBuilder::new().add_data(&data).unwrap().add_data(key).unwrap().drain();
        }
        tx.finalize();
        let verify = |tx: &Transaction, coins: Vec<UtxoEntry>| scripts(&PopulatedTransaction::new(tx, coins), 20, true, None);
        assert_eq!(verify(&tx, entries.clone()).unwrap(), 0);
        let mut changed = entries.clone();
        changed[2].amount += 1;
        assert!(verify(&tx, changed).is_err());
        tx.inputs[2].signature_script.clear();
        tx.finalize();
        assert!(verify(&tx, entries).is_err());
    }
}
