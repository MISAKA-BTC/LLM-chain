//! Isolated paid P2. No key material, signing, submission or receiver side effects.
use crate::{CliError, CliResult, exit, node::Ctx, paid_submission, wallet};
use clap::{Args, Subcommand};
use kaspa_addresses::{Address, Version};
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    constants::{MAX_SOMPI, MAX_TX_IN_SEQUENCE_NUM, TX_VERSION},
    hashing::sighash_type::SIG_HASH_ALL,
    market_external_v1::{LOCK_TAG, LockPolicy, Request},
    mass::MassCalculator,
    palw_mode_v2::PALW_MIRRORED_STANDARD_TX_MASS,
    palw_state_v2::{PalwBondKeyV2, PalwChainStateV2},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{PopulatedTransaction, Transaction, TransactionInput, TransactionOutpoint, TransactionOutput, UtxoEntry},
};
use kaspa_pq_validator_core::relay_fee_for_compute_mass;
use kaspa_rpc_core::{RpcTransaction, RpcUtxoEntry, api::rpc::RpcApi};
use kaspa_txscript::{MLDSA87_PK_LEN, MLDSA87_SIG_LEN, pay_to_address_script, script_builder::ScriptBuilder};
use serde_json::{Value, json};
use std::{io::Write, path::PathBuf};

fn error(reason: impl ToString) -> CliError {
    CliError::new(exit::GENERIC, reason.to_string())
}

#[derive(Subcommand, Debug)]
pub(crate) enum Command {
    /// Write an unsigned two-input transaction with the UTXOs and fee quote.
    Prepare {
        #[command(flatten)]
        terms: Terms,
        #[arg(long)]
        out: PathBuf,
    },
    /// Reconstruct the entire packet from independent terms and the current wallet.
    Inspect {
        #[command(flatten)]
        terms: Terms,
        #[arg(long)]
        input: PathBuf,
    },
    /// Query the active policy and optionally a reservation. This cannot establish fulfillment.
    Status {
        #[arg(long)]
        request: Option<Hash64>,
        /// Independently known principal txid:index for this reservation.
        #[arg(long, requires = "request")]
        source: Option<String>,
    },
}

#[derive(Args, Debug)]
pub(crate) struct Terms {
    /// Independently reviewed external lock policy ID.
    #[arg(long)]
    policy: Hash64,
    /// Native owner and fee payer (ML-DSA-87 P2PKH payload).
    #[arg(long)]
    owner: Hash64,
    /// Dedicated source txid:index. The entire output will be locked.
    #[arg(long)]
    source: String,
    /// Distinct txid:index funding only the fee.
    #[arg(long)]
    fee_input: String,
    #[arg(long)]
    amount_sompi: u64,
    #[arg(long)]
    maximum_fee_sompi: u64,
    #[arg(long)]
    nonce: u64,
}

impl Terms {
    fn points(&self) -> Result<[TransactionOutpoint; 2], CliError> {
        let points = [crate::bond::parse_outpoint(&self.source)?, crate::bond::parse_outpoint(&self.fee_input)?];
        if points[0] == points[1] || points.iter().any(|p| p.transaction_id == Hash64::default()) {
            return Err(error("the lock and fee must spend distinct nonempty outputs"));
        }
        Ok(points)
    }

    fn payer(&self, params: &Params) -> Address {
        Address::new(params.prefix(), Version::PubKeyHashMlDsa87, &self.owner.as_bytes())
    }
}

fn active(params: &Params, daa: u64) -> Result<LockPolicy, CliError> {
    let policy = params.market_lock_policy_at(daa).ok_or_else(|| error("external locks are inactive at the selected point"))?;
    let profile = params.isolated_gc2_profile_at(daa).ok_or_else(|| error("isolated P2 profile required"))?;
    let manifest = profile.manifest();
    if !params.is_paid_devnet()
        || !policy.valid()
        || daa < policy.activation_daa
        || manifest.version != 2
        || policy.genesis != params.genesis.hash
        || (policy.network, policy.genesis) != (manifest.network, manifest.genesis)
        || params
            .palw_tx_profile_at(daa)
            .is_none_or(|p| p.base_id() != policy.tx_profile || p.id() != policy.profile_id() || p.external_lock != Some(policy))
    {
        return Err(error("external lock policy differs from the isolated P2 and EXEC_TX configuration"));
    }
    Ok(policy)
}

fn quote(params: &Params, policy: LockPolicy, terms: &Terms, entries: [UtxoEntry; 2]) -> Result<(Request, Value), CliError> {
    let points = terms.points()?;
    let payer = pay_to_address_script(&terms.payer(params));
    let amount = terms.amount_sompi;
    if policy.id() != terms.policy
        || amount == 0
        || amount > policy.max_amount
        || amount != entries[0].amount
        || terms.owner == policy.escrow
        || entries.iter().any(|utxo| utxo.script_public_key != payer)
        || amount.checked_add(entries[1].amount).is_none_or(|n| n > MAX_SOMPI)
    {
        return Err(error("external lock policy, owner, full source amount or fee payer mismatch"));
    }
    let request = Request {
        network: policy.network,
        genesis: policy.genesis,
        owner: terms.owner,
        asset: policy.asset,
        amount: amount.into(),
        destination: policy.destination,
        nonce: terms.nonce,
        source: Request::source_id(&points[0]),
        policy: policy.id(),
    };
    let payload = request.payload().map_err(error)?;
    // Price the exact signed shape. Only empty input scripts are written to the packet.
    let mut signature = vec![0; MLDSA87_SIG_LEN + 1];
    signature[MLDSA87_SIG_LEN] = SIG_HASH_ALL.to_u8();
    let script = ScriptBuilder::new().add_data(&signature).map_err(error)?.add_data(&vec![0; MLDSA87_PK_LEN]).map_err(error)?.drain();
    let calculator = MassCalculator::new_with_consensus_params(params);
    let shape = |change: u64| {
        let inputs = points.iter().map(|p| TransactionInput::new(*p, script.clone(), MAX_TX_IN_SEQUENCE_NUM, 1)).collect();
        let mut outputs = vec![TransactionOutput::new(amount, policy.escrow_script())];
        if change > 0 {
            outputs.push(TransactionOutput::new(change, payer.clone()));
        }
        Transaction::new(TX_VERSION, inputs, outputs, 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload.clone())
    };
    let room = entries[1].amount;
    let fee = relay_fee_for_compute_mass(calculator.calc_non_contextual_masses(&shape(1)).compute_mass).min(room);
    let change = room - fee;
    let mut tx = shape(change);
    let mass = calculator.calc_non_contextual_masses(&tx);
    if fee == 0 || fee > terms.maximum_fee_sompi || fee < relay_fee_for_compute_mass(mass.compute_mass) {
        return Err(error("independent fee input or approved fee cap cannot cover the ML-DSA-87 carrier"));
    }
    let storage = calculator
        .calc_contextual_masses(&PopulatedTransaction::new(&tx, entries.to_vec()))
        .ok_or_else(|| error("external lock storage mass unavailable"))?
        .storage_mass;
    if params.max_tx_inputs < 2
        || tx.outputs.len() > params.max_tx_outputs
        || script.len() > params.max_signature_script_len
        || tx.outputs.iter().any(|o| o.script_public_key.script().len() > params.max_script_public_key_len)
        || mass.max().max(storage) > params.max_block_mass.min(PALW_MIRRORED_STANDARD_TX_MASS)
    {
        return Err(error("external lock exceeds transaction or block limits"));
    }
    tx.set_mass(storage);
    for input in &mut tx.inputs {
        input.signature_script.clear();
    }
    tx.finalize();
    if policy.inspect(&PopulatedTransaction::new(&tx, entries.to_vec())).map_err(error)? != request {
        return Err(error("consensus decoded a different lock request"));
    }
    Ok((
        request,
        json!({"version":1,"protection":"pending","signatureAuthorized":false,"purpose":"isolated-market-lock-unsigned","policy":policy,"policyId":policy.id(),"profileId":policy.profile_id(),
        "requestId":request.id().map_err(error)?,"sourceId":request.source,"owner":request.owner,"nonce":request.nonce,
        "amountSompi":amount,"feeSompi":fee,"maximumFeeSompi":terms.maximum_fee_sompi,"changeSompi":change,
        "computeMass":mass.compute_mass,"transientMass":mass.transient_mass,"storageMass":storage,
        "signatureHashType":SIG_HASH_ALL.to_u8(),"transaction":RpcTransaction::from(&tx),
        "utxoEntries":entries.map(RpcUtxoEntry::from)}),
    ))
}

fn reserved(state: &PalwChainStateV2, points: &[TransactionOutpoint; 2]) -> Result<bool, CliError> {
    let mut held = state.gc2_native_locked_fee_outpoints().map_err(error)?;
    held.extend(state.fast_job_locked_fee_outpoints().map_err(error)?);
    held.extend(state.tb1_edge_locked_fee_outpoints().map_err(error)?);
    held.extend(state.minimal_review_fee_locked_outpoints().map_err(error)?);
    Ok(points.iter().any(|p| state.bond(&PalwBondKeyV2(*p)).is_some() || state.qf1_supplier_input_reserved(*p) || held.contains(p)))
}

fn conflicts(tx: &RpcTransaction, points: &[TransactionOutpoint; 2], terms: &Terms) -> bool {
    if tx.inputs.iter().any(|i| points.contains(&i.previous_outpoint.clone().into())) {
        return true;
    }
    tx.payload
        .strip_prefix(LOCK_TAG)
        .and_then(|bytes| borsh::from_slice::<Request>(bytes).ok())
        .is_some_and(|r| r.policy == terms.policy && r.owner == terms.owner && r.nonce == terms.nonce)
}

async fn prepare(
    node: &wallet::NodeView,
    tip: Hash64,
    state: &PalwChainStateV2,
    policy: LockPolicy,
    terms: &Terms,
) -> Result<Value, CliError> {
    let points = terms.points()?;
    if reserved(state, &points)? {
        return Err(error("external lock input held by another duty"));
    }
    let payer = terms.payer(&node.params);
    let coins = wallet::page_all(node, &payer).await?;
    let lookup = |p: TransactionOutpoint| {
        coins
            .iter()
            .find(|u| u.outpoint == p && u.selectable() && u.entry.amount == u.amount)
            .map(|u| u.entry.clone())
            .ok_or_else(|| error(format!("missing or unspendable output {p}")))
    };
    let entries = [lookup(points[0])?, lookup(points[1])?];
    let (request, packet) = quote(&node.params, policy, terms, entries)?;
    if !state.external_lock_available(&policy, &request).map_err(error)? {
        return Err(error("request, source, owner nonce or external lock capacity unavailable"));
    }
    // The authenticated carriage commits the parent's post-state. Also
    // check the selected child for an intervening nonce or outpoint use.
    let child = misaka_cli::paid_hex64::fetch_authenticated_body(&node.client, tip).await.map_err(error)?;
    if active(&node.params, child.header.daa_score)? != policy
        || child.transactions.iter().any(|tx| conflicts(&RpcTransaction::from(tx), &points, terms))
    {
        return Err(error("selected child changed or conflicts with the lock"));
    }
    let pending = node.client.get_mempool_entries_by_addresses(vec![payer], true, false).await.map_err(error)?;
    if pending.iter().flat_map(|group| group.sending.iter().chain(&group.receiving)).any(|e| conflicts(&e.transaction, &points, terms))
    {
        return Err(error("pending transaction conflicts with an input or owner nonce"));
    }
    wallet::ordinary_locks::check(node, None, points).await?;
    Ok(packet)
}

fn check_reservation(
    row: kaspa_consensus_core::market_external_v1::LockRow,
    policy: LockPolicy,
    id: Hash64,
    source: Option<TransactionOutpoint>,
    parent_daa: u64,
) -> CliResult {
    if row.request.id().map_err(error)? != id
        || !policy.matches(&row.request)
        || row.daa < policy.activation_daa
        || row.daa > parent_daa
        || [row.block, row.source_tx, row.intent_tx].contains(&Hash64::default())
        || source.is_some_and(|p| p.transaction_id != row.source_tx || Request::source_id(&p) != row.request.source)
    {
        return Err(error("selected reservation differs from the requested lock, original output or policy"));
    }
    Ok(())
}

fn status(state: &PalwChainStateV2, policy: LockPolicy, request: Option<Hash64>, source: Option<&str>) -> Result<Value, CliError> {
    let mut result = json!({"policy":policy,"policyId":policy.id(),"profileId":policy.profile_id(),"requestId":request});
    let source = source.map(crate::bond::parse_outpoint).transpose()?;
    if let Some(id) = request {
        let Some(row) = state.external_lock(id).map_err(error)? else {
            result["reservation"] = json!("absentAtParent");
            return Ok(result);
        };
        let r = row.request;
        check_reservation(row, policy, id, source, state.last_point().ok_or_else(|| error("missing parent DAA"))?.daa_score)?;
        result["reservation"] = json!({"block":row.block,"daa":row.daa,"sourceTransaction":row.source_tx,"intentTransaction":row.intent_tx,
            "sourceId":r.source,"sourceIndexChecked":source.map(|p|p.index),"owner":r.owner,"nonce":r.nonce,
            "asset":r.asset,"destination":r.destination,"amountSompi":r.amount.to_string()});
    }
    Ok(result)
}

fn verify(input: &[u8], packet: &Value) -> CliResult {
    // Require the precise canonical file. This also rejects duplicate JSON keys,
    // unknown metadata, added signatures, and conflicting representations.
    if input != serde_json::to_vec(packet).map_err(error)? {
        return Err(error("unsigned lock packet differs from current UTXOs, policy or terms"));
    }
    Ok(())
}

pub(crate) async fn run(ctx: &Ctx, cmd: Command) -> CliResult {
    if ctx.paid_devnet.is_none() {
        return Err(error("market-lock requires the pinned isolated paid Devnet profile"));
    }
    let node = wallet::connect(ctx).await?;
    let session = node.client.read_session();
    paid_submission::check_paid_profile(&node).await?;
    let start = crate::palw_position::publication_epoch(&node).await?;
    let tip = node.client.get_sink().await.map_err(error)?.sink;
    let (view, _) = paid_submission::selected_carriage(&node, tip).await?;
    let point = view.state.last_point().ok_or_else(|| error("missing selected PALW point"))?;
    let policy = active(&node.params, point.daa_score)?;
    if point.block != view.parent || policy != active(&node.params, node.virtual_daa)? {
        return Err(error("inconsistent selected lock policy"));
    }
    let profile = node.params.isolated_gc2_profile_at(point.daa_score).ok_or_else(|| error("missing isolated P2 profile"))?;
    view.state.check_gc2_protocol_profile(Some(profile)).map_err(error)?;
    if view.state.gc2_consensus_fault_receipt(profile.id()).map_err(error)?.is_some() {
        return Err(error("GC2 SafetyFault prevents external lock preparation or reporting"));
    }
    let result = match &cmd {
        Command::Prepare { terms, .. } | Command::Inspect { terms, .. } => prepare(&node, tip, &view.state, policy, terms).await?,
        Command::Status { request, source } => status(&view.state, policy, *request, source.as_deref())?,
    };
    let published = crate::palw_position::publication_epoch(&node).await?;
    let end = node.client.get_server_info().await.map_err(error)?;
    if !end.is_synced || end.virtual_daa_score != node.virtual_daa || node.client.get_sink().await.map_err(error)?.sink != tip
        || start != published
        || !node.client.same_read_session(&session)
    {
        return Err(error("selected wallet view changed during external lock inspection"));
    }
    let _ = node.client.disconnect().await;
    match cmd {
        Command::Prepare { out, .. } => {
            paid_submission::persist_new(&out, |file| file.write_all(&serde_json::to_vec(&result).map_err(error)?).map_err(error))?
        }
        Command::Inspect { input, .. } => verify(&misaka_cli::paid_hex64::read(&input, 64 << 10).map_err(error)?, &result)?,
        Command::Status { .. } => (),
    }
    // Only the guarded consumer can resolve the confirmed prefix and receipt.
    println!(
        "{}",
        json!({"selectedBlock":tip,"stateParent":view.parent,"stateRoot":view.state_root,"committedRoot":view.committed_root,
        "protection":"pending","fulfillment":"unverified","result":result})
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::network::{NetworkId, NetworkType};

    fn fixture() -> (Params, LockPolicy, Terms, [UtxoEntry; 2]) {
        let params = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
        let h = |n| Hash64::from_bytes([n; 64]);
        let policy = LockPolicy {
            network: h(1),
            genesis: h(2),
            tx_profile: h(3),
            activation_daa: 10,
            service: h(4),
            asset: h(5),
            destination: h(6),
            escrow: h(7),
            max_amount: 1_000_000_000,
            max_pending: 4,
            max_rows: 8,
            max_bytes: 1 << 20,
        };
        let terms = Terms {
            policy: policy.id(),
            owner: h(8),
            source: format!("{}:1", h(9)),
            fee_input: format!("{}:2", h(10)),
            amount_sompi: 100_000_000,
            maximum_fee_sompi: 10_000_000,
            nonce: 42,
        };
        let spk = pay_to_address_script(&terms.payer(&params));
        let entries = [UtxoEntry::new(terms.amount_sompi, spk.clone(), 5, false), UtxoEntry::new(100_000_000, spk, 6, false)];
        (params, policy, terms, entries)
    }

    #[test]
    fn lock_status_binds_the_exact_principal_and_parent_not_just_its_transaction() {
        use kaspa_consensus_core::market_external_v1::LockRow;
        let (params, policy, terms, entries) = fixture();
        let (request, _) = quote(&params, policy, &terms, entries).unwrap();
        let source = terms.points().unwrap()[0];
        let row = LockRow {
            request,
            source_tx: source.transaction_id,
            intent_tx: Hash64::from_u64_word(14),
            block: Hash64::from_u64_word(15),
            daa: 11,
        };
        let id = request.id().unwrap();
        assert!(check_reservation(row, policy, id, Some(source), 11).is_ok());
        assert!(check_reservation(row, policy, id, None, 11).is_ok());
        assert!(check_reservation(row, policy, id, Some(source), 10).is_err());
        assert!(check_reservation(row, policy, id, Some(TransactionOutpoint::new(source.transaction_id, 2)), 11).is_err());
        let changed = LockRow { request: Request { amount: request.amount - 1, ..request }, ..row };
        assert!(check_reservation(changed, policy, id, Some(source), 11).is_err());
        let changed = LockRow { request: Request { destination: Hash64::from_u64_word(16), ..request }, ..row };
        assert!(check_reservation(changed, policy, changed.request.id().unwrap(), Some(source), 11).is_err());
    }

    #[test]
    fn unsigned_roundtrip_charges_only_the_independent_fee_input() {
        let (params, policy, terms, entries) = fixture();
        assert!(active(&params, 100).is_err());
        let (request, packet) = quote(&params, policy, &terms, entries.clone()).unwrap();
        let rpc: RpcTransaction = serde_json::from_value(packet["transaction"].clone()).unwrap();
        assert_eq!(rpc.payload.len(), 480);
        assert!(rpc.inputs.iter().all(|i| i.signature_script.is_empty()));
        assert_eq!(rpc.outputs[0].value, entries[0].amount);
        assert_eq!(rpc.outputs[1].value + packet["feeSompi"].as_u64().unwrap(), entries[1].amount);
        let tx = Transaction::try_from(rpc).unwrap();
        let populated = PopulatedTransaction::new(&tx, entries.to_vec());
        assert_eq!(policy.inspect(&populated).unwrap(), request);
        assert!(policy.open(&populated).is_err());
        let bytes = serde_json::to_vec(&packet).unwrap();
        verify(&bytes, &packet).unwrap();
        let mut changed = packet.clone();
        changed["transaction"]["outputs"][0]["value"] = json!(1);
        assert!(verify(&serde_json::to_vec(&changed).unwrap(), &packet).is_err());
    }

    #[test]
    fn refuses_duplicate_points_wrong_payer_wrong_amount_policy_and_over_cap() {
        let (params, policy, mut terms, entries) = fixture();
        let mut wrong = entries.clone();
        wrong[1].script_public_key = policy.escrow_script();
        assert!(quote(&params, policy, &terms, wrong).is_err());
        terms.maximum_fee_sompi = 1;
        assert!(quote(&params, policy, &terms, entries.clone()).is_err());
        terms.maximum_fee_sompi = 10_000_000;
        terms.amount_sompi -= 1;
        assert!(quote(&params, policy, &terms, entries.clone()).is_err());
        terms.amount_sompi += 1;
        terms.policy = Hash64::default();
        assert!(quote(&params, policy, &terms, entries.clone()).is_err());
        terms.policy = policy.id();
        terms.fee_input = terms.source.clone();
        assert!(quote(&params, policy, &terms, entries).is_err());
    }

    #[test]
    fn pending_nonce_conflict_is_independent_of_carrier_and_input_ids() {
        let (params, policy, mut terms, entries) = fixture();
        let (_, packet) = quote(&params, policy, &terms, entries).unwrap();
        let rpc: RpcTransaction = serde_json::from_value(packet["transaction"].clone()).unwrap();
        let other = [TransactionOutpoint::default(); 2];
        assert!(conflicts(&rpc, &other, &terms));
        terms.nonce += 1;
        assert!(!conflicts(&rpc, &other, &terms));
        assert!(conflicts(&rpc, &terms.points().unwrap(), &terms));
    }

    #[test]
    fn exact_fee_has_no_change_and_an_insufficient_fee_input_is_refused() {
        let (params, policy, terms, mut entries) = fixture();
        let (_, packet) = quote(&params, policy, &terms, entries.clone()).unwrap();
        entries[1].amount = packet["feeSompi"].as_u64().unwrap();
        let (_, exact) = quote(&params, policy, &terms, entries.clone()).unwrap();
        assert_eq!(exact["transaction"]["outputs"].as_array().unwrap().len(), 1);
        assert_eq!(exact["feeSompi"], entries[1].amount);
        entries[1].amount = 1;
        assert!(quote(&params, policy, &terms, entries).is_err());
    }

    #[test]
    fn command_requires_fee_cap_and_independent_terms_without_signer_arguments() {
        use clap::Parser;
        let (_, _, terms, _) = fixture();
        let owner = terms.owner.to_string();
        let policy = terms.policy.to_string();
        let mut args = vec![
            "misaka",
            "palw",
            "market-lock",
            "prepare",
            "--source",
            &terms.source,
            "--fee-input",
            &terms.fee_input,
            "--policy",
            &policy,
            "--owner",
            &owner,
            "--amount-sompi",
            "100000000",
            "--nonce",
            "42",
            "--out",
            "lock.json",
        ];
        assert!(crate::Cli::try_parse_from(&args).is_err());
        args.extend(["--maximum-fee-sompi", "10000000"]);
        assert!(crate::Cli::try_parse_from(&args).is_ok());
        args.extend(["--payer-seed", "seed"]);
        assert!(crate::Cli::try_parse_from(&args).is_err());
        assert!(crate::Cli::try_parse_from(["misaka", "palw", "market-lock", "status"]).is_ok());
    }
}
