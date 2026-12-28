//! Explicitly authorized Court fee pair for a single non-paying evaluation.
//! The local file can propose evidence only. The selected native contract
//! decides eligibility, the deadline, available capacity and the two packets.
use super::{ConsensusApi, Hash64, PanelMaterialFunding, invalid};
use kaspa_consensus_core::{palw_fast_worker_v1::current, palw_model_market_v1::moe2::award_reference::Moe2AwardReference};
use misaka_palw_remote::tb1_exposure::exec_input::evaluation_filing::read;
use std::{io, path::Path};

pub(super) mod openings;

pub(super) fn bind(root: &Path, spec: &mut PanelMaterialFunding) -> io::Result<()> {
    if (spec.evaluation_opening_fees.is_some() || spec.evaluation_approval_fees.is_some())
        && (spec.evaluation_filing_directory.is_none() || spec.retry_from_change || !spec.next_fee_pairs.is_empty() || spec.fee_pair_file.is_some())
    {
        return Err(invalid("evaluation actions require separate fixed inputs and a dedicated evaluation plan"));
    }
    let Some(dir) = &mut spec.evaluation_filing_directory else { return Ok(()) };
    if dir.as_os_str().is_empty()
        || !spec.public_request
        || spec.original.is_none_or(|claim| claim == Hash64::default())
        || spec.end_record
        || spec.after_public_last_chunk
        || !spec.public_openings.is_empty()
        || spec.history_filing_directory.is_some()
        || spec.history_model.is_some()
    {
        return Err(invalid("evaluation filing requires a dedicated public fee plan and one named Original"));
    }
    *dir = root.join(&*dir);
    Ok(())
}

pub(super) fn prepare(
    native: &dyn ConsensusApi,
    tip: Hash64,
    epoch: u64,
    claim: Hash64,
    directory: &Path,
) -> io::Result<Option<(Hash64, [Vec<u8>; 2])>> {
    let generation = native.palw_producer_read_generation_v1();
    let check = || {
        current(native, tip, epoch)?;
        if native.palw_producer_read_generation_v1() != generation {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok::<_, io::Error>(())
    };
    check()?;
    let Some(block) = native.palw_qf1_original_block(tip, claim)? else { return Ok(None) };
    let Some(evidence) = read(directory, claim, block)? else { return Ok(None) };
    check()?;
    let Some(pair) = native.palw_qf1_evaluation_filing(tip, claim, &evidence)? else { return Ok(None) };
    if pair[0] != evidence || Moe2AwardReference::decode(&pair[1]).map_err(|e| invalid(e.reason()))?.claim != claim {
        return Err(invalid("evaluation returned a different disclosure or Claim"));
    }
    check()?;
    Ok(Some((block, pair)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::{Qf1TerminalCarrier, Qf1TerminalRelation};
    use kaspa_consensus_core::{
        errors::pruning::PruningImportResult,
        palw_qf1::TreeKind,
        palw_tb1::panel_material::PublicOpening,
        pruning::PruningImportSessionStateV1,
        tx::{TransactionOutpoint, UtxoEntry},
    };
    use std::{
        fs,
        os::unix::fs::symlink,
        sync::atomic::{AtomicU64, Ordering},
    };

    fn h(id: u64) -> Hash64 {
        Hash64::from_u64_word(id)
    }

    #[test]
    fn filing_requires_opt_in_and_a_single_unambiguous_claim() {
        let root = Path::new("home");
        let mut input = serde_json::json!({"outpoints": ["a", "b"], "original": h(1), "public_request": true});
        let legacy: PanelMaterialFunding = serde_json::from_value(input.clone()).unwrap();
        assert!(legacy.evaluation_filing_directory.is_none());
        input["evaluation_filing_directory"] = "evaluation".into();
        let mut plan: PanelMaterialFunding = serde_json::from_value(input.clone()).unwrap();
        bind(root, &mut plan).unwrap();
        assert_eq!(plan.evaluation_filing_directory, Some(root.join("evaluation")));
        for (key, value) in [
            ("public_request", serde_json::json!(false)),
            ("original", serde_json::Value::Null),
            ("original", serde_json::json!(Hash64::default())),
            ("end_record", serde_json::json!(true)),
            ("after_public_last_chunk", serde_json::json!(true)),
            ("history_model", serde_json::json!("model")),
            ("history_filing_directory", serde_json::json!("history")),
            ("evaluation_filing_directory", serde_json::json!("")),
        ] {
            let mut invalid = input.clone();
            invalid[key] = value;
            let mut plan = serde_json::from_value(invalid).unwrap();
            assert!(bind(root, &mut plan).is_err(), "{key}");
        }
        plan.public_openings.push(PublicOpening { tree: TreeKind::Trace, index: 0, tile: None });
        assert!(bind(root, &mut plan).is_err());
    }

    fn wire(block: Hash64) -> Vec<u8> {
        Qf1TerminalCarrier { relation: Qf1TerminalRelation::Stop, original_block: block, disclosure: &[1] }.encode().unwrap()
    }

    #[test]
    fn no_legacy_default_other_receipt_symlink_or_oversized_disclosure() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join(h(1).to_string());
        fs::create_dir(&folder).unwrap();
        let file = folder.join(format!("evaluation-{}.filing", h(2)));
        let wrong = folder.join("history.filing");
        let load = || read(dir.path(), h(1), h(2));
        fs::write(&wrong, wire(h(2))).unwrap();
        fs::write(folder.join(format!("evaluation-{}.filing", h(3))), wire(h(3))).unwrap();
        assert_eq!(load().unwrap(), None);
        symlink(&wrong, &file).unwrap();
        assert!(load().is_err());
        fs::remove_file(&file).unwrap();
        for bytes in [vec![], vec![0; 10], wire(h(3))] {
            fs::write(&file, bytes).unwrap();
            assert!(load().is_err());
        }
        let mut bytes = wire(h(2));
        bytes.resize(bytes.len() + Qf1TerminalRelation::Stop.max_disclosure_bytes(), 0);
        fs::write(&file, bytes).unwrap();
        assert!(load().is_err());
        fs::write(&file, wire(h(2))).unwrap();
        assert_eq!(load().unwrap(), Some(wire(h(2))));
        assert_eq!(read(dir.path(), h(9), h(2)).unwrap(), None);
    }

    #[derive(Default)]
    struct View {
        checked: AtomicU64,
        publication: AtomicU64,
        change: bool,
        result: Option<[Vec<u8>; 2]>,
    }

    impl ConsensusApi for View {
        fn get_virtual_daa_score(&self) -> u64 {
            10
        }
        fn get_checked_virtual_utxo_entry_v1(&self, _: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
            Ok(Some(UtxoEntry::new(4_000_000, Default::default(), 0, false)))
        }
        fn get_checked_selected_utxo_entry_v1(&self, point: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
            self.get_checked_virtual_utxo_entry_v1(point)
        }
        fn get_sink(&self) -> Hash64 {
            h(3)
        }
        fn is_consensus_in_transitional_ibd_state(&self) -> bool {
            false
        }
        fn pruning_import_status(&self) -> PruningImportResult<(PruningImportSessionStateV1, bool)> {
            Ok((Default::default(), true))
        }
        fn palw_producer_read_generation_v1(&self) -> Option<u64> {
            Some(self.publication.load(Ordering::SeqCst))
        }
        fn palw_qf1_original_block(&self, tip: Hash64, claim: Hash64) -> io::Result<Option<Hash64>> {
            assert_eq!((tip, claim), (h(3), h(1)));
            Ok(Some(h(2)))
        }
        fn palw_qf1_evaluation_filing(&self, tip: Hash64, claim: Hash64, evidence: &[u8]) -> io::Result<Option<[Vec<u8>; 2]>> {
            assert_eq!((tip, claim), (h(3), h(1)));
            assert_eq!(evidence, wire(h(2)));
            self.checked.fetch_add(1, Ordering::SeqCst);
            if self.change {
                self.publication.fetch_add(1, Ordering::SeqCst);
            }
            Ok(self.result.clone())
        }
        fn palw_qf1_live_original_page(&self, _: Hash64, _: Option<Hash64>) -> io::Result<(Vec<(Hash64, Hash64)>, Option<Hash64>)> {
            panic!("a named evaluation must never discover other claims")
        }
    }

    #[test]
    fn selected_evidence_must_match_both_returned_packets_and_the_same_view() {
        let dir = tempfile::tempdir().unwrap();
        let load = |api: &View| prepare(api, h(3), 0, h(1), dir.path());
        let pair = |claim| {
            [wire(h(2)), Moe2AwardReference { claim, attempt: [5; 32], close: h(6), slot: 0, reservation: h(7) }.encode().to_vec()]
        };
        let mut api = View { result: Some(pair(h(1))), ..Default::default() };
        assert_eq!(load(&api).unwrap(), None);
        let folder = dir.path().join(h(1).to_string());
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join(format!("evaluation-{}.filing", h(2))), wire(h(2))).unwrap();
        assert_eq!(load(&api).unwrap(), Some((h(2), pair(h(1)))));
        assert!(prepare(&api, h(3), 1, h(1), dir.path()).is_err());
        api.change = true;
        assert_eq!(load(&api).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        api.change = false;
        api.result = None;
        assert_eq!(load(&api).unwrap(), None);
        api.result = Some(pair(h(9)));
        assert!(load(&api).is_err());
        api.result = Some([wire(h(9)), pair(h(1))[1].clone()]);
        assert!(load(&api).is_err());
    }

    #[test]
    fn holder_rechecks_late_evidence_at_same_tip_without_funding_another_task() {
        use super::super::ReadyFees;
        use kaspa_consensus_core::{
            config::{Config, params::Params},
            network::{NetworkId, NetworkType},
        };
        use std::{os::unix::fs::PermissionsExt, sync::Arc};
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        let seed = root.join("ready-fee.seed");
        fs::write(&seed, [10; 32]).unwrap();
        fs::set_permissions(&seed, fs::Permissions::from_mode(0o600)).unwrap();
        let spec = serde_json::json!({
            "maximum_fee_sompi": 10_000,
            "outpoints": [[null,null,null,null],[null,null,null,null]],
            "panel_material": {
                "public_request": true,
                "evaluation_filing_directory": "evidence",
                "original": h(1),
                "outpoints": [format!("{}:0", h(8)), format!("{}:0", h(9))]
            }
        });
        fs::write(root.join("ready-fees.json"), serde_json::to_vec(&spec).unwrap()).unwrap();
        let mut fees = ReadyFees::open(root).unwrap().unwrap();
        assert!(fees.public_court_tasks_only());
        assert_eq!(fees.cap, 10_000);
        let config = Config::new(Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12)));
        let reader = Arc::new(View::default());
        let api: Arc<dyn ConsensusApi> = reader.clone();
        fees.bind_material_view(Arc::downgrade(&api), 0);
        let poll = |fees: &mut ReadyFees| fees.material_pair(api.as_ref(), &config, h(3));
        let original_points = fees.pending_material_points(h(3)).unwrap();
        assert!(poll(&mut fees).unwrap().is_none());
        assert_eq!(reader.checked.load(Ordering::SeqCst), 0);
        let dir = root.join("evidence").join(h(1).to_string());
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(format!("evaluation-{}.filing", h(2))), wire(h(2))).unwrap();
        assert!(poll(&mut fees).unwrap().is_none());
        assert_eq!(reader.checked.load(Ordering::SeqCst), 1);
        assert_eq!(fees.pending_material_points(h(3)), Some(original_points));
        assert!(!root.join("court-verdicts").exists());
    }
}
