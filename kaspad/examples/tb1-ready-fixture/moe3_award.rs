use kaspa_consensus_core::{Hash64, config::params::Params, palw_state_v2::PalwChainStateV2};
use serde_json::json;

pub(super) fn observe(
    state: &PalwChainStateV2,
    params: &Params,
    committed: Hash64,
    args: &[String],
) -> Result<(), Box<dyn std::error::Error>> {
    let [claim, attempt, work, model, reservation] = args else {
        return Err("expected CLAIM ATTEMPT WORK MODEL RESERVATION".into());
    };
    let mut attempt_id = [0; 32];
    if attempt.len() != 64 {
        return Err("expected a 32-byte attempt".into());
    }
    faster_hex::hex_decode(attempt.as_bytes(), &mut attempt_id)?;
    let receipt =
        state.moe3_terminal_award(claim.parse()?, &attempt_id).ok_or("terminal award or matching one-use records missing")?;
    if receipt.work != work.parse::<Hash64>()?
        || receipt.model != model.parse::<Hash64>()?
        || receipt.reservation != reservation.parse::<Hash64>()?
    {
        return Err("award differs from the expected job".into());
    }
    receipt.check_conservation()?;
    let recipient = state.moe3_award_position_destination(claim.parse()?)?;
    if receipt.miner_atoms == 0 || receipt.lp_atoms == 0 || receipt.unallocated_cash != 0 {
        return Err("expected a filled MOE3 award with miner and LP POSITION".into());
    }
    println!(
        "{}",
        json!({
            "committedRoot": committed, "genesisHash": params.genesis.hash, "consensusParamsId": params.consensus_params_id().to_string(),
            "claim": claim, "attempt": attempt, "work": work, "model": model, "reservation": reservation,
            "positionDestination":if recipient.is_some() { "wallet" } else { "bond" }, "positionRecipient":recipient,
            "minerTx": receipt.miner.0.transaction_id, "minerIndex": receipt.miner.0.index,
            "source": receipt.source, "awardBlock": receipt.block, "marketTerminal": receipt.market_terminal,
            "coinbaseSompi": receipt.coinbase, "purchaseSompi": receipt.purchase, "lpCashSompi": receipt.lp_cash,
            "panelSompi": receipt.panel, "bftSompi": receipt.bft, "bftPaid": receipt.bft_paid,
            "bftAuthority": receipt.bft_authority, "unallocatedCashSompi": receipt.unallocated_cash,
            "grossAtoms": receipt.gross_atoms.to_string(), "lpAtoms": receipt.lp_atoms.to_string(), "minerAtoms": receipt.miner_atoms.to_string()
        })
    );
    Ok(())
}

pub(super) fn market(state: &PalwChainStateV2, params: &Params, committed: Hash64, args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    use kaspa_consensus_core::{palw_state_v2::PalwBondKeyV2, tx::TransactionOutpoint};
    let [model, tx, index, tail @ ..] = args else { return Err("expected MODEL MINER_BOND_TX INDEX [RECIPIENT]".into()) };
    let recipient = match tail {
        [] => None,
        [payload] => Some(payload.parse::<Hash64>()?),
        _ => return Err("expected one Wallet recipient".into()),
    };
    let model = model.parse::<Hash64>()?;
    let miner = PalwBondKeyV2(TransactionOutpoint::new(tx.parse()?, index.parse()?));
    let pool = state.moe3_market(model).ok_or("missing native market")?;
    let daa = state.last_point().ok_or("missing market point")?.daa_score;
    // No creator payout exists from which to infer a burn-only Buy move index.
    // Compare the bounded market queue at both commitments instead.
    let pending = state.pending_payouts_iter()
        .filter(|(key, _)| key.as_bytes()[0] == kaspa_consensus_core::palw_state_v2::PALW_STATE_V2_MODEL_PAYOUT_KEY_PREFIX)
        .map(|(key, row)| (key.to_string(), (row.payload, row.amount)))
        .collect::<std::collections::BTreeMap<_, _>>();
    pool.effective_reserve().map_err(|_| "invalid pool supply or reserve")?;
    println!(
        "{}",
        json!({
            "committedRoot":committed, "stateDaa":daa, "burnOnly":params.moe3_burn_only_at(daa), "realCash":pool.real_cash.to_string(), "virtualCash":pool.virtual_cash.to_string(),
            "seedFloor":pool.seed_floor.to_string(), "inventory":pool.inventory.to_string(), "holders":pool.holders.to_string(),
            "retired":pool.retired.to_string(), "issued":pool.issued.to_string(),
            "marketPayouts":pending, "poolPhiIn":state.improvement_pool(&model).map_or(0, |pool| pool.phi_in).to_string(),
            "minerPosition":state.moe3_position_atoms(model, miner).to_string(),
            "positionRecipient":recipient, "walletAtoms":recipient.map(|owner| state.moe3_wallet_atoms(model, owner).to_string()),
            "walletNonce":recipient.map(|owner| state.moe3_next_nonce(model, owner)).transpose()
                .map_err(|_| "invalid Wallet nonce")?.map(|n| n.to_string())
        })
    );
    Ok(())
}

/// Read the post-award market, miner bond and trading wallet from one public commitment.
pub(super) fn public_position(
    state: &PalwChainStateV2, params: &Params, committed: Hash64, args: &[String],
) -> Result<(), Box<dyn std::error::Error>> {
    use kaspa_consensus_core::palw_model_market_v1::moe3::trade::Creator;
    let [header_root, claim, attempt_hex, payer, evidence @ ..] = args else {
        return Err("expected HEADER_COMMITMENT CLAIM ATTEMPT PAYER [AWARD_BLOCK_JSON | ORDER_BLOCK_JSON TXID SIDE]".into());
    };
    if header_root.parse::<Hash64>()? != committed || attempt_hex.len() != 64 {
        return Err("invalid public state commitment or attempt length".into());
    }
    let claim: Hash64 = claim.parse()?;
    let payer: Hash64 = payer.parse()?;
    let mut attempt = [0; 32];
    faster_hex::hex_decode(attempt_hex.as_bytes(), &mut attempt)?;
    let point = state.last_point().ok_or("missing public state point")?;
    let award = state.moe3_terminal_award(claim, &attempt).ok_or("missing terminal award or its one-use records")?;
    award.check_conservation()?;
    let recipient = state.moe3_award_position_destination(claim)?;
    if award.miner_atoms == 0 { return Err("award did not distribute miner POSITION".into()); }
    let market = state.moe3_market(award.model).ok_or("missing rewarded model market")?;
    market.effective_reserve().map_err(|_| "inconsistent market reserves or supply")?;
    let creator = match state.moe3_creator(award.model, point.daa_score, params.palw_current_protocol_cut()) {
        Some(Creator::Genesis) => Some("genesis"),
        Some(Creator::Registered | Creator::LegacyRegistered | Creator::Developer) => Some("registered"),
        None => None,
    };
    if let [award_file] = evidence {
        use kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardSource;
        use kaspa_consensus_core::palw_state_v2::moe3_award::source_script;
        let block = super::paid_qf1::accepted_body(award_file.as_ref(), 64 << 20)?;
        if block.hash() != award.block { return Err("funding block differs from terminal award".into()); }
        let reference = Moe2AwardSource::from_transactions(block.transactions.iter()).map_err(|error| error.reason())?.reference;
        let funding = state.moe3_issued_funding(claim).ok_or("missing issued award funding")?;
        let (consumer, horizon) = state.moe3_consumed_slot(award.reservation)?.ok_or("missing consumed EXEC reservation")?;
        if consumer != claim || reference.claim != claim || reference.attempt != attempt || funding.attempt != attempt
            || reference.reservation != award.reservation {
            return Err("award funding differs from the consumed claim or slot".into());
        }
        let v2 = params.moe3_market_burn_active(funding.source_daa);
        if funding.expiry_close_slot != v2.then_some((reference.close, reference.slot)) {
            return Err("award funding differs from issuance policy".into());
        }
        let script = source_script(params.genesis.hash, reference, v2);
        let cb = block.transactions.first().filter(|tx| tx.is_coinbase()).ok_or("award lacks coinbase")?;
        let output = cb.outputs.get(funding.outpoint.index as usize).ok_or("award funding index absent")?;
        if cb.id() != funding.outpoint.transaction_id || output.script_public_key != script
            || output.value != funding.output_value || output.value < award.coinbase {
            return Err("award coinbase output differs from issued funding".into());
        }
        println!("{}", json!({"block":block.hash(), "claim":claim,"attempt":attempt_hex,"reservation":award.reservation,
            "close":reference.close,"slot":reference.slot,"txid":cb.id(),"index":funding.outpoint.index,
            "sourceDaa":funding.source_daa,"outputSompi":output.value,"subsidySompi":award.coinbase,"liabilityUntilDaa":horizon}));
        return Ok(());
    }
    let order_evidence = match evidence {
        [] => None,
        [file, id, side, funding_files @ ..] => {
            use kaspa_consensus_core::palw_state_v2::moe3_order::{Order, Side, TAG};
            let block = super::paid_qf1::accepted_body(file.as_ref(), 64 << 20)?;
            let id: Hash64 = id.parse()?;
            let tx = block.transactions.iter().find(|tx| tx.id() == id).ok_or("order txid absent from authenticated block")?;
            if tx.subnetwork_id != kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE {
                return Err("order uses another subnetwork".into());
            }
            let order: Order = borsh::from_slice(tx.payload.strip_prefix(TAG).ok_or("missing MOE3 order")?)?;
            if order.genesis != params.genesis.hash || order.model != award.model || order.bond != Some(award.miner)
                || state.bond(&award.miner).is_none_or(|bond| bond.payout_payload != payer) {
                return Err("order differs from the rewarded model, bond or payout".into());
            }
            let legs = match (side.as_str(),order.side) {
                ("buy", Side::Buy { gross, min_atoms, sink_index }) => {
                    if tx.outputs.get(sink_index as usize).is_none_or(|out| out.value != gross || out.script_public_key != order.sink(payer)) {
                        return Err("order cash sink mismatch".into());
                    }
                    json!({"grossSompi":gross, "minAtoms":min_atoms.to_string()})
                }
                ("sell", Side::Sell { atoms, min_net }) => json!({"atoms":atoms.to_string(), "minNetSompi":min_net}),
                _ => return Err("wrong POSITION order side".into()),
            };
            // Output values are covered by the native previous transaction ID.
            // Authenticate each supplied block body and resolve the exact output index.
            let mut inputs = std::collections::BTreeMap::new();
            for input in &tx.inputs {
                if inputs.insert((input.previous_outpoint.transaction_id, input.previous_outpoint.index), None::<u64>).is_some() {
                    return Err("duplicate POSITION funding input".into());
                }
            }
            let mut resolve = |source: &kaspa_consensus_core::block::Block| -> Result<(), Box<dyn std::error::Error>> {
                for prev in source.transactions.iter() {
                    let prev_id = prev.id();
                    for ((_, index), amount) in inputs.range_mut((prev_id, 0)..=(prev_id, u32::MAX)) {
                        *amount = Some(prev.outputs.get(*index as usize).ok_or("POSITION funding output missing")?.value);
                    }
                }
                Ok(())
            };
            resolve(&block)?;
            for path in funding_files {
                resolve(&super::paid_qf1::accepted_body(path.as_ref(), 64 << 20)?)?;
            }
            let missing: Vec<_> = inputs.iter().filter(|(_, value)| value.is_none()).map(|((id, index), _)| json!({"transactionId":id, "index":index})).collect();
            let output_total = tx.outputs.iter().try_fold(0u64, |sum, out| sum.checked_add(out.value)).ok_or("order output overflow")?;
            let fee = order_network_fee(inputs.values().copied(), output_total)?;
            Some(json!({"txid":id,"sourceBlock":block.hash(),"side":side,"terms":legs,"deadline":order.deadline,
                "networkFeeSompi":fee.map(|v| v.to_string()), "unresolvedFeeInputs":missing,
                "maxWindowDaa":kaspa_consensus_core::palw_model_market_v1::PALW_MODEL_SELL_MAX_WINDOW_DAA_V1}))
        }
        _ => return Err("order evidence requires block, transaction ID and side".into()),
    };
    println!("{}", json!({
        "order":order_evidence,"reservation":award.reservation,"awardSource":award.source,"marketTerminal":award.market_terminal,
        "coinbaseSompi":award.coinbase,"purchaseSompi":award.purchase,"lpCashSompi":award.lp_cash,
        "panelSompi":award.panel,"bftSompi":award.bft,"bftPaid":award.bft_paid,"bftAuthority":award.bft_authority,"lpAtoms":award.lp_atoms.to_string(),
        "committedRoot":committed,"genesis":params.genesis.hash,"block":point.block,"daa":point.daa_score,
        "claim":claim,"attempt":attempt_hex,"awardBlock":award.block,"work":award.work,"model":award.model,
        "grossAtoms":award.gross_atoms.to_string(),"rewardAtoms":award.miner_atoms.to_string(),"minerBondTx":award.miner.0.transaction_id,"minerBondIndex":award.miner.0.index,
        "positionDestination":if recipient.is_some() { "wallet" } else { "bond" }, "positionRecipient":recipient,
        "bondPayout":state.bond(&award.miner).map(|b| b.payout_payload),
        "bondAtoms":state.moe3_position_atoms(award.model, award.miner).to_string(),
        "payer":payer,"walletAtoms":state.moe3_wallet_atoms(award.model,payer).to_string(),"creator":creator,
        "realCash":market.real_cash.to_string(),"virtualCash":market.virtual_cash.to_string(),"seedFloor":market.seed_floor.to_string(),
        "inventory":market.inventory.to_string(),"holders":market.holders.to_string(),"retired":market.retired.to_string(),
        "issued":market.issued.to_string()
    }));
    Ok(())
}

fn order_network_fee(inputs: impl Iterator<Item = Option<u64>>, outputs: u64) -> Result<Option<u64>, &'static str> {
    let mut total = 0u64;
    for amount in inputs {
        let Some(amount) = amount else { return Ok(None) };
        total = total.checked_add(amount).ok_or("order input overflow")?;
    }
    total.checked_sub(outputs).map(Some).ok_or("order outputs exceed funding")
}

#[test]
fn position_network_fee_requires_every_previous_output() {
    assert_eq!(order_network_fee([Some(100), Some(20)].into_iter(), 117), Ok(Some(3)));
    assert_eq!(order_network_fee([Some(100), None].into_iter(), 117), Ok(None));
    assert!(order_network_fee([Some(100)].into_iter(), 117).is_err());
    assert!(order_network_fee([Some(u64::MAX), Some(1)].into_iter(), 0).is_err());
}

/// Older callers omit the profile and use the original isolated Final network.
fn network_args(args: &[String]) -> Result<(Params, &[String]), Box<dyn std::error::Error>> {
    use kaspa_consensus_core::config::drill::PalwDrillSaltV1;
    let (config, rest) = args.split_first().ok_or("expected CONFIG")?;
    let (profile, fields) = match rest {
        [flag, profile, fields @ ..] if flag == "--profile" => (profile.as_str(), fields),
        _ => ("fow1-public-final-v1", rest),
    };
    let salt = PalwDrillSaltV1::from_bytes([31; 32]).unwrap();
    Ok((super::fixture_params(&salt, config.as_ref(), profile)?, fields))
}

/// Generate the binary extraData for an ordinary getBlockTemplate request.
pub(super) fn source_request(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    use kaspa_consensus_core::{
        palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
        palw_state_v2::moe3_award::{source_script, source_template_request_at},
    };
    let (params, fields) = network_args(args)?;
    let (fields, parent) = match fields {
        [args @ .., flag, parent] if flag == "--parent" => (args, Some(parent.parse::<Hash64>()?)),
        _ => (fields, None),
    };
    let (fields, expiry_burn) = match fields {
        [rest @ .., flag, source_daa] if flag == "--source-daa" => (rest, params.moe3_market_burn_active(source_daa.parse()?)),
        _ => (fields, false),
    };
    let [claim, attempt, close, slot, reservation] = fields else {
        return Err("expected CONFIG [--profile PROFILE] CLAIM ATTEMPT CLOSE SLOT RESERVATION [--source-daa DAA] [--parent HASH]".into());
    };
    let mut attempt_id = [0; 32];
    if attempt.len() != 64 {
        return Err("expected 32-byte attempt".into());
    }
    faster_hex::hex_decode(attempt.as_bytes(), &mut attempt_id)?;
    let reference = Moe2AwardReference {
        claim: claim.parse()?,
        attempt: attempt_id,
        close: close.parse()?,
        slot: slot.parse()?,
        reservation: reservation.parse()?,
    };
    let genesis = params.genesis.hash;
    let extra = String::from_utf8(source_template_request_at(genesis, reference, expiry_burn))?;
    if let Some(parent) = parent {
        println!("{}", json!({"parent":parent,"extraData":extra}));
    } else {
        println!("{}", json!({"genesis":genesis,"extraData":extra,
            "expectedMinerScript":faster_hex::hex_string(source_script(genesis, reference, expiry_burn).script())}));
    }
    Ok(())
}

/// Recover the funding output from the two block bodies committed by their headers.
pub(super) fn funding(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    use kaspa_consensus::processes::coinbase::CoinbaseManager;
    use kaspa_consensus_core::{
        hashing::header::hash,
        header::Header,
        merkle::calc_hash_merkle_root,
        palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
        palw_state_v2::moe3_award::{TAG, source_script},
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        tx::Transaction,
    };
    use kaspa_rpc_core::{RpcHeader, RpcTransaction};
    use std::io::Read;
    let (params, fields) = network_args(args)?;
    let [source, award, claim, attempt, reservation, cash] = fields else {
        return Err("expected CONFIG [--profile PROFILE] SOURCE AWARD CLAIM ATTEMPT RESERVATION SOMPI".into());
    };
    let cash: u64 = cash.parse()?;
    let mut bytes = Vec::new();
    const LIMIT: u64 = 64 << 20;
    std::io::stdin().take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err("award body capture exceeds size bound".into());
    }
    let blocks: [(RpcHeader, Vec<RpcTransaction>); 2] = serde_json::from_slice(&bytes)?;
    let source_daa = blocks[0].0.daa_score;
    let mut bodies = Vec::new();
    for ((header, transactions), expected) in blocks.into_iter().zip([source, award]) {
        let header: Header = header.try_into()?;
        let transactions = transactions.into_iter().map(Transaction::try_from).collect::<Result<Vec<_>, _>>()?;
        if hash(&header) != expected.parse::<Hash64>()? || calc_hash_merkle_root(transactions.iter()) != header.hash_merkle_root {
            return Err("award body differs from its pinned header".into());
        }
        bodies.push(transactions);
    }
    let source_tx = bodies[0].first().filter(|t| t.is_coinbase()).ok_or("missing source coinbase")?;
    let award_tx = bodies[1].first().filter(|t| t.is_coinbase()).ok_or("missing award coinbase")?;
    let reference = Moe2AwardReference::from_transactions(&bodies[1]).map_err(|e| e.reason())?;
    if reference.claim != claim.parse::<Hash64>()?
        || faster_hex::hex_string(&reference.attempt) != *attempt
        || reference.reservation != reservation.parse::<Hash64>()?
        || cash == 0
        || bodies[1].iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.as_slice() == TAG).count() != 1
    {
        return Err("candidate funding reference differs from the award".into());
    }
    let script = source_script(params.genesis.hash, reference, params.moe3_market_burn_active(source_daa));
    let worker = CoinbaseManager::new(
        params.coinbase_payload_script_public_key_max_len,
        params.max_coinbase_payload_len,
        params.deflationary_phase_daa_score,
        params.pre_deflationary_phase_base_subsidy,
        params.target_time_per_block_history(),
    )
    .deserialize_coinbase_payload(&source_tx.payload)?;
    if worker.miner_data.script_public_key != script || worker.subsidy < cash {
        return Err("source subsidy or destination mismatch".into());
    }
    let mut matches = award_tx.outputs.iter().enumerate().filter(|(_, o)| o.script_public_key == script && o.value >= cash);
    let (index, output) = matches.next().ok_or("job funding output missing")?;
    if matches.next().is_some() {
        return Err("ambiguous job funding output".into());
    }
    println!(
        "{}",
        json!({"sourceBlock":source,"awardBlock":award,"sourceCoinbase":source_tx.id(),"fundingTx":award_tx.id(),
        "fundingIndex":index,"outputSompi":output.value,"allocatedSompi":cash,"sourceSubsidy":worker.subsidy,
        "script":faster_hex::hex_string(script.script()),"scriptPublicKey":script,"close":reference.close,"slot":reference.slot})
    );
    Ok(())
}

pub(super) fn service(state: &PalwChainStateV2, params: &Params, committed: Hash64, args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    use kaspa_consensus_core::{
        palw_state_v2::PalwBondKeyV2,
        palw_tb1::{mad2_admission::service::PERIOD_DAA, panel_payee},
        tx::TransactionOutpoint,
    };
    use std::io::Read;
    let [claim, tx, index, close, file, panel, bft, authority] = args else {
        return Err("expected CLAIM MINER_TX INDEX CLOSE BLOCK_JSON PANEL BFT AUTHORITY".into());
    };
    let mut bytes = Vec::new();
    const LIMIT: u64 = 64 << 20;
    std::fs::File::open(file)?.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err("oversize EXEC close".into());
    }
    let close_body: kaspa_rpc_core::RpcBlock = serde_json::from_slice(&bytes)?;
    let miner = PalwBondKeyV2(TransactionOutpoint::new(tx.parse()?, index.parse()?));
    let panel =
        panel_payee::moe3_service_outputs(state, claim.parse()?, miner, close.parse()?, &close_body.try_into()?, panel.parse()?)
            .map_err(|why| format!("cannot open signed Panel payment directions: {why:?}"))?;
    let source_daa = state.last_point().ok_or("missing source point")?.daa_score;
    let policy = params.palw_bmr1_policy.filter(|policy| source_daa >= policy.from_daa);
    let period = match policy {
        Some(policy) => policy.period(source_daa).ok_or("invalid BMR1 service period")?,
        None => source_daa / PERIOD_DAA,
    };
    let authority = authority.parse::<Hash64>()?;
    if state.mad2_admission_authority().is_none_or(|a| a.block != authority) {
        return Err("source BFT authority differs from award".into());
    }
    let bft = bft.parse::<u64>()?;
    let plan = state.read_bmr1_service_plan(policy, period).map_err(|e| format!("invalid BFT service ledger: {e:?}"))?;
    let bft_paid = plan.is_some();
    let bft_rows = match plan {
        Some((owner, plan)) if owner == authority && plan.period == period && !plan.payees.is_empty() => {
            plan.payments(bft).collect()
        }
        Some(_) => return Err("source BFT plan differs from award".into()),
        None => Vec::new(),
    };
    let entries = |rows: Vec<(Hash64, u64)>| {
        rows.into_iter()
            .map(|(payload, amount)| {
                let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&payload.as_bytes());
                json!({"payload":payload,"script":script,"amount":amount})
            })
            .collect::<Vec<_>>()
    };
    println!(
        "{}",
        json!({"committedRoot":committed,"panel":entries(panel),"bft":entries(bft_rows),"bftPaid":bft_paid,"period":period,"sourceDaa":source_daa,"servicePolicy":policy.map(|p| p.id())})
    );
    Ok(())
}

pub(super) fn queue(state: &PalwChainStateV2, committed: Hash64, payees: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    use kaspa_consensus_core::palw_state_v2::{PALW_V2_MAX_PAYOUTS_PER_BLOCK, palw_panel_payout_key_v1};
    let (body, payees) = match payees {
        [flag, file, rest @ ..] if flag == "--body" => (Some(super::paid_qf1::accepted_body(file.as_ref(), 64 << 20)?), rest),
        rest => (None, rest),
    };
    let scheduled: Vec<_> = state.pending_payouts_iter().take(PALW_V2_MAX_PAYOUTS_PER_BLOCK).collect();
    let batch: Vec<_> = scheduled.iter().map(|(_, payout)| {
        kaspa_consensus_core::tx::TransactionOutput::new(payout.amount,
            kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&payout.payload.as_bytes()))
    }).collect();
    let mut rows = Vec::new();
    for payee in payees {
        let payload = payee.parse::<Hash64>()?;
        let key = palw_panel_payout_key_v1(&payload);
        if let Some(row) = state.pending_payout(&key) {
            if row.payload != payload { return Err("payout queue key does not match recipient".into()); }
            let rank = scheduled.iter().position(|(k, _)| **k == key);
            let mut entry = json!({"payload":payload,"amount":row.amount,"scheduled":rank.is_some()});
            if let (Some(block), Some(rank)) = (&body, rank) {
                let cb = block.transactions.first().filter(|tx| tx.is_coinbase()).ok_or("missing service coinbase")?;
                let index = scheduled_vout(&cb.outputs, &batch, rank)?;
                entry["output"] = json!({"block":block.hash(),"txid":cb.id(),"index":index});
            }
            rows.push(entry);
        }
    }
    println!("{}", json!({"committedRoot":committed,"rows":rows}));
    Ok(())
}

/// Read the native sale-net row and optionally open its scheduled coinbase output.
pub(super) fn sell_payout(
    state: &PalwChainStateV2, params: &Params, committed: Hash64, args: &[String],
) -> Result<(), Box<dyn std::error::Error>> {
    use kaspa_consensus_core::palw_state_v2::{PALW_V2_MAX_PAYOUTS_PER_BLOCK, moe3_order::{order_creator_keys, sell_payout_key}};
    let [model, txid, daa, index, body @ ..] = args else {
        return Err("expected MODEL ORDER_TX ACCEPTING_DAA MOVE_INDEX [PAYMENT_BLOCK_JSON]".into());
    };
    let model = model.parse()?;
    let txid = txid.parse()?;
    let daa = daa.parse()?;
    let payout_key = |i| sell_payout_key(daa, i, &model, &txid);
    let index: u32 = if index == "auto" || index == "auto-creator" {
        // Local discovery bound only. An operator can supply any exact u32 move index.
        let mut matches = (0..1024).filter(|&i| {
            if index == "auto-creator" {
                order_creator_keys(daa, i, &model, &txid).iter().any(|key| state.pending_payout(key).is_some())
            } else {
                state.pending_payout(&payout_key(i)).is_some()
            }
        });
        let found = matches.next().ok_or("no matching order payout in first 1024 move indices; supply the exact order move index")?;
        if matches.next().is_some() { return Err("ambiguous native order payout rows".into()); }
        found
    } else {
        index.parse()?
    };
    let creator_keys = order_creator_keys(daa, index, &model, &txid);
    let (key, body) = match body {
        [flag, role, rest @ ..] if flag == "--leg" => {
            let key = match role.as_str() {
                "owner" => creator_keys[0],
                "contributor" => creator_keys[1],
                _ => return Err("unknown sale creator fee leg".into()),
            };
            (key, rest)
        }
        _ => (payout_key(index), body),
    };
    let row = state.pending_payout(&key);
    let rank = state.pending_payouts_iter().take(PALW_V2_MAX_PAYOUTS_PER_BLOCK).position(|(k, _)| *k == key);
    let scheduled = rank.is_some();
    let output = match body {
        [] => None,
        [file] if scheduled => {
            let row = row.ok_or("missing scheduled sell payout")?;
            let block = super::paid_qf1::accepted_body(file.as_ref(), 64 << 20)?;
            let coinbase = block.transactions.first().filter(|tx| tx.is_coinbase()).ok_or("missing native coinbase")?;
            let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&row.payload.as_bytes());
            let batch: Vec<_> = state.pending_payouts_iter().take(PALW_V2_MAX_PAYOUTS_PER_BLOCK).map(|(_, payout)| {
                kaspa_consensus_core::tx::TransactionOutput::new(
                    payout.amount, kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&payout.payload.as_bytes()),
                )
            }).collect();
            let vout = scheduled_vout(&coinbase.outputs, &batch, rank.ok_or("sale outside scheduled batch")?)?;
            Some(json!({"block":block.hash(),"txid":coinbase.id(),"index":vout,"script":script,"amount":row.amount}))
        }
        _ => return Err("expected one authenticated body for a scheduled sale payout".into()),
    };
    let creator_rows = creator_keys.map(|fee_key| {
        let fee = state.pending_payout(&fee_key);
        json!({"key":fee_key,"row":fee.map(|p| json!({"payload":p.payload,"amount":p.amount}))})
    });
    let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
        return Err("missing PALW market parameters".into());
    };
    let fee_terms = state.model_line_or_founding(&model).map(|line| {
        let owner = line.owner.and_then(|bond| state.bond(&bond)).map(|bond| bond.payout_payload);
        let contributor = state.model_version(&model, line.current).and_then(|v| v.adopted_from)
            .and_then(|id| state.model_proposals_of(&model).into_iter().find(|(key, _)| **key == id).map(|(_, p)| p.by))
            .and_then(|key| state.bond(&key)).map(|bond| bond.payout_payload);
        let phi = if bundle.state.improve_active_at(daa) && state.improvement_governed_at(&model, daa) {
            state.improvement_policy(&model).map_or(0, |policy| policy.phi_permille)
        } else { 0 };
        json!({"owner":owner,"contributor":contributor,"contributorPermille":line.contributor_permille_of_leg,"poolPermille":phi})
    });
    let pool_in = state.improvement_pool(&model).map_or(0, |pool| pool.phi_in);
    println!("{}", json!({"committedRoot":committed,"creatorFees":{"terms":fee_terms,"poolPhiIn":pool_in.to_string(),"owner":creator_rows[0],"contributor":creator_rows[1]},"key":key,"moveIndex":index,"scheduled":scheduled,
        "row":row.map(|p| json!({"payload":p.payload,"amount":p.amount})),"output":output}));
    Ok(())
}

/// Coinbase rendering writes this ordered batch contiguously, ahead of any inclusion bounty.
fn scheduled_vout<T: PartialEq>(outputs: &[T], batch: &[T], rank: usize) -> Result<usize, &'static str> {
    if rank >= batch.len() {
        return Err("sale outside scheduled batch");
    }
    // Only the optional inclusion bounty may follow the queue. Other rewards precede it.
    let mut starts = [0usize, 1].into_iter().filter_map(|trailing| {
        let end = outputs.len().checked_sub(trailing)?;
        let start = end.checked_sub(batch.len())?;
        (&outputs[start..end] == batch).then_some(start)
    });
    let start = starts.next().ok_or("scheduled payout batch absent from coinbase")?;
    if starts.next().is_some() {
        return Err("ambiguous scheduled payout batch");
    }
    Ok(start + rank)
}

#[cfg(test)]
mod sell_payout_tests {
    use super::scheduled_vout;

    #[test]
    fn ordered_batch_identifies_repeated_payments_and_refuses_ambiguous_offsets() {
        let batch = [10, 5, 5];
        assert_eq!(scheduled_vout(&[5, 10, 5, 5], &batch, 1), Ok(2));
        assert_eq!(scheduled_vout(&[5, 10, 5, 5, 7], &batch, 2), Ok(3));
        assert!(scheduled_vout(&[5, 5, 5], &[5, 5], 0).is_err());
        assert!(scheduled_vout(&[10, 5, 5, 7, 8], &batch, 1).is_err());
    }
}
