//! Genesis TIR admission for a newly pinned, funded Mainnet card.
//! The shipping binary fixes the class openings independently of the P2
//! work inventory. There is no runtime catalog or governance override.
use super::{NetworkId, Params};
#[cfg(test)]
use super::NetworkType;
use crate::{
    Hash64,
    palw_mode_v2::{PalwClassCatalogV2, PalwConsensusMode, PalwConsensusParamsV2, PalwModeV2Error as Error},
    palw_state_v2::{
        PALW_TIR_REGISTRATION_MAX_PER_BLOCK_V1, PalwConsensusObjectV2 as Object, canonical_ccu::GenesisWorkV1,
        palw_genesis_registrant_bond_v1,
    },
    palw_tb1::mad2_profile::ModelGovernanceProfile,
    palw_tir_admission_v1::{PalwTirAdmissionRulesV1, palw_tir_post_genesis_registration_v1},
    palw_tir_attempt_v1::{palw_tir_attempt_canonical_v1, palw_tir_canonical_context_v1},
    palw_tir_class_v1::{PalwTirClassV1, palw_genesis_registers_tir_class_v1},
    palw_tir_registration_dispatch_v1::verify_selected_tir_class_admission_v1,
    utxo::utxo_collection::UtxoCollection,
};
use std::sync::Arc;

// A future release must supply all pins together. The existing chain has no such card.
// All policy values below come from the release, never from a P2 overlay.
pub(super) const PINNED: Option<Catalog<'static>> = None;
const T13: Option<Catalog<'static>> = None;

pub(super) fn catalog(p: &Params) -> Option<Catalog<'static>> {
    if p.net.is_mainnet() { PINNED }
    else if p.uses_genesis_contract() { T13.filter(|catalog| catalog.genesis == p.genesis.hash) }
    else { None }
}

#[derive(Clone, Copy)]
pub(super) struct Catalog<'a> {
    tir: crate::palw_tir_v1::PalwTirFenceV1,
    container_daa: u64,
    floor: super::PalwPanelExposureFloorV1,
    payout: super::PalwEconomicPayoutV1,
    lane: super::PalwExecutionLaneV1,
    settled_anchor_depth: u64,
    service: Service,
    pub(super) genesis: Hash64,
    pub(super) budget: &'a crate::palw_bond_budget_v1::PalwBondBudgetFenceV1,
    pub(super) allocation: &'a crate::palw_bond_budget_v1::PalwModelBondAllocationFenceV1,
    pub(super) first_exec: crate::palw_bond_budget_v1::first_exec::GenesisExec,
    base_objects: &'a [u8], // Borsh genesis objects before TIR, including the original bond capabilities
    base_catalog: &'a [u8], // Borsh PalwClassCatalogV2 of those classes
    // Artifact, Borsh PalwTirClassV1 and explicitly capable bond indices, in class id order.
    classes: &'a [(Hash64, &'a [u8], &'a [u32])],
    root: Hash64,           // expected catalog root after admission
    work: &'a [u8],         // Borsh Vec<GenesisWorkV1>, in the same order
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Service {
    capacity: crate::palw_tb1::winner_capacity::ServiceVector,
    local: crate::palw_tb1::winner_capacity::LocalEvidencePolicy,
    split: crate::palw_tb1::winner_capacity::SplitFilingPolicy,
    supplier: crate::palw_tb1::material_supplier::AttributionPolicy,
    post_final: crate::palw_tb1::exec_registration::PostFinalPolicy,
}

struct Opening {
    prior: PalwClassCatalogV2,
    catalog: PalwClassCatalogV2,
    seated: Vec<Object>,
    registrations: Vec<Object>,
}

// Only the compiled declaration may extend the original bond capabilities.
// Do not assume every operator has installed every paid model. This is neither
// a TB1 election nor a substitute for a signed capital assignment.
fn declare_capabilities(net: NetworkId, base: &mut [Object], class: Hash64, indices: &[u32]) -> Result<(), Error> {
    // RFC-0012 §3 permits a BASE-only start and later ordinary enrollment.
    if indices.is_empty() && !base.iter().any(|row| matches!(row, Object::BondRegistered { .. })) {
        return Ok(());
    }
    if indices.is_empty() || indices.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(Error::Invalid("empty, duplicate or unordered Genesis model capabilities"));
    }
    let empty = crate::palw_state_v2::PalwChainStateV2::genesis();
    for &index in indices {
        let outpoint = crate::config::premine::premine_outpoint_for(net, index);
        let Some(Object::BondRegistered { bond, collateral, capable_classes, .. }) =
            base.iter_mut().find(|row| matches!(row, Object::BondRegistered { bond, .. } if bond.0 == outpoint))
        else {
            return Err(Error::Invalid("Genesis model capability requires an original funded bond"));
        };
        if !capable_classes.insert(class) {
            return Err(Error::Invalid("Genesis model capability already declared"));
        }
        crate::palw_state_v2::check_capable_classes_declared_v1(&empty, *bond, capable_classes, false, 0, *collateral)
            .map_err(Error::State)?;
    }
    Ok(())
}

impl Catalog<'_> {
    // State the complete genesis dependency set before the ordinary builder
    // computes signature contexts, escrow and state mirrors.
    pub(super) fn prepare_base(&self, p: &mut Params) -> Result<(), Error> {
        let at = super::ForkActivation::always();
        if !p.uses_genesis_contract()
            || [self.tir.activation, self.floor.activation, self.lane.activation, self.payout.activation].iter().any(|a| *a != at)
            || self.settled_anchor_depth == 0
            || matches!(self.container_daa, 0 | u64::MAX)
        {
            return Err(Error::Invalid("invalid Mainnet genesis TIR policy"));
        }
        macro_rules! pin {
            ($field:ident, $term:expr) => {{
                let term = $term;
                if p.$field.is_some_and(|old| old != term) {
                    return Err(Error::Invalid(concat!("conflicting genesis policy ", stringify!($field))));
                }
                p.$field = Some(term);
            }};
        }
        pin!(palw_tir_v1, self.tir);
        pin!(palw_tir_container_identity_v1, super::ForkActivation::new(self.container_daa));
        pin!(palw_panel_exposure_floor, self.floor);
        pin!(palw_execution_lane, self.lane);
        pin!(palw_settled_anchor_depth, self.settled_anchor_depth);
        pin!(palw_kary_court, at);
        pin!(palw_rcore_plus, at);
        pin!(palw_offence_attribution, at);
        // The very first V2 validation (before attaching the work openings)
        // already sees independent admission. Install its whole economic
        // bundle atomically, including the release-specific price.
        pin!(palw_admission_independence, at);
        pin!(palw_canonical_work, at);
        pin!(palw_fp_derived_work, at);
        pin!(palw_artifact_root_ownership, at);
        pin!(palw_work_target, at);
        pin!(palw_economic_payout, self.payout);
        pin!(palw_audit_2026_09_23, at);
        pin!(palw_economic_safety, at);
        pin!(palw_objective_offence, at);
        pin!(palw_unavailable_abstains, at);
        pin!(palw_clock_floor, at);
        pin!(palw_clock_cursor, at);
        pin!(palw_verification_v2, at);
        pin!(palw_operator_id_unique, at);
        pin!(palw_prefill_draw, at);
        pin!(palw_model_registry, at);
        Ok(())
    }

    pub(super) fn install_service(&self, p: &mut Params) -> Result<(), Error> {
        if p.genesis.hash != self.genesis || !p.uses_genesis_contract() {
            return Err(Error::Invalid("Mainnet service terms require their pinned genesis"));
        }
        if self.allocation.policy != crate::palw_bond_budget_v1::PalwModelAllocationPolicyV1::equal_weight_v4() {
            return Err(Error::Invalid("fresh Genesis requires equal model allocation V4"));
        }
        if p.palw_bond_budget_v1.as_ref().is_some_and(|configured| configured != self.budget)
            || p.palw_model_bond_allocation_v1.as_ref().is_some_and(|configured| configured != self.allocation)
        {
            return Err(Error::Invalid("conflicting Mainnet budget or allocation"));
        }
        p.palw_bond_budget_v1 = Some(self.budget.clone());
        p.palw_model_bond_allocation_v1 = Some(self.allocation.clone());
        if p.palw_winner_service_capacity.is_some()
            || p.palw_local_evidence_policy.is_some()
            || p.palw_split_filing_policy.is_some()
            || p.palw_qf1_supplier_attribution.is_some()
            || p.palw_post_final_policy.is_some()
        {
            return Err(Error::Invalid("Mainnet service terms already configured"));
        }
        p.palw_winner_service_capacity = Some(self.service.capacity);
        p.palw_local_evidence_policy = Some(self.service.local);
        p.palw_split_filing_policy = Some(self.service.split);
        p.palw_qf1_supplier_attribution = Some(self.service.supplier);
        p.palw_post_final_policy = Some(self.service.post_final);
        Ok(())
    }

    fn open(&self, p: &Params, bundle: &PalwConsensusParamsV2, base: &[Object]) -> Result<Opening, Error> {
        if p.palw_tir_v1 != Some(self.tir)
            || p.palw_tir_container_identity_v1 != Some(super::ForkActivation::new(self.container_daa))
            || p.palw_execution_lane != Some(self.lane)
            || p.palw_panel_exposure_floor != Some(self.floor)
            || p.palw_economic_payout != Some(self.payout)
            || [p.palw_admission_independence, p.palw_canonical_work, p.palw_fp_derived_work, p.palw_artifact_root_ownership, p.palw_work_target]
                .iter().any(|f| *f != Some(super::ForkActivation::always()))
            || p.palw_settled_anchor_depth != Some(self.settled_anchor_depth)
        {
            return Err(Error::Invalid("Mainnet genesis TIR policy differs from the release"));
        }
        if p.autonomous_model_governance_at(u64::MAX)
            && (p.palw_winner_service_capacity != Some(self.service.capacity)
                || p.palw_local_evidence_policy != Some(self.service.local)
                || p.palw_split_filing_policy != Some(self.service.split)
                || p.palw_qf1_supplier_attribution != Some(self.service.supplier)
                || p.palw_post_final_policy != Some(self.service.post_final))
        {
            return Err(Error::Invalid("Mainnet service terms differ from the release"));
        }
        let g = &p.genesis;
        if !p.uses_genesis_contract()
            || g.daa_score != 0
            || self.genesis == Hash64::default()
            || g.hash != self.genesis
            || !g.coinbase_payload.ends_with(ModelGovernanceProfile::AUTONOMOUS_TAG)
            || ModelGovernanceProfile::from_genesis_payload(g.coinbase_payload).is_none()
            || g.hash_merkle_root != crate::merkle::calc_hash_merkle_root(g.build_genesis_transactions().iter())
            || crate::header::Header::from(g).hash != self.genesis
        {
            return Err(Error::Invalid("Mainnet TIR catalog belongs to a different genesis"));
        }
        if self.classes.is_empty()
            || self.classes.len() > PALW_TIR_REGISTRATION_MAX_PER_BLOCK_V1
            || base.iter().any(|row| matches!(row, Object::ClassRegisteredTirV1 { .. }))
            || borsh::to_vec(base).map_err(|_| Error::Invalid("invalid Mainnet genesis objects"))? != self.base_objects
        {
            return Err(Error::Invalid("Mainnet TIR catalog changes the funded base or exceeds the registration limit"));
        }
        let prior: PalwClassCatalogV2 =
            borsh::from_slice(self.base_catalog).map_err(|_| Error::Invalid("invalid Mainnet base catalog"))?;
        let prior = PalwClassCatalogV2::new(prior.entries().to_vec())?;
        let mut entries = prior.entries().to_vec();
        let rules = PalwTirAdmissionRulesV1::at(p, 0).ok_or(Error::Invalid("Mainnet TIR rules inactive at genesis"))?;
        let (target, slash) = base
            .iter()
            .find_map(|row| match row {
                Object::ClassRegistered { class_id, initial_target, slash_value_per_pwu, .. } if *class_id == bundle.base_class_id => {
                    Some((*initial_target, *slash_value_per_pwu))
                }
                _ => None,
            })
            .ok_or(Error::Invalid("Mainnet TIR requires a registered floor"))?;
        let mut registrations = Vec::with_capacity(self.classes.len());
        let mut previous = None;
        let mut seated = base.to_vec();
        for &(artifact, bytes, capabilities) in self.classes {
            let class: PalwTirClassV1 = borsh::from_slice(bytes).map_err(|_| Error::Invalid("invalid Mainnet TIR class opening"))?;
            let id = class.class_id(&artifact);
            if artifact == Hash64::default()
                || previous.is_some_and(|prev| prev >= id)
                || entries.iter().any(|entry| entry.class_id == id || entry.artifact_root == artifact)
            {
                return Err(Error::Invalid("Mainnet TIR classes must be ordered and unique"));
            }
            previous = Some(id);
            declare_capabilities(p.net, &mut seated, id, capabilities)?;
            let canonical = palw_tir_attempt_canonical_v1(&class)
                .and_then(|job| palw_tir_canonical_context_v1(&class, id, job))
                .ok_or(Error::Invalid("invalid Mainnet TIR canonical job"))?;
            let row = palw_tir_post_genesis_registration_v1(
                class,
                canonical,
                artifact,
                0,
                target,
                slash,
                0,
                palw_genesis_registrant_bond_v1(),
                vec![],
                bundle.court.max_step_leaf_count(),
            )
            .map_err(|_| Error::Invalid("invalid Mainnet TIR genesis registration"))?;
            let (entry, _) = verify_selected_tir_class_admission_v1(bundle, &rules, &row, &[], &[], 0)
                .map_err(|e| Error::InvalidOwned(format!("Mainnet TIR genesis class {id}: {}: {e}", e.code())))?;
            entries.push(entry);
            registrations.push(row);
        }
        entries.sort_by_key(|entry| entry.class_id);
        let catalog = PalwClassCatalogV2::new(entries)?;
        if catalog.root() != self.root {
            return Err(Error::Invalid("Mainnet TIR admission differs from the pinned catalog root"));
        }
        Ok(Opening { prior, catalog, seated, registrations })
    }

    pub(super) fn assemble(&self, mut p: Params, outputs: &UtxoCollection) -> Result<Params, Error> {
        let PalwConsensusMode::ConsensusV2(bundle) = &p.palw_consensus_mode else {
            return Err(Error::Invalid("Mainnet TIR requires the funded PALW genesis"));
        };
        let opening = self.open(&p, bundle, &bundle.genesis_objects)?;
        bundle.verify_against_catalog(&opening.prior)?;
        let PalwConsensusMode::ConsensusV2(bundle) = &mut p.palw_consensus_mode else { unreachable!() };
        bundle.class_catalog_root = self.root;
        bundle.genesis_objects = opening.seated;
        bundle.genesis_objects.extend(opening.registrations);
        super::palw_seed_attempt_targets_v1(bundle)?;
        p.sync_palw_held_answerability();
        p.validate_palw_v2()?;
        let PalwConsensusMode::ConsensusV2(bundle) = &p.palw_consensus_mode else { unreachable!() };
        crate::palw_genesis_v2::verify_palw_genesis_v2_with_clock_v1(
            bundle,
            &opening.catalog,
            &bundle.genesis_objects,
            |outpoint| outputs.get(outpoint).map(|entry| entry.amount),
            super::palw_clock_advances_without_a_claim_v1(&p),
        )?;
        Ok(p)
    }

    pub(super) fn verified_work(&self, p: &Params, bundle: &PalwConsensusParamsV2) -> Result<Vec<GenesisWorkV1>, Error> {
        let n =
            bundle.genesis_objects.len().checked_sub(self.classes.len()).ok_or(Error::Invalid("missing Mainnet TIR registrations"))?;
        let (base, actual) = bundle.genesis_objects.split_at(n);
        let original: Vec<Object> = borsh::from_slice(self.base_objects).map_err(|_| Error::Invalid("invalid funded base openings"))?;
        let opening = self.open(p, bundle, &original)?;
        if base != opening.seated || actual != opening.registrations || bundle.class_catalog_root != self.root {
            return Err(Error::Invalid("Mainnet TIR registrations differ from the pinned genesis"));
        }
        bundle.verify_against_catalog(&opening.catalog)?;
        // Only after authenticating every class, bind the complete P2 inventory.
        // Full meter, disclosure and policy checks run with the selected P2 schedule.
        let rows = work_for_registrations(self.work, actual)?;
        if rows.iter().any(|row| row.activation_daa != self.container_daa) {
            return Err(Error::Invalid("Mainnet genesis work differs from the container activation"));
        }
        if p.palw_genesis_work_v1.as_deref().is_some_and(|installed| installed != &rows) {
            return Err(Error::Invalid("Mainnet genesis work differs from the pinned inventory"));
        }
        Ok(rows)
    }
}

fn work_for_registrations(bytes: &[u8], registrations: &[Object]) -> Result<Vec<GenesisWorkV1>, Error> {
    let rows: Vec<GenesisWorkV1> = borsh::from_slice(bytes).map_err(|_| Error::Invalid("invalid Mainnet genesis work inventory"))?;
    if rows.is_empty()
        || rows.len() != registrations.len()
        || rows.iter().zip(registrations).any(|(row, registration)| {
            let Object::ClassRegisteredTirV1 { class_id, artifact_root, admission, .. } = registration else { return true };
            row.model.model != *class_id || row.model.artifact != *artifact_root || row.model.tokenizer != admission.class.tokenizer_id
        })
    {
        return Err(Error::Invalid("Mainnet genesis work inventory does not cover the admitted TIR classes"));
    }
    Ok(rows)
}

pub(super) fn validate(p: &Params, bundle: &PalwConsensusParamsV2) -> Result<(), Error> {
    // The base constructor validates its own rows before installing either
    // the TIR catalog or the governance schedule.
    if !palw_genesis_registers_tir_class_v1(bundle)
        && p.palw_genesis_work_v1.is_none()
        && !(catalog(p).is_some() && p.autonomous_model_governance_at(u64::MAX))
    {
        return Ok(());
    }
    catalog(p).ok_or(Error::Invalid("no authenticated Mainnet genesis TIR catalog"))?.verified_work(p, bundle)?;
    Ok(())
}

impl Params {
    pub(crate) fn mainnet_genesis_work_inventory(&self) -> Option<Arc<Vec<GenesisWorkV1>>> {
        let card = catalog(self)?;
        let PalwConsensusMode::ConsensusV2(bundle) = &self.palw_consensus_mode else { return None };
        card.verified_work(self, bundle).ok().map(Arc::new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn genesis_capabilities_only_extend_the_declared_funded_seats() {
        use crate::palw_state_v2::{PalwBondKeyV2, PALW_CAPABILITY_EXPOSURE_SOMPI};
        let net = NetworkId::new(NetworkType::Mainnet);
        let class = Hash64::from_u64_word(123);
        let seat = |index, collateral| Object::BondRegistered {
            bond: PalwBondKeyV2(crate::config::premine::premine_outpoint_for(net, index)),
            pubkey: vec![], operator_pubkey: vec![], signature: vec![], collateral,
            payout_payload: Hash64::from_u64_word(u64::from(index)),
            capable_classes: Default::default(),
        };
        let base = [seat(1, PALW_CAPABILITY_EXPOSURE_SOMPI), seat(3, PALW_CAPABILITY_EXPOSURE_SOMPI)];
        declare_capabilities(net, &mut [], class, &[]).unwrap();
        for indices in [vec![], vec![1, 1], vec![3, 1], vec![2]] {
            assert!(declare_capabilities(net, &mut base.clone(), class, &indices).is_err());
        }
        assert!(declare_capabilities(net, &mut [seat(1, 1)], class, &[1]).is_err());
        let mut rows = base.clone();
        declare_capabilities(net, &mut rows, class, &[3]).unwrap();
        assert_eq!(rows[0], base[0]);
        assert!(matches!(&rows[1], Object::BondRegistered { capable_classes, .. } if capable_classes.contains(&class)));
        assert!(declare_capabilities(net, &mut rows, class, &[3]).is_err());
    }

    // A class opening only. No isolated-network governance, bonds or
    // activation values are inherited by the Mainnet constructor.
    fn registration_and_work() -> (Object, GenesisWorkV1) {
        let (artifact, class, canonical): (Hash64, PalwTirClassV1, crate::palw_v2::PalwJobContextV2) =
            borsh::from_slice(include_bytes!("../tfo3-smollm2-genesis-class.borsh")).unwrap();
        let (mut model, meter, program_disclosure) = crate::palw_canonical_ccu_v1::genesis_work_fixture();
        model.model = class.class_id(&artifact);
        model.artifact = artifact;
        model.tokenizer = class.tokenizer_id;
        let work = GenesisWorkV1 {
            activation_daa: 1,
            profile: model.network,
            container_root: model.graph,
            registration: model.descriptor,
            model,
            meter,
            program_disclosure,
        };
        let row = palw_tir_post_genesis_registration_v1(
            class,
            canonical,
            artifact,
            0,
            1,
            1,
            0,
            palw_genesis_registrant_bond_v1(),
            vec![],
            u64::MAX,
        )
        .unwrap();
        (row, work)
    }

    #[test]
    fn work_openings_must_cover_the_exact_class_inventory() {
        let (row, work) = registration_and_work();
        let registered = [row];
        let encode = |rows: &[GenesisWorkV1]| borsh::to_vec(rows).unwrap();
        let bytes = encode(std::slice::from_ref(&work));
        assert_eq!(work_for_registrations(&bytes, &registered).unwrap(), [work.clone()]);
        assert!(work_for_registrations(&encode(&[]), &registered).is_err());
        assert!(work_for_registrations(&encode(&[work.clone(), work.clone()]), &registered).is_err());
        let mut wrong = work.clone();
        wrong.model.model = Hash64::default();
        assert!(work_for_registrations(&encode(&[wrong]), &registered).is_err());
        let mut wrong = work.clone();
        wrong.model.artifact = Hash64::default();
        assert!(work_for_registrations(&encode(&[wrong]), &registered).is_err());
        let mut wrong = work;
        wrong.model.tokenizer = Hash64::from_bytes([0x72; 64]);
        assert!(work_for_registrations(&encode(&[wrong]), &registered).is_err());
        let mut trailing = bytes;
        trailing.push(0);
        assert!(work_for_registrations(&trailing, &registered).is_err());
    }

    #[test]
    fn a_p2_inventory_cannot_authorize_a_genesis_class() {
        let mut p = super::super::MAINNET_PARAMS;
        assert!(p.mainnet_genesis_work_inventory().is_none());
        let (row, work) = registration_and_work();
        let PalwConsensusMode::ConsensusV2(mut bundle) = super::super::palw_rc_shipped_params().palw_consensus_mode else {
            panic!("the test needs a funded bundle");
        };
        bundle.genesis_objects.push(row);
        assert!(validate(&p, &bundle).is_err());
        p.palw_genesis_work_v1 = Some(Arc::new(vec![work]));
        assert!(validate(&p, &bundle).is_err());
        p.palw_consensus_mode = PalwConsensusMode::ConsensusV2(bundle);
        assert!(p.mainnet_genesis_work_inventory().is_none());
    }
}
