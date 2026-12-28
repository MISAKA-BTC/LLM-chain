// Actual janitor-generated WAL across a real renamed snapshot and controlled
// directory-barrier refusal. The finality oracle is an explicit storage fixture.
use super::*;
use crate::monetary_material::PUBLICATION_CHECKPOINT_V4;
fn fail_after_rename(stage: u8) -> std::io::Result<()> {
    if stage == 2 { Err(std::io::Error::other("GC directory barrier control")) } else { Ok(()) }
}
struct ResetHook;
impl Drop for ResetHook {
    fn drop(&mut self) {
        PUBLICATION_CHECKPOINT_V4.with(|hook| hook.set(None));
    }
}
#[test]
fn provider_publication_janitor_keeps_exact_durable_intent_until_cold_replay() {
    let dir = std::env::temp_dir().join(format!(
        "misaka-gc-publication-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    let file = dir.join("provider");
    let (mut store, row, ledger) = typed_store(&file);
    let mut janitor = MonetaryMaterialGcJanitorV1::open(&file).unwrap();
    let tail = row.tail_block.unwrap();
    let release = h(501);
    let root = row.terms.root;
    let consent = row.consent;
    let expected_claims: Vec<_> =
        store.held_native_authorities().get(&consent).map(|claims| claims.iter().copied().collect()).unwrap_or_default();
    let mut oracle = Fake { rows: Ok(vec![row]), chain: vec![release], finalized: Some((root, consent, tail, release)), calls: 0 };
    assert_eq!(janitor.tick(&mut store, &mut oracle).unwrap().retained, 1);
    let journal = fs::read(dir.join("provider.gc-journal")).unwrap();
    oracle.rows = Ok(vec![]);
    PUBLICATION_CHECKPOINT_V4.with(|hook| hook.set(Some(fail_after_rename)));
    let _reset = ResetHook;
    assert!(janitor.tick(&mut store, &mut oracle).is_err());
    PUBLICATION_CHECKPOINT_V4.with(|hook| hook.set(None));
    let why = store.ensure_published_state_v4().unwrap_err();
    assert_eq!(store.held_contracts(), vec![(consent, root)], "the obsolete projection cannot claim the disk's absence");
    let path = dir.join("provider.gc-intent");
    let bytes = fs::read(&path).unwrap();
    let saved: MonetaryGcCompletedV2 = borsh::from_slice(&bytes).unwrap();
    assert_eq!(
        (saved.intent.root, saved.intent.stored_consent, saved.intent.release_consent, saved.intent.tail, saved.intent.release_block),
        (root, consent, consent, tail, release)
    );
    assert_eq!(
        saved.native_claims, expected_claims,
        "preserve the actual saved inventory; this kernel storage fixture has no native-held authority IDs"
    );
    assert_eq!(
        fs::read(dir.join("provider.gc-journal")).unwrap(),
        journal,
        "uncertain publication cannot publish a misleading completed/watch journal"
    );
    let calls = oracle.calls;
    assert_eq!(janitor.tick(&mut store, &mut oracle).unwrap_err(), why);
    assert_eq!(oracle.calls, calls, "retry on stale memory must not ask more witnesses");
    assert_eq!(fs::read(&path).unwrap(), bytes);
    drop(store);
    drop(janitor);
    let mut store = DurableMonetaryMaterialProviderV1::open(&file, 1 << 24, 1 << 26, Some(&ledger), |_| None).unwrap();
    assert!(store.held_contracts().is_empty(), "the actual renamed snapshot is recovered");
    let mut janitor = MonetaryMaterialGcJanitorV1::open(&file).unwrap();
    // A missing witness still cannot convert physical absence into completion.
    oracle.finalized = None;
    assert!(janitor.tick(&mut store, &mut oracle).unwrap().deleted.is_empty());
    assert!(janitor.completed_receipts().next().is_none());
    assert_eq!(
        fs::read(&path).unwrap(),
        bytes,
        "already-published deletion must keep its only durable tuple across authority refusal"
    );
    oracle.finalized = Some((root, consent, tail, release));
    let report = janitor.tick(&mut store, &mut oracle).unwrap();
    assert_eq!(report.deleted, vec![consent]);
    assert_eq!(report.retained, 0);
    assert!(!path.exists());
    assert_eq!(janitor.completed_receipts().cloned().collect::<Vec<_>>(), vec![saved.clone()]);
    drop(store);
    drop(janitor);
    assert_eq!(MonetaryMaterialGcJanitorV1::open(&file).unwrap().completed_receipts().cloned().collect::<Vec<_>>(), vec![saved]);
    fs::remove_dir_all(dir).unwrap();
}

/// Inject only the selected observations. The retained scopes, provider
/// snapshot, write-ahead intent and completion journal are the normal ones.
struct Shared {
    inner: Fake,
    claims: Vec<Hash64>,
    owed: Option<Hash64>,
    move_before_rename: bool,
    replacements: usize,
}
impl MonetaryMaterialGcOracleV1 for Shared {
    fn covenant_rows(&mut self) -> Result<(BlockHash, Vec<PalwMonetaryMaterialRowV1>), String> {
        self.inner.covenant_rows()
    }
    fn chain_after(&mut self, low: BlockHash, limit: usize) -> Result<Vec<BlockHash>, String> {
        self.inner.chain_after(low, limit)
    }
    fn release_finalized(&mut self, root: Hash64, consent: Hash64, tail: Hash64, block: BlockHash) -> Result<bool, String> {
        self.inner.release_finalized(root, consent, tail, block)
    }
    fn references_clear(&mut self, claims: &[Hash64]) -> Result<bool, String> {
        assert_eq!(claims, self.claims.as_slice());
        Ok(!claims.iter().any(|claim| Some(*claim) == self.owed))
    }
    fn publish_deletion(&mut self, claims: &[Hash64], publish: &mut dyn FnMut() -> std::io::Result<()>) -> std::io::Result<()> {
        assert_eq!(claims, self.claims.as_slice());
        if self.move_before_rename {
            return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "selection moved"));
        }
        assert!(self.owed.is_none());
        publish()?;
        self.replacements += 1;
        Ok(())
    }
}

#[test]
fn shared_claim_appeal_reorg_and_interrupted_last_release_publish_once() {
    let dir = std::env::temp_dir().join(format!(
        "misaka-gc-shared-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    let file = dir.join("provider");
    let (mut store, row, ledger) = typed_store_for(&file, true);
    let intact = fs::read(&file).unwrap();
    let mut janitor = MonetaryMaterialGcJanitorV1::open(&file).unwrap();
    let root = row.terms.root;
    let other = row.terms.dependencies[0];
    let mut claims = vec![root, other];
    claims.sort();
    let consent = row.consent;
    let finished = (root, consent, row.tail_block.unwrap(), h(501));
    {
        use kaspa_consensus_core::{
            palw_material_capacity_v1::{PalwMonetaryMaterialProviderStoreV1, PalwMonetaryMaterialDemandV1},
            palw_native_resource_v1::NativeRetainedV1,
            palw_state_v2::PalwBondKeyV2,
            tx::TransactionOutpoint,
        };
        let canonical = store.unshared_file_for_comparison();
        assert!(intact.len() < canonical.len());
        let load = |bytes: &[u8]| NativeRetainedV1::<PalwMonetaryMaterialProviderStoreV1>::recover_provider_verified_v1(
            bytes, 1 << 24, 1 << 26, Some(&ledger), |_| None,
        ).unwrap();
        let shared = load(&intact);
        let separate = load(&canonical);
        assert_eq!(shared, separate);
        assert_eq!(shared.provider_encoded_v1().unwrap().as_slice(), canonical.as_slice());
        let provider = PalwBondKeyV2(TransactionOutpoint::new(h(8), 0));
        for id in [root, other] {
            let demand = PalwMonetaryMaterialDemandV1::Kernel { stage: 0, position: 0 };
            assert_eq!(shared.answer_action(consent,root,id,provider,demand).unwrap(),
                separate.answer_action(consent,root,id,provider,demand).unwrap());
        }
        assert_eq!(shared.held_contracts_v1(), separate.held_contracts_v1());
        assert!(shared.has_exact_original_manifest(consent, row.terms.material_manifest.as_ref().unwrap()));
    }
    let mut oracle = Shared {
        inner: Fake { rows: Ok(vec![row]), chain: vec![h(501)], finalized: Some(finished), calls: 0 },
        claims,
        owed: Some(other),
        move_before_rename: false,
        replacements: 0,
    };
    assert_eq!(janitor.tick(&mut store, &mut oracle).unwrap().retained, 1);
    oracle.inner.rows = Ok(vec![]);
    // A has terminated, B has an in-time appeal. Neither a finalized
    // release tuple nor an empty native-only authority index suffices.
    assert!(store.held_native_authorities()[&consent].is_empty());
    assert!(janitor.tick(&mut store, &mut oracle).unwrap().deleted.is_empty());
    assert!(!janitor.intent.exists());
    oracle.owed = None;
    oracle.move_before_rename = true;
    assert!(janitor.tick(&mut store, &mut oracle).unwrap().deleted.is_empty());
    assert!(janitor.intent.exists());
    assert_eq!(fs::read(&file).unwrap(), intact);
    // Branch change reopens the first obligation before intent replay.
    oracle.move_before_rename = false;
    oracle.owed = Some(root);
    assert!(janitor.tick(&mut store, &mut oracle).unwrap().deleted.is_empty());
    assert_eq!(fs::read(&file).unwrap(), intact);
    assert_eq!(oracle.replacements, 0);
    oracle.owed = None;
    let _reset = ResetHook;
    PUBLICATION_CHECKPOINT_V4.with(|hook| hook.set(Some(fail_after_rename)));
    assert!(janitor.tick(&mut store, &mut oracle).is_err());
    PUBLICATION_CHECKPOINT_V4.with(|hook| hook.set(None));
    assert_eq!(oracle.replacements, 1);
    assert!(janitor.intent.exists());
    assert!(janitor.completed_receipts().next().is_none());
    drop(janitor);
    drop(store);
    let mut store = DurableMonetaryMaterialProviderV1::open(&file, 1 << 24, 1 << 26, Some(&ledger), |_| None).unwrap();
    let mut janitor = MonetaryMaterialGcJanitorV1::open(&file).unwrap();
    assert!(store.held_contracts().is_empty());
    oracle.inner.finalized = None;
    assert!(janitor.tick(&mut store, &mut oracle).unwrap().refused.is_some());
    assert!(janitor.intent.exists());
    oracle.inner.finalized = Some(finished);
    assert_eq!(janitor.tick(&mut store, &mut oracle).unwrap().deleted, vec![consent]);
    assert!(janitor.tick(&mut store, &mut oracle).unwrap().deleted.is_empty());
    assert_eq!(oracle.replacements, 1);
    assert_eq!(janitor.completed_receipts().count(), 1);
    janitor.acknowledge_metadata_cleanup(consent).unwrap();
    janitor.acknowledge_metadata_cleanup(consent).unwrap();
    assert!(MonetaryMaterialGcJanitorV1::open(&file).unwrap().completed_receipts().next().is_none());
    drop(store);
    fs::remove_dir_all(dir).unwrap();
}
