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
