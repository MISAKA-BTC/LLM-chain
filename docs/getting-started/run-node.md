# ノードを動かす — LLMarket coin (LMC) testnet-12 (DAA 22,649 / 22,760 / 22,850 fence 対応)

## 1. 起動コマンド

```sh
./target/release/kaspad \
  --testnet --netsuffix=12 \
  --utxoindex \
  --rpclisten-json=127.0.0.1:26314 \
  --rpclisten-borsh=127.0.0.1:26313
```

- RPC は必ず `127.0.0.1` に限定し、外部へ直接公開しないでください。
- 既存の `testnet-12` DB がある場合もそのまま継続起動できます（DAA `22,649` で `palw_model_panel_one_retention_v1`、DAA `22,760` で `palw_common_admission_v1`、DAA `22,850` で `palw_full_protocol_v1` が自動有効化されます）。

## 2. コンセンサス識別子と同期状態の確認

起動ログに以下の識別子が出力され、[release.json](../../release.json) と一致することを確認してください。

- **Network**: `testnet-12`
- **Genesis**: `a27f8f44fe4d91a5…`
- **Consensus params fingerprint**: `4d2b4faf3ba1bfd740e374c7d6f9620bbd6a672ed87baad4700acb6d6fe14d9e`
- **Consensus fence schedule**: `750, 1000, 1300, 1700, 2000, 3600, 5300, 5395, 5490, 5585, 15500, 18400, 18640, 22649, 22760, 22850`
- **Consensus schedule ID**: `150dfc19b6ba278259e6b672bf91e0d9d275a1ac08372ad1dd10c9f3dac43b8d`

## 3. 関連資料
- [testnet-12 参加詳細手順](../operations/mining/testnet12-join-mining.md)
- [liveness probe](../operations/node/node-liveness-probe.md) / [hardening](../security/public-deployment-hardening.md) / [設計状態](../STATUS.md)
