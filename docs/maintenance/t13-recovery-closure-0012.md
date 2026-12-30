# RFC-0012　用途別担保・予算・個別回収

[統合85の仕様決定](t13-spec-decisions-85.md)により該当行を実装残に更新。既存の入口と回帰名は変更前の参照先を含む。

[規範](../rfc/0012-bonds-budgets-and-slashing.md)・[対応ADR](../adr/0012-role-bonds-budgets-and-slashing.md)・[全体の判定基準](t13-rfc-closure.md)。T13新規Genesis、基点 `8b22eee2546959ab57eea52c2268e6e17d299a8d`、担当Cの実装末尾 `2837933d38`。旧版は同じ網で元契約を再読する境界。T12からの移行は扱わない。公開発効、実値設定、署名、ビルド、型検査、試験は実施していない。

採択分母 103 件中、実装確認 100、実装残 1、接続待ち 2、仕様決定待ち 0。対象外 3 件を分母から除いた。採択済み未発効を含み、回帰名は作成済みコードと照合した静的な検査点である。実装確認以外では現行の近接回帰を示し、結果は主張しない。

元契約は [責任の受付](../../consensus/core/src/palw_state_v2/bmr1/qf1.rs) と [実残額・配分](../../consensus/core/src/palw_bmr1.rs) で照合した。RFC-0017 §7 と同じ発効境界を用いる。40％は採択済み・公開未発効。旧契約は49％、対応するburnは各枠の残りで、未請求分も元期限後にburn。複数の適格申立は元契約の先行性で解決し、新しい按分・賞金を設けない。

Job は `funding/job_resources.rs` の選択親照合と `wallet/input-reservations/src/jobs.rs` の物理予約、原本は `fast_cycle/jobs/signing.rs`、再開は `fee_scope/debits/recovery.rs`。合意状態は `apply_delta_v2` / `revert_delta_v2`、cold・Pruned・Archival復元は `processor/bmr1_restore.rs` の `check_restored_custody_v1`。再読は `qf1_bmr1_recovery`、`bmr1_supply_totals`、`tb1_common_service_release_v2` と予約分解RPC。[46項目](../devnet/verification-46.md)のB・C・D群を含む運転検証は別担当。各回帰の照合点は実行結果を表さない。

個別の読取照合は① `codex/t13-integrated` (`dd895ef3e3`)、③ `codex/t13-complete-clients` (`4a58421d82`)、④ `codex/t13-contract-closure` (`2337ba8b69`)。各行のcommitは判定対象のソース識別子であり、他枝の変更を本枝へ取込んだ記録ではない。 ① `processor/palw.rs` のBASE回復と `common_admission.rs` の開設、`palw_user_status_v1.rs` の初回表示、③ `gateway/src/bin/rail.rs` の `price_on_node` と `rpc/service/src/service.rs` の旧見積を確認。新Jobの通常受付は `funding/job_resources.rs` の `live` を使用。旧見積の接続だけから新Jobの表示と予約の一致を推定しない。④ `public_court_activation_v1.rs` が発効入力、② `finder40_fence` はP2と同一境界のみ適用する。

④ `codex/t13-contract-closure` の `77d9bf7998` で数量台帳 `0015/6/取消`・`0015/10/係争` と `0792ada3bd` の読取を追加照合した。`qf1_confirmation_clear→gc2_confirmation_receipt→moe3_confirmation_context` で失権・未決を除き、`FollowOnEstimate::confirmation_quantity` で確定した不足と見込量を分ける。② `e0cf853c0d`・`ced68ddb32` の `qf1_terminal_court::checked_first_refutation` は最初の反証Fと裁定Oを元Claimに照合する。`worker_forfeiture_fold::advance` と復元時の `worker_forfeiture::check_decision` が同じ原本を参照し、判決digestと、ヘッダを保持していれば判決DAAが失権処理以前であることを検査する。P2の対象契約では同じprofileで二件目以降も認証済みOriginalごとに回収履歴を要求する。再編後は選択親で再判定し、新規支出権限は作らない。回帰 `worker_forfeiture_rebinds_the_first_court_case_and_never_predates_its_decision` と④統合後の実測は未実行。

統合81の `37f6e9dfac` を参照し、`2837933d38` で [通常のModelAllocation](../../consensus/src/consensus/mod.rs) から [選択枝の初回観測](../../consensus/core/src/palw_user_status_v1/exec_observation.rs) を追加した。③は `models[].firstExec.measurement` と通常配賦前にも使える `firstExecPool.models[].measurement` を参照できる。A は初代YESと市場がともに有効になった開設ブロック。提案・決定ブロック、開設順位、保持ヘッダーのDAA・Blueを区別する。Jは初回専用予約の署名済みFastJob受理、又は通常EXECの実slot受理。移管後もFastJobの原受理点と後のEXEC closeを分ける。同一DAAの別ブロックをBlue順で確認し、再編時には現選択状態から読み直す。ヘッダーを失えば該当時計、原本の欠落や専用予約の重複、保持窓外では該当経路の観測値を不明にする。合意・保存形式の変更はない。

`additionalBudgetDaa` の0は選択先がAそのもので枠・認可・役務を確認できた時に限る。後の同一DAAから遡って0としない。先行する通常枠利用と保管期間後の専用予約は使用済み印だけで区別できない。Pは `null`、理由は `firstOpportunityNotRecorded`。署名の見積親、PREPARED、役務窓、現時点の共同Readyのみでは、それより先の機会がなかったことを証明できない。①の `job_resources::acquire`・`recheck` で最初に全条件を満たした選択点と各見送り理由を元モデル・役務窓にひも付け、③でA・P・Jと再編後の失効を照合するまで接続待ち。追加回帰 `first_exec_restores_the_first_market_rank_across_conflict_reapproval_and_stop` は再認可後も元YESを保持し、`first_exec_fast_job_handoff_across_epoch_keeps_original_bond_and_clocks` は移管後の旧DAAと重複予約の保留を確認する。実行は別担当。

| 要件ID・根拠節・版 | 採択状態・対象網・受付境界 | 入力・権限・時計・上限 | 通常入口→消費先 | 保存・undo・再開 | 外部観測と拒否理由 | 回帰名と期待値 | 実装commit・判定・残件 |
|---|---|---|---|---|---|---|---|
| `0012/1/原資区分` | 全網 | Miner・登録者・Panel・BFT・手数料・報酬・市場 | `bmr1::checked→duty_exposure` | 物理元本・lot・原資索引 | 異用途引出し拒否 | `bmr1_executor_and_panel_duties_use_distinct_lots_of_one_bond` 共通元本別lot | `8b22eee25469` 実装確認 |
| `0012/1/固定範囲` | 全契約 | model・用途・所有者・額 | `duty_exposure→source_lots` | 選択元本と正逆照合 | 別model・重複不可 | `physical_reservations_follow_journal_and_refuse_missing_or_mispriced_lots` 欠損拒否 | `8b22eee25469` 実装確認 |
| `0012/1/共通役務` | 共通ROLE | 既存Bond、epoch・round・席・先約 | `common_tb1::bind→evidence_case` | assignment・保全原資 | 先行担保を流用不可 | `common_role_retained_prefix_expiry_and_replay` 責任期限復元 | `8b22eee25469` 実装確認 |
| `0012/2/見積` | 有償Job | 実model・役務・資料・受賞・未決・carrier | `check_fast_job_resources_v1→check_batch_stock` | 選択親と未受理差分を再投影 | 不足軸を区別 | `carrier_and_cumulative_retention_do_not_borrow_other_axes` 全軸確認 | `8b22eee25469` 実装確認 |
| `0012/2/共用見積` | Studio・Gateway | 同じnative入力・上限 | `gateway::price_on_node→get_palw_free_prompt_price_call、job_resources::live→check_fast_job_resources_v1` | 署名前に親を再検査 | 表示による権限増加不可 | `six_models_reproject_after_restore_and_same_parent_return` 6モデル | `8b22eee25469` 接続待ち・③Gatewayの旧見積は確認。Studioと新Job同一見積の受渡しを未確認 |
| `0012/2/保存則` | 原資・model・bond・slot | 予約＋消費＋未発行終了≦認可 | `palw_bond_budget_admit_v1→check_consistency` | 予算行・使用権・残高 | 総額だけの受付不可 | `native39_unreduced_whole_rewards_preserve_period_caps_and_atomic_failures` 超過時原子的拒否 | `8b22eee25469` 実装確認 |
| `0012/2/全額` | 新規有償 | 最大報酬と実支払余力 | `check_rewards→hold_admit_v1` | 元の要求額を保持 | 当選後clip不可 | `native39_unreduced_reward_never_bypasses_model_allocation` 不足時不受理 | `8b22eee25469` 実装確認 |
| `0012/3/係数` | T13全モデル | 1.0、元版7日平均と3/2乗 | `roll_epoch→model allocation` | 測定窓と期を再演 | 資本をwork倍率にしない | `many_claims_do_not_multiply_s_m_and_assignments_never_exceed_capital` 仕事数で膨張なし | `8b22eee25469` 実装確認 |
| `0012/3/回復` | 全契約 | 利用余力・元本・発行枠・返金 | `release_due→hold_admit_v1` | 期間利用と原資解放を区別 | 別枠の早期利用不可 | `the_liability_hold_outlives_the_window_and_ends_at_terminal_plus_h_l` 債務維持 | `8b22eee25469` 実装確認 |
| `0012/3/BASE` | 公開想定 | 通常Bond登録、正規BASE | `palw_base_coinbase_recovery_due_v1→check_palw_base_recovery_work_v1→BondRegistered` | 登録位置と担保 | 固定テスト資金に特権なし | `rfc0041_empty_genesis_recovers_until_an_ordinary_bond_may_take_work` 無担保起動から通常登録 | `8b22eee25469` 実装確認 |
| `0012/3.1/範囲` | Mainnet初回 | 発行権と利用者escrowを区別 | `preflight::inspect→roll_epoch` | 受付・配賦・発効・利用を別読 | 利用者原資に発行枠を課さない | `reservations_do_not_move_to_new_epoch_or_charge_escrow` 予約維持 | `8b22eee25469` 実装確認 |
| `0012/3.1/期境界` | 同上 | 親・policy・通番・現配賦・置換・待機期 | `preflight::inspect→roll_epoch` | 同親の各期を投影 | 未知の収入を加えない | `one_bond_seven_models_replan_without_future_income` 同時対象を維持 | `8b22eee25469` 実装確認 |
| `0012/3.1/モデル余力` | 同上 | max(0,floor(E×A/ΣA)−R)、ceil((q＋R)ΣA/A) | `preflight::inspect→checked_vector` | 元期累積と同じ予約だけ | 総和0免除と個別0不足を分離 | `exact_room_and_required_accrual` 整数残量・必要額 | `8b22eee25469` 実装確認 |
| `0012/3.1/同時配賦` | 同上 | 一bond一置換、全対象・総額・権限 | `checked_first_assignment→checked_vector` | 元一覧と承認済み置換 | 暗黙の取消不可 | `no_replacement_loss_or_unauthorized_split` 無権限分割拒否 | `8b22eee25469` 実装確認 |
| `0012/3.1/部分成立` | 同上 | 複数所有者、先行受理済みのみ | `preflight::inspect→roll_epoch` | reorg後親から再計算 | 対象外の不足を隔離 | `earlier_third_party_partial_success_and_reorg` 先行差分反映 | `8b22eee25469` 実装確認 |
| `0012/3.1/再判定` | 同上 | 発効・累積変更・解放 | `roll_epoch→check_rewards` | 予約の期・期限・所有者 | 無予約の既得なし | `primary_only_allocation_survives_an_unfunded_or_resuming_unrelated_model` 他対象を保護 | `8b22eee25469` 実装確認 |
| `0012/3.2/予算分離` | 初回Lead | 期首ブロックと報酬を同一総枠内 | `first_lead::split→ordinary` | 専用行と通常額 | 重複不可 | `first_lead_requires_both_axes_in_one_epoch` 両軸同時 | `8b22eee25469` 実装確認 |
| `0012/3.2/同時予約` | 同上 | 採掘認可、担保、正重み、初回履歴 | `first_lead→transfer` | モデルと適用位置・期 | 片軸不足は通常待ち | `simultaneous_first_pool_projection_reports_partial_activation` 部分成立 | `8b22eee25469` 実装確認 |
| `0012/3.2/同順位` | 同上 | 開設位置・全長ID・直前残量 | `first_lead→apply` | 元順序を再現 | 到着順で変更不可 | `ledger_first_lead_uses_all_rows_stable_market_rank_and_original_epoch` 順位再現 | `8b22eee25469` 実装確認 |
| `0012/3.2/一度だけ` | 同上 | 初回通常利用・専用移管 | `consume_ordinary→valid_history_change` | 使用記録を再読 | 通常利用後再発行不可 | `ordinary_bootstrap_lead_survives_reassignment_without_taking_a_second_slot` 配賦替え維持 | `8b22eee25469` 実装確認 |
| `0012/3.2/期限切れ` | 同上 | 資格喪失、期末、未消費のみ | `roll_epoch→first_lead::has_history` | 旧予算を別保持 | 使用済みを戻さない | `genesis_lead_and_new_exec_have_disjoint_histories_and_one_epoch_limit` 世代分離 | `8b22eee25469` 実装確認 |
| `0012/3.3/公開条件` | Mainnet初回 | 網・境界・規則ID・履歴 | `genesis_split_matches→exec_checkpoint_matches` | 元policyと履歴を照合 | 欠落時は停止 | `paid_genesis_payload_reopens_exact_first_lead_and_original_recovery` Genesis再読 | `8b22eee25469` 実装確認・未承認値の投入なし |
| `0012/3.4/T12移行` | T12第21期候補 | 履歴移行 | `T13対象外` | 旧版保全 | 新規Genesisへ転用不可 | `first_lead_t12_rule_requires_an_ordered_census_and_preserves_old_id` 旧ID保持 | 対象外 |
| `0012/3.5/隔離開設` | 隔離v4 | MSKPDV09、enroll時未開設 | `config::paid_devnet→common_admission→on_admitted_opening` | 提案block・元期限 | 採択前の利用不可 | `first_exec_yes_protects_only_its_original_registration_window_without_live_voters` YES後のみ | `8b22eee25469` 実装確認・隔離例。実動は別 |
| `0012/3.5/開始条件` | Mainnet初回 | MAD2 YES、初回市場、署名、実役務 | `on_admitted_opening→intake_view` | 採択済み親で再読 | PREPARED後付け不可 | `first_exec_prefunded_job_transfers_at_the_listing_daa` 開設時に移管 | `8b22eee25469` 実装確認 |
| `0012/3.5/原資` | 同上 | ゼロseed、worker実増分のみ | `first_exec::tick_at→deduction` | 当期純控除を記録 | 既予約・前期分に再課金しない | `first_exec_only_uses_the_realized_increment_on_a_saturated_plateau` 実増分のみ | `8b22eee25469` 実装確認 |
| `0012/3.5/案件` | 同上 | 第一世代・block・排他的期限 | `plans::plan_opening→match_selected` | 採択待ちと未開設を保持 | 既市場・再認可不可 | `first_exec_plan_original_deadline_and_invalidated_proposal_release_once` 原期限 | `8b22eee25469` 実装確認 |
| `0012/3.5/準備数` | 版別上限 | 提案とReady待ち、T12候補は7 | `plans::has_room_for→plan_with_limit` | 総数と順位を再読 | 満杯でも提案を止めない | `first_exec_queued_listing_cannot_create_an_eighth_preparation_slot` 8件目を準備しない | `8b22eee25469` 実装確認 |
| `0012/3.5/補充順` | 同上 | 開設優先・同順位ID、準備案件ID順 | `tick_at→plans::take` | 部分移管を再現 | 一部充当で順位を失わない | `first_exec_partial_transfers_keep_opening_order_ahead_of_undecided_proposals` 開設優先 | `8b22eee25469` 実装確認 |
| `0012/3.5/待機原資` | 同上 | 未割当は最大1件、共通分1回 | `tick_at→pool_view_with` | 期越しと実増分を区別 | 旧通常額の再利用なし | `first_exec_standby_is_bounded_and_cannot_be_refilled_from_prior_ordinary_income` 上限 | `8b22eee25469` 実装確認 |
| `0012/3.5/取消と返還` | 同上 | NO即時、失効・競合・停止は更新時 | `reject_plan→release→prune` | 今期直接分のみ返還 | 前期を戻さない | `first_exec_plan_rejects_wrong_opening_and_does_not_refund_prior_epoch_income` 誤帰属不可 | `8b22eee25469` 実装確認 |
| `0012/3.5/総振替` | 同上 | 純控除＋返還額 | `plans::checked_gross→tick_at` | 使用履歴をundo | 同一期内再充当不可 | `first_exec_rejection_returns_only_new_worker_income_and_keeps_gross_limit` 上限維持 | `8b22eee25469` 実装確認 |
| `0012/3.5/実行予約` | 同上 | 初回のみ、EXECのblockとFinal重み0 | `reserve_first_exec_v1→mark_used` | 専用から一回移す | 先行通常利用は再発行不可 | `first_exec_stopped_market_and_ordinary_use_cannot_reopen` 再開不可 | `8b22eee25469` 実装確認 |
| `0012/3.5/金額` | 同上 | R=floor((L−1)q/1000)＋1、L実額=ceil(1000R/q) | `first_exec_at→reserve_first_exec_v1` | 署名見積と元責任 | 旧Lead価格・部分引出不可 | `first_exec_exact_liability_replay_and_single_debit` 正確な責任額 | `8b22eee25469` 実装確認 |
| `0012/3.5/低活動` | 同上 | 満額かつ共同Readyの期と翌期 | `current_ready→tick_at` | 個別待機と開始期 | Ready未成立を利用可としない | `first_exec_partial_before_roll_then_wait_for_tb1_and_expire_once` 期越し・失効 | `8b22eee25469` 実装確認 |
| `0012/3.5/原期限` | 同上 | 失効は通常へ戻さず同一payerとmodelのみ | `reserve_first_exec_v1→FastExecBound` | FastJobの先行額を移管 | 期限再設定・再予約不可 | `first_exec_fast_job_handoff_across_epoch_keeps_original_bond_and_clocks` 同じ担保と時計 | `8b22eee25469` 実装確認 |
| `0012/3.5/旧市場` | T12候補v3・v4限定 | 33520以後の4台共通履歴 | `T13対象外` | 旧履歴保全 | 遡及発行なし | `first_lead_t12_v4_preserves_v3_wire_and_binds_the_entire_history` 元wire維持 | 対象外 |
| `0012/3.5/測定点` | 採択時 | A・P・Jのblockと順序、用意済みなら追加0 DAA | `first_exec_selected_opening→selected_debits→exec_observation::read` | 原YES・実slot・FastJob原本、現選択親で再読 | 同DAAを分離、Pの実観測と原本欠落を区別 | `first_exec_same_daa_requires_distinct_selected_blocks_in_blue_order` 逆順拒否、`first_exec_selected_ledger_funds_and_reverses_mad2_yes_no_and_expiry` ヘッダー復元、`selected_registration_distinguishes_order_and_exact_tip_even_when_daa_is_unchanged` 同高別枝を区別、`ordinary_first_exec_needs_the_whole_opening_window_and_the_original_release` 通常枠の同DAA競合を照合、`genesis_first_exec_reads_only_the_exact_opening_and_discards_stale_visits` 採択時点の復元 | `d9265b8462・d195564951` `9af44044a3` `2837933d38・a801e14285` 接続待ち・①③で同一ブロック内の競合、保持窓を越えた通常枠先行、準備観測前の欠測と全入口の最初のPを照合 |
| `0012/3.6/予約キー` | Mainnet初回 | genesis、Job、payer、世代、同内容 | `job_resources::acquire→Ledger::reserve` | events・head・署名原本 | 同鍵別内容拒否 | `one_owner_wins_but_an_independent_job_and_other_genesis_continue` 独立Job維持 | `8b22eee25469` 実装確認 |
| `0012/3.6/共有EXEC` | 同上 | 全6モデル、担保、検証、通信、保管、収録枠 | `check_fast_job_resources_v1→check_batch_stock` | 既存義務と未受理分を投影 | 二重控除不可 | `six_models_reproject_after_restore_and_same_parent_return` 同親復帰 | `8b22eee25469` 実装確認 |
| `0012/3.6/同一親原子予約` | 同上 | 親と先行受理差分、実Mass、費用上限 | `live→acquire→require_same_view→commit` | 未確定rollback | 不足・再取込で停止 | `same_parent_reimport_and_clock_change_invalidate_final_check` 親再取得で再検査 | `8b22eee25469` 実装確認 |
| `0012/3.6/先行移管` | 同上 | 同一責任のFastJobのみ | `Ledger::bind→FastExecBound` | 原Offer・支払済みを保持 | 実費の再消費・誤返金不可 | `held_carrier_converts_once_and_independent_action_uses_remaining_fee` 残予算のみ | `8b22eee25469` 実装確認 |
| `0012/3.6/未支出入力` | 同上 | Target、inputs、所有、成熟、先行使用 | `check_carrier→pin_source` | 入力シャードと元source | 別Job兼用不可 | `drop_before_commit_restores_all_inputs_and_only_committed_jobs_resume` 署名前解放 | `8b22eee25469` 実装確認 |
| `0012/3.6/署名原本と別ホスト再開` | 同上 | 署名者、元scope、送信成否 | `fast_cycle/jobs/signing→resume_at→prepare→stage→check→finish` | 元imageと原本、受領確認 | 欠損・他payer拒否 | `resume_rejects_torn_reordered_or_foreign_payer_images` 画像組替不可 | `8b22eee25469` 実装確認 |
| `0012/3.6/負債と解放` | 同上 | 既使用、未決・再送、解除可能額 | `Ledger::rollback→commit→bind` | 元の期限と予約台帳 | 不明原本の再署名不可 | `legacy_original_is_protected_without_inventing_a_new_signing_turn` 旧原本を保護 | `8b22eee25469` 実装確認 |
| `0012/3.6/再編再開` | 同上 | 選択点、IBD状態、消費・解除索引 | `restore→recheck→check_carrier` | 確定分だけ再開 | 誤った受領確認不可 | `private_stage_survives_interruption_and_only_exact_image_can_be_acknowledged` staging維持 | `8b22eee25469` 実装確認 |
| `0012/4/一回消費` | 全契約 | slot、quantum、permit、Work、原資、出力 | `FastExecBound→moe3_award` | 同じ受賞差分 | 部分額・ゼロでも再利用不可 | `first_exec_debit_survives_g14_replay_and_cannot_refund_ordinary_allocation` 元枠を維持 | `8b22eee25469` 実装確認 |
| `0012/4/枝変更` | 全契約 | 親・delta・元使用済みキー | `apply_delta_v2→revert_delta_v2` | 枝ごとに元へ戻す | 再送は再払い不可 | `first_exec_replay_only_undo_can_revive_or_delete_a_listing` undoのみ再開 | `8b22eee25469` 実装確認 |
| `0012/5/正規offence` | 元契約 | 確定証拠・本人署名・義務・lot | `settle→collect_roles→RecoveryPlan::open_for_contract` | 署名原本・lot索引・消費票 | 任意の未応答を没収不可 | `verification_can_only_be_collected_for_its_own_offence` 別人を保護 | `8b22eee25469` 実装確認 |
| `0012/5/実行環境` | 全網 | 当時のrule・検査位置 | `Qf1TerminalRuling→settle` | 元claim・決定block | 高速・独自・公式のみで免責や処分なし | `shared_disclosure_judge_requires_an_authenticated_contradiction_in_the_original_window` 客観的不一致だけ | `8b22eee25469` 実装確認 |
| `0012/5/旧割合` | 旧契約・発効前 | 原受付と拘束、実減額S | `claim_split→CourtSplit::Legacy49` | 元版、既回収順を再読 | 旧累積の49％、差額burn | `court_recovery_binds_individual_lots_and_rounds_across_sources` 旧端数を保持 | `8b22eee25469` 実装確認 |
| `0012/5/発効境界` | 公開未発効 | Mainnet・P2・Courtと責任profile・同一H | `finder40_fence→bind_court_split` | FINDER40、SERVICE40、PRODUCER40 | 現在DAAで再値付け不可 | `finder40_uses_p2_cut_and_the_original_court_policy` 境界と規則照合 | `8b22eee25469` 実装確認 |
| `0012/5/元の割当` | 共通ROLE V2 | 原受付、契約期限、四つのlot | `bind_service→accounting::audit` | VERSION_V2から配分行を逆引き | 欠落・付替拒否、旧割当は保全 | `finder40_service_marker_requires_original_unexpired_assignment` H前・当日・後 | `aa234e1bbfea` 実装確認 |
| `0012/5/実額配分` | 40版 | 同一offenceの累積S、選出内外 | `CourtSplit::reserve→individual_share` | 支払枠E・初期burn | 合計floor(400S/1000)だけ、残差burn | `finder40_split_two_then_three_binds_one_offence_after_replay` 2＋3で2 | `8b22eee25469` 実装確認 |
| `0012/5/先行性` | 契約別 | 先行commitと公開、提出者、受取先 | `admit_finder→apply_reporter_revealed` | 元のcommit DAAとID・同順位順 | 転載・本人・既知の同一identity除外。別名共謀排除は保証外 | `court_reveals_restore_the_first_commit_and_its_filing_across_reorg` 再編でも一人 | `f464f4beeadd` 実装確認 |
| `0012/5/分割` | 全契約 | 同じplan・元本・残額・sequence | `Offence::collect→CourtSplit::reserve` | 累積実額の差のみ | 未回収、失効枠、廃止資産はS外 | `one_source_two_roles_and_partial_recovery` 分割重複なし | `8b22eee25469` 実装確認 |
| `0012/6/検証保護` | BMR1発効契約 | 登録者・MINING・検証用途 | `subject_to_retirement→Source::retire` | 用途別実元本・既回収額 | 不正者の検証lotも一括burn除外 | `verification_can_only_be_collected_for_its_own_offence` 本人の個別offenceのみ | `8b22eee25469` 実装確認 |
| `0012/6/廃止原資` | 同上 | 実reserve・未確定採掘分・登録・採掘元本 | `retirement_index_key→retire` | 廃止時残額を100％burn | 既得役務・BFT通常5％は別、廃止賞金なし | `retirement_pool_counts_only_actual_cash_at_the_execution_cut` 実額のみ | `8b22eee25469` 実装確認 |
| `0012/7/残高` | 全網 | lot・model・cap・失効・役務の期限 | `check_restored_custody_v1→check_bmr1_recoveries_v1` | 選択UTXOと実減額・元本 | 異モデル転用・未回収払い・期限外不可 | `physical_reservations_follow_journal_and_refuse_missing_or_mispriced_lots` 正逆一致 | `8b22eee25469` 実装確認 |
| `0012/7/不足明細` | 予算適用時 | 対象勘定・必要量・残量 | `palw_bond_budget_admit_v1→hold_admit_v1` | 受付前のview | 不足・過大時停止 | `rfc0016_p4_insufficient_r_refuses_an_escrow_claim_before_acceptance` 受理前拒否 | `8b22eee25469` 実装確認 |
| `0012/8/規則選択` | formula V2採択のみ | 受付DAA、単位・期間・係数・種別 | `validate_palw_bond_formula_v2→bond_formula_v2_applies_at` | 旧claimの時計保持 | 例示値を他網へ転用不可 | `native39_unreduced_collection_forget_preserves_existing_window_and_shadow_clocks` 旧窓維持 | `8b22eee25469` 実装確認 |
| `0012/8/日割権利` | 同上 | q_day×rho、r_day、f_day、各ask | `palw_bond_formula_right_ceilings_v2→palw_bond_formula_reduction_allowed_v2` | r_c、f_c切捨て・R削減許諾 | Fはmin、許諾なしRは全額 | `rho_moves_q_only` rhoの影響範囲 | `8b22eee25469` 実装確認 |
| `0012/8/最大損失` | 同上 | PWU×S×A×λ、f_c×v、R、κ≧1000、種別floor | `palw_bond_formula_weight_part_v2→palw_bond_formula_split_v2` | 重みは切上げ最大、L_coll≧gain | 重みと最低額をrhoで割らない | `native39_unreduced_reward_never_bypasses_model_allocation` 全額を保持 | `8b22eee25469` 実装確認 |
| `0012/8/責任分解` | 同上 | 重み＋権利＋残余penalty＋種別Court・DA費 | `palw_bond_formula_claim_split_v2→bond_formula_liability_v2` | L≧L_coll、種別別予約 | Attemptの一律転用不可 | `native39_unreduced_whole_rewards_preserve_period_caps_and_atomic_failures` 部分適用不可 | `8b22eee25469` 実装確認 |
| `0012/8/利用者資金` | Kernel・NativeFunded | 利用者escrow、L_coll | `palw_kernel_accounting_v2→hold_admit_v1` | right=0、penalty=L_coll | 利用者資産を担保へ算入不可 | `rfc0016_p4_user_escrow_is_never_clipped_by_the_model_budget` clipなし | `8b22eee25469` 実装確認 |
| `0012/8/同時責任` | formula V2 | open＋既存＋告発＋未解決＋新規≦uC | `palw_bond_formula_concurrent_admits_v2→hold_admit_v1` | 解決までclose後も保持 | 他兼任との重複不可 | `the_window_is_shared_and_concurrent_draws_never_pass_the_cap` 上限共有 | `8b22eee25469` 実装確認 |
| `0012/8/期間枠` | 該当presetのみ | QBRF、後続B・未払R、u500、P1一日・旧P0七日 | `bond_formula_recovery_daa_v2→hold_admit_v1` | 網別DAAで受付＋W以降 | 新規検証省略・早期解放不可 | `source_queue_credit_holds_r_and_capital_until_actual_coinbase_plus_w` 支払後まで保持 | `8b22eee25469` 実装確認 |
| `0012/8/責任終端` | 同上 | terminal＋H_L、otherは保持終端とCourt・DA終了の遅い方 | `bond_formula_liability_v2→hold_admit_v1` | 元の期限を復元 | Final・void・licenceだけで短縮不可 | `the_liability_hold_outlives_the_window_and_ends_at_terminal_plus_h_l` 終端＋H_L | `8b22eee25469` 実装確認 |
| `0012/8/削減と報酬` | 事前許諾時のみ | Floor・監査能力、対応する徴収可能損失 | `palw_bond_formula_reduction_allowed_v2→check_rewards` | 元額と権利 | 当選後clip、MWA1流用不可 | `native39_unreduced_reward_never_bypasses_model_allocation` 上限保持 | `8b22eee25469` 実装確認 |
| `0012/8/参加` | rule E | 同じ資本、認証済み責任 | `hold_admit_v1→check_rewards` | 未認証はcredit外 | 分割による上限増加不可 | `many_claims_do_not_multiply_s_m_and_assignments_never_exceed_capital` 元本一回 | `8b22eee25469` 実装確認 |
| `0012/8/RPC` | 分解あり・旧なし | type、mode、各額・hold、total、gain、collectableLoss、capacityRecoveryDaa、rights | `palw_producer_v2→audit_json→rpc/service` | 元予約を読取専用で再構成 | 非提供は空、0と区別 | `the_liability_hold_outlives_the_window_and_ends_at_terminal_plus_h_l` 元時計 | `8b22eee25469` 実装確認 |
| `0012/9/最低額` | 提案 | 100000 BILIと残余合計、未採用 | `公開設定に含めない` | 既契約そのまま | 新規担保や追加賞金なし | 未定義 提案値をテスト基準にしない | 対象外・提案 |
| `0012/10/別責任` | 事後Court | Miner・承認Panel、証拠、lot、上限 | `collect_roles→slash_bond` | 未決保持、別offenceごとのreceipt | 係争時引出し不可 | `timely_post_final_filing_collects_both_retained_lots_once` 両方の実額一度 | `8b22eee25469` 実装確認 |
| `0012/10/帰属` | 有効反証 | 先行証拠と署名、payer | `admit_finder→sweep_reward_reveals` | 支払候補と有罪裁定を分離 | 支払争いで処分取消不可 | `first_disclosure_cannot_be_replaced_or_reused_for_another_case` 別件転用不可 | `8b22eee25469` 実装確認 |
| `0012/10/支払期限` | 元契約 | 決定時計、reveal_until、受取先 | `sweep_reward_reveals→pay_finder` | 未決原額・期限・bounty残高 | 期限後の未獲得分はburn | `restore_preserves_legacy_multi_bond_verdict_and_exact_reveal_deadline` 旧複数bondと元期限 | `f464f4beeadd` 実装確認 |
| `0012/10/生成者` | 後発立証 | Producer元署名、担保、40版適用有無 | `producer_award::open_producer→sweep_reward_reveals` | 既回収・予約・決済票 | 受取先置換と期限変更不可 | `producer_finder40_live_verdict_named_award_or_expiry_replays_once` 満了又は受取一回 | `f464f4beeadd` 実装確認 |
| `0012/10/復元` | restart・IBD・reorg | 決定・資金原本、実減額、増額、burn | `check_restored_custody_v1→check_restored_reporter_payments_v1` | 同一差分で裁定と残高をundo | 孤立・現金化後の再支払不可 | `restored_tranches_must_cover_only_post_fence_progress_and_exact_queue` queueと決済票一致 | `f464f4beeadd` 実装確認。[154 立証者の実払](t13-implementation-finish92-handoff.md#handoff154) 8d0bceadb4・5987dbb574・9ce2f1e783・c339c3fea5、支払窓の消滅は実削除とcoinbaseまで照合 |
| `0012/10.1/責任認可` | 新profile | network・規則、claim・exec、model・profile、draw、scope、承認鍵と所有鍵 | `qf1::approve→duty_exposure` | outpoint・lot・上限・期限 | 承認時の正当な引受け必須 | `optional_supplier_hold_must_match_the_original_consent` 本人consent照合 | `8b22eee25469` 実装確認 |
| `0012/10.1/元本` | 同上 | 選択親の所有、用途、先約・残高 | `qf1::approve→collect_roles` | 責任元本の索引 | 現在payee逆引き、TB1PAY01単独不可 | `p2_combined_source_holds_exact_positions_and_releases_without_touching_an_older_owner` 別lot保持 | `8b22eee25469` 実装確認 |
| `0012/10.1/旧責任` | 旧claim | 元の署名範囲のみ | `settle→collect_roles` | Miner個別裁定を維持 | 他者・他claimに遡及不可 | `restore_preserves_legacy_multi_bond_verdict_and_exact_reveal_deadline` 原義務を維持 | `f464f4beeadd` 実装確認 |
| `0012/11/署名範囲` | 全版 | 元rule hash・世代・期限・署名・offence | `fold_terminal_court→settle` | 当時の署名と客観的関係 | 高速化・更新・却下のみの没収不可 | `restored_suspension_requires_the_original_verdict_and_signed_role` 署名検査 | `8b22eee25469` 実装確認 |
| `0012/11/停止と廃止` | 全版 | BFT更新・停止・廃止の別決議 | `subject_to_retirement→Source::retire` | 用途別原資を分離 | 更新だけで全額burn不可 | `closes_real_reserve_preserving_vested_assets` 既得保全 | `8b22eee25469` 実装確認 |
| `0012/11/Final後` | 事後Court | Miner・Panel別責任、時限内係争 | `schedule_final_release→release` | 未解放lot、裁定後実回収 | Final・受賞で早期解放不可 | `contested_expiry_retains_the_lot_and_other_releases_continue` 他責任は独立 | `8b22eee25469` 実装確認 |
| `0012/11/operator停止` | 同上 | 虚偽計算・承認、決定block、Claim、署名役割と元operator | `settle→mining_suspended→check_suspensions` | 停止IDは裁定ごとにundo | 同一鍵別Bondも拒否、他事件存続、実人追跡外 | `restored_suspension_requires_the_original_verdict_and_signed_role` 孤立停止拒否 | `8b22eee25469` 実装確認 |
| `0012/11/供給者` | 同上 | 不提出と計算違反の別判定 | `settle_supplier→collect_roles` | 元供給契約を保持 | 供給違反だけで採掘停止不可 | `optional_supplier_hold_must_match_the_original_consent` 署名者限定 | `8b22eee25469` 実装確認 |
| `0012/GC2/版` | 隔離・公開未発効 | 新規登録時の版、旧契約保全 | `gc2::registration→claim_split` | 版・選択枝・期限 | 後から別料率に変更不可 | `finder40_uses_p2_cut_and_the_original_court_policy` 元規則のまま | `8b22eee25469` 実装確認 |
| `0012/GC2/共有元本` | 同上 | live残高から全用途active拘束を引く | `Source::reserve→duty_exposure` | 責任、actor、割当、元本、残額の正逆索引 | 負の空き・利用者資金・予定額・未成熟分不可 | `bmr1_executor_and_panel_duties_use_distinct_lots_of_one_bond` 一資本別lot | `8b22eee25469` 実装確認 |
| `0012/GC2/担当別責任` | 同上 | Work・Subject・各位置・期限・係争・回収・解除 | `qf1_gc2_award_responsibility_lots→collect_position` | 共通PanelとG14・Gate C独立lot | 専用口座不要、Miner責任残存 | `p2_combined_source_holds_exact_positions_and_releases_without_touching_an_older_owner` 位置ごとに照合 | `8b22eee25469` 実装確認 |
| `0012/GC2/署名限定` | 同上 | Miner、G14、Gate Cの個人署名と範囲 | `collect_roles→gc2_signer::collect_position` | 個別offenceと決定根拠 | 誤反証、少数否定、未署名者は対象外 | `gc2_p2_two_signed_positions_collect_once_and_leave_an_unsigned_lot_intact_across_replay` 署名2席のみ | `8b22eee25469` 実装確認 |
| `0012/GC2/資料義務` | 同上 | 元の供給者署名と不履行 | `settle_supplier→collect_roles` | 供給事件を独立記録 | 不供給を計算違反にしない | `optional_supplier_hold_must_match_the_original_consent` 同意者のみ | `8b22eee25469` 実装確認 |
| `0012/GC2/実残額` | 同上 | cap、他責任・告発、元lot、残高 | `Source::collectible→collect_position` | receipt.cap−principal_debitが他責任控除後の不足、lotと元帳で根拠再読 | 同一offence・lotの再徴収不可 | `court_collects_only_the_backed_portion_of_its_lot` 実担保まで | `8b22eee25469` 実装確認 |
| `0012/GC2/一回回収` | 同上 | 原契約ごとの累積額、上限、実回収 | `individual_share→slash_bond→write_consumed_offence` | 決済済みID、debit＝増分枠＋burn | 判決・予定額だけで払い出し不可 | `gc2_p2_two_signed_positions_collect_once_and_leave_an_unsigned_lot_intact_across_replay` 正規枝一回、`gc2_fault_journal_and_restore_keep_the_complete_first_cause` 原因と履歴の欠落拒否 | `e0cf853c0d` 実装確認 |
| `0012/GC2/出力` | 同上 | 実回収枠、原受取先、支払原本 | `pay_finder→check_restored_reporter_payments_v1` | cash・未払queue・既払いを照合 | 手取額の水増し不可、実支出は実動待ち | `restored_tranches_must_cover_only_post_fence_progress_and_exact_queue` 元金と決済一致 | `f464f4beeadd` 実装確認。[154 立証者の実払](t13-implementation-finish92-handoff.md#handoff154) 8d0bceadb4・5987dbb574・9ce2f1e783・c339c3fea5、支払窓の消滅は実削除とcoinbaseまで照合 |
| `0012/GC2/解除` | 同上 | notice終端・適時事件・債務精算、残りlot | `schedule_final_release→release` | 未決を保持、解放済みの再利用拒否 | lockだけの返還不可 | `contested_expiry_retains_the_lot_and_other_releases_continue` 他件独立 | `8b22eee25469` 実装確認 |
| `0012/GC2/立証不能` | T13採択・未発効（GC2CRT03） | 元のresolve・lock、適時未了 | `selected_v3::supply::pending → qf1_material_obligation_open → still_owed` | 現版は既存契約の時限を保全 | 未証明の処分・永久拘束を避ける | `pending_court_keeps_bond_material_and_service_while_public_opening_is_unavailable` 係争保全・`inconclusive_never_releases_an_unrelated_or_unreadable_supplier_obligation` 他責任は継続・`an_omitted_reused_or_foreign_debit_cannot_close_a_bond_batch` 元の回収・`native_award_progress_is_not_a_receipt_for_coinbase_drain` 帰属と支払・`response_pair_replays_by_input_even_at_equal_clocks_and_third_parties_do_not_spend_allowance` 応答の原資別実費 | `efcd7e1420` `86a1a3e983` `db8c28ea8b` `16bd49dba1` `fc42d9c6a8` `8b22eee25469` 実装残。[§12.1](../rfc/0012-bonds-budgets-and-slashing.md#t13-gc2-release)のGC2CRT03の終端と担保の対応付け。[R26 の追補](t13-implementation-finish92-handoff.md#handoff146) 778df5ac7a d1bf954f5e / Studio a104de3。[R26 の147追補](t13-implementation-finish92-handoff.md#handoff147) 369561614c 9770a85aa2 2d824a58ae Studio 5f3cecf ba834ef。[R26 の148追補](t13-implementation-finish92-handoff.md#handoff148) 612b286109 a0fb4ac2b0 7ecd852dae 2b359be260 18d0b4bcb7 Studio 3da2f54 227874c。[R26 の149追補](t13-implementation-finish92-handoff.md#handoff149) 43c4e4af04 e4ae0d1362 4fe1efd95d dd1e1ef8e2 Studio 6150a1d e937aea。[R26 の150追補](t13-implementation-finish92-handoff.md#handoff150) aea3fd519a b90e3d032d 57685ec49a e7697e8d73 8416deb97a 424f12ab72 b9f7bd1897 Studio 7e4cf13 e5afc66。[R26 の151追補](t13-implementation-finish92-handoff.md#handoff151) d15b711144 913dd9001b 959fde2c1f 4600236668 Studio 3e35365。[R26 の152追補](t13-implementation-finish92-handoff.md#handoff152) 5dcef487b5 a28dbc3574 3c340091d8 e15131f3db 0f6009b180 9b375e231f Studio 015731d。[R26 の153追補](t13-implementation-finish92-handoff.md#handoff153) 0a77fce492 9426641c91 6f5736b475 b19b70a93a 4ffa85b400 Studio b68415b dd4edd6。[R26 の154追補](t13-implementation-finish92-handoff.md#handoff154) 720890977d 5987dbb574 9ce2f1e783・c339c3fea5 de14fe256e Studio 84973df。[R26 の155追補](t13-implementation-finish92-handoff.md#handoff155) dc4a417f75 607f843ff3。[R26 の156追補](t13-implementation-finish92-handoff.md#handoff156) 27159fbea6 6c231bd750 a6d1a19984 Studio bc896e5。[R26 の157追補](t13-implementation-finish92-handoff.md#handoff157) 700ac856ad 1c120bffbe。[R26 の158追補](t13-implementation-finish92-handoff.md#handoff158) 7e81106544 f13639631b Studio 95cad5f。[R26 の159追補](t13-implementation-finish92-handoff.md#handoff159) a7b9bfd7f7 復元55391811f5 Studio 3ab0b9d。[R26 の160追補](t13-implementation-finish92-handoff.md#handoff160) 99f104164d 復元9a7836a2a2 Studio 85cf2c8。[R26 の161追補](t13-implementation-finish92-handoff.md#handoff161) 2ad183a429 baa89a000c ed32a225f9（復元 477f34e917 a3b99c7956 84193b6da2）。[R26 の162追補](t13-implementation-finish92-handoff.md#handoff162) 4d49f0529b 3c861e0831。[R26 の163追補](t13-implementation-finish92-handoff.md#handoff163) 9e14ed3b05 35dad3e0aa 24cf4ecbba e6c02d3fdd Studio 1f4e610。[R26 の164追補](t13-implementation-finish92-handoff.md#handoff164) 630116b3a9（回帰）。[R26 の165追補](t13-implementation-finish92-handoff.md#handoff165) e85afb05af a1131f3cb2。[R26 の167追補](t13-implementation-finish92-handoff.md#handoff167) b4a564f73f。[R26 の168追補](t13-implementation-finish92-handoff.md#handoff168) 44cac30e9c。[R26 の169追補](t13-implementation-finish92-handoff.md#handoff169) d03b8511ea fb1308b777。[R26 の170追補](t13-implementation-finish92-handoff.md#handoff170) 44cb948785。[R26 の171追補](t13-implementation-finish92-handoff.md#handoff171) cf5648729c。[R26 の172追補](t13-implementation-finish92-handoff.md#handoff172) 98868d84e9。[R26 の173追補](t13-implementation-finish92-handoff.md#handoff173) 8afdd56d95。[R26 の174追補](t13-implementation-finish92-handoff.md#handoff174) 5b7ec026fb。[R26 の175追補](t13-implementation-finish92-handoff.md#handoff175) 9ebc83e2be。[R26 の176追補](t13-implementation-finish92-handoff.md#handoff176) e01ac3e765。[R26 の177追補](t13-implementation-finish92-handoff.md#handoff177) 1b3db294e8。[R26 の178追補](t13-implementation-finish92-handoff.md#handoff178) e1d5175355。[R26 の179追補](t13-implementation-finish92-handoff.md#handoff179) ec14545529。[R26 の180追補](t13-implementation-finish92-handoff.md#handoff180) b0a04c3788。[R26 の181追補](t13-implementation-finish92-handoff.md#handoff181) 9cb8ed4249。[R26 の182追補](t13-implementation-finish92-handoff.md#handoff182) fef882411b。[R26 の183追補](t13-implementation-finish92-handoff.md#handoff183) a4791e23b4。[R26 の184追補](t13-implementation-finish92-handoff.md#handoff184) 1dde2edefe。[R26 の185追補](t13-implementation-finish92-handoff.md#handoff185) ecfed8e311 ef433f15b2。[R26 の186追補](t13-implementation-finish92-handoff.md#handoff186) bbd86108ff。[R26 の187追補](t13-implementation-finish92-handoff.md#handoff187) 6f976a2bf5。[R26 の188追補](t13-implementation-finish92-handoff.md#handoff188) 17b14682c6。[R26 の189追補](t13-implementation-finish92-handoff.md#handoff189) d0de6e2372。[R26 の190追補](t13-implementation-finish92-handoff.md#handoff190) 6972e79566。[R26 の191追補](t13-implementation-finish92-handoff.md#handoff191) 240dabf3ae。[R26 の192追補](t13-implementation-finish92-handoff.md#handoff192) 82ca7c9e36。[R26 の193追補](t13-implementation-finish92-handoff.md#handoff193) 2d748c7c7b。[R26 の194追補](t13-implementation-finish92-handoff.md#handoff194) feffb2ebcf。[R26 の195追補](t13-implementation-finish92-handoff.md#handoff195) 25505514fd。[R26 の196追補](t13-implementation-finish92-handoff.md#handoff196) aaf9cfe0a9。[R26 の197追補](t13-implementation-finish92-handoff.md#handoff197) 7fc26fed55。[R26 の198追補](t13-implementation-finish92-handoff.md#handoff198) d0036e25e3。[R26 の199追補](t13-implementation-finish92-handoff.md#handoff199) d0036e25e3。[R26 の200追補](t13-implementation-finish92-handoff.md#handoff200) 69f517d801。[R26 の201追補](t13-implementation-finish92-handoff.md#handoff201) 0f33e52f00。[R26 の202追補](t13-implementation-finish92-handoff.md#handoff202) a21c074294。[R26 の203追補](t13-implementation-finish92-handoff.md#handoff203) 151c235ec5。[R26 の204追補](t13-implementation-finish92-handoff.md#handoff204) 1226d6571b。[R26 の205追補](t13-implementation-finish92-handoff.md#handoff205) 473462b55a。[R26 の207追補](t13-implementation-finish92-handoff.md#handoff207) 38759e2848。[R26 の208追補](t13-implementation-finish92-handoff.md#handoff208) 6897429e45。[R26 の209追補](t13-implementation-finish92-handoff.md#handoff209) d5a40ebe78。[R26 の210追補](t13-implementation-finish92-handoff.md#handoff210) 16e5969955。[R26 の211追補](t13-implementation-finish92-handoff.md#handoff211) 3feff006bd。[R26 の212追補](t13-implementation-finish92-handoff.md#handoff212) 407b2cb259。[R26 の213追補](t13-implementation-finish92-handoff.md#handoff213) e2f9c39f21。[R26 の214追補](t13-implementation-finish92-handoff.md#handoff214) bb1442c7d9。[R26 の215追補](t13-implementation-finish92-handoff.md#handoff215) 4a2014195b。[R26 の216追補](t13-implementation-finish92-handoff.md#handoff216) d8a0823966。[R26 の217追補](t13-implementation-finish92-handoff.md#handoff217) d546608825。[R26 の218追補](t13-implementation-finish92-handoff.md#handoff218) bd392b1abb。[R26 の219追補](t13-implementation-finish92-handoff.md#handoff219) 82a0b7a98a。[R26 の220追補](t13-implementation-finish92-handoff.md#handoff220) c22b5b5c1c。[R26 の221追補](t13-implementation-finish92-handoff.md#handoff221) 18183cbec0。[R26 の222追補](t13-implementation-finish92-handoff.md#handoff222) 54d83dbf22。[R26 の223追補](t13-implementation-finish92-handoff.md#handoff223) 621a3731b4 |
| `0012/GC2/抑止条件` | 経済評価 | G＋C−p(S−R_return)−他費用、失権分はG外 | `CourtSplit::reserve→実額S` | 外部利益の限度・実測pは別評価 | p_min×0.60S＞G_max＋C、別名還流0を仮定しない | `finder40_split_two_then_three_binds_one_offence_after_replay` 1.5、8、30％なら＋0.06、均衡31.25％ | `8b22eee25469` 実装確認・算術例のみ、公開安全性の判定外 |
| `0012/GC2/役務費` | 共通Panel | 登録時quote、G14・Gate C区分、実施・失敗・受取先 | `check_rewards→minimal_review_fee` | 事前escrowと支払・返金索引 | YESだけの賞金なし、MOE3配分不変 | `empty_slots_never_claim_money_and_fixed_index_is_one_use` 空席に支払わない | `8b22eee25469` 実装確認 |
| `0012/最小/実役務` | 最小GC2 | 元担当・実施・供給・反証、元解放時計 | `open_native_supply_window→collect_roles` | 署名者・元期限、未決担保 | 同じ余力の二重予約不可 | `pending_court_keeps_bond_material_and_service_while_public_opening_is_unavailable` 供給不足中の保全 | `8b22eee25469` 実装確認 |
| `0012/共通ROLE/解除条件` | V2新規だけ | 割当四席、本人・lot・役務と証拠の両期限 | `release_v2::verify_seat→release_amount` | 割当と元回収・係争を照合 | 未履行・未決なら該当席保持 | `common_role_retained_prefix_expiry_and_replay` 元期限・世代維持 | `8b22eee25469` 実装確認 |
| `0012/共通ROLE/残額` | 同上 | 当初責任額−当該席実回収、未消込 | `release_amount→release_service_seat` | 対象参照・役務残高・原資予約・期限索引 | 既回収再控除不可、他責任保護 | `common_role_release_v2_keeps_the_original_recovery_and_never_debits_twice` 全回収後も二重減算なし | `8b22eee25469` 実装確認 |
| `0012/共通ROLE/可逆性` | 同上 | 選択枝、版、元lot・決済・登録DAA | `finish_delta→validate_restored_state` | 原契約と署名journal保持、差分復元 | 欠落、重複、旧割当の遡及解除不可 | `finder40_service_marker_requires_original_unexpired_assignment` 元の配分版を再読 | `aa234e1bbfea` 実装確認 |
| `0012/独立回/兼用拒否` | 隔離版2未発効 | 元親の所有・成熟・未使用と候補内支出・先行拘束 | `check_carrier→ownership::check_free→check_spent` | Original・検証費の索引を全件照合 | 履歴解放による支払済・成否不明再利用不可 | `independent_round_fee_race_and_underfunded_sibling_leave_no_partial_account` 兄弟原子的拒否 | `8b22eee25469` 実装確認 |
| `0012/独立回/時計` | 同上 | 元受付後かつ元窓末尾を超過、検証費は記録解放点より後 | `ownership::later_lock→check_original` | 異起点は経過時間に正規化 | 同時点の再拘束不可 | `independent_round_released_fee_cross_use_needs_exact_balance_and_prior_release` 同額・同一人・先行解除 | `8b22eee25469` 実装確認 |
| `0012/独立回/履歴順序と拘束` | 同上 | 再拘束、所有者、正規入力、残額、元支払 | `check_original→check_review` | 旧Jobで現拘束を消さず索引再読 | 物理順・ID順で判定を変えない | `independent_round_released_fee_reopens_in_both_id_orders_and_after_cold_read` 両順序とcold再開 | `8b22eee25469` 実装確認 |
| `0012/ADR/原資の分離` | 全契約 | 元本、役務料、投資家資産、未発行枠 | `Source::collectible→Offence::collect` | 同じ決定と資金の対を検査 | 名目stakeのみでの罰や共通財布化不可 | `closes_real_reserve_preserving_vested_assets` 既得を維持 | `8b22eee25469` 実装確認 |
| `0012/ADR/原子的な資産保護` | Mainnet初回未発効 | 初回枠、Job・payer・入力、原署名と再開先 | `job_resources::acquire→commit→recheck→restore` | 親変更・移管・別ホスト確認 | 未確定分を解放、署名分を保全 | `drop_before_commit_restores_all_inputs_and_only_committed_jobs_resume` commit前後を区別 | `8b22eee25469` 実装確認 |

再照合対象は `0012/2/共用見積`、`0012/3.5/測定点`、`0012/GC2/立証不能`。公開実値待ち、実装の未確定、実走の未確認は独立の判定とする。

## 初回登録の実観測と再開

`a801e14285` の通常常駐経路 [JobSource](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs.rs) から [measurement](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs/measurement.rs) へ、初代の有効な開設A・提案・決定と実際の選択親、Blue、DAA、epoch、役務、受付時計と排他上限を渡す。候補は採択済みモデルと同じ原決定に限定する。価格・受付、carrier見積、配送・共有資源の待ちをdebugで区別。予約と署名処理の後に `preparedAtOpening` 又は `preparedAfterOpening` を記録する。受付前に止まった場合の権利や支払をログから作らない。

`selected_offer_ready` が保持中のJobを再確認した時は、通常枠の利用を含め実際の登録内容と報酬予約、選択枝の現点を照合し、debugに `stage=accepted` とJの受理block・DAA・Blueを記録する。別枝への切替時は同じofferであっても、同じ開設・親・予約が残るか再読する。初回の判定では同じ会期の同じモデルについて対象全workerの受付窓と見送り理由を時系列で突合する。開設後の観測だけから、それ以前の最初の機会を断定しない。観測前の空白、署名後の停止や未再照会、端末の表示未接続は未確認として扱う。RPCのPを参照blockだけで補わない。

## §12.2の独立再計算

`2415951bca`・`5830791756` の [集計処理](../../scripts/ops/t13_court_economics.py) と[入力例・回帰](../../scripts/ops/test_t13_court_economics.py)は `GC2CRT03` 専用。実行担当は事前公表した計画の原本とSHA256、全標本の原本を固定する。

```sh
python3 scripts/ops/t13_court_economics.py PLAN.json PINNED_SHA256 OBSERVATIONS.json
python3 scripts/ops/t13_court_economics.py PLAN.json PINNED_SHA256 OBSERVATIONS.json REVIEW_A.json REVIEW_B.json
```

初回は `HOLD` で計画・観測・結果の3つのdigestを出す。各審査者が同じ入力から独立計算し、actor、independentlyRecomputed、3つのdigestを記録する。計画の支配関係を推移的に統合し、役務・開発・参加連合と審査者の重複を除外する。違反・役割・連合・資源の4軸から区分数Dを決め、各通貨で同じ格子を使う。各100件以上で期限、実回収、帰属等の一つでも欠ける標本は失敗。標本そのものの欠落、重複、未確定上限は保留。片側下限の整数ppmと純損益の厳密な正の余裕を照合する。

二者の一致時も最大で `MATCHED_ARITHMETIC_ONLY`。実支配、標本の独立性、利益上限の網羅、原本と審査者の真正性は別途証跡が必要。公開承認、実回収、§12.1の解除処理はこの算術で代替できない。

## 2026-12-29　選択された回収と出力の再照合

`86a1a3e983` の [回収](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/recovery.rs) は、既存の有償反証、BMR1とP2の役割別控除、元の違反と立証者への帰属、burnを選択時と復元時に照合する。`gc2_court_collections_v3` で実控除、[支払](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/payment.rs) の `gc2_court_award_payments_v3` で分割額と支払状況を再読する。未収録、待機、出力確認、保持期限後の証跡不足を分ける。撤回時は同一の原本を再読し、履歴不足を再支払の許可に使わない。

[先頭検査](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/escrow.rs) の `check_gc2_court_start_v3` は既に登録されたServiceの原資と見積を検査する。現行の単独入力とお釣りから双方署名の開始原本や専用原資は得られない。元の違反別に `check_gc2_court_failure_batch_v3` が回収の欠落・再利用を拒否する。全額拘束、独立役務費の支払・返還、債権の移記、各原資との一括保存を接続するまでは立証不能の行を実装残とする。

## §12.1の終端明細と復元

`2d8a591374`・`193cf549af`・`3bc83e2204` では[原資別の精算](../../consensus/core/src/palw_gc2/court_v3/settlement.rs)と[選択履歴の再照合](../../consensus/core/src/palw_gc2/court_v3/settlement/history.rs)を追加した。元の全原資、失敗時の処分計画、公開起点・証明書・期限、元本の既払と既burn、成立済みの実回収、既存債務が入力。未発行枠を返還し、発行済み成功対価、役務債権、本人返還、継続する拘束を区別する。公開失敗後に時計がlockを越えても先の失敗区分を維持する。

`history::Index::apply` は再導出した一括明細を全件比較してから使用済みIDを反映する。`undo` は同じ受理位置と直近の全明細を要求し、`restore` は選択履歴に対する欠落と余分な記録を拒否する。回帰は `selected_failure_restores_all_sources_or_none_and_undo_requires_the_same_branch` と `unresolved_lot_preserves_other_obligations_until_the_original_lock`。

`0012/GC2/立証不能` は実装残。失敗区分だけで未決lotを解放できない。期限内の成立事実と実原資・専用債権を選択台帳から供給し、実際の会計・予約・使用済みIDと同じ差分に保存し、両IBDで再読する接続が必要。

### GC2CRT03の選択原資と未決権利

`937992f3b3`・`899d657703` の [選択原本](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3.rs) と [原資別の照合](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/liability.rs) で、実EXECの予約、署名者、選択上の不成功と未決資金を保持する。`gc2_court_pending_v3` は原資ごとの未決を返し、`check_gc2_court_failure_batch_v3` は精算候補を照合する。未払と実支払を分け、旧分割料金や成功対価から立替を作らない。[復元](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/replay.rs)は選択原本と子差分を再照合する。担当者の供給原本、専用全額拘束と受取先、検査実費・既払、実支出と解放の同時確定が残る。立証不能の行は実装残を維持する。

### 2026-12-29　立証不能と実際の供給費

`db8c28ea8b` の [選択枝の供給記録](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/supply.rs) は、要求の初回位置、供給者・契約、応答、支払取引と入力を同一の差分に保存する。複数の応答を一緒に支払っても取引ごとに一回だけ計上する。復元・再編では親の未決座標と支払済みの明細を再読する。

`16bd49dba1`・`fc42d9c6a8` の [期限と残る義務](../../consensus/core/src/palw_state_v2/qf1_terminal_court.rs) は、公開上限と各原期限を実際のRateClockで照合する。lock到達時の有効な応答を先に処理する。未回答が全件とも立証不能の原本と一致したときだけ、この供給に由来する保留理由を除く。他の役務・未決回収・解放期限は維持する。上限から初回公開を推定しない。

[0009の追補](t13-recovery-closure-0009.md)と同じGC2CRT03の未発効経路。実施済みの供給原本を読み取れる範囲を拡張した。専用の初回公開、署名済みlease、先頭の全額と各受取人への実精算・解放を同じ差分にする入口が残る。実装残1件、接続待ち2件を維持する。

## 2026-12-29　分割履歴と実返還の境界

`1ecb6895b6` で[分割履歴](t13-recovery-closure-0009.md)の先頭原資、進捗期限、放棄と返還差分を選択親子間で再検算し、署名した条件の旧分割への流用を拒否する。`0012/GC2/立証不能` は実装残。検査に渡す明細が揃っていても、専用の拘束・実支払・返還の原本を認証して同じ選択差分へ記録するまで返還済みにはできない。

### 応答の同意と事件の費用

`acef930879` の[原本照合](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/origin.rs)を[0009の登録・Original・供給者同意](t13-recovery-closure-0009.md)と同じ選択位置で使う。原本や読取容量の不足は再取得・再開に回す。役務の不履行として費用を回収しない。先頭の専用公開・申立の承認・全額拘束と実際の返還は別途必要。

### GC2CRT03で応答に使った実費

`efcd7e1420` の[供給者の原資再生](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/supply/funding.rs)は、応答用G14SUP02の本人・同意・担保と元の2入力を確認する。入力から実釣銭を順に辿り、第三者の支払を分離する。保持期間中は原本文と署名条件を再検査する。申立専用の全額拘束と解放を認証する原本が残るため、`0012/GC2/立証不能` の判定を維持する。

## 初回登録が通常配賦から支出した場合の観測

`9af44044a3` は [選択台帳の予約走査](../../consensus/core/src/palw_bond_budget_v1/first_exec/observations.rs) と [A・P・J表示](../../consensus/core/src/palw_user_status_v1/exec_observation.rs) を接続した。`palw_model_allocation_with_history_v1` はT13新規Genesisの契約について、専用枠と通常枠のどちらが先に登録に使われたかを `measurement.J.budgetSource` の `dedicated` と `ordinary` で区別する。受付済み原本から再計算する読取りで、予算・発行・合意の更新はない。

通常枠を初回と判定する条件は、専用登録なし、Aの実headerと発効条件の一致、予算台帳の作成がA以前、同一の割当と保持方針、選択先端がA＋共通保持幅より前、最小DAAの候補が一意、元の解除索引が存在すること。登録時の期と金額、支払bond、元のモデル、実slot又はFastJob原本、受理順を照合する。FastJobがEXECへ移った後も受付時点を使う。closeやforgetの後も共通保持窓内の予約を含める。再編・再起動・両IBDでは同じ選択枝の予約を一巡して読み直す。

保持窓境界、同DAAで複数の先行候補、先行するAttempt・Rider、失われた原本や解除索引でJを補わず、`registrationReason` を残す。AとJが同DAAで別ブロックならBlue scoreを照合する。採択後初めて準備できた点Pは、J・見積anchor・共同Readyから推定しない。各入口の準備記録と当時の実行条件が必要。`0012/3.5/測定点` は接続待ちを継続する。

## 採択直後の予算と最初の準備点

`d9265b8462` で、モデルを一つ指定した新規Genesis契約の `ModelAllocation` 照会を、[選択履歴の状態取得](../../consensus/src/pipeline/virtual_processor/processor/palw_schedule_history_v2.rs)と[採択後の再計算](../../consensus/core/src/palw_user_status_v1/exec_observation/opening.rs)に接続した。Aの位置・原提案・決議・モデルと実ヘッダーを確認する。同じ親を再選択した場合を含め、読取り中に選択世代や取込epochが変わった結果を返さない。過去の状態が未取得の場合に先端の残高で穴埋めしない。

- `measurement.openingBudget` にAのstate root、当時の原資、共同Ready、採掘可否と枠の状態を記録する。Aで既に使用可能なら `additionalBudgetDaa=0`。後から利用可能になった時刻を推定しない。
- Aの直後の子で受理された常駐Jobのうち、Aを署名対象とし、元の候補snapshotをAから再導出できた場合に限り、役務・VSS・受付窓・占有・登録を照合する。すべて一致するとき、最初の準備点PはAの遷移後。受理時の時計は別に記録する。Pの実時間、Aより後の最初の適格窓、推論開始には引き続き各入口の観測が必要。
- `d195564951` は前節の同DAA競合に対応する。共通保持窓内の最小DAAの全候補について、元の予約・受付・実ヘッダーのBlue scoreを照合する。先行する別用途、同一ブロック、同一順位、欠落、照会上限超過ではJを確定しない。一件照会の上限は表示と共通の200件で、合意受付に影響しない。
- 回帰は新規Genesisと従来契約を別々に通す。再編、同DAA別ブロック、読取り直後の保留、欠落、複数回の読出しを含める。両IBDでの実観測と全入口のPは未確認。

### 立証不能の初回と拘束期限を別々に復元する

`10ac78106a`・`c2c9ff3942`・`5466e12263` は[初回の選択状態](../../consensus/core/src/palw_gc2/court_v3/upload/history.rs)と[原資別の差分](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/escrow.rs)を照合する。T_pubで未決だった担保は、後の供給や回収を反映する前に解放しない。Lが別更新なら直前の不成功を再確認し、費目ごとの未決・実払・返還なしも往復で比較する。`0012/GC2/立証不能` は専用の初回公開・申立・全原資の認証と実支出の同時確定待ち。
