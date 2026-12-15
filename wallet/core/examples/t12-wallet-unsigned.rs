use kaspa_addresses::Address;
use kaspa_consensus_client::{TransactionOutpoint, UtxoEntry, UtxoEntryReference};
use kaspa_consensus_core::network::{NetworkId, NetworkType};
use kaspa_txscript::pay_to_address_script_pq;
use kaspa_wallet_core::error::Error;
use kaspa_wallet_core::tx::{Fees, Generator, GeneratorSettings, MAXIMUM_STANDARD_TRANSACTION_MASS, PaymentOutputs};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{env, fs::File, io, sync::Arc};

#[derive(Deserialize)]
struct Fixture {
    rows: Vec<Row>,
}

#[derive(Deserialize)]
struct Row {
    machine: Vec<Value>,
}

#[derive(Deserialize)]
struct Balance {
    address: String,
    recent: Vec<RecentUtxo>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecentUtxo {
    mature: bool,
    bonded: bool,
    reserved: bool,
    outpoint: String,
    sompi: u64,
    block_daa_score: u64,
    coinbase: bool,
}

#[derive(Serialize)]
struct UnsignedTransaction {
    id: String,
    fees: String,
    mass: String,
    change: String,
    input: String,
    output: String,
}

fn generate(balance: Balance) -> Result<Option<Vec<UnsignedTransaction>>, &'static str> {
    let mut spendable = balance.recent.into_iter().filter(|entry| entry.mature && !entry.bonded && !entry.reserved).peekable();
    if spendable.peek().is_none() {
        return Ok(None);
    }

    let address = Address::try_from(balance.address.as_str()).map_err(|_| "invalid balance address")?;
    let script_public_key = pay_to_address_script_pq(&address).map_err(|_| "balance address has no PQ payment script")?;
    let utxos = spendable
        .map(|entry| {
            let (txid, index) = entry.outpoint.split_once(':').ok_or("invalid UTXO outpoint")?;
            let txid = txid.parse().map_err(|_| "invalid UTXO transaction ID")?;
            let index = index.parse().map_err(|_| "invalid UTXO output index")?;
            Ok(UtxoEntryReference {
                utxo: Arc::new(UtxoEntry {
                    address: Some(address.clone()),
                    outpoint: TransactionOutpoint::new(txid, index),
                    amount: entry.sompi,
                    script_public_key: script_public_key.clone(),
                    block_daa_score: entry.block_daa_score,
                    is_coinbase: entry.coinbase,
                }),
            })
        })
        .collect::<Result<Vec<_>, &'static str>>()?;
    let generator_for = |amount: u64| {
        let settings = GeneratorSettings::try_new_with_iterator(
            NetworkId::with_suffix(NetworkType::Testnet, 12),
            Box::new(utxos.clone().into_iter()),
            None,
            address.clone(),
            1,
            1,
            PaymentOutputs::from((&address, amount)).into(),
            None,
            Fees::SenderPays(0),
            None,
            None,
        )?;
        Generator::try_new(settings, None, None)
    };
    // Original r3 amount. Preserve the verified PQ storage limit.
    match generator_for(1_000_000).map_err(|_| "invalid negative control")?.generate_transaction() {
        Err(Error::StorageMassExceedsMaximumTransactionMass { storage_mass })
            if storage_mass > MAXIMUM_STANDARD_TRANSACTION_MASS && storage_mass != u64::MAX =>
        {
            eprintln!("original 1000000 sompi storage mass {storage_mass} exceeds {MAXIMUM_STANDARD_TRANSACTION_MASS}");
        }
        _ => return Err("expected the original output to exceed standard storage mass"),
    }
    let generator = generator_for(100_000_000).map_err(|_| "could not create unsigned transaction generator")?;
    let mut transactions = Vec::new();
    while let Some(pending) = generator.generate_transaction().map_err(|_| "could not generate unsigned transaction")? {
        let transaction = pending.transaction();
        if pending.minimum_signatures() != 1 || transaction.inputs.iter().any(|input| input.sig_op_count != 1) {
            return Err("unexpected signature requirements");
        }
        if transaction.inputs.is_empty() || transaction.inputs.iter().any(|input| !input.signature_script.is_empty()) {
            return Err("expected a transaction with unsigned inputs");
        }
        transactions.push(UnsignedTransaction {
            id: pending.id().to_string(),
            fees: pending.fees().to_string(),
            mass: pending.mass().to_string(),
            change: pending.change_value().to_string(),
            input: pending.aggregate_input_value().to_string(),
            output: pending.aggregate_output_value().to_string(),
        });
    }

    if transactions.is_empty() {
        return Err("generator produced no transactions for a funded row");
    }
    Ok(Some(transactions))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let path = args.next().ok_or("usage: t12-wallet-unsigned FIXTURE.json")?;
    if args.next().is_some() {
        return Err("usage: t12-wallet-unsigned FIXTURE.json".into());
    }
    let file = File::open(path)?;
    let fixture: Fixture = serde_json::from_reader(io::BufReader::new(file)).map_err(|_| "invalid fixture JSON")?;
    let mut output = Vec::new();
    for (index, row) in fixture.rows.into_iter().enumerate() {
        let balance = row.machine.into_iter().nth(2).ok_or_else(|| format!("row {index} is missing machine balance"))?;
        let balance = serde_json::from_value(balance).map_err(|_| format!("row {index} contains an invalid machine balance"))?;
        if let Some(transactions) = generate(balance).map_err(|err| format!("row {index}: {err}"))? {
            output.push(transactions);
        }
    }
    serde_json::to_writer(io::stdout().lock(), &output)?;
    Ok(())
}
