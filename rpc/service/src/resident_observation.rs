//! Bounded diagnostic projections of one actual checked native post-state.
//! These views do not construct an issuer, authorize a packet, or infer acceptance
//! from a worker journal. A moving selected point is a retryable unobserved read.
use kaspa_consensus_core::{
    api::ConsensusApi, blockstatus::BlockStatus, config::params::Params,
    hashing::header::hash, palw_minimal_review_v1::{MinimalRandomnessV1, ReviewRoleV1},
    palw_fast_final600::{cycle::CycleLeaseV1, offer::JobOfferV1},
    palw_state_v2::{PalwBlockContextV2, PalwChainStateV2,
        moe3_order::batch::venue::LISTING_VIEW,
        fast_cycle::FastCycleLeaseReceipt,
        fast_jobs::{AcceptedJobOfferV1, JobPhaseV1},
        fast_vss::{PhaseCutV1, cycle_id}},
    palw_tb1::vss_public::successor_ready::CommonVssEpoch,
    palw_unified_carrier_and_eligibility_v1::schedule::NativeRateClockPolicy,
    Hash64,
};
use kaspa_rpc_core::service_income;
use serde_json::{Value, json};
use std::io;

mod action;
pub(crate) mod admission;
mod capacity;
mod order;
mod payout;
mod refund_payment;
mod proceeds;
use kaspa_rpc_core::market_action::proceeds as proceeds_origin;
mod trade_payment;
use kaspa_rpc_core::market_action::refund::{origin,payment,trade};
pub(crate) use kaspa_consensus_core::palw_market_observation_v1::SETTLEMENT_VIEW;
mod reuse;
pub(crate) const INCOME_VIEW: &str = "resident-service-income-v1";
pub(crate) const REFUND_VIEW: &str = "minimal-resident-refund-v1";
pub(crate) const ORDER_VIEW: &str = "moe3-continuous-order-v1";
pub(crate) use kaspa_consensus_core::palw_tb1::carriage_block::budget::initial::VIEW as INITIAL_VIEW;
pub(crate) const JOB_VIEW: &str = "minimal-resident-job-resources-v1";
pub(crate) const CONTROL_VIEW: &str = "tb1-control-acceptance-v1";
pub(crate) const LEASE_SOURCE_VIEW: &str = "minimal-resident-lease-source-v2";
const MAX_ROWS: usize = 64;
const MAX_CONFIRMATIONS: u32 = 64;
const MAX_JSON_BYTES: usize = 512 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Query {
    Income(service_income::Query),
    OwnerBook { tip: Hash64, model: Hash64, owner: Hash64 },
    PositionPublication { tip: Hash64, wallet: Option<(Hash64, Hash64)> },
    Action(kaspa_rpc_core::market_action::Query),
    OrderedAction(kaspa_rpc_core::market_action::Query),
    ProceedsOrigin(proceeds_origin::Request),
    ProceedsPayment(payment::ProceedsRequest),
    TargetAction(kaspa_rpc_core::market_action::Query),
    RefundWriters(kaspa_rpc_core::market_action::Query),
    WindowWriters(kaspa_rpc_core::market_action::Query),
    OrderSteps(kaspa_rpc_core::market_action::Query),
    RefundPayment(payment::Request),
    TradeOrigin(payment::Request),
    TradePayment(payment::Request),
    TradePlacement(payment::Request),
    RefundOrigin(payment::Request),
    RefundExpiry(payment::Request),
    FundedRefund(kaspa_rpc_core::market_action::Query),
    ActionSources { tip: Hash64, accepting: Hash64 },
    Payout(kaspa_rpc_core::market_payout::Query),
    Capacity(kaspa_rpc_core::market_capacity::Query),
    RoundSupply(kaspa_rpc_core::market_capacity::Query, u64),
    Listing { tip: Hash64, model: Hash64 },
    Settlement { tip: Hash64, order: Hash64, previous: Option<(Hash64, Hash64)> },
    Order { tip: Hash64, order: Hash64 },
    State { tip: Hash64 },
    JobResources { tip: Hash64, id: Hash64 },
    InitialPosition { tip: Hash64, starting: bool },
    Control { tip: Hash64, child: Hash64 },
    LeaseSource { tip: Hash64 },
    InitialLeaseSource { tip: Hash64 },
    CertifiedLeaseSource { tip: Hash64, anchor: Hash64 },
    Stop { tip: Hash64, model: Hash64, cause: Hash64, deadline: u64, fee: Option<kaspa_consensus_core::tx::TransactionOutpoint> },
    Cycle { tip: Hash64, lease: Hash64, sequence: u64 },
    Claim { tip: Hash64, claim: Hash64 },
    Reuse { tip: Hash64, claim: Hash64, recipient: Option<Hash64>, successor: Option<Hash64> },
}
impl Query {
    /// The selected market, a Claim's local Final and the operating
    /// schedule remain readable for diagnosis during a bootstrap hold.
    /// None of them authorizes a payment against the protected prefix.
    pub(crate) fn requires_checkpoint(self) -> bool {
        match self {
            Self::JobResources { .. } | Self::InitialPosition { .. } | Self::Control { .. } | Self::Settlement { .. } | Self::Action(_) | Self::OrderedAction(_) | Self::TargetAction(_) | Self::ProceedsOrigin(_) | Self::ProceedsPayment(_) | Self::RefundWriters(_) | Self::WindowWriters(_) | Self::OrderSteps(_) | Self::RefundExpiry(_) | Self::TradeOrigin(_) | Self::TradePayment(_) | Self::TradePlacement(_) | Self::RefundOrigin(_) | Self::RefundPayment(_) | Self::FundedRefund(_) | Self::ActionSources { .. } | Self::Payout(_) | Self::Income(_) | Self::Reuse { .. } | Self::InitialLeaseSource { .. } => true,
            Self::OwnerBook { .. } | Self::PositionPublication { .. } | Self::Order { .. } | Self::Listing { .. } | Self::Capacity(_) | Self::RoundSupply(..) | Self::State { .. }
            | Self::LeaseSource { .. } | Self::CertifiedLeaseSource { .. } | Self::Stop { .. } | Self::Cycle { .. } | Self::Claim { .. } => false,
        }
    }

    pub(crate) fn tip(self) -> Hash64 {
        match self {
            Self::ProceedsOrigin(q) => q.tip,
            Self::ProceedsPayment(q) => q.tip,
            Self::Income(q) => q.tip,
            Self::RefundExpiry(q) | Self::TradeOrigin(q) | Self::TradePayment(q) | Self::TradePlacement(q) | Self::RefundOrigin(q) | Self::RefundPayment(q) => q.tip,
            Self::Capacity(q) | Self::RoundSupply(q, _) => q.tip,
            Self::Action(q) | Self::OrderedAction(q) | Self::TargetAction(q) | Self::RefundWriters(q) | Self::WindowWriters(q) | Self::OrderSteps(q) | Self::FundedRefund(q) => q.tip,
            Self::JobResources { tip, .. } | Self::InitialPosition { tip, .. } | Self::Control { tip, .. } | Self::ActionSources { tip, .. } => tip,
            Self::Payout(q) => q.tip,
            Self::OwnerBook { tip, .. } | Self::PositionPublication { tip, .. } | Self::Settlement { tip, .. } | Self::Order { tip, .. } | Self::Listing { tip, .. } | Self::Stop { tip, .. } | Self::State { tip } | Self::LeaseSource { tip } | Self::InitialLeaseSource { tip } | Self::CertifiedLeaseSource { tip, .. }
            | Self::Cycle { tip, .. } | Self::Claim { tip, .. } | Self::Reuse { tip, .. } => tip,
        }
    }
    fn kind(self) -> &'static str {
        match self {
            Self::ProceedsOrigin(_) => proceeds_origin::VIEW,
            Self::ProceedsPayment(_) => payment::PROCEEDS_VIEW,
            Self::Income(_) => service_income::VIEW,
            Self::Capacity(_) | Self::RoundSupply(..) => kaspa_rpc_core::market_capacity::VIEW,
            Self::OwnerBook { .. } => kaspa_rpc_core::market_position::BOOK_VIEW,
            Self::PositionPublication { .. } => kaspa_rpc_core::market_position::PUBLICATION_VIEW,
            Self::Action(_) => kaspa_rpc_core::market_action::VIEW,
            Self::RefundPayment(_) => payment::PAYMENT_VIEW,
            Self::TradeOrigin(_) => trade::VIEW,
            Self::TradePayment(_) => trade::PAYMENT,
            Self::TradePlacement(_) => trade::PLACEMENT,
            Self::RefundOrigin(_) => origin::VIEW,
            Self::RefundExpiry(_) => origin::EXPIRY_VIEW,
            Self::FundedRefund(_) => kaspa_rpc_core::market_action::refund::VIEW,
            Self::RefundWriters(_) => kaspa_rpc_core::market_action::REFUND_WRITERS_VIEW,
            Self::OrderSteps(_) => kaspa_rpc_core::market_action::ORDER_STEPS_VIEW,
            Self::WindowWriters(_) => kaspa_rpc_core::market_action::WINDOW_WRITERS_VIEW,
            Self::TargetAction(_) => kaspa_rpc_core::market_action::TARGET_VIEW,
            Self::OrderedAction(_) => kaspa_rpc_core::market_action::ORDERED_VIEW,
            Self::ActionSources { .. } => kaspa_rpc_core::market_action::sources::VIEW,
            Self::Payout(_) => kaspa_rpc_core::market_payout::VIEW,
            Self::Listing { .. } => LISTING_VIEW,
            Self::Settlement { .. } => SETTLEMENT_VIEW,
            Self::JobResources { .. } => JOB_VIEW,
            Self::InitialPosition { .. } => INITIAL_VIEW,
            Self::Control { .. } => CONTROL_VIEW,
            Self::Order { .. } => ORDER_VIEW,
            Self::Reuse { recipient: Some(_), .. } => INCOME_VIEW,
            Self::Reuse { recipient: None, .. } => REFUND_VIEW,
            Self::Stop { .. } => "mad2-model-stop-v1",
            Self::State { .. } => "minimal-resident-state-v1",
            Self::LeaseSource { .. } | Self::InitialLeaseSource { .. } | Self::CertifiedLeaseSource { .. } => LEASE_SOURCE_VIEW,
            Self::Cycle { .. } => "minimal-resident-cycle-v1",
            Self::Claim { .. } => "minimal-resident-claim-v1",
        }
    }
}
fn bad(why: &'static str) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, why) }
fn input() -> io::Error { io::Error::new(io::ErrorKind::InvalidInput,
    "expected exact TIP and the selected view key (payment views use TIP/CLAIM[/RECIPIENT][/job/OFFER])") }
fn pending(why: &'static str) -> io::Error { io::Error::new(io::ErrorKind::WouldBlock, why) }
fn other(error: impl std::fmt::Display) -> io::Error { io::Error::other(error.to_string()) }
fn id(text: &str) -> io::Result<Hash64> {
    if text.len() != 128 || !text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) { return Err(input()); }
    let value: Hash64 = text.parse().map_err(|_| input())?;
    if value == Hash64::default() { return Err(input()); }
    Ok(value)
}
pub(crate) fn parse(view: &str, key: &str) -> io::Result<Query> {
    if view == kaspa_rpc_core::market_position::BOOK_VIEW {
        if key.len() != 386 { return Err(input()); }
        let mut parts = key.split('/');
        let mut next = || id(parts.next().ok_or_else(input)?);
        return Ok(Query::OwnerBook { tip: next()?, model: next()?, owner: next()? });
    }
    if view == kaspa_rpc_core::market_position::PUBLICATION_VIEW {
        if !matches!(key.len(), 128 | 386) { return Err(input()); }
        let mut parts = key.split('/');
        let tip = id(parts.next().ok_or_else(input)?)?;
        let wallet = match parts.next() {
            Some(model) => Some((id(model)?, id(parts.next().ok_or_else(input)?)?)),
            None => None,
        };
        if parts.next().is_some() { return Err(input()); }
        return Ok(Query::PositionPublication { tip, wallet });
    }
    if view == service_income::VIEW { return service_income::Query::decode(key).map(Query::Income); }
    if view == kaspa_rpc_core::market_action::sources::VIEW {
        if key.len() != 257 { return Err(input()); }
        let (tip, accepting) = key.split_once('/').ok_or_else(input)?;
        return Ok(Query::ActionSources { tip:id(tip)?, accepting:id(accepting)? });
    }
    if view == proceeds_origin::VIEW { return proceeds_origin::Request::decode(key).map(Query::ProceedsOrigin); }
    if view == payment::PROCEEDS_VIEW { return payment::ProceedsRequest::decode(key).map(Query::ProceedsPayment); }
    if view == origin::EXPIRY_VIEW { return payment::Request::decode(key).map(Query::RefundExpiry); }
    if view == trade::VIEW { return payment::Request::decode(key).map(Query::TradeOrigin); }
    if view == trade::PAYMENT { return payment::Request::decode(key).map(Query::TradePayment); }
    if view == trade::PLACEMENT { return payment::Request::decode(key).map(Query::TradePlacement); }
    if view == origin::VIEW { return payment::Request::decode(key).map(Query::RefundOrigin); }
    if view == payment::PAYMENT_VIEW { return payment::Request::decode(key).map(Query::RefundPayment); }
    if view == kaspa_rpc_core::market_action::refund::VIEW { return kaspa_rpc_core::market_action::Query::decode(key).map(Query::FundedRefund); }
    if view == kaspa_rpc_core::market_action::ORDER_STEPS_VIEW {
        return kaspa_rpc_core::market_action::Query::decode(key).map(Query::OrderSteps);
    }
    if view == kaspa_rpc_core::market_action::WINDOW_WRITERS_VIEW {
        return kaspa_rpc_core::market_action::Query::decode(key).map(Query::WindowWriters);
    }
    if view == kaspa_rpc_core::market_action::REFUND_WRITERS_VIEW {
        return kaspa_rpc_core::market_action::Query::decode(key).map(Query::RefundWriters);
    }
    if view == kaspa_rpc_core::market_action::TARGET_VIEW { return kaspa_rpc_core::market_action::Query::decode(key).map(Query::TargetAction); }
    if view == kaspa_rpc_core::market_action::ORDERED_VIEW { return kaspa_rpc_core::market_action::Query::decode(key).map(Query::OrderedAction); }
    if view == kaspa_rpc_core::market_action::VIEW { return kaspa_rpc_core::market_action::Query::decode(key).map(Query::Action); }
    if view == kaspa_rpc_core::market_payout::VIEW { return kaspa_rpc_core::market_payout::Query::decode(key).map(Query::Payout); }
    if view == kaspa_rpc_core::market_capacity::VIEW {
        // The original TIP and TIP/CLAIM replies are canonical. Only this
        // explicit suffix requests the separate producer-round envelope.
        if key.len() > 257 + 7 + 20 { return Err(input()); }
        if let Some((market, suffix)) = key.split_once("/round/") {
            let market = kaspa_rpc_core::market_capacity::Query::decode(market)?;
            let round = suffix.parse::<u64>().ok().filter(|n| n.to_string() == suffix).ok_or_else(input)?;
            if market.claim.is_none() { return Err(input()); }
            return Ok(Query::RoundSupply(market, round));
        }
        return kaspa_rpc_core::market_capacity::Query::decode(key).map(Query::Capacity);
    }
    if view == SETTLEMENT_VIEW {
        if key.len() > 4 * 128 + 3 { return Err(input()); }
        let mut parts = key.split('/');
        let tip = id(parts.next().ok_or_else(input)?)?;
        let order = id(parts.next().ok_or_else(input)?)?;
        let previous = match parts.next() {
            Some(block) => Some((id(block)?, id(parts.next().ok_or_else(input)?)?)),
            None => None,
        };
        if parts.next().is_some() { return Err(input()); }
        return Ok(Query::Settlement { tip, order, previous });
    }
    if view == "mad2-model-stop-v1" {
        let malformed = || io::Error::new(io::ErrorKind::InvalidInput, "invalid stop review key");
        if key.len() > 4 * 128 + 5 + 20 + 10 { return Err(malformed()); }
        let mut parts = key.split('/');
        let tip = id(parts.next().ok_or_else(malformed)?)?;
        let model = id(parts.next().ok_or_else(malformed)?)?;
        let cause = id(parts.next().ok_or_else(malformed)?)?;
        let raw = parts.next().ok_or_else(malformed)?;
        let deadline: u64 = raw.parse().map_err(|_| malformed())?;
        if deadline == 0 || deadline.to_string() != raw { return Err(malformed()); }
        let fee = if let Some(tx) = parts.next() {
            let raw = parts.next().ok_or_else(malformed)?;
            let index: u32 = raw.parse().map_err(|_| malformed())?;
            if raw != index.to_string() { return Err(malformed()); }
            Some(kaspa_consensus_core::tx::TransactionOutpoint::new(id(tx)?, index))
        } else { None };
        if parts.next().is_some() { return Err(malformed()); }
        return Ok(Query::Stop { tip, model, cause, deadline, fee });
    }
    if matches!(view, REFUND_VIEW | INCOME_VIEW) {
        if key.len() > 4 * 128 + 7 { return Err(input()); }
        let mut parts = key.split('/');
        let tip = id(parts.next().ok_or_else(input)?)?;
        let claim = id(parts.next().ok_or_else(input)?)?;
        let recipient = if view == INCOME_VIEW { Some(id(parts.next().ok_or_else(input)?)?) } else { None };
        let successor = match parts.next() {
            None => None,
            Some("job") => Some(id(parts.next().ok_or_else(input)?)?),
            _ => return Err(input()),
        };
        if parts.next().is_some() || successor == Some(claim) { return Err(input()); }
        return Ok(Query::Reuse { tip, claim, recipient, successor });
    }
    if key.len() > 128 + 1 + 128 + 1 + 20 { return Err(input()); }
    let mut p = key.split('/');
    let tip = id(p.next().ok_or_else(input)?)?;
    let query = match view {
        ORDER_VIEW => Query::Order { tip, order: id(p.next().ok_or_else(input)?)? },
        LISTING_VIEW => Query::Listing { tip, model: id(p.next().ok_or_else(input)?)? },
        "minimal-resident-state-v1" => Query::State { tip },
        INITIAL_VIEW => Query::InitialPosition { tip, starting: match p.next() {
            Some("register") => false,
            Some("start") => true,
            _ => return Err(input()),
        }},
        CONTROL_VIEW => Query::Control { tip, child: id(p.next().ok_or_else(input)?)? },
        LEASE_SOURCE_VIEW => match p.next() {
            None => Query::LeaseSource { tip },
            Some("initial") => Query::InitialLeaseSource { tip },
            Some("certified") => Query::CertifiedLeaseSource { tip, anchor: id(p.next().ok_or_else(input)?)? },
            _ => return Err(input()),
        },
        "minimal-resident-cycle-v1" => {
            let lease = id(p.next().ok_or_else(input)?)?;
            let text = p.next().ok_or_else(input)?;
            if text.is_empty() || text.len() > 20 || !text.bytes().all(|b| b.is_ascii_digit())
                || text.len() > 1 && text.starts_with('0') { return Err(input()); }
            let sequence = text.parse().map_err(|_| input())?;
            Query::Cycle { tip, lease, sequence }
        }
        "minimal-resident-claim-v1" => Query::Claim { tip, claim: id(p.next().ok_or_else(input)?)? },
        _ => return Err(input()),
    };
    if p.next().is_some() { return Err(input()); }
    Ok(query)
}
fn bounded(count: usize, why: &'static str) -> io::Result<()> {
    if count > MAX_ROWS { Err(bad(why)) } else { Ok(()) }
}
fn check_sequence(lease: &FastCycleLeaseReceipt, sequence: u64) -> io::Result<()> {
    if sequence < lease.lease.first_sequence || sequence >= lease.lease.end_sequence_exclusive {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "sequence is outside the exact native lease"));
    }
    if lease.profile.max_jobs_per_cycle > MAX_ROWS as u64 { return Err(bad("native cycle exceeds observation offer bound")); }
    Ok(())
}
fn point(p: &PalwBlockContextV2) -> Value {
    json!({"block":p.block,"daa":p.daa_score.to_string(),"blue":p.blue_score.to_string()})
}
fn phase(p: &PhaseCutV1) -> Value {
    json!({"block":p.block,"daa":p.daa_score.to_string(),"blue":p.blue_score.to_string(),"clockMs":p.clock_ms.to_string()})
}
fn randomness(r: &MinimalRandomnessV1) -> Value {
    json!({"role":r.role,"candidateSet":r.candidate_set,"round":r.round,"certificate":r.certificate,
        "commitment":r.commitment,"accepted":point(&r.accepted)})
}
// Use the very same B snapshot as the certified start calculation.
// The tip list remains independent, even if no leases survive until T.
fn canonical_leases<'a>(leases: impl ExactSizeIterator<Item = &'a CycleLeaseV1>) -> io::Result<Value> {
    bounded(leases.len(), "too many leases for a certified source preview")?;
    leases.map(|lease| {
        let bytes = borsh::to_vec(lease)?;
        if bytes.len() != CycleLeaseV1::WIRE_BYTES {
            return Err(bad("unexpected canonical cycle lease extent"));
        }
        Ok(Value::String(faster_hex::hex_string(&bytes)))
    }).collect::<io::Result<Vec<_>>>().map(Value::Array)
}

fn lease_view(r: &FastCycleLeaseReceipt) -> Value {
    json!({"id":r.id(),"leaseVersion":r.lease.version,"profile":r.profile.id(),"sourceAnchor":r.lease.source_anchor,
        "roleAssignment":r.lease.role_assignment,"roleEpoch":r.lease.role_epoch.to_string(),
        "firstSequence":r.lease.first_sequence.to_string(),"endSequenceExclusive":r.lease.end_sequence_exclusive.to_string(),
        "acceptedBlock":r.accepted_block,"acceptedDaa":r.accepted_daa.to_string(),"acceptedClockMs":r.accepted_clock_ms.to_string(),
        "coverageUntilMs":r.lease.coverage_until_ms.to_string(),"operationalKeys":r.lease.operational_keys,
        "fundingIntent":r.lease.funding_intent,"capacityReservation":r.lease.capacity_reservation,
        "maxJobsPerCycle":r.profile.max_jobs_per_cycle.to_string(),"originMs":r.profile.origin_ms.to_string(),
        "cycleMs":kaspa_consensus_core::palw_fast_final600::EXECUTION_CYCLE_MS.to_string(),"releasedSeats":r.released_seats,"closed":r.closed()})
}
fn offer_view(state: &PalwChainStateV2, r: &AcceptedJobOfferV1) -> io::Result<Value> {
    // Display only the exact native signing-message extent and digest. The
    // observer need not parse local Borsh or reconstruct its framing/domain.
    let message = r.offer.message()?;
    let signing_message_sha256 = kaspa_consensus_core::config::gc2_input::sha256_reader(message.as_slice())?;
    let phase = match &r.phase {
        JobPhaseV1::Queued => json!({"kind":"queued"}),
        JobPhaseV1::ExecBound { close, slot, reservation } => json!({"kind":"exec-bound","close":close,"slot":slot.to_string(),"reservation":reservation}),
        JobPhaseV1::Unexecuted { block, clock_ms } => json!({"kind":"unexecuted","block":block,"clockMs":clock_ms.to_string()}),
    };
    Ok(json!({"id":r.id(),"version":r.offer.version,"lease":r.offer.lease,"sequence":r.offer.cycle_sequence.to_string(),
        "signingMessageBytes":message.len().to_string(),"signingMessageSha256":signing_message_sha256,
        "profile":r.offer.profile,"publicMinimalContract":state.fast_job_public_contract(r.id())?,"sourceAnchor":r.offer.source_anchor,"job":r.offer.job.job,
        "model":r.offer.job.accepted_model,"class":r.offer.job.class_id,
        "ownerKeyId":kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(&r.offer.job.owner),
        "minimalReview":r.offer.review.is_some(),"accepted":point(&r.accepted),"acceptedClockMs":r.accepted_clock_ms.to_string(),
        "rewardReservation":r.reward_reservation,"reservedRewardSompi":r.reserved_reward_sompi.to_string(),
        "feePayer":r.fee_payer,"originalFeePaid":r.original_fee_paid,"originalFeeReleased":r.original_fee_released,"phase":phase}))
}
// An accepted Job retains its original ROLE even after the next handover.
// Keep the historical check separate from the current fresh-intake flag.
// Missing historical evidence cannot promote a Job or hide unrelated rows.
fn accepted_offer_view(state: &PalwChainStateV2, duty: &FastCycleLeaseReceipt, row: &AcceptedJobOfferV1) -> io::Result<Value> {
    let mut view = offer_view(state, row)?;
    if duty.lease.version == CycleLeaseV1::CERTIFIED_SUCCESSOR {
        if row.offer.lease != duty.id() { return Err(bad("accepted Job crosses its original duty")); }
        let window = state.fast_job_window_at_acceptance(duty, row);
        view["intakeAtAcceptance"] = intake_receipt(&duty.lease, window);
    }
    Ok(view)
}

fn intake_receipt(lease: &CycleLeaseV1, window: io::Result<bool>) -> Value {
    let reason = match &window {
        Ok(true) => None,
        Ok(false) => Some("original-window-not-confirmed"),
        Err(_) => Some("original-window-recheck-failed"),
    };
    json!({"roleAssignment":lease.role_assignment,"roleEpoch":lease.role_epoch.to_string(),
        "certificateBlock":lease.source_anchor,"windowConfirmed":window.ok(),"reason":reason})
}

fn certified_role_view(epoch: &CommonVssEpoch) -> Value {
    let mut role = epoch_view(epoch);
    role["certificateBlock"] = json!(epoch.authority_block());
    role
}

fn epoch_view(e: &CommonVssEpoch) -> Value {
    let keys: Vec<_> = e.keys.iter().map(|key|kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(key)).collect();
    let commitments: Vec<_> = e.keys.iter().map(kaspa_consensus_core::palw_fast_final600::permit::owner_key_commitment).collect();
    json!({"epoch":e.epoch_number.to_string(),"assignment":e.assignment,"authority":e.authority_id,
        "capacityPolicy":e.capacity_policy,"activatedAt":e.activated_at,"keyAcceptanceBlocks":e.key_blocks,
        "operationalKeyIds":keys,"operationalKeyCommitments":commitments})
}
fn resident_state(state: &PalwChainStateV2) -> io::Result<Value> {
    let current = CommonVssEpoch::from_state(state)?;
    let handover = match state.tb1_current_common_handover()? {
        None => None,
        Some(round) => {
            let h = state.tb1_common_handover(round)?.ok_or_else(||bad("selected ROLE handover is missing"))?;
            if h.round() != round { return Err(bad("selected ROLE round differs")); }
            let predecessor = CommonVssEpoch::for_role_round(state, h.source_round)?
                .ok_or_else(||bad("selected ROLE handover lost its predecessor"))?;
            let edge = predecessor.authority_id.map(|a|state.tb1_cohort_successor(a)).transpose()?.flatten();
            Some(json!({"round":round,"block":h.block,"parent":h.parent,"sourceRound":h.source_round,
                "assignment":h.assignment,"epoch":h.epoch_number.to_string(),"predecessor":epoch_view(&predecessor),
                "nativeSuccessorEdge":edge}))
        }
    };
    // The native getter itself bounds the active index before loading rows.
    // Closed history is addressed by exact lease ID; it is never silently truncated.
    let leases = state.fast_cycle_leases()?;
    bounded(leases.len(), "active leases exceed observation bound")?;
    Ok(json!({"currentRole":current.as_ref().map(epoch_view),"currentHandover":handover,
        "activeLeases":leases.iter().map(lease_view).collect::<Vec<_>>(),
        "activeLeasesComplete":true,"historicalLeasesEnumerated":false,"rowLimit":MAX_ROWS}))
}
fn global_offers(
    lease: Hash64, local: impl Iterator<Item = Hash64>, members: &[(Hash64, Hash64)],
) -> io::Result<Value> {
    bounded(members.len(), "global offers exceed observation bound")?;
    if !local.eq(members.iter().filter_map(|&(id, owner)| (owner == lease).then_some(id))) {
        return Err(bad("global and lease offer indexes disagree"));
    }
    Ok(Value::Array(members.iter().map(|(id, owner)| json!({"id":id,"lease":owner})).collect()))
}

fn cycle(state: &PalwChainStateV2, lease_id: Hash64, sequence: u64) -> io::Result<Option<Value>> {
    let Some(lease) = state.fast_cycle_lease(lease_id)? else { return Ok(None); };
    check_sequence(&lease, sequence)?;
    let offers = state.fast_cycle_collected_offers(lease_id, sequence)?;
    bounded(offers.len(), "collected offers exceed observation bound")?;
    let global = if lease.profile.max_jobs_per_cycle <= MAX_ROWS as u64 {
        let members = state.fast_cycle_profile_occupancy(&lease.profile, sequence, MAX_ROWS)?;
        Some(global_offers(lease_id, offers.iter().map(|row| row.id()), &members)?)
    } else {
        // Retain the old per-lease diagnostic when the full bound is too large.
        None
    };
    let queue = state.fast_cycle_queue(lease_id, sequence)?;
    if let Some(q) = &queue { bounded(q.inner_offer_ids.len(), "frozen offers exceed observation bound")?; }
    let cycle_id = cycle_id(lease_id, sequence);
    let preparation = state.fast_vss_cycle(cycle_id)?;
    let ready = state.fast_vss_ready(lease_id, sequence)?;
    let mut certificates = Vec::new();
    if let Some(row) = &preparation {
        if row.plan.lease != lease_id || row.plan.cycle_sequence != sequence { return Err(bad("cycle preparation crosses query scope")); }
        for round in row.round_refs(state)? {
            if let Some(c) = state.fast_vss_certificate(round.id())? {
                if c.cycle != cycle_id || c.round != round.id() { return Err(bad("cycle certificate crosses query scope")); }
                certificates.push(json!({"round":c.round,"purposeIndex":c.purpose,"close":c.close,"freeze":c.freeze,
                    "accepted":phase(&c.accepted),"parent":c.parent,"releaseRoot":c.release_root}));
            }
        }
    }
    let exec = state.fast_exec_close_for_cycle(cycle_id)?;
    let mut originals = Vec::new();
    if let Some(close) = &exec {
        if close.lease != lease_id || close.close.cycle != cycle_id { return Err(bad("EXEC close crosses query scope")); }
        bounded(close.close.rows.len(), "EXEC slots exceed observation bound")?;
        for (slot, row) in close.close.rows.iter().enumerate() {
            let original = state.qf1_original_for_slot(close.accepted.block, slot as u64)?;
            let claim = if let Some((claim, _)) = original {
                let offer = state.minimal_review_original_offer(claim)?.ok_or_else(||bad("minimal EXEC Original lost its accepted offer"))?;
                if offer.id() != row.offer || offer.offer.lease != lease_id || offer.offer.cycle_sequence != sequence {
                    return Err(bad("EXEC Original crosses exact offer, lease or sequence"));
                }
                Some(claim)
            } else { None };
            originals.push(json!({"slot":slot,"offer":row.offer,"claim":claim}));
        }
    }
    let preparation = preparation.as_ref().map(|r|json!({"version":r.plan.version,"initialized":phase(&r.initialized),
        "cuts":r.cuts.iter().map(|c|c.as_ref().map(phase)).collect::<Vec<_>>(),"reclaimedAt":r.reclaimed_at.as_ref().map(phase)}));
    let ready = ready.as_ref().map(|r|json!({"id":r.id(),"accepted":phase(&r.accepted),
        "rounds":r.rounds.iter().map(|q|json!({"round":q.round,"readyCut":q.ready_cut,
            "qualificationRoot":q.qual_root,"rosterRoot":q.roster_root,"dealerMask":q.dealer_mask})).collect::<Vec<_>>()}));
    let queue = queue.as_ref().map(|q|json!({"acceptedBlock":q.accepted_block,"sourceAnchor":q.source_anchor,
        "acceptedDaa":q.accepted_daa.to_string(),"acceptedBlue":q.accepted_blue.to_string(),
        "acceptedClockMs":q.accepted_clock_ms.to_string(),"registrationSet":q.registration_set,
        "fundingReservation":q.funding_reservation,"resourceEnvelope":q.resource_envelope,"offers":q.inner_offer_ids}));
    let exec = exec.as_ref().map(|e|json!({"accepted":point(&e.accepted),"round":e.close.round,"ready":e.ready,"freeze":e.freeze,
        "parent":e.close.parent,"clockMs":e.clock_ms.to_string(),"slots":originals}));
    // The signed public terms bind the original ROLE, anchor and both
    // round references. Their summary alone cannot reproduce the lease ID.
    let canonical = borsh::to_vec(&lease.lease)?;
    if canonical.len() != kaspa_consensus_core::palw_fast_final600::cycle::CycleLeaseV1::WIRE_BYTES {
        return Err(bad("unexpected canonical cycle lease length"));
    }
    let mut view = json!({"lease":lease_view(&lease),"canonicalLeaseHex":faster_hex::hex_string(&canonical),
        "sequence":sequence.to_string(),"cycle":cycle_id,
        "cycleStartMs":lease.profile.cycle_start(sequence).map_err(other)?.to_string(),
        "intakeCutMs":lease.lease.intake_cut(&lease.profile, sequence).map_err(other)?.to_string(),"queue":queue,
        "profileOffers":global,
        "offers":offers.iter().map(|r| accepted_offer_view(state, &lease, r)).collect::<io::Result<Vec<_>>>()?,"offersComplete":true,"preparation":preparation,
        "ready":ready,"certificates":certificates,"exec":exec,"rowLimit":MAX_ROWS,
        "reviewRandomnessLocation":"the exact Claim view contains independent post-Original G14 and GateC certificates"});
    // A later handover must not rebind the G1 measurement to a different role.
    if lease.lease.initial_resident() {
        if let Some(start) = state.tb1_common_direct_start()? {
            if start.assignment != lease.lease.role_assignment || start.block != lease.lease.source_anchor
                || state.tb1_common_initial_recovery()?.is_some() || state.tb1_initial_recovery()?.is_some()
            {
                return Err(bad("resident initial lease differs from selected direct start"));
            }
            view["directStartBlock"] = json!(start.block);
        } else if let Some(initial) = state.tb1_common_initial_recovery()? {
            if initial.terms.generation != 1 || initial.terms.assignment() != lease.lease.role_assignment {
                return Err(bad("resident initial lease differs from selected recovery"));
            }
            view["initialRecoveryBlock"] = json!(initial.block);
        }
    }
    if lease.lease.version == kaspa_consensus_core::palw_fast_final600::cycle::CycleLeaseV1::CERTIFIED_SUCCESSOR {
        view["certifiedSuccessorActive"] = json!(state.fast_job_authority_active(&lease.lease)?);
        if let Some(epoch) = CommonVssEpoch::from_state(state)? {
            view["currentRole"] = certified_role_view(&epoch);
        }
    }
    Ok(Some(view))
}

// Failure can retire an Original without a public window or a native Final.
// Surface the retained receipt even when work-facts admission never happened.
fn failure_view(
    row: &kaspa_consensus_core::palw_state_v2::minimal_review::FailedMinimalReviewV1,
) -> Value {
    use kaspa_consensus_core::palw_state_v2::minimal_review::MinimalFailureKindV1;
    let reason = match row.kind {
        MinimalFailureKindV1::UnapprovedDeadline => "unapproved-deadline",
        MinimalFailureKindV1::ObjectiveFalseCcu => "objective-false-ccu",
        MinimalFailureKindV1::SupplyNotEstablished => "supply-not-established",
    };
    json!({"id":row.id(),"claim":row.claim,"originalBlock":row.original_block,"offer":row.offer,
        "lease":row.lease,"closed":point(&row.closed),"closedMs":row.closed_ms.to_string(),
        "reason":reason,"evidence":row.evidence})
}

fn claim(state: &PalwChainStateV2, claim: Hash64) -> io::Result<Option<Value>> {
    let Some(offer) = state.minimal_review_original_offer(claim)? else { return Ok(None); };
    if offer.offer.version != 2 || offer.offer.review.is_none() { return Ok(None); }
    let lease = state.fast_cycle_lease(offer.offer.lease)?.ok_or_else(||bad("minimal Original lost its native lease"))?;
    check_sequence(&lease, offer.offer.cycle_sequence)?;
    let original = kaspa_consensus_core::palw_fast_worker_v1::minimal_review::original_observation(state, claim)?
        .ok_or_else(||bad("minimal Original lost its actual native source"))?;
    let reservation_id = match &offer.phase {
        JobPhaseV1::ExecBound { close,slot,reservation }
            if *close == original.execution_anchor() && *slot == original.exec_slot() && *reservation == original.reservation() => *reservation,
        _ => return Err(bad("minimal Original differs from its exact accepted EXEC slot reservation")),
    };
    let failure = state.minimal_failed_review(claim)?;
    if failure.as_ref().is_some_and(|f| f.claim != claim || f.lease != lease.id()
        || f.offer != offer.id() || f.original_block != original.original_block()) {
        return Err(bad("failed review differs from the retained Original"));
    }
    let work_fault = state.minimal_work_fault(claim)?.map(|fault| fault.id());
    let Some(set) = state.minimal_review_candidate_set(claim)? else {
        // Keep the V1 flag for absent admission data. A retained failure
        // separately distinguishes a closed Job from one still waiting.
        return Ok(Some(json!({"claim":claim,"offer":accepted_offer_view(state, &lease, &offer)?,"lease":lease_view(&lease),
            "original":{"block":original.original_block(),"work":original.work_key(),
                "executionAnchor":original.execution_anchor(),"execSlot":original.exec_slot().to_string(),
                "reservation":reservation_id,"openDaa":original.open_daa().to_string()},
            "failedReview":failure.as_ref().map(failure_view),"workFaultId":work_fault,
            "ownerWorkAdmissionPending":true,"candidateSet":null,"reviews":[],"dualApproval":null,
            "publicWindow":null,"nativeFinal":null,"actualIssuance":null,"retainedSourceConfirmation":null,
            "expiredUnissuedRight":null,"reason":if failure.is_some() { "native review failed before work-facts admission" }
                else { "native Original accepted; awaiting actual owner work-facts admission" }})));
    };
    set.validate()?;
    if set.source.claim != claim || set.source.original_block != original.original_block() || set.source.work_key != original.work_key()
        || set.source.profile != offer.offer.profile || set.source.profile != lease.profile.id() {
        return Err(bad("minimal Original crosses its fixed Claim/profile namespace"));
    }
    bounded(set.candidates.len(), "review candidate set exceeds observation bound")?;
    let mut reviews = Vec::new();
    for role in [ReviewRoleV1::G14, ReviewRoleV1::GateC] {
        let allocation = state.minimal_review_allocation(claim, role)?;
        if let Some(a) = &allocation {
            bounded(a.ordered_candidates.len(), "review order exceeds observation bound")?;
            if a.claim != claim || a.candidate_set != set.id() || a.role != role { return Err(bad("review allocation crosses fixed Claim scope")); }
            // Use the retained-allocation validator, not merely the current-row index.
            if state.minimal_review_allocation_by_id(a.id())?.as_ref() != Some(a) { return Err(bad("review allocation lost its retained owner")); }
        }
        let random = state.minimal_review_randomness(claim, role, set.id())?;
        let signed = state.minimal_review_signed_approval(claim, role)?.is_some();
        let selected_candidate = allocation.as_ref().and_then(|a|a.selected());
        let candidate = selected_candidate.map(|id|set.candidates.iter().find(|c|c.panel_id == id)
            .ok_or_else(||bad("allocated reviewer is absent from fixed candidate set"))).transpose()?;
        reviews.push(json!({"role":role,"randomness":random.as_ref().map(randomness),
            "allocation":allocation.as_ref().map(|a|json!({"id":a.id(),"accepted":point(&a.accepted),
                "candidateSet":a.candidate_set,"position":a.position,"selectedCandidate":a.selected(),
                "randomness":randomness(&a.randomness),"originalDeadlineMs":a.original_deadline_ms.to_string(),
                "originalDeadlineDaa":a.original_deadline_daa.to_string()})),
            "selectedReviewer":candidate.map(|c|json!({"candidate":c.id(),"panel":c.panel_id,
                "operator":c.operator_id,"controlGroup":c.control_group,
                "signingKeyId":kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(&c.signing_key)})),
            "acceptedReplayRowPresent":signed}));
    }
    // Only this existing getter proves both accepted native replays and their exact owners.
    let approved = state.verified_minimal_approval(claim)?;
    let approval = approved.as_ref().map(|a|a.receipt());
    let public = state.fast_public_window(claim)?;
    let finality = state.minimal_native_final_receipt(claim)?;
    let fees = state.minimal_review_fee_finalization(offer.id())?;
    let nominal = if approval.is_some() { state.minimal_review_nominal_reward(claim)? } else { None };
    let economics = match (&nominal, &fees) {
        (Some(n), Some(_)) => state.minimal_review_reward_quote(claim, n.reward)?,
        _ => None,
    };
    let award = state.moe3_minimal_review_award(claim)?;
    let confirmation = state.minimal_source_confirmation_observation(claim, MAX_CONFIRMATIONS)?;
    if award.is_some() != confirmation.is_some() { return Err(bad("minimal issuance and retained confirmation disagree")); }
    let expiry = state.qf1_expired_award(claim);
    if expiry.is_some_and(|(r,_,_)|r != reservation_id) { return Err(bad("expired award changes Original reservation")); }
    let reservation = state.bond_budget().and_then(|b|b.claim_row(&reservation_id));
    let own = state.minimal_confirmed_credit(claim)?;
    if own.as_ref().is_some_and(|r|r.receipt().original != claim || r.subject().work_key != set.source.work_key) {
        return Err(bad("certified Work belongs to another Original"));
    }
    let source = &set.source;
    Ok(Some(json!({"claim":claim,"offer":accepted_offer_view(state, &lease, &offer)?,"lease":lease_view(&lease),
        "ownerWorkAdmissionPending":false,"failedReview":failure.as_ref().map(failure_view),"workFaultId":work_fault,
        "original":{"block":source.original_block,"accepted":point(&source.accepted),"admission":source.original_admission,
            "executionAnchor":original.execution_anchor(),"execSlot":original.exec_slot().to_string(),"reservation":reservation_id,
            "work":source.work_key,"model":source.model,"registration":source.registration_id,"minerOperator":source.miner_operator,
            "executionContract":source.execution_contract,"fourRoots":source.four_roots,"resultCommitment":source.result_commitment,
            "ccu":source.work.ccu.to_string(),"jobMaximumCcu":source.work.job_max.to_string()},
        "candidateSet":{"id":set.id(),"frozenAt":point(&set.frozen_at),"policy":set.policy.id(),"count":set.candidates.len()},
        "reviews":reviews,"dualApproval":approval.map(|r|json!({"id":r.id(),"accepted":point(&r.accepted),
            "allocations":r.allocations,"approvalIds":r.approval_ids,"operators":r.operators,"work":r.work_key,"ccu":r.work.ccu.to_string()})),
        "publicWindow":public.as_ref().map(|w|->io::Result<Value>{Ok(json!({"id":w.id()?,"claim":w.claim,
            "originalBlock":w.original_block,"approval":w.approval,"supply":w.supply,"opened":point(&w.opened),
            "openedMs":w.opened_ms.to_string(),"closedMs":w.closed_ms.to_string(),"clockPolicy":w.clock_policy}))}).transpose()?,
        "court":state.fast_court_window(claim)?,"courtTerminal":state.fast_final_court_terminal(claim)?,
        "payloadPins":state.fast_payload_pins(claim)?,"payloadRelease":state.fast_final_payload_release(claim)?,
        "nativeFinal":finality.as_ref().map(|f|json!({"id":f.id(),"claim":f.claim(),"block":f.block(),
            "subject":f.subject(),"work":f.work(),"acceptedMs":f.accepted_ms().to_string()})),
        "feeFinalization":fees.as_ref().map(|f|json!({"id":f.id(),"offer":f.offer,"lease":f.lease,
            "point":point(&f.point),"cutoffDaa":f.cutoff_daa.to_string(),"paidServiceSompi":f.paid_service_sompi.to_string(),"paymentRoot":f.payment_root})),
        "nominalReward":nominal.as_ref().map(|n|json!({"reservedSompi":n.reserved.to_string(),"rewardSompi":n.reward.to_string(),"unconsumedSompi":n.unconsumed.to_string()})),
        "finalizedEconomics":economics,
        "actualIssuance":award.as_ref().map(|r|json!({"block":r.block,"source":r.source,"work":r.work,"reservation":r.reservation,"quote":r.quote})),
        "retainedSourceConfirmation":confirmation,
        "expiredUnissuedRight":expiry.map(|(r,d,a)|json!({"reservation":r,"expiryDaa":d.to_string(),"returnedRewardSompi":a.to_string(),"createsWorkConsumption":false})),
        "reservation":reservation.map(|r|json!({"open":r.open,"live":r.live,"inWindow":r.in_window,
            "reservedRewardSompi":r.reserved.reward_sompi.to_string(),"consumedRewardSompi":r.consumed.reward_sompi.to_string(),
            "reservedClaims":r.reserved.claims.to_string(),"consumedClaims":r.consumed.claims.to_string(),
            "consumedBlockUnits":r.consumed.block_units.to_string(),"consumedFinalWeight":r.consumed.final_weight.to_string(),
            "consumedRoundRights":r.consumed.round_rights.to_string()})),
        "ownCertification":own.as_ref().map(|proof|{let r=proof.receipt();json!({"original":r.original,
            "originalBlock":proof.original_block(),"acceptedBlock":proof.history_block(),"attempt":r.attempt,"selection":r.selection,
            "certificate":r.certificate,"executionAnchor":r.execution_anchor,"weightLittleEndianHex":faster_hex::hex_string(&r.weight_le)})}),
        "rowLimit":MAX_ROWS,"confirmationLimit":MAX_CONFIRMATIONS})))
}

pub(crate) fn import_epoch(native: &dyn ConsensusApi) -> io::Result<u64> {
    let (status, stable) = native.pruning_import_status().map_err(other)?;
    if !stable || status.active.is_some() || status.utxos_started || status.utxos_imported
        || !native.is_pruning_point_anticone_fully_synced() {
        return Err(pending("resident observation import owner is not stable"));
    }
    Ok(status.epoch)
}
pub(crate) fn check_point(expected: Hash64, actual: Hash64, before_epoch: u64, after_epoch: u64) -> io::Result<()> {
    if actual != expected || before_epoch != after_epoch { return Err(pending("resident observation selected point or import epoch advanced")); }
    Ok(())
}
// The legacy listing is also consumed by signers. Decimalize only the
// separate display projection, leaving its signed clock contract unchanged.
fn decimal_book_values(value: &mut Value) {
    match value {
        Value::Object(map) => map.values_mut().for_each(decimal_book_values),
        Value::Array(items) => items.iter_mut().for_each(decimal_book_values),
        Value::Number(n) => *value = Value::String(n.to_string()),
        _ => {}
    }
}

/// Only canonical prepared bytes are accepted. Epoch, clock, UTXOs, capacity
/// and the selected reservation set all come from the same native reader.
pub(crate) fn request(view: &str, key: &str) -> io::Result<(Query, Option<Box<JobOfferV1>>)> {
    if view != JOB_VIEW {
        return Ok((parse(view, key)?, None));
    }
    let (tip, offer) = crate::natural_target::parse_review_snapshot(key)?;
    offer.review.as_ref().ok_or_else(input)?.validate()?;
    Ok((Query::JobResources { tip, id: offer.id() }, Some(Box::new(offer))))
}

#[cfg(test)]
pub(crate) fn inspect(native: &dyn ConsensusApi, params: &Params, query: Query) -> io::Result<(u64, bool, Value)> {
    inspect_request(native, params, query, None)
}

pub(crate) fn inspect_request(native: &dyn ConsensusApi, params: &Params, query: Query,
    prepared: Option<&JobOfferV1>) -> io::Result<(u64, bool, Value)> {
    let job = matches!(query, Query::JobResources { .. });
    if job != prepared.is_some() || job && !params.palw_tb1_carriage.is_some_and(|r| r.reserved_control()) {
        return Err(bad("prepared resident Job requires reserved control carriage"));
    }
    if matches!(query, Query::Listing { .. } | Query::Order { .. } | Query::Settlement { .. })
        && params.palw_batch_auction.and_then(|p| params.palw_market_book_at(p.activation_daa)).and_then(|p| p.listing).is_none()
    {
        return Err(bad("listing view requires an adopted listing profile"));
    }
    if matches!(query, Query::Control { .. }) && params.palw_tb1_carriage.is_none() {
        return Err(bad("control history requires a carriage Genesis"));
    }
    let payment_read = matches!(query, Query::Reuse { .. } | Query::Income(_));
    let certified = matches!(query, Query::CertifiedLeaseSource { .. });
    let position = job || matches!(query, Query::InitialPosition { .. });
    if position && !params.palw_tb1_carriage.is_some_and(|r| r.per_edge()) {
        return Err(bad("initial position requires per-edge carriage"));
    }
    let initial = matches!(query, Query::InitialLeaseSource { .. }) || position;
    if initial && (!params.is_paid_devnet() && !params.uses_genesis_contract() || params.palw_resident_service_v3.is_none()) {
        return Err(bad("initial lease requires a pinned resident profile"));
    }
    if certified && (params.palw_certified_successor_v4.is_none()
        || (!params.is_paid_devnet() && params.mainnet_paid_tb1_profile().is_none())) {
        return Err(bad("certified lease source requires a pinned candidate profile"));
    }
    let paid_only = matches!(query, Query::Reuse { .. } | Query::LeaseSource { .. });
    if matches!(query, Query::Income(_)) && params.isolated_gc2_profile().and_then(kaspa_consensus_core::palw_state_v2::gc2_protocol_profile::MinimalContract::configured).is_none() {
        return Err(bad("no adopted resident service income profile on this network"));
    }
    if paid_only && !params.is_paid_devnet() {
        return Err(bad("resident funding view requires a genesis-pinned paid devnet"));
    }
    // A publication can replace virtual UTXOs while retaining the selected
    // tip. Do not combine an old input with change from a later generation.
    let generation = if payment_read || certified || initial || matches!(query, Query::PositionPublication { .. } | Query::OwnerBook { .. }) {
        Some(native.palw_producer_read_generation_v1().ok_or_else(||pending("missing virtual UTXO publication"))?)
    } else { None };
    let tip = query.tip();
    let epoch = import_epoch(native)?;
    if paid_only || payment_read || certified || initial {
        kaspa_consensus_core::palw_fast_worker_v1::current(native, tip, epoch)?;
    }
    check_point(tip, native.get_checked_sink_v1().map_err(other)?, epoch, epoch)?;
    let header = native.get_header(tip).map_err(other)?;
    if header.hash != tip || hash(&header) != tip { return Err(bad("resident observation header differs from actual selected block")); }
    if native.get_block_status(tip) != Some(BlockStatus::StatusUTXOValid) { return Err(pending("resident observation selected block is not natively accepted")); }
    if let Query::PositionPublication { wallet, .. } = query {
        // TIP alone requires no market scan. A wallet key reads the
        // selected reservation index, never an estimate from holder totals.
        let virtual_daa = native.get_virtual_daa_score();
        let mut account = None;
        if let Some((model, owner)) = wallet {
            let mut row = None;
            if params.palw_market_book_at(header.daa_score).is_some() {
                native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
                    let point = state.last_point().ok_or_else(|| pending("missing wallet state point"))?;
                    if row.is_some() || (point.block, point.daa_score, point.blue_score) != (tip, header.daa_score, header.blue_score) {
                        return Err(bad("wallet reservation point changed"));
                    }
                    let live = state.moe3_position_view(model, owner, owner, None)?;
                    let reserved = kaspa_consensus_core::palw_state_v2::moe3_order::batch::reserved_wallet_atoms(state, model, owner)
                        .map_err(|_| bad("invalid wallet reservation index"))?;
                    row = Some(json!({"root":live.root,"releasedAtoms":live.balance.to_string(),
                        "nextNonce":live.next_nonce.to_string(),"holderAtoms":live.market.holders.to_string(),
                        "openSellAtoms":reserved.to_string()}));
                    Ok(())
                })?;
                if row.is_none() { return Err(pending("wallet reservation index unavailable")); }
            }
            account = Some(json!({"model":model,"owner":owner,"selected":row}));
        }
        check_point(tip, native.get_checked_sink_v1().map_err(other)?, epoch, import_epoch(native)?)?;
        if native.palw_producer_read_generation_v1() != generation || virtual_daa < header.daa_score {
            return Err(pending("POSITION publication changed during read"));
        }
        let generation = generation.ok_or_else(|| pending("missing POSITION publication"))?;
        return Ok((header.daa_score, true, json!({
            "kind":query.kind(), "network":params.net.to_string(), "genesis":params.genesis.hash,
            "consensusParamsId":params.consensus_params_id(), "consensusScheduleId":params.consensus_schedule_id(),
            "selectedBlock":tip, "selectedDaa":header.daa_score.to_string(), "virtualDaa":virtual_daa.to_string(),
            "importEpoch":epoch.to_string(), "virtualGeneration":generation.to_string(), "wallet":account
        })));
    }
    if let Query::Capacity(q) | Query::RoundSupply(q, _) = query {
        if params.palw_market_book_at(header.daa_score).and_then(|p|p.listing).is_none() {
            return Err(pending("market not active at the selected point"));
        }
        let doc = if let Query::RoundSupply(_, round) = query {
            capacity::round_supply(native, params, header.daa_score, q, round)?
        } else {
            capacity::observe(native, params, header.daa_score, q)?
        };
        check_point(tip, native.get_checked_sink_v1().map_err(other)?, epoch, import_epoch(native)?)?;
        if serde_json::to_vec(&doc)?.len() > kaspa_rpc_core::market_capacity::MAX_BYTES {
            return Err(bad("oversized market capacity observation"));
        }
        return Ok((header.daa_score, true, doc));
    }
    if let Query::Settlement { order, previous, .. } = query {
        let doc = order::observe(native, params, header.daa_score, tip, order, previous)?;
        check_point(tip, native.get_checked_sink_v1().map_err(other)?, epoch, import_epoch(native)?)?;
        if serde_json::to_vec(&doc)?.len() > MAX_JSON_BYTES { return Err(bad("oversized market observation")); }
        return Ok((header.daa_score, true, doc));
    }
    if let Query::ActionSources { tip, accepting } = query {
        let hint = action::source_hint(native, params, tip, accepting, epoch)?;
        return Ok((header.daa_score, true, serde_json::to_value(hint)?));
    }
    if let Query::ProceedsOrigin(q) = query {
        return Ok((header.daa_score, true, proceeds::observe(native, params, q, epoch)?.encode()?));
    }
    if let Query::ProceedsPayment(q) = query {
        return Ok((header.daa_score, true, refund_payment::proceeds(native, params, q, epoch)?.encode()?));
    }
    if let Query::RefundExpiry(q) = query {
        return Ok((header.daa_score,true,refund_payment::expiry(native,params,q,epoch,false)?.encode()?));
    }
    if let Query::TradeOrigin(q) = query {
        return Ok((header.daa_score,true,trade_payment::observe(native,params,q,epoch)?.encode()?));
    }
    if let Query::TradePayment(q) = query {
        return Ok((header.daa_score,true,refund_payment::trade(native,params,q,epoch)?.named(true)?));
    }
    if let Query::TradePlacement(q) = query {
        return Ok((header.daa_score,true,refund_payment::expiry(native,params,q,epoch,true)?.named(true)?));
    }
    if let Query::RefundOrigin(q) = query {
        return Ok((header.daa_score,true,refund_payment::origin(native,params,q,epoch)?.encode()?));
    }
    if let Query::RefundPayment(q) = query {
        let page = refund_payment::observe(native, params, q, epoch)?;
        return Ok((header.daa_score, true, page.encode()?));
    }
    if let Query::Action(q) | Query::OrderedAction(q) | Query::TargetAction(q) | Query::RefundWriters(q) | Query::WindowWriters(q) | Query::OrderSteps(q) | Query::FundedRefund(q) = query {
        let refund = matches!(query, Query::TargetAction(_) | Query::RefundWriters(_) | Query::WindowWriters(_) | Query::OrderSteps(_) | Query::FundedRefund(_));
        let (snapshot, report) = action::observe(native, params, q, epoch, query.kind())?;
        let mut doc = json!({"kind":query.kind(),"key":q.encode()?,"observation":snapshot.encode()?,"assetEffect":report["assetEffect"]});
        if matches!(query, Query::OrderSteps(_)) {
            doc["orderSteps"] = report["orderSteps"].clone();
        }
        if refund {
            doc["fundedRefund"] = report["fundedRefund"].clone();
        }
        if matches!(query, Query::OrderedAction(_) | Query::TargetAction(_) | Query::RefundWriters(_) | Query::WindowWriters(_) | Query::OrderSteps(_) | Query::FundedRefund(_)) {
            doc["orderedWriters"] = report["nonceUse"]["orderedWriters"].clone();
        }
        return Ok((header.daa_score, true, doc));
    }
    if let Query::Payout(q) = query {
        let answer = payout::observe(native, params, header.daa_score, q)?;
        check_point(tip, native.get_checked_sink_v1().map_err(other)?, epoch, import_epoch(native)?)?;
        return Ok((header.daa_score, true, json!({"kind":query.kind(),"key":q.encode()?,"observation":answer.encode()?})));
    }
    if let Query::Control { child, .. } = query {
        let receipt = native.palw_tb1_selected_control(tip, child)?;
        check_point(tip, native.get_checked_sink_v1().map_err(other)?, epoch, import_epoch(native)?)?;
        let found = receipt.is_some();
        let value = json!({"version":1,"kind":CONTROL_VIEW,"genesis":params.genesis.hash,
            "selectedBlock":tip,"importEpoch":epoch.to_string(),"found":found,"readOnly":true,
            "accepting":child,"state":receipt});
        if value.to_string().len()>MAX_JSON_BYTES {return Err(bad("oversize TB1 receipt"));}
        return Ok((header.daa_score, found, value));
    }
    // Complete historical reads outside the selected-state callback.
    let mut reuse = match query {
        Query::Income(q) => {
            service_income::activation(params, header.daa_score)?;
            Some(reuse::observe(native, params, tip, q.claim, Some(q.recipient), q.successor, true)?)
        }
        Query::Reuse { claim, recipient, successor, .. } =>
            Some(reuse::observe(native, params, tip, claim, recipient, successor, false)?),
        _ => None,
    };
    let mut result = None;
    let certified_child = (certified || position).then(|| native.palw_tb1_candidate_clock(tip)).transpose()?;
    let mut certified_edge = None;
    let mut direct_origin = None;
    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
        if result.is_some() { return Err(bad("resident observation callback repeated")); }
        let p = state.last_point().ok_or_else(||bad("resident observation native point is missing"))?;
        if (p.block,p.daa_score,p.blue_score) != (tip,header.daa_score,header.blue_score) { return Err(bad("resident observation state/header owner differs")); }
        if let Query::OwnerBook { model, owner, .. } = query {
            let generation = generation.ok_or_else(||pending("missing book publication"))?;
            let mut market = Value::Null;
            let mut orders = Value::Null;
            let mut status = "inactive";
            if let Some(book) = params.palw_market_book_at(p.daa_score).filter(|p| p.listing.is_some()) {
                let profile = params.isolated_gc2_profile_at(p.daa_score).ok_or_else(||bad("missing market GC2 profile"))?;
                state.check_gc2_protocol_profile(Some(profile))?;
                if state.gc2_consensus_fault_receipt(profile.id())?.is_some() {
                    status = "safetyStop";
                } else {
                    let listing = state.selected_listing(params, model).map_err(|_| bad("selected owner listing unavailable"))?;
                    match listing.market["phase"].as_str() {
                        Some("retired") => status = "retired",
                        Some("not-listed") => status = "not-listed",
                        _ => {
                            status = "provisional";
                            if listing.market["phase"] == "continuous" {
                                orders = json!(state.continuous_owner_orders(book, model, owner)
                                    .map_err(|_|bad("selected owner reservations disagree"))?);
                            }
                            market = listing.market;
                            market["maxTick"] = json!(book.max_tick.to_string());
                            market["maxLots"] = json!(book.max_lots.to_string());
                            market["maxOrders"] = json!(book.max_orders.to_string());
                            decimal_book_values(&mut market);
                        }
                    }
                }
            }
            let value = json!({"kind":query.kind(),"network":params.net.to_string(),"genesis":params.genesis.hash,
                "consensusParamsId":params.consensus_params_id(),"consensusScheduleId":params.consensus_schedule_id(),
                "selectedBlock":tip,"selectedRoot":state.state_root(),"selectedDaa":p.daa_score.to_string(),
                "importEpoch":epoch.to_string(),"virtualGeneration":generation.to_string(),"model":model,"owner":owner,
                "status":status,"market":market,"continuousOrders":orders,"orderAuthorized":false,"externalWithdrawalAuthorized":false});
            if serde_json::to_vec(&value)?.len() > MAX_JSON_BYTES { return Err(bad("owner book exceeds JSON limit")); }
            result = Some((p.daa_score, true, value));
            return Ok(());
        }
        if matches!(query, Query::Listing { .. } | Query::Order { .. }) {
            if params.palw_market_book_at(p.daa_score).and_then(|book| book.listing).is_none() {
                return Err(pending("listing inactive at the selected point"));
            }
            let profile = params.isolated_gc2_profile_at(p.daa_score).ok_or_else(||bad("missing market GC2 profile"))?;
            state.check_gc2_protocol_profile(Some(profile))?;
            if state.gc2_consensus_fault_receipt(profile.id())?.is_some() {
                return Err(bad("GC2 SafetyFault prevents a market quote"));
            }
        }
        if let Query::Listing { model, .. } = query {
            let quote = state.selected_listing(params, model).map_err(|_| bad("selected listing is unavailable"))?;
            let found = quote.market["phase"] != "not-listed";
            let value = serde_json::to_value(quote)?;
            if serde_json::to_vec(&value)?.len() > MAX_JSON_BYTES {
                return Err(bad("market aggregate exceeds bounded JSON extent"));
            }
            result = Some((p.daa_score, found, value));
            return Ok(());
        }
        if let Query::Stop { model, cause, deadline, fee, .. } = query {
            use kaspa_consensus_core::palw_tb1::mad2_admission::control::stop_review::Review;
            let review = Review::read(state, params, model, cause, deadline, fee);
            result = Some((p.daa_score, review.is_some(), json!({
                "kind":query.kind(), "selectedBlock":tip, "genesis":params.genesis.hash, "fee":fee,
                "review":review.map(|r| r.view())
            })));
            return Ok(());
        }
        let native_activation = state.gc2_minimal_contract()?;
        let configured_activation = params.isolated_gc2_profile().and_then(kaspa_consensus_core::palw_state_v2::gc2_protocol_profile::MinimalContract::configured);
        if native_activation.as_ref().is_some_and(|a| Some(*a) != configured_activation
            || params.palw_fast_final600 != Some(a.profile) || params.palw_exec_schedule != Some(a.schedule)) {
            return Err(bad("retained minimal activation differs from actual node configuration"));
        }
        let elapsed = state.selected_rate_clock_ms()?;
        let absolute_clock = match (params.palw_exec_schedule,elapsed) {
            (Some(s),Some(e)) => match s.rate_clock {
                NativeRateClockPolicy::SelectedPrefixMonotonicV2 {origin_ms} => Some(origin_ms.checked_add(e).ok_or_else(||bad("native clock overflow"))?),
                _ => return Err(bad("resident cursor has no selected-prefix clock policy")),
            },
            (None,Some(_)) => return Err(bad("resident cursor has no adopted schedule")),
            (_,None) => None,
        };
        let body = match query {
            Query::JobResources { id, .. } => {
                let offer = prepared.ok_or_else(input)?;
                let profile = params.isolated_gc2_profile_at(p.daa_score).ok_or_else(||pending("inactive GC2"))?;
                let (blue, daa) = certified_child.ok_or_else(||pending("missing selected candidate clock"))?;
                let review = offer.review.as_ref().ok_or_else(input)?;
                if offer.source_anchor != tip || offer.id() != id || review.snapshot_parent != tip
                    || native_activation.is_none() || absolute_clock.is_none()
                    || state.gc2_consensus_fault_receipt(profile.id())?.is_some()
                {
                    return Err(bad("Job resources require the active healthy selected parent"));
                }
                state.check_gc2_configured_state(params)?;
                // Selected obligations only. The holder keeps its own pending
                // prefix under exclusion and must price it again before signing.
                let q = state.check_fast_job_resources_v1(params, native, blue, daa, offer, &[])?;
                if q.parent != tip || q.state_root != state.state_root() || q.offer != id
                    || q.proposed.as_slice() != [id] || q.candidate_blue != blue || q.candidate_daa != daa
                {
                    return Err(bad("inconsistent selected Job projection"));
                }
                Some(json!({
                    "offer":q.offer, "profile":offer.profile, "lease":q.lease, "sequence":q.sequence,
                    "model":q.model, "candidateSnapshot":review.candidate_snapshot,
                    "blue":blue, "daa":daa, "deadlineMs":review.original_deadline_ms,
                    "deadlineDaa":review.original_deadline_daa, "rewardSompi":q.reward_sompi,
                    "liabilitySompi":q.liability_sompi.to_string(), "bond":q.bond.0,
                    "originalInput":offer.original_fee.input, "reviewInput":review.fee_input,
                    "originalCap":offer.original_fee.maximum_fee, "reviewCap":review.fee_maximum_sompi,
                    "controlSlots":q.control_slots, "carrier":q.carrier.0, "selectedTb1":q.selected_tb1.0,
                    "leaseBytes":q.initial_lease_bytes, "reviewBytes":q.initial_review_bytes,
                    "courtService":[q.court_service.compute_mass,q.court_service.transient_mass,q.court_service.verification_units],
                    "winnerMaterialBytes":q.winner_material_bytes, "pendingIncluded":false,
                    "admissionProven":false, "fundsReserved":false, "signed":false
                }))
            }
            Query::InitialPosition { starting, .. } => {
                let profile = params.isolated_gc2_profile_at(p.daa_score).ok_or_else(||pending("inactive GC2"))?;
                if native_activation.is_none() || state.gc2_consensus_fault_receipt(profile.id())?.is_some() {
                    return Err(pending("initial capacity requires active Minimal and a healthy selected branch"));
                }
                state.check_gc2_configured_state(params)?;
                let clock = certified_child.ok_or_else(||pending("missing selected candidate clock"))?;
                let quote = kaspa_consensus_core::palw_tb1::carriage_block::budget::initial::quote(
                    params, state, native, clock, starting,
                )?;
                Some(serde_json::to_value(quote)?)
            }
            Query::Control { .. } => return Err(bad("unexpected nested TB1 control read")),
            Query::OwnerBook { .. } | Query::PositionPublication { .. } | Query::Capacity(_) | Query::RoundSupply(..) | Query::Action(_) | Query::OrderedAction(_) | Query::TargetAction(_) | Query::ProceedsOrigin(_) | Query::ProceedsPayment(_) | Query::RefundWriters(_) | Query::WindowWriters(_) | Query::OrderSteps(_) | Query::RefundExpiry(_) | Query::TradeOrigin(_) | Query::TradePayment(_) | Query::TradePlacement(_) | Query::RefundOrigin(_) | Query::RefundPayment(_) | Query::FundedRefund(_) | Query::ActionSources { .. } | Query::Payout(_) | Query::Settlement { .. } | Query::Listing { .. } | Query::Stop { .. } => return Err(bad("unexpected query in resident view")),
            Query::Order { order, .. } => {
                let profile = params.palw_market_book_at(p.daa_score)
                    .ok_or_else(||pending("continuous market is not active at the selected point"))?;
                let cursor = elapsed.ok_or_else(||pending("selected market has no authenticated carrier cursor"))?;
                state.continuous_order_snapshot(profile, order, cursor)
                    .map_err(|_|bad("selected continuous order or market clock is inconsistent"))?
            }
            Query::State { .. } => {
                let mut view = resident_state(state)?;
                if let Some(rows) = params.palw_genesis_work_v1.as_ref().filter(|_|params.resident_service_v3_active_at(p.daa_score)) {
                    bounded(rows.len(), "genesis work exceeds observation bound")?;
                    let mut terms = Vec::with_capacity(rows.len());
                    for row in rows.iter() {
                        let m = &row.model;
                        if state.genesis_work(m.model)?.as_ref() != Some(row) {
                            return Err(bad("selected genesis work differs from node inventory"));
                        }
                        // These are references to pinned terms. Registration checks
                        // binding, pauses and funding again at actual acceptance.
                        terms.push(json!({"model":m.model, "artifact":m.artifact, "descriptor":m.descriptor,
                            "acceptedModel":row.id(), "registration":row.registration, "containerRoot":row.container_root,
                            "activationDaa":row.activation_daa.to_string()}));
                    }
                    view["genesisWork"] = Value::Array(terms);
                }
                Some(view)
            },
            Query::CertifiedLeaseSource { anchor, .. } => {
                if native_activation.is_none() || !params.certified_successor_v4_active_at(p.daa_score) {
                    return Err(pending("certified successor lease fence is inactive"));
                }
                let (blue, daa) = certified_child.ok_or_else(||pending("missing certified candidate clock"))?;
                if blue <= p.blue_score || daa < p.daa_score {
                    return Err(pending("candidate clock does not follow selected certificate view"));
                }
                let profile = params.palw_fast_final600_at(daa).ok_or_else(||pending("inactive candidate cycle profile"))?;
                let projected = kaspa_consensus_core::palw_state_v2::fast_jobs::inclusion_clock(params, native, state, &profile)?;
                let active = CommonVssEpoch::from_state(state)?.ok_or_else(||pending("missing active ROLE"))?;
                let authority = active.authority_id.ok_or_else(||pending("active ROLE not certified"))?;
                let (edge, generation, relation) = if active.authority_block() == Some(anchor) {
                    ([active.assignment, authority, anchor], active.epoch_number, "current")
                } else {
                    let next = kaspa_consensus_core::palw_fast_final600::cycle::certified::pending_at(params, state, blue, daa)?
                        .filter(|role| role.certificate == anchor)
                        .ok_or_else(||bad("no matching incoming ROLE certificate with a remaining handover window"))?;
                    ([next.assignment, next.authority, next.certificate], next.generation, "incoming")
                };
                if edge.contains(&Hash64::default()) || state.tb1_cohort_authority(edge[0])? != Some(edge[1]) {
                    return Err(bad("certified ROLE authority differs from its selected assignment"));
                }
                certified_edge = Some((edge, generation));
                let leases = state.fast_cycle_leases()?;
                let canonical = canonical_leases(leases.iter().map(|row| &row.lease))?;
                Some(json!({"leaseVersion":4, "certificateBlock":anchor, "assignment":edge[0], "authority":edge[1],
                    "candidateBlue":blue.to_string(), "candidateDaa":daa.to_string(), "candidateClockMs":projected.0.to_string(),
                    "certificateRelation":relation, "currentRole":certified_role_view(&active),
                    "canonicalActiveLeases":canonical, "activeLeaseCount":leases.len(), "activeLeasesComplete":true,
                    "jobIntakeAuthorized":false}))
            }
            Query::LeaseSource { .. } | Query::InitialLeaseSource { .. }
                if params.palw_tb1_direct.is_some() && (initial || state.tb1_current_common_handover()?.is_none()) => {
                if native_activation.is_none() || !params.admits_new_cycle_version(CycleLeaseV1::RESIDENT, p.daa_score)
                    || state.tb1_current_common_handover()?.is_some()
                {
                    return Err(pending("direct resident role unavailable at this point"));
                }
                state.check_gc2_configured_state(params)?;
                let profile = params.isolated_gc2_profile_at(p.daa_score).ok_or_else(||pending("inactive direct service profile"))?;
                if state.gc2_consensus_fault_receipt(profile.id())?.is_some() {
                    return Err(bad("GC2 SafetyFault prevents initial preparation"));
                }
                let active = CommonVssEpoch::from_state(state)?.ok_or_else(||pending("direct start has not been accepted"))?;
                let anchor = kaspa_consensus_core::palw_tb1::publication::initial::source_block(state, params, &active)?;
                let role = epoch_view(&active);
                direct_origin = Some((anchor, role.clone()));
                Some(json!({"currentRole":role, "directStartBlock":anchor,
                            "leaseVersion":CycleLeaseV1::RESIDENT, "jobIntakeAuthorized":false}))
            }
            Query::LeaseSource { .. } | Query::InitialLeaseSource { .. } => {
                if native_activation.is_none() || params.palw_fast_final600_at(p.daa_score).and_then(|f| f.review).is_none() {
                    return Err(pending("lease source requires active native Minimal adoption"));
                }
                let source = kaspa_consensus_core::palw_fast_worker_v1::lease_source::read(native, params, state, tip)?;
                let owners = source.owners.each_ref().map(|k| kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(k));
                let mut view = json!({
                    "currentRole": epoch_view(&source.epoch),
                    "ownerKeyIds": owners,
                    "profileId": source.profile.id(),
                    "profile": serde_json::to_value(source.profile)?,
                    "source": source.facts,
                    "inclusionClockMs": source.clock.0.to_string(),
                });
                if initial {
                    // This is an unsigned source for a new V3 lease. It gives
                    // neither permission to sign nor an accepted Job or Ready.
                    if !params.admits_new_cycle_version(CycleLeaseV1::RESIDENT, p.daa_score)
                        || state.tb1_current_common_handover()?.is_some()
                        || source.epoch.epoch_number != 1 || source.epoch.capacity_policy.is_none()
                        || p.daa_score >= source.facts.original_service_until_exclusive_daa
                    {
                        return Err(pending("initial resident role unavailable at this point"));
                    }
                    state.check_gc2_configured_state(params)?;
                    let profile = params.isolated_gc2_profile_at(p.daa_score).ok_or_else(||pending("inactive initial GC2 profile"))?;
                    if state.gc2_consensus_fault_receipt(profile.id())?.is_some() {
                        return Err(bad("GC2 SafetyFault prevents initial preparation"));
                    }
                    let block = kaspa_consensus_core::palw_tb1::publication::initial::source_block(state, params, &source.epoch)?;
                    view["initialRecoveryBlock"] = json!(block);
                    view["leaseVersion"] = json!(CycleLeaseV1::RESIDENT);
                }
                Some(view)
            }
            Query::Cycle { lease,sequence,.. } => cycle(state,lease,sequence)?,
            Query::Claim { claim:id,.. } => {
                let mut row = claim(state,id)?;
                if params.palw_tb1_carriage.is_some_and(|rules| rules.per_edge())
                    && let Some(view) = row.as_mut()
                {
                    let offer = state.minimal_review_original_offer(id)?.ok_or_else(||bad("missing W12 Original offer"))?;
                    view["originalPayment"] = match offer.original_fee_paid {
                        None => Value::Null,
                        Some(tx) => {
                            if !state.fast_job_original_payment_matches(offer.id(), id)? {
                                return Err(bad("W12 Original payment differs from selected Claim"));
                            }
                            let receipt = state.fast_job_original_payment(tx)?.ok_or_else(||bad("missing W12 paid receipt"))?;
                            json!({"claim":id, "offer":offer.id(), "transaction":tx,
                                "transactionHash":receipt.transaction_hash(), "source":point(receipt.source()),
                                "accepted":point(&receipt.accepted), "acceptedClockMs":receipt.accepted_clock_ms.to_string(),
                                "feeSompi":receipt.fee_sompi().to_string(), "maximumFeeSompi":offer.offer.original_fee.maximum_fee.to_string()})
                        }
                    };
                }
                row
            },
            Query::Income(_) | Query::Reuse { .. } => {
                if matches!(query, Query::Income(_)) {
                    state.check_gc2_configured_state(params)?;
                    let profile = params.isolated_gc2_profile_at(p.daa_score).ok_or_else(||bad("missing service profile"))?;
                    if state.gc2_consensus_fault_receipt(profile.id())?.is_some() {
                        return Err(bad("GC2 SafetyFault prevents an income observation"));
                    }
                }
                let (root, observation) = reuse.take().ok_or_else(||bad("missing payment observation"))?;
                if native_activation.is_none() || root != state.state_root() {
                    return Err(pending("payment owner or active profile changed"));
                }
                observation
            }
        };
        let found = body.is_some();
        let mut value = json!({"version":1,"kind":query.kind(),"selectedBlock":tip,"selectedDaa":p.daa_score.to_string(),
            "selectedBlue":p.blue_score.to_string(),"nativePostStateRoot":state.state_root(),
            "acceptedTimestampMs":header.timestamp.to_string(),"importEpoch":epoch.to_string(),
            "genesis":params.genesis.hash,"consensusParamsId":params.consensus_params_id(),"consensusScheduleId":params.consensus_schedule_id(),
            "configuredMinimalActivation":configured_activation.map(|a|a.id()).transpose()?,
            "nativeMinimalActivation":native_activation.map(|a|a.id()).transpose()?,
            "rateClockElapsedMs":elapsed.map(|n|n.to_string()),"rateClockAbsoluteMs":absolute_clock.map(|n|n.to_string()),
            "found":found,"state":body,"reason":if found {None}else{Some("subject has no native receipt at this checked selected post-state")},
            "readOnly":true});
        if certified || position {
            value["virtualGeneration"] = json!(generation.ok_or_else(||pending("missing certified snapshot generation"))?.to_string());
        }
        if let Query::Income(q) = query {
            value["version"] = json!(2);
            value["spendingAuthorized"] = json!(false);
            value["virtualGeneration"] = json!(generation.ok_or_else(||pending("missing payment generation"))?.to_string());
            if found {
                service_income::checked_reply(params, p.daa_score, q, &serde_json::to_string(&value)?)?;
            }
        }
        if let Query::Order { order, .. } = query {
            value["orderId"] = json!(order);
            if !found {
                value["reason"] = json!("no visible continuous order at this selected point");
            }
        }
        if serde_json::to_vec(&value)?.len() > MAX_JSON_BYTES { return Err(bad("resident observation exceeds bounded JSON extent")); }
        result = Some((p.daa_score,found,value));
        Ok(())
    })?;
    if let Some((anchor, selected_role)) = direct_origin {
        // Preserve the consensus sequence at the selected start child even
        // if the first poll is late, the node restarted, or the tip moved.
        if anchor != tip && !native.palw_gc2_checked_ancestor_v1(anchor, tip)? {
            return Err(bad("initial direct start is outside the selected branch"));
        }
        let mut source = None;
        native.palw_tb1_read_schedule_state(tip, anchor, &mut |state| {
            if source.is_some() { return Err(bad("direct source callback repeated")); }
            let row = kaspa_consensus_core::palw_fast_worker_v1::lease_source::read(native, params, state, anchor)?;
            if !row.epoch.direct_initial() || epoch_view(&row.epoch) != selected_role
                || !params.admits_new_cycle_version(CycleLeaseV1::RESIDENT, row.facts.source_daa_score)
            {
                return Err(bad("direct source differs from the selected duty"));
            }
            source = Some(row);
            Ok(())
        })?;
        let row = source.ok_or_else(||pending("historical direct start unavailable"))?;
        let (_, _, view) = result.as_mut().ok_or_else(||pending("missing selected direct service"))?;
        let state = &mut view["state"];
        state["source"] = serde_json::to_value(row.facts)?;
        state["profile"] = serde_json::to_value(row.profile)?;
        state["profileId"] = json!(row.profile.id());
        state["inclusionClockMs"] = json!(row.clock.0.to_string());
        state["ownerKeyIds"] = json!(row.owners.each_ref().map(|k| kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(k)));
        if serde_json::to_vec(&view)?.len() > MAX_JSON_BYTES { return Err(bad("oversized direct source preview")); }
    }
    if let Query::CertifiedLeaseSource { anchor, .. } = query {
        // Never let the caller choose an arbitrary historical state. Only
        // the exact certificate selected above may be reopened here.
        let (edge, generation) = certified_edge.ok_or_else(||pending("missing selected certificate edge"))?;
        if tip != anchor && !native.palw_gc2_checked_ancestor_v1(anchor, tip)? {
            return Err(bad("certificate is outside the selected branch"));
        }
        let mut source = None;
        native.palw_tb1_read_schedule_state(tip, anchor, &mut |state| {
            if source.is_some() { return Err(bad("certified source callback repeated")); }
            let point = state.last_point().ok_or_else(||pending("missing certificate point"))?;
            if point.block != anchor || !params.certified_successor_v4_active_at(point.daa_score) {
                return Err(bad("invalid certificate source or inactive fence"));
            }
            let row = kaspa_consensus_core::palw_fast_worker_v1::lease_source::read_certified(native, params, state, anchor)?;
            if edge != [row.assignment, row.authority, row.facts.source_anchor] || generation != row.facts.role_epoch {
                return Err(bad("certificate opening differs from the selected edge"));
            }
            source = Some(row);
            Ok(())
        })?;
        let row = source.ok_or_else(||pending("missing historical successor certificate"))?;
        let (_, _, view) = result.as_mut().ok_or_else(||pending("missing selected successor"))?;
        let state = &mut view["state"];
        state["certifiedStartFloor"] = json!(row.start_floor.to_string());
        state["canonicalCertificateLeases"] = canonical_leases(row.certificate_leases.iter())?;
        state["certificateLeaseCount"] = json!(row.certificate_leases.len());
        state["certificateLeasesComplete"] = json!(true);
        state["source"] = serde_json::to_value(row.facts)?;
        state["profile"] = serde_json::to_value(row.profile)?;
        state["profileId"] = json!(row.profile.id());
        state["inclusionClockMs"] = json!(row.clock.0.to_string());
        state["ownerKeyIds"] = json!(row.owners.each_ref().map(|k| kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(k)));
        state["operationalKeyIds"] = json!(row.keys.each_ref().map(|k| kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(k)));
        if serde_json::to_vec(&view)?.len() > MAX_JSON_BYTES { return Err(bad("oversized certified source preview")); }
    }
    check_point(tip, native.get_checked_sink_v1().map_err(other)?, epoch, import_epoch(native)?)?;
    if paid_only || payment_read || certified || initial {
        kaspa_consensus_core::palw_fast_worker_v1::current(native, tip, epoch)?;
    }
    if let Some(clock) = certified_child
        && native.palw_tb1_candidate_clock(tip)? != clock
    {
        return Err(pending("candidate clock changed during resident preview"));
    }
    if generation.is_some() && native.palw_producer_read_generation_v1() != generation {
        return Err(pending("virtual UTXO publication changed during resident observation"));
    }
    result.ok_or_else(||pending("resident observation native callback unavailable"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retained_failure_keeps_its_claim_cause_and_closing_point() {
        use kaspa_consensus_core::palw_state_v2::minimal_review::{FailedMinimalReviewV1, MinimalFailureKindV1 as Cause};
        for (kind, reason, evidence) in [
            (Cause::UnapprovedDeadline, "unapproved-deadline", None),
            (Cause::ObjectiveFalseCcu, "objective-false-ccu", Some(h(8))),
            (Cause::SupplyNotEstablished, "supply-not-established", None),
        ] {
            let row = FailedMinimalReviewV1 {
                version: 2, lease: h(1), claim: h(2), original_block: h(3), offer: h(4), snapshot: h(5),
                original_admission: None, closed: PalwBlockContextV2 { block:h(6), daa_score:70, blue_score:80, subsidy:0 },
                closed_ms: 90, kind, evidence, pins: Default::default(),
            };
            assert_eq!(failure_view(&row), json!({"id":row.id(),"claim":h(2),"originalBlock":h(3),
                "offer":h(4),"lease":h(1),"closed":{"block":h(6),"daa":"70","blue":"80"},
                "closedMs":"90","reason":reason,"evidence":evidence}));
        }
    }
    #[test]
    fn historical_intake_uses_the_accepted_lease_and_reports_recheck_failure_separately() {
        let mut lease: CycleLeaseV1 = borsh::from_slice(&vec![0u8; CycleLeaseV1::WIRE_BYTES]).unwrap();
        lease.version = CycleLeaseV1::CERTIFIED_SUCCESSOR;
        lease.role_epoch = 3;
        lease.role_assignment = h(7);
        lease.source_anchor = h(8);
        let retained = intake_receipt(&lease, Ok(true));
        assert_eq!(retained["roleEpoch"], "3");
        assert_eq!(retained["roleAssignment"], json!(h(7)));
        assert_eq!(retained["certificateBlock"], json!(h(8)));
        assert_eq!(retained["windowConfirmed"], true);
        assert!(retained.get("jobIntakeAuthorized").is_none());
        assert_eq!(intake_receipt(&lease, Ok(false))["windowConfirmed"], false);
        let missing = intake_receipt(&lease, Err(pending("history unavailable")));
        assert!(missing["windowConfirmed"].is_null());
        assert_eq!(missing["reason"], "original-window-recheck-failed");
    }

    #[test]
    fn owner_book_has_a_separate_bounded_subject_and_decimal_quotes() {
        use kaspa_rpc_core::market_position::{BOOK_VIEW, PUBLICATION_VIEW};
        let key = format!("{}/{}/{}",h(1),h(2),h(3));
        let q = parse(BOOK_VIEW,&key).unwrap();
        assert_eq!(q, Query::OwnerBook {tip:h(1),model:h(2),owner:h(3)});
        assert_eq!((q.tip(),q.kind()),(h(1),BOOK_VIEW));
        assert_ne!(q,parse(PUBLICATION_VIEW,&key).unwrap());
        for bad in [h(1).to_string(),format!("{key}/"),format!("{}/{}/{}",h(1),h(2),Hash64::default())] {
            assert!(parse(BOOK_VIEW,&bad).is_err());
        }
        let mut v = json!({"levels":[{"buy":true,"lots":u64::MAX}],"indication":null});
        decimal_book_values(&mut v);
        assert_eq!(v["levels"][0]["lots"], u64::MAX.to_string());
        assert_eq!(v["levels"][0]["buy"],true);
        assert!(v["indication"].is_null());
    }

    #[test]
    fn round_supply_requires_one_canonical_claim_and_round_without_changing_v1_keys() {
        use kaspa_rpc_core::market_capacity::{Query as Market, VIEW};
        let market = Market { tip: h(1), claim: Some(h(2)) };
        let key = market.encode();
        assert_eq!(parse(VIEW, &key).unwrap(), Query::Capacity(market));
        assert_eq!(parse(VIEW, &format!("{key}/round/42")).unwrap(), Query::RoundSupply(market, 42));
        assert!(parse(VIEW, &format!("{}/round/42", h(1))).is_err());
        for invalid in ["", "01", "+1", "-1", "3/4", "18446744073709551616"] {
            assert!(parse(VIEW, &format!("{key}/round/{invalid}")).is_err());
        }
    }

    #[test]
    fn certified_snapshots_are_bounded_without_truncation() {
        let bytes = vec![0u8; CycleLeaseV1::WIRE_BYTES];
        let row: CycleLeaseV1 = borsh::from_slice(&bytes).unwrap();
        assert_eq!(canonical_leases([&row].into_iter()).unwrap(), json!([faster_hex::hex_string(&bytes)]));
        assert_eq!(canonical_leases(std::iter::empty()).unwrap(), json!([]));
        assert_eq!(canonical_leases([&row; MAX_ROWS].into_iter()).unwrap().as_array().unwrap().len(), MAX_ROWS);
        assert!(canonical_leases([&row; MAX_ROWS + 1].into_iter()).is_err());
    }

    #[test]
    fn dag_global_offers_bind_the_exact_local_subset() {
        let members = [(h(1), h(10)), (h(2), h(20)), (h(3), h(10))];
        let result = global_offers(h(10), [h(1), h(3)].into_iter(), &members).unwrap();
        assert_eq!(result[1], json!({"id":h(2),"lease":h(20)}));
        assert!(global_offers(h(10), [h(1)].into_iter(), &members).is_err());
        assert!(global_offers(h(10), [h(3), h(1)].into_iter(), &members).is_err());
        assert!(global_offers(h(20), [h(1)].into_iter(), &members).is_err());
        assert!(global_offers(h(30), std::iter::empty(), &members).is_ok());
        assert!(global_offers(h(30), std::iter::empty(), &[(h(1), h(10)); MAX_ROWS + 1]).is_err());
    }

    fn h(n:u64)->Hash64 { Hash64::from_u64_word(n) }

    #[test]
    fn ordered_action_uses_the_same_public_query_and_checkpoint_gate() {
        let request = payment::Request{tip:h(10),start:h(2),transaction:h(4)};
        let key = request.encode().unwrap();
        let expiry=parse(origin::EXPIRY_VIEW,&key).unwrap();
        assert_eq!(expiry,Query::RefundExpiry(request));
        assert_eq!((expiry.tip(),expiry.kind(),expiry.requires_checkpoint()),(h(10),origin::EXPIRY_VIEW,true));
        let query=parse(trade::VIEW,&key).unwrap();
        assert_eq!(query,Query::TradeOrigin(request));
        assert_eq!((query.tip(),query.kind(),query.requires_checkpoint()),(h(10),trade::VIEW,true));
        let query=parse(trade::PAYMENT,&key).unwrap();
        assert_eq!(query,Query::TradePayment(request));
        assert_eq!((query.tip(),query.kind(),query.requires_checkpoint()),(h(10),trade::PAYMENT,true));
        let query=parse(trade::PLACEMENT,&key).unwrap();
        assert_eq!(query,Query::TradePlacement(request));
        assert_eq!((query.tip(),query.kind(),query.requires_checkpoint()),(h(10),trade::PLACEMENT,true));
        let origin = parse(origin::VIEW,&key).unwrap();
        assert_eq!(origin,Query::RefundOrigin(request));
        assert_eq!((origin.tip(),origin.kind(),origin.requires_checkpoint()), (h(10),origin::VIEW,true));
        assert!(parse(origin::VIEW,&format!("{key}00")).is_err());
        let query = parse(payment::PAYMENT_VIEW,&key).unwrap();
        assert_eq!(query,Query::RefundPayment(request));
        assert_eq!((query.tip(),query.kind(),query.requires_checkpoint()), (h(10),payment::PAYMENT_VIEW,true));
        assert!(parse(payment::PAYMENT_VIEW,&format!("{key}00")).is_err());
        use kaspa_rpc_core::market_action::{Query as Action, VIEW, ORDERED_VIEW};
        let q = Action { tip:h(10),parent:h(1),accepting:h(2),child:h(3),source:h(1),index:1,
            transaction:h(4), signed_hash:h(5), model:h(6), signer:h(7) };
        let key = q.encode().unwrap();
        for (view, expected) in [(VIEW, Query::Action(q)), (ORDERED_VIEW,Query::OrderedAction(q)),
            (kaspa_rpc_core::market_action::TARGET_VIEW, Query::TargetAction(q)),
            (kaspa_rpc_core::market_action::REFUND_WRITERS_VIEW, Query::RefundWriters(q)),
            (kaspa_rpc_core::market_action::ORDER_STEPS_VIEW, Query::OrderSteps(q)),
            (kaspa_rpc_core::market_action::WINDOW_WRITERS_VIEW, Query::WindowWriters(q)),
            (kaspa_rpc_core::market_action::refund::VIEW, Query::FundedRefund(q))] {
            let query = parse(view, &key).unwrap();
            assert_eq!(query,expected);
            assert_eq!((query.tip(),query.kind(),query.requires_checkpoint()),(q.tip,view,true));
            assert!(parse(view, &format!("{key}/{}",h(8))).is_err());
        }
    }

    #[test]
    fn source_discovery_requires_exact_selected_and_accepting_ids() {
        let view = kaspa_rpc_core::market_action::sources::VIEW;
        let (tip, accepting) = (h(11), h(12));
        let key = format!("{tip}/{accepting}");
        let query = parse(view, &key).unwrap();
        assert_eq!(query, Query::ActionSources { tip, accepting });
        assert_eq!(query.kind(), view);
        for bad in [tip.to_string(), key.to_uppercase(), format!("{key}/0"), format!("{tip}/{}", Hash64::default())] {
            assert!(parse(view, &bad).is_err());
        }
    }
    #[test]
    fn refund_is_paid_devnet_only_and_has_a_distinct_optional_successor() {
        use kaspa_consensus_core::network::{NetworkId, NetworkType};
        struct NoReads;
        impl ConsensusApi for NoReads {}
        let (tip, claim, next) = (h(1), h(2), h(3));
        let key = format!("{tip}/{claim}");
        let public = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
        for (raw, successor) in [(key.clone(),None), (format!("{key}/job/{next}"), Some(next))] {
            let query = parse(REFUND_VIEW, &raw).unwrap();
            assert_eq!(query, Query::Reuse { tip, claim, recipient: None, successor });
            assert_eq!((query.tip(), query.kind()), (tip, REFUND_VIEW));
            assert_eq!(inspect(&NoReads, &public, query).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
        let recipient = h(4);
        assert!(parse(INCOME_VIEW, &key).is_err());
        for (raw, successor) in [(format!("{key}/{recipient}"),None), (format!("{key}/{recipient}/job/{next}"), Some(next))] {
            let query = parse(INCOME_VIEW, &raw).unwrap();
            assert_eq!(query, Query::Reuse { tip, claim, recipient: Some(recipient), successor });
            assert_eq!(query.kind(), INCOME_VIEW);
            assert_eq!(inspect(&NoReads, &public, query).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
        for raw in [tip.to_string(), format!("{key}/"), format!("{key}/job/{claim}"), format!("{key}/job/{next}/0"), format!("{key}/{next}"),
            format!("{key}/{}", Hash64::default())] {
            assert!(parse(REFUND_VIEW, &raw).is_err());
        }
    }

    #[test]
    fn continuous_order_is_exact_and_never_reads_public_state() {
        use kaspa_consensus_core::network::{NetworkId, NetworkType};
        struct NoReads;
        impl ConsensusApi for NoReads {}
        let (tip, order) = (h(1), h(2));
        let key = format!("{tip}/{order}");
        let query = parse(ORDER_VIEW, &key).unwrap();
        assert_eq!(query, Query::Order { tip, order });
        assert_eq!(query.kind(), ORDER_VIEW);
        assert_eq!(query.tip(), tip);
        for bad in [tip.to_string(), format!("{tip}/{}", Hash64::default()), format!("{key}/0"), format!("{key}/")] {
            assert!(parse(ORDER_VIEW, &bad).is_err());
        }
        let public = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
        assert_eq!(inspect(&NoReads, &public, query).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn listing_candidate_alone_cannot_authorize_a_listing_or_order_read() {
        use kaspa_consensus_core::{
            config::params::{DEVNET_PARAMS, MAINNET_PARAMS, TESTNET_PARAMS},
            palw_state_v2::moe3_order::batch::{Profile, venue::Policy},
        };
        struct NoReads;
        impl ConsensusApi for NoReads {}
        for mut params in [MAINNET_PARAMS, TESTNET_PARAMS, DEVNET_PARAMS] {
            params.palw_batch_auction = Some(Profile {
                activation_daa: 1, max_step_ms: 100, lot_atoms: 1, max_tick: 150, max_orders: 8, max_lots: 100,
                mdc: None, listing: Some(Policy { low: 95, reference: 100, high: 105, max_matches: 4 }),
            });
            for name in [LISTING_VIEW, ORDER_VIEW] {
                let query = parse(name, &format!("{}/{}", h(1), h(2))).unwrap();
                assert_eq!(inspect(&NoReads, &params, query).unwrap_err().kind(), io::ErrorKind::InvalidData);
            }
        }
    }

    #[test]
    fn listing_read_requires_only_tip_and_market() {
        let tip = h(1);
        let model = h(2);
        let key = format!("{tip}/{model}");
        let query = parse(LISTING_VIEW, &key).unwrap();
        assert_eq!(query, Query::Listing { tip, model });
        assert_eq!(query.tip(), tip);
        assert_eq!(query.kind(), LISTING_VIEW);
        for bad in [tip.to_string(), format!("{tip}/{}", Hash64::default()), format!("{key}/{}", h(3)), format!("{key}/")] {
            assert!(parse(LISTING_VIEW, &bad).is_err());
        }
    }

    #[test]
    fn stop_review_is_bounded_and_binds_optional_fee_outpoint() {
        let key = format!("{}/{}/{}/42",h(1),h(2),h(3));
        let name = "mad2-model-stop-v1";
        assert_eq!(parse(name,&key).unwrap(),Query::Stop{tip:h(1),model:h(2),cause:h(3),deadline:42,fee:None});
        let tx = h(4);
        assert!(matches!(parse(name,&format!("{key}/{tx}/0")),Ok(Query::Stop{fee:Some(_),..})));
        for suffix in ["/", &format!("/{tx}"), &format!("/{tx}/00"), &format!("/{tx}/4294967296"), &format!("/{tx}/1/x")] {
            assert!(parse(name,&format!("{key}{suffix}")).is_err());
        }
        assert!(parse(name,&key.replace("/42","/042")).is_err());
    }
    #[test]
    fn certified_source_requires_an_exact_distinct_query_and_a_configured_fence() {
        struct NoReads;
        impl ConsensusApi for NoReads {}
        let (tip, anchor) = (h(7), h(12));
        let key = format!("{tip}/certified/{anchor}");
        let query = parse(LEASE_SOURCE_VIEW, &key).unwrap();
        assert_eq!(query, Query::CertifiedLeaseSource { tip, anchor });
        assert_eq!(query.tip(), tip);
        for invalid in [format!("{tip}/certified"), format!("{tip}/certified/{}", Hash64::default()),
            format!("{tip}/4/{anchor}"), format!("{key}/extra")] {
            assert!(parse(LEASE_SOURCE_VIEW, &invalid).is_err());
        }
        assert!(inspect(&NoReads, &kaspa_consensus_core::config::params::palw_t12_shipped_params(), query).is_err());
    }

    #[test]
    fn control_requires_both_pinned_ids_and_a_checkpoint() {
        let key=format!("{}/{}",h(1),h(2));
        let q=parse(CONTROL_VIEW,&key).unwrap();
        assert_eq!(q,Query::Control{tip:h(1),child:h(2)});
        assert!(q.requires_checkpoint());
        assert_eq!(q.tip(),h(1));
        assert!(parse(CONTROL_VIEW,&h(1).to_string()).is_err());
        assert!(parse(CONTROL_VIEW,&format!("{key}/0")).is_err());
    }

    #[test]
    fn initial_resident_source_has_its_own_checked_path() {
        use kaspa_consensus_core::network::{NetworkId, NetworkType};
        struct NoReads;
        impl ConsensusApi for NoReads {}
        let tip = h(19);
        let q = parse(LEASE_SOURCE_VIEW, &format!("{tip}/initial")).unwrap();
        assert_eq!(q, Query::InitialLeaseSource { tip });
        assert!(q.requires_checkpoint());
        assert_eq!(q.kind(), LEASE_SOURCE_VIEW);
        assert_eq!(q.tip(), tip);
        assert!(parse(LEASE_SOURCE_VIEW, &format!("{tip}/initial/{tip}")).is_err());
        let old = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
        assert!(inspect(&NoReads, &old, q).unwrap_err().to_string().contains("pinned resident profile"));
    }

    #[test]
    fn lease_source_needs_a_pinned_paid_genesis_before_native_reads() {
        use kaspa_consensus_core::network::{NetworkId, NetworkType};
        struct NoReads;
        impl ConsensusApi for NoReads {}
        let tip = h(19);
        let query = parse(LEASE_SOURCE_VIEW, &tip.to_string()).unwrap();
        assert_eq!(query, Query::LeaseSource { tip });
        assert_eq!(query.tip(), tip);
        assert_eq!(query.kind(), LEASE_SOURCE_VIEW);
        assert!(parse(LEASE_SOURCE_VIEW, &format!("{tip}/1")).is_err());
        assert!(parse(LEASE_SOURCE_VIEW, &Hash64::default().to_string()).is_err());
        let public = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
        let err = inspect(&NoReads, &public, query).unwrap_err();
        assert!(err.to_string().contains("genesis-pinned paid devnet"));
    }

    #[test]
    fn resident_query_is_exact_bounded_and_namespace_specific() {
        let tip=h(1);let lease=h(2);let claim=h(3);
        let publication = kaspa_rpc_core::market_position::PUBLICATION_VIEW;
        let q = parse(publication, &tip.to_string()).unwrap();
        assert_eq!(q, Query::PositionPublication { tip, wallet:None });
        assert_eq!(parse(publication, &format!("{tip}/{lease}/{claim}")).unwrap(),
            Query::PositionPublication { tip, wallet: Some((lease,claim)) });
        assert!(parse(publication, &format!("{tip}/{lease}/{}",Hash64::default())).is_err());
        assert!(!q.requires_checkpoint());
        assert_eq!(q.kind(), publication);
        assert_eq!(q.tip(), tip);
        assert!(parse(publication, &format!("{tip}/{claim}")).is_err());
        assert!(parse(publication, &Hash64::default().to_string()).is_err());
        assert_eq!(parse("minimal-resident-state-v1",&tip.to_string()).unwrap(),Query::State{tip});
        assert_eq!(parse("minimal-resident-cycle-v1",&format!("{tip}/{lease}/0")).unwrap(),Query::Cycle{tip,lease,sequence:0});
        assert_eq!(parse("minimal-resident-claim-v1",&format!("{tip}/{claim}")).unwrap(),Query::Claim{tip,claim});
        for (view,key) in [
            ("minimal-resident-state-v1",format!("{tip}/{lease}")),
            ("minimal-resident-claim-v1",format!("{tip}/{claim}/0")),
            ("minimal-resident-cycle-v1",format!("{tip}/{lease}/01")),
            ("minimal-resident-cycle-v1",format!("{tip}/{lease}/18446744073709551616")),
            ("minimal-resident-cycle-v1",format!("{tip}/{lease}/-1")),
            ("minimal-resident-state-v1","0".repeat(128)),
            ("minimal-resident-state-v1","f".repeat(1024)),
            ("unknown",tip.to_string())] { assert!(parse(view,&key).is_err(),"{view}: {key}"); }
    }
    #[test]
    fn resident_progress_race_is_retryable_and_not_absent_success() {
        assert!(check_point(h(1),h(1),7,7).is_ok());
        for result in [check_point(h(1),h(2),7,7),check_point(h(1),h(1),7,8)] {
            assert_eq!(result.unwrap_err().kind(),io::ErrorKind::WouldBlock);
        }
    }
    #[test]
    fn resident_observation_refuses_extent_overflow_instead_of_truncating() {
        assert!(bounded(MAX_ROWS,"too many").is_ok());
        assert_eq!(bounded(MAX_ROWS+1,"too many").unwrap_err().kind(),io::ErrorKind::InvalidData);
        assert_eq!(point(&PalwBlockContextV2{block:h(1),daa_score:u64::MAX,blue_score:u64::MAX,subsidy:0})["daa"],u64::MAX.to_string());
    }

    #[test]
    fn w13_job_projection_requires_checkpoint_and_canonical_prepared_terms() {
        let tip = Hash64::from_u64_word(1);
        let id = Hash64::from_u64_word(2);
        let query = Query::JobResources { tip, id };
        assert!(query.requires_checkpoint());
        assert_eq!((query.kind(), query.tip()), (JOB_VIEW, tip));
        for key in [tip.to_string(), format!("{tip}/{id}"), format!("{tip}/00/1"),
                    format!("{tip}/{}", "ff".repeat(16385))] {
            assert!(request(JOB_VIEW, &key).is_err());
        }
        let (original, body) = request(INITIAL_VIEW, &format!("{tip}/start")).unwrap();
        assert!(body.is_none());
        assert_eq!(original, Query::InitialPosition {tip, starting:true});
    }

    #[test]
    fn w12_initial_position_has_no_caller_supplied_clock_or_capacity() {
        let tip=Hash64::from_u64_word(1);
        for (action, starting) in [("register",false),("start",true)] {
            let q=parse(INITIAL_VIEW,&format!("{tip}/{action}")).unwrap();
            assert_eq!(q,Query::InitialPosition{tip,starting});
            assert_eq!(q.tip(),tip);
            assert_eq!(q.kind(),INITIAL_VIEW);
            assert!(q.requires_checkpoint());
        }
        for extra in ["","lease","register/1","start/0/1","start/"] {
            assert!(parse(INITIAL_VIEW,&format!("{tip}/{extra}")).is_err());
        }
    }
}
