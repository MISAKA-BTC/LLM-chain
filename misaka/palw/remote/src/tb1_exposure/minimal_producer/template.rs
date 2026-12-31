//! Explicit three-key consent extends only the original finite production budget.
use super::*;
use crate::tb1_exposure::resident_authority::{self as shared, ResidentJobTrialV1, SignedJobTemplateV1};
pub const ORIGINAL_TEMPLATE_DOMAIN: &[u8] = b"MISAKA/autonomous-minimal-original-template/v3";
pub const FILE: &str = "autonomous-minimal-original-template-v3.json";
#[derive(Clone, serde::Serialize, serde::Deserialize, borsh::BorshSerialize, borsh::BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct TemplateJobV3 {
    pub ordinal: u64,
    pub prompt: Vec<u32>,
    pub supplier: Supplier,
}
#[derive(serde::Serialize, serde::Deserialize, borsh::BorshSerialize, borsh::BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct OriginalTemplateTermsV3 {
    pub version: u16,
    pub genesis: Hash64,
    pub profile: Hash64,
    pub base_authority: Hash64,
    pub job_template: Hash64,
    pub owner: Hash64,
    pub producer: Hash64,
    pub supplier: Hash64,
    pub jobs: Vec<TemplateJobV3>,
    pub maximum_total_supplier_principal_sompi: u64,
    pub maximum_total_supplier_fees_sompi: u64,
    pub maximum_total_response_fees_sompi: u64,
}
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedOriginalTemplateV3 {
    pub terms: OriginalTemplateTermsV3,
    pub owner_signature: String,
    pub producer_signature: String,
    pub supplier_signature: String,
}
impl OriginalTemplateTermsV3 {
    pub fn validate(&self) -> io::Result<()> {
        if self.version != 3
            || [self.genesis, self.profile, self.base_authority, self.job_template, self.owner, self.producer, self.supplier]
                .contains(&Hash64::default())
            || self.jobs.is_empty()
            || self.jobs.len() > 512
            || self.maximum_total_supplier_principal_sompi == 0
            || self.maximum_total_supplier_fees_sompi == 0
            || self.maximum_total_response_fees_sompi == 0
        {
            return Err(invalid("Original template lacks exact source, signers or finite supplier budgets"));
        }
        let (mut principal, mut fees, mut response) = (0u64, 0u64, 0u64);
        let mut sources = std::collections::BTreeSet::new();
        for (i, j) in self.jobs.iter().enumerate() {
            let s = &j.supplier;
            if j.prompt.is_empty()
                || j.prompt.len() > 1 << 20
                || self.jobs[..i].iter().any(|prior| prior.ordinal == j.ordinal)
                || s.bond.transaction_id == Hash64::default()
                || s.principal == 0
                || s.maximum_total_fee == 0
                || s.max_until_exclusive == 0
                || s.max_until_exclusive == u64::MAX
                || s.response_inputs
                    .iter()
                    .any(|p| p.transaction_id == Hash64::default() || *p == s.bond || !sources.insert((p.transaction_id, p.index)))
            {
                return Err(invalid("Original template changes finite prompt, ordinal, supplier Bond or explicit response stock"));
            }
            principal = principal.checked_add(s.principal).ok_or_else(|| invalid("supplier principal overflow"))?;
            fees = fees.checked_add(s.maximum_total_fee).ok_or_else(|| invalid("supplier fee overflow"))?;
            response =
                s.response_fees.iter().try_fold(response, |n, f| n.checked_add(*f).ok_or_else(|| invalid("response fee overflow")))?;
        }
        if principal > self.maximum_total_supplier_principal_sompi
            || fees > self.maximum_total_supplier_fees_sompi
            || response > self.maximum_total_response_fees_sompi
        {
            return Err(invalid("Original template exceeds its signed supplier money bounds"));
        }
        Ok(())
    }
}
impl SignedOriginalTemplateV3 {
    pub fn verify(&self, keys: &[[u8; 2592]; 3]) -> io::Result<()> {
        self.terms.validate()?;
        let body = borsh::to_vec(&self.terms)?;
        for ((public, identity), signature) in keys.iter().zip([self.terms.owner, self.terms.producer, self.terms.supplier]).zip([
            &self.owner_signature,
            &self.producer_signature,
            &self.supplier_signature,
        ]) {
            if kaspa_hashes::blake2b_512_address_payload(public) != identity
                || ml_dsa_87::portable::verify(
                    &ml_dsa_87::MLDSA87VerificationKey::new(*public),
                    &body,
                    ORIGINAL_TEMPLATE_DOMAIN,
                    &decode_sig(signature)?,
                )
                .is_err()
            {
                return Err(invalid("Original template lacks exact owner, producer and supplier consent"));
            }
        }
        Ok(())
    }
}
// Keep the exact supplier rows verified for this selection. A replacement
// of the public template path must not change the inventory during a poll.
pub(super) struct Selected {
    pub(super) job: Job,
    ordinal: u64,
    terms: OriginalTemplateTermsV3,
}

fn retained_name(authority: Hash64) -> String {
    format!("minimal-original-template-authority-{authority}")
}

pub(super) fn selected(
    native: &dyn ConsensusApi,
    params: &Params,
    tip: Hash64,
    epoch: u64,
    offer: Hash64,
    root: &Path,
    cfg: &Settings,
    base: &Terms,
    authority: Hash64,
    keys: &[ml_dsa_87::MLDSA87KeyPair; 3],
) -> io::Result<Option<Selected>> {
    let Some(raw) = optional_file(&root.join(FILE), 8 << 20)? else { return Ok(None) };
    let signed: SignedOriginalTemplateV3 = serde_json::from_slice(&raw)?;
    let public = keys.each_ref().map(|k| *k.verification_key.as_ref());
    signed.verify(&public)?;
    let t = &signed.terms;
    if t.genesis != cfg.genesis
        || t.profile != cfg.profile
        || t.base_authority != authority
        || [t.owner, t.producer, t.supplier] != [base.owner, base.producer, base.supplier]
        || cfg.jobs.len().checked_add(t.jobs.len()).is_none_or(|n| n > base.maximum_jobs as usize)
    {
        return Err(invalid("Original extension changes its original configuration, keys or total job allowance"));
    }
    let template_raw = optional_file(&root.join("resident-job-template-v2.borsh"), 1 << 20)?
        .ok_or_else(|| invalid("Original extension requires its exact signed minimal Job template"))?;
    let consent: SignedJobTemplateV1 = borsh::from_slice(&template_raw)?;
    let template = consent.minimal()?;
    if template.id()? != t.job_template
        || template.base.genesis != cfg.genesis
        || template.base.profile != cfg.profile
        || template.base.job.owner != public[0]
        || template.base.not_before_daa < base.not_before_daa
        || template.base.expires_daa > base.expires_exclusive_daa
    {
        return Err(invalid("Original extension changes native Job template, owner or signed production interval"));
    }
    for j in &t.jobs {
        if usize::try_from(j.ordinal).ok().is_none_or(|i| i >= template.base.original_fee_inputs.len())
            || j.supplier.response_inputs.iter().any(|p| {
                template.base.original_fee_inputs.contains(p)
                    || template.review_fee_inputs.contains(p)
                    || *p == template.base.job.quote.funding_bond.0
                    || *p == template.review.miner_bond.0
            })
        {
            return Err(invalid("Original response stock borrows Job fees or a responsibility Bond"));
        }
    }
    kaspa_consensus_core::palw_fast_worker_v1::current(native, tip, epoch)?;
    let mut accepted = None;
    let mut called = false;
    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
        if called {
            return Err(invalid("Original template native callback repeated"));
        }
        called = true;
        let Some(row) = state.fast_cycle_offer(offer)? else { return Ok(()) };
        let actual = row.offer;
        if actual.profile != t.profile || actual.version != 2 {
            return Ok(());
        }
        let Some(lease) = state.fast_cycle_lease(actual.lease)? else { return Ok(()) };
        let initial =
            state.fast_cycle_lease(template.base.lease)?.ok_or_else(|| invalid("Original template initial lease disappeared"))?;
        let generation = shared::successor_generation(
            state,
            initial.lease.role_assignment,
            template.initial_authority,
            lease.lease.role_assignment,
            template.maximum_successor_generations,
        )?;
        if generation.is_none()
            || generation == Some(0) && actual.lease != template.base.lease
            || lease.profile.id() != t.profile
            || !lease.lease.admits_sequence(actual.cycle_sequence)
        {
            return Ok(());
        }
        let reward = state.bond(&actual.job.quote.funding_bond).ok_or_else(|| invalid("Original template reward Bond disappeared"))?;
        if reward.pubkey.as_slice() != consent.keys[1] {
            return Err(invalid("Original template reward signer differs from native ownership"));
        }
        accepted = Some(actual);
        Ok(())
    })?;
    kaspa_consensus_core::palw_fast_worker_v1::current(native, tip, epoch)?;
    if !called {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    let Some(actual) = accepted else { return Ok(None) };
    let profile = params.palw_fast_final600.ok_or_else(|| invalid("Original template profile unavailable"))?;
    for j in &t.jobs {
        let trial = ResidentJobTrialV1 { template: t.job_template, ordinal: j.ordinal, offer: actual.clone() };
        if template.check_trial(&trial, profile.network).is_err() {
            continue;
        }
        // Keep the original production authority ID and every previous debit.
        // The immutable extension cannot replenish the journal's job/byte limits.
        retain_once(root, &retained_name(authority), &borsh::to_vec(&t)?)?;
        let job = Job { offer, prompt: j.prompt.clone(), supplier: j.supplier.clone() };
        return Ok(Some(Selected { job, ordinal: j.ordinal, terms: signed.terms }));
    }
    Ok(None)
}
/// The wallet exclusion list below is a set and loses duplicate owners.
/// Check only the selected Job against its peers, before any new debit or
/// signature. Existing signed outcomes are recovered independently.
pub(super) fn check_new_sources(
    root: &Path,
    authority: Hash64,
    fixed: &[Job],
    job: &Job,
    dynamic: Option<&Selected>,
    original: TransactionOutpoint,
    review: Option<TransactionOutpoint>,
) -> io::Result<()> {
    let inventory;
    let (extra, ordinal) = if let Some(selected) = dynamic {
        (selected.terms.jobs.as_slice(), Some(selected.ordinal))
    } else {
        inventory = fixed_peers(root, authority)?;
        (inventory.as_slice(), None)
    };
    let mut peers = fixed
        .iter()
        .filter(|j| j.offer != job.offer)
        .map(|j| &j.supplier)
        .chain(extra.iter().filter(|j| Some(j.ordinal) != ordinal).map(|j| &j.supplier));
    let own = &job.supplier;
    let pays = |p| p == original || review == Some(p);
    let protected = |s: &Supplier| pays(s.bond) || s.response_inputs.iter().copied().any(pays);
    if protected(own)
        || own.response_inputs.contains(&own.bond)
        || peers.any(|other| {
            protected(other)
                || other.response_inputs.contains(&own.bond)
                || own.response_inputs.iter().any(|p| *p == other.bond || other.response_inputs.contains(p))
        })
    {
        return Err(invalid("Original or review fees and supplier response inputs must not reuse another Job's stock or Bond"));
    }
    Ok(())
}

// The fixed path uses these rows only to exclude planned stock. Once a
// template has run, removing or changing its JSON cannot release those inputs.
fn fixed_peers(root: &Path, authority: Hash64) -> io::Result<Vec<TemplateJobV3>> {
    let terms = if let Some(terms) = retained_terms(root, authority)? {
        terms
    } else if let Some(raw) = optional_file(&root.join(FILE), 8 << 20)? {
        let terms = serde_json::from_slice::<SignedOriginalTemplateV3>(&raw)?.terms;
        if terms.base_authority != authority {
            return Ok(Vec::new());
        }
        terms
    } else {
        return Ok(Vec::new());
    };
    terms.validate()?;
    Ok(terms.jobs)
}

fn retained_terms(root: &Path, authority: Hash64) -> io::Result<Option<OriginalTemplateTermsV3>> {
    // The 8 MiB JSON permits one-digit tokens plus separators, four bytes per token in Borsh.
    let Some(raw) = optional_file(&root.join(retained_name(authority)), 16 << 20)? else { return Ok(None) };
    let terms = borsh::from_slice::<OriginalTemplateTermsV3>(&raw)?;
    if terms.base_authority != authority {
        return Err(invalid("Original extension belongs to another production authority"));
    }
    Ok(Some(terms))
}

/// Fee selection must not consume explicitly planned supplier response stock.
pub fn protected_sources(root: &Path) -> io::Result<Vec<TransactionOutpoint>> {
    let mut out = Vec::new();
    if let Some(raw) = optional_file(&root.join("minimal-original-producer-v2.json"), 8 << 20)? {
        let cfg: Settings = serde_json::from_slice(&raw)?;
        for j in cfg.jobs {
            out.push(j.supplier.bond);
            out.extend(j.supplier.response_inputs);
        }
    }
    // Preserve existing reservations for the active authority even if its
    // public extension has moved. This read can only exclude fee candidates.
    if let Some(raw) = optional_file(&root.join("autonomous-minimal-original-policy-v2.json"), 65536)? {
        let policy: Authority = serde_json::from_slice(&raw)?;
        let authority = hash(&[DOMAIN, &borsh::to_vec(&policy.terms)?].concat());
        if let Some(terms) = retained_terms(root, authority)? {
            terms.validate()?;
            for j in terms.jobs {
                out.push(j.supplier.bond);
                out.extend(j.supplier.response_inputs);
            }
        }
    }
    if let Some(raw) = optional_file(&root.join(FILE), 8 << 20)? {
        let signed: SignedOriginalTemplateV3 = serde_json::from_slice(&raw)?;
        signed.terms.validate()?;
        for j in signed.terms.jobs {
            out.push(j.supplier.bond);
            out.extend(j.supplier.response_inputs);
        }
    }
    out.sort_by_key(|point| (point.transaction_id, point.index));
    out.dedup();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn signed() -> (SignedOriginalTemplateV3, [[u8; 2592]; 3]) {
        let keys: [ml_dsa_87::MLDSA87KeyPair; 3] = std::array::from_fn(|i| ml_dsa_87::generate_key_pair([70 + i as u8; 32]));
        let public = keys.each_ref().map(|k| *k.verification_key.as_ref());
        let h = Hash64::from_u64_word;
        let point = |n| TransactionOutpoint { transaction_id: h(n), index: 0 };
        let terms = OriginalTemplateTermsV3 {
            version: 3,
            genesis: h(1),
            profile: h(2),
            base_authority: h(3),
            job_template: h(4),
            owner: kaspa_hashes::blake2b_512_address_payload(&public[0]),
            producer: kaspa_hashes::blake2b_512_address_payload(&public[1]),
            supplier: kaspa_hashes::blake2b_512_address_payload(&public[2]),
            jobs: (0..2)
                .map(|i| TemplateJobV3 {
                    ordinal: i,
                    prompt: vec![1, 2, 3],
                    supplier: Supplier {
                        bond: point(5),
                        lot: 1,
                        principal: 20,
                        maximum_total_fee: 10,
                        max_until_exclusive: 100,
                        response_inputs: [point(10 + 2 * i), point(11 + 2 * i)],
                        response_fees: [1, 1],
                        reuse_response_change: false,
                    },
                })
                .collect(),
            maximum_total_supplier_principal_sompi: 40,
            maximum_total_supplier_fees_sompi: 20,
            maximum_total_response_fees_sompi: 4,
        };
        let message = borsh::to_vec(&terms).unwrap();
        let sigs = keys.each_ref().map(|k| {
            faster_hex::hex_string(ml_dsa_87::sign(&k.signing_key, &message, ORIGINAL_TEMPLATE_DOMAIN, [0; 32]).unwrap().as_slice())
        });
        (
            SignedOriginalTemplateV3 {
                terms,
                owner_signature: sigs[0].clone(),
                producer_signature: sigs[1].clone(),
                supplier_signature: sigs[2].clone(),
            },
            public,
        )
    }
    fn fixed_job(id: u64, first: u64) -> Job {
        let point = |i| TransactionOutpoint::new(Hash64::from_u64_word(i), 0);
        Job {
            offer: Hash64::from_u64_word(id),
            prompt: vec![1],
            supplier: Supplier {
                bond: point(5),
                lot: 1,
                principal: 20,
                maximum_total_fee: 10,
                max_until_exclusive: 100,
                response_inputs: [point(first), point(first + 1)],
                response_fees: [1, 1],
                reuse_response_change: true,
            },
        }
    }

    #[test]
    fn conflicting_fixed_jobs_do_not_consume_the_next_jobs_response_stock() {
        let root = tempfile::tempdir().unwrap();
        let h = Hash64::from_u64_word;
        let point = |i| TransactionOutpoint::new(h(i), 0);
        let fixed = [fixed_job(1, 10), fixed_job(2, 11), fixed_job(3, 20)];
        let check = |index: usize, original, review| {
            check_new_sources(root.path(), h(4), &fixed, &fixed[index], None, point(original), Some(point(review)))
        };
        assert!(check(0, 30, 31).is_err());
        assert!(check(1, 30, 31).is_err());
        check(2, 30, 31).unwrap();
        for (original, review) in [(10, 31), (30, 12), (30, 21), (5, 31)] {
            assert!(check(2, original, review).is_err());
        }
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
    }

    #[test]
    fn retained_extension_and_fixed_jobs_protect_each_others_stock_across_restart() {
        let root = tempfile::tempdir().unwrap();
        let h = Hash64::from_u64_word;
        let point = |i| TransactionOutpoint::new(h(i), 0);
        let fixed = [fixed_job(1, 10), fixed_job(2, 20)];
        let policy = Authority {
            terms: super::super::tests::terms(),
            owner_signature: String::new(),
            producer_signature: String::new(),
            supplier_signature: String::new(),
        };
        let authority = hash(&[DOMAIN, &borsh::to_vec(&policy.terms).unwrap()].concat());
        std::fs::write(root.path().join("autonomous-minimal-original-policy-v2.json"), serde_json::to_vec(&policy).unwrap()).unwrap();
        let mut extra = fixed_job(3, 11);
        extra.supplier.bond = point(6);
        let terms = OriginalTemplateTermsV3 {
            version: 3,
            genesis: h(1),
            profile: h(2),
            base_authority: authority,
            job_template: h(4),
            owner: h(5),
            producer: h(6),
            supplier: h(7),
            jobs: vec![TemplateJobV3 { ordinal: 1, prompt: extra.prompt.clone(), supplier: extra.supplier.clone() }],
            maximum_total_supplier_principal_sompi: 20,
            maximum_total_supplier_fees_sompi: 10,
            maximum_total_response_fees_sompi: 2,
        };
        let file = root.path().join(FILE);
        let grant = SignedOriginalTemplateV3 {
            terms,
            owner_signature: String::new(),
            producer_signature: String::new(),
            supplier_signature: String::new(),
        };
        std::fs::write(&file, serde_json::to_vec(&grant).unwrap()).unwrap();
        let check = |job: &Job, selected: Option<&Selected>| {
            check_new_sources(root.path(), authority, &fixed, job, selected, point(30), Some(point(31)))
        };
        assert!(check(&fixed[0], None).is_err());
        check(&fixed[1], None).unwrap();
        retain_once(root.path(), &retained_name(authority), &borsh::to_vec(&grant.terms).unwrap()).unwrap();
        std::fs::remove_file(file).unwrap();
        let protected = protected_sources(root.path()).unwrap();
        assert_eq!(protected.len(), 3);
        for i in [6, 11, 12] {
            assert!(protected.contains(&point(i)));
        }
        assert!(check(&fixed[0], None).is_err());
        check(&fixed[1], None).unwrap();
        let selected = Selected { job: extra, ordinal: 1, terms: grant.terms };
        assert!(check(&selected.job, Some(&selected)).is_err());
        let mut other = fixed_job(4, 40);
        other.supplier.bond = point(12);
        assert!(check(&other, None).is_err());
        let other = fixed_job(4, 6);
        assert!(check(&other, None).is_err());
        check_new_sources(root.path(), authority, &fixed[1..], &selected.job, Some(&selected), point(30), Some(point(31))).unwrap();
    }

    #[test]
    fn template_permission_binds_prompt_ordinal_native_template_and_all_three_owners() {
        let (mut consent, keys) = signed();
        consent.verify(&keys).unwrap();
        consent.terms.jobs[1].prompt.push(9);
        assert!(consent.verify(&keys).is_err());
        consent.terms.jobs[1].prompt.pop();
        consent.terms.job_template = Hash64::from_u64_word(99);
        assert!(consent.verify(&keys).is_err());
        let (consent, mut keys) = signed();
        keys.swap(0, 2);
        assert!(consent.verify(&keys).is_err());
    }
    #[test]
    fn template_supplier_stock_and_total_money_are_finite_before_signing() {
        let (mut consent, _) = signed();
        consent.terms.validate().unwrap();
        consent.terms.maximum_total_supplier_principal_sompi = 39;
        assert!(consent.terms.validate().is_err());
        consent.terms.maximum_total_supplier_principal_sompi = 40;
        consent.terms.jobs[1].supplier.response_inputs[0] = consent.terms.jobs[0].supplier.response_inputs[0];
        assert!(consent.terms.validate().is_err());
        let (mut consent, _) = signed();
        consent.terms.jobs[1].ordinal = consent.terms.jobs[0].ordinal;
        assert!(consent.terms.validate().is_err());
    }
}
