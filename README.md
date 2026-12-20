<h1>LLMarket coin (LMC) — post-quantum native authorization and proof of AI work</h1>

> **LLMarket coin の設計前提(すべての ADR・RFC・Spec の上位): [不可侵原則](docs/PRINCIPLES.md)** — 確率的に検出し、公開証拠で局所化し、決定論的に裁き、経済的に不正を抑止する。 *Probabilistic Detection. Public Localization. Deterministic Adjudication. Economic Deterrence.*

**LLMarket coin** is a fork of [rusty-kaspa](https://github.com/kaspanet/rusty-kaspa) that uses **ML-DSA-87** (FIPS 204, NIST category 5) for current native transaction authorization. The full EVM PQ-only migration is specified for testnet-13 and requires profile activation.

Bonded producers run registered models. FOW1 binds the work and its Ticket. A selected G14 verifier re-executes the claim independently, and public challenges go to deterministic Court. Nodes apply the claim's admission profile to Final, the winning Ticket and single consumption before accepting an award block. [Design principles](docs/PRINCIPLES.md)

The native token is **LLMarket coin**, ticker **LMC**.
Addresses keep the `misaka` technical prefix (`misaka…` mainnet, `misakatest…` testnet, `misakadev…` devnet). The node binary is named
`kaspad` and upstream crates keep their `kaspa-*` names.

## Testnet-12

**[Download MAD2 RC3 for Linux x86-64](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-mad2-32101-rc3)** · [Start a node](docs/getting-started/run-node.md) · [Files and SHA-256 hashes](docs/operations/releases/testnet12-linux-x86_64.json)

All four public nodes run MAD2 RC3. At selected DAA 32,114, all four confirmed the boundary at DAA 32,101. The ordinary RC3 profile is obsolete. Use all seven files from the MAD2 release, including its updated profile.json, release.json and SHA256SUMS. The three binaries are unchanged from [RC3](https://github.com/MISAKA-BTC/LLM-chain/commit/d5390e9316250a653c6dcc225e08e7c2f62485cf). Linux x86-64 requires glibc 2.39 or later.

Preserve existing databases and keys. Verify sync and the selected chain before signing or sending funds. Full sync from an empty database, ordinary LLM mining and paid claims remain under test.

[Build from source](docs/getting-started/build.md) · [Release history](docs/operations/releases/release-notes-pending.md)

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
records, operations and retained history. The [repository-wide Markdown inventory](docs/maintenance/markdown-inventory.md) also covers component guides and dated handoffs outside `docs/`.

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
