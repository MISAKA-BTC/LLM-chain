<h1>LLMarket coin (LMC) — post-quantum (PQ-only) Kaspa with proof of AI work</h1>

> **LLMarket coin の設計前提(すべての ADR・RFC・Spec の上位): [不可侵原則](docs/PRINCIPLES.md)** — 確率的に検出し、公開証拠で局所化し、決定論的に裁き、経済的に不正を抑止する。 *Probabilistic Detection. Public Localization. Deterministic Adjudication. Economic Deterrence.*

**LLMarket coin** is a post-quantum, **PQ-only** fork of [rusty-kaspa](https://github.com/kaspanet/rusty-kaspa). It replaces Kaspa's
secp256k1/Schnorr transaction authorization with **ML-DSA-87** (FIPS 204, NIST category 5) and makes every non-PQ path
unrepresentable at the consensus, mempool and wallet layers. Blocks are produced by **PALW** (proof of AI work): bonded producers run
registered models. Under the **G14** ruleset, payment requires both `Final` and claim-level `SecurityCertified` approval
from randomly selected Panel verifiers under an explicitly stated honest-fraction assumption; local replay alone does not authorize credit.
Cryptographic proofs of model computation (ZK, zk-SNARK/STARK, zkVM/zkML) are permanently excluded ([docs/PRINCIPLES.md §8](docs/PRINCIPLES.md)).

The native token is **LLMarket coin**, ticker **LMC**.
Addresses keep the `misaka` technical prefix (`misaka…` mainnet, `misakatest…` testnet, `misakadev…` devnet). The node binary is named
`kaspad` and upstream crates keep their `kaspa-*` names.

## Current network: testnet-12 (full RFC-0001..0020 prospective fences)

```bash
cargo build --release --locked -p kaspad --features evm --bin kaspad
./target/release/kaspad --testnet --netsuffix=12 --utxoindex
```

- **Consensus ruleset & fences**:
  - **G14 All-Model Panel=1 (`palw_model_panel_one_v1`)**: active from **DAA 18,640** ([RFC-0042](docs/rfc/0042-all-model-g14-panel-one.md)).
  - **ModelOne retention (`palw_model_panel_one_retention_v1`)**: scheduled at **DAA 22,649**.
  - **Step 1–3 common admission / FOW1 / MOE3 / BMR1 (`palw_common_admission_v1`)**: scheduled at **DAA 22,760**.
  - **Full RFC-0005..0020 protocol (`palw_full_protocol_v1`)**: scheduled at **DAA 22,850** — lifts QF1 (`RFC-0005`) `REVIEW_HOLD` and activates the 4-node **ML-DSA-87** TB1/MAD2 BFT committee (`RFC-0006` / `RFC-0007`, plan ID `d352aa5b91b37314…`, panel policy ID `45c05435508e0edc…`) alongside RFC-0018/0019 RPC diagnostic views (`moe3-market`, `bmr1-retirement`, `mad2-admission`, `tb1-committee`, `pruned-storage`).
  - **[Release manifest](release.json)**: genesis `a27f8f44fe4d91a5…`, params fingerprint `4d2b4faf3ba1bfd7…`, schedule ID `150dfc19b6ba2782…`.
  - Nodes built from older commits will diverge at DAA 22,649; build from `main` to join and stay synced across all scheduled fences.
- **Model tiers, BFT model addition & burn pause** ([PRINCIPLES §9](docs/PRINCIPLES.md), [RFC-0007](docs/rfc/0007-bft-model-admission.md), [RFC-0053](docs/rfc/0053-additional-model-burn-pause.md)):
  - Genesis and annual-fork designated models carry weight `1.0`. Additional registered models are fixed at `0.3` without per-model quality screening; anyone may pause an additional model by burning LMC and only its registrant may unpause it by burning LMC.
  - Claim-level verification (Court, Gate C / `SecurityCertified`, per-claim drawn Panel verifiers) applies to every model tier.
  - Fixed DNS-finality BFT validators are deprecated in the target design; per-claim drawn Panel verifiers handle consensus credit authentication.
- **Finality & upcoming specifications**:
  - Read the [launch note](docs/history/networks/testnet-12/t12-launch-2026-09-25.md) before relying on the chain — **never count blocks, blue-score depth or DAA as finality on testnet-12**; use finality depth or a `Final` PALW anchor with claim-level `SecurityCertified` approval.
  - Zero-genesis-bond startup is specified in [RFC-0041](docs/rfc/0041-genesis-bond-free-bootstrap.md).
  - Pending public activation: MAS1 ([RFC-0065](docs/rfc/0065-model-admission-screening-and-bft-stop.md)) and QF1 ([RFC-0066](docs/rfc/0066-qwen3-fow1-execution-and-readout.md)). Full activation remains dormant until its readiness gates pass.

## Quick start (post-DAA 22,649 join flow)

| Step | Guide |
| --- | --- |
| 1. Build from source | [docs/getting-started/build.md](docs/getting-started/build.md) |
| 2. Run & sync a node | [docs/getting-started/run-node.md](docs/getting-started/run-node.md) |
| 3. Mine (PALW producer & Panel) | [docs/getting-started/mining.md](docs/getting-started/mining.md) |
| 4. Panel verifier vs legacy BFT validator | [docs/getting-started/validator.md](docs/getting-started/validator.md) |
| 5. Benchmarks and tests | [docs/getting-started/testing.md](docs/getting-started/testing.md) |

## Documentation

Start at the [documentation map](docs/README.md): architecture ([overview](docs/architecture/overview.md), [what is different from
Kaspa](docs/architecture/differences-from-kaspa.md)), the [ADRs (50 books)](docs/adr-v2/README.md), [RFCs (20 books)](docs/rfc-v2/README.md), specs, design
records, operations and retained history.

## Repository layout

Upstream rusty-kaspa components keep their places (`consensus/`, `crypto/`, `rpc/`, `protocol/`, `mining/`, `wallet/`, `database/`,
`kaspad/`, `bridge/` (Stratum bridge), …). LLMarket coin protocol crates live under `misaka/` (technical crate/directory prefix unchanged).

| Path | Contents |
| --- | --- |
| `misaka/palw/` | PALW crates: `core`, `kernel`, `base0`, `sdk`, `gateway`, `agent`, `worker`, `remote`, `panel`, `security`, … and `tir/{core,exec,lower,artifact,conformance,sketch}` |
| `testing/reference/` | Independent second implementations (`palw-reference2`, `palw-tir-ref2`, `palw-base0-ref2`) |
| `experiments/` | Isolated prototypes with their own workspace (`palw-tir-gpu`) |
| `misaka/pq/` | Post-quantum `signer`, `validator`, `validator-core` and `miner` (packages `kaspa-pq-*`) |
| `misaka/evm/` | EVM lane: `core` (package `kaspa-evm`), `indexer/{core,store-pg,service}`, Solidity `contracts` |
| `misaka/apps/`, `misaka/endpoints/` | CLI (`misaka-cli`), miner, DNS seeder, and endpoint list |
| `tools/drills/` | Drill harnesses (combined, gen, improve, tir, vertex) and `tools/` utilities |
| [`scripts/`](scripts/README.md) | `ci-gates.sh` plus `ci/`, `release/`, `verify/`, `drills/`, `ops/`, `sim/` |
| `docs/` | Documentation |

## Upstream and license

Forked from [kaspanet/rusty-kaspa](https://github.com/kaspanet/rusty-kaspa); see [LICENSE](LICENSE), [CONTRIBUTING.md](CONTRIBUTING.md)
and [SECURITY.md](SECURITY.md).
