# ビルドする — LLMarket coin (LMC)

`main` ブランチ（DAA 22,649 fence 適用済み）からノードおよび CLI をビルドします。

## 必須環境
- **Rust**: `stable`（x86_64 Linux では `libcrux-platform` 依存のため **Rust 1.94+ / 1.97+** を使用してください）
- **ビルドコマンド**:

```sh
cargo build --release --locked -p kaspad --features evm --bin kaspad
cargo build --release --locked -p misaka-cli --bin misaka
```

## ビルド後の確認
起動前に、常時有効 duty フラグとヘルプを確認します。

```sh
./target/release/kaspad --help | grep -A1 -E -- '--palw-panel|--palw-round-lane|--palw-chain-classes'
```

3 つすべてに `ALWAYS-ON DUTY` が表示されれば正常です。

次へ: [ノードを動かす](run-node.md) / [設計状態](../STATUS.md)
