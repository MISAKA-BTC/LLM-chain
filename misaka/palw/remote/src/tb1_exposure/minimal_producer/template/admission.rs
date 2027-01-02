//! W14 pre-sign check of the same funded Original used at production.
use super::*;

pub fn response_stock(
    root: &Path,
    params: &Params,
    native: &dyn ConsensusApi,
    tip: Hash64,
    daa: u64,
    trial: &ResidentJobTrialV1,
) -> io::Result<[TransactionOutpoint; 2]> {
    let read = |name: &str, cap| optional_file(&root.join(name), cap)?.ok_or_else(|| io::Error::from(io::ErrorKind::WouldBlock));
    let raw = read("minimal-original-producer-v2.json", 8 << 20)?;
    let cfg: Settings = serde_json::from_slice(&raw)?;
    if !params.is_paid_split_genesis() || cfg.version != 3 || trial.offer.version != 2 {
        return Err(invalid("expected W14 resident Original"));
    }
    let (auth, keys, authority) = verify_policy(root, params, &cfg, &raw, daa)?;
    let public = keys.each_ref().map(|k| *k.verification_key.as_ref());
    let signed: SignedOriginalTemplateV3 = serde_json::from_slice(&read(FILE, 8 << 20)?)?;
    signed.verify(&public)?;
    let consent: SignedJobTemplateV1 = borsh::from_slice(&read("resident-job-template-v2.borsh", 1 << 20)?)?;
    let t = &signed.terms;
    let base = &auth.terms;
    let template = consent.minimal()?;
    let profile = params.palw_fast_final600.ok_or_else(|| invalid("missing Job profile"))?;
    template.check_trial(trial, profile.network)?;
    if t.genesis != cfg.genesis
        || t.profile != cfg.profile
        || t.base_authority != authority
        || template.id()? != t.job_template
        || t.job_template != trial.template
        || t.jobs.len() != template.base.original_fee_inputs.len()
        || cfg.jobs.len().checked_add(t.jobs.len()).is_none_or(|n| n > base.maximum_jobs as usize)
        || template.base.genesis != cfg.genesis
        || template.base.profile != cfg.profile
        || template.base.job.owner != public[0]
        || template.base.not_before_daa < base.not_before_daa
        || template.base.expires_daa > base.expires_exclusive_daa
        || [t.owner, t.producer, t.supplier] != [base.owner, base.producer, base.supplier]
    {
        return Err(invalid("Original or response authority changed before Job signing"));
    }
    let mut lots = std::collections::BTreeSet::new();
    for j in &t.jobs {
        let s = &j.supplier;
        if j.ordinal >= t.jobs.len() as u64
            || !lots.insert((s.bond.transaction_id, s.bond.index, s.lot))
            || s.response_inputs.iter().any(|p| {
                template.base.original_fee_inputs.contains(p)
                    || template.review_fee_inputs.contains(p)
                    || *p == template.base.job.quote.funding_bond.0
                    || *p == template.review.miner_bond.0
                    || t.jobs.iter().any(|peer| peer.supplier.bond == *p)
            })
        {
            return Err(invalid("supplier lot, ordinal or response input conflicts with Job inventory"));
        }
    }
    let s = &t.jobs.iter().find(|j| j.ordinal == trial.ordinal).ok_or_else(|| invalid("missing supplier ordinal"))?.supplier;
    let terms = SupplierTerms {
        bond: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(s.bond),
        lot: s.lot,
        principal: s.principal,
        maximum_total_fee: s.maximum_total_fee,
        max_until_exclusive: s.max_until_exclusive,
    };
    let attribution = params.palw_qf1_supplier_attribution.filter(|p| daa >= p.from_daa).ok_or(io::ErrorKind::WouldBlock)?;
    let funding = SupplierFunding {
        attribution,
        inputs: s.response_inputs,
        fees: s.response_fees,
        reuse_response_change: s.reuse_response_change,
    };
    let [a, b] = funding.inputs.map(|p| preparation::spendable(native, p));
    let entries = [a?, b?];
    let job = &trial.offer.job;
    let horizon = job
        .court
        .deadlines(daa.max(job.latest_open_daa), job.deadline_exclusive_daa, job.quote.deadline)
        .ok_or_else(|| invalid("supplier cannot cover the signed Job horizon"))?;
    let mut checked = false;
    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
        let bond = state.bond(&terms.bond).ok_or(io::ErrorKind::WouldBlock)?;
        if checked
            || state.last_point().is_none_or(|point| point.block != tip)
            || bond.pubkey.as_slice() != public[2]
            || bond.collateral < terms.principal
            || !terms.covers_liability(horizon.liability_until)
            || entries.iter().any(|e| e.block_daa_score > daa)
            || !state.minimal_supplier_pair_free(params, funding.inputs)?
            || funding.inputs.iter().any(|p| state.qf1_supplier_input_reserved(*p))
            || !funding.covers_registration(params, state, terms, trial.offer.job.local, |point| {
                funding.inputs.iter().position(|p| p == point).map(|i| entries[i].clone())
            })
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        checked = true;
        Ok(())
    })?;
    if !checked {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    // Pin the authenticated inventory. A retry of this ordinal must not
    // switch to a different payee, lot, opening or response budget.
    retain_once(root, &retained_name(authority), &borsh::to_vec(t)?)?;
    Ok(funding.inputs)
}
