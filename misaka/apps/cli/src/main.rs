//! `misaka` — the unified MISAKA operator CLI.
//!
//! One user-facing front-end over the functionality that today is scattered
//! across `kaspa-pq-cli`, the interactive wallet REPL, `kaspa-pq-validator`,
//! and the `evm_tx_gen` dev example. This is the **Tier A (observability)**
//! slice: read-only commands that wrap the EXISTING node wRPC + EVM JSON-RPC —
//! no new RPCs, no private keys, no transaction construction. They cover the
//! day-to-day "is my node healthy / where is my EVM tx" questions that
//! previously required hand-running raw RPC calls.
//!
//!   misaka node doctor                  # node health, ports, sync, versions
//!   misaka evm balance   --address 0x…
//!   misaka evm nonce     --address 0x…
//!   misaka evm estimate-gas --from 0x… --to 0x… [--value <sompi>] [--data 0x…]
//!   misaka evm tx status --hash 0x…     # one-shot misaka_getEvmTxStatus
//!   misaka evm tx wait   --hash 0x…     # poll until accepted / timeout
//!
//! Every command honors `--output human|json`. Exit codes are stable (see
//! `exit`) so systemd / shell / monitors can branch on them.

mod ask;
mod bond;
mod bootstrap;
mod config;
mod eth;
mod evm_deposit;
mod forward;
#[cfg(test)]
mod key_roles;
mod keys;
/// `palw claim` — what became of a free-prompt claim: its phase on the chain, and the next step.
mod model_preflight;
mod node;
mod ollama;
/// ADR-0122: `mining`, `doctor`, `work` — the operator surface over the components.
mod operator;
mod pack_gate;
#[cfg(unix)]
mod paid_submission;
#[cfg(unix)]
mod schedule_control;
#[cfg(all(unix, feature = "paid-devnet"))]
mod market_lock;
#[cfg(unix)]
mod market_payout;
mod palw_activation_pool;
mod palw_batch;
mod palw_capacity_shadow;
mod palw_claim;
mod palw_court;
#[cfg(unix)]
mod court_archive;
mod palw_da;
mod palw_derived;
/// ADR-0127 Decision 3: `palw settlement` — settled, and how deep in settled PALW anchors.
mod palw_economics;
/// ADR-0108: `palw extension inspect|verify|preflight|submit|receipt-verify`.
mod palw_extension;
mod palw_fp;
mod palw_gen;
mod palw_job;
/// ADR-0088 Decision 12: `palw line-… / version-… / proposal-… / evaluate` — the model registry.
mod palw_line;
/// RFC-0008 PAV3 (2026-10-15 round 3): `palw material-session draft|sign|seal` — a prospective native session enrollment.
mod palw_material_session;
mod palw_model;
mod palw_position;
mod palw_model_ops;
mod public_gc2;
mod gc2_capacity;
mod palw_panel;
mod palw_panel_da;
/// RFC-0010: `palw panel-v3` — the permissionless Panel's observation of a claim (op 220).
mod palw_panel_v3;
mod palw_registry;
mod palw_service;
mod palw_settlement;
mod palw_shard_court;
mod palw_status;
mod positive_source;
mod natural_target;
#[cfg(unix)]
mod canonical_meter_quote;
mod minimal_review_job;
mod minimal_services;
mod palw_tokenizer_registration;
mod palw_user;
mod palw_verify_context;
/// ADR-0152 P2-11: `palw vesting` — where a vested reward stands (op 199).
mod palw_vesting;
#[cfg(feature = "prea")]
mod prea;
/// ADR-0079 Decision 13: `node security-report` — the host posture, printed from live state.
mod security;
mod setup;
mod validator_reader;
mod wallet;
mod wallet_auth;

use clap::{Args, Parser, Subcommand, ValueEnum};
use kaspa_hashes::Hash64;

/// Stable process exit codes (shared with the wider `misaka` CLI design).
pub mod exit {
    pub const SUCCESS: i32 = 0;
    pub const GENERIC: i32 = 1;
    // 2 is reserved for clap argument errors.
    pub const NETWORK_MISMATCH: i32 = 3;
    pub const CONNECTION: i32 = 4;
    pub const NODE_NOT_SYNCED: i32 = 5;
    pub const TX_REJECTED: i32 = 6;
    pub const TIMEOUT_PENDING: i32 = 7;
    pub const WALLET_LOCKED: i32 = 8;
    pub const UNSAFE_REFUSED: i32 = 10;
    /// `node liveness`: the node did not answer its RPC within the timeout — a wedged runtime.
    pub const LIVENESS_WEDGED: i32 = 11;
    /// `node liveness`: the node answers but its chain has not moved within the stall window.
    pub const LIVENESS_STALLED: i32 = 12;
    /// `node security-report` (ADR-0079 Decision 13): a PUBLIC entrance on a host whose
    /// confinement backend is `none`, or a process that parses public input while holding key
    /// material. Decision 10's refusals, observed after the fact rather than at startup.
    pub const SECURITY_EXPOSED: i32 = 13;
    /// `node security-report`: no platform confinement backend is in force, but nothing public is
    /// exposed behind it. The environment discipline is the whole of the posture.
    pub const SECURITY_DEGRADED: i32 = 14;
    /// `palw extension` (ADR-0108 §4): the manifest is wrong about itself — an id that does not
    /// recompute, a bound that is zero, a vector whose expected root the recomputation does not
    /// produce — or expressible but the chain would refuse it (already registered). The field is
    /// named. (The ADR's §4 draft said 2; 2 is clap's, and 3–5 were taken.)
    pub const EXTENSION_REFUSED: i32 = 20;
    /// `palw extension`: a node extension — unverifiable on this build, never "valid"; the
    /// missing thing (a transformer, a lineage, a file) is named.
    pub const EXTENSION_NODE_EXTENSION: i32 = 21;
    /// `palw extension`: a ruleset change — a fence; the report says what the arming build would
    /// print and whether arming it is a flag day. Activation is a release, never a manifest.
    pub const EXTENSION_RULESET_CHANGE: i32 = 22;
    /// `palw extension`: expressible, but the depth asked for was not reached because this
    /// machine lacks the bytes (an artifact, a vector file). Not a verdict on the manifest.
    pub const EXTENSION_DEPTH_NOT_REACHED: i32 = 23;
    // ADR-0122 Decision 4: the operator surface's range (`mining`, `doctor`, `work`). Each names
    // the area a failure is in, so a supervisor or a monitor can branch without reading prose.
    /// The miner, a seat or a lane is holding: running, and not doing its work, for a named reason.
    pub const NOT_READY: i32 = 30;
    /// The configuration: `mining.toml`, a path, a flag.
    pub const CONFIG: i32 = 31;
    /// The identity: the key, the bond, the pay address.
    pub const IDENTITY: i32 = 32;
    /// Funds: collateral, the fee outpoint, a funding output.
    pub const FUNDS: i32 = 33;
    /// The model: the class, the artifact, the tokenizer, the certification.
    pub const MODEL: i32 = 34;
    /// The host: disk, memory, ports, clock, background upgrades.
    pub const HOST: i32 = 35;
    /// A component is not running, or keeps crashing.
    pub const COMPONENT_DOWN: i32 = 36;
    /// `mining stop` refused: this node still has claims to defend.
    pub const STOP_INFLIGHT: i32 = 37;
    /// A selected clock passed this miner authorization's original registration or intake window.
    pub const PAID_WINDOW_EXPIRED: i32 = 38;
    /// A carrier send lost its acknowledgement and its exact bytes could not be confirmed.
    pub const PAID_SUBMISSION_UNCONFIRMED: i32 = 39;
}

/// A CLI error that carries the process exit code to surface.
#[derive(Debug)]
pub struct CliError {
    pub diagnostic: Option<kaspa_rpc_core::error::RpcDiagnostic>,
    pub code: i32,
    pub msg: String,
}
impl CliError {
    pub fn new(code: i32, msg: impl Into<String>) -> Self {
        Self { code, msg: msg.into(), diagnostic: None }
    }
    pub fn rpc(error: &kaspa_rpc_core::error::RpcError, fallback: Self) -> Self {
        let Some(detail) = error.diagnostic() else { return fallback };
        Self { code: fallback.code, msg: detail.to_string(), diagnostic: Some(detail) }
    }

    pub fn generic(msg: impl Into<String>) -> Self {
        Self::new(exit::GENERIC, msg)
    }
    pub fn connection(msg: impl Into<String>) -> Self {
        Self::new(exit::CONNECTION, msg)
    }
}
pub type CliResult = Result<(), CliError>;

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
pub enum OutputFormat {
    Human,
    Json,
}

#[derive(Parser, Debug)]
#[command(name = "misaka", version, long_version = release_version(), about = "Unified MISAKA operator CLI (observability slice)")]
struct Cli {
    #[command(flatten)]
    writer: wallet::writer::Options,

    /// Output format.
    #[arg(long, global = true, value_enum, default_value = "human")]
    output: OutputFormat,

    /// Network id (e.g. testnet-12). Sets default RPC ports + the node-network match check.
    /// Resolution: CLI > env MISAKA_NETWORK > ~/.misaka/config.toml > testnet-12 (every command).
    #[arg(long, global = true, visible_alias = "network-id", env = "MISAKA_NETWORK")]
    network: Option<String>,

    /// Node wRPC Borsh endpoint host:port (validator/wallet/operator transport).
    /// Default derives from --network (e.g. testnet-10 => 127.0.0.1:27210). NOTE: this is
    /// the CODE default; some deployments bind borsh on a non-standard port (e.g.
    /// 27610) — pass it here. This is NOT node gRPC (26210) nor EVM JSON-RPC (8545).
    #[arg(long, global = true, visible_alias = "node-wrpc-borsh", env = "MISAKA_RPC")]
    rpc: Option<String>,

    /// Node gRPC endpoint host:port (low-level RPC transport: `setup`, `config show`).
    /// Resolution: CLI > env MISAKA_NODE_GRPC > ~/.misaka/config.toml [node].grpc >
    /// endpoint registry / network default.
    #[arg(long, global = true, env = "MISAKA_NODE_GRPC")]
    node_grpc: Option<String>,

    /// EVM JSON-RPC HTTP endpoint (the Ethereum lane). `--evm-rpc-url` / `--rpc-url`
    /// (Foundry/cast convention) are accepted aliases. Resolution: CLI > env
    /// MISAKA_EVM_RPC > ~/.misaka/config.toml [evm].rpc_url > http://127.0.0.1:8545.
    #[arg(long, global = true, visible_alias = "evm-rpc-url", visible_alias = "rpc-url", env = "MISAKA_EVM_RPC")]
    evm_rpc: Option<String>,

    /// Per-operation timeout, seconds (connect + request).
    #[arg(long, global = true, default_value_t = 30)]
    timeout: u64,

    /// Suppress non-essential human output (errors still print to stderr).
    #[arg(long, global = true)]
    quiet: bool,

    /// Local consensus settings. Mainnet accepts only its reviewed public activation format.
    #[arg(long, global = true, value_name = "FILE")]
    override_params_file: Option<std::path::PathBuf>,

    /// **A testnet-12 DRILL's genesis salt** (64 hex, the one its nodes run with; ADR-0152 §8.2).
    /// Every PALW object this CLI signs is made under the network domain of the node's GENESIS, and
    /// a drill answers to `testnet-12` on another genesis: without the salt this CLI would sign
    /// under public testnet-12's domain — refused by the drill, valid on public testnet-12. The CLI
    /// asks the node which genesis it runs and refuses to sign on a mismatch, naming this flag.
    /// Command line only: no environment variable and no config key, so no public command inherits it.
    #[arg(long, global = true)]
    palw_drill_genesis_salt: Option<String>,

    /// Use the pinned profile of an isolated paid Devnet for node-backed operations.
    #[cfg(all(unix, feature = "paid-devnet"))]
    #[arg(long, global = true, action = clap::ArgAction::Set, num_args = 3, value_names = ["MANIFEST", "SHA256", "ECONOMICS"],
        conflicts_with_all = ["palw_drill_genesis_salt", "override_params_file"])]
    paid_devnet_profile: Vec<String>,

    /// Match the private node's pinned Falcon schedule on a fresh paid genesis.
    #[cfg(all(unix, feature = "paid-devnet"))]
    #[arg(long, global = true, action = clap::ArgAction::Set, num_args = 2, value_names = ["FILE", "SHA256"], requires = "paid_devnet_profile")]
    paid_falcon: Vec<String>,

    /// Match the isolated native AccountPolicy profile without activating PQ EVM.
    #[cfg(all(unix, feature = "paid-devnet"))]
    #[arg(long, global = true, action = clap::ArgAction::Set, num_args = 2, value_names = ["FILE", "SHA256"],
          requires = "paid_devnet_profile", conflicts_with = "paid_falcon")]
    paid_native_pq: Vec<String>,

    /// Apply the isolated ROLE release contract to the complete paid-devnet profile.
    #[cfg(all(unix, feature = "paid-devnet"))]
    #[arg(long, global = true, action = clap::ArgAction::Set, num_args = 2, value_names = ["FILE", "SHA256"], requires = "paid_devnet_profile")]
    common_role_release_v2: Vec<String>,

    /// Pinned generation schedule for the ordinary isolated paid Devnet only.
    #[cfg(all(unix, feature = "paid-devnet"))]
    #[arg(long, global = true, action = clap::ArgAction::Set, num_args = 2, value_names = ["FILE", "SHA256"], requires = "paid_devnet_profile")]
    tb1_generation_rules: Vec<String>,

    /// Independently pinned prospective rules on that same isolated paid genesis.
    #[cfg(all(unix, feature = "paid-devnet"))]
    #[arg(long, global = true, num_args = 2, value_names = ["FILE", "SHA256"],
        requires = "paid_devnet_profile")]
    gc2_isolated_profile: Vec<String>,

    /// Explicit, content-pinned capacity contract on the installed isolated P2 profile.
    #[cfg(all(unix, feature = "paid-devnet"))]
    #[arg(long, global = true, num_args = 2, value_names = ["FILE", "SHA256"],
        requires = "gc2_isolated_profile")]
    gc2_capacity: Vec<String>,

    /// First addition of a pinned minimal-GC2 lane to the same isolated P2 profile.
    #[cfg(all(unix, feature = "paid-devnet"))]
    #[arg(long, global = true, num_args = 2, value_names = ["FILE", "SHA256"],
        requires = "gc2_isolated_profile")]
    minimal_gc2_activation: Vec<String>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// What should this machine do? Mine, verify, validate, add a model, hold positions — then
    /// the setup for it.
    Init(SetupCliArgs),
    /// Mining, as one purpose: is this host mining, and if not, why and what to do (ADR-0122).
    #[command(subcommand)]
    Mining(MiningCmd),
    /// Check everything a miner needs — node, identity, model, host, prompt lane — and name the fix.
    Doctor(DoctorArgs),
    /// One work from the request (or the won draw) to the reward, by one id (ADR-0122).
    #[command(subcommand)]
    Work(WorkCmd),
    /// The node's, the gateway's and the rail's lines — all of them, or the ones about one work.
    Logs(LogsArgs),
    /// What mining has paid, and what is still coming: the wallet, the escrow by claim, the prompt lane.
    Rewards {
        #[command(flatten)]
        profile: ProfileArgs,
    },
    /// A PALW panel seat that judges other bonds' claims and draws nothing (検証席). Not paid.
    #[command(subcommand)]
    Verifier(VerifierCmd),
    /// The models this network runs: classes, shares, budgets, prompt lanes, markets.
    #[command(subcommand)]
    Model(ModelCmd),
    /// Model positions: what this key holds, a quote, and a buy or a sell with a computed floor.
    #[command(subcommand)]
    Position(PositionCmd),
    /// A read-only page with the miner's state, its works, their logs and the doctor, at
    /// http://127.0.0.1:8791 (8790 is the gateway's).
    Dashboard {
        /// Where to listen: loopback only unless --public.
        #[arg(long, default_value = operator::dashboard::DEFAULT_LISTEN)]
        listen: String,
        /// Listen on every interface; every request then needs the token it prints.
        #[arg(long)]
        public: bool,
        #[command(flatten)]
        profile: ProfileArgs,
    },
    /// Node operations.
    #[command(subcommand)]
    Node(NodeCmd),
    /// Read EVM state or manage native deposit locks. Use wallet falcon for authorized account calls.
    #[command(subcommand)]
    Evm(EvmCmd),
    /// PQ wallet operations (UTXO list / consolidate / send).
    #[command(subcommand)]
    Wallet(WalletCmd),
    /// PALW free-prompt lane (ADR-0044): put a signed commitment on the chain.
    #[command(subcommand)]
    Palw(PalwCmd),
    /// Key management (generate / import / show address). The secret is never a CLI arg.
    #[command(subcommand)]
    Key(KeyCmd),
    /// PALW bond operations — see the collateral this key holds, and retire it (ADR-0063).
    #[command(subcommand)]
    Bond(BondCmd),
    /// Operator config (`~/.misaka/config.toml`): write a scaffold / show effective values.
    #[command(subcommand)]
    Config(ConfigCmd),
    /// P2P bootstrap visibility (debug): the DNS seeds and the peers they resolve to.
    #[command(subcommand)]
    Bootstrap(BootstrapCmd),
    /// Guided VPS setup: preflight, node service, status, and Discord registration helpers.
    #[command(subcommand)]
    Setup(setup::SetupCmd),
    /// Inspect historical DNS bonds with status and bonds. The validator sidecar provides
    /// keygen, unbond and balance for recovery.
    #[command(disable_help_flag = true)]
    Validator(PassThrough),
    /// Join the network for --network-id: start a local node that discovers peers via the DNS
    /// seeds (port-free). A newcomer-friendly front-end over `node start` that names the seeds.
    Join(NodeStartArgs),
    /// PREA PQ smart-account signing (executeRoot). [needs --features prea]
    #[cfg(feature = "prea")]
    #[command(subcommand)]
    Prea(PreaCmd),

    /// Ask this network's pinned model a question — and get a receipt anyone can re-run.
    ///
    /// Ordinary LLM use (any language, `--file`/stdin for long prompts), with the property the
    /// rest of this chain is built on: the request is pinned, so another host of the same class
    /// reproduces the answer byte for byte. `--verify <receipt>` is that check.
    Ask(ask::AskArgs),
}

/// Port-free node launch args for `node start` / `join`: an optional RPC `--profile` plus
/// any extra kaspad args forwarded verbatim (after `--`). The network + ports come from the
/// global --network-id, so the operator never types a port.
#[derive(Args, Debug)]
struct NodeStartArgs {
    /// kaspad RPC listener profile (design §9): minimal | local-validator | local-full |
    /// public-evm-rpc | public-node-rpc. Omit to use kaspad's default listeners.
    #[arg(long)]
    profile: Option<String>,
    /// kaspad operational role profile: full | bootstrap-pruned | recovery-sync |
    /// validator | archive | public-rpc.
    #[arg(long)]
    node_profile: Option<String>,
    /// Apply kaspad's 8GB-VPS resource defaults for unspecified knobs.
    #[arg(long)]
    vps_8gb: bool,
    /// Refuse kaspad startup below this free-disk percentage on the data mount.
    #[arg(long)]
    min_disk_free_percent: Option<u8>,
    /// Extra args forwarded verbatim to kaspad, e.g. `-- --utxoindex --nodnsseed`.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    args: Vec<String>,
}

/// ADR-0122 Decision 6: what a `mining` / `doctor` / `work` command reads the miner from. Every
/// flag is optional: each falls back to `~/.misaka/mining.toml`, then to the running node's own
/// command line, then to what `kaspad` itself would default to.
#[derive(Args, Debug, Clone, Default)]
struct ProfileArgs {
    /// The mining configuration (default ~/.misaka/mining.toml).
    #[arg(long, value_name = "FILE")]
    config: Option<std::path::PathBuf>,
    /// The node's --appdir: which node, when several run here or it is not mining.toml's.
    #[arg(long, value_name = "DIR")]
    appdir: Option<String>,
    /// The producer key file (default: mining.toml, else the running node's --palw-producer-key).
    #[arg(long, value_name = "FILE")]
    key_file: Option<String>,
    /// The bond, <txid>:<index> (default: mining.toml, else the running node's --palw-producer-bond).
    #[arg(long, value_name = "OUTPOINT")]
    bond: Option<String>,
    /// The class id, 128 hex (default: mining.toml, else the node's, else the network's base class).
    #[arg(long, value_name = "CLASS_ID")]
    class: Option<String>,
    /// The prompt lane's outbox (the gateway's --outbox); naming it includes the prompt lane.
    #[arg(long, value_name = "DIR")]
    outbox: Option<String>,
}

impl ProfileArgs {
    fn overrides(&self) -> operator::profile::Overrides {
        operator::profile::Overrides {
            config: self.config.clone(),
            appdir: self.appdir.clone(),
            key_file: self.key_file.clone(),
            bond: self.bond.clone(),
            class: self.class.clone(),
            outbox: self.outbox.clone(),
        }
    }
}

/// ADR-0122 Decision 7: what `mining setup`, `verifier setup` and `init` take. Every flag is
/// optional — what is not said is discovered on the chain, or asked.
#[derive(Args, Debug, Clone, Default)]
struct SetupCliArgs {
    /// The configuration to write (default ~/.misaka/mining.toml).
    #[arg(long, value_name = "FILE")]
    config: Option<std::path::PathBuf>,
    /// The key to mine with (default: mining.toml's, else ~/.misaka/miner.seed — made if missing).
    #[arg(long, value_name = "FILE")]
    key_file: Option<String>,
    /// base, a model's name, or a class id (default: asked; without a terminal, the floor).
    #[arg(long, value_name = "MODEL")]
    model: Option<String>,
    /// The node's --appdir (default: a running node's, else ~/.misaka/<network>/node).
    #[arg(long, value_name = "DIR")]
    appdir: Option<String>,
    /// A bond to use, <txid>:<index> (default: this key's, found on the chain — else registered).
    #[arg(long, value_name = "OUTPOINT")]
    bond: Option<String>,
    /// A peer for the node, host:port; repeatable (testnet-11: its public entry point).
    #[arg(long = "peer", value_name = "HOST:PORT")]
    peers: Vec<String>,
    /// The class's artifact file; repeatable.
    #[arg(long = "artifact", value_name = "FILE")]
    artifacts: Vec<String>,
    /// The panel's fee output: `auto` (default), or <txid>:<index>.
    #[arg(long, value_name = "auto|OUTPOINT")]
    fee_outpoint: Option<String>,
    /// Explicitly request artifact verification (non-base artifacts are always verified before
    /// setup writes a profile; this flag remains for compatibility and clearer operator intent).
    #[arg(long)]
    verify_artifact: bool,
    /// Answer yes to every question: make the key, register the bond, declare, write the file.
    #[arg(long)]
    yes: bool,
    /// Do not wait for the node to sync or for funds: say what is missing and exit.
    #[arg(long)]
    no_wait: bool,
}

impl SetupCliArgs {
    fn into_setup(self, network: Option<String>, rpc: Option<String>) -> Result<operator::wizard::SetupArgs, CliError> {
        Ok(operator::wizard::SetupArgs {
            network,
            rpc,
            config: self.config,
            key_file: self.key_file,
            model: self.model,
            appdir: self.appdir,
            bond: self.bond,
            peers: self.peers,
            artifacts: self.artifacts,
            fee_outpoint: self.fee_outpoint,
            verify_artifact: self.verify_artifact,
            yes: self.yes,
            no_wait: self.no_wait,
        })
    }
}

#[cfg(unix)]
#[derive(Clone, Copy, Debug, ValueEnum)]
enum CreditTerminalAction { Release, Cancel }

#[derive(Subcommand, Debug)]
enum MiningCmd {
    /// Read ordinary paid input files without connecting to a node or signing.
    #[cfg(unix)]
    InspectPaidInputs {
        #[arg(long)]
        manifest: std::path::PathBuf,
    },
    /// Check all peers and prepare an unsigned recovery within approved bounds.
    #[cfg(unix)]
    PrepareTb1Recovery {
        #[arg(long)]
        template: std::path::PathBuf,
        #[arg(long)]
        readiness: std::path::PathBuf,
        #[arg(long)]
        output_packet: std::path::PathBuf,
        #[arg(long)]
        daa_shift: u64,
        #[arg(long)]
        blue_shift: u64,
    },
    /// Authorize the reviewed generation-one recovery with one predecessor seat.
    #[cfg(unix)]
    AuthorizeTb1Recovery {
        /// Required for new Genesis contracts. Re-read immediately before signing.
        #[arg(long)]
        readiness: Option<std::path::PathBuf>,
        /// JSON wRPC port on this signer's own loopback node.
        #[arg(long)]
        local_rpc_port: u16,
        #[arg(long)]
        custody: std::path::PathBuf,
        #[arg(long)]
        review_packet: std::path::PathBuf,
        /// Assignment digest established by independent review.
        #[arg(long)]
        approved_assignment: kaspa_consensus_core::Hash64,
        #[arg(long)]
        seat: usize,
        #[arg(long)]
        output_signature: std::path::PathBuf,
    },
    /// Resolve an approved initial recovery to its committed duty assignment and four seat keys.
    #[cfg(unix)]
    ReviewTb1Recovery {
        #[arg(long)]
        pinned_block: kaspa_consensus_core::Hash64,
        #[arg(long)]
        approved_assignment: kaspa_consensus_core::Hash64,
        /// Authenticate the full recovery block and match the funded lifecycle transaction.
        #[arg(long)]
        expected_transaction: Option<kaspa_consensus_core::Hash64>,
    },
    /// Verify a quorum-authorized TB1 recovery and prepare its funded packet at the selected sink.
    #[cfg(unix)]
    FundTb1Recovery {
        #[command(flatten)]
        reviewed: paid_submission::ReviewedBlock,
        /// JSON wRPC port on the operator's local verification node.
        #[arg(long)]
        local_rpc_port: u16,
        #[arg(long)]
        approved_assignment: kaspa_consensus_core::Hash64,
        #[arg(long)]
        certificate: std::path::PathBuf,
        #[arg(long)]
        funding: std::path::PathBuf,
        #[arg(long)]
        output_packet: std::path::PathBuf,
    },
    /// Sign a reviewed PALWART3 opening for an existing TIR registration at a pinned public tip.
    #[cfg(unix)]
    SignModelContainerBinding {
        #[command(flatten)]
        key: KeyArgs,
        #[command(flatten)]
        reviewed: paid_submission::ReviewedBlock,
        #[arg(long)]
        class: kaspa_consensus_core::Hash64,
        #[arg(long)]
        expected_container_root: kaspa_consensus_core::Hash64,
        #[arg(long)]
        opening: std::path::PathBuf,
        #[arg(long)]
        out: std::path::PathBuf,
    },
    /// Prepare tag 175 for a registrant-free paid Devnet genesis model. No fee signature or submission.
    #[cfg(all(unix, feature = "paid-devnet"))]
    PrepareDevnetGenesisBinding {
        #[command(flatten)]
        reviewed: paid_submission::ReviewedBlock,
        #[arg(long)]
        class: kaspa_consensus_core::Hash64,
        #[arg(long)]
        expected_inventory_root: kaspa_consensus_core::Hash64,
        #[arg(long)]
        expected_container_root: kaspa_consensus_core::Hash64,
        #[arg(long)]
        opening: std::path::PathBuf,
        #[arg(long)]
        out: std::path::PathBuf,
    },
    /// Quote a proposed common CCU meter against an authenticated existing MAD2 model. No keys, funding or admission.
    #[cfg(unix)]
    QuoteCanonicalModelWork {
        #[command(flatten)]
        reviewed: paid_submission::ReviewedBlock,
        #[arg(long)]
        candidate: std::path::PathBuf,
        #[arg(long)]
        meter: std::path::PathBuf,
        #[arg(long)]
        maximum_input_tokens: u32,
        #[arg(long)]
        maximum_generated_tokens: u32,
        #[arg(long)]
        json: bool,
    },
    /// Inspect registered paid model inputs at the selected parent. Read-only JSON, no fees or keys.
    #[cfg(unix)]
    ReviewPaidModel {
        #[command(flatten)]
        reviewed: paid_submission::ReviewedBlock,
        /// Repeat for distinct models on the same authenticated parent. Disclosure is single-model only.
        #[arg(long, required = true)]
        class: Vec<kaspa_consensus_core::Hash64>,
        /// Binary HEX64 program disclosure (layout, base and frame with length prefixes).
        #[arg(long)]
        disclosure: Option<std::path::PathBuf>,
    },
    /// Prepare the funded HEX64 descriptor proposal and disclosure for an enrolled MAD2 committee.
    #[cfg(unix)]
    PrepareMad2ModelProposal {
        #[command(flatten)]
        reviewed: paid_submission::ReviewedBlock,
        #[arg(long)]
        candidate: std::path::PathBuf,
        #[arg(long)]
        request: std::path::PathBuf,
        #[arg(long)]
        output_packet: std::path::PathBuf,
    },
    /// Assemble existing committee signatures and fund the registered model decision.
    #[cfg(unix)]
    PrepareMad2ModelQuorum {
        #[command(flatten)]
        reviewed: paid_submission::ReviewedBlock,
        #[arg(long)]
        manifest: std::path::PathBuf,
        #[arg(long)]
        request: std::path::PathBuf,
        #[arg(long)]
        output_packet: std::path::PathBuf,
    },
    /// Sign one explicitly chosen YES or NO using this committee member's persistent ballot journal.
    #[cfg(unix)]
    SignMad2ModelVote {
        #[command(flatten)]
        reviewed: paid_submission::ReviewedBlock,
        #[arg(long)]
        model: kaspa_consensus_core::Hash64,
        #[arg(long)]
        anchor: kaspa_consensus_core::Hash64,
        #[arg(long)]
        commitment: kaspa_consensus_core::Hash64,
        #[arg(long, value_parser = ["yes", "no"])]
        decision: String,
        #[arg(long)]
        manifest: std::path::PathBuf,
        #[arg(long)]
        candidate: std::path::PathBuf,
        #[arg(long)]
        slot: u32,
        #[arg(long)]
        directory: std::path::PathBuf,
    },
    /// Prepare, approve and inspect display-only LLM model NFT metadata.
    #[cfg(unix)]
    #[command(subcommand)]
    ModelMetadata(paid_submission::model_metadata::Action),
    /// Review the exact selected-parent MODEL_STOP digest without opening keys.
    #[cfg(unix)]
    ReviewMad2ModelStop(paid_submission::model_stop::Terms),
    /// Reserve and sign one reviewed MODEL_STOP vote with the dedicated safety key.
    #[cfg(unix)]
    SignMad2ModelStop {
        #[command(flatten)]
        terms: paid_submission::model_stop::Terms,
        #[arg(long)]
        slot: u32,
        #[arg(long)]
        directory: std::path::PathBuf,
        #[arg(long)]
        approved_message: kaspa_consensus_core::Hash64,
    },
    /// Check the collected MODEL_STOP votes and write one funded heartbeat packet.
    #[cfg(unix)]
    PrepareMad2ModelStop {
        #[command(flatten)]
        terms: paid_submission::model_stop::Terms,
        #[arg(long)]
        signatures: std::path::PathBuf,
        #[arg(long)]
        funding: std::path::PathBuf,
        #[arg(long)]
        journal: std::path::PathBuf,
        #[arg(long)]
        approved_message: kaspa_consensus_core::Hash64,
        #[arg(long)]
        output_packet: std::path::PathBuf,
    },
    /// Review the bond owner messages and exposures for a funded MAD2 committee.
    #[cfg(unix)]
    ReviewMad2ServiceBonds {
        #[command(flatten)]
        reviewed: paid_submission::ReviewedBlock,
        #[arg(long)] manifest: std::path::PathBuf,
    },
    /// Sign the exact reviewed service bond message for the owner's seat.
    #[cfg(unix)]
    SignMad2ServiceBond {
        #[command(flatten)]
        reviewed: paid_submission::ReviewedBlock,
        #[arg(long)] manifest: std::path::PathBuf,
        #[arg(long)] slot: u32,
        #[arg(long)] approved_message: kaspa_consensus_core::Hash64,
        #[arg(long)] owner_seed: std::path::PathBuf,
    },
    /// Fund a separately approved committee consent carrier from collected owner signatures.
    #[cfg(unix)]
    FundMad2ServiceBonds {
        #[command(flatten)]
        reviewed: paid_submission::ReviewedBlock,
        #[arg(long)] manifest: std::path::PathBuf,
        #[arg(long)] signatures: std::path::PathBuf,
        #[arg(long)] funding: std::path::PathBuf,
        #[arg(long)] output_transaction: std::path::PathBuf,
    },
    /// Inspect the public committee, genesis markets and optional model binding at the selected tip.
    #[cfg(unix)]
    ReviewMad2Enrollment {
        #[command(flatten)]
        reviewed: paid_submission::ReviewedBlock,
        #[arg(long)]
        manifest: std::path::PathBuf,
        #[arg(long)]
        class: Option<kaspa_consensus_core::Hash64>,
    },
    /// Prepare a committee enrollment using a spendable output owned by the designated model registrant.
    #[cfg(unix)]
    FundMad2Enrollment {
        #[command(flatten)]
        reviewed: paid_submission::ReviewedBlock,
        #[arg(long)]
        manifest: std::path::PathBuf,
        #[arg(long)]
        class: kaspa_consensus_core::Hash64,
        #[arg(long)]
        expected_container_root: kaspa_consensus_core::Hash64,
        #[arg(long)]
        funding: std::path::PathBuf,
        #[arg(long)]
        output_packet: std::path::PathBuf,
    },
    /// Open the next ROLE epoch from its certificate already recorded on the selected chain.
    #[cfg(unix)]
    FundTb1EpochStart {
        #[arg(long)]
        pinned_block: kaspa_consensus_core::Hash64,
        #[arg(long)]
        successor_authority: kaspa_consensus_core::Hash64,
        #[arg(long)]
        funding: std::path::PathBuf,
        #[arg(long)]
        output_packet: std::path::PathBuf,
    },
    /// Fund a quorum-signed normal handover certificate after reviewing its successor at the selected sink.
    #[cfg(unix)]
    FundTb1Handover {
        #[arg(long)]
        pinned_block: kaspa_consensus_core::Hash64,
        #[arg(long)]
        successor_authority: kaspa_consensus_core::Hash64,
        #[arg(long)]
        certificate: std::path::PathBuf,
        #[arg(long)]
        funding: std::path::PathBuf,
        #[arg(long)]
        output_packet: std::path::PathBuf,
    },
    /// Inspect a finite enrollment mandate against a signed existing duty policy.
    #[cfg(unix)]
    ReviewTb1Enrollment {
        #[arg(long)]
        mandate: std::path::PathBuf,
        #[arg(long)]
        duty_policy: std::path::PathBuf,
    },
    /// Produce one detached local approval. Never broadcasts or funds a transaction.
    #[cfg(unix)]
    ApproveTb1Enrollment {
        #[arg(long)]
        mandate: std::path::PathBuf,
        #[arg(long)]
        duty_policy: std::path::PathBuf,
        #[arg(long)]
        approved: kaspa_consensus_core::Hash64,
        #[arg(long, value_parser = ["owner", "operator", "worker", "payer"])]
        role: String,
        #[arg(long)]
        seed: std::path::PathBuf,
        /// New approval file. The global --output only selects human or JSON display.
        #[arg(long)]
        approval_out: std::path::PathBuf,
    },
    /// Check or prepare one new-Genesis registration or the single initial start. Never sends.
    #[cfg(unix)]
    Tb1Direct(paid_submission::direct::Args),
    /// Sign a pre-draw operator request with the existing duty and channel seeds.
    #[cfg(unix)]
    ProveTb1RoleIntent {
        #[arg(long)]
        pinned_block: kaspa_consensus_core::Hash64,
        #[arg(long)]
        round: kaspa_consensus_core::Hash64,
        /// Exact successor terms JSON committed by this ROLE round.
        #[arg(long)]
        terms: std::path::PathBuf,
        /// Registered bond outpoint JSON.
        #[arg(long)]
        bond: std::path::PathBuf,
        #[arg(long)]
        operator_seed: std::path::PathBuf,
        #[arg(long)]
        custody: std::path::PathBuf,
        #[arg(long)]
        output_request: std::path::PathBuf,
    },
    /// Count recorded consents, withdrawals, frozen candidates and registered keys at a selected point.
    #[cfg(unix)]
    Tb1RoleIntentStatus {
        #[arg(long)]
        pinned_block: kaspa_consensus_core::Hash64,
        #[arg(long)]
        round: kaspa_consensus_core::Hash64,
    },
    /// Verify the detached operator signatures and show the request digest offline.
    #[cfg(unix)]
    ReviewTb1RoleIntent {
        #[arg(long)]
        request: std::path::PathBuf,
    },
    /// Authorize a reviewed intent or withdraw it and save the funded packet without sending.
    #[cfg(unix)]
    FundTb1RoleIntent {
        #[arg(long)]
        pinned_block: kaspa_consensus_core::Hash64,
        #[arg(long)]
        request: std::path::PathBuf,
        #[arg(long)]
        approved: kaspa_consensus_core::Hash64,
        #[arg(long)]
        withdraw: bool,
        #[arg(long)]
        owner_seed: std::path::PathBuf,
        #[arg(long)]
        journal: std::path::PathBuf,
        #[arg(long)]
        funding: std::path::PathBuf,
        #[arg(long)]
        output_packet: std::path::PathBuf,
    },
    /// Prepare the common ROLE candidate freeze from its qualified Ready cut and committed terms.
    #[cfg(unix)]
    FundTb1RoleFreeze {
        #[arg(long)]
        pinned_block: kaspa_consensus_core::Hash64,
        /// ROLE terms JSON. Required for the first freeze. Later freezes can use the selected handover.
        #[arg(long)]
        terms: Option<std::path::PathBuf>,
        #[arg(long)]
        funding: std::path::PathBuf,
        #[arg(long)]
        output_packet: std::path::PathBuf,
    },
    /// Fund a short freeze, common release batch, mining reference or ROLE assignment.
    #[cfg(unix)]
    FundTb1Release {
        #[arg(long, value_enum)]
        stage: paid_submission::Tb1ReleaseStage,
        #[arg(long)]
        pinned_block: kaspa_consensus_core::Hash64,
        #[arg(long, value_parser = ["EXEC", "PANEL", "ROLE"])]
        purpose: String,
        #[arg(long)]
        close: kaspa_consensus_core::Hash64,
        /// Selected block containing the release batch (reference stage only).
        #[arg(long)]
        batch_block: Option<kaspa_consensus_core::Hash64>,
        /// One freeze certificate, three freeze votes, or three to four signed release packets.
        #[arg(long, num_args = 1..=4)]
        files: Vec<std::path::PathBuf>,
        #[arg(long)]
        funding: std::path::PathBuf,
        #[arg(long)]
        output_packet: std::path::PathBuf,
    },
    /// Prepare joint Ready after both selected EXEC and PANEL cuts have qualified.
    #[cfg(unix)]
    FundTb1JointReady {
        #[arg(long)]
        pinned_block: kaspa_consensus_core::Hash64,
        #[arg(long)]
        assignment: kaspa_consensus_core::Hash64,
        #[arg(long)]
        funding: std::path::PathBuf,
        #[arg(long)]
        output_packet: std::path::PathBuf,
    },
    /// List admitted Originals in PANEL close order at the selected sink.
    #[cfg(unix)]
    ReviewTb1PanelIntake {
        #[arg(long)]
        pinned_block: kaspa_consensus_core::Hash64,
        #[arg(long)]
        exec_close: kaspa_consensus_core::Hash64,
    },
    /// Read one Claim's Original, selected Panel duty, approval and Court outcome.
    #[cfg(unix)]
    ReviewG14Claim {
        #[arg(long)]
        pinned_block: kaspa_consensus_core::Hash64,
        #[arg(long)]
        claim: kaspa_consensus_core::Hash64,
        /// Require the Original receipt and authenticate its admission DAA against its block header.
        #[arg(long)]
        require_original: bool,
        /// Marker returned when preparing the public Final. Require its receipt for this Claim.
        #[arg(long)]
        final_marker: Option<kaspa_consensus_core::Hash64>,
    },
    /// Sign the complete selected G14 intake with the policy's material-provider key.
    #[cfg(unix)]
    PrepareTb1PanelAssignments {
        #[arg(long)]
        pinned_block: kaspa_consensus_core::Hash64,
        #[arg(long)]
        exec_close: kaspa_consensus_core::Hash64,
        /// Ordered JSON rows with externally verified material commitments.
        #[arg(long, required_unless_present = "received_material_dir", conflicts_with = "received_material_dir")]
        materials: Option<std::path::PathBuf>,
        /// Provider-local directory of completed, verified-against-chain archives.
        #[arg(long)]
        received_material_dir: Option<std::path::PathBuf>,
        #[arg(long)]
        provider_seed: std::path::PathBuf,
        #[arg(long)]
        output_assignments: std::path::PathBuf,
    },
    /// Receive signed paid-miner archives into an exclusive provider-owned directory.
    #[cfg(unix)]
    ServePaidPanelArchives {
        #[arg(long)]
        listen: std::net::SocketAddr,
        #[arg(long)]
        received_material_dir: std::path::PathBuf,
        #[arg(long)]
        provider_seed: std::path::PathBuf,
        /// Optional finite local fee grants for autonomous close publication; cannot extend a contract window.
        #[arg(long)]
        close_authority: Option<std::path::PathBuf>,
    },
    /// Review and fund a provider-signed PANEL close for the common TB1 generation.
    #[cfg(unix)]
    FundTb1PanelClose {
        #[arg(long)]
        pinned_block: kaspa_consensus_core::Hash64,
        #[arg(long)]
        signed_close: std::path::PathBuf,
        #[arg(long)]
        funding: std::path::PathBuf,
        #[arg(long)]
        output_packet: std::path::PathBuf,
    },
    /// Fund one signed TB1 Ready from the selected cohort and save the submission packet.
    #[cfg(unix)]
    FundTb1Ready {
        #[arg(long)]
        pinned_block: kaspa_consensus_core::Hash64,
        #[arg(long, value_parser = ["EXEC", "PANEL", "ROLE"])]
        purpose: String,
        #[arg(long)]
        signed_ready: std::path::PathBuf,
        #[arg(long)]
        funding: std::path::PathBuf,
        #[arg(long)]
        output_packet: std::path::PathBuf,
    },
    /// Fund a signed common VSS complaint, correction or consistency packet.
    #[cfg(unix)]
    FundTb1Vss {
        #[arg(long)]
        pinned_block: kaspa_consensus_core::Hash64,
        #[arg(long, value_parser = ["EXEC", "PANEL", "ROLE"])]
        purpose: String,
        #[arg(long)]
        preceding_cut: kaspa_consensus_core::Hash64,
        #[arg(long)]
        signed_vss: std::path::PathBuf,
        #[arg(long)]
        funding: std::path::PathBuf,
        #[arg(long)]
        output_packet: std::path::PathBuf,
    },
    /// Prepare the local TB1 seat keyset and print only its public commitments and keys.
    #[cfg(unix)]
    PrepareTb1Keys {
        #[arg(long)]
        custody: std::path::PathBuf,
        /// Export existing public material only. A missing or incomplete seat is an error.
        #[arg(long)]
        existing_only: bool,
        /// Enroll or export the independent SCHEDULE communication key.
        #[arg(long)]
        schedule_channel: bool,
    },
    /// Prepare an unfunded SCHEDULE payload. Automatic mode stages approved EXEC_TX reservations for a live holder.
    #[cfg(unix)]
    PrepareScheduleReservation {
        /// JSON freeze plus manual credits/tx_budgets or automatic {assignment, count, following}.
        #[arg(long)] request: std::path::PathBuf,
        /// Selected or proposed SchedulePolicy JSON for static policy validation.
        #[arg(long)] candidate_policy: std::path::PathBuf,
        /// Existing directory for reservation-INTENT.packet. Automatic mode requires the holder's approved-ASSIGNMENT.
        #[arg(long)] output_dir: std::path::PathBuf,
    },
    /// Write the unfunded release or cancellation payload for one ExecCredit.
    #[cfg(unix)]
    PrepareExecCreditTerminal {
        #[arg(long, value_enum)] action: CreditTerminalAction,
        #[arg(long)] network_domain: kaspa_consensus_core::Hash64,
        #[arg(long)] policy_generation: u64,
        #[arg(long)] work: kaspa_consensus_core::Hash64,
        /// Original reservation ID. Required for release and for cancellation of a reserved credit.
        #[arg(long)] reservation: Option<kaspa_consensus_core::Hash64>,
        #[arg(long)] output_packet: std::path::PathBuf,
    },
    /// Sign one selected service seat's independent SCHEDULE channel delegation.
    #[cfg(unix)]
    ProveScheduleChannel {
        #[arg(long)] pinned_block: kaspa_consensus_core::Hash64,
        #[arg(long)] plan_body: std::path::PathBuf,
        #[arg(long)] seat: u8,
        #[arg(long)] custody: std::path::PathBuf,
        #[arg(long)] output_proofs: std::path::PathBuf,
    },
    /// Assemble the four channel delegations into an signed funded transaction file for review.
    #[cfg(unix)]
    FundSchedulePlan {
        /// Candidate SchedulePolicy JSON used before the real plan acceptance block exists.
        #[arg(long)] candidate_policy: Option<std::path::PathBuf>,
        #[arg(long)] pinned_block: kaspa_consensus_core::Hash64,
        #[arg(long)] plan_body: std::path::PathBuf,
        #[arg(long,num_args=4)] proofs: Vec<std::path::PathBuf>,
        #[arg(long)] funding: std::path::PathBuf,
        #[arg(long)] output_packet: std::path::PathBuf,
    },
    /// Inspect the prospective successor's exact signed TB1 service terms at a selected block.
    #[cfg(unix)]
    ReviewTb1KeyTerms {
        /// Also quote the named fee input without reading payer keys or signing.
        #[arg(long)] funding: Option<std::path::PathBuf>,
        /// Save the automatically derived, reviewed successor proposal for all signers.
        #[arg(long, conflicts_with = "event_service")]
        output_successor_proposal: Option<std::path::PathBuf>,
        /// Review event-linked EXEC/PANEL service for a new isolated successor.
        #[arg(long)] event_service: bool,
        #[arg(long)] pinned_block: kaspa_consensus_core::Hash64,
        #[arg(long)] assignment: kaspa_consensus_core::Hash64,
    },
    /// Sign the assigned seat's key possession statements on the custody host.
    #[cfg(unix)]
    ProveTb1Keys {
        /// Named fee input for unsigned preflight; required for a new default proposal.
        #[arg(long)] funding: Option<std::path::PathBuf>,
        /// Exact default proposal returned by review-tb1-key-terms; never a user-selected schedule.
        #[arg(long, requires_all = ["split_terms", "funding"])]
        successor_proposal: Option<std::path::PathBuf>,
        /// Pin the reviewed service terms. Event-linked terms require all four successor seats and predecessor authorization.
        #[arg(long)]
        split_terms: Option<kaspa_consensus_core::Hash64>,
        #[arg(long)]
        pinned_block: kaspa_consensus_core::Hash64,
        #[arg(long)]
        assignment: kaspa_consensus_core::Hash64,
        #[arg(long)]
        seat: u8,
        #[arg(long)]
        custody: std::path::PathBuf,
        #[arg(long)]
        output_proofs: std::path::PathBuf,
    },
    /// Sign one assigned TB1 seat's key registration and save its funded lifecycle packet.
    #[cfg(unix)]
    BindTb1Keys {
        /// Exact default proposal returned by review-tb1-key-terms; never a user-selected schedule.
        #[arg(long, requires = "split_terms")]
        successor_proposal: Option<std::path::PathBuf>,
        /// Pin the reviewed service terms. Event-linked terms require all four successor seats and predecessor authorization.
        #[arg(long)]
        split_terms: Option<kaspa_consensus_core::Hash64>,
        #[arg(long, required_unless_present = "pinned_block_file", conflicts_with = "pinned_block_file")]
        pinned_block: Option<kaspa_consensus_core::Hash64>,
        /// Read one reviewed 128-digit hex block from a file or FIFO after RPC initialization (60-second limit).
        #[arg(long)]
        pinned_block_file: Option<std::path::PathBuf>,
        #[arg(long)]
        assignment: kaspa_consensus_core::Hash64,
        #[arg(long)]
        seat: u8,
        #[arg(long)]
        owner_seed: std::path::PathBuf,
        #[arg(long, required_unless_present = "proofs_file", conflicts_with = "proofs_file")]
        custody: Option<std::path::PathBuf>,
        /// Public possession statements exported by prove-tb1-keys.
        #[arg(long, required_unless_present = "custody", requires = "owner_journal")]
        proofs_file: Option<std::path::PathBuf>,
        /// Existing writable signing journal directory on the bond owner's host.
        #[arg(long, requires = "proofs_file", conflicts_with = "custody")]
        owner_journal: Option<std::path::PathBuf>,
        #[arg(long)]
        funding: std::path::PathBuf,
        #[arg(long)]
        output_packet: std::path::PathBuf,
    },
    /// Register a funded HEX64 slot against the selected PREPARED EXEC/PANEL pair.
    #[cfg(unix)]
    RegisterPaidHex64 {
        /// Current sink to use as the EXEC close parent. Set request.parent to this hash.
        #[arg(long)]
        pinned_block: kaspa_consensus_core::Hash64,
        #[arg(long)]
        preparation: kaspa_consensus_core::Hash64,
        #[arg(long)]
        request: std::path::PathBuf,
        #[arg(long)]
        output_packet: std::path::PathBuf,
        /// Submit the registration and mine its slot using this initial authorization.
        #[arg(long, requires = "original_output")]
        mine_request: Option<std::path::PathBuf>,
        #[arg(long, requires = "mine_request")]
        original_output: Option<std::path::PathBuf>,
    },
    /// Compare two accepted awards and live responsibility lots across four isolated devnet peers.
    #[cfg(unix)]
    ReviewContinuousAwards {
        /// Three additional numeric loopback wRPC endpoints beside the global --rpc.
        #[arg(long, num_args = 3, required = true)]
        peers: Vec<std::net::SocketAddr>,
        #[arg(long)]
        first_claim: kaspa_consensus_core::Hash64,
        #[arg(long)]
        second_claim: kaspa_consensus_core::Hash64,
        /// Verify two different slots admitted by the same funded EXEC close.
        #[arg(long)]
        shared_exec: bool,
        /// Compare this restarted miner's signed Original group with the selected Original on every peer.
        #[arg(long)]
        recovered_original: Option<std::path::PathBuf>,
        /// Match the selected builder's original signed award group on every peer.
        #[arg(long)]
        observed_award: Option<std::path::PathBuf>,
    },
    /// Watch one assignment and slot for the authorized G14 replay, public Final or funded award.
    #[cfg(unix)]
    FollowPaidClaim {
        /// Assignment ID, successor-of:<authority>, or successor-of-job:<earlier series index>.
        #[arg(long)]
        assignment: String,
        /// Pinned Individual series, required only for successor-of-job.
        #[arg(long)]
        series_manifest: Option<std::path::PathBuf>,
        #[arg(long)]
        series_sha256: Option<String>,
        #[arg(long)]
        series_outbox: Option<std::path::PathBuf>,
        #[arg(long)]
        request: std::path::PathBuf,
        #[arg(long)]
        output_packet: std::path::PathBuf,
        #[arg(long)]
        watch_until_daa: u64,
        /// Validate initial authorization files locally before starting the worker.
        #[arg(long)]
        inspect_authority: bool,
    },
    /// Start one authorized miner at a common TB1 assignment and follow it through Original inclusion.
    #[cfg(unix)]
    MinePaidAssignment {
        /// Assignment ID or successor-of:<certified predecessor cohort authority>.
        #[arg(long)]
        assignment: paid_submission::assignment::Assignment,
        #[arg(long)]
        request: std::path::PathBuf,
        #[arg(long)]
        mine_request: std::path::PathBuf,
        #[arg(long)]
        registration_output: std::path::PathBuf,
        #[arg(long)]
        original_output: std::path::PathBuf,
        /// Locally configured commands for the independent PANEL payees and their carrier fees.
        #[arg(long)]
        panel_signers: Option<std::path::PathBuf>,
    },
    /// Process a finite sequence of initially authorized miner jobs.
    #[cfg(unix)]
    MinePaidSeries {
        #[arg(long)]
        manifest: std::path::PathBuf,
        /// Match the exact reviewed manifest before interpreting any paths or authorizations.
        #[arg(long, value_name="SHA256")]
        manifest_sha256: Option<String>,
        /// Admit the second Job only after the first retained Original has a selected Final.
        #[arg(long, requires = "manifest_sha256")]
        after_selected_final: bool,
        /// Existing local directory for signed packets and restart journals.
        #[arg(long)]
        outbox: std::path::PathBuf,
        /// Validate initial authorization files locally before starting the worker.
        #[arg(long)]
        inspect_authority: bool,
        /// Review this outbox's selected reward receipts without signing or submitting.
        #[arg(long, conflicts_with = "inspect_authority", requires = "checkpoint")]
        inspect_rewards: bool,
        /// Bind this reward read to the expected P2P identity of the primary node.
        #[arg(long, requires = "inspect_rewards")]
        expected_reward_peer: Option<String>,
        /// Compare two more independent wRPC readers with the primary --rpc. Repeat exactly twice.
        #[arg(long, requires_all = ["inspect_rewards", "expected_reward_peer", "manifest_sha256"], value_name = "PEER=ENDPOINT")]
        compare_reward_peer: Vec<String>,
        /// Also check native service payments for this recipient, independently of the miner's POSITION.
        #[arg(long, requires = "inspect_rewards")]
        service_recipient: Option<kaspa_consensus_core::Hash64>,
        /// Check a spent service payment against a later accepted Job. Repeat for distinct payments.
        #[arg(long, requires_all = ["inspect_rewards", "service_recipient"], value_name = "CLAIM=OFFER")]
        service_successor: Vec<String>,
        /// Inspect public prerequisites and the actual native close quote without keys or signatures.
        #[arg(long, conflicts_with_all = ["inspect_authority", "inspect_rewards"])]
        quote: bool,
        /// Require an operator-pinned DAA:block (or block hash) and its committed state on the selected branch.
        #[arg(long)]
        checkpoint: Option<paid_submission::PaidCheckpointPin>,
    },
    /// Assemble one EXEC packet, or follow finite producer grants through normal submission.
    #[cfg(unix)]
    AssemblePaidExec {
        /// Signed registration packet from a participant. Repeat for each slot.
        #[arg(long, required_unless_present_any = ["inbox", "manifest"], conflicts_with_all = ["inbox", "manifest"])]
        registration_packet: Vec<std::path::PathBuf>,
        /// Local inbox written by the configured node's wRPC service.
        #[arg(long)]
        inbox: Option<std::path::PathBuf>,
        /// Wait for this many drafts on one selected parent in one-packet mode.
        #[arg(long, requires = "inbox", conflicts_with = "manifest", value_parser = clap::value_parser!(u8).range(2..=16))]
        expected_drafts: Option<u8>,
        #[arg(long, required_unless_present = "manifest", conflicts_with = "manifest")]
        funding: Option<std::path::PathBuf>,
        #[arg(long, required_unless_present = "manifest", conflicts_with = "manifest")]
        panel_signers: Option<std::path::PathBuf>,
        /// Destination for one-packet mode; the manifest worker uses its durable outbox.
        #[arg(long, required_unless_present = "manifest", conflicts_with = "manifest")]
        output_packet: Option<std::path::PathBuf>,
        /// Finite initial authorizations for a resident normal EXEC producer.
        #[arg(long, requires_all = ["inbox", "outbox"])]
        manifest: Option<std::path::PathBuf>,
        /// Existing directory retaining initial grants, original freezes and exact signed packets.
        #[arg(long, requires = "manifest")]
        outbox: Option<std::path::PathBuf>,
        /// Require this selected checkpoint throughout manifest processing.
        #[arg(long, requires = "manifest")]
        checkpoint: Option<paid_submission::PaidCheckpointPin>,
    },
    /// Read a freeze request on stdin and return the local PANEL payee direction on stdout.
    #[cfg(unix)]
    SignPaidPanelDirection {
        #[arg(long)]
        authority: std::path::PathBuf,
    },
    /// Request a worker block template that dedicates its subsidy to this accepted Original.
    #[cfg(unix)]
    Moe3SourceTemplate {
        #[arg(long)]
        original_block: kaspa_consensus_core::Hash64,
        /// Atomically create the parent-bound request file read by the testnet-12 producer.
        #[arg(long)]
        output_request: Option<std::path::PathBuf>,
    },
    /// Prepare the signed carriers for a registered HEX64 mining or Court stage at a pinned header.
    #[cfg(unix)]
    PaidHex64 {
        #[arg(long)]
        pinned_block: kaspa_consensus_core::Hash64,
        #[arg(long)]
        request: std::path::PathBuf,
        /// Save the signed stage for submission or retry. A losing ticket creates no packet.
        #[arg(long)]
        output_packet: Option<std::path::PathBuf>,
    },
    /// Watch a submitted registration until its certified EXEC is selected, then mine and submit a natural winner.
    #[cfg(unix)]
    FollowPaidRegistration {
        /// Follow this signed slot in a producer-assembled EXEC close.
        #[arg(long)]
        shared_exec: bool,
        #[arg(long)]
        registration_packet: std::path::PathBuf,
        #[arg(long)]
        request: std::path::PathBuf,
        #[arg(long)]
        output_packet: std::path::PathBuf,
    },
    /// Send an already signed mining or TB1 lifecycle packet to the node's transaction pool.
    #[cfg(unix)]
    #[command(visible_alias = "submit-lifecycle-packet")]
    SubmitPaidHex64 {
        /// Resume a saved Original and wait for its selected-chain receipt.
        #[arg(long)]
        follow_original: bool,
        #[arg(long)]
        packet: std::path::PathBuf,
    },
    /// Set this host up to mine, step by step: node, model, key, funds, bond, artifact, seats, fee
    /// output, then ~/.misaka/mining.toml. Running it again resumes where it stopped.
    Setup(SetupCliArgs),
    /// Is this host mining? The miner's state and the one line that says why, the bond, the
    /// works and what they paid. Needs no setup on a node that is already running.
    Status {
        #[command(flatten)]
        profile: ProfileArgs,
        /// Redraw every N seconds.
        #[arg(long, value_name = "SECS")]
        watch: Option<u64>,
    },
    /// Start what ~/.misaka/mining.toml describes: preflight, kaspad, the readiness gates, and the
    /// prompt lane's gateway and rail when it is on. Stays in the foreground unless --detach.
    Start {
        #[command(flatten)]
        profile: ProfileArgs,
        /// Run the supervisor in the background and return once it is mining.
        #[arg(long)]
        detach: bool,
        /// Print the exact command lines it would run, and run nothing.
        #[arg(long, conflicts_with_all = ["detach", "service"])]
        print_command: bool,
        /// Print a systemd unit (Linux) or launchd agent (macOS) that runs `misaka mining run`.
        #[arg(long, conflicts_with = "detach")]
        service: bool,
    },
    /// Stop mining — refused while this node still has claims to defend, unless --drain or --force.
    Stop {
        #[command(flatten)]
        profile: ProfileArgs,
        /// Stop drawing now, keep serving, and exit when the last claim is final or voided.
        #[arg(long, conflicts_with = "force")]
        drain: bool,
        /// Stop now, whatever the claims in flight cost.
        #[arg(long)]
        force: bool,
        /// Seconds kaspad gets to stop before it is killed (default: mining.toml's, else 240).
        #[arg(long, value_name = "SECS")]
        grace: Option<u64>,
    },
    /// The supervisor itself, in the foreground and without a terminal: what a service manager
    /// runs (`misaka mining start --service` prints the unit).
    Run {
        #[command(flatten)]
        profile: ProfileArgs,
        /// Run the node as a panel only (what `misaka verifier start --detach` relaunches).
        #[arg(long, hide = true)]
        verifier: bool,
    },
}

impl ProfileArgs {
    /// The flags that name this profile again, for a supervisor started in the background or by a
    /// service manager.
    fn relaunch_args(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut push = |flag: &str, v: &Option<String>| {
            if let Some(v) = v {
                out.push(flag.to_string());
                out.push(v.clone());
            }
        };
        push("--config", &self.config.as_ref().map(|c| c.display().to_string()));
        push("--appdir", &self.appdir);
        push("--key-file", &self.key_file);
        push("--bond", &self.bond);
        push("--class", &self.class);
        push("--outbox", &self.outbox);
        out
    }
}

#[derive(Args, Debug)]
struct DoctorArgs {
    /// Only these areas (default: all).
    #[arg(value_enum)]
    areas: Vec<operator::doctor::Area>,
    /// Exit non-zero on a warning, too.
    #[arg(long)]
    strict: bool,
    #[command(flatten)]
    profile: ProfileArgs,
}

#[derive(Subcommand, Debug)]
enum VerifierCmd {
    /// Set this host up as a panel seat: the mining setup's key, bond and artifact steps, and the
    /// classes the bond declares it can judge.
    Setup(SetupCliArgs),
    /// The claims this bond is seated on, and what it owes them.
    Status {
        #[command(flatten)]
        profile: ProfileArgs,
    },
    /// Start mining.toml's node as a panel only: it judges, and draws nothing.
    Start {
        #[command(flatten)]
        profile: ProfileArgs,
        /// Run the supervisor in the background.
        #[arg(long)]
        detach: bool,
        /// Print the exact command line, and run nothing.
        #[arg(long, conflicts_with = "detach")]
        print_command: bool,
    },
    /// Stop it (the same stop as `mining stop`: refused while this bond's own claims need it).
    Stop {
        #[command(flatten)]
        profile: ProfileArgs,
        #[arg(long)]
        force: bool,
    },
}

#[derive(Subcommand, Debug)]
enum ModelCmd {
    /// Every class: name, status, share, budget, prompt lane, market.
    List {
        /// Read only the class table in one session. No registry names or admission verdict.
        #[arg(long)]
        classes_only: bool,
        #[command(flatten)]
        profile: ProfileArgs,
    },
    /// Inspect class and registry records. These records alone do not establish mining authorization.
    Status {
        /// base, a model's name, or a class id (or 8+ hex of one).
        model: String,
        #[command(flatten)]
        profile: ProfileArgs,
    },
    /// Legacy class registration and lane certification. Omit the model to list this build's catalog.
    /// New models require BaseCompatible and an effective MAD2 BFT YES decision (RFC-0007).
    Add {
        /// A catalog model id, or a unique part of one (e.g. graph-v5).
        model: Option<String>,
        /// The model's artifact file (a model that is not derived needs it to register).
        #[arg(long, value_name = "FILE")]
        artifact: Option<String>,
        /// A model this build's catalog does not carry: an ADR-0108 class manifest (inline profile,
        /// canonical job, artifact root). Verified at Full depth first, exactly as `misaka palw
        /// extension submit` verifies it — no new build is needed to add a model.
        #[arg(long, value_name = "FILE", conflicts_with = "model")]
        manifest: Option<std::path::PathBuf>,
        /// Also certify the free-prompt lane.
        #[arg(long)]
        prompt_lane: bool,
        /// The slowest fleet seat's measured replay cost, for the seat-window bound.
        #[arg(long, value_name = "MS")]
        seat_ms_per_position: Option<u64>,
        /// Answer yes to every question (registration, filings).
        #[arg(long)]
        yes: bool,
        /// Do not wait for blocks: say what is pending and exit.
        #[arg(long)]
        no_wait: bool,
        #[command(flatten)]
        sponsor: palw_activation_pool::ListingSponsorArgs,
        /// An IR artifact (PALWTIR1) is registered only with a runtime pack that verifies against it (`--pack`), unless `--skip-pack-verify`.
        /// A catalog model has no pack: the gate does not apply to it.
        #[command(flatten)]
        pack_gate: pack_gate::PackGateFlags,
        /// RFC-0009 A0: print what the registration costs, by payer (carrier fee from the wallet; burn and exposure from
        /// the bond), read from the chain — then stop. Nothing is signed or sent.
        #[arg(long)]
        quote: bool,
        /// RFC-0009 A0: relay the locally signed carrier through these nodes (host:port, comma-separated) instead of the
        /// one --rpc names; no node of your own is needed. A state is believed when --relay-min of them report it.
        #[arg(long, value_delimiter = ',', value_name = "HOST:PORT,...")]
        relay: Vec<String>,
        /// How many relay nodes must accept the carrier and agree on its fate (default: a majority).
        #[arg(long, value_name = "N")]
        relay_min: Option<usize>,
        /// The most the wallet may pay for this registration, in sompi (default: exactly the quoted fee and filings).
        #[arg(long, value_name = "SOMPI")]
        max_fee_sompi: Option<u64>,
        /// RFC-0009 A0, detached signing, step 1: build the registration here and write it UNSIGNED to FILE, then stop. No
        /// key is read and nothing is funded or sent; sign it where the key is (`misaka model sign`), then `misaka model submit`.
        /// Needs --payer-address and at least two nodes (--rpc plus --quote-rpc) that agree on the terms.
        #[arg(long, value_name = "FILE")]
        export_bundle: Option<std::path::PathBuf>,
        /// The bond's public key, hex. Checked against the nodes' report; the nodes' report is used (and labelled
        /// UNVERIFIED_REMOTE_STATE) when absent.
        #[arg(long, value_name = "HEX")]
        owner_pubkey: Option<String>,
        /// The address that pays the carrier's fee. It may belong to another key than the bond's.
        #[arg(long, value_name = "ADDRESS")]
        payer_address: Option<String>,
        /// More nodes to quote from, beside --rpc (host:port, comma-separated): the terms must agree on all of them.
        #[arg(long, value_delimiter = ',', value_name = "HOST:PORT,...")]
        quote_rpc: Vec<String>,
        /// Quote from a single node. Only for a node you run yourself: nothing cross-checks it.
        #[arg(long)]
        allow_single_rpc: bool,
        /// A block hash you trust (a signed checkpoint, or your own node's): the owner bond and its key are then PROVEN against the state
        /// that block commits and the proof travels in the bundle, so an offline signer with the same --pin checks it too.
        #[arg(long, value_name = "BLOCK_HASH")]
        pin: Option<String>,
        /// Sign below VERIFIED_REMOTE: name the class you accept (HEADER_VERIFIED_FORK_CHOICE_UNVERIFIED or UNVERIFIED_REMOTE). A node on
        /// this machine (loopback --rpc) is taken as your own full node (FULL_NODE) and needs no opt-in.
        #[arg(long, value_name = "LABEL")]
        accept_unverified_state: Option<String>,
        #[command(flatten)]
        profile: ProfileArgs,
    },
    /// RFC-0009 A0, detached signing, step 2: re-check an exported registration bundle against YOUR expectations and this
    /// build's own network parameters, then sign it — the bond key signs the registration, the payer key signs the carrier's
    /// funding input (one key or two). Reads no node unless --rpc is given (for the quote's expiry). The seed is read from a
    /// file or stdin only.
    Sign {
        /// The bundle `model add --export-bundle` wrote (or, with --carrier-only, the owner-signed one).
        bundle: std::path::PathBuf,
        /// The bond key's seed file (also the payer's, unless --payer-key-file).
        #[arg(long, value_name = "FILE")]
        key_file: Option<String>,
        /// Read the seed from stdin.
        #[arg(long)]
        key_stdin: bool,
        /// The fee payer's seed file, when the payer is not the bond key.
        #[arg(long, value_name = "FILE")]
        payer_key_file: Option<String>,
        /// Sign only the registration object (the bond key) and write the owner-signed bundle.
        #[arg(long, conflicts_with = "carrier_only")]
        owner_only: bool,
        /// Sign only the carrier's funding input (the payer key) of an owner-signed bundle.
        #[arg(long)]
        carrier_only: bool,
        /// The class you mean to register (128 hex). Required with --yes; otherwise confirmed at the prompt.
        #[arg(long, value_name = "CLASS_ID")]
        expect_class: Option<String>,
        /// The artifact root you mean to register (128 hex).
        #[arg(long, value_name = "ROOT")]
        expect_root: Option<String>,
        /// The owner bond, <txid>:<index>.
        #[arg(long, value_name = "OUTPOINT")]
        expect_owner: Option<String>,
        /// The most the payer may pay, in sompi (default: exactly the bundle's quoted total).
        #[arg(long, value_name = "SOMPI")]
        max_fee_sompi: Option<u64>,
        /// A block hash you trust: the bundle must carry a proof that the owner bond and its key are in the state that block commits, and
        /// the signer checks it offline (without --pin the key is shown as UNVERIFIED_REMOTE_STATE).
        #[arg(long, value_name = "BLOCK_HASH")]
        pin: Option<String>,
        /// The --pin came from your OWN full node (then a pinned proof is VERIFIED_REMOTE; a pin from elsewhere is
        /// HEADER_VERIFIED_FORK_CHOICE_UNVERIFIED).
        #[arg(long, requires = "pin")]
        pin_from_own_node: bool,
        /// Sign below VERIFIED_REMOTE: name the class you accept (HEADER_VERIFIED_FORK_CHOICE_UNVERIFIED or UNVERIFIED_REMOTE).
        #[arg(long, value_name = "LABEL")]
        accept_unverified_state: Option<String>,
        /// Where to write the result (default: next to the bundle).
        #[arg(long, value_name = "FILE")]
        out: Option<std::path::PathBuf>,
        /// Answer yes to the signing question (needs --expect-class, --expect-root and --expect-owner).
        #[arg(long)]
        yes: bool,
    },
    /// RFC-0009 A0, detached signing, step 3: verify a signed registration from its bytes alone and relay it through several
    /// nodes. Sending the same bytes again is idempotent; a second, different carrier for the same class is refused. An ACK is
    /// not inclusion, and an accepted registration is not Active.
    Submit {
        /// The signed file `model sign` wrote.
        signed: std::path::PathBuf,
        /// Relay nodes (host:port, comma-separated). A relay can only forward the bytes: it cannot alter them.
        #[arg(long, value_delimiter = ',', value_name = "HOST:PORT,...", required = true)]
        relay: Vec<String>,
        /// How many relay nodes must accept the carrier and agree on its fate (default: a majority).
        #[arg(long, value_name = "N")]
        relay_min: Option<usize>,
        #[arg(long, value_name = "CLASS_ID")]
        expect_class: Option<String>,
        #[arg(long, value_name = "ROOT")]
        expect_root: Option<String>,
        #[arg(long, value_name = "OUTPOINT")]
        expect_owner: Option<String>,
        /// The most the carrier may cost, in sompi (default: the fee the file declares).
        #[arg(long, value_name = "SOMPI")]
        max_fee_sompi: Option<u64>,
        /// Send even though ANOTHER carrier for this class was sent from here before (a second fee for a registration the
        /// chain refuses as a duplicate if the first folds).
        #[arg(long)]
        allow_duplicate: bool,
        /// Do not wait for the registry: say what is pending and exit.
        #[arg(long)]
        no_wait: bool,
        /// A block hash you trust: once the relays report the registration, also prove it against the state that block commits (a block
        /// before the registration proves absence only).
        #[arg(long, value_name = "BLOCK_HASH")]
        pin: Option<String>,
        /// Answer yes to the relay question.
        #[arg(long)]
        yes: bool,
    },
    /// RFC-0009 stage D: is this registration in the state a block YOU pinned commits? Asks --rpc for the class table's proof and checks it
    /// against the pin; the node's word is not believed. Proven present, proven absent as of the pin, or proven misattributed.
    Verify {
        /// A signed file from `model sign` (or name the registration with --class, --root and --owner).
        signed: Option<std::path::PathBuf>,
        #[arg(long, value_name = "CLASS_ID")]
        class: Option<String>,
        #[arg(long, value_name = "ROOT")]
        root: Option<String>,
        #[arg(long, value_name = "OUTPOINT")]
        owner: Option<String>,
        /// The block hash you trust.
        #[arg(long, value_name = "BLOCK_HASH")]
        pin: String,
    },
    /// Local inspection of an artifact: class id, roots, graph, ctx, CanonicalWork, fit walls. No submit.
    Inspect {
        artifact: std::path::PathBuf,
        #[command(flatten)]
        profile: ProfileArgs,
    },
    /// Check technical compatibility only. A model (a Hugging Face directory, a config.json, a .gguf) is judged
    /// from its HEADERS before any weights are downloaded — convert, register and mine, each ok/blocked/unknown with a
    /// code, the numbers and what exists instead (RFC-0002 Part II §II.2; needs no node). An artifact: would the live
    /// chain's processor admit it (same reason codes). New model admission requires an effective MAD2 BFT YES decision.
    Preflight {
        /// A model, or a registration artifact.
        artifact: std::path::PathBuf,
        #[command(flatten)]
        model: model_preflight::ModelPreflightArgs,
        #[command(flatten)]
        profile: ProfileArgs,
    },
    /// constructed / submitted / accepted / included / folded for a class id, object, or tx.
    Registration {
        id: String,
        #[command(flatten)]
        profile: ProfileArgs,
    },
    /// Possession proofs for a class: expiry, collateral, ready/non-ready reason.
    Readiness {
        class_id: String,
        #[command(flatten)]
        profile: ProfileArgs,
    },
    /// File a FamilyCertified candidate from this build's e2e drill. Not activation, not a fence.
    Certify {
        class_id: String,
        #[arg(long)]
        yes: bool,
        #[command(flatten)]
        profile: ProfileArgs,
    },
    /// A model's market: open it (seed its line up to the least seed).
    #[command(subcommand)]
    Market(MarketCmd),
    /// G14 onboarding P0: the signed registration envelope (tag 108; export unsigned, sign where the key is, file it) and the chain's
    /// conformance record (op 231), re-verified from public material.
    #[command(subcommand)]
    Onboard(OnboardCmd),
    /// Inspect an immutable paid-source contract against caller-pinned route roots.
    #[command(subcommand)]
    Source(SourceCmd),
}

#[derive(Subcommand, Debug)]
enum SourceCmd {
    /// Read the complete authenticated source and fee inventory, including old attempts.
    Inspect {
        #[arg(long, value_name = "CONTEXT_ID")]
        context: String,
        /// Ledger root from the caller's authenticated chain view.
        #[arg(long, value_name = "ROOT")]
        ledger_root: String,
        /// Auxiliary root from the same authenticated chain view.
        #[arg(long, value_name = "ROOT")]
        aux_root: String,
    },
    /// Write the complete op-211 kernel route snapshot `(header, rows)` that offline `palw-class claim-v2 --snapshot`
    /// consumes, after reconstructing it against the caller's pinned roots. The file is not chain authority by itself.
    Snapshot {
        /// Ledger root from the caller's authenticated chain view.
        #[arg(long, value_name = "ROOT")]
        ledger_root: String,
        /// Auxiliary root from the same authenticated chain view.
        #[arg(long, value_name = "ROOT")]
        aux_root: String,
        /// New file (refused if it exists).
        #[arg(long, value_name = "FILE")]
        out: std::path::PathBuf,
    },
    /// Write the canonical PALW state carriage the pinned block's header commits (op 243; the selected parent's post-state) — the
    /// `--carriage` file offline `palw-class panel-lifetime-v2` restores — and print its state root for `--state-root`. The
    /// assembled carriage must restore to exactly the pinned header's committed root; any mismatch writes nothing.
    Carriage {
        /// The pinned block, from the caller's authenticated selected chain.
        #[arg(long, value_name = "BLOCK_HASH")]
        block: String,
        /// Optional ADR-0043 state root the caller already holds; refused unless the carriage restores to it.
        #[arg(long, value_name = "ROOT")]
        state_root: Option<String>,
        /// New file (refused if it exists).
        #[arg(long, value_name = "FILE")]
        out: std::path::PathBuf,
    },
}

#[derive(Subcommand, Debug)]
enum OnboardCmd {
    /// Prepare a signed complete-check bootstrap object from the retained registration and exact public artifact.
    BootstrapPrepare {
        #[arg(value_enum)]
        stage: operator::model_bootstrap::Stage,
        /// Locally retained ClassRegisteredTirV1 object (Borsh); this file does not prove prior inclusion.
        #[arg(long, value_name = "FILE")]
        registration: std::path::PathBuf,
        #[arg(long, value_name = "FILE")]
        artifact: std::path::PathBuf,
        #[arg(long)]
        max_positions: u32,
        #[arg(long)]
        bond: String,
        #[command(flatten)]
        key: KeyArgs,
        #[arg(long, value_name = "FILE")]
        out: std::path::PathBuf,
        /// Maximum existing binding collateral reservation, fixed before preparation.
        #[arg(long)]
        maximum_binding_reservation_sompi: u64,
        /// Maximum existing complete-check bond fee, fixed before preparation.
        #[arg(long)]
        maximum_check_fee_sompi: u64,
        /// Required except artifact-bind: root from the caller's trusted chain view.
        #[arg(long, value_name = "HASH")]
        ledger_root: Option<String>,
        #[arg(long, value_name = "HASH")]
        aux_root: Option<String>,
        #[arg(long, value_name = "DAA")]
        tip_daa: Option<u64>,
        /// Commit stage only: caller-supplied ConformanceCommitmentV1 including provenance/scope/resource roots.
        #[arg(long, value_name = "FILE")]
        commitment_borsh: Option<std::path::PathBuf>,
    },
    /// Exhaustively execute a rooted complete-check attempt and prepare its signed tag-109 post locally.
    CompletePost {
        #[arg(long)]
        class: String,
        /// Ledger root from the caller's trusted chain view, independently of this node's response.
        #[arg(long, value_name = "HASH")]
        ledger_root: String,
        /// Auxiliary root from the same trusted chain view.
        #[arg(long, value_name = "HASH")]
        aux_root: String,
        /// Current DAA from the same trusted chain view; it authenticates the post deadline.
        #[arg(long, value_name = "DAA")]
        tip_daa: u64,
        #[arg(long, value_name = "FILE")]
        artifact: std::path::PathBuf,
        #[arg(long)]
        bond: String,
        #[command(flatten)]
        key: KeyArgs,
        #[arg(long, value_name = "FILE")]
        out: std::path::PathBuf,
    },
    /// Step 1, no key and no node: wrap a registration object (Borsh) in an UNSIGNED tag-108 request for BOND, valid in
    /// [--valid-from, --valid-until] while the chain's fork digest is this build's at --valid-from.
    EnvelopeExport {
        /// The registration object (Borsh), as `misaka palw tir-registration` writes it.
        #[arg(long, value_name = "FILE")]
        registration: std::path::PathBuf,
        /// The registrant bond, <txid>:<index>.
        #[arg(long)]
        bond: String,
        /// The first DAA at which the registration may be accepted; the fork digest is this build's at it (G-RULESET).
        #[arg(long, value_name = "DAA")]
        valid_from: u64,
        /// The last DAA at which the registration may be accepted (G-EXPIRY).
        #[arg(long, value_name = "DAA")]
        valid_until: u64,
        #[arg(long, value_name = "FILE")]
        out: std::path::PathBuf,
    },
    /// Step 2, the key and no node: re-derive the request's message, refuse it unless it is for this build's network and fork
    /// digest, sign it and write the envelope object for `misaka palw submit-object`.
    EnvelopeSign {
        #[arg(long, value_name = "FILE")]
        request: std::path::PathBuf,
        #[command(flatten)]
        key: KeyArgs,
        /// Refuse unless the request names this signer bond.
        #[arg(long)]
        expect_bond: Option<String>,
        #[arg(long, value_name = "FILE")]
        out: std::path::PathBuf,
    },
    /// A class's conformance record as the chain states it (op 231).
    Status {
        #[arg(long)]
        class: String,
    },
    /// Rebuild the conformance verdict from public reads (ops 231, 212) and, with --artifact, re-read every selected leaf.
    Verify {
        #[arg(long)]
        class: String,
        /// The class's artifact (PALWTIR1), from its public source; its inventory must root to the registered artifact root.
        #[arg(long, value_name = "FILE")]
        artifact: Option<std::path::PathBuf>,
        /// Required for complete checks: the ledger root from the caller's trusted chain view.
        #[arg(long, value_name = "HASH")]
        ledger_root: Option<String>,
        /// Required for complete checks: the auxiliary root from the same trusted chain view.
        #[arg(long, value_name = "HASH")]
        aux_root: Option<String>,
        /// Required for complete checks: the current DAA from the same trusted chain view.
        #[arg(long, value_name = "DAA")]
        tip_daa: Option<u64>,
    },
}

#[derive(Subcommand, Debug)]
enum MarketCmd {
    /// Open a model's market: seed its line — the class's founding line unless --line — up to the
    /// least seed, in one payment or instalments, each checked before it is signed.
    Open {
        /// base, a model's name, or a class id (or 8+ hex of one).
        model: String,
        /// Another line of the class (128 hex) instead of its founding line.
        #[arg(long)]
        line: Option<String>,
        /// How much to pay now, in BILI (default: what is still owed).
        #[arg(long, value_name = "BILI")]
        seed: Option<String>,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        no_wait: bool,
        #[command(flatten)]
        profile: ProfileArgs,
    },
}

#[derive(Subcommand, Debug)]
enum PositionCmd {
    /// What this key holds, and what a sell would pay now.
    List {
        /// Another holder (its 128-hex holder id, the unkeyed BLAKE2b-512 of its ML-DSA-87 public
        /// key — not its address payload) instead of the key's own.
        #[arg(long)]
        holder: Option<String>,
        #[command(flatten)]
        profile: ProfileArgs,
    },
    /// What a buy (--msk) or a sell (--positions) would do now.
    Quote {
        /// The line (a class id names its founding line).
        line: String,
        #[arg(long, conflicts_with = "positions")]
        msk: Option<String>,
        #[arg(long)]
        positions: Option<u64>,
        #[command(flatten)]
        profile: ProfileArgs,
    },
    /// Buy positions: the floor is the quote less --slippage (default 1 %). Dry run unless --yes.
    Buy {
        line: String,
        #[arg(long)]
        msk: String,
        #[arg(long, default_value = "1%")]
        slippage: String,
        #[arg(long)]
        yes: bool,
        #[command(flatten)]
        profile: ProfileArgs,
    },
    /// Sell positions: the floor is the quote less --slippage (default 1 %). Dry run unless --yes.
    /// Refused on a chain without the 2026-09-23 audit fence (testnet-11), where the proceeds
    /// would be paid to an output no key can spend, unless --accept-burned-proceeds.
    Sell {
        line: String,
        #[arg(long)]
        positions: u64,
        #[arg(long, default_value = "1%")]
        slippage: String,
        #[arg(long)]
        yes: bool,
        /// Sell anyway on a chain that pays the proceeds to the holder id, which no key can spend:
        /// the proceeds are burned (the 2026-09-23 Position route matrix, P-B4).
        #[arg(long)]
        accept_burned_proceeds: bool,
        #[command(flatten)]
        profile: ProfileArgs,
    },
}

#[derive(Args, Debug)]
struct LogsArgs {
    /// Only these components (default: all of node, gateway, rail).
    #[arg(value_enum)]
    components: Vec<operator::logs::Component>,
    /// Only the lines about this work: 8+ hex of its claim id, or `job:<hex>`.
    #[arg(long, value_name = "ID")]
    work: Option<String>,
    /// Only the `event` lines (one per stage).
    #[arg(long)]
    events: bool,
    /// Keep printing new lines as they are written.
    #[arg(short = 'f', long)]
    follow: bool,
    /// How many of the last lines to show without --work (default 60).
    #[arg(short = 'n', long, default_value_t = 60)]
    lines: usize,
    #[command(flatten)]
    profile: ProfileArgs,
}

#[derive(Subcommand, Debug)]
enum WorkCmd {
    /// Every work this host made: block-lane claims from the node's log, prompt-lane jobs from the outbox.
    List {
        #[command(flatten)]
        profile: ProfileArgs,
    },
    /// One work's path from the request (or the won draw) to the reward. ID: a claim-id prefix
    /// (4+ hex), `job:<hex>`, or any full 128-hex claim id.
    Show {
        id: String,
        #[command(flatten)]
        profile: ProfileArgs,
    },
    /// Why a work stands where it stands, and the next step.
    Why {
        id: String,
        #[command(flatten)]
        profile: ProfileArgs,
    },
}

/// Captures all remaining args verbatim to forward to an underlying binary.
#[derive(Args, Debug)]
struct PassThrough {
    /// Arguments forwarded verbatim to the underlying binary (e.g. `keygen --out k`).
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    args: Vec<String>,
}

#[derive(Subcommand, Debug)]
enum ConfigCmd {
    /// Write a `~/.misaka/config.toml` scaffold for the selected `--network-id`,
    /// with the canonical per-network ports filled in.
    Init {
        /// Overwrite an existing config file instead of refusing.
        #[arg(long)]
        force: bool,
    },
    /// Read the local consensus settings and show the paid registration policy at a candidate DAA.
    ReviewPaidProfile {
        #[arg(long)]
        daa: u64,
    },
    /// Print the effective config (CLI > env > file > default) + the config-file path.
    Show,
}

/// Sign a PREA root call with ML-DSA-87. The secret is never a CLI value.
#[cfg(feature = "prea")]
#[derive(Subcommand, Debug)]
enum PreaCmd {
    /// Sign an executeRoot op (ML-DSA-87, F003 v0x02) → F003 input + calldata.
    SignRoot {
        #[command(flatten)]
        key: KeyArgs,
        /// PQ account (smart-account) address (0x…20 bytes).
        #[arg(long)]
        account: String,
        /// Account version (immutable, bound into the op).
        #[arg(long, default_value_t = 1)]
        version: u64,
        /// Root nonce (must equal the account's current rootNonce).
        #[arg(long)]
        nonce: u64,
        /// validAfter block (inclusive).
        #[arg(long, default_value_t = 0)]
        valid_after: u64,
        /// validUntil block (inclusive).
        #[arg(long)]
        valid_until: u64,
        /// Max relayer fee in wei the op authorizes (0 = none / self-submit).
        #[arg(long, default_value = "0")]
        max_relayer_fee: String,
        /// Target address the account will CALL.
        #[arg(long)]
        to: String,
        /// Native value forwarded to the target, in wei.
        #[arg(long, default_value = "0")]
        value: String,
        /// 0x-hex calldata for the target call.
        #[arg(long, default_value = "0x")]
        calldata: String,
    },
}

/// Key-source flags shared by keyed commands. The secret is loaded only from a
/// permission-checked file or stdin — NEVER as a command-line value.
#[derive(Args, Debug, Clone)]
struct KeyArgs {
    /// Path to a hex 32-byte ML-DSA-87 seed file (perms-checked).
    #[arg(long, env = "MISAKA_KEY_FILE")]
    key_file: Option<String>,
    /// Read the hex seed from stdin instead of a file.
    #[arg(long)]
    key_stdin: bool,
}
impl KeyArgs {
    fn source(&self) -> keys::KeySource {
        keys::KeySource { key_file: self.key_file.clone(), key_stdin: self.key_stdin }
    }
    /// `None` when no key was named — for commands that can read without one.
    fn source_opt(&self) -> Option<keys::KeySource> {
        (self.key_file.is_some() || self.key_stdin).then(|| self.source())
    }
}

#[derive(Subcommand, Debug)]
enum WalletCmd {
    /// Bind a new, separate --writer-state to an existing independent issuer.
    InitializeWriter,
    /// Register or rotate a dedicated EVM key and sign ordinary calls.
    #[cfg(unix)]
    #[command(subcommand)]
    Falcon(paid_submission::falcon::Command),
    /// Inspect or fund a native-only account on an isolated paid genesis.
    #[cfg(all(unix, feature = "paid-devnet"))]
    #[command(subcommand)]
    NativePq(paid_submission::falcon::native::Command),
    /// Prepare or assemble an offline native account policy change.
    #[command(subcommand)]
    Auth(wallet_auth::AuthCmd),
    /// UTXO-set operations (list / consolidate).
    #[command(subcommand)]
    Utxo(UtxoCmd),
    /// Quote a native send from public inputs, without opening a key or signing.
    QuoteSend {
        #[arg(long)]
        from: String,
        #[arg(long)]
        to: String,
        /// Amount in BILI (decimal).
        #[arg(long)]
        amount: String,
        /// Spend only this wallet outpoint (txid:index). Use --amount all for zero change.
        #[arg(long)]
        outpoint: Option<String>,
        /// Previously reviewed fee limit; the quote does not authorize a spend.
        #[arg(long)]
        maximum_fee_sompi: u64,
        #[arg(long)]
        coinbase_only: bool,
        /// New immutable quote file; existing files are never overwritten.
        #[arg(long)]
        out: std::path::PathBuf,
    },
    /// Inspect a retained ordinary payment without opening a key or submitting it.
    #[cfg(unix)]
    PaymentReceipt {
        /// Private journal of the original send.
        #[arg(long, required_unless_present = "operation_id", conflicts_with = "operation_id")]
        signing_journal: Option<std::path::PathBuf>,
        /// Operation ID for the default per-user journal.
        #[arg(long)]
        operation_id: Option<Hash64>,
        /// Persist the selected observation for a later withdrawal comparison.
        #[arg(long)]
        remember: bool,
    },
    /// Send BILI to a recipient (dry-run unless --yes).
    Send {
        /// Recipient address (must match --network).
        #[arg(long)]
        to: String,
        /// Amount in BILI (decimal, e.g. 10.5).
        #[arg(long)]
        amount: String,
        /// Use the single input in the reviewed quote. Use --amount all for zero change.
        #[arg(long, requires = "quote")]
        outpoint: Option<String>,
        /// Actually broadcast (otherwise a dry-run preview).
        #[arg(long)]
        yes: bool,
        /// Private directory per payment. Required for --outpoint. On Unix an unquoted send without
        /// a directory reuses the same payment for matching payer, recipient, amount and coinbase mode.
        /// Use a new directory or fresh quote only for a distinct intentional payment.
        #[arg(long, requires = "yes")]
        signing_journal: Option<std::path::PathBuf>,
        /// Bind the send to a fresh unsigned quote, including exact inputs and fee limit.
        #[arg(long)]
        quote: Option<std::path::PathBuf>,
        /// Select ONLY settled coinbase UTXOs — never a carrier change or fee float. For a
        /// producer/panel wallet whose reservations another node holds (the RPC this CLI asks
        /// only knows its OWN node's reserved outpoints), largest-first selection reaches for a
        /// foreign panel's float; this keeps the spend to mining rewards alone.
        #[arg(long)]
        coinbase_only: bool,
        #[command(flatten)]
        key: KeyArgs,
    },
}

/// `palw extension verify --depth` (ADR-0108 Decision 3).
#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
enum ExtensionDepthArg {
    /// Canonical form, bounds, the id, the kind's identity recomputed from what is inline.
    Structural,
    /// The declared vectors re-run with this build.
    Vectors,
    /// The chain's own computation over the bytes this machine holds.
    Full,
}

impl ExtensionDepthArg {
    fn depth(self) -> misaka_palw_extension::PalwExtensionDepthV1 {
        match self {
            Self::Structural => misaka_palw_extension::PalwExtensionDepthV1::Structural,
            Self::Vectors => misaka_palw_extension::PalwExtensionDepthV1::Vectors,
            Self::Full => misaka_palw_extension::PalwExtensionDepthV1::Full,
        }
    }
}

/// **ADR-0108: an extension is a manifest the verifier recomputes.** One manifest in; one of
/// three tiers out — expressible now, a node extension, or a ruleset change — or refused by the
/// field's name. A receipt is evidence of one reproduction and never a vote.
#[derive(Subcommand, Debug)]
enum ExtensionCmd {
    /// What it is, its id, its tier by structure alone (offline, at the genesis shape).
    Inspect {
        manifest: std::path::PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Recompute the manifest at a depth; write a receipt with --receipt-out (signed with --key-file).
    Verify {
        manifest: std::path::PathBuf,
        #[arg(long, value_enum, default_value_t = ExtensionDepthArg::Vectors)]
        depth: ExtensionDepthArg,
        /// Write a `misaka-palw/extension-receipt/v1` here — canonical JSON, signed if a key is given.
        #[arg(long)]
        receipt_out: Option<std::path::PathBuf>,
        #[command(flatten)]
        key: KeyArgs,
        #[arg(long)]
        json: bool,
    },
    /// Verify at Full, plus the chain's shape at the node's DAA: the object, its cost, and the
    /// refusal it would meet — before any fee. Registration terms are the genesis terms (§8).
    Preflight {
        manifest: std::path::PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Build the EXISTING object and file it (dry-run unless --yes). A class becomes a
    /// `ClassRegistered` signed by this key, which must be the bond's (`--bond txid:index`); a
    /// certification files its object; a transformer and a ruleset candidate have nothing to file.
    Submit {
        manifest: std::path::PathBuf,
        #[command(flatten)]
        key: KeyArgs,
        /// The registrant's producer bond (`txid:index`) — required for a class.
        #[arg(long)]
        bond: Option<String>,
        /// Actually broadcast (otherwise a dry-run preview).
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        json: bool,
        /// A class registration's sponsor (the Activation Pool's P4).
        #[command(flatten)]
        sponsor: palw_activation_pool::ListingSponsorArgs,
    },
    /// One receipt: its canonical form, its id, its signature, and the ruleset it was made on
    /// against this build's (SA-3). With --manifest, it must be about that manifest.
    ReceiptVerify {
        receipt: std::path::PathBuf,
        #[arg(long)]
        manifest: Option<std::path::PathBuf>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand, Debug)]
enum PalwPanelCmd {
    /// Declare this bond for a class. The artifact path is what `verifier start` must load.
    Join {
        #[command(flatten)]
        key: KeyArgs,
        /// Bond outpoint `<txid>:<index>`. Optional when this key holds exactly one.
        #[arg(long)]
        bond: Option<String>,
        /// Class id (128-hex) or `QWEN36`.
        #[arg(long)]
        class: String,
        /// Converted artifact this node will serve. Join does not load it; `verifier start` does.
        #[arg(long)]
        artifact: std::path::PathBuf,
        /// Submit the capability declaration.
        #[arg(long)]
        yes: bool,
    },
    /// Withdraw this bond from a class (replaces the declared set without it).
    Leave {
        #[command(flatten)]
        key: KeyArgs,
        #[arg(long)]
        bond: Option<String>,
        #[arg(long)]
        class: String,
        #[arg(long)]
        yes: bool,
    },
    /// This node's local panel state: artifact, working set, replay, bond, proof, hold reason.
    Status {
        #[arg(long)]
        class: Option<String>,
    },
    /// Chain facts only: bonded seats, ready seats, selected, receipts. No artifact-loaded.
    List {
        #[arg(long)]
        class: Option<String>,
    },
    /// Per-claim panel assignment: full seat, partial segments, receipts, coverage, deadline.
    Assignments {
        #[arg(long)]
        claim: Option<String>,
    },
    /// Show whether a possession proof is due / accepted. The running panel submits it.
    #[command(subcommand)]
    Readiness(PalwPanelReadinessCmd),
}

#[derive(Subcommand, Debug)]
enum PalwPanelReadinessCmd {
    Prove {
        #[arg(long)]
        class: String,
        #[arg(long)]
        bond: String,
    },
}

#[derive(Subcommand, Debug)]
enum PalwCmd {
    /// Prepare and verify an unsigned external lock or look up its selected reservation.
    #[cfg(all(unix, feature = "paid-devnet"))]
    #[command(subcommand)]
    MarketLock(market_lock::Command),
    /// V2 LMC funding lock and protected payout under an explicitly adopted P2 policy.
    #[cfg(unix)]
    #[command(subcommand)]
    MarketPayout(market_payout::Command),
    /// Inspect a saved receipt, optionally checking an isolated P2 receiver and ledger. Never dispatches.
    #[cfg(unix)]
    DeliveryReceipt(market_payout::DeliveryReceipt),
    /// Enroll cooperating signer homes in a private POSIX reservation book. Offline.
    #[cfg(unix)]
    #[command(subcommand)]
    PaymentBook(paid_submission::PaymentBook),
    /// Encode, prepare or inspect public Court, P2 and Minimal GC2 activation inputs offline.
    #[command(subcommand)]
    Gc2Activation(public_gc2::PublicGc2Cmd),
    /// Prepare or inspect a new capacity contract without activating or signing it.
    #[command(subcommand)]
    Gc2Capacity(gc2_capacity::Gc2CapacityCmd),
    /// RFC-0051 unsigned Open quote and accepted Open/Part/Finish status.
    #[command(subcommand)]
    TokenizerRegistration(palw_tokenizer_registration::TokenizerRegistrationCmd),
    /// ADR-0108: verify, preflight, submit and receipt an extension manifest.
    #[command(subcommand)]
    Extension(ExtensionCmd),
    /// ADR-0125: the execution lane as the node holds it — the stage table, the round's permits,
    /// the span's schedule and accepted permits, and the finals toward the schedule two spans on.
    RoundLane {
        /// Only the permits of this bond (`txid:index`) in the human view.
        #[arg(long)]
        bond: Option<String>,
    },
    /// ADR-0127: whether what the chain accepted at a DAA score is settled, and its settlement depth
    /// — counted in settled PALW anchors (blocks whose PALW claim reached Final), never in blocks.
    /// Execution and heartbeat blocks add no anchor, however many there are.
    /// ADR-0131: what each class is paid per unit of the compute it ran — today's leaf basis and
    /// the economic-compute bases side by side, `F` (per Final compute), `A` (per attempted compute,
    /// draws and voided claims included), the panel's rate per verification, and the gap between the
    /// model classes. Read from the node's state (`getPalwClassEconomics`); a shadow, not a rule.
    Economics {},
    /// ADR-0135: the permissionless model registry — each class's lifecycle state, the profile
    /// derived from its graph, the seats ready for it and every seat's possession proof. Read from
    /// the node's state (`getPalwModelRegistry`); dormant until the registry fence is scheduled.
    Registry {},
    /// Panel participation and observability: join/leave, local status, chain seats, assignments.
    /// Seat counts stay distinct — bonded / ready / selected / valid receipts.
    #[command(subcommand)]
    Panel(PalwPanelCmd),
    /// **PanelDa disclosure duty (ADR-0206)**: `status <CLAIM>` (op 227 view) and `disclose` (tag 233, dry-run unless --submit).
    #[command(subcommand, name = "panel-da")]
    PanelDa(palw_panel_da::PanelDaCmd),
    /// **A kernel job, text in and text out (lane J1)**: `post` (dry run unless --yes), `status <JOB>`, `result <JOB>`.
    #[command(subcommand)]
    Job(palw_job::JobCmd),
    /// **The kernel classes** (op 227 view `kernel-classes`): class id, root, tier, attested, token bound.
    Classes {
        #[arg(long)]
        json: bool,
    },
    Settlement {
        /// The DAA score of the block that accepted the transaction (an output's block DAA score, as
        /// `misaka wallet utxo list` prints it).
        #[arg(long, value_name = "DAA")]
        daa: u64,
        /// Exit 0 only once settled at least this many anchors deep, and 7 (pending) until then —
        /// for scripts and exchanges that wait on a payment. The depth counts settled PALW anchors,
        /// not blocks; larger payments should wait for more anchors.
        #[arg(long, value_name = "N")]
        min_depth: Option<u64>,
    },
    /// **ADR-0152: where a vested reward stands** (testnet-12). A Final's reward is named in a
    /// vesting row, matures on the DAA clock and the second clock's licences, latches, waits its
    /// turn, moves into the payout queue and is minted by the next coinbase — or burns if convicted
    /// first. Name a bond (its rows as producer or seat, its reporter rewards, and whether B-3 holds
    /// its collateral), a payout address, or a claim; none prints the chain's totals and the head of
    /// the queue. Read-only (`getPalwRewardVesting`, op 241: a node built before it drops the connection).
    #[command(group(clap::ArgGroup::new("vesting_payee").multiple(false).args(["bond", "address", "claim"])))]
    Vesting {
        /// The bond, `<txid>:<index>`.
        #[arg(long, value_name = "TXID:INDEX")]
        bond: Option<String>,
        /// A payout address: every row leg and reporter reward paid there.
        #[arg(long, value_name = "ADDRESS")]
        address: Option<String>,
        /// A 128-hex claim id.
        #[arg(long, value_name = "CLAIM_ID")]
        claim: Option<String>,
        /// At most this many rows (0: the node's cap, 500).
        #[arg(long, default_value_t = 0)]
        limit: u32,
        /// Resume after a previous answer's cursor (`<expiry_daa>:<claim_id>`).
        #[arg(long, value_name = "CURSOR")]
        after: Option<String>,
        /// Resume the additional executor funds using `execNextAfter`.
        #[arg(long, value_name = "CURSOR")]
        exec_after: Option<String>,
        /// JSON output (`--output json` does the same).
        #[arg(long)]
        json: bool,
    },
    /// **ADR-0160: the capacity shadow** — what the capacity formulas would reserve, weigh and allow
    /// on this chain per ramp step, next to today's values (fork weight under J-1, a 13k bond's
    /// claims, seat capacity, licence queue, attribution). Node-only, no rule reads it. Read-only
    /// (`getPalwCapacityShadow`, op 201: a node built before it drops the connection).
    CapacityShadow(palw_capacity_shadow::CapacityShadowArgs),
    /// **A kernel route claim's prosecution, for an outside filer's reward check** (lane UX-B): whether the claim is convicted, the
    /// reservation a conviction slashes, the reporter share and whether the bounty was credited. Read from the route's rooted rows
    /// (`getPalwKernelRows`, op 211; no new op). Read-only.
    ProsecutionStatus {
        /// 128-hex kernel claim id.
        #[arg(value_name = "CLAIM_ID")]
        claim: String,
        #[arg(long)]
        json: bool,
    },
    /// **One claim, everything a user follows it by** (`getPalwClaimDetail`, op 225): phase and the DAA it ends by itself, Gate C
    /// certification (Final is not SecurityCertified), accusation pending, receipt pause, court clocks (notice 3,120 / hard 10,000 /
    /// per-turn), dispute record, DA and court sessions. Read-only; a node built before op 225 drops the connection (exit 36).
    ClaimDetail {
        /// 128-hex claim id.
        #[arg(value_name = "CLAIM_ID")]
        claim: String,
        /// JSON output (`--output json` does the same).
        #[arg(long)]
        json: bool,
    },
    /// **A claim's lifecycle** (op 227 `getPalwFenceSchedule`, view kind `claim-lifecycle`): Final, SecurityCertified, held or voided, each
    /// with its typed code AND a plain reason; a legacy contract’s Gate C draw (approvals of k, m drawn, negatives, veto), its deadline and the held
    /// reward; whether a new attempt of the claim's class would be refused now (e.g. `G14_ROUTE_ABSENT`). Takes a chain claim id or
    /// a kernel-route claim id. Read-only; a node built before the view kinds refuses the request.
    Lifecycle {
        /// 128-hex claim id (chain or kernel route).
        #[arg(value_name = "CLAIM_ID")]
        claim: String,
        #[arg(long)]
        json: bool,
    },
    /// Read the native natural-target window or an immutable retained snapshot at an exact selected parent.
    NaturalTarget {
        #[arg(long, value_name = "BLOCK_HASH")]
        pinned_block: Hash64,
        #[arg(long, value_name = "SNAPSHOT_ID")]
        snapshot: Option<Hash64>,
        #[arg(long)]
        json: bool,
    },
    /// Quote the model target and maximum CCU reward from a native StaticJobV1 Borsh file. Read-only and unsigned.
    QuoteJobEconomics {
        #[arg(long, value_name = "BLOCK_HASH")]
        pinned_block: Hash64,
        #[arg(long, value_name = "STATIC_JOB_BORSH")]
        job: std::path::PathBuf,
        #[arg(long, value_name = "POSITIVE_INTEGER")]
        maximum_ccu: u128,
        #[arg(long)]
        json: bool,
    },
    /// Prepare an unsigned v2 JobOffer with the native fixed candidate snapshot. Creates a new file.
    PrepareReviewJob {
        #[arg(long, value_name = "BLOCK_HASH")]
        pinned_block: Hash64,
        #[arg(long, value_name = "DRAFT_JOB_OFFER_BORSH")]
        offer: std::path::PathBuf,
        #[arg(long, value_name = "NEW_JOB_OFFER_BORSH")]
        out: std::path::PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Project the original cold review windows and check an optional local delivery plan. Read-only.
    ReviewJobDelivery(minimal_services::DeliveryArgs),
    /// Follow the original Job in the parent state committed by this selected block. Read-only.
    ReviewJobStatus {
        #[arg(long, value_name = "COMMITTING_BLOCK_HASH")]
        pinned_block: Hash64,
        #[arg(long, value_name = "PREPARED_JOB_OFFER_BORSH")]
        offer: std::path::PathBuf,
        /// Read the existing metered artifact inventory for this exact accepted offer.
        #[arg(long, value_name = "FILE")]
        artifact_delivery_plan: Option<std::path::PathBuf>,
        /// Original resident Job booking with its Unix schedule. Pin the EXEC close child.
        #[arg(long, value_name = "FILE", conflicts_with = "artifact_delivery_plan")]
        resident_delivery_plan: Option<std::path::PathBuf>,
        /// Local reader number from the selected replay. Omit for the producer.
        #[arg(long, requires = "resident_delivery_plan")]
        delivery_reader: Option<u32>,
        /// The optional kernel pin originally passed to palw-evidence artifact-fetch.
        #[arg(long)]
        artifact_kernel_root: Option<Hash64>,
        /// Optional complete set from review-job-delivery. Read only, including after expiry.
        #[command(flatten)]
        external: minimal_services::DeliveryObservation,
        /// Also match the original signed packet and its completed local delivery journal.
        #[arg(long, requires = "delivery_site")]
        delivery_packet: Option<std::path::PathBuf>,
        #[arg(long)]
        json: bool,
    },
    /// Sign an explicit native common Panel enrollment and save its ordinary carrier. Submit only with --submit.
    MinimalOperator(minimal_services::OperatorArgs),
    /// Prepare, sign and inspect finite resident worker and payer authority.
    ResidentAuthority(minimal_services::AuthorityArgs),
    /// Sign the prepared v2 Job with owner, native reward owner and payer consents; save its ordinary carrier.
    SignReviewJob(minimal_services::JobArgs),
    /// Restore a missing service packet from its completed local journal. Never submit or recreate a dispatch grant.
    #[cfg(unix)]
    RestoreServicePacket {
        /// Original output path next to the .job-signatures directory.
        #[arg(long)]
        packet: std::path::PathBuf,
    },
    /// Reconcile a saved v2 Job or operator packet without opening a key.
    #[cfg(unix)]
    ServiceReceipt {
        #[arg(long)]
        packet: std::path::PathBuf,
        /// Store only the checked acceptance cursor for the next comparison.
        #[arg(long)]
        remember: bool,
    },
    /// Inspect one earned fixed service-payment instruction at a pinned parent. Read-only.
    ReviewFee(minimal_services::QuoteArgs),
    /// Page native successful allocations whose fixed service fee has not been paid. Read-only.
    PendingReviewFees(minimal_services::PendingArgs),
    /// Historical model-tier records (op 227). Shows the original coefficient, source and aggregate cap.
    /// Under RFC-0016, all admitted models have coefficient 1.0.
    ModelTier {
        /// One class (128 hex); every class when omitted.
        #[arg(long)]
        class: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Inspect a page of selected Court material obligations and shared references.
    Gc2Materials {
        /// Use nextPinned from the previous page to require the same tip, generation and import epoch.
        /// The legacy next cursor checks only the tip and is for single-page inspection.
        #[arg(long)]
        cursor: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Show GC2 checkpoint, pruning progress and recovery conditions (read-only).
    Gc2Sync {
        /// Last local startup sample before RPC, from the node's data/consensus directory.
        #[arg(long, value_name = "DIR", requires = "manifest_sha256", conflicts_with = "compare_archival")]
        startup_dir: Option<std::path::PathBuf>,
        /// Digest from the operator's independent adoption record.
        #[arg(long, requires = "startup_dir")]
        manifest_sha256: Option<String>,
        /// Compare this pruned node with an archival gc2-sync --json observation.
        #[arg(long, value_name = "FILE")]
        compare_archival: Option<std::path::PathBuf>,
        #[arg(long)]
        json: bool,
    },
    /// **What is armed** (op 227 view `arming`): each G14 route family armed for a claim accepted now (unframed / framed with TFP1),
    /// the historical Gate C fence and m/k, and the pinned arming records and typed waivers (a waiver is never a pass). Read-only.
    Arming {
        #[arg(long)]
        json: bool,
    },
    /// **The bond budget** (op 227 views; the readers design ops 250–253 named): `--bond` a bond's caps, window and open claims;
    /// `--claim` a claim's reservation and consumption; `--model [ID]` the model allocation with each model's tier and c (every model
    /// when no id); `--assignment` a bond's capital assignment. Shows "fence dormant" until the budget fence is armed. Read-only.
    #[command(group(clap::ArgGroup::new("budget_target").required(true).args(["bond", "claim", "model", "assignment"])))]
    Budget {
        /// Bond outpoint `<txid>:<index>` (view `bond-budget`).
        #[arg(long)]
        bond: Option<String>,
        /// 128-hex claim id (view `claim-budget`).
        #[arg(long)]
        claim: Option<String>,
        /// 128-hex model id, or nothing for every model row (view `model-allocation`).
        #[arg(long, num_args = 0..=1, value_name = "MODEL_ID")]
        model: Option<Option<String>>,
        /// Bond outpoint `<txid>:<index>` (view `capital-assignment`).
        #[arg(long, value_name = "TXID:INDEX")]
        assignment: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// **Explain a refusal or outcome code** (offline): `G14_ROUTE_ABSENT`, `G14_JOB_VERSION_UNJUDGEABLE`, a Gate C state such as
    /// `pending` / `not-certified`, a void reason such as `panel_da_disclosure_default`. Every code when none is named.
    Explain {
        #[arg(value_name = "CODE")]
        code: Option<String>,
    },
    /// Save, restore or explicitly retire one Claim's local Court archive.
    #[cfg(unix)]
    CourtArchive(court_archive::Args),
    /// Serve a GC2 Original, verify it temporarily, or retire an existing legacy copy.
    #[cfg(unix)]
    TraceCache(paid_submission::trace_cache::Args),
    /// **The court around a claim or one session** (`getPalwCourtState`, op 226): each session's ladder turn, per-turn deadline and
    /// backstop, the DA sessions, the dispute record and the claim's court clocks. Read-only.
    #[command(group(clap::ArgGroup::new("court_target").required(true).args(["claim", "session"])))]
    CourtState {
        /// 128-hex claim id: every court session on it.
        #[arg(long)]
        claim: Option<String>,
        /// 128-hex court session id.
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// **One bond** (`getPalwBondDetail`, op 228): collateral net of slashes, status, reserved exposure, live slashable locks (what
    /// `bond retire` waits for), live claims as executor and seat, dispute reservations, court sessions it prosecutes. Read-only.
    BondDetail {
        /// The bond outpoint, `<txid>:<index>`.
        #[arg(value_name = "TXID:INDEX")]
        bond: String,
        #[arg(long)]
        json: bool,
    },
    /// **Every PALW fence on the node's ruleset** (`getPalwFenceSchedule`, op 227): its height, whether it is armed at the virtual
    /// DAA, and the release lists (full activation, int-13, post-launch …) with their adopted heights ("not adopted" = dormant).
    Fences {
        /// Only the fences armed now.
        #[arg(long)]
        armed_only: bool,
        /// Only one release list's members (`fullActivation`, `int13`, `postLaunchV1` …).
        #[arg(long, value_name = "LIST")]
        list: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// **PALW at a glance**: fences armed, the full-activation state, the values consensus holds typed-missing, and with `--bond`
    /// that bond's standing. Read-only.
    Status {
        /// Also show this bond, `<txid>:<index>`.
        #[arg(long, value_name = "TXID:INDEX")]
        bond: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// **The values consensus holds typed-missing** (fee schedules, budgets): which interactions cannot proceed until a reviewed
    /// change adopts them. Read from this build's consensus code; no node is contacted.
    NotAdopted {
        #[arg(long)]
        json: bool,
    },
    /// **Decode an object file offline**: tag, variant, owning fence, whether it may ride a carrier, and whether its kind is in force
    /// on `--network`'s ruleset at `--at-daa`. Stateless checks only; nothing is contacted or signed.
    ObjectShow {
        /// The borsh `PalwConsensusObjectV2` file.
        #[arg(long)]
        object: std::path::PathBuf,
        /// The DAA the fence check is made at (default: far future — "will it ever be read on this ruleset").
        #[arg(long)]
        at_daa: Option<u64>,
        #[arg(long)]
        json: bool,
    },
    /// **Build and sign a PALW object** (writes a file; nothing is submitted). File it with `misaka palw submit-object --object <f>`
    /// (dry-run unless `--submit`). Builders whose interaction needs a typed-missing value refuse (exit 10) and name the value.
    #[command(subcommand)]
    Build(palw_user::BuildCmd),
    /// **RFC-0010: the permissionless Panel's observation** — a V3-rule claim's seal, snapshot, certified-beacon state,
    /// assignment, retries and terminal reason, and the engine's overview. Read-only (`getPalwPanelV3Status`, op 220: a node
    /// built before it drops the connection). On today's chain no beacon source is approved: `BEACON_UNAVAILABLE`.
    PanelV3(palw_panel_v3::PanelV3Args),
    /// **RFC-0008 PAV3: a prospective native material session** (`MonetaryMaterialEnrolledV1` with `native_session`) —
    /// draft it from a JSON spec, sign it as the sponsor and each provider (offline), seal the borsh object. Nothing is
    /// submitted: file it with `misaka palw submit-object --object <out> --yes`.
    #[command(subcommand)]
    MaterialSession(palw_material_session::MaterialSessionCmd),
    /// Prepare original GC2 PLAN2 terms, collect five approvals and seal its native payload.
    #[cfg(unix)]
    #[command(subcommand)]
    Gc2Plan(paid_submission::gc2_plan::Gc2PlanCmd),
    /// Fund a signed PLAN3, collect eight independent DEAL2 approvals, and submit its paid admission.
    #[cfg(unix)]
    Gc2Deal(paid_submission::gc2_deal::Args),
    /// Review, independently sign and fund a prospective isolated common Panel enrollment.
    #[cfg(unix)]
    #[command(subcommand)]
    Gc2Panel(paid_submission::gc2_panel::Cmd),
    /// Review selected GC2 Court records. Funding needs a separate exact grant and journal.
    #[cfg(unix)]
    Gc2Court(paid_submission::gc2_court::Args),
    /// Apply a single private Case grant on paid Devnet. Retain the journal after a branch change.
    #[cfg(unix)]
    SourcePayment(paid_submission::source_payment::Args),
    /// Quote a cancelled or expired unused Assignment at the committed parent. No signing or payment.
    #[cfg(unix)]
    AssignmentRefundQuote(paid_submission::source_payment::assignment::Args),
    /// Inspect one page of pending provider storage reservations on the selected GC2 Court ledger.
    #[cfg(unix)]
    Gc2CourtStorage(paid_submission::gc2_court::storage::Args),
    /// Submit a free-prompt commitment built by `misaka-palw-fp-rail` (dry-run unless --yes).
    FpSubmit {
        /// The rail's `*.commitment-tx.borsh`.
        #[arg(long)]
        tx: std::path::PathBuf,
        /// Actually broadcast (otherwise a dry-run preview).
        #[arg(long)]
        yes: bool,
        /// Also write the claim's data-availability material (`<claim-id>.material`, the FPM1
        /// job+prompt payload) into this directory. Point it at a producer node's
        /// `palw-retention/` and that node's re-broadcast loop serves the panel; without the
        /// material no seat can replay the job, and an Unavailable quorum DEFAULTS the executor.
        #[arg(long)]
        material_out: Option<std::path::PathBuf>,
        /// The executor's CAPTURE for this claim — the family material the worker retained
        /// (`material.bin` under its `--trace-out`). With it, `--material-out` writes an `FPC1`
        /// payload (job + prompt + capture) instead of the question-only `FPM1`, and a seat can
        /// verify the claim from the bytes instead of re-running it, and a court can try it
        /// (ADR-0073 Decision 1a). Requires `--material-out`.
        #[arg(long, requires = "material_out")]
        capture: Option<std::path::PathBuf>,
        /// ADR-0078 Decision 6: put this claim's canonical DSL under the data-availability
        /// obligation — the gateway's `<job>.dsl-payload.fpd1`, staged as `<claim-id>.dsl` beside
        /// the material so the node serves it on request. Off unless given: the DSL is the
        /// answer to the person's prompt. Requires `--material-out`.
        #[arg(long, requires = "material_out")]
        dsl_payload: Option<std::path::PathBuf>,
    },
    /// Sign consent to receive a share of user trading fees on one pinned proposal.
    HfConsent {
        #[command(flatten)]
        key: KeyArgs,
        #[arg(long)]
        repo: String,
        #[arg(long)]
        revision: String,
        #[arg(long)]
        proposal: std::path::PathBuf,
        /// SHA3-512 of the original publisher's .llmarket/developer.json.
        #[arg(long)]
        evidence: String,
        #[arg(long)]
        out: std::path::PathBuf,
    },
    /// Sign a pinned HF candidate for MAD2. BFT YES installs it without a second submission.
    HfProposal {
        #[command(flatten)]
        key: KeyArgs,
        #[arg(long)]
        artifact: std::path::PathBuf,
        #[arg(long)]
        parent: Option<std::path::PathBuf>,
        /// https://huggingface.co/owner/repository
        #[arg(long)]
        repo: String,
        /// Full lowercase commit ID, never a branch or tag.
        #[arg(long)]
        revision: String,
        /// Borsh AdmissionProposal with registration_ref zeroed.
        #[arg(long)]
        proposal: std::path::PathBuf,
        /// Optional binary proof from hf-consent. Omit for an explicit no-share application.
        #[arg(long)]
        developer_consent: Option<std::path::PathBuf>,
        /// Native MAD2 candidate JSON.
        #[arg(long)]
        out: std::path::PathBuf,
        #[arg(long)]
        model_id: Option<String>,
        #[command(flatten)]
        pack_gate: pack_gate::PackGateFlags,
        #[arg(long, value_name = "LABEL")]
        accept_unverified_state: Option<String>,
    },
    /// Legacy bonded registration. Disabled on HF-only networks.
    TirRegistration {
        #[command(flatten)]
        key: KeyArgs,
        /// The IR class artifact (a PALWTIR1 container with a declared layout) — or, with --parent, a
        /// composite candidate's adapter section (PALWTIRS, `palw-class composite --section-out`).
        #[arg(long)]
        artifact: std::path::PathBuf,
        /// RFC-0004 (§6.3): the parent's PALWTIR1 container, when --artifact is a candidate's adapter
        /// section. The class registered is the candidate's — its id over the COMPOSITE artifact root
        /// (parent class, parent root, adapter root, P) — which `CandidateSubmitted` then names.
        #[arg(long)]
        parent: Option<std::path::PathBuf>,
        /// Legacy registrant bond, <txid>:<index>.
        #[arg(long)]
        bond: String,
        /// Where to write the borsh `PalwConsensusObjectV2`.
        #[arg(long)]
        out: std::path::PathBuf,
        /// The class's model id, when the artifact declares more than one class.
        #[arg(long)]
        model_id: Option<String>,
        /// A registration needs a runtime pack that verifies against the artifact (`--pack`), unless `--skip-pack-verify`.
        #[command(flatten)]
        pack_gate: pack_gate::PackGateFlags,
        /// Sign below VERIFIED_REMOTE (the terms are the node's word; a node on this machine is your own full node): name the class.
        #[arg(long, value_name = "LABEL")]
        accept_unverified_state: Option<String>,
        /// Write the object even though the node's class rows already hold this class (DUPLICATE_CLASS).
        #[arg(long)]
        allow_duplicate: bool,
    },
    /// **Write a signed generative class registration** (RFC-0003: `ClassRegisteredGenV1`) for a PALWTIR2
    /// artifact (`palw-class declare-layout`'s container for a pipeline class), at the connected chain's live
    /// pricing (`getPalwRegistrationTerms`), weightless, the registrant bond named by `--bond` and signed with this
    /// key under the chain's own domain. Nothing is submitted: file it with `misaka palw submit-object --object
    /// <out> --yes`.
    GenRegistration {
        #[command(flatten)]
        key: KeyArgs,
        /// The pipeline class artifact (a PALWTIR2 container with a declared class).
        #[arg(long)]
        artifact: std::path::PathBuf,
        /// The registrant bond, `<txid>:<index>` (its key is the one --key-file names).
        #[arg(long)]
        bond: String,
        /// Where to write the borsh `PalwConsensusObjectV2`.
        #[arg(long)]
        out: std::path::PathBuf,
        /// The class's model id, when the artifact declares one to check against.
        #[arg(long)]
        model_id: Option<String>,
    },
    /// **Run a tensor job and write its claim** (RFC-0003): the job in `--request` (JSON: profile, anchor, nonce,
    /// seed, ids, steps…) is run on this machine over the PALWTIR2 class in `--artifact` — the worker a seat
    /// replays with — and the signed commitment transaction (`<claim>.commitment-tx.borsh`, funded from this key)
    /// and the claim's material (`<claim>.material`, the capture served as `FPG1`, into `--retention-dir`) are
    /// written. Nothing is submitted: file the claim with `misaka palw fp-submit --tx <it> --yes`.
    GenClaim {
        #[command(flatten)]
        key: KeyArgs,
        /// The pipeline class artifact (a PALWTIR2 container with a declared class).
        #[arg(long)]
        artifact: std::path::PathBuf,
        /// The job, as JSON.
        #[arg(long)]
        request: std::path::PathBuf,
        /// The executor bond, `<txid>:<index>` (its key is the one --key-file names).
        #[arg(long)]
        bond: String,
        /// The executor bond's operator id (128 hex digits).
        #[arg(long)]
        operator_id: String,
        /// Where to write `<claim>.commitment-tx.borsh`.
        #[arg(long)]
        out_dir: std::path::PathBuf,
        /// The node's retention directory (`<appdir>/<network>/palw-retention`): where `<claim>.material` is written, from which
        /// the executor's node serves the panel. Without it the material is written beside the transaction.
        #[arg(long)]
        retention_dir: Option<std::path::PathBuf>,
        /// DRILL ONLY: commit a LYING run — `step:<global leaf>:<lane>:<delta>` or `output:<lane>:<delta>`. The claim
        /// is consistent (its roots are the lying run's); the court convicts it. Choose a leaf with `--list-leaves`.
        #[arg(long)]
        plant: Option<String>,
        /// Write the run's step leaves to this JSON file and stop (the list `--plant` is chosen from).
        #[arg(long)]
        list_leaves: Option<std::path::PathBuf>,
    },
    /// Submit a PALW lifecycle object written by `palw-certify` — the ADR-0075 certification
    /// objects `FamilyCertified` (a family's drill evidence, graded on chain) and
    /// `ClassLaneCertified` (a class bound to a chain-certified family) — funded from this key.
    /// Prepares a signed fee carrier; --yes broadcasts it. Use --signing-journal to retain its original bytes.
    SubmitObject {
        #[command(flatten)]
        key: KeyArgs,
        /// The borsh `PalwConsensusObjectV2` file(s) (`palw-certify drill|bind --out`). Pass the
        /// chunks of one object in index order (`f.chunk0 f.chunk1 …`); each rides its own
        /// carrier, funded from the previous carrier's change.
        #[arg(long = "object", required = true, num_args = 1..)]
        object: Vec<std::path::PathBuf>,
        /// Actually broadcast (otherwise a dry-run preview). `--submit` is the same flag.
        #[arg(long, alias = "submit")]
        yes: bool,
        /// Send a class registration (`ClassRegistered`, `ClassRegisteredTirV1`) even when the node's class rows already hold the class
        /// (`DUPLICATE_CLASS`) or hold it in conflict (`CLASS_CONFLICT`), or cannot be read. Without it those are refused before any fee.
        #[arg(long)]
        allow_duplicate: bool,
        /// Refuse the entire batch before broadcast if its actual carrier fees exceed this total.
        #[arg(long)]
        maximum_total_fee_sompi: Option<u64>,
        /// Use exactly this confirmed, unreserved fee UTXO (TXID:INDEX) for the first carrier.
        #[arg(long)]
        fee_outpoint: Option<String>,
        /// Require the rebuilt single carrier to have the reserved dry-run transaction ID.
        #[arg(long, requires = "fee_outpoint")]
        expected_carrier_txid: Option<kaspa_consensus_core::TransactionId>,
        /// Pin the initial funding review. Journal recovery requires this original checkpoint
        /// to remain on the selected chain, even when the selected tip advances.
        #[arg(long, requires = "fee_outpoint", conflicts_with = "reviewed_tip_file", group = "carrier_reviewed_tip")]
        reviewed_tip: Option<kaspa_consensus_core::Hash64>,
        /// Receive the review after profile/RPC/key startup (MAD2_PIN_INPUT_READY, 60 seconds).
        #[arg(long, requires = "signing_journal", conflicts_with = "reviewed_tip", group = "carrier_reviewed_tip")]
        reviewed_tip_file: Option<std::path::PathBuf>,
        /// Private durable directory for one exact-input carrier. Preview signs once and saves
        /// its bytes; --yes reuses them. An incomplete intent never permits another signature.
        #[arg(long, requires_all = ["fee_outpoint", "carrier_reviewed_tip", "maximum_total_fee_sompi"])]
        signing_journal: Option<std::path::PathBuf>,
    },
    /// Sign and fund a reserved Batch Open using the accepted notice's bond.
    BatchOpen {
        #[command(flatten)]
        key: KeyArgs,
        #[arg(long)]
        bond: String,
        #[arg(long)]
        claim: String,
        #[arg(long)]
        notice: String,
        /// Open the dedicated FullIds request for a constrained EOG dispute.
        #[arg(long, conflicts_with_all = ["leaf", "ordinal", "ranges"])]
        stop_full_ids: bool,
        #[arg(long, required_unless_present = "stop_full_ids")]
        leaf: Option<u64>,
        #[arg(long, required_unless_present = "stop_full_ids")]
        ordinal: Option<u64>,
        /// Exact encoded size of a material target as target=bytes. Repeat for each target.
        #[arg(long = "range", required_unless_present = "stop_full_ids")]
        ranges: Vec<String>,
        /// Broadcast at the reserved DAA. Otherwise preview.
        #[arg(long)]
        submit: bool,
        #[arg(long)]
        maximum_fee_sompi: Option<u64>,
    },
    /// Sign and fund numerical verification for the accepted notice and leaf.
    BatchVerifyNumerical {
        #[command(flatten)]
        key: KeyArgs,
        #[arg(long)]
        bond: String,
        #[arg(long)]
        claim: String,
        #[arg(long)]
        notice: String,
        #[arg(long)]
        leaf: u64,
        /// Broadcast at the reserved DAA. Otherwise preview.
        #[arg(long)]
        submit: bool,
        #[arg(long)]
        maximum_fee_sompi: Option<u64>,
    },
    /// Prepare a BCT2 plain Output request from accepted FullIds. Does not submit.
    BatchPreparePlainOutput {
        #[command(flatten)]
        key: KeyArgs,
        #[arg(long)]
        bond: String,
        #[arg(long)]
        claim: String,
        #[arg(long)]
        notice: String,
        /// New file for the purpose-signed BCT2 payload; never overwritten.
        #[arg(long)]
        out: std::path::PathBuf,
    },
    /// Open the canonical FullIds demand for an accepted plain Output notice.
    BatchOpenPlainOutput {
        #[command(flatten)]
        key: KeyArgs,
        #[arg(long)]
        bond: String,
        #[arg(long)]
        claim: String,
        #[arg(long)]
        notice: String,
        /// Broadcast at the reserved DAA. Otherwise preview.
        #[arg(long)]
        submit: bool,
        #[arg(long)]
        maximum_fee_sompi: Option<u64>,
    },
    /// Sign and fund plain Output verification at its booked DAA.
    BatchVerifyPlainOutput {
        #[command(flatten)]
        key: KeyArgs,
        #[arg(long)]
        bond: String,
        #[arg(long)]
        claim: String,
        #[arg(long)]
        notice: String,
        /// Broadcast at the reserved DAA. Otherwise preview.
        #[arg(long)]
        submit: bool,
        #[arg(long)]
        maximum_fee_sompi: Option<u64>,
    },
    /// Fund a plain Output fault terminal from an accepted receipt.
    BatchConvictPlainOutput {
        #[command(flatten)]
        key: KeyArgs,
        #[arg(long)]
        claim: String,
        /// Broadcast at the reserved DAA. Otherwise preview.
        #[arg(long)]
        submit: bool,
        #[arg(long)]
        maximum_fee_sompi: Option<u64>,
    },
    /// Fund the booked numerical fault terminal for an accepted finding.
    BatchConvict {
        #[command(flatten)]
        key: KeyArgs,
        #[arg(long)]
        claim: String,
        /// Broadcast at the reserved DAA. Otherwise preview.
        #[arg(long)]
        submit: bool,
        #[arg(long)]
        maximum_fee_sompi: Option<u64>,
    },
    /// Sign and fund the booked Batch Stop with a local tokenizer or EOG opening.
    BatchStop {
        #[command(flatten)]
        key: KeyArgs,
        #[arg(long)]
        bond: String,
        #[arg(long)]
        claim: String,
        #[arg(long, required_unless_present = "tokenizer_json", conflicts_with = "tokenizer_json")]
        eog_opening: Option<std::path::PathBuf>,
        /// Original tokenizer JSON, authenticated against the accepted registration.
        #[arg(long, requires = "eog_ids")]
        tokenizer_json: Option<std::path::PathBuf>,
        /// EOG ID from the model configuration. Repeat for each ID.
        #[arg(long = "eog-id", requires = "tokenizer_json", conflicts_with = "eog_opening")]
        eog_ids: Vec<u32>,
        /// Broadcast at the reserved DAA. Otherwise preview.
        #[arg(long)]
        submit: bool,
        #[arg(long)]
        maximum_fee_sompi: Option<u64>,
    },
    /// Sign and fund one reserved Batch Court response. Preview unless --submit is set.
    BatchRespond {
        #[command(flatten)]
        key: KeyArgs,
        #[arg(long)]
        bond: String,
        #[arg(long)]
        claim: String,
        #[arg(long)]
        ordinal: u64,
        #[arg(long)]
        target: String,
        #[arg(long, value_enum)]
        step: palw_batch::ResponseStep,
        #[arg(long)]
        offset: Option<u64>,
        /// Exact encoded native material body, before dividing it into parts.
        #[arg(long)]
        body: std::path::PathBuf,
        #[arg(long)]
        submit: bool,
        #[arg(long)]
        maximum_fee_sompi: Option<u64>,
    },
    /// **File a court close, whole or in the carriage ADR-0080 gave it** (W13).
    ///
    /// A close that fits one carrier is a `CourtClosed` object on an ordinary lifecycle
    /// transaction. A close that does not — and on the RC ruleset a legal one needs twenty-three
    /// carriers — rides ADR-0080 design A's own table: a small signed `CourtCloseDeclared` that
    /// pins every byte behind it, then those bytes as `CourtCloseChunk`s, one per carrier, keyed
    /// `(session, side)` rather than by a digest of the bytes. This drives both: it checks the
    /// close against the court's own cost rule BEFORE spending anything, cuts it the way the court
    /// cuts it, refuses every limit it can check up front — the ruleset's carrier count, the
    /// group row's bitmap, the assembly window against `--deadline-at` — says how many blocks the
    /// carriage costs against the turn deadline it spends, funds and submits the parts in order,
    /// and names the part that failed. Resumable: a run interrupted mid-group picks up from the
    /// parts the chain still holds rather than re-paying for them.
    ///
    /// **The split path is planned and priced but not yet filable**: consensus refuses every
    /// `CourtCloseDeclared` until ADR-0080 W6 lands the declaration's signature check, so this
    /// command reports the whole carriage and then refuses rather than spending fees on carriers
    /// the chain would drop. A close that fits one carrier files normally.
    /// Build and sign a data-availability accusation (ADR-0062): make a claim's executor open one
    /// trace event on chain, at the price of your own charge if it answers. Writes a
    /// `PalwConsensusObjectV2::DefaultAccused` for `palw submit-object` to file.
    DaAccuse {
        #[command(flatten)]
        key: KeyArgs,
        /// 128-hex claim id.
        #[arg(long)]
        claim: String,
        /// The logits row (decode position) to demand.
        #[arg(long)]
        row: u32,
        /// The tile inside that row (0 for a flat class; a tiled class's tile index).
        #[arg(long, default_value_t = 0)]
        tile: u8,
        /// Your own bond outpoint, `txid:index` — a seat of the claim's panel or a bonded challenger.
        #[arg(long)]
        bond: String,
        /// Where to write the signed object.
        #[arg(long)]
        out: std::path::PathBuf,
    },
    /// Sign a one-move accusation (ADR-0099 Decision 5 / ADR-0100): a named leaf of a claim's own
    /// execution that does not recompute, with its refutation. Reads an unsigned borsh
    /// `PalwShardCourtAccusationV1`, signs it under your bond key and writes a
    /// `PalwConsensusObjectV2::ShardCourtAccused` for `palw submit-object`.
    ShardAccuse {
        #[command(flatten)]
        key: KeyArgs,
        /// The unsigned accusation (borsh `PalwShardCourtAccusationV1`), as a seat or a tool wrote it.
        #[arg(long)]
        accusation: std::path::PathBuf,
        /// Your own bond outpoint, `txid:index` — any Active bond above the floor, never the claim's.
        #[arg(long)]
        bond: String,
        /// The ladder to check the named leaf against locally (default: the shipped court's 2^26).
        #[arg(long, default_value_t = 1u64 << 26)]
        ladder: u64,
        /// Where to write the signed object.
        #[arg(long)]
        out: std::path::PathBuf,
    },
    CourtClose {
        #[command(flatten)]
        key: KeyArgs,
        /// The borsh `PalwConsensusObjectV2::CourtClosed` to file.
        #[arg(long)]
        close: std::path::PathBuf,
        /// 128-hex class id of the class under dispute, so the deadline is priced on ITS row.
        /// Without it the widest shipped row is assumed and the report says so.
        #[arg(long)]
        class: Option<String>,
        /// Which of the session's two bonds is declaring: `challenger` or `executor`. Required
        /// only for a close too large for one carrier — that one rides as a declaration attributed
        /// to one side, and nothing in the close file says which side is moving.
        #[arg(long)]
        side: Option<String>,
        /// The DAA score this move's turn expires at, when you know it. With it the report says
        /// whether the carriage fits the time that is LEFT, not the time a turn is worth.
        #[arg(long)]
        deadline_at: Option<u64>,
        /// Where the carriage index lives between runs. Defaults to `<close>.carriage.json`.
        #[arg(long)]
        state: Option<std::path::PathBuf>,
        /// Discard any existing carriage index and file every part again.
        #[arg(long)]
        restart: bool,
        /// Plan and price the move against `--network`'s own preset, without contacting a node.
        /// The cost rule, the cut and the deadline are pure functions of the close and the
        /// ruleset; deciding whether you will make your turn should not need a synced node.
        #[arg(long, conflicts_with = "yes")]
        offline: bool,
        /// Actually broadcast (otherwise a dry-run preview).
        #[arg(long)]
        yes: bool,
    },
    /// **ADR-0075 / ADR-0082: the two free-prompt lane facts a builder must know before it
    /// builds.** Is this class SEATED on the free-prompt lane (`fp_certified` — the genesis
    /// certified set union the chain set, the same two `FreePromptCommitted` refuses on), and is
    /// ADR-0082's decode ruleset in force (`fp_decode_rules_armed` — past that fence a job carries
    /// its sampling seed and temperature inside its context hash and decode leaves are what earn)?
    ///
    /// A job on an uncertified class is still answered and its commitment is unsubmittable; a job
    /// built for the wrong decode ruleset is honest and unreproducible. Neither is guessable and
    /// both are one read. Nothing signs, nothing spends.
    Certified {
        /// 128-hex class id (`execution_class_id`, the shape profile id).
        class_id: String,
        /// JSON output (`--output json` does the same).
        #[arg(long)]
        json: bool,
    },
    /// **ADR-0110: run a context vector through the network's own pipeline** — produce, commit,
    /// seat, court, availability, fit — and write one canonical document whose `document_id`
    /// covers what every honest machine must agree on and nothing this host measured. No node is
    /// contacted. `--sign-with` writes a receipt: evidence that this key reproduced the vector,
    /// never a vote — nothing reads it, and no count of receipts arms anything.
    VerifyContext {
        /// A shipped vector by name (`--list` names them).
        #[arg(long, conflicts_with = "vector_file")]
        vector: Option<String>,
        /// A vector that is not shipped, as its JSON document — its document says `shipped: false`.
        #[arg(long)]
        vector_file: Option<std::path::PathBuf>,
        /// List the shipped vectors, their ids and where each is meant to run.
        #[arg(long)]
        list: bool,
        /// A comma-separated subset of produce,commit,seat,court,availability,fit (default: all).
        #[arg(long)]
        stages: Option<String>,
        /// Write the canonical document here.
        #[arg(long)]
        out: Option<std::path::PathBuf>,
        /// Where the receipt goes (default: beside `--out`, as `<out>.receipt.json`).
        #[arg(long)]
        receipt_out: Option<std::path::PathBuf>,
        /// Sign a receipt with the ML-DSA-87 seed in this perms-checked file.
        #[arg(long)]
        sign_with: Option<String>,
    },
    /// **ADR-0110: check a context receipt** — its signature under the receipt context, and, with
    /// `--document`, that the document's recomputed id is the one the receipt signed.
    VerifyReceipt {
        /// The receipt JSON `verify-context --sign-with` wrote.
        receipt: std::path::PathBuf,
        /// The document it is a receipt for.
        #[arg(long)]
        document: Option<std::path::PathBuf>,
    },
    /// **ADR-0087: a line's model market** as the tip holds it — reserve, positions in the curve,
    /// price, sold, burned, paid, status — and a quote for a buy (`--quote-msk`). Nothing signs.
    /// Keyed by LINE (ADR-0088 Decision 9): a class id names the class's founding line.
    ModelShow {
        /// 128-hex line id (a class id names the class's founding line).
        line_id: String,
        /// Quote a buy of this many BILI (e.g. `12.5`, or `1250000000sompi`).
        #[arg(long)]
        quote_msk: Option<String>,
        /// JSON output (`--output json` does the same).
        #[arg(long)]
        json: bool,
    },
    /// **ADR-0087: every position a holder has**, by line. The holder is its key's id, not its
    /// address payload — name it, or name the key it is derived from.
    ModelPositions {
        /// 128-hex holder id (the unkeyed BLAKE2b-512 of an ML-DSA-87 public key,
        /// `palw_model_holder_of_pubkey_v1`; not the payload in the key's address).
        #[arg(long)]
        holder: Option<String>,
        #[command(flatten)]
        key: KeyArgs,
        /// JSON output (`--output json` does the same).
        #[arg(long)]
        json: bool,
    },
    /// ADR-0089 Decision 7: the units an EVM account holds on a line, read through the position
    /// window (0x…F012) over the node's eth JSON-RPC.
    ModelEvmPosition {
        #[arg(long)]
        line: String,
        #[arg(long)]
        address: String,
    },
    /// **Seed a line's market — lock BILI in the line's sink, for good.** Past ADR-0162's fence the
    /// market is already open (from the line's creation, on a 10,000,000 BILI virtual reserve that
    /// prices and is never paid), and a seed is OPTIONAL depth: any amount, before the market's first
    /// trade, joining the real reserve and raising the floor `(V + seed) / 500,000`; refused after the
    /// first trade; at the opener's risk (a class never approved never trades). Below the fence
    /// (ADR-0090/0094/0120) the market opens once the locked total reaches the least seed
    /// (`model-show` prints the floor in force), and a payment under it is a pledge toward it. Either
    /// way the seeder holds no position and nothing ever pays a seed back.
    ModelSeed {
        #[command(flatten)]
        key: KeyArgs,
        /// 128-hex line id (a class id names the class's founding line)
        #[arg(long)]
        line: String,
        /// BILI to lock (e.g. `250000`, or `25000000000000sompi`)
        #[arg(long)]
        msk: String,
        /// Actually broadcast (otherwise a dry-run preview)
        #[arg(long)]
        yes: bool,
    },
    /// **ADR-0152-adjacent: sponsor a model's listing** — top its class's Activation Pool up with
    /// BILI paid into the class's activation sink. Anyone may, its registrant included; a donation,
    /// never refunded once folded. While the class is a Candidate 40 % funds the preparation reward
    /// its prepared jurors are paid at its audit, the rest the activation bonus paid at
    /// `Probation → ActiveLimited` to the operators its probe Finals credited.
    ModelSponsor {
        #[command(flatten)]
        key: KeyArgs,
        /// 128-hex class id (or 8+ hex of one)
        class: String,
        /// BILI to add (e.g. `100`, or `10000000000sompi`); at least the chain's least top-up
        msk: String,
        /// Actually broadcast (otherwise a dry-run preview)
        #[arg(long)]
        yes: bool,
    },
    /// ADR-0152-adjacent: a model's Activation Pool — its budgets, who was paid, the operators
    /// credited toward its activation bonus, the terms, and the sink a sponsor pays into.
    ModelPool {
        /// 128-hex class id (or 8+ hex of one)
        class: String,
    },
    /// Submit a signed native POSITION Transfer order.
    PositionTransfer {
        #[command(flatten)]
        key: KeyArgs,
        #[arg(long)]
        model: String,
        #[arg(long)]
        recipient: palw_position::WalletOwner,
        #[arg(long, value_parser = misaka_palw_sdk::moe3_position::atoms)]
        atoms: u128,
        #[arg(long)]
        nonce: u64,
        #[arg(long)]
        deadline: u64,
        #[arg(long)]
        bond: Option<String>,
        #[arg(long)]
        yes: bool,
    },
    /// Submit a signed native POSITION Approve order.
    PositionApprove {
        #[command(flatten)]
        key: KeyArgs,
        #[arg(long)]
        model: String,
        #[arg(long)]
        spender: palw_position::WalletOwner,
        #[arg(long, value_parser = misaka_palw_sdk::moe3_position::atoms)]
        atoms: u128,
        #[arg(long)]
        nonce: u64,
        #[arg(long)]
        deadline: u64,
        #[arg(long)]
        bond: Option<String>,
        #[arg(long)]
        yes: bool,
    },
    /// Submit a signed native POSITION TransferFrom order.
    PositionTransferFrom {
        #[command(flatten)]
        key: KeyArgs,
        #[arg(long)]
        model: String,
        #[arg(long)]
        owner: palw_position::WalletOwner,
        #[arg(long)]
        recipient: palw_position::WalletOwner,
        #[arg(long, value_parser = misaka_palw_sdk::moe3_position::atoms)]
        atoms: u128,
        #[arg(long)]
        nonce: u64,
        #[arg(long)]
        deadline: u64,
        #[arg(long)]
        bond: Option<String>,
        #[arg(long)]
        yes: bool,
    },
    /// Show selected wallet, bond, open-order locks and protected POSITION amounts without signing.
    PositionAccount {
        #[arg(long)]
        model: kaspa_consensus_core::Hash64,
        /// Native UTXO payout address or its 64-byte payload.
        #[arg(long)]
        owner: palw_position::WalletOwner,
        /// Optional miner bond in TXID:INDEX form.
        #[arg(long)]
        bond: Option<String>,
    },
    /// Reconcile a model's released wallet POSITION, sell reservations and optional miner award.
    PositionHoldings {
        #[arg(long)]
        model: kaspa_consensus_core::Hash64,
        /// Native UTXO payout address or its 64-byte payload, not the miner's operator key id.
        #[arg(long)]
        owner: palw_position::WalletOwner,
        /// Optional legacy bond balance (txid:index). Only legacy Claims infer this from --claim.
        #[arg(long)]
        bond: Option<String>,
        #[arg(long)]
        claim: Option<kaspa_consensus_core::Hash64>,
    },
    /// Read a Case source unit or discover the next unpaid response on the configured operator node.
    PositiveSourcePayment {
        #[arg(long, required_unless_present = "next_unpaid")]
        request: Option<kaspa_consensus_core::Hash64>,
        #[arg(long)]
        result: kaspa_consensus_core::Hash64,
        #[arg(long, required_unless_present = "next_unpaid")]
        unit: Option<u64>,
        /// Resolve the oldest unpaid first response from this Result's selected Case.
        #[arg(long, conflicts_with_all = ["request", "unit", "amounts_only"])]
        next_unpaid: bool,
        #[arg(long)]
        json: bool,
        /// Request only the legacy amounts on a node without the original funding breakdown.
        #[arg(long)]
        amounts_only: bool,
        /// Show the unassigned admission, record and relation costs within the original Case fee.
        #[arg(long, conflicts_with = "amounts_only")]
        service_costs: bool,
        /// Prepare an unsigned Case payment from selected history. Does not sign or send.
        #[arg(long, conflicts_with = "amounts_only")]
        payment_candidate: bool,
        #[command(flatten)]
        relay: positive_source::RelayOptions,
    },
    /// Export the local service-income read rules as JSON for Wallet or RpcClient.
    /// Pin this contract in the application. It grants no spending authority.
    ServiceIncomeContract,
    /// Inspect one selected service payment or its direct spend on a later Job.
    ServiceIncome {
        #[arg(long)]
        claim: kaspa_consensus_core::Hash64,
        #[arg(long)]
        recipient: kaspa_consensus_core::Hash64,
        #[arg(long)]
        successor: Option<kaspa_consensus_core::Hash64>,
    },
    /// Read selected market capacity, accepted carrier rates and an optional Claim budget.
    MarketCapacity {
        #[arg(long)]
        claim: Option<kaspa_consensus_core::Hash64>,
        /// Genesis-relative producer round. Requires the exact Claim.
        #[arg(long, requires = "claim")]
        round: Option<u64>,
    },
    /// Export trusted local read rules for market capacity and producer rounds.
    MarketCapacityContract,
    /// Resume a verified unsent POSITION packet without signing again.
    PositionResume {
        #[arg(long)]
        operation: kaspa_consensus_core::Hash64,
        #[arg(long, required = true)]
        yes: bool,
    },
    /// Export locally configured, read-only market rules for a wallet or browser.
    OrderReadContract,
    /// List local POSITION operations offline, or reconcile one without signing or sending.
    PositionReceipt {
        /// Reopen one retained packet and query its current status.
        #[arg(long)]
        operation: Option<kaspa_consensus_core::Hash64>,
        /// Continue the offline list after the last returned operation.
        #[arg(long, conflicts_with = "operation")]
        after: Option<kaspa_consensus_core::Hash64>,
        #[arg(long, requires = "operation", conflicts_with = "forget_settlement")]
        remember_settlement: bool,
        #[arg(long, requires = "operation")]
        forget_settlement: bool,
    },
    /// Compare one order with its protected prefix and optional previous observation.
    OrderSettlement {
        /// Wrap the strict order result with selected refund payment evidence.
        #[arg(long)]
        include_refund: bool,
        #[arg(long)]
        order: kaspa_consensus_core::Hash64,
        #[arg(long, requires = "previous_root")]
        previous_block: Option<kaspa_consensus_core::Hash64>,
        #[arg(long, requires = "previous_block")]
        previous_root: Option<kaspa_consensus_core::Hash64>,
    },
    /// Inspect one selected auction, optionally including a signed order id.
    AuctionStatus {
        /// Read aggregate opening stage or CLOB depth for this model.
        #[arg(long, conflicts_with_all = ["order", "round"])]
        model: Option<kaspa_consensus_core::Hash64>,
        #[arg(long)]
        order: Vec<kaspa_consensus_core::Hash64>,
        /// Read multiple orders against a single authenticated snapshot.
        #[arg(long, requires = "order")]
        round: bool,
        /// Verify a retained header's parent state. The caller checks chain membership.
        #[arg(long)]
        commitment_block: Option<kaspa_consensus_core::Hash64>,
    },
    /// Enter a partial-fill limit at the selected market stage and signed period.
    PositionLimit {
        #[command(flatten)] key:KeyArgs,
        #[arg(long)] model:String,
        #[arg(long, value_parser = ["buy","sell"])] side:String,
        #[arg(long)] period:u64,
        /// Atomically supersede a same-side order during open listing intake. Buys need fresh funding.
        #[arg(long)] replace:Option<kaspa_consensus_core::Hash64>,
        #[arg(long)] lots:u64,
        #[arg(long)] tick:u32,
        #[arg(long)] max_fee_sompi:u64,
        #[arg(long)] expires_ms:u64,
        #[arg(long)] nonce:u64,
        #[arg(long)] deadline:u64,
        #[arg(long)] yes:bool,
    },
    /// Cancel one outstanding order on the selected branch before its deadline.
    PositionCancel {
        #[command(flatten)] key:KeyArgs,
        #[arg(long)] model:String,
        #[arg(long)] period:u64,
        #[arg(long)] target:kaspa_consensus_core::Hash64,
        #[arg(long)] nonce:u64,
        #[arg(long)] deadline:u64,
        #[arg(long)] yes:bool,
    },
    /// Buy MOE3 POSITION atoms from a model's permanent pool with a signed native order.
    PositionBuy {
        #[command(flatten)]
        key: KeyArgs,
        #[arg(long)]
        model: String,
        /// Gross native amount including the trading fees, in sompi.
        #[arg(long)]
        gross_sompi: u64,
        /// Minimum accepted quantity, in 10^-8 POSITION atoms.
        #[arg(long, value_parser = misaka_palw_sdk::moe3_position::atoms)]
        min_atoms: u128,
        /// Last acceptable DAA score.
        #[arg(long)]
        deadline: u64,
        /// Use the bond balance controlled by this payout key.
        #[arg(long)]
        bond: Option<String>,
        #[arg(long)]
        yes: bool,
    },
    /// Redeem this key's migrated whole POSITION into its native MOE3 wallet balance.
    PositionClaimLegacy {
        #[command(flatten)]
        key: KeyArgs,
        #[arg(long)]
        model: String,
        #[arg(long)]
        deadline: u64,
        #[arg(long)]
        yes: bool,
    },
    /// Sell MOE3 POSITION atoms and queue the native proceeds for the authenticated payer.
    PositionSell {
        #[command(flatten)]
        key: KeyArgs,
        #[arg(long)]
        model: String,
        #[arg(long, value_parser = misaka_palw_sdk::moe3_position::atoms)]
        atoms: u128,
        /// Minimum net proceeds, in sompi.
        #[arg(long)]
        min_net_sompi: u64,
        #[arg(long)]
        deadline: u64,
        #[arg(long)]
        bond: Option<String>,
        #[arg(long)]
        yes: bool,
    },
    /// **ADR-0087: buy positions of a line from its curve.** The carrier pays `--msk` into the
    /// line's sink; the fold credits the net leg to the curve (5 % burned, and 1 % to the line's
    /// owner — 5 % past ADR-0114's fence; the preview prints the schedule the node serves) and
    /// the curve's positions to the key's holder id. Refused on chain when fewer than
    /// `--min-positions` would be released.
    ModelBuy {
        #[command(flatten)]
        key: KeyArgs,
        /// 128-hex line id (a class id names the class's founding line).
        #[arg(long)]
        line: String,
        /// BILI to pay (e.g. `12.5`, or `1250000000sompi`).
        #[arg(long)]
        msk: String,
        /// The fewest positions to accept; the move is refused, never partially filled, below it.
        #[arg(long, conflicts_with = "slippage")]
        min_positions: Option<u64>,
        /// The floor as a slippage under the quote (e.g. `1%`). With neither flag the floor is the
        /// quote less 1 % on a chain that pays a refused carrier back, and the command asks for
        /// one on a chain that keeps it (the 2026-09-23 Position route matrix, P-B1: the old
        /// default, 0, was a buy at any price).
        #[arg(long)]
        slippage: Option<String>,
        /// Actually broadcast (otherwise a dry-run preview with the quote).
        #[arg(long)]
        yes: bool,
    },
    /// **ADR-0087: sell positions back to the curve.** Signed by the key whose id holds them; the
    /// net leg (94 % of what the curve pays, 90 % past ADR-0114) is paid through the coinbase to
    /// that key's own address where the 2026-09-23 audit fence is active. Where it is not
    /// (testnet-11) the chain pays the holder id, which no key can spend, so the command refuses
    /// to sign unless `--accept-burned-proceeds`. Refused on chain when the net would be under
    /// `--min-msk`.
    ModelSell {
        #[command(flatten)]
        key: KeyArgs,
        /// 128-hex line id (a class id names the class's founding line).
        #[arg(long)]
        line: String,
        /// Positions to sell.
        #[arg(long)]
        positions: u64,
        /// The least BILI to accept for them (e.g. `12.5`).
        #[arg(long)]
        min_msk: Option<String>,
        /// Actually broadcast (otherwise a dry-run preview with the quote).
        #[arg(long)]
        yes: bool,
        /// Sell anyway on a chain that pays the net leg to the holder id, which no key can spend:
        /// the proceeds are burned (the 2026-09-23 Position route matrix, P-B4).
        #[arg(long)]
        accept_burned_proceeds: bool,
    },
    /// **ADR-0088: a line** as the tip holds it — owner, developer, maintainer (and their payout
    /// payloads), the current and preview versions, the roots in force for its class. A class id
    /// names the class's founding line. Nothing signs.
    LineShow {
        /// 128-hex line id.
        line_id: String,
        /// JSON output (`--output json` does the same).
        #[arg(long)]
        json: bool,
    },
    /// **ADR-0088: every version of a line the node holds**, oldest first, with status and usage.
    /// The last 64 stay in state; older ones are named as evicted (the explorer holds them).
    LineLog {
        /// 128-hex line id.
        line_id: String,
        /// JSON output (`--output json` does the same).
        #[arg(long)]
        json: bool,
    },
    /// **ADR-0088: every line of a class**, the founding line included.
    LineList {
        /// 128-hex class id.
        class_id: String,
        /// JSON output (`--output json` does the same).
        #[arg(long)]
        json: bool,
    },
    /// **ADR-0088: the proposals attached to a line** — root, note, proposer, adoption.
    Proposals {
        /// 128-hex line id.
        line_id: String,
        /// JSON output (`--output json` does the same).
        #[arg(long)]
        json: bool,
    },
    /// **ADR-0175: register an independent model on a class.** `--bond` becomes its owner, developer and
    /// maintainer and signs; V1 is `--root`. Rent-priced (1 BILI of the fee is burned).
    LineFound {
        #[command(flatten)]
        key: KeyArgs,
        /// 128-hex class id.
        #[arg(long)]
        class: String,
        /// The line's name (1..=64 bytes); shared, never squatted — the founder is in the line id.
        #[arg(long)]
        name: String,
        /// 128-hex artifact root of V1.
        #[arg(long)]
        root: String,
        /// The founding bond, `<txid>:<index>`; the key must be its registered key.
        #[arg(long)]
        bond: String,
        /// Actually broadcast (otherwise a dry-run preview).
        #[arg(long)]
        yes: bool,
    },
    /// ADR-0095 §4.1: declare what this line's positions grant their holders.
    LineBenefits {
        #[command(flatten)]
        key: KeyArgs,
        /// 128-hex line id.
        #[arg(long)]
        line: String,
        /// `units:GRANT[,GRANT…][:lead[:hold[:note]]]`, once per tier, e.g.
        /// `--tier 1:EARLY_VERSION,SUPPORT:600`. Pass none to WITHDRAW the declaration.
        #[arg(long = "tier")]
        tiers: Vec<String>,
        /// §4.6: publish a version this often, or the promise lapses on its own. 0 = no undertaking.
        #[arg(long, default_value_t = 0)]
        cadence_daa: u64,
        /// §4.6: the height the whole declaration stops granting. 0 = never.
        #[arg(long, default_value_t = 0)]
        expires_daa: u64,
        #[arg(long)]
        yes: bool,
    },
    /// **ADR-0101: sign a service descriptor** — a provider's statement that it serves this line.
    /// Checked against the node's answer BEFORE it is signed, so a descriptor that any client would
    /// refuse is never published. Builds no object, pays no fee, sends nothing.
    ServiceDescribe {
        #[command(flatten)]
        key: KeyArgs,
        /// 128-hex line id.
        #[arg(long)]
        line: String,
        /// Comma-separated grant names, e.g. `PRIORITY_INFERENCE,INFERENCE_QUOTA`.
        #[arg(long)]
        grants: String,
        /// 128-hex artifact roots this provider serves. Omit to take every root the chain says the
        /// line owns.
        #[arg(long = "root")]
        roots: Vec<String>,
        /// Where a client reaches this provider. At least one.
        #[arg(long = "endpoint")]
        endpoints: Vec<String>,
        /// The height the statement starts. Defaults to the node's tip.
        #[arg(long)]
        valid_from_daa: Option<u64>,
        /// The height the statement stops. Must be past the tip.
        #[arg(long)]
        expires_daa: u64,
    },
    /// **ADR-0101: check somebody's service descriptor** against what the chain says about the line
    /// it names. Prints the provider kind, or the refusal by name.
    ServiceCheck {
        /// The descriptor JSON, or `-` for stdin.
        #[arg(long)]
        descriptor: String,
    },
    LineRoles {
        #[command(flatten)]
        key: KeyArgs,
        /// 128-hex line id.
        #[arg(long)]
        line: String,
        /// `<txid>:<index>`, or `owner`.
        #[arg(long)]
        developer: Option<String>,
        /// `<txid>:<index>`, or `owner`.
        #[arg(long)]
        maintainer: Option<String>,
        /// The share of the owner's leg (1 %, 5 % past ADR-0114) an adopted contributor takes while its version is
        /// current, in permille (0..=1000).
        #[arg(long)]
        contributor_permille: Option<u16>,
        /// Actually broadcast (otherwise a dry-run preview).
        #[arg(long)]
        yes: bool,
    },
    /// **ADR-0088: hand a line to a new owner bond** (owner). Developer and maintainer reset to
    /// the new owner; positions do not move.
    LineTransfer {
        #[command(flatten)]
        key: KeyArgs,
        /// 128-hex line id.
        #[arg(long)]
        line: String,
        /// `<txid>:<index>` of an Active bond.
        #[arg(long)]
        new_owner: String,
        /// Actually broadcast (otherwise a dry-run preview).
        #[arg(long)]
        yes: bool,
    },
    /// **ADR-0088: post a proposal on a line** — a root and a note — from any Active bond.
    /// Rent-priced (1 BILI of the fee is burned). Paid when a version adopts it.
    ProposalPost {
        #[command(flatten)]
        key: KeyArgs,
        /// 128-hex line id.
        #[arg(long)]
        line: String,
        /// 128-hex artifact root proposed.
        #[arg(long)]
        root: String,
        /// 128-hex hash of the note.
        #[arg(long)]
        note_hash: String,
        /// The proposing bond, `<txid>:<index>`; the key must be its registered key.
        #[arg(long)]
        bond: String,
        /// Actually broadcast (otherwise a dry-run preview).
        #[arg(long)]
        yes: bool,
    },
    /// **ADR-0088: close a proposal** (developer), to make room.
    ProposalClose {
        #[command(flatten)]
        key: KeyArgs,
        /// 128-hex line id.
        #[arg(long)]
        line: String,
        /// 128-hex proposal id.
        #[arg(long)]
        proposal: String,
        /// Actually broadcast (otherwise a dry-run preview).
        #[arg(long)]
        yes: bool,
    },
    /// **ADR-0088: post an evaluation of a version** — a declaration from any Active bond, at
    /// most 16 per version, one per bond. Rent-priced (1 BILI of the fee is burned).
    Evaluate {
        #[command(flatten)]
        key: KeyArgs,
        /// 128-hex line id.
        #[arg(long)]
        line: String,
        #[arg(long)]
        version: u32,
        /// 128-hex id of the evaluator (a benchmark, a suite, a person's key hash).
        #[arg(long)]
        evaluator_id: String,
        /// The score, in permille (0..=1000).
        #[arg(long)]
        score_permille: u32,
        /// 128-hex hash of the report.
        #[arg(long)]
        report_hash: String,
        /// The evaluating bond, `<txid>:<index>`; the key must be its registered key.
        #[arg(long)]
        bond: String,
        /// Actually broadcast (otherwise a dry-run preview).
        #[arg(long)]
        yes: bool,
    },
    /// **What became of a free-prompt claim** — its phase on the chain, what that means, and the
    /// next step.
    ///
    /// Reads `getPalwFreePromptClaim` and says what the phase means for the executor: a panel
    /// drawn and when, receipts due, final and when (and by whom) its quanta can be spent as
    /// receipt blocks, or voided and who paid — dated in the windows of the network's own
    /// ConsensusV2 bundle, against the node's current DAA. Name claim ids (the gateway's
    /// `fp_claim_id`), or pass `--outbox` to follow every job the gateway wrote there as far as it
    /// got: answered but not committed, committed but not submitted, signed but not submitted,
    /// expired, given up, or on the chain. A named claim the chain does not hold exits non-zero; an
    /// outbox job that is not on the chain is reported in its row. Nothing signs, nothing spends.
    #[command(group(clap::ArgGroup::new("claims").required(true).multiple(true).args(["claim_ids", "outbox"])))]
    Claim {
        /// 128-hex claim ids (the gateway's or the rail's `fp_claim_id`).
        #[arg(value_name = "CLAIM_ID")]
        claim_ids: Vec<String>,
        /// The gateway's outbox directory: every `fp-job-*.json` job in it, oldest first.
        #[arg(long, value_name = "DIR")]
        outbox: Option<std::path::PathBuf>,
        /// JSON output (`--output json` does the same).
        #[arg(long)]
        json: bool,
    },
    /// ADR-0078 Decision 5: read what the chain holds about a free-prompt claim's DERIVATIONS —
    /// the grammar, the transformer, the DSL and artifact hashes, and the claim's own output_root.
    /// The answer's token ids are on no chain; hold them from the gateway response.
    Derived {
        /// 128-hex free-prompt claim id (the gateway's `fp_claim_id`).
        claim_id: String,
        /// JSON output (`--output json` does the same).
        #[arg(long)]
        json: bool,
    },
    /// ADR-0078 X6: re-run the derivation the chain names, over the answer you kept, and say
    /// whether the chain's copy agrees — `consistent`, or the first mismatching field by name.
    DerivedVerify {
        /// 128-hex free-prompt claim id.
        claim_id: String,
        /// The gateway's response JSON (its `misaka` block carries `output_token_ids`,
        /// `job_context_hash`, `family` and the canonical DSL), or a bare JSON array of the
        /// answer's output token ids.
        #[arg(long)]
        answer: std::path::PathBuf,
        /// The canonical DSL bytes, when the response file does not carry them inline.
        #[arg(long)]
        dsl: Option<std::path::PathBuf>,
        /// The whole `PalwJobContextV2` (borsh, or the same bytes as hex text), when the response
        /// file does not carry `misaka.job_context`. Its hash is DERIVED from it, so the tokenizer
        /// it pins and the `output_root` it implies cannot come from two different jobs.
        #[arg(long)]
        job_context: Option<std::path::PathBuf>,
        /// The tokenizer.json the class was converted from — the fourth binding input. With the
        /// ids, the context and the family, the DSL is RENDERED from the claim's own ids and the
        /// verdict is a statement about one inference (`binding_checked: true`).
        #[arg(long)]
        tokenizer: Option<std::path::PathBuf>,
        /// 128-hex job context hash, overriding the one in `--answer`. Recomputing `output_root`
        /// is all it can do: the binding needs `--job-context`, whose `tokenizer_id` a hash cannot
        /// carry.
        #[arg(long)]
        job_context_hash: Option<String>,
        /// Family of the class that answered (`base0`, `qwen36`, `qwen25-a16`), overriding
        /// `--answer`'s.
        #[arg(long)]
        family: Option<String>,
        /// JSON output (`--output json` does the same).
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand, Debug)]
enum UtxoCmd {
    /// Paged UTXO summary of an address (read-only; safe on huge addresses).
    List {
        /// Address to inspect; defaults to the key's funding address.
        #[arg(long)]
        address: Option<String>,
        /// Also list the newest N outputs, each with its settlement depth in settled PALW anchors
        /// (ADR-0127); 0 lists none. The summary always covers every output.
        #[arg(long, value_name = "N", default_value_t = 10)]
        recent: usize,
        #[command(flatten)]
        key: KeyArgs,
    },
    /// Merge many small self-UTXOs into fewer (chunked; dry-run unless --yes).
    Consolidate {
        /// Max inputs per consolidation tx (each ML-DSA input ≈7 KB; capped at 20).
        #[arg(long, default_value_t = 20)]
        max_inputs: usize,
        /// Max consolidation transactions to build/submit in one run (hard-capped at 200).
        #[arg(long, default_value_t = 100)]
        max_txs_per_run: usize,
        /// Milliseconds to sleep between live submits.
        #[arg(long, default_value_t = 200)]
        sleep_ms: u64,
        /// Actually broadcast (otherwise a dry-run preview).
        #[arg(long)]
        yes: bool,
        #[command(flatten)]
        key: KeyArgs,
    },
}

#[derive(Subcommand, Debug)]
enum KeyCmd {
    /// Generate a fresh ML-DSA-87 seed to a 0600 file and print its address.
    Gen {
        /// Output seed file path (refuses to overwrite).
        #[arg(long)]
        out: String,
    },
    /// Print the funding (P2PKH-ML-DSA) address for a key.
    Address {
        #[command(flatten)]
        key: KeyArgs,
    },
    /// Print a key's PUBLIC half: the ML-DSA-87 verification key (what a bond registration or a
    /// genesis card carries), its P2PKH address payload, the funding address and the validator id.
    ///
    /// Reads the seed with the same hardened loader every other command uses and prints nothing
    /// secret. This is the value to hand a registrar, paste into a card row, or compare with
    /// `misaka bond status --bond <outpoint> --output json` (`bond_registered_pubkey`) to prove a
    /// key file is the one a bond was registered under.
    Pubkey {
        #[command(flatten)]
        key: KeyArgs,
    },
    /// Import an EXISTING 32-byte ML-DSA-87 seed — from stdin, or from a 0600 file — into a
    /// 0600 file.
    ///
    /// The secret is never a CLI argument and never an environment variable (ADR-0063 SA-1):
    /// pipe it in (`cat seed.hex | misaka key import --out /etc/misaka/bond.key --hex-stdin`) or
    /// name a file (`--hex-file /media/backup/seed.hex`, which must be mode 0600). An argument
    /// lands in `ps` and the shell history; an env var is inherited by every child process.
    /// A BIP39 mnemonic is NOT accepted — this tree and the web wallet have no agreed derivation
    /// to an ML-DSA-87 seed, and guessing one would silently produce a different address.
    Import {
        /// Output seed file path (refuses to overwrite).
        #[arg(long)]
        out: String,
        /// Read the 64-hex-character seed from stdin.
        #[arg(long)]
        hex_stdin: bool,
        /// Read the 64-hex-character seed from this file, which must be mode 0600.
        /// The PATH is the argument; the secret never is.
        #[arg(long, conflicts_with = "hex_stdin")]
        hex_file: Option<String>,
    },
}

/// ADR-0063 D2/D3: the operator's half of the PALW bond lifecycle.
#[derive(Subcommand, Debug)]
enum BondCmd {
    /// Fund an already signed first assignment using the separately reviewed fee outpoint.
    #[cfg(unix)]
    FundCapitalAssignment {
        #[command(flatten)]
        reviewed: paid_submission::ReviewedBlock,
        /// Funding and assignment terms approved by the operator.
        #[arg(long)]
        terms: std::path::PathBuf,
        #[arg(long)]
        descriptor: kaspa_consensus_core::Hash64,
        /// Signed object exported by assign-capital.
        #[arg(long)]
        object: std::path::PathBuf,
        #[arg(long)]
        funding: std::path::PathBuf,
        #[arg(long)]
        output_packet: std::path::PathBuf,
    },
    /// Inspect the selected allocation and owner-approved alternatives without a key.
    CapitalPreflight {
        #[arg(long)]
        request: std::path::PathBuf,
    },
    /// Sign a bond's first model-capital assignment for a separate lifecycle carrier submission.
    AssignCapital {
        /// Require the owner's separately reviewed block for the sequence-one declaration.
        #[cfg(unix)]
        #[arg(long, conflicts_with = "pinned_block_file")]
        pinned_block: Option<kaspa_consensus_core::Hash64>,
        /// Read that reviewed block after connecting to the node.
        #[cfg(unix)]
        #[arg(long)]
        pinned_block_file: Option<std::path::PathBuf>,
        #[command(flatten)]
        key: KeyArgs,
        #[arg(long, value_name = "TXID:INDEX")]
        bond: String,
        #[arg(long, value_name = "HEX")]
        class_id: String,
        #[arg(long)]
        amount_sompi: u64,
        /// JSON array of continuation targets and owner-approved split amounts.
        #[arg(long)]
        continuity: Option<std::path::PathBuf>,
        /// Create the signed Borsh object at this new path.
        #[arg(long)]
        out: std::path::PathBuf,
    },
    /// RFC-0009 A0, node-less bond registration, step 1 (NO key): the unsigned `BondRegistered` and its carrier, quoted from ≥ 2 nodes
    /// running this build's ruleset — the floor is this build's, the funding and the DAA are the nodes' word (UNVERIFIED_REMOTE).
    RegisterExport {
        /// The bond's ML-DSA-87 public key, hex (`misaka key show`): the key that will sign the registration.
        #[arg(long, value_name = "HEX")]
        owner_pubkey: String,
        /// The collateral to lock, in sompi (at least the network's registration floor).
        #[arg(long, value_name = "SOMPI")]
        collateral: u64,
        /// Where the collateral returns and the rewards go (default: the bond key's own address).
        #[arg(long, value_name = "ADDRESS")]
        payout_address: Option<String>,
        /// The address that funds the carrier (collateral + fee); it may belong to another key.
        #[arg(long, value_name = "ADDRESS")]
        payer_address: String,
        /// More nodes to quote from, beside --rpc (their answers must agree).
        #[arg(long, value_delimiter = ',', value_name = "HOST:PORT,...")]
        quote_rpc: Vec<String>,
        /// Quote from ONE node — only for a node you run.
        #[arg(long)]
        allow_single_rpc: bool,
        /// Where to write the unsigned bundle (never overwritten).
        #[arg(long, value_name = "FILE")]
        out: std::path::PathBuf,
    },
    /// Step 2 (offline): the bond key signs the registration, the payer key the carrier — each refusing a bundle that moved the payout,
    /// the collateral, the change or the fee. Below VERIFIED_REMOTE it signs only with --accept-unverified-state.
    RegisterSign {
        bundle: std::path::PathBuf,
        #[command(flatten)]
        key: KeyArgs,
        /// The payer's seed file, when another key funds the carrier.
        #[arg(long, value_name = "FILE")]
        payer_key_file: Option<String>,
        /// The collateral you mean to lock (refused on any other).
        #[arg(long, value_name = "SOMPI")]
        expect_collateral: u64,
        /// The payout you mean (default: the bond key's own address).
        #[arg(long, value_name = "ADDRESS")]
        expect_payout: Option<String>,
        /// The most the carrier may cost, in sompi.
        #[arg(long, value_name = "SOMPI")]
        max_fee_sompi: u64,
        /// Name the class you accept signing in (an exported bundle is UNVERIFIED_REMOTE).
        #[arg(long, value_name = "LABEL")]
        accept_unverified_state: Option<String>,
        #[arg(long, value_name = "FILE")]
        out: Option<std::path::PathBuf>,
    },
    /// Step 3 (NO key): verify the signed bytes, relay them through any nodes, follow the bond (`<carrier>:0`) to registration.
    RegisterSubmit {
        signed: std::path::PathBuf,
        #[arg(long, value_delimiter = ',', value_name = "HOST:PORT,...", required = true)]
        relay: Vec<String>,
        #[arg(long, value_name = "N")]
        relay_min: Option<usize>,
        #[arg(long, value_name = "SOMPI")]
        max_fee_sompi: Option<u64>,
        #[arg(long)]
        no_wait: bool,
    },
    /// Inspect an exact outpoint in the Bond registry, or show the bonds registered to a key.
    Status {
        #[command(flatten)]
        key: KeyArgs,
        /// Inspect this exact `<txid>:<index>` in the chain's Bond registry. This mode is
        /// read-only and does not require a key. `--outpoint` and `--carrier` are aliases.
        #[arg(long, visible_alias = "outpoint", visible_alias = "carrier")]
        bond: Option<String>,
        /// A class id (128-hex) the chain knows. The registry read needs one internally; when
        /// omitted, this network's BASE-0/Floor class is used automatically.
        #[arg(long)]
        class_id: Option<String>,
    },
    /// Request retirement of a bond: sign the release the consensus rule already accepts.
    ///
    /// The collateral is released after the withdrawal delay, not immediately. Refuses while the
    /// bond has unresolved claims, because retiring then would pull the collateral out from under
    /// a live dispute.
    /// Declare which classes this bond will judge — the panel draw seats it only for these.
    ///
    /// The set is REPLACED, not merged, so `--declare` with nothing stands the bond down. Declare
    /// only classes this node can actually run: a seat that cannot serve is a seat that gets
    /// convicted, which is what makes the declaration a stake rather than a permission list.
    Capability {
        #[command(flatten)]
        key: KeyArgs,
        /// Which bond, as `<txid>:<index>`. Optional when this key holds exactly one.
        #[arg(long)]
        bond: Option<String>,
        /// A class id (128-hex) the chain knows — required, because the only RPC that reports a
        /// bond's registered key will not answer without one.
        #[arg(long)]
        class_id: Option<String>,
        /// Class ids (128-hex) to declare. Repeatable, or comma-separated. Omit to declare none.
        #[arg(long)]
        declare: Vec<String>,
        /// Build and price the carrier, print it, submit nothing.
        #[arg(long)]
        dry_run: bool,
        /// Submit. Without it the command stops after printing what it would do.
        #[arg(long)]
        yes: bool,
    },
    Retire {
        #[command(flatten)]
        key: KeyArgs,
        /// Which bond, as `<txid>:<index>`. Optional when this key holds exactly one.
        #[arg(long)]
        bond: Option<String>,
        /// A class id (128-hex) the chain knows — required, because the only RPC that reports a
        /// bond's reserved exposure will not answer without one. The node prints the class id it
        /// produces under; any registered class works, since the exposure belongs to the bond.
        #[arg(long)]
        class_id: Option<String>,
        /// Build and price the carrier, print it, submit nothing.
        #[arg(long)]
        dry_run: bool,
        /// Submit. Without it the command stops after printing what it would do.
        #[arg(long)]
        yes: bool,
    },
}

/// Parse a decimal BILI string (e.g. "10.5") into sompi (1 BILI = 1e8 sompi).
fn parse_msk_to_sompi(s: &str) -> Result<u64, CliError> {
    let (whole, frac) = match s.split_once('.') {
        Some((w, f)) => (w, f),
        None => (s, ""),
    };
    if whole.is_empty() && frac.is_empty() {
        return Err(CliError::new(exit::GENERIC, format!("invalid amount '{s}'")));
    }
    let whole: u64 =
        if whole.is_empty() { 0 } else { whole.parse().map_err(|_| CliError::new(exit::GENERIC, format!("invalid amount '{s}'")))? };
    if frac.len() > 8 || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return Err(CliError::new(exit::GENERIC, format!("amount '{s}' has >8 fractional digits (1 BILI = 1e8 sompi)")));
    }
    let frac_sompi: u64 = format!("{frac:0<8}").parse().map_err(|_| CliError::new(exit::GENERIC, format!("invalid amount '{s}'")))?;
    whole
        .checked_mul(100_000_000)
        .and_then(|w| w.checked_add(frac_sompi))
        .ok_or_else(|| CliError::new(exit::GENERIC, "amount overflow".to_string()))
}

fn prefix_of(network: &str) -> Result<kaspa_addresses::Prefix, CliError> {
    use std::str::FromStr;
    let net = kaspa_consensus_core::network::NetworkId::from_str(network)
        .map_err(|e| CliError::new(exit::GENERIC, format!("bad --network '{network}': {e}")))?;
    Ok(net.network_type().into())
}

fn key_gen(ctx: &node::Ctx, out: &str) -> CliResult {
    let prefix = prefix_of(&ctx.network)?;
    let addr = keys::generate(out, prefix)?;
    match ctx.output {
        OutputFormat::Human => {
            println!("Wrote a new ML-DSA-87 seed to {out} (mode 0600). BACK IT UP — it cannot be recovered.");
            println!("Address: {addr}");
        }
        OutputFormat::Json => println!("{}", serde_json::json!({ "ok": true, "file": out, "address": addr.to_string() })),
    }
    Ok(())
}

/// `misaka key import` (ADR-0063 D1, hardened by SA-1).
///
/// Two sources, and neither is argv or the environment: stdin, or a file whose PATH is the
/// argument and whose mode must be 0600. A seed passed as a value would be in `ps` output on
/// every host it ran on and in the shell history forever after; a seed in an environment variable
/// is inherited by every child this process spawns. There is deliberately no flag that takes one.
fn key_import(ctx: &node::Ctx, out: &str, hex_stdin: bool, hex_file: Option<&str>) -> CliResult {
    let source = match (hex_stdin, hex_file) {
        (true, None) => keys::SeedSource::Stdin,
        (false, Some(path)) => keys::SeedSource::File(path),
        (true, Some(_)) => {
            return Err(CliError::new(exit::GENERIC, "pass only one of --hex-stdin / --hex-file".to_string()));
        }
        (false, None) => {
            return Err(CliError::new(
                exit::GENERIC,
                "name a source for the seed: --hex-stdin (pipe the 64 hex characters in) or --hex-file <path> (mode 0600). \
                 The seed is never taken as a CLI value or from the environment. A mnemonic is not accepted either: this tree \
                 and the web wallet have no agreed BIP39 derivation to an ML-DSA-87 seed, so an import that guessed one would \
                 return a different address without saying so."
                    .to_string(),
            ));
        }
    };
    let prefix = prefix_of(&ctx.network)?;
    let addr = keys::import(out, prefix, source)?;
    match ctx.output {
        OutputFormat::Human => {
            println!("Imported an ML-DSA-87 seed to {out} (mode 0600).");
            println!("Address: {addr}");
        }
        OutputFormat::Json => println!("{}", serde_json::json!({ "ok": true, "file": out, "address": addr.to_string() })),
    }
    Ok(())
}

fn key_address(ctx: &node::Ctx, ks: &keys::KeySource) -> CliResult {
    let prefix = prefix_of(&ctx.network)?;
    let addr = ks.load_key()?.funding_address(prefix);
    match ctx.output {
        OutputFormat::Human => println!("{addr}"),
        OutputFormat::Json => println!("{}", serde_json::json!({ "ok": true, "address": addr.to_string() })),
    }
    Ok(())
}

/// `misaka key pubkey`: the public half of a key, in the forms the chain and the genesis tooling use.
///
/// Before this an operator had no way to read their own verification key from the CLI: a bond's
/// registered key was visible on chain (`misaka bond status`), but the key FILE it has to match was
/// not, so "is this the key my bond was registered under?" and "what goes in my card row?" had no
/// answer short of building a tool.
fn key_pubkey(ctx: &node::Ctx, ks: &keys::KeySource) -> CliResult {
    let prefix = prefix_of(&ctx.network)?;
    let key = ks.load_key()?;
    let public_key = faster_hex::hex_string(key.public_key());
    let addr = key.funding_address(prefix);
    let payload = faster_hex::hex_string(&addr.payload);
    let validator_id = key.validator_id.to_string();
    match ctx.output {
        OutputFormat::Human => {
            println!("verification key (ML-DSA-87, {} bytes):", key.public_key().len());
            println!("{public_key}");
            println!("address payload (P2PKH-ML-DSA-87): {payload}");
            println!("address:                           {addr}");
            println!("validator id:                      {validator_id}");
        }
        OutputFormat::Json => println!(
            "{}",
            serde_json::json!({
                "ok": true,
                "public_key": public_key,
                "public_key_bytes": key.public_key().len(),
                "address_payload": payload,
                "address": addr.to_string(),
                "validator_id": validator_id,
            })
        ),
    }
    Ok(())
}

#[derive(Subcommand, Debug)]
enum NodeCmd {
    /// The DAG as the node holds it: the sink (the selected chain's tip), the virtual DAA, the
    /// tips and the pruning point. With --chain-from <hash>, how the selected chain moved since
    /// that block — the chain blocks removed and added — which is what a reorg is, measured.
    DagInfo {
        /// A block hash this node once had as its sink (or any block): report the chain blocks
        /// removed from and added to the selected chain since it.
        #[arg(long, value_name = "HASH")]
        chain_from: Option<String>,
    },
    /// One-shot health check: ports, sync, versions, RPC surface.
    Doctor,
    /// Liveness probe for a watchdog: is the node ANSWERING and is its chain MOVING? Exits 0 when
    /// the wRPC answers within --timeout and the virtual DAA (or block count) advanced since the
    /// last probe within --stall-secs; exits 11 (WEDGED) when the RPC does not answer — the shape
    /// of the 2026-09-02 public-node hang, which `Restart=` never sees — and 12 (STALLED) when it
    /// answers but nothing has moved for --stall-secs. State lives in --state between runs.
    Liveness {
        /// Where the previous probe's DAA/block count/timestamps are kept (JSON).
        #[arg(long, default_value = "/var/lib/misaka/liveness.json")]
        state: std::path::PathBuf,
        /// No progress for this long is STALLED. Size it to several block intervals.
        #[arg(long, default_value_t = 900)]
        stall_secs: u64,
    },
    /// Print the host's SECURITY POSTURE from live state (ADR-0079 Decision 13): the confinement
    /// backend actually in force, the worker environment as a child actually receives it, every
    /// listening socket with its bind address and whether the acknowledgement variable was
    /// required, which processes hold key material, the artifact paths and their digests, and the
    /// interpreter fence read off the running node's own argv. Never printed from config, and
    /// `none` is reported honestly where a backend is missing. Exits 13 (EXPOSED) when a public
    /// entrance runs on a `none`-backend host or a public parser holds a key, 14 (DEGRADED) when
    /// there is no backend and nothing public behind it. Signed by nobody; earns nothing.
    SecurityReport {
        /// Probe this worker's manifest for the roots it verified at load. Optional: without it
        /// the artifact section reports paths and says it did not probe.
        #[arg(long)]
        worker: Option<std::path::PathBuf>,
        /// Recompute the SHA-256 of every artifact path from its BYTES. This is a full read — the
        /// hybrid class's artifact is 33 GiB — so it is opt-in.
        #[arg(long, default_value_t = false)]
        verify_artifacts: bool,
    },
    /// Show the effective local node RPC endpoints (the registry the node wrote, else the
    /// network defaults). Lets you see what `misaka validator` will auto-connect to.
    Endpoints,
    /// Start a local node for --network-id (port-free; peers via the DNS seeds). Forwards to
    /// `kaspad` with the network selected and an optional --profile; extra kaspad args after `--`.
    Start(NodeStartArgs),
}

#[derive(Subcommand, Debug)]
enum BootstrapCmd {
    /// Show the DNS seed domains + default P2P port for the network.
    Seeds,
    /// Resolve the DNS seeds to live peer IPs (debug; the normal path does this internally).
    Resolve,
}

#[derive(Subcommand, Debug)]
enum EvmCmd {
    /// Native BILI balance of an EVM address (`eth_getBalance`).
    Balance {
        /// 0x-prefixed 20-byte EVM address.
        #[arg(long)]
        address: String,
    },
    /// Next nonce of an EVM address (`eth_getTransactionCount`, latest).
    Nonce {
        #[arg(long)]
        address: String,
    },
    /// Estimate gas for a call (`eth_estimateGas`).
    EstimateGas {
        #[arg(long)]
        from: String,
        /// Destination address; omit for a contract-CREATE estimate.
        #[arg(long)]
        to: Option<String>,
        /// Value in sompi (scaled to wei by EVM_NATIVE_SCALE).
        #[arg(long, default_value_t = 0)]
        value: u64,
        /// 0x calldata.
        #[arg(long)]
        data: Option<String>,
    },
    /// Bridge BILI into the EVM lane: lock it for an EVM address (dry-run unless --yes). Claim the
    /// lock afterwards with `evm claim` against a mining node.
    DepositLock {
        /// The EVM address to credit — paste the EIP-55 checksummed form so a typo is caught.
        #[arg(long)]
        evm_address: String,
        /// Amount in sompi, locked into the deposit output.
        #[arg(long)]
        amount: u64,
        /// Claim-inclusion tip in sompi (at most the amount), paid to the block that executes the claim.
        #[arg(long, default_value_t = 0)]
        claim_tip: u64,
        /// Refund timeout as a DAA delta from the node's virtual DAA: claimable before it, refundable to this key after.
        #[arg(long, default_value_t = 1_000_000)]
        timeout_daa_delta: u64,
        /// Fee in sompi (default: mass-based).
        #[arg(long)]
        fee: Option<u64>,
        /// Actually broadcast (otherwise a dry-run preview).
        #[arg(long)]
        yes: bool,
        #[command(flatten)]
        key: KeyArgs,
    },
    /// Queue the claim of a deposit lock on this node (`submitEvmDepositClaim`); run it against a
    /// mining node so the claim is included.
    Claim {
        /// The lock outpoint `deposit-lock` printed, `txid_hex:index`.
        #[arg(long)]
        outpoint: String,
    },
    /// Refund an unclaimed deposit lock to this key once its refund timeout has passed (dry-run unless --yes). The lock entry is
    /// read by outpoint (`getPalwAcceptanceReads`, op 246); the spend is signed by this key's ML-DSA-87 funding key.
    Refund {
        /// The lock outpoint `deposit-lock` printed, `txid_hex:index`.
        #[arg(long)]
        outpoint: String,
        /// Fee in sompi.
        #[arg(long, default_value_t = 100_000)]
        fee: u64,
        /// Actually broadcast (otherwise a dry-run preview).
        #[arg(long)]
        yes: bool,
        #[command(flatten)]
        key: KeyArgs,
    },
    /// A read-only eth_call at latest (ADR-0089's doors answer any caller): --to <addr> --data <hex>.
    View {
        #[arg(long)]
        to: String,
        #[arg(long)]
        data: String,
    },
    /// EVM transaction lifecycle (`misaka_getEvmTxStatus`).
    #[command(subcommand)]
    Tx(EvmTxCmd),
}

#[derive(Subcommand, Debug)]
enum EvmTxCmd {
    /// One-shot status by tx hash.
    Status {
        /// 0x-prefixed 32-byte EVM tx hash.
        #[arg(long)]
        hash: String,
    },
    /// Poll the status until the tx is accepted (mined) or the timeout elapses.
    Wait {
        #[arg(long)]
        hash: String,
        /// Overall wait timeout, seconds.
        #[arg(long, default_value_t = 1800)]
        timeout: u64,
        /// Poll interval, seconds.
        #[arg(long, default_value_t = 2)]
        poll: u64,
    },
}

// Keep the historical bond exit available without forwarding diagnostic traffic generation.
const VALIDATOR_RECOVERY_COMMANDS: &[&str] = &["keygen", "unbond", "balance"];

mod argv_check;

fn main() -> std::process::ExitCode {
    // Even boxed command futures have construction/poll temporaries in debug builds.
    // Run the dispatcher on a bounded stack of its own so normal CLI invocations do
    // not depend on an operator changing the process stack limit (including --help).
    match std::thread::Builder::new().name("misaka-cli".into()).stack_size(64 * 1024 * 1024).spawn(cli_main) {
        Ok(worker) => worker.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
        Err(error) => {
            eprintln!("error: cannot start CLI dispatcher: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn cli_main() -> std::process::ExitCode {
    Box::pin(run_cli()).await
}

async fn run_cli() -> std::process::ExitCode {
    // Separate entry point. Never pass the inspected arguments to the dispatcher.
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--check-argv")) {
        return argv_check::run();
    }
    let cli = Cli::parse();
    if let Err(reason) = wallet::writer::configure(cli.writer.clone()) {
        eprintln!("{}", reason.msg);
        return std::process::ExitCode::FAILURE;
    }

    // Config layer (~/.misaka/config.toml). A malformed file is a hard error so a
    // typo is never silently ignored; a missing file is the empty default. Precedence
    // for each value: CLI flag > env var (both filled by clap) > config file > default.
    let cfg = match config::Config::load() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {}", e.msg);
            return std::process::ExitCode::from(e.code as u8);
        }
    };
    let network = node::resolve_network(cli.network.clone(), cfg.network_id.clone());
    let paid_devnet = None;
    #[cfg(all(unix, feature = "paid-devnet"))]
    let paid_devnet = if let [manifest, pin, economics] = cli.paid_devnet_profile.as_slice() {
        if network != "devnet-1" || !cli.rpc.as_deref().is_some_and(node::paid_devnet_rpc_is_loopback)
            || !matches!(&cli.command, Command::Mining(MiningCmd::ReviewMad2ServiceBonds { .. } | MiningCmd::SignMad2ServiceBond { .. }
                | MiningCmd::FundMad2ServiceBonds { .. } | MiningCmd::ReviewMad2Enrollment { .. } | MiningCmd::FundMad2Enrollment { .. }
                | MiningCmd::SignModelContainerBinding { .. } | MiningCmd::PrepareDevnetGenesisBinding { .. }
                | MiningCmd::ReviewPaidModel { .. } | MiningCmd::QuoteCanonicalModelWork { .. } | MiningCmd::PrepareMad2ModelProposal { .. } | MiningCmd::SignMad2ModelVote { .. }
                | MiningCmd::ModelMetadata(_) | MiningCmd::ReviewMad2ModelStop(_) | MiningCmd::SignMad2ModelStop { .. } | MiningCmd::PrepareMad2ModelStop { .. }
                | MiningCmd::PrepareMad2ModelQuorum { .. } | MiningCmd::SubmitPaidHex64 { .. }
                | MiningCmd::PrepareTb1Recovery { .. } | MiningCmd::AuthorizeTb1Recovery { .. } | MiningCmd::ReviewTb1Recovery { .. } | MiningCmd::FundTb1Recovery { .. }
                | MiningCmd::FundTb1EpochStart { .. } | MiningCmd::FundTb1Handover { .. } | MiningCmd::FundTb1RoleFreeze { .. }
                | MiningCmd::Tb1Direct(_) | MiningCmd::ProveTb1RoleIntent { .. } | MiningCmd::FundTb1RoleIntent { .. } | MiningCmd::ReviewTb1RoleIntent { .. }
                | MiningCmd::Tb1RoleIntentStatus { .. } | MiningCmd::ReviewTb1Enrollment { .. } | MiningCmd::ApproveTb1Enrollment { .. }
                | MiningCmd::FundTb1Release { .. } | MiningCmd::FundTb1JointReady { .. } | MiningCmd::FundTb1PanelClose { .. }
                | MiningCmd::FundTb1Ready { .. } | MiningCmd::FundTb1Vss { .. } | MiningCmd::ReviewTb1PanelIntake { .. }
                | MiningCmd::PrepareTb1PanelAssignments { .. } | MiningCmd::ServePaidPanelArchives { .. } | MiningCmd::ReviewTb1KeyTerms { .. } | MiningCmd::ProveTb1Keys { .. } | MiningCmd::BindTb1Keys { .. }
                | MiningCmd::ProveScheduleChannel { .. } | MiningCmd::PrepareScheduleReservation { .. } | MiningCmd::FundSchedulePlan { .. } | MiningCmd::ReviewG14Claim { .. } | MiningCmd::FollowPaidClaim { .. } | MiningCmd::ReviewContinuousAwards { .. }
                | MiningCmd::AssemblePaidExec { .. } | MiningCmd::SignPaidPanelDirection { .. } | MiningCmd::MinePaidSeries { .. } | MiningCmd::MinePaidAssignment { .. } | MiningCmd::FollowPaidRegistration { .. } | MiningCmd::RegisterPaidHex64 { .. } | MiningCmd::PaidHex64 { .. } | MiningCmd::Moe3SourceTemplate { .. })
                | Command::Wallet(WalletCmd::Falcon(_) | WalletCmd::NativePq(_))
                | Command::Bond(BondCmd::CapitalPreflight { .. } | BondCmd::AssignCapital { .. } | BondCmd::FundCapitalAssignment { .. }
                    | BondCmd::RegisterExport { .. } | BondCmd::RegisterSign { .. } | BondCmd::RegisterSubmit { .. }
                    | BondCmd::Status { .. } | BondCmd::Capability { .. } | BondCmd::Retire { .. })
                | Command::Wallet(WalletCmd::Utxo(UtxoCmd::List { .. }) | WalletCmd::Send { .. } | WalletCmd::QuoteSend { .. } | WalletCmd::PaymentReceipt { .. })
                | Command::Evm(EvmCmd::DepositLock { .. } | EvmCmd::Claim { .. } | EvmCmd::Refund { .. })
                | Command::Palw(PalwCmd::HfConsent { .. } | PalwCmd::HfProposal { .. } | PalwCmd::TirRegistration { .. } | PalwCmd::SubmitObject { .. }
                    | PalwCmd::Gc2Panel(_) | PalwCmd::Gc2Deal(_) | PalwCmd::Gc2Plan(_) | PalwCmd::Gc2Capacity(_)
                    | PalwCmd::NaturalTarget { .. } | PalwCmd::QuoteJobEconomics { .. } | PalwCmd::PrepareReviewJob { .. } | PalwCmd::ReviewJobStatus { .. } | PalwCmd::ReviewJobDelivery(_)
                    | PalwCmd::MinimalOperator(_) | PalwCmd::ResidentAuthority(_) | PalwCmd::SignReviewJob(_) | PalwCmd::ServiceReceipt{..} | PalwCmd::RestoreServicePacket{..}
                    | PalwCmd::ReviewFee(_) | PalwCmd::PendingReviewFees(_)
                    | PalwCmd::DeliveryReceipt(_) | PalwCmd::MarketLock(_) | PalwCmd::MarketPayout(_) | PalwCmd::PositionHoldings { .. }
                    | PalwCmd::TraceCache(_) | PalwCmd::PositionAccount { .. } | PalwCmd::Gc2Sync { .. } | PalwCmd::Gc2Materials { .. } | PalwCmd::Gc2CourtStorage(_)
                    | PalwCmd::AssignmentRefundQuote(_)
                    | PalwCmd::PositionTransfer { .. } | PalwCmd::PositionApprove { .. } | PalwCmd::PositionTransferFrom { .. }
                    | PalwCmd::PositionBuy { .. } | PalwCmd::PositionSell { .. } | PalwCmd::SourcePayment(_) | PalwCmd::PositiveSourcePayment{..} | PalwCmd::ServiceIncomeContract | PalwCmd::ServiceIncome{..} | PalwCmd::MarketCapacity{..} | PalwCmd::MarketCapacityContract
                    | PalwCmd::PositionResume { .. } | PalwCmd::PositionReceipt { .. } | PalwCmd::OrderReadContract | PalwCmd::OrderSettlement{..} | PalwCmd::AuctionStatus{..} | PalwCmd::PositionLimit{..} | PalwCmd::PositionCancel{..})) {
            eprintln!("paid Devnet profile requires devnet-1, a numeric loopback --rpc and a supported paid operation");
            return std::process::ExitCode::FAILURE;
        }
        match kaspa_consensus_core::config::paid_devnet::GenesisManifest::load_pinned(&network, manifest.as_ref(), pin)
            .and_then(|manifest| manifest.assemble(economics.as_ref()))
            .and_then(|mut params| {
                if let [path, digest] = cli.paid_native_pq.as_slice() {
                    params.install_paid_native_pq(path.as_ref(), digest)?;
                } else if !cli.paid_native_pq.is_empty() {
                    return Err("expected --paid-native-pq FILE SHA256".into());
                }
                if let [path, digest] = cli.paid_falcon.as_slice() {
                    params.install_paid_falcon(path.as_ref(), digest)?;
                } else if !cli.paid_falcon.is_empty() {
                    return Err("expected --paid-falcon FILE SHA256".into());
                }
                if let [path, digest] = cli.gc2_isolated_profile.as_slice() {
                    let manifest = kaspa_consensus_core::config::gc2_isolated::load_pinned(path.as_ref(), digest)?;
                    params.install_isolated_gc2_profile(manifest)?;
                    params.validate_palw_v2().map_err(|e| e.to_string())?;
                } else if !cli.gc2_isolated_profile.is_empty() {
                    return Err("expected --gc2-isolated-profile FILE SHA256".into());
                }
                if let [path, digest] = cli.gc2_capacity.as_slice() {
                    params.install_gc2_capacity_file(path.as_ref(), digest)?;
                    params.validate_palw_v2().map_err(|e| e.to_string())?;
                } else if !cli.gc2_capacity.is_empty() {
                    return Err("expected --gc2-capacity FILE SHA256".into());
                }
                if let [path, digest] = cli.minimal_gc2_activation.as_slice() {
                    params.install_isolated_policy_file(path.as_ref(), digest)?;
                    params.validate_palw_v2().map_err(|e| e.to_string())?;
                } else if !cli.minimal_gc2_activation.is_empty() {
                    return Err("expected --minimal-gc2-activation FILE SHA256".into());
                }
                if let [path, pin] = cli.common_role_release_v2.as_slice() {
                    params.install_isolated_role_release_v2_file(path.as_ref(), pin)?;
                }
                if let [path, pin] = cli.tb1_generation_rules.as_slice() {
                    params.install_isolated_tb1_generation_file(path.as_ref(), pin)?;
                } else if !cli.tb1_generation_rules.is_empty() {
                    return Err("expected --tb1-generation-rules FILE SHA256".into());
                }
                params.check_isolated_exec_annex_binding()?;
                Ok(params)
            }) {
            Ok(params) => Some(std::sync::Arc::new(params)),
            Err(reason) => { eprintln!("{reason}"); return std::process::ExitCode::FAILURE; }
        }
    } else { paid_devnet };
    let ctx = node::Ctx {
        paid_devnet,
        output: cli.output,
        network,
        rpc: cli.rpc.clone().or_else(|| cfg.node.wrpc_borsh.clone()),
        node_grpc: cli.node_grpc.clone().or_else(|| cfg.node.grpc.clone()),
        evm_rpc: cli.evm_rpc.clone().or_else(|| cfg.evm.rpc_url.clone()).unwrap_or_else(|| "http://127.0.0.1:8545".to_string()),
        timeout_secs: cli.timeout,
        quiet: cli.quiet,
        override_params_file: cli.override_params_file.clone(),
        palw_drill_genesis_salt: cli.palw_drill_genesis_salt.clone(),
    };

    if ctx.native_market_only() {
        let evm = match &cli.command {
            Command::Evm(_) | Command::Palw(PalwCmd::ModelEvmPosition { .. }) => true,
            #[cfg(unix)]
            Command::Wallet(WalletCmd::Falcon(_)) => true,
            _ => false,
        };
        if evm {
            eprintln!("This Genesis has no EVM or bridge. Use a native UTXO address for POSITION.");
            return std::process::ExitCode::FAILURE;
        }
    }

    // ADR-0122: a mining command takes the network the operator NAMED (the flag, the env, the
    // config file) and otherwise reads it from mining.toml or the running node, falling back to the
    // same `node::DEFAULT_NETWORK` every other command uses only when neither says.
    let named_network = cli.network.clone().or_else(|| cfg.network_id.clone());
    let profile =
        |args: &ProfileArgs| operator::profile::Profile::resolve(&args.overrides(), named_network.as_deref(), ctx.rpc.as_deref());

    // Each command has its own boxed future. A single giant async match allocated the
    // temporaries of every command in one poll frame, overflowing the process stack even for help.
    let ctx = &ctx;
    let named_network = &named_network;
    let task: std::pin::Pin<Box<dyn std::future::Future<Output = CliResult> + '_>> = match cli.command {
        Command::Init(args) => Box::pin(async move {
            match args.into_setup(named_network.clone(), ctx.rpc.clone()) {
                Ok(a) => operator::wizard::init(ctx, a).await,
                Err(e) => Err(e),
            }
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::PrepareTb1Recovery {
            template, readiness, output_packet, daa_shift, blue_shift,
        }) => Box::pin(async move {
            let network = ctx.network.parse().map_err(|_| CliError::new(exit::CONFIG, "invalid recovery network"))?;
            let (params, _) = wallet::chain_params(ctx, network)?;
            if !params.uses_genesis_contract() && !params.is_paid_devnet() {
                return Err(CliError::new(exit::CONFIG, "calendar requires a new Genesis contract"));
            }
            let (assignment, parent, clocks) = misaka_palw_remote::tb1_exposure::recovery_review::readiness::prepare(
                &params, &readiness, release_revision(), &template, &output_packet, daa_shift, blue_shift,
            ).await.map_err(|e| CliError::new(exit::GENERIC, e.to_string()))?;
            println!("{}", serde_json::json!({"assignment":assignment,"selectedParent":parent,"newSignatures":0,"calendar":clocks,"packet":output_packet}));
            Ok(())
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::AuthorizeTb1Recovery {
            readiness,
            local_rpc_port, custody, review_packet, approved_assignment, seat, output_signature,
        }) => Box::pin(async move {
            if !ctx.paid_network_selected() {
                return Err(CliError::new(exit::CONFIG, "TB1 recovery authorization requires a paid network"));
            }
            let network = ctx.network.parse().map_err(|_| CliError::new(exit::CONFIG, "invalid public network"))?;
            let (params, _) = wallet::chain_params(ctx, network)?;
            misaka_palw_remote::tb1_exposure::recovery_authorization::sign_common_recovery_file_reviewed(
                &params, local_rpc_port, &custody, &review_packet, approved_assignment, seat, &output_signature,
                readiness.as_deref().map(|p| (p, release_revision())),
            ).await.map_err(|e| CliError::new(exit::GENERIC, e.to_string()))?;
            println!("{}", serde_json::json!({"assignment":approved_assignment,"seat":seat,"signatureFile":output_signature}));
            Ok(())
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::ReviewTb1Recovery { pinned_block, approved_assignment, expected_transaction }) => Box::pin(async move {
            paid_submission::review_tb1_recovery(ctx, pinned_block, approved_assignment, expected_transaction).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::FundTb1Recovery {
            reviewed, local_rpc_port, approved_assignment, certificate, funding, output_packet,
        }) => Box::pin(async move {
            paid_submission::fund_tb1_recovery(ctx, reviewed, local_rpc_port, approved_assignment, &certificate, &funding, &output_packet).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::SignModelContainerBinding { key, reviewed, class, expected_container_root, opening, out }) => Box::pin(async move {
            paid_submission::binding::sign(ctx, &key.source(), reviewed, class, expected_container_root, &opening, &out).await
        }),
        #[cfg(all(unix, feature = "paid-devnet"))]
        Command::Mining(MiningCmd::PrepareDevnetGenesisBinding {
            reviewed, class, expected_inventory_root, expected_container_root, opening, out,
        }) => Box::pin(async move {
            paid_submission::binding::prepare_devnet_genesis(
                ctx, reviewed, class, expected_inventory_root, expected_container_root, &opening, &out,
            ).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::QuoteCanonicalModelWork {
            reviewed, candidate, meter, maximum_input_tokens, maximum_generated_tokens, json,
        }) => Box::pin(async move {
            canonical_meter_quote::run(ctx, reviewed, &candidate, &meter,
                maximum_input_tokens, maximum_generated_tokens, json).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::InspectPaidInputs { manifest }) => Box::pin(async move {
            paid_submission::input_inspection::run(ctx, &manifest)
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::ReviewPaidModel { reviewed, class, disclosure }) => Box::pin(async move {
            paid_submission::review_paid_model(ctx, reviewed, &class, disclosure.as_deref()).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::PrepareMad2ModelProposal { reviewed, candidate, request, output_packet }) => Box::pin(async move {
            let node = wallet::connect(ctx).await?;
            let pinned_block = reviewed.resolve_at(&node).await?;
            let (view, head) = paid_submission::mad2_intake_carriage(&node, pinned_block).await?;
            let packet = misaka_cli::paid_hex64::prepare_proposal_at(&node.params, &view.state, head.daa_score, &candidate, &request)
                .map_err(|why| CliError::new(exit::GENERIC, why.to_string()))?;
            paid_submission::save(&output_packet, pinned_block, &node.params, &packet)?;
            println!("{packet}");
            Ok(())
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::PrepareMad2ModelQuorum { reviewed, manifest, request, output_packet }) => Box::pin(async move {
            let node = wallet::connect(ctx).await?;
            let pinned_block = reviewed.resolve_at(&node).await?;
            let (view, head) = paid_submission::mad2_intake_carriage(&node, pinned_block).await?;
            let packet = misaka_cli::mad2_vote::prepare_quorum_packet(&node.params, &view.state, head.daa_score, &manifest, &request)
                .map_err(|why| CliError::new(exit::GENERIC, why.to_string()))?;
            paid_submission::save(&output_packet, pinned_block, &node.params, &packet)?;
            println!("{packet}");
            Ok(())
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::SignMad2ModelVote {
            reviewed, model, anchor, commitment, decision, manifest, candidate, slot, directory,
        }) => Box::pin(async move {
            use kaspa_rpc_core::api::rpc::RpcApi;
            let fail = |why: String| CliError::new(exit::GENERIC, why);
            if !ctx.paid_network_selected() {
                return Err(fail("model vote requires a public network profile".into()));
            }
            let node = wallet::connect(ctx).await?;
            let pinned_block = reviewed.resolve_at(&node).await?;
            paid_submission::check_paid_profile(&node).await?;
            let (view, head) = paid_submission::selected_carriage(&node, pinned_block).await?;
            let response = node.client.get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest {
                view: "mad2-admission".into(), key: model.to_string(),
            }).await.map_err(|e| fail(e.to_string()))?;
            let report: serde_json::Value = serde_json::from_str(&response.view_json).map_err(|e| fail(e.to_string()))?;
            let latest = &report["model"]["latestProposal"];
            if !response.available || !response.found || report["selectedBlock"] != pinned_block.to_string()
                || report["selectedDaa"] != head.daa_score || report["model"]["model"] != model.to_string()
                || latest["anchor"] != anchor.to_string() || latest["state"] != "VOTING"
                || (decision == "yes" && report["model"]["stopped"].as_bool() != Some(false))
                || latest["deadlineExclusive"].as_u64().is_none_or(|end| response.now_daa >= end)
                || node.client.get_block_dag_info().await.map_err(|e| fail(e.to_string()))?.sink != pinned_block {
                return Err(fail("model proposal is no longer open at the pinned sink".into()));
            }
            let signature = misaka_cli::mad2_vote::sign(&node.params, &view.state, head.daa_score, &manifest, candidate,
                anchor, commitment, decision == "yes", slot, directory).map_err(|e| fail(e.to_string()))?;
            println!("{signature}");
            Ok(())
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::ModelMetadata(action)) =>
            Box::pin(paid_submission::model_metadata::run(ctx, action)),
        #[cfg(unix)]
        Command::Mining(MiningCmd::ReviewMad2ModelStop(terms)) =>
            Box::pin(paid_submission::model_stop::run(ctx, terms, paid_submission::model_stop::Operation::Review)),
        #[cfg(unix)]
        Command::Mining(MiningCmd::SignMad2ModelStop { terms, slot, directory, approved_message }) =>
            Box::pin(paid_submission::model_stop::run(ctx, terms, paid_submission::model_stop::Operation::Sign {
                slot, directory, approved_message,
            })),
        #[cfg(unix)]
        Command::Mining(MiningCmd::PrepareMad2ModelStop { terms, signatures, funding, journal, approved_message, output_packet }) =>
            Box::pin(paid_submission::model_stop::run(ctx, terms, paid_submission::model_stop::Operation::Fund {
                signatures, funding, journal, approved_message, output_packet,
            })),
        #[cfg(unix)]
        Command::Mining(MiningCmd::ReviewMad2ServiceBonds { reviewed, manifest }) => Box::pin(async move {
            let node = wallet::connect(ctx).await?;
            let pinned_block = reviewed.resolve_at(&node).await?;
            let (view, head) = paid_submission::mad2_intake_carriage(&node, pinned_block).await?;
            let review = misaka_cli::mad2_enrollment::service::review(&node.params, &view.state, head.daa_score, &manifest)
                .map_err(|why| CliError::new(exit::GENERIC, why.to_string()))?;
            println!("{review}");
            Ok(())
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::SignMad2ServiceBond { reviewed, manifest, slot, approved_message, owner_seed }) => Box::pin(async move {
            let consent = paid_submission::sign_mad2_service_bond(
                ctx, reviewed, &manifest, slot, approved_message, &owner_seed,
            ).await?;
            println!("{}", serde_json::json!(consent));
            Ok(())
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::FundMad2ServiceBonds { reviewed, manifest, signatures, funding, output_transaction }) => Box::pin(async move {
            paid_submission::fund_mad2_service_bonds(ctx, reviewed, &manifest, &signatures, &funding, &output_transaction).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::ReviewMad2Enrollment { reviewed, manifest, class }) => Box::pin(async move {
            use kaspa_rpc_core::api::rpc::RpcApi;
            let fail = |why: String| CliError::new(exit::GENERIC, why);
            if !ctx.paid_network_selected() {
                return Err(fail("committee review requires a public network profile".into()));
            }
            let node = wallet::connect(ctx).await?;
            let pinned_block = reviewed.resolve_at(&node).await?;
            paid_submission::check_paid_profile(&node).await?;
            let (view, head) = paid_submission::selected_carriage(&node, pinned_block).await?;
            let review = misaka_cli::mad2_enrollment::review_at(&node.params, &view.state, head.daa_score, &manifest, class)
                .map_err(|e| fail(e.to_string()))?;
            if node.client.get_block_dag_info().await.map_err(|e| fail(e.to_string()))?.sink != pinned_block {
                return Err(fail("selected tip changed during committee review".into()));
            }
            println!("{}", review.report);
            Ok(())
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::FundMad2Enrollment { reviewed, manifest, class, expected_container_root, funding, output_packet }) => Box::pin(async move {
            paid_submission::fund_mad2_enrollment(ctx, reviewed, &manifest, class, expected_container_root, &funding, &output_packet).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::FundTb1EpochStart { pinned_block, successor_authority, funding, output_packet }) => Box::pin(async move {
            paid_submission::fund_tb1_epoch_start(ctx, pinned_block, successor_authority, &funding, &output_packet).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::FundTb1Handover { pinned_block, successor_authority, certificate, funding, output_packet }) => Box::pin(async move {
            paid_submission::fund_tb1_handover(ctx, pinned_block, successor_authority, &certificate, &funding, &output_packet).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::ReviewTb1Enrollment { mandate, duty_policy }) => Box::pin(async move {
            paid_submission::role_intent::enrollment(&mandate, &duty_policy, None)
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::ApproveTb1Enrollment { mandate, duty_policy, approved, role, seed, approval_out }) => Box::pin(async move {
            paid_submission::role_intent::enrollment(&mandate, &duty_policy, Some((approved, &role, &seed, &approval_out)))
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::Tb1Direct(args)) => Box::pin(paid_submission::direct::run(ctx, args)),
        #[cfg(unix)]
        Command::Mining(MiningCmd::ProveTb1RoleIntent { pinned_block, round, terms, bond, operator_seed, custody, output_request }) => Box::pin(async move {
            paid_submission::role_intent::prove(ctx, pinned_block, round, &terms, &bond, &operator_seed, &custody, &output_request).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::Tb1RoleIntentStatus { pinned_block, round }) => Box::pin(async move {
            paid_submission::role_intent::status(ctx, pinned_block, round).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::ReviewTb1RoleIntent { request }) => Box::pin(async move {
            paid_submission::role_intent::review(&request)
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::FundTb1RoleIntent { pinned_block, request, approved, withdraw, owner_seed, journal, funding, output_packet }) => Box::pin(async move {
            paid_submission::role_intent::fund(ctx, pinned_block, &request, approved, withdraw, &owner_seed, &journal, &funding, &output_packet).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::FundTb1RoleFreeze { pinned_block, terms, funding, output_packet }) => Box::pin(async move {
            paid_submission::fund_tb1_role_freeze(ctx, pinned_block, terms.as_deref(), &funding, &output_packet).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::FundTb1Release { stage, pinned_block, purpose, close, batch_block, files, funding, output_packet }) => Box::pin(async move {
            paid_submission::fund_tb1_release(ctx, stage, pinned_block, &purpose, close, batch_block, &files, &funding, &output_packet).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::FundTb1JointReady { pinned_block, assignment, funding, output_packet }) => Box::pin(async move {
            paid_submission::fund_tb1_joint_ready(ctx, pinned_block, assignment, &funding, &output_packet).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::ReviewTb1PanelIntake { pinned_block, exec_close }) => Box::pin(async move {
            paid_submission::review_panel_intake(ctx, pinned_block, exec_close).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::ReviewContinuousAwards { peers, first_claim, second_claim, shared_exec, recovered_original, observed_award }) => Box::pin(async move {
            paid_submission::continuous_awards::review(ctx, peers, first_claim, second_claim, shared_exec, recovered_original.as_deref(), observed_award.as_deref()).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::FollowPaidClaim { assignment, series_manifest, series_sha256, series_outbox,
            request, output_packet, watch_until_daa, inspect_authority }) => Box::pin(async move {
            let selector = paid_submission::miner_series::follower::Selector::load(
                &assignment, series_manifest, series_sha256, series_outbox, ctx.paid_devnet.is_some(),
            )?;
            let grant = misaka_cli::paid_hex64::AssignmentClaimAuthorization::load(&request)
                .map_err(|e| CliError::new(exit::GENERIC, e.to_string()))?;
            selector.check_grant(&grant)?;
            if inspect_authority {
                let opening = grant.job_opening().map_err(|e| CliError::new(exit::GENERIC, e.to_string()))?;
                let inputs = grant.inspect_funding().map_err(|e| CliError::new(exit::GENERIC, e.to_string()))?;
                let stage = if grant.award { "award" } else if grant.actor.is_some() { "replay" } else { "final" };
                let mut report = serde_json::json!({"slot":grant.slot,"stage":stage,"actor":grant.actor,"fundingInputs":inputs,"jobOpening":opening});
                selector.describe(&mut report);
                println!("{report}");
                return Ok(());
            }
            paid_submission::selected_replay::follow(ctx, selector, grant, &output_packet, watch_until_daa).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::ReviewG14Claim { pinned_block, claim, require_original, final_marker }) => Box::pin(async move {
            paid_submission::review_g14_claim(ctx, pinned_block, claim, require_original, final_marker).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::ServePaidPanelArchives { listen, received_material_dir, provider_seed, close_authority }) => Box::pin(async move {
            paid_submission::panel_archive::serve(ctx, listen, &received_material_dir, &provider_seed, close_authority.as_deref()).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::PrepareTb1PanelAssignments { pinned_block, exec_close, materials, received_material_dir, provider_seed, output_assignments }) => Box::pin(async move {
            paid_submission::prepare_panel_assignments(ctx, pinned_block, exec_close, materials.as_deref(), received_material_dir.as_deref(), &provider_seed, &output_assignments).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::FundTb1PanelClose { pinned_block, signed_close, funding, output_packet }) => Box::pin(async move {
            paid_submission::fund_panel_close(ctx, pinned_block, &signed_close, &funding, &output_packet).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::FundTb1Ready { pinned_block, purpose, signed_ready, funding, output_packet }) => Box::pin(async move {
            paid_submission::fund_tb1_ready(ctx, pinned_block, &purpose, &signed_ready, &funding, &output_packet).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::FundTb1Vss { pinned_block, purpose, preceding_cut, signed_vss, funding, output_packet }) => Box::pin(async move {
            paid_submission::fund_tb1_vss(ctx, pinned_block, &purpose, preceding_cut, &signed_vss, &funding, &output_packet).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::PrepareTb1Keys { custody, existing_only, schedule_channel }) => Box::pin(async move {
            use misaka_palw_remote::tb1_exposure::common_keys::{existing_common_role_keys, prepare_common_role_keys};
            let keys = if schedule_channel { misaka_palw_remote::tb1_exposure::common_keys::schedule_channel_key(&custody,existing_only) } else if existing_only { existing_common_role_keys(&custody) } else { prepare_common_role_keys(&custody) }
                .map_err(|e| CliError::new(exit::GENERIC, e.to_string()))?;
            println!("{keys}");
            Ok(())
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::PrepareScheduleReservation {request,candidate_policy,output_dir}) => Box::pin(async move {
            schedule_control::reserve(ctx,&request,&candidate_policy,&output_dir).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::PrepareExecCreditTerminal {action,network_domain,policy_generation,work,reservation,output_packet}) => Box::pin(async move {
            schedule_control::terminal(action,network_domain,policy_generation,work,reservation,&output_packet)
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::ProveScheduleChannel {pinned_block,plan_body,seat,custody,output_proofs}) => Box::pin(async move {
            paid_submission::prove_schedule_channel(ctx,pinned_block,&plan_body,seat,&custody,&output_proofs).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::FundSchedulePlan {pinned_block,plan_body,proofs,funding,output_packet,candidate_policy}) => Box::pin(async move {
            paid_submission::fund_schedule_plan(ctx,pinned_block,&plan_body,&proofs,&funding,&output_packet,candidate_policy.as_deref()).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::ReviewTb1KeyTerms { pinned_block, assignment, event_service, output_successor_proposal, funding }) => Box::pin(async move {
            paid_submission::review_tb1_key_terms(ctx, pinned_block, assignment, event_service, output_successor_proposal.as_deref(), funding.as_deref()).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::ProveTb1Keys { pinned_block, assignment, seat, custody, output_proofs, split_terms, successor_proposal, funding }) => Box::pin(async move {
            paid_submission::prove_tb1_keys(ctx, pinned_block, assignment, seat, &custody, &output_proofs, split_terms, successor_proposal.as_deref(), funding.as_deref()).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::BindTb1Keys { pinned_block, pinned_block_file, assignment, seat, owner_seed, custody, proofs_file, owner_journal, funding, output_packet, split_terms, successor_proposal }) => Box::pin(async move {
            paid_submission::prepare_tb1_binding(ctx, pinned_block, pinned_block_file.as_deref(), assignment, seat, &owner_seed, custody.as_deref(), proofs_file.as_deref(), owner_journal.as_deref(), &funding, &output_packet, split_terms, successor_proposal.as_deref()).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::AssemblePaidExec {
            registration_packet, inbox, expected_drafts, funding, panel_signers, output_packet, manifest, outbox, checkpoint,
        }) => Box::pin(async move {
            match (manifest, inbox, outbox, funding, panel_signers, output_packet) {
                (Some(manifest), Some(inbox), Some(outbox), None, None, None) =>
                    paid_submission::producer_exec::run_manifest(ctx, &manifest, &inbox, &outbox, checkpoint).await,
                (None, inbox, None, Some(funding), Some(panel_signers), Some(output_packet)) =>
                    paid_submission::producer_exec::assemble(ctx, &registration_packet, inbox.as_deref(),
                        expected_drafts.map(usize::from), &funding, &panel_signers, &output_packet).await,
                _ => Err(CliError::new(exit::GENERIC, "invalid EXEC producer mode".to_owned())),
            }
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::SignPaidPanelDirection { authority }) => Box::pin(async move {
            paid_submission::panel_directions::sign(ctx, &authority).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::MinePaidSeries { manifest, manifest_sha256, after_selected_final, outbox, inspect_authority, inspect_rewards, expected_reward_peer, compare_reward_peer, service_recipient, service_successor, quote, checkpoint }) => Box::pin(async move {
            paid_submission::miner_series::run(ctx, &manifest, manifest_sha256.as_deref(), after_selected_final, &outbox, inspect_authority, inspect_rewards, expected_reward_peer.as_deref(), &compare_reward_peer, service_recipient, &service_successor, quote, checkpoint).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::MinePaidAssignment { assignment, request, mine_request, registration_output, original_output, panel_signers }) => Box::pin(async move {
            paid_submission::mine_assignment(ctx, assignment, &request, &mine_request, &registration_output, &original_output, panel_signers.as_deref()).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::RegisterPaidHex64 { pinned_block, preparation, request, output_packet, mine_request, original_output }) => Box::pin(async move {
            let node = wallet::connect(ctx).await?;
            paid_submission::check_paid_profile(&node).await?;
            let fail = |why: String| CliError::new(exit::GENERIC, why);
            let (view, head) = paid_submission::selected_carriage(&node, pinned_block).await?;
            let rounds = view.state.tb1_prepared_mining_pair(preparation, view.parent).map_err(|e| fail(e.to_string()))?
                .ok_or_else(|| fail("no qualified EXEC/PANEL preparation at the selected parent".into()))?;
            let packet = misaka_cli::paid_registration::prepare_online(&node.client, &node.params, &view.state, preparation, &rounds, &head, &request).await
                .map_err(|e| fail(e.to_string()))?;
            let miner = mine_request.as_deref().map(misaka_cli::paid_hex64::MinerAuthorization::load)
                .transpose().map_err(|e| fail(e.to_string()))?;
            if let Some(output) = &original_output {
                if output == &output_packet { return Err(fail("registration and Original require distinct packet paths".into())); }
                paid_submission::check_new_miner_output(output)?;
            }
            if let Some(auth) = &miner {
                if packet["slot"].as_u64() != Some(auth.slot()) {
                    return Err(fail("miner authorization selects a different registered slot".into()));
                }
                paid_submission::check_miner_registration_packet(&node.params, &view.state, auth, &packet)?;
                if packet["requiresPanelPayees"].as_bool() == Some(true) {
                    let daa = packet["candidateDaa"].as_u64().ok_or_else(|| fail("missing registration candidate DAA".into()))?;
                    let actors = auth.mining_actors(&view.state).map_err(|e| fail(e.to_string()))?;
                    paid_submission::panel_directions::check_coverage(&node.params, daa, &packet, actors)?;
                }
            }
            paid_submission::save(&output_packet, pinned_block, &node.params, &packet)?;
            if let (Some(auth), Some(output)) = (miner, original_output) {
                paid_submission::submit(ctx, &output_packet).await?;
                return paid_submission::follow_registration(ctx, &output_packet, auth, &output, false).await;
            }
            println!("{packet}");
            Ok(())
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::Moe3SourceTemplate { original_block, output_request }) => Box::pin(async move {
            paid_submission::moe3_source_template(ctx, original_block, output_request.as_deref()).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::PaidHex64 { pinned_block, request, output_packet }) => Box::pin(async move {
            let node = wallet::connect(ctx).await?;
            paid_submission::check_paid_profile(&node).await?;
            let (verified, header) = paid_submission::selected_carriage(&node, pinned_block).await?;
            let raw=misaka_cli::paid_hex64::read(&request,64<<10).map_err(|why| CliError::new(exit::GENERIC,why.to_string()))?;
            if let Some(fees)=misaka_cli::paid_hex64::direct_fallback_fees(&raw).map_err(|why| CliError::new(exit::GENERIC,why.to_string()))? {
                if let Some((_,reason))=paid_submission::fee_inputs_hold(&node,&fees).await? {
                    return Err(CliError::new(exit::GENERIC,reason.to_string()));
                }
            }
            let packet = misaka_cli::paid_hex64::prepare_online_bytes(&node.client, &node.params, &verified.state, &request, &header,&raw).await
                .map_err(|why| CliError::new(exit::GENERIC, why.to_string()))?;
            if let Some(path) = output_packet {
                paid_submission::save(&path, pinned_block, &node.params, &packet)?;
            }
            println!("{packet}");
            Ok(())
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::FollowPaidRegistration { registration_packet, request, output_packet, shared_exec }) => Box::pin(async move {
            let auth = misaka_cli::paid_hex64::MinerAuthorization::load(&request)
                .map_err(|e| CliError::new(exit::GENERIC, e.to_string()))?;
            paid_submission::follow_registration(ctx, &registration_packet, auth, &output_packet, shared_exec).await
        }),
        #[cfg(unix)]
        Command::Mining(MiningCmd::SubmitPaidHex64 { packet, follow_original }) => Box::pin(async move {
            if follow_original { return paid_submission::follow_original(ctx, &packet).await; }
            paid_submission::submit(ctx, &packet).await
        }),
        Command::Mining(MiningCmd::Setup(args)) => Box::pin(async move {
            match args.into_setup(named_network.clone(), ctx.rpc.clone()) {
                Ok(a) => operator::wizard::run(ctx, operator::wizard::Purpose::Mine, a).await,
                Err(e) => Err(e),
            }
        }),
        Command::Verifier(VerifierCmd::Setup(args)) => Box::pin(async move {
            match args.into_setup(named_network.clone(), ctx.rpc.clone()) {
                Ok(a) => operator::wizard::run(ctx, operator::wizard::Purpose::Verify, a).await,
                Err(e) => Err(e),
            }
        }),
        Command::Mining(MiningCmd::Status { profile: args, watch }) => Box::pin(async move {
            match profile(&args) {
                Ok(p) => operator::status::run(ctx, p, watch).await,
                Err(e) => Err(e),
            }
        }),
        Command::Mining(MiningCmd::Start { profile: args, detach, print_command, service }) => Box::pin(async move {
            match profile(&args) {
                Ok(p) => {
                    // The supervisor a detach or a unit starts is this same profile, named the same way.
                    let mut relaunch = vec!["--network".to_string(), p.network.clone()];
                    if let Some(rpc) = &ctx.rpc {
                        relaunch.extend(["--rpc".to_string(), rpc.clone()]);
                    }
                    relaunch.extend(["mining".to_string(), "run".to_string()]);
                    relaunch.extend(args.relaunch_args());
                    let mode =
                        operator::supervisor::StartMode { detach, print_command, service, role: operator::supervisor::Role::Miner };
                    operator::supervisor::start(ctx, p, mode, &|| profile(&args), &relaunch).await
                }
                Err(e) => Err(e),
            }
        }),
        Command::Mining(MiningCmd::Stop { profile: args, drain, force, grace }) => Box::pin(async move {
            match profile(&args) {
                Ok(p) => operator::supervisor::stop(ctx, p, drain, force, grace).await,
                Err(e) => Err(e),
            }
        }),
        Command::Mining(MiningCmd::Run { profile: args, verifier }) => Box::pin(async move {
            match profile(&args) {
                Ok(p) => match operator::supervisor::plan(
                    &p,
                    if verifier { operator::supervisor::Role::Verifier } else { operator::supervisor::Role::Miner },
                ) {
                    Ok(plan) => operator::supervisor::run_supervisor(plan, false, &|| profile(&args)).await,
                    Err(f) => Err(CliError::new(f.exit, f.render())),
                },
                Err(e) => Err(e),
            }
        }),
        Command::Doctor(args) => Box::pin(async move {
            match profile(&args.profile) {
                Ok(p) => operator::doctor::run(ctx, p, &args.areas, args.strict).await,
                Err(e) => Err(e),
            }
        }),
        Command::Work(WorkCmd::List { profile: args }) => Box::pin(async move {
            match profile(&args) {
                Ok(p) => operator::work_cmd::list(ctx, p).await,
                Err(e) => Err(e),
            }
        }),
        Command::Work(WorkCmd::Show { id, profile: args }) => Box::pin(async move {
            match profile(&args) {
                Ok(p) => operator::work_cmd::show(ctx, p, &id).await,
                Err(e) => Err(e),
            }
        }),
        Command::Work(WorkCmd::Why { id, profile: args }) => Box::pin(async move {
            match profile(&args) {
                Ok(p) => operator::work_cmd::why(ctx, p, &id).await,
                Err(e) => Err(e),
            }
        }),
        Command::Dashboard { listen, public, profile: args } => {
            Box::pin(async move { operator::dashboard::run(&listen, public, &|| profile(&args)).await })
        }
        Command::Rewards { profile: args } => Box::pin(async move {
            match profile(&args) {
                Ok(p) => operator::roles::rewards(ctx, p).await,
                Err(e) => Err(e),
            }
        }),
        Command::Verifier(VerifierCmd::Status { profile: args }) => Box::pin(async move {
            match profile(&args) {
                Ok(p) => operator::roles::verifier_status(ctx, p).await,
                Err(e) => Err(e),
            }
        }),
        Command::Verifier(VerifierCmd::Start { profile: args, detach, print_command }) => Box::pin(async move {
            match profile(&args) {
                Ok(p) => {
                    let mut relaunch = vec!["--network".to_string(), p.network.clone()];
                    if let Some(rpc) = &ctx.rpc {
                        relaunch.extend(["--rpc".to_string(), rpc.clone()]);
                    }
                    relaunch.extend(["mining".to_string(), "run".to_string(), "--verifier".to_string()]);
                    relaunch.extend(args.relaunch_args());
                    let mode = operator::supervisor::StartMode {
                        detach,
                        print_command,
                        service: false,
                        role: operator::supervisor::Role::Verifier,
                    };
                    operator::supervisor::start(ctx, p, mode, &|| profile(&args), &relaunch).await
                }
                Err(e) => Err(e),
            }
        }),
        Command::Verifier(VerifierCmd::Stop { profile: args, force }) => Box::pin(async move {
            match profile(&args) {
                Ok(p) => operator::supervisor::stop(ctx, p, false, force, None).await,
                Err(e) => Err(e),
            }
        }),
        Command::Model(ModelCmd::List { profile: args, classes_only }) => Box::pin(async move {
            match profile(&args) {
                Ok(p) if classes_only => operator::market::model_candidates(ctx, p).await,
                Ok(p) => operator::market::model_list(ctx, p).await,
                Err(e) => Err(e),
            }
        }),
        Command::Model(ModelCmd::Status { model, profile: args }) => Box::pin(async move {
            match profile(&args) {
                Ok(p) => palw_model_ops::status(ctx, p, model).await,
                Err(e) => Err(e),
            }
        }),
        Command::Model(ModelCmd::Inspect { artifact, profile: args }) => Box::pin(async move {
            match profile(&args) {
                Ok(p) => palw_model_ops::inspect(ctx, p, artifact).await,
                Err(e) => Err(e),
            }
        }),
        Command::Model(ModelCmd::Preflight { artifact, model, profile: args }) => Box::pin(async move {
            {
                if model_preflight::is_model(&artifact) {
                    // A model is judged from its headers, locally: no node, no profile.
                    model_preflight::model_preflight(ctx, &artifact, &model).await
                } else {
                    match profile(&args) {
                        Ok(p) => palw_model_ops::preflight(ctx, p, artifact).await,
                        Err(e) => Err(e),
                    }
                }
            }
        }),
        Command::Model(ModelCmd::Registration { id, profile: args }) => Box::pin(async move {
            match profile(&args) {
                Ok(p) => palw_model_ops::registration(ctx, p, id).await,
                Err(e) => Err(e),
            }
        }),
        Command::Model(ModelCmd::Readiness { class_id, profile: args }) => Box::pin(async move {
            match profile(&args) {
                Ok(p) => palw_model_ops::readiness(ctx, p, class_id).await,
                Err(e) => Err(e),
            }
        }),
        Command::Model(ModelCmd::Certify { class_id, yes, profile: args }) => Box::pin(async move {
            match profile(&args) {
                Ok(p) => palw_model_ops::certify(ctx, p, class_id, yes).await,
                Err(e) => Err(e),
            }
        }),
        Command::Model(ModelCmd::Add {
            model,
            artifact,
            manifest,
            prompt_lane,
            seat_ms_per_position,
            yes,
            no_wait,
            sponsor,
            pack_gate,
            quote,
            relay,
            relay_min,
            max_fee_sompi,
            export_bundle,
            owner_pubkey,
            payer_address,
            quote_rpc,
            allow_single_rpc,
            pin,
            accept_unverified_state,
            profile: args,
        }) => Box::pin(async move {
            match (profile(&args), sponsor.resolve()) {
                (Ok(p), Ok(sponsor)) => {
                    let a = operator::model_add::ModelAddArgs {
                        model,
                        artifact,
                        manifest,
                        prompt_lane,
                        seat_ms_per_position,
                        yes,
                        no_wait,
                        sponsor,
                        pack_gate,
                        remote: operator::model_remote::RemoteArgs {
                            quote_only: quote,
                            relay,
                            relay_min,
                            max_wallet_sompi: max_fee_sompi,
                            export_bundle,
                            owner_pubkey,
                            payer_address,
                            quote_rpc,
                            single_rpc: allow_single_rpc,
                            pin,
                            accept_unverified_state,
                        },
                    };
                    operator::model_add::run(ctx, p, a).await
                }
                (Err(e), _) | (_, Err(e)) => Err(e),
            }
        }),
        Command::Model(ModelCmd::Sign {
            bundle,
            key_file,
            key_stdin,
            payer_key_file,
            owner_only,
            carrier_only,
            expect_class,
            expect_root,
            expect_owner,
            max_fee_sompi,
            pin,
            pin_from_own_node,
            accept_unverified_state,
            out,
            yes,
        }) => Box::pin(async move {
            {
                operator::model_bundle::sign(
                    ctx,
                    operator::model_bundle::SignArgs {
                        bundle,
                        key_file,
                        key_stdin,
                        payer_key_file,
                        owner_only,
                        carrier_only,
                        expect: operator::model_bundle::ExpectArgs { class: expect_class, root: expect_root, owner: expect_owner },
                        max_fee_sompi,
                        pin,
                        pin_from_own_node,
                        accept_unverified_state,
                        out,
                        yes,
                    },
                )
                .await
            }
        }),
        Command::Model(ModelCmd::Submit {
            signed,
            relay,
            relay_min,
            expect_class,
            expect_root,
            expect_owner,
            max_fee_sompi,
            allow_duplicate,
            no_wait,
            pin,
            yes,
        }) => Box::pin(async move {
            {
                operator::model_bundle::submit(
                    ctx,
                    operator::model_bundle::SubmitArgs {
                        signed,
                        relay,
                        relay_min,
                        expect: operator::model_bundle::ExpectArgs { class: expect_class, root: expect_root, owner: expect_owner },
                        max_fee_sompi,
                        allow_duplicate,
                        no_wait,
                        pin,
                        yes,
                    },
                )
                .await
            }
        }),
        Command::Model(ModelCmd::Verify { signed, class, root, owner, pin }) => Box::pin(async move {
            operator::remote_proof::verify(ctx, operator::remote_proof::VerifyArgs { signed, class, root, owner, pin }).await
        }),
        Command::Model(ModelCmd::Onboard(cmd)) => Box::pin(async move {
            match cmd {
                OnboardCmd::EnvelopeExport { registration, bond, valid_from, valid_until, out } => {
                    operator::model_onboard::envelope_export(ctx, &registration, &bond, valid_from, valid_until, &out)
                }
                OnboardCmd::EnvelopeSign { request, key, expect_bond, out } => {
                    operator::model_onboard::envelope_sign(ctx, &request, &key.source(), expect_bond.as_deref(), &out)
                }
                OnboardCmd::Status { class } => operator::model_onboard::status(ctx, &class).await,
                OnboardCmd::BootstrapPrepare {
                    stage,
                    registration,
                    artifact,
                    max_positions,
                    bond,
                    key,
                    out,
                    maximum_binding_reservation_sompi,
                    maximum_check_fee_sompi,
                    ledger_root,
                    aux_root,
                    tip_daa,
                    commitment_borsh,
                } => {
                    operator::model_bootstrap::prepare(
                        ctx,
                        operator::model_bootstrap::PrepareArgs {
                            stage,
                            registration,
                            artifact,
                            max_positions,
                            bond,
                            key: key.source(),
                            out,
                            maximum_binding_reservation_sompi,
                            maximum_check_fee_sompi,
                            ledger_root,
                            aux_root,
                            tip_daa,
                            commitment: commitment_borsh,
                        },
                    )
                    .await
                }
                OnboardCmd::CompletePost { class, artifact, bond, key, out, ledger_root, aux_root, tip_daa } => {
                    operator::model_complete::post(
                        ctx,
                        &class,
                        &artifact,
                        &bond,
                        &key.source(),
                        &out,
                        &ledger_root,
                        &aux_root,
                        tip_daa,
                    )
                    .await
                }
                OnboardCmd::Verify { class, artifact, ledger_root, aux_root, tip_daa } => {
                    operator::model_onboard::verify(
                        ctx,
                        &class,
                        artifact.as_deref(),
                        ledger_root.as_deref(),
                        aux_root.as_deref(),
                        tip_daa,
                    )
                    .await
                }
            }
        }),
        Command::Model(ModelCmd::Source(SourceCmd::Inspect { context, ledger_root, aux_root })) => {
            Box::pin(async move { operator::model_source::inspect(ctx, &context, &ledger_root, &aux_root).await })
        }
        Command::Model(ModelCmd::Source(SourceCmd::Snapshot { ledger_root, aux_root, out })) => {
            Box::pin(async move { operator::model_source::snapshot(ctx, &ledger_root, &aux_root, &out).await })
        }
        Command::Model(ModelCmd::Source(SourceCmd::Carriage { block, state_root, out })) => {
            Box::pin(async move { operator::model_source::carriage(ctx, &block, state_root.as_deref(), &out).await })
        }
        Command::Model(ModelCmd::Market(MarketCmd::Open { model, line, seed, yes, no_wait, profile: args })) => Box::pin(async move {
            match profile(&args) {
                Ok(p) => operator::market::market_open(ctx, p, &model, line, seed, yes, no_wait).await,
                Err(e) => Err(e),
            }
        }),
        Command::Position(PositionCmd::List { holder, profile: args }) => Box::pin(async move {
            match profile(&args) {
                Ok(p) => operator::market::position_list(ctx, p, holder).await,
                Err(e) => Err(e),
            }
        }),
        Command::Position(PositionCmd::Quote { line, msk, positions, profile: args }) => Box::pin(async move {
            match profile(&args) {
                Ok(p) => operator::market::position_quote(ctx, p, &line, msk.as_deref(), positions).await,
                Err(e) => Err(e),
            }
        }),
        Command::Position(PositionCmd::Buy { line, msk, slippage, yes, profile: args }) => Box::pin(async move {
            match profile(&args) {
                Ok(p) => operator::market::position_buy(ctx, p, &line, &msk, &slippage, yes).await,
                Err(e) => Err(e),
            }
        }),
        Command::Position(PositionCmd::Sell { line, positions, slippage, yes, accept_burned_proceeds, profile: args }) => {
            Box::pin(async move {
                {
                    match profile(&args) {
                        Ok(p) => {
                            operator::market::position_sell(ctx, p, &line, positions, &slippage, yes, accept_burned_proceeds).await
                        }
                        Err(e) => Err(e),
                    }
                }
            })
        }
        Command::Logs(args) => Box::pin(async move {
            match profile(&args.profile) {
                Ok(p) => operator::logs::run(p, &args.components, args.work.as_deref(), args.events, args.follow, args.lines).await,
                Err(e) => Err(e),
            }
        }),
        Command::Node(NodeCmd::Doctor) => Box::pin(async move { node::doctor(ctx).await }),
        Command::Node(NodeCmd::Liveness { state, stall_secs }) => {
            Box::pin(async move { node::liveness(ctx, &state, stall_secs).await })
        }
        Command::Node(NodeCmd::DagInfo { chain_from }) => Box::pin(async move { node::dag_info(ctx, chain_from.as_deref()).await }),
        Command::Node(NodeCmd::SecurityReport { worker, verify_artifacts }) => {
            Box::pin(async move { security::security_report(ctx, worker.as_ref(), verify_artifacts) })
        }
        Command::Node(NodeCmd::Endpoints) => Box::pin(async move { bootstrap::endpoints(ctx.output, &ctx.network) }),
        Command::Node(NodeCmd::Start(a)) => Box::pin(async move {
            forward::node(ctx, a.profile.as_deref(), a.node_profile.as_deref(), a.vps_8gb, a.min_disk_free_percent, &a.args, false)
        }),
        Command::Join(a) => Box::pin(async move {
            forward::node(ctx, a.profile.as_deref(), a.node_profile.as_deref(), a.vps_8gb, a.min_disk_free_percent, &a.args, true)
        }),
        Command::Bootstrap(BootstrapCmd::Seeds) => Box::pin(async move { bootstrap::seeds(ctx.output, &ctx.network) }),
        Command::Bootstrap(BootstrapCmd::Resolve) => Box::pin(async move { bootstrap::resolve(ctx.output, &ctx.network) }),
        Command::Setup(cmd) => Box::pin(async move { setup::run(ctx, cmd).await }),
        Command::Evm(EvmCmd::View { to, data }) => Box::pin(async move { eth::view(ctx, &to, &data) }),
        Command::Evm(EvmCmd::DepositLock { evm_address, amount, claim_tip, timeout_daa_delta, fee, yes, key }) => {
            Box::pin(async move {
                evm_deposit::deposit_lock(ctx, &key.source(), &evm_address, amount, claim_tip, timeout_daa_delta, fee, yes).await
            })
        }
        Command::Evm(EvmCmd::Claim { outpoint }) => Box::pin(async move { evm_deposit::claim(ctx, &outpoint).await }),
        Command::Evm(EvmCmd::Refund { outpoint, fee, yes, key }) => {
            Box::pin(async move { evm_deposit::refund(ctx, &key.source(), &outpoint, fee, yes).await })
        }
        Command::Evm(EvmCmd::Balance { address }) => Box::pin(async move { eth::balance(ctx, &address) }),
        Command::Evm(EvmCmd::Nonce { address }) => Box::pin(async move { eth::nonce(ctx, &address) }),
        Command::Evm(EvmCmd::EstimateGas { from, to, value, data }) => {
            Box::pin(async move { eth::estimate_gas(ctx, &from, to.as_deref(), value, data.as_deref()) })
        }
        Command::Evm(EvmCmd::Tx(EvmTxCmd::Status { hash })) => Box::pin(async move { eth::tx_status(ctx, &hash) }),
        Command::Evm(EvmCmd::Tx(EvmTxCmd::Wait { hash, timeout, poll })) => {
            Box::pin(async move { eth::tx_wait(ctx, &hash, timeout, poll) })
        }
        #[cfg(unix)]
        Command::Palw(PalwCmd::DeliveryReceipt(cmd)) => Box::pin(async move { cmd.inspect(ctx).await }),
        #[cfg(unix)]
        Command::Palw(PalwCmd::PaymentBook(cmd)) => Box::pin(async move { paid_submission::payment_book(cmd) }),
        #[cfg(unix)]
        Command::Palw(PalwCmd::MarketPayout(cmd)) => Box::pin(async move { market_payout::run(ctx, cmd).await }),
        #[cfg(all(unix, feature = "paid-devnet"))]
        Command::Palw(PalwCmd::MarketLock(cmd)) => Box::pin(async move { market_lock::run(ctx, cmd).await }),
        Command::Palw(PalwCmd::Gc2Activation(cmd)) => Box::pin(async move { public_gc2::run(ctx, cmd) }),
        Command::Palw(PalwCmd::Gc2Capacity(cmd)) => Box::pin(async move { gc2_capacity::run(ctx, cmd) }),
        Command::Palw(PalwCmd::RoundLane { bond }) => Box::pin(async move { palw_round_lane(ctx, bond.as_deref()).await }),
        Command::Palw(PalwCmd::Settlement { daa, min_depth }) => {
            Box::pin(async move { palw_settlement::run(ctx, daa, min_depth).await })
        }
        Command::Palw(PalwCmd::Vesting { bond, address, claim, limit, after, exec_after, json }) => {
            Box::pin(async move { palw_vesting::run(ctx, bond, address, claim, limit, after, exec_after, json).await })
        }
        Command::Palw(PalwCmd::CapacityShadow(args)) => Box::pin(async move { palw_capacity_shadow::run(ctx, args).await }),
        Command::Palw(PalwCmd::ProsecutionStatus { claim, json }) => {
            Box::pin(async move { palw_user::prosecution_status(ctx, &claim, json).await })
        }
        Command::Palw(PalwCmd::ClaimDetail { claim, json }) => {
            Box::pin(async move { palw_user::claim_detail(ctx, &claim, json).await })
        }
        Command::Palw(PalwCmd::Lifecycle { claim, json }) => Box::pin(async move { palw_status::lifecycle(ctx, &claim, json).await }),
        Command::Palw(PalwCmd::ModelTier { class, json }) => {
            Box::pin(async move { palw_status::model_tier(ctx, class.as_deref(), json).await })
        }
        Command::Palw(PalwCmd::Gc2Materials { cursor,json }) =>
            Box::pin(async move { palw_status::gc2_materials(ctx, cursor.unwrap_or_default(), json).await }),
        Command::Palw(PalwCmd::Gc2Sync { compare_archival, startup_dir, manifest_sha256, json }) =>
            Box::pin(async move {
                match (startup_dir, manifest_sha256, compare_archival) {
                    (Some(root), Some(pin), None) => palw_status::gc2_startup(ctx, &root, &pin, json),
                    (None, None, reference) => palw_status::gc2_sync(ctx, reference.as_deref(), json).await,
                    _ => Err(CliError::generic("expected a pinned startup sample or live GC2 sync")),
                }
            }),
        Command::Palw(PalwCmd::Arming { json }) => Box::pin(async move { palw_status::arming(ctx, json).await }),
        Command::Palw(PalwCmd::NaturalTarget { pinned_block, snapshot, json }) =>
            Box::pin(async move { natural_target::status(ctx, pinned_block, snapshot, json).await }),
        Command::Palw(PalwCmd::QuoteJobEconomics { pinned_block, job, maximum_ccu, json }) =>
            Box::pin(async move { natural_target::quote(ctx, pinned_block, &job, maximum_ccu, json).await }),
        Command::Palw(PalwCmd::PrepareReviewJob { pinned_block, offer, out, json }) =>
            Box::pin(async move { minimal_review_job::prepare(ctx, pinned_block, &offer, &out, json).await }),
        Command::Palw(PalwCmd::ReviewJobStatus { pinned_block, offer, artifact_delivery_plan, resident_delivery_plan,
            delivery_reader, artifact_kernel_root, external, delivery_packet, json }) => Box::pin(async move {
                minimal_review_job::status(ctx, pinned_block, &offer, artifact_delivery_plan.as_deref(),
                    resident_delivery_plan.as_deref(), delivery_reader, artifact_kernel_root, &external, delivery_packet.as_deref(), json).await
            }),
        Command::Palw(PalwCmd::MinimalOperator(args)) => Box::pin(minimal_services::register_operator(ctx,args)),
        Command::Palw(PalwCmd::ResidentAuthority(args)) => Box::pin(minimal_services::resident_authority(ctx,args)),
        #[cfg(unix)]
        Command::Palw(PalwCmd::RestoreServicePacket { packet }) =>
            Box::pin(async move { paid_submission::manual_job::restore(ctx, &packet) }),
        #[cfg(unix)]
        Command::Palw(PalwCmd::ServiceReceipt { packet, remember }) =>
            Box::pin(async move { paid_submission::manual_job::receipt(ctx, &packet, remember).await }),
        Command::Palw(PalwCmd::ReviewJobDelivery(args)) => Box::pin(minimal_services::review_delivery(ctx,args)),
        Command::Palw(PalwCmd::SignReviewJob(args)) => Box::pin(minimal_services::sign_job(ctx,args)),
        Command::Palw(PalwCmd::ReviewFee(args)) => Box::pin(minimal_services::quote(ctx,args)),
        Command::Palw(PalwCmd::PendingReviewFees(args)) => Box::pin(minimal_services::pending(ctx,args)),
        Command::Palw(PalwCmd::Budget { bond, claim, model, assignment, json }) => Box::pin(async move {
            let target = palw_status::budget_target(bond, claim, model, assignment)?;
            palw_status::budget(ctx, target, json).await
        }),
        Command::Palw(PalwCmd::Explain { code }) => Box::pin(async move { palw_status::explain(code.as_deref()) }),
        #[cfg(unix)]
        Command::Palw(PalwCmd::CourtArchive(args)) => Box::pin(court_archive::run(ctx, args)),
        #[cfg(unix)]
        Command::Palw(PalwCmd::TraceCache(args)) => Box::pin(paid_submission::trace_cache::run(ctx, args)),
        Command::Palw(PalwCmd::CourtState { claim, session, json }) => {
            Box::pin(async move { palw_user::court_state(ctx, claim.as_deref(), session.as_deref(), json).await })
        }
        Command::Palw(PalwCmd::BondDetail { bond, json }) => Box::pin(async move { palw_user::bond_detail(ctx, &bond, json).await }),
        Command::Palw(PalwCmd::Fences { armed_only, list, json }) => {
            Box::pin(async move { palw_user::fences(ctx, armed_only, list.as_deref(), json).await })
        }
        Command::Palw(PalwCmd::TokenizerRegistration(command)) => {
            Box::pin(async move { palw_tokenizer_registration::run(ctx, command).await })
        }
        Command::Palw(PalwCmd::Status { bond, json }) => Box::pin(async move { palw_user::status(ctx, bond.as_deref(), json).await }),
        Command::Palw(PalwCmd::NotAdopted { json }) => Box::pin(async move { palw_user::not_adopted(ctx, json) }),
        Command::Palw(PalwCmd::ObjectShow { object, at_daa, json }) => {
            Box::pin(async move { palw_user::object_show(ctx, &object, at_daa, json) })
        }
        Command::Palw(PalwCmd::Build(cmd)) => Box::pin(async move { palw_user::build(ctx, cmd).await }),
        Command::Palw(PalwCmd::PanelDa(cmd)) => Box::pin(async move { palw_panel_da::run(ctx, cmd).await }),
        Command::Palw(PalwCmd::Job(cmd)) => Box::pin(async move { palw_job::run(ctx, cmd).await }),
        Command::Palw(PalwCmd::Classes { json }) => Box::pin(async move { palw_job::classes(ctx, json).await }),
        Command::Palw(PalwCmd::PanelV3(args)) => Box::pin(async move { palw_panel_v3::run(ctx, args).await }),
        Command::Palw(PalwCmd::Economics {}) => Box::pin(async move { palw_economics::run(ctx).await }),
        Command::Palw(PalwCmd::Registry {}) => Box::pin(async move { palw_registry::run(ctx).await }),
        Command::Palw(PalwCmd::Panel(PalwPanelCmd::Status { class })) => {
            Box::pin(async move { palw_panel::status(ctx, class.as_deref()).await })
        }
        Command::Palw(PalwCmd::Panel(PalwPanelCmd::List { class })) => {
            Box::pin(async move { palw_panel::list(ctx, class.as_deref()).await })
        }
        Command::Palw(PalwCmd::Panel(PalwPanelCmd::Assignments { claim })) => {
            Box::pin(async move { palw_panel::assignments(ctx, claim.as_deref()).await })
        }
        Command::Palw(PalwCmd::Panel(PalwPanelCmd::Join { key, bond, class, artifact, yes })) => Box::pin(async move {
            palw_panel::join(ctx, &key.source(), bond.as_deref(), &class, &artifact.display().to_string(), yes).await
        }),
        Command::Palw(PalwCmd::Panel(PalwPanelCmd::Leave { key, bond, class, yes })) => {
            Box::pin(async move { palw_panel::leave(ctx, &key.source(), bond.as_deref(), &class, yes).await })
        }
        Command::Palw(PalwCmd::Panel(PalwPanelCmd::Readiness(PalwPanelReadinessCmd::Prove { class, bond }))) => {
            Box::pin(async move { palw_panel::readiness_prove(ctx, &class, &bond).await })
        }
        Command::Palw(PalwCmd::MaterialSession(cmd)) => Box::pin(async move { palw_material_session::run(ctx, cmd) }),
        #[cfg(unix)]
        Command::Palw(PalwCmd::SourcePayment(args)) => Box::pin(paid_submission::source_payment::run(ctx,args)),
        #[cfg(unix)]
        Command::Palw(PalwCmd::AssignmentRefundQuote(args)) => Box::pin(paid_submission::source_payment::assignment::run(ctx, args)),
        #[cfg(unix)]
        Command::Palw(PalwCmd::Gc2Court(args)) => Box::pin(paid_submission::gc2_court::run(ctx, args)),
        #[cfg(unix)]
        Command::Palw(PalwCmd::Gc2CourtStorage(args)) => Box::pin(paid_submission::gc2_court::storage::run(ctx, args)),
        #[cfg(unix)]
        Command::Palw(PalwCmd::Gc2Panel(cmd)) => Box::pin(async move { paid_submission::gc2_panel::run(ctx,cmd).await }),
        #[cfg(unix)]
        Command::Palw(PalwCmd::Gc2Deal(cmd)) => Box::pin(async move { paid_submission::gc2_deal::run(ctx,cmd).await }),
        #[cfg(unix)]
        Command::Palw(PalwCmd::Gc2Plan(cmd)) => Box::pin(async move { paid_submission::gc2_plan::run(ctx,cmd).await }),
        Command::Palw(PalwCmd::FpSubmit { tx, yes, material_out, capture, dsl_payload }) => Box::pin(async move {
            palw_fp::submit(ctx, &tx, yes, material_out.as_deref(), capture.as_deref(), dsl_payload.as_deref()).await
        }),
        Command::Palw(PalwCmd::SubmitObject { key, object, yes, allow_duplicate, maximum_total_fee_sompi, fee_outpoint, expected_carrier_txid, reviewed_tip, reviewed_tip_file, signing_journal }) => Box::pin(async move {
            let point = fee_outpoint.as_deref().map(bond::parse_outpoint).transpose()?;
            palw_fp::submit_objects_with_funding_and_journal(ctx, &key.source(), &object, yes, allow_duplicate, maximum_total_fee_sompi, point, expected_carrier_txid, reviewed_tip, reviewed_tip_file.as_deref(), signing_journal.as_deref())
                .await
                .map(|_| ())
        }),
        Command::Palw(PalwCmd::BatchRespond { key, bond, claim, ordinal, target, step, offset, body, submit, maximum_fee_sompi }) => {
            Box::pin(async move {
                palw_batch::respond(
                    ctx,
                    &key.source(),
                    &bond,
                    &claim,
                    ordinal,
                    &target,
                    step,
                    offset,
                    &body,
                    submit,
                    maximum_fee_sompi,
                )
                .await
            })
        }
        Command::Palw(PalwCmd::BatchOpen { key, bond, claim, notice, leaf, ordinal, ranges, submit, maximum_fee_sompi, .. }) => {
            Box::pin(async move {
                palw_batch::open(ctx, &key.source(), &bond, &claim, &notice, leaf, ordinal, &ranges, submit, maximum_fee_sompi).await
            })
        }
        Command::Palw(PalwCmd::BatchVerifyNumerical { key, bond, claim, notice, leaf, submit, maximum_fee_sompi }) => {
            Box::pin(async move {
                palw_batch::verify_numerical(ctx, &key.source(), &bond, &claim, &notice, leaf, submit, maximum_fee_sompi).await
            })
        }
        Command::Palw(PalwCmd::BatchPreparePlainOutput { key, bond, claim, notice, out }) => {
            Box::pin(async move { palw_batch::prepare_plain_output_v2(ctx, &key.source(), &bond, &claim, &notice, &out).await })
        }
        Command::Palw(PalwCmd::BatchOpenPlainOutput { key, bond, claim, notice, submit, maximum_fee_sompi }) => Box::pin(async move {
            palw_batch::open_plain_output_v2(ctx, &key.source(), &bond, &claim, &notice, submit, maximum_fee_sompi).await
        }),
        Command::Palw(PalwCmd::BatchVerifyPlainOutput { key, bond, claim, notice, submit, maximum_fee_sompi }) => {
            Box::pin(async move {
                palw_batch::verify_plain_output_v2(ctx, &key.source(), &bond, &claim, &notice, submit, maximum_fee_sompi).await
            })
        }
        Command::Palw(PalwCmd::BatchConvictPlainOutput { key, claim, submit, maximum_fee_sompi }) => {
            Box::pin(async move { palw_batch::convict_plain_output_v2(ctx, &key.source(), &claim, submit, maximum_fee_sompi).await })
        }
        Command::Palw(PalwCmd::BatchConvict { key, claim, submit, maximum_fee_sompi }) => {
            Box::pin(async move { palw_batch::convict_numerical(ctx, &key.source(), &claim, submit, maximum_fee_sompi).await })
        }
        Command::Palw(PalwCmd::BatchStop { key, bond, claim, eog_opening, tokenizer_json, eog_ids, submit, maximum_fee_sompi }) => {
            Box::pin(async move {
                let source = match (eog_opening.as_deref(), tokenizer_json.as_deref()) {
                    (Some(path), None) => palw_batch::StopEogSource::Opening(path),
                    (None, Some(path)) => palw_batch::StopEogSource::Tokenizer { path, eog_ids },
                    _ => return Err(CliError::new(exit::GENERIC, "provide an EOG opening or a tokenizer and EOG IDs")),
                };
                palw_batch::stop(ctx, &key.source(), &bond, &claim, source, submit, maximum_fee_sompi).await
            })
        }
        Command::Palw(PalwCmd::HfConsent { key, repo, revision, proposal, evidence, out }) => Box::pin(async move {
            let source = kaspa_consensus_core::palw_tb1::mad2_admission::identity::Source { uri: repo, revision };
            palw_model_ops::hf_consent(ctx, &key.source(), &proposal, source, &evidence, &out).await
        }),
        Command::Palw(PalwCmd::HfProposal {
            key, artifact, parent, repo, revision, proposal, developer_consent, out, model_id, pack_gate, accept_unverified_state,
        }) => Box::pin(async move {
            let source = kaspa_consensus_core::palw_tb1::mad2_admission::identity::Source { uri: repo, revision };
            palw_model_ops::tir_registration_object_gated(
                ctx, &key.source(), &artifact, parent.as_deref(), None, Some((&proposal, source, developer_consent.as_deref())),
                &out, model_id.as_deref(), &pack_gate, accept_unverified_state.as_deref(), false,
            ).await
        }),
        Command::Palw(PalwCmd::TirRegistration {
            key,
            artifact,
            parent,
            bond,
            out,
            model_id,
            pack_gate,
            accept_unverified_state,
            allow_duplicate,
        }) => Box::pin(async move {
            {
                palw_model_ops::tir_registration_object_gated(
                    ctx,
                    &key.source(),
                    &artifact,
                    parent.as_deref(),
                    Some(&bond),
                    None,
                    &out,
                    model_id.as_deref(),
                    &pack_gate,
                    accept_unverified_state.as_deref(),
                    allow_duplicate,
                )
                .await
            }
        }),
        Command::Palw(PalwCmd::GenRegistration { key, artifact, bond, out, model_id }) => Box::pin(async move {
            palw_gen::gen_registration_object(ctx, &key.source(), &artifact, &bond, &out, model_id.as_deref()).await
        }),
        Command::Palw(PalwCmd::GenClaim { key, artifact, request, bond, operator_id, out_dir, retention_dir, plant, list_leaves }) => {
            Box::pin(async move {
                {
                    palw_gen::gen_claim_files(
                        ctx,
                        &key.source(),
                        palw_gen::GenClaimArgs {
                            artifact: &artifact,
                            request: &request,
                            bond: &bond,
                            operator_id: &operator_id,
                            out_dir: &out_dir,
                            retention_dir: retention_dir.as_deref(),
                            plant: plant.as_deref(),
                            list_leaves: list_leaves.as_deref(),
                        },
                    )
                    .await
                }
            })
        }
        Command::Palw(PalwCmd::Extension(ExtensionCmd::Inspect { manifest, json })) => {
            Box::pin(async move { palw_extension::inspect(ctx, &manifest, json) })
        }
        Command::Palw(PalwCmd::Extension(ExtensionCmd::Verify { manifest, depth, receipt_out, key, json })) => {
            Box::pin(
                async move { palw_extension::verify(ctx, &manifest, depth.depth(), receipt_out.as_deref(), key.source_opt(), json) },
            )
        }
        Command::Palw(PalwCmd::Extension(ExtensionCmd::Preflight { manifest, json })) => {
            Box::pin(async move { palw_extension::preflight(ctx, &manifest, json).await })
        }
        Command::Palw(PalwCmd::Extension(ExtensionCmd::Submit { manifest, key, bond, yes, json, sponsor })) => Box::pin(async move {
            match sponsor.resolve() {
                Ok(sponsor) => palw_extension::submit(ctx, &manifest, &key.source(), bond.as_deref(), yes, json, sponsor).await,
                Err(e) => Err(e),
            }
        }),
        Command::Palw(PalwCmd::Extension(ExtensionCmd::ReceiptVerify { receipt, manifest, json })) => {
            Box::pin(async move { palw_extension::receipt_verify(ctx, &receipt, manifest.as_deref(), json) })
        }
        Command::Palw(PalwCmd::DaAccuse { key, claim, row, tile, bond, out }) => Box::pin(async move {
            palw_da::accuse(ctx, &key.source(), palw_da::DaAccuseArgs { claim: &claim, row, tile, bond: &bond, out: &out }).await
        }),
        Command::Palw(PalwCmd::ShardAccuse { key, accusation, bond, ladder, out }) => Box::pin(async move {
            {
                palw_shard_court::accuse(
                    ctx,
                    &key.source(),
                    palw_shard_court::ShardAccuseArgs { accusation: &accusation, bond: &bond, ladder, out: &out },
                )
                .await
            }
        }),
        Command::Palw(PalwCmd::CourtClose { key, close, class, side, deadline_at, state, restart, offline, yes }) => {
            Box::pin(async move {
                {
                    palw_court::court_close(
                        ctx,
                        &key.source(),
                        palw_court::CourtCloseArgs {
                            close: &close,
                            class: class.as_deref(),
                            side: side.as_deref(),
                            deadline_at,
                            state: state.as_deref(),
                            restart,
                            offline,
                            yes,
                        },
                    )
                    .await
                }
            })
        }
        Command::Palw(PalwCmd::Certified { class_id, json }) => {
            Box::pin(async move { palw_fp::certified(ctx, &class_id, json).await })
        }
        Command::Palw(PalwCmd::Claim { claim_ids, outbox, json }) => {
            Box::pin(async move { palw_claim::show(ctx, &claim_ids, outbox.as_deref(), json).await })
        }
        Command::Palw(PalwCmd::VerifyContext { vector, vector_file, list, stages, out, receipt_out, sign_with }) => {
            Box::pin(async move {
                {
                    palw_verify_context::verify_context(palw_verify_context::VerifyContextArgs {
                        vector: vector.as_deref(),
                        vector_file: vector_file.as_deref(),
                        list,
                        stages: stages.as_deref(),
                        out: out.as_deref(),
                        receipt_out: receipt_out.as_deref(),
                        key: sign_with.map(|path| keys::KeySource { key_file: Some(path), key_stdin: false }),
                    })
                }
            })
        }
        Command::Palw(PalwCmd::VerifyReceipt { receipt, document }) => {
            Box::pin(async move { palw_verify_context::verify_receipt(&receipt, document.as_deref()) })
        }
        Command::Palw(PalwCmd::Derived { claim_id, json }) => Box::pin(async move { palw_derived::show(ctx, &claim_id, json).await }),
        Command::Palw(PalwCmd::ModelShow { line_id, quote_msk, json }) => {
            Box::pin(async move { palw_model::show(ctx, &line_id, quote_msk, json).await })
        }
        Command::Palw(PalwCmd::ModelPositions { holder, key, json }) => Box::pin(async move {
            {
                let source = key.source_opt();
                palw_model::positions(ctx, holder, source.as_ref(), json).await
            }
        }),
        Command::Palw(PalwCmd::ModelEvmPosition { line, address }) => {
            Box::pin(async move { eth::model_evm_position(ctx, &line, &address) })
        }
        Command::Palw(PalwCmd::ModelSeed { key, line, msk, yes }) => {
            Box::pin(async move { palw_model::seed(ctx, &key.source(), &line, &msk, yes).await })
        }
        Command::Palw(PalwCmd::ModelSponsor { key, class, msk, yes }) => {
            Box::pin(async move { palw_activation_pool::sponsor(ctx, &key.source(), &class, &msk, yes).await })
        }
        Command::Palw(PalwCmd::ModelPool { class }) => Box::pin(async move { palw_activation_pool::pool(ctx, &class).await }),
        Command::Palw(PalwCmd::PositionTransfer { key, model, recipient, atoms, nonce, deadline, bond, yes }) => {
            Box::pin(async move {
                let recipient = recipient.resolve(&ctx.network)?;
                let side = kaspa_consensus_core::palw_state_v2::moe3_order::Side::Transfer { recipient, atoms, nonce };
                palw_position::trade(ctx, &key.source(), &model, bond.as_deref(), side, deadline, yes).await
            })
        }
        Command::Palw(PalwCmd::PositionApprove { key, model, spender, atoms, nonce, deadline, bond, yes }) => {
            Box::pin(async move {
                let spender = spender.resolve(&ctx.network)?;
                let side = kaspa_consensus_core::palw_state_v2::moe3_order::Side::Approve { spender, atoms, nonce };
                palw_position::trade(ctx, &key.source(), &model, bond.as_deref(), side, deadline, yes).await
            })
        }
        Command::Palw(PalwCmd::PositionTransferFrom { key, model, owner, recipient, atoms, nonce, deadline, bond, yes }) => {
            Box::pin(async move {
                let owner = owner.resolve(&ctx.network)?;
                let recipient = recipient.resolve(&ctx.network)?;
                let side = kaspa_consensus_core::palw_state_v2::moe3_order::Side::TransferFrom { owner, recipient, atoms, nonce };
                palw_position::trade(ctx, &key.source(), &model, bond.as_deref(), side, deadline, yes).await
            })
        }
        Command::Palw(PalwCmd::PositionAccount { model, owner, bond }) =>
            Box::pin(async move { palw_position::account(ctx, model, owner.resolve(&ctx.network)?, bond.as_deref()).await }),
        Command::Palw(PalwCmd::PositionHoldings { model, owner, bond, claim }) =>
            Box::pin(async move { palw_position::holdings(ctx, model, owner.resolve(&ctx.network)?, bond.as_deref(), claim).await }),
        Command::Palw(PalwCmd::PositiveSourcePayment {
            request, result, unit, next_unpaid, json, amounts_only, service_costs, payment_candidate, relay,
        }) => {
            let exact = if next_unpaid { None } else { request.zip(unit) };
            Box::pin(positive_source::read(ctx, result, exact, json, amounts_only, service_costs, payment_candidate, relay))
        }
        Command::Palw(PalwCmd::ServiceIncomeContract) => Box::pin(palw_position::service_income_contract(ctx)),
        Command::Palw(PalwCmd::ServiceIncome { claim, recipient, successor }) =>
            Box::pin(palw_position::service_income(ctx, claim, recipient, successor)),
        Command::Palw(PalwCmd::MarketCapacity { claim, round }) => Box::pin(palw_position::market_capacity(ctx, claim, round)),
        Command::Palw(PalwCmd::MarketCapacityContract) => Box::pin(palw_position::market_capacity_contract(ctx)),
        Command::Palw(PalwCmd::PositionResume { operation, yes }) => Box::pin(palw_position::position_resume(ctx, operation, yes)),
        Command::Palw(PalwCmd::PositionReceipt { operation, after, remember_settlement, forget_settlement }) =>
            Box::pin(palw_position::position_receipt(ctx, operation, after, remember_settlement, forget_settlement)),
        Command::Palw(PalwCmd::OrderReadContract) => Box::pin(palw_position::order_read_contract(ctx)),
        Command::Palw(PalwCmd::OrderSettlement { order, previous_block, previous_root, include_refund }) => {
            Box::pin(palw_position::order_settlement(ctx, order, previous_block.zip(previous_root), include_refund))
        }
        Command::Palw(PalwCmd::AuctionStatus { model, order, round, commitment_block }) => {
            Box::pin(palw_position::auction_status(ctx, model, order, round, commitment_block))
        }
        Command::Palw(PalwCmd::PositionLimit {key,model,side,period,replace,lots,tick,max_fee_sompi,expires_ms,nonce,deadline,yes})=>{
            use kaspa_consensus_core::palw_state_v2::moe3_order::Side;
            let buy=side=="buy";
            let side=match replace {
                Some(target)=>Side::Replace{target,buy,period,tick,lots,max_fee:max_fee_sompi,expires_ms,nonce},
                None=>Side::Limit{buy,period,tick,lots,max_fee:max_fee_sompi,expires_ms,nonce},
            };
            Box::pin(async move {palw_position::trade(ctx,&key.source(),&model,None,side,deadline,yes).await})
        }
        Command::Palw(PalwCmd::PositionCancel {key,model,period,target,nonce,deadline,yes})=>{
            let side=kaspa_consensus_core::palw_state_v2::moe3_order::Side::Cancel{period,target,nonce};
            Box::pin(async move {palw_position::trade(ctx,&key.source(),&model,None,side,deadline,yes).await})
        }
        Command::Palw(PalwCmd::PositionBuy { key, model, gross_sompi, min_atoms, deadline, bond, yes }) => {
            let side = kaspa_consensus_core::palw_state_v2::moe3_order::Side::Buy { gross: gross_sompi, min_atoms, sink_index: 0 };
            Box::pin(async move { palw_position::trade(ctx, &key.source(), &model, bond.as_deref(), side, deadline, yes).await })
        }
        Command::Palw(PalwCmd::PositionClaimLegacy { key, model, deadline, yes }) => {
            let side = kaspa_consensus_core::palw_state_v2::moe3_order::Side::ClaimLegacy;
            Box::pin(async move { palw_position::trade(ctx, &key.source(), &model, None, side, deadline, yes).await })
        }
        Command::Palw(PalwCmd::PositionSell { key, model, atoms, min_net_sompi, deadline, bond, yes }) => {
            let side = kaspa_consensus_core::palw_state_v2::moe3_order::Side::Sell { atoms, min_net: min_net_sompi };
            Box::pin(async move { palw_position::trade(ctx, &key.source(), &model, bond.as_deref(), side, deadline, yes).await })
        }
        Command::Palw(PalwCmd::ModelBuy { key, line, msk, min_positions, slippage, yes }) => Box::pin(async move {
            {
                let floor = match (min_positions, slippage) {
                    (Some(positions), _) => Ok(palw_model::BuyFloor::Positions(positions)),
                    (None, Some(slippage)) => operator::market::parse_slippage(&slippage).map(palw_model::BuyFloor::SlippagePermille),
                    (None, None) => Ok(palw_model::BuyFloor::Unstated),
                };
                match floor {
                    Ok(floor) => palw_model::buy(ctx, &key.source(), &line, &msk, floor, yes).await,
                    Err(e) => Err(e),
                }
            }
        }),
        Command::Palw(PalwCmd::ModelSell { key, line, positions, min_msk, yes, accept_burned_proceeds }) => {
            Box::pin(async move { palw_model::sell(ctx, &key.source(), &line, positions, min_msk, yes, accept_burned_proceeds).await })
        }
        Command::Palw(PalwCmd::LineShow { line_id, json }) => Box::pin(async move { palw_line::line_show(ctx, &line_id, json).await }),
        Command::Palw(PalwCmd::LineLog { line_id, json }) => Box::pin(async move { palw_line::line_log(ctx, &line_id, json).await }),
        Command::Palw(PalwCmd::LineList { class_id, json }) => {
            Box::pin(async move { palw_line::line_list(ctx, &class_id, json).await })
        }
        Command::Palw(PalwCmd::Proposals { line_id, json }) => {
            Box::pin(async move { palw_line::proposals(ctx, &line_id, json).await })
        }
        Command::Palw(PalwCmd::LineFound { key, class, name, root, bond, yes }) => {
            Box::pin(async move { palw_line::line_found(ctx, &key.source(), &class, &name, &root, &bond, yes).await })
        }
        Command::Palw(PalwCmd::LineBenefits { key, line, tiers, cadence_daa, expires_daa, yes }) => {
            Box::pin(async move { palw_line::line_benefits(ctx, &key.source(), &line, tiers, cadence_daa, expires_daa, yes).await })
        }
        Command::Palw(PalwCmd::ServiceDescribe { key, line, grants, roots, endpoints, valid_from_daa, expires_daa }) => {
            Box::pin(async move {
                {
                    palw_service::service_describe(ctx, &key.source(), &line, &grants, roots, endpoints, valid_from_daa, expires_daa)
                        .await
                }
            })
        }
        Command::Palw(PalwCmd::ServiceCheck { descriptor }) => {
            Box::pin(async move { palw_service::service_check(ctx, &descriptor).await })
        }
        Command::Palw(PalwCmd::LineRoles { key, line, developer, maintainer, contributor_permille, yes }) => Box::pin(async move {
            palw_line::line_roles(ctx, &key.source(), &line, developer, maintainer, contributor_permille, yes).await
        }),
        Command::Palw(PalwCmd::LineTransfer { key, line, new_owner, yes }) => {
            Box::pin(async move { palw_line::line_transfer(ctx, &key.source(), &line, &new_owner, yes).await })
        }
        Command::Palw(PalwCmd::ProposalPost { key, line, root, note_hash, bond, yes }) => {
            Box::pin(async move { palw_line::proposal_post(ctx, &key.source(), &line, &root, &note_hash, &bond, yes).await })
        }
        Command::Palw(PalwCmd::ProposalClose { key, line, proposal, yes }) => {
            Box::pin(async move { palw_line::proposal_close(ctx, &key.source(), &line, &proposal, yes).await })
        }
        Command::Palw(PalwCmd::Evaluate { key, line, version, evaluator_id, score_permille, report_hash, bond, yes }) => {
            Box::pin(async move {
                {
                    palw_line::evaluate(ctx, &key.source(), &line, version, &evaluator_id, score_permille, &report_hash, &bond, yes)
                        .await
                }
            })
        }
        Command::Palw(PalwCmd::DerivedVerify { claim_id, answer, dsl, job_context, tokenizer, job_context_hash, family, json }) => {
            Box::pin(async move {
                {
                    palw_derived::verify(
                        ctx,
                        palw_derived::DerivedVerifyArgs {
                            claim_id: &claim_id,
                            answer: &answer,
                            dsl: dsl.as_deref(),
                            job_context: job_context.as_deref(),
                            job_context_hash: job_context_hash.as_deref(),
                            tokenizer: tokenizer.as_deref(),
                            family: family.as_deref(),
                            json,
                        },
                    )
                    .await
                }
            })
        }
        #[cfg(unix)]
        Command::Wallet(WalletCmd::Falcon(command)) => Box::pin(async move { command.run(ctx).await }),
        #[cfg(all(unix, feature = "paid-devnet"))]
        Command::Wallet(WalletCmd::NativePq(command)) => Box::pin(async move { command.run(ctx).await }),
        Command::Wallet(WalletCmd::InitializeWriter) => Box::pin(async move { wallet::writer::initialize(ctx) }),
        Command::Wallet(WalletCmd::Auth(command)) => Box::pin(async move { command.run() }),
        Command::Wallet(WalletCmd::Utxo(UtxoCmd::List { address, recent, key })) => {
            Box::pin(async move { wallet::utxo_list(ctx, address.as_deref(), &key.source(), recent).await })
        }
        Command::Wallet(WalletCmd::Utxo(UtxoCmd::Consolidate { max_inputs, max_txs_per_run, sleep_ms, yes, key })) => {
            Box::pin(async move { wallet::consolidate(ctx, &key.source(), max_inputs, !yes, yes, max_txs_per_run, sleep_ms).await })
        }
        Command::Wallet(WalletCmd::QuoteSend { from, to, amount, outpoint, maximum_fee_sompi, coinbase_only, out }) => Box::pin(async move {
            let payment = wallet::SendPayment::parse(&amount, outpoint.as_deref())?;
            wallet::quote_send(ctx, &from, &to, payment, maximum_fee_sompi, coinbase_only, &out).await
        }),
        #[cfg(unix)]
        Command::Wallet(WalletCmd::PaymentReceipt { signing_journal, operation_id, remember }) => Box::pin(async move {
            wallet::payment_receipt(ctx, signing_journal.as_deref(), operation_id, remember).await
        }),
        Command::Wallet(WalletCmd::Send { to, amount, outpoint, yes, coinbase_only, quote, signing_journal, key }) => Box::pin(async move {
            let payment = wallet::SendPayment::parse(&amount, outpoint.as_deref())?;
            wallet::send(ctx, &key.source(), &to, payment, !yes, yes, coinbase_only, quote.as_deref(), signing_journal.as_deref()).await
        }),
        Command::Key(KeyCmd::Gen { out }) => Box::pin(async move { key_gen(ctx, &out) }),
        Command::Key(KeyCmd::Address { key }) => Box::pin(async move { key_address(ctx, &key.source()) }),
        Command::Key(KeyCmd::Pubkey { key }) => Box::pin(async move { key_pubkey(ctx, &key.source()) }),
        Command::Key(KeyCmd::Import { out, hex_stdin, hex_file }) => {
            Box::pin(async move { key_import(ctx, &out, hex_stdin, hex_file.as_deref()) })
        }
        Command::Bond(BondCmd::Status { key, bond, class_id }) => Box::pin(async move {
            {
                let source = key.source_opt();
                bond::status(ctx, source.as_ref(), class_id.as_deref(), bond.as_deref()).await
            }
        }),
        #[cfg(unix)]
        Command::Bond(BondCmd::FundCapitalAssignment { reviewed, terms, descriptor, object, funding, output_packet }) => Box::pin(async move {
            paid_submission::capital::prepare(ctx, reviewed, &terms, descriptor, &object, &funding, &output_packet).await
        }),
        Command::Bond(BondCmd::CapitalPreflight { request }) => Box::pin(async move {
            bond::preview_capital(ctx, &request).await
        }),
        Command::Bond(BondCmd::AssignCapital { key, bond, class_id, amount_sompi, continuity, out,
            #[cfg(unix)] pinned_block, #[cfg(unix)] pinned_block_file }) => Box::pin(async move {
            #[cfg(unix)]
            let review = (pinned_block.is_some() || pinned_block_file.is_some()).then_some(
                paid_submission::ReviewedBlock { pinned_block, pinned_block_file });
            bond::assign_capital(ctx, &key.source(), &bond, &class_id, amount_sompi, continuity.as_deref(), &out, #[cfg(unix)] review).await
        }),
        Command::Bond(BondCmd::Capability { key, bond, class_id, declare, dry_run, yes }) => Box::pin(async move {
            bond::capability(ctx, &key.source(), bond.as_deref(), class_id.as_deref(), &declare, dry_run, yes).await
        }),
        Command::Bond(BondCmd::RegisterExport {
            owner_pubkey,
            collateral,
            payout_address,
            payer_address,
            quote_rpc,
            allow_single_rpc,
            out,
        }) => Box::pin(async move {
            {
                operator::bond_remote::export(
                    ctx,
                    operator::bond_remote::ExportArgs {
                        owner_pubkey,
                        collateral,
                        payout_address,
                        payer_address,
                        quote_rpc,
                        allow_single_rpc,
                        out,
                    },
                )
                .await
            }
        }),
        Command::Bond(BondCmd::RegisterSign {
            bundle,
            key,
            payer_key_file,
            expect_collateral,
            expect_payout,
            max_fee_sompi,
            accept_unverified_state,
            out,
        }) => Box::pin(async move {
            {
                operator::bond_remote::sign(
                    ctx,
                    operator::bond_remote::SignArgs {
                        bundle,
                        key: key.source(),
                        payer_key_file,
                        expect_collateral,
                        expect_payout,
                        max_fee_sompi,
                        accept_unverified_state,
                        out,
                    },
                )
                .await
            }
        }),
        Command::Bond(BondCmd::RegisterSubmit { signed, relay, relay_min, max_fee_sompi, no_wait }) => Box::pin(async move {
            {
                operator::bond_remote::submit(
                    ctx,
                    operator::bond_remote::SubmitArgs { signed, relay, relay_min, max_fee_sompi, no_wait },
                )
                .await
            }
        }),
        Command::Bond(BondCmd::Retire { key, bond, class_id, dry_run, yes }) => {
            Box::pin(async move { bond::retire(ctx, &key.source(), bond.as_deref(), class_id.as_deref(), dry_run, yes).await })
        }
        Command::Config(ConfigCmd::Init { force }) => Box::pin(async move { config::init(&ctx.network, force) }),
        Command::Config(ConfigCmd::ReviewPaidProfile { daa }) => Box::pin(async move {
            println!("{}", config::review_paid_profile(ctx, daa)?);
            Ok(())
        }),
        Command::Config(ConfigCmd::Show) => {
            Box::pin(async move { config::show(ctx.output, &ctx.network, &ctx.rpc, &cli.node_grpc, &cfg.node.grpc, &ctx.evm_rpc) })
        }
        Command::Validator(p)
            if p.args.first().is_none_or(|a| matches!(a.as_str(), "--help" | "-h" | "help")) && p.args.len() <= 1 =>
        {
            Box::pin(async move {
                println!("Historical DNS validator bonds");
                println!("  status · bonds · {}", VALIDATOR_RECOVERY_COMMANDS.join(" · "));
                Ok(())
            })
        }
        Command::Validator(p) => Box::pin(async move {
            match validator_reader::maybe_handle(ctx, &p.args, named_network.as_deref()).await {
                Some(result) => result,
                None if p.args.first().is_some_and(|arg| VALIDATOR_RECOVERY_COMMANDS.contains(&arg.as_str())) => {
                    forward::validator(ctx, &p.args)
                }
                None => Err(CliError::new(exit::CONFIG, "Unknown or retired DNS validator command")),
            }
        }),
        #[cfg(feature = "prea")]
        Command::Prea(PreaCmd::SignRoot {
            key,
            account,
            version,
            nonce,
            valid_after,
            valid_until,
            max_relayer_fee,
            to,
            value,
            calldata,
        }) => Box::pin(async move {
            {
                // Audit H-3: refuse a PREA ML-DSA-87 root op unless the F003 precompile
                // is active on the connected node's network — an authorization produced
                // while F003 is fence-inert can never verify on-chain.
                match prea::gate_root_op(&ctx).await {
                    Ok(()) => prea::run_sign_root(
                        ctx,
                        &key.source(),
                        &account,
                        version,
                        nonce,
                        valid_after,
                        valid_until,
                        &max_relayer_fee,
                        &to,
                        &value,
                        &calldata,
                    ),
                    Err(e) => Err(e),
                }
            }
        }),
        Command::Ask(args) => Box::pin(async move { ask::run(args) }),
    };
    let result = task.await;

    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        // ADR-0122: an operator screen that already printed its verdict (the five fields, or a
        // JSON document carrying `exit`) returns an empty message, so it is not said twice.
        Err(e) if e.msg.is_empty() => std::process::ExitCode::from(e.code as u8),
        Err(e) => {
            // Errors always go to stderr (never swallowed by --quiet); in JSON
            // mode emit a machine-readable error object too.
            if ctx.output == OutputFormat::Json {
                let mut obj = serde_json::json!({ "ok": false, "error": e.msg, "exitCode": e.code });
                if let Some(diagnostic) = e.diagnostic { obj["diagnostic"] = serde_json::json!(diagnostic); }
                eprintln!("{obj}");
            } else {
                eprintln!("error: {}", e.msg);
            }
            std::process::ExitCode::from(e.code as u8)
        }
    }
}

/// **The command surface itself is an assertion** — ADR-0063 SA-1 and SA-4.
///
/// These tests read the parser rather than a function, because both rules are properties of the
/// SURFACE: a seed must have no way in through argv or the environment, and `misaka miner` must
/// have no way in at all. A unit test on a handler cannot see either — the handler is not reached
/// when the flag it would have to refuse does not exist, and that absence is what has to be
/// checked, and kept.
/// `misaka palw round-lane`: ADR-0125's lane from the node's sink state (`getPalwRoundLane`).
async fn palw_round_lane(ctx: &node::Ctx, bond: Option<&str>) -> CliResult {
    use kaspa_rpc_core::api::rpc::RpcApi;
    let nv = wallet::connect(ctx).await?;
    let lane = nv.client.get_palw_round_lane().await.map_err(|e| CliError::new(exit::CONNECTION, format!("getPalwRoundLane: {e}")))?;
    match ctx.output {
        OutputFormat::Json => println!("{}", serde_json::to_string(&lane).unwrap_or_else(|_| "{}".to_string())),
        OutputFormat::Human => {
            println!("{}", operator::status::round_lane_line(Some(&Ok(lane.clone())), bond).unwrap_or_default());
            if lane.armed {
                let stages: Vec<String> =
                    lane.stages.iter().map(|s| format!("width {} from DAA {}", s.permits_per_round, s.activation_daa)).collect();
                println!("stages  : {}", stages.join(" · "));
                println!(
                    "span    : {} DAA a span · at most {} round blocks a mergeset",
                    lane.schedule_span_daa, lane.max_per_mergeset
                );
                for domain in &lane.domains {
                    println!(
                        "domain  : {}… compute {} pwu · quota {}‰ · parity {} · {} bond(s)",
                        &domain.domain[..16.min(domain.domain.len())],
                        domain.credits,
                        domain.quota_permille,
                        domain.parity,
                        domain.bonds
                    );
                }
                for permit in lane.permits.iter().filter(|p| bond.is_none_or(|b| p.bond == b)) {
                    println!("permit  : #{} → {}{}", permit.index, permit.bond, if permit.used { " (used)" } else { "" });
                }
            }
        }
    }
    let _ = nv.client.disconnect().await;
    Ok(())
}

#[cfg(test)]
mod cli_surface_tests {
    use super::*;
    use clap::CommandFactory;

    #[cfg(feature = "prea")]
    #[test]
    fn prea_exposes_only_the_pq_root_signer() {
        let app = Cli::command();
        let prea = app.find_subcommand("prea").expect("PREA");
        assert_eq!(prea.get_subcommands().map(|cmd| cmd.get_name()).collect::<Vec<_>>(), ["sign-root"]);
        assert!(prea.find_subcommand("sign-session").is_none());
    }

    const SEED_HEX: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[cfg(unix)]
    #[test]
    fn default_successor_proposal_requires_reviewed_terms_and_has_no_schedule_input() {
        std::thread::Builder::new().stack_size(16 * 1024 * 1024).spawn(|| {
            let id = "01".repeat(64);
            let mut proof = vec!["misaka", "mining", "prove-tb1-keys", "--pinned-block", &id,
                "--assignment", &id, "--seat", "0", "--custody", "/tmp/custody",
                "--output-proofs", "/tmp/proofs", "--successor-proposal", "/tmp/proposal.borsh"];
            assert!(Cli::try_parse_from(&proof).is_err());
            proof.extend(["--split-terms", &id]);
            assert!(Cli::try_parse_from(&proof).is_err());
            proof.extend(["--funding", "/tmp/funding"]);
            assert!(Cli::try_parse_from(&proof).is_ok());
            let mut bind = vec!["misaka", "mining", "bind-tb1-keys", "--pinned-block", &id,
                "--assignment", &id, "--seat", "0", "--owner-seed", "/tmp/owner",
                "--proofs-file", "/tmp/proofs", "--owner-journal", "/tmp/journal",
                "--funding", "/tmp/funding", "--output-packet", "/tmp/packet",
                "--successor-proposal", "/tmp/proposal.borsh"];
            assert!(Cli::try_parse_from(&bind).is_err());
            bind.extend(["--split-terms", &id]);
            assert!(Cli::try_parse_from(&bind).is_ok());
            let mut deferred = bind.clone();
            deferred[3] = "--pinned-block-file";
            deferred[4] = "/tmp/reviewed-block.fifo";
            assert!(Cli::try_parse_from(&deferred).is_ok());
            deferred.extend(["--pinned-block", &id]);
            assert!(Cli::try_parse_from(&deferred).is_err());
            bind.drain(3..5);
            assert!(Cli::try_parse_from(&bind).is_err());
            let review = ["misaka", "mining", "review-tb1-key-terms", "--pinned-block", &id,
                "--assignment", &id, "--output-successor-proposal", "/tmp/proposal.borsh"];
            assert!(Cli::try_parse_from(review).is_ok());
            let mut conflicting = review.to_vec();
            conflicting.push("--event-service");
            assert!(Cli::try_parse_from(conflicting).is_err());
            let manual = ["misaka", "mining", "review-tb1-key-terms", "--pinned-block", &id,
                "--assignment", &id, "--successor-schedule", "/tmp/opening.borsh"];
            assert!(Cli::try_parse_from(manual).is_err());
        }).unwrap().join().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn mad2_and_capital_accept_exactly_one_reviewed_block_source() {
        std::thread::Builder::new().stack_size(16 * 1024 * 1024).spawn(|| {
            let app = Cli::command();
            for (group, command) in [
                ("mining","sign-model-container-binding"),("mining","quote-canonical-model-work"),
                #[cfg(feature = "paid-devnet")]
                ("mining","prepare-devnet-genesis-binding"),
                ("mining","review-paid-model"),("mining","prepare-mad2-model-proposal"),("mining","prepare-mad2-model-quorum"),("mining","sign-mad2-model-vote"),
                ("mining","review-mad2-model-stop"),("mining","sign-mad2-model-stop"),("mining","prepare-mad2-model-stop"),
                ("mining","review-mad2-service-bonds"),("mining","sign-mad2-service-bond"),("mining","fund-mad2-service-bonds"),
                ("mining","review-mad2-enrollment"),("mining","fund-mad2-enrollment"),
                ("bond","fund-capital-assignment"),("bond","assign-capital"),
            ] {
                let cmd=app.find_subcommand(group).unwrap().find_subcommand(command).unwrap();
                for name in ["pinned-block","pinned-block-file"] {
                    assert!(cmd.get_arguments().any(|arg|arg.get_long()==Some(name)),"{command} {name}");
                }
            }
            let id = "01".repeat(64);
            let other = "02".repeat(64);
            let review = ["misaka", "mining", "review-paid-model", "--pinned-block", &id];
            assert!(Cli::try_parse_from(review).is_err());
            let args = [review.as_slice(), &["--class", &id, "--class", &other]].concat();
            let parsed = Cli::try_parse_from(args).unwrap();
            let Command::Mining(MiningCmd::ReviewPaidModel { class, disclosure, .. }) = parsed.command else { panic!() };
            assert_eq!(class, vec![id.parse::<kaspa_consensus_core::Hash64>().unwrap(), other.parse::<kaspa_consensus_core::Hash64>().unwrap()]);
            assert!(disclosure.is_none());
            let base = ["misaka","mining","review-mad2-service-bonds","--manifest","seats.json"];
            assert!(Cli::try_parse_from(base).is_err());
            let file=[base.as_slice(), &["--pinned-block-file", "pin.fifo"]].concat();
            assert!(Cli::try_parse_from(&file).is_ok());
            assert!(Cli::try_parse_from([base.as_slice(), &["--pinned-block", &id]].concat()).is_ok());
            assert!(Cli::try_parse_from([file.as_slice(), &["--pinned-block", &id]].concat()).is_err());
        }).unwrap().join().unwrap();
    }

    fn import_cmd() -> clap::Command {
        Cli::command().find_subcommand("key").expect("key").find_subcommand("import").expect("import").clone()
    }

    /// **SA-1: there is no flag that takes the seed as a value.**
    ///
    /// A seed on the command line is in `ps` output for the life of the process and in the shell
    /// history for the life of the host. Every spelling anyone would reach for is tried here, so
    /// "someone adds `--seed` back for convenience" is a failing test rather than a code review
    /// that may not happen.
    #[test]
    fn a_seed_on_argv_is_refused() {
        // The whole CLI is one clap derive tree: parsing it in a debug build needs more than the test harness's 2 MiB
        // thread stack, so this test parses on a thread of its own with room (it overflowed otherwise).
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                for flag in ["--seed", "--seed-hex", "--hex", "--mnemonic", "--key", "--secret"] {
                    let parsed = Cli::try_parse_from(["misaka", "key", "import", "--out", "/tmp/never-written", flag, SEED_HEX]);
                    assert!(parsed.is_err(), "`key import {flag} <seed>` parsed — a seed must have no argv door");
                }
                // A bare positional is the same door with the flag filed off.
                assert!(Cli::try_parse_from(["misaka", "key", "import", "--out", "/tmp/never-written", SEED_HEX]).is_err());
            })
            .expect("the parsing thread starts")
            .join()
            .expect("a seed on argv is refused");
    }

    /// **SA-1: no argument of `key import` reads the environment.**
    ///
    /// An environment variable is inherited by every child this process spawns — the model worker
    /// included, until ADR-0079 R-01 lands — so an `env = …` on this command would hand the seed
    /// to processes that have no business holding it. The check walks the parser rather than
    /// grepping, so it also catches one added through a `#[command(flatten)]`.
    #[test]
    fn no_import_argument_reads_the_environment() {
        for arg in import_cmd().get_arguments() {
            assert!(arg.get_env().is_none(), "`key import --{}` reads an env var; the seed path must not", arg.get_id());
        }
    }

    /// The two legitimate sources are stdin and a file PATH, and they are mutually exclusive: a
    /// command given both would have to pick one, and an operator would not know which.
    #[test]
    fn the_two_seed_sources_are_stdin_and_a_path() {
        assert!(Cli::try_parse_from(["misaka", "key", "import", "--out", "/tmp/o", "--hex-stdin"]).is_ok());
        assert!(Cli::try_parse_from(["misaka", "key", "import", "--out", "/tmp/o", "--hex-file", "/tmp/s"]).is_ok());
        assert!(
            Cli::try_parse_from(["misaka", "key", "import", "--out", "/tmp/o", "--hex-stdin", "--hex-file", "/tmp/s"]).is_err(),
            "two sources at once must be refused at the parser, not silently ranked"
        );
    }

    /// A support request commonly starts with only a carrier outpoint. Inspecting whether the
    /// chain registered it is a public read, so the command must parse without making the operator
    /// locate or expose a seed first. Keep the three documented spellings equivalent.
    #[test]
    fn bond_status_can_inspect_an_exact_outpoint_without_a_key() {
        let outpoint = format!("{}:0", "09".repeat(64));
        let class = "42".repeat(64);
        for flag in ["--bond", "--outpoint", "--carrier"] {
            assert!(
                Cli::try_parse_from(["misaka", "bond", "status", flag, &outpoint]).is_ok(),
                "bond status did not accept its keyless {flag} lookup"
            );
        }
        assert!(
            Cli::try_parse_from(["misaka", "bond", "status", "--bond", &outpoint, "--class-id", &class]).is_ok(),
            "an explicit diagnostic class remains accepted"
        );
    }

    #[test]
    fn position_account_is_a_keyless_read_with_local_rules() {
        let model = kaspa_consensus_core::Hash64::from_u64_word(1);
        let owner = kaspa_consensus_core::Hash64::from_u64_word(2);
        let (m, o) = (model.to_string(), owner.to_string());
        let args = ["misaka", "palw", "position-account", "--model", &m, "--owner", &o];
        let parsed = Cli::try_parse_from(args).expect("keyless POSITION account");
        assert!(matches!(parsed.command, Command::Palw(PalwCmd::PositionAccount { model: a, owner: b, bond: None })
            if a == model && b.resolve("mainnet").unwrap() == owner));
        for extra in [["--key-file", "secret"], ["--daa", "0"], ["--claim", &m]] {
            assert!(Cli::try_parse_from(args.into_iter().chain(extra)).is_err());
        }
    }

    #[test]
    fn service_income_contract_export_is_keyless_and_accepts_no_remote_rules() {
        let args = ["misaka", "palw", "service-income-contract"];
        let parsed = Cli::try_parse_from(args).expect("local contract export");
        assert!(matches!(parsed.command, Command::Palw(PalwCmd::ServiceIncomeContract)));
        for extra in [["--contract", "remote.json"], ["--key-file", "secret"], ["--claim", "00"]] {
            assert!(Cli::try_parse_from(args.into_iter().chain(extra)).is_err());
        }
    }

    #[test]
    fn validator_forwarding_only_exposes_recovery_commands() {
        assert_eq!(VALIDATOR_RECOVERY_COMMANDS, &["keygen", "unbond", "balance"]);
    }

    /// **SA-4: `misaka miner` does not exist.**
    ///
    /// It forwarded to `kaspa-pq-miner`, which is on no fleet host — and the forwarder falls
    /// through to the bare name on `$PATH`, so the subcommand ran whatever a writable `PATH` entry
    /// held. On a network whose only hash lane is the fee-only heartbeat it could not have earned
    /// anything even if the binary were real, so Decision 4 resolves to deletion rather than to
    /// shipping a miner.
    #[test]
    fn the_miner_subcommand_is_gone() {
        assert!(Cli::command().find_subcommand("miner").is_none(), "`misaka miner` is back — SA-4 deleted it");
        assert!(Cli::try_parse_from(["misaka", "miner"]).is_err());
        assert!(Cli::try_parse_from(["misaka", "miner", "--blocks", "1"]).is_err());
        // The sibling forwarder is deliberately untouched: `validator` forwards to a binary this
        // tree actually builds, which is the difference SA-4 turns on.
        assert!(Cli::command().find_subcommand("validator").is_some());
    }

    #[test]
    fn evm_features_preserve_history_without_reopening_eoa_signing() {
        let cli = Cli::command();
        for (group, retired) in [
            ("evm", &["wallet", "send", "deploy", "call"][..]),
            ("palw", &["model-evm-buy", "model-evm-sell", "model-evm-seed"][..]),
        ] {
            let cmd = cli.find_subcommand(group).unwrap();
            for &name in retired {
                assert!(cmd.find_subcommand(name).is_none(), "{group} {name}");
                let err = Cli::try_parse_from(["misaka", group, name, "--help"]).err().unwrap();
                assert_eq!(err.kind(), clap::error::ErrorKind::InvalidSubcommand);
            }
        }
        let evm = cli.find_subcommand("evm").unwrap();
        for name in ["balance", "nonce", "tx", "view", "deposit-lock", "claim", "refund"] {
            assert!(evm.find_subcommand(name).is_some(), "{name}");
        }
        assert!(cli.find_subcommand("palw").unwrap().find_subcommand("model-evm-position").is_some());
        #[cfg(unix)]
        assert!(cli.find_subcommand("wallet").unwrap().find_subcommand("falcon").is_some());
        #[cfg(feature = "prea")]
        assert!(cli.find_subcommand("prea").unwrap().find_subcommand("sign-root").is_some());
    }

    #[test]
    fn shard_licensing_has_no_signing_command_but_local_court_evidence_remains() {
        let command = Cli::command();
        let palw = command.find_subcommand("palw").unwrap();
        for name in ["shard-plan", "bond-shards"] {
            assert!(palw.find_subcommand(name).is_none());
            let err = Cli::try_parse_from(["misaka", "palw", name, "--help"]).err().unwrap();
            assert_eq!(err.kind(), clap::error::ErrorKind::InvalidSubcommand);
        }
        for name in ["shard-accuse", "submit-object"] {
            assert!(palw.find_subcommand(name).is_some());
        }
    }

    #[test]
    fn immutable_lines_keep_history_without_owner_retirement_or_version_writers() {
        let command = Cli::command();
        let palw = command.find_subcommand("palw").unwrap();
        for name in ["line-retire", "version-publish", "version-promote", "version-withdraw"] {
            assert!(palw.find_subcommand(name).is_none(), "{name}");
            let err = Cli::try_parse_from(["misaka", "palw", name, "--help"]).err().unwrap();
            assert_eq!(err.kind(), clap::error::ErrorKind::InvalidSubcommand, "{name}");
        }
        for name in ["line-list", "line-log", "line-show", "line-roles", "line-transfer"] {
            assert!(palw.find_subcommand(name).is_some(), "{name}");
        }
    }

    #[cfg(all(unix, feature = "paid-devnet"))]
    #[test]
    fn isolated_profile_and_role_release_accept_only_one_pin_each() {
        let profile = ["--paid-devnet-profile", "manifest", "digest", "economics"];
        let role = ["--common-role-release-v2", "role.json", "digest"];
        let parse = |extra: &[&str]| {
            Cli::try_parse_from(["misaka"].into_iter().chain(profile).chain(role)
                .chain(extra.iter().copied()).chain(["palw", "vesting"]))
        };
        let parsed = parse(&[]).expect("one pinned profile and release");
        assert_eq!(parsed.common_role_release_v2, ["role.json", "digest"]);
        let option = ["--tb1-generation-rules", "generation.json", "digest"];
        assert_eq!(parse(&option).unwrap().tb1_generation_rules, ["generation.json", "digest"]);
        assert!(parse(&[option, option].concat()).is_err());
        assert!(parse(&profile).is_err());
        assert!(parse(&role).is_err());
    }

    /// **ADR-0152 P2-11 (T52): `palw vesting` names at most one payee** — a bond, an address or a
    /// claim, or none for the chain's totals.
    #[test]
    fn palw_vesting_parses_one_payee_at_most() {
        let bond = format!("{}:0", "ab".repeat(64));
        let parsed = Cli::try_parse_from(["misaka", "palw", "vesting", "--bond", &bond, "--limit", "20"]).expect("parses");
        assert!(
            matches!(&parsed.command, Command::Palw(PalwCmd::Vesting { bond: Some(b), address: None, limit: 20, .. }) if *b == bond)
        );
        let chain = Cli::try_parse_from(["misaka", "palw", "vesting", "--json"]).expect("parses");
        assert!(matches!(chain.command, Command::Palw(PalwCmd::Vesting { bond: None, address: None, claim: None, json: true, .. })));
        assert!(
            Cli::try_parse_from(["misaka", "palw", "vesting", "--bond", &bond, "--claim", &"cd".repeat(64)]).is_err(),
            "two payees at once are refused before the node is asked"
        );
    }

    /// **ADR-0127: `palw settlement` takes the accepting DAA score and an optional depth to wait
    /// for, and its help says the depth is anchors, not blocks.**
    #[test]
    fn palw_settlement_parses_and_says_the_depth_is_anchors() {
        let parsed = Cli::try_parse_from(["misaka", "palw", "settlement", "--daa", "4242", "--min-depth", "6"]).expect("parses");
        assert!(matches!(parsed.command, Command::Palw(PalwCmd::Settlement { daa: 4242, min_depth: Some(6) })));
        let bare = Cli::try_parse_from(["misaka", "--output", "json", "palw", "settlement", "--daa", "0"]).expect("parses");
        assert!(matches!(bare.command, Command::Palw(PalwCmd::Settlement { daa: 0, min_depth: None })));
        assert!(Cli::try_parse_from(["misaka", "palw", "settlement"]).is_err(), "the DAA score is required");
        assert!(Cli::try_parse_from(["misaka", "palw", "settlement", "--daa", "-1"]).is_err());

        let command = Cli::command();
        let settlement = command.find_subcommand("palw").and_then(|p| p.find_subcommand("settlement")).expect("the subcommand");
        let help = settlement
            .get_arguments()
            .find(|a| a.get_id() == "min_depth")
            .and_then(|a| a.get_help())
            .map(|h| h.to_string())
            .expect("--min-depth documents itself");
        assert!(help.contains("anchors, not blocks"), "{help}");
        assert!(help.contains("larger payments should wait for more anchors"), "{help}");

        let listed =
            Cli::try_parse_from(["misaka", "wallet", "utxo", "list", "--address", "misakatest:q", "--recent", "3"]).expect("parses");
        assert!(matches!(listed.command, Command::Wallet(WalletCmd::Utxo(UtxoCmd::List { recent: 3, .. }))));
    }

    /// **Every command defaults to testnet-12 through the one default the operator commands use,
    /// and a named network still wins** (docs/operations/mining/testnet12-join-mining.md: `misaka bond`, `wallet` and
    /// `key` used to fall back to testnet-10 while `misaka mining` fell back to testnet-12).
    #[test]
    fn every_command_defaults_to_the_one_network_and_a_named_one_wins() {
        use crate::node::{DEFAULT_NETWORK, resolve_network};
        assert_eq!(DEFAULT_NETWORK, "testnet-12", "the public network since the 2026-09-22 regenesis");
        assert_eq!(resolve_network(None, None), DEFAULT_NETWORK);
        assert_eq!(resolve_network(None, Some("testnet-11".into())), "testnet-11", "~/.misaka/config.toml beats the default");
        assert_eq!(
            resolve_network(Some("testnet-10".into()), Some("testnet-11".into())),
            "testnet-10",
            "flag / MISAKA_NETWORK beat it"
        );
        // The global flag is read the same way by every command family; with no flag the value is
        // the env's (clap), and only an unset env reaches the default. The env is read, never set,
        // so this test cannot move a neighbour's.
        let env = std::env::var("MISAKA_NETWORK").ok();
        for argv in [
            vec!["misaka", "bond", "status", "--bond", "aa:0"],
            vec!["misaka", "wallet", "utxo", "list", "--address", "misakatest:q"],
            vec!["misaka", "key", "pubkey", "--key-file", "/tmp/never-read"],
        ] {
            let plain = Cli::try_parse_from(&argv).expect("parses");
            assert_eq!(plain.network, env, "{argv:?}: no flag → the env's value or none");
            assert_eq!(resolve_network(plain.network.clone(), None), env.clone().unwrap_or_else(|| DEFAULT_NETWORK.to_string()));
            let mut named = argv.clone();
            named.insert(1, "--network=testnet-11");
            let named = Cli::try_parse_from(&named).expect("parses");
            assert_eq!(resolve_network(named.network, Some("testnet-10".into())), "testnet-11", "{argv:?}: the flag wins");
        }
    }
}

#[cfg(unix)]
fn release_revision() -> &'static str {
    #[cfg(node_revision)]
    return env!("MISAKA_NODE_FULL");
    #[cfg(not(node_revision))]
    ""
}

fn release_version() -> &'static str {
    #[cfg(node_revision)]
    return concat!(env!("CARGO_PKG_VERSION"), " ", env!("MISAKA_NODE_FULL"));
    #[cfg(not(node_revision))]
    kaspa_utils::git::version_with_commit()
}
