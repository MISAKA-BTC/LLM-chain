# Testnet-12 producer resources

For current release files, startup checks and network identifiers, use the [node guide](../../getting-started/run-node.md). Producer requirements are in the [mining guide](../../getting-started/mining.md).

## 4. Funds

Before funding a producer, check the network, synchronization, the selected model's admission status, applicable bond and fee requirements in the [participation guide](../../getting-started/mining.md).

## Historical release-check inputs

The four values below are inputs to [the re-pin tool](../../../scripts/release/t12_repin.py) for the earlier Testnet-12 profile. Current release identifiers are published in the [node guide](../../getting-started/run-node.md).

The genesis is `a27f8f44…`. The premine sits on `5e0d5f1b…`.

```text
Consensus params fingerprint: edf472294c89dab0e64e625dbdfcd039b91081b05f89eacf8ba2aa25baa3a189 (network testnet-12)
Consensus fence schedule: 750, 1000, 1300, 1700, 2000, 3600, 5300, 5395, 5490, 5585, 15500, 18400, 18640 (schedule id 4024a6e74d7aeb170d99e67c6d8fbe7884d71a716ccb778cd1ee526d01781b04)
```
