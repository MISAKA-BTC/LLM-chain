//! GC2 draw after native authentication of the shared Panel snapshot and the
//! independent TB1 release. The result is constructed only by this module.

use super::{
    Gc2IdentityError,
    attestation::{AssignedPosition, AttestationError, FrozenSelection, PanelRegistration, Reservation},
    commitment,
};
pub use crate::palw_tb1::publication::gc2::VerifiedGateCRelease;
use crate::{Hash64, palw_econ_contracts_v1::palw_model_verification_draw_v1};
use borsh::BorshSerialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DrawError {
    Attestation(AttestationError),
    Identity(Gc2IdentityError),
    PolicyMismatch,
    PopulationMismatch,
    InvalidPopulation,
    InvalidSeed,
    InsufficientCapacity,
    DrawFailed,
}

impl From<AttestationError> for DrawError {
    fn from(error: AttestationError) -> Self {
        Self::Attestation(error)
    }
}

impl From<Gc2IdentityError> for DrawError {
    fn from(error: Gc2IdentityError) -> Self {
        Self::Identity(error)
    }
}

/// Identity of a native TB1 session and its committed dealer material. The
/// source owner verifies that the declared commitments describe separate
/// secret material and guards against reuse in the non-rollback journal.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize)]
pub struct SeedMaterial {
    pub session: Hash64,
    pub material: Hash64,
}

/// An authenticated transition ordinal within the Original's ledger history
/// makes ordering at the same block or DAA unambiguous. The caller supplies
/// the actual epoch, registry and prior-role material from that history.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize)]
pub struct DrawPolicy {
    pub freeze_position: u64,
    pub exec: SeedMaterial,
    pub g14_panel: SeedMaterial,
    pub gate_c: SeedMaterial,
    pub resources_and_cost: Hash64,
    pub minimum_liability_per_seat: u64,
    pub max_population: u32,
    pub max_reservations_per_panel: u16,
}

impl DrawPolicy {
    /// Version for the isolated stake-proportional draw with replacement.
    pub fn selection_rule(&self) -> Result<Hash64, DrawError> {
        Ok(commitment(b"MISAKA/PALW/GC2/stake-replacement-policy/v1", self)?)
    }
}

/// One pre-reserved paired resource slot and liability lot. The native owner
/// checks the exact amounts, exclusivity across roles and slots, and retention.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize)]
pub struct ReservedSeat {
    pub reservation: Reservation,
    pub liability: u64,
}

/// Registry projection from the authenticated, shared Panel pool. The native
/// owner resolves profile/model eligibility and net eligible bond after G14,
/// other roles and existing liabilities, before freezing this projection.
#[derive(BorshSerialize)]
pub struct SharedPanelCandidate<'a> {
    pub registration: &'a PanelRegistration,
    pub active: bool,
    pub mature_at_epoch: u64,
    pub supports_replay: bool,
    pub eligible_stake: u64,
    pub reservations: &'a [ReservedSeat],
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AuthenticatedDraw<'a> {
    frozen_selection: Hash64,
    seed_certificate: Hash64,
    positions: Vec<AssignedPosition<'a>>,
}

impl<'a> AuthenticatedDraw<'a> {
    pub fn frozen_selection(&self) -> Hash64 {
        self.frozen_selection
    }

    pub fn seed_certificate(&self) -> Hash64 {
        self.seed_certificate
    }

    pub fn positions(&self) -> &[AssignedPosition<'a>] {
        &self.positions
    }
}

/// The canonical population and reservations must be assembled in the
/// authenticated pre-share transition. Panel ordering is by PanelID; each
/// Panel's reservations retain their committed ledger order.
pub fn population_root(candidates: &[SharedPanelCandidate<'_>]) -> Result<Hash64, DrawError> {
    let mut ordered: Vec<_> = candidates.iter().collect();
    ordered.sort_unstable_by_key(|entry| entry.registration.panel_id);
    if ordered.windows(2).any(|pair| pair[0].registration.panel_id == pair[1].registration.panel_id) {
        return Err(DrawError::InvalidPopulation);
    }
    Ok(commitment(b"MISAKA/PALW/GC2/shared-panel-population/v1", &ordered)?)
}

/// Check the frozen pool and aggregate capacity before any share is opened.
/// A draw with replacement can still exceed one Panel's reserved capacity.
pub struct FrozenDraw<'snapshot, 'panel> {
    selection: Hash64,
    policy: DrawPolicy,
    eligible: BTreeMap<Hash64, &'snapshot SharedPanelCandidate<'panel>>,
    seats: u16,
}

pub fn prepare_draw<'snapshot, 'panel>(
    selection: &FrozenSelection,
    policy: &DrawPolicy,
    candidates: &'snapshot [SharedPanelCandidate<'panel>],
) -> Result<FrozenDraw<'snapshot, 'panel>, DrawError> {
    if policy.selection_rule()? != selection.selection_rule
        || policy.resources_and_cost != selection.resources_and_cost
        || policy.minimum_liability_per_seat == 0
        || policy.max_reservations_per_panel == 0
        || candidates.len() > policy.max_population as usize
        || candidates.iter().any(|entry| entry.reservations.len() > usize::from(policy.max_reservations_per_panel))
    {
        return Err(DrawError::PolicyMismatch);
    }
    if [policy.exec, policy.g14_panel, policy.gate_c]
        .iter()
        .any(|identity| identity.session == Hash64::default() || identity.material == Hash64::default())
        || [policy.exec, policy.g14_panel]
            .iter()
            .any(|prior| prior.session == policy.gate_c.session || prior.material == policy.gate_c.material)
    {
        return Err(DrawError::InvalidSeed);
    }
    if population_root(candidates)? != selection.population_root {
        return Err(DrawError::PopulationMismatch);
    }

    let mut actors = BTreeSet::new();
    let mut bonds = BTreeSet::new();
    let mut slots = BTreeSet::new();
    let mut lots = BTreeSet::new();
    let mut eligible = BTreeMap::new();
    let mut capacity = 0u128;
    for entry in candidates {
        let panel = entry.registration;
        let participant = panel.participant();
        if !actors.insert(participant.actor) || !bonds.insert(panel.bond_source) {
            return Err(DrawError::InvalidPopulation);
        }
        let mut reserved_liability = 0u128;
        for seat in entry.reservations {
            let Reservation { resource_slot, liability_lot } = seat.reservation;
            if resource_slot == Hash64::default()
                || liability_lot == Hash64::default()
                || seat.liability < policy.minimum_liability_per_seat
                || !slots.insert(resource_slot)
                || !lots.insert(liability_lot)
            {
                return Err(DrawError::InvalidPopulation);
            }
            reserved_liability += u128::from(seat.liability);
        }
        if reserved_liability > u128::from(entry.eligible_stake) {
            return Err(DrawError::InvalidPopulation);
        }
        if entry.active
            && entry.mature_at_epoch <= selection.selection_epoch
            && entry.supports_replay
            && panel.eligible_at(selection.selection_epoch)
            && !participant.overlaps(selection.miner)
            && !participant.overlaps(selection.g14_attestor)
            && !entry.reservations.is_empty()
        {
            eligible.insert(panel.bond_source, entry);
            capacity += entry.reservations.len() as u128;
        }
    }
    let seats = selection.threshold.seats();
    if capacity < u128::from(seats) {
        return Err(DrawError::InsufficientCapacity);
    }

    Ok(FrozenDraw { selection: selection.selection_id()?, policy: *policy, eligible, seats })
}

impl<'panel> FrozenDraw<'_, 'panel> {
    /// Resolve the single policy-pinned draw. Insufficient capacity yields no
    /// partial result, reduced threshold, substitution or retry. The native
    /// owner records the unique attempt and retains all reservations atomically.
    pub fn resolve(self, release: &VerifiedGateCRelease) -> Result<AuthenticatedDraw<'panel>, DrawError> {
        if release.frozen_selection() != self.selection
            || release.source() != self.policy.gate_c
            || release.first_share_position() <= self.policy.freeze_position
            || release.certificate() == Hash64::default()
        {
            return Err(DrawError::InvalidSeed);
        }
        let pool: Vec<_> = self.eligible.iter().map(|(bond, entry)| (bond.as_bytes(), entry.eligible_stake)).collect();
        let seed = commitment(b"MISAKA/PALW/GC2/independent-tb1-draw/v1", &(self.selection, release.source(), release.seed()))?;
        let seat_bonds = palw_model_verification_draw_v1(&seed.as_bytes(), &self.selection.as_bytes(), &pool, self.seats)
            .map_err(|_| DrawError::DrawFailed)?;
        let mut used = BTreeMap::<Hash64, usize>::new();
        let mut positions = Vec::with_capacity(usize::from(self.seats));
        for bond in seat_bonds {
            let bond = Hash64::from_bytes(bond);
            let entry = self.eligible.get(&bond).ok_or(DrawError::DrawFailed)?;
            let used = used.entry(bond).or_default();
            let seat = entry.reservations.get(*used).ok_or(DrawError::InsufficientCapacity)?;
            positions.push(AssignedPosition { panel: entry.registration, reservation: seat.reservation });
            *used += 1;
        }
        Ok(AuthenticatedDraw { frozen_selection: self.selection, seed_certificate: release.certificate(), positions })
    }
}

/// Reconstruct both stages when validating a certificate from history.
pub fn derive_draw<'a>(
    selection: &FrozenSelection,
    policy: &DrawPolicy,
    candidates: &[SharedPanelCandidate<'a>],
    release: &VerifiedGateCRelease,
) -> Result<AuthenticatedDraw<'a>, DrawError> {
    prepare_draw(selection, policy, candidates)?.resolve(release)
}

pub(crate) fn native_draw_requests(
    population: u64,
    positions: u64,
    seats: u64,
) -> Result<u64, crate::palw_native_resource_v1::NativeCoverageV1> {
    use crate::palw_native_resource_v1::{TirNativeRequestsV1, btree_node_envelope_bytes_v1};
    let mut q = TirNativeRequestsV1::new();
    q.exact_v1::<&SharedPanelCandidate<'_>>(population)?;
    q.add_v1(
        (population.saturating_mul(2).saturating_add(positions.saturating_mul(2)))
            .saturating_mul(btree_node_envelope_bytes_v1::<Hash64, ()>() as u64),
    )?;
    q.add_v1(population.saturating_mul(btree_node_envelope_bytes_v1::<Hash64, &SharedPanelCandidate<'_>>() as u64))?;
    q.add_v1(population.saturating_mul(btree_node_envelope_bytes_v1::<Hash64, usize>() as u64))?;
    q.vec_v1::<([u8; 64], u64)>(population)?;
    q.vec_v1::<AssignedPosition<'_>>(seats)?;
    q.vec_v1::<[u8; 64]>(seats)?;
    q.vec_v1::<u8>(population.saturating_mul(4096).saturating_add(positions.saturating_mul(136)).saturating_add(8192))?;
    Ok(q.bytes_v1())
}
crate::palw_native_resource_v1::native_struct!(SeedMaterial;session,material);
crate::palw_native_resource_v1::native_struct!(DrawPolicy;freeze_position,exec,g14_panel,gate_c,resources_and_cost,minimum_liability_per_seat,max_population,max_reservations_per_panel);
crate::palw_native_resource_v1::native_struct!(ReservedSeat;reservation,liability);
