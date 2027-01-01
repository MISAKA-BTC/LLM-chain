# 統合92　①への途中引継ぎ

[固定指示](t13-remaining-implementation-goal.md)・[元99行](t13-remaining-implementation-rows.md)・[再照合台帳](t13-implementation-finish92.md)・[API利用記録](t13-recovery-closure-api.md)。同一T13内の契約・資産・未決権利を保全する。T12の移行・目録作成なし。両方の専用枝は `codex/t13-implementation-finish92`。統合元・検証用checkoutには変更を加えていない。

## 開始点と重複の照合

LLMarketは `dd1427441dd0788c3fb00d29973b713e5c1bf9ff`。実装基点 `9c1b76eba0` はPrunedの原発効履歴 `d876f77fa4` を含む。原版の再実装は不要。旧枝 `codex/t13-recovery-closure` の `bb8fb7838b` から `5665d4a95e` までの確定分を含めた。Studioは `4ea180a9d676301da18e26f90c3127739116a5f1` から `1835a1b98bc7e4e8eefad1a0a124e2c03eaf0bf6`。クライアントの根拠はStudio側の `docs/ledger-observations.md` にある。

旧保存点 `49d32fa5c7` の変更29ファイルを `76a01a7ab5` の統合時に比較した。12ファイルは保存点、11ファイルは②先端と同じblob。残り6ファイルはgc2_bootstrap、palw_panel、palw_producer、successor_exchange、fast_cycle/jobsとdelivery/runtime/usage。6ファイルで保存点の追加・削除46行を元親と専用枝の差分と照合。行頭・行末の空白を除き同一方向で全行を確認した。引継ぎ票は署名記録照合後のクロージャ内で同じsign_leafを呼ぶ。Jobは所有者・報酬・手数料の3署名を維持し、archive_streamはディレクトリ件数と分けて送信量を記録する。未コミット分を取り込んでいない。

- `terminal.rs` の開始点は② `2b73c05fd4` と同一。後続のClosed::at_closeで使用済みCaseの支出と未使用の加入・取消・失効を分離し、退任口を含む過去支出の照合を残した。全役務終了を確定する呼出元と全額の実支出はR01・R02で継続する。
- `sites/archive.rs` の開始点は② `1f93b831a9` と同一。panel_archive → archive_attempt → archive_site、pin_upload、reserve_archiveで原登録と現存資料を確認する。再接続・予約・共有枠・転送中のファイル保護を維持した。元枝の認可差分と台帳は `837059201c`・`1fab309e4e` で統合した。

## 優先回帰と判定条件

| 親・版 | 通常経路と復元 | ①の対象と期待値 |
|---|---|---|
| R01・R02　`9a2ad60b5d`・`106bda9bec`・`26a1dae8a2` | restore/assignment/paymentsでAと退任Jの全消費、継続出力番号、支払順を復元。settlement/rotationで旧契約とR2の原登録・先行入力・時点を正逆に照合 | `assignment_utxo_debit_requires_matching_rooted_settlement`、`poster_rotation_changes_only_the_binding_at_the_previous_coin`。別Job、署名変更、前口違い、余分な印は不受理。全額終端は別判定 |
| S02　`e1b61e814b` | 元のFinal、承認、初回裁定、実原資、選択カーソルを再照合。損失、必要な探索行の削除、累計の差額を正逆で検査 | `worker_forfeiture_consumes_authenticated_source_once_after_current_court_and_replays`。Dだけ50を差し引き残り57を保持。子と改変差分が一致していても累計・LP・市場行の改変を拒否。元UTXOとMuHashは実動で照合 |
| S05　`09b414a2b7` | 保管対象のページと原資要求を分離。係争を探索時に除外し、AwardWorkV1と発行前に元期限で再読 | `post_final_receipt_opens_award_and_later_refutation_preserves_receipt`。元のFinalを維持。係争時は要求せず、撤回後に元の権利を再判定 |
| C04・S13　`bb17ccf2a3` | 隔離P2のIsolatedLedger::review_recordedで既存受領の照会だけを渡す。保存後も世代・予約を再読してから排他を解く | `tx07_isolated_receiver_is_guarded_and_shared_across_reopened_journals`、`tx07_active_fulfillment_rechecks_generation_after_receipt_flush`。履歴欠落・世代変化で保留、矛盾で停止。公開提供者の認証済み接続は未実装 |
| R68〜R78　`2b53e51105`・`7155dbe919`・`fc23297717` | 外部Jobの署名・送信前に実在する全meterを固定。新規見積と同一Close内のslot順を照合 | `missing_meter_does_not_burn_a_fresh_intent_or_block_exact_readback`、`expired_ordinary_debit_uses_one_authenticated_child_without_inferring_readiness`。原予約なしで新規署名不可。実拠点、実測、全経路の初回準備可能点は未確認 |

## 静的確認

LLMarket `bb17ccf2a3` までの変更Rust 218ファイルとPython 4ファイル、Studio `1835a1b` のRust 3ファイルとTS・TSX 9ファイルをそれぞれrustfmtの構文読取、Python AST、TypeScriptの構文解析で確認した。両枝の差分検査と最新統合先への仮マージは競合なし。新しい差分の再確認は次の保存点で行う。

[全46項目](t13-recovery-closure-drill.md)と[網間同値](../devnet/network-parity.md)を同一会期に引き継ぐ。今回の作業には型検査、ビルド、試験実行、DB操作、署名・支出、配備、push、公開発効を含めない。Pruned TCPの再試験、実機計測、独立監査と最終判定は①。QF1のREVIEW_HOLD、未承認Genesis、未採択の公開権限、MWA1の状態を維持する。

## 追加の実装と照合

LLMarket `25f7b7f4eb72d179bdbbbc3e59fa851d15ab623e`、Studio `1835a1b98bc7e4e8eefad1a0a124e2c03eaf0bf6` で構文を再確認。LLMarketはRust 237・Python 4、StudioはRust 3・TS/TSX 9ファイル。両方で開始版との差分検査を通過。①の `dd1427441d`・`4ea180a` と、LLMarketは②の `5665d4a95e` にも仮マージして競合なし。仮マージの各ツリーはそれぞれ専用枝のツリーと同一。全99行の元IDと参照先、親、全46試験IDを検査した。実装確認5、要修正91、検証のみ1、承認・外部入力待ち2。要修正には未照合と未接続を含む。

| 行と版 | 保存・撤回・保留 | ①の対象と期待値 |
|---|---|---|
| R03・R06〜R14・R18・R26　`660a3cbf3b` `3e80d2f172` | 原登録、G14・経済公開の署名済みlease、署名Start、専用UTXO、通常手数料と受理位置を選択順に照合。搬送元とは別に受理ブロックのヘッダと本体から手数料先を固定。署名検査とヒープ使用量を計上。発効表は空のまま | `signed_supply_counts_are_bounded_before_borsh_or_key_lookup`、`ordered_last_piece_precedes_sweep_and_only_the_original_branch_has_a_refund`。過大申告を復号前に拒否。同時刻の有効partだけを掃引前に受理し、元の世代、進捗期限、供給記録を復元 |
| R07〜R10・R18　`a1416e8903` `93f69298c0` | 同じ原資の既払prefixを照合し、増分の搬送、成立した裁定額と返還だけをDOCKET直前のPayoutへ記録。受理時と復元時に残りの全part、経済公開と終端の履歴領域・支払行を確保。保管履行の原本がない間は当人分を拘束 | `release_credits_only_new_parts_and_return_and_keeps_unverified_storage`、`service_credit_requires_the_original_prefix_and_preserves_the_occupation_burn`、`pending_upload_reserves_two_payloads_and_every_remaining_credit_until_release`。同じ宛先の連続加算、短い末尾、原資不足、重複、支払先変更を正逆で確認。支払待ちから親coinbaseの実出力と撤回まで別途追跡 |
| S06・S07　`9c1b76eba0` `615f559e63` | 元のFinalと繰延契約を照合し、現行のGC2条件で旧v5を昇格しない。候補の親が変われば発効位置とGenesisを再読。T13未承認時の旧網へのフォールバックを禁止 | `gc2_maturity_does_not_promote_legacy_v5_at_current_gc2_profile`、`t13_award_source_requires_the_genesis_bound_candidate_schedule`。外来Genesisは要求不可。承認後のみ直前、発効点、親撤回を照合 |
| R67　`25f7b7f4eb` | 同一の最大幅fixtureで局所契約、開示累計、予約、選択点とcold/warm復元を追跡 | `maximum_registered_court_profile_replays_paid_branches_and_public_disclosures`。取込中断、原本省略、全差分の撤回・再生、開示と原期限を照合。実機のPruned/Archival IBDは別判定 |
| R68〜R74・R77〜R78　`3e9a07d05d` `673b65d427` | 全拠点別meterを選択読取の前後で照合。元の支払とjournalから完了済みの応答だけ再照会。中断・失効を残量復帰に使わない | `only_the_sample_clock_can_advance_across_selected_job_read`、`delivery_review_reopens_only_the_exact_completed_packet_without_replenishing_dispatch`。保存済み同意と異なる資料・使用量を拒否。再照会に送信権を与えない |

認証済みの供給障害・保管履行、規範裁定の実消費、全不成功原資の精算、実支出の照合は別々に追う。供給の未確認を不履行に変えず、専用支払待ち行を発行済みUTXOに数えない。

## 分割裁定・元の認証・モデル照会

LLMarket `7a24b22a56bbe95e6c7c5430e5173518a2c392ce`、Studio `e7abdb3d59c3ec143e18cafbfe231a1a1f6847bc` までを再確認した。LLMarketはRust 245・Python 4、StudioはRust 9・TS/TSX 13ファイルの構文を確認。開始版からの差分検査、上記統合先への仮マージは競合なし。

- R03、R06〜R14、R26の `4e51ec805c` `26f6fdaeac` `23be41d923` で、有効な最終partが揃った順に選択枝のOriginal・EXECを再読して裁定する。ローカル検査の実費は同じ計算のelementsとtermsの和。先頭の予約Vは評価器の両軸上限の和を使い、単独の先頭と全Nextに再認証2件を確保する。Nextには総数がないため中間partも対象。完全開示を判定できない場合は裁定料を発生させず、資源・原本不足は再取得を要する。①は `single_lane_meter_counts_only_requested_elements_and_reduction_terms`、`completed_single_and_continued_cases_reserve_the_original_pair_again`、`measured_judgment_spends_only_verified_work_and_preserves_the_selected_part_recipient` を実行し、最大料金と実費、棄却・反証・未決の宛先、期限掃引より前の決定を照合する。
- `7a24b22a56` は分割反証を旧世代まで照合し、新しいC1の受付と再生をいずれも元の親で判定する。受理済みC1を遡及抹消しない。 `511d0e9216` は初回公開失敗を固定したまま、公開済みでもlock時の未決を区別する。①は `published_lock_closes_only_unresolved_claims_and_never_reclassifies_a_miss`、`dedicated_service_cannot_appear_again_as_general_refund_or_payment` で専用原資の重複・区分変更を拒否し、未決の保管先を保全することを確認する。個別回収と実支払、正規な供給障害の入力、成功時の解除条件は要修正を維持する。
- C01のLLMarket `b2c23b0e67` とStudio `e7abdb3` で同一親の採択情報を読み、元のJobと現classを分離した。 `admission_electorate_and_policy_do_not_supply_a_rule_update_epoch`、`selected_review_withdraws_a_conflicted_vote_and_requires_the_original_opening` と `model-classes.test.ts` で、競合時と別の候補への切替時に旧応答を採用しないことを確認する。モデル採択の票を規則更新の決議や発効EXECに転用しない。

## ①向けの確認対象

| 対象 | 実装・回帰の確認版 | 静的確認 |
|---|---|---|
| LLMarket | `2d519472699db7dfb356480845f9179faa7e27e9` | Rust 247、Python 4。①および②の旧枝との仮マージ結果は同一ツリー `f07b922c66206efc95de2819abdfe9430530d3e9` |
| MISAKA-Studio | `94cc513b2bba12ea2547fefc36d818e49528c502` | Rust 9、TS/TSX 13。①との仮マージ結果は同一ツリー `881e9be89998104521fa2e0ba7a91b4cf4fc7576` |

- R10の `2d51947269` は会計とcoinbaseの接点に対する回帰。 `selected_service_credits_merge_once_then_drain_and_restore_with_the_parent` で専用原資32から占有5、保管保留5、同じ受取先の搬送5・裁定5・返金12を照合。 `palw_queue_coinbase_prefix_is_consumed_once_and_carriage_delta_restore_it_exactly` は同じ受取先・金額22の待ち行を既存の先頭枠の後に置き、先行支払い後の該当出力、撤回と再生を照合する。2つのfixtureは実署名済みの1件の通過とは別に判定する。
- C01の `31e4c19fba` と `94cc513` は `paid_model_input_at` の選択結果、原提案・採択block又はGenesis work ID、descriptor、現kernelをSDK・CLI・Studioに渡す。 `selected_paid_input_distinguishes_genesis_proposal_and_unreadable_state` で取得不能と不適格を分ける。規則更新専用の決議IDや発効世代は未取得。
- 判定は[99行台帳](t13-implementation-finish92.md)に従う。構文と差分を確認し、型検査と実行は行っていない。実装完了の宣言と公開発効は保留。次の確認はR01・R02の全額精算、R07・R09・R13・R14の供給者別の認証と未払、C02・C04の通常クライアント。実行担当は同一版の回帰、全46項目と網間同値、同一T13の再編・restart・両IBDを照合する。

## 2026-12-29　T13新規Genesisの資料供給、Court、外部受領

①の開始点はLLMarket `dd1427441d` とStudio `4ea180a`。両方とも `codex/t13-implementation-finish92` に保存。Prunedの既収録修正は維持。T12からの移行やT12実値待ちは含めない。

| 対象 | 確認した実装版 | 構文確認と仮マージ |
|---|---|---|
| LLMarket | `e611a02079509be2761a64f4f55d3aa72ff701f7` | Rust 258、Python 4。①と旧② `5665d4a95e` の各仮マージは同一ツリー `da77a53e0a76678fad2c66b3684777e0e9e1d78d` |
| Studio | `0b43ee402699717597a4a733247080ad70e115b3` | Rust 12、TS/TSX 13。①との仮マージは同一ツリー `35fe7941536aae6f35427bc862bd114d8dcf1dd2` |

### 判定と①の対象回帰

- **R01・R22・R25**　`051d87c083` と `71c0973b7c`。復元時は同一要求の複数単位と同一支出の複数明細を許し、未払の初回応答にも一意な原本と受理位置を要求する。Caseの再生ではPanelの受理済み役務を一度だけ引き渡す。原期限内の供給、既払、P責任と完了原本を照合。①は `assigned_source_restore_checks_unpaid_first_units_before_any_debit`、`panel_role_is_taken_once_and_attached_to_the_exact_accepted_attempt`、`first_source_payment_and_unfilled_reservations_conserve_the_selected_union`、`a_decision_or_clock_cannot_replace_the_exact_attestor_release`、`missing_service_rights_never_release_case_capital_or_imply_inconclusive` を照合する。現r1のC受付料、記録・検査料は受取権を特定できずUnresolvedを維持。原本欠落はMissing、責任未決はPending。Pの個別解放処理は初回閉鎖writerからの起動と解放後の選択原本再取得が未接続。
- **R02・R21・R23**　`ce77d8598e` と `e611a02079`。閉鎖時の金額と実支出時の通算番号を分離。元の口・用途ごとの返還済み数量で消費を識別し、支払済み役務と同じ債権の再計上を拒否。①は `independent_full_slots_share_ordinals_but_keep_original_amounts_on_detach` でA・C・Jの全6順と撤回後の別順を、`selected_prefix_cannot_swap_partial_rows_or_detach_once_markers_after_closure` で既払行の差替え・追加・欠落を検査。計算は選択履歴からの再導出。新規契約の終了・支払固定枠への保存、入力と実UTXOの同時更新は未接続。認可原本のない追加burnと旧op12空receiptでの支出は許さない。
- **R20・R24**　`c518715aad`。本人Rの同一原本再掲、残予算、退任済み口の原資を検査。`prover_journal_uses_selected_order_and_rejects_equal_clock_substitutions`、`prover_inputs_cannot_spend_an_original_or_a_rotated_personal_coin`、`initial_prover_requires_parent_custody_covering_both_retention_floors` を照合。RFC-0010 §11を明示するOpen、追加目録と前役務・次交代番号を認証する署名の割当が必要。従来の署名で新規Jの課金・就任を許可しない。
- **R08〜R10・R18**　`1df7de315b`。保管費の正の持分ごとに支払差分の容量を予約。未確定持分は世代交代後も保全。`storage_credit_space_is_bounded_by_signed_recipients_and_canonical_part_fees`、`released_generations_still_reserve_each_unsettled_storage_credit` で切上げ、宛先数、旧世代2件、二重支払の拒否を照合。保管者別の履行・未履行を確定する認証原本と支払・返還は未接続。
- **C04・S13**　LLMarket `0705148ee6`、Studio `0b43ee4`。隔離P2専用。CLIの `palw delivery-receipt` に `--isolated-receiver DIR --source-output-index N` を追加し、Studioはローカル設定 `node.ledger_journals.delivery.isolated` を使用。SDKとCLI・Studioは受領照会の前後に選択親、保護点、importEpoch、virtualGeneration、原本を検査。Wallet/WASMの `observeIsolatedDeliveryReservation` は保護予約まで。受領書と私有パスをRPCに渡さず、照会で再送・履歴更新・停止解除を行わない。①は `guarded_input_checks_original_acceptance_without_opening_a_provider`、`same_tip_reimport_or_different_origin_withdraws_the_read`、`absence_requires_a_definitive_lookup_and_cannot_erase_a_receipt`、`reservation_reader_reopens_the_exact_output_and_never_forwards_the_receipt`、Studioの `receiver_result_requires_the_request_source_pair_and_saved_reference`、`browser_settings_cannot_choose_an_isolated_receiver_or_rebind_its_source` と `isolated receiver observation is scoped to one protected request and never becomes a portable receipt` を照合。公開提供者の認証済み照会と非隔離GuardedLedgerは未接続。

[99行台帳](t13-implementation-finish92.md)は14行を更新し、全46試験IDへの対応を再検査。[API利用記録](t13-recovery-closure-api.md)に4担当8件を一度ずつ集計した。実装確認5、要修正91（未照合を含む）、検証のみ1、承認・外部入力待ち2。型検査・実行・実マージは未実施。①は同じ候補で対象回帰、同一T13の再編・restart・Archival/Pruned IBDと全46項目・網間同値を検証する。

## 2026-12-29　①の優先表94に対する更新

①の `9a41d54c9f` にある `docs/maintenance/t13-implementation-priorities94.md` の15親課題を参照。元の99行を残し、25行の入口・根拠・回帰を更新した。R08の世代再割当と原本保持を静的な実装確認へ移した。R18の全契約を重ねた最大競合、R07の供給障害の原本、R09・R10の保管者別支払は別判定。実装確認6、要修正90（未照合を含む）、検証のみ1、承認・外部入力待ち2。T13新規Genesisを起点とし、T12の移行・実測待ちを含めない。既存のT12処理・データは保全する。

### ①が固定する候補の照合

| 専用枝の実装版 | 開始点からの構文確認 | ①との仮マージ |
|---|---|---|
| LLMarket `041a35589f63a6a28e2626f77b2bfa3037ad1523` | Rust 273、Python 4 | `9a41d54c9ff4ff094e196461bcb22355da509461` と競合なし。実装版との合成ツリー `1d805bdc29f042a265917b890f746a68bb41d311` には①側のPLANS、優先表94とPruned回帰の起動手順修正 `4abd28bba0` が加わる。旧② `5665d4a95e` との仮マージは専用枝と同一ツリー |
| Studio `bb8fa200bb096a13d6b405f95b0841c81e082527` | Rust 13、TS/TSX 13 | `4ea180a9d676301da18e26f90c3127739116a5f1` と競合なし、同一ツリー `1f16989ffd6636f294c8ba13439c9f87d28fa248` |

Rustはrustfmtの構文読取、PythonはAST、TypeScriptはcreateSourceFile。差分検査済み。型検査・ビルド・回帰実行・隔離会期は①担当。①の旧実行結果を上表の合格に転記しない。以下の回帰と同一T13の再編、再起動、Archival/Pruned IBD、46項目・網間同値を同じ固定候補で確認する。

### 追加した通常経路と回帰

- **R01・R02・R22**　`db04006784`。P決定を優先し、同じlive_case_capの残枠で有額の肯定票を持つ事件の責任を個別解放。選択親と現行のAssignment・Case・Result、元票、決定、満期と追及終端を照合。原本欠落はHistoryUnavailable、同一更新中の変更は次の親で再読。`p_terminal_case_requires_its_exact_result_scope_and_liability` で満期前、別枝、未決、二重解放、再適用を確認。Cの未割当役務、別回収と全口の一括閉鎖は残る。
- **R06〜R08・R11〜R13・R18**　`11a863a662`、`22364b5bea`、`041a35589f`。受付・正逆再生・復元は、変更のない区間を許し、掃引を飛ばした親を拒否する。料金の再読は選択親子のDOCKET原本、受理順、裁定と実際のPayout差分から再計算。旧世代の同時枠は翌更新から戻す。別Claimの流入は元の各区間と総枠に一度ずつ残す。`quiet_upload_parent_is_valid_only_through_the_last_timely_position`、`selected_change_preserves_quiet_blocks_and_requires_the_exact_forward_pair`、`native_upload_change_rechecks_actual_parts_and_rejects_extra_faults`、`an_older_part_cannot_follow_a_new_slot_generation_even_at_the_same_clock`、`reused_slot_restores_both_generations_and_only_the_successor_accrues_new_fees`、`released_foreign_starts_remain_on_every_overlapping_calendar_without_holding_slots`、`restored_upload_counts_its_own_and_foreign_released_starts_once` を確認。GC2CRT03の現行Publish・First・Nextには、個別の供給障害や保管者別の不履行を認証する記録がない。未応答から帰責を導出せず、発効表を空のまま維持。
- **R09・R10・R14・R26**　`4834e4ce48`、`58f07b5c0b`。署名済み按分と実績を分離し、未決保管分を原資別に留保。失敗時の履歴照合は最初の専用入金前の親から該当選択点までを連続再生する。旧残高の全額消化だけを既払とし、同時計の先行ブロックには連続履歴を要求。支払済みと予約済みを二重に返還しない。`storage_split_keeps_failed_rounding_separate_and_reserves_unproved_service`、`dedicated_storage_survives_failure_without_general_refund_or_new_service_charge`、`attributed_drain_only_counts_the_original_sources_before_same_key_reuse`、`failure_requires_exact_prior_drains_and_preserves_unproved_storage_at_source`、`failure_cannot_invent_a_supplier_publication_or_replace_the_original_lease` を確認。履歴照合APIは読取専用。認証済みの保管原本と全原資の一括実払への接続が残る。
- **C02・S04・R33ほか**　LLMarket `ea7f6c42b7`、`31e01817f8`、Studio `bb8fa20`。通常の登録照会 paid-pq-falcon-registration-v1 はWallet、SDK、CLI、Studioで旧世代と現行を区別。受理済みcallの署名・親・収録原本を再読。隔離V2は既存のprivate-integration-config内で具体的なHostから元登録・スポンサー同意・後継の実支払を読み直す。旧観測を消費し、最終化が残って支出だけ撤回された場合も更新する。`same_daa_reimport_does_not_preserve_old_registration_observations`、`retained_generation_cannot_replace_a_rotated_account_or_schedule`、`matching_key_alone_does_not_authenticate_another_account_or_generation`、`private_successor_endpoints_do_not_hide_duplicates_or_an_inconsistent_fee_total`、`refresh_drops_detached_spend_even_if_finalization_and_daa_survive`、Studioの `a_retained_key_is_not_a_current_binding_or_recovery_receipt` とwallet-observationのFalcon在庫・EVM受理回帰を確認。通常の公開RPCに独立復旧の搬送権限は追加していない。独立選択原本の供給、全writerの停止・復帰、EVMと後継支出の統合確認は継続。

[API利用記録](t13-recovery-closure-api.md)は4担当8件を重複なしで追加。公開署名・資金操作・配備・発効・push・実マージは未実施。

## 2026-12-29　優先94の固定91行と15項目を再集計

[専用枝の台帳](t13-implementation-finish92.md)で統合版 `9a41d54c9f` の親IDと全15組の構成・件数を照合。固定91行のうちR08・R75・C01は採択範囲を静的に確認。要修正88行には未照合の接続を含む。元の99行では実装確認8、要修正88、検証のみR66、外部待ちR19・R63。元要件リンク、全行の列、重複、全46試験IDを確認した。新規Genesisの同一T13内で旧権利・未決債務を保持し、T12のデータ・互換処理を変更しない。

### 静的確認した実装版

| 製品 | 実装HEAD | 開始点からの構文確認 | ①との仮マージ結果 |
|---|---|---|---|
| LLMarket | `b65231eefc7a8f9da38cb0740364522fcddeefd6` | Rust 289、Python 4 | `9a41d54c9ff4ff094e196461bcb22355da509461` と競合なし。ツリー `2aff980e4528d36fe9a9ea1482ff0e4c8e23f9f0`。②の `5665d4a95e` は既に包含 |
| Studio | `0778eb1d37d8c37e33a1ea3e874cf37cc644e2be` | Rust 14、TS/TSX 13 | `4ea180a9d676301da18e26f90c3127739116a5f1` と競合なし。ツリー `d7c97bf4b6eb2caa7ab23cfc1122624894838d27` |

rustfmt構文読取、Python AST、TypeScript createSourceFile、差分検査、merge-treeを実施。下の期待値は未実行。①は最終固定候補で型検査・ビルド、各回帰と通常会期全46項目、Pruned TCPと網間同値を確認する。実マージ・公開署名・支出・配備・push・公開発効なし。

### 追加した経路と①の回帰

- R01・R02・R22・R25の `fb114805fa` は退任前に成立した役務と当時のP決定・票・責任、C既払と残口を照合。 `retired_service_cannot_be_rebased_to_a_later_admission_or_another_branch` と `first_units_preserve_their_fee_floor_even_at_the_numeric_limit` で交代後の付替えや先頭費用の流用を拒否。未割当Cの完了原本と全口の閉鎖・全額支払を継続。
- R06群、S08〜S10、R67の `1660dadc06`、`3e9c9dfc93`、`1426a85767`、`92fec9d925`、`b65231eefc` は起動、提供点、取込前の3経路で有効なCourt原本を追う。元EXECとその親、Original、供給費の署名・釣銭、取引の元ブロックと受理群、受理blockの受取人を区別。C1は群と順序がともに末尾の位置。元の供給期間と進捗期限は同じmsに別のblockがあっても動かさない。 `retained_material_debit_binds_signed_gross_change_and_payer`、`retained_first_part_uses_exact_acceptance_group_source_ordinal_and_payee`、`court_crossing_cannot_skip_a_quiet_block_or_relabel_a_clock_plateau`、`selected_certificate_cannot_move_inside_the_accepting_transaction_stream` を確認。
- 最も早い専用入金まで全Claimを一度の逆順走査で照合。各親コミットメント、Falcon履歴、元Payoutの消化、同じ鍵への再入金、実coinbaseの順序を照合し、実行中のtipは保持。 `payment_rewind_keeps_tip_and_checks_each_intermediate_parent_commitment`、`payout_restore_uses_ordered_drain_not_later_credit_or_one_identical_output`、`retained_court_preserves_pending_parent_and_rechecks_same_block_cuts` を確認。①は欠落時の再取得と昇格保留、長い履歴でのRAMと処理時間も計測。個別供給障害と保管者別の履行・未履行は独立した成立原本が必要。保管分の確定支出と不成功全原資の同時精算は未完。
- R03・R04の `c5be025e1a`、`5f8668af4a`、`7f46a0f478` は登録の復号前先取り、同Claimの既承認分、再検査、EVM system操作と署名済traceの合算を接続。 `fixed_prefix_and_rechecks_share_all_three_axes_without_releasing_on_retry`、`stored_grant_rechecks_bound_every_vector_before_decode`、`selected_profile_binds_signed_budget_to_its_genesis_and_original_clock` で一軸超過・失敗後再利用・元網変更を拒否。旧F003の最大実行と失敗負荷、料金未設定方式、全経路の確認を継続。
- R05・R15〜R17・R65の `f9838e9a7d`、`ed77ec3796`、`964f242843` とStudio `066453f` は独立保全先の再照合、通知の元選択枝と既払履歴・外部拘束の継承を確認。 `recovery_reads_every_direct_parent_including_empty_drains_before_accepting_the_target`、`recovery_rejects_a_live_distribution_conflict_and_replaced_stop_marker`、`remote_signer_pin_is_separate_from_the_rpc_checkpoint_and_is_never_guessed` を確認。通常remote minerの原本とdigestはRPC設定から推定せず、非対応のmine-paid-seriesでは拒否。未承認表・未解消の原因で復帰しない。修正版実行、通知別原因解消、独立既払commitment・外部実支出、原子的切替が残る。
- R75の `68233a0759`、`af4a832bc7` とStudio `95679d2`、`176abb2`、`4f6ad3f` はGateway、rail、CLIに同一Jobの再見積と候補確認を接続。旧無版の観測に現在の料金・予約権を表示せず、現版の不完全な候補を拒否。 `series_read_discards_withdrawn_or_repriced_same_daa_candidate`、`unsigned_quote_binds_manifest_parent_and_fee_without_exporting_paths` で同DAAの別親、両方の観測からの欄削除、権限撤回を確認。R76の `a222f3d27d` は開設Aと直後の旧Jを再取得してPを確認。 `recovered_opening_requires_the_same_child_offer_and_completed_read` は途中失敗で破棄し、遅い準備点の照合は継続。
- C01の `ca15c92a76` とStudio `0778eb1` は登録時の署名済みprofileを維持し、後続Jobのモデル版・世代、元YES、初回市場位置と選択親を再読。Miner・Panelの登録と既受理Original、SDK、CLI、Studioの `current_intake_holds_a_missing_or_replaced_source_without_rewriting_accepted_work`、`old_job_survives_an_unavailable_new_meter_and_sibling_profiles_cannot_supply_it`、`ui/test/model-classes.test.ts` を確認。RFC-0007 §10〜15のMODEL_RULE_UPDATEは初期Mainnetの採択対象外。更新決議、規則世代、発効epochを既存のモデル承認から生成しない。

[合成API](t13-recovery-closure-api.md)は95〜97の16件を追加した。採否は各行に記録。独立監査、実動合格の根拠には用いない。

## 98　供給前のC1、精算時点と初回EXEC

LLMarket `c8c8bf4b53b9b3f473cd53c065ef403f7943239d`、Studio `0778eb1d37d8c37e33a1ea3e874cf37cc644e2be`。コミット済みの差分でRust 294＋14、Python 4、TS系13の構文と差分を確認。統合先 `9a41d54c9f` と `4ea180a` への仮マージは競合なし。木は順に `b94dfbafa3ae4eb2cdba74ce8068f6e8a515ed4a` と `d7c97bf4b6eb2caa7ab23cfc1122624894838d27`。固定91行中R08・R11・R75・R76・C01が静的実装確認、86行は要修正または照合継続。①の型検査と実動は未実施。

- R11・R14の `f7c63ca234` はG14承認の後、C1と初回供給の先後を両方扱う。経済用の公開には両方が必要。C1が先行しても未公開の申立時計を開始せず、未公開のまま期限を超えればCERTIFIED_UNSETTLEDを保持。①は `selected_c1_survives_absent_or_delayed_first_supply_without_opening_economic_notice`、`court_equal_milliseconds_preserve_g14_and_end_of_block_certificate_order` と同一msの再編、両IBDで供給開始原本と終端を照合。
- R14の `c8c8bf4b53` は `selected_failure_binds_the_terminal_sweep_and_original_filing_generation` で別事件・別世代・同時刻の兄弟枝・終端前の受領書を拒否。専用履行の既払と未決の原本に基づく照合であり、未拘束原資の証明や全残余の一括支払は残る。GC2CRT03公開表は変更していない。
- R76の `3a38015f5e`、`7e481fb52e` はモデル単位の開設・最初の準備・受理と理由を `palw budget --model` まで返す。①は `delayed_exec_requires_distinct_ordered_blocks_at_flat_daa`、`budget_display_keeps_unconfirmed_preparation_and_original_service_window_separate` と選択枝の交代を確認。準備済みなら追加0 DAA。窓・原本が不足すれば未確認。初回枠だけによる見送りは失格。M04・R27の `6fb93965ae` はEXEC使用原本と現行注文の観測入口まで。集計と実測の判定を分離する。
- [合成API](t13-recovery-closure-api.md)に4件追加。①は全46項目を同一会期で記録し、独立監査と外部承認は別判定。

## 99〜100　市場予約・暫定履歴・観測・共有資料

両製品の固定版はLLMarket `d2a25a2115bb14d54b9992cb081c21eb545ad4a4`、Studio `29bfd207520c59974b36d01b0f0949114b2295a6`。Rust 305＋14、Python 7、TS系15の構文と差分を確認。最新統合先 `fbccaf11f4`、`4ea180a` と仮マージに競合なし。木は `b0c305a02379bd08739bb9b410ccb9080cedcab2`、`0f9edafdafe21a5b78962b662f513d3a8991c097`。①の旧会期の結果は合算していない。固定91行のうち実装確認20、要修正・照合中71。共通15項目のうちR75・C01・M01・M04は全構成行の実装を静的に確認。

- S12・M01・C03は `2ac76d53c8`、`7e45374d9d`、Studio `f411a2a`、`29bfd20`。保護済み取引と後続makerの区別、同じ受理内の原注文・取消・約定と残高への反映を再照合。①は `selected_steps_reconcile_the_accepting_block_before_any_later_maker_trades`、Studioの `same-acceptance fills must remain visible on the selected order before a later maker fill`、撤回と履歴短縮を確認。未取得の内訳に決済権を与えない。
- M02・M03は `57dae08d5f`、`8f9dc07466`。元注文の順で予約を再計算し、物理書込の途中額も照合。複数注文の合算を許し、部分約定処理中の一時的な全額解放を永続行に認めない。差分は受理ブロックで一括保存し、GC2選択時はtip・UTXO・選択枝を同一更新に収録。①は `multi_book_replay_requires_every_cash_position_and_release_index_in_the_same_delta`、`native_last_round_partial_fifo_restart_and_boundary_reorg`、`selected_market_batch_cannot_relabel_a_same_score_sibling_on_write_or_reopen`、`moe3_tip_and_reservation_survive_reopen_and_rejected_batch`。同一スコアの兄弟枝、失敗直後・再開後、Pruned・Archivalで同じ元本と履歴を確認。Genesis前提の空履歴を許す。
- M04・R27は `6fb93965ae`、`4c221cf70b`、`d2a25a2115`。①は `test_t13_selected_market.py` と `test_t13_market_measurements.py` の後、同一ホスト・同一会期で `t13_selected_market.py` の固定plan、capture、reportを使用。共有読取部品の選択親・読取点の保存はT13からのみ指定。元の実受理、再送、各秒の予定、約定と残高のRPC完了時刻を区別。照合不能はHOLD。単一窓の観測は4台での冷温・最大同時負荷の合否を代替しない。
- R68〜R73・R77〜R78は `73fc5dbb7f`、`7ae18b6946`。①は `external_consent_needs_every_original_meter_and_unused_turn_at_the_original_deadline`、`observed_physical_rate_requires_both_alias_periods_and_a_complete_meter`、`reappearance_at_final_measurement_keeps_the_pending_fence_across_restart`。各端点と共有回線を同じ最終着手時刻で再照合。中断後に両計画が消失した場合や実体が再出現した場合は解放を保留する。R67・R74は同じJobの両IBDへの接続確認中。
- C04・S13は `988877a1e3`、Studio `092d98b`。照会前後の選択と記録先を固定。旧受領書や応答消失だけで再送しない。隔離P2受領側を作業中。公開権限を追加しない。

[合成API](t13-recovery-closure-api.md)に8件追加。全46項目・型検査・実走は①の担当。

## 101〜103　原資別の払出し照合、認可枠、外部履行、選出と送出

対象の本体は LLMarket `edc5fc9d631814656ef2d135ba503c5094ca66e5`、Studio `89d4a9c4cbe90297d6ab258b540c15c971cd44a1`。差分検査、Rust構文328＋15、Python AST 7、Studio TS/TSX 16、変更したP2用Cargo.toml 2件の構文を確認。①の `fbccaf11f4`、`4ea180a` に対する仮マージは競合なし。木は順に `b6df3108f7d0fd1a0fed8e75779233122d82e731`、`1fb38c5be69e60034b96fea81f3078a6790862ed`。旧② `5665d4a95e` も競合なし。

- R06・07・09・10・14の `e26b44a87b` は受取先を共用する全保持事件について、払出しを区切りに実coinbaseと元の専用拘束を逆順に照合する。①は `reverse_audit_separates_pending_from_paid_across_shared_reused_rows` と `reverse_audit_preserves_an_open_hold_and_rejects_duplicate_source`。同じ更新の再入金は後続分に残し、未確定の保管分と進行中の拘束を支払済みに含めない。原資重複・履歴不足で昇格しない。全原資の終端一括処理と保管履行の原本は継続。
- R03・04の `6837fe702c`、`caeed07069` は元のGenesisと搬送・受理側DAA、注文4種・P2のALL再検査を通常入力と合算する。①は `selected_profile_binds_signed_budget_to_its_genesis_and_original_clock`、`market_rechecks_are_separate_from_script_and_never_discounted`、`lock_rechecks_require_two_distinct_all_payers`。旧F003の共存不足・未承認表は拒否を保つ。
- C04・S13の `7ab15e7163`、`12c52a4309` は隔離有償P2の既存の署名済み拘束をUnixの専用構成でのみ照合。①は `startup_reopens_unknown_and_received_handoffs_without_issuing_even_once`、`a_verified_deep_reorg_stops_even_when_the_displaced_frontier_cannot_be_opened`。応答不明は照会のみ、確認済みの深い再編では停止を保持。公開提供者の許可は追加していない。
- R05・15〜17・65の `8d18d548cf`、`e474d595f0` は交代票・Wallet署名と送信前の保全確認、停止中の元所有者・独立配布元と現世代の再読。①は `a_partial_vote_rechecks_custody_after_history_and_never_defers_a_stop`、`staged_review_compares_all_four_roots_on_the_exact_owner_cut`。旧世代の再立証だけでは切替・解除しない。原因修正、独立既払原本、修正版への切替は残件。
- R28・29は `65ef53f321`、`edc5fc9d63`、Studio `e5622bb`、`89d4a9c`。①は `dispatch_observation_neither_reserves_nor_relabels_a_lost_reply`、`three_readers_of_one_seat_are_never_three_verifiers`、`local_dispatch_is_scoped_to_the_claim_and_its_two_read_cuts`。本人の送出予約、選択受理、G14一席を別々に確認。実監視者数・独立ノード・BFTの独立した観測を継続。S11 `371e270ba7` の `one_shared_probe_covers_current_and_later_jobs_once_and_keeps_the_original_cut` で再送時の共通実材と後続分を原期限で照合。窓外役務と終端原資は未完。

固定91行は実装確認23、要修正・照合中68。親15件中5件を静的に確認。[合成API](t13-recovery-closure-api.md)に4件を追加。実動結果・独立監査を含まない。

## 104〜105　決議定足数、選出外再実行、原本の供給と復元

本体の確認位置は LLMarket `c383a6664309a68aa62262b074678dd0be6b48b6`、Studio `90441d60e96def2e5367e9c54b369d92cc036472`。差分検査、Rust構文338＋15、Python AST 11、Studio TS/TSX 16。① `fbccaf11f4`、`4ea180a` に仮マージし競合なし。木は `29b14558ed7eead0d42325b063227f0f6ce4e3e8`、`a3ddff3e363a934c5e81aa63468df7fc569f4294`。旧②との仮マージも競合なし。

- R29・C01は `914d42ef48`、Studio `7fa1f5d`。元の決議とその時点の委員会、承認方向、署名順、投票のmarkerを選択状態から再読。現在の有効決議をRPCの `mad2-admission`、受理時と現在の決議をSDK・CLI・Studioでそれぞれ表示する。①は `assigned_votes_bind_optional_measurement_independently_of_case_id` と `quorum_count_belongs_to_its_retained_vote_and_frozen_roster`。別網や別世代の署名数を表示しない。
- R29は `078091d7d7`、`c383a66643`。選出外の観測者ごとに、同一の選択点で通常の `mining paid-hex64` に元のclose_block、slot、artifact、job、tokenizerと `operation={"stage":"observe_original","claim":"…","observation_id":"…"}` を渡す。観測IDは会期計画で識別する非ゼロのHash64。署名・手数料入力と出力packetの指定は不要。本人確認は別の監督記録を使う。生成文・promptを含まない標準出力を保全し、3端点の `paid-series-three-peer-v1`、計画、索引とともに [役割照合](../../scripts/ops/t13_claim_roles.py) の冒頭の形式で照合する。同じ端点でも再取込を跨ぐ記録は保留。監視なしは未観測、再実行不一致は個別に報告し、それだけで違反・承認を認定しない。①は `observation_has_no_payment_key_or_supplied_original`、`watcher_compares_all_roots_counts_and_the_unique_ticket_without_approval` と `test_t13_claim_roles.py`。管理主体の独立性は実機・外部証跡で判定する。
- R67・R74は `6561e01dee`、`37a82dae98`。[復元と転送の照合](../../scripts/ops/t13_court_delivery.py) の計画に沿い同一Jobの四Root、契約上限と実際の最遅収録、元期限、同じ転送枠の累計を突合する。発効前の保存点経由、本文のみの同期も区別。①は `maximum_registered_court_profile_replays_paid_branches_and_public_disclosures`、`test_t13_court_delivery.py`。Prunedの仮取込のみ、再送累計のリセット、旧分割によるGC2CRT03の代用は不可。S08・09 `651912dd3d` の履歴再開は旧Archivalの窓未設定と公開・明示済み窓を区別する。
- C02・R50の作業中の差分は `662d132801`、`44573711e9`、Studio `90441d6`、`ec8b45a2f4`、`b781acf35b`。隔離登録時の通常支払可能原資、世代、元の予約・期限とnonce、受理親・現親・先端の資格を区別。①は[行別台帳](t13-implementation-finish92.md)のR31・33・41〜62を参照。R32の独立保管、S03のEVM全順序は作業中。

[合成API](t13-recovery-closure-api.md)は担当別6件を追加。固定91行の静的確認26、要修正・照合中65、共通15件中7件を静的に確認。ビルド・型検査・全46項目と独立性の判断は①へ引き継ぐ。

## 106　選択履歴に結び直す決定、隔離復旧と外部残高

- R01系の `eb94ecd9f5` は決定・P担保解放ともに選択親、状態root、消費済み割当、CaseとResult、journal先端を照合する。全履歴を使う消費者で最初のBindResult、途中の搬送元と実行直前の原本を検査。①は `equal_state_roots_do_not_authorize_another_due_case_archive` と途中記録欠落、同ブロックの更新、再編後の再適用を確認する。入力不足による失権を認めない。役務ごとの受取資格と終了時の実支払、解放の先頭が保留された場合の進行は引き続き照合する。
- R31〜34、36〜62、64は隔離専用の範囲で[各行の実装](t13-implementation-finish92.md)を静的に確認。通常の鍵保管・登録は `fa27c954ed`、`6a8814a4c1`。暗号化された別保管から公開情報を照合し現世代に束縛。①は保管者の分離と実際の媒体の復帰を別に確認する。R35の発効前条件は未完。
- 隔離入口は `create_private_integration_core_with_isolated_owner`。①からの独立認証済み選択・署名・資格・決議・元資金・予約が前提。`6414beb597`、`ec8b45a2f4`、`b781acf35b`、`662d132801` の専用hostが旧枝も再読して同一親で料金・取消・失効・後継支出を検査する。R59は `54946aaf73`、`8d985e166c`。原本の支払署名欄を除いて事前見積を再構築し、実際の搬送額・Mass・元期限を更新前と再生時に照合。①は4台の `paid_owner_window_after_both_seven_seat_decisions` と `isolated_seven_seat_v2_collects_both_quorums_and_reverses_atomic_apply` 相当で満枠・釣銭・有償票・申請の撤回と再取込を確認。署名者や原資は未供給。公開搬送・後継登録権限を追加しない。
- S03の `f7e1c474a8`、`f32d72e8dc` は遅延したEVM原本、親と全残高、native支出を再照合。①は欠落時の保留と同一親での再開、flatからの再構成費、重複と額変更時の資金不変を確認。S04の `d1e9ed82cb` は通常Falcon交代後の復帰と旧鍵拒否、同一nonce一度だけの回帰を拡張。C02の登録原本と後継支出の接続は別判定。
- S01・S08〜10の `688283614c`、`a62a3f33de`、`7f8e603090` は再開時の全観測と旧選択を分離。原本不足時は選択の表示・役務作成を保留し、別枝分の再搬送は続ける。①は `only_reauthenticated_unchanged_confirmed_publications_can_retain_the_generation`、`restarted_parallel_finals_count_one_anchor_and_keep_branch_local_depth`、`certificate_response_requires_the_requested_original_and_verified_id` と通常RPCの再開前後を確認。

LLMarket `7f8e6030903aa1c1cbb2efa10c6de85c7dae5d57` でRust 361、Python 11、CLI manifestとlock、Studio `90441d60e96def2e5367e9c54b369d92cc036472` でRust 15、TS系16の構文と差分を確認。①の `fbccaf11f4e9` と `de406c0fd20c` へ仮マージ競合なし。treeは順に `c3e4ce655353`、`6ce0ff2ef971`。合成APIは4件追加。固定91行の静的確認60、要修正・照合中31、共通15件中8件を静的に確認。実行・公開判定は含まない。

## 107　供給の開始と選択原本の再確認

- LLMarket `ed43d7d52d`、Studio `4eaf77e77aaa` はG14供給と経済公開を区別。①は `a_selected_economic_publication_survives_the_cut_and_jump_to_lock` と `economic_receipt_crosses_publication_without_fabricating_a_payment_hold` で公開成功後に期限を越えても未公開扱いせず、未解決件数と返金を区別することを確認。
- `9d51588e09` と `a74e2a1e1f` は選択登録・配給元・時計から供給者と申立人・payerの同意対象を復元。SDKで読取接続と輸入世代、親、状態rootを再照合。①は `supplier_cannot_reannounce_or_infer_the_supply_position_from_c1`、`issuer_reopens_the_original_generation_and_entire_witness_before_a_retry`、`filing_preview_checks_both_sources_window_and_every_signed_digest` で元世代・原期限と次の分割位置を確認。通常の受付が専用原資と手数料の実UTXOと配置を再検査する。未発効profileと供給障害・保管履行の未確認分は保留。
- C02 `392093a875` の保存登録と秘密を含まない再読、R59 `8f29ce9d8a` の復旧復号範囲、S01・S08〜10 `e529090afa`、`6fcf7cf27d` の再編時の逆差分を確認。①は `reopen_holds_contradictory_utxo_steps_and_rejects_same_daa_value_changes`、`replay_keeps_capacity_missing_history_and_contradictory_overlays_distinct` とWalletの同一DAAでの別親切替を確認。
- R03・04 `f94da4c1c2`、`8206970385` は発生元・遅延処理・内部呼出の上限を合算し、旧形式との両立不能時に保留。①は `accepting_source_and_delayed_rechecks_share_the_template_and_replay_limit`、`legacy_checks_keep_the_original_gas_domain_until_activation_and_refuse_unbounded_coexistence` を確認。P2再検査分を別途追跡。
- R05・15〜17・65 `ec322199de`、`8d8dbb18a7`、`f95b86c36c`、`827f3591b4`、`0dce85b0b9`。①は `negotiated_notice_frames_reach_the_existing_replay_flow_only_as_complete_originals`、`staged_mount_delivers_one_complete_notice_even_when_the_prefix_crosses_frames`、`custody_commits_the_marker_before_encoding_and_compares_the_entire_original_in_chunks`、`recovery_replay_hashes_the_exact_notice_and_local_references_consumed` で交渉済み通知、分割保全、停止先行、原本一致を確認。新しい大容量P2Pの搬送形式を割り当てず、独立是正と全記録の照合前に復帰させない。

合成APIを8件追加し累計174件。主担当・registryの送信前に拒否された別案は未送信・未課金。固定91行の静的確認67、要修正・照合中24。共通15件中9件の静的確認。実行と独立監査は別判定。

## 108　通常クライアントの入金、停止、後続Job

- R06・R11の `9ae32193dc` と `456a56e59d` で `palw gc2-court` を追加。選択親・Claim・予約を固定し、`--spec` のoperationでpublish、first、nextを区別する。publishはleaseとeconomic、firstはstart・witness・deposit・ordinary・fee、nextは同じstartとwitnessに新しいordinary・feeだけ。lease、start、各 `--approval` は元Borsh、witnessは全証拠、各coinはpointとentry。供給者と申立人・payerは署名対象を確認し、actor順に元の同意を渡す。続きは選択済みの先頭と全partを再読する。CLIが独自の期限・分割番号を決める経路はない。
- 既定は読取のみ。入金は独立した `--payment` のgenesis、pinnedBlock、stateRoot、payloadId、ordinary、初回だけdeposit、feeを照合する。payloadIdは当該ペイロードのBLAKE2b-512によるローカル照合値。通常手数料用と先頭専用の鍵ファイルを区別し、支払人が異なる場合も専用の全額を出力0へ、通常手数料の残りだけを元の支払人へ返す。各取引の `--journal` は保存後も同じものを使用。署名・搬送それぞれの開始を先に記録し、未完時は当該原本を保全する。明示送信時の応答は収録判定と別。①は `initial_deposit_is_never_an_ordinary_input_after_restart`、`an_exact_payment_grant_cannot_follow_a_different_part_parent_or_coin`、`only_the_fee_coin_funds_a_two_owner_court_head_and_signed_replay`、既存の `gc2_sponsor_prices_actual_two_input_subset_and_rejects_insufficient_cap` で入替、同意の流用、保存後改変、通常の単独payerも確認。供給障害の裁定と保管者別の最終精算は未完。
- R35 `78db96e4f0` はKWE1保管、独立バックアップ・公開鍵との復元照合。既存の0600形式も維持。①は `raw_falcon_backup_and_encrypted_restore_check_public_identity_and_preserve_every_original` と `falcon_custody_is_offline_and_has_no_password_argument_or_submit_flag` を確認。R03・04 `854e56414a` と `7fe6989336` はP2の署名3件とEXEC再読、FastJobの両版3件を追加。①は `p2_reopens_share_one_trigger_limit_even_with_spare_block_capacity` と `each_fast_offer_preserves_its_signed_body_and_reserves_all_three_consents` で再生と上限を確認。
- S11 `8935f61add`、`cb5bbb71af`、`1087cede6f` で旧役務の実額、未使用転送時間、保存予約、64件を超える観測の再開を追加。①は `unsigned_capacity_precedes_the_marker_and_reopened_packets_need_no_second_intent`、`an_unread_route_retries_its_row_after_the_first_sixty_four_and_does_not_buy_a_job`、`growing_tip_and_same_clock_replacement_reopen_the_monitor_but_keep_regular_discovery` で未読時の保留と別枝の再判定を確認。
- `406d67a28b` とStudio `a64d9eb` は配分期の元境界・履歴とMDCの単位混在を検査。新規Genesisの等重み・連続7合意日の本体は①の統合先で適用する。当枝単独では旧期間。①は `selected_roll_uses_the_configured_span_and_keeps_a_skipped_boundary`、`a mixed MDC window cannot publish a POSITION balance or order quote`、旧配分の再生と新規の週次両窓を確認。

LLMarket `456a56e59d703e850c391fe51964e07813732720` でRust 395、Python 11、Studio `a64d9eb1cbf39446fb97ef9e168c290f288ff575` でRust 16、TS系17の構文・差分を確認。①の `f98cbb177ef5` と `de406c0fd20c` へ仮マージし競合なし。treeは順に `380fb8053f46`、`166a2037158f`。合成APIは8件追加、累計182件。固定91行の静的確認69、要修正・照合中22。共通15件中10件を静的確認。実動・署名・送信・発効は行っていない。

## 109　署名前の全工程予約と選択後の勘定

対象はLLMarket `140b717018c33a849aa8d8c8be7cdcdea4ec2c14`、Studio `d1a8d50be954618ef2f70a1bf192de90955d52c1`。統合枝 `b5090221e6` と `de406c0` への仮マージは競合なし。②旧枝は包含。各基点以降のRust 401・17、Python 11、TS系17を構文確認、差分検査済み。実行・型検査・公開操作は行っていない。

- `be31d953ce e7315f27f7` が全契約の既予約、別契約の同番号、署名幅と解放までの残量、G14後の経済公開を確認する。R18と `3de2ff2731` のS11を静的確認に移す。①は台帳の回帰に加え `prospective_first_matches_the_encoded_carrier_book_and_service_rows` で予約と実符号長を比較し、低活動時の旧役務・原資・次Jobを同じ選択世代で追う。見積にない将来収入は加えない。
- `afe1b1779b` とStudio `d1a8d50` は未決を先に、各32件までの事件・保管者明細を表示する。既払と仮定せず、原預託と費目合計を照合。①は `economic_receipt_crosses_publication_without_fabricating_a_payment_hold` と再編後の表示破棄を確認する。
- `5b8ba7249c 0d3359bb8e 96d46c1bd0 b2d08a27cc` はP解放の順送り、返金両脚の同一性、支払と巻戻し時の全口照合を補う。新規Join署名、全役務の支払原本、終了枠と全額実払の接続を引き続き照合する。
- `eadb2c9ea6 f3a25fc569` は停止印のある旧読出しに限り両原本を保存。改訂に伴う発行権限を追加しない。`140b717018` は単枠通知を最初の期限内に再試行する。①は旧所有者の再開不可と `parked_notice_never_takes_an_active_read_or_resets_its_first_arrival` で初回時計を確認する。
- 全99行の静的確認76、要修正20、外部2、検証のみ1。固定91行のうち71行、共通11項目を静的確認。①の同一会期46項目の合否は未判定。合成APIは[担当別記録](t13-recovery-closure-api.md)の累計188件まで。認可の提案2件は後続差分の入力で、実行証跡に含めない。

## 110〜113　原資、回収実績、通知搬送、認可量

静的確認版はLLMarket `6afd6b8ab4b17b62875dd662751f4d996cc65b6f`、Studio `390cbcfa174929fd5796d015f7cdff0c994548c1`。統合枝 `29b3278ca5`、`de406c0` への仮マージに競合なし。仮ツリーは `c5d5645ec3`、`31f9fafe58`。②旧枝は包含。差分検査と構文確認はRust 423・20、Python 11、TS系22。protobufは宣言と参照を静的に突合。生成・型検査・ビルド・試験実行なし。合成APIは[利用記録](t13-recovery-closure-api.md)の累計194件まで。

- **R07・09・10・13・14・26**　`12f98dc400 66c3645304` とStudio `96733a2 c58d77f`。署名済み失敗区分と支払原本を同一選択枝で開く。申立の旧預託、応答役務の手数料、未発行枠、回収の各lotを分ける。①は `retired_deposits_stay_separate_from_allowances_even_beyond_the_visible_prefix` と `entitlement_and_restored_payment_are_disjoint_even_for_omitted_lots` で32件を超す合計、欠落時の保留を確認。初期burn、保留、付与、最終burnの合計は実回収に、支払前・待機・既払・未確認の合計は付与額に一致する。再起動と両IBDで原役務と分割支払の金額・時計・受取先を照合。履行認定のない保管料は専用拘束を維持。
- **R06・09・10・14**　`d109e7e81d 6afd6b8ab4`。過去の通常手数料の原資を後発の登録に転用すると、既存の履歴が復元時に矛盾していた。候補と再生の予約検査で旧公開だけの記録も走査。専用原資がある先頭は2入力、ほかは記録可能な通常1入力に限りCourt原本を作る。供給者応答用とBond用の拘束を除外。通常取引の送金権限には変更なし。①は台帳の回帰と再編後の旧原本復元を確認。
- **R01・02・20〜25・30**　`9ba9b2af7f 44e93db4f9 bbdedab652` とStudio `390cbcf`。未払・既払を元op3目録へ結合。NetworkのCase source paymentと `misaka palw positive-source-payment` は既存operator RPCの読取のみ。①は `selected_source_identity_is_canonical_and_import_changes_remain_holds`、`source_holds_do_not_emit_payment_amounts_or_take_signing_parameters`、`ui/test/positive-source.test.ts` でimport・設定・世代の変更と60秒後の失効、未割当と既払を確認。既払先の出力が後で消費されても未払いに戻さない。全額終端の実払とJoinは引き続き照合。
- **R03・04**　`240bc830fc 7f7f6adba3 cd03cca5e5`。候補の署名、異議の再読、ROLE、PANEL、EXECの選択済みreleaseを合算。①は `public_phase_ready_and_short_freeze_use_actual_sender_counts`、`conflicting_releases_count_both_signatures_and_schedule_needs_its_selected_cut`、`published_certificate_reopens_every_release_without_repricing_the_inputs` で取引とブロックの双方の超過、別親、再検査分を確認。GC2 dealer再検査を継続。
- **R15**　`e6a7eb0467`。正規通知の有界分割を既存v8の任意機能に追加。相互対応と発効の照合後、旧枠の内側で各片を受け、同一原本・順序・全長・世代の再検査後に既存の通知処理へ渡す。旧peerの単枠を保つ。①はprotobuf再生成後に台帳の3回帰、切断・再接続、受信容量不足、保全元の再読で未完の片が中継も昇格もしないことを確認。未発効・未承認のまま。到達保証はない。

固定91行は静的確認72、要修正19。共通15項目中11項目を静的確認。元99行は実装確認77、要修正19、検証のみ1、外部2。①の同一会期の検証・実測と承認を兼ねない。

## 114〜117　資料保管の実期限、復旧時の実支払、週次MDCとTB1

固定基点からLLMarket `ffb2206eb6b1dbeba1f0b9e62f636cbfb3c65f2d`、Studio `ce3d53d40fe69a1c0fdd86dcd9ae19d46b5f121f`。①の確定版 `a24e450ac7` と `de406c0` を専用枝に取り込み、事前の仮マージtreeと実際の専用枝treeが一致した。①の検証用checkout、統合先の枝は変更していない。T13新規Genesis。T12移行なし。

- R06系の `5900461565`、`46aac27298`、`90ce7e6312`、Studio `36cf608`。応答料の原資と釣銭は同契約の申立専用原資と重複不可。公開済みの実窓より後の要求、後発の経済公開による先行要求の延長を拒否する。役割を特定できない同時計の共通搬送では、適用可能な最遅窓を上限とする。先後や帰責を推定しない。保管は保護・lease・保管の3期限の最大値を含む。履歴量を各予約交代で実照合し、他の未決義務を解決した上で全予約終了の次の親からarchive可。旧ACTIVEは保護下限。①は `original_response_room_reserves_the_exact_native_row_and_undo_before_admission`、`selected_windows_replay_from_actual_publications_and_rewind_on_detach`、`custody_and_archive_wait_for_each_inclusive_obligation_without_reopening_notice` とStudioの期限別表示を照合。境界直前・同値で解放しない。更新を撤回すると両期限と予約が戻る。供給障害と保管者ごとの履行・未履行を特定する原本がない分の支払は未完。
- R01系の `f4c902669a`、`7a2748455d`、`404fab5776`。旧r1の現席・交代済みのJoinを一意に対応付け、Cの継続では先行R2とN受領書の次の実出力を照合。未消費A返金でも実支出に対応するop12の欠落・拒否時は全体を戻す。①は `case_source_replay_binds_observed_fees_to_the_exact_pending_reservation` と `unconsumed_poster_refusal_aborts_only_the_actual_lock_debit` を含めて再生・撤回時に原資と支払ordinalが揃うことを確認。R14・21・30の `1d60c7f8dd` はRFC-0009 §15.5に従い、元profileでLからDAA精算開始までの進行上界と予約が裏付けられないGC2CRT03とAssignmentの併用を拒否。一般会計の返還債権をCourtから直接支出しない。旧op8の上限を新版の追加目録やC受付料の確定受取権に拡張していない。新規Open、全口閉鎖と実精算は未完。
- R03・04の `aad1c1655a`、`cad3564ede`。GC2の原PLANとDEAL、Ready、ROLEの元認可・再読・解放を同一取引とブロックに加算。組合せ下限が既定上限を超える場合は発効保留。①は `release_cannot_schedule_new_funded_dealers_without_qualification_capacity` と `role_source_and_selected_tip_are_independent_authorization_reads` を照合。公開の署名定足数・認可枠は不変。
- R05・17の `8cf0207165`、`ffb2206eb6`。旧・新の発行者、全原因、空区間を含む各親の払出原本を実exportまで確認し、審査の前後で設置済み仮想状態・証明集合・世代を再照合。起動時と同じ実UTXO・外部拘束・担保の検査を再使用。①は `installed_recovery_requires_the_exact_virtual_binding_even_at_the_same_tip`、`replacement_with_identical_contents_changes_physical_generation` と実表欠損を確認。同じtipでも読取中の世代変更は保留。独立の既払commitment、是正済みの全原因を再判定する検査器と切替権限がないため署名・支払停止を維持。
- TB1の `c42f2fb28e` は統合版で追加された実親の発効と候補のDAA・Blue検査を常駐workerまで接続。①は `selected_gc2_calendar_does_not_accept_a_tb1_candidate_clock` でGC2の照会引数がTB1と混在しないことも確認。M02・03・C03・R27の `1db3e47ba2`、Studio `ce3d53d` は週次MDCを確定親のTrial全項目に照合。①は `selected_orders_reserve_cancel_close_and_replay`、`rolling_orders_reserve_cancel_close_and_replay` とStudioの週次回帰で、予約が7日を過ぎても未払を保持し実発行を独立計上することを確認。月次混在や上限不整合の応答を破棄。
- 構文確認はLLMarket Rust 478・Python 36、Studio Rust 20・TS/TSX 22。両基点からの差分検査、①両HEADと②旧枝への仮マージは競合なし。固定91行のうち72行・親15件のうち11件を静的確認。合成API累計202件の採否と使用量は[台帳](t13-recovery-closure-api.md)を参照。型検査、ビルド、回帰実行、実動、46項目の合否は①が担当。独立監査と公開承認は別判定。

## 118〜123　認可量、復旧原本、保全停止のクライアント照合

LLMarket `35dab1163438ce1c5b5a092866f7c36a6f44b424`、Studio `4d46e080920c4ebae12b033703e52c4068c930c2`。①のLLMarket `ce5ad2d892` との競合は `successor_exchange/funding.rs` の一件。専用枝で `772e18a5b3` に解消。旧席の承認前はRPCが5原資を同一選択親で検査する。承認済みの搬送候補は新しい第4引数をNoneとし、元の承認・Assignmentを照合して親発効前に待機する。①は `all_five_must_be_selected_independent_unspent_and_not_awards` と `projected_recovery_cannot_fund_before_the_selected_parent_activates` で両方を確認。

- R03・04、M01〜04、S13・C04。 `5256c4a873 520d131ca8 e1a5e82d18 d5d7cdacb2` でTX09とモデル制御の追加ALL、注文原本の一回検査を接続。 `BodyOrders` は本文内で検証済みの位置と取引IDを照合。受付で落ちた注文を手数料や残高に含めない。候補側は `TemplateAdmission` を再充填ごとに作り直す。①は `tx09_lock_and_payment_charge_both_independent_all_rechecks_on_every_pass`、`unreserved_buy_does_not_spend_inputs_collect_fees_or_contribute_to_the_multiset`、`p_b3_the_template_asks_the_market_gate_the_mempool_asks`。
- R03・04、S01・07・11。 `486b8ac30c ebd5a81753 0c50f2e1bb be8c81550a c5636cb084` でTB1の当初の予約、引継ぎ、SCHEDULE登録・凍結、候補予備検査と閉鎖時の旧担当再検査を加算。 `279d3f2387 97f8f224d3 8323b8e0e7` でQF1、Finder40、Falconの元契約別の追加検査を含める。①は `scoped_fee_origin_is_one_system_operation_in_the_same_block`、`schedule_enrollment_and_freeze_use_different_quorums`、`warm_keys_share_one_prefix_before_history_and_failed_bindings_do_not_refund`、`material_pair_overflow_cannot_leave_a_partial_charge`、`falcon_replay_shares_one_allowance_across_groups_and_restarts_per_edge`。署名失敗・履歴不足と候補切替後の再開を区別する。
- R03・04、R01、C01。 `1b2c7da02a 50389718a1 5911183c4b` で資料提供者、登録、TIRの技術証拠・役務を処理。 `cc3049f9a2 092c3f6444 d6a6c71d36` は176のop8〜14と、元Open・交代・実UTXO入力の再読を合算。未使用Aの協調返還と、継続Rを要するもの、Caseありを区別する。後二者は現行検査で最小19回、137,161 Bとなり取引上限131,072 Bに収まらない。新認可表との併用発効を保留し、現行契約の権利を維持。①は `each_recovery_and_offer_counts_even_when_the_signers_are_the_same`、`control_and_atomic_grant_include_the_fold_and_selected_original_checks`、`assignment_release_preserves_owner_and_relay_checks_across_different_cuts`。分割組立、既存Caseの累積履歴や自動再読の網羅を継続。未割当価格は追加しない。
- R05・17・65、S08〜10。 `310a3f10e8 6fe906bf39 d3b3240fc6 99f126b368 35dab11634` とStudio `e9bff30 4d46e08`。実exportが後続なら同点の独立した外部全件目録を必須とし、修正版からの継承、全直接親の再生、実世代を併用。同点の二重目録や異なる点を拒否。GC2同期RPCは返却前に保全状態を再取得。CLI、SDK、Wallet、WASM、Studioは保全停止・復旧審査と公開観測を区別する。Studioは直近の停止を画面切替後も同じ接続範囲に保持し、メモリ不足と不正データを区別する。①は `gc2_review_progress_cannot_turn_a_protected_origin_into_a_publication`、`comparison_preserves_anchor_conflicts_and_cannot_clear_a_fault`、`pinned_read_distinguishes_legacy_absence_from_hold_and_republication` とStudioの `gc2-observation.test.ts`、`ledger-session.test.ts`。同一先端でも保全・取込世代変更時は観測を棄却。独立既払commitment、原因別の修正版照合と解除権限は未完。承認表は空で新しい起点・発効・支出を許可しない。
- ①に引き継ぐ実動は全46項目を同一会期で判定。構文のみLLMarket Rust 506・Python 40、Studio Rust 20・TS/TSX 25、両基点からの差分検査が通過。①の上記LLMarketとStudio `de406c0`、②旧枝との仮マージは競合なし。91行中72行、15親中11親が静的確認済み。残19行の親はR01、R03、R05、R06。合成入力の[API記録](t13-recovery-closure-api.md)は累計210件。ビルド・型検査・回帰・実動・公開判定は行っていない。

## 124〜129　支払再生、Courtの見積と復旧時の原本確認

- 124　R01・02・21〜23・25・30。 `1705badc07 1c24114a86` はAの成功支払・失敗返金に使うPで、決定済みでも全票と抽選を読み、通常更新、支払の撤回再生、復元、予定索引、担保額を同じ条件で判定する。固定75席、票は一つずつ検査し、同一bondの複数席は席数だけ数え、負担は一度。①は `p_terminal_case_requires_its_exact_result_scope_and_liability` と `terminal_assigned_case_withdraws_exact_p_and_rolls_back_together` で欠落・重複票・決定後の票・余剰bytes・空抽選と抽選なし・差戻しを確認。元の署名認証とCase履歴を別途必須とする。旧Pの互換に限定し新規Claimの認証には使わない。
- 125　R03・04。 `8512c37b31` はSCHEDULE凍結後の初回自動検査で2回×4組×2と3組×3の最低25回、180,475 Bを確認し、単一操作上限を49,403 B超える組合せの新規発効を保留。①は `schedule_first_child_cannot_split_its_two_roster_reads_and_ready_quorum` で旧義務を維持しながら日程と復元に同じ制約が掛かることを確認。最大量・実機測定とは別。
- 126・129　R06系。 `cb315fbee0 c76faf0b46` は長さ別に専用原資、本人鍵、通貨、burn、額、予約の残り9軸、FirstとNextの長さを検査。複数の見積は代替案として扱い、受理済み実費を異なる申立で再利用しない。①は `lease_requires_a_matching_source_for_each_alternative_without_summing_them`、`every_offer_must_fit_the_issuer_limit_and_a_native_payer`、`foreign_first_is_projected_once_only_for_the_identical_accepted_carrier` で候補・選択・復元を比較。供給障害や保管者別の履行は引き続き認証原本を要する。
- 127　R05・17・65、S08〜10。 `a884cb48a8 4c7d84cfc7` は旧起点、修正起点、実exportと空の払出を含む全直接親子で実行記録とUTXOの元方式を再取得。発効後の欠落を未発効とせず、親state・連番・commitment不一致を拒否。①は `recovery_distinguishes_pre_activation_from_missing_execution_and_rechecks_every_edge`、`selected_and_virtual_commitments_cross_activation_without_retagging` を両IBDと再起動で照合。既払専用の独立commitment、修正版での原因別再判定、承認切替は保留。
- 128　R03・04。 `a3c0b80a3d` は断片15、通常110と内側63/64を実際の受理順で確認。完成片の内側を組立前に読み、同じ取引・ブロックの上限へ加算する。①は `ordered_prefix_prices_only_the_last_admitted_part_and_reopens_on_another_parent`、`completion_rejects_a_rehashed_short_signature_trailing_bytes_and_unknown_kind`、`last_piece_shares_transaction_and_block_limits_and_never_refunds_a_failed_attempt` とManifest再読を照合。
- 静的確認の基準はLLMarket `4c7d84cfc79eb28920074845a2ce343b4666034f`、Studio `4d46e080920c4ebae12b033703e52c4068c930c2`。LLMarketは `a884cb48a8` までのRust 511・Python 40と後続2件のRust差分、StudioはRust 20・TS/TSX 25の構文を確認した。①の `ce5ad2d892` と `de406c0`、②旧枝との仮マージは競合なし。要修正19行を維持。APIは128まで218件、129の報告は次の担当別集約に含める。型検査・実行・公開操作なし。

## 129続き〜137　会計の再生、認可枠、署名保全とクライアント

- 129・133　R06系。`98ca3a1e25 d4df44da53 1f3b7bf13a`。①は `lease_storage_accounts_for_first_continuation_terminal_and_all_payment_rows`、`full_last_parts_and_singletons_reserve_a_fresh_judgment` で1片・最終片も判決と全支払を保存可能と確認する。`response_handoff_reopens_the_prior_pair_fees_and_release_on_the_same_edge` と `restore_counts_only_this_protocols_two_assigned_inputs_and_rejects_lingering_owners` で2入力と釣銭、残額、元lot解除を往復・再構築し、別契約による旧入力の再利用を許す。`another_lease_or_funding_schedule_cannot_replace_a_failed_publication_on_replay`、`failure_dispositions_conserve_sources_and_incremental_forty_percent` で元契約・世代の取違えと元本・既burnの二重控除を拒否。保管者ごとの不履行を入力欠落から推定しない。一般planの外部原資をこれで支払えるとは扱わない。
- 130　R05・17。`22ec11149e` とStudio `bc9615f`。初回の `wallet initialize-writer` と通常の既存保全記録を開く処理を分けた。Studioは親環境を継承せず、保存した `paid_series.writer` のstate、inventory、sha256と起動引数・目録の実バイトを照合する。通常CLIはC1、登録、Original、PANEL、承認、Final、受賞、手数料を含む署名と既署名再送の直前に再確認。送信不明は観測を維持。①は `initial_setup_cannot_repair_an_empty_or_stopped_binding_by_recreation`、`a_signed_group_does_not_reuse_its_first_permission_after_a_stop`、`issuer_stop_preserves_unsigned_packet_and_only_allows_reconciliation_of_a_saved_one`、`issuer_stop_preserves_the_first_attempt_and_retry_without_blocking_observation`、Studio `paid_worker_preflight_checks_the_pin_without_creating_or_repairing_a_binding`、`miner-observation.test.ts` を照合。既存停止記録の再作成、未発効網への明示pinの格下げ、古い起動内容での再送を拒否。公開releaseは空のまま。全writerと独立復帰の最終確認は継続。
- 131・134　R03・04。`8f190a0988 ade3d8482d f1d5d07f5f a2cda6946d`。①は `opener_target_and_selected_group_must_agree_before_the_second_charge`、`native_proof_fragments_pay_only_their_own_signature_before_the_prepaid_fold` で通常断片と既計上の専用断片を区別し、`rotation_prices_outgoing_votes_separately_from_successor_consents` で旧票と新委員の同意を別計上する。`mandatory_reopen_precedes_optional_evm_and_supplied_tail_is_not_silently_trimmed` は必須再検査優先、任意EVMの先頭連続分だけ採用、明示全件の超過は拒否。`legacy_escrow_relay_keeps_both_scripts_and_the_exact_first_outpoint_on_replay` で既存TER1の正規2経路と全入力課金を維持。新規旧契約の発効なし。
- 132・135・136　R01系。`e9d4b1f91e c921577781 3578f14334`。①は `assignment_utxo_debit_requires_matching_rooted_settlement` で原資以前、支出と同時・以後、同DAA別枝の役務を拒否、`p_terminal_case_requires_its_exact_result_scope_and_liability` で未確定票もDAAとblue scoreの両方で照合。`source_debits_keep_other_case_services_and_never_restore_spent_catalog_capacity` で元料金表から全Case分の予約と初回配送の生涯上限を分ける。32のうち23が資料用なら、4支払済み、15履行済み、8保留で6追加支払後の下限は22。残りの給付を全額払っても9を保全。受取権の割当や返金を推定しない。
- 137　同経路の観測。`36618e3c8e` とStudio `36f69a3`。①は `recorded_transfer_is_not_an_unspent_test_or_capital_release`、`source_report_checks_the_selected_cursor_before_exposing_a_paid_unit`、`positive-source.test.ts` で原本3件の順序、同一取引の再登場、支払済み累計と現在の釣銭位置、保留理由の相違を照合する。r1の正単価から算出できる未配分費用の下限で矛盾を検出し、実額は元料金表で判定。未配分の件数を画面で確認し、支払可否と混同しない。
- ①のLLMarket `424df46536` とStudio `9f81758` を専用枝に取り込み。LLMarket `e6f8213c21` でRust 543・Python 40、Studio `138871c` でRust 22・TS/TSX 28を構文確認し、①と②旧枝への仮マージ競合なし。以降の `36618e3c8ec5aa2fca58f4deaa927a445314ae73` と `36f69a3a6f8797e60075a4aff9a228ac98e83cdc` は差分の構文・空白を確認。91行中72、共通15中11が静的確認、残りはR01・03・05・06群19行。実動未判定。

## 138〜145　T13新規Genesisの受付原本と支払履歴

2026-12-29。依頼時の LLMarket `c187a610ff` とStudio `bb8fa20` は各専用枝の祖先。再開時の実HEADは `ef26574c8c` と `c60a97a`。今回の実装先端は LLMarket `59568416a53d04a4ecd9e6cb602ec6e41b3bf5bf`、Studio `babc2763ea639b60f42cb55e5cc06af2fab55de2`。復元専用枝 `codex/t13-recovery-closure` の `9ac33ef82bd44b0e973b8cae3d63e73440ff42a0` は `1bc5e78a98` と同じ変更。①はfinish92側から取り込み、重ねて適用しない。T12移行、既存契約の再解釈、公開版の発効は行っていない。

### ①の対象回帰と期待値

- **R01系とR03・04のR2再生**　`a8464389af 85d5ca1513 155001ce63` に続き、作業開始前からあった4ファイルの先行役務照合差分を確認し、回帰を加えて `5e7eb6c8ee` に収録した。`registration_reopens_collected_predecessor_rows_only_in_their_own_history`、`native_fixed_row_scanner_matches_all_targets_and_optional_bound_package`、`case_relay_requires_original_open_and_registration_replay_budget` で、収集済みのPosterA・CaseCをR2登録直前の選択順から開き、別履歴・現口との混同を拒否する。対象の継続例で読取21〜23は不足、24は受理。全取引共通の最低値にはしない。
- **R01系の終端**　`ec661a32bd` の `retained_cursor_reopens_the_original_or_rotated_reservation_for_its_own_purpose`、`resumed_case_cannot_add_a_response_or_change_an_unfilled_request_after_closure`。交代前後の予約を元の用途から算定し、同額別枝、閉鎖後の応答追加、未応答要求の差替えを拒否。未割当Cの履行、後継Jの認可、全口支出・失権・資本解放と実UTXOの同時反映、再編時の一括撤回を残す。
- **R03・04**　`ba53353066 24837c447a 9574b54acb a287b76ed7`。①は `mad2_preflight_separates_members_quorums_and_ordered_vote_rows`、`opposing_ballots_share_one_ceiling_without_deduplicating_common_seats`、`mad2_evidence_and_input_use_the_same_byte_limit_on_replay` で単独票と厳密な3分の2超の成立、席の昇順、後継bondの独立性を照合。10席の賛成10・反対7と入力1は計18、反対8なら計19で拒否し使用量不変。全搬送元の固有署名・内部再検査の網羅性は未確定。
- **R05・17**　`dfedded2c5 74775568ea 254def7239 e01f9a38c7` の署名直前の再照合、`09fbd5b67d c8d4fbb931` の独立復旧。①は `corrected_notice_preserves_g14_and_cannot_downgrade_a_credit_to_expired`、`export_preserves_each_newly_credited_notice_independently`、`original_review_requires_every_retained_cause_and_both_operator_pins_and_never_releases`、`a_paid_pin_needs_an_independent_opening_for_both_issuers_record_and_export` を実行。訂正後に初めて得た加点を通知ごとに維持し、既払履歴の競合と置換を両端で拒否。全原因の解消、独立承認、全writerの切替は未完。単なる失効・再生一致で保護停止を解除しない。
- **R06系の資料と会計**　`c06c80cea2 82f27545fb c7b8d0a6e9 1d59fda76e 88ec856f83 ef26574c8c`、Studio `bf1057a c60a97a` の選択履歴・不足時の再取得・支払照会を維持。今回の `1bc5e78a98 a83f4dd0e2 8a6166c3b5` で起動と支払照会を共通化。①は `original_material_reopens_each_tree_and_only_the_committed_nested_position`、`selected_material_batch_requires_every_coordinate_and_one_original_deadline`、`selected_reference_fee_cannot_move_to_another_request_or_reply_at_the_same_clock`、`retained_marker_uses_the_original_hard_end_and_exact_accepted_encoding` を実行。4木と入れ子位置、網・原期限・要求本文、応答の原文と保存経路、主取引と参照料のブロックを突合。連続座標の全件形式と範囲形式はそれぞれの受付時のバイト列を使う。履歴不足を不履行へ変換しない。供給障害と妨げられた事件の特定、保管者別履行と支出、残余原資の返還・失効を残す。
- **Studio R08・10・14・26**　`1a4be98 babc276` の `open_first_prefix_counts_hidden_generations_once_and_requires_a_prior_release`、`failure_inventory_excludes_ordinary_fees_without_counting_them_as_booked_sources`。表示32件の外にある閉鎖件数の二重使用と同一ブロックの枠再利用を拒否する。通常手数料の入力が不成功時の未精算原資と重なれば表示を保留。件数は専用原資だけを数え、旧応答に未収録の項目を要求しない。

### 静的確認と残件

固定付表の99 ID、参照行と判定を再集計。今回の引継ぎに記載した回帰18件の宣言と担当5 RFCの台帳780 IDの一意性を確認。実装確認77、要修正19（親R01が9、R03が2、R05が2、R06が6）、検証のみR66、外部入力待ちR19・63。復元表に全20 RFC、試験欄の和集合とドリル表に全46 IDを確認。④基点 `1196ed0017` は専用枝と統合枝の祖先。417行の再実行や独立監査の完了を意味しない。

LLMarketは `dd1427441d` からRust 674・Python 40・TOML 7・lock 1・JSON 3、Studioは `4ea180a` からRust 22・TS/TSX 28を構文確認。両差分の空白検査とローカルの仮マージを確認。①のLLMarket `d943401646645c68e9d9d1c198971c4cc170b88f`、Studio `9f817582e2228ed8415882f5c4c09fd5d1729345`、復元専用枝とも競合なし。復元専用枝との仮マージで一度競合した隣接テストは、`59568416a5` で同一モジュール内の順番だけを変え再確認した。[API記録](t13-recovery-closure-api.md)の145は合成入力8件。型検査、ビルド、回帰の実行、全46項目の会期別実測、網間同値の実証は①の担当。公開署名・資金操作・配備・pushなし。

<a id="handoff146"></a>
## 146　T13の原資別支払、交代後の残高、認可枠と独立復旧

対象は新規Genesis、LLMarket `313bc90c7e2c6196d8fb38ea7ba87139c84e4d30`、Studio `a104de342d83f8db577a31977dc27c1b237045b3`。いずれも `codex/t13-implementation-finish92`。復元専用枝 `codex/t13-recovery-closure` の `5cd3b350a77a4c28038ddcad9549ad03a31c54aa` は `778df5ac7a` と同じ変更。①はfinish92側を使用し、二重適用しない。T12の移行なし。既存契約・未発効設定・QF1の保留を維持。

### Courtと供給の回帰

- **R01・02・20〜25・30**　`0f7a364703`。Aの通常支出とCの差分適用・撤回で元の予約、直前支出、継続出力を再照合。①は `frozen_poster_uses_original_coin_and_actual_continuation_after_partial_refund` と `case_source_replay_reopens_the_original_debit_before_its_successor` で、途中返金の後も元の出力と実残高を使い、前回支出の不一致を拒否することを確認。`History::payment` はA・C・退任者を含む全Jの配分を再構成し、既払各回の直前状態、取引、署名、実UTXO、各出力、残高ゼロ、今回候補を検査する。新Open、固定終了枠、担当権・確認原本を保存する通常の書込処理が残る。現r1のC受付料と検査料の帰属は保留。空のop12、期限到来、退任だけで全額払出、責任解放や新規burnを発生させない。
- **R07〜10・13・14・26**　`778df5ac7a d1bf954f5e`、Studio `a104de3`。単一Claimの照会に限り未決優先で32件までを元の事件順で採番。通常の選択履歴とcoinbaseを逆順に検査する間に各口の払出済み・待機を確定する。表示外を含む全額を両列で集計。配送料・裁定料・返金が対象で、保管留保・残拘束・占有料burnを入れない。新しい `gc2-court-service-sources-v3` は従来の権限と読取枠で、同一Genesis、選択親、先端、root、DAA、世代、取込状態を前後で照合。SDKは旧ノードが当該viewを明示的に未対応と返した場合にのみ旧集計へ戻る。
- ①は `visible_deposits_follow_request_order_even_when_the_hidden_source_was_paid_first` で1・31・32・33件と同一受取先、表示外先行を確認。`source_view_preserves_both_columns_and_the_legacy_reader_rejects_it`、`selected_source_breakdown_cannot_swap_equal_deposits_or_include_reserved_storage` で同額入替え、保管分の混入、部分応答を拒否する。`matching_material_totals_cannot_confirm_hidden_sources_providers_or_recoveries`、`equal_material_prefixes_do_not_confirm_hidden_duties_or_a_withdrawn_original` で3台の表示が同じでも非表示行があれば `sameVisibleRowsAndTotals` までに限定する。Studioの `economic_receipt_crosses_publication_without_fabricating_a_payment_hold` では原資の順序または列の合計が違えば支払表示を破棄し、保留を維持する。個別保管履行、障害と妨げられた事件の結び付け、残余返還・失効の同時処理は引き続き未完。原本未取得を不履行と扱わない。

### 認可と独立復旧の回帰

- **R03・04**　`d1a92061f0 a66bc2d43a 092ac1ecf2 313bc90c7e`。①は `both_permit_signatures_and_native_inputs_share_the_replayed_ceiling` でtag 46の二署名を加え、16入力と合わせて129942 bytesを許可、17入力との137161 bytesを拒否することを確認。`readiness_counts_one_signature_and_preserves_only_the_original_full_width_exception` と `readiness_refuses_duplicate_rows_overlong_lists_and_trailing_data_before_decode` は47・50・93で旧全幅例外を非分割のみに限定する。`derivation_requires_the_executor_key_and_one_fixed_signature` と `bootstrap_and_routing_objects_each_have_one_signer_regardless_of_evidence` は16・246〜249で各一署名。
- `reporter_commit_adds_one_bond_check_and_reveal_keeps_every_native_input` は53の登録に一署名、54の開示には固定saltと入力分を要求。`market_bond_frames_follow_the_typed_wire_even_before_the_immutable_fence`、`seed_and_pool_top_up_have_distinct_exact_unsigned_bodies` は26〜35・37で一署名、36・58は各固有の本文と入力分だけ。過長、切詰め、余剰、不正な選択肢を拒否する。原契約の受付拒否、モデル定義固定、旧発行者制限と発効点を変更しない。
- **R05・17**　`e57975f746 07b2b2fc59`。発行権の排他解放後も旧発行者の同一性を独立した記述子で保持。停止記録、発行者、Nodeの書込排他を再取得して審査し、途中失敗は取得分を解放。①は `withdrawn_issuer_remains_identifiable_without_retaining_its_publication_lock`、`a_complete_conflict_pair_cannot_replace_a_different_cause_or_the_independent_switch`、`staged_review_compares_all_four_roots_on_the_exact_owner_cut`、`recovery_conflict_cannot_substitute_a_newer_generation_or_another_rejected_original` で確定起点・確定先端・secure・exportの順序、旧発行者の差替え、競合の片側欠落、別世代と異なる原因を照合。独立承認を得て全書込元を切り替えるまで署名・支払停止を保持する。

### ④と①向けの認可対象の内訳

`palw_lifecycle_objects_v2.rs` の一覧と `palw_validate.rs` の振り分けによる157種のうち、`native_static → palw::price` に直接の計上処理があるのは60種。今回の増分は24種。176の内部op8〜14は別集計。未計上97種には受付禁止、未発効、延期と旧契約が含まれる。対応形式数から発効可否を判定しない。

| 受付担当 | 直接計上 | 未計上のtag |
|---|---:|---|
| bond_readiness | 9/9 | なし |
| kernel_material | 16/16 | なし |
| 直列の供給 | 4/4 | なし |
| execution | 3/5 | 12・87 |
| class_registration | 8/13 | 4・13・14・63・94 |
| model_market | 15/15 | なし |
| structural | 1/3 | 84・85は予約 |
| reporting | 2/3 | 51 |
| panel | 0/18 | 5・6・11・18・41・49・52・55・56・59・60・92・95・100〜103・120 |
| court | 2/57 | 7〜10・17・19〜23・38・42〜45・57・62・64〜67・69・83・88〜91・154〜163・165〜168・178・201〜204・230〜233・243〜245・250・255 |
| improvement | 0/14 | 70〜82・86は延期 |

①は `accepting_source_and_delayed_rechecks_share_the_template_and_replay_limit`、`merged_accounts_panel_and_evm_replay_the_same_physical_prefix`、`f003_suballocation_is_signed_sticky_and_capped_across_the_block` も確認する。header、native入力、market再検査、F003の事前引当、`reserve_member` と `reserve_delayed_auth` を同じブロックの同じ順序で積算する。次は受付可能性を12・87の旧条件、13の分割、発行者制限と元契約で切り分け、fast_cycle・minimal・common・role・dealer・mad2の選択状態の再検査に対応付ける。旧TB1PRE01の資格、VSS・Ready、MAD2QC01、TB1RDY02・VSP02は未解消。旧F003・GC2の有償資格・共同Ready・SCHEDULE・初回Assignment op12が既存上限を超える構成は停止を維持。`activation.rs` のRELEASESは空。

### 照合範囲

[99行](t13-implementation-finish92.md)の判定を維持。実装確認77、要修正19（R01系9・R03系2・R05系2・R06系6）、検証のみR66、外部入力待ちR19・R63。担当5 RFCの780 IDと[20件の復元経路](t13-recovery-closure-matrix.md)、試験欄と[46項目](t13-recovery-closure-drill.md)のIDを照合。[合成入力8件](t13-recovery-closure-api.md)は独立監査に含めない。

静的確認はLLMarketの `dd1427441d` 以降のRust 678・Python 40・TOML 7・lock 1・JSON 3、Studioの `4ea180a` 以降のRust 22・TS/TSX 28。ローカル統合先はLLMarket `d943401646645c68e9d9d1c198971c4cc170b88f`、Studio `9f817582e2228ed8415882f5c4c09fd5d1729345`。両方とも仮マージ時の競合なし。型検査・ビルド・上記回帰実行・実DB・Pruned TCP再試験・同一会期の46項目と網間同値の実測は①が担当する。公開署名・資金操作・配備・実マージ・pushは行っていない。

<a id="handoff147"></a>
## 147　公開期限の未決と原資、役務口の支出、復旧中断、認可量

新規T13 Genesis専用。実装はfinish92の `fd1b770f9b` までとStudio `ba834ef`。復元専用枝の `6328e0a24e` と `161f8b2a61` は順に `369561614c` と `9770a85aa2` に反映。復元専用枝を重ねた仮マージのツリーはfinish92と一致。T12移行・公開発効の変更なし。

### R06系・資料と初回公開の失敗

`369561614c`・`9770a85aa2`・`2d824a58ae`、Studio `5f3cecf`・`ba834ef`。経済公開が期限までに成立しなくても有効なG14の分割申立てが残り得る。docketのWindowsとliability::currentで初回超過ブロック末尾の資料要求と申立てを合算。原期限以内と最初の超過ブロックを含め、その後の同時計別ブロックを含めない。選択枝・元契約・世代・終了位置は既存の検査に従う。公開失敗と最終期限が同時のときはその場での応答を先に処理し、未決数と判定不能件数が一致し、後続費用がゼロであることを確認する。

CourtPaymentAuditV3の逆走査で後続の払出と返金を分離。最初の失敗時に、各入金の開始額、消却、配送片数、帰属額、残額、終了状態を認証済みの差分と開き直す。初回記録を照合できない原資は入金まで戻っても完了しない。現在の残高や払出だけで当時の支出を推定しない。既存の原資・受取人単位の作業領域を使い、別の保存形式は作らない。SDKのfailureSources.pendingAtCutは当時の未決件数。現在の未決資料数や未計上の原資数から独立させた。CLIは旧応答3台一致を完全照合とせず、Studioは欠落と明示的な不正値を区別する。

①は以下を実行する。

- `selected_miss_recounts_g14_filings_at_the_first_block_even_after_release_and_undo` と `published_lock_closes_only_unresolved_claims_and_never_reclassifies_a_miss`。後続の終了・枠再利用・撤回で当時の未決数を変えない。同時超過と別ブロックの最終期限を分ける。
- `publication_miss_during_g14_upload_carries_only_the_remaining_deposit`、`prior_during_upload_preserves_the_delivery_charge_without_refunding_the_balance`、`first_failure_reopens_each_deposit_before_later_refunds_and_drains`。開始30、消却10、配送5、残15を復元。後続の保管留保5・返金10を初回へ遡及させず、払出5と待機10を照合。初回差分の欠落や別ブロックでは保留する。
- `retired_deposits_stay_separate_from_allowances_even_beyond_the_visible_prefix` と `matching_material_totals_cannot_confirm_hidden_sources_providers_or_recoveries`。表示外を含む総数、旧応答、不正な数、同時期限での矛盾を区別する。
- Studioの `only_the_first_overdue_block_and_earlier_positions_belong_to_the_cut` と `selected_supply_separates_certification_payment_hold_and_inconclusive_at_lock`。後の回答と期限時点の回答を区別。異なる初回ブロックと見えない件数の上限超過を拒否する。

未完は個別保管の履行確定、妨害と対象申立ての認証、全原資の実払・返金・失権と残る責任の一括確定。資料不足で提供者の不履行を決めず、保管留保と未決の担保を維持する。

### R01系・旧役務と現在の支出

`6e3b10ad26`。現行r1のCで支払前のHead、旧口と後継のR、原予約、Use・Case、残高を資格判定と再生で再照合。AとCは同じ消込印を使用する。History::paymentからFrozen::nextの各段で役務単位・元契約・責任・原予約・4用途の前後残高を一時的に導出する。①は `case_payment_reopens_the_same_pre_event_head_on_attach_and_detach` と `independent_full_slots_share_ordinals_but_keep_original_amounts_on_detach` で、支払直前の印の不在、同じ順番の別口、終了残高、巻き戻し後の再適用を照合する。§11の新Open、MetadataReceipt、終了枠の永続書込と適用版、Cの原資提供者以外の受取権は未接続。

### R05・R17・独立復旧の停止原本

`aebe46f7fa`・`34162a7eb5`。原因ごとに対象名と全内容に結び付けた保存意図を先に同期し、既存原本を上書きしない。停止中のローカルworkerだけが完全な途中通知を元の選択枝と既払参照で検査して保存を再開する。保全停止は旧発行者と停止記録を照合。途中ファイルを外部履行の根拠にせず、再中継もしない。

①は `interrupted_second_cause_requires_its_exact_original_without_mutating_the_first`、`interrupted_publication_retires_only_its_own_intent_without_reannouncing`、`reopening_an_interrupted_custody_loss_keeps_the_old_owner_stopped`、`retained_worker_can_finish_only_a_complete_notice_at_the_original_observation`、`torn_intent_wrong_prefix_and_aliased_staging_do_not_repair_an_original`、`an_unpublished_staged_notice_is_visible_only_to_local_recovery`、`original_review_requires_every_retained_cause_and_both_operator_pins_and_never_releases` を実行。原因の取り違え、途中欠損、別履歴、別名参照で停止を解かない。対象ファイルシステムでのハードリンク・同期・排他の障害試験と、全原因解消・独立承認後の全writer復帰は未完。

### R03・R04・認可量

`4311615743`・`e213fb72e5`・`c1f8d72d22`・`1e41679ef1`・`fd1b770f9b`。以下は直接形式の計上分岐の有無。署名を内包しない場合の明示的な0を含む。受付権、全経路の上限保証、実際に収録できる構成の数とは区別する。

| 受付担当 | 直接計上 | 未計上のtag |
|---|---:|---|
| bond_readiness | 9/9 | なし |
| kernel_material | 16/16 | なし |
| 直列の供給 | 4/4 | なし |
| execution | 3/5 | 12・87 |
| class_registration | 12/13 | 4 |
| model_market | 15/15 | なし |
| structural | 1/3 | 84・85は予約 |
| reporting | 3/3 | なし |
| panel | 16/18 | 5・56 |
| court | 57/57 | なし |
| improvement | 0/14 | 70〜82・86は延期 |

合計136/157。4・5・12・56・87はこの入口で直接受理しない。未割当・延期を開放しない。①の対象は次の通り。

- `each_physical_receipt_and_rider_consumes_one_check_even_under_the_same_key`、`roots_are_priced_separately_from_paths_and_audit_entries_share_one_signature`、`vertex_watch_is_reserved_on_every_replay_and_optional_leaf_lists_do_not_sign_twice`、`disclosures_and_traps_sign_once_and_beacon_has_only_native_inputs`、`unsigned_certifications_and_adapter_sizing_keep_distinct_replay_costs`。同一鍵で割り引かず、一括署名は1件。頂点と監視再読が各1件なら入力16件まで、17件は拒否。テンプレート・自ブロック・mergesetで同じ選択DAAを参照。
- `signed_rungs_and_close_manifest_do_not_charge_unsigned_adjudication_or_chunks`、`position_terminal_requires_both_signatures_even_when_one_is_not_last`、`shared_request_and_material_repeat_admission_at_the_fold`、`custody_grant_checks_the_grant_and_movement_but_matches_the_old_receipt_by_digest`。202は両者、250・255と178のRequestは受付とfold、167は本人・履歴grantと代理資格がある場合の予備を分ける。
- `reverse_legacy_parts_charge_the_completing_input_once_per_selected_prefix`、`only_panel_false_valid_reopens_a_receipt_at_terminal_completion`。161・163は選択済みの部分列から完成片に内包署名を帰属。先着順を逆にしても、元取引への再帰属とブロック合算を維持する。
- `numerical_control_charges_signer_root_and_every_path_ancestor`。178のRootは本人と選択済み同一claim・leafのRoot再読、Round・Bottomは深さ＋2。深さ17以上は直接枠超過、16も通常入力を加えると超過する。断片の位置・長さ・署名幅・対象を照合し、原本と承認は本来の検査に渡す。
- `a_direct_report_charges_both_attestations_inside_the_original_signed_receipt`、`direct_attribution_charges_the_window_signature_once_and_keeps_record_only_kinds_closed`。51の単独二重署名は2件、旧受領証が同じ2署名を含む場合は3件、V2のFull・Segmented・Windowedは各1件。署名のない証拠も通常入力を合算。証拠の有効性は受付側で別に検査する。

残る確認は選択状態からの再検査、旧TB1PRE01の資格、VSS・Ready、MAD2QC01、TB1RDY02・VSP02、旧F003・GC2の有償資格と既存上限を超える共同Ready・SCHEDULE・初回Assignment。選択済みRootとBottomを含む実動は未実施。上限を変更せずRELEASESを空のまま維持する。

### ①への引継ぎ範囲

[99行](t13-implementation-finish92.md)は実装確認77、要修正19（R01系9、R03系2、R05系2、R06系6）、検証のみR66、外部入力待ちR19・R63。R08の影響確認を含む20行を更新。担当5 RFCの780 IDと[全20 RFC](t13-recovery-closure-matrix.md)、[46項目](t13-recovery-closure-drill.md)と参照IDを静的に照合。[合成入力10件](t13-recovery-closure-api.md)は独立監査の実績に含めない。

基準からの静的確認はLLMarket `dd1427441d` 以降のRust 690、Python 40、TOML 7、lock 1、JSON 3、Studio `4ea180a` 以降のRust 22、TS/TSX 28。ローカル統合先LLMarket `18781a61fd84b84d4f34c2030a11eaef4af83b31`、Studio `9f817582e2228ed8415882f5c4c09fd5d1729345` との仮マージは競合なし。型検査・ビルド・上記回帰実行、実DB、Pruned TCP、同一会期46項目、網間同値と実機性能の測定は①。初回Final・自然受賞・成熟・決済・再投資・無人後続Job・公開再現は個別に未判定。署名・支出・公開発効・配備・実マージ・pushは実施していない。

<a id="handoff148"></a>
## 148　初回公開期限の支払復元、役務交代、独立復旧と認可再読

T13新規Genesis。①は以下の回帰を固定候補で実行し、同じ選択親で再起動・撤回・再適用・Archival/Pruned IBDの結果を比較する。今回は回帰の作成と静的確認まで。既存発効境界、未割当、QF1のREVIEW_HOLDを維持。T12移行を含めない。

### R06系　RFC-0009 §15・0010・0012

復元枝 `612b286109`、finish92 `a0fb4ac2b0`、`7ecd852dae`。登録原本を検査済みの契約から取得し、公開期限を初めて超えたブロックの末尾までの各専用原資を再構成する。原額から占有burn、既払、待機を引き、進行中の拘束と終端後の提供者別保管留保を区別する。受付済みの同一原資を一般返金へ回さない。選択履歴の逆順で受取先ごとに直近の実払出を記録し、当該ブロックで生じた新規入金を先に戻す。初回超過より後に追加された同時刻の別ブロックは含めない。撤回時は旧履歴の観測を捨てる。

- `a_tied_later_release_cannot_advance_a_selected_storage_reserve`、`first_failure_reopens_each_deposit_before_later_refunds_and_drains`。同時刻でも後の終端・追加片・返金を除外し、初回超過の残額と元の拘束を一致させる。
- `a_shared_drain_can_be_paid_at_one_cut_and_still_queued_at_another`、`same_edge_refund_stays_queued_while_the_earlier_delivery_is_drained`。同じ受取先でも各原資の時点ごとに分類する。後者は初回の既払5・待機10、現在の既払15・待機0で、他の入金2を含めない。
- `2b359be260`、`18d0b4bcb7`、Studio `3da2f54`、`227874c`。読取専用の `gc2-court-service-cut-v3` は一回の走査で現在と初回の両方を返す。SDKは全件の原額・内訳と画面の先頭32件のうち初回時点に存在した列を照合。CLI・Studioでは最終片のブロック、初回の片数、選択世代も確認する。明示的な未対応時だけ旧照会を許し、初回分は未取得のままとする。不整合なら支払履歴を保留して再取得する。
- `cut_view_reopens_the_same_source_subsequence_and_never_backdates_a_drain`、`later_filings_do_not_replace_hidden_earlier_deposits_in_the_cut_report`、`equal_current_payments_without_the_original_cut_do_not_complete_peer_accounting`、Studio `economic_receipt_crosses_publication_without_fabricating_a_payment_hold`。後着や別世代、同額別原資、上限外の差替え、現在を超える過去の既払を検出。未取得の3台一致は全件確認に使わない。2の53乗を超える額を十進文字列で保持する。

残るのは提供者本人に帰属する実保管・妨害の認証入力、各保管対価と未履行分の返却、全原資を合わせた終端書込。Publish・First・Nextと署名済みleaseだけから提供者ごとの履行や不履行を推定しない。R08の再利用判定は維持。

### R01系　RFC-0010 §§8–9・0018の原予約

`eb663b5838`。通常のAssignment受付から原Openを含む制御区間と最後のframeを辿る。支払対、重複防止、後継R、資金の更新前提とAssignment更新を突合し、全口終了後もA・C・交代済みJの実支出直前から再生する。

- `closure_binds_the_original_lease_and_last_selected_frame_even_with_identical_outputs`、`assignment_utxo_debit_requires_matching_rooted_settlement`。同額出力でも別の役務区間、別の最終位置、精算の欠落を拒否。
- `frozen_poster_uses_original_coin_and_actual_continuation_after_partial_refund`、`independent_full_slots_share_ordinals_but_keep_original_amounts_on_detach`。部分返金後の実際の継続出力と全口撤回後の各元額を照合。

新Openの発効版とMetadataReceiptの実搬送、固定枠の永続書込・undo、全口の全額支出受付が残る。現行の署名・原責任と未決枠を維持する。

### R05・R17　RFC-0001 §11.8.1・0009 §15.7

`e809466cd8`。隔離限定。復旧の独立承認、明示した原本と空の別保管先、全競合対、支払、期限、選択履歴、writer排他を再検査。VERIFIEDを保ちHEAD・復帰記録・旧新の物理IDを同期確定し、旧保管先を保全する。切替元は公開せず停止。同じ固定値の次回起動でDBと両原本、選択枝、合意Faultを確認後にだけ既存issuerへ渡す。承認表と支払検査器は空のまま。

- `switching_requires_exact_pair_count_and_no_unresolved_cause`、`review_without_matching_explicit_record_and_empty_sibling_cannot_stage`、`cold_handoff_preserves_the_drained_original_and_binds_both_physical_owners`。片側欠落、別原本、未承認、保管喪失、通知、期限切れ、合意Faultでは停止する。
- `90cf85b633` と `committed_handoff_can_resume_on_either_side_of_archival_without_replacing_a_new_owner`。同期確定後、旧保管先の移動前と移動直後の双方で中断した条件を扱う。起動時は旧所有者を停止したまま、承認原本、管理記録、同じ物理DBと旧新の保管先、元の時計、選択履歴と全原因を再検査する。残った移動だけを行い、HEADと原期限を再設定しない。移動先の占有・旧原本や復帰記録の欠損・別所有者なら停止。同期確定前の不完全な準備物、復帰後の次世代更新、実際の電源断とwriter復帰の実証は残る。

### R03・R04　RFC-0001 §11.7.1

`3687aaa7f6`。共通ROLEの選択再読は申立人・対象別に実行し得るRevealだけを加算する。失敗候補・再送・Readyはその都度数える。旧TB1PRE01のEXEC/PANEL双方でReadyが最低18回、129942バイト。必須入力を加えると19回、137161バイトで取引上限131072を超える。専用回復のML-DSA-65に当該価格がない場合も新規発効を保留。旧受付と既存上限は維持。

- `legacy_preparation_cannot_split_the_two_selected_ready_quorums_from_its_input`、`reserved_legacy_ballot_cannot_borrow_the_current_quorum_frame`。最小量で超過する組合せと、予約のみの旧MAD2QC01が現行認可を借りる経路を拒否。
- `selected_vss_only_reopens_reachable_reveals_and_preserves_repeat_attempts`、`role_ready_and_mandatory_input_share_transaction_and_full_block_on_replay`、`successor_ready_and_public_phase_cannot_borrow_common_prices`。苦情の範囲、失敗再読、取引と全ブロックの両上限を復元。ほかの動的再読と上限超過の取扱いが残る。147の直接受付136/157は変更なし。

### 照合と引継ぎ

[99行](t13-implementation-finish92.md)は実装確認77、要修正19（R01系9、R03系2、R05系2、R06系6）、検証のみR66、外部入力待ちR19・R63。20行の影響を追記。[全20 RFC](t13-recovery-closure-matrix.md)・担当5本780 ID・[46項目](t13-recovery-closure-drill.md)の参照を静的照合。[合成入力8件](t13-recovery-closure-api.md)は独立監査と区別した。①の同一会期・網間同値、実機、署名、公開条件は未判定。

基準からの構文確認はLLMarket `dd1427441d` 以降のRust 696、Python 40、TOML 7、lock 1、JSON 3、Studio `4ea180a` 以降のRust 23、TS/TSX 28。ローカル統合先LLMarket `44d0ecf7a59cfe0c35cab9282de0f93712b51918`、Studio `9f817582e2228ed8415882f5c4c09fd5d1729345` との仮マージは競合なし。統合側のTB1初回鍵登録は選択子の可視化を要求し、候補枠に含めない。今回の旧準備・共通役務の認可上限と別に確認する。型検査、ビルド、回帰の実行、DB・ノード・公開操作は行っていない。

<a id="handoff149"></a>
## 149　T13新規Genesisでの期限別会計、実支出と復帰後の更新

①が統合するコードはLLMarket `codex/t13-implementation-finish92` の `dd1e1ef8e2` とStudio同名枝 `e937aea`。復元専用枝 `codex/t13-recovery-closure` の `7f317fb46c` と `d4012cc921` は反映済み。復元枝とfinish92の仮マージ結果はfinish92のツリーと同一。T12の移行、旧契約の置換、新しい公開搬送・発効を含めない。以下は①向けの回帰名と期待値で、実行は未着手。

### R06系の原資、期限、支払　RFC-0009 §15・0012 §12

- `43c4e4af04`・`e4ae0d1362`・`dd1e1ef8e2`。通常の選択状態復元からCourtの支払履歴を逆走する。初回公開超過は公開期限より後、最終期限Lは同時刻を含む。旧世代と静穏なブロックも最初の選択位置を使用。先頭partの受付位置、退役済み預託、元のburn、保管留保、払出待ち、実coinbaseを復元する。全原資が最初の不成功時点で専用入金済みの場合だけ、親の時計と署名順で全件の精算表を再計算する。既存債務の持越額のみ許し、重ねて返金しない。
- `lock_includes_the_crossing_release_but_never_a_tied_sibling_or_an_unreleased_source` と `selected_miss_recounts_g14_filings_at_the_first_block_even_after_release_and_undo`。同時刻の別ブロック、超過後の開始、未解放、消費記録の欠損を区別し、解放前後・撤回で当初の入金集合を保つ。
- `published_claim_reopens_all_original_service_debits_at_the_first_inconclusive_lock` と `quiet_lock_separates_a_later_coinbase_from_a_delivery_paid_after_the_miss`。経済公開後に未決のままLに達した場合と、公開失敗後に静穏なLを迎えた場合を照合。残債の不足、親の時計欠落、原資順の入替え、後発の払出の遡及を拒否する。
- `4fe1efd95d`・`dd1e1ef8e2`・Studio `6150a1d`・`e937aea`。運用者用RPC `gc2-court-service-lock-v3` は同じ選択履歴で初回超過、L、現在を返す。SDKは明示的な未知の照会種別の場合のみ旧表示へ戻る。不正な応答や観測世代変更では支払確認を保留。払出未取得でも選択済み先頭partから署名順の入金区分を表示。全件の原資順が見えない場合はCLIの3台完全一致を認めない。
- RPC `original_and_lock_observations_must_agree_on_a_single_crossing_and_never_move_paid_backwards`、SDK `lock_projects_storage_separately_and_rejects_a_later_credit`・`retired_deposits_stay_separate_from_allowances_even_beyond_the_visible_prefix`。同じブロックで2期限を越えれば同じ金額を要求し、発行前枠と留保分を実払額から除く。
- CLI `lock_comparison_requires_the_complete_released_prefix_even_on_a_quiet_edge`・`signed_funding_prefix_cannot_hide_a_later_deposit_or_reorder_pending_grants`・`matching_material_totals_cannot_confirm_hidden_sources_providers_or_recoveries`。Studio `economic_receipt_crosses_publication_without_fabricating_a_payment_hold`・`selected_supply_separates_certification_payment_hold_and_inconclusive_at_lock`。現在額が一致しても、先行既払の逆転、後発入金、署名順欠落、異なる留保額を確定表示しない。
- 残るのは混在原資や後発分を含む全口の実際の返還・失権・担保と決済、個別の保管履行の認証原本と提供者別実支払、供給障害と事件の因果関係。本文や入力の不足で不履行を確定しない。R08の世代再利用は確認済みのまま。旧契約とT13新契約の回収率は現行受付条件を維持。

### R01系の現行Assignment　RFC-0010 §8・9

`eb9facc8c7`。通常UTXOの両入口で実入力、総手数料、署名込み取引、親・搬送ブロック・受付位置を伝票と照合する。A・Cの消込印からheadまでの差分を保持し、同一WriteBatchの最初の保存前に再照合する。撤回でも同一区間と元の予約を確認する。

- `accepted_poster_debit_requires_the_original_lock_and_populated_fee_inputs`・`assignment_utxo_debit_requires_matching_rooted_settlement`・`case_source_full_carrier_and_populated_boundary_must_match_the_same_payment`。元の拘束・入力・支払と一致しない差替えを拒否する。
- `orphan_assignment_refund_marker_cannot_join_the_utxo_batch`・`expired_poster_refund_replays_both_legs_and_the_same_selected_cursor`。孤立印や同じ位置の再用は保存せず、期限切れの両脚と選択位置を一緒に戻す。新版Open、MetadataReceipt搬送、J受取権、C未確定役務、全口閉鎖の全額書込・撤回と空op12の接続が残る。

### R03・R04の認可量　RFC-0001 §11.7.1

`2747c1ac19`。有償GC2のPLAN・DEAL 13回とReady 3×3の2回分、入力1回で最低32回・231008バイト・128単位。既存の取引上限を超える。登録締切後も未解消なら新規発効を保留する。旧F003の待機枠を補正し、元のガス域と受付は維持。

- `funded_relay_uses_the_selected_phase_and_reopens_the_origin_for_references`・`funded_relay_combines_ready_payer_and_selected_history_at_the_byte_limit`。選択親、段階4×4と17〜19の境界、再読、支払元とReadyの合計で検査する。
- `pending_legacy_calls_hold_full_work_without_extending_their_signed_gas_domain`・`original_plan_funding_and_quorum_exceed_one_transaction_before_publication`・`release_cannot_schedule_new_funded_dealers_without_qualification_capacity`。閾値の前後・最大値と資格未解消を照合する。147の直接受付136/157から変更なし。残る21種、凍結後の全費用、旧F003共存時の失敗分を含む事前上限を引き続き確認する。

### R05・R17の停止と再開　RFC-0001 §11.8.1・0009 §15.7・0018

`b2513c7315`・`9e777d9c93`。隔離時のみ、同じ承認と物理DB・停止中の元所有者に属する未確定試行を同期順で再開する。起動前は実Consensusの保存履歴、隔離条件、取込完了、資料と世代を照合。通常の稼働判定は維持。独立して固定された直系更新は新発行者とDBの物理IDを管理batchに保持し、旧HANDOFFと復帰時の発行者を保全する。

- `sync_retry_finishes_only_exact_prefixes_in_the_current_attempt`・`mixed_unknown_aliased_or_out_of_order_staging_is_untouched`。同じ原本の先頭部分だけを追記し、確定済みなら再検査と同期だけを行う。由来不明、別リンク、順序違いは変更しない。
- `cold_review_requires_saved_history_before_workers_and_a_finished_import`・`later_generations_preserve_the_original_receipt_and_both_issuer_identities`・`failed_retention_never_substitutes_an_identical_copy_or_a_stopped_issuer`。起動前と稼働中の要件を分離し、確定後の置換中断で同一ファイルだけを認める。元の `recoveryReview.manifest` は現行配布と分けて保持。二度目の停止からの再復旧、通知・保管喪失の解消根拠、旧形式の不完全な準備物、実writerの中断復帰は残る。

### ①への引継ぎ

[99行](t13-implementation-finish92.md)のうち20行に追補。実装確認77、要修正19（R01系9、R03系2、R05系2、R06系6）、検証のみR66、承認・外部入力待ちR19・R63。全20 RFC、担当5本780 ID、[46項目](t13-recovery-closure-drill.md)の対応は静的照合。[合成入力8件](t13-recovery-closure-api.md)を独立監査に含めない。今回の照合は網間同値・実機性能・自然受賞・支出・同一会期の実績を確定しない。

構文確認はLLMarket `dd1427441d` 以降のRust 704、Python 40、TOML 7、lock 1、JSON 3、Studio `4ea180a` 以降のRust 23、TS/TSX 28。差分検査とローカル統合先LLMarket `44d0ecf7a59cfe0c35cab9282de0f93712b51918`、Studio `9f817582e2228ed8415882f5c4c09fd5d1729345` への仮マージは競合なし。型検査・ビルド・回帰実行・DB・実動は①の担当。実マージ・署名・資金操作・公開発効・配備・pushは行っていない。

<a id="handoff150"></a>

## 150　受取人別のCourt払出、返金、役務撤回、再復旧

T13新規Genesis。LLMarketの実装は `b9f7bd1897`、Studioは `e5afc66`、復元専用枝は `b3c650caf7`。①は実装枝を使用する。復元専用枝と実装枝の仮マージ結果は実装枝の全ファイルと一致。復元専用枝単体には最新のRPCとクライアントは含まれない。T12からの移行、公開値、既存契約の改定は扱わない。

### R06系とR08　RFC-0009・0012の会計と履歴

- `aea3fd519a`・`b90e3d032d`。署名原本から未決優先・各断片順に配送、裁定、返金の正額分を取り出す。保存された全件を元口、費目、断片番号、受取人、ブロックと額で逆走照合する。払出前の残債と同じ受取人への再入金を分ける。共通のcoinbase出力は全体額を一度だけ数え、個々の受取権の額を別に保持する。通常末尾と追加報酬付きの末尾の両方に一致する場合は出力位置を未確定にする。
- `e7697e8d73`・`424f12ab72`。復元側は `88ea42f6f8`・`9fb6dfff62`・`1bddc9c8f2`・`6d5b454a17`・`b3c650caf7` の最終状態を参照。受付と再生の両方で `Quote::settle_prefix` が当初の見積から占有料と受理済み配送額を控除し、残高の完全一致を要求する。配送、裁定、保管の未使用額に、独立して確定した返還分だけを合算する。保管料の端数は原配分で一度処理する。現行GC2CRT03のPublish・First・Nextから保管不履行や妨害を認定しない。
- `57685ec49a`・`8416deb97a`、Studio `7e4cf13`・`e5afc66`。運用RPC `gc2-court-service-credits-v3`、SDK、CLI、Studioで最初の不成功、最終期限、現在の履歴と個別受取権をつなぐ。旧応答は取得できた範囲だけを表示する。確認に必要な明細が32件の上限で欠ける場合、個別の出力番号が不明な場合、精算明細が欠ける場合はCLIの3台照合を完了させない。Studioは旧明細も読み、内訳があるときは予約バイト、従量課金、低IDからの端数配分を検査する。

①の回帰と期待値

1. `terminal_refund_cannot_spend_a_missing_judgment_reserve_or_borrow_from_unaccepted_parts`・`storage_split_keeps_failed_rounding_separate_and_reserves_unproved_service`。入金42、占有10、配送5の残高は27。未使用7・10・5の返金22と保留5を区別。別の配分例は残高25、返還3込みで返金18、残保管7。欠損・超過・未受理分の消費を拒否する。
2. `delivery_and_payer_return_remain_distinct_while_storage_is_reserved`・`same_recipient_cannot_move_an_earlier_delivery_to_the_later_refund_or_storage`・`two_matching_coinbase_suffixes_do_not_identify_a_unique_court_outpoint`。同じ鍵でも送達と返金の付替えを拒否し、二通り解釈できる出力位置を空欄にする。
3. `shared_output_cannot_fund_more_than_its_value_or_swap_delivery_and_refund`・`a_matching_total_does_not_replace_the_original_part_payee_or_its_hidden_fee`・`matching_material_totals_cannot_confirm_hidden_sources_providers_or_recoveries`。総額が合っていても受取人違い、出力超過、未取得の原資、費目違いを通さない。
4. Studioの `economic_receipt_crosses_publication_without_fabricating_a_payment_hold`・`a_matching_refund_cannot_move_reserves_or_the_first_providers_rounding_unit`。未使用枠の振替、先頭の端数の移動、残りの提供者に割り当てるバイト不足を検出する。
5. `b9f7bd1897` の `mixed_sources_and_a_quiet_lock_share_only_the_first_crossing_parent`。混合原資で当初の預託が一件でもある場合、全額精算が未成立でも逆走時に元の選択親の時計を要求する。公開失敗では親がT_pub以下、最終期限では親がL未満。複数の事件が同じブロックを共有する場合は全条件を適用する。預託がすべて後日で履歴の走査範囲外の初回超過は観測済みにしない。

保留中の提供者別履行と供給妨害の原本、未拘束の原資と不成功時の処分、実返還・失効の同時反映が残る。取得できない場合は原期限を維持し、選択原本を回復して再照合する。

### R01系　RFC-0010の全額支払と撤回

`b45ed8520b`。HistoryのpaymentでA・C・Jの消込、C初回応答、元口の残高とlastを既存のチェックポイントに書く。undo_paymentは原差分の一致を確認し、残高、応答、消込の順で戻して直前のrootと残存履歴を照合。現r1のC受付・復元とJ原所有者・有効区間も検査する。

- `full_poster_debit_rolls_back_a_late_duplicate_and_reopens_only_its_own_balance`・`full_case_reopens_equal_price_units_in_accepted_order_and_restores_both_receipts`。後発の重複では変更を残さず、同額の別の役務を代用しない。
- `retired_join_posts_worker_fee_and_returns_personal_capital_only_to_the_original_payer`・`case_source_replay_rejects_equal_value_reassignment_and_stale_payment_after_detach`。旧担当分の対価と本人への返還を分け、撤回済みの支払を拒否する。

新版Openの署名原本・発効、Full専用枠の永続化、通常受付から標準撤回とIBDへの接続、実出力との原子性が残る。r1から新版の権限を推定しない。

### R03・R04　RFC-0001の認可量

`8a61672018`。0x4bの157種を直接計上151種、直接受付の対象外6種（4、5、12、84、85、87）に分類。未分類0。56は署名検査より前の拒否を考慮する。80の複合時の再検査を原DAAの予約に合算。176は別枠。0x4aの通常とFPA1は実行者と入力を合算する。

- `direct_pricers_match_both_wire_registries_and_exclude_non_carriable_tags`・`improvement_carriage_prices_nine_signers_and_five_openings_or_deposits`・`only_an_active_composite_rechecks_the_submitter_before_admission_sizing`。両登録表と直接可否を照合し、署名9種と非署名5種を分け、再検査を重ねる条件を確認する。
- `ordinary_and_tensor_commitments_share_one_executor_charge_with_their_payers`・`legacy_claims_refuse_unpriced_wrappers_and_wrong_key_or_signature_lengths`・`each_physical_receipt_and_rider_consumes_one_check_even_under_the_same_key`。実行者の重複を排除し、物理受領書と付随署名を別に数える。

FPR2・HFP1・TFP1・TFO1〜3の追加承認と再読、旧F003共存、GC2凍結後の全費用を継続。既存の上限や署名要件を緩めない。

### R05・R17　RFC-0001・0009・0018の隔離復旧

`4721025af1`。今回の審査はrecoveryReview、以前の受領記録はrecoveryHistoryの古い順とする。通常更新後の物理DB、元所有者、発行者、時計と過去の受領記録を次の選択と同じbatchで保持する。

- `repeated_recovery_binds_each_prior_record_and_refuses_gaps_or_clock_rollback`・`repeated_stop_after_an_ordinary_update_keeps_the_original_owner_across_each_move`。通常更新を挟んだ再停止、両改名境界、再開と再度の通常更新で全履歴・元所有者・独立承認・既払原本を再確認。履歴欠落、物理原本違い、時計逆行では停止を継続する。

同世代配布競合の解消を確認できる隔離経路に限定。通知・合意障害や保管喪失等の全原因の解消、独立承認と支払履歴の実入力、全writerの復帰実証を継続する。

### ①の統合前確認

[99行](t13-implementation-finish92.md)中20行に追補。実装確認77、要修正19（R01系9、R03系2、R05系2、R06系6）、検証のみR66、承認・外部入力待ちR19・R63。全20 RFC、担当5本780 ID、[全46項目](t13-recovery-closure-drill.md)は対応関係を照合。[合成入力](t13-recovery-closure-api.md)は6件完了、共通予算の予約込み上限で2件未送信。独立監査には計上しない。

構文確認はLLMarket `dd1427441d` 以降のRust 716、Python 40、TOML 7、lock 1、JSON 3、Studio `4ea180a` 以降のRust 25、TS/TSX 28、復元専用枝 `5665d4a95e` 以降のRust 9。対象差分の空白検査、統合先LLMarket `44d0ecf7a59cfe0c35cab9282de0f93712b51918` とStudio `9f817582e2228ed8415882f5c4c09fd5d1729345` への仮マージに成功。復元専用枝と統合先の競合は共通の見積照合を分離して解消。両仮マージでCourtの呼出し、構文とupload回帰の同名重複を確認した。

型検査・ビルド・回帰実行・DB・実動は①の担当。新規会期は開始していない。全46項目と網間同値、同一ClaimのFinal、自然受賞、拘束・成熟、UTXO決済、再投資、無人後続Job、公開再現は個別判定。発効表、QF1の保留、MWA1の提案状態を維持。実マージ、公開署名、資金操作、配備、pushなし。

<a id="handoff151"></a>
## 151　不成功時点の元残高と再開時の支払履歴

T13新規Genesis。実装枝 LLMarket `e422f698c6`、Studio `3e35365`。復元専用枝 `680e15f33c` との仮マージは実装枝の木と同じ。T12からの移行は含めない。次の回帰は①の実行対象で、以下は期待値。

### R06系とR08　RFC-0009・0012の初回不成功、Lと後発入金

- `d15b711144`・`913dd9001b`、復元専用枝 `ea43da3780`。Bookの入金を署名済み全口の順序、所有者、元本、実際の選択親と照合。支払監査の逆走では初回不成功、初回L、現在の各残高を別々に復元する。初回に全口が専用入金だったときだけ一括明細を再計算する。
- `mixed_funding_reopens_the_actual_pre_failure_prefix_and_keeps_later_deposits_separate`・`later_delivery_and_release_only_consume_the_original_held_balance`・`only_the_real_cursor_pair_can_cross_the_first_publication_and_lock_boundaries`。30の入金から占有10・配送5・拘束15を照合。放棄後は返金10を加えた債権15と保管留保5。初回と同じ時計の後発入金は初回残高に加えず、別の親時計への置換を拒否する。
- `4600236668`、復元専用枝 `680e15f33c`。`partial_consumption_or_an_unbound_prior_cannot_emit_a_second_failure_suffix`・`the_first_lock_cannot_be_reconstructed_from_a_later_unresolved_flag`。全件消込済みは元明細を検査して再発行なし。一部消込、元明細欠落、L後の未決情報による遡及判定を拒否する。
- SDK・CLI `959fde2c1f`、Studio `3e35365`。`a_late_first_has_no_pre_failure_balance_even_when_its_eventual_credit_matches`・`a_later_credit_cannot_cover_a_short_delivery_prefix_or_an_unobserved_deposit`・`matching_material_totals_cannot_confirm_hidden_sources_providers_or_recoveries`・`equal_clock_later_deposits_and_unpaid_fees_do_not_change_the_first_balance`。原簿から得た後発の債権を実払出と区別する。初回時点で未入金の口と履歴を取得できない口を区別し、後発分で不足を補わない。

Publish・First・Nextだけでは個々の保管者の履行や妨害を確定できない。認証原本が揃うまで保管分を留保。未拘束口の引当、全口の失権・返還と実支出の一括更新は継続。T13の[原則](../PRINCIPLES.md)と[RFC-0012 §12.1](../rfc/0012-bonds-budgets-and-slashing.md)は個別回収の適格者合計を40%と定める。共通指示にある49%との差を明示し、既存の契約と配分率は変更していない。

### R01系　RFC-0010の資料供給と全額終端

`2d4aa0631a`・`e422f698c6`。現行r1の原Full復元では、取引直前から当該headまでの実差分を照合する。Aの各出力と合算返金・継続、Cの応答順と支払先を検査する。J単独の残高変更を拒否。IBDで支払区間の途中を復元点にできない。追加走査に差分サイズ3回分の作業枠を計上し、最大負荷は実測待ち。

- `expired_poster_refund_replays_both_legs_and_the_same_selected_cursor`・`case_source_replay_never_joins_a_truncated_payment_to_the_next_event`・`archived_case_debit_rejects_equal_price_receipt_swaps_and_wrong_output_script`・`worker_reward_uses_the_result_bond_payout_even_when_the_service_key_is_unchanged`。支払の切断、同額の順序入替、出力先の違いを検出し、成功報酬はBindResult時のbondから復元する。
- `full_poster_debit_rolls_back_a_late_duplicate_and_reopens_only_its_own_balance`・`retired_join_posts_worker_fee_and_returns_personal_capital_only_to_the_original_payer`。専用Fullで元差分と完了履歴の一致を要求。再適用失敗時は同じ保存点へ戻し、旧担当の対価と本人元本を分ける。

新版Openの署名原本、専用枠の永続化、全額終端の通常受付・標準撤回・IBD統合は未完。新版の公開有効化なし。

### R03・R04　RFC-0001の認可量

`14c0d45ee4`。旧0x4aのFPR2、FPA1、HFP1・TFP1を順に読み、原本DAA・支払出典と許諾範囲を照合。出生時に予約した再読と後日の再読を分ける。

- `original_history_and_tir_pledges_count_each_reopening_and_both_delegation_keys`・`prefix_use_reserves_selected_export_and_capture_before_combining_with_inputs`・`admitted_prefix_and_later_source_reads_never_share_or_refund_a_permit`。支払入力別に実行者込みでHFP1は3、委任時5、TFP1は4、履歴付6。輸出ごとに2、利用時3を加算。上限超過後の再試行で枠は戻らない。
- `legacy_f003_bound_debits_one_intrinsic_without_relaxing_the_hold`・`f003_mixed_calls_pay_input_or_fixed_width_and_keep_the_outer_scheme_separate`。旧F003の単一取引の基本gasは一度だけ控除。59回の計算上限は当該取引だけに適用。500,000以上の保留を維持する。

TFO1〜3の有償再検査、旧F003の失敗時の入力総量、動的再読の網羅、GC2凍結後の既存義務の照合を継続。

### R05・R17　隔離復旧後の全writer

`0dd01ac0d1`。Nodeは復旧後の現発行者を共有ロックし、最新保管先の履歴に結び付く空ファイルを排他ロック。別プロセスは各permitで原本の物理世代、全履歴と生存ロックを再確認。Nodeが保全喪失を検出すると再停止を記録する。各writerに履歴参照権、Nodeに最新保管先へのロックファイル作成権、Unixのロックが必要。

- `recovered_writers_check_every_original_even_before_the_next_daemon_poll`・`extra_cause_and_replaced_lease_stop_both_sides_of_custody`・`loss_of_a_recovered_payment_source_withdraws_the_lease_and_persists_the_stop`・`later_generations_preserve_the_original_receipt_and_both_issuer_identities`。遅れて接続したwriterも旧原本の同内容差替、停止原因追加、支払原本喪失で停止する。古い空ファイルだけでは復帰できない。

独立承認と支払原本の実入力、通知・保管喪失・合意障害を含む全原因の解消、複数プロセスでの実動を継続。隔離専用のまま。

### ①の統合前確認

[99行](t13-implementation-finish92.md)の20行に追補。実装確認77、要修正19（R01系9、R03系2、R05系2、R06系6）、検証のみR66、外部入力待ちR19・R63。[全20 RFC](t13-recovery-closure-matrix.md)と担当5本780 ID、[全46項目](t13-recovery-closure-drill.md)は台帳対応を確認。[合成API](t13-recovery-closure-api.md)は6件完了、予約込み予算により2件未送信。独立監査には含めない。

構文はLLMarket `dd1427441d` 以降のRust 727、Python 40、TOML 7、lock 1、JSON 3、Studio `4ea180a` 以降のRust 26、TS/TSX 28、復元専用枝 `5665d4a95e` 以降のRust 11を確認。差分検査と最新統合先LLMarket `d877a54e376fd808c21b5a53ab3fd091e4e75ee9`、Studio `9f817582e2228ed8415882f5c4c09fd5d1729345` への仮マージに成功。

型検査、ビルド、回帰実行、DB、Pruned・Archival実機同期と隔離実動は①が担当。新規会期なし。全46項目と網間同値、初回Final、自然受賞、拘束・成熟、実UTXO決済、再投資、無人後続Job、公開再現を個別判定する。QF1の保留、MWA1の提案状態と発効表を維持。公開署名・支出・配備・push・実マージなし。

<a id="handoff152"></a>
## 152　Courtの受取先と保管留保、原資の復元、認可上限と停止中の再照合

T13新規Genesis専用。実装枝 LLMarket `43765bcf5a`、Studio `015731d`、復元専用枝 `22df72f9bb`。以下は①が実行する回帰と期待値。T12からの移行は対象外。履歴互換、既存の契約別配分と原期限は維持する。

### R06系とR08　入金から各受取先まで

- LLMarket `5dcef487b5`、`3c340091d8`、`9b375e231f`、復元専用枝 `3fa1b073ff`、`9d38bd3d61`、`22df72f9bb`。署名済みScope・Start、元の選択位置、原資、受取先を用い、Bookの各明細を保存原本から識別する。wire追加なし。`service_ids_keep_earned_delivery_and_separate_the_original_deposit_release_and_storage` で交代・終端後も既得対価のIDが変わらず、終端と正額の保管留保だけが各々の原本に対応すること。返還済み・ゼロ額の留保は作らない。
- `a28dbc3574` のdisburse監査はメモリ枠を確保して原資を一度登録し、Firstと終端の残高を逆引きする。`a_release_must_reopen_its_provider_split_even_if_the_payer_and_total_match` で支払ゼロ・留保のみの場合も、内訳差替え、欠落、重複、別枝の流用、未消込を拒否すること。
- `e15131f3db`、復元専用枝 `8f374190ff`。完了partのブロック・時刻・グループ・順序と実受取先を裁定前に照合。外部再照合では選択済みの同一終端、状態、実測量、元条件、part列と原資を要求する。`native_judgment_never_uses_a_sibling_payee_or_an_unrecorded_storage_failure` と `measured_judgment_spends_only_verified_work_and_preserves_the_selected_part_recipient` で別受取先や記録のない不履行を認めないこと。
- `0f6009b180`、`9b375e231f` と Studio `015731d`。SDK・CLI・StudioのdepositId、releaseId、reserveId、creditIdを照合済みjournalから表示する。`a_matching_total_does_not_replace_the_original_part_payee_or_its_hidden_fee`、`matching_material_totals_cannot_confirm_hidden_sources_providers_or_recoveries`、`economic_receipt_crosses_publication_without_fabricating_a_payment_hold` で3台の最新完全応答を照合し、同額でも欠落・重複・別入金を保留。全IDのない旧表示を維持する。
- R07・09・10・13・14・26は継続。RFC-0009 §15.3・15.5、RFC-0012 §12.1の提供者別の保管履行・妨害の認証が必要。Publish・First・Next、別役務の資料応答、未取得だけから判断しない。保管留保の実支払、失権・返金と責任を同じ更新で確定・撤回する処理は未完。

### R01系　支払順と元の出力

`43765bcf5a`。現行r1は支払writer、apply/revertの末尾検査、Full履歴の再読で直前journalと支払後残高を突合。新版§11はHistory::recoverでA・C・J残高、閉鎖原本、受理済みcarrierとPalwStateDeltaV2から支払区間を取り出し、payment・restore・undo・redoへ渡す。

- `cold_reopen_orders_equal_daa_accounts_and_refuses_missing_full_carriers`、`full_case_reopens_equal_price_units_in_accepted_order_and_restores_both_receipts` で同一DAA時にもblue scoreと取引順で復元し、元のcarrier欠落は保留すること。
- `expired_poster_refund_replays_both_legs_and_the_same_selected_cursor`、`independent_full_slots_share_ordinals_but_keep_original_amounts_on_detach`、`frozen_poster_uses_original_coin_and_actual_continuation_after_partial_refund`、`full_poster_debit_rolls_back_a_late_duplicate_and_reopens_only_its_own_balance`、`retired_join_posts_worker_fee_and_returns_personal_capital_only_to_the_original_payer` で部分支出と終端、役務分と本人資本を分け、重複時に元の残高と位置まで戻すこと。
- 新版専用枠の永続予約、閉鎖原本の物理保管、新Openからの起動と通常DB・IBDによる原本取得が残る。保存キー、wire番号、発効点を独自に割り当てていない。

### R03・R04　受理前の認可量

`cb0b0d3a83`。native_staticにTFO1・2、保護版TFO3（wire 3〜5）、PMR1・2を合算。旧TFO3（wire 1・2）の保留を維持。PMRは自身1と保存原本4を計上。復元時の元ブロック・DAA・blue・支払範囲の照合では二重加算しない。

- `funded_original_pays_rent_preparation_both_actor_reads_and_exact_payer_widths` と `funded_family_aliases_keep_two_checks_per_role_and_reopen_consumed_prefix_once`。賃料事前計算と原本再読を含めTFP1は履歴なし6・あり10、TFO1は9・13。TFO2は同一人でも役ごとに2、消費済みprefix再読時はさらに1。履歴あり3役では通常入力前に19 × 7,219 = 137,161となり上限131,072を超過。履歴なし4役の17に通常入力1を加えた場合は129,942。静的な境界計算であり、①が受付と棄却を確認する。
- `protected_original_requires_its_outer_contract_and_counts_both_companion_checks`、`manifest_request_reserves_the_protected_original_and_the_registered_or_inline_request`、`family_supplier_joint_signatures_bind_scope_prices_and_horizons` で外側の契約と再読を含め、供給者・スポンサーの署名長は列確保前に検査すること。
- 上限を維持。発効前の収容可否、F003失敗時の入力総量、GC2・Assignmentの動的な再読分が残る。

### R05・R17　停止した旧発行者の復帰審査

`1a29d431fc`。隔離専用の承認済み・停止済み旧発行者が未発行の冷間審査で元通知を読めるようにした。保存中断時の意図と承認、全原因のID・長さ・SHA・選択世代・epoch、旧起点から復帰先、export、tip、各支払辺までのFaultReceipt、過去復帰時の外部未決と既払を照合する。

- `same_count_cannot_replace_a_cause_or_reuse_an_old_selected_review`、`approved_pairs_do_not_clear_a_separate_expired_notice_or_lost_custody` で同数の別原因、旧審査、通知期限切れ、保管喪失を解除しないこと。
- `cold_save_finishes_only_the_pinned_conflict_pair_with_its_original_intent`、`a_fault_on_either_original_or_replayed_payment_edge_vetoes_recovery` で中断時の原本だけ保存再開し、元支払・再生のどちらに障害があっても停止を守ること。
- 独立承認、既払の実入力検査器、合意障害と通知各状態・保管喪失・旧片側原本の明示的な解消根拠は未接続。公開搬送権限は追加していない。

### ①の統合前確認

[99行](t13-implementation-finish92.md)の21行に追補。実装確認77、要修正19（R01系9、R03系2、R05系2、R06系6）、検証のみR66、外部入力待ちR19・R63。[全20 RFC](t13-recovery-closure-matrix.md)、担当5本780 ID、[全46項目](t13-recovery-closure-drill.md)は台帳上の対応を検査。[合成API](t13-recovery-closure-api.md)は4件完了、共通予算の予約上限により4件未送信。独立監査は別判定。

LLMarket `dd1427441d` 以降のRust 734、Python 40、TOML 7、lock 1、JSON 3、Studio `4ea180a` 以降のRust 26、TS/TSX 28、復元専用枝 `5665d4a95e` 以降のRust 12を構文確認した。差分検査と最新統合先LLMarket `d877a54e376fd808c21b5a53ab3fd091e4e75ee9`、Studio `9f817582e2228ed8415882f5c4c09fd5d1729345` への仮マージに成功。復元専用枝を実装枝へ仮マージした結果は実装枝のtreeと一致。

型検査、ビルド、回帰実行、DB、Pruned・Archival実機同期と隔離実動は①が担当。新規会期なし。全46項目と網間同値、初回Final、自然受賞、拘束・成熟、実UTXO決済、再投資、無人後続Job、公開再現を個別判定する。QF1の保留、MWA1の提案状態、発効表を維持。公開署名・支出・配備・push・実マージなし。

<a id="handoff153"></a>
## 153　公開失敗時と最終拘束時の全入金、受理差分と復帰原本

T13新規Genesis。実装枝LLMarket `51720228ca`、Studio `dd4edd6`、復元専用枝 `808f774a06`。T12からの移行を含まない。下記の回帰は①が固定候補で実行する。今回は定義と静的な接続を確認した。

### R06系　混合原資の履歴と保管留保

実装枝 `0a77fce492`・`b19b70a93a`、復元専用枝 `6295b8be42`・`808f774a06`。元の入金、実際に選択されたpartの位置・本文・受取先、対象時点までに成立した終端を残高IDに結ぶ。全件のIDはcase順で算出する。履歴の同一性を照合する用途に限る。支払権限や本人の保管履行は付与しない。

- `9426641c91` で通常の選択履歴復元から、最初の公開失敗とLを初めて越える選択状態をundo前に読み取る。RateClockが同じ後続ブロック、全Firstが期限後の空の入金表、途中のG14、更新のないL、両期限の飛越、世代交代を区別する。原資ごとの受取先と保管内訳、原親、カーソル、支払差分とcoinbaseを照合。Prunedで元の差分・本文が取れなければ再取得して同じ選択位置から再開する。
- `6f5736b475`・`4ffa85b400`、Studio `b68415b`・`dd4edd6`。既存の運用者専用RPCに `gc2-court-service-inventory-v3` を追加。現時点と最初の公開失敗・Lの全入金の識別情報、既払・未払と個別の受取先を同じ読取りから返す。明細は従来の表示上限内。SDKは固定した選択状態から独自に全件を再構成し、世代・import epochと再照合する。金額や件数一致だけでは採用しない。不一致や読取失敗は履歴保留。未知のviewに限り旧応答を読めるが、全件照合済みにはしない。CLIは3台の新鮮な完全応答を要求し、Studioは現在と期限時点の残高IDを分ける。
- `a_cut_reopens_the_exact_part_payees_before_the_reserve_was_fixed`、`mixed_grant_reopens_the_original_payee_and_every_held_share_on_the_quiet_lock`、`a_later_first_requires_the_empty_selected_miss_even_on_a_tied_clock`、`retained_payment_span_keeps_the_earliest_filing_through_quiet_edges_and_slot_reuse` で同額の別人・後続First・保管内訳の差替えを拒否し、復元後と実際の選択状態でIDが一致すること。
- `inventory_requires_exact_cut_presence_and_never_relabels_a_legacy_credit_report`、`visible_credit_totals_cannot_replace_an_unseen_deposit_or_its_missed_prefix`、`later_filings_do_not_replace_hidden_earlier_deposits_in_the_cut_report`、`lock_projects_storage_separately_and_rejects_a_later_credit`、`selected_source_breakdown_cannot_swap_equal_deposits_or_include_reserved_storage` で欠落した時点と旧応答の混用を拒否。非表示分を含めた残高、表示した支払済み・未払の各列を検査すること。
- `matching_material_totals_cannot_confirm_hidden_sources_providers_or_recoveries`、`lock_comparison_requires_the_complete_released_prefix_even_on_a_quiet_edge`、Studioの `economic_receipt_crosses_publication_without_fabricating_a_payment_hold`、`equal_clock_later_deposits_and_unpaid_fees_do_not_change_the_first_balance` で旧版表示を保ち、残高IDの欠落・使い回し・別時点への移替えを照合済みにしないこと。

**未解決**　RFC-0009 §15.2・15.3・15.5、RFC-0012 §12.1。照合の対象は実際の専用入金。一般原資の未取得履歴をゼロで補わない。保管者ごとの履行・妨害を認証する選択原本、混合原資の全費目の支払・返還・失権と責任の同時更新が残る。Publish・First・Nextや別役務の資料応答だけで個人の履行を断定せず、正額の保管持分は留保する。R07・09・10・13・14・26を継続。

### R01系　受理時の原親と差分

`51720228ca`。通常のload_positive_accepted_carriage_v2で選択親を復元したときの受理差分を前向き再生でも保持し、別DB世代の差分を混ぜない。新版は支払明細と区間をPostedに保持し、full_archiveからrecover_assignment_full_history_v2、install_native_originals_v2、History::recoverに渡す境界を実装した。

`reverse_owner_retains_the_forward_replay_charge_and_decoded_delta_heap`、`full_ibd_prefix_is_pinned_to_its_parent_root_and_literal_executed_entries`、`retained_accepting_delta_survives_pruning_only_for_the_inflight_archive_owner`、`full_poster_debit_rolls_back_a_late_duplicate_and_reopens_only_its_own_balance`。生きている差分のメモリと再生費を計上し、原親・原状態・差分列を同時に照合。旧r1は匿名Fullを引き続き拒否すること。新版Openからの呼出し、閉鎖とPostedの専用枠予約・物理保存、IBDからの実行済み原状態の供給は未接続。

### R03・R04　認可量と原契約

`ebb74bebf3`。旧F003は失敗時の入力再利用とガス消費を回数別に計上。単取引の静的上界は59件、最大90,515,200 bytes（40回時）、1,888単位。500,000 gas以上での保留を維持。GC2の支払鎖、資格と実際のReady再読、Assignmentの選択祖先とヘッダー・DAA・blue、PMR1・2の候補試行ごとのFull入力2回と追加準備5件を照合する。

`failed_f003_input_bound_includes_word_rounding_reverts_and_reused_memory`、`replay_counts_paid_acceptance_at_the_original_event_or_fixed_cut`、`archive_uses_the_hashed_accepting_clock_not_the_carrier_or_current_tip`、`manifest_selection_and_physical_replay_both_pay_full_original_inputs` で失敗しても実入力が上限に入り、同一の支払入力を加算し直さないこと。F003全受理列、GC2資格成立後の全量、Assignment Case op1〜7・12、履歴付きTFO2の収容可否を継続。

### R05・R17　独立復帰と既払

`fc46b3defc`。停止中の旧世代、復帰直前、再起動、旧復帰記録で、版別の読取器へ原本全体を渡す。承認済みの起点、全停止原因、確定値と突合する。既払は選択されたV1・V2原本と、再生可能な直接親・差分・coinbaseの列を検査器へ渡す。過去のexportが選択中ならそこまで、外れた後は保護起点まで再生し旧承認原本の履歴を再照合する。

`an_independent_record_must_decode_all_causes_and_commitments_from_the_pinned_bytes`、`selected_payment_verification_requires_replayed_edges_and_the_same_publication`、`original_review_requires_every_retained_cause_and_both_operator_pins_and_never_releases`、`external_payment_cannot_disappear_move_or_replace_an_older_obligation`、`a_later_export_needs_every_payment_edge_on_both_sides_of_the_anchor`。余剰・重複・欠落・tipと世代の変更時に停止を守ること。承認表は空。承認済み実版読取器、既払ID算出器、未解決の通知・保管喪失・合意障害の明示的な解消根拠を待つ。隔離専用で公開搬送権限なし。

### ①への確認範囲

[99行](t13-implementation-finish92.md)の21行を更新。実装確認77、要修正19（R01系9、R03系2、R05系2、R06系6）、検証のみR66、承認・外部入力待ちR19・R63。[全20 RFC](t13-recovery-closure-matrix.md)、担当5本780 IDと[全46項目](t13-recovery-closure-drill.md)は台帳対応の確認。[合成API](t13-recovery-closure-api.md)は4件完了、主担当と独立復旧担当の計4件は共通予約上限で未送信。独立監査とは別判定。

静的確認はLLMarket `dd1427441d` 以降のRust 740、Python 40、TOML 7、lock 1、JSON 3、Studio `4ea180a` 以降のRust 26、TS/TSX 28、復元専用枝 `5665d4a95e` 以降のRust 12。差分検査と統合先LLMarket `6e1539507c7b0b936e57fa89e2a62982164b34b4`、Studio `9f817582e2228ed8415882f5c4c09fd5d1729345` への仮マージに成功。復元専用枝と実装枝の仮マージ結果は実装枝のtreeと一致。

型検査、ビルド、上記回帰実行、実DB、Pruned・Archival IBDと隔離実動は①。新規会期なし。全46項目と網間同値、初回Final、自然受賞、拘束・成熟、UTXO決済、再投資、後続Jobの無人受理、公開再現を独立に判定する。QF1保留、MWA1の提案状態、発効表を維持。公開署名・支出・配備・push・実マージなし。

<a id="handoff154"></a>
## 154　立証者報酬の実出力と失効、Assignmentの終端原本、全認可列、停止後の再開

T13新規Genesis。実装枝 `c339c3fea5`、Studio `84973df`、復元専用枝 `8d0bceadb4`。T12移行は対象外。以下の回帰は①への実行依頼で、今回は宣言と構文を確認した。

### R10・R13・R14・R26、RFC-0012の復元と出力

- `720890977d`、復元専用枝 `8d0bceadb4`。個別回収から実際に設定された立証者報酬だけを集計。元の判決、offence、lot、受取人、予算行と累積消費額を突合する。旧契約の未帰属分に受取権を補わない。根拠はRFC-0009 §15.5、0012 §10・12.1。原本は既存の選択台帳、予算差分、発効後の一回消費印とcoinbase。独立した支出権や永続残高は追加しない。
- `5987dbb574`・`9ce2f1e783`。起動・取込と運用者読取りの `History::claim` から、申立専用入金がない直接反証でも元判決までの選択差分を読む。キューへの振替は元債権の増分、同じ更新の受取人別収入行、当時の発効条件で必要な消費印、実際の支払予約の順で突合。実払いは後続の同じ選択ブロックでのキュー取崩し、正しい原資の支払窓への振替とcoinbase出力が必要。履歴の起点をDAAの一致で代替しない。
- 一時行が消えた場合は実際の期限後の削除差分を再取得する。入金と同じ受取先・金額でも、別債権の支払を使わない。出力の添字が一意でない場合は添字を特定しない。再編では選択中の原本から再計算し、履歴不足・費用超過時は支払確定や再送を保留する。
- `c339c3fea5`。キューの新規登録時に元の期限と同じbondの増額を照合。登録後にDAAが進んだ場合は旧期限の除去、支払時点からの延長、新期限の登録を同じ差分で確認する。失効時には期限の削除と元のbondからの正確な減額が必要。支払と登録が別ブロックでも同一DAAなら延長不要。下記の期限後の回帰では当初の期限を越えた支払で全行が揃えば15 sompiの支払を確認し、支払または失効の差分を1行ずつ欠かせば確定を保留する。
- 運用者限定の `gc2-court-reporter-payments-v3` で立証者報酬と申立費を一度に返す。SDKは元債権の全件と確定済み額、親・root・世代を突合し、CLIで3台を比較。未対応と明示された旧版の場合だけ従来の申立履歴へ戻す。Studio `84973df` は世代や金額が合わない履歴を外す。スナップショットの内訳と履歴の金額は同じ報酬の観測なので加算しない。
- `redeemed_reporter_progress_must_preserve_the_exact_funded_debt`、`expired_finder_income_requires_the_budget_tick_and_a_later_selected_coinbase`、`equal_amounts_cannot_move_a_finder_drain_to_a_sibling_or_another_payee`。①は部分支払、支払前の選択親への巻戻し、同一DAAの別ブロック、原消費印の発効前後、期限後の実削除と欠落、二重取崩しを確認する。
- `a_direct_refutation_has_no_synthetic_service_deposit_or_second_payment`、`inventory_requires_exact_cut_presence_and_never_relabels_a_legacy_credit_report`、`physical_tranches_cannot_reassign_known_cash_or_claim_unbound_legacy_awards`、`three_equal_finder_totals_need_local_publication_checks_and_exact_tranches`、Studioの `finder_history_drops_stale_or_reassigned_payments_and_keeps_the_snapshot`。入金なしと併存を両方試し、一方だけ世代が異なる場合は履歴の採用を保留する。

**残る条件**　報酬履歴が示すのは既存の個別回収による立証者の受取権と実払。保管者別の履行・妨害を証明する選択原本、一般原資を含む全額の支払・返金・失権と責任の一括更新が残る。資料が欠ける間は保管持分を留保する。

### R01系　Assignmentの終端保存

`dc7ed79472`。RFC-0010 §11.4–5。閉鎖時にA・C・Jの未決分を含めてPostedの全保存長を算出し、原Openの余地、有限な別枠、heap・work・batchと実予約を照合。`stage_assignment_full_ibd_v2` は受理時のcarriageと実差分を対応付け、閉鎖と各支払原本を同一のRocksDB WriteBatchに追加する。0x4bの66 byteキーに受理blockと取引・イベント位置を追加し、同位置の差替えを拒否。一致時の再書込みなし。実取引の読取りでは通常ノードでも復号前にメモリを予約し、復号後に確保済みとして扱う。予約失敗・履歴欠落時は保留。

- `terminal_reserves_pending_slots_before_the_first_debit_and_bounds_the_whole_batch`、`terminal_reopen_switches_forks_without_replacing_or_partly_appending_originals`、`full_ibd_takes_the_prefix_from_the_executed_carriage_and_accepting_delta`、`assignment_archive_reopens_a_bounded_cold_transaction_without_relaxing_either_limit`。原本と差分が一致した場合だけ一括保存し、別枝・過大・不足を区別する。
- `full_poster_debit_rolls_back_a_late_duplicate_and_reopens_only_its_own_balance`、`full_case_reopens_equal_price_units_in_accepted_order_and_restores_both_receipts`、`retired_join_posts_worker_fee_and_returns_personal_capital_only_to_the_original_payer` で各見積と実保存長を照合。

新版Openの署名済み専用枠と継続確保、選択枝のwriter・IBDからの最上流呼出し、コールドDB単独での復元、全口の実支出が残る。既存r1に新たな権限を与えない。

### R03・R04　実行を見送る候補の費用

`aa8e3ede11`。F003を呼び得る旧形式を、通常とRoundの合計とGC2履歴群の大きい方に自ブロックを加えた全候補で見積る。重複と実行見送りを落とさない。1搬送最大70件、独立上界は4,130回・6,336,064,000 bytes・132,160単位。既存枠には収まらず発効保留を維持。発効前後でpoolの許可を再検査する。GC2資格成立後、Assignmentの全再読、履歴付きTFO2の収容可否は継続。

- `legacy_payload_bound_matches_each_layout_and_the_last_fitting_falcon`、`skipped_work_is_bounded_by_all_source_payloads_not_remaining_gas`、`strict_stream_and_template_count_duplicate_rows_past_the_gas_prefix`、`skipped_legacy_tail_stays_held_without_reinterpreting_an_old_trace`。元形式の全量と任意の先頭列を同じ方法で数える。
- `pool_window_follows_both_edges_without_changing_the_signed_expiry`、`stale_gas_or_declaration_cannot_block_replacement_with_the_same_key`、`coinbase_only_round_still_reserves_every_evm_row_and_refuses_a_partial_source`、`each_pending_f003_duplicate_keeps_its_own_units_until_worker_completion`、`discarded_execution_keeps_f003_bytes_and_calls_reserved_for_the_whole_stream`。再編前後の許可・期限と全件分の枠を確認する。

### R05・R17　停止中の保管喪失と配布競合

`5670661971`。停止後も保管先と停止印、復帰履歴の物理的な同一性を監視する。競合原本と保存意図・旧配布pin・停止印の組が揃う場合のみ読取専用で再開。検査済み状態の公開後に同じ競合を再観測して保存を完了する。追加停止の保存意図と保管喪失の双方が書けず終了した場合、記録されなかった原因は再構成できない。承認表は空のまま。独立承認済み起点、版別の実記録と既払IDの規則、全原因の解消根拠が必要。

`a_second_notice_after_stop_is_not_custody_loss_but_replacing_the_owner_or_marker_is`、`a_later_incident_cannot_hide_a_restart_with_only_a_stopped_marker`、`failed_second_stop_before_its_intent_is_remembered_after_the_original_mount_returns`、`interrupted_conflict_reopens_only_the_pinned_stopped_owner_and_finishes_after_publication`。追加原因を失わず、停止中の読取再開で払出しが再開しないこと。

### ①への引継ぎ

[99行](t13-implementation-finish92.md)の17行とRFC-0012の復元・出力を更新。実装確認77、要修正19（R01系9・R03系2・R05系2・R06系6）、検証のみR66、外部入力待ちR19・R63。[全20 RFCと担当5本780 ID](t13-recovery-closure-matrix.md)と[全46項目](t13-recovery-closure-drill.md)の対応は静的確認。[合成API](t13-recovery-closure-api.md)は5件完了、3件は予約上限で未送信。独立監査の代用にしない。

構文確認はLLMarket `dd1427441d` 以降のRust 751、Python 40、TOML 7、lock 1、JSON 3、Studio `4ea180a` 以降のRust 26、TS/TSX 28、復元専用枝 `5665d4a95e` 以降のRust 15。`de14fe256e` で専用枝間のモジュール宣言競合を解消し、仮マージ結果は実装枝と同じtree。差分検査とLLMarket `6e1539507c7b0b936e57fa89e2a62982164b34b4`、Studio `9f817582e2228ed8415882f5c4c09fd5d1729345` への仮マージに成功。

型検査・ビルド・回帰実行・実DB・Pruned／Archival IBD・隔離実動は①。今回の新規会期なし。初回Final、同一Claimの自然受賞、報酬拘束と成熟、実UTXO、再投資、後続Jobの無人受理、全46項目、網間同値と公開再現は個別判定。QF1の保留、MWA1の提案状態、公開発効の条件は変更なし。公開署名・資金操作・配備・push・実マージなし。

<a id="handoff155"></a>
## 155　初回入金と外部履行の原資、閉鎖原本、認可予約、復帰後の発行版

T13新規Genesisに限定。以下の回帰名と期待値は①の実行用。T12移行、旧契約の権限変更、公開値の発効は対象外。

### R07・09・10・13・14・26、S13・C04　選択枝の支出を復元

復元専用枝 `b99729614e` と実装枝 `dc4a417f75` が共有する4ファイルで、GC2の受理原本、親・子ヘッダ、UTXO差分を同じ受理ブロックに固定した。reopen_debits_v3 は親の集計値から削除と追加を順に適用し、子の値と一致してから入力を使う。写像切替点だけは通常実行で全件を再集計した子を読み、親子の値を別々に照合する。ここでは差分単独から変換後の全体を独立再計算できない。差分・本文の欠落や一時領域不足は原本を再取得して再試行し、異なる枝の入力や部分結果を使わない。

- `pinned_utxo_archive_reopens_and_reads_only_original_inputs` で保存後の再読、上限ちょうどと1バイト不足、異なる子の値、削除と追加の順を確認。
- 外部履行の復元は受付元・順序・txを一意に特定し、元本と手数料の過去の2入力を復元する。`restored_external_debits_require_two_distinct_older_inputs_and_no_recreation`、`external_replay_binds_the_ordinal_to_one_accepted_contributor` で重複・再出現・別搬送元・別ordinalを拒否。現受領とGuardedLedgerの照合を維持し、再送権限は発生しない。
- 実装枝 `607f843ff3`。Courtの起動・取込と読取で、Historyの受理群からFundingを作る。同一受理列で消費済みの出力は差分に残らないため、先行する一意な生成元と出力位置から復元。親からの削除を二重使用せず、専用入金の出力0が残れば拒否する。`court_originals_distinguish_same_prefix_change_from_a_parent_debit`、`court_escrow_output_cannot_survive_or_reappear_in_the_net_diff`。
- `retained_first_part_uses_exact_acceptance_group_source_ordinal_and_payee` でFirstの見積総額・専用入力・同じpayerの署名と通常手数料3を照合。`a_continuation_cannot_hide_an_unrecorded_second_fee_source` で継続時の13から釣銭8を引いた手数料5を確認。第2入力の通常支出は受理時のUTXO検査に従う。保管者別の履行、事件を妨げた原因と帰責、未拘束分と残余の一括精算が残る。原本不足から不履行を推定しない。

### R03・04　ブロックの認可枠

`a1f93c3f5a`、`b288e91dc7`。親の予定分は reserve_delayed_auth から通常ブロック・再生・候補生成で一度だけ予約。過去の名簿は元の最大人数を使用。発効表、認可上限、署名条件は変更なし。

- `qualified_freeze_and_release_rows_distinguish_candidate_replay_and_relay` で資格後の所有者1、G14の1、Panelの元人数×3を確認。公開同意・BATCH・CERTを通常、再生、中継別に照合。
- `history_family_capacity_preserves_both_alias_checks_and_the_actual_inputs` と `history_family_requires_both_active_owners_and_measured_tir_before_holding_release`。履歴付きTFO2の2役と入力1件は18回、3役と入力1件は19回、4役は入力前に21回・151,599バイト。実測TIR価格と両発効条件が揃う構成の共存は保留。
- `scheduled_draw_charges_both_result_journals_on_each_walk`、`scheduled_case_probes_share_block_space_and_mature_replay_exceeds_one_operation`。未抽選時のpinとtick、Openの2巡とResultの4巡を計上。満期後の再検査は最低20回。上限超過のため保留。過去の席数の実数、Case op1〜7の内部、超過後の全履歴と他のシステム操作の集計を継続。

### R05・17　停止履歴と全writerの再接続

`8dd4f31478`。Nodeと外部署名・支払側で発行版、検証器、Genesis、パラメータ、停止原本と最初の訂正発行者を再照合。日誌・保管先の差し替えは同じ紐付けやリースが残っていても停止する。

- `unconfigured_attachment_is_read_only_and_cannot_bypass_a_retained_binding`、`a_failed_installed_guard_cannot_fall_back_to_the_unarmed_contract`、`installed_writers_require_the_exact_current_release_even_for_unscoped_calls`。未設定・旧版を経由した支払は不可。
- `fresh_writer_checks_each_corrected_generation_across_normal_updates_and_restops`、`the_same_binding_in_a_new_journal_directory_stops_signing_and_payment_until_reattached`、`a_writer_cannot_initialize_or_recreate_its_binding_in_any_recovery_archive`、`the_same_live_lease_cannot_authorize_a_replaced_archive`。履歴保管先を現用日誌にせず、再停止後も各訂正版を確認。実際の承認起点・版別読取器、独立した既払原本と全原因の解消記録は未提供。自動復帰を許可しない。

### R01・02・20〜25・30　交代前の原本と全口の復元

`ce9b31cbdb`。r1の通常Open・Case・P・Sourceと原選出の再生は、通常の実予約を保有し、元の検証者台帳の走査分をOpenとCaseの共通枠から差し引く。

- `assignment_derivation_keeps_a_real_owner_with_or_without_strict_resource_checks`、`accepted_registry_replays_only_the_rows_charged_at_the_selected_prefix`、`original_cohort_replay_rejects_partial_reordered_or_wrong_branch_data`。選択前後で走査を取り違えず、別枝や欠落を拒否する。
- 新版は recover_assignment_full_history_v2 で親・選択残高と固定境界から全明細を組み直し、保存済み原本の全バイトと照合。stage_assignment_full_ibd_v2 は実行済みの支出列から再構成した明細を同じバッチで保存する。欠落時は部分結果を捨て、同じ閉鎖原本から再試行する。
- `cold_terminal_uses_the_selected_key_and_fixed_checkpoint_before_comparing_the_whole_image`、`full_poster_debit_rolls_back_a_late_duplicate_and_reopens_only_its_own_balance`、`full_case_reopens_equal_price_units_in_accepted_order_and_restores_both_receipts`、`retired_join_posts_worker_fee_and_returns_personal_capital_only_to_the_original_payer`。同額でも別口の受取や資本返還を認めず、最後の重複を含む更新を取り消す。
- **未接続**。上記2入口は認証済みの閉鎖原本Historyを必要とし、初回生成および製品上位からの自動呼出が残る。新版Openの署名対象、確定役務・不履行・burnの原本と実支出を結ぶまで、r1の台帳から新版への昇格や全額払出を認めない。

### ①への引継ぎ

[99行](t13-implementation-finish92.md)の21行を追補。実装確認77、要修正19（R01系9・R03系2・R05系2・R06系6）、検証のみR66、承認・外部入力待ちR19・R63。[全20 RFCと担当5本780 ID](t13-recovery-closure-matrix.md)、[46項目](t13-recovery-closure-drill.md)との対応は静的照合。[合成API](t13-recovery-closure-api.md)は5件完了、3件は予約上限で未送信。独立監査は別判定。

LLMarket `f4975d2433..ce9b31cbdb` は35ファイル。復元専用枝 `8d0bceadb4..b99729614e` の4ファイルは実装枝と共通で、両枝の仮マージ結果は実装枝と同一。構文検査はLLMarket `dd1427441d` 以降のRust 760、Python 40、TOML 7、lock 1、JSON 3、復元専用枝 `5665d4a95e` 以降のRust 19、Studio `4ea180a..84973df` のRust 26、TS/TSX 28。差分検査と統合先LLMarket `6e1539507c`、Studio `9f81758` への仮マージは競合なし。

①は同じ固定候補で型検査・ビルド・上記回帰と実DBでの撤回・再適用・再起動・Pruned／Archival IBDを確認し、選択親・元期限・受取人・残額・UTXOと次操作の一致を記録する。今回の新規会期なし。初回Final、自然受賞、拘束・成熟、決済、再投資、無人後続Job、全46項目、網間同値と公開再現は個別判定。QF1の保留、MWA1の提案状態と公開承認条件を維持。公開署名・資金操作・配備・push・実マージなし。

<a id="handoff156"></a>
## 156　資料手数料の支出、初回履歴、Caseの認可、停止後の既払再計算

T13新規Genesisに限定。①に渡す各回帰名と期待値を以下に記す。今回の変更は実装枝 LLMarket `59e3306ba3..7614e3b4aa` の44ファイル、Studio `84973df..bc896e5` の5ファイル、復元専用枝 `b99729614e..6281688691` の2ファイル。最後の2ファイルは実装枝と共通。

### R09・10・13・14・26　G14資料の要求・応答と参照用の手数料

- `27159fbea6`（復元専用枝 `6281688691`）。通常受付で選択親とmergeset差分を合わせた時点の入力を使う。選択先端の本文は次ブロックでUTXOに反映されるため、起動・取込・保存点と復帰時の check_restored_custody_v1 では仮想差分を戻した同じ位置の資金、釣銭、署名、原時刻を照合。先端に後続の支払実績を補わない。`selected_material_input_requires_the_original_gross_owner_and_clock`。
- `6c231bd750`。選択履歴を逆順に読み、直後の子でSecurityParentの受理順・tx・実削除・手数料を親子のUTXO集計値と照合。別の搬送元、同じ入力の再出現、参照料だけの欠落を拒否する。読取中の原本不足は同じ履歴を再取得し、部分合計は返さない。照会では指定された子まで確認。`material_acceptance_requires_both_original_indices_in_the_security_parent`、`physical_material_pair_cannot_use_the_following_clock_or_recreate_a_spent_input`、`only_the_uncommitted_snapshot_tip_may_retain_a_pre_spend_material_turn`。
- `a6d1a19984` とStudio `bc896e5`。運用者用の gc2-court-material-fees-v3 は有償申立ての有無にかかわらず、同じClaimに属する全取引の識別値・件数・総額を返す。複数座標を払った1取引は1件。SDK・CLIからStudioまで、選択親・root・世代・取込epoch・全原本の一致と表示範囲を確認。履歴を取れない場合は記録額のまま、照会中の枝変更は再試行。`hidden_material_reference_changes_the_basis_even_when_the_total_is_identical`、`material_observation_binds_the_entire_query_without_requiring_a_filing`、`material_history_matches_the_full_account_and_the_exact_studio_prefix`、`material_receipts_keep_the_snapshot_but_drop_a_stale_or_substituted_debit`。33件目の差替え、2の53乗を超える金額、世代変更・受取人変更で照合が崩れる場合を含む。
- 上記は通常の資料手数料。保管者別の確定履行、妨害を受けた事件への帰責、未拘束分と残余の全額精算は未完。手数料の確認で保管料・賠償・再送の権限を認めない。

### R01・02・20〜25・30　初回の受理履歴

`7614e3b4aa`。prepare_committed_case_history_v2 と NativeAssignedArchiveV2 の双方から原BindResultの実ordinal・入力列・fee・親と更新位置を照合する。未使用の場合は original_assignment_rules_v2 から取消または失効を再読し、既払と初回を区別する。Case、R、Pと取り込みに実予約を使う。

- `bind_result_ordinal_skips_open_and_never_falls_back_to_the_last_control`、`first_case_and_assignment_need_the_same_parent_inputs_and_execution_position`、`retained_bind_reopens_only_the_selected_literal_control_under_the_original_cap`、`unused_terminal_is_immediately_before_the_optional_first_refund`。元の履歴を使い、同額の別位置や再度の返金を拒否する。
- `original_open_and_derived_case_checker_share_one_physical_cap`、`positive_carrier_keeps_an_actual_owner_through_full_and_growth`、`r1_original_distinguishes_the_exact_full_relay_from_a_receipt_request`。元枠で予約を継続し、r1での新版全額再提示を拒否する。
- 生成済みの初期履歴から閉鎖原本AtCloseへ進むには、署名済み閉鎖枠、固定目録、再提示と不履行、確定役務の受取権を原契約で取得する必要がある。新版Open・全額支出と recover_assignment_full_history_v2、stage_assignment_full_ibd_v2 の製品上位からの自動呼出が残る。

### R03・04　Caseの内部検査

`a80adf6d05`。op1〜7の署名検査は順に2、1、2、0、0、0、1。初回1・3・6で親とCaseの署名、元Open、両履歴のBindResult、Join、元契約のrelayと該当する役務を同じ上限に合算。自動P決定と解放は各最低25、消費済みop12は最低20と現入力。超過が確定する時点で拒否し、残る過去票と全履歴の正確な総量、他のシステム操作と混在時の網羅照合を継続。未割当のMetadataReceiptに権限を設けない。

`case_body_charges_repeated_literal_checks_and_requires_canonical_lengths`、`first_case_quote_uses_fixed_subject_and_requester_before_the_signature`、`initial_case_roles_relay_and_original_full_reads_share_one_ceiling`、`additional_case_prefix_or_attestation_alone_exhausts_native_capacity`、`scheduled_case_probes_share_block_space_and_mature_replay_exceeds_one_operation`。繰返し検査と元の入力を省略しない。

### R05・17　独立復帰と実際の支払原本

`645c3db689`、`7d4e3d2535`。選択親子・coinbase・実際の支払行と世代を保持して既払を再計算し、復帰直前に原因の追加と実体を再確認。保存待ちの配布衝突を unfinishedDistributionConflicts に示す。待ち行列はプロセス内にあるため、再起動後は永続化済みの保存意図・原本を照合する。承認版、版別の読取器と再計算器、独立承認・全停止原因の解消原本が必要。実復帰は未検証。

- `native_paid_rows_are_owned_and_match_every_original_in_the_reviewed_publication`、`recovery_rechecks_paid_order_payload_and_amount_even_when_balance_reappears`、`selected_payment_verification_requires_replayed_edges_and_the_same_publication`、`external_payment_cannot_disappear_move_or_replace_an_older_obligation`。残高が同じでも異なる支払・順序・世代を拒否する。
- `a_busy_conflict_save_retries_the_same_pair_after_distribution_advances_and_blocks_handoff`、`original_review_requires_every_retained_cause_and_both_operator_pins_and_never_releases`。同じ未保存ペアを再試行し、解消が確認できない間は停止する。

### ①への引継ぎ

[99行](t13-implementation-finish92.md)の18行を追補。実装確認77、要修正19（R01系9・R06系6・R03系2・R05系2）、検証のみR66、外部入力待ちR19・R63。[全20 RFCと担当5本780 ID](t13-recovery-closure-matrix.md)、[全46項目](t13-recovery-closure-drill.md)のIDを静的照合。[合成API](t13-recovery-closure-api.md)は6件完了、主担当2件は予約上限で未送信。独立監査は別判定。

構文確認はLLMarket `dd1427441d` 以降のRust 768、Python 40、TOML 7、lock 1、JSON 3、復元専用枝 `5665d4a95e` 以降のRust 21、Studio `4ea180a` 以降のRust 27、TS/TSX 28。差分検査と統合先LLMarket `ae40e06ac5`・Studio `9f81758` への仮マージに成功。実装枝と復元専用枝の仮マージ結果は実装枝と同じtree。

①は型検査・ビルド・上記回帰、実台帳の再起動・再編・再適用とPruned／Archival IBD後の同一入力・時刻・残額を確認。新規会期なし。初回Final、自然受賞、拘束・成熟、UTXO決済、再投資、後続Job無人受理、全46項目、網間同値と公開再現は個別に判定。QF1の保留、MWA1の提案状態、未承認Genesisを維持。公開署名・支出・配備・push・実マージなし。

<a id="handoff157"></a>
## 157　先頭の専用出力と資料原資、役務目録、認可と停止後の再開

### R06〜10・13・14・26　専用原資と釣銭

LLMarket `700ac856ad`・`1c120bffbe`。T13のFirstは専用入力と通常手数料を別々に消費し、出力0を同じ更新で専用勘定に移す。UTXO純差分にこの出力が現れなくても、後の世代、別Claim、資料応答や再登録の原資にしない。通常の釣銭は出力番号で区別し、使用可否は元のUTXO検査で確定する。親の履歴と他Claimの適用済み同一記録を区別した。資料応答の新規2入力と当該ブロックの資料手数料は全Claimの更新後・差分再生・復元時に照合する。資源不足は保留し、同じ原本で再読する。

- `retired_first_output_never_funds_a_later_generation_but_change_can`、`foreign_first_is_projected_once_only_for_the_identical_accepted_carrier`。親の再掲と異なる受付の原資共有を拒否。同一の他Claim記録は一度だけ数える。撤回後に旧拘束を残さない。
- `restored_material_debit_distinguishes_closed_deposit_from_change`、`same_edge_material_and_new_response_pair_reopen_all_dockets_once_after_selection`。応答側の元原資・参照料にも同じ制限を適用。同じDAA・時刻の後続更新で再課金しない。
- 保管者ごとの履行・不履行、特定事件の供給障害と実支払の接続が残る。署名済み予約や応答欠落だけで支払・返金・失権を確定しない。

### R01・02・20〜25・30　初回の役務と終端目録

`01f2343e8e`。受付と選択履歴でOpenの実長と保管予約を同じ式で照合。元の3役・payerを再確認し、A原資と受取先、op13の追加原資の取引位置、原文、署名済みの責任範囲を照合する。追加の9参照と原取引再検査を含む再生予算の境界は①で確認する。旧r1に専用枠・固定目録・MetadataReceiptの新規搬送権限を足していない。必要な原本がない閉鎖と全額支出は引き続き保留。

- `open_inventory_measures_actual_custody_and_literal_admission_separately_from_the_frame`、`unallocated_history_never_reuses_ordinary_reservations_or_exceeds_replay_space`。原文・履歴枠と未割当量を別々に復元する。
- `poster_identity_survives_a_new_cursor_but_never_a_resplit_or_another_source`、`original_worker_requires_the_open_key_signature_and_reservation_even_after_rotation`、`only_initial_prover_retirement_can_change_without_replacing_the_consent`、`admission_binds_same_daa_join_to_its_physical_ordinal_and_literal_body`。同一DAAでも役務の置換、原資変更、加入順・本文の差替えを拒否する。

### R03・04　ブロック内の認可量

`dc6fd07a6f`。Pの実票数を座席数から分離し、op7の追加前後、op12の実入力と選択反映、過去のworker支払・返金時に再検査する回数を予約。決定・解放にも同じ上限を適用。上限超過が判明した後は追加原本を開かない。併合された要求、不成功のwitnessを含む全frame、交代役と複数入力、他のシステム操作が混在する場合の総量は継続照合。

- `physical_votes_follow_each_session_and_each_retained_worker_decision`、`p_terminal_case_requires_its_exact_result_scope_and_liability`。3席を担う1票は検査ごとに1件とし、再検査の回数を省かない。
- `selected_draw_and_decision_limits_stop_before_projection`、`later_case_targets_bind_frame_vote_response_and_optional_settlement_subjects`、`additional_case_prefix_or_attestation_alone_exhausts_native_capacity`、`scheduled_case_probes_share_block_space_and_mature_replay_exceeds_one_operation`。処理対象を元Caseに限定し、選択と決定の列数、同時処理の上限を守る。

### R05・17　配布衝突の復元

`26e44087d7`。配布衝突の退避後、停止原本・元の所有者と配布の組を再読する。保存意図が欠けた場合は停止した読取専用で再開し、retainedDistributionRetry に不足を示す。元の保存意図または元の独立配布を再取得して保存を完了しても独立承認まで停止を続ける。全停止原因を解消した版での全writer復帰は未確認。

- `restart_retries_the_exact_busy_conflict_after_distribution_advances_without_reviving_the_issuer`、`partial_or_unmatched_saves_do_not_hide_a_second_complete_pair_or_an_already_linked_original`。配布更新後も同じ原本で再試行し、別件で上書きしない。
- `retry_without_intent_reopens_only_held_and_waits_for_the_original_independent_distribution`、`retry_copy_alone_cannot_issue_an_intent_or_override_the_independent_original`。退避した写しだけで保存意図の発行・停止解除をしない。

### ①への引継ぎ

[更新台帳](t13-implementation-finish92.md)の21行に追補。実装確認77、要修正19、検証のみR66、承認・外部入力待ちR19・R63。[全20 RFCと担当5本の780 ID](t13-recovery-closure-matrix.md)、[全46項目](t13-recovery-closure-drill.md)の参照を照合。[合成API](t13-recovery-closure-api.md)は3件完了、5件が共通予算の予約上限で未送信。独立監査は別判定。

構文確認はLLMarket `dd1427441d` 以降のRust 770、Python 40、TOML 7、lock 1、JSON 3、復元専用枝 `5665d4a95e` 以降のRust 21、Studio `4ea180a` 以降のRust 27、TS/TSX 28。差分検査とLLMarket `ae40e06ac5`・Studio `9f81758` への仮マージに成功。実装枝と復元専用枝の仮マージ結果は実装枝と同じtree。

①は型検査、ビルド、上記回帰に加え、再起動・再編・再適用・Pruned／Archival IBD前後で原資と支払の一回性、旧役務の責任、停止状態を照合する。新規会期なし。初回Final、自然受賞、拘束・成熟、UTXO決済、再投資、後続Job無人受理、全46項目、網間同値、公開再現は個別判定。T12移行は対象外。QF1の保留、MWA1の提案状態、未承認Genesisを維持。公開署名・支出・配備・push・実マージなし。

<a id="handoff158"></a>
## 158　通常手数料の原本照合、役務の閉鎖量、保存審査と復帰

T13新規Genesis。LLMarket実装枝 `291f59e792`、Studio `95cad5f`、復元専用枝 `6281688691`。復元専用枝の内容は実装枝に取り込み済み。以下は静的確認と①が実行する回帰の期待値。型検査・ビルド・実行は未実施。

### Courtと通常クライアント（R06・07・08・09・10・13・14・26）

- `7e81106544`。選択受付と保存履歴の再生で元取引、入力、受付時点、申立専用額と通常手数料を同じ計算で確認。公開、先頭、続行の順序と費目を照合し、解放後の世代を含む原資の重複を拒否。`ordinary_fee_history_needs_every_original_even_when_service_totals_match`、`retained_first_part_uses_exact_acceptance_group_source_ordinal_and_payee`、`reused_slot_restores_both_generations_and_only_the_successor_accrues_new_fees` で原本の欠落、専用原資の兼用、再割当と旧世代の再課金を検査する。
- `f13639631b` とStudio `95cad5f`。gc2-court-native-fees-v3 で同じ選択履歴から資料分と通常分を読み、SDKとStudioで件数・順序・合計と世代を突合。枝変更、取込の競合、元取引不足では金額を未確認に戻し、申立記録は保持。`native_fee_view_requires_exact_integer_columns_and_separates_material_payments`、`combined_fees_require_the_same_hidden_suffix_and_the_original_material_presence`、`economic_receipt_crosses_publication_without_fabricating_a_payment_hold`、`material_receipts_keep_the_snapshot_but_drop_a_stale_or_substituted_debit` で大きな整数、非表示の末尾、同額の費目差替え、古い応答を照合。
- RFC 0009 §15の個別保管履行と供給障害を認証する原本、妨害の帰属、残額・失権・返金を含む実支払は残る。公開の署名だけで保管対価を払わず、入力不足から不履行を推定しない。

### 役務交代と終端の保存量（R01・02・20〜25・30）

`51220547bd`。RFC 0010 §11の原目録を加入時・復元時に読み、A・C・全Jの口数、閉鎖1件、個別Full、2回の読戻しと再生量を見積もる。未使用の交代末尾も元の順序、本人、期限、予約と照合。既存r1のop8に拡張目録と専用予約の署名欄がなく、op13にも前任拘束とMetadataReceiptの搬送がない。現行r1は見積と診断まで。真正な拡張原本、実予約、初回AtCloseと通常Full、全口の実支出は継続。

`terminal_uses_original_role_history_and_source_bounds_before_any_payment`、`terminal_reservation_requires_every_payment_even_when_the_live_set_is_smaller`、`terminal_rejects_individual_value_or_count_overflow_without_materializing_lists`、`maximum_terminal_plan_matches_literal_closure_and_full_serializers`、`signed_catalogue_checks_unused_suffix_and_keeps_the_original_join_order` で最大時の実際の直列化と一致し、1バイト不足、個値超過、交代末尾の重複を拒否すること。

### 保存審査と復帰（R03・04・05・17）

- `291f59e792`。認可表の有効な選択処理で、候補n名の原本に2n+1、保存承認に2n+3、保存違反の再帰属に2n+2と実在する親の署名0〜2件を予約。n=8なら追加署名のない再帰属18件は通り、承認19件は検査前に拒否。失敗で未使用の権限を捨て、予約額は返さない。Final等で複数回の復元をまとめた上限、Caseの全履歴・交代の総量は残る。
- `retained_approval_and_miner_share_the_candidate_operation_limit`、`repeated_saved_reviews_pay_once_per_walk_and_never_share_an_unused_permit`、`retained_fault_attributes_the_miner_twice_and_only_roles_with_selected_signatures`、`a_caught_unwind_cannot_publish_or_reuse_an_interrupted_review`、`prepaid_review_rejects_changed_counts_role_substitution_and_nested_or_partial_success` で境界、役割、再試行、途中失敗を確認。
- `799167e292`。Nodeと署名・支払側は復帰時に同じGenesis・履歴と停止記録を照合。先代の差替えや停止残存ならleaseを発行しない。初回を含め外部lease喪失でNodeも停止し、新しい読取元で同一台帳を再照合。独立承認と解除条件は未充足。公開権限は追加していない。
- `publisher_refuses_a_copied_retained_issuer_or_an_extra_stop_before_creating_the_writer_lease`、`stopped_signer_and_payment_bindings_require_fresh_readers_and_the_same_recovered_lease`、`a_live_native_writer_cannot_outlast_the_companion_lease_even_with_the_same_marker`、`loss_of_a_recovered_payment_source_withdraws_the_lease_and_persists_the_stop`、`a_published_successor_replaces_only_the_previous_issuer_and_staging_is_a_hold` で停止の永続化と再接続を確認。

### ①への引継ぎ

[99行の台帳](t13-implementation-finish92.md)の21行を追補。実装確認77、要修正19、検証のみR66、承認・外部入力待ちR19・R63。[全20 RFCと担当5本の780 ID](t13-recovery-closure-matrix.md)、[全46項目](t13-recovery-closure-drill.md)を参照。[合成API](t13-recovery-closure-api.md)は3件完了、5件は共通予算予約超過で未送信。独立監査は別判定。

構文確認はLLMarket `dd1427441d` 以降のRust 776、Python 40、TOML 7、lock 1、JSON 3、復元専用枝 `5665d4a95e` 以降のRust 21、Studio `4ea180a` 以降のRust 28、TS/TSX 28。差分検査とLLMarket `ae40e06ac5`・Studio `9f81758` への仮マージ成功。復元専用枝との仮マージ結果は実装枝と同じtree。

①は同一候補で上記回帰、再起動・再編・再適用・Pruned／Archival IBD前後の履歴、UTXO、重複支払、停止と再開を照合する。新規会期なし。初回Final、自然受賞、拘束・成熟、決済、再投資、後続Jobの無人受理、全46項目、網間同値、公開再現を別判定する。T12移行は対象外。QF1の保留、MWA1の提案状態、未承認Genesisを維持。公開署名・支出・配備・push・実マージなし。

<a id="handoff159"></a>
## 159　初回不成功の原資別記録、既払復元、Final認可、復帰先の通知

T13新規Genesis。LLMarket実装枝 `a7b9bfd7f7`、復元専用枝 `55391811f5`、Studio `3ab0b9d`。以下は実装の静的確認と①に依頼する回帰の期待値。型検査、ビルド、回帰実行、ノードとDBの操作は未実施。

### Court（R06・07・08・09・10・13・14・26）

- RFC 0009 §15.3〜5、0012 §12。原登録の全sourceが初回不成功までに実際の申立専用入金として拘束された場合、選択親からの逆順走査で各原資の実払・未払、既burn、残額を再構成する。最初の公開失敗とL到達が別の更新なら前者の金額で固定する。初回の判定がINCONCLUSIVEならLの受理位置を使う。元のPlan順で既存のReceiptを再生成し、全件のIDと残額を照合。現在の総額や表示中の32件だけで完了させない。
- 専用原資の実支払は従来の選択済みcoinbase出力が根拠。初回の精算記録から同じ金額の一般返金、支払権、追加のUTXOを作らない。混合原資、後発の先頭入金、未照合分はこの全件表示の対象外とし、元の原資別未決・入金時期を残す。保管料留保は継続。個別の履行・未履行や妨害を証明する原本、未拘束原資を含む実払・返還・失効の接続は残る。
- `a7b9bfd7f7` のCourtPaymentAuditV3から既存の親・履歴検査を経てoperator専用RPC gc2-court-service-batch-v3へ接続。立証報酬もある場合は同一読取に含める。SDKは選択済み契約と各原資の当時の残額から再計算し、表示外を含む全件の識別子を比較する。旧RPCは明示的な未知viewだけ従来の表示に戻す。CLIは3台の観測ごとに元の世代と取込epochを照合してから比較用コピーを作る。Studioは同じ原資順・枝・世代の記録だけを表示。異なる記録で保管留保や申立の原本は消さない。
- `55391811f5` は復元専用枝に同じ精算ID算出、元lease、原資と全件の検査を反映。実装枝との仮マージ時に発生したsettlement.rsの競合をこれで解消した。RPC・SDK接続を含む①の候補は実装枝。
- `service_receipts_bind_every_source_in_signed_order_including_the_hidden_suffix`、`published_claim_reopens_all_original_service_debits_at_the_first_inconclusive_lock`、`another_lease_or_funding_schedule_cannot_replace_a_failed_publication_on_replay`。同じ受取先でも原資ごとに再構成し、33件目の省略・並べ替え・一般返金への再振替を拒否する。実払と未払が入れ替わった場合、別枝の同時刻の場合は全件の識別子が変わる。
- `inventory_requires_exact_cut_presence_and_never_relabels_a_legacy_credit_report`、`failure_batch_uses_signed_order_and_rejects_an_overdrawn_hidden_deposit`、`failure_display_is_bound_to_the_local_epoch_and_the_original_receipt_order`、`comparison_drops_only_checked_local_counters_and_keeps_failure_receipts`、`matching_material_totals_cannot_confirm_hidden_sources_providers_or_recoveries`、Studioの `economic_receipt_crosses_publication_without_fabricating_a_payment_hold`。共同読取と単独読取、過大計上、異なる世代、古い応答の付替えで未確認に戻ること。実際の支払、保管留保、原資未取得を区別する。

### Assignment（R01・02・20〜25・30）

`f47f3e9cc2`。既存r1 op12のA口報酬・不成功や未使用の返金、C口の初回応答料を対象に、支払時の原差分と選択枝に残る受取行・消込印・最終残高を確認。後続支出により変わった残高と、変えてはいけない既払記録を分離した。Aは支出間の位置と最終位置も照合。

`archived_case_debit_requires_both_selected_receipts_even_after_a_later_spend`、`expired_poster_refund_replays_both_legs_and_the_same_selected_cursor`。別支出や返金片側の欠落、異なる継続出力を拒否し、撤回後の再適用で同じ残高と既払位置に戻ること。新版の署名済み閉鎖予約、交代した役務の対価、Jと全口返金・Fullは未接続。

### 認可（R03・04）

`6130e69749`。SuccessFinal・公開判定・暫定受賞に使う承認は同一の不変な選択状態とClaimでのみ共有する。更新・復元で再検査。発効済みの認可表に従い、実際の署名検査を1操作とブロック双方の上限に計上。失敗や保留で消費分は戻さない。

`nested_final_reads_share_one_operation_and_reject_before_reopening`、`separate_final_operations_reset_only_the_local_counter_on_each_retry`、`held_final_keeps_prepaid_checks_and_mixed_reads_cannot_erase_failure`、`final_operation_charges_both_saved_signatures_per_actual_read_and_resets_on_retry`、`final_review_reuse_requires_the_same_borrowed_route_and_claim`。入れ子の上限超過を検査前に拒否し、別枝へ承認を持ち越さない。期限掃引全体、GC2信用・報酬発行、Final準備を含むさらに外側の集計は継続。

### 独立復旧（R05・17）

`b6f84a67c4`。復帰審査、再起動、後継取込の各選択DAAで発効中の通知checkpointと復帰先発行者を照合。通知の保存中断は完全な地元ヘッダ・保存意図と元の選択枝で同一本文だけ再取得する。保全喪失の保存は元所有者・停止印・承認された長さとSHAの一致で再開する。

`a_recovered_writer_must_accept_the_active_notice_checkpoint_even_after_an_ordinary_update`、`a_reacquired_notice_body_requires_the_original_local_references_intent_and_stopped_owner`、`a_cold_custody_loss_retry_finishes_only_the_exact_approved_owner_without_enabling_writers`。同一ID異内容、現行起点の不一致では停止を維持。保全資料の追記では署名・払出を解除しない。通知の原因解消、保全喪失の独立回復、合意障害を解除するprofile・発効点、独立承認と原本が残る。

### ①への引継ぎ

[99行](t13-implementation-finish92.md)の21行を追補。実装確認77、要修正19、検証のみR66、承認・外部入力待ちR19・R63。[全20 RFCと担当5本の780 ID](t13-recovery-closure-matrix.md)と[全46項目](t13-recovery-closure-drill.md)の参照を照合。[合成API](t13-recovery-closure-api.md)は4件完了、予約超過で3件未送信、別の1件は送信見合わせ。独立監査は別判定。

累積の構文確認はLLMarket `dd1427441d` 以降のRust 780、Python 40、TOML 7、lock 1、JSON 3、復元専用枝 `5665d4a95e` 以降のRust 21、Studio `4ea180a` 以降のRust 29、TS/TSX 28。差分検査、最新統合枝 LLMarket `ae40e06ac5`・Studio `9f81758` への仮マージ成功。両LLMarket作業枝の仮マージ結果は実装枝と同じtree。

①は上記回帰と、同一候補の再起動・再編・再適用・Pruned／Archival IBD前後で実入金、初回不成功時とLの各原資、支払UTXO、留保・返金、既払位置、復帰と停止を照合する。新規会期なし。初回Final、自然受賞、拘束と成熟、決済、再投資、後続Job無人受理、全46項目、網間同値、公開再現は別判定。T12移行対象外。MWA1提案、QF1保留、未承認Genesisを維持。公開署名・支出・配備・push・実マージなし。

<a id="handoff160"></a>
## 160　混合原資の拘束分、交代履歴、Final準備の認可量、通知原本の再取得

T13新規Genesis。LLMarket実装枝 `99f104164d`、復元専用枝 `9a7836a2a2`、Studio `85cf2c8`。前回納品からの変更と①への回帰依頼。型検査、ビルド、回帰実行、DBとノードの操作は実施していない。

### Courtと実支払（R06・07・08・09・10・13・14・26）

- RFC-0009 §§15.3〜5、0012 §12。初回の不成功時に専用入金と未使用枠・元本・担保が混在していても、選択履歴からその時点で実際に拘束された役務分を選ぶ。登録時の署名順、先頭の受理位置、残責任、消込済みの支払と未払を保存済みの原本から再構成する。原資別に占有burn、既払、未払と留保の和が拘束額と一致し、二回目の返金が生じないことを確認する。
- 通常の復元・Pruned／Archivalの再照合と運用者の履歴照会は同じ `CourtPaymentAuditV3` を使用。最初の公開失敗、又は最初のINCONCLUSIVEのL到達を選択親と照合し、子の入金記録、coinbase、可逆差分を逆順にたどる。原資の一部だけが該当するときは `Input::first_bookings` が実際に拘束された集合と支払行の過不足を検査する。登録全体の保存費用も予約する。未取得・不一致時は再取得と同じ履歴の再検査が必要。新規債権をその更新の親向け支払で消し込まない。
- 全件拘束時の `failureBatch` と混在時の `bookedServices` は排他。後者は別の識別子を持ち、全件の消費索引を更新せず、支出権限を与えない。共通の復元計算を復元専用枝に反映。運用者RPC `gc2-court-booked-services-v3` は実装枝で同一走査の保管記録・立証報酬と一緒に渡す。SDKは非表示分も含む各原資の当該更新の新規債権を照合し、CLIは各ノードの世代確認後に原資順・記録IDを比較する。Studioは署名順の先頭32枠にある当時の入金だけを表示する。旧ノードで観測が欠けると精算の確認を保留する。
- ①の対象は A05・08、B09〜11・13、C06、D08・11。同時刻の後続blockで初めて入った金額は過去の入金に含めない。枝撤回後の同じ原本は同じ記録に戻り、別の入金や支払位置は流用できない。共同受取先で合計を維持しても、同じ更新で確定した返金を既払に付け替えたら拒否する。

確認対象の回帰は以下の通り。

- `mixed_bookings_keep_the_first_debits_without_closing_a_pending_bond_or_later_grant`、`published_claim_reopens_all_original_service_debits_at_the_first_inconclusive_lock`、`mixed_funding_reopens_the_actual_pre_failure_prefix_and_keeps_later_deposits_separate`
- `a_retained_cut_cannot_use_the_parent_drain_for_its_new_refund`、`same_edge_refund_stays_queued_while_the_earlier_delivery_is_drained`、`lock_projects_storage_separately_and_rejects_a_later_credit`
- `inventory_requires_exact_cut_presence_and_never_relabels_a_legacy_credit_report`、`failure_batch_uses_signed_order_and_rejects_an_overdrawn_hidden_deposit`、`mixed_display_covers_the_first_cut_and_excludes_a_later_deposit`、`mixed_sources_require_the_original_deposits_in_order_and_exclude_later_grants`、Studio `economic_receipt_crosses_publication_without_fabricating_a_payment_hold`

保管者別の履行と帰責の認証、未拘束原資の実引当、全原資の実返還・失効・残余担保の一括処理は未完。未取得だけで不履行を認定しない。専用入金の履歴照合を全額精算に数えない。

### Assignment（R01・02・20〜25・30）

`3f0114e2fb`。RFC-0010 §11。Caseの支払審査前に `prepare_initial_case_checker_v2` から `check_prover_history_v2` を呼び、二つの受理履歴を突合。Caseの各処理直前の在任者、交代の原署名と予約、本人資金、該当契約の先行Rを照合する。退任後も元の受取人を保つ。旧op13には前任者、交代番号、追加目録と閉鎖専用予約を署名する欄がないため、新規受理拒否を維持する。新版Open、交代の新規受理、J口と全口精算は未完。

①は A05・08、B08・10・13、C06、D08・11。 `same_daa_case_order_preserves_the_predecessor_until_the_actual_handover`、`accepted_tenures_preserve_empty_intervals_and_do_not_consume_a_successors_first_case_event`、`historical_prover_prefix_allows_later_retirement_but_never_another_lease_or_signer`。同じDAAの交代でも元の受理順が必要。空任期も復元し、別人・別leaseなら保留。

### Final準備、期限掃引、GC2信用とMOE3報酬（R03・04）

`3116058bf0`。RFC-0001 §11.7.1。テンプレートと本ブロックのFinal準備では既予約のtrigger・ALL・Originalを一度継承し、追加検査だけをブロックに計上する。掃引は各Claimで公開窓の2票、Work、信用の計画を同じ選択状態で検査し、元の書込順でterminal・windowの一致を再確認。MOE3報酬の親、現在状態、確認者の検査量も合算する。保留時は消費済み検査量を戻さない。MOE3準備時の可変長の履歴探索と見積り、全profileの容量と複合操作の網羅は未確認。

①は A13、B05・12・14、D07・11。 `preparation_inherits_the_source_subtotal_once_and_holds_debits_for_the_fold`、`reward_parent_and_current_state_share_the_limit_with_all_confirmers`、`window_then_work_and_nested_credit_use_the_same_operation_not_the_next_claim`、`final_reads_share_a_checked_pair_only_on_one_immutable_route`、`a_checked_window_never_upgrades_without_retained_work_or_survives_replacement`、`planned_credit_requires_the_exact_written_terminal_and_window`。同じ窓だけで完全なWorkを代替しない。別枝や再試行時の検査省略、複数の確認者による上限超過、別の終端への信用付与を拒否する。

### 停止中の原本再取得（R05・17）

`100ed8b138`。RFC-0001 §11.8.1、0009 §§15.6〜7。通知の保存意図だけ残る場合、空ファイル、ヘッダ途中の停止を通常の停止監視と承認済み起動時に扱う。独立保全先の全包が保存意図・既存部分と一致し、元の選択枝、既払、審査時の承認内容を照合できた場合に保存を再開する。元ヘッダが既にあれば当該枝を優先。配布版が進んでも停止所有者の記録を読み出せる。通知原因と保全喪失の解消、発効profile、独立承認、全writer切替が揃うまで署名・支払を停止する。

①は A12・13、B08・12、D07・10・11。 `stopped_reader_reacquires_the_complete_notice_before_its_local_header_survived`、`a_complete_local_header_always_selects_the_original_branch_for_a_body_only_retry`、`advancing_distribution_keeps_the_exact_interrupted_custody_owner_readable_but_stopped`。別の原本や保存意図の欠落を推定で埋めない。原本の復元だけでは解除しない。

### 静的確認と引継ぎ

[99行](t13-implementation-finish92.md)の21行を追補。実装確認77、要修正19、検証のみR66、承認・外部入力待ちR19・R63。[全20 RFCと担当5本の780 ID](t13-recovery-closure-matrix.md)と[全46項目](t13-recovery-closure-drill.md)は参照とIDを照合。完了判定と実測は未取得。[合成API](t13-recovery-closure-api.md)は3件完了、5件は共通予約上限で送信前に停止。独立監査は別判定。

累積の構文確認はLLMarket `dd1427441d` 以降のRust 785、Python 40、TOML 7、lock 1、JSON 3、復元専用枝 `5665d4a95e` 以降のRust 21、Studio `4ea180a` 以降のRust 29、TS/TSX 28。差分検査、統合先LLMarket `ae40e06ac5`、Studio `9f81758` への仮マージ成功。復元専用枝と実装枝の仮マージ結果は実装枝のtreeと同じ。④基準 `1196ed0017` は双方の履歴に存在。公開設定、T12移行、実マージ、push、配備は変更対象外。

<a id="handoff161"></a>
## 161　供給者の担保と手数料、交代目録、受賞準備、書込再開

T13新規Genesis。LLMarket実装 `ed32a225f9`、復元専用枝 `84193b6da2`、Studio `85cf2c8`（前回から変更なし）。①に型検査・ビルドと以下の回帰実行を引き継ぐ。実動・DB操作・署名・公開操作は行っていない。

### Courtと資料供給（R06〜10・13・14・26）

RFC-0009 §§15.1・15.5、0012 §12。実装 `2ad183a429`、復元 `477f34e917`。GC2CRT03の供給者について、DAAの期限掃引が選択RateClockのLを観測する前に担保と現手数料2入力を解放し得た。元のDAA期限を保留表に残し、最初のL観測時に当該供給者だけを再検査する。まだDAA期限前なら元の予定を維持し、他の未決責任があれば保留を継続する。未応答は個別の終端記録で照合し、不履行と推定しない。既存のBMR1、手数料割当、選択履歴の差分を利用し、新しい支出権限を作らない。

①は A05・08、B09〜11・13、C06、D08・11。 `supplier_schedule_retains_one_original_retry_until_both_cuts`、`supplier_release_replays_height_first_lock_first_and_coincident_cuts`、既存の `response_handoff_reopens_the_prior_pair_fees_and_release_on_the_same_edge`、`contested_expiry_retains_the_lot_and_other_releases_continue`。DAA先行、L先行、同時飛越と別件保留を分け、予定と保留の重複、元期限違い、片方だけの解除を拒否すること。撤回・再適用、再起動、Pruned／Archival復元で担当者、lot、2入力、残額と再試行位置が一致すること。個別の保管役務成立、供給障害と事件の対応、全原資の未払い・返金の実支払は引き続き要修正。

### Assignment（R01・02・20〜25・30）

`559a86e39a`。RFC-0010 §11。Openと復元の見積で閉鎖分を先に確保。交代目録の未充填分、重複、保管と二回の再読、本人資金の実出力と上限を照合。現行r1の予約は縮小しない。新版の署名対象と搬送形式の割当は未確認。現行受付と新版の後継準備・初回保存の版条件は別で、交代の受付からJ口支払・全口精算への接続は未完。

①は A05・08、B08・10・13、C06、D08・11。 `dedicated_assignment_storage_precedes_ordinary_history_and_preserves_both_reads`、`fixed_inventory_checks_the_unfilled_suffix_without_charging_the_poster_twice`、`personal_funding_requires_a_positive_output_to_the_exact_registered_payer`、`fixed_metadata_close_reprices_each_original_before_deducting_paid_units`。容量不足、別順序、同長の異なる資料、本人以外とゼロ額を拒否し、旧担当への二重計上がないこと。

### 認可上限（R03・04）

`8b1d776174`。source宣言とMOE3受賞準備の費用を通常候補・テンプレート・再生で合算。同じ親・root・DAAのページ再開時だけ前の合計を引き継ぎ、履歴アンカーのキャッシュ有無で料金を変えない。過去ブロック復元の作業量は別に制限。MinimalGC2本人・同方式の確認者・履歴Finalが各2候補の場合は計21検査、151,599 B、84単位。既存上限131,072 Bを超えるため保留。報酬成熟側の合算、旧契約との共存、各搬送種別の最大構成と未価格方式を継続。発効表は変更していない。

①は A13、B05・12・14、D07・11。 `warm_anchor_and_cold_opening_pay_the_same_three_dimensions`、`continued_reward_pages_replay_the_full_prefix_and_keep_award_subtotal`、`detached_restore_does_not_change_candidate_debit_or_clear_refusal`、`metered_minimal_witness_cannot_reset_the_operation_for_a_nested_quote`、`metered_history_only_resumes_an_accounted_page_at_the_exact_parent_root_and_daa`、`release_accounts_for_minimal_source_confirmer_and_historical_final`。再生・再編・IBD後も同じ費用と拒否条件を維持し、別親への引継ぎを拒否すること。

### 独立復旧（R05・17）

`8c731207e2`。通常起動時は履歴検査、同期昇格時は旧世代退役と管理台帳再読の後に実体DBを照合。選択tip・世代・import epochを再試行と最終マーカーの排他下でも照合し、不一致中は書込を許可しない。停止原因の解消・独立承認・支払原本確認と全writerの復帰は残る。

①は A12・13、B08・12、D07・10・11。 `writer_publication_waits_for_retirement_and_the_exact_reopened_management_image`、`selected_read_rejects_import_turnover_during_the_same_generation`、`changed_selection_before_unlock_never_grants_a_local_or_companion_writer`。旧DB退役前、同世代内のimport変更、解放直前の選択変更でローカル・付随writerともに停止すること。

### 静的確認と引継ぎ

[99行](t13-implementation-finish92.md)の21行に追記。実装確認77、要修正19、検証のみR66、承認・外部入力待ちR19・R63。全20 RFC・担当5本780 ID・46試験IDの台帳件数を照合。実測と合格は未判定。[合成API](t13-recovery-closure-api.md)は5件完了、3件は共通予約上限で送信前停止。独立監査は別途必要。

累積の構文検査はLLMarket Rust 788、Python 40、TOML 7、lock 1、JSON 3、復元専用枝 Rust 26、Studio Rust 29、TS/TSX 28。統合先更新後の仮マージで復旧側の3ファイルに競合があり、実装側 `baa89a000c`・`ed32a225f9`、復元側 `a3b99c7956`・`84193b6da2` で解消。差分検査と統合先LLMarket `08199a80af`・Studio `85cf2c8` への再仮マージ成功。復旧側を実装側へ仮マージしたtreeも実装側と一致。④基準 `1196ed0017` を確認。T12移行、実マージ、push、配備、公開発効は対象外。

<a id="handoff162"></a>
## 162　分割反証の初回回収、交代後の残高、成熟と復旧履歴

T13新規Genesis。LLMarket実装枝 `3c861e0831`、復元専用枝 `84193b6da2`、Studio `85cf2c8`。GC2CRT03の受理・選択台帳は実装枝に存在し、今回の変更は同枝。復元専用枝とStudioは変更なし。①の統合修正 `d4de779907`、`9bee240699` を `4d49f0529b`、`119e0e606d` で反映した。以下の回帰は①の実行対象。型検査・ビルド・実動未実施。

### Courtと資料供給（R06〜10・13・14・26）

RFC-0009 §15、0012 §§5・10・12。`3c861e0831`。選択親と認証済み入力から分割申立を裁定し、直接裁定が既に成立したClaimを除き、最終partの受理順で最初の計算反証を認定・成熟前にBMR1へ渡す。元のMiner・Panel契約と既存C1の対象署名者を区別。同一profileで先行停止を保持。独自のFIRST_NOTICEを作らず、P2の署名済み保管期限を維持。入力原本は初回の拘束入力または継続の通常入力。選択時計、親、元の台帳、予約とcommitmentを照合して同じ差分で書き込み、必須履歴不足は保留。受取資格は元の申立人と指定先をともに要求する。署名、独立性、事前commitとrevealは既存の条件を維持。

①は A05・08、B09〜11・13、C06、D08・11。`paid_refutation_reopens_the_locked_first_input_and_the_ordinary_continuation`、`paid_replay_requires_one_fresh_ordered_filing_disclosure_and_ruling`、`gc2_fault_journal_and_restore_keep_the_complete_first_cause`、`gc2_p2_two_signed_positions_collect_once_and_leave_an_unsigned_lot_intact_across_replay`。入力の差替え、申立・負担者・裁定の欠落、置換、逆順、重複を拒否すること。通常会期では直接裁定と分割の同時成立、同じprofileの複数Claim、費用負担者と申立人の相違、証拠不足、撤回・再適用・再起動・両IBDで、最初の原因と各lotの実回収、留保、burn、支払先を比較すること。この組合せの実証は未了。発効表を追加していない。個別提供者の保管実績、引継ぎ、返金から実UTXOまでの全口照合は残る。

### Assignment（R01・02・20〜25・30）

RFC-0010 §11。`746cd5e002`。A・Cの後続支払後も本人、署名、元契約、拘束額、費目別の留保・既払・返還・破棄を照合。A・C・Jの精算済み本体に同じ保存則を適用。r1の署名対象に新版の閉鎖専用枠と交代目録はなく、新版の受付から全口支払は未接続。

①は A05・08、B08・10・13、C06、D08・11。`later_poster_debit_preserves_every_earned_and_returned_tranche`、`expired_poster_refund_replays_both_legs_and_the_same_selected_cursor`、`archived_case_debit_requires_both_selected_receipts_even_after_a_later_spend`。費目間相殺、既払を伴わない留保解除、全額返還後の継続出力、片側の領収欠落を拒否すること。

### 認可上限（R03・04）

`573d49f847`。候補処理の認可実額をMOE3成熟・GC2確認に引き継ぐ。親と候補を別に照合し、同じ候補の採用済みWorkだけ再利用。①は A13、B05・12・14、D07・11。`maturity_inherits_every_fold_operation_and_replays_the_same_anchor_cost`、`refused_fold_keeps_the_original_prefix_and_unmetered_maturity_stays_legacy`、`confirmation_reopens_each_view_once_and_retires_the_inner_pair_before_retry`、`overlapping_page_reuses_only_a_still_counted_positive_work_key`、`partial_source_debit_is_atomic_and_preserves_actual_utxo_attributes`。上限超過時にUTXOとMuHashを変更しないこと。GC2最大訪問数とCPU見積、保存差分のみからの再生時の同額性、v4と支払対象の境界は未完。

### 独立復旧（R05・17）

`083550a90e`。後続の書出し撤回後も最後の既払位置まで承認済み原本を再照合し、未承認案は戻さない。①は A12・13、B08・12、D07・10・11。`detached_export_replays_through_the_last_paid_edge_and_keeps_every_original_receipt`、`independent_recoveries_must_agree_on_every_shared_protected_payment_point`。共有支払位置の不一致や欠落は停止、正しい原本での再開後に重複支払なし。通知・保管義務の解除根拠、独立承認後の全writer復帰は未完。

### 静的確認と引継ぎ

[99行](t13-implementation-finish92.md)の21行を追補。実装確認77、要修正19、検証のみR66、承認・外部入力待ちR19・R63。20 RFC、担当5本780 ID、46試験IDの収録を照合。試験結果は未判定。[合成API](t13-recovery-closure-api.md)は4件完了、共通予約上限で4件未送信。独立監査は別途必要。

累積の構文検査はLLMarket Rust 793、Python 40、TOML 7、lock 1、JSON 3、復元専用枝 Rust 26、Studio Rust 29、TS/TSX 28。差分検査と統合先LLMarket `9bee240699`・Studio `85cf2c8` への仮マージで競合なし。復元専用枝を実装枝へ仮マージしたtreeも実装枝と一致。④基準 `1196ed0017` を確認。T12移行・実マージ・push・公開操作なし。

<a id="handoff163"></a>
## 163　既存の条件付きUTXOと原資単位の精算

対象はT13新規Genesis。仕様枝 `codex/t13-conditional-utxo-docs` の `83235aedc0`、`49dc5e5744`、§13.5追補 `180d88c9e6`。同枝の計画・引継ぎ全文、RFC-0012 §13、ADR-0012、RFC-0009 §15.5、RFC-0010 §11を参照。今回の指示で実装・回帰まで進めた。起点は第162回 `0be1a41bc9`、Studio `85cf2c8`。159〜162回の処理と旧契約を維持。

### 実装範囲と再利用

| 対象・コミット | 受付、根拠と消費先 | 保存・再編、保留と再開 |
|---|---|---|
| R01・02・21・22・23・25・30　`9e14ed3b05` | AはAssignmentSpendPlanV2とassignment_funding_locks_v2、Cはpositive_case_funding_locks_v2とCase受領順、各Jはassignment_prover_funding_locks_v2。署名済み元契約の原outpointから現入力0、実拘束額、本人script、受取人、個別額、継続一口、本人返金、外部手数料を検査。先行R・R2は旧契約の専用条件を保持し、Full明細は支払済み役務を除外、本人返金を一つの出力に集約。 | check_utxo_settlements_v2、check_case_source_utxo_settlements_v2の既存支出・差分を利用。aux140で義務ID、消費入力、額、DAAを照合。旧Aの総手数料とFullの外部負担を区別。両journalと当時の入力が揃うまで閉鎖せず、原本の回復後に再照合。 |
| R20・24　`13d60bb8db` | 未消費AとCaseで交代・取消・失効直前の在任、本人登録鍵、予約、実出力、op13前の物理位置とUseを再読。交代取引内の作業開始を拒否。固定目録と最初の見積を実測に突合。 | 交代前の役務と責任を元世代に残す。後任の署名や現残高では補完しない。閉鎖予約と原目録を欠くr1から新版Fullへ進めない。 |
| R07・09・10・13・14・26　`9e14ed3b05` `35dad3e0aa` | 最初の受理済みpart、実際の専用入金、占有burn、提供・裁定・返金の対象額と既払coinbase、待ち行列、保管者別留保を同じ選択位置で突合。公開失敗時の進行中uploadも元時計で扱う。専用処理で確定した債権は一般返金から除外。 | CourtPaymentAuditV3の逆走、選択親の支払明細、原世代と失敗時点を使用。原本の欠損では供給障害を認定しない。未署名の保管留保は解放しない。原本取得後に同じ位置から再計算。 |
| 担保・個別Slash　`24cf4ecbba` | 違反、原契約、責任lot、開始sequence、上限、実回収と分配を既存RecoveryReceiptで検査。役務、署名席、個別Workの作成、立証者への全額割当又は失権、復元で同じ留保額を検査。§12対象は40%切捨て、旧契約の比率と丸めは元契約に従う。 | 担保減額と立証者の収入を区別。待ち、割当、失権は排他。実払は既存の収入・coinbase証跡を再確認。未発行枠、収録枠、検査枠は通貨化しない。 |
| RPC・SDK・CLI `e6c02d3fdd`、Studio `1f4e610` | 原資ごとの実払と待ち、占有burn、配信、裁定、本人返金、未決・終了時の保管金を照合。表示外の各原資も最低1回の配信と占有費を要する。SDKは署名順で33件目も再計算。 | 同額別原資への付替え、前の観測時点への遡及、同一原資の再掲を拒否。原本不足は確認保留。支払後の出力消費で再送しない。現UTXOだけで支払確定や後続支出を推定しない。 |
| R03・04　`5f1c611b52` | 元の登録Genesisと受付DAAが該当するGC2の成熟確認。上限2d+1のうち最終確認にdを確保し、保存ヒント再訪と新規候補はd+1以内。重複も加算。 | checkpoint、snapshot、支払証明と見積も同じ境界。既発行の同一親・同一Claimの照合だけを再利用。旧契約・発行前Finalの制限を遡及変更しない。 |
| R05・17　`00fd8d2c6b` | 独立承認時と復旧後の確定区間、選択支払、拘束と保管原本を再検査。 | 同じ先端でも確定位置・実行・認証索引や拘束の変化でwriterを停止。再起動・昇格後も承認原本と再照合し、不足時は復帰しない。公開搬送権限を追加しない。 |

共通化前はA・Cの現入力と出力、手数料、履歴の一回印、Fullの配分・支出行・終了残高、Courtの失敗時点・担保の留保確認に別の計算があった。今回、既存のnative精算に副作用のない原資単位の検査を追加。Fullは4費目の算定を一か所に、専用入金はPriorの生成を一か所に、担保の4つの記録入口は同じ記録処理に集約。通貨・出資者・口別に、拘束入力から実払、本人返金、実burnを控除した額だけ継続し、未払債権はその内数とする。一般Courtの裁定は支出を発生させない。新規UTXO種別、DB・wire・署名形式、残高台帳、VMの追加なし。

### ①が同じ固定候補で実行する回帰

- A05・08、B08・10・13、C06、D08・11。 `partial_debit_and_final_refund_use_only_the_remaining_source`、`selected_assignment_cursor_cannot_reappear_as_fee_or_change`、`closure_preserves_each_source_and_does_not_reopen_paid_units`、`independent_full_slots_share_ordinals_but_keep_original_amounts_on_detach`。100から40を支払うと継続60。既払を再計上せず残りから12、本人45、burn3でゼロ。これは算術例で、Fullの未承認burnは拒否。3口の6順、同一受取人、出力順・宛先・配分だけの変更、接尾撤回と再適用を照合。
- 同上。 `joined_prover_requires_the_previous_physical_control_after_case_binding`、`unused_close_and_replacement_reopen_the_same_incumbent_before_retirement`、`assignment_start_must_be_strictly_outside_the_handover_transaction`、`fixed_metadata_close_reprices_each_original_before_deducting_paid_units`。交代後も前任の在任と既得分が一致。同一取引内の重複と不完全な交代を拒否。
- A05・08、B09〜11・13、C06、D08・11。 `paid_credit_replaces_its_reservation_without_releasing_storage`、`failure_requires_exact_prior_drains_and_preserves_unproved_storage_at_source`、`dedicated_service_cannot_appear_again_as_general_refund_or_payment`、`reverse_audit_preserves_an_open_hold_and_rejects_duplicate_source`、`reverse_audit_separates_pending_from_paid_across_shared_reused_rows`。原資30、既払5、待ち10、burn10、留保5。留保を別返金に使わず、片側欠落時は停止。 `lot_reserve_is_exclusive_before_and_after_the_selected_distribution`、`timely_post_final_filing_collects_both_retained_lots_once` で実回収13なら当初burn8、留保5。二度目の割当、部分失権と支払の併用、上限超過を拒否。
- B08〜14、C06、D07・08・10・11。 `source_view_preserves_both_columns_and_the_legacy_reader_rejects_it`、`hidden_later_delivery_cannot_be_counted_in_an_earlier_cut`、`selected_source_breakdown_cannot_swap_equal_deposits_or_include_reserved_storage`、`hidden_source_keeps_its_own_burn_reserve_and_new_credit`、`matching_material_totals_cannot_confirm_hidden_sources_providers_or_recoveries`、Studio `omitted_rows_have_bounded_balances_and_no_proof_of_payment`。同一受取人、33件超、払出後の後続支出、別枝の受領書、原本欠落を含め、支払済みと未確認を区別。
- A13、B05・12・14、D07・11。 `gc2_original_cut_reserves_the_final_gate_and_keeps_legacy_storage_limits`、`monetary_resume_counts_duplicate_hints_and_never_skips_the_next_row`、`prior_gc2_nomination_cannot_cross_a_parent_or_claim_boundary`。上限直前と超過後の再開位置、親変更時の再算定を比較。
- A12・13、B08・12、D07・10・11。 `reopening_requires_the_protected_anchor_in_the_current_confirmed_prefix_even_after_reorg`、`installed_recovery_requires_the_exact_virtual_binding_even_at_the_same_tip`。同一先端で索引だけを差し替えても停止。承認済み履歴を復元してから支払の重複なしで再開。

[全46項目の試験手順と証跡先](t13-recovery-closure-drill.md)を同一会期で使用。 `5ca9367379` の scripts/drills/tests/test_devnet_verification.py は99行の影響列と全46件の試験計画を突合し、各IDで証跡のない合格を拒否する台帳回帰。実機試験は全行未判定。各精算で受付直前、部分支出後、全額終端、後続支出後の元ID・現入力、取引位置、受取人、全費目、aux140、責任lot、原期限、履行原本とstate rootを保存。再起動、逆順detach、同一枝redo、別枝切替、Pruned／Archival IBD後に同じ選択位置を比較。欠落時は再取得し同一位置で再判定。旧版再生と新版の未発効拒否を別記する。

### 未解決と統合

[99行](t13-implementation-finish92.md)の重点15行、認可と復旧4行、関連R06・08を追補。実装確認77、要修正19、検証のみR66、承認・外部入力待ちR19・63。設計・部分実装だけで判定を変更していない。

- R01系9行。r1（2,1）のOpenには前任、次ordinal、固定目録と専用閉鎖予約の署名対象が不足。新版Openから交代、全J、全役務の原本、Full実支出まで未接続。現行署名の読み替えや任意の版番号で開通しない。
- R06系6行。供給障害の帰責、保管者別の履行・実引当、未拘束分の証明、両期限にまたがる残責任と返還・失効を全経路で同時保存する処理が残る。混在契約で両時計を証明できない新規登録は拒否。候補は既存の署名対象と予約に必要な目録、世代、原資対応を版別に結び付ける方式。符号化、認証範囲、最大Massと閉鎖枠は採択原本との対応が必要。新wire・DB作り直しは選択していない。
- R03・04は全搬送元の署名、過去資格と内部再検査の最大実額、R05・17は全writerの通知・保管・解除の原本と独立承認後の一斉復帰が残る。未承認の発効リスト、Genesis、QF1 REVIEW_HOLD、MWA1は変更していない。
- 差分はLLMarket 53ファイル +1143/-344、Studio 2ファイル +18/-6（本体・回帰、文書除外）。うち共通精算・担保の3コミットは27ファイル +391/-225。計画の追加2〜4人日、対象回帰込み3〜6人日は見積で実績ではない。新版接続等は既存計画の別枠8〜16人日。形式の大幅変更を伴う場合は当該部分を別見積とする。
- 累積構文確認はLLMarket Rust 802、Python 40、TOML 7、lock 1、JSON 3、復元枝Rust 26、Studio Rust 29・TS/TSX 28。差分検査、20 RFC、重点5本780 ID、99行・46 IDの照合。型検査、ビルド、試験実行、独立監査、資源・性能実測は①。[合成API記録](t13-recovery-closure-api.md)は主担当2件完了、子担当6件は共通予約上限で未送信。
- ①は統合LLMarket `ca96a3ba7f` へ実装枝と仕様枝、Studio `85cf2c8` へStudio実装枝を統合する。両統合先および仕様枝との仮マージは競合なし。復元枝 `84193b6da2` は統合先の祖先。実装枝と復元枝だけを直接仮マージすると両枝で独自追加した upload/deposit.rs と upload/funding.rs が競合する。①の統合順では両ファイルとも実装枝の内容と一致し、復元枝の重複取込は不要。実マージ、T12移行、push、公開署名、実資金操作、配備なし。

<a id="handoff164"></a>
## 164　T13のネイティブ市場と条件付き精算

指定版 `codex/t13-conditional-utxo-docs` の `f5e37379f0`、t13-native-market-instructions.md、RFC-0016 §11.9、ADR-0016、RFC-0012 §13で照合。通常のLMCと実受領はUTXO、Court・Bond・役務・Slashは既存条件付き原資、市場は既存の所有者別Native Account。後続 `6261f0c428` の§5.1採掘報酬直接付与は今回の売買とは別の変更であり、ここでは受賞時の配分先を変更していない。

### 既存のまま使う経路

- M01・S12。統合 `9bee240699` の virtual_processor/utxo_validation/market_exit.rs の BodyOrders::inspect から moe3_order.rs の accepted_for_market と buy_deposit を通る。native署名者、Genesis、発効、nonce、期限、注文用の実入金を確認。reserve_funded_buys を通った入金出力だけを utxo_validation.rs で mergeset_diff と multiset_hash から除く。ExitGate は暫定分の用途を制限し、CLIの Funding::selectable は未成熟・担保・役務予約を外す。
- M02・M04・R27。wallet_position と reserved_wallet_atoms を使用。batch の prepare_limit、reservations の plan_execution と apply、venue の continuous::execute で所有者・モデル別に予約し、上場と連続板の時間順、実reserveと手数料、burn、MDC-24、EXECの枠を維持。売り予約済み分を再控除しない。市場の全板を一括して消費しない。
- M03。finish_release の credit・refund と SellerLeg::queue の支払元を区別。返金は原注文、売却代金は元の約定群・モデル・所有者等を結び付けた既存キーで追う。市場journal、check_refund_snapshot、check_market_checkpoint_v1 と payout_restore の順序付き支払・undo/redoを維持。待機額は自由残高に足さない。受領済み出力を後で使っても支払原本は残す。
- C03・C04・S13。Studio の PositionPanel → orderArguments → native CLI の PositionLimit／PositionCancel → review_nonce_order と funding::plan → build_moe3_order_tx。Borsh wRPCで照会し、原支払の比較は SDK の read_order_payment_review と RPC の compare_order_credits を使用。通常注文にEVM署名、Gas、EVM RPC、bridgeは不要。別のEVM取引の検証や外部履行のGuardedLedgerと認証済み提供者の照合は維持。

### 修正と回帰

- LLMarket `0c547d961f`。RPC提供側 refund_payment::read と読取側 refund_progress::check_payment の2か所を Position::coinbase_output_index に集約。支払列全体と順位、末尾または正の収録報奨1件だけが続くこと、その宛先とcoinbase payloadを照合。報奨額は合意側が検査。同じ列が複数なら未確定。従来の出力配列用APIも維持。回帰は `selected_market_drain_excludes_ordinary_outputs_and_binds_the_optional_bounty`、`only_one_whole_drain_can_assign_equal_refund_outputs`、`refund_output_needs_the_first_accepted_coinbase_on_the_current_branch`、`payout_restore_uses_ordered_drain_not_later_credit_or_one_identical_output`。
- LLMarket `12164a8f08`。Walletの市場参照と支払追跡で matches_position を共有。先端だけでは判断せず、設定・発効予定・取込世代・隔離会期の識別子が一致した応答だけを使用。対象は `same_sink_and_epoch_do_not_identify_the_market_rules_or_isolated_session`、`replacement_payment_checkpoints_follow_the_outer_wallet_publication`、`wallet_status_requires_the_import_identity_used_by_the_live_sample`。
- LLMarket `d285d66b40`、Studio `cd09354`・`28ab79e`。SDKはSafetyStopとnonce上限で新規売却可能枠をnullにし、保有・予約は残す。Studioは照合不足・片側注文欠落・旧取消の売買側不明を未確認とし、保存済みの支払比較点を置換しない。対象は `safety_stop_and_exhausted_nonce_withhold_new_sell_capacity_without_zeroing_holdings`、Studioの「holdings keep 128-bit atoms, wallet and reserved sales distinct」「partial sale comparisons cannot replace the last complete pair of order credits」「two order shares use one credited output and one owner fee on the same publication」。
- R14・26。LLMarket `630116b3a9` は回帰だけを拡張。同一裁定の同一所有者でも原資とlotの異なる13・10を個別に回収し、各90から各2の責任を残し75・78を解除する。回収IDの重用・片方の欠落は拒否。既存の read_selected と check_batch、受付時の契約別配分を維持。対象は `an_omitted_reused_or_foreign_debit_cannot_close_a_bond_batch`、`partial_debit_and_final_refund_use_only_the_remaining_source`、`dedicated_service_cannot_appear_again_as_general_refund_or_payment`、`lot_reserve_is_exclusive_before_and_after_the_selected_distribution`。この回帰で不成功精算全体を完了にはしない。
- 既存の注文回帰は `batch_signed_orders_require_activation_and_buy_deposit`、`exact_funding_builds_one_signed_buy_deposit_without_change`、`unreserved_buy_does_not_spend_inputs_collect_fees_or_contribute_to_the_multiset`、`selected_orders_reserve_cancel_close_and_replay`、`rolling_orders_reserve_cancel_close_and_replay`、`native_last_round_partial_fifo_restart_and_boundary_reorg`、`cross_market_and_cancel_do_not_net_unsettled_income`。
- 既存の支払・復元回帰は `equal_daa_and_move_leave_two_seller_rows_across_a_full_payout_prefix`、`funded_refund_waits_at_the_cap_then_pays_once_and_reverts`、`tx06_native_two_market_suffix_reverts_prices_allowance_nonce_and_payout`、`payout_restore_reaccepts_at_new_child_daa_only_after_undo`、`payout_restore_rejects_incomplete_install_and_joint_diff_table_corruption`、`t13_replay_both_directions_and_book_share_one_atomic_budget`。①は[同一会期の46行と追加手順](t13-recovery-closure-drill.md#native164)を使用。D07の独立検査を省かない。

### 統合と未判定

前回からの本体・回帰はLLMarket `7cc31bf4e7..630116b3a9` 8ファイル +167/-18、Studio `1f4e610..28ab79e` 4ファイル +43/-6。新規台帳、鍵、DB、wire、合意の変更なし。指定市場で大規模な変更を要する項目は未検出。累積構文確認はLLMarket Rust 805、Python 40、TOML 7、lock 1、JSON 3、復元枝Rust 26、Studio Rust 29・TS/TSX 29。[合成API](t13-recovery-closure-api.md)は1件完了、7件は共通予約上限で未送信。型検査・ビルド・試験実行と実証は①。実動合格の判定はない。

[99行](t13-implementation-finish92.md)の11行を追補し、実装確認77・要修正19・検証のみR66・外部待ちR19とR63。前節のR01系9件、R06系6件、R03・04の認可上限、R05・17の独立復旧は継続。公開発効、実資金操作、配備、pushなし。①は前節の順でLLMarket `ca96a3ba7f` とStudio `85cf2c8` に各実装枝を統合。仕様指定版と後続版、両統合先との仮マージで競合なし。復元枝は統合済みで重複取込不要。

<a id="handoff165"></a>
## 165　Courtの合算支払と保管留保

[第164回の市場・実受領の変更と試験手順](#handoff164)に加え、RFC-0012 §13、RFC-0009 §15の役務費を再照合。対象は[99行](t13-implementation-finish92.md)のR07・09・10・13・14・26。原資の移動、支払先、支払順、署名、旧契約の配分、保存形式は変更していない。

- LLMarket `e85afb05af`。不成功時の選択履歴を検算する check_gc2_court_failure_history_v3 → gc2_court_service_priors_v3 で、待機行と支払済み行の原資別加算2か所を ServiceCash::attribute に集約。実額不足や末尾の累積超過を1行分すべて先に調べる。成功後に該当持分だけを加算し旧キューを除く。残る他契約分は計上しない。前方照合は読取用で、独立した支出権を作らない。従来もエラー時に作業状態全体を破棄しており、永続残高の誤払いが発生したとの判定ではない。
- LLMarket `a1131f3cb2`。ServiceBalance::retained と checked_due の共通検査を、専用入金からの算定、予約・enqueue・再生の visit、通常の gc2_court_restore_selected → CourtPaymentAuditV3::register、公開不成立時の AtCut::check に接続。既存の conditional::remaining で原入金から役務・返金の確定額と占有burnを控除。ゼロ返金も終端印とし、進行中の拘束と終端後の保管留保を混在させない。同値の旧行を再利用するときも検査する。独立の逆向き監査・実coinbaseとの照合は維持。

①は[全46行](t13-recovery-closure-drill.md#native164)のA05・08、B08〜11・13、C06、D08・11で、旧世代分と同一宛先の後継分、支払と再予約の順、部分返金、未履行未確定の留保を、選択更新、撤回、再起動と両IBDで照合する。

- `a_shared_service_row_cannot_partially_credit_equal_claims_or_overflow_the_last_source`、`attributed_drain_only_counts_the_original_sources_before_same_key_reuse`。5の1出力で5の2債務を消さない。3と5に対する7は不成立で元の待機分を維持し、8で両方を一度だけ計上。累積超過時に先頭だけ加算しない。
- `selected_service_credits_merge_once_then_drain_and_restore_with_the_parent`、`service_credit_requires_the_original_prefix_and_preserves_the_occupation_burn`、`a_recipient_credit_and_refund_cannot_wrap_or_count_a_hold_twice`。同じ待機22を別原資に重ねず、終端額の1を旧拘束に付け替えた行は合計一致でも拒否。
- `first_failure_reopens_each_deposit_before_later_refunds_and_drains`、`reverse_audit_separates_pending_from_paid_across_shared_reused_rows`。後続の支払を以前の時点に戻さない。供給障害、保管履行・費用の認証、未拘束分、原期限ごとの残責任と実返還を全件確定する作業は残る。

追加差分は4ファイル +85/-39。第164回からの本体・回帰合計はLLMarket 12ファイル +252/-57、Studio 4ファイル +43/-6。構文確認は前節と同じ対象を再確認。[合成API](t13-recovery-closure-api.md)は実装案1件完了、レビュー1件は予約上限で未送信。統合先はLLMarket `0489320834` に更新、Studio `85cf2c8`。両統合先と仕様枝の仮マージに競合なし。統合側の先行テスト結果を今回の候補に流用しない。実装確認77、要修正19、検証のみ1、外部入力待ち2。型検査、ビルド、対象回帰実行、実動判定は①。

<a id="handoff166"></a>
## 166　登録Walletへの採掘POSITION直接付与

仕様枝 `6261f0c428` の追加指示全文、RFC-0016 §5.1・§11.9、RFC-0001のnative市場認可、ADR-0016とRFC-0015・0019・0020の追補を適用した。T13新規Genesis向けの実装候補。T12の移行、公開発効、Genesis承認、配備、実資金操作は含めない。

| 対象 | コミット | 通常経路と境界 |
|---|---|---|
| 受付版 | LLMarket `885064acd5`、`bf77736578` | 直接付与の版番号は実装で8を選択。Minimal記述子と市場ファイルの両方に明記する。既存v7の意味とIDを維持。外側だけの変更、異なる板、元P2のEXEC annex欠落は拒否。公開側は承認済みT13 Genesisに限定。承認値は未設定。 |
| 受取人 | `885064acd5` | fast_jobs の受付時原本と既存の契約ID行、OriginalのEXEC、選択Finalの完全長attemptとwork、元Claim・Ticket・モデル・各Bond・予約・受取条件を再照合。登録時の64バイトpayoutとJobのbeneficiaryを照合し、現任者・申請者・手数料支払者に置換しない。未取得原本は選択履歴の再取得後、同じ親と元の期限で再判定。不一致のまま別口に振り替えない。 |
| 精算と復元 | `885064acd5` | 既存の受賞、成熟、責任解除、失権、購入判定を保ち、購入成立時だけ5か所の呼出元から install_market を使用。成熟候補と適用の加算検査も共通化。旧契約はMOE3p、新版はMOE3h。実原資・永久LP・在庫・holder・配分は同じjournal。LPの既存固定長digestに新版だけ契約・Job・Claim・Ticket・受取人を追加。再生は各LP直後のpoolと該当口の更新前後を比較。後続売却後の現在残高を支払証明に使わない。 |
| 表示と計測 | `6a1e02d39e`、`dddff1f24c`、Studio `1013f81` | 既存Moe3Award RPCとSDK holdingsのpositionDestination、positionRecipient。元配分と現在の売却可能量を分離。登録確認、CLI後続Job、Studioの照会先・受取先、代理権の表示を区別。Walletは既存の所有者別読取を再利用。単独精算の検査ではWallet増分、Bond残高不変、nonce不変、復元先も比較。同一ブロック内の他注文・複数配分は個別deltaで確認する。 |
| 売却認可 | `805f0f5d41` | 既存Order::accepted_for_market → authenticated_first_payer_keyを再使用。通常Wallet入力のML-DSA-87、全体署名、本人payload、費用・nonce・予約と暫定決済の制限を維持。Account／EVMのFalcon、独立復旧、役務認可に変更なし。 |

隔離版の追加保存量は既存Job契約行の163バイト／対象Job。事前見積・書込・復元に同じ条件を使用。直接付与で中間Transfer、署名、手数料、注文nonceの消費を作らない。新しい資産台帳・口座・鍵・DB移行なし。旧LPのハッシュ入力は変更せず、新版も保存幅は同じ。LLMarket `734c6177c0` からコード・回帰35ファイル +911/−144、Studio `28ab79e` から9ファイル +185/−20。

### ①が同じ固定候補で実行する回帰

- 受付版。旧版とv8を別契約として、同じv8の内外、板、TX、元P2を明示し、親と署名対象の契約不一致を拒否。発効前Jobの後日成熟は旧方式。`listing_v7_rejects_legacy_wrapper_missing_annex_and_rebound_book`、`wrapper_follows_the_explicit_minimal_version_and_exact_pinned_book`、`market_1_minimal_has_a_distinct_envelope_and_cannot_reopen_a_legacy_market`、`public_job_contract_row_follows_original_acceptance_and_survives_reload`。
- 原本と無付与。`wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart`、`wallet_award_requires_the_original_registered_final_beneficiary`、`deferred_fill_or_expiry_preserves_original_fee_and_unplanned_bft`、`worker_forfeiture_burns_d_only_and_preserves_lp_service_fee_and_original_bytes`。原本欠落・宛先差替え・未成熟・失権・購入保留時に増分なし。部品fixtureには署名受付・自然受賞の判定を含めない。
- 配分と再編。`direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`mdc24_issue_position_and_permanent_lp_share_one_reversible_journal`、`permanent_lp_reopens_original_curve_without_turning_receipt_into_balance`。既存10＋3と同一原資の再送で13、別Bondからさらに3で16、第三者初回は3、旧Bondの7は不変。逆順で10・0・7へ戻し、再適用でroot一致。Pythonは scripts/drills/tests/test_paid_award_evidence.py の test_direct_wallet_fill_and_reopen_preserve_nonce_bond_and_original_owner。単独市場更新の比較専用で、旧会期の支払実績を合算しない。
- 注文と表示。`wallet_sell_cancel_and_transfer_require_the_matching_native_fee_input`、`batch_signed_orders_require_activation_and_buy_deposit`、`native_last_round_partial_fifo_restart_and_boundary_reorg`、`order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell`、`direct_position_shows_the_original_recipient_without_selecting_a_legacy_balance`、`a_destination_alone_does_not_mean_a_purchase`、`selected_position_reads_the_retained_wallet_or_only_the_legacy_bond`、`position_scope_keeps_wallet_and_bond_zero_distinct`、`position_balance_must_belong_to_the_registered_award_destination_even_after_sale` と Studio ui/test/position-observation.test.ts。本人入力不足・署名違い・異なる網を拒否。正規の第三者受取を許し、旧Bondの委任をWalletに流用しない。
- [全46項目](t13-recovery-closure-drill.md#position166)の同一会期で自然受賞から中間移転なしの一部売却、残高と約定履歴、Pruned／Archival IBD、LMC受取から次注文まで照合。型検査・ビルド・試験実行は①に残す。

統合候補はLLMarket `2425ee753c` と仕様 `6261f0c428`、Studio `28ab79e`。専用枝 codex/t13-implementation-finish92 上で継続し、既に統合済みの codex/t13-recovery-closure `84193b6da2` は保全。仮マージで競合なし。共通2ファイルでは統合側初回リース事前確認と今回の追加差分の双方を照合。累積差分の構文確認はLLMarket Rust 824、Python 44、TOML 7・lock 1・JSON 3、Studio Rust 30・TS/TSX 30、復旧枝Rust 26。Agent Graphの回答と採否は[利用記録](t13-recovery-closure-api.md)参照。

99行の判定は実装確認77、要修正19、検証のみ1、外部入力待ち2を維持。R01系9件の全口終端と原資、R06系6件の実履行・交代・保管精算、R03・R04の認可上限、R05・R17の復旧は継続。R19独立監査、R63資源実測、R66性能は①が別判定。

<a id="handoff167"></a>
## 167　選択点の実原資と支払履歴、直接付与後の売却

T13新規Genesis。第166回のWallet直接付与と公開未発効の仕様 `6261f0c428` を保全。①は[46行の追加観測](t13-recovery-closure-drill.md#funds167)を同一候補で行う。以下の回帰は作成・静的確認まで。型検査、ビルド、試験、隔離会期、公開操作は行っていない。

### 原資と役務

- R01・02・20〜25・30、LLMarket `585d235911`。通常の再起動、選択履歴再生後、Pruned取込、復旧保存状態の確認で、check_restored_custody_v1 → selected_entry → SelectedFundingV2 の検査を使用。virtual差分から同じ選択点を開く。A・C・退任済みを含む各Jは従来のaux151読取と本人原本を共用し、実入力と復元の金額・本人script・非coinbase検査をlocked_coinに集約した。用途間の重複、受理位置、現在の拘束額と出力DAA、旧出力の消費を照合。aux140の複数支払行は同じ入力を共有できる。閉鎖後も中間の消費済み出力が残っていれば拒否する。照合用の一時索引は元と現outpointのみ。履歴の支払順、署名、債権の適格性は従来の原本検査が担当。DB読取エラーを不履行に変換しない。
- `selected_assignment_coin_requires_the_original_or_exact_paid_continuation_at_the_same_cut`。Aの175から5を支払い170を再拘束。初回印欠落、同額別人、受理DAA違い、同じ高さの別親、元と継続の併存、全額終端後の継続復活を拒否。照会のWouldBlockを保つ。撤回で元に戻す。CとJは `full_case_reopens_equal_price_units_in_accepted_order_and_restores_both_receipts`、`retired_join_posts_worker_fee_and_returns_personal_capital_only_to_the_original_payer`。Cの35から3・3と本人29、Jの20から2と本人18。書込前・書込後・undoの元出力を突合。既存の `bmr1_restore_distinguishes_virtual_exit_from_missing_or_corrupt_utxo` と `bmr1_restore_accepts_reorg_daa_replacement_without_new_principal` も対象。
- R07・09・10・13・14・26、`b4a564f73f`。gc2_court_restore_selected → CourtPaymentAuditV3::include → prepare_cuts → Book::failure_deposits。申立専用の原資ごとに、初回不成功時とロック時の未了数の下限を別に復元し、受理位置と解放を照合。全体の資料込み件数は上流の検算を維持。公開成立後に資料要求だけが未了なら申立の未了印を要求しない。回帰は `retired_filing_at_miss_and_successor_at_lock_keep_separate_reserves_and_pending_counts`、`published_lock_keeps_material_only_failure_out_of_the_filing_book`。
- 残件は交代の原本と既得債権、全口のR・R2・Fullの通常受付と終了枠、保管の履行・不履行原本と実支払、不成立時の原資別終端。RFC-0010 §11.1の未割当wire・署名domainを創設せず、旧op12を新たなFull認可に使わない。既存形式の復元強化にDB変更は不要。新規の署名対象や搬送の割当が必要な部分は旧契約の読取を維持し、採択されるまで新たな支出を保留する。

### 認可と復旧

- R03・04、`a03412955d c7edb73bd5`。Final提出がないCourt準備の原本再検査を加算。最小審査は同一準備の実予約列に一致した検査に一度だけ充当。UTXO競合確認も独立に計上し、Manifest厳密再生は同じ候補の断片分を継承。テンプレートの裁定探索は同じ親集合とDAA、実物header・native・EVM・system・遅延元から再構成し、上限で未確認行を残す。他の自動操作、全搬送元と再読の最大実額突合は残る。
- `verdict_without_a_final_carrier_pays_its_public_window_even_on_hold`、`fault_admission_prepays_only_its_own_work_and_actual_roles_once`、`replay_approval_admission_cannot_cover_the_other_role_or_a_second_work_read`、`standalone_miner_checks_never_pay_for_a_changed_snapshot_or_a_later_fold`。別役・別原本や再読は再計上。加えて `filing_all_is_extra_only_on_selection_and_split_rechecks_both_inputs`、`material_all_follows_original_clock_and_never_reuses_a_reference`、`reopened_original_prices_the_signed_version_and_rebuilds_from_bytes`、`strict_manifest_and_ordinary_conflict_probes_share_the_later_verdict_budget`、`verdict_cursor_stops_before_an_exhausted_row_and_retries_at_the_same_position`、`verdict_preview_accepts_reordered_parents_but_never_another_mergeset`。上限一致と超過、拒否時の無変更、親集合と未検査行からの再開を確認。
- R05・17、`200a8c53fd`。GC2の初回と既存writerの双方でマーカーを排他し、選択履歴照会前後で元の所有者、保管原本、リース、追加停止を再照合。原本喪失時は先に停止し、使用中なら記録の永続化だけを既存の再試行へ渡す。通知・保全喪失・合意障害ごとの解除と独立承認原本の全経路照合は残る。回帰は `changed_custody_during_selection_blocks_both_first_publication_and_live_recheck_after_restart`、`active_writer_defers_only_the_custody_record_and_never_the_stop`、`losing_the_paid_original_inside_the_native_recheck_revokes_the_recovered_lease_before_unlock`。

### Walletと市場

- M01〜03・C03、`31dc1c2b28`。既存の `direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas` を延長。同一Walletの10→13→16、旧Bondの7不変に加え、別受取人の初回3を再生後にそのまま売る。通常ML-DSA-87の本人ALLと買い原資出力を Order::accepted_for_market で検査し、既存連続板の受理と照合。売り2、約定1、残り1取消で売主2、買主1、未決拘束0、売主nonce 2、売却代金待機6318を1行。売買差分を撤回・再適用。発行・自然受賞・EXEC収録・実coinbase支出はこの部品回帰の範囲外。第166回のSDK・CLI・Studio・両IBD検証も維持。

### 統合

実装枝 codex/t13-implementation-finish92 の第166回 `39e5ce9d4c` からRust 25ファイル +1303/-147。うち統合候補 `dcacca6ca2` への純増減は +1280/-141。初回の仮マージでQF1原本再読の回帰1件が競合。`3fcdf0f9e5` で統合側の破損原本・上限一致と専用枝の超過時無予約を両立し、既存の保管・市場fixture修正も同期。①の前候補で検出されたWallet受取先の回帰内の借用エラーは、統合側の引数型明記を `40101cad4b` で反映。①の再検査を待つ。復旧枝 `84193b6da2` は統合済み。Studioは専用枝 `1013f81`、統合 `bc00fcf` に包含。再仮マージで競合なし。累積の構文確認は本体Rust 825、Python 44、TOML 7・lock 1・JSON 3、復旧枝Rust 26、Studio Rust 30・TS/TSX 30。[合成APIの記録](t13-recovery-closure-api.md)は全件未送信。

[99行](t13-implementation-finish92.md)の実装確認77、要修正19、検証のみ1、承認・外部入力待ち2を維持。R19独立監査・R63資源実測・R66性能は①の別判定。

<a id="handoff168"></a>
## 168　A・C・J口の共通復元と直接付与後の履歴

T13新規Genesis、仕様枝 `6261f0c428`。第166回の受付版8と旧契約の区別を継続する。以下は本体変更と未実行の回帰。①は[全46項目の追補](t13-recovery-closure-drill.md#funds168)を同じ選択履歴で実行する。

### eUTXOとCourt

- R01・02・20〜25・30、`5c45d0c73d`。aux151の構造復元でA・全世代のJと割当済みCがAccount::replayを共用。二つの履歴走査を一つにし、Aの最後の支出を逆算するLastDebitと重複集計を除去。元のoutpointから受理順に実支出を減算し、直接出力数、合算返金1出力、burn出力なし、継続額と終端を再計算。直前の入力・額は先行Rの照合にも使う。Cの単位別履行原本、aux140の一回消費、割当済みr1の費用以外の移動禁止、履歴配信用の直前支払確認を維持。FundingCarriersは一時領域だけを使い、口座をまたぐ取引IDと受理ブロック内の位置の重複を拒否。Cの同一支出による複数単位は一回に集約。上限は実在するjournalとreceiptの未使用のWitness索引分。前回の選択UTXO照合も継続。
- ①は `restore_last_debit_requires_the_previous_coin_and_one_combined_refund_output`、`restore_rejects_a_second_event_even_when_all_debits_and_the_final_cursor_match`、`case_replay_shares_a_single_spend_across_units_and_requires_the_literal_tip`、`assigned_case_restore_rejects_a_detached_middle_coin_with_the_same_tail_and_total`、`funding_restore_rejects_cross_account_carrier_reuse_and_conflicting_native_positions`、`retired_join_keeps_its_own_chain_even_with_interleaved_equal_value_spends`。入替時は旧入力・旧債権と支払先を保持し、欠落、飛越し、混用、二重消費を拒否する。
- R07・09・10・13・14・26、`44cac30e9c`。選択docketの公開原本と個別同意、Firstの実拘束・署名、受理済みpart、終端、提供者別正額留保のIDを再照合。従来のfilingsに保留理由を追加。Rust SDKのselected_court_storage_v3は全世代の件数・総額を出し、32件ずつinventoryとnextAfterで再開。目録変更時は先頭から読み直す。専用ページはCLI・RPCの新規コマンドには未接続。回帰は `storage_reopen_requires_the_original_publication_and_held_first_after_release` と `storage_pages_reopen_hidden_shares_by_id_without_turning_reserves_into_income`。
- 残件はFull用の契約と供給者別の履行確定から実支出まで。RFC-0010 §11の新しい全額精算に必要な固定役務一覧、前任と順序、専用の終端枠は旧r1にない。GC2CRT03のPublish・First・NextとClaim単位の回答だけでは当該世代の各保管者の履行が決まらない。元の期限・未決責任を残し、履行原本不足から不履行、支払、返還を生成しない。旧版の署名対象の拡大や新wireの仮発効は行っていない。

### 売却と再編

- M01〜03・C03、LLMarket `ff634b97d5`。既存の永久LPの履歴検査で、内部購入の前後および後日のBFT役務支払の前後を照合。購入後に変わり得る支払済みフラグの逆転、元Bond・原資・数量の差替え、購入済みの取消を前向き差分で拒否。撤回前と再適用後に同じ差分を使う。通常の再編による逆適用を許す。署名、nonce、状態形式の追加なし。
- `direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas` は10→13→16、別宛先3から1を売り残り2、旧Bondの7不変を確認する。売買の撤回・再適用後に保存原本を再読しても元の付与は3。再購入の試みで残高2・nonce 2・Bond別増分0を維持。後日BFT支払分だけの変更は許容。`mdc24_issue_position_and_permanent_lp_share_one_reversible_journal` と `permanent_lp_reopens_original_curve_without_turning_receipt_into_balance` も再実行。
- Studio `51e6fdc` で①の既存テスト修正を同期。`fbdfcbe` はCLIの有償報酬観測でFinalのpayout・直接付与先・残高所有者、終端、配分和、発行量を照合する。購入済みなら全売却後も0の観測が必要。購入保留中の残高未取得と、任意の別Walletを閲覧する照会を区別する。回帰 `position_balance_must_belong_to_the_registered_award_destination_even_after_sale` と ui/test/position-observation.test.ts。元受取人と異なる3欄の同時差替え、取得欠落、加算超過を拒否。通常の市場操作は既存のML-DSA-87、D07のAccount・EVM認可は従来通り。

### 認可と停止

- R03・04、`a290dcc6c8`、`b3b09cb65e`、`ee50e8d05a`。heartbeatのFinal・Court、供給者の代替選択と再充填、通常抽選前と選択再生のSCHEDULE凍結・公開再検査を同じ予算に計上。初回資格確認の鍵は同じ選択状態から取得し、prepare_on_branchで登録とroster rootを検査。二回の登録再認証を一回に集約。失敗した署名対と再送Readyも先取り。4席×2と最小9票は17回、全16票は24回で173,256 Bとなり、1操作131,072 Bを超える。VSSと複数計画の探索、G14の競合候補、復元範囲が残る。上限を分割せず発効保留を維持。
- 回帰 `supplier_trials_carry_failed_payers_across_alternatives_and_refills`、`g14_projection_preserves_every_signed_payload_and_its_order`、`heartbeat_marker_cannot_escape_a_swallowed_final_or_material_refusal`、`schedule_preview_matches_repeated_publication_and_preserves_prior_search_cost`、`freeze_quorum_skips_a_bad_peer_and_rejects_repeated_seats`、`enrollment_trials_keep_both_signatures_and_share_the_ready_operation_limit`、`schedule_first_child_cannot_split_its_two_roster_reads_and_ready_quorum`。候補落選で枠を戻さず、上限超過時に部分採用しないこと。
- R05・17、`566a7660ac`。GC2の選択再審査前後・失敗時、切替、再公開、許可直前に支払・保管原本を照合。喪失時は署名と支払を停止して記録。書込中は先に停止意図を残し、使用中の許可を解放後に記録を完結。原本を戻しただけでは再開しない。回帰 `paid_original_loss_before_or_during_replay_or_final_permit_survives_restoration_and_restart` の7分岐。通知、保全喪失、旧単独競合、合意障害別の解除根拠と独立承認原本、全writerの再開は残る。

### 統合と判定

LLMarket `4b61c0c690` からRust 35ファイル +1266/−405、うち共通復元6ファイル +275/−234。Studio `1013f81` から3ファイル +62/−6、統合 `bc00fcf` に対して1ファイル +49/−3。LLMarket統合 `dcacca6ca2` への仮マージでissuer.rs末尾のテスト配置が競合し、`b124b89887` で統合済みの参照修正と今回の7分岐を保持。復旧枝 `84193b6da2` は統合済み。仕様枝を含む再仮マージは競合なし。累積の構文確認はLLMarket Rust 833、Python 44、TOML 7・lock 1・JSON 3、復旧枝Rust 26、Studio Rust 30・TS/TSX 30。[合成APIの採否と使用量](t13-recovery-closure-api.md)は独立監査の対象外。

[99行](t13-implementation-finish92.md)の実装確認77、要修正19、検証のみ1、承認・外部入力待ち2。R19独立監査、R63資源実測、R66性能は①へ。型検査、ビルド、実行、DB、ノード、公開操作、pushは実施していない。

<a id="handoff169"></a>
## 169　支払履歴の逆照合とWalletの配分確認

T13新規Genesis、仕様枝 `6261f0c428`。第168回までは統合済み。この回の本体差分と回帰コードを①へ渡す。[全46項目の追補](t13-recovery-closure-drill.md#funds169)を同一会期で照合する。以下の期待値は未実測。

### 共通精算とCourt

- R01・02・20〜25・30、`eced34900f`。支払差分の検査を維持し、選択状態の復元でも支払原本と一回消費を双方向に突合。A口・各世代J口の精算行とC口の支払済み受領書で検証したIDを一つの列に集め、aux140の該当キーと順に比較する。支払履歴が丸ごと欠けた場合、余分な印、異なる債権の同一ID、用途変更を拒否。同一入力の複数費目は許容。従来のA・Jの口座内ソートと各行の重複ID欄を外し、全口座を一括して検査。C口は検証済みIDを再利用。既存の復元用メモリ上限内で一時保管し、追加の読出回数を記録。現在残高を支払証拠にしない。対象は現行の支出履歴。後続版の専用Full支出は、版付きの終端原本をID照合に加えるまで解禁しない。
- 復元入口は from_served_rows_v1 のroute復元と assert_internal_consistency_v3。回帰 `restore_requires_exact_native_marker_owners_even_after_the_last_payment_is_detached`、`assigned_case_restore_rejects_a_detached_middle_coin_with_the_same_tail_and_total`、`settlement_census_rejects_a_phantom_frame_or_mixed_funding`。従来の口座内重複試験を複数原資共通の検査に移した。空の履歴、旧用途混在、5件4支出、件数を保った重複を確認する。
- R07・09・10・13・14・26、`d03b8511ea`。過去のcoinbaseで親の支払列の直後を報奨出力とみなせるのは当時の枠が正で、正額かつ当該miner宛ての場合。二つの位置が成立する場合は位置を未確定に保つ。SDKは親で発生した額と検証済みの親キューを照合し、同じ宛先の支払順、世代別と費目別の待機額、表示上限外を含む総額を確認。先のtipや他の入金で補完しない。不一致時はselectedHistoryを保留。回帰 `court_coinbase_suffix_needs_a_possible_inclusion_bounty_to_its_miner`、`a_current_refund_cannot_borrow_an_earlier_delivery_drain_or_another_pending_row`、`two_generations_credited_on_one_edge_share_the_drain_and_keep_their_own_minima`。
- `fb1308b777`。Unix CLIの `misaka palw gc2-court-storage --claim <Claim>` は既存RPCの選択親、認証済みdocket、SDKの保管料留保ページを再利用。全世代の総件数・総額と最大32件の原資・提供者・原期限を返す。次頁は `--inventory <page.inventory> --after <page.nextAfter>` の両方を渡す。目録が変われば両方を外し先頭から再取得する。選択履歴や同期世代変更は再読、未取得はpageがnullまたはエラー。支出・署名なし。回帰 `court_storage_pages_require_both_resume_fields_and_no_signing_inputs` と `storage_pages_reopen_hidden_shares_by_id_without_turning_reserves_into_income`。
- 未完の15行は旧r1が承認していない固定役務・前任順・専用終端枠を伴うFull、及び世代別保管履行の認証と実支払。旧署名や現残高から推定しない。新しい汎用台帳、UTXO種別、署名、DBやwireの変更なし。

### Wallet直接付与

M01〜03・C03、Studio `59a809a`。SDKの既存配分欄から、Wallet照会と有償報告で同じ整数検査を実行。名目額N、LP原資L＝floor(N/5)、購入原資P＝N−2×floor(N/20)−Lとし、LP数量はfloor(購入数量×L/P)。u128の数量を先に商・余りへ分け、端数と範囲を保持。購入成立時のどちらか一方のゼロ、総量だけ合う配分変更、元配分と決済の不一致を拒否。売却済みの現残高0、未購入、旧Bondを区別。CLIのposition-holdingsヘルプも旧版だけがBond残高を自動照会する旨に修正。

①は `wallet_purchase_checks_full_width_floor_dust_and_nominal_remainders`、`holdings_publication_counters_are_optional_canonical_decimal_strings`、`position_balance_must_belong_to_the_registered_award_destination_even_after_sale`、ui/test/position-observation.test.ts と `direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas` を実施する。名目5・実発行4・購入数量4ならLP1、Miner3。同じ4でも2と2は拒否。登録先への10→13、再送後13、別Bondから追加後16、旧Bond増分0、部分売却・取消・全売却後も履歴不変。通常市場のML-DSA-87とAccount・EVMの独立認可を維持。

### 認可と復旧

- R03・04、`e9ff87ba04`。G14の応答と同意の再確認を初回・再充填の予算へ累積。通常同意2、FastCourt同意4。応答不成立時に未実施の同意分を追加しない。取引・ブロックのいずれかの上限に達し競合未判定なら仮採用も保留。回帰 `g14_rechecks_only_the_reply_signature_and_shares_supplier_probe_capacity`、`competing_g14_keeps_failed_lot_costs_and_never_publishes_a_partial_winner`、`g14_bad_reply_does_not_consume_the_first_consent_or_refund_its_own_check`。SCHEDULE初回資格とReady再確認、VSS・複数計画の履歴探索と再生の上限突合が残る。
- R05・17、`65954c1871`。独立復旧済みの原本からコールド再公開するとき、空で単独名、未使用の旧許可だけを排他下で更新。停止中に確認しなかった旧署名・支払readerは再接続まで拒否。稼働中の再照合は既存許可を保持。回帰 `recovered_cold_publication_rotates_only_an_idle_empty_lease_and_preserves_live_rechecks` と `stopped_signer_and_payment_bindings_require_fresh_readers_and_the_same_recovered_lease`。独立承認・発効原本、各停止原因の解除と全writer復帰は引き続き要照合。

### 統合と残件

LLMarket `e44d6bd660` から本体・回帰21ファイル +794/−123、うち共通復元5ファイル +152/−52。Studio `fbdfcbe` から4ファイル +97/−12。統合先LLMarket `3d8a396c7e`、Studio `eb24630`、復旧枝 `84193b6da2`、仕様枝を仮マージし競合なし。累積構文確認はLLMarket Rust 837、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30・TS/TSX 30。[合成APIの結果](t13-recovery-closure-api.md)は独立監査と分離。

[99行](t13-implementation-finish92.md)は実装確認77、要修正19、検証のみ1、承認・外部入力待ち2を維持。①はR19独立監査、R63資源実測、R66性能と通常会期を別判定する。型検査、ビルド、回帰実行、ノード・DB操作、公開発効、署名、資金操作、配備、pushは行っていない。

<a id="handoff170"></a>
## 170　共通精算の出力検査とWalletの照会

T13新規Genesis、仕様枝 `6261f0c428`。①は第168回統合後の第169回と今回を合わせ、LLMarketのこの節を含むHEADとStudio `59a809a` を取り込む。[全46項目](t13-recovery-closure-drill.md#funds170)を同じ会期で照合する。以下は実行前の期待値。

### 原資別の精算

- R01・02・20〜25・30、`a2bde2f1e6`。A口の候補、C口の資料受領書、各支払の履歴照合、Fullの5か所から個別の出力走査と外部手数料計算を外し、conditional::Spend の pay と finish に集約。実入力の先頭、所有者、役務単位、一回消費、署名、原期限、受理位置は従来どおり呼出元が検証。本人返金と継続が同じ宛先でも順番を維持。継続額は支払・返金・burnの控除後、通常手数料は他入力から釣銭を引いた額。履歴の総差額は通常手数料とburnの和。Fullは継続なしだけを許す。未承認のburnや新たな支出権限は作らない。A口の一時候補に通常手数料を保持し、受理時に通常入力額と手数料だけが同時に変わる場合も拒否。支払済みの復元は第169回の原本・消費ID照合を維持。
- 回帰 `one_source_splits_refund_continuation_burn_and_external_change_in_order`、`accepted_poster_debit_requires_the_original_lock_and_populated_fee_inputs`、`assignment_utxo_debit_requires_matching_rooted_settlement`、`archived_case_debit_requires_both_selected_receipts_even_after_a_later_spend`、`archived_case_debit_rejects_equal_price_receipt_swaps_and_wrong_output_script`、`frozen_poster_uses_original_coin_and_actual_continuation_after_partial_refund`、`full_payment_never_converts_contract_burn_to_a_network_fee`。合成例は175＝5＋12＋3＋155、外部10から釣銭8で通常2、総差5。終端では175＝5＋167＋3。出力入替、別人宛、総入力桁あふれ、入力欠落、終端での残額を拒否。
- `fd80b4c598`。受付時のC口見積りと終了時・SDK照会用の履歴再生で同じ単価計算を使用。交代をまたぐ記録バイト数と検査回数、受付費を資料以外の留保枠と照合。回帰 `replayed_case_work_cannot_spend_unused_catalog_or_borrow_on_rotation` では費用84中の資料38、他役務46、別のcapital 9を混用しない。1バイト、1回の超過を拒否。元契約の受取人・使途の裏付けを欠く分は未解決。op8・13の署名範囲、各Jの本人原資と後続Fullの実支出に必要な版・domainが揃うまで全口の支払・不成功精算を完了扱いにしない。RFC-0010 §11の未割当値は作らない。
- R07・09・10・13・14・26、`44cb948785`。最初の入金と占有burn、親キュー、実coinbase、待機中の支払と原資別の留保を逆照合。SDKとCLIの gc2-court-storage は既存の同一目録・選択親・世代で総額と表示対象の最大32原資を区別。異なる選択履歴は awaitingSelectedHistory で再取得。提供者ごとの履行を立証しないPublish/First/Nextだけでは支出も不履行認定もできず awaitingProviderEvidence のまま。回帰 `restoring_a_paid_delivery_cannot_reduce_the_original_storage_backing`、`storage_funding_excludes_live_holds_and_preserves_the_selected_payment_partition`、`storage_reopen_requires_the_original_publication_and_held_first_after_release`。

### 直接付与と市場

- M01〜03・C03、`b0aaab5bf5`。第166〜169回の受付版別の直接付与、元Job・Claim・Ticket・Bond・Finalと永久LPの対応、売却後も残る履歴を保つ。簡易照会と通常のPositionViewで利用可能量、売り予約と市場の裏付けを共通検査。登録解除済みの旧Bond履歴参照を残す。存在する台帳の未登録残高は0、台帳欠落、壊れた残高・市場・受賞原本はエラーとして再取得。SDK・Wallet・CLI・Studioは同じ選択点の残高と履歴を別々に比較する。
- 回帰 `wallet_status_distinguishes_missing_positions_from_damaged_replayed_balances`、`wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart`、`direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`mdc24_issue_position_and_permanent_lp_share_one_reversible_journal`、`permanent_lp_reopens_original_curve_without_turning_receipt_into_balance`、SDK `order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell`、Studio `position_balance_must_belong_to_the_registered_award_destination_even_after_sale`。同一Walletは10→13、再送後13、別Bond追加で16。別受取人の3から売り2を予約すると利用可能1、1約定と取消後2。本人と異なる入力・署名欠落・改変署名は売買と取消すべて拒否。未成熟・失権・購入未成立・旧版への直接付与を拒否。中間Transfer・追加nonce・追加手数料なし。EVM認可は別試験。

### 認可と停止通知

- R03・04、`106808e543`。SCHEDULEのVSS異議・開示・整合署名を試行直前に計上。同じ選択親の未探索計画、初回cutにも候補の残枠を適用。既探索分は再計上しない。回帰 `schedule_vss_counts_all_attempted_phases_but_not_skipped_or_bootstrap_rows`、`priority_does_not_omit_sibling_plans_or_repeat_failed_trials`。名簿8件とReady16件では署名だけで173,256 Bとなり、1操作131,072 Bを超える。現行上限を維持し、旧契約・複数計画・履歴再生での整合を継続確認。
- R05・17、`451f87c018`。認証済み追加通知を停止後、署名・支払の終了待ちより前に既存のintentと原本に同期。排他取得後に同じ実体と内容を再検査。中断後に先行競合だけで解除しない。回帰 `notice_before_writer_drain_survives_restart_alongside_an_earlier_conflict`、`changed_notice_stage_or_intent_during_drain_cannot_publish_the_original`。全競合原本・既払・独立承認表と発効値、停止理由ごとの積極的な解消規則、全writerの復帰確認が残る。隔離範囲を維持。

### 差分と統合

LLMarket `411d4187ed` から本体・回帰37ファイル +1085/−285、うち共通精算10ファイル +210/−133。新規回帰9件、既存回帰も拡張。Studioは今回変更なし。DB・wire・署名形式に追加変更なし。①のLLMarket `3d8a396c7e`、Studio `eb24630`、復旧枝 `84193b6da2` と仕様枝で仮マージ競合なし。累積構文確認はLLMarket Rust 841、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30・TS/TSX 30。[合成API](t13-recovery-closure-api.md)は予約上限で未送信。独立監査の実績に含めない。

[99行](t13-implementation-finish92.md)は実装確認77、要修正19、検証のみ1、承認・外部入力待ち2。R19独立監査、R63資源実測、R66性能、型検査・ビルド・実動は①。T12移行、公開発効、実資金操作、配備、pushなし。

<a id="handoff171"></a>
## 171　役務交代時の使用量とWalletの受取履歴

T13新規Genesis、仕様枝 `6261f0c428`。①は統合済みの第170回に第171回を重ね、LLMarketのこの節を含むHEADとStudio `59a809a` を使用する。[全46行](t13-recovery-closure-drill.md#funds171)は同一会期。以下の回帰と期待値は未実行。

### 採掘POSITIONとnative市場

- M03・C03、`69d8709a0f`。指定のRFC-0016 §5.1、ADR-0016、RFC-0001の通常市場認可に対応。元Jobの受理版、元BondとFinalの64バイト受取先、Claim・Ticket・モデルを既存の宛先判定で復元。成熟の事前計算・記帳と永久LPで同じ判定を使用。今回、受賞照会と後日のBFT支払だけを含むundo前・redo後にも permanent::check_destination を適用した。Walletの原本がまとめて欠けても残存LPの記録と旧Bondの宛先は一致しないため、旧宛先を表示せず再取得する。旧契約でLP記録がない場合の読取りを維持。既存の供給量・実reserve・LP配分、支払履歴と現残高は別々に照合する。
- `later_service_release_reopens_the_payment_even_without_a_new_market_delta`、`direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart`、`permanent_lp_reopens_original_curve_without_turning_receipt_into_balance`、`mdc24_issue_position_and_permanent_lp_share_one_reversible_journal`。後続のBFT支払で変わるのは保管状態のみ。過去の受取人、数量、支払位置、LPの変更を拒否。明示的なWallet宛先を渡す部品試験では当時の記録を開けるが、JobとOriginalを欠く同じ入力は通常照会と再生で保留。正規原本での全行程は①が確認する。
- 第170回のSDK・Studio回帰も継続。Wallet 10＋3＝13、再送後13、別Bondから3追加で16、旧Bond増分0。別受取人3から2予約、1約定、残り取消で2。中間Transfer、追加署名・手数料・nonce不要。売却時は本人入力と正規のML-DSA-87署名・nonce・手数料が必要。未成熟・失権・購入未成立では直接付与なし。Account・EVMのFalcon要件とD07は維持。

### 原資、交代、Court保管料

- R01・02・20〜25・30、`1badf4f491`。継続frameを受理時のWitness、本人、役務原本、試行順と一致させる。交代後も前任者の受理済み試行を後任者に付け替えない。個人枠には実記録長と署名済みframeを含め、全体は従来の契約単位を維持。BindResultからCaseの7次元の使用量を再計算し、各操作の直前と終端で照合。通常書込と再生は同じ加算処理を使用。回帰 `continued_frames_keep_original_admission_and_personal_caps_across_replacement`、`case_prefix_preserves_source_usage_across_attempts_frames_and_partial_payment`。本人の6,000＋9,000を引き継ぎ、同一人の再試行で30,000、1超過を拒否。別人の新規開始で前任分を移さない。C口の発生9、既払4、未払5を再現する。
- `a9fabcd7c7`。通常受付、選択履歴、未使用での取消・期限切れで selected_work を共用。交代直前のAssignmentとCaseを開き、次のCase操作直前または選択先端まで役務・使用量・責任が不変であることを確認。既存の走査で追加読取量も控除。回帰 `join_replay_uses_the_original_case_prefix_at_the_same_daa_as_a_prior_debit`、`accepted_tenures_preserve_empty_intervals_and_do_not_consume_a_successors_first_case_event`、`all_six_join_orders_keep_retired_work_and_reject_same_daa_stale_heads`。同一DAAの先行取引と同一取引を区別。旧版op13で後継者の署名対象に目録・直前履歴・順序を固定できない場合は拒否を維持。未採択のpurposeを追加しない。全役務の提供原本、Full・MetadataReceiptの通常受付と実支払、未提供分の終端返金の照合は残る。
- R07・09・10・13・14・26、`cf5648729c`。CourtPaymentAuditV3から旧Firstの解放位置、原資、提供者別留保を親で再検査。旧世代と後継者の保管料をSDK・gc2-court-storageへ渡す。pageProvidersAcrossInventoryは当該ページの提供者の全目録合計。ページ間で再加算しない。retiredReservedSompiは内数。回帰 `reused_first_reopens_the_previous_generation_provider_reserve_on_the_parent`、`provider_totals_follow_retired_sources_across_pages_without_repricing`、`reused_slot_restores_both_generations_and_only_the_successor_accrues_new_fees`、`storage_reopen_requires_the_original_publication_and_held_first_after_release`、`storage_funding_excludes_live_holds_and_preserves_the_selected_payment_partition`。交代後は後継者の分だけ追加発生。履行・未履行を示す原本の不足時は支払・個別返金を留保する。

### 認可と独立復旧

- R03・04、`9a1d6ebd72`。SCHEDULEの予約2版・解放・取消で既存の手数料入力を操作上限に含める。ブロックには実際の署名再検査を加算する。EXEC搬送元と支出の照合もヘッダ予約を維持して計上。回帰 `both_schedule_openings_and_terminal_controls_price_only_the_funding_script`、`paid_schedule_replays_charge_stale_attempts_and_keep_the_input_in_the_operation_limit`、`exec_carrier_and_spend_replay_pay_each_callback_and_preserve_the_header_debit`。失敗試行も計上。全ブロックでの合算と旧契約の境界は引き続き照合。最大構成の上限超過を理由に発効条件を緩めない。
- R03・04追加、`f8df532319`。processor/palw.rs の inclusion_window と各 merged を個別の操作として同じブロック予算に計上し、PalwRoundVerdictsV1 からテンプレートと選択枝の受付に引き継ぐ。候補の署名前照会 planned と署名後の candidate は照会ごとの一時予算で検査。実ヘッダがあればその費用も先に計上。回帰 `exec_verdict_carries_failed_reads_into_each_independent_template_and_replay`、`independent_exec_reads_share_the_block_ceiling_even_when_no_permit_survives`。失敗1・成功1の再検査は各候補で2。1操作超過、許可0のまま複数操作でブロック超過、前段の計測欠落を拒否。次の署名検査を実行せず、上限超過した候補を再利用しない。
- R05・17、`1116f48394`。通知受付の開始から保存確定まで元の保管場所を共有ロックし、独立承認の最終確認は同じ場所で排他を要求。元の発行者と停止マーカーを再確認する。回帰 `notice_admission_excludes_both_final_readers_before_its_intent_exists`、`notice_waits_for_the_original_issuer_and_cannot_follow_a_replaced_custody_directory`。通知保存前の競合、保管場所の差替えでは承認を保留。隔離範囲と停止を維持。未採択の解除条件、独立承認表、既払原本と全writerの復帰は未確認。

### ①への統合

LLMarket `a29585b049` から本体・回帰32ファイル +1133/−117、新規回帰13件。統合先からの純増分は31ファイル +1100/−110。Studioは変更なし。DB・wire・署名形式の追加変更なし。第170回取込時に①が追加した受賞原本の復元回帰と1件競合。`1d1a8f0efd` で完全な受理原本からの復元と、不完全なWallet記録の拒否、旧Bondへの振替拒否を併存させた。LLMarket統合先 `cf362bd9c5`、Studio `44faee8`（`59a809a` 取込済み）、復旧枝 `84193b6da2` と仕様枝の仮マージに競合なし。累積構文確認はLLMarket Rust 844・Python 44・TOML 7・lock 1・JSON 3、復旧枝Rust 26、Studio Rust 30・TS/TSX 30。[合成API](t13-recovery-closure-api.md)は共通予約上限で未送信。独立監査には含めない。

[99行](t13-implementation-finish92.md)は実装確認77、要修正19、検証のみ1、承認・外部入力待ち2。R19独立監査、R63資源実測、R66性能、型検査・ビルド・実動は①。T12移行・公開発効・実資金操作・配備・pushなし。

<a id="handoff172"></a>
## 172　Courtの提出と再試行、支払予約、返金と復旧

仕様枝 `6261f0c428` のT13新規Genesis。①は第171回までの統合先にこの節を含むLLMarketのHEADを重ねる。Studio `59a809a` は統合済み。以下は静的確認と回帰コードの期待値で、実行結果は未取得。[46行の手順](t13-recovery-closure-drill.md#funds172)と[99行の台帳](t13-implementation-finish92.md)を使用する。

### R01・02・20〜25・30　原本と予約

- `1f75b92a3c`。RFC-0010 §11、RFC-0012 §13。復元側はCoverageのカーソルより前の各関係にPacketReceiptを要求する。通常の提出側でも署名確認と検査を通した既存のIDを使い、元担当者、関係番号、署名込み長、受理位置を保存する。Case・Coverage・journalと同じcheckpoint。上書き禁止。受理直後と選択先の両方で確認し、欠落時は原本を再取得。候補と再生で同じ3読取を予算に含める。回帰 `checked_relation_records_its_exact_packet_with_the_original_author_and_signed_size`、`coverage_bytes_and_signature_count_cover_the_literal_packet_set`。
- `4cf55694b4`。通常適用と履歴再生の両方で既存ServiceReplayを更新し、当初の料金と資料応答の残り枠を検査する。保存済みの使用量に検査時だけrecordの送信量を加える。元の要求を取り消さず交代先の提出で応答用の送信量、保管量、検査量を流用させない。回答済みなら実消費に置換。回帰 `successor_frames_preserve_pending_source_transport_work_and_retention_until_delivery`。上限ぴったりは通し、1超過と加算あふれを拒否。回答の撤回で元の予約に戻す。
- `c18dcef6af`。署名と順序の検査後に確定したPanel証拠・結合・符号・順序の誤りで同一試行がCheckingからRejectedに変わった場合、署名込みの提出量を計上し、ClaimはPendingのままにする。失敗関係はカーソル、成功数、対価を増やさず、部分CoverageはEndedUnverifiedにする。完全な検査後のWitnessRejectedもClaimの終局に使わない。元期限と残り枠で次の番号を受け付ける。資料不足、検査不能、署名不正、予算不足で不履行を推定しない。回帰 `rejected_signed_relation_keeps_the_attempt_and_charge_without_a_receipt_or_claim_decision`、`rejecting_a_complete_witness_does_not_create_a_terminal_service_or_renew_attempts`、`continued_frames_keep_original_admission_and_personal_caps_across_replacement`。射影の部品試験に加えて①は正規の署名済み提出と再試行を通す。
- 元の費用枠や署名だけを金銭債権にしない。Bind・record・検査の受取権原本、交代前の実績、J口を含む未払いと未決責任、失権・担保・残額の最終処分は引き続き照合する。

### R07・09・10・13・14・26　支払待ちと返金

`98868d84e9`。RFC-0009 §15、RFC-0012 §13。docket更新とhistory再生でRunの検査を共有。原資別の支払、返金、burn、留保を確認し、既存キューと同じ宛先への離れた加算を含めて最初の書込み前に全件を照合する。回帰 `interleaved_delivery_and_payer_return_keep_their_original_addition_order`、`expiry_refunds_preflight_the_entire_shared_queue_before_the_first_write`、`inconclusive_refunds_only_the_unused_judgment_after_a_paid_delivery_and_replays_the_drain`。終端の返金先で上限超過なら先頭も不変。既払の資料費を二重に返さない。提供者別の保管履行原本、実coinbaseとの完全照合、未決責任は保留を継続。

### R03・04・05・17　認可上限と復旧

- `f52a67f8dc`。EXEC候補の署名済み窓で必要な読取を再生と同じ回数だけ計上。ヘッダ、native、EVM、システム操作の物理上限を共有。失敗したEVM見積を許可0件として続行しない。回帰 `projected_exec_window_prices_the_same_physical_source_as_replay`、`full_exec_body_and_window_stop_the_next_spend_before_verification`、`evm_round_quote_rejects_exhaustion_instead_of_returning_an_empty_permit_set`。最大SCHEDULE、同時候補、TFO2・CALLを含む全ブロックの合算は未完。発効値は変更しない。
- `dae55c41db`。独立承認と復旧起動でV1・V2の拘束を元の区間に照合。V2の拘束、保護済み履歴、支払の直接親順を確認する。離脱したexportの最終既払より後でも共通選択区間の未決を引き継ぎ、離脱末尾の未払は導入しない。回帰 `recovery_requires_each_new_external_lock_in_its_own_interval_even_if_unpaid`、`a_later_payment_needs_its_protected_prefix_between_lock_and_payout_across_the_anchor`、`displaced_export_keeps_pending_locks_only_on_the_replayed_prefix_and_allows_later_payment`、既存拡張 `detached_export_replays_through_the_last_paid_edge_and_keeps_every_original_receipt`。独立承認と実既払原本がない場合は停止を維持する。停止原因別の解除条件と全writerの復帰は未完。

### ①への統合

採掘POSITIONと市場は[第171回](#handoff171)の直接付与、旧Bond別残高、売却、支払履歴を維持。受付版8は実装上の選択で公開承認は未設定。既存のML-DSA-87本人入力と手数料・nonceで売却する。Account／EVMと役務の署名要件は維持。中間Transfer、追加の通貨台帳、DB・wire・署名形式の変更なし。

LLMarket `6d4d11d5ed` からRust 14ファイル +1076/−190、新規回帰13件。Studio差分なし。LLMarket統合先 `e35c92399f`、Studio `44faee8`、復旧枝 `84193b6da2`、仕様枝との仮マージに競合なし。累積構文確認はLLMarket Rust 846・Python 44・TOML 7・lock 1・JSON 3、復旧枝Rust 26、Studio Rust 30・TS/TSX 30。[合成入力のAPI](t13-recovery-closure-api.md)は共通予約上限で未送信。回答採用なし。

99行は実装確認77、要修正19、検証のみ1、承認・外部入力待ち2を維持。R19独立監査・R63実測・R66性能・型検査・ビルド・実動は①。T12移行、公開発効、実資金操作、配備、pushなし。

<a id="handoff173"></a>
## 173　C口の料金と実拘束、GC2の資料原資、EXEC候補と復旧

T13新規Genesis、正本 `6261f0c428`。①は[第172回](#handoff172)を含むこの節のLLMarket HEADとStudio `e99ccd4` を統合する。[全46行の手順](t13-recovery-closure-drill.md#funds173)。以下の数値は合成回帰の期待値であり実測値ではない。

### R01・02・20〜25・30　C口と通常クライアント

LLMarket `18781c37d3`、Studio `e99ccd4`。RFC-0010 §11.3〜5、RFC-0012 §13。選択済みAssignmentのCase、元の料金表と見積、受理済み要求の和集合、初回応答と実支払の履歴を開く。各単位を一度だけ走査し、未回答・応答済み未払・既払ごとの件数と正規の開示長を再構成する。単価、記録長上限、R2を含む保持量の算出は既存の受付処理と共有。最長経路での目録見積と、最終片を含む実際の開示長を別に扱う。現在の実UTXOは従来のcheck_viewで金額・script・選択位置・世代を再確認する。払出先の現在残高を履行の根拠にしない。

- 既存の運用者向けop 227に `positive-source-accounting-v2` を追加。SDKのselected_source_accountingは、元の料金表ID、対象単位の所属と単価、全区分の数量、消費済み支出、原資と残額を照合する。保管中の資本と余剰は拘束内。料金表上の未割当役務費は費用残額の内数。支払先や返金権を生じさせない。照会中の保護状態変更・履歴欠落・不整合では再取得する。
- CLI `palw positive-source-payment --request <RequestId> --result <ResultId> --unit <番号> --json` は内訳を必須とする。旧ノードには明示的な `--amounts-only` と旧SDKのselected_source_paymentを維持。旧RPCの正常応答にbasisを追加しない。Studioは旧レポートで内訳がない旨を表示する。新しい内訳に欠落や金額矛盾があれば表示を保留する。Studioの通常照会には更新済みのCLIとノードを使用する。
- `original_case_rates_price_each_partition_and_surplus_without_counting_reservations_twice` と `repricing_distinguishes_earned_pending_and_paid_units_across_a_payment_reorg`。異なる単価で資料上限84、他役務上限87、実測した未割当分77、未回答23、未払19、既払42。初期252、現210＝費用残129＋資本70＋余剰11。支払を撤回して未払61・既払0・現252。前の数量や継続原資が残れば拒否。合計一致でも区分の差替え、単価変更、上限超過、桁あふれを拒否。
- `original_accounting_cannot_be_downgraded_to_a_legacy_fee_floor_or_another_view`、`source_holds_do_not_emit_payment_amounts_or_take_signing_parameters`、`source_report_checks_the_selected_cursor_before_exposing_a_paid_unit`、Studio ui/test/positive-source.test.ts。旧応答と新応答の混同を拒否。2の53乗を超える額も1単位の差を検出する。
- 旧r1はBind・record・検査の受取権原本を持たない。観測だけでC口を閉じず、A/Jに課金しない。新規op8/13の契約と交代目録、保持再提示、専用終了枠とFullの通常支出は未完。未割当のwire・署名domainや未発効値を追加していない。

### その他の実装と回帰

- R07・09・10・13・14・26、`8afdd56d95`。GC2のCourt受付・候補・再生で、別Claim・旧世代を含む主・参照費と両方の再拘束釣銭を再照合。First預金や通常料との重複を拒否。回帰 `paired_change_is_held_on_its_response_edge_until_release_but_never_recharged`、`first_projection_reopens_other_claims_material_inputs_and_transactions_after_slot_release`。生成位置だけで加算し、解放と原本撤回を区別。各保管者の履行を示す認証原本からの対価確定と個別返金は未完。
- R03・04、`bcd113cf0c`。GC2候補の追加ごとに署名済み本体、SCHEDULE、選択順の遅延EXEC、Courtの認可費用を再計算。全体とF003専用枠の合算超過では直前の構成を残し、新しい検査で原本異常はエラーとする。回帰 `selected_family_and_exec_trial_share_the_funded_body_and_internal_call_limit`、`optional_annex_preserves_f003_and_keeps_the_last_fitting_selection`。TFO2の履歴と4役で入力前21回、SCHEDULE初回最大でVSS再検査前24回の構成は現行18回を超える。上限・発効表は変更せず、旧CALLと最大構成の共存条件は継続照合。
- R05・17、`5ad021b9a9`。同じ旧・訂正起点の独立承認資料は世代ファイルが違っても共通区間の直接親、coinbase、支払順、留保・既払を突合。第172回のthrough_export末尾で位置表を返していなかった箇所も修正。回帰 `recovery_exports_require_the_same_original_edges_and_drain_order_before_a_fork`、`recovery_exports_compare_shared_locks_before_later_settlement_and_keep_shared_receipts`。分岐後の正規支払は許す。共通原本の欠落・改変では停止。独立承認、実既払原本、原因別の解除規則、全writer復帰は未完。

### 静的確認と分担

LLMarket `ffdfdc1f61` からRust 22ファイル +1076/−138、新規Rust回帰9件。Studio `59a809a` から4ファイル +91/−3、TypeScript回帰1件追加、Rust回帰拡張。LLMarket統合先 `e35c92399f`、Studio `44faee8`、復旧枝 `84193b6da2`、仕様枝の仮マージに競合なし。累積構文確認はLLMarket Rust 847・Python 44・TOML 7・lock 1・JSON 3、復旧枝Rust 26、Studio Rust 30・TS/TSX 30。[合成API](t13-recovery-closure-api.md)は共通予約上限で未送信。回答採用なし。

[99行](t13-implementation-finish92.md)の実装確認77、要修正19、検証のみ1、承認・外部入力待ち2は維持。型検査・ビルド・実動、R19独立監査、R63資源実測、R66性能検証は①。T12移行、公開発効、実資金操作、配備、pushなし。

<a id="handoff174"></a>
## 174　Walletの遅延購入、Courtの作業量と資料保持、認可と独立復旧

T13新規Genesis。仕様枝 `6261f0c428` のRFC-0016 §5.1・§11.9、RFC-0001のnative市場認可、ADR-0016、RFC-0012 §13を適用。[第173回](#handoff173)までを含む実装枝の本体最終コミットは `858379b8d8`、Studioは `e99ccd4`。①は[全46行](t13-recovery-closure-drill.md#funds174)を同じ統合候補で確認する。回帰は未実行。

### M01・M03　同じnativeアドレスへの直接付与

`e92d3331f1`。受付時点で直接付与を明示する版8だけ、元Job・Claim・Ticket・Bond・Finalで固定した64バイトの受取先を使う。第166〜171回のdestination、check_capacity、install_market、wallet_position、永久LPの再生判定を維持。署名済み本人入力の照合はaccepted_for_marketとauthenticated_first_payer_key。SDKのholdings、RPCのMoe3Award、CLI・Wallet・Studioの受賞明細と現在の売却可能量を別々に確認する。第三者受取と旧Bond残高を混同しない。

これまで永久LPのある配分でも直前の受賞記録が存在する場合だけ内容を検査していた。支払ブロックと元受賞ブロックが異なる場合は元の未精算行が必須。実際の支払位置を照合し、撤回時に未精算行を復元する。即時購入での初回作成と永久LP導入前の互換は維持。市場の新しい口座、鍵、nonce、署名形式、DB表は追加していない。

- `delayed_lp_fill_restores_the_pending_award_and_cannot_replay_as_first_issuance` は遅延購入の直前行欠落、元Bondの置換、既払行の再使用を拒否。undoで未精算行と親のroot、redoで配分後のrootが一致する。共通の永久LP検査を通す部品回帰で、Wallet原本を含む全経路の実証は①が行う。
- `mdc24_issue_position_and_permanent_lp_share_one_reversible_journal` と `permanent_lp_reopens_original_curve_without_turning_receipt_into_balance` で従来の初回発行と後続役務支払を保全。`wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart`、`direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、SDKの `order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell` も実行対象。期待値はWallet 10＋3＝13、再送後13、別Bondから3追加で16、旧Bond増分0。中間Transferなしの売却には本人入力・ML-DSA-87・手数料と正規nonceが必要。未成熟・購入未成立・失権では増分0。

### R01・02・20〜25・30　C口の検査量と役務交代

`988720dc27`。同じ検査位置で累計だけが変わる場合を検出する。再生中は開始原本と各署名済みframeから導いたCoverageを1件だけ保持。各操作直前と選択先で、本人・位置・署名数・長さ・要素数・項数・最終事象を照合する。終了と拒否では直後と選択先の両方に旧試行を要求し、新しい試行への繰越を防ぐ。後続frameと終了の書込みは再検査済みの値を共有し、保存行の二度読みを削減。受理済みWitnessも直後と選択先で照合する。資料支払が間に入っても累計の再設定を認めない。原本欠落なら再取得、矛盾なら拒否。

- `source_payments_cannot_rebase_active_or_retired_attempt_costs_at_the_same_cursor` は累計・担当試行・最終位置の差し替えを検査する。`rejected_signed_relation_keeps_the_attempt_and_charge_without_a_receipt_or_claim_decision` と `case_prefix_preserves_source_usage_across_attempts_frames_and_partial_payment` を併用する。検査量は支払権を発生させない。
- `875cbb3a25`、`858379b8d8` は統合済みの外部手数料とop12回帰を同期。`accepted_poster_debit_requires_the_original_lock_and_populated_fee_inputs` と `payer_signed_partial_op12_projects_without_inventing_acceptance` で外部手数料の一回計上、版違いと署名原本違いの拒否を区別する。
- RFC-0010 §11の新規Open、交代前任・順序と追加目録の署名対象、A/Jの固定資料原本、Cの提供者別支払と全口の終了・全額支出接続が残る。既存r1の署名対象を広げず、未割当分を留保。現行の実入力と支払形式を使う方針を維持する。新たな大規模変更はなく、新版接続等の従来見積8〜16人日は今回の変更規模に含めない。

### 他の親課題

- R07・09・10・13・14・26、`5b7ec026fb`。GC2の立証者債務の受付時に資料保持規則が発効済みなら、元Claimの未払、分割キュー、実coinbase支払から延長した保持期間、解放原本を既存の支払監査で逆順に照合する。回帰 `rooted_finder_payment_keeps_its_claim_and_material_hold_through_actual_drain_and_expiry`、`expired_finder_income_requires_the_budget_tick_and_a_later_selected_coinbase`。資料が欠けても解放しない。各保管者の履行証跡からの保管料支払・不履行返金は未完。
- R03・04、`42c34eaf59`。GC2の初回EVMテンプレートと事前予約でSecurityParentと実効順を共有。旧CALLの元gasから算定した内部上限を外側の署名と合算。回帰 `template_calls_require_the_reserved_security_parent_and_original_clock`、`original_genesis_has_one_execution_and_admission_release_or_none`、`legacy_inner_work_shares_outer_and_block_limits_without_unlocking_wide_calls`。旧CALL最大59回に対する専用枠8回、TFO2とSCHEDULEの最大構成と現行枠の共存が未解決。発効表と上限を維持し、収まらない構成は保留。
- R05・17、`e6f0e45294`。最終選択の直前に署名許可の印や既払原本を失った場合も停止を永続化。回帰 `losing_the_marker_between_seal_and_publication_survives_restoration_and_restart`、`a_busy_reader_cannot_mask_lost_recovery_payments_before_publication`。競合だけなら再試行し、保全喪失後は再起動しても解除しない。原因別解除の採択・独立承認原本・検査器と全writerの復帰実証は残る。

### 静的確認と分担

LLMarket `44ea431655` からRust 15ファイル +723/−137。統合先と同一の3ファイルを除く本体・回帰12ファイル +701/−128、新規回帰8件。Studio変更なし。LLMarket統合先 `e35c92399f`、Studio `44faee8`、復旧枝 `84193b6da2`、仕様枝の仮マージに競合なし。累積構文確認はLLMarket Rust 848・Python 44・TOML 7・lock 1・JSON 3、復旧枝Rust 26、Studio Rust 30・TS/TSX 30。[合成API](t13-recovery-closure-api.md)は共通予約上限で未送信、回答採用なし。

[99行](t13-implementation-finish92.md)は実装確認77、要修正19、検証のみ1、承認・外部入力待ち2。①が型検査・ビルド・実動、R19独立監査、R63資源実測、R66性能検証を担当。公開発効、実資金操作、配備、push、T12移行は行っていない。

<a id="handoff175"></a>
## 第175回　Wallet付与のFinal、C口支払前の上限、提供者別の留保

T13新規Genesis。仕様枝 `6261f0c428` のRFC-0016 §5.1・§11.9、RFC-0001のnative市場認可、ADR-0016、RFC-0012 §13・RFC-0009 §15.5・RFC-0010 §11を継続。実装先は前回からの codex/t13-implementation-finish92。本体末尾 `e84bb2a585`、Studio `e99ccd4`。①の[全46行](t13-recovery-closure-drill.md#funds175)はこの差分では未実施。

### M01・M03　発行時とCourtの記録を同じ受取先判定で照合

`e84bb2a585`。元Jobの受付版でWallet直接付与を選んだ場合、発行時の確認記録が同じClaim・Workを指し、そこにあるFinalのブロックと対象が、Courtのnative Final・Claim別対象・元のAttemptとWorkの所有者に一致することを要求。既存のFinal受領書から、登録済みBondと64バイトのpayout_payloadを元Jobのbeneficiaryに再照合する。受領書だけ残った場合も旧Bond口へ振り替えない。欠落は原本を再取得して再照合、不一致は拒否。候補、成熟、購入、永久LPの履歴、ステータスが同じ判定を使う。受取先の一致だけで受賞や経済成熟を認めない。

- 発行記録の復号を共用。成熟時の同じ記録の復号は2回から1回、確認状況の表示は4回から1回。保存形式の変更なし。新しい鍵、口座、資産台帳、署名、手数料、nonceを追加していない。旧契約は元のBond別処理を維持。
- `wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart` は保存した原本の再読込後、公開受領書だけ、Court側の片方欠落、別のFinal、別の受取先を拒否。合成した対応行での宛先判定までの部品回帰。実承認付きの再起動は①が実施。併用する回帰は `preallocated_confirmation_slot_never_grows_when_filled_or_accepts_truncated_vectors`、`minimal_final_cannot_replay_or_restore_with_a_missing_or_other_public_subject`、`direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas` と[第174回](#handoff174)の遅延購入・旧契約・売却。
- native市場の本人入力は既存のauthenticated_first_payer_keyとaccepted_for_marketで照合。SDKの `order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell` とRPC・CLI・Wallet・Studioの受賞明細、現残高、旧Bondを同じ選択位置で比較。通常市場にFalconやEVMを要求しない。D07は独立に検証する。

### R01・R02・R20〜25・R30　C口支払と応答予約

- `4a90b145a9`。候補と受付、履歴再生で同じop12本体を走査し、実バイト数、受領書数、入出力、復号メモリ、未応答分の検査量を支払前に照合。受付時の原本照合は再復号せず順に比較。回帰 `source_payment_reserves_the_literal_op12_body_and_response_work_before_any_debit` で受領書0・1・2件、上限ちょうどと不足を比較。
- `31b035e0fd`。初回と追記の記録に既存Borsh形式の同一計算を使用。個別計算していた候補と保存時の記録長、補助原本、論理メモリ上限を共用。応答本体・開示・境界資料が入らなければ要求を引き受けない。既存の原本照合で実取引を確認。消費印、支払、残額、Caseと原本を同じ更新で戻す。回帰 `pending_source_duty_must_fit_the_actual_answer_and_its_prefix_material_before_acceptance`、`every_independent_byte_count_and_logical_heap_limit_accepts_t_and_refuses_t_minus_one`。上限を1下げた場合の拒否と事前計算の追加割当0を確認。
- RFC-0010 §11.1の新規Open、前任・次の順序・A/J固定目録を拘束する署名対象、C口の提供者別債権と終端支出を全口へ結ぶ部分は残る。r1の署名対象を拡張解釈せず、未割当分を留保。既存のUTXO・署名・DB構造を保つ。新版接続等の従来見積8〜16人日は今回の共通化分と別。

### 原資の保管、ブロックの認可、独立復旧

- R07・09・10・13・14・26、`9ebc83e2be`。既存のPublishとFirst、世代別原資、受取人、留保IDを選択履歴の支払監査で照合。逆順で旧世代の正額留保も一度ずつ消し込む。監査中だけの集合で永続残高は増やさない。`selected_refund_reopens_unused_storage_but_never_consumes_a_signed_provider_hold` は実施分5、未使用返金15と保管留保3・2・0を区別。欠落、別署名者、留保不一致で拒否。供給への同意だけでは個別の履行・不履行は確定せず、その原本からの実支払・不履行返金が残る。
- R03・04、`932f0a4f81`。GC2実効順序とSecurityParentを仮想状態、候補、EXEC、受付、再生で共有。未署名候補のgas算定は同じ親状態・順序・profile・DAA・blue scoreの予約結果を一度だけ再使用。再作成時は再予約。`security_parent_is_excluded_but_every_effective_round_and_annex_is_checked`、`reserved_template_gas_reuses_only_the_same_source_list_clock_and_parent_state`。最大構成のSCHEDULE初回24・TFO2の21に対するML-DSA-87の18件相当、旧CALL最大59に対するF003の8の共存は未解決。超過時は保留、上限は変更しない。
- R05・17、`5ee3b694a8`。起動時に観測した発行元の実ファイルと内容を署名許可の直前と確定時に再確認。喪失、同内容の別ファイル、差替えを停止。初回作成は競合した原本を上書きしない。承認済み直後継への更新と分離。`a_lost_or_copied_cold_issuer_cannot_be_recreated_on_either_side_of_the_final_seal`、`only_the_checked_successor_installation_may_replace_a_cold_predecessor`。初観測以前の履歴は推定しない。独立承認の原本、原因別の解除規則と検査器、全writerの停止・復帰の実証が残る。

### 統合確認

LLMarket `5a40444246` からRust 22ファイル +996/−290、新規回帰7件と既存回帰の追加条件。Studioは変更なし。統合先 LLMarket `283d1e03c0`、Studio `44faee8`、復旧枝 `84193b6da2`、仕様枝の仮マージに競合なし。累積構文確認はLLMarket Rust 850・Python 44・TOML 7・lock 1・JSON 3、復旧枝Rust 26、Studio Rust 30・TS/TSX 30。[合成API](t13-recovery-closure-api.md)は共通予約上限で未送信、回答採用なし。独立監査には算入しない。

[99行](t13-implementation-finish92.md)は実装確認77、要修正19、検証のみ1、承認・外部入力待ち2。①は型検査、ビルド、対象回帰、実動、R19独立監査、R63資源実測、R66性能検証を担当。T12移行、公開発効、実資金操作、配備、pushは実施していない。

<a id="handoff176"></a>
## 第176回　拘束UTXOの作成時点と候補の再検査

T13新規Genesis。仕様 `6261f0c428`、RFC-0012 §13・0009 §15.5・0010 §11、RFC-0016 §5.1・§11.9、RFC-0001のnative市場認可、ADR-0012・0016を継続。実装枝 codex/t13-implementation-finish92 の本体末尾 `e9ff408cd2`、Studio `e99ccd4`。復旧枝 `84193b6da2` は統合先に収録済み。①の[全46項目](t13-recovery-closure-drill.md#funds176)はこの差分では未実施。

### R01・02・20〜25・30

- `b5fd97d09d`。従来は復元時に確認していた作成DAAを、A口・C口の実入力、受理履歴の再生、資料供給照会、A・C・Jの終端照合にも適用。原資の現outpointと、初回または直前の消費で継続出力を作った取引ID・DAA、非coinbase、残額、返金先を共通検査する。役務交代やR2の位置で作成時点を更新しない。既存の入力証跡と供給側の原本は保持。
- `b8fc51d70c e9ff408cd2`。候補で先頭A口だけを検査する分岐を廃止。受付と候補が同じ選択親の認可量、C口の承認済み履歴とA口支出、追加入力を含む既存の拘束判定を共用する。A・C口は履歴を開く前にも照合。J口の自由支出、他の拘束口による手数料充当、競合する原資は認めない。GC2の供給照会は選択した実行台帳の親・世代・root・原本の接頭部とimport世代を確認。履歴が一時取得不能、または拘束集合の親が異なる場合は再試行。支払額や消費IDの確定は従来のUTXO差分と一緒に行う。
- 回帰 `live_source_read_and_payment_require_the_same_creation_point_after_rotation`、`accepted_poster_debit_requires_the_original_lock_and_populated_fee_inputs`、`payer_signed_partial_op12_projects_without_inventing_acceptance`、`expired_poster_refund_replays_both_legs_and_the_same_selected_cursor`、`selected_assignment_coin_requires_the_original_or_exact_paid_continuation_at_the_same_cut`。同額でも旧位置、別index、別作成時点なら拒否。正しい継続出力のみ通す。
- `stale_empty_lock_projection_defers_until_the_guarded_ledger_matches`、`template_refresh_rechecks_a_new_lock_on_a_secondary_fee_input`、`malformed_assignment_money_projection_fails_closed_in_the_shared_filter`、`native_bond_exit_local_retry_retains_pool_descendants_and_never_spins_template_cleanup`。古い空集合も保留し、再取得後に再判定。候補の初回と補充を両方確認。
- r1で認証されない前役務・世代、A/Jの追加目録、Cの受付・検査費受取権は推定しない。新版契約への明示的な割当と、原資別の全口閉鎖・実返金・責任解除・最大負荷での一括処理が残る。

### R07・09・10・13・14・26

`e01ac3e765`。GC2で新規申立がない時も資料だけが未解決なら原期限の拘束時点で判定不能とし、既払要求を維持。未公開で資料台帳が生成されない場合は、G14承認前から不成功または繰越拘束までの連続した選択履歴で専用入金の不存在を確認。欠落を残高ゼロとして扱わない。`quiet_published_lock_carries_a_material_only_failure_and_preserves_the_paid_request`、`no_publication_preserves_the_failure_cut_without_assuming_a_missing_ledger_is_empty`。個別保管者の完了・失権を証明する原本、既払控除から実際の自動払出しへの接続は未完。

### R03・04、R05・17

- `cf8f74c761 d7c0165629`。TFO2供給役V2/V3、アーカイブV1/V2の見積に発効時の認可量検査を追加。供給役V2の未定入力は最低1入力まで。旧CALLのCLI・WASM署名前にも適用し、予算宣言付きCALLには既存の専用判定を維持。`supplier_plan_archive_draft_and_signed_family_agree_at_capacity`、`family_plan_preserves_payer_shape_and_rejects_missing_or_conflicting_inputs`、`falcon_legacy_pre_sign_quote_tracks_the_source_boundary_without_arming_any_genesis`。4見積を使う通常クライアントは未確認。発効表は空。TFO2全4役21・SCHEDULE最大24と換算上限18、旧CALL最大時の内部59と専用枠8の不整合が残る。
- `c9d22554ad`。初回管理履歴の確定前に無権限の発行元を用意し、中断後は原本で再開。確定後の喪失は再発行せず停止。`first_issuer_preparation_survives_interruption_without_granting_a_writer`、`an_issuer_lost_before_the_first_restart_scan_cannot_be_minted_again`。初観測前の同内容の置換、原因別の解除、独立承認と全writerの停止・復帰の確認が残る。公開搬送の権限は追加しない。

### M01・03と統合

前回の直接付与を再確認。対象のv8契約では元JobとFinalから登録済みpayout_payloadを復元。成熟候補と成熟時のcheck_capacity、install_market、永久LPの履歴確認は同じ宛先を使う。旧Bondの残高と現在のWalletの合算を新規売りに使わない。`direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell` と[第175回](#handoff175)を継続。今回の追加で既存の配分や公開発効を変更していない。

`4d0eec99a2` からRust 30ファイル +950/−187、新規回帰10件と既存回帰の追加条件。統合先 LLMarket `6f285d48b3`、Studio `44faee8`、復旧枝と仕様枝との仮マージで競合なし。共有のprocessor.rsとtemplate.rsは前回の仮統合結果に今回分を重ねても同じツリー。構文確認はLLMarket Rust 851、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。[合成API](t13-recovery-closure-api.md)は共通予約上限で未送信、採用なし。

[99行](t13-implementation-finish92.md)は実装確認77、要修正19、検証のみ1、承認・外部入力待ち2。①が型検査・ビルド・回帰実行・同一会期の実動とR19独立監査、R63資源実測、R66性能検証を担当。T12移行、公開発効、実資金操作、配備、pushは実施していない。

<a id="handoff177"></a>
## 第177回　受理した原資の照合とPOSITION付与前の残高検査

T13新規Genesis。仕様枝 `6261f0c428`。第176回 `fd9897268a` の後続。以下は実装と回帰コードの静的照合。①の[全46項目の同一会期](t13-recovery-closure-drill.md#funds177)は未実施。

### M01・M03　同じnative受取先での成熟と売却

- `1f38ea9425`。成熟候補と成熟時の事前検査では宛先の加算上限だけを調べていた。今回、各購入直前のholder合計を渡し、付与時と永久LP再生時にも同じ `miner_balance_after` を使用。正しい差額でも当時の既存残高が市場全体の保有量を超えれば原資控除前に拒否する。後続売却後の現在残高から支払を推定しない。
- 受理時のv8対象契約は元Job・Finalに固定した登録済みpayout_payloadへ成熟・責任解除・購入成立後に直接加算。既存の `destination` と `wallet_position`、本人のML-DSA-87入力を検査する `accepted_for_market` を継続。旧Bond残高の自動合算、追加署名、移転手数料、追加nonceはない。D07の独立認可と発効条件を維持。
- ①は `maturity_capacity_rejects_a_destination_above_live_holders_before_debit`、`wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart`、`direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`mdc24_issue_position_and_permanent_lp_share_one_reversible_journal`、`permanent_lp_reopens_original_curve_without_turning_receipt_into_balance`、`order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell` を実行。付与前後、同一宛先の再送と別Bond、署名付き売却、未成熟と予約、撤回・再生を比較する。

### R01・02・20〜25・30　A口とC口の受理順と実入力

- `edcd5219dd 2293e34e4c`。A口とC口の入力額、出力、実手数料、入力原本、搬送取引を既存のAssignmentUtxoDebitV2で照合。Full受理時に選択親、搬送ブロックと受理順を結び、C口も別の書込経路が保存する位置とDAAに照合。候補の位置は未確定。先頭の順序0と区別する。
- `47d1ca9cbf`。従来はA口が候補を複製して無予約のリストに追加し、C口だけが候補索引と受理リストの容量を予約していた。両口の索引と受理リストを共通化。A口の可変領域は候補保持時から計上し、置換・棄却分を解放。受理分は複製せず移動し、原子的なUTXO差分と照合が済むまで予約を保持。型に基づく予約であり物理実測はR63で別判定。永続形式、経済配分、署名は変更なし。
- `case_preview_binds_once_to_the_actual_acceptance_position_and_fee`、`case_source_full_carrier_and_populated_boundary_must_match_the_same_payment`、`assignment_utxo_debit_requires_matching_rooted_settlement`、`accepted_assignment_lists_move_payload_and_release_rejected_candidates_on_rewind`。搬送位置、署名済み取引、入力、手数料の差替えを拒否。受理順と予約の返却を確認する。
- r1で認証されない旧役務・世代、A/Jの追加目録、Cの受付・検査費受取権は推定しない。新版の原本への割当、提供者別の全額精算、実返金、責任解除と最大負荷時の一括処理が残る。

### R07・09・10・13・14・26　GC2不成功時の支払履歴

`1b3db294e8`。未公開では選択した不成功時点と拘束を経てOriginalまで履歴を逆にたどり、申立台帳の不存在を確認。公開後の初回申立なしでは双方の入金履歴を再照合。資料の要求と応答の手数料を選択位置の前後で二度数えない。原本の接頭部が不足する場合は再取得待ち。保管者別の完了・失権原本、既払控除と自動払出しの接続が残る。回帰は `unpublished_failure_requires_the_selected_miss_and_original_before_closing_the_payment_walk`、`published_without_first_reopens_both_empty_deposit_cuts`、`physical_material_pair_is_counted_once_on_its_own_side_of_the_miss`。

### R03・04とR05・17

- `c6849e50a8`。SCHEDULE署名・原資・自動予約・加入の前に観測親のDAAで認可上限を判定。CLIのscheduleQualificationで全役Ready時のVSS前の24検査・173,256バイトと上限131,072バイトを区別。発効表は空。TFO2全4役21と換算上限18、旧CALL内部59と専用枠8、VSSを含む全体上限の整合が残る。`schedule_creation_prices_unanchored_plans_without_applying_a_future_or_missing_release`、`schedule_diagnostic_separates_the_observed_point_from_full_ready_capacity`。
- `769867bae0`。通常の新しい管理世代に発行元の物理識別情報を保存。初回走査前にも保管先と記録を照合し、中断後は記録済みの未公開後継だけを設置。旧記録の欠落と全喪失、同じデバイス・inodeの再利用は識別できない。全writerの停止と独立承認後の復帰、原因別の解除が残る。公開搬送の権限は追加しない。`local_management_detects_a_copied_issuer_or_marker_before_the_first_scan`、`a_foreign_custody_copy_cannot_be_used_to_write_a_local_incident`、`only_the_recorded_pending_issuer_can_finish_an_ordinary_cold_restart`。

### 統合と未実施項目

Rust 25ファイル +1051/−141、新規回帰11件と既存回帰の拡張。LLMarket `6f285d48b3` の外部手数料一覧との競合1件を `2293e34e4c` で解消。復旧枝 `84193b6da2` と仕様枝を含む仮マージで競合なし。前回の仮統合結果に今回分を重ねても同じツリー。共有のpaid_submission.rs、common_keys.rsも仮統合後に構文確認。Studio `e99ccd4` は変更なし、統合先 `44faee8` と競合なし。構文確認はLLMarket Rust 854、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。[合成API](t13-recovery-closure-api.md)は予算の予約上限で未送信、採用なし。Court担当の利用上限到達後は主担当が修正と静的確認を引き継いだ。

[99行](t13-implementation-finish92.md)は実装確認77、要修正19、検証のみ1、承認・外部入力待ち2。①が型検査・ビルド・回帰実行・通常会期の実動、R19独立監査、R63資源実測、R66性能検証を担当。T12移行、公開発効、実資金操作、配備、pushは実施していない。

<a id="handoff178"></a>
## 第178回　元の返金期間・資料対価の受理位置・認可量・発行元の復旧

T13新規Genesis。第177回 `9b32c6d6f8` からの差分。[99行](t13-implementation-finish92.md)は実装確認77、要修正19、検証のみ1、承認・外部入力待ち2で継続。[①の全46項目と追加条件](t13-recovery-closure-drill.md#funds178)は未実行。

### R01・02・20〜25・30　原資拘束の再照合

- `dba3e3241c`。C口初回の原資・同意・受理先を照合する4か所を共通化。Assignmentより後に登録し、原資拘束より前の選択ブロックにあることを検査。登録が主張する受付期限も元契約の上限内とする。支出前は現Rと継続時のR2の両方に元の返金期間と巻戻し余裕を要求。全額消費時は現Rを確認し、R2枠は使わない。行だけの構造復元では正の返金期間が残ることまで検査し、原契約が必要な支出や全履歴の復元を代替しない。
- `82aebe1aa2`。A口の部分支払・未使用返金で現Rを検査する個別条件を既存の順方向・逆方向の検査に統合。元の確保期限を維持。J口は新旧の役務と個別拘束、継続時のR2を元の返金期限まで照合。端数や巻戻し余裕で返金期間を短縮しない。A・C・J口の終端と支払の再生には元契約の同じWindowを渡す。UTXO・署名・支払journalの形式、経済配分は変更なし。
- ①の回帰は `relay_keeps_the_entire_original_refund_window_before_rollback`、`initial_case_relay_binds_the_exact_result_consent_and_case_coin`、`prior_join_must_still_cover_refunds_when_the_next_prover_takes_over`、`retained_cursor_reopens_the_original_or_rotated_reservation_for_its_own_purpose`、`expired_poster_refund_replays_both_legs_and_the_same_selected_cursor`。同じ時計や金額だけでの置換を拒否。
- r1は先代・次の序数・交代目録を署名しないので、Joinの受付拒否を維持。新版の原本割当、A/Jの追加目録、Cの受付・検査費の権利、交代前の役務別全額精算・本人返金・責任解除の接続が残る。新しいwireや公開権限は追加していない。

### R07・09・10・13・14・26　資料対価と返金

`e1d5175355`。GC2の通常の確定と不成功処理、CourtPaymentAuditV3の逆算で同じ終端位置を使用。既存の債権IDを資料ごとの受理位置、判断・返金時の選択時計と突合。支払キューを後で消化した時刻で代用しない。失権を申告しただけでは持分が丸めで0でも返金に回せない。①は `reverse_payment_uses_the_selected_part_position_and_exact_terminal_clock`、`a_failed_provider_set_cannot_redirect_a_native_hold_even_if_the_share_rounds_to_zero`、`selected_refund_reopens_unused_storage_but_never_consumes_a_signed_provider_hold`。Publish・First・Nextに保管者別の完了・失権確定の認証原本がなく、保管料の自動支払と失権分の返還を留保。

### R03・04とR05・17

- `bf2034a33d`。TFO2の保存行で最大3回重複していた供給者・資金提供者の署名検査を、不変状態を1回復元する範囲で1組に集約。計量時は2件を先に予約。価格、期間、在庫、個別・全体日程は再導出。①は `retained_supplier_charges_both_roles_once_per_walk_and_never_reuses_a_failed_pair`、`family_supplier_joint_signatures_bind_scope_prices_and_horizons`、`family_supplier_ordinary_native_original_and_financial_transitions`。単独インポート時の全体計量、発効表とTFO2・SCHEDULE・旧CALL最大構成の上限は未解決。
- `63a0c9d61e`。新規ローカル管理では保管先をcustody/v2に固定。復旧時の最初の退避元まで直接先代と物理識別行を照合し、全行喪失時は旧版に戻さない。v1を書き換えず、物理識別情報を他ホストや合意状態に持ち出さない。①は `loss_of_all_bound_issuer_rows_cannot_select_the_legacy_reader`、`bound_issuer_history_requires_every_direct_original_after_the_stopped_directory_moves`。旧版の元からない証跡、同一物理識別値の再利用、管理記録全体の巻戻しは単独識別外。原因別の解除条件、独立承認原本、検査器、全writerの復帰実証が残る。

### Wallet直接付与と統合

仕様枝 `6261f0c428`。既存の対象v8の元Job・Finalとpayout_payload、成熟時の容量、Walletへの加算、永久LP、本人ML-DSA-87入力、SDKとStudioの受賞由来・現残高の区別を再照合。今回の変更で再実装なし。①は `wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart`、`direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell` と第177回の旧版回帰を継続する。

Rust 28ファイル +636/−198、新規回帰7件と既存回帰の拡張。LLMarket `6f285d48b3`、復旧枝 `84193b6da2`、仕様枝を含む仮マージで競合なし。前回の仮統合に今回分を重ねた結果も一致。Studio `e99ccd4` は変更なし、統合先 `44faee8` と競合なし。構文確認はLLMarket Rust 855（関数内のinclude断片1件を含む）、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。[合成API](t13-recovery-closure-api.md)は予算の予約上限で未送信、採用なし。型検査・ビルド・実証、R19独立監査、R63資源実測、R66性能検証は①が担当。T12移行、公開発効、実資金操作、配備、pushなし。

<a id="handoff179"></a>
## 第179回　先代の予約、未払とWalletへの付与

T13新規Genesis。仕様枝 `6261f0c428`。第178回 `0e636eef05` 以降の[99行](t13-implementation-finish92.md)は実装確認77、要修正19、検証のみ1、承認・外部入力待ち2。下記は静的確認。[①の全46項目と追加条件](t13-recovery-closure-drill.md#funds179)は未実行。

### M01・M03　Wallet直接付与

`2c78f6fbaa`。RFC-0016 §5.1の対象版では元の確認記録から選択親、Final位置、発行DAAを取得し、POSITIONの宛先判定で元Jobの購入条件を再利用する。発行元の違い、Finalより早い発行、元の期限を越す発行は拒否。確認記録・UTXO・署名・DB形式を変更せず、成熟前検査、内部購入、永久LP復元、受取先の読取に同じ判定を使用。対象外の旧Bond残高は移さない。ML-DSA-87の本人入力を使う市場とD07を分け、受取人へ中間移転を要求しない。

①は `preallocated_confirmation_slot_never_grows_when_filled_or_accepts_truncated_vectors`、`wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart` の変更と、`direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`mdc24_issue_position_and_permanent_lp_share_one_reversible_journal`、`permanent_lp_reopens_original_curve_without_turning_receipt_into_balance`、`order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell` を確認する。

### R01・02・20〜25・30　先代の予約

`6b00fa347c`。A・Cの先代2行を取り出す2か所を統合し、登録と履歴再生で精算時の拘束検査を共有。Aの元確保期限と後継の余裕を照合し、Cの返金終端は元Openの責任原本から取得。Caseを先代の認可・保管と同じ位置まで戻し、元の資金出力、責任、予約と選択した支出由来の継続予約を照合。新規の未拘束Cの条件は維持。C後継だけにCaseの読取1件と保持領域を追加した。初回・継続・欠落は `case_successor_reopens_the_original_reservation_even_when_the_balance_matches`、`registration_reopens_collected_predecessor_rows_only_in_their_own_history`、`retained_cursor_reopens_the_original_or_rotated_reservation_for_its_own_purpose`、`case_relay_requires_original_open_and_registration_replay_budget`。r1の署名に先代・次の序数・交代目録がないため新規Joinを開けない。A・Jの目録、Cの受付・検査費の権利、交代前の役務別全額精算、本人返金・責任解除の通常経路が残る。

### R07・09・10・13・14・26　保管留保と不成功

`ec14545529`。GC2の復元と不成功照合は保管予約を出資元ごとに再読。撤回前と再適用後の子の未払に原残高と今回の加算が残ることを確認する。①は `same_edge_failure_requires_the_actual_child_credit_and_replay_preserves_the_prior_row`、`selected_service_credits_merge_once_then_drain_and_restore_with_the_parent`、`storage_reopen_requires_the_original_publication_and_held_first_after_release`、`selected_refund_reopens_unused_storage_but_never_consumes_a_signed_provider_hold` を確認。予約と初回の資料だけでは保管者ごとの履行・失権を判定できない。保管料の実支払、失権分の返金、不成功時の全口自動精算が残る。

### R03・04とR05・17

- `2384dd1bbb`。SCHEDULE両版の新規見積に支払署名1件を含める。確定した子時計を用い、手数料選択後にも再照合。受付・再生には再加算しない。①は `schedule_opening_preview_and_paid_replay_count_the_same_payer_before_any_signature_retry`、`tx_preview_checks_the_accepting_evidence_fence_and_requires_a_matching_child_clock`、`both_schedule_openings_keep_the_quoted_generation_until_dispatch` を確認。複数搬送・全ブロックの照合とSCHEDULE初回24件、TFO2履歴込み21件、旧CALL 59対8の超過構成が残る。未発効の上限表は変更なし。
- `9272dd1034`。外部writerは復旧履歴の検査前後に同一ファイルから発行原本とgenesisを再読。CLI引渡しで旧ロックを保ちながら許可を再取得する。①は `live_publication_is_reread_after_review_and_handoff_rechecks_the_stop`、`recovered_writers_check_every_original_even_before_the_next_daemon_poll` を確認。原因別の未採択の解除条件、実原本、独立承認と全writerの復帰実証が残る。

### 統合

Rust 27ファイル +701/−190、新規回帰6件と既存回帰の拡張。LLMarket統合先 `6f285d48b3`、復旧枝 `84193b6da2`、仕様枝を含む仮マージで競合なし。前回の仮統合に今回分を重ねた結果も一致。Studio `e99ccd4` は既存の読取を維持し、統合先 `44faee8` と競合なし。構文確認はLLMarket Rust 855（関数内のinclude断片1件を含む）、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。[合成API](t13-recovery-closure-api.md)は共通予算の予約上限で8件ともプレビューのみ、回答・採用なし。型検査、ビルド、実動検証、R19独立監査、R63資源実測、R66性能確認は①が担当。T12移行、公開発効、実資金操作、配備、pushなし。

<a id="handoff180"></a>
## 第180回　元出力の再利用防止と支払履歴、Walletの再照合

T13新規Genesis。基点 LLMarket `41ef2d0e8a`、Studio `e99ccd4`。仕様枝 `6261f0c428`。99行は実装確認77、要修正19、検証のみ1、承認・外部入力待ち2。[全46項目](t13-recovery-closure-drill.md#funds180)は①の実施待ち。通常経路の未接続部分を残したまま判定を上げていない。

### R01・02・20〜25・30

- `bfc8f04ff4`、`7431dd35ec`。選択親のSelectedFundingV2と再起動・IBDのcheck_restored_utxos_v2が同じA・C・Jの元出力、現出力、残額、受理順を読む。入金と全額精算で他用途の拘束照合を共有。通常読取で旧出力を一時集合に保持し、未決escrowとの突合を現出力ごとの走査から全体で一度に変更。旧担当分も照合し、永続表・署名・UTXO形式の追加なし。
- 復元時は同一元出力の2行目以降も支出DAAと総減額の上限を検査。途中出力と債権ごとの金額・受取人は元のjournalと個別支払原本で別に照合する。①は `selected_locks_reject_spent_original_reuse_in_either_order`、`selected_assignment_coin_requires_the_original_or_exact_paid_continuation_at_the_same_cut`、`full_case_reopens_equal_price_units_in_accepted_order_and_restores_both_receipts`、`retired_join_posts_worker_fee_and_returns_personal_capital_only_to_the_original_payer` を確認。
- RFC-0010 §11の新規Openと後継の固定目録を拘束する契約、役務完了の全原本、閉鎖から全口のFull通常支出までが残る。現行の受理原本はv2 r1に限定され、first_archiveは同版を拒否する。既存r1に新規の解除権限を作らない。既存R・R2・Fullと終了予約を再利用する新版接続の従来見積8〜16人日は共通化と別。未割当のwire番号や署名domainは追加しない。

### R07・09・10・13・14・26

`b0a04c3788`。GC2のCourtPaymentAuditV3が履歴の各支払行の前後を逆順に復元し、初回・後続の搬送、裁定費、返金と照合。書込・正順再生の加算検査を再利用する。①は `an_unrelated_addition_cannot_replace_a_missing_first_credit_or_the_old_drain`、`same_block_reuse_detaches_the_refund_before_attributing_a_merged_delivery_output`、`selected_refund_reopens_unused_storage_but_never_consumes_a_signed_provider_hold`。保管者別の履行・失権原本に基づく実支払と不成功時の返金は未完。欠落時は留保し原本取得後に再開。

### M01・03とD07

`379555656d`、Studio `5760f2d`。SDKのread_holdingsでWalletと旧Bondの再読を共通のcheck_accountに通し、旧Bondの許可量変更を検出。保護点のないpendingとsafetyStopの混在をSDKとStudioで拒否。停止・nonce上限では旧表示から売却量を復活させない。①は `wallet_and_legacy_bond_must_agree_on_a_publication_stop_even_without_a_safe_prefix`、`latest_account_must_match_the_committed_owner_and_selected_settlement_contract`、`order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell` とStudioのposition-observation.test.tsの保有量・旧Bond・直接付与を確認。受取先、購入の経済配分、通常市場のML-DSA-87と独立したFalconの条件は変更なし。

### R03・04とR05・17

- `fa035f911d`。IBDのEVM先行処理を認可上限の適用直前で切り、選択親から複数搬送元の合算引当て後に実行する。①は `ibd_speculation_stops_before_the_first_combined_reservation`。全ブロック、旧CALL、SCHEDULE初回、TFO2履歴付き超過構成とtraceの照合が残る。未発効の認可表は変更なし。
- `dfce1c21e8`。CLI送信意図・署名監査の同期後と短い書込みの続きで発行元を再照合。消費履歴は残す。①は `dispatch_rechecks_after_persisting_intent_and_cannot_downgrade_a_held_writer`、`stop_during_audit_withholds_the_signed_response_and_preserves_an_existing_refusal`、`a_short_signer_write_requires_fresh_custody_before_sending_the_tail`。未採択の解除条件、実原本、独立承認後の全writer復帰の照合が残る。

### 統合

LLMarket Rust 15ファイル +708/−126、新規回帰8件と既存回帰拡張。Studio TS 2ファイル +20/−4。統合先 `8fb7ba0493`、Studio `44faee8`、復旧枝 `84193b6da2` と仕様枝を含む仮マージで競合なし。共有のprocessor.rsは統合後も構文確認。全差分の構文確認はLLMarket Rust 857（関数内断片1件含む）、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。[合成API](t13-recovery-closure-api.md)は共通予約額不足で8件ともプレビューのみ。回答・採用・課金なし。型検査、ビルド、実動検証、R19独立監査、R63資源実測、R66性能検証は①。T12移行・公開発効・資金操作・配備・pushなし。

<a id="handoff181"></a>
## 第181回　売り予約中のWallet直接付与、署名済みの原資と返金先

T13新規Genesis。LLMarket基点 `23a51c9df2`、Studio `5760f2d`、仕様 `6261f0c428`。99行は実装確認77、要修正19、検証のみ1、承認・外部入力待ち2。[全46項目](t13-recovery-closure-drill.md#funds181)は①の実施待ち。部分修正だけで判定を変更していない。

### M01・03とD07

`af8790a505`。RFC-0016 §5.1・§11.9。成熟候補と成熟時の事前計算、即時・後続の内部購入の書込でfill_accountを共有。直接付与先は従来の適用版と登録受取先から決定。従来はWalletの自由量だけで上限を照合していた。現在は市場照会のchecked_holdingsを再利用し、同じモデル・受取先の売り予約と自由量の合計をその時点のholdersと照合する。残高に加算するのはMiner分だけ。既存の索引を点読し、注文板の走査や新規口座を追加しない。旧版のBond残高、nonce、手数料、署名条件、永久LPの保存形式は維持。

①は `direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas` の売り予約中と部分約定後の分岐、`maturity_capacity_rejects_a_destination_above_live_holders_before_debit`、`wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart`、`mdc24_issue_position_and_permanent_lp_share_one_reversible_journal`、`permanent_lp_reopens_original_curve_without_turning_receipt_into_balance`、`order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell` とStudioのposition-observation.test.tsを確認。直接付与の部品回帰は受取先を明示する。自然受賞・認証原本からの受取先復元、実際の払出し・両IBDは別に同一会期で追う。

### R01・02・20〜25・30

`cbc39c0215`。初回A・C・Jと継続の原契約IDをFundingRelayCustodyRowV2のcheck_pairで署名対象と照合。選択履歴の復元に既存のcheck_predecessor_package_v2を用い、A・Cで初回保管が退役しても途中のR2が残る場合は未閉鎖の現出力用の拘束を必須とした。全原本のない旧協調方式を残高からR方式と判定しない。交代時のJの継続予約にはAと同じ算出処理を使い、元のJ予約とJ用の保管予約を入力する。①は `bound_personal_and_case_relays_keep_the_identity_in_the_signed_target`、`native_fixed_row_scanner_matches_all_targets_and_optional_bound_package`、`retained_middle_rotation_requires_the_live_package_after_initial_custody_retires`、`retained_cursor_reopens_the_original_or_rotated_reservation_for_its_own_purpose`。

RFC-0010 §11の新規Open・後継では前任、交代順、追加目録を拘束する版が必要。v2 r1の署名にこれを補完できない。未割当wireや署名domainを捏造せず、r1の新規交代と閉鎖の拒否を維持した。既存のR・R2・Fullと終了予約を再利用する新版の受付から全額支出、役務原本の接続は未完。従来の8〜16人日見積は既存残件分で、今回の共通化とは別。

### R07・09・10・13・14・26

`9cb8ed4249`。Journal::finishで今回の終端についてPublishとFirstを再読してから支払キューに渡す。単独開始、選択済みescrow、裁定でも元の保管者別配分・搬送・裁定費・返金先を照合。①は `first_preflight_binds_the_full_signed_price_even_with_equal_deposits`、`writer_checks_the_signed_storage_split_before_posting_an_abandonment_refund`、`escrow_reopens_the_selected_provider_and_cannot_import_a_forfeiture`。現行Publish・First・Nextには提供者別の保管履行・失権を認証する原本がない。G14応答や入力不足から推定せず、保管料の実払・失権返金は留保する。

### R03・04とR05・17

- `0497a1afcc`。SCHEDULEの同一計画の署名を再送間で合算。TFO2の見積と草案でFPR2受付の順序条件を共有。①は `interleaved_schedule_enrollments_resume_only_their_own_paid_subtotal`、`cold_qualification_binds_the_original_seal_after_ring_rotation`、`history_family_capacity_preserves_both_alias_checks_and_the_actual_inputs`、`family_plan_preserves_payer_shape_and_rejects_missing_or_conflicting_inputs`、`legacy_checks_keep_the_original_gas_domain_until_activation_and_refuse_unbounded_coexistence`。旧CALL最大59回対8回、SCHEDULE初回24件、TFO2履歴付き4役21件＋入力は現行上限に収まらない。発効表は空のまま。
- `790639affa`。remote minerの試行署名・履歴同期後・保管依頼とブロック送信再開で選択Genesisの権限を再照合。①は `stopped_block_dispatch_distinguishes_a_local_hold_from_an_unknown_delivery` と `stopped_provider_dispatch_never_continues_an_incomplete_signed_frame`。送信前はHeld、待機後はUnreachable。実原本、独立承認、全writer復帰と未採択の解除条件が残る。

### 統合

LLMarket Rust 26ファイル +676/−116、新規回帰8件と既存回帰拡張。Studioは変更なし。統合先 `8fb7ba0493`、Studio `44faee8`、復旧枝 `84193b6da2` と仕様枝を含む仮マージで競合なし。累積差分の構文確認はLLMarket Rust 859（関数内断片1件含む）、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。[合成API](t13-recovery-closure-api.md)は共通予算残が必要予約額未満で8件ともプレビューのみ。採用・課金なし。型検査、ビルド、実動検証、R19独立監査、R63資源実測、R66性能検証は①。T12移行・公開発効・資金操作・配備・pushなし。

<a id="handoff182"></a>
## 第182回　永久LP直前の売り予約、A・Cの支出位置、Court返金とP2払出し

T13新規Genesis。LLMarket基点 `a31755da7a`、Studio `5760f2d`、仕様 `6261f0c428`。99行の実装確認77、要修正19、検証のみ1、承認・外部入力待ち2を維持。[全46項目](t13-recovery-closure-drill.md#funds182)は①の同一会期で実施する。今回の変更で合格にした項目はない。

### M01・03とD07

`b2b8e6f792`。前回の成熟候補・書込時の照合に加え、永久LPの直後の市場とWalletの2行を適用する直前、逆向きでは両行を戻した直後に既存のWallet照会を使い、自由量＋売り予約が購入直前のholders以下かを検査。途中までの再生は指定範囲外を読まない。支払先の正当性は引き続き受付版、元Claim・Ticket・Bond・Final、支払位置とLPの差分で照合する。売却後の残高から支払を推定しない。新たな永続索引、取引、署名、nonce、手数料なし。旧Bond、Account・EVMのFalcon認可とD07は維持した。

①は `direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas` の全量予約・部分約定の両分岐を実施。自由量をholdersと同じにし、付与の前後差は正しい場合も予約込みで超過なら拒否する。通常の受賞から売却までは[前回の回帰](#handoff181)も継続。部品試験だけで自然受賞や両IBDの一致を判定しない。

### R01・02・20〜25・30

`e7749b42b9`。実行済みのOpenまたは最後のA支出の直前から署名済み登録と保管原本を取り直す。後続JoinやCの支払でAの支払位置を進めない。Cの既存の2署名検査をAと共有し、Aの元契約5条件と部分支出間の原資照合を既存の検査に集約。A・Cの過去の支出は後続支出を確認したうえで回収済みの両行欠落を許す。現出力と終端で固定したA・C・Jは両行必須。片方欠落は再取得、両行が揃って別内容なら拒否。手数料、報酬、保持期間、実行上限を変更していない。①は追加の2署名と履歴読取を含む上限を照合する。

回帰は `poster_relay_follows_open_and_the_actual_debit_not_a_later_control_at_the_same_daa`、`selected_rotation_requires_the_literal_authorization_and_bound_image_until_spent`、`missing_payment_history_is_recoverable_but_a_replaced_relay_is_invalid`、`settled_and_pending_cursors_cannot_lose_their_selected_relay_pair`、`expired_poster_refund_replays_both_legs_and_the_same_selected_cursor`。RFC-0010 §11の後継を署名で拘束する新版のOpen・交代順・固定目録と全額精算の接続が残る。v2 r1の署名を拡大解釈せず、既存のR・R2・Fullを再利用する方針と既存残件分8〜16人日の見積を維持。

### R07・09・10・13・14・26

`fef882411b`。SDKのcourt_storage_with_funding_v3とCLIのgc2-court-storageで、元の搬送・裁定・保管費から未使用分を原資ごとに再計算。返金ID、宛先、額、終端ブロックと選択履歴を突合。履歴不足ならretryCursorで同じ頁を再取得。保管履行・失権の署名原本はPublish・First・Nextだけでは足りず、G14応答で代用せずawaitingProviderEvidenceに留める。

回帰は `first_delivery_is_visible_before_any_provider_share_is_released`、`page_refunds_follow_their_credit_ids_even_when_a_provider_is_the_payer`、`missing_history_retries_the_same_storage_page_without_carrying_old_payments`、`resumed_storage_reopens_billing_only_for_visible_reservations`、`storage_reopen_requires_the_original_publication_and_held_first_after_release`。

### R03・04とR05・17

- `002f2e5a8e`。SCHEDULE V1/V2で登録再検査と選択済みReadyの重複を含む実数、最小不足分を支払前に合算。TFO2 V2/V3の見積と資料構築で役の決定を共有。`fee_preview_skips_full_ready_and_failed_enrollment_copies_before_selecting_a_sibling`、`selected_roles_skip_overfull_history_before_reserving_a_sibling_quote`。下限での除外後も実数検査が必要。旧CALL最大59対8、初回登録8＋Ready16対18、履歴付き4役21＋入力の超過は未解消。発効表を変更していない。
- `a8e4af20fb`。P2のSDKとCLIで4観測者の保護標本を別々に保持し、共通承認点を照合。署名前、escrow確認後、送信と応答の再確認で停止、封印、ロック元、原資、未応答記録を再検査。結果不明の送信は再送しない。`active_payout_rejects_an_older_valid_seal_a_stop_and_a_replaced_directory`、`payout_stop_during_escrow_confirmation_preserves_only_the_signed_original`、`payout_requires_one_anchor_across_four_independent_publications`、`issuer_loss_withholds_only_before_transport_and_never_repolls_a_consumed_payment`。全writerの復帰、実原本と独立承認、原因別の未採択条件と負荷実測が残る。

### 統合

LLMarket Rust 25ファイル +1049/−152、新規回帰13件と既存回帰拡張。Studioの変更なし。LLMarket統合先 `8fb7ba0493`、Studio `44faee8`、復旧枝 `84193b6da2` と仕様枝を含む仮マージで競合なし。累積の構文確認はLLMarket Rust 863（関数内断片1件含む）、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。[合成API](t13-recovery-closure-api.md)は必要予約額に届かず8件ともプレビューのみ。採用・課金なし。型検査、ビルド、回帰実行、実動検証、R19独立監査、R63資源実測、R66性能検証は①。T12移行、公開発効、資金操作、配備、pushなし。

<a id="handoff183"></a>
## 第183回　登録署名と実原資の復元、Court配送原本と認可

第182回 `3defcfd1f8` からの差分。T13新規Genesis。要修正はR01系9、R06系6、R03系2、R05系2。実装確認77、要修正19、検証のみ1、承認・外部入力待ち2。署名と原本の検査を追加した範囲だけでは親課題を完了扱いしない。[全46項目の追加確認](t13-recovery-closure-drill.md#funds183)。

### R01・02・20〜25・30

- `28b55ceeb8`。R登録とスナップショット・公開読取の復元で verify_pair を共有。目的署名に加え、同じAssignmentと実outpoint、金額、本人鍵からop12の通常支出署名を再検査。復元の登録対あたり署名計数は1から2。既存の復号後の予約領域を使う。選択枝、Full、原資、手数料の検査も維持。回帰 `served_relay_rechecks_both_signatures_even_when_all_material_links_and_roots_agree`、`structural_restore_requires_complete_same_material_and_one_purpose_per_outpoint`。
- `4c42afded5 e7feffc890`。差分の登録対の隣接、初回拘束前後の不変な署名原本、A口とOpen、C口とUse・Result・Caseの対応を確認。C口は初回書込と撤回時にも保存状態と同じ検査で元契約、金額、支払人、期限を照合。旧契約で登録対がない場合を維持。R2は後続の実支出を必須とする。回帰 `relay_delta_restores_the_same_pair_and_never_installs_an_orphan_or_resigned_image`、`initial_relay_cannot_outlive_a_cut_through_open_or_bind_result`、`case_funding_replay_distinguishes_a_legacy_coin_from_one_half_of_a_relay`。
- RFC-0010 §11の署名済み交代前原本、交代順と固定目録がr1 Openにはない。受理版を読み替えず、Jの新たな拘束や役務交代、不成功時の最終払戻しに必要な原本が欠ければ保留。新たな署名対象・搬送版が必要な部分は第182回までの分離を維持。

### R07・09・10・13・14・26

`a4791e23b4`。CourtのJournal::finish、履歴復元と逆順監査で世代別のFirst・Nextの受理位置、実原資、支払人、配送先、本文、累積量の検査を共有。受理済み原本が欠ければ保管料留保・配送費・返金転記前に止める。未着のまま期限に達した場合は受理済みの範囲のみ。Publishと配送受理から各保管者の履行や失権を推定しない。提供者別の署名原本と実精算が残る。回帰 `missing_next_holds_the_delivery_and_lock_refund_until_the_exact_carrier_reopens`、移設・強化 `an_older_part_cannot_follow_a_new_slot_generation_even_at_the_same_clock`。

### R03・04、R05・17

- `90343f3f4e`。SCHEDULE矛盾証拠の同一freeze登録署名を2回から1回にし保存済み全席の鍵を順に照合。認可表が有効な場合は候補DAAの資格判定済みの枝で署名2件と支払1件を見積もる。発効表は空のまま。初回登録8＋Ready16対18、TFO2履歴4役21＋入力、旧CALL最大59対8の超過は残る。回帰 `borrowed_conflict_roster_requires_every_enrolled_key_in_the_same_seat`、`unqualified_schedule_conflict_skips_funding_without_using_the_next_fee_allowance`、`schedule_conflict_funding_requires_a_quote_and_an_unchanged_child_generation`。
- `57118afcef`。隔離P2のSDK引渡しで消費同期後に発行者許可を再取得。許可喪失は保留、記録矛盾は停止。Readyのみ開始可能、Attemptedは照合のみ。実原本と独立承認、全writerの復帰、未採択の公開搬送は別条件。回帰 `tx07_issuer_loss_blocks_the_effect_without_inventing_a_payment_fault`、`tx07_claim_cannot_switch_issuer_scope_or_mask_an_actual_journal_conflict`、`tx07_recovery_reopens_only_the_ready_handoff_and_never_reissues_an_attempt`。

### Walletと統合

仕様枝 `6261f0c428`。第182回までの直接付与を維持。対象版の受理時Job、Ticket、Bond、登録受取先を照合し、自然受賞と成熟、責任解除、内部購入が揃った後だけWalletに加算する。旧Bond口座と分け、ML-DSA-87のnative市場で中間移転なしに売却する。回帰 `direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`direct_position_shows_the_original_recipient_without_selecting_a_legacy_balance`、`order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell`。D07のFalconは維持。

LLMarket Rust 20ファイル +1018/−153、新規回帰11件と既存回帰拡張。Studioの変更なし。LLMarket統合先 `8fb7ba0493`、Studio `44faee8`、復旧枝 `84193b6da2` と仕様枝を含む仮マージで競合なし。累積の構文確認はLLMarket Rust 865（関数内断片1件含む）、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。[合成API](t13-recovery-closure-api.md)は必要予約額に届かず8件ともプレビューのみ。採用・課金なし。型検査、ビルド、回帰実行、実動検証、R19独立監査、R63資源実測、R66性能検証は①。T12移行、公開発効、資金操作、配備、pushなし。

<a id="handoff184"></a>
## 第184回　退任時のJ口、未消費の終了と復元

第183回 `cc621f5f4d` からの差分。T13新規Genesis。[全46項目の追加確認](t13-recovery-closure-drill.md#funds184)。99行の内訳は実装確認77、要修正19、検証のみ1、承認・外部入力待ち2。独立監査、資源実測、性能は①。要修正19行の親課題を以下に記す。

### R01・02・20〜25・30

- `bafe14242b`。保存・公開読取の全件検査で初期3役の署名検査を合計8回から3回、各Joinを2回から1回に集約。役務行の本人署名と、A・各Jに複製した鍵と署名の完全一致が必要。退任可能なのはproverだけ。保存順で担当を選ばない。回帰 `restore_authenticates_each_role_once_and_checks_both_funding_copies`。片方の書換えと両方の同じ不正署名、署名原本欠落をそれぞれ拒否。
- `879ad5f6ec`。保存済みの交代を読み直すとき、Assignment・退任・後任・本人原資・Join frameとheadを一括照合。退任で変わるのは退任状態だけ。再適用・巻戻しでは元のCase、Use、当時の残量・期限・本人署名を再照合。旧履歴から新版への切替なし。回帰 `join_replay_preserves_retired_duties_and_requires_the_entire_signed_transition`。
- 同コミットで受付、返金、復元の未消費終了判定を共通化。結果期限より前だけ取消、期限以上なら失効。実際の取消はさらに元の署名期限とposter・workerの両署名が必要。直前の記録がなければ受理履歴を再取得するまで支払保留。回帰 `unused_close_replays_only_on_its_original_side_of_the_result_cutoff`、`only_original_close_can_return_unused_success_leg_at_cutoff`、`expired_poster_refund_replays_both_legs_and_the_same_selected_cursor`、`unused_refund_replays_the_same_selected_close_across_undo_and_replacement`。
- §11の新規Open・Joinに必要な直前担当と次ordinalへの署名、固定目録・確認履行の認証原本はr1に存在しない。署名形式や未割当搬送を創作せず、既存の履歴読取と新規受付を区別。役務交代の新規受付と全額精算は未完。

### R07・09・10・13・14・26

`1dde2edefe`。GC2の支払照会で、保管義務と再編保護が終了して資料を正規解放した後は、既存の履歴本文から原署名と受理位置を再照合。Lと期限、保管義務、期限行、残片を照合し、現役の共有EXECを優先。現役保管の破損や読取エラーを迂回せず、履歴未取得なら保留。起動・IBDの保管検査は維持。回帰 `payment_history_waits_for_actual_material_release_and_never_masks_a_partial_opening`、`archived_payment_sources_resume_only_after_release_and_preserve_shared_exec`。提供者別の保管履行・失権を確定する署名原本と実精算は残る。

### R03・04とR05・17

- `8da65d8fdd`。T13のSCHEDULEで、親の登録検査を初回の子で再利用する。選択点、アンカー、契約、全登録列、在庫、予約、鍵順を照合する。未判定の最終凍結も保存状態から再認証。親で登録8署名以上と支払、子で全16 ReadyとVSS最大2件が既存上限に収まる構成。3件以上や再送、旧契約、未確定の作成時には保証がなく、発効前の全構成の検査は保留を維持。TFO2履歴付き4役、旧CALLも未完。回帰 `first_child_enrollment_requires_original_inventory_and_paid_freeze_coordinates`、`enrollment_reuse_binds_the_entire_selected_packet_sequence`、`cold_qualification_binds_the_original_seal_after_ring_rotation`、`fee_preview_skips_full_ready_and_failed_enrollment_copies_before_selecting_a_sibling`、`schedule_first_child_cannot_split_its_two_roster_reads_and_ready_quorum`。
- `241809cf01`。復旧writerが初回発行前の選択再読でメモリ・容量不足となった場合、未発行かつ保全確認済みなら署名・支払を許さず原期限で再試行。稼働中や保全喪失・選択変更による停止は維持。回帰 `cold_writer_waits_for_a_fresh_selected_read_without_granting_either_lease`、`cold_writer_never_treats_a_changed_selection_or_lost_original_as_resource_pressure`。全writer復帰に必要な承認、版別読取器、原因別の解除条件と既払原本は残る。

### 統合

Wallet直接付与、旧Bond残高、native市場、D07のFalconの検証手順は第183回を継続。LLMarket Rust 27ファイル +1179/−163、新規回帰9件と既存回帰拡張。Studioの変更なし。LLMarket統合先 `8fb7ba0493`、Studio `44faee8`、復旧枝 `84193b6da2` と仕様枝を含む仮マージで競合なし。累積の構文確認はLLMarket Rust 868（関数内断片1件含む）、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。[合成API](t13-recovery-closure-api.md)は必要予約額に届かず8件ともプレビューのみ。採用・課金なし。型検査、ビルド、回帰実行、実動検証、R19独立監査、R63資源実測、R66性能検証は①。T12移行、公開発効、資金操作、配備、pushなし。

<a id="handoff185"></a>
## 第185回　部分支出・全額精算の支払順と資料解放の再試行

第184回 `40d8b22912` からの差分。T13新規Genesis。[全46項目の追加確認](t13-recovery-closure-drill.md#funds185)。99行の内訳は実装確認77、要修正19、検証のみ1、承認・外部入力待ち2。

### R01・02・20〜25・30

- `2ab7a56b2d ef433f15b2`。成功時のP行の所有デコードを2回から1回へ集約。Aの部分支払と全額精算の検査で同じAssignment・Case・Result、原報酬額、P判定、Finishと受理時のBond受取先を照合する。入力不足は返金に転換しない。履歴の支払先も同じ関数で解決。抽選と票は支払以前に必要で、受付順は実際の支出位置を持つwriter、全額精算の検査、履歴・復元で照合する。後続の担保解除は過去の支払の前提に加えない。
- 回帰 `worker_draw_must_be_visible_on_both_clocks_and_the_same_selected_block_at_a_tie`、`p_terminal_case_requires_its_exact_result_scope_and_liability`、`worker_reward_uses_the_result_bond_payout_even_when_the_service_key_is_unchanged`、`all_account_close_requires_the_exact_decided_worker_leg`。
- RFC-0010 §11の交代順・前任を署名で拘束する新規Openと固定目録、Cの費目別の債権原本と全額精算の通常受付が残る。v2 r1の権限を拡張していない。既存残件の概算8〜16人日は共通化の追加分とは別。

### R07・09・10・13・14・26

- `ecfed8e311 ef433f15b2`。GC2の資料解放、Panel・dealer、供給者の責任、Courtの収容枠と元本の解放で選択履歴不足・容量不足を伝播。応答の反映途中は保留、確定後の復元で矛盾を拒否。回帰 `a_release_retries_missing_history_without_recording_a_new_supplier_hold`、`winner_stock_and_sweep_wait_for_the_claims_held_lot`。保管者ごとの履行・失権を原預託、世代、本人、対象資料と期限に結ぶ認証原本は不足。期限だけで個別留保を解放しない。

### R03・04、R05・17

- `2fc4c50514`。TFO2委託の同一準備内で署名原本・鍵・ID・文脈を照合し、重複検証4回を削減。見積と本審査の最初の署名検証は各々必要。履歴4役は21から17、単一入力込み18。PrefixUse必須の4役は追加4で22回、158,818 Bとなり131,072 Bを超える。Prefix消費のない3役・単一入力は16。作成V2/V3と保管料見積V1/V2で、必須の消費同意の欠落・計量超過を事前拒否。旧CALL、SCHEDULE再送等も残り発効保留。回帰 `prepared_family_pledge_matches_only_the_native_verified_tuple`、`family_quote_requires_prefix_use_only_for_a_consumer_at_the_provenance_cut`、`required_family_use_is_charged_once_in_the_literal_or_detached_archive`、`four_role_history_fits_before_provenance_and_reselects_a_non_consumer_afterwards`（旧 selected_roles_skip_overfull_history_before_reserving_a_sibling_quote を置換）、`history_family_capacity_preserves_both_alias_checks_and_the_actual_inputs`。
- `c0cfc35023`。復旧後の再起動からも初回writerの発行前に確定原本と物理DBを再読。容量待ちでは両ロックを手放す。最初の承認と選択状態に固定し、停止中の閲覧専用を維持。回帰 `cold_publication_after_resource_refusal_rebinds_the_same_db_and_durable_originals`。全writerの独立承認と解除、版別読取と支払原本の照合は残る。

### 統合

仕様枝 `6261f0c428` のWallet直接付与は受付版、登録済み受取先、成熟前後、永久LPの再生を既存実装で照合。中間Transferや新しい口座は追加していない。①は `direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas` と `order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell` を含め、旧契約、売却後の残高とD07の独立認可も確認する。LLMarket Rust 29ファイル +657/−300、新規回帰6件と既存回帰の改名・拡張。Studioの変更なし。LLMarket統合先 `e18e8117c3`、Studio `44faee8`、復旧枝 `84193b6da2` と仕様枝を含む仮マージで競合なし。累積の構文確認はLLMarket Rust 877（関数内断片1件含む）、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。[合成API](t13-recovery-closure-api.md)は必要予約額に届かず8件ともプレビューのみ。採用・課金なし。型検査、ビルド、回帰実行、実動検証、R19独立監査、R63資源実測、R66性能検証は①。T12移行、公開発効、資金操作、配備、pushなし。

<a id="handoff186"></a>
## 第186回　C口の原典、保管終了後の留保、認可枠とWallet表示

第185回 LLMarket `ce6135e806`、Studio `5760f2d` からの差分。T13新規Genesis。[①の全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds186)。99行の内訳は実装確認77、要修正19、検証のみ1、承認・外部入力待ち2。対象5 RFCの780個の要件IDは重複なし。行の判定は維持。

### R01・02・20〜25・30

- `b1561a7dd3`。C口の履歴を開く際、未応答を含む選択枝の資料要求をUse後・原期限前・Caseの最終受理位置以内に限定し、原典別の最新要求と件数を受理履歴に突合する。重複要求後も初回応答の元要求を保持する。原本欠落は再取得、別原典や支払位置の矛盾は拒否。終了時の原典・初回応答の再集計を除き、通常の支払前に得た集計を利用。残る予約は正規長と元料金で再計算する。新規残高・永続行・署名形式の変更なし。
- 回帰 `pending_source_union_requires_the_last_literal_request_even_after_an_equal_count_replacement`、`assigned_source_restore_checks_unpaid_first_units_before_any_debit`、`assigned_case_restore_rejects_a_detached_middle_coin_with_the_same_tail_and_total`、`full_case_reopens_equal_price_units_in_accepted_order_and_restores_both_receipts`。
- RFC-0010 §11の前任・交代順と固定目録を署名で拘束する新規Open、Cの受付・記録・関係検査の債権原本と全額精算の通常受付が残る。v2 r1は従来どおり保留。新しい権限や受取人を補っていない。既存残件の概算8〜16人日は共通化分と区別。

### R07・09・10・13・14・26

- `bbd86108ff`。起動・IBDで資料解放後にDOCKETに残る旧世代の保管者別留保を復元。保存範囲内なら元の受付から各part、選択入金、支払と返金を現役と同じ経路で確認。同じDAAではBlue scoreと枝を比較し、ヘッダー不足は取得待ち。範囲外は署名済み勘定を検査する。保管者別の履行・失権に必要な認証原本と実精算は残る。
- 回帰 `post_custody_payments_reopen_only_on_the_retained_side_of_the_pinned_floor`、`post_custody_audit_cannot_reenter_a_live_claim_or_reuse_its_provider_deposit`。

### R03・04、R05・17

- `dc8bcff5f0`。TFO2の同一受付内だけ、実検証した鍵・署名・メッセージ・用途と受付ブロック・DAAを突合。履歴行の設置時は独立に検証。履歴付き4役は委託3→1、履歴4→2。実行1、支払1、役8を含め13。PrefixUse 4と入力1で22→18。祖先の再読と異なる受付は再検証を計量。2入力、再export、旧CALL等は未解決で発効保留。
- 回帰 `unpaired_family_reads_pay_the_old_price_and_keep_failed_read_debits`、`four_role_history_with_prefix_use_fits_one_payer_and_reselects_after_excess`（従来の four_role_history_fits_before_provenance_and_reselects_a_non_consumer_afterwards を改名）、`history_family_capacity_preserves_both_alias_checks_and_the_actual_inputs`、`family_supplier_four_role_prefix_native_original_and_financial_transitions`、`original_archive_funded_normal_source_and_prefix_lease_v19`。
- `55bcfc03bb`。独立審査と再起動で、保管した先端が外れても最終外部支払から分岐点までの各ブロックのNative支払と空列を再照合。必須の既払ブロックが外れた場合は復帰拒否。回帰 `detached_export_replays_shared_native_drains_and_empty_edges_without_external_locks`。全writerの独立承認、原因ごとの解除・支払再開を引き続き照合する。

### Wallet直接付与と市場

- LLMarket `595d5e845d`、Studio `690996f`。仕様枝 `6261f0c428`。SDKのchecked_allocationは選択されたMinimal発行の原本と直接受取先を確認したときだけ、既存のcustodyPhaseに成熟済み購入待ち、購入成立、期限切れを反映。繰延拘束行の新設なし。Studioは受取先があっても購入結果・終端との矛盾を拒否。報酬の由来と現在のWallet売却可能量を分離。旧Bondの受取条件、通常のML-DSA-87とD07のFalcon認可を維持。
- 回帰 `direct_issuance_reports_maturity_before_purchase_and_expiry_without_credit`、`direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell`。Studioは holdings_publication_counters_are_optional_canonical_decimal_strings と ui/test/position-observation.test.ts の direct miner credits を拡張。

### 統合

LLMarket Rust 27ファイル +988/−268、新規回帰6件と既存回帰の改名・拡張。Studio 3ファイル +38/−1、既存回帰2件を拡張。LLMarket統合先 `e18e8117c3`、Studio `44faee8`、復旧枝 `84193b6da2` と仕様枝を含む仮マージで競合なし。累積の構文確認はLLMarket Rust 879（関数内断片1件含む）、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。構文確認と整形確認は別。既存のcharge_failureの整形差を維持した。[合成API](t13-recovery-closure-api.md)は必要予約額に届かず8件ともプレビューのみ。採用・課金なし。型検査、ビルド、回帰実行、実動検証、R19独立監査、R63資源実測、R66性能検証は①。T12移行、公開発効、資金操作、配備、pushなし。

<a id="handoff187"></a>
## 第187回　J口の役務交代、C口の費用、GC2の保存下限、認可上限とWallet

第186回 LLMarket `db9d58fd61`、Studio `690996f` からの差分。T13新規Genesis。[①の全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds187)。実装確認77、要修正19、検証のみ1、承認・外部入力待ち2。5 RFCの780要件IDと99行の原IDを維持。静的確認だけで判定を引き上げていない。

### R01・02・20〜25・30

- `de65ed8707`。selected_workと保存行の復元で、署名済みJ加入の期限、試行数、作業量、送信量、保管量を同じ原契約で検査する。BindResult後の加入のみCaseの上限も検査。元の選択履歴で加入直前までの消費を引く。後の消費や終了状態を過去の加入に適用しない。回帰 `restored_join_cannot_raise_a_signed_work_limit_even_with_matching_role_and_funding`、`three_signed_handovers_restore_each_personal_lock_in_all_six_same_daa_orders`。同一DAAの全6順序、途中の差分、退任者の既得額とJ拘束、undo・redoを照合。履歴fixtureで、新しい加入権限を与えない。
- `b0261b68df`。C口の支払前に選択された初回応答と実支出を一度照合し、既払・未払を分類。未提供は応答枠の既存走査で原単価、原資、開示長を検査。終端の未提供再走査と照会の全見積再走査を除去した。集計は再生中だけ保持。通信ヘッダーとjournalの付加分は料金から除外し、通信・保管・作業の予約は従来どおり。記録長と検査関係数は各上限を独立に照合。実UTXO、選択親、原支払位置、SDKの再計算を維持。新規DB、台帳、wire、鍵、署名なし。
- 回帰 `selected_source_repricing_distinguishes_equal_totals_across_debit_and_reservation`、`reserved_source_price_excludes_each_native_header_and_all_journal_framing`、`equal_service_cost_cannot_exchange_record_and_relation_limits`、既存 `first_source_payment_and_unfilled_reservations_conserve_the_selected_union`。同額の費目入替え、支払済みの重複、未提供留保不足、上限超過を拒否。
- RFC-0010 §11、RFC-0012 §13。r1の未指定の入場料・記録・関係検査の受取権を推定しない。交代の前任・順番・固定資料を認証する新受付の署名対象、登録済みRと実UTXOの消費、終了・不成功時の全提供者への支払、担保・返金・失権の一括確定は残る。旧契約のまま新受付や支払を許可しない。新しい署名対象の確定を伴う部分は従前見積8〜16人日を維持し、共通化の追加工数と分ける。

### R07・09・10・13・14・26

- `6f976a2bf5`。GC2の資料解放後、Originalと保存下限が一致し、G14・決定・入金が全て後続の場合は最古の保有子の逆差分で親を復元。ID・Blue・DAA・選択時計を検査する。時計欠落は再取得し、矛盾は拒否。下限以前の契約、境界上の決定、親時刻が必要な旧V1は対象外。保管約束や一部の提供だけで保管者別の全期間履行・失権を確定しない。
- 回帰 `post_custody_boundary_keeps_the_first_receipt_and_decisions_above_the_anchor`、`payment_anchor_reopens_one_committed_parent_and_never_infers_a_missing_clock`。

### R03・04・05・17

- `2f9b5f582c`。履歴設置と再exportで同じ受付内の検証済み原本を照合。再exportの拘束には同じ選択点、Claim、Bond、実行鍵と署名済み原本の一回の借用が必要。再取得や異なる受付では再検証と計上。上限値は維持。回帰 `checked_exports_bind_the_exact_admission_bond_producer_and_signed_envelope`、`unpaired_reexport_shares_the_pledge_fallback_ceiling`、`four_role_history_with_prefix_use_fits_one_payer_and_reselects_after_excess`。旧CALL、SCHEDULEのVSS・苦情・再送・並行公開を含む全搬送元の上限と復元の突合を継続。
- `553f183a9a`。停止中の配布競合確認・保存再試行を最終復旧審査と排他制御。審査中は日次確認を消費しない。回帰 `stopped_distribution_and_recovery_exclude_each_other_without_consuming_a_busy_daily_check`。独立確認済みの後継による競合解決以外の解除条件、全writerの承認と支払再開は未確認。未採択の解除や公開搬送は許可しない。

### Wallet直接付与と市場

- 仕様 `6261f0c428`。LLMarketの既存 `af8790a505`、`b2b8e6f792`、`595d5e845d` を再利用。原受付とFinalから登録済み受取先を確定し、購入・LP・原資消費と同時にWalletへ付与。売却可能量と過去の配分を区別。回帰 `direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`direct_issuance_reports_maturity_before_purchase_and_expiry_without_credit`、`order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell`。旧Bond、ML-DSA-87と独立したD07のFalcon認可に変更なし。
- Studio `9bd839f`。保有照会と採掘結果の購入判定をWalletPurchaseに集約。CLIの採掘結果ではGC2のmatured、marketFilled、marketExpiredをSDKの購入状態、終端と数量に突合。旧表示の欠落から成熟を推定しない。回帰 position_balance_must_belong_to_the_registered_award_destination_even_after_sale、holdings_publication_counters_are_optional_canonical_decimal_strings。前者に状態違いと失効を追加。

### 統合

LLMarket Rust 23ファイル +803/−258、新規回帰10件と既存回帰の拡張。Studio 2ファイル +51/−18、既存回帰を拡張。LLMarket統合先 `e18e8117c3`、Studio `44faee8`、復旧枝 `84193b6da2` と仕様枝を含む仮マージで競合なし。累積の構文確認はLLMarket Rust 881（関数内断片1件含む）、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。構文確認と整形確認は別。統合版と同じ作業中のAGENTS.mdはコミット対象外。[合成API](t13-recovery-closure-api.md)は必要予約額に届かず8件ともプレビューのみ。採用・課金なし。型検査、ビルド、回帰実行、実動検証、R19独立監査、R63資源実測、R66性能検証は①。T12移行、公開発効、資金操作、配備、pushなし。

<a id="handoff188"></a>
## 第188回　A口の一回消費、継続原資、放棄返金とWalletの補填

第187回のLLMarket `95cc06fedf`、Studio `9bd839f` からの差分。T13新規Genesis。[①の全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds188)。99行は実装確認78、要修正18、検証のみ1、承認・外部入力待ち2。固定91行は73と18。4親に残件がある。5 RFCの780要件IDは維持し、各版の履歴は当時の判定として読む。

### 原資と支払

- R01・R02・R20〜R25・R30、`8a3abd13c0`。従来の候補は費目、種類、受領書、当事者の組を重複検査し、保存時の債権IDとは別の判定だった。qualify_assignment_spend_v2 と保存が AssignmentAuthorizedDueV2::obligation を共用する。返還は元outpoint・費目・既返還額、役務とburnは原債権を維持。poster_reserves_preserved_v2 を候補と再生で共用し、役務既得額は実支払分しか減らせない。accepted_funding_row_v2 は直前の実支出と選択位置を比較する。
- `e395fdcc8c`。check_restored_custody_v1 → SelectedFundingV2::check_restored_utxos_v2。選択UTXO照合では既存の原資ごとの減少額から元入力分を引き、残りと継続入力の一回消費行合計、最終DAAを突合。追加索引なし。口ごとの金額、受取人と時系列の正本は従来の履歴再生とFundingCarriers。残高や合計だけで履行を推定しない。
- 回帰 `partial_preview_cannot_erase_other_legs_or_duplicate_a_refund_under_another_receipt`、`partial_preview_cannot_repeat_a_single_burn_across_fee_and_surplus`、`payer_signed_partial_op12_projects_without_inventing_acceptance`、`later_poster_debit_preserves_every_earned_and_returned_tranche`、`selected_assignment_coin_requires_the_original_or_exact_paid_continuation_at_the_same_cut`。候補の算術fixtureは支払権を作らない。§11の後任・先代を結ぶ署名原本、全口の終端と支出を束ねる受付、帰責別の役務と実返金は残る。r1からの読み替えなし。

### 放棄と保管

- R07を実装確認。RFC-0009 §15.2のうち放棄記録と未使用額の一回返還。GC2CRT03は未発効。通常の selected_v3::observe → docket::plan → Journal::finish → Book::sweep で有効partの反映後に原期限超過を判定。money::derive、visit_holds、disburse::enqueue と DOCKET の同一差分で元の署名済み返還先へ計上し、未決の保管分を留保する。check_child、replay_selected、check_replayed_payouts で撤回と再適用を確認。CourtPaymentAuditV3::rewind と verify_coinbase_transaction は実支出を照合する。
- `17b14682c6` は個別照会 check_gc2_court_upload_step_v3 の check_credit_edge を補強。親の実払出し、同じ口への全加算、子残高までを検査。この照会の製品内呼出しは未確認。通常の書込みと全差分再生は上記の既存経路を照合した。回帰 `abandoned_refund_crosses_the_real_parent_drain_and_each_shared_key_addition_once`、`ordered_last_piece_precedes_sweep_and_only_the_original_branch_has_a_refund`、`selected_refund_reopens_unused_storage_but_never_consumes_a_signed_provider_hold`、`payout_restore_uses_ordered_drain_not_later_credit_or_one_identical_output`。
- R09・R10・R13・R14・R26は要修正。Publish・First・Nextでは適時事件を妨げた供給障害、各保管者の全期間の履行と失権の認証原本が不足。未取得で不履行を推定しない。不成功時の全支払・解放も未完。

### 認可と復旧

- R03・R04、`fae497468c`。preview_plan → first_child_may_fit で登録鍵を再利用し、実行と同じVSS走査を子の枠で見積もる。再送や不成功の検査を含む。旧CALLの選択列、登録再読とReadyが入らない組は発効保留を維持。全搬送元と内部呼出しの通算が残る。回帰 `legacy_mixed_sources_keep_the_full_selected_stream_before_execution`、`fee_preview_skips_full_ready_and_failed_enrollment_copies_before_selecting_a_sibling`、`schedule_vss_counts_all_attempted_phases_but_not_skipped_or_bootstrap_rows`。
- R05・R17、`c7cbe966b8`。gc2_checkpoint_ready_v1 → gc2_check_published_origin_v3 → check_published_prefix。取込み元、独立起点、confirmed、secure、先端と保全した実DBを同一世代で照合。回帰 `live_checkpoint_requires_the_published_anchor_confirmed_in_the_same_physical_view`。隔離専用。Archivalを含む全同期方式の接続、通知・保全喪失・合意障害と修正版profileの復帰、独立承認原本が残る。

### 採掘分のWallet付与

- 仕様 `6261f0c428`。新契約の登録済み64バイトpayloadを元のJob、Ticket、Final、Bond、受付版から開く。maturity_candidate と maturity の check_capacity、install_market は payment_target → destination を使い、永久LPは同じ宛先と支払時の増分を再検査する。旧Bond残高の移行なし。注文は accepted_for_market → authenticated_first_payer_key。中間移転、追加鍵、市場用のFalcon登録・EVM接続は不要。D07の認可は維持。回帰 `direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart`、`order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell`。
- Studio `0a3d95b`。保有照会と採掘結果で Allocation::amounts_match を共用。SDKの checked_allocation と MinimalReviewRewardQuoteV1::validate に合わせ、実発行＋未発行＝名目、payer補填＋未発行＝名目の20分の1の切捨てを直接付与で照合する。旧応答の成熟状態欠落を未取得として扱う。回帰 holdings_publication_counters_are_optional_canonical_decimal_strings、position_balance_must_belong_to_the_registered_award_destination_even_after_sale と UI の direct miner credits follow the registered recipient を拡張。新しいDB、署名、資産台帳なし。

### 統合

LLMarket Rust 19ファイル +613/−77、新規回帰5件と既存回帰の拡張。Studio 5ファイル +45/−17、既存回帰を拡張。LLMarket統合先 `e18e8117c3`、Studio `44faee8`、復旧枝 `84193b6da2` と仕様枝を含む仮マージで競合なし。累積の構文確認はLLMarket Rust 881（関数内断片1件含む）、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。構文確認と整形確認は別。統合版と同じ作業中のAGENTS.mdはコミット対象外。[合成API](t13-recovery-closure-api.md)は必要予約額に届かず8件ともプレビューのみ。採用・課金なし。型検査、ビルド、回帰実行、実動検証、R19独立監査、R63資源実測、R66性能検証は①。T12移行、公開発効、資金操作、配備、pushなし。

<a id="handoff189"></a>
## 第189回　原資別返金と役務交代、認可上限、隔離Archival、POSITION受領順

T13新規Genesis。LLMarket `3a933dff36` から `c1e30207ae`、Studio `0a3d95b`。仕様枝 `6261f0c428`。99行は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。[全46項目と追加手順](t13-recovery-closure-drill.md#funds189)は①が実行する。実装確認はコードと回帰の静的照合まで。

### 差分と①の対象回帰

- R01・02・20〜25・30、`6e78b0760e`。従来は口ごとに同じ支払者の返金履歴を再読。既存の原資順の作業領域に消費IDを残し、Ledger::returns と通常差分の Paid::record が支出直前の費目別累計から同じIDを導く。別口をまたぐordinal、権利、実UTXOは別途照合。回帰 `one_join_debit_cannot_advance_a_refund_cursor_twice_before_the_next_input`、`assignment_return_walk_separates_original_legs_and_rejects_overlap_or_missing_ordinals`。
- 同9行、`2cd93db66b c1e30207ae`。役務交代からCase・J口の復元まで取引IDと選択順を共用。先行RのC・J受付時は直前のAssignment、R2のA・C受付時は直前の実支出と登録期限を照合。回帰 `prover_cannot_use_a_second_event_or_relabel_its_carrier_to_start_work`、`continued_frames_keep_original_admission_and_personal_caps_across_replacement`、`initial_case_relay_binds_the_exact_result_consent_and_case_coin`、`case_relay_continuation_registration_uses_the_actual_predecessor`。§11の署名済み追加目録・交代前任・追加単価をr1から推定しない。Jの部分支出後のR2原本再生と全提供者の終端支払、責任解除は残る。旧契約の再提示以外のJ登録や支払を解禁していない。
- R09・10・13・14・26、`d0de6e2372`。Windows::read と保管後の History::post_custody を照合。回帰 `supplier_request_tied_to_c1_keeps_its_first_deadline_on_replay`、`released_supplier_requires_the_original_selected_request_before_a_reply_or_lock`。保管の約束や座標別応答だけでは個別役務の失権を確定できない。GC2CRT03で除外されたG14SDEF2を流用せず、提供者・事件・世代・期限に対応する原本と全原資精算を残す。
- R03・04、`da7cadf7ec` と既存の複数搬送元の合算。native_static・reserve_header → reserve_member → check_selected_auth で受理ブロックと遅延元の検証を同じ枠で先取りする。check_metered_call と署名済み宣言を Block::reserve、Work::check_block／selected／charge、before_return まで追跡。失敗でも枠は復活しない。回帰 `direct_pricers_match_both_wire_registries_and_exclude_non_carriable_tags`、`accepting_source_and_delayed_rechecks_share_the_template_and_replay_limit`、`caught_second_f003_reverts_root_storage_and_logs_but_keeps_nonce_and_gas`、`freeze_inputs_failed_calls_and_selected_rechecks_share_the_block_unit_boundary`、`selected_c1_cannot_use_the_unsigned_publication_reference_price`。C1は資格再読31件だけで223,789 Bとなり上限131,072 Bを超える。無署名参照扱いを拒否。上限と発効保留の実装を確認。旧義務を収容できること、実機のピーク、公開発効は未確認。未価格方式・枠外の構成や未承認の網を有効化しない。
- R05・17、`de63b706d6 8c86093d87 c983120619`。隔離専用の既存Archivalを固定目録と同じ物理DBで照合。旧署名journalと実インストール後の設定を分離。起動補助の仮マージ競合は初期P2案を設定前に検査し、ノードでは最終設定を照合することで解消。回帰 `local_archive_never_adopts_a_staged_or_portably_verified_owner`、`local_archive_rechecks_genesis_retention_and_same_physical_owner`、`predecessor_journals_reject_the_live_configuration_even_at_the_same_block`、`installed_inventory_rejects_predecessor_params_and_mixed_schedules`。全方式の原本再取得、停止と独立承認後の全writer復帰が残る。
- M02・03・S12・C03、`e9a2e1d5d3`。受取先は元契約とFinalで確定する既存実装を維持。永久LPと確定行の2集合の事後比較を、原資別に初出と消費済みを記録する1個の一時索引に変更。残高加算前の確定と同一組の重複を拒否。回帰 `delayed_lp_fill_restores_the_pending_award_and_cannot_replay_as_first_issuance`、`mdc24_issue_position_and_permanent_lp_share_one_reversible_journal`、`direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell`。旧Bondの保存と新規Walletの直接売却、再送時の増分ゼロを比較する。口座・DB・署名形式の追加なし。

### 統合

LLMarket Rust 30ファイル +1059/−291、新規回帰10件と既存回帰の拡張。Studioは変更なし。LLMarket統合先 `e18e8117c3`、Studio `44faee8`、復旧枝 `84193b6da2` と仕様枝を含む仮マージで競合なし。累積の構文確認はLLMarket Rust 885（関数内断片1件含む）、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。構文確認と整形確認は別。統合版と同じ作業中のAGENTS.mdはコミット対象外。[合成API](t13-recovery-closure-api.md)は必要予約額に届かず8件ともプレビューのみ。採用・課金なし。型検査、ビルド、回帰実行、実動検証、R19独立監査、R63資源実測、R66性能検証は①。T12移行、公開発効、資金操作、配備、pushなし。

<a id="handoff190"></a>
## 第190回　Wallet付与の時刻とJ口の拘束履歴

T13新規Genesis、仕様枝 `6261f0c428`。LLMarket `48eafa11be` からコード `093e2bf62c`、Studio `0a3d95b`。99行は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。新規回帰11件と既存回帰の拡張は未実行。[①の全46項目](t13-recovery-closure-drill.md#funds190)は実証を別判定する。

### Walletと市場

- M02・M03・S12・C03、`a6bd8920fb 093e2bf62c`。従来の永久LP差分は支払ブロックと受取先、順序、金額を照合していた。遅れて成立した購入の時刻についても、permanent::check_replay と check_moe3_funding_headers から resolve_at_fill で元Jobの有効期間と発行位置を検査する。発行ブロックなら発行時刻との一致、再試行なら発行後を要求する。後日書き換わる役務支払行や現在の残高にその時刻を適用しない。古いヘッダがない場合は現在時刻で補わず、元の差分と同じ支払位置を①が確認する。
- 対象版は元Bondの payout_payload を使う。maturity_candidate と maturity の check_capacity、install_market、永久LP復元が同じ宛先を使用。旧版はBond別。注文は accepted_for_market → authenticated_first_payer_key、SDKは checked_allocation と read_holdings、Studioは既存の二つの表示を維持。署名形式、DB、口座、nonce、LPの符号化変更なし。
- 回帰 `direct_wallet_lp_replay_requires_the_issuance_clock_or_a_later_in_window_retry`、`wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart`、`direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`mdc24_issue_position_and_permanent_lp_share_one_reversible_journal`、`permanent_lp_reopens_original_curve_without_turning_receipt_into_balance`、`order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell`。

### 原資・資料提供費と復旧

- R01・02・20〜25・30、`47d9ed14b0 a7ad5f414c`。J口で継続拘束を読み飛ばしていた履歴走査と一律拒否の行照合を修正。A・Cと同じ Account::replay、retained_rotation を通し、元原資、前の実入力、支払位置、返金を合算した後の出力位置と残額、残存する拘束件数を照合。選択時と復元時は check_bound_join_relay_v2 と共通の予約照合を使う。R2再提示は既存の本人役務と口、元登録位置の直前の拘束を同じ逆順走査で照合。完全一致の未使用記録だけを追加徴収なしで認める。回帰 `personal_relay_restore_links_the_signed_join_and_exact_partial_successor`、`case_relay_requires_original_open_and_registration_replay_budget`、`retired_join_keeps_its_own_chain_even_with_interleaved_equal_value_spends`。新規op13の前任・交代順・目録の署名、通常のJ部分支出と一括精算の実搬送、全原本を伴う差分再生は残る。r1で権限を追加しない。
- R23、`6c235057c4`。reserved_history で全口の終了と支払記録を同時に扱うメモリ、索引、DB書込量、作業量をOpenと追加Jの前に照合。既存バッチの占有量と実差分は処理時にも検査する。回帰 `maximum_terminal_images_reserve_the_projection_and_store_together_before_open`、`full_inventory_prices_each_actual_balance_and_preserves_earlier_service_debits`、`terminal_image_preflight_prices_the_same_index_and_only_fresh_batch_bytes`。
- R09・10・13・14・26、`6972e79566`。History::post_custody でも現役と同じ reconcile_payments を使い、世代と原期限、資料請求・応答と別料金、留保・反証者債権、実UTXOの位置を逆順読込で再照合する。提供者別の全期間の履行・帰責に必要な署名原本が不足。支払・返金・失権を推定しない。回帰 `post_custody_payment_requires_the_exact_request_generation_and_each_paid_coordinate`、`post_custody_rewind_cannot_drop_a_paid_reference_or_move_a_balance_across_the_miss`。
- R05・R17、`83d2e0cd15`。停止した隔離所有者の起動時に Reopen::begin → confirm で既存のDBと管理記録を固定。既存UTXOを再計算する。補修は行わない。独立承認表、既払原本、通知・保全喪失・合意障害からの全writer復帰は未完。回帰 `stopped_history_scope_is_local_to_the_verified_open_and_startup_thread`、`stopped_reader_does_not_initialize_missing_pruning_metadata`、`stopped_history_cannot_reuse_a_changed_management_image_for_review`、`stopped_serving_rejects_repairs_unpublished_snapshots_and_import_epoch_changes`。

### 統合

LLMarket Rust 32ファイル +1255/−304。Studioは変更なし。統合先はLLMarket `e18e8117c3`、Studio `44faee8`。復旧枝 `84193b6da2` と仕様枝を含む仮マージで競合なし。累積構文確認はLLMarket Rust 888（関数内断片1件を含む）、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。統合版と一致する作業中のAGENTS.mdはコミット対象外。[合成API](t13-recovery-closure-api.md)は予算予約不足で送信・採用・課金なし。型検査、ビルド、回帰・実動、R19独立監査、R63資源実測、R66性能検証は①。T12移行、公開発効、実資金操作、配備、pushなし。

<a id="handoff191"></a>
## 第191回　Wallet付与の途中復元と役務交代の原資

T13新規Genesis、仕様枝 `6261f0c428`。LLMarket `ad12b41c18` からコード `85db5a0cf0`、Studio `0a3d95b`。99行は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。新規回帰10件と既存回帰拡張は未実行。[①の全46項目](t13-recovery-closure-drill.md#funds191)は同一会期で別判定する。

### Walletと市場

M02・M03・S12・C03、`85db5a0cf0`。実行済みの途中状態を作る apply_delta_prefix_v2 は各行の旧値と購入前の予約を検査していたが、永久LPと購入後の受賞記録の対応は全体再生時だけ検査していた。適用した範囲に限り同じ permanent::check_replay を呼び、購入の途中で切った状態を返さない。LPのない旧契約を強制移行しない。成熟見積・購入・履歴照合の既存の受取先判定、同一nativeアドレスでのML-DSA-87注文とWallet売却、Falcon対象の独立認可は変更なし。既存回帰 `direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`delayed_lp_fill_restores_the_pending_award_and_cannot_replay_as_first_issuance` に、途中の全切断位置と未適用の後続行を追加。①は `mdc24_issue_position_and_permanent_lp_share_one_reversible_journal`、`permanent_lp_reopens_original_curve_without_turning_receipt_into_balance`、`order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell` も確認する。

### 要修正16件

- R01・02・20〜25・30、`9a6ec3e54d`。終了と再読で元のop13本文、署名、出力、登録鍵の検査を共有。新旧役務、J口、先行Rがある場合の結合、journalの連続性を復元位置と照合。旧担当の留保を返金で消し込めない。新規 `personal_coin_reopens_the_literal_join_body_output_and_registered_payer`、`join_archive_preserves_the_original_lease_after_retirement_and_rejects_repriced_service`。既存 `personal_relay_restore_links_the_signed_join_and_exact_partial_successor` にRの同時適用、撤回と再適用、欠落と予約差替えを追加。
- 同じ9件、`eea706fb61 6eb491cde7`。終端の支払開始時に選択原本、root、位置、予約を検査。実際の区間と複数支払の順序から未払数を復元する。復旧・IBDとも見積、DB、原本読込が同じ残量を使う。新規 `terminal_projection_and_replay_never_refill_a_smaller_caller_budget`、`redo_finds_only_the_unique_native_prefix_across_equal_daa_payments`、`terminal_undo_and_redo_select_exact_paid_prefix_without_releasing_pending_slots`。RFC-0010 §11.1 の新規Openを明示する署名済みの受付版、前任・順序と固定役務目録、専用予約が未接続。現行 (2,1) は first_archive で拒否を維持。未割当のwire番号やdomainは使用せず、全額支払を通常経路で完了扱いにしない。
- R09・10・13・14・26、`240dabf3ae`。供給時と保管終了後の支払口再読、撤回・再適用で当時の指定枠、原資対、残額、空き観測と選択ブロックを照合。期間全体の提供者別履行原本と履歴下限より前の実UTXO残額の再取得が未完。空き観測だけで対価、帰責、失権を決めない。新規 `supplier_observation_reopens_the_assigned_edge_and_its_own_funded_pair_after_reorg`、`paid_batch_cannot_move_the_original_supplier_turn_to_a_sibling_coordinate_or_retry`、`supplier_turn_observation_requires_an_empty_selected_block_before_the_actual_reply`。
- R05・17、`2439d9284c`。起動・更新直前に確定履歴、物理台帳、root、通知、Court障害を確認。復旧時の履歴読取は管理ロック解放後に進め、再取得時に同じ記録を要求。独立承認表・既払原本、通知失効、保全喪失や合意障害を解除する全writer復帰は未完。隔離限定を維持。新規 `fresh_and_recovered_writers_require_the_confirmed_issuer_and_same_selected_state_before_publication`、`cold_payment_edges_resume_separately_and_reject_a_changed_pruning_point`。

### 統合

LLMarket Rust 29ファイル +1373/−205。Studio変更なし。原資・役務の検査と永久LPの再生を共用し、UTXO種別、署名、DB、wire、残高台帳の追加なし。統合先LLMarket `e18e8117c3`、Studio `44faee8`、復旧枝 `84193b6da2` と仕様枝を含めた仮マージは競合なし。累積構文確認はLLMarket Rust 889（関数内断片1件を含む）、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。統合版と同じ作業中のAGENTS.mdは対象外。[合成API](t13-recovery-closure-api.md)は予算予約不足で送信・採用・課金なし。型検査、ビルド、試験実行、R19独立監査、R63資源実測、R66性能検証は①。T12移行、公開発効、実資金操作、配備、pushなし。

<a id="handoff192"></a>
## 第192回　受付原本と支払原資を同じ履歴で復元

T13新規Genesis、仕様枝 `6261f0c428`。LLMarket `5394abe057` からコード `7d56114a78`、Studio `0a3d95b`。99行は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。[①の全46項目](t13-recovery-closure-drill.md#funds192)と新規回帰11件は未実行。

### 要修正16件と対象回帰

- R01・02・20〜25・30、`7d56114a78`。従来の取引と現残高の検査に加え、Openの最初のnonceからheadまでを一組で確認する。apply_delta_v2、revert_delta_v2、apply_delta_prefix_v2 の入口で欠落を拒否し、各役の署名を行の適用・撤回時に再確認。保管した取引は check_archived_open_v2 で受付時の鍵、担保、A口、R、選択履歴を再照合。JoinとOpenで資格と拘束の有無の判定を共有する。新規 `open_nonce_funding_and_roles_replay_only_as_one_complete_original`、`open_rejects_a_different_nonce_released_floor_or_moved_role_even_at_equal_value`、`open_cannot_omit_a_prior_poster_binding_or_downgrade_half_a_pair`、`archived_role_eligibility_uses_the_accepting_prefix_before_later_collateral_changes`。
- 同じ9件、`08caba6a7e`。閉鎖とFullでA/Jの受付原本、保管記録の提供者、実際の順序・検査量・バイト数・単価から再計算した未払と保護額を確認。同一の受付を別記した記録には加算しない。新規 `retention_reopens_exact_typed_receipt_and_pays_only_unsettled_units`。既存 `fixed_metadata_remains_with_the_initial_worker_across_every_join`、`frozen_poster_uses_original_coin_and_actual_continuation_after_partial_refund` も対象。
- RFC-0010 §11・RFC-0012 §13。r1のop8に固定目録と上限、op13に前任と交代順の署名対象がない。旧署名は拡張せず、新規受付は保留。版を明示した署名対象と識別子を確定し、既存受付・固定保管・原資消費を再利用する。全片と原期限内の実履行や不成功、Cの各債権、全提供者の対価・返金・失権・担保回収を一括確定する通常経路が残る。既存残件の概算8〜16人日は共通化の追加分と別。
- R09・10・13・14・26、`82ca7c9e36`。復元時の check_restored_custody_v1 から供給者の当時の2口を選択UTXOと後続の認証済み差分で再構成する。下限以前に消費済みで原本を取得できない場合や同DAA内の順序が不明なら保留。再試行で全口を照合する。欠落履歴の自動取得、期間全体の署名済み履行と失権に応じた支払・返金は未完。新規 `funded_turn_before_floor_uses_real_selected_coins_and_both_exact_gross_values`、`supplier_history_restarts_at_the_selected_tip_and_reopens_spent_legs_once`、`supplier_turn_checks_tied_creation_and_debit_before_reversing_the_turn_edge`。既存 `supplier_observation_reopens_the_assigned_edge_and_its_own_funded_pair_after_reorg` を拡張。
- R05・17、`c817f07ff8`。独立復旧の固定世代に原本数と組数を要求し、書込権取得時も再照合。旧履歴は読取可能。未承認や世代不一致なら停止する。隔離限定での独立承認表・既払原本、保全喪失後の全writer復帰は未完。新規 `pinned_review_requires_a_complete_generation_and_preserves_the_export_material_counts`、`export_review_never_infers_retention_counts_from_a_root_only_reader`、`live_lease_cannot_complete_a_writer_review_after_replacing_the_pinned_generation`。

### Walletと市場

第191回 `85db5a0cf0` の途中復元検査を維持。受付時に有効なWallet版だけが登録済みpayoutとFinalを照合して wallet_position に加算する。旧Bondは移さない。再確認対象は `mdc24_issue_position_and_permanent_lp_share_one_reversible_journal`、`permanent_lp_reopens_original_curve_without_turning_receipt_into_balance`、`direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`wallet_award_requires_the_original_registered_final_beneficiary`、SDK `order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell`。

### 統合

LLMarket Rust 26ファイル +1596/−109。Studio変更なし。原資・役務の検査と既存journalの再生を共用し、UTXO種別、署名、DB、wire、残高台帳の追加なし。統合先LLMarket `e18e8117c3`、Studio `44faee8`、復旧枝 `84193b6da2` と仕様枝を含めた仮マージは競合なし。累積構文確認はLLMarket Rust 892（関数内断片1件を含む）、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。統合版と同じ作業中のAGENTS.mdは対象外。[合成API](t13-recovery-closure-api.md)は予算予約不足で送信・採用・課金なし。型検査、ビルド、試験実行、R19独立監査、R63資源実測、R66性能検証は①。T12移行、公開発効、実資金操作、配備、pushなし。

<a id="handoff193"></a>
## 第193回　個人原資の継続登録と、提供点からの履歴照合

T13新規Genesis、仕様枝 `6261f0c428`。LLMarket `e6a0b3198a` からコード `75041ad2d8`、Studio `0a3d95b`。99行の実装確認80、要修正16、検証のみ1、承認・外部入力待ち2は据え置き。新規回帰11件と[全46項目](t13-recovery-closure-drill.md#funds193)は未実行。

### R01・02・20〜25・30

- `75041ad2d8`。従来の受付では、初回のJ登録と既存のJの継続候補を一緒に拒否していた。通常のnative入力準備から install_initial_assignment_relay_v2 まで、後者だけを元のOpenと現在のJに照合する。check_join_predecessor_v2 を保管原本の再読と共用。旧役務の鍵、本人の同意と元原資、現outpoint、残高、全額を維持する責任資本、先行R、期限を照合する。元の2署名、実手数料と2行の一括登録を再利用。再送は同一の未拘束原本が必要。差分の適用・撤回時は登録位置の口と照合する。本人別の未決数は期限で解放でき、口別の累計継続数と保存行数は独立に検査する。
- 新規 `personal_r2_raw_preview_and_fold_observe_the_same_charge_and_require_both_signatures`、`personal_rotation_selects_only_the_signed_previous_lock_and_never_installs_another_role`、`personal_rotation_limits_count_pending_by_prover_and_keep_expired_continuations_charged`。既存 `personal_relay_restore_links_the_signed_join_and_exact_partial_successor` の署名済みデータを共用。入力scriptと祖先の検査は外側の通常経路で別途必要。単体の登録試験を実支払の実証に含めない。
- `9e50560693`。通常のC支払と原本付き終了枠で消込印、対象入力、初回応答、支払前後の票を同じ paid_pair で確認。新規 `case_source_replay_rejects_reused_response_or_unit_even_at_equal_totals`、`full_case_refund_after_partial_spend_preserves_all_prior_service_fees`。既存 `full_case_reopens_equal_price_units_in_accepted_order_and_restores_both_receipts` を拡張。
- R2の登録だけではJの新規就任も実支出も発生しない。RFC-0010 §11.1で未割当の番号・署名domainは追加していない。r1にない固定目録、上限、前任と交代順を署名する新版の入口、Jの実部分支出、Cの受付・関係検査等の役務原本、全提供者の終端精算が残る。通常の差分だけでFullを推定しない。原本を再照合する redo_payment と undo_payment を全ブロックの再生に接続する必要がある。既存の版追加を伴う残件見積8〜16人日と共通化分を区別する。

### R09・10・13・14・26

`2d748c7c7b`。前回の下限説明を補正。実際の履歴下限は提供点とbootstrapの早い方で、発効点はbootstrapより後。通常の新規観測で対象になるのは提供点を跨ぐ再生。gc2_material_turns の後続の特定辺でUTXO差分が欠落し、未確認観測すべてが提供点以前と確認できる場合に限り、同一選択枝にある提供中の表を再読する。表全体のヘッダ照合と世代確認後、残る消費履歴を提供点から再開。異常や資源不足を支払済み扱いにしない。欠落差分のDBへの書戻し、全期間の提供者別履行・失権・保管料精算は未完。新規 `supplier_checkpoint_only_reopens_the_missing_post_turn_delta`、`supplier_checkpoint_reopens_live_coins_then_resumes_the_earlier_paid_leg`、`supplier_checkpoint_never_accepts_an_uncommitted_prefix_or_a_changed_epoch`。

### R05・17

`98bf8c9306`。隔離の読取専用 --print-paid-devnet-genesis におけるv1の export.trust.manifest と export.trust.operatorDigest を、独立リリース・最終設定・四DB・保護点・時刻と照合。候補生成は稼働中のVERIFIEDを必要とせず、署名・払出しの権限を与えない。正規リリース表は空で、独立承認と既払原本を伴う全writer復帰は未完。新規 `a_candidate_needs_both_pins_and_the_same_unexpired_original_through_export`、`pinned_candidate_inventory_needs_both_inputs_and_cannot_imply_adoption`、`candidate_output_must_be_outside_the_audited_journals_and_databases`。

### 統合

LLMarket Rust 17ファイル +1263/−139。Studio変更なし。Jの先行拘束検査とCの消込確認を共用し、UTXO種別、署名、DB、wire、残高台帳の追加なし。統合先LLMarket `e18e8117c3`、Studio `44faee8`、復旧枝 `84193b6da2` と仕様枝を含めた仮マージは競合なし。累積構文確認はLLMarket Rust 895（関数内断片1件を含む）、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。統合版と同じ作業中のAGENTS.mdは対象外。[合成API](t13-recovery-closure-api.md)は予算予約不足で送信・採用・課金なし。型検査、ビルド、試験実行、R19独立監査、R63資源実測、R66性能検証は①。T12移行、公開発効、実資金操作、配備、pushなし。

<a id="handoff194"></a>
## 第194回　J口の支払履歴と継続候補、提供者の原署名、復帰後の支払確認

T13新規Genesis、仕様枝 `6261f0c428`。LLMarket `f390b4c62d` からコード `cb4ae0f1c6`、Studio `0a3d95b`。実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。新規回帰9件と[同一会期の全46項目](t13-recovery-closure-drill.md#funds194)は未実行。

### R01・02・20〜25・30

- `1b8a37b939 e6eafb2923`。復元時の未使用J候補を、通常登録の差分適用・巻戻しと同じ check_personal_registration で検査する。支払後に残る別候補は当初の契約、受取人、登録位置、当初の資本、残存する先行Rを照合し、現在の残高と区別する。回収済みの先行原本の代用にはしない。A・C・Jの既存の支払順再生では、消費済みの中間出力を含め正確に同じ継続出力の候補が未結合なら拒否する。旧契約のRなし、過去の回収済みR、別出力の競合案と区別する。
- `pending_join_snapshot_reopens_the_signed_predecessor_and_preserves_competing_outputs`、`retired_join_competitor_uses_the_original_capital_after_another_partial_debit`、`an_exact_paid_output_cannot_be_pending_even_after_another_rotation`。既存の `retained_case_predecessor_rejects_another_contract_later_origin_or_refilled_coin` は先行と登録の取引IDを分け、同じIDを用いた拒否例を追加。
- `cb4ae0f1c6`。閉鎖前の prior_payments で、全口共通の支払順からJごとの受付・固定保管の最大2件を取り出す。実際のSettlementと支出前の役務、拘束、未払、受領票、出力と外部手数料を確認し、登録済みR2の結合と次の支払前の状態を照合する。元の資本を維持し、終了時に既払分を引く。元額20から2を支払った後は、本人へ18を返す場合と後発の保管料1と返金17に分ける場合を確認する。回帰 `two_join_units_follow_global_service_ordinals_without_reset_or_wrap`、`retired_join_partial_preserves_capital_and_returns_only_the_unpaid_cursor`。
- この照合で支払権は発生しない。RFC-0010 §11の新規Open・交代で署名する目録と直前役務・次ordinalの原本、専用の履行・閉鎖記録から通常のJ部分支出と全額精算を行う経路は未完。r1の空欄は流用しない。既存の手順・原期限・保留条件を継続する。

### R09・10・13・14・26

`feffb2ebcf`。Journal::finish と復元監査から、G14供給開始と経済公表で同一の提供者・Lease・供給開始点と両署名を照合。SDKの pageSources は両位置と収録元、取引ID、署名者位置を返す。現行のPublish・First・Nextから交代と全期間の履行や失権を推定しない。元の留保が続き、個別支払・返還は未完。回帰 `writer_reopens_the_same_signed_provider_at_supply_start_and_economic_publication`、`supplier_locations_keep_acceptance_and_contributor_distinct_at_a_tied_clock`、既存 `storage_reopen_requires_the_original_publication_and_held_first_after_release`、`writer_checks_the_signed_storage_split_before_posting_an_abandonment_refund`。

### R05・17

`c9add75a2a`。gc2_checkpoint_ready_v1 から check_published_prefix まで、復帰後も選択が動くたびに承認済みの支払履歴と選択中の未決を再確認。署名者の停止解除を自動化しない。別プロセスの発行許可との連動、全同期での再照合と独立した承認原本が残る。回帰 `recovered_writers_recheck_paid_points_and_only_still_selected_locks_after_reorg`、`a_changed_writer_cut_rechecks_pending_payouts_on_both_sides_of_a_fork`。

### Walletと引継ぎ

同じアドレスからの直接売却は既存実装を維持。maturity_candidate と maturity の check_capacity、install_market と永久LP再生の resolve_at_fill は元の受付版、Ticket、Final、登録受取先を使う。①は `direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart`、`order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell`、Studioのposition-observation.test.tsを含め、自然受賞から内部購入、売却、払出しまでの実証を区別する。

LLMarket Rust 18ファイル +1,145/−83。Studio変更なし。先行拘束、実出力、支払順の既存検査を共用。新しい資産台帳・署名形式・DB・wireなし。LLMarket統合先 `e18e8117c3`、Studio `44faee8`、復旧枝 `84193b6da2` と仕様枝を含む仮マージは競合なし。累積構文はLLMarket Rust 897（関数内断片1件を含む）、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。統合先と同じ作業中のAGENTS.mdは保全。[合成API](t13-recovery-closure-api.md)は予算予約不足で全8件未送信・採用なし。型検査、ビルド、実動、R19独立監査、R63資源実測、R66性能検証は①。T12移行、公開発効、実資金操作、配備、pushなし。

<a id="handoff195"></a>
## 第195回　AとJの既払、重複本文の回収、表示上限外の返金、復旧後の発行停止

T13新規Genesis、仕様枝 `6261f0c428`。LLMarket `1c37a519a3` からコード `762a7c3136`、Studio `0a3d95b`。実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。新規回帰8件と[同一会期の全46項目](t13-recovery-closure-drill.md#funds195)は未実行。

### R01・02・20〜25・30

- `7676c68345 762a7c3136`。閉鎖時の prior_payments でAとJのjournal再読を共通化。Spends::reopen で選択された実際の支出の前後、受領票と一回消費、直後のheadと実取引を照合。Aの既払い明細に通常経路の settlement::Paid、FailedPosterReturnV2、先行RとR2の結合検査を使う。明細を失った支出や、返金元の入替え、残高だけの差替えは拒否。回帰 `poster_debit_requires_the_ordered_service_receipt_and_the_actual_continuation`、`poster_return_uses_two_original_legs_but_one_receipt_and_one_refund_output`、既存 `retired_join_partial_preserves_capital_and_returns_only_the_unpaid_cursor`。
- `7676c68345`。Prunedの plan_relay_retirement_v2 で、J口を一律に対象外としていた分岐を変更。drained_join_relay_v2 が原資、元役務、本人返金の各消込印、受付役務料と継続拘束を同じ提供snapshotから点読する。受付料だけを一括又は先払いした口で、最も長い保管期限と最終支出後の巻戻し期間の双方を過ぎ、実本文・署名・料金が一致した場合に限り冗長な本文を対象にする。元の署名2行と料金・消込印・journalは残す。固定保管料も発生した場合、分割した資本返金、原本不足は回収しない。A/Cも支出と拘束の厳密な取引順を確認。回帰 `duplicate_join_payload_gc_reopens_the_terminal_refund_and_every_predecessor`、`retirement_requires_a_distinct_later_debit_even_on_a_tied_daa`、既存 `unused_and_drained_relay_gc_waits_for_both_custody_and_the_final_debit_rollback`。
- 新規Openの署名済み固定目録、交代の前任・次ordinal、保持確認、Jの通常の部分支出、実際の閉鎖原本・全額精算と復元が残る。first_archive は専用予約のない (2,1) を拒否する。NativeAssignmentFullHistoryV2 の undo_payment・redo_payment と通常ブロック処理の接続も未完。r1へ新しい権利を追加していない。GCの部品回帰は正規の全額精算を経た実DBでの回収実証と区別する。

### R09・10・13・14・26

`25505514fd`。SDKの dispatch::read と court_storage_with_funding_v3 が選択Bookのうち、明細32件の後にある同じ受取人・計上ブロックの返金を原資別、用途別、実coinbase出力又は親のキューに再照合する。対応明細がない返金は outsideCreditPrefix を維持。提供者ごとの全期間履行と失権の確定・個別支払は未完で留保を続ける。回帰 `refund_past_the_credit_prefix_must_fit_the_shared_queue_and_actual_drain`、`page_refunds_follow_their_credit_ids_even_when_a_provider_is_the_payer`。RPC検査 `shared_output_cannot_fund_more_than_its_value_or_swap_delivery_and_refund` も併用。

### R05・17

`f9f1ff7790`。CheckedCut::publish で発行元を固定。resolve_gc2_virtual_v1 の選択確定前に保護点、通知起点、合意障害、復旧済み支払と未決を照合し、不一致ならノード・別プロセスの許可を撤回。合意障害は停止を永続化し、履歴不足時は同一プロセスで再発行せず再起動時に原本を照合する。既に開始した処理、同期元切替、独立承認と検査器、解除規則が残る。回帰 `an_unpublished_or_staging_processor_cannot_withdraw_the_checked_owner`、`a_selected_consensus_fault_withdraws_the_ordinary_issuer_and_keeps_the_marker_stopped`、`a_committed_selection_veto_releases_the_recovered_companion_lease_and_never_reuses_it`。

### ①への引継ぎ

Wallet直接付与とnative売却は第194回の手順を継続。LLMarket Rust 20ファイル +1,271/−116。Studio変更なし。署名形式・UTXO種別・DB・wire・残高台帳の追加なし。LLMarket統合先 `e18e8117c3`、Studio `44faee8`、復旧枝 `84193b6da2` と仕様枝を含む仮マージは競合なし。累積構文はLLMarket Rust 901（関数内断片1件を含む）、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。統合先と同じ作業中のAGENTS.mdは保全。[合成API](t13-recovery-closure-api.md)は予算予約不足で全8件未送信・採用なし。型検査、ビルド、実動、R19独立監査、R63資源実測、R66性能検証は①。T12移行、公開発効、実資金操作、配備、pushなし。

<a id="handoff196"></a>
## 第196回　全額精算の再適用、保管不成立、本人返金と送信中の停止

T13新規Genesis、仕様枝 `6261f0c428`。LLMarket `53433c4229` からコード `0653f66ca7`、Studio `0a3d95b`。実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。新規回帰8件と[同一会期の全46項目](t13-recovery-closure-drill.md#funds196)は未実行。

### R01・02・20〜25・30

- `1b99faf572`。保存履歴の recover_assignment_full_history_v2 と実行済みIBDの stage_assignment_full_ibd_v2 が共用する load_assignment_full_history_v2 から、install_native_originals_v2 で各取引直前の状態と受付時の規則を使用。従来呼出しのなかった redo_payment と undo_payment を接続。既存writerが作る支払行と実際の差分を比較し、逆順の書込みで直前の状態と索引を再現する。別取引の行は複製せず、各支払で作業領域を解放。先行支払の再読も費用に含め、全件を通すまで取込済みにしない。回帰 `terminal_replay_charges_earlier_debits_again_before_installing_later_slots`、`full_poster_debit_rolls_back_a_late_duplicate_and_reopens_only_its_own_balance`、`full_ibd_prefix_is_pinned_to_its_parent_root_and_literal_executed_entries`。
- `0653f66ca7`。A・Jに共通の check_group で支払前後と閉鎖時の直前明細・一回印を照合。保管不成立の原本がある場合は、目録・判定・位置を閉鎖投影に保存する。各口の識別子1バイトを見積もり、不成立原本は省略した保管料1件分に収める。回帰 `joined_service_reopens_the_actual_poster_tail_and_both_debits_across_ordinal_rollover`、`closure_binds_the_original_lease_and_last_selected_frame_even_with_identical_outputs`、`fixed_metadata_close_reprices_each_original_before_deducting_paid_units`、`maximum_terminal_plan_matches_literal_closure_and_full_serializers`。
- 保存・取込み時に行う支払ごとの検査まで。通常ブロックで新版の履歴を作成・選択し、枝の撤回・差替えに伴い再読する入口は未接続。署名済み目録、専用予約、前任と次ordinal、保管確認の通常生成元、Jの部分支出、Cの費目別の担当と原契約が残る。旧 (2,1) の first_archive は拒否を維持。旧op12や現在残高から新しい権利を作らない。

### R09・10・13・14・26

`aaf9cfe0a9`。SDK court_storage_with_funding_v3 で、原資・明細とも表示上限外の最新親返金を本人の選択原本と未払残高に照合。同時に成立した他債権も含めて足りる場合に queued、不足時は awaitingSelectedHistory のまま同じページを再取得する。提供者別の全期間履行・失権を確定する原本がなく保管料は留保。回帰 `parent_refund_beyond_both_prefixes_needs_its_own_undrained_queue_balance`、`refund_past_the_credit_prefix_must_fit_the_shared_queue_and_actual_drain`。

### R05・17

`962d2314f1`。Signerは先頭バイトから、Walletは送信再開と応答時、P2は応答と4読者再照合後、Remote・FPは送信の最終応答時も発行許可を確認する。途中停止で送信済みの可能性があれば未確定。消費済みの原本・処理中のファイルを保全し、受付や拒否を推定しない。既送信バイトは回収不能。独立承認・既払原本・検査器、解除規則、同期昇格後の復帰が残る。

- `a_pending_wallet_send_cannot_reuse_a_lease_or_accept_a_reply_after_withdrawal`
- `withdrawal_during_signer_serialization_withholds_even_the_frame_prefix`
- `a_payout_reply_and_later_acknowledgment_each_require_the_same_live_binding`
- `a_block_reply_across_issuer_withdrawal_is_not_an_acceptance_or_peer_refusal`
- `withdrawal_in_the_final_broadcast_poll_keeps_the_original_staged_files`

### ①への引継ぎ

Wallet直接付与は resolve_at_fill、install_market、永久LP検査とSDK・CLI・Studioの受取先を再確認。回帰 `direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell`。LLMarket Rust 19ファイル +837/−131。Studio変更なし。未発効の閉鎖投影以外のDB構造、UTXO・署名形式、wire、受取先や残高台帳の追加なし。LLMarket統合先 `e18e8117c3`、Studio `44faee8`、復旧枝 `84193b6da2` と仕様枝を含む仮マージは競合なし。累積構文はLLMarket Rust 901（関数内断片1件を含む）、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。統合先と同じ作業中のAGENTS.mdは保全。[合成API](t13-recovery-closure-api.md)は予算予約不足で全8件未送信・採用なし。型検査、ビルド、実動、R19独立監査、R63資源実測、R66性能検証は①。T12移行、公開発効、実資金操作、配備、pushなし。

<a id="handoff197"></a>
## 第197回　受領票の順序、保管確認、提供者の登録と未払履歴

T13新規Genesis、仕様枝 `6261f0c428`。LLMarket `aaebc492f3` からコード `8c6ada2d20`、Studio `0a3d95b`。実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。[全46項目](t13-recovery-closure-drill.md#funds197)と新規回帰8件は未実行。

### R01・02・20〜25・30

- `8c6ada2d20`。A・Jの既払読取りとCの支払履歴で重複したop12照合を settlement/receipts.rs の ordered に集約。既存の固定長部分と実明細から得た件数・各受領票を順に比較し、入力側の件数による領域確保をしない。Aの通常支払・検証・保存前の control_entries と保管原本の check_archived_poster_debit_v2 も posted を経由し、役務料を含めてCaseと原位置まで照合。R2は従来の拘束検査を維持。失敗時の返金は2区分まで同じ決定1件を参照できる。Cの受付時には実際の取引から復号した応答を原本と突合し、取引全体と支払順の両方を保持する従来処理を維持した。
- 新規 `partial_service_reopens_every_literal_receipt_with_its_original_case_and_position`、`only_the_two_refund_legs_share_a_single_decision_receipt`。拡張 `assignment_utxo_debit_requires_matching_rooted_settlement`。既存 `expired_poster_refund_replays_both_legs_and_the_same_selected_cursor`、`archived_case_debit_rejects_equal_price_receipt_swaps_and_wrong_output_script`、`retired_join_partial_preserves_capital_and_returns_only_the_unpaid_cursor`。
- `1798c6ada7` と `8c6ada2d20`。終端判定はAssignment・Caseの実履歴か閉鎖時の親子から初めて保管確認点に達したブロックを照合する。成立は実受領票の位置、不成立は別途認証済みの判断と閉鎖原本・末尾位置が必要。境界の親子がどの履歴にもなければ保留。回帰 `first_selected_retention_crossing_allows_a_jump_but_not_a_later_equal_daa_block`、`retention_replay_requires_the_actual_branch_receipt_or_the_exact_native_closing_finding`。
- RFC-0010 §11.1の新版の番号・署名領域は未割当。旧op8から固定目録・専用予約、旧op13から直前の担当・次の交代順を推定しない。新版Openと役務交代、保管確認の通常生成、Jの通常部分支出、Cの費目別の担当・原契約、Fullの通常ブロックへの適用と再編接続が残る。旧版の first_archive は引き続き拒否。

### R09・10・13・14・26

`7fc26fed55`。GC2の Journal::finish から visit_holds、visit_assignments、checked_deliveries で初回供給時と復元時に登録済みLease、申立人・payerと元の承認順を照合。登録内容は既存のタグとBorshを保ち、料金表の複製を省く。全期間の履行・失権は提供者別の原本が不足しており、保管料を留保する。回帰 `first_delivery_reopens_the_registered_lease_and_original_approvers_before_release`、`filing_approvers_are_ordered_and_collapse_only_for_the_same_principal`、`storage_reopen_requires_the_original_publication_and_held_first_after_release`。

### R05・17

`60e437e98b`。GC2の replay_selected、inspect_selected_cut、check_selected_writer で、独立承認後の未払債務に対する支払が最後の共通未払点より後に選択されたことを確認。世代を分けて書き出した原本でもそれ以前の債務を追う。履歴不足時は保留。独立承認・既払原本と検査器、解除規則と通常再開は未完。回帰 `reopening_never_applies_a_later_receipt_to_the_same_unpaid_publication`、`later_payout_must_follow_the_last_shared_unpaid_block_even_on_a_detached_export`。

### ①への引継ぎ

Walletは maturity_candidate と maturity の check_capacity、install_market、永久LPの resolve_at_fill で元契約と登録先の判定を共有。通常注文の accepted_for_market は authenticated_first_payer_key を利用。回帰 `wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart`、`direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell`。元の支払時点と売却後の残高を分けてSDK・CLI・Wallet・Studioを照合する。

LLMarket Rust 19ファイル +735/−149。Studio変更なし。UTXO、署名形式、DB、wire、残高台帳の追加なし。LLMarket統合先 `e18e8117c3`、Studio `44faee8`、復旧枝 `84193b6da2`、仕様枝を含む仮マージは競合なし。累積構文はLLMarket Rust 903（関数内断片1件を含む）、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。統合先と同じ作業中のAGENTS.mdは保全。[合成API](t13-recovery-closure-api.md)は予算予約不足で全8件未送信・採用なし。型検査、ビルド、実動、R19独立監査、R63資源実測、R66性能検証は①。T12移行、公開発効、実資金操作、配備、pushなし。

<a id="handoff198"></a>
## 第198回　手数料入力、保管確認点、Jの部分支払、継続供給と復旧時の保護点

T13新規Genesis、仕様枝 `6261f0c428`。LLMarket `2aac0d9917` からコード `87ae16f422`、Studio `0a3d95b`。実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。[全46項目](t13-recovery-closure-drill.md#funds198)と新規回帰9件は未実行。

### R01・02・20〜25・30

- `87ae16f422`。Aの commit_authorized_assignment_spend_v2 とCの apply_case_source_settlement_v2 は、書込み前に check_assignment_debit_points_v2 を通す。両方の支払履歴も同じ直前の選択状態で照合。入力0は従来の実UTXO、支払額、原本と受取人の検査を維持する。手数料入力と継続出力は従来の出力検査を共有し、A・C・Jの元と現outpoint、Bond、未決escrowとの重複を拒否。継続なしでも手数料入力は検査する。交代時の原資照合と比較を共用し、Fullで別途作っていた他用途の拘束集合を廃止。回帰 `fee_suffix_and_successor_cannot_reuse_either_end_of_a_rotated_cursor`、`final_relay_accepts_only_one_current_lock_at_input_zero`、`expired_poster_refund_replays_both_legs_and_the_same_selected_cursor`。
- `8d03436cd9`。過去のA・J支払で selected_input を共用。Jは実役務料を debit_assignment_leg_v2 で控除して支払後の全行を再構成。元のR、継続のR2、閉鎖時までの留保を正規のペアと照合。使用済み中間記録は原条件で両方の除去が許される時だけ欠落可。回帰 `personal_rotation_requires_the_exact_live_lease_and_rejects_half_pruned_pairs`、`second_join_payment_uses_only_the_remaining_earned_service_and_keeps_the_original_lease`、`historical_partial_cannot_use_another_selected_payer_to_cover_the_fee`。
- `02ab10a795`。recover_assignment_full_history_v2 と stage_assignment_full_ibd_v2 の selected_terminal_request_v2 で閉鎖点の選択履歴と時計を確かめ、直前状態に一致する選択親からDAA基準未満の親まで辿る。親リンクと小型ヘッダーの各読取り前に作業量を引き、失敗分も計上。履歴と取引が離れていても最初の到達位置を得る。再選択時は前回の組を消去。first_archive は未照合の要求だけを返す。bind_retention_clock_v2 で元の時計・全役務・閉鎖原本と予約量を再検査するまで、保存・IBDの明細作成と支払を認めない。回帰 `retention_walk_reopens_an_eventless_crossing_and_stops_at_the_first_lower_parent`、`retention_walk_charges_each_read_and_never_treats_an_absent_header_as_a_negative_finding`、`retention_replay_requires_the_actual_branch_receipt_or_the_exact_native_closing_finding`。
- RFC-0010 §11.1の新版は未発効。現行の AdmissionMaterial の check_row は (2,1) 専用で、first_archive と交代は同版を拒否する。これは旧原本への遡及適用を止めるが、新版の署名済みOpen・交代と保管確認の生成元、新規Jの部分支出、Cの費目別の原契約、Fullの通常ブロックへの適用・再編が未接続。欠落から不履行を推定しない。最大契約数・入力数での走査費用と長い同値DAA区間の上限・再取得を①で実測する。

### R09・10・13・14・26

`d0036e25e3`。CourtPaymentAuditV3 から Receipts::rewind で Next だけがあった区間も処理。Book::check_retained_prefix で旧資料と解放履歴を保持し、追加分は受理ブロック、専用原資、提供者、残高を再照合する。回帰 `continuation_reopens_the_same_provider_terms_before_rewinding_the_delivery_credit`、`missing_next_holds_the_delivery_and_lock_refund_until_the_exact_carrier_reopens`。Publish・First・Next から提供者別の全期間履行や失権を推定しない。保管料の実支払と失権分の本人返還は保留。

### R05・17

`c209e4e823`。GC2独立審査・同期切替・書込み再開の各経路で元拘束、署名済み保護点と後続支払を各要求ごとに検査。同じ支払先ブロックの別要求をまとめず、既払原本と同じ保護ブロックで異なる状態ルートなら停止を維持。回帰 `one_accepting_block_does_not_merge_distinct_signed_payout_prefixes`、`later_settlement_cannot_reinterpret_a_prefix_retained_by_an_approved_receipt`。独立承認・既払原本と検査器、通知・保全喪失・合意障害の解除規則と通常再開が残る。

### ①への引継ぎ

Walletは maturity_candidate と maturity の check_capacity、install_market、永久LPの resolve_at_fill で元契約と登録先の判定を共有。通常注文の accepted_for_market は authenticated_first_payer_key を利用。回帰 `wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart`、`direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell`。元の支払時点と売却後の残高を分けてSDK・CLI・Wallet・Studioを照合する。

LLMarket Rust 19ファイル +738/−149。Studio変更なし。UTXO、署名形式、DB、wire、残高台帳の追加なし。LLMarket統合先 `e18e8117c3`、Studio `44faee8`、復旧枝 `84193b6da2`、仕様枝を含む仮マージは競合なし。累積構文はLLMarket Rust 903（関数内断片1件を含む）、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。統合先と同じ作業中のAGENTS.mdは保全。[合成API](t13-recovery-closure-api.md)は予算予約不足で全8件未送信・採用なし。型検査、ビルド、実動、R19独立監査、R63資源実測、R66性能検証は①。T12移行、公開発効、実資金操作、配備、pushなし。

<a id="handoff199"></a>
## 第199回　Open原本、交代枠、同期切替と退役再開

T13新規Genesis、仕様枝 `6261f0c428`。LLMarket `9ba2ad12e9` からコード `e9e8345e3e`、Studio `0a3d95b`。99行は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。[全46項目](t13-recovery-closure-drill.md#funds199)と追加4件・拡張回帰の実行は①。新たに完了へ移した行はない。

### R01・02・20〜25・30

- `e5264514b5`。same_block_case_relay_material_v2、Case用Rの保存済みOpen、認可上限のoriginal、通常のアーカイブ読取の4箇所を from_selected_open_v2 に集約。受理済みのordinal 0を同じ選択行から渡す。frame全体、対象、受理点、境界、原資料と容量、op8の元料金と固定署名対象を照合。履歴と金額が揃っても異なる同意は拒否する。既存の固定長と逐次比較を用い、3項目の個別復号を削除。閉鎖時と保存先の再生では価格検査と署名列の切出しを共有。MetadataReceiptも境界読取を共有し、通常操作として解釈しない。実取引、入力、本人鍵と署名の検査を維持。欠落から不履行を推定しない。
- 拡張回帰 `native_open_price_is_bound_to_literal_body_and_full_history_capacity` は完全な長さのop8と実際の見積りを持つデータを再符号化する。異なるnonce・資料提供期限・立証期限、別frame、同額で作り直した原本の差替えを拒否。署名欄は形状検査用であり本人認証の実証から除く。既存の `original_control_carriage_borrows_exact_body_and_rejects_detached_subject_or_origin` と `retention_reopens_exact_typed_receipt_and_pays_only_unsettled_units` も対象。
- `e9e8345e3e`。新版の事前検査 native_join_inventory_v2 と OriginalJoin の check_open で、未使用目録も含む履歴件数と容量下限、追加費用と資本の成立可能性を検査。実記録のヘッダー、制御情報、型付き受領記録を含める。最短の終了操作と加入に必須の部分だけの下限。全量の受入保証、実課金、資金移動の権限を与えない。各加入の実測額・本人上限・責任と累積枠は別途検査する。回帰 `open_leaves_room_for_both_receipts_per_account_and_one_closing_control`、`unfilled_catalogues_must_fit_the_original_fee_and_capital_even_at_the_last_daa`。
- RFC-0010 §11.1〜3の新版受付は未接続。現行check_rowが認める (2,1) を first_archive と prepare_successor は拒否する。旧op8には交代順別の目録と全役承認、旧op13には直前の役務・次のordinal・目録に対する新任の署名がない。未割当の番号や署名domainを追加しなかった。旧Rは空のop12専用。旧原本で非空receiptを認可しない。最小案は版を限定した署名対象の拡張後に、Jの先行R登録、本人の通常認証、履行原本とR2を一つの計画に束ね、terminal/prior/join.rs の検査をJの入力0・支出・履歴再生に共用すること。通常ブロックのFull、Cの費目別原本、担保の解放・回収と再編も残る。仕様枝の最小変更計画にある既存未完分8〜16人日（新版Open・J・Full、提供者別履行、担保、結合復元の各2〜4）を暫定目安とする。今回の共通化だけの追加工数には含めない。

### R09・10・13・14・26

今回は再調査のみ。既存 `d0036e25e3` 等で Journal::finish から配送・裁定・返金を確定し、CourtPaymentAuditV3 で実coinbaseと留保を確認。Publish・First・Next から保管者別の全期間履行・失権は証明できない。別契約の不履行記録を流用しない。選択版で期限・本人・帰責を拘束した原本、実引当と支払・返還が必要。回帰 `native_judgment_never_uses_a_sibling_payee_or_an_unrecorded_storage_failure`、`published_claim_reopens_all_original_service_debits_at_the_first_inconclusive_lock`。

### R05・17

`31961e1e12`。CheckedCut::confirm は同期昇格時の管理DB更新前後と旧DB退役前に、未発行の後継発行元の物理同一性、内容、別名、旧所有者を再照合。再起動時も confirm_retirement で保存履歴を再読する。正規の改名後に再取得する場合は移動先を照合。欠落や同内容の置換では退役と発行を止める。回帰 `switch_and_interrupted_retirement_require_the_same_prepared_issuer_until_publication`、`interrupted_retirement_cannot_forget_a_missing_pinned_release`、`later_generations_preserve_the_original_receipt_and_both_issuer_identities`。独立承認・既払原本と検査器、通知・保全喪失・合意障害の解除根拠、全writerの復帰が残る。

### ①への引継ぎ

Walletは maturity_candidate と maturity の check_capacity、install_market、永久LPの resolve_at_fill で元契約と登録先の判定を共有。通常注文の accepted_for_market は authenticated_first_payer_key を利用。回帰 `wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart`、`direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell`。既存の `direct_position_shows_the_original_recipient_without_selecting_a_legacy_balance` と `direct_issuance_reports_maturity_before_purchase_and_expiry_without_credit` も対象。元の支払時点と売却後の残高を分けてSDK・CLI・Wallet・Studioを照合する。

LLMarket Rust 18ファイル +481/−146。Studio変更なし。UTXO、署名形式、DB、wire、残高台帳の追加なし。LLMarket統合先 `e18e8117c3`、Studio `44faee8`、復旧枝 `84193b6da2`、仕様枝を含む仮マージは競合なし。累積構文はLLMarket Rust 903（関数内断片1件を含む）、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。統合先と同じ作業中のAGENTS.mdは保全。[合成API](t13-recovery-closure-api.md)は予算予約不足で全8件未送信・採用なし。型検査、ビルド、実動、R19独立監査、R63資源実測、R66性能検証は①。T12移行、公開発効、実資金操作、配備、pushなし。

<a id="handoff200"></a>
## 第200回　J支払の復元、個別担保回収と世代別の既払照合

T13新規Genesis、仕様枝 `6261f0c428`。LLMarket `7ba52501e8` からコード `490deb16a5`、Studio `0a3d95b`。99行は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。今回は判定変更なし。[全46項目](t13-recovery-closure-drill.md#funds200)と追加回帰8件は①が実行する。

### R01・02・20〜25・30

- `0a6ac8b57b` と `490deb16a5`。従来はJの更新を新規加入と同じ扱いで拒否し、履歴読込時はすべてのSettlementをAの最終支払にしていた。差分検査の visit_entries で、各役務の一回消費と受領行、R2の予約、J・Assignmentの変更、frameとheadを一まとまりにした。旧担当の原資、契約、鍵、役務原本、交代前の責任、手数料枠からの控除、継続先を適用・撤回の同じ時点で照合。既存の終端照合と予約更新・金額控除を共有。AとJの保存済み支払で元入力・実出力・額と手数料・他口拘束の照合を共有し、従来のA専用入口も残した。Aの後続支払がJの直後に来たときはJの継続先を再照合。選択履歴では実入力がAのときだけAの支払位置を進める。
- `personal_binding_debits_only_earned_fees_and_keeps_both_reservations`、`personal_service_replays_one_atomic_debit_with_the_selected_r2_and_literal_worker_output`、`personal_service_rejects_a_payer_output_even_with_the_matching_transaction_id_and_r2`。20のうち既得役務2を支払い、残りは費用3・資本10・余剰5。中途切断、原本・受取先・責任額・予約の差替え、再適用、撤回後の再生、保存行復元を照合。誤送先の対照例は取引・R2・境界を作り直す。旧Aの `expired_poster_refund_replays_both_legs_and_the_same_selected_cursor` も対象。
- 検査対象は選択済みの支払差分と保存履歴。合成回帰でFull署名や新規受付を実証しない。Rの有無から§11適用を推定しない。旧版の空のop12をJ部分払に転用しない。RFC-0010 §11.1の適用版・未割当符号と署名対象を混同せず、op8の追加目録とop13の同意、保持確認の全原本と実料金、通常のJ支出・全額精算への接続が残る。原本不足時は支払を保留し、選択原本再取得後に再検査。

### R09・10・13・14・26

- `69f517d801`。selected_v3 の初回回収で違反消費位置を一度走査し、直前のBond・予約元・対象lot・役務額の4更新と照合する。後からの解除を回収可能額に足さず、枯渇時も違反は一回だけ消費する。部分欠落時は停止し元の差分を再取得。個別回収の検査範囲はR14。提供者別の全期間履行、旧責任と失権、実返還・支払・未発行分を同時確定する処理は引き続き要修正。
- `mixed_bond_uses_the_debit_cut_on_detach_and_reapply_even_if_later_released`、`mixed_debit_requires_one_matching_slash_source_lot_and_role_counter`、`exhausted_lot_consumes_one_offence_without_reusing_another_roles_debit`。

### R05・17

- `4033886c12`。check_selected_writer は全世代で同じ既払照合を使う。重複範囲の原本一致と各未払点からの進行を確認し、別請求への払出・手数料入力の再使用を拒否する。停止後の独立承認、既払原本供給と原因別の復帰条件は未完。隔離専用の範囲を維持。
- `overlapping_writer_archives_keep_one_receipt_and_every_unpaid_cut`、`writer_refuses_a_reused_payment_transaction_or_fee_output_across_recovery_generations`。

### ①への引継ぎ

既存の `mdc24_issue_position_and_permanent_lp_share_one_reversible_journal`、`permanent_lp_reopens_original_curve_without_turning_receipt_into_balance` を旧版と新版で維持する。Walletは maturity_candidate と maturity の check_capacity、install_market、永久LPの resolve_at_fill で元契約と登録先の判定を共有。通常注文の accepted_for_market は authenticated_first_payer_key を利用。回帰 `wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart`、`direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell`。既存の `direct_position_shows_the_original_recipient_without_selecting_a_legacy_balance` と `direct_issuance_reports_maturity_before_purchase_and_expiry_without_credit` も対象。元の支払時点と売却後の残高を分けてSDK・CLI・Wallet・Studioを照合する。

LLMarket Rust 20ファイル +1086/−110。Studio変更なし。UTXO、署名形式、DB、wire、残高台帳の追加なし。LLMarket統合先 `e18e8117c3`、Studio `44faee8`、復旧枝 `84193b6da2`、仕様枝を含む仮マージは競合なし。累積構文はLLMarket Rust 905（関数内断片1件を含む）、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。統合先と同じ作業中のAGENTS.mdは保全。[合成API](t13-recovery-closure-api.md)は予算予約不足で全8件未送信・採用なし。型検査、ビルド、実動、R19独立監査、R63資源実測、R66性能検証は①。T12移行、公開発効、実資金操作、配備、pushなし。

<a id="handoff201"></a>
## 第201回　CaseとJの支払履歴、復元上限、分割申立てと復旧許可

T13新規Genesis、仕様枝 `6261f0c428`。LLMarket `2e6121afc8` からコード `fcb3976c2b`、Studio `0a3d95b`。99行は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。今回は判定変更なし。[全46項目](t13-recovery-closure-drill.md#funds201)と追加回帰8件は①が実行する。

### R01・02・20〜25・30、関連する R03・04

- `81a42e228f`、`2812de807d`。Caseで支払済みのJ口を未使用とみなす条件を分離。加入時は当時のF、原契約、役務署名、Rを開き、支払後は現在のR2、同じ返金原期限、実際の支払位置と直前行を照合する。履歴の逆算は既存の personal::reconcile を共有し、最大2段で加入原資に戻れない場合は拒否。未使用の初回返金には消費履歴を認めない。
- 回帰 `personal_service_replays_one_atomic_debit_with_the_selected_r2_and_literal_worker_output`、`personal_service_rejects_a_payer_output_even_with_the_matching_transaction_id_and_r2`。原本不足は再取得後に選択枝から再開。履歴回帰は新規支払の認可を与えない。RFC-0010 §11.1に必要な新版のop8目録・op13署名・保持原本、実料金、市場とは別のJ通常支払と全額精算は未完。check_row は2.1のみ。未割当の版や署名対象を推定していない。
- `287924a0ca`、`2812de807d`、`fcb3976c2b`。生きたAの原本再読込をCとは別に計上し、Joinと部分払のFull入力、役務と目的署名、R・R2を実際の読込に応じて集計。旧ブロックを戻すときはヘッダとdeltaのDAAを照合。復元専用の枠に新規役務1件、リレー登録2件を予約。前方適用は実行範囲のみ。拘束更新・既に実行済みのIBD参照に新たな署名を加算しない。
- `initial_case_prices_poster_and_source_packages_separately_at_the_selected_cursor`、`retained_debit_controls_use_their_actual_full_inputs_on_either_side_of_result`、`archive_replay_charges_new_roles_and_registrations_only_in_the_applied_interval`、`additional_case_prefix_or_attestation_alone_exhausts_native_capacity`。単一ML入力の対象例で初回Caseと抽選はそれぞれ18件。後続Caseを2度開くop12はsequence 2でも最低36件、259,884バイトで131,072バイトを超過する。拒否を維持。履歴が揃っても上限を超える場合は再取得だけでは進まない。上限変更や署名省略は行わず、通常精算の到達性を未解消とする。

### R09・10・13・14・26

- `0f33e52f00`。CLIのcourt_reporterでstageをcommitにし、disclosureに署名済みFirstの生バイト、gc2_firstにreservation・witness・depositとordinaryの各pointとentry・feeを指定。SDKのGc2Firstから選択済みのClaim・契約・申立人・立証者・証拠全体を照合する。Firstの公開前に事前登録し、開示と実際の支払は既存の判定に従う。提供者別の全期間履行、失権と実支払の完結は未確認。
- `paid_commitment_and_reveal_bind_the_claimant_and_signed_prover_when_payment_is_delegated`、`paid_commitment_matches_the_selected_split_and_requires_measured_refutation`、`split_commit_requires_an_explicit_first_and_both_funding_inputs`。P2の署名済み原本・重複・期限は `gc2_selected_publication_reorg_keeps_observed_head_and_reverts_economic_receipt`、`certified_trace_uses_first_threshold_block_across_repost_snapshot_and_reorg`。

### R05・17

- `c93eabc257`。原本移動完了後、発行許可の作成に失敗したときは未発行と保全を排他下で再照合する。容量・メモリ不足だけ再試行可能。独立承認、原因別の停止解除と全writerの実動確認は残る。
- `a_detached_recovery_lease_waits_for_storage_without_reactivating_the_old_writer`、`lease_refusal_cannot_hide_a_changed_original_or_turn_an_unknown_hold_into_a_retry`、`only_the_checked_successor_installation_may_replace_a_cold_predecessor`。

### EVMを利用しない市場と①への引継ぎ

M01〜04の静的判定を維持。T13のcheck_baseは既存EVM起動条件の継承を拒否する。T13の公開Genesisと初回Falcon発効設定は未承認。kaspadの既定featureはevmを含む。利用者がEVM・ブリッジ・Gasを使わずに売買できること、EVMを含まない成果物の起動、D07の独立認可を区別する。

既存の `mdc24_issue_position_and_permanent_lp_share_one_reversible_journal`、`permanent_lp_reopens_original_curve_without_turning_receipt_into_balance` を旧版と新版で維持する。Walletは maturity_candidate と maturity の check_capacity、install_market、永久LPの resolve_at_fill で元契約と登録先の判定を共有。通常注文の accepted_for_market は authenticated_first_payer_key を利用。回帰 `wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart`、`direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell`。既存の `direct_position_shows_the_original_recipient_without_selecting_a_legacy_balance` と `direct_issuance_reports_maturity_before_purchase_and_expiry_without_credit` も対象。元の支払時点と売却後の残高を分けてSDK・CLI・Wallet・Studioを照合する。

LLMarket Rust 18ファイル +838/−109。Studio変更なし。UTXO、署名形式、DB、wire、残高台帳の追加なし。LLMarket統合先 `e18e8117c3`、Studio `44faee8`、旧復旧 `84193b6da2` と仕様 `6261f0c428` は枝の参照がなく、統合先に含まれる両コミットを使用。両リポジトリの仮マージは競合なし。累積構文はLLMarket Rust 908（関数内断片1件を含む）、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。統合先と同じ作業中のAGENTS.mdは保全。[合成API](t13-recovery-closure-api.md)は予算予約不足で全8件未送信・採用なし。型検査、ビルド、実動、R19独立監査、R63資源実測、R66性能検証は①。T12移行、公開発効、実資金操作、配備、pushなし。

<a id="handoff202"></a>
## 第202回　Caseの署名再照合、資料要求と応答の認可上限、立証者の事前登録と復旧

T13新規Genesis、仕様枝 `6261f0c428`。LLMarket `01de4db5da` からコード `3e7bd04e23`、Studio `0a3d95b`。99行は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。今回は判定変更なし。[全46項目](t13-recovery-closure-drill.md#funds202)と新規7件・改名2件を含む回帰は①が実行する。

### R01・02・20〜25・30、関連する R03・04

- `ef609c3ab1`、`34e1e1f337`。選択枝の読込と適用でそれぞれ独立に署名原本を認証。各履歴のResult・鍵・署名・ClaimIndex・役務・契約・原資・初回outpoint・実拘束額・責任を比較し、状態と履歴の連結を再検査。BindResultと完全に一致する場合だけ同じ読込中の署名検査を共有する。Courtの受付、資格、期限とFull入力は維持。別の枝・試行への持越しなし。
- `bf48beee4d`、`3e7bd04e23`。後続Caseを一律拒否していた箇所で、下限検査後に履歴のFull入力、役務、証人、要求、R2と投票を集計する。資料要求の署名は原本の役割・鍵・範囲を照合後、台帳のprepare_requestで反映前に一度検証。重複・重なる要求も一件ずつ検証。署名不一致は拒否し、原本欠落時は同じ選択点から取得し直す。
- 単一ML入力、加入なしの例では初回の基礎検査が13件から10件。A・C存続時は4件追加し、現入力1、過去の要求のFull・要求署名・役務各1で応答は18件（129,942バイト）。1件増で137,161バイトとなり上限131,072を超過。op12はsequence 2でも独立の2読込で下限が36件から22件（158,818バイト）に下がるが依然拒否。op7と決定処理も上限を緩和しない。RFC-0010 §11.1の新規op8・13署名原本、役務交代とJ通常支払、全額精算は未完。check_rowは2.1限定を維持。
- 回帰 `assigned_checker_shares_only_the_exact_bind_signatures_at_the_original_clock`、`case_prefix_compares_every_original_signature_and_clock_but_rechecks_live_rows`、`source_reply_prices_every_request_and_full_input_against_the_same_selected_head`、`consumed_assignment_return_counts_both_walks_and_their_full_archived_inputs`、`literal_case_inputs_still_bound_the_walk_after_matching_signed_prefixes`。末尾2件が旧フィルタ consumed_assignment_return_cannot_fit_even_before_its_full_archived_inputs と additional_case_prefix_or_attestation_alone_exhausts_native_capacity に対応。
- 併走回帰 `independent_common_journal_full_body_equality_does_not_bypass_request_signature_or_g14_authentication`、`independent_logical_duplicates_still_require_actor_g14_clock_and_origin_authorization`、`scheduled_draw_charges_both_result_journals_on_each_walk`、`case_body_charges_repeated_literal_checks_and_requires_canonical_lengths`、`physical_votes_follow_each_session_and_each_retained_worker_decision`。

### R09・10・13・14・26

- `a21c074294`。GC2立証者の事前登録対象を次DAA時点の採掘者・G14・P2署名者の原期限、lot原本、他の留保控除後の回収可能額で制限。事前登録で投票や支出は生じない。公開断片だけでは提供者別の全期間履行、失権と実支払を確定できない。
- `paid_precommit_uses_each_live_role_deadline_and_the_collectible_remainder`、`gc2_selected_publication_reorg_keeps_observed_head_and_reverts_economic_receipt`、`certified_trace_uses_first_threshold_block_across_repost_snapshot_and_reorg`。

### R05・17

- `1b0ed32003`。停止原本の保存再試行で短い断片が残ったとき、所有者と先頭部分が一致する完全な原本または意図と完全な保存準備記録を再照合。部分同士の合成、審査中の置換と旧writer復帰を拒否。独立承認、原因別の停止解除、全writer復帰は未完。
- `a_short_retry_never_fills_a_partial_pair_or_masks_a_conflict_during_review`、`retiring_a_short_retry_cannot_remove_an_identical_replacement`、`short_conflict_retry_defers_to_the_exact_staged_linked_or_durable_original`。

### EVMを利用しない市場と①への引継ぎ

M01〜04の静的判定を維持。T13のcheck_baseは既存EVM起動条件の継承を拒否する。T13の公開Genesisと初回Falcon発効設定は未承認。kaspadの既定featureはevmを含む。利用者がEVM・ブリッジ・Gasを使わずに売買できること、EVMを含まない成果物の起動、D07の独立認可を区別する。

既存の `mdc24_issue_position_and_permanent_lp_share_one_reversible_journal`、`permanent_lp_reopens_original_curve_without_turning_receipt_into_balance` を旧版と新版で維持する。Walletは maturity_candidate と maturity の check_capacity、install_market、永久LPの resolve_at_fill で元契約と登録先の判定を共有。通常注文の accepted_for_market は authenticated_first_payer_key を利用。回帰 `wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart`、`direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell`。既存の `direct_position_shows_the_original_recipient_without_selecting_a_legacy_balance` と `direct_issuance_reports_maturity_before_purchase_and_expiry_without_credit` も対象。元の支払時点と売却後の残高を分けてSDK・CLI・Wallet・Studioを照合する。

LLMarket Rust 21ファイル +1157/−207。Studio変更なし。UTXO、署名形式、DB、wire、残高台帳の追加なし。LLMarket統合先 `e18e8117c3`、Studio `44faee8`、旧復旧 `84193b6da2` と仕様 `6261f0c428` は枝の参照がなく、統合先に含まれる両コミットを使用。両リポジトリの仮マージは競合なし。累積構文はLLMarket Rust 911（関数内断片1件を含む）、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。統合先と同じ作業中のAGENTS.mdは保全。[合成API](t13-recovery-closure-api.md)は予算予約不足で全8件未送信・採用なし。型検査、ビルド、実動、R19独立監査、R63資源実測、R66性能検証は①。T12移行、公開発効、実資金操作、配備、pushなし。

<a id="handoff203"></a>
## 第203回　A・C精算の原本共有と手数料入力、GC2支払履歴、復旧審査の排他

T13新規Genesis、仕様枝 `6261f0c428`。LLMarket `44c94c41fc` からコード `94bb55a8fb`、Studio `0a3d95b`。99行は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。今回は判定変更なし。[全46項目](t13-recovery-closure-drill.md#funds203)と新規6件を含む回帰は①が実行する。

### R01・02・20〜25・30、関連する R03・04

- `94bb55a8fb`。従来は消費済みAssignmentのop12を認可枠で一律拒否。候補と搬送で同じ親履歴を二度読み、継続契約を解決するためにOpenをさらに開く経路だった。今回、A・CのUTXO候補から受理した取引のFull検査へ、元の履歴とメモリ予約を移す。親、状態root、署名を含む全取引ハッシュ、Assignment、Case、入力0の原資を照合。メンバーの破棄時に未使用分を解放。別の親・別の再試行・mempoolからの持越しなし。未消費のAは従来の経路。
- 元のminer・payer、Openの3役、初回CのRはサイン対象・原鍵・署名原本を同じ読込内で照合。前任の役務行は退任フラグ以外がOpen原本と一致する場合だけ共有し、退任時点の権限・責任は都度再検査。Join署名とR2は共有しない。候補・仮適用・本適用の各時点でCourtを再構築し、要求、役務、履歴、投票、実残額と支払可否を照合する。認可上限、作業量、原期限、ロールバックとIBDの原本要件は維持する。
- 署名検査の見積例はML単独の各履歴入力1、追加のJoin・投票・後継支出なし。Aの期限切れ返金は現入力1で11件、手数料入力を含めて13件。初回A・CのRが両方生きていれば各4件追加して15・17件。元の立証者の要求と応答を経た非リレーCは現入力2で17件（現入力の2回分4、元署名5、Open・二つのBind・要求・応答のFull計5、要求の再検査3）。履歴の要求側を2入力にすると18件で129,942バイト、3入力で19件となり上限131,072バイトを超過。単一のC入力だけでは外部手数料を払えない。実際の原資の入力数、手数料、後継の必要額、署名種別と選択状態は①が確認。上限内の例を受理・実支払の証明に使わない。
- 回帰 `payment_history_requires_the_same_selected_parent_root_and_full_signature_script`、`payment_anchor_reopens_only_its_signed_rows_and_exact_journal_head`、`payment_replay_compares_the_original_prover_at_each_prefix_even_after_rotation`、`consumed_assignment_return_counts_both_walks_and_their_full_archived_inputs`、`source_reply_prices_every_request_and_full_input_against_the_same_selected_head`、`physical_votes_follow_each_session_and_each_retained_worker_decision`。既存の `case_preview_binds_once_to_the_actual_acceptance_position_and_fee`、`case_payment_reopens_the_same_pre_event_head_on_attach_and_detach`、`case_successor_reopens_the_original_reservation_even_when_the_balance_matches` を併走。
- 原本欠落は選択枝から再取得。上限超過は再取得のみでは進まない。R2を要する精算、複数役務・P票、op7、成熟時の予約上限に未解消の経路が残る。RFC-0010 §11.1の新版op8・op13と保管原本、J通常支払、全額精算も未完。

### R09・10・13・14・26

- `151c235ec5`。GC2の共有払出鍵を子の残額から全書込にわたり逆算し、通常の選択履歴のundo・redoで照合。前方の既払集計でもDOCKETのないブロックを含め途中の減額と受取先変更を拒否。全額払い後の同じ鍵の再利用は維持。外部原資を照合する上位呼出と提供者別の全期間履行・失権は未完。
- `an_intervening_write_cannot_replace_an_unpaid_service_before_failure`、`shared_docket_credits_reject_replaced_debt_even_when_the_child_total_matches`。

### R05・17

- `722ddb29d3`。独立審査の原本確定時に保全喪失記録・通知復元・保存再試行を排他制御。審査中の未保存喪失を同じ読取器で再照合。別プロセス内だけにある未保存原因は未観測。承認・既払原本の実入力、原因別解除と全writer復帰は未完。
- `final_review_excludes_a_second_custody_recorder_without_losing_its_pending_stop`、`a_cold_custody_loss_retry_finishes_only_the_exact_approved_owner_without_enabling_writers`、`a_reacquired_notice_body_requires_the_original_local_references_intent_and_stopped_owner`、`original_review_requires_every_retained_cause_and_both_operator_pins_and_never_releases`。

### EVMを利用しない市場と①への引継ぎ

M01〜04の静的判定を維持。T13のcheck_baseは既存EVM起動条件の継承を拒否する。T13の公開Genesisと初回Falcon発効設定は未承認。kaspadの既定featureはevmを含む。利用者がEVM・ブリッジ・Gasを使わずに売買できること、EVMを含まない成果物の起動、D07の独立認可を区別する。

既存の `mdc24_issue_position_and_permanent_lp_share_one_reversible_journal`、`permanent_lp_reopens_original_curve_without_turning_receipt_into_balance` を旧版と新版で維持する。Walletは maturity_candidate と maturity の check_capacity、install_market、永久LPの resolve_at_fill で元契約と登録先の判定を共有。通常注文の accepted_for_market は authenticated_first_payer_key を利用。回帰 `wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart`、`direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell`。既存の `direct_position_shows_the_original_recipient_without_selecting_a_legacy_balance` と `direct_issuance_reports_maturity_before_purchase_and_expiry_without_credit` も対象。元の支払時点と売却後の残高を分けてSDK・CLI・Wallet・Studioを照合する。

LLMarket Rust 21ファイル +854/−202。Studio変更なし。UTXO、署名形式、DB、wire、残高台帳の追加なし。LLMarket統合先 `c46cdea278`、Studio `44faee8`、旧復旧 `84193b6da2` と仕様 `6261f0c428` は枝の参照がなく、統合先に含まれる両コミットを使用。両リポジトリの仮マージは競合なし。累積構文はLLMarket Rust 911（関数内断片1件を含む）、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。作業中のAGENTS.mdは保全。会期はユーザー更新と統合先の12時間条件を適用。[合成API](t13-recovery-closure-api.md)は予算予約不足で全8件未送信・採用なし。型検査、ビルド、実動、R19独立監査、R63資源実測、R66性能検証は①。T12移行、公開発効、実資金操作、配備、pushなし。

<a id="handoff204"></a>
## 第204回　Courtの投票・成熟・解除とGC2の原本照合

LLMarket `0bb2d6487f` から `654ab2764c` まで。Studio `0a3d95b` は変更なし。99行の静的判定は実装確認80、要修正16、検証のみ1、外部入力待ち2。①の[同一会期の確認手順](t13-recovery-closure-drill.md#funds204)に追加。新規回帰9件は未実行。

### EVMを使わない市場

S12・M01〜04・C03・R27は実装確認を維持。MOE3の accepted_for_market は authenticated_first_payer_key でML-DSA-87の支払元と入金を確認。対象契約の resolve_at_fill は原Job・Claim・Ticket・Bond・登録先を照合し、自然受賞後の成熟・責任解除・内部購入が成立した分だけ wallet_position へ直接加算する。旧Bond残高を移さず、中間Transferは不要。売り予約、売却代金の払出待ち、受領済みUTXOは別に追う。D07のAccount・EVM認可は維持。

①は `wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart`、`direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell`、`tx06_native_two_market_suffix_reverts_prices_allowance_nonce_and_payout`、`equal_daa_and_move_leave_two_seller_rows_across_a_full_payout_prefix` を確認する。SDK・CLI・Wallet・Studioで元の付与量と現在の売却可能量を区別し、同一会期で実際の代金受領と再利用を照合する。

### R01系9件、R03・R04

`654ab2764c`。取引と予定処理で Quote::replay を共用。選択親のOpen、両BindResult、制御とCase履歴を開き、同一Caseの採用済み票を累積。親、状態根、割当、対象の順序とjournal先端を照合し、変更時は再取得を待つ。保持する検証結果は同じ結果・証人・鍵・署名に限定。再適用ごとの役務、期限、実行内容と各packet署名を引き続き確認する。

非リレー、追加制御なし、各取引1入力、ExactFrame 1件の例で初回Frame 14、Finish 15、初票18、成熟18、個別解除16。18件で129,942バイト、19件で137,161バイトとなり上限131,072を超える。追加票、複数Frame、R2・交代、実際の手数料入力を含む成立は別判定。未消費失効返金の履歴再読、Jの実払い、全額精算が残る。

- `retained_opening_binds_the_literal_result_witness_key_and_signature_across_replay`
- `merged_attestations_keep_independent_case_counts_and_atomic_retry_prefixes`
- `first_frame_and_finish_charge_opening_once_and_every_exact_packet_twice`
- `first_attestation_prices_current_and_historical_signatures_on_each_pass`
- `scheduled_decision_and_individual_release_charge_literal_archive_and_distinct_probes`

### R06系5件、R05・R17

`1226d6571b`。GC2支払監査と外部照合で FundingCut::reopen を共用。初回失敗とLの実際の選択履歴を分け、担保繰延時は後発Firstを含む既払・未払と当時の費用を再構成する。外部原資とlotを結ぶ認証原本と通常経路の呼出、提供者別の全期間履行・失権・解除は未完。

- `deferred_bond_includes_a_late_first_at_lock_without_rewriting_the_failed_publication`
- `a_late_original_can_share_a_tied_clock_but_never_move_an_existing_claim_boundary`
- `reopened_failure_preserves_only_the_fees_and_unresolved_duties_actually_present_on_each_cut`

`2a7ec2733e`。seal_publication と publish_under_marker で後継発行元と保全履歴を再確認。消失、同内容の別ファイルへの置換後も停止を保存。復帰には独立承認と既払原本が必要で、全writerの復帰は未完。回帰 `a_lost_committed_successor_stays_stopped_after_restoration_on_either_side_of_the_seal`。

### 静的確認

Rust 26ファイル +1,143/−422。UTXO種別、署名、DB、wire、残高台帳に追加なし。累積構文確認はLLMarket Rust 912、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30とTS/TSX 30。統合先 `b4ab840652` とStudio `44faee8` への仮マージは競合なし。復旧 `84193b6da2` と仕様 `6261f0c428` は統合先に含まれる。既存AGENTS.mdの編集を保全。[合成API](t13-recovery-closure-api.md)は予約予算不足で8件ともプレビューのみ。型検査・ビルド・回帰実行・実動とR19独立監査、R63資源実測、R66性能検証は①。T12移行、公開操作、実資金操作、配備、pushなし。

<a id="handoff205"></a>
## 第205回　未消費返金とA・C後継登録、無配当の裁定と担保回収、選択履歴の一時保留

LLMarket `80361e10c9` から `473462b55a` まで、Studio `0a3d95b` は変更なし。新規回帰8件、改名・拡張1件、既存の関連回帰も更新。①は[該当試験と期待値](t13-recovery-closure-drill.md#funds205)を同一会期で確認する。99行の判定は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。設計・静的確認から実動の合格を推定しない。

### R01系9件、R03・R04

`40c0617319`。未消費A口は実入力で開いたOpen・加入履歴・取消または失効の確認結果を、その候補のPaymentArchivesでFull受付まで保持する。A・Cの後継R2は payment_relay_archive_v2 で旧outpoint、後継位置、金額、署名原本、原期限を照合する。受付時に親・状態根・DAA・全署名込み取引・Assignment・Case・用途を比較し、候補の撤回で破棄する。履歴読取は各2回から1回。仮適用と本適用で当時の役務、保管義務、入力、継続出力、支払先、残額、一回消費と署名を再確認。現在のUTXO照合は matches_funding_continuation_v2 を共用する。未取得は保留し、実出力欠落で継続を認めない。

未消費失効の最小例は現在2入力の通常検査とFullで4、旧役務3・Open 1・Expire 1・旧R署名2で7、後継Fullと署名で3、仮・本の署名で4、計18（129,942バイト）。旧見積24はFullと後継結合を一部数えず、原本再読を含む実検査の上界は28だった。追加署名2のCancelや加入時は上限超過が残る。手数料や署名要件、上限は変更なし。J口の通常支出、全額精算、追加票や複数Frameでの成立は未完。

- `unused_expiry_reserves_one_archive_both_current_inputs_and_both_successor_bindings` に旧フィルタを改名。 `continuation_reads_one_registration_but_never_shares_live_prefix_signatures`、`only_locked_remainders_require_a_registration_after_the_worker_or_all_receipts`。
- `qualified_successor_requires_the_exact_live_continuation_after_all_payees`、`unused_refund_binds_the_live_service_lock_before_external_change`、`payment_history_requires_the_same_selected_parent_root_and_full_signature_script`。
- `unconsumed_assignment_refund_preserves_service_and_liability_on_the_continuation`、`expired_poster_refund_replays_both_legs_and_the_same_selected_cursor`、`case_source_rotation_uses_the_output_after_all_receipts_and_an_unspent_lock`。

### R06系5件

`473462b55a`。GC2の履歴読取で配当債務の有無と担保回収の検査範囲を分離。支払履歴を最初の裁定まで戻し、当時のClaim、選択位置、裁定原本が揃うまで完了させない。undoとredoのcheck_childでは、既存のBond、原資、lot、予約減少と違反消費に加え、その直後の未配当の回収記録を照合。元の申立、証拠、回収上限、元本減、初回burn、配当留保を比較し、回収0でも違反の消費履歴を必要とする。外部Sourceとlotの認証済み対応、外部既払の通常呼出、保管者別の全期間履行と失権は未完。

- `a_ruling_without_reporter_debt_still_requires_its_first_selected_edge`、`a_later_award_or_burn_cannot_replace_the_original_lot_receipt`。
- `mixed_bond_uses_the_debit_cut_on_detach_and_reapply_even_if_later_released`、`exhausted_lot_consumes_one_offence_without_reusing_another_roles_debit`、`expired_finder_income_requires_the_budget_tick_and_a_later_selected_coinbase`。

### R05・R17

`d097d6ac8d`。選択履歴の一時保留では両writerの権限を同じプロセスで復帰させず、監視時に保管喪失を誤記録しない。実際の喪失・競合・合意障害は引き続き停止。再起動後の正規審査には独立承認と既払原本が必要。未採択の解除条件は追加していない。

- `a_selection_hold_survives_idle_without_inventing_a_custody_loss_or_reissuing_the_lease`、`a_withdrawn_writer_still_retains_real_conflicts_and_detects_replaced_originals`、`a_committed_selection_veto_releases_the_recovered_companion_lease_and_never_reuses_it`。

### 確認範囲

Rust 20ファイル +629/−246。新しい資産台帳、UTXO種別、署名形式、DB、wireなし。市場は第204回のnative通常経路とD07の認可を維持。累積構文確認はLLMarket Rust 912、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。統合先 `b4ab840652`、Studio `44faee8` への仮マージは競合なし。復旧 `84193b6da2`、仕様 `6261f0c428` は統合先に含まれる。既存のAGENTS.md編集を保全。[合成API](t13-recovery-closure-api.md)は予約予算不足で送信・採用なし。型検査、ビルド、試験実行、実動、R19独立監査、R63資源実測、R66性能検証は①。T12移行、公開操作、資金操作、配備、pushなし。

<a id="handoff206"></a>
## 第206回　署名付き取消の後継原資、許可中の撤回とnative市場の確認範囲

LLMarket `23a40de49e` から `35b0fc6690`、Studio `0a3d95b` 変更なし。実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。[①の回帰と実測](t13-recovery-closure-drill.md#funds206)。新規回帰3件、改名・拡張2件。

### R01系・R03・R04

`35b0fc6690`。第205回の未消費A口返金で、後継R2原本を開く際の署名対と、同一op12の仮適用・本適用時の署名対を合わせて3組検査していた。後者を実際の支払処理が所有する1組に統合した。PositiveAssignmentRawActionV2の共有範囲に限定し、payerの本人性、両署名を含む全原本のmaterial_idと作業領域を毎回照合する。原本差替えや失敗から別の支払権を作らない。候補破棄で解放し、再開時に新規取得。原本照合・両Full入力検査・各段階の拘束額、旧責任、実出力、料金、期限、一回消費の検査は維持。Open、C口、J口の署名回数は変えない。キャッシュ成否で予約を返さない。

第205回と同じ最小構成で失効18→16件、署名付き取消20→18件。18件は129,942 B・72単位、追加1件で137,161 Bとなり131,072 B超過。実行時の受理は①が判定する。

- `poster_successor_binds_both_signatures_and_payer_to_one_payment_only`、`unused_cancel_fits_one_successor_pair_and_charges_both_current_input_checks`、`relay_meter_separates_payment_open_and_case_binding_counts`。

現行のA・C支出と新版のA・C・J全額精算を区別する。新版のfirst_archiveを作る通常経路、交代の署名原本、MetadataReceipt、J口実支出と全額精算・両IBDの初期履歴生成は未完。既存r1への権限追加なし。R06系5件は第205回の判定を維持。

### R05・R17

`9f0d2af668`。GC2のfinal_permitとrecheck_live_custodyで原本読取後に停止状態を再確認。選択保留中の初回通知で保全領域の排他待ち前に停止を記録。独立承認・既払原本の供給、全writer復帰の確認が残る。

- `selection_withdrawal_during_the_final_custody_read_cannot_grant_a_native_permit`、`first_notice_after_a_selection_hold_stops_the_marker_before_reserving_evidence`。

### 市場とノード

M01〜M04・S12・C03・R27は実装確認7行。新契約はposition_fillのresolve_at_fillから登録済み宛先のwallet_positionへ直接付与。通常注文はmoe3_orderのaccepted_for_marketからauthenticated_first_payer_keyを使用する。追加口座、EVM署名・Gas、ブリッジ、中間移転が不要な市場経路を維持。`direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`two_sales_of_one_owner_share_one_rounded_payment_after_the_bid_refund`。実動一巡は未判定。

kaspad/Cargo.tomlの標準機能にevmを含む。kaspad/src/daemon.rsでは非搭載版でEVMが発効済みまたは発効予定の場合に起動を拒否する。GC2復旧も発効済みの履歴では実行状態を要求する。既存契約・資産・履歴とD07を維持し、Genesis設定や実行機能を変更していない。

### 確認範囲

Rust 8ファイル +163/−18。新しい資産台帳、UTXO種別、署名形式、DB、wireなし。累積構文確認はLLMarket Rust 912、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。統合先 `b4ab840652`、Studio `44faee8` への仮マージは競合なし。既存のAGENTS.md編集を保全。[合成API](t13-recovery-closure-api.md)は予約予算不足で送信・採用なし。型検査、ビルド、実動、R19独立監査、R63資源実測、R66性能検証は①。公開操作、資金操作、配備、pushなし。

<a id="handoff207"></a>
## 第207回　EVMを使わない市場と共通精算の到達点

LLMarket実装 `34c7a6a262`、Studio `0a3d95b`。T13新規Genesis。99行は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。①は[全46行と今回の再検査](t13-recovery-closure-drill.md#funds207)を同一候補で判定する。

### 市場

M01〜M04・S12・C03・R27の7件は静的に実装確認。新契約のresolve_at_fillで元Claim・登録受取先と受付版を照合し、成熟と購入成立後にwallet_positionへ付与。旧Bondは自動移行しない。通常注文はmoe3_orderのauthenticated_first_payer_keyで本人を認証。中間Transfer、Falcon登録、EVM接続、Gas、ブリッジは不要。自然受賞から売却代金の受領、再注文、再編・再起動・両IBD後の残高まで実動判定は未実施。

kaspadの既定機能はevmを含む。標準DEVNET_PARAMSはDAA 0発効で、daemon.rsはEVM非搭載時に発効済み・発効予定の網への起動を拒否。既存のEVM資産、D07、Genesis設定は維持。EVM非搭載のチェーン全体の実証は含まない。

### R01系9件とR06系5件

- `ff2ff65f61`。SelectedFundingV2からA・C・Jの拘束を共有。Fullの77バイト要求では最初の実入力、元原資、現出力、金額、所有者、他の拘束と登録済み解錠列を支払判定前に確認。署名検証と実支出は別途必要。回帰は `full_preflight_requires_the_selected_join_coin_and_literal_registered_unlock`。
- `38759e2848`。Pruning、cold start、UTXO importで保管終了後のFirstなしPublishも保持範囲で再照合。履歴欠落は再取得待ち。回帰は `released_publish_without_first_reopens_the_material_cut_and_retries_missing_history`。

新版のfirst_archive生成、交代の署名原本、MetadataReceipt、J口実支出、全額精算と両IBDの初期履歴、提供者別の全期間履行が残る。RFC-0010 §11.1の未割当の識別子・署名範囲を作らず、r1の支払権を維持。

### R03・R04

- `46e663bc03`。未使用時の失効と取消、追加原本、Caseの受付上限を弁別。回帰は `assignment_release_distinguishes_shared_close_from_extra_inputs_and_case_replay`。
- `a90020b02b`。Manifest等を伴う厳格な再適用で変動するCaseの認証を追加計上。回帰は `strict_case_replay_obeys_each_transaction_then_the_shared_block_limit`、`strict_history_replays_packets_and_requests_but_keeps_one_witness_and_one_poster_pair`。
- `34c7a6a262`。Assignmentの仮適用・本適用と追加の再適用、役務再照合、新規登録を区別。同一Open内に限りPosterA署名対の重複検証を支払時と同様に共有。受取鍵、登録原本、期限と拘束の再照合は維持。回帰は `control_replay_reserves_each_live_fold_but_one_poster_package`。

ML-DSA-87は18件で129,942バイト、19件で137,161バイト。131,072バイト超過のResultやCaseとの併用は発効保留。署名条件と上限を緩和しない。

### R05・R17と確認範囲

`d84daf284c`。移設後の発行者を再起動で再発行する前に移設元・先の同期を再試行。回帰は `cold_recovery_retries_both_rename_barriers_before_publishing_the_same_owner`。独立承認と既払原本の供給、全writerの復帰は未完。

前回からRust 29ファイル +819/−192。DB、wire、新規台帳、UTXO種別の追加なし。累積構文確認はLLMarket Rust 914、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。統合先はLLMarket `f66ca4e632`、Studio `44faee8`。既存AGENTS.md差分を保全。[合成入力](t13-recovery-closure-api.md)は共通予約予算不足でプレビューのみ。型検査・ビルド・実動とR19独立監査、R63資源実測、R66性能検証は①。公開操作、実資金操作、配備、pushなし。

<a id="handoff208"></a>
## 第208回　native市場の範囲とFullの予約・支払履歴

LLMarket実装 `d01f8c9f53`、Studio `0a3d95b`。T13新規Genesis。99行は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。行の昇格なし。[①の全46項目と追加の期待値](t13-recovery-closure-drill.md#funds208)。

### EVMを使わない利用経路

M01〜M04・S12・C03・R27は静的に実装確認。新契約は元Claimと登録payout_payloadに従い、成熟・責任解除・内部購入後にwallet_positionへ直接加算する。旧Bondは保全。通常注文はaccepted_for_marketで先頭の本人入力を認証。中間Transfer、Falcon登録、EVM接続、Gas、ブリッジを要求しない。①は `direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart` と実機の自然受賞から売却代金受領・再注文・両IBDまでを別判定する。

kaspadは既定でevmを含む。標準DEVNET_PARAMSはDAA 0からEVM有効で、daemon.rsは有効・発効予定の網で非搭載版の起動を拒否する。D07と既存EVM資産・履歴を維持し、Genesis・発効値を変更していない。

### R01系9件、R03・R04

- `9f158b89e4`。Openは3鍵・署名と役務を照合。Resultでは同じ処理内の不変な原本の検証を共有し、認証開始前に保存4行を照合。現在の役務・支払人は再検査。回帰は `open_install_matches_all_three_original_key_and_signature_slots`、`bind_result_only_shares_the_exact_case_registration_within_one_action`、`bind_result_install_requires_the_exact_authenticated_rows_before_certification`。
- 登録済み入力を後段で再取得する費用を選択親・合流元ごとに計上。Case・Closeの既存計上を重複させない。回帰は `delayed_controls_count_registered_parent_and_merge_inputs_without_rebilling_case_or_close`、`registered_local_trial_rejects_unaffordable_capture_before_the_next_parent`、`control_replay_reserves_each_live_fold_but_one_poster_package`。各1入力で中継を要するML-DSA-87例は自ブロック・後段・厳格再適用の順にOpen 12・13・16、Result 14・15・17。4入力Openと3入力Resultの後段19件は131,072バイト超過で拒否。2入力取消やCaseとの併用を含む発効判定は保留。
- `d01f8c9f53`。Full前に復元と同じ照合で元予約、現出力、Aの宛先、CのCase・用途、Jの本人拘束、部分支出後のR2と返金窓を検査する。Jの20から2支出後に残18でも予約差替えは拒否。高さ480＋窓20なら有効上限500は可、499は保留。回帰は `full_join_preflight_reopens_the_personal_reservation_after_a_partial_spend`、`full_custody_must_cover_the_original_refund_window_before_the_rollback_tail`、`full_preflight_requires_the_selected_join_coin_and_literal_registered_unlock`。

事前検査は支払権を発生させない。RFC-0010 §11.1の未割当識別子や署名範囲を補わず、旧契約を維持。新版first_archive・交代署名原本、MetadataReceipt、J口実支出、全額精算の両IBD用初期履歴生成は未完。

### R06系5件とR05・R17

- `6897429e45`。保管解除後にPublishがないGC2 Claimも64行単位で走査。選択された未達・拘束・元契約を確認して実UTXOとcoinbaseをOriginal生成前まで検査。G14単独では公開扱いにしない。保持下限以前は未照合。提供者別の全期間の履行原本と本人認証が残る。回帰は `released_unpublished_walk_pages_past_dockets_and_retries_the_same_selected_miss`、`post_custody_boundary_keeps_the_first_receipt_and_decisions_above_the_anchor`。
- `5763632421`。GC2起動・同期切替で選択点と保存行を固定後、資源不足で支払履歴の読取が中断したら部分結果を破棄。原期限内に原本・選択世代・取込セッション・保存行の一致を再確認する。原本欠落、選択変更、新規停止では自動再試行しない。回帰は `selected_payment_review_preserves_header_waits_and_rejects_a_different_cut_on_resume`。独立承認・既払原本の供給と全writer復帰の実証が残る。

### 統合先の追加条件と確認範囲

統合先の `34354ca3b4` でRFC-0006・0014・0020に加わった初代4席の直接起動は未発効。従来99行外の追加条件としてS01・S06〜S11に関連付ける。開始権の一回消費、登録・予約の一括選択、再編と両IBD、同一任期の独立ラウンドで次Jobを受ける通常経路は確認未了。①の証跡検査追加だけで実装確認にしない。

前回からRust 22ファイル +844/−218、新規回帰9件。DB、wire、資産台帳、UTXO種別の追加なし。累積構文確認はLLMarket Rust 915、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。仮マージ先はLLMarket `6172117cb8`、Studio `44faee8`。既存AGENTS.md差分を保全。[合成入力8件](t13-recovery-closure-api.md)は共通予算の予約不足でプレビューのみ。型検査・ビルド・実動、R19独立監査、R63資源実測、R66性能検証は①。公開操作・実資金操作・配備・pushなし。

<a id="handoff209"></a>
## 第209回　原資ごとの支出と保管、公開順、復旧の再確認

LLMarket実装 `5054b3755a`、Studio `0a3d95b`。T13新規Genesis。99行は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。[①の全46項目と今回の再検査](t13-recovery-closure-drill.md#funds209)。

### R01系9件

- `48ed67f786`。check_restored_custody_v1からcheck_restored_utxos_v2へ。従来は中間支出の合計を照合していた。保持された拘束済みR2の各端点を既存の認可と保管の組から引き、原資別に同一入力の一回消費行を合算する。前後の額が判明する区間は元額、支払と継続額の保存、支払DAA、終端と現UTXOを確認。競合と他の拘束との重複を拒否。未拘束候補は含めない。回収済みで対応するR2が残らない部分は従来の合計照合と別途の原本・journal再生に依存し、現在残高だけで履行を認めない。回帰は `retained_rotations_cannot_offset_another_sources_missing_debit`、拡張は `duplicate_join_payload_gc_reopens_the_terminal_refund_and_every_predecessor`。
- `eac58f8099`。Jの部分支出後、Full事前検査と資本解放でoriginal_join_relayを共有。初回の登録組と本人予約を選択親から再取得し、現在R2と各巻戻し余裕控除後の短い期限を適用。初回の欠落・予約差替えは再照合まで保留。署名確認は既存の精算条件を維持。拡張は `full_join_preflight_reopens_the_personal_reservation_after_a_partial_spend`。
- `5054b3755a`。原資とR2の一時領域を拡張前に既存のメモリ予算へ予約。再確保中は旧領域の予約を維持。失敗時はWouldBlockで照合結果を捨てる。回帰は `restore_scratch_failure_keeps_the_existing_owner_and_allows_retry`。

RFC-0010 §11.1で未割当の署名範囲や番号は作らず、旧r1の新規Full拒否を維持。新版の交代原本・固定目録、MetadataReceipt、first_archive生成、J実支払から全額精算と両IBDまでの通常経路が残る。

### R06系5件

`d5a40ebe78`。通常のMaterialOpenedと同じ告知期限を保管中・解除後に照合。G14告知期限後の要求と経済公開の時計が等しい場合、未回答でも証明された受理順を使用する。Court搬送がない要求は主支出から選択Blueを照合。原本欠落時は再取得待ち。回帰は `unanswered_request_at_c1_cannot_borrow_a_later_publications_notice_window`、`released_request_without_a_carrier_must_follow_the_publication_that_reopened_notice`。旧期限内の要求に旧裁定限後の応答があり、同時刻の後発公開との順序が通常writerの保持情報で決まらない場合と、提供者ごとの全期間履行の原本が残る。失権を推定しない。

### R05・R17

`d44300a2cc`。旧writerの移設・同期後、次の改名前に旧ディレクトリ実体、既払原本、世代資料、停止記録と保全喪失、選択状態と原期限を再確認。差異があれば後継をstagedに残す。回帰は `changed_payment_or_stop_after_archival_leaves_the_corrected_owner_staged`。独立承認表、既払原本、発効値と全writerの実証が必要。

### 統合

前回からRust 11ファイル +605/−68、新規回帰5件。資産台帳・wire・DB形式の追加なし。LLMarket Rust 915、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30の累積構文確認と差分検査済み。仮マージ先はLLMarket `6172117cb8`、Studio `44faee8`。既存AGENTS.md差分を保全。[合成入力8件](t13-recovery-closure-api.md)は共通予約予算不足でプレビューのみ。初代TB1直接起動・同一任期の後続Jobは従前の追加未確認条件。型検査、ビルド、実動、R19独立監査、R63資源実測、R66性能検証は①。公開操作・実資金操作・配備・pushなし。

<a id="handoff210"></a>
## 第210回　EVMを使わない市場と返金根拠の復元

LLMarket実装 `f88e11526c`、Studio `0a3d95b`。T13新規Genesis。99行は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。昇格なし。[①の全46項目と追加条件](t13-recovery-closure-drill.md#funds210)。

### native市場の範囲

M01〜M04・S12・C03・R27の7行は静的に実装確認。moe3_orderのaccepted_for_marketはauthenticated_first_payer_keyで先頭入力を認証。新契約はposition_fillのresolve_at_fillで受付版と元Claim等を照合し、成熟・責任解除・内部購入成立後に登録済みpayout_payloadのwallet_positionへ直接付与する。旧Bond残高は移さない。中間Transfer、追加口座、Falcon登録、EVM署名・Gas、ブリッジは不要。①は `direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart`、`two_sales_of_one_owner_share_one_rounded_payment_after_the_bid_refund` と自然受賞から売却代金再利用までの実動を別判定。

consensus/core/src/config/params/t13.rsのcheck_baseはEVM発効を継承しない条件を検査。APPROVEDはNone。kaspadの既定機能はevmを含み、標準DEVNET_PARAMSはDAA 0発効。daemon.rsは非搭載版で発効済み・発効予定の網への起動を拒否する。非搭載版による全行程は未実証。既存のEVM資産・履歴とD07の認可は維持。

### R01系9件

- `c39496a707`。J役務料の原役務と受取先の検査を復元にも共用。金額と一回消費が同じでも作業者や履行位置が異なる履歴を拒否。拡張は `personal_service_replays_one_atomic_debit_with_the_selected_r2_and_literal_worker_output` と `personal_service_rejects_a_payer_output_even_with_the_matching_transaction_id_and_r2`。
- `f88e11526c`。従来のSettlement用の一時的な書込み照合をCancelとExpireにも使用。Assignment更新、frame、headの連続した3件を保存前に確認。原本読込は支払と同じ区間検査を使い、事前状態と実差分、選択中の記録、未使用、返金後の原資を再照合。取消・失効では支出計画を消費しない。回帰は `unused_close_binds_both_assignment_images_without_a_spend_plan`、拡張は `expired_poster_refund_replays_both_legs_and_the_same_selected_cursor`。
- 新版の署名付き交代原本、固定目録・専用予約、MetadataReceiptとfirst_archive生成、Jの実支払から終端精算と両IBDまでの接続は未完。旧r1に新しい権限を与えない。

### R06系5件とR05・R17

- `16e5969955`。GC2で同時刻の後発公開と先行要求の順序を、選択された受理位置・同一要求の他座標の応答・公開までの搬送実績から認定。通常受付と復元で元の回答期限を適用。順序不明時は従来上限を維持し不履行を推定しない。回帰は `only_selected_contributors_through_publication_order_tied_material_blocks` と `a_tied_paid_batch_keeps_the_original_answer_cut_when_one_coordinate_replied_at_publish`。提供者ごとの全期間保管、失権と払出しが残る。
- `4b09598f23`。GC2停止中に起動と再審査で既払原本、旧起点からの履歴、外部債務、独立再計算器の有無を照合。不足理由を保持し再取得後に再審査。回帰は `stopped_payment_preflight_requires_both_legs_and_the_independent_reader_before_native_replay`。独立承認と発効値、実際の照合と全writer復帰は未確認。

### 統合

前回からRust 13ファイル +558/−115、新規回帰4件。新規台帳・DB形式・wire変更なし。累積構文確認はLLMarket Rust 915、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。差分検査と統合枝への仮マージは成功。LLMarket `6172117cb8`、Studio `44faee8`。既存AGENTS.md差分を保全。[合成入力8件](t13-recovery-closure-api.md)は共通予約予算不足でプレビューのみ。TB1初代直接起動・同一任期の次Jobは別途未確認。①が型検査・ビルド・回帰実行と実動、R19独立監査、R63資源実測、R66性能を判定する。公開操作・実資金操作・配備・pushなし。

<a id="handoff211"></a>
## 第211回　EVM不要の市場、精算と初代Jobの復元

99行は静的な実装確認80、要修正16、検証のみ1、外部待ち2。①の[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds211)は未実行。

### EVMを使わない経路

M01〜M04・S12・C03・R27は実装確認を維持。moe3_orderのaccepted_for_marketはauthenticated_first_payer_keyと入金を検査。対象契約ではresolve_at_fillで元のJobと受付時の契約、受取先を確認し、成熟・責任解除・内部購入後に登録先のwallet_positionへ直接加算する。旧Bond残高は維持。通常の市場利用に中間Transfer、追加口座、Falcon登録、EVM署名、Gas、ブリッジは不要。第210回の市場回帰と実機での自然受賞から売却代金再利用までの一巡は別判定。

T13のcheck_baseはEVM未発効を要求し、APPROVEDはNone。標準DevnetではDAA 0からEVM有効。kaspadは既定でevmを含み、非搭載版は発効済み・発効予定の網での起動を拒否。EVM非搭載での全行程は未実証。既存資産・D07・発効設定は維持。

### 今回の変更と残件

- R01系9件、R03・R04の認可量。`cb3414c4a9` は既存のA・C口と同じ署名照合をJの各支出直前に適用。中間R2回収後も最大2回分を逆順にたどり、それぞれ両署名を確認。重複検査を分離し、1回の走査で2件または4件分を追加計上。回帰は `personal_case_replay_reopens_both_signed_images_at_the_original_rotation_budget`、`personal_replay_prices_each_bound_pair_once_per_case_pass_even_after_retirement`。上限一致と1不足、差替え、欠落を比較。RFC-0010 §11の新版交代用署名とwireの割当は未確定。旧r1を拡張せず、三者の署名付き目録・前任と順序・終端予約、MetadataReceipt・first_archive生成、J実支払から全額精算と両IBDは未完。
- R06系5件。`3feff006bd` は旧Claimも含めて要求・応答と両参照費の実入力を登録時と復元時に契約原資と突合。逆順と同一更新は供給費確定時に拒否。別出力と撤回後の解放を維持。回帰は `exec_sources_exclude_paid_material_inputs_even_without_a_docket_and_reopen_on_detach`、`a_paid_material_turn_cannot_consume_another_reservations_source`。提供者別の全期間履行と失権、保管料解放は未完。
- R05・R17。`b5fc09eac6` は単独の既払署名でも、同じブロックの承認済み起点・書出時点とPALW内部状態を照合。過去の書出枝の再選択は不要。回帰は `a_single_receipt_must_match_the_reviewed_anchor_or_export_even_across_archives`、`a_shared_approved_block_keeps_one_inner_root_without_requiring_its_export_to_remain_selected`。独立承認・既払原本と原因別解除条件は未提供。全writerの復帰は未実証。
- S11。`59458b77f1` は統合枝 `6172117cb8` の初代復旧受付・資金検査・fixtureを7ファイル再利用。`g1_pair_admission_protects_the_first_joint_preparation_to_one_byte`、`initial_service_uses_signed_duty_bounds_without_a_release_daa` も同枝由来。`bcebd8b2e6` で既受理の初代Jobの復元と観測に元世代の復旧原本・4席の鍵開示位置・役務期限・容量を使用。回帰 `retained_initial_job_keeps_its_recovery_keys_and_service_window_after_handover` は世代参照を切替え、欠落・差替え・同じBlueの別枝を確認するfixture。実機の交代、初代直接起動、同一任期の後続Jobは別判定。

### 統合

`c7c2606aa7` からRust 23ファイル +889/−88。統合枝に対する仮マージ前後の実増減は17ファイル +634/−64。新規回帰9件のうち2件は統合枝から再利用。DB・wire・新規台帳の変更なし。累積構文確認はLLMarket Rust 921、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。supply.rsとsupply/spent.rsの既存整形差、AGENTS.mdの既存変更を保全。LLMarket `6172117cb8`、Studio `44faee8` への仮マージは競合なし。Studio専用枝は `0a3d95b` のまま。[合成入力8件](t13-recovery-closure-api.md)は予約予算不足でプレビューのみ。①に型検査・ビルド・対象回帰・実動、R19独立監査、R63資源実測、R66性能を引き継ぐ。公開操作・実資金操作・配備・pushなし。

<a id="handoff212"></a>
## 第212回　交代前の試行と継続提出、応答枠の既払照合、復旧時の未払予約

99行は静的な実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。要修正3群を更新。①の[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds212)の実動結果は未判定。

### R01系9件、主にR20・R22〜R25

`5fadb2c768`。positive_assignment_caseのfind_prover_stepは同じ鍵を使う別Bondの役務を、署名照合後に試行の原本で区別する。新規試行は現職、継続提出は認証して保持した開始時点・登録原本と同じ役務だけを選ぶ。役務上限・署名・本人確認は維持。check_replay_tailではWitness挿入直前のAssignment、Use、役務、Caseの試行順を両方向で確認。検査中の別試行を拒否する。validate_positive_aux_restore_v2では実受理順にProver・Use・Witnessを突合し、担当別上限、通算連番、期限、記録・生成物の位置、最後の成功試行を復元する。Assignmentのない単独Caseでは従来の試行照合を維持。復元用の一時索引は該当行で未使用のnonce索引予算内に制限。差分の照合は対象Assignmentの役務範囲に限定。計算結果・実提出bytes・より短いCourt期限は引き続き元journalで検証する。

- `same_key_handover_resolves_only_the_opening_role_for_frames_and_incumbent_for_new_work`
- `restored_attempts_keep_the_original_admission_across_a_same_key_handover`
- `assigned_attempts_restore_the_personal_cap_and_exclusive_service_deadline`
- `replay_uses_the_witness_predecessor_on_both_sides_of_a_role_change`

回帰は署名付き行と前後の状態を使う。実際の新規op13受付を証明しない。RFC-0010 §11.1の未割当wireとdomainを追加しない。旧r1に三者署名付き目録・直前の役務と交代順への同意・終了専用枠がないため、旧版の空き領域でMetadataReceipt・first_archiveを生成しない。前記新版の原本生成、Jの実支出、終端での一口全額精算と両IBDまでの接続は未完。

### R06系5件

`407b2cb259`。gc2_court_response_inputs_v3とselected_v3の通常更新、supplyの両方向再生で、追加の応答枠・実支払入力・取引IDを旧世代も含めて照合。現在の処理自身だけを除外する。同じ時刻の別ブロックを除外しない。新規支出・割当を含む更新でDutyの追加走査があり、原本受付時にも照合する。回帰は `response_edge_excludes_only_its_own_receipts_and_matches_restore_after_detach`、`original_grant_rejects_retired_material_debits_but_accepts_unspent_change`。提供者別の全期間保管と失権の原本、外部原資と回収lot・既払を結ぶ原本は未完。未取得のまま失権を認定しない。

### R05・R17

`b579ba1e7f`。独立した復旧審査と再起動・選択枝更新後のwriter判定では、全世代で保護した修正前・修正後・書出時点の支払原本を先に収集。既払署名が参照したブロックが既知なら、元の未払い予約・時間順・原本間の一致を要求する。回帰は `recovered_payout_requires_the_exact_unpaid_lock_at_every_known_signed_prefix`、`protected_payout_lookup_uses_native_request_key_order_and_never_a_neighbouring_lock`、`shared_recovery_points_cannot_disagree_on_pending_payouts_or_their_clock`。中間位置は正規の履歴再生が必要。独立承認と原本・再計算器、原因別解除条件、全writer復帰が残る。

### 検査・統合

`d6e5ab1125` からRust 14ファイル +914/−95、回帰9件追加。既存journal、登録原本、既払照合、実予約を再利用。新規台帳、署名形式、DB・wireの変更なし。累積構文確認はLLMarket Rust 923、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。差分検査とLLMarket `6172117cb8`、Studio `44faee8` への仮マージは競合なし。Studio専用枝は `0a3d95b` のまま。AGENTS.mdの既存変更を保全。[合成入力8件](t13-recovery-closure-api.md)は共通予約予算不足でプレビューのみ。①が型検査、ビルド、回帰・実動、R19独立監査、R63資源実測、R66性能を別判定。EVM不要の市場一巡、初代直接起動と同一任期の後続Jobは未実証。公開操作、実資金操作、配備、pushなし。

<a id="handoff213"></a>
## 第213回　EVMなしの適用範囲と精算の復元

実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。①の[全46行とTB1追加6群](t13-recovery-closure-drill.md#funds213)は未実行。

### 市場とチェーンの区別

M01〜04・S12・C03・R27の7行は静的確認。moe3_orderのaccepted_for_marketは先頭入力のML-DSA-87と入金を確認。新契約のposition_fillのresolve_at_fillは元Jobの受付契約と受取先を照合し、成熟・必要な責任解除・内部購入後にwallet_positionへ直接付与。旧Bond残高を維持。中間Transfer、追加鍵、Falcon登録、EVM接続、Gas、ブリッジは通常売買に不要。既存回帰 `direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas` と `wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart` を継続。

kaspad/Cargo.tomlは既定でevmを含む。config/params.rsの標準DevnetはDAA 0発効で、kaspad/src/daemon.rsは発効済み・予定ありの網で非搭載版の起動を拒否する。config/params/t13.rsは基底でEVM未発効を要求する。組立後にはpq_fence/mainnet.rsの初回設定も適用するため、基底だけで最終状態を判定しない。T13公開Genesisと初回Falcon設定は未承認。隔離向けNativePqV1には発効下限があり、EVMの無期限停止値を設定しただけでは有効な有限期限にならない。既存の発効条件、D07の独立認可は維持。非搭載版での全工程、自然受賞から売却代金再利用と両IBDは未実証。

### 実装と未解決条件

- R01系9件。 `67cf8bbd5f` で担当交代時の継続を保ち、次回開始に限り旧Coverageが開始間の別取引で不成功だったことを復元。 `da7e884819` で未応答・重複分の最新資料要求も応答・支払と突合する。回帰 `assigned_retries_require_a_failed_attempt_between_distinct_start_carriers`、`pending_union_keeps_its_own_request_position_without_receipts`。新版交代の署名・wire、役務別の受取原本、J実支出と全額精算は未完。Cの部分支出用検査は役務受領書を要求し、元本返還だけの終端更新も拒否する。終端専用の配分と全差分の照合が必要。旧版で受取人を推定しない。
- R06系5件。 `e2f9c39f21` でGC2の案件保管後も選択と再編で元留保、後日の削除、立証者報奨と失効を実回収原本に突合。回帰 `deferred_finder_requires_the_original_sweep_and_winning_bond_on_undo_and_redo`、`priority_award_and_no_winner_burn_cannot_replace_each_others_receipts`。提供者別の全期間履行・失権、外部原資と回収lotの認証は未完。
- R05・R17。 `8adf76cce2` で修正前の予約を読んだ検証済み状態からPALW内部ルートを取得。選択点変更時に破棄し、原本欠落はexternalPaymentsAtStoppedOriginで停止。回帰 `signed_predecessor_payouts_require_the_inner_root_from_the_replayed_reservations`、`prior_payment_roots_are_returned_only_after_the_final_publication_check`、`published_payout_origins_cannot_be_replaced_or_inherited_by_another_processor`。独立承認・既払原本・検査器・原因別解除と全writer復帰が残る。

### 検査と分担

`a511bed7a7` からRust 15ファイル +550/−67、新規回帰7件。DB・wire・署名形式や台帳の追加なし。累積構文確認はLLMarket Rust 924、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。差分検査と統合先LLMarket `6172117cb8`、Studio `44faee8` への仮マージは競合なし。Studioは `0a3d95b` のまま。AGENTS.mdの既存変更を保全。[合成入力8件](t13-recovery-closure-api.md)は予算不足でプレビューのみ。型検査、ビルド、回帰実行、実動、R19独立監査、R63資源実測、R66性能は①が担当。公開操作・送金・配備・pushなし。

<a id="handoff214"></a>
## 第214回　C口の返金と履歴件数、立証者の実支払、復旧区間の署名対象

実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。要修正3群の判定を維持。[①の全46行・TB1追加6群](t13-recovery-closure-drill.md#funds214)は未実行。

### R01系9件

`900abca7d6`。A・C・JのUTXO復元に使う原資と現出力の照合を切り出し、C口の資料参照、Projection::begin、部分支払の前後、両IBDで使用する。原資と最後の実支払、Caseの履歴末尾、責任が食い違えば支払を拒否。既払いを原資へ戻さず、応答費以外の先行引出しも拒否する。終了専用のChangesでは、役務支払がゼロでも元の費目ごとに本人・原資・既返金額から一回消費IDと返金額を再照合する。後続のCase・JournalHeadの一時書換えも許さない。

新規回帰 `full_case_refund_only_requires_an_intact_selected_journal_and_all_original_legs`、拡張 `live_source_read_and_payment_require_the_same_creation_point_after_rotation`、`case_payment_reopens_the_same_pre_event_head_on_attach_and_detach`、`full_case_reopens_equal_price_units_in_accepted_order_and_restores_both_receipts`。 `ecd9d46f08` の復元検査は実在する要求・応答・部分支払の取引数と試行開始数から必要なCase履歴件数の下限を算出。回帰 `assigned_case_journal_covers_bind_source_carriers_and_all_witness_openings`。

RFC-0010 §11.1では新規Openのwireとdomainが未割当。旧r1の部分支払はCase・JournalHeadを更新し、Fullは別の終了記録を要する。r1の単独差分から終端返金を許可しない。今回の専用回帰は返金の書込み、撤回・再適用を対象とし、承認原本を代替しない。三者の署名付き目録、交代順、終了予約、受取原本の生成、J実支出、版付き受付からブロック全体の再生・両IBDへの接続が残る。

### R06系5件

`bb1442c7d9`。GC2のpayment::observeで実支払と元Claimの資料拘束・未交付残分・解放と再利用期限を照合。復元では同じブロックの受領確定が実coinbaseより先行した場合も拒否する。回帰 `reporter_material_retains_the_original_claim_remaining_debt_and_physical_release`、拡張 `expired_finder_income_requires_the_budget_tick_and_a_later_selected_coinbase` と `rooted_finder_payment_keeps_its_claim_and_material_hold_through_actual_drain_and_expiry`。保管者別の全期間履行、失権、外部原資から回収lotへの認証は未完。

### R05・R17

`68958ffdb7`。独立審査と再起動後のwriter判定では承認済みの保護履歴に含まれる署名対象をまとめ、中間点の選択状態から同じ未払予約を再照合する。保護区間より古い原本や選択を外れた予約を一律に要求しない。回帰 `intermediate_signed_point_reopens_one_exact_pending_lock_per_payment_across_generations` と `only_retained_intermediate_signatures_need_an_additional_reader_and_missing_history_holds`。独立承認、既払原本・再計算器、発効表、原因別解除と全writer復帰は未完。

### 検査と統合

`9b20693f1a` からRust 23ファイル +693/−132、新規回帰5件。新しい残高台帳、UTXO種別、署名形式、DB・wire変更なし。累積構文確認はLLMarket Rust 925、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。LLMarket `6172117cb8`、Studio `44faee8` への仮マージは競合なし。Studio専用枝は `0a3d95b`。AGENTS.mdの既存変更を保全。[合成入力8件](t13-recovery-closure-api.md)は予算不足でプレビューのみ。①は型検査・ビルド・対象回帰・実動、R19独立監査、R63資源実測、R66性能を別判定。EVM非搭載での全工程は未実証。公開操作・実資金操作・配備・pushなし。

<a id="handoff215"></a>
## 第215回　EVMなしでの完結範囲と未確定費用の照合

99行は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。[全46行とTB1追加6群](t13-recovery-closure-drill.md#funds215)の実行は①。受理、実支払、独立承認、公開発効を別に判定する。

### チェーンと市場

M01〜04・S12・C03・R27は静的確認。moe3_orderのaccepted_for_marketが先頭入力のML-DSA-87と入金を照合。新契約のresolve_at_fillが登録済みpayout_payloadを使い、成熟・必要な責任解除・内部購入後にwallet_positionへ直接加算する。通常売買にEVM口座、ブリッジ、Gas、Falcon登録、中間Transferは不要。旧Bond残高と既存Account・EVM認可を維持。回帰 `direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart`。

`8e76ebb6bf` でkaspadの非搭載版に起動条件の回帰 `native_only_build_requires_an_unscheduled_evm_lane_in_resolved_parameters` を追加。①はevm機能なしの対象で実施する。未予定の場合のみこの検査を通過、発効予定または有効な場合は起動を拒否。既定のkaspadはevm搭載、標準DevnetはDAA 0発効。T13基底は未発効を要求し、最終設定は初回発効表にも依存。Genesis、初回Falcon設定は未承認。自然受賞から再利用・両IBDまでの実証、非搭載での全工程とも未確認。起動検査だけで実証扱いしない。

### R01系9件

`0b0330e262`。op12は各受領に一出力、その後に継続出力を作る。既存の履歴照合はcheck_archived_case_debit_v2からintervalとretained_relayを使用。SDKのaccountingでも、元の預託位置を除き、前回・対象・現在の異なる取引が必要とする最小件数と既払件数を照合。元原資を直接消費した対象取引が現在の継続出力を作った場合は完全一致を要求。回帰 `distinct_payment_outputs_and_continuations_fit_the_selected_paid_unit_count`。

元の料金表を同じ計算で受付、記録、関係検査に分ける。CLIのpalw positive-source-paymentに明示的な --service-costs を追加。Studio `867deae` は指定時のみ要求し、成功時に件数・合計と照合、欠落時の自動降格なし。旧出力を保全。3費目は受取人未割当の内訳で実支出に加算しない。回帰 `repricing_distinguishes_earned_pending_and_paid_units_across_a_payment_reorg` と `source_holds_do_not_emit_payment_amounts_or_take_signing_parameters`、Studioのpositive_source、positive-source.test.ts、ledger-browser.tsx。RFC-0010 §11の新版原本、交代と終了予約、J実支払・全額精算と両IBDは未完。旧署名の権限を拡張しない。

### R06系5件とR05・R17

`4a2014195b` でGC2支払の逆再生時に最初の預託まで保管署名と各資料の原取引を照合。回帰 `open_storage_rewind_preserves_both_signed_statements_even_for_a_zero_share` と `continuation_reopens_the_same_provider_terms_before_rewinding_the_delivery_credit`。同額の原本差替えも拒否。全期間の保管履行と失権の原本、個別解放は未完。

`531375e10e` で再起動時に開いた既払記録と署名対象の内部ルート・DAAをwriterへ渡す。選択継続中の消失や差替えを拒否。撤回時は現行枝で再判定、選択不明は保留。回帰 `a_reopened_pending_payout_cannot_disappear_or_change_while_its_acceptance_remains_selected`、`reopened_receipts_sharing_a_block_repeat_the_ancestry_read_only_on_a_new_cut`、`a_different_payout_cannot_reinterpret_the_reopened_intermediate_root_or_clock`。再開後の新規支払は通常の選択履歴検査を使用。独立承認、既払原本、検査器、発効表、原因別解除と全writer復帰は未完。

### ①への引継ぎ

`f76f02f786` からRust 13ファイル +465/−71、新規回帰6件。Studioは6ファイル +179/−9。新規残高台帳、DB、署名形式、取引・RPC wire変更なし。累積構文検査はLLMarket Rust 925、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。統合先はLLMarket `6172117cb8`、Studio `44faee8`。AGENTS.mdは既存変更を保全。[合成入力8件](t13-recovery-closure-api.md)は共通予算不足でプレビューのみ。型検査、ビルド、回帰実行、実動検証、R19独立監査、R63資源実測、R66性能は①。公開操作・実資金操作・配備・pushなし。

<a id="handoff216"></a>
## 第216回　J口の一括保存と役務料、旧報奨と再開後の支払

[99行](t13-implementation-finish92.md)は静的な実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。今回の変更で親課題を完了扱いにはしていない。市場のEVM非依存とノードのEVM非搭載は[第215回](#handoff215)の条件を維持。既定Devnetでの結果を非搭載の実証に流用しない。

### R01系9件

`768821a6bb`。JoinProverを既存の資金操作検査に含め、署名した取引の出力とJ口の鍵・金額・scriptを照合。Handover::finishでAssignment・退任・後任・原資の連続した更新、初回Rの有無、frame・headを正逆両方向で確認する。別の支出権を作らない。回帰 `join_batch_binds_the_signed_carrier_retirement_and_personal_lock_without_a_debit` は6行と7行、出力相違、欠落と割込みを区別する。

`fed2eb0dba`。service_lockを現拘束、支払再生と終端の既払照合で共用。受付・保管の既得額、既払、元本と余剰の継続拘束を照合する。復元時は原取引と結び付いたR2の同じ一口に限り、受付料の再請求と複数提示分の保管料を拒否する。回帰 `a_live_join_cannot_pay_two_presentations_or_reopen_admission_on_a_new_cursor`、拡張 `second_join_payment_uses_only_the_remaining_earned_service_and_keeps_the_original_lease` と `personal_relay_restore_links_the_signed_join_and_exact_partial_successor`。旧契約の署名範囲は不変。新版の旧席・交代順・累積資料を拘束する署名原本、交代・終了予約、役務原本の生成、J口実支払から全額精算と両IBDの照合が残る。

### R06系5件とR05・R17

`d8a0823966`。立証者の旧報奨で元の拘束と受取予約、同一の現物支払キュー、paid_daaを再照合。原資のない確定を拒否し、証票失効時は未確認。選択・撤回・再適用後のgc2_court_recoveries_v3も確認する。回帰 `old_award_requires_fresh_cash_and_only_its_quarantined_queue_can_confirm_a_drain` と `old_pending_winner_uses_the_original_bond_hold_and_single_native_queue`。保管の全期間履行・失権の原本が不足する間は対価を留保。

`6751900662`。独立承認時の未払予約が再開後に支払われた場合も直前の確定世代とPALW状態を再読。選択中の受理に対する既払消失・変更でwriterを停止。破棄候補は履歴を変えず、受理ブロック離脱時は現行枝で再判定。回帰 `writer_continuity_uses_only_the_immediate_committed_confirmation`、`payment_made_after_restart_survives_while_its_actual_accepting_block_is_selected`、`an_abandoned_writer_candidate_never_publishes_or_revokes_a_post_restart_receipt`。再開後の新規予約は既存の受付・履歴検査を使用。独立承認原本、検査器、発効表、原因別解除と全writer復帰は未完。

### ①への引継ぎ

`ea5bcf5ed5` からRust 16ファイル +770/−53、新規回帰7件。新規残高台帳・DB・署名形式・wire変更なし。累積構文検査はLLMarket Rust 927、Python 44、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。統合先LLMarket `6172117cb8`、Studio `44faee8`。Studio作業枝は `867deae` のまま。AGENTS.mdの既存変更を保全。[合成入力8件](t13-recovery-closure-api.md)は共通予算不足でプレビューのみ。①は型検査・ビルド・対象回帰・[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds216)、R19独立監査、R63資源実測、R66性能を担当。公開操作・資金操作・配備・pushなし。

<a id="handoff217"></a>
## 第217回　役務料、失敗時の原本、復旧時の受理位置とTB1初代履歴

[99行](t13-implementation-finish92.md)は静的な実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。TB1の追加条件は元の99行に加算しない。[①への手順](t13-recovery-closure-drill.md#funds217)は全46行とTB1追加6群に適用。

### R01系9件

`e9baf5ffde`。元の料金表でAと追加Jを計量する。単価の複製と個別の票比較を削除。measured_feesを使い登録時点で受付額と将来の保管分の必要額を算出し、票自体のdigestや自己申告額に依存せず同じ固定幅DATAを生成する。check_selectedでは実受理の原本と全項目を比較する。未確認の保管は未決のまま。回帰 `admission_is_priced_before_any_confirmation_and_cannot_spend_the_retention_budget` と拡張 `retention_reopens_exact_typed_receipt_and_pays_only_unsettled_units`。登録時と終端の上限、未取得、実測欠落、金額と支払行の同時差替えを区別。

`5fdf0b0400`。Jの次の分割支出時に、check_replayed_join_service_v2から元の支払位置を開き、同じ受取人への別口の支出を飛び越えて数値ordinalの二分探索で一つ前の当該口の支払を特定。実際の原資、R2の前任、役務区分、金額と一回消費を正逆の差分とarchiveで照合。拡張 `personal_service_replays_one_atomic_debit_with_the_selected_r2_and_literal_worker_output`。履歴欠落や既払額の差替えを拒否。

新規受付時に必須検査の実workを渡すwriter、署名済み追加目録・前任・交代順、専用搬送と原本取得、閉鎖予約、実支払から全額精算・両IBDの接続が残る。旧Openのmax_replay_workは予約上限。新版の必須実績に流用しない。旧版の未割当operationは拒否を維持。

### R06系5件とR05・R17

`d546608825`。CourtPaymentAuditV3が失敗確定・初回ロック時点のPublish、First、Nextの署名済み履歴を保持し、check_cut_childで当時の子状態と照合。回帰 `a_publish_only_cut_preserves_provider_approvals_before_a_later_first_at_the_same_clock`。後続の同時刻のFirstは当時の入金に含めない。保管の全期間履行・失権を示す認証原本が不足する間は対価を留保する。

`1d440eb561`。既払原本から支払確定の実ブロックとDAA、当時の実支払行を再取得。履歴を取得できなければexternalPaymentsAtAcceptancePointで保留。回帰 `recovered_acceptance_requires_the_exact_paid_row_and_daa_at_a_reviewed_endpoint`、`one_intermediate_opening_checks_a_settlement_and_another_requests_signed_prefix`。独立承認、既払原本、再計算器、発効表と全writerの復帰は未確認。未採択の解除条件は追加しない。

### TB1直接起動と統合

`7d233694de` で統合枝 `348a9547dc` を取り込んだ。cycle.rsとpublication/initial.rsの競合は旧初代復旧に対応する統合版の準備下限・直接起動検査を採用して解消。`65b951554a` で専用枝の旧Job照合を直接起動にも接続。初代の開始取引・元のROLE・4席の順序と鍵・当初の期限・networkを受付時点で確認する。交代後に旧任期の新規Jobを認めない。拡張 `four_registrations_then_one_direct_start_round_trips_every_delta`、互換 `retained_initial_job_keeps_its_recovery_keys_and_service_window_after_handover`。自然当選、同任期の連続Final、実際の委員会交代は別途実証が必要。

統合枝由来を除くRust変更は19ファイル +697/−206、新規回帰4件。追加台帳、DB・wire・署名形式の変更なし。統合後の累積構文検査はLLMarket Rust 1,016、Python 116、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。Studioは `867deae`、統合先 `44faee8`。AGENTS.mdの未コミット内容を保全。[合成入力8件](t13-recovery-closure-api.md)は共通予算の予約額に満たずプレビューのみ。型検査、ビルド、回帰実行、実動とR19独立監査、R63資源実測、R66性能は①。公開発効・資金操作・配備・pushなし。

<a id="handoff218"></a>
## 第218回　EVM未発効時の同期・Native Account復元

[全46項目とTB1追加6群の①向け手順](t13-recovery-closure-drill.md#funds218)。99行は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。M01〜04・S12・C03・R27は静的確認。非搭載版での通し運転と復元一致は未実証。

- `a0e74bed35` でIBDのsync_pruning_point_evm_stateと完了印、直接importで対象と発効点を同じ条件で照合。発効前の対象一致・両欄空の場合だけ要求とheadsロックを省く。発効以降は未取得をPruningSidecarUnavailableとし、サイズ、root、headの検査と完了までのロックを維持。`native_pruning_skips_only_the_matching_inactive_empty_evm_header`、`rfc12_import_retry_after_a_processor_restart_is_idempotent`。
- `7f248657a6` でcheck_restored_market_v1はT13-MARKET-1の選択契約があればFalcon非設定時もselected_holdings_v1で旧資産の裏付け、未成熟報酬の移動・burn、払出し重複を再検査。旧受付の扱いは維持。`native_restore_reopens_unmoved_rewards_even_when_the_book_balances`、`reporter_award_survives_queue_transition_on_exactly_one_side`。
- 既存accepted_for_marketの先頭入力ML-DSA-87、resolve_at_fillの登録受取先とwallet_positionを再利用。通常売買にEVM、Gas、ブリッジ、Falcon登録は不要。`direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart`、`native_last_round_partial_fifo_restart_and_boundary_reorg`、`two_sales_of_one_owner_share_one_rounded_payment_after_the_bid_refund`。
- kaspad既定はevmを含む。標準DevnetはDAA 0発効。非搭載版は解決後の発効予定なしを要求する。`native_only_build_requires_an_unscheduled_evm_lane_in_resolved_parameters`。T13の新規Genesisと初回Falcon設定は未承認。隔離のNativePqV1には発効下限があるため、EVM発効値だけを変更して代用しない。D07・旧資産・署名規則を維持。

### 原資・履歴

- R01系9行 `c326d62f1b`。A・JのMetadataReceiptを再生する際に内部のwork値渡しを廃し、必須の検査件数をOpenのsource_policy.workで計算。署名数・資料長と照合し、実作業量を同じ再生上限から順に控除する。料金は元の料金表で別計算。`admission_is_priced_before_any_confirmation_and_cannot_spend_the_retention_budget`、`retention_reopens_exact_typed_receipt_and_pays_only_unsettled_units`。新契約の署名済みOpen／Join・再提示・役務交代の専用搬送、writerでの計測原本生成と全額精算は未完。旧operationへの転用なし。
- R06系5行 `bd392b1abb`。selected_v3/supply/fundingで元の2入力から同時支払後の釣銭まで照合し、別資金分を除外。作業領域不足は再試行。`funded_empty_turn_requires_change_descended_from_the_frozen_pair_even_after_release`。提供者別の全期間履行・失権の確定まで保管料を留保。
- R05・R17 `807c4d5662`。writer_vetoからVerifiedPaymentsの既払区間と候補を照合。`recovered_writer_cannot_backdate_a_new_payment_into_the_committed_unpaid_prefix`、`recovered_writer_checks_both_sides_of_a_replacement_even_with_equal_daa`。独立承認後の全writer復帰は未完。隔離専用範囲を維持。

LLMarket `df4ab6d5c2` からRust 12ファイル +406/−88、新規回帰5件。署名形式、DB、UTXO種別とwireの変更なし。累積構文確認はLLMarket Rust 1019、Python 116、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。Studio `867deae` 据置。型検査・ビルド・回帰実行は①。R19・R63・R66の独立監査・実測は別判定。GPT APIの合成8件は予算予約不足で未送信、採用なし。

<a id="handoff219"></a>
## 第219回　受領票の原取引・保管履歴・独立承認記録

[①の検証手順](t13-recovery-closure-drill.md#funds219)。実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。新規Genesis前提。旧契約の適用版、公開未発効、隔離専用境界を維持。

### R01系9行

- `c0726d2bb0` と `ccc45e7531`。assignment_control_follows_v2 と is_receipt_of で通常受付、交代前の履歴走査、支払delta、復元の判定を共通化。交代・精算は別取引。後続の受付票だけが同じ取引の受理位置を使う場合、元の受理位置・取引ID・搬送ブロックと両時計を保持する。`assignment_history_only_shares_an_acceptance_slot_with_a_writer_receipt_of_the_same_transaction`、`all_six_join_orders_keep_retired_work_and_reject_same_daa_stale_heads`。
- `ccc45e7531` と `37198f4cf4`。従来のダミー票のサイズ見積りを固定長エンコードと統一。予約と再構成に同じ長さを使う。受領票のデータ、直前のheadから再構成したframe、当初の取引と入力、受理順、支払先を照合。stage_positive_assignment_journal_batch_v2 は同一batchのOpen／Joinと受付票を突合し、既存の孤立レコードからの後付けを拒否。visit_positive_assignment_journal_v2 は読み手へ渡す前に元の担当、同一取引の入力、手数料、選択親、更新前後の境界を再確認。報酬の支払実績は既存の支払原本から取得する。
- 対象回帰は `retained_admission_must_reopen_the_identical_open_or_join_carrier`、`assignment_store_requires_the_original_worker_and_the_whole_admission_in_one_batch`、`retention_reopens_exact_typed_receipt_and_pays_only_unsettled_units`、`open_leaves_room_for_both_receipts_per_account_and_one_closing_control`、`assignment_material_survives_actual_database_close_reopen_and_raw_tamper_fails`。
- RFC-0010 §11.1は新しいwire番号・署名domainを割り当てていない。新しい目録、交代の直前担当・ordinal、最終再提示を旧版の署名で代用しない。専用搬送と署名の採択後に、通常の受付と事前見積りで後続イベントの保存枠を確保し、原取引の適用直後のrootとdelta位置から受付票を発行する必要がある。現在のemit_assignment_material_v2とload_positive_assignment_carriage_v2は新しい受領票を発行・認可しない。交代原本と全額精算への接続は未完。DBの構造回帰だけでは支払成立を示せない。

### R06系5行とR05・R17

- `82a0b7a98a`。History::post_custody から保存下限より後のG14承認と署名済み公開・提出の原取引、実入力を再取得。同一DAAはBlue scoreで判定。原本欠落時は保留。支払開始点を新設せず、全期間履行と失権未確定分は留保。`pruned_original_still_reopens_a_retained_supplier_approval_without_creating_a_payment_anchor`。
- `bd91bcf10d`。trust/review のlookupで同じ修正版の承認記録を照合し、paymentsで再計算用の同一記録を異なる版の組へ割り当てることを拒否。既払参照、同じ物理世代の既払値、状態、認証集合、未決債権を確認する。`both_recovery_readers_reject_competing_paid_pins_before_the_second_opening_arrives`、`one_independent_payment_record_cannot_reopen_under_two_manifest_pairs`。正規の独立承認、支払原本、版別再計算器と発効情報は未提供。全writer復帰は未確認。

LLMarket `ee4166e31c` からRust 16ファイル +662/−94、新規回帰6件。変更は既存形式内。Studio `867deae` 据置。累積構文確認はLLMarket Rust 1020、Python 116、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。GPT API合成8件は予算の必要予約額未満で未送信・回答採用なし。型検査、ビルド、実証は①。R19・R63・R66の監査・資源・性能は別判定。

<a id="handoff220"></a>
## 第220回　EVMなしの到達範囲と原資検査

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。M01〜M04・S12・C03・R27の7行は静的確認済み。市場の通常署名はaccepted_for_marketから先頭入力のML-DSA-87。新規受付のresolve_at_fillは元Jobに固定した条件で成熟・必要な責任解除と内部購入後に登録済み受取先のwallet_positionへ加算。旧Bond残高を移さず同じnative鍵で売却する。EVM登録、Gas、ブリッジ、Falcon登録、中間Transferは通常売買に不要。

kaspadの既定はevmを含み、標準DevnetはDAA 0で発効。非搭載ノードは最終設定にEVM発効予定があると起動できない。T13の新規Genesis・初回Falcon設定は未承認。[第218回](#handoff218)の保護条件を維持する。①は `native_only_build_requires_an_unscheduled_evm_lane_in_resolved_parameters`、`direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`native_last_round_partial_fifo_restart_and_boundary_reorg`、`two_sales_of_one_owner_share_one_rounded_payment_after_the_bid_refund` と[46項目の追加手順](t13-recovery-closure-drill.md#funds220)を実施。自然受賞から実際の売却代金UTXOの再利用、再編・再起動と両IBDまでの非搭載一巡は未実証。

- R01系9件。2248c4e535でinspect_full_payment_v2からの事前検査と選択口の再計算にposter_package・case_packageを共用。Cは元の予約を再計算。RFC-0010 §9.10の回収後も旧R全件を永久必須にはしない。J固有の原初登録照合を維持。`full_poster_preflight_requires_a_rotation_after_open_covering_the_original_reserve`、`case_successor_reopens_the_original_reservation_even_when_the_balance_matches`、`full_join_preflight_reopens_the_personal_reservation_after_a_partial_spend`。
- 99f8e0cf0bで同一バッチのAssignmentとjournal headを直前の書込バイトに照合。569ec63efdで選択口とsnapshot復元時のAのworker・担保、Jの担保を各残額に照合。`assignment_store_requires_the_original_worker_and_the_whole_admission_in_one_batch`、`restore_and_selected_locks_reject_lower_floors_without_a_corresponding_debit`。署名済みの原資一覧、専用終端枠を伴う通常の受付・移行と全額精算は未完。旧r1への支払権追加なし。
- R06系5件。c22b5b5c1cで資料解放前のdocket::pendingに全世代の原本照合を追加。保管者の配分がゼロの行も含めて照合。`material_unlock_requires_the_selected_provider_handoff_and_keeps_the_reserve`。GC2CRT03のPublish・First・Nextだけで全期間履行や失権を認定できず、支払・返金への転換は未完。
- R05・R17は再点検のみ。RELEASES、APPROVED、INDEPENDENTは空。完全な競合原本対以外の保全喪失・単独競合等は解除条件と適用規則が必要。`switching_requires_exact_pair_count_and_no_unresolved_cause`。R19独立監査、R63資源実測、R66性能は別判定。

d65a6b9101からRust 12ファイル +282/−74、回帰新規3件。A・Cの個別の初回判定を通常精算の検査で置換。既存行、署名、UTXO、保存形式を維持。累積構文はLLMarket Rust 1020、Python 116、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。Studio専用枝867deae。LLMarket 348a9547dc、Studio 44faee8への仮マージは競合なし。既存AGENTS.mdの変更を保全。[合成API8件](t13-recovery-closure-api.md)は共通予算不足で未送信。型検査・ビルド・実動は①。公開操作・実資金・配備・pushなし。

<a id="handoff221"></a>
## 第221回　A・Jの役務原本とGC2支払の受取先

[99行](t13-implementation-finish92.md)のR01系9行・R06系5行に追補。実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R05・R17は[第220回](#handoff220)の判定を維持。①は[46行の対象回帰と期待値](t13-recovery-closure-drill.md#funds221)を参照。

- 189c1ff2e7、760f1aeeb1。A口はcommit_authorized_assignment_spend_v2の既存ordinal走査でJを除いた既払額と今回の合計を検査する。選択時のcheck_selected_payment_tail、正逆CAS、check_archived_assignment_debit_v2と復元のvalidate_assignment_settlement_rowからcheck_fixed_serviceへ接続。初期workerの役務行・本人鍵由来の宛先・一回消費IDと実際の先行原本を照合。Aの受付はOpenの原資料、Jは当該交代の原資料。別取引の保持票を区別し、成功対価のBond受取先やCの応答とは分離した。全額消費後も元の口ごとに重複を検査する。
- 新規回帰は `poster_service_replay_binds_the_original_admission_worker_destination_and_spend_order`、`poster_retention_replay_requires_the_selected_payload_in_a_separate_prior_transaction`、`poster_retention_replay_cannot_charge_a_secondary_open_or_join_admission`、`poster_writer_counts_only_its_own_earned_units_before_and_during_a_spend`、`poster_and_closed_join_cannot_charge_another_presentation_after_a_refund`。既存 `personal_service_replays_one_atomic_debit_with_the_selected_r2_and_literal_worker_output` でJも再確認する。
- 18183cbec0。gc2_court_restore_selectedのCourtPaymentAuditV3が物理キーと元の受取先を保持し、加算・実払出しの逆順照合で別人の行を見逃さない。gc2_court_upload_charges_v3の差分検査は新規加算がない回も既得分を突合。新規 `a_changed_payload_cannot_hide_an_addition_or_drain_of_the_original_service_key`、拡張 `inconclusive_refunds_only_the_unused_judgment_after_a_paid_delivery_and_replays_the_drain`。
- 継続事項。原本へのリンク検査だけでは課金権を発行できない。load_positive_assignment_carriage_v2は専用MetadataReceiptの搬送をUnavailableとする。署名済み目録から元の口、実測量・料金を復元する通常の受付と専用終端枠への接続は未完。Cの初回応答以外の受取権、供給者別の全期間履行と失権返金は推定しない。旧r1に新しい許可を追加していない。

1e2a206f8fからRust 16ファイル +551/−101、回帰新規6件。担当者・登録口と一回消費の検査を共用。台帳・UTXO種別・DB・wire・署名形式の追加なし。構文確認はLLMarket Rust 1021、Python 116、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。Studio 867deae。LLMarket 348a9547dc、Studio 44faee8への仮マージに競合なし。AGENTS.mdの既存変更を保全。[合成API8件](t13-recovery-closure-api.md)は共通予算不足のためプレビューのみ。①の型検査、ビルド、回帰実行・実動、R19独立監査、R63資源実測、R66性能とEVM非搭載での一巡は未判定。公開発効、署名、資金操作、配備、pushなし。

<a id="handoff222"></a>
## 第222回　EVMを使わない経路と受付票の復元

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9行・R06系5行の照合を追加。R05・R17も要修正を維持。[全46行の追加手順](t13-recovery-closure-drill.md#funds222)は①が担当。

### EVMを使わない市場

M01〜04、S12、C03、R27は静的確認。moe3_orderのaccepted_for_marketが先頭入力のML-DSA-87を照合し、対象契約はposition_fillのresolve_at_fillが元Job、Claim、Ticket、Bond、Finalと受取先を照合。成熟・責任解除と内部購入後、同じ登録先のwallet_positionへ直接加算する。中間Transfer、追加口座、Falcon登録、EVM Gas、ブリッジは市場の必須条件にしない。旧契約・旧残高は維持。

kaspadは既定でevmを含み、標準DevnetはDAA 0発効。非搭載版は発効済み・予定ありの最終設定で起動拒否。T13新規Genesis・初回Falcon設定は未承認。①は `native_only_build_requires_an_unscheduled_evm_lane_in_resolved_parameters`、`direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`native_last_round_partial_fifo_restart_and_boundary_reorg`、`two_sales_of_one_owner_share_one_rounded_payment_after_the_bid_refund` を含め、自然受賞から実払出しの再利用と再編・両IBDを確認する。非搭載版での完結は未実証。

### 役務精算と復元

- 4161fced3f。受理資料とDB保存前の検査をcheck_metadata_writes_v2へ共通化。選択済みの直前のOpen又はJoinの署名入り取引と入力をFullで再照合し、子の実行前状態で旧Assignment、直前head、空のframe位置と3行の差分を検査。再読の認可量は元取引の入力で別途計上し、二度目の交代には数えない。新規 `admission_prices_the_original_full_inputs_without_registering_a_second_prover`、拡張 `assignment_store_requires_the_original_worker_and_the_whole_admission_in_one_batch`、`retention_reopens_exact_typed_receipt_and_pays_only_unsettled_units`。
- 4d4e990474、4161fced3f。Aの適用・undo・原本照合で同じ役務の既払額、一回消費、同取引内の先行出力を検査し、別Jの対価をAの既払に含めない。新規 `poster_split_retention_cannot_be_rebilled_after_rotation_even_with_a_new_once`、`poster_archive_stages_the_first_of_two_outputs_and_refuses_an_ordinal_gap`、`poster_replay_reopens_its_fee_total_across_an_intervening_join_ordinal`。
- 54d83dbf22。GC2の供給担当lot、受付位置、個別資料と応答を通常更新と再生で確認。新規 `a_resumed_supply_answer_closes_only_the_original_paid_coordinate`、`retired_supplier_cannot_disappear_from_the_request_index`。
- 受付票の履歴照合から課金権は発行しない。署名目録の通常搬送、実測量・価格、保持確認期間内の別取引による全資料再提示、専用終端枠、全提供者の履行と失権・返金の確定が残る。証拠不足は保留し、旧r1の操作権限を維持する。

905fdfd67aからRust 17ファイル +907/−113、回帰新規6件。UTXO種別・署名形式・台帳・DB・wireの追加なし。構文確認はLLMarket Rust 1024、Python 116、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。Studio 867deae。LLMarket 348a9547dc、Studio 44faee8への仮マージは競合なし。既存AGENTS.md変更を保全。[合成API8件](t13-recovery-closure-api.md)は共通予算不足でプレビューのみ。型検査、ビルド、実行、R19独立監査、R63資源実測、R66性能は①の判定待ち。公開操作、資金操作、配備、pushなし。

<a id="handoff223"></a>
## 第223回　受付票の上限、供給枠と独立した停止理由

[99行](t13-implementation-finish92.md)の要修正16行に追補。実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。①は[46行の追加手順](t13-recovery-closure-drill.md#funds223)を参照する。

### 通常処理と復元の変更

- d118f78a90。受理資料、DBの同時保存と履歴読取で受付票のbytesをOpen・Joinの正規本文長と照合。実Full履歴の再読時には当初の料金表、本文検査で得た署名数、検査量の下限、A・J別の原資と共通の作業量上限を検査。AはUTXO書込数を含む固定費控除後に、必須再生単価の正の整数倍かつ予約範囲内であることを要求。Jは当該Joinの初期手数料と記録済みの発生額を確認。元のframeとheadの直後にあることを差分再生と保存前で共用。別取引の保持票は独自の受理順で処理し、全票の受理ブロックと両時計を突合する。
- 新規 `admission_invoice_is_bounded_by_the_original_tariff_body_and_individual_fee_leg`、`same_carrier_receipt_needs_the_open_in_the_same_delta_on_both_walks`、`independent_retention_event_must_have_its_own_block_and_both_clocks`。拡張 `assignment_store_requires_the_original_worker_and_the_whole_admission_in_one_batch`、`join_batch_binds_the_signed_carrier_retirement_and_personal_lock_without_a_debit`。
- 621a3731b4。GC2のsupply::observeとsupply::replayで当初の受付順、資料の担当と応答期間を突合。新規 `selected_supplier_turn_uses_paid_order_and_original_booking_even_with_an_unscheduled_sibling`、拡張 `a_resumed_supply_answer_closes_only_the_original_paid_coordinate`、`retired_supplier_cannot_disappear_from_the_request_index`。
- 188b0febfb、689d809170。選択時のGc2FaultReceiptをローカルの停止理由として旧発行元と受理ブロック別に保全。原本の版・必須識別子・判定位置を合意側の読取と同じ検査に通す。再審査で競合解消と障害解除を区別する。新規 `selected_fault_retains_each_original_through_a_conflict_and_a_later_fault_free_view`、`independently_replaced_distribution_does_not_clear_a_selected_fault_after_reorg`。

### 残件と判断根拠

料金上限に収まっても実再生量・保管履行の証拠にはならない。旧r1のsource_catalogはC口の資料に拘束される。A・Jの専用署名目録、初回受付と最終期間の署名済み再提示、全期間の保管・失権、各口の終端精算が未完。prepare_successor、first_archive、stage_assignment_full_ibd_v2の通常呼出元も未接続。未割当のwire番号や署名domainを作らず、旧署名を転用しない。承認済みの独立復帰条件・実際の既払原本も必要。旧停止印から過去の障害内容を推定しない。

4efb5bee60からRust 25ファイル +815/−130、新規回帰6件。新しい金銭台帳、UTXO種別、DB・wire・署名形式の変更なし。ローカル停止証跡に障害原本を追加。構文確認はLLMarket Rust 1027、Python 116、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。Studio 867deae。LLMarket 348a9547dc、Studio 44faee8への仮マージに競合なし。既存のAGENTS.md変更を保全。[合成API8件](t13-recovery-closure-api.md)は共通予算不足のためプレビューのみ。型検査・ビルド・回帰実行・実動、R19独立監査、R63資源実測、R66性能、EVM非搭載での一巡は①の判定待ち。公開署名、資金操作、配備、push、公開発効なし。

<a id="handoff224"></a>
## 第224回　EVMを使わない市場経路と選択履歴の復元

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。市場関連M01〜M04・S12・C03・R27の7件は静的確認。①は[全46項目の追加手順](t13-recovery-closure-drill.md#funds224)を参照する。

通常市場は先頭入力をML-DSA-87で認証。新契約は成熟・必要な責任解除・内部購入後に元のpayout_payloadのwallet_positionへ直接加算する。旧Bond別残高の自動移行なし。中間Transfer、Falcon登録、EVM署名、Gas、ブリッジは通常売買に不要。既存回帰 `direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`native_last_round_partial_fifo_restart_and_boundary_reorg`、`two_sales_of_one_owner_share_one_rounded_payment_after_the_bid_refund`、`native_only_build_requires_an_unscheduled_evm_lane_in_resolved_parameters`。kaspad既定はevmを含み、標準DevnetはDAA 0発効。非搭載版はEVM発効予定があると起動を拒否。T13新規Genesis未承認。自然受賞から売却代金の再利用、再編・再起動と両IBDまでの非搭載一巡は未実証。

- ad8065ef14。validate_positive_aux_restore_v2とjournalの長さ計算で、同一取引の副票の親を通常処理と同じcheck_admission_parent_v2で確認。別取引の保持票、取消・期限切れ、R登録を既存の受付位置検査に含め、原資間の同一取引・同一位置とブロック内の時計不一致を拒否。既存の直前行を使い追加DB読取なし。新規 `restored_secondary_receipt_requires_the_original_admission_even_with_a_rebuilt_head`、拡張 `funding_restore_rejects_cross_account_carrier_reuse_and_conflicting_native_positions`。
- f4ca4bea4f。GC2のSUPPLIER_DEFAULT_DUEの作成・消込と保存状態を、担当lot、観測ブロック、当初の実入力対と原期限に照合。新規 `funded_assessment_keeps_the_original_lot_and_retires_without_default_after_a_reply`。
- f71a335a96。署名停止後の再起動で旧DBの読取ノードを観測専用で登録。中断時の停止原本を選択世代・取込世代・実DB行と再照合。新規 `a_stopped_processor_can_only_observe_its_own_selection_without_payment_authority`、`stopped_reopen_reacquires_only_the_selected_fault_matching_the_original_intent`。

旧r1にA・Jの署名目録や支払権を追加していない。専用終了枠、Fullの初回生成・通常保存とIBD再取得の接続、全期間の提供者別履行・失権・返金、独立承認と既払原本が残る。原本不足は保留。未commitの一括書込みから原本を取得できる前提を置かない。

301b8dfe2bからRust 13ファイル +441/−40、新規回帰4件。新しい残高台帳・UTXO種別・DB形式・wire・署名形式の変更なし。累積構文確認はLLMarket Rust 1027、Python 116、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。Studio 867deae。LLMarket 348a9547dc、Studio 44faee8への仮マージは競合なし。既存AGENTS.mdを保全。[合成API8件](t13-recovery-closure-api.md)は共通予算不足でプレビューのみ。①が型検査・ビルド・回帰実行・実動、R19独立監査、R63資源実測、R66性能を別判定。公開署名・資金操作・配備・push・公開発効なし。

<a id="handoff225"></a>
## 第225回　Caseの原資、応答料の残枠と再編時の未払予約

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。①は[46項目の追加手順](t13-recovery-closure-drill.md#funds225)を参照する。

- 6815988db3。op9の通常受付と差分再生で開始時のCase状態を共用。visit_entriesとHandover::bindで元のAssignmentからUse、Result、ClaimIndex、必要時のR、Case、初期Cとjournalを照合。Case開始は支払に加算しない。原上限の判定を通常受付・差分・保存状態で共用し、既存の供給費照合で開いたCを再利用。新規 `bind_result_reopens_the_original_assignment_and_case_coin_before_replaying_either_edge`。
- 5f3c8a5005。A・C・各Jの元出力から保存中の初期Rを引き、未結合・契約違い・受理位置違い・継続との混同を拒否。初期J専用の逆引きを共通検査へ置換。旧契約や保存期限後の欠落だけから支払権を作らない。新規 `every_retained_initial_registration_must_bind_the_exact_installed_coin_and_contract`、拡張 `assignment_history_only_shares_an_acceptance_slot_with_a_writer_receipt_of_the_same_transaction`。
- 2527c2ff49。署名付き取引、入力列、手数料と選択親の比較を3か所から共通化。Fullの転送原本を保存済みdeltaの受理点・支出直前と当該支出の全書込に照合。比較量を予算から差引く。新規 `full_ibd_reopens_the_signed_inputs_and_exact_debit_even_when_the_transaction_id_matches`。
- f9bf68f735。GC2で最終の資金付き機会までに支払った本人費用と署名済みの残枠を照合。同一DAAでは選択済みのBlueを参照。新規 `funded_turn_reopens_the_signed_allowance_before_a_tied_voluntary_reference_fee`、`same_daa_response_fees_follow_selected_order_around_the_funded_empty_turn`。
- 0b7deb6194。writer_vetoから未払予約の原ブロックを両枝で確認。同じ先端とブロックの照会を共用。新規 `a_reaccepted_pending_request_can_move_only_between_detached_reservation_blocks`、`changed_reservations_share_one_ancestry_lookup_per_block_and_publication`。

旧r1に新版のFull支払権を付与していない。A・Jの署名済み資料目録、期間末の再提示、終了枠、first_archiveから通常保存・再取得までの接続が未完。EVM非搭載での起動条件は[第224回](#handoff224)を参照。保存下限より前の同DAAの順序、全期間履行・失権・実支払と返金、独立復帰の承認・既払原本・解除規則が残る。原本不足は保留。

8fee954d69からRust 19ファイル +669/−87、新規回帰7件。UTXO種別・署名形式・DB・wire・残高台帳の追加なし。累積構文確認はLLMarket Rust 1027、Python 116、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。Studio 867deae。LLMarket 348a9547dc、Studio 44faee8への仮マージは競合なし。AGENTS.mdの既存変更を保全。[合成API8件](t13-recovery-closure-api.md)は共通予算不足のためプレビューのみ。型検査・ビルド・回帰実行・実動、R19の独立監査、R63の資源実測、R66の性能判定は①が担当。公開署名、資金操作、配備、push、公開発効なし。

<a id="handoff226"></a>
## 第226回　EVMなしの到達点、Caseと後継登録の復元

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。M01〜M04・S12・C03・R27は静的確認。通常市場は先頭入力のML-DSA-87で認可し、対象契約は成熟と責任解除、内部購入後に登録済みのpayout_payloadのwallet_positionへ直接加算する。中間Transfer、Falcon登録、EVM口座・Gas・ブリッジ不要。旧Bond残高・既存EVMの履歴と認可を維持。kaspadは既定でevmを含み標準DevnetはDAA 0発効。非搭載版はEVM発効予定があると起動拒否。T13新規Genesisは未承認。[第224回](#handoff224)の対象回帰および[①の全46項目](t13-recovery-closure-drill.md#funds226)で非搭載ノードの自然受賞から売却代金再利用・両IBDまでを実証する。現在は未実証。

- R01系9行。4400d228cbで元依頼の担当・Job・署名対象・規則と試行上限を通常受付、両向き差分と復元で共用。Cの責任と元予約を再計算し、初回のみ未使用の3費目とA口の実原資との分離を検査。`bind_result_reopens_the_original_assignment_and_case_coin_before_replaying_either_edge` と `bind_result_rejects_a_different_payer_or_either_poster_coin_at_registration`。
- fe8303dcd6でA/C後継登録の追加・撤回時に先行拘束・署名対、支払鍵、実残額、順序を再照合。先端で既に消費された競合登録の扱いを維持。元の返金期限は引き続きOpen原本で検査。`pending_case_rotation_requires_the_selected_case_reservation_and_a_positive_debit`、`pending_poster_rotation_reopens_the_unspent_account_and_bound_pair_on_both_edges`。旧r1に新たな支払権を付与しない。A/Jの署名目録、終了枠、期間末の再提示とFullの通常保存・再取得は未完。
- R06系5行。1e7ef1c64cのretained_suppliersで保管解放後の同DAAの費用を釣銭順と必要な選択ヘッダーから照合。不足時は保留し再取得。全期間履行、失権、実支払と返金は未完。`released_funded_turn_uses_the_change_chain_before_requesting_tied_headers`、`released_response_charge_at_the_floor_reopens_only_the_retained_side_of_a_tie`。
- R05系2行。594cfe96bdのopen_payment_pointsで独立審査後、書出以降の決済位置と保全対象署名を復旧・再起動時にも確認。独立承認済み原本、再計算器と原因別解除が未確定の間は停止を維持。`a_post_export_settlement_reopens_its_acceptance_and_only_the_retained_signed_point`。

587e7c6a9bからRust 15ファイル +650/−72、新規回帰6件。新しい資産台帳、UTXO種別、DB・wire・署名形式の追加なし。構文確認はLLMarket Rust 1027、Python 116、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。Studio 867deae。LLMarket 348a9547dc、Studio 44faee8への仮マージに競合なし。既存AGENTS.mdを保全。[合成API8件](t13-recovery-closure-api.md)は共通予算不足でプレビューのみ。型検査、ビルド、試験実行、R19独立監査、R63資源実測、R66性能は①の判定待ち。公開署名、資金操作、配備、push、公開発効なし。

<a id="handoff227"></a>
## 第227回　EVM非搭載での確認範囲と原本復元

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。M01〜04、S12、C03、R27は静的確認。通常市場はmoe3_orderのaccepted_for_marketで先頭入力のML-DSA-87を使用。新契約のposition_fillは成熟、必要な責任解除、内部購入の成立後に登録先のwallet_positionへ直接加算する。旧Bond別残高を維持。市場利用のためのEVM口座、Gas、ブリッジ、Falcon登録、中間Transferは不要。

kaspadの既定機能にevmが含まれ、DEVNET_PARAMSはDAA 0発効。非搭載版は発効予定なしの場合だけ起動条件を満たす。T13新規Genesisは未承認。[第224回の市場回帰](#handoff224)と[①の実機手順](t13-recovery-closure-drill.md#funds227)で自然受賞から売却代金の再利用と両IBDまでを判定する。非搭載での一巡は未実証。

* R01系9行。17fe242087・1c7de53d08。署名行から登録本文を組み立てる処理を共通化。再起動と取込時のcheck_restored_custody_v1で選択UTXOと同じ所有者のOpenと履歴、消費済みのCase先頭とBindResult、署名行・登録料原本を再照合する。逆順の初回読取は取得済みOpenを使い、順方向で再読。保持上限を共有。重複本文だけはGCと同じ保持期限・最終支出・巻戻し余裕で欠落を許す。保存原本の不一致は拒否、取得待ち・資源不足は保留。回帰 `restored_live_coin_waits_for_its_selected_open_and_retries_without_moving_the_lock`、`retained_open_and_assigned_case_share_the_smaller_original_workspace`、`missing_selected_case_material_waits_while_a_changed_pin_is_invalid`、`retained_journal_matches_each_literal_control_to_its_original_subject_and_operation`。既存の `positive_initial_relay_burns_once_through_the_native_node` にGC前後を追加。A・Jの署名目録、期間末再提示、終了枠、欠落原本の自動取得と完全再生の接続が残る。旧r1に新しい支払権を与えない。
* R06系5行。ba9fe5fadd。Originalが保存外でもG14承認から辿れる入金、coinbase実支払、未払、未使用返金、提供者別保管留保を再照合。同一ブロックの入金は承認の親まで巻き戻す。保存下限の承認を起点とする場合は単調時計V2で後続分に限定。回帰 `released_supplier_first_on_approval_rewinds_to_its_parent_without_crossing_the_floor`、`supplier_approval_can_anchor_later_service_payments_but_not_its_own_incoming_debit`。下限以前の欠落入金、全期間の履行認証、保管料払出しと失権返金は未完。
* R05・R17。dbdbd02477。独立審査時点で未払の依頼が復帰後に決済された場合、選択確定前に実受理点と取込以後の署名位置を照合。欠落・不一致は両発行元を停止。候補破棄時は判定も破棄。回帰 `live_recovered_writer_opens_only_new_receipts_and_their_selected_signatures`、`live_recovery_groups_new_payments_by_actual_block_and_discards_partial_plans`。配布、承認、独立原本の実データと原因別の解除条件が残る。

e10ec3a166からRust 20ファイル +804/−155、新規回帰8件、既存1件拡張。新たな資産台帳、UTXO種別、署名形式、DB・wire変更なし。構文確認はLLMarket Rust 1029、Python 116、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。Studio 867deae。既存のAGENTS.md変更を保全。[合成API8件](t13-recovery-closure-api.md)は共通予算不足でプレビューのみ。型検査、ビルド、回帰実行・実動、R19独立監査、R63資源実測、R66性能は①へ引継ぎ。公開署名、資金操作、配備、push、公開発効なし。

<a id="handoff228"></a>
## 第228回　登録料金のPruned同期と剪定中断後の再開

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。[①の全46項目と追加手順](t13-recovery-closure-drill.md#funds228)。新規Genesisの通常経路に限定し、T12の移行・旧契約の権限変更なし。

* R01系9行、0a33203c29。従来のPALWスナップショットにはop14の署名2行と料金ダイジェストがあるが、空の同期先で必要な実料金の内訳がなかった。PruningPointPalwStateMessageに任意のrelayCharges（14）を1フィールド追加。圧縮・行ストリームの最終応答に、登録キー順で元の4金額を各32バイト、合計最大2 MiBまで付加。既存の送信量・復号量の上限にも含める。登録本文は重複送信せず、検査済みの2行から同じbytesを組み立てる。PQ前身、旧非圧縮応答、途中のchunk、取得不可の通知には混入不可。
* 受信側は同じimport sessionでヘッダの確定値と復元行を検査し、各料金のダイジェスト、既存原本、署名対、実DB quotaを確認。tip・snapshot・既存登録原本を同じバッチで保存する。UTXO取込完了まで不安定状態を維持。旧応答ではローカルの元料金が必須。剪定途中の再起動では、まだ完了していない保持点をGC許可に使わず、登録2行と保存料金から欠けた重複本文だけを再構成。登録権・支払・残高は作らない。通常のGC条件に変更なし。
* 新規回帰 `relay_snapshot_admits_exact_partitions_without_peer_supplied_counts`、`relay_fee_sidecar_shares_wire_and_decoded_limits_with_the_snapshot`。既存 `positive_initial_relay_burns_once_through_the_native_node` に空DB・異なる内訳・中断・再試行・回収後復元を追加。通信側は `rfc37_real_peer_serves_bounded_chunks_and_imports_the_same_native_state`、`rfc37_real_peer_wrong_preimage_stops_before_requesting_the_next_chunk`、`rfc37_malformed_unavailable_reply_cannot_trigger_a_codec_downgrade` を拡張。通信fixtureの合成料金は送受信だけを検査する。未完はAssignmentとCaseの独立journal再取得、A・Jの署名済み目録・期間末の再提示・終端枠と実支払までの接続。
* R06系5行、26af0b974e。承認が剪定済みで初Publishと終端が保存範囲ならretained_suppliersから入金・実支払履歴へ戻る。承認・C1の失われたBlueを補わず、同じ位置のFirstは親まで調べる。回帰 `pruned_supplier_approval_still_reopens_the_first_publish_above_the_pinned_floor`、`pruned_approval_keeps_retained_certificate_cut_separate_from_publication`。原本不足時は保留。全期間の保管履行・失権の署名原本、保管料払出し・返金が残る。
* R05・R17、b757232f58。起動前の通知審査で同一の取込・選択世代を照合して長い履歴を分割読取。再検査は読取に限定。回帰 `cold_notice_reacquires_both_routes_and_accepts_only_a_complete_replay_on_one_cut`、`retained_notice_header_preserves_resource_holds_without_retrying_other_failures`。実配布・独立承認・既払原本、原因別の解除が残る。

74941af903からRust 20ファイル +811/−84、proto 1ファイル +4。新規回帰6件。既存のDBキー・料金形式・署名・UTXOを使用。構文確認はLLMarket Rust 1036、Python 116、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio Rust 30、TS/TSX 30。messages.protoとその参照をprotocで構文確認。Studio 867deae。既存AGENTS.md変更は保全。[合成API8件](t13-recovery-closure-api.md)は共通予算不足でプレビューのみ。型検査・ビルド・回帰実行・両IBD実動、EVM非搭載の全経路、R19独立監査・R63資源実測・R66性能は①が判定する。公開署名、資金操作、配備、push、発効なし。

<a id="handoff229"></a>
## 第229回　EVM不要の市場経路とチェーン全体の制約

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。[全46項目とTB1追加6群の引継ぎ](t13-recovery-closure-drill.md#funds229)。判定の引上げなし。

M01〜04、S12、C03、R27は静的確認。通常売買は先頭のnative入力のML-DSA-87で認可。対象契約の採掘POSITIONは成熟・責任解除・内部購入を経て登録済みpayout_payloadのwallet_positionへ加算する。市場専用口座、Falcon登録、EVM接続・Gas・ブリッジ、中間Transferは不要。旧Bondの残高を保全。対象は `direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart`、`selected_orders_reserve_cancel_close_and_replay`、`funded_refund_waits_at_the_cap_then_pays_once_and_reverts`。

kaspadは既定でevmを含み標準DevnetはDAA 0発効。非搭載版の `native_only_build_requires_an_unscheduled_evm_lane_in_resolved_parameters` は将来予定も拒否。隔離有償のpaid_falcon.rsとparams/pq_fence/native.rsでは発効下限にevm_activation_daa_scoreを使う。未予定値u64::MAXでは有限の発効点を満たせない。アドレス占有検査、独立復旧、既存EVMの承認条件を維持。EVM非搭載で有償採掘から再利用・両IBDまで一巡した実績はない。公開T13新規Genesisと初回発効は未承認。

### 原本の同期と保存

- R01系9行、8ba19d8b4e。圧縮時の任意の要求includeJournalsと最終応答journalRootを追加。既存の分割転送、同一送信ファイル・期限・転送量上限を共有。受信側は選択したAssignmentのIDと順序、元Openの件数・各長さ・作業枠、CaseのBindResultと前後のリンクを検査し、既存の不変キーをtip、snapshot、登録費と同じ書込単位で保存。先端UTXOの採用は既存の未完了印と後段検査を維持する。旧応答は必要な原本が手元に揃う場合だけ続行。登録費の欠落は再取得対象。検証中断時は未完の追送を破棄し再要求する。DB、署名、資産台帳の新設なし。受理ブロック・署名・差分の代替や支払権の発行には使わない。
- 新規 `pruning_assignment_reuses_identical_records_and_never_overwrites_a_conflicting_archive`、`pruning_case_replays_the_same_bounded_records_backward_then_forward_without_disk_fallback`、`pruning_journal_chunk_rejects_rebinding_reordering_and_nested_fee_or_root`、`pruning_journal_continuation_reuses_spill_and_rechecks_every_chunk_before_import`。既存 `positive_initial_relay_burns_once_through_the_native_node`、`rfc37_malformed_unavailable_reply_cannot_trigger_a_codec_downgrade` を拡張。旧3引数を維持し `rfc12_c2_a_pruned_join_with_evm_state_installs_the_sidecars_and_follows_the_source` も確認対象。
- R06系5行、f634e1e053。初回Publishの該当ヘッダー欠落時だけ固定下限の点・root・世代・G14・契約と署名済み履歴の先頭を照合。後続の支払は推定しない。`deleted_publish_header_needs_same_pinned_generation_and_positive_prefix_evidence`、`publication_floor_never_substitutes_for_resource_failures_or_other_missing_rows`。
- R05・17、94a6860ee3。再編後も停止中の旧発行者は元の保存意図と完全一致する原本の保存だけを完了。`stopped_reader_finishes_only_complete_retained_faults_after_the_selected_branch_changes`。欠落時は再取得。署名と支払停止は維持。

未完は役務交代のA・J署名目録、終了枠・再提示とFullの通常受付、保管者別の全期間履行・失権・精算・返金、独立承認と既払原本・原因別解除。R19・63・66は実証担当。eead9e828dからRust 21ファイル +1228/−149、proto 1ファイル +6。新規回帰7件。Studio 867deaeは変更なし。Rust構文はLLMarket 1041、復旧枝26、Studio 30。Python 116、TOML 7、lock 1、JSON 3、TS/TSX 30とprotoの構文確認。[合成API](t13-recovery-closure-api.md)は予算不足のため8件のプレビューのみ。型検査・ビルド・回帰実行と実動判定は①。公開操作なし。

<a id="handoff230"></a>
## 第230回　C口の原本と復帰条件

通常売買は `moe3_order.rs` の `authenticated_first_payer_key` で認可し、新契約の採掘POSITIONは `moe3_award/position_fill.rs` で登録済み受取先の `wallet_position` に直接加算する。EVM接続・Gas・ブリッジ・Falcon登録・中間Transferは市場の前提にしない。M01〜04・S12・C03・R27は静的確認。kaspadは既定でevmを搭載。非搭載構成はEVM発効未予定を要求する一方、隔離有償のpaid_falcon.rsとparams/pq_fence/native.rsは発効下限にEVM発効点を含める。未予定値では有限の発効点を設定できない。既存EVM・アドレス占有・独立承認を維持。EVM非搭載の有償全工程は未実証。T13新規Genesisの公開は未承認。

### ①の対象回帰と判定

- R01系9行、91d88bd670。再起動と選択履歴の復元、Prunedの原本送受信で、既存のA口のBindResultとC口の初回拘束を同じ受理位置で照合。受領書・一回消費行と保存した取引の入力、固定提供者への各出力、本人宛の継続額と現outpointを突合する。元の料金表で初回応答の既払・未払を検算し再送を加算しない。台帳・DB・署名形式は変更なし。署名や原入力の完全再実行を代替せず、支払権を作らない。`retained_result_recomputes_the_original_control_digest_from_case_bytes`、`retained_case_follows_each_literal_output_and_paid_input_on_a_daa_plateau`、`retained_case_rejects_repeated_receipts_reordered_amounts_and_diverted_change`、`retained_case_prices_first_responses_once_including_unpaid_units`。
- bf1110a829・aa828b33ce。旧peerの確認で必要な登録費・Assignment・Case原本が手元にもない場合は別peerを選ぶ。ローカルの破損、異なる内容、容量不足を区別。Openと履歴の往復、worker、受領書索引、残余作業枠の境界を照合。`pruning_missing_legacy_originals_are_distinct_from_capacity_and_invalid_records`、`only_missing_palw_originals_request_another_snapshot_donor`、`legacy_snapshot_reacquires_only_missing_originals_and_preserves_local_failures`、`snapshot_case_distinguishes_an_incomplete_prefix_from_a_truncated_local_file`、`pruning_replay_charges_open_both_passes_and_one_worker_before_case_bytes`。
- R06系5行、167340bde8。固定下限の先頭がPublishだけなら元時計と全申立原資、後続の署名、料金とcoinbaseを照合。初回が下限より古い場合、下限にFirst等がある場合はこの復元を適用しない。`publication_only_payment_boundary_preserves_every_later_first_and_never_skips_a_deposit`、`retained_filing_fees_cannot_be_reported_as_a_complete_ordinary_total`。
- R05・17、55eeb71374。中断・再開と復帰後の起動で保存時点の発行・保護時刻と当時の承認期限を照合。既払を再確認した起点と復帰先の発行者が同じなら時刻も一致させる。`recovered_head_must_have_been_fresh_at_its_saved_observation`、`payment_replay_requires_the_current_recovered_header_time_without_reusing_a_retired_clock`、既存の `committed_handoff_can_resume_on_either_side_of_archival_without_replacing_a_new_owner` を確認。

99行は実装確認80、要修正16、検証のみ1、外部入力待ち2。交代時のA・J署名目録、終了枠・再提示とFullの通常受付、保管者別の全期間履行・失権・精算・返金、独立承認・既払原本と原因別の解除が未完。R19・63・66は実証担当。d357b77620以降Rust 26ファイル +1157/−143、新規回帰13件。Studio 867deaeは変更なし。構文はRust 1046・旧復旧枝26・Studio 30、Python 116、TOML 7、lock 1、JSON 3、TS/TSX 30とprotoを確認。[合成API](t13-recovery-closure-api.md)は予算不足で9件のプレビューのみ。型検査・ビルド・回帰実行・[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds230)の実証は①。公開操作なし。

<a id="handoff231"></a>
## 第231回　初回応答・公開前後の会計と再受理後の支払

### ①の対象回帰と期待値

- R01系9行、a8ec7ecb6a。冷起動・選択履歴・Pruned原本の送受信で、既存の逆走査時にop3候補数を数え、順方向で元契約、請求範囲、期限、応答のRequestId、受理位置、初回受領書と実際のG14資料を照合する。通常の書込は状態が変わる場合だけ。再送はjournalに追記しないので、保存済みop4に初回受領書がなければ拒否する。元の料金表で対価を計算し、重なる要求を一度だけ数え、最新請求と完了数も再照合する。未回答分は未決。原署名や受理時の全検証を代替せず、支払権を増やさない。索引、検査作業、復号の予約が足りない場合は保留する。
- 対象は `backward_case_request_count_uses_only_linked_native_bodies_without_a_third_read`、`retained_opening_distinguishes_temporary_allocation_pressure_from_malformed_data`、`retained_response_needs_its_own_earlier_request_even_where_ranges_overlap`、`retained_request_union_keeps_latest_overlap_gaps_and_pending_units`、`retained_source_body_keeps_the_request_id_and_excludes_signature_bytes_from_the_range`、`retained_source_reopens_original_prompt_form_and_rejects_same_size_wrong_data`。第230回の支払回帰も再実行する。
- R06系5行、a4bb99c003。G14の最初の公開が下限前でも、固定下限の署名済み履歴にFirst・解放・不履行判定・閉鎖がなく、経済公開が未発生又は下限上の場合に、原時計から全後続申立・入金・料金とcoinbaseを再照合。下限原本不足は再取得。対象は `pruned_first_publication_reopens_unfunded_prefix_only_at_its_verified_checkpoint_clock`、`older_publication_requires_the_pinned_journal_even_if_its_header_survives`。
- R05・R17、72407e6fd2。再編後の再受理は同じ要求IDに対応する現行枝の新しい予約・手数料・実支払を起動と通常writerで再照合。旧予約と新支払を合算しない。対象は `reaccepted_payout_after_a_detached_export_opens_only_the_new_lock_and_its_actual_receipt`、`recovered_writer_counts_reaccepted_requests_once_and_rejects_reused_transactions_or_fees`。
- 0178f38d8c・72d111634c。隔離native PQも元ネットワーク、発効境界、口座と予約番号、凍結決定を復元時に検査し、Falcon・T12行の混入を拒否。設定を直接渡す場合も、隔離有償の復旧開始・共通規則・EVM占有検査の各発効点を守る。nativeの試験名簿を固定する前に発効点を検査。対象は `paid_native_restore_requires_its_own_network_and_activation_before_accepting_accounts`、`native_restore_binds_retained_freeze_and_rejects_foreign_authority_rows`、`paid_pq_trials_require_the_original_occupancy_and_recovery_floors_before_pinning` と既存拡張 `paid_falcon_restore_requires_the_same_kernel_network_and_no_public_receipt`。

### 既存の市場と未解決条件

通常市場のML-DSA-87認可、採掘POSITIONの直接付与、旧契約、D07は維持。EVM非搭載の有償全工程は未達。現行の占有検査は候補・再生のpalw_candidate_v3.rsと読取のread_selected_pq_accountで選択枝のEVM状態を要する。発効下限だけを外しても空きアドレスを判定できない。個別のEVM発効設定とモデル市場設定を含む元のGenesis・スケジュールを保持し、新規の公開値や権限を追加しない。

99行は実装確認80、要修正16、検証のみ1、外部入力待ち2。交代時の署名済みA・J目録、閉鎖・再提示・Fullの通常受付、下限で入金済み又は両公開が下限前の照合、保管者別の全期間履行・失権・精算と返金、独立承認・既払原本と原因別解除は未完。R19・63・66は実証担当。e93a8451ad以降のRust 20ファイル +1114/−183、追加回帰13件。Studio 867deaeは変更なし。構文確認はRust 1055・旧復旧枝26・Studio 30、Python 116、TOML 7、lock 1、JSON 3、TS/TSX 30とproto。[合成API](t13-recovery-closure-api.md)は予算不足で9件のプレビューのみ。①が型検査・ビルド・対象回帰・[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds231)を実施する。公開操作なし。

<a id="handoff232"></a>
## 232　旧Join、下限前の公開、再受理時の未払予約

通常のML-DSA-87による市場操作と新規契約の採掘POSITION直接付与は第165・166回のまま。EVM非搭載ノードで有償チェーン全体を動かす条件は未達。kaspadの既定機能にevmがあり、consensus/src/consensus/mod.rsの起動検査はnative PQ登録でも選択枝のEVMアドレス占有確認を要求する。paid_pq_first_daaもEVM発効境界を含む。認可と旧資産保護を維持し、公開値を変更していない。

- R01系、0074368dda。再起動と両IBDの逆順検査、Pruned送出で既存op13の固定長同意から任意のCaseを含む担当を特定。選択J口を1行読み、元受理位置と同意・署名の全文を通常の支払検査と同じ比較器で照合。署名検証・実UTXO・退任後の履歴は維持。欠けたフレームは再取得、選択行と不一致なら拒否。回帰 `retained_join_reopens_original_consent_signature_and_position_with_or_without_case`、拡張 `retained_journal_matches_each_literal_control_to_its_original_subject_and_operation`。新規交代の先行役務、通番、有限目録、終了枠への同意は旧署名から作らない。閉鎖・再提示・Fullの通常受付は未完。
- R06系、bfc7fc7790。G14と経済公開が保存下限より古く、同世代で未入金・未解放・失権なしなら、同時刻のC1・旧通知期限を越える有償申請を認証済みの受理ヘッダーで順序付ける。曖昧な間は保留、確定後は元の支払・返金照合に戻る。回帰 `two_older_publications_resume_only_after_the_original_certificate_order_is_known`、`pinned_economic_retry_checks_each_paid_opening_without_charging_replies_or_references`。下限時点の既入金と提供者別の全期間履行・失権の照合は未完。
- R05・17、8fe62a893d。再受理の予約を起動・独立審査と通常writerで受理時の未払行・DAAに照合。未払のままでも原本欠落は保留、同じ変更で支払済みなら予約・署名・実支払を個別照合。回帰 `unpaid_reacceptance_uses_the_exact_reviewed_reservation_or_reopens_its_native_block`、`writer_reopens_reaccepted_reservations_before_and_after_same_transition_payment`。独立配布・承認・既払の原本と原因別解除は未完。

064df47670以降のRust 9ファイル +455/−69、追加回帰5件。Studio 867deaeは今回変更なし。99行は実装確認80、要修正16、検証のみ1、外部待ち2。R19・63・66は実証担当。構文確認はRust 1055・旧復旧枝26・Studio 30、Python 116、TOML 7、lock 1、JSON 3、TS/TSX 30とproto。合成APIは共通予算不足で8件のプレビュー照合のみ。①が型検査・ビルド・回帰・[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds232)を行う。T13公開Genesis未承認。公開操作なし。

<a id="handoff233"></a>
## 233　現在Rの署名期限、既入金後の支払、再停止時の保護点

- R01系、206c93d460。これまでの現存するペアの署名検査と実UTXOの選択照合に、当時のOpenから必須の原資を引き直す検査を追加。check_journalsとPrunedのwrite_ownerからcheck_retained_relay_cursors_v2へ渡す。残高のあるA・消費済みAssignmentのC・旧担当を含む各Jについて現在のoutpointから両行を読み、Fullのrelay_cursorと既存の各口の予約・金額検査を再使用。退任者も元の加入上限と当該Assignmentの範囲だけを走査し、原本のメモリ・読取予算不足は保留する。残額ゼロの口や旧協調契約を追加のR必須条件に含めない。中間Rの保管、Fullが別途開くJの初期原本、署名検査、支払履歴の義務は維持。
- 受付・部分精算・Full・復元に共通のcovered_until_daaを使用する。署名期間と実保管期限の短い方から元のrollback余裕を控除し、保管延長で短い署名を補えないようにした。GC期限は旧来の実保管値。新しい口座、wire、DB行なし。①の対象は `selected_open_alone_decides_whether_restored_money_requires_relay_workspace`、`retained_join_requires_a_complete_live_pair_even_after_retirement_but_not_after_discharge`、`retained_join_rotation_checks_the_current_coin_and_original_refund_tail_independently`、拡張 `pending_case_rotation_requires_the_selected_case_reservation_and_a_positive_debit`、`pending_poster_rotation_reopens_the_unspent_account_and_bound_pair_on_both_edges`。
- R06系、6046d60102。既Firstの固定下限も元の署名済み履歴、登録と世代、既解放を確認し、下限後の入金・通常費・原期限での失敗と解放・実coinbaseの出金を照合。後半の照合だけで旧給付の総額を決めない。対象は `funded_checkpoint_owns_the_entire_first_block_but_not_a_later_tied_extension`、`pending_deposits_require_actual_drains_without_inventing_a_first_edge`、`retained_next_after_a_funded_prefix_never_supplies_the_missing_total`。
- R05・17、61fed32004。旧発行元が停止した時の保護点を、独立審査で開く同じ起点のヘッダー時刻に照合。初回の保存時刻がない場合も後継の保護点で埋めない。対象は `stopped_payment_replay_uses_only_its_own_retained_header_and_never_renews_the_clock`、拡張 `repeated_stop_after_an_ordinary_update_keeps_the_original_owner_across_each_move`。

99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名済み目録、閉鎖・再提示・Fullの通常受付、下限前のFirst元入金と給付帰属、提供者別の全期間履行・失権、独立承認・既払原本と原因別の解除が残る。R19・63・66は実証担当。通常市場のnative認可とD07を維持。EVM非搭載での有償運転は未達。

76e2727b3b以降のRust 21ファイル +582/−41、回帰追加7件。Studio 867deaeは変更なし。構文確認はRust 1056・旧復旧枝26・Studio 30、Python 116、TOML 7、lock 1、JSON 3、TS/TSX 30とproto。合成APIは予算不足で8件のプレビューとハッシュ照合のみ。①が型検査・ビルド・回帰・[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds233)を実施する。公開操作なし。

<a id="handoff234"></a>
## 第234回　ネイティブ市場と非搭載ノードの境界、支払の原本復元

通常市場のM01〜M04・S12・C03・R27は静的確認。moe3_orderの先頭入力ML-DSA-87とposition_fillの登録済み宛先への直接付与を維持。新契約で中間Transfer、Falcon登録、EVM署名・Gas・ブリッジは不要。旧Bond別残高を維持。一方、kaspadの既定はevmを含み、非搭載時はconsensus/src/consensus/mod.rsがnative PQ登録と隔離有償Falconを拒否する。paid_native_pq.rsのpaid_pq_first_daaも選択枝でのEVMアドレス占有確認の予定を要求する。発効予定なしを空き証拠と扱わない。非搭載で有償の全経路は未達。対象は `direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`selected_orders_reserve_cancel_close_and_replay`、`native_only_build_requires_an_unscheduled_evm_lane_in_resolved_parameters`。

- e5aa80890b。A・J共通の選択済み支払行から上限付きの一時索引を作る。キーの接頭辞を3か所から1定義へ集約し、既存の受領書検査を逆順の復元と順方向のPruned送出で共用。非空の部分op12だけを、元のCase使用位置・支出単位・数値順で照合する。一つの返金決定に対応する2明細を維持。履歴取引、署名、実UTXOと差分の照合は引き続き必要。対象は `retained_partial_receipts_follow_numeric_order_and_the_original_use_in_both_directions`、`retained_refund_has_one_literal_decision_and_cannot_hide_a_second_input_or_orphan_row`、既存拡張 `retained_journal_matches_each_literal_control_to_its_original_subject_and_operation`。
- 5cf727b1c2。保存下限で入金済みのCourtに対し、後続給付・返金と実支出を逆算し、親時点の共有待ち行・入金ID・終端ID・保管分IDを照合する。下限前を完済と推定しない。対象は `pinned_refund_reopens_the_old_deposit_without_counting_its_delivery_drain`、`funded_floor_requires_the_exact_shared_queue_even_after_a_later_drain`、`missing_checkpoint_journal_holds_the_suffix_and_cannot_finish_as_a_full_payment`。
- 951a9a4016。独立承認記録の再開前に別Genesisへの転用と同一世代の期限変更を拒否。対象は `a_cold_recovery_record_cannot_be_reassigned_to_another_genesis_or_extend_the_same_export` と既存拡張 `both_recovery_readers_reject_competing_paid_pins_before_the_second_opening_arrives`。

b4ab748938からRust 16ファイル +663/−51、新規回帰6件。DB、署名、wireの追加なし。構文検査はLLMarket Rust 1059、Python 116、TOML 7、lock 1、JSON 3、proto参照一式、復旧枝Rust 26、Studio 867deaeのRust 30、TS/TSX 30。既存AGENTS.md差分は保全。合成APIは共通予算不足で8件ともプレビューのみ。

99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名目録、閉鎖・再提示・Full受付、下限前のFirst入金と既払帰属、提供者別の全期間履行・失権、独立承認と既払原本・原因別解除が残る。①が型検査、ビルド、[回帰と同一会期の全46項目](t13-recovery-closure-drill.md#funds234)、R19・R63・R66を判定する。公開T13 Genesis未承認。署名、支出、配備、push、発効なし。

<a id="handoff235"></a>
## 第235回　受理時の取消条件と試行原本、保存下限の帰属、停止中の再取得

- cbe0c88dc5。通常受付と未使用A口の返金再生で、原ポリシー・当時の両登録鍵・両署名を同じauthenticate_closeで検査。復元・送出は取消本文、署名欄の幅、発効済みの元条件と失効位置を照合し、余分な閉鎖や欠落も拒否。Full事前検査で入力と両読取領域を確保し、認可見積と共用する原本読取中は追加の実レコード長を予約する。対象は `selected_close_requires_the_complete_original_policy_and_only_one_timely_record`、`full_preflight_accounts_for_both_readers_before_the_separate_open_pin`、既存拡張 `retained_journal_matches_each_literal_control_to_its_original_subject_and_operation`、既存 `unused_refund_replays_the_same_selected_close_across_undo_and_replacement` と `r1_original_distinguishes_the_exact_full_relay_from_a_receipt_request`。
- 5dcbba660e・6df1c8b716。RetainedCaseFundingV2の同じ読取でop1の元署名・記録・生成トークン・試行順、op2の著者・明細・位置・実量、op5とop6の受理時点を突合。初期担当の期限を通常受付と共有。却下された最終資料は元の課金量と終端位置を要求し、成功明細に加えない。未完の試行や失効を成功と認めず、交代前の実績を次の試行へ移さない。復元時の比較は署名認証や完全再実行、債権確定の代用にしない。対象は `retained_witness_binds_both_materials_and_exact_selected_signature_before_advancing`、`retained_attempts_span_prover_changes_and_share_the_original_work_budget`、`retained_exact_frame_reopens_the_packet_before_finish_and_rejects_missing_or_changed_bytes`、`rejected_frame_keeps_its_charge_without_a_receipt_and_expiry_keeps_the_retired_origin`、`only_a_real_expiry_changes_the_live_attempt_at_the_original_cutoff`。
- ecc883a72e。CourtPaymentAuditV3で保存下限ブロックに発生した給付・裁定・返金を共有待ち行から一度ずつ控除し、後続の実coinbaseに突合。下限自体が先端の場合も検査。対象は `checkpoint_credits_share_one_queue_budget_and_cannot_use_the_parent_drain`、`a_first_on_the_checkpoint_must_still_cover_its_delivery_and_never_exposes_full_totals`、`exact_funded_import_requires_the_named_endpoint_and_no_rewound_child`。
- f899a274f9。起動時に原本不足で中断した停止記録の保存を、次の選択更新を待たず既存監視から再試行。旧発行元の実プロセッサ、選択世代、取込状態と保存要求を再確認。停止解除の権限は付与しない。対象は `stopped_monitor_retries_only_the_existing_fault_intent_without_a_new_virtual_commit`、`only_local_unfinished_fault_intents_share_the_bounded_notice_scan`。

9f9c1426ceからRust 23ファイル +1209/−101、新規回帰12件。DB・wire・署名形式は維持。構文確認はLLMarket Rust 1063・Python 116・TOML 7・lock 1・JSON 3・proto参照一式、復旧枝Rust 26、Studio 867deaeはRust 30・TS/TSX 30。既存AGENTS.md差分を保全。合成APIは共通予算不足で11件とも最終プレビューのみ。

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は新契約の署名目録・閉鎖・再提示・Fullの通常受付、R06系5件は保存下限前のFirst実入金・既払帰属と保管者別の全期間履行・失権、R05系2件は独立配布・承認・既払原本・審査済み再計算と原因別の解除が残る。RFC-0010 §11.1で未割当のwire・domainを作らず、既存r1に新たな支払経路を開かない。通常市場のnative署名・報酬直接付与を維持。EVM非搭載ノードの有償PQ登録は選択枝の占有確認が必要で、非搭載一巡は未達。①が型検査、ビルド、[対象回帰・全46行](t13-recovery-closure-drill.md#funds235)、R19・R63・R66を判定。公開発効・署名・支出・配備・pushなし。

<a id="handoff236"></a>
## 第236回　EVMを使わない市場と復元検査

通常市場のM01〜M04・S12・C03・R27は静的確認済み。moe3_order.rs の authenticated_first_payer_key がML-DSA-87を確認し、position_fill.rs は対象契約で成熟・責任解除・内部購入後に登録済み受取先へ直接加算する。利用者のEVM口座、Gas、ブリッジ、Falcon登録、中間移転は不要。旧Bond残高と独立のD07を維持。kaspadの既定はevmを搭載。consensus/src/consensus/mod.rs で非搭載時のnative PQ登録・隔離有償Falconを拒否し、paid_native_pq.rs は選択枝のEVMアドレス占有検査の発効予定を要求する。非搭載ノードによる有償全工程は未達。

- 995866da29・bb13c663d7。起動、保存点送出、取込の共通検査で既存のCase履歴から転送量と保持量を消し込み、各試行の原本に残す容量を照合。別保存のP行をResult、役務契約、規則、選択点、投票順、実際に一致したFinishの履歴に照合。後の資料支払は確定点を動かさない。署名と祖先の認証は従来の選択履歴再生で行う。対象は `retained_usage_reconciles_signed_frames_and_complete_source_bodies`、`retained_usage_preserves_record_room_across_charged_rejection_and_retry`、`retained_p_pin_follows_the_matched_finish_not_a_later_payment`、`retained_votes_follow_finish_draw_and_previous_carrier_within_selected_tip`。
- 3987b14902。GC2の退役済みFirst出力と裁定に残る入力の再出現を復元時に拒否。現残高から入金額や履行を推定しない。対象は `retired_first_uses_only_output_zero_and_an_actually_disclosed_input`、`retired_first_deposit_is_absent_on_both_sides_of_virtual_acceptance`。
- 4a9444d4fc。選択中の再予約の原本を支払済みでも維持し、再編後のwriterが照合。対象は `reopened_replacement_keeps_its_original_intent_until_the_reservation_itself_is_detached`。

ba5f654015からRust 17ファイル +578/−69。LLMarket Rust 1065、Python 116、TOML 7、lock 1、JSON 3、復旧枝Rust 26、Studio 867deae Rust 30、TS/TSX 30とmessages.protoの構文確認。合成API9件は予算不足でプレビューのみ。AGENTS.mdの既存変更を保全。

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は新契約の署名目録・閉鎖・再提示・Full受付、R06系5件は保存下限前の実入金・既払帰属と提供者別の全期間履行・失権、R05系2件は独立配布・承認・既払原本・審査済み再計算と原因別解除が残る。①が型検査、ビルド、[対象回帰と全46項目](t13-recovery-closure-drill.md#funds236)、R19・R63・R66を判定。公開署名、資金操作、配備、push、公開発効なし。

<a id="handoff237"></a>
## 第237回　復元時の署名と本人上限、役務残高の共通検査

- 536f6331eb・48922c9e04。復元時にWitnessの受付順と担当を再構成し、記録と署名付き提出量を全試行で当初の本人枠から差し引く。P認証票は上限付きの既存読取を再利用し、元の作業単価で検査量を確保して物理票ごとに署名を照合する。検査片は課金棄却でも試行開始時のPanel鍵を使う。名簿・祖先・担保・演算結果は引き続き選択履歴の認証を要する。新規は `assigned_submission_bytes_stay_with_the_opening_even_after_retirement`、`assigned_retry_consumes_remaining_record_and_signed_packet_allowance`、`retained_packet_rechecks_the_opening_key_and_signature_even_without_a_receipt`。既存は `p_terminal_case_requires_its_exact_result_scope_and_liability`、`replay_uses_the_witness_predecessor_on_both_sides_of_a_role_change`、`retained_exact_frame_reopens_the_packet_before_finish_and_rejects_missing_or_changed_bytes`、`rejected_frame_keeps_its_charge_without_a_receipt_and_expiry_keeps_the_retired_origin`。
- aa01499fbf・842da8b974。GC2のFirstは裁定の有無を問わず寄与取引から元入力を照合する。T13で通常のFirstは採択基準点より後にあり、配信用保存点の前進とは別に原履歴を保持する。解放後も未公開の不成功案件はOriginalの親まで戻す。通常の役務残高を導出する際は既存の正規partと受取先・保管按分・返金の再計算を使い、重複する按分を削除。不成功の検査でも同じ照合済み残高とDepositAtCutを使い、途中・解放後の別計算と保管者数分の繰返しを削除。新規は `retired_first_recovers_only_the_dedicated_input_at_the_committed_contributor_position`、`released_unpublished_failure_rewinds_the_original_edge_without_opening_the_floor`、`native_failure_keeps_the_storage_share_even_when_an_extra_refund_would_balance`。既存は `retired_first_uses_only_output_zero_and_an_actually_disclosed_input`、`dedicated_service_cannot_appear_again_as_general_refund_or_payment`、`failure_requires_exact_prior_drains_and_preserves_unproved_storage_at_source`、`publication_miss_during_g14_upload_carries_only_the_remaining_deposit`。
- 0ded7e6bb0。独立審査と復帰で期間途中の当初予約を未払の原本と照合。新規は `reviewed_reservations_reopen_the_original_unpaid_state_only_on_retained_edges`、既存は `only_retained_intermediate_signatures_need_an_additional_reader_and_missing_history_holds`。

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件はRFC-0010 §11.1の明示適用、交代順と直前席を拘束する署名目録、再提示・閉鎖・Fullの通常受付が残る。r1に新規権限を付与しない。R06系5件は保管者別の全期間履行、失権・供給障害の認証原本、外部原資と未発行枠を含む同時精算が残る。GC2CRT03のPublish・First・Nextだけで失権を認定しない。R05系2件は独立配布・承認・既払原本と審査済み再計算の接続、原因別の解除が残る。

f6d2ccfd17からRust 21ファイル +665/−238。構文確認はLLMarket Rust 1065、Python 116、TOML 7、lock 1、JSON 3、messages.protoと参照先、復旧枝Rust 26、Studio 867deae Rust 30・TS/TSX 30。AGENTS.mdの既存差分を保全。[合成API](t13-recovery-closure-api.md)は共通予算の予約不足で9件ともプレビューのみ。①は型検査、ビルド、[回帰・全46項目](t13-recovery-closure-drill.md#funds237)、R19・R63・R66を別判定する。native市場と既存EVMの条件は維持。公開署名・資金操作・配備・push・発効なし。

<a id="handoff238"></a>
## 第238回　EVMを使わない通常市場と精算の復元

通常市場のM01〜M04・S12・C03・R27は静的確認。moe3_order.rs の authenticated_first_payer_key と position_fill.rs の wallet_position を維持。対象契約では登録済み報酬受取先に直接付与できる。利用者側のEVM口座、Gas、ブリッジ、Falcon登録、中間Transferは不要。旧契約の残高を維持。kaspad既定はevm搭載。consensus/src/consensus/mod.rs はEVM非搭載時のnative PQ登録・隔離有償Falcon設定を拒否する。既存の選択枝でのアドレス占有検査を維持し、非搭載ノードでの有償一巡は未達。

- de79040780。資料要求の本文と本人・署名を一緒に読み、保存時点の退役フラグに依存せず要求より前の最後のProverか元名簿の選出席で検査。選択済みBondと元の作業量上限を使用。再起動・スナップショット出入の共通検査で照合。同DAAのP判定との厳密な前後と当時の資本は元の処理順で検査する。対象は `retained_request_incumbent_follows_transaction_order_even_after_retirement`、`retained_request_checks_the_literal_principal_range_and_signature`、`p_terminal_case_requires_its_exact_result_scope_and_liability`。
- fdfb713538。C口の部分支払と撤回・復元で実績から既払を控除し、他の役務分を留保。対象は `case_partial_debit_cannot_spend_beyond_the_earned_prefix`、`case_partial_allowance_excludes_prior_payments_and_preserves_other_services`、`case_payment_reopens_the_same_pre_event_head_on_attach_and_detach`。
- 6377e5f96e。保管原本が保存下限以前でも下限後の裁定から親へ戻り、実支出と消込を照合。対象は `released_ruling_reopens_after_pruned_original_even_without_a_retained_filing`。
- 313014a051。復旧時に旧枝の共通部分の実読を再計算へ渡し、世代変更・欠落時に停止を維持。対象は `displaced_payment_recomputation_uses_native_rows_through_the_exact_join_only`、`detached_export_replays_shared_native_drains_and_empty_edges_without_external_locks`。

2eb86b2c20からRust 15ファイル +524/−78、新規回帰6件。静的確認はLLMarket Rust 1066、Python 116、TOML 7、lock 1、JSON 3、messages.protoと参照先、復旧枝Rust 26、Studio 867deae Rust 30・TS/TSX 30。既存AGENTS.mdを保全。[合成API](t13-recovery-closure-api.md)は共通予算の予約不足で8件ともプレビューのみ。

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は新規交代目録、非供給役務の給付、閉鎖・Full等、R06系5件は保存下限前の実入金、提供者別の全期間履行・失権等、R05系2件は独立配布・承認・審査済み再計算と原因別解除等が残る。未割当のwireや権限は追加せず、保管料は留保。①は型検査、ビルド、[回帰・全46行](t13-recovery-closure-drill.md#funds238)、R19・R63・R66を別判定する。公開署名・支出・発効・配備・pushなし。

<a id="handoff239"></a>
## 第239回　Caseの実取引、原見積と登録鍵

- 4f2608002d。取引全体を再確保せず、通常の入力・出力のハッシュ処理でC口のop9・12のIDを再計算する。保存前と先行記録、再起動・同期の復元で照合。署名、sigop数、massは従来通り非coinbase IDの外で検査。対象は `test_transaction_hashing`、`retained_transaction_recomputes_each_input_output_and_change_before_trusting_cached_id`、`assigned_op9_journal_survives_reopen_and_allows_append`、`assigned_op12_journal_recomputes_change_even_when_the_record_head_is_fresh`。
- 98955e43c6。元のP候補を一度走査し、実選出の全席を登録原本に結合。worker鍵、運営者、登録時期と物理票の署名鍵を照合し、資料要求者にも同じ表を使用。資格と担保額の可変部分は元時点の通常実行で判定。対象は `retained_p_reopens_physical_registrations_once_even_after_retirement`、`p_terminal_case_requires_its_exact_result_scope_and_liability`。
- b3f29f8785。受付と復元が元の資料量、全試行と保管期限に対応する見積、feeとcapitalの下限を共有。未要求分も残す。対象は `retained_case_reprices_each_leg_and_protects_unrequested_catalog_after_partial_debit`。
- e337f979b2。Cの選択位置・既払とJの初回登録・現R2を照合。J初回の旧ペアが両方回収済みなら従来の復元を維持し、Fullは原本再取得まで保留。対象は `selected_case_rotation_and_full_reject_equal_value_capital_debits_and_late_cursors`、`case_payment_reopens_the_same_pre_event_head_on_attach_and_detach`、`full_preflight_requires_the_selected_join_coin_and_literal_registered_unlock`、`retained_join_rotation_checks_the_current_coin_and_original_refund_tail_independently`。
- cb960f67c6。保存下限以前のFirst本文が残るとき、専用入力の署名と額、退役した元入力の再出現を検査。署名だけで実在と手数料額を補わない。対象は `retained_first_signature_binds_the_dedicated_amount_without_assuming_the_fee_coin`、`archived_first_only_skips_its_own_pruned_contributor_and_retries_other_reads`。
- 7bc2b77068。復旧後の支払が全件済みでも直前の確定世代と同一選択点の3つの実行結果を照合。対象は `fully_settled_recovery_still_needs_the_committed_writer_but_no_historical_lock_read`、`writer_continuity_uses_only_the_immediate_committed_confirmation`。

247fae4354からRust 24ファイル +842/−147、新規回帰8件。静的確認はLLMarket Rust 1068、Python 116、TOML 7、lock 1、JSON 3、messages.protoと参照先、復旧枝Rust 26、Studio 867deae Rust 30・TS/TSX 30。既存AGENTS.mdを保全。[合成API](t13-recovery-closure-api.md)は共通予算の予約不足で8件ともプレビューのみ。

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は署名済み交代目録・役務別再提示、閉鎖とFull通常受付、R06系5件は保存下限前の実入金・既払帰属と保管者別の全期間履行・失権、R05系2件は独立配布・承認・既払原本、審査済み再計算・原因別解除等が残る。旧契約に未採択の権限を追加せず、通常市場・既存EVMの条件を維持。①が型検査、ビルド、[対象回帰・全46行](t13-recovery-closure-drill.md#funds239)、R19・R63・R66を判定する。公開署名・支出・配備・push・発効なし。

<a id="handoff240"></a>
## 第240回　EVMを使わない売買、資料費と旧裁定の復元

M01〜M04・S12・C03・R27は静的確認。通常市場は `moe3_order.rs` の先頭native入力のML-DSA-87と `position_fill.rs` のwallet_positionを使用。対象契約の成熟・責任解除・内部購入後は受取先へ直接加算する。①の確認対象は `direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart`、`selected_orders_reserve_cancel_close_and_replay`、`funded_refund_waits_at_the_cap_then_pays_once_and_reverts`。

kaspad既定はevm搭載。非搭載時は `kaspad/src/daemon.rs` が発効予定を拒否する。一方、隔離有償の登録は `kaspad/src/bin/misaka-rfc12-private-node.rs` の引数、`consensus/core/src/config/paid_native_pq.rs` の発効下限、`consensus/src/consensus/mod.rs` の選択枝のアドレス占有確認でEVMを要求する。`native_only_build_requires_an_unscheduled_evm_lane_in_resolved_parameters` と `paid_pq_trials_require_the_original_occupancy_and_recovery_floors_before_pinning` を併用。EVM非搭載での全有償一巡は未達。D07と従来の起動条件を維持。

- 7687c734db。op227会計照会のSDK共通読取で目録の総数と単位番号を検査し、元料金の各費目、保管資本、継続額を広幅整数で再計算。個別範囲はノードが元要求を検査する。`source_reader_bounds_the_ordinal_and_rebuilds_the_coin_from_distinct_rate_classes`。
- 68f1efa01c。選択Caseの再生時に受理済み試行と実記録量、給付と保留、保管元本を照合。閉鎖時にも元見積を使用。`case_costs_require_the_exact_records_and_checked_relations_of_accepted_attempts`、`case_close_distinguishes_paid_source_pending_and_measured_work_at_the_fee_boundary`。
- f1d013e826。旧裁定の一括給付を専用キューと後続の実coinbaseまで逆順に復元。`pre_fence_recovery_follows_its_own_vesting_and_physical_drain_even_after_expiry`、`expired_finder_income_requires_the_budget_tick_and_a_later_selected_coinbase`、`rooted_finder_payment_keeps_its_claim_and_material_hold_through_actual_drain_and_expiry`。
- d2e8973858。保管原本と既払の読取に必要な審査済み設定を事前照合。`recovery_resolves_both_reviewed_readers_before_opening_the_record_or_recomputing`、`original_review_requires_every_retained_cause_and_both_operator_pins_and_never_releases`。

40be7b89c3からRust 12ファイル +675/−45、新規回帰5件。構文確認はLLMarket Rust 1069、Python 116、TOML 7、lock 1、JSON 3、messages.proto及び参照先、復旧枝Rust 26、Studio 867deae Rust 30とTS/TSX 30。既存AGENTS.mdを保全。[合成入力8件](t13-recovery-closure-api.md)は予算の予約不足でプレビューのみ。新しい支払権、台帳、wire変更なし。

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は署名済み交代目録・再提示・閉鎖とFull通常受付、R06系5件は保存下限前の入金・既払帰属と提供者別の全期間履行・失権・全原資精算、R05系2件は独立審査原本と再計算・原因別解除などが残る。①が型検査・ビルド・回帰実行、[全46行とTB1追加6群](t13-recovery-closure-drill.md#funds240)、R19・R63・R66を判定。公開署名、実資金操作、配備、push、公開発効なし。

<a id="handoff241"></a>
## 第241回　原資の受理順と署名前の支払候補

- 7ccd254c3f。通常受付・保存・選択履歴の部分再生・撤回・再適用で、BindResultの両journal、資料要求・初回応答、Witness・検査票・CoverageとCase更新を同じ受理順で検査。受付と復元が資料量と費目の検査を共用する。各headから全Case本文を反復走査していた検査を、各記録の書込範囲と全体の行数を照合する処理へ変更。対象は `selected_source_prefix_needs_the_whole_case_step_and_one_native_position`、`replayed_relation_requires_its_own_packet_coverage_case_and_head`、`case_material_census_rejects_unowned_heads_and_shifted_checkpoint_ends`、`bind_result_rejects_a_different_payer_or_either_poster_coin_at_registration`。
- 0ee4e85380。op227の未払初回応答をSDKとCLIの `--payment-candidate` へ接続した。GC2は既存市場の順序検査を共用し、同じページの受理序数、搬送ブロック内index、署名込み取引hashと実本文を照合。非GC2は自ノードの観測に限定。未署名op12と外部手数料用の別入力、元scriptの継続を区別する。自動列挙、R2の準備、署名・送信・無人支払の一巡は未接続。対象は `candidate_preserves_the_distinct_carrier_and_acceptance_ordinal_of_the_first_response`、`source_candidate_fixes_the_live_continuation_and_uses_only_external_fee_change`、`source_page_requires_the_original_gc2_extension_and_unique_ids`、`source_holds_do_not_emit_payment_amounts_or_take_signing_parameters`。
- 364528ffdc・351302e9d6。GC2回収を再適用する直前と撤回で担保を戻した直後に役務ポインタとlot、登録・Claim・TB1・QF1・P2・kernelの予約を照合。再生途中の派生索引を使わず、原本から確認できる拘束の下限だけを適用。受付時の全検査を維持。対象は `recovery_uses_journaled_exposure_at_the_slash_on_redo_and_undo`、`recovery_requires_the_claim_pointer_only_for_a_complete_registered_debit`、`recovery_reopens_kernel_reservations_at_the_debit_and_never_counts_unreadable_rows_as_free`。
- e83442e349。独立復旧で既払の再計算結果を元承認、支払原本と切替時点の選択世代へ結び付けた。対象は `switch_requires_the_recomputed_current_export_and_the_same_authorized_cause_record`。承認表は空のまま。採択済みの根拠がない解除を許さない。

61025df96cからRust 21ファイル +1258/−139、新規回帰9件。既存の署名・wire・DB形式を維持。静的確認はLLMarket Rust 1073、Python 116、TOML 7、lock 1、JSON 3、messages.protoと参照先、復旧枝Rust 26、Studio 867deae Rust 30とTS/TSX 30。既存のAGENTS.md変更を保全。[合成入力8件](t13-recovery-closure-api.md)は共通予算の予約不足で未送信。

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は新版の交代署名、再提示、閉鎖とFull通常受付、R06系5件は下限前のFirst実入金、外部原資とlotの対応、提供者別全期間履行・失権・全額精算、R05系2件は実原本と審査済み読取・再計算器、独立承認、原因別解除などが残る。EVM非搭載ノードでの有償PQ登録条件は変更なし。①は型検査、ビルド、[対象回帰・全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds241)、R19・R63・R66を判定。公開署名・実資金操作・配備・push・公開発効なし。

<a id="handoff242"></a>
## 第242回　Resultからの未払選択とR2再開

- d7a9f897bb・beaa04dc78。op227のオプション照会 `positive-source-next-unpaid-v2` をSDKとCLIの `--next-unpaid` に接続。選択Caseと実支払を一度再生し、既存の応答索引を作業量の上限内で走査。未払いのうち受理順が最初のものを選ぶ。実拘束と選択・取込世代を再確認。SDKの候補作成ではop3とop4の搬送原本を再取得し、元の要求IDと範囲を照合。要求の重複は債権を増やさない。残件なしの応答は保管・返金の許可を意味しない。対象は `next_first_response_tracks_accepted_order_payment_and_detach_at_equal_daa`、`accepted_request_and_response_use_the_same_original_even_when_ranges_overlap`、`discovery_separates_empty_from_missing_and_rejects_another_result_or_paid_unit`、`discover_unpaid_unit_by_result_excludes_manual_selection_and_keeps_empty_read_only`。
- ceb8ecc0ad・8f20893f4b。SDKのnative-rpcで既存のpositive-contractを共用。PaymentCandidateのprepare_case_relayとreopen_case_relay、CaseRelayPlanのcheck_registrationで元契約と実継続UTXO、二つの署名対象、実op14、手数料と原期限を再照合する。登録用の署名は外部から供給される。元Open、資金・認可・保管の行、実入金からの支払列と費用原本は現在呼出元が提供する。RPCだけでの自動取得、署名・送信、無人支払の一巡は未接続。対象は `case_r2_uses_the_exact_spend_id_and_second_output_after_each_debit`、`case_relay_cutoff_preserves_the_original_refund_window_after_margin`、`accepted_r2_can_resume_after_registration_closes_but_never_after_the_spend_cutoff`。
- ac1f48c09c。T13新規のGC2CRT03ではprofile.validate、registration.check_profileと保存登録の再読、Carrier::from_selectedとdocket/historyの順序検査により、Firstの搬送と受理はともにbootstrapより後。carrier_floor_v1が採択起点を保持する。下限以前のFirst実入金を新規の未実装条件に含めた前回までの判定を訂正。旧履歴の読取互換を保ち、新規の通常復元では放棄分も含め元本と普通手数料の実入力を別々に照合。対象は `court_admission_and_reopen_require_release_after_bootstrap_even_at_equal_clocks`、`retired_first_uses_the_committed_fee_input_of_its_distinct_contributor`、`first_fee_cannot_reappear_with_ordinary_change_in_a_virtual_update`、`carrier_floor_preserves_older_service_and_reopens_post_adoption_events_across_gc_cycles`、`carrier_floor_rejects_lost_prefix_and_stops_before_changing_a_budget_page`。
- 867c1dd688。独立復旧で最初の孤立ブロックの払出列を共有親の未払キューから再構成。以降の非選択履歴には独立原本が必要。承認表は空のまま。対象は `displaced_payments_require_the_complete_selected_parent_queue_even_with_no_shared_edges`。

8ca69ac86f以降のRust差分は23ファイル +1363/−122、回帰11件追加。新しい通貨台帳・DB形式・署名形式なし。静的確認はLLMarket Rust 1074、Python 116、TOML 8、lock 1、JSON 3、messages.protoと参照先、復旧枝Rust 26、Studio 867deae Rust 30とTS/TSX 30。AGENTS.mdの既存差分は保全。[合成入力8件](t13-recovery-closure-api.md)は共通予約額に届かず未送信。

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は交代の署名目録・再提示・閉鎖・Fullの通常受付と原本取得、R06系5件は外部原資とlotの対応・提供者別全期間履行・失権・全額精算、R05系2件は独立配布・承認原本・審査済みの読取器と再計算器・原因別解除が残る。未採択の権限とEVM非搭載時の起動条件は変更なし。①が型検査、ビルド、[対象回帰・全46行とTB1追加6群](t13-recovery-closure-drill.md#funds242)、R19・R63・R66を判定。公開発効、署名、資金操作、配備、pushなし。

<a id="handoff243"></a>
## 第243回　EVMなしの到達点とC口精算原本

通常市場のM01〜M04・S12・C03・R27は静的確認済み。moe3_orderのaccepted_for_marketは先頭入力のML-DSA-87を確認する。新契約の採掘報酬は自然受賞、成熟、必要な責任解除、内部購入成立後に登録先のwallet_positionへ直接加算。中間Transfer・追加口座・Falcon登録・EVM Gas・ブリッジを通常売買に要求しない。旧残高とD07の認可条件を保全。

EVM非搭載の有償チェーンは起動段階に制約がある。consensus/src/consensus/mod.rsはnative PQ登録に選択枝のEVMアドレス占有確認を要求し、consensus/core/src/config/paid_native_pq.rsもEVM発効予定なしを拒否。設定だけで空きとみなさない。T13新規Genesisは未承認。自然受賞から売却代金の再利用、再編・再起動・両IBDまでの非搭載一巡は未実証。

- a93270beed・ece9654969。op227の運用者向け positive-source-relay-inputs-v2 で既存のOpen、登録・費用原本、受理済みop12の順序を取得。SDKのprepare_selected_case_relayとreopen_selected_case_relayでop9の両署名と支払履歴を照合。512 KiB単位、総量64 MiB上限。選択枝・取込世代の変更や本文欠落で保留。対象は `relay_pages_keep_the_exact_crossing_and_refuse_oversized_open_lengths`、`case_archive_checks_the_paid_transaction_count_order_and_end_without_equating_units`、`relay_pages_require_the_same_publication_pending_coin_and_exact_suffix`、`relay_archive_keeps_only_later_literal_carriers_on_the_same_clock`、`selected_r2_heap_retains_transactions_and_only_reuses_decode_scratch`、`selected_r2_counts_batched_receipts_separately_from_prior_spends`。外部手数料入力の選定と現物確認、無人署名・提出は未完。
- 8e16716d25。P2席に対するGC2の実回収とpool解放を分け、撤回・再適用でlotと残責任を照合。対象は `selected_p2_slot_keeps_its_exact_lot_until_the_separate_pool_release`。
- e6136f52af。独立復旧の原本と後継支払を共有親の次回払出列で照合。対象は `recovery_export_and_successor_must_agree_on_the_selected_parents_next_drain_only`。

e623360c2e以降のRust差分は19ファイル +1410/−32、回帰8件追加。通貨台帳、DB、署名形式は維持。静的確認はLLMarket Rust 1078、Python 116、TOML 8、lock 1、JSON 3、messages.protoと参照先、復旧枝Rust 26、Studio 867deae Rust 30とTS/TSX 30。既存AGENTS.md差分は保全。[合成入力8件](t13-recovery-closure-api.md)は共通予算の予約不足で未送信。

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は交代の署名目録・再提示・閉鎖・Full通常受付、R06系5件は外部原資とlotの対応・提供者別全期間履行・失権・全額精算、R05系2件は独立原本配布・審査済みの読取と再計算・独立承認と原因別解除が残る。①は型検査、ビルド、[対象回帰・全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds243)、R19・R63・R66を判定。公開発効、署名、資金操作、配備、pushなし。

<a id="handoff244"></a>
## 第244回　C口の外部手数料、P2解放履歴と保存中断時の原本復旧

- b813dd82a4・616d16d045。op227の運用者向け positive-source-fee-coin-v2 で、未払Caseと同じ選択親、取込世代、受理履歴、仮想UTXOを再照合。既存のpopulate_selected_fundingからA・C・J、Bond、TB1、GC2、審査、Job、市場の拘束とburnを確認。未成熟coinbaseと未確定払出しを除外。取得不能を別の候補が使える根拠にしない。SDKは元の署名形式でサイズ、支払者、手数料、釣銭を見積もり、準備前後に同じ現物を照合する。対象は `source_fee_requires_native_value_and_the_full_unanchored_coinbase_age`、`source_fee_never_borrows_reserved_principal_or_the_amount_owed_as_burn`、`source_fee_exclusion_and_unavailable_are_distinct_and_pin_the_full_publication`、`case_fee_selection_binds_the_sponsor_and_excludes_both_case_points_and_immature_coins`、`case_fee_recheck_requires_the_whole_selected_entry_and_literal_spend`、`case_fee_quote_rejects_dust_change_or_unsigned_only_pricing_without_raising_the_fee`。
- 57717f5672・3832b86da0。CLIは元支払者の別UTXOを選び、元の返金期限に必要な保管余裕を加え、登録・入金の両期限を現行規則内で制限。再開は元の入力と登録に固定する。SDKとmempoolの最低手数料・少額出力計算を共通化し、乗算を広幅化。料率、署名形式、市場例外とDB形式は維持。対象は `source_fee_preview_requires_a_finite_cap_or_the_original_coin_and_never_both`、`payer_relay_window_keeps_the_original_refund_and_bounds_both_admission_clocks`、`relay_costs_preserve_the_signed_native_dust_boundary_and_full_width_fee_cap`。
- 7dfbec8a54。C1後に不利裁定を受けたP2の署名済み席を、再適用後・撤回前に元登録、lot、役務ポインタと共同残高の解放差分に照合。対象は `archived_release_returns_only_the_signers_uncollected_principal_to_shared_capacity`、`exhausted_signed_position_unlinks_without_releasing_a_transferred_g14_lot_twice`。
- 79d99c886e。独立復旧の起動時審査で、保存意図だけ残る場合や部分書込みの場合も選択済みCourt障害原本を補完。承認済みの内容と一致しない場合は保留。停止を解除しない。対象は `cold_fault_reacquisition_requires_the_pinned_original_and_unchanged_predecessor_intent`、`cold_fault_completion_waits_for_the_selected_receipts_own_acceptance_block`。

0f5c042cdb以降はRust 25ファイル +1713/−130、追加回帰13件。静的確認はLLMarket Rust 1086、Python 116、TOML 8、lock 1、JSON 3、messages.protoと参照先、復旧枝Rust 26、Studio 867deae Rust 30とTS/TSX 30。AGENTS.mdの既存変更を保全。[合成入力8件](t13-recovery-closure-api.md)は予約額不足で未送信。EVM非搭載の有償PQ登録には引き続き[第243回](#handoff243)の制約がある。通常売買にEVM口座やGasは要求しない。

[99行](t13-implementation-finish92.md)の判定は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は交代の署名目録・再提示・閉鎖・Full通常受付と無人署名・提出、R06系5件は外部原資とlotの対応・提供者別全期間履行・失権・全額精算、R05系2件は独立原本と承認、審査済みの読取・再計算器と原因別解除が残る。①は型検査、ビルド、[対象回帰・全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds244)、R19・R63・R66を判定。署名・実資金操作・配備・push・公開発効なし。

<a id="handoff245"></a>
## 第245回　C口登録と部分払い、旧First原資の保護と通知復元

通常の市場は native ML-DSA-87 と所有者別POSITIONを使う。moe3_order.rs の authenticated_first_payer_key、moe3_award/position_fill.rs の wallet_position を維持。対象契約は自然受賞・成熟・責任解除・内部購入後に登録済みWalletへ直接付与。利用者側のEVM口座、Gas、ブリッジ、中間Transferは不要。旧Bond残高は旧契約のまま。EVM非搭載ビルドでは consensus/src/consensus/mod.rs の native PQ登録・有償Falcon起動条件と config/paid_native_pq.rs の選択枝の占有検査が残る。非搭載の有償一巡は未達。

- edd2519ddb。既存の手数料選定と元C口を再使用。登録総額と保管料の上限を分離。対象は `case_registration_excludes_case_bond_and_both_spend_inputs_and_keeps_change`、`case_registration_charges_metadata_once_and_checks_the_signed_mass_and_exact_cap`、`case_registration_verifies_only_the_exact_all_unlock_and_storage_commitment`。
- 779d80fc85。op227の運用者用投影に指定継続出力の両行不在を示すタグ2を追加。既存0と1を維持。対象は `only_two_absent_rows_at_the_requested_pending_point_mean_vacant`、`relay_vacancy_requires_an_explicit_lookup_of_the_exact_continuation`、既存の `relay_pages_require_the_same_publication_pending_coin_and_exact_suffix`。
- 3959f41c83。支払者の承認1件に対し共有予約簿と既存署名journalを使用。登録の目的署名とFull用署名を部分払いに流用しない。登録と部分払いを各1回まで送信し、受理の判定は署名済み原本で行う。対象は `partial_case_debit_and_ordinary_fee_both_require_all_for_the_exact_two_entries`、`selected_case_carrier_requires_saved_unlock_and_mass_even_with_the_same_id`、`case_stage_is_single_use_across_journal_rollback_and_fee_replacement`、`case_delivery_needs_both_submit_and_payer_but_reconciliation_needs_neither`、`case_packet_roundtrip_preserves_mass_and_rejects_trailing_bytes`、既存の `source_fee_preview_requires_a_finite_cap_or_the_original_coin_and_never_both`。
- 9dfd81bfb4。供給者の応答2入力を両方のOriginal受付で旧世代の実支出に照合。対象は `original_response_pair_reopens_retired_first_funding_and_keeps_unspent_change`。
- 34c663458c。通知保存中断時の既払原本を元の観測枝から再取得。対象は `partial_notice_header_reopens_the_saved_branch_and_its_paid_root_with_a_different_hosts_body`。

2c374558a8以降のRustは23ファイル +1616/−84。新しい通貨台帳・DB・署名形式は追加なし。LLMarket Rust 1090、Python 116、TOML 8、lock 1、JSON 3、messages.proto、復旧枝Rust 26、Studio 867deae Rust 30、TS/TSX 30を静的確認。既存AGENTS.md差分は保全。[合成入力8件](t13-recovery-closure-api.md)は共通予約不足で未送信。

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は署名済み交代目録・再提示・閉鎖・Full通常受付・常駐役務での承認供給、R06系5件は外部原資とlot、提供者別全期間の保管原本・失権・全額精算、R05系2件は独立原本配布・審査済み読取と再計算・独立承認と原因別解除が残る。①が型検査・ビルド・[対象回帰、全46行とTB1追加6群](t13-recovery-closure-drill.md#funds245)、R19・R63・R66を判定。公開発効・署名実行・資金操作・配備・pushなし。

<a id="handoff246"></a>
## 第246回　C口の複数単位精算、別Claimの原資保護と旧版通知の再取得

- adbb8436c6。承認済み支払IDから選択済み登録を直接指定し、再開時に必要な履歴の予約を2回分から1回分に削減。IDが未知の場合の2回分は維持。保存した同意、登録入力、署名済み原本と登録総額上限を照合。対象は `case_resume_links_the_exact_consent_registration_and_two_payment_inputs`、`pinned_case_resume_uses_one_projection_where_a_cold_search_needs_two`、`exact_case_resume_checks_the_recorded_gross_including_the_metadata_debit`。
- 32a78d337c。隔離有償CLIの source-payment --series が承認済みの複数単位を通常の未払探索から選ぶ。共有予約簿と既存の署名journalを再使用し、同じ選択親の全既払原本を再確認して次の入力を決定。選択済み支払の再読で重複していた会計取得をSDKの再確認に集約。外部釣銭とCの継続額を区別。対象は `case_series_caps_cover_every_unit_and_the_gross_registration_fee_once`、`case_series_recomputes_every_continuation_without_counting_external_change`、`case_series_rejects_overlapping_requests_and_any_shared_external_coin`、`case_series_prefix_requires_distinct_first_units_on_one_virtual_generation_and_import`、`case_series_reopens_the_frozen_window_and_refuses_an_outbox_rollback` と既存の `case_delivery_needs_both_submit_and_payer_but_reconciliation_needs_neither`。
- b928a52d58。通常選択と再生の全Claim更新後、別Claimの応答枠に残る入力での支払を全復元と同様に排除。対象は `a_material_debit_cannot_leave_an_older_foreign_response_pair_funded_on_the_same_edge`。
- 6da7bbb87e。中断した通知を観測時のDAAに対応する旧上限で読み、元の契約と照合する。受信設定を一意に決められず元の観測枝も未保存の場合は、元の永続記録と独立承認の双方が同じ原本に一致するまで保留。対象は `interrupted_notice_selects_historical_limits_only_for_a_local_or_doubly_pinned_branch`。

bdd4eb61ac以降はRust 11ファイル +1240/−101。ローカル承認の入力を追加。台帳、合意wire、署名形式とDBは維持。LLMarket Rust 1091、Python 116、TOML 8、lock 1、JSON 3、messages.proto、復旧枝Rust 26、Studio 867deae Rust 30、TS/TSX 30を静的確認。既存AGENTS.md差分は保全。[合成入力8件](t13-recovery-closure-api.md)は予算予約不足で未送信。

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は署名済み交代目録・再提示・閉鎖・Full通常受付と常駐役務への承認供給が残る。現行r1には新版の目録・終了専用枠がなく、未割当のwire・domainを新設しない。R06系5件は外部原資とlot、保管者別全期間の原本・失権・全額精算、R05系2件は独立配布原本・審査済みの読取器と再計算器・独立承認と原因別解除が残る。EVM非搭載時のPQ登録・Falcon起動条件は維持。①が型検査・ビルド・[対象回帰、全46行とTB1追加6群](t13-recovery-closure-drill.md#funds246)、R19・R63・R66を判定。署名・資金操作・公開発効・配備・pushは未実施。

<a id="handoff247"></a>
## 第247回　EVMを使わない売買とノード起動の境界

通常利用者についてM01〜M04・S12・C03・R27の7行は静的確認。moe3_order.rs の accepted_for_market はnativeの本人入力をML-DSA-87で認証する。moe3_award/position_fill.rs の destination と account は対象契約の元JobとFinalで確定した受取先を wallet_position に使う。自然受賞、成熟・責任解除、内部購入後に直接加算する。旧契約はBond別のまま。売却には本人入力と手数料・nonceが必要。EVM口座、Gas、ブリッジ、Falcon事前登録、中間Transferは不要。

EVM非搭載ノードによる有償一巡は未達。kaspad/src/daemon.rs は非搭載時の発効予定を拒否する。consensus/core/src/config/paid_native_pq.rs は有償PQ登録にその予定を要求し、consensus/src/consensus/mod.rs も選択枝の占有検査を欠くnative PQ登録と有償Falcon起動を拒否する。RFC-0001 §10.3の既存所有者保護とD07は維持した。①は `native_only_build_requires_an_unscheduled_evm_lane_in_resolved_parameters`、`paid_pq_trials_require_the_original_occupancy_and_recovery_floors_before_pinning` と `direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas` を別々に判定する。

- R01系　f187070318 はCaseの受付、再生、支払前の共通検査で元の提出上限と記録・署名込みフレームを照合。担当別の上限と全員の累計を区別し、交代後の旧担当の失敗提出も含める。新しい保存行はない。`late_retired_frames_stay_in_the_original_submission_limit_after_handover`。
- R01系　03e73cda29 はCLI単発・連続の追跡で、同じ選択親でも世代やimportの変化を元の観測と照合。送信の成否が不明なら再送しない。`case_follow_reopens_only_a_changed_publication_of_the_same_unit`、`case_follow_never_treats_a_scope_or_deadline_error_as_a_pending_receipt`。資料種別が異なる同一番号の連続支払は現行CLIの単位番号による重複拒否が残る。旧予約の消費済み権限を再生成しない照合が必要。
- R06系　5d7a1c8a59 はGC2CRT03の応答担保について、選択・履歴復元とundo前、redo後に実元本の予約・解除を照合。他役務での相殺を拒否。`selected_supplier_moves_exact_principal_even_when_other_roles_share_the_source`。
- R05・R17　2a5b1e1144 は連続する復旧で共有する区間を、どちらから開いても支払原本と突合。分岐以後の別支払は維持する。`consecutive_recoveries_reconcile_the_previous_export_from_the_shared_pin_in_both_directions`。

246ebd752d以降Rust 6ファイル +502/−51、追加回帰5件。LLMarket Rust 1091、Python 116、TOML 8、lock 1、JSON 3、messages.protoと参照先、復旧枝Rust 26、Studio 867deae Rust 30とTS/TSX 30を静的確認。既存のAGENTS.md差分を保全。[合成入力8件](t13-recovery-closure-api.md)は予約額不足で未送信。

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部入力待ち2。R01系9件は新契約の交代署名目録・再提示・閉鎖・Full通常受付等、R06系5件は外部原資とlot、提供者別の全期間履行・失権・全額精算、R05系2件は実配布原本・審査済み読取器と再計算器・独立承認と原因別解除が未完。①が型検査・ビルド・[対象回帰と同一会期の46行、TB1追加6群](t13-recovery-closure-drill.md#funds247)、R19・R63・R66を判定する。公開発効、署名・実資金操作、配備、pushなし。

<a id="handoff248"></a>
## 第248回　資料ごとの支払、保存下限後の精算と旧世代の復旧設定

- R01系　47e3823447・68a7094147・6a21c7b0f1。SDKが選択されたop3、op4、G14の実資料から種類・由来・単位を照合する。未払いと支払済みの読取を共有した。以前は要求IDと長さだけでは同一範囲内の別単位を区別できなかった。受理済みJobとクラス、prefill、全資料の確定は従来のnative再生が担う。CLIの候補・単発・連続の承認にはscopeを保持する。新規は単位番号だけの旧予約と旧5段階を一つの排他予約で保護し、各資料の実入力・署名・送信は既存の共有予約簿とjournalで個別に一度だけ消費する。旧形式は旧キー・旧権限を維持する。旧形式で既に押さえた番号は別種を含め新形式から取得できない。合意wire、RPC、DB、署名形式に変更なし。
- R06系　8bc8461a38。published_by_floor から include_funded_suffix を呼び、下限後の不成功・支払固定について、巻戻し前の子状態で原資、資料、提供者別の留保を再照合する。下限以前の不成功を再計上しない。
- R05・R17　fb68a88f4e。現行の復旧と旧原本を使う inherited_external が同じ ReplaySettings で実設定と各世代の検査器を照合する。起点・発効範囲・設定の不一致は再計算前に保留する。

①が実行する追加回帰は次の8件。[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds248)と、R19の独立監査、R63とR66の実測を別に判定する。

- `source_scope_preserves_the_first_delivery_after_the_debit_and_excludes_reservations`
- `source_scope_separates_equal_ordinals_and_matches_the_literal_response_request`
- `case_delivery_reopens_the_same_inventory_leaf_and_preserves_flat_unit_zero`
- `original_case_grant_and_any_old_stage_exclude_scoped_reenrollment`
- `typed_case_payments_share_only_the_legacy_exclusion_across_restarts`
- `case_series_separates_distinct_sources_but_never_uses_an_overlapping_range_twice`
- `funded_floor_keeps_only_the_later_lock_and_its_provider_inventory`
- `archived_payment_replay_rechecks_the_installed_schedule_and_predecessor_even_on_a_pinned_file`

d377fae6a1以降Rust 16ファイル +783/−94。静的確認はLLMarket Rust 1093・Python 116・TOML 8・lock 1・JSON 3、messages.protoと参照先、旧復旧枝Rust 26、Studio 867deae Rust 30・TS/TSX 30。既存のAGENTS.md差分はそのまま。[合成入力8件](t13-recovery-closure-api.md)は共通予約額不足で未送信。型検査・ビルド・実行は①が担当。公開発効・署名・資金操作・配備・pushは未実施。

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は交代の署名目録、再提示、閉鎖、Full通常受付など、R06系5件は保存下限前の実入金・既払額、保管者別全期間履行と帰責・失権・全額精算、R05系2件は配布原本・審査済み読取器と再計算器・独立承認・原因別解除が残る。EVM非搭載での有償チェーン起動は[第247回](#handoff247)と同じ制約が残る。

<a id="handoff249"></a>
## 第249回　EVM利用の境界と過去の支払検査

M01〜M04・S12・C03・R27は静的確認。moe3_order.rs の accepted_for_market は本人の先頭入力をML-DSA-87で認証する。新契約は自然受賞、経済成熟、責任解除、内部購入後にposition_fill.rsで登録済みpayout_payloadのwallet_positionへ直接加算する。旧Bond別残高は保全。通常の売買に市場専用口座・Falcon事前登録・EVM口座・Gas・ブリッジ・中間Transferは不要。本人入力・手数料・nonceは必要。

EVM非搭載の有償一巡は未達。kaspad/src/daemon.rsは非搭載時に発効予定を拒否し、consensus/core/src/config/paid_native_pq.rsは有償PQの登録に発効予定を要求する。consensus/src/consensus/mod.rsも非搭載でnative PQ登録・有償Falconを拒否。RFC-0001 §10.3とD07の既存所有者保護を維持。①は `native_only_build_requires_an_unscheduled_evm_lane_in_resolved_parameters`、`paid_pq_trials_require_the_original_occupancy_and_recovery_floors_before_pinning`、`direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas` を別々に判定する。

- 1439f788be　SDK・CLIが資料別の既払を元の供給、選択済みop12、保存済みop14の署名と継続出力で再照合。op227に過去の登録受付位置がないため登録の選択履歴と費用はnative再生が担う。新規 `scoped_case_receipt_keeps_the_original_debit_and_payer_after_another_continuation`、拡張 `partial_case_debit_and_ordinary_fee_both_require_all_for_the_exact_two_entries`。
- e37d954fc3　GC2の裁定前のPublish・Nextを含めて入力の消費を復元。新規 `retired_publish_and_next_reopen_each_ordinary_input_once_even_without_a_ruling`、拡張 `a_continuation_cannot_hide_an_unrecorded_second_fee_source`。
- b3b8c2bc22　旧世代の支払原本で補正点、確認済み地点、保護地点、末端の順序を照合。新規 `archived_payment_heads_must_fit_the_original_edges_even_after_the_export_is_detached`。

047b3f69f8からRust 15ファイル +451/−75。LLMarket Rust 1093・Python 116・TOML 8・lock 1・JSON 3、messages.proto、旧復旧枝Rust 26、Studio 867deae Rust 30・TS/TSX 30の構文確認済み。合成入力8件は予約額不足で未送信、採用なし。型検査・ビルド・実行、[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds249)は①。R19独立監査・R63資源実測・R66性能検証を保留。

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部待ち2。R01系9件は署名済み交代目録・再提示・閉鎖・Full通常受付、R06系5件は保存下限前の実入金・既払額、提供者別全期間履行・失権・全額精算、R05系2件は実配布・審査済み読取器と再計算器・独立承認・原因別解除が残る。r1の空要求を新しい全額精算の認可として扱わない。

<a id="handoff250"></a>
## 第250回　未使用A口の返金額と継続拘束額

- R01系　ca0342839d・22347b25fb。poster_return_dues_v2を見積と実支出で共有。OpenからCancel又はExpireまでの全frameを既存の履歴検査で読み、本人の未使用A口と一回消費印を照合。check_populated_debit_v2をUTXO受理、native書込と未使用返金の履歴再生で共有する。新たな台帳、署名、wire、発効条件は追加していない。
- R01系　34e070b001。SDKのcommitted_assignment_refund_quoteとUnix CLIの `misaka palw assignment-refund-quote --assignment <ID>` がop243の選択親と確定ヘッダーを照合。親の状態と先端の時計を別掲する。現在の未使用UTXO、先端自身の支出、署名原本をこの見積だけで確認できない。署名、送信、全額精算の権限はない。
- R06系　9f8846d8d8。retained_suppliersでOriginalが下限以前でも、下限後の要求・応答と参照料の実入力を次の選択位置で照合する。
- R05・R17　f0e51577d7。初回adoptで旧OBSERVEDの有効性を当時の原期限で確認する。切替時UTCの逆転・不明で旧記録を上書きしない。

①が実行する新規回帰6件と拡張1件は[全46項目・TB1追加6群の手順](t13-recovery-closure-drill.md#funds250)と併用する。

- `unused_refund_reopens_the_exact_populated_coin_and_external_fee_before_posting`
- `unused_quote_cannot_skip_an_earlier_join_or_payment_before_the_close`
- `assignment_refund_clock_uses_the_header_that_committed_the_selected_parent`
- `assignment_refund_quote_requires_one_exact_id_and_has_no_payment_controls`
- `released_material_reopens_only_the_retained_reply_and_its_charged_reference`
- `first_handoff_cannot_erase_a_missing_expired_or_future_predecessor_observation`
- 拡張 `expired_poster_refund_replays_both_legs_and_the_same_selected_cursor`

0ba9836a22からRust 16ファイル +623/−32。LLMarket Rust 1095・Python 116・TOML 8・lock 1・JSON 3、messages.proto、旧復旧枝Rust 26、Studio 867deae Rust 30・TS/TSX 30の構文を確認。合成入力8件は共通予約額不足で未送信・採用なし。型検査、ビルド、回帰実行は①。公開操作なし。

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は署名済み交代目録・再提示・閉鎖・Full通常受付、R06系5件は下限以前の実入金・既払額と各提供者の全期間履行・失権・全額精算、R05系2件は実配布原本・審査済み読取器と再計算器・独立承認・原因別解除を残す。R19独立監査・R63資源実測・R66性能検証は①の別判定。EVM非搭載での有償起動は[第249回](#handoff249)の制約を維持。

<a id="handoff251"></a>
## 第251回　未使用A口の返金案とEVM非搭載の境界

通常市場のM01〜M04・S12・C03・R27は静的確認済み。本人のML-DSA-87先頭入力と既存のnonceで操作し、対象契約の報酬は成熟・責任解除・内部購入後に登録先のwallet_positionへ加算する。旧Bond別残高を維持。利用者のEVM口座・Gas・ブリッジは不要。EVM非搭載の有償一巡は未達。daemon.rsの発効予定拒否とpaid_native_pq.rsの発効下限、consensus/mod.rsの既存所有者保護を維持。[第249回](#handoff249)の起動と市場の回帰を併用する。

- R01系　89b43e36c8・a62eb73b30。SDKとUnix CLIでop243の親とop246の実入力を区別し、本人の別入力指定時に未署名op12と後継R2条件を作成。C口の手数料・釣銭・選択履歴・後継条件の処理を共用し、既存の共通精算検査で本人返金と継続出力を照合。Openの元位置と出力、取消双方の署名又は失効本文、元登録と既存の後継登録の本文を再読する。全交代履歴の認証、登録料の実支出、署名・送信、Full受付を代替しない。
- R06系　8d13a20175。GC2の保存下限での資料要求・応答・参照料と消費済み入力を照合。下限以前の実入金を推定しない。
- R05・R17　dc0aa134c0。停止審査中の同世代の配布競合を再開前に記録し、一時的な復旧で消さない。

①の[対象手順と全46項目](t13-recovery-closure-drill.md#funds251)。新規8件、末尾は拡張1件。

- `assignment_coin_observation_distinguishes_absence_from_incomplete_reads`
- `assignment_coin_compares_exact_original_owner_amount_clock_and_kind`
- `assignment_coin_requires_exact_tip_and_ordered_complete_virtual_batch`
- `assignment_draft_requires_an_explicit_fee_coin_amount_and_metadata_cap_together`
- `poster_draft_keeps_one_close_receipt_and_rebinds_the_successor_to_fee_change`
- `selected_child_retires_both_material_inputs_but_not_tip_debits_or_change`
- `material_response_on_the_floor_needs_its_selected_child_and_exact_paid_pair`
- `stopped_review_keeps_a_transient_distribution_conflict_between_daily_reads`
- `expired_poster_refund_replays_both_legs_and_the_same_selected_cursor`

b27014aef0以降Rust 20ファイル +1203/−129。構文確認はLLMarket Rust 1097、Python 116、TOML 8、lock 1、JSON 3、messages.proto、旧復旧枝Rust 26、Studio 867deae Rust 30・TS/TSX 30。APIは予約額不足で合成入力8件を未送信、採用なし。型検査・ビルド・回帰実行・実機判定は①。

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部待ち2。R01系9件は交代署名目録・再提示・閉鎖・Full通常受付、R06系5件は下限前の実入金・既払額と提供者別の全期間履行・失権・全額精算、R05系2件は実配布・審査済み読取器と再計算器・独立承認・原因別解除を残す。R19・R63・R66は①が独立監査・資源・性能を別判定する。

<a id="handoff252"></a>
## 第252回　後継登録料、初回返金の選択確認と復旧

- R01系　5640b60fc7・52fcf7bae4。既存C口のop14総額・署名検査、op12両入力のALL照合、nativeの登録枠走査と支払履歴検査をA口にも使用。CLIで第三入力を指定したときだけ登録総額・釣銭と返金取引を合わせた手数料を追加表示。SDKは保存済み登録と選択された実取引から再開し、初回返金後の実取引、継続拘束、各返金脚、消費印を再照合。A・Cともに見積時のstorage massを別に保持。古い一回消費IDの呼出し2箇所を現行のdue.obligationに同期。
- R01系　c8983e1d6a。J口の交代で元の物理上限と単価から構成できない請求総額を拒否する。実作業量の原本は引き続き必要。
- R06系　c52b11a28b。First・同一受理内の原資作成・資料費・coinbaseの欠落本文を同一IDの保持原本から再取得。破損・別キー欠落・資源不足の扱いと受理順・署名・実支出検査を維持。
- R05・R17　d3112c4683。停止解除時と再編時の再計算に先立ち、直前の独立復旧原本が長い場合も共通履歴の次の支払列を照合する。

[①の対象手順と全46行](t13-recovery-closure-drill.md#funds252)。新規回帰は次の5件。

- `assignment_registration_quote_requires_the_refund_and_a_bounded_third_input`
- `poster_registration_prices_three_distinct_coins_and_resumes_only_the_literal_paid_carrier`
- `join_admission_respects_both_physical_caps_without_iterating_them`
- `missing_first_body_reopens_only_its_exact_retained_source_and_preserves_retry`
- `shorter_recovery_replays_the_predecessor_drain_after_the_exact_shared_prefix`

変更対象の既存回帰も併用する。

- `expired_poster_refund_replays_both_legs_and_the_same_selected_cursor`
- `fee_suffix_and_successor_cannot_reuse_either_end_of_a_rotated_cursor`
- `personal_rotation_limits_count_pending_by_prover_and_keep_expired_continuations_charged`
- `partial_case_debit_and_ordinary_fee_both_require_all_for_the_exact_two_entries`
- `admission_invoice_is_bounded_by_the_original_tariff_body_and_individual_fee_leg`
- `assignment_utxo_debit_requires_matching_rooted_settlement`

e9b9506c7b以降Rust 21ファイル +1011/−126。構文確認はLLMarket Rust 1098・Python 116・TOML 8・lock 1・JSON 3、messages.proto、旧復旧枝Rust 26、Studio 867deae Rust 30・TS/TSX 30。合成APIは共通予約額不足で8件未送信、採用なし。型検査・ビルド・実動・R19独立監査・R63資源・R66性能は①。

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部待ち2。CLIは見積のみ。消費済み登録入力の生成DAAとcoinbase属性は保全原本に依存。SDKの照合結果は当該選択枝の初回部分返金に限り、最終確定、全額精算や自動再送の権限を与えない。R01系9件は署名済み交代目録・再提示・閉鎖・Full通常受付、R06系5件は保存下限前の実入金と既払額・提供者別の全期間履行・失権・全額精算、R05系2件は独立配布・承認・審査済み読取器と再計算器・原因別解除を残す。EVM非搭載の有償起動は[第249回](#handoff249)の制約を維持。

<a id="handoff253"></a>

## 第253回　EVM利用の境界、A口の返金再照合と復旧

市場のM01〜M04・S12・C03・R27は静的確認済み。moe3_order.rsのaccepted_for_marketは先頭入力のML-DSA-87を使用。moe3_award/position_fill.rsは対象契約の成熟済み内部購入を登録済み受取先のwallet_positionへ直接反映。市場専用口座、Falcon登録、中間Transfer、EVM Gas、ブリッジは通常売買に不要。旧契約とD07は別扱い。consensus/src/consensus/mod.rsのnative PQ登録と有償FalconはEVMの占有確認を要求し、consensus/core/src/config/paid_native_pq.rsも発効予定なしを拒否する。EVM非搭載の同構成は起動不可。未取得を空きと解釈しない。自然受賞から代金再利用・両IBDまでの一巡は未実証。

- b480d65ac7。再起動後、misaka palw assignment-refund-quote --assignment <ID> --paid-txid <txid> でA口初回の協調返金を読取専用で照合する。SDKのselected_assignment_refund_receiptは現在のRefund行から受理位置を特定し、op14の1入力とop12の2入力をFull履歴から取得。署名を含む本文、受理順、旧登録と後継の両同意、実額と手数料、支払直前と直後のop243の根、返金各行と一回消費、継続出力を照合する。登録総費用はmetadataを含み一度だけ加算。保存した登録から再開する際も実入力の生成DAAとcoinbase属性を照合する。履歴欠落、同一ブロックで親に必要な閉鎖がない場合、取得可能なDAA範囲外、選択枝・世代変更では確定・未払の推定や再送をしない。対象は `refund_history_requires_complete_spent_inputs_and_the_exact_signed_carrier`、`selected_refund_prices_only_the_external_difference_and_rejects_missing_or_excess_capital`、`selected_assignment_receipt_cannot_mix_a_paid_id_with_a_fresh_spend_or_submission`。
- 6a1c6a57c0。A/Jの部分支出から次回支出・閉鎖まで認可と拘束の原本を比較。消費済み両行の一括回収を認め、片欠落・差替え・再出現を拒否。対象は `closure_reopens_both_relay_rows_across_partial_debits_and_allows_only_complete_collection`。
- 25febfc7a9。GC2の受理した入力をPaidCasesの準備済み履行原本と照合してから支払キューへ渡す。Firstの特別預託とPublish/Nextの通常入力を区別。対象は `prepared_receipts_match_the_exact_populated_first_and_continuation_before_enqueue`、`paid_refutation_reopens_the_locked_first_input_and_the_ordinary_continuation`。
- 8765db62cf。保持範囲内のV1未決拘束も元の受理ブロック・取引・DAAで照合し、同じ選択位置の一覧を世代間で比較。撤回済み・範囲前は新規照会の対象外。対象は `retained_v1_locks_require_the_exact_selected_acceptance_and_skip_orphaned_and_older_rows`、`overlapping_recovery_snapshots_must_retain_the_same_v1_inventory`、`only_retained_intermediate_signatures_need_an_additional_reader_and_missing_history_holds`。

f7f88e1940からRust 17ファイル +878/−191、回帰7件追加。既存の支払前検査と履歴再生を共有し、台帳・wire・DB・署名形式は追加なし。99行は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は交代の署名済み有限目録、再提示、閉鎖とFullの通常受付、R06系5件は提供者別の全期間履行と回収・失権・精算、R05・R17は審査済み読取器と再計算器、独立承認と原因別解除が残る。①は型検査、ビルド、回帰実行と[全46行・TB1追加6群](t13-recovery-closure-drill.md#funds253)、R19独立監査・R63資源実測・R66性能を担当。

累積構文検査はLLMarket Rust 1099、Python 116、TOML 8、lock 1、JSON 3、proto 1、復旧枝Rust 26、Studio Rust 30、TS 19、TSX 11。Studio専用枝867deaeは変更なし。差分検査、LLMarket 348a9547dc・Studio 44faee8ea8への仮マージは競合なし。既存のAGENTS.md変更を保全。[合成入力8件](t13-recovery-closure-api.md)は予約額不足でプレビューのみ。公開操作・実資金操作・配備・pushなし。

<a id="handoff254"></a>

## 第254回　受理票と支払原本を復元する範囲

- 3fe054d496。positive_assignment_archiveの通常再読、restoredの再起動・取込、snapshotの送出で元の料金表、数量、A/J合算の当初作業上限を共有。実際の復元処理の費用は別計数。AdmissionSourceで直前のOpen/Joinと受理票の署名対象の入力・手数料・受理時の時計・正規長を比較する。Jはretained_join_fee_limit_v2で元の同意と署名に一致する個人原資の初期feeを取得。残高や未決額を代用しない。送信側は直前の境界と計数のみを保持し、再起動・取込は逆読で照合後に順読する。終了検査はAと各Jの受付直後の物理ordinalにある同一取引の受理票を要求。重複する支払権を作らない。
- 新規Openの受付は未完。RFC-0010 §11.1は未割当のwire番号・署名domainを指定しない。現行(2,1)のOpenとop13から将来の有限目録、直前席、次の交代番号に対する同意は導けない。first_archiveは旧版を拒否し、新版の正規呼出元は未接続。署名対象と搬送の割当後、受理原本の作成・最終確認期間の全片再提示、取消後の確認行を含む未消費履歴、閉鎖からFullへ進める。旧版の取消・返金条件は変更なし。
- 35d0be8393。gc2_court_restore_selectedのretained_suppliersで下限より前の資料請求・応答と有償参照取引が残るとき、元の予約、受理時計、本人署名、担当と請求額を再照合。正規欠落と一時失敗・破損を区別し、後続の支払へ加算しない。受理した子とUTXO差分なしに支払完了や未提供を推定しない。
- 34f8d88bc5。trust/review/payments/replayのreplay_protected_prefixで最後の共通親の支払キューと同じ読取からV1・V2の選択中の未決・既払全行を照合し、切り離された未決行だけ旧原本から元の順序で復元する。再計算で不一致・余剰・欠落を拒否。

①の対象回帰は次のとおり。

- R01系は `original_tariff_and_work_follow_all_metadata_receipts_in_either_replay_direction`、`snapshot_and_reverse_walk_pair_admissions_with_only_the_immediate_populated_operation`、`retained_join_reopens_original_consent_signature_and_position_with_or_without_case`、`retention_reopens_exact_typed_receipt_and_pays_only_unsettled_units`。
- R06系は `archived_material_fees_reopen_the_original_reservation_and_exact_turn_kind`、`released_material_reopens_only_the_retained_reply_and_its_charged_reference`、`material_response_on_the_floor_needs_its_selected_child_and_exact_paid_pair`。
- R05・R17は `displaced_recomputation_reopens_paid_and_pending_rows_at_the_join_and_retains_only_the_detached_tail`、`displaced_payments_require_the_complete_selected_parent_queue_even_with_no_shared_edges`。

e594715807からRust 16ファイル +662/−114、回帰4件追加。新規台帳・DB・署名・wire変更なし。実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は上記新版、R06系5件は提供者別全期間の履行・回収・失権・全額精算、R05系2件は独立承認表・審査済み読取器と再計算器・原因別解除を残す。①が型検査、ビルド、実行、[全46行とTB1追加6群](t13-recovery-closure-drill.md#funds254)、R19独立監査・R63資源実測・R66性能を別判定。

累積構文検査はLLMarket Rust 1099、Python 116、TOML 8、lock 1、JSON 3、proto 1、復旧枝Rust 26、Studio Rust 30、TS 19、TSX 11。Studio専用枝867deaeは変更なし。差分検査、LLMarket 348a9547dc・Studio 44faee8ea8への仮マージは競合なし。AGENTS.mdの既存変更を保全。[合成入力8件](t13-recovery-closure-api.md)は共通予約額不足でプレビューのみ。公開操作・実資金操作・配備・pushなし。

<a id="handoff255"></a>
## 第255回　EVM利用の境界と返金の原本

市場のM01〜M04・S12・C03・R27は静的確認。通常売買はmoe3_order.rsのaccepted_for_marketで本人の先頭入力をML-DSA-87認証。新契約は自然受賞・成熟・責任解除・内部購入後にposition_fill.rsで登録先のwallet_positionへ直接加算する。利用者のEVM口座・Gas・ブリッジ・市場用Falcon登録と中間移転は不要。旧Bond別残高は維持。EVM非搭載の有償PQ構成は未達。daemon.rsは非搭載時にEVM発効予定を拒否し、paid_native_pq.rsは占有確認のため発効予定を要求。consensus/mod.rsでもnative PQ登録・有償Falconを拒否する。D07の既存所有者保護を維持。[第249回](#handoff249)の起動回帰と直接付与回帰を分ける。

- 009647610e。Assignment journalの出力と逆順復元で未消費Aの本人返金を元の取消・失効と突合。支出は異なる後続取引に限る。二内訳は同一決定・同一支出に限定。使用後の報酬と返金は根付き行の時系列検査を共用。旧契約の署名と原資・金額・onceの検査を継続。①は `unused_refund_requires_the_selected_earlier_close_in_both_directions`、`worker_and_failed_case_refunds_need_a_decision_between_binding_and_debit`、拡張した `retained_refund_has_one_literal_decision_and_cannot_hide_a_second_input_or_orphan_row` を確認。
- e02cb4a9ef。SDKで必要額ちょうどのop14登録を復元。保存プランから登録と返金を照合するときはFullの実入力を再読。CLIでは取得済みの両取引を再利用。①は `exact_registration_charge_has_no_change_but_a_refund_cannot_omit_its_outputs`、`resumed_poster_payment_reopens_the_registration_and_both_payment_inputs_after_selection_changes` で釣銭なしと必須出力欠落を区別。実入力が取得できない場合は保留。
- a5301c2bdd。GC2の保管解除後に残る元の応答枠を再読。①は `released_empty_turn_requires_the_original_slot_and_a_later_same_daa_reply` で原期限と同一DAAの前後を照合。保存範囲外の欠落から帰責を推定しない。
- 5d5c489409。復旧中に別枝で再受理したV1未決依頼を元取引・時計と照合。①は `cold_recovery_opens_a_reaccepted_v1_obligation_on_the_replacement_branch_only`、`recovered_v1_writer_reopens_only_the_new_acceptance_after_a_branch_change` で起動時と次の更新時の原本不足・改変を拒否することを確認。

df7f621247からRust 13ファイル +584/−71、回帰7件追加。DB・署名・wire変更なし。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は署名済み交代目録・再提示・閉鎖・Full通常受付、R06系5件は保存下限前の実支出と既払、提供者別全期間履行・失権・全額精算、R05系2件は配布原本、審査済み読取器・再計算器、独立承認と原因別解除が残る。①が型検査・ビルド・実行、[全46行とTB1追加6群](t13-recovery-closure-drill.md#funds255)、R19独立監査・R63資源実測・R66性能を別判定する。

累積構文検査はLLMarket Rust 1099、Python 116、TOML 8、lock 1、JSON 3、proto 1、復旧枝Rust 26、Studio Rust 30、TS 19、TSX 11。Studio専用枝867deaeは変更なし。差分検査、LLMarket 348a9547dc・Studio 44faee8ea8への仮マージで競合なし。既存のAGENTS.md変更は保全。[合成入力8件](t13-recovery-closure-api.md)は予算不足でプレビューのみ。公開操作・実資金操作・配備・pushなし。

<a id="handoff256"></a>
## 第256回　支払前からのCase照合と実際の資料費

- bf915c8234。通常受付と履歴でop9の完全な正規本文を共用し、二度目の署名付き本文の復号を削除。支払がなくてもAssignment journal出力・逆順読取でUseを必要とし、Result、Case、A・C原資、署名原本を比較する。交代と部分支払はUseとの選択順を共用し、同じ取引内の順序付けと取消・失効後の交代を拒否する。本人署名の検証は既存の実行経路に残す。①は `retained_bind_reopens_the_original_literal_and_signatures_after_both_cursors_move`、`no_payment_can_substitute_for_bind_or_reopen_a_closed_join_slot`、`retained_join_reopens_original_consent_signature_and_position_with_or_without_case`、`restored_join_requires_exact_carrier_and_the_signed_side_of_the_case_boundary` を確認。
- d4475a965b。SDKで資料別のC口支払のFull入力を取得し、拘束原資と外部手数料の所有者、両ALL署名、継続、釣銭、保管massを再計算。CLIは実手数料が承認額と異なる場合に保留。資料指定なしの旧照会は維持。op14登録の実支出は本体で確認し、今回のSDK照合はop12のみ。①は `scoped_case_reopens_spent_debit_and_sponsor_with_exact_fee_or_change`、`case_series_reopens_the_frozen_window_and_refuses_an_outbox_rollback` を確認。
- 96fd20f4ea。GC2の資料費・参照料に再利用する釣銭を同一Claimの保存範囲内で生成・支出の両辺と照合。①は `reused_reference_change_requires_its_exact_creation_and_later_physical_debit`、`material_tip_reuse_keeps_the_prior_gross_required_without_claiming_a_tip_spend` で出力番号と時点を確認。先端で消費が未確定の入力を区別する。
- d609110db2。復旧の支払審査後も審査したexportと位置・原時計・内部root・実行commitmentを確認。①は `inherited_payments_require_the_reviewed_export_execution_even_at_the_same_tip`、`recovery_reader_does_not_retain_partial_or_repeated_observations` で同じ先端の実行相違と読取途中の結果を拒否することを確認。

28352bb30dからRust 22ファイル +894/−151、回帰7件追加。DB・署名・wire変更なし。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は署名済み交代目録・再提示・閉鎖・Full通常受付、R06系5件は保存下限前やClaim間の実支出・全期間履行・失権・全額精算、R05系2件は実原本・独立承認・審査済み読取器と再計算器・原因別解除が残る。EVM非搭載時の有償PQ起動条件は[第255回](#handoff255)と同じ。型検査・ビルド・回帰実行・[46行とTB1追加6群](t13-recovery-closure-drill.md#funds256)・R19独立監査・R63資源実測・R66性能は①の担当。

累積構文検査はLLMarket Rust 1099、Python 116、TOML 8、lock 1、JSON 3、proto 1、復旧枝Rust 26、Studio Rust 30、TS 19、TSX 11。Studio専用枝867deaeは変更なし。差分検査、LLMarket 348a9547dc・Studio 44faee8ea8への仮マージで競合なし。既存のAGENTS.md変更は保全。[合成入力8件](t13-recovery-closure-api.md)は共通予約額不足でプレビューのみ。公開操作・実資金操作・配備・pushなし。

<a id="handoff257"></a>
## 第257回　EVMを使わない市場と精算履歴

M01〜M04・S12・C03・R27は静的確認済み。moe3_order.rs の accepted_for_market は本人の先頭入力をML-DSA-87で認証。新契約は自然受賞・経済成熟・責任解除・内部購入後に position_fill.rs から登録済み受取先の wallet_position へ直接加算する。通常の売買に市場専用の鍵・Falcon登録・EVM口座・Gas・ブリッジ・中間Transferは不要。①は `direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas` と `wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart` の後、[同一会期の一巡](t13-recovery-closure-drill.md#funds257)を確認。未実証。

EVM非搭載での有償PQ起動は未達。kaspad/src/daemon.rs は非搭載時にEVM発効予定を拒否。consensus/core/src/config/paid_native_pq.rs は既存所有者の占有確認のため同予定を要求し、consensus/src/consensus/mod.rs は非搭載時のnative PQ登録・有償Falconを拒否する。未取得を空きとみなさず、[第249回の起動回帰](#handoff249)とD07を維持。

- 08defe02ef。既存の物理順の走査で唯一の取消・失効を取得。旧初回返金、交代、A・Jの既払検査で原本・入力・署名対象の読取りを共用。全額精算では決定の前後で原資不変、以後の返金原本一致、交代時の本人と旧責任を照合。①は `unused_decision_survives_service_debits_and_later_retention_on_one_daa`、`unused_close_does_not_move_capital_or_replace_the_original_source`、`projected_joins_follow_numeric_frames_including_retired_roles_on_a_clock_plateau`、`bound_case_projection_requires_the_exact_use_frame_across_post_bind_joins` を確認。r1の初回返金条件は維持。現行の check_row はr1のみ許可し、拡張契約のFull通常受付は未接続。
- e0a04f1f3d。第256回のBindResult原本4行を読むコールバックをFnMutへ修正。①は `retained_bind_reopens_the_original_literal_and_signatures_after_both_cursors_move` を型検査とともに確認。
- bbb558d592。SDKがC口のop14登録をop12前の選択済み履歴・実入力・署名・釣銭・保管料と照合。CLI資料別承認で本人負担と二つの上限を確認。①は `case_paid_registration_reopens_the_actual_fee_coin_without_repricing`、`case_series_reopens_the_frozen_window_and_refuses_an_outbox_rollback` で不一致・欠落時の保留を確認。
- fa30d768c3。GC2全体復元で異なるClaim間の資料費・参照料の釣銭を照合。①は `different_claims_share_one_material_change_even_when_read_in_reverse`、`archived_material_change_checks_owner_and_creation_range_without_a_new_drain` で逆順走査と実際の生成順、二重消費を区別する。

f0bf9f75afからRust 25ファイル +973/−209、回帰5件追加。DB・署名形式・wire変更なし。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部待ち2。R01系9件は署名済み交代目録、再提示、Full通常受付、SDKで末尾以外の閉鎖照合、R06系5件は単一Claim照会と保存下限前の原本、提供者別の全期間履行・失権・全額精算、R05・R17は実原本・独立承認・審査済み読取器と再計算器・原因別解除を残す。型検査・ビルド・回帰実行・実動、R19独立監査・R63資源実測・R66性能は①が担当。

累積構文検査はLLMarket Rust 1100、Python 116、TOML 8、lock 1、JSON 3、proto 1、復旧枝Rust 26、Studio Rust 30、TS 19、TSX 11。Studio 867deaeは変更なし。差分検査、LLMarket 348a9547dc・Studio 44faee8への仮マージで競合なし。既存のAGENTS.md差分は保全。[合成入力8件](t13-recovery-closure-api.md)は予約額不足でプレビューのみ。公開操作・実資金操作・配備・pushなし。

<a id="handoff258"></a>
## 第258回　役務交代の復元と支払後の照合

- 6bb77709fa。Case再読と旧初回返金でop13直後の履歴、旧担当の退任、新担当の署名・役務と最初のJ拘束を照合。後続の交代や支払後の状態を代用できない。DB再読とsnapshot出力は既存の役務・本人勘定を数え、支払ゼロも含め全Joinを元の上限で照合。原本比較には既存の所有者検査を使い、署名の正当性は元の検証処理で確認する。①は `archived_joins_reopen_every_unpaid_role_and_lease_in_both_directions` と `join_archive_preserves_the_original_lease_after_retirement_and_rejects_repriced_service` を確認。
- 4e2212a545・6bb77709fa。SDKが最新の選択履歴に残るAの取消・失効と直後の初回返金を支払前後の履歴と比較。後続支出や保管記録で再送を許可しない。追加記録の親取引判定をSDK・本体・snapshotで共用。CLIの既払照会に閉鎖受領票と確認範囲を表示。op243で得られないPC2ACTRL全体の再計算は本体の再生が担当。①は `original_poster_receipt_survives_a_later_debit_without_enabling_a_second_first_return`、`later_storage_record_is_neither_the_original_close_nor_a_new_refund_authority`、`poster_history_refuses_incomplete_or_replaced_close_and_payment_frames` を確認。
- 0c0cb71ba8。GC2復元は応答に使われない当番の釣銭も保存範囲の実生成と照合する。①は `funded_turn_requires_the_original_change_even_without_a_later_response`、`quiet_turns_do_not_spend_or_reassign_retained_or_archived_response_change` で所有者・生成時点・原額の相違と重複消費を確認。
- b6da940470。隔離復旧時に確かめたV1の再受理原本をwriterに継承。①は `reopened_v1_obligation_tracks_its_replacement_across_writer_cuts`、`displaced_export_keeps_pending_locks_only_on_the_replayed_prefix_and_allows_later_payment` で再編時の維持・撤回・別受理と原本欠落時の停止を確認する。

0d7f8888bcからRust 22ファイル +904/−61、回帰7件追加。新規台帳・wire・署名形式・DB変更なし。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は署名済み交代目録・最終再提示・Full通常受付が残る。RFC-0010 §11.1の未割当番号・domainは作らず、旧r1の原本から拡張権限を生成しない。R06系5件は保存下限前の実支出、単一Claim照会、全期間の提供者別履行・失権・全額精算。R05・R17は実原本、審査済み読取器・再計算器、独立配布と承認、原因別解除を残す。①は型検査・ビルド・回帰実行・[46行とTB1追加6群](t13-recovery-closure-drill.md#funds258)、R19独立監査・R63資源実測・R66性能を別判定。

構文検査はLLMarket Rust 1102、Python 116、TOML 8、lock 1、JSON 3、proto 1、復旧枝Rust 26、Studio Rust 30、TS 19、TSX 11。Studio 867deaeは変更なし。差分検査、LLMarket 348a9547dc・Studio 44faee8への仮マージで競合なし。既存のAGENTS.md変更を保全。[合成入力8件](t13-recovery-closure-api.md)は予約額不足でプレビューのみ。公開操作、実資金操作、配備、pushなし。

<a id="handoff259"></a>
## 第259回　EVMを利用しない市場と支払履歴の照合

M01〜M04・S12・C03・R27は静的確認済み。moe3_order.rs の accepted_for_market が先頭入力をML-DSA-87で認証。position_fill.rs は新契約の登録済み報酬先へ直接付与。EVM口座・Gas・ブリッジ・市場用のFalcon登録・中間Transferを利用者に求めない。本人入力、通常の手数料・nonce、旧契約は維持。①は `direct_fills_share_one_wallet_preserve_old_bonds_and_replay_exact_deltas`、`wallet_target_reopens_the_selected_original_job_pin_and_final_after_restart`、`native_last_round_partial_fifo_restart_and_boundary_reorg`、`tx06_native_two_market_suffix_reverts_prices_allowance_nonce_and_payout` と[同一会期の一巡](t13-recovery-closure-drill.md#funds259)を確認。未実証。

EVM非搭載時の有償PQ起動は未達。daemon.rs は非搭載時にEVM発効予定を拒否し、paid_native_pq.rs は有償構成に所有者占有照会用の同予定を要求。consensus/mod.rs も非搭載での有償Falcon・native PQ登録を拒否する。既存所有者の不在を推定しない。①は `native_only_build_requires_an_unscheduled_evm_lane_in_resolved_parameters`、`paid_pq_trials_require_the_original_occupancy_and_recovery_floors_before_pinning` とD07を維持。

- 7becef8183。A・Jの支払を受付と保管に分ける条件を、選択行と原本の検査で共用。既存の順逆の履歴走査に、支払済みの役務だけの一時索引を追加し、メモリと作業量を予約。旧r1の追加受付記録は任意。支払済み保管料の原本欠落、重複、額・提供者・受理位置の相違は拒否。①は `retained_paid_writer_data_follows_open_and_the_retired_join_in_either_direction`、`retained_paid_storage_requires_one_exact_earlier_writer_payload_before_publication` を確認。
- 6dac54b330。C口でop12前後の選択状態、役務の受領票、一回消費行と実支出、保管留保、後継原資をSDKで再照合。非GC2の受理順は自ノード観測に依存し、保管原本がなければ再取得まで保留。①は `posting_requires_the_same_first_response_and_accepted_carriers`、`posted_debit_requires_the_service_marker_for_the_spent_coin`、`one_source_debit_preserves_service_reserve_and_prior_payments` を確認。
- ec0069c945。単一Claimから実支出に一致する別Claimの生成履歴を照合。別Claimの費用は足さない。①は `single_claim_reverse_walk_binds_external_reference_change_to_its_selected_creation`、`single_claim_joins_only_spent_change_and_rejects_conflicting_external_receipts`、`supplier_observation_reopens_the_assigned_edge_and_its_own_funded_pair_after_reorg` を確認。
- d199e0d892。停止原因の保存再試行前に読取中の承認原本・配布・所有者・停止印の変更を検出。①は `cold_review_retries_on_changed_originals_before_the_full_inventory_is_available`、`original_review_requires_every_retained_cause_and_both_operator_pins_and_never_releases` を確認。

84690ffc12以降、Rust 22ファイル +1,052/−97、回帰8件追加。DB・wire・署名形式は維持。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は署名済み交代目録・再提示・閉鎖・Full通常受付、R06系5件は履歴下限前の実支出・未消費の別Claim由来の釣銭と全期間の履行・失権・全額精算、R05系2件は実原本、独立配布・承認、審査済み読取器・再計算器と原因別解除を残す。型検査・ビルド・試験・R19独立監査・R63資源実測・R66性能は①の担当。

構文検査はLLMarket Rust 1105、Python 116、TOML 8、lock 1、JSON 3、proto 1、復旧枝Rust 26、Studio Rust 30、TS 19、TSX 11。Studio 867deaeは変更なし。差分検査合格。LLMarket 348a9547dc、Studio 44faee8への仮マージで競合なし。既存のAGENTS.md変更を保全。 [合成入力8件](t13-recovery-closure-api.md)は予算予約額未満でプレビューのみ。公開操作、実資金操作、配備、pushなし。

<a id="handoff260"></a>
## 第260回　選択中の支払履歴と再取得

- c5366fbd30。load_assignment_control_history_v2 が通常のCase継続と未使用返金の前に、選択中の役務・支払行、実取引・差分と受領書を照合。DB再読とsnapshot出力にも同じ retained_event を使用。AとJの支払順を既存の assignment_payment_follows_v2 で確認し、逆順でも同一支出内は昇順。索引解放で一時メモリだけを戻す。①は `live_and_cold_payment_walks_bind_retired_invoices_before_an_unused_return`、`service_ordinals_follow_debits_across_sources_including_a_two_receipt_spend`、`retained_partial_receipts_follow_numeric_order_and_the_original_use_in_both_directions` を確認。
- 4fb0ef8219。SDKでC口の支払直前の先行R・署名・後継R2と過去のop12の応答を照合。CLIで完了系列の再開を防止。①は `selected_prior_debits_require_distinct_literal_responses_before_their_own_payment`、`case_history_keeps_batched_continuation_separate_from_ordinary_change`、`series_holds_disconnected_or_reordered_debits_and_only_allows_later_payments_after_completion` を確認。任意の過去の一括支払について全op4と通常入力を独立に再取得する範囲は未完。
- 56710b3fa2。単一Claimの照会で実支出がない観測も含め別Claimの釣銭の生成元・実額・順を比較。①は `single_claim_unspent_external_pair_requires_both_creations_on_the_observed_edge`、`single_claim_external_change_must_survive_every_quiet_turn_before_its_only_spend` を確認。
- f15294ef4d。停止原因の保存要求と未完成の原本を履歴取得の前後で比較。同一内容の差替後も署名停止を継続。①は `stopped_fault_retry_reopens_history_after_an_identical_intent_or_partial_copy_is_replaced` を確認。

1e7f0364e5からRust 15ファイル +712/−79、回帰8件追加。署名形式・DB・wire変更なし。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は署名済み交代目録・再提示・閉鎖・Full通常受付が未完。現行のcheck_rowはr1に限り、RFC-0010 §11.1・11.3に従い未割当の搬送番号や署名domainを追加していない。R06系5件は履歴下限前の生成・全期間の履行・失権・全額精算、R05系2件は実配布原本、独立承認、審査済み読取器・再計算器と原因別解除を残す。EVM非搭載時の有償PQ起動は[第259回](#handoff259)と同じ。型検査・ビルド・[全46行とTB1追加6群](t13-recovery-closure-drill.md#funds260)・R19独立監査・R63資源実測・R66性能は①の担当。

構文検査はLLMarket Rust 1105、Python 116、TOML 8、lock 1、JSON 3、proto 1、復旧枝Rust 26、Studio Rust 30、TS 19、TSX 11。Studio 867deaeは変更なし。差分検査合格。LLMarket 348a9547dc、Studio 44faee8への仮マージで競合なし。既存のAGENTS.md変更を保全。[合成入力8件](t13-recovery-closure-api.md)は予約額不足でプレビューのみ。公開操作、実資金操作、配備、pushなし。

<a id="handoff261"></a>
## 第261回　native市場の到達点とCourtの原本照合

利用者のnative市場経路はM01〜M04・S12・C03・R27で静的確認済み。moe3_order.rs の accepted_for_market はML-DSA-87の本人入力を検査し、position_fill.rs は対象契約の成熟・責任解除・内部購入後に登録先へ直接加算する。旧Bondを維持し、売却用の中間移転は不要。[第259回](#handoff259)の回帰を継続。EVM非搭載ノードでの有償起動は未達。daemon.rs は非搭載時のEVM発効予定を拒否する。paid_native_pq.rs とconsensus/mod.rs は既存所有者の占有確認にEVMを要求する。照会不能を空きと扱わず、D07を維持。利用者の売却代金再利用までの同一会期実測は未了。

- fb8cde11e4。GC2の全体復元と単一Claim照会で、保存下限のヘッダーが指定する直前親の資料費釣銭は下限の受付時点で初めて生成可能。先行観測、過去の再消費、後の実支出に現れる生成DAAの不一致を拒否。元署名やヘッダーだけで入金済みにしない。①は `archived_security_parent_change_is_created_at_the_checkpoint_not_the_carrier`、`archived_material_change_checks_owner_and_creation_range_without_a_new_drain` を確認。
- d77c912078。docket::pending は未決終了時の資料解放を正しい原Claim・選択L・公開失敗に結び付ける。欠落・別枝では解放保留。①は `inconclusive_material_release_waits_for_its_selected_lock_and_original_failure` で保管留保5と未使用返金10を区別。
- bf2b415c16。SDKと既存CLIの候補生成・再開時に過去のop12全入力、受領票ごとのop4・Case・開示長・原単価と各支払額を再読。①は `historical_batch_keeps_fee_sponsors_separate_from_both_service_outputs`、`historical_response_uses_literal_opening_length_and_case_not_outer_bytes` を確認。任意スクリプトの支出認可・他の拘束は元の合意検査に依存。旧op3と各開示の再認証は別途残る。

dc1a2df439からRust 7ファイル +532/−51、回帰4件追加。署名・DB・wire変更なし。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件はRFC-0010 §11の交代目録・直前役務と次番号を含む署名・再提示・初回閉鎖とFull通常受付が未完。check_rowは(2,1)限定、prepare_successorとfirst_archiveはその版を拒否。op8・13の未割当領域や旧署名は転用しない。R06系5件は古い履歴の実支出、提供者別の全期間履行・帰責・失権・全額精算、R05系2件は独立配布・承認・審査済み読取器と再計算器・原因別解除を残す。①は型検査・ビルド、[全46行とTB1追加6群](t13-recovery-closure-drill.md#funds261)、R19独立監査、R63資源実測、R66性能を担当。

構文検査はLLMarket Rust 1106、Python 116、TOML 8、lock 1、JSON 3、proto 1、復旧枝Rust 26、Studio Rust 30、TS 19、TSX 11。Studio 867deaeは変更なし。差分検査合格。LLMarket 348a9547dc、Studio 44faee8への仮マージで競合なし。既存のAGENTS.md変更を保全。[合成入力8件](t13-recovery-closure-api.md)は予約額不足でプレビューのみ。公開操作、資金操作、配備、pushなし。

<a id="handoff262"></a>
## 第262回　原資別の役務料・既払Cの開示・給付留保と停止原因

- de94fbe271。通常の既払再読、DBからの逆読、snapshot輸出で同じ一時索引を元Open・Joinと受領位置の順に再利用する。受付と保管は各原資一回。Aは元の料金見積と署名上限、Jは本人の初期feeと上限を使用。元資料を持たない診断のAは署名上限のみ。原単価で整数期間にならない保管料、物理期間超過、内容検査や最低1署名に満たないworkを拒否。期間や履行の成立は推定しない。①は `historical_services_share_only_the_original_sources_fee_across_distinct_writer_positions`、`retained_storage_needs_integral_byte_daa_and_bounded_original_work`、`service_ordinals_follow_debits_across_sources_including_a_two_receipt_spend` を確認。
- b978459c69・0e695933b7。SDKの候補生成と再開は最後のC支出を反映した選択状態の受領票を取得し、op9の原ルートと役務契約、引用したop3、op4とop12を突合。料金は正規開示全体、受領票はデータ本体の長さで比較。別に保持していた支払済み応答のdigest列とその整列を削除し、照合済み要求を同じ一時索引で一度ずつ消費。取得不能・不一致・上限超過は保留。署名と当時の資格はnativeの再生に依存。①は `prior_batch_requires_the_paid_row_and_both_original_positions`、`prior_batch_reopens_the_original_leaf_and_rejects_an_overlapping_duty`、`prior_delivery_index_reserves_one_row_per_paid_unit_before_sorting`、`case_delivery_reopens_the_same_inventory_leaf_and_preserves_flat_unit_zero` を確認。`selected_prior_debits_require_distinct_literal_responses_before_their_own_payment` は同名でselected/batch/duties.rsへ移動。
- b4c442c235。予算V3以降の個別回収で未給付分と存続中の分割支払に元Claimの留保を照合。旧帰属不明分と正規の期限経過を区別。最初の給付口だけで移行前と区別できない場合は留保の消失と断定しない。①は `deferred_award_requires_its_pending_material_before_redemption_and_preserves_legacy_quarantine`、`later_tranches_keep_the_first_material_subject_after_the_remainder_is_exhausted` を確認。
- e8bd19644a。独立復旧の保存済み停止原因も、選択枝に残る受理点、実親の認証、先行障害の有無、最初の受理記録を再読する。履歴欠落や再編で停止を解除しない。①は `retained_fault_reopens_selected_acceptance_and_preserves_a_displaced_stop` と `cold_fault_completion_waits_for_the_selected_receipts_own_acceptance_block` を確認。

445d945d5bからRust 17ファイル +881/−157。回帰8件追加、署名形式・DB・wire変更なし。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は署名済み交代目録・最終再提示・全口閉鎖・Full通常受付、R06系5件は古い実支出・提供者別の全期間履行・失権・全額精算、R05系2件は実配布原本、独立承認、審査済み読取器・再計算器と原因別解除が残る。EVM非搭載ノードの有償起動は[前回](#handoff261)の制約を維持。①は型検査、ビルド、[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds262)、R19独立監査、R63資源実測、R66性能を担当。

構文検査はLLMarket Rust 1107、Python 116、TOML 8、lock 1、JSON 3、proto 1、復旧枝Rust 26、Studio Rust 30、TS 19、TSX 11。差分検査合格。既存のAGENTS.md変更とStudio 867deaeを保全。LLMarket 348a9547dc、Studio 44faee8への仮マージで競合なし。[合成入力8件](t13-recovery-closure-api.md)は予算不足でプレビューのみ。公開操作、配備、資金操作、pushなし。

<a id="handoff263"></a>
## 第263回　EVMを使わない市場、未使用の資料費と既払履歴

利用者の市場経路は M01〜M04・S12・C03・R27 の7行で静的確認。moe3_order.rs の accepted_for_market が本人の先頭入力をML-DSA-87で確認。position_fill.rs は契約・成熟・責任解除・内部購入を確認した新契約のPOSITIONを登録先のwallet_positionに直接加算。旧Bondは保持。売却代金の再利用まで同一会期の実測は未実施。EVM非搭載での有償PQ起動は未達。daemon.rs の非搭載時の発効予定拒否と、paid_native_pq.rs・consensus/mod.rs の既存所有者の占有照会を維持。判定不能を未使用と扱わない。[第259回の回帰](#handoff259)を併用。

- a568e90409・9f01f6fac8。複数の観測が最古のDAAで並ぶ時、全件を選択順で遡るまで対象入力を保持。再起動、配信用の保存点、IBD取込と独立復旧後に、未使用の主入力と参照入力を同じ選択点で署名確認し、残存する生成差分または保存境界の生成可能範囲と突合。既払にはしない。境界より古い実支出の証明には使わない。`tied_supplier_turns_reopen_every_earliest_observation_in_either_index_order`、`pending_tip_checks_both_physical_origins_without_making_a_payment`。
- 898554f6ec。SDK・CLIで paymentHistoryUnavailable と paymentNoLongerSelected を区別。selectedReceipt は受取先、額、選択点、受理位置を返す。選択を確認した印は送信モードでのみ既存journalに保持し、印のない旧記録から撤回を推定しない。送信権は増やさない。`history_read_failure_is_not_a_general_retry_for_invalid_receipts`、`a_missing_candidate_or_binding_failure_never_becomes_a_history_retry`、`prior_selection_requires_an_observation_bound_to_the_grant_and_signed_packet`。
- d60624a8ec。通常更新を挟んだ再停止で、旧起点の一部だけにある予約ブロックを抽出。V1・V2の署名位置と支払原本を開き直す。`ordinary_updates_between_recoveries_reopen_new_reservations_signatures_and_payments`。
- b270a5bf2f。Court不成功の初回確定で、署名済みEXECに残る未発行の報酬枠だけを既存予算差分で戻す。未決責任、他の予約と原期限は維持し、発行済み報酬や通貨返金と区別する。Fastは元Jobの時点を照合し、旧未拘束EXECは減額対象外。外部の既発行分と成熟・既払・担保lot・処分権限の照合は未完。`failed_court_returns_only_unissued_room_and_replays_before_original_expiry`、`court_cut_honors_adopted_job_clock_and_skips_unbound_exec`、`court_cut_never_converts_another_slot_or_consumed_reward_to_a_refund`。

12584a860dからRust 23ファイル +901/−189、回帰9件追加。署名・wire・DB形式は維持。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は交代目録の署名、最終再提示、全口閉鎖とFull受付、R06系5件は過去の実支出・全期間履行・失権と全額精算、R05系2件は実配布、審査済み読取器・再計算器、独立承認と原因別解除を残す。型検査、ビルド、[同一会期の46項目とTB1追加6群](t13-recovery-closure-drill.md#funds263)、R19独立監査、R63資源実測、R66性能は①が判定。

<a id="handoff264"></a>
## 第264回　EVM依存の境界と、選択履歴に沿った原資復元

[第263回](#handoff263)の市場7行は引き続き静的確認。ML-DSA-87本人入力、成熟後の登録先への直接付与、売却に利用者のEVM操作は不要。売却代金の再利用と再編・再起動・両IBDを含む一巡は未実測。EVM非搭載の有償PQ構成は起動不可。kaspad/src/daemon.rs、consensus/core/src/config/paid_native_pq.rs、consensus/src/consensus/mod.rs の既存所有者の占有確認を維持。未取得を空きと扱わない。

- 6d6520de81・50a104366b。AssignmentとR・R2の受付、認可上限、過去の支払をGC2で採択した親に照合。元の署名起点が選択枝に属すること、支払元の差分が終端まで同じ親に戻ることを確認。取込中と索引済みヘッダ欠落は再取得を待つ。`fresh_assignment_and_relay_require_the_selected_anchor_even_with_equal_clocks`、`untrusted_anchor_absence_does_not_mask_a_missing_indexed_header_or_store_fault`、`assignment_signed_anchor_reopens_the_selected_parent_and_waits_during_import`、`relay_payer_rewind_requires_the_exact_edge_even_at_the_registration_boundary`。
- 869851d8c6。SDK・CLIのA返金では保存済みop14、登録時の入力、op12と既払取引を同一観測で再照合。使用済み入力だけから支払を推定しない。送信権は追加しない。`assignment_resume_pins_the_separate_op14_input_without_granting_delivery`、`saved_refund_binds_both_signed_packets_and_the_original_registration_coin`。
- f408edf794。Court不成功時の未発行枠を元Fast Jobと予約消費・期限・予算差分に照合。既発行分と区別し未決責任を保持。`adopted_exec_reopens_the_original_job_and_cannot_keep_two_holds`、`court_replay_needs_the_exact_unissued_debit_and_original_liability`、`deferred_expiry_and_failure_share_one_return_even_on_a_jump_or_after_gc`。
- b3cbe99da8。選択中の合意処理の終了で署名・支払権限を同時撤回。旧世代や取込用の処理終了は区別。`only_the_bound_processor_exit_withdraws_the_native_and_companion_writer_leases`、`a_retired_processor_cannot_confirm_an_initial_recovery_publication`。

0838979630からRust 16ファイル +847/−113。回帰11件追加。DB・wire・署名形式は維持。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は交代目録署名・最終再提示・全口閉鎖とFull受付、R06系5件は既発行分と過去の実支出・提供者別全期間履行・失権と全額精算、R05系2件は実配布原本・審査済み読取器と再計算器・独立承認と原因別解除を残す。①は型検査、ビルド、[同一会期の全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds264)、R19独立監査、R63資源実測、R66性能を担当。

LLMarket Rust 1111、Python 116、TOML 8、lock 1、JSON 3、proto 1、復旧枝Rust 26、Studio Rust 30、TS 19、TSX 11の構文・差分検査を実施。LLMarket 348a9547dc、Studio 44faee8との仮マージで競合なし。Studio 867deaeは変更なし。[合成入力8件](t13-recovery-closure-api.md)は予算不足でプレビューのみ。公開操作、資金操作、配備、pushなし。

<a id="handoff265"></a>
## 第265回　市場の受領と支払原本の照合

- 0ca290cbdc。M01・M03。売却代金と返金のRPCで、既存の支払キュー・coinbase・受理順の照合後に palw_market_credit_v1 が受理ブロックの元UTXO差分を reopen_debits_v3 で再生する。元の受理DAA・出力番号・額・宛先・coinbase区分が一致した一回の追加を確認。後日の送金で履歴を消さず、支出可否は通常の成熟と拘束規則に従う。元差分欠落や資源上限では保留。RPC形式は維持。`historical_market_credit_is_the_ranked_addition_at_the_accepting_daa`、`market_refund_and_sale_wait_for_the_original_addition_after_a_reorg`。
- 84a9922d0b。Assignment、Case、RとR2で、原本と同じ支出の受理順・取引ID・収録元と位置を再照合。入力のサイズ検査と実復元で同じ関数を使い、元UTXOの除去と同一更新内の先行生成のどちらか一方を要求。履歴欠落は保留。追加側に残る入力・二重生成・後発の生成は拒否。`assignment_creator_must_be_unique_across_all_accepting_groups`、`assignment_spent_input_cannot_survive_the_net_change_at_the_same_index`。
- b1ec4fe69a。A登録済みop14はCと実費再計算を共用し、本人と上限を検査。既払op12は選択原本がある場合に当時の両入力・支払・釣銭・署名・massを照合。現在の中継料やdustで過去の支払を除外しない。新規見積は維持。`poster_registration_replays_signed_extra_tip_only_within_the_saved_cap`、`paid_poster_return_replays_both_inputs_without_requiring_a_fresh_relay_quote`。
- 9e06bb16ca。立証者の受賞時に予算債権と固定受賞者の遷移、資料保持の行と受賞記録を照合。[第266回で訂正](#handoff266)。発効前の未振替残額は発効時に仮取込後、同じ更新内で元Claimに結び直す。以下は訂正後の回帰名。`expired_finder_income_requires_the_budget_tick_and_a_later_selected_coinbase`、`pre_fence_award_requires_original_import_and_verdict_binding_before_later_tranches`、`rooted_finder_payment_keeps_its_claim_and_material_hold_through_actual_drain_and_expiry`。
- 68b3a7caa8。隔離環境の停止中に、既存の独立承認と保存予約がそろった通知原本だけを再取得。支払証跡に代用せず停止を解除しない。`an_online_stopped_reader_opens_only_the_approved_notice_before_the_paid_export_arrives`、`interrupted_notice_selects_historical_limits_only_for_a_local_or_doubly_pinned_branch`。

3345a8a357からRust 20ファイル +925/−183、回帰8件追加。DB・wire・署名形式は維持。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は交代目録署名・最終再提示・全口閉鎖・J原本とFull受付、R06系5件は既発行分と過去の実支出・全期間履行・失権と全額精算、R05系2件は実配布原本、審査済み読取器・再計算器、独立承認と原因別解除を残す。市場の利用者はnative鍵だけで操作可能な構成。EVM非搭載での有償PQ起動は既存所有者の照合が必要なため未対応。①は型検査・ビルド・[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds265)・R19独立監査・R63資源実測・R66性能を担当。

LLMarket Rust 1113、Python 116、TOML 8、lock 1、JSON 3、proto 1、復旧枝Rust 26、Studio Rust 30、TS 19、TSX 11の構文・差分検査。LLMarket 348a9547dc、Studio 44faee8との仮マージで競合なし。Studio 867deaeに変更なし。[合成入力8件](t13-recovery-closure-api.md)は共通予約額不足でプレビューまで。公開操作、資金操作、配備、pushなし。

<a id="handoff266"></a>
## 第266回　EVMを使わない市場と有償ノードの起動条件

利用者の市場経路 M01〜M04・S12・C03・R27 は静的確認。moe3_order.rs の accepted_for_market が先頭の本人入力をML-DSA-87で確認する。新契約の position_fill.rs は成熟・責任解除・内部購入後に登録済みの wallet_position へ直接加算する。売却に中間Transfer、EVM署名、Gas、ブリッジ、市場専用のFalcon登録は不要。自然受賞から売却代金再利用と両IBDまでの一巡は未実証。

EVM非搭載で有償PQ登録を含む構成は起動不可。consensus/core/src/config/paid_native_pq.rs の paid_pq_first_daa が既存所有者の占有確認にEVM発効予定を要求。kaspad/src/daemon.rs は非搭載での同予定を拒否し、consensus/src/consensus/mod.rs も非搭載時の有償Falconとnative PQ登録を拒否する。照会不能を空きとみなさない。[第259回の市場・起動回帰](#handoff259)とD07を維持。

- 6d92220bcc。市場の元入金とCourtの役務・立証者報酬に同じ出力検査を使用。履歴復元で対象の支払があれば、搬送ブロックの直後の選択子でcoinbaseの受理順と元差分を照合し、同時に資料費の入力を検査する。支払と末尾の追加出力が区別不能なら両範囲を検査し、受取順位を推測しない。①は `historical_market_credit_is_the_ranked_addition_at_the_accepting_daa`、`court_payout_and_material_debit_must_both_exist_at_the_same_accepting_step`、`court_payouts_check_each_accepted_rank_once_even_when_the_bounty_is_indistinguishable`、`court_payment_walk_visits_the_original_boundary_once_without_inventing_a_child`、`a_changed_payload_cannot_hide_an_addition_or_drain_of_the_original_service_key`、`pre_fence_recovery_follows_its_own_vesting_and_physical_drain_even_after_expiry`。
- 2e990fe554。第265回の「移行後も帰属不明」の判定を訂正。発効時に未振替残額を仮取込し、同じ更新の裁定と受賞者から元Claimへ再帰属する。後発の振替を戻して両記録を照合。旧キューは給付対象に加算しない。`pre_fence_award_requires_original_import_and_verdict_binding_before_later_tranches`（前回のフィルタを置換）、`material_import_counts_only_the_outstanding_principal_and_excludes_old_queues`。
- fef4f18efd。独立復旧で支払の正解値を渡さずに元の確定・保護位置、適用順、DAA、署名参照根を再計算器へ渡す。`same_export_payment_recomputation_receives_original_heads_order_and_signing_roots`、`switch_requires_the_recomputed_current_export_and_the_same_authorized_cause_record`。
- 2cb909c6b5。SDK observed_assignment_join、CLI `palw assignment-refund-quote --assignment <id> --join-txid <txid>` は読取専用。J口の参加原本・署名・役務・部分給付・継続と現在のUTXOを再読。帳簿上の既払、既得未払、現物を区別。未閉鎖では最大2件の部分支払を照合。Fullは終了残高と要求までで、個別入金・資格・支出権限は未確定。`join_lookup_rejects_substituted_duplicate_and_incomplete_selected_history`、`join_original_and_continuation_require_the_literal_owner_amount_and_outpoint`、`joined_partial_keeps_the_first_coin_worker_outputs_and_external_change_separate`、`assignment_join_observation_cannot_price_sign_or_submit_an_a_return`。

bcc0192bc2からRust 25ファイル、追加1,320行・削除242行。回帰9件追加・1件改訂。DB・wire・署名形式の変更なし。Studioは867deaeを維持。合成APIは8件をプレビューし、共通予約額に届かず未送信。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は交代目録・最終再提示の署名と全口閉鎖・Full通常受付、R06系5件は提供者別の全期間履行・失権・全額精算と外部IssuedSuccessの元UTXO・成熟、R05系2件は原本配布・独立承認、審査済み読取器・再計算器と原因別解除が残る。①は型検査、ビルド、[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds266)、R19独立監査、R63資源測定、R66性能を担当。

<a id="handoff267"></a>
## 第267回　Jの全額支払と実出力の再読、Courtの失効、独立復旧

- 842d21871b。positive_assignment_archive.rs の restore_original_archive_inputs_v2 に、同じ受理位置での原出力とUTXO差分の照合を追加。Assignment・Case・Full・先行Rの読取と共有する。入力復元と同じ受理データと差分を保持し、金額・script・DAA・位置を比較する。純差分に残らない出力は、同じ受理順の後続の取引本文・入力を照合して補う。差分にない出力があるときだけ後続群の本文を各群一度走査し、対象取引を一つずつ解放する。差分検査・本文・作業領域を元の上限に含め、資源不足は保留。現残高による代用なし。①は `original_assignment_outputs_keep_their_indices_scripts_and_acceptance_clock`、`assignment_output_suffix_starts_after_the_exact_original_across_groups`、`assignment_suffix_streams_only_accepted_indices_and_rejects_trailing_damage`、`assignment_output_gap_requires_a_distinct_later_spender_at_the_literal_index`、`original_settlement_replay_prices_output_slots_and_one_shared_diff_scan` を確認。既存の `assignment_creator_must_be_unique_across_all_accepting_groups`、`full_ibd_reopens_the_signed_inputs_and_exact_debit_even_when_the_transaction_id_matches` も併用する。
- 5c9ec60bb5・5b76b22c62・e446b8d8f6。既存の債権ID、aux140、Jの拘束済みRの照合をSDKに公開。CLI `palw assignment-refund-quote --assignment <id> --join-txid <txid>` とSDK observed_assignment_join の読取専用経路で、選択親の既払、元の拘束額・署名、Fullの各役務と各用途の返金、本人合算出力、外部釣銭・手数料、直後と観測時の行を照合。必須原本不足はheld。op227で同じ選択位置の未払CからOpenと原op8が取れたときだけ原返金期限が判明する。未使用・C未払なし等では withinOriginalRefundWindow はnull。RFC-0010 §11.4に従い固定枠での遅い支払は履歴に残し、期間内収録の成否とRの役務期間を別表示。署名期限・支払権限は変更しない。履行資格・スポンサー資格・閉鎖の全再裁定は行わない。①は `join_full_debits_only_unpaid_service_and_returns_the_remaining_leg`、`join_full_marker_pins_source_leg_prior_returns_and_actual_cursor`、`join_full_checks_literal_service_order_combined_refund_and_sponsor_change`、`join_full_late_fixed_slot_keeps_the_payment_distinct_from_timely_inclusion` を確認。
- 2839caa81c。GC2の立証者留保について、受理と再生で回収額、原裁定、証拠、開示期間、事前登録順を突合。支払がゼロでも失効又は未決の留保を巻き戻す。①は `forfeited_reserve_requires_original_opening_and_first_overdue_sweep_even_without_a_cash_award`、`finder_improvements_keep_the_original_precommit_order_and_winner_through_the_sweep`、`pending_finder_cannot_change_disclosure_evidence_or_extend_the_original_deadline` を確認。
- 59012a8ef8。独立復旧の支払履歴読取で、通常更新を挟む複数の旧記録について選択外になった共通区間も突合。①は `detached_payment_edges_across_ordinary_updates_must_agree_before_reopening` で復帰前・起動時の不一致停止を確認。

5b58e77511からRust 22ファイル、追加1,356行・削除76行。回帰13件追加。DB・wire・署名形式は変更なし。Studio 867deaeは維持。合成APIはプレビュー8件のハッシュを確認。残5.092032米ドルで共通予約額5.25米ドルに届かず未送信。採用なし。

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は§11の新規交代目録・署名領域と搬送・最終再提示、全口閉鎖とFull通常受付が未完。旧r1への権限追加なし。R06系5件は提供者別の全期間履行・失権・全額精算と外部IssuedSuccessの元UTXO・成熟が残る。R05系2件は実配布・独立承認・支払原本、審査済み読取器・再計算器と原因別解除が残る。[EVM非搭載での有償PQ起動](#handoff266)は未達。①は型検査・ビルド、[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds267)、R19独立監査、R63資源実測、R66性能を担当。

<a id="handoff268"></a>
## 第268回　EVMを使わない経路の到達点、A・Jの返金期限、保管と独立復旧

市場利用者の経路はM01〜M04・S12・C03・R27の7件を静的確認済み。moe3_order.rs の accepted_for_market が先頭入力をML-DSA-87で認証し、新契約の position_fill.rs が登録済み受取先の wallet_position へ直接付与。市場用の別鍵・Falcon登録・EVM口座・Gas・ブリッジ・中間Transferは不要。通常の本人入力、手数料、nonce、成熟・責任解除と旧契約は維持。

EVMを組み込まない有償ノードは起動未達。paid_native_pq.rs の paid_pq_first_daa はEVM占有照会用の発効予定を要求し、kaspad/src/daemon.rs は非搭載時に同予定を拒否。consensus/src/consensus/mod.rs も有償Falcon・native PQ登録を拒否する。照会不能を空きとみなさない。EVM資産・履歴・D07を維持。[市場・起動回帰](#handoff259)を併用する。

- 3d9a91d609・a3655d31d2。運用者限定op227の positive-assignment-open-v2 を追加。支払事前検査の原本読取と既存のページ検査を共用。未払Cの有無を問わず、選択親・取込世代・仮想状態の世代・Assignment・先頭frameを固定。SDKは全長と元op8を照合し、CLIのA返金準備・再開・支払確認およびJのFull観測で原期限を確認する。初回の非対応・原本なしに限り従来経路を残す。原期限未取得は未確認、途中欠落・不一致は保留。支払権限追加なし。①は `selected_open_pages_bind_frame_parent_clock_and_both_generations_before_appending`、`selected_open_hold_never_returns_bytes_or_restarts_a_partial_read`、`only_the_original_open_view_dispatch_error_signals_an_old_reader`、`assignment_open_requires_the_complete_original_op8_when_obtained`、`optional_assignment_open_does_not_mix_a_partial_page_with_another_source`、`assignment_open_total_tracks_exactly_the_committed_frame_extent` を確認。
- 9792337f1b。GC2の返金・資料解放前、巻戻しの親子で元Publish、保管料率・提供者、供給開始位置を突合する。①は `original_supply_start_and_provider_lease_gate_both_refund_and_material_unlock` と拡張した `open_storage_rewind_preserves_both_signed_statements_even_for_a_zero_share` を確認。
- 21338a1ab2。独立復旧で旧点の予約と既払を引継ぎ、各辺での新規予約・実履行から修正起点と末尾を再構成する。支払入力の二重使用を拒否。①は `recompute_carries_prior_payments_once_and_replays_each_later_settlement_before_the_release_function` を確認。

6c10c5283eからRust 20ファイル、追加950行・削除72行。回帰8件追加。既存のop227に読取ビューを追加。合意wire・署名形式・DB変更なし。Studio 867deae維持。合成APIは8件のプレビューを照合。残5.092032米ドルが共通予約額5.25米ドルに届かず未送信。採用なし。

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は新規交代目録・署名と搬送・最終再提示、全口閉鎖・Full通常受付が未完。R06系5件は提供者別の全期間履行・失権と全額精算、外部IssuedSuccessの元UTXOと成熟が残る。R05系2件は独立承認・配布原本、審査済みの読取器と最終関数、原因別解除が残る。①は型検査・ビルド、[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds268)、R19独立監査、R63資源実測、R66性能を担当。

<a id="handoff269"></a>
## 第269回　未発行枠の返却、交代前の原本と復旧時の入力

[市場の通常経路](#handoff268)について、RFC-0016 §11.9の対象は市場利用者。EVMを利用せずnative操作だけで一巡することと、ノードが既存のEVM資産・債務を検証することを別に判定する。有償PQを含むEVM非搭載構成の起動制限は残る。市場7行は静的確認済み、D01〜D04・D10・D11・B08・B13・C06と独立のD07は実証待ち。

- ece270b13b。Court失敗と期限到達に既存の未発行EXEC返却を共用。元の予約に対応する現存の日次・短時間枠、Bond、原解除予定を最初の書込前に突合する。選択履歴では個別の返却差分を順番に検査。通常の期限で消えた短期行の再生成はしない。旧形式の計算は保ち、外部IssuedSuccessを含むGC2CRT03は元outpointと未成熟拘束の結合がないため候補、登録、保存済み原本の読取で拒否。未発行枠や同額の支払から実burnを作らない。①は `court_return_requires_both_live_short_windows_and_keeps_their_original_expiries`、`later_exec_expiry_cannot_restore_a_failed_reward_in_a_surviving_short_window`、`signed_success_amount_is_not_an_immature_coin_even_beside_an_equal_allowance`、既存の `adopted_exec_reopens_the_original_job_and_cannot_keep_two_holds` を確認。
- ade456252f。閉鎖時、Full直前、再生時に元Rの認可と保管の対を突合。退任J本人の支出では元R必須。他口の正規一括回収を維持。①は `rotated_full_preserves_the_original_pair_and_personal_undertaking_across_collection` を確認。
- 15610335c9。SDKのJ口Full照会で元R・後継R2と支払直前の部分精算を照合。Open取得時に保持受領票の半開区間を確認。各入力の成熟・相対期限・署名・登録とstorage massを再計算しCLIに入力数と期間を表示。同一ブロック中の動的拘束、DNS関連の制約、資料全体の履行判定は未確認。①は `join_full_enforces_each_historical_sponsor_clock_and_unique_point`、`join_full_replays_all_ordinary_sponsor_scripts_on_the_signed_transaction`、`join_full_holds_retention_receipts_outside_the_original_check_window` を確認。
- dc87886f12。隔離復旧後のwriterと再計算に預託・手数料の消費済み入力照合を共用。①は `recovered_writer_deduplicates_an_archived_receipt_only_for_its_original_escrow`、拡張した `writer_refuses_a_reused_payment_transaction_or_fee_output_across_recovery_generations` を確認。

bbcdbc1998からRust 16ファイル、追加717行・削除90行。回帰8件追加。合意wire・署名形式・DB変更なし。Studio 867deae維持。合成APIは8件のプレビューを照合。残5.092032米ドルが共通予約額5.25米ドルに届かず未送信。採用なし。

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は署名付き交代目録、最終再提示と閉鎖専用予約、Full通常受付が未完。R06系5件は提供者別の全期間履行・失権と全額精算、外部IssuedSuccessの原本・成熟・実burnが残る。R05系2件は配布原本、審査済み読取器と最終計算関数、独立承認、原因別解除が残る。①は型検査・ビルド、[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds269)、R19独立監査、R63資源実測、R66性能を担当。

<a id="handoff270"></a>
## 第270回　EVMなしで完結する範囲と精算原本

RFC-0016 §11.9の市場利用者向け経路はM01〜M04、S12、C03、R27の7行を静的確認済み。moe3_order.rs の accepted_for_market で本人の先頭入力、position_fill.rs の destination と account で元Jobの受取先と wallet_position を照合。新契約は成熟・責任解除・内部購入の成立後に直接加算。市場専用口座、Falcon登録、EVM署名・RPC・Gas、ブリッジ、中間Transferは不要。旧契約、通常手数料、nonceと発効条件を維持する。[第259回の市場回帰](#handoff259)は実行待ち。

ノードのEVM非搭載と有償PQの併用は未達。paid_native_pq.rs の paid_pq_first_daa で所有者占有の照会が必要。daemon.rs は非搭載での発効予定を拒否し、consensus/mod.rs は同構成の有償Falconとnative PQ登録を拒否する。照会不能を未使用扱いにせず、D07と既存の資産・契約・履歴を維持した。

- 73966044c6。選択履歴とスナップショットの復元でCとJの初期ペアを共通の prior_origin で再読。現行ペアの再読を避け、交代後・残高ゼロ後も保持中は元Openの返金終端を要求。①は `pending_case_rotation_requires_the_selected_case_reservation_and_a_positive_debit`、`retained_join_requires_a_complete_live_pair_even_after_retirement_but_not_after_discharge`、`discharged_join_still_checks_the_original_signed_refund_end_until_pair_collection` を確認。
- 2ef6e10410。J Fullの支払入力検査をSDKで共用し、C・J部分支払とA・C・Jの登録原本を再照合。同一ブロック内の予約・資格ロック、旧登録のburnとtipの内訳、失効済みCの全履歴は未照合。①は `historical_registration_reconciles_all_sponsors_and_change_without_assuming_the_fee_partition`、`historical_all_wallet_inputs_require_the_registry_at_their_own_activation_boundary`、`partial_history_replays_the_debit_script_and_storage_mass_before_advancing` を確認。
- c6f485dcb5。GC2の有償応答で予約座標と共有保管量を復元。①は `selected_stock_checks_a_direct_record_even_without_a_supplier_journal_write`、`gc2_paid_slot_becomes_stored_bytes_without_crediting_a_late_deposit`、`a_resumed_supply_answer_closes_only_the_original_paid_coordinate` を確認。
- b9169dc76d。通常世代の初回更新で復旧時刻をローカル継承記録に保存し、後の更新でも元の期限を維持。旧形式の採用UTCは復元不能。①は `ordinary_updates_cannot_extend_or_predate_the_original_correction_window`、`legacy_successors_never_invent_a_recovery_clock_and_timed_records_reject_truncation` を確認。

4aca8a002aからRust 21ファイル +827/−295、回帰8件追加。Studioは867deaeを維持。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は署名済み交代目録・搬送・最終再提示と全口閉鎖、Full通常受付。R06系5件は全期間履行と失権・全額精算、IssuedSuccessの元UTXOと成熟。R05系2件は配布原本、独立承認、審査済み読取器・再計算器と原因別解除が残る。①は型検査・ビルド、[同一会期の全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds270)、R19独立監査、R63資源実測、R66性能を担当。

<a id="handoff271"></a>
## 第271回　消費済み原資の返金期限、直接納入と復旧記録

- 99b11e48dc。RetainedCaseFundingV2::visit と Payments::for_history で、履歴の途中で消費されたC・Jの保管中の登録も元Openの返金終端まで照合。既存の構造検査で確認済みの前入力・金額・位置と、より長いAの予約終端を維持。別の履歴索引は追加せず、両行の読取を元予算から控除。①は `spent_relay_checks_the_original_refund_end_for_each_intermediate_case_and_join_coin` を確認。
- 799e648928。inspect_full_payment_v2 と認可上限見積に、原本再取得、選択不一致、予算不足、読取不能の診断を引き継ぐ。①は `full_and_auth_pricing_distinguish_reacquisition_from_open_mismatch_and_capacity` を確認。新しい支払権限はない。
- 96bf7c04aa。SDKの PaymentCandidate::plan_from_projection が各支払の選択親でC残高と役務料を戻し、保留R2と実際の拘束、登録支出と署名を順に突合。①は `historical_rotation_debits_only_earlier_literal_service_charges`、`historical_rotation_requires_registration_before_the_binding_block`、`historical_rotation_preserves_every_pending_custody_field_when_bound` を確認。旧登録に内訳がない場合のburn・tip、同一ブロック全体の契約間予約重複、旧任意archiveの照合は残る。
- 8077cb2f5e。GC2の選択と再生で第三者の期限後納入を、同じ予約・資料・実費に対応付ける。①は `a_late_direct_deposit_reopens_the_original_slot_and_spend_without_supplier_credit` を確認。保存差分の下限より古い支出の帰属は別途原本が必要。
- 6945e7de13。独立復旧で旧固定点の署名用内部rootを実読取し、選択中と退避済みの両方で支払を再計算。管理ファイルの照合だけではwriterへ渡さない。①は `reviewed_replay_uses_the_old_inner_signing_root_and_rejects_another_root_before_attestation` を確認。

a937061b53からRust 23ファイル +935/−115、回帰7件追加。DB・wire・署名形式は維持。Studioは867deae。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は署名済みの交代目録・最終再提示、全口閉鎖とFull通常受付。R06系5件は全期間履行と個別失権・全額精算、IssuedSuccessの元原資と成熟。R05系2件は実配布原本、独立承認、審査済み読取器と最終再計算器、未採択の原因別解除が残る。市場利用者のnative経路とEVM非搭載での有償PQ起動は[前回](#handoff270)と同じ。①は型検査・ビルド、[全46項目・TB1追加6群](t13-recovery-closure-drill.md#funds271)、R19独立監査、R63資源実測、R66性能を担当。

<a id="handoff272"></a>
## 第272回　交代前の保管量、Jの途中支出、供給枠と復旧予約

[EVMを使わない市場の範囲](#handoff270)を再確認。M01〜M04・S12・C03・R27は静的確認済み。新契約の直接付与は元Jobの登録先、成熟・責任解除・内部購入が条件。注文者はML-DSA-87の本人入力を使用する。有償Falcon・native PQ登録を伴うノードには既存のEVM占有照会が必要。EVM非搭載での同構成は起動不可。利用者の一巡と復元の実証は未実施。

- c39c4d4fc0。AのOpen、退任J自身の署名と受理時刻から保管量と期限を照合。順逆の支払履歴とPruned書出しで同じ単位と上限を使用。①は `every_retired_catalogue_keeps_its_own_storage_limit_and_original_check_window`、`retired_storage_cannot_borrow_the_next_join_capacity_or_the_poster_clock`、`retained_paid_storage_requires_one_exact_earlier_writer_payload_before_publication` を確認。
- 9d2a931d1b。SDKの現在JとFullで各部分支払の選択親から役務費・元本・余剰・交代元と後継拘束を突合。A返金も一回消費を確認。①は `joined_rotation_preserves_unpaid_service_and_limits_batched_payees`、`joined_rotation_cannot_release_personal_capital_or_surplus` を確認。旧Open欠落時は返金期間を推定せず、中間親不足時は再取得を待つ。同一ブロック内の権利発生と予約の独立再現は未完。
- 96647b6c2a。GC2で担当の元の枠を応答または期限処理まで維持。再編時も元の予約者を照合。①は `covered_supplier_keeps_the_original_turn_until_answer_or_sweep_and_never_borrows_a_retry`、`funded_assessment_keeps_the_original_lot_and_retires_without_default_after_a_reply` を確認。
- 0fb3001567。切り離した枝の未払予約を共通親と元のポリシーで再検査。V1で不存在の番号を補わず、原本不足は保留。①は `detached_reservations_recheck_shared_fee_inputs_and_wait_for_the_exact_original_policy`、`detached_legacy_source_uses_the_retained_commitment_without_guessing_an_index` を確認。

3091700601からRust 25ファイル +961/−128、回帰7件追加。Studioは867deaeを維持。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は署名済み交代目録・最終再提示、全口閉鎖とFull通常受付。R06系5件は全期間の提供者別履行・失権と全額精算、IssuedSuccessの元UTXOと成熟・burn。R05系2件は独立承認・配布原本、審査済み読取器・再計算器、原因別解除。①は型検査・ビルド、[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds272)、R19独立監査、R63資源実測、R66性能を担当。

<a id="handoff273"></a>
## 第273回　交代後の予約と既払、直接納入、復旧原本の重複区間

- 533dc4ceac。Aの通常支払番号の採番と履歴再生で、別々に行っていた既払の集計と今回の支払上限の確認を既存のPaidに集約。直前までの役務ごとに一回消費、実入力、額、受取先、元の受付と支払の位置を照合。Jの支払は共通の連番にだけ含める。①は `poster_writer_counts_only_its_own_earned_units_before_and_during_a_spend`、`a_second_debit_cannot_relocate_the_first_carrier_or_increment_its_event`、`retired_service_cannot_be_rebased_to_a_later_admission_or_another_branch`、`poster_replay_reopens_its_fee_total_across_an_intervening_join_ordinal` を確認。
- 同コミットのRFC-0010 §11専用の事前計算。実績を引いても未使用目録の最低費用・資本・容量が残ることを加入準備とFullの再構成で照合。過去の履歴実量、今回の加入記録、退任者の保持確認、BindResult前だけ必要な決定枠を計上する。下限検査であり、全量の収録保証や支払権は発生しない。署名対象と未割当の搬送形式が必要な準備関数は通常受付未接続。r1を拡張しない。①は `actual_join_charges_leave_the_unfilled_signed_suffix_in_every_dimension`、`joins_reserve_retired_receipts_and_release_only_the_existing_bind_slot`、`unfilled_catalogues_must_fit_the_original_fee_and_capital_even_at_the_last_daa` を確認。
- 2483a68337。SDKのC一括支払準備・再開で各選択親の未払票と最終支払後の各一回消費を実支出と照合。同ブロック内の先行応答は親で票がないことを要求。既存の取得済み状態を利用。①は `historical_batch_allows_only_earlier_same_block_delivery_without_a_parent_receipt`、`historical_batch_once_debit_belongs_to_the_exact_spend_and_output`、`posted_debit_requires_the_service_marker_for_the_spent_coin` を確認。
- 13360c922f。GC2の初回直接納入と期限後の代替納入で、主副の支払と資料の保存順、元事件と応答用原資を照合。提供者の履行や失権を推定しない。①は `unassigned_direct_opening_binds_both_debits_before_the_closed_case_without_supplier_credit`、`a_late_direct_deposit_reopens_the_original_slot_and_spend_without_supplier_credit` を確認。
- fd9878321f。独立復旧の複数原本に共通する孤立ブロックで、受理時のV1・V2予約と払出時の実決済を照合。①は `overlapping_exports_replay_the_same_reservations_and_receipts_at_each_shared_block` を確認。

ef1ffb3631からRust 20ファイル +811/−184、回帰7件追加。Studioは867deaeを維持。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は署名済み交代目録・最終再提示、全口閉鎖、Full通常受付、SDKの同一ブロック内予約と中間支払直後の独立再現。R06系5件は全期間の個別履行・失権、保存外の取得、全額精算とIssuedSuccessの元coinbase・拘束・成熟の署名照合。R05系2件は独立配布・実承認と既払原本、審査済み読取器・再計算器、原因別解除。①は型検査・ビルド、[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds273)、R19独立監査、R63資源実測、R66性能を担当。

<a id="handoff274"></a>
## 第274回　EVMを使わない市場の到達点と精算の残件

M01〜M04、S12、C03、R27は静的確認済み。moe3_order.rs で本人の先頭入力をML-DSA-87で認証。新契約では自然受賞、経済成熟、責任解除と内部購入の成立後、position_fill.rs が元Jobの受取先の wallet_position へ直接加算する。売買に市場専用鍵、Falcon登録、EVM口座・Gas・ブリッジ、中間Transferは不要。[市場と起動の回帰](#handoff259)と[一巡・復元](t13-recovery-closure-drill.md#funds274)は実証待ち。EVM非搭載時は paid_native_pq.rs が要求する既存所有者の占有照会を満たせず、daemon.rs と consensus/mod.rs が該当する有償PQ構成を起動時に拒否する。従来の資産・契約・認可とD07を維持した。

- ac51d072bf。Join直前のCaseとResultから過去の全試行記録の長さを算出し、通常の事前検査と履歴・差分の順逆再生で控除する。台帳の既払額は動かさない。終端はOpenの全目録で復元ごとに検査した見積を使用し、受理済みの交代分に限った枠での再計算2箇所を削除。①は `join_counts_all_prior_record_bodies_once_and_requires_the_bound_result`、`join_replay_uses_the_original_case_prefix_at_the_same_daa_as_a_prior_debit`、`terminal_reservation_requires_every_payment_even_when_the_live_set_is_smaller`、`actual_join_charges_leave_the_unfilled_signed_suffix_in_every_dimension` を確認。
- f157c2852d。SDKでCの各支払直後の選択子から原資、R2、Case、受領票、一回消費を再照合。追加取得は最大で過去支払数から1を引いた回数。①は `immediate_case_head_can_advance_but_not_to_another_accepting_block`、`intermediate_child_reuse_requires_the_exact_accepting_block_and_both_scores`、`intermediate_batch_requires_the_same_paid_row_and_once_debit_at_both_checkpoints` を確認。
- 9e64fe33ba。初回の直接納入の受付位置と主副支払を保管解放後も照合し、保存下限上は次の選択子の受理・UTXO差分を参照。①は `direct_deposit_reopens_the_outgoing_floor_edge_without_moving_the_deadline`、`unassigned_direct_opening_binds_both_debits_before_the_closed_case_without_supplier_credit` を確認。
- 4e6f7463e9。独立復旧の旧固定点から搬出終端まで、予約・実払・訂正の同一ブロック内DAAと親順を照合。①は `replay_requires_one_daa_per_block_and_keeps_payment_clocks_ordered_across_empty_edges` を確認。

f1224dfff4以降はRust 23ファイル +747/−97、回帰6件追加。DB、wire、署名形式の変更なし。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は交代目録の署名・再提示、全口閉鎖・Full通常受付と同一ブロック内のスポンサー予約順の独立再現が未完。R06系5件は期限後の差替位置、全期間の提供者別履行・失権、IssuedSuccessの原資と成熟、全額精算が残る。R05系2件は独立配布・実承認・支払原本、審査済み読取器と最終再計算器、未採択の原因別解除を保留。型検査・ビルド・実動、全46項目とTB1追加6群、R19独立監査・R63資源実測・R66性能は①の担当。

構文確認はLLMarket Rust 1133、Python 116、TOML 8、lock 1、JSON 3、proto 1、復旧枝Rust 26、Studio Rust 30、TS 19、TSX 11。Studioは867deaeで変更なし。差分検査成功。統合先LLMarket 348a9547dc、Studio 44faee8への仮マージ競合なし。既存のAGENTS.md変更を保全。[合成入力8件](t13-recovery-closure-api.md)は共通予算の予約不足でプレビューのみ。公開操作・実資金操作・配備・pushなし。

<a id="handoff275"></a>
## 第275回　交代前の提出量と原期限、同時支出、差替、復旧時の留保

- 50ba16cbad・edab6b476b。op13の事前検査と履歴再生、Witness差分、復元時の全担当者の走査、Case原本の再計算で元契約の転送枠と提出枠を照合。資料分を提出者からも引いていた点を修正。実際の記録と署名済みフレームには退任者の分も含める。復元時は資料要求と同じ役務行の走査で試行開始時の鍵・原本・本人期限を確定し、以後の全片に適用。DB用キーによる公開鍵の変数の隠蔽を修正。追加のResult読取と役務行走査は既存の作業上限内で実施する。①は `assigned_handover_reconciles_both_record_charges_and_source_traffic_against_the_original_caps`、`restored_records_and_frames_share_only_their_own_prover_allowance`、`retained_attempt_keeps_the_personal_frame_cutoff_without_shortening_court_finish`、`assigned_submission_bytes_stay_with_the_opening_even_after_retirement`、`replay_uses_the_witness_predecessor_on_both_sides_of_a_role_change`、`join_replay_uses_the_original_case_prefix_at_the_same_daa_as_a_prior_debit` を確認。
- 6ede394a82・50ba16cbad。SDKはA・C・J口の支払で本体の拘束判定を共用し、既存Full応答で他取引との入力重複、先行出力とTFO仮拘束を確認。追加RPCなし。①は `sponsor_overlap_distinguishes_other_outputs_and_same_daa_from_same_block`、`earlier_funding_output_never_finances_fees_but_its_change_can` を確認。
- 73748d884a。未回答座標の差替位置を選択親の原期限付き走査から特定。履行・失権は推定しない。①は `replacement_starts_at_the_original_due_and_stops_before_a_tied_lock`、`a_late_direct_deposit_reopens_the_original_slot_and_spend_without_supplier_credit` を確認。
- a7b085f916・f43c70f8c7。独立審査の間の未払予約を同じブロックの別署名・実支払で見落とさない。V2件数、未払、留保、既払、手数料を本体の計算で復元し、審査へ渡す。①は `pending_reservations_between_reviews_survive_a_shared_signature_or_payment_opening`、`tx09_reviewed_balances_release_the_held_amount_once_and_keep_both_fees` を確認。

58aebd1762以降のRust 32ファイル +1,011/−154、回帰8件追加。永続形式、署名形式、wireの変更なし。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件には交代目録署名と再提示、全口閉鎖とFull通常受付、同一受付で新設する全種類の仮拘束のSDK独立再現が残る。R06系5件は保存下限以前の差替原本、全期間の提供者別履行と失権、IssuedSuccessの実原資・成熟と全額精算。R05系2件は独立配布・原本と承認、独立記録の符号化と既払commitment形式、審査済み読取器・最終再計算器と原因別解除。集計値に承認権限はない。市場と有償PQの起動制約は[前回](#handoff274)を維持。

構文検査はLLMarket Rust 1135、Python 116、TOML 8、lock 1、JSON 3、proto 1、復旧枝Rust 26、Studio Rust 30、TS 19、TSX 11。Studio 867deaeは変更なし。差分検査と統合先LLMarket 348a9547dc、Studio 44faee8への仮マージ成功。AGENTS.mdの既存変更を保全。[合成入力8件](t13-recovery-closure-api.md)は予算予約不足で未送信。①は型検査・ビルド・[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds275)、R19独立監査・R63資源実測・R66性能を担当。公開署名・実資金操作・配備・pushなし。

<a id="handoff276"></a>
## 第276回　native市場の範囲、票と原資の精算、復元

M01〜M04・S12・C03・R27は静的確認済み。moe3_order.rs の authenticated_first_payer_key と position_fill.rs の wallet_position を再確認。ML-DSA-87で売買し、新契約の成熟・責任解除・内部購入後のPOSITIONを元の受取先へ直接加算する。利用者にEVM・Gas・ブリッジは不要。ノードのEVM非搭載は別条件で、consensus/mod.rs は占有照会を要する有償Falcon・native PQ登録を拒否する。起動制約とD07を維持した。売買一巡と両IBDは実証待ち。

- 6b8921454c。通常候補、受付、履歴と復元の投票順を共通化。支払時点の投票を元の抽選・Finishと照合し、後日の責任解除は独立に扱う。①は `worker_payment_requires_a_separate_carrier_after_the_physical_vote`、`p_terminal_case_requires_its_exact_result_scope_and_liability`、`terminal_assigned_case_withdraws_exact_p_and_rolls_back_together` を確認。
- a95dc1b440・3667fbe4b1。既存の目的別拘束検査をSDKでも使用。先行出力を手数料に使う場合、直後の選択子が確約した受付後のA・C・Jとescrow後継を確認。①は `same_block_lock_check_skips_only_the_op12_debit_and_keeps_registration_input_zero` を確認。
- 1b3731874a。保存下限の差替は元要求と支払・署名済み資料を次の選択子の受理・実UTXOに接続。宣言親だけで下限に入る実支払を推定しない。①は `a_pinned_replacement_keeps_its_original_owner_and_request_payment_across_a_later_lock`、`tied_replacement_parent_cannot_borrow_the_pinned_outgoing_debit` を確認。
- 3b3db18b64。MXLOCK01の未払件数と留保を旧起点・訂正点・搬出点でV2と分けて再照合。①は `a_v2_payment_does_not_release_an_equal_inherited_v1_hold` を確認。

343035c894以降、Rust 17ファイル +594/−114、回帰5件追加。DB・署名・wire形式は維持。[99項目](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件は交代目録署名と再提示、全口閉鎖・Full通常受付、SDKの受付内中間状態再現が未完。R06系5件はさらに古い差替位置、全期間の提供者別履行・失権、IssuedSuccessの実原資と成熟、全額精算が残る。R05系2件は独立配布と実承認、記録と既払ダイジェストの形式、審査済み読取器・最終再計算器と原因別解除を保留。

構文検査はLLMarket Rust 1136、Python 116、TOML 8、lock 1、JSON 3、proto 1、復旧枝Rust 26、Studio Rust 30、TS 19、TSX 11。Studio 867deae変更なし。差分検査と統合先LLMarket 348a9547dc、Studio 44faee8への仮マージ成功。既存AGENTS.md変更を保全。[合成入力8件](t13-recovery-closure-api.md)は予算の予約不足で未送信。①は型検査・ビルド・[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds276)、R19独立監査・R63資源実測・R66性能を担当。公開操作・実資金操作・配備・pushなし。

<a id="handoff277"></a>
## 第277回　Pの登録・解除、登録取引の全入力、直接納入の支払、分岐後の未払予約

- bab79b8432・9549838585。資料提供費の照会と復元で、元Openの候補、実登録、投票順と各本人の署名を共通に照合する。原契約の作業枠から読取と署名検査を控除し、P原本・登録・検査余力不足から対価を消さない。元Caseの未決反証、完了Witnessと成熟を支払・閉鎖・読取・復元で確認する。①は `p_terminal_case_requires_its_exact_result_scope_and_liability` を確認。
- c72f5894d6・1e1783cebc。SDKはA・C・Jの元原資と後継の検査を本体と共有し、登録時の有効な役務予約、旧預託とBondの解放・burnを原契約で再計算する。①は `fee_suffix_and_successor_cannot_reuse_either_end_of_a_rotated_cursor`、`fee_index_matches_exact_points_and_never_treats_missing_as_empty`、`released_registration_burn_and_relay_quote_share_one_gross_fee`、`registration_before_native_pq_still_requires_the_positive_parent`、`partial_history_replays_the_debit_script_and_storage_mass_before_advancing` を確認。
- 0df6fe665f。直接納入で支払った主・参照費用を資料解放後にも累積索引と選択済みClaimから辿る。予約と実支払の二重計上を防ぎ、後続原資・復元・撤回・再適用で照合する。①は `released_direct_fees_stay_spent_for_first_exec_and_response_grants_until_detach`、`archived_direct_fee_locator_survives_release_and_replacement` を確認。
- 9f66ab62c3。独立原本に残る別枝の未払予約を各受付・搬出時に再照合する。①は `detached_holds_require_active_terms_at_each_acceptance_and_the_original_export`、`detached_reservations_recheck_shared_fee_inputs_and_wait_for_the_exact_original_policy`、`detached_legacy_source_uses_the_retained_commitment_without_guessing_an_index` を確認。

adb22e0d9b以降、Rust 19ファイル +812/−188、回帰6件追加。DB・署名・wire形式は維持。[99項目](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。R01系9件では新契約の交代署名・最終再提示・専用終了枠から全口閉鎖とFullへの接続、Cの受取人未確定分、SDKでの同一受付中の仮拘束の独立再現が残る。RFC-0010 §11.1の未割当wire・domainを旧r1へ流用しない。R06系5件では差替時の選択差分・支払原本の取得、全期間の提供者別履行・失権、IssuedSuccessの原資・成熟と全額精算が残る。R05系2件は復旧記録と既払ダイジェストの定義、審査済み読取器・最終再計算器、独立配布・承認と原因別解除を保留。市場と有償PQ起動条件は[第276回](#handoff276)どおり。

LLMarket Rust 1137、Python 116、TOML 8、lock 1、JSON 3、proto 1、復旧枝Rust 26、Studio Rust 30、TS 19、TSX 11の構文確認と差分検査に成功。Studio 867deaeは変更なし。統合先LLMarket 348a9547dc、Studio 44faee8への仮マージ競合なし。既存AGENTS.md変更を保全。[合成入力8件](t13-recovery-closure-api.md)は予算の予約不足で未送信。型検査・ビルド・[全46項目とTB1追加6群の実動](t13-recovery-closure-drill.md#funds277)、R19独立監査・R63資源実測・R66性能は①の担当。公開署名・実資金操作・配備・pushなし。

<a id="handoff278"></a>
## 第278回　native市場の到達範囲と精算履歴

[市場7行の入口と回帰](#handoff259)は静的確認済み。新契約の成熟した採掘報酬は責任解除と内部購入成立後に登録済みpayout_payloadへ直接付与。利用者の注文はmoe3_order.rsのauthenticated_first_payer_keyでML-DSA-87認証。通常のnativeウォレットだけでの一巡は[①の実証待ち](t13-recovery-closure-drill.md#funds278)。有償Falcon・native PQ登録とEVM非搭載ノードの併用は未達。paid_native_pq.rs、daemon.rs、consensus/mod.rsが既存所有者の占有照会を要求する。照会不能を空きと扱わず、独立したD07と既存EVM契約を維持した。

- bec13c86cd。Caseを終了する同じ差分でのみ対応するPを撤回する。元の抽選・票・担保を保全し、op6の原時刻を復元と照会で照合。op12に任意のP更新を許す処理を削除。①は `terminal_assigned_case_withdraws_exact_p_and_rolls_back_together` と `source_debit_never_rewrites_withdrawal_after_expiry` で欠落、別主体、時刻違い、票の切詰め、後払いによる再撤回を拒否し、順逆の状態根を確認。
- c2add254c4。SDKで支払と同一受付のBond登録出力、Stageの原資戻り、審査費の釣銭を分離。①は `full_registration_reserves_the_declared_index_even_without_a_committed_bond`、`raw_repeated_bond_locks_the_fee_even_if_absent_from_full`、`review_carrier_reopens_only_the_fee_change_and_never_tags_the_payee`、`same_acceptance_review_change_replays_both_fees_after_account_release` で指定出力と釣銭だけの拘束を確認。未取得の別搬送ブロック内の未採用宣言は未再現。
- 99d661105a。GC2復元で期限後の差替の主・参照費用をFirst、資料費、SOURCE、他Claim、実UTXOと照合。①は `selected_replacement_retires_both_inputs_only_after_its_child_and_reopens_on_detach` と `an_archived_parent_or_empty_slot_never_selects_replacement_fees` で選択子と撤回を確認。新規予約時に元要求行だけで差替ブロックを特定する経路は残る。
- 09b50a0644。選択予約を復旧の旧新原本にまたがって検査。①は `restored_and_live_writers_check_selected_reservation_inputs_and_change_across_archives`、`writer_refuses_a_reused_payment_transaction_or_fee_output_across_recovery_generations`、`tx09_snapshot_and_replay_forbid_shared_payment_and_fee_inputs_across_distinct_locks` で元本・費用の二重使用と不正な釣銭を拒否することを確認。

63c3a35414からRust 20ファイル +961/−74、新規回帰8件。DB・wire・署名形式は維持。Studio 867deae。LLMarket 348a9547dc、Studio 44faee8への仮マージ、構文と差分検査は成功。型検査・ビルド・回帰実行は①。合成APIは予算不足で8件プレビューのみ。

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部待ち2。R01系9件は§11の交代目録署名と搬送・最終再提示、全口閉鎖とFull通常受付、R06系5件は提供者別の全期間履行・失権・全額精算と外部IssuedSuccessの元UTXO・成熟、R05系2件は実配布と独立承認、支払原本、審査済み読取器・最終再計算器、原因別解除が残る。R19独立監査・R63資源実測・R66性能は①。

<a id="handoff279"></a>
## 第279回　Jの履行と原支出を同じ履歴で照合

- cd12dfa493・bca63f907f。未消費の終了と実Caseの両方で、replay_prover_tenures_v2から実支出の前、直後、次回支出または選択先端を照合。全額精算側の既存の明細、支払前後のAssignment、実UTXO支出、R2原本の検査を共用した。A・別Jの支払を挟んでもworkerの通し番号で1〜2件だけを開き、既得対価、本人の拘束残額、実手数料と一回消費を確認。①は `retired_service_uses_the_shared_numeric_tail_across_interleaved_accounts`、`personal_service_replays_one_atomic_debit_with_the_selected_r2_and_literal_worker_output`、`personal_service_rejects_a_payer_output_even_with_the_matching_transaction_id_and_r2`、`joined_service_reopens_the_actual_poster_tail_and_both_debits_across_ordinal_rollover`、`personal_case_replay_reopens_both_signed_images_at_the_original_rotation_budget` で連番境界、送付先変更、全保存点での誤った元本、直後のR2欠落、後段での回収と撤回を確認。
- 076649ec55。SDKで支払と登録のFull再計算時に同じ受付の全搬送ブロックを順次確認。GC2の既存の受付順を再利用。①は `sibling_coin_requires_its_signed_body_and_selected_location`、`empty_acceptance_group_still_locks_repeated_bond_but_not_its_change`、`own_node_scope_requires_parent_unique_sources_and_every_full_carrier` で空グループ、登録と釣銭、別搬送の原本不足を照合。非GC2は自ノードの観測に限る。
- 236ac3a0b6。GC2候補処理の成熟前に、新規EXEC・応答予約の該当入力から差替費用の元ブロックを特定。既存の主・参照支払行からメモリ上だけに索引を再構築し、正逆差分と資源予約に接続。選択祖先、ヘッダ、元差分が揃った場合だけ使用済みと判定。保存下限以前で差分取得不能なら保留。①は `funding_source_keeps_the_canonical_outpoint_hash_at_every_index_width`、`material_origin_index_rebuilds_from_carriage_and_pages_without_changing_the_root`、`new_exec_and_response_reservations_reopen_only_the_matching_selected_replacement` で既存形式、状態根、再取得と撤回を確認。
- 0aa08c7a8c。復旧対象の既払釣銭を別の払出手数料に使う場合、署名時点で元予約、支払原本、DAAと出力番号を照合。①は `signed_payout_reopens_the_fee_change_origin_before_using_an_older_pending_reservation` と `a_recovered_payment_cannot_use_post_import_fee_change_under_an_older_signature` で後発の支払と欠落を区別する。その他の入力には通常の取引・UTXO照合が必要。

83a46cdf04からRust 30ファイル +1261/−217、新規回帰9件。DB・wire・署名形式の変更なし。Studio 867deae。構文と差分、LLMarket 348a9547dc・Studio 44faee8への仮マージは成功。合成APIは共通予算不足で8件プレビューのみ。①が型検査・ビルド・[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds279)、R19独立監査、R63資源実測、R66性能を担当。

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部待ち2。R01系9件は§11の交代目録署名と搬送、最終再提示、全口閉鎖、Full通常受付、R06系5件は提供者別の全期間履行、失権、全額精算と外部IssuedSuccessの元UTXO・成熟、R05系2件は実配布、独立承認、支払原本、審査済み読取器・最終再計算器と原因別解除が残る。旧r1の受付権限、EVM非搭載時の[有償PQ起動条件](#handoff259)、公開発効は変更していない。

<a id="handoff280"></a>
## 第280回　native市場の到達点とA口・GC2の実支出

[市場7行と対象回帰](#handoff259)は静的確認済み。通常のnative送金と市場売買で利用者にEVM口座、EVM Gas、ブリッジ、市場用Falcon登録を求めない。新契約は成熟、責任解除と内部購入成立後に登録済み報酬先へPOSITIONを直接加算。売却・LMC受領・再使用と両IBDの同一会期実証は未実施。仮マージ先でもpaid_native_pq.rs、daemon.rs、consensus/mod.rsの既存所有者の占有確認が必要で、EVM非搭載時の有償Falcon・native PQ登録を伴う起動は未達。D07と既存のEVM機能を維持。

- 43f4da43cb。旧処理は直前のA支払IDと入力を追跡。現在は既存のAssignmentFundingProjectionV2を元の受理差分から取り出し、AとJの各支払直前と最終状態で同じ署名原資、4費目、留保、出力を照合。Openの初期値判定を共有し、JではAの残高を進めない。①は `interleaved_poster_history_requires_the_exact_written_reserves_and_tranches`、`expired_poster_refund_replays_both_legs_and_the_same_selected_cursor`、`personal_service_replays_one_atomic_debit_with_the_selected_r2_and_literal_worker_output` で同額の内訳相違、撤回・再適用とJの分離を確認。
- 8790581de3。G14OEXH1の主・参照費用を選択・順逆差分とVPの実支出照合に接続。解決後に同じ入力を予約する際も元差分を再読。①は `paid_exhaustion_reopens_two_fees_without_creating_supply_or_a_delivery`、`resolving_a_capacity_notice_does_not_release_its_fees_for_another_first`、`capacity_notice_keeps_its_single_coordinate_separate_from_an_offered_delivery` で支払と履行を分離。容量不足を個人の不履行としない。
- d982f328bd。SDKの原本取得不能を維持し、CLIのassignment-refund-quoteで既払またはJoinを指定した照会のみ任意の追跡を許す。Cの再見積と署名・配信直前も保留する。①は `nested_account_reads_preserve_only_the_typed_history_hold`、`incomplete_full_coins_can_be_reread_but_changed_signed_packets_cannot`、`assignment_history_follow_is_bounded_and_never_extends_a_live_quote`、`missing_assignment_history_is_not_a_refund_receipt_or_a_new_permission` で通常のエラーや不一致を再試行せず、世代変更で破棄することを確認。
- b34a99c174。停止中の旧発行者審査で一時資源不足を再読。①は `stopped_review_waits_for_a_read_but_never_repeats_a_handoff_write`、`stopped_handoff_retries_only_reads_and_never_reenters_staging`、`adoption_never_extends_the_original_window_on_restart_or_clock_failure` で原期限と承認の再照合、書込後の停止維持を確認。

5c3ebe45aaからRust 28ファイル +929/−144、新規回帰10件。DB・wire・署名形式は維持。Studio 867deae。構文・差分検査、LLMarket 348a9547dc・Studio 44faee8への仮マージは成功。合成APIは共通予算不足で8件プレビューのみ。型検査・ビルド・[全46行とTB1追加6群](t13-recovery-closure-drill.md#funds280)、R19独立監査、R63資源実測、R66性能は①が担当。

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部待ち2。R01系9件は§11の交代目録署名と搬送、最終再提示、全口閉鎖、Full通常受付。R06系5件は解決済み申告の全件追跡と保存下限外の実入金、提供者別全期間履行、失権、全額精算と外部IssuedSuccessの元UTXO・成熟。R05系2件は実配布、独立承認、支払原本、審査済み読取器・最終再計算器と原因別解除。旧r1の受付権限と公開条件は維持。

<a id="handoff281"></a>
## 第281回　有償native PQの履歴復元と選択した口座の照合

T13新規Genesis。第280回の d13734a946 の後に保存された5件を含む 072a0aa086 から再開した。旧復旧枝はローカルに残っておらず、5493c1c009、bb8fb7838b、1fab309e4e が専用枝の祖先であることを確認した。統合版5332e14bb7の②指示と全20 RFCの復元範囲を引き継ぐ。今回の対象はRFC-0001 §10.3・11.8、0009、0010 §8・9・11、0012、0015、0016、0018、0020。元の受付契約、署名・wire・DB形式、公開条件は維持。

### PQの復元と市場

8709f1c82c、f953d35832、65ec919fdf。従来の履歴検査はfresh_falcon_profileを選んだ時だけ起動していた。FreshPqHistoryは元の有償native設定を別に解決し、受理グループ・取引位置・署名本文から、再起動、順逆差分、Prunedの取込・配信用保存点で口座の変更を再検査する。初回挿入は認証済みの差分に限定。現在の空きから過去の登録を推定しない。元のnative停止時復旧とFalconの直接復旧禁止を区別する。元契約のないPQ行、別Genesis・選択位置・状態根は拒否。受理原本・発効時の親レジストリ不足なら再取得する。read_selected_pq_accountはPQ利用時だけflat照会を選択先端と実行状態根に固定し、隔離時の代替取得はSelectedAccounts::readで全体を再検査する。既存のUTXO預入、POSITION、未決精算、予約番号の検査を維持する。

①は private-integration-config と evm を含む候補で、次を照合する。

- `paid_native_restore_requires_its_own_network_and_activation_before_accepting_accounts`、`native_history_checks_opening_domain_and_original_recovery_contract`、`devnet_dual_authorization_to_falcon_carriage_and_rollback`。発効をまたぐ初回挿入、同一本文再送、元契約欠落、母体の異なる登録、変更した署名、旧契約の復元を区別する。
- `pq_occupancy_requires_a_committing_header_and_the_selected_execution`、`pq_flat_absence_requires_both_the_selected_tip_and_the_execution_root`、`reopening_requires_original_account_split_and_nonce_even_with_identical_backing`。旧版ヘッダー、異なるDAA・状態根・chain ID、同高の別枝を空きと判定しない。保有額ゼロの占有と預入の撤回も照合する。
- `paid_pq_trials_require_the_original_occupancy_and_recovery_floors_before_pinning`、`staging_rejects_a_different_branch_even_with_the_same_inner_root`、`falcon_replay_shares_one_allowance_across_groups_and_restarts_per_edge`。発効下限、取込世代とブロック単位の認可予算を維持する。

市場7行は静的確認済み。売却代金の再使用・撤回・再起動・両IBDの実証は①。現行の有償Genesisはpaid_devnet_baseがEVMを予定する。既知のpaid_native_pq.rs、daemon.rs、consensus/mod.rsに加え、misaka-rfc12-private-node.rsも両オプションにevmビルドを要求する。EVM非搭載の有償PQ起動は未達。EVM発効を外すだけではpalw_model_evmの発効整合も崩れ、既存の占有・預入・権限を確認できない。D07は独立に維持する。

### 原資・供給・復旧

- R01系。11b6faaa73、db9ee730ae、16c1108199、bb298f5392。SDKでJ支払前後のA口、合意側で直前の支出、報酬成功・返金時の4費目と固定役務の未払を照合。①は `personal_debit_does_not_reclassify_the_poster_refund_or_release_reserves`、`later_poster_debit_must_follow_the_observed_join_even_at_equal_daa`、`retained_poster_history_tracks_real_spends_in_order_even_at_equal_daa`、`worker_payment_and_failed_refund_preserve_their_distinct_r1_reserves`、`poster_service_preview_rejects_reinstating_a_paid_unit_or_overdrawing_the_due`、`poster_service_replay_discharges_the_exact_unpaid_amount_at_each_debit` で同一DAA内の実順、支払後の未払復活拒否、再適用を確認。新規の交代目録署名・搬送、最終再提示、専用終了枠と全口閉鎖、Full通常受付は未完。§11.1の未割当番号・domainを旧r1で代用しない。
- R06系。072a0aa086、674c0e98fb、23dc7d5c88。解決済み申告の削除差分から資料の座標・長さ・署名本文と元の両費用を再照合。①は `resolved_capacity_reopens_the_removed_coordinate_and_both_original_fees_on_a_tied_daa`、`resolved_capacity_fees_share_one_retired_input_set_with_selected_replacements`、`resolved_capacity_pairs_enter_the_physical_trail_once_without_extending_the_delivery_search`、`notice_resolution_matches_the_same_signed_leaf_for_supplies_and_replies`、`pruned_capacity_notice_keeps_both_conflict_checks_without_a_physical_turn` で差替と元入力の競合、同額別資料の拒否、下限前に受付・下限後に解決した場合の二重使用拒否を確認。保存下限以前に解決した履歴、範囲外の実入金、提供者別の全期間履行・失権・全額精算、IssuedSuccessの原資と成熟が残る。
- R05系。464eb0ae64、8a18846071。審査と復帰後のwriterで元予約、実際の両入力、手数料、受付ブロックとDAAを選択履歴と照合。①は `reviewed_payment_checks_intermediate_pending_capacity_without_inventing_a_same_block_order`、`selected_payment_terms_bind_lock_payment_and_snapshot_without_reusing_an_unpaid_check`、`displaced_export_still_needs_the_selected_contract_when_no_new_reservation_was_added`、`signed_fee_change_requires_the_selected_original_reservation_at_the_reviewed_cut`、既存の `detached_reservations_recheck_shared_fee_inputs_and_wait_for_the_exact_original_policy` で中間上限・元契約の再取得・署名後の釣銭拒否を確認。実配布・独立承認、既払ダイジェスト定義、審査済み読取器・最終再計算器、停止原因別解除は未完。

### ①への受渡し

LLMarket実装末尾 65ec919fdf。再開後はRust 24ファイル +627/−128、新規回帰8件。第280回からはRust 41ファイル +1721/−251、新規回帰18件。Studio 867deae は変更なし。LLMarket dd1427441d・Studio 4ea180a からの現存差分で Rust 1153・30、Python 116、TOML 8、lock 1、JSON 3、proto 1、TS 19、TSX 11を構文確認。include!の式断片1件は関数内で確認した。差分検査成功。仮マージ先はLLMarket 348a9547dc・Studio 44faee8、競合なし。既存AGENTS.mdを保全。[合成入力10件](t13-recovery-closure-api.md)は共通予算不足で未送信。型検査・ビルド・回帰実行・[実動](t13-recovery-closure-drill.md#funds281)、R19独立監査・R63資源実測・R66性能は①が担当。公開操作、push、実マージなし。

[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。今回の部分修正だけで親課題を完了扱いにしない。

<a id="handoff282"></a>
## 第282回　役務交代後の実提出量と口をまたぐ支払原本

第281回 `752c1aef71` から、復元専用枝を取り込んだ `codex/t13-implementation-finish92` で継続。LLMarket実装末尾 `5cd07d6493`、Studio `867deae` は変更なし。T13新規Genesisを対象とし、T12移行は対象外。市場利用者のnative経路は実証待ち。EVM非搭載時は有償PQの占有状態を空と見なさず起動拒否を維持。独立認可、公開発効とQF1の条件は変更なし。

### ①の対象回帰と期待値

- R01系のCourt。 `2f4a8f0f44` は元のWitnessと署名frameから退任者の試行数・提出量を後任の最初の試行時に繰り越す。個人上限は担当別、Case全体は二つの合計で照合。 `case_submissions_reconcile_every_retired_prefix_after_two_handovers_and_a_retry` と既存の `late_retired_frames_stay_in_the_original_submission_limit_after_handover` で同じ役務の再試行、交代後の旧試行、二度目の交代、巻戻し、桁あふれを確認。失敗frameの提出料と完了した検査数量を区別する。
- R01系のA口。 `c0594b41c4` は次の通し番号を決める書込と履歴再生で、先行J口の実入力、金額、署名者に対応する宛先、一回消費、受理順を再確認。J分はAの残額から引かない。 `poster_replay_requires_the_intervening_join_debit_and_worker_marker_on_both_walks` と既存の `poster_writer_counts_only_its_own_earned_units_before_and_during_a_spend` で原本不足・金額・受取先・別の入力を拒否。正しい原本の復元後は適用・撤回の両方を許す。
- R01系のSDK。 `1e07e1b347` の `observed_assignment_join` で当初workerの署名・役務と後続Join、未払口のR登録、共通通し番号の直前行と一回消費記録を再取得。 `join_retirement_follows_the_next_accepted_join_not_a_payment_or_metadata`、`shared_service_tail_preserves_the_prior_account_and_once_across_ordinal_rollover`、`join_service_cannot_reaccrue_after_both_fixed_units_were_paid` で退任の境界、255→256の支払順、固定二役務の再請求拒否を確認。Aの個別支出再計算、同一ブロック内の中間状態、新版の目録署名、再提示、未割当Cの担当原本、全口の閉鎖・Full通常受付を継続。未割当の署名用途・搬送を既存契約で代替しない。
- R06系。 `738a9780a9` は `post_custody → retained_suppliers → check_gc2_supplier_prefix_v3` で選択保存点を再照合。 `supplier_prefix_preserves_the_paid_owner_across_pending_answer_and_unresolved_lock`、`original_supplier_case_keeps_the_same_root_and_both_charges_after_payload_release`、`later_change_cannot_rewrite_a_pinned_empty_opportunity_or_create_earlier_funding` で本人・資料・担保・両費用・原期限を保存し、機会の後付けを拒否。保管者別の全期間履行・失権確定、元payerへの返還、既払と全額精算、IssuedSuccessの原資・成熟が残る。旧履歴の保存下限前の実入金は別途照合。
- R05系。 `568fb0ced6` は停止審査で両点の全原因を読み、承認不足や選択変更を一時待ちより優先。 `stopped_review_never_retries_a_mixed_rejection_as_a_temporary_read`、`temporary_cause_reads_keep_the_first_wait_and_recheck_both_points_on_resume` で順序を変えても停止を維持し、一時待ちだけの場合に両点を取り直す。独立配布・承認、記録読取器と既払再計算器、原因別解除と全writer復帰は未完。
- 台帳。 `5cd07d6493` の `python3 -B scripts/drills/t13_closure_coverage.py` で[5表の採択686件と全20行の復元](t13-recovery-closure-matrix.md#coverage282)を再集計。 [99行](t13-implementation-finish92.md)の実装確認80、要修正16、検証のみ1、承認・外部入力待ち2は据置。46試験IDの参照を確認。①は `test_separate_implementation_recovery_and_restore_denominators` と `test_stale_recovery_link_cannot_replace_a_different_requirement` で別母数と誤参照の拒否を確認する。

### 静的確認と実動の分担

Rust 15ファイル +834/−62、回帰10件追加。Pythonは台帳点検と回帰2件を追加。LLMarket `dd1427441d`・Studio `4ea180a` からの現存差分でRust 1155・30（式断片1件は関数内）、Python 118、TOML 8、lock 1、JSON 3、proto 1、TS 19、TSX 11を構文確認。差分検査成功。仮マージ先はLLMarket `348a9547dc`・Studio `44faee8`、競合なし。既存のAGENTS.mdは保全。 [合成入力8件](t13-recovery-closure-api.md)は予算予約に足りず未送信。型検査・ビルド・回帰実行・[実動判定](t13-recovery-closure-drill.md#funds282)・R19独立監査・R63資源実測・R66性能は①へ引継ぎ。署名、実資金操作、配備、公開発効、push、実マージなし。

<a id="handoff283"></a>
## 第283回　交代後の個人別上限、A口支払履歴、資料解放と復旧の時計

第282回 `2194f630e0` から復元専用枝を統合済みの `codex/t13-implementation-finish92` で継続。LLMarket実装末尾 `49ddc0012f`、Studio `867deaeae5` は変更なし。T13新規Genesis。T12移行は対象外。市場7件は静的確認まで。EVM非搭載の有償PQ起動は占有原本が必要なため拒否を維持。D07、公開発効、QF1の条件は不変。

### ①の対象回帰と期待値

- R01系の交代。 `6f6ce64cd8` は通常受付の `find_prover_step` と保存履歴 `check_case → RetainedCaseFundingV2` で個人別の署名上限を共用。 `retained_join_charges_late_rejections_and_retries_to_the_original_personal_budget`、`retained_personal_cursor_requires_exact_original_bytes_and_drops_detached_attempts` で初代とop13交代、旧試行の遅着・拒否、再試行、総計と個人の提出量・件数、分岐撤回後の再読を確認。上限のない入力や集計不一致を通さない。
- R01系のSDK。 `36d60fcc96` の `observed_assignment_join → partial::check → poster_debit` でJ口と同じ選択履歴からA口の固定役務費、実入力、外部手数料・釣銭、受取先、R・R2と消込を再取得。 `poster_service_reopens_the_exact_fee_and_worker_reserves_before_and_after_a_join`、`poster_service_cannot_reinstate_a_paid_unit_inside_the_same_receipt` で支払額だけを未払額から減らし、報酬・担保の変更と同じ役務の復活を拒否する。
- R01系の成功・不成功。 `49ddc0012f` はop12の実出力と各消込、直前のUse・Case・P、A口の全残高と後継出力を照合。成功時はResultの選択位置と前後の担保にある支払先を確認。不成功時は報酬原資と余剰の別々の消込を一つの返金出力に突合。 `joined_poster_decision_keeps_capital_and_requires_both_return_sources`、`joined_poster_refund_merges_two_sources_into_one_output_in_selected_order` で原資の片落ち・重複、別のFinish、担保の解放、分割出力、異なる支払種別の同時混載を拒否。SDKの観測は支払権限を与えない。合意側は引き続きResult直前の実行状態を使用。同一ブロックの中間状態など必要な履歴が得られない場合は保留して再取得。新版目録の署名用途・搬送、未割当C、全口の終了とFull通常受付が残る。
- R06系。 `e55e15dd66` は `Entry::check_native_release` で拘束・返金・裁定・復元の原資、世代、最終部分の署名済み受取人とブロック末尾を再照合。 `a_balanced_ruling_does_not_authorize_another_native_release_or_adjudicator`、`a_mid_block_sweep_cannot_unlock_custody_or_fund_a_native_refund_after_restore`、既存拡張 `storage_reopen_requires_the_original_publication_and_held_first_after_release` で金額一致だけの別解放やブロック途中の掃出しを拒否。個別保管者の全期間履行と失権の原本、原資別全額精算が残る。放棄や時間経過から不履行を推定しない。
- R05系。 `f0b62eb90f` の `Opening::preflight` と `recompute_observed → History::reconstruct` は継承支払・予約、署名、釣銭の元時点を照合。 `signed_recovery_change_must_predate_the_first_known_clock_after_an_empty_signing_edge`、`signing_bounds_combine_the_latest_funding_without_requiring_a_distinct_payment_daa`、既存の `reviewed_replay_uses_the_old_inner_signing_root_and_rejects_another_root_before_attestation` で同一DAAを許し、未来の原資と別の署名根を拒否。署名時の時計欠落時は次の既知時点を上限として扱う。独立配布・承認済みの原本読取、既払の再計算確定、停止原因別の解除と全writerの復帰は未完。

### 静的確認と引継ぎ

Rust 23ファイル +1162/−140、回帰10件追加。LLMarket `dd1427441d`・Studio `4ea180a` からの現存差分のRust 1156・30（式断片1件は関数内）、Python 118、TOML 8、lock 1、JSON 3、proto 1、TS 19、TSX 11を構文確認。差分検査成功。仮マージ先はLLMarket `348a9547dc`・Studio `44faee8ea8`、競合なし。既存のAGENTS.mdの変更を保全。[合成入力8件](t13-recovery-closure-api.md)は共通予約不足でプレビュー照合まで。 `python3 -B scripts/drills/t13_closure_coverage.py` で[99行](t13-implementation-finish92.md)と[5表・全20行](t13-recovery-closure-matrix.md#coverage282)を再集計。実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。型検査・ビルド・回帰実行・[実動判定](t13-recovery-closure-drill.md#funds283)、R19独立監査・R63資源実測・R66性能は①に引継ぎ。署名・実資金操作、配備、公開発効、push、実マージなし。

<a id="handoff284"></a>
## 第284回　初回構成と共通R30・R05

第283回 `0321a23908` から復元専用枝の統合先 `codex/t13-implementation-finish92` で継続。実装末尾 `88b8dcb5ad`、Studio `867deaeae5` は変更なし。T13新規Genesis。T12移行は対象外。

### 初回構成の前提と適用範囲

初回の実装対象は最小検証GC2、条件付きUTXOによる共通精算、Native市場とWallet。EVM非搭載ノードの有償PQ起動は別工程とし、`paid_native_pq.rs` の占有原本照合・D07の独立認可を維持。市場7件は静的確認まで。QF1のREVIEW_HOLD・公開発効・公開Genesisの値は変更していない。

統合側の調査 `evidence/finish92-scope-283.md` と起動処理 `ba0326b262` の `direct_launch.py` を確認。隔離側は最小GC2採用時に親4台、Genesis、起点、基底profile、以前の設定・予定・識別ID、発効DAAを照合する。①は固定候補の実値と未決債務を別途確認する。実際の初回Mainnetの契約や署名をここで決定していない。

| 条件 | 取扱い |
|---|---|
| RFC-0010 §11.1 の新規Openを採用しない | R01・R02・R20〜R25の8行を保留。`config/params/validation.rs → validate_palw_positive_assignment_v2` は発効設定を拒否。 |
| RFC-0009 §15 の従来型GC2CRT03を採用しない | R09・R10・R13・R14・R17・R26の6行を保留。`court_v3/registration.rs` のRELEASESは空、check_profileは最小GC2発効中の登録を拒否し、admitは許可のない版指定を拒否。最小GC2自身のCourt・反証・回収・返金は対象に残す。 |
| 発効済み・予定あり・受付済みの履歴や債務あり・原本不明 | 契約ごとに除外を取り消し、元の版・時計で再照合。未確認なら保留して再取得。旧債務や保全停止を消去しない。 |

`9317fcb3e0` の `scripts/drills/t13_closure_coverage.py` で[99行](t13-implementation-finish92.md)の実装確認80、要修正16、検証のみ1、承認・外部入力待ち2を維持。両契約が対象外との条件を満たした場合の別集計は80/85（94.1%）、要修正R30・R05、検証R66、外部R19・R63。`test_minimal_projection_requires_explicit_absence_and_preserves_shared_work` は未知・片方・両方の母数99・91/93・85を確認する。集計は発効判定も実動合格も付与しない。

### ①の優先回帰と期待値

- 起動境界 `fe8db8b920`。`minimal_launch_cannot_arm_an_assignment_by_scheduling_its_probe`、`minimal_activation_never_supplies_a_conventional_court_release`、既存 `historical_registration_cannot_supply_a_missing_or_nested_court_signature`。予定だけで受付を許可せず、発効前後で誤登録と告知を拒否する。
- R30 `21488530b7`・`88b8dcb5ad`。`minimal_review_fee::validation::validate_state` は支払ごとに取引を一度だけ取り出し、入力の組をOriginalの実払と照合。`check_delta` と `review_change` で解放点・直前の釣銭と順序を再照合。`one_review_input_cannot_fund_two_payments_or_an_original_fee`、`review_release_can_share_the_last_acceptance_but_never_precede_it`、拡張 `same_acceptance_review_change_replays_both_fees_after_account_release` で同一DAA、最終支払と同じ選択点での解放、別出力の使用を許し、二重使用・時計逆行・解放後の変更を拒否。
- R30 `ba2f9ca94b`・`88b8dcb5ad`。`minimal_supply_accepts_open → record_probe → authenticated_supply_from_route`。供給開始の2入力に未決Job・役務料の釣銭・担保・予約を流用できない。競合時は通常要求への移行を拒否。`startup_postage_preserves_pending_original_and_review_change_on_either_input`、`startup_coordinates_never_reuse_a_prior_debit_even_across_payment_roles` で各座標の実支払と参照料を再読し、同一人の別出力を許容する。
- R30 `fdd8599ff3`。`bmr1/qf1/accounting/restore/payments`。`restored_reporter_tranche_cannot_reserve_model_quota_or_another_liability`、`restored_reporter_window_advances_only_after_drain_and_never_beyond_the_tip` で実回収由来の分割待機に別予算・モデル枠・新しい担保責任がないことを確認。待機時は発生DAA＋W、支払後は発生から先端までの実払可能時点＋Wに限定。実際のcoinbase出力と全原資・未発行予約、撤回後の実残高の一致は引き続き要確認。
- R05 `dabedc5949`・`82fba3d492`。`Approved::check → inherited_external → Assessment::conclude` と `stopped_attempt → adopt`。`historical_payment_replay_keeps_the_anchor_clock_separate_from_a_later_export`、`stopped_handoff_reopens_the_owner_after_review_before_any_staging`、既存 `stopped_handoff_retries_only_reads_and_never_reenters_staging`。原時点の署名根と選択位置を保持し、履歴再生後・書込み前に所有者を再確認。世代が変われば停止し、読取不足のみ原期限内に再審査。独立配布の承認原本、最終既払照合、全原因の解除と全writerの復帰は未完。

### 方針変更前の成果の保全

追加契約の個別実装は保留。既存差分の回帰は互換確認用。初回構成の受入件数に加えない。

- `c0ef03ad51`・`5dba04cd86` はJoin後に未使用で閉じたA口の返金、固定役務の原期限、成功・失敗時の元本と留保。`joined_unused_return_keeps_original_fee_and_capital_until_full`、`joined_unused_close_requires_each_nonempty_source_once_in_payer_order`、`joined_poster_window_distinguishes_retention_from_decisions_and_open`、`r1_refund_preview_must_not_spend_the_same_principal_after_an_earlier_decision`、`restored_worker_decision_is_a_separate_spend_with_its_own_reserves`。作業途中だった履歴再読5ファイルは `codex/t13-deferred-assignment-284` の `c42f0a3ef6` に退避し、初回候補に含めない。
- `ccb34a1f4e` は従来型の資料解放と交代前の原資照合。`a_generic_provider_failure_cannot_create_a_native_payment_or_checkpoint_refund`、`retired_storage_is_checked_before_the_first_payment_of_a_successor`、`checkpoint_queue_reopens_the_whole_service_prefix_without_spending_provider_reserves`。一般の停止事実から特定の不履行や返金を導かない。

### 静的確認と担当境界

第283回からRust 30ファイル +1227/−140、Python 2ファイル +41、追加回帰Rust 18件・Python 1件。LLMarket `dd1427441d`・Studio `4ea180a` からの現存差分Rust 1164・30（式断片1件は関数内）、Python 118、TOML 8、lock 1、JSON 3、proto 1、TS 19、TSX 11を構文確認。差分検査と仮マージ先LLMarket `348a9547dc`・Studio `44faee8ea8` に競合なし。作業中のAGENTS.mdは保全。[合成入力10件](t13-recovery-closure-api.md)は共通予約不足でプレビュー照合まで。型検査・ビルド・回帰実行・[実動](t13-recovery-closure-drill.md#funds284)は①の担当。独立監査R19・実機測定R63・並列比較R66を保持。会期、実マージ、署名・資金操作、配備、公開発効、pushなし。

<a id="handoff285"></a>
## 第285回　最小GC2の実原資、立証者への分割支払、独立復帰後の再読

第284回 `439a3d8c98` から `codex/t13-implementation-finish92` で継続。LLMarket実装末尾 `f7bebdf065`、Studio `867deaeae5` は変更なし。T13新規Genesis。前回の[初回構成](#handoff284)を維持し、限定Assignment・GC2CRT03の個別実装は保留。発効・予定・継承債務・原本不明があれば契約別に対象を戻す。EVM占有原本、D07、QF1のREVIEW_HOLDと公開条件は維持。

### ①の対象回帰と観測

- R30 `c6baaa0a25`。冷起動、Pruned提供・取込、復旧時の `check_restored_custody_v1 → check_restored_minimal_job_fees_v1`。仮想差分の手前に戻した選択UTXOと、JobごとのOriginal・役務料の2入力を照合。原受付時の成熟、金額、payer、未受理のOriginalの入力原本、支払済入力の消費、選択済支払の残存出力と拘束中の釣銭を確認する。解放済みの釣銭・通常の受取出力は後続支出を許容。読取失敗を未存在扱いしない。`cold_job_fee_custody_requires_both_coins_only_on_the_selected_holding_branch`、`fee_source_must_have_matured_at_admission_and_change_is_never_coinbase`、`selected_fee_restore_checks_spent_input_optional_service_and_held_change_separately`、拡張 `same_acceptance_review_change_replays_both_fees_after_account_release` で確認。2回目の支払入力は1回目の実釣銭の受理DAA・金額・所有者から再構成した原本と一致すること。
- R30 `9d82d35255`。`minimal_review_fee::validation::validate_state` は通常の差分再確認と復元時に、独立Jobの支払済Originalを役務料と同じ入力集合に登録する。`distinct_paid_originals_cannot_spend_the_same_coin_after_both_locks_are_gone` で両Jobの読込順を入れ替え、同一入力の二重使用を拒否し未使用の解放後は再予約を許す。旧版だけの履歴は当初の判定を維持。
- R30 `33188dcf1e`。最小GC2の `reserve_material_batch → accept_material_reply` と `check_delta_receipts → Postage::from_delta` で本体と任意の参照料を対応付ける。`material_fees_preserve_unpaid_job_inputs_and_the_original_supplier_owner`、`one_batch_debit_covers_its_coordinates_but_cannot_fund_their_reply_references`、`undo_and_redo_reopen_the_same_material_reference_against_the_original_request`。複数座標の一括要求、同一payerの別出力と当該Claim用応答入力は保持。応答への再流用、他の拘束原資の消費、撤回時の片残りを拒否。搬送手数料から新たな返金権を作らない。
- R30 `f7bebdf065`。`check_payout_body_v1 → check_retained_drain_v1 → check_restored_reporter_drain_v1` で、同じ選択差分の実回収由来の立証者分とcoinbaseの出力位置を照合。`restored_reporter_credit_requires_the_funded_increment_then_seal_then_queue`、`restored_reporter_drain_pairs_the_exact_queue_and_hold_on_each_selected_branch`、`selected_reporter_parts_need_their_own_coinbase_ranks_and_accepted_utxos`。一回消費記録、受領枠、待機列、支払順、再利用期限を同一DAAの別ブロックでも区別。Pruned境界で保持差分がなければ元の一致済みスナップショットで判定し、過去の個別実払の証跡には算入しない。必要な個別履歴はArchival等から再取得して照合する。
- R05 `f1389e8a4a`。`VerifiedPayments::check_opened` を復帰直前、復帰後のwriterと支払履歴再読に接続。`recovered_writer_rechecks_endpoint_and_native_payment_roots_without_promoting_receipts`、`recovered_writer_checks_both_reservation_clocks_against_native_payment_history`、`live_v1_reacceptance_at_an_archive_endpoint_requires_its_exact_original`。独立確認した旧点・訂正点・出力点と実際に読み直した支払点の内部状態root・DAAを照合。V1・V2再予約の時計とV1原本を再確認し、受領書だけから署名権を復帰させない。

### 引き続き確認する条件

R30は直接反証から個別回収・原資別返金までの終端、未発行予約と実支払、後続支出・再編・再起動・両IBDの一貫性が残る。R05は `trust/review.rs` の `APPROVED` と `review/payments.rs` の `INDEPENDENT` が空。独立配布物・対応する読取器と再計算器、原因別の全停止解除と全writerの切替は未確認。既存の停止を維持し、承認原本を合成しない。R19の独立監査、R63資源測定、R66並列比較は別判定。

第284回からRust 22ファイル +1079/−72、回帰13件追加。[99行](t13-implementation-finish92.md)は80・16・1・2、条件付きの初回構成は85行中80行の静的確認を維持。LLMarket `dd1427441d`・Studio `4ea180a` からの現存差分Rust 1170・30（式断片1件は関数内）、Python 118、TOML 8、lock 1、JSON 3、proto 1、TS 19、TSX 11の構文・差分確認済み。仮マージ先LLMarket `348a9547dc`・Studio `44faee8ea8` に競合なし。既存のAGENTS.md差分を保全。[合成入力8件](t13-recovery-closure-api.md)は予算不足でプレビュー照合まで。①が型検査・ビルド・回帰実行と[全46行・TB1追加6群](t13-recovery-closure-drill.md#funds285)の実動を管理。実マージ・署名・資金操作・公開発効・配備・pushなし。

<a id="handoff286"></a>
## 第286回　直接反証の回収、役務費の解放と独立復帰の停止条件

第285回 `6a3a5230d1` から `codex/t13-implementation-finish92` で継続。LLMarket実装末尾 `1ce79e82ec`。Studioは `867deaeae5` のまま。T13新規Genesis向けの[初回構成](#handoff284)で限定Assignment 8行・従来型GC2CRT03 6行を条件付き保留。`validate_palw_positive_assignment_v2` は発効設定を拒否し、`court_v3/registration.rs` の RELEASES は空で最小GC2との併用も拒否する。予定・発効・既存債務がある場合は該当契約を対象へ戻す。原本不明なら保留し再取得する。既存実装、EVM占有原本の照合、D07の独立認可、QF1のREVIEW_HOLD、公開条件を維持。

### ①の対象回帰と期待結果

- R30 `e3ca909a20`。`a_restored_idle_review_lock_cannot_survive_its_first_debt_free_sweep`、`early_fee_release_requires_an_already_unexecuted_job`、`fee_seal_orders_real_receipts_even_on_a_daa_plateau`、`restored_fee_release_needs_its_selected_clock_and_cannot_borrow_a_future_seal`。通常の `minimal_review_fee::sweep` と復元で同じ役務債務を確認。署名受理より前や同じ点の支払、同じblue scoreで異なるブロック、先の精算記録、時計と整合しない解放を拒否。未実行による早期解放は先行する未実行記録が必要。未払のある残額は拘束を継続し、遅着分で確定済みの補填額を増やさない。債務なしで期限を過ぎた古い拘束の復活を拒否する。既存の `independent_round_` と `reimbursement_uses_acceptance_cutoff_and_excludes_transaction_fees` も実行。
- R30 `7063874693`。`collected_review_lots_release_only_their_remainder_and_restore_exact_pointers`、`individual_court_reserve_forfeits_only_after_reveal_and_counts_only_the_reserve`。反証の原署名者・決定・元lotと回収記録を相互照合。G14とGate Cでゼロ・部分・全額の回収後に残額だけを解放する。回収済み全額を再度減算しない。開示期限の最終点まで立証者分を保全し、期限後の失権を初期burnと区別。受付時の配分規則を維持。
- R30 `1ce79e82ec`。`broken_or_absent_supplier_funding_never_becomes_an_unfunded_release`、`exhausted_supplier_fee_keeps_both_change_outputs_until_release_and_restores_the_original_pair`、`pending_material_still_needs_both_inputs_and_its_original_duty`、`pre_minimal_fast_source_keeps_its_original_supplier_contract`、`reserved_reply_requires_both_current_legs_in_signed_order_with_their_own_caps`。最小GC2の供給者について応答と参照の入力順、支払上限、両方の釣銭、BMR責任を確認。残り手数料枠ゼロでも未解放の入力を再利用しない。未決要求のない責任終了後に両方を解放し、後続Claimへの再割当と撤回を確認。旧契約は元の版を用いる。
- R05 `d9c8ab53d4`。`cold_writer_defers_payments_until_every_local_cause_is_superseded_on_the_same_cut`、`cold_writer_retries_only_missing_observations_and_rejects_a_repeated_waiting_cause`、`cold_writer_stays_stopped_on_an_observed_notice_even_when_another_read_waits`。`remediation::recheck → Assessment::for_writer` で承認された全原因と選択点を照合。未解消の通知、保全喪失、選択Fault等が判明したら、他の一時待ちがあっても支払再生・書込み移行前で停止。待ちだけなら再試行し、重複や選択点の変更を受け入れない。支払原本と最終承認の確認は引き続き必要。

### 保留と次の確認

R30は実署名付き反証から個別回収・返金・未発行予約・後続支出の整合、全応答履歴からの連続した釣銭と残枠の復元、履歴欠落からの再取得と再編・再起動・両IBDを継続確認。選択先で照合できる時点と時計には限界があり、Pruned境界に保持差分がなければ過去の個別支払の実証に使わない。R05は `trust/review.rs` の APPROVED と `review/payments.rs` の INDEPENDENT が空。承認済み独立配布、読取器・再計算器、配布競合以外の原因ごとの復帰と全writer切替は未確認。隔離範囲を維持し、公開権限を追加しない。R19独立監査、R63資源測定、R66性能比較も別判定。

第285回からRust 20ファイル +1154/−114、追加回帰14件。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。初回の条件付き集計は85行中80行の静的確認。LLMarket `dd1427441d` とStudio `4ea180a` からの現存差分でRust 1175・30（式断片1件は関数内）、Python 118、TOML 8、lock 1、JSON 3、proto 1、TS 19、TSX 11の構文・差分確認済み。仮マージ先LLMarket `348a9547dc`・Studio `44faee8ea8` に競合なし。 既存のAGENTS.md差分は保全。[合成入力8件](t13-recovery-closure-api.md)は予算不足でプレビュー照合まで。①が型検査・ビルド・対象回帰と[全46行・TB1追加6群](t13-recovery-closure-drill.md#funds286)を実施。実マージ、署名、資金操作、配備、公開発効、pushなし。

<a id="handoff287"></a>
## 第287回　最小GC2の供給者原資、未発行枠と独立復帰の書込み元

第286回 `e335cba0d1` から `codex/t13-implementation-finish92` で継続。LLMarket実装末尾 `edd047f276`。Studioは `867deaeae5` のまま。T13新規Genesis向けの[初回構成](#handoff284)で限定Assignment 8行・従来型GC2CRT03 6行を条件付き保留。`validate_palw_positive_assignment_v2` は発効設定を拒否し、`court_v3/registration.rs` の RELEASES は空で最小GC2との併用も拒否する。予定・発効・既存債務がある場合は該当契約を対象へ戻す。原本不明なら保留し再取得する。EVM占有原本、D07の独立認可、QF1のREVIEW_HOLD、公開条件を維持。

### ①の対象回帰と期待結果

- R30 `ad6fce6f34`。`minimal_change_follows_spent_pairs_across_tied_clocks_and_mixed_payers`、`minimal_change_rejects_split_pairs_reused_debits_and_reversed_clocks`、`minimal_pair_journal_cannot_leave_an_intermediate_owner_on_either_replay_direction`、`minimal_response_edge_charges_only_the_original_supplier_and_preserves_zero_allowance`。選択状態を復元する `visit_minimal_supplier_funds` はClaim単位で作業領域を予約。要求の一括支払、開始時の直接供給、第三者負担と担当者本人の実費を分離し、元の2入力から実際の支出順に両方の釣銭と残枠を復元する。同じ時刻でも順序を失わず、片側変更、重複、逆行を拒否。再適用と撤回で元の担当者、両方の予約と残枠が一致すること。
- R30 `4008b162a9`。`supplier_child_reconciles_real_spends_and_change_at_acceptance_not_publication`、`supplier_debits_belong_to_the_security_parent_and_original_positions`、`supplier_original_is_required_until_release_and_cannot_reappear_after_payment`、`supplier_tip_allows_pending_or_both_exact_virtual_debits_and_change`。`check_restored_custody_v1 → minimal_supplier::check` で元の署名付き応答と参照、受付位置、UTXOの名義・額・生成DAA、後続支出を照合。先端に残る応答は仮想受理なし又は両方受理済み。片側だけの仮想支払を拒否。Prunedの提供・取込、履歴再取得とArchivalで同じ選択子を確認する。
- R30 `edd047f276`。`supplier_selection_tracks_both_live_outputs_even_when_no_quote_remains`。`palw_locked_bond_outpoints_with_point_v1_impl` からWalletと通常のJob原資選択へ現行2入力を渡す。支払残枠ゼロでも責任終了まで除外し、片方だけの消失や余分な予約は読取失敗。正規供給者は `palw_qf1_supplier_reply_funding` で元の入力と当該Claimの現行ペアを確認する。
- R30 `cda4b5064a` と `ad6fce6f34`。`expired_exec_returns_reward_room_once_for_a_distinct_follow_on_job`、`expiry_checks_every_exec_owner_and_issuance_before_releasing_the_first_job`、`expiry_replay_pairs_each_receipt_with_its_actual_reward_debit_and_due_delete`。最小GC2で未発行枠を返す前に元Job、EXEC、発行履歴と原期限を照合。`finish_minimal_expiry` は再生前後の両側、`check_minimal_expiry_prefix` は読取済みの範囲について、モデル、担保、短期枠の減額と一つの期限切れ記録・索引削除を照合。既返却時のゼロと後続Jobによる再利用を許し、新規通貨を作らない。
- R05 `8ad93fd667`。`missing_writer_during_signing_withdraws_both_leases_without_creating_a_stop_cause`、`only_the_published_factory_processor_can_announce_an_external_writer_cut`、`receipt_rejects_a_retired_writer_after_freshness_before_the_journal_callback`。同期読取先と現に公開中の書込み元を分離する。`gc2_publication_ready_v1` と受領書の記録直前に現writerと支払検証を確認。現writer消失時は署名用の両権限を撤回し、停止原因を捏造しない。独立原本と同じ選択点を再確認できるまで保留する。

### 保留と次の確認

R30の資金選択除外は通常送金の全入口での合意拘束を保証しない。`palw_v2_locks_and_tb1_inputs → populate_selected_funding` には供給者ペアの支出条件が未接続。応答記録時には予約は釣銭へ移り、実際の支出受理は選択子になる。正規の応答と参照を一体で検査し、同じ候補内の後続消費・別用途・手数料への流用を拒否する必要がある。リレーとテンプレートの事前確認も照合する。RFC-0012 §13.5に従い全入口で強制できない契約は発効対象外。旧契約に遡及せず、発効値を追加していない。履歴差分のない時点では既返却の正確な額を推定しない。実署名付き反証から回収・返金、選択子の支払原本とPruned境界での再取得も実証待ち。

R05は `trust/review.rs` の APPROVED と `review/payments.rs` の INDEPENDENT が空。承認済み独立配布、読取器・再計算器、配布競合以外の原因ごとの復帰と全writer切替は未確認。隔離範囲を維持。R19独立監査、R63資源測定、R66性能比較も別判定。

第286回からRust 19ファイル +1620/−33、追加回帰15件。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。初回の条件付き集計は85行中80行の静的確認。LLMarket `dd1427441d` とStudio `4ea180a` からの現存差分でRust 1180・30（式断片1件は関数内）、Python 118、TOML 8、lock 1、JSON 3、proto 1、TS 19、TSX 11の構文・差分確認済み。仮マージ先LLMarket `348a9547dc`・Studio `44faee8ea8` に競合なし。既存のAGENTS.md差分は保全。[合成入力8件](t13-recovery-closure-api.md)は予算不足でプレビュー照合まで。①が型検査・ビルド・対象回帰と[全46行・TB1追加6群](t13-recovery-closure-drill.md#funds287)を実施。実マージ、署名、資金操作、配備、公開発効、pushなし。

<a id="handoff288"></a>
## 第288回　最小GC2の供給者2入力、選択子での実支払と独立停止

第287回 `aee0790b2f` から `codex/t13-implementation-finish92` で継続。LLMarket実装末尾 `c7c8d2f18e`、Studioは `867deaeae5` のまま。[初回構成](#handoff284)で限定Assignment 8行・従来型GC2CRT03 6行を条件付きで保留。予定・発効・既存債務があれば対象へ戻す。正本不明なら再取得待ち。EVM占有照合、D07、QF1のREVIEW_HOLDと旧契約の扱いは維持。

### ①の対象回帰と期待結果

- R30 `c7c8d2f18e`。`fresh_supplier_pair_excludes_pending_debits_live_change_and_other_fee_locks`、`fresh_supplier_pair_preserves_uncertainty_on_missing_or_unreadable_parent`。新規OriginalのCLI、通常の無人生産、事前確認RPC、テンプレート、TB1の準備に `minimal_supplier_pair_free` を接続。両入力のどちらかが別用途に拘束済み、応答の受理待ち、又は現行の釣銭なら除外。履歴不足は保留し、解除後は同じ親から再読する。実額・名義・負担可能回数は引き続き `covers_registration` で確認し、復元では過去の自分自身の予約を新規競合と誤判定しない。
- R30 `869ded348e`。`pending_supplier_wallet_excludes_both_old_inputs_until_joint_virtual_acceptance`、`selected_supplier_debit_rejects_torn_owners_mixed_payers_and_excess_fees`、`selected_supplier_reply_owns_change_before_the_child_debits_the_old_pair`、`supplier_change_cannot_back_a_second_job_or_service_after_the_same_fold`、`supplier_inputs_remain_exclusive_through_deferred_grants_on_all_selected_views`、`supplier_lock_scope_requires_explicit_independent_genesis_and_installed_minimal`、`supplier_projection_reserves_resized_sets_and_the_deferred_fee_copy`。`minimal_supplier_custody_active` はGenesis、採択済みの設定、選択親と元契約を照合。`populate_selected_funding` は拡張後の集合を事前予約し、現行の2入力を通常送金とTB1の遅延手数料等から除外。予約は手数料再検査中も維持する。`minimal_supplier_reply_at_tip` で両方の釣銭・担当者・実費を復元し、残枠ゼロでも責任中は保護。仮想未受理中は旧入力もWalletから除外。`check_minimal_supplier_exclusivity` は候補適用と復元時にJob、審査、escrow、GC2役務、MOE3、外部履行、TB1等との重複を照合する。
- R30 `951720fed0`。`minimal_supplier_fee_replay_keeps_locks_but_drops_old_acceptance`、`minimal_supplier_lock_precedes_native_fee_exceptions_on_every_input`、`minimal_supplier_only_virtual_can_leave_both_legs_pending_and_untouched`、`minimal_supplier_requires_both_original_positions_in_the_selected_parent`、`minimal_supplier_requires_exact_debits_and_held_change_after_replay`。`validate_native_input_context` は手数料特例より先に全入力の拘束を確認。`check_minimal_supplier` は選択親の元の応答と参照に対し、子の受理位置、取引ID、UTXO差分、名義、実額と生成DAAを照合。仮想先端で両方未受理のときだけ、両方の旧入力が残り釣銭がない状態を認める。片側受理、同じ候補内での釣銭の再使用は拒否。必要な履歴がなければ保留する。
- R30 `6c8452032f`。`refill_reference_for_a_different_supplier_does_not_displace_the_chosen_reply`、`supplier_guard_checks_all_inputs_and_the_tip_payment_before_virtual_debit`、`supplier_legs_require_the_current_side_positive_change_and_individual_fee_caps`、`supplier_pair_survives_reverse_refill_and_defers_fragments_without_moving_other_fees`。`checked_supplier_leg` はリレー時の各署名済み取引を現在の原資・権利者・個別上限と照合し、認可の再検査を計上。`minimal_supplier::complete` は初回選択、補充、後段の除外、代替候補でも同一Claim・親・試行の適格な一組だけを残す。不揃いなら保留し、他取引と手数料の対応を変えない。
- R05 `1abe415ea0`。`a_local_hold_suppresses_both_dag_heads_even_when_the_published_tip_is_unchanged`、`selected_worker_never_enters_a_callback_after_a_stop_or_returns_work_from_a_retired_writer`、`selected_worker_rechecks_the_writer_even_after_an_ambiguous_callback_error_without_reentry`。`gc2-dag-selection-v1` は先端が同じでも独立停止中の公開を保留。`selected_worker` が受付・凍結・解除処理の前後で現writerと停止状態を確認し、署名箇所では署名直前にも確認する。処理結果不明時は再入せず、同期用の原本読取りを維持。

### 適用条件と残件

RFC-0012 §13.1・§13.5に従いT13新規Genesisで明示採用された最小契約に限定。`config/params/t13.rs` の APPROVED は未設定。今回の条件を既存の隔離Devnet、旧契約、市場の版番号から有効化しない。現行の隔離会期だけで新規拘束の動作実績を得ることはできない。公開値、wire、独立の支出権限を追加していない。R30は初回拘束から反証・実回収・返金までの全支出経路、Pruned境界での原本再取得と両IBDでの復元を引き続き照合する。

R05の `trust/review.rs` の APPROVED、`review/payments.rs` の INDEPENDENT は空。独立承認原本と対応する読取・再計算、配布競合以外の停止原因別の復帰、全writerの切替が残る。R19の独立監査、R63の資源測定、R66の性能比較は別判定。

第287回からRust 23ファイル +1525/−98、追加回帰21件。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。初回の条件付き集計は85行中80行の静的確認。LLMarket `dd1427441d` とStudio `4ea180a` からの現存差分でRust 1186・30（式断片1件は関数内）、Python 118、TOML 8、lock 1、JSON 3、proto 1、TS 19、TSX 11の構文・差分確認済み。仮マージ先LLMarket `348a9547dc`・Studio `44faee8ea8` に競合なし。既存のAGENTS.md差分は保全。[合成入力10件](t13-recovery-closure-api.md)は予算不足でプレビュー照合まで。①が型検査・ビルド・対象回帰と[全46行・TB1追加6群](t13-recovery-closure-drill.md#funds288)を実施。実マージ、署名、資金操作、配備、公開発効、pushなし。

<a id="handoff289"></a>
## 第289回　選択親と候補本体の原資、役務費・発行予約の再生と独立停止の保全

第288回 `1ea8438dca` から `codex/t13-implementation-finish92` で継続。LLMarket実装末尾 `bebe02a190`、Studio `867deaeae5` は変更なし。[初回構成](#handoff284)で限定Assignment 8行・従来型GC2CRT03 6行を条件付き保留。発効予定・適用済み契約・継承債務があれば対象へ戻す。EVM占有原本、D07、QF1のREVIEW_HOLD、公開条件を維持。T12移行は対象外。

### ①の対象回帰と期待結果

- R30 `471586d279`。`supplier_body_needs_both_exact_receipts_and_the_same_successor_owner`、`supplier_body_never_reuses_the_change_in_its_own_candidate`、`supplier_body_protects_first_reservation_release_and_all_input_positions`。通常の入力検査とCourt適用を経た `prepare_palw_candidate_v3` から `minimal_supplier::body::check` を呼ぶ。選択親の拘束と適用後の拘束を候補本体の全入力に対して確認する。同じClaimの応答・参照が両方とも記録された場合にのみ旧ペアを消費できる。初回予約の転用、余分な入力、片側の支払、同じ候補での釣銭再使用を拒否し、受理子で実際のUTXO差分を独立に確認する。
- R30 `586d318deb`・`9ecc62e5a5`。`idle_supplier_funds_stay_locked_until_actual_release_at_the_selected_tip`、`missing_supplier_delta_keeps_both_pending_edges_until_exact_retry`、`pending_supplier_virtual_inputs_cannot_be_replaced_after_custody_activation`、`released_supplier_still_created_both_locked_changes_under_custody`、`supplier_body_reopens_only_an_exact_missing_payload_and_preserves_source_holds`。`bmr1_restore/minimal_supplier.rs` で、後に解放・使用した釣銭も受理時の両出力に遡って確認。未決の元入力、拘束中の元本、釣銭の仮想差替を拒否。取引本文だけが欠けた場合は同一IDの保管原本を再読する。確認が済むまで処理中の表から当該支払を除かない。ヘッダーや差分の欠落を推定で補わず、同一原本が揃ったら既存の検証を再試行する。
- R30 `0e5d02c5d9`・`fdea932efe`。`review_debit_and_same_block_release_require_the_exact_intermediate_change`、`review_reserve_requires_both_original_role_slots_and_unchanged_cutoff`、`supplier_prefix_cannot_borrow_the_pending_count_or_debit_from_later_rows`、`supplier_prefix_requires_one_exact_change_pair_and_no_third_owner` と拡張した `same_acceptance_review_change_replays_both_fees_after_account_release`。通常の口座更新と再生は `advance_account` を共有。元のロック削除、釣銭拘束、担当枠への実払記録、口座更新の順序を確認。続いて同じブロックで解除した場合も途中の残額と責任を検査する。`apply_delta_prefix_v2` は読み込んだ範囲だけで `check_fee_entries` と `check_supplier_prefix` を実行し、後続行を使わず支払・未決数・両入力の更新が一体かを判定する。第3の供給者入力や余分な削除を拒否。
- R30 `bebe02a190`。`review_award_rekeys_one_prepaid_slot_only_at_its_actual_issuance`。審査料の初回予約に同じJob・役務契約の未発行枠を要求。`minimal_review::check_binding` は実際の発行ブロック、DAA、Claim、Work、選択親と元の確認履歴枠の版・容量を照合する。予約削除と発行記録を連続した一組で読み、片方だけの再生や他のJobの予約への差替を拒否。報酬の実額・未発行額、確定原本と選択履歴の確認を維持。回帰の合成データは差分形式の検査に限り、自然受賞の証跡には使わない。
- R05 `a0bf5e290d`。`a_foreign_file_torn_intent_or_wrong_original_cannot_fill_a_marker_only_restart`、`restart_preserves_an_orphaned_stage_beside_an_earlier_conflict_and_retries_only_with_intent`。停止後の `prepare_stopped_reader` が保存意図と既存の停止原因を照合する。無関係なファイル・不完全な仮保存・別の競合原本で最初の原因の消失を隠さない。該当時は `lost-custody-v1` を残して停止を維持し、正しい保存意図と完全な原本がある処理だけを再試行する。

### 残件と統合

T13の供給者拘束は新規Genesisで明示採択された契約に限定。APPROVEDは未設定。既存隔離Devnetで自動発効しない。R30は原本不足時のネットワーク再取得から再開までの接続、反証・回収・返金から再編・再起動・両IBDまでの全経路が未確認。今回の再読は保管済み原本がある場合に限る。R05の独立承認原本と対応する読取器・再計算器、停止原因ごとの承認後復帰と全writerの切替も継続。独立の承認・配布権限を追加していない。R19監査・R63資源測定・R66性能比較は別判定。

第288回からRust 24ファイル +1205/−201、追加回帰15件。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。条件付き集計は85行中80行の静的確認。LLMarket `dd1427441d`、Studio `4ea180a` からの現存差分でRust 1189・30（式断片1件は関数内）、Python 118、TOML 8、lock 1、JSON 3、proto 1、TS 19、TSX 11の構文・差分検査成功。仮マージ先LLMarket `348a9547dc`、Studio `44faee8ea8` に競合なし。既存のAGENTS.md差分は保全。[合成入力10件](t13-recovery-closure-api.md)は予算不足でプレビュー照合まで。①が型検査、ビルド、対象回帰、[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds289)を実施。実マージ、署名、資金操作、配備、公開発効、pushなし。

<a id="handoff290"></a>
## 第290回　原本の再取得、個別の担保回収と独立復旧の確定行

第289回 `e0dbb910cb` から `codex/t13-implementation-finish92` で継続。LLMarket実装末尾 `f98137d646`、Studio `867deaeae5` は変更なし。[初回構成](#handoff284)で限定Assignment 8行・従来型GC2CRT03 6行を条件付き保留。発効予定・適用済み契約・継承債務があれば対象へ戻す。EVM占有原本、D07、QF1のREVIEW_HOLD、公開条件を維持。T12移行は対象外。

### ①の対象回帰と期待結果

- R30 `8c3262041e`。`court_refill_keeps_terminal_hold_and_interruption_local`、`court_refill_never_carries_a_cursor_across_reimport_detach_or_prefix_revocation`、`court_refill_rechecks_the_same_incomplete_page_before_finishing`。`sync_qf1_original_material` は `MaterialScan` に取込回と選択枝の撤回世代を固定。ページ、要求、保存の前後で確認済みの読取位置を再照合する。再取込・同じ先端への再編・前のページの撤回では旧位置から進めない。未取得のOriginal・EXEC・付随EVM本文は既存要求で補い、同一ページを再読する。最終ページの保留を無視せず、ローカル中断と履歴の変化を区別する。
- R30 `d9649dcf09`・`e2883d3c87`。`maturity_import_keeps_missing_payment_rows_distinct_from_local_resource_waits`、`maturity_import_preserves_pinned_read_reasons_and_does_not_retry_corruption_or_shutdown`、`pruning_custody_source_loss_discards_prepared_sidecars_without_retrying_the_same_utxo_write`、`supplier_source_holds_only_apply_to_the_same_import_generation`。供給者の支払前原資と先端の読取失敗時も選択世代を再確認。`import_fault` は保留の種別・要求点・元診断を維持する。原本欠落または世代変更で準備済み印を外し、次の通常取込で付随資料を再取得する。メモリ・保管容量による待機だけ同じUTXO段階を再試行する。破損や終了は別扱い。差分を本文から推定しない。
- R30 `a0c327df0d`。`restored_payments_reject_stale_outpoints_even_when_the_header_commits_to_the_transaction_bytes`。`restored_body_v1` と保管原本の供給・取込で `verify_stored_body` を共用。ヘッダーと本文の整合だけでは検出できない古い取引IDを拒否する。保管済みの別原本で不整合を上書きしない。
- R30 `a30a8c0e3a`・`f98137d646`。`individual_court_award_reopens_only_the_swept_winner_and_exact_cash`、`individual_review_debit_keeps_other_lots_and_the_correct_role_balance` と拡張した `individual_court_reserve_forfeits_only_after_reveal_and_counts_only_the_reserve`・`restore_preserves_legacy_multi_bond_verdict_and_exact_reveal_deadline`。`check_recovery_entries` で最小GC2の個別裁定を通常生成・差分の順再生後・逆再生前・部分再生時に照合。元のEXEC・モデル・責任者・担保区分・限度と実際の回収額を確認する。担保、原資、拘束単位、用途別残高の4行と、立証者予約、支払先、失権焼却、総額を照合する。従来型の契約と共用したのは物理的な引落しと支払履歴の検査。発効と契約選択は変更なし。
- R05 `9dc3c3944a`。`stopped_handoff_requires_the_installed_commitments_of_the_final_payment_export_before_staging`。独立承認・既払再計算・全停止原因の解消を確認した最終原本を、引継ぎ開始時の確定行と `check_handoff_export` で比較。Genesis、対象profile、選択先、PALW・UTXO・EVMの各root、認証索引、順序、両head、世代、取込回の差を切替書込み前に拒否する。

### 残件と統合

R30のネットワーク再取得は既存のOriginal・EXEC・付随資料の範囲。任意の過去の受理差分やUTXO差分を直接取得する経路は未接続。該当原本がない場合は保留し、認証済み履歴の再供給または採択起点からの再生が必要。反証から回収・返金、再編、再起動、両IBDでの実資産一致は未実証。供給者の新規拘束条件はAPPROVED未設定。R05は独立承認原本、対応する読取器と再計算器、承認後の全writer復帰が残る。R19独立監査、R63資源測定、R66性能比較も別判定。

第289回からRust 20ファイル +930/−101、追加回帰11件。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。条件付き集計は85行中80行の静的確認。LLMarket `dd1427441d`、Studio `4ea180a` からの現存差分でRust 1193・30（式断片1件は関数内）、Python 118、TOML 8、lock 1、JSON 3、proto 1、TS 19、TSX 11の構文・差分検査成功。仮マージ先LLMarket `348a9547dc`、Studio `44faee8ea8` に競合なし。既存のAGENTS.md差分は保全。[合成入力8件](t13-recovery-closure-api.md)は予算不足でプレビュー照合まで。①が型検査、ビルド、対象回帰、[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds290)を実施。実マージ、署名、資金操作、配備、公開発効、pushなし。

<a id="handoff291"></a>
## 第291回　受理履歴と隣接UTXOの再読、立証者の実支払、独立復旧の最終同期

第290回 `0ffe0d62c3` から `codex/t13-implementation-finish92` で継続。LLMarket実装末尾 `6c78f319a0`、Studio `867deaeae5` は変更なし。[初回構成](#handoff284)で限定Assignment 8行・従来型GC2CRT03 6行を条件付き保留。発効予定・適用済み契約・継承債務があれば対象へ戻す。EVM占有原本、D07、QF1のREVIEW_HOLD、公開条件を維持。T12移行は対象外。

### ①の対象回帰と期待結果

- R30 `f4e24ca965`・`6c78f319a0`。`acceptance_replay_prices_the_whole_body_and_checks_its_tail_before_visiting`、`gc2_reopen_is_only_available_for_a_missing_physical_acceptance_row`、`reopened_acceptance_keeps_parent_coinbase_empty_groups_and_original_indices`、`reopened_acceptance_needs_both_roots_and_preserves_partial_acceptance_as_missing`、`reopened_partial_acceptance_uses_the_published_sequence_without_renumbering_or_inventing_a_source`。既存の受理行そのものが欠けた場合に限り、保存本文の全長・取引IDとヘッダーを検査し、親のcoinbase、併合元、空の群、元の位置を維持する。部分受理では同じ親・DAA・親集合・PALW・受理順の公開済み仮想状態があれば取引列を使い、世代変更時は保留。連鎖した受理IDと順序の両rootを照合して初めてCourt、通知、TB1原資確認、RPC経由の読取に渡す。DBへの書戻しなし。物理原本の輸出検査は従来どおり。
- R30 `c9160ee9ea`。`missing_gc2_utxo_history_cannot_reenter_payment_execution`。検証済みGC2ブロックのUTXO差分欠落を新規実行へ渡さず保留し、支払・通知を再作成しない。新規検証と再審査の入口を維持。
- R30 `8798ecae7c`。`supplier_adjacent_tables_require_both_inputs_and_exact_child_changes`、`supplier_snapshot_generation_change_keeps_the_pending_pair_for_retry`、`supplier_snapshot_retry_only_for_the_exact_missing_child_delta`、`supplier_snapshot_undo_checks_physical_publication_and_the_selected_root`。明示発効した最小供給契約で署名・受理順を確認し、現在先端の子差分のみが欠け、配布中のpruning点が直属の親である場合に限定。仮想状態を戻した子と親のUTXO全表を各rootで照合し、両入力と釣銭を同一世代で再確認。無関係な残高の不一致も拒否する。
- R30 `1e408a9667`。`migrated_queue_reopens_payment_only_at_its_own_drain_even_on_the_first_tick`、`selected_reporter_tick_requires_the_original_window_and_credit_across_the_marker_fence` と拡張した `individual_court_award_reopens_only_the_swept_winner_and_exact_cash`、`restored_reporter_drain_pairs_the_exact_queue_and_hold_on_each_selected_branch`。旧一括支払と分割時の受取人、債権残高、予約額、期限、入金を同じ更新で照合する。実支払は同じブロックで先に引落したキューと照合。移行直後の旧キューも通常生成・部分再生・順再生・撤回で検査。
- R05 `a7ab724430`。`final_sync_rechecks_the_archived_payment_and_stop_inventory_on_install_and_restart`、`final_sync_resource_failure_cannot_retry_a_consumed_recovery_handoff`。通常切替・中断復帰とも、移動後の最終同期を終えてから停止原因、支払原本、世代・期限、旧保管先と新発行者を再確認。差異や資源不足なら両原本を保全し、消費済みの引継ぎを再実行せず停止する。

### 残件と統合

R30で同じ仮想状態がない部分受理、隣接しないUTXO表、同じ欠落差分を必要とする圧縮履歴、取込途中の不足は保留。任意の過去差分の直接取得は未接続で、認証済み履歴の再供給または採択起点からの再生が必要。反証から回収・返金、再編、再起動、両IBDでの実資産一致は未実証。供給者の新規拘束条件はAPPROVED未設定。R05は独立承認原本、対応する読取器と再計算器、承認後の全writer復帰が残る。R19独立監査、R63資源測定、R66性能比較も別判定。

第290回からRust 24ファイル +1261/−94、追加回帰14件。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。条件付き集計は85行中80行の静的確認。LLMarket `dd1427441d`、Studio `4ea180a` からの現存差分でRust 1197・30（式断片1件は関数内）、Python 118、TOML 8、lock 1、JSON 3、proto 1、TS 19、TSX 11の構文・差分検査成功。仮マージ先LLMarket `348a9547dc`、Studio `44faee8ea8` に競合なし。既存のAGENTS.md差分は保全。[合成入力8件](t13-recovery-closure-api.md)は予算不足でプレビュー照合まで。①が型検査、ビルド、対象回帰、[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds291)を実施。実マージ、署名、資金操作、配備、公開発効、pushなし。

<a id="handoff292"></a>
## 第292回　過去の部分受理、供給者支払、補填・繰延返金と独立承認原本

第291回 `e8e0b6627b` から `codex/t13-implementation-finish92` で継続。LLMarket実装末尾 `88c39bfbeb`、Studio `867deaeae5` は変更なし。[初回構成](#handoff284)で限定Assignment 8行・従来型GC2CRT03 6行を条件付き保留。発効予定・適用済み契約・継承債務があれば対象へ戻す。EVM占有原本、D07、QF1のREVIEW_HOLD、公開条件を維持。T12移行は対象外。

### ①の対象回帰と期待結果

- R30 `0ff7e29b16`。`historical_projection_needs_the_original_source_after_recovering_the_id_root`、`historical_projection_uses_spent_sources_and_never_breaks_a_conflicting_debit_tie`。現在の仮想状態が対応しなくなった過去の部分受理を対象とする。受理行が欠け、全件受理ではIDが一致しない場合、親から子のUTXO根まで差分を検査。残存出力と競合のない先頭入力を手掛かりに、同一ブロックで消費された中間出力を後の群から元の群へたどる。受理IDと順序の両root、空の群・元の取引位置が合う場合に限り読取器へ渡す。一致しない候補は保留。網の新規要求やDBの書換えなし。
- R30 `88c39bfbeb`。`acceptance_reopen_charges_every_original_before_decompression_even_on_a_repeat_read`、`recovered_acceptance_charges_original_indices_and_empty_groups_before_delivery`。拡張した `external_replay_binds_the_ordinal_to_one_accepted_contributor` と `gc2_reopen_is_only_available_for_a_missing_physical_acceptance_row` も確認。外部履行の支払・拘束は認証済みの同一受理行から一意な取引位置と原資確認用のlinkを得る。既存行は復号前に上限を照合。欠落時には圧縮前の本文を反復読取分も含めて計上し、候補作成用の差分と復元行の分も上限内に抑える。両入力の実支出・署名・釣銭の検査を維持。
- R30 `57fb99944d`。`supplier_gap_joins_earlier_funding_and_later_spends_across_quiet_edges`、`supplier_span_keeps_empty_endpoints_and_checks_exact_intermediate_coins`、`supplier_span_rejects_duplicate_or_extra_outputs_in_retained_rows`、`supplier_span_replacement_requires_the_same_anchor_in_each_direction`、`supplier_span_stops_at_another_gap_or_a_different_equal_score_branch`。供給者支払の子差分が1辺だけ欠け、配布中の親と選択先端が離れている場合、両端の全表と欠落前後の各受理履歴・UTXO根を検査。対象4点について空の端点・途中の消費も追う。監査済みbootstrapでも元の発効点を保持する。
- R30 `4e805a2baa`。`pending_service_reimbursement_only_grows_until_its_own_selected_drain`、`reimbursement_and_repeated_bft_seats_need_their_combined_queue_balance`、`selected_service_debit_retires_once_before_a_different_award_reuses_the_slot` と拡張した `payout_replay_requires_exact_deferred_refund_handoff`。受賞時の補填とBFT各席を支払先別に合算し、元の支払と残高を照合。次の選択ブロックで同じ役務原資を一度だけ消費する。繰延返金は親の順序、同一宛先・額、予約時点と再計上を照合。通常生成・再生・撤回を対象とする。
- R05 `85c72ccb3b`。`a_resource_wait_during_pinned_record_decode_is_retryable_only_as_a_fresh_read`、`changed_or_partial_pages_never_reach_the_release_reader_and_a_retry_reopens_the_entire_record`、`pinned_record_reads_complete_pages_and_short_tails_without_retaining_the_body`。旧発行者確認・引継ぎ前・再起動時に独立承認原本の全体を検査。32 KiBを超える原本は同じファイルを再読し、照合済みの各ページだけを読取器へ渡す。変更、不完全な消費は拒否。資源不足は原本の先頭から再試行する。

### 残件と統合

R30の過去の部分受理は原本から両rootを再現できない場合、供給者支払は複数辺欠落・配布点より前・途中でのUTXO方式変更・圧縮累積値の欠落・取込途中なら保留。任意の過去差分の直接取得は未接続。認証済み履歴の再供給または採択起点からの再生が必要。反証から回収・返金、再編、再起動、両IBDでの実資産一致は未実証。供給者の新規拘束条件はAPPROVED未設定。R05は独立承認原本、承認済み形式のデコーダーと既払の最終再計算器、承認後の全writer復帰が残る。R19独立監査、R63資源測定、R66性能比較も別判定。

第291回からRust 19ファイル +1195/−111、追加回帰15件。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。条件付き集計は85行中80行の静的確認。LLMarket `dd1427441d`、Studio `4ea180a` からの現存差分でRust 1204・30（式断片1件は関数内）、Python 118、TOML 8、lock 1、JSON 3、proto 1、TS 19、TSX 11の構文・差分検査成功。仮マージ先LLMarket `348a9547dc`、Studio `44faee8ea8` に競合なし。既存のAGENTS.md差分は保全。[合成入力8件](t13-recovery-closure-api.md)は予算不足でプレビュー照合まで。①が型検査、ビルド、対象回帰、[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds292)を実施。実マージ、署名、資金操作、配備、公開発効、pushなし。

<a id="handoff293"></a>
## 第293回　初回公開の適用範囲、直接反証と回収、履歴の再取得と独立復旧

第292回 `26d396f63d` から `codex/t13-implementation-finish92` で継続。LLMarket実装末尾 `7e20536b74`、Studio `867deaeae5` は変更なし。[初回構成](#handoff284)で限定Assignment 8行・従来型GC2CRT03 6行を条件付き保留。発効予定・適用済み契約・継承債務があれば対象へ戻す。EVM占有原本、D07、QF1のREVIEW_HOLD、公開条件を維持。T12移行は対象外。

### ①の対象回帰と期待結果

- R30 `740a73f0b5`。`direct_disclosure_pairs_all_individual_debits_before_the_same_judgment` と拡張した `first_disclosure_cannot_be_replaced_or_reused_for_another_case`。直接反証で申告・個別の担保回収・裁定の対応を検査。二重計上、順序入替、異なる反証への転用、申告人の差替えを拒否。旧配分の契約へ新しい申告行を強制しない。
- R30 `c0eea724b2`・`9190da78c0`。`minimal_recovery_pins_direct_and_deferred_decisions_even_without_a_reply` と `supplier_source_holds_only_apply_to_the_same_import_generation`。供給者の応答がなくても記録済みの申告・裁定のDAAと選択順序を再検査。記録のない不履行は推定しない。最初の読取失敗時も取込世代が異なれば保留。
- R30 `c50716dec9`・`245072d2c3`。`court_refill_needs_a_checked_publication_inside_one_import_epoch`、`court_refill_rechecks_the_selected_claim_before_classifying_a_failed_import`、`court_refill_terminal_observation_cannot_complete_an_earlier_import` と拡張した `retry_unstable_failed_and_changed_imports_on_the_same_peer`。取込失敗を相手に帰する前、完了記録の更新前に選択枝と取込世代を再検査。待機・中断・不整合を区別。照合中に世代が変わったら旧完了記録で再取得を飛ばさない。
- R30 `7e20536b74`。`court_inventory_wakes_virtual_once_after_the_last_verified_refill_page`、`bounded_history_wakes_rearm_before_resolution_and_survive_send_failure` と `missing_gc2_utxo_history_cannot_reenter_payment_execution`。最後のブロック到着後にOriginalまたはEXECを再取得した場合、同じ世代・先端で連続した全ページの欠落が解消された時に一度だけ再評価を要求。途中、別枝、未確認の後半、再通知だけでは進めない。実行済みのUTXO差分欠落は引き続き保留する。
- R05 `9715cd5a43`。`payment_review_does_not_schedule_a_wait_for_a_displaced_writer` と拡張した `selected_payment_review_preserves_header_waits_and_rejects_a_different_cut_on_resume`。支払履歴の読取が資源待ちになる場合、先端・取込世代・発行者を待機前にも照合。選択変更は停止。両読取が資源待ちなら最初の原因を維持。中断・不整合を再試行しない。

### 残件と統合

[初回構成と適用根拠](t13-implementation-finish92-mainnet.md)を参照。R30は `missing_locator_needs_exact_bootstrap_or_retained_replay` と `replay_and_bootstrap_discard_same_point_generation_changes` も対象。共有地点または採択起点の再生を優先し、別の取得方式は追加していない。複数辺欠落などで受理原本・両root・原資を復元できない現用DBは保留。認証済み履歴の再供給後に復帰できる範囲の確認が残る。反証から回収・返金、両IBD後の実資産一致は実証待ち。

R05は `recovery_resolves_both_reviewed_readers_before_opening_the_record_or_recomputing`、`matching_record_pins_do_not_replace_recomputation_on_the_corrected_reader`、`fresh_and_recovered_writers_require_the_confirmed_issuer_and_same_selected_state_before_publication` も対象。独立承認原本、承認済み読取器と既払の再計算器が未設定。全writerと通常クライアントの復帰は未確認。独立復旧は隔離専用。R19独立監査、R63実機資源測定、R66性能比較は①が別判定。

第292回からRust 11ファイル +467/−17、追加回帰7件。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。条件付き集計は85行中80行の静的確認。LLMarket `dd1427441d`、Studio `4ea180a` からの現存差分でRust 1207・30（式断片1件は関数内）、Python 118、TOML 8、lock 1、JSON 3、proto 1、TS 19、TSX 11の構文・差分検査成功。仮マージ先LLMarket `348a9547dc`、Studio `44faee8ea8` に競合なし。既存のAGENTS.md差分は保全。[合成入力8件](t13-recovery-closure-api.md)は予算不足でプレビュー照合まで。①が型検査、ビルド、対象回帰、[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds293)を実施。実マージ、署名、資金操作、配備、公開発効、pushなし。

<a id="handoff294"></a>
## 第294回　最小GC2の釣銭、受理履歴の全入力、独立復旧後の通常更新

第293回 `572f608bed` から `codex/t13-implementation-finish92` で継続。LLMarket実装末尾 `4e59a0f453`。Studio `867deaeae5` は変更なし。[初回構成](#handoff284)で限定Assignment 8行・従来型GC2CRT03 6行を条件付き保留。発効予定・適用済み契約・継承債務があれば対象へ戻す。EVM占有原本、D07、QF1のREVIEW_HOLD、公開条件を維持。T12移行は対象外。

### ①の対象回帰と期待結果

- R30 `0db2c14fa5`。`supplier_snapshot_without_custody_resumes_only_on_two_positive_change_rows` と `supplier_adjacent_tables_require_both_inputs_and_exact_child_changes`、`missing_supplier_delta_keeps_both_pending_edges_until_exact_retry`。子の差分一件が欠けた場合に、追加の保管義務がない契約でも認証済みの前後の表で二つの釣銭を再確認できれば再開する。元の両入力・受取人・金額・手数料・DAAを維持。任意行の欠落は保留し、必須行の矛盾は拒否する。
- R30 `9be85db069`。`historical_projection_counts_all_original_inputs_before_reserving_the_debit_index`、`historical_projection_reopens_multi_input_payments_without_selecting_a_shared_debit` と `historical_projection_needs_the_original_source_after_recovering_the_id_root`、`missing_gc2_utxo_history_cannot_reenter_payment_execution`。認証済みの本文から全入力数を数えてメモリを予約する。不採用候補も含めた照合で先頭入力が競合しても一意の別入力を使える。競合を到着順で決めない。受理IDと元順序の検査を通してから読み取り専用で使用する。
- R30 `4e59a0f453`。`cold_gc2_reopen_requires_the_physical_coins_outside_the_virtual_delta` と `selected_and_virtual_commitments_cross_activation_without_retagging`。通常の再起動では安定済みのGC2台帳を対象に、worker起動前の `validate_maturity_cold_start_v1` で選択ヘッダと実UTXO表を検査。最新の差分に載らない行の欠落・金額変更も拒否する。取込中・承認済み世代には既存の専用検査を維持する。
- R05 `c4a4fc7d25`。`recovered_writer_checks_the_normal_successor_and_later_protected_endpoints` と `fresh_writer_checks_each_corrected_generation_across_normal_updates_and_restops`、`stopped_signer_and_payment_bindings_require_fresh_readers_and_the_same_recovered_lease`。発行元と通常接続がともに復旧先の次世代で直前digestを検査。複数回更新では保護点・DAA・時計の後退、途中世代の欠落が両端から明らかな場合を拒否。発行元の全世代検査と現用権限の照合は必須。

### 残件と統合

[初回構成と適用根拠](t13-implementation-finish92-mainnet.md)を参照。Prunedの原本再供給は `missing_second_page_resumes_from_another_mirror_after_reopen`、`mirror_recovery_keeps_durable_prefix_without_rereading_or_rewriting_it`。共有地点または保持済み採択起点の再生を優先。Archivalの `archive::reopen` はGenesisからの保有を要求し、現用DBの欠落を他の世代で上書きしない。現用DBの複数差分欠落で、通常IBDは既受理の支払を再実行しない。Prunedで独立採択した後継の取込が可能な場合は `Import::prior_heads` で旧所有者・仮想台帳・全証明書を確認し、`verify_recovery_v1` で旧先端から新起点、旧確定点から新確定点までの連続性を確認。元の承認世代のままでは同じ台帳の再オープンに限る。Archivalで元の保有履歴まで失った場合の復帰範囲は未確認。新規の任意差分取得は追加していない。両IBD後の資産一致は実証待ち。

独立復旧は隔離専用。独立承認原本・承認版の読取器と支払再計算器は未設定。全writerと通常クライアントの復帰は未確認。R19独立監査、R63実機資源測定、R66性能比較は①が別判定。

第293回からRust 8ファイル +252/−26、追加回帰5件。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。条件付き集計は85行中80行の静的確認。LLMarket `dd1427441d`、Studio `4ea180a` からの現存差分でRust 1207・30（式断片1件は関数内）、Python 118、TOML 8、lock 1、JSON 3、proto 1、TS 19、TSX 11の構文・差分検査成功。仮マージ先LLMarket `348a9547dc`、Studio `44faee8ea8` に競合なし。既存のAGENTS.md差分は保全。[合成入力4件](t13-recovery-closure-api.md)は予算不足でプレビュー照合まで。①が型検査、ビルド、対象回帰、[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds294)を実施。実マージ、署名、資金操作、配備、公開発効、pushなし。

<a id="handoff295"></a>
## 第295回　最小GC2の連続欠落、停止中の再試行、既払の時点

第294回 `bd55b56a45` から `codex/t13-implementation-finish92` で継続。LLMarket実装末尾 `e476072dfb`、Studio `867deaeae5` は変更なし。[初回構成](#handoff284)で限定Assignment 8行・従来型GC2CRT03 6行を条件付き保留。発効予定・適用済み契約・継承債務があれば対象へ戻す。EVM占有原本、D07、QF1のREVIEW_HOLD、公開条件を維持。T12移行は対象外。

### ①の対象回帰と期待結果

- R30 `cec0509e75`。`supplier_replay_joins_consecutive_missing_steps_only_with_the_original_funding`、`supplier_replay_preserves_the_hold_for_partial_or_unrepresented_debits` と `supplier_span_stops_at_another_gap_or_a_different_equal_score_branch`、`supplier_gap_joins_earlier_funding_and_later_spends_across_quiet_edges`、`missing_gc2_utxo_history_cannot_reenter_payment_execution`。供給者支払の前後で指定の差分行がさらに欠けたとき、認証済みの表か上限内の受理済み本文から元の入力を再読。受理順・元の位置・取引IDと各段の親子のUTXOを照合。両方式を個別に確認する。同一回の受理中に生じた出力の消費、方式変更、本文だけで説明できない拘束、原資不足を推測で埋めない。DB書込・支払再実行なし。
- R05 `a57a3b1d6c`。`stopped_review_checks_the_same_owner_before_waiting_without_consuming_the_handoff` と `stopped_handoff_reopens_the_owner_after_review_before_any_staging`、`stopped_handoff_retries_only_reads_and_never_reenters_staging`。停止中の再生で一時的な読取待ちが生じても、待機に入る前と再開時に同じ原本・所有者・選択先端・取込世代を確認。切替開始後に再入しない。
- R05 `e476072dfb`。`inherited_payment_clocks_are_checked_before_preflight_and_independent_recomputation` と `replay_requires_one_daa_per_block_and_keeps_payment_clocks_ordered_across_empty_edges`、`signed_recovery_change_must_predate_the_first_known_clock_after_an_empty_signing_edge`。旧起点以前の同一ブロックは拘束・予約・支払のDAAを一致させる。署名ブロックのDAAが判明していれば原資・手数料釣銭の成立より後、支払以下とし、事前確認と独立再計算で同じ判定を要求。未観測の時点を補作しない。

### 残件と統合

[初回構成と適用根拠](t13-implementation-finish92-mainnet.md)を参照。Prunedの原本再供給は `missing_second_page_resumes_from_another_mirror_after_reopen`、`mirror_recovery_keeps_durable_prefix_without_rereading_or_rewriting_it`。共有地点または保持済み採択起点の再生を優先。Archivalの `archive::reopen` はGenesisからの保有を要求し、現用DBの欠落を他の世代で上書きしない。受理済み本文と両端の認証された表だけで説明できない欠落は、保持済み原本の再供給から復帰する経路を引き続き照合する。新規の任意差分取得は追加していない。両IBD後の資産一致は実証待ち。

独立復旧は隔離専用。独立承認原本・承認版の読取器と支払再計算器は未設定。全writerと通常クライアントの復帰は未確認。R19独立監査、R63実機資源測定、R66性能比較は①が別判定。

第294回からRust 8ファイル +460/−49、追加回帰4件。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。条件付き集計は85行中80行の静的確認。LLMarket `dd1427441d`、Studio `4ea180a` からの現存差分でRust 1208・30（式断片1件は関数内）、Python 118、TOML 8、lock 1、JSON 3、proto 1、TS 19、TSX 11の構文・差分検査成功。仮マージ先LLMarket `348a9547dc`、Studio `44faee8ea8` に競合なし。既存のAGENTS.md差分は保全。[合成入力6件](t13-recovery-closure-api.md)は予算不足でプレビュー照合まで。①が型検査、ビルド、対象回帰、[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds295)を実施。実マージ、署名、資金操作、配備、公開発効、pushなし。

<a id="handoff296"></a>
## 第296回　最小GC2の取込と再起動、独立復旧時の原資の再検査

第295回 `eb94d50785` から `codex/t13-implementation-finish92` で継続。LLMarket実装末尾 `5cb740a0ed`、Studio `867deaeae5` は変更なし。[初回構成](#handoff284)で限定Assignment 8行・従来型GC2CRT03 6行を条件付き保留。発効予定・適用済み契約・継承債務があれば対象へ戻す。EVM占有原本、D07、QF1のREVIEW_HOLD、公開条件を維持。T12移行は対象外。

### ①の対象回帰と期待結果

- R30 `160dbce3c0`。`supplier_import_rechecks_the_payer_fee_and_required_clock_after_projection`、`supplier_import_replays_the_exact_pair_before_a_virtual_table_exists` と `supplier_source_holds_only_apply_to_the_same_import_generation`、`maturity_import_keeps_missing_payment_rows_distinct_from_local_resource_waits`、`missing_gc2_utxo_history_cannot_reenter_payment_execution`。以前は受理した子の差分行が欠けると、仮想状態の公開前や支払より新しい保存点で再読できなかった。`validate_maturity_import_utxos_v1`・`validate_recovery_pruning_v1` と `validate_maturity_cold_start_v1` から共通の `check_court_custody_v1` を通す。新しい表を過去の原資として使用せず、同じ取込世代の受理済み本文と元の入力を上限内で再読。受理順・親子のUTXO・両支払の原資・payer・手数料・釣銭を照合。差分の書込みも支払の再実行もしない。
- R05 `5cb740a0ed`。`recovery_preflight_and_recomputation_check_all_funding_before_the_release_reader` と `tx09_snapshot_and_replay_forbid_shared_payment_and_fee_inputs_across_distinct_locks`、`displaced_recomputation_reopens_paid_and_pending_rows_at_the_join_and_retains_only_the_detached_tail`、`recovered_writers_recheck_paid_points_and_only_still_selected_locks_after_reorg`。旧起点・修正起点・出力時点の継承を検査後、最後の一表に既払と未払を集めてV1・V2別に既存の原資検査を適用。V2は取引IDと出力番号から原資IDを復元し、照合できない行を拒否。取引の重複、手数料の二重使用、釣銭の用途違い、nonce重複では独立再計算器に進めない。異なる枝の原資を合算しない。既存の回帰データにあった架空の重複を分離した。

### 残件と統合

[初回構成と適用根拠](t13-implementation-finish92-mainnet.md)を参照。Prunedの原本再供給は `missing_second_page_resumes_from_another_mirror_after_reopen`、`mirror_recovery_keeps_durable_prefix_without_rereading_or_rewriting_it`。共有地点または保持済み採択起点の再生を優先。Archivalの `archive::reopen` はGenesisからの保有を要求し、現用DBの欠落を他の世代で上書きしない。同じ受理処理内の出力消費、本文で説明できない資金移動、方式変更、探索上限内で取得できない原資は保留。認証済みの原本が必要な場合に再取得から復帰までがつながるかは未確認。新規の任意差分取得は追加していない。両IBD後の資産一致は実証待ち。

独立復旧は隔離専用。RFC-0001 §11.8.1の起点形式と独立記録を区別する。今回の原資検査は独立承認を代行しない。承認された配布物固有の読取器・最終支払commitment算出器と固定原本は未設定。全writerと通常クライアントの復帰は未確認。R19独立監査、R63実機資源測定、R66性能比較は①が別判定。

第295回からRust 10ファイル +316/−54、追加回帰3件。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。条件付き集計は85行中80行の静的確認。LLMarket `dd1427441d`、Studio `4ea180a` からの現存差分でRust 1208・30（式断片1件は関数内）、Python 118、TOML 8、lock 1、JSON 3、proto 1、TS 19、TSX 11の構文・差分検査成功。仮マージ先LLMarket `348a9547dc`、Studio `44faee8ea8` に競合なし。既存のAGENTS.md差分は保全。[合成入力4件](t13-recovery-closure-api.md)は予算不足でプレビュー照合まで。①が型検査、ビルド、対象回帰、[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds296)を実施。実マージ、署名、資金操作、配備、公開発効、pushなし。

<a id="handoff297"></a>
## 第297回　Court資料の再取得と独立復旧後の再接続

第296回 `f61a8b98cc` から `codex/t13-implementation-finish92` で継続。LLMarket実装末尾 `15f28d838c`、Studio `867deaeae5` → `b5d33419d0`。[初回構成](#handoff284)で限定Assignment 8行・従来型GC2CRT03 6行を条件付き保留。発効予定・適用済み契約・継承債務があれば対象へ戻す。EVM占有原本、D07、QF1のREVIEW_HOLD、公開条件を維持。T12移行は対象外。

### ①の対象回帰と期待結果

- R30 `4fca7af470`。`rpc_only_gap_wakes_once_if_sources_return_before_the_first_inventory_page`、`court_inventory_wakes_virtual_once_after_the_last_verified_refill_page`、`same_import_reorg_and_inflight_read_never_discharge_a_new_gap`。RPCの資料ページでだけ欠落を検出し、IBDの最初の全件走査前に資料が戻ると、保留解除後の再評価通知を失っていた。`report_gap` も同じ取込世代・仮想状態の版・先端を保存する。`ColdOriginalRefill` → `sync_qf1_original_material` → `MaterialScan` で原本とEXECを再検査し、同じ観測の最終ページで `take_completed_refill` を一度だけ消費。ロック解放後に `request_gc2_resolution`。RPCは保留を解除せず、資金処理も呼ばない。
- R05 `4fca7af470`。`staging_rechecks_after_a_detach_without_waiting_for_a_peer_or_reusing_a_cursor`、`receipt_rechecks_age_and_materials_before_one_ambiguous_journal_write`。独立復旧の取込先には通常のピアがいない。取込世代が同じでも途中で枝が外れれば、受領と同じ条件で `require_recovery_materials` が再走査する。異なる先端や版のカーソルを使用しない。
- R05 `15f28d838c`。`protected_publication_requires_a_profile_result_and_hides_faulted_heads`、`comparison_preserves_anchor_conflicts_and_cannot_clear_a_fault`。信頼起点付き公開応答には明示的なprofileFaultを要求。障害中や検査保留時はsecureHead・confirmedHeadを両方nullとする。正しい停止診断は読める。信頼起点を持たない旧形式は維持。
- Studio `b5d33419d0`。`a recovery review survives reconnects until a different newer origin is published`、`a published trust anchor needs an explicit profile result while an unarmed legacy view remains readable`。Gc2SyncPanel → parseGc2 → LedgerSession.finish。起動中の保留は同じ世代で解除可能。独立復旧の停止を観測した接続は画面再作成・再接続をまたいで停止世代を整数で保持し、より新しい別の起点が検査済みで公開されるまで表示を保留。アプリ内の観測に限定し、署名権限を付与しない。

### 残件と統合

[初回構成と適用根拠](t13-implementation-finish92-mainnet.md)。資料の再供給と、現用DBで消失した既実行UTXO差分の復元は別に検査する。後者は保持した採択起点・受理済み本文・認証済み履歴で復元できないとき保留し、支払を再実行しない。全ての保留からの復帰は未確認。Archivalの現用DBを別世代で上書きせず、任意の過去差分取得は追加していない。

独立復旧は隔離専用。原本の長さ・SHA256・全停止原因と支払履歴を検査し、承認版の読取器・最終支払commitment算出器や原本の不足を保留する。RELEASES、APPROVED、INDEPENDENTは空。RFC-0001 §11.8.1の起点形式は独立記録の符号化を定めない。`finish_recovery_handoff` → `publish_verified_writer` → `Watch::for_writer`、SDKの `gc2_protection::read`、Walletの `Live::permit` で旧起点の権限と新しい観測を区別する。対象回帰は `fresh_and_recovered_writers_require_the_confirmed_issuer_and_same_selected_state_before_publication`、`a_committed_selection_veto_releases_the_recovered_companion_lease_and_never_reuses_it`。全writerと通常クライアントの復帰確認は残る。R19独立監査、R63実機資源測定、R66性能比較は①が別判定。

第296回からRust 5ファイル +111/−24、追加回帰3件。StudioはTS 4ファイル +75/−9、追加回帰2件。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。条件付き集計は85行中80行の静的確認。LLMarket `dd1427441d`、Studio `4ea180a` からの現存差分でRust 1209・30（式断片1件は関数内）、Python 118、TOML 8、lock 1、JSON 3、proto 1、TS 19、TSX 11の構文・差分検査成功。仮マージ先LLMarket `348a9547dc`、Studio `44faee8ea8` に競合なし。既存のAGENTS.md差分は保全。[合成入力4件](t13-recovery-closure-api.md)は予算不足でプレビュー照合まで。①が型検査、ビルド、対象回帰、[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds297)を実施。実マージ、署名、資金操作、配備、公開発効、pushなし。

<a id="handoff298"></a>
## 第298回　差分欠落時に同じ受理処理の中間出力を再読

第297回 `eb6ee873ba` から `codex/t13-implementation-finish92` で継続。LLMarket実装末尾 `7ca6c92165`、Studio `b5d33419d0` は変更なし。[初回構成](#handoff284)で限定Assignment 8行・従来型GC2CRT03 6行を条件付き保留。発効予定・適用済み契約・継承債務があれば対象へ戻す。EVM占有原本、D07、QF1のREVIEW_HOLD、公開条件を維持。T12移行は対象外。

### ①の対象回帰と期待結果

- R30 `7ca6c92165`。`supplier_replay_holds_same_step_change_ambiguity_and_exhausted_reads`、`supplier_replay_nets_only_an_earlier_verified_group_at_the_accepting_clock`。既存の `supplier_import_replays_the_exact_pair_before_a_virtual_table_exists`、`supplier_replay_preserves_the_hold_for_partial_or_unrepresented_debits`、`missing_gc2_utxo_history_cannot_reenter_payment_execution` も対象。
- `check_court_custody_v1` から最小GC2の支払原資を確認する際、支払を受理した子の差分が欠けると、他の取引の出力が同じ処理内で消費されただけで再読を断念していた。[再生処理](../../consensus/src/pipeline/virtual_processor/processor/bmr1_restore/minimal_supplier/replay.rs)で認証済みの受理順を維持し、一意な取引IDを先行グループに対応付ける。`read_accepted_group` で元の本文と出力位置を再検査し、受理時DAAの出力を親子のUTXO照合に含める。作成と消費が相殺される出力は支払原資や残高に加算しない。
- 追加の読取りは従来の親探索と同じ残枠を消費し、IDと消費済み出力の記憶域を事前予約する。原資・釣銭そのものの中間消費、同じ又は後のグループ、上限超過では元の保留を継続。重複取引IDや二重消費は拒否。受理済み本文を読むだけで、実行差分を書き戻さない。

### 残件と統合

[初回構成と適用根拠](t13-implementation-finish92-mainnet.md)。RFC-0018の原本不足時の保留に従う。Prunedは共有地点または保持した採択起点からの再生、Archivalは同じ所有者とGenesisからの保持を確認。`local_archive_rechecks_genesis_retention_and_same_physical_owner` と `missing_second_page_resumes_from_another_mirror_after_reopen` を併用。今回の再生は供給者支払の照合用であり、再編時の全UTXO差分の代用には使わない。既実行差分がなく受理済み本文で説明できない場合の再供給から通常処理への復帰は未確認。任意の過去差分の直接取得は追加していない。

R05は[前回の接続確認](#handoff297)を継承。承認原本、配布版固有の読取器と最終支払commitment算出器は未設定。独立復旧の隔離専用範囲を維持し、全writer・通常クライアントの復帰確認は継続。R19独立監査、R63実機資源測定、R66性能比較は①が別判定。

第297回からRust 1ファイル +105/−11、追加回帰2件。Studioの差分なし。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。条件付き集計は85行中80行の静的確認。LLMarket `dd1427441d`、Studio `4ea180a` からの現存差分でRust 1209・30（式断片1件は関数内）、Python 118、TOML 8、lock 1、JSON 3、proto 1、TS 19、TSX 11の構文・差分検査成功。仮マージ先LLMarket `348a9547dc`、Studio `44faee8ea8` に競合なし。既存のAGENTS.md差分は保全。[合成入力2件](t13-recovery-closure-api.md)は予算不足でプレビュー照合まで。①が型検査、ビルド、対象回帰、[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds298)を実施。実マージ、署名、資金操作、配備、公開発効、pushなし。

<a id="handoff299"></a>
## 第299回　再編・配信用UTXO・EXECでの差分復元と復旧前後の観測

第298回 `e887e374e2` から `codex/t13-implementation-finish92` で継続。LLMarket実装末尾 `fec9068014`、Studio `b5d33419d0` は変更なし。[初回構成](#handoff284)で限定Assignment 8行・従来型GC2CRT03 6行を条件付き保留。発効予定・適用済み契約・継承債務があれば対象へ戻す。EVM占有原本、D07、QF1のREVIEW_HOLD、公開条件を維持。T12移行は対象外。

### ①の対象回帰と期待結果

- R30 `77bcbe3e8d`。`gc2_recovered_walk_drops_partial_scratch_and_unexplained_side_effects`、`gc2_recovered_walk_requires_exact_view_and_propagates_unavailable_inputs`、`gc2_recovered_walk_round_trips_a_net_debit_without_reexecuting_the_payment`。既存の `missing_gc2_utxo_history_cannot_reenter_payment_execution`、`serving_diff_reopens_at_the_exact_cursor_and_rehashes_mapping_transition`、`serving_index_rejects_a_detached_cursor_after_equal_length_reorg` も対象。
- [再編](../../consensus/src/pipeline/virtual_processor/processor.rs)の両方向、[配信](../../consensus/src/pipeline/pruning_processor/gc2_serving.rs)の前進と[EXEC](../../consensus/src/pipeline/virtual_processor/processor/gc2_exec_annex.rs)の巻戻しで、物理差分のKeyNotFoundに限り[受理済み本文を再読](../../consensus/src/pipeline/virtual_processor/processor/bmr1_restore/minimal_supplier/walk.rs)。StatusUTXOValidと受理済みSecurityParentを照合。最初の辺は監査済みの起点と照合する。前進時は現物と作業中の差分、巻戻し時は保存位置を確認した配信用UTXOまたは上限内の元取引から入力を再取得する。
- 第298回の投影処理で親子のUTXOと全受理IDを照合し、許容した中間消費を相殺する。世代・取込・現在の全対象出力と使用量を確認後、一時差分だけを従来の処理に渡す。既存履歴の補記や支払再実行は行わない。配信用UTXOは従来通り選択索引・元位置を再照合して保存。EXECの履歴読取は `annex_plan` のliveなしに限り、実行へ再入しない。
- R05 `fec9068014`。`protected_position_rejects_a_different_virtual_clock_without_equating_generation_counters`、`protected_recovery_reads_cannot_mix_sidecars_at_the_same_tip_and_generation`。ノードの `confirm_installation` が区別する公開内容を、[保護されたRPC読取](../../rpc/core/src/gc2_protection.rs)でも比較する。従来は同じ起点・先端・世代・両headであれば、UTXO・認証集合等が異なる応答も同一と判定していた。既存のGC2応答の網・profile・実効順・仮想状態・認証集合・PALW・UTXO・EVMを保持する。非稼働EVMは明示的なゼロを認め、欠落は拒否する。
- `PositionPublication::read` では保護された応答とPOSITIONの仮想DAAを一致させ、プロセス固有の版と保存世代は別々に比較。Walletの `Live::after_signing`・`compare`、CLI支払の `ReaderPoint::matches`、SDKの `state_carriage_rpc` は読取前後の相違で保留。4観測者間の共通起点と各観測者固有の物理状態は分ける。署名・送信には引き続きローカルの許可が必要。

### 残件と統合

[初回構成と適用根拠](t13-implementation-finish92-mainnet.md)。原本未取得、本文だけで説明できない残高変動、方式境界、読取上限超過では再生結果を使わない。既存の認証済み履歴再供給と採択起点からの再生を優先し、任意の過去差分取得は追加していない。実際の担保回収・返金等で全ての保留から正規の再取得で復帰できるかは未確認。R05の独立承認原本、配布版の読取器と最終支払commitment算出器は未設定。全停止原因の解消から全writerとクライアントの通常復帰までを継続確認。独立復旧は隔離専用。R19独立監査、R63実機資源測定、R66性能比較は①が別判定。

第298回からRust 8ファイル +480/−31、追加回帰5件。Studioの差分なし。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。条件付き集計は85行中80行の静的確認。LLMarket `dd1427441d`、Studio `4ea180a` からの現存差分でRust 1210・30（式断片1件は関数内）、Python 118、TOML 8、lock 1、JSON 3、proto 1、TS 19、TSX 11の構文・差分検査成功。仮マージ先LLMarket `348a9547dc`、Studio `44faee8ea8` に競合なし。既存のAGENTS.md差分は保全。[合成入力4件](t13-recovery-closure-api.md)は3件が予算不足でプレビュー照合まで、1件が入力検査で停止。①が型検査、ビルド、対象回帰、[全46項目とTB1追加6群](t13-recovery-closure-drill.md#funds299)を実施。実マージ、署名、資金操作、配備、公開発効、pushなし。

<a id="handoff300"></a>
## 第300回　初回構成の実装終了条件と①への統合引継ぎ

作業枝は両方とも `codex/t13-implementation-finish92`。LLMarketの前回末尾 `6dcc763679`、本体の最終変更はR30 `77bcbe3e8d`、R05 `fec9068014`。Studio `b5d33419d0`。第300回は初回集計、集計の回帰コードと引継ぎを更新。合意・精算・復旧や起動設定への追加変更なし。①はこの節を含む専用枝とStudioを取り込み、統合後の固定候補で型検査、ビルド、回帰と[実機確認](t13-recovery-closure-drill.md#funds300)を行う。

[初回対象の判定とRFC・ADR 20対](t13-implementation-finish92-mainnet.md)を参照。新規Genesisで両追加契約の採用、発効予定、既受理、継承債務がなく、共有部を除外しない条件でのみ85行。実装確認80、要修正0、検証のみ2、承認・外部入力待ち3。判定不能なら14行のうち該当行を保留し、適用が判明すれば対象に戻す。原台帳99行の判定と従来の全契約の母集団は維持。R30・R05を合格数に足していない。

### R30　実動確認へ

1. [反証の帰責](../../consensus/core/src/palw_state_v2/minimal_review/fault.rs)と[原資の記帳](../../consensus/core/src/palw_state_v2/minimal_review_fee/payment.rs)から[実支出の照合](../../consensus/src/pipeline/virtual_processor/utxo_validation/minimal_supplier.rs)へ。申立人、payer、提供者と受取人、同じ原資の拘束・使用量・釣銭を選択枝で照合する。未発行分や計算容量を現金化しない。
2. 欠落時は[資料の保留](../../consensus/src/consensus/gc2_material_gate.rs)で業務を止め、[既存IBD](../../protocol/flows/src/ibd/flow.rs)の `sync_qf1_original_material` で選択されたClaim・EXEC原本を再要求する。取込中と待機中の再取得が対象。[原本の取込](../../consensus/src/consensus/mod.rs)で受理記録・本文を検査する。同じ世代・版・先端で連続して最終ページまで確認後、`take_completed_refill` が一度だけ `request_gc2_resolution` へ進める。再編中の途中結果は使わない。
3. [履歴走査](../../consensus/src/pipeline/virtual_processor/processor/gc2_history_v1.rs)で実行済みの差分が欠けても新規支払へ戻さない。[一時差分](../../consensus/src/pipeline/virtual_processor/processor/bmr1_restore/minimal_supplier/walk.rs)は受理履歴と親子のUTXOが一致する場合だけ使う。再生不能なら保留し、[共有地点・採択起点](../../protocol/flows/src/ibd/gc2_bootstrap.rs)からの既存復元を用いる。Prunedの固定された[ページ再取得](../../consensus/src/model/stores/gc2_bootstrap/recovery/pages.rs)とArchivalの[所有履歴の再検査](../../consensus/src/consensus/factory/gc2_recovery/archive.rs)を区別する。欠損した任意のDB行が自動修復される保証はない。別起点への付替えや新規取得方式を追加しない。

①は[第299回の回帰](#handoff299)に加え、`minimal_supplier_requires_exact_debits_and_held_change_after_replay`、`missing_locator_needs_exact_bootstrap_or_retained_replay`、`missing_second_page_resumes_from_another_mirror_after_reopen`、`court_inventory_wakes_virtual_once_after_the_last_verified_refill_page` を確認する。

### R05　承認・配布版固有仕様待ち

1. [停止記録](../../consensus/src/model/stores/gc2_bootstrap/trust.rs)で停止を永続化し、[writerと署名の許可](../../consensus/src/model/stores/gc2_bootstrap/trust/selection.rs)を停止。[独立審査](../../consensus/src/model/stores/gc2_bootstrap/trust/review.rs)の `with_drained_writers` で進行中の書込を待ち、要求・固定値・[原本](../../consensus/src/model/stores/gc2_bootstrap/trust/review/record.rs)を照合する。[全原因の再検査](../../consensus/src/model/stores/gc2_bootstrap/trust/review/remediation.rs)と[既払・未払・原資・釣銭・手数料の再計算](../../consensus/src/model/stores/gc2_bootstrap/trust/review/payments/replay.rs)に選択履歴を使う。
2. [隔離専用の切替](../../consensus/src/model/stores/gc2_bootstrap/trust/review/handoff.rs)は承認対象と所有者を再検査し、管理情報を一括更新。原本移動の中断は保存済みの処理段階から再開する。[起動処理](../../consensus/src/consensus/factory/gc2_recovery.rs)は切替直後も停止し、修正版を同じ固定値で再起動したときだけ世代・選択状態・発行者を再検査して新writerを公開する。旧プロセスの権限を復活させない。[署名と送信](../../consensus/core/src/pq_accounts/trust_anchor.rs)にはローカルの許可を要求し、[RPC](../../rpc/core/src/gc2_protection.rs)と[SDK](../../misaka/palw/sdk/src/state_carriage_rpc.rs)、CLI、Wallet、Studioの再接続で旧観測を捨てる。画面表示で権限を付与しない。
3. 独立承認原本・公開承認値は未提供。`RELEASES`、`APPROVED`、`INDEPENDENT` は空。共通の入力型・原本検査・履歴再計算はあるが、未決定の配布版固有の `record::Decoder` と `payments::Recompute` の実体は未実装。仕様確定後に実装・登録し、正規の独立承認で再検査する。未設定時は対象の復旧を拒否し、停止を維持する。公開復旧の権限を設けない。

①の対象は `a_stopped_processor_can_only_observe_its_own_selection_without_payment_authority`、`stopped_payment_preflight_requires_both_legs_and_the_independent_reader_before_native_replay`、`committed_handoff_can_resume_on_either_side_of_archival_without_replacing_a_new_owner`、`fresh_and_recovered_writers_require_the_confirmed_issuer_and_same_selected_state_before_publication`、`a_committed_selection_veto_releases_the_recovered_companion_lease_and_never_reuses_it`、[第299回の読取回帰](#handoff299)。

### 静的確認の範囲

`python3 -B scripts/drills/t13_closure_coverage.py` で原台帳、全20復元行、46 IDと初回の別集計を照合。①は集計回帰 `test_initial_scope_cannot_award_a_pass_or_drop_unrelated_work` も対象に含める。比較元はLLMarket `dd1427441d` とStudio `4ea180a`。両枝の構文・差分を確認し、`codex/t13-integrated` のLLMarket `348a9547dc`・Studio `44faee8ea8` と仮マージ。既存AGENTS.md差分は対象外。型検査、ビルド、回帰実行、実機合格、実マージ、公開署名、実資金操作、配備、公開発効、pushは行っていない。EVM占有原本、D07、QF1のREVIEW_HOLDを維持。
