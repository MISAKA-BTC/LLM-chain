# Codex④ A　実行契約・生成・Ticketの静的台帳

基準版 `8b22eee2546959ab57eea52c2268e6e17d299a8d`。原則と現行の同番号ADR・RFCを適用した。表の「基」はこの版、「改」はこの版への今回の差分で、固定commitは親の引継ぎに記録する。型検査、試験実行、実機比較、監査、公開可否は未判定。回帰欄は定義と期待値を示す。

Aの対象は103件（0002が27、0003が16、0004が26、0005の実行側が34）。静的な実装確認103件、実装残・接続待ち・仕様決定待ちは各0件。延期と他担当の範囲は分母外。統合版の総合判定は[引継ぎ](t13-contract-closure-handoff.md)に従う。

- 共通はDevnet・Testnet・Mainnetの同じ受付契約に適用する。T13新規GenesisでT12を引き継がない。元契約は選択側に残る既存受付・未決責任・履歴再生に限る。QはRFC-0005固有の固定版で、非報酬評価・既存隔離契約を区別する。公開採掘のREVIEW_HOLDを維持する。登録HEX64、GC2、最小GC2をQ専用frameに変換しない。最小版では独立Gate Cを要求する。QF1の採掘資格・評価採用はB、認証・失権はCの台帳へ接続する。
- 「選択復帰」は受理時の契約と期限を選択台帳の原点から開く処理。発効前の受付には旧版、発効点以後に新規受付したものには発効版を適用する。候補だけで書き込まない。同じ高さの別枝でも選択親・状態・import epochを再読し、変更時はundo後の行を再照合する。IBD中や依存資料の欠落時は停止し、再開時に元の署名、親、期限、責任を開く。資源不足は保留、署名・契約・構造不正は拒否する。モデル停止後の新規仕事を許可せず、既存の資料と審理を保持する。
- 「局所再開」は選択復帰後に同じartifactと入力で再実行する。演算中の一時値は合意状態にせず、失敗時に未commitの値を破棄する。seal済み世代のみ復旧する。配布情報は選択台帳の外にあり、再編による書換えを行わない。
- ソースは `consensus/core/src` の `palw_gc2`、`palw_tb1`、`palw_state_v2`、`palw_qf1`、`misaka/palw/tir/{lower,exec}/src`、`misaka/palw/remote/src/tb1_exposure/exec_input`、`kaspad/src/palw_tb1_holder` を中心に関数名で示す。常駐経路は funded_fast_cycle → resident_mining::next_plan → original_turn → funded_minimal_review → Lane::Award。手動操作を通常運転の前提としない。

## 0002　共通ランタイムと実行契約

| 要件ID・根拠節・版 | 採択状態・対象網・受付境界 | 入力・権限・時計・上限 | 通常入口→消費先 | 保存・undo・再開 | 外部観測と拒否理由 | 回帰名と期待値 | 実装commit・判定・残件 |
|---|---|---|---|---|---|---|---|
| 0002/1/実行契約固定 | 共通・登録時 | graph・重み・tokenizer・adapter・Readout | Runtime::open→opened_decoder→from_verified_registration | 選択復帰・classとinventory | descriptor相違拒否 | `gc2_runtime_rejects_self_reported_semantics_wrong_prompt_and_short_geometry` で置換拒否 | 基 実装確認 |
| 0002/1/役割別実行 | 共通・選出時 | 生成者と独立再実行者・元入力 | original_turn→TirExecutor、registered_audit→replay_live_original_inner | 局所再開・同じ数値入力 | 自己申告から承認しない | `independent_stream_matches_materialized_original_run_without_copying_accused_roots` で独立一致 | 基 実装確認 |
| 0002/2/型とレイアウト | 共通・登録時 | dtype・軸・padding・形状・位置上限 | PalwTirStepSpaceV1::new→ReadoutBinding::from_step_space | classから再導出 | 不正依存・commit形状を拒否 | `malformed_readout_dependency_never_reaches_a_producer` で拒否 | 基 実装確認 |
| 0002/2/有界アクセス | 共通・演算時 | 静的な参照範囲・前歴・入力上限 | TirExecutor→DecoderPositionTrace→tir_court | 局所再開・元position | 履歴外読出しを不許可 | `fixed_scale_program_has_in_range_reads_over_the_full_tir_position_domain` で全域 | 基 実装確認 |
| 0002/2/検査範囲 | 共通・元契約 | Init・Step・Readout・End | Trace::begin→finish、ReadoutRegistration::judge→judge_end | 選択復帰・認証済みleaf | 局所反証の範囲を限定 | `authenticates_both_records_before_adjudicating_the_terminal_link` で両方必要 | 基 実装確認 |
| 0002/3/未知kernel | 共通・登録時 | 発効済み型・kernel・クラス | PalwTirStepSpaceV1::new→mad2_admission::registration | 選択復帰・技術契約固定 | BFTだけで未知演算を追加しない | `unknown_primitive_set_and_unmetered_select_fail_closed` で未知演算拒否 | 基 実装確認 |
| 0002/4/元資材と変換 | 共通・変換時 | manifest・tensor範囲・順・長さ・digest | visit_fixed_scale_weights→visit_fixed_scale_tensors→read_verified | 元資材から局所再開 | 途中欠落・変更を拒否 | `streamed_codes_verify_all_chunks_and_leave_the_next_field_unread` で末尾照合 | 基 実装確認 |
| 0002/4/pack同一性 | 共通・open時 | inventory・数値program・既存fd | TirArtifactV1::open→LocalInstance::bind_inventory→check_weights_unmodified | 局所再開・pack再構築 | 別inodeの差替えを採用しない | `moving_weights_after_header_read_preserves_the_opened_inventory` で元読取 | 基 実装確認 |
| 0002/5/高速化同値 | 共通・backend選択 | 同一projection・CPU参照・GPU | LocalInstance::drive→TirExecutor→Trace::finish | 局所再開・全根比較 | 丸め変更や近似を承認しない | `batched_original_matches_serial_across_sliding_windows_and_short_final_batch` で一致 | 基 実装確認 |
| 0002/5/失敗時の再試行 | 共通・実行時 | 予約済みrollbackとデバイス完了 | LocalInstance::drive→KV・observer再試行 | commit位置だけ復帰 | 途中値・二重traceを破棄 | `failed_prediction_replays_from_committed_kv_and_observer_state` で同じ出力 | 基 実装確認 |
| 0002/6/低RAM実行 | 共通・資源予約時 | 重みtile・prefetch・共有ページ | TirArtifactV1→TirExecutorのprojection | 借用終了で解放・局所再開 | 必要量不足時は保留 | `mandatory_composite_pins_fit_before_projection_tiles_and_cached_rows` で上限遵守 | 基 実装確認 |
| 0002/6/KV退避 | 共通・長文脈 | 全因果履歴・host/disk実幅 | kv_spill_capacity→with_kv_spill→drive | 局所再開・未確定KV破棄 | 切詰め不可 | `batched_original_matches_serial_across_sliding_windows_and_short_final_batch` で短い最終batchも一致 | 基 実装確認 |
| 0002/6/中止と解放 | 共通・処理中 | RunControl・host/disk lease | with_run_control→Trace::finish→recover_retained_generations | seal済み優先・未完成を回収 | キャンセル後のreadyなし | `interrupted_generation_has_no_sealed_original` で未公開 | 基 実装確認 |
| 0002/7/正規observer | 共通・生成時 | prefillと生成を区別・位置順 | DecoderPositionTrace→Readout::step→finish | 局所再開・直前commitから | 余分なhead・step拒否 | `qf1_stateful_prediction_boundaries` で境界固定 | 基 実装確認 |
| 0002/7/最終長とspool | 共通・停止時 | 最悪値を先に確保・実長D | Trace::original→open_spool→finish | manifest・records・offsets | 未完成の木を返さない | `retained_capacity_covers_early_eos_and_matches_runtime_host_quote` で早期終了 | 基 実装確認 |
| 0002/8/予算分離 | 共通・受付前 | 実行・Node・Court・carrier別上限 | Runtime::required_trace_capacity→winner_capacity→Court | 選択復帰・原予約 | 単独または一括超過を拒否 | `each_stage_must_fit_together_in_one_native_block` で超過拒否 | 基 実装確認 |
| 0002/8/並列Job分離 | 共通・各Job | Job毎のRunControl・共有資材上限 | LocalInstance::for_job→drive | 局所再開・共有lease維持 | 別Jobを失敗扱いしない | `interrupted_generation_has_no_sealed_original` で次Job復帰 | 基 実装確認 |
| 0002/8/資源障害の型 | 共通・検査時 | native leaseと入力構造 | selected_gc2_replay_tokens→registered_audit | 同じ期限で再開 | WouldBlockとInvalidDataを区別 | `local_filing_capacity_is_retryable_and_malformed_input_is_not` で分類 | 基 実装確認 |
| 0002/9/適合ベクトル | 共通・変更時 | 同一入力・backend・失敗点 | LocalInstance→比較用scalar/通常版 | 局所再開・同じ素材 | Ticket差異を拒否 | `compare_first_and_warm_qf1_jobs` で再利用前後一致 | 基 実装確認・実測別 |
| 0002/10/固定数学 | 共通・実行時 | RMS・RoPE・exp・SiLU・固定丸め | fixed_scale_program→TirExecutor→tir_court | 局所再開・定数表を固定 | 境界演算差異は局所判定 | `compare_qf1_softmax` で整数参照一致 | 基 実装確認 |
| 0002/10/重みと前歴 | 共通・検査時 | 重みindex・KV位置・上限 | ReadoutRegistration::judge→tir_court | 選択復帰・認証済みsource | 別座標・上限外拒否 | `tile_bound_follows_both_branches_and_stops_at_commits` で有界 | 基 実装確認 |
| 0002/11.1/有界Node | 共通・検証時 | 選択済み資料・局所性 | qf1_terminal_carrier→judge_trace_geometry | 選択復帰・原資料 | Nodeに全面推論を要求しない | `court_inventory_capacity_is_pending_before_evaluation_and_retry_keeps_identical_evidence` で再試行 | 基 実装確認 |
| 0002/11.2/配布情報 | 共通・正式配布物作成 | 契約digest・commit・backend・vector・配布SHA256 | release-info.combine→release-manifest.write→check_execution_bindings→verify_release_info | 配布manifest v2、旧v1読取 | 対応表の欠落・重複・配布物不一致拒否 | `selftest` と `self_test` で引継ぎと差替え拒否 | 改 実装確認・公開値は別 |
| 0002/11.2/機器情報の分離 | 共通・仕事認証 | 契約・数値状態だけ | CanonicalComputation::work_key→ticket | 選択復帰・元キー | build ID等で抽選を増やせない | `different_attempt_and_selection_ids_do_not_rename_the_same_numerical_work` で同一 | 基 実装確認 |
| 0002/11.3/正式対応 | 共通・登録時 | 技術互換・BFT認可・有効版 | Runtime::open→common_admission | 選択復帰・元版 | 通常推論の成功だけでは受付不可 | `active_base_direct_attempt_refuses_missing_common_mining_authority` で拒否 | 基 実装確認 |
| 0002/12/独自実装の責任 | 共通・審理時 | 署名義務・原期限・裁定結果 | registered_audit→qf1_terminal_court | 選択復帰・証拠と元責任 | 最適化や局所OOMで自動処罰・補填なし | `selected_gc2_capacity_and_missing_history_do_not_become_invalid_filing` で保留 | 基 実装確認 |
| 0002/13/契約更新 | 共通・発効点 | 旧受付・新規・検査規則 | Runtime::open→gc2_selected_original_receipt | 選択復帰・既存責任維持 | 曖昧版を再解釈しない | `public_minimal_crossing_replays_original_parent_without_rewriting_prior_obligations` で元版保持 | 基 実装確認 |

## 0003　Job・tokenizer・生成

| 要件ID・根拠節・版 | 採択状態・対象網・受付境界 | 入力・権限・時計・上限 | 通常入口→消費先 | 保存・undo・再開 | 外部観測と拒否理由 | 回帰名と期待値 | 実装commit・判定・残件 |
|---|---|---|---|---|---|---|---|
| 0003/1/Job事前固定 | 共通・EXEC前 | 所有者・用途・モデル・入力・生成上限・prefix | paid_registration→ExecRegistration::inspect_context→Runtime::open | 選択復帰・元Job | 署名文脈の変更拒否 | `gc2_proposal_context_is_exact_bounded_and_has_no_version_fallback` で版固定 | 基 実装確認 |
| 0003/1/数値challenge | GC2・EXEC後 | 認証済EXEC・元Job・全seed | derive_input→input_from_authenticated→canonical_input | 選択復帰・元token列 | 外部ラベルだけの置換拒否 | `gc2_runtime_consumes_every_seed_byte_and_never_the_container_label` で全byte | 基 実装確認 |
| 0003/2/文字列仕様 | 共通・入力前 | 固定tokenizer・UTF-8・語彙・特殊ID・template | from_registered_tokenizer→encode_without_specials→paid_frame | 局所再開・元source照合 | 追加token・再BPE・位置変更拒否 | `qf1_all_bytes_keep_high_low_digit_and_segment_positions` で境界保持 | 基 実装確認 |
| 0003/2/事前資材 | 共通・所定profile | signed Open・部分位置・全長・元clock | TokenizerRegistrationOpenBodyV1::check_v1→check_open_v1→Finish | 選択復帰・部分と期限 | 未完了は利用不可 | `signed_open_and_bounded_wire_are_scope_bound` で元Open限定 | 基 実装確認 |
| 0003/2/Genesis同一性 | 共通・初回 | 登録済みclass・tokenizer・container | canonical_model_work_opening→verified_model_work | 選択復帰・元IDを再利用 | 取得不能は保留・勝手に再登録しない | `canonical_attempt_tokenizer_changes_cannot_substitute_context_result_or_registered_class` で置換拒否 | 基 実装確認 |
| 0003/3/生成規則 | 受付profile別 | 選択法・精度・乱数規則・制約・停止 | opened_decoder→Runtime::open→greedy_index | 局所再開・同率最小ID | 未定義samplingやgrammarを補完しない | `gc2_runtime_rejects_self_reported_semantics_wrong_prompt_and_short_geometry` で拒否 | 基 実装確認 |
| 0003/4/停止位置 | 共通・実行時 | L+T−1、実EOSまたは上限 | drive→stop_reason→judge_stop | 選択復帰・実長を再照合 | 終端後の追加forward拒否 | `qf1_native_readout_matches_supplied_vector_and_generation_boundaries` で境界 | 基 実装確認 |
| 0003/4/出力重複 | 共通・出力時 | 回答範囲・四根・実長 | verify_original_binding→gc2_selected_original_receipt | 選択復帰・同じOriginal | 別搬送に追加creditなし | `gc2_original_receipt_journal_replays_without_promoting_legacy_rows` で一意 | 基 実装確認 |
| 0003/5/prefix由来 | 元契約・prefix利用時 | 実claim・前歴・有効窓 | from_authenticated_v2→same_contract→leaf | 選択復帰・依存元と元期限 | 別由来・二重完了拒否 | `a_prefix_claim_cannot_be_reused_by_a_second_root` で再利用拒否 | 基 実装確認 |
| 0003/5/並列資源 | 共通・同時受付 | Job毎の実需要・共有供給上限 | verify_canonical_job_work→winner_capacity | 選択復帰・個別予約 | 供給不足を保留 | `stock_and_clocks_cover_every_admitted_case_without_parallel_discount` で総量確保 | 基 実装確認 |
| 0003/6/署名済み再開 | 共通・支払時 | 元入力UTXO・nonce・署名bytes・txid | paid_submission→resident_mining::next_plan | action原本と採択状態から再開 | 署名の自動再生成なし | `account_restore_never_reinvokes_the_signer_or_renews_an_attempt` で元試行 | 基 実装確認 |
| 0003/6/未確定釣銭 | 共通・原資予約時 | 選択済みUTXO・予約・ロック | resident_preflight::inspect→selected_coin | 選択復帰・再編後に再見積 | 未選択の出力を予約しない | `selected_inputs_reject_supplier_and_award_locks_even_without_a_bond` で拒否 | 基 実装確認 |
| 0003/7/負例と復帰 | 共通・再開時 | 入力・長さ・元受付 | selected_gc2_replay_tokens→replay_input_tokens | 局所再開・job root照合 | 誤語彙・誤長を拒否 | `gc2_history_rejects_wrong_prompt_count_vocab_and_actual_job` で拒否 | 基 実装確認 |
| 0003/8/Partの完全性 | 共通・Finish時 | 連続index・digest・欠損重複・全長 | part_v1→check_open_v1→Finish | 選択復帰・元Openごとに検査 | digest相違や再消費拒否 | `finish_work_rehashes_parent_parts_in_every_pass_but_parses_once` で再認証 | 基 実装確認 |
| 0003/8/搬送費と保持 | 共通・Open前 | 実原資・手数料・容量・保持期限 | tokenizer_registration_carriage_v1→charge_id_v1 | 選択復帰・入力別課金 | 重複登録・未資金を拒否 | `bookkeeping_bounds_scale_and_reject_underfunded_metadata` で不足拒否 | 基 実装確認 |
| 0003/8/長文脈状態鎖 | 適用profile・実行時 | 位置ごとの履歴根・末尾出力 | DecoderPositionTrace→verify_original_binding | 局所再開・位置別root | 回答分割で仕事を増やさない | `streamed_original_flat_and_tiled_trace_roots_equal_existing_whole_rows_codec` で同根 | 基 実装確認 |

## 0004　実行・Ticket・一回性

| 要件ID・根拠節・版 | 採択状態・対象網・受付境界 | 入力・権限・時計・上限 | 通常入口→消費先 | 保存・undo・再開 | 外部観測と拒否理由 | 回帰名と期待値 | 実装commit・判定・残件 |
|---|---|---|---|---|---|---|---|
| 0004/1/単一推論 | 共通・生成時 | 元入力からy・z・trace | original_turn→produce_trace→Trace::finish | 局所再開・同じ4根 | 別計算の混入拒否 | `replay_rejects_changed_ticket_or_count_without_publishing_an_original` で不一致拒否 | 改 実装確認 |
| 0004/2/descriptor | 共通・採用時 | class・演算・根・checker | ReadoutBinding::instance_descriptor→Runtime::open | 選択復帰・元版 | 署名モデルの置換拒否 | `gc2_runtime_rejects_self_reported_semantics_wrong_prompt_and_short_geometry` で拒否 | 基 実装確認 |
| 0004/3/事前予約 | 共通・初share前 | 全slot・owner・受益者・target・最大期間 | ExecRegistration→moe2_exec_close→winner_capacity | 選択復帰・原予約 | 過小予約を拒否 | `clocked_contract_checks_each_carrier_against_the_relay_limit` で超過拒否 | 基 実装確認 |
| 0004/3/当選条件付きPanel | 該当新規契約・EXEC前 | TicketQualifiedPanelV1・署名policy | accepts_mining_policy→check_winner_intake_authority→check_winner_funding | 選択復帰・permitと原予約 | 落選や事後変更では権利なし | `ticket_qualified_registration_has_its_own_advertised_boundary` で発効分離 | 基 実装確認 |
| 0004/3/独立席 | 共通・Panel抽選 | 初share・生成者除外・元資料 | panel_duty→replay_accepted_original→registered_audit | 選択復帰・元選出 | 当選を承認に代用しない | `wrong_replay_domain_or_changed_duty_cannot_reuse_a_signature` で別任務拒否 | 基 実装確認 |
| 0004/4/四根と唯一Ticket | 共通・停止時 | X・Y・Z・TRACE、kind・count・attempt | TreeBuilder→ticket→verify_qf1_body | 選択復帰・元四根 | 順序・木形・count相違拒否 | `streamed_disclosures_verify_for_every_index_in_ragged_trees` で全index | 基 実装確認 |
| 0004/4/厳密比較 | 共通・資格判定 | BE256 Ticket、257bit閾値、等号落選 | ticket_meets_target→ticket_qualifies→check_certified_original_target | 選択復帰・元target | 0と最大値の境界を区別 | `target_equality_loses_and_signed_snapshot_cannot_be_retargeted` で等号拒否 | 基 実装確認 |
| 0004/5/二重消費防止 | 共通・受付から認証 | Attemptと数値Work双方の所有者 | retain_original→gc2_certification::checked_work→validate_snapshot | 原子delta・選択復帰 | 別claimや孤立した索引を拒否 | `gc2_journal_rejects_relabelled_claim_and_snapshot_rejects_orphan_attempt` で復元拒否 | 基 実装確認 |
| 0004/5/権利変換 | 該当契約・当選時 | 原予約・permit・claim・期限 | winner_permit::award_permit_horizon→validate_winner_permits | 選択復帰・元予約と一括 | 権利なしで受賞しない | `restored_award_requires_a_permit_only_for_ticket_qualified_registration` で旧版保持 | 基 実装確認 |
| 0004/5/認証と受賞の分離 | 共通・選択時 | 承認receipt・選択位置・Award | gc2_selected_certification_receipt→AwardWorkV1::read | 選択復帰・既消費を保持 | 認証だけで発行しない | `deferred_frontier_requires_the_selected_award_and_state_branch` で別枝拒否 | 基 実装確認 |
| 0004/6/保証分離 | 共通・審査時 | G-EXEC・COLL・COST・USEの前提 | replay_live_original_inner→check_meter | 局所再開・実績だけ記録 | 一致から物理費用や有用性を認定しない | `graph_and_meter_resource_caps_are_checked_before_accounting` で上限先行 | 基 実装確認 |
| 0004/7/条件付き確率 | 共通・抽選時 | 固定targetと有効な独立仕事 | ticket_qualifies→work_weight | 選択復帰・整数のみ | 測定や再送で当選率を補正しない | `weight_uses_a_strict_257_bit_target_without_rounding_or_overflow` で厳密比較 | 基 実装確認 |
| 0004/8/成功効果と移行 | 元契約・発効境界 | 登録時のpaid/v2とtarget、close DAA | inspect_context→check_original_target | 選択復帰・新規への旧版fallback禁止 | T12用の初期値をT13に注入しない | `legacy_certified_work_retains_legacy_graph_and_container_commitments` で元契約維持 | 基 実装確認 |
| 0004/9/受入負例 | 共通・再実行時 | 署名本文・元attempt・数値入力 | verify_original_binding→replay_input_tokens | 選択復帰・原本を再認証 | 別carrierでも再抽選なし | `gc2_original_annex_signs_full_canonical_attempt_and_entire_body` で差替え拒否 | 基 実装確認 |
| 0004/10/署名済みexport | 該当prefix契約・元状態 | 非Genesis由来・ordinal・権限・実原資 | palw_tir_prefix_export_owned_v2→from_authenticated_v2 | 選択復帰・依存元と担当者 | 別範囲・署名元を拒否 | `rfc40_tir_export_owned_wrong_scope_opening_capacity_or_clock_never_advances` で不進行 | 基 実装確認 |
| 0004/10/推移依存と期限 | 該当prefix契約・受理時 | 全先祖・最短の有限窓・原担当 | resolve_rooted→admit→same_contract | 選択復帰・元期限を保持 | 依存先の失効・競合を反映 | `rfc40_tir_export_owned_admission_keeps_actual_funding_and_finite_holds_mandatory` で不足拒否 | 基 実装確認 |
| 0004/11/モデル更新境界 | 共通・更新前後 | 新規版と旧義務・後発反証 | Runtime::open→gc2_certification::verify_replayed_receipt | 選択復帰・元キー | 更新・失権から再抽選しない | `public_minimal_crossing_replays_original_parent_without_rewriting_prior_obligations` で維持 | 基 実装確認 |
| 0004/12/終端時刻 | 新規有償・受賞直前 | 最後の有効DAAを含む、次の到達DAA | update_deferred_award_window_scoped→expire_deferred_awards／sweep_minimal_deferred_awards | 選択復帰・due行は延長不可 | 飛越し後の受賞を拒否 | `zero_issuance_expiry_returns_reservation_and_records_disposition_in_one_replayable_delta` で一回 | 基 実装確認 |
| 0004/12/終端会計 | 新規有償・失効時 | 予約owner・未受賞・未処分 | expire_deferred_award_due→expire_unawarded_exec_reward | 期限行・返却を同じdeltaでundo | 発行・burn・正の消費なし | `expiry_rejects_a_different_owner_before_releasing_any_budget` で他者返却不可 | 基 実装確認 |
| 0004/12/元義務継続 | 新規有償・失効後 | 元資料・Court・保護期間 | pinned_minimal_award_reservations→gc2_trace_retention | 選択復帰・元期限 | 返却による未決責任の消失なし | `minimal_final_restore_preserves_original_expiry_without_an_old_g14_anchor` で元期限保持 | 基 実装確認 |
| 0004/GC2/事前文脈 | GC2・share前 | 既存anchor・順序・親状態根・EXEC | WorkContext::execution_context_id→Runtime::check_context | 選択復帰・元開示 | 同高別枝・未確定根拒否 | `pre_share_context_requires_the_same_anchor_order_and_contract` で一致必須 | 基 実装確認 |
| 0004/GC2/数値履歴結合 | GC2・生成時 | effective_seed全幅・元token | derive_selected_input→canonical_input | 選択復帰・attempt labelを入力にしない | 短縮置換拒否 | `the_anchor_actually_changes_the_model_input_prefix` で変化 | 基 実装確認 |
| 0004/GC2/計算同一性 | GC2・再包装時 | artifact・数値入力・位置・停止 | CanonicalComputation::work_key→checked_work | 選択復帰・所有者照合 | 別選択IDの同じ仕事は同一 | `different_attempt_and_selection_ids_do_not_rename_the_same_numerical_work` で同一キー | 基 実装確認 |
| 0004/GC2/認証ID | GC2・選出時 | 本文・凍結選出とsubject | certification_subject→subject_id→certificate_id | 選択復帰・receipt再認証 | 搬送IDで認証を代用しない | `gc2_selected_certificate_receipt_round_trips_and_undoes_exactly` で復元 | 基 実装確認 |
| 0004/最小GC2/モデルtarget | 最小版・登録時 | 固定モデルCCU・元target、Job量と区別 | verified_model_work→canonical_job_maximum→check_certified_original_target | 選択復帰・元snapshot | Jobの実長で閾値を動かさない | `bft_cannot_admit_under_or_overstated_reference_or_maximum_ccu` で基準と最大を照合 | 基 実装確認 |
| 0004/同時当選/独立仕事 | 共通・同一anchor | 異なるattempt・workと認証元 | gc2_certification::work_with_point→verify_replayed_receipt | 選択復帰・両索引を照合 | 独立仕事を排除せず競合認証は保留 | `gc2_journal_rejects_relabelled_claim_and_snapshot_rejects_orphan_attempt` で競合拒否 | 基 実装確認 |

## 0005　QF1の実行とReadout

| 要件ID・根拠節・版 | 採択状態・対象網・受付境界 | 入力・権限・時計・上限 | 通常入口→消費先 | 保存・undo・再開 | 外部観測と拒否理由 | 回帰名と期待値 | 実装commit・判定・残件 |
|---|---|---|---|---|---|---|---|
| 0005/1.1/形状 | Q・変換時 | 36層・4096・12288・Q32/KV8・幅128・語彙151936 | qf1_local::program→fixed_scale_program→build_program→visit_fixed_scale_tensors | 局所再開・登録済みgraph | 異なる重み配置を拒否 | `fixed_scale_program_has_in_range_reads_over_the_full_tir_position_domain` で位置域 | 基 実装確認 |
| 0005/1.2/実行時固定 | Q・モデルopen | manifest・scale37本・final norm・型別inventory | qf1_local::bind_standalone→LocalInstance::bind_inventory→instance_descriptor | 局所再開・同じ登録物 | 異なるdescriptorを代用しない | `private_qf1_work_key_matches_composite_and_portable_artifact` で同一仕事 | 基 実装確認 |
| 0005/2.1/整数演算 | Q・各位置 | i8射影・A16・i32広logit・Q24・i64/i128 | build_program→TirExecutor→greedy_index | 局所再開・整数値 | 浮動小数への置換を許さない | `exact_signed_rounding_and_lowest_lane_greedy_rules_cannot_be_replaced_by_floor_rounding` で境界 | 基 実装確認 |
| 0005/2.2/scaleと丸め | Q・変換時 | 固定乗数・shift・HAFZ・saturation | projection→Narrowing→TirExecutor | 登録済みscaleで局所再開 | 位置依存の自由変更不可 | `compare_qf1_softmax` で参照一致 | 基 実装確認 |
| 0005/3.1/固定frame | Q・Job準備時 | 3区間を別にtoken化・UTF-8 ordinary | Qf1Prompt::from_registered_tokenizer→frame | 選択復帰・sourceとtokenizer照合 | 追加IDや区間再符号化を拒否 | `qf1_all_bytes_keep_high_low_digit_and_segment_positions` で順序固定 | 基 実装確認 |
| 0005/3.1/HEX64 | Q・EXEC後 | 32byteを上位→下位、単射16ID | attempt→paid_frame→frame | 局所再開・seedから再導出 | 異なる桁・語彙外を拒否 | `qf1_all_bytes_keep_high_low_digit_and_segment_positions` で256値 | 基 実装確認 |
| 0005/3.2/長さ | Q・受付前 | 1≦G≦1024、L+G−1≦8192 | from_registered_tokenizer→length→check_paid_job→check_capacity | 局所再開・元のG | 超過を切詰めず拒否 | `frame_budget_includes_all_segments_and_never_truncates_the_job` で上限と超過 | 改 実装確認 |
| 0005/3.2/位置とmask | Q・各位置 | 0開始・同一試行のKV 0..p | drive→TirExecutor→trace/prefill | 局所再開・paddingを除外 | 別試行KVを混ぜない | `batched_original_matches_serial_across_sliding_windows_and_short_final_batch` で同根 | 基 実装確認 |
| 0005/4/一位置graph | Q・演算時 | QK norm・半分割RoPE・因果attention・SwiGLU・untied head | build_program→TirExecutor→ReadoutBinding | 局所再開・層別history | 不正なresidual依存拒否 | `fixed_scale_program_has_in_range_reads_over_the_full_tir_position_domain` で全位置 | 基 実装確認 |
| 0005/4.1/選択と停止 | Q・token決定時 | 同率最小ID、151643/151645優先 | greedy_index→stop_reason→judge_early_eos | 選択復帰・元上限 | 早すぎる停止とEOS後継を拒否 | `qf1_native_readout_matches_supplied_vector_and_generation_boundaries` で境界 | 基 実装確認 |
| 0005/4.2/実行回数 | Q・生成時 | prefillの非決定位置にheadなし | drive→Trace::finish→check_original_counts | 局所再開・実長 | 余分なheadは加算しない | `qf1_decision_positions_do_not_execute_the_last_output_again` で末尾非forward | 基 実装確認 |
| 0005/5/残差と時系列 | Q・決定位置 | [T,37,4096]の順・全層clamp後と最終norm | ReadoutBinding::from_step_space→Readout::step | 局所再開・各step順 | 欠損や他のproducer拒否 | `malformed_readout_dependency_never_reaches_a_producer` で拒否 | 基 実装確認 |
| 0005/6.1/正規bytes | Q・Readout時 | tag・LE32位置・LE16符号付・1step 303109 B | Readout::step→finish→z | 局所再開・全step一致 | −32768と長さ相違拒否 | `qf1_native_readout_matches_supplied_vector_and_generation_boundaries` で既知値 | 基 実装確認 |
| 0005/6.2/分割非依存 | Q・stream時 | 4096 B・最終flag・counter・End | ChunkStream::push→finish、digest_only | 局所再開・chain保持 | 末尾・counter改変拒否 | `qf1_native_readout_matches_supplied_vector_and_generation_boundaries` で同一z | 基 実装確認 |
| 0005/6.3/値の意味 | Q・照合時 | zはデータ同一性に限定 | replay_accepted_original→replay_trace_with_original | 元四根で局所再開 | zだけでは承認不可 | `replay_rejects_changed_ticket_or_count_without_publishing_an_original` で拒否 | 改 実装確認 |
| 0005/7.1/trace範囲 | Q・生成時 | Init・TIR値・history・decision・Readout・End | Trace::original→open_spool→finish | recordsとoffsets、seal時の全木 | 欠損・同長破損を拒否 | `same_length_disk_corruption_fails_seal` で拒否 | 基 実装確認 |
| 0005/7.2/有界checker | Q・局所審理 | 32圧縮、最大2050値・34tile、前chain | ReadoutRegistration::judge→HashChunk::verify | 選択復帰・認証済み局所資料 | 別位置・別layer・不正chain拒否 | `qf1_native_readout_matches_supplied_vector_and_generation_boundaries` でchain改変拒否 | 基 実装確認 |
| 0005/7.3/leaf順と木形 | Q・commit時 | 64lane・32行history・canonical位置 | Trace::finish→TreeBuilder::finish_with_check | retained_generationと元count | 余剰leaf・欠落拒否 | `collecting_two_paths_preserves_each_opening_including_padding_and_coincident_indices` でpadding確認 | 基 実装確認 |
| 0005/7.4/独立検証 | Q・検証時 | 外部TicketとTRACE count・元入力 | replay_trace_with_original→Trace::begin→check_original_count→CompareOriginal | 局所再開・検証者は世代を発行しない | 誤countは実行前・誤Ticketは完走後拒否 | `replay_rejects_changed_ticket_or_count_without_publishing_an_original` で再試行一致 | 改 実装確認 |
| 0005/7.4/局所裁定 | Q・反証時 | 認証済み両record・原期限 | end_case→judge_end→qf1_terminal_court | 選択復帰・元の申立 | 資料なしを無罪や成功にしない | `authenticates_both_records_before_adjudicating_the_terminal_link` で両record必須 | 基 実装確認 |
| 0005/8.1/attempt | Q・EXEC後 | 固定contextとTB1 beaconの32byte | attempt→paid_frame→input_root | 選択復帰・元EXEC | 任意nonce不可 | `qf1_all_bytes_keep_high_low_digit_and_segment_positions` で全桁 | 基 実装確認 |
| 0005/8.2/木の分離 | Q・停止時 | kind・count・index・padding・attempt | TreeBuilder::with_openings→TreeRoot::verify_opening | 局所再開・同じ木形 | 別種・別index拒否 | `streamed_disclosures_verify_for_every_index_in_ragged_trees` で全位置 | 基 実装確認 |
| 0005/8.3/抽選値 | Q・四根完了時 | 入力・回答・Readout・TRACEの順 | ticket→ticket_qualifies | 選択復帰・元target | 自由fieldなし | `target_equality_loses_and_signed_snapshot_cannot_be_retargeted` で再抽選不可 | 基 実装確認 |
| 0005/9/履歴再利用 | 共通・公開再検査 | Claim・原block・契約・全入力・四根・窓 | ready_fees→audit_live_original_for→local_replay_key_v1→discover | 再編でmatched・部分結果と旧replayを破棄、IBD後に再開 | 異なる入力でpending要求も再利用しない | `local_replay_reuse_binds_selected_input_contract_and_all_four_trees` でキー相違、`only_the_same_import_and_selected_descendants_keep_the_wait` で別枝の待機破棄 | 改 実装確認 |
| 0005/9/最適化と計時 | Q・測定時 | cold/warm・backend・Job独立 | LocalInstance::for_job→drive→TraceTimings | 局所再開・性能記録は診断のみ | warm結果で認証を省略しない | `compare_first_and_warm_qf1_jobs` で区別 | 基 実装確認 |
| 0005/11/資源と実仕事 | 共通・事前と認証後 | 上限Gで予約し実Tと位置数・routeを請求 | canonical_job_maximum→check_original_counts→check_meter | 選択復帰・署名facts | dummy・再送・未実行head不算入 | `qf1_decision_positions_do_not_execute_the_last_output_again` で実長 | 基 実装確認 |
| 0005/12/QF1-01 | Q・適合回帰 | 形状・gain共有・重み | qf1_local::program→固定SHA256検査→bind_standalone | 元資材から再開 | 異なる重み拒否 | `streamed_codes_verify_all_chunks_and_leave_the_next_field_unread` で全断片 | 基 実装確認・実測別 |
| 0005/12/QF1-02 | Q・適合回帰 | 256値・区間境界・上限 | frame→length | 元入力から再開 | 切詰め不可 | `frame_budget_includes_all_segments_and_never_truncates_the_job` で拒否 | 改 実装確認 |
| 0005/12/QF1-03 | Q・適合回帰 | 独立backend・丸め・tie | drive→scalarとprojectionの比較 | 同じ重みから再開 | 誤差許容なし | `selected_projection_counts_only_committed_calls_and_retries_original` で同一四根 | 基 実装確認・実測別 |
| 0005/12/QF1-04 | Q・適合回帰 | 単一token・EOSと上限・余剰post | stop_reason→judge_stop | 局所再開・同じG | 不正な実長拒否 | `qf1_stateful_prediction_boundaries` で境界 | 基 実装確認 |
| 0005/12/QF1-05 | Q・適合回帰 | 37行・LE16・chunk分割 | Readout::step→digest_only | 局所再開 | 誤った値の後も元のstep | `qf1_native_readout_matches_supplied_vector_and_generation_boundaries` でz一致 | 基 実装確認 |
| 0005/12/QF1-06 | Q・適合回帰 | history・source・chain・End | judge_trace_geometry→judge_end | 選択復帰・元資料 | 不正な終端を棄却 | `retained_end_matches_the_reported_original` で終端照合 | 基 実装確認 |
| 0005/12/QF1-07 | Q・適合回帰 | D=1・count・target | Trace::finish→ticket_qualifies | 局所再開 | 再投稿で変化なし | `replay_rejects_changed_ticket_or_count_without_publishing_an_original` で全根照合 | 改 実装確認 |
| 0005/12/QF1-08 | Q・実機測定入口 | 実artifact・Job・前処理・cache条件 | qf1_cli/benchmark→LocalInstance | 計測記録、選択状態は不変 | 未測定を合格にしない | `compare_first_and_warm_qf1_jobs` で初回と再利用を分離 | 基 実装確認・実機比較は未実施 |

### 適用除外と境界

画像・動画採掘、モデル改善は延期。未採択のモデル別ルール拡張やMWA1を有効化しない。0005 §1.2の登録側・§10とQF1-09/10は [Bの台帳](t13-contract-closure-models.md) に一度だけ計上する。QF1-08の試験実績やG-USEの判定は未取得。測定を採用条件に加えない。

### 配布情報の受渡し

正式版の `release.json` の `execution_contracts` は審査済みの対応表で、各行に `platform`、配布物のファイル名 `artifact`、適用契約の `contract_digest`、`backend`、適合vectorの `vector_sha256` を指定する。release-info が引き継ぎ、release-manifest の write は同じ platform の行に実装commitと配布物の実SHA256を追加する。PREPARED・LOCKED_IN・ACTIVEで欠落時は拒否する。verify は指定された RELEASE-INFO と照合する。公開値は未設定。合意判定や採掘許可を配布情報に依存させない。

### 静的確認と再開条件

- 変更Rustはrustfmtの標準出力で構文のみ、変更PythonはASTのみを確認した。git diff --checkと台帳の回帰定義名照合を実施した。ビルド・型検査・試験・署名・実DB操作・公開は実施していない。
- ①へは同じ固定版でA01〜13・B01〜15・C01〜07・D01〜11を全行引き継ぐ。特に入力超過、D=1、誤countと誤Ticket、再編後の照合済みキャッシュ、別import、復旧後の二重計上、満了時刻の飛越し、正式配布対応表の欠落を確認する。自然受賞や支払を初回Finalと別判定にする。
- Agent Graph の公開用合成例のみで review / high、gpt-6.3-astra。プレビューと送信のSHA256は `bab64eeb962714af359c0fc7b40409effb85f3d39e2ad58f3368ed49254bb8a3`、入力184・出力1035（推論113を内数）・計1219、0.042872 USD、完了。選択済み実行契約を再利用条件に含める助言を採用した。入力・出力の自動実行や独立監査への算入は行わない。
