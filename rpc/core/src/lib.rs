//! # RPC Core
//!
//! This crate provides foundational primitives used in Rusty Kaspa node RPC subsystem.
//! These include the main [`RpcApi`](api::rpc::RpcApi) trait, [`RpcApiOps`](crate::api::ops::RpcApiOps)
//! enum used in RPC method dispatching, and various data structures used in RPC method arguments.
//!
//! This crate acts as a foundation for [`kaspa_grpc_client`](https://docs.rs/kaspa_grpc_client) and
//! [`kaspa_wrpc_client`](https://docs.rs/kaspa_wrpc_client) crates, which provide gRPC and WebSocket
//! RPC client implementations. This crate is also used by WASM bindings to provide [WASM RpcClient
//! implementation](https://docs.rs/kaspa-wrpc-client/latest/kaspa_wrpc_client/wasm/struct.RpcClient.html)
//! (based on wRPC).
//!

// This attribute is required by BorshSerialize/Deserialize
#![recursion_limit = "256"]

pub mod api;
pub mod convert;
pub mod delivery_record;
pub mod error;
pub mod gc2_protection;
pub mod market_action;
pub mod market_capacity;
pub mod market_order;
pub mod market_position;
pub mod mempool_observation;
pub mod payment_locks;
pub mod positive_source;
pub mod court_payments;
pub mod pq_account;
pub mod service_income;
pub mod market_payout;
pub mod model;
pub mod model_display;
pub mod notify;
pub mod wasm;

pub mod prelude {
    //! Re-exports of the most commonly used types and traits in this crate.
    pub use super::api::notifications::*;
    pub use super::model::script_class::*;
    pub use super::model::*;
}

pub use api::notifications::*;
pub use api::retained::RetainedRpcReply;
pub use convert::utxo::*;
pub use error::*;
pub use model::script_class::*;
pub use model::*;
