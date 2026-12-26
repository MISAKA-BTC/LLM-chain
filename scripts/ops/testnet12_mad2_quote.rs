//! Standalone, unsigned size and funding check using the existing CLI libraries.
//! Input is a JSON pair of public output amounts. With --model use the
//! binding and enrollment changes. With --assignment pass just the fee input
//! amount. No real outpoint, key or transaction output. Also link borsh.
use kaspa_consensus_core::{
    Hash64,
    config::{Config, params::palw_t12_shipped_params},
    mldsa87_primitives::p2pkh_mldsa87_spk,
    tx::{TransactionOutpoint, TransactionOutput, UtxoEntry},
};
use kaspa_pq_validator_core::palw_carrier::{quote_holder_carrier, try_quote_holder_carrier};
use serde_json::{Value, json};

fn decode(s: &Value) -> Vec<u8> {
    let text = s.as_str().unwrap();
    text.as_bytes().chunks(2).map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 16).unwrap()).collect()
}

fn measure(config: &Config, packet: &[u8], amount: u64) -> Value {
    // As in fund(), one ML-DSA-87 P2PKH output returns change to the payer.
    // Only lengths and amounts matter here. Avoid taking any operational identifiers.
    let point = TransactionOutpoint::new(Hash64::from_u64_word(1), 0);
    let coin = |value| UtxoEntry::new(value, p2pkh_mldsa87_spk(&[0; 64]), 0, false);
    let reference = quote_holder_carrier(config, point, &coin(1_000_000_000), packet, u64::MAX, 0).unwrap();
    let fee = reference.fee_sompi;
    assert!(fee > 0);
    assert!(try_quote_holder_carrier(config, point, &coin(fee), packet, u64::MAX).unwrap().is_none());
    assert!(try_quote_holder_carrier(config, point, &coin(1_000_000_000), packet, fee - 1).unwrap().is_none());
    let actual = try_quote_holder_carrier(config, point, &coin(amount), packet, fee).unwrap();
    if let Some(ref q) = actual {
        assert_eq!(q.fee_sompi, fee);
        assert_eq!(q.compute_mass, reference.compute_mass);
        assert!(q.change_sompi > 0 && q.change_sompi.checked_add(fee) == Some(amount));
    }
    // Deployed mining/src/mempool/check_transaction_standard.rs and manager.rs.
    let output = TransactionOutput::new(1, p2pkh_mldsa87_spk(&[0; 64]));
    let size = kaspa_consensus_core::mass::transaction_output_estimated_serialized_size(&output) + 7310;
    let dust_floor = 30 * size;
    json!({"minimumChangeSompi":dust_floor, "nonDustChange":actual.as_ref().is_some_and(|q|q.change_sompi>=dust_floor),
           "minimumRelaySompi":reference.compute_mass*10,"bytes":packet.len(), "computeMass":reference.compute_mass, "transientMass":reference.transient_mass,
           "feeSompi":fee, "positiveChange":actual.is_some(), "storageMass":actual.map(|q|q.storage_mass)})
}

fn model_fees(config: &Config, manifest: &Value, amounts: [u64; 2]) -> Value {
    use kaspa_consensus_core::{
        palw_qf1::{ROLES, ReadoutMetadata},
        palw_tb1::mad2_admission::{AdmissionProposal, QUORUM_TAG, registration::HEX64_TAG},
    };
    let candidate: Value =
        serde_json::from_str(include_str!("../../docs/evidence/palw/testnet12-smollm2-1.7b-hex64-candidate.json")).unwrap();
    let blank = Hash64::default();
    // Size only. The kernel, generation, authority and deadline are not known yet.
    let proposal = AdmissionProposal {
        proposal_id: blank,
        model: blank,
        artifact_root: blank,
        registration_ref: blank,
        readout: ReadoutMetadata { manifest: blank, final_norm: u16::MAX, scales: [blank; ROLES] },
        descriptor: blank,
        kernel_contract: blank,
        measurement_ref: None,
        policy: blank,
        policy_version: 0,
        generation: 0,
        deadline_exclusive: 0,
    }
    .evidence_payload()
    .unwrap();
    let mut disclosure = HEX64_TAG.to_vec();
    disclosure.extend(decode(&candidate["programDisclosureHex"]));
    let mut quorum = QUORUM_TAG.to_vec();
    let terms = decode(&manifest["mad2TermsHex"]);
    assert_eq!(terms.len(), 84 + 4 * 2592);
    quorum.extend_from_slice(&terms[72..]);
    quorum.resize(quorum.len() + 64 + 1 + 3 * (4 + 4627), 0);
    let opening = measure(config, &proposal, amounts[0]);
    let change = amounts[0].checked_sub(opening["feeSompi"].as_u64().unwrap()).unwrap();
    json!({"proposal":opening, "disclosure":measure(config, &disclosure, amounts[1]),
           "vote":measure(config, &quorum, change), "voteInputSompi":change})
}

fn main() {
    let profile = std::fs::read(std::env::args_os().nth(1).unwrap()).unwrap();
    let config = Config::new(palw_t12_shipped_params().override_params(serde_json::from_slice(&profile).unwrap()).unwrap());
    let manifest: Value =
        serde_json::from_str(include_str!("../../docs/evidence/palw/testnet12-mad2-service-seats-public.json")).unwrap();
    if let Some(mode) = std::env::args().nth(2) {
        if mode == "--assignment" {
            use kaspa_consensus_core::{
                palw_lifecycle_objects_v2::{PALW_LIFECYCLE_TX_VERSION_V2, PalwLifecycleTxPayloadV2},
                palw_state_v2::{PalwBondKeyV2, PalwConsensusObjectV2},
            };
            let amount: u64 = serde_json::from_reader(std::io::stdin().lock()).unwrap();
            let object = PalwConsensusObjectV2::BondCapitalAssignedV1 {
                bond: PalwBondKeyV2(TransactionOutpoint::new(Hash64::from_u64_word(2), 1)),
                assignments: vec![(Hash64::from_u64_word(3), 20_165_333_013)],
                sequence: 1,
                signature: vec![0; 4627],
            };
            let payload = borsh::to_vec(&PalwLifecycleTxPayloadV2 { version: PALW_LIFECYCLE_TX_VERSION_V2, object }).unwrap();
            assert_eq!(payload[2], 140);
            println!(
                "{}",
                json!({
                    "genesis":config.params.genesis.hash.to_string(), "params":config.params.consensus_params_id().to_string(),
                    "schedule":config.params.consensus_schedule_id().to_string(),
                    "assignment":measure(&config,&payload,amount), "inputSompi":amount,
                    "blockMassLimit":config.params.max_block_mass, "unsignedOnly":true
                })
            );
            return;
        }
        assert_eq!(mode, "--model");
        let amounts = serde_json::from_reader(std::io::stdin().lock()).unwrap();
        println!(
            "{}",
            json!({"genesis":config.params.genesis.hash.to_string(),
            "params":config.params.consensus_params_id().to_string(),
            "schedule":config.params.consensus_schedule_id().to_string(),
            "model":model_fees(&config, &manifest, amounts),
            "blockMassLimit":config.params.max_block_mass, "unsignedOnly":true})
        );
        return;
    }
    let enrollment = decode(&manifest["mad2EnrollmentPayloadHex"]);
    let mut consent = b"MAD2BD01".to_vec();
    for seat in manifest["serviceSeats"].as_array().unwrap() {
        consent.extend(decode(&seat["bond"]["transactionId"]));
        consent.extend(u32::try_from(seat["bond"]["index"].as_u64().unwrap()).unwrap().to_le_bytes());
        consent.extend(decode(&seat["stopKeyHex"]));
        consent.extend(decode(&seat["resumeKeyHex"]));
        consent.extend([0; 4627]); // No owner signature. For mass measurement only.
    }
    assert!(enrollment.starts_with(b"MAD2AU01") && enrollment.len() == 20980 && consent.len() == 39524);
    let [a, b]: [u64; 2] = serde_json::from_reader(std::io::stdin().lock()).unwrap();
    println!(
        "{}",
        json!({
            "genesis":config.params.genesis.hash.to_string(), "params":config.params.consensus_params_id().to_string(),
            "schedule":config.params.consensus_schedule_id().to_string(),
            "enrollment":measure(&config,&enrollment,a), "consent":measure(&config,&consent,b),
            "blockMassLimit":config.params.max_block_mass,"unsignedOnly":true
        })
    );
}
