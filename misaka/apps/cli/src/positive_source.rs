//! One assigned Case, distinct from award and coinbase income. No wallet
//! connection, provider credentials, source bytes, signing or submission.
use crate::{
    CliError, CliResult,
    node::Ctx,
    palw_user::{emit, text},
};
use kaspa_consensus_core::{Hash64, tx::TransactionOutpoint};
use kaspa_rpc_core::api::rpc::RpcApi;
use misaka_palw_sdk::{
    positive_source::{
        Charge, Hold, NextQuery, Observation, PaymentCandidate, Query, SourceScopeV2, selected_next_source_payment,
        selected_source_batch, selected_source_accounting, selected_source_payment,
    },
    resident_job::checked_import,
};
use serde_json::{Value, json};

#[derive(Clone, Debug, clap::Args)]
pub(crate) struct RelayOptions {
    /// More fulfilled units of this request, in ascending order. Repeat per unit.
    /// Quote one op12. Never issue a single-unit spending grant for a batch.
    #[arg(long, requires_all = ["payment_candidate", "unit", "json"], conflicts_with = "next_unpaid")]
    batch_unit: Vec<u64>,
    /// Exact external fee in sompi, from another ordinary UTXO of the Case payer.
    #[arg(long, requires="payment_candidate",value_parser=clap::value_parser!(u64).range(1..))]
    external_fee: Option<u64>,
    /// Quote a new R2 within this metadata cap (sompi) using the original refund deadline.
    #[arg(long,requires="external_fee",conflicts_with="resume_fee_input",value_parser=clap::value_parser!(u64).range(1..))]
    max_metadata_fee: Option<u64>,
    /// Include the separate op14 fee selection and exact grant fields for review.
    #[arg(long,requires="max_metadata_fee",value_parser=clap::value_parser!(u64).range(1..))]
    max_registration_fee: Option<u64>,
    /// Reopen a selected pending registration with its original fee input (txid:index).
    #[arg(long, requires = "external_fee")]
    resume_fee_input: Option<String>,
}
enum Relay {
    Prepare(u64, u64, Option<u64>),
    Reopen(u64, TransactionOutpoint),
}
impl RelayOptions {
    fn resolve(self) -> Result<Option<Relay>, CliError> {
        match (self.external_fee, self.max_metadata_fee, self.resume_fee_input) {
            (None, None, None) => Ok(None),
            (Some(f), Some(cap), None) if cap < u64::MAX => Ok(Some(Relay::Prepare(f, cap, self.max_registration_fee))),
            (Some(f), None, Some(p)) => Ok(Some(Relay::Reopen(f, crate::bond::parse_outpoint(&p)?))),
            _ => Err(CliError::generic("provide --external-fee with either a finite --max-metadata-fee or --resume-fee-input")),
        }
    }
}

impl Relay {
    async fn preview(
        &self,
        client: &impl RpcApi,
        params: &kaspa_consensus_core::config::params::Params,
        o: &Observation,
        c: &PaymentCandidate,
        scope: SourceScopeV2,
    ) -> std::io::Result<Value> {
        let plan = match self {
            Self::Prepare(fee, cap, _) => c.plan_selected_payer_relay(client, params, o, *fee, *cap).await?,
            Self::Reopen(fee, point) => c.resume_selected_payer_relay(client, params, o, *fee, *point).await?,
        };
        let (point, entry, fee) = plan.payer_fee_coin()?;
        let change = entry.amount.checked_sub(fee).ok_or(std::io::ErrorKind::InvalidData)?;
        let terms = plan.terms();
        let registered = matches!(self, Self::Reopen(..));
        let registration = if let Self::Prepare(_, _, Some(cap)) = self {
            plan.check_unregistered(client, o).await?;
            let (funding, gross) = plan.check_payer_registration_cost(client, params, o, *cap, None).await?;
            let s = o.status.as_ref().map_err(|_| std::io::ErrorKind::WouldBlock)?;
            let Charge::Unpaid { duty, response } = s.charge else { return Err(std::io::ErrorKind::WouldBlock.into()) };
            #[cfg(unix)]
            let series = if params.is_paid_devnet() && c.payments().is_empty() {
                crate::paid_submission::source_payment::series_template(o, c, scope, &plan, funding, *cap)
            } else {
                None
            };
            #[cfg(not(unix))]
            let series = Option::<Value>::None;
            let mut grant=json!({
                "genesis":o.genesis,"assignment":s.assignment,"request":o.query.request,"result":o.query.result,"unit":o.query.unit,
                "scope":scope,"duty":duty,"response":response,"debit":c.debit,"feeInput":point,"registrationInput":funding,
                "externalFee":fee,"maxRegistrationFee":cap,"maxMetadataFee":terms.max_metadata_fee,
                "registerBeforeDaa":terms.register_before_daa,"fundingAdmissionBeforeDaa":terms.funding_admission_before_daa,
                "custodyUntilDaa":terms.custody_until_daa,"spendId":plan.spend().id(),"termsId":plan.signing_hashes()?.0
            });
            if c.payments().len()>61 {
                return Err(std::io::ErrorKind::InvalidInput.into());
            }
            if !c.payments().is_empty() {
                grant["batch"]=json!(c.payments());
            }
            Some(json!({"grossFee":gross.to_string(),"unsignedSeries":series,"unsignedGrant":grant}))
        } else {
            None
        };
        Ok(json!({
            "registration":registration,
            "status":if registered{"pendingRegistrationVerified"}else{"quoted"},
            "termsId":plan.signing_hashes()?.0, "spendId":plan.spend().id(), "feeInput":format!("{}:{}",point.transaction_id,point.index),
            "feeInputAmount":entry.amount.to_string(), "externalFee":fee.to_string(), "payerChange":change.to_string(),
            "metadataFee":plan.quote().fee.to_string(),"maxMetadataFee":terms.max_metadata_fee.to_string(),
            "registerBeforeDaa":terms.register_before_daa.to_string(),
            "fundingAdmissionBeforeDaa":terms.funding_admission_before_daa.to_string(),
            "custodyUntilDaa":terms.custody_until_daa.to_string(),
            "signingAuthorized":false,"spendingAuthorized":false
        }))
    }
}

fn document(network: &str, report: Observation, amounts_only: bool, service_costs: bool) -> Result<Value, CliError> {
    let q = report.query;
    let mut doc = json!({
        "kind":"positive-source-payment-v2","version":2,"network":network,"genesis":report.genesis,
        "request":q.request,"result":q.result,"unit":q.unit.to_string(),"selectedBlock":q.selected_parent,
        "readOnly":true,"signingAuthorized":false,"spendingAuthorized":false,
        "found":report.status.is_ok(),"closureHold":report.closure_hold,
    });
    let s = match report.status {
        Ok(s) => s,
        Err(reason) => {
            doc["status"] = json!("held");
            doc["reason"] = json!(reason);
            return Ok(doc);
        }
    };
    let (status, delivery) = match s.charge {
        Charge::Reserved => ("reserved", Value::Null),
        Charge::Unpaid { duty, response } => ("unpaid", json!({"duty":duty,"response":response})),
        Charge::Paid { duty, response, settlement, debit, output } => (
            "paid",
            json!({"duty":duty,"response":response,
            "settlement":settlement,"debit":debit,"output":output}),
        ),
    };
    doc["status"] = json!(status);
    doc["selectedRoot"] = json!(s.state_root);
    doc["virtualGeneration"] = json!(s.generation.to_string());
    doc["importEpoch"] = json!(s.import_epoch.to_string());
    doc["details"] = json!({
        "prefix":s.accepted_prefix,"assignment":s.assignment,"case":s.case,"original":s.original,"current":s.current,
        "recipient":s.recipient,"schedule":s.schedule,"unitAmount":s.unit_amount,
        "delivery":delivery,"reserved":s.reserved,"unpaid":s.unpaid,"paid":s.paid,"feeRemaining":s.fee_remaining,
        "close":s.close,
    });
    if !amounts_only {
        let missing = || CliError::generic("source accounting requires the original Case rates and funding");
        let basis = s.basis.ok_or_else(missing)?;
        let amounts = s.accounting().map_err(|_| missing())?;
        doc["details"]["accounting"] = json!({
            "sourceLimit": amounts.source_limit, "serviceLimit": amounts.service_limit,
            "unassigned": amounts.unassigned, "surplus": basis.surplus,
            "originalLocked": basis.original_locked, "currentLocked": basis.current_locked
        });
        if service_costs {
            let costs = amounts.service_costs;
            doc["details"]["serviceCosts"] = json!({
                "admission":costs.admission, "record":costs.record, "relations":costs.relations
            });
        }
    }
    fn decimal(v: &mut Value) {
        match v {
            Value::Object(fields) => fields.values_mut().for_each(decimal),
            Value::Number(n) => *v = Value::String(n.to_string()),
            _ => (),
        }
    }
    decimal(&mut doc["details"]);
    Ok(doc)
}

fn candidate_document(candidate: std::io::Result<Option<(PaymentCandidate, SourceScopeV2)>>) -> Value {
    match candidate {
        Ok(Some((c, scope))) if !c.payments().is_empty() => {
            let payments: Vec<_> = c.payments().iter().enumerate().map(|(index, line)| json!({
                "index":index.to_string(),"unit":line.unit.to_string(),"recipient":c.recipient,
                "amount":line.amount.to_string(),"response":line.response,"carrierBlock":line.carrier,
                "orderedCarrierIndex":line.ordered_carrier_index.map(|i| i.to_string())
            })).collect();
            json!({
                "scope":scope,"status":"prepared","payments":payments,"amount":c.amount.to_string(),
                "acceptanceOrder":if c.payments().iter().all(|r|r.ordered_carrier_index.is_some()) {
                    "gc2Committed"
                } else { "ownNodeObservation" },
                "payloadHex":faster_hex::hex_string(&c.payload),
                "input":{"transactionId":c.debit.transaction_id,"index":c.debit.index.to_string(),"amount":c.input_amount.to_string()},
                "continuation":{"index":c.continuation_index().to_string(),"reuseInputScript":true,"amount":c.continuation.to_string()},
                "externalFeeRequired":true,"relayChecked":false,"admissionChecked":false,"selectedSpendRecheckRequired":true
            })
        }
        Ok(Some((c, scope))) => json!({
            "scope":scope,
            "acceptanceOrder": if c.ordered_carrier_index.is_some() { "gc2Committed" } else { "ownNodeObservation" },
            "orderedCarrierIndex": c.ordered_carrier_index.map(|n|n.to_string()),
            "status":"prepared","carrierBlock":c.carrier,"payloadHex":faster_hex::hex_string(&c.payload),
            "input":{"transactionId":c.debit.transaction_id,"index":c.debit.index.to_string(),"amount":c.input_amount.to_string()},
            "payment":{"index":"0","recipient":c.recipient,"amount":c.amount.to_string()},
            "continuation":{"index":"1","reuseInputScript":true,"amount":c.continuation.to_string()},
            "externalFeeRequired":true,"relayChecked":false,"admissionChecked":false,"selectedSpendRecheckRequired":true
        }),
        Ok(None) => json!({"status":"held","reason":"noSelectedUnpaidReceipt"}),
        Err(_) => json!({"status":"held","reason":"selectedHistoryUnavailableOrChanged"}),
    }
}

fn discovery_status(network: &str, genesis: Hash64, query: NextQuery, hold: Option<Hold>) -> Value {
    json!({
        "kind":"positive-source-next-unpaid-v2","version":2,"network":network,"genesis":genesis,
        "result":query.result,"selectedBlock":query.selected_parent,"readOnly":true,"found":false,
        "signingAuthorized":false,"spendingAuthorized":false,"reason":hold,
        "status":if hold.is_some() {"held"} else {"noUnpaidFirstResponse"}
    })
}

fn summary(d: &Value) -> String {
    if d["kind"] == "positive-source-next-unpaid-v2" {
        let message = if d["status"] == "held" {
            format!("Discovery held · {}", text(&d["reason"]))
        } else {
            "No unpaid first response at this selection. Pending work and other obligations may remain.".to_string()
        };
        return format!("Selected block {}\nResult {}\n{}\n", text(&d["selectedBlock"]), text(&d["result"]), message);
    }
    let mut out = format!(
        "Selected block {}\nRequest {}  Result {}  Unit {}\n",
        text(&d["selectedBlock"]),
        text(&d["request"]),
        text(&d["result"]),
        text(&d["unit"])
    );
    if let Some(c) = d.get("paymentCandidate") {
        if c["status"] == "prepared" {
            out += &format!(
                "Unsigned payload prepared · order {} · carrier {} · continuation {} sompi · see --json for payload and inputs\n",
                text(&c["acceptanceOrder"]),
                text(&c["carrierBlock"]),
                text(&c["continuation"]["amount"])
            );
            if let Some(r) = c.get("relay") {
                out += &format!(
                    "R2 {} · fee input {} · fee {} · change {} · metadata {} of {} sompi\nRegister before DAA {} · fund before {} · custody until {}\n",
                    text(&r["status"]),
                    text(&r["feeInput"]),
                    text(&r["externalFee"]),
                    text(&r["payerChange"]),
                    text(&r["metadataFee"]),
                    text(&r["maxMetadataFee"]),
                    text(&r["registerBeforeDaa"]),
                    text(&r["fundingAdmissionBeforeDaa"]),
                    text(&r["custodyUntilDaa"])
                );
            } else {
                out += "External fee required. ";
            }
            out += "Recheck the selected spend, R2 and admission.\n";
        } else {
            out += &format!("Payment candidate held · {}\n", text(&c["reason"]));
        }
    }
    if d["found"] != true {
        out += &format!("Observation held · {}\n", text(&d["reason"]));
        return out;
    }
    let x = &d["details"];
    out += &format!(
        "Unit {} · {} sompi\nCase reserved {} · unpaid {} · paid {} · fee balance {} sompi\n",
        text(&d["status"]),
        text(&x["unitAmount"]),
        text(&x["reserved"]),
        text(&x["unpaid"]),
        text(&x["paid"]),
        text(&x["feeRemaining"])
    );
    if let Some(a) = x.get("accounting") {
        out += &format!(
            "Original lock {} · current lock {} · surplus held {} sompi\nSource limit {} · other service limit {} · unassigned service cost {} sompi\n",
            text(&a["originalLocked"]),
            text(&a["currentLocked"]),
            text(&a["surplus"]),
            text(&a["sourceLimit"]),
            text(&a["serviceLimit"]),
            text(&a["unassigned"])
        );
    }
    if let Some(c) = x.get("serviceCosts") {
        out += &format!(
            "Within unassigned cost · admission {} · record {} · relations {} sompi\n",
            text(&c["admission"]),
            text(&c["record"]),
            text(&c["relations"])
        );
    }
    if d["status"] == "paid" {
        let o = &x["delivery"]["output"];
        out += &format!("Historical output {}:{}\n", text(&o["transactionId"]), text(&o["index"]));
    }
    out += &format!("Closure held · {} · retained capital {} sompi\n", text(&d["closureHold"]), text(&x["close"]["retainedCapital"]));
    out
}

pub(crate) async fn read(
    ctx: &Ctx,
    result: Hash64,
    exact: Option<(Hash64, u64)>,
    json: bool,
    amounts_only: bool,
    service_costs: bool,
    payment_candidate: bool,
    relay: RelayOptions,
) -> CliResult {
    let units = relay.batch_unit.clone();
    let relay = relay.resolve()?;
    if exact.is_some_and(|(id, _)| id == Hash64::default()) || result == Hash64::default() || (exact.is_none() && amounts_only) {
        return Err(CliError::generic("enter the accepted source RequestId and ResultId"));
    }
    let reader = crate::palw_derived::connect(ctx).await?;
    let client = &reader.client;
    let observed = async {
        let session = client.read_session();
        let changed = || CliError::generic("selected source ledger or import changed; repeat the read");
        let epoch = checked_import(client, &reader.params).await.map_err(|_| changed())?;
        let parent = client.get_sink().await.map_err(|_| changed())?.sink;
        let genesis = reader.params.genesis.hash;
        let unavailable = |_| CliError::generic("source history unavailable on the configured operator RPC");
        let query = NextQuery { selected_parent: parent, result };
        let status = if let Some((request, unit)) = exact {
            let q = Query { selected_parent: parent, request, result, unit };
            let o = if amounts_only {
                selected_source_payment(client, genesis, q).await
            } else {
                selected_source_accounting(client, genesis, q).await
            };
            Ok(Some(o.map_err(unavailable)?))
        } else {
            selected_next_source_payment(client, genesis, query).await.map_err(unavailable)?.status
        };
        let observation = status.as_ref().ok().and_then(Option::as_ref);
        let candidate = match observation {
            Some(o) if payment_candidate => Some(Box::pin(selected_source_batch(client, &reader.params, o, &units)).await),
            _ => None,
        };
        let preview = match (&relay, observation, candidate.as_ref()) {
            (Some(r), Some(o), Some(Ok(Some((c, scope))))) => Some(r.preview(client, &reader.params, o, c, *scope).await),
            _ => None,
        };
        if client.get_sink().await.map_err(|_| changed())?.sink != parent
            || checked_import(client, &reader.params).await.map_err(|_| changed())? != epoch
            || observation.is_some_and(|o| o.status.as_ref().is_ok_and(|s| epoch.is_some_and(|e| e != s.import_epoch)))
            || !client.same_read_session(&session)
        {
            return Err(changed());
        }
        let observation = match status {
            Ok(Some(o)) => o,
            other => return Ok(discovery_status(&ctx.network, genesis, query, other.err())),
        };
        let mut doc = document(&ctx.network, observation, amounts_only, service_costs)?;
        if let Some(candidate) = candidate {
            let mut c = candidate_document(candidate);
            match preview {
                Some(Ok(plan)) => {
                    c["relayChecked"] = json!(plan["status"] == "pendingRegistrationVerified");
                    c["relay"] = plan;
                }
                Some(Err(_)) => c = json!({"status":"held","reason":"selectedRelayTermsFeeOrHistoryUnavailable"}),
                None => {}
            }
            doc["paymentCandidate"] = c;
        }
        Ok(doc)
    }
    .await;
    let _ = client.disconnect().await;
    emit(ctx, json, observed?, summary);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn source_batch_requires_explicit_units_and_json_for_exact_grant() {
        let id = Hash64::from_bytes([2; 64]).to_string();
        let args = ["misaka","palw","positive-source-payment","--request",&id,"--result",&id,"--unit","0",
                    "--payment-candidate","--batch-unit","1","--batch-unit","2","--json"];
        assert!(crate::Cli::try_parse_from(args).is_ok());
        assert!(crate::Cli::try_parse_from(args.into_iter().chain(
            ["--external-fee","1","--max-metadata-fee","2","--max-registration-fee","3"])).is_ok());
        assert!(crate::Cli::try_parse_from(&args[..args.len()-1]).is_err());
    }

    #[test]
    fn source_fee_preview_requires_a_finite_cap_or_the_original_coin_and_never_both() {
        let id = Hash64::from_bytes([1; 64]).to_string();
        let input = format!("{id}:2");
        let args = [
            "misaka",
            "palw",
            "positive-source-payment",
            "--result",
            &id,
            "--next-unpaid",
            "--payment-candidate",
            "--external-fee",
            "500",
        ];
        assert!(crate::Cli::try_parse_from(args.into_iter().chain(["--max-metadata-fee", "80"])).is_ok());
        assert!(crate::Cli::try_parse_from(args.into_iter().chain(["--resume-fee-input", &input])).is_ok());
        assert!(
            crate::Cli::try_parse_from(args.into_iter().chain(["--max-metadata-fee", "80", "--resume-fee-input", &input])).is_err()
        );
        assert!(crate::Cli::try_parse_from(args.into_iter().chain(["--max-metadata-fee", "0"])).is_err());
        assert!(crate::Cli::try_parse_from(args.into_iter().chain(["--max-registration-fee", "90"])).is_err());
        assert!(
            crate::Cli::try_parse_from(args.into_iter().chain(["--max-metadata-fee", "80", "--max-registration-fee", "90"])).is_ok()
        );
        let mut flags =
            RelayOptions { batch_unit: Vec::new(), external_fee: Some(500), max_metadata_fee: None, max_registration_fee: None, resume_fee_input: None };
        assert!(flags.clone().resolve().is_err());
        flags.max_metadata_fee = Some(u64::MAX);
        assert!(flags.clone().resolve().is_err());
        flags.max_metadata_fee = None;
        flags.resume_fee_input = Some(input);
        assert!(matches!(flags.resolve().unwrap(),Some(Relay::Reopen(500,p)) if p.index==2));
    }
    #[test]
    fn discover_unpaid_unit_by_result_excludes_manual_selection_and_keeps_empty_read_only() {
        let q = NextQuery { selected_parent: Hash64::from_bytes([1; 64]), result: Hash64::from_bytes([2; 64]) };
        let id = q.result.to_string();
        let args = ["misaka", "palw", "positive-source-payment", "--result", &id, "--next-unpaid"];
        assert!(crate::Cli::try_parse_from(args.into_iter().chain(["--payment-candidate", "--json"])).is_ok());
        for extra in [vec!["--request", id.as_str()], vec!["--unit", "0"], vec!["--amounts-only"]] {
            assert!(crate::Cli::try_parse_from(args.into_iter().chain(extra)).is_err());
        }
        for hold in [None, Some(Hold::Changed)] {
            let d = discovery_status("devnet-1", Hash64::from_bytes([3; 64]), q, hold);
            assert_eq!(d["status"], if hold.is_some() { "held" } else { "noUnpaidFirstResponse" });
            assert!(!d["spendingAuthorized"].as_bool().unwrap());
            assert!(d.get("paymentCandidate").is_none() && d.get("unit").is_none());
        }
    }
    #[test]
    fn source_holds_do_not_emit_payment_amounts_or_take_signing_parameters() {
        let h = |i| Hash64::from_bytes([i; 64]);
        let q = Query { selected_parent: h(1), result: h(2), request: h(3), unit: u64::MAX };
        let d = document(
            "devnet-1",
            Observation::derive(h(4), q, Err(kaspa_consensus_core::palw_positive_source_read_v2::PositiveSourceReadErrorV2::Missing)),
            false,
            true,
        )
        .unwrap();
        assert_eq!(d["reason"], "missingOriginal");
        assert_eq!(d["unit"], u64::MAX.to_string());
        assert!(d.get("details").is_none() && d["signingAuthorized"] == false && d["spendingAuthorized"] == false);
        assert!(d.get("paymentCandidate").is_none());
        for candidate in [Ok(None), Err(std::io::ErrorKind::WouldBlock.into())] {
            let held = candidate_document(candidate);
            assert_eq!(held["status"], "held");
            assert!(held.get("payloadHex").is_none());
        }
        let request = q.request.to_string();
        let result = q.result.to_string();
        let args = ["misaka", "palw", "positive-source-payment", "--request", &request, "--result", &result, "--unit", "0"];
        assert!(crate::Cli::try_parse_from(args).is_ok());
        assert!(crate::Cli::try_parse_from(args.into_iter().chain(["--payment-candidate"])).is_ok());
        assert!(crate::Cli::try_parse_from(args.into_iter().chain(["--payment-candidate", "--amounts-only"])).is_err());
        assert!(crate::Cli::try_parse_from(args.into_iter().chain(["--service-costs"])).is_ok());
        assert!(crate::Cli::try_parse_from(args.into_iter().chain(["--service-costs", "--amounts-only"])).is_err());
        assert!(crate::Cli::try_parse_from(args.into_iter().chain(["--amounts-only"])).is_ok());
        assert!(crate::Cli::try_parse_from(args.into_iter().chain(["--key-file", "unused"])).is_err());
    }
}
