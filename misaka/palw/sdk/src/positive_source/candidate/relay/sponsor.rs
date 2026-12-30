//! The accepted transaction, not a later fee coin discovery, supplies
//! every input. Replay ordinary scripts against its selected parent.
//! Selected locks and same-block funding are rechecked separately.
pub(super) mod reservations;
use super::*;
use kaspa_consensus_core::{
    constants::{SEQUENCE_LOCK_TIME_DISABLED, SEQUENCE_LOCK_TIME_MASK},
    dns_finality::coinbase_spend_settled,
    hashing::sighash::{Mldsa87SigHashReusedValuesUnsync, SigHashReusedValuesUnsync},
    mass::MassCalculator,
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    palw_positive_assignment_funds_v2::assignment_tx_precedes_v2,
    palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    pq_accounts::{auth_limits, internal_address, native},
    tx::PopulatedTransaction,
};
use kaspa_txscript::{
    ScriptPolicy, SigCacheKey, TxScriptEngine,
    caches::Cache,
    script_class::{ScriptClass, parse_evm_deposit_lock},
};

use misaka_palw_positive_contract::rows::AcceptedOrigin;

pub(super) fn order(created: AcceptedOrigin, registered: AcceptedOrigin, payment: AcceptedOrigin) -> io::Result<()> {
    // The next registration may follow the previous spend in one block.
    // It cannot share the block of the payment which binds it.
    if !assignment_tx_precedes_v2(created, registered)
        || !registered.in_earlier_block_than(payment)
        || registered.event_ordinal != 0
        || registered.accepted_tx_ordinal == 0
    {
        return Err(held());
    }
    Ok(())
}

// Each account checks the original bound reservation. At the
// intervening debit only binding may change, including on a late read.
pub(super) fn installed(pending: &mut Custody, bound: &Custody) -> io::Result<()> {
    if pending.binding.replace(bound.binding.ok_or_else(held)?).is_some() || *pending != *bound {
        return Err(held());
    }
    Ok(())
}

/// Only Full has already checked a bound relay signature at input zero.
/// Ordinary partial payments have no such exemption.
#[derive(Copy, Clone)]
pub(super) enum Inputs {
    BoundRelay,
    All,
}

fn active(params: &Params, daa: u64) -> bool {
    params.native_pq_launch().is_some_and(|rules| daa >= rules.activation_daa)
}

// Reopen the parent for existing obligations even when native PQ was
// not active. The registry itself remains gated by its original DAA.
pub(super) async fn required_parent(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    slot: &Position,
) -> io::Result<Box<PalwStateCarriageVerifiedV1>> {
    let (view, header) = Box::pin(registration::checkpoint(client, params, slot.accepting_block)).await?;
    if header.daa_score != slot.accepted_daa || header.blue_score != slot.accepted_blue_score || view.parent_daa > slot.accepted_daa {
        return Err(held());
    }
    Ok(Box::new(view))
}

fn registry<'a>(
    params: &Params,
    before: Option<&'a PalwStateCarriageVerifiedV1>,
    daa: u64,
) -> io::Result<Option<&'a PalwKernelRouteStateV1>> {
    if !active(params, daa) {
        return Ok(None);
    }
    let route = before.and_then(|view| view.state.kernel_route_state_v1()).ok_or_else(missing_history)?;
    if !route.pq_normal_active(daa).map_err(|_| held())? {
        return Err(held());
    }
    Ok(Some(route))
}

// The wallet reconstructs and verifies exact P2PKH ALL unlocks for
// cooperative payments and saved registrations. Such unlocks cannot
// satisfy a registered native witness. Check every owner, not only #0.
pub(super) fn raw_owners(
    params: &Params,
    before: Option<&PalwStateCarriageVerifiedV1>,
    daa: u64,
    entries: &[UtxoEntry],
) -> io::Result<()> {
    if let Some(route) = registry(params, before, daa)? {
        let network = Hash64::from_bytes(route.header.policy.network_domain);
        for entry in entries {
            let owner = p2pkh_mldsa87_payload(&entry.script_public_key).ok_or_else(held)?;
            if route.pq_account(owner, internal_address(network, owner)).map_err(|_| held())?.is_some() {
                return Err(held());
            }
        }
    }
    Ok(())
}

pub(super) fn windows(tx: &Transaction, entries: &[UtxoEntry], daa: u64, maturity: u64) -> io::Result<()> {
    if tx.inputs.is_empty() || tx.inputs.len() != entries.len() {
        return Err(held());
    }
    let mut points = Vec::new();
    points.try_reserve_exact(entries.len()).map_err(|_| held())?;
    for (input, entry) in tx.inputs.iter().zip(entries) {
        let age = daa.checked_sub(entry.block_daa_score).ok_or_else(held)?;
        // The consensus path supplies no node-local DNS acceleration.
        if entry.amount == 0
            || entry.is_coinbase && !coinbase_spend_settled(entry.block_daa_score, daa, maturity, None)
            || input.sequence & SEQUENCE_LOCK_TIME_DISABLED == 0 && age < (input.sequence & SEQUENCE_LOCK_TIME_MASK)
        {
            return Err(held());
        }
        points.push(input.previous_outpoint);
    }
    points.sort_unstable_by_key(|p| (p.transaction_id.as_bytes(), p.index));
    if points.windows(2).any(|w| w[0] == w[1]) {
        return Err(held());
    }
    Ok(())
}

fn scripts(
    tx: &PopulatedTransaction<'_>,
    daa: u64,
    pq: bool,
    registry: Option<&PalwKernelRouteStateV1>,
    inputs: Inputs,
) -> io::Result<usize> {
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
                Some(parse_evm_deposit_lock(script).filter(|v| daa >= v.timeout_daa_score).ok_or_else(held)?)
            } else if class.is_pq_standard() {
                None
            } else {
                return Err(held());
            }
        } else {
            None
        };
        if let Some(registry) = registry {
            let network = Hash64::from_bytes(registry.header.policy.network_domain);
            let owner = p2pkh_mldsa87_payload(lock.as_ref().map_or(script, |v| &v.refund_script_public_key)).ok_or_else(held)?;
            if let Some(account) = registry.pq_account(owner, internal_address(network, owner)).map_err(|_| held())? {
                auth_limits::registered_input(input, account.require_both_for_spend).map_err(|_| held())?;
                if !native::verify(account, native::digest(network, tx, index, &registered), &input.signature_script) {
                    return Err(held());
                }
                registered_sponsors += usize::from(index != 0);
                continue;
            }
        }
        if index != 0 || matches!(inputs, Inputs::All) {
            TxScriptEngine::from_transaction_input(tx, input, index, entry, &legacy, &sig_cache)
                .with_script_policy(policy)
                .execute()
                .map_err(|_| held())?;
        }
    }
    Ok(registered_sponsors)
}

pub(super) fn verify(
    params: &Params,
    before: Option<&PalwStateCarriageVerifiedV1>,
    daa: u64,
    tx: &Transaction,
    entries: Vec<UtxoEntry>,
    inputs: Inputs,
) -> io::Result<(usize, usize)> {
    windows(tx, &entries, daa, params.coinbase_spend_maturity())?;
    if tx.payload.starts_with(&[1, 0, 176, 2, 0, 1, 0, 12]) {
        reservations::debit_services(params, before.ok_or_else(missing_history)?, daa, tx)?;
    }
    let populated = PopulatedTransaction::new(tx, entries);
    let mass = MassCalculator::new_with_consensus_params(params).calc_contextual_masses(&populated).ok_or_else(held)?;
    if mass.storage_mass != tx.mass() {
        return Err(held());
    }
    let registered = scripts(&populated, daa, params.is_pq_active(daa), registry(params, before, daa)?, inputs)?;
    Ok((tx.inputs.len() - 1, registered))
}

pub(super) fn wallet_debit(
    params: &Params,
    before: &PalwStateCarriageVerifiedV1,
    daa: u64,
    tx: &Transaction,
    entries: &[UtxoEntry],
) -> io::Result<()> {
    reservations::debit_services(params, before, daa, tx)?;
    raw_owners(params, Some(before), daa, entries)
}

// Saved wallet registrations commit to the ordinary fee partition.
// A historical registration with a mandatory burn uses the general path.
pub(super) fn wallet_registration(
    params: &Params,
    before: &PalwStateCarriageVerifiedV1,
    daa: u64,
    tx: &Transaction,
    entries: &[UtxoEntry],
) -> io::Result<()> {
    if reservations::registration_burn(params, &before.state, daa, tx)? != 0 {
        return Err(held());
    }
    raw_owners(params, Some(before), daa, entries)
}

// A historical registration can have multiple sponsors and arbitrary
// ordinary change. Only a saved wallet plan prescribes a single ALL input.
// The gross debit is observable from its inputs and outputs. Do not invent
// a mandatory burn or credited tip if the archive has no fee partition.
fn gross_fee(entries: &[UtxoEntry], outputs: &[TransactionOutput], quote: u64, archived: Option<Fees>) -> io::Result<u64> {
    let gross = entries
        .iter()
        .try_fold(0u64, |n, e| n.checked_add(e.amount))
        .filter(|&n| n <= kaspa_consensus_core::constants::MAX_SOMPI)
        .ok_or_else(held)?;
    let fee = outputs.iter().try_fold(gross, |n, out| n.checked_sub(out.value).filter(|_| out.value != 0)).ok_or_else(held)?;
    if quote == 0 || fee < quote || archived.is_some_and(|fees| fees.gross_fee() != fee || fees.relay_charge() != quote) {
        return Err(held());
    }
    Ok(fee)
}

pub(super) async fn registered_carrier(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    pin: (Hash64, u64, u64),
    auth: &Authorization,
    custody: &Custody,
    archived: Option<Fees>,
) -> io::Result<()> {
    registered_carrier_with(client, params, pin, auth, custody, archived, |_, _| Ok(())).await
}

pub(super) async fn registered_carrier_with(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    pin: (Hash64, u64, u64),
    auth: &Authorization,
    custody: &Custody,
    archived: Option<Fees>,
    reserve: impl FnOnce(&Transaction, &Vec<UtxoEntry>) -> io::Result<()>,
) -> io::Result<()> {
    let at = auth.origin;
    if at.event_ordinal != 0 {
        return Err(held());
    }
    let slot = Position {
        accepting_block: Hash64::from_bytes(at.accepting_block.0),
        transaction: Hash64::from_bytes(at.carrier_transaction.0),
        accepted_daa: at.accepted_daa,
        accepted_blue_score: at.accepted_blue_score,
        tx_ordinal: at.accepted_tx_ordinal,
    };
    let before = Box::pin(required_parent(client, params, &slot)).await?;
    let scope = Some(InputScope::HistoricalCase(auth.physical.max_frame_bytes));
    Box::pin(accepted_with_scope(client, params, pin, &slot, scope, |carrier, tx, entries| {
        if carrier.as_bytes() != at.carrier_block.0 || !funding_relay_carrier_matches_v2(&custody.registration_body(auth), &tx.payload)
        {
            return Err(held());
        }
        reserve(tx, &entries)?;
        let gross = gross_fee(&entries, &tx.outputs, auth.quote.fee, archived)?;
        let burn = reservations::registration_burn(params, &before.state, at.accepted_daa, tx)?;
        reservations::charge(gross, burn, auth.quote.fee, archived)?;
        verify(params, Some(&before), at.accepted_daa, tx, entries, Inputs::All)?;
        Ok(())
    }))
    .await?;
    Ok(())
}

#[test]
fn historical_registration_reconciles_all_sponsors_and_change_without_assuming_the_fee_partition() {
    let key = p2pkh_mldsa87_spk(&Hash64::from_u64_word(6).as_bytes());
    let entries = [UtxoEntry::new(15, key.clone(), 5, false), UtxoEntry::new(9, key.clone(), 6, false)];
    let mut change = [TransactionOutput::new(4, key.clone()), TransactionOutput::new(7, key)];
    let fees = Fees::new(13, 1, 11, 11).unwrap().plan_registration_charge(9).unwrap();
    assert_eq!(gross_fee(&entries, &change, 9, Some(fees)).unwrap(), 13);
    assert_eq!(gross_fee(&entries, &[], 24, None).unwrap(), 24);
    assert!(gross_fee(&entries, &change, 10, Some(fees)).is_err());
    assert!(gross_fee(&entries, &change, 14, None).is_err());
    assert!(gross_fee(&entries[..1], &change, 9, None).is_err());
    change[1].value += 1;
    assert!(gross_fee(&entries, &change, 9, Some(fees)).is_err());
    assert_eq!(gross_fee(&entries, &change, 9, None).unwrap(), 12);
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_positive_relay_signature_v2::assignment_relay_payload_v2;
    use misaka_palw_positive_contract::{assignment::AssignmentId, identity::Digest};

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
    fn historical_all_wallet_inputs_require_the_registry_at_their_own_activation_boundary() {
        use kaspa_consensus_core::config::params::{SIMNET_PARAMS, pq_fence::NativePqV1};
        let mut params = SIMNET_PARAMS;
        params.native_pq_v1 = Some(NativePqV1 { activation_daa: 20, recovery_generation: 1, recovery_roster: &[] });
        let (_, entries) = example();
        raw_owners(&params, None, 19, &entries).unwrap();
        assert!(source_history_unavailable(&raw_owners(&params, None, 20, &entries).unwrap_err()));
    }

    fn signed_example(first: usize) -> (Transaction, Vec<UtxoEntry>) {
        use kaspa_consensus_core::hashing::{sighash::calc_mldsa87_signature_hash, sighash_type::SIG_HASH_ALL};
        use kaspa_txscript::{MLDSA87_TX_CONTEXT, script_builder::ScriptBuilder};
        use libcrux_ml_dsa::ml_dsa_87;
        let (mut tx, mut entries) = example();
        let pair = ml_dsa_87::generate_key_pair([15; 32]);
        let key = pair.verification_key.as_slice();
        entries[1].is_coinbase = false;
        for entry in &mut entries[first..] {
            entry.script_public_key = p2pkh_mldsa87_spk(&kaspa_hashes::blake2b_512_address_payload(key).as_bytes());
        }
        let cache = Mldsa87SigHashReusedValuesUnsync::new();
        let unsigned = PopulatedTransaction::new(&tx, entries.clone());
        let hashes = (first..3).map(|i| calc_mldsa87_signature_hash(&unsigned, i, SIG_HASH_ALL, &cache)).collect::<Vec<_>>();
        for (input, digest) in tx.inputs[first..].iter_mut().zip(hashes) {
            let sig = ml_dsa_87::sign(&pair.signing_key, digest.as_byte_slice(), MLDSA87_TX_CONTEXT, [2; 32]).unwrap();
            let mut data = sig.as_ref().to_vec();
            data.push(SIG_HASH_ALL.to_u8());
            input.signature_script = ScriptBuilder::new().add_data(&data).unwrap().add_data(key).unwrap().drain();
        }
        tx.finalize();
        (tx, entries)
    }

    #[test]
    fn partial_history_replays_the_debit_script_and_storage_mass_before_advancing() {
        use kaspa_consensus_core::config::params::SIMNET_PARAMS;
        let mut params = SIMNET_PARAMS;
        params.native_pq_v1 = None;
        params.evm_pq_launch = None;
        let (mut tx, entries) = signed_example(0);
        let mass = MassCalculator::new_with_consensus_params(&params)
            .calc_contextual_masses(&PopulatedTransaction::new(&tx, entries.clone()))
            .unwrap()
            .storage_mass;
        let parent = PalwStateCarriageVerifiedV1 {
            state: kaspa_consensus_core::palw_state_v2::PalwChainStateV2::genesis(),
            carriage: Vec::new(),
            state_root: Hash64::default(),
            committed_root: Hash64::default(),
            parent: Hash64::from_u64_word(7),
            parent_daa: 19,
        };
        let check = |tx: &Transaction| verify(&params, Some(&parent), 20, tx, entries.clone(), Inputs::All);
        tx.set_mass(mass);
        assert!(source_history_unavailable(&verify(&params, None, 20, &tx, entries.clone(), Inputs::All).unwrap_err()));
        assert_eq!(check(&tx).unwrap(), (2, 0));
        tx.set_mass(mass ^ 1);
        assert!(check(&tx).is_err());
        tx.set_mass(mass);
        tx.inputs[0].signature_script.clear();
        tx.finalize();
        assert!(check(&tx).is_err());
    }

    #[test]
    fn join_full_replays_all_ordinary_sponsor_scripts_on_the_signed_transaction() {
        let (mut tx, entries) = signed_example(1);
        let verify = |tx: &Transaction, coins: Vec<UtxoEntry>| {
            scripts(&PopulatedTransaction::new(tx, coins), 20, true, None, Inputs::BoundRelay)
        };
        assert_eq!(verify(&tx, entries.clone()).unwrap(), 0);
        // The same two valid sponsors cannot make an unsigned C debit valid.
        assert!(scripts(&PopulatedTransaction::new(&tx, entries.clone()), 20, true, None, Inputs::All).is_err());
        let mut changed = entries.clone();
        changed[2].amount += 1;
        assert!(verify(&tx, changed).is_err());
        tx.inputs[2].signature_script.clear();
        tx.finalize();
        assert!(verify(&tx, entries).is_err());
    }
}
