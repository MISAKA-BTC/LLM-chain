//! Selected-branch observations of authenticated Gate C receipts. The
//! global security index separately consumes authenticated certificates
//! from bounded gossip or history with their original execution context.
use super::{
    PalwBlockContextV2, PalwChainStateV2, PalwDeltaEntryV2, PalwStateV2Error, TransitionBuilder,
    gc2_protocol_profile,
    gc2_original_receipt::read_opening,
    qf1_terminal_court::TABLE,
};
use crate::{
    Hash64,
    palw_gc2::{attestation::VerifiedSelectedReceipt, work_weight},
    palw_kernel_route_v1::PalwKernelRouteStateV1,
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io;

mod minimal;
pub use minimal::VerifiedMinimalCreditV1;
pub(super) use minimal::{prepare_closed, CreditWrite};
pub(super) const MINIMAL_RECEIPT_VERSION: u16 = 4;

pub(super) const WORK: &[u8] = b"gc2/observed-certificate/v1/";
pub(super) const ATTEMPT: &[u8] = b"gc2/observed-attempt/v1/";

/// A branch-local observation. Exact carrier, verifying subset and arrival
/// order are excluded from this logical identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct SelectedCertificationReceipt {
    pub original: Hash64,
    pub attempt: Hash64,
    pub selection: Hash64,
    pub certificate: Hash64,
    pub execution_anchor: Hash64,
    pub weight_le: [u8; 64],
}

fn key(prefix: &[u8], id: Hash64) -> Vec<u8> {
    [prefix, id.as_byte_slice()].concat()
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid GC2 selected certification receipt")
}

fn decode<T: BorshDeserialize>(route: &PalwKernelRouteStateV1, key: Vec<u8>) -> io::Result<Option<T>> {
    route.aux.get(&(TABLE, key)).map(|raw| borsh::from_slice(raw)).transpose()
}

type AcceptedPoint = (Hash64, u64);

// The selected Original already authenticates the execution anchor and work
// weight. Re-derive them for v3, so the dated receipt fits the old stock.
#[derive(Clone, Copy, BorshDeserialize, BorshSerialize)]
pub(super) struct DatedReceipt {
    version: u16,
    original: Hash64,
    attempt: Hash64,
    selection: Hash64,
    accepted: Hash64,
    daa: u64,
}

enum StoredReceipt {
    Legacy(SelectedCertificationReceipt),
    Dated(DatedReceipt),
}

impl StoredReceipt {
    fn decode(raw: &[u8]) -> io::Result<Self> {
        use crate::palw_gc2::registration::{DATED_CERTIFICATE_BYTES, TRACE_RETENTION_VERSION};
        match raw.len() {
            384 => Ok(Self::Legacy(borsh::from_slice(raw)?)),
            DATED_CERTIFICATE_BYTES => {
                let point: DatedReceipt = borsh::from_slice(raw)?;
                if !matches!(point.version, TRACE_RETENTION_VERSION | MINIMAL_RECEIPT_VERSION)
                    || point.accepted == Hash64::default() {
                    return Err(invalid());
                }
                Ok(Self::Dated(point))
            }
            _ => Err(invalid()),
        }
    }

    fn owners(&self) -> (Hash64, Hash64) {
        match self {
            Self::Legacy(r) => (r.original, r.attempt),
            Self::Dated(r) => (r.original, r.attempt),
        }
    }
}

/// Dispatch only. The owning reader authenticates the complete Original.
fn registration_version(route: &PalwKernelRouteStateV1, claim: Hash64) -> io::Result<Option<u16>> {
    use super::gc2_original_receipt::SOURCE_PREFIX;
    let Some(raw) = route.aux.get(&(TABLE, key(SOURCE_PREFIX, claim))) else { return Ok(None) };
    let (version, _) = raw.split_first_chunk::<2>().ok_or_else(invalid)?;
    Ok(Some(u16::from_le_bytes(*version)))
}

pub(super) fn trace_contract_source(route: &PalwKernelRouteStateV1, claim: Hash64)
    -> io::Result<Option<super::gc2_original_receipt::OriginalSource>>
{
    use crate::palw_gc2::registration::TRACE_RETENTION_VERSION;
    if registration_version(route, claim)? != Some(TRACE_RETENTION_VERSION) { return Ok(None); }
    super::gc2_original_receipt::read_source(route, claim)
}

pub(super) fn work_with_point(route: &PalwKernelRouteStateV1, work: Hash64)
    -> io::Result<Option<(SelectedCertificationReceipt, Option<AcceptedPoint>)>>
{
    let Some(raw) = route.aux.get(&(TABLE, key(WORK, work))) else { return Ok(None) };
    let stored = StoredReceipt::decode(raw)?;
    if let StoredReceipt::Dated(row) = &stored {
        if row.version == MINIMAL_RECEIPT_VERSION {
            return minimal::read_receipt(route, work, row).map(|receipt| Some((receipt, Some((row.accepted, row.daa)))));
        }
    }
    let (original, _) = stored.owners();
    let version = registration_version(route, original)?.ok_or_else(invalid)?;
    if !legacy_registration(version) || super::court6h::cycle_terms_from_route(route, original)?.is_some() {
        return Err(invalid()); // new review contracts never acquire a legacy P2 receipt
    }
    let opening = read_opening(route, original)?.ok_or_else(invalid)?;
    let profile = gc2_protocol_profile::read(route)?.ok_or_else(invalid)?;
    let weight = work_weight(&opening.work.ticket_target, &opening.subject.ticket).map_err(|_| invalid())?.to_le_bytes();
    let (receipt, point) = match stored {
        StoredReceipt::Legacy(receipt) => (receipt, None),
        StoredReceipt::Dated(r) => (SelectedCertificationReceipt{
            original: r.original, attempt: r.attempt, selection: r.selection,
            certificate: opening.subject.certificate_id(r.selection).map_err(|_| invalid())?,
            execution_anchor: opening.work.execution_anchor, weight_le: weight,
        }, Some((r.accepted, r.daa))),
    };
    if !profile.matches_work(&opening.work)?
        || opening.subject.work_key != work
        || opening.subject.attempt != receipt.attempt
        || opening.work.execution_anchor != receipt.execution_anchor
        || opening.subject.certificate_id(receipt.selection).map_err(|_| invalid())? != receipt.certificate
        || weight != receipt.weight_le
        || decode::<Hash64>(route, key(ATTEMPT, receipt.attempt))? != Some(work)
    {
        return Err(invalid());
    }
    if (version == crate::palw_gc2::registration::TRACE_RETENTION_VERSION) != point.is_some() {
        return Err(invalid());
    }
    if let Some((_, daa)) = point {
        let source = super::gc2_original_receipt::read_source(route, original)?.ok_or_else(invalid)?;
        if !(source.open_daa..source.deadline).contains(&daa) { return Err(invalid()); }
    }
    Ok(Some((receipt, point)))
}

pub(super) fn checked_work(route: &PalwKernelRouteStateV1, work: Hash64) -> io::Result<Option<SelectedCertificationReceipt>> {
    Ok(work_with_point(route, work)?.map(|(receipt, _)| receipt))
}

pub(super) fn validate_snapshot(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    // Each authenticated Original fixes a single Work and attempt. Both
    // codecs check the exact reverse key, so two Work rows cannot share
    // either an attempt or an Original. Count the entire reverse namespace
    // to reject orphans without replaying every source and approval twice.
    let mut count = 0usize;
    for ((_, row), _) in route.aux.range((TABLE, WORK.to_vec())..)
        .take_while(|((table, row), _)| *table == TABLE && row.starts_with(WORK))
    {
        let work = Hash64::from_bytes(row[WORK.len()..].try_into().map_err(|_| invalid())?);
        checked_work(route, work)?.ok_or_else(invalid)?;
        count += 1;
    }
    check_attempt_count(route, count)
}

fn check_attempt_count(route: &PalwKernelRouteStateV1, count: usize) -> io::Result<()> {
    let attempts = route.aux.range((TABLE, ATTEMPT.to_vec())..)
        .take_while(|((table, row), _)| *table == TABLE && row.starts_with(ATTEMPT))
        .take(count.saturating_add(1)).count();
    if attempts != count { return Err(invalid()); }
    Ok(())
}

/// Reversible journals carry an immutable pair. Verify this before replay so
/// a truncated journal cannot install one side of the uniqueness index.
pub(super) fn delta_receipts(state:&PalwChainStateV2,entries:&[PalwDeltaEntryV2])
    -> Result<crate::palw_native_resource_v1::NativeRetainedV1<Vec<(Hash64,Hash64)>>,PalwStateV2Error> {
    use crate::palw_native_resource_v1::{NativeRetainedV1,reserve_native_pending_requests_v1};
    let bad=||PalwStateV2Error::DeltaMismatch("invalid GC2 selected certificate journal pair");
    let is_work=|entry:&&PalwDeltaEntryV2| matches!(entry,PalwDeltaEntryV2::KernelRouteRow{table:TABLE,key,..} if key.starts_with(WORK));
    let n=entries.iter().filter(is_work).count();
    let attempts=entries.iter().filter(|entry|matches!(entry,PalwDeltaEntryV2::KernelRouteRow{table:TABLE,key,..} if key.starts_with(ATTEMPT))).count();
    if n!=attempts {return Err(bad());}
    if n==0 {return Ok(NativeRetainedV1::from_owner_reserved_v1(Vec::new(),None));}
    let manifest=state.gc2_protocol_manifest().map_err(|_|bad())?.ok_or_else(bad)?;
    if n>usize::from(manifest.certification.max_certificates_per_block){return Err(bad());}
    let bytes=n.checked_mul(320).ok_or_else(bad)?;
    let owner=reserve_native_pending_requests_v1(bytes as u64).map_err(PalwStateV2Error::NativeResource)?;
    let mut works=Vec::with_capacity(n); let mut indices=Vec::with_capacity(n);
    for entry in entries {
        let PalwDeltaEntryV2::KernelRouteRow{table:TABLE,key,old,new}=entry else {continue;};
        if let Some(raw_work)=key.strip_prefix(WORK){
            let (None,Some(raw))=(old,new) else{return Err(bad());};
            let work=Hash64::from_bytes(raw_work.try_into().map_err(|_|bad())?);
            let stored = StoredReceipt::decode(raw).map_err(|_|bad())?;
            let (original, attempt) = stored.owners();
            works.push((work, attempt, original));
        } else if let Some(raw_attempt)=key.strip_prefix(ATTEMPT){
            let (None,Some(raw))=(old,new) else{return Err(bad());};
            let attempt=Hash64::from_bytes(raw_attempt.try_into().map_err(|_|bad())?);
            let work:Hash64=borsh::from_slice(raw).map_err(|_|bad())?;
            indices.push((work,attempt));
        }
    }
    // Fail before applying either half of a duplicated Claim, including
    // attempts to relabel it as a second Work in the same journal.
    works.sort_unstable_by_key(|(_, _, original)| *original);
    if works.windows(2).any(|rows| rows[0].2 == rows[1].2) { return Err(bad()); }
    works.sort_unstable();indices.sort_unstable();
    if works.windows(2).any(|w|w[0].0==w[1].0) || !works.iter().map(|&(work,attempt,_)|(work,attempt)).eq(indices.iter().copied()){
        return Err(bad());
    }
    indices.sort_unstable_by_key(|(_,attempt)|*attempt);
    if indices.windows(2).any(|rows|rows[0].1==rows[1].1) {return Err(bad());}
    // Reuse the second vector's accounted storage for the replay dispatch.
    for (pair,(work,_,original)) in indices.iter_mut().zip(works) { *pair=(work,original); }
    Ok(NativeRetainedV1::from_owner_reserved_v1(indices,owner))
}

pub(super) fn verify_replay_parent(state: &PalwChainStateV2, original: Hash64) -> Result<(), PalwStateV2Error> {
    let invalid = || PalwStateV2Error::DeltaMismatch("GC2 certification journal has no parent Original and G14");
    let route = state.kernel_route.as_ref().ok_or_else(invalid)?;
    if state.fast_final_contract_exists(original).map_err(|_| invalid())? {
        state.verified_minimal_approval(original).map_err(|_| invalid())?.ok_or_else(invalid)?;
        state.gc2_original_source(original).map_err(|_| invalid())?.ok_or_else(invalid)?;
        return Ok(());
    }
    if super::qf1_terminal_court::selected_v3::split_refuted(route, original)? {
        return Err(invalid());
    }
    read_opening(route, original).map_err(|_| invalid())?.ok_or_else(invalid)?;
    let source = super::gc2_original_receipt::read_source(route, original).map_err(|_| invalid())?.ok_or_else(invalid)?;
    if crate::palw_gc2::registration::funds_court_fault(source.version) {
        super::gc2_fault_receipt::check_live_allowance(state, &source)?;
    }
    Ok(())
}

pub(super) fn verify_replayed_receipt(state: &PalwChainStateV2, work: Hash64, point: PalwBlockContextV2) -> Result<(), PalwStateV2Error> {
    let invalid = || PalwStateV2Error::DeltaMismatch("GC2 selected certification violates branch state");
    let route = state.kernel_route.as_ref().ok_or_else(invalid)?;
    let (receipt, first) = work_with_point(route, work).map_err(|_| invalid())?.ok_or_else(invalid)?;
    if first.is_some_and(|at| at != (point.block, point.daa_score)) { return Err(invalid()); }
    super::court6h::check_replayed_certification(state, receipt.original).map_err(|_| invalid())?;
    let daa = point.daa_score;
    let profile = gc2_protocol_profile::read(route).map_err(|_| invalid())?.ok_or_else(invalid)?;
    if daa < profile.manifest.activation_daa || state.qf1_has_valid_refutation(receipt.original)
        || state.gc2_consensus_fault_receipt(profile.id().map_err(|_| invalid())?).map_err(|_| invalid())?.is_some()
    {
        return Err(invalid());
    }
    Ok(())
}

/// Local expiry only becomes eligible after the first *accepted* threshold
/// certificate. The signed Original deadline also bounds every Gate C round.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Gc2TraceRetention {
    pub registration_version: u16,
    pub activation_daa: u64,
    pub width_daa: u64,
    pub certified_block: Option<Hash64>,
    pub certified_daa: Option<u64>,
    pub until_exclusive_daa: Option<u64>,
    pub original_deadline_exclusive_daa: u64,
    pub clock_holds: bool,
}

impl PalwChainStateV2 {
    pub fn gc2_trace_retention(&self, claim: Hash64, now: u64) -> io::Result<Option<Gc2TraceRetention>> {
        use crate::palw_gc2::registration::trace_retention_policy;
        // New minimal contracts retain material under their authenticated public
        // window and unresolved duties, never the earlier P2 certificate clock.
        if self.fast_final_contract_exists(claim)? { return Ok(None); }
        let Some(route) = self.kernel_route.as_ref() else { return Ok(None) };
        let Some(source) = trace_contract_source(route, claim)? else { return Ok(None) };
        let policy = trace_retention_policy(source.work.protocol_profile, source.open_daa).ok_or_else(invalid)?;
        let certified = work_with_point(route, source.subject.work_key)?
            .map(|(receipt, at)| {
                if receipt.original != claim || receipt.attempt != source.subject.attempt {
                    return Err(invalid());
                }
                at.ok_or_else(invalid)
            }).transpose()?;
        let until = certified.map(|(_, daa)| policy.until_exclusive(daa).ok_or_else(invalid)).transpose()?;
        // Absence before the original Gate C deadline is pending. After expiry
        // the existing Court, responsible lot, outstanding award and supply
        // readers still decide whether the material can actually be released.
        let holds = now < until.unwrap_or(source.deadline);
        Ok(Some(Gc2TraceRetention {
            registration_version: source.version, activation_daa: policy.from_daa,
            width_daa: policy.width_daa, certified_block: certified.map(|p| p.0),
            certified_daa: certified.map(|p| p.1), until_exclusive_daa: until,
            original_deadline_exclusive_daa: source.deadline, clock_holds: holds,
        }))
    }

    /// The journal is historical. A selected receipt can remain present while
    /// a timely case or a subsequent ruling prevents new economic effects.
    pub(super) fn gc2_confirmation_receipt(&self, work: Hash64) -> io::Result<Option<SelectedCertificationReceipt>> {
        self.with_final_reads(|| {
            let Some(row) = self.gc2_selected_certification_receipt(work)? else { return Ok(None) };
            Ok(self.qf1_confirmation_clear(row.original)?.then_some(row))
        })
    }

    /// A bounded lower bound on protected work for deterministic coinbase
    /// admission. Missing rows can only delay a release. Never consult the
    /// local certificate archive while validating a historical transaction.
    pub fn market_selected_weights_v1(&self, profile: crate::palw_gc2::profile::Gc2Profile)
        -> io::Result<Option<std::collections::BTreeMap<Hash64, kaspa_math::Uint512>>> {
        use kaspa_math::Uint512;
        self.check_gc2_protocol_profile(Some(profile))?;
        if self.gc2_consensus_fault_receipt(profile.id())?.is_some() { return Ok(None); }
        let Some(route) = &self.kernel_route else { return Ok(None) };
        let mut weights = std::collections::BTreeMap::new();
        let rows = route.aux.range((TABLE, WORK.to_vec())..)
            .take_while(|((table, row), _)| *table == TABLE && row.starts_with(WORK))
            .take(profile.manifest().history.max_parent_reads as usize);
        for ((_, key), _) in rows {
            let work = Hash64::from_bytes(key[WORK.len()..].try_into().map_err(|_| invalid())?);
            let Some(receipt) = self.gc2_confirmation_receipt(work)? else { continue };
            let weight = Uint512::from_le_bytes(receipt.weight_le);
            if weight == Uint512::ZERO { continue; }
            let total = weights.entry(receipt.execution_anchor).or_insert(Uint512::ZERO);
            let (sum, overflow) = total.overflowing_add(weight);
            if overflow { return Err(invalid()); }
            *total = sum;
        }
        Ok(Some(weights))
    }

    /// Only compare two immutable views. The archived index may additionally
    /// contain authenticated observations from displaced branches or gossip.
    pub fn check_selected_gc2_credit_coverage_v1(
        &self,
        profile: crate::palw_gc2::profile::Gc2Profile,
        observed: &crate::palw_gc2::credit::observed::ObservedCreditIndex,
    ) -> io::Result<()> {
        self.check_gc2_protocol_profile(Some(profile))?;
        if profile.id() != observed.profile() { return Err(invalid()); }
        let index = observed.checked_index().map_err(|_| invalid())?;
        let Some(route) = &self.kernel_route else { return Ok(()) };
        let mut selected = 0usize;
        for ((_, row), _) in route.aux.range((TABLE, WORK.to_vec())..)
            .take_while(|((table, row), _)| *table == TABLE && row.starts_with(WORK))
        {
            let work = Hash64::from_bytes(row[WORK.len()..].try_into().map_err(|_| invalid())?);
            let receipt = checked_work(route, work)?.ok_or_else(invalid)?;
            if selected >= observed.len() || !index.covers_selected(work, &receipt) {
                return Err(io::Error::new(io::ErrorKind::WouldBlock,
                    "GC2 authenticated history does not cover selected credit"));
            }
            selected += 1;
        }
        check_attempt_count(route, selected)
    }

    pub fn gc2_selected_certification_receipt(&self, work: Hash64) -> io::Result<Option<SelectedCertificationReceipt>> {
        let Some(route) = &self.kernel_route else { return Ok(None) };
        checked_work(route, work)
    }
}

fn legacy_registration(version: u16) -> bool {
    use crate::palw_gc2::registration::{FAULT_STOCK_VERSION, TRACE_RETENTION_VERSION};
    matches!(version, 1 | FAULT_STOCK_VERSION | TRACE_RETENTION_VERSION)
}

/// A selected Gate C publication can only consume the threshold from the
/// accepted legacy registration. The single independent replay of a minimal
/// Job is never a quorum certificate, even if a Court row is missing.
fn legacy_publication_allowed(
    source: &super::gc2_original_receipt::OriginalSource,
    rules: &crate::palw_gc2::profile::CertificationRules,
    approved: u16,
    daa: u64,
) -> bool {
    use crate::palw_gc2::attestation::Threshold;
    legacy_registration(source.version)
        && (source.open_daa..source.deadline).contains(&daa)
        && Threshold::new(rules.faults, rules.max_positions)
            .is_ok_and(|threshold| (threshold.approvals()..=threshold.seats()).contains(&approved))
}

/// Called from the ordinary state transition after the context's Court
/// updates. The original and G14 approval must exist in the prior branch.
/// The receipt writer never derives authorization from a legacy row.
pub(super) fn fold(
    builder: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    point: PalwBlockContextV2,
    accepted: &VerifiedSelectedReceipt,
) -> Result<(), PalwStateV2Error> {
    let mismatch = || PalwStateV2Error::DeltaMismatch("GC2 selected certificate disagrees with selected Original, profile or transition");
    let (selected_parent, accepted_daa) = accepted.transition();
    let original = accepted.original();
    let certificate = accepted.certificate();
    super::court6h::check_new_certification(builder, &point, original)?;
    if builder.state.fast_final_contract_exists(original).map_err(|_| mismatch())? {
        return Err(mismatch()); // only the native minimal Court owner writes version 4
    }
    if parent.last_point().map(|point| point.block) != Some(selected_parent)
        || point.daa_score != accepted_daa
        || builder.state.qf1_has_valid_refutation(original)
    {
        return Err(mismatch());
    }
    let route = parent.kernel_route.as_ref().ok_or_else(mismatch)?;
    if super::qf1_terminal_court::selected_v3::split_refuted(route, original)? {
        return Err(mismatch());
    }
    let opening = read_opening(route, original).map_err(|_| mismatch())?.ok_or_else(mismatch)?;
    let profile = gc2_protocol_profile::read(route).map_err(|_| mismatch())?.ok_or_else(mismatch)?;
    if builder.state.gc2_consensus_fault_receipt(opening.work.protocol_profile).map_err(|_| mismatch())?.is_some()
        || point.daa_score < profile.manifest.activation_daa
        || !profile.matches_work(&opening.work).map_err(|_| mismatch())?
        || accepted.g14_approval() != opening.g14_approval
        || !certificate.binds_original(&opening.work, &opening.subject).map_err(|_| mismatch())?
    {
        return Err(mismatch());
    }

    let work = opening.subject.work_key;
    let receipt = SelectedCertificationReceipt {
        original,
        attempt: opening.subject.attempt,
        selection: certificate.selection_id(),
        certificate: certificate.certificate_id(),
        execution_anchor: opening.work.execution_anchor,
        weight_le: work_weight(&opening.work.ticket_target, &opening.subject.ticket).map_err(|_| mismatch())?.to_le_bytes(),
    };
    // Recheck indexes on the builder, so a later writer in this transition
    // cannot overwrite an occupied WorkKey or AttemptContextKey.
    let route = builder.state.kernel_route.as_ref().ok_or_else(mismatch)?;
    if let Some(previous) = checked_work(route, work).map_err(|_| mismatch())? {
        return if previous == receipt { Ok(()) } else { Err(mismatch()) };
    }
    let source = super::gc2_original_receipt::read_source(route, original).map_err(|_| mismatch())?.ok_or_else(mismatch)?;
    if source.work != opening.work || source.subject != opening.subject || source.original_block != opening.original_block
        || !legacy_publication_allowed(&source, &profile.manifest.certification, certificate.approved_positions(), accepted_daa)
    {
        return Err(mismatch());
    }
    if crate::palw_gc2::registration::funds_court_fault(source.version) {
        super::gc2_fault_receipt::check_live_allowance(parent, &source)?;
        super::gc2_fault_receipt::check_live_allowance(&builder.state, &source)?;
    }
    let attempt = key(ATTEMPT, receipt.attempt);
    if route.aux.contains_key(&(TABLE, attempt.clone())) {
        return Err(mismatch());
    }
    if source.version == crate::palw_gc2::registration::TRACE_RETENTION_VERSION {
        // Only the first verified threshold certificate writes this clock. The
        // duplicate path above preserves it across other valid signer subsets.
        let dated = DatedReceipt { version: source.version, original, attempt: receipt.attempt,
            selection: receipt.selection, accepted: point.block, daa: point.daa_score };
        builder.write_kernel_row_encoded_v1(TABLE, &key(WORK, work), Some(&dated))?;
    } else {
        builder.write_kernel_row_encoded_v1(TABLE, &key(WORK, work), Some(&receipt))?;
    }
    builder.write_kernel_row_encoded_v1(TABLE, &attempt, Some(&work))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::params::palw_t12_shipped_params,
        palw_gc2::{attestation::tests::verified_selected_receipt_from_original, profile::fixture_profile},
        palw_state_v2::gc2_dealer_reader::{DealerProfile, PROFILE_KEY},
        palw_kernel_route_v1::palw_kernel_route_policy_v1,
        palw_mode_v2::PalwConsensusMode,
        palw_state_v2::{PalwStateDeltaV2, PalwTransitionExtrasV1, apply_delta_v2, gc2_original_receipt::OriginalOpening, revert_delta_v2},
    };

    #[test]
    fn compact_trace_clock_has_exact_wire_extent_and_keeps_original_owners() {
        use crate::palw_gc2::registration::{TRACE_RETENTION_VERSION, DATED_CERTIFICATE_BYTES};
        let h = Hash64::from_u64_word;
        let dated = DatedReceipt { version: TRACE_RETENTION_VERSION, original: h(1), attempt: h(2),
            selection: h(3), accepted: h(4), daa: 98 };
        let raw = borsh::to_vec(&dated).unwrap();
        assert_eq!(raw.len(), DATED_CERTIFICATE_BYTES);
        assert!(DATED_CERTIFICATE_BYTES < 384);
        assert_eq!(StoredReceipt::decode(&raw).unwrap().owners(), (h(1), h(2)));
        match StoredReceipt::decode(&raw).unwrap() {
            StoredReceipt::Dated(checked) => assert_eq!((checked.accepted, checked.daa), (h(4), 98)),
            _ => panic!("unexpected legacy receipt"),
        }
        assert!(StoredReceipt::decode(&raw[..raw.len() - 1]).is_err());
        assert!(StoredReceipt::decode(&borsh::to_vec(&DatedReceipt { accepted: Hash64::default(), ..dated }).unwrap()).is_err());
        assert!(StoredReceipt::decode(&borsh::to_vec(&DatedReceipt { version: 2, ..dated }).unwrap()).is_err());
    }

    #[test]
    fn gc2_selected_publication_reorg_keeps_observed_head_and_reverts_economic_receipt() {
        publication_reorg(Hash64::from_u64_word(42), false);
    }

    #[cfg(feature = "private-integration-config")]
    #[test]
    fn certified_trace_uses_first_threshold_block_across_repost_snapshot_and_reorg() {
        publication_reorg(Hash64::from_u64_word(92307), true);
    }

    fn publication_reorg(bootstrap: Hash64, dated: bool) {
        use crate::palw_gc2::{certificate::CertificateEnvelope,
            credit::observed::ObservedCreditIndex,header::{PinnedGc2Header,SecurityParentFold,finalize_template,select_certified_head},
            order::effective_acceptance_order,profile::fixture_profile_p2};
        use crate::{acceptance_data::{AcceptedTxEntry,MergesetBlockAcceptanceData},header::{Header,GC2_HEADER_VERSION}};
        let h=Hash64::from_u64_word;
        let p=fixture_profile_p2(bootstrap);
        let order=effective_acceptance_order(p,bootstrap,&[bootstrap],|_|Ok::<_,()>(None),|_,_|Ok(Some(false))).unwrap();
        let acceptance=[MergesetBlockAcceptanceData{block_hash:bootstrap,accepted_transactions:vec![
            AcceptedTxEntry{transaction_id:h(43),index_within_block:0},
        ]}];
        let fold_source=SecurityParentFold{order:&order,parent_palw_commitment:h(8),utxo_commitment:h(12),acceptance:&acceptance};
        let mut header=Header::new_finalized(GC2_HEADER_VERSION,vec![vec![bootstrap]].try_into().unwrap(),
            h(10),h(11),h(12),100,0x207fffff,3,crate::palw_heartbeat_v1::PALW_HEARTBEAT_ALGO_ID,20,0u64.into(),20,h(13)).with_palw_state_root(h(8));
        finalize_template(p,&mut header,&fold_source).unwrap();
        let link=PinnedGc2Header::read(p,&header,header.hash).unwrap().bind_accepted_fold(&fold_source).unwrap();
        let read=|id|Ok::<_,()>((id==link.block()).then_some(link));
        let (mut parent,source,opening)=selected_opening(p,link.block(),link.effective_order());
        let claim=source.subject.original_id;
        let original_key=[super::super::gc2_original_receipt::PREFIX,claim.as_byte_slice()].concat();
        parent.kernel_route.as_mut().unwrap().aux.insert((TABLE,original_key),borsh::to_vec(&opening).unwrap());
        let params=palw_t12_shipped_params();
        let PalwConsensusMode::ConsensusV2(bundle)=&params.palw_consensus_mode else{panic!("expected consensus v2")};
        let point=PalwBlockContextV2{block:h(900),daa_score:110,blue_score:110,subsidy:0};
        let mut observed=ObservedCreditIndex::new(p).unwrap();
        assert_eq!(select_certified_head(p,observed.checked_index().unwrap(),read).unwrap().anchor,bootstrap);
        super::super::gc2_panel_v2::signed_fixture::selected(&parent,&bundle.state,&source,opening.g14_approval,point,
          |booked,child,delta,_,assignment,saved|{
            let parent_id=booked.last_point().unwrap().block;
            for (i,raw) in saved.iter().enumerate(){
                let wire=CertificateEnvelope::read(p,raw).unwrap();
                assert!(wire.selected_publication_v1(p,assignment,parent_id,122).is_err());
                let (selected,panel,archived)=wire.selected_publication_v1(p,assignment,parent_id,110).unwrap();
                assert!(panel.is_some());assert_eq!(archived.bytes(),raw.as_slice());
                assert_eq!(selected.certificate().certificate_id(),archived.certificate().certificate_id());
                assert_eq!(observed.observe(&archived).unwrap(),i==0);
            }
            assert_eq!(apply_delta_v2(booked,delta,&bundle.state).unwrap().state_root(),child.state_root());
            let work=source.subject.work_key;
            let receipt=child.gc2_selected_certification_receipt(work).unwrap().unwrap();
            use super::super::moe3_award::gc2_confirmation::retained_confirmation;
            // A selected receipt may be observed in this candidate. Only the
            // next edge can use it, and a timely case suspends new effects.
            assert_eq!(retained_confirmation(booked, child, work).unwrap(), None);
            let mut next = child.clone();
            assert_eq!(retained_confirmation(child, &next, work).unwrap(), Some(receipt));
            let status = (TABLE, super::super::qf1_terminal_court::key(b'O', claim.as_byte_slice()));
            next.kernel_route.as_mut().unwrap().aux.insert(status.clone(), borsh::to_vec(&(1u32, false)).unwrap());
            assert_eq!(retained_confirmation(child, &next, work).unwrap(), None);
            assert_eq!(next.gc2_selected_certification_receipt(work).unwrap(), Some(receipt));
            next.kernel_route.as_mut().unwrap().aux.insert(status.clone(), borsh::to_vec(&(0u32, true)).unwrap());
            assert_eq!(retained_confirmation(child, &next, work).unwrap(), None);
            next.kernel_route.as_mut().unwrap().aux.insert(status, vec![255]);
            assert!(retained_confirmation(child, &next, work).is_err());
            child.check_selected_gc2_credit_coverage_v1(p, &observed).unwrap();
            let empty = ObservedCreditIndex::new(p).unwrap();
            assert_eq!(child.check_selected_gc2_credit_coverage_v1(p, &empty).unwrap_err().kind(), io::ErrorKind::WouldBlock);
            drop(empty);
            if dated {
                let waiting = booked.gc2_trace_retention(claim, 109).unwrap().unwrap();
                assert!(waiting.clock_holds && waiting.certified_block.is_none());
                let window = child.gc2_trace_retention(claim, 121).unwrap().unwrap();
                assert_eq!((window.certified_block, window.certified_daa), (Some(point.block), Some(110)));
                assert_eq!(window.until_exclusive_daa, Some(122));
                assert!(window.clock_holds);
                assert!(!child.gc2_trace_retention(claim, 122).unwrap().unwrap().clock_holds);
                let later = PalwBlockContextV2 { block: h(901), daa_score: 111, blue_score: 111, subsidy: 0 };
                let (repeat, votes, _) = CertificateEnvelope::read(p, &saved[0]).unwrap()
                    .selected_publication_v1(p, assignment, point.block, later.daa_score).unwrap();
                let extras = PalwTransitionExtrasV1::default();
                let mut replay = TransitionBuilder::new(child, &bundle.state, false, false, false, false, &extras);
                fold(&mut replay, child, later, &repeat).unwrap();
                super::super::gc2_panel_v2::fold_evidence(&mut replay, child, later, &repeat, votes.as_ref()).unwrap();
                assert!(replay.entries.is_empty());
                assert_eq!(replay.state.gc2_trace_retention(claim, 121).unwrap(), Some(window));
                let raw = borsh::to_vec(child.kernel_route.as_ref().unwrap()).unwrap();
                let mut reopened: PalwKernelRouteStateV1 = borsh::from_slice(&raw).unwrap();
                validate_snapshot(&reopened).unwrap();
                super::super::gc2_panel_v2::validate_snapshot(&reopened).unwrap();
                let row = reopened.aux.get_mut(&(TABLE, key(WORK, work))).unwrap();
                let mut changed: DatedReceipt = borsh::from_slice(row).unwrap();
                changed.daa += 1;
                *row = borsh::to_vec(&changed).unwrap();
                assert!(super::super::gc2_panel_v2::validate_snapshot(&reopened).is_err());
            } else {
                assert!(child.gc2_trace_retention(claim, 110).unwrap().is_none());
            }
            for raw in saved {
                let wire=CertificateEnvelope::read(p,raw).unwrap();
                assert!(booked.gc2_c1_carrier_needed_v2(booked.last_point().unwrap().block,&wire).unwrap());
                assert!(!child.gc2_c1_carrier_needed_v2(child.last_point().unwrap().block,&wire).unwrap());
            }
            let index=observed.checked_index().unwrap();
            let head=select_certified_head(p,index,read).unwrap();
            assert_eq!(head.anchor,receipt.execution_anchor);
            assert_eq!(index.own(head.anchor).to_le_bytes(),receipt.weight_le);
            assert_eq!(index.confirmation_frontier(head.anchor,bootstrap,p.confirmation_work(),p.manifest().confirmation_depth,128,
                |id|read(id).map(|l|l.map(|l|l.parent()))).unwrap(),bootstrap);
            let detached=revert_delta_v2(child,delta,&bundle.state).unwrap();
            assert!(detached.gc2_selected_certification_receipt(work).unwrap().is_none());
            detached.check_selected_gc2_credit_coverage_v1(p, &observed).unwrap();
            if dated {
                assert_eq!(detached.gc2_trace_retention(claim, 110).unwrap().unwrap().certified_daa, None);
                let restored = apply_delta_v2(&detached, delta, &bundle.state).unwrap();
                assert_eq!(restored.gc2_trace_retention(claim, 110).unwrap().unwrap().certified_daa, Some(110));
            }
            assert_eq!(apply_delta_v2(&detached,delta,&bundle.state).unwrap().state_root(),child.state_root());
            // Rebuild from saved signed frames after the selected branch is gone.
            let mut restored=ObservedCreditIndex::new(p).unwrap();
            for raw in saved.iter().rev(){
                let wire=CertificateEnvelope::read(p,raw).unwrap();
                assert!(detached.gc2_c1_carrier_needed_v2(detached.last_point().unwrap().block,&wire).unwrap());
                restored.observe(&wire.authenticate_observed(p,assignment).unwrap()).unwrap();
            }
            assert_eq!(restored.len(),1);
            let mut reattached = apply_delta_v2(&detached,delta,&bundle.state).unwrap();
            reattached.check_selected_gc2_credit_coverage_v1(p, &restored).unwrap();
            reattached.kernel_route.as_mut().unwrap().aux.insert(
                (TABLE, key(ATTEMPT, h(995))), borsh::to_vec(&work).unwrap());
            assert!(reattached.check_selected_gc2_credit_coverage_v1(p, &restored).is_err());
            // Same count, but the actual reverse key disappeared.
            reattached.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, key(ATTEMPT, receipt.attempt)));
            assert!(reattached.check_selected_gc2_credit_coverage_v1(p, &restored).is_err());
            assert_eq!(restored.checked_index().unwrap().root().unwrap(),index.root().unwrap());
            assert_eq!(select_certified_head(p,restored.checked_index().unwrap(),read).unwrap(),head);
        });
    }

    fn selected_opening(full_profile:crate::palw_gc2::profile::Gc2Profile,anchor:Hash64,order:Hash64)
        ->(PalwChainStateV2,super::super::gc2_original_receipt::OriginalSource, OriginalOpening) {
        let h = Hash64::from_u64_word;
        let parent_block = h(1);
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(41), h(42)), None, Default::default());
        let claim=if full_profile.manifest().version==2 {
            super::super::gc2_panel_v2::signed_fixture::install_original(&mut route,full_profile.manifest(),anchor,8,h(81),h(2),50,order)
        } else {
            super::super::gc2_original_receipt::tests::install_forfeiture_source(&mut route,full_profile.manifest(),anchor,8,h(81),h(2),h(5),50)
        };
        let source = super::super::gc2_original_receipt::read_source(&route, claim).unwrap().unwrap();
        let work = source.work;
        let subject = source.subject;
        let draw = crate::palw_tb1::panel_reply_carrier::PanelReplayDuty {
            chain: work.network_id.as_bytes(), original: claim, original_block: source.original_block,
            certificate: h(30), deadline: source.deadline, duty: h(31).as_bytes(), selected: vec![h(32)],
        };
        route.aux.insert((TABLE, key(b"D", claim)), borsh::to_vec(&draw).unwrap());
        let g14 = super::super::gc2_original_receipt::g14_approval(&source, &draw).unwrap();
        let opening = OriginalOpening { work, subject, original_block: h(2), g14_block: h(3), g14_approval: g14 };
        let profile = DealerProfile {
            genesis: work.genesis_hash,
            network: work.network_id,
            id: full_profile.dealer_id(),
            from_daa: full_profile.manifest().dealer.from_daa,
            max_active_slots: 4,
        };

        route.aux.insert((TABLE, key(b"A", subject.original_id)), borsh::to_vec(&opening.g14_block).unwrap());
        route.aux.insert((TABLE, PROFILE_KEY.to_vec()), borsh::to_vec(&profile).unwrap());
        route.aux.insert((TABLE, gc2_protocol_profile::PROFILE_KEY.to_vec()), borsh::to_vec(&gc2_protocol_profile::ProtocolProfileRow {
            version: 1, manifest: *full_profile.manifest(),
        }).unwrap());
        let mut parent = PalwChainStateV2::genesis();
        parent.last_point = Some(PalwBlockContextV2 { block: parent_block, daa_score: 109, blue_score: 109, subsidy: 0 });
        parent.kernel_route = Some(route);

        (parent,source,opening)
    }
    #[test]
    fn gc2_journal_rejects_relabelled_claim_and_snapshot_rejects_orphan_attempt() {
        let h = Hash64::from_u64_word;
        let (parent, _, _) = selected_opening(fixture_profile(h(42)), h(7), h(9));
        let mut entries = Vec::new();
        for i in 1..=2 {
            let receipt = SelectedCertificationReceipt {
                original: h(10), attempt: h(20+i), selection: h(30), certificate: h(40),
                execution_anchor: h(50), weight_le: [1; 64],
            };
            for (key, raw) in [
                (key(WORK, h(i)), borsh::to_vec(&receipt).unwrap()),
                (key(ATTEMPT, receipt.attempt), borsh::to_vec(&h(i)).unwrap()),
            ] {
                entries.push(PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old: None, new: Some(raw) });
            }
        }
        assert!(delta_receipts(&parent, &entries[..2]).is_ok());
        assert!(delta_receipts(&parent, &entries).is_err());
        if let PalwDeltaEntryV2::KernelRouteRow { new: Some(raw), .. } = &mut entries[2] {
            let mut other: SelectedCertificationReceipt = borsh::from_slice(raw).unwrap();
            other.original = h(11);
            *raw = borsh::to_vec(&other).unwrap();
        }
        assert!(delta_receipts(&parent, &entries).is_ok());
        let mut route = parent.kernel_route.unwrap();
        validate_snapshot(&route).unwrap();
        route.aux.insert((TABLE, key(ATTEMPT, h(21))), borsh::to_vec(&h(1)).unwrap());
        assert!(validate_snapshot(&route).is_err());
    }

    #[test]
    fn legacy_publication_keeps_original_quorum_deadline_and_registration_version() {
        use crate::palw_gc2::registration::{FAULT_STOCK_VERSION, TRACE_RETENTION_VERSION, MINIMAL_REVIEW_VERSION};
        let h = Hash64::from_u64_word;
        let profile = fixture_profile(h(42));
        let (_, mut source, _) = selected_opening(profile, h(7), h(9));
        let rules = &profile.manifest().certification;
        for version in [1, FAULT_STOCK_VERSION, TRACE_RETENTION_VERSION] {
            source.version = version;
            assert!(!legacy_publication_allowed(&source, rules, 1, source.open_daa));
            assert!(!legacy_publication_allowed(&source, rules, 2, source.open_daa));
            assert!(legacy_publication_allowed(&source, rules, 3, source.open_daa));
            assert!(legacy_publication_allowed(&source, rules, 4, source.deadline - 1));
            assert!(!legacy_publication_allowed(&source, rules, 5, source.deadline - 1));
            assert!(!legacy_publication_allowed(&source, rules, 4, source.deadline));
        }
        for version in [MINIMAL_REVIEW_VERSION, u16::MAX] {
            source.version = version;
            assert!(!legacy_publication_allowed(&source, rules, 4, source.open_daa));
        }
    }

    #[test]
    fn gc2_selected_certificate_receipt_round_trips_and_undoes_exactly() {
        let h=Hash64::from_u64_word;
        let full_profile=fixture_profile(h(42));
        let (mut parent,source,opening)=selected_opening(full_profile,h(7),h(9));
        let work=source.work;
        let subject=source.subject;
        let g14=opening.g14_approval;
        let parent_block=parent.last_point().unwrap().block;
        let params=palw_t12_shipped_params();
        let PalwConsensusMode::ConsensusV2(bundle)=&params.palw_consensus_mode else{panic!("expected consensus v2")};
        let extras=PalwTransitionExtrasV1::default();
        let point=PalwBlockContextV2{block:h(4),daa_score:110,blue_score:110,subsidy:0};
        let accepted=verified_selected_receipt_from_original(&source,g14,parent_block,false);
        let repeated=verified_selected_receipt_from_original(&source,g14,parent_block,true);
        let other_parent=verified_selected_receipt_from_original(&source,g14,h(2),false);

        let mut builder = TransitionBuilder::new(&parent, &bundle.state, false, false, false, false, &extras);
        assert!(fold(&mut builder, &parent, point, &accepted).is_err());
        assert!(builder.entries.is_empty()); // Legacy R/A rows cannot grant GC2 identity.
        let original_key = [super::super::gc2_original_receipt::PREFIX, subject.original_id.as_byte_slice()].concat();
        parent.kernel_route.as_mut().unwrap().aux.insert((TABLE, original_key), borsh::to_vec(&opening).unwrap());

        let mut builder = TransitionBuilder::new(&parent, &bundle.state, false, false, false, false, &extras);
        assert!(fold(&mut builder, &parent, point, &other_parent).is_err());
        assert!(builder.entries.is_empty());
        fold(&mut builder, &parent, point, &accepted).unwrap();
        fold(&mut builder, &parent, point, &repeated).unwrap();
        assert_eq!(builder.entries.len(), 2);
        let delta = PalwStateDeltaV2 { point, entries: builder.entries };
        let incomplete = PalwStateDeltaV2 { point, entries: vec![delta.entries[0].clone()] };
        assert!(apply_delta_v2(&parent, &incomplete, &bundle.state).is_err());
        let child = apply_delta_v2(&parent, &delta, &bundle.state).unwrap();
        let receipt = child.gc2_selected_certification_receipt(subject.work_key).unwrap().unwrap();
        assert_eq!(receipt.certificate, accepted.certificate().certificate_id());
        assert_eq!(receipt.execution_anchor, work.execution_anchor);
        assert_ne!(child.state_root(), parent.state_root());
        let bytes = borsh::to_vec(child.kernel_route.as_ref().unwrap()).unwrap();
        let mut restored: PalwKernelRouteStateV1 = borsh::from_slice(&bytes).unwrap();
        validate_snapshot(&restored).unwrap();
        // A dated publication cannot upgrade an existing threshold contract
        // to a later retention policy or native dual review upon restoration.
        let work_row = (TABLE, key(WORK, subject.work_key));
        let original_frame = restored.aux[&work_row].clone();
        for version in [crate::palw_gc2::registration::TRACE_RETENTION_VERSION, MINIMAL_RECEIPT_VERSION] {
            let changed = DatedReceipt {
                version, original: receipt.original, attempt: receipt.attempt, selection: receipt.selection,
                accepted: point.block, daa: point.daa_score,
            };
            restored.aux.insert(work_row.clone(), borsh::to_vec(&changed).unwrap());
            assert!(checked_work(&restored, subject.work_key).is_err());
            assert!(validate_snapshot(&restored).is_err());
        }
        restored.aux.insert(work_row, original_frame);
        assert_eq!(checked_work(&restored, subject.work_key).unwrap(), Some(receipt));
        for missing in [(TABLE, key(ATTEMPT, subject.attempt)), (TABLE, key(WORK, subject.work_key))] {
            let raw = restored.aux.remove(&missing).unwrap();
            assert!(validate_snapshot(&restored).is_err());
            restored.aux.insert(missing, raw);
        }
        restored.aux.insert((TABLE, key(ATTEMPT, subject.attempt)), borsh::to_vec(&h(99)).unwrap());
        assert!(validate_snapshot(&restored).is_err());
        let reverted = revert_delta_v2(&child, &delta, &bundle.state).unwrap();
        assert_eq!(reverted.kernel_route, parent.kernel_route);
        assert_eq!(reverted.gc2_selected_certification_receipt(subject.work_key).unwrap(), None);
        let replayed = apply_delta_v2(&reverted, &delta, &bundle.state).unwrap();
        assert_eq!(replayed.state_root(), child.state_root());
    }
}
