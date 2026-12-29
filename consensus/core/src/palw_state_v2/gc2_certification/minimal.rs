//! Court-confirmed minimal review credit. The ordinary WORK/ATTEMPT indexes
//! retain a distinct version; no P2 vote threshold or earlier effect window is forged.
use super::*;
use crate::palw_gc2::{CertificationSubject, WorkContext};
use super::super::{court6h, gc2_original_receipt, minimal_review};

/// Sealed by a fully checked native state. There is no wire decoder or public
/// constructor. Gossip carries only a locator and reopens that actual history.
#[derive(Clone, Copy, Debug)]
pub struct VerifiedMinimalCreditV1 {
    receipt: SelectedCertificationReceipt,
    work: WorkContext,
    subject: CertificationSubject,
    original_block: Hash64,
    history_block: Hash64,
}
impl VerifiedMinimalCreditV1 {
    pub fn certificate_id(&self) -> Hash64 { self.receipt.certificate }
    pub fn receipt(&self) -> &SelectedCertificationReceipt { &self.receipt }
    pub fn work(&self) -> &WorkContext { &self.work }
    pub fn subject(&self) -> &CertificationSubject { &self.subject }
    pub fn original_block(&self) -> Hash64 { self.original_block }
    pub fn history_block(&self) -> Hash64 { self.history_block }
    pub fn frame_bytes(&self) -> io::Result<Vec<u8>> {
        crate::palw_gc2::certificate::minimal::encode(self)
    }
}

fn parts(route: &PalwKernelRouteStateV1, claim: Hash64)
    -> io::Result<(gc2_original_receipt::OriginalSource, Hash64)> {
    let source = gc2_original_receipt::read_source(route, claim)?.ok_or_else(invalid)?;
    let (terms, registration) = court6h::cycle_terms_from_route(route, claim)?.ok_or_else(invalid)?;
    let approval = minimal_review::approval_from_route(route, claim)?.ok_or_else(invalid)?;
    let profile = gc2_protocol_profile::read(route)?.ok_or_else(invalid)?;
    source.check_manifest(&profile.manifest)?;
    if source.version != crate::palw_gc2::registration::MINIMAL_REVIEW_VERSION
        || registration != source.work.registration_id || !profile.matches_work(&source.work)?
        || approval.claim != claim || approval.profile != terms.profile
        || approval.registration_id != registration || approval.original_block != source.original_block
        || approval.work_key != source.subject.work_key || approval.four_roots != source.subject.roots
        || approval.execution_contract != source.work.rule {
        return Err(invalid());
    }
    // Logical identity excludes the carrier, inclusion time and alternate valid
    // replacement signatures. All confirmations of this same immutable work count once.
    let selection = crate::palw_minimal_review_v1::digest(
        b"MISAKA/PALW/MinimalGC2/confirmed-work-selection/v1",
        &(terms.profile, terms.registration_set, source.work, source.subject, approval.work),
    );
    Ok((source, selection))
}

pub(super) fn read_receipt(route: &PalwKernelRouteStateV1, work: Hash64, row: &DatedReceipt)
    -> io::Result<SelectedCertificationReceipt> {
    let ((source, selection), window) = minimal_review::with_route_reads(route, || {
        let selected = parts(route, row.original)?;
        let (_, window) = court6h::confirmed_pair_from_route(route, row.original)?.ok_or_else(invalid)?;
        Ok::<_, io::Error>((selected, window))
    })?;
    if row.version != MINIMAL_RECEIPT_VERSION || row.accepted == Hash64::default()
        || row.selection != selection || row.attempt != source.subject.attempt
        || source.subject.work_key != work || row.daa < window.opened.daa_score
        || decode::<Hash64>(route, key(ATTEMPT, row.attempt))? != Some(work) {
        return Err(invalid());
    }
    Ok(SelectedCertificationReceipt {
        original: row.original, attempt: row.attempt, selection,
        certificate: source.subject.certificate_id(selection).map_err(|_| invalid())?,
        execution_anchor: source.work.execution_anchor,
        weight_le: work_weight(&source.work.ticket_target, &source.subject.ticket)
            .map_err(|_| invalid())?.to_le_bytes(),
    })
}

impl PalwChainStateV2 {
    pub fn minimal_confirmed_credit(&self, claim: Hash64) -> io::Result<Option<VerifiedMinimalCreditV1>> {
        self.with_final_reads(|| self.confirmed_credit_on_route(claim))
    }

    fn confirmed_credit_on_route(&self, claim: Hash64) -> io::Result<Option<VerifiedMinimalCreditV1>> {
        if !self.fast_final_contract_exists(claim)? || !self.fast_final_confirmation_allowed(claim)? {
            return Ok(None);
        }
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        let (source, _) = parts(route, claim)?;
        let Some(raw) = route.aux.get(&(TABLE, key(WORK, source.subject.work_key))) else { return Ok(None) };
        let StoredReceipt::Dated(row) = StoredReceipt::decode(raw)? else { return Err(invalid()) };
        if row.original != claim { return Err(invalid()); }
        let receipt = read_receipt(route, source.subject.work_key, &row)?;
        if self.qf1_has_valid_refutation(claim)
            || self.gc2_consensus_fault_receipt(source.work.protocol_profile)?.is_some() {
            return Ok(None);
        }
        Ok(Some(VerifiedMinimalCreditV1 {
            receipt, work: source.work, subject: source.subject,
            original_block: source.original_block, history_block: row.accepted,
        }))
    }
}

/// The sweep prepares the write before mutating the selected state. No
/// borrowed approval survives that boundary. Only the exact terminal and
/// public window checked by the sweep may precede the dated receipt.
pub(in crate::palw_state_v2) struct CreditWrite {
    close: court6h::VerifiedClose,
    action: Action,
}

enum Action {
    Pending,
    Existing,
    Insert(Hash64, DatedReceipt),
}

impl CreditWrite {
    pub(in crate::palw_state_v2) fn apply(self, b: &mut TransitionBuilder<'_>) -> Result<bool, PalwStateV2Error> {
        self.close.check_written(&b.state)?;
        match self.action {
            Action::Pending => Ok(false),
            Action::Existing => Ok(true),
            Action::Insert(work, dated) => {
                b.write_kernel_row_encoded_v1(TABLE, &key(WORK, work), Some(&dated))?;
                b.write_kernel_row_encoded_v1(TABLE, &key(ATTEMPT, dated.attempt), Some(&work))?;
                Ok(true)
            }
        }
    }
}

pub(in crate::palw_state_v2) fn prepare_closed(
    b: &TransitionBuilder<'_>, point: &PalwBlockContextV2, close: court6h::VerifiedClose,
) -> Result<CreditWrite, PalwStateV2Error> {
    let bad = || PalwStateV2Error::DeltaMismatch("invalid minimal Court-confirmed credit");
    let claim = close.claim();
    let window = close.window();
    let plan = |action| Ok(CreditWrite { close, action });
    let route = b.state.kernel_route.as_ref().ok_or_else(bad)?;
    let (source, selection) = parts(route, claim).map_err(|_| bad())?;
    let work = source.subject.work_key;
    if let Some((receipt, _)) = work_with_point(route, work).map_err(|_| bad())? {
        return if receipt.original == claim && receipt.selection == selection { plan(Action::Existing) } else { Err(bad()) };
    }
    // A profile-wide safety hold must not leave a new receipt that its
    // publication and replay readers would reject. Retain the obligation.
    if b.state.gc2_consensus_fault_receipt(source.work.protocol_profile).map_err(|_| bad())?.is_some() {
        return plan(Action::Pending);
    }
    let profile = gc2_protocol_profile::read(route).map_err(|_| bad())?.ok_or_else(bad)?;
    if point.block == Hash64::default() || point.daa_score < profile.manifest.activation_daa
        || point.daa_score < window.opened.daa_score {
        return Err(bad());
    }
    let reserved = b.extras.gc2_selected_frames.len()
        .checked_add(usize::from(b.extras.gc2_selected_certification.is_some())).ok_or_else(bad)?;
    let written = b.entries.iter().filter(|entry| matches!(entry,
        PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old: None, new: Some(_), .. }
            if key.starts_with(WORK))).count();
    if reserved.checked_add(written).ok_or_else(bad)? >= usize::from(profile.manifest.certification.max_certificates_per_block) {
        return plan(Action::Pending);
    }
    if route.aux.contains_key(&(TABLE, key(ATTEMPT, source.subject.attempt))) { return Err(bad()) }
    let dated = DatedReceipt {
        version: MINIMAL_RECEIPT_VERSION, original: claim, attempt: source.subject.attempt,
        selection, accepted: point.block, daa: point.daa_score,
    };
    plan(Action::Insert(work, dated))
}

impl PalwChainStateV2 {
    /// Prepare publication from this exact successful native fold. The DB owner
    /// commits the envelope with the same PALW/UTXO batch; templates publish none.
    pub fn minimal_confirmed_credit_change(&self, entry: &PalwDeltaEntryV2, point: PalwBlockContextV2)
        -> io::Result<Option<VerifiedMinimalCreditV1>> {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old: None, new: Some(raw) } = entry
            else { return Ok(None) };
        let Some(work) = k.strip_prefix(WORK) else { return Ok(None) };
        let StoredReceipt::Dated(row) = StoredReceipt::decode(raw)? else { return Ok(None) };
        if row.version != MINIMAL_RECEIPT_VERSION { return Ok(None) }
        let work = Hash64::from_bytes(work.try_into().map_err(|_| invalid())?);
        if self.last_point().copied() != Some(point) || row.accepted != point.block || row.daa != point.daa_score
            || self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, k.clone()))) != Some(raw) {
            return Err(invalid());
        }
        let token = self.minimal_confirmed_credit(row.original)?.ok_or_else(invalid)?;
        if token.subject.work_key != work { return Err(invalid()) }
        Ok(Some(token))
    }
}
