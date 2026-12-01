# `misaka` — unified operator CLI

`misaka` is the current operator entry point for testnet-12 mining, verification, model, wallet and observability tasks.

## Build

```bash
cargo build --release -p misaka-cli
./target/release/misaka --help
```

Always select the current live network explicitly:

```bash
misaka --network testnet-12 <command>
```

The CLI resolves the network from the command line, then MISAKA_NETWORK, then its configuration file, and defaults to testnet-12.

## Start mining

```bash
misaka --network testnet-12 mining setup
misaka --network testnet-12 mining start --print-command
misaka --network testnet-12 mining start
misaka --network testnet-12 mining status --watch 5
```

The setup wizard is resumable and checks node identity, model, key, funds, Bond, artifact, panel capability and fee output before writing `~/.misaka/mining.toml`.

## Bond inspection

```bash
misaka --network testnet-12 bond status --bond <txid>:<index>
```

Exact-outpoint status is read-only and keyless. `--class-id` is optional; when omitted, BASE-0/Floor is used for the lookup and sizing output.

## Main command groups

- `mining` — setup/start/status/stop/run
- `doctor` — node and producer readiness
- `work`, `logs`, `rewards` — lifecycle and payout
- `verifier` — PALW verifier tooling. A selected G14 seat has a protocol-defined service reward under [RFC-0016](../../../docs/rfc/0016-position-market-and-rewards.md)
- `model`, `position` — class/catalog/market operations
- `dashboard` — read-only UI on `127.0.0.1:8791`
- `validator` — historical DNS bond inspection and lifecycle commands. Model BFT admission follows [RFC-0007](../../../docs/rfc/0007-bft-model-admission.md)
- `node`, `wallet`, `bond`, `palw`, `evm`, `key`

Use each subcommand's `--help`; it is generated from the same argument definitions as the binary.

## Endpoints

Use `misaka --network testnet-12 config show` to inspect resolved endpoints. Supply `--rpc` for the node’s wRPC Borsh address, `--node-grpc` for gRPC, and `--evm-rpc` for EVM JSON-RPC when the deployment uses custom ports. An example node with explicit loopback bindings is in the [testnet-12 node guide](../../../docs/getting-started/run-node.md).

## Output and exit behavior

`--output human|json` selects human or script output. `--quiet` suppresses non-essential human text. Non-zero exits distinguish argument/configuration, network identity, connection, readiness, transaction rejection and timeout failures; scripts should inspect JSON `exitCode` or the process status rather than matching prose.
