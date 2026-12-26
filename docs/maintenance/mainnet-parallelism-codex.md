# Codex実装指示 — Mainnet前の独立処理の並列化

## Goal

LLMarketの標準ノードで、既存のCPU・メモリ・通信・DB負荷を増やさず、他の仕事の応答待ちで独立した仕事が停止する経路を解消する。実装、通常経路への接続、復元、差分試験、負荷測定まで担当する。[共通規則](../rfc/0001-principles-and-governance.md#bounded-parallelism)・[採択理由](../adr/0001-principles-and-authority.md)・[合格条件](../rfc/0020-devnet-release-and-migration.md#parallel-acceptance)に従う。

## 着手と実装順

1. 本指示を含む最新の統合コミットから専用worktreeと codex/mainnet-parallelism ブランチを作る。単独で進め、公開Testnet担当のDB、鍵、VPS、ビルド作業から隔離する。AGENTS.mdと現行仕様を読み、先行修正を確認する。各対象の通常入口、待機箇所、共有状態、原期限、再開条件、測定方法をPLANS.mdに記録する。変更前の同一入力による基準値を保存する。
2. kaspad/src/palw_tb1_holder.rs の再通知、publish_funded、material_tasks、exchange.tick の待機とロックを追う。資料送信を遅延させ、独立した役務の開始・完了時刻を測る。状態の取得、ロック外の処理、反映時の再検査を分け、同一役務の重複起動を防ぐ。
3. kaspad/src/palw_tb1_holder/ 配下の minimal_review_gateway.rs、minimal_miner_gateway.rs、gc2_panel_gateway.rs で遅い宛先を先頭に置き、健全な宛先への配送を確認する。既存の送信予算と記録を共有し、宛先別の有界な非同期送信、部分成功の記録、再開を実装する。Claim走査はカーソルと実際の再実行を追跡し、重い1件で別案件が期限を失う場合に処理を分離する。旧契約の経路と現行G14を区別する。
4. RFC-0020の残りの行を通常workerから監査し、実際に独立処理を止める待機を修正する。市場・資本配賦・後続Jobの既存実装を再利用する。共有資金、署名、発行枠、同一市場の確定処理は正規順を守る。処理数に比例する無制限のタスク生成や資料複製を避ける。
5. 候補を固定し、型検査、対象回帰、隔離4台の障害・負荷試験を集約する。並列度、応答順、切断、再起動、再編を変えて逐次参照と照合する。未達箇所は原因を修正し再測定する。公開配備は別作業とする。

## 納品

PLANS.mdから対象コミット、機材、再現コマンド、変更前後の測定表、各行の証跡と未達条件を参照できるようにする。性能測定と通常経路での実証が揃った項目だけを合格とする。
