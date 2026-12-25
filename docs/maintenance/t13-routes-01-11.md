# T13隔離候補の旧経路 01〜11

2026-12-26。調査基点 `db64432280f06543350341d8f38fa55a8fe27b63`。全行の判定は `STATIC_ONLY`。行番号と識別子はこの版のもので、処分は[移行設計 §11](../rfc/0020-devnet-release-and-migration.md)と[採択理由](../adr/0020-devnet-activation-and-document-governance.md)による目標を示す。[既存の削除目録](removal-manifest.json)は過去の文書の記録であり、実装の退役件数には含めない。

- `C/` は `consensus/core/src/`、`V/` は `consensus/src/pipeline/virtual_processor/`、`P/` は `kaspad/src/palw_panel/`。以下の回帰名は基点で確認した試験の識別子。実行結果と削除後の受入試験は別記録にする。
- T13新規契約では旧成功効果を除去する。T12等の既受理契約は、元genesis・受理DAA・設定・署名domainを特定し、未決件数・額・commitment、保持期限、責任終端、認証された移行起点または同一履歴の再生方法が揃うまで `HISTORY` を保全する。これらの実台帳値、候補digest、全入口からの到達可否は未確認。旧profileで成功する試験を新規の合格件数に加えない。
- 受付の共通点は `C/palw_state_v2/objects.rs` の `apply_object_inner`。objectごとの前提、receiptの時間、対象によってTIRの資格も検査してから各handlerへ渡す。分岐の実在だけで現在の公開網における受理可否を判断できない。全行でDEL-01・08・10の新規拒否、履歴復元、配布物照合を要する。

## 01 MAD2 authority不在時のActive（RFC・ADR 0007、0017）

- `C/palw_producer_v2.rs:76` の `palw_producer_class_hold_v1`、`C/palw_bond_budget_v1/preflight.rs:558`、`C/palw_state_v2/gc2_panel_v2.rs:264` → `C/palw_state_v2/common_admission.rs:191,302` の `model_mining_authorized_at_cut` → `model_authorized_at_cut`。停止、BMR1廃止、審査中、YESに結び付くartifact、明示genesisのauxキー `z` を区別する。市場決済・診断も同じ判定に依存する。
- `KEEP` 共通認可と `record_decision`、`apply_safety`、`apply_retirement`。新規Active代替は `REMOVE`。基点では権限不在かつActiveの例外を、明示cutがありDAAがそれ未満の場合だけに絞っている。ここは `HISTORY`。cut未指定と等号での拒否を保ち、旧期間再生が不要になるまで削除しない。
- 回帰は `a_legacy_active_class_requires_explicit_admission_for_new_work_at_the_cut`、`active_real_attempt_without_common_mining_authority_is_skipped_when_merged`。新genesis設定、停止時の資本再配分とRPCの同値性は未確認。

## 02 DNS投票・anchor・veto（RFC・ADR 0015、0020）

- `V/processor/dns.rs:146–164` の `dns_reorg_outcome_checked` は現職sinkのDAAで `dns_voting_retired_at` を評価し、退役前だけ `V/dns_bft.rs` の `dns_bft_gate_refusal` へ進む。`dns_bft_confirmed_state` → `dns_bft_evaluate` → `dns_bft_read_accepted_votes`。別途 `consensus/src/processes/transaction_validator/mod.rs` の `check_dns_retirement` がある。
- `REMOVE` 新規投票・事前投票、anchor更新、veto、専用報酬。`HISTORY` 退役前票、bond viewと未決解除。`MOVE_SHARED` は `C/dns_finality.rs` の `coinbase_spend_settled`。UTXO validatorと `kaspad/src/palw_tb1_holder/successor_exchange/funding/edge_booking/sponsor.rs:102` も参照する。`KEEP` peer discovery、MAD2、TB1。旧履歴を再生でき、共有満期判定が一致してから専用実行系を外す。
- 回帰は `rfc0012_retirement_uses_incumbent_and_ignores_opposed_dns_anchor`、`rfc12_every_dns_authority_read_is_inventoried_and_gated_by_the_retirement`。DEL-05、bridgeのanchor参照、未決bondの実数は未確認。

## 03 所有者のmodel line退役（RFC・ADR 0007、0017）

- `misaka/apps/cli/src/main.rs:3560,5788` の `PalwCmd::LineRetire` → 同階層 `palw_line.rs:962` の `line_retire` → `C/palw_model_lines_v1.rs:408` の `palw_model_retire_message_v1`。案内は `web/misaka-options/app.js:3686`。`V/processor/palw_validate/model_market.rs:211` の `palw_validate_model_market_object_v1` はowner署名を検査する。`apply_object_batch_03_v1` → `C/palw_state_v2.rs:23688` の `apply_model_line_retired` はactive bondを要求し、lineの状態、猶予後の退役DAA、存在する市場の買付停止を書き込む。
- `REMOVE` まず専用CLI生成と案内、次に新契約での単独writer。`HISTORY` は `C/palw_lifecycle_objects_v2.rs:1766` のtag 32、`misaka-palw/model-line/retire/v1` と旧行・undo。`KEEP` MAD2・BMR1。全入口で正しい旧署名でも新規に市場を閉じられず、既存保有量と猶予を復元できることが条件。
- 回帰は `roles_are_the_owners_to_set_a_transfer_resets_them_and_a_genesis_line_has_nobody`。旧版成功を含む。`immutable_models_freeze_legacy_versions_and_preserve_history_and_undo` の拒否対象は版の公開・昇格・撤回で、退役拒否は別試験が必要。

## 04 compact V4（PRINCIPLES §2、RFC・ADR 0020）

- `C/palw_claim_compact_v1.rs:20` の退役定数はtrue。`C/palw_claim_compact_v4.rs:122,167` の `validate_paid_round_v4` と `assert_paid_compact_consistency_v4` は拒否後にもV4検証本体を持つ。前者を `C/palw_claim_challenge_fold_v2.rs` の `round_message`、`round_lock`、`round_receipt`、`C/palw_paid_claim_read_v1.rs` 等が呼ぶ。
- `REMOVE` 常時拒否後の本体と専用登録・設定。`MOVE_SHARED` 非V4の `row.validate` と異種binding拒否を旧roundの所有側へ移す。`KEEP` 予約table 138の非空拒否、旧tag。`C/palw_claim_local_paid_archive_v2.rs:394` が `compact_proof_binding_key_v4` を読むためarchiveの整合性検査を維持する。全量の削除にはkernel・wire scanner・fixtureの残参照確認が必要。
- 回帰は `compact_v4_is_retired_on_every_preset_and_refused_when_configured` と `compact_v4_table_is_138`。V3の正常再読・異種行混入拒否を別に確認する。

## 05 多数receipt（RFC・ADR 0008、0011）

- `kaspad/src/palw_panel.rs:10913` → `P/collector.rs:816–819` の `collector_tick_v1` → `consensus/src/consensus/mod.rs:7881` の `palw_v2_receipt_quorum_assemble` → `V/processor/palw.rs:6857` の実装。`C/palw_panel_v2.rs` に `validate_receipt_quorum_v2_with_economy`、`objects.rs:2641` 以降に `ReceiptLicensed`、担保検査と `license_rcore_v1` がある。
- `REMOVE` 旧多数で新規licenceを得る生成・受理。`HISTORY` 元の署名・責任lot・報酬。`KEEP` G14選出1席の再実行と `C/palw_state_v2/qf1_terminal_court.rs` の `fold_terminal_court`、公開反証。保護された1席承認への分岐もあるため共通受付を一括削除できない。
- 回帰は旧 `palw_v2_a_signed_quorum_licenses_a_claim` と `public_g14_final_without_a_committee_obeys_the_original_court_and_funding_bounds`。DEL-02・03の新規と既存責任の分離は未実測。

## 06 S1部分coverage（RFC・ADR 0008）

- `P/collector.rs:812` → `palw_v2_receipt_coverage_assemble` → `V/processor/palw.rs:7050,7158`。`C/palw_panel_v2.rs:3304,3544` の `validate_receipt_coverage_v2`、`palw_select_coverage_licence_v2`、`objects.rs:3177` の `ReceiptLicensedV2` に接続。V3 receiptのmask、署名、座席、原窓に依存。
- `REMOVE` 部分一致から肯定を作る分岐。`KEEP` 監視、局所反証、共通collectorの役務搬送。`HISTORY` 旧署名と担保。`kaspad/src/palw_panel.rs` の `palw_seat_receipt_forms_v1` と補足receiptも含め、部分検査で新規承認にならないことが条件。
- 回帰は `t70_past_the_fence_sampled_counts_in_no_quorum_and_no_coverage`、`audit_6_the_coverage_door_keeps_the_quorum_price`。Sampled拒否だけでは部分Validの経路は未確認。

## 07 S2 optimistic licence（RFC・ADR 0008）

- 実際の組立は `P/collector.rs:822` → `palw_v2_optimistic_assemble` → `V/processor/palw.rs:7382,7405`。`C/palw_panel_v2.rs:3580` の `palw_select_optimistic_licence_v2` と `objects.rs:3258` の `OptimisticLicensed` が旧成立条件と担保処理を担う。`REMOVE` 新規生成・成功分岐。`HISTORY` 既成立分のlock・責任・報酬。`KEEP` G14の完全再実行。
- 別の削除候補は `kaspad/src/palw_panel.rs:209–212` の `mod batch_licence` と `P/batch_licence.rs`。同ファイルの `PalwReceiptWindowSignerV1`、`PalwBatchWindowPoolV1`、`palw_batch_licence_offer_v1` は内部定義・試験だけで、外部呼出元を基点で検出しなかった。専用の署名器・poolとfixtureを除去しても上のS2組立は別に残る。coreの `PalwSeatWindowV1` とfingerprintを変えない。
- 回帰は旧 `adr0133_s2_an_optimistic_licence_folds_past_the_fence_and_is_refused_below_it`、`the_fence_is_dormant_on_every_shipped_preset_and_testnet12_is_the_release`。配布featureでの残存とS2新規拒否は未確認。

## 08 shard licence（RFC・ADR 0008、0009）

- `P/tir_shard.rs` の `parts_to_offer` → `P/collector.rs:978` のTIR搬送。`objects.rs:1615,1682` には `TirShardReceiptLicensed` と別の `ShardReceiptLicensed` がある。後者は `C/palw_shard_licensing_v1.rs` の `palw_shard_quorum_v1` とprogressを経て最後のpartで `license_claim`。抽選部品は `C/palw_shard_panel_v1.rs` の `derive_shard_panel_v1`。
- `REMOVE` 分割票による新規licence。`MOVE_SHARED` 共有の局所演算・opening・搬送。`KEEP` `tir_shard_public_court_move_v1` 等の現役反証用途を追跡して残す。`HISTORY` 処理中のpart・担保。各方式の成立済み状態と未決Courtの復元を条件とする。
- 回帰は `a_sharded_claim_licenses_on_its_last_part_and_its_progress_lives_only_in_between`、`the_shard_collections_enter_the_root_and_the_carriage_only_once_written`。TIR側と非TIR側で個別に拒否確認が必要。

## 09 Vertex票（RFC・ADR 0008、0012）

- `P/seat_progress.rs:1835` の `seat_progress_tick_v1` → `P/vertex.rs` の `palw_vertex_verdict_leaf_v1`・book → `P/collector.rs:1036` の `palw_vertex_object_v1` → `objects.rs:408` → `C/palw_vertex_fold_v1.rs` の `apply_vertex_v1`、`count_verdict_v1`、`license_from_tally_v1`。
- `REMOVE` 新規票生成・集計、専用設定とdrill。`HISTORY` `C/palw_vertex_v1.rs` の `PALW_VERTEX_MLDSA87_CONTEXT_V1`、二重署名防止の最終round、held責任と `charge_held_attesters_v1`。`KEEP` 共通搬送。旧責任の清算、journalの非巻戻しを確認後に旧専用状態を外す。
- 回帰は `the_licence_is_the_tally` と `a_seat_seals_one_vertex_a_round_and_never_signs_a_round_twice`。旧票の再送と既存責任のreorgは未確認。

## 10 Panel省略（RFC・ADR 0008、0009、0015）

- `C/config/params.rs` の `palw_panel_free_v1` → `C/palw_panel_free_v1.rs` の `validate_palw_panel_free_v1` → `C/palw_panel_free_gate_v1.rs` の `verify_v1`。pin集合は空。`V/processor/palw.rs:10280,10422` の `palw_kernel_opv_fence` がextrasを構成し、`C/palw_state_v2/fold_read.rs:729` の `reward_gate_v1` が `C/palw_opv_bootstrap_v1.rs` の `palw_reward_gate_v1` を呼ぶ。
- `REMOVE` Panel省略の新規設定、成功Final・報酬・creditの専用処理。`KEEP` 公開Court・資料要求。`HISTORY` 対応済み識別子と拒否境界を保全。pinが空でも設定・実行系が残る。実際に有効だった契約の有無、canonical IDの不変性、他の役務gateへの影響を確認してから外す。
- 回帰は `rfc0015_every_preset_is_dormant_and_every_real_activation_is_refused` と `rfc0015_dormant_and_never_leave_the_handshake_identity_and_fork_ids_unchanged`。運用設定と配布物は未確認。

## 11 旧独立Gate C（RFC・ADR 0008、0011、0012）

- `C/palw_rfc0018_v1.rs:103,154` の `gate_c_governs` は元Claimの受理DAAと開始点を読む。`C/palw_security_certification_fold_v1.rs` の `commit_at_final_v1`、`commit_native_mining_v39`、`commit_fow1_final_v1` を区別する。後者は `C/palw_state_v2/qf1_terminal_court.rs:4991` の `fold_terminal_court` で持越し契約の期限内Court閉鎖を検査してから呼ぶ。`C/palw_kernel_route_fold_v1.rs:3086` → `sweep_security_certification_v1`。ノード側は `kaspad/src/palw_panel.rs:10898` → `kaspad/src/palw_cert_duty.rs` の `cert_duty_tick_v1`。
- `REMOVE` 新規旧契約の発行・抽選・worker。`HISTORY` 既受理の未決役務、署名、held reward、attestor lot、原期限、`C/palw_security_certification_v1.rs` のtable 136。開始点だけでは新規契約を分離できない。全発行元で元契約を識別し、既存義務の終端まで処理を維持する。`KEEP` 最小検証GC2の `C/palw_minimal_review_v1.rs` の `candidate_order`、`verify_approval`、選出G14と別の担当、現行GC2の保存復元。
- 回帰は `public_g14_cannot_fall_back_to_a_carried_gate_c_commit`、`bmr1_fow1_gate_c_lots_follow_the_original_draw_and_prosecution`、`independent_gate_c_order_excludes_the_selected_g14_control_group`。DEL-03・04の実台帳、旧署名転用拒否と新GC2の決済は未確認。

## 静的証跡の再取得

リポジトリ直下で基点を指定する。旧経路削除後も同じ版の調査箇所を取得できる。

```sh
base=db64432280f06543350341d8f38fa55a8fe27b63
git grep -nE 'PalwReceiptWindowSignerV1|PalwBatchWindowPoolV1|palw_batch_licence_offer_v1' "$base" -- '*.rs'
git grep -nE 'line-retire|LineRetire|fn line_retire' "$base" -- misaka/apps/cli/src web/misaka-options
git grep -nE 'validate_paid_round_v4|compact_proof_binding_key_v4|commit_fow1_final_v1|coinbase_spend_settled' "$base" -- '*.rs'
git grep -nE 'collector_tick_v1|palw_v2_(receipt_(coverage|quorum)|optimistic)_assemble|palw_vertex_object_v1|parts_to_offer' "$base" -- kaspad/src consensus/src
```
