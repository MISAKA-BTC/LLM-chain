//! Ordered terminal Court writes for the existing private MOE2 candidate path.
pub(super) mod split_cases;
pub(super) mod selected_v3;
mod shared_openings;
pub(super) use shared_openings::check_fast_material_bytes;
mod supplier_turn;
pub(super) mod supplier_inputs;
mod shared_parameters;
mod split_duties;
mod direct;
pub(super) mod position;
pub(super) mod restart_receipts;
pub mod succession;
pub(super) mod restore;
pub(super) mod edge_booking;
#[cfg(test)]
mod g14_final_tests;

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
pub(super) fn common_key_point_row(assignment: Hash64, seat: u8) -> Vec<u8> {
    [COMMON_KEY_POINT_PREFIX, assignment.as_byte_slice(), &[seat]].concat()
}
pub(crate) fn common_keys_row(assignment: Hash64, seat: u8) -> Vec<u8> {
    [COMMON_DUTY_KEYS_PREFIX, assignment.as_byte_slice(), &[seat]].concat()
}

const HOLDER_LEASE_PREFIX: &[u8] = b"TB1/holder-lease/v1/";
use crate::palw_tb1::vss_public::successor_ready::JointReadyReceipt;
use crate::palw_tb1::common_role::{CommonRoleAssignment, CommonRoleFreeze, CommonRoleSeat, CommonRoleTerms, intent as role_intent};
use crate::palw_tb1::common_role::handover;
use crate::palw_tb1::stage_capacity;
const COMMON_ROLE_FREEZE: &[u8; 8] = b"TB1CRF01";
const COMMON_ROLE_ASSIGNMENT: &[u8; 8] = b"TB1CRA01";
const COMMON_PREPARED: &[u8] = b"TB1/common-prepared/v2/";
const COMMON_JOINT_READY: &[u8] = b"TB1/common-joint-ready/v2/";
pub(super) const COMMON_CONFLICT_FILING: &[u8] = b"TB1/common-release-filing/v1/";
const TB1_JOINT_READY: &[u8] = b"TB1/testnet12/joint-ready/v1";
const COHORT_CERTIFICATE: &[u8; 8] = b"TB1CCP01";
const INITIAL_SUCCESSOR_KEYS: &[u8] = b"TB1/init-successor-keys/v3/";
pub(super) const COMMON_RECOVERY_KEY: &[u8] = b"TB1/testnet12/common-recovery/v2";
const TB1_RECOVERY_KEY: &[u8] = b"TB1/testnet12/initial-recovery/v1";
pub(super) const MAD2_AUTHORITY_KEY: &[u8] = b"mad2-authority";

pub(crate) const TABLE: u8 = 212;

/// Evidence available at one authenticated state point. A missing row does not
/// distinguish an unpublished carrier from one awaiting state visibility.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum CertifiedExecReadError {
    #[error("no authenticated state point for EXEC close {close}")]
    MissingPoint { close: Hash64 },
    #[error("EXEC close {close}: requested state {expected}, authenticated state {actual}")]
    StateMismatch { close: Hash64, expected: Hash64, actual: Hash64 },
    #[error("EXEC close receipt {close} is not visible at state {tip}")]
    MissingClose { close: Hash64, tip: Hash64 },
    #[error("EXEC certificate for close {close} is not visible at state {tip}")]
    MissingCertificate { close: Hash64, tip: Hash64 },
    #[error("EXEC close receipt {close} cannot be decoded at state {tip}")]
    InvalidCloseRow { close: Hash64, tip: Hash64 },
    #[error("EXEC certificate for close {close} cannot be decoded at state {tip}")]
    InvalidCertificateRow { close: Hash64, tip: Hash64 },
    #[error("EXEC certificate for {close} has no corresponding close receipt at state {tip}")]
    CertificateWithoutClose { close: Hash64, tip: Hash64 },
    #[error("EXEC publication at state {tip} names a different close than {close}")]
    CloseMismatch { close: Hash64, tip: Hash64 },
    #[error("EXEC receipt and certificate freeze differ for close {close} at state {tip}")]
    FreezeMismatch { close: Hash64, tip: Hash64 },
}

impl From<CertifiedExecReadError> for std::io::Error {
    fn from(cause: CertifiedExecReadError) -> Self {
        use CertifiedExecReadError::*;
        let kind = match cause {
            MissingPoint { .. } | StateMismatch { .. } | MissingClose { .. } | MissingCertificate { .. } => std::io::ErrorKind::WouldBlock,
            InvalidCloseRow { .. } | InvalidCertificateRow { .. } | CertificateWithoutClose { .. } |
            CloseMismatch { .. } | FreezeMismatch { .. } => std::io::ErrorKind::InvalidData,
        };
        Self::new(kind, cause)
    }
}

fn certified_exec_rows(close: Hash64, tip: Hash64, close_row: Option<&[u8]>, certificate_row: Option<&[u8]>)
    -> Result<(Moe2ExecCloseReceipt, ExecCertificateReceipt), CertifiedExecReadError> {
    use CertifiedExecReadError::*;
    let Some(bytes) = close_row else {
        return Err(if certificate_row.is_some() { CertificateWithoutClose { close, tip } } else { MissingClose { close, tip } });
    };
    let receipt: Moe2ExecCloseReceipt = borsh::from_slice(bytes).map_err(|_| InvalidCloseRow { close, tip })?;
    if receipt.block != close { return Err(CloseMismatch { close, tip }); }
    let certificate: ExecCertificateReceipt = borsh::from_slice(certificate_row.ok_or(MissingCertificate { close, tip })?)
        .map_err(|_| InvalidCertificateRow { close, tip })?;
    if certificate.close != close { return Err(CloseMismatch { close, tip }); }
    if receipt.freeze_id != certificate.freeze_id { return Err(FreezeMismatch { close, tip }); }
    Ok((receipt, certificate))
}

#[cfg(test)]
mod certified_exec_read_tests {
    use super::*;

    #[test]
    fn publication_wait_and_inconsistent_rows_keep_their_cause() {
        use CertifiedExecReadError::*;
        let close = Hash64::from_u64_word(1);
        let tip = Hash64::from_u64_word(2);
        let mut cert = ExecCertificateReceipt { certificate: tip, parent: close, close, freeze_id: [3; 64], seed: [4; 32] };
        let receipt = Moe2ExecCloseReceipt { block: close, selected_parent: tip, preparation: tip, freeze_id: cert.freeze_id };
        let r = borsh::to_vec(&receipt).unwrap();
        let c = borsh::to_vec(&cert).unwrap();
        assert!(certified_exec_rows(close, tip, Some(&r), Some(&c)).is_ok());
        let check = |r: Option<&[u8]>, c: Option<&[u8]>, expected: CertifiedExecReadError, kind| {
            let error = std::io::Error::from(certified_exec_rows(close, tip, r, c).err().unwrap());
            assert_eq!(error.kind(), kind);
            assert_eq!(error.get_ref().unwrap().downcast_ref::<CertifiedExecReadError>(), Some(&expected));
        };
        use std::io::ErrorKind::{InvalidData, WouldBlock};
        check(None, None, MissingClose { close, tip }, WouldBlock);
        check(Some(&r), None, MissingCertificate { close, tip }, WouldBlock);
        check(None, Some(&c), CertificateWithoutClose { close, tip }, InvalidData);
        check(Some(&[]), None, InvalidCloseRow { close, tip }, InvalidData);
        check(Some(&r), Some(&[]), InvalidCertificateRow { close, tip }, InvalidData);
        cert.freeze_id = [5; 64];
        check(Some(&r), Some(&borsh::to_vec(&cert).unwrap()), FreezeMismatch { close, tip }, InvalidData);
        cert.close = tip;
        check(Some(&r), Some(&borsh::to_vec(&cert).unwrap()), CloseMismatch { close, tip }, InvalidData);
    }
}

#[derive(borsh::BorshDeserialize, borsh::BorshSerialize, Default)]
struct CourtStatus {
    pending: u32,
    refuted: bool,
}

impl CourtStatus {
    fn read(route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1, claim: Hash64) -> Result<Self, &'static str> {
        let Some(raw) = route.aux.get(&(TABLE, key(b'O', claim.as_byte_slice()))) else {
            return Ok(Self::default());
        };
        borsh::from_slice(raw).map_err(|_| "invalid QF1 Court status")
    }
}

/// Legacy cases can close without a paid filing. The converse is never valid:
/// an adverse receipt cannot authorize a debit without a matching Court ruling.
pub(super) fn checked_first_refutation(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1, claim: Hash64,
) -> Result<Option<Qf1RefutationReceipt>, &'static str> {
    let Some(raw) = route.aux.get(&(TABLE, key(b'F', claim.as_byte_slice()))) else { return Ok(None) };
    // Three hashes, transaction hash and an optional 68-byte outpoint + owner.
    if !matches!(raw.len(), 257 | 389) { return Err("invalid first-refutation receipt length"); }
    if !CourtStatus::read(route, claim)?.refuted {
        return Err("QF1 first refutation has no adverse Court status");
    }
    borsh::from_slice(raw).map(Some).map_err(|_| "malformed first QF1 refutation")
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
wire_struct!(role_intent::Entry; CommonRoleSeat, [Hash64; 4], bool);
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
wire_struct!(super::moe3_award::LockedAward; Hash64, Hash64, u64, u64, u64, bool, super::moe3_award::PendingMarket, Vec<(Hash64, u64)>);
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
pub(super) const CLOCKS: &[u8; 8] = b"G14CLK01";
use crate::palw_tb1::panel_material::MaterialPayment;
wire_struct!(MaterialPayment; Hash64, crate::tx::TransactionOutpoint, Hash64, u64);
pub(super) const REFERENCE_PAYMENT: &[u8; 8] = b"G14RFee1";
pub(super) const MATERIAL_PAYMENT: &[u8; 8] = b"G14MPAY1";
const SPLIT_FILING_CONTRACT: &[u8; 8] = crate::palw_tb1::exec_registration::SPLIT_FILING_TAG;
pub(super) const POST_FINAL_SUBJECT: &[u8; 8] = b"G14PFID1";
pub(super) const POST_FINAL_CONTRACT: &[u8; 8] = b"G14PFIN1";
use crate::palw_tb1::exec_registration::{DeferredAwardTerms, PostFinalTerms};

pub(super) const DEFERRED_AWARD_CONTRACT: &[u8; 8] = b"G14AWDV5";
const G14_ANCHOR: &[u8; 8] = b"G14ANCH5";
const G14_CLAIM_ANCHOR: &[u8; 8] = b"G14ACLM5";
const DEFERRED_AWARD_WINDOW: &[u8; 8] = b"G14AWNW5";
const DEFERRED_AWARD_DUE: &[u8; 8] = b"G14AWEX5";
// Same width/value as the legacy index; only new adopted v4 Originals use it.
const MINIMAL_DEFERRED_AWARD_DUE: &[u8; 8] = b"G14AWEX6";
const DEFERRED_AWARD_EXPIRED: &[u8; 8] = b"G14AXRD5";

// Ordinal (in the key), claim, subject, Final block, DAA, selected blue score.
type G14Anchor = (Hash64, Hash64, Hash64, u64, u64);

/// Transient seek position. No network budget or persistent cursor is defined here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EconomicAnchorCursor {
    Newest,
    Before(u64),
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub(super) struct EconomicAnchorRow {
    pub ordinal: u64,
    pub claim: Hash64,
    pub subject: Hash64,
    pub block: Hash64,
    pub daa: u64,
    pub blue: u64,
}

impl EconomicAnchorRow {
    /// Read the original ordinal independently of today's Court eligibility.
    /// An ineligible anchor may still be the last row of a saved scan.
    pub(super) fn at(
        route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
        ordinal: u64,
    ) -> Result<Self, &'static str> {
        let raw = route.aux.get(&(TABLE, g14_anchor_key(ordinal))).ok_or("missing G14 progress ordinal")?;
        let row = Self::decode(ordinal, raw)?;
        if route.aux_row::<u64>(TABLE, &public_key(G14_CLAIM_ANCHOR, row.claim)) != Some(ordinal) {
            return Err("G14 progress differs from original owner");
        }
        Ok(row)
    }

    fn decode(ordinal: u64, raw: &[u8]) -> Result<Self, &'static str> {
        let (claim, subject, block, daa, blue): G14Anchor = borsh::from_slice(raw).map_err(|_| "invalid selected G14 anchor")?;
        if ordinal == 0 || block == Hash64::default() { return Err("invalid G14 Final position"); }
        Ok(Self { ordinal, claim, subject, block, daa, blue })
    }

    fn eligible(&self, state: &PalwChainStateV2, after_blue: u64, daa: u64) -> Result<bool, &'static str> {
        Ok(self.blue > after_blue && self.daa <= daa && state.qf1_same_v5_anchor(self)?
            && state.qf1_v5_release_court_ready(self.claim, daa)?)
    }
}

pub(super) enum AnchorSelection {
    Ready(Vec<EconomicAnchorRow>),
    Insufficient,
    Incomplete,
}

pub(super) struct EconomicAnchorPage {
    pub read: usize,
    pub next: EconomicAnchorCursor,
    pub eligible: Vec<EconomicAnchorRow>,
}

fn g14_anchor_key(ordinal: u64) -> Vec<u8> {
    [G14_ANCHOR.as_slice(), &ordinal.to_be_bytes()].concat()
}

fn deferred_award_due_key(expires_at: u64, claim: Hash64) -> Vec<u8> {
    scoped_deferred_award_due_key(DEFERRED_AWARD_DUE, expires_at, claim)
}
fn scoped_deferred_award_due_key(prefix: &[u8; 8], expires_at: u64, claim: Hash64) -> Vec<u8> {
    [prefix.as_slice(), &expires_at.to_be_bytes(), claim.as_byte_slice()].concat()
}
fn pending_deferred_award_due(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1, expires_at: u64, claim: Hash64,
) -> std::io::Result<Option<(Vec<u8>, Hash64)>> {
    let mut found = None;
    for prefix in [DEFERRED_AWARD_DUE, MINIMAL_DEFERRED_AWARD_DUE] {
        let k = scoped_deferred_award_due_key(prefix, expires_at, claim);
        if let Some(raw) = route.aux.get(&(TABLE, k.clone())) {
            if found.is_some() {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "two deferred award due owners"));
            }
            found = Some((k, borsh::from_slice(raw)?));
        }
    }
    Ok(found)
}

fn update_deferred_award_window(
    builder: &mut TransitionBuilder<'_>, claim: Hash64, reservation: Hash64, last_award_daa: u64,
) -> Result<(), PalwStateV2Error> {
    update_deferred_award_window_scoped(builder, claim, reservation, last_award_daa, DEFERRED_AWARD_DUE)
}
fn update_deferred_award_window_scoped(
    builder: &mut TransitionBuilder<'_>, claim: Hash64, reservation: Hash64,
    last_award_daa: u64, initial_prefix: &[u8; 8],
) -> Result<(), PalwStateV2Error> {
    let bad = PalwStateV2Error::DeltaMismatch;
    let expires_at = last_award_daa.checked_add(1).ok_or(bad("deferred award deadline overflow"))?;
    let mut prefix = initial_prefix;
    if let Some((owner, old)) = builder.state.qf1_deferred_award_window(claim) {
        if owner != reservation || expires_at > old { return Err(bad("deferred award window changed its owner or grew")); }
        let pending = builder.state.kernel_route.as_ref()
            .map(|route| pending_deferred_award_due(route, old, claim)).transpose()
            .map_err(|_| bad("invalid deferred award due owner"))?.flatten();
        if let Some((k, due_owner)) = &pending {
            if *due_owner != owner { return Err(bad("invalid deferred award due owner")); }
            if k.starts_with(MINIMAL_DEFERRED_AWARD_DUE) { prefix = MINIMAL_DEFERRED_AWARD_DUE; }
        }
        if pending.is_none() {
            if let Some(route) = builder.state.kernel_route.as_ref() {
                if minimal_expiry::snapshot_is_minimal(route, claim, owner, old)
                    .map_err(|_| bad("invalid deferred award contract source"))? {
                    return Err(bad("minimal deferred award lost its due index"));
                }
            }
        }
        if expires_at == old { return Ok(()); }
        builder.write_kernel_row(TABLE, pending.map_or_else(|| deferred_award_due_key(old, claim), |p| p.0), None)?;
    }
    builder.write_kernel_row_encoded_v1(TABLE, &public_key(DEFERRED_AWARD_WINDOW, claim), Some(&(reservation, expires_at)))?;
    builder.write_kernel_row_encoded_v1(TABLE, &scoped_deferred_award_due_key(prefix, expires_at, claim), Some(&reservation))
}

pub(super) fn consume_deferred_award_window(
    builder: &mut TransitionBuilder<'_>, claim: Hash64, reservation: Hash64, daa: u64,
) -> Result<(), PalwStateV2Error> {
    let bad = PalwStateV2Error::DeltaMismatch;
    let (owner, expires_at) = builder.state.qf1_deferred_award_window(claim).ok_or(bad("missing deferred award window"))?;
    let (due, due_owner) = builder.state.kernel_route.as_ref()
        .map(|route| pending_deferred_award_due(route, expires_at, claim)).transpose()
        .map_err(|_| bad("invalid deferred award due owner"))?.flatten()
        .ok_or(bad("deferred award window is no longer available"))?;
    let minimal = minimal_expiry::snapshot_is_minimal(
        builder.state.kernel_route.as_ref().ok_or(bad("missing deferred award route"))?, claim, owner, expires_at)
        .map_err(|_| bad("invalid deferred award contract source"))?;
    if owner != reservation || daa >= expires_at || due_owner != reservation
        || due.starts_with(MINIMAL_DEFERRED_AWARD_DUE) != minimal
    {
        return Err(bad("deferred award window is no longer available"));
    }
    builder.write_kernel_row(TABLE, due, None)
}

pub(super) fn expire_deferred_awards(
    builder: &mut TransitionBuilder<'_>, now: u64,
) -> Result<(), PalwStateV2Error> {
    let bad = PalwStateV2Error::DeltaMismatch;
    while let Some(route) = builder.state.kernel_route.as_ref() {
        let Some(((table, key), raw)) = route.aux.range((TABLE, DEFERRED_AWARD_DUE.to_vec())..).next() else { break };
        if *table != TABLE || !key.starts_with(DEFERRED_AWARD_DUE) { break; }
        let (expires_at, claim) = decode_deferred_award_due_key(key).ok_or(bad("malformed deferred award expiry key"))?;
        if now < expires_at { break; }
        let due = key.clone();
        let reservation: Hash64 = borsh::from_slice(raw).map_err(|_| bad("malformed deferred award expiry value"))?;
        expire_deferred_award_due(builder, claim, reservation, expires_at, due)?;
    }
    Ok(())
}

mod minimal_expiry;
#[cfg(test)]
pub(in crate::palw_state_v2) use minimal_expiry::tests::wallet_award_source;
mod award_inventory;
use award_inventory::OriginalPage;
pub(super) use minimal_expiry::{sweep_minimal_deferred_awards, pinned_minimal_award_reservations};

/// Release and terminal disposition share the existing native budget journal.
/// No Award, monetary source, or positive consumption is manufactured.
fn expire_deferred_award_due(
    builder: &mut TransitionBuilder<'_>, claim: Hash64, reservation: Hash64,
    expires_at: u64, due: Vec<u8>,
) -> Result<(), PalwStateV2Error> {
    use super::palw_bond_budget_fold_v1::PalwBudgetGrowthV1;
    let bad = PalwStateV2Error::DeltaMismatch;
    let pending = builder.state.kernel_route.as_ref()
        .map(|route| pending_deferred_award_due(route, expires_at, claim)).transpose()
        .map_err(|_| bad("invalid deferred award due owner"))?.flatten();
    if builder.state.qf1_deferred_award_window(claim) != Some((reservation, expires_at))
        || builder.state.moe3_award_receipt(claim).is_some() || builder.state.qf1_expired_award(claim).is_some()
        || pending != Some((due.clone(), reservation))
    {
        return Err(bad("deferred award expiry differs from its pending reservation"));
    }
    let released = builder.bond_budget_op(PalwBudgetGrowthV1::point(), |budget, _, journal|
        budget.expire_unawarded_exec_reward(&reservation, journal)
    )?.ok_or(bad("deferred award expiry has no bond budget"))?
        .map_err(|why| PalwStateV2Error::BondBudgetRefused(format!("deferred award expiry: {why:?}")))?;
    builder.write_kernel_row_encoded_v1(TABLE, &public_key(DEFERRED_AWARD_EXPIRED, claim),
        Some(&(reservation, expires_at, released)))?;
    builder.write_kernel_row(TABLE, due, None)
}

fn decode_deferred_award_due_key(key: &[u8]) -> Option<(u64, Hash64)> {
    let suffix = key.strip_prefix(DEFERRED_AWARD_DUE).or_else(|| key.strip_prefix(MINIMAL_DEFERRED_AWARD_DUE))?;
    let (expiry, claim) = suffix.split_first_chunk::<8>()?;
    Some((u64::from_be_bytes(*expiry), Hash64::from_bytes(claim.try_into().ok()?)))
}

/// Recover the signed post-Final liability clock, bound to the selected Final.
pub(super) fn post_final_permit_horizon(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1, claim: Hash64,
) -> Result<Option<(Hash64, u64)>, &'static str> {
    if !route.aux.contains_key(&(TABLE, public_key(POST_FINAL_CONTRACT, claim))) { return Ok(None); }
    let subject: Hash64 = route.aux_row(TABLE, &public_key(POST_FINAL_SUBJECT, claim))
        .ok_or("post-Final permit missing subject")?;
    let receipt: PublicFinalReceipt = route.aux_row(TABLE, &public_key(PUBLIC_FINAL, subject))
        .ok_or("post-Final permit missing Final")?;
    let clock: Deadlines = route.aux_row(TABLE, &public_key(CLOCKS, claim))
        .ok_or("post-Final permit missing Court clock")?;
    if receipt.claim != claim || receipt.final_daa < clock.accepted {
        return Err("post-Final permit differs from Final");
    }
    Ok(Some((subject, clock.liability_until)))
}

pub(super) fn deferred_award_contract(route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1, claim: Hash64) -> Option<DeferredAwardTerms> {
    let (policy_digest, last_award_daa, economic_depth) = route.aux_row(TABLE, &public_key(DEFERRED_AWARD_CONTRACT, claim))?;
    Some(DeferredAwardTerms { policy_digest, last_award_daa, economic_depth })
}
wire_struct!(PostFinalTerms; u64, u64, u64, u64);

const LOCAL_SIGNED_REGISTRATION: &[u8; 8] = b"G14LREG1";
const LOCAL_EVIDENCE_CONTRACT: &[u8; 8] = crate::palw_tb1::exec_registration::LOCAL_EVIDENCE_TAG;

pub(super) fn split_filing_policy(route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1, claim: Hash64)
    -> Option<crate::palw_tb1::winner_capacity::SplitFilingPolicy> {
    route.aux_row(TABLE, &public_key(SPLIT_FILING_CONTRACT, claim))
}

pub(super) fn local_evidence_contract(route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1, claim: Hash64)
    -> Option<(crate::palw_tb1::winner_capacity::LocalEvidencePolicy, Hash64)> {
    let row = route.aux.get(&(TABLE, public_key(LOCAL_EVIDENCE_CONTRACT, claim)))?;
    borsh::from_slice(row).ok()
}

pub(super) const CLAIM_SERVICE_RATE: &[u8; 8] = b"G14VCLM1";
const COVERED_MATERIAL_SERVICE: &[u8; 8] = b"G14MSRV2";
const MATERIAL_SERVICE: &[u8; 8] = b"G14MSRV1";
const MATERIAL_RESERVED_UNTIL: &[u8; 8] = b"G14MRSV1";
pub(super) const MATERIAL_PENDING: &[u8; 8] = b"G14MPND1";
pub(super) const SUPPLIER_TERMS: &[u8;8] = b"G14SCNT1";
use crate::palw_tb1::material_supplier::{SupplierFunding, SupplierTerms};
pub(super) const SUPPLIER_CHANGE: &[u8;8] = b"G14SCH02";
const SUPPLIER_INPUT_OWNER: &[u8;8] = b"G14SOWN2";
pub(super) const SUPPLIER_FUNDING: &[u8;8] = b"G14SFND2";
const SUPPLIER_DEFAULT_DUE: &[u8;8] = b"G14SDUE2";
const SUPPLIER_DEFAULT: &[u8;8] = b"G14SDEF2";
impl PalwStateCarriageV2 {
    /// Include the separate financial owner even when all Court rows have
    /// clocks. A released heavy payload can leave an award outstanding.
    pub fn qf1_needs_legacy_scan_v1(&self) -> std::io::Result<bool> {
        let Some(route) = &self.kernel_route else { return Ok(false) };
        for ((_, key), _) in route.aux.range((TABLE, vec![b'R'])..(TABLE, vec![b'S'])) {
            let id = Hash64::try_from_slice(&key[1..]).map_err(|_| std::io::ErrorKind::InvalidData)?;
            if !route.aux.contains_key(&(TABLE,public_key(CLOCKS,id)))
                || !route.aux.contains_key(&(TABLE,public_key(SOURCE_CLOSE,id)))
                || award_inventory::may_need_source(route, id) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// For a carriage already authenticated against its stored root.
    pub fn qf1_collect_source_hashes(&self, hashes: &mut crate::BlockHashSet) -> std::io::Result<()> {
        collect_source_hashes(self.kernel_route.as_ref(), hashes)
    }
}

fn collect_source_hashes(
    route: Option<&crate::palw_kernel_route_v1::PalwKernelRouteStateV1>,
    hashes: &mut crate::BlockHashSet,
) -> std::io::Result<()> {
    let Some(route) = route else { return Ok(()) };
    for ((table, key), _) in route.aux.range((TABLE, SOURCE_META.to_vec())..) {
        let Some(suffix) = key.strip_prefix(SOURCE_META.as_slice()).filter(|_| *table == TABLE) else { break };
        hashes.insert(Hash64::try_from_slice(suffix).map_err(|_| std::io::ErrorKind::InvalidData)?);
    }
    Ok(())
}

#[test]
fn court_pin_projection_preserves_union_and_rejects_malformed_source_keys() {
    use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};
    let h = Hash64::from_u64_word;
    let mut state = PalwChainStateV2::genesis();
    let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(71), h(72)), None, Default::default());
    route.aux.insert((TABLE, public_key(SOURCE_META, h(3))), vec![]);
    route.aux.insert((TABLE, public_key(SOURCE_PART, h(4))), vec![]);
    state.kernel_route = Some(route);
    let snapshot = PalwStateCarriageV2::from_state(&state);
    let mut pins = crate::BlockHashSet::default();
    snapshot.qf1_collect_source_hashes(&mut pins).unwrap();
    assert_eq!(pins.len(), 1);
    assert!(pins.contains(&h(3)));
    let route = state.kernel_route.as_mut().unwrap();
    route.aux.remove(&(TABLE, public_key(SOURCE_META, h(3))));
    route.aux.insert((TABLE, public_key(SOURCE_META, h(5))), vec![]);
    state.qf1_collect_source_hashes(&mut pins).unwrap();
    assert_eq!(pins.len(), 2);
    assert!(pins.contains(&h(3)) && pins.contains(&h(5)));
    state.kernel_route.as_mut().unwrap().aux.insert((TABLE, SOURCE_META.to_vec()), vec![]);
    assert!(state.qf1_collect_source_hashes(&mut pins).is_err());
    assert!(PalwStateCarriageV2::from_state(&state).qf1_collect_source_hashes(&mut pins).is_err());
}

const SOURCE_META: &[u8;8] = b"G14SRCM1";
const SOURCE_PART: &[u8;8] = b"G14SRCP1";
// Use the already bounded parameter fragment row size for snapshot transport.
const SOURCE_PART_BYTES: usize = crate::palw_qf1::hex64_history::PARAM_FRAGMENT_BYTES;
const MATERIAL_FUNDED_INPUTS: &[u8;8] = b"G14MFI02";
const MATERIAL_FUNDED_BLOCK: &[u8;8] = b"G14MFB02";
wire_struct!(SupplierFunding; u64, u64, u64, u64, crate::tx::TransactionOutpoint, crate::tx::TransactionOutpoint, u64, u64, bool);
wire_struct!(SupplierTerms; PalwBondKeyV2, u64, u64, u64, u64);
pub(super) const REQUEST_SUPPLIER: &[u8;8] = b"G14MSUP1";
pub(super) const SUPPLIER_FEE_REMAINING: &[u8;8] = b"G14SFEE1";
const MATERIAL_TURN_DUE: &[u8;8] = b"G14MTD01";
const MATERIAL_EMPTY_BLOCK: &[u8;8] = b"G14MEB01";
// A catch-up marker is a scheduling hint for an already funded coordinate.
// The original interval and any supplier-attribution evidence stay immutable.
const REQUEST_RETRY: &[u8;8] = b"G14MRTY1";
const REQUEST_TURN: &[u8;8] = b"G14MTRN1";
pub(super) const REQUEST_AT: &[u8;8] = b"G14MQAT1";
const MATERIAL_DUE: &[u8;8] = b"G14MDUE1";
pub(super) const HARD_DUE: &[u8;8] = b"G14HARD1";
const HARD_CLOSED: &[u8; 8] = b"G14HEND1";
const EXPIRED_HOLD: &[u8;8] = b"G14HOLD1";
const SOURCE_CLOSE: &[u8;8] = b"G14CLSE1";
const FIRST_NOTICE: &[u8; 8] = b"G14NTC01";
use crate::palw_tb1::winner_clock::Deadlines;
wire_struct!(Deadlines; u64, u64, u64, u64, u64, u64, u64, u32);
const TILE_ROOT: &[u8; 8] = b"G14TROT1";

fn tile_root_key(claim: Hash64, position: u32) -> Vec<u8> {
    let mut key = public_key(TILE_ROOT, claim);
    key.extend(position.to_be_bytes());
    key
}

const PARAMETER_PART: &[u8; 8] = b"G14WPAR1";

fn parameter_key(original: Hash64, index: u32) -> Vec<u8> {
    let mut key = public_key(PARAMETER_PART, original);
    key.extend(index.to_be_bytes());
    key
}

const OPENING_PART: &[u8; 8] = b"G14WPRT1";
fn opening_part_key(original: Hash64, actor: Hash64) -> Vec<u8> {
    let mut key = public_key(OPENING_PART, original);
    key.extend(actor.as_byte_slice());
    key
}

const OPENING_REPLY: &[u8; 8] = b"G14WOPR1";
const OPENING_COUNT: &[u8; 8] = b"G14OCNT1";
const OPENING_EXHAUSTED: &[u8; 8] = b"G14OEXH1";
const OPENING_BYTES: &[u8; 8] = b"G14WOPB1";
const PUBLIC_ORIGINAL: &[u8; 8] = b"FOW1G14A";
pub(super) const PUBLIC_FINAL: &[u8; 8] = b"FOW1G14F";

/// The versioned minimal Original retains its signed finite DAA reservation
/// schedule. Its public six-hour clock and confirmation origin have separate
/// native receipts; a Final never fabricates an old G14 maturity anchor.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum RestoredFinalSchedule { Legacy, MinimalOriginal }
impl RestoredFinalSchedule {
    fn notice(self,terms:PostFinalTerms,accepted:u64,signed_notice:u64,final_daa:Option<u64>)->Option<u64> {
        if final_daa.is_some_and(|at|at<accepted||at>terms.last_final_daa){return None}
        match (self,final_daa) {
            (Self::Legacy,Some(at))=>terms.notice_until(at),
            _=>accepted.checked_add(signed_notice),
        }
    }
    fn award_limit(self,terms:PostFinalTerms,award:DeferredAwardTerms,final_daa:Option<u64>)->Option<u64> {
        if final_daa.is_some_and(|at|at>terms.last_final_daa){return None}
        match (self,final_daa) {
            (Self::Legacy,Some(at))=>award.last_award_at(terms,at),
            _=>Some(award.last_award_daa),
        }
    }
    fn anchors_match(self,final_present:bool,legacy_anchor_present:bool)->bool {
        match self {Self::Legacy=>final_present==legacy_anchor_present,Self::MinimalOriginal=>!legacy_anchor_present}
    }
}
fn restored_final_schedule(route:&crate::palw_kernel_route_v1::PalwKernelRouteStateV1,claim:Hash64)
    ->std::io::Result<RestoredFinalSchedule> {
    // read_source authenticates the version, profile, Original receipt, native
    // EXEC close and actual signed Job source. A marker or malformed source
    // cannot select the new restore branch, and errors never fall back to old.
    Ok(if super::gc2_original_receipt::read_source(route,claim)?
        .is_some_and(|source|source.version==crate::palw_gc2::registration::MINIMAL_REVIEW_VERSION) {
        RestoredFinalSchedule::MinimalOriginal
    } else {RestoredFinalSchedule::Legacy})
}

/// Each new EXEC service window owns its reservation until assignment. Old
/// fixed-bucket reservations can predate the separate material quantity row.
pub(crate) fn check_winner_stock_snapshot(route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1) -> std::io::Result<()> {
    use super::palw_court_capacity_fold_v1::{WINNER_COURT_SLOT, WINNER_MATERIAL_BYTES, WINNER_SERVICE_WINDOW, WINNER_STOCK_SLOT};
    let corrupt = || std::io::Error::new(std::io::ErrorKind::InvalidData, "inconsistent winner Court reservation");
    super::palw_court_capacity_fold_v1::check_original_cutoff_snapshot(route).map_err(|_| corrupt())?;
    let mut owners = std::collections::BTreeMap::new();
    for prefix in [WINNER_COURT_SLOT, WINNER_STOCK_SLOT, WINNER_SERVICE_WINDOW] {
        for ((_, key), raw) in route.aux.range((TABLE, prefix.to_vec())..)
            .take_while(|((table, key), _)| *table == TABLE && key.starts_with(prefix))
        {
            let key: &[u8; 80] = key.as_slice().try_into().map_err(|_| corrupt())?;
            let reservation = Hash64::from_bytes(key[16..].try_into().map_err(|_| corrupt())?);
            let owner = super::palw_court_capacity_fold_v1::decode_winner_slot_owner(key, raw).map_err(|_| corrupt())?;
            if owners.insert(reservation, owner).is_some() { return Err(corrupt()); }
            if prefix != WINNER_COURT_SLOT && !route.aux.contains_key(&(TABLE, public_key(WINNER_MATERIAL_BYTES, reservation))) {
                return Err(corrupt());
            }
        }
    }
    for ((_, key), raw) in route.aux.range((TABLE, WINNER_MATERIAL_BYTES.to_vec())..)
        .take_while(|((table, key), _)| *table == TABLE && key.starts_with(WINNER_MATERIAL_BYTES))
    {
        let reservation = Hash64::from_bytes(key[8..].try_into().map_err(|_| corrupt())?);
        if !owners.contains_key(&reservation) || borsh::from_slice::<u64>(raw)? == 0 { return Err(corrupt()); }
    }
    for ((_, key), raw) in route.aux.range((TABLE, SPLIT_FILING_CONTRACT.to_vec())..)
        .take_while(|((table, key), _)| *table == TABLE && key.starts_with(SPLIT_FILING_CONTRACT)) {
        let claim = Hash64::from_bytes(key[8..].try_into().map_err(|_| corrupt())?);
        let policy: crate::palw_tb1::winner_capacity::SplitFilingPolicy = borsh::from_slice(raw)?;
        let (local, _) = local_evidence_contract(route, claim).ok_or_else(corrupt)?;
        let clock: Deadlines = route.aux_row(TABLE, &public_key(CLOCKS, claim)).ok_or_else(corrupt)?;
        if !policy.valid() || policy.from_daa != local.from_daa || clock.accepted < policy.from_daa { return Err(corrupt()); }
    }
    for prefix in [LOCAL_EVIDENCE_CONTRACT, LOCAL_SIGNED_REGISTRATION] {
        for ((_, key), _) in route.aux.range((TABLE, prefix.to_vec())..)
            .take_while(|((table, key), _)| *table == TABLE && key.starts_with(prefix)) {
            let claim = Hash64::from_bytes(key[8..].try_into().map_err(|_| corrupt())?);
            let (local, _root) = local_evidence_contract(route, claim).ok_or_else(corrupt)?;
            let (signed, _): (crate::palw_tb1::winner_clock::Policy, Hash64) =
                route.aux_row(TABLE, &public_key(LOCAL_SIGNED_REGISTRATION, claim)).ok_or_else(corrupt)?;
            let clocks: Deadlines = route.aux_row(TABLE, &public_key(CLOCKS, claim)).ok_or_else(corrupt)?;
            if !signed.valid() || !local.valid() || clocks.accepted < local.from_daa
                || clocks.evidence_bytes == 0 || clocks.evidence_bytes > signed.evidence_bytes
                || clocks.source_body_bytes != signed.source_body_bytes || clocks.max_position_tiles != signed.max_position_tiles
                || !route.aux.contains_key(&(TABLE, public_key(CLAIM_SERVICE_RATE, claim))) { return Err(corrupt()); }
        }
    }
    for ((_, key), raw) in route.aux.range((TABLE, POST_FINAL_SUBJECT.to_vec())..)
        .take_while(|((table, key), _)| *table == TABLE && key.starts_with(POST_FINAL_SUBJECT)) {
        let claim = Hash64::from_bytes(key[8..].try_into().map_err(|_| corrupt())?);
        let subject: Hash64 = borsh::from_slice(raw)?;
        let receipt: PublicFinalReceipt = route.aux_row(TABLE, &public_key(PUBLIC_FINAL, subject)).ok_or_else(corrupt)?;
        if receipt.claim != claim || !route.aux.contains_key(&(TABLE, public_key(POST_FINAL_CONTRACT, claim))) {
            return Err(corrupt());
        }
    }
    for ((_, key), raw) in route.aux.range((TABLE, POST_FINAL_CONTRACT.to_vec())..)
        .take_while(|((table, key), _)| *table == TABLE && key.starts_with(POST_FINAL_CONTRACT)) {
        let claim = Hash64::from_bytes(key[8..].try_into().map_err(|_| corrupt())?);
        let (terms, owner_registration): (PostFinalTerms, Hash64) = borsh::from_slice(raw)?;
        let (signed_clock, registration): (crate::palw_tb1::winner_clock::Policy, Hash64) =
            route.aux_row(TABLE, &public_key(LOCAL_SIGNED_REGISTRATION, claim)).ok_or_else(corrupt)?;
        let clock: Deadlines = route.aux_row(TABLE, &public_key(CLOCKS, claim)).ok_or_else(corrupt)?;
        let hard = terms.latest_adjudication_daa(signed_clock).ok_or_else(corrupt)?;
        let subject_key = public_key(POST_FINAL_SUBJECT, claim);
        let final_daa = match route.aux.get(&(TABLE, subject_key)) {
            Some(raw) => {
                let subject: Hash64 = borsh::from_slice(raw)?;
                let receipt: PublicFinalReceipt = route.aux_row(TABLE, &public_key(PUBLIC_FINAL, subject)).ok_or_else(corrupt)?;
                if receipt.claim != claim || receipt.final_daa < clock.accepted { return Err(corrupt()); }
                Some(receipt.final_daa)
            }
            None => None,
        };
        let expected_notice = restored_final_schedule(route,claim)?
            .notice(terms,clock.accepted,signed_clock.notice,final_daa);
        if expected_notice != Some(clock.notice_until) || registration != owner_registration || split_filing_policy(route, claim).is_none()
            || terms.miner_liability_sompi == 0 || terms.panel_liability_sompi == 0
            || clock.accepted > terms.last_final_daa || hard > clock.hard_until
            || hard > clock.material_until || hard > clock.liability_until { return Err(corrupt()); }
    }
    let mut award_reservations = std::collections::BTreeSet::new();
    for ((_, key), raw) in route.aux.range((TABLE, DEFERRED_AWARD_CONTRACT.to_vec())..)
        .take_while(|((table, key), _)| *table == TABLE && key.starts_with(DEFERRED_AWARD_CONTRACT)) {
        let claim = Hash64::from_bytes(key[8..].try_into().map_err(|_| corrupt())?);
        let (digest, limit, depth): (Hash64, u64, u64) = borsh::from_slice(raw)?;
        let (terms, _): (PostFinalTerms, Hash64) = route.aux_row(TABLE, &public_key(POST_FINAL_CONTRACT, claim)).ok_or_else(corrupt)?;
        let award = DeferredAwardTerms::from_policy(digest, terms, limit, depth)
            .filter(|award| award.last_award_daa == limit).ok_or_else(corrupt)?;
        let (reservation, expires_at): (Hash64, u64) = route.aux_row(TABLE, &public_key(DEFERRED_AWARD_WINDOW, claim))
            .ok_or_else(corrupt)?;
        // Court slots can age out before a later snapshot. While retained, the
        // assignment must still identify the Original that owns this window.
        if !award_reservations.insert(reservation) || owners.get(&reservation).is_some_and(|owner| *owner != Some(claim)) {
            return Err(corrupt());
        }
        let final_daa = if let Some(subject) = route.aux_row::<Hash64>(TABLE, &public_key(POST_FINAL_SUBJECT, claim)) {
            let receipt: PublicFinalReceipt = route.aux_row(TABLE, &public_key(PUBLIC_FINAL, subject)).ok_or_else(corrupt)?;
            if receipt.claim!=claim{return Err(corrupt())}
            Some(receipt.final_daa)
        } else { None };
        let expected_limit = restored_final_schedule(route,claim)?.award_limit(terms,award,final_daa).ok_or_else(corrupt)?;
        let pending = pending_deferred_award_due(route, expires_at, claim)?;
        let minimal = minimal_expiry::snapshot_is_minimal(route, claim, reservation, expires_at)?;
        if pending.as_ref().is_some_and(|(k, _)| k.starts_with(MINIMAL_DEFERRED_AWARD_DUE) != minimal) {
            return Err(corrupt());
        }
        let due = pending.map(|(_, owner)| owner);
        let expired: Option<(Hash64, u64, u64)> = route.aux_row(TABLE, &public_key(DEFERRED_AWARD_EXPIRED, claim));
        let consumed: Option<super::moe3_award::AwardReceipt> =
            route.aux_row(TABLE, &super::moe3_award::row(b'r', claim.as_byte_slice()));
        if expected_limit.checked_add(1) != Some(expires_at)
            || due.is_some_and(|owner| owner != reservation)
            || expired.is_some_and(|(owner, at, _)| (owner, at) != (reservation, expires_at))
            || consumed.as_ref().is_some_and(|receipt| receipt.reservation != reservation)
            || usize::from(due.is_some()) + usize::from(expired.is_some()) + usize::from(consumed.is_some()) != 1
        {
            return Err(corrupt());
        }
    }
    for prefix in [DEFERRED_AWARD_WINDOW, DEFERRED_AWARD_EXPIRED] {
        for ((_, key), _) in route.aux.range((TABLE, prefix.to_vec())..)
            .take_while(|((table, key), _)| *table == TABLE && key.starts_with(prefix)) {
            let claim = Hash64::from_bytes(key[8..].try_into().map_err(|_| corrupt())?);
            if deferred_award_contract(route, claim).is_none() { return Err(corrupt()); }
        }
    }
    for prefix in [DEFERRED_AWARD_DUE, MINIMAL_DEFERRED_AWARD_DUE] {
        for ((_, key), raw) in route.aux.range((TABLE, prefix.to_vec())..)
            .take_while(|((table, key), _)| *table == TABLE && key.starts_with(prefix)) {
            let (expires_at, claim) = decode_deferred_award_due_key(key).ok_or_else(corrupt)?;
            let reservation: Hash64 = borsh::from_slice(raw)?;
            if deferred_award_contract(route, claim).is_none()
                || route.aux_row(TABLE, &public_key(DEFERRED_AWARD_WINDOW, claim)) != Some((reservation, expires_at))
            {
                return Err(corrupt());
            }
        }
    }
    let mut previous = (0u64, 0u64, None);
    for ((_, key), raw) in route.aux.range((TABLE, G14_ANCHOR.to_vec())..)
        .take_while(|((table, key), _)| *table == TABLE && key.starts_with(G14_ANCHOR)) {
        let ordinal = u64::from_be_bytes(key[8..].try_into().map_err(|_| corrupt())?);
        let (claim, subject, block, daa, blue): G14Anchor = borsh::from_slice(raw)?;
        let finality: PublicFinalReceipt = route.aux_row(TABLE, &public_key(PUBLIC_FINAL, subject)).ok_or_else(corrupt)?;
        if previous.0.checked_add(1) != Some(ordinal)
            || previous.2.is_some_and(|(prev_blue, prev_block)| daa < previous.1 || blue <= prev_blue || block == prev_block)
            || block == Hash64::default()
            || route.aux_row(TABLE, &public_key(G14_CLAIM_ANCHOR, claim)) != Some(ordinal)
            || deferred_award_contract(route, claim).is_none()
            || route.aux_row(TABLE, &public_key(POST_FINAL_SUBJECT, claim)) != Some(subject)
            || (finality.claim, finality.final_daa) != (claim, daa)
        {
            return Err(corrupt());
        }
        previous = (ordinal, daa, Some((blue, block)));
    }
    for ((_, key), raw) in route.aux.range((TABLE, G14_CLAIM_ANCHOR.to_vec())..)
        .take_while(|((table, key), _)| *table == TABLE && key.starts_with(G14_CLAIM_ANCHOR)) {
        let claim = Hash64::from_bytes(key[8..].try_into().map_err(|_| corrupt())?);
        let ordinal: u64 = borsh::from_slice(raw)?;
        if route.aux_row::<G14Anchor>(TABLE, &g14_anchor_key(ordinal)).is_none_or(|anchor| anchor.0 != claim) {
            return Err(corrupt());
        }
    }
    for ((_, key), _) in route.aux.range((TABLE, DEFERRED_AWARD_CONTRACT.to_vec())..)
        .take_while(|((table, key), _)| *table == TABLE && key.starts_with(DEFERRED_AWARD_CONTRACT)) {
        let claim = Hash64::from_bytes(key[8..].try_into().map_err(|_| corrupt())?);
        if !restored_final_schedule(route,claim)?.anchors_match(
            route.aux.contains_key(&(TABLE,public_key(POST_FINAL_SUBJECT,claim))),
            route.aux.contains_key(&(TABLE,public_key(G14_CLAIM_ANCHOR,claim))),
        ) { return Err(corrupt()); }
    }
    restore::validate_snapshot(route)?;
    super::gc2_protocol_profile::validate_snapshot(route)?;
    super::gc2_dealer_funding::consent::validate_snapshot(route)?;
    super::gc2_dealer_lifecycle::plan2::validate_snapshot(route)?;
    super::gc2_original_receipt::validate_snapshot(route)?;
    super::gc2_panel_v2::validate_snapshot(route)?;
    super::gc2_dealer_publication::validate_snapshot(route)?;
    super::gc2_certification::validate_snapshot(route)?;
    super::court6h::validate_snapshot(route)?;
    super::gc2_fault_receipt::validate_snapshot(route)?;
    super::common_admission::retired_index::validate_snapshot(route)?;
    super::bmr1::qf1::check_suspensions(route)?;
    super::bmr1::common_tb1::validate_snapshot(route)?;
    supplier_turn::validate_retries(route)?;
    selected_v3::validate_snapshot(route)?;
    split_cases::validate_snapshot(route)?;
    split_duties::validate_snapshot(route)?;
    position::validate_snapshot(route)?;
    direct::validate_snapshot(route)?;
    restart_receipts::validate_snapshot(route)?;
    succession::validate_snapshot(route)?;
    edge_booking::validate_snapshot(route)?;
    shared_parameters::validate_snapshot(route)?;
    super::palw_court_capacity_fold_v1::validate_service_vector_snapshot(route).map_err(|_| corrupt())?;
    shared_openings::validate_snapshot(route)?;
    for ((_, key), raw) in route.aux.range((TABLE, CLAIM_SERVICE_RATE.to_vec())..)
        .take_while(|((table, key), _)| *table == TABLE && key.starts_with(CLAIM_SERVICE_RATE))
    {
        let claim = Hash64::from_bytes(key[8..].try_into().map_err(|_| corrupt())?);
        let rate: crate::palw_tb1::winner_capacity::ServiceVector = borsh::from_slice(raw)?;
        if rate.compute_mass == 0 || rate.transient_mass == 0 || rate.verification_units == 0
            || !route.aux.contains_key(&(TABLE, public_key(COVERED_MATERIAL_SERVICE, claim))) {
            return Err(corrupt());
        }
    }
    for ((_, key), raw) in route.aux.range((TABLE, COVERED_MATERIAL_SERVICE.to_vec())..)
        .take_while(|((table, key), _)| *table == TABLE && key.starts_with(COVERED_MATERIAL_SERVICE))
    {
        let claim = Hash64::from_bytes(key[8..].try_into().map_err(|_| corrupt())?);
        let (interval, tail, slack): (u64, u64, u64) = borsh::from_slice(raw)?;
        let clock: Deadlines = route.aux_row(TABLE, &public_key(CLOCKS, claim)).ok_or_else(corrupt)?;
        if interval == 0 || tail == 0 || route.aux.contains_key(&(TABLE, public_key(MATERIAL_SERVICE, claim)))
            || clock.notice_until.checked_add(tail).and_then(|n| n.checked_add(slack)).is_none_or(|n| n > clock.hard_until) {
            return Err(corrupt());
        }
    }
    Ok(())
}

pub(super) fn post_final_refutation(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1, claim: Hash64,
) -> Result<Option<Hash64>, &'static str> {
    if !route.aux.contains_key(&(TABLE, public_key(POST_FINAL_CONTRACT, claim))) { return Ok(None); }
    Ok(checked_first_refutation(route, claim)?.map(|receipt| receipt.decision))
}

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

fn supplier_batch_start(end_exclusive: u64, interval: u64, coordinates: usize) -> Option<u64> {
    if interval == 0 || coordinates == 0 { return None; }
    end_exclusive.checked_sub(u64::try_from(coordinates).ok()?.checked_mul(interval)?)
}

fn uncontested_turn_prefix(end_exclusive: u64, interval: u64, coordinates: usize,
    mut unavailable: impl FnMut(u64, u64) -> bool) -> Option<usize> {
    let mut turn = supplier_batch_start(end_exclusive, interval, coordinates)?;
    for index in 0..coordinates {
        let after = turn.checked_add(interval)?;
        if unavailable(turn, after) { return Some(index); }
        turn = after;
    }
    Some(coordinates)
}

#[cfg(test)]
mod supplier_batch_quote_tests {
    use super::uncontested_turn_prefix;

    #[test]
    fn accounts_for_competing_claims_on_the_exact_assigned_starts() {
        // Three opportunities at 11, 14 and 17. DAA 12 has a different marker.
        assert_eq!(uncontested_turn_prefix(20, 3, 3, |daa, _| daa == 14), Some(1));
        assert_eq!(uncontested_turn_prefix(20, 3, 3, |daa, _| daa == 11), Some(0));
        assert_eq!(uncontested_turn_prefix(20, 3, 3, |daa, _| daa == 12), Some(3));
        assert_eq!(uncontested_turn_prefix(2, 3, 3, |_, _| false), None);
    }
}

#[cfg(test)]
pub(super) mod post_final_tests {
    use super::*;

    #[test]
    fn minimal_final_restore_preserves_original_expiry_without_an_old_g14_anchor() {
        let h=Hash64::from_u64_word;
        let terms=PostFinalTerms{last_final_daa:20,notice_width_daa:10,
            miner_liability_sompi:20,panel_liability_sompi:15};
        let award=DeferredAwardTerms::from_policy(h(1),terms,30,2).unwrap();
        let minimal=RestoredFinalSchedule::MinimalOriginal;
        let legacy=RestoredFinalSchedule::Legacy;
        for at in [None,Some(12),Some(20)] {
            assert_eq!(minimal.notice(terms,10,30,at),Some(40));
            assert_eq!(minimal.award_limit(terms,award,at),Some(30));
            let expires=minimal.award_limit(terms,award,at).unwrap()+1;
            assert_eq!(decode_deferred_award_due_key(&deferred_award_due_key(expires,h(2))),Some((31,h(2))));
        }
        assert_eq!(legacy.notice(terms,10,30,None),Some(40));
        assert_eq!(legacy.notice(terms,10,30,Some(12)),Some(22));
        assert_eq!(legacy.award_limit(terms,award,Some(12)),Some(22));
        assert!(minimal.anchors_match(true,false));assert!(minimal.anchors_match(false,false));
        assert!(!minimal.anchors_match(true,true));assert!(!minimal.anchors_match(false,true));
        assert!(!legacy.anchors_match(true,false));assert!(legacy.anchors_match(true,true));
        for rule in [minimal,legacy] {
            assert_eq!(rule.notice(terms,10,30,Some(9)),None);
            assert_eq!(rule.notice(terms,10,30,Some(21)),None);
            assert_eq!(rule.award_limit(terms,award,Some(21)),None);
        }
    }

    #[test]
    fn final_marker_cannot_select_minimal_original_restore_and_corruption_cannot_fall_back() {
        let h=Hash64::from_u64_word;let claim=h(11);
        let mut route=crate::palw_kernel_route_v1::PalwKernelRouteStateV1::new(
            crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(h(1),h(2)),None,Default::default());
        route.aux.insert((TABLE,public_key(POST_FINAL_SUBJECT,claim)),borsh::to_vec(&h(12)).unwrap());
        assert_eq!(restored_final_schedule(&route,claim).unwrap(),RestoredFinalSchedule::Legacy);
        let key=[super::super::gc2_original_receipt::SOURCE_PREFIX,claim.as_byte_slice()].concat();
        route.aux.insert((TABLE,key),vec![crate::palw_gc2::registration::MINIMAL_REVIEW_VERSION as u8]);
        assert!(restored_final_schedule(&route,claim).is_err());
    }

    #[test]
    fn post_final_permit_horizon_restores_signed_clock_and_requires_its_final() {
        let id = |n| Hash64::from_bytes([n; 64]);
        let (claim, subject) = (id(1), id(2));
        let mut route = crate::palw_kernel_route_v1::PalwKernelRouteStateV1::new(
            crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(id(7), id(8)), None, Default::default());
        assert_eq!(post_final_permit_horizon(&route, claim).unwrap(), None);
        let terms = PostFinalTerms { last_final_daa: 12, notice_width_daa: 10,
            miner_liability_sompi: 20, panel_liability_sompi: 15 };
        route.aux.insert((TABLE, public_key(POST_FINAL_CONTRACT, claim)), borsh::to_vec(&(terms, id(3))).unwrap());
        assert!(post_final_permit_horizon(&route, claim).is_err());
        route.aux.insert((TABLE, public_key(POST_FINAL_SUBJECT, claim)), borsh::to_vec(&subject).unwrap());
        let mut receipt = PublicFinalReceipt { claim, approval: id(4), actor: id(5), duty: [6;64],
            miner: PalwBondKeyV2(crate::tx::TransactionOutpoint::new(id(7), 0)), payout: id(8), final_daa: 12 };
        route.aux.insert((TABLE, public_key(PUBLIC_FINAL, subject)), borsh::to_vec(&receipt).unwrap());
        let clock = Deadlines { accepted: 10, notice_until: 22, hard_until: 80, material_until: 100,
            liability_until: 100, evidence_bytes: 1, source_body_bytes: 1, max_position_tiles: 1 };
        route.aux.insert((TABLE, public_key(CLOCKS, claim)), borsh::to_vec(&clock).unwrap());
        assert_eq!(post_final_permit_horizon(&route, claim).unwrap(), Some((subject, 100)));
        receipt.claim = id(9);
        route.aux.insert((TABLE, public_key(PUBLIC_FINAL, subject)), borsh::to_vec(&receipt).unwrap());
        assert!(post_final_permit_horizon(&route, claim).is_err());
        receipt.claim = claim; receipt.final_daa = 9;
        route.aux.insert((TABLE, public_key(PUBLIC_FINAL, subject)), borsh::to_vec(&receipt).unwrap());
        assert!(post_final_permit_horizon(&route, claim).is_err());
    }


    // Fixture for a v5 release planner. The scan allowance is an argument of
    // this test, not a network parameter. A page is only a discovery hint.
    pub(in crate::palw_state_v2) fn selected_anchor_fixture() -> (PalwChainStateV2, Hash64) {
        let h = Hash64::from_u64_word;
        let mut state = PalwChainStateV2::genesis();
        let mut route = crate::palw_kernel_route_v1::PalwKernelRouteStateV1::new(
            crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let terms = PostFinalTerms { last_final_daa: 12, notice_width_daa: 1,
            miner_liability_sompi: 20, panel_liability_sompi: 15 };
        let award = h(9);
        for n in 0..=5u64 {
            let claim = if n == 0 { award } else { h(n + 10) };
            let subject = h(100 + n);
            let original = h(200 + n);
            let receipt = PublicFinalReceipt { claim, approval: h(300 + n), actor: h(6), duty: [7;64],
                miner: PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(8),0)), payout:h(9), final_daa:12 };
            let rows = &mut route.aux;
            rows.insert((TABLE,key(b'R',&claim.as_bytes())),borsh::to_vec(&(original,13u64)).unwrap());
            rows.insert((TABLE,public_key(POST_FINAL_CONTRACT,claim)),borsh::to_vec(&(terms,h(3))).unwrap());
            rows.insert((TABLE,public_key(POST_FINAL_SUBJECT,claim)),borsh::to_vec(&subject).unwrap());
            rows.insert((TABLE,public_key(PUBLIC_FINAL,subject)),borsh::to_vec(&receipt).unwrap());
            let clock=Deadlines { accepted:10,notice_until:13,hard_until:16,material_until:16,liability_until:16,
                evidence_bytes:100,source_body_bytes:100,max_position_tiles:1 };
            rows.insert((TABLE,public_key(CLOCKS,claim)),borsh::to_vec(&clock).unwrap());
            rows.insert((TABLE,public_key(DEFERRED_AWARD_CONTRACT,claim)),borsh::to_vec(&(h(50),13u64,3u64)).unwrap());
            if n > 0 {
                rows.insert((TABLE,public_key(G14_CLAIM_ANCHOR,claim)),borsh::to_vec(&n).unwrap());
                let anchor:G14Anchor=(claim,subject,h(400+n),12,20+n);
                rows.insert((TABLE,g14_anchor_key(n)),borsh::to_vec(&anchor).unwrap());
            }
            if n >= 4 {
                rows.insert((TABLE,key(b'O',&claim.as_bytes())),borsh::to_vec(&CourtStatus { pending:1,refuted:false }).unwrap());
            }
        }
        state.kernel_route = Some(route);
        (state, award)
    }

    #[test]
    fn evaluation_approval_is_not_a_paid_final_and_damage_does_not_reopen_signing() {
        let (mut state, _) = selected_anchor_fixture();
        let claim = Hash64::from_u64_word(800);
        let vote = Hash64::from_u64_word(801);
        let row = (TABLE, key(b'A', &claim.as_bytes()));
        assert_eq!(state.qf1_panel_approval_checked(claim).unwrap(), None);
        state.kernel_route.as_mut().unwrap().aux.insert(row.clone(), borsh::to_vec(&vote).unwrap());
        assert_eq!(state.qf1_panel_approval_checked(claim).unwrap(), Some(vote));
        assert!(state.qf1_g14_final_position(claim).is_err());
        assert!(state.qf1_v5_release_court_ready(claim, 14).is_err());
        state.kernel_route.as_mut().unwrap().aux.insert(row, vec![1]);
        assert!(state.qf1_panel_approval_checked(claim).is_err());
    }

    #[test]
    fn g14_clock_excludes_self_and_checks_ordinal_owner_after_reorg() {
        let h = Hash64::from_u64_word;
        let (mut state, _) = selected_anchor_fixture();
        let origin = state.qf1_g14_final_position(h(12)).unwrap();
        assert_eq!((origin.ordinal, origin.daa, origin.blue), (2, 12, 22));
        assert_eq!(state.qf1_economic_anchor_depth(origin.blue, 14, 3), Ok(1));
        assert_eq!(state.qf1_selected_anchor_depth(origin.blue, 14, 3, |row| row.block != h(403)), Ok(0));
        assert_eq!(state.settled_attempt_finals(), 0);
        assert!(state.recent_anchor_daas().is_empty());
        let point = PalwBlockContextV2 { block:h(406), daa_score:12, blue_score:26, subsidy:0 };
        assert_eq!(state.qf1_next_anchor(h(16),point), Ok(6));
        assert!(state.qf1_next_anchor(h(15),point).is_err());
        assert!(state.qf1_next_anchor(h(16), PalwBlockContextV2 { blue_score:25, ..point }).is_err());
        state.kernel_route.as_mut().unwrap().aux.insert((TABLE,g14_anchor_key(2)),
            borsh::to_vec(&(h(12),h(102),h(777),12u64,22u64)).unwrap());
        assert!(!state.qf1_recheck_economic_anchor(&origin, 20, 14).unwrap());
        state.kernel_route.as_mut().unwrap().aux.remove(&(TABLE,public_key(G14_CLAIM_ANCHOR,h(12))));
        assert!(state.qf1_economic_anchor_depth(20, 14, 3).is_err());
    }

    #[test]
    fn g14_history_distinguishes_empty_ineligible_missing_and_corrupt() {
        let (mut state, _) = selected_anchor_fixture();
        assert_eq!(state.qf1_economic_anchor_depth(23,14,3),Ok(0));
        assert!(state.qf1_economic_anchor_depth(20,14,0).is_err());
        state.kernel_route.as_mut().unwrap().aux.remove(&(TABLE,g14_anchor_key(3)));
        assert!(state.qf1_economic_anchor_depth(20,14,3).is_err());
        state.kernel_route.as_mut().unwrap().aux.clear();
        assert_eq!(state.qf1_economic_anchor_depth(20,14,3),Ok(0));
        state.kernel_route = None;
        assert!(state.qf1_economic_anchor_depth(20,14,3).is_err());
    }

    #[test]
    fn deferred_award_page_budget_and_post_court_recheck() {
        let h = Hash64::from_u64_word;
        let (state, award) = selected_anchor_fixture();
        // First page stops after two ineligible rows. A count of eligible
        // anchors must never stand in for the number of inspected rows.
        let start = EconomicAnchorCursor::Newest;
        let zero = state.qf1_economic_anchor_page(20, 14, start, 0).unwrap();
        assert_eq!((zero.read, zero.next, zero.eligible), (0, start, vec![]));
        let first = state.qf1_economic_anchor_page(20, 14, start, 2).unwrap();
        assert_eq!((first.read, first.next), (2, EconomicAnchorCursor::Before(4)));
        assert!(first.eligible.is_empty());
        let next = state.qf1_economic_anchor_page(20, 14, first.next, 2).unwrap();
        assert_eq!((next.read, next.next), (2, EconomicAnchorCursor::Before(2)));
        assert_eq!(next.eligible.iter().map(|row| row.ordinal).collect::<Vec<_>>(), [3, 2]);
        let last = state.qf1_economic_anchor_page(20, 14, next.next, 2).unwrap();
        assert_eq!((last.read, last.next), (1, EconomicAnchorCursor::Done));
        assert!(state.qf1_recheck_economic_anchor(&next.eligible[0], 20, 14).unwrap());
        assert!(state.qf1_same_v5_anchor(&next.eligible[0]).unwrap());
        // The signed inclusive notice ends at 13. A previously accepted
        // case still blocks at the first following tick, even after hard end.
        assert!(!state.qf1_v5_release_court_ready(award,12).unwrap());
        assert!(!state.qf1_v5_release_court_ready(award,13).unwrap());
        assert!(state.qf1_v5_release_court_ready(award,14).unwrap());
        for daa in [13, 14, 16, 17] {
            assert!(!state.qf1_v5_release_court_ready(h(15),daa).unwrap());
        }
        // A just-resolved Court case can qualify the newest parent anchor.
        // The earlier parent view still contains a pending case for ordinal 5.
        let mut resolved = state.clone();
        resolved.kernel_route.as_mut().unwrap().aux.remove(&(TABLE,key(b'O',h(15).as_byte_slice())));
        let select = |budget| state.qf1_select_economic_anchor_rows(20,3,budget,|r| {
            Ok(state.qf1_same_v5_anchor(r)? && resolved.qf1_same_v5_anchor(r)?
                && resolved.qf1_v5_release_court_ready(r.claim,14)?)
        }).unwrap();
        assert!(matches!(select(3),AnchorSelection::Incomplete));
        for budget in [4,5,32] {
            let AnchorSelection::Ready(rows)=select(budget) else { panic!("expected complete G14 selection") };
            assert_eq!(rows.iter().map(|r| r.ordinal).collect::<Vec<_>>(),[5,3,2]);
        }
        assert!(matches!(state.qf1_select_economic_anchor_rows(20,3,6,|_| Ok(false)),Ok(AnchorSelection::Insufficient)));
        let mut corrupted=state.clone();
        corrupted.kernel_route.as_mut().unwrap().aux.insert((TABLE,key(b'O',award.as_byte_slice())),vec![255]);
        assert!(corrupted.qf1_v5_release_court_ready(award,14).is_err());
        let mut missing=state.clone();
        missing.kernel_route.as_mut().unwrap().aux.remove(&(TABLE,public_key(CLOCKS,award)));
        assert!(missing.qf1_v5_release_court_ready(award,14).is_err());
        // The same ordinal cannot identify a replaced block after a reorg.
        let mut replaced = next.eligible[0];
        replaced.block = h(900);
        assert!(!state.qf1_recheck_economic_anchor(&replaced, 20, 14).unwrap());
        assert!(!state.qf1_recheck_economic_anchor(&next.eligible[0], 23, 14).unwrap());
        assert_eq!(state.qf1_economic_anchor_depth(20,14,3),Ok(3));
        assert!(state.qf1_g14_anchor_economically_valid(award,14));
        // Persistent search consumes the old cursor even when newer Finals
        // arrive between visits. It cannot restart forever at a changing head.
        let mut projected=state.clone();
        projected.set_last_point_for_tests(Some(PalwBlockContextV2{block:h(502),daa_score:14,blue_score:30,subsidy:100}));
        let search=super::super::moe3_award::MaturitySearch::new(h(900),h(50),3);
        let search=super::super::moe3_award::advance_search(
            &state,&projected,h(501),h(502),award,20,search,7,&mut |_,_|Ok(true)).unwrap();
        assert_eq!(search.anchors.iter().map(|r|r.ordinal).collect::<Vec<_>>(),[3,2]);
        let restored=super::super::moe3_award::MaturitySearch::decode(
            &borsh::to_vec(&search).unwrap(),h(900),h(50),3,798).unwrap();
        let mut advanced=state.clone();
        advanced.kernel_route.as_mut().unwrap().aux.insert(
            (TABLE,g14_anchor_key(6)),borsh::to_vec(&(h(15),h(105),h(405),12u64,26u64)).unwrap());
        projected.kernel_route=advanced.kernel_route.clone();
        let ready=super::super::moe3_award::advance_search(
            &advanced,&projected,h(501),h(502),award,20,restored,7,&mut |_,_|Ok(true)).unwrap();
        assert_eq!(ready.anchors.iter().map(|r|r.ordinal).collect::<Vec<_>>(),[3,2,1]);
        // The same Final ID, block and ordinal do not authenticate a changed
        // signed clock. Keep the other two independent confirmations.
        let mut changed = projected.clone();
        let mut clock = changed.qf1_deadlines(h(13)).unwrap();
        clock.notice_until -= 1;
        changed.kernel_route.as_mut().unwrap().aux.insert(
            (TABLE,public_key(CLOCKS,h(13))),borsh::to_vec(&clock).unwrap());
        let checked=super::super::moe3_award::advance_search(
            &advanced,&changed,h(501),h(502),award,20,ready.clone(),7,&mut |_,_|Ok(true)).unwrap();
        assert_eq!(checked.anchors.iter().map(|r|r.ordinal).collect::<Vec<_>>(),[2,1]);
        projected.kernel_route.as_mut().unwrap().aux.insert(
            (TABLE,key(b'O',h(13).as_byte_slice())),borsh::to_vec(&CourtStatus{pending:0,refuted:true}).unwrap());
        let blocked=super::super::moe3_award::advance_search(
            &advanced,&projected,h(501),h(502),award,20,ready,7,&mut |_,_|Ok(true)).unwrap();
        assert_eq!(blocked.anchors.iter().map(|r|r.ordinal).collect::<Vec<_>>(),[2,1]);
        // A parent nomination cannot suffice: on this candidate either the
        // award or one earlier counted anchor can become contested.
        for (claim, award_ready, depth) in [(award,false,3u64),(h(13),true,2u64)] {
            let mut candidate=state.clone();
            candidate.kernel_route.as_mut().unwrap().aux.insert((TABLE,key(b'O',&claim.as_bytes())),
                borsh::to_vec(&CourtStatus { pending:0,refuted:true }).unwrap());
            assert_eq!(candidate.qf1_g14_anchor_economically_valid(award,14),award_ready);
            assert_eq!(candidate.qf1_economic_anchor_depth(20,14,3),Ok(depth));
            assert_eq!(candidate.qf1_recheck_economic_anchor(&next.eligible[0],20,14).unwrap(),claim != h(13));
            assert!(!candidate.qf1_v5_release_court_ready(claim,14).unwrap());
            assert!(candidate.qf1_same_v5_final_contract(&state,award).unwrap());
            assert!(!(award_ready && depth>=3));
        }
    }

    #[test]
    fn unreadable_court_rows_hold_only_their_claim_without_convicting_it() {
        let h = Hash64::from_u64_word;
        let claim = h(1);
        for k in [
            key(b'O', claim.as_byte_slice()), key(b'F', claim.as_byte_slice()),
            mismatch_key(claim, Qf1TerminalRelation::Stop),
            public_key(EXPIRED_HOLD, claim), public_key(OPENING_EXHAUSTED, claim),
            public_key(MATERIAL_PENDING, claim),
        ] {
            let mut state = PalwChainStateV2::genesis();
            let mut route = crate::palw_kernel_route_v1::PalwKernelRouteStateV1::new(
                crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(h(7), h(8)), None, Default::default());
            route.aux.insert((TABLE, k), vec![255]);
            state.kernel_route = Some(route);
            assert!(state.qf1_terminal_blocks_award(claim));
            assert!(!state.qf1_has_valid_refutation(claim));
            assert!(!state.qf1_terminal_blocks_award(h(2)));
        }
    }

    #[test]
    fn post_final_receipt_opens_award_and_later_refutation_preserves_receipt() {
        let id = |n| Hash64::from_bytes([n; 64]);
        let (claim, subject) = (id(1), id(2));
        let terms = PostFinalTerms { last_final_daa: 12, notice_width_daa: 10,
            miner_liability_sompi: 20, panel_liability_sompi: 15 };
        let mut state = PalwChainStateV2::genesis();
        let mut route = crate::palw_kernel_route_v1::PalwKernelRouteStateV1::new(
            crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(id(7), id(8)), None, Default::default());
        route.aux.insert((TABLE, public_key(POST_FINAL_CONTRACT, claim)), borsh::to_vec(&(terms, id(3))).unwrap());
        state.kernel_route = Some(route);
        assert!(!state.qf1_award_court_ready(claim, 12));
        let receipt = PublicFinalReceipt { claim, approval: id(4), actor: id(5), duty: [6;64],
            miner: PalwBondKeyV2(crate::tx::TransactionOutpoint::new(id(7), 0)), payout: id(8), final_daa: 12 };
        let rows = &mut state.kernel_route.as_mut().unwrap().aux;
        rows.insert((TABLE, public_key(POST_FINAL_SUBJECT, claim)), borsh::to_vec(&subject).unwrap());
        rows.insert((TABLE, public_key(PUBLIC_FINAL, subject)), borsh::to_vec(&receipt).unwrap());
        assert!(!state.qf1_award_court_ready(claim, 11));
        assert!(state.qf1_award_court_ready(claim, 12));
        for status in [CourtStatus {pending: 1, refuted: false}, CourtStatus {pending: 0, refuted: true}] {
            state.kernel_route.as_mut().unwrap().aux.insert((TABLE, key(b'O', &claim.as_bytes())), borsh::to_vec(&status).unwrap());
            assert!(state.qf1_terminal_blocks_award(claim));
            assert!(!state.qf1_award_court_ready(claim, 13));
            assert_eq!(state.fow1_public_final_receipt(&subject.as_bytes()).unwrap().final_daa, 12);
            // Restoring the earlier branch must reopen discovery based on
            // its own Court state without creating another Final.
            state.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, key(b'O', &claim.as_bytes())));
            assert!(!state.qf1_terminal_blocks_award(claim));
            assert!(state.qf1_award_court_ready(claim, 13));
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

    pub(super) fn minimal_final_unmarked(&self, claim: Hash64) -> bool {
        self.kernel_route.as_ref().is_some_and(|route|
            !route.aux.contains_key(&(TABLE, public_key(POST_FINAL_SUBJECT, claim))))
    }

    pub(crate) fn fow1_public_final_cut(
        &self, subject: &Fow1CertificationSubjectV1, daa: u64,
    ) -> Option<PublicFinalReceipt> {
        let _operation = crate::pq_accounts::auth_limits::rechecks::operation();
        let claim = subject.source.claim;
        if self.minimal_selected_work(claim).ok()?.is_some() {
            if !self.minimal_final_unmarked(claim) { return None; }
            return self.final_review(claim).ok()??.public_cut(subject, daa).ok()?;
        }
        let (original, deadline) = self.qf1_original_receipt(claim)?;
        let draw = self.qf1_panel_draw(claim)?;
        let [actor] = draw.selected.as_slice() else { return None };
        let miner = subject.producer()?;
        let route = self.kernel_route.as_ref()?;
        let ready = match route.aux.get(&(TABLE, public_key(POST_FINAL_CONTRACT, claim))) {
            Some(raw) => {
                let (terms, owner_key): (PostFinalTerms, Hash64) = borsh::from_slice(raw).ok()?;
                let (policy, registration) = self.qf1_signed_local_registration(claim)?;
                registration == owner_key && daa <= terms.last_final_daa
                    && !route.aux.contains_key(&(TABLE, public_key(POST_FINAL_SUBJECT, claim)))
                    && self.qf1_deadlines(claim).is_some_and(|clock| clock.accepted <= daa)
                    && !self.qf1_split_open(claim) && !self.qf1_terminal_blocks_award(claim)
                    && self.post_final_lots_backed(claim, miner, *actor, terms, terms.latest_adjudication_daa(policy)?)
            }
            None => self.qf1_court_outcome_at(claim, daa) == Some(Qf1CourtOutcome::ReplayVerified),
        };
        if self.fow1_public_original(claim) != Some(original)
            || (draw.original, draw.original_block, draw.deadline) != (claim, original, deadline)
            || !subject.matches_original_receipt(self)
            || !ready
        {
            return None;
        }
        let approval = self.qf1_panel_approval_block(claim)?;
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
            || state.qf1_final_attempt_owner_for(subject.source).ok()?.is_some()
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
    // Table 212 also stores PQ account policies and the immutable emergency freeze.
    // Match the full key shape so a historical P + digest still takes its own route.
    if key == crate::pq_accounts::T12_RECEIPT {
        return crate::pq_accounts::Adoption::scan_native_wire_v1(frame);
    }
    if key == crate::pq_accounts::FREEZE {
        return <(u64, Hash64, u64, Hash64)>::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(crate::pq_accounts::falcon::PREFIX).is_some_and(|address| address.len() == 20) {
        return crate::pq_accounts::falcon::Row::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(crate::pq_accounts::PREFIX).is_some_and(|address| address.len() == 20) {
        return <(Hash64, u64, Hash64, bool)>::scan_native_wire_v1(frame);
    }
    if let Some(result) = super::court6h::scan(key, frame) { return result; }
    if key.starts_with(super::fast_cycle::PREFIX) { return super::fast_cycle::scan_row(key, frame); }
    if key.starts_with(super::fast_jobs::PREFIX) { return super::fast_jobs::scan_row(key, frame); }
    if key.starts_with(super::canonical_ccu::PREFIX) { return super::canonical_ccu::scan_row(key, frame); }
    if key.starts_with(super::minimal_operator::PREFIX) { return super::minimal_operator::scan_row(key, frame); }
    if key.starts_with(super::minimal_review::PREFIX) { return super::minimal_review::scan_row(key, frame); }
    if key.starts_with(super::minimal_review_fee::PREFIX) { return super::minimal_review_fee::scan_row(key, frame); }
    if key.starts_with(super::natural_target::PREFIX) { return super::natural_target::scan_row(key, frame); }
    if key.starts_with(super::fast_vss::PREFIX) { return super::fast_vss::scan_row(key, frame); }
    if let Some(result) = super::moe3_award::scan_maturity_row(key, frame) { return result; }
    if key.starts_with(super::bmr1::qf1::PREFIX) {
        return super::bmr1::qf1::scan(key, frame);
    }
    if let Some(result) = selected_v3::replay::scan(key, frame) { return result; }
    if let Some(result) = split_cases::scan(key, frame) { return result; }
    use super::moe3_award::market_expiry as expiry;
    if key == expiry::CURSOR || key == expiry::SERVICE || key == expiry::AWARD_RESERVE || key == expiry::RETRY_RESERVE { return Hash64::scan_native_wire_v1(frame); }
    if key == expiry::TOTAL { return u128::scan_native_wire_v1(frame); }
    if key.strip_prefix(expiry::PENDING).is_some_and(|id| id.len() == 64) { return <(u64, super::moe3_award::PendingMarket)>::scan_native_wire_v1(frame); }
    if key.strip_prefix(expiry::DEADLINE).is_some_and(|id| id.len() == 72) {
        return if frame.remaining() == 0 { Ok(NativeWireShapeV1::default()) } else { Err(std::io::ErrorKind::InvalidData.into()) };
    }
    if key.strip_prefix(expiry::BURN).is_some_and(|id| id.len() == 64) {
        return <(Hash64, expiry::MarketBurn)>::scan_native_wire_v1(frame);
    }

    use super::exec_carrier::history;
    if key == history::NEXT { return u32::scan_native_wire_v1(frame); }
    if key.strip_prefix(history::SLOT).is_some_and(|k| k.len() == 4) { return Hash64::scan_native_wire_v1(frame); }
    if key.strip_prefix(history::POINT).is_some_and(|k| k.len() == 64) {
        return <Option<(u64, Vec<(Hash64,u32,Hash64,Vec<u8>)>)>>::scan_native_wire_v1(frame);
    }
    use super::exec_carrier::{CURSOR, HELD, USED, VOID, LOCK, ROUND_FREEZE, INVENTORY};
    if key == super::exec_carrier::tx_budget::COUNT {return u64::scan_native_wire_v1(frame);}
    if key.strip_prefix(super::exec_carrier::tx_budget::PREFIX).is_some_and(|id| id.len() == 62) {
        return super::exec_carrier::tx_budget::Budget::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(INVENTORY).is_some_and(|coords| coords.len() == 16) {
        return <(std::collections::BTreeMap<Hash64, ExecPurpose>, Vec<u64>)>::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(ROUND_FREEZE).is_some_and(|coords| coords.len() == 16) {
        let shape = <(Hash64, ScheduleFreeze)>::scan_native_wire_v1(frame)?;
        return match frame.remaining() {
            0 => Ok(shape),
            1 => shape.merge(u8::scan_native_wire_v1(frame)?),
            65 => shape.merge(<(u8, Hash64)>::scan_native_wire_v1(frame)?),
            289 => shape.merge(<(u8, [u8; 32], Hash64)>::scan_native_wire_v1(frame)?)?
                .merge(<(Hash64, Hash64, Hash64)>::scan_native_wire_v1(frame)?),
            97 => shape.merge(<(u8, [u8; 32], Hash64)>::scan_native_wire_v1(frame)?),
            _ => Err(std::io::ErrorKind::InvalidData.into()),
        };
    }
    if key == CURSOR {
        let length = frame.remaining();
        frame.step()?;
        super::exec_carrier::read_carrier_cursor(frame, length)?;
        return Ok(NativeWireShapeV1::default());
    }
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
    if let Some(result)=super::moe3_order::batch::scan(key,frame) {return result}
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
    if key.len() == 72 && key.starts_with(SOURCE_META) { return <(u64, u64)>::scan_native_wire_v1(frame); }
    if key.len() == 80 && key.starts_with(SOURCE_PART) {
        let len = frame.remaining();
        if !(1..=SOURCE_PART_BYTES as u64).contains(&len) { return Err(std::io::ErrorKind::InvalidData.into()); }
        frame.skip(len)?;
        return Ok(NativeWireShapeV1::default());
    }
    if key.len() == 72 && key.starts_with(MATERIAL_SERVICE) { return <(u64, u64)>::scan_native_wire_v1(frame); }
    if key.len() == 72 && key.starts_with(SPLIT_FILING_CONTRACT) { return crate::palw_tb1::winner_capacity::SplitFilingPolicy::scan_native_wire_v1(frame); }
    if key.len() == 72 && key.starts_with(POST_FINAL_SUBJECT) { return Hash64::scan_native_wire_v1(frame); }
    use super::palw_court_capacity_fold_v1::{CLAIM_MARKER_TURN, WINNER_MARKER_TURN};
    if key.len() == 80 && key.starts_with(WINNER_MARKER_TURN) {
        if frame.remaining() == 82 {
            return <((u8, u8, u64), crate::palw_tb1::winner_capacity::PeriodicCourtStages, u64)>::scan_native_wire_v1(frame);
        }
        if frame.remaining() != 10 {
            return <((u8, u8, u64), crate::palw_tb1::winner_capacity::PeriodicCourtStages)>::scan_native_wire_v1(frame);
        }
        return <(u8, u8, u64)>::scan_native_wire_v1(frame);
    }
    if key.len() == 72 && key.starts_with(CLAIM_MARKER_TURN) {
        if frame.remaining() != 82 {
            return <((u64, Hash64, (u8, u8, u64)), bool)>::scan_native_wire_v1(frame);
        }
        return <(u64, Hash64, (u8, u8, u64))>::scan_native_wire_v1(frame);
    }
    if key.len() == 72 && key.starts_with(DEFERRED_AWARD_WINDOW) {
        return <(Hash64, u64)>::scan_native_wire_v1(frame);
    }
    if key.len() == 80 && (key.starts_with(DEFERRED_AWARD_DUE) || key.starts_with(MINIMAL_DEFERRED_AWARD_DUE)) {
        return Hash64::scan_native_wire_v1(frame);
    }
    if key.len() == 72 && key.starts_with(DEFERRED_AWARD_EXPIRED) {
        return <(Hash64, u64, u64)>::scan_native_wire_v1(frame);
    }
    if key.len() == 72 && key.starts_with(DEFERRED_AWARD_CONTRACT) {
        return <(Hash64, u64, u64)>::scan_native_wire_v1(frame);
    }
    if key.len() == 72 && key.starts_with(G14_CLAIM_ANCHOR) {
        return u64::scan_native_wire_v1(frame);
    }
    if key.len() == 16 && key.starts_with(G14_ANCHOR) {
        return G14Anchor::scan_native_wire_v1(frame);
    }
    if key.len() == 72 && key.starts_with(POST_FINAL_CONTRACT) {
        return <(PostFinalTerms, Hash64)>::scan_native_wire_v1(frame);
    }
    if key.len() == 72 && key.starts_with(LOCAL_SIGNED_REGISTRATION) {
        // Fixed-size signed policy followed by the registration commitment.
        frame.skip((crate::palw_tb1::winner_clock::POLICY_BYTES + 64) as u64)?;
        return Ok(NativeWireShapeV1::default());
    }
    if key.len() == 72 && key.starts_with(LOCAL_EVIDENCE_CONTRACT) { return <(crate::palw_tb1::winner_capacity::LocalEvidencePolicy, Hash64)>::scan_native_wire_v1(frame); }
    if key.len() == 72 && key.starts_with(CLAIM_SERVICE_RATE) { return <[u64; 3]>::scan_native_wire_v1(frame); }
    if key.len() == 72 && key.starts_with(COVERED_MATERIAL_SERVICE) { return <(u64, u64, u64)>::scan_native_wire_v1(frame); }
    if key.len() == 72 && (key.starts_with(MATERIAL_PAYMENT) || key.starts_with(REFERENCE_PAYMENT)) { return MaterialPayment::scan_native_wire_v1(frame); }
    if key.len() == 72 && key.starts_with(SUPPLIER_FEE_REMAINING) { return u64::scan_native_wire_v1(frame); }
    if key.len() == 72 && key.starts_with(SUPPLIER_CHANGE) { return <[crate::tx::TransactionOutpoint; 2]>::scan_native_wire_v1(frame); }
    if key.len() == 76 && key.starts_with(SUPPLIER_INPUT_OWNER) { return Hash64::scan_native_wire_v1(frame); }
    if key.len() == 72 && key.starts_with(SUPPLIER_FUNDING) { return SupplierFunding::scan_native_wire_v1(frame); }
    if key.len() == 144 && key.starts_with(SUPPLIER_DEFAULT_DUE) { return Hash64::scan_native_wire_v1(frame); }
    if key.len() == 136 && key.starts_with(SUPPLIER_DEFAULT) { return Hash64::scan_native_wire_v1(frame); }
    if key.len() == 136 && key.starts_with(MATERIAL_FUNDED_INPUTS) { return <(Hash64, [crate::tx::TransactionOutpoint; 2])>::scan_native_wire_v1(frame); }
    if key.len() == 136 && key.starts_with(MATERIAL_FUNDED_BLOCK) { return <(Hash64, u64, u64)>::scan_native_wire_v1(frame); }
    if key.len() == 72 && key.starts_with(SUPPLIER_TERMS) { return SupplierTerms::scan_native_wire_v1(frame); }
    if key.len() == 136 && key.starts_with(REQUEST_SUPPLIER) { return <(Hash64, PalwBondKeyV2, u64)>::scan_native_wire_v1(frame); }
    if key.len() == 16 && key.starts_with(MATERIAL_TURN_DUE) {
        if frame.remaining() == 128 { return <(Hash64, Hash64)>::scan_native_wire_v1(frame); }
        return <((Hash64, Hash64), bool)>::scan_native_wire_v1(frame);
    }
    if key.len() == 136 && key.starts_with(MATERIAL_EMPTY_BLOCK) { return <(Hash64, u64)>::scan_native_wire_v1(frame); }
    if key.len() == 136 && key.starts_with(REQUEST_RETRY) { return u64::scan_native_wire_v1(frame); }
    if key.len() == 136 && key.starts_with(REQUEST_TURN) { return <(u64, u64)>::scan_native_wire_v1(frame); }
    if key.len() == 136 && key.starts_with(REQUEST_AT) { return <(Hash64,u64)>::scan_native_wire_v1(frame); }
    if key.len() == 80 && (key.starts_with(HARD_DUE) || key.starts_with(MATERIAL_DUE)) { return bool::scan_native_wire_v1(frame); }
    if key.len() == 72 && key.starts_with(OPENING_EXHAUSTED) { return <(PanelMaterialCase, Hash64, u64)>::scan_native_wire_v1(frame); }
    if key.len() == 72 && key.starts_with(OPENING_COUNT) { return u64::scan_native_wire_v1(frame); }
    if key.len() == 72 && key.starts_with(EXPIRED_HOLD) { return <(Hash64, u64, u8)>::scan_native_wire_v1(frame); }
    if key.len() == 72 && (key.starts_with(SOURCE_CLOSE) || key.starts_with(HARD_CLOSED)) { return Hash64::scan_native_wire_v1(frame); }
    if key.len() == 72 && key.starts_with(CLOCKS) { return Deadlines::scan_native_wire_v1(frame); }
    if key.len() == 72 && key.starts_with(FIRST_NOTICE) { return <(Hash64, u64)>::scan_native_wire_v1(frame); }
    if key.len() == 76 && key.starts_with(TILE_ROOT) { return <(u32, Hash64)>::scan_native_wire_v1(frame); }
    if key.len() == 76 && key.starts_with(shared_parameters::LINK) { return Hash64::scan_native_wire_v1(frame); }
    if key.len() == 76 && key.starts_with(shared_parameters::META) { return <(u64, Hash64)>::scan_native_wire_v1(frame); }
    if key.len() == 76 && key.starts_with(shared_parameters::BODY) {
        let len = frame.remaining();
        if !(5..=crate::palw_qf1::hex64_history::PARAM_FRAGMENT_BYTES as u64).contains(&len) { return Err(std::io::ErrorKind::InvalidData.into()); }
        frame.skip(len)?;
        return Ok(NativeWireShapeV1::default());
    }
    if key.len() == 76 && key.starts_with(PARAMETER_PART) {
        let len = frame.remaining();
        if !(4..=crate::palw_qf1::hex64_history::PARAM_FRAGMENT_BYTES as u64).contains(&len) { return Err(std::io::ErrorKind::InvalidData.into()); }
        frame.skip(len)?;
        return Ok(NativeWireShapeV1::default());
    }
    if key.len() == shared_openings::NODE_KEY_LEN && key.starts_with(shared_openings::NODE) {
        return Hash64::scan_native_wire_v1(frame);
    }
    if key.len() == shared_openings::RECORD_KEY_LEN && key.starts_with(shared_openings::RECORD) {
        let len = frame.remaining();
        if !(2..=2 + crate::palw_tb1::panel_material::MAX_TRACE_RECORD_BYTES as u64).contains(&len) {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        frame.skip(len)?;
        return Ok(NativeWireShapeV1::default());
    }
    if key.len() == 136 && key.starts_with(OPENING_PART) {
        let max = crate::palw_tb1::panel_material::material_reply_max_bytes(63) as u64;
        if frame.remaining() > max { return Err(std::io::ErrorKind::InvalidData.into()); }
        let len = frame.remaining();
        frame.skip(len)?;
        return Ok(NativeWireShapeV1::default());
    }
    if key.len() == 72 && key.starts_with(OPENING_REPLY) { return Hash64::scan_native_wire_v1(frame); }
    if key.len() == 72 && (key.starts_with(OPENING_BYTES) || key.starts_with(MATERIAL_PENDING) || key.starts_with(MATERIAL_RESERVED_UNTIL)) { return u64::scan_native_wire_v1(frame); }
    if key.len() == 80 && key.starts_with(super::palw_court_capacity_fold_v1::WINNER_SERVICE_VECTOR) {
        return <[u64; 5]>::scan_native_wire_v1(frame);
    }
    if key.len() == 80 && key.starts_with(super::palw_court_capacity_fold_v1::WINNER_ORIGINAL_CUTOFF) {
        return u64::scan_native_wire_v1(frame);
    }
    if key.len() == 80 && key.starts_with(super::palw_court_capacity_fold_v1::WINNER_STOCK_SLOT) && frame.remaining() == 66 {
        return <(Option<Hash64>, bool)>::scan_native_wire_v1(frame);
    }
    if key.len() == 80 && key.starts_with(super::palw_court_capacity_fold_v1::WINNER_SERVICE_WINDOW) {
        if frame.remaining() == 17 { return <(u64, u64, bool)>::scan_native_wire_v1(frame); }
        return <(u64, u64)>::scan_native_wire_v1(frame);
    }
    if key.len() == 8 + 64 && key.starts_with(super::palw_court_capacity_fold_v1::WINNER_MATERIAL_BYTES) {
        return u64::scan_native_wire_v1(frame);
    }
    if key.len() == 8 + 8 + 64 && [super::palw_court_capacity_fold_v1::WINNER_COURT_SLOT, super::palw_court_capacity_fold_v1::WINNER_STOCK_SLOT].iter().any(|tag| key.starts_with(tag.as_slice())) {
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
            (Some(b'L'), 65) => super::moe3_award::LockedAward::scan_native_wire_v1(frame),
            (Some(b'I'), 65) => <(MarketAmounts, Hash64)>::scan_native_wire_v1(frame),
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
    if key == super::common_admission::OPENING_HEAD {
        return <(Hash64, u64)>::scan_native_wire_v1(frame);
    }
    use super::common_admission::{CONFLICT, FIRST_DECISION, LIVE_HEAD, NEXT_YES, PRIOR_YES};
    if let Some(prefix) = key.len().checked_sub(64).map(|len| &key[..len]) {
        match prefix {
            FIRST_DECISION | PRIOR_YES | NEXT_YES | super::common_admission::REGISTERED_HEX64_OPENING => return Hash64::scan_native_wire_v1(frame),
            super::common_admission::FROZEN_AUTHORITY => return AdmissionAuthorityReceipt::scan_native_wire_v1(frame),
            super::bmr1::model_service::GENERATION => return <(u64, Hash64, Hash64, u64)>::scan_native_wire_v1(frame),
            super::common_admission::EVIDENCE_PAIR | super::bmr1::model_service::OPENING => return Vec::<u8>::scan_native_wire_v1(frame),
            super::common_admission::OPENING_PREFIX | super::common_admission::EVIDENCE_END => return u64::scan_native_wire_v1(frame),
            super::common_admission::TIMELY => return Hash64::scan_native_wire_v1(frame),
            BURN_RESUME_QUORUM => return <(Hash64, Vec<u8>)>::scan_native_wire_v1(frame),
            super::common_admission::DECISION_WITNESS => return Vec::<u8>::scan_native_wire_v1(frame),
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
    if crate::palw_bmr1::is_duty_pointer(TABLE, key) {
        return <(PalwBondKeyV2, u64)>::scan_native_wire_v1(frame);
    }
    if key.len() == 69 && key[0] == b'F' { return crate::palw_bmr1::Source::scan_native_wire_v1(frame); }
    if key.len() == 77 && key[0] == b'L' { return crate::palw_bmr1::Lot::scan_native_wire_v1(frame); }
    if key.strip_prefix(super::common_admission::MEMBER).is_some_and(|suffix| suffix.len() == 69 && suffix[68] <= 1) {
        return Vec::<u8>::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(super::bmr1::model_service::ACTIVITY).is_some_and(|suffix| suffix.len() == 68) {
        return u64::scan_native_wire_v1(frame);
    }
    if [super::bmr1::model_service::REPORTED, super::bmr1::model_service::PENDING].iter()
        .any(|prefix| key.strip_prefix(*prefix).is_some_and(|k| k.len() == 132)) {
        return Hash64::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(super::bmr1::model_service::SEAT).is_some_and(|k| k.len() == 68) {
        return <(Hash64, PalwBondKeyV2, u64, u64)>::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(super::bmr1::model_service::DUE).is_some_and(|k| k.len() == 76) {
        return <(Hash64, u32)>::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(super::bmr1::common_tb1::ASSIGNMENT).is_some_and(|k| k.len() == 64) {
        return CommonServiceDuty::scan_native_wire_v1(frame);
    }
    if let Some(k) = key.strip_prefix(super::bmr1::common_tb1::VERSION_V2) {
        if k.len() != 64 { return Err(std::io::ErrorKind::InvalidData.into()); }
        return <(u64, [u64; 4], Hash64)>::scan_native_wire_v1(frame);
    }
    if let Some(k) = key.strip_prefix(super::bmr1::common_tb1::DUE_V2) {
        if k.len() != 73 || k[72] >= 4 { return Err(std::io::ErrorKind::InvalidData.into()); }
        return <(Hash64, u8)>::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(super::bmr1::common_tb1::DUE).is_some_and(|k| k.len() == 73) {
        return <(Hash64,u8)>::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(super::bmr1::common_tb1::OPEN_CASE).is_some_and(|k| k.len() == 129) {
        return Hash64::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(b"TB1/held/").is_some_and(|b| b.len() == 68) { return u64::scan_native_wire_v1(frame); }
    if key.strip_prefix(b"TB1/lot/").is_some_and(|b| b.len() == 64) { return <(PalwBondKeyV2, u64)>::scan_native_wire_v1(frame); }
    if key.strip_prefix(split_duties::SCHEDULE).is_some_and(|id| id.len() == 64) {
        return <[u8; crate::palw_tb1::split_contract::default_schedule::PROPOSAL_BYTES]>::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(split_duties::CONSENT).is_some_and(|id| id.len() == 65 && id[64] < 4) {
        return Hash64::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(COMMON_KEY_POINT_PREFIX).is_some_and(|id| id.len() == 65 && id[64] < 4) {
        return <(Hash64, u64)>::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(COMMON_DUTY_KEYS_PREFIX).is_some_and(|id| id.len() == 65 && id[64] < 4) {
        return <[u8; crate::palw_tb1::common_keys::BODY_LEN]>::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(HOLDER_LEASE_PREFIX).is_some_and(|id| id.len() == 64) {
        return HolderLease::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(COMMON_CONFLICT_FILING).is_some_and(|rest| rest.len() == 65 && rest[64] < 4) {
        return <(Hash64, Vec<u8>)>::scan_native_wire_v1(frame);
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
    if key.strip_prefix(role_intent::ROSTER.as_slice()).is_some_and(|id| id.len() == 64) {
        return Vec::<role_intent::Entry>::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(role_intent::LOCK.as_slice()).is_some_and(|id| id.len() == 64) {
        return <[Hash64; 4]>::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(COMMON_ROLE_FREEZE.as_slice()).is_some_and(|id| id.len() == 64) {
        return CommonRoleFreeze::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(succession::SLOT.as_slice()).is_some_and(|id| id.len() == 64) {
        return Hash64::scan_native_wire_v1(frame);
    }
    if key.starts_with(succession::ROW) {
        if key.len() != 72 || frame.remaining() > 4 + succession::MAX_ROW as u64 {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid TB1 succession frame"));
        }
        return Vec::<u8>::scan_native_wire_v1(frame);
    }
    if key == edge_booking::KEY {
        if frame.remaining() > 4 + edge_booking::MAX_ROW as u64 {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "oversize TB1 booking row"));
        }
        return Vec::<u8>::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(handover::restart::ledger::ROW.as_slice()).is_some_and(|id| id.len() == 64) {
        return <[u8; handover::restart::ledger::BYTES]>::scan_native_wire_v1(frame);
    }
    if key.strip_prefix(handover::generation::ROW.as_slice()).is_some_and(|id| id.len() == 64) {
        return <[u8; handover::generation::BYTES]>::scan_native_wire_v1(frame);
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
    if key == position::FIRST { return <[u8; position::FIRST_SIZE]>::scan_native_wire_v1(frame); }
    if key == position::KEY && frame.remaining()==position::RESERVED_SIZE as u64 {
        return <[u8; position::RESERVED_SIZE]>::scan_native_wire_v1(frame);
    }
    if key == position::KEY { return <[u8; position::SIZE]>::scan_native_wire_v1(frame); }
    if key == direct::START_KEY { return <[u8; direct::START_BYTES]>::scan_native_wire_v1(frame); }
    if direct::seat_key(key) { return <[u8; direct::SEAT_BYTES]>::scan_native_wire_v1(frame); }
    if key == COMMON_RECOVERY_KEY { return <[u8; 128 + crate::palw_tb1::common_rebootstrap::BODY_LEN]>::scan_native_wire_v1(frame); }
    if key.strip_prefix(COMMON_JOINT_READY).is_some_and(|id| id.len() == 64) { return JointReadyReceipt::scan_native_wire_v1(frame); }
    if key == TB1_JOINT_READY { return JointReadyReceipt::scan_native_wire_v1(frame); }
    if key == TB1_RECOVERY_KEY { return RecoveryReceipt::scan_native_wire_v1(frame); }
    if key == super::mad2_first::CUT {
        return crate::palw_tb1::mad2_first::FirstEnrollmentV1::scan_native_wire_v1(frame);
    }
    if key == super::mad2_first::REGISTERED {
        return <(Hash64, Hash64, u64)>::scan_native_wire_v1(frame);
    }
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
    // A historical g + 64-byte key can itself begin with the ASCII bytes gc2/.
    if key.len() != 65 && key.starts_with(b"gc2/") { return super::gc2_state_rows::scan(key, frame); }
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
    DirectService(Box<crate::palw_tb1::direct::Verified>),
    Moe3Award(Box<super::moe3_award::Award>),
    ModelEvidence(super::common_admission::ModelEvidence),
    ModelRotation(crate::palw_tb1::mad2_rotation::Rotation),
    Moe3ServicePlan(crate::palw_tb1::mad2_admission::service::AuthorizedPlan),
    AdmissionAuthority(AdmissionAuthorityReceipt),
    CommonAuthority { receipt: AdmissionAuthorityReceipt, funded: Option<crate::palw_tb1::mad2_authority::FundedRoster>, genesis_models: Vec<(Hash64, Hash64)> },
    AdmissionOpening(Proposal),
    RetirementReview(Box<review::AuthorizedReview>),
    ModelRetirement(Box<crate::palw_tb1::mad2_admission::retirement::AuthorizedRetirement>),
    ModelSafety(crate::palw_tb1::mad2_admission::control::AuthorizedControl),
    CommonOpening(Box<AdmissionProposal>, crate::palw_tb1::mad2_admission::registration::RegistrationOpening),
    CommonDecision(Box<crate::palw_tb1::mad2_admission::VerifiedAdmission>),
    CommonConflict(Box<crate::palw_tb1::mad2_admission::VerifiedAdmission>),
    AdmissionBallot { vote: VerifiedBallot, track_generation: bool },
    CommonRecovery(Box<crate::palw_tb1::common_rebootstrap::CommonRecoveryReceipt>, Box<stage_capacity::Allocation>, Option<Box<crate::palw_tb1::common_rebootstrap::KeyBoundRecovery>>),
    ShortFreeze(Box<crate::palw_tb1::short_freeze::VerifiedFreeze>),
    RoleIntent(Box<role_intent::Verified>),
    CommonDutyKeys(Box<crate::palw_tb1::common_keys::VerifiedCommonDutyKeys>),
    MinimalOperatorRegistration(Box<super::minimal_operator::VerifiedOperatorRegistrationV1>),
    MinimalReview(Box<super::minimal_review::VerifiedMinimalUpdateV1>),
    FastCycleLease(Box<super::fast_cycle::VerifiedLeaseAdmission>),
    FastJobOffer(Box<super::fast_jobs::VerifiedJobAdmission>),
    FastCyclePacket(Box<super::fast_vss::VerifiedCyclePacketV1>),
    FastCyclePublication(Box<super::fast_vss::VerifiedPublicationV1>),
    FastExecClose(Box<super::fast_jobs::execution::VerifiedExecCloseV2>),
    HolderLeaseOpen(Box<HolderLease>),
    HolderLeaseExpire(Hash64),
    Recovery(Box<RecoveryReceipt>),
    CommonJointReady(Box<JointReadyReceipt>, Hash64),
    SelectedJoint(Box<handover::generation::edge_contract::anchor::observed_joint::CheckedJoint>),
    JointReady(Box<JointReadyReceipt>),
    CommonRoleFreeze(Box<CommonRoleFreeze>),
    SelectedRoleFreeze(Box<handover::generation::edge_contract::anchor::role_lock::Checked>),
    CommonHandover(Box<handover::Handover>, Box<stage_capacity::Allocation>, Option<handover::restart::ledger::Permit>),
    CohortAuthorization(Box<handover::authorization::Verified>),
    Succession(Box<succession::CheckedSuccession>),
    CommonReleaseConflict(crate::palw_tb1::release_batch_carrier::common_conflict::VerifiedConflict),
    CommonRoleAssignment(Box<CommonRoleAssignment>, Option<Box<handover::generation::Decision>>),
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
    SplitFiling(Box<crate::palw_tb1::split_filing::Update>),
    ParameterPiece(crate::palw_tb1::qf1_terminal_carrier::ParameterPiece),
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

const BURN_RESUME_QUORUM: &[u8] = b"MAD2/burn-resume-quorum/";

impl PalwChainStateV2 {
    pub fn mad2_undecided(&self, anchor: Hash64) -> Option<Mad2Undecided> {
        let proposal: Proposal = self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'p', &anchor.as_bytes()))?;
        let daa = self.last_point()?.daa_score;
        Some(if daa < proposal.deadline_exclusive { Mad2Undecided::Pending(proposal) } else { Mad2Undecided::Expired(proposal) })
    }

    pub fn model_burn_receipt(&self, class: Hash64) -> Option<crate::palw_model_pause_v1::carrier::Receipt> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'u', &class.as_bytes()))
    }

    /// Enrollment and full signed carrier of a funded BFT resume, keyed by the
    /// operation in its receipt. Later pauses leave this evidence addressable.
    pub fn model_burn_resume_quorum(&self, operation: Hash64) -> Option<(Hash64, Vec<u8>)> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &[BURN_RESUME_QUORUM, operation.as_byte_slice()].concat())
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
    /// The accepted transaction and its evidence while retained. After adjudication
    /// and expiry the transaction remains queryable with an empty payload.
    pub fn tb1_common_release_filing(&self, assignment: Hash64, seat: u8) -> std::io::Result<Option<(Hash64, Vec<u8>)>> {
        let key = [COMMON_CONFLICT_FILING, assignment.as_byte_slice(), &[seat]].concat();
        self.kernel_route.as_ref().and_then(|route| route.aux.get(&(TABLE, key)))
            .map(|raw| borsh::from_slice(raw)).transpose()
    }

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

    pub(crate) fn tb1_role_intents(&self, round: Hash64) -> std::io::Result<Option<Vec<role_intent::Entry>>> {
        self.kernel_route.as_ref().and_then(|route| route.aux.get(&(TABLE, public_key(role_intent::ROSTER, round))))
            .map(|bytes| borsh::from_slice(bytes)).transpose()
    }

    /// Commitments in elected seat order. A lock never substitutes for a binding.
    pub fn tb1_role_key_lock(&self, assignment: Hash64) -> std::io::Result<Option<[Hash64; 4]>> {
        self.kernel_route.as_ref().and_then(|route| route.aux.get(&(TABLE, public_key(role_intent::LOCK, assignment))))
            .map(|bytes| borsh::from_slice(bytes)).transpose()
    }

    pub fn tb1_common_role_freeze(&self, round: Hash64) -> std::io::Result<Option<CommonRoleFreeze>> {
        self.kernel_route.as_ref().and_then(|route| route.aux.get(&(TABLE, public_key(COMMON_ROLE_FREEZE, round))))
            .map(|bytes| borsh::from_slice(bytes)).transpose()
    }

    pub fn tb1_generation_decision(&self, assignment: Hash64) -> std::io::Result<Option<handover::generation::Decision>> {
        self.kernel_route.as_ref().and_then(|route| route.aux.get(&(TABLE, public_key(handover::generation::ROW, assignment))))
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
        self.read_certified_exec(tip, close).ok()
    }

    pub fn read_certified_exec(
        &self, tip: Hash64, close: Hash64,
    ) -> Result<(Moe2ExecCloseReceipt, ExecCertificateReceipt), CertifiedExecReadError> {
        use CertifiedExecReadError::*;
        let actual = self.last_point().ok_or(MissingPoint { close })?.block;
        if actual != tip {
            return Err(StateMismatch { close, expected: tip, actual });
        }
        let row = |prefix| self.kernel_route.as_ref()?.aux.get(&(TABLE, key(prefix, &close.as_bytes()))).map(Vec::as_slice);
        certified_exec_rows(close, tip, row(b'E'), row(b'S'))
    }

    pub fn tb1_pending_exec_roots(&self, close: Hash64) -> Option<ExecCloseRoots> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'e', &close.as_bytes()))
    }

    /// Native EXEC-close index grammar used by the offline predecessor inventory.
    pub fn predecessor_exec_close_key_v1(&self, table:u8, row:&[u8])->Option<Hash64>{
        if table!=TABLE{return None;}
        let key:&[u8;64]=row.strip_prefix(b"E")?.try_into().ok()?;
        Some(Hash64::from_bytes(*key))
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
        self.find_tb1_certificate_pair(exec_close, None)
    }

    /// Match the exact publication recorded in this Original's selected G14 duty.
    pub fn tb1_certificate_pair_for_duty(&self, exec_close: Hash64, duty: &PanelReplayDuty) -> Option<(Hash64, Hash64, Hash64)> {
        self.find_tb1_certificate_pair(exec_close, Some(duty.certificate))
    }

    fn find_tb1_certificate_pair(&self, exec_close: Hash64, expected_panel: Option<Hash64>) -> Option<(Hash64, Hash64, Hash64)> {
        let tip = self.last_point()?.block;
        let (_, exec) = self.tb1_certified_exec(tip, exec_close)?;
        let route = self.kernel_route.as_ref()?;
        route.aux.range((TABLE, vec![b'B'])..(TABLE, vec![b'C'])).find_map(|((_, k), _)| {
            let close = Hash64::from_bytes(k.get(1..)?.try_into().ok()?);
            let receipt = self.tb1_panel_close(close)?;
            let panel = self.tb1_panel_certificate(close)?;
            (receipt.block == close && receipt.exec_close == exec_close && receipt.exec_certificate == exec.certificate()
                && expected_panel.is_none_or(|expected| panel.certificate() == expected)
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

    pub(crate) fn common_prepared_row(&self, block: Hash64) -> std::io::Result<Option<[Hash64; 3]>> {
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
        self.qf1_original_page(after, OriginalPage::Live)
    }

    pub fn qf1_retained_original_page(&self, after: Option<Hash64>) -> std::io::Result<(Vec<(Hash64, Hash64)>, Option<Hash64>)> {
        self.qf1_original_page(after, OriginalPage::Retained)
    }

    fn qf1_original_page(&self, after: Option<Hash64>, scope: OriginalPage) -> std::io::Result<(Vec<(Hash64, Hash64)>, Option<Hash64>)> {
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
            let available = if scope == OriginalPage::Award {
                self.qf1_award_source_pending(claim)?
            } else if scope != OriginalPage::Live {
                self.qf1_material_required_at_tip(claim)? || self.qf1_has_source_body(block)
                    || (scope == OriginalPage::Inventory && self.qf1_award_source_pending(claim)?)
            } else {
                let end = if self.qf1_split_open(claim) { self.qf1_hard_end(claim) } else { self.qf1_filing_end(claim) };
                // Discovery must retain a Fast Original through preparation,
                // its full public window and pending follow-up. This is a
                // scheduling hint. Each carrier checks its own authority.
                daa < end.unwrap_or(deadline) || self.fast_court_window(claim)?.is_some_and(|window| {
                    !window.terminal && (window.opened_ms.is_none() || window.hard_open())
                })
            };
            if available { result.push((claim, block)); }
            last = Some(claim);
        }
        Ok((result, if rows.peek().is_some() { last } else { None }))
    }

    fn material_duty_available(&self, draw: &PanelReplayDuty, actor: Hash64, daa: u64) -> bool {
        daa < draw.deadline && self.qf1_filing_end(draw.original).is_some_and(|end| daa < end)
            && draw.selected.contains(&actor) && !self.qf1_material_request_exists(draw.original, actor)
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

    /// Resolve an indexed, certified EXEC slot to its unique selected Original.
    pub fn qf1_original_for_slot(&self, close: Hash64, slot: u64) -> std::io::Result<Option<(Hash64, Qf1PanelOriginal)>> {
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
        if self.qf1_original_receipt(original) != Some((intake.original_block, intake.deadline)) {
            return Err(malformed());
        }
        Ok(Some((original, intake)))
    }

    /// Find the selected actor's unused material request on an indexed EXEC slot.
    pub fn qf1_material_duty_for_slot(&self, close: Hash64, slot: u64, actor: Hash64) -> std::io::Result<Option<PanelReplayDuty>> {
        let Some((original, intake)) = self.qf1_original_for_slot(close, slot)? else { return Ok(None) };
        let malformed = || std::io::Error::new(std::io::ErrorKind::InvalidData, "inconsistent selected QF1 draw");
        let Some(draw) = self.qf1_panel_draw(original) else { return Ok(None) };
        if draw.original != original || (draw.original_block, draw.deadline) != (intake.original_block, intake.deadline) {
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

    /// Local signers must distinguish a missing approval from a damaged receipt.
    pub fn qf1_panel_approval_checked(&self, original: Hash64) -> std::io::Result<Option<Hash64>> {
        let route = self.kernel_route.as_ref().ok_or(std::io::ErrorKind::WouldBlock)?;
        route.aux.get(&(TABLE, key(b'A', &original.as_bytes())))
            .map(|bytes| borsh::from_slice::<Hash64>(bytes)).transpose()
    }

    pub fn qf1_original_verification(&self, original: Hash64) -> Option<Qf1OriginalVerification> {
        self.qf1_original_verification_at(original, self.last_point()?.daa_score)
    }

    pub(super) fn qf1_original_verification_at(&self, original: Hash64, daa: u64) -> Option<Qf1OriginalVerification> {
        let route = self.kernel_route.as_ref()?;
        let (_, deadline): (Hash64, u64) = route.aux_row(TABLE, &key(b'R', &original.as_bytes()))?;
        let status = CourtStatus::read(route, original).ok()?;
        if self.qf1_deadlines(original).is_some() && status.refuted { return Some(Qf1OriginalVerification::Unverified); }
        if daa >= self.qf1_hard_end(original)? && (self.qf1_opening_exhaustion(original).is_some() || self.qf1_court_holds_open(original, &status)) {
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
        let route = self.kernel_route.as_ref()?;
        let status = CourtStatus::read(route, original).ok()?;
        // Corrupt or unpaired evidence is not a successful replay or a conviction.
        let _ = checked_first_refutation(route, original).ok()?;
        if selected_v3::protected_route(route, original) {
            if status.refuted || selected_v3::split_refuted(route, original).ok()? {
                return Some(Qf1CourtOutcome::Refuted);
            }
            let row = self.gc2_selected_court_v3(original).ok()??;
            if row.locked.is_none() || selected_v3::split_pending(route, original).ok()? {
                return Some(Qf1CourtOutcome::Pending);
            }
            let account = self.gc2_court_material_account_v3(original).ok()??;
            if row.missed.is_some() || row.certificate.is_none() || account.failure.is_some() {
                return Some(Qf1CourtOutcome::Unverified);
            }
            let publication = self.gc2_court_publications_v3(original).ok()??;
            if publication.economic.is_none() || publication.failure.is_some() || account.pending() {
                return Some(Qf1CourtOutcome::Unverified);
            }
            // All original Final, approval and duty checks below still apply.
        }
        if let Some(failed)=self.minimal_failed_review(original).ok()? {
            return Some(if failed.kind==super::minimal_review::MinimalFailureKindV1::ObjectiveFalseCcu {
                Qf1CourtOutcome::Refuted
            }else{Qf1CourtOutcome::Unverified});
        }
        if let Some(terminal) = self.fast_final_court_terminal(original).ok()? {
            use super::court6h::CourtTerminalKindV1;
            return Some(match terminal.kind {
                CourtTerminalKindV1::ClosedVerified => Qf1CourtOutcome::ReplayVerified,
                CourtTerminalKindV1::ClosedRefuted => Qf1CourtOutcome::Refuted,
                CourtTerminalKindV1::ClosedUnresolved => Qf1CourtOutcome::Unverified,
            });
        }
        if self.fast_final_contract_exists(original).ok()? {
            return Some(if self.qf1_has_valid_refutation(original) { Qf1CourtOutcome::Refuted } else { Qf1CourtOutcome::Pending });
        }
        let deadline = self.qf1_hard_end(original)?;
        if status.refuted {
            return Some(Qf1CourtOutcome::Refuted);
        }
        if daa < deadline || self.qf1_split_open(original) {
            return Some(Qf1CourtOutcome::Pending);
        }
        if self.qf1_opening_exhaustion(original).is_some() || self.qf1_expired_hold(original).is_some() || self.qf1_court_holds_open(original, &status) || self.qf1_panel_approval_block(original).is_none() {
            return Some(Qf1CourtOutcome::Unverified);
        }
        // A caller may be preparing a candidate at a later DAA than the
        // selected state. Only the hard-deadline sweep can close a timed case.
        if self.qf1_deadlines(original).is_some()
            && self.kernel_route.as_ref()?.aux_row::<Hash64>(TABLE, &public_key(HARD_CLOSED, original)).is_none() {
            return Some(Qf1CourtOutcome::Pending);
        }
        Some(Qf1CourtOutcome::ReplayVerified)
    }

    /// Exact native evidence, without consulting a legacy DAA timeout.
    pub(super) fn fast_final_verified_evidence(&self, claim: Hash64) -> bool {
        let _operation = crate::pq_accounts::auth_limits::rechecks::operation();
        let approved = match self.fast_final_contract_exists(claim) {
            Ok(true) => self.fast_final_provisional_award_allowed(claim).unwrap_or(false),
            Ok(false) => self.qf1_panel_approval_block(claim).is_some(),
            Err(_) => false,
        };
        approved && self.fast_final_disputes_clear(claim)
    }

    /// A negative check only. Both issuance and confirmation require their
    /// own authenticated approval from the very same selected state.
    pub(super) fn fast_final_disputes_clear(&self, claim: Hash64) -> bool {
        let Some(route) = self.kernel_route.as_ref() else { return false };
        let Ok(status) = CourtStatus::read(route, claim) else { return false };
        let clear = match self.fast_final_contract_exists(claim) {
            Ok(true) => self.minimal_work_fault(claim).is_ok_and(|v|v.is_none())
                && self.minimal_failed_review(claim).is_ok_and(|v|v.is_none()),
            Ok(false) => true,
            Err(_) => false,
        };
        !status.refuted && clear
            && !self.qf1_court_holds_open(claim,&status) && !self.qf1_split_open(claim)
            && self.qf1_opening_exhaustion(claim).is_none()
    }

    pub fn qf1_winner_trace_descriptor(&self, original: Hash64) -> Option<Hash64> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &public_key(WINNER_TRACE_DESCRIPTOR, original))
    }

    pub fn qf1_deadlines(&self, original: Hash64) -> Option<Deadlines> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &public_key(CLOCKS, original))
    }

    /// Branch and inclusive cutoff of an unresolved adjudication, with bits
    /// for unserved material, an open dispute and absent G14 approval.
    pub fn qf1_expired_hold(&self, original: Hash64) -> Option<(Hash64, u64, u8)> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &public_key(EXPIRED_HOLD, original))
    }

    pub fn qf1_court_deciding_block(&self, original: Hash64) -> Option<Hash64> {
        if let Some(point)=self.minimal_work_fault_decision(original).ok()? {return Some(point.block)}
        if let Some(failed)=self.minimal_failed_review(original).ok()? {return Some(failed.closed.block)}
        if let Some(receipt) = self.qf1_first_refutation(original) { return Some(receipt.decision); }
        if let Some((decision, _, _)) = self.qf1_expired_hold(original) { return Some(decision); }
        self.kernel_route.as_ref()?.aux_row(TABLE, &public_key(HARD_CLOSED, original))
    }

    /// External evidence required at the actual selected tip under its original
    /// signed window and the same unresolved holds used by the normal reclamation fold.
    pub fn qf1_material_required_at_tip(&self, claim: Hash64) -> std::io::Result<bool> {
        if self.fast_final_payload_release(claim)?.is_some()||self.minimal_failed_review(claim)?.is_some() { return Ok(false); }
        use std::io::{Error, ErrorKind};
        let now = self.last_point().ok_or(ErrorKind::InvalidData)?.daa_score;
        let route = self.kernel_route.as_ref().ok_or(ErrorKind::InvalidData)?;
        let (_, legacy): (Hash64, u64) = borsh::from_slice(route.aux.get(&(TABLE, key(b'R', &claim.as_bytes()))).ok_or(ErrorKind::InvalidData)?)?;
        let inclusive: Option<Deadlines> = route.aux.get(&(TABLE, public_key(CLOCKS, claim))).map(|r| borsh::from_slice(r)).transpose()?;
        if inclusive.map_or(now < legacy, |clock| now <= clock.material_until) { return Ok(true); }
        self.winner_material_retained(claim, now).map_err(|e| {
            let kind = match &e {
                PalwStateV2Error::NativeResource(_) | PalwStateV2Error::NativeContextUnavailable(_) => ErrorKind::WouldBlock,
                _ => ErrorKind::InvalidData,
            };
            Error::new(kind, e.to_string())
        })
    }

    /// Source bodies still owned by selected Court obligations, including unresolved duties.
    pub fn qf1_collect_source_hashes(&self, hashes: &mut crate::BlockHashSet) -> std::io::Result<()> {
        collect_source_hashes(self.kernel_route.as_ref(), hashes)
    }

    pub fn qf1_has_source_body(&self, hash: Hash64) -> bool {
        self.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, public_key(SOURCE_META, hash))))
    }

    /// Physical extent and reference count in this exact native generation.
    /// This is not an authenticated opening or a provider availability result.
    pub fn qf1_source_extent_v1(&self, hash: Hash64) -> std::io::Result<Option<(u64,u64)>> {
        self.source_body_metadata(hash)
    }

    fn source_body_metadata(&self, hash: Hash64) -> std::io::Result<Option<(u64, u64)>> {
        let key = public_key(SOURCE_META, hash);
        let Some(raw) = self.kernel_route.as_ref().and_then(|route| route.aux.get(&(TABLE, key))) else { return Ok(None) };
        let (len, owners) = borsh::from_slice::<(u64, u64)>(raw).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        if len == 0 || owners == 0 { return Err(std::io::ErrorKind::InvalidData.into()); }
        Ok(Some((len, owners)))
    }

    pub fn qf1_retained_source_body(&self, hash: Hash64) -> std::io::Result<Option<crate::block::Block>> {
        let Some(route) = &self.kernel_route else { return Ok(None) };
        let Some((len, _)) = self.source_body_metadata(hash)? else { return Ok(None) };
        let invalid = || std::io::Error::from(std::io::ErrorKind::InvalidData);
        let ticket = crate::palw_native_resource_v1::reserve_native_pending_requests_v1(len)
            .map_err(|why| std::io::Error::new(std::io::ErrorKind::WouldBlock,why))?;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(usize::try_from(len).map_err(|_| invalid())?).map_err(|e| std::io::Error::new(std::io::ErrorKind::OutOfMemory, e))?;
        let mut remaining = len;
        for i in 0..len.div_ceil(SOURCE_PART_BYTES as u64) {
            let part = route.aux.get(&(TABLE, source_part_key(hash, i))).ok_or_else(invalid)?;
            if part.len() as u64 != remaining.min(SOURCE_PART_BYTES as u64) { return Err(invalid()); }
            remaining -= part.len() as u64;
            bytes.extend_from_slice(part);
        }
        if let Some(owner)=&ticket {owner.materialized_v1();}
        crate::block::BlockTransactionsV3::decode_court_source_v1(&bytes, hash).map(Some)
    }

    pub fn qf1_source_close(&self, original: Hash64) -> Option<Hash64> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &public_key(SOURCE_CLOSE, original))
    }

    pub fn qf1_first_notice(&self, original: Hash64) -> Option<(Hash64, u64)> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &public_key(FIRST_NOTICE, original))
    }

    /// Exclusive ceiling of a first filing or of a follow-up to a timely notice.
    pub fn qf1_filing_end(&self, original: Hash64) -> Option<u64> {
        let (_, legacy) = self.qf1_original_receipt(original)?;
        let Some(clock) = self.qf1_deadlines(original) else { return Some(legacy) };
        let last = if self.qf1_first_notice(original).is_some() { clock.hard_until } else { clock.notice_until };
        last.checked_add(1)
    }

    pub fn qf1_hard_end(&self, original: Hash64) -> Option<u64> {
        match self.qf1_deadlines(original) {
            Some(clock) => clock.hard_until.checked_add(1),
            None => self.qf1_original_receipt(original).map(|(_, end)| end),
        }
    }

    pub fn qf1_retention_end(&self, original: Hash64) -> Option<u64> {
        match self.qf1_deadlines(original) {
            Some(clock) => clock.material_until.checked_add(1),
            None => self.qf1_original_receipt(original).map(|(_, end)| end),
        }
    }

    /// A malformed receipt cannot make an admitted QF1 claim eligible for
    /// settlement under a legacy, non-QF1 contract.
    pub(super) fn qf1_original_recorded(&self, original: Hash64) -> bool {
        self.kernel_route.as_ref().is_some_and(|route| route.aux.contains_key(&(TABLE, key(b'R', &original.as_bytes()))))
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
        if self.fast_exec_close(close).ok()?.is_some() {
            self.fast_exec_certificate(close).ok()??;
            return Some(key(b'I', &close.as_bytes()));
        }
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

    pub(super) fn qf1_confirmation_clear(&self, claim: Hash64) -> std::io::Result<bool> {
        use std::io::{Error, ErrorKind};
        let route = self.kernel_route.as_ref().ok_or_else(|| Error::new(ErrorKind::InvalidData, "missing confirmation state"))?;
        let invalid = |why| Error::new(ErrorKind::InvalidData, why);
        let status = CourtStatus::read(route, claim).map_err(invalid)?;
        let first = checked_first_refutation(route, claim).map_err(invalid)?;
        Ok(first.is_none() && !status.refuted && status.pending == 0 && !self.qf1_terminal_blocks_award(claim)
            && self.minimal_work_fault(claim)?.is_none() && self.fast_final_confirmation_allowed(claim)?)
    }

    pub(super) fn qf1_has_valid_refutation(&self, original: Hash64) -> bool {
        self.qf1_court_status(original).refuted || self.qf1_first_refutation(original).is_some()
            || self.minimal_work_fault(original).is_ok_and(|row|row.is_some())
    }

    pub fn qf1_first_refutation(&self, original: Hash64) -> Option<Qf1RefutationReceipt> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'F', &original.as_bytes()))
    }

    pub fn qf1_terminal_verdict_pending(&self, marker: &[u8; 64], daa: u64) -> bool {
        self.kernel_route
            .as_ref()
            .and_then(|route| route.aux_row::<Qf1TerminalRuling>(TABLE, &key(b'V', marker)))
            .is_some_and(|ruling| ruling.verdict == *marker && self.qf1_case_window_open_at(ruling.original,ruling.deadline,daa))
    }

    /// The selected, non-paying G14 intake writes exclusions without
    /// recording a public Final entitlement. Older private draws alone do
    /// not identify the new duty, even if they also contain just one seat.
    pub fn qf1_evaluation_actor(&self, claim: Hash64) -> Option<Hash64> {
        let route = self.kernel_route.as_ref()?;
        if route.aux.contains_key(&(TABLE, public_key(PUBLIC_ORIGINAL, claim)))
            || route.aux.contains_key(&(TABLE, public_key(WINNER_TRACE_DESCRIPTOR, claim)))
        {
            return None;
        }
        let (owner, producer) = self.g14_excluded_actors(claim)?;
        let draw = self.qf1_panel_draw(claim)?;
        let [actor] = draw.selected.as_slice() else { return None };
        (draw.original == claim && self.qf1_original_receipt(claim) == Some((draw.original_block, draw.deadline))
            && *actor != Hash64::default() && *actor != owner && producer != Some(*actor)).then_some(*actor)
    }

    /// Select a verified winner or evaluation case for an otherwise idle marker.
    /// The cursor is local template policy. Imported blocks use the exact pending
    /// verdict from the selected parent irrespective of the template scan order.
    pub fn next_winner_verdict(
        &self, daa: u64, after: &mut Option<[u8; 64]>,
    ) -> std::io::Result<Option<[u8; 64]>> {
        use std::ops::Bound::{Excluded, Included};
        let Some(route) = self.kernel_route.as_ref() else {
            *after = None;
            return Ok(None);
        };
        let start = after.as_ref().map_or_else(
            || Included((TABLE, vec![b'V'])),
            |marker| Excluded((TABLE, key(b'V', marker))),
        );
        let mut rows = route.aux.range((start, Excluded((TABLE, vec![b'W']))));
        for _ in 0..64 {
            let Some(((_, id), bytes)) = rows.next() else {
                *after = None;
                break;
            };
            let marker = id[1..].try_into().map_err(|_| std::io::ErrorKind::InvalidData)?;
            let ruling: Qf1TerminalRuling = borsh::from_slice(bytes)?;
            if marker != ruling.verdict {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            let eligible = self.qf1_case_window_open_at(ruling.original,ruling.deadline,daa) && (self.qf1_bmr1_requires_consent(ruling.original)
                || route.aux.contains_key(&(TABLE, public_key(WINNER_TRACE_DESCRIPTOR, ruling.original)))
                || (ruling.refuted && self.qf1_evaluation_actor(ruling.original).is_some()));
            // An exhausted read can look like a closed window. Leave
            // this row for the next page, after the last completed row.
            crate::pq_accounts::auth_limits::rechecks::advance_verdict(after, marker)?;
            if eligible {
                return Ok(Some(marker));
            }
        }
        Ok(None)
    }

    /// Maximum response bytes for outstanding requests. Reorgs unwind this
    /// counter with the individual pending rows in the same delta.
    pub fn public_opening_charge_after(&self, open: &crate::palw_tb1::panel_material::MaterialCaseOpened, daa: u64) -> Option<u64> {
        let (total, cap) = self.public_opening_budget(open, daa)?;
        (total <= cap && self.local_opening_quota(open)?.0).then_some(total)
    }

    fn public_opening_budget(&self, open: &MaterialCaseOpened, daa: u64) -> Option<(u64, u64)> {
        let (reservation, wire_charge) = open.request_charge()?;
        let charge = match &open.supplied {
            Some((bytes, _)) if self.qf1_local_evidence_policy(open.original).is_some() =>
                shared_openings::charge(self,open.original,open.actor,&open.case,bytes)?,
            _ => wire_charge,
        };
        let route = self.kernel_route.as_ref()?;
        if !route.aux.contains_key(&(TABLE, public_key(WINNER_TRACE_DESCRIPTOR, open.original))) { return None; }
        let stock = self.winner_work_material_bytes(reservation)?;
        let cap = self.qf1_deadlines(open.original).map_or(stock, |clock| clock.evidence_bytes.min(stock));
        let prior = match route.aux.get(&(TABLE, public_key(OPENING_BYTES, open.original))) {
            Some(bytes) => borsh::from_slice::<u64>(bytes).ok()?,
            None => 0,
        };
        let used = if open.supplied.is_some() && self.qf1_material_request_exists(open.original, open.actor) {
            let due: PanelMaterialCase = route.aux_row(TABLE, &material_key(open.original, open.actor))?;
            let placeholder = route.aux.get(&(TABLE, opening_part_key(open.original, open.actor)))?;
            if !due.pending || self.qf1_material_response_due(open.original,open.actor,&due,daa) || !placeholder.is_empty()
                || (due.attempt, due.root, due.index, due.count) != (open.case.attempt, open.case.root, open.case.index, open.case.count)
                || charge > due.reserved_reply_bytes() { return None; }
            prior.checked_sub(due.reserved_reply_bytes())?
        } else {
            if open.indexed_actors()?.any(|actor| self.qf1_material_request_exists(open.original, actor)) { return None; }
            prior
        };
        Some((used.checked_add(charge)?, cap))
    }

    // Cumulative distinct coordinates and outstanding requests have separate bounds.
    // Replacing a pending request with an authenticated deposit takes no new coordinate.
    fn local_opening_quota(&self, open: &MaterialCaseOpened) -> Option<(bool, u64)> {
        let Some(policy) = self.qf1_local_evidence_policy(open.original) else { return Some((true, 0)); };
        let route = self.kernel_route.as_ref()?;
        let count = match route.aux.get(&(TABLE, public_key(OPENING_COUNT, open.original))) {
            Some(raw) => borsh::from_slice::<u64>(raw).ok()?,
            None => 0,
        };
        let replacing = open.supplied.is_some() && self.qf1_material_request_exists(open.original, open.actor);
        let after = count.checked_add(if replacing { 0 } else { u64::try_from(open.coordinates()).ok()? })?;
        let cases = u64::from(policy.concurrent_cases);
        let pending: u64 = route.aux_row(TABLE, &public_key(MATERIAL_PENDING, open.original))?;
        let fits = after <= cases * u64::from(policy.openings_per_case)
            && (open.supplied.is_some() || pending.checked_add(u64::try_from(open.coordinates()).ok()?)?
                <= cases * u64::from(policy.parallel_openings));
        Some((fits, after))
    }

    /// A single new funded coordinate that fits a fresh service window but
    /// cannot use the reserved stock or remaining service. Batch size, late
    /// filing, malformed data, and duplicates cannot produce this receipt.
    pub fn qf1_opening_exhausted(&self, open: &MaterialCaseOpened, daa: u64) -> bool {
        let claim = open.original;
        if self.qf1_local_evidence_policy(claim).is_none() || !open.retain || open.coordinates() != 1
            || self.qf1_material_request_exists(claim, open.actor)
            || !self.qf1_filing_open_at(claim,daa)
            || self.qf1_opening_exhaustion(claim).is_some() { return false; }
        let Some((bytes, cap)) = self.public_opening_budget(open, daa) else { return false; };
        let Some((_, after)) = self.local_opening_quota(open) else { return false; };
        if let Ok(Some(window))=self.fast_court_window(claim){
            if !window.material_fits(usize::from(open.supplied.is_none())){return false;}
            let Some(policy)=self.qf1_local_evidence_policy(claim) else{return false};
            return bytes>cap || after>u64::from(policy.concurrent_cases)*u64::from(policy.openings_per_case)
                || !self.qf1_service_tail_fits(claim,daa,open.unanswered_coordinates());
        }
        let Some((interval, tail, _)) = self.material_service_terms(claim) else { return false; };
        let Some(clock) = self.qf1_deadlines(claim) else { return false; };
        let wait = if open.supplied.is_some() { 0 } else { tail };
        if interval == 0 || daa.checked_add(interval).and_then(|n| n.checked_add(wait)).is_none_or(|n| n > clock.hard_until) { return false; }
        let Some(policy) = self.qf1_local_evidence_policy(claim) else { return false; };
        // Reaching the in-flight ceiling alone is transient. The ordinary request
        // can be retried as previously reserved responses complete.
        let coordinates_exhausted = after > u64::from(policy.concurrent_cases) * u64::from(policy.openings_per_case);
        bytes > cap || coordinates_exhausted || !self.qf1_service_tail_fits(claim, daa, open.unanswered_coordinates())
    }

    pub(super) fn qf1_opening_exhaustion(&self, claim: Hash64) -> Option<(PanelMaterialCase, Hash64, u64)> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &public_key(OPENING_EXHAUSTED, claim))
    }

    pub fn qf1_material_request_exists(&self, original: Hash64, actor: Hash64) -> bool {
        self.kernel_route.as_ref().is_some_and(|route| route.aux.contains_key(&(TABLE, material_key(original, actor))))
    }

    pub fn qf1_scheduled_opening(&self, original: Option<Hash64>, daa: u64)
        -> std::io::Result<Option<(Hash64, crate::palw_tb1::panel_material::PublicOpening)>> {
        let Some((claim, actor)) = self.qf1_reserved_material_turn_at(daa) else { return Ok(None) };
        if original.is_some_and(|id| id != claim) { return Ok(None); }
        Ok(self.qf1_pending_material_case_at(claim, actor, daa)?
            .and_then(|case| case.public_position(claim, actor)).map(|opening| (claim, opening)))
    }

    pub fn qf1_pending_opening_page(&self, original: Option<Hash64>, after: Option<&[u8]>)
        -> std::io::Result<crate::palw_tb1::panel_material::PendingOpeningPage> {
        use std::ops::Bound::{Excluded, Included};
        let mut page = crate::palw_tb1::panel_material::PendingOpeningPage::default();
        let Some(route) = self.kernel_route.as_ref() else { return Ok(page) };
        let now = self.last_point().ok_or(std::io::ErrorKind::InvalidData)?.daa_score;
        let prefix = original.map_or_else(|| vec![b'M'], |id| key(b'M', &id.as_bytes()));
        let lower = match after {
            Some(cursor) if cursor.starts_with(&prefix) => Excluded((TABLE, cursor.to_vec())),
            Some(_) => return Err(std::io::ErrorKind::InvalidInput.into()),
            None => Included((TABLE, prefix)),
        };
        let upper = match original {
            Some(claim) => Included((TABLE, material_key(claim, Hash64::from_bytes([255; 64])))),
            None => Excluded((TABLE, vec![b'N'])),
        };
        if let (Excluded(lo), Included(hi)) = (&lower, &upper)
            && lo >= hi { return Ok(page); }
        let mut rows = route.aux.range((lower, upper)).peekable();
        for ((_, key), bytes) in rows.by_ref().take(64) {
            page.next = Some(key.clone());
            // MAD2 and MOE3 rows also start with M in this shared table.
            if key.len() != 129 { continue; }
            let (claim, actor) = key.get(1..).and_then(|s| s.split_first_chunk::<64>()).ok_or(std::io::ErrorKind::InvalidData)?;
            let claim = Hash64::from_bytes(*claim);
            let actor = Hash64::from_bytes(actor.try_into().map_err(|_| std::io::ErrorKind::InvalidData)?);
            let case: PanelMaterialCase = borsh::from_slice(bytes)?;
            if self.qf1_material_response_due(claim, actor, &case, now)
                && let Some(position) = case.public_position(claim, actor) {
                page.positions.push((claim, position));
            }

        }
        if rows.peek().is_none() { page.next = None; }
        Ok(page)
    }

    /// Time the selected contract set aside for already accepted responses
    /// and the new coordinates, followed by filing, adjudication and inclusion.
    pub fn qf1_material_service_fits(&self, claim: Hash64, request_daa: u64, coordinates: usize) -> bool {
        coordinates > 0 && self.qf1_service_tail_fits(claim, request_daa, coordinates)
    }

    /// Local quote preference for bonded service. Count the initial distinct
    /// marker opportunities using the same exclusive deadline as the writer.
    /// Returning zero still permits an ordinary third-party request.
    pub(crate) fn qf1_uncontested_request_prefix(&self, claim: Hash64, daa: u64, coordinates: usize) -> Option<usize> {
        if let Some(fits)=self.fast_material_service_fits(claim,coordinates).ok()? {return fits.then_some(coordinates);}
        if self.qf1_supplier_liability(claim).is_none() { return Some(coordinates); }
        let end = self.qf1_response_end(claim, daa, coordinates, true)?;
        let (interval, _, covered) = self.material_service_terms(claim)?;
        let delay = self.qf1_supplier_funding(claim).map(|funding| funding.attribution.inclusion_delay_daa);
        uncontested_turn_prefix(end, interval, coordinates, |start, after| {
            self.supplier_marker(claim, start, after, covered.is_some(), delay).is_none()
        })
    }

    pub fn qf1_split_filing_policy(&self, claim: Hash64) -> Option<crate::palw_tb1::winner_capacity::SplitFilingPolicy> {
        split_filing_policy(self.kernel_route.as_ref()?, claim)
    }

    pub fn qf1_signed_local_registration(&self, claim: Hash64) -> Option<(crate::palw_tb1::winner_clock::Policy, Hash64)> {
        borsh::from_slice(self.kernel_route.as_ref()?.aux.get(&(TABLE, public_key(LOCAL_SIGNED_REGISTRATION, claim)))?).ok()
    }

    pub fn qf1_local_evidence_policy(&self, claim: Hash64) -> Option<crate::palw_tb1::winner_capacity::LocalEvidencePolicy> {
        local_evidence_contract(self.kernel_route.as_ref()?, claim).map(|(policy, _)| policy)
    }

    pub fn qf1_local_artifact_root(&self, claim: Hash64) -> Option<Hash64> {
        local_evidence_contract(self.kernel_route.as_ref()?, claim).map(|(_, root)| root)
    }

    /// Transport and verification reserved by this Original's signed EXEC slot.
    pub fn qf1_winner_service_rate(&self, claim: Hash64) -> Result<Option<crate::palw_tb1::winner_capacity::ServiceVector>, &'static str> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(None) };
        route.aux.get(&(TABLE, public_key(CLAIM_SERVICE_RATE, claim))).map(|bytes| {
            borsh::from_slice(bytes).map_err(|_| "invalid winner service rate")
        }).transpose()
    }

    fn material_service_terms(&self, claim: Hash64) -> Option<(u64, u64, Option<u64>)> {
        let route = self.kernel_route.as_ref()?;
        let old = route.aux.get(&(TABLE, public_key(MATERIAL_SERVICE, claim)));
        let new = route.aux.get(&(TABLE, public_key(COVERED_MATERIAL_SERVICE, claim)));
        match (old, new) {
            (Some(raw), None) => {
                let (interval, tail) = borsh::from_slice::<(u64, u64)>(raw).ok()?;
                Some((interval, tail, None))
            }
            (None, Some(raw)) => {
                let (interval, tail, slack) = borsh::from_slice::<(u64, u64, u64)>(raw).ok()?;
                Some((interval, tail, Some(slack)))
            }
            _ => None,
        }
    }

    pub(crate) fn tb1_close_overlaps_material_turn(&self, row: &stage_capacity::Reservation, step: u64) -> bool {
        let Some(route) = &self.kernel_route else { return false };
        let Some(last) = row.last_possible_mining_close(row.accepted_blue, row.accepted_daa, step) else { return false };
        let due = |daa: u64| (TABLE, [MATERIAL_TURN_DUE.as_slice(), &daa.to_be_bytes()].concat());
        route.aux.range(due(row.accepted_daa)..=due(last)).next().is_some()
            || self.court_stages_overlap(row.accepted_daa, last).unwrap_or(true)
    }

    fn after_reserved_mining_closes(&self, claim: Hash64, start: u64) -> Option<u64> {
        let Some(step) = self.staged_marker_step(claim).ok()? else { return Some(start) };
        let point = self.last_point()?;
        match stage_capacity::latest_reserved_mining_close(self, point.blue_score, point.daa_score, step).ok()? {
            Some(last) if start <= last => last.checked_add(1),
            _ => Some(start),
        }
    }

    fn supplier_marker(&self, claim: Hash64, start: u64, after: u64, covered: bool, delay: Option<u64>) -> Option<u64> {
        let route = self.kernel_route.as_ref()?;
        let Some(delay) = delay.filter(|_| covered) else {
            return (self.after_reserved_mining_closes(claim, start) == Some(start)
                && self.qf1_marker_turn_at(claim, start)
                && !Self::supplier_marker_occupied(route, None, start)
                && !self.court_marker_held_by_other(claim, start))
            .then_some(start);
        };
        supplier_turn::earliest_available(start, after, delay, |first, last| self.free_supplier_marker(claim, first, last))
    }

    fn free_supplier_marker(&self, claim: Hash64, start: u64, last: u64) -> Option<u64> {
        let route = self.kernel_route.as_ref()?;
        let legacy = self.court_service_state_v1();
        let start = self.after_reserved_mining_closes(claim, start)?;
        supplier_turn::available_in_phase(start, last, |daa| self.qf1_next_marker_daa(claim, daa), |daa|
            Self::supplier_marker_occupied(route, legacy, daa) || self.court_marker_held_by_other(claim, daa))
    }

    fn supplier_marker_occupied(
        route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
        legacy: Option<&crate::palw_court_service_state_v2::CourtServiceStateV2>,
        daa: u64,
    ) -> bool {
        route.aux.contains_key(&(TABLE, [MATERIAL_TURN_DUE.as_slice(), &daa.to_be_bytes()].concat()))
            || legacy.is_some_and(|service| service.book.remaining.get(&daa).is_some_and(|free| *free != service.book.budget))
    }

    /// A pre-held authenticated opening creates no future response obligation.
    pub fn qf1_service_tail_fits(&self, claim: Hash64, request_daa: u64, coordinates: usize) -> bool {
        match self.fast_material_service_fits(claim,coordinates){
            Ok(Some(fits))=>fits,Err(_)=>false,Ok(None)=>
                self.qf1_deadlines(claim).is_none() || self.qf1_response_end(claim, request_daa, coordinates, false).is_some()
        }
    }

    /// Exclusive response cutoff fixed when the batch is included. All positions
    /// can be served in any order. The full signed filing and decision tail is
    /// still available after the last scheduled response.
    fn qf1_response_end(&self, claim: Hash64, accepted: u64, coordinates: usize, retained: bool) -> Option<u64> {
        let clock = self.qf1_deadlines(claim)?;
        let route = self.kernel_route.as_ref()?;
        let (interval, tail, covered) = self.material_service_terms(claim)?;
        if coordinates == 0 {
            // Evidence already present in this transaction requires no supply turn.
            // Leave one funded service unit for the final filing.
            return (interval != 0 && accepted.checked_add(interval)? <= clock.hard_until)
                .then(|| accepted + 1);
        }
        let pending = route.aux_row::<u64>(TABLE, &public_key(MATERIAL_PENDING, claim))?;
        let outstanding_end = accepted.checked_add(pending.checked_mul(interval)?)?;
        // Expired unanswered cases continue to block Final, but their elapsed
        // service slots cannot occupy the start of every subsequent reservation.
        let reserved = match route.aux.get(&(TABLE, public_key(MATERIAL_RESERVED_UNTIL, claim))) {
            Some(bytes) => {
                let end = borsh::from_slice::<u64>(bytes).ok()?;
                if pending != 0 && self.qf1_supplier_liability(claim).is_some() {
                    // A later outstanding coordinate may own the tail even when
                    // earlier replies have already reduced the pending count.
                    end.max(accepted)
                } else {
                    end.clamp(accepted, outstanding_end)
                }
            }
            None => outstanding_end,
        };
        let last = reserved.checked_add(u64::try_from(coordinates).ok()?.checked_mul(interval)?)?;
        if interval == 0 || tail == 0 || last.checked_add(tail)? > clock.hard_until { return None; }
        let nominal_end = last.checked_add(1)?;
        if retained && let Some(slack) = covered && slack > 0 && self.qf1_supplier_liability(claim).is_some()
            && let Some(funding) = self.qf1_supplier_funding(claim)
        {
            // Move only this new batch and keep the full filing and adjudication tail.
            // Try all coordinates together so a shorter prefix stays independently payable.
            let delay = funding.attribution.inclusion_delay_daa;
            if delay > 0 && delay < interval {
                let latest_end = clock.hard_until.checked_sub(tail)?.checked_add(1)?.min(nominal_end.saturating_add(slack));
                let end = self.available_bonded_batch_end(claim, nominal_end, latest_end, interval, coordinates, delay);
                if let Some(end) = end { return Some(end); }
            }
        }
        // Public material may still be requested without attributing a missed opportunity.
        Some(nominal_end)
    }

    fn available_bonded_batch_end(&self, claim: Hash64, nominal_end: u64, latest_end: u64, interval: u64, count: usize, delay: u64) -> Option<u64> {
        supplier_turn::available_batch_end(nominal_end, latest_end, interval, count, delay,
            |start, last| self.free_supplier_marker(claim, start, last))
    }

    pub fn qf1_material_reference_payment(&self, accepting_block: Hash64) -> Option<MaterialPayment> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &public_key(REFERENCE_PAYMENT, accepting_block))
    }

    pub fn qf1_material_payment(&self, accepting_block: Hash64) -> Option<MaterialPayment> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &public_key(MATERIAL_PAYMENT, accepting_block))
    }

    /// Inclusive service interval assigned on this branch to a bonded supplier's
    /// coordinate. Assignment alone does not establish delivery or inclusion.
    pub fn qf1_material_request_turn(&self, original: Hash64, coordinate: Hash64) -> Option<(u64, u64)> {
        let key = [REQUEST_TURN.as_slice(), original.as_byte_slice(), coordinate.as_byte_slice()].concat();
        self.kernel_route.as_ref()?.aux_row(TABLE, &key)
    }

    pub fn qf1_material_retry_turn(&self, original: Hash64, coordinate: Hash64) -> Option<u64> {
        let key = [REQUEST_RETRY.as_slice(), original.as_byte_slice(), coordinate.as_byte_slice()].concat();
        self.kernel_route.as_ref()?.aux_row(TABLE, &key)
    }

    pub fn qf1_reserved_material_turn_at(&self, daa: u64) -> Option<(Hash64, Hash64)> {
        self.material_turn_booking(daa).map(|(pair, _)| pair)
    }

    /// Only the original signed turn can contribute empty-block evidence.
    pub fn qf1_original_material_turn_at(&self, daa: u64) -> Option<(Hash64, Hash64)> {
        self.material_turn_booking(daa).and_then(|(pair, retry)| (!retry).then_some(pair))
    }

    fn material_turn_booking(&self, daa: u64) -> Option<((Hash64, Hash64), bool)> {
        let key = [MATERIAL_TURN_DUE.as_slice(), &daa.to_be_bytes()].concat();
        supplier_turn::due_booking(self.kernel_route.as_ref()?.aux.get(&(TABLE, key))?).ok()
    }

    /// A selected coinbase-only block with free marker space in the assigned
    /// turn. Delivery, payer eligibility and protected Mass are separate facts.
    pub fn qf1_material_empty_block(&self, original: Hash64, coordinate: Hash64) -> Option<(Hash64, u64)> {
        let key = [MATERIAL_EMPTY_BLOCK.as_slice(), original.as_byte_slice(), coordinate.as_byte_slice()].concat();
        self.kernel_route.as_ref()?.aux_row(TABLE, &key)
    }

    /// Remaining authorized response-carrier fees. Third-party payments
    /// never consume the supplier's signed fee allowance.
    pub fn qf1_supplier_remaining_fee(&self, original: Hash64) -> Option<u64> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &public_key(SUPPLIER_FEE_REMAINING, original))
    }

    /// Tracks both initial response inputs and their currently held change.
    pub fn qf1_supplier_input_reserved(&self, input: crate::tx::TransactionOutpoint) -> bool {
        self.kernel_route.as_ref().is_some_and(|route| route.aux.contains_key(&(TABLE, supplier_input_key(input))))
    }

    pub fn qf1_supplier_funding(&self, original: Hash64) -> Option<SupplierFunding> {
        let route = self.kernel_route.as_ref()?;
        let mut funding: SupplierFunding = route.aux_row(TABLE, &public_key(SUPPLIER_FUNDING, original))?;
        if let Some(bytes) = route.aux.get(&(TABLE, public_key(SUPPLIER_CHANGE, original))) {
            funding.inputs = borsh::from_slice(bytes).ok()?;
        }
        Some(funding)
    }

    pub fn qf1_supplier_reply_funding(&self, original: Hash64, initial: [crate::tx::TransactionOutpoint; 2])
        -> Option<SupplierFunding> {
        let route = self.kernel_route.as_ref()?;
        let terms: SupplierFunding = route.aux_row(TABLE, &public_key(SUPPLIER_FUNDING, original))?;
        if initial != terms.inputs { return None; }
        self.qf1_current_supplier_reply_funding(original)
    }

    pub fn qf1_current_supplier_reply_funding(&self, original: Hash64) -> Option<SupplierFunding> {
        let route = self.kernel_route.as_ref()?;
        let funding = self.qf1_supplier_funding(original)?;
        (funding.inputs.iter().all(|point| route.aux_row::<Hash64>(TABLE, &supplier_input_key(*point)) == Some(original))
            && funding.total_fee()? <= self.qf1_supplier_remaining_fee(original)?)
            .then_some(funding)
    }

    pub fn qf1_supplier_default_decision(&self, original: Hash64, coordinate: Hash64) -> Option<Hash64> {
        let key = [SUPPLIER_DEFAULT.as_slice(), original.as_byte_slice(), coordinate.as_byte_slice()].concat();
        self.kernel_route.as_ref()?.aux_row(TABLE, &key)
    }

    pub fn qf1_material_turn_funding(&self, original: Hash64, coordinate: Hash64) -> Option<(Hash64, u64, u64)> {
        let key = [MATERIAL_FUNDED_BLOCK.as_slice(), original.as_byte_slice(), coordinate.as_byte_slice()].concat();
        self.kernel_route.as_ref()?.aux_row(TABLE, &key)
    }

    pub fn qf1_material_request_supplier(&self, original: Hash64, coordinate: Hash64) -> Option<(Hash64, PalwBondKeyV2, u64)> {
        let key = [REQUEST_SUPPLIER.as_slice(), original.as_byte_slice(), coordinate.as_byte_slice()].concat();
        self.kernel_route.as_ref()?.aux_row(TABLE, &key)
    }

    pub fn qf1_material_request_at(&self, original: Hash64, actor: Hash64) -> Option<(Hash64,u64)> {
        let key = [REQUEST_AT.as_slice(), original.as_byte_slice(), actor.as_byte_slice()].concat();
        self.kernel_route.as_ref()?.aux_row(TABLE, &key)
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
        Ok(self.qf1_material_response_due(original, actor, &case, daa).then_some(case))
    }

    fn qf1_material_response_due(&self, claim: Hash64, actor:Hash64, case: &PanelMaterialCase, daa: u64) -> bool {
        match self.fast_material_response_open(claim,actor,case){Ok(Some(open))=>return open,Err(_)=>return false,Ok(None)=>{}}
        case.pending && daa < case.deadline
            && (self.qf1_deadlines(claim).is_some() || !self.qf1_court_status(claim).refuted)
    }

    /// Check a request in the committed state at the prospective carrier's DAA.
    pub fn qf1_pending_material_case_at(
        &self, original: Hash64, actor: Hash64, daa: u64,
    ) -> std::io::Result<Option<PanelMaterialCase>> {
        Ok(self.qf1_pending_material_case(original, actor)?.filter(|case| self.qf1_material_response_due(original,actor,case,daa)))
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
        if let Some(count) = route.aux.get(&(TABLE, public_key(MATERIAL_PENDING, original))) {
            return borsh::from_slice::<u64>(count).map_or(true, |count| count != 0);
        }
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
        let (actor, case, descriptor) = self.material_reply_terms(original, reply)?;
        if case.public_position(original, actor).is_some_and(|p| p.tile.is_some() || p.tree != crate::palw_qf1::TreeKind::Trace) { return None; }
        let index = case.count.checked_sub(from_end)?;
        crate::palw_tb1::panel_material::answered_opening(reply, original, actor, &case, descriptor, index,self.fast_material_answer_matches(original,actor,case.request,reply.hash()).ok()?.unwrap_or(reply.header.daa_score<case.deadline))
    }

    /// Authenticate a fulfilled request at an absolute TRACE position on this state.
    pub fn qf1_answered_trace_at<'a>(
        &self, original: Hash64, reply: &'a crate::block::Block, index: u64,
    ) -> Option<(&'a [u8], &'a [u8])> {
        let (actor, case, descriptor) = self.material_reply_terms(original, reply)?;
        if case.public_position(original, actor).is_some_and(|p| p.tile.is_some() || p.tree != crate::palw_qf1::TreeKind::Trace) { return None; }
        crate::palw_tb1::panel_material::answered_opening(reply, original, actor, &case, descriptor, index,self.fast_material_answer_matches(original,actor,case.request,reply.hash()).ok()?.unwrap_or(reply.header.daa_score<case.deadline))
    }

    pub fn qf1_opened_position(&self, original: Hash64, position: u32) -> Option<(u32, Hash64)> {
        let (count, root) = self.kernel_route.as_ref()?.aux_row::<(u32, Hash64)>(TABLE, &tile_root_key(original, position))?;
        if self.qf1_deadlines(original).is_some_and(|clock| count > clock.max_position_tiles) { return None; }
        Some((count, root))
    }

    pub fn qf1_parameter_piece(&self, original: Hash64, index: u32) -> Option<&[u8]> {
        let route = self.kernel_route.as_ref()?;
        if self.qf1_local_evidence_policy(original).is_some() {
            return shared_parameters::owned(route, original, self.qf1_local_artifact_root(original)?, index);
        }
        route.aux.get(&(TABLE, parameter_key(original, index))).map(Vec::as_slice)
    }

    pub(crate) fn qf1_has_fragment_room(&self, claim: Hash64, reservation: Hash64, bytes: u64) -> bool {
        self.qf1_fragment_charge(claim, reservation, bytes).is_some()
    }

    /// A model leaf has no allegation about an execution. Indirect arithmetic
    /// evidence already needs a public work opening, whose request is the notice.
    pub(crate) fn qf1_parameter_window_open(&self, claim: Hash64, daa: u64) -> bool {
        match self.fast_court_window(claim){Ok(Some(w))=>return w.noticed&&w.hard_open()&&w.data_end_ms.is_some_and(|end|w.selected_ms<end)&&!self.qf1_court_status(claim).refuted,Err(_)=>return false,Ok(None)=>{}}
        match self.qf1_deadlines(claim) {
            Some(clock) => self.qf1_first_notice(claim).is_some_and(|(_, notice)| notice <= clock.notice_until && notice <= daa)
                && daa <= clock.hard_until && !self.qf1_court_status(claim).refuted,
            None => self.qf1_filing_end(claim).is_some_and(|end| daa < end),
        }
    }

    pub(crate) fn qf1_parameter_charge_after(&self, part: &crate::palw_tb1::qf1_terminal_carrier::ParameterPiece) -> Option<u64> {
        if self.qf1_parameter_piece(part.original, part.index).is_some() || !self.qf1_parameter_count_fits(part.original, 1) { return None; }
        self.qf1_fragment_charge(part.original, part.reservation, self.qf1_parameter_bytes(part.original, part.bytes.len())?)
    }

    fn qf1_fragment_charge(&self, claim: Hash64, reservation: Hash64, bytes: u64) -> Option<u64> {
        let stock = self.winner_work_material_bytes(reservation)?;
        let cap = self.qf1_deadlines(claim).map_or(stock, |clock| clock.evidence_bytes.min(stock));
        let route = self.kernel_route.as_ref()?;
        let used = match route.aux.get(&(TABLE, public_key(OPENING_BYTES, claim))) {
            Some(bytes) => borsh::from_slice::<u64>(bytes).ok()?,
            None => 0,
        };
        used.checked_add(bytes).filter(|&sum| sum <= cap)
    }

    pub fn qf1_retained_opening(&self, original: Hash64, position: crate::palw_tb1::panel_material::PublicOpening)
        -> Option<(&[u8], std::borrow::Cow<'_, [u8]>)> {
        if self.qf1_local_evidence_policy(original).is_some() {
            let (record,path) = shared_openings::read(self.kernel_route.as_ref()?,original,position)?;
            return Some((record, std::borrow::Cow::Owned(path)));
        }
        let key = opening_part_key(original, position.key(original));
        let bytes = self.kernel_route.as_ref()?.aux.get(&(TABLE, key))?;
        let (len, fields) = bytes.split_first_chunk::<2>()?;
        let (record, path) = fields.split_at_checked(usize::from(u16::from_be_bytes(*len)))?;
        path.len().is_multiple_of(64).then_some((record, std::borrow::Cow::Borrowed(path)))
    }

    pub fn qf1_public_opening_reply_block(&self, original: Hash64, position: crate::palw_tb1::panel_material::PublicOpening) -> Option<Hash64> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &public_key(OPENING_REPLY, position.key(original)))
    }

    pub fn qf1_answered_public_opening<'a>(&self, original: Hash64, reply: &'a crate::block::Block,
        opening: crate::palw_tb1::panel_material::PublicOpening) -> Option<(&'a [u8], &'a [u8])> {
        let (actor, case, descriptor) = self.material_reply_terms(original, reply)?;
        if actor != opening.key(original) { return None; }
        crate::palw_tb1::panel_material::answered_opening(reply, original, actor, &case, descriptor, opening.wire_index()?,self.fast_material_answer_matches(original,actor,case.request,reply.hash()).ok()?.unwrap_or(reply.header.daa_score<case.deadline))
    }

    pub fn qf1_check_public_material_reply(&self, claim: Hash64, actor: Hash64, payload: &[u8]) -> std::io::Result<bool> {
        let Some(case) = self.qf1_pending_material_case(claim, actor)? else { return Ok(false) };
        let descriptor = self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, public_key(WINNER_TRACE_DESCRIPTOR, claim))))
            .map(|bytes| borsh::from_slice::<Hash64>(bytes)).transpose()?;
        Ok(case.check_public_reply(claim, actor, descriptor, payload).is_some())
    }

    pub fn qf1_material_reply_marker(&self, original: Hash64, parent: Hash64, candidate: &crate::block::Block) -> Option<[u8; 64]> {
        let (actor, case, descriptor) = self.material_reply_case(original, parent, candidate)?;
        crate::palw_tb1::panel_material::checked_material_reply(original, actor, &case, descriptor, parent, candidate,self.qf1_material_response_due(original,actor,&case,candidate.header.daa_score)).map(|(_, marker)| marker)
    }

    pub fn qf1_material_reply_for_candidate(
        &self,
        original: Hash64,
        parent: Hash64,
        candidate: &crate::block::Block,
    ) -> Option<MaterialCaseAnswered> {
        let (actor, case, descriptor) = self.material_reply_case(original, parent, candidate)?;
        verify_material_reply(original, actor, &case, descriptor, parent, candidate,self.qf1_material_response_due(original,actor,&case,candidate.header.daa_score))
    }

    fn material_reply_case(&self, original: Hash64, parent: Hash64, candidate: &crate::block::Block) -> Option<(Hash64, PanelMaterialCase, Option<Hash64>)> {
        if self.last_point()?.block != parent {
            return None;
        }
        self.material_reply_terms(original, candidate)
    }

    fn material_reply_terms(&self, original: Hash64, block: &crate::block::Block) -> Option<(Hash64, PanelMaterialCase, Option<Hash64>)> {
        let actor = material_reply_actor(block)?;
        let route = self.kernel_route.as_ref()?;
        let case = route.aux_row(TABLE, &material_key(original, actor))?;
        let descriptor = route.aux.get(&(TABLE, public_key(WINNER_TRACE_DESCRIPTOR, original)))
            .map(|bytes| borsh::from_slice::<Hash64>(bytes)).transpose().ok()?;
        Some((actor, case, descriptor))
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
            .and_then(|descriptor| case.check_public_reply(original, actor, descriptor, payload)).is_some())
    }

    pub fn qf1_panel_mismatch_pending(&self, original: Hash64, relation: Qf1TerminalRelation) -> bool {
        self.kernel_route.as_ref().and_then(|route| route.aux.get(&(TABLE, mismatch_key(original, relation))))
            .is_some_and(|raw| !matches!(borsh::from_slice::<bool>(raw), Ok(false)))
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

    /// A matching local replay cannot clear a pending challenge or replace
    /// an already recorded vote. This never authorizes an economic effect.
    pub fn qf1_evaluation_reply_open(&self, original: Hash64) -> bool {
        let Some(draw) = self.qf1_panel_draw(original) else { return false };
        draw.original == original && draw.selected.len() == 1
            && self.qf1_original_receipt(original) == Some((draw.original_block, draw.deadline))
            && self.qf1_original_verification(original) == Some(Qf1OriginalVerification::AwaitingReplay)
            && self.qf1_court_outcome(original) == Some(Qf1CourtOutcome::Pending)
            && !self.qf1_has_valid_refutation(original)
            && !self.qf1_unresolved_post_final_duty(original)
            && self.qf1_expired_hold(original).is_none()
    }

    pub(super) fn qf1_material_obligation_open(&self, original: Hash64) -> bool {
        self.qf1_material_obligation_checked(original).unwrap_or(true)
    }

    // A boolean eligibility query may withhold permission on a failed
    // lookup. A release writer must retry the same edge, not journal a
    // deferral or skip a due release based on this node's free memory.
    pub(super) fn qf1_material_obligation_checked(&self, original: Hash64) -> Result<bool, PalwStateV2Error> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(false) };
        let Ok(status) = CourtStatus::read(route, original) else { return Ok(true) };
        if checked_first_refutation(route, original).is_err() { return Ok(true); }
        if !selected_v3::protected_route(route, original) {
            return Ok(self.qf1_court_holds_open(original, &status));
        }
        // Keep the original M rows and deadline for replay. Only the
        // signed and individually closed supply hold expires.
        Ok(status.pending != 0 || selected_v3::release_pending(self, route, original)?
            || [Qf1TerminalRelation::Stop, Qf1TerminalRelation::End, Qf1TerminalRelation::EarlyEos]
                .into_iter().any(|relation| self.qf1_panel_mismatch_pending(original, relation)))
    }

    /// Strong, positive release witness for operator-managed local journals.
    /// A missing Original, an unsettled award or a still queued sweep keeps all copies.
    pub fn qf1_archive_release(&self, claim: Hash64) -> Result<Option<(Hash64, Hash64)>, PalwStateV2Error> {
        self.qf1_archive_release_with_params(claim, None)
    }

    /// Both the finalized and selected reader must independently establish
    /// disposition at the original funding cut. No changes to the fast path.
    pub fn qf1_archive_release_with_params(
        &self, claim: Hash64, params: Option<&crate::config::params::Params>,
    ) -> Result<Option<(Hash64, Hash64)>, PalwStateV2Error> {
        let (Some(point), Some((original, _)), Some(clock), Some(award), Some(route)) = (
            self.last_point(), self.qf1_original_receipt(claim), self.qf1_deadlines(claim),
            self.moe3_award_receipt(claim), self.kernel_route.as_ref(),
        ) else { return Ok(None) };
        let Some(funding) = self.moe3_issued_funding(claim) else { return Ok(None) };
        let Some(subject) = self.qf1_final_attempt_owner_for_claim(claim, &funding.attempt)
            .map_err(|_| PalwStateV2Error::DeltaMismatch("invalid full-width Final owner"))? else { return Ok(None) };
        if self.fow1_public_final_receipt(&subject.as_bytes()).is_none_or(|r| r.claim != claim)
            || self.moe3_terminal_award(claim, &funding.attempt).as_ref() != Some(&award)
            || award.unallocated_cash != 0
            || self.moe3_due_service_debit().map_err(PalwStateV2Error::DeltaMismatch)?
                .is_some_and(|debit| debit.reference.claim == claim) { return Ok(None); }
        let due = [MATERIAL_DUE.as_slice(), &clock.material_until.to_be_bytes(), claim.as_byte_slice()].concat();
        if self.qf1_signed_local_registration(claim).is_none() || award.market_terminal.is_none()
            || self.qf1_court_outcome(claim) != Some(Qf1CourtOutcome::ReplayVerified)
            || point.daa_score <= clock.material_until.max(clock.liability_until).max(clock.hard_until)
            || route.aux.contains_key(&(TABLE, due)) || self.winner_material_retained(claim, point.daa_score)? {
            return Ok(None);
        }
        award.check_conservation().map_err(PalwStateV2Error::DeltaMismatch)?;
        if !award.bft_paid && award.bft != 0 {
            let Some(params) = params else { return Ok(None) };
            if !self.unassigned_bft_retained(params, claim, &award, &funding)? { return Ok(None); }
        }
        Ok(Some((original, award.block)))
    }

    /// Eligibility only for a separately fetched node cache. Miner, PANEL,
    /// signed supplier journals and model assets have their own obligations.
    pub fn gc2_trace_cache_release(&self, claim: Hash64) -> Result<Option<Hash64>, PalwStateV2Error> {
        if selected_v3::custody(self,claim)? { return Ok(None); }
        if self.fast_final_contract_exists(claim)
            .map_err(|_| PalwStateV2Error::DeltaMismatch("invalid fast cache ownership"))? {
            // New contracts have exactly one release authority. An absent public
            // window or an unresolved case cannot fall through to a legacy TTL.
            if let Some(failed)=self.minimal_failed_review(claim)
                .map_err(|_|PalwStateV2Error::DeltaMismatch("invalid finite failed Job release"))? {return Ok(Some(failed.original_block))}
            return self.fast_final_payload_release(claim)
                .map(|release| release.map(|receipt| receipt.original_block))
                .map_err(|_| PalwStateV2Error::DeltaMismatch("invalid fast payload release"));
        }
        let Some(point) = self.last_point() else { return Ok(None) };
        let Some(terms) = self.gc2_trace_retention(claim, point.daa_score)
            .map_err(|_| PalwStateV2Error::DeltaMismatch("invalid certified TRACE cache clock"))?
            else { return Ok(None) };
        if terms.certified_block.is_none() || terms.clock_holds
            || self.qf1_unresolved_post_final_duty_checked(claim)? || self.qf1_has_valid_refutation(claim)
            || self.gc2_panel_fault_holds(claim)? || self.claim_lot_pins_material(claim, point.daa_score)?
            || self.pending_trace_disclosure(claim, point.daa_score)? {
            return Ok(None);
        }
        Ok(self.qf1_original_receipt(claim).map(|(original, _)| original))
    }

    pub(super) fn winner_material_retained(&self, claim: Hash64, now: u64) -> Result<bool, PalwStateV2Error> {
        if selected_v3::custody(self,claim)? { return Ok(true); }
        if self.fast_final_contract_exists(claim)
            .map_err(|e|PalwStateV2Error::CarriageInconsistent(format!("fast material owner: {e}")))? {
            if self.minimal_failed_review(claim).map_err(|_|PalwStateV2Error::DeltaMismatch("invalid failed Job material owner"))?.is_some(){return Ok(false)}
            return self.fast_final_payload_release(claim).map(|r|r.is_none())
                .map_err(|e|PalwStateV2Error::CarriageInconsistent(format!("fast material release: {e}")));
        }
        if self.fast_final_payload_release(claim)
            .map_err(|_| PalwStateV2Error::DeltaMismatch("invalid fast payload release"))?.is_some() {
            return Ok(false);
        }
        let retention = self.gc2_trace_retention(claim, now)
            .map_err(|_| PalwStateV2Error::DeltaMismatch("invalid post-certification TRACE retention contract"))?;
        if retention.is_some_and(|r| r.clock_holds)
            || (retention.is_some() && self.qf1_unresolved_post_final_duty_checked(claim)?)
            || self.gc2_panel_fault_holds(claim)?
            || (retention.is_none() && self.qf1_material_obligation_checked(claim)?)
            || self.claim_lot_pins_material(claim, now)? {
            return Ok(true);
        }
        let Some(route) = self.kernel_route.as_ref() else { return Ok(false) };
        if self.pending_trace_disclosure(claim, now)? { return Ok(true); }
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

    fn pending_trace_disclosure(&self, claim: Hash64, now: u64) -> Result<bool, PalwStateV2Error> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(false) };
        let prefix = key(b'M', &claim.as_bytes());
        for (_, raw) in route.aux.range((TABLE, prefix.clone())..)
            .take_while(|((table, k), _)| *table == TABLE && k.starts_with(&prefix)) {
            if raw.len() == 80 { continue; }
            let case: PanelMaterialCase = borsh::from_slice(raw)
                .map_err(|_| PalwStateV2Error::DeltaMismatch("invalid retained material case"))?;
            if now <= case.deadline { return Ok(true); }
        }
        Ok(false)
    }

    /// Court eligibility for a new economic effect; settled blocks and payments
    /// keep their existing receipts if a later challenge succeeds.
    pub(super) fn qf1_unresolved_post_final_duty(&self, claim: Hash64) -> bool {
        self.qf1_unresolved_post_final_duty_checked(claim).unwrap_or(true)
    }

    pub(super) fn qf1_unresolved_post_final_duty_checked(&self, claim: Hash64) -> Result<bool, PalwStateV2Error> {
        Ok(self.qf1_material_obligation_checked(claim)? || self.qf1_split_open(claim)
            || self.qf1_opening_exhaustion(claim).is_some())
    }

    /// A Final entry is retained even if its Court later refutes the work.
    /// Only finalized protection windows free of unresolved or adverse
    /// Court outcomes can contribute to economic maturity.
    pub(super) fn qf1_g14_anchor_economically_valid(&self, claim: Hash64, daa: u64) -> bool {
        self.qf1_filing_end(claim).is_some_and(|end| daa >= end)
            && self.qf1_award_court_ready(claim, daa)
            && !self.qf1_unresolved_post_final_duty(claim)
    }

    /// Inspect at most read_budget G14 anchor rows, including rejected rows. This
    /// bounds the anchor iterator, not the cost of subordinate Court lookups.
    pub(super) fn qf1_economic_anchor_page(
        &self, after_blue: u64, daa: u64, cursor: EconomicAnchorCursor, read_budget: usize,
    ) -> Result<EconomicAnchorPage, &'static str> {
        self.qf1_filter_economic_anchor_page(after_blue, cursor, read_budget, |row| {
            row.eligible(self, after_blue, daa)
        })
    }

    /// Return the newest qualifying rows; reaching a read limit is distinct from
    /// exhausting the eligible history. The caller supplies the strict post-Court test.
    pub(super) fn qf1_select_economic_anchor_rows(
        &self, after_blue: u64, target: u64, read_budget: usize,
        mut accept: impl FnMut(&EconomicAnchorRow) -> Result<bool, &'static str>,
    ) -> Result<AnchorSelection, &'static str> {
        if target == 0 { return Err("invalid zero G14 maturity depth"); }
        let mut cursor = EconomicAnchorCursor::Newest;
        let mut remaining = read_budget;
        let mut selected = Vec::new();
        loop {
            if selected.len() as u64 == target { return Ok(AnchorSelection::Ready(selected)); }
            if cursor == EconomicAnchorCursor::Done { return Ok(AnchorSelection::Insufficient); }
            if remaining == 0 { return Ok(AnchorSelection::Incomplete); }
            let required = usize::try_from(target - selected.len() as u64).unwrap_or(usize::MAX);
            let page = self.qf1_filter_economic_anchor_page(after_blue, cursor, remaining.min(required), &mut accept)?;
            remaining -= page.read;
            selected.extend(page.eligible);
            cursor = page.next;
        }
    }

    pub(super) fn qf1_filter_economic_anchor_page(
        &self, after_blue: u64, cursor: EconomicAnchorCursor, read_budget: usize,
        mut accept: impl FnMut(&EconomicAnchorRow) -> Result<bool, &'static str>,
    ) -> Result<EconomicAnchorPage, &'static str> {
        use std::ops::Bound::{Excluded, Included};
        let mut page = EconomicAnchorPage { read: 0, next: cursor, eligible: Vec::new() };
        if read_budget == 0 || cursor == EconomicAnchorCursor::Done { return Ok(page); }
        let route = self.kernel_route.as_ref().ok_or("missing G14 maturity history")?;
        if cursor == EconomicAnchorCursor::Before(0) { return Err("invalid G14 history cursor"); }
        let upper = match cursor {
            EconomicAnchorCursor::Newest => Included((TABLE, g14_anchor_key(u64::MAX))),
            EconomicAnchorCursor::Before(n) => Excluded((TABLE, g14_anchor_key(n))),
            EconomicAnchorCursor::Done => unreachable!(),
        };
        let mut rows = route.aux.range((Included((TABLE, G14_ANCHOR.to_vec())), upper)).rev();
        while page.read < read_budget {
            let Some(((_, key), raw)) = rows.next() else {
                if matches!(page.next, EconomicAnchorCursor::Before(n) if n > 1) {
                    return Err("truncated G14 anchor history");
                }
                page.next = EconomicAnchorCursor::Done;
                break;
            };
            page.read += 1;
            let ordinal = u64::from_be_bytes(key[G14_ANCHOR.len()..].try_into().map_err(|_| "invalid selected G14 anchor ordinal")?);
            if matches!(page.next, EconomicAnchorCursor::Before(n) if ordinal.checked_add(1) != Some(n)) {
                return Err("noncontiguous G14 anchor history");
            }
            let row = EconomicAnchorRow::decode(ordinal, raw)?;
            if row.blue <= after_blue { page.next = EconomicAnchorCursor::Done; break; }
            page.next = EconomicAnchorCursor::Before(ordinal);
            if accept(&row)? { page.eligible.push(row); }
        }
        Ok(page)
    }

    /// Strict v5 release reader. A retained material prefix without its
    /// counter requires historical reconciliation; do not walk that prefix
    /// inside an otherwise bounded monetary candidate.
    pub(super) fn qf1_v5_release_court_ready(&self, claim: Hash64, daa: u64) -> Result<bool, &'static str> {
        let route = self.kernel_route.as_ref().ok_or("missing v5 Court state")?;
        let status = CourtStatus::read(route, claim)?;
        if checked_first_refutation(route, claim)?.is_some()
            || !self.fast_final_new_effects_checked(claim).map_err(|_| "invalid fast Court terminal")?
        {
            return Ok(false);
        }
        let rows = &route.aux;
        if self.qf1_deadlines(claim).is_none() || self.qf1_original_receipt(claim).is_none()
            || deferred_award_contract(route, claim).is_none() {
            return Err("missing or malformed v5 Court opening");
        }
        if let Some(raw) = rows.get(&(TABLE, public_key(FIRST_NOTICE, claim))) {
            let _: (Hash64, u64) = borsh::from_slice(raw).map_err(|_| "invalid v5 first notice")?;
        }
        if status.refuted || status.pending != 0
            || [OPENING_EXHAUSTED, EXPIRED_HOLD].into_iter().any(|tag| rows.contains_key(&(TABLE,public_key(tag,claim))))
        {
            return Ok(false);
        }
        if split_cases::counts(route,claim)?.1 != 0 { return Ok(false); }
        if let Some(raw) = rows.get(&(TABLE,public_key(MATERIAL_PENDING,claim))) {
            if borsh::from_slice::<u64>(raw).map_err(|_| "invalid v5 material count")? != 0 { return Ok(false); }
        } else {
            let prefix = key(b'M',claim.as_byte_slice());
            if rows.range((TABLE,prefix.clone())..).next().is_some_and(|((table,k),_)| *table==TABLE && k.starts_with(&prefix)) {
                return Err("v5 material history requires a bounded reconciliation before release");
            }
        }
        for relation in [Qf1TerminalRelation::Stop,Qf1TerminalRelation::End,Qf1TerminalRelation::EarlyEos] {
            if let Some(raw) = rows.get(&(TABLE,mismatch_key(claim,relation))) {
                if borsh::from_slice::<bool>(raw).map_err(|_| "invalid v5 mismatch status")? { return Ok(false); }
            }
        }
        Ok(self.qf1_g14_anchor_economically_valid(claim,daa))
    }

    /// A forfeiture can resolve a pending case but cannot replace the
    /// selected Final, including its optional legacy clock and close rows.
    pub(super) fn qf1_v5_frozen_rows(&self, claim:Hash64)->Result<[Vec<u8>;7],&'static str> {
        let subject=self.qf1_post_final_subject(claim).ok_or("missing parent Final subject")?;
        let rows=[public_key(CLOCKS,claim),public_key(SOURCE_CLOSE,claim),key(b'R',claim.as_byte_slice()),
            public_key(POST_FINAL_CONTRACT,claim),public_key(POST_FINAL_SUBJECT,claim),
            public_key(PUBLIC_FINAL,subject),public_key(DEFERRED_AWARD_CONTRACT,claim)];
        let route=self.kernel_route.as_ref().ok_or("missing parent Court state")?;
        if rows[2..].iter().any(|k| !route.aux.contains_key(&(TABLE,k.clone()))) {
            return Err("missing original Final contract row");
        }
        Ok(rows)
    }

    pub(super) fn qf1_same_v5_final_contract(&self, parent:&Self, claim:Hash64)->Result<bool,&'static str> {
        let p=parent.kernel_route.as_ref().ok_or("missing parent Court state")?;
        let c=self.kernel_route.as_ref().ok_or("missing candidate Court state")?;
        let frozen=parent.qf1_v5_frozen_rows(claim)?;
        // Only a new Final can narrow the notice clock. Once selected, both
        // the signed deadlines and EXEC close are immutable even when a
        // pending case resolves in this candidate. Legacy omissions must match.
        for k in frozen {
            let k=(TABLE,k);
            let original=p.aux.get(&k);
            if c.aux.get(&k)!=original { return Ok(false); }
        }
        Ok(true)
    }

    pub(super) fn qf1_same_v5_anchor(&self, expected: &EconomicAnchorRow) -> Result<bool, &'static str> {
        let route = self.kernel_route.as_ref().ok_or("missing anchor state")?;
        let Some(raw) = route.aux.get(&(TABLE,g14_anchor_key(expected.ordinal))) else { return Ok(false) };
        let actual = EconomicAnchorRow::decode(expected.ordinal,raw)?;
        if actual != *expected { return Ok(false); }
        self.qf1_check_anchor_owner(&actual)?;
        // A P2 Final retains the old ordinal for replay, but only its own
        // independent Gate C receipt may confer positive GC2 work.
        Ok(self.gc2_original_source(actual.claim).map_err(|_| "invalid G14 original contract")?.is_none())
    }

    fn qf1_check_anchor_owner(&self, row: &EconomicAnchorRow) -> Result<(), &'static str> {
        let route = self.kernel_route.as_ref().ok_or("missing anchor state")?;
        let finality = self.fow1_public_final_receipt(&row.subject.as_bytes()).ok_or("missing anchor Final")?;
        if route.aux_row::<u64>(TABLE, &public_key(G14_CLAIM_ANCHOR, row.claim)) != Some(row.ordinal)
            || self.qf1_post_final_subject(row.claim) != Some(row.subject)
            || deferred_award_contract(route, row.claim).is_none_or(|terms| terms.economic_depth == 0)
            || (finality.claim, finality.final_daa) != (row.claim, row.daa) {
            return Err("inconsistent selected G14 anchor ownership");
        }
        Ok(())
    }

    /// Contract-specific second clock. G14ACLM5 stores the post-increment
    /// position and G14ANCH5 its time, in the same delta as attempt and Work.
    /// Unlike the legacy ring these samples may be needed by old locked awards.
    pub(super) fn qf1_g14_final_position(&self, claim: Hash64) -> Result<EconomicAnchorRow, &'static str> {
        let route = self.kernel_route.as_ref().ok_or("missing G14 Final state")?;
        let ordinal = route.aux_row::<u64>(TABLE, &public_key(G14_CLAIM_ANCHOR, claim))
            .ok_or("missing selected G14 Final position")?;
        let raw = route.aux.get(&(TABLE, g14_anchor_key(ordinal))).ok_or("missing G14 Final sample")?;
        let row = EconomicAnchorRow::decode(ordinal, raw)?;
        if row.claim != claim || !self.qf1_same_v5_anchor(&row)? {
            return Err("wrong selected G14 Final owner or contract");
        }
        Ok(row)
    }

    // The ordered G14 rows are also the DAA history and post-tick baseline
    // for this contract. Keep the legacy ring independent for bond clocks.
    fn qf1_next_anchor(&self, claim: Hash64, point: PalwBlockContextV2) -> Result<u64, &'static str> {
        let route = self.kernel_route.as_ref().ok_or("missing G14 anchor state")?;
        if point.block == Hash64::default() || route.aux.contains_key(&(TABLE, public_key(G14_CLAIM_ANCHOR, claim))) {
            return Err("invalid or repeated G14 Final position");
        }
        let mut rows = route.aux.range((TABLE, G14_ANCHOR.to_vec())..=(TABLE, g14_anchor_key(u64::MAX)));
        let Some(((_, key), raw)) = rows.next_back() else { return Ok(1) };
        let ordinal = u64::from_be_bytes(key[G14_ANCHOR.len()..].try_into().map_err(|_| "malformed G14 ordinal")?);
        let previous = EconomicAnchorRow::decode(ordinal, raw)?;
        self.qf1_check_anchor_owner(&previous)?;
        if point.blue_score <= previous.blue || point.daa_score < previous.daa || point.block == previous.block {
            return Err("G14 Final does not advance selected history");
        }
        ordinal.checked_add(1).ok_or("G14 anchor count overflow")
    }

    /// Re-open the exact ordinal against the current branch before using a
    /// previously discovered match. A changed subject, block or Court result is ineligible.
    pub(super) fn qf1_recheck_economic_anchor(
        &self, expected: &EconomicAnchorRow, after_blue: u64, daa: u64,
    ) -> Result<bool, &'static str> {
        let Some(raw) = self.kernel_route.as_ref().and_then(|route| route.aux.get(&(TABLE, g14_anchor_key(expected.ordinal))))
            else { return Ok(false) };
        let actual = EconomicAnchorRow::decode(expected.ordinal, raw)?;
        Ok(actual == *expected && actual.eligible(self, after_blue, daa)?)
    }

    #[cfg(test)]
    pub(super) fn qf1_economic_anchor_depth(
        &self, after_blue: u64, daa: u64, target: u64,
    ) -> Result<u64, &'static str> {
        self.qf1_selected_anchor_depth(after_blue, daa, target, |_| true)
    }

    pub(super) fn qf1_selected_anchor_depth(
        &self, after_blue: u64, daa: u64, target: u64, mut selected: impl FnMut(&EconomicAnchorRow) -> bool,
    ) -> Result<u64, &'static str> {
        if target == 0 { return Err("invalid zero G14 maturity depth"); }
        let mut cursor = EconomicAnchorCursor::Newest;
        let mut count = 0;
        while count < target && cursor != EconomicAnchorCursor::Done {
            // Limit diagnostic allocation independently of the (u64) contract
            // depth. Page boundaries have no effect on the returned count.
            let budget = (target - count).min(32) as usize;
            let page = self.qf1_economic_anchor_page(after_blue, daa, cursor, budget)?;
            count += page.eligible.iter().filter(|row| selected(row)).count() as u64;
            cursor = page.next;
        }
        Ok(count)
    }

    pub(crate) fn qf1_deferred_award_window(&self, claim: Hash64) -> Option<(Hash64, u64)> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &public_key(DEFERRED_AWARD_WINDOW, claim))
    }

    /// Untaken right closed at its exclusive DAA. This never creates a consumption receipt.
    pub fn qf1_expired_award(&self, claim: Hash64) -> Option<(Hash64, u64, u64)> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &public_key(DEFERRED_AWARD_EXPIRED, claim))
    }

    pub fn qf1_has_deferred_award(&self, claim: Hash64) -> bool {
        if self.minimal_review_original_offer(claim).ok().flatten()
            .is_some_and(|o|o.offer.version==2&&o.offer.review.is_some()) { return false; }
        self.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, public_key(DEFERRED_AWARD_CONTRACT, claim))))
    }

    /// A network change cannot promote an earlier slot. The non-devnet path
    /// requires both an admitted post-Final contract and its signed assignment policy.
    pub fn permits_early_paid_final(
        &self, params: &crate::config::params::Params, claim: Hash64, close: Hash64,
    ) -> std::io::Result<bool> {
        if !self.qf1_has_post_final_contract(claim) { return Ok(false); }
        if params.is_paid_devnet() { return Ok(true); }
        let Some(policy) = params.palw_tb1_stage_capacity_policy().filter(|policy| policy.original_window)
            else { return Ok(false) };
        let Some(receipt) = self.tb1_exec_close_receipt(close) else { return Ok(false) };
        let Some(preparation) = receipt.preparation_for(close) else { return Ok(false) };
        Ok(self.tb1_common_prepared_epoch(preparation)?.is_some_and(|epoch| epoch.capacity_policy == Some(policy.id())))
    }

    pub fn qf1_has_post_final_contract(&self, claim: Hash64) -> bool {
        self.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, public_key(POST_FINAL_CONTRACT, claim))))
    }

    pub fn qf1_post_final_subject(&self, claim: Hash64) -> Option<Hash64> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &public_key(POST_FINAL_SUBJECT, claim))
    }

    /// Validate the v5 award window and the original role-specific holds.
    /// Legacy callers retain their original award predicate.
    pub(crate) fn qf1_deferred_award_ready(
        &self, claim: Hash64, subject: Hash64, daa: u64,
    ) -> Result<Option<DeferredAwardTerms>, &'static str> {
        if selected_v3::protected(self, claim) { return Err("GC2CRT03 requires its own publication and terminal release"); }
        if !self.fast_final_provisional_award_allowed(claim).map_err(|_| "invalid minimal review approval")? {
            return Err("provisional award requires paid Original and independent dual approval");
        }
        let Some(route) = self.kernel_route.as_ref() else { return Ok(None) };
        let Some(raw) = route.aux.get(&(TABLE, public_key(DEFERRED_AWARD_CONTRACT, claim))) else { return Ok(None) };
        let (policy_digest, last_award_daa, economic_depth) = borsh::from_slice(raw).map_err(|_| "invalid retained award terms")?;
        let award = DeferredAwardTerms { policy_digest, last_award_daa, economic_depth };
        let (terms, _): (PostFinalTerms, Hash64) =
            route.aux_row(TABLE, &public_key(POST_FINAL_CONTRACT, claim)).ok_or("missing deferred award Court terms")?;
        let receipt = self.fow1_public_final_receipt(&subject.as_bytes())
            .filter(|r| r.claim == claim && r.final_daa <= daa && self.qf1_post_final_subject(claim) == Some(subject))
            .ok_or("deferred award requires its own selected G14 Final")?;
        if award.last_award_at(terms, receipt.final_daa).is_none_or(|end| daa > end) {
            return Err("deferred award deadline elapsed");
        }
        let (policy, _) = self.qf1_signed_local_registration(claim).ok_or("missing signed deferred award registration")?;
        let hard = terms.latest_adjudication_daa(policy).ok_or("invalid deferred award adjudication horizon")?;
        if !self.post_final_lots_backed(claim, receipt.miner, receipt.actor, terms, hard) {
            return Err("deferred award requires both original responsibility lots");
        }
        if self.qf1_unresolved_post_final_duty(claim) {
            return Err("deferred award has unresolved Court obligations");
        }
        Ok(Some(award))
    }

    pub(crate) fn qf1_award_court_ready(&self, claim: Hash64, daa: u64) -> bool {
        if !self.fast_final_confirmation_allowed(claim).unwrap_or(false) { return false; }
        let Some(route) = self.kernel_route.as_ref() else { return false };
        let Some(raw) = route.aux.get(&(TABLE, public_key(POST_FINAL_CONTRACT, claim))) else {
            return self.qf1_court_outcome_at(claim, daa) == Some(Qf1CourtOutcome::ReplayVerified)
                && !self.qf1_terminal_blocks_award(claim);
        };
        let Ok((terms, _)) = borsh::from_slice::<(PostFinalTerms, Hash64)>(raw) else { return false };
        let Some(subject) = route.aux_row::<Hash64>(TABLE, &public_key(POST_FINAL_SUBJECT, claim)) else { return false };
        self.fow1_public_final_receipt(&subject.as_bytes()).is_some_and(|r| r.claim == claim && r.final_daa <= daa && r.final_daa <= terms.last_final_daa)
            && !self.qf1_split_open(claim) && !self.qf1_terminal_blocks_award(claim)
    }

    pub fn qf1_terminal_blocks_award(&self, original: Hash64) -> bool {
        if selected_v3::protected(self, original) { return true; }
        let Some(route) = self.kernel_route.as_ref() else { return false };
        let Ok(status) = CourtStatus::read(route, original) else { return true };
        status.refuted || route.aux.contains_key(&(TABLE, key(b'F', original.as_byte_slice())))
            || [OPENING_EXHAUSTED, EXPIRED_HOLD].into_iter().any(|tag| route.aux.contains_key(&(TABLE, public_key(tag, original))))
            || self.qf1_split_open(original) || self.qf1_court_holds_open(original, &status)
    }
}

/// After the signed slot, award and all material/liability references have
/// closed, keep the original request pointer for lookup and replay exclusion.
pub(super) fn compact_closed_material(
    builder: &mut TransitionBuilder<'_>, claim: Hash64, now: u64,
) -> Result<(), PalwStateV2Error> {
    if builder.state.fast_final_contract_exists(claim).map_err(|_|PalwStateV2Error::DeltaMismatch("invalid ms material ownership"))? {return Ok(());}
    // The owner checked winner_material_retained before releasing the deadline index.
    let prefix = key(b'M', &claim.as_bytes());
    let mut cursor = std::ops::Bound::Included((TABLE, prefix.clone()));
    while let Some(route) = &builder.state.kernel_route {
        let Some(((t, k), bytes)) = route.aux.range((cursor, std::ops::Bound::Unbounded)).next() else { break };
        if *t != TABLE || !k.starts_with(&prefix) { break; }
        cursor = std::ops::Bound::Excluded((TABLE, k.clone()));
        if k.len() != 129 || bytes.len() == 80 { continue; }
        let case: PanelMaterialCase = borsh::from_slice(bytes).map_err(|_| PalwStateV2Error::DeltaMismatch("corrupt material case"))?;
        let actor = Hash64::from_bytes(k[65..].try_into().expect("fixed material actor key"));
        if case.pending || now <= case.deadline || case.public_position(claim, actor).is_some() { continue; }
        let from_end = case.count.checked_sub(case.index).ok_or(PalwStateV2Error::DeltaMismatch("invalid material index"))?;
        let key = k.clone();
        builder.write_kernel_row_encoded_v1(TABLE, &key, Some(&(case.request, from_end, case.deadline)))?;
    }
    Ok(())
}

/// Only new admitted contracts carry this index. Historical claims continue
/// to derive their count from their original per-coordinate records.
fn update_pending_material(builder: &mut TransitionBuilder<'_>, claim: Hash64, opened: Option<usize>) -> Result<(), PalwStateV2Error> {
    let key = public_key(MATERIAL_PENDING, claim);
    let Some(bytes) = builder.state.kernel_route.as_ref().and_then(|route| route.aux.get(&(TABLE, key.clone()))) else { return Ok(()) };
    let invalid = PalwStateV2Error::DeltaMismatch("invalid pending material count");
    let count = borsh::from_slice::<u64>(bytes).map_err(|_| PalwStateV2Error::DeltaMismatch("malformed pending material count"))?;
    let next = match opened {
        Some(additional) => u64::try_from(additional).ok().and_then(|n| n.checked_add(1)).and_then(|n| count.checked_add(n)),
        None => count.checked_sub(1),
    }.ok_or(invalid)?;
    builder.write_kernel_row_encoded_v1(TABLE, &key, Some(&next))
}

fn release_adjudicated_service(builder: &mut TransitionBuilder<'_>, original: Hash64, clock: Deadlines) -> Result<(), PalwStateV2Error> {
    split_cases::expire(builder, original)?;
    if !builder.state.qf1_panel_material_pending(original) {
        let due = [HARD_DUE.as_slice(), &clock.hard_until.to_be_bytes(), original.as_byte_slice()].concat();
        builder.write_kernel_row(TABLE, due, None)?;
    }
    Ok(())
}

fn retry_elapsed_response(
    builder: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2, elapsed_key: &[u8],
    claim: Hash64, actor: Hash64, is_retry: bool,
) -> Result<(), PalwStateV2Error> {
    let retry_key = [REQUEST_RETRY.as_slice(), claim.as_byte_slice(), actor.as_byte_slice()].concat();
    let prior_retry = builder.state.qf1_material_retry_turn(claim, actor);
    if builder.state.qf1_periodic_court_stages(claim).map_err(PalwStateV2Error::DeltaMismatch)?.is_some()
        && let Some((original, through)) = builder.state.qf1_material_request_turn(claim, actor)
    {
        let scheduled = prior_retry.unwrap_or(original);
        if is_retry != prior_retry.is_some() || elapsed_key != [MATERIAL_TURN_DUE.as_slice(), &scheduled.to_be_bytes()].concat() {
            return Err(PalwStateV2Error::DeltaMismatch("Court retry differs from scheduled position"));
        }
        let next = if let (Some(case), Some(funding)) = (
            builder.state.qf1_pending_material_case_at(claim, actor, point.daa_score)
                .map_err(|_| PalwStateV2Error::DeltaMismatch("invalid pending Court response"))?,
            builder.state.qf1_current_supplier_reply_funding(claim),
        ) {
            supplier_turn::retry_after(point.daa_score, through, case.deadline, funding.attribution.inclusion_delay_daa,
                |first, last| builder.state.free_supplier_marker(claim, first, last))
        } else { None };
        if let Some(next) = next {
            let due = [MATERIAL_TURN_DUE.as_slice(), &next.to_be_bytes()].concat();
            builder.write_kernel_row_encoded_v1(TABLE, &due, Some(&((claim, actor), true)))?;
            builder.write_kernel_row_encoded_v1(TABLE, &retry_key, Some(&next))?;
        } else if prior_retry.is_some() {
            builder.write_kernel_row(TABLE, retry_key, None)?;
        }
    }
    Ok(())
}

pub(super) fn close_elapsed_winner_cases(builder: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2) -> Result<(), PalwStateV2Error> {
    // Consume each assigned DAA once, including skipped scores. Undo restores
    // the assignment and removes its observation on the same selected branch.
    let end = [MATERIAL_TURN_DUE.as_slice(), &point.daa_score.to_be_bytes()].concat();
    while let Some(route) = &builder.state.kernel_route {
        let Some(((_, key), value)) = route.aux.range((TABLE, MATERIAL_TURN_DUE.to_vec())..=(TABLE, end.clone())).next() else { break };
        let key = key.clone();
        let ((claim, actor), is_retry) = supplier_turn::due_booking(value)
            .map_err(|_| PalwStateV2Error::DeltaMismatch("malformed supplier turn assignment"))?;
        if !is_retry && key == end && builder.extras.qf1_empty_service_block == Some(point.block)
            && route.aux_row::<PanelMaterialCase>(TABLE, &material_key(claim, actor)).is_some_and(|case| case.pending && point.daa_score < case.deadline)
            && builder.state.qf1_material_request_turn(claim, actor).is_some_and(|(start, _)| start == point.daa_score) {
            let observation = [MATERIAL_EMPTY_BLOCK.as_slice(), claim.as_byte_slice(), actor.as_byte_slice()].concat();
            builder.write_kernel_row_encoded_v1(TABLE, &observation, Some(&(point.block, point.daa_score)))?;
            if let Some((block, values)) = builder.extras.qf1_service_input_values
                && block == point.block {
                let funding = builder.state.qf1_supplier_funding(claim)
                    .ok_or(PalwStateV2Error::DeltaMismatch("missing observed supplier funding"))?;
                let inputs = [MATERIAL_FUNDED_INPUTS.as_slice(), claim.as_byte_slice(), actor.as_byte_slice()].concat();
                builder.write_kernel_row_encoded_v1(TABLE, &inputs, Some(&(block, funding.inputs)))?;
                let key = [MATERIAL_FUNDED_BLOCK.as_slice(), claim.as_byte_slice(), actor.as_byte_slice()].concat();
                builder.write_kernel_row_encoded_v1(TABLE, &key, Some(&(block, values[0], values[1])))?;
                let case = builder.state.kernel_route.as_ref().and_then(|route|
                    route.aux_row::<PanelMaterialCase>(TABLE, &material_key(claim, actor)))
                    .ok_or(PalwStateV2Error::DeltaMismatch("missing assigned supplier request"))?;
                let shared_turn = builder.state.court_service_state_v1().is_some_and(|s|
                    s.book.remaining.get(&point.daa_score).is_some_and(|free| *free != s.book.budget));
                if !shared_turn && point.daa_score.checked_add(funding.attribution.inclusion_delay_daa).is_some_and(|last| last < case.deadline) {
                    let due = [SUPPLIER_DEFAULT_DUE.as_slice(), &case.deadline.to_be_bytes(), claim.as_byte_slice(), actor.as_byte_slice()].concat();
                    builder.write_kernel_row_encoded_v1(TABLE, &due, Some(&block))?;
                }
            }
        }
        // Run on the selected transition, including DAA jumps. Only the
        // original assigned point above can establish supplier attribution.
        // A reply in this same block cancels any newly reserved future retry.
        retry_elapsed_response(builder, point, &key, claim, actor, is_retry)?;
        builder.write_kernel_row(TABLE, key, None)?;
    }
    let end = [SUPPLIER_DEFAULT_DUE.as_slice(), &point.daa_score.to_be_bytes(), &[255u8;128]].concat();
    while let Some(route) = &builder.state.kernel_route {
        let Some(((_, key), value)) = route.aux.range((TABLE, SUPPLIER_DEFAULT_DUE.to_vec())..=(TABLE, end.clone())).next() else { break };
        let key = key.clone();
        let bad = || PalwStateV2Error::DeltaMismatch("malformed material default assessment");
        let raw: &[u8;144] = key.as_slice().try_into().map_err(|_| bad())?;
        let claim = Hash64::from_bytes(raw[16..80].try_into().map_err(|_| bad())?);
        let actor = Hash64::from_bytes(raw[80..].try_into().map_err(|_| bad())?);
        let deadline = u64::from_be_bytes(raw[8..16].try_into().map_err(|_| bad())?);
        let block: Hash64 = borsh::from_slice(value).map_err(|_| bad())?;
        let case = route.aux_row::<PanelMaterialCase>(TABLE, &material_key(claim, actor)).ok_or_else(bad)?;
        if case.deadline != deadline { return Err(bad()); }
        // A DAA-only empty turn is not an authenticated GC2CRT03 ms opportunity.
        if case.pending && !selected_v3::protected(&builder.state,claim)
            && super::court6h::supplier_assessment_open(builder,point,claim)?
            && builder.state.qf1_deadlines(claim).is_some_and(|clock| point.daa_score <= clock.hard_until) {
            let (request, accepted) = builder.state.qf1_material_request_at(claim, actor).ok_or_else(bad)?;
            let inputs = [MATERIAL_FUNDED_INPUTS.as_slice(), claim.as_byte_slice(), actor.as_byte_slice()].concat();
            let observed: Option<(Hash64, [crate::tx::TransactionOutpoint; 2])> = route.aux_row(TABLE, &inputs);
            if observed.is_none_or(|(id, pair)| id != block || pair[0] == pair[1]) || request != case.request || builder.state.qf1_material_turn_funding(claim, actor).is_none_or(|(id, _, _)| id != block) {
                return Err(bad());
            }
            super::bmr1::qf1::settle_supplier(builder, point, claim, actor, request, accepted, block)?;
            let receipt = [SUPPLIER_DEFAULT.as_slice(), claim.as_byte_slice(), actor.as_byte_slice()].concat();
            builder.write_kernel_row_encoded_v1(TABLE, &receipt, Some(&point.block))?;
        }
        builder.write_kernel_row(TABLE, key, None)?;
    }
    let until = [HARD_DUE.as_slice(), &point.daa_score.to_be_bytes()].concat();
    while let Some(route) = &builder.state.kernel_route {
        let Some(((_, k), _)) = route.aux.range((TABLE, HARD_DUE.to_vec())..(TABLE, until.clone())).next() else { break };
        let key = k.clone();
        let encoded: [u8;80] = key.as_slice().try_into().map_err(|_| PalwStateV2Error::DeltaMismatch("invalid hard deadline key"))?;
        let claim = Hash64::from_bytes(encoded[16..].try_into().expect("fixed claim key"));
        let hard = u64::from_be_bytes(encoded[8..16].try_into().expect("fixed deadline"));
        if builder.state.qf1_deadlines(claim).is_none_or(|clock| clock.hard_until != hard) {
            return Err(PalwStateV2Error::DeltaMismatch("winner hard deadline changed"));
        }
        split_cases::expire(builder, claim)?;
        let status = CourtStatus::read(builder.state.kernel_route.as_ref().ok_or(PalwStateV2Error::DeltaMismatch("missing Court route"))?, claim)
            .map_err(PalwStateV2Error::DeltaMismatch)?;
        let mut flags = u8::from(builder.state.qf1_panel_material_pending(claim));
        if builder.state.qf1_opening_exhaustion(claim).is_some() { flags |= 8; }
        if !status.refuted {
            if status.pending != 0 || [Qf1TerminalRelation::Stop, Qf1TerminalRelation::End, Qf1TerminalRelation::EarlyEos]
                .into_iter().any(|relation| builder.state.qf1_panel_mismatch_pending(claim, relation)) { flags |= 2; }
            if builder.state.qf1_panel_approval_block(claim).is_none() { flags |= 4; }
        }
        if flags != 0 {
            builder.write_kernel_row_encoded_v1(TABLE, &public_key(EXPIRED_HOLD, claim), Some(&(point.block, hard, flags)))?;
        }
        if !status.refuted && flags == 0 {
            builder.write_kernel_row_encoded_v1(TABLE, &public_key(HARD_CLOSED, claim), Some(&point.block))?;
        }
        builder.write_kernel_row(TABLE, key, None)?;
    }
    let until = [MATERIAL_DUE.as_slice(), &point.daa_score.to_be_bytes()].concat();
    let mut next_due = std::ops::Bound::Included((TABLE, MATERIAL_DUE.to_vec()));
    while let Some(route) = &builder.state.kernel_route {
        let Some(((_, k), _)) = route.aux.range((next_due, std::ops::Bound::Excluded((TABLE, until.clone())))).next() else { break };
        next_due = std::ops::Bound::Excluded((TABLE, k.clone()));
        let key = k.clone();
        let encoded: [u8;80] = key.as_slice().try_into().map_err(|_| PalwStateV2Error::DeltaMismatch("invalid material expiry key"))?;
        let claim = Hash64::from_bytes(encoded[16..].try_into().expect("fixed claim key"));
        let until = u64::from_be_bytes(encoded[8..16].try_into().expect("fixed deadline"));
        if builder.state.qf1_deadlines(claim).is_none_or(|clock| clock.material_until != until) {
            return Err(PalwStateV2Error::DeltaMismatch("winner material deadline changed"));
        }
        if builder.state.winner_material_retained(claim, point.daa_score)? { continue; }
        release_winner_material(builder, claim, point.daa_score)?;
        builder.write_kernel_row(TABLE, key, None)?;
    }
    Ok(())
}

pub(super) fn supplier_input_key(input: crate::tx::TransactionOutpoint) -> Vec<u8> {
    [SUPPLIER_INPUT_OWNER.as_slice(), input.transaction_id.as_byte_slice(), &input.index.to_be_bytes()].concat()
}

/// Release only the fee-input assignments of this expiring liability. The
/// contract and selected-turn observation remain available to historical reads.
pub(super) fn release_supplier_inputs(builder: &mut TransitionBuilder<'_>, claim: Hash64) -> Result<(), PalwStateV2Error> {
    let invalid = || PalwStateV2Error::DeltaMismatch("inconsistent supplier input release");
    let route = builder.state.kernel_route.as_ref().ok_or_else(invalid)?;
    let funding = if builder.state.fast_final_contract_exists(claim).map_err(|_| invalid())?
        && supplier_inputs::minimal_source(route, claim).map_err(|_| invalid())?
    {
        supplier_inputs::release_pair(&builder.state, claim).map_err(|_| invalid())?
    } else {
        // Historical supplier consent could be unfunded.
        let Some(funding) = builder.state.qf1_supplier_funding(claim) else { return Ok(()) };
        funding
    };
    let keys = funding.inputs.map(supplier_input_key);
    if keys[0] == keys[1] || keys.iter().any(|key| route.aux_row::<Hash64>(TABLE, key) != Some(claim)) {
        return Err(invalid());
    }
    for key in keys {
        builder.write_kernel_row(TABLE, key, None)?;
    }
    Ok(())
}

fn source_part_key(hash: Hash64, index: u64) -> Vec<u8> {
    [SOURCE_PART.as_slice(), hash.as_byte_slice(), &index.to_be_bytes()].concat()
}

pub(super) fn retain_source_body(b: &mut TransitionBuilder<'_>, hash: Hash64, bytes: &[u8]) -> Result<(), PalwStateV2Error> {
    let bad = PalwStateV2Error::DeltaMismatch("inconsistent retained Court source body");
    let meta = public_key(SOURCE_META, hash);
    let prior = b.state.source_body_metadata(hash).map_err(|_| bad.clone())?;
    let len = bytes.len() as u64;
    if len == 0 || prior.is_some_and(|(size, _)| size != len) { return Err(bad); }
    for (i, part) in bytes.chunks(SOURCE_PART_BYTES).enumerate() {
        let key = source_part_key(hash, i as u64);
        if prior.is_some() {
            if !b.state.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, key))).is_some_and(|v| v.as_slice() == part) {
                return Err(bad);
            }
        } else {
            b.write_kernel_row(TABLE, key, Some(part.to_vec()))?;
        }
    }
    let owners = prior.map_or(0, |(_, n)| n).checked_add(1).ok_or(bad)?;
    b.write_kernel_row_encoded_v1(TABLE, &meta, Some(&(len, owners)))
}

pub(super) fn release_source_body(b: &mut TransitionBuilder<'_>, hash: Hash64) -> Result<(), PalwStateV2Error> {
    let meta = public_key(SOURCE_META, hash);
    let Some((len, owners)) = b.state.source_body_metadata(hash)
        .map_err(|_| PalwStateV2Error::DeltaMismatch("invalid retained Court source metadata"))? else { return Ok(()) };
    if owners > 1 { return b.write_kernel_row_encoded_v1(TABLE, &meta, Some(&(len, owners - 1))); }
    for i in 0..len.div_ceil(SOURCE_PART_BYTES as u64) { b.write_kernel_row(TABLE, source_part_key(hash, i), None)?; }
    b.write_kernel_row(TABLE, meta, None)
}

/// A previously unavailable coordinate can be supplied before the original
/// hard cutoff. Only an authenticated opening of precisely that coordinate
/// resolves the receipt. The paid request and reference remain in history.
fn resolve_opening_exhaustion(builder: &mut TransitionBuilder<'_>, claim: Hash64, actor: Hash64, daa: u64) -> Result<(), PalwStateV2Error> {
    if let Some((case, waiting, lodged)) = builder.state.qf1_opening_exhaustion(claim)
        && actor == waiting && daa >= lodged && builder.state.qf1_case_window_open_at(claim,case.deadline,daa)
    {
        builder.write_kernel_row(TABLE, public_key(OPENING_EXHAUSTED, claim), None)?;
    }
    Ok(())
}

/// Drop the bulk payload after its funded retention horizon. The receipt,
/// obligation, verdict and financial rows remain available for later accounting.
/// Each fragment was charged before insertion. Erasures share the slot release delta.
pub(super) fn release_winner_material(builder: &mut TransitionBuilder<'_>, claim: Hash64, now: u64) -> Result<(), PalwStateV2Error> {
    if builder.state.minimal_failed_review(claim)
        .map_err(|_|PalwStateV2Error::DeltaMismatch("invalid failed Job release"))?.is_some(){return Ok(())}
    if builder.state.fast_final_payload_release(claim)
        .map_err(|_| PalwStateV2Error::DeltaMismatch("invalid fast payload release"))?.is_some() {
        return Ok(());
    }
    let Some(clock) = builder.state.qf1_deadlines(claim) else { return Ok(()) };
    if now <= clock.material_until || now <= clock.hard_until {
        return Err(PalwStateV2Error::DeltaMismatch("early winner material release"));
    }
    release_winner_material_payload(builder, claim, now)
}

/// Once the signed fast contract is retained, only its absolute due index
/// owns Court/payload expiry. DAA financial contracts keep their own rows.
pub(super) fn transfer_fast_expiry_ownership(builder: &mut TransitionBuilder<'_>, claim: Hash64) -> Result<(),PalwStateV2Error> {
    if let Some(clock)=builder.state.qf1_deadlines(claim) {
        for (prefix,until) in [(HARD_DUE,clock.hard_until),(MATERIAL_DUE,clock.material_until)] {
            builder.write_kernel_row(TABLE,[prefix.as_slice(),&until.to_be_bytes(),claim.as_byte_slice()].concat(),None)?;
        }
    }
    Ok(())
}

/// End this signed fast claim's heavy lease, preserving shared owners and compact
/// financial/BMR1 obligations. Remove original due keys to prevent a second release.
pub(super) fn release_fast_winner_material(
    builder: &mut TransitionBuilder<'_>, claim: Hash64, point: &PalwBlockContextV2,
) -> Result<(), PalwStateV2Error> {
    let released_block=if let Some(release)=builder.state.fast_final_payload_release(claim)
        .map_err(|_| PalwStateV2Error::DeltaMismatch("invalid fast release authority"))? {release.released_block}
        else {builder.state.minimal_failed_review(claim)
            .map_err(|_|PalwStateV2Error::DeltaMismatch("invalid failed Job release authority"))?
            .ok_or(PalwStateV2Error::DeltaMismatch("missing fast release authority"))?.closed.block};
    if released_block != point.block {
        return Err(PalwStateV2Error::DeltaMismatch("fast release belongs to another transition"));
    }
    if builder.state.qf1_unresolved_post_final_duty_checked(claim)? {
        return Err(PalwStateV2Error::DeltaMismatch("timely unresolved case still pins the required evidence"));
    }
    if let Some(clock) = builder.state.qf1_deadlines(claim) {
        for (prefix, until) in [(HARD_DUE, clock.hard_until), (MATERIAL_DUE, clock.material_until)] {
            let due = [prefix.as_slice(), &until.to_be_bytes(), claim.as_byte_slice()].concat();
            builder.write_kernel_row(TABLE, due, None)?;
        }
    }
    release_winner_material_payload(builder, claim, point.daa_score)
}

fn release_winner_material_payload(builder: &mut TransitionBuilder<'_>, claim: Hash64, now: u64) -> Result<(), PalwStateV2Error> {
    if let Some((origin, _)) = builder.state.qf1_original_receipt(claim) { release_source_body(builder, origin)?; }
    if let Some(close) = builder.state.qf1_source_close(claim) { release_source_body(builder, close)?; }
    split_cases::release(builder, claim, now)?;
    shared_parameters::release(builder, claim)?;
    for tag in [OPENING_PART, PARAMETER_PART, shared_openings::RECORD, shared_openings::NODE] {
        let prefix = public_key(tag, claim);
        loop {
            let next = builder.state.kernel_route.as_ref().and_then(|route| {
                let ((table, key), _) = route.aux.range((TABLE, prefix.clone())..).next()?;
                (*table == TABLE && key.starts_with(&prefix)).then(|| key.clone())
            });
            let Some(key) = next else { break };
            builder.write_kernel_row(TABLE, key, None)?;
        }
    }
    builder.write_kernel_row(TABLE, public_key(OPENING_BYTES, claim), None)
}

pub(super) fn fold_model_burns(
    builder: &mut TransitionBuilder<'_>, controls: &[crate::palw_model_pause_v1::carrier::FundedControl],
) -> Result<(), PalwStateV2Error> {
    for control in controls {
        let class = control.receipt.class();
        if builder.state.model_burn_receipt(class) != control.predecessor {
            return Err(PalwStateV2Error::DeltaMismatch("model burn predecessor changed during fee collection"));
        }
        if let Some(evidence) = &control.quorum_evidence {
            builder.write_kernel_row_encoded_v1(TABLE,
                &[BURN_RESUME_QUORUM, control.receipt.operation.as_byte_slice()].concat(), Some(evidence))?;
        }
        builder.write_kernel_row(TABLE, key(b'u', &class.as_bytes()), Some(borsh::to_vec(&control.receipt).expect("fixed burn receipt")))?;
    }
    Ok(())
}

fn commit_stage_allocation(builder: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2, assignment: Hash64,
    allocation: &stage_capacity::Allocation) -> Result<(), PalwStateV2Error> {
    let mismatch = PalwStateV2Error::DeltaMismatch("stale TB1 stage reservation");
    let reservation = &allocation.reservation;
    split_duties::verify_allocation(&builder.state, reservation).map_err(|_| mismatch.clone())?;
    if reservation.assignment != assignment || (reservation.accepted_blue, reservation.accepted_daa) != (point.blue_score, point.daa_score)
        || builder.state.tb1_stage_reservation(assignment).map_err(|_| mismatch.clone())?.is_some()
        || builder.state.tb1_open_stage_assignments().map_err(|_| mismatch.clone())? != allocation.prior
        || builder.state.dealer_blocks_tb1(reservation,point.daa_score,allocation.shared_supply)
            .map_err(|_| mismatch.clone())?
        || allocation.marker_step.is_some_and(|step| builder.state.tb1_close_overlaps_material_turn(reservation, step)) {
        return Err(mismatch);
    }
    if let Some(partition) = builder.extras.winner_tb1_mass_partition {
        let cap = builder.extras.winner_service_capacity.ok_or_else(|| mismatch.clone())?;
        let used = stage_capacity::future_mass_peak(&builder.state, point.blue_score, point.daa_score, Some(reservation))
            .map_err(|_| mismatch.clone())?;
        if !builder.state.tb1_mass_fits_winners(point.daa_score, cap, partition, used).map_err(|_| mismatch.clone())? {
            return Err(mismatch);
        }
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
            | Self::CommonConflict(_) | Self::DirectService(_) | Self::CommonRecovery(..) | Self::RoleIntent(_) | Self::CommonDutyKeys(_) | Self::ShortFreeze(_)
            | Self::MinimalOperatorRegistration(_) | Self::MinimalReview(_) | Self::FastCycleLease(_) | Self::FastJobOffer(_) | Self::FastCyclePacket(_) | Self::FastCyclePublication(_) | Self::FastExecClose(_)
            | Self::SelectedJoint(_) | Self::CommonJointReady(..) | Self::CommonRoleFreeze(_) | Self::SelectedRoleFreeze(_) | Self::CommonHandover(..)
            | Self::CommonReleaseConflict(_) | Self::CommonRoleAssignment(..) | Self::CohortAuthorization(_) => common,
            Self::ExecClose(receipt, roots, decisions) => winners && roots.is_some() && !decisions.is_empty()
                && state.tb1_common_preparation_assignment(receipt.preparation).is_some()
                && funding.is_some_and(|batch| batch.block == receipt.block
                    && batch.selected_parent == receipt.selected_parent && batch.all_slots_are_winners()),
            Self::ExecCertificate(receipt) => winners && state.tb1_winner_close_assignment(receipt.close).is_some(),
            Self::PanelClose(receipt, _) => winners && state.tb1_winner_close_assignment(receipt.exec_close).is_some(),
            Self::Original(original) => winners && original.public_final
                && original.panel_intake.as_ref().is_some_and(|intake| intake.winner_reservation.is_some_and(|(reference, _, _)|
                    reference.claim == original.original && reference.slot == intake.slot && reference.close == intake.close
                    && (state.tb1_winner_close_assignment(intake.close).is_some()
                        || (original.fast_final.is_some() && state.fast_exec_close(intake.close).is_ok_and(|r|r.is_some()))))),
            Self::PanelCertificate { receipt, draws } => winners
                && state.tb1_panel_close(receipt.close).is_some_and(|panel| state.tb1_winner_close_assignment(panel.exec_close).is_some())
                && draws.iter().all(|draw| draw.certificate == receipt.certificate && draw.selected.len() == 1 && winner(draw.original)),
            Self::PanelApproval(approval) => winners && winner(approval.original()),
            Self::PanelMismatch(notice) => winners && winner(notice.original),
            Self::SplitFiling(update) => winners && winner(update.manifest.claim),
            Self::ParameterPiece(piece) => winners && winner(piece.original),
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
    let minimal_startup=match &update {
        Qf1TerminalUpdate::MaterialOpened(open)=>builder.state.minimal_supply_accepts_open(open).map_err(|_|mismatch("invalid startup supply proof"))?,
        _=>false,
    };
    let fast_court_target = match &update {
        Qf1TerminalUpdate::PanelMismatch(notice) => Some((notice.original, true)),
        Qf1TerminalUpdate::MaterialOpened(open) => Some((open.original, true)),
        Qf1TerminalUpdate::MaterialAnswered(answer) => Some((answer.original, false)),
        Qf1TerminalUpdate::ParameterPiece(piece) => Some((piece.original, false)),
        Qf1TerminalUpdate::SplitFiling(update) => Some((update.manifest.claim, update.index == 0)),
        Qf1TerminalUpdate::OpenCertified { ruling, .. } | Qf1TerminalUpdate::Open(ruling) => Some((ruling.original, true)),
        Qf1TerminalUpdate::Verdict { marker, .. } => builder.state.kernel_route.as_ref()
            .and_then(|r| r.aux_row::<Qf1TerminalRuling>(TABLE, &key(b'V', marker)))
            .map(|ruling| (ruling.original, false)),
        _ => None,
    };
    if let Some((claim, first_notice)) = fast_court_target.filter(|_|!minimal_startup) {
        selected_v3::check_outer_bound(builder,point,claim,first_notice)?;
        super::court6h::check_court_update(builder, point, claim, first_notice)?;
    }
    let model_update = builder.extras.private_common_admission
        && builder.extras.current_protocol_cut.is_some_and(|cut| point.daa_score >= cut)
        && match &update {
            Qf1TerminalUpdate::CommonAuthority { .. } | Qf1TerminalUpdate::CommonOpening(..)
            | Qf1TerminalUpdate::CommonDecision(_) | Qf1TerminalUpdate::CommonConflict(_) => true,
            Qf1TerminalUpdate::ModelEvidence(_) | Qf1TerminalUpdate::ModelRotation(_) | Qf1TerminalUpdate::Moe3ServicePlan(_) => builder.extras.model_review_limit_daa.is_some(),
            _ => false,
        };
    if !builder.extras.private_moe2_registration && !model_update
        && !update.eligible_on_testnet(&builder.state, builder.extras.testnet_common_tb1, builder.extras.testnet_winner_contracts, builder.extras.private_moe2_exec_close.as_ref())
    {
        return Err(mismatch("QF1 terminal update outside its active profile"));
    }
    if let Qf1TerminalUpdate::PanelApproval(reply) = &update {
        if (builder.state.qf1_deadlines(reply.original()).is_some() && !builder.state.qf1_hard_open_at(reply.original(),point.daa_score))
            || (builder.state.qf1_deadlines(reply.original()).is_some() && builder.state.qf1_court_status(reply.original()).refuted) {
            return Err(mismatch("G14 reply outside active winner contract"));
        }
    }
    let transport_claim = match &update {
        Qf1TerminalUpdate::SplitFiling(part) => Some(part.manifest.claim),
        Qf1TerminalUpdate::ParameterPiece(part) => Some(part.original),
        Qf1TerminalUpdate::MaterialOpened(open) => Some(open.original),
        Qf1TerminalUpdate::MaterialAnswered(answer) => Some(answer.original),
        Qf1TerminalUpdate::PanelMismatch(notice) => Some(notice.original),
        Qf1TerminalUpdate::OpenCertified { ruling, .. } | Qf1TerminalUpdate::Open(ruling) => Some(ruling.original),
        Qf1TerminalUpdate::Verdict {..}=>fast_court_target.map(|(claim,_)|claim),
        _ => None,
    };
    if let Some(claim)=transport_claim {
        if !super::court6h::reserve_court_turn(builder,point,claim)?
            && (!builder.state.qf1_marker_turn_at(claim,point.daa_score)
                || builder.state.court_marker_held_by_other(claim,point.daa_score)){
            return Err(mismatch("Court transport is outside its reserved marker turn"));
        }
    }
    let notice = match &update {
        Qf1TerminalUpdate::MaterialOpened(open) if !minimal_startup => Some(open.original),
        Qf1TerminalUpdate::SplitFiling(part) if part.index==0 && builder.state.fast_final_contract_exists(part.manifest.claim).unwrap_or(true) => Some(part.manifest.claim),
        Qf1TerminalUpdate::PanelMismatch(notice) => Some(notice.original),
        Qf1TerminalUpdate::OpenCertified { ruling, .. } | Qf1TerminalUpdate::Open(ruling) => Some(ruling.original),
        _ => None,
    };
    if let Some(original) = notice.filter(|claim| builder.state.qf1_deadlines(*claim).is_some()) {
        if builder.state.qf1_court_status(original).refuted {
            return Err(mismatch("winner Court has already adjudicated this Original"));
        }
        if !builder.state.qf1_filing_open_at(original,point.daa_score) {
            return Err(mismatch("QF1 filing outside accepted notice or adjudication window"));
        }
        if builder.state.qf1_first_notice(original).is_none() {
            builder.write_kernel_row_encoded_v1(TABLE, &public_key(FIRST_NOTICE, original), Some(&(point.block, point.daa_score)))?;
        }
    }
    let (ruling, resolves, relation, filing) = match update {
        Qf1TerminalUpdate::SplitFiling(part) => {
            if selected_v3::protected(&builder.state, part.manifest.claim) {
                return Err(mismatch("legacy per-part charges cannot fund a GC2CRT03 reservation"));
            }
            let Some((ruling, filing)) = split_cases::fold(builder, selected_parent, point, *part)? else { return Ok(()) };
            (ruling, false, Some(Qf1TerminalRelation::TirLane), Some(filing))
        }
        Qf1TerminalUpdate::ModelEvidence(evidence) if builder.extras.model_review_limit_daa.is_some() => {
            return super::common_admission::apply_model_evidence(builder, point, evidence);
        }
        Qf1TerminalUpdate::ModelRotation(rotation) if builder.extras.model_review_limit_daa.is_some() => {
            if builder.state.mad2_admission_authority() != Some(rotation.previous) {
                return Err(mismatch("MAD2 outgoing generation changed"));
            }
            super::bmr1::model_service::bind(builder, point, &rotation.roster)?;
            builder.write_kernel_row_encoded_v1(TABLE, &[super::common_admission::DECISION_WITNESS, point.block.as_byte_slice()].concat(),
                Some(&rotation.proof))?;
            return builder.write_kernel_row_encoded_v1(TABLE, MAD2_AUTHORITY_KEY, Some(&rotation.roster.authority));
        }
        Qf1TerminalUpdate::Moe3ServicePlan(authorization) if builder.extras.private_common_admission => {
            use crate::palw_tb1::mad2_admission::service::PERIOD_DAA;
            let authority = authorization.authority.block;
            let plan = authorization.plan;
            if selected_parent != Some(plan.parent) || point.daa_score / PERIOD_DAA + 1 != plan.period
                || builder.state.mad2_admission_authority().map(|a| a.block) != Some(authority)
                || builder.state.read_service_plan(plan.period)?.is_some()
            { return Err(mismatch("MOE3 service plan changed")); }
            if builder.extras.model_review_limit_daa.is_some() {
                builder.write_kernel_row_encoded_v1(TABLE,
                    &[super::common_admission::DECISION_WITNESS, point.block.as_byte_slice()].concat(), Some(&authorization.witness))?;
            }
            return builder.write_kernel_row_encoded_v1(TABLE, &super::moe3_award::row(b'f', &plan.period.to_be_bytes()), Some(&(authority, plan)));
        }
        Qf1TerminalUpdate::CommonOpening(p, opening) if builder.extras.private_common_admission => {
            super::common_admission::check_fold_addition(builder, p.model, point.daa_score)?;
            if let Some(window) = builder.extras.model_evidence_window_daa {
                let end = p.deadline_exclusive.checked_add(window).ok_or(mismatch("invalid MAD2 evidence deadline"))?;
                builder.write_kernel_row_encoded_v1(TABLE, &[super::common_admission::EVIDENCE_END, point.block.as_byte_slice()].concat(), Some(&end))?;
            }
            if opening.registered_hex64() {
                builder.write_kernel_row_encoded_v1(TABLE, &[super::common_admission::REGISTERED_HEX64_OPENING, p.model.as_byte_slice()].concat(), Some(&point.block))?;
            }
            super::common_admission::record_opening(builder, point, &p)?;
            use crate::palw_tb1::mad2_admission::registration::RegistrationOpening;
            let work = match opening {
                RegistrationOpening::HfProposal { disclosure, window, work } => {
                    super::common_admission::stage_hf(builder, point, &p, window, disclosure)?;
                    work
                }
                RegistrationOpening::CanonicalWork(verified) => Some(verified),
                RegistrationOpening::NewRegistration if builder.extras.bondless_model_registration => {
                    return Err(mismatch("expected pinned HF disclosure"));
                }
                _ => None,
            };
            if let Some(verified) = work {
                super::canonical_ccu::record_opening(builder, point, &p, &verified)?;
            }
            return Ok(());
        }
        Qf1TerminalUpdate::CommonConflict(vote) if builder.extras.current_protocol_cut.is_some_and(|cut| point.daa_score >= cut) => {
            if point.daa_score >= vote.proposal.deadline_exclusive { return Err(mismatch("expired ordinary MAD2 ballot")); }
            if builder.extras.model_review_limit_daa.is_some() {
                let authority = builder.state.frozen_admission_authority(vote.anchor).ok_or(mismatch("missing frozen MAD2 authority"))?;
                let witness = crate::palw_tb1::mad2_quorum::Witness::decode(vote.witness()).ok_or(mismatch("missing verified MAD2 rows"))?;
                for slot in witness.slots() {
                    super::bmr1::model_service::record_response(builder, authority.block, slot, point.daa_score)?;
                }
                builder.write_kernel_row(TABLE, [super::common_admission::DECISION_WITNESS, point.block.as_byte_slice()].concat(),
                    Some(borsh::to_vec(vote.witness()).expect("verified admission witness")))?;
            }
            return super::common_admission::record_conflict(builder, point, &vote);
        }
        Qf1TerminalUpdate::CommonDecision(vote) if builder.extras.private_common_admission => {
            if vote.yes {
                super::common_admission::check_fold_addition(builder, vote.proposal.model, point.daa_score)?;
            }
            if builder.extras.model_review_limit_daa.is_some() {
                let authority = builder.state.frozen_admission_authority(vote.anchor).ok_or(mismatch("missing frozen MAD2 authority"))?;
                let witness = crate::palw_tb1::mad2_quorum::Witness::decode(vote.witness()).ok_or(mismatch("missing verified MAD2 rows"))?;
                for slot in witness.slots() {
                    super::bmr1::model_service::record_response(builder, authority.block, slot, point.daa_score)?;
                }
                builder.write_kernel_row(TABLE, [super::common_admission::DECISION_WITNESS, point.block.as_byte_slice()].concat(),
                    Some(borsh::to_vec(vote.witness()).expect("verified admission witness")))?;
            }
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
        Qf1TerminalUpdate::CommonAuthority { receipt, funded, genesis_models } if builder.extras.private_common_admission && receipt.block == point.block => {
            if builder.state.mad2_admission_authority().is_some() { return Ok(()); }
            super::palw_kernel_route_fold_v1::ensure_route_header(builder, point)?;
            if funded.is_some() != builder.extras.model_review_limit_daa.is_some() {
                return Err(mismatch("MAD2 enrollment outside its service profile"));
            }
            super::mad2_first::record(builder, point, funded.as_ref())?;
            if let Some(roster) = funded {
                if roster.authority != receipt { return Err(mismatch("MAD2 service consent differs from roster")); }
                super::bmr1::model_service::bind(builder, point, &roster)?;
            }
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
            if builder.state.mad2_first_boundary().map_err(|_| mismatch("malformed MAD2 boundary"))?.is_some() {
                return Err(mismatch("MAD2 first enrollment requires all funded owner consents"));
            }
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
            if builder.extras.paid_devnet_rules != super::PaidDevnetTransitionRulesV1::Disabled {
                if builder.state.tb1_common_preparation_assignment(close.preparation).is_none()
                    || builder.state.tb1_prepared_mining_pair(close.preparation, close.selected_parent)
                        .map_err(|_| mismatch("invalid TB1 EXEC close common preparation"))?.is_none()
                {
                    return Err(mismatch("TB1 EXEC close has no common preparation"));
                }
            } else if !route.aux.contains_key(&(TABLE, key(b'P', &close.preparation.as_bytes()))) {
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
        Qf1TerminalUpdate::DirectService(verified) => return direct::bind(builder,point,selected_parent,*verified),
        Qf1TerminalUpdate::CommonRecovery(receipt, allocation, authorization) => {
            if direct::claimed(&builder.state) {
                return Err(mismatch("direct service consumed generation one"));
            }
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
        Qf1TerminalUpdate::MinimalOperatorRegistration(verified) => {
            return super::minimal_operator::bind(builder, point, &verified);
        }
        Qf1TerminalUpdate::MinimalReview(verified) => {
            return super::minimal_review::bind(builder, point, &verified);
        }
        Qf1TerminalUpdate::FastCycleLease(verified) => {
            return super::fast_cycle::bind(builder, point, &verified);
        }
        Qf1TerminalUpdate::FastJobOffer(verified) => {
            return super::fast_jobs::bind(builder, point, &verified);
        }
        Qf1TerminalUpdate::FastCyclePacket(verified) => {
            return super::fast_vss::bind_packet(builder, point, &verified);
        }
        Qf1TerminalUpdate::FastCyclePublication(verified) => {
            return super::fast_vss::bind_publication(builder, point, &verified);
        }
        Qf1TerminalUpdate::FastExecClose(verified) => {
            return super::fast_jobs::execution::bind(builder, point, &verified);
        }
        Qf1TerminalUpdate::RoleIntent(verified) => {
            let (round, rows) = verified.take(&builder.state, selected_parent, point.block, point.blue_score, point.daa_score)
                .map_err(|_| mismatch("stale TB1 consent"))?;
            return builder.write_kernel_row_encoded_v1(TABLE, &public_key(role_intent::ROSTER, round), Some(&rows));
        }
        Qf1TerminalUpdate::CommonDutyKeys(verified) => {
            let binding = verified.binding();
            binding.check_selection(&builder.state, binding.network, point.daa_score).map_err(mismatch)?;
            let event = verified.event_binding();
            if !event && builder.state.tb1_has_event_consent(binding.assignment).map_err(|_| mismatch("invalid prior event consent"))? {
                return Err(mismatch("successor already enrolled in event timing"));
            }
            if let Some(id) = verified.split_terms_id() {
                let terms = if let Some(proposal) = verified.proposal() {
                    builder.state.tb1_check_proposal_enrollment(binding.assignment, proposal, id)
                        .map_err(|_| mismatch("prior binding differs from default successor proposal"))?;
                    crate::palw_tb1::split_contract::selected_terms_with_proposal(&builder.state, binding.assignment, Some(proposal))
                } else {
                    crate::palw_tb1::split_contract::selected_terms(&builder.state, binding.assignment)
                }.map_err(|_| mismatch("split consent is outside its selected generation"))?;
                let expected = if event {
                    builder.state.tb1_check_event_enrollment(binding.assignment,id).map_err(|_| mismatch("prior binding differs from event consent"))?;
                    crate::palw_tb1::split_contract::event_digest(&terms).map_err(|_| mismatch("ineligible event successor"))?
                } else { terms.digest };
                if expected != id || builder.state.tb1_cohort_authority(binding.assignment).map_err(|_| mismatch("invalid authority"))?.is_some()
                    || builder.state.tb1_stage_reservation(binding.assignment).map_err(|_| mismatch("invalid reservation"))?.is_some() {
                    return Err(mismatch("stale or retrospective TB1 split consent"));
                }
                if let Some(proposal) = verified.proposal() {
                    if builder.state.tb1_successor_proposal(binding.assignment).map_err(|_| mismatch("invalid successor proposal"))?.is_none() {
                        builder.write_kernel_row(TABLE, split_duties::schedule_key(binding.assignment),
                            Some(borsh::to_vec(proposal).map_err(|_| mismatch("invalid successor proposal encoding"))?))?;
                    }
                }
                builder.write_kernel_row_encoded_v1(TABLE, &split_duties::key(binding.assignment,binding.seat), Some(&id))?;
            }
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
        control @ (Qf1TerminalUpdate::CommonRoleFreeze(_) | Qf1TerminalUpdate::SelectedRoleFreeze(_)) => {
            let (freeze, pinned) = match control {
                Qf1TerminalUpdate::CommonRoleFreeze(f) => (f, false),
                Qf1TerminalUpdate::SelectedRoleFreeze(check) => (Box::new(check.take(point.blue_score,point.daa_score)
                    .map_err(|_| mismatch("ROLE freeze candidate changed"))?), true),
                _ => return Err(mismatch("invalid ROLE control")),
            };
            let recovery = crate::palw_tb1::common_role::RoleSource::selected(&builder.state).map_err(|_| mismatch("invalid recovery state"))?
                .ok_or(mismatch("ROLE freeze without predecessor"))?;
            let schedule = recovery.schedule();
            if point.block != freeze.block || selected_parent != Some(freeze.parent) || (!pinned && schedule.vss_and_freeze_blue[5] != point.blue_score)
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
                || builder.state.tb1_succession_claimed(verified.parent_authority)
                || builder.state.tb1_cohort_authority(verified.parent_assignment).map_err(|_| mismatch("invalid predecessor"))?
                    != Some(verified.parent_authority)
                || builder.state.tb1_cohort_successor(verified.parent_authority).map_err(|_| mismatch("invalid successor slot"))?.is_some()
                || builder.state.tb1_cohort_authority(verified.assignment).map_err(|_| mismatch("invalid TB1 cohort"))?.is_some() {
                return Err(mismatch("stale or duplicate TB1 cohort authorization"));
            }
            if verified.restart.is_some() != builder.state.tb1_generation_decision(verified.assignment)
                .map_err(|_| mismatch("invalid TB1 generation decision"))?.is_some_and(|decision| decision.restart_enabled()) {
                return Err(mismatch("TB1 authorization differs from restart contract"));
            }
            if let Some((key, record)) = verified.restart {
                if record.assignment != verified.assignment || record.authority != verified.id
                    || record.certified_block != point.block || record.certified_at != point.daa_score
                    || builder.state.tb1_restart_record(key).map_err(|_| mismatch("invalid TB1 restart row"))?.is_some() {
                    return Err(mismatch("stale or duplicate TB1 restart authorization"));
                }
                builder.write_kernel_row_encoded_v1(TABLE, &public_key(handover::restart::ledger::ROW, key), Some(&record))?;
            }
            builder.write_kernel_row_encoded_v1(TABLE, &public_key(COHORT_CERTIFICATE, verified.assignment), Some(&verified.certificate))?;
            builder.write_kernel_row_encoded_v1(TABLE, &public_key(handover::authorization::AUTHORITY, verified.assignment), Some(&verified.id))?;
            return builder.write_kernel_row_encoded_v1(TABLE, &public_key(handover::authorization::SUCCESSOR, verified.parent_authority),
                Some(&[verified.assignment, verified.id, point.block]));
        }
        Qf1TerminalUpdate::CommonHandover(receipt, allocation, permit) => {
            let origin = crate::palw_tb1::common_role::RoleSource::selected(&builder.state)
                .map_err(|_| mismatch("invalid current TB1 epoch"))?.ok_or(mismatch("absent TB1 epoch"))?;
            let round = receipt.round();
            if selected_parent != Some(receipt.parent) || receipt.block != point.block || origin.round() != receipt.source_round
                || origin.epoch_number().checked_add(1) != Some(receipt.epoch_number)
                || builder.state.tb1_common_handover(round).map_err(|_| mismatch("invalid handover state"))?.is_some()
            { return Err(mismatch("stale or duplicate ROLE handover")); }
            if permit.is_some() != builder.state.tb1_cohort_authority(origin.plan_id()).map_err(|_| mismatch("invalid TB1 predecessor"))?.is_some() {
                return Err(mismatch("missing or unexpected authenticated TB1 start permit"));
            }
            let start = permit.and_then(|p| p.row);
            if start.is_some() != builder.state.tb1_generation_decision(receipt.assignment)
                .map_err(|_| mismatch("invalid TB1 generation decision"))?.is_some_and(|decision| decision.restart_enabled()) {
                return Err(mismatch("TB1 start differs from restart contract"));
            }
            if let Some(row) = start {
                let (key, record, daa) = *row;
                if record.assignment != receipt.assignment || daa != point.daa_score
                    || builder.state.tb1_restart_record(key).map_err(|_| mismatch("invalid TB1 start slot"))? != Some(record)
                    || builder.state.tb1_cohort_authority(receipt.assignment).map_err(|_| mismatch("invalid TB1 authority"))? != Some(record.authority) {
                    return Err(mismatch("stale TB1 start permit"));
                }
                let used = record.consume(point.block, daa).map_err(|_| mismatch("TB1 start already consumed"))?;
                builder.write_kernel_row_encoded_v1(TABLE, &public_key(handover::restart::ledger::ROW, key), Some(&used))?;
            }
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
            // The receipt and the Court hold share the accepting block reference.
            // Keep this seat's lot and its assignment's evidence until adjudication.
            if builder.state.tb1_cohort_authority(verified.assignment).map_err(|_| mismatch("invalid TB1 cohort authority"))?.is_some() {
                super::bmr1::common_tb1::evidence_case(builder, point.daa_score, verified.assignment, verified.seat, verified.block, true)?;
                builder.state.tb1_common_court_lot(verified.assignment, verified.seat, verified.block)?
                    .ok_or(mismatch("missing disputed TB1 common service lot"))?;
                if builder.extras.bmr1_policy.is_some() {
                    super::bmr1::qf1::settle_release_conflict(builder, point, &verified)?;
                }
                let filing = [COMMON_CONFLICT_FILING, verified.assignment.as_byte_slice(), &[verified.seat]].concat();
                builder.write_kernel_row_encoded_v1(TABLE, &filing, Some(&(verified.transaction, verified.payload)))?;
            }
            let k = [b"TB1/common-release-conflict/v1/".as_slice(), verified.assignment.as_byte_slice(), &[verified.seat]].concat();
            return builder.write_kernel_row_encoded_v1(TABLE, &k, Some(&verified.block));
        }
        Qf1TerminalUpdate::Succession(change) => return change.apply(builder, selected_parent, point),
        Qf1TerminalUpdate::CommonRoleAssignment(assignment, decision) => {
            let freeze = builder.state.tb1_common_role_freeze(assignment.round).map_err(|_| mismatch("invalid ROLE freeze"))?
                .ok_or(mismatch("missing common ROLE freeze"))?;
            if point.block != assignment.block || selected_parent != Some(assignment.parent)
                || assignment.freeze != freeze.id() || point.daa_score >= freeze.terms.service_from_daa
                || builder.state.tb1_common_role_assignment(assignment.round).map_err(|_| mismatch("invalid ROLE assignment"))?.is_some()
                || assignment.seats.iter().enumerate().any(|(i,s)| assignment.seats[..i].contains(s)
                    || freeze.candidates.binary_search_by_key(&s.operator, |row| row.operator).ok().is_none_or(|idx| freeze.candidates[idx] != *s))
            { return Err(mismatch("invalid or duplicate common ROLE assignment")); }
            if let Some(row) = decision {
                if row.source != point.block || row.rules != freeze.terms.next_schedule
                    || builder.state.tb1_generation_decision(assignment.freeze).map_err(|_|mismatch("invalid generation row"))?.is_some() {
                    return Err(mismatch("TB1 decision outside the original ROLE result"));
                }
                builder.write_kernel_row_encoded_v1(TABLE, &public_key(handover::generation::ROW, assignment.freeze), Some(row.as_ref()))?;
            }
            if let Some(rows) = builder.state.tb1_role_intents(assignment.round).map_err(|_| mismatch("invalid TB1 roster"))? {
                let keys = role_intent::lock(&rows, &assignment.seats).map_err(|_| mismatch("missing selected TB1 consent"))?;
                builder.write_kernel_row_encoded_v1(TABLE, &public_key(role_intent::LOCK, assignment.freeze), Some(&keys))?;
            }
            let seats = assignment.seats.map(|s| (s.operator, s.bond));
            super::bmr1::common_tb1::bind(builder, point, assignment.freeze, &seats,
                freeze.terms.service_until_exclusive, freeze.terms.evidence_until_exclusive, freeze.terms.exposure_sompi)?;
            return builder.write_kernel_row_encoded_v1(TABLE, &public_key(COMMON_ROLE_ASSIGNMENT, assignment.round), Some(assignment.as_ref()));
        }
        control @ (Qf1TerminalUpdate::CommonJointReady(..) | Qf1TerminalUpdate::SelectedJoint(_)) => {
            let mut epoch = crate::palw_tb1::vss_public::successor_ready::CommonVssEpoch::from_state(&builder.state)
                .map_err(|_| mismatch("invalid common epoch"))?.ok_or(mismatch("missing common epoch keys"))?;
            let (ready,marker,selected) = match control {
                Qf1TerminalUpdate::CommonJointReady(r,m) => (r,m,false),
                Qf1TerminalUpdate::SelectedJoint(row) => {
                    let (r,m)=row.take(&mut epoch,point.blue_score,point.daa_score).map_err(|_|mismatch("selected Joint changed"))?;
                    (r,m,true)
                }
                _=>return Err(mismatch("invalid Joint update")),
            };
            if ready.block != point.block || selected_parent != Some(ready.parent) || !ready.matches_common(&epoch)
                || builder.state.tb1_common_joint_ready(epoch.assignment).map_err(|_| mismatch("invalid common Ready"))?.is_some()
            { return Err(mismatch("invalid or duplicate common joint Ready")); }
            let pair = crate::palw_tb1::qualification::QualifiedExecPanel::from_common_ready(&builder.state, &epoch, &ready)
                .map_err(|_| mismatch("invalid common mining qualification"))?;
            if pair.commitment() != marker.as_bytes()
                || (!selected && point.blue_score >= pair.exec().close_blue_score) || point.daa_score >= pair.exec().release_from_daa {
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
            if direct::claimed(&builder.state) {
                return Err(mismatch("direct service consumed generation one"));
            }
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
            original.check_reward_terms().map_err(mismatch)?;
            super::palw_kernel_route_fold_v1::ensure_route_header(builder, point)?;
            if builder.state.qf1_original_recorded(original.original) {
                builder.state.qf1_original_verification_at(original.original, point.daa_score)
                    .ok_or(mismatch("cannot reopen an unreadable QF1 Original"))?;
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
            if let Some(consent) = original.supplier {
                if builder.state.qf1_supplier_liability(original.original)
                    .is_none_or(|(_, bond, lot)| (bond, lot) != (consent.bond, consent.lot)) {
                    return Err(mismatch("Original material supplier lacks the consented funded lot"));
                }
                if let Some(funding) = original.supplier_funding {
                    for input in funding.inputs {
                        let key = supplier_input_key(input);
                        if builder.state.kernel_route.as_ref().is_some_and(|route| route.aux.contains_key(&(TABLE, key.clone()))) {
                            return Err(mismatch("response funding is already committed to another Original"));
                        }
                        builder.write_kernel_row_encoded_v1(TABLE, &key, Some(&original.original))?;
                    }
                    builder.write_kernel_row_encoded_v1(TABLE, &public_key(SUPPLIER_FUNDING, original.original), Some(&funding))?;
                }
                builder.write_kernel_row_encoded_v1(TABLE, &public_key(SUPPLIER_TERMS, original.original), Some(&consent))?;
                builder.write_kernel_row_encoded_v1(TABLE, &public_key(SUPPLIER_FEE_REMAINING, original.original),
                    Some(&consent.maximum_total_fee))?;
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
                if let Some(clock) = original.clocks {
                    if let Some(booked) = builder.state.registered_periodic_court_stages(deadline, reference.reservation).map_err(mismatch)? {
                        let expected = crate::palw_tb1::winner_capacity::PeriodicCourtStages::from_signed(
                            original.service_policy.ok_or(mismatch("missing signed service clock"))?,
                            original.local_evidence.ok_or(mismatch("missing signed opening limits"))?.0,
                            original.split_filing_policy.ok_or(mismatch("missing signed split limits"))?,
                            original.post_final.ok_or(mismatch("missing signed post-Final limits"))?,
                        ).map_err(mismatch)?;
                        if booked != expected { return Err(mismatch("Original stage placement differs from its signed registration")); }
                    }
                    if let Some(contract) = original.local_evidence {
                        if let Some(split) = original.split_filing_policy {
                            builder.write_kernel_row_encoded_v1(TABLE, &public_key(SPLIT_FILING_CONTRACT, original.original), Some(&split))?;
                        }
                        let signed = original.signed_local_registration.ok_or(mismatch("missing signed local registration"))?;
                        if let Some(terms) = original.post_final {
                            builder.write_kernel_row_encoded_v1(TABLE, &public_key(POST_FINAL_CONTRACT, original.original), Some(&(terms, signed.1)))?;
                            if let Some(award) = original.deferred_award {
                                builder.write_kernel_row_encoded_v1(TABLE, &public_key(DEFERRED_AWARD_CONTRACT, original.original),
                                    Some(&(award.policy_digest, award.last_award_daa, award.economic_depth)))?;
                                let prefix = minimal_expiry::initial_due_prefix(builder, point,
                                    original.gc2.as_ref().map(|input| &input.source),
                                    original.original, reference.reservation, award.last_award_daa)?;
                                update_deferred_award_window_scoped(builder, original.original, reference.reservation,
                                    award.last_award_daa, prefix)?;
                            }
                        }
                        builder.write_kernel_row_encoded_v1(TABLE, &public_key(LOCAL_SIGNED_REGISTRATION, original.original), Some(&signed))?;
                        builder.write_kernel_row_encoded_v1(TABLE, &public_key(LOCAL_EVIDENCE_CONTRACT, original.original), Some(&contract))?;
                    }
                    let bodies = original.source_bodies.as_ref().ok_or(mismatch("missing funded Court sources"))?;
                    if bodies[0].0 != point.block || bodies[1].0 != reference.close { return Err(mismatch("incorrect retained Court sources")); }
                    for (hash, bytes) in bodies.iter() {
                        if bytes.len() as u64 > clock.source_body_bytes { return Err(mismatch("Court source exceeds reservation")); }
                        retain_source_body(builder, *hash, bytes)?;
                    }
                    if !builder.state.qf1_bmr1_requires_consent(original.original) {
                        return Err(mismatch("winner has no funded miner responsibility through adjudication"));
                    }
                    if clock.accepted != point.daa_score || clock.hard_until >= original.deadline
                        || clock.material_until.max(clock.liability_until) > deadline {
                        return Err(mismatch("winner Court horizons exceed the selected funding contract"));
                    }
                    let policy = original.service_policy.ok_or(mismatch("missing signed winner service terms"))?;
                    if policy.deadlines(point.daa_score, original.deadline, deadline) != Some(clock) {
                        return Err(mismatch("winner service budget differs from the admitted deadlines"));
                    }
                    // Replay and adaptive acquisition can interleave. The admission
                    // budget covers replay once over the complete acquisition graph.
                    let tail = [policy.filing, policy.adjudication, policy.inclusion]
                        .into_iter().try_fold(0u64, u64::checked_add).ok_or(mismatch("winner response tail overflow"))?;
                    let rate = match original.fast_court {
                        Some(policy) => Some(policy.per_turn),
                        None => builder.state.registered_winner_service_rate(deadline, reference.reservation).map_err(mismatch)?,
                    };
                    if let Some(rate) = rate {
                        builder.write_kernel_row_encoded_v1(TABLE, &public_key(CLAIM_SERVICE_RATE, original.original), Some(&rate))?;
                    }
                    if original.fast_court.is_some() || builder.state.has_winner_service_window(deadline, reference.reservation) {
                        // Only the unallocated part of the signed horizon may move a batch.
                        let slack = policy.unallocated_service_daa().ok_or(mismatch("winner service exceeds signed horizon"))?;
                        builder.write_kernel_row_encoded_v1(TABLE, &public_key(COVERED_MATERIAL_SERVICE, original.original),
                            Some(&(policy.daa_per_service_unit, tail, slack)))?;
                    } else {
                        builder.write_kernel_row_encoded_v1(TABLE, &public_key(MATERIAL_SERVICE, original.original),
                            Some(&(policy.daa_per_service_unit, tail)))?;
                    }
                    // New Jobs already own the exact finite service/stock book.
                    // court6h::retain_contract transfers that book once to this
                    // Claim below; allocating old P2 stock here would double it.
                    if original.fast_court.is_none() {
                        super::palw_court_capacity_fold_v1::assign_winner_stock(
                            builder, point.daa_score, original.class, deadline, reference.reservation, original.original, clock.hard_until,
                        )?;
                    }
                    let due = [HARD_DUE.as_slice(), &clock.hard_until.to_be_bytes(), original.original.as_byte_slice()].concat();
                    builder.write_kernel_row_encoded_v1(TABLE, &due, Some(&true))?;
                    builder.write_kernel_row_encoded_v1(TABLE, &public_key(MATERIAL_PENDING, original.original), Some(&0u64))?;
                    let retain = [MATERIAL_DUE.as_slice(), &clock.material_until.to_be_bytes(), original.original.as_byte_slice()].concat();
                    builder.write_kernel_row_encoded_v1(TABLE, &retain, Some(&true))?;
                    builder.write_kernel_row_encoded_v1(TABLE, &public_key(SOURCE_CLOSE, original.original), Some(&reference.close))?;
                    builder.write_kernel_row_encoded_v1(TABLE, &public_key(CLOCKS, original.original), Some(&clock))?;
                    if let Some(route) = builder.state.kernel_route.as_ref() {
                        super::palw_court_capacity_fold_v1::validate_service_vector_snapshot(route).map_err(mismatch)?;
                    }
                } else {
                    super::palw_court_capacity_fold_v1::assign_winner_court_bucket(builder, deadline, reference.reservation, original.original)?;
                }
                builder.write_kernel_row_encoded_v1(TABLE, &public_key(WINNER_TRACE_DESCRIPTOR, original.original), Some(&descriptor))?;
            }
            if let Some(input) = original.panel_intake
                && let Some(mut intake_key) = builder.state.qf1_panel_intake_prefix(input.close)
            {
                if builder.state.qf1_panel_slot_admitted(input.close, input.slot) {
                    return Err(mismatch("QF1 PANEL slot already has an Original"));
                }
                if input.winner_reservation.is_some()
                    || ((original.public_final || original.evaluation_g14)
                        && builder.extras.current_protocol_cut.is_some_and(|cut| point.daa_score >= cut))
                {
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
            builder.write_kernel_row(TABLE, key(b'R', &original.original.as_bytes()), Some(receipt))?;
            if let Some(gc2) = &original.gc2 {
                super::gc2_original_receipt::retain_source(builder, point, gc2)?;
            }
            if let Some(terms) = original.fast_final {
                let registration = original.signed_local_registration
                    .ok_or(mismatch("fast Original requires signed local Court terms"))?.1;
                super::court6h::retain_contract(builder, point, original.original, registration, terms,
                    original.fast_court.ok_or(mismatch("missing adopted FastCourt policy"))?)?;
                super::natural_target::record_winner(builder, point, original.original)?;
            }
            return Ok(());
        }
        Qf1TerminalUpdate::SuccessFinal(finality) if finality.point == *point && selected_parent == Some(finality.parent) => {
            let _operation = crate::pq_accounts::auth_limits::rechecks::operation();
            let subject = &finality.subject;
            let claim = subject.source.claim;
            let public = builder.state.fow1_public_original(claim).is_some();
            // Only public_final intake can write a winner trace. A missing
            // marker on that contract or an undecodable marker on any contract
            // must not select the carried Gate C path. Check before Court writes.
            if !public && builder.state.kernel_route.as_ref().is_some_and(|route|
                route.aux.contains_key(&(TABLE, public_key(WINNER_TRACE_DESCRIPTOR, claim)))
                    || route.aux.contains_key(&(TABLE, public_key(PUBLIC_ORIGINAL, claim))))
            {
                return Err(mismatch("G14 Final lacks its original public contract"));
            }
            let native_cut = super::court6h::accept_final(builder, point, subject, public)?;
            if crate::palw_model_pause_v1::blocks_new_effect(&builder.state, builder.params, subject.class, point.daa_score)
                || (builder.extras.private_common_admission && (builder.state.common_model_stopped(subject.class)
                    || builder.state.retirement_review(subject.class).is_some_and(|case| case.active(point.daa_score))))
            {
                return Err(mismatch("FOW1 Final targets a stopped model"));
            }
            let gc2_attempt = builder.state.gc2_final_attempt_for(subject.source)
                .map_err(|_| mismatch("invalid GC2 Final source"))?;
            let gc2_consumed = gc2_attempt.map(|attempt| builder.state.gc2_consumed_attempt_work(attempt))
                .transpose().map_err(|_| mismatch("invalid GC2 consumed attempt"))?.flatten().is_some();
            let trial = match gc2_attempt {
                Some(attempt) => super::gc2_original_receipt::final_attempt_key(attempt),
                None => attempt_key(&subject.source.attempt),
            };
            let work = key(b'W', &subject.work.as_bytes());
            let route = builder.state.kernel_route.as_ref().ok_or_else(|| mismatch("FOW1 Final lacks the native Court"))?;
            if gc2_consumed || route.aux.contains_key(&(TABLE, trial.clone()))
                || route.aux.contains_key(&(TABLE, work.clone()))
                || builder.state.private_moe2_work_claim(&subject.work).is_some()
                || (gc2_attempt.is_none() && builder.state.private_moe2_attempt_work(&subject.source.attempt).is_some())
            {
                return Err(mismatch("FOW1 Final attempt or numerical work is already attributed"));
            }
            if public {
                let receipt = native_cut.or_else(|| builder.state.fow1_public_final_cut(subject, point.daa_score))
                    .ok_or(mismatch("FOW1 Final lacks selected one-seat replay or its registered Court conditions"))?;
                let row = subject.source.parent_reservation(&builder.state, point.daa_score).map_err(mismatch)?;
                if !row.model.is_some_and(|(model, _)| model == subject.class) || row.liability_sompi == 0
                    || !builder.state.paid_work_authorized(subject, point.daa_score, builder.extras.current_protocol_cut)
                    || !builder.state.bond(&receipt.miner).is_some_and(|bond| matches!(bond.status, PalwBondStatusV2::Active))
                {
                    return Err(mismatch("FOW1 Final lost its funding, admission or active producer"));
                }
                let subject_id = Hash64::from_bytes(*subject.id());
                if route.aux.contains_key(&(TABLE, public_key(DEFERRED_AWARD_CONTRACT, receipt.claim)))
                    && (deferred_award_contract(route, receipt.claim).is_none_or(|terms| terms.economic_depth == 0)
                        || !route.aux.contains_key(&(TABLE, public_key(POST_FINAL_CONTRACT, receipt.claim)))) {
                    return Err(mismatch("missing or invalid deferred Final contract"));
                }
                if builder.state.minimal_selected_work(receipt.claim).map_err(|_|mismatch("invalid minimal Final source"))?.is_some() {
                    builder.write_kernel_row_encoded_v1(TABLE,&public_key(POST_FINAL_SUBJECT,receipt.claim),Some(&subject_id))?;
                } else if let Some(raw) = route.aux.get(&(TABLE, public_key(POST_FINAL_CONTRACT, receipt.claim))) {
                    let (terms, _): (PostFinalTerms, Hash64) = borsh::from_slice(raw).map_err(|_| mismatch("invalid retained post-Final contract"))?;
                    let new_terms = deferred_award_contract(route, receipt.claim);
                    let next_anchor = if new_terms.is_some() {
                        Some(builder.state.qf1_next_anchor(receipt.claim, *point).map_err(mismatch)?)
                    } else { None };
                    let mut clock = builder.state.qf1_deadlines(receipt.claim).ok_or(mismatch("missing post-Final Court clock"))?;
                    let notice = terms.notice_until(point.daa_score).filter(|end| *end <= clock.notice_until)
                        .ok_or(mismatch("post-Final notice exceeds reserved capacity"))?;
                    super::bmr1::qf1::schedule_final_release(builder, receipt.claim, notice)?;
                    clock.notice_until = notice;
                    builder.write_kernel_row_encoded_v1(TABLE, &public_key(CLOCKS, receipt.claim), Some(&clock))?;
                    builder.write_kernel_row_encoded_v1(TABLE, &public_key(POST_FINAL_SUBJECT, receipt.claim), Some(&subject_id))?;
                    if let Some(award) = new_terms {
                        let end = award.last_award_at(terms, point.daa_score)
                            .ok_or(mismatch("Final leaves no deferred award window"))?;
                        update_deferred_award_window(builder, receipt.claim, subject.source.reservation, end)?;
                    }
                    if let Some(ordinal) = next_anchor {
                        let anchor: G14Anchor = (receipt.claim, subject_id, point.block, point.daa_score, point.blue_score);
                        builder.write_kernel_row_encoded_v1(TABLE, &g14_anchor_key(ordinal), Some(&anchor))?;
                        builder.write_kernel_row_encoded_v1(TABLE, &public_key(G14_CLAIM_ANCHOR, receipt.claim), Some(&ordinal))?;
                    } else if builder.extras.paid_devnet_rules == super::PaidDevnetTransitionRulesV1::G14SettledAnchors {
                        // The trial/work uniqueness checks admit each selected G14 Final once.
                        // Its maturity baseline is saved after the tick and counts later anchors only.
                        builder.settle_anchor(point.daa_score, true)?;
                    }
                }
                builder.write_kernel_row_encoded_v1(TABLE, &public_key(PUBLIC_FINAL, subject_id), Some(&receipt))?;
            } else {
                // Carried Gate C claims keep the original first-crossing rule.
                if !subject.closes_replayed_original(&builder.state, finality.parent, point.daa_score) {
                    return Err(mismatch("FOW1 Final lacks timely authenticated Court closure"));
                }
                super::palw_security_certification_fold_v1::commit_fow1_final_v1(builder, point, &finality)?;
            }
            let owner_id = Hash64::from_bytes(*subject.id());
            let owner = match gc2_attempt {
                Some(_) => borsh::to_vec(&(subject.source.claim, owner_id)),
                None => borsh::to_vec(&owner_id),
            }.expect("fixed Final ownership receipt");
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
            builder.write_kernel_row(TABLE, key, Some(receipt))?;
            return super::gc2_original_receipt::retain_g14(builder, point, approval.original(), &draw);
        }
        Qf1TerminalUpdate::ParameterPiece(piece) if piece.block == point.block && selected_parent == Some(piece.parent) => {
            if !builder.state.qf1_parameter_window_open(piece.original, point.daa_score) {
                return Err(mismatch("parameter fragment has no timely open Court"));
            }
            let after = builder.state.qf1_parameter_charge_after(&piece).ok_or(mismatch("unreserved or repeated parameter fragment"))?;
            builder.write_kernel_row_encoded_v1(TABLE, &public_key(OPENING_BYTES, piece.original), Some(&after))?;
            if builder.state.qf1_local_evidence_policy(piece.original).is_some() {
                let root = builder.state.qf1_local_artifact_root(piece.original).ok_or(mismatch("missing signed MODEL inventory root"))?;
                return shared_parameters::store(builder, piece.original, root, piece.index, &piece.bytes, piece.shared_reference);
            }
            return builder.write_kernel_row(TABLE, parameter_key(piece.original, piece.index), Some(piece.bytes.clone()));
        }
        Qf1TerminalUpdate::MaterialOpened(mut open)
            if open.case.request == point.block && selected_parent == Some(open.parent) && (minimal_startup || builder.state.qf1_case_window_open_at(open.original,open.case.deadline,point.daa_score)) =>
        {
            let fast_ms=super::court6h::reserve_material_batch(builder,point,&open)?;
            if let Some(clock) = builder.state.qf1_deadlines(open.original).filter(|_|!fast_ms) {
                let end = clock.hard_until.checked_add(1).ok_or(mismatch("invalid Court service window"))?;
                if open.case.deadline != end || open.additional.iter().any(|(_, case)| case.deadline != end) {
                    return Err(mismatch("material request differs from signed hard horizon"));
                }
                if builder.state.qf1_opening_exhausted(&open, point.daa_score) {
                    if !open.funded_capacity_notice() { return Err(mismatch("capacity receipt requires both authenticated fees")); }
                    let payment = open.payment.ok_or(mismatch("capacity receipt lacks authenticated fee"))?;
                    builder.write_kernel_row_encoded_v1(TABLE, &public_key(MATERIAL_PAYMENT, point.block), Some(&payment))?;
                    if let Some(reference) = open.reference_payment {
                        builder.write_kernel_row_encoded_v1(TABLE, &public_key(REFERENCE_PAYMENT, point.block), Some(&reference))?;
                    }
                    return builder.write_kernel_row_encoded_v1(TABLE, &public_key(OPENING_EXHAUSTED, open.original),
                        Some(&(open.case.clone(), open.actor, point.daa_score)));
                }
                let response_end = builder.state.qf1_response_end(open.original, point.daa_score, open.unanswered_coordinates(), open.retain)
                    .ok_or(mismatch("material batch would consume the reserved filing or adjudication window"))?;
                if open.supplied.is_none() {
                    open.case.deadline = response_end;
                    for (_, case) in &mut open.additional { case.deadline = response_end; }
                    if !builder.state.qf1_material_request_exists(open.original, open.actor) {
                        if open.retain && let Some((interval, tail, Some(slack))) = builder.state.material_service_terms(open.original) {
                            let nominal = builder.state.qf1_response_end(open.original, point.daa_score, open.unanswered_coordinates(), false)
                                .ok_or(mismatch("invalid nominal response deadline"))?;
                            let spent = response_end.checked_sub(nominal).ok_or(mismatch("invalid Court service shift"))?;
                            if spent > 0 {
                                let left = slack.checked_sub(spent).ok_or(mismatch("insufficient signed Court service slack"))?;
                                builder.write_kernel_row_encoded_v1(TABLE, &public_key(COVERED_MATERIAL_SERVICE, open.original),
                                    Some(&(interval, tail, left)))?;
                            }
                        }
                        builder.write_kernel_row_encoded_v1(TABLE, &public_key(MATERIAL_RESERVED_UNTIL, open.original),
                            Some(&(response_end - 1)))?;
                    }
                }
            }
            if open.request_charge().is_some() {
                let bytes = builder.state.public_opening_charge_after(&open, point.daa_score)
                    .ok_or(mismatch("duplicate public opening or insufficient winner material reservation"))?;
                if builder.state.qf1_local_evidence_policy(open.original).is_some() {
                    let (_, count) = builder.state.local_opening_quota(&open).ok_or(mismatch("invalid local opening coordinates"))?;
                    builder.write_kernel_row_encoded_v1(TABLE, &public_key(OPENING_COUNT, open.original), Some(&count))?;
                }
                builder.write_kernel_row_encoded_v1(TABLE, &public_key(OPENING_BYTES, open.original), Some(&bytes))?;
            }
            if let Some(payment) = open.reference_payment {
                builder.write_kernel_row_encoded_v1(TABLE, &public_key(REFERENCE_PAYMENT, point.block), Some(&payment))?;
            }
            if let Some((bytes, position)) = &open.supplied {
                let payment = open.payment.ok_or(mismatch("direct opening has no authenticated funding"))?;
                let mut answered = open.case.clone();
                answered.pending = false;
                builder.write_kernel_row_encoded_v1(TABLE, &public_key(MATERIAL_PAYMENT, point.block), Some(&payment))?;
                shared_openings::store(builder,open.original,open.actor,&open.case,bytes)?;
                resolve_opening_exhaustion(builder, open.original, open.actor, point.daa_score)?;
                if let Some((at, count, root)) = *position {
                    builder.write_kernel_row_encoded_v1(TABLE, &tile_root_key(open.original, at), Some(&(count, root)))?;
                }
                // A late evidentiary deposit cannot retrospectively discharge the
                // earlier supply duty. Keep its accepting block, clock and pending count.
                if builder.state.qf1_material_request_exists(open.original, open.actor) { return Ok(()); }
                builder.write_kernel_row_encoded_v1(TABLE, &material_key(open.original, open.actor), Some(&answered))?;
                if minimal_startup {super::minimal_review::record_probe(builder,point,&open)?;}
                return Ok(());
            }
            if open.retain {
                for actor in open.indexed_actors().ok_or(mismatch("unindexed retained opening"))? {
                    builder.write_kernel_row(TABLE, opening_part_key(open.original, actor), Some(Vec::new()))?;
                }
            }
            if builder.state.qf1_material_request_exists(open.original, open.actor) {
                return Ok(());
            }
            if builder.state.qf1_deadlines(open.original).is_some() {
                let payment = open.payment.ok_or(mismatch("winner material request has no authenticated fee"))?;
                builder.write_kernel_row_encoded_v1(TABLE, &public_key(MATERIAL_PAYMENT, point.block), Some(&payment))?;
                let supplier = if open.retain { builder.state.qf1_supplier_liability(open.original) } else { None };
                let mut turn = if supplier.is_some() && !fast_ms {
                    let (interval, _, covered) = builder.state.material_service_terms(open.original)
                        .ok_or(mismatch("supplier lacks registered service rate"))?;
                    let start = supplier_batch_start(open.case.deadline, interval, open.coordinates())
                        .filter(|start| *start > point.daa_score)
                        .ok_or(mismatch("supplier turn outside accepted response window"))?;
                    Some((start, interval, covered.is_some(), builder.state.qf1_supplier_funding(open.original).map(|f| f.attribution.inclusion_delay_daa)))
                } else { None };
                for actor in std::iter::once(open.actor).chain(open.additional.iter().map(|(actor, _)| *actor)) {
                    if let Some((start, interval, covered, delay)) = turn {
                        let after = start.checked_add(interval).ok_or(mismatch("supplier turn overflow"))?;
                        let marker = builder.state.supplier_marker(open.original, start, after, covered, delay);
                        // Historical receipts recorded the nominal interval even on collision.
                        if let Some(assigned) = marker.or_else(|| (!covered).then_some(start)) {
                            let key = [REQUEST_TURN.as_slice(), open.original.as_byte_slice(), actor.as_byte_slice()].concat();
                            builder.write_kernel_row_encoded_v1(TABLE, &key, Some(&(assigned, after - 1)))?;
                        }
                        if let Some(assigned) = marker {
                            let due = [MATERIAL_TURN_DUE.as_slice(), &assigned.to_be_bytes()].concat();
                            builder.write_kernel_row_encoded_v1(TABLE, &due, Some(&(open.original, actor)))?;
                        }
                        turn = Some((after, interval, covered, delay));
                    }
                    if let Some(liability) = supplier {
                        let key = [REQUEST_SUPPLIER.as_slice(), open.original.as_byte_slice(), actor.as_byte_slice()].concat();
                        builder.write_kernel_row_encoded_v1(TABLE, &key, Some(&liability))?;
                    }
                    let key = [REQUEST_AT.as_slice(), open.original.as_byte_slice(), actor.as_byte_slice()].concat();
                    builder.write_kernel_row_encoded_v1(TABLE, &key, Some(&(point.block, point.daa_score)))?;
                }
            }
            for (actor, case) in &open.additional {
                if builder.state.qf1_material_request_exists(open.original, *actor) {
                    return Err(mismatch("duplicate public opening"));
                }
                builder.write_kernel_row_encoded_v1(TABLE, &material_key(open.original, *actor), Some(case))?;
            }
            update_pending_material(builder, open.original, Some(open.additional.len()))?;
            let bytes = borsh::to_vec(&open.case).expect("fixed QF1 material case");
            return builder.write_kernel_row(TABLE, material_key(open.original, open.actor), Some(bytes));
        }
        Qf1TerminalUpdate::MaterialAnswered(answer) if answer.block == point.block && selected_parent == Some(answer.parent) => {
            if builder.state.qf1_deadlines(answer.original).is_some() && !builder.state.qf1_hard_open_at(answer.original,point.daa_score) {
                return Err(mismatch("QF1 response beyond adjudication window"));
            }
            if builder.state.qf1_deadlines(answer.original).is_some()
                && builder.state.qf1_material_request_at(answer.original, answer.actor)
                    .is_none_or(|(request, accepted)| request != answer.request || accepted > point.daa_score) {
                return Err(mismatch("material response differs from selected eligibility receipt"));
            }
            let key = material_key(answer.original, answer.actor);
            let mut case: PanelMaterialCase = builder
                .state
                .kernel_route
                .as_ref()
                .and_then(|route| route.aux_row(TABLE, &key))
                .filter(|case: &PanelMaterialCase| case.request == answer.request && builder.state.qf1_material_response_due(answer.original,answer.actor,case,point.daa_score))
                .ok_or_else(|| mismatch("QF1 material reply has no matching timely request"))?;
            super::court6h::accept_material_reply(builder,point,&answer)?;
            if case.public_position(answer.original, answer.actor).is_some() {
                if let Some((at, count, root)) = answer.position {
                    builder.write_kernel_row_encoded_v1(TABLE, &tile_root_key(answer.original, at), Some(&(count, root)))?;
                }
                let budget_key = public_key(OPENING_BYTES, answer.original);
                let part_key = opening_part_key(answer.original, answer.actor);
                let retain = builder.state.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, part_key.clone())));
                let retained_len = if !retain { 0 } else if builder.state.qf1_local_evidence_policy(answer.original).is_some() {
                    shared_openings::charge(&builder.state, answer.original, answer.actor, &case, &answer.opening_bytes)
                        .ok_or(mismatch("invalid shared opening response"))?
                } else { answer.opening_bytes.len() as u64 };
                let remaining = builder.state.kernel_route.as_ref().and_then(|r| r.aux_row::<u64>(TABLE, &budget_key))
                    .and_then(|used| used.checked_sub(case.reserved_reply_bytes())?.checked_add(retained_len))
                    .ok_or(mismatch("missing public opening response reservation"))?;
                if retain {
                    shared_openings::store(builder,answer.original,answer.actor,&case,&answer.opening_bytes)?;
                    resolve_opening_exhaustion(builder, answer.original, answer.actor, point.daa_score)?;
                }
                builder.write_kernel_row_encoded_v1(TABLE, &budget_key, (remaining != 0).then_some(&remaining))?;
                builder.write_kernel_row_encoded_v1(TABLE, &public_key(OPENING_REPLY, answer.actor), Some(&point.block))?;
            }
            if builder.state.qf1_deadlines(answer.original).is_some() {
                let payment = answer.payment.ok_or(mismatch("winner material answer has no authenticated fee"))?;
                if let Some(reference) = answer.reference_payment {
                    builder.write_kernel_row_encoded_v1(TABLE, &public_key(REFERENCE_PAYMENT, point.block), Some(&reference))?;
                }
                if let Some((_, bond, _)) = builder.state.qf1_material_request_supplier(answer.original, answer.actor)
                    && let Some(remaining) = builder.state.qf1_supplier_remaining_fee(answer.original)
                    && let Some(record) = builder.state.bond(&bond)
                {
                    // An explicitly signed transaction can spend beyond the
                    // allowance. Its excess is voluntary and creates no liability.
                    let supplier = kaspa_hashes::blake2b_512_address_payload(&record.pubkey);
                    if let Some(funding) = builder.state.qf1_supplier_funding(answer.original)
                        && funding.reuse_response_change
                        && let Some(reference) = answer.reference_payment
                        && [payment.input, reference.input] == funding.inputs
                        && [payment, reference].iter().enumerate().all(|(i, paid)| paid.payer == supplier && paid.fee <= funding.fees[i]) {
                        let next = [payment, reference].map(|paid| crate::tx::TransactionOutpoint::new(paid.transaction, 0));
                        for (before, after) in funding.inputs.into_iter().zip(next) {
                            let old = supplier_input_key(before);
                            let new = supplier_input_key(after);
                            let route = builder.state.kernel_route.as_ref().ok_or(mismatch("missing supplier funding route"))?;
                            if route.aux_row::<Hash64>(TABLE, &old) != Some(answer.original)
                                || route.aux.contains_key(&(TABLE, new.clone())) {
                                return Err(mismatch("supplier response change assignment conflict"));
                            }
                            builder.write_kernel_row(TABLE, old, None)?;
                            builder.write_kernel_row_encoded_v1(TABLE, &new, Some(&answer.original))?;
                        }
                        builder.write_kernel_row_encoded_v1(TABLE, &public_key(SUPPLIER_CHANGE, answer.original), Some(&next))?;
                    }
                    let remainder = std::iter::once(payment).chain(answer.reference_payment)
                        .filter(|receipt| receipt.payer == supplier)
                        .fold(remaining, |left, receipt| left.saturating_sub(receipt.fee));
                    builder.write_kernel_row_encoded_v1(TABLE, &public_key(SUPPLIER_FEE_REMAINING, answer.original),
                        Some(&remainder))?;
                }
                builder.write_kernel_row_encoded_v1(TABLE, &public_key(MATERIAL_PAYMENT, point.block), Some(&payment))?;
            }
            // A timely answer releases only this coordinate's own future marker.
            // Keep its signed interval and the payment receipts for replay and Court.
            if builder.state.material_service_terms(answer.original).is_some_and(|(_, _, covered)| covered.is_some())
                && let Some((start, _)) = builder.state.qf1_material_request_turn(answer.original, answer.actor)
                && start > point.daa_score
                && builder.state.qf1_reserved_material_turn_at(start) == Some((answer.original, answer.actor))
            {
                let due = [MATERIAL_TURN_DUE.as_slice(), &start.to_be_bytes()].concat();
                builder.write_kernel_row(TABLE, due, None)?;
            }
            if let Some(retry) = builder.state.qf1_material_retry_turn(answer.original, answer.actor) {
                if builder.state.qf1_reserved_material_turn_at(retry) != Some((answer.original, answer.actor)) {
                    return Err(mismatch("material response retry has no matching reservation"));
                }
                let due = [MATERIAL_TURN_DUE.as_slice(), &retry.to_be_bytes()].concat();
                builder.write_kernel_row(TABLE, due, None)?;
                let key = [REQUEST_RETRY.as_slice(), answer.original.as_byte_slice(), answer.actor.as_byte_slice()].concat();
                builder.write_kernel_row(TABLE, key, None)?;
            }
            update_pending_material(builder, answer.original, None)?;
            case.pending = false;
            let bytes = borsh::to_vec(&case).expect("fixed QF1 material case");
            builder.write_kernel_row(TABLE, key, Some(bytes))?;
            if builder.state.qf1_court_status(answer.original).refuted
                && let Some(clock) = builder.state.qf1_deadlines(answer.original) {
                release_adjudicated_service(builder, answer.original, clock)?;
            }
            return Ok(());
        }
        Qf1TerminalUpdate::PanelMismatch(notice)
            if notice.block == point.block && selected_parent == Some(notice.parent) && builder.state.qf1_case_window_open_at(notice.original,notice.deadline,point.daa_score) =>
        {
            let key = mismatch_key(notice.original, notice.relation);
            let route = builder.state.kernel_route.as_ref().ok_or_else(|| mismatch("QF1 mismatch notice has no PANEL draw"))?;
            if route.aux.contains_key(&(TABLE, key.clone())) {
                return Ok(());
            }
            return builder.write_kernel_row(TABLE, key, Some(vec![1]));
        }
        Qf1TerminalUpdate::OpenCertified { ruling, relation, filing } if ruling.case == point.block && builder.state.qf1_case_window_open_at(ruling.original,ruling.deadline,point.daa_score) => {
            (ruling, false, Some(relation), filing)
        }
        Qf1TerminalUpdate::Open(ruling) if ruling.case == point.block && builder.state.qf1_case_window_open_at(ruling.original,ruling.deadline,point.daa_score) => (ruling, false, None, None),
        Qf1TerminalUpdate::Verdict { block, marker } if block == point.block => {
            let route = builder.state.kernel_route.as_ref().ok_or(mismatch("missing QF1 verdict route"))?;
            let ruling = route.aux_row::<Qf1TerminalRuling>(TABLE, &key(b'V', &marker))
                .filter(|r| r.verdict == marker && r.case != point.block
                    && builder.state.qf1_case_window_open_at(r.original,r.deadline,point.daa_score))
                .ok_or(mismatch("QF1 verdict has no timely pending case"))?;
            // Older cases can omit these rows. A present row cannot silently
            // lose its original relation or authenticated filing on decode.
            let relation = route.aux.get(&(TABLE, key(b'X', &marker))).map(|bytes| {
                borsh::from_slice::<u8>(bytes).ok().and_then(Qf1TerminalRelation::from_code)
                    .ok_or(mismatch("invalid retained QF1 verdict relation"))
            }).transpose()?;
            let filing = route.aux.get(&(TABLE, key(b'K', &marker)))
                .map(|bytes| borsh::from_slice::<Qf1FilingSource>(bytes))
                .transpose().map_err(|_| mismatch("invalid retained QF1 verdict filing"))?;
            (ruling, true, relation, filing)
        }
        _ => return Err(mismatch("QF1 terminal Court differs from its candidate point")),
    };
    super::palw_kernel_route_fold_v1::ensure_route_header(builder, point)?;
    let status_key = key(b'O', &ruling.original.as_bytes());
    let verdict_key = key(b'V', &ruling.verdict);
    let route = builder.state.kernel_route.as_ref().ok_or_else(|| mismatch("QF1 Court route is missing"))?;
    let mut status = CourtStatus::read(route, ruling.original).map_err(mismatch)?;
    if !status.refuted && route.aux.contains_key(&(TABLE, key(b'F', ruling.original.as_byte_slice()))) {
        return Err(mismatch("QF1 Court cannot replace a retained first refutation"));
    }
    if !resolves && let Some(clock) = builder.state.qf1_deadlines(ruling.original) {
        let payer = filing.filter(|f| f.funding.is_some()).ok_or(mismatch("public refutation requires an authenticated filing"))?;
        if status.refuted || !ruling.refuted || relation.is_none() || !builder.state.qf1_bmr1_requires_consent(ruling.original) {
            return Err(mismatch("winner refutation lacks an open, secured computational offence"));
        }
        // The paid transaction has already been checked against the selected
        // parent's openings. Account and finalize in this same reversible delta.
        super::bmr1::qf1::settle(builder, point, ruling.original, ruling.case)?;
        let receipt = Qf1RefutationReceipt { case: ruling.case, decision: point.block, verdict_marker: ruling.verdict, filing: payer };
        builder.write_kernel_row_encoded_v1(TABLE, &key(b'F', &ruling.original.as_bytes()), Some(&receipt))?;
        status.refuted = true;
        release_adjudicated_service(builder, ruling.original, clock)?;
        return builder.write_kernel_row_encoded_v1(TABLE, &status_key, Some(&status));
    }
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

pub(super) fn fold_panel_draw(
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
    if let Some((executor, producer)) = builder.state.g14_excluded_actors(draw.original)
        && (draw.selected.len() != 1 || draw.selected[0] == executor || Some(draw.selected[0]) == producer)
    {
        return Err(mismatch("G14 draw requires one independent replay seat"));
    }
    let key = key(b'D', &original);
    if route.aux.contains_key(&(TABLE, key.clone())) {
        return Err(mismatch("QF1 Original already has a PANEL draw"));
    }
    builder.write_kernel_row(TABLE, key, Some(borsh::to_vec(&draw).expect("fixed PANEL draw encoding")))
}

#[cfg(test)]
mod service_window_restore_tests {
    use super::*;
    use super::super::palw_court_capacity_fold_v1::{WINNER_MATERIAL_BYTES, WINNER_SERVICE_WINDOW, WINNER_STOCK_SLOT};
    use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};

    #[test]
    fn selected_bootstrap_custody_requires_real_source_after_material_deadline_for_an_open_court() {
        let id = Hash64::from_u64_word;
        let (claim, block) = (id(10), id(20));
        let mut state = PalwChainStateV2::genesis();
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(id(2), id(3)), None, Default::default());
        route.aux.insert((TABLE, key(b'R', &claim.as_bytes())), borsh::to_vec(&(block, 7u64)).unwrap());
        state.kernel_route = Some(route);
        let at = |daa| Some(PalwBlockContextV2{block:id(30),daa_score:daa,blue_score:4,subsidy:0});
        state.set_last_point_for_tests(at(6));
        assert!(state.qf1_material_required_at_tip(claim).unwrap());
        state.set_last_point_for_tests(at(7));
        assert!(!state.qf1_material_required_at_tip(claim).unwrap());
        let k = (TABLE, key(b'O', &claim.as_bytes()));
        state.kernel_route.as_mut().unwrap().aux.insert(k.clone(), borsh::to_vec(&CourtStatus{pending:1,refuted:false}).unwrap());
        assert!(state.qf1_material_required_at_tip(claim).unwrap());
        assert_eq!(state.qf1_retained_original_page(None).unwrap().0, vec![(claim, block)]);
        let old = state.clone();
        state.kernel_route.as_mut().unwrap().aux.remove(&k);
        assert!(state.qf1_retained_original_page(None).unwrap().0.is_empty());
        assert!(old.qf1_material_required_at_tip(claim).unwrap());
    }

    #[test]
    fn panel_policy_follows_the_selected_exec_contract_across_activation() {
        use crate::{config::params::Params, palw_tb1::panel_policy::panel_policy_for_accepted_exec};
        let id = Hash64::from_u64_word;
        let legacy = Params::palw_t12_public_panel_policy_id_v1();
        let successor = Params::palw_t12_winner_panel_policy_id();
        let mut state = PalwChainStateV2::genesis();
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(id(2), id(3)), None, Default::default());
        let funded = id(4);
        route.aux.insert((TABLE, public_key(WINNER_CLOSE_ASSIGNMENT, funded)), borsh::to_vec(&id(5)).unwrap());
        state.kernel_route = Some(route);
        assert_eq!(panel_policy_for_accepted_exec(&state, funded, successor), successor);
        assert_eq!(panel_policy_for_accepted_exec(&state, id(6), successor), legacy);
        assert_eq!(panel_policy_for_accepted_exec(&state, funded, legacy), legacy);
        assert_eq!(panel_policy_for_accepted_exec(&state, funded, id(9)), id(9));
    }

    #[test]
    fn import_preserves_one_owner_and_one_positive_quantity() {
        let id = Hash64::from_u64_word;
        let reservation = id(1);
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(id(2), id(3)), None, Default::default());
        let slot = |prefix: &[u8], deadline: u64| (TABLE, [prefix, &deadline.to_be_bytes(), reservation.as_byte_slice()].concat());
        let material = (TABLE, public_key(WINNER_MATERIAL_BYTES, reservation));
        let window = slot(WINNER_SERVICE_WINDOW, 20);
        let assigned = slot(WINNER_STOCK_SLOT, 20);
        route.aux.insert(material.clone(), borsh::to_vec(&128u64).unwrap());
        assert!(check_winner_stock_snapshot(&route).is_err());
        for invalid in [(12u64, 11u64), (11, 21)] {
            route.aux.insert(window.clone(), borsh::to_vec(&invalid).unwrap());
            assert!(check_winner_stock_snapshot(&route).is_err());
        }
        route.aux.insert(window.clone(), borsh::to_vec(&(12u64, 18u64)).unwrap());
        check_winner_stock_snapshot(&route).unwrap();
        let alias = slot(WINNER_SERVICE_WINDOW, 21);
        route.aux.insert(alias.clone(), borsh::to_vec(&(12u64, 18u64)).unwrap());
        assert!(check_winner_stock_snapshot(&route).is_err());
        route.aux.remove(&alias);
        route.aux.insert(assigned.clone(), borsh::to_vec(&Some(id(4))).unwrap());
        assert!(check_winner_stock_snapshot(&route).is_err());
        route.aux.remove(&window);
        check_winner_stock_snapshot(&route).unwrap();
        route.aux.insert(assigned, borsh::to_vec(&Option::<Hash64>::None).unwrap());
        check_winner_stock_snapshot(&route).unwrap();
        route.aux.remove(&material);
        assert!(check_winner_stock_snapshot(&route).is_err());
    }
}

#[cfg(test)]
mod expiry_tests;
