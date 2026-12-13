# はじめに — LLMarket coin (LMC) testnet-12 参加ガイド

公開ノードを起動する場合は[配布物の検証と接続](run-node.md)から始めます。ソースからビルドする手順は開発用です。

対象commitのビルド・接続と、現行RFCで採択した参加条件を確認する入口です。公開ネットワークの適用版はノードの識別子と対象リリースから確認します。

1. [ビルドする](build.md) — 対象commitから `kaspad` (`--features evm`) と CLI をビルド
2. [ノードを動かす](run-node.md) — `testnet-12` へ接続し、params fingerprint / schedule ID と同期状態を確認
3. [PALW producer / Panel として参加する](mining.md) — G14 Panel=1 規則の下での bond・採掘・検証参加
4. [検証者 (Panel / 旧 BFT validator の位置づけ)](validator.md)
5. [テスト・ベンチマーク](testing.md)

- 設計状態と公開有効化の境界は [docs/STATUS.md](../STATUS.md) を参照してください。
- 画像・動画生成とモデル改善は [当面無効（mainnet 後へ延期）](../governance/post-mainnet-scope.md) です。
