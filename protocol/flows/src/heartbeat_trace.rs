//! Opt-in local timing for heartbeat siblings. Never compare clocks across processes.
use kaspa_consensus_core::{BlockHash, block::Block, pow_layer0::POW_ALGO_ID_HEARTBEAT_V1};
use kaspa_consensusmanager::ConsensusProxy;
use std::{sync::LazyLock, time::Instant};

static ENABLED: LazyLock<bool> = LazyLock::new(|| std::env::var("MISAKA_HEARTBEAT_TRACE").as_deref() == Ok("1"));
static START: LazyLock<Instant> = LazyLock::new(Instant::now);

struct Sample {
    before: u128,
    sink: BlockHash,
    after: u128,
}

impl Sample {
    fn read(session: &ConsensusProxy) -> Self {
        let before = START.elapsed().as_nanos();
        let sink = session.with_consensus_api_v1(|api| api.get_sink());
        Self { before, sink, after: START.elapsed().as_nanos() }
    }
}

pub(crate) struct Trace {
    hash: BlockHash,
    entry: Sample,
}

impl Trace {
    pub(crate) fn begin(session: &ConsensusProxy, block: &Block) -> Option<Self> {
        if block.header.pow_algo_id != POW_ALGO_ID_HEARTBEAT_V1 || !*ENABLED {
            return None;
        }
        Some(Self { hash: block.hash(), entry: Sample::read(session) })
    }

    // Only log validated blocks. A completed broadcast call does not prove delivery.
    pub(crate) fn finish(self, route: &'static str, announced: bool, session: &ConsensusProxy) {
        let end = Sample::read(session);
        kaspa_core::info!(
            "HB_LOCAL_V1 block={} route={} entry_ns={}:{} entry_sink={} post_relay_ns={}:{} post_relay_sink={} announced={}",
            self.hash,
            route,
            self.entry.before,
            self.entry.after,
            self.entry.sink,
            end.before,
            end.after,
            end.sink,
            announced
        );
    }
}

// Sample only successful virtual futures. An observed sink may already have
// advanced further, so this is not a timestamp of the transition itself.
pub(crate) fn virtual_complete(session: &ConsensusProxy, block: &Block) {
    if let Some(trace) = Trace::begin(session, block) {
        kaspa_core::info!(
            "HB_VIRTUAL_V1 block={} observed_ns={}:{} sink={}",
            trace.hash,
            trace.entry.before,
            trace.entry.after,
            trace.entry.sink
        );
    }
}
