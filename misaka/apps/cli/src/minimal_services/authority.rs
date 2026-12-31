//! Reviewable preparation and purpose-specific signing of finite local mandates.
use super::*;
mod parallel_jobs;
mod transition;
use borsh::BorshSerialize;
use kaspa_consensus_core::palw_fast_final600::offer::JobOfferV1;
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87Signature, MLDSA87VerificationKey};
use misaka_palw_remote::tb1_exposure::{
    minimal_miner_vote::successors as miner,
    minimal_producer::{self as producer, template as production},
    resident_authority::{self as schema, legacy, *},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
const MAX_DOCUMENT: usize = 8 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Kind {
    CycleWorker,
    ReviewRandomness,
    CycleLease,
    DutyKeys,
    JobTemplate,
    PublicationSuccessors,
    PaymentSuccessors,
    MinerSuccessors,
    OriginalPolicy,
    OriginalTemplate,
    OperationPolicy,
    Tb1Continuation,
    MinimalPayments,
    WorkerPolicy,
    CommonFees,
    ManagedArchives,
    OriginalSettings,
    NativeLease,
    ResidentPublication,
    ReviewWorkerSettings,
    MinerWorkerSettings,
    MinimalCollector,
    ReviewGateway,
    MinerGateway,
}
#[derive(clap::Args, Debug)]
pub(crate) struct AuthorityArgs {
    #[command(subcommand)]
    command: Command,
}
#[derive(clap::Subcommand, Debug)]
enum Command {
    /// Review or co-sign a T12 G14-only amendment without issuing new spending limits.
    G14Transition(transition::Args),
    /// Check one independent signed v2 Job and carrier mandate per holder.
    ParallelJobs {
        #[arg(long)]
        jobs: usize,
        /// Also project aggregate Court and cycle capacity at this tip's committed parent.
        #[arg(long)]
        pinned_block: Option<Hash64>,
        #[arg(long)]
        sequence: u64,
        #[arg(long)]
        daa: u64,
        /// Directory containing public signed policies, fee plan and Job template. Repeat per holder.
        #[arg(long, required = true)]
        holder: Vec<PathBuf>,
        #[arg(long)]
        json: bool,
    },
    /// Derive the exact public key identities used by local policies and native leases.
    KeyIdentity {
        #[arg(long)]
        public_key_file: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Validate concrete terms and save the exact reviewable signing request.
    Prepare {
        #[arg(long, value_enum)]
        kind: Kind,
        #[arg(long)]
        terms: PathBuf,
        /// Prepared native v2 offer; required only for a Job template.
        #[arg(long)]
        offer: Option<PathBuf>,
        /// Required with resident-publication: exact adopted IDs from the public native manifest.
        #[arg(long)]
        consensus_params: Option<kaspa_hashes::Hash>,
        #[arg(long)]
        consensus_schedule: Option<kaspa_hashes::Hash>,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Sign the unchanged prepared terms with keys in the displayed role order.
    Sign {
        #[arg(long)]
        prepared: PathBuf,
        #[arg(long)]
        key_file: Vec<PathBuf>,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Sign only this custodian's part of a prepared public Testnet12 v3 duty policy.
    SignDutyPart {
        #[arg(long)]
        prepared: PathBuf,
        #[arg(long, value_enum)]
        role: DutyRole,
        #[arg(long)]
        key_file: PathBuf,
        /// New file containing the public key and signature for this role.
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Verify both public parts against the same prepared terms and save the ordinary duty policy.
    CombineDutyParts {
        #[arg(long)]
        prepared: PathBuf,
        #[arg(long)]
        owner_part: PathBuf,
        #[arg(long)]
        worker_part: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Verify a signed mandate or inspect an unsigned finite configuration.
    Inspect {
        #[arg(long, value_enum)]
        kind: Kind,
        #[arg(long)]
        input: PathBuf,
        /// Public ML-DSA-87 hex files, in role order, for formats without embedded keys.
        #[arg(long)]
        public_key_file: Vec<PathBuf>,
        #[arg(long)]
        consensus_params: Option<kaspa_hashes::Hash>,
        #[arg(long)]
        consensus_schedule: Option<kaspa_hashes::Hash>,
        #[arg(long)]
        json: bool,
    },
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Prepared {
    version: u16,
    kind: Kind,
    terms: Value,
    source_offer_hex: Option<String>,
    canonical_body_hex: String,
    authority_id: Hash64,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct JobPlan {
    version: u16,
    genesis: Hash64,
    worker_policy: Hash64,
    profile: Hash64,
    lease: Hash64,
    initial_authority: Hash64,
    maximum_successor_generations: u16,
    first_sequence: u64,
    end_sequence_exclusive: u64,
    jobs_per_cycle: u64,
    not_before_daa: u64,
    expires_daa: u64,
    maximum_total_reward_sompi: u64,
    maximum_total_original_fees_sompi: u64,
    w_job_max: u128,
    original_fee_inputs: Vec<TransactionOutpoint>,
    review_fee_inputs: Vec<TransactionOutpoint>,
    maximum_total_review_fees_sompi: u64,
}
enum Identity {
    Address(Hash64),
    Legacy(Hash64),
    Exact([u8; 2592]),
    Explicit,
}
struct Draft {
    body: Vec<u8>,
    terms: Value,
    id: Hash64,
    domains: Vec<&'static [u8]>,
    identities: Vec<Identity>,
    roles: Vec<&'static str>,
}
fn from<T: DeserializeOwned>(v: &Value) -> Result<T, CliError> {
    serde_json::from_value(v.clone()).map_err(fail)
}
fn value<T: Serialize>(v: &T) -> Result<Value, CliError> {
    serde_json::to_value(v).map_err(fail)
}
fn body<T: BorshSerialize>(v: &T) -> Result<Vec<u8>, CliError> {
    borsh::to_vec(v).map_err(fail)
}
fn raw_hash(bytes: &[u8]) -> Hash64 {
    schema::authority_id(b"", bytes)
}
fn normal<T: Serialize + BorshSerialize>(
    t: &T,
    id_domain: &[u8],
    domains: Vec<&'static [u8]>,
    identities: Vec<Identity>,
    roles: Vec<&'static str>,
) -> Result<Draft, CliError> {
    let body = body(t)?;
    Ok(Draft { id: schema::authority_id(id_domain, &body), body, terms: value(t)?, domains, identities, roles })
}
fn unsigned<T: Serialize>(t: &T, id: Hash64) -> Result<Draft, CliError> {
    Ok(Draft {
        body: serde_json::to_vec_pretty(t).map_err(fail)?,
        terms: value(t)?,
        id,
        domains: vec![],
        identities: vec![],
        roles: vec![],
    })
}
fn draft(
    kind: Kind,
    v: &Value,
    offer: Option<&JobOfferV1>,
    context: Option<(kaspa_hashes::Hash, kaspa_hashes::Hash)>,
) -> Result<Draft, CliError> {
    use Identity::{Address, Exact, Explicit, Legacy};
    Ok(match kind {
        Kind::MinimalCollector => {
            let t: MinimalCollectorSettingsV2 = from(v)?;
            t.validate().map_err(fail)?;
            let (params, schedule) = context.ok_or_else(|| fail("minimal-collector requires both consensus context IDs"))?;
            unsigned(&t, t.configuration_id(params, schedule).map_err(fail)?)?
        }
        Kind::ReviewGateway | Kind::MinerGateway => {
            let t: MinimalGatewaySettingsV1 = from(v)?;
            t.validate(if kind == Kind::ReviewGateway { 3 } else { 2 }).map_err(fail)?;
            let mut d = unsigned(&t, Hash64::default())?;
            d.id = raw_hash(&d.body);
            d
        }
        Kind::NativeLease => {
            let mut t: InitialLeasePreviewV1 = from(v)?;
            let lease = t.lease().map_err(fail)?;
            t.derived_lease = Some(lease);
            unsigned(&t, lease.id())?
        }
        Kind::ResidentPublication => {
            let t: ResidentMiningSettingsV2 = from(v)?;
            t.validate().map_err(fail)?;
            let (params, schedule) =
                context.ok_or_else(|| fail("resident-publication requires both --consensus-params and --consensus-schedule"))?;
            unsigned(&t, t.configuration_id(params, schedule).map_err(fail)?)?
        }
        Kind::ReviewWorkerSettings => {
            let t: misaka_palw_remote::tb1_exposure::minimal_review_vote::MinimalReviewSettingsV2 = from(v)?;
            if t.version != 3
                || [t.genesis, t.profile, t.operator].contains(&Hash64::default())
                || t.worker_seed.as_os_str().is_empty()
                || t.model.as_os_str().is_empty()
            {
                return Err(fail("review worker settings lack exact profile, operator, model or key path"));
            }
            let mut d = unsigned(&t, Hash64::default())?;
            d.id = settings_identity(kind, &d.body).ok_or_else(|| fail("missing settings identity"))?;
            d
        }
        Kind::MinerWorkerSettings => {
            let t: misaka_palw_remote::tb1_exposure::minimal_miner_vote::MinimalMinerSettingsV2 = from(v)?;
            if t.version != 2
                || [t.genesis, t.profile, t.owner].contains(&Hash64::default())
                || t.leases.is_empty()
                || t.leases.len() > 64
                || t.leases.iter().enumerate().any(|(i, id)| *id == Hash64::default() || t.leases[..i].contains(id))
                || t.owner_seed.as_os_str().is_empty()
                || t.model.as_os_str().is_empty()
            {
                return Err(fail("miner worker settings lack exact finite leases, owner, model or key path"));
            }
            let mut d = unsigned(&t, Hash64::default())?;
            d.id = settings_identity(kind, &d.body).ok_or_else(|| fail("missing settings identity"))?;
            d
        }
        Kind::CycleWorker => {
            let t: CycleWorkerPolicyTermsV1 = from(v)?;
            t.check_finite().map_err(fail)?;
            normal(&t, WORKER_POLICY_DOMAIN, vec![WORKER_POLICY_DOMAIN], vec![Address(t.holder)], vec!["operational worker"])?
        }
        Kind::ReviewRandomness => {
            let t: ReviewRandomnessTermsV2 = from(v)?;
            t.check_finite().map_err(fail)?;
            normal(&t, REVIEW_RANDOMNESS_DOMAIN, vec![REVIEW_RANDOMNESS_DOMAIN], vec![Address(t.holder)], vec!["operational worker"])?
        }
        Kind::DutyKeys => {
            use schema::duty_keys::{DUTY_KEY_ID_DOMAIN, DUTY_KEY_OWNER_DOMAIN, DUTY_KEY_WORKER_DOMAIN, DutyKeyPolicyTermsV1};
            let t: DutyKeyPolicyTermsV1 = from(v)?;
            t.check_finite().map_err(fail)?;
            normal(
                &t,
                DUTY_KEY_ID_DOMAIN,
                vec![DUTY_KEY_OWNER_DOMAIN, DUTY_KEY_WORKER_DOMAIN],
                vec![Legacy(t.owner), Legacy(t.worker)],
                vec!["native Bond owner", "operational worker"],
            )?
        }
        Kind::CycleLease => {
            let t: CycleLeasePolicyTermsV1 = from(v)?;
            t.check_finite().map_err(fail)?;
            normal(
                &t,
                CYCLE_LEASE_ID_DOMAIN,
                vec![CYCLE_LEASE_OWNER_DOMAIN, CYCLE_LEASE_WORKER_DOMAIN],
                vec![Legacy(t.owner), Legacy(t.worker)],
                vec!["native Bond owner", "operational worker"],
            )?
        }
        Kind::JobTemplate => {
            let p: JobPlan = from(v)?;
            let offer = offer.ok_or_else(|| fail("Job template requires its prepared native v2 --offer"))?;
            if p.version != 2 || offer.version != 2 || offer.profile != p.profile || offer.lease != p.lease {
                return Err(fail("Job template differs from its explicit native offer profile or initial lease"));
            }
            let t = JobTemplateV2 {
                version: 2,
                base: JobTemplateV1 {
                    version: 1,
                    genesis: p.genesis,
                    worker_policy: p.worker_policy,
                    profile: p.profile,
                    lease: p.lease,
                    first_sequence: p.first_sequence,
                    end_sequence_exclusive: p.end_sequence_exclusive,
                    jobs_per_cycle: p.jobs_per_cycle,
                    not_before_daa: p.not_before_daa,
                    expires_daa: p.expires_daa,
                    maximum_total_reward_sompi: p.maximum_total_reward_sompi,
                    maximum_total_original_fees_sompi: p.maximum_total_original_fees_sompi,
                    w_job_max: p.w_job_max,
                    job: offer.job.clone(),
                    original_fee: offer.original_fee.clone(),
                    original_fee_inputs: p.original_fee_inputs.clone(),
                },
                initial_authority: p.initial_authority,
                maximum_successor_generations: p.maximum_successor_generations,
                review: offer.review.ok_or_else(|| fail("Job template lacks minimal review consent"))?,
                review_fee_inputs: p.review_fee_inputs.clone(),
                maximum_total_review_fees_sompi: p.maximum_total_review_fees_sompi,
            };
            t.check_finite().map_err(fail)?;
            let body = body(&t)?;
            Draft {
                id: t.id().map_err(fail)?,
                body,
                terms: value(&p)?,
                domains: JOB_DOMAINS_V2.into(),
                identities: vec![Exact(t.base.job.owner), Explicit, Exact(t.base.original_fee.payer_key)],
                roles: vec!["input owner", "native reward Bond owner", "Original and review fee payer"],
            }
        }
        Kind::PublicationSuccessors => {
            let t: PublicationSuccessorTermsV3 = from(v)?;
            t.scope.validate().map_err(fail)?;
            if t.version != 3 || [t.genesis, t.profile, t.base_configuration].contains(&Hash64::default()) {
                return Err(fail("publication extension lacks exact original configuration"));
            }
            normal(
                &t,
                PUBLICATION_SUCCESSOR_DOMAIN,
                vec![PUBLICATION_SUCCESSOR_DOMAIN],
                vec![Explicit],
                vec!["existing publication fee payer"],
            )?
        }
        Kind::PaymentSuccessors => {
            let t: PaymentSuccessorTermsV3 = from(v)?;
            t.scope.validate().map_err(fail)?;
            if t.version != 3 || [t.genesis, t.profile, t.base_policy].contains(&Hash64::default()) {
                return Err(fail("payment extension lacks exact original policy"));
            }
            normal(&t, PAYMENT_SUCCESSOR_DOMAIN, vec![PAYMENT_SUCCESSOR_DOMAIN], vec![Explicit], vec!["existing service fee payer"])?
        }
        Kind::MinerSuccessors => {
            let t: miner::MinerSuccessorTermsV3 = from(v)?;
            t.validate().map_err(fail)?;
            normal(
                &t,
                miner::MINER_SUCCESSOR_DOMAIN,
                vec![miner::MINER_SUCCESSOR_DOMAIN],
                vec![Address(t.owner)],
                vec!["Original owner"],
            )?
        }
        Kind::OriginalPolicy => {
            let t: producer::Terms = from(v)?;
            if t.version != 2
                || [t.genesis, t.profile, t.configuration, t.owner, t.producer, t.supplier].contains(&Hash64::default())
                || t.not_before_daa >= t.expires_exclusive_daa
                || t.expires_exclusive_daa == u64::MAX
                || t.maximum_jobs == 0
                || t.maximum_jobs > 512
                || t.maximum_signed_bytes == 0
                || t.maximum_retained_bytes == 0
                || t.maximum_retained_bytes > 1u64 << 50
            {
                return Err(fail("Original policy lacks exact configuration and finite original budgets"));
            }
            let signed = [producer::DOMAIN, body(&t)?.as_slice()].concat();
            Draft {
                id: raw_hash(&signed),
                body: signed,
                terms: value(&t)?,
                domains: vec![producer::DOMAIN; 3],
                identities: vec![Address(t.owner), Address(t.producer), Address(t.supplier)],
                roles: vec!["input owner", "producer", "supplier"],
            }
        }
        Kind::OriginalTemplate => {
            let t: production::OriginalTemplateTermsV3 = from(v)?;
            t.validate().map_err(fail)?;
            normal(
                &t,
                production::ORIGINAL_TEMPLATE_DOMAIN,
                vec![production::ORIGINAL_TEMPLATE_DOMAIN; 3],
                vec![Address(t.owner), Address(t.producer), Address(t.supplier)],
                vec!["input owner", "producer", "supplier"],
            )?
        }
        Kind::Tb1Continuation => {
            use legacy::continuation::{ContinuationTermsV1, DOMAIN};
            let t: ContinuationTermsV1 = from(v)?;
            t.validate().map_err(fail)?;
            normal(&t, DOMAIN, vec![DOMAIN], vec![Address(t.payer)], vec!["TB1 continuation payer"])?
        }
        Kind::OperationPolicy => {
            let t: legacy::AutonomousOperationPolicyV1 = from(v)?;
            t.validate().map_err(fail)?;
            normal(&t, legacy::OPERATION_DOMAIN, vec![legacy::OPERATION_DOMAIN], vec![Address(t.payer)], vec!["ordinary fee payer"])?
        }
        Kind::MinimalPayments => {
            let t: legacy::MinimalPaymentTermsV2 = from(v)?;
            t.check().map_err(fail)?;
            normal(
                &t,
                legacy::MINIMAL_PAYMENT_DOMAIN,
                vec![legacy::MINIMAL_PAYMENT_DOMAIN],
                vec![Address(t.payer)],
                vec!["service fee payer"],
            )?
        }
        Kind::WorkerPolicy => {
            let t: legacy::WorkerPolicyTermsV1 = from(v)?;
            t.validate_limits().map_err(fail)?;
            let domain = t.domain().map_err(fail)?;
            normal(&t, domain, vec![domain], vec![Address(t.worker)], vec!["exact configured worker"])?
        }
        Kind::CommonFees => {
            let t: legacy::CommonFeePlanV1 = from(v)?;
            t.validate().map_err(fail)?;
            unsigned(&t, t.id().map_err(fail)?)?
        }
        Kind::ManagedArchives => {
            let t: legacy::ManagedArchivePlanV1 = from(v)?;
            t.validate().map_err(fail)?;
            unsigned(&t, raw_hash(&serde_json::to_vec(&t).map_err(fail)?))?
        }
        Kind::OriginalSettings => {
            let t: producer::Settings = from(v)?;
            if t.version != 2
                || t.genesis == Hash64::default()
                || t.profile == Hash64::default()
                || t.jobs.is_empty()
                || t.jobs.len() > 512
                || [&t.model, &t.owner_seed, &t.producer_seed, &t.supplier_seed].iter().any(|p| p.as_os_str().is_empty())
                || t.jobs.iter().enumerate().any(|(i, j)| {
                    j.offer == Hash64::default()
                        || j.prompt.is_empty()
                        || j.prompt.len() > 1 << 20
                        || t.jobs[..i].iter().any(|p| p.offer == j.offer)
                })
            {
                return Err(fail("Original settings lack exact finite jobs, prompts and named signer/model paths"));
            }
            let mut d = unsigned(&t, Hash64::default())?;
            d.id = raw_hash(&d.body);
            d
        }
    })
}
fn settings_identity(kind: Kind, raw: &[u8]) -> Option<Hash64> {
    match kind {
        Kind::OriginalSettings => Some(raw_hash(raw)),
        Kind::ReviewWorkerSettings | Kind::MinerWorkerSettings => {
            Some(misaka_palw_remote::tb1_exposure::gc2_panel_vote::worker_configuration_id(raw))
        }
        _ => None,
    }
}
fn document_limit(kind: Kind) -> usize {
    match kind {
        Kind::ReviewWorkerSettings | Kind::MinerWorkerSettings => 8192,
        Kind::ResidentPublication => 16384,
        Kind::CommonFees => 1 << 20,
        Kind::ManagedArchives => 32 << 10,
        Kind::MinimalCollector | Kind::ReviewGateway | Kind::MinerGateway => 4096,
        _ => MAX_DOCUMENT,
    }
}
fn settings_context(
    params: Option<kaspa_hashes::Hash>,
    schedule: Option<kaspa_hashes::Hash>,
) -> Result<Option<(kaspa_hashes::Hash, kaspa_hashes::Hash)>, CliError> {
    match (params, schedule) {
        (None, None) => Ok(None),
        (Some(p), Some(s)) => Ok(Some((p, s))),
        _ => Err(fail("supply both consensus context IDs")),
    }
}
fn check_key(identity: &Identity, key: &[u8; 2592]) -> Result<(), CliError> {
    let matches = match identity {
        Identity::Address(id) => kaspa_hashes::blake2b_512_address_payload(key) == *id,
        Identity::Legacy(id) => kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(key) == *id,
        Identity::Exact(expected) => key == expected,
        Identity::Explicit => true,
    };
    if !matches {
        return Err(fail("explicit signer differs from the reviewed authority principal"));
    }
    Ok(())
}
fn check_keys(d: &Draft, keys: &[[u8; 2592]]) -> Result<(), CliError> {
    if keys.len() != d.identities.len() {
        return Err(fail(format!("expected {} explicit keys in role order: {}", d.identities.len(), d.roles.join(", "))));
    }
    for (key, identity) in keys.iter().zip(&d.identities) {
        check_key(identity, key)?;
    }
    Ok(())
}
fn public(path: &Path) -> Result<[u8; 2592], CliError> {
    let bytes = crate::natural_target::read_bounded(path, 6000)?;
    let s = std::str::from_utf8(&bytes).map_err(fail)?.trim();
    hex(&Value::String(s.into()), 2592)?.try_into().map_err(|_| fail("public key width differs"))
}
fn verify(d: &Draft, keys: &[[u8; 2592]], signatures: &[[u8; 4627]]) -> Result<(), CliError> {
    check_keys(d, keys)?;
    if signatures.len() != d.domains.len() {
        return Err(fail("authority signature count differs"));
    }
    for ((key, signature), domain) in keys.iter().zip(signatures).zip(&d.domains) {
        ml_dsa_87::portable::verify(&MLDSA87VerificationKey::new(*key), &d.body, domain, &MLDSA87Signature::new(*signature))
            .map_err(|_| fail("purpose-specific authority signature is invalid"))?;
    }
    Ok(())
}
fn proof(v: &Value) -> Result<[u8; 4627], CliError> {
    hex(v, 4627)?.try_into().map_err(|_| fail("signature width differs"))
}
fn key_hex(v: &Value) -> Result<[u8; 2592], CliError> {
    hex(v, 2592)?.try_into().map_err(|_| fail("public key width differs"))
}
fn signed_bytes(kind: Kind, d: &Draft, keys: &[[u8; 2592]], signatures: &[[u8; 4627]]) -> Result<Vec<u8>, CliError> {
    if kind == Kind::JobTemplate {
        return body(&SignedJobTemplateV1 {
            body: d.body.clone(),
            keys: keys.try_into().map_err(|_| fail("Job key count differs"))?,
            signatures: signatures.try_into().map_err(|_| fail("Job signature count differs"))?,
        });
    }
    let sig: Vec<_> = signatures.iter().map(|s| faster_hex::hex_string(s)).collect();
    let pk: Vec<_> = keys.iter().map(|k| faster_hex::hex_string(k)).collect();
    let result = match kind {
        Kind::DutyKeys | Kind::CycleLease => {
            serde_json::json!({"terms":d.terms,"owner_key_hex":pk[0],"worker_key_hex":pk[1],"owner_signature_hex":sig[0],"worker_signature_hex":sig[1]})
        }
        Kind::ReviewRandomness | Kind::PaymentSuccessors => serde_json::json!({"terms":d.terms,"signature_hex":sig[0]}),
        Kind::OriginalPolicy => {
            serde_json::json!({"terms":d.terms,"ownerSignature":sig[0],"producerSignature":sig[1],"supplierSignature":sig[2]})
        }
        Kind::OriginalTemplate => {
            serde_json::json!({"terms":d.terms,"owner_signature":sig[0],"producer_signature":sig[1],"supplier_signature":sig[2]})
        }
        _ => serde_json::json!({"terms":d.terms,"verification_key_hex":pk[0],"signature_hex":sig[0]}),
    };
    serde_json::to_vec_pretty(&result).map_err(fail)
}
fn save_bytes(path: &Path, bytes: &[u8]) -> Result<(), CliError> {
    let mut file = create_output(path)?;
    file.write_all(bytes).map_err(fail)?;
    file.sync_all().map_err(fail)
}
fn show(ctx: &Ctx, json: bool, kind: Kind, d: &Draft, path: &Path, verified: bool) {
    emit(
        ctx,
        json,
        serde_json::json!({"version":1,"kind":kind,"authorityId":d.id,"terms":d.terms,
        "signerRoles":d.roles,"path":path.display().to_string(),"signaturesVerified":verified,
        "nativeAdmissionConfirmed":false,"runtimeConfigurationInstalled":false}),
        |v| {
            format!(
                "Authority: {}\nKind: {:?}\nSigner order: {}\nFile: {}\nSignatures verified: {}\nNative ownership, accepted lineage, time and unspent inputs are rechecked by the ordinary worker.\n{}\n",
                d.id,
                kind,
                d.roles.join(", "),
                path.display(),
                verified,
                serde_json::to_string_pretty(&v["terms"]).unwrap_or_default()
            )
        },
    );
}
async fn native_job(ctx: &Ctx, offer: &JobOfferV1, keys: Option<&[[u8; 2592]]>) -> Result<(), CliError> {
    let bytes = body(offer)?;
    super::job::prepared(ctx, offer.source_anchor, &bytes, offer).await?;
    if let Some(keys) = keys {
        let nv = crate::wallet::connect(ctx).await?;
        let owner = super::job::reward_owner(&nv, offer).await?;
        let _ = nv.client.disconnect().await;
        if keys.get(1) != Some(&owner) {
            return Err(fail("Job template reward signer differs from its current native Bond owner"));
        }
    }
    Ok(())
}
fn read_offer(text: Option<&String>) -> Result<Option<JobOfferV1>, CliError> {
    text.map(|s| {
        decode::<JobOfferV1>(&hex(&Value::String(s.clone()), kaspa_consensus_core::palw_fast_final600::offer::MAX_BODY_BYTES)?)
    })
    .transpose()
}
fn check_replacement_key(ctx: &Ctx, kind: Kind, draft: &Draft, worker: Option<&[u8; 2592]>) -> Result<(), CliError> {
    if kind == Kind::DutyKeys
        && ctx.network == "testnet-12"
        && ctx.override_params_file.is_some()
        && ctx.paid_devnet.is_none()
        && ctx.palw_drill_genesis_salt.is_none()
    {
        use kaspa_consensus_core::network::{NetworkId, NetworkType};
        let (params, _) = crate::wallet::chain_params(ctx, NetworkId::with_suffix(NetworkType::Testnet, 12))?;
        let terms: schema::duty_keys::DutyKeyPolicyTermsV1 = from(&draft.terms)?;
        terms.check_replacement(&params, worker).map_err(fail)?;
    }
    Ok(())
}

fn check_duty_context(ctx: &Ctx, kind: Kind, draft: &Draft) -> Result<(), CliError> {
    check_replacement_key(ctx, kind, draft, None)?;
    if kind == Kind::Tb1Continuation {
        use kaspa_consensus_core::network::{NetworkId, NetworkType};
        let terms: legacy::continuation::ContinuationTermsV1 = from(&draft.terms)?;
        let params = ctx.paid_devnet.as_deref().ok_or_else(|| fail("TB1 continuation requires a pinned paid devnet"))?;
        if params.net != NetworkId::with_suffix(NetworkType::Devnet, 1)
            || !params.is_paid_devnet()
            || params.genesis.hash != terms.genesis
            || params.is_paid_rolling_court_v7()
            || params.isolated_gc2_profile().is_some()
            || params.palw_fast_final600.is_some()
            || params.palw_mad2_first.is_some()
            || params.palw_tb1_generation.is_none_or(|r| r.genesis != terms.genesis || r.activation_daa > terms.not_before_daa)
        {
            return Err(fail("TB1 continuation differs from the pinned isolated generation profile"));
        }
    }
    if kind == Kind::DutyKeys {
        let terms: schema::duty_keys::DutyKeyPolicyTermsV1 = from(&draft.terms)?;
        if terms.version == 4 {
            let params = ctx.paid_devnet.as_deref().ok_or_else(|| fail("isolated duty requires a pinned paid devnet"))?;
            terms.check_isolated_generation(params, terms.not_before_daa).map_err(fail)?;
        } else if ctx.paid_devnet.as_ref().is_some_and(|p| p.palw_tb1_generation.is_some()) {
            return Err(fail("isolated generation requires a dedicated v4 duty mandate"));
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum DutyRole {
    Owner,
    Worker,
}

impl DutyRole {
    fn index(self) -> usize {
        match self {
            Self::Owner => 0,
            Self::Worker => 1,
        }
    }
}

// Only public material travels between custodians. A part cannot be loaded as
// a signed duty policy or as a per-assignment KEY02 authorization.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DutyPart {
    version: u16,
    authority_id: Hash64,
    role: DutyRole,
    verification_key_hex: String,
    signature_hex: String,
}

struct PublicDuty(Draft);

impl PublicDuty {
    fn prepared(p: Prepared) -> Result<Self, CliError> {
        if p.version != 1 || p.kind != Kind::DutyKeys || p.source_offer_hex.is_some() || p.terms["version"] != 3 {
            return Err(fail("separate signatures require a prepared public Testnet12 v3 duty policy"));
        }
        // Rebuild both identities and domains from the existing finite policy.
        // A caller cannot supply a signing context or arbitrary message bytes.
        let d = draft(Kind::DutyKeys, &p.terms, None, None)?;
        if p.authority_id != d.id || p.canonical_body_hex != faster_hex::hex_string(&d.body) || p.terms != d.terms {
            return Err(fail("prepared duty authority changed"));
        }
        Ok(Self(d))
    }

    fn read(ctx: &Ctx, path: &Path) -> Result<Self, CliError> {
        let raw = crate::natural_target::read_bounded(path, 65536)?;
        let duty = Self::prepared(serde_json::from_slice(&raw).map_err(fail)?)?;
        check_duty_context(ctx, Kind::DutyKeys, &duty.0)?;
        Ok(duty)
    }

    fn sign_part(&self, role: DutyRole, key: &ValidatorKey, out: &Path) -> Result<(), CliError> {
        let d = &self.0;
        let public: [u8; 2592] = key.public_key().try_into().map_err(fail)?;
        check_key(&d.identities[role.index()], &public)?;
        let domain = d.domains[role.index()];
        // Claim the output before signing. An existing or interrupted file
        // must be reconciled instead of overwriting it with another signature.
        let mut file = create_output(out)?;
        let signature = key.sign_with_context(&d.body, domain);
        ml_dsa_87::portable::verify(&MLDSA87VerificationKey::new(public), &d.body, domain, &MLDSA87Signature::new(signature))
            .map_err(|_| fail("invalid duty policy signature"))?;
        let part = DutyPart {
            version: 1,
            authority_id: d.id,
            role,
            verification_key_hex: faster_hex::hex_string(&public),
            signature_hex: faster_hex::hex_string(&signature),
        };
        serde_json::to_writer_pretty(&mut file, &part).map_err(fail)?;
        file.sync_all().map_err(fail)?;
        #[cfg(unix)]
        std::fs::File::open(out.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")))
            .and_then(|dir| dir.sync_all())
            .map_err(fail)?;
        Ok(())
    }

    fn combine(&self, owner: &Path, worker: &Path) -> Result<Vec<u8>, CliError> {
        let d = &self.0;
        let mut keys = Vec::with_capacity(2);
        let mut signatures = Vec::with_capacity(2);
        for (role, path) in [(DutyRole::Owner, owner), (DutyRole::Worker, worker)] {
            let raw = crate::natural_target::read_bounded(path, 32768)?;
            let part: DutyPart = serde_json::from_slice(&raw).map_err(fail)?;
            if part.version != 1 || part.role != role || part.authority_id != d.id {
                return Err(fail("duty signature part has a different role or authority"));
            }
            keys.push(key_hex(&Value::String(part.verification_key_hex))?);
            signatures.push(proof(&Value::String(part.signature_hex))?);
        }
        let raw = signed_bytes(Kind::DutyKeys, d, &keys, &signatures)?;
        // Use the Holder's own complete verification before exposing any policy.
        let signed: schema::duty_keys::SignedDutyKeyPolicyV1 = serde_json::from_slice(&raw).map_err(fail)?;
        signed.verify().map_err(fail)?;
        Ok(raw)
    }
}

pub(crate) async fn run(ctx: &Ctx, args: AuthorityArgs) -> CliResult {
    match args.command {
        Command::G14Transition(options) => transition::run(ctx, options),
        Command::ParallelJobs { jobs, sequence, daa, holder, pinned_block, json } => {
            let report = match pinned_block {
                None => parallel_jobs::review(jobs, sequence, daa, &holder, None)?,
                #[cfg(unix)]
                Some(tip) => parallel_jobs::selected(ctx, tip, jobs, sequence, daa, &holder).await?,
                #[cfg(not(unix))]
                Some(_) => return Err(fail("selected state carriage requires Unix")),
            };
            emit(ctx, json, report, |v| serde_json::to_string_pretty(v).unwrap_or_default());
            Ok(())
        }
        Command::KeyIdentity { public_key_file, json } => {
            let key = public(&public_key_file)?;
            let value = serde_json::json!({"publicKeyHex":faster_hex::hex_string(&key),
                "addressPayload":kaspa_hashes::blake2b_512_address_payload(&key),
                "mldsa87KeyId":kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(&key),
                "operationalKeyCommitment":kaspa_consensus_core::palw_fast_final600::permit::owner_key_commitment(&key)});
            emit(ctx, json, value, |v| serde_json::to_string_pretty(v).unwrap_or_default());
            Ok(())
        }
        Command::Prepare { kind, terms, offer, consensus_params, consensus_schedule, out, json } => {
            let raw = crate::natural_target::read_bounded(&terms, MAX_DOCUMENT)?;
            let terms: Value = serde_json::from_slice(&raw).map_err(fail)?;
            let source_offer_hex = offer
                .as_ref()
                .map(|p| {
                    crate::natural_target::read_bounded(p, kaspa_consensus_core::palw_fast_final600::offer::MAX_BODY_BYTES)
                        .map(|b| faster_hex::hex_string(&b))
                })
                .transpose()?;
            let offer = read_offer(source_offer_hex.as_ref())?;
            if kind != Kind::JobTemplate && offer.is_some() {
                return Err(fail("--offer applies only to a Job template"));
            }
            let d = draft(kind, &terms, offer.as_ref(), settings_context(consensus_params, consensus_schedule)?)?;
            check_duty_context(ctx, kind, &d)?;
            if let Some(offer) = &offer {
                native_job(ctx, offer, None).await?;
            }
            let bytes = if d.domains.is_empty() {
                d.body.clone()
            } else {
                serde_json::to_vec_pretty(&Prepared {
                    version: 1,
                    kind,
                    terms: d.terms.clone(),
                    source_offer_hex,
                    canonical_body_hex: faster_hex::hex_string(&d.body),
                    authority_id: d.id,
                })
                .map_err(fail)?
            };
            if d.domains.is_empty() && bytes.len() > document_limit(kind) {
                return Err(fail("prepared settings exceed the runtime file bound"));
            }
            save_bytes(&out, &bytes)?;
            show(ctx, json, kind, &d, &out, false);
            Ok(())
        }
        Command::Sign { prepared, key_file, out, json } => {
            let raw = crate::natural_target::read_bounded(&prepared, MAX_DOCUMENT * 3)?;
            let p: Prepared = serde_json::from_slice(&raw).map_err(fail)?;
            let offer = read_offer(p.source_offer_hex.as_ref())?;
            let d = draft(p.kind, &p.terms, offer.as_ref(), None)?;
            check_duty_context(ctx, p.kind, &d)?;
            if p.version != 1
                || p.authority_id != d.id
                || p.canonical_body_hex != faster_hex::hex_string(&d.body)
                || d.domains.is_empty()
            {
                return Err(fail("prepared authority changed or is an unsigned configuration"));
            }
            let keys = key_file
                .iter()
                .map(|path| {
                    misaka_palw_remote::tb1_exposure::common_keys::read_operator_seed(path).map(ValidatorKey::from_seed).map_err(fail)
                })
                .collect::<Result<Vec<_>, _>>()?;
            let public = keys.iter().map(|k| <[u8; 2592]>::try_from(k.public_key()).map_err(fail)).collect::<Result<Vec<_>, _>>()?;
            check_keys(&d, &public)?;
            check_replacement_key(ctx, p.kind, &d, public.get(1))?;
            if let Some(offer) = &offer {
                native_job(ctx, offer, Some(&public)).await?;
            }
            let signatures = keys.iter().zip(&d.domains).map(|(k, domain)| k.sign_with_context(&d.body, domain)).collect::<Vec<_>>();
            verify(&d, &public, &signatures)?;
            save_bytes(&out, &signed_bytes(p.kind, &d, &public, &signatures)?)?;
            show(ctx, json, p.kind, &d, &out, true);
            Ok(())
        }
        Command::SignDutyPart { prepared, role, key_file, out, json } => {
            let duty = PublicDuty::read(ctx, &prepared)?;
            let key = misaka_palw_remote::tb1_exposure::common_keys::read_operator_seed(&key_file)
                .map(ValidatorKey::from_seed)
                .map_err(fail)?;
            if role == DutyRole::Worker {
                check_replacement_key(ctx, Kind::DutyKeys, &duty.0, Some(key.public_key().try_into().map_err(fail)?))?;
            }
            duty.sign_part(role, &key, &out)?;
            let report = serde_json::json!({
                "version": 1, "kind": "duty-key-part", "authorityId": duty.0.id, "role": role,
                "path": out.display().to_string(), "partVerified": true, "signaturesVerified": false,
                "nativeAdmissionConfirmed": false, "runtimeConfigurationInstalled": false
            });
            emit(ctx, json, report, |v| serde_json::to_string_pretty(v).unwrap_or_default());
            Ok(())
        }
        Command::CombineDutyParts { prepared, owner_part, worker_part, out, json } => {
            let duty = PublicDuty::read(ctx, &prepared)?;
            let bytes = duty.combine(&owner_part, &worker_part)?;
            save_bytes(&out, &bytes)?;
            show(ctx, json, Kind::DutyKeys, &duty.0, &out, true);
            Ok(())
        }
        Command::Inspect { kind, input, public_key_file, consensus_params, consensus_schedule, json } => {
            let raw = crate::natural_target::read_bounded(&input, document_limit(kind))?;
            if kind == Kind::JobTemplate {
                let signed: SignedJobTemplateV1 = borsh::from_slice(&raw).map_err(fail)?;
                let t = signed.minimal().map_err(fail)?;
                let info = serde_json::json!({"version":2,"kind":kind,"authorityId":t.id().map_err(fail)?,"genesis":t.base.genesis,
                    "profile":t.base.profile,"workerPolicy":t.base.worker_policy,"initialLease":t.base.lease,"initialAuthority":t.initial_authority,
                    "maximumSuccessorGenerations":t.maximum_successor_generations,"firstSequence":t.base.first_sequence,
                    "endSequenceExclusive":t.base.end_sequence_exclusive,"jobsPerCycle":t.base.jobs_per_cycle,
                    "maximumRewardSompi":t.base.maximum_total_reward_sompi,"maximumOriginalFeesSompi":t.base.maximum_total_original_fees_sompi,
                    "maximumReviewFeesSompi":t.maximum_total_review_fees_sompi,"originalInputs":t.base.original_fee_inputs,
                    "reviewInputs":t.review_fee_inputs,"signaturesVerified":true,"nativeAdmissionConfirmed":false});
                emit(ctx, json, info, |v| serde_json::to_string_pretty(v).unwrap_or_default());
                return Ok(());
            }
            let v: Value = serde_json::from_slice(&raw).map_err(fail)?;
            let unsigned = matches!(
                kind,
                Kind::CommonFees
                    | Kind::ManagedArchives
                    | Kind::OriginalSettings
                    | Kind::NativeLease
                    | Kind::ResidentPublication
                    | Kind::ReviewWorkerSettings
                    | Kind::MinerWorkerSettings
                    | Kind::MinimalCollector
                    | Kind::ReviewGateway
                    | Kind::MinerGateway
            );
            let mut d =
                draft(kind, if unsigned { &v } else { &v["terms"] }, None, settings_context(consensus_params, consensus_schedule)?)?;
            check_duty_context(ctx, kind, &d)?;
            // Runtime worker/producer identities bind the exact existing bytes,
            // including whitespace. Inspection never substitutes reserialization.
            if let Some(actual) = settings_identity(kind, &raw) {
                d.id = actual;
            }
            if unsigned {
                show(ctx, json, kind, &d, &input, false);
                return Ok(());
            }
            if kind == Kind::DutyKeys {
                let _: schema::duty_keys::SignedDutyKeyPolicyV1 = serde_json::from_slice(&raw).map_err(fail)?;
            }
            if kind == Kind::Tb1Continuation {
                let _: legacy::continuation::SignedContinuationV1 = serde_json::from_slice(&raw).map_err(fail)?;
            }
            let supplied = public_key_file.iter().map(|p| public(p)).collect::<Result<Vec<_>, _>>()?;
            let (public, proofs) = match kind {
                Kind::DutyKeys | Kind::CycleLease => (
                    vec![key_hex(&v["owner_key_hex"])?, key_hex(&v["worker_key_hex"])?],
                    vec![proof(&v["owner_signature_hex"])?, proof(&v["worker_signature_hex"])?],
                ),
                Kind::ReviewRandomness | Kind::PaymentSuccessors => (supplied.clone(), vec![proof(&v["signature_hex"])?]),
                Kind::OriginalPolicy => (
                    supplied.clone(),
                    vec![proof(&v["ownerSignature"])?, proof(&v["producerSignature"])?, proof(&v["supplierSignature"])?],
                ),
                Kind::OriginalTemplate => (
                    supplied.clone(),
                    vec![proof(&v["owner_signature"])?, proof(&v["producer_signature"])?, proof(&v["supplier_signature"])?],
                ),
                _ => (vec![key_hex(&v["verification_key_hex"])?], vec![proof(&v["signature_hex"])?]),
            };
            if !supplied.is_empty() && supplied != public {
                return Err(fail("embedded authority keys differ from requested public keys"));
            }
            verify(&d, &public, &proofs)?;
            show(ctx, json, kind, &d, &input, true);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Serialize, Deserialize, BorshSerialize)]
    struct WideTerms {
        w_job_max: u128,
    }
    #[test]
    fn prepared_json_preserves_and_signs_the_entire_u128_native_work_range() {
        let key = ValidatorKey::from_seed([48; 32]);
        let public = [<[u8; 2592]>::try_from(key.public_key()).unwrap()];
        for n in [u128::from(u64::MAX) + 1, u128::MAX] {
            let terms = WideTerms { w_job_max: n };
            let first = normal(
                &terms,
                b"test-wide-authority",
                vec![b"test-wide-authority"],
                vec![Identity::Exact(public[0])],
                vec!["test owner"],
            )
            .unwrap();
            let request = Prepared {
                version: 1,
                kind: Kind::JobTemplate,
                terms: first.terms.clone(),
                source_offer_hex: None,
                canonical_body_hex: faster_hex::hex_string(&first.body),
                authority_id: first.id,
            };
            let encoded = serde_json::to_vec(&request).unwrap();
            let decoded: Prepared = serde_json::from_slice(&encoded).unwrap();
            let restored: WideTerms = from(&decoded.terms).unwrap();
            assert_eq!(restored.w_job_max, n);
            let second = normal(
                &restored,
                b"test-wide-authority",
                vec![b"test-wide-authority"],
                vec![Identity::Exact(public[0])],
                vec!["test owner"],
            )
            .unwrap();
            assert_eq!(first.body, second.body);
            assert_eq!(decoded.authority_id, second.id);
            let signature = [key.sign_with_context(&first.body, b"test-wide-authority")];
            verify(&second, &public, &signature).unwrap();
            let changed = normal(
                &WideTerms { w_job_max: n - 1 },
                b"test-wide-authority",
                vec![b"test-wide-authority"],
                vec![Identity::Exact(public[0])],
                vec!["test owner"],
            )
            .unwrap();
            assert!(verify(&changed, &public, &signature).is_err());
        }
    }
    #[test]
    fn inspecting_existing_worker_settings_keeps_raw_file_identity_including_whitespace() {
        let t = misaka_palw_remote::tb1_exposure::minimal_review_vote::MinimalReviewSettingsV2 {
            version: 3,
            genesis: Hash64::from_u64_word(1),
            profile: Hash64::from_u64_word(2),
            operator: Hash64::from_u64_word(3),
            worker_seed: "worker.seed".into(),
            model: "model.bin".into(),
        };
        let compact = serde_json::to_vec(&t).unwrap();
        let pretty = serde_json::to_vec_pretty(&t).unwrap();
        assert_ne!(compact, pretty);
        let a = settings_identity(Kind::ReviewWorkerSettings, &compact).unwrap();
        let b = settings_identity(Kind::ReviewWorkerSettings, &pretty).unwrap();
        assert_ne!(a, b);
        let v: Value = serde_json::from_slice(&compact).unwrap();
        let prepared = draft(Kind::ReviewWorkerSettings, &v, None, None).unwrap();
        assert_eq!(prepared.body, pretty);
        assert_eq!(prepared.id, b);
        assert_eq!(a, misaka_palw_remote::tb1_exposure::gc2_panel_vote::worker_configuration_id(&compact));
        // Inspect uses the actual raw input identity, not prepared.id.
        assert_ne!(settings_identity(Kind::ReviewWorkerSettings, &compact).unwrap(), prepared.id);
    }

    fn duty_fixture() -> (ValidatorKey, ValidatorKey, [[u8; 2592]; 2], Value) {
        let owner = ValidatorKey::from_seed([71; 32]);
        let worker = ValidatorKey::from_seed([72; 32]);
        let keys = [<[u8; 2592]>::try_from(owner.public_key()).unwrap(), <[u8; 2592]>::try_from(worker.public_key()).unwrap()];
        let id = |n| Hash64::from_u64_word(n);
        let terms = serde_json::json!({
            "version":1,"genesis":id(1),
            "consensus_params":kaspa_hashes::Hash::from_u64_word(2),
            "consensus_schedule":kaspa_hashes::Hash::from_u64_word(3),
            "profile":id(4),"initial_assignment":id(5),"initial_authority":id(6),
            "owner":kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(&keys[0]),
            "worker":kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(&keys[1]),
            "channels":[id(7),id(8),id(9)],"maximum_successor_generations":2,
            "not_before_daa":10,"expires_daa":200,"drain_until_daa":500,
            "maximum_bindings":2,"maximum_signed_bytes":1048576,
            "maximum_retained_bytes":4194304,"maximum_role_exposure_sompi":1000,
            "maximum_service_until_daa":900,"maximum_evidence_until_daa":1000
        });
        (owner, worker, keys, terms)
    }

    fn prepared_duty(terms: Value) -> Prepared {
        let d = draft(Kind::DutyKeys, &terms, None, None).unwrap();
        Prepared {
            version: 1,
            kind: Kind::DutyKeys,
            terms,
            source_offer_hex: None,
            canonical_body_hex: faster_hex::hex_string(&d.body),
            authority_id: d.id,
        }
    }

    fn public_terms(mut terms: Value) -> Value {
        terms["version"] = serde_json::json!(3);
        terms["genesis"] = value(&kaspa_consensus_core::config::genesis::PALW_T12_GENESIS.hash).unwrap();
        terms["profile"] = value(&kaspa_consensus_core::palw_tb1::stage_capacity::TESTNET12_INITIAL_POLICY.id()).unwrap();
        terms
    }

    #[test]
    fn separate_duty_signing_requires_the_unmodified_public_v3_preparation() {
        let (_, _, _, terms) = duty_fixture();
        assert!(PublicDuty::prepared(prepared_duty(terms.clone())).is_err());
        let terms = public_terms(terms);
        let prepared = || prepared_duty(terms.clone());
        let mut request = prepared();
        request.kind = Kind::CycleLease;
        assert!(PublicDuty::prepared(request).is_err());
        let mut request = prepared();
        request.source_offer_hex = Some(String::from("00"));
        assert!(PublicDuty::prepared(request).is_err());
        let mut request = prepared();
        request.canonical_body_hex.push_str("00");
        assert!(PublicDuty::prepared(request).is_err());
        let mut request = prepared();
        request.authority_id = Hash64::default();
        assert!(PublicDuty::prepared(request).is_err());
        let mut request = prepared();
        request.terms["expires_daa"] = serde_json::json!(201);
        assert!(PublicDuty::prepared(request).is_err());
    }

    #[test]
    fn two_public_duty_parts_produce_the_existing_policy_and_reject_substitution() {
        use schema::duty_keys::{DUTY_KEY_WORKER_DOMAIN, SignedDutyKeyPolicyV1};
        let (owner, worker, keys, terms) = duty_fixture();
        let mut terms = public_terms(terms);
        let reviewed = serde_json::to_vec_pretty(&prepared_duty(terms.clone())).unwrap();
        let duty = PublicDuty::prepared(serde_json::from_slice(&reviewed).unwrap()).unwrap();
        let owner_host = tempfile::tempdir().unwrap();
        let worker_host = tempfile::tempdir().unwrap();
        let a = owner_host.path().join("owner.json");
        let b = worker_host.path().join("worker.json");
        assert!(duty.sign_part(DutyRole::Owner, &worker, &a).is_err());
        assert!(!a.exists());
        duty.sign_part(DutyRole::Owner, &owner, &a).unwrap();
        let original = std::fs::read(&a).unwrap();
        assert!(serde_json::from_slice::<SignedDutyKeyPolicyV1>(&original).is_err());
        assert!(duty.sign_part(DutyRole::Owner, &owner, &a).is_err());
        assert_eq!(std::fs::read(&a).unwrap(), original);
        assert!(duty.combine(&a, &b).is_err());
        duty.sign_part(DutyRole::Worker, &worker, &b).unwrap();
        let raw = duty.combine(&a, &b).unwrap();
        let signed: SignedDutyKeyPolicyV1 = serde_json::from_slice(&raw).unwrap();
        assert_eq!(signed.verify().unwrap(), keys);
        assert_eq!(signed.terms.id().unwrap(), duty.0.id);
        assert_eq!(borsh::to_vec(&signed.terms).unwrap(), duty.0.body);
        assert!(duty.combine(&b, &a).is_err());
        assert!(duty.combine(&a, &a).is_err());

        terms["expires_daa"] = serde_json::json!(201);
        let different = PublicDuty::prepared(prepared_duty(terms)).unwrap();
        let other = worker_host.path().join("other.json");
        different.sign_part(DutyRole::Worker, &worker, &other).unwrap();
        assert!(duty.combine(&a, &other).is_err());
        let mut substituted: DutyPart = serde_json::from_slice(&std::fs::read(&other).unwrap()).unwrap();
        substituted.authority_id = duty.0.id;
        std::fs::write(&other, serde_json::to_vec(&substituted).unwrap()).unwrap();
        assert!(duty.combine(&a, &other).is_err());
        let mut wrong_domain: DutyPart = serde_json::from_slice(&original).unwrap();
        wrong_domain.signature_hex = faster_hex::hex_string(&owner.sign_with_context(&duty.0.body, DUTY_KEY_WORKER_DOMAIN));
        std::fs::write(&other, serde_json::to_vec(&wrong_domain).unwrap()).unwrap();
        assert!(duty.combine(&other, &b).is_err());
    }

    #[test]
    fn separate_duty_cli_takes_one_local_key_and_combines_public_parts_only() {
        use clap::Parser;
        #[derive(Parser)]
        struct TestCli {
            #[command(flatten)]
            args: AuthorityArgs,
        }
        let sign = ["authority", "sign-duty-part", "--prepared", "P", "--role", "owner", "--key-file", "K", "--out", "A"];
        let parsed = TestCli::try_parse_from(sign).unwrap();
        assert!(matches!(parsed.args.command, Command::SignDutyPart { role: DutyRole::Owner, .. }));
        let mut worker = sign;
        worker[5] = "worker";
        assert!(matches!(TestCli::try_parse_from(worker).unwrap().args.command, Command::SignDutyPart { role: DutyRole::Worker, .. }));
        assert!(TestCli::try_parse_from(sign.into_iter().chain(["--key-file", "K2"])).is_err());
        let combine = ["authority", "combine-duty-parts", "--prepared", "P", "--owner-part", "A", "--worker-part", "B", "--out", "C"];
        assert!(TestCli::try_parse_from(combine).is_ok());
        assert!(TestCli::try_parse_from(combine.into_iter().chain(["--key-file", "K"])).is_err());
    }

    #[test]
    fn duty_key_policy_keeps_owner_worker_domains_and_finite_lineage() {
        use schema::duty_keys::{DUTY_KEY_OWNER_DOMAIN, DUTY_KEY_WORKER_DOMAIN, DutyKeyPolicyTermsV1, SignedDutyKeyPolicyV1};
        let (owner, worker, keys, terms) = duty_fixture();
        let id = |n| Hash64::from_u64_word(n);
        let d = draft(Kind::DutyKeys, &terms, None, None).unwrap();
        assert_eq!(d.roles, vec!["native Bond owner", "operational worker"]);
        let signatures =
            [owner.sign_with_context(&d.body, DUTY_KEY_OWNER_DOMAIN), worker.sign_with_context(&d.body, DUTY_KEY_WORKER_DOMAIN)];
        verify(&d, &keys, &signatures).unwrap();
        let raw = signed_bytes(Kind::DutyKeys, &d, &keys, &signatures).unwrap();
        let decoded: SignedDutyKeyPolicyV1 = serde_json::from_slice(&raw).unwrap();
        let restored = draft(Kind::DutyKeys, &value(&decoded.terms).unwrap(), None, None).unwrap();
        assert_eq!(restored.body, d.body);
        assert_eq!(restored.id, d.id);
        verify(&restored, &keys, &signatures).unwrap();
        assert!(verify(&d, &[keys[1], keys[0]], &[signatures[1], signatures[0]]).is_err());
        let wrong_domain =
            [owner.sign_with_context(&d.body, DUTY_KEY_WORKER_DOMAIN), worker.sign_with_context(&d.body, DUTY_KEY_OWNER_DOMAIN)];
        assert!(verify(&d, &keys, &wrong_domain).is_err());
        let mut changed = terms.clone();
        changed["initial_assignment"] = serde_json::to_value(id(10)).unwrap();
        let different = draft(Kind::DutyKeys, &changed, None, None).unwrap();
        assert!(verify(&different, &keys, &signatures).is_err());
        for (field, value) in [
            ("maximum_successor_generations", serde_json::json!(0)),
            ("maximum_bindings", serde_json::json!(0)),
            ("maximum_signed_bytes", serde_json::json!(0)),
            ("maximum_retained_bytes", serde_json::json!(0)),
            ("expires_daa", serde_json::json!(10)),
            ("drain_until_daa", serde_json::json!(u64::MAX)),
        ] {
            let mut invalid = terms.clone();
            invalid[field] = value;
            assert!(draft(Kind::DutyKeys, &invalid, None, None).is_err(), "{field}");
        }
        let typed: DutyKeyPolicyTermsV1 = serde_json::from_value(terms).unwrap();
        assert_eq!(borsh::to_vec(&typed).unwrap(), d.body);
    }
}
