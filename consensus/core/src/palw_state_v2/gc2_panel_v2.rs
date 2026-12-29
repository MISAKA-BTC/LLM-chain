//! Fresh-profile P2 admission and a complete pre-EXEC common Panel population.
//! Pending signatures are not replay authority. Only the ordinary EXEC-close
//! fold books stock, service and source-backed lots in its existing delta.
//! Only an explicitly installed isolated version-2 manifest enables these enrollments.
use super::qf1_terminal_court::TABLE;
use super::{PalwBlockContextV2, PalwBondKeyV2, PalwChainStateV2, PalwStateParamsV2, PalwStateV2Error, TransitionBuilder};
use crate::palw_gc2::{
    panel_v2::{ENROLLMENT_TAG_V2, PanelEnrollmentTermsV2, PanelEnrollmentV2},
    profile::Gc2Profile,
};
use crate::palw_native_resource_v1::{NativeDemandLeaseV1, NativeRetainedV1, reserve_native_pending_requests_v1};
use crate::tx::{PopulatedTransaction, TransactionOutpoint, UtxoEntry, VerifiableTransaction};
use crate::{Hash64, config::params::Params, palw_mode_v2::PalwConsensusMode};
use borsh::{BorshDeserialize, BorshSerialize};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use std::{io, sync::Arc};

mod booking;
#[cfg(test)]
mod native_funding_owner_rejection_tests;
#[cfg(all(test, feature = "private-integration-config"))]
mod public_owner_admission_fixture_tests;
mod evidence;
#[cfg(test)]
pub(in crate::palw_state_v2) use evidence::signed_fixture;
pub(in crate::palw_state_v2) use evidence::{
    append_court_debits, archived as has_recovery_archive, fold_evidence, permanent_stock, position_debit, replay_evidence, reporter_for_vote, settle_evidence,
};
mod freeze;
pub use freeze::{Gc2PanelFreeze, prepare_gc2_panel_freeze};
mod release;
mod rows;
pub(super) use super::bmr1::panel_v2::{balance, selected_g14_lot_v2, transfer_g14_v2};
pub(crate) use booking::prepare_exec_reservation_v2;
pub(super) use booking::{MemberBookingV2, PoolBookingV2, fold_exec_reservation_v2};
pub use booking::{NativePanelMemberV2, NativePanelPopulationV2, PanelExecReservationV2, PanelExecDemandPreviewV2, MinimumPanelExecDemandV2, preview_exec_reservation_v2, minimum_exec_reservation_v2};
pub(super) use release::sweep_one;
pub(super) use rows::{scan, validate_snapshot};

pub(super) const ENROLLMENT: &[u8] = b"gc2/panel-enrollment/v2/";
pub(super) const COUNT: &[u8] = b"gc2/panel-count/v2/";
pub(super) const POOL: &[u8] = b"gc2/panel-pool/v2/";
pub(super) const MEMBER: &[u8] = b"gc2/panel-member/v2/";
pub(super) const HELD: &[u8] = b"gc2/panel-held/v2/";
pub(super) const DUE: &[u8] = b"gc2/panel-due/v2/";
pub(super) const DUE_AT: &[u8] = b"gc2/panel-due-at/v2/";
pub(super) const G14_CLAIM: &[u8] = b"gc2/panel-g14-claim/v2/";

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn pending(error: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, error.to_string())
}
fn state_error(error: PalwStateV2Error) -> io::Error {
    match error {
        PalwStateV2Error::NativeResource(_) | PalwStateV2Error::NativeContextUnavailable(_) => pending(error),
        other => io::Error::new(io::ErrorKind::InvalidData, other.to_string()),
    }
}
/// A deterministic refusal of this carrier's native funding-owner binding.
/// This is not a missing-history/resource error and grants no enrollment rights.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PanelFundingOwnerRejectionV2;

impl std::fmt::Display for PanelFundingOwnerRejectionV2 {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("P2 actual native funding source differs")
    }
}
impl std::error::Error for PanelFundingOwnerRejectionV2 {}

/// Only the explicit owner-binding refusal can be ignored by the P2 carrier fold.
/// Error text or a generic InvalidData kind is not an admission classification.
pub fn is_panel_funding_owner_rejection_v2(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::InvalidData
        && error.get_ref().is_some_and(|cause| cause.is::<PanelFundingOwnerRejectionV2>())
}

/// Check the actual responsibility UTXO against the registered Bond owner's key.
/// Native acceptance and client preflight share this predicate. Genesis treasury
/// custody is not owner consent and receives no exception here.
pub fn verify_panel_funding_owner_v2(owner_public_key: &[u8], held: &UtxoEntry) -> io::Result<()> {
    if owner_public_key.len() != crate::mldsa87_primitives::MLDSA87_PUBKEY_LEN {
        return Err(invalid("P2 bond owner key malformed"));
    }
    if crate::mldsa87_primitives::p2pkh_mldsa87_payload(&held.script_public_key)
        != Some(kaspa_hashes::blake2b_512_address_payload(owner_public_key))
    {
        return Err(io::Error::new(io::ErrorKind::InvalidData, PanelFundingOwnerRejectionV2));
    }
    Ok(())
}

fn refusal() -> PalwStateV2Error {
    PalwStateV2Error::DeltaMismatch("P2 common Panel state differs from its signed native owner")
}
pub(super) fn key(prefix: &[u8], id: Hash64) -> Vec<u8> {
    [prefix, id.as_byte_slice()].concat()
}
pub(super) fn member_key(prefix: &[u8], scope: Hash64, panel: Hash64) -> Vec<u8> {
    [prefix, scope.as_byte_slice(), panel.as_byte_slice()].concat()
}
pub(super) fn scope(profile: Hash64, registration: Hash64, slot: u64) -> io::Result<Hash64> {
    digest(b"MISAKA/PALW/GC2/common-panel-scope/v2", &(profile, registration, slot))
}
fn packet_hash(raw: &[u8]) -> io::Result<Hash64> {
    digest(b"MISAKA/PALW/GC2/common-panel-packet/v2", &raw)
}
fn digest<T: BorshSerialize + ?Sized>(domain: &[u8], value: &T) -> io::Result<Hash64> {
    use sha3::{Digest, Sha3_512};
    struct Writer(Sha3_512);
    impl io::Write for Writer {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.update(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut writer = Writer(Sha3_512::new().chain_update(domain));
    value.serialize(&mut writer)?;
    Ok(Hash64::from_bytes(writer.0.finalize().into()))
}
fn selected<'a>(params: &'a Params, daa: u64) -> io::Result<(Gc2Profile, &'a PalwStateParamsV2)> {
    let profile = params
        .isolated_gc2_profile_at(daa)
        .filter(|p| p.manifest().version == 2)
        .ok_or_else(|| invalid("P2 needs the adopted fresh profile 2"))?;
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
        return Err(invalid("P2 needs native ConsensusV2"));
    };
    if !params.palw_common_admission_active_at(daa) || params.palw_bmr1_policy.is_none_or(|p| p.from_daa > daa) {
        return Err(invalid("P2 needs active native common admission and collateral policy"));
    }
    Ok((profile, &bundle.state))
}
/// Bounded signing/key scratch; packet copies retain a separate native owner.
fn read_workspace() -> io::Result<Option<NativeDemandLeaseV1>> {
    let bytes = PanelEnrollmentTermsV2::WIRE_BYTES
        .checked_add(2 * 2592 + 8 * (ENROLLMENT.len() + 128))
        .ok_or_else(|| invalid("P2 reader workspace overflow"))?;
    reserve_native_pending_requests_v1(bytes as u64).map_err(pending)
}
fn count(state: &PalwChainStateV2, id: Hash64) -> io::Result<u32> {
    let route = state.kernel_route.as_ref().ok_or_else(|| pending("P2 native route missing"))?;
    route.aux.get(&(TABLE, key(COUNT, id))).map(|raw| borsh::from_slice(raw)).transpose().map(|n| n.unwrap_or(0))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct PanelEnrollmentOriginV2 {
    pub version: u16,
    pub selected_parent: Hash64,
    pub parent_inner_root: Hash64,
    pub accepted: PalwBlockContextV2,
    pub source_block: Hash64,
    pub index_within_block: u32,
    pub transaction: Hash64,
    pub packet_commitment: Hash64,
    pub fee_inputs_commitment: Hash64,
    pub actual_fee: u64,
    pub mature_daa: u64,
}
impl PanelEnrollmentOriginV2 {
    pub const WIRE_BYTES: usize = 2 + 6 * 64 + 4 + (64 + 3 * 8) + 2 * 8;
}

/// The row's exact retained packet, including all three original signatures.
/// Snapshot decode is not a proof of actual transaction acceptance: the native
/// historical state owner and the retained acceptance locator provide that fact.
pub struct PanelEnrollmentOpeningV2<'a> {
    pub origin: PanelEnrollmentOriginV2,
    pub packet: PanelEnrollmentV2<'a>,
}
impl<'a> PanelEnrollmentOpeningV2<'a> {
    pub(super) fn decode(raw: &'a [u8]) -> io::Result<Self> {
        let (head, rest) =
            raw.split_at_checked(PanelEnrollmentOriginV2::WIRE_BYTES).ok_or_else(|| invalid("short P2 native enrollment"))?;
        let (len, packet) = rest.split_first_chunk::<4>().ok_or_else(|| invalid("short P2 native packet"))?;
        if usize::try_from(u32::from_le_bytes(*len)).ok() != Some(packet.len()) {
            return Err(invalid("P2 native packet extent differs"));
        }
        let origin: PanelEnrollmentOriginV2 = borsh::from_slice(head)?;
        if origin.version != 2
            || origin.actual_fee == 0
            || origin.mature_daa > origin.accepted.daa_score
            || origin.index_within_block == 0
            || [
                origin.source_block,
                origin.selected_parent,
                origin.parent_inner_root,
                origin.accepted.block,
                origin.transaction,
                origin.packet_commitment,
                origin.fee_inputs_commitment,
            ]
            .contains(&Hash64::default())
            || packet_hash(packet)? != origin.packet_commitment
        {
            return Err(invalid("invalid P2 native acceptance opening"));
        }
        Ok(Self { origin, packet: PanelEnrollmentV2::decode(packet)? })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AcceptedPanelEnrollmentV2 {
    profile: Gc2Profile,
    origin: PanelEnrollmentOriginV2,
    scope: Hash64,
    panel: Hash64,
    packet: Arc<NativeRetainedV1<Vec<u8>>>,
}
crate::palw_native_resource_v1::native_struct!(PanelEnrollmentOriginV2; version, selected_parent, parent_inner_root, accepted,
    source_block, index_within_block, transaction, packet_commitment, fee_inputs_commitment, actual_fee, mature_daa);
crate::palw_native_resource_v1::native_struct!(AcceptedPanelEnrollmentV2; profile, origin, scope, panel, packet);

pub fn is_panel_enrollment_v2(raw: &[u8]) -> bool {
    raw.starts_with(ENROLLMENT_TAG_V2)
}

fn backing<'a>(
    state: &'a PalwChainStateV2,
    state_params: &PalwStateParamsV2,
    terms: &PanelEnrollmentTermsV2,
) -> io::Result<&'a super::PalwBondStateV2> {
    let bond = state.bond(&terms.bond).ok_or_else(|| invalid("P2 native funding bond absent"))?;
    if bond.operator_id == Hash64::default()
        || !super::palw_bond_may_take_work_v2(bond, state_params.min_collateral_sompi)
        || !super::palw_bond_may_judge_class_v2(bond, &terms.model)
    {
        return Err(invalid("P2 funding bond is inactive or cannot judge this model"));
    }
    Ok(bond)
}
fn owner_key(bond: &super::PalwBondStateV2) -> io::Result<MLDSA87VerificationKey> {
    Ok(MLDSA87VerificationKey::new(bond.pubkey.as_slice().try_into().map_err(|_| invalid("P2 bond owner key malformed"))?))
}
fn maturity_floor(params: &Params, state: &PalwChainStateV2, state_params: &PalwStateParamsV2, daa: u64) -> u64 {
    let raw_depth = params.palw_audit_2026_09_23_active_at(daa).then_some(params.palw_settled_anchor_depth).flatten();
    let window = super::palw_bond_maturity_window_on_state_v1(
        state,
        Some(state_params.window_court()),
        daa,
        params.palw_bond_maturity_window_at(daa),
        raw_depth,
    );
    window.map_or(daa.saturating_sub(1), |n| daa.saturating_sub(n).min(daa.saturating_sub(1)))
}
fn verify_opening<'a>(
    params: &Params,
    state: &PalwChainStateV2,
    at_daa: u64,
    packet: &PanelEnrollmentV2<'a>,
) -> io::Result<crate::palw_tb1::exec_registration::ExecRegistration<'a>> {
    let (profile, state_params) = selected(params, at_daa)?;
    packet.terms.check_profile_positions(profile)?;
    let bond = backing(state, state_params, &packet.terms)?;
    let row = packet.verify_signatures(profile, &owner_key(bond)?)?;
    let policy = params.palw_bmr1_policy.ok_or_else(|| invalid("P2 BMR1 policy missing"))?;
    if packet.terms.g14_liability != policy.panel_principal
        || bond.registered_daa > maturity_floor(params, state, state_params, at_daa)
        || !state.model_mining_authorized_at_cut(packet.terms.model, at_daa, params.palw_current_protocol_cut())
        || !(packet.terms.not_before_daa..packet.terms.until_daa_exclusive).contains(&at_daa)
    {
        return Err(invalid("P2 lacks original G14 principal, maturity, model authorization or signed interval"));
    }
    Ok(row)
}

/// Called only for an actually accepted lifecycle transaction. Ordinary native
/// script/UTXO/Mass validation remains the candidate owner's responsibility.
/// Admission keeps the actual finite input/output fee; it creates no future fee
/// budget and cannot spend the registration's unissued reward as a fee.
pub fn verify_panel_enrollment_v2(
    params: &Params,
    state: &PalwChainStateV2,
    parent: Hash64,
    point: &PalwBlockContextV2,
    source_block: Hash64,
    index_within_block: u32,
    carrier: &PopulatedTransaction<'_>,
    mut after_utxo: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
    mut checked_ancestor: impl FnMut(Hash64, Hash64) -> io::Result<bool>,
) -> io::Result<AcceptedPanelEnrollmentV2> {
    let _workspace = read_workspace()?;
    let (profile, state_params) = selected(params, point.daa_score)?;
    if index_within_block == 0
        || source_block == Hash64::default()
        || carrier.tx.subnetwork_id != crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
        || state.last_point().map(|p| p.block) != Some(parent)
    {
        return Err(invalid("P2 native acceptance parent or subnetwork differs"));
    }
    let packet = PanelEnrollmentV2::decode(&carrier.tx.payload)?;
    let registration = verify_opening(params, state, point.daa_score, &packet)?;
    crate::palw_gc2::panel_v2::check_registered_descriptor(&registration, state, params, point.daa_score, packet.descriptor)?;
    if !checked_ancestor(registration.registration_anchor, parent)? {
        return Err(invalid("P2 original registration anchor is not selected ancestry"));
    }
    let epoch =
        state.tb1_common_prepared_epoch(registration.preparation)?.ok_or_else(|| pending("P2 common PREPARED epoch unavailable"))?;
    let rounds = state
        .tb1_prepared_mining_pair(registration.preparation, parent)?
        .ok_or_else(|| pending("P2 qualified EXEC/PANEL pair unavailable"))?;
    if !epoch.authenticated_at_by(parent, &mut checked_ancestor)? {
        return Err(invalid("P2 common cohort authorization or keys are outside selected history"));
    }
    if !rounds.exec().registration_open_at(point.blue_score, point.daa_score)
        || rounds.commitment() != registration.qualified_rounds.as_bytes()
    {
        return Err(invalid("P2 enrollment is outside its original pre-EXEC window"));
    }
    let id = packet.terms.enrollment_id()?;
    let scope = scope(profile.id(), packet.terms.registration_id, packet.terms.exec_slot)?;
    if count(state, scope)? >= profile.manifest().certification.max_population
        || state.kernel_route.as_ref().is_some_and(|r| {
            r.aux.contains_key(&(TABLE, key(POOL, scope))) || r.aux.contains_key(&(TABLE, member_key(ENROLLMENT, scope, id)))
        })
    {
        return Err(invalid("P2 population is full, duplicate or already closed before EXEC"));
    }
    let bond = backing(state, state_params, &packet.terms)?;
    let held = after_utxo(&packet.terms.bond.0).ok_or_else(|| invalid("P2 responsibility outpoint is spent"))?;
    let owner = owner_key(bond)?;
    if carrier.inputs().iter().any(|input| input.previous_outpoint == packet.terms.bond.0)
        || bond.collateral.checked_add(bond.slashed).is_none_or(|amount| held.amount < amount)
        || (held.is_coinbase && held.block_daa_score.checked_add(params.coinbase_maturity()).is_none_or(|m| m > point.daa_score))
    {
        return Err(invalid("P2 actual native funding source differs"));
    }
    let total = packet.terms.g14_liability.checked_add(packet.terms.gate_c_capital).ok_or_else(|| invalid("P2 capital overflow"))?;
    let committed =
        super::palw_bond_committed_checked_v2(state, &packet.terms.bond, point.daa_score, None, state_params.window_court())
            .map_err(state_error)?;
    if committed.checked_add(u128::from(total)).is_none_or(|n| n > u128::from(bond.collateral)) {
        return Err(invalid("P2 combined G14 and Gate C capital lacks native headroom"));
    }
    let fee = crate::palw_court_carrier_fee_v1::CarrierFeeBudgetV1::from_populated_v1(carrier)
        .map_err(|_| invalid("P2 actual fee inputs are invalid"))?;
    if fee.actual_fee_v1() == 0 {
        return Err(invalid("P2 enrollment has no transaction fee"));
    }
    let fee_inputs_commitment = digest(b"MISAKA/PALW/GC2/panel-admission-inputs/v2", &carrier.inputs())?;
    let origin = PanelEnrollmentOriginV2 {
        version: 2,
        selected_parent: parent,
        parent_inner_root: state.state_root(),
        accepted: *point,
        source_block,
        index_within_block,
        transaction: carrier.id(),
        packet_commitment: packet_hash(&carrier.tx.payload)?,
        fee_inputs_commitment,
        actual_fee: fee.actual_fee_v1(),
        mature_daa: bond
            .registered_daa
            .checked_add(point.daa_score - maturity_floor(params, state, state_params, point.daa_score))
            .ok_or_else(|| invalid("P2 native maturity overflow"))?,
    };
    let packet = Arc::new(NativeRetainedV1::try_from_clone_v1(&carrier.tx.payload).map_err(pending)?);
    // Classify only after every other state, fee and resource check succeeded.
    // An owner mismatch must not hide unavailable history or a malformed state.
    verify_panel_funding_owner_v2(owner.as_slice(), &held)?;
    Ok(AcceptedPanelEnrollmentV2 { profile, origin, scope, panel: id, packet })
}

pub(super) fn fold_panel_enrollment_v2(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    accepted: &AcceptedPanelEnrollmentV2,
) -> Result<(), PalwStateV2Error> {
    super::gc2_protocol_profile::fold(builder, point, accepted.profile)?;
    let packet = PanelEnrollmentV2::decode(&accepted.packet).map_err(|_| refusal())?;
    let route = builder.state.kernel_route.as_ref().ok_or_else(refusal)?;
    let count = count(&builder.state, accepted.scope).map_err(|_| refusal())?;
    if accepted.origin.accepted != *point
        || accepted.profile.manifest().version != 2
        || accepted.scope
            != scope(accepted.profile.id(), packet.terms.registration_id, packet.terms.exec_slot).map_err(|_| refusal())?
        || accepted.panel != packet.terms.enrollment_id().map_err(|_| refusal())?
        || packet_hash(&accepted.packet).map_err(|_| refusal())? != accepted.origin.packet_commitment
        || count >= accepted.profile.manifest().certification.max_population
        || route.aux.contains_key(&(TABLE, key(POOL, accepted.scope)))
        || route.aux.contains_key(&(TABLE, member_key(ENROLLMENT, accepted.scope, accepted.panel)))
    {
        return Err(refusal());
    }
    // Recheck the current post-prefix bond; eligibility at EXEC is checked again.
    backing(&builder.state, builder.params, &packet.terms).map_err(|_| refusal())?;
    let prefix = key(ENROLLMENT, accepted.scope);
    for ((_, key), raw) in
        route.aux.range((TABLE, prefix.clone())..).take_while(|((table, key), _)| *table == TABLE && key.starts_with(&prefix))
    {
        let existing = PanelEnrollmentOpeningV2::decode(raw).map_err(|_| refusal())?;
        if key.len() != prefix.len() + 64
            || existing.packet.terms.bond == packet.terms.bond
            || existing.packet.terms.worker_key == packet.terms.worker_key
        {
            return Err(refusal());
        }
    }
    if count == 0 {
        release::schedule(builder, accepted.scope, packet.terms.retention_until_daa.checked_add(1).ok_or_else(refusal)?)?;
    }
    builder.write_kernel_row_encoded_v1(
        TABLE,
        &member_key(ENROLLMENT, accepted.scope, accepted.panel),
        Some(&(accepted.origin, accepted.packet.as_slice())),
    )?;
    builder.write_kernel_row_encoded_v1(TABLE, &key(COUNT, accepted.scope), Some(&count.checked_add(1).ok_or_else(refusal)?))
}
