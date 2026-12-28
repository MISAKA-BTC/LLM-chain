<h1>LLMarket coin (LMC) — post-quantum native authorization and proof of AI work</h1>

> **LLMarket coin の設計前提(すべての ADR・RFC・Spec の上位): [不可侵原則](docs/PRINCIPLES.md)** — 確率的に検出し、公開証拠で局所化し、決定論的に裁き、経済的に不正を抑止する。 *Probabilistic Detection. Public Localization. Deterministic Adjudication. Economic Deterrence.*

**LLMarket coin** is a fork of [rusty-kaspa](https://github.com/kaspanet/rusty-kaspa) that uses **ML-DSA-87** (FIPS 204, NIST category 5) for current native transaction authorization. The full EVM PQ-only migration is specified for testnet-13 and requires profile activation.

Bonded producers run registered models. FOW1 binds the work and its Ticket. A selected G14 verifier re-executes the claim independently, and public challenges go to deterministic Court. Nodes apply the claim's admission profile to Final, the winning Ticket and single consumption before accepting an award block. [Design principles](docs/PRINCIPLES.md)

The native token is **LLMarket coin**, ticker **LMC**.
Addresses keep the `misaka` technical prefix (`misaka…` mainnet, `misakatest…` testnet, `misakadev…` devnet). The node binary is named
`kaspad` and upstream crates keep their `kaspa-*` names.

## Join Testnet-12 · 公開テストネットに参加する

**[Run a node / ノード起動手順](docs/getting-started/run-node.md)** · [RC6 downloads](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-tb1-37500-rc6) · [File sizes and SHA-256](docs/operations/releases/testnet12-linux-x86_64.json)

Linux x86-64 with glibc 2.39+ can use the prebuilt node. No wallet, deposit, model weights or mining pool are required to connect and check sync.

1. [Download and verify all seven files](docs/getting-started/run-node.md#download). Use the release assets together, including the public profile.
2. [Start the node](docs/getting-started/run-node.md#start) with two explicit peers and local RPC.
3. [Check sync and network IDs](docs/getting-started/run-node.md#verify) in a second terminal. [Troubleshooting](docs/getting-started/run-node.md#help)

**2026-12-28** · [RC6](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-tb1-37500-rc6) includes the TB1 recovery Fence at **selected DAA 37,500**. At 23:07 JST all four public nodes were still on the previous build at DAA 37,295. Verify the files now and wait for the public switch before initial sync. Upgrade the node, CLI and profile together. Full sync from an empty database and the first paid Claim through G14 Final remain unverified.

**日本語**　[RC6の取得と検証](docs/getting-started/run-node.md)には鍵も送金も不要です。公開4台は切替準備中です。初回同期は公開側の切替確認後に進めてください。発効点は選択DAA 37,500です。[有償採掘と検証](docs/getting-started/mining.md)はまだ実証中です。

[Build from source](docs/getting-started/build.md) · [Release history](docs/operations/releases/release-notes-pending.md)

### Model governance and settlement

- MAD2 admits a compatible model through a signed decision of its frozen roster. For `n = 3f + 1`, the quorum is `2f + 1` distinct members. DAG selection and individual claim approval have separate rules. [Model admission](docs/rfc/0007-bft-model-admission.md)
- G14 assigns one eligible verifier other than the producer. The verifier checks the entire execution and signs the assignment. Public challengers can submit direct evidence. A prior claim keeps its original deadlines and liabilities. [G14](docs/rfc/0008-g14-panel-and-verification.md) · [Consensus credit](docs/rfc/0011-gate-c-and-consensus-credit.md)
- Each admitted model has coefficient 1.0 and one MOE3 market. The issuance budget funds miner POSITION purchases (50%), permanent LP POSITION purchases (20%), LP cash (20%), Panel service (5%) and BFT service (5%). Use the RFC's integer formulas and eight-decimal POSITION units for reconciliation. [Markets and rewards](docs/rfc/0016-position-market-and-rewards.md)
- Before upgrading, verify the selected ledger, release digests and [restore procedure](docs/operations/releases/release-process.md). [Award blocks and settlement](docs/rfc/0015-dag-blocks-and-settlement.md)

## More ways to participate

| Goal | Guide |
| --- | --- |
| Prepare for PALW mining | [Producer requirements](docs/getting-started/mining.md) |
| Learn about independent re-execution | [G14 Panel and model governance](docs/getting-started/validator.md) |
| Build and test locally | [Build](docs/getting-started/build.md) · [Tests and benchmarks](docs/getting-started/testing.md) |

### Mainnet synchronization requirements (pending activation)

For the initial release, obtain a recent authenticated checkpoint using the published network procedure. Match the network, genesis, profile, block, state and index roots, unresolved obligations and retention commitments. An untrusted peer cannot select its own trust anchor. A joining node trusts that accepted history through the checkpoint is valid. It must authenticate the imported rows against those roots, retain open obligations and verify subsequent transitions under their original contracts. Archival storage alone does not re-execute every historical Work. Stop sync and external settlement if the checkpoint is stale, unapproved or missing required material. See [RFC-0018](docs/rfc/0018-storage-pruning-and-ibd.md) and the [release plan](docs/maintenance/mainnet-initial-1220.md).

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
