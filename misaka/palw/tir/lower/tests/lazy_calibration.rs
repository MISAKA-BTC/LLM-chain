//! **L1: the float reference's calibration, row-streamed** (RFC-0002 Part II §II.9). A layer-major run holds one layer's weights; here the large
//! params are bound LAZILY — read from the checkpoint when an op asks, a stack of experts by the rows of the experts a router selected — so
//! the reference needs the largest single tensor (or one expert) resident, not a layer. The statistics are the resident run's, bit for bit; a
//! mixture's expert stack is never read whole; the cache bounds what stays resident between asks.

#![allow(warnings)]
use misaka_palw_tir_lower::error::Result;
use misaka_palw_tir_lower::fidelity;
use misaka_palw_tir_lower::float_ref::stream::{Streamed, run_layer_major};
use misaka_palw_tir_lower::lower::LowerOpts;
use misaka_palw_tir_lower::weights::{Tensor, TensorMeta, TensorSource};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

fn fixture(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(rel)
}

/// A checkpoint that counts what it is asked for.
struct Probe {
    inner: Box<dyn TensorSource + Sync>,
    /// The largest tensor read whole, in elements, and the names of the ones read whole.
    max_whole: AtomicUsize,
    shape_queries: AtomicUsize,
    whole: std::sync::Mutex<Vec<String>>,
    /// All row reads, and the largest expert read in elements (dense heads can be larger than the stack).
    row_reads: AtomicUsize,
    max_expert_rows: AtomicUsize,
}

impl Probe {
    fn new(inner: Box<dyn TensorSource + Sync>) -> Self {
        Self {
            inner,
            max_whole: Default::default(),
            shape_queries: Default::default(),
            whole: Default::default(),
            row_reads: Default::default(),
            max_expert_rows: Default::default(),
        }
    }
}

#[test]
fn each_row_read_checks_its_bounds_without_rescanning_all_expert_headers() {
    use misaka_palw_tir_lower::float_ref::stream::RowSource;
    let (model, source) = fidelity::open_model(&fixture("hf/qwen4_moe512"), &LowerOpts::default()).unwrap();
    let probe = Probe::new(source);
    let loader = Streamed::new(&model.hl, &model.binding, &probe);
    let param = model.hl.params.iter().position(|d| d.shape.len() == 3 && d.shape[0] == 512).unwrap() as u32;
    let (rows, cols) = loader.row_space(param, Some(0)).unwrap().unwrap();
    let cold = probe.shape_queries.load(Relaxed);
    assert!(cold >= 512);
    for row in [0, rows / 2, rows - 1] {
        assert_eq!(loader.rows(param, Some(0), row..row + 1).unwrap().shape, [1, cols]);
    }
    assert!(loader.rows(param, Some(0), rows..rows + 1).is_err());
    let warm = probe.shape_queries.load(Relaxed) - cold;
    assert!(warm < 512, "three reads rescanned the expert pool ({warm} header queries)");
}

fn expert_weight(name: &str) -> bool {
    name.contains(".experts.") || name.contains(".block_sparse_moe.input_linear.") || name.contains(".block_sparse_moe.output_linear.")
}

impl TensorSource for Probe {
    fn shape(&self, name: &str) -> Option<Vec<usize>> {
        self.shape_queries.fetch_add(1, Relaxed);
        self.inner.shape(name)
    }
    fn load(&self, name: &str) -> Result<Tensor> {
        let t = self.inner.load(name)?;
        self.max_whole.fetch_max(t.numel(), Relaxed);
        self.whole.lock().unwrap().push(name.to_string());
        Ok(t)
    }
    fn names(&self) -> Vec<String> {
        self.inner.names()
    }
    fn metadata(&self, name: &str) -> Option<TensorMeta> {
        self.inner.metadata(name)
    }
    fn read_slice(&self, name: &str, range: Range<u64>) -> Result<Vec<u8>> {
        self.inner.read_slice(name, range)
    }
    fn load_rows(&self, name: &str, rows: Range<usize>) -> Result<Tensor> {
        let t = self.inner.load_rows(name, rows)?;
        self.row_reads.fetch_add(1, Relaxed);
        if expert_weight(name) {
            self.max_expert_rows.fetch_max(t.numel(), Relaxed);
        }
        Ok(t)
    }
    fn serves_row_ranges(&self) -> bool {
        self.inner.serves_row_ranges()
    }
}

fn run(name: &str) -> (usize, usize, usize, usize, usize, Vec<String>) {
    let dir = fixture(name);
    let (prep, source) = fidelity::open_model(&dir, &LowerOpts::default()).unwrap_or_else(|e| panic!("{name}: {e}"));
    assert!(source.serves_row_ranges(), "{name}: a safetensors checkpoint serves row ranges");
    let seqs = fidelity::random_sequences(prep.hl.vocab, 2, 9, 5);
    // The resident run: every param of an occurrence loaded whole.
    let resident = Streamed::new(&prep.hl, &prep.binding, source.as_ref());
    let want = run_layer_major(&prep.hl, &resident, &seqs, true, false, &|_, _| {}).unwrap_or_else(|e| panic!("{name}: {e}")).stats;
    assert!(!want.is_empty(), "{name}: calibration measured something");
    // The lazy run: every param of one element or more lazy, nothing kept between asks.
    let probe = Probe::new(source);
    let lazy = Streamed::new(&prep.hl, &prep.binding, &probe).with_lazy(1, 0);
    let got = run_layer_major(&prep.hl, &lazy, &seqs, true, false, &|_, _| {}).unwrap_or_else(|e| panic!("{name} (lazy): {e}")).stats;
    assert_eq!(got, want, "{name}: the statistics are the resident run's");
    if name == "hf/llama" {
        let whole = probe.whole.lock().unwrap();
        assert!(!whole.iter().any(|n| n == "lm_head.weight" || n.ends_with("q_proj.weight")), "uncached projections use row ranges");
    }
    // And with a cache that holds everything: the same again.
    let cached = Streamed::new(&prep.hl, &prep.binding, &probe).with_lazy(1, 1 << 30);
    let got =
        run_layer_major(&prep.hl, &cached, &seqs, true, false, &|_, _| {}).unwrap_or_else(|e| panic!("{name} (cached): {e}")).stats;
    assert_eq!(got, want, "{name}: and the cached run's");
    // The largest param the program has, in elements.
    let largest = prep.hl.params.iter().map(|d| d.shape.iter().product::<usize>()).max().unwrap_or(0);
    (
        largest,
        probe.max_whole.load(Relaxed),
        probe.row_reads.load(Relaxed),
        probe.max_expert_rows.load(Relaxed),
        prep.hl.params.iter().filter(|d| d.shape.len() == 3).map(|d| d.shape.iter().product::<usize>()).max().unwrap_or(0),
        probe.whole.lock().unwrap().clone(),
    )
}

#[test]
fn a_dense_decoders_calibration_is_the_same_with_every_param_lazy() {
    let (largest, max_whole, reads, _, _, whole) = run("hf/llama");
    assert!(reads > 0 && !whole.iter().any(|n| n.ends_with("embed_tokens.weight")), "untied token embeddings only need rows");
    assert!(max_whole <= largest, "no tensor was read whole beyond the program's largest param ({max_whole} > {largest})");
}

#[test]
fn a_mixtures_expert_stack_is_read_by_the_experts_a_router_selected_and_never_whole() {
    for name in ["hf/qwen3_moe", "hf/mixtral", "hf/granitemoe"] {
        let (_largest, _max_whole, row_reads, max_rows, stack, whole) = run(name);
        assert!(stack > 0, "{name}: the program has a stack of experts");
        assert!(row_reads > 0, "{name}: experts were read by row range");
        assert!(
            max_rows > 0 && max_rows < stack,
            "{name}: one read of rows ({max_rows} elements) is a fraction of the stack ({stack})"
        );
        let experts_whole: Vec<&String> = whole.iter().filter(|n| expert_weight(n)).collect();
        assert!(experts_whole.is_empty(), "{name}: an expert tensor was read whole: {experts_whole:?}");
    }
}

#[test]
fn learned_position_table_is_calibrated_by_row() {
    let (_, _, reads, _, _, whole) = run("hf/gpt2");
    assert!(reads > 0 && !whole.iter().any(|n| n.ends_with("wpe.weight")));
}

#[test]
fn concurrent_reads_charge_a_cached_tensor_once() {
    use misaka_palw_tir_lower::float_ref::{LazyParam, ParamStore};
    use std::sync::{Arc, Barrier};

    struct ConcurrentWeight(Barrier);
    impl LazyParam for ConcurrentWeight {
        fn shape(&self) -> &[usize] {
            &[2, 2]
        }
        fn load(&self) -> Result<Tensor> {
            self.0.wait();
            Ok(Tensor::new(vec![2, 2], vec![1.; 4]))
        }
        fn rows(&self, _: Range<usize>) -> Result<Tensor> {
            unreachable!()
        }
    }

    let mut store = ParamStore::default();
    store.set_lazy_cache_bytes(32);
    store.insert_lazy(0, None, Arc::new(ConcurrentWeight(Barrier::new(2))));
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| assert_eq!(store.view(0, None).unwrap().data, [1.; 4]));
        }
    });
    assert_eq!(store.resident_bytes(), 16);
}

#[test]
fn streamed_embeddings_check_all_axes_even_when_flattened_rows_and_columns_match() {
    use misaka_palw_tir_lower::float_ref::stream::{OccParams, RowSource};
    let (mut model, source) = fidelity::open_model(&fixture("hf/llama"), &LowerOpts::default()).unwrap();
    let embedding = model.hl.block_params(model.hl.pre).into_iter().find(|p| model.hl.params[*p as usize].shape.len() == 2).unwrap();
    let shape = &mut model.hl.params[embedding as usize].shape;
    shape.insert(0, 1);
    let loader = Streamed::new(&model.hl, &model.binding, source.as_ref()).with_lazy(1, 0);
    assert!(loader.row_space(embedding, None).unwrap_err().to_string().contains("graph needs"));
    assert!(loader.rows(embedding, None, 0..1).unwrap_err().to_string().contains("graph needs"));
    assert!(loader.load(model.hl.pre, None).err().unwrap().to_string().contains("graph needs"));
}
