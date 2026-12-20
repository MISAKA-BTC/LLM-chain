# `kaspad` — MISAKA node

`kaspad` is the MISAKA full-node daemon. The binary name and many crate names are inherited from rusty-kaspa, but MISAKA has its own PQ-only transaction rules, networks and genesis.

## Join Testnet-12

Use the [node guide](../docs/getting-started/run-node.md) for the Linux release, its matching profile, startup command and network identifiers. The [build guide](../docs/getting-started/build.md) covers building the node from source.

## Historical Testnet-11 setup

```bash
cargo build --release -p kaspad
./target/release/kaspad \
  --testnet --netsuffix=11 \
  --utxoindex \
  --rpclisten-borsh=default
```

Testnet-11 uses DNS seeders by default. If an explicit bootstrap is required, resolve a seeder
for that invocation and pass its IP to `--addpeer`; do not persist a resolved seeder IP.

Verify consensus fingerprint:

```text
79b49c238c46b0d97ab9b46d79fd5f85f8b50da623921a53f0af361515d50640
```

A normal full node needs no model artifact or Bond. PALW production is configured with `misaka --network testnet-11 mining setup`; an external hash miner cannot produce Testnet-11 PALW blocks.

### Testnet-11 endpoints

- P2P: `26311` for suffix 11
- gRPC: `127.0.0.1:26210`
- wRPC Borsh: `127.0.0.1:27210` when enabled
- wRPC JSON: `127.0.0.1:28210` when enabled

## Documentation

- [Root README](../README.md)
- [Historical Testnet-11 node operator guide](https://github.com/MISAKA-BTC/LLM-chain/blob/8b66607a30f3b3878b9ec4c2ae9dcf74c1845c35/docs/history/networks/testnet-11/testnet11-node-operator.md)
- [Historical Testnet-11 PALW producer guide](https://github.com/MISAKA-BTC/LLM-chain/blob/8b66607a30f3b3878b9ec4c2ae9dcf74c1845c35/docs/history/networks/testnet-11/testnet11-join-mining.md)
- [Documentation map](../docs/README.md)
- [Upstream rusty-kaspa](https://github.com/kaspanet/rusty-kaspa)
