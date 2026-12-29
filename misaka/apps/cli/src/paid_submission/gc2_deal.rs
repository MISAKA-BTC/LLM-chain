//! Ordinary paid PLAN3 admission and the separately signed and paid GC2DEAL2.
use super::{
    SignedStage, error, gc2_plan,
    signing_journal::{self, Journal, Step},
};
use crate::{CliError, CliResult, node::Ctx, wallet};
use clap::{Subcommand, ValueEnum};
use kaspa_consensus_core::{
    Hash64,
    config::Config,
    palw_native_carriage_v22::NativeCarriageMassParamsV22,
    palw_state_v2::{
        PalwChainStateV2,
        gc2_dealer_funding::{CONSENT_DOMAIN_V2, FundingTerms},
        gc2_dealer_lifecycle::DealerPlan,
    },
    tx::{PopulatedTransaction, Transaction, UtxoEntry},
};
use kaspa_rpc_core::api::rpc::RpcApi;
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87Signature, MLDSA87VerificationKey};
use misaka_cli::paid_hex64::{self, Funding, read};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(clap::Args, Debug)]
pub(crate) struct Args {
    /// Original conditional draft with independently pinned profile and policy openings.
    #[arg(long)]
    draft: PathBuf,
    /// Exact current native SecurityParent on which the new carrier is to be built.
    #[arg(long)]
    parent: Hash64,
    #[command(subcommand)]
    action: Action,
}
#[derive(Subcommand, Debug)]
enum Action {
    /// Quote all seven unsigned PLAN3 stages against the state committed by the selected source header.
    Quote {
        #[arg(long)]
        proposed_acceptance_daa: u64,
    },
    /// Collect the five detached plan approvals, fund the ordinary admission, and optionally submit.
    FundPlan {
        #[arg(long="approval",required=true,num_args=1..)]
        approvals: Vec<PathBuf>,
        #[command(flatten)]
        payment: Payment,
    },
    /// Reopen the selected, paid original plan and display eight seat-specific signer requests.
    Inspect,
    /// Sign one request locally under the exact current parent.
    Sign {
        #[arg(long,value_parser=clap::value_parser!(u8).range(0..=3))]
        seat: u8,
        #[arg(long, value_enum)]
        party: Party,
        #[command(flatten)]
        key: crate::KeyArgs,
        #[arg(long)]
        journal: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Verify all eight detached consents, fund the separate ordinary DEAL2 admission, and optionally submit.
    Fund {
        #[arg(long="approval",required=true,num_args=1..)]
        approvals: Vec<PathBuf>,
        #[command(flatten)]
        payment: Payment,
    },
}
#[derive(clap::Args, Debug)]
struct Payment {
    #[arg(long)]
    funding: PathBuf,
    #[arg(long)]
    journal: PathBuf,
    #[arg(long)]
    out: PathBuf,
    #[arg(long)]
    submit: bool,
}
#[derive(Clone, Copy, Debug, ValueEnum, Serialize, Deserialize, Eq, PartialEq)]
enum Party {
    Dealer,
    Owner,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Approval {
    version: u16,
    profile: Hash64,
    reservation: Hash64,
    plan_transaction: Hash64,
    parent: Hash64,
    seat: u8,
    party: Party,
    message: Hash64,
    signature: String,
}
struct Opening<'a> {
    plan: &'a DealerPlan,
    terms: FundingTerms,
    profile: Hash64,
    plan_tx: Hash64,
    owners: [[u8; 2592]; 4],
}
impl Opening<'_> {
    fn party(&self, seat: u8, party: Party) -> Result<(&[u8; 2592], Hash64), CliError> {
        let i = usize::from(seat);
        let dealer = self
            .plan
            .funding
            .grant
            .holder_keys
            .get(i)
            .ok_or_else(|| error("GC2 dealer seat must be 0..3"))?;
        let owner = &self.owners[i];
        let message = self
            .terms
            .consent_message_v2(
                self.profile,
                i,
                &MLDSA87VerificationKey::new(*dealer),
                &MLDSA87VerificationKey::new(*owner),
            )
            .map_err(error)?;
        Ok((
            if party == Party::Dealer {
                dealer
            } else {
                owner
            },
            message,
        ))
    }
    fn check(&self, a: &Approval) -> Result<[u8; 4627], CliError> {
        let (expected, message) = self.party(a.seat, a.party)?;
        if (
            a.version,
            a.profile,
            a.reservation,
            a.plan_transaction,
            a.parent,
            a.message,
        ) != (
            2,
            self.profile,
            self.terms.reservation,
            self.plan_tx,
            self.terms.parent,
            message,
        ) {
            return Err(error("DEAL2 approval scope differs"));
        }
        let mut signature = [0u8; 4627];
        if a.signature.len() != 2 * signature.len() {
            return Err(error("DEAL2 approval requires exact ML-DSA-87 signature"));
        }
        faster_hex::hex_decode(a.signature.as_bytes(), &mut signature).map_err(error)?;
        ml_dsa_87::portable::verify(
            &MLDSA87VerificationKey::new(*expected),
            message.as_byte_slice(),
            CONSENT_DOMAIN_V2,
            &MLDSA87Signature::new(signature),
        )
        .map_err(|_| error("invalid original GC2DEAL2 party consent"))?;
        Ok(signature)
    }
    fn seal(&self, approvals: &[Approval]) -> Result<Vec<u8>, CliError> {
        if approvals.len() != 8 {
            return Err(error(
                "GC2DEAL2 needs one dealer and one Bond-owner consent for each of four seats",
            ));
        }
        let mut rows = vec![None; 8];
        for a in approvals {
            let sig = self.check(a)?;
            let index = usize::from(a.seat) * 2 + usize::from(a.party == Party::Owner);
            if rows[index].replace(sig).is_some() {
                return Err(error("duplicate GC2DEAL2 approval party/seat"));
            }
        }
        let signatures = rows
            .iter()
            .map(|s| {
                s.as_ref()
                    .ok_or_else(|| error("missing GC2DEAL2 signature"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        self.terms
            .encode_funding_v2(
                self.profile,
                signatures
                    .try_into()
                    .map_err(|_| error("incorrect GC2DEAL2 party count"))?,
            )
            .map_err(error)
    }
}

async fn owners_at(
    node: &wallet::NodeView,
    state: &PalwChainStateV2,
    plan: &DealerPlan,
    parent: Hash64,
    daa: u64,
) -> Result<[[u8; 2592]; 4], CliError> {
    let points = plan
        .terms
        .bonds
        .map(|b| format!("{}:{}", b.0.transaction_id, b.0.index));
    let read = node
        .client
        .get_palw_acceptance_reads(kaspa_rpc_core::GetPalwAcceptanceReadsRequest {
            reserve_blocks: Vec::new(),
            outpoints: points.to_vec(),
        })
        .await
        .map_err(error)?;
    if !read.available || read.sink != parent.to_string() || read.outpoints.len() != 4 {
        return Err(error(
            "GC2 needs the four real principal UTXOs at its pinned sink",
        ));
    }
    let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) =
        &node.params.palw_consensus_mode
    else {
        return Err(error(
            "GC2 original Bond preflight needs native PALW consensus",
        ));
    };
    let mut owners = [[0; 2592]; 4];
    let mut operators = std::collections::BTreeSet::new();
    for (i, bond) in plan.terms.bonds.iter().enumerate() {
        let row = state
            .bond(bond)
            .ok_or_else(|| error("original dealer Bond not in the authenticated carriage"))?;
        let utxo = &read.outpoints[i];
        let owner: [u8; 2592] = row
            .pubkey
            .as_slice()
            .try_into()
            .map_err(|_| error("invalid selected Bond owner key extent"))?;
        let spk = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(
            &kaspa_hashes::blake2b_512_address_payload(&owner).as_bytes(),
        );
        if !kaspa_consensus_core::palw_state_v2::palw_bond_may_take_work_v2(
            row,
            bundle.state.min_collateral_sompi(),
        ) || kaspa_consensus_core::palw_state_v2::palw_bond_headroom_v1(
            state,
            &bundle.state,
            bond,
            daa,
            None,
        ) < u128::from(plan.funding.policy.dealer_principal)
            || !operators.insert(row.operator_id)
            || row.operator_id == Hash64::default()
            || utxo.outpoint != points[i]
            || !utxo.present
            || utxo.amount < row.collateral
            || utxo.amount < plan.funding.policy.dealer_principal
            || utxo.script_version != spk.version()
            || utxo.script_hex != faster_hex::hex_string(spk.script())
            || utxo.is_coinbase
                && utxo
                    .block_daa_score
                    .checked_add(node.params.coinbase_maturity())
                    .is_none_or(|m| m > daa)
        {
            return Err(error(
                "GC2 original principal is absent, immature, duplicated, or has a different owner",
            ));
        }
        owners[i] = owner;
    }
    Ok(owners)
}

pub(crate) async fn run(ctx: &Ctx, args: Args) -> CliResult {
    let params = gc2_plan::local_params(ctx)?;
    let (plan, profile, selected) = gc2_plan::conditional_draft(&args.draft, &params)?;
    if let (Some(selected), Action::Quote { proposed_acceptance_daa }) = (selected, &args.action) {
        let quote = gc2_plan::current_quote(ctx, &params, Some(args.parent), (&plan).into(), profile,
            *proposed_acceptance_daa, selected.version).await?;
        println!("{}", serde_json::json!({"quote": quote, "matchesDraft": quote.commitment == selected.commitment}));
        return Ok(());
    }
    let node = wallet::connect(ctx).await?;
    if node.params.consensus_params_id() != params.consensus_params_id()
        || node.params.consensus_schedule_id() != params.consensus_schedule_id() {
        return Err(error("local GC2 configuration changed after draft review"));
    }
    let (view, head) = super::mad2_intake_carriage(&node, args.parent).await?;
    let grant = &plan.funding.grant;
    if node
        .params
        .isolated_gc2_profile_at(head.daa_score)
        .is_none_or(|p| p.id() != profile || p.manifest().version != 2)
        || head.blue_score >= grant.exchange_from_blue
        || head.daa_score >= grant.round.release_from_daa
        || view
            .state
            .gc2_consensus_fault_receipt(profile)
            .map_err(error)?
            .is_some()
    {
        return Err(error(
            "GC2 funded admission is outside its active profile, Court state or signed schedule",
        ));
    }
    if matches!(&args.action, Action::Quote { .. } | Action::FundPlan { .. }) {
        if plan.terms.parent != args.parent {
            return Err(error(
                "five-party PLAN3 consent names a different source parent",
            ));
        }
        // New agreements use their own signed parent. DEAL2 below reopens the
        // immutable selected PLAN3, including plans signed before this change.
        let active = node.params.isolated_gc2_profile_at(head.daa_score)
            .ok_or_else(|| error("PLAN3 source parent has no active isolated profile"))?;
        let Some(kaspa_consensus_core::palw_tb1::common_role::RoleSource::Common(cohort)) =
            kaspa_consensus_core::palw_tb1::common_role::RoleSource::selected(&view.state).map_err(error)? else {
                return Err(error("PLAN source has no selected common cohort"));
            };
        if view.state.gc2_capacity().map_err(error)? != active.capacity_at(head.daa_score) {
            return Err(error("PLAN source capacity differs from its authenticated state"));
        }
        let expected = kaspa_consensus_core::palw_gc2::shared_court_schedule::funding_policy_id_for_cohort(
            active, head.daa_score, cohort.epoch_number, cohort.assignment,
        ).map_err(error)?;
        if plan.terms.capacity_policy != expected {
            return Err(error("PLAN3 differs from the capacity policy of its signed source parent"));
        }
    }
    if let Action::Quote { proposed_acceptance_daa } = &args.action {
        if *proposed_acceptance_daa < head.daa_score || *proposed_acceptance_daa >= grant.round.release_from_daa {
            return Err(error("PLAN3 quote acceptance clock is outside the selected source and release"));
        }
        let placements = view.state.preview_shared_dealer_plan(
            &node.params, &plan.funding.policy, &plan.terms.stages, *proposed_acceptance_daa, grant.exchange_until_blue,
        ).map_err(error)?;
        if super::worker_sink(&node).await? != args.parent {
            return Err(error("selected source changed during the unsigned PLAN3 quote"));
        }
        println!("{}", serde_json::json!({
            "signedSource": args.parent, "authenticatedStateAfter": view.parent, "committedStateRoot": view.committed_root,
            "sourceDaa": head.daa_score, "proposedAcceptanceDaa": proposed_acceptance_daa, "slot": grant.round.slot,
            "capacityPolicy": plan.terms.capacity_policy, "reservation": plan.terms.reservation, "placements": placements,
            "selectedAdmission": false,
        }));
        return Ok(());
    }
    let owners = owners_at(&node, &view.state, &plan, args.parent, head.daa_score).await?;
    if let Action::FundPlan { approvals, payment } = args.action {
        if let Some(selected) = selected {
            let quote = gc2_plan::selected_quote(&node.client, &node.params, args.parent, (&plan).into(), profile, selected.accepted_daa, selected.version).await?;
            quote.authorize(selected)?;
        }
        let packet = gc2_plan::seal_conditional(&args.draft, &approvals, &plan, profile, selected)?;
        return pay(
            ctx,
            &node,
            &view,
            &plan,
            profile,
            args.parent,
            packet,
            &payment,
        )
        .await;
    }
    let accepted = view
        .state
        .gc2_pending_deal_plan(&plan, profile, selected.map(|value| value.assignment()))
        .map_err(error)?;
    if let Some(consent) = selected.filter(|s| s.version == kaspa_consensus_core::palw_state_v2::gc2_dealer_lifecycle::plan2::EVENT_VERSION) {
        let response = misaka_palw_sdk::state_carriage_rpc::gc2_fence_view(&node.client, args.parent,
            misaka_palw_sdk::state_carriage_rpc::Gc2FenceView::Funding { reservation: plan.terms.reservation })
            .await.map_err(error)?;
        if !response.available || !response.found || response.now_daa != head.daa_score || response.view_json.len() > 2048 {
            return Err(error("live GC2 funding candidate is unavailable"));
        }
        let checked: serde_json::Value = serde_json::from_str(&response.view_json).map_err(error)?;
        let blue = checked["currentCandidateBlue"].as_u64().ok_or_else(|| error("missing GC2 funding candidate blue score"))?;
        let daa = checked["currentCandidateDaa"].as_u64().ok_or_else(|| error("missing GC2 funding candidate DAA"))?;
        let expected = serde_json::json!({"version":6,"point":args.parent,"stateDaa":head.daa_score,"acceptedDaa":daa,
            "currentCandidateBlue":blue,"currentCandidateDaa":daa,"reservation":plan.terms.reservation,
            "profile":profile,"originalPlan":accepted.transaction,"commitment":consent.commitment});
        let dag = node.client.get_block_dag_info().await.map_err(error)?;
        if checked != expected || dag.sink != args.parent || dag.virtual_daa_score != daa
            || blue <= head.blue_score || blue >= grant.exchange_from_blue || daa < head.daa_score || daa >= grant.round.release_from_daa {
            return Err(error("GC2 funding preflight differs from the selected PLAN6 or its eight-party signing parent"));
        }
    }
    let mut terms = plan.terms.clone();
    terms.parent = args.parent;
    let opening = Opening {
        plan: &plan,
        terms,
        profile,
        plan_tx: accepted.transaction,
        owners,
    };
    match args.action {
        Action::Inspect => {
            let mut requests = Vec::new();
            for seat in 0..4 {
                for party in [Party::Dealer, Party::Owner] {
                    let (key, message) = opening.party(seat, party)?;
                    requests.push(serde_json::json!({"seat":seat,"party":party,"message":message,"key":faster_hex::hex_string(key),
                        "bond":plan.terms.bonds[usize::from(seat)].0}));
                }
            }
            println!(
                "{}",
                serde_json::json!({"profile":profile,"slot":grant.round.slot,"sourceParent":args.parent,"acceptedPlan":accepted.transaction,
                "planAcceptedAt":accepted.accepted_block,"reservation":plan.terms.reservation,"grant":plan.terms.grant,
                "paymentBudget":plan.terms.payment_budget,"dealerPrincipalPerSeat":plan.funding.policy.dealer_principal,
                "untilDaa":plan.terms.until_daa,"requests":requests})
            );
        }
        Action::Sign {
            seat,
            party,
            key,
            journal,
            out,
        } => {
            let (expected, message) = opening.party(seat, party)?;
            let binding = signing_journal::digest(&(
                "GC2DEAL2",
                profile,
                grant.round.slot,
                seat,
                party,
                faster_hex::hex_string(expected),
            ))?;
            Journal::open(&journal, binding)?;
            signing_journal::retain(
                &journal.join("original.json"),
                &(accepted.transaction, plan.terms.reservation),
                1024,
            )?;
            let journal = Journal::open(&journal.join(args.parent.to_string()), binding)?;
            let request = serde_json::json!({"original":accepted.transaction,"parent":args.parent,"message":message});
            drop(node.writer()?);
            let approval = match journal.begin::<Approval>("consent", &request, 16 << 10)? {
                Step::Saved(saved) => saved,
                Step::Fresh(intent) => {
                    if super::worker_sink(&node).await? != args.parent {
                        return Err(error("source parent changed before DEAL2 consent"));
                    }
                    if let Some(path) = &key.key_file {
                        crate::keys::require_key_file_mode(path)?;
                    }
                    let signer = key.source().load_key()?;
                    if signer.public_key() != expected {
                        return Err(error("local key differs from named GC2 dealer/Bond owner"));
                    }
                    let _writer = node.writer()?;
                    let signature =
                        signer.sign_with_context(message.as_byte_slice(), CONSENT_DOMAIN_V2);
                    let approval = Approval {
                        version: 2,
                        profile,
                        reservation: plan.terms.reservation,
                        plan_transaction: accepted.transaction,
                        parent: args.parent,
                        seat,
                        party,
                        message,
                        signature: faster_hex::hex_string(&signature),
                    };
                    opening.check(&approval)?;
                    intent.complete(&approval)?;
                    approval
                }
            };
            opening.check(&approval)?;
            let _writer = node.writer()?;
            signing_journal::retain(&out, &approval, 16 << 10)?;
        }
        Action::Fund { approvals, payment } => {
            if approvals.len() != 8 {
                return Err(error(
                    "GC2DEAL2 requires exactly eight detached approval files",
                ));
            }
            let rows = approvals
                .iter()
                .map(|p| serde_json::from_slice(&read(p, 16 << 10).map_err(error)?).map_err(error))
                .collect::<Result<Vec<Approval>, _>>()?;
            let packet = opening.seal(&rows)?;
            pay(
                ctx,
                &node,
                &view,
                &plan,
                profile,
                args.parent,
                packet,
                &payment,
            )
            .await?;
        }
        Action::FundPlan { .. } | Action::Quote { .. } => unreachable!(),
    }
    Ok(())
}

async fn pay(
    ctx: &Ctx,
    node: &wallet::NodeView,
    view: &kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    plan: &DealerPlan,
    profile: Hash64,
    parent: Hash64,
    packet: Vec<u8>,
    payment: &Payment,
) -> CliResult {
    let funding_bytes = read(&payment.funding, 64 << 10).map_err(error)?;
    let input: Funding = serde_json::from_slice(&funding_bytes).map_err(error)?;
    paid_hex64::check_fee_inputs(&view.state, std::slice::from_ref(&input)).map_err(error)?;
    if plan.funding.fee_inputs.contains(&input.point)
        || plan.terms.bonds.iter().any(|b| b.0 == input.point)
        || view
            .state
            .gc2_native_locked_fee_outpoints()
            .map_err(error)?
            .contains(&input.point)
    {
        return Err(error(
            "admission fee requires a separate ordinary unencumbered input",
        ));
    }
    let binding = signing_journal::digest(&(
        "GC2-admission-payment",
        node.params.genesis.hash,
        input.point,
    ))?;
    Journal::open(&payment.journal, binding)?;
    signing_journal::retain(
        &payment.journal.join("original.json"),
        &(profile, plan.terms.reservation, &packet[..8]),
        4096,
    )?;
    let journal = Journal::open(&payment.journal.join(parent.to_string()), binding)?;
    let request = serde_json::json!({"parent":parent,"packet":signing_journal::digest(&packet)?,"payer":signing_journal::digest(&funding_bytes)?});
    drop(node.writer()?);
    let stage = match journal.begin::<SignedStage>("paid-carrier", &request, 512 << 10)? {
        Step::Saved(saved) => saved,
        Step::Fresh(intent) => {
            super::check_spendable_fee_input(node, &input).await?;
            if super::worker_sink(node).await? != parent {
                return Err(error("source parent changed before GC2 fee signing"));
            }
            let tx = paid_hex64::fund_with_minimum(
                &Config::new(node.params.clone()),
                input.clone(),
                packet.clone(),
                plan.funding.policy.minimum_admission_fee,
            )
            .map_err(error)?;
            let stage = SignedStage {
                genesis: node.params.genesis.hash,
                pinned_block: parent,
                source_parent: view.parent,
                expected_producer_peer: None, common_panel_close: None,
                g14_approval: None,
                public_final: None,
                model_admission: None,
                fresh_commitment: None,
                transactions: vec![tx],
            };
            check_paid(node, view, plan, &input, &packet, &stage, parent).await?;
            intent.complete(&stage)?;
            stage
        }
    };
    check_paid(node, view, plan, &input, &packet, &stage, parent).await?;
    { let _writer = node.writer()?; signing_journal::retain(&payment.out, &stage, 512 << 10)?; }
    if payment.submit {
        super::submit_stage(ctx, stage, true).await?;
    }
    Ok(())
}
async fn check_paid(
    node: &wallet::NodeView,
    view: &kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    plan: &DealerPlan,
    input: &Funding,
    packet: &[u8],
    stage: &SignedStage,
    parent: Hash64,
) -> CliResult {
    let [wire] = stage.transactions.as_slice() else {
        return Err(error("GC2 paid stage requires exactly one transaction"));
    };
    let tx = Transaction::try_from(wire.clone()).map_err(error)?;
    let [spent] = tx.inputs.as_slice() else {
        return Err(error("GC2 admission input changed"));
    };
    let [change] = tx.outputs.as_slice() else {
        return Err(error("GC2 admission change changed"));
    };
    if stage.genesis != node.params.genesis.hash
        || stage.pinned_block != parent
        || stage.source_parent != view.parent
        || tx.subnetwork_id != kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
        || tx.payload != packet
        || spent.previous_outpoint != input.point
        || change.script_public_key != input.output.script_public_key
        || input
            .output
            .value
            .checked_sub(change.value)
            .is_none_or(|f| {
                f == 0
                    || f < plan.funding.policy.minimum_admission_fee
                    || f > input.approved_fee_cap()
            })
        || view
            .state
            .gc2_admission_source_parent(packet)
            .map_err(error)?
            != Some(parent)
    {
        return Err(error("GC2 paid stage differs from its pinned original"));
    }
    let entry = UtxoEntry::new(
        input.output.value,
        input.output.script_public_key.clone(),
        input.accepting_daa,
        false,
    );
    NativeCarriageMassParamsV22::from_consensus_params(&node.params)
        .check_transaction(
            &plan.funding.policy.admission,
            &PopulatedTransaction::new(&tx, vec![entry]),
        )
        .map_err(error)?;
    let block = super::lifecycle_template(node, parent, &tx).await?;
    if block.header.gc2_extension.security_parent != parent
        || block.header.blue_score >= plan.funding.grant.exchange_from_blue
        || block.header.daa_score >= plan.funding.grant.round.release_from_daa
        || super::worker_sink(node).await? != parent
    {
        return Err(error(
            "GC2 admission no longer fits the actual source parent or signed schedule",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_pq_validator_core::ValidatorKey;
    #[test]
    fn gc2_deal2_cli_eight_detached_consents_pin_the_accepted_original_bonds_and_source() {
        let (plan, profile, dealers) = gc2_plan::tests::selected_plan3_fixture();
        let owners: [ValidatorKey; 4] =
            std::array::from_fn(|i| ValidatorKey::from_seed([i as u8 + 31; 32]));
        let mut terms = plan.terms.clone();
        terms.parent = Hash64::from_u64_word(401);
        let plan_tx = Hash64::from_u64_word(402);
        let mut opening = Opening {
            plan: &plan,
            terms,
            profile,
            plan_tx,
            owners: std::array::from_fn(|i| owners[i].public_key().try_into().unwrap()),
        };
        let mut rows = Vec::new();
        for seat in 0..4 {
            for party in [Party::Dealer, Party::Owner] {
                let (_, message) = opening.party(seat, party).unwrap();
                let key = if party == Party::Dealer {
                    &dealers[usize::from(seat)]
                } else {
                    &owners[usize::from(seat)]
                };
                rows.push(Approval {
                    version: 2,
                    profile,
                    reservation: opening.terms.reservation,
                    plan_transaction: plan_tx,
                    parent: opening.terms.parent,
                    seat,
                    party,
                    message,
                    signature: faster_hex::hex_string(
                        &key.sign_with_context(message.as_byte_slice(), CONSENT_DOMAIN_V2),
                    ),
                });
            }
        }
        let raw = opening.seal(&rows).unwrap();
        assert_eq!(&raw[..8], b"GC2DEAL2");
        assert_eq!(FundingTerms::from_payload(&raw).unwrap(), opening.terms);
        assert_eq!(
            raw.len(),
            kaspa_consensus_core::palw_state_v2::gc2_dealer_funding::consent::FUNDING_V2_BYTES
        );
        rows.reverse();
        assert_eq!(opening.seal(&rows).unwrap(), raw);
        assert!(opening.seal(&rows[..7]).is_err());
        rows[0].party = Party::Dealer;
        assert!(opening.seal(&rows).is_err());
        rows[0].party = Party::Owner;
        rows[0].plan_transaction = Hash64::from_u64_word(1);
        assert!(opening.seal(&rows).is_err());
        rows[0].plan_transaction = plan_tx;
        opening.terms.parent = Hash64::from_u64_word(2);
        assert!(opening.seal(&rows).is_err());
        opening.terms.parent = rows[0].parent;
        opening.terms.bonds.swap(1, 2);
        assert!(opening.seal(&rows).is_err());
        opening.terms.bonds.swap(1, 2);
        opening.owners.swap(0, 1);
        assert!(opening.seal(&rows).is_err());
    }
}
