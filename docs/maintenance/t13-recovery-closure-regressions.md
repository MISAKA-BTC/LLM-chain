# T13　復元担当の回帰コード索引

[引継ぎと対象版](t13-recovery-closure-handoff.md) ／ [各要件の期待結果](t13-recovery-closure-matrix.md)

基点から追加・変更したテスト関数をファイル別に示す。宣言と差分の静的照合のみ。既存の回帰、共有fixture、モジュールと生成された組合せの全件は各要件表と該当ソースを参照。
追加246、変更36。いずれも未実行。


| 種別 | 変更元 | 回帰関数 |
|---|---|---|
| 追加 | [`cli/src/wizards/import.rs`](../../cli/src/wizards/import.rs#L147) | `twelve_word_import_explains_fresh_entropy_without_promising_a_transfer` |
| 変更 | [`consensus/core/src/palw_bond_budget_v1/fast_job.rs`](../../consensus/core/src/palw_bond_budget_v1/fast_job.rs#L310) | `first_exec_fast_job_handoff_across_epoch_keeps_original_bond_and_clocks` |
| 追加 | [`consensus/core/src/palw_bond_budget_v1/first_exec/observations/tests.rs`](../../consensus/core/src/palw_bond_budget_v1/first_exec/observations/tests.rs#L4) | `ordinary_first_exec_needs_the_whole_opening_window_and_the_original_release` |
| 追加 | [`consensus/core/src/palw_gc2/court_v3/registration.rs`](../../consensus/core/src/palw_gc2/court_v3/registration.rs#L261) | `original_response_room_reserves_the_exact_native_row_and_undo_before_admission` |
| 追加 | [`consensus/core/src/palw_gc2/court_v3/registration.rs`](../../consensus/core/src/palw_gc2/court_v3/registration.rs#L285) | `historical_registration_cannot_supply_a_missing_or_nested_court_signature` |
| 追加 | [`consensus/core/src/palw_gc2/court_v3/settlement/history.rs`](../../consensus/core/src/palw_gc2/court_v3/settlement/history.rs#L218) | `selected_failure_restores_all_sources_or_none_and_undo_requires_the_same_branch` |
| 追加 | [`consensus/core/src/palw_gc2/court_v3/settlement/history.rs`](../../consensus/core/src/palw_gc2/court_v3/settlement/history.rs#L255) | `unresolved_lot_preserves_other_obligations_until_the_original_lock` |
| 追加 | [`consensus/core/src/palw_gc2/court_v3/settlement/history.rs`](../../consensus/core/src/palw_gc2/court_v3/settlement/history.rs#L274) | `missed_publication_defers_unresolved_bond_to_first_lock_without_losing_original_cut` |
| 追加 | [`consensus/core/src/palw_gc2/court_v3/upload/tests.rs`](../../consensus/core/src/palw_gc2/court_v3/upload/tests.rs#L79) | `signed_latest_window_is_strict_and_publications_do_not_reset_g14` |
| 追加 | [`consensus/core/src/palw_gc2/court_v3/upload/tests.rs`](../../consensus/core/src/palw_gc2/court_v3/upload/tests.rs#L111) | `each_reserved_interval_keeps_the_direct_lane_and_counts_carried_ids_once` |
| 追加 | [`consensus/core/src/palw_gc2/court_v3/upload/tests.rs`](../../consensus/core/src/palw_gc2/court_v3/upload/tests.rs#L126) | `storage_rounds_once_and_failed_recipient_share_returns_to_payer` |
| 追加 | [`consensus/core/src/palw_gc2/court_v3/upload/tests.rs`](../../consensus/core/src/palw_gc2/court_v3/upload/tests.rs#L141) | `failure_dispositions_conserve_sources_and_incremental_forty_percent` |
| 追加 | [`consensus/core/src/palw_gc2/court_v3/upload/tests.rs`](../../consensus/core/src/palw_gc2/court_v3/upload/tests.rs#L267) | `exact_last_part_survives_restart_and_a_skipped_clock_does_not_invent_a_verdict` |
| 追加 | [`consensus/core/src/palw_gc2/court_v3/upload/tests.rs`](../../consensus/core/src/palw_gc2/court_v3/upload/tests.rs#L304) | `selected_supply_failure_protects_prefix_and_missing_accounting_does_not_free_slot` |
| 追加 | [`consensus/core/src/palw_gc2/court_v3/upload/tests.rs`](../../consensus/core/src/palw_gc2/court_v3/upload/tests.rs#L325) | `fault_notice_framing_requires_unique_complete_canonical_material_and_bounded_assembly` |
| 追加 | [`consensus/core/src/palw_gc2/court_v3/upload/tests.rs`](../../consensus/core/src/palw_gc2/court_v3/upload/tests.rs#L364) | `restored_prefix_must_replay_before_abandonment_refund_or_slot_reuse` |
| 追加 | [`consensus/core/src/palw_gc2/court_v3/upload/tests.rs`](../../consensus/core/src/palw_gc2/court_v3/upload/tests.rs#L396) | `within_a_block_publication_requires_one_clock_and_ordered_supply_and_approval` |
| 追加 | [`consensus/core/src/palw_gc2/court_v3/upload/tests.rs`](../../consensus/core/src/palw_gc2/court_v3/upload/tests.rs#L426) | `released_generation_replays_all_charges_and_keeps_ordinary_input_separate` |
| 追加 | [`consensus/core/src/palw_gc2/court_v3/upload/tests.rs`](../../consensus/core/src/palw_gc2/court_v3/upload/tests.rs#L458) | `verdict_charge_matches_measured_units_and_never_replaces_delivery` |
| 追加 | [`consensus/core/src/palw_gc2/court_v3/upload/tests.rs`](../../consensus/core/src/palw_gc2/court_v3/upload/tests.rs#L492) | `the_last_possible_window_is_only_a_rejection_bound_and_cannot_displace_an_earlier_publication` |
| 追加 | [`consensus/core/src/palw_gc2/court_v3/upload/tests.rs`](../../consensus/core/src/palw_gc2/court_v3/upload/tests.rs#L506) | `registered_service_checks_the_whole_grant_before_any_nonrefundable_cost` |
| 追加 | [`consensus/core/src/palw_gc2/court_v3/upload/tests.rs`](../../consensus/core/src/palw_gc2/court_v3/upload/tests.rs#L539) | `ordered_last_piece_precedes_sweep_and_only_the_original_branch_has_a_refund` |
| 追加 | [`consensus/core/src/palw_gc2/court_v3/upload/tests.rs`](../../consensus/core/src/palw_gc2/court_v3/upload/tests.rs#L577) | `release_restore_rejects_mutable_deadlines_and_orphaned_or_repriced_generations` |
| 追加 | [`consensus/core/src/palw_gc2/court_v3/upload/tests.rs`](../../consensus/core/src/palw_gc2/court_v3/upload/tests.rs#L615) | `incomplete_storage_evidence_for_a_second_slot_rolls_back_the_whole_sweep` |
| 追加 | [`consensus/core/src/palw_gc2/court_v3/upload/tests.rs`](../../consensus/core/src/palw_gc2/court_v3/upload/tests.rs#L644) | `release_recycles_simultaneous_capacity_only_on_the_next_update_and_preserves_ingress` |
| 追加 | [`consensus/core/src/palw_gc2/court_v3/upload/tests.rs`](../../consensus/core/src/palw_gc2/court_v3/upload/tests.rs#L687) | `overdue_prefix_still_holds_capacity_until_sweep_and_is_not_a_completed_snapshot` |
| 追加 | [`consensus/core/src/palw_gc2/court_v3/upload/tests.rs`](../../consensus/core/src/palw_gc2/court_v3/upload/tests.rs#L700) | `first_delivery_and_timeout_refund_are_reconstructed_without_recharging_occupation` |
| 追加 | [`consensus/core/src/palw_material_provider_file.rs`](../../consensus/core/src/palw_material_provider_file.rs#L126) | `shared_bytes_roundtrip_exactly_and_do_not_relax_cold_capacity` |
| 変更 | [`consensus/core/src/palw_monetary_material_fold_v1.rs`](../../consensus/core/src/palw_monetary_material_fold_v1.rs#L1725) | `finite_provider_fee_horizon_default_and_original_contract_are_separate` |
| 追加 | [`consensus/core/src/palw_monetary_material_fold_v1.rs`](../../consensus/core/src/palw_monetary_material_fold_v1.rs#L1915) | `refunded_generation_replaced_once_preserves_other_income_and_rewinds` |
| 追加 | [`consensus/core/src/palw_positive_assignment_funds_v2.rs`](../../consensus/core/src/palw_positive_assignment_funds_v2.rs#L233) | `join_relay_replay_checks_the_assignment_at_registration_not_the_latest_tip` |
| 追加 | [`consensus/core/src/palw_positive_assignment_funds_v2.rs`](../../consensus/core/src/palw_positive_assignment_funds_v2.rs#L257) | `replacement_cannot_replenish_any_consumed_source_case_or_assignment_attempts` |
| 追加 | [`consensus/core/src/palw_positive_assignment_funds_v2.rs`](../../consensus/core/src/palw_positive_assignment_funds_v2.rs#L374) | `selected_assignment_cursor_cannot_shadow_an_escrow_or_an_earlier_lock` |
| 追加 | [`consensus/core/src/palw_positive_rows_v2/assignment.rs`](../../consensus/core/src/palw_positive_rows_v2/assignment.rs#L283) | `active_prover_is_the_last_accepted_join_independent_of_bond_order` |
| 追加 | [`consensus/core/src/palw_positive_rows_v2/assignment.rs`](../../consensus/core/src/palw_positive_rows_v2/assignment.rs#L306) | `projected_joins_follow_numeric_frames_including_retired_roles_on_a_clock_plateau` |
| 追加 | [`consensus/core/src/palw_positive_rows_v2/assignment.rs`](../../consensus/core/src/palw_positive_rows_v2/assignment.rs#L333) | `bound_case_projection_requires_the_exact_use_frame_across_post_bind_joins` |
| 追加 | [`consensus/core/src/palw_positive_rows_v2/restore/assignment.rs`](../../consensus/core/src/palw_positive_rows_v2/restore/assignment.rs#L791) | `restored_join_requires_exact_carrier_and_the_signed_side_of_the_case_boundary` |
| 追加 | [`consensus/core/src/palw_positive_rows_v2/restore/assignment.rs`](../../consensus/core/src/palw_positive_rows_v2/restore/assignment.rs#L828) | `settlement_rows_require_their_own_journal_carrier_and_latest_account_event` |
| 追加 | [`consensus/core/src/palw_positive_rows_v2/restore/assignment.rs`](../../consensus/core/src/palw_positive_rows_v2/restore/assignment.rs#L873) | `restore_last_debit_requires_the_previous_coin_and_one_combined_refund_output` |
| 追加 | [`consensus/core/src/palw_positive_rows_v2/restore/assignment.rs`](../../consensus/core/src/palw_positive_rows_v2/restore/assignment.rs#L919) | `assignment_return_walk_separates_original_legs_and_rejects_overlap_or_missing_ordinals` |
| 追加 | [`consensus/core/src/palw_positive_rows_v2/restore/assignment/source.rs`](../../consensus/core/src/palw_positive_rows_v2/restore/assignment/source.rs#L220) | `assigned_case_restore_rejects_a_detached_middle_coin_with_the_same_tail_and_total` |
| 追加 | [`consensus/core/src/palw_positive_rows_v2/restore/assignment/source.rs`](../../consensus/core/src/palw_positive_rows_v2/restore/assignment/source.rs#L307) | `previous_case_payment_counts_all_outputs_across_unsorted_source_units` |
| 追加 | [`consensus/core/src/palw_positive_rows_v2/restore/assignment/source.rs`](../../consensus/core/src/palw_positive_rows_v2/restore/assignment/source.rs#L322) | `assigned_source_restore_tracks_the_literal_response_and_debit_across_undo` |
| 追加 | [`consensus/core/src/palw_positive_rows_v2/restore/assignment/source/chain.rs`](../../consensus/core/src/palw_positive_rows_v2/restore/assignment/source/chain.rs#L141) | `retained_case_rotation_matches_its_local_predecessor_and_then_remaining_value` |
| 追加 | [`consensus/core/src/palw_positive_rows_v2/restore/assignment/source/chain.rs`](../../consensus/core/src/palw_positive_rows_v2/restore/assignment/source/chain.rs#L160) | `source_chain_distinguishes_same_clock_spends_and_rejects_duplicate_once_identity` |
| 追加 | [`consensus/core/src/palw_positive_rows_v2/restore/funding_relay.rs`](../../consensus/core/src/palw_positive_rows_v2/restore/funding_relay.rs#L365) | `retained_case_predecessor_rejects_another_contract_later_origin_or_refilled_coin` |
| 追加 | [`consensus/core/src/palw_qf1/hex64_history/packed.rs`](../../consensus/core/src/palw_qf1/hex64_history/packed.rs#L190) | `maximum_packed_operand_checks_expanded_size_and_incompressible_tails` |
| 変更 | [`consensus/core/src/palw_state_v2/bmr1/qf1.rs`](../../consensus/core/src/palw_state_v2/bmr1/qf1.rs#L1592) | `restored_suspension_requires_the_original_verdict_and_signed_role` |
| 変更 | [`consensus/core/src/palw_state_v2/bmr1/qf1/accounting.rs`](../../consensus/core/src/palw_state_v2/bmr1/qf1/accounting.rs#L619) | `finder40_service_marker_requires_original_unexpired_assignment` |
| 変更 | [`consensus/core/src/palw_state_v2/bmr1/qf1/accounting/restore/tests.rs`](../../consensus/core/src/palw_state_v2/bmr1/qf1/accounting/restore/tests.rs#L122) | `restore_preserves_legacy_multi_bond_verdict_and_exact_reveal_deadline` |
| 変更 | [`consensus/core/src/palw_state_v2/bmr1/qf1/producer_award/tests.rs`](../../consensus/core/src/palw_state_v2/bmr1/qf1/producer_award/tests.rs#L6) | `producer_finder40_live_verdict_named_award_or_expiry_replays_once` |
| 追加 | [`consensus/core/src/palw_state_v2/bmr1/qf1/selected_debits.rs`](../../consensus/core/src/palw_state_v2/bmr1/qf1/selected_debits.rs#L114) | `selected_supplier_origin_survives_release_but_never_changes_role_principal_or_deadline` |
| 追加 | [`consensus/core/src/palw_state_v2/common_admission/retired_index.rs`](../../consensus/core/src/palw_state_v2/common_admission/retired_index.rs#L54) | `retirement_snapshot_requires_both_indexes_exact_deadline_and_no_live_pool` |
| 追加 | [`consensus/core/src/palw_state_v2/court6h.rs`](../../consensus/core/src/palw_state_v2/court6h.rs#L68) | `reversible_material_keys_include_original_and_release_but_exclude_clock` |
| 変更 | [`consensus/core/src/palw_state_v2/court6h.rs`](../../consensus/core/src/palw_state_v2/court6h.rs#L1575) | `row_shape_and_supplier_assertion_cannot_open_or_restore_public_window` |
| 追加 | [`consensus/core/src/palw_state_v2/exec_carrier/restore.rs`](../../consensus/core/src/palw_state_v2/exec_carrier/restore.rs#L474) | `retained_plan_and_packets_cannot_share_a_position_or_an_accepted_transaction` |
| 変更 | [`consensus/core/src/palw_state_v2/exec_carrier/throughput.rs`](../../consensus/core/src/palw_state_v2/exec_carrier/throughput.rs#L137) | `imported_exec_precedes_control_and_preserves_the_actual_lane` |
| 変更 | [`consensus/core/src/palw_state_v2/gc2_fault_receipt.rs`](../../consensus/core/src/palw_state_v2/gc2_fault_receipt.rs#L396) | `gc2_fault_journal_and_restore_keep_the_complete_first_cause` |
| 追加 | [`consensus/core/src/palw_state_v2/moe3_award/worker_forfeiture.rs`](../../consensus/core/src/palw_state_v2/moe3_award/worker_forfeiture.rs#L263) | `worker_forfeiture_rebinds_the_first_court_case_and_never_predates_its_decision` |
| 追加 | [`consensus/core/src/palw_state_v2/moe3_migration.rs`](../../consensus/core/src/palw_state_v2/moe3_migration.rs#L359) | `selected_migration_revalidates_holder_pages_and_cannot_skip_pending_claims` |
| 変更 | [`consensus/core/src/palw_state_v2/moe3_order/batch/venue/tests.rs`](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue/tests.rs#L222) | `native_last_round_partial_fifo_restart_and_boundary_reorg` |
| 追加 | [`consensus/core/src/palw_state_v2/moe3_order/provisional.rs`](../../consensus/core/src/palw_state_v2/moe3_order/provisional.rs#L503) | `t13_market_one_binds_every_axis_and_protects_the_full_checkpoint_suffix` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment/close.rs`](../../consensus/core/src/palw_state_v2/positive_assignment/close.rs#L383) | `only_original_close_can_return_unused_success_leg_at_cutoff` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_case.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_case.rs#L2711) | `worker_payment_cannot_leave_a_relay_required_assignment_without_current_custody` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_case/source.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_case/source.rs#L1255) | `case_cursor_replays_only_first_response_spends_between_court_events` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_case/source.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_case/source.rs#L1295) | `case_partial_payment_reserves_unpaid_first_units_and_outstanding_duties` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_case/source.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_case/source.rs#L1318) | `case_source_replay_rejects_equal_value_reassignment_and_stale_payment_after_detach` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_case/source/payments.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_case/source/payments.rs#L416) | `case_source_full_carrier_and_populated_boundary_must_match_the_same_payment` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_case/source/payments.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_case/source/payments.rs#L492) | `case_source_payment_checks_equal_value_positions_and_the_entire_balance` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_case/source/payments.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_case/source/payments.rs#L519) | `case_source_replay_never_joins_a_truncated_payment_to_the_next_event` |
| 変更 | [`consensus/core/src/palw_state_v2/positive_assignment_certification.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_certification.rs#L1112) | `terminal_assigned_case_withdraws_exact_p_and_rolls_back_together` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_funds.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_funds.rs#L440) | `partial_op12_does_not_turn_empty_receipts_or_expiry_into_liability_release` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_funds/settlement.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_funds/settlement.rs#L450) | `unused_refund_replays_the_same_selected_close_across_undo_and_replacement` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_funds/settlement.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_funds/settlement.rs#L516) | `unused_refund_keeps_original_tranche_order_and_all_reserved_funds` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_funds/settlement.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_funds/settlement.rs#L556) | `worker_return_uses_original_coin_and_leg_instead_of_shared_ordinal` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_funds/settlement.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_funds/settlement.rs#L574) | `shared_payment_sequence_survives_numeric_rollover_revert_and_new_branch` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_funds/settlement.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_funds/settlement.rs#L595) | `tranches_at_one_event_require_one_input_and_distinct_once_records` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_funds/successor.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_funds/successor.rs#L762) | `only_live_assigned_case_before_original_cutoff_passes_the_join_window` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_funds/successor.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_funds/successor.rs#L775) | `all_six_join_orders_keep_retired_work_and_reject_same_daa_stale_heads` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_funds/successor.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_funds/successor.rs#L807) | `retired_attempts_and_held_bytes_reduce_the_same_remnants` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_funds/successor.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_funds/successor.rs#L823) | `retired_personal_capital_stays_reserved_through_partial_payments` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_funds/successor.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_funds/successor.rs#L839) | `earlier_admissions_reprice_at_the_selected_original_ordinal` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_funds/successor.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_funds/successor.rs#L871) | `incremental_join_excludes_relay_and_case_and_charges_only_until_check_start` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_funds/terminal.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_funds/terminal.rs#L902) | `all_account_close_requires_the_exact_decided_worker_leg` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_funds/terminal.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_funds/terminal.rs#L918) | `final_relay_accepts_only_one_current_lock_at_input_zero` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_funds/terminal.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_funds/terminal.rs#L941) | `full_payment_never_converts_contract_burn_to_a_network_fee` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_funds/terminal.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_funds/terminal.rs#L961) | `fixed_metadata_requires_the_original_split_and_first_selected_check_point` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_funds/terminal.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_funds/terminal.rs#L992) | `fixed_service_uses_actual_work_and_a_half_open_confirmation_window` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_funds/terminal.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_funds/terminal.rs#L1055) | `service_order_rechecks_real_positions_even_when_amounts_and_daa_match` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_funds/terminal.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_funds/terminal.rs#L1081) | `closure_preserves_each_source_and_does_not_reopen_paid_units` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_funds/terminal/metadata.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_funds/terminal/metadata.rs#L158) | `fixed_metadata_close_reprices_each_original_before_deducting_paid_units` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_funds/terminal/metadata.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_funds/terminal/metadata.rs#L337) | `fixed_metadata_replay_counts_distinct_originals_across_changes_of_split_and_payer` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_funds/terminal/prior.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_funds/terminal/prior.rs#L237) | `fixed_metadata_remains_with_the_initial_worker_across_every_join` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_funds/terminal/prior.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_funds/terminal/prior.rs#L269) | `case_close_matches_exact_order_and_rejects_unearned_or_extra_units` |
| 追加 | [`consensus/core/src/palw_state_v2/positive_assignment_funds/terminal/prior.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_funds/terminal/prior.rs#L311) | `prior_service_payment_cannot_be_moved_to_an_equal_value_unit_or_a_join` |
| 変更 | [`consensus/core/src/palw_state_v2/positive_assignment_materials.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_materials.rs#L1023) | `assignment_utxo_debit_requires_matching_rooted_settlement` |
| 変更 | [`consensus/core/src/palw_state_v2/positive_assignment_raw/tests.rs`](../../consensus/core/src/palw_state_v2/positive_assignment_raw/tests.rs#L115) | `pending_relay_archive_transport_requires_its_exact_parent_and_earlier_block` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/restore/tests.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/restore/tests.rs#L454) | `qf1_replay_preserves_the_first_adverse_filing_and_exact_verdict` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/restore/tests.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/restore/tests.rs#L517) | `qf1_immediate_refutation_requires_a_paid_source_and_current_decision` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/capacity.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/capacity.rs#L106) | `arriving_calendar_cannot_relax_an_earlier_close_or_omit_another_pending_slot` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/capacity.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/capacity.rs#L124) | `projection_compares_the_whole_original_before_clipping_and_rechecks_restored_totals` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/escrow.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/escrow.rs#L331) | `a_same_clock_sibling_or_missing_last_point_cannot_claim_an_upload_or_refund` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/escrow.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/escrow.rs#L347) | `publication_cannot_reference_a_future_group_clock_gap_or_relabel_a_parent_receipt` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/origin.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/origin.rs#L96) | `same_slot_must_reopen_both_original_approvals_and_the_exact_envelope` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/origin.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/origin.rs#L115) | `missing_origin_and_unavailable_capacity_are_not_publication_failures` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/payment.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/payment.rs#L143) | `only_a_drained_tranche_receipt_confirms_payment_and_rollback_restores_the_queue` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/payment.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/payment.rs#L160) | `native_award_progress_is_not_a_receipt_for_coinbase_drain` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/recovery.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/recovery.rs#L168) | `original_offence_binds_partial_collection_to_its_filing_and_separates_pending_and_burn` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/recovery.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/recovery.rs#L192) | `an_omitted_reused_or_foreign_debit_cannot_close_a_bond_batch` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/supply.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/supply.rs#L408) | `accepted_at_lock_precedes_sweep_and_reorg_keeps_the_first_unproven_position` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/supply.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/supply.rs#L430) | `supplier_batch_charges_each_accepted_transaction_once_without_erasing_other_coordinates` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/supply.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/supply.rs#L456) | `inconclusive_never_releases_an_unrelated_or_unreadable_supplier_obligation` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/supply.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/supply.rs#L472) | `supplier_history_has_a_separate_exact_native_shape` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/supply/funding/tests.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/supply/funding/tests.rs#L34) | `response_pair_replays_by_input_even_at_equal_clocks_and_third_parties_do_not_spend_allowance` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/supply/funding/tests.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/supply/funding/tests.rs#L68) | `voluntary_excess_never_mints_change_and_a_cyclic_or_reverse_chain_is_rejected` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/supply/funding/tests.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/supply/funding/tests.rs#L88) | `native_response_snapshot_requires_exact_record_size_and_paired_original` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/supply/funding/tests.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/supply/funding/tests.rs#L115) | `grant_mirror_requires_one_creation_of_each_native_source_earlier_in_the_same_delta` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/tests.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/tests.rs#L55) | `retained_origins_are_reopened_on_first_credit_and_same_daa_replacement` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/tests.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/tests.rs#L72) | `same_daa_replay_requires_the_same_g14_first_credit_and_clock` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/tests.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/tests.rs#L104) | `selected_refutation_keeps_its_owner_and_requires_the_native_receipt` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/tests.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/tests.rs#L121) | `orphan_selected_claim_and_damaged_history_are_not_legacy_contracts` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/tests.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/tests.rs#L139) | `missed_cut_fixes_the_whole_signed_schedule_and_preserves_existing_credit` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/tests.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/tests.rs#L173) | `protected_claim_cannot_open_or_recover_a_legacy_split_even_with_the_same_policy` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/tests.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/tests.rs#L204) | `fixed_material_cost_preserves_cut_identity_and_pending_debt_on_equal_clock_replay` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/tests.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/selected_v3/tests.rs#L258) | `jumping_both_deadlines_requires_one_identical_original_block_for_the_two_cuts` |
| 変更 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/split_cases.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/split_cases.rs#L615) | `split_prefix_restores_with_both_fee_sources_and_preserves_independent_quota` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/split_cases/recovery_tests.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/split_cases/recovery_tests.rs#L131) | `maximum_split_prefix_reopens_only_on_its_paid_branch` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/split_cases/recovery_tests.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/split_cases/recovery_tests.rs#L181) | `split_compaction_undo_reopens_exact_stream_and_both_fee_sources` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/split_cases/recovery_tests.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/split_cases/recovery_tests.rs#L220) | `split_expiry_cannot_close_an_unresolved_case_on_the_last_legal_turn` |
| 追加 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/split_cases/recovery_tests/maximum_profile.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/split_cases/recovery_tests/maximum_profile.rs#L147) | `maximum_registered_court_profile_replays_paid_branches_and_public_disclosures` |
| 変更 | [`consensus/core/src/palw_state_v2/qf1_terminal_court/split_duties.rs`](../../consensus/core/src/palw_state_v2/qf1_terminal_court/split_duties.rs#L640) | `restart_certificate_snapshot_and_one_shot_delta_on_either_branch` |
| 変更 | [`consensus/core/src/palw_state_v2/tests/mad2_conflict.rs`](../../consensus/core/src/palw_state_v2/tests/mad2_conflict.rs#L790) | `first_exec_restores_the_first_market_rank_across_conflict_reapproval_and_stop` |
| 変更 | [`consensus/core/src/palw_state_v2/tests/mad2_conflict.rs`](../../consensus/core/src/palw_state_v2/tests/mad2_conflict.rs#L863) | `first_exec_selected_ledger_funds_and_reverses_mad2_yes_no_and_expiry` |
| 追加 | [`consensus/core/src/palw_state_v2/tests/mad2_conflict.rs`](../../consensus/core/src/palw_state_v2/tests/mad2_conflict.rs#L868) | `genesis_first_exec_reads_only_the_exact_opening_and_discards_stale_visits` |
| 追加 | [`consensus/core/src/palw_state_v2/tests/vesting_fold_v1.rs`](../../consensus/core/src/palw_state_v2/tests/vesting_fold_v1.rs#L269) | `selected_reward_reopens_only_for_the_original_final_across_undo_and_import` |
| 追加 | [`consensus/core/src/palw_tb1/exec_close_carrier.rs`](../../consensus/core/src/palw_tb1/exec_close_carrier.rs#L792) | `court_close_reopens_the_exact_variable_context_without_widening_fixed_contracts` |
| 追加 | [`consensus/core/src/palw_tb1/exec_close_carrier.rs`](../../consensus/core/src/palw_tb1/exec_close_carrier.rs#L849) | `close_preflight_counts_each_owner_and_only_present_quote_consents` |
| 変更 | [`consensus/core/src/palw_tb1/exec_close_carrier.rs`](../../consensus/core/src/palw_tb1/exec_close_carrier.rs#L865) | `template_counts_only_slots_requesting_shared_turns` |
| 追加 | [`consensus/core/src/palw_tb1/winner_capacity/deadline_calendar.rs`](../../consensus/core/src/palw_tb1/winner_capacity/deadline_calendar.rs#L528) | `two_maximum_witnesses_compete_at_last_notice_without_reusing_tb1_or_court` |
| 追加 | [`consensus/core/src/palw_user_status_v1/exec_observation.rs`](../../consensus/core/src/palw_user_status_v1/exec_observation.rs#L305) | `first_exec_same_daa_requires_distinct_selected_blocks_in_blue_order` |
| 追加 | [`consensus/core/src/pq_accounts/auth_limits.rs`](../../consensus/core/src/pq_accounts/auth_limits.rs#L236) | `three_dual_seats_and_distinct_rotation_approvals_count_each_key` |
| 追加 | [`consensus/core/src/pq_accounts/auth_limits.rs`](../../consensus/core/src/pq_accounts/auth_limits.rs#L249) | `all_three_limits_are_inclusive_and_never_return_unused_or_failed_work` |
| 追加 | [`consensus/core/src/pq_accounts/auth_limits.rs`](../../consensus/core/src/pq_accounts/auth_limits.rs#L265) | `f003_suballocation_is_signed_sticky_and_capped_across_the_block` |
| 追加 | [`consensus/core/src/pq_accounts/auth_limits/activation.rs`](../../consensus/core/src/pq_accounts/auth_limits/activation.rs#L80) | `release_never_reinterprets_wide_legacy_f003_as_zero` |
| 追加 | [`consensus/core/src/pq_accounts/auth_limits/palw.rs`](../../consensus/core/src/pq_accounts/auth_limits/palw.rs#L163) | `bond_owner_operator_and_referenced_capital_key_have_distinct_costs` |
| 追加 | [`consensus/core/src/pq_accounts/auth_limits/palw.rs`](../../consensus/core/src/pq_accounts/auth_limits/palw.rs#L213) | `physical_ballots_and_opposing_evidence_count_each_signature_once` |
| 追加 | [`consensus/core/src/pq_accounts/auth_limits/palw.rs`](../../consensus/core/src/pq_accounts/auth_limits/palw.rs#L226) | `qualified_dealer_shares_are_not_separate_signatures` |
| 追加 | [`consensus/core/src/pq_accounts/auth_limits/source.rs`](../../consensus/core/src/pq_accounts/auth_limits/source.rs#L207) | `v1_and_v2_have_distinct_static_costs_and_no_trailing_dynamic_fields` |
| 追加 | [`consensus/core/src/pq_accounts/auth_limits/source.rs`](../../consensus/core/src/pq_accounts/auth_limits/source.rs#L222) | `inputs_and_body_share_counters_and_replay_cannot_refund_duplicate_keys` |
| 追加 | [`consensus/core/src/pq_accounts/auth_limits/source.rs`](../../consensus/core/src/pq_accounts/auth_limits/source.rs#L252) | `panel_and_native_share_one_transaction_limit` |
| 追加 | [`consensus/core/src/pq_accounts/auth_limits/source.rs`](../../consensus/core/src/pq_accounts/auth_limits/source.rs#L269) | `script_and_authority_are_charged_even_for_identical_inputs` |
| 追加 | [`consensus/core/src/pq_accounts/history.rs`](../../consensus/core/src/pq_accounts/history.rs#L314) | `first_launch_restore_follows_installed_rules_and_preserves_t12_boundary` |
| 追加 | [`consensus/core/src/pq_accounts/trust_anchor.rs`](../../consensus/core/src/pq_accounts/trust_anchor.rs#L191) | `a_failed_installed_guard_cannot_fall_back_to_the_unarmed_contract` |
| 追加 | [`consensus/core/src/pq_accounts/trust_anchor.rs`](../../consensus/core/src/pq_accounts/trust_anchor.rs#L230) | `both_pins_cover_every_root_and_do_not_authorize_generation_jumps` |
| 追加 | [`consensus/core/src/pq_accounts/trust_anchor.rs`](../../consensus/core/src/pq_accounts/trust_anchor.rs#L254) | `bootstrap_uses_both_exclusive_clocks_and_respects_the_original_deadline` |
| 追加 | [`consensus/core/src/pq_accounts/trust_anchor/companion.rs`](../../consensus/core/src/pq_accounts/trust_anchor/companion.rs#L196) | `a_stale_owner_or_replaced_marker_cannot_resume_an_attached_signer` |
| 変更 | [`consensus/core/src/pq_accounts/wallet.rs`](../../consensus/core/src/pq_accounts/wallet.rs#L337) | `selected_falcon_quote_binds_nonce_balance_and_authority` |
| 追加 | [`consensus/core/tests/positive_assignment_funds_v2.rs`](../../consensus/core/tests/positive_assignment_funds_v2.rs#L597) | `poster_successor_registration_requires_original_contract_and_live_unspent_cursor` |
| 追加 | [`consensus/src/consensus/factory/gc2_recovery.rs`](../../consensus/src/consensus/factory/gc2_recovery.rs#L1025) | `staging_scan_requires_a_directory_and_does_not_credit_duplicate_links` |
| 追加 | [`consensus/src/consensus/isolated_owner.rs`](../../consensus/src/consensus/isolated_owner.rs#L193) | `cold_private_authority_never_opens_a_running_or_exiting_publication` |
| 追加 | [`consensus/src/consensus/isolated_owner.rs`](../../consensus/src/consensus/isolated_owner.rs#L203) | `private_page_never_commits_after_import_or_tip_return` |
| 追加 | [`consensus/src/consensus/isolated_owner/archive.rs`](../../consensus/src/consensus/isolated_owner/archive.rs#L620) | `registration_requires_the_whole_set_and_the_original_funding_entry` |
| 追加 | [`consensus/src/consensus/isolated_owner/archive.rs`](../../consensus/src/consensus/isolated_owner/archive.rs#L648) | `private_order_is_not_body_order_and_another_witness_is_not_the_original` |
| 追加 | [`consensus/src/consensus/isolated_owner/archive.rs`](../../consensus/src/consensus/isolated_owner/archive.rs#L673) | `retired_owner_does_not_undo_a_shared_operation_or_a_stale_generation` |
| 追加 | [`consensus/src/consensus/isolated_owner/archive.rs`](../../consensus/src/consensus/isolated_owner/archive.rs#L686) | `direct_owner_handoff_cannot_reopen_committee_or_skip_owner_history` |
| 追加 | [`consensus/src/consensus/isolated_owner/archive.rs`](../../consensus/src/consensus/isolated_owner/archive.rs#L705) | `whole_replay_capacity_is_not_refilled_by_a_quiet_page` |
| 追加 | [`consensus/src/consensus/isolated_owner/archive/log.rs`](../../consensus/src/consensus/isolated_owner/archive/log.rs#L279) | `private_log_projects_only_the_same_signed_carrier_in_both_orders` |
| 追加 | [`consensus/src/consensus/isolated_owner/archive/log.rs`](../../consensus/src/consensus/isolated_owner/archive/log.rs#L293) | `private_mount_enrolls_once_and_rereads_even_the_last_permitted_write` |
| 追加 | [`consensus/src/consensus/isolated_owner/archive/log.rs`](../../consensus/src/consensus/isolated_owner/archive/log.rs#L315) | `private_mount_rejects_regression_and_same_generation_replacement` |
| 追加 | [`consensus/src/consensus/isolated_owner/producer.rs`](../../consensus/src/consensus/isolated_owner/producer.rs#L437) | `cold_source_requires_an_explicit_first_publication_and_exact_previous_generation` |
| 追加 | [`consensus/src/consensus/isolated_owner/producer.rs`](../../consensus/src/consensus/isolated_owner/producer.rs#L458) | `retained_originals_require_the_signed_hash_and_canonical_bytes` |
| 追加 | [`consensus/src/consensus/isolated_owner/producer.rs`](../../consensus/src/consensus/isolated_owner/producer.rs#L483) | `retained_manifest_commits_quiet_gaps_and_the_two_orders_separately` |
| 追加 | [`consensus/src/consensus/isolated_owner/producer.rs`](../../consensus/src/consensus/isolated_owner/producer.rs#L503) | `retained_byte_limit_never_resets_for_a_second_order_or_retired_branch` |
| 追加 | [`consensus/src/consensus/material_reorg.rs`](../../consensus/src/consensus/material_reorg.rs#L397) | `shared_unlink_requires_all_claims_in_one_cut_and_consumes_once` |
| 追加 | [`consensus/src/consensus/material_reorg.rs`](../../consensus/src/consensus/material_reorg.rs#L413) | `equal_height_and_tip_cannot_reuse_import_or_branch_approvals` |
| 変更 | [`consensus/src/model/stores/gc2_bootstrap/freshness.rs`](../../consensus/src/model/stores/gc2_bootstrap/freshness.rs#L123) | `adoption_never_extends_the_original_window_on_restart_or_clock_failure` |
| 追加 | [`consensus/src/model/stores/gc2_bootstrap/trust.rs`](../../consensus/src/model/stores/gc2_bootstrap/trust.rs#L609) | `a_published_companion_lease_is_withdrawn_before_a_durable_stop` |
| 追加 | [`consensus/src/model/stores/gc2_bootstrap/trust.rs`](../../consensus/src/model/stores/gc2_bootstrap/trust.rs#L628) | `a_published_successor_replaces_only_the_previous_issuer_and_staging_is_a_hold` |
| 追加 | [`consensus/src/model/stores/gc2_bootstrap/trust.rs`](../../consensus/src/model/stores/gc2_bootstrap/trust.rs#L652) | `no_idle_worker_is_armed_by_an_unpinned_chain` |
| 追加 | [`consensus/src/model/stores/gc2_bootstrap/trust.rs`](../../consensus/src/model/stores/gc2_bootstrap/trust.rs#L658) | `idle_distribution_and_live_requests_share_one_clock_and_conflicts_survive_restart` |
| 追加 | [`consensus/src/model/stores/gc2_bootstrap/trust.rs`](../../consensus/src/model/stores/gc2_bootstrap/trust.rs#L702) | `idle_missing_source_does_not_block_monitoring_or_recreate_a_lost_marker` |
| 追加 | [`consensus/src/model/stores/gc2_bootstrap/trust.rs`](../../consensus/src/model/stores/gc2_bootstrap/trust.rs#L724) | `a_replaced_custody_directory_never_receives_the_original_owners_record` |
| 追加 | [`consensus/src/model/stores/gc2_bootstrap/trust.rs`](../../consensus/src/model/stores/gc2_bootstrap/trust.rs#L747) | `an_unpublished_or_held_signer_never_resumes_on_marker_recreation` |
| 追加 | [`consensus/src/model/stores/gc2_bootstrap/trust.rs`](../../consensus/src/model/stores/gc2_bootstrap/trust.rs#L764) | `retained_manifest_chain_rejects_missing_or_replaced_predecessor` |
| 追加 | [`consensus/src/model/stores/gc2_bootstrap/trust.rs`](../../consensus/src/model/stores/gc2_bootstrap/trust.rs#L782) | `a_daily_successor_is_not_adopted_and_only_scoped_conflicts_stop_the_signer` |
| 追加 | [`consensus/src/model/stores/gc2_bootstrap/trust.rs`](../../consensus/src/model/stores/gc2_bootstrap/trust.rs#L810) | `a_lost_record_or_an_interrupted_stop_never_reopens_and_distinct_causes_survive` |
| 追加 | [`consensus/src/model/stores/gc2_bootstrap/trust.rs`](../../consensus/src/model/stores/gc2_bootstrap/trust.rs#L832) | `a_missing_distribution_blocks_fresh_bootstrap_but_not_continuous_validation` |
| 追加 | [`consensus/src/model/stores/gc2_bootstrap/trust/mounted.rs`](../../consensus/src/model/stores/gc2_bootstrap/trust/mounted.rs#L209) | `mounted_notice_never_relays_local_references_or_a_rejected_or_duplicate_source` |
| 追加 | [`consensus/src/model/stores/gc2_bootstrap/trust/mounted.rs`](../../consensus/src/model/stores/gc2_bootstrap/trust/mounted.rs#L247) | `notice_mount_excludes_local_stops_symlinks_and_replaced_directories` |
| 追加 | [`consensus/src/model/stores/gc2_bootstrap/trust/review.rs`](../../consensus/src/model/stores/gc2_bootstrap/trust/review.rs#L348) | `selected_review_requires_old_target_export_and_tip_on_one_history` |
| 追加 | [`consensus/src/model/stores/gc2_bootstrap/trust/review.rs`](../../consensus/src/model/stores/gc2_bootstrap/trust/review.rs#L366) | `selected_review_rejects_same_tip_after_import_or_republication` |
| 追加 | [`consensus/src/model/stores/gc2_bootstrap/trust/review.rs`](../../consensus/src/model/stores/gc2_bootstrap/trust/review.rs#L376) | `original_review_requires_every_retained_cause_and_both_operator_pins_and_never_releases` |
| 追加 | [`consensus/src/model/stores/isolated_recovery_v2/adapter.rs`](../../consensus/src/model/stores/isolated_recovery_v2/adapter.rs#L415) | `private_replay_never_reinterprets_success_or_an_unrelated_native_refusal` |
| 追加 | [`consensus/src/model/stores/isolated_recovery_v2/adapter.rs`](../../consensus/src/model/stores/isolated_recovery_v2/adapter.rs#L424) | `quiet_private_replacement_cannot_hide_a_body_row_before_undo` |
| 追加 | [`consensus/src/model/stores/isolated_recovery_v2/adapter.rs`](../../consensus/src/model/stores/isolated_recovery_v2/adapter.rs#L440) | `direct_body_requires_original_witness_parent_and_position` |
| 追加 | [`consensus/src/model/stores/isolated_recovery_v2/adapter.rs`](../../consensus/src/model/stores/isolated_recovery_v2/adapter.rs#L464) | `private_prefix_does_not_guess_anchor_or_successor` |
| 追加 | [`consensus/src/model/stores/isolated_recovery_v2/adapter.rs`](../../consensus/src/model/stores/isolated_recovery_v2/adapter.rs#L489) | `stale_writer_discards_both_success_and_conflict` |
| 追加 | [`consensus/src/model/stores/isolated_recovery_v2/adapter/writer.rs`](../../consensus/src/model/stores/isolated_recovery_v2/adapter/writer.rs#L437) | `restart_requires_a_pinned_prefix_and_undo_requires_the_same_retired_head` |
| 追加 | [`consensus/src/model/stores/palw_state_v2/funding_relay/retire.rs`](../../consensus/src/model/stores/palw_state_v2/funding_relay/retire.rs#L227) | `unused_and_drained_relay_gc_waits_for_both_custody_and_the_final_debit_rollback` |
| 追加 | [`consensus/src/pipeline/virtual_processor/processor/auth_limits.rs`](../../consensus/src/pipeline/virtual_processor/processor/auth_limits.rs#L153) | `retry_only_a_prospective_merge_with_optional_parents_and_complete_sources` |
| 追加 | [`consensus/src/pipeline/virtual_processor/processor/auth_limits.rs`](../../consensus/src/pipeline/virtual_processor/processor/auth_limits.rs#L168) | `merged_accounts_panel_and_evm_replay_the_same_physical_prefix` |
| 追加 | [`consensus/src/pipeline/virtual_processor/processor/palw_pruning_capture_v1/relay.rs`](../../consensus/src/pipeline/virtual_processor/processor/palw_pruning_capture_v1/relay.rs#L73) | `relay_retirement_rechecks_the_same_import_root_and_retention_checkpoint` |
| 追加 | [`consensus/src/pipeline/virtual_processor/utxo_validation/recovery_funds/preflight.rs`](../../consensus/src/pipeline/virtual_processor/utxo_validation/recovery_funds/preflight.rs#L259) | `private_capture_never_reuses_a_missing_nested_or_failed_walk` |
| 追加 | [`consensus/src/processes/transaction_validator/tx_validation_in_header_context.rs`](../../consensus/src/processes/transaction_validator/tx_validation_in_header_context.rs#L399) | `source_cut_is_inclusive_and_replay_uses_the_original_header` |
| 変更 | [`consensus/src/processes/transaction_validator/tx_validation_in_utxo_context/isolated_recovery_v2/tests/paid_window.rs`](../../consensus/src/processes/transaction_validator/tx_validation_in_utxo_context/isolated_recovery_v2/tests/paid_window.rs#L110) | `paid_owner_window_after_both_seven_seat_decisions` |
| 変更 | [`crypto/pq-auth/src/evm/falcon512.rs`](../../crypto/pq-auth/src/evm/falcon512.rs#L446) | `registered_call_cutover_and_external_verification` |
| 追加 | [`crypto/pq-auth/src/evm/metered.rs`](../../crypto/pq-auth/src/evm/metered.rs#L113) | `metered_header_needs_one_matching_review_and_separate_domain` |
| 追加 | [`crypto/pq-auth/src/evm/metered.rs`](../../crypto/pq-auth/src/evm/metered.rs#L160) | `signed_triples_include_static_work_and_suballocate_f003` |
| 追加 | [`crypto/pq-auth/src/verification.rs`](../../crypto/pq-auth/src/verification.rs#L73) | `all_leaf_verifiers_share_both_inclusive_local_bounds` |
| 追加 | [`kaspad/src/daemon/trust_monitor.rs`](../../kaspad/src/daemon/trust_monitor.rs#L186) | `stopped_before_start_never_dispatches_a_check` |
| 追加 | [`kaspad/src/daemon/trust_monitor.rs`](../../kaspad/src/daemon/trust_monitor.rs#L193) | `the_monitor_keeps_observing_when_imports_or_signing_are_held` |
| 追加 | [`kaspad/src/daemon/trust_monitor.rs`](../../kaspad/src/daemon/trust_monitor.rs#L214) | `stopping_waits_for_the_in_flight_check_without_dispatching_a_second_one` |
| 変更 | [`kaspad/src/palw_panel/p2_7_disclosure_policy.rs`](../../kaspad/src/palw_panel/p2_7_disclosure_policy.rs#L612) | `the_tick_answers_da_sessions_and_keeps_what_it_answers_from` |
| 変更 | [`kaspad/src/palw_panel/seat_r_tests.rs`](../../kaspad/src/palw_panel/seat_r_tests.rs#L1684) | `the_foreign_retention_keeps_a_live_claims_material_past_the_age_bound` |
| 変更 | [`kaspad/src/palw_panel/seat_s_tests.rs`](../../kaspad/src/palw_panel/seat_s_tests.rs#L979) | `r2_the_prune_keeps_a_live_liability_claims_files` |
| 変更 | [`kaspad/src/palw_producer.rs`](../../kaspad/src/palw_producer.rs#L4888) | `attempt_capture_preserves_the_unbudgeted_volume_reserve` |
| 変更 | [`kaspad/src/palw_producer/retention_hold.rs`](../../kaspad/src/palw_producer/retention_hold.rs#L85) | `failed_publication_holds_possible_partial_output_and_releases_unused_quote` |
| 追加 | [`kaspad/src/palw_retention/retire.rs`](../../kaspad/src/palw_retention/retire.rs#L102) | `interrupted_intent_never_authorizes_a_replacement_or_credits_missing_bytes` |
| 追加 | [`kaspad/src/palw_retention/retire.rs`](../../kaspad/src/palw_retention/retire.rs#L127) | `range_reader_and_changed_ledger_veto_retirement_until_fresh_recheck` |
| 追加 | [`kaspad/src/palw_retention/retire.rs`](../../kaspad/src/palw_retention/retire.rs#L161) | `two_claims_release_only_the_last_link_after_appeal_and_reorg` |
| 追加 | [`kaspad/src/palw_retention/retire.rs`](../../kaspad/src/palw_retention/retire.rs#L182) | `reclaim_is_bounded_by_both_last_link_and_observed_headroom` |
| 追加 | [`kaspad/src/palw_retention/retire.rs`](../../kaspad/src/palw_retention/retire.rs#L192) | `panel_duty_refresh_protects_both_janitors_through_last_owner` |
| 変更 | [`kaspad/src/palw_tb1_holder/ready_fees.rs`](../../kaspad/src/palw_tb1_holder/ready_fees.rs#L1485) | `panel_material_resumes_empty_pages_and_restarts_at_new_tip` |
| 追加 | [`kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs/measurement.rs`](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs/measurement.rs#L166) | `selected_registration_distinguishes_order_and_exact_tip_even_when_daa_is_unchanged` |
| 追加 | [`mining/src/manager.rs`](../../mining/src/manager.rs#L3192) | `pq_nonce_precedes_verification_on_rpc_relay_and_publication_change` |
| 追加 | [`mining/src/manager.rs`](../../mining/src/manager.rs#L3250) | `current_pq_duplicate_never_renews_or_reuses_a_sibling_authority` |
| 追加 | [`mining/src/manager.rs`](../../mining/src/manager.rs#L3268) | `busy_pq_sender_is_retryable_without_touching_selected_pending` |
| 追加 | [`mining/src/manager/pq_work.rs`](../../mining/src/manager/pq_work.rs#L152) | `four_heavy_local_verifications_fill_the_scratch_limit_without_adding_a_queue` |
| 追加 | [`mining/src/manager/pq_work.rs`](../../mining/src/manager/pq_work.rs#L165) | `raw_shape_must_match_the_selected_lease_before_any_verification` |
| 追加 | [`mining/src/manager/pq_work.rs`](../../mining/src/manager/pq_work.rs#L184) | `sender_and_global_work_are_reserved_before_checks_and_released_on_error` |
| 追加 | [`misaka/apps/cli/src/paid_submission/falcon.rs`](../../misaka/apps/cli/src/paid_submission/falcon.rs#L623) | `falcon_help_separates_abi_compatibility_from_account_authorization` |
| 追加 | [`misaka/apps/cli/src/paid_submission/falcon/limits.rs`](../../misaka/apps/cli/src/paid_submission/falcon/limits.rs#L67) | `omitted_limits_preserve_legacy_review_but_explicit_zero_is_a_separate_intent` |
| 追加 | [`misaka/apps/cli/src/paid_submission/falcon/limits.rs`](../../misaka/apps/cli/src/paid_submission/falcon/limits.rs#L79) | `manifest_limits_require_two_exact_triples_without_duplicate_or_null` |
| 変更 | [`misaka/apps/cli/src/paid_submission/falcon/migration.rs`](../../misaka/apps/cli/src/paid_submission/falcon/migration.rs#L167) | `legacy_call_selects_only_the_canonical_writer_and_exact_deadline` |
| 変更 | [`misaka/apps/cli/src/paid_submission/falcon/outbox.rs`](../../misaka/apps/cli/src/paid_submission/falcon/outbox.rs#L690) | `restored_terms_bind_full_account_recipient_generation_and_gas` |
| 変更 | [`misaka/apps/cli/src/paid_submission/falcon/owner_inventory.rs`](../../misaka/apps/cli/src/paid_submission/falcon/owner_inventory.rs#L184) | `owner_inventory_counts_each_hold_once_and_preserves_integer_amounts` |
| 追加 | [`misaka/apps/cli/src/paid_submission/falcon/owner_inventory.rs`](../../misaka/apps/cli/src/paid_submission/falcon/owner_inventory.rs#L218) | `rotation_amounts_keep_unknown_generation_freeze_and_unindexed_scripts_distinct_from_zero` |
| 追加 | [`misaka/evm/core/src/mldsa_verify/work.rs`](../../misaka/evm/core/src/mldsa_verify/work.rs#L159) | `caught_second_f003_reverts_root_storage_and_logs_but_keeps_nonce_and_gas` |
| 追加 | [`misaka/evm/core/src/mldsa_verify/work.rs`](../../misaka/evm/core/src/mldsa_verify/work.rs#L212) | `legacy_work_is_observed_without_new_limits_and_oog_retains_its_result` |
| 追加 | [`misaka/evm/core/src/sim.rs`](../../misaka/evm/core/src/sim.rs#L254) | `failed_f003_call_pays_before_checking_the_witness` |
| 変更 | [`misaka/evm/core/src/trace.rs`](../../misaka/evm/core/src/trace.rs#L1101) | `falcon_cutover_preserves_sender_and_nonce_and_replays_once` |
| 追加 | [`misaka/palw/positive-contract/tests/funding_relay.rs`](../../misaka/palw/positive-contract/tests/funding_relay.rs#L651) | `pending_relay_capacity_replays_the_original_custody_tail_without_retiring_the_package` |
| 追加 | [`misaka/palw/remote/src/delivery.rs`](../../misaka/palw/remote/src/delivery.rs#L328) | `cold_retries_and_independent_receivers_share_the_tightest_window` |
| 追加 | [`misaka/palw/remote/src/delivery.rs`](../../misaka/palw/remote/src/delivery.rs#L342) | `full_interval_lower_bound_includes_quiet_receivers_outside_the_busiest_window` |
| 追加 | [`misaka/palw/remote/src/delivery.rs`](../../misaka/palw/remote/src/delivery.rs#L357) | `observed_speed_cannot_supply_a_missing_or_zero_cap_or_reset_a_job` |
| 追加 | [`misaka/palw/remote/src/delivery.rs`](../../misaka/palw/remote/src/delivery.rs#L375) | `independent_limits_cover_handoffs_and_never_silently_drop_a_path` |
| 追加 | [`misaka/palw/remote/src/delivery/runtime/selected/tests.rs`](../../misaka/palw/remote/src/delivery/runtime/selected/tests.rs#L60) | `native_delivery_cannot_spend_a_forecast_or_reset_on_different_exec_or_model` |
| 追加 | [`misaka/palw/remote/src/delivery/runtime/selected/tests.rs`](../../misaka/palw/remote/src/delivery/runtime/selected/tests.rs#L99) | `selected_review_debits_only_its_own_turn_and_rechecks_four_roots` |
| 追加 | [`misaka/palw/remote/src/delivery/runtime/selected/tests.rs`](../../misaka/palw/remote/src/delivery/runtime/selected/tests.rs#L165) | `common_plan_reopens_all_native_slots_without_a_second_debit_and_requires_selected_receipts` |
| 追加 | [`misaka/palw/remote/src/delivery/runtime/selected/tests.rs`](../../misaka/palw/remote/src/delivery/runtime/selected/tests.rs#L290) | `a_review_booking_never_implicitly_supplies_a_unix_clock` |
| 追加 | [`misaka/palw/remote/src/delivery/runtime/sites/tests.rs`](../../misaka/palw/remote/src/delivery/runtime/sites/tests.rs#L55) | `site_debits_match_original_and_exclude_foreign_slots_after_restart` |
| 追加 | [`misaka/palw/remote/src/delivery/runtime/sites/tests.rs`](../../misaka/palw/remote/src/delivery/runtime/sites/tests.rs#L84) | `reverse_traffic_does_not_borrow_unused_forward_credit` |
| 追加 | [`misaka/palw/remote/src/delivery/runtime/sites/tests.rs`](../../misaka/palw/remote/src/delivery/runtime/sites/tests.rs#L101) | `reopened_transfer_cannot_reuse_time_before_the_latest_completion` |
| 追加 | [`misaka/palw/remote/src/delivery/runtime/sites/tests.rs`](../../misaka/palw/remote/src/delivery/runtime/sites/tests.rs#L115) | `all_site_paths_preserve_physical_and_sequential_budgets` |
| 追加 | [`misaka/palw/remote/src/delivery/runtime/sites/tests.rs`](../../misaka/palw/remote/src/delivery/runtime/sites/tests.rs#L143) | `job_snapshot_keeps_disjoint_owner_debits_failed_retries_and_idle_allowance` |
| 追加 | [`misaka/palw/remote/src/delivery/runtime/sites/tests.rs`](../../misaka/palw/remote/src/delivery/runtime/sites/tests.rs#L195) | `shared_link_counts_each_receiver_and_reverse_once_with_period_evidence` |
| 追加 | [`misaka/palw/remote/src/delivery/runtime/sites/tests.rs`](../../misaka/palw/remote/src/delivery/runtime/sites/tests.rs#L243) | `external_cold_booking_checked_again_before_each_use` |
| 追加 | [`misaka/palw/remote/src/delivery/runtime/sites/tests.rs`](../../misaka/palw/remote/src/delivery/runtime/sites/tests.rs#L275) | `provider_charges_real_directory_publication_and_original_replay_by_path` |
| 追加 | [`misaka/palw/remote/src/delivery/runtime/sites/tests.rs`](../../misaka/palw/remote/src/delivery/runtime/sites/tests.rs#L344) | `independent_container_sources_reopen_only_the_exact_model_and_original_peers` |
| 追加 | [`misaka/palw/remote/src/delivery/runtime/sites/tests.rs`](../../misaka/palw/remote/src/delivery/runtime/sites/tests.rs#L421) | `archive_reconnect_keeps_selected_reservation_peer_and_exact_stream_debits` |
| 追加 | [`misaka/palw/remote/src/delivery/runtime/sites/tests.rs`](../../misaka/palw/remote/src/delivery/runtime/sites/tests.rs#L545) | `worker_capture_publication_and_readback_keep_original_retention_and_used_routes` |
| 追加 | [`misaka/palw/remote/src/delivery/runtime/tests.rs`](../../misaka/palw/remote/src/delivery/runtime/tests.rs#L33) | `metered_delivery_spends_before_io_and_reopens_without_refilling_attempts` |
| 追加 | [`misaka/palw/remote/src/delivery/runtime/tests.rs`](../../misaka/palw/remote/src/delivery/runtime/tests.rs#L61) | `changed_scope_or_torn_meter_is_never_fresh_capacity` |
| 追加 | [`misaka/palw/remote/src/delivery/runtime/tests.rs`](../../misaka/palw/remote/src/delivery/runtime/tests.rs#L79) | `evidence_directory_attempts_bind_the_claim_and_are_charged_even_for_a_missing_manifest` |
| 追加 | [`misaka/palw/remote/src/delivery/runtime/tests.rs`](../../misaka/palw/remote/src/delivery/runtime/tests.rs#L126) | `metered_retention_extension_keeps_the_old_manifest_until_new_chunks_exist` |
| 追加 | [`misaka/palw/remote/src/delivery/runtime/tests.rs`](../../misaka/palw/remote/src/delivery/runtime/tests.rs#L180) | `observations_follow_retries_handoff_and_unknown_debits_across_reopen` |
| 追加 | [`misaka/palw/remote/src/delivery/runtime/tests.rs`](../../misaka/palw/remote/src/delivery/runtime/tests.rs#L224) | `changed_or_truncated_observations_never_replace_a_transfer_or_refill_credit` |
| 追加 | [`misaka/palw/remote/src/delivery/runtime/tests.rs`](../../misaka/palw/remote/src/delivery/runtime/tests.rs#L248) | `curl_counters_distinguish_header_body_and_unobserved_transfers` |
| 追加 | [`misaka/palw/remote/src/delivery/runtime/tests.rs`](../../misaka/palw/remote/src/delivery/runtime/tests.rs#L266) | `http_evidence_keeps_request_and_response_frames_separate_from_body_budget` |
| 変更 | [`misaka/palw/remote/src/material_recovery_ack_v2.rs`](../../misaka/palw/remote/src/material_recovery_ack_v2.rs#L542) | `one_signed_ack_survives_reopen_and_retires_only_from_its_exact_current_checkpoint` |
| 追加 | [`misaka/palw/remote/src/monetary_material.rs`](../../misaka/palw/remote/src/monetary_material.rs#L1169) | `provider_replacement_never_budgets_a_shared_discount` |
| 追加 | [`misaka/palw/remote/src/monetary_material_gc_publication_tests.rs`](../../misaka/palw/remote/src/monetary_material_gc_publication_tests.rs#L122) | `shared_claim_appeal_reorg_and_interrupted_last_release_publish_once` |
| 変更 | [`misaka/palw/remote/src/registered_artifact.rs`](../../misaka/palw/remote/src/registered_artifact.rs#L355) | `cold_hook_observes_its_callers_registration_or_execution_stage` |
| 変更 | [`misaka/palw/remote/src/registered_container.rs`](../../misaka/palw/remote/src/registered_container.rs#L343) | `bounded_http_ranges_stream_the_last_short_piece_and_reject_out_of_bounds` |
| 変更 | [`misaka/palw/remote/src/tb1_exposure/exec_input/end_store.rs`](../../misaka/palw/remote/src/tb1_exposure/exec_input/end_store.rs#L183) | `refuses_new_disclosures_but_rechecks_existing_bytes_under_pressure` |
| 追加 | [`misaka/palw/remote/src/tb1_exposure/exec_input/managed_archive_gc.rs`](../../misaka/palw/remote/src/tb1_exposure/exec_input/managed_archive_gc.rs#L701) | `live_claim_readers_exclude_retirement_until_the_last_transfer_closes` |
| 追加 | [`misaka/palw/remote/src/tb1_exposure/exec_input/managed_archive_gc.rs`](../../misaka/palw/remote/src/tb1_exposure/exec_input/managed_archive_gc.rs#L771) | `restarted_gc_rejects_relabelled_totals_and_conflicting_complete_copies` |
| 追加 | [`misaka/palw/remote/src/tb1_exposure/exec_input/managed_archive_gc.rs`](../../misaka/palw/remote/src/tb1_exposure/exec_input/managed_archive_gc.rs#L876) | `resumed_gc_rejects_one_inode_claiming_two_different_sealed_payloads` |
| 追加 | [`rpc/eth/src/lib.rs`](../../rpc/eth/src/lib.rs#L1914) | `candidate_work_distinguishes_skipped_unmetered_and_failed_checks` |
| 追加 | [`utils/src/storage_budget/volume.rs`](../../utils/src/storage_budget/volume.rs#L176) | `concurrent_attempts_preserve_margin_and_release_refused_growth` |
| 追加 | [`utils/src/storage_budget/volume.rs`](../../utils/src/storage_budget/volume.rs#L193) | `separate_volumes_and_equal_margins_do_not_cancel_each_other` |
| 追加 | [`utils/src/storage_budget/volume.rs`](../../utils/src/storage_budget/volume.rs#L205) | `unbudgeted_rechecks_partial_writes_and_preserves_the_initial_quote` |

## PythonとNode SDK

オフライン算術・記録照合とバインディングの回帰。以下はRustの件数に含めない。

- [`test_inclusive_exact_bound_and_adjacent_integer`](../../scripts/ops/test_t13_court_economics.py#L33)
- [`test_two_independent_reports_must_match_the_exact_dataset`](../../scripts/ops/test_t13_court_economics.py#L42)
- [`test_control_transitivity_repeated_cause_and_missing_stratum_hold`](../../scripts/ops/test_t13_court_economics.py#L54)
- [`test_currency_repeats_the_original_four_axes_without_conversion`](../../scripts/ops/test_t13_court_economics.py#L67)
- [`test_zero_margin_and_understated_coalition_returns_fail`](../../scripts/ops/test_t13_court_economics.py#L80)
- [`test_complete_grid_per_machine_temperature_repeat_and_condition`](../../scripts/ops/test_t13_market_measurements.py#L170)
- [`test_missing_replaced_or_detached_evidence_holds`](../../scripts/ops/test_t13_market_measurements.py#L180)
- [`test_individual_peaks_are_not_a_joint_peak_or_concurrent_gc`](../../scripts/ops/test_t13_market_measurements.py#L195)
- [`test_pruned_and_archival_preserve_the_same_history_and_pending_ledger`](../../scripts/ops/test_t13_market_measurements.py#L230)
- [`test_managed_gc_requires_one_allocation_per_inode_and_real_volume_recovery`](../../scripts/ops/test_t13_market_measurements.py#L244)
- [`test_managed_gc_checks_shared_contents_and_journal_bounds_before_retry`](../../scripts/ops/test_t13_market_measurements.py#L265)
- [`test_managed_gc_allows_an_empty_hot_volume_but_pins_the_cold_device`](../../scripts/ops/test_t13_market_measurements.py#L287)
- [`test_missing_duplicate_foreign_trial_or_different_hardware`](../../scripts/ops/test_t13_market_measurements.py#L318)
- [`test_fixed_market_contract_and_exact_matrix`](../../scripts/ops/test_t13_market_measurements.py#L336)
- [`test_nearest_rank_independent_limits_one_nanosecond`](../../scripts/ops/test_t13_market_measurements.py#L351)
- [`test_no_throughput_loss_substitution_or_new_miss`](../../scripts/ops/test_t13_market_measurements.py#L363)
- [`test_protected_long_history_and_recheck_before_resumption`](../../scripts/ops/test_t13_market_measurements.py#L373)
- [`test_an_earlier_blocker_requires_a_pinned_reason`](../../scripts/ops/test_t13_market_measurements.py#L382)
- [`test_restore_does_not_reset_time_bytes_or_operations`](../../scripts/ops/test_t13_market_measurements.py#L395)
- [`test_host_disagreement_and_changed_external_effects`](../../scripts/ops/test_t13_market_measurements.py#L412)
- [`test_branch_reversal_and_closing_improvement`](../../scripts/ops/test_t13_market_measurements.py#L426)
- [`test_replacement_and_simultaneous_limits_not_reset`](../../scripts/ops/test_t13_market_measurements.py#L435)
- [`nativeHeaderWidth`](../../wasm/tests/t13-header-width.cjs)
