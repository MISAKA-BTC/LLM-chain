<h1>LLMarket coin (LMC) — post-quantum native authorization and proof of AI work</h1>

> **LLMarket coin の設計前提(すべての ADR・RFC・Spec の上位): [不可侵原則](docs/PRINCIPLES.md)** — 確率的に検出し、公開証拠で局所化し、決定論的に裁き、経済的に不正を抑止する。 *Probabilistic Detection. Public Localization. Deterministic Adjudication. Economic Deterrence.*

**LLMarket coin** is a fork of [rusty-kaspa](https://github.com/kaspanet/rusty-kaspa) that uses **ML-DSA-87** (FIPS 204, NIST category 5) for current native transaction authorization. The full EVM PQ-only migration is specified for testnet-13 and requires profile activation.

Bonded producers run registered models. FOW1 binds the work and its Ticket. A selected G14 verifier re-executes the claim independently, and public challenges go to deterministic Court. Nodes apply the claim's admission profile to Final, the winning Ticket and single consumption before accepting an award block. [Design principles](docs/PRINCIPLES.md)

The native token is **LLMarket coin**, ticker **LMC**.
Addresses keep the `misaka` technical prefix (`misaka…` mainnet, `misakatest…` testnet, `misakadev…` devnet). The node binary is named
`kaspad` and upstream crates keep their `kaspa-*` names.

## Testnet-12

**New nodes may stall during initial sync.** On December 13, 2026 the deployed build connected to two peers but a headers proof exceeded its receive limit. Keep existing databases and wait for verified sync before signing. [Observed limits](docs/operations/releases/release-notes-pending.md)

Use the [`testnet12-palw-24618` Linux x86-64 pre-release](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-palw-24618) with its matching
`profile.json` and three class declarations. Follow the [verification and startup guide](docs/getting-started/run-node.md).
The repository's [release.json](release.json) describes an earlier configuration.

The [next rollout](docs/operations/releases/release-notes-pending.md) is pending.
DAA 29,413 is a candidate only. Keep the current profile until a release specifies the activation inputs.
[Building from source](docs/getting-started/build.md) is a separate development workflow.

### Model governance and settlement

- MAD2 admits a compatible model through a signed decision of its frozen roster. For `n = 3f + 1`, the quorum is `2f + 1` distinct members. DAG selection and individual claim approval have separate rules. [Model admission](docs/rfc/0007-bft-model-admission.md)
- G14 assigns one eligible verifier other than the producer. The verifier checks the entire execution and signs the assignment. Public challengers can submit direct evidence. A prior claim keeps its original deadlines and liabilities. [G14](docs/rfc/0008-g14-panel-and-verification.md) · [Consensus credit](docs/rfc/0011-gate-c-and-consensus-credit.md)
- Each admitted model has coefficient 1.0 and one MOE3 market. The issuance budget funds miner POSITION purchases (50%), permanent LP POSITION purchases (20%), LP cash (20%), Panel service (5%) and BFT service (5%). Use the RFC's integer formulas and eight-decimal POSITION units for reconciliation. [Markets and rewards](docs/rfc/0016-position-market-and-rewards.md)
- Before upgrading, verify the selected ledger, release digests and [restore procedure](docs/operations/releases/release-process.md). [Award blocks and settlement](docs/rfc/0015-dag-blocks-and-settlement.md)

## Quick start

| Step | Guide |
| --- | --- |
| 1. Build from source | [docs/getting-started/build.md](docs/getting-started/build.md) |
| 2. Run & sync a node | [docs/getting-started/run-node.md](docs/getting-started/run-node.md) |
| 3. Mine (PALW producer & Panel) | [docs/getting-started/mining.md](docs/getting-started/mining.md) |
| 4. Panel verification and model governance | [docs/getting-started/validator.md](docs/getting-started/validator.md) |
| 5. Benchmarks and tests | [docs/getting-started/testing.md](docs/getting-started/testing.md) |

## Documentation

Start at the [documentation map](docs/README.md): architecture ([overview](docs/architecture/overview.md), [what is different from
Kaspa](docs/architecture/differences-from-kaspa.md)), the [20 ADRs](docs/adr/README.md), [20 RFCs](docs/rfc/README.md), specs, design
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
