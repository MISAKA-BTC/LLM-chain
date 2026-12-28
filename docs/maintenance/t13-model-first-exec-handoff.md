# T13 モデル認可と初回有償EXECの引継ぎ

Codex④。基点 `d277e9f415013638632f2f91f3195e2c21322a43`。専用ブランチ `codex/t13-model-first-exec`。対象は[追加Goal](t13-model-first-exec-goal.md)。統合側の未コミット差分は対象外。

## 変更前の分担と静的な判定

- ④主担当は `palw_bond_budget_v1.rs` の accrue・reserve_claim_v1 と関連する予算計算、`palw_bond_budget_fold_v1.rs` の会計期更新と実加算、`preflight.rs` の Projection、`fast_jobs.rs` の RewardReservation、project_offer、bind、first_exec_resident_ready とその予算回帰（fast_vss/independent_tests の既存fixtureを参照）、`palw_bond_budget_v1/fast_job.rs` の見積・振替、`moe2/settlement.rs` の reserve_budget を担当。追加の観測は palw_user_status_v1 の palw_model_allocation_with_network_v1 で既存予算JSONに認可と共同Readyの結果を付ける箇所に限定する。②の個別Jobの同時予約やworker、①の搬送・市場処理、③の画面は変更しない。
- 認可担当は common_admission と canonical_ccu/genesis の開設・認可検査、配賦担当は first_lead、first_exec の advance_with_limit、plans と専用回帰、復元担当は first_exec/schedule の照合と native_checkpoint_headers_v1 の first_exec_headers_v4 を担当。共通ファイル palw_state_v2.rs と起動設定の変更は現時点で予定していない。
- 既存経路にある署名付き予約、選択親と見積、共有EXECへの移管、BFT採決、初回採掘枠と初回EXECの分離を起点にする。初期調査で原期限前のYESの置換、会計上限での実加算差、復元時の照合範囲を重点確認対象にした。公開値と発効は変更しない。実時間、自然受賞、停止・復旧と全モデルの実動は実証担当が判断する。

## 納品と判定

実装終端は `725fb8b75704eeda2b20e93adf6b9aca5086007f`。Rust 18ファイル、新規回帰17件。文書は直後の引継ぎコミット。専用worktreeは `llmarket-t13-model-first-exec/LLMarket`。前回の[起動統合](t13-mainnet-startup-handoff.md)と `2a807b6ce0` を含む基点を維持した。統合側 `9751949e373f0f4287befc001df9357a5516d4e2` との実装の仮想マージに競合なし。実マージ・pushなし。

[原則](../PRINCIPLES.md)、[RFC](../rfc/README.md)と[同番号のADR](../adr/README.md)に照らした静的照合。各行は上記実装終端での通常経路。設定に応じた有効化と実動は未判定。

| 根拠と担当項目 | 通常経路と保存先 | 境界・復元時に突合するもの |
|---|---|---|
| 0005・0007、B01 | startup_registry → canonical_ccu/genesis の GenesisWorkV1、common_admission の提案・決議・登録と MOE3 開設、verified_model_work | 配布済みモデルと追加を区別。BaseCompatible、係数1.0、artifact、descriptor、認可元ブロック、開設位置を照合。既存市場の移行・再認可では再発行しない。YES後の未登録も原期限内は置換不可。対立票の証拠と既存責任を維持。QF1 は REVIEW_HOLD。 |
| 0007・0012 §§3.1–3.5、B02 | record_opening → plan_with_limit → record_decision / apply_registration → finish_listings。提案ID、ブロック、モデル、世代、排他的期限と予算表5の準備額・直接控除を結合 | NO は同一遷移、失効・停止・競合は予算更新で解放。原本欠落は保留。満枠でも投票・開設可能。開設位置と完全長ID順、部分移管の優先、当期直接額のみ返還、前期・共通分の待機上限、総振替＝純控除＋返還を確認。 |
| 0012 §§3–4、B03 | block_preparation → tick_bond_budget_v1 → accrue_realized → first_exec / first_lead。予算ヘッダーと表5の期・累積・未割当・モデル別履歴、preflight の after_tick | 選択辺ごとの実増分だけを使う。飽和、同一DAA、期飛越、低活動でも先取りしない。通常枠、ブロックと報酬を同時確保するLead、初回EXEC、市場流動性を分離。総重みゼロの旧来の開始条件と担保制限を維持。 |
| 0012・0014、B02・B03 | first_exec_resident_ready → fast_job_window、project_offer → verify_admission → bind → reserve_quoted_exec。表1–3の担保・請求・解放、日次・短期窓、表5の使用履歴 | 常駐役務は該当回の共同Ready、原時計、権限、受付枠を照合。後継準備だけでは利用不可。従来の共通役務は元の計画で判定。見積は読取専用。署名受付時は親と候補の決議・価格・担保を再照合。専用額を分割せず、ブロック単位・Final重みは0、責任額は ceil(1000R/q)。不足・重複では控除しない。 |
| 0013–0016、C01–C05 | fast_jobs::bind_exec → adopt_fast_job_offer_v1。元のofferから実slotへキーを移す。直接EXECは reserve_budget。受賞・支払・POSITIONは既存の契約別台帳 | 受付期・支払元・元期限と窓を保存。通常先行、移管、無受賞解放後も初回権は復活しない。2件目以降は通常配賦。MWA1・提案中の目標時間を発効条件にしない。 |
| 0007・0017、B01・B06 | model_mining_authorized_at_cut、apply_safety、common_role/handover/restart の review_contingency と ledger::Record | 既認可モデルにオンライン投票を要求しない。通常開始失敗時も事前認証済み非常計画と元期限・担保を照合。Mainnetの停止は新規受付を止め、独自の解除を許さない。解除可能な旧契約、恒久廃止、未決義務の元契約による終端を区別。 |
| 0018・0020、B13・C06–C07・D11 | 予算差分190/191のapply_row、check_genesis_work_history、native_checkpoint_headers_v1::first_exec_headers_v4 → exec_state_matches、preflight::inspect_at | 選択先のヘッダー、開設元の初回YESと順位、期限、期、残額、消費履歴を照合。直接の開設行がある場合は保存済み決議を一巡。期限を過ぎて消えた請求を要求せず、保持中の専用請求から永続履歴を照合。順方向の履歴削除と正規undoを区別。保存形式と発効値は不変。 |

## 統合時の注意と未実施の確認

- ①は選択親と実carrier時計、決議・登録・開設順、EXEC移管の単一所有を維持。②は [Job資源予約](t13-job-resources-goal.md) と同じ受理単位で統合し、`VerifiedJobAdmission` の親・決議・登録開始点と見積を保持する。予約を再実行して二重に消費しない。③は `firstExecPool.models` とモデル行の `firstExec` に同じ条件を使う。`fundedSompi` と期限を表示し、`miningAuthorized`・`jointReady`・`budgetReady` を区別する。不明や停止中に受付可能と扱わない。実際の署名・資源・UTXO・枝を再検査する。
- 公開用のGenesis・資産・担保、TIR資料と役務契約、発効点、審査記録は[実値待ち一覧](t13-mainnet-startup-handoff.md)に従う。基点の `mainnet_tir::PINNED` と `startup_protocol::APPROVED` は None。モデル数・価格・期間・枠数を実証用に固定しない。T12の履歴順位の予約範囲と隔離限定値は区別する。実DB操作、署名、資金操作、公開設定・発効・配備なし。
- 実施は呼出元・差分・回帰定義の静的照合、Rust構文読取り、Gitの空白検査のみ。統合後の型検査・ビルド・回帰実行と、実データでの復元時間・容量・自然選出・全モデルの実証は別担当。成功判定は未実施。

## 実証担当の同一会期手順

開始前に[46行の試験台帳](../devnet/verification-46.md)をA01–A13、B01–B15、C01–C07、D01–D11の全件で作成する。各行に会期、固定commit・バイナリ、profile、発効点、実装入口、計測方法、証跡、合否と再開条件を残す。以下は担当観測の補足。別会期の成功を合算しない。

1. B01。契約から全7モデルと有償6モデルの集合を解決し、各モデルの認可元・資料・採掘可否を複数環境で突合。提案中の受付を拒否する。採択と開設が有効なA、初回資金が使える点、最初の適法な準備P、登録受理J、推論開始、Claim、G14、反証終了、Finalを別記する。選択ブロック、親、DAA、Blue、合意時計、実時間を保存。事前満額・先順位競合なし・役務・署名・資源成立ならAから予算待ち0 DAA、準備済み回への追記なし。J確認前に推論しない。
2. B02・B03。同時提案、満枠、部分移管、NO・失効・停止、競合と登録待ち、同一DAAの異なる選択点、通常先行、未使用期越え、最後の受付、低活動からの再開で上表の金額を再計算する。反復見積、署名条件不一致、窓不足、再送、無受賞、次Jobを区別。使用期と翌期末の保護、他モデルの補充と独立進行を確認する。
3. B06。既認可後に全BFT席・投票RPCを停止し、通常開始逸失から事前認証済みの非常計画だけで復帰して同じClaimのFinalまで追う。未認証・期限切れ・二重使用は拒否。MODEL_STOPの前後で新規受付、既存義務と他モデルを分ける。解除は許された旧契約だけで確認する。
4. B13・C06・C07。発効直前・一致・飛越、YES撤回、登録・予約・移管後の分岐、同じ先端への復帰で差分とrootを比較。再起動、空DBと中断再開のPruned IBD、Archival再生、複数GC周期で原本、元期限、総振替、使用済み、残責任・未払・資料・返金を最長保持期まで照合。欠落時に再発行しない。
5. C01–C05。4台で同じFinalから自然受賞とTicket一回消費を突合。複数slot・並行受賞、要求、拘束、成熟、解放、UTXO、決済位置、契約別配分・POSITION・費用・burnを最小単位で追う。孤立報酬・重複請求を排除し、再投資、独立した再開原資、次Jobの無人受理を別判定する。D11は同じ入力・履歴の通常経路で設定差、受付理由、予約、期限、資産差分を比較する。公開再現は別途承認対象。

## 合成例によるGPT API台帳

GPT-6.3 Astra の review / high。各担当が公開可能な合成例を確認し、プレビューと送信SHA256を突合。4件とも completed。入力700、出力7,378（推論1,618を含む）、計8,078。自動適用なし。独立監査と実証は別途。

| 担当 | SHA256 | 入力 | 出力 | 内数の推論 | 採用内容 |
|---|---|---:|---:|---:|---|
| 主担当 | `7cb3c4e670b9b4aca2b7c8eec75da2c0dfc7806a9437562234432a3296155b3c` | 165 | 985 | 294 | 実増分、移管上限、通常先行と巻戻し |
| 認可 | `656c72c0791fd52a03d1d1d692be6571d282ea3e3db477d52a8b55109d87beef` | 174 | 3543 | 386 | 登録待ちの原期限、競合、旧契約 |
| 配賦 | `088c9ae1ca516784e259a726923767cace82c1ec5f8660a9e2d9e9baca4c8f3a` | 170 | 1676 | 599 | 返還込みの振替と加算前残高 |
| 復元 | `91c633243c266c189c1e40da199b980b7bd37a43491464d345bcadf221e02f71` | 191 | 1174 | 339 | 発効境界、有限窓から履歴の照合、枝のundo/redo |

## 回帰索引

`kaspa-consensus-core` の新規定義。すべて未実行。

| 定義 | 回帰名 |
|---|---|
| [fast_job.rs](../../consensus/core/src/palw_bond_budget_v1/fast_job.rs#L294) | `first_exec_fast_job_handoff_across_epoch_keeps_original_bond_and_clocks` |
| [first_exec.rs](../../consensus/core/src/palw_bond_budget_v1/first_exec.rs#L762) | `first_exec_intake_view_separates_current_service_from_protected_money` |
| [planned_tests.rs](../../consensus/core/src/palw_bond_budget_v1/first_exec/planned_tests.rs#L446) | `first_exec_returned_direct_income_cannot_fund_another_transfer_without_new_accrual` |
| [planned_tests.rs](../../consensus/core/src/palw_bond_budget_v1/first_exec/planned_tests.rs#L484) | `first_exec_opening_and_release_validate_the_whole_direct_balance_before_writing` |
| [planned_tests.rs](../../consensus/core/src/palw_bond_budget_v1/first_exec/planned_tests.rs#L518) | `first_exec_configured_slots_preserve_transferred_priority_and_roll_without_redebit` |
| [checkpoint.rs](../../consensus/core/src/palw_bond_budget_v1/first_exec/schedule/checkpoint.rs#L219) | `first_exec_restore_binds_original_proposal_then_partial_rank` |
| [checkpoint.rs](../../consensus/core/src/palw_bond_budget_v1/first_exec/schedule/checkpoint.rs#L247) | `first_exec_restore_requires_one_spend_but_not_an_expired_claim` |
| [checkpoint.rs](../../consensus/core/src/palw_bond_budget_v1/first_exec/schedule/checkpoint.rs#L290) | `first_exec_restore_applies_the_original_ordinary_acceptance_boundary` |
| [checkpoint.rs](../../consensus/core/src/palw_bond_budget_v1/first_exec/schedule/checkpoint.rs#L323) | `first_exec_replay_only_undo_can_revive_or_delete_a_listing` |
| [first_lead.rs](../../consensus/core/src/palw_bond_budget_v1/first_lead.rs#L636) | `first_lead_rechecks_exec_history_and_original_terms_before_writing` |
| [preflight.rs](../../consensus/core/src/palw_bond_budget_v1/preflight.rs#L772) | `first_exec_only_uses_the_realized_increment_on_a_saturated_plateau` |
| [fast_jobs.rs](../../consensus/core/src/palw_state_v2/fast_jobs.rs#L1143) | `signed_first_exec_same_daa_second_offer_needs_ordinary_room_and_replays_once` |
| [fast_jobs.rs](../../consensus/core/src/palw_state_v2/fast_jobs.rs#L1180) | `ordinary_paid_job_cannot_mix_or_revive_an_unused_first_price` |
| [independent_tests.rs](../../consensus/core/src/palw_state_v2/fast_vss/independent_tests.rs#L78) | `first_exec_resident_ready_tracks_the_selected_pair_and_original_intake_cut` |
| [mad2_conflict.rs](../../consensus/core/src/palw_state_v2/tests/mad2_conflict.rs#L540) | `first_exec_active_parent_cannot_recreate_a_missing_pool_at_a_later_boundary` |
| [mad2_conflict.rs](../../consensus/core/src/palw_state_v2/tests/mad2_conflict.rs#L558) | `first_exec_yes_protects_only_its_original_registration_window_without_live_voters` |
| [mad2_conflict.rs](../../consensus/core/src/palw_state_v2/tests/mad2_conflict.rs#L732) | `first_exec_restores_the_first_market_rank_across_conflict_reapproval_and_stop` |

既存・拡張回帰の重点対象。こちらも未実行。

| 定義 | 回帰名 |
|---|---|
| [fast_job.rs](../../consensus/core/src/palw_bond_budget_v1/fast_job.rs#L343) | `changed_fast_offer_quote_never_mutates_or_releases_the_original_reservation` |
| [first_exec.rs](../../consensus/core/src/palw_bond_budget_v1/first_exec.rs#L1049) | `first_exec_partial_before_roll_then_wait_for_tb1_and_expire_once` |
| [planned_tests.rs](../../consensus/core/src/palw_bond_budget_v1/first_exec/planned_tests.rs#L314) | `first_exec_full_preparation_rechecks_the_earliest_queue_when_a_slot_starts` |
| [planned_tests.rs](../../consensus/core/src/palw_bond_budget_v1/first_exec/planned_tests.rs#L295) | `first_exec_same_block_orders_empty_and_partly_transferred_listings_by_full_model_id` |
| [planned_tests.rs](../../consensus/core/src/palw_bond_budget_v1/first_exec/planned_tests.rs#L400) | `first_exec_checkpoint_binds_simultaneous_listings_and_their_gross_transfer` |
| [first_lead.rs](../../consensus/core/src/palw_bond_budget_v1/first_lead.rs#L510) | `genesis_lead_and_new_exec_have_disjoint_histories_and_one_epoch_limit` |
| [first_lead.rs](../../consensus/core/src/palw_bond_budget_v1/first_lead.rs#L713) | `first_transfer_at_zero_ordinary_accrual_and_reorg` |
| [genesis.rs](../../consensus/core/src/palw_state_v2/canonical_ccu/genesis.rs#L459) | `genesis_delta_requires_first_crossing_even_on_a_daa_jump` |
| [genesis.rs](../../consensus/core/src/palw_state_v2/canonical_ccu/genesis.rs#L421) | `native_row_roundtrips_without_granting_a_vote_or_eligibility` |
| [fast_jobs.rs](../../consensus/core/src/palw_state_v2/fast_jobs.rs#L1067) | `unsigned_fast_job_requires_full_ordinary_grant_and_current_epoch` |
| [fast_jobs.rs](../../consensus/core/src/palw_state_v2/fast_jobs.rs#L1119) | `unsigned_fast_job_checks_first_exec_liability_and_shadow_conflicts` |
| [original_anchor.rs](../../consensus/core/src/palw_state_v2/fast_jobs/collection/original_anchor.rs#L114) | `restored_resident_exec_terminal_releases_once_and_reorg_recovers_the_original_hold` |
| [g14_final_tests.rs](../../consensus/core/src/palw_state_v2/qf1_terminal_court/g14_final_tests.rs#L225) | `public_g14_final_without_a_committee_obeys_the_original_court_and_funding_bounds` |
| [mad2_conflict.rs](../../consensus/core/src/palw_state_v2/tests/mad2_conflict.rs#L138) | `autonomous_model_addition_preflight_preserves_genesis_and_yes_without_online_voters` |
| [mad2_conflict.rs](../../consensus/core/src/palw_state_v2/tests/mad2_conflict.rs#L228) | `paid_winner_intake_keeps_the_selected_yes_after_service_plan_and_committee_expiry` |
| [mad2_conflict.rs](../../consensus/core/src/palw_state_v2/tests/mad2_conflict.rs#L310) | `temporary_mining_pause_requires_the_same_live_approval_and_a_reversible_hold` |
| [mad2_conflict.rs](../../consensus/core/src/palw_state_v2/tests/mad2_conflict.rs#L608) | `first_exec_plan_follows_the_selected_proposal_through_vote_and_registration_wait` |
| [mad2_conflict.rs](../../consensus/core/src/palw_state_v2/tests/mad2_conflict.rs#L803) | `first_exec_selected_ledger_funds_and_reverses_mad2_yes_no_and_expiry` |
| [restart.rs](../../consensus/core/src/palw_tb1/common_role/handover/restart.rs#L121) | `contingency_never_extends_old_or_own_deadlines` |
| [restart.rs](../../consensus/core/src/palw_tb1/common_role/handover/restart.rs#L135) | `no_unilateral_recovery_or_overlapping_windows` |
| [restart.rs](../../consensus/core/src/palw_tb1/common_role/handover/restart.rs#L150) | `reorg_can_only_recheck_the_pinned_plan_with_an_unused_shared_key` |
| [palw_user_status_v1.rs](../../consensus/core/src/palw_user_status_v1.rs#L1150) | `first_exec_allocation_view_preserves_unweighted_listings_and_the_original_boundary` |
