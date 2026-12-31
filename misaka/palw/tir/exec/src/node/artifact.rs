//! **A PALWTIR1 artifact, mapped — or held within a budget** (RFC-0002 Phase F, design §2.10;
//! ADR-0112 for IR classes): the container opened and checked
//! (`misaka_palw_tir_artifact::PalwTirContainerV1::open`), the plan compiled once, and every param
//! instance bound — IN PLACE from a read-only mapping (the container aligns tensors at 64 bytes), or,
//! under a runtime residency ([`super::residency`]), from memory the residency owns, with the
//! instances it routes or gathers served by rows and nothing mapped at all. The inventory root —
//! what a registration pins as `artifact_root` — is streamed through the consensus inventory
//! (`palw_tir_inventory_root_v1` over the mapping, or the residency's one pass through the file
//! descriptor), never read from a sidecar here.
//!
//! **A composite candidate** (RFC-0004 §6.3, §6.7; [`TirArtifactV1::open_composite`]) is the same
//! thing over two files: its params `0..p` bound from its PARENT's container — the file the node
//! already holds, mapped again (a read-only mapping of one file shares its pages), or served by the
//! parent's residency, ONE store per parent root shared by every candidate of it — and its params
//! `p..` from the adapter section (`PALWTIRS`) it fetched, pinned. Its artifact root is the
//! composite root; its court openings are made under the two sub-roots
//! (`palw_tir_composite_carriage_v1`).

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, OnceLock};

use kaspa_consensus_core::Hash64;
use kaspa_consensus_core::palw_artifact::{PalwArtifactMultiproofV1, PalwArtifactOpeningV1};
use kaspa_consensus_core::palw_improve_composite_v1::{
    PalwTirCompositeRefV1, palw_tir_composite_carriage_v1, palw_tir_composite_rule_v1,
};
use kaspa_consensus_core::palw_tir_artifact_v1::{
    PalwTirTensorSourceV1, palw_tir_inventory_leaf_count_v1, palw_tir_inventory_root_v1, palw_tir_inventory_section_root_v1,
};
use kaspa_consensus_core::palw_tir_class_v1::{PALW_TIR_CLASS_VERSION_V1, PalwTirClassV1, PalwTirLayoutV1};
use kaspa_consensus_core::palw_tir_court_v1::{PalwTirInventoryIndexV1, PalwTirParamOpeningV1};
use misaka_palw_tir_artifact::{PalwTirContainerHeaderV1, PalwTirContainerV1, PalwTirSectionV1};

use super::inventory::{TirByteSourceV1, TirInventoryTreeV1, TirParamOpenerV1};
use super::mapped::MappedFile;
use super::residency::{
    TirHeldBytesV1, TirResidencyDeclinedV1, TirResidencyPolicyV1, TirResidencyStatsV1, TirStoreOpenV1, TirWeightFileV1,
    TirWeightStoreV1, tir_stream_leaves_v1, tir_weight_store_for_root_v1,
};
use crate::params::{ParamData, TirParams};
use crate::plan::TirPlan;
use crate::tiers::{TirTierRulesV1, TirTiersV1};

/// Where an artifact's params `0..p` (all of them, for a single artifact) are.
enum TirWeightsV1 {
    /// Mapped in place; the page cache decides what is in memory.
    Mapped(Arc<MappedFile>),
    /// Held within a budget, read through the file descriptor (ADR-0112).
    Resident(Arc<TirWeightStoreV1>),
}

/// An opened IR artifact. Field order is drop order: the params (which borrow the mappings, the
/// residency's pinned set, the adapters and the private pins) go before all of those.
pub struct TirArtifactV1 {
    params: TirParams<'static>,
    plan: TirPlan,
    /// The file's container — for a composite, the PARENT's, which serves params `0..p`.
    container: Arc<PalwTirContainerV1>,
    /// The inventory tree, built on the first opening (a court close; never at load).
    tree: OnceLock<Result<TirHeldInventoryTreeV1, String>>,
    /// The inventory root and leaf count, derived once.
    root: OnceLock<Result<(Hash64, u32), String>>,
    /// A composite candidate's adapter section, when this is one.
    composite: Option<Box<TirCompositePartsV1>>,
    /// Params `0..p` a composite candidate reads whole that its parent's residency serves by rows:
    /// pinned for this candidate alone (never for a single artifact).
    private: BTreeMap<(u16, Option<u16>), TirHeldBytesV1>,
    // Field order releases the reservation after both the adapter and private pins.
    _composite_lease: Option<super::memory::TirMemoryLeaseV1>,
    /// Why a default residency budget was not taken, when it was not (ADR-0112 Decision 2).
    declined: Option<TirResidencyDeclinedV1>,
    weights: TirWeightsV1,
}

/// The lazy tree and its lasting reservation share the artifact's lifetime. Admission
/// failure happens outside OnceLock initialization, allowing a later request to retry.
struct TirHeldInventoryTreeV1 {
    tree: TirInventoryTreeV1,
    _memory: Option<super::memory::TirMemoryLeaseV1>,
    _reserver: Option<super::memory::TirMemoryReserverV1>,
}

/// **A composite candidate's own half**: its reference (the chain's `PalwTirCompositeRefV1`), the
/// adapter section serving params `p..`, and where the section's leaves start in the candidate's
/// inventory (the parent's leaf count).
struct TirCompositePartsV1 {
    r: PalwTirCompositeRefV1,
    section: PalwTirSectionV1,
    split: u32,
    adapter: TirAdapterV1,
}

/// A section's tensors: mapped in place, or held (under a residency an adapter is pinned).
enum TirAdapterV1 {
    Mapped(MappedFile),
    Held(BTreeMap<(u16, Option<u16>), TirHeldBytesV1>),
}

impl TirAdapterV1 {
    fn bytes<'a>(&'a self, section: &PalwTirSectionV1, param: u16, layer: Option<u16>) -> Option<&'a [u8]> {
        match self {
            Self::Mapped(map) => {
                let (off, len) = section.locate(param, layer)?;
                map.bytes().get(off as usize..(off + len) as usize)
            }
            Self::Held(held) => held.get(&(param, layer)).map(|h| h.as_bytes()),
        }
    }
}

/// Extend a borrow of bytes the artifact owns to `'static`.
///
/// SAFETY (the caller's): the bytes live in a mapping, a residency's pinned set (behind an `Arc` the
/// artifact holds), an adapter or a private pin — every one dropped after `params` (field order) and
/// never mutated while the artifact lives — and no reference with the `'static` lifetime escapes:
/// every accessor hands the params out at the lifetime of `&self`.
unsafe fn held_forever(bytes: &[u8]) -> &'static [u8] {
    unsafe { std::mem::transmute::<&[u8], &'static [u8]>(bytes) }
}

/// Bind every param instance of `plan` in place, each from the mapping `locate` names for it.
fn bind<'m>(
    plan: &TirPlan,
    what: &str,
    check: &dyn Fn() -> Result<(), String>,
    locate: &dyn Fn(u16, Option<u16>) -> Option<(&'m MappedFile, u64, u64)>,
) -> Result<TirParams<'static>, String> {
    let mut params = TirParams::new(plan);
    for &(j, layer) in &plan.param_instances {
        check()?;
        let (map, off, len) = locate(j, layer).ok_or_else(|| format!("{what}: no tensor for param {j} at {layer:?}"))?;
        let bytes = map.bytes().get(off as usize..(off + len) as usize).ok_or_else(|| format!("{what}: a tensor past the end"))?;
        // SAFETY: see `held_forever` — the mapping is the artifact's and outlives `params`.
        let bytes = unsafe { held_forever(bytes) };
        let d = &plan.program.params[j as usize];
        let data = ParamData::from_le_bytes(d.dtype, bytes).map_err(|e| format!("{what}: {e}"))?;
        params.insert(plan, j, layer, data).map_err(|e| format!("{what}: {e}"))?;
    }
    Ok(params)
}

/// **Bind under a residency**: an instance `held` names is bound from those bytes (the pinned set,
/// an adapter, a private pin); every other one must be one `store` routes or gathers, and is served
/// by rows.
fn bind_resident<'h>(
    plan: &TirPlan,
    what: &str,
    store: &Arc<TirWeightStoreV1>,
    check: &dyn Fn() -> Result<(), String>,
    held: &dyn Fn(u16, Option<u16>) -> Option<&'h TirHeldBytesV1>,
) -> Result<TirParams<'static>, String> {
    let mut params = TirParams::new(plan);
    let mut served = BTreeSet::new();
    for &(j, layer) in &plan.param_instances {
        check()?;
        let d = &plan.program.params[j as usize];
        if let Some(h) = held(j, layer) {
            // SAFETY: see `held_forever` — every holder outlives `params`.
            let bytes = unsafe { held_forever(h.as_bytes()) };
            let data = ParamData::from_le_bytes(d.dtype, bytes).map_err(|e| format!("{what}: {e}"))?;
            params.insert(plan, j, layer, data).map_err(|e| format!("{what}: {e}"))?;
        } else if store.serves(j, layer) {
            served.insert((j, layer));
        } else {
            return Err(format!("{what}: no tensor for param {j} at {layer:?}"));
        }
    }
    let source: Arc<dyn crate::rows::TirRowSourceV1> = store.clone();
    params.serve_rows(plan, source, &|j, layer| served.contains(&(j, layer))).map_err(|e| format!("{what}: {e}"))?;
    Ok(params)
}

impl TirArtifactV1 {
    /// Open, check and map `path`; bind every param instance in place (the page cache decides).
    pub fn open(path: &Path) -> Result<Self, String> {
        Self::open_with_residency(path, TirResidencyPolicyV1::PageCache)
    }

    /// **Open `path` under a residency policy** (ADR-0112; the node's default tier rules): a budget
    /// at or above the class's floor holds the class within it, read through the file descriptor
    /// and never mapped; the page cache, or a default under the floor, maps it as [`Self::open`]
    /// does; a stated budget under the floor is refused by name.
    pub fn open_with_residency(path: &Path, policy: TirResidencyPolicyV1) -> Result<Self, String> {
        Self::open_with_rules(path, policy, TirTierRulesV1::default())
    }

    /// [`Self::open_with_residency`] under explicit tier rules (tests hold the identity with every
    /// row-addressed param served).
    pub fn open_with_rules(path: &Path, policy: TirResidencyPolicyV1, rules: TirTierRulesV1) -> Result<Self, String> {
        Self::open_with_rules_checked(path, policy, rules, &|| Ok(()), &mut |_, _| {})
    }

    /// Open and authenticate a flat artifact before its job deadline. Interrupted
    /// inventory scans return no artifact and never populate its cached root.
    pub fn open_authenticated_with_control(
        path: &Path,
        policy: TirResidencyPolicyV1,
        control: &super::qf1::RunControl,
    ) -> Result<Self, String> {
        Self::open_authenticated_with_progress(path, policy, control, &mut |_, _| {})
    }

    /// Report logical inventory bytes visited and total declared payload bytes.
    /// A completed byte count alone does not authenticate the returned root.
    pub fn open_authenticated_with_progress(
        path: &Path,
        policy: TirResidencyPolicyV1,
        control: &super::qf1::RunControl,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<Self, String> {
        let check = || control.check().map_err(str::to_owned);
        Self::open_authenticated_with_rules(path, policy, TirTierRulesV1::default(), &check, progress)
    }

    /// Authenticate the inventory using the selected placement, polling the caller between reads.
    pub fn open_authenticated_with_rules(
        path: &Path,
        policy: TirResidencyPolicyV1,
        rules: TirTierRulesV1,
        check: &(dyn Fn() -> Result<(), String> + Sync),
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<Self, String> {
        let mut artifact = Self::open_with_rules_checked(path, policy, rules, check, progress)?;
        if matches!(artifact.weights, TirWeightsV1::Mapped(_)) {
            use super::residency::{InstanceBytes, authenticate_instance};
            use kaspa_consensus_core::palw_artifact::PalwArtifactMerkleFrontierV1;
            let program = &artifact.plan.program;
            let count = palw_tir_inventory_leaf_count_v1(program).map_err(|e| e.to_string())?;
            let mut frontier = PalwArtifactMerkleFrontierV1::new();
            let total = artifact.container.header.tensors.iter().map(|tensor| tensor.bytes).sum();
            let mut visited = 0;
            progress(visited, total);
            for (j, layer) in artifact.plan.param_instances_in_order() {
                let bytes = artifact.tensor_bytes(j, layer).ok_or_else(|| format!("missing inventory param {j} at {layer:?}"))?;
                authenticate_instance(
                    program,
                    j,
                    layer,
                    InstanceBytes::Borrowed(&bytes),
                    check,
                    &mut |leaf| frontier.push(leaf),
                    &mut |_, bytes| {
                        visited += bytes.len() as u64;
                        progress(visited, total);
                    },
                )?;
            }
            if frontier.leaf_count() != u64::from(count) {
                return Err("incorrect mapped inventory leaf count".into());
            }
            let root = frontier.root().ok_or("empty mapped inventory")?;
            artifact.check_weights_unmodified()?;
            check()?;
            artifact.root = OnceLock::from(Ok((root, count)));
        }
        check()?;
        Ok(artifact)
    }

    /// Open under the selected placement, polling during weight reads and binding.
    /// Mapped weights retain the lazy inventory behavior of `open_with_rules`.
    pub fn open_with_rules_checked(
        path: &Path,
        policy: TirResidencyPolicyV1,
        rules: TirTierRulesV1,
        check: &(dyn Fn() -> Result<(), String> + Sync),
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<Self, String> {
        check()?;
        let container = Arc::new(PalwTirContainerV1::open(path).map_err(|e| format!("{}: {e}", path.display()))?);
        let plan = TirPlan::compile(&container.program).map_err(|e| format!("{}: {e}", path.display()))?;
        let what = path.display().to_string();
        let declined =
            match TirWeightStoreV1::open_checked(&container, policy, rules, check, progress).map_err(|e| format!("{what}: {e}"))? {
                TirStoreOpenV1::Resident(store) => {
                    let params = bind_resident(&plan, &what, &store, check, &|j, layer| store.pinned(j, layer))?;
                    return Ok(TirArtifactV1 {
                        params,
                        plan,
                        container,
                        tree: OnceLock::new(),
                        root: OnceLock::new(),
                        composite: None,
                        private: BTreeMap::new(),
                        _composite_lease: None,
                        declined: None,
                        weights: TirWeightsV1::Resident(store),
                    });
                }
                TirStoreOpenV1::Declined(d) => Some(d),
                TirStoreOpenV1::PageCache => None,
            };
        let map = Arc::new(MappedFile::from_tensor_file(container.tensor_file()).map_err(|e| format!("{}: {e}", path.display()))?);
        let params = bind(&plan, &what, check, &|j, layer| container.locate(j, layer).map(|(off, len)| (map.as_ref(), off, len)))?;
        Ok(TirArtifactV1 {
            params,
            plan,
            container,
            tree: OnceLock::new(),
            root: OnceLock::new(),
            composite: None,
            private: BTreeMap::new(),
            _composite_lease: None,
            declined,
            weights: TirWeightsV1::Mapped(map),
        })
    }

    /// **Open a composite candidate** (RFC-0004 §6.3, §6.7): `parent` is the parent's PALWTIR1 file
    /// — the one this node holds — and `section` the candidate's adapter section (`PALWTIRS`) of
    /// params `r.p..`. Checked against the chain's reference `r`: the composite rule over the two
    /// programs (the candidate's params `0..p` are the parent's, unchanged), the parent's inventory
    /// root and class, and the section's leaves rooting to `r.adapter_root`. An optional caller
    /// root must agree with the reference. Use `open_composite_over` to reuse a held parent. The class
    /// this returns declares its id over `r.artifact_root()`, which the caller holds to the chain's.
    ///
    /// A live residency of this parent file generation can serve multiple candidates.
    /// If the cached file and the named file differ, the named file gets its own inventory pass.
    pub fn open_composite(
        parent: &Path,
        section: &Path,
        r: &PalwTirCompositeRefV1,
        parent_root: Option<Hash64>,
    ) -> Result<Self, String> {
        Self::open_composite_with_residency(parent, section, r, parent_root, TirResidencyPolicyV1::PageCache)
    }

    /// [`Self::open_composite`] under a residency policy: the parent's store when one is live, else
    /// the parent opened under `policy` (one pass) and its store shared from then on; mapped when the
    /// policy is the page cache or a default the parent's floor does not fit.
    pub fn open_composite_with_residency(
        parent: &Path,
        section: &Path,
        r: &PalwTirCompositeRefV1,
        parent_root: Option<Hash64>,
        policy: TirResidencyPolicyV1,
    ) -> Result<Self, String> {
        if let Some(root) = parent_root
            && root != r.parent_root
        {
            return Err(format!("{}: supplied parent root {root} differs from {}", parent.display(), r.parent_root));
        }
        let container = Arc::new(PalwTirContainerV1::open(parent).map_err(|e| format!("{}: {e}", parent.display()))?);
        if let Some(store) = tir_weight_store_for_root_v1(&r.parent_root)
            && (policy.projection_cache_limit().is_none() || store.policy() == policy)
            && store.matches_container(&container)?
        {
            return Self::composite_resident(store, container, section, r);
        }
        if policy == TirResidencyPolicyV1::PageCache {
            return Self::composite_mapped(container, section, r);
        }
        match TirWeightStoreV1::open(&container, policy, TirTierRulesV1::default())
            .map_err(|e| format!("{}: {e}", parent.display()))?
        {
            TirStoreOpenV1::Resident(store) => Self::composite_resident(store, container, section, r),
            TirStoreOpenV1::Declined(d) => {
                let mut a = Self::composite_mapped(container, section, r)?;
                a.declined = Some(d);
                Ok(a)
            }
            TirStoreOpenV1::PageCache => Self::composite_mapped(container, section, r),
        }
    }

    /// A candidate shares the held parent's checked container and mapping or resident store.
    /// The section can be opened after the parent path has moved to a new generation.
    pub fn open_composite_over(parent: &TirArtifactV1, section: &Path, r: &PalwTirCompositeRefV1) -> Result<Self, String> {
        if parent.composite.is_some() {
            return Err(format!("{}: a composite candidate is no parent", section.display()));
        }
        parent.check_weights_unmodified()?;
        match &parent.weights {
            TirWeightsV1::Resident(store) => Self::composite_resident(store.clone(), parent.container.clone(), section, r),
            TirWeightsV1::Mapped(map) => {
                let (root, _) = parent.inventory_root()?;
                Self::composite_from_mapping(parent.container.clone(), map.clone(), section, r, Some(root))
            }
        }
    }

    fn composite_mapped(container: Arc<PalwTirContainerV1>, section: &Path, r: &PalwTirCompositeRefV1) -> Result<Self, String> {
        let map =
            Arc::new(MappedFile::from_tensor_file(container.tensor_file()).map_err(|e| format!("{}: {e}", container.path.display()))?);
        Self::composite_from_mapping(container, map, section, r, None)
    }

    fn composite_from_mapping(
        container: Arc<PalwTirContainerV1>,
        map: Arc<MappedFile>,
        section: &Path,
        r: &PalwTirCompositeRefV1,
        parent_root: Option<Hash64>,
    ) -> Result<Self, String> {
        let parent = &container.path;
        let opened = PalwTirSectionV1::open(section, r.p).map_err(|e| format!("{}: {e}", section.display()))?;
        let section_map = MappedFile::from_tensor_file(opened.tensor_file()).map_err(|e| format!("{}: {e}", section.display()))?;
        palw_tir_composite_rule_v1(&container.program, &opened.program, r.p)
            .map_err(|e| format!("{} over {}: {e}", section.display(), parent.display()))?;
        let parent_root = match parent_root {
            Some(root) => root,
            None => {
                palw_tir_inventory_root_v1(&container.program, &ContainerSource { container: &container, map: &map })
                    .map_err(|e| format!("{}: {e}", parent.display()))?
                    .0
            }
        };
        map.check_unmodified().map_err(|e| format!("{}: {e}", parent.display()))?;
        Self::check_parent_identity(&container, parent_root, r)?;
        let plan = TirPlan::compile(&opened.program).map_err(|e| format!("{}: {e}", section.display()))?;
        let what = format!("{} over {}", section.display(), parent.display());
        let params = bind(&plan, &what, &|| Ok(()), &|j, layer| {
            if u32::from(j) < r.p {
                container.locate(j, layer).map(|(off, len)| (map.as_ref(), off, len))
            } else {
                opened.locate(j, layer).map(|(off, len)| (&section_map, off, len))
            }
        })?;
        let adapter = TirAdapterV1::Mapped(section_map);
        let split = Self::check_adapter(&opened, &adapter, r, &what, section)?;
        let composite = Some(Box::new(TirCompositePartsV1 { r: *r, section: opened, split, adapter }));
        Ok(TirArtifactV1 {
            params,
            plan,
            container,
            tree: OnceLock::new(),
            root: OnceLock::new(),
            composite,
            private: BTreeMap::new(),
            _composite_lease: None,
            declined: None,
            weights: TirWeightsV1::Mapped(map),
        })
    }

    /// **A composite candidate served by its parent's store**: the adapter pinned (read whole through
    /// the descriptor), and any parent param the candidate's own program reads whole — or reads by
    /// rows of another shape — that the store serves by rows pinned for this candidate alone, so no
    /// read of the candidate's ever falls back to a whole one.
    fn composite_resident(
        store: Arc<TirWeightStoreV1>,
        container: Arc<PalwTirContainerV1>,
        section: &Path,
        r: &PalwTirCompositeRefV1,
    ) -> Result<Self, String> {
        // One store, one rule: the candidate's tiers are read under the rules its parent's store was
        // opened with, so a param both programs read by the same rows is served by the same rows.
        let rules = store.tiers().rules;
        let parent = container.path.clone();
        let opened = PalwTirSectionV1::open(section, r.p).map_err(|e| format!("{}: {e}", section.display()))?;
        palw_tir_composite_rule_v1(&container.program, &opened.program, r.p)
            .map_err(|e| format!("{} over {}: {e}", section.display(), parent.display()))?;
        Self::check_parent_identity(&container, store.root().0, r)?;
        let plan = TirPlan::compile(&opened.program).map_err(|e| format!("{}: {e}", section.display()))?;
        let what = format!("{} over {}", section.display(), parent.display());
        // The adapter, read whole and pinned: the candidate's own params, read every forward.
        let file =
            TirWeightFileV1::from_tensor_file(section, opened.tensor_file()).map_err(|e| format!("{}: {e}", section.display()))?;
        let mut bytes = 0u64;
        // TirHeldBytesV1 allocates a whole number of u64 words for each instance.
        let mut count = |len: u64| -> Result<(), String> {
            bytes = len
                .checked_next_multiple_of(8)
                .and_then(|n| bytes.checked_add(n))
                .ok_or_else(|| format!("{what}: composite weight size overflow"))?;
            Ok(())
        };
        let mut adapter_extents = Vec::new();
        for &(j, layer) in plan.param_instances.iter().filter(|(j, _)| u32::from(*j) >= r.p) {
            let (off, len) = opened.locate(j, layer).ok_or_else(|| format!("{what}: no tensor for param {j} at {layer:?}"))?;
            count(len)?;
            adapter_extents.push(((j, layer), off, len));
        }
        // The candidate's tiers over its own program: a parent param it does not read the way the
        // store serves it is pinned here, for this candidate.
        let mine = TirTiersV1::of(&opened.program, rules);
        let projections = super::projection_store::ProjectionStore::eligible(&opened.program);
        let mut private_instances = Vec::new();
        for &(j, layer) in plan.param_instances.iter().filter(|(j, _)| u32::from(*j) < r.p) {
            if !store.serves(j, layer) {
                continue;
            }
            if store.streams_projection(j) {
                if projections.contains(&j) {
                    continue;
                }
                return Err(format!("{what}: incompatible consumer of streamed projection {j}"));
            }
            let t = &mine.params[j as usize];
            let same = t.tier.is_rows() && store.tiers().params.get(j as usize).is_some_and(|s| (s.rows, s.unit) == (t.rows, t.unit));
            if !same {
                count(t.instance_bytes)?;
                private_instances.push((j, layer));
            }
        }
        let lease = store.reserve_composite(bytes).map_err(|e| format!("{what}: {e}"))?;
        let mut adapters = BTreeMap::new();
        for (key, off, len) in adapter_extents {
            let mut held = TirHeldBytesV1::zeroed(usize::try_from(len).map_err(|_| "adapter exceeds address space")?);
            file.read_at_par(off, held.as_mut_bytes())?;
            adapters.insert(key, held);
        }
        let adapter = TirAdapterV1::Held(adapters);
        let split = Self::check_adapter(&opened, &adapter, r, &what, section)?;
        let mut private = BTreeMap::new();
        for (j, layer) in private_instances {
            private.insert((j, layer), store.read_instance(j, layer)?);
        }
        let TirAdapterV1::Held(adapters) = &adapter else { unreachable!("held above") };
        let params = bind_resident(&plan, &what, &store, &|| Ok(()), &|j, layer| {
            if u32::from(j) >= r.p { adapters.get(&(j, layer)) } else { private.get(&(j, layer)).or_else(|| store.pinned(j, layer)) }
        })?;
        let composite = Some(Box::new(TirCompositePartsV1 { r: *r, section: opened, split, adapter }));
        Ok(TirArtifactV1 {
            params,
            plan,
            container,
            tree: OnceLock::new(),
            root: OnceLock::new(),
            composite,
            private,
            _composite_lease: lease,
            declined: None,
            weights: TirWeightsV1::Resident(store),
        })
    }

    fn check_parent_identity(container: &PalwTirContainerV1, root: Hash64, r: &PalwTirCompositeRefV1) -> Result<(), String> {
        if root != r.parent_root {
            return Err(format!("{}: the parent roots to {root}, the candidate names {}", container.path.display(), r.parent_root));
        }
        let class = Self::class_from_header(&container.header)?.class_id(&root);
        if class != r.parent_class {
            return Err(format!("{}: the parent class is {class}, the candidate names {}", container.path.display(), r.parent_class));
        }
        Ok(())
    }

    /// The section's leaves root to the candidate's adapter root; returns where they start in the
    /// candidate's inventory.
    fn check_adapter(
        opened: &PalwTirSectionV1,
        adapter: &TirAdapterV1,
        r: &PalwTirCompositeRefV1,
        what: &str,
        section: &Path,
    ) -> Result<u32, String> {
        let n = u16::try_from(opened.program.params.len()).map_err(|_| format!("{what}: too many params"))?;
        let p = u16::try_from(r.p).map_err(|_| format!("{what}: p past u16"))?;
        let adapter_root = palw_tir_inventory_section_root_v1(&opened.program, p..n, &SectionSource { section: opened, adapter })
            .map_err(|e| format!("{what}: {e}"))?
            .0;
        if adapter_root != r.adapter_root {
            return Err(format!(
                "{}: the adapter section roots to {adapter_root}, the candidate names {}",
                section.display(),
                r.adapter_root
            ));
        }
        PalwTirInventoryIndexV1::new(&opened.program)
            .and_then(|index| index.leaves_before(p))
            .ok_or_else(|| format!("{what}: the TIR inventory refuses the candidate's program"))
    }

    pub fn plan(&self) -> &TirPlan {
        &self.plan
    }

    /// **The weights this artifact verified at load are still the bytes on disk** (audit C-07): every mapping (and the resident
    /// store's descriptor) refuses an in-place rewrite of its file since open. Called before any computation a claim, a seat or
    /// a court answer rests on; a refusal means reload the artifact (replace artifact files by rename, never in place).
    pub fn check_weights_unmodified(&self) -> Result<(), String> {
        let path = self.container.path.display().to_string();
        match &self.weights {
            TirWeightsV1::Mapped(map) => map.check_unmodified().map_err(|e| format!("{path}: {e}"))?,
            TirWeightsV1::Resident(store) => store.check_unmodified()?,
        }
        if let Some(TirAdapterV1::Mapped(map)) = self.composite.as_ref().map(|c| &c.adapter) {
            map.check_unmodified().map_err(|e| format!("{path} (adapter section): {e}"))?;
        }
        Ok(())
    }

    pub fn params(&self) -> &TirParams<'_> {
        &self.params
    }

    /// The file's container — for a composite candidate, its PARENT's (which serves params `0..p`;
    /// the candidate's own header is [`Self::header`]).
    pub fn container(&self) -> &PalwTirContainerV1 {
        &self.container
    }

    /// The header this artifact's class is declared by: the container's, or a composite's section's.
    pub fn header(&self) -> &PalwTirContainerHeaderV1 {
        match &self.composite {
            Some(c) => &c.section.header,
            None => &self.container.header,
        }
    }

    /// A composite candidate's reference (RFC-0004 §6.3), when this is one.
    pub fn composite_ref(&self) -> Option<&PalwTirCompositeRefV1> {
        self.composite.as_ref().map(|c| &c.r)
    }

    /// **The residency serving this artifact's params `0..p`**, when one does — shared by every
    /// candidate of the same parent root.
    pub fn weight_store(&self) -> Option<&Arc<TirWeightStoreV1>> {
        match &self.weights {
            TirWeightsV1::Resident(store) => Some(store),
            TirWeightsV1::Mapped(_) => None,
        }
    }

    /// Is anything of this artifact mapped? Never under a residency (ADR-0112 I-4: no weight a
    /// kernel reads arrives through a page fault).
    pub fn is_mapped(&self) -> bool {
        matches!(self.weights, TirWeightsV1::Mapped(_))
            || self.composite.as_ref().is_some_and(|c| matches!(c.adapter, TirAdapterV1::Mapped(_)))
    }

    /// The residency's numbers, or `None` when the page cache decides.
    pub fn residency_stats(&self) -> Option<TirResidencyStatsV1> {
        self.weight_store().map(|s| s.stats())
    }

    /// Why a default budget was not taken, when it was not (ADR-0112 Decision 2, amended).
    pub fn residency_declined(&self) -> Option<TirResidencyDeclinedV1> {
        self.declined
    }

    /// Bytes this artifact pins for itself beside a shared residency: a composite's adapter and its
    /// private pins (zero for a single artifact).
    pub fn own_pinned_bytes(&self) -> u64 {
        let adapters = match self.composite.as_ref().map(|c| &c.adapter) {
            Some(TirAdapterV1::Held(held)) => held.values().map(|h| h.len() as u64).sum(),
            _ => 0,
        };
        adapters + self.private.values().map(|h| h.len() as u64).sum::<u64>()
    }

    /// The declared layout, if the header carries one.
    pub fn layout(&self) -> Result<Option<PalwTirLayoutV1>, String> {
        Self::layout_from_header(self.header())
    }

    fn layout_from_header(header: &PalwTirContainerHeaderV1) -> Result<Option<PalwTirLayoutV1>, String> {
        let b = &header.layout;
        if b.is_empty() {
            return Ok(None);
        }
        borsh::from_slice(b).map(Some).map_err(|e| format!("the container's layout does not decode: {e}"))
    }

    /// The IR class this artifact declares (program, layout, tokenizer).
    pub fn class(&self) -> Result<PalwTirClassV1, String> {
        Self::class_from_header(self.header())
    }

    fn class_from_header(header: &PalwTirContainerHeaderV1) -> Result<PalwTirClassV1, String> {
        let layout = Self::layout_from_header(header)?.ok_or("the container declares no layout")?;
        Ok(PalwTirClassV1 {
            version: PALW_TIR_CLASS_VERSION_V1,
            program: header.program.clone(),
            layout,
            tokenizer_id: Hash64::from_bytes(header.tokenizer_id),
        })
    }

    /// **The artifact root and inventory leaf count** — derived once: streamed from the mapping
    /// through the consensus inventory, or the residency's open pass; a composite's root is the
    /// composite root over its two sections (checked at open), its count every leaf of both.
    pub fn inventory_root(&self) -> Result<(Hash64, u32), String> {
        self.root
            .get_or_init(|| match (&self.composite, &self.weights) {
                (Some(c), _) => {
                    palw_tir_inventory_leaf_count_v1(&self.plan.program).map(|n| (c.r.artifact_root(), n)).map_err(|e| e.to_string())
                }
                (None, TirWeightsV1::Resident(store)) => Ok(store.root()),
                (None, TirWeightsV1::Mapped(_)) => palw_tir_inventory_root_v1(&self.plan.program, self).map_err(|e| e.to_string()),
            })
            .clone()
    }

    /// Reserve the transient tensor I/O buffer for the full duration of an inventory scan or export.
    /// Small tensors use their actual size; large ones are processed in chunks of at most 64 KiB.
    pub fn with_tensor_buffer<R>(
        &self,
        largest_tensor_bytes: u64,
        use_buffer: impl FnOnce(&mut [u8]) -> Result<R, String>,
    ) -> Result<R, String> {
        let bytes = largest_tensor_bytes.min(64 * 1024);
        let _scratch = if let Some(reserve) = super::memory::memory_reserver_v1() {
            let (root, _) = self.inventory_root()?;
            Some(reserve("tir-inventory-tile", self.class()?.class_id(&root), root, bytes)?)
        } else {
            None
        };
        use_buffer(&mut vec![0; bytes as usize])
    }

    /// Root the actual tensor bytes in a parameter range, in flat inventory order.
    /// This also works across the split of a composite without building a leaf tree.
    pub fn tensor_section_root(&self, params: std::ops::Range<usize>) -> Result<(Hash64, u32), String> {
        use super::residency::{InstanceBytes, authenticate_instance};
        use kaspa_consensus_core::palw_artifact::PalwArtifactMerkleFrontierV1;

        let program = &self.plan.program;
        if params.start >= params.end || params.end > program.params.len() {
            return Err("invalid tensor inventory range".into());
        }
        let start = u16::try_from(params.start).map_err(|_| "too many parameters")?;
        let end = u16::try_from(params.end).map_err(|_| "too many parameters")?;
        self.check_weights_unmodified()?;
        let result = if matches!(self.weights, TirWeightsV1::Mapped(_)) {
            palw_tir_inventory_section_root_v1(program, start..end, self).map_err(|e| e.to_string())?
        } else {
            palw_tir_inventory_leaf_count_v1(program).map_err(|e| e.to_string())?;
            let largest = (start..end)
                .map(|j| kaspa_consensus_core::palw_tir_artifact_v1::palw_tir_tensor_bytes_v1(program, j))
                .max()
                .unwrap_or(0);
            self.with_tensor_buffer(largest, |tile| {
                let mut frontier = PalwArtifactMerkleFrontierV1::new();
                let read = |j, layer, at, buf: &mut [u8]| self.read_bytes(j, layer, at, buf);
                for (j, layer) in self.plan.param_instances_in_order() {
                    if (start..end).contains(&j) {
                        authenticate_instance(
                            program,
                            j,
                            layer,
                            InstanceBytes::Paged { tile, read: &read },
                            &|| Ok(()),
                            &mut |leaf| frontier.push(leaf),
                            &mut |_, _| {},
                        )?;
                    }
                }
                let n = u32::try_from(frontier.leaf_count()).map_err(|_| "too many inventory leaves")?;
                Ok((frontier.root().ok_or("empty tensor inventory")?, n))
            })?
        };
        self.check_weights_unmodified()?;
        Ok(result)
    }

    /// The inventory tree (built once, on first use) — a composite's over every leaf of both
    /// sections, whose own root is no commitment (the composite root is). Under a residency the
    /// leaves are streamed through the file descriptor in chunks, never through a mapping.
    pub fn inventory_tree(&self) -> Result<&TirInventoryTreeV1, String> {
        if let Some(tree) = self.tree.get() {
            return tree.as_ref().map(|held| &held.tree).map_err(|e| e.clone());
        }
        let need =
            super::memory::tir_inventory_tree_storage_need_v1(&self.plan.program, matches!(&self.weights, TirWeightsV1::Resident(_)))?;
        let reserver = super::memory::memory_reserver_v1();
        // The streamed inventory identity is separate from an N-leaf proof tree.
        // Actual node artifact loading has already authenticated/cached this root.
        let memory = if let Some(r) = reserver.as_ref() {
            let (root, _) = self.inventory_root()?;
            let class_id = self.class()?.class_id(&root);
            Some(r("tir-inventory-tree", class_id, root, need)?)
        } else {
            None
        };
        self.tree
            .get_or_init(|| {
                let tree = match &self.weights {
                    TirWeightsV1::Mapped(_) => TirInventoryTreeV1::build(&self.plan.program, self),
                    TirWeightsV1::Resident(_) => {
                        let instances: Vec<(u16, Option<u16>)> = self.plan.param_instances_in_order();
                        let mut leaves = Vec::new();
                        tir_stream_leaves_v1(
                            &self.plan.program,
                            &instances,
                            &|j, layer, at, buf| self.read_bytes(j, layer, at, buf),
                            &mut |leaf| leaves.push(leaf),
                            &mut |_, _, _| {},
                        )?;
                        TirInventoryTreeV1::from_leaves(&self.plan.program, leaves)
                    }
                }?;
                Ok(TirHeldInventoryTreeV1 { tree, _memory: memory, _reserver: reserver })
            })
            .as_ref()
            .map(|held| &held.tree)
            .map_err(|e| e.clone())
    }

    /// **The tree a possession proof of this artifact opens** (RFC-0004 §6.3/§6.7, spec 17 §17.7.1): `None`
    /// for a single artifact, whose class's registered root is its inventory's; for a composite candidate its
    /// ADAPTER section — where the section starts in the candidate's inventory, the section's own root (the
    /// chain's `adapter_root`, which `open_composite` checked the section's leaves to) and the section's leaf
    /// hashes in inventory order. The composite's registered root commits two trees and opens neither: a seat
    /// proves it holds the section, and holds the parent through the parent class's own proof.
    pub fn possession_section(&self) -> Result<Option<(u32, Hash64, &[Hash64])>, String> {
        let Some(c) = &self.composite else { return Ok(None) };
        let section = self
            .inventory_tree()?
            .leaves()
            .get(c.split as usize..)
            .filter(|leaves| !leaves.is_empty())
            .ok_or("the composite's adapter section holds no leaf")?;
        Ok(Some((c.split, c.r.adapter_root, section)))
    }
}

/// A container and its mapping as an inventory source (the parent's root, streamed).
struct ContainerSource<'a> {
    container: &'a PalwTirContainerV1,
    map: &'a MappedFile,
}

impl PalwTirTensorSourceV1 for ContainerSource<'_> {
    fn tensor_bytes(&self, param: u16, layer: Option<u16>) -> Option<Cow<'_, [u8]>> {
        let (off, len) = self.container.locate(param, layer)?;
        self.map.bytes().get(off as usize..(off + len) as usize).map(Cow::Borrowed)
    }
}

/// A section's tensors as an inventory source (params `p..` only).
struct SectionSource<'a> {
    section: &'a PalwTirSectionV1,
    adapter: &'a TirAdapterV1,
}

impl PalwTirTensorSourceV1 for SectionSource<'_> {
    fn tensor_bytes(&self, param: u16, layer: Option<u16>) -> Option<Cow<'_, [u8]>> {
        self.adapter.bytes(self.section, param, layer).map(Cow::Borrowed)
    }
}

/// Every instance's bytes, whole — in place from a mapping, a pinned set, an adapter or a private
/// pin; read from the file for an instance a residency serves by rows (the whole read the tiers
/// never plan, counted by the store).
impl PalwTirTensorSourceV1 for TirArtifactV1 {
    fn tensor_bytes(&self, param: u16, layer: Option<u16>) -> Option<Cow<'_, [u8]>> {
        if let Some(c) = &self.composite
            && u32::from(param) >= c.r.p
        {
            return c.adapter.bytes(&c.section, param, layer).map(Cow::Borrowed);
        }
        if let Some(held) = self.private.get(&(param, layer)) {
            return Some(Cow::Borrowed(held.as_bytes()));
        }
        match &self.weights {
            TirWeightsV1::Mapped(map) => {
                let (off, len) = self.container.locate(param, layer)?;
                map.bytes().get(off as usize..(off + len) as usize).map(Cow::Borrowed)
            }
            TirWeightsV1::Resident(store) => match store.pinned(param, layer) {
                Some(held) => Some(Cow::Borrowed(held.as_bytes())),
                None => store.read_whole_bytes(param, layer).ok().map(Cow::Owned),
            },
        }
    }
}

/// Pieces and chunks of every instance, read exactly: from a mapping, a pinned set, an adapter or a
/// private pin, or through the residency's file descriptor.
impl TirByteSourceV1 for TirArtifactV1 {
    fn read_bytes(&self, param: u16, layer: Option<u16>, at: u64, buf: &mut [u8]) -> Result<(), String> {
        let copy = |bytes: &[u8], buf: &mut [u8]| -> Result<(), String> {
            let piece = usize::try_from(at)
                .ok()
                .and_then(|at| bytes.get(at..at.checked_add(buf.len())?))
                .ok_or_else(|| format!("param {param} at {layer:?}: bytes {at}..+{} leave the instance", buf.len()))?;
            buf.copy_from_slice(piece);
            Ok(())
        };
        if let Some(c) = &self.composite
            && u32::from(param) >= c.r.p
        {
            let bytes =
                c.adapter.bytes(&c.section, param, layer).ok_or_else(|| format!("no tensor for param {param} at {layer:?}"))?;
            return copy(bytes, buf);
        }
        if let Some(held) = self.private.get(&(param, layer)) {
            return copy(held.as_bytes(), buf);
        }
        match &self.weights {
            TirWeightsV1::Mapped(map) => {
                let (off, len) =
                    self.container.locate(param, layer).ok_or_else(|| format!("no tensor for param {param} at {layer:?}"))?;
                let bytes = map.bytes().get(off as usize..(off + len) as usize).ok_or("a tensor past the end of the file")?;
                copy(bytes, buf)
            }
            TirWeightsV1::Resident(store) => store.read_bytes(param, layer, at, buf),
        }
    }
}

/// A single artifact opens against its one root. A composite's leaf opening is against the tree over
/// its every leaf — what an evaluation reads the operand from, no commitment — and what a close
/// carries is made only under its sub-roots ([`TirParamOpenerV1::param_carriage`]): no multiproof
/// against one root is made for it. Every piece is read alone (a residency reads it through the file
/// descriptor; a mapping copies it).
impl TirParamOpenerV1 for TirArtifactV1 {
    fn param_scratch_storage_v1(&self, _leaves: &[u32]) -> Option<u64> {
        // open_with/operands_with read directly into the separately admitted pieces.
        // The lazy persistent inventory tree has its own artifact lifetime; a
        // composite's transient refold has a separate guard inside param_carriage,
        // including direct non-evidence-store callers.
        Some(0)
    }
    fn param_opening(&self, leaf: u32) -> Option<PalwArtifactOpeningV1> {
        self.inventory_tree().ok()?.open_with(&self.plan.program, self, leaf)
    }

    fn param_multiproof(&self, leaves: &[u32]) -> Option<PalwArtifactMultiproofV1> {
        if self.composite.is_some() {
            return None;
        }
        self.inventory_tree().ok()?.multiproof_with(&self.plan.program, self, leaves)
    }

    /// A composite's leaves under its sub-roots (`palw_tir_composite_carriage_v1`): those below the
    /// split in one multiproof over the parent's leaves, the rest rebased in one over the section's.
    fn param_carriage(&self, leaves: &[u32]) -> Option<PalwTirParamOpeningV1> {
        let Some(c) = &self.composite else {
            return self.param_multiproof(leaves).map(PalwTirParamOpeningV1::Single);
        };
        let need = self.composite_carriage_storage_need_v1(leaves)?;
        let reserver = super::memory::memory_reserver_v1();
        let _scratch = if let Some(r) = reserver.as_ref() {
            let root = c.r.artifact_root();
            Some(r("tir-composite-carriage", self.class().ok()?.class_id(&root), root, need).ok()?)
        } else {
            None
        };
        let tree = self.inventory_tree().ok()?;
        let opened = tree.operands_with(&self.plan.program, self, leaves)?;
        let (parent, adapter) = tree.leaves().split_at(usize::try_from(c.split).ok()?.min(tree.leaves().len()));
        palw_tir_composite_carriage_v1(&c.r, c.split, parent, adapter, &opened)
    }
}

impl TirArtifactV1 {
    /// The composite carriage's independent temporary full-subtree refold plus
    /// operand/proof clones. This is operational requested storage, not a fee/RSS
    /// certificate. Single artifacts read siblings off held levels and return zero.
    pub fn composite_carriage_storage_need_v1(&self, leaves: &[u32]) -> Option<u64> {
        let Some(c) = self.composite.as_ref() else { return Some(0) };
        if leaves.is_empty() {
            return None;
        }
        let index = PalwTirInventoryIndexV1::new(&self.plan.program)?;
        let total = index.leaf_count();
        let adapter = total.checked_sub(c.split)?;
        let (mut parent_requested, mut adapter_requested) = (false, false);
        let mut pieces = 1024u64;
        for leaf in leaves {
            let (j, _, _, len) = index.piece_of(*leaf)?;
            if *leaf < c.split {
                parent_requested = true;
            } else {
                adapter_requested = true;
            }
            let name = self.plan.program.params.get(j as usize)?.name.len() as u64;
            pieces = pieces.checked_add(u64::from(len).checked_add(name)?.checked_add(64 * 64 + 256)?.checked_mul(8)?)?;
        }
        // Parent and adapter are folded sequentially. The current + next level's
        // native hash vectors need <2*N hashes, with their own call-local admission.
        let width = u64::from(if parent_requested { c.split } else { 0 }).max(u64::from(if adapter_requested { adapter } else { 0 }));
        width.checked_mul(2 * std::mem::size_of::<Hash64>() as u64)?.checked_add(pieces)?.checked_add(16 << 10)
    }
}
