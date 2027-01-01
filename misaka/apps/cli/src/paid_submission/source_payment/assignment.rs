//! Read-only pre-Case poster quote or joined prover account. Keep this separate from the C payer
//! workflow so it cannot accept an outbox, signing key or submit flag.
use super::super::{CliResult, Ctx, Hash64, error, selected_carriage, wallet, worker_sink};
use kaspa_consensus_core::tx::{Transaction, UtxoEntry};
use misaka_palw_sdk::{
    positive_source::{
        AssignmentRefundCoin, AssignmentRefundFees, AssignmentRefundReceipt, AssignmentStatusV2, SavedAssignmentRegistration,
        observed_assignment_join, observed_assignment_refund_quote, plan_assignment_refund, plan_assignment_registration,
        resume_assignment_refund, selected_assignment_refund_receipt, source_history_unavailable,
    },
    resident_job::{checked_import, live_publication},
};
use serde_json::json;
use std::path::{Path, PathBuf};

#[derive(Debug, clap::Args)]
pub(crate) struct Args {
    /// Exact original Assignment ID.
    #[arg(long)]
    assignment: Hash64,
    /// Inspect a personal J account using its original op13 transaction.
    /// Reports recorded balances and the live cursor, never payment authority.
    #[arg(long, group = "assignment_receipt", conflicts_with_all = ["fee_txid", "paid_txid", "saved_registration"])]
    join_txid: Option<Hash64>,
    /// Recheck a selected refund after restart, without a live fee coin or signing authority.
    #[arg(long, group = "assignment_receipt", conflicts_with = "fee_txid")]
    paid_txid: Option<Hash64>,
    /// Observe again only while the historical bodies for --join-txid or
    /// --paid-txid are unavailable. No signing, dispatch or quote renewal.
    #[arg(long, requires = "assignment_receipt", value_parser = clap::value_parser!(u16).range(0..=600))]
    follow_seconds: Option<u16>,
    /// Also price a cooperative return using this separate poster-owned fee coin.
    #[arg(long, requires_all = ["fee_index", "fee_sompi", "max_metadata_fee_sompi"])]
    fee_txid: Option<Hash64>,
    #[arg(long, requires = "fee_txid")]
    fee_index: Option<u32>,
    /// Exact external fee. Dust change is never added to this amount.
    #[arg(long, requires = "fee_txid", value_parser = clap::value_parser!(u64).range(1..))]
    fee_sompi: Option<u64>,
    /// Separate maximum R2 metadata cost in sompi. Does not fund registration.
    #[arg(long, requires = "fee_txid", value_parser = clap::value_parser!(u64).range(1..))]
    max_metadata_fee_sompi: Option<u64>,
    /// Also price the separately funded registration before either consent.
    #[arg(long, requires_all = ["fee_txid", "registration_index", "max_registration_fee_sompi"])]
    registration_txid: Option<Hash64>,
    #[arg(long, requires = "registration_txid")]
    registration_index: Option<u32>,
    /// Gross cap including metadata. The carrier may not reuse either refund input.
    #[arg(long, requires = "registration_txid", value_parser = clap::value_parser!(u64).range(1..))]
    max_registration_fee_sompi: Option<u64>,
    /// File containing the saved signed op14 as canonical Borsh hex. Use
    /// with the original registration input and cap, or with --paid-txid.
    #[arg(long, requires = "registration_entry_hex")]
    saved_registration: Option<PathBuf>,
    /// Original entryHex from the registration quote, including DAA and coinbase flag.
    #[arg(long, requires = "saved_registration")]
    registration_entry_hex: Option<String>,
    /// Check this signed op12 (Borsh hex file) against the pending or paid
    /// return. Required for --paid-txid when supplying saved originals.
    #[arg(long, requires = "saved_registration")]
    saved_refund: Option<PathBuf>,
}

struct Originals {
    registration: Transaction,
    entry: UtxoEntry,
    payment: Option<Transaction>,
}

fn packet(path: &Path) -> Result<Transaction, crate::CliError> {
    let bytes = super::signing_journal::read_bytes(path, super::LIMIT)?.ok_or_else(|| error("missing signed Assignment packet"))?;
    let text = std::str::from_utf8(&bytes).map_err(error)?.trim_end();
    if text.len() % 2 != 0 {
        return Err(error("truncated Assignment packet"));
    }
    super::decode(text)
}

fn entry_hex(entry: &UtxoEntry) -> Result<String, crate::CliError> {
    Ok(faster_hex::hex_string(&borsh::to_vec(entry).map_err(error)?))
}

fn original_entry(hex: &str) -> Result<UtxoEntry, crate::CliError> {
    if hex.is_empty() || hex.len() % 2 != 0 || hex.len() > super::LIMIT {
        return Err(error("invalid Assignment registration input"));
    }
    let mut bytes = vec![0u8; hex.len() / 2];
    faster_hex::hex_decode(hex.as_bytes(), &mut bytes).map_err(error)?;
    let entry = borsh::from_slice(&bytes).map_err(error)?;
    if entry_hex(&entry)? != hex {
        return Err(error("noncanonical Assignment registration input"));
    }
    Ok(entry)
}

impl Originals {
    fn load(args: &Args) -> Result<Option<Self>, crate::CliError> {
        let Some(path) = &args.saved_registration else {
            if args.saved_refund.is_some() || args.registration_entry_hex.is_some() {
                return Err(error("missing saved op14"));
            }
            return Ok(None);
        };
        let original = Self {
            registration: packet(path)?,
            entry: original_entry(
                args.registration_entry_hex.as_deref().ok_or_else(|| error("missing original registration input"))?,
            )?,
            payment: args.saved_refund.as_deref().map(packet).transpose()?,
        };
        if let Some(expected) = args.paid_txid {
            if original.payment.as_ref().map(Transaction::id) != Some(expected) {
                return Err(error("the saved op12 must match --paid-txid"));
            }
        } else {
            let [input] = original.registration.inputs.as_slice() else {
                return Err(error("expected a single registration input"));
            };
            let point = input.previous_outpoint;
            if args.registration_txid != Some(point.transaction_id) || args.registration_index != Some(point.index) {
                return Err(error("specify the exact fee input of the saved registration"));
            }
        }
        Ok(Some(original))
    }
}

fn observation(coin: &AssignmentRefundCoin) -> (bool, serde_json::Value) {
    use AssignmentRefundCoin::*;
    let (status, daa) = match coin {
        Matched { virtual_daa, .. } => ("matched", Some(*virtual_daa)),
        Mismatch { virtual_daa } => ("mismatch", Some(*virtual_daa)),
        Absent { virtual_daa } => ("absent", Some(*virtual_daa)),
        Unavailable => ("unavailable", None),
        Unconfirmed => ("unconfirmed", None),
    };
    let mut value = json!({
        "source":"getPalwAcceptanceReads", "stateAt":"virtual", "status":status,
        "virtualDaa":daa.map(|n| n.to_string())
    });
    if let Matched { entry, .. } = coin {
        value["amountSompi"] = json!(entry.amount.to_string());
        value["fundingDaa"] = json!(entry.block_daa_score.to_string());
    }
    (daa.is_some(), value)
}

fn closure_receipt(quote: &kaspa_consensus_core::palw_state_v2::UnusedAssignmentRefundQuoteV2) -> serde_json::Value {
    let origin = quote.receipt.origin;
    json!({
        "digest":Hash64::from_bytes(quote.receipt.digest.0), "acceptedDaa":origin.accepted_daa.to_string(),
        "acceptedBlueScore":origin.accepted_blue_score.to_string(),
        "acceptingBlock":Hash64::from_bytes(origin.accepting_block.0),
        "carrierBlock":Hash64::from_bytes(origin.carrier_block.0),
        "transaction":Hash64::from_bytes(origin.carrier_transaction.0),
        "txOrdinal":origin.accepted_tx_ordinal, "eventOrdinal":origin.event_ordinal
    })
}

enum MissingHistory {
    Join(Hash64),
    Refund(Hash64),
}

impl MissingHistory {
    // Name only the requested transaction. No receipt, balances or
    // successful checks can be inferred from an incomplete read.
    fn report(self, assignment: Hash64) -> serde_json::Value {
        let (account, kind, tx) = match self {
            Self::Join(tx) => ("J", "selectedAssignmentJoin", tx),
            Self::Refund(tx) => ("A", "selectedAssignmentRefund", tx),
        };
        let mut report = json!({
            "kind":kind,"readOnly":true,"account":account,"assignment":assignment,
            "status":"held","reason":"paymentHistoryUnavailable","requestedTransaction":tx,
            "signingAuthorized":false,"spendingAuthorized":false,
            "submissionAuthorized":false,"fullSettlementAuthorized":false
        });
        if let Self::Join(_) = self {
            report["joinTransaction"] = json!(tx);
        }
        report
    }
}

pub(crate) async fn run(ctx: &Ctx, args: Args) -> CliResult {
    use std::time::Duration;
    use tokio::time::Instant;
    // Pin saved originals once. Never reload a substituted file on retry.
    let originals = Originals::load(&args)?;
    let node = wallet::connect(ctx).await?;
    let deadline = Instant::now() + Duration::from_secs(args.follow_seconds.unwrap_or(0).into());
    loop {
        let (report, retry) = Box::pin(observe(&node, &args, originals.as_ref())).await?;
        println!("{report}");
        if !retry || Instant::now() >= deadline {
            break;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
        if Instant::now() > deadline {
            break;
        }
    }
    Ok(())
}

async fn observe(
    node: &wallet::NodeView,
    args: &Args,
    originals: Option<&Originals>,
) -> Result<(serde_json::Value, bool), crate::CliError> {
    let client = &node.client;
    let params = &node.params;
    let session = client.begin_observation("assignment-refund-quote").ok_or_else(|| error("Assignment read limit reached"))?;
    let epoch = checked_import(client, params).await.map_err(error)?;
    let tip = worker_sink(node).await?;
    let cut = live_publication(client, params, tip).await.map_err(error)?;
    let (view, header) = selected_carriage(node, tip).await?;
    if cut.import_epoch() != epoch || cut.selected_daa().is_some_and(|daa| daa != header.daa_score) {
        return Err(error("Assignment publication differs from the selected header or import"));
    }
    let mut retry = false;
    let mut unavailable = |missing: MissingHistory| {
        retry = true;
        let mut report = missing.report(args.assignment);
        report["network"] = json!(params.net.to_string());
        report["genesis"] = json!(params.genesis.hash);
        report["selectedBlock"] = json!(tip);
        report["importEpoch"] = json!(epoch.map(|e| e.to_string()));
        report["virtualGeneration"] = json!(cut.virtual_generation().map(|g| g.to_string()));
        report
    };
    let report = if let Some(join) = args.join_txid {
        match Box::pin(observed_assignment_join(client, params, &view, &header, args.assignment, &cut, join)).await {
            Err(e) if source_history_unavailable(&e) => unavailable(MissingHistory::Join(join)),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => json!({
                "kind":"selectedAssignmentJoin", "readOnly":true, "account":"J", "assignment":args.assignment,
                "joinTransaction":join, "status":"held", "reason":"selectedJoinHistoryUnconfirmed",
                "network":params.net.to_string(), "genesis":params.genesis.hash, "selectedBlock":tip,
                "importEpoch":epoch.map(|e| e.to_string()), "virtualGeneration":cut.virtual_generation().map(|g|g.to_string()),
                "signingAuthorized":false, "spendingAuthorized":false, "submissionAuthorized":false, "fullSettlementAuthorized":false
            }),
            Err(e) => return Err(error(e)),
            Ok(account) => {
                let (checked, live) = account.current.as_ref().map_or((false, serde_json::Value::Null), |(_, coin)| observation(coin));
                let origin = account.joined;
                let partials = account.partial_payments.as_ref().map(|rows| {
                    rows.iter()
                        .map(|line| {
                            json!({
                                "transaction":Hash64::from_bytes(line.origin.carrier_transaction.0),
                                "acceptedDaa":line.origin.accepted_daa.to_string(), "ordinal":line.ordinal.to_string(),
                                "recipient":Hash64::from_bytes(line.recipient.0), "amountSompi":line.amount.to_string(),
                                "receipt":Hash64::from_bytes(line.receipt.digest.0)
                            })
                        })
                        .collect::<Vec<_>>()
                });
                let point =
                    |p: kaspa_consensus_core::tx::TransactionOutpoint| json!({"transaction":p.transaction_id, "index":p.index});
                let full = account.full.as_ref().map(|payment| {
                    let services = payment
                        .services
                        .iter()
                        .map(|(receipt, n)| {
                            json!({
                                "kind":if *receipt==payment.admission {"admission"} else {"retention"},
                                "receipt":Hash64::from_bytes(receipt.digest.0),
                                "transaction":Hash64::from_bytes(receipt.origin.carrier_transaction.0),
                                "recipient":payment.worker, "amountSompi":n.to_string()
                            })
                        })
                        .collect::<Vec<_>>();
                    json!({
                        "transaction":Hash64::from_bytes(payment.at.carrier_transaction.0),
                        "acceptingBlock":Hash64::from_bytes(payment.at.accepting_block.0),
                        "carrierBlock":Hash64::from_bytes(payment.at.carrier_block.0),
                        "acceptedDaa":payment.at.accepted_daa.to_string(),"orderedCarrierIndex":payment.ordered_carrier_index,
                        "debit":point(payment.debit),"serviceOutputs":services,"externalFeeSompi":payment.external_fee.to_string(),
                        "refund":{"recipient":account.owner,"totalSompi":payment.returned.to_string(),
                            "feeSompi":payment.fee_refund.to_string(),"capitalSompi":payment.capital_refund.to_string(),
                            "surplusSompi":payment.surplus_refund.to_string()},
                        "originalRefundBeforeDaa":payment.original_refund_before_daa.map(|n|n.to_string()),
                        "originalRefundBoundChecked":payment.original_refund_before_daa.is_some(),
                        "withinOriginalRefundWindow":payment.within_original_refund_window,
                        "withinRelayServiceWindow":payment.within_relay_service_window,
                        "metadataCheckWindow":payment.metadata_check_window.map(|(start,end)|json!({"fromDaa":start.to_string(),"beforeDaa":end.to_string()})),
                        "initialRelayChecked":true,"sponsorInputs":payment.sponsor_inputs, "registeredSponsorInputs":payment.registered_sponsor_inputs,
                        "sponsorScriptsChecked":payment.sponsor_inputs!=0,"sponsorReservationOverlayReplayed":false,
                        "inputMaturityAndSequenceChecked":true,"storageMassChecked":true,
                        "relaySignatureChecked":true,"eligibilityReplayed":false,"metadataPerformanceReplayed":false
                    })
                });
                json!({
                    "kind":"selectedAssignmentJoin", "readOnly":true, "account":"J", "assignment":args.assignment, "joinTransaction":join, "status":"observed",
                    "network":params.net.to_string(), "genesis":params.genesis.hash,
                    "selectedBlock":tip, "selectedDaa":header.daa_score.to_string(),
                    "stateAt":"selectedParent", "committedBlock":view.parent, "committedDaa":view.parent_daa.to_string(),
                    "committedRoot":view.committed_root, "stateRoot":view.state_root,
                    "importEpoch":epoch.map(|e| e.to_string()), "virtualGeneration":cut.virtual_generation().map(|g|g.to_string()),
                    "proverBond":point(account.bond), "retired":account.retired, "payerPayload":account.owner,
                    "original":point(account.original), "joinSignatureChecked":true, "orderedCarrierIndex":account.ordered_carrier_index,
                    "acceptingBlock":Hash64::from_bytes(origin.accepting_block.0),
                    "carrierBlock":Hash64::from_bytes(origin.carrier_block.0),
                    "acceptedDaa":origin.accepted_daa.to_string(), "txOrdinal":origin.accepted_tx_ordinal,
                    "current":account.current.as_ref().map(|(p, _)|point(*p)),
                    "lastSettlement":account.last.map(|o| Hash64::from_bytes(o.carrier_transaction.0)),
                    "sompi":{"initial":account.initial.to_string(), "remaining":account.remaining.to_string(),
                        "servicePaidOnLedger":account.service_paid.to_string(), "earnedServiceDue":account.earned_due.to_string(),
                        "liabilityFloor":account.liability_floor.to_string()},
                    "liveUtxoChecked":checked, "liveUtxo":live, "partialServiceOutputs":partials, "fullPaymentLinesVerified":full.is_some(),"full":full,
                    "signingAuthorized":false, "spendingAuthorized":false, "submissionAuthorized":false, "fullSettlementAuthorized":false
                })
            }
        }
    } else if let Some(expected) = args.paid_txid {
        let receipt = if let Some(saved) = originals {
            Box::pin(AssignmentRefundReceipt::from_saved(
                client,
                params,
                view,
                &header,
                args.assignment,
                &cut,
                &saved.registration,
                &saved.entry,
                saved.payment.as_ref().ok_or_else(|| error("missing saved refund"))?,
            ))
            .await
        } else {
            Box::pin(selected_assignment_refund_receipt(client, params, view, &header, args.assignment, expected, &cut)).await
        };
        match super::receipt::history(receipt)? {
            None => unavailable(MissingHistory::Refund(expected)),
            Some(receipt) => {
                let q = receipt.quote;
                let at = receipt.payment;
                let gross = receipt.registration_fee;
                let total = gross.checked_add(receipt.spend_fee).ok_or_else(|| error("combined fees overflow"))?;
                json!({
                    "kind":"selectedAssignmentRefund", "account":"A", "readOnly":true,
                    "network":params.net.to_string(), "genesis":params.genesis.hash,
                    "assignment":args.assignment, "selectedBlock":tip, "selectedDaa":header.daa_score.to_string(),
                    "importEpoch":epoch.map(|n| n.to_string()), "virtualGeneration":cut.virtual_generation().map(|g|g.to_string()),
                    "predecessorRoot":receipt.predecessor_root, "paymentRoot":receipt.payment_root,
                    "transaction":expected, "acceptedDaa":at.accepted_daa.to_string(), "txOrdinal":at.accepted_tx_ordinal,
                    "acceptingBlock":Hash64::from_bytes(at.accepting_block.0), "carrierBlock":Hash64::from_bytes(at.carrier_block.0),
                    "registration":Hash64::from_bytes(receipt.registration.carrier_transaction.0),
                    "registrationDaa":receipt.registration.accepted_daa.to_string(),
                    "closure":Hash64::from_bytes(q.receipt.origin.carrier_transaction.0),
                    "closureReceipt":closure_receipt(&q), "closeBodyChecked":true, "signedControlsReplayed":false,
                    "originalRefundBeforeDaa":receipt.original_refund_before_daa.map(|n|n.to_string()),
                    "originalRefundBoundChecked":receipt.original_refund_before_daa.is_some(),
                    "debit":q.debit, "recipient":q.recipient, "continuation":receipt.continuation,
                    "sompi":{"worker":q.worker.to_string(),"surplus":q.surplus.to_string(),"returned":q.returned.to_string(),
                        "continued":q.continued.to_string(), "spendFee":receipt.spend_fee.to_string(),
                        "registrationGross":gross.to_string(), "metadataIncluded":receipt.metadata_fee.to_string(),
                        "combinedFees":total.to_string()},
                    "savedOriginalsChecked":originals.is_some(),
                    "status":"selected", "finalityChecked":false, "spendingAuthorized":false,
                    "submissionAuthorized":false,"fullSettlementAuthorized":false
                })
            }
        }
    } else {
        let (quote, coin, draft) = if let Some(txid) = args.fee_txid {
            let fees = AssignmentRefundFees {
                point: kaspa_consensus_core::tx::TransactionOutpoint::new(
                    txid,
                    args.fee_index.ok_or_else(|| error("missing fee index"))?,
                ),
                spend_fee: args.fee_sompi.ok_or_else(|| error("missing spend fee"))?,
                metadata_cap: args.max_metadata_fee_sompi.ok_or_else(|| error("missing R2 metadata cap"))?,
            };
            let (d, registration) = if let Some(id) = args.registration_txid {
                let point = kaspa_consensus_core::tx::TransactionOutpoint::new(
                    id,
                    args.registration_index.ok_or_else(|| error("missing registration index"))?,
                );
                let cap = args.max_registration_fee_sompi.ok_or_else(|| error("missing gross registration cap"))?;
                let (draft, gross, change, entry) = if let Some(saved) = originals {
                    let original = SavedAssignmentRegistration { signed: &saved.registration, entry: &saved.entry, gross_cap: cap };
                    let spend =
                        Box::pin(resume_assignment_refund(client, params, &view, &header, args.assignment, &cut, fees, original))
                            .await
                            .map_err(error)?;
                    if let Some(signed) = &saved.payment {
                        spend.verify_payer_spend(signed).map_err(error)?;
                    }
                    let gross = spend.registration_gross_fee().map_err(error)?;
                    let change = saved.registration.outputs.first().map_or(0, |o| o.value);
                    (spend.into_draft(), gross, change, entry_hex(&saved.entry)?)
                } else {
                    let (draft, plan) = Box::pin(plan_assignment_registration(
                        client,
                        params,
                        &view,
                        &header,
                        args.assignment,
                        &cut,
                        fees,
                        point,
                        cap,
                    ))
                    .await
                    .map_err(error)?;
                    (draft, plan.gross_fee(), plan.change(), entry_hex(plan.entry())?)
                };
                let total = gross.checked_add(fees.spend_fee).ok_or_else(|| error("combined fees overflow"))?;
                (
                    draft,
                    Some(json!({
                        "feeInput":point, "grossFeeSompi":gross.to_string(), "grossCapSompi":cap.to_string(),
                        "changeSompi":change.to_string(), "includesMetadata":true,
                        "entryHex":entry, "selectedRegistrationChecked": originals.is_some(),
                        "combinedFeesSompi": total.to_string()
                    })),
                )
            } else {
                let draft = Box::pin(plan_assignment_refund(client, params, &view, &header, args.assignment, &cut, fees))
                    .await
                    .map_err(error)?;
                (draft, None)
            };
            let t = &d.successor;
            let details = json!({
                "unsignedTransactionId": d.spend.id(),
                "feeInput": fees.point, "feeInputSompi": d.fee_entry.amount.to_string(),
                "feeSompi": fees.spend_fee.to_string(),
                "changeSompi": d.spend.outputs.get(2).map_or(0, |o| o.value).to_string(),
                "storageMass": d.spend.mass().to_string(),
                "continuationIndex": t.funding_outpoint.index,
                "successorTerms": Hash64::from_bytes(t.id().0),
                "registrationAtCommittedParent": d.registration,
                "registrationQuote": registration,
                "depositOutputChecked": true, "closeBodyChecked": true,
                "originalRegistrationBodyChecked": true,
                "originalRefundBeforeDaa":d.original_refund_before_daa.map(|n|n.to_string()),
                "originalRefundBoundChecked":d.original_refund_before_daa.is_some(),
                "successorRegistrationBodyChecked": d.registration.is_some(),
                "registrationFeesReplayed": originals.is_some(), "registrationCarrierReplayed": originals.is_some(),
                "savedRefundSignatureChecked":originals.as_ref().is_some_and(|saved|saved.payment.is_some()),
                "metadataFeeSompi": d.metadata.fee.to_string(),
                "metadataCapSompi": fees.metadata_cap.to_string(),
                "registerBeforeDaa": t.register_before_daa.to_string(),
                "fundingBeforeDaa": t.funding_admission_before_daa.to_string(),
                "custodyUntilDaa": t.custody_until_daa.to_string(),
            });
            (d.quote, AssignmentRefundCoin::Matched { entry: d.debit_entry, virtual_daa: d.virtual_daa }, Some(details))
        } else {
            let (quote, coin) =
                observed_assignment_refund_quote(client, params, &view, &header, args.assignment, &cut).await.map_err(error)?;
            (quote, coin, None)
        };
        let (checked, live) = observation(&coin);
        let reason = match quote.status {
            AssignmentStatusV2::Cancelled => "cancelled",
            AssignmentStatusV2::ExpiredUnconsumed => "expiredUnconsumed",
            _ => return Err(error("Assignment has no selected unused closure")),
        };
        json!({
            "kind":"unusedAssignmentRefundQuote", "readOnly":true, "account":"A", "assignment":args.assignment,
            "network":params.net.to_string(), "genesis":params.genesis.hash,
            "selectedBlock":tip, "selectedDaa":header.daa_score.to_string(),
            "stateAt":"selectedParent", "committedBlock":view.parent, "committedDaa":view.parent_daa.to_string(),
            "committedRoot":view.committed_root, "stateRoot":view.state_root,
            "importEpoch":epoch.map(|e| e.to_string()), "virtualGeneration":cut.virtual_generation().map(|g|g.to_string()),
            "reason":reason, "beforeDaa":quote.before_daa.to_string(),
            "receipt":closure_receipt(&quote),
            "debit":quote.debit, "recipient":quote.recipient,
            "sompi":{"worker":quote.worker.to_string(),"surplus":quote.surplus.to_string(),
                     "returned":quote.returned.to_string(),"continued":quote.continued.to_string()},
            "liveUtxoChecked":checked, "liveUtxo":live, "signedControlsReplayed":false, "signingAuthorized":false, "spendingAuthorized":false,
            "submissionAuthorized":false, "fullSettlementAuthorized":false, "cooperativeDraft":draft
        })
    };
    if live_publication(client, params, tip).await.map_err(error)? != cut
        || worker_sink(node).await? != tip
        || checked_import(client, params).await.map_err(error)? != epoch
        || !client.same_read_session(&session)
    {
        return Err(error("Assignment selection or import changed during the read. Repeat the quote"));
    }
    Ok((report, retry))
}

#[cfg(test)]
#[test]
fn assignment_refund_quote_requires_one_exact_id_and_has_no_payment_controls() {
    use clap::Parser;
    let h = Hash64::from_u64_word(1).to_string();
    let args = ["misaka", "palw", "assignment-refund-quote", "--assignment", &h];
    assert!(crate::Cli::try_parse_from(args).is_ok());
    assert!(crate::Cli::try_parse_from(args[..3].iter().copied()).is_err());
    for option in ["--assignment", "--grant", "--payer-key-file", "--journal"] {
        assert!(crate::Cli::try_parse_from(args.into_iter().chain([option, &h])).is_err());
    }
    assert!(crate::Cli::try_parse_from(args.into_iter().chain(["--submit"])).is_err());
    assert!(crate::Cli::try_parse_from(args.into_iter().chain(["--series"])).is_err());
}

#[cfg(test)]
#[test]
fn assignment_coin_observation_distinguishes_absence_from_incomplete_reads() {
    use AssignmentRefundCoin::*;
    for (coin, status) in [(Unavailable, "unavailable"), (Unconfirmed, "unconfirmed")] {
        let (checked, read) = observation(&coin);
        assert!(!checked);
        assert_eq!(read["status"], status);
        assert!(read["virtualDaa"].is_null());
    }
    for (coin, status) in [(Absent { virtual_daa: 93 }, "absent"), (Mismatch { virtual_daa: 93 }, "mismatch")] {
        let (checked, read) = observation(&coin);
        assert!(checked);
        assert_eq!(read["status"], status);
        assert_eq!(read["virtualDaa"], "93");
        assert!(read.get("amountSompi").is_none());
    }
}

#[cfg(test)]
#[test]
fn assignment_draft_requires_an_explicit_fee_coin_amount_and_metadata_cap_together() {
    use clap::Parser;
    let h = Hash64::from_u64_word(1).to_string();
    let args = ["misaka", "palw", "assignment-refund-quote", "--assignment", &h];
    let limits = ["--fee-txid", &h, "--fee-index", "0", "--fee-sompi", "1000000", "--max-metadata-fee-sompi", "50000"];
    let parse = |flags: &[&str]| crate::Cli::try_parse_from(args.into_iter().chain(flags.iter().copied())).is_ok();
    assert!(parse(&limits));
    for i in 0..4 {
        let mut partial = limits.to_vec();
        partial.drain(i * 2..i * 2 + 2);
        assert!(!parse(&partial));
    }
    for i in [5, 7] {
        let mut zero = limits;
        zero[i] = "0";
        assert!(!parse(&zero));
    }
}

#[cfg(test)]
#[test]
fn assignment_registration_quote_requires_the_refund_and_a_bounded_third_input() {
    use clap::Parser;
    let h = Hash64::from_u64_word(1).to_string();
    let args = ["misaka", "palw", "assignment-refund-quote", "--assignment", &h];
    let spend = ["--fee-txid", &h, "--fee-index", "0", "--fee-sompi", "1000000", "--max-metadata-fee-sompi", "50000"];
    let mut registration = ["--registration-txid", &h, "--registration-index", "1", "--max-registration-fee-sompi", "200000"];
    let parse = |flags: &[&str]| crate::Cli::try_parse_from(args.into_iter().chain(spend).chain(flags.iter().copied())).is_ok();
    assert!(parse(&registration));
    assert!(crate::Cli::try_parse_from(args.into_iter().chain(registration)).is_err());
    for i in 0..3 {
        let mut missing = registration.to_vec();
        missing.drain(i * 2..i * 2 + 2);
        assert!(!parse(&missing));
    }
    registration[5] = "0";
    assert!(!parse(&registration));
}

#[cfg(test)]
#[test]
fn selected_assignment_receipt_cannot_mix_a_paid_id_with_a_fresh_spend_or_submission() {
    use clap::Parser;
    let a = Hash64::from_u64_word(1).to_string();
    let tx = Hash64::from_u64_word(2).to_string();
    let args = ["misaka", "palw", "assignment-refund-quote", "--assignment", &a, "--paid-txid", &tx];
    assert!(crate::Cli::try_parse_from(args).is_ok());
    let plan = ["--fee-txid", &tx, "--fee-index", "0", "--fee-sompi", "3", "--max-metadata-fee-sompi", "5"];
    assert!(crate::Cli::try_parse_from(args.into_iter().chain(plan)).is_err());
    for option in ["--submit", "--payer-key-file", "--registration-index", "--paid-txid"] {
        assert!(crate::Cli::try_parse_from(args.into_iter().chain([option, "1"])).is_err());
    }
}

#[cfg(test)]
#[test]
fn assignment_resume_pins_the_separate_op14_input_without_granting_delivery() {
    use clap::Parser;
    use kaspa_consensus_core::tx::{TransactionInput, TransactionOutpoint};
    #[derive(Parser)]
    struct TestArgs {
        #[command(flatten)]
        args: Args,
    }
    let h = Hash64::from_u64_word;
    let mut carrier = Transaction::default();
    carrier.inputs.push(TransactionInput::new(TransactionOutpoint::new(h(2), 1), vec![3], 0, 1));
    carrier.finalize();
    let coin = UtxoEntry::new(77, Default::default(), 8, false);
    let entry = entry_hex(&coin).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("op14.hex");
    std::fs::write(&path, super::encode(&carrier).unwrap()).unwrap();
    let file = path.to_str().unwrap();
    let assignment = h(1).to_string();
    let input = h(2).to_string();
    let fee = h(3).to_string();
    let args: [&str; 17] = [
        "quote",
        "--assignment",
        &assignment,
        "--fee-txid",
        &fee,
        "--fee-index",
        "0",
        "--fee-sompi",
        "1",
        "--max-metadata-fee-sompi",
        "5",
        "--registration-txid",
        &input,
        "--registration-index",
        "1",
        "--max-registration-fee-sompi",
        "7",
    ];
    let packet: [&str; 4] = ["--saved-registration", file, "--registration-entry-hex", &entry];
    let parse = |extra: &[&str]| TestArgs::try_parse_from(args.into_iter().chain(extra.iter().copied()));
    let mut request = parse(&packet).unwrap().args;
    let saved = Originals::load(&request).unwrap().unwrap();
    assert_eq!(saved.registration, carrier);
    assert_eq!(saved.entry, coin);
    assert!(saved.payment.is_none());
    request.registration_index = Some(0);
    assert!(Originals::load(&request).is_err());
    assert!(parse(&packet[..2]).is_err());
    assert!(parse(&packet[2..]).is_err());
    assert!(parse(&["--saved-refund", file]).is_err());
    assert!(parse(&["--submit"]).is_err());
    assert!(original_entry(&format!("{entry}00")).is_err());
    let mut paid = Transaction::default();
    paid.finalize();
    let output = tmp.path().join("op12.hex");
    std::fs::write(&output, super::encode(&paid).unwrap()).unwrap();
    let id = paid.id().to_string();
    let paid_args = ["quote", "--assignment", &assignment, "--paid-txid", &id];
    let mut paid_request = TestArgs::try_parse_from(paid_args.into_iter().chain(packet)).unwrap().args;
    assert!(Originals::load(&paid_request).is_err());
    paid_request.saved_refund = Some(output);
    assert_eq!(Originals::load(&paid_request).unwrap().unwrap().payment, Some(paid));
    paid_request.paid_txid = Some(h(4));
    assert!(Originals::load(&paid_request).is_err());
    std::fs::write(&path, "bad").unwrap();
    assert!(Originals::load(&parse(&packet).unwrap().args).is_err());
}

#[cfg(test)]
#[test]
fn assignment_join_observation_cannot_price_sign_or_submit_an_a_return() {
    use clap::Parser;
    let a = Hash64::from_u64_word(1).to_string();
    let join = Hash64::from_u64_word(2).to_string();
    let args = ["misaka", "palw", "assignment-refund-quote", "--assignment", &a, "--join-txid", &join];
    assert!(crate::Cli::try_parse_from(args).is_ok());
    for option in ["--paid-txid", "--join-txid", "--payer-key-file", "--grant"] {
        assert!(crate::Cli::try_parse_from(args.into_iter().chain([option, &join])).is_err());
    }
    let plan = ["--fee-txid", &join, "--fee-index", "0", "--fee-sompi", "3", "--max-metadata-fee-sompi", "5"];
    assert!(crate::Cli::try_parse_from(args.into_iter().chain(plan)).is_err());
    assert!(crate::Cli::try_parse_from(args.into_iter().chain(["--submit"])).is_err());
}

#[cfg(test)]
#[test]
fn assignment_history_follow_is_bounded_and_never_extends_a_live_quote() {
    use clap::Parser;
    let assignment = Hash64::from_u64_word(1).to_string();
    let id = Hash64::from_u64_word(2).to_string();
    let args = ["misaka", "palw", "assignment-refund-quote", "--assignment", &assignment];
    let parse = |extra: &[&str]| crate::Cli::try_parse_from(args.into_iter().chain(extra.iter().copied())).is_ok();
    assert!(!parse(&["--follow-seconds", "5"]));
    for flag in ["--join-txid", "--paid-txid"] {
        assert!(parse(&[flag, &id, "--follow-seconds", "600"]));
        assert!(!parse(&[flag, &id, "--follow-seconds", "601"]));
        assert!(!parse(&[flag, &id, "--follow-seconds", "1", "--submit"]));
    }
}

#[cfg(test)]
#[test]
fn missing_assignment_history_is_not_a_refund_receipt_or_a_new_permission() {
    let h = Hash64::from_u64_word;
    for (kind, account) in [(MissingHistory::Join(h(1)), "J"), (MissingHistory::Refund(h(2)), "A")] {
        let report = kind.report(h(3));
        assert_eq!(report["status"], "held");
        assert_eq!(report["account"], account);
        assert_eq!(report["reason"], "paymentHistoryUnavailable");
        assert_eq!(report.get("joinTransaction").is_some(), account == "J");
        for key in ["signingAuthorized", "spendingAuthorized", "submissionAuthorized", "fullSettlementAuthorized"] {
            assert_eq!(report[key], false);
        }
        for key in ["transaction", "receipt", "sompi", "full", "cooperativeDraft", "continuation"] {
            assert!(report.get(key).is_none());
        }
    }
}
