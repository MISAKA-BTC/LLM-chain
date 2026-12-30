//! One assigned Case, distinct from award and coinbase income. No wallet
//! connection, provider credentials, source bytes or transaction creation.
use crate::{
    CliError, CliResult,
    node::Ctx,
    palw_user::{emit, text},
};
use kaspa_consensus_core::Hash64;
use kaspa_rpc_core::api::rpc::RpcApi;
use misaka_palw_sdk::{
    positive_source::{Charge, Observation, Query, selected_source_accounting, selected_source_payment},
    resident_job::checked_import,
};
use serde_json::{Value, json};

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

fn summary(d: &Value) -> String {
    let mut out = format!(
        "Selected block {}\nRequest {}  Result {}  Unit {}\n",
        text(&d["selectedBlock"]),
        text(&d["request"]),
        text(&d["result"]),
        text(&d["unit"])
    );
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
    request: Hash64,
    result: Hash64,
    unit: u64,
    json: bool,
    amounts_only: bool,
    service_costs: bool,
) -> CliResult {
    if request == Hash64::default() || result == Hash64::default() {
        return Err(CliError::generic("enter the accepted source RequestId and ResultId"));
    }
    let reader = crate::palw_derived::connect(ctx).await?;
    let client = &reader.client;
    let observed = async {
        let session = client.read_session();
        let changed = || CliError::generic("selected source ledger or import changed; repeat the read");
        let epoch = checked_import(client, &reader.params).await.map_err(|_| changed())?;
        let parent = client.get_sink().await.map_err(|_| changed())?.sink;
        let q = Query { selected_parent: parent, request, result, unit };
        let genesis = reader.params.genesis.hash;
        let observation = if amounts_only {
            selected_source_payment(client, genesis, q).await
        } else {
            selected_source_accounting(client, genesis, q).await
        }
        .map_err(|_| CliError::generic("source history unavailable on the configured operator RPC"))?;
        if client.get_sink().await.map_err(|_| changed())?.sink != parent
            || checked_import(client, &reader.params).await.map_err(|_| changed())? != epoch
            || observation.status.as_ref().is_ok_and(|s| epoch.is_some_and(|e| e != s.import_epoch))
            || !client.same_read_session(&session)
        {
            return Err(changed());
        }
        document(&ctx.network, observation, amounts_only, service_costs)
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
        let request = q.request.to_string();
        let result = q.result.to_string();
        let args = ["misaka", "palw", "positive-source-payment", "--request", &request, "--result", &result, "--unit", "0"];
        assert!(crate::Cli::try_parse_from(args).is_ok());
        assert!(crate::Cli::try_parse_from(args.into_iter().chain(["--service-costs"])).is_ok());
        assert!(crate::Cli::try_parse_from(args.into_iter().chain(["--service-costs", "--amounts-only"])).is_err());
        assert!(crate::Cli::try_parse_from(args.into_iter().chain(["--amounts-only"])).is_ok());
        assert!(crate::Cli::try_parse_from(args.into_iter().chain(["--key-file", "unused"])).is_err());
    }
}
