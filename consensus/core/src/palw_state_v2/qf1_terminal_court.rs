//! Ordered terminal Court writes for the existing private MOE2 candidate path.
use super::*;
use crate::palw_tb1::{
    freeze::Tb1MiningClosure,
    moe2_exec_close::{ExecCloseRoots, Moe2ExecCloseReceipt},
    panel_close::PanelCloseReceipt,
    panel_policy::RetainedPanelDraw,
    panel_material::{MaterialCaseAnswered, MaterialCaseOpened, PanelMaterialCase, material_reply_actor, verify_material_reply},
    panel_mismatch::PublishedPanelMismatch,
    panel_reply_carrier::{PanelReplayDuty, PublishedPanelApproval},
    publication::{ExecCertificateReceipt, PanelCertificateReceipt},
    qf1_original_carrier::Qf1OriginalAdmission,
    qf1_terminal_carrier::{Qf1FilingSource, Qf1RefutationReceipt, Qf1TerminalRelation, Qf1TerminalRuling},
    qualification::{PreparedExecPanelCandidate, PreparedTb1Round, RetainedExecPanelPreparation},
};

use crate::palw_security_certification_v1::Fow1CertificationSubjectV1;

use crate::palw_model_market_v1::moe3::MarketAmounts;
use crate::palw_qf1::{ReadoutMetadata, ROLES};
use crate::palw_tb1::mad2_admission::{AdmissionProposal, AdmissionDecision};
use crate::palw_tb1::mad2_authority::AdmissionAuthorityReceipt;

use crate::palw_tb1::{mad2_proposal::{ModelClass, Proposal}, mad2_quorum::VerifiedBallot};

use crate::palw_tb1::rebootstrap::{HolderLease, RecoveryHolder, RecoveryPlan, RecoveryReceipt};
const COMMON_DUTY_KEYS_PREFIX: &[u8] = b"TB1/common-role/keys/v1/";
const COMMON_KEY_POINT_PREFIX: &[u8] = b"TB1/common-role/key-point/v1/";
fn common_key_point_row(assignment: Hash64, seat: u8) -> Vec<u8> {
    [COMMON_KEY_POINT_PREFIX, assignment.as_byte_slice(), &[seat]].concat()
}
fn common_keys_row(assignment: Hash64, seat: u8) -> Vec<u8> {
    [COMMON_DUTY_KEYS_PREFIX, assignment.as_byte_slice(), &[seat]].concat()
}

const HOLDER_LEASE_PREFIX: &[u8] = b"TB1/holder-lease/v1/";
use crate::palw_tb1::vss_public::successor_ready::JointReadyReceipt;
use crate::palw_tb1::common_role::{CommonRoleAssignment, CommonRoleFreeze, CommonRoleSeat, CommonRoleTerms};
use crate::palw_tb1::common_role::handover;
use crate::palw_tb1::stage_capacity;
const COMMON_ROLE_FREEZE: &[u8; 8] = b"TB1CRF01";
const COMMON_ROLE_ASSIGNMENT: &[u8; 8] = b"TB1CRA01";
const COMMON_PREPARED: &[u8] = b"TB1/common-prepared/v2/";
const COMMON_JOINT_READY: &[u8] = b"TB1/common-joint-ready/v2/";
const TB1_JOINT_READY: &[u8] = b"TB1/testnet12/joint-ready/v1";
const COHORT_CERTIFICATE: &[u8; 8] = b"TB1CCP01";
const INITIAL_SUCCESSOR_KEYS: &[u8] = b"TB1/init-successor-keys/v3/";
const COMMON_RECOVERY_KEY: &[u8] = b"TB1/testnet12/common-recovery/v2";
const TB1_RECOVERY_KEY: &[u8] = b"TB1/testnet12/initial-recovery/v1";
const MAD2_AUTHORITY_KEY: &[u8] = b"mad2-authority";

pub(crate) const TABLE: u8 = 212;

#[derive(borsh::BorshDeserialize, borsh::BorshSerialize, Default)]
struct CourtStatus {
    pending: u32,
    refuted: bool,
}

/// The registration and receipt coordinates of an admitted Original. These
/// are intake facts for a PANEL cut; eligibility and draw policy are separate.
#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, borsh::BorshDeserialize, borsh::BorshSerialize)]
pub struct Qf1PanelOriginal {
    pub original_block: Hash64,
    pub deadline: u64,
    pub registration: Hash64,
    pub funding_ref: Hash64,
}

use crate::palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1, wire::wire_struct};

impl NativeWireScanV1 for ModelClass {
    fn scan_native_wire_v1<R: std::io::Read>(frame: &mut NativeWireReaderV1<R>) -> std::io::Result<NativeWireShapeV1> {
        match frame.byte()? {
            1 | 2 => Ok(NativeWireShapeV1::default()),
            _ => Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid MAD2 model class")),
        }
    }
}
use crate::palw_tb1::mad2_admission::review;
impl NativeWireScanV1 for review::Action {
    fn scan_native_wire_v1<R: std::io::Read>(frame: &mut NativeWireReaderV1<R>) -> std::io::Result<NativeWireShapeV1> {
        match frame.byte()? {
            0 => Ok(NativeWireShapeV1::default()),
            1 => Hash64::scan_native_wire_v1(frame),
            _ => Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "unknown BMR1 review action")),
        }
    }
}
use crate::palw_tb1::mad2_admission::retirement;
wire_struct!(CommonRoleTerms; Hash64, Hash64, u64, u64, u64, u64, u32);
wire_struct!(CommonRoleSeat; Hash64, PalwBondKeyV2);
wire_struct!(CommonRoleFreeze; Hash64, Hash64, Hash64, Hash64, Hash64, u8, CommonRoleTerms, Vec<CommonRoleSeat>);
wire_struct!(CommonRoleAssignment; Hash64, Hash64, Hash64, Hash64, [CommonRoleSeat; 4]);
wire_struct!(super::moe3_migration::Progress; Hash64, Hash64, bool, Option<Hash64>, u64);
wire_struct!(crate::palw_bmr1::Offence; Hash64, Hash64, crate::palw_bmr1::Purpose, u64, u64, Hash64);
wire_struct!(crate::palw_bmr1::CourtCollection; Hash64, PalwBondKeyV2, u64, u64, crate::palw_bmr1::Offence, u64, u64);
wire_struct!(crate::palw_bmr1::ReceiptScope; Hash64, u32, u64, u128);
wire_struct!(retirement::Ballot; Hash64, Hash64, Hash64, Hash64, Hash64, Hash64, Hash64, u64, u64, crate::palw_bmr1::RetirementLotScope, MarketAmounts, crate::palw_bmr1::ReceiptScope);
wire_struct!(retirement::Record; retirement::Ballot, [u8; 64], Hash64, u64);
wire_struct!(review::Terms; review::Action, Hash64, Hash64, Hash64, Hash64, Option<Hash64>, u64, u64);
wire_struct!(review::Record; review::Terms, Hash64);
wire_struct!(Proposal; Hash64, Hash64, Hash64, ModelClass, ModelClass, Hash64, u64, u64, u64);
wire_struct!(CommonServiceDuty; [(Hash64, PalwBondKeyV2); 4], u64, u64, u64);
wire_struct!(crate::palw_bmr1::Source; PalwBondKeyV2, Hash64, u64, u64);
impl NativeWireScanV1 for crate::palw_bmr1::Purpose {
    fn scan_native_wire_v1<R: std::io::Read>(frame: &mut NativeWireReaderV1<R>) -> std::io::Result<NativeWireShapeV1> {
        match frame.byte()? {
            0..=5 => Ok(NativeWireShapeV1::default()),
            _ => Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "unknown BMR1 lot purpose")),
        }
    }
}
wire_struct!(crate::palw_bmr1::Lot; PalwBondKeyV2, Hash64, u64, Hash64, crate::palw_bmr1::Purpose, u64, Option<u64>, bool, u64);
wire_struct!(crate::palw_bmr1::RetirementLotScope; Hash64, u32, u128, u128);
wire_struct!(crate::palw_bmr1::OpeningAssets; review::Record, AdmissionAuthorityReceipt, [u8; 64], crate::palw_bmr1::RetirementLotScope, MarketAmounts);
wire_struct!(crate::palw_tb1::mad2_admission::service::Plan; Hash64, u64, Vec<Hash64>);
wire_struct!(super::moe3_award::PendingMarket; Hash64, Hash64, Hash64, Vec<u8>, crate::palw_model_market_v1::moe2::settlement::Moe2PreDrawQuote, MarketAmounts);
wire_struct!(super::moe3_award::IssuedFunding; crate::tx::TransactionOutpoint, u64, [u8; 32], u64, Option<(Hash64, u64)>);
wire_struct!(crate::palw_model_market_v1::moe2::award_reference::Moe2AwardReference; Hash64, [u8; 32], Hash64, u64, Hash64);
wire_struct!(super::moe3_award::market_expiry::MarketBurn; Hash64, crate::tx::TransactionOutpoint, crate::palw_model_market_v1::moe2::award_reference::Moe2AwardReference, u64, u64, u64, u64);
wire_struct!(super::moe3_award::AwardReceipt; Hash64, Hash64, Hash64, Hash64, Hash64, PalwBondKeyV2, u64, u64, u64, u64, u64, Hash64, bool, u64, Option<Hash64>, u64, u128, u128, u128);
wire_struct!(MarketAmounts; u128, u128, u128, u128, u128, u128, u128);
wire_struct!(ReadoutMetadata; Hash64, u16, [Hash64; ROLES]);
wire_struct!(AdmissionProposal; Hash64, Hash64, Hash64, Hash64, ReadoutMetadata, Hash64, Hash64, Option<Hash64>, Hash64, u64, u64, u64);
wire_struct!(AdmissionDecision; Hash64, AdmissionProposal, bool, [u8; 64]);
wire_struct!(VerifiedBallot; Hash64, Proposal, bool, [u8; 64]);
wire_struct!(AdmissionAuthorityReceipt; Hash64, [u8; 64], Hash64, u64);
wire_struct!(CourtStatus; u32, bool);
wire_struct!(ExecCloseRoots; [u8; 64], [u8; 64]);
wire_struct!(Moe2ExecCloseReceipt; Hash64, Hash64, Hash64, [u8; 64]);
wire_struct!(ExecCertificateReceipt; Hash64, Hash64, Hash64, [u8; 64], [u8; 32]);
wire_struct!(PanelReplayDuty; [u8; 64], Hash64, Hash64, Hash64, u64, [u8; 64], Vec<Hash64>);
wire_struct!(Qf1TerminalRuling; Hash64, Hash64, [u8; 64], u64, bool);
wire_struct!(PanelCertificateReceipt; Hash64, Hash64, Hash64, [u8; 64], [u8; 32]);
wire_struct!(RetainedPanelDraw; Hash64, [(Hash64, u64); 3], u32, u8);
wire_struct!(PanelCloseReceipt; Hash64, Hash64, Hash64, Hash64, Tb1MiningClosure);
wire_struct!(PanelMaterialCase; Hash64, u64, [u8; 32], Hash64, u64, u64, bool);
wire_struct!(super::bmr1::formula::Exposure; Hash64, u64, u64, u64, bool);
wire_struct!(Qf1FilingSource; Hash64, Option<(crate::tx::TransactionOutpoint, Hash64)>);
wire_struct!(Qf1RefutationReceipt; Hash64, Hash64, [u8; 64], Qf1FilingSource);
wire_struct!(Qf1PanelOriginal; Hash64, u64, Hash64, Hash64);

/// Handoff owned by the successful mining Final transition. Evaluation-only
/// Original and PANEL updates cannot create it.
#[derive(Clone)]
pub struct Fow1SuccessfulFinalV1 {
    pub(super) parent: Hash64,
    pub(super) point: PalwBlockContextV2,
    pub(super) subject: Fow1CertificationSubjectV1,
}

// The two fixed-width prefixes distinguish the acceptance contract from its eventual successful Final.
const G14_EXCLUDED_ACTORS: &[u8; 8] = b"G14EXCL1";
pub(super) const WINNER_TRACE_DESCRIPTOR: &[u8; 8] = b"G14WTRC1";
const WINNER_CLOSE_ASSIGNMENT: &[u8; 8] = b"TB1WCLS1";
const PUBLIC_ORIGINAL: &[u8; 8] = b"FOW1G14A";
const PUBLIC_FINAL: &[u8; 8] = b"FOW1G14F";

fn public_key(prefix: &[u8], id: Hash64) -> Vec<u8> {
    [prefix, id.as_byte_slice()].concat()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct PublicFinalReceipt {
    pub claim: Hash64,
    pub approval: Hash64,
    pub actor: Hash64,
    pub duty: [u8; 64],
    pub miner: PalwBondKeyV2,
    pub payout: Hash64,
    pub final_daa: u64,
}

wire_struct!(PublicFinalReceipt; Hash64, Hash64, Hash64, [u8; 64], PalwBondKeyV2, Hash64, u64);

use crate::palw_unified_carrier_and_eligibility_v1::schedule::{ExecPurpose, ScheduleFreeze, ScheduledSpend};
wire_struct!(ScheduleFreeze; Hash64, [u8; 32], u64, u64, u64, Hash64, Hash64, Hash64, Hash64, Hash64, u64, u64);
wire_struct!(super::exec_carrier::CreditHold; ScheduleFreeze, Hash64, ExecPurpose);
wire_struct!(ScheduledSpend; Hash64, PalwBondKeyV2, u64, Hash64, Hash64, u64, u16, [u8; 32], ExecPurpose);
wire_struct!(super::exec_carrier::ConsumedCredit; Hash64, Hash64, Hash64, Hash64, super::exec_carrier::CreditHold, ScheduledSpend);
impl NativeWireScanV1 for ExecPurpose {
    fn scan_native_wire_v1<R: std::io::Read>(reader: &mut NativeWireReaderV1<R>) -> std::io::Result<NativeWireShapeV1> {
        match reader.byte()? {
            0..=1 => Ok(NativeWireShapeV1::default()),
            _ => Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "unknown EXEC credit purpose")),
        }
    }
}

impl PalwChainStateV2 {
    /// Replay-key identities fixed by a current paid Original's signed EXEC registration and producer consent.
    pub(crate) fn g14_excluded_actors(&self, claim: Hash64) -> Option<(Hash64, Option<Hash64>)> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &public_key(G14_EXCLUDED_ACTORS, claim))
    }

    pub(crate) fn tb1_winner_close_assignment(&self, close: Hash64) -> Option<Hash64> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &public_key(WINNER_CLOSE_ASSIGNMENT, close))
    }

    pub(crate) fn fow1_public_original(&self, claim: Hash64) -> Option<Hash64> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &public_key(PUBLIC_ORIGINAL, claim))
    }

    pub fn fow1_public_final_receipt(&self, subject: &[u8; 64]) -> Option<PublicFinalReceipt> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &public_key(PUBLIC_FINAL, Hash64::from_bytes(*subject)))
    }

    /// A later MAD2 decision cannot replace the contract of an admitted winner.
    /// Explicit safety holds, BMR1 and the original Court terms still apply.
    pub(crate) fn paid_work_authorized(&self, subject: &Fow1CertificationSubjectV1, daa: u64, cut: Option<u64>) -> bool {
        if self.tb1_winner_close_assignment(subject.source.close).is_some() {
            return self.fow1_public_original(subject.source.claim).is_some()
                && subject.matches_original_receipt(self)
                && !self.common_model_stopped(subject.class)
                && !self.retirement_review(subject.class).is_some_and(|case| case.active(daa));
        }
        self.model_mining_authorized_at_cut(subject.class, daa, cut)
    }

    pub(crate) fn fow1_public_final_cut(
        &self, subject: &Fow1CertificationSubjectV1, daa: u64,
    ) -> Option<PublicFinalReceipt> {
        let claim = subject.source.claim;
        let (original, deadline) = self.qf1_original_receipt(claim)?;
        let draw = self.qf1_panel_draw(claim)?;
        let [actor] = draw.selected.as_slice() else { return None };
        if self.fow1_public_original(claim) != Some(original)
            || (draw.original, draw.original_block, draw.deadline) != (claim, original, deadline)
            || !subject.matches_original_receipt(self)
            || self.qf1_court_outcome_at(claim, daa) != Some(Qf1CourtOutcome::ReplayVerified)
        {
            return None;
        }
        let approval = self.qf1_panel_approval_block(claim)?;
        let miner = subject.producer()?;
        if self.qf1_original_producer(claim, original) != Some(miner) {
            return None;
        }
        let payout = self.bond(&miner)?.payout_payload;
        if crate::palw_tb1::exec_registration::bonded_beneficiary(&miner, payout) != subject.beneficiary {
            return None;
        }
        Some(PublicFinalReceipt { claim, approval, actor: *actor, duty: draw.duty, miner, payout, final_daa: daa })
    }
}

impl Qf1TerminalUpdate {
    /// Resolve a Final request against authenticated EXEC work and the candidate clock.
    pub fn successful_fow1_final(
        state: &PalwChainStateV2,
        parent: Hash64,
        point: PalwBlockContextV2,
        work: &crate::palw_tb1::qf1_work_carrier::CertifiedQf1Work<'_>,
        protocol_cut: Option<u64>,
    ) -> Option<([u8; 64], Self)> {
        let marker = Self::fow1_final_marker(state, parent, point.daa_score, work, protocol_cut)?;
        Some((marker, Self::SuccessFinal(Fow1SuccessfulFinalV1 { parent, point, subject: work.certification_subject() })))
    }

    pub fn fow1_final_marker(
        state: &PalwChainStateV2,
        parent: Hash64,
        daa: u64,
        work: &crate::palw_tb1::qf1_work_carrier::CertifiedQf1Work<'_>,
        protocol_cut: Option<u64>,
    ) -> Option<[u8; 64]> {
        let subject = work.certification_subject();
        let (work_parent, _, _) = work.registered_readout();
        if work_parent != parent || !state.last_point().is_some_and(|point| point.block == parent && point.daa_score <= daa)
            || !state.paid_work_authorized(&subject, daa, protocol_cut)
            || state.fow1_public_final_cut(&subject, daa).is_none()
            || state.qf1_final_work_owner(subject.work).is_some()
            || state.qf1_final_attempt_owner(&subject.source.attempt).is_some()
            || state.private_moe2_work_claim(&subject.work).is_some()
        {
            return None;
        }
        let producer = subject.producer()?;
        let bond = state.bond(&producer)?;
        let reservation = subject.source.parent_reservation(state, daa).ok()?;
        subject.source.check_parent_unspent(state).ok()?;
        if !matches!(bond.status, PalwBondStatusV2::Active)
            || crate::palw_tb1::exec_registration::bonded_beneficiary(&producer, bond.payout_payload) != subject.beneficiary
            || !reservation.model.is_some_and(|(model, _)| model == subject.class)
            || u64::try_from(reservation.liability_sompi).ok()? == 0
        {
            return None;
        }
        Some(*subject.id())
    }
}

pub(crate) fn scan_row<R: std::io::Read>(key: &[u8], frame: &mut NativeWireReaderV1<R>) -> std::io::Result<NativeWireShapeV1> {
    use super::moe3_award::market_expiry as expiry;
    if key == expiry::CURSOR { return Hash64::scan_native_wire_v1(frame); }
    if key == expiry::TOTAL { return u128::scan_native_wire_v1(frame); }
    if key.strip_prefix(expiry::PENDING).is_some_and(|id| id.len() == 64) { return <(u64, super::moe3_award::PendingMarket)>::scan_native_wire_v1(frame); }
    if key.strip_prefix(expiry::DEADLINE).is_some_and(|id| id.len() == 72) {
        return if frame.remaining() == 0 { Ok(NativeWireShapeV1::default()) } else { Err(std::io::ErrorKind::InvalidData.into()) };
    }
    if key.strip_prefix(expiry::BURN).is_some_and(|id| id.len() == 64) {
        return <(Hash64, expiry::MarketBurn)>::scan_native_wire_v1(frame);
    }

    use super::exec_carrier::{CURSOR, HELD, USED, VOID, LOCK, ROUND_FREEZE};
    if key.strip_prefix(ROUND_FREEZE).is_some_and(|coords| coords.len() == 16) {
        let shape = <(Hash64, ScheduleFreeze)>::scan_native_wire_v1(frame)?;
        return match frame.remaining() {
            0 => Ok(shape),
            1 => shape.merge(u8::scan_native_wire_v1(frame)?),
            97 => shape.merge(<(u8, [u8; 32], Hash64)>::scan_native_wire_v1(frame)?),
            _ => Err(std::io::ErrorKind::InvalidData.into()),
        };
    }
    if key == CURSOR { return u64::scan_native_wire_v1(frame); }
    if key.strip_prefix(HELD).is_some_and(|id| id.len() == 64) {
        return super::exec_carrier::CreditHold::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(USED).is_some_and(|id| id.len() == 64) {
        return super::exec_carrier::ConsumedCredit::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(LOCK).is_some_and(|id| id.len() == 128) && frame.remaining() != 64 {
        return <(Hash64, u64, u64, ExecPurpose)>::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(VOID).is_some_and(|id| id.len() == 64)
        || key.strip_prefix(LOCK).is_some_and(|id| id.len() == 128) {
        return Hash64::scan_native_wire_v1(frame);
    }
    if key == super::moe3_order::DEFERRED_COUNT { return u32::scan_native_wire_v1(frame); }
    if key.strip_prefix(super::moe3_order::DEFERRED).is_some_and(|s| s.len() == 72) {
        return PalwPayoutV2::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(super::moe3_migration::HISTORICAL).is_some_and(|id| id.len() == 64) {
        return crate::palw_model_market_v1::PalwModelMarketV1::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(super::moe3_migration::PENDING).is_some_and(|id| id.len() == 64) {
        return super::moe3_migration::Progress::scan_native_wire_v1(frame);
    }
    if key == super::moe3_migration::CURSOR || key.strip_prefix(super::moe3_migration::ACTIVE).is_some_and(|id| id.len() == 64) {
        return Hash64::scan_native_wire_v1(frame);
    }
    if key.len() == 8 + 64 && key.starts_with(super::palw_court_capacity_fold_v1::WINNER_MATERIAL_BYTES) {
        return u64::scan_native_wire_v1(frame);
    }
    if key.len() == 8 + 8 + 64 && key.starts_with(super::palw_court_capacity_fold_v1::WINNER_COURT_SLOT) {
        return Option::<Hash64>::scan_native_wire_v1(frame);
    }
    if key.len() == G14_EXCLUDED_ACTORS.len() + 64 && key.starts_with(G14_EXCLUDED_ACTORS) {
        return <(Hash64, Option<Hash64>)>::scan_native_wire_v1(frame);
    }
    if key.len() == PUBLIC_ORIGINAL.len() + 64 && (key.starts_with(PUBLIC_ORIGINAL) || key.starts_with(WINNER_TRACE_DESCRIPTOR) || key.starts_with(WINNER_CLOSE_ASSIGNMENT)) {
        return Hash64::scan_native_wire_v1(frame);
    }
    if key.len() == PUBLIC_FINAL.len() + 64 && key.starts_with(PUBLIC_FINAL) {
        return PublicFinalReceipt::scan_native_wire_v1(frame);
    }
    if key == super::moe3_award::RETRY { return super::moe3_award::PendingMarket::scan_native_wire_v1(frame); }
    if let Some(rest) = key.strip_prefix(b"MOE3") && matches!(rest.len(), 9 | 33 | 65 | 69 | 129 | 133 | 262 | 266) {
        return match (rest.first(), rest.len()) {
            (Some(b'f'), 9) => <(Hash64, crate::palw_tb1::mad2_admission::service::Plan)>::scan_native_wire_v1(frame),
            (Some(b'O'), 69) => Hash64::scan_native_wire_v1(frame),
            (Some(b'G'), 65) => <(Hash64, u64)>::scan_native_wire_v1(frame),
            (Some(b'U'), 65) => super::moe3_award::IssuedFunding::scan_native_wire_v1(frame),
            (Some(b'r'), 65) => super::moe3_award::AwardReceipt::scan_native_wire_v1(frame),
            (Some(b'N'), 129) => u64::scan_native_wire_v1(frame),
            (Some(b'A'), 262) if rest[1..].starts_with(b"MOE3h") => u128::scan_native_wire_v1(frame),
            (Some(b'A'), 266) if rest[1..].starts_with(b"MOE3p") => u128::scan_native_wire_v1(frame),
            (Some(b'e'), 65) => u64::scan_native_wire_v1(frame),
            (Some(b'p'), 133) | (Some(b'h'), 129) => u128::scan_native_wire_v1(frame),
            (Some(b'w' | b's'), 65) | (Some(b'a'), 33) => Hash64::scan_native_wire_v1(frame),
            _ => Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid MOE3 award row key")),
        };
    }
    use super::common_admission::{CONFLICT, FIRST_DECISION, LIVE_HEAD, NEXT_YES, PRIOR_YES};
    if let Some(prefix) = key.len().checked_sub(64).map(|len| &key[..len]) {
        match prefix {
            FIRST_DECISION | PRIOR_YES | NEXT_YES | super::common_admission::REGISTERED_HEX64_OPENING => return Hash64::scan_native_wire_v1(frame),
            CONFLICT => return <(Hash64, Hash64)>::scan_native_wire_v1(frame),
            LIVE_HEAD => return Option::<Hash64>::scan_native_wire_v1(frame),
            _ => {}
        }
    }
    if key.strip_prefix(b"BMR1/producer-contract/").is_some_and(|id| id.len() == 64) {
        return bool::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(b"BMR1/court-collection-lots/").is_some_and(|id| id.len() == 64) {
        return <((u64,u64,u64),(u64,u64,u64))>::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(b"BMR1/court-collection/").is_some_and(|id| id.len() == 64) {
        return crate::palw_bmr1::CourtCollection::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(b"BMR1/retired-model/").is_some_and(|id| id.len() == 64) {
        return retirement::Record::scan_native_wire_v1(frame);
    }
    if [b"BMR1/retired-root/".as_slice(), b"BMR1/cancelled-receipt/".as_slice()]
        .iter().any(|prefix| key.strip_prefix(*prefix).is_some_and(|id| id.len() == 64))
    {
        return Hash64::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(HEX64_CLOSE).is_some_and(|ids| ids.len() == 128) { return Hash64::scan_native_wire_v1(frame); }
    if key.len() == 129 && key[0] == b'U' { return PalwBondKeyV2::scan_native_wire_v1(frame); }
    if key.len() == 133 && key[0] == b'f' { return super::bmr1::formula::Exposure::scan_native_wire_v1(frame); }
    if key.len() == 77 && key[0] == b'c' { return Hash64::scan_native_wire_v1(frame); }
    if key.len() == 133 && key[0] == b'a' { return <(Hash64,u64)>::scan_native_wire_v1(frame); }
    if key.len() == 73 && key[0] == b'Q' { return <(Hash64,PalwBondKeyV2)>::scan_native_wire_v1(frame); }
    if key.len() == 73 && key[0] == b'G' { return u32::scan_native_wire_v1(frame); }
    if key.len() == 141 && key[0] == b'H' { return <(u64,u64)>::scan_native_wire_v1(frame); }
    if key.len() == 134 && key[0] == b'K' && matches!(key[1], 1..=7) {
        return <(PalwBondKeyV2, u64)>::scan_native_wire_v1(frame);
    }
    if key.len() == 69 && key[0] == b'F' { return crate::palw_bmr1::Source::scan_native_wire_v1(frame); }
    if key.len() == 77 && key[0] == b'L' { return crate::palw_bmr1::Lot::scan_native_wire_v1(frame); }
    if key.strip_prefix(super::bmr1::common_tb1::ASSIGNMENT).is_some_and(|k| k.len() == 64) {
        return CommonServiceDuty::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(super::bmr1::common_tb1::DUE).is_some_and(|k| k.len() == 73) {
        return <(Hash64,u8)>::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(super::bmr1::common_tb1::OPEN_CASE).is_some_and(|k| k.len() == 129) {
        return Hash64::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(b"TB1/held/").is_some_and(|b| b.len() == 68) { return u64::scan_native_wire_v1(frame); }
    if key.strip_prefix(b"TB1/lot/").is_some_and(|b| b.len() == 64) { return <(PalwBondKeyV2, u64)>::scan_native_wire_v1(frame); }
    if key.strip_prefix(COMMON_KEY_POINT_PREFIX).is_some_and(|id| id.len() == 65 && id[64] < 4) {
        return <(Hash64, u64)>::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(COMMON_DUTY_KEYS_PREFIX).is_some_and(|id| id.len() == 65 && id[64] < 4) {
        return <[u8; crate::palw_tb1::common_keys::BODY_LEN]>::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(HOLDER_LEASE_PREFIX).is_some_and(|id| id.len() == 64) {
        return HolderLease::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(b"TB1/common-release-conflict/v1/").is_some_and(|rest| rest.len() == 65 && rest[64] < 4) {
        return Hash64::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(handover::authorization::AUTHORITY.as_slice()).is_some_and(|id| id.len() == 64) {
        return Hash64::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(handover::authorization::SUCCESSOR.as_slice()).is_some_and(|id| id.len() == 64) {
        return <[Hash64; 3]>::scan_native_wire_v1(frame);
    }
    if key == handover::CURRENT { return Hash64::scan_native_wire_v1(frame); }
    if key.strip_prefix(handover::RECORD).is_some_and(|id| id.len() == 64) {
        return <[u8; 8 + 4 * 64 + 512 + 4 * 132 + 400]>::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(crate::palw_tb1::short_freeze::TAG.as_slice()).is_some_and(|id| id.len() == 64) {
        return <[Hash64; 3]>::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(COMMON_ROLE_FREEZE.as_slice()).is_some_and(|id| id.len() == 64) {
        return CommonRoleFreeze::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(COMMON_ROLE_ASSIGNMENT.as_slice()).is_some_and(|id| id.len() == 64) {
        return CommonRoleAssignment::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(stage_capacity::RECORD).is_some_and(|suffix| suffix.len() == 64) {
        return <[u8; stage_capacity::WIRE_BYTES]>::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(COMMON_PREPARED).is_some_and(|suffix| suffix.len() == 64) {
        return <[Hash64; 3]>::scan_native_wire_v1(frame);
    }
    if key == stage_capacity::ACTIVE { return Vec::<Hash64>::scan_native_wire_v1(frame); }
    if key.strip_prefix(COHORT_CERTIFICATE.as_slice()).is_some_and(|id| id.len() == 64) {
        // Borsh Vec prefix plus bounded original signed certificate, or ROLE statement and its three signatures.
        if frame.remaining() > 4 + crate::palw_tb1::common_rebootstrap::MAX_FUNDING_CARRIER_BYTES as u64 {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "oversize TB1 cohort certificate"));
        }
        return Vec::<u8>::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(INITIAL_SUCCESSOR_KEYS).is_some_and(|id| id.len() == 64) { return <[Hash64; 4]>::scan_native_wire_v1(frame); }
    if key == COMMON_RECOVERY_KEY { return <[u8; 128 + crate::palw_tb1::common_rebootstrap::BODY_LEN]>::scan_native_wire_v1(frame); }
    if key.strip_prefix(COMMON_JOINT_READY).is_some_and(|id| id.len() == 64) { return JointReadyReceipt::scan_native_wire_v1(frame); }
    if key == TB1_JOINT_READY { return JointReadyReceipt::scan_native_wire_v1(frame); }
    if key == TB1_RECOVERY_KEY { return RecoveryReceipt::scan_native_wire_v1(frame); }
    if key == MAD2_AUTHORITY_KEY {
        return AdmissionAuthorityReceipt::scan_native_wire_v1(frame);
    }
    if key.len() == 1 + 64 + 8 + 64 && key[0] == b'I' {
        return Qf1PanelOriginal::scan_native_wire_v1(frame);
    }
    if key.len() == 66
        && key[0] == b'N'
        && Qf1TerminalRelation::from_code(key[65]).is_some_and(Qf1TerminalRelation::allows_mismatch_notice)
    {
        return bool::scan_native_wire_v1(frame);
    }
    if key.len() == 129 && key[0] == b'M' {
        return if frame.remaining() == 80 {
            <(Hash64, u64, u64)>::scan_native_wire_v1(frame)
        } else { PanelMaterialCase::scan_native_wire_v1(frame) };
    }
    if key.len() == 33 && key[0] == b'T' {
        return Hash64::scan_native_wire_v1(frame);
    }
    let malformed = || std::io::Error::new(std::io::ErrorKind::InvalidData, "unallocated TB1 Court row key");
    let (kind, _) = key.split_first().filter(|(_, digest)| digest.len() == 64).ok_or_else(malformed)?;
    match kind {
        b'K' => Qf1FilingSource::scan_native_wire_v1(frame),
        b'F' => Qf1RefutationReceipt::scan_native_wire_v1(frame),
        b'i' | b'x' => u64::scan_native_wire_v1(frame),
        b'Z' => crate::palw_bmr1::OpeningAssets::scan_native_wire_v1(frame),
        b'Y' => review::Record::scan_native_wire_v1(frame),
        b'y' => Hash64::scan_native_wire_v1(frame),
        b'u' => <(Hash64, Hash64, u64, bool, Hash64)>::scan_native_wire_v1(frame),
        b'J' => <(PalwBondKeyV2, u64)>::scan_native_wire_v1(frame),
        b'j' => AdmissionProposal::scan_native_wire_v1(frame),
        b'k' => AdmissionDecision::scan_native_wire_v1(frame),
        b's' => <(Hash64, u64, u64)>::scan_native_wire_v1(frame),
        b't' => <(Hash64, bool)>::scan_native_wire_v1(frame),
        b'n' => MarketAmounts::scan_native_wire_v1(frame),
        b'l' | b'o' | b'v' | b'z' => Hash64::scan_native_wire_v1(frame),
        b'm' => <(Hash64, u64)>::scan_native_wire_v1(frame),
        b'p' => Proposal::scan_native_wire_v1(frame),
        b'g' => Hash64::scan_native_wire_v1(frame),
        b'q' => VerifiedBallot::scan_native_wire_v1(frame),
        b'P' => RetainedExecPanelPreparation::scan_native_wire_v1(frame),
        b'e' => ExecCloseRoots::scan_native_wire_v1(frame),
        b'E' => Moe2ExecCloseReceipt::scan_native_wire_v1(frame),
        b'B' => PanelCertificateReceipt::scan_native_wire_v1(frame),
        b'h' => RetainedPanelDraw::scan_native_wire_v1(frame),
        b'C' => PanelCloseReceipt::scan_native_wire_v1(frame),
        b'S' => ExecCertificateReceipt::scan_native_wire_v1(frame),
        b'R' => <(Hash64, u64)>::scan_native_wire_v1(frame),
        b'b' => PalwBondKeyV2::scan_native_wire_v1(frame),
        b'D' => PanelReplayDuty::scan_native_wire_v1(frame),
        b'W' if frame.remaining() == 72 => <(Hash64, u64)>::scan_native_wire_v1(frame),
        b'A' | b'I' | b'W' => Hash64::scan_native_wire_v1(frame),
        b'O' => CourtStatus::scan_native_wire_v1(frame),
        b'X' => Qf1TerminalRelation::from_code(frame.byte()?).map(|_| NativeWireShapeV1::default()).ok_or_else(malformed),
        b'V' => Qf1TerminalRuling::scan_native_wire_v1(frame),
        _ => Err(malformed()),
    }
}

#[derive(Clone)]
pub enum Qf1TerminalUpdate {
    Moe3Award(Box<super::moe3_award::Award>),
    Moe3ServicePlan { authority: Hash64, plan: crate::palw_tb1::mad2_admission::service::Plan },
    AdmissionAuthority(AdmissionAuthorityReceipt),
    CommonAuthority { receipt: AdmissionAuthorityReceipt, genesis_models: Vec<(Hash64, Hash64)> },
    AdmissionOpening(Proposal),
    RetirementReview(Box<review::AuthorizedReview>),
    ModelRetirement(Box<(crate::palw_tb1::mad2_admission::retirement::Ballot, [u8; 64])>),
    ModelSafety(crate::palw_tb1::mad2_admission::control::Control),
    CommonOpening(Box<AdmissionProposal>, crate::palw_tb1::mad2_admission::registration::RegistrationOpening),
    CommonDecision(Box<AdmissionDecision>),
    CommonConflict(Box<AdmissionDecision>),
    AdmissionBallot { vote: VerifiedBallot, track_generation: bool },
    CommonRecovery(Box<crate::palw_tb1::common_rebootstrap::CommonRecoveryReceipt>, Box<stage_capacity::Allocation>, Option<Box<crate::palw_tb1::common_rebootstrap::KeyBoundRecovery>>),
    ShortFreeze(Box<crate::palw_tb1::short_freeze::VerifiedFreeze>),
    CommonDutyKeys(Box<crate::palw_tb1::common_keys::VerifiedCommonDutyKeys>),
    HolderLeaseOpen(Box<HolderLease>),
    HolderLeaseExpire(Hash64),
    Recovery(Box<RecoveryReceipt>),
    CommonJointReady(Box<JointReadyReceipt>, Hash64),
    JointReady(Box<JointReadyReceipt>),
    CommonRoleFreeze(Box<CommonRoleFreeze>),
    CommonHandover(Box<handover::Handover>, Box<stage_capacity::Allocation>),
    CohortAuthorization(Box<handover::authorization::Verified>),
    CommonReleaseConflict(crate::palw_tb1::release_batch_carrier::common_conflict::VerifiedConflict),
    CommonRoleAssignment(Box<CommonRoleAssignment>),
    Preparation(PreparedExecPanelCandidate),
    ExecClose(Moe2ExecCloseReceipt, Option<ExecCloseRoots>, std::collections::BTreeMap<Hash64, Hash64>),
    ExecCertificate(ExecCertificateReceipt),
    Original(Qf1OriginalAdmission),
    SuccessFinal(Fow1SuccessfulFinalV1),
    PanelClose(PanelCloseReceipt, Option<RetainedPanelDraw>),
    PanelCertificate { receipt: PanelCertificateReceipt, draws: Vec<PanelReplayDuty> },
    PanelDraw(PanelReplayDuty),
    PanelApproval(PublishedPanelApproval),
    PanelMismatch(PublishedPanelMismatch),
    MaterialOpened(MaterialCaseOpened),
    MaterialAnswered(MaterialCaseAnswered),
    OpenCertified { ruling: Qf1TerminalRuling, relation: Qf1TerminalRelation, filing: Option<Qf1FilingSource> },
    Open(Qf1TerminalRuling),
    Verdict { block: Hash64, marker: [u8; 64] },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Qf1OriginalVerification {
    AwaitingReplay,
    ReplayApproved,
    Unverified,
}

/// Terminal facts on one selected branch, before mining eligibility and independent Gate C.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Qf1CourtOutcome {
    Pending,
    Unverified,
    Refuted,
    ReplayVerified,
}

pub(super) fn key(kind: u8, digest: &[u8; 64]) -> Vec<u8> {
    let mut key = Vec::with_capacity(65);
    key.push(kind);
    key.extend_from_slice(digest);
    key
}

const HEX64_CLOSE: &[u8] = b"TB1/exec-hex64/";
fn hex64_close_key(close: Hash64, accepted: Hash64) -> Vec<u8> {
    [HEX64_CLOSE, close.as_byte_slice(), accepted.as_byte_slice()].concat()
}

fn attempt_key(attempt: &[u8; 32]) -> Vec<u8> {
    [&[b'T'][..], attempt].concat()
}

fn material_key(original: Hash64, actor: Hash64) -> Vec<u8> {
    let mut key = key(b'M', &original.as_bytes());
    key.extend_from_slice(actor.as_byte_slice());
    key
}

fn mismatch_key(original: Hash64, relation: Qf1TerminalRelation) -> Vec<u8> {
    let mut key = key(b'N', &original.as_bytes());
    key.push(relation.code());
    key
}

/// Undecided proposal history at this state's selected point. A vote consumes
/// the proposal row. Expiry preserves the opening terms for audit and rollback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mad2Undecided {
    Pending(Proposal),
    Expired(Proposal),
}

impl PalwChainStateV2 {
    pub fn mad2_undecided(&self, anchor: Hash64) -> Option<Mad2Undecided> {
        let proposal: Proposal = self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'p', &anchor.as_bytes()))?;
        let daa = self.last_point()?.daa_score;
        Some(if daa < proposal.deadline_exclusive { Mad2Undecided::Pending(proposal) } else { Mad2Undecided::Expired(proposal) })
    }

    pub fn model_burn_receipt(&self, class: Hash64) -> Option<crate::palw_model_pause_v1::carrier::Receipt> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'u', &class.as_bytes()))
    }

    pub fn mad2_open_proposal(&self, anchor: Hash64) -> Option<Proposal> {
        match self.mad2_undecided(anchor)? {
            Mad2Undecided::Pending(proposal) => Some(proposal),
            Mad2Undecided::Expired(_) => None,
        }
    }

    pub fn mad2_latest_quorum(&self, scope: [u8; 64]) -> Option<(Hash64, VerifiedBallot)> {
        let block = self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'g', &scope))?;
        let vote = self.mad2_verified_ballot(block)?;
        (vote.proposal.generation_scope() == scope).then_some((block, vote))
    }

    pub fn mad2_verified_ballot(&self, accepted: Hash64) -> Option<VerifiedBallot> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'q', &accepted.as_bytes()))
    }

    pub fn tb1_recovery_holders_funded(
        &self, holders: &[RecoveryHolder; 4], plan: &RecoveryPlan, daa: u64,
        mut unspent: impl FnMut(&crate::tx::TransactionOutpoint) -> Option<u64>,
    ) -> std::io::Result<bool> {
        let Some(leases)=self.tb1_recovery_lease_backing(holders,plan,daa)? else {return Ok(false)};
        Ok(leases.iter().all(|(lease,collateral)| unspent(&lease.funding.0).is_some_and(|amount| amount>=*collateral)))
    }

    pub fn tb1_recovery_lease_backing(&self,holders:&[RecoveryHolder;4],plan:&RecoveryPlan,daa:u64)
        -> std::io::Result<Option<Vec<(HolderLease,u64)>>> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(None) };
        let mut lots = std::collections::BTreeSet::new();
        let mut reservations = std::collections::BTreeSet::new();
        let mut leases = Vec::with_capacity(holders.len());
        for holder in holders {
            let key = [HOLDER_LEASE_PREFIX, holder.lease.as_byte_slice()].concat();
            let Some(bytes) = route.aux.get(&(TABLE, key)) else { return Ok(None) };
            let lease: HolderLease = borsh::from_slice(bytes)?;
            if lease.id() != holder.lease || lease.holder_key != holder.key || !lots.insert((lease.funding, lease.lot_index))
                || lease.amount_sompi == 0 || !(lease.from_daa..lease.until_exclusive_daa).contains(&daa)
                || plan.rounds.iter().any(|round| round.deadline_exclusive_daa > lease.until_exclusive_daa)
                || lease.communication_keys.contains(&Hash64::default())
                || lease.communication_keys.iter().collect::<std::collections::BTreeSet<_>>().len() != 3
                || lease.control_reservations.iter().any(|id| *id == Hash64::default() || !reservations.insert(*id))
            { return Ok(None); }
            let Some(collateral) = self.tb1_holder_lease_collateral(holder.lease, &lease) else { return Ok(None) };
            leases.push((lease, collateral));
        }
        Ok(Some(leases))
    }

    pub fn tb1_holder_lease_collateral(&self, id: Hash64, lease: &HolderLease) -> Option<u64> {
        let bond = self.bond(&lease.funding)?;
        let lot = self.bmr1_lot(lease.funding, lease.lot_index)?;
        let source = self.bmr1_source(lease.funding)?;
        if !matches!(bond.status, PalwBondStatusV2::Active) || bond.operator_id != lease.owner
            || source.owner != lease.owner || source.funding != lease.funding || source.sequence < lease.lot_index
            || lot.purpose != crate::palw_bmr1::Purpose::Tb1Holder || lot.model != id
            || lot.funding != lease.funding || lot.index != lease.lot_index || lot.owner != lease.owner
            || !lot.held || lot.remaining != lease.amount_sompi || source.reserved < lot.remaining
            || source.reserved > bond.collateral
        { return None; }
        Some(bond.collateral)
    }

    pub fn tb1_stage_reservation(&self, assignment: Hash64) -> std::io::Result<Option<stage_capacity::Reservation>> {
        let key = [stage_capacity::RECORD, assignment.as_byte_slice()].concat();
        self.kernel_route.as_ref().and_then(|route| route.aux.get(&(TABLE, key)))
            .map(|bytes| borsh::from_slice(bytes)).transpose()
    }

    pub(crate) fn tb1_open_stage_assignments(&self) -> std::io::Result<Vec<Hash64>> {
        self.kernel_route.as_ref().and_then(|route| route.aux.get(&(TABLE, stage_capacity::ACTIVE.to_vec())))
            .map(|bytes| borsh::from_slice(bytes)).transpose().map(Option::unwrap_or_default)
    }

    pub(crate) fn tb1_stage_has_open_case(&self, assignment: Hash64) -> bool {
        let prefix = [super::bmr1::common_tb1::OPEN_CASE, assignment.as_byte_slice()].concat();
        self.kernel_route.as_ref().and_then(|route| route.aux.range((TABLE, prefix.clone())..).next())
            .is_some_and(|((table, key), _)| *table == TABLE && key.starts_with(&prefix))
    }

    pub fn tb1_cohort_certificate(&self, assignment: Hash64) -> std::io::Result<Option<Vec<u8>>> {
        self.kernel_route.as_ref().and_then(|route| route.aux.get(&(TABLE, public_key(COHORT_CERTIFICATE, assignment))))
            .map(|bytes| borsh::from_slice(bytes)).transpose()
    }

    pub fn tb1_initial_successor_keys(&self, assignment: Hash64) -> std::io::Result<Option<[Hash64; 4]>> {
        self.kernel_route.as_ref().and_then(|route| route.aux.get(&(TABLE, public_key(INITIAL_SUCCESSOR_KEYS, assignment))))
            .map(|bytes| borsh::from_slice(bytes)).transpose()
    }

    pub fn tb1_common_initial_recovery(&self) -> std::io::Result<Option<crate::palw_tb1::common_rebootstrap::CommonRecoveryReceipt>> {
        self.kernel_route.as_ref().and_then(|route| route.aux.get(&(TABLE, COMMON_RECOVERY_KEY.to_vec())))
            .map(|bytes| borsh::from_slice(bytes)).transpose()
    }

    pub fn tb1_common_key_point(&self, assignment: Hash64, seat: u8) -> std::io::Result<Option<(Hash64, u64)>> {
        self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, common_key_point_row(assignment, seat))))
            .map(|bytes| borsh::from_slice(bytes)).transpose()
    }

    pub fn tb1_common_duty_keys(&self, assignment: Hash64, seat: u8) -> std::io::Result<Option<crate::palw_tb1::common_keys::CommonDutyKeyBinding>> {
        let key = common_keys_row(assignment, seat);
        let Some(bytes) = self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, key))) else { return Ok(None) };
        let binding: crate::palw_tb1::common_keys::CommonDutyKeyBinding = borsh::from_slice(bytes)?;
        if binding.assignment != assignment || binding.seat != seat { return Err(std::io::Error::other("invalid TB1 duty key index")); }
        Ok(Some(binding))
    }

    pub fn tb1_holder_lease(&self, id: Hash64) -> std::io::Result<Option<HolderLease>> {
        let row = [HOLDER_LEASE_PREFIX, id.as_byte_slice()].concat();
        let Some(bytes) = self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, row))) else { return Ok(None) };
        let lease: HolderLease = borsh::from_slice(bytes)?;
        if lease.id() != id { return Err(std::io::Error::other("invalid TB1 holder lease row")); }
        Ok(Some(lease))
    }

    /// Visit every active, ledger-backed lease covering the requested duty window
    /// in canonical lease-ID byte order. A ROLE freeze also needs native UTXO
    /// backing and its adopted schedule, capacity and ranking policy.
    pub fn visit_tb1_role_leases(
        &self,
        duty_from: u64,
        duty_until_exclusive: u64,
        mut visit: impl FnMut(Hash64, &HolderLease, u64) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        let mut after = None;
        loop {
            after = self.visit_tb1_role_lease_page(duty_from, duty_until_exclusive, after, &mut visit)?;
            if after.is_none() { return Ok(()); }
        }
    }

    /// Bound work by inspected ledger rows, including expired and ineligible leases.
    pub fn visit_tb1_role_lease_page(
        &self, duty_from: u64, duty_until_exclusive: u64, after: Option<Hash64>,
        mut visit: impl FnMut(Hash64, &HolderLease, u64) -> std::io::Result<()>,
    ) -> std::io::Result<Option<Hash64>> {
        use std::ops::Bound::{Excluded, Included, Unbounded};
        let point = self.last_point().ok_or_else(|| std::io::Error::other("missing ROLE selection point"))?;
        if duty_from < point.daa_score || duty_from >= duty_until_exclusive {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid ROLE duty window"));
        }
        let Some(route) = self.kernel_route.as_ref() else { return Ok(None) };
        let start = after.map_or_else(|| Included((TABLE, HOLDER_LEASE_PREFIX.to_vec())), |id| {
            Excluded((TABLE, [HOLDER_LEASE_PREFIX, id.as_byte_slice()].concat()))
        });
        let mut rows = route.aux.range((start, Unbounded))
            .take_while(|((table, key), _)| *table == TABLE && key.starts_with(HOLDER_LEASE_PREFIX)).peekable();
        let mut last = None;
        for ((_, key), bytes) in rows.by_ref().take(32) {
            let lease: HolderLease = borsh::from_slice(bytes)?;
            let id = lease.id();
            if &key[HOLDER_LEASE_PREFIX.len()..] != id.as_byte_slice() {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "inconsistent ROLE lease ID"));
            }
            last = Some(id);
            if lease.from_daa <= duty_from && lease.until_exclusive_daa >= duty_until_exclusive
                && let Some(collateral) = self.tb1_holder_lease_collateral(id, &lease)
            {
                visit(id, &lease, collateral)?;
            }
        }
        Ok(if rows.peek().is_some() { last } else { None })
    }

    pub fn tb1_expired_unused_lease(&self, id: Hash64, daa: u64) -> std::io::Result<Option<HolderLease>> {
        let Some(lease) = self.tb1_holder_lease(id)? else { return Ok(None) };
        if daa < lease.until_exclusive_daa || self.tb1_initial_recovery()?.is_some_and(|r| r.holders.iter().any(|h| h.lease == id)) {
            return Ok(None);
        }
        Ok(Some(lease))
    }

    /// Accepted evidence block for the first proven ROLE double release by this seat.
    pub fn tb1_common_release_conflict(&self, assignment: Hash64, seat: u8) -> std::io::Result<Option<Hash64>> {
        let k = [b"TB1/common-release-conflict/v1/".as_slice(), assignment.as_byte_slice(), &[seat]].concat();
        self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, k))).map(|v| borsh::from_slice(v)).transpose()
    }

    pub fn tb1_current_common_handover(&self) -> std::io::Result<Option<Hash64>> {
        self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, handover::CURRENT.to_vec())))
            .map(|v| borsh::from_slice(v)).transpose()
    }

    /// The signature-independent identity of the key material authorized for this assignment.
    pub fn tb1_cohort_authority(&self, assignment: Hash64) -> std::io::Result<Option<Hash64>> {
        let key = public_key(handover::authorization::AUTHORITY, assignment);
        self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, key))).map(|v| borsh::from_slice(v)).transpose()
    }

    /// Each certified predecessor has one successor slot. Retain the new assignment, cohort and inclusion point.
    pub fn tb1_cohort_successor(&self, parent_authority: Hash64) -> std::io::Result<Option<[Hash64; 3]>> {
        let key = public_key(handover::authorization::SUCCESSOR, parent_authority);
        self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, key))).map(|v| borsh::from_slice(v)).transpose()
    }

    pub fn tb1_common_handover(&self, round: Hash64) -> std::io::Result<Option<handover::Handover>> {
        let k = [handover::RECORD, round.as_byte_slice()].concat();
        self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, k))).map(|v| borsh::from_slice(v)).transpose()
    }

    /// Certificate block, original close and freeze commitment on this branch.
    pub fn tb1_short_freeze(&self, round: Hash64) -> std::io::Result<Option<[Hash64; 3]>> {
        self.kernel_route.as_ref().and_then(|route| route.aux.get(&(TABLE, public_key(crate::palw_tb1::short_freeze::TAG, round))))
            .map(|bytes| borsh::from_slice(bytes)).transpose()
    }

    pub fn tb1_common_role_freeze(&self, round: Hash64) -> std::io::Result<Option<CommonRoleFreeze>> {
        self.kernel_route.as_ref().and_then(|route| route.aux.get(&(TABLE, public_key(COMMON_ROLE_FREEZE, round))))
            .map(|bytes| borsh::from_slice(bytes)).transpose()
    }

    pub fn tb1_common_role_assignment(&self, round: Hash64) -> std::io::Result<Option<CommonRoleAssignment>> {
        self.kernel_route.as_ref().and_then(|route| route.aux.get(&(TABLE, public_key(COMMON_ROLE_ASSIGNMENT, round))))
            .map(|bytes| borsh::from_slice(bytes)).transpose()
    }

    pub fn tb1_common_joint_ready(&self, assignment: Hash64) -> std::io::Result<Option<JointReadyReceipt>> {
        let k = [COMMON_JOINT_READY, assignment.as_byte_slice()].concat();
        self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, k))).map(|bytes| borsh::from_slice(bytes)).transpose()
    }

    pub fn tb1_successor_joint_ready(&self) -> std::io::Result<Option<JointReadyReceipt>> {
        self.kernel_route.as_ref().and_then(|route| route.aux.get(&(TABLE, TB1_JOINT_READY.to_vec())))
            .map(|bytes| borsh::from_slice(bytes)).transpose()
    }

    /// Commit the complete qualified cuts and the purpose-specific capacity
    /// references from the original four leases. Resolving actual capacity is
    /// a separate prerequisite to recording PREPARED.
    pub fn tb1_successor_qualification_roots(
        &self, recovery: &RecoveryReceipt, ready: &JointReadyReceipt,
    ) -> std::io::Result<[[u8; 64]; 2]> {
        use sha3::{Digest, Sha3_512};
        let invalid = |msg| std::io::Error::new(std::io::ErrorKind::InvalidData, msg);
        if !ready.matches_recovery(recovery) {
            return Err(invalid("joint Ready differs from recovery"));
        }
        let mut resources = [Sha3_512::new(), Sha3_512::new()];
        for (hash, cut) in resources.iter_mut().zip(&ready.rounds) {
            hash.update(b"MISAKA/TB1/testnet12/lease-resources/v1");
            hash.update(cut.round.as_byte_slice());
        }
        let daa = self.last_point().ok_or_else(|| invalid("missing selected state point"))?.daa_score;
        let leases = self.tb1_recovery_lease_backing(&recovery.holders, &recovery.plan, daa)?
            .ok_or_else(|| invalid("successor lease lots or capacity references unavailable"))?;
        for (holder, (lease, _)) in recovery.holders.iter().zip(leases) {
            for (i, hash) in resources.iter_mut().enumerate() {
                hash.update(holder.lease.as_byte_slice());
                hash.update(lease.control_reservations[i].as_byte_slice());
            }
        }
        let mut roots = [[0; 64]; 2];
        for ((root, cut), resource) in roots.iter_mut().zip(&ready.rounds).zip(resources) {
            *root = Sha3_512::new().chain_update(b"MISAKA/TB1/testnet12/qualification/v1")
                .chain_update(borsh::to_vec(cut)?).chain_update(resource.finalize()).finalize().into();
        }
        Ok(roots)
    }

    /// The two snapshots are the selected parents of EXEC close and preparation.
    /// The preparation block itself may record the joint Ready cuts.
    pub fn tb1_qualified_at_preparation(
        &self, recovery: &RecoveryReceipt, preparation: Hash64, preparation_parent: &Self,
        rounds: &crate::palw_tb1::qualification::QualifiedExecPanel,
    ) -> std::io::Result<bool> {
        let Some(ready) = self.tb1_successor_joint_ready()? else { return Ok(false) };
        let expected = crate::palw_tb1::qualification::SuccessorExecPanelQualification::from_ready(preparation_parent, recovery, &ready)?;
        if expected.rounds().commitment() != rounds.commitment() {
            return Ok(false);
        }
        if ready.block == preparation {
            return Ok(preparation_parent.last_point().is_some_and(|p| p.block == ready.parent));
        }
        Ok(preparation_parent.tb1_successor_joint_ready()?.is_some_and(|earlier| earlier.block == ready.block))
    }

    pub fn tb1_initial_recovery(&self) -> std::io::Result<Option<RecoveryReceipt>> {
        self.kernel_route.as_ref()
            .and_then(|route| route.aux.get(&(TABLE, TB1_RECOVERY_KEY.to_vec())))
            .map(|bytes| borsh::from_slice(bytes))
            .transpose()
    }

    pub fn mad2_admission_authority(&self) -> Option<AdmissionAuthorityReceipt> {
        self.kernel_route.as_ref()?.aux_row(TABLE, MAD2_AUTHORITY_KEY)
    }

    pub fn tb1_hex64_descriptor(&self, close: Hash64, accepted: Hash64) -> Option<Hash64> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &hex64_close_key(close, accepted))
    }

    pub fn tb1_exec_certificate(&self, close: Hash64) -> Option<ExecCertificateReceipt> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'S', &close.as_bytes()))
    }

    pub fn tb1_certified_exec(&self, tip: Hash64, close: Hash64) -> Option<(Moe2ExecCloseReceipt, ExecCertificateReceipt)> {
        if self.last_point()?.block != tip {
            return None;
        }
        let receipt = self.tb1_exec_close_receipt(close)?;
        let certificate = self.tb1_exec_certificate(close)?;
        (receipt.block == close && certificate.close == close && receipt.freeze_id == certificate.freeze_id)
            .then_some((receipt, certificate))
    }

    pub fn tb1_pending_exec_roots(&self, close: Hash64) -> Option<ExecCloseRoots> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'e', &close.as_bytes()))
    }

    pub fn tb1_exec_close_receipt(&self, block: Hash64) -> Option<Moe2ExecCloseReceipt> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'E', &block.as_bytes()))
    }

    pub fn tb1_panel_certificate(&self, close: Hash64) -> Option<PanelCertificateReceipt> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'B', &close.as_bytes()))
    }

    /// Read both accepted publications for an EXEC close from one selected
    /// state. Certificate carriers or local release files alone do not qualify.
    pub fn tb1_certificate_pair(&self, exec_close: Hash64) -> Option<(Hash64, Hash64, Hash64)> {
        let tip = self.last_point()?.block;
        let (_, exec) = self.tb1_certified_exec(tip, exec_close)?;
        let route = self.kernel_route.as_ref()?;
        route.aux.range((TABLE, vec![b'B'])..(TABLE, vec![b'C'])).find_map(|((_, k), _)| {
            let close = Hash64::from_bytes(k.get(1..)?.try_into().ok()?);
            let receipt = self.tb1_panel_close(close)?;
            let panel = self.tb1_panel_certificate(close)?;
            (receipt.block == close && receipt.exec_close == exec_close && receipt.exec_certificate == exec.certificate()
                && panel.close == close && panel.freeze_id == receipt.closure.commitment(receipt.parent))
                .then_some((exec.certificate(), close, panel.certificate()))
        })
    }

    pub fn tb1_panel_draw_inputs(&self, close: Hash64) -> Option<RetainedPanelDraw> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'h', &close.as_bytes()))
    }

    pub fn tb1_panel_close(&self, block: Hash64) -> Option<PanelCloseReceipt> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'C', &block.as_bytes()))
    }

    /// The bootstrap profile has a single preparation height on the selected chain.
    /// Read its retained row by prefix, bounded independently of chain age.
    pub fn tb1_bootstrap_prepared_block(&self, tip: Hash64, plan: Hash64) -> std::io::Result<Option<Hash64>> {
        if self.last_point().map(|p| p.block) != Some(tip) {
            return Err(std::io::ErrorKind::WouldBlock.into());
        }
        let Some(route) = self.kernel_route.as_ref() else { return Ok(None) };
        let rows = route.aux.range((TABLE, key(b'P', &[0; 64]))..=(TABLE, key(b'P', &[255; 64])));
        // Long market-migration keys share the first byte. Bound the diagnostic
        // work and report unavailable if the scan cannot establish absence.
        const MAX_PROBE_ROWS: usize = 128;
        for (index, ((_, row_key), _)) in rows.enumerate() {
            if index == MAX_PROBE_ROWS {
                return Err(std::io::Error::other("TB1 preparation diagnostic row budget exceeded"));
            }
            let Ok(digest) = <[u8; 64]>::try_from(&row_key[1..]) else { continue };
            let block = Hash64::from_bytes(digest);
            let (exec, panel) = self.tb1_exec_panel_preparation(block, tip)
                .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid retained TB1 preparation"))?;
            if exec.round().schedule_id == plan.as_bytes() && panel.round().schedule_id == plan.as_bytes() {
                return Ok(Some(block));
            }
        }
        Ok(None)
    }

    fn common_prepared_row(&self, block: Hash64) -> std::io::Result<Option<[Hash64; 3]>> {
        let key = [COMMON_PREPARED, block.as_byte_slice()].concat();
        self.kernel_route.as_ref().and_then(|route| route.aux.get(&(TABLE, key)))
            .map(|bytes| borsh::from_slice(bytes)).transpose()
    }

    pub fn tb1_common_preparation_assignment(&self, block: Hash64) -> Option<Hash64> {
        self.common_prepared_row(block).ok().flatten().map(|row| row[0])
    }

    pub fn tb1_common_prepared_epoch(&self, block: Hash64) -> std::io::Result<Option<crate::palw_tb1::vss_public::successor_ready::CommonVssEpoch>> {
        use crate::palw_tb1::vss_public::successor_ready::CommonVssEpoch;
        let Some([assignment, role, _]) = self.common_prepared_row(block)? else { return Ok(None) };
        let epoch = CommonVssEpoch::for_role_round(self, role)?.filter(|e| e.assignment == assignment)
            .ok_or_else(|| std::io::Error::other("lost common PREPARED assignment"))?;
        Ok(Some(epoch))
    }

    /// Common holder keys and Ready cuts keep their native signature suite.
    /// Historical bootstrap rows are decoded only by their original decoder.
    pub fn tb1_prepared_mining_pair(&self, block: Hash64, parent: Hash64)
        -> std::io::Result<Option<crate::palw_tb1::qualification::QualifiedExecPanel>> {
        use crate::palw_tb1::qualification::QualifiedExecPanel;
        if self.last_point().is_none_or(|point| point.block != parent) { return Ok(None); }
        if let Some(epoch) = self.tb1_common_prepared_epoch(block)? {
            let ready = self.tb1_common_joint_ready(epoch.assignment)?
                .filter(|ready| ready.block == block).ok_or_else(|| std::io::Error::other("missing common PREPARED cuts"))?;
            let rounds = QualifiedExecPanel::from_common_ready(self, &epoch, &ready)?;
            if self.common_prepared_row(block)?.is_none_or(|row| row[2].as_bytes() != rounds.commitment()) {
                return Err(std::io::Error::other("common PREPARED roots differ from native marker"));
            }
            return Ok(Some(rounds));
        }
        let Some((exec, panel)) = self.tb1_exec_panel_preparation(block, parent) else { return Ok(None) };
        QualifiedExecPanel::new(exec.round(), &exec.qualification(), panel.round(), &panel.qualification()).map(Some)
    }

    pub fn tb1_exec_panel_preparation(&self, block: Hash64, selected_parent: Hash64) -> Option<(PreparedTb1Round, PreparedTb1Round)> {
        if self.last_point()?.block != selected_parent {
            return None;
        }
        let rounds: RetainedExecPanelPreparation = self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'P', &block.as_bytes()))?;
        rounds.restore()
    }

    pub fn qf1_panel_draw(&self, original: Hash64) -> Option<PanelReplayDuty> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'D', &original.as_bytes()))
    }

    /// Page over receipt rows, including before the associated PANEL draw exists.
    pub fn qf1_live_original_page(&self, after: Option<Hash64>) -> std::io::Result<(Vec<(Hash64, Hash64)>, Option<Hash64>)> {
        use std::ops::Bound::{Excluded, Included};
        let Some(route) = self.kernel_route.as_ref() else { return Ok((Vec::new(), None)) };
        let daa = self.last_point().ok_or(std::io::ErrorKind::InvalidData)?.daa_score;
        let low = after.map_or_else(|| Included((TABLE, vec![b'R'])), |id| Excluded((TABLE, key(b'R', &id.as_bytes()))));
        let mut rows = route.aux.range((low, Excluded((TABLE, vec![b'S'])))).peekable();
        let mut result = Vec::new();
        let mut last = None;
        for ((_, key), bytes) in rows.by_ref().take(64) {
            let claim = Hash64::from_bytes(key[1..].try_into().map_err(|_| std::io::ErrorKind::InvalidData)?);
            let (block, deadline): (Hash64, u64) = borsh::from_slice(bytes)?;
            if daa < deadline { result.push((claim, block)); }
            last = Some(claim);
        }
        Ok((result, if rows.peek().is_some() { last } else { None }))
    }

    fn material_duty_available(&self, draw: &PanelReplayDuty, actor: Hash64, daa: u64) -> bool {
        daa < draw.deadline && draw.selected.contains(&actor) && !self.qf1_material_request_exists(draw.original, actor)
            && !self.qf1_court_status(draw.original).refuted
    }

    pub fn qf1_material_duties(&self, actor: Hash64, after: Option<Hash64>, limit: usize)
        -> std::io::Result<crate::palw_tb1::panel_reply_carrier::PanelMaterialDuties>
    {
        use std::ops::Bound::{Excluded, Included};
        use crate::palw_tb1::panel_reply_carrier::PanelMaterialDuties;
        if !(1..=64).contains(&limit) {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "QF1 draw scan limit outside 1..=64"));
        }
        let mut page = PanelMaterialDuties::default();
        let Some(route) = self.kernel_route.as_ref() else { return Ok(page) };
        let daa = self.last_point().ok_or(std::io::ErrorKind::InvalidData)?.daa_score;
        let low = after.map_or_else(|| Included((TABLE, vec![b'D'])), |id| Excluded((TABLE, key(b'D', &id.as_bytes()))));
        let mut rows = route.aux.range((low, Excluded((TABLE, vec![b'E'])))).peekable();
        for ((_, key), bytes) in rows.by_ref().take(limit) {
            let draw: PanelReplayDuty = borsh::from_slice(bytes)?;
            if key.get(1..) != Some(draw.original.as_byte_slice()) || self.qf1_original_receipt(draw.original) != Some((draw.original_block, draw.deadline)) {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "inconsistent selected QF1 draw"));
            }
            page.next_after = Some(draw.original);
            if self.material_duty_available(&draw, actor, daa) { page.draws.push(draw); }
        }
        if rows.peek().is_none() { page.next_after = None; }
        Ok(page)
    }

    /// Find the selected actor's unused material request on an indexed EXEC slot.
    /// The slot has at most one admitted Original; seek directly to its intake row.
    pub fn qf1_material_duty_for_slot(&self, close: Hash64, slot: u64, actor: Hash64) -> std::io::Result<Option<PanelReplayDuty>> {
        let Some(mut prefix) = self.qf1_panel_intake_prefix(close) else { return Ok(None) };
        prefix.extend_from_slice(&slot.to_be_bytes());
        let malformed = || std::io::Error::new(std::io::ErrorKind::InvalidData, "inconsistent selected QF1 intake");
        let route = self.kernel_route.as_ref().ok_or_else(malformed)?;
        let mut rows = route.aux.range((TABLE, prefix.clone())..)
            .take_while(|((table, key), _)| *table == TABLE && key.starts_with(&prefix));
        let Some(((_, key), bytes)) = rows.next() else { return Ok(None) };
        if rows.next().is_some() { return Err(malformed()); }
        let original = Hash64::from_bytes(key[prefix.len()..].try_into().map_err(|_| malformed())?);
        let intake: Qf1PanelOriginal = borsh::from_slice(bytes)?;
        let Some(draw) = self.qf1_panel_draw(original) else { return Ok(None) };
        if draw.original != original || (draw.original_block, draw.deadline) != (intake.original_block, intake.deadline)
            || self.qf1_original_receipt(original) != Some((draw.original_block, draw.deadline)) {
            return Err(malformed());
        }
        Ok(self.material_duty_available(&draw, actor, self.last_point().ok_or_else(malformed)?.daa_score).then_some(draw))
    }

    pub fn qf1_panel_reply_for_candidate(
        &self,
        chain: [u8; 64],
        original: Hash64,
        selected_parent: Hash64,
        candidate: &crate::block::Block,
    ) -> Option<PublishedPanelApproval> {
        self.qf1_bound_panel_draw(chain, original, selected_parent)?.verify_bound_replies(selected_parent, candidate).ok()
    }

    pub fn qf1_panel_reply_marker(
        &self, chain: [u8; 64], original: Hash64, parent: Hash64, candidate: &crate::block::Block,
    ) -> Option<[u8; 64]> {
        self.qf1_bound_panel_draw(chain, original, parent)?.signed_reply_marker(candidate).ok()
    }

    /// Block that carried the verified PANEL replies for this Original.
    pub fn qf1_panel_approval_block(&self, original: Hash64) -> Option<Hash64> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'A', &original.as_bytes()))
    }

    pub fn qf1_original_verification(&self, original: Hash64) -> Option<Qf1OriginalVerification> {
        self.qf1_original_verification_at(original, self.last_point()?.daa_score)
    }

    pub(super) fn qf1_original_verification_at(&self, original: Hash64, daa: u64) -> Option<Qf1OriginalVerification> {
        let route = self.kernel_route.as_ref()?;
        let (_, deadline): (Hash64, u64) = route.aux_row(TABLE, &key(b'R', &original.as_bytes()))?;
        if daa >= deadline && self.qf1_court_holds_open(original, &self.qf1_court_status(original)) {
            return Some(Qf1OriginalVerification::Unverified);
        }
        if self.qf1_panel_approval_block(original).is_some() {
            return Some(Qf1OriginalVerification::ReplayApproved);
        }
        Some(if daa < deadline { Qf1OriginalVerification::AwaitingReplay } else { Qf1OriginalVerification::Unverified })
    }

    /// Evaluate closure against the current state's DAA score. The receipt,
    /// signed replay, and Court rows already commit the data for this read.
    pub fn qf1_court_outcome(&self, original: Hash64) -> Option<Qf1CourtOutcome> {
        self.qf1_court_outcome_at(original, self.last_point()?.daa_score)
    }

    pub(crate) fn qf1_court_outcome_at(&self, original: Hash64, daa: u64) -> Option<Qf1CourtOutcome> {
        let (_, deadline) = self.qf1_original_receipt(original)?;
        let status = self.qf1_court_status(original);
        if status.refuted {
            return Some(Qf1CourtOutcome::Refuted);
        }
        if daa < deadline {
            return Some(Qf1CourtOutcome::Pending);
        }
        if self.qf1_court_holds_open(original, &status) || self.qf1_panel_approval_block(original).is_none() {
            return Some(Qf1CourtOutcome::Unverified);
        }
        Some(Qf1CourtOutcome::ReplayVerified)
    }

    pub fn qf1_original_receipt(&self, original: Hash64) -> Option<(Hash64, u64)> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'R', &original.as_bytes()))
    }

    /// Verified producer of the Original admitted from this exact block.
    pub fn qf1_original_producer(&self, original: Hash64, block: Hash64) -> Option<PalwBondKeyV2> {
        if self.qf1_original_receipt(original)?.0 != block {
            return None;
        }
        self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'b', &original.as_bytes()))
    }

    pub fn qf1_final_work_owner(&self, work: Hash64) -> Option<Hash64> {
        let route = self.kernel_route.as_ref()?;
        let key = key(b'W', &work.as_bytes());
        route.aux_row::<(Hash64, u64)>(TABLE, &key).map(|(owner, _)| owner).or_else(|| route.aux_row(TABLE, &key))
    }

    pub(crate) fn qf1_settled_at_final(&self, work: Hash64) -> Option<u64> {
        self.kernel_route.as_ref()?.aux_row::<(Hash64, u64)>(TABLE, &key(b'W', &work.as_bytes())).map(|(_, count)| count)
    }

    pub fn qf1_final_attempt_owner(&self, attempt: &[u8; 32]) -> Option<Hash64> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &attempt_key(attempt))
    }

    fn qf1_panel_intake_prefix(&self, close: Hash64) -> Option<Vec<u8>> {
        let cert = self.tb1_exec_certificate(close)?;
        let prefix = key(b'I', &close.as_bytes());
        let indexed: Hash64 = self.kernel_route.as_ref()?.aux_row(TABLE, &prefix)?;
        (indexed == cert.certificate()).then_some(prefix)
    }

    pub fn qf1_panel_intake_slot_matches(&self, close: Hash64, slot: u64, claim: Hash64, block: Hash64) -> bool {
        let Some(mut key) = self.qf1_panel_intake_prefix(close) else { return false };
        key.extend_from_slice(&slot.to_be_bytes());
        key.extend_from_slice(claim.as_byte_slice());
        self.kernel_route.as_ref().and_then(|route| route.aux_row::<Qf1PanelOriginal>(TABLE, &key))
            .is_some_and(|row| row.original_block == block)
    }

    pub(crate) fn qf1_panel_slot_admitted(&self, close: Hash64, slot: u64) -> bool {
        let Some(mut key) = self.qf1_panel_intake_prefix(close) else { return false };
        let Some(route) = self.kernel_route.as_ref() else { return false };
        key.extend_from_slice(&slot.to_be_bytes());
        route.aux.range((TABLE, key.clone())..).next().is_some_and(|((table, row), _)| *table == TABLE && row.starts_with(&key))
    }

    /// Stream admitted submissions for one certified close in slot/claim
    /// order, from the exact parent of the proposed PANEL cut. A second
    /// distinct claim on a slot cannot overwrite the earlier submission.
    /// Older certificates without an index marker have no indexed view.
    pub fn qf1_panel_intake(
        &self,
        close: Hash64,
        selected_parent: Hash64,
    ) -> Option<impl Iterator<Item = Result<(u64, Hash64, Qf1PanelOriginal), PalwStateV2Error>> + '_> {
        if self.last_point()?.block != selected_parent {
            return None;
        }
        let route = self.kernel_route.as_ref()?;
        let prefix = self.qf1_panel_intake_prefix(close)?;
        let mut first = prefix.clone();
        first.extend_from_slice(&0u64.to_be_bytes());
        Some(route.aux.range((TABLE, first)..).take_while(move |((table, key), _)| *table == TABLE && key.starts_with(&prefix)).map(
            |((_, key), bytes)| {
                let malformed = || PalwStateV2Error::DeltaMismatch("invalid QF1 PANEL intake row");
                let (slot, original) = key[65..].split_first_chunk::<8>().ok_or_else(malformed)?;
                let original = Hash64::from_bytes(original.try_into().map_err(|_| malformed())?);
                let admitted = borsh::from_slice(bytes).map_err(|_| malformed())?;
                Ok((u64::from_be_bytes(*slot), original, admitted))
            },
        ))
    }

    pub fn qf1_first_refutation(&self, original: Hash64) -> Option<Qf1RefutationReceipt> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'F', &original.as_bytes()))
    }

    pub fn qf1_terminal_verdict_pending(&self, marker: &[u8; 64], daa: u64) -> bool {
        self.kernel_route
            .as_ref()
            .and_then(|route| route.aux_row::<Qf1TerminalRuling>(TABLE, &key(b'V', marker)))
            .is_some_and(|ruling| daa < ruling.deadline)
    }

    pub fn qf1_material_request_exists(&self, original: Hash64, actor: Hash64) -> bool {
        self.kernel_route.as_ref().is_some_and(|route| route.aux.contains_key(&(TABLE, material_key(original, actor))))
    }

    pub fn qf1_pending_material_case(&self, original: Hash64, actor: Hash64) -> std::io::Result<Option<PanelMaterialCase>> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(None) };
        let Some(bytes) = route.aux.get(&(TABLE, material_key(original, actor))) else { return Ok(None) };
        if bytes.len() == 80 {
            let _: (Hash64, u64, u64) = borsh::from_slice(bytes)?;
            return Ok(None);
        }
        let case: PanelMaterialCase = borsh::from_slice(bytes)?;
        let daa = self.last_point().ok_or(std::io::ErrorKind::InvalidData)?.daa_score;
        Ok((case.pending && daa < case.deadline && !self.qf1_court_status(original).refuted).then_some(case))
    }

    /// Check a request in the committed state at the prospective carrier's DAA.
    pub fn qf1_pending_material_case_at(
        &self, original: Hash64, actor: Hash64, daa: u64,
    ) -> std::io::Result<Option<PanelMaterialCase>> {
        Ok(self.qf1_pending_material_case(original, actor)?.filter(|case| daa < case.deadline))
    }

    /// Selected request block for a fulfilled shared position. Older seat requests
    /// retain their individual keys and continue to use the historical reply path.
    pub fn qf1_public_answer_request(
        &self, original: Hash64, record: crate::palw_tb1::panel_material::PublicEndRecord,
    ) -> Option<Hash64> {
        let bytes = self.kernel_route.as_ref()?.aux.get(&(TABLE, material_key(original, record.request_key(original))))?;
        if bytes.len() == 80 {
            let (request, from_end, _): (Hash64, u64, u64) = borsh::from_slice(bytes).ok()?;
            return (from_end == record as u64).then_some(request);
        }
        let case: PanelMaterialCase = borsh::from_slice(bytes).ok()?;
        (!case.pending && case.index.checked_add(record as u64) == Some(case.count)).then_some(case.request)
    }

    pub fn qf1_public_answer_opening<'a>(
        &self, original: Hash64, reply: &'a crate::block::Block, record: crate::palw_tb1::panel_material::PublicEndRecord,
    ) -> Option<(&'a [u8], &'a [u8])> {
        if material_reply_actor(reply)? != record.request_key(original) { return None; }
        self.qf1_answered_trace_opening(original, reply, record as u64)
    }

    pub fn qf1_panel_material_pending(&self, original: Hash64) -> bool {
        let Some(route) = self.kernel_route.as_ref() else { return false };
        let prefix = key(b'M', &original.as_bytes());
        route
            .aux
            .range((TABLE, prefix.clone())..)
            .take_while(|((table, key), _)| *table == TABLE && key.starts_with(&prefix))
            .any(|(_, bytes)| bytes.len() != 80 && borsh::from_slice::<PanelMaterialCase>(bytes).map_or(true, |case| case.pending))
    }

    pub fn qf1_answered_trace_opening<'a>(
        &self, original: Hash64, reply: &'a crate::block::Block, from_end: u64,
    ) -> Option<(&'a [u8], &'a [u8])> {
        let actor = material_reply_actor(reply)?;
        let bytes = self.kernel_route.as_ref()?.aux.get(&(TABLE, material_key(original, actor)))?;
        if bytes.len() == 80 {
            let (request, position, deadline): (Hash64, u64, u64) = borsh::from_slice(bytes).ok()?;
            if position != from_end { return None; }
            return crate::palw_tb1::panel_material::answered_record(reply, original, request, deadline);
        }
        let case = borsh::from_slice(bytes).ok()?;
        crate::palw_tb1::panel_material::answered_opening(reply, original, &case, from_end)
    }

    pub fn qf1_material_reply_marker(&self, original: Hash64, parent: Hash64, candidate: &crate::block::Block) -> Option<[u8; 64]> {
        let (actor, case, descriptor) = self.material_reply_case(original, parent, candidate)?;
        crate::palw_tb1::panel_material::checked_material_reply(original, actor, &case, descriptor, parent, candidate).map(|(_, marker)| marker)
    }

    pub fn qf1_material_reply_for_candidate(
        &self,
        original: Hash64,
        parent: Hash64,
        candidate: &crate::block::Block,
    ) -> Option<MaterialCaseAnswered> {
        let (actor, case, descriptor) = self.material_reply_case(original, parent, candidate)?;
        verify_material_reply(original, actor, &case, descriptor, parent, candidate)
    }

    fn material_reply_case(&self, original: Hash64, parent: Hash64, candidate: &crate::block::Block) -> Option<(Hash64, PanelMaterialCase, Option<Hash64>)> {
        if self.last_point()?.block != parent {
            return None;
        }
        let actor = material_reply_actor(candidate)?;
        let case = self.kernel_route.as_ref()?.aux_row(TABLE, &material_key(original, actor))?;
        Some((actor, case, self.material_trace_descriptor(original)?))
    }

    fn material_trace_descriptor(&self, original: Hash64) -> Option<Option<Hash64>> {
        self.kernel_route.as_ref()?.aux.get(&(TABLE, public_key(WINNER_TRACE_DESCRIPTOR, original)))
            .map(|bytes| borsh::from_slice::<Hash64>(bytes)).transpose().ok()
    }

    /// Review signed material against the request and Trace rules on this branch.
    pub fn qf1_check_material_reply_payload(
        &self, original: Hash64, actor: Hash64, daa: u64, payload: &[u8],
    ) -> std::io::Result<bool> {
        let Some(case) = self.qf1_pending_material_case_at(original, actor, daa)? else { return Ok(false) };
        Ok(self.material_trace_descriptor(original)
            .and_then(|descriptor| case.check_material_payload(actor, descriptor, payload)).is_some())
    }

    pub fn qf1_panel_mismatch_pending(&self, original: Hash64, relation: Qf1TerminalRelation) -> bool {
        self.kernel_route.as_ref().and_then(|route| route.aux_row::<bool>(TABLE, &mismatch_key(original, relation))) == Some(true)
    }

    pub fn qf1_panel_mismatch_for_candidate(
        &self,
        chain: [u8; 64],
        original: Hash64,
        parent: Hash64,
        candidate: &crate::block::Block,
    ) -> Option<PublishedPanelMismatch> {
        let draw = self.qf1_bound_panel_draw(chain, original, parent)?;
        PublishedPanelMismatch::verify(&draw, parent, candidate)
    }

    pub fn qf1_panel_mismatch_marker(
        &self, chain: [u8; 64], original: Hash64, parent: Hash64, candidate: &crate::block::Block,
    ) -> Option<[u8; 64]> {
        let draw = self.qf1_bound_panel_draw(chain, original, parent)?;
        PublishedPanelMismatch::signed_notice(&draw, parent, candidate).map(|(_, message)| message)
    }

    /// Resolve the recorded duty for this Claim, chain and selected parent.
    pub fn qf1_bound_panel_draw(&self, chain: [u8; 64], original: Hash64, parent: Hash64) -> Option<PanelReplayDuty> {
        if self.last_point()?.block != parent {
            return None;
        }
        let draw = self.qf1_panel_draw(original)?;
        (draw.original == original && draw.chain == chain).then_some(draw)
    }

    fn qf1_court_status(&self, original: Hash64) -> CourtStatus {
        self.kernel_route.as_ref().and_then(|route| route.aux_row(TABLE, &key(b'O', &original.as_bytes()))).unwrap_or_default()
    }

    fn qf1_court_holds_open(&self, original: Hash64, status: &CourtStatus) -> bool {
        status.pending != 0
            || self.qf1_panel_material_pending(original)
            || [Qf1TerminalRelation::Stop, Qf1TerminalRelation::End, Qf1TerminalRelation::EarlyEos]
                .into_iter()
                .any(|relation| self.qf1_panel_mismatch_pending(original, relation))
    }

    pub(super) fn qf1_material_obligation_open(&self, original: Hash64) -> bool {
        self.qf1_court_holds_open(original, &self.qf1_court_status(original))
    }

    pub(super) fn winner_material_retained(&self, claim: Hash64, now: u64) -> Result<bool, PalwStateV2Error> {
        if self.qf1_material_obligation_open(claim) || self.claim_lot_pins_material(claim, now)? {
            return Ok(true);
        }
        let Some(route) = self.kernel_route.as_ref() else { return Ok(false) };
        let prefix = key(b'M', &claim.as_bytes());
        for (_, raw) in route.aux.range((TABLE, prefix.clone())..)
            .take_while(|((table, k), _)| *table == TABLE && k.starts_with(&prefix)) {
            if raw.len() == 80 { continue; }
            let case: PanelMaterialCase = borsh::from_slice(raw)
                .map_err(|_| PalwStateV2Error::DeltaMismatch("invalid retained material case"))?;
            if now <= case.deadline { return Ok(true); }
        }
        let Some(raw) = route.aux.get(&(TABLE, super::moe3_award::row(b'r', claim.as_byte_slice()))) else { return Ok(false) };
        let receipt: super::moe3_award::AwardReceipt = borsh::from_slice(raw)
            .map_err(|_| PalwStateV2Error::DeltaMismatch("corrupt winner award receipt"))?;
        receipt.check_conservation().map_err(PalwStateV2Error::DeltaMismatch)?;
        if let Some(liability_until) = super::moe3_award::award_permit_horizon(route, claim, receipt.reservation)
            .map_err(PalwStateV2Error::DeltaMismatch)? {
            if now <= liability_until { return Ok(true); }
        }
        // Once the award and evidence windows close, immutable source, service and
        // award rows retain protected balances. No later plan can create a service right.
        Ok(now <= receipt.deadline || receipt.market_terminal.is_none())
    }

    pub fn qf1_terminal_blocks_award(&self, original: Hash64) -> bool {
        let status = self.qf1_court_status(original);
        status.refuted || self.qf1_court_holds_open(original, &status)
    }
}

/// After the signed slot, award and all material/liability references have
/// closed, keep the original request pointer for lookup and replay exclusion.
pub(super) fn compact_closed_material(
    builder: &mut TransitionBuilder<'_>, claim: Hash64, now: u64,
) -> Result<(), PalwStateV2Error> {
    // The owner checked winner_material_retained before releasing the deadline index.
    let prefix = key(b'M', &claim.as_bytes());
    let mut cursor = std::ops::Bound::Included((TABLE, prefix.clone()));
    while let Some(route) = &builder.state.kernel_route {
        let Some(((t, k), bytes)) = route.aux.range((cursor, std::ops::Bound::Unbounded)).next() else { break };
        if *t != TABLE || !k.starts_with(&prefix) { break; }
        cursor = std::ops::Bound::Excluded((TABLE, k.clone()));
        if k.len() != 129 || bytes.len() == 80 { continue; }
        let case: PanelMaterialCase = borsh::from_slice(bytes).map_err(|_| PalwStateV2Error::DeltaMismatch("corrupt material case"))?;
        if case.pending || now <= case.deadline { continue; }
        let from_end = case.count.checked_sub(case.index).ok_or(PalwStateV2Error::DeltaMismatch("invalid material index"))?;
        let key = k.clone();
        builder.write_kernel_row_encoded_v1(TABLE, &key, Some(&(case.request, from_end, case.deadline)))?;
    }
    Ok(())
}

pub(super) fn fold_model_burns(
    builder: &mut TransitionBuilder<'_>, controls: &[crate::palw_model_pause_v1::carrier::FundedControl],
) -> Result<(), PalwStateV2Error> {
    for control in controls {
        let class = control.receipt.class();
        if builder.state.model_burn_receipt(class) != control.predecessor {
            return Err(PalwStateV2Error::DeltaMismatch("model burn predecessor changed during fee collection"));
        }
        builder.write_kernel_row(TABLE, key(b'u', &class.as_bytes()), Some(borsh::to_vec(&control.receipt).expect("fixed burn receipt")))?;
    }
    Ok(())
}

fn commit_stage_allocation(builder: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2, assignment: Hash64,
    allocation: &stage_capacity::Allocation) -> Result<(), PalwStateV2Error> {
    let mismatch = PalwStateV2Error::DeltaMismatch("stale TB1 stage reservation");
    let reservation = &allocation.reservation;
    if reservation.assignment != assignment || (reservation.accepted_blue, reservation.accepted_daa) != (point.blue_score, point.daa_score)
        || builder.state.tb1_stage_reservation(assignment).map_err(|_| mismatch.clone())?.is_some()
        || builder.state.tb1_open_stage_assignments().map_err(|_| mismatch.clone())? != allocation.prior {
        return Err(mismatch);
    }
    let key = [stage_capacity::RECORD, assignment.as_byte_slice()].concat();
    builder.write_kernel_row_encoded_v1(TABLE, &key, Some(reservation))?;
    builder.write_kernel_row_encoded_v1(TABLE, stage_capacity::ACTIVE, Some(&allocation.next))
}

impl Qf1TerminalUpdate {
    /// Public acceptance is scoped to verified common-duty carriers and to the contract
    /// selected at Original registration. Legacy variants retain their private profile.
    fn eligible_on_testnet(&self, state: &PalwChainStateV2, common: bool, winners: bool, funding: Option<&super::Moe2ExecCloseV1>) -> bool {
        let winner = |claim| state.kernel_route.as_ref().is_some_and(|route|
            route.aux.contains_key(&(TABLE, public_key(WINNER_TRACE_DESCRIPTOR, claim))));
        match self {
            Self::CommonAuthority { .. } | Self::CommonOpening(..) | Self::CommonDecision(_)
            | Self::CommonConflict(_) | Self::CommonRecovery(..) | Self::CommonDutyKeys(_) | Self::ShortFreeze(_)
            | Self::CommonJointReady(..) | Self::CommonRoleFreeze(_) | Self::CommonHandover(..)
            | Self::CommonReleaseConflict(_) | Self::CommonRoleAssignment(_) | Self::CohortAuthorization(_) => common,
            Self::ExecClose(receipt, roots, decisions) => winners && roots.is_some() && !decisions.is_empty()
                && state.tb1_common_preparation_assignment(receipt.preparation).is_some()
                && funding.is_some_and(|batch| batch.block == receipt.block
                    && batch.selected_parent == receipt.selected_parent && batch.all_slots_are_winners()),
            Self::ExecCertificate(receipt) => winners && state.tb1_winner_close_assignment(receipt.close).is_some(),
            Self::PanelClose(receipt, _) => winners && state.tb1_winner_close_assignment(receipt.exec_close).is_some(),
            Self::Original(original) => winners && original.public_final
                && original.panel_intake.as_ref().is_some_and(|intake| intake.winner_reservation.is_some_and(|(reference, _, _)|
                    reference.claim == original.original && reference.slot == intake.slot && reference.close == intake.close
                    && state.tb1_winner_close_assignment(intake.close).is_some())),
            Self::PanelCertificate { receipt, draws } => winners
                && state.tb1_panel_close(receipt.close).is_some_and(|panel| state.tb1_winner_close_assignment(panel.exec_close).is_some())
                && draws.iter().all(|draw| draw.certificate == receipt.certificate && draw.selected.len() == 1 && winner(draw.original)),
            Self::PanelApproval(approval) => winners && winner(approval.original()),
            Self::PanelMismatch(notice) => winners && winner(notice.original),
            Self::MaterialOpened(open) => winners && winner(open.original),
            Self::MaterialAnswered(answer) => winners && winner(answer.original),
            Self::OpenCertified { ruling, .. } => winners && winner(ruling.original),
            Self::Verdict { marker, .. } => winners && state.kernel_route.as_ref()
                .and_then(|route| route.aux_row::<Qf1TerminalRuling>(TABLE, &key(b'V', marker)))
                .is_some_and(|ruling| winner(ruling.original)),
            Self::SuccessFinal(finality) => winners && winner(finality.subject.source.claim),
            _ => false,
        }
    }
}

#[cfg(test)]
#[test]
fn public_fold_rejects_legacy_cases_and_unregistered_claims() {
    let state = PalwChainStateV2::genesis();
    let claim = Hash64::from_bytes([1; 64]);
    let case = Hash64::from_bytes([2; 64]);
    let ruling = Qf1TerminalRuling { original: claim, case, verdict: [3; 64], deadline: 50, refuted: false };
    let legacy = Qf1TerminalUpdate::Open(ruling);
    let unknown_case = Qf1TerminalUpdate::Verdict { block: case, marker: [3; 64] };
    let old_lease = Qf1TerminalUpdate::HolderLeaseExpire(claim);
    let unrelated_exec = Qf1TerminalUpdate::ExecCertificate(ExecCertificateReceipt {
        certificate: case, parent: claim, close: claim, freeze_id: [0; 64], seed: [0; 32],
    });
    let unrelated_panel = Qf1TerminalUpdate::PanelCertificate {
        receipt: PanelCertificateReceipt { certificate: case, parent: claim, close: claim, freeze_id: [0; 64], seed: [0; 32] },
        draws: Vec::new(),
    };
    let unfunded_close = Qf1TerminalUpdate::ExecClose(
        Moe2ExecCloseReceipt { block: case, selected_parent: claim, preparation: claim, freeze_id: [0; 64] },
        None, Default::default(),
    );
    for update in [legacy, unknown_case, old_lease, unrelated_exec, unrelated_panel, unfunded_close] {
        assert!(!update.eligible_on_testnet(&state, false, false, None));
        assert!(!update.eligible_on_testnet(&state, true, true, None));
    }
}

pub(super) fn fold_terminal_court(
    builder: &mut TransitionBuilder<'_>,
    selected_parent: Option<Hash64>,
    point: &PalwBlockContextV2,
    update: Qf1TerminalUpdate,
) -> Result<(), PalwStateV2Error> {
    let mismatch = PalwStateV2Error::DeltaMismatch;
    if !builder.extras.private_moe2_registration
        && !update.eligible_on_testnet(&builder.state, builder.extras.testnet_common_tb1, builder.extras.testnet_winner_contracts, builder.extras.private_moe2_exec_close.as_ref())
    {
        return Err(mismatch("QF1 terminal update outside its active profile"));
    }
    let (ruling, resolves, relation, filing) = match update {
        Qf1TerminalUpdate::Moe3ServicePlan { authority, plan } if builder.extras.private_common_admission => {
            use crate::palw_tb1::mad2_admission::service::PERIOD_DAA;
            if selected_parent != Some(plan.parent) || point.daa_score / PERIOD_DAA + 1 != plan.period
                || builder.state.mad2_admission_authority().map(|a| a.block) != Some(authority)
                || builder.state.read_service_plan(plan.period)?.is_some()
            { return Err(mismatch("MOE3 service plan changed")); }
            return builder.write_kernel_row_encoded_v1(TABLE, &super::moe3_award::row(b'f', &plan.period.to_be_bytes()), Some(&(authority, plan)));
        }
        Qf1TerminalUpdate::CommonOpening(p, opening) if builder.extras.private_common_admission => {
            if opening == crate::palw_tb1::mad2_admission::registration::RegistrationOpening::RegisteredHex64 {
                builder.write_kernel_row_encoded_v1(TABLE, &[super::common_admission::REGISTERED_HEX64_OPENING, p.model.as_byte_slice()].concat(), Some(&point.block))?;
            }
            return super::common_admission::record_opening(builder, point, &p);
        }
        Qf1TerminalUpdate::CommonConflict(vote) if builder.extras.current_protocol_cut.is_some_and(|cut| point.daa_score >= cut) => {
            return super::common_admission::record_conflict(builder, point, &vote);
        }
        Qf1TerminalUpdate::CommonDecision(vote) if builder.extras.private_common_admission => {
            return super::common_admission::record_decision(builder, point, &vote);
        }
        Qf1TerminalUpdate::AdmissionOpening(proposal) => {
            let bytes = borsh::to_vec(&proposal).expect("fixed MAD2 proposal");
            return builder.write_kernel_row(TABLE, key(b'p', &point.block.as_bytes()), Some(bytes));
        }
        Qf1TerminalUpdate::AdmissionBallot { vote, track_generation } => {
            if builder.state.mad2_open_proposal(vote.anchor) != Some(vote.proposal) {
                return Err(mismatch("MAD2 ballot opening unavailable"));
            }
            builder.write_kernel_row(TABLE, key(b'p', &vote.anchor.as_bytes()), None)?;
            if track_generation {
                let scope = vote.proposal.generation_scope();
                let index = key(b'g', &scope);
                let head: Option<Hash64> = builder.state.kernel_route.as_ref().and_then(|route| route.aux_row(TABLE, &index));
                let advance = match head {
                    None => true,
                    Some(_) => builder.state.mad2_latest_quorum(scope)
                        .ok_or_else(|| mismatch("MAD2 generation pointer lost its quorum"))?.1.proposal.generation < vote.proposal.generation,
                };
                if advance {
                    builder.write_kernel_row(TABLE, index, Some(borsh::to_vec(&point.block).expect("fixed MAD2 quorum pointer")))?;
                }
            }
            let bytes = borsh::to_vec(&vote).expect("fixed MAD2 ballot");
            return builder.write_kernel_row(TABLE, key(b'q', &point.block.as_bytes()), Some(bytes));
        }
        Qf1TerminalUpdate::CommonAuthority { receipt, genesis_models } if builder.extras.private_common_admission && receipt.block == point.block => {
            if builder.state.mad2_admission_authority().is_some() { return Ok(()); }
            super::palw_kernel_route_fold_v1::ensure_route_header(builder, point)?;
            for (model, artifact) in genesis_models {
                if builder.extras.current_protocol_cut.is_some_and(|cut| point.daa_score >= cut) {
                    super::moe3_migration::begin_genesis_market(builder, point, model, artifact)?;
                } else {
                    super::common_admission::install_genesis_market(builder, model, artifact)?;
                }
            }
            return builder.write_kernel_row(TABLE, MAD2_AUTHORITY_KEY.to_vec(), Some(borsh::to_vec(&receipt).expect("fixed authority")));
        }
        Qf1TerminalUpdate::AdmissionAuthority(authority) if authority.block == point.block => {
            super::palw_kernel_route_fold_v1::ensure_route_header(builder, point)?;
            if builder.state.mad2_admission_authority().is_some() {
                return Ok(());
            }
            let receipt = borsh::to_vec(&authority).expect("fixed MAD2 authority receipt");
            return builder.write_kernel_row(TABLE, MAD2_AUTHORITY_KEY.to_vec(), Some(receipt));
        }
        Qf1TerminalUpdate::ExecCertificate(cert) if cert.certificate == point.block && selected_parent == Some(cert.parent) => {
            if builder.state.tb1_exec_close_receipt(cert.close).is_none_or(|close| close.freeze_id != cert.freeze_id) {
                return Err(mismatch("TB1 EXEC certificate has no matching close"));
            }
            if builder.state.tb1_exec_certificate(cert.close).is_some() {
                return Err(mismatch("TB1 EXEC close already has a certificate"));
            }
            let receipt = borsh::to_vec(&cert).expect("fixed TB1 EXEC certificate receipt");
            let intake = borsh::to_vec(&cert.certificate()).expect("fixed QF1 PANEL intake marker");
            builder.write_kernel_row(TABLE, key(b'I', &cert.close.as_bytes()), Some(intake))?;
            return builder.write_kernel_row(TABLE, key(b'S', &cert.close.as_bytes()), Some(receipt));
        }
        Qf1TerminalUpdate::ExecClose(close, roots, hex64) if close.block == point.block && selected_parent == Some(close.selected_parent) => {
            let route = builder.state.kernel_route.as_ref().ok_or_else(|| mismatch("TB1 EXEC close has no preparation"))?;
            if !route.aux.contains_key(&(TABLE, key(b'P', &close.preparation.as_bytes()))) {
                return Err(mismatch("TB1 EXEC close has no preparation"));
            }
            if !builder.extras.private_moe2_registration {
                let assignment = builder.state.tb1_common_preparation_assignment(close.preparation)
                    .ok_or(mismatch("winner EXEC close lacks common-duty preparation"))?;
                builder.write_kernel_row_encoded_v1(TABLE, &public_key(WINNER_CLOSE_ASSIGNMENT, point.block), Some(&assignment))?;
            }
            if let Some(roots) = roots {
                builder.write_kernel_row(TABLE, key(b'e', &point.block.as_bytes()), Some(borsh::to_vec(&roots).expect("fixed EXEC roots")))?;
            }
            for (accepted, descriptor) in hex64 {
                builder.write_kernel_row(TABLE, hex64_close_key(point.block, accepted), Some(borsh::to_vec(&descriptor).expect("fixed descriptor")))?;
            }
            let receipt = borsh::to_vec(&close).expect("fixed TB1 EXEC close receipt");
            return builder.write_kernel_row(TABLE, key(b'E', &point.block.as_bytes()), Some(receipt));
        }
        Qf1TerminalUpdate::CommonRecovery(receipt, allocation, authorization) => {
            if receipt.block != point.block || selected_parent != Some(receipt.parent)
                || builder.state.tb1_initial_recovery().map_err(|_| mismatch("invalid TB1 recovery state"))?.is_some()
                || builder.state.tb1_common_initial_recovery().map_err(|_| mismatch("invalid common TB1 recovery state"))?.is_some()
            { return Err(mismatch("common TB1 recovery generation already used or point changed")); }
            let proposal = &receipt.terms;
            commit_stage_allocation(builder, point, proposal.assignment(), &allocation)?;
            if let Some(auth) = authorization {
                builder.write_kernel_row_encoded_v1(TABLE, &public_key(COHORT_CERTIFICATE, proposal.assignment()), Some(&auth.certificate))?;
                builder.write_kernel_row_encoded_v1(TABLE, &public_key(INITIAL_SUCCESSOR_KEYS, proposal.assignment()), Some(&auth.keys))?;
                builder.write_kernel_row_encoded_v1(TABLE, &public_key(b"TB1COA01", proposal.assignment()), Some(&auth.authority))?;
            }
            let seats = proposal.seats.map(|seat| (seat.operator, seat.bond));
            super::bmr1::common_tb1::bind(builder, point, proposal.assignment(), &seats,
                proposal.terms.service_until_exclusive, proposal.terms.evidence_until_exclusive, proposal.terms.exposure_sompi)?;
            return builder.write_kernel_row_encoded_v1(TABLE, COMMON_RECOVERY_KEY, Some(receipt.as_ref()));
        }
        Qf1TerminalUpdate::ShortFreeze(verified) => {
            if verified.block != point.block || Some(verified.parent) != selected_parent
                || builder.state.tb1_short_freeze(verified.round).map_err(|_| mismatch("invalid short freeze record"))?.is_some() {
                return Err(mismatch("wrong branch or duplicate short freeze certificate"));
            }
            return builder.write_kernel_row_encoded_v1(TABLE, &public_key(crate::palw_tb1::short_freeze::TAG, verified.round),
                Some(&[point.block, verified.close, verified.freeze_id]));
        }
        Qf1TerminalUpdate::CommonDutyKeys(verified) => {
            let binding = verified.binding();
            binding.check_selection(&builder.state, binding.network, point.daa_score).map_err(mismatch)?;
            builder.write_kernel_row_encoded_v1(TABLE, &common_key_point_row(binding.assignment, binding.seat), Some(&(point.block, point.blue_score)))?;
            return builder.write_kernel_row_encoded_v1(TABLE, &common_keys_row(binding.assignment, binding.seat), Some(binding));
        }
        Qf1TerminalUpdate::HolderLeaseOpen(lease) => {
            let id = lease.id();
            let row = [HOLDER_LEASE_PREFIX, id.as_byte_slice()].concat();
            let bond = builder.state.bond(&lease.funding).ok_or(mismatch("missing TB1 holder funding"))?;
            let prior = builder.state.bmr1_source(lease.funding).map_or(0, |s| s.sequence);
            if !palw_bond_may_take_work_v2(bond, builder.params.min_collateral_sompi)
                || bond.operator_id != lease.owner || prior.checked_add(1) != Some(lease.lot_index)
                || builder.gate_room(&lease.funding, point.daa_score, PalwRcoreGateV1::Work)? < u128::from(lease.amount_sompi)
                || builder.state.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, row.clone())))
            { return Err(mismatch("unavailable TB1 holder collateral")); }
            super::palw_kernel_route_fold_v1::ensure_route_header(builder, point)?;
            super::bmr1::move_holder_lease(builder, &lease, true)?;
            return builder.write_kernel_row_encoded_v1(TABLE, &row, Some(lease.as_ref()));
        }
        Qf1TerminalUpdate::HolderLeaseExpire(id) => {
            let row = [HOLDER_LEASE_PREFIX, id.as_byte_slice()].concat();
            let lease = builder.state.tb1_expired_unused_lease(id, point.daa_score)
                .map_err(|_| mismatch("invalid TB1 holder lease state"))?.ok_or(mismatch("TB1 holder lease unavailable or outstanding"))?;
            super::bmr1::move_holder_lease(builder, &lease, false)?;
            return builder.write_kernel_row(TABLE, row, None);
        }
        Qf1TerminalUpdate::CommonRoleFreeze(freeze) => {
            let recovery = crate::palw_tb1::common_role::RoleSource::selected(&builder.state).map_err(|_| mismatch("invalid recovery state"))?
                .ok_or(mismatch("ROLE freeze without predecessor"))?;
            let schedule = recovery.schedule();
            if point.block != freeze.block || selected_parent != Some(freeze.parent) || schedule.vss_and_freeze_blue[5] != point.blue_score
                || point.daa_score >= schedule.release_from_daa || freeze.round != recovery.round()
                || freeze.terms.policy_root() != schedule.freeze_policy || freeze.candidates.len() < 4
                || freeze.candidates.len() > freeze.terms.max_candidates as usize
                || freeze.candidates.windows(2).any(|w| w[0].operator >= w[1].operator)
                || builder.state.tb1_common_role_freeze(freeze.round).map_err(|_| mismatch("invalid ROLE freeze"))?.is_some()
            { return Err(mismatch("invalid or duplicate common ROLE freeze")); }
            return builder.write_kernel_row_encoded_v1(TABLE, &public_key(COMMON_ROLE_FREEZE, freeze.round), Some(freeze.as_ref()));
        }
        Qf1TerminalUpdate::CohortAuthorization(verified) => {
            if verified.block != point.block || selected_parent != Some(verified.parent)
                || builder.state.tb1_cohort_authority(verified.parent_assignment).map_err(|_| mismatch("invalid predecessor"))?
                    != Some(verified.parent_authority)
                || builder.state.tb1_cohort_successor(verified.parent_authority).map_err(|_| mismatch("invalid successor slot"))?.is_some()
                || builder.state.tb1_cohort_authority(verified.assignment).map_err(|_| mismatch("invalid TB1 cohort"))?.is_some() {
                return Err(mismatch("stale or duplicate TB1 cohort authorization"));
            }
            builder.write_kernel_row_encoded_v1(TABLE, &public_key(COHORT_CERTIFICATE, verified.assignment), Some(&verified.certificate))?;
            builder.write_kernel_row_encoded_v1(TABLE, &public_key(handover::authorization::AUTHORITY, verified.assignment), Some(&verified.id))?;
            return builder.write_kernel_row_encoded_v1(TABLE, &public_key(handover::authorization::SUCCESSOR, verified.parent_authority),
                Some(&[verified.assignment, verified.id, point.block]));
        }
        Qf1TerminalUpdate::CommonHandover(receipt, allocation) => {
            let origin = crate::palw_tb1::common_role::RoleSource::selected(&builder.state)
                .map_err(|_| mismatch("invalid current TB1 epoch"))?.ok_or(mismatch("absent TB1 epoch"))?;
            let round = receipt.round();
            if selected_parent != Some(receipt.parent) || receipt.block != point.block || origin.round() != receipt.source_round
                || origin.epoch_number().checked_add(1) != Some(receipt.epoch_number)
                || builder.state.tb1_common_handover(round).map_err(|_| mismatch("invalid handover state"))?.is_some()
            { return Err(mismatch("stale or duplicate ROLE handover")); }
            commit_stage_allocation(builder, point, receipt.assignment, &allocation)?;
            let k = [handover::RECORD, round.as_byte_slice()].concat();
            builder.write_kernel_row_encoded_v1(TABLE, &k, Some(receipt.as_ref()))?;
            return builder.write_kernel_row_encoded_v1(TABLE, handover::CURRENT, Some(&round));
        }
        Qf1TerminalUpdate::CommonReleaseConflict(verified) => {
            let duty = builder.state.tb1_common_service_duty(verified.assignment)?.ok_or(mismatch("missing common duty"))?;
            if verified.block != point.block || selected_parent != Some(verified.parent) || verified.seat >= 4
                || point.daa_score >= duty.evidence_until_exclusive
                || builder.state.tb1_common_release_conflict(verified.assignment, verified.seat)
                    .map_err(|_| mismatch("invalid TB1 conflict record"))?.is_some()
            { return Err(mismatch("duplicate or stale TB1 conflict evidence")); }
            let k = [b"TB1/common-release-conflict/v1/".as_slice(), verified.assignment.as_byte_slice(), &[verified.seat]].concat();
            return builder.write_kernel_row_encoded_v1(TABLE, &k, Some(&verified.block));
        }
        Qf1TerminalUpdate::CommonRoleAssignment(assignment) => {
            let freeze = builder.state.tb1_common_role_freeze(assignment.round).map_err(|_| mismatch("invalid ROLE freeze"))?
                .ok_or(mismatch("missing common ROLE freeze"))?;
            if point.block != assignment.block || selected_parent != Some(assignment.parent)
                || assignment.freeze != freeze.id() || point.daa_score >= freeze.terms.service_from_daa
                || builder.state.tb1_common_role_assignment(assignment.round).map_err(|_| mismatch("invalid ROLE assignment"))?.is_some()
                || assignment.seats.iter().enumerate().any(|(i,s)| assignment.seats[..i].contains(s)
                    || freeze.candidates.binary_search_by_key(&s.operator, |row| row.operator).ok().is_none_or(|idx| freeze.candidates[idx] != *s))
            { return Err(mismatch("invalid or duplicate common ROLE assignment")); }
            let seats = assignment.seats.map(|s| (s.operator, s.bond));
            super::bmr1::common_tb1::bind(builder, point, assignment.freeze, &seats,
                freeze.terms.service_until_exclusive, freeze.terms.evidence_until_exclusive, freeze.terms.exposure_sompi)?;
            return builder.write_kernel_row_encoded_v1(TABLE, &public_key(COMMON_ROLE_ASSIGNMENT, assignment.round), Some(assignment.as_ref()));
        }
        Qf1TerminalUpdate::CommonJointReady(ready, marker) => {
            let epoch = crate::palw_tb1::vss_public::successor_ready::CommonVssEpoch::from_state(&builder.state)
                .map_err(|_| mismatch("invalid common epoch"))?.ok_or(mismatch("missing common epoch keys"))?;
            if ready.block != point.block || selected_parent != Some(ready.parent) || !ready.matches_common(&epoch)
                || builder.state.tb1_common_joint_ready(epoch.assignment).map_err(|_| mismatch("invalid common Ready"))?.is_some()
            { return Err(mismatch("invalid or duplicate common joint Ready")); }
            let pair = crate::palw_tb1::qualification::QualifiedExecPanel::from_common_ready(&builder.state, &epoch, &ready)
                .map_err(|_| mismatch("invalid common mining qualification"))?;
            if pair.commitment() != marker.as_bytes()
                || point.blue_score >= pair.exec().close_blue_score || point.daa_score >= pair.exec().release_from_daa {
                return Err(mismatch("common PREPARED differs from coinbase commitment or freeze window"));
            }
            let k = [COMMON_PREPARED, point.block.as_byte_slice()].concat();
            let row = [epoch.assignment, epoch.round_ref(crate::palw_tb1::rebootstrap::RecoveryPurpose::Role), marker];
            builder.write_kernel_row_encoded_v1(TABLE, &k, Some(&row))?;
            let k = [COMMON_JOINT_READY, epoch.assignment.as_byte_slice()].concat();
            return builder.write_kernel_row_encoded_v1(TABLE, &k, Some(ready.as_ref()));
        }
        Qf1TerminalUpdate::JointReady(ready) => {
            let recovery = builder.state.tb1_initial_recovery().map_err(|_| mismatch("invalid TB1 recovery record"))?
                .ok_or(mismatch("joint Ready without TB1 recovery"))?;
            if point.block != ready.block || selected_parent != Some(ready.parent) || !ready.matches_recovery(&recovery)
                || builder.state.tb1_successor_joint_ready().map_err(|_| mismatch("invalid joint Ready record"))?.is_some()
            {
                return Err(mismatch("joint Ready receipt belongs to another point or was already recorded"));
            }
            return builder.write_kernel_row_encoded_v1(TABLE, TB1_JOINT_READY, Some(ready.as_ref()));
        }
        Qf1TerminalUpdate::Recovery(receipt) => {
            let statement = &receipt.statement;
            if receipt.block != point.block || Some(receipt.parent) != selected_parent
                || statement.genesis != crate::config::genesis::PALW_T12_GENESIS.hash
                || statement.predecessor != crate::config::params::Params::palw_t12_public_tb1_plan_id_v1()
                || statement.generation != 1
                || !(statement.valid_from_daa..statement.deadline_exclusive_daa).contains(&point.daa_score)
            {
                return Err(mismatch("TB1 recovery differs from its inclusion context"));
            }
            if builder.state.kernel_route.as_ref().is_some_and(|route| route.aux.contains_key(&(TABLE, TB1_RECOVERY_KEY.to_vec()))) {
                return Err(mismatch("initial TB1 recovery already consumed"));
            }
            super::palw_kernel_route_fold_v1::ensure_route_header(builder, point)?;
            return builder.write_kernel_row_encoded_v1(TABLE, TB1_RECOVERY_KEY, Some(receipt.as_ref()));
        }
        Qf1TerminalUpdate::Preparation(preparation)
            if preparation.block == point.block && selected_parent == Some(preparation.parent) =>
        {
            super::palw_kernel_route_fold_v1::ensure_route_header(builder, point)?;
            let receipt = borsh::to_vec(&preparation.rounds).expect("checked TB1 preparation encoding");
            return builder.write_kernel_row(TABLE, key(b'P', &point.block.as_bytes()), Some(receipt));
        }
        Qf1TerminalUpdate::Original(original) if original.block == point.block && point.daa_score < original.deadline => {
            super::palw_kernel_route_fold_v1::ensure_route_header(builder, point)?;
            if builder.state.qf1_original_verification_at(original.original, point.daa_score).is_some() {
                return Ok(());
            }
            if builder.extras.current_protocol_cut.is_some_and(|cut| point.daa_score >= cut)
                && !builder.state.model_mining_authorized_at_cut(original.class, point.daa_score, builder.extras.current_protocol_cut)
            {
                return Err(mismatch("QF1 Original requires current model authorization"));
            }
            if crate::palw_model_pause_v1::blocks_new_effect(&builder.state, builder.params, original.class, point.daa_score) {
                return Err(mismatch("QF1 Original targets a burn-paused additional model"));
            }
            if let Some((reference, descriptor, accepted)) = original.panel_intake.as_ref().and_then(|input| input.winner_reservation) {
                crate::palw_tb1::qf1_original_carrier::check_winner_intake_authority(
                    &builder.state, builder.params, builder.extras.current_protocol_cut, point.daa_score,
                    (original.class, accepted, descriptor), original.producer.ok_or(mismatch("winner has no producer consent"))?,
                ).map_err(mismatch)?;
                let live = reference.parent_reservation(&builder.state, point.daa_score).map_err(mismatch)?;
                if !super::private_moe2_settlement::exec_reservation_from_parent(&builder.entries, reference.reservation, live) {
                    return Err(mismatch("winner funding changed since the selected parent"));
                }
                if !original.public_final || builder.state.qf1_panel_intake_prefix(reference.close).is_none() {
                    return Err(mismatch("winner-only Original requires public G14 and the certified intake index"));
                }
                let deadline = live.origin.moe2_exec_expiry().and_then(|end| end.checked_sub(1))
                    .ok_or(mismatch("winner Court reservation has no bound deadline"))?;
                super::palw_court_capacity_fold_v1::assign_winner_court_bucket(builder, deadline, reference.reservation, original.original)?;
                builder.write_kernel_row_encoded_v1(TABLE, &public_key(WINNER_TRACE_DESCRIPTOR, original.original), Some(&descriptor))?;
            }
            if let Some(input) = original.panel_intake
                && let Some(mut intake_key) = builder.state.qf1_panel_intake_prefix(input.close)
            {
                if builder.state.qf1_panel_slot_admitted(input.close, input.slot) {
                    return Err(mismatch("QF1 PANEL slot already has an Original"));
                }
                if original.public_final && builder.extras.current_protocol_cut.is_some_and(|cut| point.daa_score >= cut) {
                    use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
                    use crate::palw_tb1::panel_reply_carrier::actor_id;
                    let producer_actor = original.producer.map(|bond| {
                        let bytes = &builder.state.bond(&bond).ok_or_else(|| mismatch("missing Original producer bond"))?.pubkey;
                        let key = bytes.as_slice().try_into().map_err(|_| mismatch("invalid Original producer key"))?;
                        Ok::<_, PalwStateV2Error>(actor_id(&MLDSA87VerificationKey::new(key)))
                    }).transpose()?;
                    builder.write_kernel_row_encoded_v1(TABLE, &public_key(G14_EXCLUDED_ACTORS, original.original),
                        Some(&(input.executor_actor, producer_actor)))?;
                }
                intake_key.extend_from_slice(&input.slot.to_be_bytes());
                intake_key.extend_from_slice(original.original.as_byte_slice());
                let intake = Qf1PanelOriginal {
                    original_block: original.block,
                    deadline: original.deadline,
                    registration: input.registration,
                    funding_ref: input.funding_ref,
                };
                let bytes = borsh::to_vec(&intake).expect("fixed QF1 PANEL intake receipt");
                builder.write_kernel_row(TABLE, intake_key, Some(bytes))?;
            }
            if let Some(producer) = original.producer {
                builder.write_kernel_row(TABLE, key(b'b', &original.original.as_bytes()), Some(borsh::to_vec(&producer).expect("fixed bond")))?;
            }
            if original.public_final {
                builder.write_kernel_row_encoded_v1(TABLE, &public_key(PUBLIC_ORIGINAL, original.original), Some(&original.block))?;
            }
            let receipt = borsh::to_vec(&(original.block, original.deadline)).expect("fixed QF1 Original receipt");
            return builder.write_kernel_row(TABLE, key(b'R', &original.original.as_bytes()), Some(receipt));
        }
        Qf1TerminalUpdate::SuccessFinal(finality) if finality.point == *point && selected_parent == Some(finality.parent) => {
            let subject = &finality.subject;
            if crate::palw_model_pause_v1::blocks_new_effect(&builder.state, builder.params, subject.class, point.daa_score)
                || (builder.extras.private_common_admission && (builder.state.common_model_stopped(subject.class)
                    || builder.state.retirement_review(subject.class).is_some_and(|case| case.active(point.daa_score))))
            {
                return Err(mismatch("FOW1 Final targets a stopped model"));
            }
            let trial = attempt_key(&subject.source.attempt);
            let work = key(b'W', &subject.work.as_bytes());
            let route = builder.state.kernel_route.as_ref().ok_or_else(|| mismatch("FOW1 Final lacks the native Court"))?;
            if route.aux.contains_key(&(TABLE, trial.clone()))
                || route.aux.contains_key(&(TABLE, work.clone()))
                || builder.state.private_moe2_work_claim(&subject.work).is_some()
                || builder.state.private_moe2_attempt_work(&subject.source.attempt).is_some()
            {
                return Err(mismatch("FOW1 Final attempt or numerical work is already attributed"));
            }
            if builder.state.fow1_public_original(subject.source.claim).is_some() {
                let receipt = builder.state.fow1_public_final_cut(subject, point.daa_score)
                    .ok_or(mismatch("FOW1 Final lacks selected one-seat replay and closed public Court"))?;
                let row = subject.source.parent_reservation(&builder.state, point.daa_score).map_err(mismatch)?;
                if !row.model.is_some_and(|(model, _)| model == subject.class) || row.liability_sompi == 0
                    || !builder.state.paid_work_authorized(subject, point.daa_score, builder.extras.current_protocol_cut)
                    || !builder.state.bond(&receipt.miner).is_some_and(|bond| matches!(bond.status, PalwBondStatusV2::Active))
                {
                    return Err(mismatch("FOW1 Final lost its funding, admission or active producer"));
                }
                builder.write_kernel_row_encoded_v1(TABLE, &public_key(PUBLIC_FINAL, Hash64::from_bytes(*subject.id())), Some(&receipt))?;
            } else {
                // Carried Gate C claims keep the original first-crossing rule.
                if !subject.closes_replayed_original(&builder.state, finality.parent, point.daa_score) {
                    return Err(mismatch("FOW1 Final lacks timely authenticated Court closure"));
                }
                super::palw_security_certification_fold_v1::commit_fow1_final_v1(builder, point, &finality)?;
            }
            let owner = borsh::to_vec(&Hash64::from_bytes(*subject.id())).expect("fixed FOW1 subject");
            let work_receipt = borsh::to_vec(&(Hash64::from_bytes(*subject.id()), builder.state.settled_attempt_finals()))
                .expect("fixed FOW1 Final receipt");
            builder.write_kernel_row(TABLE, trial, Some(owner))?;
            return builder.write_kernel_row(TABLE, work, Some(work_receipt));
        }
        Qf1TerminalUpdate::PanelClose(close, draw) if close.block == point.block && selected_parent == Some(close.parent) => {
            let round = close.closure.round;
            if point.blue_score != round.close_blue_score || point.daa_score >= round.release_from_daa {
                return Err(mismatch("TB1 PANEL close differs from its prepared schedule"));
            }
            if builder
                .state
                .tb1_exec_certificate(close.exec_close)
                .is_none_or(|certificate| certificate.certificate() != close.exec_certificate)
            {
                return Err(mismatch("TB1 PANEL close has no matching EXEC certificate"));
            }
            if builder.state.tb1_pending_exec_roots(close.exec_close).is_some() {
                builder.write_kernel_row(TABLE, key(b'e', &close.exec_close.as_bytes()), None)?;
            }
            if let Some(draw) = draw {
                builder.write_kernel_row(TABLE, key(b'h', &point.block.as_bytes()), Some(borsh::to_vec(&draw).expect("fixed PANEL draw")))?;
            }
            let receipt = borsh::to_vec(&close).expect("fixed TB1 PANEL close receipt");
            return builder.write_kernel_row(TABLE, key(b'C', &point.block.as_bytes()), Some(receipt));
        }
        Qf1TerminalUpdate::PanelCertificate { receipt: cert, draws }
            if cert.certificate == point.block && selected_parent == Some(cert.parent) =>
        {
            if builder.state.tb1_panel_close(cert.close).is_none_or(|close| close.closure.commitment(close.parent) != cert.freeze_id) {
                return Err(mismatch("TB1 PANEL certificate has no matching close"));
            }
            if builder.state.tb1_panel_certificate(cert.close).is_some() {
                return Err(mismatch("TB1 PANEL close already has a certificate"));
            }
            if builder.state.tb1_panel_draw_inputs(cert.close).is_some() {
                builder.write_kernel_row(TABLE, key(b'h', &cert.close.as_bytes()), None)?;
            }
            for draw in draws {
                fold_panel_draw(builder, point, draw)?;
            }
            let receipt = borsh::to_vec(&cert).expect("fixed TB1 PANEL certificate receipt");
            return builder.write_kernel_row(TABLE, key(b'B', &cert.close.as_bytes()), Some(receipt));
        }
        Qf1TerminalUpdate::PanelDraw(draw) if draw.certificate == point.block => {
            return fold_panel_draw(builder, point, draw);
        }
        Qf1TerminalUpdate::PanelApproval(approval) if approval.accepting_block() == point.block => {
            if selected_parent != Some(approval.selected_parent()) {
                return Err(mismatch("QF1 PANEL approval belongs to another selected parent"));
            }
            let route = builder.state.kernel_route.as_ref().ok_or_else(|| mismatch("QF1 PANEL approval has no Original"))?;
            let original = approval.original().as_bytes();
            let (receipt, deadline): (Hash64, u64) =
                route.aux_row(TABLE, &key(b'R', &original)).ok_or_else(|| mismatch("QF1 PANEL approval has no Original"))?;
            if receipt != approval.original_block() || deadline != approval.deadline || point.daa_score >= deadline {
                return Err(mismatch("QF1 PANEL approval differs from the Original receipt or deadline"));
            }
            let draw: PanelReplayDuty =
                route.aux_row(TABLE, &key(b'D', &original)).ok_or_else(|| mismatch("QF1 PANEL draw missing"))?;
            if draw.certificate != approval.certificate || draw.duty != approval.duty {
                return Err(mismatch("QF1 PANEL approval differs from the stored draw"));
            }
            let key = key(b'A', &original);
            if route.aux.contains_key(&(TABLE, key.clone())) {
                return Ok(());
            }
            let receipt = borsh::to_vec(&approval.accepting_block()).expect("fixed QF1 PANEL receipt");
            return builder.write_kernel_row(TABLE, key, Some(receipt));
        }
        Qf1TerminalUpdate::MaterialOpened(open)
            if open.case.request == point.block && selected_parent == Some(open.parent) && point.daa_score < open.case.deadline =>
        {
            if builder.state.qf1_material_request_exists(open.original, open.actor) {
                return Ok(());
            }
            let bytes = borsh::to_vec(&open.case).expect("fixed QF1 material case");
            return builder.write_kernel_row(TABLE, material_key(open.original, open.actor), Some(bytes));
        }
        Qf1TerminalUpdate::MaterialAnswered(answer) if answer.block == point.block && selected_parent == Some(answer.parent) => {
            let key = material_key(answer.original, answer.actor);
            let mut case: PanelMaterialCase = builder
                .state
                .kernel_route
                .as_ref()
                .and_then(|route| route.aux_row(TABLE, &key))
                .filter(|case: &PanelMaterialCase| case.pending && case.request == answer.request && point.daa_score < case.deadline)
                .ok_or_else(|| mismatch("QF1 material reply has no matching timely request"))?;
            case.pending = false;
            let bytes = borsh::to_vec(&case).expect("fixed QF1 material case");
            return builder.write_kernel_row(TABLE, key, Some(bytes));
        }
        Qf1TerminalUpdate::PanelMismatch(notice)
            if notice.block == point.block && selected_parent == Some(notice.parent) && point.daa_score < notice.deadline =>
        {
            let key = mismatch_key(notice.original, notice.relation);
            let route = builder.state.kernel_route.as_ref().ok_or_else(|| mismatch("QF1 mismatch notice has no PANEL draw"))?;
            if route.aux.contains_key(&(TABLE, key.clone())) {
                return Ok(());
            }
            return builder.write_kernel_row(TABLE, key, Some(vec![1]));
        }
        Qf1TerminalUpdate::OpenCertified { ruling, relation, filing } if ruling.case == point.block && point.daa_score < ruling.deadline => {
            (ruling, false, Some(relation), filing)
        }
        Qf1TerminalUpdate::Open(ruling) if ruling.case == point.block && point.daa_score < ruling.deadline => (ruling, false, None, None),
        Qf1TerminalUpdate::Verdict { block, marker } if block == point.block => {
            let ruling: Qf1TerminalRuling = builder
                .state
                .kernel_route
                .as_ref()
                .and_then(|route| route.aux_row(TABLE, &key(b'V', &marker)))
                .filter(|ruling: &Qf1TerminalRuling| point.daa_score < ruling.deadline && ruling.case != point.block)
                .ok_or_else(|| mismatch("QF1 verdict has no timely pending case"))?;
            let relation = builder
                .state
                .kernel_route
                .as_ref()
                .and_then(|route| route.aux_row::<u8>(TABLE, &key(b'X', &marker)))
                .and_then(Qf1TerminalRelation::from_code);
            let filing = builder.state.kernel_route.as_ref().and_then(|route| route.aux_row(TABLE, &key(b'K', &marker)));
            (ruling, true, relation, filing)
        }
        _ => return Err(mismatch("QF1 terminal Court differs from its candidate point")),
    };
    super::palw_kernel_route_fold_v1::ensure_route_header(builder, point)?;
    let status_key = key(b'O', &ruling.original.as_bytes());
    let verdict_key = key(b'V', &ruling.verdict);
    let route = builder.state.kernel_route.as_ref().ok_or_else(|| mismatch("QF1 Court route is missing"))?;
    let mut status: CourtStatus = route.aux_row(TABLE, &status_key).unwrap_or_default();
    if resolves {
        status.pending = status.pending.checked_sub(1).ok_or_else(|| mismatch("QF1 case count underflow"))?;
        if let Some(filing) = filing {
            if ruling.refuted && !status.refuted {
                let receipt = Qf1RefutationReceipt { case: ruling.case, decision: point.block, verdict_marker: ruling.verdict, filing };
                builder.write_kernel_row(TABLE, key(b'F', &ruling.original.as_bytes()), Some(borsh::to_vec(&receipt).expect("fixed refutation source")))?;
            }
            builder.write_kernel_row(TABLE, key(b'K', &ruling.verdict), None)?;
        }
        status.refuted |= ruling.refuted;
        builder.write_kernel_row(TABLE, verdict_key, None)?;
        if let Some(relation) = relation {
            builder.write_kernel_row(TABLE, key(b'X', &ruling.verdict), None)?;
            // A non-EOS opening at one position cannot resolve a suspected earlier EOS elsewhere.
            if (relation != Qf1TerminalRelation::EarlyEos || ruling.refuted)
                && builder.state.qf1_panel_mismatch_pending(ruling.original, relation)
            {
                builder.write_kernel_row(TABLE, mismatch_key(ruling.original, relation), Some(vec![0]))?;
            }
        }
    } else {
        if route.aux.contains_key(&(TABLE, verdict_key.clone())) {
            return Err(mismatch("duplicate QF1 case"));
        }
        if let Some(source) = filing.filter(|_| ruling.refuted && !status.refuted) {
            builder.write_kernel_row(TABLE, key(b'K', &ruling.verdict), Some(borsh::to_vec(&source).expect("fixed evidence transaction")))?;
        }
        status.pending = status.pending.checked_add(1).ok_or_else(|| mismatch("QF1 case count overflow"))?;
        builder.write_kernel_row(TABLE, verdict_key, Some(borsh::to_vec(&ruling).expect("fixed Court row")))?;
        if let Some(relation) = relation {
            builder.write_kernel_row(TABLE, key(b'X', &ruling.verdict), Some(vec![relation.code()]))?;
        }
    }
    let status = (status.pending != 0 || status.refuted).then(|| borsh::to_vec(&status).expect("fixed Court status"));
    builder.write_kernel_row(TABLE, status_key, status)
}

fn fold_panel_draw(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    draw: PanelReplayDuty,
) -> Result<(), PalwStateV2Error> {
    let mismatch = PalwStateV2Error::DeltaMismatch;
    if draw.certificate != point.block {
        return Err(mismatch("QF1 PANEL draw belongs to another certificate"));
    }
    let route = builder.state.kernel_route.as_ref().ok_or_else(|| mismatch("QF1 PANEL draw has no Original"))?;
    let original = draw.original.as_bytes();
    let (receipt, deadline): (Hash64, u64) =
        route.aux_row(TABLE, &key(b'R', &original)).ok_or_else(|| mismatch("QF1 PANEL draw has no Original"))?;
    if receipt != draw.original_block || deadline != draw.deadline || point.daa_score >= deadline || draw.selected.is_empty() {
        return Err(mismatch("QF1 PANEL draw differs from the Original receipt or deadline"));
    }
    let key = key(b'D', &original);
    if route.aux.contains_key(&(TABLE, key.clone())) {
        return Err(mismatch("QF1 Original already has a PANEL draw"));
    }
    builder.write_kernel_row(TABLE, key, Some(borsh::to_vec(&draw).expect("fixed PANEL draw encoding")))
}
