# RFC-0014 通常EXEC供給・取引搬送の対応表

[統合85の仕様決定](t13-spec-decisions-85.md)により該当行を実装残に更新。既存の入口と回帰名は変更前の参照先を含む。

[全体の完了基準](t13-rfc-closure.md)に従い、①のうち[規範](../rfc/0014-exec-schedule-and-capacity.md)と[判断理由](../adr/0014-exec-capacity-and-consensus-clock.md)の通常EXEC供給・搬送部分を対象とする。T13新規Genesis。同一網で受付済みの契約と当初期限を保持する。T12からの移行は対象外。

基点 A は `codex/t13-integrated` の `8b22eee2546959ab57eea52c2268e6e17d299a8d`。B は統合79の `fdaa680ee8`。C は統合80の `0d85abaf0e`。統合89で下表の12件を静的に実装確認。型検査、回帰実行、実機、独立監査、公開発効は全件未判定。RFC全体の確定分母にするには末尾の関連領域の照合が必要。

## 通常経路

- 生成は [daemon](../../kaspad/src/daemon.rs) → [worker・produce](../../kaspad/src/palw_round_producer.rs) → [dispatch](../../kaspad/src/palw_round_producer/realtime.rs)・[時計](../../kaspad/src/palw_round_producer/realtime/clock.rs)・[取込](../../kaspad/src/palw_round_producer/import.rs) → [選択](../../mining/src/manager.rs)・[補充](../../mining/src/manager/exec_refill.rs) → [署名予約](../../kaspad/src/palw_round_producer/counters.rs) → 通常のブロック送信。
- 権限は [設定](../../consensus/core/src/config/params.rs) → [選択親の読取](../../consensus/src/pipeline/virtual_processor/processor/palw.rs) → [搬送契約](../../consensus/core/src/palw_state_v2/exec_carrier.rs)・[子予算](../../consensus/core/src/palw_state_v2/exec_carrier/tx_budget.rs)。[状態遷移](../../consensus/core/src/palw_state_v2.rs)で選択枝ごとに適用・撤回する。
- 観測は [RPC](../../rpc/service/src/service.rs) の `palw_round_lane_status_v1`、`palw_exec_tx_budget`、起動ログ、`TX09_EXEC_POLL`。ローカルで生成・送信した件数、選択枝の消費数、正規の受付・決済は別々に記録する。

| 要件ID・根拠節・版 | 採択状態・対象網・受付境界 | 入力・権限・時計・上限 | 通常入口→消費先 | 保存・undo・再開 | 外部観測と拒否理由 | 回帰名と期待値 | 実装commit・判定・残件 |
|---|---|---|---|---|---|---|---|
| 0014/1/通常の搬送条件 | 採択済、発効契約のみ | V2 fence、schedule、GC2・TX併用時はannexも必要 | daemon → worker → realtime_exec_active_at | 毎回候補DAAで再評価。旧契約の走査は発効前のみ | 起動ログ。対象契約不成立時は新規搬送しない | ordinary_exec_requires_the_started_lane_and_the_live_fence が起動と発効を共に要求 | A 実装確認 |
| 0014/2/一回発行と用途 | 12月12日採択のTX拡張、該当契約のみ | 元仕事・Final・profile・用途・子index、既存のSLICEと分離 | 状態遷移とmoe3_award → tx_budget::issue → active_permit | auxの予算と件数を差分に保存。check_delta・check_replayed_issuance・validate_stateで再検査 | 予算RPC。旧原本の遡及発行、別包装による再発行を拒否 | tx_budget_child_is_never_slice_and_duplicate_journal_is_rejected が用途転換・重複を拒否 | A 実装確認 |
| 0014/3/集合固定と公開順 | 共通carrierの発効契約 | 対象work集合、独立seed、公開先行、未来slot | exec_carrier::apply_one → verify_freeze_sets → planned_lane_permit | freeze、hold、公開の照合。撤回後は選択枝で再計算 | lane RPC。先行期間不足、親または割当違いは権利なし | publication_follows_freeze_and_preserves_lead_at_inclusion が順序と先行条件を要求 | A 実装確認 |
| 0014/3/選択親と署名先 | 通常anchorとannexの各適用契約 | 選択親、候補DAA、round、bond、slot | palw_round_view_for_candidate_v1 → palw_round_lane_at_v1 → matches_plan → produce | 同じ高さでも親交代時は旧計画を使わない。復元後も再読 | plan-mismatch、other-bond、slice-slot、already-used | transaction_spend_matches_the_planned_permit_at_its_anchor が元の署名先と計画を照合 | A 実装確認 |
| 0014/4/共通slotと保護枠 | 採択済の共通carrier | genesis起点のroundとRateClockのslotを対応付け、1000ms当たり最大1本 | Clock::lookup → permits_exec_candidate → apply_one | 選択枝のcursor以前を拒否。再起動で時計の一時値を復元しない | clock-held。保護枠・寿命超過・control不可を区別 | schedule_exclusions_skip_clock_io_and_lifetime_is_inclusive が保護と寿命境界を照合 | A 実装確認 |
| 0014/5/期限ごとの共通容量 | 採択済の新規契約 | 起動済みの役務容量ID、期限別の6軸、保護枠 | check_plan_calendar → bind_capacity、eligible_schedule_slots、TX予算stock → 候補作成 | 保存履歴から同じ契約で控除。枝・世代交代時は旧候補を破棄 | 予算RPCと候補の不足理由。未発行creditで既存義務を補填しない | schedule_charges_each_adopted_axis_once_across_all_rounds と下記の回帰 | C 実装確認。EXEC側に限定 |
| 0014/7/署名前の永続予約 | 採択済、TXとSLICEで共有 | global slotと署名roundの上限、同じ許可は1回 | check_scheduled_round → reserve_live → signed_round_commitment | 共有slotを先に保存。中断・再編でも署名履歴を戻さない | journal読取不能や書込不明は停止。署名を再試行しない | restart_checks_the_shared_slot_even_when_round_write_was_interrupted が片側保存後の再利用を拒否 | A 実装確認 |
| 0014/7/同期後の権限再照合 | 既存採択の親・permit照合。ローカル生成に適用 | 現用instance、取込epoch・安定状態、親、候補DAA、公開世代 | ImportEpoch::capture → selected_generation → ScheduleCheck::realtime → 予約前後・送信直前 | 取込途中・履歴不明は保留。完了後は同じ親でも旧候補を棄却。署名済み事実は保持 | view-unavailable、changed-generation、予約後はproduction-error | same_parent_import_discards_unsigned_work_and_never_reopens_a_writing_slot が同世代の取込を検出 | B 実装確認 |
| 0014/7/再開時の供給判断 | 同契約のローカル最適化 | 同一秒の最大5回、元の単調期限と署名上限 | ImportWatch::changed → Dispatch::import_changed → poll | 取込交代で時計、注文保留、旧走査位置を破棄。再起動時は署名履歴から開始 | candidate-lostで空候補を再評価。拒否・書込開始後に再開しない | import_wake_shares_the_deadline_read_budget_and_signed_high_water_mark が期限と読取上限を維持 | B 実装確認 |
| 0014/7/同一注文の抑制 | 既存の選択最適化。合意規則の変更なし | 送信成功した同一署名の指値のみ、最大2後続round。取消と別署名を分離 | get_realtime_exec_template → SplitOrders → Recent::filter_while → submit_rpc_block_if_current | 一時情報のみ。異なる枝・取込変更・再起動では保留を外す | deferred-unsigned。候補状態不明なら未確認の除外を使わない | repeated_parent_and_new_witness_have_independent_deadlines_and_release_on_reorg が別署名と再編を区別 | B 実装確認 |
| 0014/9/復旧経路の分離 | 12月12日採択の該当契約 | 親の認証済み経過時間、burst、cooldown | local_publish::recovery → tx_recovery_earliest → carrier検査 | 親の履歴から再計算。履歴不足は停止 | 復旧待ちはEXEC発行・成功に加えない | recovery_shares_one_burst_and_reopens_after_cooldown が共通上限と再開を確認 | A 実装確認 |
| 0014/発行と一回性/公開値 | T13採択・未発効 | 適格Final時の600枠、発行一回、復旧120秒・4回後180秒 | TxProfile::valid・matches_schedule → tx_policy → issue | profileと元契約を保持。既存契約に後付け発行しない | 予算RPC。未設定時は発行しない | tx_budget_v2_inventory_and_allocation_are_indexed_and_capacity_bounded が割当上限を確認 | 統合89・実装確認。[発行条件と通常起動](#exec-89)。公開発効・頻度の実測は別判定 |

## 統合79で修正した条件

従来は同じ親、同じ候補DAA、同じ公開世代のまま取込が完了したとき、前回の時計や未署名候補を使い続け得た。今回は安定フラグとanticone、進行中セッション、UTXO取込段階、epochを同じメタデータ読取で確認する。新しい回帰は表の2件と `incomplete_or_unknown_import_never_pins_a_permit`、`import_watch_invalidates_same_owner_and_replaced_owner_even_with_equal_epoch`。取込履歴不足や別インスタンスで以前の観測が有効にならないことを確認するための定義。実行は別工程。

## 統合80で修正した条件

- §§3・5の[委員確認](../../consensus/core/src/palw_unified_carrier_and_eligibility_v1/schedule/plan.rs)がT12の固定IDと容量を使っていた。通常・常駐・候補の履歴は `palw_schedule_tb1_capacity`、[保存履歴からのCLI再開](../../misaka/apps/cli/src/schedule_control/automatic.rs)は `SchedulePlan::read_retained` に渡す当該網のParamsを通じ、同じ署名済み役務容量のIDと残量を使う。複数ラウンドでもSCHEDULE枠を一度だけ6軸から控除し、認証のない委員就任は認めない。T12の従来IDと予約、制御枠、保存形式を維持。
- [役務側](../../consensus/core/src/palw_tb1/stage_capacity.rs)の `existing_duties_fit` と設定の `palw_shared_winner_mass_at` は期限をまたぐ予約を保護する。[選択枝](../../consensus/core/src/palw_state_v2/exec_carrier/history.rs)の `can_record_schedule_history`、[枠抽出](../../consensus/core/src/palw_state_v2/exec_carrier/control.rs)の `eligible_slots` を照合。既存予約と保護枠を新規EXECに貸さない。
- [候補キャッシュ](../../mining/src/cache.rs)は同親でも現用インスタンスと公開世代を照合し、交代した旧予約だけを退役させる。生成後も再照合する。署名前の構築競合と一時的な履歴・容量不足は当初期限内の既存の再試行1回に含める。
- [容量回帰](../../consensus/core/src/palw_unified_carrier_and_eligibility_v1/schedule/plan/retained_tests.rs)は表の1件と `schedule_authority_tracks_signed_policy_even_with_identical_resource_limits` を追加し、`native_and_retained_readers_agree_on_scan_cost_and_repeated_plans` を強化。キャッシュに `exec_releases_only_displaced_reservations_even_when_the_approximate_view_matches`、`exec_disarms_displaced_writer_but_busy_and_expired_turns_change_nothing`、[候補構築](../../mining/src/manager/template_pool.rs)に `only_unsigned_builder_contention_or_missing_snapshots_request_a_live_retry`、`exec_rejects_retired_owner_and_mid_build_generation_change_on_both_paths` を追加。計6件追加、1件強化、実行は別工程。

## 統合81で修正したEXEC中継

[0015 §§3–4・EXEC_TXの決済境界](../rfc/0015-dag-blocks-and-settlement.md)と0014 §§2・4・7の横断確認。基点 `5332e14bb7` に対する統合81差分で、上表の分母は維持する。

- [通常submit・親取得後の解放](../../protocol/flows/src/flow_context.rs)と[P2Pの直接受信・祖先群](../../protocol/flows/src/v7/blockrelay/flow.rs)で、検証後に同じ `palw_lane_relay_admits` を通す。従来は一括通知でEXECごとの中継判定を省いていた。[一括通知](../../protocol/flows/src/palw_round_relay.rs)は同一群の同一EXECを一度だけ調べ、[親と発効済みのlane head](../../protocol/flows/src/flowcontext/orphans.rs)を先に処理する。既存の送信元除外、Heartbeatの扱い、[PXE2の同一ブロック再送規則](../../protocol/flows/src/palw_exec_v2_relay.rs)を維持。
- PXR1は選択親、PXE2は署名対象のanchorでspanを求める。親・履歴の不足やヘッダー不一致時は通知を見送り、当該枠・証拠・SLICE上限を更新しない。実際のDAA 0は有効。後続の再提出時に再照合する。通知専用の自動再送処理は追加していない。
- 通知を見送っても保管・依存先取得・仮想状態の処理を続ける。中継の記憶はローカルで、枝の消費や決済を復元する根拠に使わない。annex発効時は[選択受理](../../mining/src/manager/selected_acceptance.rs)の `handle_gc2_arrival` で実際の受理履歴を照合。再編・再起動・IBD後の重複受付、一回消費、外部支出可能性は別途実証する。
- 回帰定義は `missing_or_mismatched_anchor_is_not_a_zero_span_observation`（不足・別ヘッダー・DAA 0・span切替）、`unblocked_exec_shares_direct_permits_and_preserves_unannounced_dependencies`（直受信との重複・証拠・独立枠）、`unblocked_inventory_visits_equal_work_parents_once_before_children`（同じBlue Workの親子と重複）、`exec_batch_inventory_orders_coinbase_heads_only_after_the_fence`（発効前後の依存順）。4件とも未実行。

## 対象外と横断確認

- §3.1のT12初回割当は旧契約の読取りを維持。未採択の公開codec・4席案、§6の追加負荷連動式、§8のMWA1決済目標、12月26日隔離案での増枠や制御枠同載は発効対象外。100枠は旧比較値。T13新規契約は600枠で64秒中56枠、最長連続7秒。
- §6の既存Ticket選出とGC2自然当選の更新式は④の資格・仕事契約、§9以降のTB1・GC2・Courtの予約、Job審査、非同期搬送と期限内配置は①の役務・採掘、②の保管と照合する。この表だけでそれらの完了を判定しない。
- 次の隔離会期は[全46件](../devnet/verification-46.md)を維持。A08・B04・B08・C02・D04・D11では同じ親での取込前後、同じ高さの別枝、予約中断、再起動、同一署名・取消・別署名を比較する。署名予約、送信、選択枝の消費、正規取込み、約定、決済を分け、全時間帯の空き秒と保護slotを含む実測を残す。

同じ通知群でBASE親が重複しても依存順を維持する回帰 `repeated_base_parent_in_mixed_inventory_cannot_disable_dependency_ordering` も `be7f902590` に含む。64枠中の制御枠を維持し、EXECだけで連続120秒の毎秒生成が可能とは判定していない。

## 統合86　v7の発行時点と発効境界

`dd7303e270` の[版付き条件](../../consensus/core/src/palw_tx_profile/market_1.rs)は600枠の旧版から区別する。[発行](../../consensus/core/src/palw_state_v2/exec_carrier/tx_budget/origin.rs)は正規Finalと実供給による公開窓開始の双方が揃った遷移で一度。[消費・失効の復元](../../consensus/core/src/palw_state_v2/exec_carrier/tx_budget/disposition.rs)と同じ原期限を適用する。[④への引継ぎ](t13-codex4-listing-goal.md)の供給契約が未接続でv7の起動を保留しているため、発行条件の行は実装残を維持する。

<a id="exec-88"></a>
## 統合88　0014/発行と一回性/公開値

`8a4962a49b`。実装残を維持。[④の上場供給](t13-codex4-listing-goal.md#resume-88)を含む通常起動の統合が必要。v7を単独で有効化しない。

- 発行・再生で予算の期限と選択元の予定表を照合。予約・使用時の所有者と有効枠、取消後の再使用禁止、失効後の解除を区別する。`t13_budget_requires_original_schedule_and_cannot_be_reissued_at_maturity` と `tx_spend_journal_requires_live_owner_and_eligible_slot_through_last_daa` を追加。
- 全網で時計と1予定表の収録・保持容量を照合。凍結と公開の最短位置、保護枠、復元時の重複と公開記録を再検査。`market_freeze_and_publication_use_real_turns_across_the_mask_boundary` と `market_snapshot_keeps_unconsumed_slots_reserved_across_rounds` を追加。
- 署名前のv7 EXEC取引選択だけをBASE復旧待機から切り離した。BASEとHeartbeatは直近4位置まで同じ選択履歴で判定する。履歴不整合・加算不能は保留。EXEC生成workerで240秒超過を警告し次の対象読取で再照合する。`market_exec_selection_never_inherits_a_base_cooldown_or_bypasses_its_own_floor` と `stalled_clock_forces_one_fresh_lookup_without_granting_a_permit` などを追加。実行結果は未取得。

<a id="exec-89"></a>
## 統合89　発行と通常起動

統合88の発行・制御枠・取消・復旧条件に[上場供給](t13-listing-handoff.md)を接続した。5a0b9d7637、09c236eee2、d9d7b96ef1。check_t13_market_1_startup で事前条件と保管容量を検査し、公開の段階設定では check_opening で前段P2を扱い、validated_runtime_params では後続Minimalまで要求する。隔離の同時発効と区別する。市場開始とEXEC発行の適用位置は別に照合する。旧契約の再発行なし。1秒間隔の連続供給、実際の署名席、負荷下の受理と公開発効は未確認。
