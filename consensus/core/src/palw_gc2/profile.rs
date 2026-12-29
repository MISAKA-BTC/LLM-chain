//! Independently pinned isolated GC2 rules. No derived GC2 ID is fed back
//! into Params, the legacy schedule, or this manifest's canonical preimage.
use super::{Gc2IdentityError, attestation::Threshold, commitment};
use crate::{Hash64, config::params::Params, header::GC2_HEADER_VERSION, palw_state_v2::gc2_dealer_fold::IsolatedDealerDescriptor};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_hashes::Hash;
use kaspa_math::Uint512;
use std::io;

pub const MANIFEST_MAGIC: &[u8; 8] = b"MSKGC201";
pub const MANIFEST_VERSION: u16 = 1;
pub const PANEL_V2_MANIFEST_MAGIC: &[u8; 8] = b"MSKGC202";
pub const EXEC_ANNEX_MAGIC: &[u8; 8] = b"MSKGC203";
pub const MAX_MANIFEST_BYTES: usize = 4096;
pub const MATURITY_RULES_DOMAIN: &[u8] = b"MISAKA/PALW/MOE3/maturity-sweep/v1";

pub const FORFEITURE_RULES_DOMAIN: &[u8] = b"MISAKA/isolated/MOE3-worker-forfeiture/v1";

/// Version 1 authorizes only the unissued worker purchase leg D. It creates
/// no authority over LP funds, service fees, old registrations or old awards.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
#[cfg_attr(feature = "private-integration-config", derive(serde::Deserialize))]
#[cfg_attr(feature = "private-integration-config", serde(deny_unknown_fields))]
pub struct ForfeitureRules {
    pub version: u16,
    pub from_daa: u64,
}
impl ForfeitureRules {
    pub fn validate(&self, bootstrap_daa: u64) -> Result<(), ProfileError> {
        if self.version != 1 || self.from_daa <= bootstrap_daa || self.from_daa == u64::MAX {
            return Err(ProfileError::Boundary);
        }
        Ok(())
    }
    pub fn terms_id(&self) -> Result<Hash64, ProfileError> {
        if self.version != 1 || self.from_daa == 0 || self.from_daa == u64::MAX {
            return Err(ProfileError::Boundary);
        }
        Ok(commitment(FORFEITURE_RULES_DOMAIN, self)?)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
#[cfg_attr(feature = "private-integration-config", derive(serde::Deserialize))]
#[cfg_attr(feature = "private-integration-config", serde(deny_unknown_fields))]
pub struct MaturityRules {
    pub from_daa: u64,
    pub max_original_depth: u64,
    pub max_custody_bytes: u64,
    pub max_progress_bytes: u64,
}
impl MaturityRules {
    pub fn validate(&self, bootstrap_daa: u64) -> Result<(), ProfileError> {
        if self.from_daa <= bootstrap_daa
            || self.from_daa == u64::MAX
            || [self.max_original_depth, self.max_custody_bytes, self.max_progress_bytes].iter().any(|n| *n == 0 || *n == u64::MAX)
            || self.max_custody_bytes.checked_add(self.max_progress_bytes).is_none()
        {
            return Err(ProfileError::Limits);
        }
        let variable = self.max_original_depth.checked_mul(216).ok_or(ProfileError::Limits)?;
        let progress = variable.checked_add(150).ok_or(ProfileError::Limits)?;
        let custody = variable.checked_add(506).ok_or(ProfileError::Limits)?;
        if self.max_progress_bytes < progress
            || self.max_custody_bytes < custody.max(crate::palw_state_v2::moe3_award::MAX_DEFERRED_AWARD_CUSTODY_BYTES as u64)
            || usize::try_from(self.max_original_depth).is_err()
            || usize::try_from(self.max_progress_bytes).is_err()
            || usize::try_from(self.max_custody_bytes).is_err()
        {
            return Err(ProfileError::Limits);
        }
        Ok(())
    }
    pub fn terms_id(&self, network: Hash64, genesis: Hash64) -> Result<Hash64, ProfileError> {
        Ok(commitment(MATURITY_RULES_DOMAIN, &(network, genesis, self))?)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
#[cfg_attr(feature = "private-integration-config", derive(serde::Deserialize))]
#[cfg_attr(feature = "private-integration-config", serde(deny_unknown_fields))]
pub struct BootstrapCommitments {
    pub block: Hash64,
    pub daa_score: u64,
    pub blue_score: u64,
    pub palw_state: Hash64,
    pub utxo_state: Hash64,
    pub evm_state: Hash64,
    pub effective_order: Hash64,
    pub certified_index: Hash64,
    pub pending_liabilities: Hash64,
    pub retained_material: Hash64,
    pub legacy_identity: Hash,
    pub legacy_schedule: Hash,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
#[cfg_attr(feature = "private-integration-config", derive(serde::Deserialize))]
#[cfg_attr(feature = "private-integration-config", serde(deny_unknown_fields))]
pub struct HistoryLimits {
    pub max_merge_groups: u32,
    pub max_accepted_transactions: u32,
    pub max_parent_reads: u32,
    pub max_parent_edges: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
#[cfg_attr(feature = "private-integration-config", derive(serde::Deserialize))]
#[cfg_attr(feature = "private-integration-config", serde(deny_unknown_fields))]
pub struct CertificationRules {
    pub faults: u16,
    pub max_positions: u16,
    pub max_population: u32,
    pub max_reservations_per_panel: u16,
    pub minimum_liability_per_position: u64,
    pub max_replay_window_daa: u64,
    pub max_certificate_bytes: u32,
    pub max_certificates_per_block: u16,
    pub max_observed_certificates: u32,
}

/// All values are supplied by the isolated adoption authority. No public or
/// shipped preset supplies defaults. Old paid-genesis bytes remain untouched.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "private-integration-config", derive(serde::Deserialize))]
#[cfg_attr(feature = "private-integration-config", serde(deny_unknown_fields))]
pub struct IsolatedGc2Manifest {
    /// Inner service protocol. The annex envelope retains P2 semantics.
    pub exec_annex: Option<ExecAnnexV1>,
    pub version: u16,
    pub network: Hash64,
    pub genesis: Hash64,
    pub header_version: u16,
    pub activation_daa: u64,
    pub bootstrap: BootstrapCommitments,
    pub history: HistoryLimits,
    pub certification: CertificationRules,
    pub dealer: IsolatedDealerDescriptor,
    #[cfg_attr(feature = "private-integration-config", serde(deserialize_with = "confirmation_work_bytes"))]
    pub confirmation_work_le: [u8; 64],
    pub confirmation_depth: u32,
    /// Independent prospective G05 sweep; None leaves the old state/root path.
    pub maturity: Option<MaturityRules>,
    pub forfeiture: Option<ForfeitureRules>,
}

/// MSKGC203 extends the exact MSKGC202 body. History bounds are shared.
/// Keep the old inline encodings byte-for-byte, including nested retained rows.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
#[cfg_attr(feature = "private-integration-config", derive(serde::Deserialize))]
#[cfg_attr(feature = "private-integration-config", serde(deny_unknown_fields))]
pub struct ExecAnnexV1 {
    pub version: u16,
    pub activation_daa: u64,
    pub tx_profile: Hash64,
    pub schedule_id: Hash64,
}

#[cfg(feature = "private-integration-config")]
fn confirmation_work_bytes<'de, D: serde::Deserializer<'de>>(input: D) -> Result<[u8; 64], D::Error> {
    let bytes: Vec<u8> = serde::Deserialize::deserialize(input)?;
    bytes.try_into().map_err(|_| serde::de::Error::custom("expected 64 little-endian work bytes"))
}

impl BorshSerialize for IsolatedGc2Manifest {
    fn serialize<W: io::Write>(&self, w: &mut W) -> io::Result<()> {
        if !matches!(self.version, 1 | 2) || self.exec_annex.is_some() && self.version != 2 {
            return Err(profile_io(ProfileError::Version));
        }
        let wire = if self.exec_annex.is_some() { 3u16 } else { self.version };
        (wire, self.network, self.genesis, self.header_version, self.activation_daa, self.bootstrap,
            self.history, self.certification, self.dealer, self.confirmation_work_le, self.confirmation_depth,
            self.maturity, self.forfeiture).serialize(w)?;
        if let Some(annex) = self.exec_annex { annex.serialize(w)?; }
        Ok(())
    }
}

impl BorshDeserialize for IsolatedGc2Manifest {
    fn deserialize_reader<R: io::Read>(r: &mut R) -> io::Result<Self> {
        let wire = u16::deserialize_reader(r)?;
        if !matches!(wire, 1..=3) { return Err(profile_io(ProfileError::Version)); }
        let (network, genesis, header_version, activation_daa, bootstrap, history, certification, dealer,
            confirmation_work_le, confirmation_depth, maturity, forfeiture) = BorshDeserialize::deserialize_reader(r)?;
        let exec_annex = if wire == 3 { Some(ExecAnnexV1::deserialize_reader(r)?) } else { None };
        Ok(Self { version: if wire == 3 { 2 } else { wire }, network, genesis, header_version, activation_daa,
            bootstrap, history, certification, dealer, confirmation_work_le, confirmation_depth, maturity, forfeiture, exec_annex })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProfileError {
    Encoding,
    Version,
    NotIsolated,
    Network,
    LegacyRules,
    Boundary,
    Bootstrap,
    Limits,
    Certification,
    Dealer,
}
impl From<Gc2IdentityError> for ProfileError {
    fn from(_: Gc2IdentityError) -> Self {
        Self::Encoding
    }
}

impl IsolatedGc2Manifest {
    pub fn validate(&self) -> Result<(), ProfileError> {
        if !matches!(self.version, MANIFEST_VERSION | 2) || self.header_version != GC2_HEADER_VERSION {
            return Err(ProfileError::Version);
        }
        if self.network == Hash64::default() || self.genesis == Hash64::default() {
            return Err(ProfileError::Network);
        }
        if self.activation_daa == u64::MAX || self.activation_daa <= self.bootstrap.daa_score {
            return Err(ProfileError::Boundary);
        }
        if [
            self.bootstrap.block,
            self.bootstrap.palw_state,
            self.bootstrap.utxo_state,
            self.bootstrap.effective_order,
            self.bootstrap.certified_index,
            self.bootstrap.pending_liabilities,
            self.bootstrap.retained_material,
        ]
        .contains(&Hash64::default())
            || self.bootstrap.legacy_identity == Hash::default()
            || self.bootstrap.legacy_schedule == Hash::default()
        {
            return Err(ProfileError::Bootstrap);
        }
        if let Some(annex) = self.exec_annex {
            if self.version != 2 || annex.version != 1 || self.genesis == crate::config::genesis::PALW_T12_GENESIS.hash
                || annex.activation_daa <= self.activation_daa || annex.activation_daa >= self.dealer.enroll_until_daa
                || annex.tx_profile == Hash64::default() || annex.schedule_id == Hash64::default()
                || self.history.max_merge_groups < 2
            {
                return Err(ProfileError::Boundary);
            }
        }
        let bounds = self.history;
        if bounds.max_merge_groups == 0
            || bounds.max_accepted_transactions == 0
            || bounds.max_parent_reads == 0
            || bounds.max_parent_edges == 0
            || bounds.max_parent_reads < bounds.max_merge_groups - 1
            || bounds.max_parent_edges < bounds.max_parent_reads
        {
            return Err(ProfileError::Limits);
        }
        let cert = self.certification;
        if cert.faults == 0
            || Threshold::new(cert.faults, cert.max_positions).is_err()
            || cert.max_population == 0
            || cert.max_reservations_per_panel == 0
            || cert.minimum_liability_per_position == 0
            || cert.max_replay_window_daa == 0
            || cert.max_certificate_bytes == 0
            || cert.max_certificates_per_block == 0
            || cert.max_observed_certificates < u32::from(cert.max_certificates_per_block)
            || self.confirmation_work_le == [0; 64]
            || self.confirmation_depth == 0
        {
            return Err(ProfileError::Certification);
        }
        self.dealer.validate(0).map_err(|_| ProfileError::Dealer)?;
        if let Some(maturity) = self.maturity {
            maturity.validate(self.bootstrap.daa_score)?;
        }
        if let Some(rules) = self.forfeiture {
            rules.validate(self.bootstrap.daa_score)?;
            if self.maturity.is_none() {
                return Err(ProfileError::Boundary);
            }
        }
        Ok(())
    }

    /// Canonical raw terms, with explicit references to the previous rules.
    /// Neither an ambient current schedule nor a derived profile ID is read.
    pub fn contract_id(&self) -> Result<Hash64, ProfileError> {
        self.validate()?;
        let domain: &[u8] = match self.version {
            1 => b"MISAKA/PALW/GC2/isolated-protocol-profile/v1",
            2 if self.exec_annex.is_some() => b"MISAKA/PALW/GC2/isolated-protocol-profile/v3",
            2 => b"MISAKA/PALW/GC2/isolated-protocol-profile/v2",
            _ => return Err(ProfileError::Version),
        };
        Ok(commitment(domain, self)?)
    }

    pub fn dealer_profile_id(&self) -> Result<Hash64, ProfileError> {
        Ok(commitment(b"MISAKA/PALW/GC2/TB1/isolated-dealer-profile/v1", &(self.genesis, self.network, self.dealer))?)
    }

    pub fn maturity_rules_id(&self) -> Result<Option<Hash64>, ProfileError> {
        self.maturity.as_ref().map(|rules| rules.terms_id(self.network, self.genesis)).transpose()
    }

    pub fn forfeiture_rules_id(&self) -> Result<Option<Hash64>, ProfileError> {
        self.forfeiture.as_ref().map(ForfeitureRules::terms_id).transpose()
    }

    fn magic(&self) -> &'static [u8; 8] {
        if self.exec_annex.is_some() { EXEC_ANNEX_MAGIC }
        else if self.version == 2 { PANEL_V2_MANIFEST_MAGIC }
        else { MANIFEST_MAGIC }
    }

    /// Offline preparation only. This returns a new pin candidate, never an
    /// installed profile. Startup must independently audit all four sources.
    #[cfg(feature = "private-integration-config")]
    pub fn initial_annex_candidate(&self, observed: &[BootstrapCommitments]) -> Result<Self, ProfileError> {
        self.validate()?;
        let [first, second, third, fourth] = observed else { return Err(ProfileError::Bootstrap) };
        let requested = &self.bootstrap;
        if self.version != 2 || self.exec_annex.is_none()
            || first != second || first != third || first != fourth
            || first.block != requested.block || first.daa_score != requested.daa_score
            || first.blue_score != requested.blue_score || first.legacy_identity != requested.legacy_identity
            || first.legacy_schedule != requested.legacy_schedule
        {
            return Err(ProfileError::Bootstrap);
        }
        let candidate = Self { bootstrap: *first, ..*self };
        candidate.validate()?;
        Ok(candidate)
    }

    pub fn to_bytes(&self) -> io::Result<Vec<u8>> {
        self.validate().map_err(profile_io)?;
        let mut bytes = self.magic().to_vec();
        bytes.extend(borsh::to_vec(self)?);
        if bytes.len() > MAX_MANIFEST_BYTES {
            return Err(profile_io(ProfileError::Encoding));
        }
        Ok(bytes)
    }

    pub fn from_bytes(bytes: &[u8]) -> io::Result<Self> {
        if bytes.len() > MAX_MANIFEST_BYTES || !(bytes.starts_with(MANIFEST_MAGIC) || bytes.starts_with(PANEL_V2_MANIFEST_MAGIC) || bytes.starts_with(EXEC_ANNEX_MAGIC)) {
            return Err(profile_io(ProfileError::Encoding));
        }
        let manifest: Self = borsh::from_slice(&bytes[MANIFEST_MAGIC.len()..])?;
        manifest.validate().map_err(profile_io)?;
        if !bytes.starts_with(manifest.magic()) { return Err(profile_io(ProfileError::Version)); }
        Ok(manifest)
    }
}

fn profile_io(error: ProfileError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("invalid isolated GC2 manifest: {error:?}"))
}

/// This capability is created only after comparing the independent manifest
/// to the existing isolated Params. It does not audit the bootstrap databases.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Gc2Profile {
    manifest: IsolatedGc2Manifest,
    id: Hash64,
    dealer_id: Hash64,
    public_rules: Option<super::public_activation::PublicServiceRulesV1>,
    public_activation_id: Option<Hash64>,
    public_adoption_v2: Option<super::public_activation::PublicAdoptionV2>,
    prospective_capacity: Option<super::capacity_v1::IsolatedCapacityV1>,
    minimal_activation: Option<super::minimal_activation_v1::IsolatedMinimalActivationV1>,
    public_minimal: Option<super::public_minimal_activation_v1::PublicMinimalActivationV1>,
}
impl Gc2Profile {
    /// Local write ceiling on the isolated P2 predecessor only. The raw
    /// annex pins H before exec_annex_activation_daa() can return it. Never
    /// use this limit to grant a capability or judge another node's block.
    pub fn isolated_prefix_end(&self) -> Option<u64> {
        if self.public_activation_id.is_some() || self.minimal_activation.is_some() {
            return None;
        }
        Some(self.manifest.exec_annex?.activation_daa)
    }

    /// Blocks below H still require ordinary full validation. In particular,
    /// a valid final parent may advance the *next* virtual DAA beyond H.
    pub fn check_local_prefix_candidate(&self, daa: u64, trusted: bool) -> Result<(), crate::errors::block::RuleError> {
        if self.isolated_prefix_end().is_some_and(|end| trusted || daa >= end) {
            return Err(crate::errors::block::RuleError::LocalNativeCapacityUnavailable(
                crate::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>(
                    "isolated P2 predecessor", "only ordinary blocks before the pinned EXEC annex are available",
                ),
            ));
        }
        Ok(())
    }

    /// The isolated cut is named by its P2 manifest. A public P2 has no
    /// annex. Only the later, explicitly versioned Minimal contract can opt
    /// into one after checking the original Court, market and P2 identities.
    /// This only describes configured capability. Recheck each header DAA.
    pub fn exec_annex_activation_daa(&self) -> Option<u64> {
        if let Some(id) = self.public_activation_id {
            let m = self.public_minimal.as_ref()?;
            return (m.is_market_exec()
                && self.manifest.exec_annex.is_none() && self.minimal_activation.is_none()
                && m.prior_public_activation_id == id && m.base_profile_id == self.id
                && m.network == self.manifest.network && m.genesis == self.manifest.genesis
                && m.schedule.activation_daa == self.manifest.activation_daa
                && m.activation_daa > self.manifest.activation_daa)
                .then_some(m.activation_daa);
        }
        let a = self.manifest.exec_annex?;
        let m = self.minimal_activation.as_ref()?;
        (m.activation_daa == a.activation_daa && m.base_profile_id == self.id
            && m.schedule.purpose_domain == a.tx_profile && m.profile.carrier_policy == a.schedule_id)
            .then_some(a.activation_daa)
    }

    pub fn exec_annex_at(&self, daa: u64) -> bool {
        self.exec_annex_activation_daa().is_some_and(|at| daa >= at)
    }

    /// Check the selected lane and its actual budget, not just the activation
    /// height. A P2 base retained for old receipts has no new EXEC authority.
    pub(crate) fn exec_terms_match(
        self,
        daa: u64,
        genesis: Hash64,
        network: Hash64,
        schedule: &crate::palw_unified_carrier_and_eligibility_v1::schedule::SchedulePolicy,
        tx: &crate::palw_tx_profile::TxProfile,
    ) -> bool {
        if genesis != self.manifest.genesis || network != self.manifest.network || !self.exec_annex_at(daa) {
            return false;
        }
        self.market_payment_contract_at(daa).is_some_and(|original| {
            original.network == network
                && original.genesis == genesis
                && original.is_t13_market_1() == tx.t13_market_1.is_some()
                && original.schedule == *schedule
                && tx.matches_schedule(schedule)
        })
    }

    /// Reopen only an already accepted immutable Original under its retained
    /// native manifest. This is not a Config adoption or activation entry point
    /// and is deliberately unavailable to RPC/worker callers.
    pub(crate) fn from_retained_original(
        manifest: IsolatedGc2Manifest, work: &super::WorkContext,
        public: Option<super::public_activation::PublicActivationV1>,
    ) -> Result<Self, ProfileError> {
        manifest.validate()?;
        let id = manifest.contract_id()?;
        let dealer_id = manifest.dealer_profile_id()?;
        if work.protocol_profile != id || work.network_id != manifest.network || work.genesis_hash != manifest.genesis {
            return Err(ProfileError::LegacyRules);
        }
        if let Some(activation) = public {
            if activation.manifest != manifest { return Err(ProfileError::LegacyRules); }
            return Self::from_public_activation(activation);
        }
        if manifest.genesis == crate::config::genesis::PALW_T12_GENESIS.hash {
            return Err(ProfileError::LegacyRules);
        }
        Ok(Self { manifest, id, dealer_id, public_rules: None, public_activation_id: None, public_adoption_v2: None, prospective_capacity: None, minimal_activation: None, public_minimal: None })
    }

    pub fn adopt(params: &Params, manifest: IsolatedGc2Manifest) -> Result<Self, ProfileError> {
        manifest.validate()?;
        if !params.is_paid_devnet() {
            return Err(ProfileError::NotIsolated);
        }
        let network = crate::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
        if params.genesis.hash != manifest.genesis || network != manifest.network {
            return Err(ProfileError::Network);
        }
        if params.consensus_identity_id() != manifest.bootstrap.legacy_identity
            || params.consensus_schedule_id() != manifest.bootstrap.legacy_schedule
        {
            return Err(ProfileError::LegacyRules);
        }
        if let Some(existing) = params.isolated_gc2_dealer_descriptor() {
            if existing != &manifest.dealer {
                return Err(ProfileError::Dealer);
            }
        } else if manifest.dealer.from_daa < manifest.activation_daa {
            // A new independent descriptor cannot grant a retroactive role.
            return Err(ProfileError::Dealer);
        }
        let id = manifest.contract_id()?;
        // Dealer grants keep their existing, narrower scope and bytes.
        let dealer_id =
            commitment(b"MISAKA/PALW/GC2/TB1/isolated-dealer-profile/v1", &(manifest.genesis, manifest.network, manifest.dealer))?;
        Ok(Self { manifest, id, dealer_id, public_rules: None, public_activation_id: None, public_adoption_v2: None, prospective_capacity: None, minimal_activation: None, public_minimal: None })
    }

    /// Only a fully checked normal T12 configuration can create this capability.
    pub(crate) fn from_public_activation(
        activation: super::public_activation::PublicActivationV1,
    ) -> Result<Self, ProfileError> {
        activation.validate()?;
        let manifest = activation.manifest;
        Ok(Self { manifest, id: manifest.contract_id()?, dealer_id: manifest.dealer_profile_id()?,
            public_rules: Some(activation.rules), public_activation_id: Some(activation.id()?), public_adoption_v2: activation.adoption_v2, prospective_capacity: None, minimal_activation: None, public_minimal: None })
    }

    /// Computed only by successful public adoption; old profiles have no
    /// additional identity bytes.
    pub fn public_activation_id(self) -> Option<Hash64> {
        self.public_activation_id
    }

    pub fn public_activation(self) -> Option<super::public_activation::PublicActivationV1> {
        self.public_rules.map(|rules| super::public_activation::PublicActivationV1 {
            version: rules.version, manifest: self.manifest, rules, adoption_v2: self.public_adoption_v2,
        })
    }

    /// Additional supply is independent of the immutable base protocol ID.
    pub fn capacity(self) -> Option<super::capacity_v1::IsolatedCapacityV1> {
        self.prospective_capacity
    }

    pub fn public_minimal_activation(self) -> Option<super::public_minimal_activation_v1::PublicMinimalActivationV1> {
        self.public_minimal
    }

    pub fn public_minimal_activation_at(self, daa: u64) -> Option<super::public_minimal_activation_v1::PublicMinimalActivationV1> {
        self.public_minimal.filter(|v| daa >= v.activation_daa)
    }

    pub(crate) fn without_public_minimal_activation(mut self) -> Self {
        self.public_minimal = None;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_public_minimal_activation(self, value: super::public_minimal_activation_v1::PublicMinimalActivationV1) -> io::Result<Self> {
        self.with_public_minimal_and_court(value, None)
    }

    pub(crate) fn with_public_minimal_and_court(
        mut self,
        value: super::public_minimal_activation_v1::PublicMinimalActivationV1,
        court: Option<&super::public_court_activation_v1::PublicCourtActivationV1>,
    ) -> io::Result<Self> {
        let public = self.public_activation().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing public P2 V2"))?;
        value.validate_for_public(&public)?;
        value.check_exec_market(&public, court)?;
        if self.public_minimal.is_some_and(|old| old != value) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "existing public Minimal activation cannot be replaced"));
        }
        self.public_minimal = Some(value);
        Ok(self)
    }

    pub fn minimal_activation(self) -> Option<super::minimal_activation_v1::IsolatedMinimalActivationV1> {
        self.minimal_activation
    }

    pub fn minimal_activation_at(self, daa: u64) -> Option<super::minimal_activation_v1::IsolatedMinimalActivationV1> {
        self.minimal_activation.filter(|value| daa >= value.activation_daa)
    }

    pub(crate) fn without_minimal_activation(mut self) -> Self {
        self.minimal_activation = None;
        self
    }

    pub(crate) fn with_minimal_activation(mut self, value: super::minimal_activation_v1::IsolatedMinimalActivationV1)
        -> std::io::Result<Self>
    {
        value.validate_for_profile(&self.manifest)?;
        if self.public_activation_id.is_some() || self.minimal_activation.is_some_and(|old| old != value) {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData,
                "isolated MinimalGC2 cannot replace public or prior adoption"));
        }
        self.minimal_activation = Some(value);
        Ok(self)
    }

    pub fn capacity_at(self, daa: u64) -> Option<super::capacity_v1::IsolatedCapacityV1> {
        self.prospective_capacity.filter(|capacity| daa >= capacity.activation_daa)
    }

    pub(crate) fn without_capacity(mut self) -> Self {
        self.prospective_capacity = None;
        self
    }

    pub(crate) fn with_capacity(mut self, capacity: super::capacity_v1::IsolatedCapacityV1) -> std::io::Result<Self> {
        capacity.validate_for_profile(&self.manifest)?;
        if self.public_activation_id.is_some() || self.prospective_capacity.is_some_and(|old| old != capacity) {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "isolated capacity cannot replace public or prior adoption"));
        }
        self.prospective_capacity = Some(capacity);
        Ok(self)
    }

    pub fn id(self) -> Hash64 {
        self.id
    }
    pub fn dealer_id(self) -> Hash64 {
        self.dealer_id
    }
    pub fn manifest(&self) -> &IsolatedGc2Manifest {
        &self.manifest
    }
    pub fn active_at(self, daa: u64) -> bool {
        daa >= self.manifest.activation_daa
    }
    pub fn confirmation_work(self) -> Uint512 {
        Uint512::from_le_bytes(self.manifest.confirmation_work_le)
    }
    pub fn threshold(self) -> Threshold {
        Threshold::new(self.manifest.certification.faults, self.manifest.certification.max_positions)
            .expect("Gc2Profile adoption validates its threshold")
    }
}

crate::palw_native_resource_v1::native_struct!(Gc2Profile; manifest, id, dealer_id, public_rules, public_activation_id, public_adoption_v2, prospective_capacity, minimal_activation, public_minimal);
crate::palw_native_resource_v1::native_struct!(ForfeitureRules; version, from_daa);
crate::palw_native_resource_v1::native_struct!(MaturityRules; from_daa, max_original_depth, max_custody_bytes, max_progress_bytes);
crate::palw_native_resource_v1::native_struct!(BootstrapCommitments; block, daa_score, blue_score, palw_state, utxo_state, evm_state,
    effective_order, certified_index, pending_liabilities, retained_material, legacy_identity, legacy_schedule);
crate::palw_native_resource_v1::native_struct!(HistoryLimits; max_merge_groups, max_accepted_transactions, max_parent_reads, max_parent_edges);
crate::palw_native_resource_v1::native_struct!(CertificationRules; faults, max_positions, max_population, max_reservations_per_panel,
    minimum_liability_per_position, max_replay_window_daa, max_certificate_bytes, max_certificates_per_block, max_observed_certificates);
crate::palw_native_resource_v1::native_struct!(ExecAnnexV1; version, activation_daa, tx_profile, schedule_id);
crate::palw_native_resource_v1::native_struct!(IsolatedGc2Manifest; exec_annex, version, network, genesis, header_version, activation_daa,
    bootstrap, history, certification, dealer, confirmation_work_le, confirmation_depth, maturity, forfeiture);

#[cfg(test)]
pub(crate) fn fixture_profile(bootstrap: Hash64) -> Gc2Profile {
    let h = Hash64::from_u64_word;
    let mut confirmation = [0; 64];
    confirmation[0] = 1;
    let manifest = IsolatedGc2Manifest {
        exec_annex: None,
        version: 1,
        network: h(1),
        genesis: h(2),
        header_version: GC2_HEADER_VERSION,
        activation_daa: 20,
        bootstrap: BootstrapCommitments {
            block: bootstrap,
            daa_score: 10,
            blue_score: 10,
            palw_state: h(3),
            utxo_state: h(4),
            evm_state: Hash64::default(),
            effective_order: h(5),
            certified_index: h(6),
            pending_liabilities: h(7),
            retained_material: h(8),
            legacy_identity: Hash::from_bytes([1; 32]),
            legacy_schedule: Hash::from_bytes([2; 32]),
        },
        history: HistoryLimits { max_merge_groups: 32, max_accepted_transactions: 128, max_parent_reads: 32, max_parent_edges: 128 },
        certification: CertificationRules {
            faults: 1,
            max_positions: 4,
            max_population: 16,
            max_reservations_per_panel: 4,
            minimum_liability_per_position: 100,
            max_replay_window_daa: 100,
            max_certificate_bytes: 65536,
            max_certificates_per_block: 2,
            max_observed_certificates: 32,
        },
        dealer: IsolatedDealerDescriptor {
            from_daa: 20,
            enroll_until_daa: 200,
            max_active_slots: 4,
            max_trials: 32,
            capacity_policy: h(9),
        },
        confirmation_work_le: confirmation,
        confirmation_depth: 2,
        maturity: None,
        forfeiture: None,
    };
    let id = manifest.contract_id().unwrap();
    let dealer_id =
        commitment(b"MISAKA/PALW/GC2/TB1/isolated-dealer-profile/v1", &(manifest.genesis, manifest.network, manifest.dealer)).unwrap();
    Gc2Profile { manifest, id, dealer_id, public_rules: None, public_activation_id: None, public_adoption_v2: None, prospective_capacity: None, minimal_activation: None, public_minimal: None }
}

#[cfg(test)]
pub(crate) fn fixture_profile_p2(bootstrap: Hash64) -> Gc2Profile {
    let mut p = fixture_profile(bootstrap);
    p.manifest.version=2;
    p.id=p.manifest.contract_id().unwrap();
    p
}

#[cfg(test)]
pub(crate) fn fixture_minimal_profile(bootstrap: Hash64) -> Gc2Profile {
    let mut profile = fixture_profile_p2(bootstrap);
    profile.manifest.confirmation_depth = 1;
    profile.manifest.maturity = Some(MaturityRules {
        from_daa: 21, max_original_depth: 1, max_custody_bytes: 5921, max_progress_bytes: 366,
    });
    profile.id = profile.manifest.contract_id().unwrap();
    profile
}

#[cfg(test)]
pub(crate) fn fixture_exec_annex_profile() -> Gc2Profile {
    let (profile, mut activation) = super::minimal_activation_v1::fixture();
    activation.schedule.allocation_policy =
        crate::palw_unified_carrier_and_eligibility_v1::schedule::allocation::tx_policy_id(100, false).unwrap();
    fixture_with_annex(profile, activation)
}

#[cfg(test)]
pub(crate) fn fixture_with_annex(
    mut profile: Gc2Profile, mut activation: super::minimal_activation_v1::IsolatedMinimalActivationV1,
) -> Gc2Profile {
    let schedule_id = Params::fast_final600_schedule_id(&activation.schedule);
    activation.profile.carrier_policy = schedule_id;
    activation.profile.review.as_mut().unwrap().clock_policy = schedule_id;
    activation.profile.retarget.as_mut().unwrap().clock_policy = schedule_id;
    profile.manifest.exec_annex = Some(ExecAnnexV1 {
        version: 1, activation_daa: activation.activation_daa, tx_profile: activation.schedule.purpose_domain, schedule_id,
    });
    profile.id = profile.manifest.contract_id().unwrap();
    activation.base_profile_id = profile.id;
    profile.with_minimal_activation(activation).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;


    #[cfg(feature = "private-integration-config")]
    #[cfg(feature = "private-integration-config")]
    #[test]
    fn initial_annex_preparation_preserves_the_selected_point_and_all_non_root_terms() {
        let input = *fixture_exec_annex_profile().manifest();
        let mut rows = [input.bootstrap; 4];
        assert_eq!(input.initial_annex_candidate(&rows).unwrap(), input);
        assert!(input.initial_annex_candidate(&rows[..3]).is_err());
        assert!(input.initial_annex_candidate(&[input.bootstrap; 5]).is_err());
        assert!(IsolatedGc2Manifest { exec_annex: None, ..input }.initial_annex_candidate(&rows).is_err());
        for i in 0..4 {
            rows[i].retained_material = Hash64::from_u64_word(902);
            if i != 3 {
                assert!(input.initial_annex_candidate(&rows).is_err());
            }
        }
        let candidate = input.initial_annex_candidate(&rows).unwrap();
        assert_eq!(candidate, IsolatedGc2Manifest { bootstrap: rows[0], ..input });
        assert_ne!(candidate.contract_id().unwrap(), input.contract_id().unwrap());
        assert_eq!(IsolatedGc2Manifest::from_bytes(&candidate.to_bytes().unwrap()).unwrap(), candidate);
        let initial = input.bootstrap;
        for wrong in [
            BootstrapCommitments { block: Hash64::from_u64_word(903), ..initial },
            BootstrapCommitments { daa_score: initial.daa_score + 1, ..initial },
            BootstrapCommitments { blue_score: initial.blue_score + 1, ..initial },
            BootstrapCommitments { legacy_identity: Hash::from_bytes([22; 32]), ..initial },
            BootstrapCommitments { legacy_schedule: Hash::from_bytes([23; 32]), ..initial },
            BootstrapCommitments { pending_liabilities: Hash64::default(), ..initial },
        ] {
            assert!(input.initial_annex_candidate(&[wrong; 4]).is_err());
        }
    }

    #[test]
    fn isolated_prefix_is_exclusive_even_if_daa_skips_the_cut() {
        let active = fixture_exec_annex_profile();
        let prior = active.without_minimal_activation();
        let end = active.exec_annex_activation_daa().unwrap();
        assert_eq!(prior.exec_annex_activation_daa(), None);
        assert_eq!(prior.isolated_prefix_end(), Some(end));
        prior.check_local_prefix_candidate(end - 1, false).unwrap();
        for (daa, trusted) in [(0, true), (end - 1, true), (end, false), (end + 7, false), (u64::MAX, false)] {
            assert!(matches!(prior.check_local_prefix_candidate(daa, trusted),
                Err(crate::errors::block::RuleError::LocalNativeCapacityUnavailable(_))));
        }
        for other in [active, super::super::minimal_activation_v1::fixture().0] {
            assert_eq!(other.isolated_prefix_end(), None);
            other.check_local_prefix_candidate(end, false).unwrap();
            other.check_local_prefix_candidate(end, true).unwrap();
        }
    }

    #[test]
    fn isolated_court_schedule_binds_header_and_only_new_signed_openings() {
        use crate::{
            acceptance_data::{MergesetBlockAcceptanceData, AcceptedTxEntry},
            config::params::DEVNET_PARAMS,
            palw_gc2::{court_schedule, order::effective_acceptance_order},
            palw_tb1::winner_clock::{Policy, registration_terms_for_opening},
        };
        let manifest = IsolatedGc2Manifest::from_bytes(include_bytes!("fixtures/blue3710-isolated-p2.borsh")).unwrap();
        let profile = Gc2Profile { id: manifest.contract_id().unwrap(), dealer_id: manifest.dealer_profile_id().unwrap(), manifest,
            public_rules: None, public_activation_id: None, public_adoption_v2: None, prospective_capacity: None, minimal_activation: None, public_minimal: None };
        let fence = court_schedule::FROM_DAA;
        assert!(!court_schedule::active(profile, fence-1));
        assert!(court_schedule::active(profile, fence));
        let old = Policy { from_daa:40, notice:320, hard:165898, material:168900, liability:168900,
            data:140926, reexecution:640, filing:23502, adjudication:214, inclusion:40, daa_per_service_unit:41,
            replay_units_per_daa:27467753185, network_stock_bytes:134217728, evidence_bytes:9939228,
            source_body_bytes:500000, max_position_tiles:20800 };
        let mut params = DEVNET_PARAMS;
        params.net = crate::config::paid_devnet::NETWORK;
        params.genesis.hash = manifest.genesis;
        params.palw_winner_court_clock = Some(old);
        params.palw_bmr1_policy = Some(crate::palw_bmr1_consent::Policy {
            from_daa:40, panel_principal:1, registrant_principal:1, miner_cap:1, max_review_daa:2,
            unwind_units:2, service_period_daa:32,
        });
        let resolve = |p: &Params, anchor: u64, p2: bool|
            registration_terms_for_opening(p, fence+10, anchor, p2, fence+168843, fence+168964).unwrap().unwrap();
        assert_eq!(resolve(&params, fence, true), old);
        params.isolated_gc2 = Some(fixture_profile_p2(Hash64::from_u64_word(1)));
        assert_eq!(resolve(&params, fence, true), old);
        params.isolated_gc2 = Some(profile);
        assert_eq!(resolve(&params, fence-1, true), old);
        assert_eq!(resolve(&params, fence, false), old);
        let successor=resolve(&params, fence, true);
        assert_eq!(successor, court_schedule::revised(old).unwrap());
        assert!(registration_terms_for_opening(&params, fence, fence+1, true,200000,200010).is_err());
        assert!(registration_terms_for_opening(&params, fence, fence, true, fence+old.hard+1, fence+old.material).is_err());
        // On the identical parent/body an earlier binary and the successor agree
        // through the last old DAA. The successor changes its header commitment
        // at the fence, even with no new paid registration.
        let parent=manifest.bootstrap.block;
        let plan=effective_acceptance_order(profile,parent,&[parent],
            |_|Ok::<_,()>(None),|_,_|Ok(None)).unwrap();
        let group=[MergesetBlockAcceptanceData{block_hash:parent,accepted_transactions:vec![
            AcceptedTxEntry{index_within_block:0,transaction_id:Hash64::from_u64_word(9)}]}];
        let prior=plan.commitment(profile, fence-1, &group).unwrap();
        assert_eq!(prior,plan.commitment(profile, fence-2, &group).unwrap());
        let next=plan.commitment(profile,fence,&group).unwrap();
        assert_ne!(next,prior);
        assert_eq!(next,plan.commitment(profile,fence+1,&group).unwrap());
        assert_eq!(profile.manifest().confirmation_depth,2);
        assert_eq!(profile.manifest().confirmation_work_le[0],6);
    }

    #[test]
    fn gc2_profile_is_self_contained_and_has_separate_dealer_scope() {
        let profile = fixture_profile(Hash64::from_u64_word(42));
        let bytes = profile.manifest().to_bytes().unwrap();
        assert_eq!(bytes.len(), 948);
        assert_eq!(&bytes[..8], MANIFEST_MAGIC);
        let restored = IsolatedGc2Manifest::from_bytes(&bytes).unwrap();
        assert_eq!(restored, *profile.manifest());
        assert_eq!(restored.contract_id().unwrap(), profile.id());
        assert_ne!(profile.id(), profile.dealer_id());
        assert_eq!((profile.threshold().seats(), profile.threshold().approvals()), (4, 3));
        let mut other = restored;
        other.history.max_parent_edges += 1;
        assert_ne!(other.contract_id().unwrap(), profile.id());
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(IsolatedGc2Manifest::from_bytes(&trailing).is_err());
        assert!(IsolatedGc2Manifest::from_bytes(&bytes[..bytes.len() - 1]).is_err());
    }

    #[test]
    fn p2_manifest_requires_a_new_tag_and_signed_contract_domain() {
        let h=Hash64::from_u64_word;
        let old=fixture_profile(h(31));
        let p2=fixture_profile_p2(h(31));
        let old_bytes=old.manifest().to_bytes().unwrap();
        let new_bytes=p2.manifest().to_bytes().unwrap();
        assert_eq!(old_bytes.len(),new_bytes.len());
        assert_ne!(old.id(),p2.id());
        assert_eq!(old.dealer_id(),p2.dealer_id());
        assert_eq!(IsolatedGc2Manifest::from_bytes(&old_bytes).unwrap(),*old.manifest());
        assert_eq!(IsolatedGc2Manifest::from_bytes(&new_bytes).unwrap(),*p2.manifest());
        let mut crossed=new_bytes.clone();
        crossed[..8].copy_from_slice(&old_bytes[..8]);
        assert!(IsolatedGc2Manifest::from_bytes(&crossed).is_err());
        crossed=old_bytes;
        crossed[..8].copy_from_slice(&new_bytes[..8]);
        assert!(IsolatedGc2Manifest::from_bytes(&crossed).is_err());
    }

    #[test]
    fn exec_annex_is_versioned_in_both_envelopes_and_nested_rows() {
        use crate::palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1};
        let h = Hash64::from_u64_word;
        let (mut profile, mut activation) = super::super::minimal_activation_v1::fixture();
        let old = profile.manifest.to_bytes().unwrap();
        activation.schedule.allocation_policy =
            crate::palw_unified_carrier_and_eligibility_v1::schedule::allocation::tx_policy_id(100, false).unwrap();
        let schedule_id = Params::fast_final600_schedule_id(&activation.schedule);
        activation.profile.carrier_policy = schedule_id;
        activation.profile.review.as_mut().unwrap().clock_policy = schedule_id;
        activation.profile.retarget.as_mut().unwrap().clock_policy = schedule_id;
        let annex = ExecAnnexV1 { version: 1, activation_daa: activation.activation_daa,
            tx_profile: activation.schedule.purpose_domain, schedule_id };
        profile.manifest.exec_annex = Some(annex);
        let raw = profile.manifest.to_bytes().unwrap();
        assert_eq!(&raw[..8], EXEC_ANNEX_MAGIC);
        assert_eq!(&raw[10..old.len()], &old[10..]);
        assert_eq!(raw.len(), old.len() + 138);
        assert_eq!(IsolatedGc2Manifest::from_bytes(&raw).unwrap(), profile.manifest);
        for data in [&raw, &old] {
            let mut frame = NativeWireReaderV1::new(&data[8..], (data.len() - 8) as u64);
            IsolatedGc2Manifest::scan_native_wire_v1(&mut frame).unwrap();
            assert_eq!(frame.remaining(), 0);
        }
        let mut crossed = raw.clone();
        crossed[..8].copy_from_slice(PANEL_V2_MANIFEST_MAGIC);
        assert!(IsolatedGc2Manifest::from_bytes(&crossed).is_err());
        assert!(IsolatedGc2Manifest::from_bytes(&raw[..old.len()]).is_err());
        assert!(!profile.exec_annex_at(u64::MAX));
        let id = profile.manifest.contract_id().unwrap();
        assert_ne!(profile.id, id);
        activation.base_profile_id = id;
        profile.id = id;
        let active = profile.with_minimal_activation(activation).unwrap();
        assert!(!active.exec_annex_at(annex.activation_daa - 1));
        assert!(active.exec_annex_at(annex.activation_daa));
        for bad in [ExecAnnexV1 { schedule_id: h(992), ..annex }, ExecAnnexV1 { tx_profile: h(993), ..annex },
                    ExecAnnexV1 { activation_daa: annex.activation_daa + 1, ..annex }] {
            let changed = IsolatedGc2Manifest { exec_annex: Some(bad), ..profile.manifest };
            activation.base_profile_id = changed.contract_id().unwrap();
            assert_ne!(activation.base_profile_id, id);
            assert!(activation.validate_for_profile(&changed).is_err());
        }
    }

    #[test]
    fn gc2_maturity_limits_cover_exact_chain_rows_without_coupling_activation() {
        let profile = fixture_profile(Hash64::from_u64_word(42));
        let rules = MaturityRules { from_daa: 15, max_original_depth: 30, max_progress_bytes: 6630, max_custody_bytes: 6986 };
        rules.validate(10).unwrap();
        let mut manifest = *profile.manifest();
        manifest.maturity = Some(rules);
        manifest.validate().unwrap();
        assert_ne!(manifest.contract_id().unwrap(), profile.id());
        assert!(manifest.maturity_rules_id().unwrap().is_some());
        assert_ne!(
            rules.terms_id(manifest.network, manifest.genesis).unwrap(),
            MaturityRules { from_daa: 21, ..rules }.terms_id(manifest.network, manifest.genesis).unwrap()
        );
        assert!(MaturityRules { max_progress_bytes: 6629, ..rules }.validate(10).is_err());
        assert!(MaturityRules { max_custody_bytes: 6985, ..rules }.validate(10).is_err());
        assert!(MaturityRules { max_original_depth: u64::MAX - 1, ..rules }.validate(10).is_err());
        assert!(MaturityRules { from_daa: 10, ..rules }.validate(10).is_err());
        assert_eq!(manifest.to_bytes().unwrap().len(), 980);
    }

    #[test]
    fn gc2_forfeiture_requires_explicit_finite_new_terms() {
        let profile = fixture_profile(Hash64::from_u64_word(42));
        let mut manifest = *profile.manifest();
        assert_eq!(manifest.forfeiture_rules_id().unwrap(), None);
        let rules = ForfeitureRules { version: 1, from_daa: 30 };
        manifest.forfeiture = Some(rules);
        assert!(manifest.validate().is_err());
        manifest.maturity =
            Some(MaturityRules { from_daa: 25, max_original_depth: 1, max_progress_bytes: 366, max_custody_bytes: 5921 });
        manifest.validate().unwrap();
        let maturity = manifest.maturity.unwrap();
        for short_custody in 5905..5921 {
            assert!(MaturityRules { max_custody_bytes: short_custody, ..maturity }.validate(10).is_err());
        }
        assert_eq!(manifest.forfeiture_rules_id().unwrap(), Some(rules.terms_id().unwrap()));
        assert_ne!(manifest.contract_id().unwrap(), profile.id());
        assert_eq!(manifest.to_bytes().unwrap().len(), 990);
        for bad in [
            ForfeitureRules { version: 2, ..rules },
            ForfeitureRules { from_daa: 10, ..rules },
            ForfeitureRules { from_daa: u64::MAX, ..rules },
        ] {
            assert!(bad.validate(10).is_err());
        }
    }

    #[test]
    fn gc2_profile_has_no_public_or_implicit_activation() {
        let profile = fixture_profile(Hash64::from_u64_word(42));
        let params = crate::config::params::palw_t12_shipped_params();
        assert_eq!(Gc2Profile::adopt(&params, *profile.manifest()), Err(ProfileError::NotIsolated));
        assert!(!profile.active_at(19));
        assert!(profile.active_at(20));
        for kind in 0..5 {
            let mut manifest = *profile.manifest();
            match kind {
                0 => manifest.activation_daa = manifest.bootstrap.daa_score,
                1 => manifest.certification.faults = 0,
                2 => manifest.bootstrap.palw_state = Hash64::default(),
                3 => manifest.history.max_parent_reads = 0,
                _ => manifest.confirmation_work_le = [0; 64],
            }
            assert!(manifest.validate().is_err());
        }
    }
}
