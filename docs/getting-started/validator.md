# 検証者参加 (Panel Verifier) と旧 BFT validator の扱い — LLMarket coin (LMC)

- **現行 G14 の検証方式**:
  - 新しい採用設計は固定の DNS-finality BFT validator を使用しません（[RFC-0015](../rfc/0015-dag-blocks-and-settlement.md)）。
  - 代わりに、担保（130,000 LMC 以上）を差し入れたノードから **claim ごとに抽選される Panel 検証者 (Panel seat)** が再実行・公開証拠検証を行い、`SecurityCertified` を承認します。
  - 暗号学的計算証明（ZK 等）は使用せず、確率的検出・公開証拠局所化・決定論的 Court・経済的抑止で検証します（[PRINCIPLES §8](../PRINCIPLES.md)）。
- **新規に検証へ参加する場合**:
  - 旧 DNS-finality validator ではなく、[PALW producer / Panel 参加ガイド](mining.md) と [testnet-12 参加詳細資料](../operations/mining/testnet12-join-mining.md) に従って Panel 検証席として参加してください。
- **モデル追加に関する BFT 方針**:
  - モデル追加と運用方針は [docs/STATUS.md](../STATUS.md) および [RFC-0007](../rfc/0007-bft-model-admission.md) / [RFC-0053](../rfc/0053-additional-model-burn-pause.md) を参照してください。
