//! Exercise the packaged palw-evidence binary against a real material provider.
use super::*;
use crate::{
    evidence::fs::FsProvider,
    public_material::{artifact_leaves_of_v1, leaf_hashes_v1, publish_artifact_v1},
};
use kaspa_consensus_core::{
    palw_artifact::artifact_root_v1, palw_public_material_v1::ArtifactManifestV1, palw_tir_artifact_v1::PalwTirTensorSourceV1,
    palw_tir_class_v1::*,
};
use std::{borrow::Cow, collections::BTreeMap};

struct Tensors(BTreeMap<(u16, Option<u16>), Vec<u8>>);
impl PalwTirTensorSourceV1 for Tensors {
    fn tensor_bytes(&self, param: u16, layer: Option<u16>) -> Option<Cow<'_, [u8]>> {
        self.0.get(&(param, layer)).map(|bytes| Cow::Borrowed(bytes.as_slice()))
    }
}

fn fixture(dir: &Path) -> (FsProvider, ArtifactManifestV1) {
    let provider = FsProvider::new(dir.join("provider"));
    let fx = misaka_palw_tir_sketch::fixture::wide128_v1(11);
    let weights = Tensors(fx.params.tensors.iter().map(|(k, t)| (*k, t.to_le_bytes())).collect());
    let leaves = artifact_leaves_of_v1(&fx.program, &weights).unwrap();
    let root = artifact_root_v1(&leaf_hashes_v1(&leaves)).unwrap();
    let class = PalwTirClassV1 {
        version: PALW_TIR_CLASS_VERSION_V1,
        program: fx.program.encode(),
        layout: PalwTirLayoutV1 {
            version: PALW_TIR_LAYOUT_VERSION_V1,
            max_context: 64,
            checkpoint_interval: 2,
            h_tile: 2,
            commit_tiles: Vec::new(),
            state_tiles: Vec::new(),
        },
        tokenizer_id: Hash64::from_bytes([17; 64]),
    };
    let network = Hash64::from_bytes([9; 64]);
    let kernel = misaka_palw_kernel::trace::ParamCommitmentsV1::of(&fx.params);
    let manifest = ArtifactManifestV1::of(network, class, root, Hash64::from_bytes(kernel.root()), &leaves, 1000);
    publish_artifact_v1(&[&provider], &manifest, &leaves, &[], 1).unwrap();
    (provider, manifest)
}

#[test]
fn resident_workers_accept_existing_fixture_and_refuse_other_class_or_inventory() {
    use crate::public_material::{fetch_artifact_v1, write_container_v1};
    let dir = tempfile::tempdir().unwrap();
    let (provider, manifest) = fixture(dir.path());
    let (network, class, root) = (manifest.network_domain, manifest.v2_class(), manifest.artifact_root);
    let fetched = fetch_artifact_v1(&[&provider], network, class, root, None, class).unwrap();
    let path = dir.path().join("local.palwtir");
    write_container_v1(&path, &fetched).unwrap();
    assert_eq!(open_selected(&path, network, class, root).unwrap().inventory_root().unwrap().0, root);
    let wrong = Hash64::from_bytes([8; 64]);
    assert!(open_selected(&path, network, wrong, root).is_err());
    assert!(open_selected(&path, network, class, wrong).is_err());
}

#[test]
#[ignore = "requires the candidate palw-evidence binary (MISAKA_TEST_PALW_EVIDENCE)"]
fn registered_model_cold_hook_rejects_wrong_network_and_reuses_verified_cache() {
    let dir = tempfile::tempdir().unwrap();
    let (_, manifest) = fixture(dir.path());
    let provider_path = dir.path().join("provider");
    let (network, root) = (manifest.network_domain, manifest.artifact_root);
    let mut policy = Policy {
        helper: std::env::var_os("MISAKA_TEST_PALW_EVIDENCE").expect("candidate palw-evidence").into(),
        cache_dir: dir.path().join("cache"),
        providers: format!("dir:{}", provider_path.display()),
        max_file_bytes: 16 << 20,
        whole_container: false,
        max_memory_bytes: 1 << 30,
        timeout_seconds: 30,
    };
    let wrong = Hash64::from_bytes([8; 64]);
    let class = manifest.v2_class();
    assert!(policy.fetch(wrong, class, root, FetchStage::RegisteredExecution).is_err());
    assert!(!policy.cache_dir.join(wrong.to_string()).join(class.to_string()).join(format!("{root}.palwtir")).exists());
    let (artifact, cold) = policy.fetch(network, class, root, FetchStage::RegisteredExecution).unwrap();
    assert!(cold);
    assert_eq!(artifact.inventory_root().unwrap(), (root, manifest.leaf_hashes.len() as u32));
    policy.helper = dir.path().join("now-unavailable");
    assert!(!policy.fetch(network, class, root, FetchStage::RegisteredExecution).unwrap().1);
}

#[test]
fn whole_container_cold_fetch_preserves_bytes_and_rejects_mismatched_or_corrupt_sources() {
    use crate::{
        public_material::{fetch_artifact_v1, write_container_v1},
        registered_container::{fetch, publish},
        transport::{ProviderSpecV1, server},
    };
    let work = tempfile::tempdir().unwrap();
    let (legacy, manifest) = fixture(work.path());
    let (net, class, root) = (manifest.network_domain, manifest.v2_class(), manifest.artifact_root);
    let fetched = fetch_artifact_v1(&[&legacy], net, class, root, None, class).unwrap();
    let source = work.path().join("original.palwtir");
    write_container_v1(&source, &fetched).unwrap();
    let len = fs::metadata(&source).unwrap().len();
    let dir = work.path().join("provider");
    let source_specs = [ProviderSpecV1::Dir(dir.clone())];
    let wrong = Hash64::from_bytes([8; 64]);
    assert!(publish(&source, &dir, net, wrong, root, len).is_err());
    assert!(publish(&source, &dir, net, class, root, len - 1).is_err());
    let published = publish(&source, &dir, net, class, root, len).unwrap();
    assert_eq!(publish(&source, &dir, net, class, root, len).unwrap(), published);
    let refused = work.path().join("refused");
    assert!(fetch(&source_specs, &refused, net, class, root, len - 1).is_err());

    // A mirror serves a different network's binding under the requested network's URL.
    let aliased = dir.join("containers").join(wrong.to_string()).join(class.to_string()).join(root.to_string());
    fs::create_dir_all(&aliased).unwrap();
    fs::copy(published.join("binding.json"), aliased.join("binding.json")).unwrap();
    assert!(fetch(&source_specs, &refused, wrong, class, root, len).is_err());
    assert_eq!(fs::read_dir(&refused).unwrap().count(), 0);

    let endpoint = server::start("127.0.0.1:0", dir.clone(), server::ServerConfig::default()).unwrap();
    let via_http = fetch(&[ProviderSpecV1::Http(endpoint.url())], &work.path().join("http"), net, class, root, len).unwrap();
    endpoint.stop();
    assert_eq!(fs::read(&via_http).unwrap(), fs::read(&source).unwrap());
    let installed = fetch(&source_specs, &work.path().join("local"), net, class, root, len).unwrap();
    assert_eq!(fs::read(&installed).unwrap(), fs::read(&source).unwrap());

    fs::write(published.join("model.palwtir"), b"truncated").unwrap();
    assert!(fetch(&source_specs, &refused, net, class, root, len).is_err());
    assert!(publish(&source, &dir, net, class, root, len).is_err());
    assert_eq!(fs::read_dir(&refused).unwrap().count(), 0);
}

// The operator supplies a disposable cold cache and a separately pinned model inventory.
// Exercise the same entry point and policy document as the resident Miner and Panel.
#[test]
#[ignore = "requires an operator-supplied model, running provider and empty test cache"]
fn operator_model_cold_fetch_and_cache_hit_match_the_pinned_container() {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Expected {
        network: Hash64,
        class: Hash64,
        inventory: Hash64,
        file_digest: Hash64,
        bytes: u64,
    }
    let input = std::env::var_os("MISAKA_TEST_REGISTERED_MODEL").expect("separately pinned model record");
    let expected: Expected = serde_json::from_reader(File::open(input).unwrap()).unwrap();
    let config = std::env::var_os(POLICY).expect("worker acquisition policy");
    let policy: Policy = serde_json::from_reader(File::open(config).unwrap()).unwrap();
    assert!(policy.whole_container);
    let path = policy
        .cache_dir
        .join(expected.network.to_string())
        .join(expected.class.to_string())
        .join(format!("{}.palwtir", expected.inventory));
    assert!(!path.try_exists().unwrap(), "expected a new cold cache");
    for should_fetch in [true, false] {
        let (model, fetched) = open(None, expected.network, expected.class, expected.inventory).unwrap();
        assert_eq!(fetched, should_fetch);
        assert_eq!(model.class().unwrap().class_id(&expected.inventory), expected.class);
        assert_eq!(model.inventory_root().unwrap().0, expected.inventory);
    }
    assert_eq!(fs::metadata(&path).unwrap().len(), expected.bytes);
    assert_eq!(Hash64::from_bytes(misaka_palw_tir_artifact::file_digest_v1(&path).unwrap()), expected.file_digest);
}
