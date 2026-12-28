//! Assemble existing, locally signed registration packets into one fee-funded EXEC close.
use super::{SignedStage, check_paid_profile, check_reserved_supplier_spends, error, panel_directions, save, selected_carriage,
    signing_journal, worker_sink};
use crate::{CliError, CliResult, node::Ctx, wallet};
use kaspa_consensus_core::{
    Hash64, config::Config, palw_state_v2::PalwBondKeyV2,
    palw_tb1::{
        exec_close_carrier::{ExecCloseCarrier, carrier_transaction},
        moe2_exec_close::BALLOT_PROGRAM_TAG,
        panel_policy::{MAX_ORIGINALS, public_panel_policy},
        panel_payee,
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionOutpoint},
};
use misaka_cli::paid_hex64::{candidate_clock, fund, read};
use std::{collections::{BTreeMap, BTreeSet, HashSet, btree_map::Entry}, path::{Path, PathBuf}};

#[path = "producer_exec_direct.rs"]
mod direct;
#[path = "producer_exec_watch.rs"]
mod watch;
pub(crate) use watch::run_manifest;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DraftInbox {
    genesis: Hash64,
    pinned_block: Hash64,
    drafts: BTreeMap<u64, SignedStage>,
}

pub(crate) async fn assemble(
    ctx: &Ctx,
    registrations: &[PathBuf],
    inbox: Option<&Path>,
    expected_drafts: Option<usize>,
    funding: &Path,
    signers: &Path,
    output: &Path,
) -> CliResult {
    let mut node = wallet::connect(ctx).await?;
    check_paid_profile(&node).await?;
    let (tip, stages) = if let Some(path) = inbox {
        loop {
            let tip = worker_sink(&node).await?;
            if path.try_exists().map_err(error)? {
                let data: DraftInbox = serde_json::from_slice(&read(path, 2 << 20).map_err(error)?).map_err(error)?;
                if data.genesis != node.params.genesis.hash {
                    return Err(error("producer inbox belongs to another genesis"));
                }
                if data.pinned_block == tip && data.drafts.len() >= expected_drafts.unwrap_or(2) {
                    break (tip, data.drafts.into_values().collect());
                }
            }
            if expected_drafts.is_none() {
                return Err(error("producer inbox has no batch at the selected parent"));
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    } else {
        let stages = registrations.iter().map(|path| {
            serde_json::from_slice(&read(path, 512 << 10).map_err(error)?).map_err(error)
        }).collect::<Result<Vec<SignedStage>, _>>()?;
        (worker_sink(&node).await?, stages)
    };
    match assemble_stages(&mut node, tip, stages, funding, signers, output, None).await? {
        Assembly::Prepared => Ok(()),
        Assembly::Wait(reason) => Err(error(format!("unsigned shared EXEC waiting: {reason}"))),
    }
}

// A repeated descriptor contributes just one signed carrier to the close.
// Use the same tie-break when recovering an unfinished assembly plan.
fn select_program<'a>(programs: &mut BTreeMap<Hash64, &'a Transaction>, tx: &'a Transaction) -> Result<Hash64, CliError> {
    let descriptor = tx.payload.strip_prefix(BALLOT_PROGRAM_TAG)
        .and_then(|bytes| bytes.first_chunk::<64>()).copied().map(Hash64::from_bytes)
        .ok_or_else(|| error("unknown transaction in EXEC draft"))?;
    match programs.entry(descriptor) {
        Entry::Vacant(entry) => { entry.insert(tx); }
        Entry::Occupied(mut entry) => {
            if tx.payload != entry.get().payload {
                return Err(error("EXEC drafts disagree on a program disclosure"));
            }
            if tx.id() < entry.get().id() { entry.insert(tx); }
        }
    }
    Ok(descriptor)
}

// Only compare IDs retained by the merge. Draft order must never select
// a different signature or Mass commitment for the same program input.
fn check_program_witnesses(programs: &BTreeMap<Hash64, &Transaction>, groups: &[Vec<Transaction>]) -> CliResult {
    let selected: BTreeMap<_, _> = programs.values().map(|tx| (tx.id(), super::hash(tx))).collect();
    for tx in groups.iter().flatten() {
        if selected.get(&tx.id()).is_some_and(|digest| *digest != super::hash(tx)) {
            return Err(error("EXEC drafts disagree on a program witness"));
        }
    }
    Ok(())
}

pub(super) fn check_exec_inputs(
    points: impl IntoIterator<Item = TransactionOutpoint>, reserved: &HashSet<TransactionOutpoint>,
) -> Result<HashSet<TransactionOutpoint>, CliError> {
    let mut unique = HashSet::new();
    for point in points {
        if reserved.contains(&point) || !unique.insert(point) {
            return Err(error("EXEC repeats an input or spends a reserved fee output"));
        }
    }
    Ok(unique)
}

enum Assembly {
    Prepared,
    // Returned only before a producer journal, fee reservation or signature.
    Wait(&'static str),
}

fn timely_panel(close: u64, release: u64, end_exclusive: u64, last_final: u64) -> bool {
    let first = close.max(release);
    first < end_exclusive && first <= last_final
}

async fn assemble_stages(
    node: &mut wallet::NodeView,
    tip: Hash64,
    stages: Vec<SignedStage>,
    funding: &Path,
    signers: &Path,
    output: &Path,
    grant: Option<&watch::AssemblyGrant<'_>>,
) -> Result<Assembly, CliError> {
    if !(2..=MAX_ORIGINALS).contains(&stages.len()) {
        return Err(error("signed EXEC packet count exceeds the supported range"));
    }
    let publication = super::first_exec::Publication::begin(node, tip).await?;
    let (view, head) = selected_carriage(node, tip).await?;
    use super::grant_book::Mode;
    let mode = grant.map(watch::AssemblyGrant::inventory_mode).transpose()?.unwrap_or(Mode::Fresh);
    let fresh = mode == Mode::Fresh;
    let signers_path = signers;
    let (fee, mut signers, direct_pin) = match grant {
        Some(grant) => {
            let (fee, group) = grant.approved()?;
            (fee, group, None)
        }
        None => {
            super::check_new_miner_output(output)?;
            let (inputs, fee, group) = watch::direct_inputs(funding, signers)?;
            (fee, group, Some((inputs, signing_journal::digest(&stages)?)))
        }
    };
    if mode == Mode::LegacyReplay { super::check_spendable_fee_input(node, &fee).await?; }
    if view.state.bond(&PalwBondKeyV2(fee.point)).is_some() || view.state.qf1_supplier_input_reserved(fee.point) {
        return Err(error("shared EXEC requires a dedicated producer fee output"));
    }
    let reviewed = if fresh || super::first_exec::configured(&node.params)
        || super::first_exec::current_registered(&node.params, head.daa_score)
    {
        let observed = super::worker_view(node).await?;
        let Some(candidate) = super::exec_candidate(node, &head, &fee, &observed).await? else {
            if fresh { return Ok(Assembly::Wait("synchronized_candidate_required")); }
            return Err(error("shared EXEC requires a synchronized candidate at the selected parent"));
        };
        Some((observed, candidate))
    } else { None };
    let current_clock = match &reviewed {
        Some((_, candidate)) => candidate.clock,
        None => candidate_clock(&node.client, &node.params, &head, &fee).await.map_err(error)?,
    };
    let (blue, daa) = match grant { Some(grant) => grant.clock(current_clock)?, None => current_clock };
    if fresh {
        // Wallet maturity follows the synchronized virtual DAA, even if
        // this producer has outlived many assignments on one connection.
        node.virtual_daa = daa;
        if grant.is_some_and(|g| daa >= g.watch_until_daa) {
            return Ok(Assembly::Wait("candidate_outside_original_watch_window"));
        }
    }
    let retained_stages = grant.map(|_| stages.clone());
    let policy = public_panel_policy(&node.params, daa).map_err(error)?;
    let limit = usize::from(policy.max_originals);
    if stages.len() > limit {
        return Err(error("shared EXEC exceeds the selected PANEL policy capacity"));
    }

    let groups = stages.into_iter().map(|stage| {
        if (stage.genesis, stage.pinned_block, stage.source_parent) != (node.params.genesis.hash, tip, view.parent)
            || stage.common_panel_close.is_some() || stage.g14_approval.is_some() || stage.public_final.is_some() {
            return Err(error("registration packet does not bind this selected close parent"));
        }
        stage.transactions.into_iter().map(|tx| Transaction::try_from(tx).map_err(error)).collect::<Result<Vec<_>, _>>()
    }).collect::<Result<Vec<_>, _>>()?;
    let max_bytes = node.params.max_block_mass as usize;
    let mut drafts = Vec::with_capacity(groups.len());
    let mut programs = BTreeMap::<Hash64, &Transaction>::new();
    for group in &groups {
        let carrier = carrier_transaction(group).map_err(|e| error(format!("registration packet carrier: {e:?}")))?;
        drafts.push(ExecCloseCarrier::decode(&carrier.payload, 1, max_bytes)
            .map_err(|e| error(format!("expected one signed registration row: {e:?}")))?);
        let mut disclosure = None;
        for tx in group {
            if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
                return Err(error("EXEC draft contains a non-lifecycle transaction"));
            }
            if std::ptr::eq(tx, carrier) || tx.payload.starts_with(panel_payee::TAG) { continue; }
            if disclosure.replace(select_program(&mut programs, tx)?).is_some() {
                return Err(error("an EXEC registration may provide only one program disclosure"));
            }
        }
        if disclosure.is_none() {
            return Err(error("registration draft lacks its model program"));
        }
    }

    let review_registration = fresh || super::first_exec::current_registered(&node.params, daa);
    if review_registration { check_program_witnesses(&programs, &groups)?; }
    let first = &drafts[0];
    let epoch = view.state.tb1_common_prepared_epoch(first.preparation).map_err(error)?
        .ok_or_else(|| error("shared EXEC requires the selected common PREPARED assignment"))?;
    if grant.is_some_and(|grant| grant.assignment() != epoch.assignment) {
        return Err(error("shared EXEC drafts are outside the authorized assignment"));
    }
    let rounds = view.state.tb1_prepared_mining_pair(first.preparation, view.parent).map_err(error)?
        .ok_or_else(|| error("missing qualified mining pair for shared EXEC"))?;
    if first.qualified_rounds.as_bytes() != rounds.commitment()
        || first.closure.round.id() != rounds.exec().id() || first.closure.qual_root != rounds.exec_qual()
        || first.closure.policy_root != epoch.plan.rounds[0].freeze_policy.as_bytes()
        {
        return Err(error("shared EXEC differs from the selected qualified close"));
    }
    super::first_exec::review_position(node, &view.state, &head, first, blue, daa).await?;
    use kaspa_consensus_core::palw_tb1::common_role::handover::generation::receipt;
    let admission = match (fresh, epoch.has_selected_joint()) {
        (true, true) => epoch.check_paid_window(&node.params, blue, daa),
        (true, false) => receipt::check_fresh_paid(&node.params, &view.state, &epoch, blue, daa),
        (false, false) => receipt::check_paid(&node.params, &view.state, &epoch, blue, daa),
        (false, true) => Ok(()),
    };
    admission.map_err(|why| error(format!("shared EXEC admission refused at Blue {blue} DAA {daa}: {why}")))?;
    let payload = ExecCloseCarrier::merge_signed_registrations(&drafts, limit, max_bytes)
        .map_err(|e| error(format!("cannot assemble signed EXEC registrations: {e:?}")))?;
    let close = ExecCloseCarrier::decode(&payload, limit, max_bytes).map_err(|e| error(format!("shared EXEC carrier: {e:?}")))?;
    let deferred = node.params.palw_post_final_policy_at(daa).and_then(|policy| policy.deferred_award)
        .filter(|terms| terms.from_daa <= daa).ok_or_else(|| error("shared Court is not active at this close"))?;
    let clock = node.params.palw_winner_court_clock.filter(|clock| clock.from_daa <= daa)
        .ok_or_else(|| error("missing shared Court clock"))?;
    let (period, width) = deferred.marker_calendar(&node.params, clock).map_err(error)?;
    let free = view.state.remaining_winner_marker_turns(daa, period, width).map_err(error)?;
    if let Some(refusal) = ExecCloseCarrier::shared_court_refusal(&payload, &view.state, &node.params, blue, daa, period, width, free)
        .map_err(|e| error(format!("shared Court calendar cannot preview EXEC: {e:?}")))?
    {
        return Err(error(refusal));
    }
    let (prepared, preparation) = selected_carriage(node, close.preparation).await?;
    let freeze = close.closure.commitment(tip);
    let verified = close.verify_records(tip, freeze, |quote| {
        prepared.state.bond(&quote.funding_bond).map(|row| row.pubkey.as_slice())
    }).map_err(|e| error(format!("shared EXEC registration signature or funding: {e:?}")))?;
    super::first_exec::review_verified(&node.params, &view.state, &prepared.state, preparation.daa_score, tip, daa, &verified, fresh)?;
    use kaspa_consensus_core::palw_tb1::exec_registration::ExecRegistrationProfile;
    let mut required_programs = BTreeSet::new();
    for row in verified.values() {
        let ExecRegistrationProfile::RegisteredPaidHex64 { descriptor, .. } = row.profile else {
            return Err(error("shared EXEC requires the current paid HEX64 registration"));
        };
        if row.deferred_award.is_none() || !row.ticket_qualified_panel {
            return Err(error("shared EXEC registration lacks deadline calendar terms"));
        }
        if review_registration {
            let post = row.post_final.ok_or_else(|| error("shared EXEC lacks funded PostFinal terms"))?;
            if !timely_panel(daa, rounds.panel().release_from_daa, row.deadline_exclusive_daa, post.last_final_daa) {
                return Err(error("shared EXEC exceeds its signed PANEL or PostFinal window"));
            }
            if let Some(terms) = row.gc2_terms {
                let profile = node.params.isolated_gc2_profile_at(daa).ok_or_else(|| error("missing active shared GC2 profile"))?;
                terms.check_new_registration(profile, row, daa).map_err(|why| error(format!("shared EXEC GC2 terms: {why:?}")))?;
            }
            let funded = row.quote.ok_or_else(|| error("missing shared EXEC quote"))?.deadline;
            let signed = kaspa_consensus_core::palw_tb1::winner_clock::registration_terms_for_opening(
                &node.params, daa, row.open_daa, row.gc2_terms.is_some(), row.deadline_exclusive_daa, funded,
            ).map_err(error)?.ok_or_else(|| error("shared EXEC lacks a funded Court window"))?;
            if row.court_policy != Some(signed) || row.split_filing_policy != node.params.palw_split_filing_policy_at(daa)
                || row.local_evidence_policy != node.params.palw_local_evidence_policy_at(daa)
                || row.deferred_award != Some(deferred.signed_terms(&node.params, daa, signed, post, funded, epoch.capacity_policy)
                    .map_err(error)?)
            {
                return Err(error("shared EXEC differs from its original Court or award terms"));
            }
        } else if super::first_exec::configured(&node.params)
            && (rounds.panel().release_from_daa >= row.deadline_exclusive_daa
                || row.post_final.is_some_and(|post| rounds.panel().release_from_daa > post.last_final_daa))
        {
            return Err(error("shared EXEC exceeds its signed PANEL or PostFinal window"));
        }
        required_programs.insert(descriptor);
    }
    if !programs.keys().copied().eq(required_programs) {
        return Err(error("shared EXEC program set differs from the signed registrations"));
    }

    // Check only the selected program carriers, before freezing any signing intent.
    let mut direct = HashSet::new();
    let reserved = if let Some(grant) = grant {
        grant.reserved
    } else {
        direct.insert(fee.point);
        for signer in &mut signers {
            signer.reserve_funding()?;
            if !direct.insert(signer.read_funding()?.0.point) {
                return Err(error("shared EXEC repeats a producer or PANEL fee input"));
            }
        }
        &direct
    };
    let program_points = check_exec_inputs(
        programs.values().flat_map(|tx| tx.inputs.iter().map(|i| i.previous_outpoint)), reserved,
    )?;
    if program_points.iter().any(|&point| view.state.bond(&PalwBondKeyV2(point)).is_some()
        || view.state.qf1_supplier_input_reserved(point))
    {
        return Err(error("shared EXEC program spends a bond or reserved Court input"));
    }

    let slots: Vec<_> = verified.keys().copied().collect();
    let mut fees = vec![fee.clone()];
    let mut grants = Vec::with_capacity(signers.len());
    for signer in &mut signers {
        grants.push(signer.reserve_funding()?);
        fees.push(signer.read_funding()?.0);
    }
    let points: Vec<_> = fees.iter().map(|f| f.point).collect();
    if mode != Mode::LegacyReplay {
        panel_directions::check_shared_plan(&view.state, daa, &policy.candidates, &signers)?;
        misaka_cli::paid_hex64::check_fee_inputs(&view.state, &fees).map_err(error)?;
        // Remote program inputs are already signed, not producer grants.
        // Check their native locks but never reserve or replace them here.
        let unpaid: Vec<_> = points.iter().chain(&program_points).copied().collect();
        if super::admission::has_reservation(&view.state, &unpaid).map_err(error)? {
            return Ok(Assembly::Wait("native_fee_reservation_release_required"));
        }
        if let Some((_, why)) = super::fee_inputs_hold(node, &fees).await? {
            return Ok(Assembly::Wait(why));
        }
    }
    if let Some((observed, candidate)) = reviewed {
        let Some((_, block)) = super::exec_template(node, &head, &fee, &observed).await?
            .filter(|(current, _)| *current == candidate) else {
            if fresh { return Ok(Assembly::Wait("candidate_changed_during_review")); }
            return Err(error("paid EXEC candidate changed during the group budget review"));
        };
        if fresh {
            // Only the merged close and one retained program per descriptor
            // travel. The individual draft close and draft directions do not.
            let extra = super::follow_on::panel_fee_quotes(node, &view, Some(&signers))?;
            let selected: Vec<_> = programs.values().copied().collect();
            if let Err(why) = misaka_cli::paid_registration::template_mass::carrier(
                &node.params, &block, &fee, &payload, &extra, &selected,
            ) {
                if why.is::<misaka_cli::paid_registration::template_mass::Occupied>() {
                    return Ok(Assembly::Wait("candidate_mass_or_input_unavailable"));
                }
                return Err(error(why));
            }
        }
    }
    publication.check(node, &head).await?;
    let payload_id = signing_journal::digest(&payload)?;
    let terms = (tip, view.parent, view.committed_root, blue, daa, payload_id,
        fee.accepting_daa, fee.approved_fee_cap(), &fee.output, grants);
    let request = serde_json::json!({"fee":fee.point,"payload":payload_id});
    let (journal, step) = match grant {
        Some(grant) => {
            // Keep the original manifest inventory and request byte-for-byte.
            let prepared = super::grant_inventory::prepare(node.params.genesis.hash, output, epoch.assignment, None,
                terms, points, mode)?;
            let journal = grant.reserve(&node.params, tip, view.parent, &close, &payload, fee.point,
                &slots, blue, daa, retained_stages.as_deref().ok_or_else(|| error("missing original EXEC drafts"))?)?;
            let step = if mode == Mode::Held {
                signing_journal::Step::Saved(journal.inspect::<kaspa_rpc_core::RpcTransaction>("producer-fee", &request, 512 << 10)?
                    .ok_or_else(|| error("protected stop: shared EXEC lost its original producer fee"))?)
            } else {
                journal.begin("producer-fee", &request, 512 << 10)?
            };
            prepared.commit().map_err(error)?;
            (journal, step)
        }
        None => {
            let (inputs, drafts) = direct_pin.ok_or_else(|| error("missing direct EXEC authority"))?;
            if watch::direct_inputs(funding, signers_path)?.0 != inputs {
                return Err(error("direct EXEC fee or signer authorization changed during review"));
            }
            let scope = signing_journal::digest(&(node.params.consensus_params_id(), node.params.consensus_schedule_id(),
                node.params.isolated_gc2_profile().map(|p| p.id()), terms, inputs, drafts))?;
            direct::reserve(&super::grant_inventory::root()?, output, node.params.genesis.hash,
                epoch.assignment, scope, &points, &request)?
        }
    };
    let transaction = match step {
        signing_journal::Step::Saved(transaction) => transaction,
        signing_journal::Step::Fresh(pending) => {
            let transaction = fund(&Config::new(node.params.clone()), fee, payload).map_err(error)?;
            pending.complete(&transaction)?;
            transaction
        }
    };
    let mut transactions = vec![transaction];
    transactions.extend(programs.values().map(|tx| kaspa_rpc_core::RpcTransaction::from(*tx)));
    let mut packet = serde_json::json!({"point":view.parent,"transactions":transactions});
    if let panel_directions::Attachment::SelectedTipChanged(why) =
        panel_directions::attach_journaled(node, &view.state, epoch.assignment, tip, blue, daa, &mut packet, signers, Some(&journal)).await?
    {
        return Err(why);
    }
    let payees = packet["panelPayees"].as_array().ok_or_else(|| error("missing verified shared PANEL payees"))?;
    if payees.len() != policy.candidates.len() {
        return Err(error("shared EXEC requires signed payee directions covering the selected PANEL"));
    }
    let native: Vec<kaspa_rpc_core::RpcTransaction> = serde_json::from_value(packet["transactions"].clone()).map_err(error)?;
    let native = native.into_iter().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
    check_reserved_supplier_spends(&view.state, &native)?;
    if native.iter().flat_map(|tx| &tx.inputs).any(|input| view.state.bond(&PalwBondKeyV2(input.previous_outpoint)).is_some()) {
        return Err(error("a shared EXEC fee input is a registered bond"));
    }
    if grant.is_none() && worker_sink(node).await? != tip {
        return Err(error("selected parent changed during shared EXEC assembly"));
    }
    // A resident worker retains completed signatures even if its parent moved.
    // It may only resubmit this packet at that original parent.
    match grant {
        Some(grant) => grant.publish(output, tip, &node.params, &packet)?,
        None => save(output, tip, &node.params, &packet)?,
    }
    println!("{}", serde_json::json!({
        "outcome":"shared_exec_prepared", "selectedParent":tip, "freeze":Hash64::from_bytes(freeze),
        "slots":slots
    }));
    Ok(Assembly::Prepared)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_panel_uses_both_original_cuts_without_adding_a_daa_tick() {
        assert!(timely_panel(10, 14, 15, 14));
        assert!(timely_panel(14, 14, 15, 14));
        assert!(!timely_panel(10, 15, 15, 16));
        assert!(!timely_panel(10, 15, 16, 14));
        assert!(!timely_panel(15, 14, 15, 16));
        assert!(!timely_panel(u64::MAX, 14, u64::MAX, u64::MAX));
    }
}
