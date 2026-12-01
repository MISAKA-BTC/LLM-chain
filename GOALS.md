# 開発目標

## testnet-12 BMR1修正

直前の同一実台帳から旧版・修正版で障害ブロックを比較し、正当な旧予約の解放と新予約の厳密な検証、資産保存を実証する。関連経路の回帰、restart・reorg・隔離IBD、複数ノードのcommitment一致を確認する。P4の合格と配備承認を別々に記録する。現在の許可範囲は隔離検証まで。残り3ノードの作業は手動更新手順の提供までとする。

P4合格後は修正をmainに反映し、承認対象の現在のVPSを更新する。実行中バイナリのdigest、同期、Court、Producerを実測する。GitHubでは **Hotfix Pre-release** として公開し、配備したバイナリとダウンロードしたassetのSHA256を照合する。残り3ノードの管理者に取得・検証・バックアップ・復元・切り戻し手順を提供する。

## 手動更新後の検証と公開段階

| 段階 | 合格条件 |
| --- | --- |
| Hotfix Pre-release（今回） | BMR1の実障害修正、実台帳比較、関連回帰と配備前検証、対象VPSの稼働確認、修正版を再取得した際のdigest一致 |
| Testnet Release Candidate（別Goal） | 手動更新後の4ノード同期。モデル認可、MinerのLLM計算、Claim受付・伝播、TB1、G14一席完全再実行、BMR1、Court、Final、Ticket当選、実PALWブロック生成、他ノード受理、一回限りのTicket消費、報酬決済を実ノードで追跡 |
| 正式Release | 現行ADR・RFCの全経路に対する正常系・異常系・状態遷移・資産会計の検証。モデルBFTの採用・停止・解除・廃止、市場のPOSITION・売買・配分、期限切れ、restart・reorg・IBDも対象とする。未実装・未接続・到達不能・不整合を修正し、BFT統一と不要な旧経路の削除後の最終commitで統合試験・回帰試験を再実施 |
| Mainnet Release | 外部監査、指摘の修正、最終検証の完了 |

## 既存のTestnet公開目標

PALW実装完成、Pruned Node対応、Testnet公開準備を進める。保存すべき台帳と実装・検証順序は [PLANS.md](PLANS.md) に従う。
