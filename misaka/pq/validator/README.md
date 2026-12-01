# Historical DNS validator bonds

This binary supports key management, balance queries and exiting an existing DNS stake bond. The model BFT protocol and G14 Panel have separate roles and signatures. See [model admission](../../../docs/rfc/0007-bft-model-admission.md), [claim verification](../../../docs/rfc/0008-g14-panel-and-verification.md) and [DAG settlement](../../../docs/rfc/0015-dag-blocks-and-settlement.md).

## Inspect an existing bond

Build the matching checkout and inspect its supported commands.

```sh
cargo build --release --locked -p kaspa-pq-validator -p misaka-cli
./target/release/misaka --network testnet-12 validator --help
./target/release/kaspa-pq-validator unbond --help
```

Use the network and outpoint of the original bond when reading status or preparing an unbond request. A submitted request changes the bond state when accepted, and the original waiting period applies before the stake is spendable. Older releases provided a DNS epoch-signing service and commands for opening a new DNS bond. Their setup and run commands have been retired.
