# Codex④ 再開指示　QF1の採掘資格・非報酬評価・復元

## Goal

LLMarket T13のMainnet通常経路で、RFC-0005 §12のQF1-09・10を中心に、モデルの採掘資格判定、非報酬評価、G14完全再実行、直接反証・Court、停止と履歴復元を実装し、各段階で同じモデル・元契約・原期限を参照できるようにする。QF1のREVIEW_HOLDを維持し、評価専用の処理から採掘報酬や新たな支出権が発生しないこと。既存実装を追跡し、不足分の修正、回帰コード、静的確認、引継ぎ、ローカルコミットまで完了する。

## 再開地点（2026-12-28、統合68で照合）

- 作業場所は既存の `/Users/wata/.codex/worktrees/llmarket-t13-qf1-eligibility/LLMarket`、ブランチ `codex/t13-qf1-eligibility`、基点 `d195676808`。再開前に現在のHEAD・差分・未追跡ファイル・進行中の担当を確認する。作成し直したり、reset・clean・一括stageしたりせず、すでに完了した分は再利用する。
- ①の `codex/t13-integrated` には[起動・移行](t13-mainnet-startup-handoff.md)の `1191ab4899`、[モデル認可と初回配賦](t13-model-first-exec-handoff.md)の `7beeb0e28d`、[②のJob一括予約](t13-job-resources-handoff.md)の `4aba33e9cd` が入っている。単独と並列Jobの初回EXEC判定も `17bcd81784` で共通化した。④は最新統合先と読み取り比較し、評価専用入力が有償Jobの予約に入らず、正規の他モデルの予約を止めないことを確認する。共有部分に変更が要る場合は①に対象関数と必要条件を渡す。
- 照合時は④の資格判定、PANEL再実行、Court復元が未コミット。`exec_input/evaluation.rs` と `qf1_terminal_court/restore.rs`・配下の回帰コードも確認し、必要な新規ソースを納品に含める。作業用の `.qf1-restore-review/` は保全し、証跡の中身を無条件にコミットしない。

## 優先する接続と完了条件

1. 最優先は `exec_input/panel_duty.rs` から通常workerまでの戻り値の追跡。照合時の `evaluate_native_original` と `evaluate_published_original` の呼出しには承認メッセージへ変換する箇所がある。承認専用の呼出しを保護したまま、通常の評価経路で次の3分岐を処理する。各行に呼出し元、保存・再開箇所、正負の回帰名を残す。

   | 評価結果 | 通常経路での完了条件 |
   |---|---|
   | `ApprovalMessage` | 選出と原期限を再照合し、一致した元資料の承認だけを許す。評価に受賞権を与えない。 |
   | `DirectCase` | 正規資料に基づく直接反証を既存の提出・局所Court受付へ渡す。提出、選択受理、裁定を個別に記録し、同じ事案の重複処理を防ぐ。 |
   | `NeedsOpening` | 資料不足のまま承認・有罪・成功に進めない。元資料を取得後、同じ選出と原期限で再開する。期限切れは元契約に従う。 |

2. [PRINCIPLES](../PRINCIPLES.md)、[RFC-0005](../rfc/0005-qf1-qwen3-execution-profile.md)・[ADR-0005](../adr/0005-qwen3-execution-and-readout.md)と現行0004・0007・0008・0011・0012・0015・0017・0018・0020を照合。QF1-01〜10の入口と未接続箇所を表にし、実値待ち、独立監査待ち、実測待ちを分ける。仕様を追加しない。
3. [配布設定](../../consensus/core/src/config/params.rs)の旧解除コメントと[worker](../../misaka/palw/remote/src/tb1_exposure/qf1.rs)・[受付](../../consensus/core/src/palw_tb1/moe2_exec_close.rs)の保留判定を照合する。ローカル推論、非報酬評価、採掘意思、正式な登録済み入力、旧契約を分け、Preflight、登録、EXEC、Claim、報酬予約の適用条件を一致させる。技術互換と正規BFT YESを要する追加、停止中・未知kernel・評価専用Claimの扱いを確認。承認済みの別経路や既存債務を一律停止させない。追加採択後の通常運転にBFT常時接続を要求しない。
4. 非報酬評価の元資料取得から、producerを除くG14正規1席の完全再実行、一致時承認、不一致時の直接反証と[局所Court](../../consensus/core/src/palw_state_v2/qf1_terminal_court.rs)、資料欠落時の成功判定停止まで接続。対話経路に依存しない。評価から受賞・報酬予約・決済へ流入させない。受付時の資料、期限、未決責任を維持する。
5. 停止前後、同一DAA内の別の選択点、再起動、reorg、Pruned IBD、Archival再生で元の資格と未決状態に戻す。履歴不足を承認扱いしない。正負・境界・旧契約互換の回帰コードを用意する。

## 分担と納品

①はTB1・EXEC搬送・市場・全体統合、②のJob資源予約は統合済み、③はクライアント・外部RPC。④はQF1固有の判定、評価とCourtへの接続、復元を担当する。共有ファイルは担当関数をPLANS.mdに記録し、他担当側の変更点を引き継ぐ。

AGENTS.mdに従い子エージェントとGPT APIを併用する。公開可能な入力・合成例のみ、プレビューと送信ハッシュ、使用量、完了状態、採否を記録。PLANS.md と docs/maintenance/t13-qf1-eligibility-handoff.md に要件別の入口、保存先、復元後の観測点、回帰名、残件、[全46項目](../devnet/verification-46.md)を維持した検証手順を記載する。特にA04、B01、B04、B05、B08〜B11で評価と有償運転を区別する。最新統合先との競合を静的に照合し、基点・終端・未コミット差分を①へ報告。統合は①が行う。

型検査、ビルド、試験実行、実DB操作、実署名・資金操作、公開値設定、REVIEW_HOLD解除、発効、配備、pushは行わない。未確定の資料・承認・発効値を補完しない。実動合格と公開判定は別担当とする。
