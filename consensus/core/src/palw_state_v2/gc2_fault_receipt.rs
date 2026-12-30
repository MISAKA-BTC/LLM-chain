//! A consensus stop derived only from an ordinary, authenticated Court fold.
//! The first selected contradiction in a protocol profile remains immutable.
//! Gossip observations and archival certificate arrival order are not inputs.
use super::{
    PalwBlockContextV2, PalwChainStateV2, PalwDeltaEntryV2, PalwStateDeltaV2,
    PalwStateV2Error, TransitionBuilder, gc2_certification::{self, SelectedCertificationReceipt},
    gc2_original_receipt::{self, OriginalSource}, qf1_terminal_court::{Qf1TerminalUpdate, TABLE},
};
use crate::{Hash64, palw_kernel_route_v1::PalwKernelRouteStateV1,
    palw_tb1::qf1_terminal_carrier::{Qf1RefutationReceipt, Qf1TerminalRuling}};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io::{self, ErrorKind};

pub(super) const PREFIX: &[u8] = b"gc2/court-fault/v1/";
// Exact maximum of the fixed fields, including the existing optional funding.
// This is a codec extent, not a new consensus or original-contract allowance.
const MAX_BYTES: usize = 1103;
use crate::palw_gc2::registration::{FAULT_STOCK_BYTES, FAULT_STOCK_VERSION};
use super::palw_court_capacity_fold_v1::public_material_key;
const _: () = assert!(FAULT_STOCK_BYTES as usize == 1 + 4 + PREFIX.len() + 64 + 4 + MAX_BYTES);

pub(super) fn permanent_stock(route: &PalwKernelRouteStateV1) -> io::Result<u64> {
    let Some(profile) = super::gc2_protocol_profile::read(route)? else { return Ok(0) };
    Ok(if read(route, profile.id()?)?.is_some() { FAULT_STOCK_BYTES } else { 0 })
}

// The source was bound to this reservation while the actual signed Original
// was checked against the whole stock quote produced by EXEC. No new owner row.
fn stock_transition(state: &PalwChainStateV2, source: &OriginalSource) -> Result<(Vec<u8>, u64, u64), PalwStateV2Error> {
    if !crate::palw_gc2::registration::funds_court_fault(source.version) { return Err(bad()); }
    let key = public_material_key(source.reservation).to_vec();
    let route = state.kernel_route.as_ref().ok_or_else(bad)?;
    let raw = route.aux.get(&(TABLE, key.clone())).ok_or_else(bad)?;
    let before: u64 = borsh::from_slice(raw).map_err(|_| bad())?;
    let after = before.checked_sub(FAULT_STOCK_BYTES).filter(|bytes| *bytes > 0).ok_or_else(bad)?;
    Ok((key, before, after))
}

pub(super) fn check_live_allowance(state: &PalwChainStateV2, source: &OriginalSource) -> Result<(), PalwStateV2Error> {
    stock_transition(state, source).map(|_| ())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshDeserialize, BorshSerialize)]
pub struct Gc2FaultReceipt {
    version: u16,
    profile: Hash64,
    work: Hash64,
    subject: Hash64,
    certification: SelectedCertificationReceipt,
    accepting_parent: Hash64,
    accepting_block: Hash64,
    accepted_daa: u64,
    refutation: Qf1RefutationReceipt,
}
impl Gc2FaultReceipt {
    /// Structural validation for a retained local stop cause. Only read()
    /// below checks its certificate and refutation on a selected history.
    pub fn check_retained_shape(&self) -> io::Result<()> {
        if self.version != 1 || self.accepting_block != self.refutation.decision
            || [self.profile, self.work, self.subject, self.accepting_parent, self.accepting_block,
                self.refutation.case, self.refutation.filing.transaction].contains(&Hash64::default())
        { return Err(invalid()); }
        Ok(())
    }

    pub fn profile(&self) -> Hash64 { self.profile }
    pub fn work(&self) -> Hash64 { self.work }
    pub fn subject(&self) -> Hash64 { self.subject }
    pub fn certification(&self) -> &SelectedCertificationReceipt { &self.certification }
    pub fn accepting_parent(&self) -> Hash64 { self.accepting_parent }
    pub fn accepting_block(&self) -> Hash64 { self.accepting_block }
    pub fn accepted_daa(&self) -> u64 { self.accepted_daa }
    pub fn refutation(&self) -> &Qf1RefutationReceipt { &self.refutation }
}
fn key(profile: Hash64) -> Vec<u8> { [PREFIX, profile.as_byte_slice()].concat() }
fn refutation_key(claim: Hash64) -> Vec<u8> { [b"F".as_slice(), claim.as_byte_slice()].concat() }
fn read_refutation(route: &PalwKernelRouteStateV1, claim: Hash64) -> io::Result<Option<Qf1RefutationReceipt>> {
    super::qf1_terminal_court::checked_first_refutation(route, claim).map_err(|_| invalid())
}
fn state_refutation(state: &PalwChainStateV2, claim: Hash64) -> io::Result<Option<Qf1RefutationReceipt>> {
    state.kernel_route.as_ref().map_or(Ok(None), |route| read_refutation(route, claim))
}
fn invalid() -> io::Error { io::Error::new(ErrorKind::InvalidData, "invalid selected GC2 Court fault receipt") }
fn bad() -> PalwStateV2Error { PalwStateV2Error::DeltaMismatch("GC2 Court fault differs from its parent certificate and current refutation") }
fn decode(raw: &[u8]) -> io::Result<Gc2FaultReceipt> {
    if raw.len() > MAX_BYTES { return Err(invalid()); }
    let row: Gc2FaultReceipt = borsh::from_slice(raw)?;
    row.check_retained_shape()?;
    Ok(row)
}

pub(super) fn read(route: &PalwKernelRouteStateV1, profile: Hash64) -> io::Result<Option<Gc2FaultReceipt>> {
    let Some(raw) = route.aux.get(&(TABLE, key(profile))) else { return Ok(None) };
    let row = decode(raw)?;
    let source = gc2_original_receipt::read_source(route, row.certification.original)?.ok_or_else(invalid)?;
    let first = read_refutation(route, row.certification.original)?;
    if !crate::palw_gc2::registration::funds_court_fault(source.version) || row.profile != profile || source.work.protocol_profile != profile
        || source.subject.work_key != row.work
        || source.subject.subject_id().map_err(|_| invalid())? != row.subject
        || gc2_certification::checked_work(route, row.work)? != Some(row.certification)
        || first != Some(row.refutation)
    { return Err(invalid()); }
    Ok(Some(row))
}
impl PalwChainStateV2 {
    /// Authority comes from this authenticated selected state, never a local
    /// SafetyFault flag. Missing historical ownership must remain Pending.
    pub fn gc2_consensus_fault_receipt(&self, profile: Hash64) -> io::Result<Option<Gc2FaultReceipt>> {
        self.kernel_route.as_ref().map_or(Ok(None), |route| read(route, profile))
    }
}

struct ParentBinding {
    source: OriginalSource,
    certificate: SelectedCertificationReceipt,
    selected_parent: Hash64,
    previous_fault: Option<Gc2FaultReceipt>,
}
fn parent_binding(parent: &PalwChainStateV2, claim: Hash64) -> Result<Option<ParentBinding>, PalwStateV2Error> {
    let Some(source) = parent.gc2_original_source(claim).map_err(|_| bad())? else { return Ok(None) };
    if !crate::palw_gc2::registration::funds_court_fault(source.version) { return Ok(None); }
    let Some(certificate) = parent.gc2_selected_certification_receipt(source.subject.work_key).map_err(|_| bad())?
        else { return Ok(None) };
    let selected_parent = parent.last_point().ok_or_else(bad)?.block;
    let previous_fault = parent.gc2_consensus_fault_receipt(source.work.protocol_profile).map_err(|_| bad())?;
    Ok(Some(ParentBinding { source, certificate, selected_parent, previous_fault }))
}

/// Can only be obtained from the immutable parent and an existing Court update.
/// It does not grant a fault until that update creates a first computational
/// refutation in the ordinary Court journal.
pub(super) struct PreparedGc2Fault {
    binding: ParentBinding,
    point: PalwBlockContextV2,
    expected_case: Hash64,
    expected_marker: Option<[u8; 64]>,
}
pub(super) fn prepare(
    parent: &PalwChainStateV2, point: PalwBlockContextV2, update: &Qf1TerminalUpdate,
) -> Result<Option<PreparedGc2Fault>, PalwStateV2Error> {
    let (claim, expected_case, expected_marker) = match update {
        Qf1TerminalUpdate::OpenCertified { ruling, .. } if ruling.refutes_original() => (ruling.original, ruling.case, Some(ruling.verdict)),
        // The final split part derives its marker during Court verification.
        Qf1TerminalUpdate::SplitFiling(part) => (part.manifest.claim, point.block, None),
        Qf1TerminalUpdate::Verdict { block, marker } if *block == point.block => {
            let ruling: Option<Qf1TerminalRuling> = parent.kernel_route.as_ref().and_then(|route|
                route.aux_row(TABLE, &[b"V".as_slice(), marker.as_slice()].concat()));
            let Some(ruling) = ruling.filter(|r| r.refutes_original()) else { return Ok(None) };
            if ruling.verdict != *marker { return Err(bad()); }
            (ruling.original, ruling.case, Some(*marker))
        }
        _ => return Ok(None),
    };
    let Some(binding) = parent_binding(parent, claim)? else { return Ok(None) };
    if state_refutation(parent, claim).map_err(|_| bad())?.is_some() { return Ok(None); }
    Ok(Some(PreparedGc2Fault { binding, point, expected_case, expected_marker }))
}

fn receipt(binding: &ParentBinding, point: PalwBlockContextV2, refutation: Qf1RefutationReceipt)
    -> Result<Gc2FaultReceipt, PalwStateV2Error>
{
    if refutation.decision != point.block { return Err(bad()); }
    Ok(Gc2FaultReceipt {
        version: 1, profile: binding.source.work.protocol_profile, work: binding.source.subject.work_key,
        subject: binding.source.subject.subject_id().map_err(|_| bad())?, certification: binding.certificate,
        accepting_parent: binding.selected_parent, accepting_block: point.block, accepted_daa: point.daa_score, refutation,
    })
}

/// Invoke immediately after a successful ordinary Court fold and before Gate C,
/// maturity, payout, or release consumers. The native row writer charges the
/// exact typed key/value before encoding; this path adds no signature checks.
pub(super) fn commit(
    builder: &mut TransitionBuilder<'_>, point: PalwBlockContextV2, prepared: Option<PreparedGc2Fault>,
) -> Result<(), PalwStateV2Error> {
    commit_inner(builder, point, prepared, None)
}

use super::qf1_terminal_court::selected_v3::{PaidRuling, tracks_supplier};

pub(super) fn commit_paid(
    builder: &mut TransitionBuilder<'_>, parent: &PalwChainStateV2, point: PalwBlockContextV2, paid: &PaidRuling,
) -> Result<(), PalwStateV2Error> {
    let (claim, first) = paid.binding();
    let Some(binding) = parent_binding(parent, claim)? else { return Ok(()) };
    if state_refutation(parent, claim).map_err(|_| bad())?.is_some()
        || state_refutation(&builder.state, claim).map_err(|_| bad())? != Some(first) { return Err(bad()); }
    let prepared = PreparedGc2Fault { binding, point, expected_case: first.case, expected_marker: Some(first.verdict_marker) };
    commit_inner(builder, point, Some(prepared), Some(paid))
}

fn commit_inner(
    builder: &mut TransitionBuilder<'_>, point: PalwBlockContextV2, prepared: Option<PreparedGc2Fault>, paid: Option<&PaidRuling>,
) -> Result<(), PalwStateV2Error> {
    let Some(prepared) = prepared else { return Ok(()) };
    if prepared.point != point { return Err(bad()); }
    let binding = prepared.binding;
    let original = binding.certificate.original;
    let Some(first) = state_refutation(&builder.state, original).map_err(|_| bad())? else { return Ok(()) };
    if first.case != prepared.expected_case || first.decision != point.block
        || prepared.expected_marker.is_some_and(|expected| first.verdict_marker != expected)
        || builder.state.gc2_original_source(original).map_err(|_| bad())? != Some(binding.source)
        || builder.state.gc2_selected_certification_receipt(binding.source.subject.work_key).map_err(|_| bad())? != Some(binding.certificate)
    { return Err(bad()); }
    let row = receipt(&binding, point, first)?;
    let existing = builder.state.gc2_consensus_fault_receipt(row.profile).map_err(|_| bad())?;
    if let Some(previous) = binding.previous_fault {
        if existing != Some(previous) {return Err(bad());}
        return super::gc2_panel_v2::settle_evidence(builder,point,&binding.source,first.case,paid);
    }
    if let Some(existing) = existing {
        // A previous claim in this fold already stopped the same profile.
        // The other signers still owe their own positions.
        if existing != row && !(paid.is_some() && existing.profile == row.profile
            && existing.accepting_parent == row.accepting_parent && existing.accepting_block == point.block
            && existing.accepted_daa == point.daa_score && existing.certification.original != original)
        { return Err(bad()); }
        return super::gc2_panel_v2::settle_evidence(builder,point,&binding.source,first.case,paid);
    }
    let (material_key, _, remaining) = stock_transition(&builder.state, &binding.source)?;
    builder.write_kernel_row_encoded_v1(TABLE, &material_key, Some(&remaining))?;
    builder.write_kernel_row_encoded_v1(TABLE, &key(row.profile), Some(&row))?;
    if builder.state.gc2_consensus_fault_receipt(row.profile).map_err(|_| bad())? != Some(row) { return Err(bad()); }
    super::gc2_panel_v2::settle_evidence(builder,point,&binding.source,first.case,paid)
}

fn delta_receipt(delta: &PalwStateDeltaV2) -> Result<Option<Gc2FaultReceipt>, PalwStateV2Error> {
    let mut found = None;
    for entry in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } = entry else { continue };
        let Some(suffix) = key.strip_prefix(PREFIX) else { continue };
        let (None, Some(raw), None) = (old, new, found) else { return Err(bad()) };
        let profile = Hash64::from_bytes(suffix.try_into().map_err(|_| bad())?);
        let row = decode(raw).map_err(|_| bad())?;
        if row.profile != profile || row.accepting_block != delta.point.block || row.accepted_daa != delta.point.daa_score {
            return Err(bad());
        }
        found = Some(row);
    }
    Ok(found)
}
fn check_parent(parent: &PalwChainStateV2, delta: &PalwStateDeltaV2, row: Option<Gc2FaultReceipt>)
    -> Result<(), PalwStateV2Error>
{
    let mut matched = false;
    for entry in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } = entry else { continue };
        if key.len() != 65 || key.first() != Some(&b'F') { continue; }
        let claim = Hash64::from_bytes(key[1..].try_into().map_err(|_| bad())?);
        let Some(binding) = parent_binding(parent, claim)? else { continue };
        let (None, Some(raw)) = (old, new) else { return Err(bad()) };
        let first: Qf1RefutationReceipt = borsh::from_slice(raw).map_err(|_| bad())?;
        if state_refutation(parent, claim).map_err(|_| bad())?.is_some() || first.decision != delta.point.block { return Err(bad()); }
        if binding.previous_fault.is_none() {
            let expected = receipt(&binding, delta.point, first)?;
            if matched {
                if !parent.kernel_route.as_ref().is_some_and(|route| tracks_supplier(route, claim))
                    || !row.is_some_and(|first| first.profile == expected.profile && first.certification.original != claim)
                { return Err(bad()); }
                continue;
            }
            if row != Some(expected) { return Err(bad()); }
            let (material, before, after) = stock_transition(parent, &binding.source)?;
            let transfers = delta.entries.iter().filter(|entry| matches!(entry,
                PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old: Some(left), new: Some(right) }
                    if *key == material && left.as_slice() == before.to_le_bytes()
                        && right.as_slice() == after.to_le_bytes()
            )).count();
            if transfers != 1 { return Err(bad()); }
            matched = true;
        }
    }
    if row.is_some() != matched { return Err(bad()); }
    Ok(())
}
// The stop is per profile, but the computational refutation and P2
// position recoveries belong to each individual certified Original.
fn check_recovery(route: &PalwKernelRouteStateV1, source: &OriginalSource, cert: &SelectedCertificationReceipt) -> io::Result<()> {
    if !crate::palw_gc2::registration::funds_court_fault(source.version) { return Ok(()); }
    let claim = source.subject.original_id;
    if cert.original != claim || read_refutation(route, claim)?.is_none() { return Err(invalid()); }
    read(route, source.work.protocol_profile)?.ok_or_else(invalid)?;
    if super::gc2_protocol_profile::read(route)?.is_some_and(|p| p.manifest.version == 2)
        && !super::gc2_panel_v2::has_recovery_archive(route, claim)?
    {
        return Err(invalid());
    }
    Ok(())
}

fn check_applied(state: &PalwChainStateV2, delta: &PalwStateDeltaV2, row: Option<Gc2FaultReceipt>) -> Result<(), PalwStateV2Error> {
    if let Some(row) = row
        && state.gc2_consensus_fault_receipt(row.profile).map_err(|_| bad())? != Some(row)
    { return Err(bad()); }
    for entry in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, new: Some(_), .. } = entry else { continue };
        if key.len() == 65 && key.first() == Some(&b'F') {
            let claim = Hash64::from_bytes(key[1..].try_into().map_err(|_| bad())?);
            let route = state.kernel_route.as_ref().ok_or_else(bad)?;
            let Some(source) = gc2_original_receipt::read_source(route, claim).map_err(|_| bad())? else { continue };
            if !crate::palw_gc2::registration::funds_court_fault(source.version) { continue; }
            if let Some(cert) = gc2_certification::checked_work(route, source.subject.work_key).map_err(|_| bad())? {
                check_recovery(route, &source, &cert).map_err(|_| bad())?;
            }
        }
    }
    Ok(())
}
pub(super) fn before_replay(state: &PalwChainStateV2, delta: &PalwStateDeltaV2, revert: bool)
    -> Result<Option<Gc2FaultReceipt>, PalwStateV2Error>
{
    let row = delta_receipt(delta)?;
    if revert { check_applied(state, delta, row)?; } else { check_parent(state, delta, row)?; }
    Ok(row)
}
pub(super) fn after_replay(state: &PalwChainStateV2, delta: &PalwStateDeltaV2, revert: bool, row: Option<Gc2FaultReceipt>)
    -> Result<(), PalwStateV2Error>
{
    if revert { check_parent(state, delta, row) } else { check_applied(state, delta, row) }
}

pub(super) fn validate_snapshot(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    for ((_, k), _) in route.aux.range((TABLE, PREFIX.to_vec())..)
        .take_while(|((t, k), _)| *t == TABLE && k.starts_with(PREFIX))
    {
        let profile = Hash64::from_bytes(k[PREFIX.len()..].try_into().map_err(|_| invalid())?);
        read(route, profile)?.ok_or_else(invalid)?;
    }
    // A root-authenticated prior certificate plus a computational first
    // refutation cannot survive a truncated first-fault receipt namespace.
    for ((_, k), _) in route.aux.range((TABLE, gc2_certification::WORK.to_vec())..)
        .take_while(|((t, k), _)| *t == TABLE && k.starts_with(gc2_certification::WORK))
    {
        let work = Hash64::from_bytes(k[gc2_certification::WORK.len()..].try_into().map_err(|_| invalid())?);
        let certificate = gc2_certification::checked_work(route, work)?.ok_or_else(invalid)?;
        if route.aux.contains_key(&(TABLE, refutation_key(certificate.original))) {
            let source = gc2_original_receipt::read_source(route, certificate.original)?.ok_or_else(invalid)?;
            check_recovery(route, &source, &certificate)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{palw_kernel_route_v1::palw_kernel_route_policy_v1,
        palw_tb1::{panel_reply_carrier::PanelReplayDuty, qf1_terminal_carrier::{Qf1FilingSource, Qf1TerminalRelation}},
        tx::TransactionOutpoint};
    use super::super::{PalwStateParamsV2, PalwTransitionExtrasV1, apply_delta_v2, revert_delta_v2};

    fn params() -> PalwStateParamsV2 {
        PalwStateParamsV2::new(100,10,10,20,500,1000,Hash64::from_u64_word(1),4,1000,100,1000,0)
            .unwrap().with_fp_quanta(8,64).unwrap().with_rcore_plus_mirrors(Some(0),100,Vec::new())
    }
    // An authenticated-row owner fixture. Native Court arithmetic and Gate C
    // signature admission remain the responsibility of their existing owners.
    fn parent(certified: bool) -> (PalwChainStateV2, Hash64, Hash64) {
        use gc2_original_receipt::{tests::forfeiture_manifest_fixture, OriginalOpening};
        let h=Hash64::from_u64_word;
        let mut manifest=forfeiture_manifest_fixture();
        manifest.version=crate::palw_gc2::registration::FAULT_STOCK_VERSION;
        let mut route=PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(19),h(20)),None,Default::default());
        let claim=super::super::gc2_panel_v2::signed_fixture::install_original(&mut route,&manifest,h(7),2,h(10),h(34),30,h(9));
        route.aux.insert((TABLE, public_material_key(h(10)).to_vec()), borsh::to_vec(&(8096u64 + FAULT_STOCK_BYTES)).unwrap());
        let source=gc2_original_receipt::read_source(&route,claim).unwrap().unwrap();
        if certified {
            let draw=PanelReplayDuty { chain:source.work.network_id.as_bytes(),original:claim,
                original_block:source.original_block,certificate:h(81),deadline:source.deadline,
                duty:h(82).as_bytes(),selected:vec![h(83)] };
            let opening=OriginalOpening { work:source.work,subject:source.subject,original_block:source.original_block,
                g14_block:h(84),g14_approval:gc2_original_receipt::g14_approval(&source,&draw).unwrap() };
            for (k,v) in [
                ([b"D".as_slice(),claim.as_byte_slice()].concat(),borsh::to_vec(&draw).unwrap()),
                ([b"A".as_slice(),claim.as_byte_slice()].concat(),borsh::to_vec(&opening.g14_block).unwrap()),
                ([gc2_original_receipt::PREFIX,claim.as_byte_slice()].concat(),borsh::to_vec(&opening).unwrap()),
            ] {route.aux.insert((TABLE,k),v);}
        }
        let clock=crate::palw_tb1::winner_clock::Deadlines{accepted:30,notice_until:94,hard_until:130,
            material_until:140,liability_until:160,evidence_bytes:512,source_body_bytes:64,max_position_tiles:1};
        for (k,v) in [
            ([super::super::qf1_terminal_court::CLOCKS.as_slice(),claim.as_byte_slice()].concat(),borsh::to_vec(&clock).unwrap()),
            ([b"G14NTC01".as_slice(),claim.as_byte_slice()].concat(),borsh::to_vec(&(h(67),82u64)).unwrap()),
            ([super::super::bmr1::qf1::PREFIX,&[5],claim.as_byte_slice()].concat(),borsh::to_vec(&(h(68),point().block,85u64)).unwrap()),
        ] {route.aux.insert((TABLE,k),v);}
        let mut state=PalwChainStateV2::genesis();state.kernel_route=Some(route);
        state.set_last_point_for_tests(Some(PalwBlockContextV2{block:h(59),daa_score:89,blue_score:29,subsidy:0}));
        let last=PalwBlockContextV2{block:h(60),daa_score:90,blue_score:30,subsidy:0};
        if certified {
            let opening=gc2_original_receipt::read_opening(state.kernel_route.as_ref().unwrap(),claim).unwrap().unwrap();
            state=super::super::gc2_panel_v2::signed_fixture::selected(&state,&params(),&source,opening.g14_approval,last,
                |_,applied,_,_,_,_|applied.clone());
        } else {state.set_last_point_for_tests(Some(last));}
        super::super::palw_claim_local_execution_cohort_census_v15::rebuild_v15(&mut state,&params()).unwrap();
        gc2_original_receipt::validate_snapshot(state.kernel_route.as_ref().unwrap()).unwrap();
        gc2_certification::validate_snapshot(state.kernel_route.as_ref().unwrap()).unwrap();
        validate_snapshot(state.kernel_route.as_ref().unwrap()).unwrap();
        (state,claim,source.work.protocol_profile)
    }
    fn point() -> PalwBlockContextV2 {
        PalwBlockContextV2 {block:Hash64::from_u64_word(61),daa_score:100,blue_score:31,subsidy:0}
    }
    fn first() -> Qf1RefutationReceipt {
        let h=Hash64::from_u64_word;
        Qf1RefutationReceipt {case:point().block,decision:point().block,verdict_marker:h(73).as_bytes(),
            filing:Qf1FilingSource {transaction:h(70),funding:Some((TransactionOutpoint::new(h(71),0),h(72)))}}
    }
    fn update(claim: Hash64, refuted: bool) -> Qf1TerminalUpdate {
        Qf1TerminalUpdate::OpenCertified { ruling:Qf1TerminalRuling {original:claim,case:point().block,
            verdict:first().verdict_marker,deadline:130,refuted}, relation:Qf1TerminalRelation::End,filing:Some(first().filing) }
    }
    #[test]
    fn gc2_fault_requires_prior_certificate_and_current_completed_court() {
        let p=params();let extras=PalwTransitionExtrasV1::default();
        for certified in [false,true] {
            let (parent,claim,profile)=parent(certified);
            let mut builder=TransitionBuilder::new(&parent,&p,false,false,false,false,&extras);
            let before=builder.state.clone();
            commit(&mut builder,point(),prepare(&parent,point(),&update(claim,true)).unwrap()).unwrap();
            assert_eq!(builder.state,before);assert!(builder.entries.is_empty());
            assert!(prepare(&parent,point(),&update(claim,false)).unwrap().is_none());
            builder.write_kernel_row_encoded_v1(TABLE,&refutation_key(claim),Some(&first())).unwrap();
            if certified {
                assert!(commit(&mut builder,point(),prepare(&parent,point(),&update(claim,true)).unwrap()).is_err());
                assert!(builder.state.gc2_consensus_fault_receipt(profile).unwrap().is_none());
            }
            builder.write_kernel_row_encoded_v1(TABLE,&[b"O".as_slice(),claim.as_byte_slice()].concat(),Some(&(0u32,true))).unwrap();
            commit(&mut builder,point(),prepare(&parent,point(),&update(claim,true)).unwrap()).unwrap();
            assert_eq!(builder.state.gc2_consensus_fault_receipt(profile).unwrap().is_some(),certified);
        }
    }
    #[test]
    fn gc2_fault_journal_and_restore_keep_the_complete_first_cause() {
        let p=params();let extras=PalwTransitionExtrasV1::default();
        let (parent,claim,profile)=parent(true);
        let mut builder=TransitionBuilder::new(&parent,&p,false,false,false,false,&extras);
        builder.entries.push(PalwDeltaEntryV2::LastPoint{old:parent.last_point().copied(),new:Some(point())});
        builder.state.set_last_point_for_tests(Some(point()));
        builder.write_kernel_row_encoded_v1(TABLE,&refutation_key(claim),Some(&first())).unwrap();
        // The ordinary Court fold records a refutation and its status together.
        builder.write_kernel_row_encoded_v1(TABLE,&[b"O".as_slice(),claim.as_byte_slice()].concat(),Some(&(0u32,true))).unwrap();
        commit(&mut builder,point(),prepare(&parent,point(),&update(claim,true)).unwrap()).unwrap();
        let after=builder.state.clone();
        let row=after.gc2_consensus_fault_receipt(profile).unwrap().unwrap();
        assert_eq!(row.refutation,first());assert_eq!(row.accepting_parent,parent.last_point().unwrap().block);
        let raw=borsh::to_vec(&row).unwrap();assert_eq!(raw.len(),MAX_BYTES);
        assert_eq!(permanent_stock(after.kernel_route.as_ref().unwrap()).unwrap(), FAULT_STOCK_BYTES);
        let material_key=public_material_key(Hash64::from_u64_word(10)).to_vec();
        assert_eq!(after.winner_work_material_bytes(Hash64::from_u64_word(10)), Some(8096));
        let recovered=after.bmr1_supply_totals().unwrap();
        assert_eq!((recovered.recovered,recovered.finder_reserved,recovered.court_burn),(400,196,204));
        let mut frame=crate::palw_native_resource_v1::NativeWireReaderV1::new(raw.as_slice(),raw.len() as u64);
        super::super::qf1_terminal_court::scan_row(&key(profile),&mut frame).unwrap();assert_eq!(frame.remaining(),0);
        let delta=PalwStateDeltaV2 {point:point(),entries:builder.entries};
        assert_eq!(apply_delta_v2(&parent,&delta,&p).unwrap(),after);
        assert_eq!(revert_delta_v2(&after,&delta,&p).unwrap(),parent);
        let mut missing_transfer = delta.clone();
        missing_transfer.entries.retain(|entry| !matches!(entry, PalwDeltaEntryV2::KernelRouteRow {table:TABLE,key,..} if *key==material_key));
        assert!(apply_delta_v2(&parent,&missing_transfer,&p).is_err());
        for omit_fault in [false,true] {
            let mut incomplete=delta.clone();
            incomplete.entries.retain(|entry| !matches!(entry,PalwDeltaEntryV2::KernelRouteRow{table:TABLE,key:k,..}
                if if omit_fault {k.starts_with(PREFIX)} else {*k==refutation_key(claim)}));
            assert!(apply_delta_v2(&parent,&incomplete,&p).is_err());
        }
        let encoded=borsh::to_vec(after.kernel_route.as_ref().unwrap()).unwrap();
        let mut restored:PalwKernelRouteStateV1=borsh::from_slice(&encoded).unwrap();
        validate_snapshot(&restored).unwrap();assert_eq!(&restored,after.kernel_route.as_ref().unwrap());
        let archive_key = [b"gc2/p2-recovery/v2/".as_slice(), claim.as_byte_slice()].concat();
        let archive = restored.aux.remove(&(TABLE, archive_key.clone())).unwrap();
        assert!(validate_snapshot(&restored).is_err());
        restored.aux.insert((TABLE, archive_key.clone()), archive);
        let mut missing_recovery = delta.clone();
        missing_recovery.entries.retain(|entry| !matches!(entry,
            PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, .. } if *key == archive_key));
        assert!(apply_delta_v2(&parent, &missing_recovery, &p).is_err());
        let status = [b"O".as_slice(), claim.as_byte_slice()].concat();
        let kept_status = restored.aux.remove(&(TABLE, status.clone())).unwrap();
        assert!(validate_snapshot(&restored).is_err());
        restored.aux.insert((TABLE, status), kept_status);
        validate_snapshot(&restored).unwrap();
        let kept=restored.aux.remove(&(TABLE,key(profile))).unwrap();
        assert!(validate_snapshot(&restored).is_err());restored.aux.insert((TABLE,key(profile)),kept);
        let mut wrong=row;wrong.subject=Hash64::from_u64_word(99);
        restored.aux.insert((TABLE,key(profile)),borsh::to_vec(&wrong).unwrap());assert!(validate_snapshot(&restored).is_err());
    }
    #[test]
    fn gc2_fault_preserves_the_court_clock_without_adding_an_original_deadline() {
        let p=params();let extras=PalwTransitionExtrasV1::default();let (parent,claim,profile)=parent(true);
        let original_deadline=parent.gc2_original_source(claim).unwrap().unwrap().deadline;
        for daa in [original_deadline,original_deadline+1] {
            // The fixture represents a result already accepted by the Court
            // deadline owner. This storage owner must not introduce a second
            // time gate from the Original's separate retained deadline.
            let mut accepted=point();accepted.daa_score=daa;
            let court=Qf1TerminalUpdate::OpenCertified {ruling:Qf1TerminalRuling {original:claim,
                case:accepted.block,verdict:first().verdict_marker,deadline:daa+1,refuted:true},
                relation:Qf1TerminalRelation::End,filing:Some(first().filing)};
            let mut builder=TransitionBuilder::new(&parent,&p,false,false,false,false,&extras);
            builder.write_kernel_row_encoded_v1(TABLE,&refutation_key(claim),Some(&first())).unwrap();
            builder.write_kernel_row_encoded_v1(TABLE,&[b"O".as_slice(),claim.as_byte_slice()].concat(),Some(&(0u32,true))).unwrap();
            commit(&mut builder,accepted,prepare(&parent,accepted,&court).unwrap()).unwrap();
            assert_eq!(builder.state.gc2_consensus_fault_receipt(profile).unwrap().unwrap().accepted_daa(),daa);
        }
    }
    #[test]
    fn retained_case_waits_for_verdict_after_notice_and_keeps_its_hard_end() {
        use super::super::qf1_terminal_court::{fold_terminal_court, key as court_key};
        let h = Hash64::from_u64_word;
        let p = params();
        let extras = PalwTransitionExtrasV1 {
            private_moe2_registration: true,
            kernel_route: Some(crate::palw_kernel_route_v1::PalwKernelRouteExtrasV1 {
                network_domain: h(19), ruleset_digest: h(20), ..Default::default()
            }),
            ..Default::default()
        };
        // Retained notice at 82, filing at 85, notice end 94 and inclusive
        // hard end 130. A later verdict is not a new public filing.
        let (base, claim, profile) = parent(true);
        let marker = first().verdict_marker;
        for refuted in [false, true] {
            let mut parent = base.clone();
            let route = parent.kernel_route.as_mut().unwrap();
            let ruling = Qf1TerminalRuling { original: claim, case: first().case, verdict: marker, deadline: 131, refuted };
            route.aux.insert((TABLE, court_key(b'V', &marker)), borsh::to_vec(&ruling).unwrap());
            route.aux.insert((TABLE, court_key(b'O', claim.as_byte_slice())), borsh::to_vec(&(1u32, false)).unwrap());
            if refuted {
                route.aux.insert((TABLE, court_key(b'K', &marker)), borsh::to_vec(&first().filing).unwrap());
            }
            for daa in [93, 94, 95, 129, 130, 131] {
                let at = PalwBlockContextV2 { block: h(62), daa_score: daa, ..point() };
                let mut b = TransitionBuilder::new(&parent, &p, false, false, false, false, &extras);
                let update = Qf1TerminalUpdate::Verdict { block: at.block, marker };
                assert!(parent.qf1_terminal_blocks_award(claim));
                assert_eq!(parent.qf1_terminal_verdict_pending(&marker, daa), daa <= 130);
                let binding = prepare(&parent, at, &update).unwrap();
                let result = fold_terminal_court(&mut b, Some(h(60)), &at, update);
                if daa > 130 {
                    assert!(result.is_err());
                    assert!(b.state.qf1_terminal_blocks_award(claim));
                    assert!(b.state.gc2_consensus_fault_receipt(profile).unwrap().is_none());
                    continue;
                }
                result.unwrap();
                commit(&mut b, at, binding).unwrap();
                assert_eq!(b.state.qf1_terminal_blocks_award(claim), refuted);
                assert_eq!(b.state.gc2_consensus_fault_receipt(profile).unwrap().map(|r| r.accepting_block), refuted.then_some(at.block));
                assert!(!b.state.qf1_terminal_verdict_pending(&marker, daa));
                assert!(parent.gc2_consensus_fault_receipt(profile).unwrap().is_none());
            }
        }
    }

    #[test]
    fn gc2_fault_rejects_a_different_verdict_for_the_same_claim_and_case() {
        let p=params();let extras=PalwTransitionExtrasV1::default();let (parent,claim,profile)=parent(true);
        let mut builder=TransitionBuilder::new(&parent,&p,false,false,false,false,&extras);
        let switched=Qf1RefutationReceipt{verdict_marker:[19;64],..first()};
        builder.write_kernel_row_encoded_v1(TABLE,&refutation_key(claim),Some(&switched)).unwrap();
        builder.write_kernel_row_encoded_v1(TABLE,&[b"O".as_slice(),claim.as_byte_slice()].concat(),Some(&(0u32,true))).unwrap();
        let before=builder.state.clone();let count=builder.entries.len();
        assert!(commit(&mut builder,point(),prepare(&parent,point(),&update(claim,true)).unwrap()).is_err());
        assert_eq!(builder.state,before);assert_eq!(builder.entries.len(),count);
        assert!(builder.state.gc2_consensus_fault_receipt(profile).unwrap().is_none());
    }
    #[test]
    fn gc2_fault_rejects_a_different_accepting_point_without_writing_a_receipt() {
        let p=params();let extras=PalwTransitionExtrasV1::default();let (parent,claim,profile)=parent(true);
        let mut builder=TransitionBuilder::new(&parent,&p,false,false,false,false,&extras);
        builder.write_kernel_row_encoded_v1(TABLE,&refutation_key(claim),Some(&first())).unwrap();
        let before=builder.state.clone();let count=builder.entries.len();
        let mut wrong=point();wrong.block=Hash64::from_u64_word(99);
        assert!(commit(&mut builder,wrong,prepare(&parent,point(),&update(claim,true)).unwrap()).is_err());
        assert_eq!(builder.state,before);assert_eq!(builder.entries.len(),count);
        assert!(builder.state.gc2_consensus_fault_receipt(profile).unwrap().is_none());
    }
}
