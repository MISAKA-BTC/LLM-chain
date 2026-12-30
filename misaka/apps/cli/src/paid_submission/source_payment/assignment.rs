//! Read-only pre-Case poster quote. Keep this separate from the C payer
//! workflow so it cannot accept an outbox, signing key or submit flag.
use super::super::{CliResult, Ctx, Hash64, error, selected_carriage, wallet, worker_sink};
use misaka_palw_sdk::{
    positive_source::{
        AssignmentRefundCoin, AssignmentRefundFees, AssignmentStatusV2, observed_assignment_refund_quote, plan_assignment_refund,
        plan_assignment_registration, selected_assignment_refund_receipt,
    },
    resident_job::{checked_import, live_publication},
};
use serde_json::json;

#[derive(Debug, clap::Args)]
pub(crate) struct Args {
    /// Exact original Assignment ID.
    #[arg(long)]
    assignment: Hash64,
    /// Recheck a selected refund after restart, without a live fee coin or signing authority.
    #[arg(long, conflicts_with = "fee_txid")]
    paid_txid: Option<Hash64>,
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

pub(crate) async fn run(ctx: &Ctx, args: Args) -> CliResult {
    let node = wallet::connect(ctx).await?;
    let client = &node.client;
    let params = &node.params;
    let session = client.begin_observation("assignment-refund-quote").ok_or_else(|| error("Assignment read limit reached"))?;
    let epoch = checked_import(client, params).await.map_err(error)?;
    let tip = worker_sink(&node).await?;
    let cut = live_publication(client, params, tip).await.map_err(error)?;
    let (view, header) = selected_carriage(&node, tip).await?;
    if cut.import_epoch() != epoch || cut.selected_daa().is_some_and(|daa| daa != header.daa_score) {
        return Err(error("Assignment publication differs from the selected header or import"));
    }
    let report = if let Some(expected) = args.paid_txid {
        let receipt = Box::pin(selected_assignment_refund_receipt(client, params, view, &header, args.assignment, expected, &cut))
            .await
            .map_err(error)?;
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
            "debit":q.debit, "recipient":q.recipient, "continuation":receipt.continuation,
            "sompi":{"worker":q.worker.to_string(),"surplus":q.surplus.to_string(),"returned":q.returned.to_string(),
                "continued":q.continued.to_string(), "spendFee":receipt.spend_fee.to_string(),
                "registrationGross":gross.to_string(), "metadataIncluded":receipt.metadata_fee.to_string(),
                "combinedFees":total.to_string()},
            "status":"selected", "finalityChecked":false, "spendingAuthorized":false,
            "submissionAuthorized":false,"fullSettlementAuthorized":false
        })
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
                let (draft, plan) =
                    Box::pin(plan_assignment_registration(client, params, &view, &header, args.assignment, &cut, fees, point, cap))
                        .await
                        .map_err(error)?;
                let gross = plan.gross_fee();
                let total = gross.checked_add(fees.spend_fee).ok_or_else(|| error("combined fees overflow"))?;
                (
                    draft,
                    Some(json!({
                        "feeInput":point, "grossFeeSompi":gross.to_string(), "grossCapSompi":cap.to_string(),
                        "changeSompi":plan.change().to_string(), "includesMetadata":true,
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
                "successorRegistrationBodyChecked": d.registration.is_some(),
                "registrationFeesReplayed": false, "registrationCarrierReplayed": false,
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
        || worker_sink(&node).await? != tip
        || checked_import(client, params).await.map_err(error)? != epoch
        || !client.same_read_session(&session)
    {
        return Err(error("Assignment selection or import changed during the read. Repeat the quote"));
    }
    println!("{report}");
    Ok(())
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
