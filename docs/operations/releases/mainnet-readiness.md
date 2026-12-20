# Mainnet readiness assessment history

The CI summary counts the items from the **25 September 2026 assessment and its October amendments**. The statuses below describe that assessment only. Mainnet activation and migration requirements are maintained in [RFC-0020](../../rfc/0020-devnet-release-and-migration.md). Testnet-12 operators should use the [release history](release-notes-pending.md) and [node guide](../../getting-started/run-node.md).

The [original assessment and evidence](https://github.com/MISAKA-BTC/LLM-chain/blob/a5fb79108b24b8a671dcbebde2dbcb6e98e70c3f/docs/operations/releases/mainnet-readiness.md) records the reasoning behind each entry.

| Recorded status | Item | Assessment area |
| --- | --- | --- |
| **PASS** | Consensus tests run on every push | Consensus |
| **PASS** | Consensus identity is explicit | Consensus |
| **PASS** | Activation-fence upgrade path exercised live | Consensus |
| **PASS** | Genesis constants guarded | Consensus |
| **PARTIAL** | Pinned fingerprints in tests | Consensus |
| **PARTIAL** | Launch gate (旧ADR-0152 §8.3) | Consensus |
| **TODO** | **Consensus rules frozen** | Consensus |
| **TODO** | Bond/time-bounded PALW production, reward and Final weight — added 2026-10-10 | Consensus |
| **TODO** | Model acquisition non-interference / distinct model-bond coinbase allocation — 2026-10-10後続改定 | Consensus |
| **TODO** | Mainnet genesis and parameters final | Consensus |
| **TODO** | The running ruleset's design is on record | Consensus |
| **TODO** | Consensus differential testing | Consensus |
| **PASS** | Post-quantum isolation enforced | Security |
| **PASS** | Dependency advisories gated | Security |
| **PASS** | Internal audits, fixed in the open | Security |
| **PARTIAL** | External review | Security |
| **TODO** | Independent audit of a release candidate | Security |
| **PARTIAL** | Fuzzing | Security |
| **PARTIAL** | Threat model | Security |
| **PARTIAL** | Vulnerability disclosure | Security |
| **PASS** | Node, CLI and validator runbooks | Operations |
| **PARTIAL** | Recovery from real incidents | Operations |
| **PARTIAL** | Drills | Operations |
| **TODO** | Recovery drills run and published | Operations |
| **TODO** | Large-scale simulation | Operations |
| **PASS** | Public DNS seeders | Network |
| **PASS** | Explorer, web wallet, public RPC | Network |
| **PASS** | App on the chain | Network |
| **PARTIAL** | Model market in use | Network |
| **TODO** | Usage published live | Network |
| **PARTIAL** | DNS finality | Network |
| **TODO** | Faucet | Network |
| **TODO** | Long soak with no consensus change | Network |
| **PASS** | Pinned toolchain | Release |
| **PASS** | Checksums published | Release |
| **PASS** | Component digests | Release |
| **PARTIAL** | Reproducible binaries | Release |
| **PARTIAL** | Multi-platform binaries | Release |
| **TODO** | Tagged releases | Release |
| **PARTIAL** | Signed artifacts | Release |
| **TODO** | Signed tags | Release |
| **PARTIAL** | SBOM | Release |
