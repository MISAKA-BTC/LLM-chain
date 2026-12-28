# T13 元契約別の後続認証量と不足量

[④目標](t13-codex4-closure-goal.md)の統合79追記について、①の `460dfa9ac0` にある決済台帳の要件IDで照合した。共通基点は `8b22eee254`。①の実装 `0d85abaf0e` を含む `dd895ef3e3` と、④の `2337ba8b69` に続く本差分（Δ、末尾は[引継ぎ](t13-contract-closure-handoff.md)参照）が対象。これらは既存要件への横断追記であり、④の主担当分母への加算はない。

## 数量の取得

- 既存の状態読み取りは `consensus/core/src/palw_state_v2/moe3_award.rs`。標準G14と繰延GC2では、①が同一選択親の `moe3_deferred_award_status_checked` に実履歴を与え、`deferredAward.confirmationQuantity` を取得する。標準G14は後続Finalの深度のみ。繰延GC2は対象賞に対する選択済み探索が一巡し、保管された原本・資格を再確認できた範囲で計上する。
- 最小GC2では①の `ConsensusApi::palw_minimal_reward_source_watch_v1(tip, reference)` が元Finalと実行予約を照合し、`selected_confirmation_v1 → minimal_follow_on_watch` で現用証跡を再検査する。`MinimalSourceWatchV1::Shortfall(plan)` のとき `plan.confirmation_quantity()` と既存の `purchaseEstimate.confirmationQuantity` が同じ値を返す。既存の `wait_for_work()` は進行中Jobを加えた見込みにだけ使う。①の `Projection::snapshot` の後で取り込む未決Jobの数・重みは認証済み量に入らない。Readyでは元の見積と原資確認、AwaitingBasis・Scanningでは再読に進む。発行済みや失権済みの数量を新規購入要求に変換しない。
- `ConfirmationQuantity` は元閾値 `requiredDepth`、その上限までの適格な後続位置数 `certifiedDepth`、残り `missingDepth` を返す。GC2では `work.requiredLeHex`、`work.certifiedLeHex`、`work.missingLeHex` も同じ上限方式で返す。いずれも符号なし512ビットのリトルエンディアンで、標準G14のworkはnull。原Claimと同一の仕事、未確定Job、Heartbeat、ウォレット残高、候補だけの前進を認証量に加えない。同一anchorで別の正規Workは重みだけ加算し深度は一つ。各不足量は原閾値と対応する認証済み量の差になる。
- ①は同じClaim・予約・選択点の観測を使う。`needs_follow_on()` はどちらかの次元の不足を示す。発注数への直接変換、署名・新規予算・支出・成熟の許可には使えない。必要量がゼロでも原契約のCourt・安全位置・発行条件を別に確認する。履歴欠落、部分走査、未対応の旧契約、審理中、失権、既決済時のnullやエラーを「認証ゼロ」へ置換しない。再編・停止後の復帰・IBDでは同じDAAでも現用親を取り直す。永続形式の追加なし。

| 要件ID・根拠節・版 | 採択状態・対象網・受付境界 | 入力・権限・時計・上限 | 通常入口→消費先 | 保存・undo・再開 | 外部観測と拒否理由 | 回帰名と期待値 | 実装commit・判定・残件 |
|---|---|---|---|---|---|---|---|
| 0015/5/包含境界 | 標準G14・元後払い | 原Finalと受賞後の別Claim、経済深度 | deferred_economic_readiness→status | 選択履歴から再計算 | 祖先不明はnull、適格なしは0 | deferred_status_distinguishes_missing_history_from_zero_and_ready で欠落・0・1を区別 | Δ 実装確認 |
| 0015/11.1/受賞境界 | 元契約の継続 | 受賞時点と原契約 | gc2_maturity_pending→status | 原sourceと元版を再読 | G14にGC2重みを加えない | g14_depth_shortfall_never_creates_a_gc2_work_requirement で重みなし | Δ 実装確認 |
| 0015/11.2.1/有界探索 | 繰延GC2 | 元容量、正のWork、独立anchor | selected_search→moe3_follow_on_estimate | 探索末尾と原本を照合 | 部分走査・未認証を保留 | only_independent_anchors_and_sufficient_weight_defer_fresh_purchases で容量を超えない | Δ 実装確認 |
| 0015/最小検証/原本 | 最小GC2・発行前 | 原Final、Work、予約、選択親 | source_basis→selected_confirmation_v1→watch | 再探索で失効確認 | AwaitingBasisとScanningを区別 | monitor_cannot_expand_a_small_history_budget で上限固定 | ①0d85abaf0e 実装確認 |
| 0015/低活動/後続Job | 同じ元契約の選択状態 | 深度、Work、未決Job、元期限 | minimal_follow_on_watch→Shortfall→purchaseEstimate | 認証値の確定後に進行中を別集計 | 不足と購入見込みを分離 | projected_jobs_never_enter_selected_quantity_and_reorg_reopens_both_gaps で別枝の不足再表示 | ①0d85abaf0e＋Δ 接続待ち。①の統合版で最終Jobを含む資金計画との消費確認 |
| 0015/複数Final/仕事量 | GC2の原閾値 | 重み512bit、深度 | Projection::gap→confirmation_quantity | 取得ごとに再計算 | 片側だけの充足では不足 | gc2_follow_on_keeps_full_width_work_separate_from_anchor_depth で上位bitと差1を保持 | Δ 実装確認 |
| 0015/6/取消 | 元の責任と裁定 | 原Claim、選択済み失権 | worker_forfeiture→custody_view | 失権行と原資をundo | 新たな需要扱いをしない | worker_forfeiture_uses_one_exact_utxo_effect_and_reorg で原資復元 | ④2337ba8b69＋Δ 読取実装確認。①の会計検証別 |
| 0015/10/係争 | 元Court・発効時契約 | 原認証、係争とprofile fault | gc2_confirmation_receipt→数量 | 裁定後に選択枝を再読 | 取り消した認証を流用しない | gc2_maturity_keeps_source_locked_without_complete_selected_confirmation で拘束維持 | Δ 読取実装確認。②の復元と統合後に突合 |
| 0015/EXEC/暫定履歴 | GC2・同じ親 | 正の仕事、後続anchor | confirmation_frontier→署名原本再検査 | suffix再生 | EXEC数・Heartbeatで代用不可 | confirmation_counts_distinct_positive_anchors_and_later_work_only で後続限定 | 基点の認証と①0d85abaf0eの監視を維持 |

①の実装を採用し、別のConsensus API、別の仮想処理や報酬workerは追加していない。④では3件の回帰を新設、G14状態の既存1件を拡張した。確認は静的な構文と差分、①とのファイル単位の仮照合のみ。追加API送信なし。型検査・回帰実行・統合後の無人運転、失権と復帰の実測は別判定。次会期は全46項目を維持し、特にB08、B10、B11、C01〜C07、D11で同一Claim、署名原本、認証量、見込み、支払と再投資を別々に照合する。

## 統合80の再照合

①の適用要件は `5332e14bb7` の `t13-rfc-closure.md` と `t13-codex4-closure-goal.md`。①の監視 `0d85abaf0e`、通常発注への接続 `775ee2566a`、④の認証量 `0792ada3bd` と本追補が対象。上の統合79時点の所見を次のように更新する。横断追補であり主担当要件の再加算なし。

| 要件ID・根拠節・版 | 採択状態・対象網・受付境界 | 入力・権限・時計・上限 | 通常入口→消費先 | 保存・undo・再開 | 外部観測と拒否理由 | 回帰名と期待値 | 実装commit・判定・残件 |
|---|---|---|---|---|---|---|---|
| 0015/5/包含境界 | 標準G14・繰延GC2 | 元Claim、Work、予約、選択親、原期限 | moe3_deferred_award_status_checked→moe3_confirmation_context | 選択親から原行再読 | confirmationContextとconfirmationQuantityを同時に返す。親差はWouldBlock | confirmation_context_rejects_equal_daa_sibling_and_restores_original_limits_once で同高度別枝拒否と往復 | ④0792ada3bd＋本追補 実装確認 |
| 0015/6/取消・0015/10/係争 | 原受付版 | 選択済みの異議・反証・失権とprofile fault | qf1_confirmation_clear→gc2_confirmation_receipt→moe3_confirmation_context | 保留解除と再編のたび現状態で復帰判定 | 係争中・失権・既払時は追加購入の量を返さない | 同上の回帰で係争、敗訴、巻戻し、同親再読で元位置を1回計上 | ④本追補 読取実装確認。②の保存適用後の同一版検証は別 |
| 0015/低活動/見積り | 最小GC2・発行前 | 署名済み原予約、元の実行slot、Ticket、親、候補DAA、期限 | palw_minimal_reward_source_watch_v1→minimal_follow_on_watch→Projection::snapshot→Shortfall | 選択親、世代、署名済み原本を毎回再確認 | 選択済み認証量と未確定Jobの投影を分離 | minimal_context_requires_the_signed_slot_and_preserves_the_last_quote_daa で見積末尾を含み予約終端を除く | ①0d85abaf0e＋④0792ada3bdと本追補。①の保存済みGroupとの照合追加は接続待ち |
| 0015/低活動/後続Job | 独立原資、原権限・上限 | 同親で1回だけのJob訪問、選択UTXOと残枠 | take_follow_on_turn→follow_on_policy→funded_fast_job→job_resources::recheck→fund_resident | 再起動後に既署名と消費を再読 | 署名権限、重複支出、残枠不足は保留 | shortfall_turn_is_consumed_once_even_on_a_reorg_or_import_change と follow_on_capacity_never_borrows_an_earlier_payment_or_another_fee_limit | ①775ee2566a。個別発注は接続、最終Jobまでの一括資金計画は①実装残。④からの受渡しは接続待ち |

**①の結合箇所**　`kaspad/src/palw_tb1_holder/successor_exchange/resident_mining/award/watch.rs` の `inspect_reward_at` が `palw_tb1_read_schedule_state(tip, tip, ...)` で呼ぶ `inspect` の発行前分岐で、④の `state.moe3_confirmation_context(job.claim, tip)?` を同じ親から取得する。Someの場合に限り `context.matches_unissued(job, tip, daa)` を確認する。併せて①の通常の `moe3_funding_status` と候補時刻・世代再照合を維持する。監視結果がShortfallなら `plan.confirmation_quantity()`、元のcontext、tip、親root、epoch、generation、候補DAAを同じ判断に渡す。親・原本・世代が変わったら既存の `current_view` と `take_follow_on_turn` で保留して親から再読する。①の対象版で後者に保存されるのはtip・epoch・generation・daaの4値であり、現時点の注文優先化はそれだけを一度消費している。上記のcontext追加と数量に基づく終端までの原資・役務・保管枠の検査は①専有のため未接続。進行中Jobを認証済みへ繰り上げない。

**期限とTicket**　`originalDeadlineDaa` は元Originalの受付条件、`reservationExpiresAt` は発行前の排他的予約終端、`quoteDeadlineDaa` は見積りの最終DAA、`lastAwardDaa` は繰延契約の署名済み上限。既に成立した受賞の後続認証を元の新規受付期限で打ち切らない。GC2は `gc2.ticket` の原32バイト、完全なAttemptとprofile、executionAnchorとslotを原契約から取得する。旧標準G14の台帳にGC2原本はない。Work・予約・原ブロック・Attemptラベルを返し、元Ticketの実バイト再照合は元ブロックの `resolve_final_work` 経路に従う。旧ラベルからTicketや完全幅Attemptを生成しない。

④の変更3ファイルについて① `5332e14bb7`、② `cdb0176585` と基点 `8b22eee254` のテキスト仮照合で競合なし。構文読取りのみ。コミット先端同士の仮マージ結果は④統合引継ぎを参照。前回担当の合成例レビュー（[モデル台帳](t13-contract-closure-models.md)）の既受理義務・停止・選択復元という同一観点を再利用し、追加送信・再計上なし。

## ①の統合後の差分

① `be7f902590` の `resident_mining/award/watch.rs::inspect_reward_at` は `plan.projected_shortfall()` 由来のdepth・work_leとClaim、世代、DAAをDemandへ渡す。`fast_cycle/jobs/follow_on.rs::forecast` は署名済み範囲の費用対を見積もり、`report` は未成立の将来Jobの責任を除外する。① `a5c6436831` までに④ `ebb6583633` を取り込んだが、ここで `moe3_confirmation_context` と `matches_unissued` により元の承認条件を照合する接続は未確認。最終Jobまでの全費用・保管・役務・担保の成立は未確定。`terminalFundingProven=false` を維持する。
