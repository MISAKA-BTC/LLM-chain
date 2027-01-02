//! New-contract-only consent to keep real Court purpose lots on the RateClock.
//! The legacy signed carrier is nested verbatim. A new owner signature binds
//! every millisecond extension, its actual lot, principal and native funding.
use crate::{
    Hash64,
    palw_fast_final600::CycleTermsV1,
    palw_state_v2::{PalwBondKeyV2, PalwChainStateV2},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};
use borsh::{BorshDeserialize, BorshSerialize};
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};
use sha3::{Digest, Sha3_512};

pub const DOMAIN: &[u8] = b"MISAKA/PALW/MinimalGC2/native-duty-public-window/v1";
const MINER_TAG: &[u8; 8] = b"FCMSMIN1";
const SUPPLIER_TAG: &[u8; 8] = b"FCMSSUP1";
const PANEL_TAG: &[u8; 8] = b"FCMSPAN1";
const MAX_LEGACY_BYTES: usize = 32768;

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize, serde::Serialize, serde::Deserialize)]
pub enum DutyRoleV1 {
    Miner,
    Supplier,
    Panel,
}
impl DutyRoleV1 {
    fn tag(self) -> &'static [u8; 8] {
        match self {
            Self::Miner => MINER_TAG,
            Self::Supplier => SUPPLIER_TAG,
            Self::Panel => PANEL_TAG,
        }
    }
    fn legacy_tag(self) -> &'static [u8; 8] {
        match self {
            Self::Miner => b"FOW1PR01",
            Self::Supplier => b"G14SUP02",
            Self::Panel => b"G14LOT01",
        }
    }
    pub(crate) fn signatures(self) -> usize {
        if self == Self::Panel { 2 } else { 1 }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize, serde::Serialize, serde::Deserialize)]
pub struct DutyTermsV1 {
    pub version: u16,
    pub network: Hash64,
    pub profile: Hash64,
    pub cycle_terms: Hash64,
    pub registration: Hash64,
    pub claim: Hash64,
    pub role: DutyRoleV1,
    pub actor: Hash64,
    pub bond: PalwBondKeyV2,
    pub lot: u64,
    pub principal: u64,
    pub native_terms: Hash64,
    pub public_window_ms: u64,
    /// The original financial claim stays compactly held while owed.
    pub preserve_unresolved: bool,
}
crate::palw_native_resource_v1::wire::wire_struct!(DutyTermsV1;
    u16,Hash64,Hash64,Hash64,Hash64,Hash64,u8,Hash64,PalwBondKeyV2,u64,u64,Hash64,u64,bool);
impl crate::palw_native_resource_v1::NativeHeapV1 for DutyTermsV1 {
    fn native_heap_v1(&self, _: &str) -> crate::palw_native_resource_v1::NativeCoverageV1 {
        crate::palw_native_resource_v1::NativeCoverageV1::zero()
    }
}
impl DutyTermsV1 {
    pub fn new(
        cycle: CycleTermsV1,
        registration: Hash64,
        claim: Hash64,
        role: DutyRoleV1,
        actor: Hash64,
        bond: PalwBondKeyV2,
        lot: u64,
        principal: u64,
        legacy: &[u8],
    ) -> Result<Self, &'static str> {
        cycle.validate()?;
        let result = Self {
            version: 1,
            network: cycle.network,
            profile: cycle.profile,
            cycle_terms: cycle.id(),
            registration,
            claim,
            role,
            actor,
            bond,
            lot,
            principal,
            native_terms: native_terms(legacy),
            public_window_ms: super::winner_capacity::fast_court::PUBLIC_CHALLENGE_MS,
            preserve_unresolved: true,
        };
        result.check_cycle(cycle, registration, claim)?;
        if !legacy.starts_with(role.legacy_tag()) {
            return Err("FastCourt duty wraps another native responsibility");
        }
        Ok(result)
    }
    pub fn check_cycle(self, cycle: CycleTermsV1, registration: Hash64, claim: Hash64) -> Result<(), &'static str> {
        cycle.validate()?;
        if self.version != 1
            || self.network != cycle.network
            || self.profile != cycle.profile
            || self.cycle_terms != cycle.id()
            || self.registration != registration
            || self.claim != claim
            || self.public_window_ms != super::winner_capacity::fast_court::PUBLIC_CHALLENGE_MS
            || !self.preserve_unresolved
            || self.lot == 0
            || self.principal == 0
            || [self.network, self.profile, self.cycle_terms, self.registration, self.claim, self.actor, self.native_terms]
                .contains(&Hash64::default())
        {
            return Err("FastCourt ms duty differs from the signed new contract");
        }
        Ok(())
    }
    pub fn message(self) -> [u8; 64] {
        Sha3_512::new()
            .chain_update(DOMAIN)
            .chain_update(borsh::to_vec(&self).expect("fixed ms Court responsibility"))
            .finalize()
            .into()
    }
    pub fn wrap(self, legacy: &[u8], signatures: &[&MLDSA87Signature]) -> Result<Vec<u8>, &'static str> {
        if legacy.len() > MAX_LEGACY_BYTES
            || !legacy.starts_with(self.role.legacy_tag())
            || native_terms(legacy) != self.native_terms
            || signatures.len() != self.role.signatures()
        {
            return Err("FastCourt wrapper differs from its signed native bytes");
        }
        let mut result = self.role.tag().to_vec();
        result.extend((legacy.len() as u32).to_le_bytes());
        result.extend(legacy);
        result.extend(borsh::to_vec(&self).map_err(|_| "FastCourt responsibility encoding")?);
        for sig in signatures {
            result.extend(sig.as_slice());
        }
        Ok(result)
    }
}
pub fn native_terms(legacy: &[u8]) -> Hash64 {
    Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/PALW/FastCourt/native-carrier/v1").chain_update(legacy).finalize().into())
}
pub fn role(payload: &[u8]) -> Option<DutyRoleV1> {
    [DutyRoleV1::Miner, DutyRoleV1::Supplier, DutyRoleV1::Panel].into_iter().find(|r| payload.starts_with(r.tag()))
}
pub(crate) fn parts(payload: &[u8]) -> Result<Option<(DutyRoleV1, &[u8], &[u8])>, &'static str> {
    let Some(role) = role(payload) else { return Ok(None) };
    let (len, rest) = payload[8..].split_first_chunk::<4>().ok_or("short FastCourt duty wrapper")?;
    let len = u32::from_le_bytes(*len) as usize;
    if len > MAX_LEGACY_BYTES {
        return Err("oversized FastCourt native responsibility");
    }
    let (legacy, tail) = rest.split_at_checked(len).ok_or("truncated FastCourt native responsibility")?;
    if !legacy.starts_with(role.legacy_tag()) {
        return Err("FastCourt wrapper changes native duty role");
    }
    Ok(Some((role, legacy, tail)))
}
/// Untrusted routing hints for a bounded local template search. Admission
/// still authenticates both owner signatures and the nested native consents.
pub(crate) fn original_template_terms(payload: &[u8]) -> Option<DutyTermsV1> {
    let (role, legacy, mut tail) = parts(payload).ok()??;
    let expected = match role {
        DutyRoleV1::Miner => 8 + 68 + crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN,
        DutyRoleV1::Supplier => super::material_supplier::FUNDED_PAYLOAD_BYTES,
        DutyRoleV1::Panel => return None,
    };
    if legacy.len() != expected {
        return None;
    }
    let terms = DutyTermsV1::deserialize(&mut tail).ok()?;
    (tail.len() == crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN
        && terms.version == 1
        && terms.role == role
        && terms.native_terms == native_terms(legacy))
    .then_some(terms)
}

pub(crate) fn legacy_payload(payload: &[u8]) -> Result<&[u8], &'static str> {
    Ok(parts(payload)?.map_or(payload, |(_, legacy, _)| legacy))
}
/// Constructed only after the actual bond owner signs these exact bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VerifiedDutyConsentV1 {
    pub(crate) terms: DutyTermsV1,
}
// The verified token has no heap fields. It is not a public wire object and
// deliberately has no Borsh or NativeWireScan implementation: only verify()
// can create it from the exact signed DutyTermsV1 and legacy carrier bytes.
impl crate::palw_native_resource_v1::NativeHeapV1 for VerifiedDutyConsentV1 {
    fn native_heap_v1(&self, path: &str) -> crate::palw_native_resource_v1::NativeCoverageV1 {
        crate::palw_native_resource_v1::NativeHeapV1::native_heap_v1(&self.terms, path)
    }
}
impl VerifiedDutyConsentV1 {
    pub fn terms(self) -> DutyTermsV1 {
        self.terms
    }
}
pub(crate) fn verify(
    state: &PalwChainStateV2,
    payload: &[u8],
    approval: Option<&MLDSA87VerificationKey>,
) -> Result<VerifiedDutyConsentV1, &'static str> {
    let (role, legacy, mut tail) = parts(payload)?.ok_or("missing FastCourt owner ms consent")?;
    let terms = DutyTermsV1::deserialize(&mut tail).map_err(|_| "invalid FastCourt ms responsibility")?;
    if terms.role != role || terms.native_terms != native_terms(legacy) {
        return Err("FastCourt duty native commitment differs");
    }
    let record = state.bond(&terms.bond).ok_or("FastCourt owner bond missing")?;
    let owner = MLDSA87VerificationKey::new(record.pubkey.as_slice().try_into().map_err(|_| "invalid FastCourt bond owner key")?);
    let message = terms.message();
    if role == DutyRoleV1::Panel {
        let approval = approval.ok_or("FastCourt PANEL signer missing")?;
        if super::panel_reply_carrier::actor_id(approval) != terms.actor {
            return Err("FastCourt PANEL actor differs");
        }
        let (sig, rest) = tail.split_first_chunk().ok_or("short FastCourt PANEL consent")?;
        tail = rest;
        misaka_pq_auth::ml87::verify(approval, &message, DOMAIN, &MLDSA87Signature::new(*sig))
            .map_err(|_| "invalid FastCourt PANEL ms signature")?;
    } else if approval.is_some() || terms.actor != record.operator_id {
        return Err("FastCourt owner actor differs");
    }
    let sig = MLDSA87Signature::new(tail.try_into().map_err(|_| "invalid FastCourt owner signature length")?);
    misaka_pq_auth::ml87::verify(&owner, &message, DOMAIN, &sig).map_err(|_| "invalid FastCourt owner ms signature")?;
    Ok(VerifiedDutyConsentV1 { terms })
}
pub(crate) fn original(
    state: &PalwChainStateV2,
    txs: &[Transaction],
    cycle: Option<CycleTermsV1>,
    registration: Hash64,
    claim: Hash64,
    producer: Option<PalwBondKeyV2>,
    supplier: Option<super::material_supplier::SupplierTerms>,
) -> Result<Option<[VerifiedDutyConsentV1; 2]>, &'static str> {
    let mut miner = None;
    let mut supply = None;
    for tx in txs.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE) {
        let Some(role) = role(&tx.payload) else { continue };
        let cycle = cycle.ok_or("legacy Original cannot extend Court duties in milliseconds")?;
        let verified = verify(state, &tx.payload, None)?;
        verified.terms.check_cycle(cycle, registration, claim)?;
        let destination = match role {
            DutyRoleV1::Miner if Some(verified.terms.bond) == producer => &mut miner,
            DutyRoleV1::Supplier
                if supplier.is_some_and(|s| {
                    (s.bond, s.lot, s.principal) == (verified.terms.bond, verified.terms.lot, verified.terms.principal)
                }) =>
            {
                &mut supply
            }
            _ => return Err("FastCourt duty owner or actual native lot differs"),
        };
        if destination.replace(verified).is_some() {
            return Err("duplicate FastCourt duty consent");
        }
    }
    match cycle {
        None => Ok(None),
        Some(_) => Ok(Some([
            miner.ok_or("new FastCourt requires miner ms consent")?,
            supply.ok_or("new FastCourt requires supplier ms consent")?,
        ])),
    }
}
