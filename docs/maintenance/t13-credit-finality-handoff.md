# T13 RFC-0011　契約別認証・確定位置・報酬成熟の引継ぎ

2026-12-28　Codex④　[担当範囲](t13-codex4-credit-goal.md)　[実装計画](../../PLANS.md)

- 専用 `codex/t13-credit-finality`。統合元 `724ecf45d6313a3126d2a76e850ae3d53701ed04` は `ff16bc15ad`、`4aba33e9cd` を含む。
- 実装 `b49d90725d8d9d877fb6475313e5f94561137d3d`、コード末尾 `f8d3398d80c53fbd40d7110cb0d3ba48f4b0f262`。基点比でRust 29ファイル、1,578行追加、235行削除。回帰21件を追加した。
- Rust構文を rustfmt の edition 2024・skip_children・標準出力で確認し、git diff --check と統合先 `37fcf7f0adf3236a1088e05cf909bd18d5d04fc0` との git merge-tree --write-tree を確認。実マージは①。検証結果は構文・差分・定義の照合に限る。
- 型検査、ビルド、回帰実行、DB・ノード、署名、資金操作、公開設定、発効、配備、push は未実施。Mainnet運転の合格判定は保留。①のQF1評価worker、提出、手数料予約、EXECと市場の運転は変更していない。

## 契約と状態遷移

[原則](../PRINCIPLES.md)、[RFC-0011 §1〜5・追補](../rfc/0011-gate-c-and-consensus-credit.md)、[ADR-0011](../adr/0011-independent-gate-c-certification.md)を適用。RFC-0004の元Ticket・Work、0008の選出、0009・0010の裁定と資料供給、0012・0017の責任、0013 §10の適用版CCU、0014の役務、0015の決済、0018の保存、0020の公開条件を分ける。受付時に署名した版と発効境界を使う。MWA1の提案値、隔離の短窓、検証用深度を公開値に流用しない。

| 受付契約 | 通常経路と保存 | 復元後の判定 |
|---|---|---|
| 旧Gate Cと旧公開G14 | `fold_terminal_court` → 旧 `commit_fow1_final_v1` または元の公開Final条件。旧W行の基準、`settled_attempt_finals()`、`recent_anchor_daas()` を旧契約の二時計・担保・役務用に維持 | 未発効時の旧条件を維持。旧Gate Cの初回閾値到達を再掲で追加しない。旧隔離G14SettledAnchorsのtickは従来の対象だけ |
| 標準G14の後払い契約 | 正規有償Originalと1席再実行 → `fow1_public_final_cut` → SuccessFinal。T・W・PUBLIC_FINAL・POST_FINAL_SUBJECTと同じ差分でG14ANCH5とG14ACLM5を保存。独立席を追加しない。非報酬QF1は支払認可を満たさず採掘creditなし | 序数が計上後の基準、序数行のDAAが新契約の時計履歴。別の可変総数を追加せず、`qf1_g14_final_position` が原位置を再読する。経済条件は後述の適格な後続行で判定。G14政策の公開有効化は保留 |
| GC2・P2 登録版1〜3 | 元登録・Original・G14を選択親から開き、`selected_publication_v1` → `gc2_certification::fold`。独立Gate Cの元定足数、署名対象、期限、Workと全幅attemptを固定。v3は初回受理block・DAAを保持 | `work_with_point` とWORK/ATTEMPT逆索引を照合。互換のG14位置は標準G14の成熟件数に使わない。元版の有界予約と責任を維持。対応しない旧契約に新規失権を遡及させない |
| 最小検証GC2 登録版4 | `private_tb1_close` → `verify_admission` → `bind` → `advance`。自然Ticket、元snapshot、Miner・G14・独立席の支配者除外、両署名、元CCU、交代後の有効な割当と応答窓を照合。暫定承認、実Final、供給開始を別保存 | `verified_minimal_approval` と `approval_from_route` が同じ署名対を再構成。供給開始から6時間、適時未決・供給義務・失敗なしを `court6h` が確認し `retain_closed` で初回のみ計上。実Final起点の確認は元Work自身の貨幣成熟を要求しない。旧P2への降格不可 |

## 選択枝、責任と観測

1. 標準G14の後続探索は `advance_search` と `select_deferred_anchors` が親の行を有界に読む。申立中も認証履歴を残す。期限内受理分は裁定まで保留し、棄却後は元時計で再判定する。同じ序数・DAAでも別枝のblockや別の元契約は流用しない。受賞と同じ位置、自己Claim、重複block、Heartbeat、他契約の認証を除き、`deferred_settlement_candidate` が親のsafe frontierと候補の後退を照合する。受賞や件数だけでDAGの重みや確定位置を変更しない。
2. GC2は `gc2_credit_heads_v1` の観測済み履歴と選択枝の経済権利を分ける。認証済みの別枝観測を消去しない。仮想処理は元bootstrapまでのSecurityParentを検査し、`check_selected_gc2_credit_coverage_v1` が選択済み証跡を照合する。後払いの `prepare_gc2_confirmation_v1` と `selected_work` は親に存在し候補でも有効な証跡だけを使う。新規発行前の `prepare_minimal_source_confirmation_v1` は親の実Finalを使う。後続EXEC anchorの状態に元受賞または実Finalが存在し、子headerの親commitment、元target、正の重みと異なるanchorの深度を満たす必要がある。
3. CourtのO・V・F行、分割資料、未回答・不一致、元期限を照合する。不正形式を有罪扱いしない。反証成立後は対象の新規利用を止める。元同意がある拘束報酬は `worker_forfeiture_fold::advance` がD分を一回だけ処分し、残額・LP・役務・消費済みTicketを保全する。Minerと各席の個別責任は別経路。独立した売買を事後取消しない。認証と計算反証が矛盾する対象契約では `gc2_fault_receipt` が選択枝に最初の原因を保持する。
4. `check_delta_before_replay_v2` → `restore::check_delta`、`check_winner_stock_snapshot` → `restore::validate_snapshot`、`court6h::validate_claim_snapshot`、`gc2_certification::validate_snapshot` で旧形式と新形式を区別する。親からの適用と子からの巻戻しで正逆行、時計、承認、Work所有者を検査する。旧T/Wのsubjectと全幅GC2の元情報を区別する。旧Ticket本文をFinalだけから合成しない。成熟時の元原資、支払・失権、残UTXOは `check_moe3_maturity_headers` と `check_moe3_maturity_utxos` で照合する。DB形式変更はない。
5. Moe3Awardの `deferredAward` で `g14FinalPosition`、`courtReady`、`safeFrontierCoversAward`、`eligibleLaterAnchorsUpToRequired`、`maturityCommitted`、`gc2Confirmation` を照合する。履歴参照不能は `selected-ancestry-unavailable` とnull、正当な不足は件数、破損はエラーで区別する。GC2同期RPCでは保存済み観測と確定表示を分離し、`profileFault` が未確認または真なら確定値を出さない。停止時も復元用の記録は照合する。旧保存済みEVMタグは復元時のみ照合し、新たな安全宣言を止める。

## 新規回帰の索引

以下は定義を確認した。featureごとのコンパイルと実行は①の一括検証に引き継ぐ。

- [`confirmation_threshold_does_not_hide_a_missing_or_cyclic_suffix`](../../consensus/core/src/palw_gc2/credit/history.rs)
- [`minimal_final_cannot_replay_or_restore_with_a_missing_or_other_public_subject`](../../consensus/core/src/palw_state_v2/court6h.rs)
- [`gc2_journal_rejects_relabelled_claim_and_snapshot_rejects_orphan_attempt`](../../consensus/core/src/palw_state_v2/gc2_certification.rs)
- [`legacy_publication_keeps_original_quorum_deadline_and_registration_version`](../../consensus/core/src/palw_state_v2/gc2_certification.rs)
- [`gc2_fault_rejects_a_different_verdict_for_the_same_claim_and_case`](../../consensus/core/src/palw_state_v2/gc2_fault_receipt.rs)
- [`retained_case_waits_for_verdict_after_notice_and_keeps_its_hard_end`](../../consensus/core/src/palw_state_v2/gc2_fault_receipt.rs)
- [`compact_approval_requires_both_replays_in_their_actual_response_windows`](../../consensus/core/src/palw_state_v2/minimal_review/tests.rs)
- [`compact_approval_requires_exact_signed_operators_ccu_and_current_assignments`](../../consensus/core/src/palw_state_v2/minimal_review/tests.rs)
- [`miner_claim_lookup_never_relaxes_original_facts_bound_or_accepts_trailing_data`](../../consensus/core/src/palw_state_v2/minimal_review/tests.rs)
- [`deferred_status_distinguishes_missing_history_from_zero_and_ready`](../../consensus/core/src/palw_state_v2/moe3_award/maturity_receipt.rs)
- [`restored_g14_maturity_rejects_award_and_release_as_confirmers`](../../consensus/core/src/palw_state_v2/moe3_award/maturity_receipt.rs)
- [`g14_clock_excludes_self_and_checks_ordinal_owner_after_reorg`](../../consensus/core/src/palw_state_v2/qf1_terminal_court.rs)
- [`g14_history_distinguishes_empty_ineligible_missing_and_corrupt`](../../consensus/core/src/palw_state_v2/qf1_terminal_court.rs)
- [`unreadable_court_rows_hold_only_their_claim_without_convicting_it`](../../consensus/core/src/palw_state_v2/qf1_terminal_court.rs)
- [`g14_anchor_replay_rejects_gaps_non_tip_undo_and_cross_claim_ownership`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/restore/tests.rs)
- [`g14_anchor_replay_requires_the_atomic_selected_final_in_both_directions`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/restore/tests.rs)
- [`g14_final_replay_restores_the_signed_notice_without_changing_other_deadlines`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/restore/tests.rs)
- [`g14_replay_keeps_pre_deferred_contract_and_distinguishes_tb1_recovery`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/restore/tests.rs)
- [`g14_restart_checks_retained_approval_work_attempt_and_lost_marker`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/restore/tests.rs)
- [`unreadable_or_impossible_split_counts_hold_awards_until_reconciled`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/split_cases.rs)
- [`gc2_sync_never_reports_a_faulted_or_unopened_prefix_as_safe`](../../consensus/src/consensus/mod.rs)

既存の `deferred_award_page_budget_and_post_court_recheck`、`gc2_selected_publication_reorg_keeps_observed_head_and_reverts_economic_receipt`、`gc2_selected_certificate_receipt_round_trips_and_undoes_exactly`、`worker_forfeiture_consumes_authenticated_source_once_after_current_court_and_replays` も拡張。既存の `public_opportunity_is_half_open_and_independent_of_cycle_start`、`time_alone_never_ends_obligations_or_grants_new_work_credit`、`candidate_only_frontier_progress_cannot_release_source`、`gc2_selected_descendants_release_the_actual_coinbase_and_undo_at_the_original_parent`、`restored_credit_suffix_preserves_ties_work_depth_and_uncredited_edges` と併せて実行する。

## ①の検証と未判定事項

[全46項目](../devnet/verification-46.md)を会期ごとにA01〜A13、B01〜B15、C01〜C07、D01〜D11すべて計画・試験・結果台帳に含める。今回は実装のみで会期なし。未実施分は統合候補を固定し、一括型検査・回帰後に同一バイナリで検証する。初回Final、自然受賞、成熟、UTXO、再投資、後続Job、公開再現を個別判定する。

| 項目 | 同一profile・選択点で必要な証跡 |
|---|---|
| B09 | 不稼働、期限直前・境界・直後、交代と旧署名の再掲、完全再実行の応答窓。自動承認なし |
| B10 | 公開要求、未回答、期限内受付後の遅延裁定、成立・棄却、依存取消。元Claim・役務別に資料、責任lot、返金、保留を追跡 |
| B11 | 契約別の除外と閾値、暫定時ゼロ、実供給開始と6時間境界、正の異なる後続anchor、未取得履歴、FaultReceiptと確定表示 |
| C01・C02 | 同じTicketの自然受賞一回、同一EXECの別slot、別EXEC、並行当選とDAG合流のWork/attempt対応 |
| C03・C04 | 原資outpoint、拘束、frontierの直前・一致・後退、後続認証、重複拒否、配分・手数料・未払・POSITION・支払UTXOを最小単位で突合 |
| C05 | 成熟後の再投資、無人後続Job、未成熟のまま独立原資で次のJobが進むことを別記録 |
| C06・C07 | 受付・Final・認証・事件・失権・成熟・決済の各前後で再編、再起動、Archivalと空DB Pruned IBD、複数GC後に4台のstate root、期限、カーソル、残高、未決・解放待ちを比較 |
| D08 | RFC-0017 §7の旧49/51と新40/60を元契約別に判定。新率は未発効。分割・複数立証者・端数・重複・巻戻し、D失権との分離を照合 |

①の統合後はQF1提出・料金予約とCourt受理の同一Claim接続を確認する。公開値や発効条件を新設していない。公開側の深度・資源上限・収束性、独立監査、実測性能と安全性の判定は未実施。履歴の保持量と復元時の検査負荷も実測する。

## GPT API利用記録

Agent Graphの review、GPT-6.3 Astra、high。公開可能な合成例で各担当がプレビューと送信ハッシュを照合。推論は出力の内数。全件完了。採否は手元の実装担当が判断し、回答の自動実行や独立監査への代用はしていない。

| 担当 | SHA256 | 入力 | 出力 | 推論 | 採用点 |
|---|---|---:|---:|---:|---|
| 主担当 | `6f66be109ed0dfb9ff4eff6609f3615767e844d81235e9b11813075f2cb9d2fc` | 189 | 1019 | 282 | 同件数の別枝と履歴欠損を再照合。旧時計には既存投影を使用 |
| 認証 | `962cfbf58c6c93bc932882b2b368d19cd3f87e99bb8482a17c85eae140a121d5` | 184 | 3995 | 344 | 原割当、支配者、役務と時計の照合 |
| 反証・失権 | `da47d0603f73ee15c5ef54a7c639f14d388014190af1576b197f6bbd9641ad00` | 186 | 4237 | 148 | 未決と期限、親・候補の再読、一回性と再編 |
| 復元 | `6f7ef9f69a5ce3eabe47f295e4445deb881120ed63def93a98e39a5f24fe3b61` | 179 | 3394 | 446 | 正逆孤児、重複、旧契約と破損の区別 |
| 合計 | 4件 | 738 | 12645 | 1220 | 使用量13,383トークン |
