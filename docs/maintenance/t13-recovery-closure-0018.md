# RFC-0018　同一Genesisでの保存・復元と解放

[統合85の仕様決定](t13-spec-decisions-85.md)により該当行を実装残に更新。既存の入口と回帰名は変更前の参照先を含む。

[規範](../rfc/0018-storage-pruning-and-ibd.md)・[ADR](../adr/0018-bounded-storage-pruning-and-ibd.md)・[共通条件](t13-rfc-closure.md)。分岐元 `8b22eee2546959ab57eea52c2268e6e17d299a8d`。表の「共通」はDevnet・Testnet・Mainnetに同じ契約が発効した場合を指す。GC2は採択済みprofileを設定した範囲に限定。元契約は受付時の署名・義務・上限が判断基準。採択済みの未発効設計と公開設定を別に扱う。

85行中、対象外5行。分母80件のうち静的な実装確認77件、実装残1件、接続待ち2件、仕様決定待ち0件。試験名はコードの照合先であり実行結果を示さない。ADRの同じ義務、末尾の受入8行は重複加算しない。§9は既存形式の実装と保存互換だけを確認した。

## 復元経路

- [通常IBD](../../protocol/flows/src/ibd/flow.rs) は取込中の所有者と完了epochを固定する。[昇格](../../consensus/src/consensus/ctl.rs) は実DBの完了記録、WAL、checkpoint、Falconと資料を再検査。[管理層](../../components/consensusmanager/src/lib.rs) は既存の現用世代と交代条件を確認し、永続所有者の確定後に現用を交換する。切替結果を確定できなければ両世代を保全する。
- [GC2の独立世代](../../consensus/src/consensus/factory/gc2_recovery.rs) は従前の認証履歴・供給資料・実行状態・全root・容量・実DB識別を順に照合する。完成宣言に必須資料がない持込世代は昇格を拒否する。稼働中の不足は[取得再開](../../consensus/src/consensus/gc2_material_gate.rs)で補う。同期不能とブロック無効は別判定。
- [再編範囲](../../consensus/src/consensus/material_reorg.rs) は選択中の義務、確定済み親の受領書、再編可能な兄弟枝を区別する。計画時の上限は16,384ブロックと差分64 MiB。超過時にはファイルを残す。GC2世代、取込epoch、DB sequence、保管主体全件が揃うときだけ削除を実行する。
- [物理保存](../../consensus/core/src/palw_material_provider_file.rs) のMRF1はローカル限定。先頭64 bytes以外の一致部分を最大4,096範囲まで比較し、縮小する場合だけ参照にする。索引予約・別出力が確保できなければ全量形式を使う。復元時は全展開長を制限し、元のscope、委任、署名対象、各位置を既存のreaderで再検証する。ファイル自体に対する監査署名は実際の保存bytesに結び付く。旧ファイルを一括変換しない。旧バイナリへの巻戻しではMRF1を直接読めないため互換のある保全世代を使う。
- [ノード回収](../../kaspad/src/palw_retention/retire.rs) の意図は永続化する。再開で許可を再利用しない。結果はディレクトリごとに直近一件。物理空き差は同時書込み・snapshotにも影響されるため、最後のlinkの割当量と空き増分の小さい側までを報告する。署名・原本・曝露journalにこの手順を適用しない。

## 要件別台帳

| 要件ID・根拠節・版 | 採択状態・対象網・受付境界 | 入力・権限・時計・上限 | 通常入口→消費先 | 保存・undo・再開 | 外部観測と拒否理由 | 回帰名と期待値 | 実装commit・判定・残件 |
|---|---|---|---|---|---|---|---|
| 0018/1/保存集合 | 共通 | 未消費権利・責任・原署名 | palw_state_v2→capture_pruning_point_palw_state_while_v1 | tip・delta・認証済みsnapshot | 未決は枝ごと復元 | `a_disputed_claim_round_trips_through_the_snapshot_a_node_restarts_from` 未決維持 | `8b22eee254` 実装確認 |
| 0018/1/終端cache | 共通 | 責任終端・参照・reorg | material_reorg_pinned→prune_guarded | 現用世代と再編可能delta | 消失・読取不能を区別 | `retention_read_failure_pins_files_during_planning_and_immediately_before_pruning` 再照会失敗で保持 | `5a44b957cf` 実装確認 |
| 0018/1/旧実行版 | 元契約 | descriptor・rule世代・旧checker | historical_fold_v1→apply_delta_v2 | 旧契約と仕事キーを再読 | 旧ルールを最新で代用しない | `a_claim_accepted_before_the_fence_keeps_its_old_ruleset_and_a_later_one_needs_its_reservation` 発効前後を分離 | `8b22eee254` 実装確認 |
| 0018/1/新規モデル更新 | 将来 | 更新mappingと旧新仕事 | RFC0007 §§10〜15 | 未発効 | 旧記録を保存 | `なし` 将来候補 | `8b22eee254` 対象外・採択後に新旧写像を再照合 |
| 0018/1/権限と消費 | Falcon | suite・政策・口座・nonce・債務 | check_pq_restored_state→check_fresh_falcon_restore | 親・現在・支出差分 | 異なる鍵世代は拒否 | `staged_predecessor_binds_state_to_local_durable_and_audited_roots` 同一親のみ | `83d78fe046` 実装確認 |
| 0018/2/生存集合 | 共通 | hot・cold・staging・Court・TRACE | gc_expired_prefix_history→with_material_gc_v1 | pruning point所有・checkpoint | import中は延期 | `periodic_prefix_gc_drains_a_fixed_checkpoint_without_expiring_its_boundary` 境界を保護 | `8b22eee254` 実装確認 |
| 0018/2/剪定条件 | 共通 | frontier・material_until・他行参照 | with_pruning_snapshots_before_delete_while_v1→capture_pruning_point_palw_state_while_v1 | 確定点とepochを固定 | 同じ点の別importを拒否 | `pruning_capture_same_point_new_import_epoch_refuses_stale_publication` 旧許可失効 | `8b22eee254` 実装確認 |
| 0018/3/認証付き行アクセス | 提案 | root変更・範囲の完全性 | 既存root維持 | 従来spill | 提案を新規受付しない | `なし` 承認前 | `8b22eee254` 対象外・新root未採択 |
| 0018/4/先頭認証 | 行stream | witness header・collection preimage | request_pruning_point_palw_state→palw_accept_row_stream_generation_v1 | 最初のchunkで照合 | peerの異常と区別 | `rfc37_real_peer_wrong_preimage_stops_before_requesting_the_next_chunk` 次chunkを取らない | `8b22eee254` 実装確認 |
| 0018/4/範囲と順序 | 行stream | label・offset・count・projection | palw_accept_row_stream_generation_v1→palw_visit_row_spill_v1 | 有界なspillと終端 | 欠落や不正framingを拒否 | `actual_verifier_spill_visits_identical_rows_and_exact_budget` 順序・境界一致 | `8b22eee254` 実装確認 |
| 0018/4/全体整合 | 行stream | 合成root・内部参照 | import_pruning_point_palw_snapshot→completed_staging_import | 検査完了前はstaging | 未検証を公開しない | `rfc37_retained_source_tcp_rows_full_import_new_block_and_cold_reopen` 取込後に新ブロック受理 | `8b22eee254` 実装確認 |
| 0018/4/容量拒否 | 行stream | disk・native RAM | row_stream_error→ProtocolError | 受信側で再開 | local拒否をpeer不正から区別 | `row_snapshot_native_refusal_keeps_the_typed_local_capacity_cause` 型付き拒否 | `8b22eee254` 実装確認 |
| 0018/4/旧peer | 元契約 | 交渉済み版・旧chunk | request_pruning_point_palw_state→palw_snapshot_chunks | 元形式で検証 | 新wire強制なし | `retained_source_tcp_pruned_ibd_publishes_real_staging_and_relays_one_new_block` Pruned昇格 | `8b22eee254` 実装確認 |
| 0018/5/有限世代 | 共通 | active・previous・staging | prepare_import→commit_staging_owner | 登録済み所有者だけを切替 | 未登録を回収しない | `initial_allocation_never_adopts_or_reclaims_an_unregistered_generation` 所有者不変 | `8b22eee254` 実装確認 |
| 0018/5/VERIFIED | GC2 | PENDING・CHECKING・DB identity | Import::commit→Generation::verify | WAL同期と管理画像切替 | 曖昧な書込みは前後を再読 | `ambiguous_switch_retries_only_the_exact_prior_image_and_recognizes_the_synced_result` 別DBを採用しない | `8b22eee254` 実装確認 |
| 0018/5/再開 | 共通 | 完了epochと元インスタンス | StagingConsensus::try_commit_if→Ctl::try_make_active | 選択権切替後に旧世代退任 | 不定時は両世代保全 | `interrupted_staging_publication_reconciles_only_exact_synced_owners` 確定画像だけ使用 | `8b22eee254` 実装確認 |
| 0018/5/宣言 | GC2 | Genesis・network・profile・binary・schema | Generation::verify_inventory→verify_recovery_v1 | tip・DAA・状態root・pin・page digest | 宣言欠落は保留 | `candidate_requires_complete_unambiguous_binary_metadata` 曖昧な候補拒否 | `8b22eee254` 実装確認 |
| 0018/5/複製上限 | GC2 | 世代数・共有extent・空き | staging_headroom→Import::measured | 中断世代も予算へ含める | 不足時は同じ頁から再開 | `resumed_pages_are_charged_once_and_keep_reopen_space` 二重予約なし | `8b22eee254` 実装確認 |
| 0018/5/独立backup | GC2 | export数・旧世代 | Generation::candidate→export | 兄弟世代も上限対象 | 未完複製も集計 | `export_generation_limit_counts_interrupted_and_complete_siblings` 過剰作成拒否 | `8b22eee254` 実装確認 |
| 0018/6/圧縮 | 共通 | 認証済み元bytesとschema | recovery/pages→verify_inventory | 伸張・checksum・旧版 | 不完全な圧縮を拒否 | `shared_pages_survive_rotation_and_reject_incomplete_compression` 再openで同一 | `8b22eee254` 実装確認 |
| 0018/6/増分保存 | 共通 | block別journal・親子root | historical_fold_v1→apply_delta_v2／revert_delta_v2 | 差分と近いcheckpoint | 欠落時に別枝を流用しない | `a_missing_delta_under_the_tip_is_recovered_from_the_pruning_snapshot` 検査済み基底で復元 | `8b22eee254` 実装確認 |
| 0018/6/GC順序 | 共通 | 候補・reader・writer・参照 | prune_guarded→Intent::prepare→with_material_gc_cut→finish | 同期済み意図と直近結果 | 失敗分の増枠なし | `interrupted_intent_never_authorizes_a_replacement_or_credits_missing_bytes` 再開時再判定 | `5a44b957cf` 実装確認 |
| 0018/6/受付制限 | 共通 | 既存pin・使用量・保護枠 | AttemptStorage::acquire→reserve_panel_write | writer間の予約と実測引継ぎ | 不足は新規を保留 | `concurrent_attempts_preserve_margin_and_release_refused_growth` 元義務維持 | `d73dfe7358` 実装確認 |
| 0018/6/資源目標 | 運用 | 状態量・期間・IBD一時量 | StorageBudget::refresh_measurement→snapshot | ホスト別の容量記録 | 30GB保証なし | `staging_startup_reports_physical_shortfall_and_preserves_active_data_on_retry` 実測待ち | `8b22eee254` 実装確認 |
| 0018/7/一回性 | 元契約 | Ticket・Final・予約と会計 | apply_delta_v2→revert_delta_v2 | 権利と選択枝別の消費記録 | 剪定で抽選権を戻さない | `dos_g2_pruning_every_ticket_does_not_reopen_the_lottery` 再利用拒否 | `8b22eee254` 実装確認 |
| 0018/7/outbox | 元契約 | 署名原文・支払入力・scope | Debits::book_group→Image::resume→verify_row | guard・witness・signedを保持 | 依存喪失で再送停止 | `independent_journals_contend_as_whole_groups_and_reopen_only_exact_debits` 同一原本のみ | `8b22eee254` 実装確認 |
| 0018/7/曝露 | TB1 | VoteKey・PermitId・既公開share | action_journal→verify_held | 枝のundoから分離 | 履歴不明の回を隔離 | `fast_final_permit_verifies_signature_branch_fee_capacity_and_one_time_right` 同一権の再行使不可 | `8b22eee254` 実装確認 |
| 0018/7/更新投票 | 将来 | MODEL_RULE_UPDATE | RFC0007 §§10〜15 | 署名と選択mappingを分離 | 未発効 | `なし` 未採択 | `8b22eee254` 対象外・将来候補 |
| 0018/8/同期一致 | 共通 | Archival・Prunedとcold | request_pruning_point_palw_state→validate_maturity_import_utxos_v1 | 選択rootと後続操作 | 元資料・履歴不足で停止 | `round16_cold_terminal_receiver_matches_archive` 再起動後一致 | `8b22eee254` 実装確認 |
| 0018/8/容量観測 | 運用 | 論理長・占有・一件増分・peak | StorageBudget→report_reclaim | compactionとsnapshotを分計 | 実解放量とunlinkを区別 | `reclaim_is_bounded_by_both_last_link_and_observed_headroom` 計測不能なら0 | `5a44b957cf` 実装確認 |
| 0018/9.1/要素と版 | 同一網 | canonical UTXO・元DAA | MuHash::new_with_scheme→finalize | LegacyV1とShake256V2の既定形式 | 二方式を混ぜない | `independent_vectors_preserve_v1_and_pin_the_full_input_v2_map` 固定ベクトルと一致 | `8b22eee254` 実装確認 |
| 0018/9.1/lane順序 | 同一網 | 4096 bytes・u32 little endian | add_element_builder→finalize | 加除後も同じ版で保存 | 並列と逐次で同値 | `v2_streaming_parallel_add_and_remove_agree_with_independent_roots` 順序非依存 | `8b22eee254` 実装確認 |
| 0018/9.2/発効境界 | 元契約 | 受理側DAAと設定 | multiset_for_utxo_view_v2→候補・通常受理 | 過去headerを保持 | 既定profileを変更しない | `utxo_commitment_v2_activation_is_explicit_and_boundary_exact` 境界一致 | `8b22eee254` 実装確認 |
| 0018/9.2/親全体 | 元契約 | 旧親view全行と正逆差分 | multiset_for_utxo_view_v2→親commitment照合 | 置換・消費済みを除き再構成 | 旧root・読取不一致で停止 | `utxo_commitment_v2_rehashes_old_unspent_rows_and_composed_reorg_views` 未使用旧出力も反映 | `8b22eee254` 実装確認 |
| 0018/9.2/境界再編 | 元契約 | virtual・template・retry | calculate_utxo_state_relatively_inner_v1→multiset_for_utxo_view_v2 | reverse後に親viewを再計算 | 旧header上書きなし | `utxo_commitment_v2_pipeline_crosses_fork_rebuilds_branches_and_cold_reopens` 両方向で一致 | `8b22eee254` 実装確認 |
| 0018/9.2/部分結合 | 共通 | 空状態を含む方式の組 | MuHashScheme→結合検査 | 不一致時不変 | 異版結合拒否 | `mixed_schemes_fail_before_mutating_including_empty_states` 変更前に停止 | `8b22eee254` 実装確認 |
| 0018/9.3/版付き保存 | 共通 | V1 4096・V2 tag2と4096 | serialize_versioned→deserialize_versioned | 旧rawは旧形式限定 | 切詰め・未知tag拒否 | `versioned_codec_rejects_unknown_tags_and_noncanonical_lengths` 再openで版維持 | `8b22eee254` 実装確認 |
| 0018/9.3/管理DB | 同一網 | v8→v9 metadata | prepare_writable_for_startup→prepare_writable_version | 同期後に書込み・pointer維持 | 新しい未知版は停止 | `independent_management_readers_observe_committed_version_mode_and_staging` 既存世代を保存 | `8b22eee254` 実装確認 |
| 0018/9.3/剪定点 | 共通 | header自身のDAA・全staging行 | import_commitment→completed_staging_import | lock後の実表を再計算 | streamと実表の不一致拒否 | `utxo_commitment_v2_pruning_import_checks_scheme_and_actual_staged_rows` 両root必須 | `8b22eee254` 実装確認 |
| 0018/9.4/評価表示 | 共通 | 既存方式の互換範囲 | 設定→versioned codec | 実装の同一性のみを判定 | 安全強度を保証しない | `utxo_commitment_v2_is_not_armed_by_shipped_presets` 公表値を追加しない | `8b22eee254` 実装確認 |
| 0018/10/後発参加 | 共通 | 元Claim・Panel署名・case・回収元 | palw_qf1_missing_original_page→material_resume | 欠落範囲から再認証 | 過去成功を本文に代用しない | `g14_canonical_panel_withheld_material_is_a_demand_from_a_pruned_import_node_then_a_default` 元契約の期限で処理 | `8b22eee254` 実装確認 |
| 0018/10/採掘再開 | TB1 | Genesis・登録tx・slot・EXEC | certified_window→tb1_exec_close_receipt | 同じ署名束とfreeze原本 | close消失で同じ回を再抽選しない | `gc2_freeze_resume_preserves_signature_and_refuses_another_assignment` 原本以外を拒否 | `8b22eee254` 実装確認 |
| 0018/GC2/受付時点 | 元契約 | 新規登録・元profile・係属義務 | gc2_virtual_ledger_tip_store_v1→palw_v2_reader_state | 旧時計・署名・金額を維持 | 後発版への読替え拒否 | `fast_final_signed_wrapper_round_trip_is_distinct_from_gc2_and_legacy` 版混在可 | `8b22eee254` 実装確認 |
| 0018/GC2/独立起点 | GC2 | network・Genesis・profile・選択block・根 | require_pruned_adoption_v1→checkpoint_matches | 独立採択と認証index・未決資料照合 | 候補の古い署名とモデルBFTだけでは認めない | `staged_predecessor_rejects_equal_daa_fork_stale_header_and_activation` 別枝拒否 | `8b22eee254` 実装確認 |
| 0018/GC2/鮮度 | GC2 | 採択時刻・許容期間 | freshness::ready→gc2_checkpoint_ready_v1 | 再起動後も元期限 | 期限超過・資料欠落で外部確定保留 | `adoption_never_extends_the_original_window_on_restart_or_clock_failure` latest代用なし | `8b22eee254` 実装確認 |
| 0018/GC2/完全再実行 | 別モード | 全履歴・仕事・TB1・資本・一回性 | verify_recovery_v1は採択起点あり | 完全履歴モードの自動選択なし | 起点不要の検証を標榜しない | `なし` 別モード | `8b22eee254` 対象外・公開方式の採択なし |
| 0018/GC2/原本 | GC2 | WorkContext・Original・四Root・Ticket・G14 | check_cold_materials→observe_material_page | 認証済み履歴の先頭から再走査 | 未取得は再取得待ち | `interrupted_refill_rechecks_the_missing_page_and_never_crosses_a_publication` 枝変更で旧cursor破棄 | `8b22eee254` 実装確認 |
| 0018/GC2/旧席 | 旧契約 | 名簿・抽選・席・署名・責任lot | check_restored_custody_v1→validate_snapshot | 受付版の保持資料とlot | 旧資料欠落時に新規席を当てない | `complete_inventory_rejects_missing_pages_and_malformed_legacy_body` 不完全世代拒否 | `8b22eee254` 実装確認 |
| 0018/GC2/実効履歴 | GC2 | ExecutionAnchor・実効順・credit | verify_recovery_v1→historical_fold_v1 | 証明書原本と受理順再生 | indexだけで確定不可 | `verified_history_prefix_binds_the_skipped_pages_and_body_contract` prefix再検査 | `8b22eee254` 実装確認 |
| 0018/GC2/裁定と会計 | GC2 | Court本文・要求応答・AwardLocked・burn | validate_completed_state→finish_delta | 未決・成熟・支払・解放を正逆適用 | 状態と原期限の矛盾を拒否 | `ordinary_undo_redo_preserves_obligation_pins_and_rejects_clock_scope_change` 役務と時計一致 | `8b22eee254` 実装確認 |
| 0018/GC2/非巻戻し | TB1 | 既公開share・相反防止journal | verify_held→署名原本読取 | 鍵復元時にも露出済みを再利用しない | 不明回を停止して次世代を照合 | `gc2_freeze_resumes_only_the_reserved_preimage_after_interruption` 紛失で権限再発行なし | `8b22eee254` 実装確認 |
| 0018/GC2/取込相互照合 | GC2 | lot・receipt・義務・資料と一回権利 | Import::commit→require_recovery_materials→verify_recovery_v1 | 元DBと候補DBを隔離 | 不完全な取込は切替前に停止 | `recovery_intent_survives_restart_and_cannot_use_ordinary_commit` 通常昇格へ迂回不可 | `8b22eee254` 実装確認 |
| 0018/共有/役務分離 | 最小GC2 | 四Root・承認・局所証拠・artifact版 | manifest_request→prepare_material | 大資料はMiner・検証者・提供者が元役務で保持 | node cacheの有無で合意を変えない | `provider_capacity_refusal_is_atomic_and_gc_requires_exact_finalized_native_generation` 原責任維持 | `bcd6819713` 実装確認 |
| 0018/共有/六時間 | 最小GC2 | 認証済み供給開始と21600秒 | fast_public_window→fast_final_payload_release | 元のopened_msとclosed_msを再生 | 再掲・復旧で延長しない | `public_opportunity_is_half_open_and_independent_of_cycle_start` 開始前と境界の区別 | `5a44b957cf` 実装確認 |
| 0018/共有/未決pin | 最小GC2 | 通知・追完・不供給・裁定・実回収 | fast_payload_pins→court_material_owed_v1 | 確定状態との解放一致 | Final・時刻単独は不可 | `pending_court_keeps_bond_material_and_service_while_public_opening_is_unavailable` 適時事件の解放なし | `5a44b957cf` 実装確認 |
| 0018/共有/失敗 | 最小GC2 | 有限不成功・未解決の負担 | close_failed→minimal_failed_review | 選択と確定で同一失敗 | 成功との兼用を拒否 | `failed_review_only_removes_the_missing_public_window_pin` 他pinを残す | `5a44b957cf` 実装確認 |
| 0018/共有/旧P2 | 元契約 | 旧640 MiB・多重pool・新規同時需要 | fast_job_batch_capacity_hold→check_job_capacity | 元profileのまま合算 | 各モジュールへの再配布不可 | `selected_batch_respects_inherited_shared_limit_and_releases_only_after_deadline` 旧上限を維持 | `8b22eee254` 実装確認 |
| 0018/共有/同時最大 | 共通 | 滞留・同時当選・先行予約・最遅係争 | pending_load→reserve_job_capacity→rekey | 消費時に原予約から移管 | 平均36件を上限にしない | `parallel_jobs_share_all_native_axes_and_cannot_reuse_the_last_material_slot` 最後の枠は一件 | `8b22eee254` 実装確認 |
| 0018/共有/責任参照 | 共通 | 契約・役務・Claim・事件・枝・範囲 | retained_manifest_v1→material_generation_scopes_v4 | 全scopeとrootを再照合 | 重複scope・異版を拒否 | `signed_material_capacity_counts_full_framing_and_refuses_short_or_duplicate_scope` 署名上限は元bytes | `bcd6819713` 実装確認 |
| 0018/共有/物理コピー | 提供者 | ホスト別ファイル・同一範囲 | shared_provider_file_v1→publish_with_guard | 旧raw又はMRF1と全scope | 別ホスト・独立役務は別計上 | `shared_claim_appeal_reorg_and_interrupted_last_release_publish_once` 同一本文を一回保存 | `0bbe7eb7af` 実装確認 |
| 0018/共有/非共有上界 | 提供者 | 全件相違・未圧縮契約上限 | admit_verified→provider_encoded_v1 | 新規最大と既存の和 | 不一致・圧縮無益なら旧形式 | `shared_bytes_roundtrip_exactly_and_do_not_relax_cold_capacity` 圧縮分の増枠なし | `0bbe7eb7af` 実装確認 |
| 0018/共有/展開制限 | 提供者 | encoded・展開長・範囲数・scratch | provider_file::expand→recovery_requests | 旧manifestと元ledgerで全単位を再検証 | 未完・重複・範囲外の参照拒否 | `shared_bytes_roundtrip_exactly_and_do_not_relax_cold_capacity` 不足時は復元停止 | `0bbe7eb7af` 実装確認 |
| 0018/共有/署名期限 | 元契約 | 別Claimのより長い期限 | prepare_material→has_exact_original_manifest | 署名世代と各元期限を別保持 | 既存契約を延長しない | `wrong_pin_aux_proof_retains_real_material_across_gc_and_cold_reopen` 新規は固有の同意が必要 | `0bbe7eb7af` 実装確認 |
| 0018/共有/役務原資 | 元契約 | 提供者・料金・未決残額 | release_if_finalized→terminal_receipt | 専用receiptと実回収義務を区別 | 債権だけで全bulkを保持し続けない | `material_v3_native_final_retires_only_at_actual_payment_plus_w_and_reorg_restores_the_hold` 旧版の元条件で解放 | `bcd6819713` 実装確認 |
| 0018/共有/書込 | 共通 | 公開前の取得・検証・同期 | publish_retained_file_with_reservation→sync_retained_directory | 一時ファイルと親を同期 | 失敗時に保有を報告しない | `retained_publishers_never_expose_partial_or_overwrite_a_write_once_copy` 途中状態非公開 | `d73dfe7358` 実装確認 |
| 0018/共有/供給開始 | 最小GC2 | 両承認・probe・opening・支払receipt | startup_material_receipt_matches→fast_public_window | 全量取得と別判定 | 署名者の自己申告を拒否 | `row_shape_and_supplier_assertion_cannot_open_or_restore_public_window` 全量取得を新規条件にしない | `8b22eee254` 実装確認 |
| 0018/共有/ホスト予約 | 共通 | 同じvolume上の並行writer・temp | AttemptStorage::write→PanelWrite→handoff_retained | 失敗時も次のscanまで保持 | 他writerの進行中予約を控除 | `failed_publication_holds_possible_partial_output_and_releases_unused_quote` 未使用見積のみ戻す | `d73dfe7358` 実装確認 |
| 0018/共有/削除候補 | 共通 | 選択・確定・兄弟枝・再編 | material_reorg_cut→Pins::note | 再編可能deltaと元資料の対応 | 不足・過大走査で保留 | `reversible_material_keys_include_original_and_release_but_exclude_clock` 別枝のOriginalを保護 | `5a44b957cf` 実装確認 |
| 0018/共有/最終照合 | 共通 | 全参照・世代・DB sequence・import epoch | try_current_cache_gc_v1→palw_with_material_gc_cut_v1 | 同じ世代の全件否定のみ一回消費 | 同高別枝・ABA・切替は再計画 | `shared_unlink_requires_all_claims_in_one_cut_and_consumes_once` 同一cut内一回 | `0bbe7eb7af` 実装確認 |
| 0018/共有/読出中 | 共通 | 読出し・公開中・役務引継ぎ | RetainedReader→PanelPins::replace→prune_guarded | 最後のreaderまで保護 | 件数超過と圧力GCを共通化 | `panel_duty_refresh_protects_both_janitors_through_last_owner` 元役務を全経路で保持 | `d73dfe7358` 実装確認 |
| 0018/共有/中断 | 共通 | 削除意図・本文・完了記録 | Intent::prepare→finish→recover | 再開で残存本文を新しく認証 | 欠落分を再計上しない | `two_claims_release_only_the_last_link_after_appeal_and_reorg` 共有末尾で一回 | `d73dfe7358` 実装確認 |
| 0018/共有/供給者GC | 提供者 | 全claim・root・ack・release block | ConsensusGcOracleV3→publish_deletion | 意図・rename・directory sync・ACK | 失敗後は同じ契約を再確認 | `provider_publication_janitor_keeps_exact_durable_intent_until_cold_replay` 再開で重複解放なし | `bcd6819713` 実装確認 |
| 0018/共有/再取得 | GC2 | 失われた必要本文と元要求 | check_cold_materials→material_resume→require_materials | 欠落した最初の頁を再読 | 未検証の署名・確定保留 | `temporary_material_refusal_preserves_only_the_same_selected_prefix` 再認証後に再開 | `8b22eee254` 実装確認 |
| 0018/共有/復元信頼 | GC2 | Pruned起点・Archival履歴 | Generation::verify_inventory→verify_recovery_v1 | 本文・署名・元の信頼境界を保持 | 未検証履歴は採用しない | `compact_link_extent_and_page_digest_do_not_replace_reconstruction` 索引で代用不可 | `8b22eee254` 実装確認 |
| 0018/共有/過負荷 | 元契約 | 未決pin・旧新役務・新規Job | DealerCalendar::load→fast_job_batch_capacity_hold | 保護枠と各原期限を保持 | 不足理由と再判定を返す | `fast_job_stock_requires_both_ledgers_and_protects_future_tb1_phases` 未決を成功にしない | `8b22eee254` 実装確認 |
| 0018/共有/ホスト横断 | 運用 | 単独・兼任・複製・temp・展開・compaction・復旧 | StorageDbBounds→StorageBudget→publish_with_guard、Site::validate→Placement::check→allocations、preview_resident_job | ホスト別の同時上界を全役務で照合 | 論理・実割当・最大peakを別記 | `resumed_pages_are_charged_once_and_keep_reopen_space` 一台の不足を他台と相殺しない・`live_claim_readers_exclude_retirement_until_the_last_transfer_closes` 最後の読取まで保護・`job_snapshot_keeps_disjoint_owner_debits_failed_retries_and_idle_allowance` 拠点別の消費・`physical_aliases_and_overlapping_copies_must_fit_the_same_host_and_volume` 兼任と解放待ちを合算 | `92053abdfc` `6ab7b9246f` `1a01215fa2` `ad21c6e04b` `d73dfe7358・d069bfa37c・94141b0c7f・f6e081b36b` 接続待ち・全ホスト配置と最大流入の実入力D |
| 0018/共有/期限と転送 | 運用 | 送受信・cold・共有回線・再送 | DeliveryRun::prepare→bind_resident_job→check_slot→selected_replay→reserve_range_at→check_remaining、check_external_sites | 同じ選択枝と対象構成で再計測 | 取得失敗を有罪扱いしない | `partial_retention_resume_reorg_and_original_send_budget` 元予算に合算・`all_site_paths_preserve_physical_and_sequential_budgets` 期限と再開時の消費・`archive_reconnect_keeps_selected_reservation_peer_and_exact_stream_debits` 実送信分を再読・`elapsed_common_link_time_cannot_be_spent_by_another_unobserved_job`・`physical_usage_reopens_both_aliases_without_recharging_link_or_retry` | `92053abdfc` `9e5786e3da` `060c011c8a` `ea348bb8bd・94141b0c7f・f6e081b36b` 接続待ち・0010のDと同じ独立拠点・実送信量と全種別の照合 |
| 0018/市場/依存prefix | 採択未発効 | block・position・profile・全rootと会計 | selected_market_capacity_v1→read_market_window_v1 | 認証checkpointと実効順suffix | 不完全範囲で候補を採用しない | `capacity_distinguishes_full_suffix_and_candidate_reservations` 祖先全列挙を避ける | `8b22eee254` 実装確認 |
| 0018/市場/元取引 | 採択未発効 | 元参照・原資・nonce・支出 | MarketCheckpointV1→accounting_root | 変更前後の要素と受理順を保持 | 別親・DAA拒否 | `accepted_market_replay_wrong_parent_or_daa_refuses_before_interpretation` 異枝を再利用しない | `8b22eee254` 実装確認 |
| 0018/市場/有界再生 | 採択未発効 | RAM・IO・disk・replay・時間・peer | MarketLimitsV1→Replay::consume | archiveを一件ずつ有界読取 | 上限超過で新規市場だけ保留 | `expired_replay_never_opens_a_new_archive_or_charges_a_body` 時間切れは無効化しない | `8b22eee254` 実装確認 |
| 0018/市場/上限と保護 | 採択未発効 | block数・tx数・変更key・実差分と仮予約 | budget_with_history→admit_market_mempool_v1 | 既存市場債務を上書きしない | Court・control・償還を保護 | `full_lock_queue_does_not_spend_history_turns_or_block_existing_payouts` 未確定長期化でも既存を処理 | `8b22eee254` 実装確認 |
| 0018/市場/原子性 | 採択未発効 | prefix更新・新旧suffix・会計 | historical_fold_v1→apply_delta_v2／revert_delta_v2 | 前後root・保留金・外部履行を再照合 | 枝更新中の観測は破棄 | `tx06_native_two_market_suffix_reverts_prices_allowance_nonce_and_payout` 両市場の全状態を復元 | `8b22eee254` 実装確認 |
| 0018/市場/外部決済 | 採択未発効 | 決済済み境界・認証仕事・保留原資 | open_market_payout_checked_v2→check_virtual_market_payout_v2 | PrunedとArchivalで履行証跡を再読 | 深いreorg・不足は履行保全停止 | `external_restore_local_pressure_is_not_a_negative_authorization` 出金再実行なし | `8b22eee254` 実装確認 |
| 0018/市場/実測上限 | T13採択・未発効 | 最大同時資源と長期suffix | MarketLimitsV1::valid→read_market_window_v1、reconcile→raw_trial→samples・gc_capacity | 上限の発効版と同一会期の原資料、Pruned・Archival復元を照合 | 欠測・別時点・実回収未確認は公開保留 | `a_body_must_fit_both_remaining_budgets_before_it_can_be_charged`、① `t13_template_replaces_history_charges_once_and_defers_only_new_operations`、`test_individual_peaks_are_not_a_joint_peak_or_concurrent_gc`、`test_pruned_and_archival_preserve_the_same_history_and_pending_ledger`、`resumed_gc_rejects_one_inode_claiming_two_different_sealed_payloads`、`test_managed_gc_allows_an_empty_hot_volume_but_pins_the_cold_device`、`test_managed_gc_checks_shared_contents_and_journal_bounds_before_retry` | `2b78bfdfef` `a433ae4ca4` `85e5adf133`・① `dd7303e270`・`e54313cd82`・② `83712ccc06`、`7e995eab3b` 実装残。[§11.1–11.1.1](../rfc/0018-storage-pruning-and-ibd.md#t13-market-envelope)の採取元全体と4台の公開判定への接続。[R27 の164追補](t13-implementation-finish92-handoff.md#handoff164) 9bee240699（入口照合） |
| 0018/T12/専用境界 | 旧網専用 | 境界親・署名・既存資産と移行 | 旧readerを維持 | T13新規Genesisへ持越しなし | 旧網を変更しない | `なし` 移行を計画しない | `8b22eee254` 対象外・別網 |

## 受入表8行と後続の観測

|対象|通常入口|回帰コード|後続担当が記録する判定材料|
|---|---|---|---|
|共有と非共有|prepare_material → publish_with_guard → recover_provider_routed_v2|shared_claim_appeal_reorg_and_interrupted_last_release_publish_once|復元bytes、manifest、全役務と費用、両Claimの応答を比較する。実署名済み契約と実際の反証・会計の一致は統合版で別途確認|
|複数Claim|material_generation_scopes_v4 → ConsensusGcOracleV3|two_claims_release_only_the_last_link_after_appeal_and_reorg|一方の終端、他方の適時申立、再編再開、最終解放を順に追う。providerは同じ範囲、nodeは同じinodeの別linkを用いる|
|coldと最大値|admit_verified → provider_file::expand → recovery_requests|shared_bytes_roundtrip_exactly_and_do_not_relax_cold_capacity|全件相違、欠落、短縮、範囲外、余剰、展開上限の前後で使用量を分計|
|6時間|startup_material_receipt_matches → fast_public_window → fast_payload_pins|public_opportunity_is_half_open_and_independent_of_cycle_start、pending_court_keeps_bond_material_and_service_while_public_opening_is_unavailable|開始前、終端直前・一致・直後と適時未決時で起点不変と保持を確認|
|GC競合・中断|prune_guarded → Intent、MonetaryMaterialGcJanitorV1::tick|range_reader_and_changed_ledger_veto_retirement_until_fresh_recheck、provider_publication_janitor_keeps_exact_durable_intent_until_cold_replay|最終確認中の追加参照・reader・writer・切替、意図前後、unlink後・予約解放前後で停止し再開。重複計上を拒否|
|旧新混在|pending_load → reserve_job_capacity|unsigned_capacity_preserves_unquantified_legacy_service_and_original_cutoff、selected_batch_respects_inherited_shared_limit_and_releases_only_after_deadline|P2の署名・予約・期限とMinimalの計数を同時に維持|
|IBD|validate_maturity_import_utxos_v1 → try_make_active → check_cold_materials|rfc37_retained_source_tcp_rows_full_import_new_block_and_cold_reopen、round16_cold_terminal_receiver_matches_archive|同一先端でroot・未決責任・次操作を比較。別枝や不完全取込に現用を譲らない|
|資源会計|StorageBudget::refresh_measurement → report_reclaim|retained_handoff_holds_written_bytes_until_the_next_complete_scan、reclaim_is_bounded_by_both_last_link_and_observed_headroom|ホスト別の初回取得、非圧縮最大、兼任、別表現、temp、復元、未回収、compaction、snapshotと同時peakを記録|

最大流入・最遅事件・故障配置・利用可能帯域を固定していない構成では、全ホストが期限を満たすとは判定しない。各段階で処理時間、失敗理由と再開位置を保存する。[ADR-0020の解決条件](../adr/0020-devnet-activation-and-document-governance.md#capacity-resolution-decision)に照合する。

## 中断した解放計画と測定値の再読

`7e995eab3b`・`a433ae4ca4` の[管理対象のGC](../../misaka/palw/remote/src/tb1_exposure/exec_input/managed_archive_gc.rs)は再開時に同じデバイス・inodeの内容、長さと割当を照合する。重複する名前は一度だけ計上し、各ボリュームの空き増分と残す記録の割当、両方の完了記録を比較する。`83712ccc06`・`2b78bfdfef`・`a433ae4ca4` の[原資料照合](t13-recovery-market-measurements.md)では、Coldだけに資料が残る2台構成でHotの記録も照合する。保存先を入れ替えた計画、異なる内容の同一inode、過大な原本を拒否する。公開候補の資源上限・会期別の実測と監査は未確認。

## 同一ボリュームと市場の追加検査

`24db5a1fdf`・`8dcedc8763` で[ローカル容量予約](../../utils/src/storage_budget/volume.rs)を統一。プロセス内の同一ボリュームで進行中の書込を合計し、必要な余白の最大値を守る。再取得中は全走査成功後に残量を減らし、公開時のmanifest予約はディレクトリ同期まで保持する。別プロセス、独立ホスト、同時compaction、物理回収は実配置での観測が必要。回帰は `concurrent_attempts_preserve_margin_and_release_refused_growth` と `unbudgeted_rechecks_partial_writes_and_preserves_the_initial_quote`。

`85e5adf133` の [market-capacity](../../consensus/core/examples/market-capacity.rs) に `MARKET SHA256 --t13-market-1 LIMITS SHA256` を渡すと、原本と固定上限14項目を照合する。① `dd7303e270` の版別上限と一致。既存履歴の読出しは43,200まで、新規候補は43,199までの親を許す。回帰は `t13_market_one_binds_every_axis_and_protects_the_full_checkpoint_suffix`。新規の公開設定は未発効。4台の同時負荷と測定資料の照合、発効候補での再検証を残す。

`5d8a8a9474` の[市場計測の再計算](t13-recovery-market-measurements.md)は固定計画の4台、57条件、冷温各3回以上を原記録から照合する。欠測を別会期で埋めない。実機での採取と原本・対象版の認証は別担当。

## 2026-12-29　実配送中の共有資料と解放後の観測

`1a01215fa2`・`060c011c8a`・`ad21c6e04b` の [配送元の読取](../../misaka/palw/remote/src/delivery/runtime/sites/archive.rs) と [管理対象のGC](../../misaka/palw/remote/src/tb1_exposure/exec_input/managed_archive_gc.rs) を照合。PANELの実送信は同じJob・予約・提供者・接続先と資料を再確認し、再接続後も消費済みの転送量を引き継ぐ。最後の読取が終わるまで同じ実体の削除を止める。unlink後は排他用の記述子も閉じてから空き容量を観測する。

回帰 `live_claim_readers_exclude_retirement_until_the_last_transfer_closes` と `archive_reconnect_keeps_selected_reservation_peer_and_exact_stream_debits` は未実行。すべての役務の自動計画、独立した拠点・共有回線の最大流量、計画と使用記録全体の巻戻し検出、4台の物理回収量と市場上限の計測は未確認。①③への入力は[配送台帳](t13-recovery-closure-0010.md)に記録した。

### ①の市場実装との対応

① `09a8ed59f1` の `read_market_window_v1` は明示されたT13-MARKET-1と全14欄を検査し、同時処理の作業領域を差し引き、同じ世代とcheckpointで空ブロックを含む選択履歴を辿る。履歴への実量計上と次の候補予約を分離し、旧枝の残枠を別枝に再使用しない。専用枝との差分は①側に保持する。[計測記録の再計算](t13-recovery-market-measurements.md)は物理ピークの実測、全役務との同時収容、連続市場との比較・監査を代替しない。実測値を補わず公開保留を維持する。

### 容量回収と同時点の照合

- ① `916ab62167` と② `09fdd7893e` は同じ計測スクリプトで、①には `check_t13_market_1_startup`、`read_market_window_v1` の版・全14欄・作業領域・世代再検査がある。② `83712ccc06` の[計測処理](../../scripts/ops/t13_market_measurements.py)では、元の同一会期・全組に加え、実ファイルの読取り、同時点の負荷、PrunedとArchivalの同一履歴の全結果・未決義務突合まで行う。旧ハッシュだけの提出や欠測は `HOLD`。全機材の計測器、同一対象の全処理の捕捉、RFC-0016の両段階と独立監査、公開申請の最終判定を残す。[証跡と担当API](t13-recovery-market-measurements.md)を参照。
- `7e995eab3b` の[管理対象GC](../../misaka/palw/remote/src/tb1_exposure/exec_input/managed_archive_gc.rs)は `run_checked` で完了済み・計測保留の両方の各volumeから総量、残留journal、物理回収の判定を再計算する。二つの完了原本が不一致なら停止。未計測の空の記録は解放量ゼロのまま再開可能。既存の解放原本と確認順序は変更していない。回帰 `restarted_gc_rejects_relabelled_totals_and_conflicting_complete_copies`、`test_managed_gc_requires_one_allocation_per_inode_and_real_volume_recovery`。実際の空き回復量は未計測。

## 共用保管と配送の再開

`6ab7b9246f`・`062ed1b709` の[Job別読取り](../../misaka/palw/remote/src/delivery/runtime/sites/collect/job.rs)は、[0010の手順](t13-recovery-closure-0010.md)の `delivery-job-usage` から全所有者の元予約・対象・選択・実使用量を再読する。常駐と独立拠点の同じ役務に往復総量・逆方向上限と前回完了時刻を適用する。未観測、失敗、再試行、未使用を区別し、期限と回線別の消費を比較する。拠点ごとの観測時刻は異なる。全拠点同時負荷、物理容量の解放、両IBDとの競合は実測が必要。

### 読取中の原本と消費台帳

`14655d2081`・`ec0625a63f` の[送信処理](../../misaka/palw/remote/src/delivery/runtime/sites/archive.rs)は接続前から資料を保持し、使用台帳の排他中に元ファイルを照合する。明示した拠点ではリモート採掘者の証拠公開・読戻しも同じ使用台帳に記録する。計画と使用量の同時消失、読取中の差替え、再編後の再送、最後の保持終了後の回収を区別する。全Jobの署名前予約、独立拠点の実転送量と物理回収量の実測は残る。

## 共用配置と配送の再確認

`92053abdfc`・`9e5786e3da` の [共用配置の入力と署名前の照合](t13-material-retention-handoff.md#共用配置の入力と署名前の照合)を参照。初期在庫の全Jobを端点ごとと兼任ホストごとに評価する。各ボリュームに保護領域、重複するコピー、作業領域と回収未確認の容量を含める。常駐Jobの新規署名前と各配送直前に、原期限までに同じ回線を使う未処理・転送中の需要を再計算する。外部Jobの元予約を明示した常駐在庫では、保管した計画と一致することを再開時にも確認する。観測時は同じ計測層の送受信と再送を拠点・物理ホスト・回線別に読み出す。

明示した在庫の外で動く役務を発見する機能や、別機材の空きを確保する機能は含まない。全ホスト実配置、実在の共有回線、最大流入、全Jobの同時予約、③の外部Job署名前確認と実送信からの同一会期の観測が必要。共有の2件は接続待ちを維持する。実装残の市場計測1件と区別する。
