//! Exact-input ordinary sends keep the first native signature before any broadcast.
use super::*;
use crate::paid_submission::signing_journal::{Journal, Step, digest};

const STAGE: &str = "wallet-send";
const LIMIT: usize = 128 << 10;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Packet {
    native_transaction_hex: String,
    transaction_id: Hash64,
}

impl Packet {
    fn new(tx: &Transaction) -> Result<Self, CliError> {
        Ok(Self { native_transaction_hex: faster_hex::hex_string(&borsh::to_vec(tx).map_err(error)?), transaction_id: tx.id() })
    }

    fn transaction(&self, quote: &Quote, params: &Params) -> Result<Transaction, CliError> {
        let encoded = self.native_transaction_hex.as_bytes();
        if encoded.len() > LIMIT || !encoded.len().is_multiple_of(2) {
            return Err(error("invalid signed native transaction length"));
        }
        let mut bytes = vec![0; encoded.len() / 2];
        faster_hex::hex_decode(encoded, &mut bytes).map_err(error)?;
        let tx: Transaction = borsh::from_slice(&bytes).map_err(error)?;
        let [input] = tx.inputs.as_slice() else {
            return Err(error("signed wallet send requires one input"));
        };
        let [reviewed] = quote.inputs.as_slice() else {
            return Err(error("wallet quote requires one input"));
        };
        let payer = pay_to_address_script(&address(&quote.from, params)?);
        let mut outputs = vec![TransactionOutput::new(quote.amount_sompi, pay_to_address_script(&address(&quote.to, params)?))];
        if quote.change_sompi > 0 {
            outputs.push(TransactionOutput::new(quote.change_sompi, payer.clone()));
        }
        let utxo: UtxoEntry = reviewed.utxo_entry.clone().into();
        if !quote.permitted()
            || quote.exact_outpoint != Some(reviewed.outpoint)
            || utxo.script_public_key != payer
            || quote.amount_sompi.checked_add(quote.fee_sompi).and_then(|sum| sum.checked_add(quote.change_sompi)) != Some(utxo.amount)
            || input.previous_outpoint != reviewed.outpoint
            || input.signature_script.len() != signature_size_only()?.len()
            || input.sequence != MAX_TX_IN_SEQUENCE_NUM
            || input.sig_op_count != 1
            || tx.outputs != outputs
            || tx.subnetwork_id != SUBNETWORK_ID_NATIVE
            || tx.version != TX_VERSION
            || tx.lock_time != 0
            || tx.gas != 0
            || !tx.payload.is_empty()
            || tx.mass() != quote.storage_mass
            || !tx.id_is_current()
            || tx.id() != self.transaction_id
            || borsh::to_vec(&tx).map_err(error)? != bytes
        {
            return Err(error("signed wallet transaction differs from its original quote"));
        }
        Ok(tx)
    }
}

fn request_matches(q: &Quote, params: &Params, to: &str, payment: SendPayment, coinbase_only: bool) -> CliResult {
    let SendPayment::Outpoint { point, amount } = payment else {
        return Err(error("signed wallet journal requires one outpoint"));
    };
    if q.version != 1
        || q.purpose != "ordinary-wallet-unsigned-send"
        || q.genesis != params.genesis.hash
        || q.consensus_params_id != params.consensus_params_id().to_string()
        || q.consensus_schedule_id != params.consensus_schedule_id().to_string()
        || address(to, params)?.to_string() != q.to
        || q.exact_outpoint != Some(point)
        || q.coinbase_only != coinbase_only
        || !q.permitted()
        || !amount.map_or(q.change_sompi == 0, |amount| q.amount_sompi == amount)
    {
        return Err(error("wallet journal request differs from its original input, destination, amount or network"));
    }
    Ok(())
}

async fn restore(nv: &NodeView, q: &Quote, payment: SendPayment, tx: &Transaction) -> Result<bool, CliError> {
    let block = nv.client.get_block(q.checkpoint, false).await.map_err(error)?;
    let header = kaspa_consensus_core::header::Header::try_from(&block.header).map_err(error)?;
    if block.header.hash != q.checkpoint
        || kaspa_consensus_core::hashing::header::hash(&header) != q.checkpoint
        || !block.verbose_data.is_some_and(|v| v.hash == q.checkpoint && v.is_chain_block)
    {
        return Err(error("original wallet quote checkpoint is no longer on the selected chain"));
    }
    if let Ok(entry) = nv.client.get_mempool_entry(tx.id(), false, false).await {
        let live = Transaction::try_from(entry.transaction).map_err(error)?;
        if borsh::to_vec(&live).map_err(error)? != borsh::to_vec(tx).map_err(error)? {
            return Err(error("wallet transaction ID has different signed mempool bytes"));
        }
        return Ok(true);
    }
    let fresh = prepare(nv, &q.from, &q.to, payment, q.maximum_fee_sompi, q.coinbase_only).await?;
    // Only the observation point can advance. Every input, output, fee and limit remains pinned.
    let mut observed = fresh.quote;
    if observed.virtual_daa_score < q.virtual_daa_score {
        return Err(error("wallet view predates original quote"));
    }
    observed.checkpoint = q.checkpoint;
    observed.virtual_daa_score = q.virtual_daa_score;
    q.require_same(&observed)?;
    Ok(false)
}

pub(in crate::wallet) async fn send(
    ctx: &Ctx,
    ks: &KeySource,
    to: &str,
    payment: SendPayment,
    coinbase_only: bool,
    quote_path: &Path,
    directory: &Path,
) -> CliResult {
    let nv = connect(ctx).await?;
    let q = Quote::load(quote_path)?;
    request_matches(&q, &nv.params, to, payment, coinbase_only)?;
    let directory = std::path::absolute(directory).map_err(error)?;
    let scope = digest(&("ordinary-wallet-send-v1", q.genesis, q.exact_outpoint))?;
    let journal = Journal::open(&directory, scope)?;
    let saved = journal.inspect::<Packet>(STAGE, &q, LIMIT)?;
    let (tx, known) = if let Some(packet) = saved {
        let tx = packet.transaction(&q, &nv.params)?;
        let known = restore(&nv, &q, payment, &tx).await?;
        (tx, known)
    } else {
        let observed = prepare(&nv, &q.from, to, payment, q.maximum_fee_sompi, coinbase_only).await?;
        q.require_same(&observed.quote)?;
        let key = ks.load_key()?;
        if key.funding_address(nv.params.prefix()).to_string() != q.from {
            return Err(error("wallet quote has a different payer"));
        }
        let fresh = prepare(&nv, &q.from, to, payment, q.maximum_fee_sompi, coinbase_only).await?;
        q.require_same(&fresh.quote)?;
        let Step::Fresh(pending) = journal.begin::<Packet>(STAGE, &q, LIMIT)? else {
            return Err(error("another wallet writer completed this payment; reopen its saved journal"));
        };
        let signed = key
            .build_funded_send_tx(
                pay_to_address_script(&address(to, &nv.params)?),
                q.amount_sompi,
                &fresh.funding,
                q.fee_sompi,
                nv.params.storage_mass_parameter,
            )
            .map_err(error)?;
        let packet = Packet::new(&signed)?;
        pending.complete(&packet)?;
        let stored =
            journal.inspect::<Packet>(STAGE, &q, LIMIT)?.ok_or_else(|| error("signed wallet packet disappeared before submit"))?;
        (stored.transaction(&q, &nv.params)?, false)
    };
    if !known {
        let actual = nv
            .client
            .submit_transaction(RpcTransaction::from(&tx), false)
            .await
            .map_err(|e| CliError::new(exit::TX_REJECTED, format!("wallet send saved in {}: {e}", directory.display())))?;
        if actual != tx.id() {
            return Err(error("node returned a different wallet transaction ID"));
        }
    }
    match ctx.output {
        OutputFormat::Json => println!(
            "{}",
            json!({"ok":true,"dryRun":false,"from":q.from,"to":q.to,
            "amountSompi":q.amount_sompi,"feeSompi":q.fee_sompi,"changeSompi":q.change_sompi,
            "inputs":1,"txid":tx.id(),"alreadyInMempool":known})
        ),
        OutputFormat::Human => {
            println!("Wallet transaction {} sent {} sompi to {} (fee {} sompi)", tx.id(), q.amount_sompi, q.to, q.fee_sompi)
        }
    }
    let _ = nv.client.disconnect().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Params, Quote, Packet) {
        let p = kaspa_consensus_core::config::params::TESTNET_PARAMS.clone();
        let key = ValidatorKey::from_seed([17; 32]);
        let from = key.funding_address(p.prefix());
        let to = ValidatorKey::from_seed([19; 32]).funding_address(p.prefix());
        let point = TransactionOutpoint::new(Hash64::from_u64_word(77), 0);
        let utxo = UtxoEntry::new(416_625_000, pay_to_address_script(&from), 1, false);
        let coin = Funding { outpoint: point, entry: utxo.clone(), amount: utxo.amount, mature: true, bonded: false, reserved: false };
        let (funds, fee, _, amount) = exact_input(&p, &from, &to, vec![coin], point, None, false).unwrap();
        let tx = key.build_funded_send_tx(pay_to_address_script(&to), amount, &funds, fee, p.storage_mass_parameter).unwrap();
        let mass = checked_masses(&p, &tx).unwrap();
        let q = Quote {
            version: 1,
            purpose: "ordinary-wallet-unsigned-send".into(),
            genesis: p.genesis.hash,
            consensus_params_id: p.consensus_params_id().to_string(),
            consensus_schedule_id: p.consensus_schedule_id().to_string(),
            checkpoint: Hash64::from_u64_word(3),
            virtual_daa_score: 10,
            from: from.to_string(),
            to: to.to_string(),
            amount_sompi: amount,
            maximum_fee_sompi: fee,
            coinbase_only: false,
            exact_outpoint: Some(point),
            inputs: vec![QuotedInput { outpoint: point, utxo_entry: utxo.into() }],
            fee_sompi: fee,
            change_sompi: 0,
            compute_mass: mass.compute_mass,
            transient_mass: mass.transient_mass,
            storage_mass: tx.mass(),
            max_block_mass: p.max_block_mass,
        };
        (p, q, Packet::new(&tx).unwrap())
    }

    #[test]
    fn completed_exact_send_restores_same_bytes_and_rejects_changed_quote() {
        let (params, q, packet) = fixture();
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("signed");
        let scope = digest(&("ordinary-wallet-send-v1", q.genesis, q.exact_outpoint)).unwrap();
        let journal = Journal::open(&path, scope).unwrap();
        let Step::Fresh(intent) = journal.begin::<Packet>(STAGE, &q, LIMIT).unwrap() else { panic!("new journal") };
        assert!(journal.begin::<Packet>(STAGE, &q, LIMIT).is_err());
        intent.complete(&packet).unwrap();
        let reopened = Journal::open(&path, scope).unwrap();
        let Step::Saved(saved) = reopened.begin::<Packet>(STAGE, &q, LIMIT).unwrap() else { panic!("never sign twice") };
        let tx = saved.transaction(&q, &params).unwrap();
        assert_eq!(faster_hex::hex_string(&borsh::to_vec(&tx).unwrap()), packet.native_transaction_hex);
        let mut other = q.clone();
        other.checkpoint = Hash64::from_u64_word(4);
        assert!(reopened.begin::<Packet>(STAGE, &other, LIMIT).is_err());
        other = q.clone();
        other.to = q.from.clone();
        assert!(saved.transaction(&other, &params).is_err());
        other = q.clone();
        other.fee_sompi += 1;
        assert!(saved.transaction(&other, &params).is_err());
        let mut wrong_id = saved;
        wrong_id.transaction_id = Hash64::from_u64_word(3);
        assert!(wrong_id.transaction(&q, &params).is_err());
    }
}
