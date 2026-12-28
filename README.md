<h1>LLMarket coin (LMC) — post-quantum native authorization and proof of AI work</h1>

> **LLMarket coin の設計前提(すべての ADR・RFC・Spec の上位): [不可侵原則](docs/PRINCIPLES.md)** — 確率的に検出し、公開証拠で局所化し、決定論的に裁き、経済的に不正を抑止する。 *Probabilistic Detection. Public Localization. Deterministic Adjudication. Economic Deterrence.*

**LLMarket coin** is a fork of [rusty-kaspa](https://github.com/kaspanet/rusty-kaspa) that uses **ML-DSA-87** (FIPS 204, NIST category 5) for current native transaction authorization. The full EVM PQ-only migration is specified for testnet-13 and requires profile activation.

Bonded producers run registered models. FOW1 binds the work and its Ticket. A selected G14 verifier re-executes the claim independently, and public challenges go to deterministic Court. Nodes apply the claim's admission profile to Final, the winning Ticket and single consumption before accepting an award block. [Design principles](docs/PRINCIPLES.md)

The native token is **LLMarket coin**, ticker **LMC**.
Addresses keep the `misaka` technical prefix (`misaka…` mainnet, `misakatest…` testnet, `misakadev…` devnet). The node binary is named
`kaspad` and upstream crates keep their `kaspa-*` names.

## Join Testnet-12 · 公開テストネットに参加する

> [!WARNING]
> **Upgrade on hold / RC6への切替を保留してください。**
> At 08:43 JST on 29 December 2026, all four managed public nodes agreed at selected DAA 37,508 on the previous profile. They passed 37,500 without activating RC6. The two profiles reject each other at this height. Do not start or upgrade with RC6 until a new operator notice. If already on RC6, suspend signing and submissions, preserve the DB and journals, and do not downgrade in place.
>
> 12月29日08:43 JST、管理する公開4台は旧設定のまま選択DAA 37,508に一致しました。RC6の復旧規則はこの4台で発効していません。現在は設定の異なるピアと接続できないため、新規起動と切替を見合わせてください。既にRC6を使用している場合は署名・送信を控え、DB・鍵・署名記録を保全してください。既存DBを旧版で開き直したり削除したりしないでください。

[RC6 notice / 配布状況](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-tb1-37500-rc6) · [File sizes and SHA-256](docs/operations/releases/testnet12-linux-x86_64.json) · [Node guide / 参加手順（保留中）](docs/getting-started/run-node.md)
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
