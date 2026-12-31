//! Full P2 admission using the public held-blue5565 inputs, never injected P2 rows.
//! This is an admission-unit point at the source header with its authenticated
//! parent. It does not claim full candidate/native-script validation or child
//! progress. Those are separate four-node gates in the read-only oracle.
use super::*;
use crate::{
    config::{gc2_isolated, paid_devnet::GenesisManifest},
    palw_fork_choice_rule_e_leaf_v3::palw_committed_state_root_v2,
    palw_state_v2::PalwStateCarriageV2,
    tx::{ScriptPublicKey, ScriptVec, Transaction},
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::PathBuf};

const FIXTURE_PIN: &str = "5376134f70099439a2ac8d4d516ff8410d27c3f51f3a096cf1269b940422ca04";
const SOURCE: &str =
    "7470156e8ed815d133b981bd70f34690e39c93a371541d425453dd985c1f1c4549a1c36fb9260d9c7a438e65612eb2efb63b0a2556ee51ffee473407f9e00b8a";

struct Carrier {
    transaction: Transaction,
    fee_entries: Vec<UtxoEntry>,
    index: u32,
    bond: TransactionOutpoint,
    held: UtxoEntry,
    fee: u64,
}
struct Fixture {
    params: Params,
    state: PalwChainStateV2,
    parent: Hash64,
    point: PalwBlockContextV2,
    ancestry: BTreeMap<Hash64, usize>,
    carriers: Vec<Carrier>,
}
fn hash(value: &Value) -> Hash64 {
    value.as_str().expect("hash string").parse().expect("hash encoding")
}
fn sha(bytes: &[u8]) -> String {
    faster_hex::hex_string(&Sha256::digest(bytes))
}
fn public_bytes(path: &PathBuf, name: &str, manifest: &Value) -> Vec<u8> {
    let raw = std::fs::read(path.join(name)).unwrap_or_else(|e| panic!("fixture {name}: {e}"));
    assert_eq!(sha(&raw), manifest["files"][name].as_str().expect("pinned fixture file"));
    raw
}
fn load() -> Fixture {
    let dir = PathBuf::from(
        std::env::var_os("MISAKA_P2_OWNER_FIXTURE_DIR")
            .expect("explicit pinned public fixture directory is required; missing is not skip/pass"),
    );
    let raw = std::fs::read(dir.join("fixture-manifest.json")).expect("required pinned public fixture manifest");
    assert_eq!(sha(&raw), FIXTURE_PIN, "public fixture manifest changed");
    let manifest: Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(manifest["source"], SOURCE);
    assert_eq!(manifest["fourNodesEqual"], true);
    for name in ["genesis.borsh", "economics.json", "gc2.borsh"] {
        public_bytes(&dir, name, &manifest);
    }
    let network = manifest["network"].as_str().unwrap();
    let mut params =
        GenesisManifest::load_pinned(network, &dir.join("genesis.borsh"), manifest["files"]["genesis.borsh"].as_str().unwrap())
            .unwrap()
            .assemble(&dir.join("economics.json"))
            .unwrap();
    params
        .install_isolated_gc2_profile(
            gc2_isolated::load_pinned(&dir.join("gc2.borsh"), manifest["files"]["gc2.borsh"].as_str().unwrap()).unwrap(),
        )
        .unwrap();
    let capture: Value = serde_json::from_slice(&public_bytes(&dir, "capture.json", &manifest)).unwrap();
    let bytes = public_bytes(&dir, "state.borsh", &manifest);
    let carriage: PalwStateCarriageV2 = borsh::from_slice(&bytes).unwrap();
    assert_eq!(borsh::to_vec(&carriage).unwrap(), bytes, "canonical complete carriage");
    let daa = carriage.last_point.as_ref().unwrap().daa_score;
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!("native PALW required") };
    let armed = params.palw_uncertified_weightless.is_some_and(|a| a.is_active(daa));
    let state = carriage
        .into_state_v3(&bundle.state, Some(hash(&capture["carriage"]["stateRoot"])), armed, params.palw_canonical_work_daa())
        .unwrap();
    state.check_moe3_funding_policy(&params).unwrap();
    let parent = hash(&capture["parent"]["hash"]);
    assert_eq!(state.last_point().unwrap().block, parent);
    assert_eq!(palw_committed_state_root_v2(&state, &params), hash(&capture["header"]["palwStateRoot"]));
    let hashes: Vec<Hash64> = serde_json::from_slice(&public_bytes(&dir, "selected-ancestry.json", &manifest)).unwrap();
    assert_eq!(hashes.last().unwrap().to_string(), SOURCE);
    let ancestry: BTreeMap<_, _> = hashes.into_iter().enumerate().map(|(i, h)| (h, i)).collect();
    assert_eq!(ancestry.len(), 366, "exact bounded selected-parent witness");
    let point = PalwBlockContextV2 { block: SOURCE.parse().unwrap(), daa_score: 2782, blue_score: 5565, subsidy: 0 };
    let carriers: Vec<_> = capture["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            let transaction: Transaction = serde_json::from_value(entry["transaction"].clone()).unwrap();
            assert!(transaction.id_is_current(), "source transaction ID must match all bytes");
            assert_eq!(transaction.id(), hash(&entry["txid"]));
            let packet = PanelEnrollmentV2::decode(&transaction.payload).unwrap();
            let bond = packet.terms.bond.0;
            let held = capture["backing"]["outpoints"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["outpoint"].as_str() == Some(entry["bond"].as_str().unwrap()))
                .unwrap();
            assert_eq!(held["present"], true);
            let hex = held["scriptHex"].as_str().unwrap();
            let mut script = vec![0; hex.len() / 2];
            faster_hex::hex_decode(hex.as_bytes(), &mut script).unwrap();
            let held = UtxoEntry::new(
                held["amount"].as_u64().unwrap(),
                ScriptPublicKey::new(held["scriptVersion"].as_u64().unwrap().try_into().unwrap(), ScriptVec::from_slice(&script)),
                held["blockDaaScore"].as_u64().unwrap(),
                held["isCoinbase"].as_bool().unwrap(),
            );
            let fee_entries: Vec<UtxoEntry> = serde_json::from_value(entry["feeEntries"].clone()).unwrap();
            let populated = PopulatedTransaction::new(&transaction, fee_entries.clone());
            let fee = crate::palw_court_carrier_fee_v1::CarrierFeeBudgetV1::from_populated_v1(&populated).unwrap().actual_fee_v1();
            assert_eq!(fee, entry["feeSompi"].as_u64().unwrap());
            Carrier { transaction, fee_entries, index: entry["index"].as_u64().unwrap().try_into().unwrap(), bond, held, fee }
        })
        .collect();
    assert_eq!(carriers.len(), 3);
    assert_eq!(carriers.iter().map(|c| c.fee).sum::<u64>(), 1_529_661);
    Fixture { params, state, parent, point, ancestry, carriers }
}
impl Fixture {
    fn ancestor(&self, low: Hash64, high: Hash64) -> io::Result<bool> {
        // Missing evidence is WouldBlock, never a guessed ancestor relation.
        match (self.ancestry.get(&low), self.ancestry.get(&high)) {
            (Some(low), Some(high)) => Ok(low <= high),
            _ => Err(pending("captured selected ancestry does not cover this pair")),
        }
    }
    fn verify(
        &self,
        carrier: &Carrier,
        held: Option<UtxoEntry>,
        history_missing: bool,
        point: PalwBlockContextV2,
    ) -> io::Result<AcceptedPanelEnrollmentV2> {
        let populated = PopulatedTransaction::new(&carrier.transaction, carrier.fee_entries.clone());
        verify_panel_enrollment_v2(
            &self.params,
            &self.state,
            self.parent,
            &point,
            self.point.block,
            carrier.index,
            &populated,
            |outpoint| if *outpoint == carrier.bond { held.clone() } else { None },
            |low, high| {
                if history_missing {
                    Err(pending("selected history unavailable in regression fault injection"))
                } else {
                    self.ancestor(low, high)
                }
            },
        )
    }
    fn state_bytes(&self) -> Vec<u8> {
        borsh::to_vec(&PalwStateCarriageV2::from_state(&self.state)).unwrap()
    }
}
fn baseline(f: &Fixture) {
    let before = f.state_bytes();
    for carrier in &f.carriers {
        let refusal = f.verify(carrier, Some(carrier.held.clone()), false, f.point).unwrap_err();
        assert!(is_panel_funding_owner_rejection_v2(&refusal), "must reach typed custody rejection after full checks: {refusal:?}");
    }
    assert_eq!(f.state_bytes(), before, "failed admission must not write enrollment, reservation or liability state");
}
#[test]
fn p2_public_three_carriers_reach_typed_owner_refusal_without_state_change() {
    let f = load();
    baseline(&f);
    let route = f.state.kernel_route.as_ref().unwrap();
    for prefix in [ENROLLMENT, COUNT, POOL, MEMBER, HELD, DUE, DUE_AT, G14_CLAIM] {
        assert!(
            !route.aux.keys().any(|(table, key)| *table == TABLE && key.starts_with(prefix)),
            "captured generation starts with no P2 rows"
        );
    }
}
#[test]
fn p2_public_missing_history_is_retryable_and_not_owner_refusal() {
    let f = load();
    baseline(&f);
    let before = f.state_bytes();
    for carrier in &f.carriers {
        let refusal = f.verify(carrier, Some(carrier.held.clone()), true, f.point).unwrap_err();
        assert_eq!(refusal.kind(), io::ErrorKind::WouldBlock);
        assert!(!is_panel_funding_owner_rejection_v2(&refusal));
    }
    assert_eq!(f.state_bytes(), before);
}
#[test]
fn p2_public_spent_or_underfunded_backing_is_not_owner_refusal() {
    let f = load();
    baseline(&f);
    let before = f.state_bytes();
    for carrier in &f.carriers {
        let mut short = carrier.held.clone();
        short.amount = 0;
        for held in [None, Some(short)] {
            let refusal = f.verify(carrier, held, false, f.point).unwrap_err();
            assert_eq!(refusal.kind(), io::ErrorKind::InvalidData);
            assert!(!is_panel_funding_owner_rejection_v2(&refusal), "another funding error swallowed: {refusal:?}");
        }
    }
    assert_eq!(f.state_bytes(), before);
}
#[test]
fn p2_public_zero_fee_or_changed_consent_is_not_owner_refusal() {
    let mut f = load();
    baseline(&f);
    let before = f.state_bytes();
    for index in 0..f.carriers.len() {
        assert_eq!(f.carriers[index].fee_entries.len(), 1);
        let amount = f.carriers[index].fee_entries[0].amount;
        f.carriers[index].fee_entries[0].amount = f.carriers[index].transaction.outputs.iter().map(|o| o.value).sum();
        let refusal = f.verify(&f.carriers[index], Some(f.carriers[index].held.clone()), false, f.point).unwrap_err();
        assert!(!is_panel_funding_owner_rejection_v2(&refusal));
        assert!(refusal.to_string().contains("no transaction fee"), "{refusal:?}");
        f.carriers[index].fee_entries[0].amount = amount;
        let last = f.carriers[index].transaction.payload.len() - 1;
        f.carriers[index].transaction.payload[last] ^= 1;
        f.carriers[index].transaction.finalize();
        let refusal = f.verify(&f.carriers[index], Some(f.carriers[index].held.clone()), false, f.point).unwrap_err();
        assert!(!is_panel_funding_owner_rejection_v2(&refusal), "bad consent is not custody-only rejection");
        f.carriers[index].transaction.payload[last] ^= 1;
        f.carriers[index].transaction.finalize();
    }
    assert_eq!(f.state_bytes(), before);
}
#[test]
fn p2_public_signed_window_boundary_is_not_reclassified_as_owner_refusal() {
    let f = load();
    baseline(&f);
    let before = f.state_bytes();
    for carrier in &f.carriers {
        let packet = PanelEnrollmentV2::decode(&carrier.transaction.payload).unwrap();
        let point = PalwBlockContextV2 { daa_score: packet.terms.until_daa_exclusive, ..f.point };
        let refusal = f.verify(carrier, Some(carrier.held.clone()), false, point).unwrap_err();
        assert!(!is_panel_funding_owner_rejection_v2(&refusal));
        assert!(refusal.to_string().contains("signed interval"), "{refusal:?}");
    }
    assert_eq!(f.state_bytes(), before);
}
