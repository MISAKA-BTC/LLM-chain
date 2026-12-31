//! Four funded transitions for the fresh, isolated real-Qwen rehearsal.
use super::*;
use kaspa_consensus_core::config::drill::{palw_t12_drill_cards_v1, palw_t12_drill_premine_outpoint_v1};
use kaspa_consensus_core::{
    config::params::Params,
    palw_lifecycle_objects_v2::{PALW_LIFECYCLE_TX_VERSION_V2, PalwLifecycleTxPayloadV2},
    palw_mode_v2::PalwConsensusMode,
    palw_qf1::{ReadoutMetadata, private_paid},
    palw_state_v2::{PalwBondKeyV2, PalwChainStateV2, PalwConsensusObjectV2},
    palw_tb1::mad2_admission::{AdmissionProposal, registration},
    palw_tir_admission_v1::palw_tir_post_genesis_registration_v1,
    palw_tir_attempt_v1::{palw_tir_attempt_canonical_v1, palw_tir_canonical_context_v1},
    palw_tir_class_v1::{PALW_TIR_CLASS_REGISTRATION_MLDSA87_CONTEXT_V1, palw_tir_class_registration_message_v1},
    tx::TransactionOutpoint,
};
use libcrux_ml_dsa::ml_dsa_87;
use misaka_palw_remote::tb1_exposure::mad2_ballot::{AdmissionRoster, AdmissionSignature, OpenProposal, Vote};
use std::collections::BTreeMap;

pub(super) fn fees(params: &Params, salt: &PalwDrillSaltV1) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    if !params.private_paid_qf1() {
        return Err("paid setup requires its isolated genesis".into());
    }
    let fee_key = PalwDrillKeyV1::derive(salt, PalwDrillKeyRoleV1::Bond, 4);
    let outpoint = palw_t12_drill_fee_float_outpoint_v1(salt, 4);
    let coins = palw_t12_drill_genesis_utxos_v1(salt);
    let mut split = kaspa_pq_validator_core::ValidatorKey::from_seed(fee_key.seed).build_funded_split_tx(
        outpoint,
        &coins[&outpoint],
        1_000_000,
        20,
        params.storage_mass_parameter,
    )?;
    split.finalize();
    Ok(serde_json::json!({"id":split.id(),"transaction":kaspa_rpc_core::RpcTransaction::from(&split)}))
}

pub(super) fn phase(
    params: &Params,
    state: &PalwChainStateV2,
    committed: Hash64,
    config: &Path,
    stage: &str,
    args: &[String],
) -> Result<(), Box<dyn std::error::Error>> {
    let [header_root, artifact_file, split, accepting_daa, anchor, fee_cap] = args else {
        return Err("expected CHILD_COMMITMENT ARTIFACT SPLIT_JSON ACCEPTING_DAA OPENING_BLOCK FEE_CAP".into());
    };
    let salt = PalwDrillSaltV1::from_bytes([31; 32]).unwrap();
    let point = state.last_point().ok_or("empty paid setup state")?;
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
        return Err("inactive native consensus".into());
    };
    if header_root.parse::<Hash64>()? != committed {
        return Err("carriage does not open the selected child commitment".into());
    }
    let fees_wire: serde_json::Value = serde_json::from_slice(&fs::read(split)?)?;
    if !params.private_paid_qf1() {
        return Err("paid setup requires its isolated genesis".into());
    }
    let rpc: kaspa_rpc_core::RpcTransaction = serde_json::from_value(fees_wire["transaction"].clone())?;
    let fee_txid: Hash64 = serde_json::from_value(fees_wire["id"].clone())?;
    let split_tx: kaspa_consensus_core::tx::Transaction = rpc.clone().try_into()?;
    if split_tx.id() != fee_txid
        || split_tx.inputs.len() != 1
        || split_tx.inputs[0].previous_outpoint != palw_t12_drill_fee_float_outpoint_v1(&salt, 4)
    {
        return Err("split does not spend the assigned genesis fee float".into());
    }
    let key = PalwDrillKeyV1::derive(&salt, PalwDrillKeyRoleV1::Bond, 4);
    let chain = params.net.to_string();
    let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(chain.as_bytes(), Some(params.genesis.hash));
    let artifact_class: Hash64 = private_paid::CLASS.parse()?;
    let object_path = config.join("paid-registration.borsh");
    let object_read =
        || -> Result<PalwConsensusObjectV2, Box<dyn std::error::Error>> { Ok(borsh::from_slice(&fs::read(&object_path)?)?) };
    let mut packets = BTreeMap::new();
    match stage {
        "--paid-enroll" => {
            packets.insert(0, fs::read(config.join("admission-enrollment.payload"))?);
        }
        "--paid-propose" => {
            let artifact = misaka_palw_tir_exec::node::TirArtifactV1::open(artifact_file.as_ref())?;
            let instance = misaka_palw_sdk::qf1_local::bind(&artifact)?;
            let id = instance.identity();
            if id.class != artifact_class || id.descriptor.to_string() != private_paid::DESCRIPTOR {
                return Err("different fixed-scale instance".into());
            }
            let class = artifact.class()?;
            let canonical =
                palw_tir_canonical_context_v1(&class, id.class, palw_tir_attempt_canonical_v1(&class).ok_or("missing canonical job")?)
                    .ok_or("canonical QF1 job")?;
            let floor = bundle.base_class_id;
            let card = palw_t12_drill_cards_v1(&salt).into_iter().nth(4).ok_or("missing registrant card")?;
            let bond = PalwBondKeyV2(palw_t12_drill_premine_outpoint_v1(&salt, card.premine_index));
            if state.bond(&bond).is_none_or(|b| b.pubkey != card.bond.pubkey) {
                return Err("registrant bond does not match".into());
            }
            let mut obj = palw_tir_post_genesis_registration_v1(
                class,
                canonical,
                id.inventory,
                0,
                state.class_target(&floor).ok_or("floor target")?.target,
                state.class(&floor).ok_or("floor slash")?.slash_value_per_pwu,
                point.daa_score.checked_add(8).ok_or("activation overflow")?,
                bond,
                Vec::new(),
                bundle.court.max_step_leaf_count(),
            )
            .map_err(|e| format!("{e:?}"))?;
            let PalwConsensusObjectV2::ClassRegisteredTirV1 {
                class_id,
                share_permille,
                activation_daa,
                artifact_root,
                slash_value_per_pwu,
                initial_target,
                pwu_rule,
                admission,
            } = &mut obj
            else {
                return Err("wrong registration kind".into());
            };
            let message = palw_tir_class_registration_message_v1(
                network,
                *class_id,
                *share_permille,
                *activation_daa,
                &admission.registrant_bond,
                *artifact_root,
                *slash_value_per_pwu,
                *initial_target,
                pwu_rule,
                &admission.canonical,
                &admission.class,
            );
            admission.signature = ml_dsa_87::sign(
                &card.bond.keypair().signing_key,
                message.as_byte_slice(),
                PALW_TIR_CLASS_REGISTRATION_MLDSA87_CONTEXT_V1,
                super::paid_qf1::randomness()?,
            )
            .map_err(|_| "registrant signature")?
            .as_ref()
            .to_vec();
            // Expose the selected chain's exact compatibility refusal before spending either
            // proposal carrier. The node checks the object again at the actual carrying DAA.
            let families = state.chain_certified_families(kaspa_consensus_core::palw_state_v2::PalwCertifiedLaneV1::Attempt);
            kaspa_consensus_core::palw_tir_registration_dispatch_v1::palw_tir_registration_preflight_selected_at_v1(
                params,
                bundle,
                &obj,
                point.daa_score,
                &families,
            )
            .map_err(|why| format!("paid TIR candidate at selected DAA {}: {why}", point.daa_score))?;
            let authority = state.mad2_admission_authority().ok_or("authority enrollment missing")?;
            let (_, readout): (Vec<u8>, ReadoutMetadata) = borsh::from_slice(&instance.program_disclosure()?)?;
            let proposal = AdmissionProposal {
                proposal_id: id.descriptor,
                model: id.class,
                artifact_root: id.inventory,
                registration_ref: registration::registration_ref(&obj).ok_or("registration reference")?,
                readout,
                descriptor: id.descriptor,
                kernel_contract: registration::active_kernel(params, point.daa_score).ok_or("inactive QF1 kernel")?,
                measurement_ref: None,
                policy: authority.policy,
                policy_version: authority.version,
                generation: 1,
                deadline_exclusive: point.daa_score.checked_add(100).ok_or("proposal deadline overflow")?,
            };
            packets.insert(1, proposal.evidence_payload()?);
            packets.insert(2, registration::candidate_payload(&obj)?);
            let mut file = fs::OpenOptions::new().create_new(true).write(true).mode(0o600).open(&object_path)?;
            file.write_all(&borsh::to_vec(&obj)?)?;
            file.sync_all()?;
        }
        "--paid-vote" => {
            let anchor: Hash64 = anchor.parse()?;
            let proposal = state.common_admission_pending(anchor, point.daa_score).ok_or("no pending common proposal")?;
            let obj = object_read()?;
            if proposal.descriptor.to_string() != private_paid::DESCRIPTOR
                || proposal.model != artifact_class
                || proposal.artifact_root.to_string() != private_paid::INVENTORY
                || !proposal
                    .matches_registration(&obj, registration::active_kernel(params, point.daa_score).ok_or("inactive QF1 kernel")?)
            {
                return Err("pending proposal differs from checked real registration".into());
            }
            let keys = (170..174u8).map(|i| ml_dsa_87::generate_key_pair([i; 32])).collect::<Vec<_>>();
            let public = keys.iter().map(|k| k.verification_key.clone()).collect::<Vec<_>>();
            let roster = AdmissionRoster { chain_id: &chain, genesis: params.genesis.hash, epoch: 1, keys: &public, fault_budget: 1 };
            let ballot = OpenProposal::read_common_carriage(&roster, state, anchor)?;
            let signatures = (0..3)
                .map(|i| ballot.sign_common_carriage(state, config, i as u32, &keys[i], Vote::Yes, super::paid_qf1::randomness()?))
                .collect::<Result<Vec<_>, _>>()?;
            let rows = signatures
                .iter()
                .enumerate()
                .map(|(i, signature)| AdmissionSignature { slot: i as u32, signature })
                .collect::<Vec<_>>();
            packets.insert(3, ballot.assigned_quorum_payload(Vote::Yes, &rows)?);
        }
        "--paid-service" => {
            // The source header opens its selected parent's state via Rule E.
            // Use its independently checked body as the parent of the plan carrier.
            let mut bytes = Vec::new();
            fs::File::open(anchor)?.take(65537).read_to_end(&mut bytes)?;
            if bytes.len() > 65536 {
                return Err("oversize service parent header".into());
            }
            let rpc: kaspa_rpc_core::RpcHeader = serde_json::from_slice(&bytes)?;
            let header: kaspa_consensus_core::header::Header = rpc.try_into()?;
            let parent = header.hash;
            let daa = header.daa_score;
            if kaspa_consensus_core::hashing::header::hash(&header) != parent
                || !header.direct_parents().contains(&point.block)
                || header.palw_state_root != committed
            {
                return Err("service signing parent does not open the pinned carriage".into());
            }
            use kaspa_consensus_core::palw_tb1::mad2_admission::service::{PERIOD_DAA, Plan};
            let period = (daa / PERIOD_DAA).checked_add(1).ok_or("service period overflow")?;
            if state.moe3_service_plan(period).is_some() {
                return Err("period already authorized".into());
            }
            let authority = state.mad2_admission_authority().ok_or("missing service authority")?;
            let keys = (170..174u8).map(|i| ml_dsa_87::generate_key_pair([i; 32])).collect::<Vec<_>>();
            let public = keys.iter().map(|k| k.verification_key.clone()).collect::<Vec<_>>();
            let roster = AdmissionRoster { chain_id: &chain, genesis: params.genesis.hash, epoch: 1, keys: &public, fault_budget: 1 };
            let cards = palw_t12_drill_cards_v1(&salt);
            let payees = cards
                .iter()
                .take(keys.len())
                .map(|c| {
                    let bond = PalwBondKeyV2(palw_t12_drill_premine_outpoint_v1(&salt, c.premine_index));
                    state
                        .bond(&bond)
                        .filter(|r| r.pubkey == c.bond.pubkey)
                        .map(|r| r.payout_payload)
                        .ok_or("service payee has no pinned native bond")
                })
                .collect::<Result<Vec<_>, _>>()?;
            let plan = Plan { parent, period, payees };
            let signatures = (0..3)
                .map(|i| {
                    roster.sign_service_at_cut(
                        authority,
                        parent,
                        daa,
                        &plan,
                        config,
                        i as u32,
                        &keys[i],
                        super::paid_qf1::randomness()?,
                    )
                })
                .collect::<Result<Vec<_>, _>>()?;
            let rows = signatures
                .iter()
                .enumerate()
                .map(|(i, signature)| AdmissionSignature { slot: i as u32, signature })
                .collect::<Vec<_>>();
            packets.insert(17, roster.service_payload_at_cut(authority, parent, daa, &plan, &rows)?);
        }
        "--paid-service-ready" => {
            let period = anchor.parse::<u64>()?;
            let (owner, plan) = state.moe3_service_plan(period).ok_or("no committed service plan for period")?;
            if plan.period != period || state.mad2_admission_authority().is_none_or(|a| a.block != owner) || plan.payees.len() != 4 {
                return Err("committed plan differs from isolated roster".into());
            }
            println!(
                "{}",
                serde_json::json!({"period":period,"authority":owner,"parent":plan.parent,"payees":plan.payees,
                "periodDaa":kaspa_consensus_core::palw_tb1::mad2_admission::service::PERIOD_DAA,"daa":point.daa_score})
            );
            return Ok(());
        }
        "--paid-register" => {
            let decision = state.common_admission_decision(anchor.parse()?).ok_or("decision missing")?;
            let obj = object_read()?;
            if !decision.yes
                || !decision
                    .proposal
                    .matches_registration(&obj, registration::active_kernel(params, point.daa_score).ok_or("inactive QF1 kernel")?)
            {
                return Err("accepted YES differs from fixed registration".into());
            }
            packets.insert(4, borsh::to_vec(&PalwLifecycleTxPayloadV2 { version: PALW_LIFECYCLE_TX_VERSION_V2, object: obj })?);
        }
        "--paid-ready" => {
            let decision = state.common_admission_decision(anchor.parse()?).ok_or("missing admission decision")?;
            if !decision.yes
                || state.class(&artifact_class).is_none_or(|c| c.artifact_root.to_string() != private_paid::INVENTORY)
                || state.moe3_market(artifact_class).is_none()
                || state.effective_common_admission(artifact_class) != Some(decision)
                || !state.common_model_mining_authorized(artifact_class, point.daa_score)
            {
                return Err("registered QF1 class is not authorized at this cutoff".into());
            }
            let cards = palw_t12_drill_cards_v1(&salt);
            let producer = PalwBondKeyV2(palw_t12_drill_premine_outpoint_v1(&salt, cards[5].premine_index));
            let bond = state.bond(&producer).ok_or("producer bond absent")?;
            let beneficiary = kaspa_consensus_core::palw_tb1::exec_registration::bonded_beneficiary(&producer, bond.payout_payload);
            println!(
                "{}",
                serde_json::json!({"accepted":anchor,"beneficiary":beneficiary,"accounting":state.bond_budget().ok_or("native budget absent")?.header.policy_digest,"daa":point.daa_score})
            );
            return Ok(());
        }
        _ => return Err("unknown paid setup phase".into()),
    };
    let config = kaspa_consensus_core::config::Config::new(params.clone());
    let transactions = packets
        .into_iter()
        .map(|(index, bytes)| -> Result<_, Box<dyn std::error::Error>> {
            let output = rpc.outputs.get(index as usize).ok_or("fee output missing")?;
            let entry = kaspa_consensus_core::tx::UtxoEntry::new(
                output.value,
                output.script_public_key.clone(),
                accepting_daa.parse()?,
                false,
            );
            let mut tx = kaspa_pq_validator_core::palw_carrier::fund_holder_carrier(
                &config,
                &key.keypair(),
                TransactionOutpoint::new(fee_txid, index),
                &entry,
                bytes,
                fee_cap.parse()?,
            )?;
            tx.finalize();
            Ok(kaspa_rpc_core::RpcTransaction::from(&tx))
        })
        .collect::<Result<Vec<_>, _>>()?;
    println!(
        "{}",
        serde_json::json!({"transactions":transactions,"class":artifact_class,
        "periodDaa":kaspa_consensus_core::palw_tb1::mad2_admission::service::PERIOD_DAA})
    );
    Ok(())
}

/// Re-open existing independently funded seats without creating a key or signing.
pub(super) fn resume_seats(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let [config, f0, f1, f2, f3, f4] = args else { return Err("expected CONFIG and five retained split outpoints".into()) };
    let root = Path::new(config);
    let salt = PalwDrillSaltV1::from_bytes([31; 32]).unwrap();
    let params = kaspad_lib::private_integration::private_paid_qf1_config_params(&salt, root)?;
    let fees = [f0, f1, f2, f3, f4];
    let mut rows = Vec::new();
    for (index, card) in palw_t12_drill_cards_v1(&salt).iter().enumerate() {
        let key = root.join("paid").join(format!("floor-{index}.hex"));
        let bond = palw_t12_drill_premine_outpoint_v1(&salt, card.premine_index);
        if fs::read_to_string(&key)?.trim() != faster_hex::hex_string(&card.bond.seed) {
            return Err("retained signer does not match its original bond".into());
        }
        let fee = fees.get(index).map(|s| s.to_string()).unwrap_or_else(|| {
            let p = palw_t12_drill_fee_float_outpoint_v1(&salt, index as u32);
            format!("{}:{}", p.transaction_id, p.index)
        });
        rows.push(serde_json::json!({"key":key.canonicalize()?,"bond":format!("{}:{}",bond.transaction_id,bond.index),
            "fee":fee,"address":card.bond.address(params.prefix()).to_string()}));
    }
    println!("{}", serde_json::json!(rows));
    Ok(())
}
