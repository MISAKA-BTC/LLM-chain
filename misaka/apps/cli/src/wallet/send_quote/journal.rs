//! Quoted and journaled ordinary sends keep the first native signature before any broadcast.
use super::*;
use crate::paid_submission::{
    grant_inventory::client_grant, manual_job::{Destination,Handoff}, signing_journal::{Journal, Step, digest,private_directory,read}, write_new_json,
};

use misaka_input_reservations::{DeliveryEvidence, PaymentDelivery, root as input_book};

const STAGE: &str = "wallet-send";
const LIMIT: usize = 512 << 10; // up to 20 native signed inputs, hex encoded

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
        if encoded.len() > LIMIT || encoded.len() % 2 != 0 { return Err(error("invalid signed native transaction length")); }
        let mut bytes = vec![0; encoded.len() / 2];
        faster_hex::hex_decode(encoded, &mut bytes).map_err(error)?;
        let tx: Transaction = borsh::from_slice(&bytes).map_err(error)?;
        if !valid_inputs(quote, params) || tx.inputs.len()!=quote.inputs.len() {
            return Err(error("wallet transaction has missing, repeated or extra inputs"));
        }
        let payer = pay_to_address_script(&address(&quote.from, params)?);
        let mut outputs = vec![TransactionOutput::new(quote.amount_sompi, pay_to_address_script(&address(&quote.to, params)?))];
        if quote.change_sompi > 0 { outputs.push(TransactionOutput::new(quote.change_sompi, payer.clone())); }
        let mut entries = Vec::with_capacity(quote.inputs.len());
        let mut total = 0u64;
        let script_len = signature_size_only()?.len();
        for (input, reviewed) in tx.inputs.iter().zip(&quote.inputs) {
            let utxo: UtxoEntry = reviewed.utxo_entry.clone().into();
            if utxo.script_public_key != payer || (quote.coinbase_only && !utxo.is_coinbase)
                || input.previous_outpoint != reviewed.outpoint || input.signature_script.len() != script_len
                || input.sequence != MAX_TX_IN_SEQUENCE_NUM || input.sig_op_count != 1 {
                return Err(error("signed wallet input differs from its original quote"));
            }
            total = total.checked_add(utxo.amount).ok_or_else(||error("retained funding overflow"))?;
            entries.push(utxo);
        }
        if !quote.permitted() || tx.outputs != outputs
            || quote.amount_sompi.checked_add(quote.fee_sompi).and_then(|sum| sum.checked_add(quote.change_sompi)) != Some(total)
            || tx.subnetwork_id != SUBNETWORK_ID_NATIVE || tx.version != TX_VERSION || tx.lock_time != 0 || tx.gas != 0
            || !tx.payload.is_empty() || tx.mass() != quote.storage_mass || !tx.id_is_current() || tx.id() != self.transaction_id
            || borsh::to_vec(&tx).map_err(error)? != bytes {
            return Err(error("signed wallet transaction differs from its original quote"));
        }
        let mut unsigned = tx.clone();
        for input in &mut unsigned.inputs { input.signature_script.clear(); }
        unsigned.finalize();
        kaspa_pq_validator_core::palw_carrier::verify_retained_funded_transaction(unsigned,entries,&tx).map_err(error)?;
        Ok(tx)
    }
}

fn valid_inputs(q: &Quote, params: &Params) -> bool {
    let mut seen = HashSet::new();
    !q.inputs.is_empty() && q.inputs.len() <= MAX_INPUTS_PER_TX.min(params.max_tx_inputs)
        && q.inputs.iter().all(|row| seen.insert(row.outpoint))
        && q.exact_outpoint.is_none_or(|point| q.inputs.len() == 1 && point == q.inputs[0].outpoint)
}

fn scope_of(q: &Quote) -> Result<Hash64, CliError> {
    if q.exact_outpoint.is_some() {
        // Existing journals must keep their original scope.
        digest(&("ordinary-wallet-send-v1", q.genesis, q.exact_outpoint))
    } else {
        digest(&("ordinary-wallet-amount-v1", q))
    }
}

// No caller-provided operation ID. Keep one durable default per payment,
// independent of the selected tip, endpoint and current coin selection.
// A distinct intentional payment can name a new journal or reviewed quote.
fn default_amount(genesis: Hash64, from: &str, to: &str, amount: u64, coinbase_only: bool) -> Result<Hash64, CliError> {
    digest(&("ordinary-wallet-default-amount-v1", genesis, from, to, amount, coinbase_only))
}

fn default_directory(scope: Hash64) -> Result<std::path::PathBuf, CliError> {
    let root = dirs::home_dir().ok_or_else(||error("missing wallet home"))?.join(".misaka-wallet-sends-v1");
    private_directory(&root)?;
    Ok(root.join(scope.to_string()))
}

fn request_matches(q: &Quote, params: &Params, to: &str, payment: SendPayment, coinbase_only: bool) -> CliResult {
    let (exact, amount) = match payment {
        SendPayment::Amount(value) => (None, Some(value)),
        SendPayment::Outpoint { point, amount } => (Some(point), amount),
    };
    if q.version != 1 || q.purpose != "ordinary-wallet-unsigned-send" || q.genesis != params.genesis.hash
        || q.consensus_params_id != params.consensus_params_id().to_string() || q.consensus_schedule_id != params.consensus_schedule_id().to_string()
        || address(to, params)?.to_string() != q.to || !valid_inputs(q, params) || q.exact_outpoint != exact || q.coinbase_only != coinbase_only
        || !q.permitted() || !amount.map_or(q.change_sompi == 0, |amount| q.amount_sompi == amount) {
        return Err(error("wallet journal request differs from its original input, destination, amount or network"));
    }
    Ok(())
}

async fn check_original_funding(nv:&NodeView, q:&Quote) -> CliResult {
    // Inspect the original UTXOs including our own local grants. Never
    // substitute a fresh set of inputs during recovery.
    let payer = address(&q.from,&nv.params)?;
    let rows = page_all(nv,&payer).await?;
    let mut points = HashSet::new();
    for input in &q.inputs {
        let expected: UtxoEntry = input.utxo_entry.clone().into();
        if !points.insert(input.outpoint) || !rows.iter().any(|r|r.outpoint == input.outpoint && r.selectable() && r.entry == expected) {
            return Err(error("original wallet input is missing, duplicated, immature or reserved"));
        }
    }
    let pending = nv.client.get_mempool_entries_by_addresses(vec![payer],true,false).await.map_err(error)?;
    if pending.iter().flat_map(|group|group.sending.iter().chain(&group.receiving))
        .flat_map(|entry|&entry.transaction.inputs).any(|i|points.contains(&TransactionOutpoint::from(i.previous_outpoint.clone())))
    {
        return Err(error("wallet input already spending; preserve the original packet"));
    }
    ordinary_locks::check_node(nv,Some(q.view()),points).await
}

// The legacy journal already retains the full original quote in its intent.
// Resume validates the scope, and inspect rechecks the typed request and the
// completed packet before any historical observation is published.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WalletIntent {
    version: u8,
    binding: Hash64,
    request: Quote,
}

fn original(directory: &Path, expected: Option<Hash64>) -> Result<(Hash64, Quote, Packet), CliError> {
    let intent = read::<WalletIntent>(&directory.join("wallet-send.intent.json"), 64 << 10)?
        .ok_or_else(||error("original wallet signing intent unavailable"))?;
    let q = intent.request;
    let scope = intent.binding;
    if intent.version != 1 || expected.is_some_and(|id|id != scope)
        || (scope_of(&q)? != scope && (q.exact_outpoint.is_some()
            || default_amount(q.genesis,&q.from,&q.to,q.amount_sompi,q.coinbase_only)? != scope)) {
        return Err(error("wallet receipt does not identify this payment"));
    }
    let packet = Journal::resume(directory,scope)?.inspect::<Packet>(STAGE,&q,LIMIT)?
        .ok_or_else(||error("missing completed wallet payment"))?;
    Ok((scope,q,packet))
}

fn stored_handoff(dir: &Path, scope: Hash64, q: &Quote, tx: &Transaction) -> Result<Option<Handoff>,CliError> {
    let Some(d) = read::<Destination>(&dir.join("destination.json"),8192)? else {
        return Ok(None);
    };
    d.require_wallet(scope, q.genesis, q.checkpoint)?;
    // A crash after packet completion but before ready.json still leaves
    // a readable original. Only a complete, matching handoff permits sending.
    for name in ["ready.json", "dispatch.json", "ack.json"] {
        if read::<serde_json::Value>(&dir.join(name),8192)?.is_some() {
            return Handoff::wallet(dir,d,digest(q)?,tx).map(Some);
        }
    }
    Ok(None)
}

fn state(handoff: &Option<Handoff>) -> Result<&'static str,CliError> {
    match handoff {
        Some(h) => h.state(),
        None => Ok("signed-no-dispatch-evidence"),
    }
}

fn evidence(scope: Hash64, q: &Quote, tx: &Transaction) -> Option<DeliveryEvidence> {
    PaymentDelivery::new(q.genesis, scope, tx).ok()?.evidence(&input_book().ok()?).ok()
}

fn submission(local: &'static str, proof: Option<DeliveryEvidence>, held: Option<bool>) -> &'static str {
    match (local, proof, held) {
        ("rpc-acknowledged" | "dispatch-outcome-unknown", _, _) => local,
        (_, Some(DeliveryEvidence::Consumed), _) => "dispatch-outcome-unknown",
        ("signed-not-dispatched", Some(DeliveryEvidence::Prepared), Some(true)) => local,
        _ => "signed-no-dispatch-evidence",
    }
}

async fn observe(nv: &NodeView, dir: &Path, scope: Hash64, q: &Quote, tx: &Transaction, remember: bool) -> CliResult {
    let session = nv.client.read_session();
    let local = state(&stored_handoff(dir,scope,q,tx)?)?;
    let destination = read::<Destination>(&dir.join("destination.json"),8192)?;
    let binding = digest(q)?;
    let verify = || crate::paid_submission::grant_inventory::client_held(
        q.genesis,dir,STAGE,scope,binding,q.inputs.iter().map(|row|row.outpoint),
    ).ok().map(|_| true);
    let held = verify();
    let proof = evidence(scope,q,tx);
    let status = submission(local,proof,held);
    let dispatch_evidence = match proof {
        Some(DeliveryEvidence::Prepared) => "prepared",
        Some(DeliveryEvidence::Consumed) => "consumed",
        Some(DeliveryEvidence::Missing) => "missing",
        None => "unavailable",
    };
    let endpoint = nv.client.url().filter(|s| !s.is_empty()).ok_or_else(||error("missing wallet receipt endpoint"))?;
    let observer = digest(&("service-wrpc-v1",endpoint))?;
    let report = json!({"kind":"wallet-payment-receipt","readOnly":true,"submission":status,"operationId":scope,
        "network":nv.params.net.to_string(),"genesis":q.genesis,"originalParent":q.checkpoint,
        "dispatchEvidence":dispatch_evidence,
        "resumeCondition":(match status {
            "signed-no-dispatch-evidence" => "restoreOriginalReservationAndDispatchEvidence",
            "dispatch-outcome-unknown" => "awaitSelectedOriginalWithoutResending",
            _ => "recheckOriginalAndSelectedHistory",
        }),
        "inputReservationVerified":held,"originalEndpointMatches":destination.as_ref().map(|d|d.endpoint_digest()==observer),
        "destinationDigest":destination.as_ref().map(Destination::endpoint_digest),
        "from":q.from,"to":q.to,"txid":tx.id(),"defaultAmount":scope!=scope_of(q)?,
        "amountSompi":q.amount_sompi.to_string(),"feeSompi":q.fee_sompi.to_string(),
        "changeSompi":q.change_sompi.to_string(),"resendAuthorized":false});
    crate::palw_position::service_acceptance(nv,dir,scope,binding,q.checkpoint,tx,report,remember,|| {
        let (_,retained,packet) = original(dir,Some(scope))?;
        if verify() != held || &retained != q || packet.native_transaction_hex != Packet::new(tx)?.native_transaction_hex
            || packet.transaction_id != tx.id() || state(&stored_handoff(dir,scope,q,tx)?)? != local
            || evidence(scope,q,tx) != proof
            || read::<Destination>(&dir.join("destination.json"),8192)? != destination
            || !nv.client.same_read_session(&session) {
            return Err(error("wallet session, packet or dispatch changed during receipt review"));
        }
        Ok(())
    }).await
}

pub(crate) async fn payment_receipt(ctx: &Ctx, dir: Option<&Path>, id: Option<Hash64>, remember: bool) -> CliResult {
    let dir = match (dir,id) {
        (Some(path),None) => std::path::absolute(path).map_err(error)?,
        (None,Some(scope)) => dirs::home_dir().ok_or_else(||error("missing wallet home"))?
            .join(".misaka-wallet-sends-v1").join(scope.to_string()),
        _ => return Err(error("specify the original signing journal or its default operation ID")),
    };
    let (scope,q,packet) = original(&dir,id)?;
    let nv = connect(ctx).await?;
    let payment = match q.exact_outpoint {
        Some(point) => SendPayment::Outpoint {point,amount:Some(q.amount_sompi)},
        None => SendPayment::Amount(q.amount_sompi),
    };
    request_matches(&q,&nv.params,&q.to,payment,q.coinbase_only)?;
    let tx = packet.transaction(&q,&nv.params)?;
    observe(&nv,&dir,scope,&q,&tx,remember).await
}

pub(in crate::wallet) async fn send(
    ctx: &Ctx, ks: &KeySource, to: &str, payment: SendPayment, coinbase_only: bool, quote_path: Option<&Path>, directory: Option<&Path>,
) -> CliResult {
    let nv = connect(ctx).await?;
    let session = nv.client.read_session();
    let mut loaded = None;
    let using_default = directory.is_none();
    let mut directory = directory.map(std::path::absolute).transpose().map_err(error)?;
    let mut implicit = None;
    if directory.is_none() && quote_path.is_none() {
        let SendPayment::Amount(amount) = payment else { return Err(error("exact input requires its reviewed quote")); };
        let recipient = address(to, &nv.params)?.to_string();
        let key = ks.load_key()?;
        let payer = key.funding_address(nv.params.prefix()).to_string();
        let id = default_amount(nv.params.genesis.hash, &payer, &recipient, amount, coinbase_only)?;
        directory = Some(default_directory(id)?);
        implicit = Some(id);
        loaded = Some(key);
    }
    let q = if let Some(path) = quote_path {
        Quote::load(path)?
    } else {
        let dir = directory.as_deref().ok_or_else(||error("unquoted amount needs a distinct signing journal"))?;
        private_directory(dir)?;
        let path = dir.join("amount-request.json");
        if let Some(q) = read::<Quote>(&path, QUOTE_BYTES as usize)? {
            q
        } else {
            if !matches!(payment, SendPayment::Amount(_)) || std::fs::read_dir(dir).map_err(error)?.next().is_some() {
                return Err(error("restore the original wallet request before resuming"));
            }
            let key = match loaded.take() { Some(key) => key, None => ks.load_key()? };
            let from = key.funding_address(nv.params.prefix()).to_string();
            let mut q = prepare(&nv,&from,to,payment,u64::MAX,coinbase_only).await?.quote;
            q.maximum_fee_sompi = q.fee_sompi;
            // Establish the durable scope before adding the first request.
            // A crash between these writes leaves a hold, never a fresh request.
            Journal::open(dir, implicit.unwrap_or(scope_of(&q)?))?;
            write_new_json(&path,&q)?;
            loaded = Some(key);
            q
        }
    };
    request_matches(&q, &nv.params, to, payment, coinbase_only)?;
    if let Some(id) = implicit {
        if default_amount(q.genesis, &q.from, &q.to, q.amount_sompi, q.coinbase_only)? != id {
            return Err(error("retained payment belongs to a different payer or request"));
        }
    }
    let scope = implicit.unwrap_or(scope_of(&q)?);
    let directory = match directory {
        Some(dir) => dir,
        None => default_directory(scope)?,
    };
    let journal = Journal::open(&directory, scope)?;
    if using_default {
        eprintln!("Wallet payment operation {scope}. Check it with wallet payment-receipt --operation-id {scope} on the same network.");
    }
    let saved = journal.inspect::<Packet>(STAGE, &q, LIMIT)?;
    let points = || q.inputs.iter().map(|row| row.outpoint);
    let binding = digest(&q)?;
    let target = directory.join("destination.json");
    let (tx,handoff) = if let Some(packet) = saved {
        let tx = packet.transaction(&q, &nv.params)?;
        let handoff = stored_handoff(&directory,scope,&q,&tx)?;
        let held = crate::paid_submission::grant_inventory::client_held(
            q.genesis,&directory,STAGE,scope,binding,points(),
        ).ok().map(|_| true);
        if submission(state(&handoff)?,evidence(scope,&q,&tx),held) != "signed-not-dispatched" {
            return observe(&nv,&directory,scope,&q,&tx,true).await;
        }
        (tx,handoff.ok_or_else(||error("missing original payment destination"))?)
    } else {
        let observed = prepare(&nv, &q.from, to, payment, q.maximum_fee_sompi, coinbase_only).await?;
        q.require_same(&observed.quote)?;
        let key = match loaded { Some(key) => key, None => ks.load_key()? };
        if key.funding_address(nv.params.prefix()).to_string() != q.from { return Err(error("wallet quote has a different payer")); }
        let fresh = prepare(&nv, &q.from, to, payment, q.maximum_fee_sompi, coinbase_only).await?;
        q.require_same(&fresh.quote)?;
        let destination = Destination::capture(&nv,&session,"ordinary-wallet-send-v1",scope,q.checkpoint,None).await?;
        if observed.publication != fresh.publication || send_publication(&nv, q.checkpoint).await? != fresh.publication
            || !nv.client.same_read_session(&session)
        {
            return Err(error("wallet publication or connection changed before signing"));
        }
        PaymentDelivery::check_new(&input_book().map_err(error)?, q.genesis, scope).map_err(error)?;
        let _writer = nv.writer()?;
        let Step::Fresh(pending) = journal.begin::<Packet>(STAGE, &q, LIMIT)? else {
            return Err(error("another wallet writer completed this payment; reopen its saved journal"));
        };
        write_new_json(&target,&destination)?;
        client_grant(q.genesis,&directory,STAGE,scope,binding,points(),false)?;
        let signed = key.build_funded_send_tx(pay_to_address_script(&address(to, &nv.params)?), q.amount_sompi,
            &fresh.funding, q.fee_sompi, nv.params.storage_mass_parameter).map_err(error)?;
        let packet = Packet::new(&signed)?;
        pending.complete(&packet)?;
        let stored = journal.inspect::<Packet>(STAGE, &q, LIMIT)?.ok_or_else(|| error("signed wallet packet disappeared before submit"))?;
        let tx = stored.transaction(&q,&nv.params)?;
        let handoff = Handoff::wallet(&directory,destination,binding,&tx)?;
        PaymentDelivery::new(q.genesis, scope, &tx).map_err(error)?
            .record_original(&input_book().map_err(error)?).map_err(error)?;
        handoff.ready()?;
        (tx,handoff)
    };
    let publication = send_publication(&nv, q.checkpoint).await?;
    check_original_funding(&nv,&q).await?;
    client_grant(q.genesis,&directory,STAGE,scope,binding,points(),true)?;
    handoff.wallet_send(&nv,&session,&tx,&publication, || {
        let (_, retained, packet) = original(&directory,Some(scope))?;
        if retained != q || packet.transaction_id != tx.id()
            || packet.native_transaction_hex != Packet::new(&tx)?.native_transaction_hex
            || handoff.state()? != "signed-not-dispatched" || !nv.client.same_read_session(&session)
        {
            return Err(error("payment, dispatch or session changed during preflight"));
        }
        crate::paid_submission::grant_inventory::client_held(q.genesis,&directory,STAGE,scope,binding,points())?;
        PaymentDelivery::new(q.genesis, scope, &tx).map_err(error)?
            .consume(&input_book().map_err(error)?).map_err(error)
    }).await?;
    match ctx.output {
        OutputFormat::Json => println!("{}", json!({"ok":true,"dryRun":false,"from":q.from,"to":q.to,
            "amountSompi":q.amount_sompi,"feeSompi":q.fee_sompi,"changeSompi":q.change_sompi,
            "inputs":tx.inputs.len(),"txid":tx.id(),"operationId":scope,"defaultAmount":implicit.is_some(),"alreadyInMempool":false,"submission":"rpc-acknowledged","selectedAcceptance":null})),
        OutputFormat::Human => println!("RPC acknowledged {} for {} sompi to {} (fee {} sompi). Selected acceptance is pending.", tx.id(), q.amount_sompi, q.to, q.fee_sompi),
    }
    let _ = nv.client.disconnect().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_snapshot_requires_independent_preparation_and_an_intact_input_grant() {
        let local = "signed-not-dispatched";
        let held = Some(true);
        let ready = Some(DeliveryEvidence::Prepared);
        let consumed = Some(DeliveryEvidence::Consumed);
        assert_eq!(submission(local, ready, held), local);
        for proof in [Some(DeliveryEvidence::Missing), None] {
            assert_eq!(submission(local, proof, held), "signed-no-dispatch-evidence");
        }
        assert_eq!(submission(local, ready, None), "signed-no-dispatch-evidence");
        assert_eq!(submission(local, consumed, held), "dispatch-outcome-unknown");
        assert_eq!(submission("signed-no-dispatch-evidence", consumed, None), "dispatch-outcome-unknown");
        assert_eq!(submission("rpc-acknowledged", None, None), "rpc-acknowledged");
    }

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
        let q = Quote { version: 1, purpose: "ordinary-wallet-unsigned-send".into(), genesis: p.genesis.hash,
            consensus_params_id: p.consensus_params_id().to_string(), consensus_schedule_id: p.consensus_schedule_id().to_string(),
            checkpoint: Hash64::from_u64_word(3), virtual_daa_score: 10, from: from.to_string(), to: to.to_string(),
            amount_sompi: amount, maximum_fee_sompi: fee, coinbase_only: false, exact_outpoint: Some(point),
            inputs: vec![QuotedInput {outpoint:point, utxo_entry:utxo.into()}], fee_sompi: fee, change_sompi:0,
            compute_mass:mass.compute_mass, transient_mass:mass.transient_mass, storage_mass:tx.mass(), max_block_mass:p.max_block_mass };
        (p, q, Packet::new(&tx).unwrap())
    }

    #[test]
    fn default_amount_reuses_identity_across_reselection_but_separates_payers() {
        let (params, mut q, _) = fixture();
        q.exact_outpoint = None;
        let id = |q: &Quote| default_amount(q.genesis, &q.from, &q.to, q.amount_sompi, q.coinbase_only).unwrap();
        let original = id(&q);
        q.checkpoint = Hash64::from_u64_word(123);
        q.inputs[0].outpoint.index += 1;
        assert_eq!(id(&q), original);
        assert_ne!(scope_of(&q).unwrap(), original);
        q.from = ValidatorKey::from_seed([22;32]).funding_address(params.prefix()).to_string();
        assert_ne!(id(&q), original);
    }

    #[test]
    fn amount_journal_binds_all_inputs_in_order_and_preserves_exact_scope() {
        let (p, mut q, _) = fixture();
        assert_eq!(scope_of(&q).unwrap(), digest(&("ordinary-wallet-send-v1",q.genesis,q.exact_outpoint)).unwrap());
        let key = ValidatorKey::from_seed([17;32]);
        let payer = key.funding_address(p.prefix());
        let mut second = q.inputs[0].clone();
        second.outpoint.index = 1;
        q.inputs.push(second);
        assert!(!valid_inputs(&q, &p));
        q.exact_outpoint = None;
        q.fee_sompi = estimate_send_fee(&p, &pay_to_address_script(&payer), 2).unwrap();
        q.maximum_fee_sompi = q.fee_sompi;
        q.amount_sompi = 600_000_000;
        q.change_sompi = 833_250_000 - q.fee_sompi - q.amount_sompi;
        let funds:Vec<(TransactionOutpoint,UtxoEntry)> = q.inputs.iter()
            .map(|r| (r.outpoint, r.utxo_entry.clone().into())).collect();
        let tx = key.build_funded_send_tx(pay_to_address_script(&address(&q.to,&p).unwrap()),
            q.amount_sompi,&funds,q.fee_sompi,p.storage_mass_parameter).unwrap();
        q.storage_mass = tx.mass();
        let mass = checked_masses(&p,&tx).unwrap();
        q.compute_mass = mass.compute_mass;
        q.transient_mass = mass.transient_mass;
        let packet=Packet::new(&tx).unwrap();
        let scope=scope_of(&q).unwrap();
        request_matches(&q,&p,&q.to,SendPayment::Amount(q.amount_sompi),false).unwrap();
        assert_eq!(packet.transaction(&q,&p).unwrap().id(),tx.id());
        q.inputs.swap(0,1);
        assert_ne!(scope_of(&q).unwrap(),scope);
        assert!(packet.transaction(&q,&p).is_err());
        q.inputs[1]=q.inputs[0].clone();
        assert!(!valid_inputs(&q,&p));
        q.inputs.clear();
        assert!(!valid_inputs(&q,&p));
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
        assert!(original(&path,Some(Hash64::default())).is_err());
        let (_, retained, original_packet) = original(&path,Some(scope)).unwrap();
        assert_eq!(retained,q);
        assert_eq!(original_packet.transaction_id,packet.transaction_id);
        assert_eq!(state(&None).unwrap(),"signed-no-dispatch-evidence");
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
