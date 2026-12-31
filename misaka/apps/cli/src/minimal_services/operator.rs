use super::*;
use kaspa_consensus_core::palw_minimal_review_v1::operator::{self, MinimalOperatorRegistrationV1};

#[derive(clap::Args, Debug)]
pub(crate) struct OperatorArgs {
    #[arg(long)]
    pub pinned_block: Hash64,
    /// Canonical unsigned MinimalOperatorRegistrationV1 Borsh.
    #[arg(long)]
    pub registration: PathBuf,
    #[arg(long)]
    pub operator_key_file: PathBuf,
    #[arg(long)]
    pub bond_key_file: PathBuf,
    #[arg(long)]
    pub payer_key_file: PathBuf,
    #[arg(long, value_name = "TXID:INDEX")]
    pub fee_input: String,
    #[arg(long)]
    pub max_fee: u64,
    /// New transaction Borsh file; an existing file is never overwritten.
    #[arg(long)]
    pub out: PathBuf,
    #[arg(long)]
    pub submit: bool,
    #[arg(long)]
    pub json: bool,
}
async fn preflight(
    ctx: &Ctx,
    tip: Hash64,
    bytes: &[u8],
    body: &MinimalOperatorRegistrationV1,
) -> Result<(Value, [u8; 2592]), CliError> {
    let (found, d) =
        document(ctx, "minimal-operator-preflight-v2", format!("{tip}/{}", faster_hex::hex_string(bytes)), tip, 2).await?;
    let bond_key: [u8; 2592] = hex(&d["bondKeyHex"], 2592)?.try_into().map_err(|_| fail("native Bond public key extent differs"))?;
    if !found
        || hex(&d["canonicalBodyHex"], operator::MAX_PAYLOAD_BYTES)? != bytes
        || d["registration"] != body.id().to_string()
        || d["operator"] != body.operator_id.to_string()
        || d["profile"] != body.profile.to_string()
        || d["reviewPolicy"] != body.review_policy.to_string()
        || d["bond"] != format!("{}:{}", body.bond.0.transaction_id, body.bond.0.index)
        || d["generation"].as_u64() != Some(body.generation)
        || d["previous"] != body.previous.to_string()
        || d["workerKeyHex"] != faster_hex::hex_string(&body.worker_key)
        || d["signed"] != false
        || d["admissionProven"] != false
        || d["fundsReserved"] != false
    {
        return Err(fail("native enrollment preflight changes the requested contract or claims admission"));
    }
    Ok((d, bond_key))
}
pub(crate) async fn run(ctx: &Ctx, a: OperatorArgs) -> CliResult {
    let bytes = crate::natural_target::read_bounded(&a.registration, operator::MAX_PAYLOAD_BYTES)?;
    let body: MinimalOperatorRegistrationV1 = decode(&bytes)?;
    body.validate().map_err(fail)?;
    if body.source_parent != a.pinned_block {
        return Err(fail("enrollment source differs from pinned parent"));
    }
    let (observation, bond_public) = preflight(ctx, a.pinned_block, &bytes, &body).await?;
    let mut output = create_output(&a.out)?;
    let operator_key = key(&a.operator_key_file)?;
    let bond_key = key(&a.bond_key_file)?;
    let payer = key(&a.payer_key_file)?;
    if operator_key.public_key() != body.operator_pubkey || bond_key.public_key() != bond_public {
        return Err(fail("explicit operator or Bond key does not match native ownership"));
    }
    let nv = crate::wallet::connect(ctx).await?;
    let (point, entry) = funding(&nv, &payer, &a.fee_input, &[body.bond.0]).await?;
    let unsigned_payload = body.encode(&[0; 4627], &[0; 4627]).map_err(fail)?;
    let fee = price(&nv, point, &entry, &unsigned_payload, a.max_fee)?;
    let fresh = preflight(ctx, a.pinned_block, &bytes, &body).await?;
    if fresh.0 != observation || fresh.1 != bond_public {
        return Err(fail("enrollment parent or ownership moved before signing"));
    }
    let message = body.message().map_err(fail)?;
    let operator_sig = operator_key.sign_with_context(&message, operator::OPERATOR_DOMAIN);
    let bond_sig = bond_key.sign_with_context(&message, operator::BOND_DOMAIN);
    let tx = payer
        .build_minimal_operator_registration_tx(&body, &operator_sig, &bond_sig, &bond_public, point, &entry, fee)
        .map_err(fail)?;
    save(&mut output, &tx)?;
    if a.submit && preflight(ctx, a.pinned_block, &bytes, &body).await? != fresh {
        return Err(fail("enrollment parent changed; saved transaction was not submitted"));
    }
    submit(&nv, &tx, a.submit).await?;
    emit(
        ctx,
        a.json,
        serde_json::json!({"version":2,"kind":"minimal-operator-registration",
        "selectedBlock":a.pinned_block,"registration":body.id(),"transaction":tx.id(),
        "operator":body.operator_id,"generation":body.generation,"feeSompi":fee.to_string(),
        "savedTransaction":a.out.display().to_string(),"submitted":a.submit,"acceptanceConfirmed":false}),
        |d| {
            format!(
                "Signed enrollment: {}\nTransaction: {}\nFee: {} sompi\nSaved transaction: {}\nSubmitted: {}\nNative acceptance is not yet confirmed.\n",
                body.id(),
                text(&d["transaction"]),
                fee,
                a.out.display(),
                a.submit
            )
        },
    );
    let _ = nv.client.disconnect().await;
    Ok(())
}
