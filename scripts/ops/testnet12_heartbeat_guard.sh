#!/bin/sh
# Compile the actual two submission methods with synchronous stand-ins for
# the transaction refresh and downstream queues. No network, node or keys.
set -eu
cd "$(dirname "$0")/../.."
work=$(mktemp -d)
trap 'rm -f "$work/guard.rs" "$work/guard"; rmdir "$work"' EXIT
cat > "$work/guard.rs" <<'RS'
#![allow(dead_code, unused_variables)]
use std::{
    future::{Ready, ready},
    sync::atomic::{AtomicU64, Ordering::SeqCst},
    task::*,
};
static PARENT: AtomicU64 = AtomicU64::new(1);
static CALLS: AtomicU64 = AtomicU64::new(0);
#[derive(Clone)]
struct Block {
    transactions: Vec<u8>,
    change: bool,
}
impl Block {
    fn hash(&self) -> u8 {
        1
    }
    fn with_current_tx_ids(mut self) -> Result<(Self, u64), ()> {
        if self.change {
            PARENT.store(2, SeqCst)
        }
        self.transactions[0] = 9;
        Ok((self, 1))
    }
}
#[derive(Debug)]
enum RuleError {
    NoTransactions,
    LocalNativeCapacityUnavailable(()),
}
type ProtocolError = RuleError;
struct ConsensusProxy;
struct BlockValidationFutures {
    block_task: Ready<Result<(), RuleError>>,
    virtual_state_task: (),
}
impl ConsensusProxy {
    fn validate_and_insert_block(&self, b: Block) -> BlockValidationFutures {
        assert_eq!(b.transactions, [9]);
        CALLS.fetch_add(1, SeqCst);
        BlockValidationFutures { block_task: ready(Ok(())), virtual_state_task: () }
    }
}
mod evm_payload_delivery {
    pub fn evm_payload_delivery_fault(_: &super::Block) -> Option<super::RuleError> {
        None
    }
}
mod heartbeat_trace {
    use super::*;
    pub struct Trace;
    impl Trace {
        pub fn begin(_: &ConsensusProxy, _: &Block) -> Option<Self> {
            None
        }
        pub fn finish(self, _: &str, _: bool, _: &ConsensusProxy) {}
    }
}
macro_rules! warn {
    ($($t:tt)*) => {
        ()
    };
}
macro_rules! make_message {
    ($($t:tt)*) => {
        ()
    };
}
struct Hub;
impl Hub {
    async fn broadcast(&self, _: (), _: Option<()>) {
        CALLS.fetch_add(10, SeqCst);
    }
}
enum BlockLogEvent {
    Submit(u8),
}
struct Flow {
    hub: Hub,
}
impl Flow {
    async fn palw_lane_relay_admits(&self, _: &ConsensusProxy, _: &Block) -> bool {
        true
    }
    async fn on_new_block(&self, _: &ConsensusProxy, _: (), _: Block, _: ()) -> Result<(), RuleError> {
        CALLS.fetch_add(100, SeqCst);
        Ok(())
    }
    fn log_block_event(&self, _: BlockLogEvent) {
        CALLS.fetch_add(1000, SeqCst);
    }
RS
sed -n '/^    pub async fn submit_rpc_block(/,/^    pub fn log_block_event(/{ /^    pub fn log_block_event(/!p; }' \
    protocol/flows/src/flow_context.rs >> "$work/guard.rs"
cat >> "$work/guard.rs" <<'RS'
}
fn run<F: Future>(f: F) -> F::Output {
    let Poll::Ready(v) = std::pin::pin!(f).poll(&mut Context::from_waker(Waker::noop())) else { panic!() };
    v
}
fn main() {
    let f = Flow { hub: Hub };
    for change in [true, false] {
        PARENT.store(1, SeqCst);
        let result = run(f.submit_rpc_block_if_current(&ConsensusProxy, Block { transactions: vec![1], change }, |b| {
            assert_eq!(b.transactions, [9]);
            PARENT.load(SeqCst) == 1
        }))
        .unwrap();
        assert_eq!(result, !change);
        assert_eq!(CALLS.swap(0, SeqCst), if change { 0 } else { 1111 });
    }
    run(f.submit_rpc_block(&ConsensusProxy, Block { transactions: vec![1], change: true })).unwrap();
    assert_eq!(CALLS.load(SeqCst), 1111);
    println!("guard cases passed: stale, live, generic RPC")
}
RS
rustc --edition=2024 "$work/guard.rs" -o "$work/guard"
"$work/guard"
