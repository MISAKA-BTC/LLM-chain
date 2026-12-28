# Codex④ 再開指示　QF1の採掘資格・非報酬評価・復元

## Goal

LLMarket T13のMainnet通常経路で、RFC-0005 §12のQF1-09・10を中心に、モデルの採掘資格判定、非報酬評価、G14完全再実行、直接反証・Court、停止と履歴復元を実装し、各段階で同じモデル・元契約・原期限を参照できるようにする。QF1のREVIEW_HOLDを維持し、評価専用の処理から採掘報酬や新たな支出権が発生しないこと。既存実装を追跡し、不足分の修正、回帰コード、静的確認、引継ぎ、ローカルコミットまで完了する。

## 再開手順

1. [起動・移行](t13-mainnet-startup-handoff.md)の1191ab4899は統合済み。[初回配賦](t13-model-first-exec-handoff.md)は実装725fb8b757、引継ぎ7beeb0e28dまでf254363fceで統合済み。旧worktreeを保全する。/Users/wata/.codex/worktrees/llmarket-t13-integrated/LLMarket の codex/t13-integrated が7beeb0e28dを含むことを照合し、最新統合コミットから codex/t13-qf1-eligibility と専用worktree /Users/wata/.codex/worktrees/llmarket-t13-qf1-eligibility/LLMarket を作成する。既存なら差分と基点を確認して続行。①の作業ツリーやステージは触らない。
2. [PRINCIPLES](../PRINCIPLES.md)、[RFC-0005](../rfc/0005-qf1-qwen3-execution-profile.md)・[ADR-0005](../adr/0005-qwen3-execution-and-readout.md)と現行0004・0007・0008・0011・0012・0015・0017・0018・0020を照合。QF1-01〜10の入口と未接続箇所を表にし、実値待ち、独立監査待ち、実測待ちを分ける。仕様を追加しない。
3. [配布設定](../../consensus/core/src/config/params.rs)の旧解除コメントと[worker](../../misaka/palw/remote/src/tb1_exposure/qf1.rs)・[受付](../../consensus/core/src/palw_tb1/moe2_exec_close.rs)の保留判定を照合する。ローカル推論、非報酬評価、採掘意思、正式な登録済み入力、旧契約を分け、Preflight、登録、EXEC、Claim、報酬予約の適用条件を一致させる。技術互換と正規BFT YESを要する追加、停止中・未知kernel・評価専用Claimの扱いを確認。承認済みの別経路や既存債務を一律停止させない。追加採択後の通常運転にBFT常時接続を要求しない。
4. 非報酬評価の元資料取得から、producerを除くG14正規1席の完全再実行、一致時承認、不一致時の直接反証と[局所Court](../../consensus/core/src/palw_state_v2/qf1_terminal_court.rs)、資料欠落時の成功判定停止まで接続。対話経路に依存しない。評価から受賞・報酬予約・決済へ流入させない。受付時の資料、期限、未決責任を維持する。
5. 停止前後、同一DAA内の別の選択点、再起動、reorg、Pruned IBD、Archival再生で元の資格と未決状態に戻す。履歴不足を承認扱いしない。正負・境界・旧契約互換の回帰コードを用意する。

## 分担と納品

①はTB1・EXEC搬送・市場・全体統合、②はJob資源予約と通常worker、③はクライアント・外部RPC。④はQF1固有の判定、評価とCourtへの接続、復元に限定する。共有ファイルは担当関数をPLANS.mdに記録し、他担当側の変更点を引き継ぐ。

AGENTS.mdに従い子エージェントとGPT APIを併用する。公開可能な入力・合成例のみ、プレビューと送信ハッシュ、使用量、完了状態、採否を記録。PLANS.md と docs/maintenance/t13-qf1-eligibility-handoff.md に要件別の入口、保存先、復元後の観測点、回帰名、残件、[全46項目](../devnet/verification-46.md)を維持した検証手順を記載する。最新統合先との競合を静的に照合し、基点・終端・未コミット差分を①へ報告。統合は①が行う。

型検査、ビルド、試験実行、実DB操作、実署名・資金操作、公開値設定、REVIEW_HOLD解除、発効、配備、pushは行わない。未確定の資料・承認・発効値を補完しない。実動合格と公開判定は別担当とする。
