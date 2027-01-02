//! Read-only isolated proof of two awards at a shared tip and at the later award's state.
use super::{
    SignedStage, check_paid_profile, contains_signed_group, error, qf1_source_body, selected_carriage as read_selected_carriage,
};
use crate::{CliError, CliResult, node::Ctx, wallet};
use kaspa_consensus_core::{Hash64, palw_model_market_v1::moe2::award_reference::Moe2AwardReference, palw_state_v2::PalwChainStateV2};
use kaspa_rpc_core::api::rpc::RpcApi;
use serde_json::{Value, json};
use std::{collections::HashSet, net::SocketAddr, path::Path};

/// The branch RPC exposes a GHOSTDAG-selected predecessor. Its edge can support
/// this observation only when the hashed GC2 header names the same SecurityParent.
fn check_review_parent(header: &kaspa_rpc_core::RpcHeader, parent: Hash64) -> Result<(), CliError> {
    if header.version == kaspa_consensus_core::header::GC2_HEADER_VERSION && header.gc2_extension.security_parent != parent {
        return Err(error("award review requires a selected GC2 SecurityParent witness for this divergent edge"));
    }
    Ok(())
}

async fn selected_carriage(
    node: &wallet::NodeView,
    pinned: Hash64,
) -> Result<(kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1, kaspa_rpc_core::RpcHeader), CliError> {
    let (view, header) = read_selected_carriage(node, pinned).await?;
    check_review_parent(&header, view.parent)?;
    Ok((view, header))
}

async fn selected_header(
    node: &wallet::NodeView,
    block: Hash64,
) -> Result<(kaspa_rpc_core::RpcHeader, Hash64, Vec<Hash64>), CliError> {
    let rpc = node.client.get_block(block, false).await.map_err(error)?;
    let data = rpc.verbose_data.ok_or_else(|| error("missing selected header evidence"))?;
    let header = kaspa_consensus_core::header::Header::try_from(&rpc.header).map_err(error)?;
    if !data.is_chain_block
        || data.hash != block
        || rpc.header.hash != block
        || kaspa_consensus_core::hashing::header::hash(&header) != block
        || !header.direct_parents().contains(&data.selected_parent_hash)
    {
        return Err(error("award evidence header is not on the selected branch"));
    }
    check_review_parent(&rpc.header, data.selected_parent_hash)?;
    Ok((rpc.header, data.selected_parent_hash, data.children_hashes))
}

struct ObservedPacket {
    job: Moe2AwardReference,
    transactions: Vec<kaspa_consensus_core::tx::Transaction>,
    sha256: String,
}

impl ObservedPacket {
    fn load(
        path: &Path,
        params: &kaspa_consensus_core::config::params::Params,
        claims: [Hash64; 2],
        is_original: bool,
    ) -> Result<Self, CliError> {
        use kaspa_consensus_core::{palw_attempt_v2::palw_network_domain_v2_for, palw_tb1::qf1_original_carrier::winner_packet_terms};
        use sha2::{Digest, Sha256};
        let bytes = std::fs::read(path).map_err(error)?;
        let stage: SignedStage = serde_json::from_slice(&bytes).map_err(error)?;
        if stage.genesis != params.genesis.hash {
            return Err(error("observed packet belongs to another genesis"));
        }
        let transactions = stage
            .transactions
            .into_iter()
            .map(kaspa_consensus_core::tx::Transaction::try_from)
            .collect::<Result<Vec<_>, _>>()
            .map_err(error)?;
        let job = Moe2AwardReference::from_transactions(&transactions).map_err(|why| error(why.reason()))?;
        if !claims.contains(&job.claim) {
            return Err(error("observed packet does not identify a reviewed award"));
        }
        if is_original {
            let chain = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(stage.genesis));
            let (claim, _) = winner_packet_terms(&chain.as_bytes(), &transactions).map_err(error)?;
            if job.claim != claim {
                return Err(error("recovered Original differs from its job reference"));
            }
        } else if transactions.len() != 3 || transactions[0].payload.as_slice() != kaspa_consensus_core::palw_state_v2::moe3_award::TAG
        {
            return Err(error("expected the builder's signed award group"));
        }
        Ok(Self { job, transactions, sha256: faster_hex::hex_string(&Sha256::digest(&bytes)) })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AwardAttempt {
    Legacy([u8; 32]),
    Gc2(Hash64),
}

// Keep the paid_hex64 worker's actor IDs separate from the producer bond
// outpoint (miner) and the EXEC carrier transaction hash (registrationTx).
fn append_slot_identity(
    report: &mut Value,
    registration: [u8; 64],
    inventory: Hash64,
    descriptor: Hash64,
    owner: &[u8; kaspa_consensus_core::mldsa87_primitives::MLDSA87_PUBKEY_LEN],
    producer: &[u8],
) -> Result<(), CliError> {
    use kaspa_consensus_core::palw_tb1::panel_reply_carrier::actor_id;
    use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
    let producer = MLDSA87VerificationKey::new(producer.try_into().map_err(|_| error("invalid Original producer bond key"))?);
    report["registrationKey"] = json!(Hash64::from_bytes(registration));
    report["inventory"] = json!(inventory);
    report["descriptor"] = json!(descriptor);
    report["owner"] = json!(actor_id(&MLDSA87VerificationKey::new(*owner)));
    report["producer"] = json!(actor_id(&producer));
    report["identityScope"] = json!("selected_awarded_slot_only");
    Ok(())
}

struct Award {
    attempt: AwardAttempt,
    job: Moe2AwardReference,
    source: Hash64,
    block: Hash64,
    work: Hash64,
    funding: kaspa_consensus_core::tx::TransactionOutpoint,
    funding_value: u64,
    funding_source_daa: u64,
    registration_blue: u64,
    award_blue: u64,
    award_daa: u64,
    liability_end_exclusive: u64,
    lots: Value,
    report: Value,
}

async fn award(
    node: &wallet::NodeView,
    state: &PalwChainStateV2,
    claim: Hash64,
    recovered: Option<&ObservedPacket>,
    builder: Option<&ObservedPacket>,
) -> Result<Award, CliError> {
    let receipt = state.moe3_award_receipt(claim).ok_or_else(|| error("missing selected MOE3 award"))?;
    receipt.check_conservation().map_err(error)?;
    let (original, _) = state.qf1_original_receipt(claim).ok_or_else(|| error("missing Original receipt"))?;
    let body = qf1_source_body(node, state, original).await?;
    let job = Moe2AwardReference::from_transactions(body.transactions.iter()).map_err(|e| error(e.reason()))?;
    let (close_header, _, _) = selected_header(node, job.close).await?;
    let (award_header, source, _) = selected_header(node, receipt.block).await?;
    let (source_header, _, _) = selected_header(node, source).await?;
    let marker = state.qf1_final_attempt_owner_for(job).map_err(error)?.ok_or_else(|| error("missing Final attempt owner"))?;
    let final_row = state.fow1_public_final_receipt(&marker.as_bytes()).ok_or_else(|| error("missing public Final receipt"))?;
    let draw = state.qf1_panel_draw(claim).ok_or_else(|| error("missing selected G14 draw"))?;
    let (exec, panel_close, panel) =
        state.tb1_certificate_pair_for_duty(job.close, &draw).ok_or_else(|| error("missing EXEC/PANEL certificate pair"))?;
    // Reuse the intake-specific funding floor. Minimal can leave part of the
    // nominal Panel budget unissued. Other contracts retain the full floor.
    let permit = super::selected_award::verify_receipt(state, &job, &final_row, &receipt)?
        .ok_or_else(|| error("missing consumed Ticket"))?;
    let issued = state.moe3_issued_funding(claim).ok_or_else(|| error("missing issued award funding"))?;
    // The source announces the destination in its own payload. Its child award
    // creates the actual coinbase outpoint recorded in the issue ledger.
    let (source_view, _) = selected_carriage(node, source).await?;
    let source_body = qf1_source_body(node, &source_view.state, source).await?;
    misaka_cli::paid_hex64::check_moe3_funding_source(&node.params, &source_view.state, &source_body, job, original).map_err(error)?;
    let award_body = qf1_source_body(node, state, receipt.block).await?;
    let coinbase = award_body.transactions.first().filter(|tx| tx.is_coinbase()).ok_or_else(|| error("award lacks coinbase"))?;
    let funded = coinbase.outputs.get(issued.outpoint.index as usize).ok_or_else(|| error("missing recorded award output"))?;
    let script =
        source_view.state.moe3_source_script(node.params.genesis.hash, job, node.params.moe3_market_burn_active(issued.source_daa));
    if issued.outpoint.transaction_id != coinbase.id()
        || funded.value != issued.output_value
        || funded.script_public_key != script
        || Moe2AwardReference::from_transactions(award_body.transactions.iter()).ok() != Some(job)
        || award_body
            .transactions
            .iter()
            .filter(|tx| {
                tx.subnetwork_id == kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
                    && tx.payload.as_slice() == kaspa_consensus_core::palw_state_v2::moe3_award::TAG
            })
            .count()
            != 1
    {
        return Err(error("accepted award body differs from its funding or Ticket receipt"));
    }
    let clock = state.qf1_deadlines(claim).ok_or_else(|| error("missing signed Court deadlines"))?;
    if job.claim != claim
        || job.reservation != receipt.reservation
        || permit.0 != claim
        || permit.1 != clock.liability_until
        || source != receipt.source
        || issued.attempt != job.attempt
        || issued.source_daa != source_header.daa_score
        || final_row.claim != claim
        || final_row.miner != receipt.miner
        || final_row.duty != draw.duty
        || draw.selected.as_slice() != [final_row.actor]
        || draw.original_block != original
        || state.qf1_panel_approval_block(claim) != Some(final_row.approval)
        || !state.qf1_panel_intake_slot_matches(job.close, job.slot, claim, original)
        || !state.moe3_award_owns_consumption(job, receipt.work).map_err(error)?
    {
        return Err(error("award lineage, Ticket consumption or funding rows disagree"));
    }
    let (before_original, _) = selected_carriage(node, original).await?;
    let close_body = qf1_source_body(node, state, job.close).await?;
    let registration_tx = kaspa_consensus_core::palw_tb1::exec_close_carrier::carrier_transaction(&close_body.transactions)
        .map(kaspa_consensus_core::hashing::tx::hash)
        .map_err(|why| error(format!("invalid EXEC close carrier: {why:?}")))?;
    let (before_approval, _) = selected_carriage(node, final_row.approval).await?;
    let approval_body = qf1_source_body(node, state, final_row.approval).await?;
    let consent =
        kaspa_consensus_core::palw_bmr1_consent::verify(&before_approval.state, &draw, &approval_body.transactions).map_err(error)?;
    let is_gc2 = kaspa_consensus_core::palw_tb1::qf1_original_carrier::Qf1OriginalCarrier::from_block(&body)
        .map_err(|_| error("selected Original carrier is malformed"))?
        .gc2
        .is_some();
    let mut original_witness = None;
    let (lots, attempt) = if is_gc2 {
        let child = selected_witness(node, original).await?;
        let (after_original, header) = selected_carriage(node, child).await?;
        if after_original.parent != original { return Err(error("GC2 award witness commits a different Original")); }
        let header = kaspa_consensus_core::header::Header::try_from(&header).map_err(error)?;
        original_witness = Some((child, after_original.committed_root));
        state.qf1_gc2_award_responsibility_lots(
            &node.params, &before_original.state, &after_original.state, &close_body, &body, &header, consent,
        ).map(|(lots, canonical)| (lots, AwardAttempt::Gc2(canonical)))
    } else {
        let chain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            node.params.net.to_string().as_bytes(), Some(node.params.genesis.hash),
        ).as_bytes();
        let source_ref = kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardSource::from_transactions(
            body.transactions.iter(),
        ).map_err(|why| error(why.reason()))?;
        let admission = kaspa_consensus_core::palw_tb1::qf1_original_carrier::Qf1OriginalAdmission::prepare_certified(
            &chain, &before_original.state, source_ref, &close_body, &body,
        ).map_err(error)?.with_acceptance_rules_at(&node.params, close_body.header.daa_score, body.header.daa_score)
            .ok_or_else(|| error("Original differs from its acceptance profile"))?;
        state.qf1_award_responsibility_lots(&admission, consent).map(|lots| (lots, AwardAttempt::Legacy(job.attempt)))
    }.map_err(|why| {
        let observed_daa = state.last_point().map(|point| point.daa_score);
        let notice_daa = state.qf1_first_notice(claim).map(|(_, daa)| daa);
        error(format!(
            "Claim {claim} responsibility check failed at selected DAA {observed_daa:?} (notice through {}, first notice DAA {notice_daa:?}, liability through {}): {why}",
            clock.notice_until, clock.liability_until
        ))
    })?;
    let recovered_digest = if let Some(packet) = recovered.filter(|packet| packet.job.claim == claim) {
        if packet.job != job
            || packet.transactions.len() != 3 + usize::from(lots.get("supplier").is_some())
            || !contains_signed_group(&body.transactions, &packet.transactions)
        {
            return Err(error("recovered miner packet differs from the Original included on this peer"));
        }
        Some(&packet.sha256)
    } else {
        None
    };
    let builder_digest = if let Some(packet) = builder.filter(|packet| packet.job.claim == claim) {
        if packet.job != job || !contains_signed_group(&award_body.transactions, &packet.transactions) {
            return Err(error("builder's signed group differs from the award included on this peer"));
        }
        Some(&packet.sha256)
    } else {
        None
    };
    let liability_end_exclusive = clock.liability_until.checked_add(1).ok_or_else(|| error("invalid responsibility horizon"))?;
    let custody = state.moe3_deferred_award_status(claim).map_err(error)?;
    let calendar = state.qf1_periodic_court_stages(claim).map_err(error)?;
    let allocation = misaka_palw_sdk::moe3_position::holdings::award_allocation(state, claim, receipt.model, receipt.miner)
        .map_err(error)?;
    let economics = json!({"positionAllocation":allocation,"coinbase":receipt.coinbase,"purchase":receipt.purchase,"lpCash":receipt.lp_cash,
        "panelSompi":receipt.panel,"bftSompi":receipt.bft,"bftAuthority":receipt.bft_authority,"bftPaid":receipt.bft_paid,
        "grossAtoms":receipt.gross_atoms.to_string(),"lpAtoms":receipt.lp_atoms.to_string(),"minerAtoms":receipt.miner_atoms.to_string(),
        "unallocatedCash":receipt.unallocated_cash,"marketTerminal":receipt.market_terminal,"custody":custody});
    let mut report = json!({"claim":claim,"original":original,"execClose":job.close,"registrationBlue":close_header.blue_score,
        "recoveredOriginalSha256":recovered_digest,"builderPacketSha256":builder_digest,"originalParentRoot":before_original.committed_root,"approvalParentRoot":before_approval.committed_root,
        "slot":job.slot,"registrationTx":registration_tx,"execCertificate":exec,"panelClose":panel_close,"panelCertificate":panel,
        "actor":final_row.actor,"approval":final_row.approval,"finalMarker":marker,"finalDaa":final_row.final_daa,
        "award":receipt.block,"awardBlue":award_header.blue_score,"awardDaa":award_header.daa_score,
        "source":source,"outpoint":issued.outpoint,"sourceValue":issued.output_value,"sourceDaa":issued.source_daa,
        "work":receipt.work,"reservation":receipt.reservation,
        "liabilityUntil":permit.1,"liabilityEndExclusive":liability_end_exclusive,"miner":receipt.miner.0,"model":receipt.model,"economics":economics,"lots":lots,"calendar":calendar});
    // Both responsibility checks above authenticate the Original's exact
    // close, slot, reservation, attempt and producer against the Final row.
    // This covers neither other slots in the close nor local mining attempts.
    let (_, registration, _) = before_original.state.execution_registration(&close_body, job.slot).map_err(error)?;
    if let kaspa_consensus_core::palw_tb1::exec_registration::ExecRegistrationProfile::RegisteredPaidHex64 { descriptor, .. } =
        registration.profile
    {
        let bond = before_original.state.bond(&receipt.miner).ok_or_else(|| error("missing Original producer bond"))?;
        if registration.class_id != receipt.model
            || kaspa_consensus_core::palw_tb1::exec_registration::bonded_beneficiary(&receipt.miner, bond.payout_payload)
                != registration.beneficiary
        {
            return Err(error("selected registration differs from award model or producer"));
        }
        append_slot_identity(
            &mut report,
            registration.key,
            registration.model_root,
            descriptor,
            registration.owner,
            bond.pubkey.as_slice(),
        )?;
    }
    match attempt {
        AwardAttempt::Legacy(id) => report["attempt"] = json!(faster_hex::hex_string(&id)),
        AwardAttempt::Gc2(id) => {
            report["canonicalAttempt"] = json!(id);
            report["containerAttempt"] = json!(faster_hex::hex_string(&job.attempt));
        }
    }
    if let Some((witness, root)) = original_witness {
        report["originalStateWitness"] = json!(witness);
        report["originalStateRoot"] = json!(root);
    }
    Ok(Award {
        attempt,
        job,
        source,
        block: receipt.block,
        work: receipt.work,
        funding: issued.outpoint,
        funding_value: issued.output_value,
        funding_source_daa: issued.source_daa,
        registration_blue: close_header.blue_score,
        award_blue: award_header.blue_score,
        award_daa: award_header.daa_score,
        liability_end_exclusive,
        lots,
        report,
    })
}

fn within_liability(daa: u64, until_exclusive: u64) -> bool {
    daa < until_exclusive
}

async fn selected_witness(node: &wallet::NodeView, parent: Hash64) -> Result<Hash64, CliError> {
    let (_, _, children) = selected_header(node, parent).await?;
    let mut witness = None;
    for child in children {
        let data = node
            .client
            .get_block(child, false)
            .await
            .map_err(error)?
            .verbose_data
            .ok_or_else(|| error("missing award child header"))?;
        if data.is_chain_block && data.hash == child && data.selected_parent_hash == parent && witness.replace(child).is_some() {
            return Err(error("ambiguous selected state witness"));
        }
    }
    witness.ok_or_else(|| CliError::new(crate::exit::TIMEOUT_PENDING, "missing selected child committing the parent state"))
}

async fn capture(
    node: &wallet::NodeView,
    tip: Hash64,
    first: Hash64,
    second: Hash64,
    shared_exec: bool,
    recovered: Option<&ObservedPacket>,
    builder: Option<&ObservedPacket>,
) -> Result<Value, CliError> {
    let (current, _) = selected_carriage(node, tip).await?;
    let later = current
        .state
        .moe3_award_receipt(second)
        .ok_or_else(|| CliError::new(crate::exit::TIMEOUT_PENDING, "second award not committed at common tip"))?;
    let witness = selected_witness(node, later.block).await?;
    let (overlap, _) = selected_carriage(node, witness).await?;
    if overlap.parent != later.block {
        return Err(error("wrong historical award state"));
    }
    let a = award(node, &overlap.state, first, recovered, builder).await?;
    let b = award(node, &overlap.state, second, recovered, builder).await?;
    let (registration, _) = selected_carriage(node, b.job.close).await?;
    let mut evidence = json!({"genesis":node.params.genesis.hash,"tip":tip,"tipParent":current.parent,"tipRoot":current.committed_root,
        "registrationRoot":registration.committed_root,"overlapWitness":witness,"overlapParent":overlap.parent,
        "overlapRoot":overlap.committed_root,"first":a.report,"second":b.report});
    if shared_exec {
        if a.job.close != b.job.close || a.job.slot == b.job.slot {
            return Err(error("shared EXEC awards require two distinct slots in one selected close"));
        }
        let child = selected_witness(node, b.job.close).await?;
        let (after_close, _) = selected_carriage(node, child).await?;
        if after_close.parent != b.job.close {
            return Err(error("shared EXEC witness commits a different parent"));
        }
        let mut stock = Vec::new();
        for candidate in [&a, &b] {
            let reservation = candidate.job.reservation;
            if registration.state.winner_work_material_bytes(reservation).is_some() {
                return Err(error("shared EXEC reservation predates its close"));
            }
            let bytes = after_close
                .state
                .winner_work_material_bytes(reservation)
                .filter(|bytes| *bytes > 0)
                .ok_or_else(|| error("shared EXEC close did not reserve work material for both slots"))?;
            if overlap.state.winner_work_material_bytes(reservation) != Some(bytes)
                || overlap.state.qf1_periodic_court_stages(candidate.job.claim).map_err(error)?.is_none()
            {
                return Err(error("shared EXEC material or periodic Court reservation missing at second award"));
            }
            stock.push(json!({"slot":candidate.job.slot,"reservation":reservation,"materialBytes":bytes}));
        }
        evidence["sharedExecWitness"] = json!(child);
        evidence["sharedExecStateRoot"] = json!(after_close.committed_root);
        evidence["slotReservations"] = json!(stock);
    } else {
        let first_at_registration = registration.state.qf1_held_lots(first).map_err(error)?;
        let first_miner_end = first_at_registration["miner"]["untilExclusive"]
            .as_u64()
            .ok_or_else(|| error("first Claim had no miner responsibility at the second registration"))?;
        if first_at_registration["miner"] != a.lots["miner"] {
            return Err(error("first miner lot changed between second registration and award"));
        }
        if !within_liability(selected_header(node, b.job.close).await?.0.daa_score, first_miner_end) {
            return Err(error("second registration came after the first miner's liability"));
        }
        if a.registration_blue >= b.registration_blue {
            return Err(error("registrations are not ordered"));
        }
        evidence["firstLotsAtSecondRegistration"] = first_at_registration;
    }
    if a.attempt == b.attempt
        || a.job.reservation == b.job.reservation
        || a.work == b.work
        || a.source == b.source
        || a.funding == b.funding
        || a.block == b.block
        || a.award_blue >= b.award_blue
        || b.block != later.block
    {
        return Err(error("awards do not establish distinct ordered work within first liability window"));
    }
    for claim in [&a, &b] {
        if !within_liability(b.award_daa, claim.liability_end_exclusive) {
            return Err(error("responsibility ended by second award"));
        }
        let now = current.state.moe3_award_receipt(claim.job.claim).ok_or_else(|| error("award disappeared before common tip"))?;
        // Market settlement can legitimately change POSITION and custody
        // fields. It cannot move the original award to another funding coin.
        let issued = current.state.moe3_issued_funding(claim.job.claim).ok_or_else(|| error("award lost its funding record"))?;
        if (now.block, now.source, now.reservation, now.work) != (claim.block, claim.source, claim.job.reservation, claim.work)
            || (issued.outpoint, issued.output_value, issued.source_daa, issued.attempt)
                != (claim.funding, claim.funding_value, claim.funding_source_daa, claim.job.attempt) {
            return Err(error("award identity or original funding changed after overlap checkpoint"));
        }
    }
    Ok(evidence)
}

pub(crate) async fn review(
    ctx: &Ctx,
    peers: Vec<SocketAddr>,
    first: Hash64,
    second: Hash64,
    shared_exec: bool,
    recovered_original: Option<&Path>,
    observed_award: Option<&Path>,
) -> CliResult {
    let local: SocketAddr = ctx.rpc.as_ref().ok_or_else(|| error("missing primary loopback RPC"))?.parse().map_err(error)?;
    let addresses: Vec<_> = std::iter::once(local).chain(peers).collect();
    if !ctx.paid_devnet.as_ref().is_some_and(|p| p.is_paid_devnet())
        || first == second
        || addresses.len() != 4
        || addresses.iter().any(|addr| !addr.ip().is_loopback())
        || addresses.iter().collect::<HashSet<_>>().len() != 4
    {
        return Err(error("continuous award review requires two claims and four distinct isolated paid-devnet RPC endpoints"));
    }
    let mut nodes = Vec::new();
    let mut ids = HashSet::new();
    let mut identities = Vec::new();
    let mut common = None;
    for address in addresses {
        let mut settings = ctx.clone();
        settings.rpc = Some(address.to_string());
        let node = wallet::connect(&settings).await?;
        check_paid_profile(&node).await?;
        let id = node.client.get_info().await.map_err(error)?.p2p_id;
        if id.is_empty() || !ids.insert(id.clone()) {
            return Err(error("RPC endpoints do not represent four distinct nodes"));
        }
        let tip = node.client.get_block_dag_info().await.map_err(error)?.sink;
        if common.replace(tip).is_some_and(|prior| prior != tip) {
            return Err(CliError::new(crate::exit::TIMEOUT_PENDING, "four nodes do not share one selected tip"));
        }
        identities.push(json!({"node":id,"rpc":address.to_string()}));
        nodes.push(node);
    }
    let tip = common.ok_or_else(|| error("missing common tip"))?;
    let recovered = recovered_original.map(|path| ObservedPacket::load(path, &nodes[0].params, [first, second], true)).transpose()?;
    let builder = observed_award.map(|path| ObservedPacket::load(path, &nodes[0].params, [first, second], false)).transpose()?;
    let mut agreement = None;
    for node in &nodes {
        let record = capture(node, tip, first, second, shared_exec, recovered.as_ref(), builder.as_ref()).await?;
        if agreement.as_ref().is_some_and(|prior| prior != &record) {
            return Err(error("four-node award or liability evidence differs"));
        }
        agreement = Some(record);
    }
    // A live producer can extend the common checkpoint during the four
    // reconstructions. All peers must still select that checkpoint and
    // agree on the sink observed after collecting the evidence.
    let mut final_tip = None;
    for (node, identity) in nodes.iter().zip(&identities) {
        let observed = node.client.get_info().await.map_err(error)?.p2p_id;
        if identity["node"] != observed {
            return Err(error("one of the four award observers changed during the review"));
        }
        let dag = node.client.get_block_dag_info().await.map_err(error)?;
        let block = node.client.get_block(tip, false).await.map_err(error)?;
        if !block.verbose_data.is_some_and(|data| data.hash == tip && data.is_chain_block)
            || final_tip.replace(dag.sink).is_some_and(|prior| prior != dag.sink)
        {
            return Err(CliError::new(crate::exit::TIMEOUT_PENDING, "four peers changed the selected checkpoint or final sink"));
        }
    }
    let outcome = if shared_exec { "four_node_shared_exec_awards" } else { "four_node_award_overlap" };
    println!("{}", json!({"outcome":outcome,"peers":identities,"finalObservedSink":final_tip,"evidence":agreement}));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_identity_preserves_carrier_bond_and_attempt_fields() {
        use kaspa_consensus_core::{mldsa87_primitives::MLDSA87_PUBKEY_LEN, palw_tb1::panel_reply_carrier::actor_id};
        use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
        let owner = [4; MLDSA87_PUBKEY_LEN];
        let producer = [5; MLDSA87_PUBKEY_LEN];
        let mut report =
            json!({"slot":7,"miner":{"index":3},"registrationTx":"carrier","containerAttempt":"label","canonicalAttempt":"full"});
        let original = report.clone();
        let inventory = Hash64::from_bytes([2; 64]);
        let descriptor = Hash64::from_bytes([3; 64]);
        assert!(append_slot_identity(&mut report, [1; 64], inventory, descriptor, &owner, &producer[1..]).is_err());
        assert_eq!(report, original);
        append_slot_identity(&mut report, [1; 64], inventory, descriptor, &owner, &producer).unwrap();
        for (name, value) in original.as_object().unwrap() {
            assert_eq!(&report[name.as_str()], value);
        }
        assert_eq!(report["registrationKey"], json!(Hash64::from_bytes([1; 64])));
        assert_eq!(report["inventory"], json!(inventory));
        assert_eq!(report["descriptor"], json!(descriptor));
        assert_eq!(report["owner"], json!(actor_id(&MLDSA87VerificationKey::new(owner))));
        assert_eq!(report["producer"], json!(actor_id(&MLDSA87VerificationKey::new(producer))));
        assert_eq!(report["identityScope"], "selected_awarded_slot_only");
    }

    #[test]
    fn award_attempt_identity_preserves_the_full_gc2_width_and_legacy_domain() {
        let first = [3u8; 64];
        let mut second = first;
        second[63] ^= 1;
        let id = AwardAttempt::Gc2(Hash64::from_bytes(first));
        assert_eq!(id, AwardAttempt::Gc2(Hash64::from_bytes(first)));
        assert_ne!(id, AwardAttempt::Gc2(Hash64::from_bytes(second)));
        let legacy = AwardAttempt::Legacy([3; 32]);
        assert_ne!(id, legacy);
        assert_eq!(legacy, AwardAttempt::Legacy([3; 32]));
    }

    #[test]
    fn last_signed_liability_daa_is_inside_the_lot_hold() {
        let signed_until = 90u64;
        let end = signed_until.checked_add(1).unwrap();
        assert!(within_liability(89, end));
        assert!(within_liability(90, end));
        assert!(!within_liability(91, end));
    }
}
