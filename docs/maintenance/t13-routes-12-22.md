# T13隔離候補の旧経路 12〜22

2026-12-26。基点 `db64432280f06543350341d8f38fa55a8fe27b63` のソースと、19・20の作業差分を照合した。全行 `STATIC_ONLY`。処分は [RFC-0020 §11](../rfc/0020-devnet-release-and-migration.md) の新規契約に対する目標。各行の回帰名は既存の試験入口であり、この表では実行結果を判定しない。[過去の棚卸し](../devnet/palw-testnet-legacy-routes.md) と [旧採択経路の監査](audit-legacy-1221.md) の後も残る呼出元を含む。

以下の相対パスは `C = consensus/core/src/`、`S = consensus/core/src/palw_state_v2/`、`V = consensus/src/pipeline/virtual_processor/`、`P = misaka/palw/`。行番号は基点時点。各IDの規範番号は現行の[RFC](../rfc/README.md)と[ADR](../adr/README.md)を参照する。経路ごとの受理境界を旧ソースコメントのRFC番号から推定しない。

## 12 Final後の再抽選（RFC・ADR 0004・0015）

- `REMOVE` `kaspad/src/palw_producer.rs` の `produce_receipt` と `produce_redemption` は `consensus/src/consensus/mod.rs` 経由で `V/processor/palw.rs:4904` の `palw_fp_spendable_at_virtual_v3_impl` を呼ぶ。生成側と `C/palw_fp_admission_v3.rs:178` の `receipt_items_1_to_5` が `C/palw_freeprompt_v3.rs` の `fp_quantum_ticket_v3` を共有する。後者はdomain・beacon・Claim・quantum indexで抽選する。生成側だけを外しても `palw_v2_check_receipt_spend_with_parent_v3` のv4/v5検査が残る。
- `HISTORY` 旧FreePromptの未消費権、executorとbuilderの署名、当時のtarget、使用窓、消費先を `C/palw_receipt_v4.rs` とともに保持する。`KEEP` 元Ticketの一回消費と `S/moe3_award/winner_permit.rs` の `validate_winner_permits`。新規の追加抽選を閉じ、旧権利の終端と再編後の消費先一致を確認してから旧生成を外す。
- 回帰は `item_5_ticket_against_the_receipt_target`、`receipt_spend_survives_carriage_reload_and_reverts_on_reorg`、`restored_award_requires_a_permit_only_for_ticket_qualified_registration`。旧当選を新規報酬に転用できないことは別試験が必要。

## 13 audit meshの当番（RFC・ADR 0008・0009・0012）

- `REMOVE` `C/palw_state_v2.rs:24599` の `apply_attempt` → `C/palw_mesh_fold_v1.rs` の `on_claim_accepted_v1`。選出後は `kaspad/src/palw_panel.rs:9981` → `palw_panel/mesh.rs` の `mesh_audit_pass_v1` → `components/consensusmanager/src/session.rs` の `palw_v2_mesh_audit_duties_v1`。終了処理は `S/block_preparation.rs` の `prepare_block_objects_v1` → `sweep_mesh_v1`。制御点は `C/config/params.rs` の `palw_audit_mesh_v1`。
- `HISTORY` `C/palw_mesh_v1.rs` の署名domain、既存当番・留保・異議・未解放trapと `palw-traps.json` を確認する。16も `mesh_reserve`、`mesh_release`、`mesh_pay_from_reserve` を呼ぶため、13単独で削除できない。`KEEP` 当番外の直接反証とCourt。旧当番の終了、旧報酬と担保の一致、他のPanel役務の継続を確認して専用workerを外す。
- 回帰は `mesh_moves_are_refused_by_name_below_their_fence`、`audit_1004_a_trap_reveal_never_voids_a_claim_with_a_court_open`、`consensus/core/tests/palw_mesh_fences.rs` の `the_drill_movers_arm_them_on_a_salted_drill_and_nowhere_else`。隔離設定からの再有効化も確認対象。

## 14 Capped採掘（RFC・ADR 0007・0008）

- `REMOVE` `S/transition_builder.rs` の `step_model_registry` → `C/palw_mesh_fold_v1.rs` の `capped_entry_v1` と `capped_exit_v1`、`S/fold_read.rs` の `check_class_admits_claim` → `capped_class_admits_v1`。登録状態、保有者、weight上限、`palw_capped_onboarding_v1` と13の設定に依存する。
- `KEEP` `S/common_admission.rs` の `common_admission_update`、`record_decision`、`model_authorized_at_cut` で行う互換性とMAD2認可。`HISTORY` 旧lifecycleと未決の再検証・原期限。別途 `S/objects.rs:799–814` から `C/palw_onboarding_fold_v1.rs` に入るtag 104〜107・109もある。Cappedの廃止を理由に一括削除しない。
- 回帰は `a_certified_prefetching_class_steps_to_capped_and_otherwise_stays` と `holders_seated_open_the_reverification_window_and_an_unverified_claim_is_voided`（旧条件）。T13で技術適合だけでは採掘できず、BFT決定済みのモデルだけが通ることと旧仮報酬の清算が削除条件。

## 15 対話round V3（RFC・ADR 0008・0009・0010）

- `REMOVE` `P/sdk/src/bin/palw-class.rs:375` → `P/sdk/src/claim_paid_v2/cli.rs` の `run`。新規作成は `CLASS --rounds` → `P/sdk/src/claim_paid_v2.rs` の `paid_claim_interactive_class_object_v3`。継続は `MESSAGE`、`ROUND-FUND`、`ROUND-LOCK`、`ROUND-VERIFY`。作成コマンドの削除だけでは `SIGN` と `COMPACT-SIGN` の既製draft経路が残る。
- `P/kernel/src/claim_paid_v2.rs` の `PaidClaimObjectV2` は `C/palw_kernel_route_fold_v1.rs` の `apply_kernel_route_object_authorized_v2` → `C/palw_claim_challenge_fold_v2.rs` の `apply_paid_claim_v2` → `apply_inner` が `palw_claim_challenge_v2` を確認し、`round_message`、`round_fund`、`round_lock`、`round_receipt` に分岐する。拒否時はcheckpointへ復元。`MOVE_SHARED` `sign_paid_claim_object_v2` の既存domainと署名対象の照合は他のvariantと共有する。`HISTORY` `C/palw_claim_interactive_v3.rs` の `paid_claim_round_v3` と `paid_claim_interactive_complete_v3`、enrollment・lock・原資・返金を保全。`kaspad/src/private_integration/kernel_paid_checker_v4.rs:181` も `paid_claim_round_sources_from_route_v3` を使う。
- 回帰は `native_lock_and_complete_receipts_are_visible_and_stale_receipts_refused`、`fs_projection_keeps_initial_source_lock_separate_from_round_approval`。新規planと旧契約の継続を識別し、途中の契約を不履行にせず終端できること、T13で署名・受付・Finalが成立しないことを確認する。

## 16 trapと専用bounty（RFC・ADR 0009・0012）

- `REMOVE` `C/palw_claim_challenge_fold_v2.rs:593` → `C/palw_paid_claim_trap_fold_v1.rs` の `apply_paid_trap_commitment_v1` が13の残高・予約を使用する。`S/objects.rs:419` → `C/palw_mesh_fold_v1.rs` の `apply_trap_revealed_v1` と、`C/palw_kernel_route_fold_v1.rs` の `on_paid_claim_convictions_v1` 呼出、`tick_kernel_route_v1` → `release_held_check_fees_v1` も追跡する。
- `HISTORY` `C/palw_paid_claim_trap_v1.rs` のtable 142、deposit、未決の署名責任、held fee。`palw_paid_claim_trap_v1` で既に受けた契約を一度だけ清算し、二重払いがないことを確認してから専用抽選・支払を外す。`KEEP` 通常Courtの実回収。配分は下記の相違に注意する。
- 回帰は `past_both_fences_a_release_settles_once_and_never_twice` と `an_ordinary_kernel_claims_check_fee_is_unaffected_by_the_trap_fence`。

## 17 SWC1・CAD1（RFC・ADR 0004・0014・0015）

- `REMOVE` `C/palw_staged_work_commitments_v1.rs` の `evaluate_ticket_cohort` → `swc1_work_ticket_bytes_v1`、`C/palw_claim_admission_difficulty_v1.rs` の `check_compact_pre_admission_gate` → `ticket_bytes_and_candidate_id` → `cad1_ticket_bytes_v1` 等の独自抽選。両moduleは `C/lib.rs` で公開。基点のRustで `evaluate_ticket_cohort` の直接呼出は同ファイルの試験で確認した。通常版で追加当選が成立した証拠はない。
- `MOVE_SHARED` `Cad1FlowVectorV1` は `S/gc2_state_rows.rs`、`S/exec_carrier/native_heap.rs`、`misaka/apps/cli/src/schedule_control/automatic.rs` が参照する。`KEEP` 仕事ID・一回会計。`C/palw_unified_carrier_and_eligibility_v1.rs` の `verify_and_consume_consensus_eligibility` が `consume_right_once` を呼ぶ。共通容量の符号化・復元と難易度算術の参照が分離され、同一仕事の別名再計上が拒否されることが削除条件。
- 回帰は `swc1_an1_stage_bridge_no_extra_r_ticket_and_work_vs_base_work_ledgers_an1_w01_to_w09` と `unified_an1_batch_refutation_priority_atomic_consumption_and_reorg_w06_to_w08`。現行FOW1・GC2の通常受付は別途実証する。

## 18 WorkBeacon（RFC・ADR 0006・0010・0012）

- `REMOVE` `C/palw_claim_challenge_fold_v2.rs` の `source_fences`、`round_fund` → `FundBeaconSourceFee`、`round_lock` → `collect_paid_opt_in_work_beacon_v5`。同ファイルに `collect_paid_seal_reveal_seed_v6` の分岐も残る。`C/palw_beacon_source_opt_in_v1.rs` のtable 108と `C/palw_beacon_source_fee_v1.rs` の109・110がtarget・費用上限を保持する。
- `HISTORY` `verify_source_payment_v3` が照合するcoinbase、元のfee promise、releaseと未払いを保全。15の継続契約を清算し、元の支払記録と拘束が一致してから専用source経路を外す。`KEEP` 現行TB1のVSS、ML-KEM、選択枝での公開復元。旧sourceと同じ名前の変数を根拠に削除しない。
- 回帰は `source_fee_has_its_own_dormant_fence_and_tuple_fingerprints`、`source_opt_in_has_its_own_dormant_fence_and_none_is_fingerprint_neutral` と `restore_rejects_counter_hold_and_pending_receipt_tampering`。旧worker・outbox・搬送の全数照合が残る。

## 19 MAS1と旧NewMining（RFC・ADR 0005・0007）

- `REMOVE` 基点の `P/remote/src/tb1_exposure/qf1.rs` の `Qf1Use::NewMining` → `admitted` → `C/palw_mas1.rs` の `new_mining_allowed` は有効化とClaim条件が共にfalse固定。基点のRustで確認できた生成元は `V/tests/tb1_holder_finality.rs:4138`。旧 `Assessment::decision` の全PASS判定を現行の採掘認可に使わない。作業差分で旧分岐、`C/lib.rs` のmodule、判定本体と専用 `C/palw_mas1/cost.rs` の削除を確認した。
- `MOVE_SHARED` 停止理由の必要分を `P/remote/src/tb1_exposure/mas1_control.rs` へ移動。`HISTORY` `read_stop` と `MISAKA/private/MAS1/MODEL_STOP/v1`。`KEEP` `S/common_admission.rs` のMAD2決定・採掘認可とQF1のREVIEW_HOLD。
- 回帰は差分の `ballot_intent_does_not_admit_mining` と `V/tests/g14_registration_e2e/mas1_stop.rs` の `genesis_control_exemption_checks_immutable_registration`。通常登録での未認可拒否・既存停止記録の再生と配布物照合後に判定する。

## 20 モデル審査と更新（RFC・ADR 0007・0011・0012）

- `REMOVE` `C/palw_model_eligibility_v1.rs` の `validate_palw_model_eligibility_v1` は発効を拒否するが、`C/palw_model_eligibility_fold_v1.rs` に試験、手数料、枠、失効処理がある。`S/objects.rs` の `apply_object_batch_10_v1` は `eligibility_probation_preview_v1` と `eligibility_probation_commit_v1` を呼び、`tick_kernel_route_v1` は `sweep_model_eligibility_v1` を呼ぶ。作業差分では `S/transition_builder.rs` の `finalize_claim` から恒等関数 `eligibility_final_weight_v1` の2呼出と定義を除去。元の予算によるweight上限と旧Gate C判定を維持している。
- `MOVE_SHARED` inner 75の `PalwEligibilityAttestationV1` は `C/palw_kernel_route_fold_v1.rs:2308` が `C/palw_security_certification_fold_v1.rs` の `try_attest_claim_certification_v1` に先に渡す。`HISTORY` 旧認証table 136、元署名domain、審査table 131と未決支払。認証に該当しない旧審査への分岐とinner 74を新規拒否し、旧認証の完結と支払を照合してから試験本体を外す。
- 回帰は `below_the_fence_every_lane_keeps_the_old_rule_and_exam_objects_are_refused` と `u8_the_eligibility_snapshot_is_the_same_after_reorg_ibd_and_restart`。旧認証と新GC2の混同拒否も必要。

## 21 model-epochの多数票（RFC・ADR 0012・0016）

- `REMOVE` `C/palw_econ_contracts_v1.rs` の `validate_palw_model_verification_gate_v1` は発効を拒否する。実装は `C/palw_bond_budget_fold_v1.rs` の `tick_bond_budget_v1` → `C/palw_econ_contracts_fold_v1.rs` の `tick_model_verification_gate_v1` → `open_model_verification_tally_v1`。投票は `AttestModelVerificationV1` → `attest_model_verification_v1`、報酬は `S/transition_builder.rs` の `finalize_claim` → `gate_final_reward_v1`。
- `HISTORY` table 125のtally、決定、繰延額。別契約の126・127と `minimum_price_payout_floors_v1` は一括削除しない。`KEEP` 現行MOE3報酬。旧債務の突合、旧票投入前後の新規報酬不変、原資保存の確認が必要。
- 回帰は `the_three_fences_are_dormant_everywhere_refused_when_armed_and_hashed_some_only`、`the_gate_withholds_only_unattested_verification_never_an_unserved_model`、`accepted_price_floor_survives_delay_reopen_and_branch_rollback_until_escrow_settles`。

## 22 旧係数と年次昇格（RFC・ADR 0007・0016・0017）

- `REMOVE` `C/palw_model_tier_v1.rs` の `validate_palw_model_tier_v1` は空の `PALW_MODEL_TIER_ARMING_RECORDS_V1` を参照する。旧経路は `C/palw_annual_catalog_v1.rs` の係数読取、`C/palw_bond_budget_fold_v1.rs:2604` → `palw_model_tier_of_model_v1`、`C/palw_bond_budget_v1/allocation_v3.rs` の `palw_model_tier_weight_v1` と登録分のcap処理。単に係数だけを1.0へ変更してもcapが残る。
- `HISTORY` 旧一覧、旧MOE2決済、`C/palw_model_pause_v1.rs` と `C/palw_qf1/readout_court.rs` の `is_approved` 判定、`rpc/core/src/model/message/palw_operator_reads.rs` の `model_tier_permille` の旧版復号。`KEEP` 新規全モデル係数1.0と共通管理。旧契約の適用範囲を確定し、新規の総配賦・報酬・端数が同じ入力で一致することを確認する。
- 回帰は `the_fence_is_dormant_some_only_and_refused_when_armed`、`the_tiered_roll_is_the_same_after_reorg_ibd_and_restart`。旧0.3を期待するfixtureを現行合格に数えない。

## 残る証跡

- 全行で `C/lib.rs`、関係するRustの生成・実行・設定・試験を中心に静的に追跡した。全featureの配布物、Studio、外部SDK、環境変数、RPC・mempool・P2P・block・merge-setの横断拒否は未検証。上記で見つからない入口も不在とは判定しない。
- `HISTORY` は保全対象候補。対象genesis、契約版ごとの受理DAA・署名domain、全table、未決件数・金額と責任root、最終候補のdigestは未照合。元契約の終端を確認し、再生・undo/redo・restart・pruned/archival IBDと移行起点を確定するまで削除しない。DEL-01〜04・08・10は実機判定待ち。
- 16の通常Court配分は [PRINCIPLES §5](../PRINCIPLES.md) と [RFC-0012](../rfc/0012-bonds-budgets-and-slashing.md) が40/60、作業指示の要約は49/51。受理時契約と適用範囲を照合するまで、この棚卸しを根拠に会計値を変更しない。
