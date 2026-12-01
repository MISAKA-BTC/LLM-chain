# PALW の旧経路と移行条件

対象は testnet-12 Hotfix を含む f010b24a。RFC-0004、0008、0009、0011、0016、0020 を根拠に、生成と既受理契約の履行を区別する。

| 経路 | 分類 | 制御点・残す理由 | 削除・切替条件 |
| --- | --- | --- | --- |
| 有償 launch ドリルから別 claim を開き、旧 Gate C に署名し、旧 Court の reserve/prosecute を課す | 廃止 | paid bootstrap が旧設定を受付時に拒否。Python の送信ループ、Rust の署名 builder とコマンドを削除 | この差分で生成を終了 |
| 有償 launch ドリルで追加の旧モデル市場を seed する | 廃止 | preflight、seed builder、送信・証跡生成を削除。既存 v9 市場の読取りは tb1-ready-fixture の read-legacy-market で継続 | この差分で生成を終了 |
| v9 の既存証跡、受付済み Gate C 署名・bond lot、未決 Court、元期限 | 履歴互換 | tb1-ready-fixture の read-legacy-duty、paid_mature_checkpoint の設定照合、collect_paid_launch_evidence の旧台帳読取りを保全。palw_security_certification_fold_v1 と palw_cert_duty は旧契約の履行・責任精算に使用 | 旧仕事の新規流入停止、全責任の精算を共通の確定rootで確認し、再生・IBD対応を確保した後に実行担当を除去 |
| モデル廃止の有償確認 | 現行・fixture | legacy_retirement は既登録モデルのBFT廃止と実burnの照合に使う設定名。paid_model_retirement と再開時の二重実行防止を保全 | BMR1とモデルBFTの正規経路として継続 |
| 旧 Panel 定足数・部分検査と新 G14 一席 | 履歴互換／現行 | palw_model_panel_one_v1 の model_claim_route_v1 は元受付DAAを参照。旧契約の licencing と署名を維持。FOW1 の pin 済み PANEL policy と全量再実行は別経路 | 一席設定の確認に加え、対象モデルの実 FOW1 original、PANEL assignment、完全再実行、公開 Court と Final の対応が必要 |
| 旧 FreePrompt の post-Final receipt 抽選、旧 Gate C 新規流入 | 移行要検証 | palw_state_v2/objects.rs の FreePromptCommitted、palw_rfc0018_v1 の gate_c_governs、palw_receipt_v4 と producer 側に旧形式が残る。G14 一席設定だけで旧 Gate C の受付が閉じる実装ではない | 全旧入口で新規契約を閉じる将来の共通 cut と旧claimの drain、active profile の旧形式拒否試験、四ノード移行が必要。既受理claimの判定にtip時点の規則を適用しない |
| 対話・資料供給 | 共通部品 | RFC-0008 §3 の通常承認は追加対話不要。公開第三者による正規の供給要求と原期限・未解決caseは維持 | 個別の対話を削る際には義務・係争中の枝も照合 |

この差分は有償ドリルの生成経路を縮小する。旧実台帳の各claimの受付世代、実機での正規新規受付、四ノードでの再生・IBDの検証は別途必要。
