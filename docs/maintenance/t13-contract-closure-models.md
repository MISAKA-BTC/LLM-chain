# T13 モデル認可・資格・停止と役務別資産の要件台帳

[共通条件](t13-rfc-closure.md)と[担当仕様](t13-codex4-closure-goal.md)の④。根拠は[原則](../PRINCIPLES.md)、[RFC-0005](../rfc/0005-qf1-qwen3-execution-profile.md)の資格部分、[RFC-0007](../rfc/0007-bft-model-admission.md)、[RFC-0017](../rfc/0017-model-stop-and-retirement.md)、対応[ADR](../adr/README.md)。RFC-0005の演算・ReadoutとRFC-0013の仕事量本体は主表側に帰属する。

- 基点 B は `8b22eee254`。Δ は本台帳を含む④の実装差分。実装コミットは[統合引継ぎ](t13-contract-closure-handoff.md)で特定する。回帰列には Rust の関数名と照合事項を記載した。ビルド・型検査・実行・実台帳・独立監査・公開承認は未判定。
- 「共通」は採択した同一契約の Devnet、Testnet、Mainnet。「自律」は T13 新規 Genesis の追加・停止限定権限。「旧」はその能力を採択した元 profile だけ。「隔離」は明示した専用 Genesis。「表示」は署名付き任意情報。「評価」は非報酬設定のみ。発効点を含む選択 DAA で新規受付を切り替え、直前の既受理分は原契約を継続する。未設定・未発効は新規拒否。公開値の設定と REVIEW_HOLD 解除は行っていない。
- 「行」は `palw_state_v2/common_admission.rs` と `qf1_terminal_court::TABLE` の選択枝の行。変更は `write_kernel_row` の差分で戻し、再編・同期後には同じ DAA でも再選択した親の原本を使う。認可参照は `check_genesis_work_history → check_genesis_market_history → check_autonomous_model_history` で検査。投票物を再生成しない。局所ジャーナルは枝の巻戻しで消さない。表示と静的 preflight は台帳への書込みがなく、再読時に選択点を照合する。
- 以下で「申請」は `palw_tb1/mad2_admission` と `common_admission_update`、「資格」は `model_mining_authorized_at_cut` と `check_winner_intake_authority`。「案件」は `apply_review` と `bmr1/review_hold`、「廃止」は `retirement::verify_selected_certificate → apply_retirement`、「回収」は `bmr1_court_recovery_plan` と `palw_bmr1::CourtSplit`。各行の拒否は対象を保留し、未確定の入力は元期限内の再取得、状態不一致は正しい選択枝の再読で復帰する。終端・失効後は再使用しない。証拠提出・旧契約終端は新規採掘の権限に依存しない。

| 要件ID・根拠節・版 | 採択状態・対象網・受付境界 | 入力・権限・時計・上限 | 通常入口→消費先 | 保存・undo・再開 | 外部観測と拒否理由 | 回帰名と期待値 | 実装commit・判定・残件 |
|---|---|---|---|---|---|---|---|
| 0005/1.2/実体識別 | 共通・QF1登録 | artifact、tokenizer、scaleと登録原本 | matches_registration→canonical_registration_matches | 提案行とdescriptor | 資料差替え拒否 | `hex64_original_binds_every_root_and_the_registered_execution` 実行版一致 | B 実装確認 |
| 0005/10/技術条件 | 共通・新規 | 発効kernel、codec、有界checker | active_kernel→paid_kernel_matches | TIR登録版と採択行 | 未知演算・旧版で新規不可 | `qf1_new_input_requires_the_selected_yes_and_compatible_kernel_at_the_same_daa` YES単独を拒否 | B 実装確認 |
| 0005/10/審査の区分 | 共通・提案 | 測定値は任意、未知を保存 | AdmissionProposal→record_opening | measurement_ref行 | 未測定をPASSにしない | `common_model_registration_creates_one_market_without_measurement` 未測定のまま成立 | B 実装確認 |
| 0005/10/正規採用 | 共通・新規 | 正規YESと実効世代 | paid_decision_matches→資格 | 採択blockと原提案 | 技術PASSのみ拒否 | `active_class_without_committee_cannot_self_admit_at_or_after_current_cut` 登録だけでは不可 | B 実装確認 |
| 0005/10/停止優先 | 共通・新規 | 現行の停止・review・廃止 | common_model_stopped→資格 | モデル別停止行 | 既存承認でも保留 | `temporary_mining_pause_requires_the_same_live_approval_and_a_reversible_hold` 別承認で再開不可 | B 実装確認 |
| 0005/10/保留維持 | 共通・設定境界 | REVIEW_HOLD、支払profile発効 | palw_qf1_evaluation_transport_at→evaluation_filing | 元設定再解決 | 一般公開の評価受付を閉鎖 | `ordinary_mainnet_has_no_nonpaying_submission_window` 全DAAで無効 | B 実装確認 |
| 0005/10/評価入力 | 評価・登録時 | Qf1Local、winner枠とGC2なし | is_qf1_evaluation_only→evaluation_filing | 署名済み登録原本 | 有償とintentを拒否 | `evaluation_preflight_is_not_a_second_path_for_paid_or_intent_inputs` 評価だけ許可 | B 実装確認 |
| 0005/10/報酬遮断 | 評価・Original時 | 見積ありでも受賞・供給・後払なし | bind_original_policy→check_reward_terms | 再実行記録のみ | Final報酬・再投資原資なし | `local_replay_does_not_acquire_public_winner_terms` 再分類不可 | B 実装確認 |
| 0005/12/QF1-09枝固定 | 共通・試行再開 | 提案、原job、選択slot | 資格→QF1 Original | 元slotと採択枝 | 同一DAAの兄弟枝を拒否 | `qf1_intake_replay_rejects_detached_admission_and_duplicate_selected_slot` 二重受付なし | B 実装確認 |
| 0005/12/QF1-10独立性 | 評価・G14 | 固定した両役務とexecutorを除く1席 | independent→evaluation_filing | 原draw行 | 席重複を拒否 | `evaluation_requires_exactly_one_seat_outside_both_frozen_roles` 正規1席のみ | B 実装確認 |
| 0005/12/QF1-10一致 | 評価・応答時 | 取得した原資料、同一入力と4木 | qf1_evaluation_reply_open→replay | 席と元期限の復元 | 完全一致時のみ応答 | `local_replay_reuse_binds_selected_input_contract_and_all_four_trees` 別契約不許可 | B 実装確認 |
| 0005/12/QF1-10相違 | 評価・申立時 | 元期間内の認証済み矛盾 | checked_evaluation_filing_native_v1→Qf1TerminalRuling | 直接証拠と裁定行 | 対話による成功なし | `shared_disclosure_judge_requires_an_authenticated_contradiction_in_the_original_window` 直接反証を限定 | B 実装確認 |
| 0005/12/QF1-10資料欠落 | 評価・中断後 | 取得失敗と未決裁定 | check_body→qf1_evaluation_reply_open | 元資料要求と期限 | 成功扱いを保留 | `qf1_evaluation_reply_needs_live_draw_and_no_pending_verdict` 裁定待ち拒否 | B 実装確認 |
| 0007/冒頭/権限限定 | 自律・新規 | 追加と停止だけ | 申請→check_autonomous_authority | 権限と用途の行 | 再承認・解除・交代・廃止拒否 | `restricted_model_authority_refuses_legacy_ballots_but_leaves_worker_updates_alone` 他業務継続 | B 実装確認 |
| 0007/冒頭/署名用途 | 共通・署名時 | モデル票とRFC-0001§11専用権限を分離 | mad2_quorum→申請 | 当時の鍵とdomain | 他用途票・別鎖拒否 | `mad2_public_verify_binds_context_and_matches_the_existing_signature_backend` 本文固定 | B 実装確認 |
| 0007/1/自動化境界 | 共通・追加 | BFT_DECISIONの現用票 | preflight_model_addition→申請 | 提案行 | 自動判定・timeoutを認可にしない | `local_inspection_keeps_class_results_separate_from_model_admission` 技術検査と採択を分離 | B 実装確認 |
| 0007/1/初回予算 | 共通・初回EXEC発効後 | 選択済み新規第1世代だけ | record_opening→first_exec_plan_live | モデルと提案親、原期限 | 予約を支出に使えない | `first_exec_plan_is_prospective_and_only_a_first_non_migrating_hex64_listing_can_convert_it` 移行除外 | B 実装確認 |
| 0007/1/登録待ち | 共通・YES後 | 残高不足でも元登録期限まで | check_registration_wait→next_admission_generation | YESと待機行 | 期限内の置換拒否 | `first_exec_yes_protects_only_its_original_registration_window_without_live_voters` BFT不在でも保全 | B 実装確認 |
| 0007/1/初回枠終了 | 共通・NOまたは失効 | 排他DAA、元提案 | record_decision→reject_planとprune | 予算差分を戻す | NO・失効で一度解放 | `first_exec_selected_ledger_funds_and_reverses_mad2_yes_no_and_expiry` 別枝復元 | B 実装確認 |
| 0007/2/市場原子性 | 共通・実効化時 | 原本とYES、対象未開設 | apply_registration→venue::opened | 登録・市場・承認行 | 不一致なら全て不成立 | `common_model_registration_creates_one_market_with_measurement` 開設は一度 | B 実装確認 |
| 0007/2/既存市場 | 旧・再認可時 | 旧市場の残高と登録者 | record_decision→begin_whole_market | 既存残高と移行行 | 重複上場不可 | `first_exec_restores_the_first_market_rank_across_conflict_reapproval_and_stop` 順位不変 | B 実装確認 |
| 0007/2/初回配賦 | 共通・初回上場 | 選択済みYESと市場、支払原資、Ready | note_admitted_opening→first_exec | 専用枠と元順位 | 通常期待ち不要、不足なら待機 | `first_exec_partial_before_roll_then_wait_for_tb1_and_expire_once` 期越え二重控除なし | B 実装確認 |
| 0007/2/Genesis | 自律・発効時 | 原manifestのIDとroot、初期登録 | validate_startup_registry→check_genesis_market_history | Genesis行と市場順 | 追加議決で作成不可 | `autonomous_genesis_market_without_committee_survives_reorg_and_snapshot` 交代に非依存 | B 実装確認 |
| 0007/2/委員不在 | 自律・認可後 | 実効登録と技術条件、既存支払役務 | 資格→Original受付 | 認可票と元契約 | BFT全席停止で追加投票不要 | `paid_winner_intake_keeps_the_selected_yes_after_service_plan_and_committee_expiry` 原承認維持 | B 実装確認 |
| 0007/2/共通係数 | 共通・計上時 | Genesis含め係数1.0、同一経済規則 | common_coefficient→Job見積とMOE3市場 | 同じモデルの市場行 | 由来による優遇なし | `kernel_class_quote_uses_candidate_admission_and_preserves_old_reads` 発効後1000‰ | B 実装確認 |
| 0007/2.1/表示分離 | 表示・取得時 | 原登録（Genesisのみ省略可）、モデル、artifact、市場、世代、枝 | Scope::from_selected→model_nft::read | 台帳外、選択点再読 | 表示欠落でも権利不変 | `scope_and_display_are_separate_readers` 表示と原本を分離 | B 実装確認 |
| 0007/2.1/メタデータ認証 | 表示・公開時 | MODEL_METADATA、ML-DSA-87、異なる席の超2/3 | ballot→metadataのverify | 選択rosterと署名束 | 別scope拒否 | `display_quorum_authenticates_every_field_and_requires_selected_scope` 別モデル不可 | B 実装確認 |
| 0007/2.1/表示期限 | 表示・署名時 | 開始DAA÷86400の床+1、期末と役務末の早い方 | at_anchor→vote_key | 席別署名journal | 再署名・失効拒否 | `revision_windows_are_disjoint_and_signer_slot_survives_reanchoring` 境界分離 | B 実装確認 |
| 0007/2.1/文字列 | 表示・復号時 | 名前1〜96 UTF-8バイト、記号は大文字英数字1〜16、説明512バイト以内 | metadata::decode→verify | 元バイト再検査 | 範囲外を表示しない | `display_text_and_png_are_bounded_and_self_contained` 上限検査 | B 実装確認 |
| 0007/2.1/画像 | 表示・復号時 | PNG縦横1〜512、8bit非インターレース、128KiB、束1MiB、CRC・展開量 | image_png→display_image | 埋込画像とdigest | 破損・外部参照拒否 | `draft_and_quorum_round_trip_with_exact_png_and_exclusive_end` 元画像一致 | B 実装確認 |
| 0007/2.1/表示再選択 | 表示・RPC応答前 | 同じtipと選択DAA、信頼RPC | model_nft::display→read | 現用点を再取得 | 枝変化時再照会 | `check_selected_binds_tip_clock_and_scope` 違うtipで拒否 | B 実装確認 |
| 0007/3/技術互換 | 共通・開示時 | 不変descriptorとkernel、trace、文脈、実仕事 | registration_ref→canonical_registration_matches | 候補開示行 | 重複・不正開示拒否 | `registered_candidate_cannot_mask_a_second_or_malformed_disclosure` 一件だけ | B 実装確認 |
| 0007/4/測定分離 | 共通・投票時 | 任意測定参照、仕事量の任意変更不可 | commitment→vote_key | 提案原本と投票鍵 | 同一IDでも参照変更拒否 | `assigned_votes_bind_optional_measurement_independently_of_case_id` 参照固定 | B 実装確認 |
| 0007/5/席固定 | 共通・起案前 | nativeの権限と順序、n=3f+1、f≥1 | mad2_authority→frozen_admission_authority | 凍結roster行 | 提案者の任意選定拒否 | `quorum_verification_preserves_the_general_three_f_plus_one_roster` 一般席数 | B 実装確認 |
| 0007/5/投票本文 | 共通・投票時 | network、Genesis、提案、親、policy、版、期限と賛否 | ballot→mad2_quorum | DECISION_WITNESS行 | 別原本や重複席拒否 | `collected_votes_bind_the_common_ballot_original_roster_and_distinct_seats` 同じ本文 | B 実装確認 |
| 0007/5/定足数 | 共通・投票期限未満 | 同一賛否の異なる2f+1席 | 申請→record_decision | FIRST_DECISION行 | 少数NO、無応答は決定なし | `quorum_verification_rejects_partial_rows_and_subquorums_at_its_own_boundary` 未達拒否 | B 実装確認 |
| 0007/5/二重署名防止 | 共通・再提出 | 同じ席、用途と投票対象 | mad2_vote→署名journal | 永続記録を保持 | 片署名紛失時は保留 | `verified_legacy_vote_replays_identical_bytes_and_never_replaces_a_lost_half` 同一票のみ再利用 | B 実装確認 |
| 0007/6/未決期限 | 共通・世代更新 | 選択モデルheadと排他DAA | common_admission_pending→latest_admission_status | j、m行 | 期限後EXPIRED_UNDECIDED | `opposing_decisions_hold_only_the_signed_generation_inside_its_deadline` 期限後不成立 | B 実装確認 |
| 0007/6/有効票復元 | 自律・復元時 | 登録参照、採択原本、提案逆引きと世代 | check_autonomous_model_history→checked_registration | v、k、l、LIVE_HEAD行 | 不整合時は同期受入不可 | `autonomous_restore_binds_live_registration_to_selected_yes_and_conflict` 行欠落を拒否 | Δ 実装確認 |
| 0007/7/NOと停止 | 共通・投票後 | NOは当該提案のみ、停止には専用票 | record_decision→model_authorized_at_cut | 既存承認行保持 | NOで別承認を消さない | `opposing_decisions_hold_only_the_signed_generation_inside_its_deadline` 対象限定 | B 実装確認 |
| 0007/7/停止上書き禁止 | 自律・候補時 | 独立停止と既認可状態 | check_new_model_addition→check_fold_addition | 現用承認行と停止行 | 再提案での解除拒否 | `autonomous_model_addition_preflight_preserves_genesis_and_yes_without_online_voters` 正規追加のみ | B 実装確認 |
| 0007/8/個別責任 | 共通・Claim受付後 | G14席、公開資料とCourt | 資格→Original→qf1_terminal_court | 元drawと裁定行 | BFT採用だけでFinal不可 | `qf1_restart_requires_the_selected_original_deadline_and_replay_seat` 期限と席を保持 | B 実装確認 |
| 0007/9/発効境界 | 共通・cut前後 | 元契約の登録資格と現行権限 | effective_admission_receipt_at_cut→資格 | 旧vと現行LIVE_HEAD | 発効後の未承認を拒否 | `a_legacy_active_class_requires_explicit_admission_for_new_work_at_the_cut` 旧active無効 | B 実装確認 |
| 0007/16/委員交代 | 旧・交代発効点 | 現席2f+1、後継番号と順序、鍵、権限・理由 | mad2_rotation::verify→model_service::bind | 原世代の開設行 | 新規自律権限には不許可 | `restricted_model_authority_refuses_legacy_ballots_but_leaves_worker_updates_alone` 交代権限拒否 | B 実装確認 |
| 0007/16/証拠窓 | 共通・開設時 | 投票期限+正の証拠期間、加算上限 | record_opening→model_evidence_deadline | EVIDENCE_END行 | 未設定・overflow拒否 | `funded_testnet_terms_commit_the_window_grants_and_service_end` 窓固定 | B 実装確認 |
| 0007/16/遅延証拠 | 共通・投票期限以後 | 期限内commit、原rosterと署名 | model_evidence_update→apply_model_evidence | TIMELY行と証拠対 | 時刻申告のみ拒否 | `mad2_public_verify_checks_general_quorums_and_rejects_malformed_evidence` 不正証拠拒否 | B 実装確認 |
| 0007/16/相反quorum | 共通・証拠期限未満 | 同一原本のYESとNO | record_conflict→link_live_approvalの参照更新 | 両票とCONFLICT行 | CONFLICT_HELD、原Claim維持 | `opposing_decisions_hold_only_the_signed_generation_inside_its_deadline` 対象世代だけ外す | B 実装確認 |
| 0007/16/歴史的担保 | 旧・初回登録 | 4席各20,165,333,013 sompi、A+4096、証拠64 | mad2_profile→model_service::bind | 所有者同意と絶対期限 | 金額・期日差異拒否 | `funded_testnet_terms_commit_the_window_grants_and_service_end` 契約固定 | B 実装確認 |
| 0007/16/退任責任 | 旧・解放時 | A+4160以後かつ未決なし | model_service::report→settle_case→sweep | 元席と保留lot | 未決席の解放拒否 | `contested_expiry_retains_the_lot_and_other_releases_continue` 他席は継続 | B 実装確認 |
| 0007/16.1/初回限定 | 旧T12履歴の読取 | 旧終端28714まで未登録、初回だけ | FirstEnrollmentV1→発効履歴 | 独立境界と初回登録行 | T13に引継がない | `first_enrollment_exact_boundary_cold_replay_undo_and_wrong_history` 異なる親を拒否 | B 実装確認 |
| 0007/16.1/境界固定 | 旧T12限定 | 従前設定・Genesisと実親のblock、DAA、Blue、root | mad2_first→FirstEnrollmentV1 | 直前設定と選択辺 | 他発効との共有不可 | `first_enrollment_cannot_share_another_fence` 単独境界限定 | B 実装確認 |
| 0007/末尾/認定CCU | 共通・最小GC2採用時 | meter、基準Job、基準値、上限と報酬規則 | canonical_model_work_opening→verified_model_work | 登録時の仕事量 | 票による値の上書き拒否 | `bft_cannot_admit_under_or_overstated_reference_or_maximum_ccu` 再導出一致 | B 実装確認 |
| 0007/末尾/個別Job難易度 | 共通・最小GC2受付 | 認定値とJob入力、上限 | verified_model_work→Ticket目標 | Job別原本 | 追加議決不要、任意倍率拒否 | `target_uses_reference_model_ccu_and_exact_canonical_ratio` 正確な比 | B 実装確認 |
| 0017/冒頭/停止対象 | 自律・発効以後 | 対象モデル、新規取引だけ | apply_safety→資格 | 他モデルの行を保持 | 対象だけ新規保留 | `autonomous_t12_stored_approval_and_stop_survive_committee_absence` 停止後も原票存続 | B 実装確認 |
| 0017/冒頭/既受理保護 | 自律・停止前受付 | 受理時の資産・義務・期限 | apply_safety→qf1_terminal_court | 停止行だけ変更 | 自動有罪・消却なし | `qf1_overlapping_stops_preserve_unresolved_court_on_restart` 未決維持 | B 実装確認 |
| 0017/1/権限分離 | 旧・個別責任 | BMR1はモデル、個人違反はCourtのみ | 廃止と回収の用途照合 | 案件、裁定別lot | 検証者への一律没収不可 | `verification_can_only_be_collected_for_its_own_offence` 別違反分不変 | B 実装確認 |
| 0017/2/通常配分 | 共通・MOE3計上 | 50/20/20/5/5、端数は原計画順 | moe3_award→役務支払 | 役務別拘束と請求 | 没収原資の混用拒否 | `service_remainder_follows_committed_seat_order` 固定順 | B 実装確認 |
| 0017/2/BFT配分 | 共通・事前役務割当 | BFT分5%、指定済の席 | Moe3ServicePlan→moe3_award | 受取先と未払分 | 未指定を別人へ付替え不可 | `issued_funding_preserves_fees_and_unpaid_bft_after_market_resolution` 未払維持 | B 実装確認 |
| 0017/2/廃止配分 | 旧・決議時 | 対象実額100%burn、BFT受取0 | 廃止→record_retirement | burnと未発行枠を分記 | 処分報奨なし | `closes_real_reserve_preserving_vested_assets` 確定分保護 | B 実装確認 |
| 0017/3/目的別台帳 | 共通・担保受付 | source、用途、owner、モデル、額 | reserve→visit_retirement_lots | 元bond別連番lot | 同じ残高の二重利用不可 | `one_source_two_roles_and_partial_recovery` 残額保存 | B 実装確認 |
| 0017/3/拘束期限 | 共通・解放時 | 元責任期限、未決、unbond可否 | claim_lot_pins_material→release | 元席と責任終了点 | 期限内の解放拒否 | `winner_lot_liability_is_inclusive_and_bound_to_its_duty` 端点まで拘束 | B 実装確認 |
| 0017/3/検証用分離 | 共通・兼務時 | 同じbondのEXECとPANEL | subject_to_retirement→burn_lots | 用途別lot | 検証用を対象から除外 | `bmr1_executor_and_panel_duties_use_distinct_lots_of_one_bond` 別残高 | B 実装確認 |
| 0017/4.1/事件開始 | 旧・原権限あり | 専用開始票、case、親、対象、期間上限 | review::verify→案件 | review原票とOpeningAssets | 無権限・重複拒否 | `bmr1_case_open_and_reject_need_separate_quorums_and_keep_the_original_deadline` 元期限維持 | B 実装確認 |
| 0017/4.1/市場凍結 | 旧・審理中 | 対象モデルと市場、買売とLP | 案件→資格→moe3_order::batch | 市場・未決注文行 | 新規停止、外部escrow維持 | `restore_refuses_dangling_reverse_reservations_and_review_rows` 不一致復元拒否 | B 実装確認 |
| 0017/4.1/資産凍結 | 旧・審理中 | 対象登録・採掘lot、未確定報酬 | review_hold::open→bmr1_receipt_spend_held | case逆引きと予約 | 対象外の検証・資料を継続 | `physical_reservations_follow_journal_and_refuse_missing_or_mispriced_lots` 不足拒否 | B 実装確認 |
| 0017/4.1/事件終了 | 旧・REJECTか失効 | 元排他期限、別の拒否票 | review_hold::closeとexpire→detach | 事件固有の拘束だけ解除 | 独立停止・元責任は継続 | `contested_expiry_retains_the_lot_and_other_releases_continue` 未決保持 | B 実装確認 |
| 0017/4.2/廃止票 | 旧・専用2f+1 | network、case、root、先行状態、lot上限、pool、期限 | Ballot::from_review→廃止 | 原担保と署名済み票 | 他用途・状態変化拒否 | `bmr1_case_open_and_reject_need_separate_quorums_and_keep_the_original_deadline` 権限区分 | B 実装確認 |
| 0017/4.2/恒久終端 | 旧・RETIRED後 | 同じmodel IDまたはroot | retired_artifact→opening_matches_selected_history | retired-modelとretired-root行 | 改名・再認可・解除不可 | `closes_real_reserve_preserving_vested_assets` 市場閉鎖 | B 実装確認 |
| 0017/5.1/実残高 | 旧・廃止時 | pool実MISAKAのみ | from_live_market→burned_misaka_sompi | 市場snapshotと焼却額 | 仮想残高を含めない | `retirement_pool_counts_only_actual_cash_at_the_execution_cut` 現存額のみ | B 実装確認 |
| 0017/5.1/POSITION | 旧・市場終了 | 保有者の確定数量と原注文 | 廃止→venue::viewとcheckpoint | 原市場と保有量 | 凍結後の再売買不可 | `closes_real_reserve_preserving_vested_assets` 確定資産維持 | B 実装確認 |
| 0017/5.2/登録者と採掘 | 旧・廃止時 | 対象モデルの実残額、既回収控除 | visit_retirement_lots→burn_lots | 用途と実額の対 | 額面と残額を区別 | `bmr1_checked_source_preserves_nominal_lots_after_a_prior_slash` 先行減額反映 | B 実装確認 |
| 0017/5.3/未発行 | 旧・廃止時 | 未確定の発行予約のみ | collect_bmr1_receipt_scope→cancel_receipts | 未発行予算を取消 | burn総額に混入不可 | `closes_real_reserve_preserving_vested_assets` 確定済は除外 | B 実装確認 |
| 0017/5.3/拘束済み | 旧・廃止時 | 未確定の実escrow、内部購入と見積の状態 | cancel_receipts→record_retirement | cancelled-receipt行と原資 | 実額だけburn、見積取消 | `bmr1_signed_rider_split_conserves_model_mining_escrow` 実額保存 | B 実装確認 |
| 0017/5.3/確定済み | 旧・決済済 | 確定支払、検証役務分 | bmr1_receipt_scope→cancel_receipts | 支払履歴を保持 | 確定済みを遡及取消不可 | `closes_real_reserve_preserving_vested_assets` 既払不変 | B 実装確認 |
| 0017/6/検証bond | 旧・廃止時 | PANEL、旧Gate Cの検証lot | subject_to_retirement→burn_lots | 原抽選と検証責任 | モデル単位の没収拒否 | `bmr1_fow1_gate_c_lots_follow_the_original_draw_and_prosecution` 検証用途維持 | B 実装確認 |
| 0017/6/個人回収 | 共通・個別裁定時 | 固有の違反と現存する裏付け | 回収→collectible | 個別lotと回収累計 | 同一原資の再徴収不可 | `court_collects_only_the_backed_portion_of_its_lot` 実額だけ徴収 | B 実装確認 |
| 0017/7/分配版 | 共通・原責任受付時 | P2、Court v4と責任profile | recovery_contract→CourtSplit | 原offer、Claim、役務 | 旧49/51、新40/60を固定 | `finder40_uses_p2_cut_and_the_original_court_policy` 元契約で分離 | B 実装確認 |
| 0017/7/混在禁止 | 共通・別責任併存 | 用途別受理点と個別違反 | resolve→回収 | 原責任別の行 | 不明版を旧式にしない | `court_recovery_never_defaults_mixed_contracts_to_legacy` 混在拒否 | B 実装確認 |
| 0017/7.1/発見原資 | 共通・有罪成立後 | 実回収した違反分だけ | 回収→reserve | 違反別回収額 | 名目・未回収は対象外 | `native_recovery_requires_exact_lot_and_accounted_finder_reserve` 回収根拠必須 | B 実装確認 |
| 0017/7.2/発見者 | 共通・資格判定 | 元違反と開示順、選出外を含む適格者の固定plan | Courtの開示→回収 | 原commitとreveal | 同一証拠の複製、別件への転用不可 | `first_disclosure_cannot_be_replaced_or_reused_for_another_case` 原開示を固定 | B 実装確認 |
| 0017/7.2/自己回収排除 | 共通・支払前 | 同一主体と認証済みalias、別outpointを照合 | 回収→受取資格検査 | 主体と原bond | 自己受取拒否 | `bmr1_distinct_outpoints_of_one_operator_cannot_receive_its_court_reward` 別名不可 | B 実装確認 |
| 0017/7.2/未確定終端 | 共通・原期限 | 責任と受取権を分離、複数受給でも合計Q以下 | 回収→精算 | 未確定予約と原期限 | 無資格・未確定分はburn | `finder40_service_marker_requires_original_unexpired_assignment` 期限外拒否 | B 実装確認 |
| 0017/7.3/端数と分割 | 共通・回収の都度 | 同一違反の累積実額×40%床の差 | Offence::collect→CourtSplit::reserve | 既回収と予約差分 | 分割で増額不可 | `finder40_split_two_then_three_binds_one_offence_after_replay` 2+3でも同じ | B 実装確認 |
| 0017/8/原子性 | 共通・状態適用 | source、焼却、取消、現存額保存 | 廃止と回収→選択差分 | 行と予約を同時にundo | 一部失敗時採用不可 | `bmr1_panel_lot_has_one_claim_owner_across_restore_and_revert` 復元で単一所有 | B 実装確認 |
| 0017/9/発効限定 | 共通・能力切替 | 原profileと対象資産への同意 | check_autonomous_authority→案件と廃止 | 旧資産は元同意を保持 | 自律の新規BMR1拒否 | `restricted_model_authority_refuses_legacy_ballots_but_leaves_worker_updates_alone` 無権限拒否 | B 実装確認 |
| 0017/10/停止決議 | 共通・新規 | 専用鍵と定足数、親、対象、規則と期限 | control::verify_inner→apply_safety | 停止headとStopId | 別用途・異なる親拒否 | `scoped_stop_requires_exact_child_and_three_distinct_stop_signatures` 正規qのみ | B 実装確認 |
| 0017/10/停止数照合 | 自律・復元時 | 全StopId、元モデルと最終親、停止数 | check_autonomous_model_history→資格 | sとt行の双方向照合 | 欠落・所有者差・解除混入拒否 | `autonomous_restore_requires_each_stop_id_and_its_original_owner` 2停止を維持 | Δ 実装確認 |
| 0017/10/停止連番 | 共通・制御受付 | 非零連番、件数と解放回数 | selected_safety_head→safety_next | 元停止headを参照 | 壊れたheadで初期化不可 | `malformed_safety_head_never_restarts_the_stop_sequence_or_enables_mining` 新規保留 | Δ 実装確認 |
| 0017/10/解除 | 旧・解除権限のみ | 専用解除票、StopId、元モデル、直前状態、burn欄0 | control::verify→safety_next | 対象t行だけ解除 | 同じ停止の再解除不可 | `testnet_stop_and_release_use_distinct_assigned_quorums` 専用割当 | B 実装確認 |
| 0017/10/初回審理 | 旧T12・原期間 | 64 DAA以内、役務終端まで | review_limit→review_context | 原権限と期限 | 失効で自動廃止なし | `bmr1_case_open_and_reject_need_separate_quorums_and_keep_the_original_deadline` 延期拒否 | B 実装確認 |
| 0017/10/旧burn契約 | 旧・原契約有効時 | Pause支払者、Resume登録者または専用BFT、所定額 | model_pause_v1→model_burn_receipt | 元burn受領行 | 別署名・金額不足拒否 | `model_pause_v1_derives_distinct_authorization_and_blocks_stale_replay` 再利用不可 | B 実装確認 |
| 0017/11/既存責任 | 共通・停止中と解除後 | 原Claim・期限・局所裁定 | 資格とqf1_terminal_court | 未決行維持 | 速度だけで処罰せず、解除時も保留継続 | `qf1_overlapping_stops_preserve_unresolved_court_on_restart` 独立保留維持 | B 実装確認 |
| 0017/末尾/GC2新規契約 | 隔離・新規責任だけ | 原契約の署名済み役務と対象lot | 回収→GC2役務精算 | 元署名と本人別残高 | 旧WorkContext、認証とSafetyFaultを変更不可 | `gc2_p2_two_signed_positions_collect_once_and_leave_an_unsigned_lot_intact_across_replay` 未署名残高不変 | B 実装確認 |

## 適用外と検証引継ぎ

- 上表の静的判定は RFC-0005 資格部分 13、RFC-0007 40、RFC-0017 40 の計 93 件が実装確認。表内の実装残・接続待ち・仕様決定待ちは各0件。統合先における実接続と検証は別判定。旧契約の行は読取り・責任保全と新規受付制限について数え、T12からの移行を行わない。
- 分母外は RFC-0007 §§10–15 と RFC-0017 §11 の将来のルール更新。RFC-0007 §10 の明示的延期と両文書冒頭の権限限定に従う。MWA1、旧自動採用、旧二階層の新規受付も対象外。未承認の発効値や審査済みモデル数を既定値で補わない。
- [46項目](../devnet/verification-46.md)のうち A01–A03、A06、B01–B03 は初期認可7モデルと有償実行6モデルを別に照合。A04–A05、B06、B09–B11 は原資料・独立席・不一致・未決を照合。A07–A13、B15 は同一DAAの枝変更、BFT全席停止と後続役務、再起動と同期を追う。C01–C06、D05、D07、D08、D11 は受賞から決済・再投資、確定Burn、権限、原責任、3網で同じ契約の判定を突合する。全46項目の当会期証跡は実動担当が別途取得する。
- 合成事例のGPT API reviewは gpt-6.3-astra high、承認済みハッシュ `7343a4a70947b481e37ece45d69ecbb68273e82186f0241be40ccbe01117d689`、入力175、出力5227（推論226を含む）、完了。既認可の委員不在時の継続、停止・原債務・評価区分を復元時にも保つ観点を採用。ソース変更と回帰は手元で作成した。独立監査への算入なし。
