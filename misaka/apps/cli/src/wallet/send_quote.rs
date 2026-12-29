//! Unsigned ordinary-wallet quote. Only native ML-DSA-87 byte lengths are used;
//! no key, signature, or transaction bytes leave this module.
use super::*;
use std::{collections::HashSet, fs::File, io::{Read, Write}, path::Path};
use kaspa_addresses::Version;
use kaspa_consensus_core::{
    Hash64, constants::{MAX_TX_IN_SEQUENCE_NUM, TX_VERSION},
    hashing::sighash_type::SIG_HASH_ALL, subnets::SUBNETWORK_ID_NATIVE,
    tx::{PopulatedTransaction, ScriptPublicKey, Transaction, TransactionInput, TransactionOutput},
};
use kaspa_rpc_core::RpcUtxoEntry;
use kaspa_txscript::{MLDSA87_PK_LEN, MLDSA87_SIG_LEN, script_builder::ScriptBuilder};
use serde::{Deserialize, Serialize};

#[cfg(unix)]
pub(crate) mod journal;

const QUOTE_BYTES: u64 = 256 << 10;

fn error(e: impl std::fmt::Display) -> CliError {
    CliError::new(exit::GENERIC, e.to_string())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct QuotedInput {
    outpoint: TransactionOutpoint,
    utxo_entry: RpcUtxoEntry,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Quote {
    version: u16,
    purpose: String,
    genesis: Hash64,
    consensus_params_id: String,
    consensus_schedule_id: String,
    checkpoint: Hash64,
    virtual_daa_score: u64,
    pub(super) from: String,
    to: String,
    pub(super) amount_sompi: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exact_outpoint: Option<TransactionOutpoint>,
    pub(super) maximum_fee_sompi: u64,
    coinbase_only: bool,
    inputs: Vec<QuotedInput>,
    pub(super) fee_sompi: u64,
    pub(super) change_sompi: u64,
    compute_mass: u64,
    transient_mass: u64,
    storage_mass: u64,
    max_block_mass: u64,
}

pub(super) struct Plan {
    publication: kaspa_rpc_core::market_position::PositionPublication,
    pub(super) quote: Quote,
    pub(super) funding: Vec<(TransactionOutpoint, UtxoEntry)>,
}

pub(crate) fn signature_size_only() -> Result<Vec<u8>, CliError> {
    let mut signature = vec![0; MLDSA87_SIG_LEN + 1];
    signature[MLDSA87_SIG_LEN] = SIG_HASH_ALL.to_u8();
    // These are deliberately invalid placeholders; only their fixed sizes enter
    // MassCalculator. They are never signed, submitted, or serialized to a file.
    Ok(ScriptBuilder::new().add_data(&signature).map_err(error)?
        .add_data(&vec![0; MLDSA87_PK_LEN]).map_err(error)?.drain())
}

fn checked_masses(
    p: &Params, tx: &Transaction,
) -> Result<kaspa_consensus_core::mass::NonContextualMasses, CliError> {
    use kaspa_consensus_core::{constants::TRANSIENT_BYTE_TO_MASS_FACTOR, mass::transaction_estimated_serialized_size};
    // Callers create only bounded native-send shapes (at most 20 fixed-size inputs
    // and two fixed-size outputs). Override coefficients still require checked math.
    let size = transaction_estimated_serialized_size(tx);
    let scripts = tx.outputs.iter().try_fold(0u64, |sum, output| {
        sum.checked_add(2)?.checked_add(u64::try_from(output.script_public_key.script().len()).ok()?)
    }).ok_or_else(|| error("send script size overflows"))?;
    let sigops = tx.inputs.iter().try_fold(0u64, |sum, input| sum.checked_add(u64::from(input.sig_op_count)))
        .ok_or_else(|| error("send signature count overflows"))?;
    let compute = size.checked_mul(p.mass_per_tx_byte)
        .and_then(|n| n.checked_add(scripts.checked_mul(p.mass_per_script_pub_key_byte)?))
        .and_then(|n| n.checked_add(sigops.checked_mul(p.mass_per_sig_op)?))
        .ok_or_else(|| error("send compute mass overflows"))?;
    let transient = size.checked_mul(TRANSIENT_BYTE_TO_MASS_FACTOR)
        .ok_or_else(|| error("send transient mass overflows"))?;
    compute.checked_mul(10_000).ok_or_else(|| error("send relay fee arithmetic overflows"))?;
    let actual = mass_calc(p).calc_non_contextual_masses(tx);
    if (actual.compute_mass, actual.transient_mass) != (compute, transient) {
        return Err(error("native send mass algorithm differs from its checked quotation"));
    }
    Ok(actual)
}

pub(super) fn estimate_send_fee(p: &Params, payer: &ScriptPublicKey, count: usize) -> Result<u64, CliError> {
    estimate_payment_fee(p, payer, count, false)
}

pub(super) fn estimate_payment_fee(p: &Params, payer: &ScriptPublicKey, count: usize, consolidate: bool) -> Result<u64, CliError> {
    if count == 0 || count > MAX_INPUTS_PER_TX { return Err(error("unsupported send input count")); }
    let script = signature_size_only()?;
    let inputs = (0..count).map(|index| TransactionInput::new(
        TransactionOutpoint::new(Hash64::from_u64_word(index as u64), 0),
        script.clone(), MAX_TX_IN_SEQUENCE_NUM, 1,
    )).collect();
    let total = (u64::MAX / (2 * count as u64)) * count as u64;
    let value = total - kaspa_pq_validator_core::PALW_TX_FEE_FLOOR_SOMPI;
    let outputs = if consolidate {
        vec![TransactionOutput::new(value, payer.clone())]
    } else {
        vec![TransactionOutput::new(1, payer.clone()), TransactionOutput::new(value - 1, payer.clone())]
    };
    let shape = Transaction::new(TX_VERSION, inputs, outputs, 0, SUBNETWORK_ID_NATIVE, 0, vec![]);
    Ok(relay_fee_for_compute_mass(checked_masses(p, &shape)?.compute_mass))
}

/// Shared largest-first selection for the unsigned quote and ordinary send.
/// The caller supplies the same wallet maturity/collateral/reservation view.
pub(super) fn select(
    p: &Params, from: &Address, available: Vec<Funding>, amount: u64, coinbase_only: bool,
) -> Result<(Vec<(TransactionOutpoint, UtxoEntry)>, u64, u64), CliError> {
    if amount == 0 { return Err(error("--amount must be > 0 (sompi)")); }
    let payer = pay_to_address_script(from);
    let mut available: Vec<_> = available.into_iter()
        .filter(|u| u.selectable() && (!coinbase_only || u.entry.is_coinbase)).collect();
    available.sort_by(|a, b| b.amount.cmp(&a.amount).then_with(|| (a.outpoint.transaction_id, a.outpoint.index).cmp(&(b.outpoint.transaction_id, b.outpoint.index))));
    let mut funding = Vec::new();
    let mut seen = HashSet::new();
    let mut sum = 0u64;
    let mut fee = estimate_send_fee(p, &payer, 1)?;
    for u in available.into_iter().take(MAX_INPUTS_PER_TX.min(p.max_tx_inputs)) {
        if !seen.insert(u.outpoint) { return Err(error("wallet funding contains a duplicate input")); }
        if u.entry.script_public_key != payer || u.amount != u.entry.amount {
            return Err(error("wallet funding does not match its address or amount"));
        }
        sum = sum.checked_add(u.amount).ok_or_else(|| error("funding total overflows u64"))?;
        funding.push((u.outpoint, u.entry));
        fee = estimate_send_fee(p, &payer, funding.len())?;
        let needed = amount.checked_add(fee).ok_or_else(|| error("amount + fee overflows u64"))?;
        if sum >= needed { break; }
    }
    let needed = amount.checked_add(fee).ok_or_else(|| error("amount + fee overflows u64"))?;
    if funding.is_empty() || sum < needed {
        return Err(error(format!("insufficient selectable funds at {from}: have {sum} sompi across {} inputs, need {needed} (amount {amount} + fee {fee})", funding.len())));
    }
    Ok((funding, fee, sum))
}

fn exact_input(
    p: &Params, from: &Address, to: &Address, available: Vec<Funding>,
    point: TransactionOutpoint, amount: Option<u64>, coinbase_only: bool,
) -> Result<(Vec<(TransactionOutpoint, UtxoEntry)>, u64, u64, u64), CliError> {
    let mut matches = available.into_iter().filter(|coin| coin.outpoint == point);
    let coin = matches.next().ok_or_else(|| error("requested wallet outpoint is absent or pending spend"))?;
    if matches.next().is_some() || !coin.selectable() || (coinbase_only && !coin.entry.is_coinbase)
        || coin.amount != coin.entry.amount || coin.entry.script_public_key != pay_to_address_script(from)
        || p.max_tx_inputs == 0 {
        return Err(error("requested wallet outpoint is ambiguous or unspendable"));
    }
    let total = coin.amount;
    if let Some(amount) = amount {
        let (funding, fee, total) = select(p, from, vec![coin], amount, coinbase_only)?;
        return Ok((funding, fee, total, amount));
    }

    // The amount is fixed-width. Compute the native fee for the actual one-output script.
    let shape = Transaction::new(TX_VERSION,
        vec![TransactionInput::new(point, signature_size_only()?, MAX_TX_IN_SEQUENCE_NUM, 1)],
        vec![TransactionOutput::new(total, pay_to_address_script(to))],
        0, SUBNETWORK_ID_NATIVE, 0, vec![]);
    let fee = relay_fee_for_compute_mass(checked_masses(p, &shape)?.compute_mass);
    let amount = total.checked_sub(fee).filter(|n| *n > 0)
        .ok_or_else(|| error("requested wallet outpoint cannot cover its native send fee"))?;
    Ok((vec![(point, coin.entry)], fee, total, amount))
}

fn address(value: &str, p: &Params) -> Result<Address, CliError> {
    let result = Address::try_from(value).map_err(error)?;
    if result.prefix != p.prefix() || result.version != Version::PubKeyHashMlDsa87 {
        return Err(error("quote needs an ML-DSA-87 address on the selected network"));
    }
    Ok(result)
}

// Ephemeral fence only. A restored original must take a new sample around
// its funding review, without rewriting the quote or granting another send.
pub(crate) async fn send_publication(
    nv: &NodeView, tip: Hash64,
) -> Result<kaspa_rpc_core::market_position::PositionPublication, CliError> {
    let sample = misaka_palw_sdk::resident_job::live_publication(&nv.client, &nv.params, tip).await.map_err(error)?;
    if let Some(daa) = sample.selected_daa() {
        sample.check_again(&sample, daa, nv.virtual_daa).map_err(|e| CliError::rpc(&e, error(&e)))?;
    } else if nv.client.get_server_info().await.map_err(error)?.virtual_daa_score != nv.virtual_daa {
        return Err(error("legacy wallet clock changed during payment review"));
    }
    if nv.client.get_sink().await.map_err(error)?.sink != tip {
        return Err(error("wallet checkpoint changed during payment review"));
    }
    Ok(sample)
}

pub(super) async fn prepare(
    nv: &NodeView, from: &str, to: &str, payment: SendPayment, maximum_fee: u64, coinbase_only: bool,
) -> Result<Plan, CliError> {
    if maximum_fee == 0 { return Err(error("an explicit positive maximum fee is required")); }
    let from = address(from, &nv.params)?;
    let to = address(to, &nv.params)?;
    let session = nv.client.read_session();
    let before = nv.client.get_block_dag_info().await.map_err(error)?.sink;
    let publication = send_publication(nv, before).await?;
    let status = nv.client.get_palw_node_status().await.map_err(error)?;
    node_import_verdict(&nv.params, &status)?;
    if status.genesis_hash != nv.params.genesis.hash.to_string()
        || status.consensus_params_id != nv.params.consensus_params_id().to_string()
        || status.consensus_schedule_id != nv.params.consensus_schedule_id().to_string() {
        return Err(error("quote node and local consensus identity differ"));
    }
    let server = nv.client.get_server_info().await.map_err(error)?;
    if !server.is_synced || server.virtual_daa_score != nv.virtual_daa {
        return Err(error("node is not synced or its wallet view changed; request a fresh quote"));
    }
    let available = page_ordinary(nv, &from).await?;
    let pending = nv.client.get_mempool_entries_by_addresses(vec![from.clone()], true, false).await.map_err(error)?;
    let spent: HashSet<TransactionOutpoint> = pending.iter()
        .flat_map(|group| group.sending.iter().chain(&group.receiving))
        .flat_map(|entry| &entry.transaction.inputs)
        .map(|input| input.previous_outpoint.clone().into()).collect();
    let available = available.into_iter().filter(|u| !spent.contains(&u.outpoint)).collect();
    let (funding, fee, total, amount, exact_outpoint) = match payment {
        SendPayment::Amount(amount) => {
            let (funding, fee, total) = select(&nv.params, &from, available, amount, coinbase_only)?;
            (funding, fee, total, amount, None)
        }
        SendPayment::Outpoint { point, amount } => {
            let (funding, fee, total, amount) = exact_input(&nv.params, &from, &to, available, point, amount, coinbase_only)?;
            (funding, fee, total, amount, Some(point))
        }
    };
    let change = total.checked_sub(amount).and_then(|n| n.checked_sub(fee)).ok_or_else(|| error("send arithmetic overflow"))?;
    let script = signature_size_only()?;
    let mut outputs = vec![TransactionOutput::new(amount, pay_to_address_script(&to))];
    if change > 0 { outputs.push(TransactionOutput::new(change, pay_to_address_script(&from))); }
    let tx = Transaction::new(TX_VERSION, funding.iter().map(|(point, _)| TransactionInput::new(
        *point, script.clone(), MAX_TX_IN_SEQUENCE_NUM, 1,
    )).collect(), outputs, 0, SUBNETWORK_ID_NATIVE, 0, vec![]);
    let calculator = mass_calc(&nv.params);
    let masses = checked_masses(&nv.params, &tx)?;
    let storage = calculator.calc_contextual_masses(&PopulatedTransaction::new(
        &tx, funding.iter().map(|(_, entry)| entry.clone()).collect(),
    )).ok_or_else(|| error("native contextual send mass is not computable"))?.storage_mass;
    if script.len() > nv.params.max_signature_script_len
        || tx.outputs.iter().any(|o| o.script_public_key.script().len() > nv.params.max_script_public_key_len)
        || tx.outputs.len() > nv.params.max_tx_outputs
        || relay_fee_for_compute_mass(masses.compute_mass) > fee {
        return Err(error("send shape exceeds the native wallet quote limits"));
    }
    ordinary_locks::check(nv, Some((before, nv.virtual_daa)), funding.iter().map(|(point, _)| *point)).await?;
    if send_publication(nv, before).await? != publication
        || !nv.client.same_read_session(&session) {
        return Err(error("wallet connection or publication changed during quotation"));
    }
    let quote = Quote {
        version: 1, purpose: "ordinary-wallet-unsigned-send".into(),
        genesis: nv.params.genesis.hash,
        consensus_params_id: nv.params.consensus_params_id().to_string(),
        consensus_schedule_id: nv.params.consensus_schedule_id().to_string(),
        checkpoint: before, virtual_daa_score: nv.virtual_daa,
        from: from.to_string(), to: to.to_string(), amount_sompi: amount,
        maximum_fee_sompi: maximum_fee, coinbase_only, exact_outpoint,
        inputs: funding.iter().map(|(point, entry)| QuotedInput {
            outpoint: *point, utxo_entry: entry.clone().into(),
        }).collect(),
        fee_sompi: fee, change_sompi: change, compute_mass: masses.compute_mass,
        transient_mass: masses.transient_mass, storage_mass: storage,
        max_block_mass: nv.params.max_block_mass,
    };
    Ok(Plan { quote, funding, publication })
}

impl Quote {
    pub(super) fn view(&self) -> (Hash64, u64) {
        (self.checkpoint, self.virtual_daa_score)
    }

    pub(super) fn permitted(&self) -> bool {
        self.fee_sompi <= self.maximum_fee_sompi && self.max_block_mass > 0
            && [self.compute_mass, self.transient_mass, self.storage_mass].iter().all(|m| *m <= self.max_block_mass)
    }
    pub(super) fn require_same(&self, actual: &Self) -> CliResult {
        if self != actual || !actual.permitted() {
            return Err(error("send quote is stale, changed, or exceeds its fee/mass cap; request and review a fresh quote"));
        }
        Ok(())
    }
    pub(super) fn load(path: &Path) -> Result<Self, CliError> {
        let mut bytes = Vec::new();
        File::open(path).map_err(error)?.take(QUOTE_BYTES + 1).read_to_end(&mut bytes).map_err(error)?;
        if bytes.len() as u64 > QUOTE_BYTES { return Err(error("send quote exceeds its size bound")); }
        serde_json::from_slice(&bytes).map_err(error)
    }
    fn save(&self, path: &Path) -> CliResult {
        let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let mut file = tempfile::NamedTempFile::new_in(parent).map_err(error)?;
        serde_json::to_writer_pretty(file.as_file_mut(), self).map_err(error)?;
        file.write_all(b"\n").map_err(error)?;
        file.as_file().sync_all().map_err(error)?;
        file.persist_noclobber(path).map_err(error)?;
        #[cfg(unix)]
        File::open(parent).and_then(|dir| dir.sync_all()).map_err(error)?;
        Ok(())
    }
}

pub(super) async fn run(
    ctx: &Ctx, from: &str, to: &str, payment: SendPayment, maximum_fee: u64, coinbase_only: bool, out: &Path,
) -> CliResult {
    let nv = connect(ctx).await?;
    let result = async {
        let plan = prepare(&nv, from, to, payment, maximum_fee, coinbase_only).await?;
        plan.quote.save(out)?;
        match ctx.output {
            OutputFormat::Json => println!("{}", json!({
                "ok": true, "unsigned": true, "withinLimits": plan.quote.permitted(),
                "quote": plan.quote, "out": out,
                "privateKeysRead": 0, "signaturesCreated": 0, "transactionsSubmitted": 0,
            })),
            OutputFormat::Human => {
                println!("Unsigned quote: {} -> {}", plan.quote.from, plan.quote.to);
                println!("Amount: {} sompi; fee: {} sompi; change: {} sompi",
                    plan.quote.amount_sompi, plan.quote.fee_sompi, plan.quote.change_sompi);
                println!("Inputs: {}; within fee/mass caps: {}", plan.funding.len(), plan.quote.permitted());
                println!("Quote: {}", out.display());
            }
        }
        Ok(())
    }.await;
    let _ = nv.client.disconnect().await;
    result
}

#[cfg(test)]
mod tests;
