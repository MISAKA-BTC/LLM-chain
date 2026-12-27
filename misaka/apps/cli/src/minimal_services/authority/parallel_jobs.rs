//! Compare public resident grants before starting independent holder processes.
//! Only the optional selected projection uses RPC. Neither mode reads secret keys or signs.
use super::*;
use crate::natural_target::read_bounded;
use kaspa_consensus_core::{config::params::Params, palw_state_v2::PalwChainStateV2};
use std::collections::HashSet;

#[derive(Default)]
struct Inventory {
    holders: HashSet<Hash64>,
    sources: HashSet<TransactionOutpoint>,
}

impl Inventory {
    fn include(&mut self, holder: Hash64, points: impl IntoIterator<Item = TransactionOutpoint>) -> CliResult {
        if !self.holders.insert(holder) {
            return Err(fail("parallel Jobs require distinct authorized holders"));
        }
        for point in points {
            if point.transaction_id == Hash64::default() || !self.sources.insert(point) {
                return Err(fail(format!("missing or overlapping parallel Job funding {}:{}", point.transaction_id, point.index)));
            }
        }
        Ok(())
    }
}

fn signed_policy(kind: Kind, path: &Path, limit: usize) -> Result<(Draft, Hash64), CliError> {
    let raw = read_bounded(path, limit)?;
    let (terms, vk, signature) = match kind {
        Kind::CycleWorker => {
            let policy: SignedCycleWorkerPolicyV1 = serde_json::from_slice(&raw).map_err(fail)?;
            (value(&policy.terms)?, policy.verification_key_hex, policy.signature_hex)
        }
        Kind::OperationPolicy => {
            let policy: legacy::SignedAutonomousOperationPolicyV1 = serde_json::from_slice(&raw).map_err(fail)?;
            (value(&policy.terms)?, policy.verification_key_hex, policy.signature_hex)
        }
        _ => return Err(fail("unexpected parallel Job authority")),
    };
    let d = draft(kind, &terms, None, None)?;
    let key = key_hex(&Value::String(vk))?;
    verify(&d, &[key], &[proof(&Value::String(signature))?])?;
    Ok((d, kaspa_consensus_core::palw_fast_final600::permit::owner_key_commitment(&key)))
}

#[cfg(unix)]
pub(super) async fn selected(
    ctx: &Ctx,
    tip: Hash64,
    jobs: usize,
    sequence: u64,
    daa: u64,
    roots: &[PathBuf],
) -> Result<Value, CliError> {
    let node = crate::wallet::connect(ctx).await?;
    crate::paid_submission::check_paid_profile(&node).await?;
    let (view, head) = crate::paid_submission::selected_carriage(&node, tip).await?;
    if head.daa_score != daa {
        return Err(fail("parallel Job DAA differs from pinned selected header"));
    }
    let mut report = review(jobs, sequence, daa, roots, Some((&node.params, &view.state)))?;
    if node.client.get_block_dag_info().await.map_err(fail)?.sink != tip {
        return Err(fail("selected tip changed during parallel Job preflight"));
    }
    report["capacityAt"] = serde_json::json!({"tip":tip,"parent":view.parent,"parentDaa":view.parent_daa,"root":view.committed_root});
    Ok(report)
}

pub(super) fn review(
    jobs: usize,
    sequence: u64,
    daa: u64,
    roots: &[PathBuf],
    selected: Option<(&Params, &PalwChainStateV2)>,
) -> Result<Value, CliError> {
    if jobs < 2 || roots.len() != jobs {
        return Err(fail(format!(
            "parallel Job preflight requires one independent holder per Job (requested {jobs}, supplied {})",
            roots.len()
        )));
    }
    let mut locked = HashSet::<TransactionOutpoint>::new();
    if let Some((_, state)) = selected {
        locked.extend(state.fast_job_locked_fee_outpoints().map_err(fail)?);
        locked.extend(state.tb1_edge_locked_fee_outpoints().map_err(fail)?);
        locked.extend(state.minimal_review_fee_locked_outpoints().map_err(fail)?);
        locked.extend(state.gc2_native_locked_fee_outpoints().map_err(fail)?);
    }
    let unlocked = |point: &TransactionOutpoint| {
        !locked.contains(point)
            && selected.is_none_or(|(_, state)| state.bond(&kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(*point)).is_none())
    };
    let mut occupied = None;
    let mut inventory = Inventory::default();
    let mut context = None;
    let mut rows = Vec::new();
    for root in roots {
        let (worker, operational_key) = signed_policy(Kind::CycleWorker, &root.join("fast-cycle-worker-policy-v1.json"), 65536)?;
        let w: CycleWorkerPolicyTermsV1 = from(&worker.terms)?;
        let (operation, _) = signed_policy(Kind::OperationPolicy, &root.join("autonomous-operation-policy-v1.json"), 1 << 20)?;
        let payer: legacy::AutonomousOperationPolicyV1 = from(&operation.terms)?;
        let plan: legacy::CommonFeePlanV1 =
            serde_json::from_slice(&read_bounded(&root.join("common-fees.json"), 1 << 20)?).map_err(fail)?;
        let raw = read_bounded(&root.join("resident-job-template-v2.borsh"), 1 << 20)?;
        let signed: SignedJobTemplateV1 = borsh::from_slice(&raw).map_err(fail)?;
        let t = signed.minimal().map_err(fail)?;
        let b = &t.base;
        let current = (w.genesis, w.consensus_params, w.consensus_schedule, w.profile, payer.network);
        if context.replace(current).is_some_and(|old| old != current)
            || (payer.genesis, payer.consensus_params, payer.consensus_schedule, payer.fast_final_profile)
                != (w.genesis, w.consensus_params, w.consensus_schedule, Some(w.profile))
            || (b.genesis, b.profile, b.worker_policy) != (w.genesis, w.profile, worker.id)
            || u32::from(t.maximum_successor_generations) >= w.maximum_leases
            || b.first_sequence < w.first_sequence
            || b.end_sequence_exclusive > w.end_sequence_exclusive
            || b.not_before_daa < w.not_before_daa
            || b.expires_daa > w.expires_daa
            || !(b.first_sequence..b.end_sequence_exclusive).contains(&sequence)
            || !(b.not_before_daa..b.expires_daa).contains(&daa)
            || !(payer.not_before_daa..payer.expires_daa).contains(&daa)
        {
            return Err(fail("parallel Job differs from its signed worker, network, profile or original time window"));
        }
        if plan.genesis != w.genesis
            || plan.id().map_err(fail)? != payer.fee_plan
            || !plan
                .entries
                .iter()
                .any(|e| e.assignment == worker.id && e.packet == "resident-job-v2.packet" && e.outpoint == "ordinary-policy")
            || payer.authorized_sources.is_empty()
            || b.maximum_total_original_fees_sompi < b.original_fee.maximum_fee
            || t.maximum_total_review_fees_sompi < t.review.fee_maximum_sompi
        {
            return Err(fail("parallel Job lacks a dedicated carrier grant or sufficient signed fee limits"));
        }
        let mut selected_lease = None;
        if let Some((params, state)) = selected {
            let lease = t
                .selected_lease(state, sequence)
                .map_err(fail)?
                .ok_or_else(|| fail("parallel Job lacks an active certified lease for the requested sequence"))?;
            if !lease.lease.operational_keys.contains(&operational_key)
                || state.fast_cycle_queue(lease.id(), sequence).map_err(fail)?.is_some()
            {
                return Err(fail("parallel Job holder is outside the selected lease or its queue is frozen"));
            }
            selected_lease = Some(lease.id());
            payer.check_params(params).map_err(fail)?;
            let profile = params
                .palw_fast_final600_at(daa)
                .filter(|p| p.id() == b.profile)
                .ok_or_else(|| fail("Job profile inactive at selected tip"))?;
            t.review.check_policy(&profile.review.ok_or_else(|| fail("missing minimal review policy"))?).map_err(fail)?;
            if b.jobs_per_cycle > profile.max_jobs_per_cycle
                || !profile.permits_job_class(b.job.class_id)
                || b.job.gc2.resource_envelope != profile.capacity_commitment
                || state.bond(&b.job.quote.funding_bond).is_none_or(|bond| bond.pubkey.as_slice() != signed.keys[1])
                || state.bond(&t.review.miner_bond).is_none()
            {
                return Err(fail("parallel Job exceeds profile limits or lacks its selected reward owner or miner Bond"));
            }
            // check_finite bounds the complete ordinal range and both vectors.
            let first = ((sequence - b.first_sequence) * b.jobs_per_cycle) as usize;
            let end = first + b.jobs_per_cycle as usize;
            if !b.original_fee_inputs[first..end].iter().zip(&t.review_fee_inputs[first..end]).any(|(a, b)| unlocked(a) && unlocked(b))
            {
                return Err(fail("every Original/review pair for this cycle has a selected lock"));
            }
            if occupied.is_none() {
                occupied = Some(state.check_parallel_job_room(params, b.profile, sequence, jobs).map_err(fail)?);
            }
        }
        // Count a Bond once within a holder. Do not share any named Bond or
        // fee input with a different holder, including later template slots.
        let named = plan
            .entries
            .iter()
            .filter(|entry| entry.outpoint.contains(':'))
            .map(|entry| crate::bond::parse_outpoint(&entry.outpoint))
            .collect::<Result<HashSet<_>, _>>()?;
        if !payer.authorized_sources.iter().any(|p| !named.contains(p) && unlocked(p)) {
            return Err(fail("all parallel Job carrier sources are locked or dedicated to other packets"));
        }
        let bonds = HashSet::from([b.job.quote.funding_bond.0, t.review.miner_bond.0]);
        inventory.include(
            w.holder,
            bonds
                .into_iter()
                .chain(b.original_fee_inputs.iter().copied())
                .chain(t.review_fee_inputs.iter().copied())
                .chain(payer.authorized_sources.iter().copied().filter(|p| !named.contains(p)))
                .chain(named.iter().copied()),
        )?;
        rows.push(serde_json::json!({"holder":w.holder,"worker":worker.id,"template":t.id().map_err(fail)?,
            "genesis":w.genesis,"profile":w.profile,"initialLease":b.lease,"selectedLease":selected_lease,"operation":operation.id,
            "carrierSources":payer.authorized_sources.len()}));
    }
    Ok(serde_json::json!({"jobs":jobs,"sequence":sequence,"daa":daa,"holders":rows,"signaturesVerified":true,
        "occupiedBefore":occupied,"selectedFundsChecked":false,"capacityReserved":false,"nativeAdmissionConfirmed":false,"submitted":false}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_jobs_reject_a_missing_holder_before_loading_any_grant() {
        assert!(review(2, 1, 10, &[PathBuf::from("missing")], None).unwrap_err().msg.contains("independent holder"));
        assert!(review(0, 1, 10, &[], None).is_err());
    }

    #[test]
    fn parallel_jobs_do_not_count_an_alias_or_reuse_any_funding_role() {
        let [a, b] = [1, 2].map(Hash64::from_u64_word);
        let points = |n| (0..4).map(move |i| TransactionOutpoint::new(n, i));
        let mut inventory = Inventory::default();
        inventory.include(a, points(a)).unwrap();
        assert!(inventory.include(a, points(b)).is_err());
        inventory.include(b, points(b)).unwrap();
        for p in points(a) {
            let mut inventory = Inventory::default();
            inventory.include(a, points(a)).unwrap();
            assert!(inventory.include(b, points(b).chain([p])).is_err());
        }
    }
}
