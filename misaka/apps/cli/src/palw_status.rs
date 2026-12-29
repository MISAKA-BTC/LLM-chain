//! **`misaka palw` status reads (lane UX-A)**: a claim's lifecycle, the model tier, the arming status and the bond budget, with every
//! typed code printed beside its plain reason.
//!
//! * `palw lifecycle <CLAIM>` — op 227 `getPalwFenceSchedule`, view kind `claim-lifecycle`: Final / SecurityCertified / held / void, the typed
//!   code and its reason, the Gate C draws and approvals (k of m), the deadline, the held reward. A kernel-route claim id works too.
//! * `palw model-tier [--class <C>]` — op 227 view `model-tier`: each class's historical tier (1.0 / 0.3), its source, `c` and `κ`.
//! * `palw arming` — op 227 view `arming`: each G14 route family armed now, Gate C's m/k, the pinned records and typed waivers.
//! * `palw budget --bond <B> | --claim <C> | --model [<M>] | --assignment <B>` — op 227 views `bond-budget`, `claim-budget`, `model-allocation`, `capital-assignment` (the readers design ops 250–253 named).
//! * `palw explain <CODE>` — offline: the plain reason for a refusal / outcome code (`G14_ROUTE_ABSENT`, `pending`, …).
//!
//! All of them are view kinds of op 227 (no new op numbers): a node built before them refuses the version-2 request.

use kaspa_consensus_core::palw_user_status_v1::{PALW_STATUS_CODE_TEXTS_V1, palw_status_code_text_v1};
use kaspa_consensus_core::errors::consensus::HistoryReadV1;
use kaspa_rpc_core::GetPalwFenceScheduleRequest;
use kaspa_rpc_core::api::rpc::RpcApi;
use serde_json::Value;

use crate::node::Ctx;
use crate::palw_user::{emit, parse_view, read_error, text};
use crate::{CliError, CliResult, exit};

/// What `palw budget` asks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BudgetTarget {
    Bond(String),
    Claim(String),
    /// `None`: every model row.
    Model(Option<String>),
    Assignment(String),
}

/// `--bond` / `--claim` / `--model` / `--assignment`, exactly one.
pub(crate) fn budget_target(
    bond: Option<String>,
    claim: Option<String>,
    model: Option<Option<String>>,
    assignment: Option<String>,
) -> Result<BudgetTarget, CliError> {
    match (bond, claim, model, assignment) {
        (Some(b), None, None, None) => Ok(BudgetTarget::Bond(b)),
        (None, Some(c), None, None) => Ok(BudgetTarget::Claim(c)),
        (None, None, Some(m), None) => Ok(BudgetTarget::Model(m)),
        (None, None, None, Some(a)) => Ok(BudgetTarget::Assignment(a)),
        _ => Err(CliError::new(exit::GENERIC, "name exactly one of --bond, --claim, --model or --assignment")),
    }
}

/// One view kind of op 227 (`getPalwFenceSchedule`'s multiplexer, version-2 request).
pub(crate) async fn status_view(ctx: &Ctx, view: &str, key: String) -> Result<(bool, bool, String), CliError> {
    let reader = crate::palw_derived::connect(ctx).await?;
    let answer = reader.client.get_palw_fence_schedule(GetPalwFenceScheduleRequest { view: view.into(), key }).await;
    let _ = reader.client.disconnect().await;
    let r = answer.map_err(|e| {
        if matches!(view, "gc2-sync-v1" | "gc2-materials-v1") && let Some(kind) = e.history_read_v1() {
            let mut error = CliError::rpc(&e, CliError::generic("GC2 read failed"));
            error.msg.push_str(&format!(" (historyRead={} historyResume={})", kind.as_str(), kind.resume_key()));
            return error;
        }
        read_error(
            &format!("getPalwFenceSchedule view {view}"),
            227,
            "a node that predates the view kinds refuses them; `misaka palw claim-detail` and `misaka palw fences` read part of it",
            &e,
        )
    })?;
    Ok((r.available, r.found, r.view_json))
}

/// The lifecycle document for `claim`, or `None` when the node predates the view kinds or does not hold the claim (claim-detail's add-on).
pub(crate) async fn lifecycle_doc(ctx: &Ctx, claim: &str) -> Option<Value> {
    let (available, found, json) = status_view(ctx, "claim-lifecycle", claim.to_string()).await.ok()?;
    parse_view("getPalwFenceSchedule", available, found, &json, "such claim").ok()
}

pub(crate) async fn lifecycle(ctx: &Ctx, claim: &str, json: bool) -> CliResult {
    let claim = crate::palw_derived::parse_claim_id(claim)?;
    let (available, found, doc) = status_view(ctx, "claim-lifecycle", claim.to_string()).await?;
    let doc = parse_view("getPalwFenceSchedule", available, found, &doc, "such claim (chain or kernel route)")?;
    emit(ctx, json, doc, render_lifecycle);
    Ok(())
}

/// `code — reason` (the reason from the node's document, else this build's table).
fn reason_line(r: &Value) -> String {
    let code = text(&r["code"]);
    let why = r["text"].as_str().or_else(|| palw_status_code_text_v1(&code)).unwrap_or("no explanation in this build");
    format!("    {code}: {why}\n")
}

pub(crate) fn render_lifecycle(doc: &Value) -> String {
    let mut out = format!("claim {} ({} route)\n", text(&doc["claimId"]), text(&doc["route"]));
    if doc["route"] == "chain" {
        out += &format!("  class {}  bond {}\n", text(&doc["classId"]), text(&doc["bond"]));
        out += &format!("  phase {} (at DAA {})\n", text(&doc["phase"]), text(&doc["phaseDaa"]));
        out += &format!("  Gate C governs {}\n", text(&doc["gateCGoverns"]));
    }
    out += &format!(
        "  Final {}  SecurityCertified {}  held {}  voided {}\n",
        text(&doc["final"]),
        text(&doc["securityCertified"]),
        text(&doc["held"]),
        text(&doc.get("voided").cloned().unwrap_or(Value::Bool(false)))
    );
    out += &format!("  certification {}\n", text(&doc["certificationCode"]));
    if let Some(seat) = doc.get("reviewSeat") {
        if seat.is_object() {
            out += &format!("  G14 selected {} actor {} for Original {} (assignment {})\n",
                text(&seat["selectedVerifierCount"]), text(&seat["selectedActor"]), text(&seat["originalBlock"]), text(&seat["assignment"]));
        } else {
            out += "  G14 selection unobserved\n";
        }
        out += "  Active watchers, independent nodes and BFT quorum unobserved\n";
    }
    let c = &doc["certification"];
    if c.is_object() {
        out += &format!(
            "  Gate C draw: drawn {} at DAA {}  approvals {} of k={} (m={} drawn {})  negatives {}  veto {}\n",
            text(&c["drawn"]),
            text(&c["drawnDaa"]),
            text(&c["approvals"]),
            text(&c["k"]),
            text(&c["m"]),
            text(&c["draws"]),
            text(&c["negatives"]),
            text(&c["veto"])
        );
        out += &format!(
            "  deadline DAA {}  held reward {} sompi  outcome {} at DAA {}\n",
            text(&c["deadlineDaa"]),
            text(&c["heldRewardSompi"]),
            text(&c["outcome"]),
            text(&c["outcomeDaa"])
        );
    } else {
        out += "  Gate C draw: no certification row (not governed, or not yet Final)\n";
    }
    if let Some(h) = doc["heldReward"].as_object() {
        out += &format!("  held Final reward {} sompi since DAA {}\n", text(&h["amountSompi"]), text(&h["heldDaa"]));
    }
    let n = &doc["newAttemptOfClassNow"];
    if n["admitted"] == false {
        out += &format!("  a new attempt of this class now: refused {} — {}\n", text(&n["code"]), text(&n["why"]));
    }
    out += "  reasons:\n";
    for r in doc["reasons"].as_array().into_iter().flatten() {
        out += &reason_line(r);
    }
    out += &format!("  judged at DAA {}\n", text(&doc["nowDaa"]));
    out
}

pub(crate) async fn model_tier(ctx: &Ctx, class: Option<&str>, json: bool) -> CliResult {
    let key = match class {
        Some(c) => crate::palw_derived::parse_claim_id(c)?.to_string(),
        None => String::new(),
    };
    let (available, found, doc) = status_view(ctx, "model-tier", key).await?;
    let doc = parse_view("getPalwFenceSchedule", available, found, &doc, "such class")?;
    emit(ctx, json, doc, render_model_tier);
    Ok(())
}

pub(crate) fn render_model_tier(doc: &Value) -> String {
    let f = &doc["fence"];
    let mut out = if f.is_object() {
        format!(
            "legacy model tier fence: from DAA {}  active {}  registered c = {}‰  κ = {}‰  catalog editions {}\n",
            text(&f["fromDaa"]),
            text(&f["active"]),
            text(&f["registeredCPermille"]),
            text(&f["kappaPermille"]),
            f["catalogEditions"].as_array().map_or(0, |a| a.len())
        )
    } else {
        "legacy model tier fence: not scheduled\n".to_string()
    };
    for c in doc["classes"].as_array().into_iter().flatten() {
        out += &format!("  {}  {} ({})  c = {}‰\n", text(&c["classId"]), text(&c["tier"]), text(&c["source"]), text(&c["cPermille"]));
    }
    if doc["truncated"] == true {
        out += &format!("  … {} classes in all\n", text(&doc["classCount"]));
    }
    out += "  historical tier records retain their original coefficients. RFC-0016 assigns coefficient 1.0 to all admitted models.\n";
    out
}

pub(crate) async fn arming(ctx: &Ctx, json: bool) -> CliResult {
    let (available, found, doc) = status_view(ctx, "arming", String::new()).await?;
    let doc = parse_view("getPalwFenceSchedule", available, found, &doc, "arming status")?;
    emit(ctx, json, doc, render_arming);
    Ok(())
}

pub(crate) fn render_arming(doc: &Value) -> String {
    let mut out = format!("arming at DAA {}\n", text(&doc["nowDaa"]));
    let g = &doc["g14RouteRequired"];
    out += &format!("  palw_g14_route_required_v1: from DAA {}  governs {}\n", text(&g["fromDaa"]), text(&g["governs"]));
    for f in doc["routeFamilies"].as_array().into_iter().flatten() {
        out += &format!("  route {:<22} armed {:<5} framed {}\n", text(&f["family"]), text(&f["armed"]), text(&f["armedFramed"]));
    }
    let c = &doc["gateC"];
    out += &format!(
        "  Legacy Gate C: from DAA {}  in force {}  m/k {}/{}  veto {}\n",
        text(&c["fromDaa"]),
        text(&c["inForce"]),
        text(&c["m"]),
        text(&c["k"]),
        text(&c["veto"])
    );
    let r = &doc["records"];
    out += &format!(
        "  pinned records: g14 {}  kernel route {}  rfc0018 {}  model tier {}\n",
        text(&r["g14"]),
        text(&r["kernelRoute"]),
        text(&r["rfc0018"]),
        text(&r["modelTier"])
    );
    for w in doc["waivers"].as_array().into_iter().flatten() {
        out += &format!(
            "  waivers {} @ {}: {} (not run {}, user decision {})\n",
            text(&w["fence"]),
            text(&w["activationDaa"]),
            text(&w["waivers"]),
            text(&w["notRun"]),
            text(&w["userDecision"])
        );
    }
    out += "  a waiver records a requirement that was NOT run as pinned evidence (or a user decision); never a pass\n";
    out
}

pub(crate) async fn budget(ctx: &Ctx, target: BudgetTarget, json: bool) -> CliResult {
    let (view, key, what) = match target {
        BudgetTarget::Bond(b) => {
            crate::bond::parse_outpoint(&b)?;
            ("bond-budget", b, "bond at that outpoint")
        }
        BudgetTarget::Claim(c) => ("claim-budget", crate::palw_derived::parse_claim_id(&c)?.to_string(), "budget row for that claim"),
        BudgetTarget::Model(m) => {
            let key = match m {
                Some(m) => crate::palw_derived::parse_claim_id(&m)?.to_string(),
                None => String::new(),
            };
            ("model-allocation", key, "allocation row for that model")
        }
        BudgetTarget::Assignment(b) => {
            crate::bond::parse_outpoint(&b)?;
            ("capital-assignment", b, "bond at that outpoint")
        }
    };
    let (available, found, doc) = status_view(ctx, view, key).await?;
    let doc = parse_view("getPalwFenceSchedule", available, found, &doc, what)?;
    emit(ctx, json, doc, render_flat);
    Ok(())
}

fn flat_into(out: &mut String, indent: usize, key: &str, v: &Value) {
    let pad = " ".repeat(indent);
    match v {
        Value::Object(m) => {
            *out += &format!("{pad}{key}:\n");
            for (k, v) in m {
                flat_into(out, indent + 2, k, v);
            }
        }
        Value::Array(a) if a.iter().any(|x| x.is_object()) => {
            *out += &format!("{pad}{key}: {} rows\n", a.len());
            for (i, x) in a.iter().enumerate() {
                flat_into(out, indent + 2, &format!("[{i}]"), x);
            }
        }
        other => *out += &format!("{pad}{key}: {}\n", text(other)),
    }
}

/// A budget document as indented `key: value` lines ("fence dormant" shows as `fence: status: fence dormant`).
pub(crate) fn render_flat(doc: &Value) -> String {
    let mut out = format!("{}\n", text(&doc["kind"]));
    if let Value::Object(m) = doc {
        for (k, v) in m.iter().filter(|(k, _)| !matches!(k.as_str(), "kind" | "version" | "schema")) {
            flat_into(&mut out, 2, k, v);
        }
    }
    out
}

/// `palw explain [CODE]`: one code's reason, or the whole table. Offline.
pub(crate) fn explain(code: Option<&str>) -> CliResult {
    match code {
        Some(c) => match palw_status_code_text_v1(c) {
            Some(t) => println!("{c}: {t}"),
            None => {
                return Err(CliError::new(
                    exit::GENERIC,
                    format!("no explanation for code '{c}' in this build (`misaka palw explain` lists them)"),
                ));
            }
        },
        None => {
            for (c, t) in PALW_STATUS_CODE_TEXTS_V1 {
                println!("{c}: {t}");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn budget_display_keeps_unconfirmed_preparation_and_original_service_window_separate() {
        let row = serde_json::json!({"kind":"palwModelAllocation","firstExecPool":{"models":[{"measurement":{
            "assessment":{"points":"preparationUnconfirmed","openingBudget":"availableAtListing","selectedTip":"new"},
            "additionalBudgetDaa":0,"P":null,"preparationReason":"earlierServiceWindowUnconfirmed",
            "J":{"block":"registration","serviceWindow":{"releaseFromDaa":55}}
        }}]}});
        let display = render_flat(&row);
        for field in ["preparationUnconfirmed", "availableAtListing", "earlierServiceWindowUnconfirmed",
            "additionalBudgetDaa: 0", "releaseFromDaa: 55", "selectedTip: new", "block: registration"] {
            assert!(display.contains(field), "{display}");
        }
        assert!(!display.contains("measuredAfterListing"));
    }

    #[test]
    fn historical_model_tier_is_separate_from_current_allocation() {
        let text = render_model_tier(&serde_json::json!({
            "fence": {"fromDaa": 18400, "active": true, "registeredCPermille": 300, "kappaPermille": 1000},
            "classes": [{"classId": "prior", "tier": "registered", "source": "legacy", "cPermille": 300}]
        }));
        assert!(text.contains("legacy model tier fence"));
        assert!(text.contains("prior  registered (legacy)  c = 300‰"));
        assert!(text.contains("coefficient 1.0 to all admitted models"));
    }

    #[test]
    fn the_status_subcommands_parse() {
        let id = "ab".repeat(64);
        let bond = format!("{}:0", "cd".repeat(32));
        for args in [
            vec!["misaka", "palw", "lifecycle", id.as_str(), "--json"],
            vec!["misaka", "palw", "model-tier"],
            vec!["misaka", "palw", "model-tier", "--class", id.as_str()],
            vec!["misaka", "palw", "arming"],
            vec!["misaka", "palw", "gc2-sync", "--json"],
            vec!["misaka", "palw", "gc2-sync", "--startup-dir", "consensus", "--manifest-sha256", &id[..64]],
            vec!["misaka", "palw", "gc2-sync", "--compare-archival", "archive.json"],
            vec!["misaka", "palw", "gc2-materials", "--json"],
            vec!["misaka", "palw", "budget", "--bond", bond.as_str()],
            vec!["misaka", "palw", "budget", "--claim", id.as_str()],
            vec!["misaka", "palw", "budget", "--model"],
            vec!["misaka", "palw", "budget", "--assignment", bond.as_str()],
            vec!["misaka", "palw", "explain", "G14_ROUTE_ABSENT"],
            vec!["misaka", "palw", "explain"],
        ] {
            assert!(crate::Cli::try_parse_from(args.clone()).is_ok(), "{args:?}");
        }
        assert!(crate::Cli::try_parse_from(["misaka", "palw", "budget", "--bond", &bond, "--claim", &id]).is_err());
        assert!(crate::Cli::try_parse_from(["misaka", "palw", "budget"]).is_err());
    }

    #[test]
    fn gc2_startup_requires_a_local_pin_and_never_compares_with_live_history() {
        let base = ["misaka", "palw", "gc2-sync"];
        for args in [vec!["--startup-dir","db"], vec!["--manifest-sha256","a"],
            vec!["--manifest-sha256","a","--startup-dir","db","--compare-archival","r"]] {
            assert!(crate::Cli::try_parse_from(base.into_iter().chain(args)).is_err());
        }
    }

    #[test]
    fn budget_needs_exactly_one_target() {
        assert_eq!(budget_target(Some("b".into()), None, None, None).unwrap(), BudgetTarget::Bond("b".into()));
        assert_eq!(budget_target(None, None, Some(None), None).unwrap(), BudgetTarget::Model(None));
        assert!(budget_target(None, None, None, None).is_err());
        assert!(budget_target(Some("b".into()), Some("c".into()), None, None).is_err());
    }

    #[test]
    fn the_lifecycle_view_prints_codes_with_reasons() {
        let doc = serde_json::json!({
            "version": 1, "kind": "palwClaimLifecycle", "route": "chain", "nowDaa": 16_700, "claimId": "c", "classId": "k",
            "bond": "b:0", "phase": "final", "phaseDaa": 16_650, "final": true, "voided": false, "gateCGoverns": true,
            "securityCertified": false, "certificationCode": "pending", "held": true,
            "certification": { "drawn": true, "drawnDaa": 17_460, "deadlineDaa": 17_800, "draws": 75, "approvals": 12, "negatives": 0,
                               "k": 41, "m": 75, "veto": 0, "heldRewardSompi": 5, "outcome": null, "outcomeDaa": null },
            "newAttemptOfClassNow": { "admitted": false, "code": "G14_ROUTE_ABSENT", "why": "no route" },
            "reasons": [{ "code": "pending", "text": null }],
        });
        let s = render_lifecycle(&doc);
        assert!(s.contains("approvals 12 of k=41 (m=75"), "{s}");
        assert!(s.contains("held true") && s.contains("deadline DAA 17800"));
        assert!(s.contains("refused G14_ROUTE_ABSENT"));
        assert!(s.contains("pending: Final reached"), "the CLI's own table fills a missing reason: {s}");
    }

    #[test]
    fn the_flat_view_shows_a_dormant_fence() {
        let doc = serde_json::json!({ "version": 1, "kind": "palwBondBudget", "fence": { "status": "fence dormant" }, "caps": null });
        let s = render_flat(&doc);
        assert!(s.contains("status: fence dormant") && s.contains("caps: -"), "{s}");
        assert!(explain(Some("G14_ROUTE_ABSENT")).is_ok() && explain(Some("NO_SUCH")).is_err());
    }
}

mod gc2_compare;

pub(crate) fn gc2_startup(ctx:&Ctx, root:&std::path::Path, pin:&str, json:bool)->CliResult {
    let network=ctx.network.parse().map_err(|_|CliError::generic("invalid network"))?;
    let (params,_) = crate::wallet::chain_params(ctx,network)?;
    let doc=kaspa_consensus::model::stores::gc2_bootstrap::recovery::progress::read_startup(root,&params,pin)
        .map_err(|e|CliError::generic(format!("GC2 local startup sample unavailable: {e}")))?;
    emit(ctx,json,doc,|v|{
        let s=&v["sample"];
        let mut status = format!("Last local startup sample (not live, synchronization unconfirmed)  {} ms  attempt {} #{}\nCheckpoint {}  stage {}  hold {}  next {}\nPages checked {}/{}  resumed {}  local {}  HTTPS {}  attempts {}  new bytes {}\n",
            text(&s["sampledAtMs"]),text(&s["attempt"]),text(&s["sequence"]),text(&s["block"]),
            text(&s["stage"]),text(&s["hold"]),text(&v["resume"]),text(&v["checkedPages"]),text(&s["inventoryPages"]),
            text(&s["resumedPages"]),text(&s["localPages"]),text(&s["httpsPages"]),text(&s["attemptedReads"]),text(&s["stagedBytes"]));
        append_history(&mut status, v);
        status
    });
    Ok(())
}


pub(crate) async fn gc2_sync(ctx: &Ctx, compare_archival: Option<&std::path::Path>, json: bool) -> CliResult {
    let reference = compare_archival.map(gc2_compare::read).transpose()?;
    let (available, found, doc) = status_view(ctx, "gc2-sync-v1", String::new()).await?;
    let mut doc = parse_view("getPalwFenceSchedule", available, found, &doc, "GC2 checkpoint")?;
    if !valid_gc2_sync(&doc) {
        return Err(CliError::new(exit::GENERIC, "invalid GC2 sync response"));
    }
    let mut different=false;
    if let Some(reference)=reference {
        let comparison=gc2_compare::compare(&doc,&reference)?;
        different=comparison["result"]!="equal";
        doc["comparison"]=comparison;
    }
    emit(ctx, json, doc, |v| {
        let transfer = &v["checkpoint"]["transferThisProcess"];
        let mut status = format!("GC2 {}   virtual DAA {}   import epoch {}\nCheckpoint {} ({})\nAdopted pages {}   required Original/EXEC pairs {}\nPruning point {}   observed tip {}\nHold {}   resume {}\n",
            text(&v["phase"]),text(&v["virtualDaa"]),text(&v["importEpoch"]),text(&v["checkpoint"]["block"]),
            text(&v["checkpoint"]["mode"]),text(&v["checkpoint"]["inventoryPages"]),
            text(&v["checkpoint"]["adoptedRoots"]["requiredSourcePairs"]),text(&v["pruningPoint"]),text(&v["publication"]["tip"]),
            text(&v["holdReason"]),text(&v["resume"]));
        append_history(&mut status, v);
        append_protection(&mut status, v);
        if let Some(retries) = v["checkpoint"].get("startupRetriesThisProcess").filter(|r| r.is_object()) {
            status.push_str(&format!("Startup retries this process   memory {}   storage {}   source {}\n",
                text(&retries["memory"]), text(&retries["storage"]), text(&retries["source"])));
        }
        let retention=&v["retention"];
        if retention.is_object() {
            if let Some(storage) = retention.get("retainedBodyStorage").filter(|s| s.is_object()) {
                status.push_str(&format!("GC2 body scan complete {}   passes {}   converted this instance {}   logical bytes saved {}\n",
                    text(&storage["scanComplete"]),text(&storage["completedPassesThisInstance"]),
                    text(&storage["convertedThisInstance"]),text(&storage["logicalBytesSavedThisInstance"])));
                append_history(&mut status, storage);
            }
            if let Some(readers) = retention.get("historyReaders").filter(|v| v.is_object()) {
                status.push_str(&format!("GC2 pending paths {} / {}   vector reservation {} B   epoch {}   point {}\n",
                    text(&readers["active"]),text(&readers["slots"]),text(&readers["vectorReservationBytes"]),
                    text(&readers["importEpoch"]),text(&readers["pruningPoint"])));
                if let Some(stalled) = readers["stalled"].as_u64() {
                    status.push_str(&format!("GC2 stalled paths {stalled}\n"));
                }
                if let Some(r) = readers.get("detached").filter(|v| v.is_object()) {
                    status.push_str(&format!("GC2 historical replay in progress {}   at target {}   waiting for row {}   stalled {}   snapshot sources {}   slots {}   idle expiry {} s\n",
                        text(&r["inProgress"]), text(&r["atTarget"]), text(&r["waitingForRow"]), text(&r["stalled"]),
                        text(&r["snapshotSources"]), text(&r["slots"]), text(&r["idleExpirySeconds"])));
                }
            }
            if let Some(storage) = retention.get("acceptedLinkStorage").filter(|s| s.is_object()) {
                status.push_str(&format!("GC2 link scan complete {}   converted this instance {}   logical bytes saved {}\n",
                    text(&storage["scanComplete"]),text(&storage["convertedThisInstance"]),text(&storage["logicalBytesSavedThisInstance"])));
                append_history(&mut status, storage);
            }
            if retention.get("servingPending").is_some() {
                status.push_str(&format!("Serving UTXO at {}   snapshot missing {}   pending {}\n",
                    text(&retention["servingUtxoAt"]),text(&retention["servingSnapshotMissing"]),text(&retention["servingPending"])));
            }
            status.push_str(&format!("Body GC target {}   checkpoint {}   pending {}   behind pruning point {}\nLive SST bytes {}   pending compaction bytes {}\n",
                text(&retention["bodyTarget"]),text(&retention["bodyCheckpoint"]),text(&retention["collectionPending"]),
                text(&retention["behindPruningPoint"]),text(&retention["liveSstBytes"]),text(&retention["pendingCompactionBytes"])));
        }
        let recovery=&v["materialRecovery"];
        if recovery.is_object() {
            status.push_str(&format!("Court inventory   complete pages {}   missing on page {}   first source {}   reason {}\n",
                text(&recovery["completePages"]),text(&recovery["missingOnPage"]),text(&recovery["firstSource"]),text(&recovery["reason"])));
        }
        let fetch=&v["materialTransfersThisInstance"];
        if fetch.is_object() {
            let latest=&fetch["latest"];
            status.push_str(&format!("Court fetches   attempts {}   in flight {}   imports confirmed {}   unconfirmed {}\n",
                text(&fetch["attempts"]),text(&fetch["inFlight"]),text(&fetch["confirmedImports"]),text(&fetch["unconfirmed"])));
            if latest.is_object() {
                status.push_str(&format!("Latest fetch   epoch {}   tip {}   claim {}   source {}   step {}   confirmed {}\n",
                    text(&latest["importEpoch"]),text(&latest["tip"]),text(&latest["claim"]),text(&latest["source"]),
                    text(&latest["step"]),text(&latest["confirmed"])));
            }
        }
        if transfer.is_object() {
            status.push_str(&format!("Transfer pages   resumed {}   local {}   HTTPS {}   reads {}   new bytes {}   limit {} B/s\n",
                text(&transfer["resumedPages"]),text(&transfer["localPages"]),text(&transfer["httpsPages"]),
                text(&transfer["attemptedReads"]),text(&transfer["stagedBytes"]),text(&v["checkpoint"]["ioBytesPerSecond"])));
        }
        if let Some(result)=v.get("comparison") {
            status.push_str(&format!("Archival observation {}   DAA {}   tip {}   different fields {}\n",
                text(&result["result"]),text(&result["archivalVirtualDaa"]),text(&result["archivalTip"]),result["differentFields"]));
        }
        status
    });
    if different { return Err(CliError::new(exit::GENERIC,"GC2 publication observations differ")); }
    Ok(())
}

fn valid_material_transfers(v: &Value) -> Option<bool> {
    let attempts = v["attempts"].as_u64()?;
    let active = v["inFlight"].as_u64()?;
    let done = v["confirmedImports"].as_u64()?;
    let unknown = v["unconfirmed"].as_u64()?;
    if active.checked_add(done)?.checked_add(unknown)? != attempts { return Some(false); }
    let last = v.get("latest")?;
    if attempts == 0 { return Some(last.is_null()); }
    let confirmed = last.get("confirmed")?;
    let step = last["step"].as_str()?;
    Some(last["attempt"].as_u64()? == attempts && last["importEpoch"].is_u64()
        && ["tip","claim","source"].iter().all(|key| last[*key].as_str().is_some_and(|s|
            s.len() == 128 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))))
        && matches!(step,"sending"|"awaitingBody"|"checkingBody"|"importing")
        && match confirmed.as_bool() {
            Some(true) => done > 0 && step=="importing",
            Some(false) => unknown > 0,
            None => confirmed.is_null() && active > 0,
        })
}

fn append_history(status: &mut String, doc: &Value) {
    if let Some(key) = doc["historyRead"].as_str() {
        status.push_str(&format!("History read {key}   next {}\n", text(&doc["historyResume"])));
    }
}

fn valid_history(doc: &Value) -> bool {
    use HistoryReadV1 as H;
    let phase = doc["phase"].as_str();
    let (read, resume) = match (doc.get("historyRead"), doc.get("historyResume")) {
        (None, None) => return true, // Existing V1 responses.
        (Some(Value::Null), Some(Value::Null)) => {
            return !matches!(phase, Some("memoryHold" | "storageHold" | "invalidDataHold" | "historyHold"));
        }
        (Some(Value::String(read)), Some(Value::String(resume))) => (read, resume),
        _ => return false,
    };
    let Some(kind) = H::from_key(read) else { return false };
    let expected = match kind {
        H::Memory => "memoryHold",
        H::Storage => "storageHold",
        H::InvalidData => "invalidDataHold",
        _ => "historyHold",
    };
    (phase == Some(expected) || phase == Some("materialHold")) && resume.as_str() == kind.resume_key()
}

#[cfg(test)]
#[test]
fn gc2_history_requires_the_matching_read_resume_and_phase_but_accepts_legacy() {
    use HistoryReadV1::*;
    let mut doc = serde_json::json!({"version":1, "phase":"historyHold", "resume":"restoreAuthenticatedSelectedHistory",
        "holdReason":"waiting", "virtualDaa":8, "importEpoch":9, "checkpoint":{"block":"a"}});
    assert!(valid_gc2_sync(&doc));
    for kind in [Continue, Memory, Storage, Source, GenerationChanged, Interrupted, InvalidData, Unavailable] {
        let (phase, resume) = match kind {
            Memory => ("memoryHold", "restoreMemoryHeadroom"),
            Storage => ("storageHold", "restoreStorageHeadroom"),
            InvalidData => ("invalidDataHold", "inspectRejectedSelectedHistory"),
            _ => ("historyHold", "restoreAuthenticatedSelectedHistory"),
        };
        doc["phase"] = phase.into();
        doc["resume"] = resume.into();
        doc["historyRead"] = kind.as_str().into();
        doc["historyResume"] = kind.resume_key().into();
        assert!(valid_gc2_sync(&doc));
        doc["historyResume"] = "sendAgain".into();
        assert!(!valid_gc2_sync(&doc));
    }
    assert!(!valid_history(&serde_json::json!({"phase":"published","historyRead":"continue","historyResume":"sameCursor"})));
    assert!(!valid_history(&serde_json::json!({"phase":"historyHold","historyRead":"unknown"})));
}

fn append_protection(status: &mut String, doc: &Value) {
    if doc["publication"]["profileFault"] == true {
        status.push_str("Consensus fault recorded. Finality remains suspended.\n");
    }
    let Some(origin) = doc.get("trustAnchor") else { return };
    status.push_str(&format!(
        "Trust anchor generation {}   digest {}   protection hold {}   distribution matches {}\n",
        text(&origin["generation"]), text(&origin["digest"]), text(&origin["protectionHold"]), text(&origin["distributionMatches"]),
    ));
    if origin["protectionHold"] == true {
        status.push_str("Signing and external fulfillment are on hold.\n");
    }
    if let Some(review) = origin.get("recovery").filter(|v| v.is_object()) {
        status.push_str(&format!("Recovery requested {}   last required check {}   automatic clearance disabled\n",
            text(&review["requested"]), text(&review["lastRequiredCheck"])));
    }
    for (key, label) in [("stagedRecoveryDigest", "Staged recovery digest"), ("unverifiedSuccessorDigest", "Unverified successor digest")] {
        if let Some(digest) = origin[key].as_str() {
            status.push_str(&format!("{label} {digest}\n"));
        }
    }
}

fn valid_gc2_sync(doc: &Value) -> bool {
    if !kaspa_rpc_core::gc2_protection::valid_diagnostic(doc) {
        return false;
    }
    if !valid_history(doc) { return false; }
    if doc.get("materialTransfersThisInstance").is_some_and(|v| valid_material_transfers(v) != Some(true)) {
        return false;
    }
    if let Some(retention)=doc.get("retention") {
        for key in ["retainedBodyStorage", "acceptedLinkStorage"] {
            if let Some(scan) = retention.get(key).filter(|s| !s.is_null()) {
                match (scan.get("historyRead"), scan.get("historyResume")) {
                    (None, None) | (Some(Value::Null), Some(Value::Null)) => {}
                    (Some(Value::String(kind)), Some(Value::String(resume))) if scan["scanComplete"] == false
                        && HistoryReadV1::from_key(kind).is_some_and(|k| k.resume_key() == resume.as_str()) => {}
                    _ => return false,
                }
            }
        }
        if let Some(readers) = retention.get("historyReaders").filter(|r| !r.is_null()) {
            let Some(slots) = readers["slots"].as_u64().filter(|&n| n > 0) else {return false};
            let Some(count) = readers["active"].as_u64().filter(|&n| n <= slots) else {return false};
            if let Some(r) = readers.get("detached").filter(|r| !r.is_null()) {
                let Some(n) = r["slots"].as_u64().filter(|&n| n > 0) else {return false};
                let Some(used) = r["inProgress"].as_u64().and_then(|v| v.checked_add(r["atTarget"].as_u64()?))
                    .filter(|&total| total <= n) else {return false};
                if !r["idleExpirySeconds"].as_u64().is_some_and(|s| s > 0)
                    || !r["waitingForRow"].as_u64().is_some_and(|v| v <= used)
                    || r.get("stalled").is_some_and(|n| !n.as_u64().is_some_and(|v| v <= used))
                    || !r["snapshotSources"].as_u64().is_some_and(|v| v <= used) {return false;}
            }
            if readers.get("stalled").is_some_and(|n| !n.as_u64().is_some_and(|n| n <= count))
                || !readers["vectorReservationBytes"].is_u64()
                || !(readers["importEpoch"].is_u64() && readers["pruningPoint"].is_string()
                    || count == 0 && readers["importEpoch"].is_null() && readers["pruningPoint"].is_null())
            {return false;}
        }
        if let Some(storage) = retention.get("retainedBodyStorage").filter(|s| !s.is_null()) {
            if storage.get("completedPassesThisInstance").is_some_and(|n|
                !n.is_u64() || (storage["scanComplete"] == true && n.as_u64() == Some(0))) {return false;}
            let Some(n)=storage["convertedThisInstance"].as_u64() else {return false};
            let Some(saved)=storage["logicalBytesSavedThisInstance"].as_u64() else {return false};
            if !storage["scanComplete"].is_boolean() || saved<n.saturating_mul(128) || saved>n.saturating_mul((256<<10)-77) {return false;}
        }
        if let Some(storage) = retention.get("acceptedLinkStorage").filter(|s| !s.is_null()) {
            let Some(n)=storage["convertedThisInstance"].as_u64() else {return false};
            let Some(saved)=storage["logicalBytesSavedThisInstance"].as_u64() else {return false};
            if !storage["scanComplete"].is_boolean() || saved<n.saturating_mul(326) || saved>n.saturating_mul(676) {return false;}
        }
        if ["servingUtxoAt","servingSnapshotMissing","servingPending"].iter().any(|k|retention.get(*k).is_some()) {
            let Some(position)=retention.get("servingUtxoAt") else {return false};
            let Some(missing)=retention["servingSnapshotMissing"].as_bool() else {return false};
            let pending=missing || position!=&doc["pruningPoint"] || !doc["target"].is_null()
                || doc["utxosStarted"]!=false || doc["utxosImported"]!=false || doc["stable"]!=true || doc["anticoneSynced"]!=true;
            if !(position.is_string() || position.is_null()) || retention["servingPending"].as_bool()!=Some(pending) {return false;}
        }
        if !doc["pruningPoint"].is_string() || !retention["bodyTarget"].is_string()
            || !retention["bodyCheckpoint"].is_string() || !retention["replayOrigin"].is_string()
            || retention["collectionPending"].as_bool()!=Some(retention["bodyTarget"]!=retention["bodyCheckpoint"])
            || retention["behindPruningPoint"].as_bool()!=Some(doc["pruningPoint"]!=retention["bodyCheckpoint"])
            || ["liveSstBytes","pendingCompactionBytes"].iter().any(|key| !retention[*key].is_null() && !retention[*key].is_u64())
        {return false;}
    }
    let checkpoint = &doc["checkpoint"];
    if let Some(retries) = checkpoint.get("startupRetriesThisProcess").filter(|r| !r.is_null())
        && (!retries.is_object() || ["memory", "storage", "source"].iter().any(|k| !retries[*k].is_u64()))
    {
        return false;
    }
    let transfer = &checkpoint["transferThisProcess"];
    if !transfer.is_null() {
        let valid = (|| -> Option<bool> {
            let copied = transfer["localPages"].as_u64()?.checked_add(transfer["httpsPages"].as_u64()?)?;
            let total = copied.checked_add(transfer["resumedPages"].as_u64()?)?;
            Some(total == checkpoint["inventoryPages"].as_u64()?
                && transfer["attemptedReads"].as_u64()? >= copied
                && transfer["stagedBytes"].as_u64()? <= checkpoint["inventoryBytes"].as_u64()?
                && checkpoint["ioBytesPerSecond"].as_u64()? > 0)
        })();
        if valid != Some(true) { return false; }
    }
    doc["version"].as_u64() == Some(1)
        && doc["virtualDaa"].is_u64() && doc["importEpoch"].is_u64()
        && checkpoint["block"].is_string()
        && doc["resume"].is_string()
        && match doc["phase"].as_str() {
            Some("materialHold") => doc["materialRecovery"]["held"] == true
                && doc["materialRecovery"]["reason"].is_string() && doc["materialRecovery"]["missingOnPage"].is_u64()
                && doc["resume"] == "recheckSelectedCourtSources" && doc["holdReason"].is_string(),
            Some("publicationHold") => doc["creditPublicationPending"] == true
                && doc["resume"] == "awaitVerifiedCreditPublication" && doc["holdReason"].is_string(),
            Some("published") => doc["resume"] == "none" && doc["publication"]["tip"].is_string()
                && (doc.get("materialRecovery").is_none() || (doc["materialRecovery"]["held"] == false
                    && doc["materialRecovery"]["missingOnPage"] == 0 && doc["materialRecovery"]["reason"].is_null()))
                && (doc.get("creditPublicationPending").is_none() || doc["creditPublicationPending"] == false)
                && doc["stable"] == true && doc["anticoneSynced"] == true
                && doc["target"].is_null() && doc["utxosStarted"] == false
                && doc["utxosImported"] == false && doc["holdReason"].is_null(),
            Some("memoryHold") => doc["resume"] == "restoreMemoryHeadroom" && doc["holdReason"].is_string(),
            Some("invalidDataHold") => doc["resume"] == "inspectRejectedSelectedHistory" && doc["holdReason"].is_string(),
            Some("historyHold") => doc["resume"] == "restoreAuthenticatedSelectedHistory" && doc["holdReason"].is_string(),
            Some("checkpointHold") => doc["resume"] == "independentlyAdoptFreshCheckpoint" && doc["holdReason"].is_string(),
            Some("storageHold") => doc["resume"] == "restoreStorageHeadroom" && doc["holdReason"].is_string(),
            Some("beforePublication") => doc["resume"] == "replayFromAuditedPredecessor",
            Some("importing") => doc["resume"] == "resumeSamePruningPoint",
            _ => false,
        }
}

#[cfg(test)]
#[test]
fn gc2_review_progress_cannot_turn_a_protected_origin_into_a_publication() {
    let mut doc = serde_json::json!({
        "version":1,"phase":"checkpointHold","resume":"independentlyAdoptFreshCheckpoint",
        "holdReason":"protected","virtualDaa":11,"importEpoch":9,"checkpoint":{"block":"a"},
        "trustAnchor":{"generation":1,"digest":"a".repeat(128),"distributionMatches":false,
            "stagedRecoveryDigest":"b".repeat(128),"unverifiedSuccessorDigest":null,"protectionHold":true,
            "recovery":{"requested":true,"automaticClearance":false,"protectionHold":true,
                "lastRequiredCheck":"externalPaymentsAtStagedExport"}},
        "publication":null
    });
    assert!(valid_gc2_sync(&doc));
    doc["resume"] = Value::from("none");
    assert!(!valid_gc2_sync(&doc));
    doc["resume"] = Value::from("independentlyAdoptFreshCheckpoint");
    let mut status = String::new();
    append_protection(&mut status, &doc);
    assert!(status.contains("externalPaymentsAtStagedExport"));
    assert!(status.contains("automatic clearance disabled"));
    doc["trustAnchor"]["recovery"]["automaticClearance"] = Value::from(true);
    assert!(!valid_gc2_sync(&doc));
    doc["trustAnchor"]["recovery"]["automaticClearance"] = Value::from(false);
    doc["publication"] = serde_json::json!({"tip":"a","secureHead":"b","confirmedHead":null});
    assert!(!valid_gc2_sync(&doc));
}

#[cfg(test)]
#[test]
fn gc2_startup_retry_counters_are_diagnostic_and_must_be_unsigned() {
    let mut doc = serde_json::json!({
        "version":1, "phase":"historyHold", "resume":"restoreAuthenticatedSelectedHistory",
        "holdReason":"waiting", "virtualDaa":8, "importEpoch":9,
        "checkpoint":{"block":"a","startupRetriesThisProcess":{"memory":1,"storage":0,"source":8}}
    });
    assert!(valid_gc2_sync(&doc));
    for (phase, resume) in [("memoryHold", "restoreMemoryHeadroom"), ("invalidDataHold", "inspectRejectedSelectedHistory")] {
        doc["phase"] = Value::from(phase);
        assert!(!valid_gc2_sync(&doc));
        doc["resume"] = Value::from(resume);
        assert!(valid_gc2_sync(&doc));
    }
    doc["checkpoint"]["startupRetriesThisProcess"]["memory"] = Value::from(-1);
    assert!(!valid_gc2_sync(&doc));
    doc["checkpoint"]["startupRetriesThisProcess"] = Value::Null;
    assert!(valid_gc2_sync(&doc));
}

#[cfg(test)]
#[test]
fn gc2_sync_hold_never_renders_as_published() {
    let mut doc = serde_json::json!({
        "version":1, "phase":"checkpointHold", "resume":"independentlyAdoptFreshCheckpoint",
        "holdReason":"expired", "virtualDaa":8, "importEpoch":9, "checkpoint":{"block":"a"},
        "stable":true, "anticoneSynced":true, "utxosStarted":false, "utxosImported":false,
        "publication":{"tip":"b"}
    });
    assert!(valid_gc2_sync(&doc));
    doc["pruningPoint"] = Value::from("new");
    doc["retention"] = serde_json::json!({"bodyCheckpoint":"old","bodyTarget":"old","replayOrigin":"origin",
        "collectionPending":false,"behindPruningPoint":false});
    assert!(!valid_gc2_sync(&doc));
    doc["retention"]["behindPruningPoint"]=Value::from(true);
    assert!(valid_gc2_sync(&doc));
    doc["retention"]["retainedBodyStorage"]=serde_json::json!({"scanComplete":true,
        "convertedThisInstance":2,"logicalBytesSavedThisInstance":255});
    assert!(!valid_gc2_sync(&doc));
    doc["retention"]["retainedBodyStorage"]["logicalBytesSavedThisInstance"]=Value::from(256);
    assert!(valid_gc2_sync(&doc));
    doc["retention"]["retainedBodyStorage"]["completedPassesThisInstance"]=Value::from(0);
    assert!(!valid_gc2_sync(&doc));
    doc["retention"]["retainedBodyStorage"]["completedPassesThisInstance"]=Value::from(2);
    doc["retention"]["historyReaders"]=serde_json::json!({"active":9,"slots":8,
        "vectorReservationBytes":100,"importEpoch":9,"pruningPoint":"new"});
    assert!(!valid_gc2_sync(&doc));
    doc["retention"]["historyReaders"]["active"]=Value::from(1);
    doc["retention"]["historyReaders"]["detached"]=serde_json::json!({"slots":4,"inProgress":4,
        "atTarget":1,"waitingForRow":1,"snapshotSources":0,"idleExpirySeconds":300});
    assert!(!valid_gc2_sync(&doc));
    doc["retention"]["historyReaders"]["detached"]["inProgress"]=Value::from(3);
    assert!(valid_gc2_sync(&doc));
    doc["retention"]["acceptedLinkStorage"]=serde_json::json!({"scanComplete":false,
        "convertedThisInstance":1,"logicalBytesSavedThisInstance":677});
    assert!(!valid_gc2_sync(&doc));
    doc["retention"]["acceptedLinkStorage"]["logicalBytesSavedThisInstance"]=Value::from(676);
    assert!(valid_gc2_sync(&doc));
    doc["retention"]["servingUtxoAt"]=Value::from("old");
    doc["retention"]["servingSnapshotMissing"]=Value::from(false);
    doc["retention"]["servingPending"]=Value::from(false);
    assert!(!valid_gc2_sync(&doc));
    doc["retention"]["servingPending"]=Value::from(true);
    assert!(valid_gc2_sync(&doc));
    doc["retention"]["servingUtxoAt"]=Value::from("new");
    assert!(!valid_gc2_sync(&doc));
    doc["retention"]["servingSnapshotMissing"]=Value::from(true);
    assert!(valid_gc2_sync(&doc));
    doc["retention"]["servingPending"]=Value::from(false);
    doc["retention"]["servingSnapshotMissing"]=Value::from(false);
    doc["retention"]["bodyTarget"]=Value::from("new");
    assert!(!valid_gc2_sync(&doc));
    doc["retention"]["collectionPending"]=Value::from(true);
    assert!(valid_gc2_sync(&doc));
    doc["phase"] = Value::from("materialHold");
    doc["materialRecovery"] = serde_json::json!({"held":true,"reason":"missingSourceOrPayload","missingOnPage":1});
    doc["resume"] = Value::from("recheckSelectedCourtSources");
    assert!(valid_gc2_sync(&doc));
    doc["phase"] = Value::from("publicationHold");
    assert!(!valid_gc2_sync(&doc));
    doc["creditPublicationPending"] = Value::from(true);
    doc["resume"] = Value::from("awaitVerifiedCreditPublication");
    assert!(valid_gc2_sync(&doc));
    doc["phase"] = Value::from("published");
    assert!(!valid_gc2_sync(&doc));
    doc["holdReason"] = Value::Null;
    assert!(!valid_gc2_sync(&doc));
    doc["creditPublicationPending"] = Value::from(false);
    doc["resume"] = Value::from("none");
    assert!(!valid_gc2_sync(&doc));
    doc["materialRecovery"] = serde_json::json!({"held":false,"reason":null,"missingOnPage":0});
    assert!(valid_gc2_sync(&doc));
    doc["checkpoint"] = serde_json::json!({
        "block":"a","inventoryPages":4,"inventoryBytes":120,"ioBytesPerSecond":1024,
        "transferThisProcess":{"resumedPages":1,"localPages":1,"httpsPages":2,"attemptedReads":4,"stagedBytes":90}
    });
    assert!(valid_gc2_sync(&doc));
    doc["checkpoint"]["transferThisProcess"]["resumedPages"] = Value::from(u64::MAX);
    assert!(!valid_gc2_sync(&doc));
    doc["checkpoint"]["transferThisProcess"] = Value::Null;
    doc["target"] = Value::from("c");
    assert!(!valid_gc2_sync(&doc));
}

pub(crate) async fn gc2_materials(ctx: &Ctx, cursor: String, json: bool) -> CliResult {
    let request = MaterialCursor::parse(&cursor)?;
    let (available, found, data) = status_view(ctx, "gc2-materials-v1", request.wire.to_owned()).await?;
    let doc = parse_view("getPalwFenceSchedule", available, found, &data, "GC2 retention metadata")?;
    emit(ctx, json, request.checked_page(doc)?, render_flat);
    Ok(())
}

fn material_hex(s: &str) -> bool {
    s.len() == 128 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// nextPinned belongs to the CLI. Only the original tip/claim pair goes on the wire.
struct MaterialCursor<'a> {
    wire: &'a str,
    pin: Option<(u64, u64)>,
}

impl<'a> MaterialCursor<'a> {
    fn parse(cursor: &'a str) -> Result<Self, CliError> {
        let bad = || CliError::generic("invalid GC2 material cursor, use nextPinned from the previous page");
        if cursor.is_empty() {
            return Ok(Self { wire: "", pin: None });
        }
        let (wire, pin) = if let Some(rest) = cursor.strip_prefix("v1:") {
            let number = |s: &str| s.parse::<u64>().ok().filter(|n| n.to_string() == s).ok_or_else(bad);
            let (generation, rest) = rest.split_once(':').ok_or_else(bad)?;
            let (epoch, wire) = rest.split_once(':').ok_or_else(bad)?;
            let generation = number(generation)?;
            if generation == 0 {
                return Err(bad());
            }
            (wire, Some((generation, number(epoch)?)))
        } else {
            (cursor, None)
        };
        if !wire.split_once('/').is_some_and(|(tip, claim)| material_hex(tip) && material_hex(claim)) {
            return Err(bad());
        }
        Ok(Self { wire, pin })
    }

    fn checked_page(&self, mut doc: Value) -> Result<Value, CliError> {
        if doc.get("nextPinned").is_some() || !valid_material_page(&doc, self.wire) {
            return Err(CliError::generic("invalid or mixed GC2 material page, restart from the first page"));
        }
        let observed = doc["generation"].as_u64().filter(|&g| g != 0).zip(doc["importEpoch"].as_u64());
        if self.pin.is_some() && self.pin != observed {
            return Err(CliError::generic("GC2 generation or import epoch changed or unavailable, restart from the first page"));
        }
        // An unbound legacy continuation cannot attest to its earlier pages.
        // Only a first page or a verified continuation can extend a pinned scan.
        if (self.wire.is_empty() || self.pin.is_some()) && let Some((generation, epoch)) = observed {
            let next = doc["next"].as_str().map(|wire| format!("v1:{generation}:{epoch}:{wire}"));
            doc["nextPinned"] = Value::from(next);
        }
        Ok(doc)
    }
}

fn valid_material_page(doc: &Value, cursor: &str) -> bool {
    let hex = material_hex;
    let Some(tip) = doc["tip"].as_str().filter(|s| hex(s)) else { return false };
    let key = |value: &str| value.split_once('/').is_some_and(|(at, claim)| at == tip && hex(claim));
    if !cursor.is_empty() && !key(cursor) { return false; }
    let Some(rows) = doc["rows"].as_array() else { return false };
    let mut last = cursor.split_once('/').map_or("", |(_, k)| k);
    let mut missing = 0u64;
    for row in rows {
        let Some(claim) = row["claim"].as_str().filter(|s| hex(s)) else { return false };
        if claim <= last || !row["required"].is_boolean() { return false; }
        let Some(absent) = row["missingRequiredExtent"].as_bool() else { return false };
        if absent && row["required"] != true { return false; }
        if row.get("originalRead").is_some() || row.get("execRead").is_some() {
            let (Some(original), Some(exec)) = (row.get("originalRead"), row.get("execRead")) else { return false };
            if !row["clocked"].is_boolean() { return false; }
            if row["clocked"] == true && row["required"] == true {
                let known = |v: &Value| matches!(v.as_str(), Some("available" | "nativeExtentMissing" | "payloadMissing" | "bodyMissing"));
                if !known(original) || !known(exec) || absent != (original != "available" || exec != "available") {
                    return false;
                }
            } else if !original.is_null() || !exec.is_null() {
                return false;
            }
        }
        if let Some(value)=row.get("legacyMissingSources") {
            let Some(ids)=value.as_array() else{return false};
            let legacy=row["clocked"]==false && row["required"]==true;
            if ids.len()>2 || (!ids.is_empty() && !legacy) || (legacy && absent!=!ids.is_empty()) {return false;}
            if ids.len()==2 && ids[0]==ids[1] {return false;}
            for id in ids {
                if !id.as_str().is_some_and(hex) || (id!=&row["original"] && id!=&row["exec"]) {return false;}
            }
        }
        missing += u64::from(absent);
        last = claim;
    }
    doc["version"] == 1 && doc["scope"] == "nativeRetentionMetadata" && rows.len() <= 64
        && doc["missingRequiredExtentsOnPage"].as_u64() == Some(missing)
        && doc.get("next").is_some_and(|v| v.is_null() || v.as_str().is_some_and(|next| {
            key(next) && next > cursor && next.split_once('/').is_some_and(|(_, k)| k >= last)
        }))
}

#[cfg(test)]
#[test]
fn gc2_material_pages_can_be_empty_with_more_work_but_cannot_cross_tips() {
    let tip = "1".repeat(128);
    let first = format!("{tip}/{}", "2".repeat(128));
    let second = format!("{tip}/{}", "3".repeat(128));
    let mut doc = serde_json::json!({"version":1,"scope":"nativeRetentionMetadata","tip":tip,
        "missingRequiredExtentsOnPage":0,"rows":[],"next":second});
    assert!(valid_material_page(&doc, &first));
    assert!(!valid_material_page(&doc, &second));
    doc["tip"] = Value::from("4".repeat(128));
    assert!(!valid_material_page(&doc, &first));
}

#[cfg(test)]
#[test]
fn gc2_pinned_material_cursor_checks_each_epoch_before_exposing_a_page() {
    let tip = "1".repeat(128);
    let first = format!("{tip}/{}", "2".repeat(128));
    let second = format!("{tip}/{}", "3".repeat(128));
    let mut doc = serde_json::json!({"version":1,"scope":"nativeRetentionMetadata","tip":tip,
        "generation":7,"importEpoch":0,"missingRequiredExtentsOnPage":0,"rows":[],"next":first});
    let start = MaterialCursor::parse("").unwrap();
    let page = start.checked_page(doc.clone()).unwrap();
    assert_eq!(page["next"], first);
    let cursor = MaterialCursor::parse(page["nextPinned"].as_str().unwrap()).unwrap();
    assert_eq!(cursor.wire, first);
    doc["next"] = Value::from(second.clone());
    let more = cursor.checked_page(doc.clone()).unwrap();
    let last = MaterialCursor::parse(more["nextPinned"].as_str().unwrap()).unwrap();
    assert_eq!(last.wire, second);
    doc["next"] = Value::Null;
    assert_eq!(last.checked_page(doc.clone()).unwrap()["nextPinned"], Value::Null);
    for (key, changed) in [("generation", Value::from(8)), ("importEpoch", Value::from(1)), ("tip", Value::from("4".repeat(128)))] {
        let mut different = doc.clone();
        different[key] = changed;
        assert!(last.checked_page(different).is_err());
        let mut missing = doc.clone();
        missing.as_object_mut().unwrap().remove(key);
        assert!(last.checked_page(missing).is_err());
    }
}

#[cfg(test)]
#[test]
fn gc2_legacy_material_cursor_cannot_silently_resume_a_pinned_scan() {
    let tip = "1".repeat(128);
    let legacy = format!("{tip}/{}", "2".repeat(128));
    let mut doc = serde_json::json!({"version":1,"scope":"nativeRetentionMetadata","tip":tip,
        "missingRequiredExtentsOnPage":0,"rows":[],"next":format!("{tip}/{}", "3".repeat(128))});
    let pinned = format!("v1:1:{}:{legacy}", u64::MAX);
    let request = MaterialCursor::parse(&pinned).unwrap();
    assert!(request.checked_page(doc.clone()).is_err());
    assert_eq!(MaterialCursor::parse("").unwrap().checked_page(doc.clone()).unwrap(), doc);
    doc["generation"] = Value::from(1);
    doc["importEpoch"] = Value::from(u64::MAX);
    assert_eq!(MaterialCursor::parse(&legacy).unwrap().checked_page(doc.clone()).unwrap(), doc);
    assert!(request.checked_page(doc.clone()).is_ok());
    doc["nextPinned"] = Value::from("unexpected");
    assert!(request.checked_page(doc).is_err());
    for prefix in ["v2:1:1:", "v1:0:1:", "v1:1:01:", "v1:1:18446744073709551616:", "v1:1:", "v1:1:1:extra:"] {
        assert!(MaterialCursor::parse(&format!("{prefix}{legacy}")).is_err());
    }
    assert!(MaterialCursor::parse("v1:7:0:").is_err());
}

#[cfg(test)]
#[test]
fn legacy_material_page_reports_only_the_bound_source_pair() {
    let source="1".repeat(128);
    let exec="2".repeat(128);
    let mut doc=serde_json::json!({"version":1,"scope":"nativeRetentionMetadata","tip":"3".repeat(128),
        "missingRequiredExtentsOnPage":1,"rows":[{"claim":"4".repeat(128),"clocked":false,"required":true,
        "original":source,"exec":exec,"missingRequiredExtent":true,"legacyMissingSources":[source,exec]}],"next":null});
    assert!(valid_material_page(&doc,""));
    doc["rows"][0]["legacyMissingSources"]=serde_json::json!([exec,exec]);
    assert!(!valid_material_page(&doc,""));
    doc["rows"][0]["legacyMissingSources"]=serde_json::json!(["5".repeat(128)]);
    assert!(!valid_material_page(&doc,""));
    doc["rows"][0]["legacyMissingSources"]=serde_json::json!([]);
    assert!(!valid_material_page(&doc,""));
}

#[cfg(test)]
#[test]
fn clocked_material_page_requires_both_local_reads_and_matching_hold() {
    let mut doc = serde_json::json!({"version":1,"scope":"nativeRetentionMetadata","tip":"1".repeat(128),
        "missingRequiredExtentsOnPage":1,"rows":[{"claim":"4".repeat(128),"clocked":true,"required":true,
        "originalRead":"available","execRead":"payloadMissing","missingRequiredExtent":true,"legacyMissingSources":[]}],"next":null});
    assert!(valid_material_page(&doc,""));
    doc["rows"][0]["execRead"]=Value::from("nativeExtentMissing");
    assert!(valid_material_page(&doc,""));
    doc["rows"][0]["execRead"]=Value::from("available");
    assert!(!valid_material_page(&doc,""));
    doc["rows"][0]["execRead"]=Value::from("notProbed");
    assert!(!valid_material_page(&doc,""));
    doc["rows"][0].as_object_mut().unwrap().remove("execRead");
    assert!(!valid_material_page(&doc,""));
}


#[cfg(test)]
#[test]
fn material_transfer_observations_separate_inflight_canceled_and_confirmed_imports() {
    let id = "3".repeat(128);
    let mut sample = serde_json::json!({"attempts":2,"inFlight":1,"confirmedImports":0,"unconfirmed":1,
        "latest":{"attempt":2,"importEpoch":0,"tip":id,"claim":id,"source":id,"step":"awaitingBody","confirmed":null}});
    assert_eq!(valid_material_transfers(&sample), Some(true));
    sample["latest"]["confirmed"] = true.into();
    assert_eq!(valid_material_transfers(&sample), Some(false));
    sample["inFlight"] = 0.into();
    sample["confirmedImports"] = 1.into();
    assert_eq!(valid_material_transfers(&sample), Some(false));
    sample["latest"]["step"] = "importing".into();
    assert_eq!(valid_material_transfers(&sample), Some(true));
    sample["unconfirmed"] = u64::MAX.into();
    assert_eq!(valid_material_transfers(&sample), None);
}
