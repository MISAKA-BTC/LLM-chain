//! Read-only comparison with retained A16 declarations and recorded TIR identities.
//! The old arithmetic trials and layout declaration are evidence, never model openings.
use kaspa_consensus_core::{
    Hash64,
    palw_class_sync_v1::validate_class_declaration_v1,
    palw_state_v2::PalwChainStateV2,
    palw_tir_class_v1::{PALW_TIR_CLASS_VERSION_V1, palw_tir_class_id_from_digests_v1},
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path};

pub(super) fn check_materials(state: &PalwChainStateV2, folder: &Path) -> Value {
    let refs: Value = serde_json::from_str(include_str!("../../docs/evidence/palw/devnet-seven-1216/verification.json")).unwrap();
    let rows = refs["offlineA16"].as_object().unwrap();
    let mut seen = BTreeSet::new();
    let mut legacy = Vec::new();
    let mut declarations = Vec::new();
    for line in include_str!("../../docs/evidence/palw/testnet12-candidate-2b67d21/source-declarations.sha256").lines() {
        let (digest, name) = line.split_once("  ").unwrap();
        let id: Hash64 = name.strip_suffix(".declaration").unwrap().parse().unwrap();
        assert_eq!(name, format!("{id}.declaration"));
        assert!(seen.insert(id));
        let bytes = std::fs::read(folder.join(name)).unwrap();
        super::check(&bytes, digest);
        let class = state.class(&id).unwrap();
        let semantics = state.class_semantics_v1(&id);
        let decoded = validate_class_declaration_v1(id, class, semantics, &bytes).unwrap();
        assert!(state.tir_class_v1(&id).is_none());
        if let Some(bond) = class.registrant_bond {
            assert_eq!(decoded.registrant_bond, bond);
        }
        let trials: Vec<_> = rows.values().filter(|r| r["observed"]["class_id"] == json!(id)).collect();
        assert_eq!(trials.len(), 1);
        let trial = trials[0];
        assert_eq!(trial["observed"]["artifact_root"], json!(class.artifact_root));
        assert_eq!(trial["observed"]["network"], "testnet-12");
        assert_eq!(trial["observed"]["verdict"], "EQUAL");
        if trial["strictRegistration"] == true {
            let registered = &trial["observed"]["a16_registration"];
            assert_eq!(registered["class_id"], json!(id));
            assert_eq!(registered["artifact_root"], json!(class.artifact_root));
        }
        legacy.push(json!({
            "model":id,"registeredDaa":class.registered_daa,"artifactRoot":class.artifact_root,
            "declarationSha256":digest,"registrantCompared":class.registrant_bond.is_some(),
            "priorArithmeticStrict":trial["strictRegistration"],"priorLogSha256":trial["sha256"],
            "semantics":semantics.map(|s|json!({"manifest":s.runtime_manifest_hash,"tokenizer":s.tokenizer_id,"from":s.bound_from_daa})),
        }));
        declarations.push((id, bytes));
    }
    assert_eq!(declarations.len(), 3);
    let mut refused = 0;
    for (id, _) in &declarations {
        for (other, wire) in &declarations {
            if id != other {
                assert!(validate_class_declaration_v1(*id, state.class(id).unwrap(), state.class_semantics_v1(id), wire).is_err());
                refused += 1;
            }
        }
    }
    let mut tir = Vec::new();
    for id in state.class_ids() {
        let Some(record) = state.tir_class_v1(&id) else { continue };
        let root = state.class(&id).unwrap().artifact_root;
        record.check_program_v1().unwrap();
        let derive = |layout: &Hash64| {
            palw_tir_class_id_from_digests_v1(
                PALW_TIR_CLASS_VERSION_V1, &record.graph_ir_root, layout, &root, &record.tokenizer_id,
            )
        };
        assert_eq!(derive(&record.layout_digest), id);
        assert_ne!(derive(&Hash64::default()), id);
        let saved = refs["sourceDistributions"].as_array().unwrap().iter().find(|entry| entry["classId"] == json!(id));
        if let Some(entry) = saved {
            assert_eq!(entry["inventoryRoot"], json!(root));
            assert_eq!(entry["archivedDeclaration"]["layout_digest"], json!(record.layout_digest));
        }
        tir.push(json!({"model":id,"inventory":root,"graph":record.graph_ir_root,"layout":record.layout_digest,
                        "tokenizer":record.tokenizer_id,"matchesArchivedLayout":saved.is_some()}));
    }
    assert_eq!(tir.len(), 3);
    assert_eq!(tir.iter().filter(|r| r["matchesArchivedLayout"] == true).count(), 1);
    json!({"legacy":legacy,"wrongClassDeclarationsRejected":refused,"tir":tir,
           "scope":"Selected class contexts and TIR IDs only. No original files, independent tokenizer authentication, new votes, or paid execution."})
}
