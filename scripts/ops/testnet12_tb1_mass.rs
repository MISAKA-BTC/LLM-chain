//! Read-only mass replay on the RPC bodies checked by testnet12_tb1_cut_bodies.
//! Shape-only costs have no funding input or signatures and never leave this process.
use kaspa_consensus_core::{
    Hash64,
    block::Block,
    config::params::palw_t12_shipped_params,
    mass::{ContextualMasses, MassCalculator},
    merkle::calc_hash_merkle_root,
    mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN, p2pkh_mldsa87_spk},
    subnets::{SUBNETWORK_ID_NATIVE, SUBNETWORK_ID_PALW_LIFECYCLE},
    tx::{Transaction, TransactionInput, TransactionOutpoint, TransactionOutput},
};
use kaspa_rpc_core::RpcBlock;
use serde_json::json;
use std::io::BufRead;

fn main() {
    let profile = std::fs::read(std::env::args_os().nth(1).unwrap()).unwrap();
    let p = palw_t12_shipped_params().override_params(serde_json::from_slice(&profile).unwrap()).unwrap();
    let calc = MassCalculator::new_with_consensus_params(&p);
    let shape = |payload, outputs| {
        let script_bytes = MLDSA87_PUBKEY_LEN + MLDSA87_SIGNATURE_LEN + 7;
        let input = TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(1), 0), vec![0; script_bytes], 0, 1);
        let output = TransactionOutput::new(1_000_000_000, p2pkh_mldsa87_spk(&[0; 64]));
        let tx = Transaction::new(0, vec![input], vec![output; outputs], 0, SUBNETWORK_ID_NATIVE, 0, vec![0; payload]);
        let m = calc.calc_non_contextual_masses(&tx);
        [m.compute_mass, m.transient_mass]
    };
    println!("{}", json!({"limit":p.max_block_mass,"court":shape(34002,1),"send":shape(0,2),"base":shape(0,1)}));
    for line in std::io::stdin().lock().lines() {
        let raw: RpcBlock = serde_json::from_str(&line.unwrap()).unwrap();
        let block = Block::try_from(raw).unwrap();
        let h = &block.header;
        assert_eq!(calc_hash_merkle_root(block.transactions.iter()), h.hash_merkle_root);
        assert!(block.transactions.first().unwrap().is_coinbase());
        let mut txs = vec![];
        for tx in block.transactions.iter().skip(1) {
            assert!(!tx.is_coinbase());
            let m = calc.calc_non_contextual_masses(tx);
            let selector = ContextualMasses::new(tx.mass()).max(m);
            txs.push(json!([tx.id().to_string(), tx.mass(), m.compute_mass, m.transient_mass, selector]));
        }
        let lifecycle = block.transactions.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE).count();
        let daa = h.daa_score;
        let court = p
            .palw_court_capacity_v1
            .filter(|f| f.activation.is_active(daa))
            .map(|f| [f.policy.block_budget.bytes, f.policy.one_move_budget.bytes]);
        let transport = p.palw_court_transport_v1.is_some_and(|f| f.activation.is_active(daa));
        println!(
            "{}",
            json!({"block":h.hash.to_string(),"daa":daa,"court":court,"transport":transport,"txs":txs,"lifecycle":lifecycle})
        );
    }
}
