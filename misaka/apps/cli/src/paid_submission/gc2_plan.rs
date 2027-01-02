//! Initial PLAN2 consent construction through the ordinary operator CLI.
//! This prepares the original contract once; it is not a publication scheduler.
//! Manifest/policy openings are explicit inputs. No state authority is inferred
//! from an offline packet or from the post-parent carriage of a pinned header.
use super::{
    error, persist_new,
    signing_journal::{self, Journal, Step},
};
use crate::{CliError, CliResult, node::Ctx};
use clap::{Subcommand, ValueEnum};
use kaspa_consensus_core::{
    Hash64,
    config::{genesis::PALW_T12_GENESIS, params::Params},
    mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN},
    palw_gc2::public_activation::{PublicActivationV1, PublicAdoptionV2},
    palw_gc2::{
        profile::{IsolatedGc2Manifest, MAX_MANIFEST_BYTES},
        selected_calendar::{ConditionalQuota, SelectedAllocation, SelectedUnit},
    },
    palw_state_v2::{
        PalwBondKeyV2,
        gc2_dealer_funding::{FundingPolicy, FundingTerms, StageWindow},
        gc2_dealer_lifecycle::{
            DealerPlan,
            plan2::{
                EVENT_VERSION, PLAN_V2_FIXED_BYTES, PLAN_V4_FIXED_BYTES, SELECTED_VERSION, SIGNATURE_DOMAIN_V2, SIGNATURE_DOMAIN_V3,
                SIGNATURE_DOMAIN_V4, SIGNATURE_DOMAIN_V6, SignedAssignment,
            },
        },
        gc2_dealer_reader::DealerGrant,
        gc2_shared_calendar::PendingFunding,
    },
    palw_tb1::{bootstrap::Tb1BootstrapPlan, publication::gc2::GateCRound, qualification::Tb1Roster},
    tx::TransactionOutpoint,
};
use kaspa_rpc_core::api::rpc::RpcApi;
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use misaka_palw_sdk::state_carriage_rpc::{Gc2FenceView, gc2_fence_view};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    io::Write,
    path::{Path, PathBuf},
};

const DRAFT_SCHEMA: &str = "misaka.palw.gc2-plan2-draft.v1";
const APPROVAL_SCHEMA: &str = "misaka.palw.gc2-plan2-approval.v1";
const MAX_SPEC_BYTES: usize = 64 << 10;
const MAX_DRAFT_BYTES: usize = 128 << 10;
const MAX_POLICY_BYTES: usize = 4096;
const MAX_APPROVAL_BYTES: usize = 16 << 10;

#[derive(Subcommand, Debug)]
pub(crate) enum Gc2PlanCmd {
    /// Quote the seven public service windows before selecting collateral or preparing any fee payments.
    Quote {
        /// Native Borsh DealerGrant opening (public round, cohort keys and service times).
        #[arg(long)]
        grant: PathBuf,
        /// Native Borsh FundingPolicy opening, as used by the draft command.
        #[arg(long)]
        policy: PathBuf,
        /// JSON array of seven objects with earliestDaa and deadlineDaa, in contract order.
        #[arg(long)]
        stages: PathBuf,
        /// Signed source block for the reservation.
        #[arg(long)]
        origin: Hash64,
        /// Full GC2 contract ID (128 hexadecimal digits).
        #[arg(long)]
        profile: Hash64,
        /// Proposed acceptance DAA to review.
        #[arg(long)]
        accepted_daa: u64,
        /// Calendar version. Public P2 V2 requires 6 (conditional quotas). Other profiles default to 4 (fixed positions).
        #[arg(long, value_parser = parse_calendar_version)]
        calendar_version: Option<u16>,
        /// Require this exact selected tip when comparing quotes from separate nodes.
        #[arg(long)]
        tip: Option<Hash64>,
    },
    /// Display the paid contract, seven accepted stage cuts, signed limits and eligibility at the proposed candidate.
    Status {
        #[arg(long)]
        tip: Hash64,
        #[arg(long)]
        reservation: Hash64,
        #[arg(long)]
        candidate_blue: u64,
        #[arg(long)]
        candidate_daa: u64,
    },
    /// Build PLAN2's original terms from public inputs and an independently pinned profile.
    Draft {
        #[arg(long)]
        spec: PathBuf,
        #[arg(long)]
        profile: PathBuf,
        /// SHA256 of the independently reviewed profile file, exactly 64 hex digits.
        #[arg(long)]
        profile_sha256: String,
        /// Exact canonical FundingPolicy opening; it must match the profile's capacity-policy ID.
        #[arg(long)]
        policy: PathBuf,
        /// Obtain the chosen version's reservation terms for the prospective acceptance DAA.
        #[arg(long)]
        selected_at_daa: Option<u64>,
        /// Select the wire version for a fixed-position or conditional-quota draft.
        #[arg(long, requires = "selected_at_daa", value_parser = parse_calendar_version)]
        calendar_version: Option<u16>,
        #[arg(long)]
        out: PathBuf,
    },
    /// Recompute every identifier and display the original unsigned terms.
    Inspect {
        #[arg(long)]
        draft: PathBuf,
    },
    /// Approve as one original dealer or sponsor; preserve this journal across restart/reorg.
    Sign {
        #[arg(long)]
        draft: PathBuf,
        #[arg(long, value_enum)]
        party: Party,
        #[command(flatten)]
        key: crate::KeyArgs,
        #[arg(long)]
        journal: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Verify exactly five approvals and write the native PLAN2 payload (not a funded transaction).
    Seal {
        #[arg(long)]
        draft: PathBuf,
        #[arg(long = "approval", required = true, num_args = 1..)]
        approvals: Vec<PathBuf>,
        #[arg(long)]
        out: PathBuf,
    },
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub(crate) enum Party {
    #[value(name = "dealer-0")]
    Dealer0,
    #[value(name = "dealer-1")]
    Dealer1,
    #[value(name = "dealer-2")]
    Dealer2,
    #[value(name = "dealer-3")]
    Dealer3,
    Sponsor,
}
impl Party {
    fn seat(self) -> u8 {
        match self {
            Self::Dealer0 => 0,
            Self::Dealer1 => 1,
            Self::Dealer2 => 2,
            Self::Dealer3 => 3,
            Self::Sponsor => 4,
        }
    }
}

/// Public operator inputs. IDs derived by the native codec are deliberately
/// absent: callers cannot independently replace budget, reservation or grant.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PlanSpec {
    /// Select the prospective conditional DAA allocation and its separate five-party approval.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    conditional_daa: bool,
    parent: Hash64,
    /// Public opening of the signed PLAN3 source hash. Its computed DAA selects prospective policy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_header: Option<kaspa_rpc_core::RpcHeader>,
    /// Exact canonical capacity descriptor, encoded as hex by its native codec.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    capacity: Option<kaspa_consensus_core::palw_gc2::capacity_v1::IsolatedCapacityV1>,
    slot: Hash64,
    authority_anchor: Hash64,
    holder_keys: [String; 4],
    channel_keys: [String; 4],
    sponsor: String,
    bonds: [TransactionOutpoint; 4],
    fee_inputs: Vec<TransactionOutpoint>,
    exchange_from_blue: u64,
    exchange_until_blue: u64,
    close_blue_score: u64,
    release_from_daa: u64,
    deadline_exclusive_daa: u64,
    stages: [Window; 7],
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Window {
    earliest_daa: u64,
    deadline_daa: u64,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Derived {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    selected: Option<SelectedConsent>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    conditional_daa: bool,
    protocol_profile: Hash64,
    dealer_profile: Hash64,
    payment_budget: Hash64,
    reservation: Hash64,
    authorization: Hash64,
    until_daa: u64,
    message: Hash64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct SelectedConsent {
    #[serde(default = "legacy_selected_version")]
    pub(super) version: u16,
    pub(super) accepted_daa: u64,
    pub(super) commitment: Hash64,
}

fn parse_calendar_version(value: &str) -> Result<u16, String> {
    match value {
        "4" => Ok(SELECTED_VERSION),
        "6" => Ok(EVENT_VERSION),
        _ => Err("supported calendar versions are 4 (fixed positions) and 6 (conditional service quotas)".into()),
    }
}

fn legacy_selected_version() -> u16 {
    SELECTED_VERSION
}

impl SelectedConsent {
    pub(super) fn assignment(self) -> SignedAssignment {
        SignedAssignment { version: self.version, commitment: self.commitment }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Placement {
    stage: u8,
    unit: u16,
    edge: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SelectedQuote {
    version: u16,
    adopted: bool,
    point: Hash64,
    origin: Hash64,
    terms: Hash64,
    profile: Hash64,
    accepted_daa: u64,
    pub(super) commitment: Hash64,
    placements: Vec<Placement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    claim_edges: Option<[u64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    conditional_quotas: Option<ConditionalQuota>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    current_candidate_blue: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    current_candidate_daa: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    signable_at_candidate: Option<bool>,
}

impl SelectedQuote {
    pub(super) fn authorize(&self, consent: SelectedConsent) -> CliResult {
        if !self.adopted {
            return Err(error("the quoted contract is not active at the signed source and proposed acceptance"));
        }
        if self.version == EVENT_VERSION
            && (self.point != self.origin
                || self.signable_at_candidate != Some(true)
                || self.current_candidate_daa != Some(consent.accepted_daa))
        {
            return Err(error("PLAN6 requires its original source tip and an eligible current candidate before signing or funding"));
        }
        if self.version != consent.version || self.commitment != consent.commitment || self.accepted_daa != consent.accepted_daa {
            return Err(error("the signed allocation or reservation terms changed after the draft quote"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Draft {
    schema: String,
    profile_sha256: String,
    profile_hex: String,
    policy_hex: String,
    spec: PlanSpec,
    derived: Derived,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Approval {
    schema: String,
    profile: Hash64,
    slot: Hash64,
    message: Hash64,
    seat: u8,
    public_key: String,
    signature: String,
}

fn bytes(path: &Path, limit: usize) -> Result<Vec<u8>, CliError> {
    misaka_cli::paid_hex64::read(path, limit).map_err(error)
}
fn json<T: DeserializeOwned>(path: &Path, limit: usize) -> Result<T, CliError> {
    serde_json::from_slice(&bytes(path, limit)?).map_err(error)
}
fn unhex(text: &str, limit: usize) -> Result<Vec<u8>, CliError> {
    if !text.len().is_multiple_of(2) || text.len() > limit * 2 {
        return Err(error("GC2 public hex input exceeds its exact bound"));
    }
    let mut raw = vec![0; text.len() / 2];
    faster_hex::hex_decode(text.as_bytes(), &mut raw).map_err(error)?;
    Ok(raw)
}
fn key(text: &str) -> Result<[u8; MLDSA87_PUBKEY_LEN], CliError> {
    unhex(text, MLDSA87_PUBKEY_LEN)?.try_into().map_err(|_| error("GC2 requires an exact ML-DSA-87 public key"))
}
fn keys(text: &[String; 4]) -> Result<[[u8; MLDSA87_PUBKEY_LEN]; 4], CliError> {
    let mut result = [[0; MLDSA87_PUBKEY_LEN]; 4];
    for (destination, source) in result.iter_mut().zip(text) {
        *destination = key(source)?;
    }
    if result.contains(&[0; MLDSA87_PUBKEY_LEN]) || result.iter().collect::<BTreeSet<_>>().len() != 4 {
        return Err(error("GC2 dealer and channel rosters each require four distinct nonzero keys"));
    }
    Ok(result)
}
fn sha256(raw: &[u8]) -> String {
    faster_hex::hex_string(&Sha256::digest(raw))
}
fn profile(raw: &[u8], expected: &str) -> Result<IsolatedGc2Manifest, CliError> {
    let expected = unhex(expected, 32)?;
    if expected.len() != 32 || expected.as_slice() != Sha256::digest(raw).as_slice() {
        return Err(error("GC2 profile bytes differ from the independently pinned SHA256"));
    }
    IsolatedGc2Manifest::from_bytes(raw).map_err(error)
}
fn write_json(path: &Path, value: &impl Serialize, limit: usize) -> CliResult {
    let raw = serde_json::to_vec_pretty(value).map_err(error)?;
    if raw.len() > limit {
        return Err(error("GC2 output exceeds its bounded file format"));
    }
    persist_new(path, |file| file.write_all(&raw).map_err(error))
}

pub(super) fn local_params(ctx: &Ctx) -> Result<Params, CliError> {
    let network = ctx.network.parse::<kaspa_consensus_core::network::NetworkId>().map_err(error)?;
    crate::wallet::chain_params(ctx, network).map(|(params, _)| params)
}

fn calendar_version_for(public_v2: bool, requested: Option<u16>) -> Result<u16, CliError> {
    match (public_v2, requested) {
        (true, None | Some(EVENT_VERSION)) => Ok(EVENT_VERSION),
        (true, _) => Err(error("configured public P2 V2 requires PLAN6")),
        (false, version) => Ok(version.unwrap_or(SELECTED_VERSION)),
    }
}

fn public_v2(params: &Params) -> Option<PublicActivationV1> {
    params.palw_public_gc2.and_then(|p| p.public_activation()).filter(|a| a.adoption_v2.is_some())
}

// The public calendar binds the policy ID. It never replaces the policy ID
// in FundingTerms, the grant, or the original five-party signature.
fn check_public_schedule(
    activation: &PublicActivationV1,
    schedule: &PublicSchedule<'_>,
    profile: Hash64,
    version: u16,
    source: &kaspa_rpc_core::RpcHeader,
    accepted_daa: u64,
) -> CliResult {
    let adoption = activation.adoption_v2.ok_or_else(|| error("public P2 V2 calendar missing"))?;
    let manifest = &activation.manifest;
    let policy = schedule.policy.id().map_err(error)?;
    let calendar_id = PublicAdoptionV2::funding_calendar_id(adoption.calendar, policy)
        .map_err(|why| error(format!("invalid public funding calendar: {why:?}")))?;
    let round = &schedule.grant.round;
    let header = kaspa_consensus_core::header::Header::try_from(source).map_err(error)?;
    if version != EVENT_VERSION
        || profile != manifest.contract_id().map_err(|why| error(format!("{why:?}")))?
        || round.profile != manifest.dealer_profile_id().map_err(|why| error(format!("{why:?}")))?
        || round.genesis != manifest.genesis
        || round.network != manifest.network
        || policy != manifest.dealer.capacity_policy
        || calendar_id != adoption.funding_calendar_id
        || schedule.policy.shared != activation.rules.shared
    {
        return Err(error("PLAN6 differs from the configured public profile, funding policy, calendar or shared supply"));
    }
    if source.hash != schedule.origin
        || header.hash != schedule.origin
        || header.version != manifest.header_version
        || header.gc2_extension.contract_id != profile
        || header.daa_score < manifest.activation_daa
        || header.blue_score >= schedule.grant.exchange_from_blue
        || accepted_daa < header.daa_score
        || accepted_daa >= manifest.dealer.enroll_until_daa
        || accepted_daa >= round.release_from_daa
        || schedule.stages.iter().any(|s| s.earliest_daa != header.daa_score || s.deadline_daa < accepted_daa)
    {
        return Err(error("public PLAN6 source header or original service windows differ from the selected contract"));
    }
    Ok(())
}

fn check_capacity_context(params: &Params, spec: &PlanSpec) -> CliResult {
    if let Some(capacity) = spec.capacity
        && params.isolated_gc2_profile().and_then(|p| p.capacity()) != Some(capacity)
    {
        return Err(error("draft capacity descriptor differs from the explicit local consensus configuration"));
    }
    Ok(())
}

fn check_context(params: &Params, draft: &Draft, plan: &DealerPlan) -> CliResult {
    if let Some(public) = public_v2(params) {
        if draft.spec.capacity.is_some() {
            return Err(error("public PLAN6 cannot use an isolated capacity descriptor"));
        }
        let selected = draft.derived.selected.ok_or_else(|| error("public P2 V2 requires a selected PLAN6 draft"))?;
        let source = draft.spec.source_header.as_ref().ok_or_else(|| error("missing public PLAN6 source header"))?;
        check_public_schedule(&public, &plan.into(), draft.derived.protocol_profile, selected.version, source, selected.accepted_daa)?;
    } else if plan.funding.grant.round.genesis == PALW_T12_GENESIS.hash && params.palw_public_gc2.is_none() {
        return Err(error("public GC2 requires the exact local --override-params-file"));
    }
    Ok(())
}

fn construct(manifest: &IsolatedGc2Manifest, policy: FundingPolicy, spec: &PlanSpec) -> Result<(DealerPlan, Derived), CliError> {
    construct_selected(manifest, policy, spec, None)
}

fn construct_selected(
    manifest: &IsolatedGc2Manifest,
    policy: FundingPolicy,
    spec: &PlanSpec,
    selected: Option<SelectedConsent>,
) -> Result<(DealerPlan, Derived), CliError> {
    let version = selected.map_or(SELECTED_VERSION, |consent| consent.version);
    construct_for_calendar(manifest, policy, spec, version, selected)
}

fn construct_for_calendar(
    manifest: &IsolatedGc2Manifest,
    policy: FundingPolicy,
    spec: &PlanSpec,
    version: u16,
    selected: Option<SelectedConsent>,
) -> Result<(DealerPlan, Derived), CliError> {
    let event = version == EVENT_VERSION;
    if (selected.is_some() || event) && (!spec.conditional_daa || spec.source_header.is_none()) {
        return Err(error("selected GC2 contracts require the original signed source header and a conditional dealer contract"));
    }
    manifest.validate().map_err(|why| error(format!("invalid GC2 profile: {why:?}")))?;
    let full = manifest.contract_id().map_err(|why| error(format!("{why:?}")))?;
    let dealer = manifest.dealer_profile_id().map_err(|why| error(format!("{why:?}")))?;
    let policy_id = policy.id().map_err(error)?;
    let expected_policy = match &spec.source_header {
        Some(rpc) => {
            let native = kaspa_consensus_core::header::Header::try_from(rpc).map_err(error)?;
            if !spec.conditional_daa
                || rpc.hash != spec.parent
                || native.hash != spec.parent
                || native.gc2_extension.contract_id != full
            {
                return Err(error("PLAN3 source header differs from the signed parent or protocol profile"));
            }
            if let Some(capacity) = spec.capacity {
                capacity.validate_for_profile(manifest).map_err(error)?;
                if version != EVENT_VERSION || native.daa_score < capacity.activation_daa || policy.shared != capacity.rules.shared {
                    return Err(error("new capacity needs PLAN6, its active signed source and exact shared supply"));
                }
                capacity.funding_policy_id
            } else {
                kaspa_consensus_core::palw_gc2::shared_court_schedule::funding_policy_id_for_manifest(manifest, native.daa_score)
                    .map_err(error)?
            }
        }
        None if spec.capacity.is_none() => manifest.dealer.capacity_policy,
        None => return Err(error("capacity PLAN6 requires its original source header")),
    };
    if policy_id != expected_policy {
        return Err(error("FundingPolicy differs from the signed source parent and profile"));
    }
    kaspa_consensus_core::palw_state_v2::gc2_dealer_lifecycle::plan2::check_publication_capacity(&policy).map_err(error)?;
    if [spec.parent, spec.slot, spec.authority_anchor].contains(&Hash64::default())
        || !(1..=64).contains(&spec.fee_inputs.len())
        || spec.fee_inputs.windows(2).any(|pair| (pair[0].transaction_id, pair[0].index) >= (pair[1].transaction_id, pair[1].index))
        || spec.exchange_from_blue >= spec.exchange_until_blue
        || spec.exchange_until_blue >= spec.close_blue_score
        || spec.release_from_daa <= manifest.dealer.from_daa
        || spec.release_from_daa <= manifest.activation_daa
        || spec.release_from_daa >= spec.deadline_exclusive_daa
    {
        return Err(error("GC2 original parent, windows or canonical 1..64 fee inputs are invalid"));
    }
    let principal: BTreeSet<_> = spec.bonds.iter().map(|p| (p.transaction_id, p.index)).collect();
    if principal.len() != 4 || spec.fee_inputs.iter().any(|p| principal.contains(&(p.transaction_id, p.index))) {
        return Err(error("GC2 principal outpoints must be distinct and separate from future service fees"));
    }
    // Use the admission owner's static quote, including its checked totals
    // and wire minima. This does not prove selected capacity or funded UTXOs.
    policy.original_service_quote().map_err(error)?;
    let until = spec
        .deadline_exclusive_daa
        .checked_add(policy.retention_after_certificate_daa)
        .ok_or_else(|| error("GC2 original retention deadline overflows"))?;
    let stages = spec.stages.map(|window| StageWindow { earliest_daa: window.earliest_daa, deadline_daa: window.deadline_daa });
    if stages.iter().enumerate().any(|(index, window)| {
        (!event && window.earliest_daa <= manifest.activation_daa.max(manifest.dealer.from_daa))
            || (event && spec.source_header.as_ref().is_none_or(|h| h.daa_score != window.earliest_daa))
            || window.earliest_daa > window.deadline_daa
            || (index < 5 && window.deadline_daa >= spec.release_from_daa)
            || (index >= 5
                && ((!event && window.earliest_daa < spec.release_from_daa) || window.deadline_daa >= spec.deadline_exclusive_daa))
    }) {
        return Err(error("GC2 stages do not fit the original pre-share and certificate windows"));
    }
    let fixed = if selected.is_some() { PLAN_V4_FIXED_BYTES } else { PLAN_V2_FIXED_BYTES };
    let payload_bytes = fixed + 68 * spec.fee_inputs.len();
    if policy.admission.max_payload_bytes < payload_bytes as u64 {
        return Err(error("the adopted admission envelope cannot carry this PLAN2; no capacity is enlarged"));
    }
    let holder_keys = keys(&spec.holder_keys)?;
    let channel_keys = keys(&spec.channel_keys)?;
    let sponsor = key(&spec.sponsor)?;
    if sponsor == [0; MLDSA87_PUBKEY_LEN] {
        return Err(error("missing original sponsor key"));
    }
    let holder_verification_keys = holder_keys.map(MLDSA87VerificationKey::new);
    let roster_root = Tb1Roster { coordinates: &Tb1BootstrapPlan::coordinates(), holder_keys: &holder_verification_keys, f: 1 }
        .root()
        .map_err(|why| error(format!("invalid dealer roster: {why:?}")))?;
    let zero = Hash64::default();
    let grant = DealerGrant {
        round: GateCRound {
            network: manifest.network,
            genesis: manifest.genesis,
            profile: dealer,
            authorization: zero,
            slot: spec.slot,
            roster_root: Hash64::from_bytes(roster_root),
            close_blue_score: spec.close_blue_score,
            release_from_daa: spec.release_from_daa,
            deadline_exclusive_daa: spec.deadline_exclusive_daa,
        },
        authority_anchor: spec.authority_anchor,
        reserved_capacity: zero,
        exchange_from_blue: spec.exchange_from_blue,
        exchange_until_blue: spec.exchange_until_blue,
        holder_keys,
        channel_keys,
    };
    let terms = FundingTerms {
        parent: spec.parent,
        grant: zero,
        reservation: zero,
        capacity_policy: policy_id,
        payment_budget: zero,
        bonds: spec.bonds.map(PalwBondKeyV2),
        until_daa: until,
        stages,
    };
    let mut plan = DealerPlan {
        funding: PendingFunding { grant, policy, payment_budget: zero, until_daa: until, fee_inputs: spec.fee_inputs.clone() },
        terms,
        sponsor,
    };
    let assignment = selected.map(SelectedConsent::assignment);
    let budget = plan.fee_budget_for_assignment(spec.conditional_daa, assignment).map_err(error)?;
    plan.funding.payment_budget = budget;
    plan.terms.payment_budget = budget;
    let reservation = plan.terms.reservation_id(manifest.genesis, spec.slot).map_err(error)?;
    plan.terms.reservation = reservation;
    plan.funding.grant.reserved_capacity = reservation;
    let authorization = plan.funding.grant.authorization_id().map_err(error)?;
    plan.funding.grant.round.authorization = authorization;
    plan.terms.grant = authorization;
    let derived = Derived {
        selected,
        conditional_daa: spec.conditional_daa,
        protocol_profile: full,
        dealer_profile: dealer,
        payment_budget: budget,
        reservation,
        authorization,
        until_daa: until,
        message: plan.message_for_assignment(full, spec.conditional_daa, assignment).map_err(error)?,
    };
    Ok((plan, derived))
}

fn load_draft(path: &Path) -> Result<(Draft, DealerPlan), CliError> {
    let draft: Draft = json(path, MAX_DRAFT_BYTES)?;
    if draft.schema != DRAFT_SCHEMA {
        return Err(error("unknown GC2 PLAN2 draft version"));
    }
    let manifest = profile(&unhex(&draft.profile_hex, MAX_MANIFEST_BYTES)?, &draft.profile_sha256)?;
    let policy = borsh::from_slice(&unhex(&draft.policy_hex, MAX_POLICY_BYTES)?).map_err(error)?;
    let (plan, expected) = construct_selected(&manifest, policy, &draft.spec, draft.derived.selected)?;
    if draft.derived != expected {
        return Err(error("GC2 draft differs from its original derived IDs or signing message"));
    }
    Ok((draft, plan))
}
pub(super) fn conditional_draft(path: &Path, params: &Params) -> Result<(DealerPlan, Hash64, Option<SelectedConsent>), CliError> {
    let (draft, plan) = load_draft(path)?;
    check_context(params, &draft, &plan)?;
    if !draft.derived.conditional_daa {
        return Err(error("paid GC2 admission requires the signed conditional PLAN3 draft"));
    }
    Ok((plan, draft.derived.protocol_profile, draft.derived.selected))
}
pub(super) fn seal_conditional(
    path: &Path,
    approvals: &[PathBuf],
    expected: &DealerPlan,
    profile: Hash64,
    selected: Option<SelectedConsent>,
) -> Result<Vec<u8>, CliError> {
    let (draft, plan) = load_draft(path)?;
    if &plan != expected || draft.derived.protocol_profile != profile || draft.derived.selected != selected {
        return Err(error("GC2 draft changed after its funding review"));
    }
    if !draft.derived.conditional_daa || approvals.len() != 5 {
        return Err(error("PLAN3 needs its five detached approvals"));
    }
    let rows = approvals.iter().map(|p| json(p, MAX_APPROVAL_BYTES)).collect::<Result<Vec<Approval>, _>>()?;
    seal(&plan, &draft.derived, &rows)
}

fn signature_domain(derived: &Derived) -> &'static [u8] {
    if derived.selected.is_some_and(|s| s.version == EVENT_VERSION) {
        SIGNATURE_DOMAIN_V6
    } else if derived.selected.is_some() {
        SIGNATURE_DOMAIN_V4
    } else if derived.conditional_daa {
        SIGNATURE_DOMAIN_V3
    } else {
        SIGNATURE_DOMAIN_V2
    }
}
fn expected_key(plan: &DealerPlan, seat: u8) -> Result<&[u8; MLDSA87_PUBKEY_LEN], CliError> {
    match seat {
        0..=3 => Ok(&plan.funding.grant.holder_keys[seat as usize]),
        4 => Ok(&plan.sponsor),
        _ => Err(error("GC2 approval party must be dealer 0..3 or sponsor")),
    }
}
fn check_approval(plan: &DealerPlan, derived: &Derived, approval: &Approval) -> Result<[u8; MLDSA87_SIGNATURE_LEN], CliError> {
    if approval.schema != APPROVAL_SCHEMA
        || approval.profile != derived.protocol_profile
        || approval.slot != plan.funding.grant.round.slot
        || approval.message != derived.message
        || key(&approval.public_key)? != *expected_key(plan, approval.seat)?
    {
        return Err(error("GC2 approval changes the original party, profile, slot or message"));
    }
    let signature: [u8; MLDSA87_SIGNATURE_LEN] = unhex(&approval.signature, MLDSA87_SIGNATURE_LEN)?
        .try_into()
        .map_err(|_| error("GC2 approval is not an exact ML-DSA-87 signature"))?;
    if !kaspa_txscript::verify_mldsa87_with_context(
        expected_key(plan, approval.seat)?,
        derived.message.as_byte_slice(),
        &signature,
        signature_domain(derived),
    )
    .map_err(error)?
    {
        return Err(error("invalid GC2 PLAN2 approval signature"));
    }
    Ok(signature)
}
fn seal(plan: &DealerPlan, derived: &Derived, approvals: &[Approval]) -> Result<Vec<u8>, CliError> {
    if approvals.len() != 5 {
        return Err(error("PLAN2 requires exactly four dealers and the original sponsor"));
    }
    let mut rows: [Option<[u8; MLDSA87_SIGNATURE_LEN]>; 5] = [None; 5];
    for approval in approvals {
        let signature = check_approval(plan, derived, approval)?;
        if rows[approval.seat as usize].replace(signature).is_some() {
            return Err(error("duplicate GC2 approval party"));
        }
    }
    let [a, b, c, d, sponsor] = rows;
    let rows = [a, b, c, d, sponsor].map(|row| row.ok_or_else(|| error("missing GC2 approval party")));
    let [a, b, c, d, sponsor] = rows;
    plan.encode_assignment_plan(
        derived.protocol_profile,
        derived.conditional_daa,
        derived.selected.map(SelectedConsent::assignment),
        [&a?, &b?, &c?, &d?, &sponsor?],
    )
    .map_err(error)
}

fn report(draft: &Draft, plan: &DealerPlan) -> Result<serde_json::Value, CliError> {
    let policy = &plan.funding.policy;
    let (total, reserves) = policy.service_fee_reserves().map_err(error)?;
    let capacity = draft.spec.capacity.map(|c| c.view()).transpose().map_err(error)?;
    let stages = ["complaint", "reveal", "consistency", "ready", "freeze", "release", "certificate"];
    let stage_fees: Vec<_> = stages
        .iter()
        .enumerate()
        .map(|(index, stage)| {
            serde_json::json!({
                "stage": stage, "units": policy.stage[index].units, "reservedSompi": reserves[index],
                "earliestDaa": plan.terms.stages[index].earliest_daa, "deadlineDaa": plan.terms.stages[index].deadline_daa,
            })
        })
        .collect();
    Ok(serde_json::json!({
        "protocolProfile": draft.derived.protocol_profile, "dealerProfile": draft.derived.dealer_profile,
        "slot": draft.spec.slot, "parent": draft.spec.parent, "authorityAnchor": draft.spec.authority_anchor,
        "signedCapacityPolicy": plan.terms.capacity_policy, "sourceHeaderDaa": draft.spec.source_header.as_ref().map(|h| h.daa_score),
        "prospectiveCapacity": capacity,
        "paymentBudget": draft.derived.payment_budget, "reservation": draft.derived.reservation,
        "authorization": draft.derived.authorization, "message": draft.derived.message,
        "exchangeFromBlue": draft.spec.exchange_from_blue, "exchangeUntilBlue": draft.spec.exchange_until_blue,
        "closeBlue": draft.spec.close_blue_score, "releaseFromDaa": draft.spec.release_from_daa,
        "deadlineExclusiveDaa": draft.spec.deadline_exclusive_daa, "untilDaa": draft.derived.until_daa,
        "selectedAssignment": draft.derived.selected,
        "capacityAllocation": if draft.derived.selected.is_some_and(|s| s.version == EVENT_VERSION) {
            "conditionalOnAcceptedPredecessorAndFreeSharedCapacity"
        } else if draft.derived.selected.is_some() { "selectedParentEdges" } else if draft.derived.conditional_daa { "conditionalDaa" } else { "guaranteedOrdinal" },
        "minimumAdmissionFee": policy.minimum_admission_fee,
        "feePerServiceUnitSompi": policy.fees_per_service_unit,
        "totalServiceFeeReserveSompi": total, "serviceFeeReserves": stage_fees,
        "bonds": draft.spec.bonds, "futureFeeInputs": draft.spec.fee_inputs,
        "dealerKeySha256": plan.funding.grant.holder_keys.iter().map(|key| sha256(key)).collect::<Vec<_>>(),
        "sponsorKeySha256": sha256(&plan.sponsor), "nativeAdmissionChecked": false, "submitted": false
    }))
}

pub(super) struct PublicSchedule<'a> {
    origin: Hash64,
    grant: &'a DealerGrant,
    policy: &'a FundingPolicy,
    stages: &'a [StageWindow; 7],
}

impl<'a> From<&'a DealerPlan> for PublicSchedule<'a> {
    fn from(plan: &'a DealerPlan) -> Self {
        Self { origin: plan.terms.parent, grant: &plan.funding.grant, policy: &plan.funding.policy, stages: &plan.terms.stages }
    }
}

/// A saved stage can enter submit without the draft. The caller first
/// checks the native packet extent and fee count via gc2_admission_source_parent.
fn reopen_public_plan(parent: Hash64, packet: &[u8], accepted_daa: u64) -> Result<(DealerPlan, Hash64, SelectedConsent), CliError> {
    use kaspa_consensus_core::palw_state_v2::gc2_dealer_lifecycle::plan2::TAG_V6;
    if !packet.starts_with(TAG_V6) {
        return Err(error("expected a public PLAN6 carrier"));
    }
    let end = packet.len().checked_sub(5 * MLDSA87_SIGNATURE_LEN).ok_or_else(|| error("short PLAN6 carrier"))?;
    let (_, profile, version, commitment, plan): ([u8; 8], Hash64, u16, Hash64, DealerPlan) =
        borsh::from_slice(&packet[..end]).map_err(error)?;
    if version != EVENT_VERSION
        || plan.terms.parent != parent
        || plan.terms.capacity_policy != plan.funding.policy.id().map_err(error)?
    {
        return Err(error("saved PLAN6 has a different version, source or funding policy"));
    }
    let consent = SelectedConsent { version, accepted_daa, commitment };
    let message = plan.message_for_assignment(profile, true, Some(consent.assignment())).map_err(error)?;
    for (seat, bytes) in packet[end..].chunks_exact(MLDSA87_SIGNATURE_LEN).enumerate() {
        let signature: &[u8; MLDSA87_SIGNATURE_LEN] = bytes.try_into().map_err(error)?;
        if !kaspa_txscript::verify_mldsa87_with_context(
            expected_key(&plan, seat as u8)?,
            message.as_byte_slice(),
            signature,
            SIGNATURE_DOMAIN_V6,
        )
        .map_err(error)?
        {
            return Err(error("invalid saved PLAN6 dealer or sponsor approval"));
        }
    }
    Ok((plan, profile, consent))
}

pub(super) async fn review_public_submission(
    node: &crate::wallet::NodeView,
    parent: Hash64,
    packet: &[u8],
    candidate_blue: u64,
    accepted_daa: u64,
) -> CliResult {
    let (plan, profile, consent) = reopen_public_plan(parent, packet, accepted_daa)?;
    let quote = selected_quote(&node.client, &node.params, parent, (&plan).into(), profile, accepted_daa, consent.version).await?;
    quote.authorize(consent)?;
    if quote.current_candidate_blue != Some(candidate_blue) {
        return Err(error("public PLAN6 candidate changed after template review"));
    }
    Ok(())
}

/// Ask the ordinary node for the allocation from its exact current selected state.
pub(super) async fn selected_quote(
    client: &kaspa_wrpc_client::KaspaRpcClient,
    params: &Params,
    tip: Hash64,
    schedule: PublicSchedule<'_>,
    profile: Hash64,
    accepted_daa: u64,
    version: u16,
) -> Result<SelectedQuote, CliError> {
    let origin = schedule.origin;
    let public_header = if let Some(public) = public_v2(params) {
        if tip != origin || !client.get_server_info().await.map_err(error)?.is_synced {
            return Err(error("public PLAN6 requires a synchronized node at the signed source"));
        }
        let source = client.get_block(origin, false).await.map_err(error)?.header;
        check_public_schedule(&public, &schedule, profile, version, &source, accepted_daa)?;
        Some(source)
    } else {
        if schedule.grant.round.genesis == PALW_T12_GENESIS.hash && params.palw_public_gc2.is_none() {
            return Err(error("public GC2 requires the exact local --override-params-file"));
        }
        None
    };
    let input = borsh::to_vec(&(schedule.grant, schedule.policy, schedule.stages)).map_err(error)?;
    let response =
        gc2_fence_view(client, tip, Gc2FenceView::Quote { version, origin, acceptance_daa: accepted_daa, schedule_packet: &input })
            .await
            .map_err(error)?;
    if response.view_json.len() > (64 << 10) {
        return Err(error("GC2 native quote exceeds the bounded allocation response"));
    }
    if !response.available || !response.found {
        let reason = serde_json::from_str::<serde_json::Value>(&response.view_json).ok();
        let detail = reason
            .as_ref()
            .and_then(|value| value["reason"].as_str())
            .unwrap_or("allocation unavailable on the requested selected parent");
        return Err(error(format!(
            "GC2 calendar v{version} rejected at parent {tip}, origin {origin}, proposed DAA {accepted_daa}: {detail}"
        )));
    }
    let quote: SelectedQuote = serde_json::from_str(&response.view_json).map_err(error)?;
    if quote.version != version
        || quote.point != tip
        || quote.origin != origin
        || quote.profile != profile
        || quote.commitment == Hash64::default()
        || quote.accepted_daa != accepted_daa
    {
        return Err(error("GC2 quote differs from the requested version, parent, profile or acceptance DAA"));
    }
    let mut units = Vec::with_capacity(quote.placements.len());
    if version == EVENT_VERSION {
        let quotas = quote.conditional_quotas.as_ref().ok_or_else(|| error("GC2 quote omits signed conditional quotas"))?;
        let counts = std::array::from_fn(|i| schedule.policy.stage[i].units);
        let (Some(blue), Some(daa), Some(signable)) =
            (quote.current_candidate_blue, quote.current_candidate_daa, quote.signable_at_candidate)
        else {
            return Err(error("conditional quote omits its current candidate clocks"));
        };
        if public_header.as_ref().is_some_and(|header| response.now_daa != header.daa_score || blue <= header.blue_score) {
            return Err(error("public PLAN6 quote does not extend its signed source header"));
        }
        if daa < response.now_daa
            || signable
                != (quote.adopted
                    && quote.point == quote.origin
                    && accepted_daa == daa
                    && blue < schedule.grant.exchange_from_blue
                    && daa < schedule.grant.round.release_from_daa)
        {
            return Err(error("conditional quote signing eligibility differs from the original contract or live clocks"));
        }
        if !quote.placements.is_empty()
            || quote.claim_edges.is_some()
            || quotas.stage_units != counts
            || quotas.original != 1
            || quotas.g14 != 1
        {
            return Err(error("GC2 quote changes the conditional service counts or promises a fixed edge"));
        }
    } else {
        if quote.conditional_quotas.is_some() || quote.claim_edges.is_some() {
            return Err(error("GC2 fixed calendar includes unrecognized service promises"));
        }
        let mut placements = quote.placements.iter();
        for (stage, demand) in schedule.policy.stage.iter().enumerate() {
            for unit in 0..demand.units {
                let row = placements.next().ok_or_else(|| error("GC2 fixed calendar omits a signed unit"))?;
                if usize::from(row.stage) != stage || row.unit != unit {
                    return Err(error("GC2 fixed calendar changes the signed unit order"));
                }
                units.push(SelectedUnit { stage: row.stage, unit, edge: row.edge });
            }
        }
        if placements.next().is_some() {
            return Err(error("GC2 fixed calendar adds unsigned units"));
        }
    }
    let allocation = SelectedAllocation { version, origin, terms: quote.terms, units, conditional: quote.conditional_quotas };
    if allocation.commitment().map_err(error)? != quote.commitment {
        return Err(error("GC2 quote terms do not reproduce the signing commitment"));
    }
    let dag = client.get_block_dag_info().await.map_err(error)?;
    if dag.sink != tip || (version == EVENT_VERSION && quote.current_candidate_daa != Some(dag.virtual_daa_score)) {
        return Err(error("selected parent or candidate clock changed during the GC2 quote"));
    }
    Ok(quote)
}

pub(super) async fn current_quote(
    ctx: &Ctx,
    params: &Params,
    pinned: Option<Hash64>,
    schedule: PublicSchedule<'_>,
    profile: Hash64,
    accepted_daa: u64,
    version: u16,
) -> Result<SelectedQuote, CliError> {
    let reader = crate::palw_derived::connect(ctx).await?;
    let result = async {
        // Quotes which authorize signatures use the same local/node fingerprint
        // check as the wallet, without requiring an unrelated UTXO index.
        if ctx.override_params_file.is_some() || params.is_paid_devnet() {
            let status = reader.client.get_palw_node_status().await.map_err(error)?;
            if status.genesis_hash != params.genesis.hash.to_string()
                || status.consensus_params_id != params.consensus_params_id().to_string()
                || status.consensus_schedule_id != params.consensus_schedule_id().to_string()
            {
                return Err(error("GC2 quote node and local consensus capacity fingerprints differ"));
            }
        }
        let tip = reader.client.get_block_dag_info().await.map_err(error)?.sink;
        if pinned.is_some_and(|expected| expected != tip) {
            return Err(error("node has a different selected tip from the requested quote"));
        }
        selected_quote(&reader.client, params, tip, schedule, profile, accepted_daa, version).await
    }
    .await;
    let _ = reader.client.disconnect().await;
    result
}

pub(crate) async fn run(ctx: &Ctx, cmd: Gc2PlanCmd) -> CliResult {
    match cmd {
        Gc2PlanCmd::Status { tip, reservation, candidate_blue, candidate_daa } => {
            let node = crate::palw_derived::connect(ctx).await?;
            let result = gc2_fence_view(&node.client, tip, Gc2FenceView::Status { reservation, candidate_blue, candidate_daa }).await;
            let _ = node.client.disconnect().await;
            let row = result.map_err(error)?;
            if !row.available || !row.found {
                return Err(error("no retained conditional GC2 contract at the requested parent"));
            }
            if row.view_json.len() > (32 << 10) {
                return Err(error("GC2 status exceeds its bounded JSON response"));
            }
            let parsed: serde_json::Value = serde_json::from_str(&row.view_json).map_err(error)?;
            if parsed["point"] != serde_json::json!(tip)
                || parsed["reservation"] != serde_json::json!(reservation)
                || parsed["statusViewVersion"] != serde_json::json!(EVENT_VERSION)
                || (parsed["version"] != serde_json::json!(EVENT_VERSION)
                    && !(parsed["version"].is_null() && parsed["status"] == "unactivatedTerminal"))
                || parsed["candidateBlue"] != candidate_blue
                || parsed["candidateDaa"] != candidate_daa
                || parsed["stateDaa"] != row.now_daa
            {
                return Err(error("GC2 conditional status differs from the requested contract, point or clocks"));
            }
            println!("{}", parsed);
        }
        Gc2PlanCmd::Quote { grant, policy, stages, origin, profile, accepted_daa, tip, calendar_version } => {
            let grant: DealerGrant = borsh::from_slice(&bytes(&grant, 24 << 10)?).map_err(error)?;
            let policy: FundingPolicy = borsh::from_slice(&bytes(&policy, MAX_POLICY_BYTES)?).map_err(error)?;
            let windows: [Window; 7] = json(&stages, MAX_POLICY_BYTES)?;
            let stages = windows.map(|window| StageWindow { earliest_daa: window.earliest_daa, deadline_daa: window.deadline_daa });
            let schedule = PublicSchedule { origin, grant: &grant, policy: &policy, stages: &stages };
            let params = local_params(ctx)?;
            let version = calendar_version_for(public_v2(&params).is_some(), calendar_version)?;
            let quote = current_quote(ctx, &params, tip, schedule, profile, accepted_daa, version).await?;
            println!("{}", serde_json::to_string(&quote).map_err(error)?);
        }
        Gc2PlanCmd::Draft { spec, profile: path, profile_sha256, policy: policy_path, selected_at_daa, calendar_version, out } => {
            let spec: PlanSpec = json(&spec, MAX_SPEC_BYTES)?;
            let params = local_params(ctx)?;
            check_capacity_context(&params, &spec)?;
            let public = public_v2(&params);
            if public.is_some() && (selected_at_daa.is_none() || spec.capacity.is_some()) {
                return Err(error("public P2 V2 requires --selected-at-daa and cannot use isolated capacity"));
            }
            let raw = bytes(&path, MAX_MANIFEST_BYTES)?;
            let manifest = profile(&raw, &profile_sha256)?;
            let policy_raw = bytes(&policy_path, MAX_POLICY_BYTES)?;
            let policy: FundingPolicy = borsh::from_slice(&policy_raw).map_err(error)?;
            let (plan, derived) = if let Some(accepted_daa) = selected_at_daa {
                if !spec.conditional_daa || spec.source_header.is_none() {
                    return Err(error("selected GC2 drafts require a conditional plan and its original source header"));
                }
                let version = calendar_version_for(public.is_some(), calendar_version)?;
                let (provisional, original) = construct_for_calendar(&manifest, policy.clone(), &spec, version, None)?;
                let pinned = (version == EVENT_VERSION).then_some(spec.parent);
                let quote =
                    current_quote(ctx, &params, pinned, (&provisional).into(), original.protocol_profile, accepted_daa, version)
                        .await?;
                let consent = SelectedConsent { version: quote.version, accepted_daa, commitment: quote.commitment };
                if version == EVENT_VERSION {
                    quote.authorize(consent)?;
                }
                construct_selected(&manifest, policy, &spec, Some(consent))?
            } else {
                construct(&manifest, policy, &spec)?
            };
            let draft = Draft {
                schema: DRAFT_SCHEMA.into(),
                profile_sha256: sha256(&raw),
                profile_hex: faster_hex::hex_string(&raw),
                policy_hex: faster_hex::hex_string(&policy_raw),
                spec,
                derived,
            };
            check_context(&params, &draft, &plan)?;
            write_json(&out, &draft, MAX_DRAFT_BYTES)?;
            println!("{}", report(&draft, &plan)?);
        }
        Gc2PlanCmd::Inspect { draft } => {
            let (draft, plan) = load_draft(&draft)?;
            println!("{}", report(&draft, &plan)?);
        }
        Gc2PlanCmd::Sign { draft, party, key, journal, out } => {
            let (draft, plan) = load_draft(&draft)?;
            let params = local_params(ctx)?;
            check_capacity_context(&params, &draft.spec)?;
            check_context(&params, &draft, &plan)?;
            if let Some(selected) = draft.derived.selected {
                let pinned = (selected.version == EVENT_VERSION).then_some(plan.terms.parent);
                let quote = current_quote(
                    ctx,
                    &params,
                    pinned,
                    (&plan).into(),
                    draft.derived.protocol_profile,
                    selected.accepted_daa,
                    selected.version,
                )
                .await?;
                quote.authorize(selected)?;
            }
            let seat = party.seat();
            let expected = expected_key(&plan, seat)?;
            // Scope excludes the message: a changed contract in the same slot
            // must conflict with the original retained intent, not open a new one.
            let binding = signing_journal::digest(&(
                APPROVAL_SCHEMA,
                draft.derived.protocol_profile,
                plan.funding.grant.round.slot,
                seat,
                faster_hex::hex_string(expected),
            ))?;
            let request = serde_json::json!({ "message":draft.derived.message, "seat":seat,
                "profile":draft.derived.protocol_profile, "slot":plan.funding.grant.round.slot });
            let journal = Journal::open(&journal, binding)?;
            let _writer = misaka_cli::writer::lease(&params).map_err(error)?;
            let approval = match journal.begin::<Approval>("plan2-consent", &request, MAX_APPROVAL_BYTES)? {
                Step::Saved(saved) => saved,
                Step::Fresh(pending) => {
                    if let Some(path) = &key.key_file {
                        crate::keys::require_key_file_mode(path)?;
                    }
                    let signer = key.source().load_key()?;
                    if signer.public_key() != expected {
                        return Err(error("local signing key differs from the original party; journal intent is preserved"));
                    }
                    let signature = signer.sign_with_context(draft.derived.message.as_byte_slice(), signature_domain(&draft.derived));
                    let result = Approval {
                        schema: APPROVAL_SCHEMA.into(),
                        profile: draft.derived.protocol_profile,
                        slot: plan.funding.grant.round.slot,
                        message: draft.derived.message,
                        seat,
                        public_key: faster_hex::hex_string(expected),
                        signature: faster_hex::hex_string(&signature),
                    };
                    check_approval(&plan, &draft.derived, &result)?;
                    pending.complete(&result)?;
                    result
                }
            };
            check_approval(&plan, &draft.derived, &approval)?;
            write_json(&out, &approval, MAX_APPROVAL_BYTES)?;
            println!("{}", serde_json::json!({"message":approval.message,"seat":seat,"output":out,"submitted":false}));
        }
        Gc2PlanCmd::Seal { draft, approvals, out } => {
            let (draft, plan) = load_draft(&draft)?;
            check_context(&local_params(ctx)?, &draft, &plan)?;
            if approvals.len() != 5 {
                return Err(error("PLAN2 requires exactly five approval files"));
            }
            let approvals = approvals.iter().map(|path| json(path, MAX_APPROVAL_BYTES)).collect::<Result<Vec<Approval>, _>>()?;
            let packet = seal(&plan, &draft.derived, &approvals)?;
            let _writer = misaka_cli::writer::lease(&local_params(ctx)?).map_err(error)?;
            persist_new(&out, |file| file.write_all(&packet).map_err(error))?;
            println!(
                "{}",
                serde_json::json!({"protocolProfile":draft.derived.protocol_profile,
                "slot":draft.spec.slot,"message":draft.derived.message,"payloadBytes":packet.len(),
                "payloadSha256":sha256(&packet),"output":out,"funded":false,"submitted":false})
            );
        }
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use kaspa_consensus_core::{
        header::GC2_HEADER_VERSION,
        palw_gc2::profile::{BootstrapCommitments, CertificationRules, HistoryLimits},
        palw_native_carriage_v22::NativeCarrierEnvelopeV22,
        palw_state_v2::{
            gc2_dealer_fold::IsolatedDealerDescriptor, gc2_dealer_funding::StagePolicy, gc2_shared_calendar::SharedSupply,
        },
    };
    use kaspa_pq_validator_core::ValidatorKey;

    // Offline codec fixtures only: these are not selected cohort evidence,
    // a capacity simulation, funded UTXOs or a native acceptance claim.
    fn inputs(n: usize) -> (IsolatedGc2Manifest, FundingPolicy, PlanSpec, [ValidatorKey; 4]) {
        let h = Hash64::from_u64_word;
        let signers = std::array::from_fn(|i| ValidatorKey::from_seed([i as u8 + 1; 32]));
        let channels: [ValidatorKey; 4] = std::array::from_fn(|i| ValidatorKey::from_seed([i as u8 + 11; 32]));
        let envelope = NativeCarrierEnvelopeV22 {
            max_payload_bytes: 60_000,
            max_inputs: 4,
            max_outputs: 4,
            max_signature_script_bytes: 8192,
            max_output_script_bytes: 69,
            max_sig_ops: 4,
            max_storage_mass: 100_000,
        };
        let policy = FundingPolicy {
            dealer_principal: 100,
            retention_after_certificate_daa: 10,
            retained_extra_bytes: 4096,
            minimum_admission_fee: 1,
            fees_per_service_unit: 1,
            admission: envelope,
            shared: SharedSupply {
                positions: 128,
                total: [1, 1_000_000, 1_000_000, 1_000_000, 1_000_000, 1_000_000],
                ordinary: [0; 6],
                retained_bytes: 10_000_000,
                io_available: 1_000_000,
                transport_available: 1_000_000,
            },
            stage: std::array::from_fn(|_| StagePolicy {
                envelope,
                units: 64,
                after_previous_daa: 1,
                verification_units: 64,
                io_bytes: 1000,
                transport_bytes: 1000,
            }),
        };
        let mut confirmation = [0; 64];
        confirmation[0] = 1;
        let manifest = IsolatedGc2Manifest {
            exec_annex: None,
            version: 1,
            network: h(1),
            genesis: h(2),
            header_version: GC2_HEADER_VERSION,
            activation_daa: 20,
            bootstrap: BootstrapCommitments {
                block: h(42),
                daa_score: 10,
                blue_score: 10,
                palw_state: h(3),
                utxo_state: h(4),
                evm_state: Hash64::default(),
                effective_order: h(5),
                certified_index: h(6),
                pending_liabilities: h(7),
                retained_material: h(8),
                legacy_identity: kaspa_hashes::Hash::from_bytes([1; 32]),
                legacy_schedule: kaspa_hashes::Hash::from_bytes([2; 32]),
            },
            history: HistoryLimits {
                max_merge_groups: 32,
                max_accepted_transactions: 128,
                max_parent_reads: 32,
                max_parent_edges: 128,
            },
            certification: CertificationRules {
                faults: 1,
                max_positions: 4,
                max_population: 16,
                max_reservations_per_panel: 4,
                minimum_liability_per_position: 100,
                max_replay_window_daa: 100,
                max_certificate_bytes: 65536,
                max_certificates_per_block: 2,
                max_observed_certificates: 32,
            },
            dealer: IsolatedDealerDescriptor {
                from_daa: 20,
                enroll_until_daa: 200,
                max_active_slots: 4,
                max_trials: 32,
                capacity_policy: policy.id().unwrap(),
            },
            confirmation_work_le: confirmation,
            confirmation_depth: 2,
            maturity: None,
            forfeiture: None,
        };
        let spec = PlanSpec {
            conditional_daa: false,
            source_header: None,
            capacity: None,
            parent: h(12),
            slot: h(6),
            authority_anchor: h(8),
            holder_keys: std::array::from_fn(|i| faster_hex::hex_string(signers[i].public_key())),
            channel_keys: std::array::from_fn(|i| faster_hex::hex_string(channels[i].public_key())),
            // Sponsor independence is not a new protocol requirement.
            sponsor: faster_hex::hex_string(signers[0].public_key()),
            bonds: std::array::from_fn(|i| TransactionOutpoint::new(h(13), i as u32)),
            fee_inputs: (0..n).map(|i| TransactionOutpoint::new(h(14), i as u32)).collect(),
            exchange_from_blue: 30,
            exchange_until_blue: 35,
            close_blue_score: 40,
            release_from_daa: 50,
            deadline_exclusive_daa: 60,
            stages: std::array::from_fn(|i| {
                if i < 5 { Window { earliest_daa: 25, deadline_daa: 29 } } else { Window { earliest_daa: 50, deadline_daa: 59 } }
            }),
        };
        (manifest, policy, spec, signers)
    }
    pub(in crate::paid_submission) fn selected_plan3_fixture() -> (DealerPlan, Hash64, [ValidatorKey; 4]) {
        let (manifest, policy, mut spec, keys) = inputs(1);
        spec.conditional_daa = true;
        let (plan, derived) = construct(&manifest, policy, &spec).unwrap();
        (plan, derived.protocol_profile, keys)
    }
    #[test]
    fn public_calendar_defaults_to_plan6_only_for_configured_v2() {
        assert_eq!(calendar_version_for(false, None).unwrap(), SELECTED_VERSION);
        assert_eq!(calendar_version_for(false, Some(EVENT_VERSION)).unwrap(), EVENT_VERSION);
        assert_eq!(calendar_version_for(true, None).unwrap(), EVENT_VERSION);
        assert_eq!(calendar_version_for(true, Some(EVENT_VERSION)).unwrap(), EVENT_VERSION);
        assert!(calendar_version_for(true, Some(SELECTED_VERSION)).is_err());
    }

    #[test]
    fn public_plan6_keeps_raw_policy_and_checks_source_calendar_and_deadlines() {
        use kaspa_consensus_core::{
            header::Header,
            palw_gc2::{
                capacity_v1::CapacityAnchorV1,
                public_activation::{PublicCalendarV2, PublicServiceRulesV1, VERSION_V2},
            },
            palw_tb1::winner_clock::Policy,
        };
        // Codec fixture only. The configured public override and native quoted
        // allocation additionally require the authenticated KEY06 generation.
        let h = Hash64::from_u64_word;
        let (mut manifest, mut policy, mut spec, signers) = inputs(1);
        manifest.version = 2;
        manifest.genesis = PALW_T12_GENESIS.hash;
        manifest.network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(b"testnet-12", Some(manifest.genesis));
        policy.shared.total[1] = policy.shared.total[3] / kaspa_consensus_core::constants::TRANSIENT_BYTE_TO_MASS_FACTOR;
        policy.shared.ordinary = [0, 1, 1, 4, 1, 1];
        for (stage, count) in policy.stage.iter_mut().zip([48, 16, 16, 16, 3, 1, 1]) {
            stage.units = count;
        }
        manifest.dealer.capacity_policy = policy.id().unwrap();
        let calendar = PublicCalendarV2::RULES;
        let adoption = PublicAdoptionV2 {
            calendar,
            prior_params_id: manifest.bootstrap.legacy_identity,
            adoption_parent: CapacityAnchorV1 {
                block: manifest.bootstrap.block,
                daa_score: manifest.bootstrap.daa_score,
                blue_score: manifest.bootstrap.blue_score,
                palw_state: manifest.bootstrap.palw_state,
            },
            funding_calendar_id: PublicAdoptionV2::funding_calendar_id(calendar, policy.id().unwrap()).unwrap(),
        };
        let activation = PublicActivationV1 {
            version: VERSION_V2,
            manifest,
            adoption_v2: Some(adoption),
            rules: PublicServiceRulesV1 {
                version: VERSION_V2,
                first_assignment: h(2),
                predecessor_assignment: h(3),
                predecessor_generation: 2,
                shared: policy.shared,
                default_rules_version: kaspa_consensus_core::palw_tb1::split_contract::default_schedule::RULES_VERSION,
                court: Policy {
                    from_daa: manifest.activation_daa,
                    notice: 1,
                    hard: 6,
                    material: 6,
                    liability: 6,
                    data: 1,
                    reexecution: 1,
                    filing: 1,
                    adjudication: 1,
                    inclusion: 1,
                    daa_per_service_unit: 1,
                    replay_units_per_daa: 1,
                    network_stock_bytes: policy.shared.retained_bytes,
                    evidence_bytes: 1,
                    source_body_bytes: 1,
                    max_position_tiles: 1,
                },
            },
        };
        activation.validate().unwrap();
        let mut header = Header::from_precomputed_hash(Hash64::default(), vec![spec.parent]);
        header.version = GC2_HEADER_VERSION;
        header.blue_score = 24;
        header.daa_score = 25;
        header.gc2_extension.contract_id = manifest.contract_id().unwrap();
        header.gc2_extension.security_parent = spec.parent;
        header.gc2_extension.ordered_acceptance_root = h(37);
        header.try_finalize().unwrap();
        let source = kaspa_rpc_core::RpcHeader::from(&header);
        spec.parent = header.hash;
        spec.conditional_daa = true;
        spec.source_header = Some(source.clone());
        for stage in &mut spec.stages {
            stage.earliest_daa = header.daa_score;
        }
        let consent = SelectedConsent { version: EVENT_VERSION, accepted_daa: 26, commitment: h(48) };
        let (plan, derived) = construct_selected(&manifest, policy, &spec, Some(consent)).unwrap();
        assert_eq!(plan.terms.capacity_policy, manifest.dealer.capacity_policy);
        assert_ne!(plan.terms.capacity_policy, adoption.funding_calendar_id);
        assert_eq!(signature_domain(&derived), SIGNATURE_DOMAIN_V6);
        let packet = seal(&plan, &derived, &approvals(&plan, &derived, &signers)).unwrap();
        let restored = reopen_public_plan(spec.parent, &packet, consent.accepted_daa).unwrap();
        assert_eq!(restored, (plan.clone(), derived.protocol_profile, consent));
        assert!(reopen_public_plan(h(99), &packet, consent.accepted_daa).is_err());
        let mut stale = packet.clone();
        *stale.last_mut().unwrap() ^= 1;
        assert!(reopen_public_plan(spec.parent, &stale, consent.accepted_daa).is_err());
        let check = |a: &PublicActivationV1, p: &DealerPlan, v, src: &kaspa_rpc_core::RpcHeader, daa| {
            check_public_schedule(a, &p.into(), derived.protocol_profile, v, src, daa)
        };
        check(&activation, &plan, EVENT_VERSION, &source, 26).unwrap();
        assert!(check(&activation, &plan, SELECTED_VERSION, &source, 26).is_err());
        assert!(check(&activation, &plan, EVENT_VERSION, &source, 24).is_err());
        assert!(check(&activation, &plan, EVENT_VERSION, &source, 30).is_err());
        let mut changed = activation;
        changed.adoption_v2.as_mut().unwrap().funding_calendar_id = manifest.dealer.capacity_policy;
        assert!(check(&changed, &plan, EVENT_VERSION, &source, 26).is_err());
        let mut changed = activation;
        changed.rules.shared.retained_bytes += 1;
        assert!(check(&changed, &plan, EVENT_VERSION, &source, 26).is_err());
        let mut changed = plan.clone();
        changed.funding.policy.minimum_admission_fee += 1;
        assert!(check(&activation, &changed, EVENT_VERSION, &source, 26).is_err());
        let mut changed = source;
        changed.blue_score += 1;
        assert!(check(&activation, &plan, EVENT_VERSION, &changed, 26).is_err());
    }

    #[test]
    fn selected_plan6_signature_requires_live_original_candidate() {
        let h = Hash64::from_u64_word;
        let mut quote = SelectedQuote {
            version: EVENT_VERSION,
            adopted: true,
            point: h(1),
            origin: h(1),
            terms: h(2),
            profile: h(3),
            accepted_daa: 20,
            commitment: h(4),
            placements: vec![],
            claim_edges: None,
            conditional_quotas: None,
            current_candidate_blue: Some(11),
            current_candidate_daa: Some(20),
            signable_at_candidate: Some(true),
        };
        let consent = SelectedConsent { version: EVENT_VERSION, accepted_daa: 20, commitment: h(4) };
        assert!(quote.authorize(consent).is_ok());
        let encoded = serde_json::to_value(&quote).unwrap();
        assert_eq!(encoded["currentCandidateBlue"], 11);
        assert_eq!(encoded["currentCandidateDaa"], 20);
        assert_eq!(encoded["signableAtCandidate"], true);
        quote.point = h(5);
        assert!(quote.authorize(consent).is_err());
        quote.point = quote.origin;
        quote.current_candidate_daa = Some(21);
        assert!(quote.authorize(consent).is_err());
        quote.current_candidate_daa = Some(20);
        quote.signable_at_candidate = Some(false);
        assert!(quote.authorize(consent).is_err());
        quote.signable_at_candidate = None;
        assert!(quote.authorize(consent).is_err());
        quote.version = SELECTED_VERSION;
        quote.point = h(5);
        quote.current_candidate_blue = None;
        quote.current_candidate_daa = None;
        assert!(quote.authorize(SelectedConsent { version: SELECTED_VERSION, ..consent }).is_ok());
    }

    #[test]
    fn gc2_plan3_signed_source_header_recomputes_hash_and_pins_profile() {
        use kaspa_consensus_core::header::Header;
        let (manifest, policy, mut spec, _) = inputs(1);
        let mut header = Header::from_precomputed_hash(Hash64::default(), vec![spec.parent]);
        header.version = GC2_HEADER_VERSION;
        header.daa_score = 25;
        header.gc2_extension.contract_id = manifest.contract_id().unwrap();
        header.gc2_extension.security_parent = spec.parent;
        header.gc2_extension.ordered_acceptance_root = Hash64::from_u64_word(37);
        header.try_finalize().unwrap();
        spec.parent = header.hash;
        spec.conditional_daa = true;
        spec.source_header = Some(kaspa_rpc_core::RpcHeader::from(&header));
        assert!(construct(&manifest, policy.clone(), &spec).is_ok());
        spec.source_header.as_mut().unwrap().daa_score += 1;
        assert!(construct(&manifest, policy.clone(), &spec).is_err());
        header.gc2_extension.contract_id = Hash64::from_u64_word(111);
        header.try_finalize().unwrap();
        spec.parent = header.hash;
        spec.source_header = Some(kaspa_rpc_core::RpcHeader::from(&header));
        assert!(construct(&manifest, policy, &spec).is_err());
    }
    fn approvals(plan: &DealerPlan, derived: &Derived, keys: &[ValidatorKey; 4]) -> Vec<Approval> {
        (0u8..5)
            .map(|seat| {
                let signer = &keys[if seat == 4 { 0 } else { seat as usize }];
                let signature = signer.sign_with_context(derived.message.as_byte_slice(), signature_domain(derived));
                Approval {
                    schema: APPROVAL_SCHEMA.into(),
                    profile: derived.protocol_profile,
                    slot: plan.funding.grant.round.slot,
                    message: derived.message,
                    seat,
                    public_key: faster_hex::hex_string(signer.public_key()),
                    signature: faster_hex::hex_string(&signature),
                }
            })
            .collect()
    }

    #[test]
    fn gc2_cli_plan2_preserves_original_budget_keys_deadline_and_canonical_input_bound() {
        let (manifest, policy, mut spec, _) = inputs(64);
        let (plan, derived) = construct(&manifest, policy.clone(), &spec).unwrap();
        assert_eq!(plan.funding.fee_inputs, spec.fee_inputs);
        assert_eq!(plan.terms.bonds, spec.bonds.map(PalwBondKeyV2));
        assert_eq!(plan.sponsor, plan.funding.grant.holder_keys[0]);
        assert_eq!(derived.until_daa, 70);
        assert_eq!(derived.payment_budget, plan.payment_budget_id().unwrap());
        assert_eq!(derived.reservation, plan.terms.reservation_id(manifest.genesis, spec.slot).unwrap());
        assert_eq!(derived.authorization, plan.funding.grant.authorization_id().unwrap());
        spec.fee_inputs.swap(0, 1);
        assert!(construct(&manifest, policy.clone(), &spec).is_err());
        spec.fee_inputs.swap(0, 1);
        spec.fee_inputs.push(TransactionOutpoint::new(Hash64::from_u64_word(14), 64));
        assert!(construct(&manifest, policy.clone(), &spec).is_err());
        spec.fee_inputs.clear();
        assert!(construct(&manifest, policy, &spec).is_err());
    }

    #[test]
    fn gc2_cli_plan2_seal_requires_five_exact_parties_and_orders_the_native_packet() {
        let (manifest, policy, spec, keys) = inputs(1);
        let (plan, derived) = construct(&manifest, policy, &spec).unwrap();
        let approvals = approvals(&plan, &derived, &keys);
        let expected = seal(&plan, &derived, &approvals).unwrap();
        assert_eq!(expected.len(), PLAN_V2_FIXED_BYTES + 68);
        assert_eq!(&expected[..8], b"GC2PLAN2");
        let mut reversed = approvals.clone();
        reversed.reverse();
        assert_eq!(seal(&plan, &derived, &reversed).unwrap(), expected);
        assert!(seal(&plan, &derived, &approvals[..4]).is_err());
        let mut duplicate = approvals.clone();
        duplicate[4] = duplicate[0].clone();
        assert!(seal(&plan, &derived, &duplicate).is_err());
        let mut wrong = approvals.clone();
        wrong[0].profile = Hash64::from_u64_word(99);
        assert!(seal(&plan, &derived, &wrong).is_err());
        let mut wrong = approvals.clone();
        wrong[4].signature.replace_range(0..2, if approvals[4].signature.starts_with("00") { "01" } else { "00" });
        assert!(seal(&plan, &derived, &wrong).is_err());
        let mut changed = plan.clone();
        changed.terms.until_daa += 1;
        let mut other = derived.clone();
        other.message = changed.message_v2(derived.protocol_profile).unwrap();
        assert!(seal(&changed, &other, &approvals).is_err());
    }

    #[test]
    fn gc2_plan3_conditional_quote_and_five_signatures_never_reuse_plan2_approval() {
        let (manifest, policy, mut spec, keys) = inputs(1);
        let (legacy, original) = construct(&manifest, policy.clone(), &spec).unwrap();
        let old = approvals(&legacy, &original, &keys);
        spec.conditional_daa = true;
        let (plan, conditional) = construct(&manifest, policy, &spec).unwrap();
        assert_ne!(original.payment_budget, conditional.payment_budget);
        assert_ne!(original.reservation, conditional.reservation);
        assert_ne!(original.authorization, conditional.authorization);
        assert_ne!(original.message, conditional.message);
        assert!(seal(&plan, &conditional, &old).is_err());
        let approved = approvals(&plan, &conditional, &keys);
        let raw = seal(&plan, &conditional, &approved).unwrap();
        assert_eq!(&raw[..8], b"GC2PLAN3");
        assert_eq!(&raw[72..74], &3u16.to_le_bytes());
        assert!(seal(&legacy, &original, &approved).is_err());
    }

    #[test]
    fn gc2_cli_plan2_reopen_recomputes_terms_and_rejects_policy_or_digest_substitution() {
        let (manifest, policy, spec, _) = inputs(1);
        let (_, derived) = construct(&manifest, policy.clone(), &spec).unwrap();
        let raw = manifest.to_bytes().unwrap();
        assert!(profile(&raw, &sha256(&raw)).is_ok());
        assert!(profile(&raw, &"00".repeat(32)).is_err());
        let mut changed_policy = policy.clone();
        changed_policy.retention_after_certificate_daa += 1;
        assert!(construct(&manifest, changed_policy, &spec).is_err());
        let draft = Draft {
            schema: DRAFT_SCHEMA.into(),
            profile_sha256: sha256(&raw),
            profile_hex: faster_hex::hex_string(&raw),
            policy_hex: faster_hex::hex_string(&borsh::to_vec(&policy).unwrap()),
            spec,
            derived,
        };
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("draft.json");
        write_json(&path, &draft, MAX_DRAFT_BYTES).unwrap();
        assert!(load_draft(&path).is_ok());
        let mut changed = draft;
        changed.spec.parent = Hash64::from_u64_word(90);
        let changed_path = directory.path().join("changed.json");
        write_json(&changed_path, &changed, MAX_DRAFT_BYTES).unwrap();
        assert!(load_draft(&changed_path).is_err());
    }
}
