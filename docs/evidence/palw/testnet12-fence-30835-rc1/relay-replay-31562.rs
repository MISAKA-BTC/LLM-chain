use kaspa_consensus::model::stores::palw_state_v2::DbPalwStateV2Store;
use kaspa_consensus_core::{
    Hash64, config::params::palw_t12_shipped_params, palw_mode_v2::PalwConsensusMode,
};
use kaspa_database::prelude::{CachePolicy, ConnBuilder, DB};
use std::{
    io::{BufReader, Read},
    path::PathBuf,
    sync::Arc,
    time::Instant,
};
fn num(r: &mut impl Read) -> u64 {
    let mut a = [0; 8];
    r.read_exact(&mut a).unwrap();
    u64::from_le_bytes(a)
}
fn bytes(r: &mut impl Read) -> Vec<u8> {
    let n = num(r);
    assert!(n <= 23728839);
    let mut v = vec![0; n as usize];
    r.read_exact(&mut v).unwrap();
    v
}
fn main() {
    let args = std::env::args().collect::<Vec<_>>();
    let p = palw_t12_shipped_params()
        .override_params(serde_json::from_slice(&std::fs::read(&args[1]).unwrap()).unwrap())
        .unwrap();
    assert_eq!(
        p.consensus_params_id().to_string(),
        "448983ffa0f2894f09516b529a3734fdaeea071d888859185d5a0ef7d146623d"
    );
    assert_eq!(
        p.consensus_schedule_id().to_string(),
        "771fa22b4d09b7c2d1de5065a973bf7c68645aaa81a38d879cbb9f4eeb551669"
    );
    let PalwConsensusMode::ConsensusV2(bundle) = &p.palw_consensus_mode else {
        panic!()
    };
    let params = &bundle.state;
    let path = PathBuf::from(&args[2]);
    std::fs::create_dir(&path).unwrap();
    let open = || {
        ConnBuilder::default()
            .with_db_path(path.clone())
            .with_files_limit(64)
            .with_parallelism(2usize)
            .build()
            .unwrap()
    };
    let make = |db: Arc<DB>| {
        DbPalwStateV2Store::new(db, CachePolicy::Empty)
            .with_uncertified_weightless(p.palw_uncertified_weightless)
            .with_canonical_work_daa(p.palw_canonical_work_daa())
            .with_native39_frontier_context_v1(&p)
    };
    let db = open();
    let mut store = make(db.clone());
    store.reindex_if_stale().unwrap();
    let mut r = BufReader::new(std::io::stdin().lock());
    let tip = bytes(&mut r);
    assert_eq!(tip.len(), 672041);
    db.put([223], tip).unwrap();
    let (head, mut state) = store.load_tip_retained_v1(params).unwrap().unwrap();
    eprintln!("loaded {head}");
    let start = Instant::now();
    for idx in (47737..=114321).rev() {
        assert_eq!(num(&mut r), idx);
        let mut h = [0u8; 64];
        r.read_exact(&mut h).unwrap();
        let block = Hash64::from_bytes(h);
        let raw = bytes(&mut r);
        assert_eq!(raw[80..144], h);
        assert_eq!(state.last_point().unwrap().block, block, "point {idx}");
        let mut key = vec![216];
        key.extend_from_slice(&h);
        db.put(key, raw).unwrap();
        let (root, delta) = store.delta_of_retained_v1(block).unwrap();
        assert_eq!(state.state_root(), root, "root {idx}");
        if idx % 1000 == 0 || idx == 114321 || idx == 47737 {
            eprintln!(
                "index {idx} daa {} time {:?}",
                delta.point.daa_score,
                start.elapsed()
            );
        }
        if idx == 47737 {
            assert_eq!(
                block.to_string(),
                "5bb93c1c2ddfaa7cbdfff85450f584188cf62c3919e3c71a08785403aff042ee9344ff33ca54faeda67aafb0761d17c20ecf3f55f571fe4f7d061f324e40bfe6"
            );
            assert_eq!(r.read(&mut [0]).unwrap(), 0);
            let mut batch = rocksdb::WriteBatch::default();
            let ticket = store
                .set_pruning_snapshot_batch_tracked_v1(&mut batch, block, &state)
                .unwrap();
            db.write(batch).unwrap();
            drop(ticket);
            drop(state);
            drop(store);
            drop(db);
            let cold = make(open());
            let (b, s) = cold
                .load_pruning_snapshot_retained_v1(params)
                .unwrap()
                .unwrap();
            assert_eq!((b, s.state_root()), (block, root));
            drop(s);
            let served = cold
                .load_pruning_snapshot_carriage_cached(params, block)
                .unwrap()
                .unwrap();
            assert_eq!(served.last_point.as_ref().unwrap().block, block);
            println!("verified 66584 reverse steps target {block} root {root}");
            return;
        }
        if idx == 53482 || delta.entries.len() > 5000 {
            use kaspa_consensus_core::palw_native_resource_v1::{
                NativeHeapV1, native_delta_replay_requests_v1,
            };
            let mut groups = std::collections::BTreeMap::new();
            for row in &delta.entries {
                let d = format!("{:?}", std::mem::discriminant(row));
                *groups.entry(d).or_insert(0usize) += 1;
            }
            eprintln!(
                "delta index={idx} entries={} heap={:?} state={:?} members={:?} request={:?} kinds={groups:?}",
                delta.entries.len(),
                delta.native_heap_v1("delta"),
                state.native_heap_v1("state"),
                delta.entries.native_members_v1(),
                native_delta_replay_requests_v1(&state, &delta)
            );
        }
        state = state
            .try_delta_v1(&delta, params, true)
            .unwrap_or_else(|e| panic!("index {idx}: {e:?}"));
    }
}
