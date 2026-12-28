# T13 契約・発効・新規Genesisの実装台帳　Codex④

基は `8b22eee2546959ab57eea52c2268e6e17d299a8d`、Δは[引継ぎの実装列](t13-contract-closure-handoff.md)。[担当仕様](t13-codex4-closure-goal.md)・[共通条件](t13-rfc-closure.md)は統合先 `5332e14bb7` と `37f6e9dfac` の追補を含む。[原則](../PRINCIPLES.md)、[現行RFC](../rfc/README.md)と[同番号ADR](../adr/README.md)を適用した。確認は通常呼出しと回帰定義の静的照合に限る。実動・監査・公開許可は別判定。

## 主担当の採択義務

| RFC | 一意な義務 | 実装確認 | 実装残 | 接続待ち | 仕様決定待ち | 参照 |
|---|---:|---:|---:|---:|---:|---|
| 0002 | 27 | 27 | 0 | 0 | 0 | [実行契約](t13-contract-closure-execution.md) |
| 0003 | 16 | 16 | 0 | 0 | 0 | [Job・再実行](t13-contract-closure-execution.md) |
| 0004 | 26 | 26 | 0 | 0 | 0 | [Readout・Ticket](t13-contract-closure-execution.md) |
| 0005 | 47 | 47 | 0 | 0 | 0 | [演算とQF1-01〜08の34件](t13-contract-closure-execution.md)と[実体識別・資格・QF1-09〜10の13件](t13-contract-closure-models.md) |
| 0007 | 40 | 40 | 0 | 0 | 0 | [BFT認可](t13-contract-closure-models.md) |
| 0008 | 38 | 38 | 0 | 0 | 0 | [選出・交代・検証](t13-contract-closure-certification.md) |
| 0011 | 90 | 90 | 0 | 0 | 0 | [認証・反証・失権](t13-contract-closure-certification.md) |
| 0013 | 25 | 25 | 0 | 0 | 0 | 下表。§10による最小GC2の計数・会計に限定 |
| 0017 | 40 | 40 | 0 | 0 | 0 | [停止とBMR1](t13-contract-closure-models.md) |
| 0020 | 68 | 68 | 0 | 0 | 0 | 共通の起動・配布・復元と受付35件、§11.2の33対象 |
| 合計 | 417 | 417 | 0 | 0 | 0 | 担当内の静的集計。20行の横断照合と各追補を加算しない |

統合82の集計時点では416件中414件。① `41125a0d82` で旧署名と生成口の2件を再照合し、外部から直接届く取引の同一受付を§11.3から1件追加した。生成経路を除いても他の実装から取引を受け取れるため、設定・発行機能の除去とは独立に検査する。10種の取引、14個の設定、各網、各入口、認証量の復元修正は個別に加算しない。

- **0020/11.2/29**　[初回Falcon](t13-contract-closure-falcon.md)と[旧権限、proxy・relay・bridgeの拒否](t13-contract-closure-ec.md)。②の選択親、nonce、費用上限を同じ版で照合した。
- **0020/11.2/32**　[公開版と既存債務の分離](t13-contract-closure-handoff.md#廃止対象の境界)。③のCLI・直接の資金手当と④の起動・設定・Panel・依存を照合した。配布物の一致、監査と実動は別工程。

### 分母から除いた範囲

| 根拠 | 扱い |
|---|---|
| 0008・0011の対象外2行 | CPN1新規nonceと未採択の公開P2数値。承認の検査と未設定拒否は採択義務に含む |
| 0013 §§1〜9 | MWA1はPROPOSED_DESIGN_NOT_ACTIVATED。§3の表は§10が指定する範囲で参照。提案の共通targetやEXEC供給・報酬変更は無効 |
| 0020 §§6、8、11.6〜11.8、12.1〜12.7、各試験追補 | 運転結果・文書監査・独立レビューは別工程。T12の安定実測、T12からの権利・DB移行、隔離案の公開転用は新Genesisの対象外。同一網の読み取り・保存は維持 |
| 0005、0007、0017 | REVIEW_HOLDの解除、延期された画像・動画採掘・改善の稼働は対象外。旧契約の資料・未決責任を保持 |

## 時計、撤回、復元の共通条件

発効DAAは新規の選択受理点で等号を含む。候補時点の予測を署名・資産・確定の根拠にしない。切替の直前・等号・直後、飛越し、同一高さと同一Blue値の別枝、旧枝へ戻る場合を比較する。期限・役務窓は元の包含条件または排他的終端を維持。合意時刻、選択順、正規Workの時計を相互変換しない。Heartbeatと進行中Jobは認証量に加えない。

管理履歴の先頭は独自GenesisのDAA 0とparams・scheduleの組。元のJob、Claim、Ticket、役務、未決Court、旧債務は受理時の枝と版で再読する。同期・再起動は最終保存点のblock、root、世代と適用済みの末尾を照合し、次の未適用分から再開。不一致は保留して原本を再取得する。別枝では撤回後の親に従い一度だけ再適用する。新規の資金操作は再度現用世代を照合する。

## RFC-0013　採択された計数・会計

| 要件ID・根拠節・版 | 採択状態・網・受付 | 入力・権限・時計・上限 | 通常入口と消費先 | 保存・undo・再開 | 観測・拒否理由 | 回帰名と期待 | 実装commit・判定 |
|---|---|---|---|---|---|---|---|
| 0013/3.1/規範表 | 最小GC2新規のみ | meter版、TIR世代、型とshape | ModelWorkProfileV1::check_program → meter | 登録openingとgraphを再読 | 未対応演算は不受理 | `unknown_primitive_set_and_unmetered_select_fail_closed` 未計量を拒否 | Δ 実装確認 |
| 0013/3.2/演算位置 | 最小GC2 | Prefill、Decode、Attention、Stop | check_original_counts → check_meter | 元Jobの実行回数を固定 | 最終出力の余分な処理を拒否 | `qf1_decision_positions_do_not_execute_the_last_output_again` 終端を除外 | Δ 実装確認 |
| 0013/3.2/稼働Expert | 同上 | 受理時の正規経路とcommit点 | check_program → live_node → check_meter | 元開示と区間を保存 | 未commit TopKを拒否 | `canonical_meter_preserves_tir_topk_commit_requirement_for_objective_refutation` 全graphを検査 | Δ 実装確認 |
| 0013/3.3/既認定prefix | 同上 | 元prefixとKV、稼働位置 | canonical_ccu → verify_retained_canonical_job_work | 同じ原票から再構築 | 未認定参照と架空Expertを拒否 | `unrecognized_prefix_and_fake_expert_work_are_rejected` 水増し不可 | Δ 実装確認 |
| 0013/3.3/重複作業 | 同上 | 余白、重複、再実行を除外 | check_meter → ccu | facts.idを再計算 | 実装の物理時間は採点外 | `extra_committed_padding_does_not_increase_ccu` 額不変 | Δ 実装確認 |
| 0013/3.4/Node資源 | 同上 | graph、集計表、計数事実の上限 | verify_canonical_job_work → check_program | 原開示を読み直す | 過大graphを計上前に拒否 | `graph_and_meter_resource_caps_are_checked_before_accounting` 上限超過不可 | Δ 実装確認 |
| 0013/10.1/基準と最大 | BFT認可版 | 認証済み式、参照Job、最大Job | canonical_model_work_opening → verified_model_work | 登録世代とmeterを保持 | 申告量による置換不可 | `admitted_reference_and_maximum_are_node_derived_not_registrar_scalars` 基準・最大を再導出 | Δ 実装確認 |
| 0013/10.1/更新 | 新規モデル版のみ | 正規決議、参照・最大値、元署名 | canonical_registration_matches → check_program | 提案と元登録を対応 | 改変された基準を拒否 | `bft_cannot_admit_under_or_overstated_reference_or_maximum_ccu` 過大過小とも不可 | Δ 実装確認 |
| 0013/10.1/Genesis開示 | 自律profileの初回P2 | 登録と全classのopening | validate_startup_registry → mainnet_genesis_work_inventory | 最初に境界をまたぐ子に記録 | 欠落class拒否 | `work_openings_must_cover_the_exact_class_inventory` 全件一致 | Δ 実装確認 |
| 0013/10.2/係数 | 版付き新規Job | 正のW_refとW_unit | derive_model_target → quote_fast_job_economics | globalと係数を凍結 | 自己申告の係数不可 | `target_uses_reference_model_ccu_and_exact_canonical_ratio` 整数比一致 | Δ 実装確認 |
| 0013/10.2/精度と停止 | 同上 | 512bit乗算後除算、明示上限 | derive_model_target → validate | snapshotから再計算 | global又は導出値0は新規停止 | `target_multiplies_before_dividing_and_reports_cap_and_stops` 0と極値確認 | Δ 実装確認 |
| 0013/10.2/観測 | 同上・署名前 | 凍結値とtip、候補DAA | validated_target → quote_view → checked_quote | canonicalEconomicsHexから再計算 | 上限到達と端数の表示不一致を拒否 | `quote_reports_cap_and_rounding_independently_from_frozen_inputs` 同値到達と丸めを区別 | Δ 実装確認 |
| 0013/10.2/抽選前固定 | EXEC乱数前 | 登録ID、元モデル、Ticket < target | verify_fast_job_economics → ticket_wins | 再送時も同一試行 | 等値・再抽選拒否 | `target_equality_loses_and_signed_snapshot_cannot_be_retargeted` 境界不変 | Δ 実装確認 |
| 0013/10.2/枝別復元 | 新規・既存 | selected block、Blue、DAA | current_fast_job_snapshot_for_admission → verify_retained_fast_job_economics | validate_stateとcheck_deltaで再検査 | 同一Blue別親と未来拒否 | `target_snapshot_rejects_a_sibling_at_equal_blue_and_reopens_on_rollback` DAA据置可 | Δ 実装確認 |
| 0013/10.2/共通更新 | 全認可モデル | 元lease、絶対時刻、自然当選集合 | natural_target → retarget → snapshot | 窓ごとに元targetと集計保存 | 未完窓や同一winnerの重複不可 | `closing_window_is_immutable_and_zero_target_hold_cannot_freeze_positive_target` 確定窓不変 | Δ 実装確認 |
| 0013/10.3/計数事実 | 元Original | 四Root、Stop、モデル、WorkKey | verify_retained_canonical_job_work → verify_miner_work | 署名とfactsを同じClaimで照合 | 同値総量に別事実は不可 | `facts_are_committed_separately_from_an_equal_total` commitment相違 | Δ 実装確認 |
| 0013/10.3/両席再実行 | G14と独立Gate C | 各正規席の一回の再計算 | validate_work → verified_minimal_approval | 各席原票と割当を復元 | 一席や別役務の転用不可 | `two_full_signed_replays_bind_exact_original_roles_result_and_node_ccu` 両署名一致 | Δ 実装確認 |
| 0013/10.3/最大予約 | 受付前 | 0 < actual ≤ Job最大 ≤ モデル最大 | canonical_job_maximum → verify_fast_job_economics | 予算元、モデル、原予約額を照合 | 自己申告や後からの増額不可 | `a_structurally_valid_minimal_quote_cannot_replace_native_ccu_authority` 正規値必須 | Δ 実装確認 |
| 0013/10.3/報酬額 | 両承認後、発行は別判定 | 元R_base×actual÷W_ref切捨て | actual_reward → minimal_review_nominal_reward | 原予約額と未消費額を保存 | 二重係数・旧共通単価を加えない | `native_reward_is_checked_floor_without_difficulty_double_multiplier` 計算保存 | Δ 実装確認 |
| 0013/10.3/発行条件 | 成熟と受賞判定別 | 元Claim・Ticket、資本と発行枠 | moe3_award → fee finalization | 元原資で一回、配分50/20/20/5/5 | 未決なら拘束継続 | `gc2_maturity_keeps_source_locked_without_complete_selected_confirmation` 未成熟拒否 | Δ 実装確認 |
| 0013/10.4/署名範囲 | 元の役務認証 | 席・役務・世代・四Root・facts | retained_pair → check_saved_approval | CURRENTと全割当を照合 | 旧席・異なる結果は無効 | `compact_approval_requires_exact_signed_operators_ccu_and_current_assignments` 現用割当必須 | Δ 実装確認 |
| 0013/10.4/両席の虚偽 | 通常受付 | Node再計算量と各申告 | validate_work → reconstruct_replay_receipt | 復元後も同式 | 双方同じ過大過小でも拒否 | `matching_false_original_and_both_replays_do_not_override_node_meter_or_source` 補完禁止 | Δ 実装確認 |
| 0013/10.4/責任特定 | 公開反証 | 元の演算位置と認証済みopening | minimal_review::fault → responsible | 役務別offenceと決定点 | 単なる失敗でSlashしない | `authenticated_terminal_distinguishes_false_facts_from_a_matching_execution` 帰責を分離 | Δ 実装確認 |
| 0013/10.5/未決保全 | 公開反証6時間・適用版 | 元期限、証拠、未決責任 | minimal_work_fault_decision → creditと成熟 | 再編時は原事件を再読 | 資料不足と未決中は保留 | `pending_material_or_refutation_holds_only_its_original_review_until_undo` 他Job継続 | Δ 実装確認 |
| 0013/10.5/既存案件 | 元契約の継続のみ | 受付時target、価格、資産、期限 | verify_retained_fast_job_economics → minimal_review_nominal_reward | 元leaseとsnapshotの保持・undo | 後発のtarget変更不可 | `target_frames_are_charged_to_real_lease_and_replay_undo_preserve_state` 完全復元 | Δ 実装確認 |

## RFC-0020　設定と受理

| 要件ID・根拠節・版 | 採択状態・網・受付 | 入力・権限・時計・上限 | 通常入口と消費先 | 保存・undo・再開 | 観測・拒否理由 | 回帰名と期待 | 実装commit・判定 |
|---|---|---|---|---|---|---|---|
| 0020/1/共通設定 | 3網の通常起動 | NetworkIdと配布版 | daemon/startup::resolve → shipped_network | 各起動で再導出 | 未設定網の起動拒否 | `three_releases_agree_on_idle_startup_and_refuse_unconfigured_exec` 未設定laneを拒否 | Δ 実装確認 |
| 0020/2/登録事前検査 | 登録と起動 | 所属網・Genesis・起動引数 | enrollment_params → configured → readiness::evaluate | 署名・資産取得前に同じ設定を再読 | 対象網不一致を拒否 | `enrollment_and_normal_preflight_use_the_same_release_before_custody` 選択共通 | Δ 実装確認 |
| 0020/3/試験設定分離 | 新公開Genesis | 隔離故障・salt・旧設定 | has_drill_settings → resolve | 配置設定を毎回読む | 公開網で未適用のまま拒否 | `public_profiles_refuse_drill_inputs_before_any_release_or_key_access` 鍵取得前に停止 | Δ 実装確認 |
| 0020/4/時計の分離 | 3網の同一契約 | 原DAA、合意時刻、Blue | contract_at → selected_contract | 候補と受理点を独立選択 | 発効飛越と後退を許す | `enrollment_writer_pins_survive_reopen_skip_retreat_and_old_receipts` 元版維持 | Δ 実装確認 |
| 0020/4.1/役務間通信 | 公開・隔離の原委任 | 版とGenesis、席、鍵 | duty_keys/transfer/wire::scope → KEY06 | 元委任と期限で再開 | 他網鍵・別世代拒否 | `six_successor_intents_restore_without_reopening_the_signed_scope` 再署名不可 | Δ 実装確認 |
| 0020/5/資源の開設前判定 | 同一版の新規Job | 独立原資、物理容量、期限 | validate_startup_registry → readiness::evaluate | 選択済み残高と在庫を再読 | 未観測の当選は保証しない | `winner_stock_must_cover_both_sources_and_evidence_before_a_profile_can_start` 片側不足拒否 | Δ 実装確認 |
| 0020/7/配布の同一性 | 新規正式manifest | commit、backend、vector、配布物digest | release-info::combine → manifest::execution_bindings | 旧v1読取り、新規v2 | 対応表なしで作成不可 | `self_test` 対応表と実配布物の差替拒否 | Δ 実装確認 |
| 0020/9/後発反証 | 既受理Claim | 非生成者、元受付、未決事件 | minimal_review::check_parent → credit | 再生前とundo後の親で照合 | 未決中は保留 | `replayed_assignment_signature_and_approval_require_the_same_open_parent` 異なる親は拒否 | Δ 実装確認 |
| 0020/10.1/実行契約 | 全対象実行世代 | 元入力と四Root | registered_audit → replay | 再編後は新しい履歴を取得 | 入力相違で結果を破棄 | `local_replay_reuse_binds_selected_input_contract_and_all_four_trees` 旧再実行不可 | Δ 実装確認 |
| 0020/10.2/省略禁止 | 有償QF1 | 固定frameと全segment | tir/exec::node::qf1 → worker | 再起動後も同じ入力上限 | 短縮不可 | `frame_budget_includes_all_segments_and_never_truncates_the_job` 境界超過拒否 | Δ 実装確認 |
| 0020/10.3/有償経路 | 通常受付 | 元Ticketと計数 | qf1_terminal_carrier::replay → Original | 元登録のまま再送 | 再計算差異で未公開 | `replay_rejects_changed_ticket_or_count_without_publishing_an_original` 改変不可 | Δ 実装確認 |
| 0020/11.3/新規発効 | T13初回のみ | 旧世代専用fenceと既設schedule | t13::check_new_base → assemble | 既受理の他網には適用しない | 将来の旧経路再開も拒否 | `t13_has_no_predecessor_or_retired_issuer` 新規の継承不可 | Δ 実装確認 |
| 0020/11.3/同一受付 | 新規有償Genesis | 元のGenesis契約、wire版、旧発行10種 | lifecycleのheader context → template・block、受理列の抽出 → fold | 旧網の元の読取りとCourtは保全 | 旧発行は拒否、受理列からは除外 | `new_paid_genesis_refuses_licence_writers_but_retains_original_readers` 同じbytesの旧網再読、`paid_genesis_cannot_issue_legacy_licences_even_before_its_first_job` 発効前後も再開しない | 761c09a818 実装確認 |
| 0020/11.4/原債務 | 同一網旧契約 | 受付blockと二つのID | network_history → require_history | 元契約列を保持 | 後付け発効拒否 | `restart_retains_each_prior_cut_and_rejects_retroactive_extensions` 履歴不変 | Δ 実装確認 |
| 0020/11.5/現行Court | P2前段 | 初代・Court・P2の順 | resolve_bytes → install_public_court_activation | 先行設定のsnapshot保存 | Court単独はEXEC不可 | `court_alone_preserves_prior_clock_and_grants_no_market_or_cycle` 先取りなし | Δ 実装確認 |
| 0020/12.1/公開識別 | T13とT12の分離 | 独立base、prefix、header | t13::approved → Release::check_base | 配布pin、履歴先頭 | 旧Genesis拒否 | `independent_header_excludes_every_shipped_predecessor` 全既存版拒否 | Δ 実装確認 |
| 0020/12.3/未承認起動 | T13のみ | Genesis・起動設定・署名元 | t13::shipped → palw_chain_params_v1 | 未設定時は初期UTXOなし | TransactionParamsも拒否 | `unapproved_release_never_uses_default_testnet_funding_or_model_terms` 未承認と承認時を区別 | Δ 実装確認 |
| 0020/12.3/初期資産 | 承認後の新規公開網 | treasury・専用txid・担保・鍵 | startup_genesis::funding → verify_shipped | headerとUTXO・手数料出力を再導出 | 他網鍵と不足拒否 | `rejects_partial_cross_network_duplicate_or_unfunded_allocations` 不完全配賦を拒否 | Δ 実装確認 |
| 0020/12.3/初期登録 | 自律Genesis | class、artifact、TIR、予算 | funded_card_params → catalog.assemble → validate_startup_registry | 初期登録と開示を再照合 | 重複登録を拒否 | `genesis_models_need_unique_nonempty_id_and_artifact` 欠落不可 | Δ 実装確認 |
| 0020/12.3/発効記録 | 有償公開Genesis | G14・kernel・認証の時計と記録 | protocol_for → Protocol::install → verify_ids | 初期と終端IDの再計算 | 他網記録・時期不一致拒否 | `arming_reviews_cannot_cross_genesis_or_replace_a_fence` 網混同不可 | Δ 実装確認 |
| 0020/12.3/後継任期 | 新規公開契約 | 意思、通常と復旧の原窓 | resolve_bytes → check_public_successor | history_fromで再読 | 契約の不足を拒否 | `public_successor_requires_intents_and_both_signed_windows_without_rewriting_legacy` 既契約を上書きしない | Δ 実装確認 |
| 0020/12.3/P2審査 | 新規公開P2 | 原Genesis、f、m、q、上限、評価 | validate_palw_v2_inner → public_review::lookup | 起動と復元で同じ承認表 | 空・異なる定足数で拒否 | `isolated_threshold_cannot_supply_missing_or_foreign_public_review` 隔離値に権限なし | Δ 実装確認 |
| 0020/12.3/全順位 | 公開Minimal | 評価期間、想定故障率、全順位の評価digestと許容誤認証率 | public_review::check → covers | review.idと並行上限を再読 | 許容超過・未評価を拒否 | `risk_limit_is_exact_and_must_cover_the_whole_review_capacity` 整数境界 | Δ 実装確認 |
| 0020/12.4/資産と履歴 | 同一Genesisのみ | 管理DB、既存世代、writer列 | bind_release_history → require_history | 管理履歴から再開 | foreign・孤立世代拒否 | `empty_management_directory_is_retryable_but_an_orphan_generation_is_not` 空と不整合を区別 | Δ 実装確認 |
| 0020/12.5/同期後の通常公開 | Pruned・Archival | 管理世代、同一Genesis、owner | configured_history → record_mainnet_history | stageから現用化時に再照合 | 途中の差替を拒否 | `staged_publication_rechecks_durable_history_and_genesis_under_the_owner_guard` 切替保留 | Δ 実装確認 |
| 0020/12.6/選択点 | 選択枝・同期後 | block、DAA、取込中フラグ | readiness::evaluate → selected_contract | 同高別枝は旧評価破棄 | 取込中は実行不可 | `same_daa_reorg_and_interrupted_import_do_not_reuse_a_selection` 再選択 | Δ 実装確認 |
| 0020/初回公開/初回Falcon | T13・Mainnet初回 | 別網別の審査済み初回launch | pq_fence::mainnet::install → checked → reader_launch | check_restored_stateで元版を照合 | T12移行原票を拒否 | `first_launch_binds_boundaries_and_forbids_migration` 無権限移行なし | Δ 実装確認 |
| 0020/最小GC2/段階発効 | 公開P2後 | 元profileと採用親 | install_public_minimal_activation → validate_against_params | 前段記録を保持 | 別の原profileを拒否 | `public_wire_predecessor_and_boundary_are_immutable` 前段固定 | Δ 実装確認 |
| 0020/共有容量/役務窓 | 最小GC2 | 起動供給と全交代・両席 | validate_native_activation → review_fits | 初期窓と期限を維持 | 時間不足なら受付不可 | `native_activation_accounts_for_both_roles_and_every_replacement_before_supply` 予備分を含む | Δ 実装確認 |
| 0020/自律運転/全席停止 | 承認済み市場のみ | 既存決議・認可・資産 | common_model_authorized → install_genesis_market | 市場・登録・原YES照合 | 新規採択と継続を分離 | `autonomous_genesis_market_without_committee_survives_reorg_and_snapshot` 原市場維持 | Δ 実装確認 |
| 0020/障害回復/未決 | 既受理の役務 | 同一Claim、元期限、選択親 | check_parent → verify_replay | 同じ親から再検査 | 未決の別Jobを阻害しない | `pending_material_or_refutation_holds_only_its_original_review_until_undo` 保留解除を再判定 | Δ 実装確認 |
| 0020/EXEC/保護枠 | 通常64枠 | 1秒1枠、mask、原期限 | schedule_terms_valid → calendar_can_progress | cursorから再評価 | 全枠EXEC不可 | `every_rotation_keeps_one_control_turn_out_of_sixty_four_exec_positions` 各位相で63以下 | Δ 実装確認 |
| 0020/市場/既存発行 | MDC-24発効時 | 網・親・root・digest | approved_opening → begin → mdc24_new_issuance | for_routeで網別残額を再構成 | 異網と重複pin拒否 | `mdc_history_lookup_reopens_only_the_selected_network_and_rejects_duplicate_pins` 別履歴不使用 | Δ 実装確認 |
| 0020/初回有償/独立進行 | 初代・後続 | 別Job、資本、予約 | Worker::poll → turns::sources | 未決の前任義務は保持 | 後継者待ちで停止させない | `waiting_for_successor_peers_cannot_prevent_job_intake` 受付継続 | Δ 実装確認 |
| 0020/差分検査/保存点 | 同じ網の段階別復旧 | 版・段階・履歴・世代 | require_history → enrollment_params | 同一段階の原履歴で再開 | 母版差異で中止 | `enrollment_and_restart_reopen_the_same_pruned_and_archival_import` 両方式で復帰 | Δ 実装確認 |

## RFC-0020 §11.2　新規生成の除外と継続読取り

元版 `4bcb37eecc96efa4e06bca711c460fbc85ebe7bb` の [01〜11](t13-audit/01-11.json)、[12〜22](t13-audit/12-22.json)、[23〜33](t13-audit/23-33.json) の処分と呼出元・生成元・公開面・保存・依存・原本をIDで参照。参照先は各source_pathsの現存数。元版のSTATIC_ONLYとunresolvedは保全した。各行はT13の新規受付に対する判定で、過去の残高ゼロや全機能の物理削除を意味しない。旧wire・未決の予約や精算を捨てず、KEEPとMOVE_SHAREDは現行の用途を残す。旧版のテストは元の挙動の識別に限る。

| 要件ID・根拠節・版 | 採択状態・網・受付 | 入力・権限・時計・上限 | 通常入口と消費先 | 保存・undo・再開 | 観測・拒否理由 | 回帰名と期待 | 実装commit・判定 |
|---|---|---|---|---|---|---|---|
| 0020/11.2/01 MAD2不在 | REMOVE/HISTORY/KEEP | 元版と受理点、参照先8/8件 | common_admission::model_authorized_at_cut | 元登録とYES | 正規の採択が必要 | `qf1_new_input_requires_the_selected_yes_and_compatible_kernel_at_the_same_daa` 正規の採択が必要 、原索引 `a_legacy_active_class_requires_explicit_admission_for_new_work_at_the_cut` | 基＋Δ 実装確認 |
| 0020/11.2/02 DNS独立票とveto | REMOVE/MOVE_SHARED/HISTORY/KEEP | 元版と受理点、参照先7/7件 | check_new_baseのdns_bft_gate、dns_voting_retired_at | DNS発見、旧anchor記録 | 新規設定を拒否 | `t13_has_no_predecessor_or_retired_issuer` 新規設定を拒否 、原索引 `rfc12_every_dns_authority_read_is_inventoried_and_gated_by_the_retirement` | 基＋Δ 実装確認 |
| 0020/11.2/03 ownerだけのRetired | REMOVE/HISTORY/KEEP | 元版と受理点、参照先9/9件 | common_admissionの停止権限とBMR1 | 元責任・旧決議 | 正規の採択が必要 | `qf1_new_input_requires_the_selected_yes_and_compatible_kernel_at_the_same_daa` 正規の採択が必要 、原索引 `immutable_lines_keep_history_without_owner_retirement_or_version_writers` | 基＋Δ 実装確認 |
| 0020/11.2/04 compact V4 | REMOVE/MOVE_SHARED/KEEP | 元版と受理点、参照先8/8件 | check_new_baseのpalw_claim_compact_v4 | 受理済みpayload readerだけ | 新規設定を拒否 | `t13_has_no_predecessor_or_retired_issuer` 新規設定を拒否 、原索引 `compact_v4_is_retired_on_every_preset_and_refused_when_configured` | 基＋Δ 実装確認 |
| 0020/11.2/05 旧多数receipt | REMOVE/HISTORY/KEEP | 元版と受理点、参照先11/11件 | PanelReplayCutと正規席 | 当時のreceipt、役務費 | 元役務を検査 | `two_full_signed_replays_bind_exact_original_roles_result_and_node_ccu` 元役務を検査 、原索引 `palw_v2_a_signed_quorum_licenses_a_claim` | 基＋Δ 実装確認 |
| 0020/11.2/06 S1部分coverage | REMOVE/HISTORY/KEEP | 元版と受理点、参照先10/10件 | 完全再実行とselected panel | 旧要求の応答 | 元役務を検査 | `two_full_signed_replays_bind_exact_original_roles_result_and_node_ccu` 元役務を検査 、原索引 `t70_past_the_fence_sampled_counts_in_no_quorum_and_no_coverage` | 基＋Δ 実装確認 |
| 0020/11.2/07 S2楽観licence・S3設定 | REMOVE/HISTORY/KEEP | 元版と受理点、参照先12/12件 | check_new_baseのverification_s2・s3 | 旧receipt | 新規設定を拒否 | `t13_has_no_predecessor_or_retired_issuer` 新規設定を拒否 、原索引 `adr0133_s2_an_optimistic_licence_folds_past_the_fence_and_is_refused_below_it` | 基＋Δ 実装確認 |
| 0020/11.2/08 shard多数決 | REMOVE/MOVE_SHARED/HISTORY/KEEP | 元版と受理点、参照先9/9件 | palw_shard_licensing、shard_declare | 分割計算・資料開示の共通部 | 新規設定を拒否 | `t13_has_no_predecessor_or_retired_issuer` 新規設定を拒否 、原索引 `a_sharded_claim_licenses_on_its_last_part_and_its_progress_lives_only_in_between` | 基＋Δ 実装確認 |
| 0020/11.2/09 Vertex集計 | REMOVE/HISTORY/KEEP | 元版と受理点、参照先10/10件 | palw_verification_vertex_v1、vertex_full_refs | 旧集計の読取り | 新規設定を拒否 | `t13_has_no_predecessor_or_retired_issuer` 新規設定を拒否 、原索引 `the_licence_is_the_tally` | 基＋Δ 実装確認 |
| 0020/11.2/10 Panel=0 | REMOVE/KEEP/HISTORY | 元版と受理点、参照先7/7件 | palw_panel_free_v1 | 既存責任と原期限 | 新規設定を拒否 | `t13_has_no_predecessor_or_retired_issuer` 新規設定を拒否 、原索引 `rfc0015_every_preset_is_dormant_and_every_real_activation_is_refused` | 基＋Δ 実装確認 |
| 0020/11.2/11 旧独立Gate C | REMOVE/HISTORY/KEEP | 元版と受理点、参照先11/11件 | palw_rfc0018_v1と元受付DAA | 旧Claimと新版の独立役務は別 | 元役務を検査 | `two_full_signed_replays_bind_exact_original_roles_result_and_node_ccu` 元役務を検査 、原索引 `public_g14_cannot_fall_back_to_a_carried_gate_c_commit` | 基＋Δ 実装確認 |
| 0020/11.2/12 Final後の追加Ticket | REMOVE/HISTORY/KEEP | 元版と受理点、参照先6/6件 | qf1_terminal_carrierとticket_wins | 既発行元Ticket | 唯一の実行 | `replay_rejects_changed_ticket_or_count_without_publishing_an_original` 唯一の実行 、原索引 `item_5_ticket_against_the_receipt_target` | 基＋Δ 実装確認 |
| 0020/11.2/13 audit mesh | REMOVE/HISTORY/KEEP | 元版と受理点、参照先11/11件 | palw_audit_mesh_v1 | 当時の債務 | 新規設定を拒否 | `t13_has_no_predecessor_or_retired_issuer` 新規設定を拒否 、原索引 `mesh_moves_are_refused_by_name_below_their_fence` | 基＋Δ 実装確認 |
| 0020/11.2/14 Capped onboarding | REMOVE/HISTORY/KEEP | 元版と受理点、参照先10/10件 | palw_capped_onboarding_v1 | 旧登録行 | 新規設定を拒否 | `t13_has_no_predecessor_or_retired_issuer` 新規設定を拒否 、原索引 `a_certified_prefetching_class_steps_to_capped_and_otherwise_stays` | 基＋Δ 実装確認 |
| 0020/11.2/15 interactive paid V3 | REMOVE/MOVE_SHARED/HISTORY/KEEP | 元版と受理点、参照先12/12件 | Original受付版とQF1固定frame | 旧役務・旧精算 | 唯一の実行 | `replay_rejects_changed_ticket_or_count_without_publishing_an_original` 唯一の実行 、原索引 `native_lock_and_complete_receipts_are_visible_and_stale_receipts_refused` | 基＋Δ 実装確認 |
| 0020/11.2/16 trap専用bounty | REMOVE/HISTORY/KEEP | 元版と受理点、参照先11/11件 | palw_paid_claim_trap_v1 | 旧預託・返金 | 新規設定を拒否 | `t13_has_no_predecessor_or_retired_issuer` 新規設定を拒否 、原索引 `past_both_fences_a_release_settles_once_and_never_twice` | 基＋Δ 実装確認 |
| 0020/11.2/17 SWC1/CAD1追加抽選 | REMOVE/MOVE_SHARED/KEEP | 元版と受理点、参照先7/7件 | Ticketとwork_keyの同一性 | 負荷計測・共通容量計算 | 唯一の実行 | `replay_rejects_changed_ticket_or_count_without_publishing_an_original` 唯一の実行 、原索引 `swc1_an1_stage_bridge_no_extra_r_ticket_and_work_vs_base_work_ledgers_an1_w01_to_w09` | 基＋Δ 実装確認 |
| 0020/11.2/18 代替beacon | REMOVE/HISTORY/KEEP | 元版と受理点、参照先7/7件 | palw_beacon_source_opt_in_v1と元TB1資格 | 元の乱数履歴 | 新規設定を拒否 | `t13_has_no_predecessor_or_retired_issuer` 新規設定を拒否 、原索引 `source_fee_has_its_own_dormant_fence_and_tuple_fingerprints` | 基＋Δ 実装確認 |
| 0020/11.2/19 MAS1全PASS | REMOVE/MOVE_SHARED/HISTORY/KEEP | 元版と受理点、参照先6/6件 | canonical_registration_matchesとBFT YES | 登録済み実行世代 | 正規の採択が必要 | `qf1_new_input_requires_the_selected_yes_and_compatible_kernel_at_the_same_daa` 正規の採択が必要 、原索引 `ballot_intent_does_not_admit_mining` | 基＋Δ 実装確認 |
| 0020/11.2/20 試験資格と更新 | REMOVE/MOVE_SHARED/HISTORY/KEEP | 元版と受理点、参照先11/11件 | palw_model_eligibility_v1 | 当時の資格reader | 新規設定を拒否 | `t13_has_no_predecessor_or_retired_issuer` 新規設定を拒否 、原索引 `below_the_fence_every_lane_keeps_the_old_rule_and_exam_objects_are_refused` | 基＋Δ 実装確認 |
| 0020/11.2/21 epoch多数票補助金 | REMOVE/HISTORY/KEEP | 元版と受理点、参照先8/8件 | palw_model_verification_gate_v1 | 原報酬台帳 | 新規設定を拒否 | `t13_has_no_predecessor_or_retired_issuer` 新規設定を拒否 、原索引 `the_three_fences_are_dormant_everywhere_refused_when_armed_and_hashed_some_only` | 基＋Δ 実装確認 |
| 0020/11.2/22 旧0.3と昇格 | REMOVE/HISTORY/KEEP | 元版と受理点、参照先9/9件 | palw_model_tier_v1、現行係数1.0 | 当時の契約だけ | 新規設定を拒否 | `t13_has_no_predecessor_or_retired_issuer` 新規設定を拒否 、原索引 `the_fence_is_dormant_some_only_and_refused_when_armed` | 基＋Δ 実装確認 |
| 0020/11.2/23 MOE2直接新規 | REMOVE/MOVE_SHARED/HISTORY/KEEP | 元版と受理点、参照先8/8件 | MOE3開設、原Award照合 | 旧支払と共用EXEC close | 旧版を昇格しない | `gc2_maturity_does_not_promote_legacy_v5_at_current_gc2_profile` 旧版を昇格しない 、原索引 `testnet12_existing_qwen_and_base_migration_journal` | 基＋Δ 実装確認 |
| 0020/11.2/24 model line差替 | REMOVE/HISTORY/KEEP | 元版と受理点、参照先10/10件 | approved registrationとartifact | 元の開示と世代 | 正規の採択が必要 | `qf1_new_input_requires_the_selected_yes_and_compatible_kernel_at_the_same_daa` 正規の採択が必要 、原索引 `immutable_models_freeze_legacy_versions_and_preserve_history_and_undo` | 基＋Δ 実装確認 |
| 0020/11.2/25 画像・動画採掘 | REMOVE/KEEP/HISTORY | 元版と受理点、参照先9/9件 | 対象TIRと採用エンジンのみ | 市場画像メタデータは別 | 正規の採択が必要 | `qf1_new_input_requires_the_selected_yes_and_compatible_kernel_at_the_same_daa` 正規の採択が必要 、原索引 `removed_image_endpoint_has_no_worker_or_ledger_effect` | 基＋Δ 実装確認 |
| 0020/11.2/26 モデル改善 | REMOVE/MOVE_SHARED/HISTORY/KEEP | 元版と受理点、参照先9/9件 | palw_improvement_v1とimprove_evaluate | 旧資料、共通数値計算 | 新規設定を拒否 | `t13_has_no_predecessor_or_retired_issuer` 新規設定を拒否 、原索引 `a_scheduled_fence_moves_the_ruleset_and_the_schedule_and_never_the_identity` | 基＋Δ 実装確認 |
| 0020/11.2/27 旧private停止例外 | REMOVE/HISTORY/KEEP | 元版と受理点、参照先7/7件 | common_admission::selected_safety_head | 旧契約marker、原債務 | 正規の採択が必要 | `qf1_new_input_requires_the_selected_yes_and_compatible_kernel_at_the_same_daa` 正規の採択が必要 、原索引 `model_pause_v1_derives_distinct_authorization_and_blocks_stale_replay` | 基＋Δ 実装確認 |
| 0020/11.2/28 対話二分探索 | REMOVE/HISTORY/KEEP | 元版と受理点、参照先8/8件 | 正規の局所反証と元窓 | 既係争と数値分割共通部 | 元役務を検査 | `two_full_signed_replays_bind_exact_original_roles_result_and_node_ccu` 元役務を検査 、原索引 `under_the_held_fence_the_panel_opens_no_bisection_and_accuses_with_the_carriage` | 基＋Δ 実装確認 |
| 0020/11.2/29 EC認可 | REMOVE/HISTORY/KEEP | 元版と受理点、参照先6/6件 | pq_fence::mainnet::checked、reader_launch | 旧記録から新権限を作らない | 旧権限を拒否 | `first_launch_binds_boundaries_and_forbids_migration` 旧権限を拒否 、原索引 `protected_calls_use_runtime_hash_and_pq_asset_rules` | 41125a0d82 実装確認 |
| 0020/11.2/30 Node全量TRACE | REMOVE/KEEP/HISTORY | 元版と受理点、参照先7/7件 | verify_retained_canonical_job_workの有界facts | 役務再実行用資料と未決証拠 | 唯一の実行 | `replay_rejects_changed_ticket_or_count_without_publishing_an_original` 唯一の実行 、原索引 `certified_trace_uses_first_threshold_block_across_repost_snapshot_and_reorg` | 基＋Δ 実装確認 |
| 0020/11.2/31 旧設計本文 | REMOVE/KEEP/HISTORY | 元版と受理点、参照先10/10件 | docs/rfc、docs/adr、removal-manifest.json | 過去の実測証跡は保全 | 正本20組を静的照合 | `test_inline` と正本・履歴の目録照合 | 基＋Δ 実装確認 |
| 0020/11.2/32 旧専用設定・UI・fixture | REMOVE/KEEP/MOVE_SHARED/HISTORY | 元版と受理点、参照先12/12件 | Args::check_release_inputs → check_panel_producers、CLI・remote::bundle | 既存履歴用・隔離専用入口 | 新規設定を拒否 | `retired_producer_inputs_are_rejected_before_setters_or_worker_readiness` 設定・鍵読込前拒否、`test_public_graph_rejects_private_node_cli_and_worker_features` 隔離用feature拒否 | 41125a0d82 実装確認 |
| 0020/11.2/33 V1 overlay | REMOVE/HISTORY/KEEP | 元版と受理点、参照先8/8件 | palw_creditとpalw_compute_overlay_retired_at | 旧発行履歴とUTXO | 新規設定を拒否 | `t13_has_no_predecessor_or_retired_issuer` 新規設定を拒否 、原索引 `a_palw_fence_is_validated_before_a_node_runs_it` | 基＋Δ 実装確認 |

## 全20 RFCの契約境界

以下のIDは主表への索引。別担当の実装は[ROLE](t13-contract-closure-role.md)、[認証量](t13-contract-closure-quantity.md)、[市場・Slash](t13-contract-closure-market.md)、[Falcon](t13-contract-closure-falcon.md)と[引継ぎ](t13-contract-closure-handoff.md)で元ID・両コミットと照合する。未統合の担当差分は仮マージ時の判定。

| 要件ID・根拠節・版 | 採択状態・網・受付 | 入力・権限・時計・上限 | 通常入口と消費先 | 保存・undo・再開 | 観測・拒否理由 | 回帰名と期待 | 実装commit・判定 |
|---|---|---|---|---|---|---|---|
| 境界/0001/網・初回PQ | Genesis別、T12専用移行は別 | 初回EVM cut・launch・owner | checked → reader_launch → fresh_falcon_profile | check_restored_stateで旧権限と境界を照合 | 別網の移行receipt拒否 | `first_launch_binds_boundaries_and_forbids_migration` 初回のみ | ②4b31ddd968＋Δ 実装確認 |
| 境界/0002/実行 | Job受付時 | TIR、artifact、実行世代 | registered_audit → QF1 replay | 選択済み原登録と入力を再読 | 実行版不一致 | `local_replay_reuse_binds_selected_input_contract_and_all_four_trees` 全木一致のみ | 基＋Δ 実装確認 |
| 境界/0003/生成 | Jobごとの固定 | tokenizer、元入力、Stop | StaticJobV1 → exec_input | 再試行も同じdecoder | 途中切詰め拒否 | `frame_budget_includes_all_segments_and_never_truncates_the_job` 原長維持 | 基＋Δ 実装確認 |
| 境界/0004/Ticket | 登録後にEXEC公開 | WorkKey・元乱数・一試行 | qf1_terminal_carrier → Original | 選択親と原Ticketを戻す | 別Ticket不可 | `replay_rejects_changed_ticket_or_count_without_publishing_an_original` 原試行一つ | 基＋Δ 実装確認 |
| 境界/0005/QF1 | 評価専用と有償を区別 | モデル資格、評価権限、REVIEW_HOLD | evaluation_preflight → paid admission | 評価receiptを再分類しない | 評価だけでは受賞不可 | `local_replay_does_not_acquire_public_winner_terms` 資金循環なし | 基＋Δ 実装確認 |
| 境界/0006/TB1 | 初代・後継・復旧 | 世代、選択辺、原署名、排他終端 | check_public_successor → selected_intent → epoch_start | 開始消費と任期を再読 | 別世代・期限後の通常開始拒否 | `public_successor_requires_intents_and_both_signed_windows_without_rewriting_legacy` 原窓厳守 | 41125a0d82 実装確認（適用版。①の全席と将来枠は別） |
| 境界/0007/認可 | Genesisか正規BFT採用後 | 登録ID、YES、技術互換 | canonical_registration_matches → common_model_authorized | check_autonomous_model_historyで再照合 | 原決議不一致拒否 | `autonomous_restore_binds_live_registration_to_selected_yes_and_conflict` 競合時保留 | 基＋Δ 実装確認 |
| 境界/0008/G14 | 元Claim契約 | 標準1席、最小版の独立役務 | panel_policy → validate_allocation → verified_minimal_approval | 同一claimの原席・交代順を復元 | 同一支配拒否 | `independent_gate_c_order_excludes_the_selected_g14_control_group` 別役務 | 基＋Δ 実装確認 |
| 境界/0009/Court | 公開反証・元期限 | 係争、資料、局所証拠 | check_parent → minimal_review::fault | undo後は元事件を再取得 | 認証と失権を分ける | `pending_material_or_refutation_holds_only_its_original_review_until_undo` 未決保留 | 基＋Δ 実装確認 |
| 境界/0010/資料 | 供給窓と必要保管期間 | 支払元・申請枠・四木 | record_probe → authenticated_supply_from_route | 元選択枝の資料と供給時計を再読 | 期限不足で開始不可 | `native_activation_accounts_for_both_roles_and_every_replacement_before_supply` 供給時間確保 | 基＋Δ 実装確認 |
| 境界/0011/credit | 旧Gate C、標準、P2、最小を分離 | 元受付、肯定承認、後発失権 | check_saved_approval → minimal_confirmed_credit | 原票・署名と確定位置を再読 | Finalだけでは加算不可 | `an_advertised_dual_receipt_without_native_sources_never_restores_as_approval` 不足拒否 | 基＋Δ 実装確認 |
| 境界/0012/回収 | 新規40/60、旧契約は旧率 | 元offenceと実収額、複数立証者合計 | bind_court_split → reporter settlement | 元債務と未払trancheを再開 | 二重回収不可 | `token_source_helper_is_identical_to_native_court_split_at_boundaries` 適用版一致 | 基＋Δ 実装確認 |
| 境界/0013/CCU | 最小版の§10のみ | 元target、予算、meter | verify_retained_canonical_job_work → minimal_review_nominal_reward | facts、lease、原snapshot | 不一致時は発行なし | `native_reward_is_checked_floor_without_difficulty_double_multiplier` 元式一回 | 基＋Δ 実装確認 |
| 境界/0014/EXEC | 権限は採用時のschedule | RateClock、親、credit、control | realtime_exec_active_at → permits_exec_candidate | 元slotと消費済み許可を再照合 | Heartbeat単独でWorkなし | `ordinary_exec_requires_both_the_physical_clock_and_a_later_control_slot` 占有禁止 | 基＋Δ 実装確認 |
| 境界/0015/受賞・決済 | 原Claimの受賞契約 | 自然当選、認証、後続Workと深さ | public_source_active → moe3_award → maturity_receipt | 元Ticket、確認点、UTXOを再読 | 新規約への遡及不可 | `gc2_maturity_does_not_promote_legacy_v5_at_current_gc2_profile` 元版維持 | 41125a0d82 実装確認（適用版。①の全期間資金は別） |
| 境界/0016/市場 | 採用後開設、上場40回後、MDC別発効 | 市場別時計、原注文、POSITION | venue::opened → advance → continuous、history::begin | 価格・予約・RUN・支払を逆順復元 | 予定だけで約定しない | `native_last_round_partial_fifo_restart_and_boundary_reorg` 境界で巻戻し | 基＋Δ 実装確認 |
| 境界/0017/停止 | 一時停止・再開・恒久廃止 | モデル別停止ID、元owner、保護bond | selected_safety_head → common_model_mining_authorized | 停止連番・原資・既得権を再読 | 飛番・誤った解除拒否 | `malformed_safety_head_never_restarts_the_stop_sequence_or_enables_mining` 採掘停止を維持 | 基＋Δ 実装確認 |
| 境界/0018/復元 | 同一網のPruned・Archival | Genesis、DB世代、履歴とcommitment | require_history → record_mainnet_history | 再開時と公開直前を照合 | 他世代と競合時は公開中止 | `staged_publication_rechecks_durable_history_and_genesis_under_the_owner_guard` 旧応答不可 | 基＋Δ 実装確認 |
| 境界/0019/読取 | 選択tip毎 | RPCの現用世代、親、候補DAA | natural_target::quote_view → checked_quote | 旧見積りに権限なし、再取得 | 他親の表示拒否 | `target_response_cannot_change_the_pinned_parent_or_claim_availability` 選択点固定 | 基＋Δ 実装確認 |
| 境界/0020/配布 | 3網の同一受付契約 | Genesis、設定、activation履歴 | shipped_network → configured → evaluate | 同高別枝でもcontract_atを再実行 | 他網、取込中を保留 | `same_daa_reorg_and_interrupted_import_do_not_reuse_a_selection` 旧選択破棄 | 基＋Δ 実装確認 |
