//! Reproducible single-host component comparison. Never uses a user's
//! account, node, network or database. Run each arm in a fresh process.
use super::*;
use kaspa_hashes::blake2b_512_keyed as digest;
use libcrux_ml_dsa::ml_dsa_87 as ml;
use misaka_pq_auth::market_cache::{Verification, verify_input};
use rocksdb::{DB, Options, WriteBatch, WriteOptions};
use std::{
    sync::{
        Arc, Barrier,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
const ROUNDS: u64 = 120;
const DOMAIN: &[u8] = b"kaspa-pq-v2/tx/mldsa87";
const RULES: Rules = Rules { lot_atoms: 1, max_tick: 512, max_orders: 64, max_lots: 4096 };
const POOL: MarketAmounts = MarketAmounts {
    real_cash: 2_000_000,
    virtual_cash: 22_000_000,
    seed_floor: 20_000,
    inventory: 1000,
    holders: 5000,
    issued: 6000,
    retired: 0,
};
fn orders(round: u64) -> Vec<(Hash64, Hash64, Limit, bool)> {
    reference::history(round, if round % 2 == 0 { 1 } else { 4 })
}
fn messages(round: u64) -> Vec<Hash64> {
    let list = orders(round);
    let mut out = vec![];
    for cancel in [false, true] {
        for &(m, id, o, remove) in &list {
            if !cancel || remove {
                out.push(digest(b"LLMarket/component/test/v1", &borsh::to_vec(&(round, m, id, o, cancel)).unwrap()));
            }
        }
    }
    out
}
fn path() -> std::path::PathBuf {
    std::env::var_os("MARKET_TEST_SIGNATURES").expect("isolated fixture path").into()
}
#[test]
#[ignore = "precompute deterministic test signatures outside the timed workload"]
fn prepare_market_load() {
    use std::io::Write;
    let mut file = std::io::BufWriter::new(std::fs::File::create_new(path()).unwrap());
    let pair = ml::generate_key_pair([117; 32]);
    for r in 0..ROUNDS {
        for m in messages(r) {
            let s = ml::sign(&pair.signing_key, m.as_byte_slice(), DOMAIN, [43; 32]).unwrap();
            file.write_all(s.as_slice()).unwrap();
        }
        if r % 20 == 19 {
            eprintln!("signed {} rounds", r + 1)
        }
    }
    file.flush().unwrap();
}
fn quantile(data: &mut [u128], p: usize) -> u128 {
    data.sort_unstable();
    data[(data.len() * p).div_ceil(100) - 1]
}
fn timings(mut v: Vec<u128>) -> serde_json::Value {
    if v.is_empty() {
        return serde_json::Value::Null;
    }
    serde_json::json!([quantile(&mut v, 95) as u64, quantile(&mut v, 99) as u64])
}
#[test]
#[ignore = "isolated market load with PALW decode; run one arm per process"]
fn compare_market_load() {
    let arm = std::env::var("MARKET_ARM").unwrap();
    assert!(matches!(arm.as_str(), "solo" | "reference" | "fast"));
    let solo = arm == "solo";
    let fast = arm == "fast";
    let data = std::fs::read(path()).unwrap();
    let mut signatures = data.chunks_exact(4627);
    assert!(signatures.remainder().is_empty());
    let pair = ml::generate_key_pair([117; 32]);
    let dir = tempfile::tempdir().unwrap();
    let mut options = Options::default();
    options.create_if_missing(true);
    options.set_max_background_jobs(1);
    let mut durable = WriteOptions::default();
    durable.set_sync(true);
    let db = DB::open(&options, dir.path()).unwrap();
    let mut admits = Vec::new();
    let mut cancels = Vec::new();
    let mut settle = Vec::new();
    let mut writes = Vec::new();
    let mut bytes = 0;
    let mut max_bytes = 0;
    let mut verified = 0;
    let mut hits = 0;
    let mut fingerprint = Hash64::default();
    let ready = Arc::new(Barrier::new(2));
    let stop = Arc::new(AtomicBool::new(false));
    let worker = std::thread::spawn({
        let ready = ready.clone();
        let stop = stop.clone();
        move || {
            let values: Vec<i32> = (0..1024).map(|v| (v * 3) % 211).collect();
            let mut tokens = 0;
            let mut late = 0;
            ready.wait();
            let began = Instant::now();
            while !stop.load(Ordering::Acquire) {
                let t = Instant::now();
                std::hint::black_box(crate::palw_decode_select_v2::decode_token_select_v2(&values, &[37; 32], tokens, 1 << 24));
                tokens += 1;
                if t.elapsed() > Duration::from_millis(250) {
                    late += 1
                }
            }
            (tokens, late, began.elapsed().as_secs_f64())
        }
    });
    ready.wait();
    if solo {
        std::thread::sleep(Duration::from_secs(8))
    } else {
        for round in 0..ROUNDS {
            let network = Hash64::from_u64_word(1220);
            let list = orders(round);
            let mut msgs = messages(round).into_iter();
            let mut books = BTreeMap::new();
            let mut verify = || {
                let m = msgs.next().unwrap();
                let sig = signatures.next().unwrap();
                for _ in 0..2 {
                    if fast {
                        match verify_input(network, pair.verification_key.as_slice(), m, sig) {
                            Verification::Verified => verified += 1,
                            Verification::Reused => hits += 1,
                            Verification::Invalid => panic!("invalid fixture"),
                        }
                    } else {
                        assert!(misaka_pq_auth::verify(
                            misaka_pq_auth::SignaturePolicy::MlDsa87,
                            pair.verification_key.as_slice(),
                            sig,
                            m.as_byte_slice(),
                            DOMAIN
                        ));
                        verified += 1;
                    }
                }
            };
            for &(m, id, o, _) in &list {
                let t = Instant::now();
                verify();
                books.entry(m).or_insert_with(|| Book::open(m, 0, RULES).unwrap()).admit(1, id, o, Creator::Registered).unwrap();
                admits.push(t.elapsed().as_nanos());
            }
            assert_eq!(books.values().map(|b| b.orders.len()).sum::<usize>(), 64);
            let mut overflow = books.values().next().unwrap().clone();
            if books.len() == 1 {
                assert!(overflow.admit(1, Hash64::from_u64_word(1_000_000), list[0].2, Creator::Registered).is_err());
            }
            for &(m, id, o, cancel) in &list {
                if cancel {
                    let t = Instant::now();
                    verify();
                    books.get_mut(&m).unwrap().cancel(PERIOD_MS - 1, id, o.owner).unwrap();
                    cancels.push(t.elapsed().as_nanos());
                }
            }
            assert!(msgs.next().is_none());
            let t = Instant::now();
            let mut batch = WriteBatch::default();
            let mut closed = 0;
            for (m, b) in books {
                let c = if fast {
                    b.clear(PERIOD_MS, POOL, Creator::Registered, |_| true)
                } else {
                    b.reference(PERIOD_MS, POOL, Creator::Registered, |_, _| true)
                }
                .unwrap();
                closed += c.fills.len();
                let raw = borsh::to_vec(&(
                    (round, m, c.tick, c.price, c.matched, c.pool_lots),
                    (c.fills, c.proceeds, c.burn, c.creator, c.after),
                ))
                .unwrap();
                fingerprint = digest(b"LLMarket/output/v1", &[&fingerprint.as_byte_slice()[..], raw.as_slice()].concat());
                batch.put(borsh::to_vec(&(round, m)).unwrap(), raw);
            }
            assert_eq!(closed, list.iter().filter(|r| !r.3).count());
            batch.put(b"frontier", fingerprint.as_byte_slice());
            bytes += batch.size_in_bytes();
            max_bytes = max_bytes.max(batch.size_in_bytes());
            settle.push(t.elapsed().as_nanos());
            let t = Instant::now();
            db.write_opt(batch, &durable).unwrap();
            writes.push(t.elapsed().as_nanos());
        }
        assert!(signatures.next().is_none());
        assert_eq!(db.get(b"frontier").unwrap().unwrap(), fingerprint.as_byte_slice());
    }
    stop.store(true, Ordering::Release);
    let (tokens, late, seconds) = worker.join().unwrap();
    let result = serde_json::json!({"arm":arm,"seconds":seconds,"tokens":tokens,"tokens_s":f64::from(tokens)/seconds,"late":late,"backlog":0,
 "admit_ns":timings(admits),"cancel_ns":timings(cancels),"close_ns":timings(settle),"db_ns":timings(writes),
 "total_bytes":bytes,"max_bytes":max_bytes,"verified":verified,"hits":hits,"output":fingerprint});
    println!("MARKET_RESULT {result}");
}
