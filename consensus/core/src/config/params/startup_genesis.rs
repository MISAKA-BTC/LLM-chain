//! RFC-0001 §§9.3–9.4, RFC-0018. The ceremony produces candidate pins,
//! startup only verifies the shipped pins. Neither path authorizes a release.
use super::{
    MAINNET_PARAMS, PALW_MAINNET_GENESIS_ARTIFACT_ROOT, PALW_MAINNET_GENESIS_BONDS, PALW_RC_GENESIS_BONDS, PALW_T12_GENESIS_BONDS,
    PalwRcGenesisBondCard as Card, Params,
};
use crate::{
    Hash64,
    config::{genesis::*, premine::*},
    mldsa87_primitives::{MLDSA87_PUBKEY_LEN, p2pkh_mldsa87_payload},
    network::{NetworkId, NetworkType},
    palw_fp_devnet_v3::PalwGenesisBondSpecV1 as Bond,
    palw_mode_v2::{PalwConsensusMode, PalwConsensusParamsV2, PalwModeV2Error},
    palw_state_v2::{PalwBondKeyV2, PalwConsensusObjectV2 as Object},
    utxo::utxo_collection::UtxoCollection,
};
use std::collections::HashSet;

fn bond(net: NetworkId, card: &Card) -> Bond {
    Bond {
        bond: PalwBondKeyV2(premine_outpoint_for(net, card.premine_index)),
        pubkey: card.bond_pubkey.to_vec(),
        operator_pubkey: card.operator_pubkey.to_vec(),
        payout_payload: Hash64::from_bytes(card.payout_payload),
    }
}

pub(super) fn funding(net: NetworkId, cards: &[Card], amount: Option<u64>) -> Result<(Vec<Bond>, UtxoCollection), String> {
    let outputs = if net == super::t13::NETWORK {
        checked_t13_premine(super::t13::approved()?)?
    } else { checked_mainnet_premine(net, cards, amount)? };
    let mut keys = HashSet::new();
    let mut bonds = Vec::with_capacity(cards.len());
    for card in cards {
        for key in [card.bond_pubkey, card.operator_pubkey] {
            if key.len() != MLDSA87_PUBKEY_LEN || key.iter().all(|b| *b == 0) || !keys.insert(key) {
                return Err(format!("missing, invalid or duplicate Mainnet Genesis key at bond #{}", card.premine_index));
            }
        }
        // The genesis float pays the registered script. The ordinary panel
        // spends it under the bond key (palw_panel::fee_script). Post-genesis
        // registrations with independent cold payout arrangements are separate.
        if kaspa_hashes::blake2b_512_address_payload(card.bond_pubkey).as_bytes() != card.payout_payload {
            return Err(format!("Genesis bond #{} cannot spend its fee float", card.premine_index));
        }
        let reused_test_key = PALW_RC_GENESIS_BONDS
            .iter()
            .chain(PALW_T12_GENESIS_BONDS)
            .chain(PALW_MAINNET_GENESIS_BONDS.iter().filter(|_| net == super::t13::NETWORK))
            .any(|test| [card.bond_pubkey, card.operator_pubkey].iter().any(|&k| k == test.bond_pubkey || k == test.operator_pubkey));
        // The Devnet registry is reproducible from public seeds. Do not
        // allow one of those owners to control Mainnet funds or duties.
        if reused_test_key
            || palw_devnet_genesis_bond_keys_v1()
                .iter()
                .any(|(_, _, vk)| vk.as_slice() == card.bond_pubkey || vk.as_slice() == card.operator_pubkey)
        {
            return Err(format!("test network Genesis credential in Mainnet bond #{}", card.premine_index));
        }
        bonds.push(bond(net, card));
    }
    Ok((bonds, outputs))
}

pub(super) fn mainnet_funding(base: &Params, cards: &[Card]) -> Result<(Vec<Bond>, UtxoCollection), String> {
    funding(base.net, cards, PALW_MAINNET_GENESIS_BOND_COLLATERAL_SOMPI)
}

/// Preserve the per-claim floor computed by the ordinary bundle builder.
/// The Mainnet registry locks the whole approved output, including any
/// headroom needed for the registered classes and duties.
pub(super) fn bind_collateral(base: &Params, bundle: &mut PalwConsensusParamsV2) -> Result<(), PalwModeV2Error> {
    let approved = if base.net == super::t13::NETWORK {
        super::t13::APPROVED.and_then(|r| r.collateral)
    } else { PALW_MAINNET_GENESIS_BOND_COLLATERAL_SOMPI };
    let Some(approved) = approved else { return Ok(()) };
    for object in &mut bundle.genesis_objects {
        if let Object::BondRegistered { collateral, .. } = object {
            if *collateral > approved {
                return Err(PalwModeV2Error::Invalid("Mainnet Genesis funding cannot cover the derived collateral"));
            }
            *collateral = approved;
        }
    }
    Ok(())
}

/// Usable before the final genesis hash is known, including before installing
/// class and service pins which reference that hash. No override is installed.
pub fn mainnet_candidate() -> Result<GenesisBlock, String> {
    let p = MAINNET_PARAMS;
    let funded = PALW_MAINNET_GENESIS_ARTIFACT_ROOT != Hash64::default();
    super::mainnet_card_coherence_v1(funded, PALW_MAINNET_GENESIS_BONDS.len())?;
    let (_, outputs) = mainnet_funding(&p, PALW_MAINNET_GENESIS_BONDS)?;
    let mut template = p.genesis.clone();
    if funded {
        template.bits = p.max_difficulty_target.compact_target_bits();
    }
    Ok(template.recomputed(p.utxo_commitment_scheme_at(template.daa_score), &outputs))
}

fn verify_outputs(p: &Params, outputs: &UtxoCollection, expected: &[Bond]) -> Result<(), String> {
    let community_count = match (p.net.network_type, p.net.suffix) {
        (NetworkType::Testnet, Some(11)) => TESTNET11_COMMUNITY_ALLOCATIONS.len(),
        (NetworkType::Testnet, Some(12)) => TESTNET12_COMMUNITY_ALLOCATIONS.len(),
        _ => 0,
    };
    if outputs.len() != 1 + 2 * expected.len() + community_count {
        return Err(format!("{} Genesis allocation count differs from the approved rows", p.net));
    }
    let mut total = 0u64;
    for (op, entry) in outputs {
        if entry.amount == 0
            || entry.is_coinbase
            || entry.block_daa_score != 0
            || p2pkh_mldsa87_payload(&entry.script_public_key).is_none_or(|payload| payload == Hash64::default())
        {
            return Err(format!("invalid {} Genesis output {op:?}", p.net));
        }
        total = total.checked_add(entry.amount).ok_or("Genesis amount overflow")?;
    }
    if total != MISAKA_PREMINE_CAP_SOMPI {
        return Err(format!("{} Genesis supply {total} differs from the premine cap", p.net));
    }
    let treasury = premine_outpoint_for(p.net, MAIN_PREMINE_INDEX);
    let main = outputs.get(&treasury).ok_or("missing Genesis treasury")?;
    if main.script_public_key != misaka_premine_utxos_for(p.net)[&treasury].script_public_key {
        return Err(format!("{} Genesis treasury does not match its custody owner", p.net));
    }
    let mut remaining = expected.iter().enumerate();
    if let PalwConsensusMode::ConsensusV2(bundle) = &p.palw_consensus_mode {
        for object in &bundle.genesis_objects {
            let Object::BondRegistered { bond, pubkey, operator_pubkey, collateral, payout_payload, signature, .. } = object else {
                continue;
            };
            let (position, row) = remaining.next().ok_or("unfunded Genesis bond registration")?;
            let stake = outputs.get(&bond.0).ok_or("missing Genesis stake")?;
            let float = outputs
                .get(&premine_outpoint_for(p.net, MAIN_PREMINE_INDEX + 1 + position as u32))
                .ok_or("missing Genesis fee float")?;
            if !signature.is_empty()
                || *bond != row.bond
                || *pubkey != row.pubkey
                || *operator_pubkey != row.operator_pubkey
                || *payout_payload != row.payout_payload
                || stake.script_public_key != main.script_public_key
                || *collateral == 0
                || *collateral > stake.amount
                || (p.uses_genesis_contract() && *collateral != stake.amount)
                || float.amount != PALW_RC_BOND_FEE_FLOAT_SOMPI
                || p2pkh_mldsa87_payload(&float.script_public_key) != Some(*payout_payload)
            {
                return Err(format!("{} Genesis stake, keys or payout differ at registration {position}", p.net));
            }
        }
    }
    if remaining.next().is_some() {
        return Err(format!("{} Genesis allocation has no matching bond registration", p.net));
    }
    let g = &p.genesis;
    let derived = g.recomputed(p.utxo_commitment_scheme_at(g.daa_score), outputs);
    if g.hash_merkle_root != derived.hash_merkle_root {
        return Err(format!("{} Genesis coinbase Merkle root mismatch", p.net));
    }
    if g.utxo_commitment != derived.utxo_commitment {
        return Err(format!("{} Genesis UTXO commitment mismatch", p.net));
    }
    if g.hash != derived.hash {
        return Err(format!("{} Genesis header hash mismatch", p.net));
    }
    Ok(())
}

/// Only normal, unsalted shipped networks enter here. Private profiles derive
/// their own outputs and use the same header recomputation at ledger import.
pub fn verify_shipped(p: &Params) -> Result<(), String> {
    let (pin, bonds, outputs) = match (p.net.network_type, p.net.suffix) {
        (NetworkType::Mainnet, None) => {
            if MAINNET_PREMINE_CEREMONY_PENDING {
                return Err("Mainnet custody ceremony incomplete".into());
            }
            let (bonds, rows) = mainnet_funding(p, PALW_MAINNET_GENESIS_BONDS)?;
            (GENESIS, bonds, rows)
        }
        (NetworkType::Testnet, Some(13)) => {
            let r = super::t13::approved()?;
            if !super::t13::owns_genesis(p.genesis.hash) { return Err("unapproved T13 Genesis".into()); }
            let (bonds, outputs) = funding(p.net, r.bonds, r.collateral)?;
            ((r.base)().genesis, bonds, outputs)
        }
        (NetworkType::Testnet, Some(11 | 12)) => {
            let (pin, cards) = if p.net.suffix == Some(11) {
                (PALW_RC_GENESIS, PALW_RC_GENESIS_BONDS)
            } else {
                (PALW_T12_GENESIS, PALW_T12_GENESIS_BONDS)
            };
            (pin, cards.iter().map(|card| bond(p.net, card)).collect(), genesis_premine_utxos_for(p.net))
        }
        (NetworkType::Devnet, None) => (DEVNET_GENESIS, super::palw_devnet_genesis_bonds_v1(), genesis_premine_utxos_for(p.net)),
        (NetworkType::Testnet, Some(10)) => (TESTNET_GENESIS, vec![], genesis_premine_utxos_for(p.net)),
        (NetworkType::Simnet, None) => (SIMNET_GENESIS, vec![], genesis_premine_utxos_for(p.net)),
        _ => return Err(format!("no shipped Genesis for {}", p.net)),
    };
    verify_outputs(p, &outputs, &bonds)?;
    if p.genesis.hash != pin.hash || p.genesis.bits != pin.bits {
        return Err(format!("{} Genesis differs from the release. Check the network, payload, target and allocation", p.net));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::params::{ForkActivation, PALW_RC_GENESIS_ARTIFACT_ROOT, mainnet_card_params_v1};

    // Public field shapes only. Never made available as runtime release data.
    fn card(index: u32, bond: &'static [u8], operator: &'static [u8]) -> Card {
        Card {
            premine_index: index,
            bond_pubkey: bond,
            operator_pubkey: operator,
            payout_payload: kaspa_hashes::blake2b_512_address_payload(bond).as_bytes(),
        }
    }

    fn pair() -> [Card; 2] {
        [card(9, &[11; MLDSA87_PUBKEY_LEN], &[12; MLDSA87_PUBKEY_LEN]), card(2, &[21; MLDSA87_PUBKEY_LEN], &[22; MLDSA87_PUBKEY_LEN])]
    }

    #[test]
    fn rejects_partial_cross_network_duplicate_or_unfunded_allocations() {
        let net = MAINNET_PARAMS.net;
        let [a, b] = pair();
        let amount = genesis_bond_collateral_for(net);
        assert!(funding(net, &[], None).is_ok());
        assert!(funding(net, &[], Some(amount)).is_err());
        assert!(funding(net, &[a], None).is_err());
        assert!(funding(net, &[a], Some(1)).is_err());
        assert!(funding(net, &[a, b], Some(u64::MAX)).is_err());
        assert!(funding(NetworkId::with_suffix(NetworkType::Mainnet, 12), &[a], Some(amount)).is_err());
        assert!(funding(NetworkId::new(NetworkType::Devnet), &[a], Some(amount)).is_err());
        for bad in [
            Card { premine_index: a.premine_index, ..b },
            Card { premine_index: MAIN_PREMINE_INDEX, ..b },
            Card { bond_pubkey: &[], ..b },
            Card { operator_pubkey: &[0; MLDSA87_PUBKEY_LEN], ..b },
            Card { operator_pubkey: a.operator_pubkey, ..b },
            Card { bond_pubkey: a.operator_pubkey, ..b },
            Card { payout_payload: [0; 64], ..b },
            Card { operator_pubkey: PALW_T12_GENESIS_BONDS[0].operator_pubkey, ..b },
            Card { payout_payload: a.payout_payload, ..b },
            Card { operator_pubkey: palw_devnet_genesis_bond_keys_v1()[0].2.as_slice(), ..b },
        ] {
            assert!(funding(net, &[a, bad], Some(amount)).is_err());
        }
    }

    #[test]
    fn approved_order_fixes_fee_outputs_and_reconstruction_uses_the_header_scheme() {
        let mut p = MAINNET_PARAMS;
        let [a, b] = pair();
        let amount = genesis_bond_collateral_for(p.net);
        let (_, rows) = funding(p.net, &[a, b], Some(amount)).unwrap();
        let (_, swapped) = funding(p.net, &[b, a], Some(amount)).unwrap();
        let main = &rows[&premine_outpoint(MAIN_PREMINE_INDEX)];
        assert_eq!(main.amount, MISAKA_PREMINE_CAP_SOMPI - 2 * (amount + PALW_RC_BOND_FEE_FLOAT_SOMPI));
        assert_eq!(rows[&premine_outpoint(a.premine_index)].script_public_key, main.script_public_key);
        let first = &rows[&premine_outpoint(MAIN_PREMINE_INDEX + 1)];
        assert_eq!(p2pkh_mldsa87_payload(&first.script_public_key), Some(Hash64::from_bytes(a.payout_payload)));
        let build = |p: &Params, rows: &UtxoCollection| p.genesis.recomputed(p.utxo_commitment_scheme_at(p.genesis.daa_score), rows);
        p.utxo_commitment_v2 = Some(ForkActivation::new(1));
        let original = build(&p, &rows);
        assert_ne!(original.hash, build(&p, &swapped).hash);
        let mut reordered: Vec<_> = rows.iter().collect();
        reordered.reverse();
        assert_eq!(original.hash, p.genesis.recomputed(p.utxo_commitment_scheme_at(0), reordered).hash);
        p.utxo_commitment_v2 = Some(ForkActivation::always());
        let current = build(&p, &rows);
        assert_ne!(original.utxo_commitment, current.utxo_commitment);
        assert_ne!(original.hash, current.hash);
        assert_eq!(original.hash_merkle_root, current.hash_merkle_root);
    }

    #[test]
    fn funded_mainnet_assembly_checks_the_actual_registered_rows() {
        let net = MAINNET_PARAMS.net;
        let amount = genesis_bond_collateral_for(net);
        const N: usize = crate::palw_fp_devnet_v3::palw_v2_maturity_armable_bonds_v1();
        static KEYS: [[u8; MLDSA87_PUBKEY_LEN]; 2 * N] = {
            let mut rows = [[0; MLDSA87_PUBKEY_LEN]; 2 * N];
            let mut i = 0;
            while i < 2 * N {
                rows[i] = [1 + i as u8; MLDSA87_PUBKEY_LEN];
                i += 1;
            }
            rows
        };
        let cards: Vec<_> = (0..N).map(|i| card(i as u32, &KEYS[i], &KEYS[i + N])).collect();
        let (bonds, rows) = funding(net, &cards, Some(amount)).unwrap();
        let mut p = mainnet_card_params_v1(PALW_RC_GENESIS_ARTIFACT_ROOT, None, None, bonds.clone(), rows.clone()).unwrap();
        p.genesis = p.genesis.recomputed(p.utxo_commitment_scheme_at(0), &rows);
        verify_outputs(&p, &rows, &bonds).unwrap();
        let mut changed = rows.clone();
        changed.get_mut(&premine_outpoint(0)).unwrap().amount -= 1;
        changed.get_mut(&premine_outpoint(MAIN_PREMINE_INDEX)).unwrap().amount += 1;
        assert!(verify_outputs(&p, &changed, &bonds).unwrap_err().contains("registration"));
        changed = rows.clone();
        changed.get_mut(&premine_outpoint(0)).unwrap().script_public_key =
            rows[&premine_outpoint(MAIN_PREMINE_INDEX + 1)].script_public_key.clone();
        assert!(verify_outputs(&p, &changed, &bonds).unwrap_err().contains("registration"));
        let mut altered = p.clone();
        let PalwConsensusMode::ConsensusV2(bundle) = &mut altered.palw_consensus_mode else { unreachable!() };
        let operator = bundle
            .genesis_objects
            .iter_mut()
            .find_map(|object| match object {
                Object::BondRegistered { operator_pubkey, .. } => Some(operator_pubkey),
                _ => None,
            })
            .unwrap();
        operator[0] ^= 1;
        assert_eq!(altered.genesis.hash, p.genesis.hash);
        assert_ne!(altered.consensus_params_id(), p.consensus_params_id());
        assert!(verify_outputs(&altered, &rows, &bonds).is_err());
        assert!(verify_outputs(&p, &rows, &bonds[1..]).is_err());
        let mut missing = rows.clone();
        missing.remove(&premine_outpoint(MAIN_PREMINE_INDEX + 1));
        assert!(verify_outputs(&p, &missing, &bonds).is_err());
        let mut extra = rows.clone();
        extra.get_mut(&premine_outpoint(MAIN_PREMINE_INDEX)).unwrap().amount -= 1;
        let mut entry = rows[&premine_outpoint(0)].clone();
        entry.amount = 1;
        extra.insert(premine_outpoint(99), entry);
        assert!(verify_outputs(&p, &extra, &bonds).unwrap_err().contains("count"));
        let mut swapped = cards.clone();
        swapped.swap(0, 1);
        let (_, other) = funding(net, &swapped, Some(amount)).unwrap();
        assert!(verify_outputs(&p, &other, &bonds).unwrap_err().contains("registration"));
    }

    #[test]
    fn shipped_genesis_reopens_unchanged_and_rejects_partial_replacements() {
        assert_eq!(mainnet_candidate().unwrap().hash, GENESIS.hash);
        for net in [
            NetworkId::new(NetworkType::Mainnet),
            NetworkId::with_suffix(NetworkType::Testnet, 10),
            NetworkId::with_suffix(NetworkType::Testnet, 11),
            NetworkId::with_suffix(NetworkType::Testnet, 12),
            NetworkId::new(NetworkType::Devnet),
            NetworkId::new(NetworkType::Simnet),
        ] {
            let p = Params::from(net);
            verify_shipped(&p).unwrap();
            let again = Params::from(net);
            verify_shipped(&again).unwrap();
            assert_eq!(p.genesis.hash, again.genesis.hash);
            assert_eq!(p.consensus_params_id(), again.consensus_params_id());
            assert_eq!(p.consensus_schedule_id(), again.consensus_schedule_id());
            let mut bad = p.clone();
            bad.genesis.coinbase_payload = b"other";
            assert!(verify_shipped(&bad).unwrap_err().contains("Merkle"));
            bad = p.clone();
            bad.genesis.utxo_commitment = Hash64::default();
            assert!(verify_shipped(&bad).unwrap_err().contains("UTXO"));
            bad = p.clone();
            bad.genesis.timestamp ^= 1;
            assert!(verify_shipped(&bad).unwrap_err().contains("header"));
            bad.genesis.hash = crate::header::Header::from(&bad.genesis).hash;
            assert!(verify_shipped(&bad).unwrap_err().contains("release"));
            bad = p.clone();
            bad.genesis = if net.is_mainnet() { DEVNET_GENESIS } else { GENESIS };
            assert!(verify_shipped(&bad).is_err());
        }
    }
}
