# Codex④から①への統合引継ぎ　T13契約と発効

- 専用ブランチ `codex/t13-contract-closure`。基点 `8b22eee2546959ab57eea52c2268e6e17d299a8d`。統合先 `codex/t13-integrated` の指示書は `5332e14bb749e89d35da58247b517c469b693295` を使用。新しいGenesisを対象としT12移行は行わない。
- [要件台帳](t13-contract-closure-matrix.md)は担当10 RFCの採択417件、実装確認417件、実装残・接続待ち・採択義務の仕様決定待ちは各0件。前回416件中の未確認2件を照合し、§11.3の同一受付を1件追加した。横断20行は合算しない。判定は④の通常入口・適用版・復元の静的確認に限る。
- 実装末尾 `00441f3e8b3e75d6480ea8b110a3e30a9cac4b0d`。基点からのソース84ファイルで3,472行追加・442行削除。Rust 81、Python 3。新規Rust回帰49件。①は `d543d35dcf` と `e41479821b` で実装を取込済み。① `41125a0d82` には② `345b9eeba9` と③ `627472dc6a` も含まれる。以後は未取込の台帳差分だけを統合する。
- 統合81の指示書 `37f6e9dfac` を追加適用。①の統合82集計は更新前の数であり、主担当10行を差し替える。①の全候補待機・将来収録枠・末尾Jobまでの独立資源、②③の個別残件、公開値・実配布は④の集計に含めない。

- ④で実マージ、push、Cargo、型検査、回帰実行、実DB・ノード、鍵・署名・支出、配備、公開値の割当、REVIEW_HOLD解除は行っていない。

## 実装列

| 順 | コミット | 対象 |
|---|---|---|
| 1 | `2337ba8b69246222993b456246aff8bee4b07f00` | 独立Genesis、起動、QF1・Ticket、BFT、G14・信用、決済、発効履歴 |
| 2 | `0792ada3bda17a49d10273e8daff32043bd826bf` | 認証量と見込みの分離、公開設定の旧引数を拒否、EXEC制御枠 |
| 3 | `1196ed0017edec0ad73a8cbb0d89db23826517d1` | 公開ROLEの初回・後継、候補意思・復旧窓と原署名 |
| 4 | `1a7d318a3231c997b3cb8cbb698bb70620ec87fb` | Falconの新規Genesis判定と②への2呼出元の集約、S2・S3継承拒否 |
| 5 | `93ed839b9adf76053b1f9e9b6ecb1665ca1c86ec` | EXECのGC2 annex・SCHEDULE・TX予算とGenesis、公開履歴での等号検査 |
| 6 | `ebb6583633caa1e36a00831e0510b99c2d545e91` | ROLEの受理済み選択辺、後続資金向け元契約、MDC-24履歴照合 |
| 7 | `e06a5a8e797e0526191ea579267b5b1f3dfe8d4d` | 通常ノードの旧生成・評価・ライセンス設定13件を隔離用featureに分離、旧検証V2継承拒否 |
| 8 | `761c09a818efa663b0f6128cd1e84d7bac893489` | 旧ライセンスの受付、起動設定と配布検査 |
| 9 | `334fbad49161611f8b155ca83738da5ba08a36b3` | 元の受賞・Attempt・Work・資金の復元時照合 |
| 10 | `00441f3e8b3e75d6480ea8b110a3e30a9cac4b0d` | 旧計画からの自動参加と宣言署名を公開Panelから除外 |

### 仮マージ

実装末尾に対し `git merge-tree --write-tree --name-only` で照合。① `41125a0d827c13cdbad56199c8811ea4ca7d87cf` は `8ea0882e84d75242c83bc43b107016b1a57915d6`、② `345b9eeba9a234ace3cb941d2a4c32b150edb861` は `991932074203dd75e48627d7665ea4ca4fddfdea`、いずれも競合なし。先行するFalconの差は[3網の表](t13-contract-closure-falcon.md)の共通関数で解消済み。

## ①の通常運転・②の復元・③の表示との照合

元IDは①の `docs/maintenance/t13-{tb1,exec,settlement,market}-closure-matrix.md`。H は `kaspad/src/palw_tb1_holder/successor_exchange/`、S は `consensus/core/src/palw_state_v2/`、P は `consensus/core/src/config/params`。同じ高さの別枝で以前の受理が消えた場合、保存済み原本と現用世代を再照合してから再開する。

### ROLE

[4件の選出・受理・消費記録と回帰](t13-contract-closure-role.md)。④ `1196ed0017`・`ebb6583633`、① `be7f902590`・`57846b33b7`、② `cdb0176585` を比較した。

| ①元ID | 生成・消費と共通入力 | 成功、拒否と再開 | 判定 |
|---|---|---|---|
| 0006/9.2/選択辺 | ①a5c6436831のH edge_review.rs::live → Native::palw_tb1_live_holder → ④ anchor::holder::read(params,native,tip,assignment) | 初代の受理・4鍵と後継の実予約を区別。旧Projectionが空の場合も初代を旧版と判定しない。Selected::checked_scheduleでepoch、publicationとrootを再読 | ①の読取りを確認 |
| 0006/9.4.2/候補交代 | ①a5c6436831のH duty_keys::selected_intent → selected_key_authority → KEY06と④ check_public_successor。網、原任期、就任意思、委任、予備順位 | 全候補の原署名と選出席が一致した時だけ進める。未委任・他世代は保留し期限内に再選択 | ①c8c4ee57acで選択親と仮想UTXOの担保一致を確認。全候補の待機は① |
| 0006/9.5/認証済みの起動 | H duty_keys/startup.rs::start_original → epoch_start/replicas.rs::Stores::poll → funding/role/start.rs、元の署名済みpacket | ①be7f902590で別保管先からの読取りを追加済み。書込成功と復旧読取りは区別。同じ公開選択辺・原期限で再提示を確認する | 保存と復旧の呼出しを確認 |
| 0006/9.6/期限後復旧 | ② restart_receipts::tb1_restart_recordと①の再提示、④の起点と原期限 | 期限までは正規開始だけ、排他終端後は未消費の原任期だけ。撤回・中断で消費キーと予約索引を再読。現在の空きだけで将来の予約取得としない | 統合82で原契約と消費の復元を確認 |

### 受賞・決済

[認証量と原契約別の条件](t13-contract-closure-quantity.md)。④ `0792ada3bd`・`ebb6583633`、① `0d85abaf0e`・`775ee2566a`・`be7f902590`、② `84ccdeb991`。①の最新差分は以下を優先する。

| ①元ID | 生成・消費と共通入力 | 成功、拒否と再開 | 判定 |
|---|---|---|---|
| 0015/5/包含境界、0015/11.1/受賞境界 | 凍結Jobのwork、Ticket、親、選択順 → S moe3_award/maturity_receipt.rs | 自然当選・選択受賞・拘束・成熟・UTXOを別々に観測。二重使用と等高の兄弟を拒否 | 適用版を確認 |
| 0015/6/取消、0015/10/係争 | ②の原Court、後発反証 → S confirmation_quantity.rs::moe3_confirmation_context(claim,selected_parent) | 旧親・失権・未決・探索中は発注権限を与えない。undo後の元親で再計算。標準G14は深度と原Work、GC2は加えて元Ticketと認証済みWork | 適用版を確認 |
| 0015/低活動/見積り | H resident_mining/award/watch.rs::inspect_reward_at → MinimalSourceWatchV1::Shortfall(plan)。④のcontextとplan.confirmation_quantity() | ①はprojected_shortfallをDemandへ渡す。元親でmatches_unissued(job,tip,daa)を照合し、認証済みと見込量を別に渡す。Heartbeatと実行中Jobは認証量に含めない | ①e96861553cでcurrent_follow_on_slotからfunded_fast_jobまで接続済み |
| 0015/低活動/後続Job | H funding.rs::take_follow_on_turn → fast_cycle.rs::follow_on_policy → fast_cycle/jobs/follow_on.rs::forecast、budget.rs::budget_available | ①で残る署名済み順番とOriginal・レビューの独立費用を予測済み。terminalFundingProven=falseを維持。終端までの責任・保管・担保・搬送枠を照合し各Job前に再読。旧報酬の先借りは禁止 | ①c8c4ee57acでpreparedと未使用の費用組を同じ順番で照合。全期間は①の残件 |

### EXEC

④ `0792ada3bd`・`93ed839b9a`、① `0d85abaf0e`・`be7f902590`。適用条件の照合であり、実際の予約と伝播の合格には別途実測が必要。

| ①元ID | 生成・消費と共通入力 | 期待値と再開 |
|---|---|---|
| 0014/1/通常の搬送条件 | daemon/startup/readiness.rs::exec_cut、palw_round_producer.rs → P::realtime_exec_active_at → Gc2Profile::exec_terms_match | 同一Genesis・domain・PXE2・元のMinimal・lane・TX・予算が揃った時点から。未承認PXE2、P2だけ、履歴差替えは拒否。元版を復元して再評価 |
| 0014/3/集合固定と公開順 | S exec_carrier.rs::apply_one → verify_freeze_sets → planned_lane_permit、選択済みplanと元のslot | 集合不一致は保留し、再編後は現在のanchorと未使用のpermitを再取得 |
| 0014/4/共通slotと保護枠 | P::schedule_terms_valid → schedule.rs::calendar_can_progress、control_slot、exec_slot → permits_exec_candidate | 全位相の64枠で最低1制御枠、EXECは最大63枠。全ビットと空maskは拒否。原cursorと選択時刻で再開 |

### 市場とSlash

[発効と旧債務の回帰7行](t13-contract-closure-market.md)。④ `2337ba8b69`・`ebb6583633`、① `0d85abaf0e`・`be7f902590`、② `84ccdeb991`、③の統合 `9bf37e64b8`。

| ①元ID | 生成・消費と共通入力 | 期待値と再開 |
|---|---|---|
| 0016/1–3/開設 | S common_admission::install_genesis_market → record_opening → venue::opened、実行世代・YES・初回配賦 | Genesisと追加を同じ資格で処理。採用前は拒否、全席停止で既認可を失わない |
| 0016/4/配分 | palw_model_market_v1/moe3.rs::allocate_coinbase → service_payments → S moe3_award、元の役務と受益権 | 50/20/20/5/5。撤回時に元owner・operatorの位置を再読 |
| 0016/7/永久LP | BMR1終端 → batch::close、元対象資産 | 一時停止では焼却しない。恒久廃止は対象のLP・登録者bond・採掘bond・未確定報酬を焼却し検証用bondを維持。旧受益権を復元 |
| 0016/11.1–4/市場別時計 | batch::advance_at → venue::advance → continuous、開設時刻・現用の選択時計 | 15合意分×40回、10合意時間後の連続板。別市場の起点転用や時計後退を拒否し原履歴から再読 |
| 0016/12/発効・発行履歴 | mainnet_market_at → mdc/history.rs::approved_opening、begin、for_route → mdc24_new_issuance | 未設定と発効済みの資料欠落を分離。別網・親・root・重複pinを拒否し、未確定Burnを含めず原本から再開 |

### 廃止対象の境界

① `41125a0d82` の実装で以下を照合した。④単独の分岐には③の変更は含まれない。配布用の検査は①の統合版で行う。

| 元IDと適用面 | 実装と拒否条件 | 保全・回帰 |
|---|---|---|
| 0020/11.2/29・旧認可 | [ECの照合表](t13-contract-closure-ec.md)。②の `0001/10.5` と選択親・世代・署名前nonce・費用の上限を照合。proxy、relay、bridge、session、permit、ERC1271に旧EC権限を付けない | 元の発効条件で旧blockを読む。未承認の実値では起動・新規認可を許さない |
| 0020/11.2/32・CLIと依存 | ③ `884666355f` が旧EOA生成と専用依存を削除。`evm-send` はPREAのみ。④の [配布検査](../../scripts/verify/t13-route-audit.py) は旧module・command・依存の復帰を検出する | PREA、Falcon、旧受領照会を維持。`evm_features_preserve_history_without_reopening_eoa_signing`。旧市場の `misaka-palw-model-market-devnet-e2e.sh` は現行有償会期に使用しない |
| 0020/11.2/32・生成と一括受付 | ③ `960dd7d089` でShardPlan、BondShardsと専用実装を削除。`submit_objects_with_funding_and_journal` は各入力を検査後にjournal・鍵・資金へ進む。直接の `carrier_body_v1` も同条件 | `shard_licensing_has_no_signing_command_but_local_court_evidence_remains` と `historical_licence_bytes_remain_readable_but_cannot_acquire_fresh_funding`。SDKに専用の新規宣言はない |
| 0020/11.2/32・起動とPanel | 旧設定14件を通常版から除外。直接設定、登録前、readinessとPanel起動で実効網を検査。公開版から計画署名と保存計画由来の自動参加を外した。隔離feature付きでも元の専用fixtureを要求 | 旧Claimの資料・部品、Court、計測と再読は維持。通常起動はエラー。Resultを返さない直接setterとPanelコンストラクタでは不正な入力を処理前にpanicで停止 |
| 0020/11.3・受付と復元 | `check_licence_issuer` と③の `check_new_licence_carrier_v1` の列挙は10種一致。RPC・peerのmempool、template、blockのheader contextと受理列の抽出で同じ規則を選ぶ。外部送信、再送、merge-setでも有償新Genesisに旧発行を持ち込めない | 網名や現在DAAによる旧網への遡及なし。新しい有償Genesisでは最初のJob前から禁止。wire形式、旧期限とCourtの起点、既存データの読取りを維持 |

Studioは①の統合82記録 `401dd0d` を参照。④の直接照合はLLMarket内のノード・SDK・CLIと配布検査であり、別リポジトリのUI実行や配布物の依存グラフ検証は含まない。

## 回帰索引

Rustの新規定義を基点と比較し、①仮マージ上も同名の関数が該当ファイルに1件ずつ存在することを確認した。既存回帰の拡張とPythonの `scripts/release/misaka-release-info.py::selftest`・`misaka-release-manifest.py::self_test` は49件の外。検査にはファイル単位のrustfmt構文読取り、Python ASTとGitの差分検査を使用した。担当10 RFCの回帰欄に明記した337種類の関数名を① `41125a0d82` のRust・Python・Solidity定義と突合し、欠落0件。定義の存在確認であり、型・実行結果は未判定。

| 実装・回帰定義 | 新規Rust回帰 |
|---|---|
| [consensus/core/src/config/params/current_protocol_config_tests.rs](../../consensus/core/src/config/params/current_protocol_config_tests.rs) | `every_rotation_keeps_one_control_turn_out_of_sixty_four_exec_positions`、`paid_genesis_cannot_issue_legacy_licences_even_before_its_first_job` |
| [consensus/core/src/config/params/pq_fence/mainnet.rs](../../consensus/core/src/config/params/pq_fence/mainnet.rs) | `fresh_launch_rejects_a_relabelled_genesis_even_if_the_schedule_matches` |
| [consensus/core/src/config/params/public_review.rs](../../consensus/core/src/config/params/public_review.rs) | `risk_limit_is_exact_and_must_cover_the_whole_review_capacity`、`isolated_threshold_cannot_supply_missing_or_foreign_public_review` |
| [consensus/core/src/config/params/t13.rs](../../consensus/core/src/config/params/t13.rs) | `t13_has_no_predecessor_or_retired_issuer`、`independent_header_excludes_every_shipped_predecessor`、`unapproved_release_never_uses_default_testnet_funding_or_model_terms` |
| [consensus/core/src/palw_fast_final600/tests.rs](../../consensus/core/src/palw_fast_final600/tests.rs) | `native_activation_accounts_for_both_roles_and_every_replacement_before_supply` |
| [consensus/core/src/palw_fast_worker_v1/minimal_review.rs](../../consensus/core/src/palw_fast_worker_v1/minimal_review.rs) | `selected_replay_needs_a_full_window_and_cannot_start_before_the_lot` |
| [consensus/core/src/palw_gc2/mainnet_contract_tests.rs](../../consensus/core/src/palw_gc2/mainnet_contract_tests.rs) | `realtime_exec_reopens_only_the_matching_annex_schedule_and_tx_budget` |
| [consensus/core/src/palw_lifecycle_objects_v2.rs](../../consensus/core/src/palw_lifecycle_objects_v2.rs) | `new_paid_genesis_refuses_licence_writers_but_retains_original_readers` |
| [consensus/core/src/palw_state_v2/confirmation_quantity.rs](../../consensus/core/src/palw_state_v2/confirmation_quantity.rs) | `g14_depth_shortfall_never_creates_a_gc2_work_requirement`、`gc2_follow_on_keeps_full_width_work_separate_from_anchor_depth`、`minimal_context_requires_the_signed_slot_and_preserves_the_last_quote_daa` |
| [consensus/core/src/palw_state_v2/minimal_review/tests.rs](../../consensus/core/src/palw_state_v2/minimal_review/tests.rs) | `delayed_allocation_never_shortens_the_first_or_replacement_response`、`active_review_slot_closes_on_expiry_fault_or_approval_and_reopens_on_rollback`、`stale_replay_cannot_suppress_the_current_worker_after_reorg`、`pending_material_or_refutation_holds_only_its_original_review_until_undo`、`replayed_assignment_signature_and_approval_require_the_same_open_parent` |
| [consensus/core/src/palw_state_v2/minimal_review/window.rs](../../consensus/core/src/palw_state_v2/minimal_review/window.rs) | `preflight_cannot_fund_original_at_exclusive_certificate_daa` |
| [consensus/core/src/palw_state_v2/moe3_award/gc2_confirmation/follow_on.rs](../../consensus/core/src/palw_state_v2/moe3_award/gc2_confirmation/follow_on.rs) | `projected_jobs_never_enter_selected_quantity_and_reorg_reopens_both_gaps` |
| [consensus/core/src/palw_state_v2/moe3_award/maturity_receipt.rs](../../consensus/core/src/palw_state_v2/moe3_award/maturity_receipt.rs) | `deferred_quantity_requires_selected_owners_after_restore`、`gc2_confirmation_owner_never_falls_back_to_a_legacy_label`、`missing_or_malformed_award_cannot_reopen_unissued_demand`、`confirmation_context_rejects_equal_daa_sibling_and_restores_original_limits_once` |
| [consensus/core/src/palw_state_v2/moe3_order/batch/mdc/history.rs](../../consensus/core/src/palw_state_v2/moe3_order/batch/mdc/history.rs) | `mdc_history_lookup_reopens_only_the_selected_network_and_rejects_duplicate_pins` |
| [consensus/core/src/palw_state_v2/moe3_order/batch/mdc/history/activation_boundary.rs](../../consensus/core/src/palw_state_v2/moe3_order/batch/mdc/history/activation_boundary.rs) | `mdc_boundary_reselects_the_approved_network_parent_and_root_after_undo`、`mdc_issuance_separates_no_contract_from_missing_or_foreign_history`、`moe3_reselects_the_original_source_and_acceptance_fee_fences`、`mdc_saved_clock_reopens_only_once_after_listing_fork_switch` |
| [consensus/core/src/palw_state_v2/natural_target/tests.rs](../../consensus/core/src/palw_state_v2/natural_target/tests.rs) | `target_snapshot_rejects_a_sibling_at_equal_blue_and_reopens_on_rollback` |
| [consensus/core/src/palw_state_v2/tests/mad2_conflict.rs](../../consensus/core/src/palw_state_v2/tests/mad2_conflict.rs) | `autonomous_restore_requires_each_stop_id_and_its_original_owner`、`malformed_safety_head_never_restarts_the_stop_sequence_or_enables_mining`、`autonomous_restore_binds_live_registration_to_selected_yes_and_conflict` |
| [consensus/core/src/palw_tb1/common_role/handover/generation.rs](../../consensus/core/src/palw_tb1/common_role/handover/generation.rs) | `public_successor_requires_intents_and_both_signed_windows_without_rewriting_legacy` |
| [consensus/core/src/palw_tb1/common_role/handover/generation/edge_contract/anchor/holder.rs](../../consensus/core/src/palw_tb1/common_role/handover/generation/edge_contract/anchor/holder.rs) | `initial_key_activation_never_substitutes_for_an_accepted_handover`、`same_tip_reimport_or_publication_change_invalidates_either_epoch` |
| [consensus/core/src/palw_tb1/common_role/handover/generation/public_edges.rs](../../consensus/core/src/palw_tb1/common_role/handover/generation/public_edges.rs) | `public_edge_approval_reopens_only_the_same_network_genesis_and_signed_calendar` |
| [consensus/core/src/palw_tb1/qf1_terminal_carrier/replay.rs](../../consensus/core/src/palw_tb1/qf1_terminal_carrier/replay.rs) | `local_replay_reuse_binds_selected_input_contract_and_all_four_trees` |
| [kaspad/src/args.rs](../../kaspad/src/args.rs) | `retired_producer_options_belong_only_to_the_private_fixture_build` |
| [kaspad/src/daemon/startup/readiness.rs](../../kaspad/src/daemon/startup/readiness.rs) | `public_profiles_refuse_drill_inputs_before_any_release_or_key_access`、`retired_producer_inputs_are_rejected_before_setters_or_worker_readiness`、`a_private_build_cannot_redirect_setters_to_a_public_or_paid_genesis`、`direct_preflight_rejects_a_late_license_without_rewriting_the_shared_genesis_term`、`direct_panel_launch_needs_an_installed_fixture_and_preserves_history_only_inputs` |
| [misaka/palw/remote/src/tb1_exposure/qf1.rs](../../misaka/palw/remote/src/tb1_exposure/qf1.rs) | `frame_budget_includes_all_segments_and_never_truncates_the_job` |
| [misaka/palw/tir/exec/src/node/qf1.rs](../../misaka/palw/tir/exec/src/node/qf1.rs) | `replay_rejects_changed_ticket_or_count_without_publishing_an_original` |
| [rpc/service/src/natural_target.rs](../../rpc/service/src/natural_target.rs) | `quote_reports_cap_and_rounding_independently_from_frozen_inputs` |

## API利用記録

GPT-6.3 Astra、review、high。公開可能な合成入力のみで事前確認と送信時のSHA256が一致。全件完了。入力・出力・推論内数を分けて記録し、再送・自動実行なし。回答と別に手元でコードを確認した。独立監査の代用にはしない。

| 担当 | 入力SHA256 | 入力 | 出力 | 推論内数 | 採用範囲 |
|---|---|---:|---:|---:|---|
| 主 | `82301ac9eb9c101de7124936c1bc9e7b7df5f5a1e02a39d6e43cdc13f434da58` | 208 | 8360 | 921 | 元受理の固定と枝差替えの失効 |
| A | `bab64eeb962714af359c0fc7b40409effb85f3d39e2ad58f3368ed49254bb8a3` | 184 | 1035 | 113 | 同一入力と4本の木による再利用判定 |
| B | `7343a4a70947b481e37ece45d69ecbb68273e82186f0241be40ccbe01117d689` | 175 | 5227 | 226 | BFT不在と停止後復元。数量追補は既存結果を再利用 |
| C | `402ac2cf1f27c43f3af73cc1d97b212a5ea33947755d242843e2101a506ab28b` | 164 | 4121 | 240 | 元の担当席・署名・窓 |
| A追補 | `bc8b5b86b2024944fb6f5c21393e43935278fccf977de28a84e5436b697c9390` | 148 | 1909 | 262 | 初代と後継の証拠の区別と世代再照合 |
| C追補 | `285d162da1bcee6bf725ecd8546b058d0efdadb62a79c676de8c344ec1665df4` | 135 | 626 | 102 | 元条件、別枝、発効境界、承認欠落 |
| 主・再照合 | `792e4cd7fc6d91da88d0adb90dd630856757dcbf93cbcfe9bada47b96fbf07fc` | 181 | 3703 | 471 | 生成・新規受付と履歴読取りの分離 |
| A・起動 | `0d4ba31c69f41b3496d229b8059e1eb355d462ccda9ac199e099a1e0a2c94258` | 149 | 1121 | 303 | 設定経由と直接起動の双方を検査 |
| B・数量 | `b78d1c91c202016f9a8056c309926adef264734d0ed3eb69a0c47d3a928a5f6c` | 176 | 2756 | 337 | 復元後の所有者の再読 |
| C・旧認可 | `59152c77c9d92897428da7197c97079438f39692c87c812b1de037c44a4a46ce` | 161 | 700 | 147 | 受付・履歴・nonce・費用を区別 |
| 合計 | 10件 | 1681 | 29558 | 3122 | 延べ31,239トークン、台帳上の見積合計1.195768米ドル |

## 次会期の全46項目

[正本](../devnet/verification-46.md)の行と受入条件を維持する。全行未実施。今回は実装・回帰作成のみで、実行版も会期も未確定。①の統合版を固定し、各網の承認済みprofile、原契約と発効点、権限・独立原資・保持資源を確保してから再開する。会期ごとの台帳に対象commit・成果物SHA256を記録し、指定入口の前後で同じ枝の原本、復元後の状態、外部応答と期待値を照合する。証跡欄は会期台帳からの相対保存先案。別会期を合算しない。初回Final、自然受賞、成熟、UTXO決済、再投資、無人継続、実装完成、公開再現は別判定。

| ID | 範囲 | 入口 | 測定・合格条件 | 証跡 |
|---|---|---|---|---|
| [A01](../devnet/verification-46.md#L32) | 重点 | resolve・enrollment_params | 新規genesis、固定版、初回復旧の正規署名、鍵・費用委任、独立原資、8台の再起動・同期。分割・復旧両方で補助プロセスを終了する | `A01/` |
| [A02](../devnet/verification-46.md#L33) | 重点 | CommonRecovery | 初代で共同Readyを選択受理し、2件目や後継世代を参照せず初回有償Jobを開始する。原資・担保・役務・資料を確認する | `A02/` |
| [A03](../devnet/verification-46.md#L34) | 重点 | exec_registration | EXEC対象確定、秘密の公開、Ticket自然選出、実モデル推論、Original受理。落選時は再抽選・重複提出しない | `A03/` |
| [A04](../devnet/verification-46.md#L35) | 重点 | panel_policy | Claim確定後の独立PANEL、非生成者1席のG14完全再実行、生成記録との出力・件数・ルート一致、承認と正規Finalの選択受理 | `A04/` |
| [A05](../devnet/verification-46.md#L36) | 重点 | minimal_review | 全8台で同一Claim、親子ブロック、状態・費用、期限・異議状態、終了記録を照合。保存点の改変も拒否する | `A05/` |
| [A06](../devnet/verification-46.md#L37) | 重点 | holder::read | 初回と通常世代の入力・予約・認可を比較。隔離専用の早期原資や時計操作に公開版が依存しないことを確認する | `A06/` |
| [A07](../devnet/verification-46.md#L38) | 重点 | contract_at | 公開のBlue飛越、DAA据置・急進、合流、混雑、通信遅延を実生成と伝播で再現。初代固定Blueの欠落時に安全停止し、別時点の乱数で代用しない | `A07/` |
| [A08](../devnet/verification-46.md#L39) | 重点 | check_public_successor | 署名済み原期限と公開時刻を保ち、実際の収録・受理・予約解除を通す。既存Court、ROLE、EXEC、PANEL、他取引が同時に容量を求める場合も確認する | `A08/` |
| [A09](../devnet/verification-46.md#L40) | 重点 | holder::read | 1会期で初代から連続6交代、第7世代の受理・鍵登録・次の準備まで完了。特に4→5、5→6での実受付、有償処理、後継の自動起動を確認する | `A09/` |
| [A10](../devnet/verification-46.md#L41) | 重点 | selected_intent | 8候補のうち初代以外が自然に選出される場合を観測。第5世代以降の手動設定・追加入金・再送なしで署名、費用、保管、世代別の予約を継ぐ | `A10/` |
| [A11](../devnet/verification-46.md#L42) | 重点 | epoch_start | 選択辺でBlue下限到達後も公開可能な限り正しく待ち、期限を過ぎたものは拒否。ROLEの実受理から後継日程を一意に導く | `A11/` |
| [A12](../devnet/verification-46.md#L43) | 重点 | duty_keys | 役務間断線、資料の一部遅着、提出者の再起動、定足数不足、委任失効で重複を防ぎ、該当業務だけを停止・復旧する | `A12/` |
| [A13](../devnet/verification-46.md#L44) | 重点 | network_history | 旧契約を維持したDB復旧、再編、初期同期、資産と二重払い防止を固定候補で再確認。過去の短履歴だけで判定しない | `A13/` |
| [B01](../devnet/verification-46.md#L50) | 重点 | model_authorized_at_cut | 全7モデルの採択、停止、再開と再同期後の認可。全6有償モデルで実際の推論・Claim・G14・Final、異なる実行環境の再現性を確認する | `B01/` |
| [B02](../devnet/verification-46.md#L51) | 重点 | first_lead | 同時上場時の全モデルの配賦枠、初回専用枠の事前確保、不採択時解放、他モデル枯渇防止、初回枠と通常枠の二重消費防止を通す | `B02/` |
| [B03](../devnet/verification-46.md#L52) | 重点 | palw_exec_service_active_at | 採掘枠と有償EXECの費用差、初回未使用・使用済み、期越え、通常配賦への切替、低活動時の再開を検証する。市場開設の流動性とは別会計 | `B03/` |
| [B04](../devnet/verification-46.md#L53) | 共同 | resident_preflight | 複数worker・複数ホストの同時予約、同じUTXO、手数料、釣銭、担保、検証・資料・収録枠の競合で全確保か全解放。途中異常終了からの復元も含む | `B04/` |
| [B05](../devnet/verification-46.md#L54) | 共同 | funded_fast_job | 別Jobを独立原資で並行し、一方の不足・係争・未決着上限で他方を止めない。先行Final、成熟、決済を待たず後続へ無人移行する | `B05/` |
| [B06](../devnet/verification-46.md#L55) | 重点 | autonomous_model_governance_at | BFT採択後に全席停止・鍵と投票RPC遮断。既認可モデルが通常開始を逃しても、事前認証された非常計画で復旧からFinalまで進む。既存会計を維持する | `B06/` |
| [B07](../devnet/verification-46.md#L56) | 共同 | common_rebootstrap | 全役務失効、通常・非常復旧の同時競合、共通の復旧権を一度だけ消費、再編による復元、認証がない場合の安全停止 | `B07/` |
| [B08](../devnet/verification-46.md#L57) | 共同 | restart_receipts | 署名直後の異常終了、RPC応答消失、未確定送信、支払いだけ残る再編、署名者切替で原本を照合し二重署名・二重送信を防ぐ | `B08/` |
| [B09](../devnet/verification-46.md#L58) | 重点 | validate_allocation | G14選出席不稼働、再実行遅延、不承認、資料欠落、Final担当停止、重複提出に対する正規代替・期限処理。自動承認や選び直しをしない | `B09/` |
| [B10](../devnet/verification-46.md#L59) | 重点 | minimal_review::fault | 第三者の資料取得、公開要求、反証、Court裁定、期限、未回答、PostFinalの事後申立、返金・権利取消・回収まで通す | `B10/` |
| [B11](../devnet/verification-46.md#L60) | 重点 | verified_minimal_approval | GC2・P2など採択した契約に限って選出除外、資料、定足数、認証、credit、確定位置を照合。標準G14の成功を流用しない | `B11/` |
| [B12](../devnet/verification-46.md#L61) | 共同 | verify_replay | 受理履歴と署名記録の保存点から対象だけ再検証。署名者を再稼働する場合は旧主体の失効、一意性、未決義務を別に照合する | `B12/` |
| [B13](../devnet/verification-46.md#L62) | 共同 | require_history | 選択枝切替と再合流、長期pruning、複数GC周期、Pruned／Archivalの途中中断・初期同期・復元、資料の保持と解放を同じ候補で確認する | `B13/` |
| [B14](../devnet/verification-46.md#L63) | 共同 | verify_retained_canonical_job_work | 同じ入力で直列版と並列版の判断・状態・会計が一致。CPU、メモリ、I/O、通信、検証量、期限、待ち行列、単位時間当たりの処理数を比較する | `B14/` |
| [B15](../devnet/verification-46.md#L64) | 重点 | realtime_exec_active_at | 通常の600秒目標、低活動時のHeartbeat、復帰時の競合、自然当選の間隔を区別して実時間で測る。1 DAAを一定秒数と仮定しない | `B15/` |
| [C01](../devnet/verification-46.md#L70) | 重点 | ticket_wins | 同じ有償ClaimのFinalから自然受賞、受賞ブロック正規受理、元Ticketの一回消費まで確認する | `C01/` |
| [C02](../devnet/verification-46.md#L71) | 重点 | planned_lane_permit | 先行義務を保持したまま、同じEXECの複数slot、別EXECでの連続受賞、同時当選とDAG合流を追跡する | `C02/` |
| [C03](../devnet/verification-46.md#L72) | 重点 | maturity_receipt | 報酬要求、拘束、確定アンカー進行、成熟、解放、支払先UTXO、決済位置の更新。成熟前・重複・無効請求を拒否する | `C03/` |
| [C04](../devnet/verification-46.md#L73) | 重点 | allocate_coinbase | Miner、Panel、BFT等の契約別配分、MOE3の内部購入、POSITION、手数料、Burn、未払債務を最小単位で突合する | `C04/` |
| [C05](../devnet/verification-46.md#L74) | 重点 | moe3_confirmation_context | 報酬を再投資して次のJobまで無人継続。低活動・最後のJob後は未成熟報酬を担保にせず独立原資で再開し、旧債務も保護する | `C05/` |
| [C06](../devnet/verification-46.md#L75) | 重点 | check_parent | 再編で受賞、報酬、成熟、決済、POSITIONが巻き戻る場合に、別Workへの置換、孤立報酬の二重発行、残高の二重使用を防ぐ | `C06/` |
| [C07](../devnet/verification-46.md#L76) | 共同 | moe3_deferred_custody_view | 複数のClaimと役務交代を含む最大責任期間を観測。未払い・資料保管・解放待ち・返金待ちの残量と終了条件を明示する | `C07/` |
| [D01](../devnet/verification-46.md#L82) | 共同 | venue::opened | LLMmodel NFT市場でBFT追加後に実入金ゼロで開設。15合意分×40回の上場オークションから10合意時間後の連続板へ移る。既存市場の扱いも検証 | `D01/` |
| [D02](../devnet/verification-46.md#L83) | 共同 | batch::advance_at | 注文、取消、締切の境界、価格帯、乱数欠落、単一価格清算、部分約定、端数、未約定返金、連続板の価格・時間優先と取消順序 | `D02/` |
| [D03](../devnet/verification-46.md#L84) | 共同 | market_external_payout_policy | 実署名でPOSITION購入・売却、内部購入、入金、出金、売却代金、資産予約、競合、二重払い防止、ロールバックを通す | `D03/` |
| [D04](../devnet/verification-46.md#L85) | 共同 | exec_carrier | 市場高速化8項目を同一機材で測定。専用実行、価格別差分集計、決定論的清算、署名検証キャッシュ、所有者別予約、DB一括書込、資源上限、PALW同時負荷。4台の再編・IBD後も一致させる | `D04/` |
| [D05](../devnet/verification-46.md#L86) | 重点 | history::begin | MDC-24は採択値を固定してから、対象取引の確定・成熟Burnだけを数え、80%相当、120秒更新、720周期分散、5倍上限、失効、予約・実発行ごとの連続7合意日上限（各3,500万LMC、左端を除く）、旧発行表との引継ぎを長期台帳で検証する | `D05/` |
| [D06](../devnet/verification-46.md#L87) | 共同 | moe3_order | 自己売買、価格操作、検閲、報酬狙いの再編、複数役割の共謀で正常参加との差益を再測定する。価格連動・遅延・再編で正の差が出た条件を保留とする | `D06/` |
| [D07](../devnet/verification-46.md#L88) | 重点 | reader_launch | UTXOのML-DSA-87と通常Account／EVMのFalcon-padded-512。登録、鍵交代、発効前後、通常支出、nonce、凍結下の復旧、旧履歴・長期同期、料金・検証上限を照合する | `D07/` |
| [D08](../devnet/verification-46.md#L89) | 重点 | bind_court_split | 個別Courtの新契約は適格立証者40%・Burn60%。旧契約の配分を保持し、複数立証者、直接・分割回収、端数、重複拒否、再編を実台帳で照合する | `D08/` |
| [D09](../devnet/verification-46.md#L90) | 共同 | common_admission | モデル画像とメタデータのBFT承認、正規ID・期限・画像検査、各ノードへの配置、RPC、Wallet・Explorer表示、失効・再編時の非表示を確認する | `D09/` |
| [D10](../devnet/verification-46.md#L91) | 共同 | natural_target::quote_view | 通常のCLI、Studio、Wallet、WASM、外部RPCで自前ノード・旧プールなしの参加を再現。登録、受付、選出、切断復帰、Claim・Final・残高表示を検証する | `D10/` |
| [D11](../devnet/verification-46.md#L92) | 重点 | shipped_network | Devnet・Testnet・Mainnetの共通コードで、設定差だけで運転できるかを照合。同じ履歴・入力なら受付・拒否理由、予約、期限、資産差分を比較する。専用版や時計倍率の差は明示する | `D11/` |

公開実値の未承認にはT13独自Genesis・7モデルのcatalogと6有償モデルの資格、初回配賦、ROLEの候補・署名済み日程、Falcon、P2と全順位の評価、PXE2と許容予算、MDC-24起点がある。隔離の値を公開値にしない。実機の容量・独立参加・時間測定、独立監査と配備承認を別に残す。
