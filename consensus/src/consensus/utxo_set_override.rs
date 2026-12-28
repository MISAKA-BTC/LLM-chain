use std::sync::Arc;

#[cfg(test)]
use kaspa_consensus_core::muhash::MuHashExtensions;
use kaspa_consensus_core::{
    BlockHash,
    api::ConsensusApi,
    config::{
        Config,
        drill::{PALW_T12_DRILL_GENESIS_COINBASE_PAYLOAD, palw_drill_network_v1, palw_t12_drill_genesis_utxos_v1},
        premine::genesis_premine_utxos_for,
    },
    tx::{TransactionOutpoint, UtxoEntry},
};
use kaspa_core::warn;
use kaspa_muhash::MuHash;

use crate::consensus::Consensus;

/// Public profiles import the exact premine used by Genesis preflight.
/// Salted chains and isolated populations retain their own derivations.
pub fn genesis_initial_utxo_set(config: &Config) -> Vec<(TransactionOutpoint, UtxoEntry)> {
    #[cfg(feature = "private-integration-config")]
    if let Some(manifest) = config.params.paid_devnet_manifest() {
        return manifest.utxos().into_iter().collect();
    }
    #[cfg(feature = "private-integration-config")]
    if let Some(profile) = config.private_population {
        let salt = config.palw_drill_genesis_salt.as_ref().expect("private population requires its explicit drill salt");
        // Re-derive the complete set; no caller-supplied monetary row is trusted.
        // The unchanged M-07 comparison below checks these against Params.
        return kaspa_consensus_core::config::private_population::derive_private_population_v1(salt, profile)
            .expect("validated private population factory")
            .utxos
            .into_iter()
            .collect();
    }

    // `mut` is only exercised under `devnet-prealloc` (the extend below).
    #[cfg_attr(not(feature = "devnet-prealloc"), allow(unused_mut))]
    // A testnet-12 DRILL (ADR-0152 §8.2, P2-12) carries its
    // own set, on its salted txids and drill-only keys — read from the salt the config holds, never
    // from the params, so the guard below compares two derivations and not one derivation twice.
    let mut set: Vec<(TransactionOutpoint, UtxoEntry)> = match &config.palw_drill_genesis_salt {
        Some(salt) => palw_t12_drill_genesis_utxos_v1(salt).into_iter().collect(),
        None => genesis_premine_utxos_for(config.params.net).into_iter().collect(),
    };
    #[cfg(feature = "devnet-prealloc")]
    {
        assert!(set.iter().all(|(op, _)| !config.initial_utxo_set.contains_key(op)), "preallocation overlaps Genesis");
        set.extend(config.initial_utxo_set.iter().map(|(op, entry)| (*op, entry.clone())));
    }
    #[cfg(not(feature = "devnet-prealloc"))]
    let _ = config;
    set
}

/// Derives the genesis `utxo_commitment` (and the resulting genesis block hash)
/// from the baked-in premine UTXO set. Called unconditionally for every network,
/// so all nodes agree on the premine-aware genesis identity.
pub fn set_genesis_utxo_commitment_from_config(config: &mut Config) {
    // audit M-07: the hardcoded `GENESIS.hash`/`utxo_commitment` MUST equal the premine-derived
    // values, so an operator can never silently run a divergent genesis (e.g. a premine payload
    // edited — or a ceremony payload installed — without re-pinning the constants). We recompute and
    // then assert equality below.
    //
    // **A drill genesis passes this guard only with its salt, and a public genesis only without one**
    // (ADR-0152 §8.2, P2-12). The params carry the genesis the salt derived at start-up
    // (`palw_t12_drill_params_v1`); the set recomputed here comes from `config.palw_drill_genesis_salt`.
    // Salted params with no salt recompute public testnet-12's premine, a salt beside public params
    // recomputes the drill's, and either way the commitment assert below refuses to boot.
    if let Some(salt) = &config.palw_drill_genesis_salt {
        assert_eq!(
            config.params.net,
            palw_drill_network_v1(),
            "a drill genesis salt is testnet-12's alone (ADR-0152 §8.2); this config names {}",
            config.params.net
        );
        warn!(
            "PALW DRILL CHAIN (ADR-0152 §8.2): genesis {} from drill salt id {} — this is NOT public testnet-12. Every \
             genesis outpoint, the network domain and the handshake identity are the drill's own; drill-only keys only.",
            config.params.genesis.hash,
            salt.id()
        );
    }
    let pinned = &config.params.genesis;
    let rows = genesis_initial_utxo_set(config);
    let derived =
        pinned.recomputed(config.params.utxo_commitment_scheme_at(pinned.daa_score), rows.iter().map(|(op, entry)| (op, entry)));
    assert_eq!(derived.hash_merkle_root, pinned.hash_merkle_root, "Genesis coinbase does not match the pinned Merkle root");
    #[cfg(feature = "devnet-prealloc")]
    if !config.initial_utxo_set.is_empty() {
        // Feature unification alone cannot disable the pin checks on a
        // public network, a private manifest, or a plain Devnet start.
        use kaspa_consensus_core::network::NetworkType;
        assert!(
            matches!(config.params.net.network_type, NetworkType::Devnet | NetworkType::Simnet)
                && !config.params.is_paid_devnet()
                && config.palw_drill_genesis_salt.is_none(),
            "preallocations require an ordinary Devnet or Simnet"
        );
        #[cfg(feature = "private-integration-config")]
        assert!(config.private_population.is_none(), "private population does not accept preallocations");
        config.params.genesis = derived;
        return;
    }
    assert_eq!(
        derived.utxo_commitment,
        pinned.utxo_commitment,
        "genesis utxo_commitment mismatch (audit M-07): pinned Genesis does not match this premine{}",
        if config.palw_drill_genesis_salt.is_some() || pinned.coinbase_payload == PALW_T12_DRILL_GENESIS_COINBASE_PAYLOAD {
            " (a DRILL genesis and its --palw-drill-genesis-salt must match)"
        } else {
            ""
        }
    );
    assert_eq!(derived.hash, pinned.hash, "genesis hash mismatch (audit M-07): release header and Genesis must agree");
}

/// Imports the premine UTXO set into a freshly created consensus. The imported
/// multiset is validated against the genesis `utxo_commitment` set above.
pub fn set_initial_utxo_set(config: &Config, consensus: Arc<Consensus>, genesis_hash: BlockHash) {
    let utxo_set = genesis_initial_utxo_set(config);
    let mut genesis_multiset = MuHash::new_with_scheme(config.params.utxo_commitment_scheme_at(config.params.genesis.daa_score));
    consensus.append_imported_pruning_point_utxos(&utxo_set, &mut genesis_multiset).unwrap();
    consensus.import_pruning_point_utxo_set(genesis_hash, genesis_multiset).unwrap();
}

#[cfg(test)]
mod repin {
    use super::*;
    use kaspa_consensus_core::config::params::palw_rc_shipped_params;
    use kaspa_consensus_core::network::{NetworkId, NetworkType};

    /// **Print the genesis constants the current premine set implies.** Run when the premine
    /// changes: `cargo test -p kaspa-consensus --lib repin::print -- --ignored --nocapture`.
    /// The M-07 guard refuses to boot on a mismatch, deliberately — this is how the pin is
    /// recomputed rather than guessed.
    #[test]
    #[ignore]
    fn print_repinned_rc_genesis() {
        let mut params = palw_rc_shipped_params();
        params.net = NetworkId::with_suffix(NetworkType::Testnet, 11);
        let mut ms = MuHash::new();
        for (outpoint, entry) in kaspa_consensus_core::config::premine::genesis_premine_utxos_for(params.net) {
            ms.add_utxo(&outpoint, &entry);
        }
        let commitment = ms.finalize();
        params.genesis.utxo_commitment = commitment;
        let header: kaspa_consensus_core::header::Header = (&params.genesis).into();
        let rust = |b: &[u8]| {
            let mut out = String::from("[\n");
            for chunk in b.chunks(21) {
                out.push_str("        ");
                for x in chunk {
                    out.push_str(&format!("0x{x:02x}, "));
                }
                out.push('\n');
            }
            out.push_str("    ]");
            out
        };
        println!("REPIN utxo_commitment: Hash64::from_bytes({}),", rust(commitment.as_byte_slice()));
        println!("REPIN hash: Hash64::from_bytes({}),", rust(header.hash.as_byte_slice()));
    }

    /// **Print the genesis constants testnet-12's premine and coinbase imply.** Run whenever the t12
    /// community table, the bond cards or the coinbase marker change:
    /// `cargo test -p kaspa-consensus --lib repin::print_repinned_t12_genesis -- --ignored --nocapture`.
    ///
    /// THREE values, computed in this order because each feeds the next: the merkle root is a
    /// function of the coinbase payload alone; the `utxo_commitment` is the MuHash over
    /// `genesis_premine_utxos_for(testnet-12)`; the block hash covers both. Printing the hash before
    /// installing the other two would print the hash of a header nobody ships — which is how a
    /// re-pin goes wrong, since the M-07 guard then reports a premine mismatch for a merkle-root
    /// mistake.
    #[test]
    #[ignore]
    fn print_repinned_t12_genesis() {
        use kaspa_consensus_core::merkle::calc_hash_merkle_root;
        let mut genesis = kaspa_consensus_core::config::genesis::PALW_T12_GENESIS;
        let net = NetworkId::with_suffix(NetworkType::Testnet, 12);

        // 1. the merkle root over this genesis's own coinbase transaction
        let txs = genesis.build_genesis_transactions();
        genesis.hash_merkle_root = calc_hash_merkle_root(txs.iter());

        // 2. the premine commitment
        let mut ms = MuHash::new();
        for (outpoint, entry) in kaspa_consensus_core::config::premine::genesis_premine_utxos_for(net) {
            ms.add_utxo(&outpoint, &entry);
        }
        genesis.utxo_commitment = ms.finalize();

        // 3. the block hash over the completed header
        let header: kaspa_consensus_core::header::Header = (&genesis).into();

        let rust = |b: &[u8]| {
            let mut out = String::from("[\n");
            for chunk in b.chunks(21) {
                out.push_str("        ");
                for x in chunk {
                    out.push_str(&format!("0x{x:02x}, "));
                }
                out.push('\n');
            }
            out.push_str("    ]");
            out
        };
        let total: u64 = kaspa_consensus_core::config::premine::genesis_premine_utxos_for(net).values().map(|e| e.amount).sum();
        println!("T12 premine outputs: {}", kaspa_consensus_core::config::premine::genesis_premine_utxos_for(net).len());
        println!("T12 premine total sompi: {total}");
        println!("T12 hash_merkle_root: Hash64::from_bytes({}),", rust(genesis.hash_merkle_root.as_byte_slice()));
        println!("T12 utxo_commitment: Hash64::from_bytes({}),", rust(genesis.utxo_commitment.as_byte_slice()));
        println!("T12 hash: Hash64::from_bytes({}),", rust(header.hash.as_byte_slice()));

        // **A drill genesis is derived at start-up, never pinned** (ADR-0152 §8.2, P2-12): printed
        // here beside the public one when `MISAKA_PALW_DRILL_GENESIS_SALT` names a salt, so an
        // operator can read the hash a drill fleet must agree on without starting a node
        // (`kaspad --palw-drill-write-keyring` prints the same value into its manifest).
        if let Ok(hex) = std::env::var("MISAKA_PALW_DRILL_GENESIS_SALT") {
            let salt = kaspa_consensus_core::config::drill::PalwDrillSaltV1::from_hex(&hex).expect("a drill salt");
            let drill = kaspa_consensus_core::config::drill::palw_t12_drill_genesis_block_v1(&salt);
            println!("T12 DRILL (salt id {}) utxo_commitment: {}", salt.id(), drill.utxo_commitment);
            println!("T12 DRILL (salt id {}) hash: {}", salt.id(), drill.hash);
        }
    }

    /// Print candidate pins without requiring the as-yet-unpinned startup
    /// profile to boot. Run after supplying the registry, funding, payload
    /// and root, before binding the model/service history to this hash.
    #[test]
    #[ignore]
    fn print_repinned_mainnet_card_genesis() {
        let g = kaspa_consensus_core::config::params::startup_genesis::mainnet_candidate().unwrap();
        println!("REPIN GENESIS.bits: {:#010x},", g.bits);
        println!("REPIN GENESIS.hash_merkle_root bytes: {:?}", g.hash_merkle_root.as_byte_slice());
        println!("REPIN GENESIS.utxo_commitment bytes: {:?}", g.utxo_commitment.as_byte_slice());
        println!("REPIN GENESIS.hash bytes: {:?}", g.hash.as_byte_slice());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        config::{Config, params::SIMNET_PARAMS, premine::misaka_premine_utxos},
        constants::SOMPI_PER_KASPA,
        muhash::MuHashExtensions,
        network::NetworkType,
    };

    #[test]
    fn premine_is_the_expected_split() {
        // Re-genesis 2026-08-30: one main-wallet UTXO of exactly the 10B cap, on EVERY network
        // (the vault block is gone; testnet-11's extras are carved from the main wallet).
        // `config::premine::tests::every_network_genesis_mints_exactly_the_10b_cap` asserts the
        // cap across all networks; this fixture is simnet.
        let utxos = misaka_premine_utxos(NetworkType::Simnet);
        assert_eq!(utxos.len(), 1, "the premine is one main-wallet UTXO");
        let total: u64 = utxos.values().map(|e| e.amount).sum();
        assert_eq!(total, 10_000_000_000 * SOMPI_PER_KASPA, "the 10B cap");
        for entry in utxos.values() {
            assert!(!entry.is_coinbase, "premine must be non-coinbase (spendable from block 0)");
            assert_eq!(entry.block_daa_score, 0);
            // kaspa-pq ML-DSA-87 P2PKH template (ADR-0019 §8): OP_DUP OP_BLAKE2B_512
            // OP_DATA64 <64-byte payload> OP_EQUALVERIFY OP_CHECKSIG_MLDSA87 = 69 bytes.
            assert_eq!(entry.script_public_key.script().len(), 69);
        }
    }

    #[test]
    fn static_genesis_commits_to_premine_and_recompute_is_idempotent() {
        // The expected commitment is the MuHash over the premine UTXO set. The
        // test config is SIMNET (a test network), so the premine uses the public
        // test owner payload — unchanged by the mainnet custody split (audit H-01).
        let mut ms = MuHash::new();
        for (outpoint, entry) in misaka_premine_utxos(NetworkType::Simnet) {
            ms.add_utxo(&outpoint, &entry);
        }
        let expected_commitment = ms.finalize();

        // The static genesis (params const) already commits to the premine, so
        // the runtime genesis identity equals the hardcoded `*_GENESIS.hash`.
        let config = Config::new(SIMNET_PARAMS);
        assert_eq!(config.params.genesis.utxo_commitment, expected_commitment, "static genesis must commit to the premine");

        // Re-deriving the commitment must be a no-op for the canonical premine
        // (only `devnet-prealloc` additions would change it).
        let mut recomputed = config.clone();
        let static_hash = recomputed.params.genesis.hash;
        set_genesis_utxo_commitment_from_config(&mut recomputed);
        assert_eq!(recomputed.params.genesis.utxo_commitment, expected_commitment);
        assert_eq!(recomputed.params.genesis.hash, static_hash, "premine commitment recompute must be idempotent");
    }

    #[test]
    fn mainnet_import_rechecks_the_same_ledger_and_never_repairs_bad_pins() {
        use kaspa_consensus_core::config::params::{mainnet_shipped_params, startup_genesis::verify_shipped};
        let mut config = Config::new(mainnet_shipped_params());
        verify_shipped(&config.params).unwrap();
        let expected = genesis_premine_utxos_for(config.params.net);
        for _ in 0..2 {
            set_genesis_utxo_commitment_from_config(&mut config);
            let rows = genesis_initial_utxo_set(&config);
            assert_eq!(rows.len(), expected.len());
            assert!(rows.iter().all(|(outpoint, entry)| expected.get(outpoint) == Some(entry)));
        }
        let refused = |mut config: Config| {
            let pin = config.params.genesis.hash;
            assert!(
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| { set_genesis_utxo_commitment_from_config(&mut config) }))
                    .is_err()
            );
            assert_eq!(config.params.genesis.hash, pin);
        };
        let mut bad = config.clone();
        bad.params.genesis.coinbase_payload = b"different network";
        refused(bad);
        let mut bad = config.clone();
        bad.params.genesis.utxo_commitment = Default::default();
        refused(bad);
        let mut bad = config.clone();
        bad.params.genesis.hash = Default::default();
        refused(bad);
        #[cfg(feature = "devnet-prealloc")]
        {
            let entry = expected.values().next().unwrap().clone();
            config.initial_utxo_set = Arc::new([(TransactionOutpoint::new(Default::default(), 0), entry)].into_iter().collect());
            refused(config);
        }
    }

    /// **T53 / ADR-0152 §8.2: the start-up guard accepts a drill genesis only with its salt, and the
    /// public genesis only without one.** The salted params and the salt together boot (idempotent,
    /// and the genesis is not public testnet-12's); salted params with no salt, the public params
    /// with a salt, and salted params with another drill's salt are each refused by the M-07
    /// commitment assert — the node never starts on a genesis the config does not account for.
    #[test]
    fn t53_the_start_up_guard_accepts_a_drill_genesis_only_with_its_salt() {
        use kaspa_consensus_core::config::drill::PalwDrillSaltV1;
        use kaspa_consensus_core::config::params::{Params, palw_t12_drill_params_v1};
        use kaspa_consensus_core::network::NetworkId;
        let (a, b) = (PalwDrillSaltV1::from_bytes([0xA5; 32]).unwrap(), PalwDrillSaltV1::from_bytes([0x5A; 32]).unwrap());
        let drill = palw_t12_drill_params_v1(&a);
        let public = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
        let config = |params: &Params, salt: Option<PalwDrillSaltV1>| {
            let mut config = Config::new(params.clone());
            config.palw_drill_genesis_salt = salt;
            config
        };

        let mut booted = config(&drill, Some(a));
        set_genesis_utxo_commitment_from_config(&mut booted);
        assert_eq!(booted.params.genesis.hash, drill.genesis.hash, "the salt's own genesis boots, unchanged");
        assert_ne!(booted.params.genesis.hash, public.genesis.hash, "and it is not public testnet-12's");
        let mut public_boots = config(&public, None);
        set_genesis_utxo_commitment_from_config(&mut public_boots);
        assert_eq!(public_boots.params.genesis.hash, public.genesis.hash, "public testnet-12 is untouched");

        for (what, params, salt) in [
            ("salted params, no salt", &drill, None),
            ("public params, a salt", &public, Some(a)),
            ("another drill's salt", &drill, Some(b)),
        ] {
            let mut refused = config(params, salt);
            let outcome =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| set_genesis_utxo_commitment_from_config(&mut refused)));
            assert!(outcome.is_err(), "{what}: the start-up guard must refuse to boot");
        }
        // And the genesis set a salted node imports is the drill's, on the drill's own txids.
        let set = genesis_initial_utxo_set(&config(&drill, Some(a)));
        let drill_txid = kaspa_consensus_core::config::premine::palw_t12_drill_premine_txid_v1(&a);
        assert!(set.iter().any(|(o, _)| o.transaction_id == drill_txid));
        assert!(set.iter().all(|(o, _)| !genesis_premine_utxos_for(public.net).contains_key(o)));
    }

    /// audit M-07: on EVERY network the hardcoded `GENESIS.hash` / `utxo_commitment` must round-trip
    /// to the premine UTXO set — `set_genesis_utxo_commitment_from_config` now asserts this, so this
    /// test fails (panics) the instant a network's pinned genesis constants drift from its premine
    /// (including the mainnet all-zero-placeholder premine). It is the static guarantee behind the
    /// runtime "can't run a divergent genesis" property.
    #[test]
    fn all_networks_genesis_constants_match_premine() {
        use kaspa_consensus_core::config::params::{
            DEVNET_PARAMS, MAINNET_PARAMS, SIMNET_PARAMS, TESTNET_PARAMS, palw_rc_shipped_params,
        };
        // **The preset a suffix actually routes to, not the const that shares its name.**
        //
        // `TESTNET11_PARAMS` is the legacy algo-4 lane; `From<NetworkId>` has not returned it since
        // the PALW-RC network moved onto suffix 11, so its pinned genesis is a genesis nothing
        // builds. Checking it against a premine keyed to suffix 11 compares two different networks
        // — the const's genesis was computed without the RC's per-bond fee floats, which the
        // premine for that suffix now carries.
        for params in [MAINNET_PARAMS, TESTNET_PARAMS, palw_rc_shipped_params(), DEVNET_PARAMS, SIMNET_PARAMS] {
            let mut config = Config::new(params);
            // The assert inside panics if the pinned constants do not match the premine-derived
            // ones — for testnet-11 that set includes the 347M community allocation.
            set_genesis_utxo_commitment_from_config(&mut config);
        }
    }
}

#[cfg(all(test, feature = "private-integration-config"))]
mod private_population_tests {
    use super::*;
    use kaspa_consensus_core::config::{
        drill::PalwDrillSaltV1,
        private_population::{PrivatePopulationV1, derive_private_population_v1},
    };

    #[test]
    fn private_factory_initial_loader_preserves_m07_and_supply() {
        let salt = PalwDrillSaltV1::from_bytes([0x91; 32]).unwrap();
        let profile = PrivatePopulationV1::new(17).unwrap();
        let derived = derive_private_population_v1(&salt, profile).unwrap();
        let mut config = Config::new(derived.params);
        config.private_population = Some(profile);
        config.palw_drill_genesis_salt = Some(salt);
        let rows = genesis_initial_utxo_set(&config);
        assert_eq!(rows.into_iter().collect::<kaspa_consensus_core::utxo::utxo_collection::UtxoCollection>(), derived.utxos);
        let pinned = config.params.genesis.hash;
        set_genesis_utxo_commitment_from_config(&mut config);
        assert_eq!(config.params.genesis.hash, pinned);
        config.params.genesis.utxo_commitment = kaspa_hashes::Hash64::from_bytes([9; 64]);
        assert!(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| set_genesis_utxo_commitment_from_config(&mut config))).is_err(),
            "private feature must not bypass the actual genesis commitment guard"
        );
    }
}
