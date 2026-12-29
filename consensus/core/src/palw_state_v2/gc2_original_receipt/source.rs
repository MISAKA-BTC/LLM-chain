//! Immutable source fixed by the full-width Original admission.
use super::super::{
    PalwBlockContextV2, PalwChainStateV2, PalwStateV2Error, TransitionBuilder, gc2_dealer_reader,
    gc2_protocol_profile,
    qf1_terminal_court::{Qf1PanelOriginal, TABLE},
};
use crate::{
    Hash64,
    palw_gc2::{
        CanonicalComputation, CertificationSubject, WorkContext, container_attempt_label,
        original::{VerifiedOriginalInput, body_digest},
        profile::IsolatedGc2Manifest,
        registration::AcceptedForfeitureTerms,
        runtime::OriginalBinding,
        work_weight,
    },
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1},
    palw_tb1::{
        exec_registration::ExecRegistration,
        qf1_original_carrier::{QF1_ORIGINAL_BODY_BYTES, Qf1OriginalCarrier},
    },
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io::{self, ErrorKind};

pub(crate) const SOURCE_PREFIX: &[u8] = b"gc2/original-source/v1/";
pub(crate) const MAX_SOURCE_BYTES: usize = 4096;
/// The historical six-row ceiling remains unchanged for every old profile.
/// A public contract separately charges its actual bounded activation row.
pub(crate) const MAX_AUTHORIZATION_READ_BYTES: usize = 5658;

/// This bound is used before any public activation is decoded. Retain the
/// historical allowance when absent; never enlarge all legacy admissions.
pub(crate) fn authorization_read_bound(route: &PalwKernelRouteStateV1) -> io::Result<usize> {
    let public_bytes = route.aux.get(&(TABLE, gc2_protocol_profile::PUBLIC_ACTIVATION_KEY.to_vec()))
        .map_or(0, Vec::len);
    if public_bytes > crate::palw_gc2::public_activation::MAX_BYTES {
        return Err(invalid());
    }
    let minimal = if super::super::fast_jobs::execution::has_sources(route) {
        super::super::fast_jobs::execution::EXTRA_SOURCE_READ_MAX
    } else { 0 };
    MAX_AUTHORIZATION_READ_BYTES.checked_add(public_bytes).and_then(|n|n.checked_add(minimal)).ok_or_else(invalid)
}
const SOURCE_CLOSE: &[u8] = b"G14CLSE1";

fn invalid() -> io::Error {
    io::Error::new(
        ErrorKind::InvalidData,
        "inconsistent GC2 Original contract source",
    )
}
fn key(prefix: &[u8], id: Hash64) -> Vec<u8> {
    [prefix, id.as_byte_slice()].concat()
}
fn intake_key(source: &OriginalSource) -> Vec<u8> {
    [
        b"I".as_slice(),
        source.work.execution_anchor.as_byte_slice(),
        &source.work.exec_slot.to_be_bytes(),
        source.subject.original_id.as_byte_slice(),
    ]
    .concat()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub(crate) struct OriginalSource {
    pub version: u16,
    pub work: WorkContext,
    pub computation: CanonicalComputation,
    pub authenticated_exec: Hash64,
    pub subject: CertificationSubject,
    pub original_block: Hash64,
    pub open_daa: u64,
    pub deadline: u64,
    pub reservation: Hash64,
    pub funding_ref: Hash64,
    pub forfeiture: Option<AcceptedForfeitureTerms>,
}

impl OriginalSource {
    fn body(&self) -> [u8; QF1_ORIGINAL_BODY_BYTES] {
        let mut body = [0; QF1_ORIGINAL_BODY_BYTES];
        for i in 0..4 {
            body[8 * i..8 * (i + 1)].copy_from_slice(&self.subject.counts[i].to_le_bytes());
            body[32 + 64 * i..32 + 64 * (i + 1)]
                .copy_from_slice(self.subject.roots[i].as_byte_slice());
        }
        body[288..].copy_from_slice(&self.subject.ticket);
        body
    }

    pub(crate) fn check_manifest(&self, manifest: &IsolatedGc2Manifest) -> io::Result<()> {
        let profile = manifest.contract_id().map_err(|_| invalid())?;
        use crate::palw_gc2::registration::{FAULT_STOCK_VERSION, TRACE_RETENTION_VERSION, funded_expiry_commitment, trace_retention_policy};
        let funded = funded_expiry_commitment(self.work.protocol_profile, self.work.original_contract,
            self.work.resource_envelope, self.open_daa, self.deadline);
        let contract_valid = match self.version {
            1 => manifest.version == 1 && self.work.expiry_policy != funded,
            FAULT_STOCK_VERSION => manifest.version == FAULT_STOCK_VERSION && self.work.expiry_policy == funded,
            TRACE_RETENTION_VERSION => manifest.version == FAULT_STOCK_VERSION
                && trace_retention_policy(profile, self.open_daa).is_some_and(|rule|
                    rule.until_exclusive(self.deadline).is_some() && self.work.expiry_policy == rule.expiry_commitment(funded)),
            crate::palw_gc2::registration::MINIMAL_REVIEW_VERSION => manifest.version == FAULT_STOCK_VERSION
                && self.work.expiry_policy != Hash64::default(),
            _ => false,
        };
        if !contract_valid
            || self.work.protocol_profile != profile
            || self.work.network_id != manifest.network
            || self.work.genesis_hash != manifest.genesis
            || self.open_daa < manifest.activation_daa
            || self.open_daa >= self.deadline
            || self.deadline == u64::MAX
            || [
                self.authenticated_exec,
                self.original_block,
                self.reservation,
                self.funding_ref,
                self.subject.original_id,
                self.work.registration_id,
                self.work.execution_anchor,
                self.work.execution_anchor_state,
                self.work.execution_anchor_order,
                self.work.registration_slot_key,
            ]
            .contains(&Hash64::default())
            || self.computation.work_key().map_err(|_| invalid())? != self.subject.work_key
            || self
                .work
                .attempt_context_key(self.authenticated_exec)
                .map_err(|_| invalid())?
                != self.subject.attempt
            || self.computation.stop_and_readout_semantics != self.work.runtime_semantics
            || self.subject.counts.contains(&0)
            || self.subject.roots.contains(&Hash64::default())
        {
            return Err(invalid());
        }
        work_weight(&self.work.ticket_target, &self.subject.ticket).map_err(|_| invalid())?;
        let claim = crate::palw_tb1::qf1_original_carrier::signing_id(
            &self.work.network_id.as_bytes(),
            &self.work.registration_id.as_bytes(),
            self.work.exec_slot,
            &container_attempt_label(self.subject.attempt),
            &self.body(),
        );
        if claim != self.subject.original_id {
            return Err(invalid());
        }
        let expected = match (manifest.forfeiture, manifest.maturity) {
            (Some(rules), Some(maturity))
                if self.open_daa >= rules.from_daa && self.open_daa >= maturity.from_daa =>
            {
                Some(AcceptedForfeitureTerms {
                    protocol_profile: profile,
                    rules_id: rules.terms_id().map_err(|_| invalid())?,
                    from_daa: rules.from_daa,
                })
            }
            _ => None,
        };
        if self.forfeiture != expected {
            return Err(invalid());
        }
        Ok(())
    }

    pub(crate) fn check_registration(
        &self,
        registration: &ExecRegistration<'_>,
        reference: Moe2AwardReference,
    ) -> Result<(), &'static str> {
        let terms = registration
            .gc2_terms
            .ok_or("legacy registration cannot acquire a GC2 Original source")?;
        let work = &self.work;
        if self.version != terms.version || Hash64::from_bytes(registration.key) != work.registration_id
            || registration.open_daa != self.open_daa
            || registration.deadline_exclusive_daa != self.deadline
            || registration.target != work.ticket_target
            || registration.model_root != work.model_artifact
            || registration.preparation != work.exec_round
            || registration.qualified_rounds != work.exec_entropy_commitment
            || terms.protocol_profile != work.protocol_profile
            || terms.original_contract != work.original_contract
            || terms.model_descriptor != work.model_descriptor
            || terms.rule != work.rule
            || terms.decoder != work.decoder
            || terms.runtime_semantics != work.runtime_semantics
            || terms.input_generator != work.input_generator
            || terms.prompt != work.prompt
            || terms.resource_envelope != work.resource_envelope
            || terms.expiry_policy != work.expiry_policy
            || reference.claim != self.subject.original_id
            || reference.close != work.execution_anchor
            || reference.slot != work.exec_slot
            || reference.reservation != self.reservation
            || reference.attempt != container_attempt_label(self.subject.attempt)
        {
            return Err("GC2 Original source differs from its immutable signed registration");
        }
        Ok(())
    }

    pub(crate) fn binding(&self) -> io::Result<OriginalBinding> {
        Ok(OriginalBinding {
            version: 1,
            execution_context: self.work.execution_context_id().map_err(|_| invalid())?,
            attempt: self.subject.attempt,
            work_key: self.subject.work_key,
            original: self.subject.original_id,
            body: body_digest(self.subject.counts, self.subject.roots, self.subject.ticket),
        })
    }

    pub(crate) fn check_carrier(
        &self,
        original: &Qf1OriginalCarrier<'_>,
    ) -> Result<(), &'static str> {
        let annex = original
            .gc2
            .as_ref()
            .ok_or("new GC2 Original is missing its annex")?;
        annex.job_tokens.as_ref().ok_or("new GC2 Original requires the O2 prompt opening")?
            .check_prompt(self.work.prompt)?;
        if annex.binding != self.binding().map_err(|_| "invalid GC2 Original source")?
            || original.body != &self.body()
        {
            return Err("GC2 Original carrier differs from its full-width source");
        }
        Ok(())
    }
}

fn decode_source(
    route: &PalwKernelRouteStateV1,
    claim: Hash64,
) -> io::Result<Option<OriginalSource>> {
    let Some(raw) = route.aux.get(&(TABLE, key(SOURCE_PREFIX, claim))) else {
        // A retained GC2 G14 opening cannot be downgraded to a legacy contract
        // by losing its source. Check only this bounded key's presence: do not
        // decode the opening or recurse through read_opening -> read_source.
        if route.aux.contains_key(&(TABLE, key(super::PREFIX, claim))) {
            return Err(invalid());
        }
        return Ok(None);
    };
    if raw.len() > MAX_SOURCE_BYTES {
        return Err(invalid());
    }
    // The only Option contains fixed data. Scan before typed decode.
    let mut frame = NativeWireReaderV1::new(raw.as_slice(), raw.len() as u64);
    OriginalSource::scan_native_wire_v1(&mut frame)?;
    if frame.remaining() != 0 {
        return Err(invalid());
    }
    let source: OriginalSource = borsh::from_slice(raw)?;
    if (!matches!(source.version, 1 | crate::palw_gc2::registration::MINIMAL_REVIEW_VERSION)
        && !crate::palw_gc2::registration::funds_court_fault(source.version)) || source.subject.original_id != claim {
        return Err(invalid());
    }
    Ok(Some(source))
}

/// Charge this finite source/profile/R/close/slot read set before invoking the
/// authority reader. No dynamic model, key, or source body is read.
pub(crate) fn forfeiture_authorization_preflight(
    route: &PalwKernelRouteStateV1,
    claim: Hash64,
) -> io::Result<usize> {
    let Some(source) = decode_source(route, claim)? else {
        return Ok(0);
    };
    authorization_extent(route, claim, &source)
}

pub(crate) fn forfeiture_sweep_preflight(route: &PalwKernelRouteStateV1, claim: Hash64) -> io::Result<(usize, usize)> {
    let Some(source) = decode_source(route, claim)? else { return Ok((0, 0)) };
    let extent = authorization_extent(route, claim, &source)?;
    let consumed = if source.forfeiture.is_some() {
        super::consumed_owner::extent(route, source.subject.attempt)?
    } else { 0 };
    Ok((extent, consumed))
}

// The retained row begins with its own u16 version and the manifest's
// Borsh u16 wire version. Only wire 3 appends (u16, u64, Hash64, Hash64).
// Measure the raw bytes here. The canonical reader still checks all terms.
const ANNEX_BYTES: usize = 2 + 8 + 64 + 64;
const BASE_PROFILE_BYTES: [usize; 3] = [942, 974, 984];

fn profile_extent_valid(raw: &[u8]) -> bool {
    let extra = match raw {
        [1, 0, 1 | 2, 0, ..] => 0,
        [1, 0, 3, 0, ..] => ANNEX_BYTES,
        _ => return false,
    };
    BASE_PROFILE_BYTES.iter().any(|base| raw.len() == base + extra)
}

fn authorization_extent(route: &PalwKernelRouteStateV1, claim: Hash64, source: &OriginalSource) -> io::Result<usize> {
    let keys = [
        (key(SOURCE_PREFIX, claim), MAX_SOURCE_BYTES),
        (gc2_protocol_profile::PROFILE_KEY.to_vec(), BASE_PROFILE_BYTES[2] + ANNEX_BYTES),
        (gc2_dealer_reader::PROFILE_KEY.to_vec(), 202),
        (key(b"R", claim), 72),
        (key(SOURCE_CLOSE, claim), 64),
        (intake_key(source), 200),
    ];
    let mut sum = 0usize;
    for (index, (key, maximum)) in keys.into_iter().enumerate() {
        if let Some(raw) = route.aux.get(&(TABLE, key)) {
            if raw.len() > maximum
                || (index >= 2 && raw.len() != maximum)
                || (index == 1 && !profile_extent_valid(raw))
            {
                return Err(invalid());
            }
            sum = sum.checked_add(raw.len()).ok_or_else(invalid)?;
        }
    }
    // RFC-0011: neither the public row nor a Minimal EXEC reservation
    // can subsidize an oversized six-row authorization.
    if sum > MAX_AUTHORIZATION_READ_BYTES {
        return Err(invalid());
    }
    let public_bytes=route.aux.get(&(TABLE,gc2_protocol_profile::PUBLIC_ACTIVATION_KEY.to_vec())).map_or(0,Vec::len);
    let minimal = if source.version==crate::palw_gc2::registration::MINIMAL_REVIEW_VERSION {
        super::super::fast_jobs::execution::source_read_extent(route,source.work.registration_id)?
    } else {0};
    let maximum=MAX_AUTHORIZATION_READ_BYTES.checked_add(public_bytes)
        .and_then(|n|n.checked_add(if minimal>0 {super::super::fast_jobs::execution::EXTRA_SOURCE_READ_MAX}else{0}))
        .ok_or_else(invalid)?;
    if maximum>authorization_read_bound(route)?{return Err(invalid())}
    sum = sum.checked_add(public_bytes).and_then(|n|n.checked_add(minimal)).ok_or_else(invalid)?;
    if sum > maximum {
        return Err(invalid());
    }
    Ok(sum)
}

pub(crate) fn read_source(
    route: &PalwKernelRouteStateV1,
    claim: Hash64,
) -> io::Result<Option<OriginalSource>> {
    let Some(source) = decode_source(route, claim)? else {
        return Ok(None);
    };
    forfeiture_authorization_preflight(route, claim)?;
    let profile = gc2_protocol_profile::read(route)?.ok_or_else(invalid)?;
    source.check_manifest(&profile.manifest)?;
    if source.version == crate::palw_gc2::registration::MINIMAL_REVIEW_VERSION {
        super::super::fast_jobs::execution::check_source(route, &source)?;
    }
    let receipt: Option<(Hash64, u64)> = route.aux_row(TABLE, &key(b"R", claim));
    let close: Option<Hash64> = route.aux_row(TABLE, &key(SOURCE_CLOSE, claim));
    let intake: Qf1PanelOriginal = route
        .aux_row(TABLE, &intake_key(&source))
        .ok_or_else(invalid)?;
    if receipt != Some((source.original_block, source.deadline))
        || close != Some(source.work.execution_anchor)
        || intake.original_block != source.original_block
        || intake.deadline != source.deadline
        || intake.registration != source.work.registration_id
        || intake.funding_ref != source.funding_ref
    {
        return Err(invalid());
    }
    Ok(Some(source))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Gc2ForfeitureAuthorization {
    pub claim: Hash64,
    pub protocol_profile: Hash64,
    pub rules_id: Hash64,
    pub from_daa: u64,
    pub registration_id: Hash64,
    pub execution_anchor: Hash64,
    pub original_block: Hash64,
    pub open_daa: u64,
    pub slot: u64,
    pub reservation: Hash64,
}

pub(crate) fn forfeiture_authorization(
    route: &PalwKernelRouteStateV1,
    claim: Hash64,
) -> io::Result<Option<Gc2ForfeitureAuthorization>> {
    Ok(forfeiture_contract(route, claim)?.map(|(authority, _)| authority))
}

pub(crate) fn forfeiture_contract(route: &PalwKernelRouteStateV1, claim: Hash64)
    -> io::Result<Option<(Gc2ForfeitureAuthorization, OriginalSource)>>
{
    let Some(source) = read_source(route, claim)? else { return Ok(None) };
    Ok(source.forfeiture.map(|terms| (Gc2ForfeitureAuthorization {
        claim,
        protocol_profile: terms.protocol_profile,
        rules_id: terms.rules_id,
        from_daa: terms.from_daa,
        registration_id: source.work.registration_id,
        execution_anchor: source.work.execution_anchor,
        original_block: source.original_block,
        open_daa: source.open_daa,
        slot: source.work.exec_slot,
        reservation: source.reservation,
    }, source)))
}

impl PalwChainStateV2 {
    pub fn gc2_forfeiture_authorization(
        &self,
        claim: Hash64,
    ) -> io::Result<Option<Gc2ForfeitureAuthorization>> {
        self.kernel_route
            .as_ref()
            .map_or(Ok(None), |route| forfeiture_authorization(route, claim))
    }
    /// Historical replay only: the actual retained source must pass the same
    /// manifest, R, close and intake checks as its original admission. A free
    /// raw manifest or local flag cannot enable a new registration here.
    pub(crate) fn gc2_original_profile(&self, claim: Hash64) -> io::Result<Option<crate::palw_gc2::profile::Gc2Profile>> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(None) };
        let Some(source) = read_source(route, claim)? else { return Ok(None) };
        let row = gc2_protocol_profile::read(route)?.ok_or_else(invalid)?;
        crate::palw_gc2::profile::Gc2Profile::from_retained_original(row.manifest, &source.work, gc2_protocol_profile::read_public_activation(route)?)
            .map(Some).map_err(|_| invalid())
    }

    pub(crate) fn gc2_original_source(&self, claim: Hash64) -> io::Result<Option<OriginalSource>> {
        self.kernel_route
            .as_ref()
            .map_or(Ok(None), |route| read_source(route, claim))
    }
}

/// Called only by the new Original accepting branch, after R and intake rows
/// are written, before any G14 or locked award. Old contracts cannot gain a row.
pub(crate) fn retain_source(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    accepted: &VerifiedOriginalInput,
) -> Result<(), PalwStateV2Error> {
    let mismatch =
        || PalwStateV2Error::DeltaMismatch("GC2 Original source is not its new accepted contract");
    let source = &accepted.source;
    let profile = builder.extras.gc2_protocol_profile.ok_or_else(mismatch)?;
    if point.block != source.original_block
        || point.daa_score < source.open_daa
        || point.daa_score >= source.deadline
    {
        return Err(mismatch());
    }
    source
        .check_manifest(profile.manifest())
        .map_err(|_| mismatch())?;
    gc2_protocol_profile::fold(builder, point, profile)?;
    let route = builder.state.kernel_route.as_ref().ok_or_else(mismatch)?;
    let key = key(SOURCE_PREFIX, source.subject.original_id);
    if route.aux.contains_key(&(TABLE, key.clone())) {
        return Err(mismatch());
    }
    builder.write_kernel_row_encoded_v1(TABLE, &key, Some(source))?;
    read_source(
        builder.state.kernel_route.as_ref().ok_or_else(mismatch)?,
        source.subject.original_id,
    )
    .map_err(|_| mismatch())?
    .ok_or_else(mismatch)?;
    if source.version == crate::palw_gc2::registration::MINIMAL_REVIEW_VERSION {
        Ok(())
    } else {
        super::super::gc2_dealer_lifecycle::selected_slots::record_claim(
            builder, point, source.work.registration_slot_key, source.subject.original_id, source.deadline, false,
        )
    }
}

pub(super) fn validate_snapshot(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    for ((_, key), _) in route
        .aux
        .range((TABLE, SOURCE_PREFIX.to_vec())..)
        .take_while(|((table, key), _)| *table == TABLE && key.starts_with(SOURCE_PREFIX))
    {
        let id = Hash64::from_bytes(
            key[SOURCE_PREFIX.len()..]
                .try_into()
                .map_err(|_| ErrorKind::InvalidData)?,
        );
        read_source(route, id)?.ok_or_else(invalid)?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests;

crate::palw_native_resource_v1::native_struct!(OriginalSource; version, work, computation, authenticated_exec, subject,
    original_block, open_daa, deadline, reservation, funding_ref, forfeiture);
crate::palw_native_resource_v1::native_struct!(Gc2ForfeitureAuthorization; claim, protocol_profile, rules_id, from_daa,
    registration_id, execution_anchor, original_block, open_daa, slot, reservation);
