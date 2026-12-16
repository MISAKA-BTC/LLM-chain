//! Offline T12-IBD-001 fixture. Link to the pinned node's existing rlibs.
//! The companion script checks the original audit files before decoding.
use kaspa_consensus_core::{
    palw_kernel_route_v1::PalwKernelRouteStateV1 as Route,
    palw_native_audit_proof_v32::{NATIVE_AUX_LABEL_V32, verify_native_aux_v32},
    palw_state_proof_v1::{PalwCollectionOpeningV1, PalwFactProofV1, PalwStateOpeningV1},
};
use kaspa_hashes::Hash64;
use std::{fs, io::Write};

type Rows = Vec<(u8, Vec<u8>, Vec<u8>)>;

fn main() {
    let [_, mode, commit]: [String; 3] = std::env::args().collect::<Vec<_>>().try_into().unwrap();
    assert_eq!(kaspa_utils::git::hash_str(), Some(commit.as_str()));
    let bytes = fs::read("input.dat").unwrap();
    assert_eq!(bytes.len(), 63_574);
    let (header, rows, ledger, aux): (Vec<u8>, Rows, [u8; 64], [u8; 64]) = borsh::from_slice(&bytes).unwrap();
    let (ledger, aux) = (Hash64::from_bytes(ledger), Hash64::from_bytes(aux));
    assert_eq!(rows.len(), 125);
    let route = Route::from_served_rows_v1(&header, rows.clone(), &ledger, &aux).unwrap();
    let canonical = borsh::to_vec(&route).unwrap();
    assert_eq!(canonical.len(), 63_446);
    let restored = match mode.as_str() {
        "save" => {
            let mut file = fs::File::create_new("snapshot.dat").unwrap();
            file.write_all(&canonical).unwrap();
            file.sync_all().unwrap();
            route
        }
        "resume" => {
            let disk = fs::read("snapshot.dat").unwrap();
            assert_eq!(disk, canonical);
            borsh::from_slice::<Route>(&disk).unwrap()
        }
        _ => panic!("expected save or resume"),
    };
    assert_eq!(borsh::to_vec(&restored.header).unwrap(), header);
    assert_eq!(restored.ledger_root(), ledger);
    assert_eq!(restored.aux_root(), aux);
    assert_eq!(borsh::to_vec(&restored).unwrap(), canonical);
    let opening = fs::read("child.dat").unwrap();
    assert_eq!(opening.len(), 128 + 8703);
    let root = |at| Hash64::from_bytes(opening[at..at + 64].try_into().unwrap());
    let proof = PalwFactProofV1 {
        state: PalwStateOpeningV1 { preimage: opening[128..].to_vec() },
        collection: PalwCollectionOpeningV1 {
            label: NATIVE_AUX_LABEL_V32.to_vec(),
            rows: rows.iter().map(|(t, k, v)| (borsh::to_vec(&(t, k)).unwrap(), v.clone())).collect(),
        },
    };
    let verified = verify_native_aux_v32(&proof, root(64)).unwrap();
    assert_eq!(verified.root(), aux);
    assert_eq!(verified.ledger_root(), ledger);
    assert!(verify_native_aux_v32(&proof, root(0)).is_err(), "parent header cannot authenticate its own resulting state");
    for (cap, expected) in [(4096, 14), (32768, 2), (262144, 1)] {
        let mut cursor = None;
        let mut out = Vec::new();
        for i in 1..=expected {
            let page = restored.rows_page_v1(cursor, cap);
            assert_eq!(page.total_rows as usize, rows.len());
            assert!(!page.rows.is_empty());
            out.extend(page.rows);
            cursor = page.next;
            assert_eq!(cursor.is_none(), i == expected);
        }
        assert_eq!(out, rows);
    }
    for case in ["duplicate", "missing", "changed"] {
        let mut altered = rows.clone();
        match case {
            "duplicate" => altered.push(rows[0].clone()),
            "missing" => {
                altered.pop();
            }
            _ => altered.last_mut().unwrap().2[0] ^= 1,
        }
        assert!(Route::from_served_rows_v1(&header, altered, &ledger, &aux).is_err(), "{case}");
    }
    println!("{mode} {commit} rows=125 pages=14,2,1 rejected=duplicate,missing,changed,wrong-header");
}
