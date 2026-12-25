# T13 旧経路の棚卸し 23〜33

[原則](../PRINCIPLES.md) と [RFC-0020 §11](../rfc/0020-devnet-release-and-migration.md) に従う。全行の調査基点は `db64432280f06543350341d8f38fa55a8fe27b63`、判定は **STATIC_ONLY**。ファイルと記号は基点での証拠。処分はT13新規契約への目標で、削除後の実測は別に記録する。T12の既存台帳、隔離履歴と新しいgenesisを区別する。初回Finalは[標準G14の既存記録](t12-first-final-20261226.md)であり、ここに挙げる回帰の実行結果には数えない。

以下のパスはリポジトリ相対。C は `consensus/core/src`、V は `consensus/src/pipeline/virtual_processor`、K は `kaspad/src`、G は `misaka/palw/gateway`。各行に示す番号は同番号の現行RFCと関連ADRを指す。HISTORYの削除には、元の契約版・境界別に未決義務の解消、rollback・履歴再生・IBDでの参照終了、後継schemaの照合がすべて必要。現時点で対象台帳ごとの未決義務root、候補digest、全入口の測定値は未取得。新規発効点を設定していない。

## 23　MOE2とwhole残高

- **REMOVE** は新しい旧単位の注文と直接払の生成。**HISTORY** は既存残高、予約、受取権と旧注文の終了。0016 §10に従い、`C/palw_state_v2.rs` の `apply_palw_transition_v7_inner` が `palw_state_v2/moe3_migration.rs` の `advance` を呼ぶ。`converted` と `claim_legacy_position` の単位換算、引当、移行進捗を保存する。
- **MOVE_SHARED** の候補は `C/palw_model_market_v1/moe2/award_reference.rs` の `Moe2AwardReference`。現行の `K/palw_tb1_holder/ready_fees.rs` が `decode`、`misaka/palw/remote/src/tb1_exposure/exec_input/fow1_certification.rs` が `from_transactions` を使う。**KEEP** は `C/palw_state_v2/private_moe2_settlement.rs` の `fold_exec_close_v1`、`fold_exec_award_v1` と同名ディレクトリの `gc2.rs` の `check_gc2_settlement_record`。名前による一括削除は不可。[以前のドリル整理](../devnet/palw-testnet-legacy-routes.md)で外した旧市場seed、[先行点検](audit-legacy-1221.md)の試験専用入口と通常決済を区別する。
- DEL-06/08。移動前後の符号化と親予約、総供給、既払・未払、消費先を比較する。`converted_supply_and_partial_pledge_preserve_each_independent_leg`、`testnet12_existing_qwen_and_base_migration_journal`、`gc2_private_attempt_ignores_legacy_label_and_requires_canonical_consumption_on_restore`。旧注文の全writer、実残高の移行とrollbackは未照合。

## 24　同一lineの差替えと巻戻し

- **REMOVE** は `misaka/apps/cli/src/main.rs` の `VersionPublish/VersionPromote/VersionWithdraw` から `palw_line.rs` の `version_publish/version_move` を通る署名・搬送と `web/misaka-options/app.js` の対応コマンド案内。`require_mutable_model` があっても旧発行器は存在する。**KEEP** は `line_log`、0007の独立登録と決定record、元Claimのrootと版。
- `V/processor/palw_accept.rs` の `prepare_node_candidate_v2` と `C/palw_state_v2.rs` の `object_preconditions_v1` は `C/palw_lifecycle_objects_v2.rs` の `palw_model_definition_update_v1` で旧更新を分類。**HISTORY** は不変化前の `C/palw_state_v2/objects.rs` の `apply_object_batch_03_v1` → `apply_model_version_published` と `C/palw_improve_fold_v1.rs` の `apply_lineage_rollback_v1`。元tag、`C/palw_model_lines_v1.rs` の署名入力を維持する。
- DEL-01/08/10。`immutable_models_freeze_legacy_versions_and_preserve_history_and_undo`、`immutable_models_pin_shard_plans_to_the_registration_block_not_its_daa_score`。2026-12-26の統合中の差分で上記CLIの3コマンドと案内の除去を確認。別インスタンスの正規採用と既存定義の改変拒否を全搬送入口で確認する。SDKの別入口は未確認。

## 25　延期中の画像・動画採掘

- **REMOVE** の独立候補は `G/src/imagegen.rs` の `parse/plan/run/response_body`、`G/src/main.rs` の private `mod imagegen` と `serve_connection` の `POST /v1/images/generations` 専用501応答・案内。基点のHTTP分岐は生成器を呼ばず、同モジュール内試験が実行。`G/Cargo.toml` の開発依存 `misaka-palw-sdk`、`misaka-palw-tir-lower`、`misaka-palw-tir-artifact` は当該crate内でこのモジュール専用。ロックファイルも照合する。
- **KEEP** は `G/src/binding.rs`、`tensor.rs` の入力結合と共用 `misaka-palw-gen`。0002/0003の共用実行・旧形式を壊さない。**HISTORY** の要否は `C/palw_state_v2.rs` の `object_preconditions_v1` が参照する `gen_active_at` の有効区間と実台帳で確認。`misaka/palw/base0/src/lib.rs` の `gen_worker`、動画、報酬経路の全依存は未確認。
- DEL-01/10。`G/src/e2e.rs` の `the_image_generation_route_answers_501_by_name_not_404` は旧応答を固定する。削除後は通常の未定義パスと同じ拒否、worker実行ゼロを検査。`link_1_the_users_text_and_every_turn_around_it_reach_the_prompt_hash` でテキスト入力を保護する。

## 26　延期中のモデル改善

- **REMOVE** は `K/args.rs` の `--palw-improve-evaluate`、`--palw-improve-capture-dir`、`--palw-drill-tamper-eval` と `K/daemon.rs` の組立、`K/palw_panel.rs` の `worker` → `palw_panel/improve.rs` の `improve_tick_v1`、`improve_build_claim_tx_v1`。専用の資金生成と昇格は `C/palw_improve_fold_v1.rs` の `apply_improvement_pool_funded_v1` 等まで照合する。
- **MOVE_SHARED** は `--palw-root-drop-dir` の既定値が依存する `--palw-improve-artifact-dir` の資材配置。**KEEP** は0002/0009の通常推論・Court共用部品。**HISTORY** は実発効した改善契約の精算・裁定と識別子。旧profileの `palw_improvement_v1` と実際の未決epoch、評価債務が未照合。
- DEL-03/08/10。`consensus/core/tests/palw_improvement_v1_fence.rs` の `a_scheduled_fence_moves_the_ruleset_and_the_schedule_and_never_the_identity` を維持。`the_panel_loop_hooks_the_improvement_loop_in_its_four_places` は旧workerの存在を検査するため、入口削除と同時に現行workerの回帰範囲を再確認する。

## 27　旧private burn-pause

- **HISTORY** は `C/palw_g14_gates_v1.rs` の `private_mad2_burn_policy` が選ぶ厳密な `MAD2_BURN_MARKER`、`C/palw_model_pause_v1.rs` の `registered_model_v1` によるgenesis・catalog免除と登録者限定解除。**REMOVE** はこの旧条件で新規契約を作る設定と生成器。バージョン数値だけで旧契約を判定しない。
- **KEEP** は0017 §10の全モデル共通制御。`V/processor.rs` → `V/utxo_validation.rs` の `calculate_utxo_state_with_funded_candidates_v1` → `C/palw_model_pause_v1/carrier.rs` の `preflight` → `plan_model_pause_v1`。共通経路の `resume_assignment`、支払者、前回操作、期限、`verify_burn_resume` を保つ。`MBPAUS01`、`MISAKA/private/model-burn-resume/v1` と `C/palw_state_v2/qf1_terminal_court.rs` の `fold_model_burns` は一括削除しない。
- DEL-01/03/08。`model_pause_v1_derives_distinct_authorization_and_blocks_stale_replay`、`model_pause_v1_checks_exact_scope_and_exempts_catalog_designations` は旧条件の回帰。共通制御下のgenesis・追加モデル双方の実停止・正規解除、未決receiptとreorgは未確認。

## 28　CourtOpenedからの対話

- **REMOVE** は `K/palw_panel.rs` の `worker` が `!palw_held_context_active_at(current_daa)` で組み立てる新規 `CourtOpened`、専用の往復・待機処理。**HISTORY** は既存事件の `court_session_id_v2`、`PALW_COURT_V2_MLDSA87_OPEN_CONTEXT`、元の応答期限・裁定・担保。
- `V/processor/palw_validate/court.rs` の `palw_validate_court_object_v1` と `C/palw_state_v2/objects.rs` の `apply_object_batch_06_v1` を区別する。後者の冒頭拒否は `held_context_ladder.is_some()` の場合。**KEEP** は0009/0010の直接反証、数値分割checker、公開資料の分割搬送。旧timeoutを削る前に既存全sessionの完結と履歴経路を要確認。
- DEL-02/03/08。`under_the_held_fence_the_panel_opens_no_bisection_and_accuses_with_the_carriage` は生成箇所が1つあることも要求するソース検査。`a_court_session_cannot_outlive_its_claim_and_stop_the_chain` と分け、対話なしでの実反証・回収を確認する。両境界をまたぐ実事件は未確認。

## 29　EVMの旧認可

- **REMOVE** は `misaka/evm/contracts/pq-account/src/MisakaPqSmartAccount.sol` の `executeSession/executeSessionWithProof` → `_recoverSessionKey` と `isValidSignature` → `_validateSessionEnvelope` のEC認可。基点には `_recoverRSV` の `ecrecover` と旧grantが残る。新規配布と既存コード・storageを分離し、旧selectorを再利用しない。
- **KEEP** は0001 §10–11、0015の正規PQ登録、資産保護と審査済みコード制限。`misaka/evm/core/src/executor.rs`、`trace.rs`、`sim.rs` → `pq_assets.rs` の `register/register_for_mode`、`reviewed_contracts` と `eligible`。呼出先と実行コード、委任、CREATEを扱う。**HISTORY** は旧block再生・未移行残高と未決権利。契約ソースの存在から実配備・有効化は判断できない。
- DEL-09、PQ-10/11/16。`protected_calls_use_runtime_hash_and_pq_asset_rules` と旧Solidity `test_session_happy_path` は別の契約。後者は旧EC成功例。PQ専用境界後の旧session、permit、ERC-1271、relay、bridge、proxy拒否、正規支出と残高保存は未実証。

## 30　TRACEと共有保存

- **REMOVE** は通常Nodeの重複再実行・重複計上が実測で特定できた部分。現段階で追加の全量実行や二重課金を立証していない。**KEEP** は0008/0011/0018のPanel完全再実行、GC2認可、元の保持期限とCourt保護。
- `consensus/src/consensus/mod.rs` の `palw_court_state_v1` が選択状態と確定状態に対し `C/palw_state_v2/gc2_certification.rs` の `gc2_trace_retention`、`qf1_terminal_court.rs` の `gc2_trace_cache_release` を照会する。`consensus/src/model/stores/palw_prefix_history_v1.rs` の `shared_claim_cache_gc_candidates_v1` と `acknowledge_shared_claim_cache_gc_v1` はClaim別lease。これだけで共有モデルの物理refcountは証明できない。
- DEL-07/08。`certified_trace_uses_first_threshold_block_across_repost_snapshot_and_reorg`、`seed_cas_deduplicates_and_full_cache_does_not_drop_paid_reorg_material`。同一資材を使う2 Claimの片側終端時と全義務終了後に、実byte・参照数・再起動後の取得可否を照合するまでは資料を削除しない。

## 31　文書と証跡

- **REMOVE** は旧本文の重複と現行入口の誤案内。**KEEP** は[現行RFC](../rfc/README.md)、[現行ADR](../adr/README.md)、両 `MAPPING.md`。**HISTORY** は過去の実測・失敗記録。基点の `git ls-files 'docs/rfc/[0-9][0-9][0-9][0-9]-*.md' 'docs/adr/[0-9][0-9][0-9][0-9]-*.md'` は各20本。旧記録中の当時の結果は改変しない。
- DEL-11。`docs/maintenance/generate_indexes.py` のトップレベル処理が番号順索引を生成。`check_design_docs.py` の `main` が重複・対応、`check_docs.py` の `main` が `doclib.scan` と `known-link-issues.json` で新規欠落を検査。`test_doc_tools.py` の `DocTests.test_inline` 等を参照。各20本という件数だけでは旧手順の残存と全リンクの確認は完了しない。

## 32　専用設定とfixture

- **REMOVE** は25の専用開発依存、26の `K/args.rs` → `K/daemon.rs` → `K/palw_improve_watch.rs` の `palw_improve_tamper_spec_v1` と専用ドリル。**MOVE_SHARED** の要否は `tools/drills/combined/dc.sh` が `tools/drills/improve/dm.sh`、`combined/rfc9-v4-leg.sh` が `improve/lib-dm.sh` と `rpc.py` を使うため、呼出側を分類して決める。ディレクトリ単位で削除しない。
- **KEEP** は正規の隔離試験と既存債務の互換fixture。DEL-10。`scripts/ops/testnet12_release_features.py` の `graph` と `verify`、`test_public_graph_rejects_private_node_cli_and_worker_features` はT12向け。T13の全feature、環境変数、ヘルプ、バイナリ、依存、SDKを両OSの配布構成で別途確認する。01〜22の専用依存の統合判定は各担当行との突合待ち。

## 33　PALW V1 credit overlay

- **HISTORY** は `C/palw_credit.rs` の `PalwCreditParamsV1`、`C/config/params.rs` の `Params.palw_credit` と `config/params/identity.rs` の `consensus_params_id` が読むBorsh入力。登録型とclass DAA型を含む。**KEEP** は `config/params/pq_fence.rs` の `validated_runtime_params` → `config/params/validation.rs` の `validate_palw_v1`。credit、fork choice、schedule、rampの残存設定を拒否する。
- **REMOVE** 対象の旧実行器は基点の `palw_credit.rs` に存在しない。予約型の最終除去はgenesis・schema分離と既存fingerprint保存を確認した後に判定。DEL-08/10。`config/params/consensus_params_id_tests.rs` の `a_palw_fence_is_validated_before_a_node_runs_it`、`an_absent_fork_choice_fence_does_not_move_the_fingerprint` で旧設定と未設定を分離する。全配布設定・外部APIと実DBの再読は未確認。
