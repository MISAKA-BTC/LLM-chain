# PALW producer / Panel として参加する — LLMarket coin (LMC)

[ビルド](build.md) と [ノード接続](run-node.md) を完了し、`isSynced = true` かつ DAA `22,649` fence スケジュール (`642f26da08a82b5d…`) の一致を確認したうえで参加します。

## 現行 G14 + ModelOne retention (DAA 22,649) 規則の要点
- **G14 Panel=1 (`palw_model_panel_one_v1`, DAA 18,640〜) & retention (`palw_model_panel_one_retention_v1`, DAA 22,649〜)**:
  - 全登録モデル経路で claim 単位の検証（Court・Gate C / `SecurityCertified`・claim ごとの抽選 Panel 検証者認証）が必須です。未認証 claim は決済・fork choice を進めません。
  - ローカル再実行や楽観的 `Final` のみでは報酬 credit は確定しません。
- **モデル階層・BFT モデル追加・稼働停止** ([PRINCIPLES §9](../PRINCIPLES.md), [RFC-0007](../rfc/0007-bft-model-admission.md), [RFC-0053](../rfc/0053-additional-model-burn-pause.md)):
  - genesis および年次フォーク指定モデルは係数 `1.0`。後から追加登録されたモデルは審査なしで `0.3` 固定です（モデル単位の品質審査・昇格・class 取消は不採用）。
  - 追加登録モデルのみ、誰でも LMC の burn で稼働停止でき、登録者のみ LMC の burn で解除できます。
- **担保 (Bond) と手数料入力**:
  - Producer 最低担保: **13,000 LMC**（同時保持する claim 数に応じた bond 予算が必要）
  - Panel 検証席 (Verifier seat) 最低担保: **130,000 LMC**（`Valid` 署名ごとのロック余力と手数料入力が必要）
  - 詳細なコマンド・担保計算は [testnet-12 参加詳細資料](../operations/mining/testnet12-join-mining.md) を参照してください。

## 関連仕様
- [モデル階層](../spec/palw/model-tiers.md) / [bond 予算](../spec/palw/bond-budgets.md) / [claim 認証](../spec/palw/claim-certification.md) / [モデル登録資料](../operations/models/README.md)
- 画像・動画生成とモデル改善は [当面無効](../governance/post-mainnet-scope.md) です。
