//! Prospective isolated P2 common Panel registration. The owner and worker sign both original duties.
use super::{commitment, panel, profile::Gc2Profile};
use crate::{Hash64, palw_state_v2::PalwBondKeyV2, palw_tb1::exec_registration::ExecRegistration};
use borsh::{BorshDeserialize, BorshSerialize};
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};
use std::io;

/// One original EXEC registration and two independent consents in verify_signatures.
pub(crate) const ENROLLMENT_CHECKS_V2: u64 = 3;
pub const ENROLLMENT_TAG_V2: &[u8; 8] = b"MSKGC2P2";
pub const ENROLLMENT_DOMAIN_V2: &[u8] = b"MISAKA/PALW/GC2/common-panel-enrollment/v2";
pub const ENROLLMENT_FIXED_BYTES_V2: usize = panel::ENROLLMENT_FIXED_BYTES + 2;
pub const MAX_ENROLLMENT_BYTES_V2: usize = panel::MAX_ENROLLMENT_BYTES + 2;

#[derive(Clone, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct PanelEnrollmentTermsV2 {
    pub version: u16,
    pub protocol_profile: Hash64,
    pub registration_id: Hash64,
    pub exec_slot: u64,
    pub model: Hash64,
    pub bond: PalwBondKeyV2,
    pub worker_key: [u8; 2592],
    pub role_generation: u64,
    pub gate_c_capital: u64,
    pub g14_liability: u64,
    pub not_before_daa: u64,
    pub until_daa_exclusive: u64,
    pub retention_until_daa: u64,
    pub resource_envelope: Hash64,
    // Exactly this many pre-booked responsibility positions. Zero is not a
    // role opt-out. A position is not a new work/attempt or a separate identity.
    pub gate_c_positions: u16,
}
fn invalid(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}
fn digest(domain: &[u8], value: &impl BorshSerialize) -> io::Result<Hash64> {
    commitment(domain, value).map_err(|_| invalid("invalid P2 common Panel encoding"))
}
impl PanelEnrollmentTermsV2 {
    pub const WIRE_BYTES: usize = panel::PanelEnrollmentTerms::WIRE_BYTES + 2;
    // Share unchanged field/registration predicates only. This temporary
    // projection is never encoded, signed, stored, or used as a legacy Panel ID.
    fn common_fields(&self) -> panel::PanelEnrollmentTerms {
        panel::PanelEnrollmentTerms {
            version: 1,
            protocol_profile: self.protocol_profile,
            registration_id: self.registration_id,
            exec_slot: self.exec_slot,
            model: self.model,
            bond: self.bond,
            worker_key: self.worker_key,
            role_generation: self.role_generation,
            gate_c_capital: self.gate_c_capital,
            g14_liability: self.g14_liability,
            not_before_daa: self.not_before_daa,
            until_daa_exclusive: self.until_daa_exclusive,
            retention_until_daa: self.retention_until_daa,
            resource_envelope: self.resource_envelope,
        }
    }
    pub fn validate(&self) -> io::Result<()> {
        if self.version != 2 || self.gate_c_positions == 0 {
            return Err(invalid("invalid P2 enrollment version or position count"));
        }
        self.common_fields().validate()
    }
    pub fn check_profile_positions(&self, profile: Gc2Profile) -> io::Result<()> {
        self.validate()?;
        let rules = profile.manifest().certification;
        // P1 signatures and manifests cannot authorize the prospective P2 position count.
        if profile.manifest().version != 2
            || self.protocol_profile != profile.id()
            || self.gate_c_positions > rules.max_reservations_per_panel
            || self.gate_c_positions > rules.max_positions
            || u64::from(self.gate_c_positions)
                .checked_mul(rules.minimum_liability_per_position)
                .is_none_or(|required| required > self.gate_c_capital)
        {
            return Err(invalid("P2 positions exceed original capital or adopted GC2 bounds"));
        }
        Ok(())
    }
    pub fn check_registration(&self, profile: Gc2Profile, row: &ExecRegistration<'_>) -> io::Result<()> {
        self.check_profile_positions(profile)?;
        self.common_fields().check_registration(profile, row)?;
        if row.gc2_terms.is_none_or(|t| !crate::palw_gc2::registration::funds_court_fault(t.version)) {
            return Err(invalid("P2 requires the signed original fault and evidence allowance"));
        }
        let original = row.post_final.ok_or_else(|| invalid("P2 needs the original signed G14 liability terms"))?;
        if self.g14_liability != original.panel_liability_sompi {
            return Err(invalid("P2 changes the original G14 liability amount"));
        }
        Ok(())
    }
    pub fn enrollment_id(&self) -> io::Result<Hash64> {
        self.validate()?;
        digest(b"MISAKA/PALW/GC2/common-panel-id/v2", self)
    }
    pub fn consent_message(&self, owner: &MLDSA87VerificationKey) -> io::Result<Hash64> {
        self.validate()?;
        digest(ENROLLMENT_DOMAIN_V2, &(self, owner.as_slice()))
    }
    pub fn reservation_slot(&self, position: u16) -> io::Result<Hash64> {
        self.validate()?;
        if position >= self.gate_c_positions {
            return Err(invalid("P2 reservation position outside signed count"));
        }
        digest(b"MISAKA/PALW/GC2/common-panel-reserved-position/v2", &(self.enrollment_id()?, position))
    }
    /// Complete capital is preserved, including the remainder. The native
    /// writer reserves one exact lot per position and a distinct G14 lot.
    pub fn position_liability(&self, position: u16) -> io::Result<u64> {
        self.validate()?;
        if position >= self.gate_c_positions {
            return Err(invalid("P2 liability position outside signed count"));
        }
        let count = u64::from(self.gate_c_positions);
        let each = self.gate_c_capital / count;
        each.checked_add(u64::from(u64::from(position) < self.gate_c_capital % count))
            .ok_or_else(|| invalid("P2 position liability overflow"))
    }
    pub fn full_replay_units(&self) -> io::Result<u32> {
        self.validate()?;
        Ok(1 + u32::from(self.gate_c_positions))
    }
    /// Projection only. The native owner supplies the admitted operator and
    /// epoch rule; this method creates neither a qualified pool nor a booking.
    pub(crate) fn registration(&self, operator: Hash64, epoch_length: u64) -> io::Result<super::attestation::PanelRegistration> {
        self.validate()?;
        if operator == Hash64::default() || epoch_length == 0 {
            return Err(invalid("P2 native operator or epoch missing"));
        }
        let id = self.enrollment_id()?;
        let schedule = (id, self.not_before_daa, self.until_daa_exclusive, self.exec_slot);
        Ok(super::attestation::PanelRegistration {
            panel_id: id,
            operator,
            signing_key: self.worker_key,
            role_generation: self.role_generation,
            bond_source: Hash64::from_bytes(crate::palw_kernel_route_v1::palw_kernel_bond_id_v1(&self.bond)),
            activation_epoch: self.not_before_daa / epoch_length,
            expiry_epoch: self.until_daa_exclusive.div_ceil(epoch_length),
            canonical_profiles: digest(
                b"MISAKA/PALW/GC2/common-panel-canonical/v1",
                &(self.protocol_profile, self.model, self.resource_envelope),
            )?,
            g14_service_schedule: digest(b"MISAKA/PALW/GC2/common-panel-g14/v2", &schedule)?,
            gate_c_service_schedule: digest(b"MISAKA/PALW/GC2/common-panel-gate-c/v2", &schedule)?,
            shared_resource_envelope: self.resource_envelope,
            retention_contract: digest(b"MISAKA/PALW/GC2/common-panel-retention/v2", &(id, self.retention_until_daa))?,
        })
    }
}

/// Unauthenticated candidate demand. Only the ordinary verified EXEC-close
/// owner may derive its inputs from the original runtime and recompute it at
/// fold time before saving real reservations. This is not a supply receipt.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReplayDemandV2 {
    pub full_replays: u32,
    pub material_bytes: u64,
    pub additional_replay_units_per_daa: u64,
}
impl ReplayDemandV2 {
    pub fn from_original(
        terms: &PanelEnrollmentTermsV2,
        original_material_bytes: u64,
        original_replay_units_per_daa: u64,
    ) -> io::Result<Self> {
        let full_replays = terms.full_replay_units()?;
        if original_material_bytes == 0 || original_replay_units_per_daa == 0 {
            return Err(invalid("P2 original finite replay/stock bounds are absent"));
        }
        Ok(Self {
            full_replays,
            material_bytes: original_material_bytes
                .checked_mul(u64::from(full_replays))
                .ok_or_else(|| invalid("P2 combined material demand overflow"))?,
            // The old winner vector already contains one ongoing replay.
            additional_replay_units_per_daa: original_replay_units_per_daa
                .checked_mul(u64::from(terms.gate_c_positions))
                .ok_or_else(|| invalid("P2 combined replay demand overflow"))?,
        })
    }
}

pub struct PanelEnrollmentV2<'a> {
    pub terms: PanelEnrollmentTermsV2,
    pub context: &'a [u8],
    pub descriptor: &'a [u8],
    pub registration_signature: &'a [u8; 4627],
    pub owner_signature: &'a [u8; 4627],
    pub worker_signature: &'a [u8; 4627],
}
impl<'a> PanelEnrollmentV2<'a> {
    pub fn decode(raw: &'a [u8]) -> io::Result<Self> {
        if !(ENROLLMENT_FIXED_BYTES_V2..=MAX_ENROLLMENT_BYTES_V2).contains(&raw.len()) || !raw.starts_with(ENROLLMENT_TAG_V2) {
            return Err(invalid("invalid P2 enrollment extent or tag"));
        }
        let at = 8 + PanelEnrollmentTermsV2::WIRE_BYTES;
        let count = u32::from_le_bytes(raw[at..at + 4].try_into().unwrap()) as usize;
        let descriptor_at = at
            .checked_add(4)
            .and_then(|n| n.checked_add(count))
            .filter(|n| n.checked_add(4).is_some_and(|end| end <= raw.len()))
            .ok_or_else(|| invalid("short P2 descriptor opening"))?;
        let descriptor_len = u32::from_le_bytes(raw[descriptor_at..descriptor_at + 4].try_into().unwrap()) as usize;
        if count == 0
            || count > panel::MAX_CONTEXT_BYTES
            || descriptor_len == 0
            || descriptor_len > panel::MAX_DESCRIPTOR_BYTES
            || ENROLLMENT_FIXED_BYTES_V2.checked_add(count).and_then(|n| n.checked_add(descriptor_len)) != Some(raw.len())
        {
            return Err(invalid("invalid P2 context or descriptor length"));
        }
        let terms: PanelEnrollmentTermsV2 = borsh::from_slice(&raw[8..at])?;
        terms.validate()?;
        let context = &raw[at + 4..descriptor_at];
        let descriptor = &raw[descriptor_at + 4..descriptor_at + 4 + descriptor_len];
        let signatures = &raw[descriptor_at + 4 + descriptor_len..];
        Ok(Self {
            terms,
            context,
            descriptor,
            registration_signature: signatures[..4627].try_into().unwrap(),
            owner_signature: signatures[4627..2 * 4627].try_into().unwrap(),
            worker_signature: signatures[2 * 4627..].try_into().unwrap(),
        })
    }
    pub fn verify_signatures(&self, profile: Gc2Profile, owner: &MLDSA87VerificationKey) -> io::Result<ExecRegistration<'a>> {
        let (row, _) = ExecRegistration::verify(self.context, &MLDSA87Signature::new(*self.registration_signature))
            .map_err(|_| invalid("P2 original registration signature invalid"))?;
        self.terms.check_registration(profile, &row)?;
        let message = self.terms.consent_message(owner)?;
        let worker = MLDSA87VerificationKey::new(self.terms.worker_key);
        for (key, sig) in [(owner, self.owner_signature), (&worker, self.worker_signature)] {
            misaka_pq_auth::ml87::verify_portable(key, message.as_byte_slice(), ENROLLMENT_DOMAIN_V2, &MLDSA87Signature::new(*sig))
                .map_err(|_| invalid("invalid P2 owner or worker consent"))?;
        }
        Ok(row)
    }
}

/// Open the disclosed program against the exact admitted model in the signed
/// EXEC registration before either party funds or accepts a common Panel seat.
pub fn check_registered_descriptor(
    row: &ExecRegistration<'_>,
    state: &crate::palw_state_v2::PalwChainStateV2,
    params: &crate::config::params::Params,
    daa: u64,
    disclosure: &[u8],
) -> io::Result<()> {
    use crate::palw_tb1::{exec_registration::ExecRegistrationProfile, mad2_admission::registration::open_registered_hex64};
    let ExecRegistrationProfile::RegisteredPaidHex64 { accepted, descriptor, .. } = row.profile else {
        return Err(invalid("P2 requires the original registered HEX64 program"));
    };
    if let Some(initial) = params.isolated_genesis_model(row.class_id) {
        if initial.disclosure != disclosure || initial.artifact != row.model_root
            || state.paid_model_input_at(params, row.class_id, daa)? != Some((accepted, descriptor))
        {
            return Err(invalid("P2 disclosure differs from W15 genesis"));
        }
        return Ok(());
    }
    if let Some(genesis) = state.genesis_work_for_intake(row.class_id, accepted, descriptor, daa)? {
        if genesis.program_disclosure != disclosure || genesis.model.artifact != row.model_root
            || state.verified_model_work(params, row.class_id, accepted, daa)?.is_none()
        {
            return Err(invalid("P2 disclosure differs from the selected genesis contract"));
        }
        return Ok(());
    }
    let (block, decision) = state.effective_admission_receipt_at_cut(row.class_id, daa, params.palw_current_protocol_cut())
        .ok_or_else(|| invalid("P2 admitted model is absent at the selected point"))?;
    if !decision.yes || block != accepted || decision.proposal.descriptor != descriptor
        || open_registered_hex64(&decision.proposal, state, disclosure, params, daa).is_none() {
        return Err(invalid("P2 disclosure differs from the signed registration and selected model"));
    }
    Ok(())
}

pub fn encode_enrollment_v2(
    terms: &PanelEnrollmentTermsV2,
    context: &[u8],
    descriptor: &[u8],
    registration_signature: &[u8; 4627],
    owner_signature: &[u8; 4627],
    worker_signature: &[u8; 4627],
) -> io::Result<Vec<u8>> {
    terms.validate()?;
    if context.is_empty()
        || context.len() > panel::MAX_CONTEXT_BYTES
        || descriptor.is_empty()
        || descriptor.len() > panel::MAX_DESCRIPTOR_BYTES
    {
        return Err(invalid("P2 context or descriptor exceeds original bounds"));
    }
    let size = ENROLLMENT_FIXED_BYTES_V2
        .checked_add(context.len())
        .and_then(|n| n.checked_add(descriptor.len()))
        .filter(|n| *n <= MAX_ENROLLMENT_BYTES_V2)
        .ok_or_else(|| invalid("P2 enrollment size overflow"))?;
    let mut out = Vec::with_capacity(size);
    out.extend_from_slice(ENROLLMENT_TAG_V2);
    out.extend_from_slice(&borsh::to_vec(terms)?);
    out.extend_from_slice(&(context.len() as u32).to_le_bytes());
    out.extend_from_slice(context);
    out.extend_from_slice(&(descriptor.len() as u32).to_le_bytes());
    out.extend_from_slice(descriptor);
    for signature in [registration_signature, owner_signature, worker_signature] {
        out.extend_from_slice(signature);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn terms() -> PanelEnrollmentTermsV2 {
        let h = Hash64::from_u64_word;
        PanelEnrollmentTermsV2 {
            version: 2,
            protocol_profile: h(1),
            registration_id: h(2),
            exec_slot: 3,
            model: h(4),
            bond: PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(5), 0)),
            worker_key: [1; 2592],
            role_generation: 1,
            gate_c_capital: 10,
            g14_liability: 4,
            not_before_daa: 8,
            until_daa_exclusive: 12,
            retention_until_daa: 15,
            resource_envelope: h(6),
            gate_c_positions: 3,
        }
    }
    #[test]
    fn gc2_p2_extent_is_two_bytes_larger_and_cannot_be_decoded_as_p1() {
        let row = terms();
        let sig = [7; 4627];
        let raw = encode_enrollment_v2(&row, &[1], &[2], &sig, &sig, &sig).unwrap();
        assert_eq!(borsh::to_vec(&row).unwrap().len(), panel::PanelEnrollmentTerms::WIRE_BYTES + 2);
        assert_eq!(raw.len(), panel::ENROLLMENT_FIXED_BYTES + 4);
        assert_eq!(PanelEnrollmentV2::decode(&raw).unwrap().terms, row);
        assert!(panel::PanelEnrollment::decode(&raw).is_err());
        for invalid in [&raw[..raw.len() - 1], &[raw.as_slice(), &[0]].concat()] {
            assert!(PanelEnrollmentV2::decode(invalid).is_err());
        }
    }
    #[test]
    fn gc2_p2_positions_bind_consent_identity_and_conserve_whole_capital() {
        let row = terms();
        let owner = MLDSA87VerificationKey::new([2; 2592]);
        let mut changed = row.clone();
        changed.gate_c_positions = 2;
        assert_ne!(row.enrollment_id().unwrap(), changed.enrollment_id().unwrap());
        assert_ne!(row.consent_message(&owner).unwrap(), changed.consent_message(&owner).unwrap());
        let lots: Vec<_> = (0..row.gate_c_positions).map(|position| row.position_liability(position).unwrap()).collect();
        assert_eq!(lots, [4, 3, 3]);
        assert_eq!(lots.into_iter().sum::<u64>(), row.gate_c_capital);
        assert!(row.reservation_slot(row.gate_c_positions).is_err());
        changed.gate_c_positions = 0;
        assert!(changed.validate().is_err());
    }
    #[test]
    fn gc2_p2_combines_both_roles_without_inventing_stock_or_replay_supply() {
        let row = terms();
        assert_eq!(
            ReplayDemandV2::from_original(&row, 100, 7).unwrap(),
            ReplayDemandV2 { full_replays: 4, material_bytes: 400, additional_replay_units_per_daa: 21 }
        );
        assert!(ReplayDemandV2::from_original(&row, u64::MAX, 7).is_err());
        assert!(ReplayDemandV2::from_original(&row, 100, 0).is_err());
    }
}

crate::palw_native_resource_v1::native_struct!(PanelEnrollmentTermsV2;
    version, protocol_profile, registration_id, exec_slot, model, bond, worker_key, role_generation,
    gate_c_capital, g14_liability, not_before_daa, until_daa_exclusive, retention_until_daa,
    resource_envelope, gate_c_positions);
crate::palw_native_resource_v1::wire::wire_struct!(PanelEnrollmentTermsV2;
    u16, Hash64, Hash64, u64, Hash64, PalwBondKeyV2, [u8;2592], u64,
    u64, u64, u64, u64, u64, Hash64, u16);
