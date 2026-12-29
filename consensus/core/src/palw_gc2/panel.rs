//! Prospective common-Panel consent for both G14 and GC2 replay. A packet is
//! only a signed opening; native admission owns collateral, resource bookings,
//! maturity, model registration and the complete pre-EXEC population.
use super::{attestation::PanelRegistration, commitment, profile::Gc2Profile};
use crate::{Hash64, palw_state_v2::PalwBondKeyV2, palw_tb1::exec_registration::ExecRegistration};
use borsh::{BorshDeserialize, BorshSerialize};
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};
use std::io;

pub const ENROLLMENT_TAG: &[u8; 8] = b"MSKGC2P1";
pub const ENROLLMENT_DOMAIN: &[u8] = b"MISAKA/PALW/GC2/common-panel-enrollment/v1";
pub const MAX_CONTEXT_BYTES: usize = super::registration::MAX_BASE_CONTEXT_BYTES + super::registration::WRAPPER_OVERHEAD;
pub const MAX_DESCRIPTOR_BYTES: usize = 65536;
pub const ENROLLMENT_FIXED_BYTES: usize = 8 + PanelEnrollmentTerms::WIRE_BYTES + 8 + 3 * 4627;
pub const MAX_ENROLLMENT_BYTES: usize = ENROLLMENT_FIXED_BYTES + MAX_CONTEXT_BYTES + MAX_DESCRIPTOR_BYTES;

#[derive(Clone, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct PanelEnrollmentTerms {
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
}
fn invalid(s: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn digest(domain: &[u8], terms: &impl BorshSerialize) -> io::Result<Hash64> {
    commitment(domain, terms).map_err(|_| invalid("invalid GC2 Panel encoding"))
}
impl PanelEnrollmentTerms {
    pub const WIRE_BYTES: usize = 2 + 4 * 64 + 68 + 2592 + 7 * 8;
    pub fn validate(&self) -> io::Result<()> {
        if self.version != 1
            || self.role_generation != 1
            || self.worker_key == [0; 2592]
            || self.gate_c_capital == 0
            || self.g14_liability == 0
            || self.gate_c_capital.checked_add(self.g14_liability).is_none()
            || [self.protocol_profile, self.registration_id, self.model, self.resource_envelope, self.bond.0.transaction_id]
                .contains(&Hash64::default())
            || self.not_before_daa >= self.until_daa_exclusive
            || self.until_daa_exclusive > self.retention_until_daa
            || self.retention_until_daa == u64::MAX
        {
            return Err(invalid("invalid prospective GC2 Panel terms"));
        }
        Ok(())
    }
    pub fn enrollment_id(&self) -> io::Result<Hash64> {
        self.validate()?;
        digest(b"MISAKA/PALW/GC2/common-panel-id/v1", self)
    }
    pub fn consent_message(&self, owner: &MLDSA87VerificationKey) -> io::Result<Hash64> {
        self.validate()?;
        digest(ENROLLMENT_DOMAIN, &(self, owner.as_slice()))
    }
    pub fn check_registration(&self, profile: Gc2Profile, row: &ExecRegistration<'_>) -> io::Result<()> {
        self.validate()?;
        let terms = row.gc2_terms.ok_or_else(|| invalid("legacy registration cannot enroll GC2 roles"))?;
        terms.check_profile(profile, row).map_err(|_| invalid("GC2 Panel changes signed registration profile"))?;
        let quote = row.quote.ok_or_else(|| invalid("GC2 Panel needs the original funded quote"))?;
        if self.protocol_profile != profile.id()
            || self.registration_id != Hash64::from_bytes(row.key)
            || self.model != row.class_id
            || self.resource_envelope != terms.resource_envelope
            || self.not_before_daa != row.open_daa
            || self.until_daa_exclusive != row.deadline_exclusive_daa
            || self.retention_until_daa != quote.deadline
            || row.court_policy.is_none()
            || !row.ticket_qualified_panel
        {
            return Err(invalid("GC2 Panel changes original model, resource or deadlines"));
        }
        Ok(())
    }
    /// Raw registry projection. The native state owner independently supplies
    /// the actual operator, mature epoch and retained bond source.
    pub(crate) fn registration(&self, operator: Hash64, epoch_length: u64) -> io::Result<PanelRegistration> {
        self.validate()?;
        if operator == Hash64::default() || epoch_length == 0 {
            return Err(invalid("GC2 Panel native operator or epoch missing"));
        }
        let id = self.enrollment_id()?;
        let schedule = (id, self.not_before_daa, self.until_daa_exclusive, self.exec_slot);
        Ok(PanelRegistration {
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
            g14_service_schedule: digest(b"MISAKA/PALW/GC2/common-panel-g14/v1", &schedule)?,
            gate_c_service_schedule: digest(b"MISAKA/PALW/GC2/common-panel-gate-c/v1", &schedule)?,
            shared_resource_envelope: self.resource_envelope,
            retention_contract: digest(b"MISAKA/PALW/GC2/common-panel-retention/v1", &(id, self.retention_until_daa))?,
        })
    }
    pub fn reservation_slot(&self, position: u16) -> io::Result<Hash64> {
        digest(b"MISAKA/PALW/GC2/common-panel-reserved-position/v1", &(self.enrollment_id()?, position))
    }
}
pub struct PanelEnrollment<'a> {
    pub terms: PanelEnrollmentTerms,
    pub context: &'a [u8],
    pub descriptor: &'a [u8],
    pub registration_signature: &'a [u8; 4627],
    pub owner_signature: &'a [u8; 4627],
    pub worker_signature: &'a [u8; 4627],
}
impl<'a> PanelEnrollment<'a> {
    /// Validate fixed lengths before deserializing or allocating any context.
    pub fn decode(raw: &'a [u8]) -> io::Result<Self> {
        if !(ENROLLMENT_FIXED_BYTES..=MAX_ENROLLMENT_BYTES).contains(&raw.len()) || !raw.starts_with(ENROLLMENT_TAG) {
            return Err(invalid("invalid GC2 Panel enrollment extent"));
        }
        let at = 8 + PanelEnrollmentTerms::WIRE_BYTES;
        let count = u32::from_le_bytes(raw[at..at + 4].try_into().unwrap()) as usize;
        let descriptor_at = at
            .checked_add(4)
            .and_then(|n| n.checked_add(count))
            .filter(|n| n.checked_add(4).is_some_and(|end| end <= raw.len()))
            .ok_or_else(|| invalid("short GC2 Panel descriptor opening"))?;
        let descriptor_len = u32::from_le_bytes(raw[descriptor_at..descriptor_at + 4].try_into().unwrap()) as usize;
        if count == 0
            || count > MAX_CONTEXT_BYTES
            || descriptor_len == 0
            || descriptor_len > MAX_DESCRIPTOR_BYTES
            || ENROLLMENT_FIXED_BYTES.checked_add(count).and_then(|n| n.checked_add(descriptor_len)) != Some(raw.len())
        {
            return Err(invalid("invalid GC2 Panel context or descriptor length"));
        }
        let terms: PanelEnrollmentTerms = borsh::from_slice(&raw[8..at])?;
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
            .map_err(|_| invalid("GC2 Panel original registration signature invalid"))?;
        self.terms.check_registration(profile, &row)?;
        let message = self.terms.consent_message(owner)?;
        let worker = MLDSA87VerificationKey::new(self.terms.worker_key);
        for (key, sig) in [(owner, self.owner_signature), (&worker, self.worker_signature)] {
            misaka_pq_auth::ml87::verify_portable(key, message.as_byte_slice(), ENROLLMENT_DOMAIN, &MLDSA87Signature::new(*sig))
                .map_err(|_| invalid("invalid new GC2 Panel owner or worker consent"))?;
        }
        Ok(row)
    }
}
pub fn encode_enrollment(
    terms: &PanelEnrollmentTerms,
    context: &[u8],
    descriptor: &[u8],
    registration_signature: &[u8; 4627],
    owner_signature: &[u8; 4627],
    worker_signature: &[u8; 4627],
) -> io::Result<Vec<u8>> {
    terms.validate()?;
    if context.is_empty() || context.len() > MAX_CONTEXT_BYTES || descriptor.is_empty() || descriptor.len() > MAX_DESCRIPTOR_BYTES {
        return Err(invalid("GC2 Panel context outside bounds"));
    }
    let mut raw = Vec::new();
    raw.try_reserve_exact(ENROLLMENT_FIXED_BYTES + context.len() + descriptor.len())
        .map_err(|_| io::Error::new(io::ErrorKind::WouldBlock, "GC2 enrollment packet allocation unavailable"))?;
    raw.extend_from_slice(ENROLLMENT_TAG);
    BorshSerialize::serialize(terms, &mut raw)?;
    raw.extend_from_slice(&(context.len() as u32).to_le_bytes());
    raw.extend_from_slice(context);
    raw.extend_from_slice(&(descriptor.len() as u32).to_le_bytes());
    raw.extend_from_slice(descriptor);
    for signature in [registration_signature, owner_signature, worker_signature] {
        raw.extend_from_slice(signature);
    }
    Ok(raw)
}
crate::palw_native_resource_v1::native_struct!(PanelEnrollmentTerms;version,protocol_profile,registration_id,exec_slot,
    model,bond,worker_key,role_generation,gate_c_capital,g14_liability,not_before_daa,until_daa_exclusive,retention_until_daa,resource_envelope);
crate::palw_native_resource_v1::wire::wire_struct!(PanelEnrollmentTerms;u16,Hash64,Hash64,u64,Hash64,PalwBondKeyV2,
    [u8;2592],u64,u64,u64,u64,u64,u64,Hash64);

#[cfg(test)]
mod tests {
    use super::*;
    fn terms() -> PanelEnrollmentTerms {
        let h = Hash64::from_u64_word;
        PanelEnrollmentTerms {
            version: 1,
            protocol_profile: h(1),
            registration_id: h(2),
            exec_slot: 0,
            model: h(3),
            bond: PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(4), 0)),
            worker_key: [5; 2592],
            role_generation: 1,
            gate_c_capital: 40,
            g14_liability: 5,
            not_before_daa: 10,
            until_daa_exclusive: 20,
            retention_until_daa: 30,
            resource_envelope: h(6),
        }
    }
    #[test]
    fn exact_opening_cannot_change_profile_slot_or_consent_role() {
        let t = terms();
        assert_eq!(borsh::to_vec(&t).unwrap().len(), 2974);
        let raw = encode_enrollment(&t, &[1, 2, 3], &[4], &[0; 4627], &[0; 4627], &[0; 4627]).unwrap();
        assert_eq!(raw.len(), 16875);
        assert_eq!(PanelEnrollment::decode(&raw).unwrap().terms, t);
        let owner = MLDSA87VerificationKey::new([7; 2592]);
        let msg = t.consent_message(&owner).unwrap();
        let mut other = t.clone();
        other.exec_slot = 1;
        assert_ne!(msg, other.consent_message(&owner).unwrap());
        other = t.clone();
        other.protocol_profile = Hash64::from_u64_word(8);
        assert_ne!(msg, other.consent_message(&owner).unwrap());
        let mut bad = raw.clone();
        bad[8 + 2974..8 + 2974 + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(PanelEnrollment::decode(&bad).is_err());
        assert!(PanelEnrollment::decode(&raw[..raw.len() - 1]).is_err());
        let mut tail = raw;
        tail.push(0);
        assert!(PanelEnrollment::decode(&tail).is_err());
    }
}
