# Rust試験が固定するPALWの契約

対象は `5518a9418ce779d194b3eb3363584bb3a2450213`。リポジトリの[宣言索引](../maintenance/index_test_conditions.py)から17,657件を取得し、テスト名・本体・fixtureの六つの論点を抽出した。ここでは旧条件を明示する試験、対になる新規試験と、その試験が認識しているprofileを記す。実行記録、featureを有効にした場合の実行件数、実網の到達証拠はこの静的調査の対象外。

[20件のRFC・ADR対応表](palw-testnet-spec-audit.md)のうち、[04 FOW1](../../docs/rfc/0004-fow1-execution-and-ticket.md)、[06 TB1](../rfc/0006-tb1-randomness-and-release.md)、[07 モデル採用](../rfc/0007-bft-model-admission.md)、[08 G14](../rfc/0008-g14-panel-and-verification.md)、[09 Court](../rfc/0009-court-and-claim-final.md)、[11 合意credit](../rfc/0011-gate-c-and-consensus-credit.md)、[15 DAG](../rfc/0015-dag-blocks-and-settlement.md)、[16 MOE3](../rfc/0016-position-market-and-rewards.md)、[18 履歴・IBD](../rfc/0018-storage-pruning-and-ibd.md)が判定根拠。新規は採用した契約の特定の不変条件、互換は元受理時点の権利・責任・計算の再現、保留は新規受付条件への到達が未確認または別用途の語句である。

## 受付から確認した境界

- 旧ModelOne設定は `validate_palw_model_panel_one_v1` で旧独立Gate Cを明示的な依存にし、`palw_gate_c_governs_v1` は元claimの受理DAAを参照する。旧G14の1席だけを満たしても新FOW1の検証全体を意味しない。旧履歴のない新genesisにもこの旧設定を有効にしてGate Cを外すと設定検証が失敗する。この制約の新規profileへの持ち越しをrelease要件にしない。[設定](../../consensus/core/src/palw_model_panel_one_v1.rs) · [旧credit判定](../../consensus/core/src/palw_rfc0018_v1.rs)
- 共通cut以後のFreePromptCommittedはfold入口で `FreePromptAdmissionClosed`。旧receipt抽選の当選IDを探すfixtureを新規FOW1の受理試験に流用できない。PAV2の旧抽選とowned ticketの選択が残るため、同一claimの新規経路を受付からTicket消費・決済まで同じ対象profileで通すpositive controlが別途必要。[object受付](../../consensus/core/src/palw_state_v2/objects.rs) · [attempt受付](../../consensus/core/src/palw_admission_v2.rs)
- epoch foldのcommon admission分岐はモデル認可を確認し、tier計算より先にuntiered `roll_epoch_v3` を実行する。旧mirror側のみが300‰や旧登録枠を使う。旧v39のtier算出には表示用の値も存在する。表示上の値を現行配分の証拠としない。[配分fold](../../consensus/core/src/palw_bond_budget_fold_v1.rs) · [v39](../../consensus/core/src/palw_native_mining_fold_v39.rs)
- 旧テストにある7名には、registryの旧Probation、2M roomの入力、TB1のshare slot等がある。公開testnetのQwenの3/7とG14の1席は別の観測欄。新規FOW1の受理に5席/3票またはready 7名を一律要求することを示す試験は本調査では確認できなかった。旧ModelOneの設定依存と新FOW1の実受付は異なる。新規経路がすべて接続済みとの結論は出せない。[観測箇所](../../PLANS.md) · [旧経路の調査](palw-testnet-legacy-routes.md)

## 期待値まで照合した試験

| 区分 | テスト宣言・ファイル | 期待値と残す理由 |
| --- | --- | --- |
| 互換 | [palw_model_panel_one_v1.rs](../../consensus/core/src/palw_model_panel_one_v1.rs) · `original_acceptance_controls_panels_across_the_migration` | 元acceptanceのcut前は5席/3票・basis 2、cut以後は1席/1票・basis 1。同じ履歴の両側を固定。 |
| 互換 | [g14_model_panel_one_v1.rs](../../consensus/core/src/palw_state_v2/tests/g14_model_panel_one_v1.rs) · `historical_and_migrated_claims_keep_their_own_geometry_in_the_same_fold` | 同じfold内で元claimのpanel形状を保存。旧契約の再計算と新規割当の分離。 |
| 互換 | [rcore_s3_one_ledger.rs](../../consensus/core/tests/rcore_s3_one_ledger.rs) · `t13_three_of_five_license_and_the_row_vests_only_the_credited_signers` | 旧R-core S-3の5席中3名でライセンス。旧精算rowの受領者は実署名者だけ。 |
| 互換 | [rcore_s3_one_ledger.rs](../../consensus/core/tests/rcore_s3_one_ledger.rs) · `n1_on_the_floor_and_the_8k_row_the_licence_needs_no_top_up_and_five_valids_license` | 旧Floor/8kの5 Validと元予算。精算の再現に必要。 |
| 互換 | [t12_bind_deadlock.rs](../../consensus/src/pipeline/virtual_processor/tests/t12_bind_deadlock.rs) · `t12_bind_deadlock_m0_the_ledger_of_one_floor_claim` | 旧anchor・5席receiptから旧ライセンス。現行TB1のPANEL抽選の検証には使用しない。 |
| 互換 | [panel_room_2m_second_claim_is_refused_while_the_first_is_live.rs](../../consensus/core/tests/panel_room_2m_second_claim_is_refused_while_the_first_is_live.rs) · `at_seven_ready_seats_the_second_2m_claim_is_refused_bound_and_licensed` | 旧2M classのroom上限が1。7席はfixture入力で、同じscenarioは8席でも拒否。新claimに7名必要という条件を検証していない。 |
| 互換 | [panel_room_2m_second_claim_is_refused_while_the_first_is_live.rs](../../consensus/core/tests/panel_room_2m_second_claim_is_refused_while_the_first_is_live.rs) · `at_eight_ready_seats_the_second_2m_claim_is_refused_bound_and_licensed` | 8席でも旧classの同時roomを超えない。7という定数を現行profileに移さない。 |
| 互換 | [tests.rs](../../consensus/core/src/palw_state_v2/tests.rs) · `adr0135_readiness_is_a_possession_proof_and_seven_proofs_move_kimi_to_probation` | 旧registryの7所持証明でKimiがProbationへ遷移。元状態の再生と診断表示を保存。 |
| 互換 | [g14_model_panel_one_v1.rs](../../consensus/core/src/palw_state_v2/tests/g14_model_panel_one_v1.rs) · `single_seat_final_does_not_replace_gate_c` | gate_c_from_daa=101、SecurityCertifiedV1を明示。G14PanelOneでFinalでもweight 0、安全frontier不進行。歴史的な混在profileの期待値。 |
| 互換 | [palw_model_panel_one_v1.rs](../../consensus/core/src/palw_model_panel_one_v1.rs) · `single_seat_migration_cannot_be_armed_without_public_court_and_gate_c` | 旧model_panel_one fenceに必要な依存がなければParams拒否。現行FOW1の新規claimのcredit判定とは別の設定試験。 |
| 互換 | [tests.rs](../../consensus/core/src/palw_rfc0018_v1/tests.rs) · `rfc18_round5_every_tier_needs_security_certified_and_none_is_exempt` | 旧SecurityCertifiedV1 under tier mirror。旧契約の重み・精算条件を再現。ファイル名中のRFC18は旧番号。 |
| 互換 | [tests.rs](../../consensus/core/src/palw_rfc0018_v1/tests.rs) · `rfc18_fences_are_dormant_on_every_preset_and_named_in_the_exhaustive_list` | 名前に反して本文は公開testnet-12の旧Gate C fence=18,400をassertし、mainnet・generic testnet・testnet-12 release v6のNoneを別検証する。 |
| 互換 | [tests.rs](../../consensus/src/pipeline/virtual_processor/tests.rs) · `rfc9_a_v4_receipt_block_is_entitled_split_to_the_executors_payout_and_paid_once` | 旧receipt seedに当たるclaim IDをfixtureで選び、旧V4の受益者と一度払いを検証。実Ticket当選証跡へ加算しない。 |
| 互換 | [tests.rs](../../consensus/src/pipeline/virtual_processor/tests.rs) · `palw_v2_a_quantum_spent_twice_in_one_mergeset_is_paid_once` | 旧receipt抽選を通した同じquantumの重複支出をmergeで一度に限定。既存受領権を保全。 |
| 互換 | [rfc9_redemption_v4.rs](../../consensus/src/pipeline/virtual_processor/tests/rfc9_redemption_v4.rs) · `rfc9_c1_a_builder_other_than_the_miner_redeems_and_the_miner_is_paid_while_offline` | 旧V4 Rig::newで当選IDを作り、代理償還後に元Minerを一度だけ支払う。 |
| 互換 | [tests.rs](../../consensus/core/src/palw_model_tier_v1/tests.rs) · `a_registered_model_is_0_3_from_registration_with_no_review_and_forever` | 旧モデル階層mirrorでRegisteredの300‰を固定。新規MAD2採用の期待値ではない。 |
| 互換 | [model_eligibility_fold_v1.rs](../../consensus/core/src/palw_state_v2/tests/model_eligibility_fold_v1.rs) · `round5_no_model_review_under_the_tier_fence_and_a_registered_model_stays_0_3` | 旧tier fenceで旧審査なしのfoldを再現する。旧状態で確定した権利を遡及変更しない。 |
| 互換 | [tests.rs](../../consensus/core/src/palw_model_tier_v1/tests.rs) · `c_m_is_applied_once_never_0_09` | 旧tierの0.3を二重適用しない算術。現在のuntiered rollを0.3へ変更しない。 |
| 互換 | [tests.rs](../../consensus/core/src/palw_state_v2/tests.rs) · `moe2_native_registration_market_replays_and_reverts_with_the_class` | 旧MOE2登録市場がclassと一緒にreplay・undoされる。保存台帳に残る正規行。 |
| 互換 | [tests.rs](../../consensus/core/src/palw_state_v2/tests.rs) · `moe2_opens_only_new_additional_registrations_in_the_native_delta` | 旧profileの追加登録に限りMOE2市場を開く。MOE3のgenesis市場を禁止する試験ではない。 |
| 互換 | [private_moe2.rs](../../consensus/src/pipeline/virtual_processor/tests/g14_registration_e2e/private_moe2.rs) · `private_moe2_three_process_registration` | private MOE2の3プロセス統合。旧市場のfold検証。公開MOE3の新規採用・実売買とは独立。 |
| 互換 | [palw_cert_duty.rs](../../kaspad/src/palw_cert_duty.rs) · `refreshing_a_replaced_certification_discards_its_old_replay_verdict` | kaspadの旧cert dutyは置換済み認証の古い再実行結果を再利用しない。未決旧責任と再起動時の整合性のため。 |
| 新規 | [current_protocol_config_tests.rs](../../consensus/core/src/config/params/current_protocol_config_tests.rs) · `current_protocol_cut_preserves_history_and_identifies_the_new_rules` | 候補cut前のfork IDは一致し、cut時から異なる。未設定・不正スケジュールと実設定を区別。各新規creditを通した試験ではない。 |
| 新規 | [g14_model_panel_one_v1.rs](../../consensus/core/src/palw_state_v2/tests/g14_model_panel_one_v1.rs) · `post_commit_assignment_and_full_receipt_survive_restore_and_reorg` | commit後の選出・1席の完全receipt・restore/reorg。ModelOne mirrorの局所条件を検証、RFC-0011全経路は未証明。 |
| 新規 | [g14_model_panel_one_v1.rs](../../consensus/core/src/palw_state_v2/tests/g14_model_panel_one_v1.rs) · `full_scope_signature_and_unique_seat_are_mandatory` | 選出1席のfull-scope署名とassignされた本人を検証。 |
| 新規 | [g14_model_panel_one_v1.rs](../../consensus/core/src/palw_state_v2/tests/g14_model_panel_one_v1.rs) · `no_independent_verifier_is_a_nonfraud_outcome_without_legacy_retry` | 独立検証者なしを不正認定せず、旧抽選へfallbackしない。 |
| 新規 | [palw_tb1.rs](../../consensus/core/src/palw_tb1.rs) · `seven_slots_require_five_distinct_consistent_public_points` | TB1の7 share slotから5個の整合した公開点を要求する構成例。Panelの7席/5票と混同しない。 |
| 新規 | [evm_view_owned_tests_v2.rs](../../consensus/core/src/palw_state_v2/evm_view_owned_tests_v2.rs) · `selected_parent_markers_close_only_the_migrating_lines_in_both_views` | 選択親の移行済み市場マーカーに応じて、対象の旧writerを閉じる両view。 |
| 新規 | [moe3.rs](../../consensus/core/src/palw_model_market_v1/moe3.rs) · `quote_matches_reference_grid_and_conserves_assets` | MOE3の実装quoteと参照計算、保存則が一致。旧市場の30%前提を使わない。 |
| 新規 | [tests.rs](../../consensus/core/src/palw_state_v2/tests.rs) · `moe3_source_reservation_is_once_per_selected_block_and_survives_market_refusal` | 選択ブロックごとの一回予約、市場拒否でもsourceを保つ。 |
| 新規 | [moe3_order.rs](../../consensus/core/src/palw_state_v2/moe3_order.rs) · `funded_refund_waits_at_the_cap_then_pays_once_and_reverts` | 満杯時に元買付原資から返金権を保存し、解放後一回払い・undo。 |
| 保留 | [palw_seat_schedule.rs](../../kaspad/src/palw_seat_schedule.rs) · `exactly_one_seat_in_five_defers_a_fresh_claim` | kaspadのローカルseat scheduleの時分割。5席定足数を要求する試験と同列に扱えない。実プロデューサー選出の証跡は別途必要。 |
| 保留 | [palw_panel_var_v1.rs](../../consensus/core/src/palw_panel_var_v1.rs) · `registry_floor_is_not_the_panel_eligibility_gate` | 5は財務fixtureに渡す値。assertは損失上限と必要担保を検証し、7名の登録者や新規受付を検証しない。 |
| 互換 | [moe2.rs](../../consensus/core/src/palw_model_market_v1/moe2.rs) · `signed_legacy_plans_recover_their_original_reward_contract` | 旧版で署名した報酬計画は元契約に復元する。 |
| 互換 | [settlement.rs](../../consensus/core/src/palw_model_market_v1/moe2/settlement.rs) · `pending_legacy_wire_contracts_complete_once_at_their_original_price` | 未決の旧wire契約は元価格のまま一度だけ決済。 |
| 互換 | [moe2.rs](../../consensus/core/src/palw_model_market_v1/moe2.rs) · `worker_plan_applies_to_residual_of_additional_only` | 旧MOE2の追加モデルに限る残余配分。genesisを含むMOE3へこの分岐を移植しない。 |
| 互換 | [settlement.rs](../../consensus/core/src/palw_model_market_v1/moe2/settlement.rs) · `recorded_settlements_unwind_in_order_and_preserve_prior_alias_liquidity` | 旧市場の決済逆順復元で元流動性を保つ。 |
| 互換 | [settlement.rs](../../consensus/core/src/palw_model_market_v1/moe2/settlement.rs) · `settlement_is_atomic_across_dust_order_retries_and_alternate_forks` | 旧MOE2のdust・再試行・分岐で原子性を維持。 |
| 互換 | [tests.rs](../../consensus/core/src/palw_annual_catalog_v1/tests.rs) · `splitting_capital_or_registering_more_models_never_raises_rights_and_0_3_applies_once` | 旧年次catalogの登録モデル係数を一度適用。同じ資本の分割で旧権利を増やさない。 |
| 互換 | [palw_slashing_coverage.rs](../../consensus/core/tests/palw_slashing_coverage.rs) · `three_of_five_collusion_value_at_risk_does_not_yet_cover_max_fraud_gain` | 旧5席中3席によるリスク比較。現行G14の選出数・合格定足数には使用しない。 |
| 互換 | [tfo3_funded_receipt.rs](../../kaspad/tests/tfo3_funded_receipt.rs) · `drawn_approval_unlocks_a_funded_quantum_once` | 旧TFO3の有資金quantumは旧抽選検証者承認後に一度だけ支払われる。旧資金・署名の回帰。 |
| 新規 | [mad2_common_registration.rs](../../consensus/src/pipeline/virtual_processor/tests/mad2_common_registration.rs) · `common_model_registration_creates_one_market_without_measurement` | 共通モデル採用後に市場が一つ作られる。任意測定資料の添付なしでも正規経路を通る。 |
| 新規 | [mad2_common_registration.rs](../../consensus/src/pipeline/virtual_processor/tests/mad2_common_registration.rs) · `common_model_registration_creates_one_market_with_measurement` | 任意資料ありの場合も共通の一意市場作成を通る。 |
| 新規 | [public_prefix_fold_v1.rs](../../consensus/core/src/palw_state_v2/tests/public_prefix_fold_v1.rs) · `prospective_public_job_retention_precedes_the_legacy_fence_and_survives_native_reload` | prospective cutで旧FreePromptCommittedをFreePromptAdmissionClosed(101)として拒否。元profileの再ロードと新規拒否を分離。 |

## 抽出したその他の参照箇所

下表は全17,657宣言の関数名・本体コメント・文字列の静的走査で該当し、上表に掲載していないもの。数字の組やモジュール名が偶然一致する場合がある。保留の行は期待値を判定していない。fixture共有・別関数内の条件、macro展開、間接呼び出しはテキスト走査で網羅できない。共通型 `Moe2AwardReference` への言及だけで旧市場を要求しているとは判定しない。

| 区分 | ファイル・テスト名 | 照合する語・数値 |
| --- | --- | --- |
| 保留 | [consensus_params_id_tests.rs](../../consensus/core/src/config/params/consensus_params_id_tests.rs) · `adr0130_the_exposure_floor_is_hashed_some_only_and_scheduled_like_a_fence` | 5席・3票 |
| 保留 | [model_panel_one_retention_config_tests.rs](../../consensus/core/src/config/params/model_panel_one_retention_config_tests.rs) · `model_panel_one_retention_requires_preceding_route_court_gate_c_and_an_exact_mirror` | 旧Gate C |
| 保留 | [dns_bft_v1.rs](../../consensus/core/src/dns_bft_v1.rs) · `the_floor_halts_rather_than_leaks` | 5席・3票 |
| 保留 | [palw_aggregate_liability_v1.rs](../../consensus/core/src/palw_aggregate_liability_v1.rs) · `a_i5_the_amplification_bound_holds_and_the_lock_never_reaches_zero` | 5席・3票 |
| 保留 | [tests.rs](../../consensus/core/src/palw_annual_catalog_v1/tests.rs) · `a_catalog_naming_absent_models_never_gates_blocks_or_liveness` | 0.3係数 |
| 保留 | [palw_bmr1.rs](../../consensus/core/src/palw_bmr1.rs) · `verification_can_only_be_collected_for_its_own_offence` | 旧Gate C |
| 保留 | [palw_capacity_shadow_v1.rs](../../consensus/core/src/palw_capacity_shadow_v1.rs) · `s_t1_fresh_bonds_hold_the_claim_counts_the_fold_gives` | 5席・3票 |
| 保留 | [palw_economic_compute_v1.rs](../../consensus/core/src/palw_economic_compute_v1.rs) · `adr0131_panel_pay_per_verification_compute_follows_the_job_not_the_draws` | 5席・3票 |
| 保留 | [palw_economic_locus_v1.rs](../../consensus/core/src/palw_economic_locus_v1.rs) · `the_census_quotes_the_values_the_code_actually_holds` | 5席・3票 |
| 保留 | [palw_economic_payout_v1.rs](../../consensus/core/src/palw_economic_payout_v1.rs) · `adr0132_the_panel_share_follows_verification_against_producer_compute_inside_its_bounds` | 7席 |
| 保留 | [palw_economics_ledger_v1.rs](../../consensus/core/src/palw_economics_ledger_v1.rs) · `adr0132_the_actual_rates_are_the_classes_not_the_mixes` | 5席・3票 |
| 保留 | [palw_economics_ledger_v1.rs](../../consensus/core/src/palw_economics_ledger_v1.rs) · `adr0132_no_capable_panel_pays_nothing_and_an_outage_is_a_licence_rate` | 5席・3票 |
| 保留 | [palw_economics_ledger_v1.rs](../../consensus/core/src/palw_economics_ledger_v1.rs) · `adr0132_a_snapshotted_final_is_priced_by_its_snapshot_whatever_the_fences_say` | 5席・3票 |
| 保留 | [palw_fork_authority_v2.rs](../../consensus/core/src/palw_fork_authority_v2.rs) · `pruning_proof_adoption_keeps_the_incumbent_on_an_all_economic_tie` | 5席・3票 |
| 保留 | [palw_fork_authority_v2.rs](../../consensus/core/src/palw_fork_authority_v2.rs) · `strict_win_is_the_strict_comparison_but_a_shallow_tie_goes_to_ghostdag` | 5席・3票 |
| 保留 | [palw_fork_authority_v2.rs](../../consensus/core/src/palw_fork_authority_v2.rs) · `strict_economic_reorg_keeps_the_incumbent_on_an_all_economic_tie` | 5席・3票 |
| 保留 | [palw_fork_choice_rule_e_leaf_v2.rs](../../consensus/core/src/palw_fork_choice_rule_e_leaf_v2.rs) · `rfc18_a_client_reads_gate_c_from_the_window` | 旧Gate C |
| 保留 | [tests.rs](../../consensus/core/src/palw_fork_choice_rule_e_leaf_v3/tests.rs) · `rfc18_r4_below_the_v3_fences_every_encoding_is_unchanged` | 旧Gate C |
| 保留 | [tests.rs](../../consensus/core/src/palw_fork_choice_rule_e_leaf_v3/tests.rs) · `rfc18_r4_an_anchor_verifies_with_the_v3_leaf` | 旧Gate C |
| 保留 | [tests.rs](../../consensus/core/src/palw_fork_choice_rule_e_leaf_v3/tests.rs) · `rfc09_served_opening_uses_the_committed_grammar_and_rejects_tampering` | 旧Gate C |
| 保留 | [palw_fork_choice_rule_e_v1.rs](../../consensus/core/src/palw_fork_choice_rule_e_v1.rs) · `audit_v3_d1_rule_e_frontier_is_still_held_by_an_unrelated_live_claim` | 旧Gate C |
| 保留 | [palw_fp_admission_v3.rs](../../consensus/core/src/palw_fp_admission_v3.rs) · `rfc18_a_receipts_wait_for_security_certification_and_count_from_it` | 旧Gate C |
| 保留 | [palw_fp_admission_v3.rs](../../consensus/core/src/palw_fp_admission_v3.rs) · `gatec_an_accusation_pending_after_certification_suspends_receipts` | 旧Gate C |
| 保留 | [palw_fp_admission_v3.rs](../../consensus/core/src/palw_fp_admission_v3.rs) · `r6_receipt_pause_row_opens_on_accusation_and_dismissal_resumes_the_remaining_window` | 旧Gate C |
| 保留 | [palw_fp_admission_v3.rs](../../consensus/core/src/palw_fp_admission_v3.rs) · `r6_receipt_pause_row_follows_a_reorg` | 旧Gate C |
| 保留 | [palw_fp_admission_v3.rs](../../consensus/core/src/palw_fp_admission_v3.rs) · `r6_receipt_pause_row_is_dropped_on_conviction_and_a_malformed_row_refuses` | 旧Gate C |
| 保留 | [palw_fp_admission_v3.rs](../../consensus/core/src/palw_fp_admission_v3.rs) · `rfc18_a_an_honest_claim_is_certified_and_receipted_before_it_retires` | 旧Gate C |
| 保留 | [palw_fp_admission_v3.rs](../../consensus/core/src/palw_fp_admission_v3.rs) · `rfc18_a_material_is_fetchable_at_the_latest_certification_point` | 旧Gate C |
| 保留 | [palw_kernel_route_v1.rs](../../consensus/core/src/palw_kernel_route_v1.rs) · `case_draw_slot_replaces_only_its_open_assignment_at_the_exclusive_result_boundary` | 旧Gate C |
| 保留 | [tests.rs](../../consensus/core/src/palw_model_eligibility_v1/tests.rs) · `u2_the_fence_needs_gate_c_at_or_below_it` | 旧Gate C |
| 保留 | [moe2.rs](../../consensus/core/src/palw_model_market_v1/moe2.rs) · `canonical_purchase_lp_and_residual` | MOE2 |
| 保留 | [moe2.rs](../../consensus/core/src/palw_model_market_v1/moe2.rs) · `dust_bounds_and_rounding` | MOE2 |
| 保留 | [settlement.rs](../../consensus/core/src/palw_model_market_v1/moe2/settlement.rs) · `anchored_slippage_and_current_price_impact_hold_both_legs_and_worker_reward` | MOE2 |
| 保留 | [settlement.rs](../../consensus/core/src/palw_model_market_v1/moe2/settlement.rs) · `exec_slot_debits_once_and_reconnects_after_the_quote_anchor` | MOE2 |
| 保留 | [reservation.rs](../../consensus/core/src/palw_model_market_v1/moe3/reservation.rs) · `moe3_restores_authenticated_gate_c_plan_from_an_old_source` | 旧Gate C |
| 保留 | [palw_model_panel_one_v1.rs](../../consensus/core/src/palw_model_panel_one_v1.rs) · `dormant_migration_preserves_each_historical_panel` | 5席・3票 |
| 保留 | [palw_model_registry_v1.rs](../../consensus/core/src/palw_model_registry_v1.rs) · `adr0133_a_class_whose_replay_does_not_fit_the_receipt_deadline_is_held_never_active` | 7席 |
| 保留 | [palw_model_registry_v1.rs](../../consensus/core/src/palw_model_registry_v1.rs) · `adr0135_the_profile_is_derived_from_work_alone` | 7席 |
| 保留 | [palw_model_registry_v1.rs](../../consensus/core/src/palw_model_registry_v1.rs) · `v03_v05_a_readiness_hold_keeps_the_probation_and_only_two_bonds_reset_it` | 7席 |
| 保留 | [palw_model_registry_v1.rs](../../consensus/core/src/palw_model_registry_v1.rs) · `adr0132_a_cap_saturated_class_is_not_activated_and_an_active_one_falls_to_a_tenth` | 7席 |
| 保留 | [tests.rs](../../consensus/core/src/palw_model_tier_v1/tests.rs) · `p4_canonical_only_and_unbound_allocations_are_unchanged` | 0.3係数 |
| 保留 | [tests.rs](../../consensus/core/src/palw_model_tier_v1/tests.rs) · `rfcgap_b_tier_arm_record_gate_is_exact_and_the_pinned_list_is_empty` | 旧Gate C |
| 保留 | [palw_native_mining_court_fold_v39.rs](../../consensus/core/src/palw_native_mining_court_fold_v39.rs) · `g14n2_an_open_demand_is_gate_c_pending_and_a_hold_keeps_the_component_material` | 旧Gate C |
| 保留 | [palw_native_mining_court_fold_v39.rs](../../consensus/core/src/palw_native_mining_court_fold_v39.rs) · `mining_demand_finder_payment_uses_the_admission_destination` | 旧Gate C |
| 保留 | [palw_offence_attribution_v1.rs](../../consensus/core/src/palw_offence_attribution_v1.rs) · `a_step_fault_that_reads_a_neighbour_segment_convicts_only_whole_attestations` | 5席・3票 |
| 保留 | [palw_offence_attribution_v1.rs](../../consensus/core/src/palw_offence_attribution_v1.rs) · `the_job_faults_are_attested_by_every_valid` | 5席・3票 |
| 保留 | [palw_optimistic_licence_v2.rs](../../consensus/core/src/palw_optimistic_licence_v2.rs) · `the_full_seat_alone_licenses_and_a_partial_seat_does_not` | 5席・3票 |
| 保留 | [palw_panel_economy_v1.rs](../../consensus/core/src/palw_panel_economy_v1.rs) · `adr0130_the_seat_exposure_floor_on_testnet_11s_numbers` | 5席・3票 |
| 保留 | [tests.rs](../../consensus/core/src/palw_panel_v2/tests.rs) · `the_shipped_panel_tolerates_two_minted_bonds_without_scanning` | 5席・3票 |
| 保留 | [tests.rs](../../consensus/core/src/palw_panel_v2/tests.rs) · `a_class_needs_seat_count_plus_one_distinct_operators` | 5席・3票 |
| 保留 | [tests.rs](../../consensus/core/src/palw_panel_v2/tests.rs) · `t85_the_integer_log_the_key_order_and_the_cap` | 5席・3票 |
| 保留 | [tests.rs](../../consensus/core/src/palw_panel_v2/tests.rs) · `t92_liveness_is_the_lotterys_and_a_95_percent_operator_sits_once` | 5席・3票 |
| 保留 | [tests.rs](../../consensus/core/src/palw_panel_v2/tests.rs) · `t93_nothing_after_the_anchor_moves_the_panel` | 5席・3票 |
| 保留 | [palw_panel_view_v1.rs](../../consensus/core/src/palw_panel_view_v1.rs) · `seat_counts_are_four_different_fields` | 7席 |
| 保留 | [palw_panel_view_v1.rs](../../consensus/core/src/palw_panel_view_v1.rs) · `notify_diff_is_silent_on_the_first_tick_then_names_what_moved` | 7席 |
| 保留 | [palw_positive_assignment_horizon_v2.rs](../../consensus/core/src/palw_positive_assignment_horizon_v2.rs) · `refund_window_starts_after_the_signed_retention_and_last_gate_c_verdict` | 旧Gate C |
| 保留 | [tests.rs](../../consensus/core/src/palw_positive_court_v2/tests.rs) · `passed_private_case_cannot_borrow_native_credit_from_a_colliding_old_claim_id` | 旧Gate C |
| 保留 | [capacity.rs](../../consensus/core/src/palw_rfc0016_v1/capacity.rs) · `the_queue_is_bounded_fair_and_reserves_at_most_one_each` | 5席・3票 |
| 保留 | [attack_tests.rs](../../consensus/core/src/palw_rfc0018_v1/attack_tests.rs) · `rfc18_t0_no_frontier_no_weight_no_settled_anchor_no_reward_from_uncertified_claims` | 旧Gate C |
| 保留 | [attack_tests.rs](../../consensus/core/src/palw_rfc0018_v1/attack_tests.rs) · `rfc18_t0_rule_e_participation_share_is_zero_and_the_honest_side_wins_every_path` | 旧Gate C |
| 保留 | [attack_tests.rs](../../consensus/core/src/palw_rfc0018_v1/attack_tests.rs) · `pruning_progress_holds_unknown_certification_until_the_row_is_restored` | 旧Gate C |
| 保留 | [tests.rs](../../consensus/core/src/palw_rfc0018_v1/tests.rs) · `rfc18_never_collapses_and_fingerprints_are_some_only` | 旧Gate C |
| 保留 | [tests.rs](../../consensus/core/src/palw_rfc0018_v1/tests.rs) · `rfc18_rule_e_v2_needs_rule_e_at_or_below_it_and_the_mirror_must_agree` | 旧Gate C |
| 保留 | [tests.rs](../../consensus/core/src/palw_rfc0018_v1/tests.rs) · `rfc18_gate_c_is_the_identity_below_its_fence_and_on_every_shipped_network` | 旧Gate C |
| 保留 | [tests.rs](../../consensus/core/src/palw_rfc0018_v1/tests.rs) · `rfc18_gate_c_final_is_not_security_certified` | 旧Gate C |
| 保留 | [tests.rs](../../consensus/core/src/palw_rfc0018_v1/tests.rs) · `rfc18_one_rule_for_frontier_and_settlement_and_the_free_prompt_only_case` | 旧Gate C |
| 保留 | [tests.rs](../../consensus/core/src/palw_rfc0018_v1/tests.rs) · `rfc18_frontier_rolls_back_on_conviction_and_pruning_never_passes_a_rollback_target` | 旧Gate C |
| 保留 | [tests.rs](../../consensus/core/src/palw_rfc0018_v1/tests.rs) · `rfc23s1_the_resolved_prefix_skips_only_open_claims_past_their_own_bound_and_is_the_identity_below_the_fence` | 旧Gate C |
| 保留 | [tests.rs](../../consensus/core/src/palw_rfc0018_v1/tests.rs) · `rfc23s1_a_claim_final_only_after_its_bound_earns_no_frontier_credit` | 旧Gate C |
| 保留 | [tests.rs](../../consensus/core/src/palw_rfc0018_v1/tests.rs) · `rfc23s1_a_continuous_hand_over_lags_the_frontier_by_at_most_one_bound` | 旧Gate C |
| 保留 | [tests.rs](../../consensus/core/src/palw_rfc0018_v1/tests.rs) · `rfc23s1_per_cause_steady_state_lag_is_bounded_by_min_hold_and_l_plus_gap` | 旧Gate C |
| 保留 | [tests.rs](../../consensus/core/src/palw_rfc0018_v1/tests.rs) · `rfc18_a_slow_model_a_claim_stops_only_the_shared_frontier_not_model_b_final_certification_or_payment` | 旧Gate C |
| 保留 | [tests.rs](../../consensus/core/src/palw_rfc0018_v1/tests.rs) · `gatec_decouple_gate_c_validates_without_model_eligibility_past_the_fence` | 旧Gate C |
| 保留 | [tests.rs](../../consensus/core/src/palw_rfc0018_v1/tests.rs) · `gatec_decouple_gate_c_needs_the_tier_fence_and_aux_136_and_a_set_eligibility_fence_below_it` | 旧Gate C |
| 保留 | [tests.rs](../../consensus/core/src/palw_rfc0018_v1/tests.rs) · `gatec_decouple_rfc18_record_gate_is_exact_and_well_formed` | 旧Gate C |
| 保留 | [palw_security_certification_fold_v1.rs](../../consensus/core/src/palw_security_certification_fold_v1.rs) · `rfc40_prefix_export_final_reversal_preserves_attestors_while_computation_fraud_charges_them` | 旧Gate C |
| 保留 | [palw_security_certification_fold_v1.rs](../../consensus/core/src/palw_security_certification_fold_v1.rs) · `rfc40_prefix_export_void_does_not_hide_later_computation_attestor_liability` | 旧Gate C |
| 保留 | [palw_security_certification_fold_v1.rs](../../consensus/core/src/palw_security_certification_fold_v1.rs) · `gc_duty_the_node_read_names_drawn_unattested_open_rows_only_past_gate_c` | 旧Gate C |
| 保留 | [palw_security_certification_fold_v1.rs](../../consensus/core/src/palw_security_certification_fold_v1.rs) · `fow1_court_closes_on_the_first_crossing_of_the_retained_original_deadline` | MOE2 |
| 保留 | [palw_security_certification_fold_v1.rs](../../consensus/core/src/palw_security_certification_fold_v1.rs) · `bmr1_fow1_gate_c_lots_follow_the_original_draw_and_prosecution` | 旧Gate C |
| 保留 | [palw_security_certification_v1.rs](../../consensus/core/src/palw_security_certification_v1.rs) · `val_approved_gate_c_policy_is_75_of_41_and_validates` | 旧Gate C |
| 保留 | [palw_segment_resume_v1.rs](../../consensus/core/src/palw_segment_resume_v1.rs) · `a_segment_opening_request_is_not_a_plain_interval_or_a_resume` | 5席・3票 |
| 保留 | [moe3_award.rs](../../consensus/core/src/palw_state_v2/moe3_award.rs) · `ordinary_pq_template_destination_is_bound_to_one_network_and_job` | MOE2 |
| 保留 | [tests.rs](../../consensus/core/src/palw_state_v2/tests.rs) · `p_b3_a_market_waits_for_the_registry_to_admit_its_class_and_a_sell_never_waits` | 7席 |
| 保留 | [tests.rs](../../consensus/core/src/palw_state_v2/tests.rs) · `adr0135_the_inflight_cap_refuses_the_claim_after_the_cap` | 7席 |
| 保留 | [tests.rs](../../consensus/core/src/palw_state_v2/tests.rs) · `adr0135_no_capable_panel_names_the_void_and_kimi_recovers_through_probation` | 7席 |
| 保留 | [tests.rs](../../consensus/core/src/palw_state_v2/tests.rs) · `v03_a_no_capable_panel_claim_retries_at_its_next_anchor_slot_until_the_backstop` | 7席 |
| 保留 | [tests.rs](../../consensus/core/src/palw_state_v2/tests.rs) · `v03_the_re_anchor_reads_the_state_the_draw_read_not_what_the_anchor_block_carries` | 7席 |
| 保留 | [tests.rs](../../consensus/core/src/palw_state_v2/tests.rs) · `adr0135_the_activation_grace_opens_rows_and_takes_proofs_but_steps_nothing_until_it_ends` | 7席 |
| 保留 | [tests.rs](../../consensus/core/src/palw_state_v2/tests.rs) · `adr0135_two_classes_step_in_one_boundary_each_on_its_own_facts` | 7席 |
| 保留 | [tests.rs](../../consensus/core/src/palw_state_v2/tests.rs) · `adr0137_the_panel_room_is_one_pool_and_an_accepted_claim_takes_one_from_it` | 7席 |
| 保留 | [tests.rs](../../consensus/core/src/palw_state_v2/tests.rs) · `adr0137_past_the_fence_the_registry_moves_no_share_seats_no_price_and_the_cap_rule_is_off` | 7席 |
| 保留 | [tests.rs](../../consensus/core/src/palw_state_v2/tests.rs) · `adr0137_past_the_fence_one_verification_budget_gates_claims_and_a_reorg_returns_the_room` | 5席・3票、7席 |
| 保留 | [tests.rs](../../consensus/core/src/palw_state_v2/tests.rs) · `a_class_whose_registrant_holds_every_ready_seat_is_not_admissible_past_the_fence` | 7席 |
| 保留 | [tests.rs](../../consensus/core/src/palw_state_v2/tests.rs) · `a_genesis_class_is_independent_of_everyone_and_the_dormant_fence_moves_no_root` | 7席 |
| 保留 | [tests.rs](../../consensus/core/src/palw_state_v2/tests.rs) · `every_delta_entry_kind_round_trips_through_borsh` | MOE2 |
| 保留 | [tests.rs](../../consensus/core/src/palw_state_v2/tests.rs) · `the_state_root_preimage_is_exactly_the_adr_0043_list` | MOE2 |
| 保留 | [tests.rs](../../consensus/core/src/palw_state_v2/tests.rs) · `f3b_a_held_dissections_verdict_convicts_the_producer_and_no_signer` | 5席・3票 |
| 保留 | [tests.rs](../../consensus/core/src/palw_state_v2/tests.rs) · `moe2_registered_market_settles_a_reserved_fixture_reward` | MOE2 |
| 保留 | [tests.rs](../../consensus/core/src/palw_state_v2/tests.rs) · `a_refused_action_is_a_settlement_and_not_a_fault_of_the_block` | MOE2 |
| 保留 | [bond_maturity_ext_v1.rs](../../consensus/core/src/palw_state_v2/tests/adr0135/admission_independence/bond_maturity_ext_v1.rs) · `a_newcomer_that_decides_the_released_jury_is_not_on_the_matured_one` | 7席 |
| 保留 | [bond_maturity_ext_v1.rs](../../consensus/core/src/palw_state_v2/tests/adr0135/admission_independence/bond_maturity_ext_v1.rs) · `an_immature_bond_takes_no_jury_seat_from_a_mature_one` | 5席・3票 |
| 保留 | [composite_readiness_v1.rs](../../consensus/core/src/palw_state_v2/tests/adr0135/composite_readiness_v1.rs) · `a_composite_reaches_probation_once_k_seats_prove_the_adapter_and_hold_the_parent` | 7席 |
| 保留 | [root_possession_v1.rs](../../consensus/core/src/palw_state_v2/tests/adr0135/root_possession_v1.rs) · `a_line_head_moves_only_to_an_active_seated_class` | 5席・3票、7席 |
| 保留 | [claim_local_rewards_v1.rs](../../consensus/core/src/palw_state_v2/tests/claim_local_rewards_v1.rs) · `rfc23s2_reward_independent_claim_pays_while_dependency_is_held_then_denied` | 旧Gate C |
| 保留 | [claim_local_rewards_v1.rs](../../consensus/core/src/palw_state_v2/tests/claim_local_rewards_v1.rs) · `rfc23s2_reward_preexisting_cohort_keeps_its_released_payment_terms` | 旧Gate C |
| 保留 | [claim_local_rewards_v1.rs](../../consensus/core/src/palw_state_v2/tests/claim_local_rewards_v1.rs) · `rfc23s2_reward_historical_gate_c_preserves_lazy_prefence_and_fail_closed_rules` | 旧Gate C |
| 保留 | [claim_local_v1.rs](../../consensus/core/src/palw_state_v2/tests/claim_local_v1.rs) · `rfc23s2_owner18_actual_current_and_held_retirement_survive_cold_and_undo` | 旧Gate C |
| 保留 | [g14_model_panel_one_retention_v1.rs](../../consensus/core/src/palw_state_v2/tests/g14_model_panel_one_retention_v1.rs) · `delayed_registered_attempt_gets_one_real_signature_approval_and_final` | 5席・3票 |
| 保留 | [g14_model_panel_one_retention_v1.rs](../../consensus/core/src/palw_state_v2/tests/g14_model_panel_one_retention_v1.rs) · `full_admission_class_pin_prevents_a_second_fused_retention_ticket` | 旧Gate C |
| 保留 | [g14_model_panel_one_v1.rs](../../consensus/core/src/palw_state_v2/tests/g14_model_panel_one_v1.rs) · `the_single_scope_approval_authenticates_the_real_seat_signature_and_context` | 5席・3票 |
| 保留 | [vertex_fold_v1.rs](../../consensus/core/src/palw_state_v2/tests/vertex_fold_v1.rs) · `the_licence_is_the_tally` | 5席・3票 |
| 保留 | [vesting_fold_v1.rs](../../consensus/core/src/palw_state_v2/tests/vesting_fold_v1.rs) · `t16_the_budget_is_new_keys_with_the_market_reserve_and_stops_never_skips` | 5席・3票 |
| 保留 | [palw_tir_public_fold_v1.rs](../../consensus/core/src/palw_tir_public_fold_v1.rs) · `g14_full_collusion_one_outside_verifier_convicts_slashes_and_refuses_the_claims_standing` | 旧Gate C |
| 保留 | [palw_tir_shard_v1.rs](../../consensus/core/src/palw_tir_shard_v1.rs) · `a_stored_panel_is_shard_major_and_recognised_by_its_length` | 5席・3票 |
| 保留 | [palw_user_status_v1.rs](../../consensus/core/src/palw_user_status_v1.rs) · `arming_reads_without_any_fence` | 旧Gate C |
| 保留 | [palw_user_views_v1.rs](../../consensus/core/src/palw_user_views_v1.rs) · `fence_schedule_marks_armed_exactly_as_fork_activation_reads_it` | 旧Gate C |
| 保留 | [palw_verification_profile_v1.rs](../../consensus/core/src/palw_verification_profile_v1.rs) · `adr0133_the_profile_is_derived_and_cannot_be_shrunk` | 7席 |
| 保留 | [palw_verification_profile_v1.rs](../../consensus/core/src/palw_verification_profile_v1.rs) · `adr0133_the_profile_grid_is_monotone` | 7席 |
| 保留 | [palw_vertex_v1.rs](../../consensus/core/src/palw_vertex_v1.rs) · `part_iii_reproduces_the_rfc_tables` | 5席・3票 |
| 保留 | [palw_work_target_v1.rs](../../consensus/core/src/palw_work_target_v1.rs) · `adr0137_capacity_overload_leaves_no_room_for_any_class` | 5席・3票 |
| 保留 | [audit_ratio_table.rs](../../consensus/core/tests/audit_ratio_table.rs) · `the_t12_ratio_table` | 5席・3票 |
| 保留 | [dos_l5_6_composite.rs](../../consensus/core/tests/dos_l5_6_composite.rs) · `dos_l5_6_composite_alive_but_palw_stalls` | 5席・3票 |
| 保留 | [g14_close_gates.rs](../../consensus/core/tests/g14_close_gates.rs) · `legacy_route_claim_without_a_g14_path_earns_nothing_past_14000` | 旧Gate C |
| 保留 | [g14_close_gates.rs](../../consensus/core/tests/g14_close_gates.rs) · `certified_and_final_rewards_are_held_until_the_liability_horizon` | 旧Gate C |
| 保留 | [palw_capacity_aggregate_liability.rs](../../consensus/core/tests/palw_capacity_aggregate_liability.rs) · `l_t5b_a_producer_s_forfeiture_burns_its_own_leg_and_the_seats_keep_theirs` | 5席・3票 |
| 保留 | [palw_capacity_aggregate_liability.rs](../../consensus/core/tests/palw_capacity_aggregate_liability.rs) · `l_t4b_a_bound_seat_is_backed_at_the_licence_under_every_step` | 5席・3票 |
| 保留 | [palw_capacity_stage2_q_s.rs](../../consensus/core/tests/palw_capacity_stage2_q_s.rs) · `q_a_credited_claim_waits_for_its_audit_then_finals` | 5席・3票 |
| 保留 | [palw_class_seating_fence.rs](../../consensus/core/tests/palw_class_seating_fence.rs) · `seat_4_enough_seats_and_the_lifecycle_enters_probation_only_with_independent_ones` | 7席 |
| 保留 | [palw_rcore_plus_is_t12_only.rs](../../consensus/core/tests/palw_rcore_plus_is_t12_only.rs) · `validate_refuses_the_fence_without_each_prerequisite` | 5席・3票 |
| 保留 | [palw_t12_g14_17000_arming.rs](../../consensus/core/tests/palw_t12_g14_17000_arming.rs) · `t12_preset_rearmed_at_17400_validates_like_startup` | 旧Gate C |
| 保留 | [palw_tir_shard_fold.rs](../../consensus/core/tests/palw_tir_shard_fold.rs) · `the_draw_seats_each_shard_from_the_bonds_that_proved_it_with_an_outsider_per_shard` | 5席・3票 |
| 保留 | [palw_tir_step_node.rs](../../consensus/core/tests/palw_tir_step_node.rs) · `the_tree_shape_is_the_step_trees` | 5席・3票 |
| 保留 | [palw_tir_step_space.rs](../../consensus/core/tests/palw_tir_step_space.rs) · `the_closed_form_is_the_walk_on_every_program_layout_and_job` | 5席・3票 |
| 保留 | [panel_room_2m_cap_holds_beside_the_short_class.rs](../../consensus/core/tests/panel_room_2m_cap_holds_beside_the_short_class.rs) · `the_genesis_rows_empty_panel_rooms_are_pinned` | 5席・3票、7席 |
| 保留 | [panel_room_2m_licence_keeps_the_claim_owed_until_final.rs](../../consensus/core/tests/panel_room_2m_licence_keeps_the_claim_owed_until_final.rs) · `a_licensed_2m_claim_keeps_the_2m_room_at_zero_until_final` | 7席 |
| 保留 | [panel_room_c7_hold_agrees_with_the_fold_gate.rs](../../consensus/core/tests/panel_room_c7_hold_agrees_with_the_fold_gate.rs) · `the_short_row_at_twelve_ready_seats_the_gate_admits_eight` | 7席 |
| 保留 | [panel_room_held_reason_names_the_window_verdict.rs](../../consensus/core/tests/panel_room_held_reason_names_the_window_verdict.rs) · `the_held_reason_names_window_seats_both_or_recovering` | 7席 |
| 保留 | [positive_assignment_gate_c_v2.rs](../../consensus/core/tests/positive_assignment_gate_c_v2.rs) · `shared_draw_queue_does_not_treat_a_future_or_overfull_row_as_available` | 旧Gate C |
| 保留 | [rcore_f2_lock_redate.rs](../../consensus/core/tests/rcore_f2_lock_redate.rs) · `the_crossing_block_redates_every_long_final_lock_to_max_f_plus_1000_h` | 5席・3票 |
| 保留 | [rcore_s2_staged_reserve.rs](../../consensus/core/tests/rcore_s2_staged_reserve.rs) · `t74_sr1b_flips_at_l_plus_60_and_not_at_l_plus_61` | 5席・3票 |
| 保留 | [rcore_s2_staged_reserve.rs](../../consensus/core/tests/rcore_s2_staged_reserve.rs) · `the_load_refuses_a_staged_record_the_fold_could_not_have_written` | 5席・3票 |
| 保留 | [rfc0010_production_fold.rs](../../consensus/core/tests/rfc0010_production_fold.rs) · `a_legacy_duty_and_a_v3_duty_cannot_spend_the_same_collateral` | 5席・3票 |
| 保留 | [void_after_panel_probe.rs](../../consensus/core/tests/void_after_panel_probe.rs) · `t1_an_unbound_claim_voids_in_its_anchor_block_with_nothing_owed` | 5席・3票 |
| 保留 | [capacity_measurement.rs](../../consensus/src/pipeline/virtual_processor/tests/g14_kernel_route_e2e/canonical/capacity_measurement.rs) · `g14_kernel_capacity_measure` | 旧Gate C |
| 保留 | [cert.rs](../../consensus/src/pipeline/virtual_processor/tests/g14_kernel_route_e2e/canonical/cert.rs) · `g14_adversarial_c_gate_c_with_only_colluders_holding_the_model_is_not_certified` | 旧Gate C |
| 保留 | [cert.rs](../../consensus/src/pipeline/virtual_processor/tests/g14_kernel_route_e2e/canonical/cert.rs) · `g14_cert_panel_one_measure` | 旧Gate C |
| 保留 | [j1.rs](../../consensus/src/pipeline/virtual_processor/tests/g14_kernel_route_e2e/canonical/j1.rs) · `j1_user_journey_text_prompt_to_certified_text_result_on_the_panel_one_kernel_route` | 旧Gate C |
| 保留 | [legacy_shadow.rs](../../consensus/src/pipeline/virtual_processor/tests/g14_kernel_route_e2e/canonical/legacy_shadow.rs) · `g14_legacy_kernel_honest_shadow_measure` | 旧Gate C |
| 保留 | [measurement.rs](../../consensus/src/pipeline/virtual_processor/tests/g14_kernel_route_e2e/canonical/measurement.rs) · `g14_native_panel_measure` | 旧Gate C |
| 保留 | [saturation_measurement.rs](../../consensus/src/pipeline/virtual_processor/tests/g14_kernel_route_e2e/canonical/saturation_measurement.rs) · `g14_kernel_saturation_measure` | 旧Gate C |
| 保留 | [seed.rs](../../consensus/src/pipeline/virtual_processor/tests/g14_kernel_route_e2e/canonical/seed.rs) · `lane_seed_panel_one_seat_is_drawn_after_the_commit_and_a_sybil_covered_lie_is_slashed_by_one_outsider` | 旧Gate C |
| 保留 | [seed.rs](../../consensus/src/pipeline/virtual_processor/tests/g14_kernel_route_e2e/canonical/seed.rs) · `lane_seed_an_unprosecuted_sybil_covered_final_earns_nothing_and_gate_c_failure_alone_does_not_slash` | 旧Gate C |
| 保留 | [vfuzz_bisect.rs](../../consensus/src/pipeline/virtual_processor/tests/g14_kernel_route_e2e/canonical/vfuzz_bisect.rs) · `gc_duty_full_17400_list_real_attempts_anchor_and_a_panel_one_claim_is_seated_final_certified_and_paid` | 旧Gate C |
| 保留 | [gatec_e2e.rs](../../consensus/src/pipeline/virtual_processor/tests/g14_kernel_route_e2e/gatec_e2e.rs) · `gatec_e2e_chain_claim_is_certified_only_by_the_drawn_verifiers` | 旧Gate C |
| 保留 | [gatec_e2e.rs](../../consensus/src/pipeline/virtual_processor/tests/g14_kernel_route_e2e/gatec_e2e.rs) · `gatec_e2e_chain_claim_shortfall_is_not_certified_and_slashes_nobody` | 旧Gate C |
| 保留 | [gatec_e2e.rs](../../consensus/src/pipeline/virtual_processor/tests/g14_kernel_route_e2e/gatec_e2e.rs) · `gatec_duty_e2e_drawn_bonds_find_their_duty_and_the_honest_claim_certifies` | 旧Gate C |
| 保留 | [launch_economy_pruned_wire.rs](../../consensus/src/pipeline/virtual_processor/tests/g14_kernel_route_e2e/launch_economy_pruned_wire.rs) · `stopped_paid_launch_ledger_pruned_wire` | 旧Gate C、MOE2 |
| 保留 | [material_typed_pruned_wire_v1.rs](../../consensus/src/pipeline/virtual_processor/tests/g14_kernel_route_e2e/material_typed_pruned_wire_v1.rs) · `round16_build_validate_pruning_history_with_storage_cap` | MOE2 |
| 保留 | [material_typed_pruned_wire_v1.rs](../../consensus/src/pipeline/virtual_processor/tests/g14_kernel_route_e2e/material_typed_pruned_wire_v1.rs) · `registered_market_pruned_node_catches_up_over_tcp` | MOE2 |
| 保留 | [master.rs](../../consensus/src/pipeline/virtual_processor/tests/g14_kernel_route_e2e/model_conformance/flat_native_v9/funded11/owning39/master.rs) · `g14n2_node_a_forged_mining_claim_is_convicted_after_its_master_final_and_the_honest_one_is_untouched` | 旧Gate C |
| 保留 | [node_e2e.rs](../../consensus/src/pipeline/virtual_processor/tests/g14_kernel_route_e2e/model_conformance/flat_native_v9/funded11/owning39/master/node_e2e.rs) · `rfc02_native39_node_e2e_register_fund_final_gate_c_pnr9_coinbase_spend_reorg_restart` | 旧Gate C |
| 保留 | [family_joint_campaign.rs](../../consensus/src/pipeline/virtual_processor/tests/g14_kernel_route_e2e/model_conformance/flat_native_v9/funded11/owning39/master/node_e2e/family_joint_campaign.rs) · `rfc0012_joint_signed_prefix_family_native39_evm_cold_pruned_import` | 旧Gate C |
| 保留 | [moe2_checkpoint.rs](../../consensus/src/pipeline/virtual_processor/tests/g14_registration_e2e/moe2_checkpoint.rs) · `retained_moe2_award_resource_probe` | MOE2 |
| 保留 | [rule_e_remote_v2.rs](../../consensus/src/pipeline/virtual_processor/tests/hb_fork_choice_probe/finality_consistency/rule_e_remote_v2.rs) · `rfc09_remote_rule_e_gate_c_choice_is_the_full_nodes_and_refuses_missing_or_tampered_evidence` | 旧Gate C |
| 保留 | [rule_e_remote_v2.rs](../../consensus/src/pipeline/virtual_processor/tests/hb_fork_choice_probe/finality_consistency/rule_e_remote_v2.rs) · `rfc09_gate_c_only_zero_credit_split_refuses_a_remote_winner` | 旧Gate C |
| 保留 | [rfc0041_bond_free_bootstrap.rs](../../consensus/src/pipeline/virtual_processor/tests/rfc0041_bond_free_bootstrap.rs) · `rfc0041_production_recovery_pays_then_public_bonds_start_palw` | 旧Gate C |
| 保留 | [t12_bind_deadlock.rs](../../consensus/src/pipeline/virtual_processor/tests/t12_bind_deadlock.rs) · `t12_bind_deadlock_r1_a_producer_at_its_ceiling_cannot_anchor_its_own_claims` | 7席 |
| 保留 | [t12_bind_deadlock.rs](../../consensus/src/pipeline/virtual_processor/tests/t12_bind_deadlock.rs) · `t12_bind_deadlock_f1_past_the_fence_an_at_ceiling_attempt_binds_the_claims_due_at_it` | 7席 |
| 保留 | [t12_bind_deadlock.rs](../../consensus/src/pipeline/virtual_processor/tests/t12_bind_deadlock.rs) · `t12_bind_deadlock_f2_beside_lane_a_only_an_operators_own_at_ceiling_attempt_binds` | 7席 |
| 保留 | [t12_capacity_verify.rs](../../consensus/src/pipeline/virtual_processor/tests/t12_capacity_verify.rs) · `rfc7_vertex_crosses_its_fence_on_a_real_chain_and_licenses_by_tally` | 5席・3票 |
| 保留 | [t46_false_valid_real_claim.rs](../../consensus/src/pipeline/virtual_processor/tests/t46_false_valid_real_claim.rs) · `t46f_after_retirement` | 5席・3票 |
| 保留 | [tb1_fresh_audit.rs](../../consensus/src/pipeline/virtual_processor/tests/tb1_fresh_audit.rs) · `read_registered_arithmetic_control_population` | MOE2 |
| 保留 | [tb1_holder_finality.rs](../../consensus/src/pipeline/virtual_processor/tests/tb1_holder_finality.rs) · `private_moe2_marked_coinbase_requires_a_winning_right_on_normal_acceptance` | MOE2 |
| 保留 | [tb1_holder_finality.rs](../../consensus/src/pipeline/virtual_processor/tests/tb1_holder_finality.rs) · `private_tb1_certified_floor_history` | MOE2 |
| 保留 | [tb1_legacy_genesis_claim.rs](../../consensus/src/pipeline/virtual_processor/tests/tb1_legacy_genesis_claim.rs) · `round16_cold_primary_state_and_suffix_match` | MOE2 |
| 保留 | [tb1_legacy_genesis_claim.rs](../../consensus/src/pipeline/virtual_processor/tests/tb1_legacy_genesis_claim.rs) · `verify_recovery_pruning_snapshot_at_selected_successor` | MOE2 |
| 保留 | [tb1_legacy_genesis_claim.rs](../../consensus/src/pipeline/virtual_processor/tests/tb1_legacy_genesis_claim.rs) · `verify_recovery_snapshot_tip` | MOE2 |
| 保留 | [tb1_legacy_genesis_claim.rs](../../consensus/src/pipeline/virtual_processor/tests/tb1_legacy_genesis_claim.rs) · `export_genesis_claim_suffix` | MOE2 |
| 保留 | [difficulty.rs](../../consensus/src/processes/difficulty.rs) · `the_classification_is_a_pure_function_every_node_computes_alike` | 旧receipt抽選 |
| 保留 | [reindex.rs](../../consensus/src/processes/reachability/reindex.rs) · `test_count_subtrees` | 5席・3票 |
| 保留 | [palw_t12_liveness.rs](../../consensus/tests/palw_t12_liveness.rs) · `no_t12_lane_advances_the_daa_on_its_own` | 旧receipt抽選 |
| 保留 | [mod.rs](../../crypto/txscript/src/opcodes/mod.rs) · `test_op_input_output_count` | 5席・3票 |
| 保留 | [seat_r_tests.rs](../../kaspad/src/palw_panel/seat_r_tests.rs) · `a_partial_seat_replays_outside_c7_and_resumes_on_it_past_seat_r` | 5席・3票 |
| 保留 | [seat_s_tests.rs](../../kaspad/src/palw_panel/seat_s_tests.rs) · `h1_the_floor_family_licenses_the_real_opening_behind_junk_and_a_forged_path` | 5席・3票 |
| 保留 | [seat_s_tests.rs](../../kaspad/src/palw_panel/seat_s_tests.rs) · `l1_a_full_mask_partial_seat_takes_the_full_replay` | 5席・3票 |
| 保留 | [palw_tb1_holder.rs](../../kaspad/src/palw_tb1_holder.rs) · `configured_holder_reopens_both_enrollments_for_the_pinned_genesis` | MOE2 |
| 保留 | [palw_tb1_holder.rs](../../kaspad/src/palw_tb1_holder.rs) · `material_source_requires_matching_panel_genesis_and_exclusive_funding_role` | MOE2 |
| 保留 | [material_retry_tests.rs](../../kaspad/src/palw_tb1_holder/material_retry_tests.rs) · `retry_reopens_on_split_selected_change_and_stops_after_one_spend` | MOE2 |
| 保留 | [material_retry_tests.rs](../../kaspad/src/palw_tb1_holder/material_retry_tests.rs) · `source_only_answers_a_pending_seat_with_its_retained_record` | MOE2 |
| 保留 | [vss_exchange.rs](../../kaspad/src/palw_tb1_holder/vss_exchange.rs) · `four_enrolled_workers_recover_all_dealer_pairs_and_cross_checks` | MOE2 |
| 保留 | [tests.rs](../../kaspad/src/private_integration/protected_claim_factory_v3/tests.rs) · `protected_lifecycle_uses_an_isolated_genesis_and_registers_at_200` | 旧Gate C |
| 保留 | [tb1_bootstrap.rs](../../kaspad/src/private_integration/tb1_bootstrap.rs) · `peers_pin_both_files_and_first_enrollment_is_exclusive` | MOE2 |
| 保留 | [palw_registry.rs](../../misaka/apps/cli/src/palw_registry.rs) · `adr0135_the_registry_renders_its_rows_and_says_when_it_is_dormant` | 7席 |
| 保留 | [palw_user.rs](../../misaka/apps/cli/src/palw_user.rs) · `fences_filter_by_armed_and_list_and_refuses_an_unknown_list` | 旧Gate C |
| 保留 | [palw_user.rs](../../misaka/apps/cli/src/palw_user.rs) · `the_human_claim_view_names_the_clocks_and_certification` | 旧Gate C |
| 保留 | [classes.rs](../../misaka/palw/base0/src/classes.rs) · `the_2m_held_row_asks_possession_past_the_seat_gate_fence` | 7席 |
| 保留 | [classes.rs](../../misaka/palw/base0/src/classes.rs) · `the_seat_gate_fence_does_not_move_a_class_the_panel_already_carries` | 7席 |
| 保留 | [produce.rs](../../misaka/palw/base0/src/produce.rs) · `the_producer_publishes_deterministic_sc02_and_refuses_a_wrong_opening` | 5席・3票 |
| 保留 | [free_prompt_tests.rs](../../misaka/palw/base0/src/qwen25_a16_backend/free_prompt_tests.rs) · `the_backend_commits_the_same_roots_under_every_runtime_profile` | 5席・3票 |
| 保留 | [prefix_cache_serving.rs](../../misaka/palw/base0/src/qwen25_a16_backend/prefix_cache_serving.rs) · `a_batched_decode_step_is_each_sequences_own_step` | 5席・3票 |
| 保留 | [soundness.rs](../../misaka/palw/challenge/tests/soundness.rs) · `ceil_log2_golden` | 5席・3票 |
| 保留 | [soundness.rs](../../misaka/palw/challenge/tests/soundness.rs) · `the_grinding_bound_golden` | 5席・3票 |
| 保留 | [image.rs](../../misaka/palw/derive/src/kinds/image.rs) · `png_structure_ihdr_crcs_zlib_and_filter_bytes` | 5席・3票 |
| 保留 | [serving.rs](../../misaka/palw/gateway/src/serving.rs) · `the_queue_never_holds_more_than_its_cap_and_a_drop_frees_the_place` | 5席・3票 |
| 保留 | [tir_tests.rs](../../misaka/palw/positive-accounting-node/src/tir_tests.rs) · `actual_a1_checked_terminal_reaches_all_consumers_only_with_all_existing_conditions` | 旧Gate C |
| 保留 | [tests.rs](../../misaka/palw/positive-accounting/src/credit/tests.rs) · `positive_pass_does_not_replace_gate_c_or_economic_and_fraud_conditions` | 旧Gate C |
| 保留 | [tests.rs](../../misaka/palw/positive-accounting/src/credit/tests.rs) · `lineage_membership_never_waives_the_admitted_network_or_ruleset_binding` | 旧Gate C |
| 保留 | [tests.rs](../../misaka/palw/positive-accounting/src/fees/tests.rs) · `completing_panel_gets_one_scope_fee_without_mining_or_gate_c_credit` | 旧Gate C |
| 保留 | [independent_credit_graph.rs](../../misaka/palw/positive-accounting/tests/independent_credit_graph.rs) · `the_first_node_over_the_cap_is_not_silently_treated_as_an_approved_leaf` | 7席 |
| 保留 | [independent_credit_graph.rs](../../misaka/palw/positive-accounting/tests/independent_credit_graph.rs) · `a_positive_ready_view_without_an_entitlement_implementation_denies_every_use` | 7席 |
| 保留 | [independent_credit_graph.rs](../../misaka/palw/positive-accounting/tests/independent_credit_graph.rs) · `one_existing_use_never_implies_any_of_the_other_seven_rights` | 7席 |
| 保留 | [independent_credit_graph.rs](../../misaka/palw/positive-accounting/tests/independent_credit_graph.rs) · `paid_worker_payment_and_contract_settlement_cannot_authorize_primary_reward_or_work_credit` | 7席 |
| 保留 | [independent_credit_graph.rs](../../misaka/palw/positive-accounting/tests/independent_credit_graph.rs) · `positive_ready_reuse_rights_do_not_create_paid_work_credit` | 7席 |
| 保留 | [independent_credit_graph.rs](../../misaka/palw/positive-accounting/tests/independent_credit_graph.rs) · `root_receives_the_requested_use_and_all_ancestors_receive_only_dependency_use` | 7席 |
| 保留 | [independent_credit_graph.rs](../../misaka/palw/positive-accounting/tests/independent_credit_graph.rs) · `losing_an_ancestor_dependency_right_denies_a_fresh_read_even_with_other_rights` | 7席、旧Gate C |
| 保留 | [tests.rs](../../misaka/palw/remote/src/l2/tests.rs) · `a_sealed_split_and_an_unbounded_frontier_provenance_veto_stop` | 5席・3票 |
| 保留 | [tests.rs](../../misaka/palw/remote/src/l2/tests.rs) · `rfc09_issuer_and_wire_reader_use_v2_v3_and_bind_the_attested_version` | 旧Gate C |
| 保留 | [l2_rule_e.rs](../../misaka/palw/remote/src/l2_rule_e.rs) · `v2_uses_the_inactive_gate_c_rule_instead_of_an_uncommitted_certification_field` | 旧Gate C |
| 保留 | [miner.rs](../../misaka/palw/remote/src/miner.rs) · `rfc09_v3_miner_never_signs_missing_or_tampered_openings` | 旧Gate C |
| 保留 | [material_reference.rs](../../misaka/palw/remote/src/tb1_exposure/exec_input/material_reference.rs) · `recovers_only_from_the_indexed_accepted_original_after_request_pruning` | MOE2 |
| 保留 | [preflight.rs](../../misaka/palw/sdk/tests/preflight.rs) · `the_chain_conditions_are_shown_as_needed_against_limit_at_a_height` | 7席 |
| 保留 | [decoder_trace.rs](../../misaka/palw/tir/exec/src/node/decoder_trace.rs) · `authenticated_partial_readout_requires_the_exact_source_and_lanes` | 5席・3票 |
| 保留 | [free_prompt.rs](../../misaka/palw/tir/exec/tests/free_prompt.rs) · `tir_free_prompt_run_is_a_frame_original_whose_work_the_lane_derives` | 5席・3票 |
| 保留 | [free_prompt.rs](../../misaka/palw/tir/exec/tests/free_prompt.rs) · `tir_frame_allocation_holds_at_testnet12s_custodian_upper` | 5席・3票 |
| 保留 | [node_leg.rs](../../misaka/palw/tir/exec/tests/node_leg.rs) · `the_node_leg_equals_the_reference_through_the_consensus_builder` | 5席・3票 |
| 保留 | [node_leg.rs](../../misaka/palw/tir/exec/tests/node_leg.rs) · `a_run_resumed_at_any_checkpoint_continues_leaf_for_leaf` | 5席・3票 |
| 保留 | [positive_court_a4_integration.rs](../../misaka/palw/tir/exec/tests/positive_court_a4_integration.rs) · `self_signed_unassigned_prover_cannot_spend_attempts_or_replace_the_active_candidate` | 旧Gate C |
| 保留 | [palw_blocking.rs](../../rpc/core/src/model/palw_blocking.rs) · `retained_lifecycle_rows_are_not_admission_requirements_when_the_registry_is_inactive` | 5席・3票 |
| 保留 | [palw_blocking.rs](../../rpc/core/src/model/palw_blocking.rs) · `the_independence_floor_is_named_once_possession_holds` | 7席 |
| 保留 | [pipeline.rs](../../testing/positive-court-a7/tests/pipeline.rs) · `checked_math_does_not_replace_gate_c_funding_maturity_or_current_fraud_state` | 旧Gate C |
