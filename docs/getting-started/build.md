# ビルドする — LLMarket coin (LMC)

対象リリースまたは候補のcommitを固定してノードおよび CLI をビルドします。

## 必須環境
- **Rust**: 対象commitの [rust-toolchain.toml](../../rust-toolchain.toml) を確認し、実際に使用した版とtargetを記録してください。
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

表示はそのバイナリのCLI設定です。ネットワークでの有効化は起動時のネットワーク識別子と該当profileの状態で確認します。

次へ: [ノードを動かす](run-node.md) / [設計状態](../STATUS.md)
