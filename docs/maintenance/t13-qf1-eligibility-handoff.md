# T13 QF1 採掘資格・非報酬評価・復元の引継ぎ　Codex④

2026-12-28。専用 `codex/t13-qf1-eligibility`、基点 `d195676808fd2c4f5d422307ae6c4719092d42e0`、実装 `1e85b8739419b2775cd9406b1a635d7acf6afb72`。起動・移行と初回配賦の統合後からの差分。①が統合する。実装時に `codex/t13-integrated` の `18637c8883` と仮マージし競合なし。実マージ・pushなし。

[担当仕様](t13-codex4-resume.md)、[不可侵原則](../PRINCIPLES.md)、[RFC-0005 §§7〜12](../rfc/0005-qf1-qwen3-execution-profile.md)、[ADR-0005](../adr/0005-qwen3-execution-and-readout.md)を基準に、[RFC](../rfc/README.md)・[ADR](../adr/README.md)の0004（Ticket）、0007（追加）、0008・0011（再実行とCourt）、0012・0017（役務と停止）、0015（受賞と決済）、0018（保存）、0020（発効境界）を適用。既存の受付契約、最小検証GC2の別役務と旧契約の検査を維持する。

## 通常経路と確認範囲

以下のcoreは `consensus/core/src`、remoteは `misaka/palw/remote/src/tb1_exposure`。判定は静的照合。Rust 30ファイルの構文、差分の空白、回帰定義を確認した。型検査・コンパイル・試験、実DB、署名、支出、公開操作は行っていない。

| 要件 | 実装入口と照合事項 | 回帰または次の確認 |
|---|---|---|
| QF1-01 | `tir/lower/src/qf1/program.rs` の固定graphとcore `palw_qf1.rs` の `ReadoutBinding::from_step_space`。欠落block、範囲外参照、未commit logitsを拒否 | `fixed_scale_program_has_in_range_reads_over_the_full_tir_position_domain` と下記の不正参照。実artifactのgain共有・QK norm・untied差分を別途照合 |
| QF1-02 | remote `qf1.rs` の登録tokenizer、`Qf1Prompt::frame` と `input_court`。区間を維持し32 byteを上位・下位の順に64 token化 | 全256値の新規回帰と `legacy_history_keeps_the_registered_nibble_frame_and_job_positions`。実tokenizerの区間KAT待ち |
| QF1-03 | `tir/lower/src/qf1.rs`、`tir/exec/src/fused/metal/self_test.rs`。規範整数変換とkernelの比較 | `compare_qf1_softmax`。全commit値、丸め、飽和、RoPE、同点の独立2実装照合は未実施 |
| QF1-04 | `check_capacity`、`stop_reason`、`LocalInstance::produce_trace`、`judge_stop`。原上限で独自に停止を決定 | `qf1_stateful_prediction_boundaries`、`qf1_original_requires_actual_stop_and_complete_trace_budget` |
| QF1-05 | `Readout::step` / `finish`。37 vectorの順、幅、符号、streamと最終digest | `qf1_native_readout_matches_supplied_vector_and_generation_boundaries` に末尾の禁止値を追加。実値は `private_qf1_8b_archived_readout` |
| QF1-06 | core `palw_qf1/{tir_court,readout_court,decision_court,terminal}.rs` とremote `exec_input/terminal_case.rs` の共通裁定、原開示とmarker照合 | `authenticates_both_records_before_adjudicating_the_terminal_link`、早期Stop反証。実weight、KV、見出し・path差替えを別途実測 |
| QF1-07 | `TreeBuilder`、`TreeRoot::verify_opening`、`ticket`、`ticket_qualifies`。署名・搬送を変えても再抽選しない | `streamed_disclosures_verify_for_every_index_in_ragged_trees`、`private_qf1_work_key_matches_composite_and_portable_artifact` |
| QF1-08 | `tir/exec/src/node/qf1/cost_review.rs` の `verify_independent_original` / `verify_shared_original_pair`、SDK `qf1-paired-cost` | `compare_first_and_warm_qf1_jobs`。G-USE、追加費用、batch・cache・前処理、実機測定待ち |
| QF1-09 | core `palw_state_v2/common_admission.rs`、`canonical_ccu.rs`、`fast_jobs/execution.rs`、`palw_bond_budget_v1/preflight.rs`、`palw_tb1/{exec_registration,moe2_exec_close,qf1_original_carrier,qf1_work_carrier}.rs` | 下記の採択・停止・見積・Final検査。登録済みHEX64と隔離契約の正例を残す |
| QF1-10 | remote `exec_input/{panel_cut,panel_duty,evaluation,end_case,terminal_case}.rs` → core `palw_state_v2/qf1_terminal_court.rs` と `qf1_terminal_court/restore.rs` | 一致・不一致・欠落、再編と復帰の新規回帰。通常workerによる実資料・実選出の確認は別担当 |

## 受付から復元まで

1. 追加モデルは選択された提案・決議・世代・artifact・kernelと既存の技術互換判定を参照する。`paid_model_input_at` は有効なYESまたは固定Genesisの原登録、現用TIR契約、市場・停止状態を照合する。未知の評価値は自動採択に使わず、測定を投票条件に加えない。稼働済みの認可に委員の再接続を要求しない。新規JobとEXECの両方で再確認し、引受済みの仕事は `retained_model_work` から読む。
2. `registration_prompt` は署名時の区分を保持する。`LocalInference` は評価のみ、`PrivateBallotIntent` は署名済み資料の保存のみ。`REVIEW_HOLD` を維持する。`PrivatePaid` と `RegisteredHex64` はそれぞれ元の発効条件で扱う。`paid_input` を予約と `decode_work` のFinal・旧MOE2・MOE3に適用。混在見積から部分予約を作らない。評価の元見積は読戻せても資金割当に使えない。Court記録が読めない場合は旧決済に移さない。
3. 評価では `LocalReplayDraw::evaluate_published_original` または `BranchExecInput::evaluate_native_original` を使う。既存の1席メッセージ入口も同じ処理を呼ぶ。元ブロックは通常DBか保全したsource bodyから取得し、署名、登録、入力、原期限、選択枝を照合。現行G14はEXEC所有者と記録済みproducerを除外する。private cutの候補資格は元の外側のpolicyが与え、対象者混入時は抽選前に拒否する。既存複数席契約は従来どおり。
4. 原資料で完全再実行し、全件数・4 root・Ticketの一致時のみ承認メッセージを返す。選択先またはimport epoch変更時はやり直す。未決事件・資料不足では成功を返さない。Stop・End開示、認証済みEXECの局所関係は `judge_disclosure` で検証。公開End取得は既存の有界な履歴読取を共用する。取得範囲を超えた場合は保留し、認証できる開示を渡して再判定する。未局所化の差は `NeedsOpening`、反証成立時は `DirectCase` のpayloadとmarkerを既存の提出経路へ渡す。メッセージ専用APIでも `EvaluationMismatch` から取り出せる。対話手順や新規支出権を作らない。ケースの生成・選択枝への収録・裁定確定は別段階で、`read_published_terminal_verdict` と `qf1_court_outcome` で読み直す。
5. 保存はkernel routeの既存QF1表で、R受付、I枠、G14EXCL1除外、D選出、A承認、V未決裁定、O状態、M資料、G14MPND1件数、F反証を照合する。現行G14の適用と公開Final資格を分離。旧行の契約を今の値で補わない。起動・Pruned IBDは `check_winner_stock_snapshot` → `restore::validate_snapshot`、Archival再生・reorgは `check_delta_before_replay_v2` → `restore::check_delta`。復帰後に同じ点で `qf1_original_receipt`、`qf1_panel_draw`、`qf1_evaluation_reply_open`、`qf1_material_required_at_tip`、`qf1_court_outcome` とstate rootを照合する。

## 新規回帰索引


`consensus/core/src/palw_bond_budget_v1/preflight.rs`

- `incompatible_new_input_holds_only_its_model_without_reallocating_capital`

`consensus/core/src/palw_qf1.rs`

- `malformed_readout_dependency_never_reaches_a_producer`

`consensus/core/src/palw_state_v2/qf1_terminal_court/restore/tests.rs`

- `qf1_evaluation_reply_needs_live_draw_and_no_pending_verdict`
- `qf1_intake_replay_rejects_detached_admission_and_duplicate_selected_slot`
- `qf1_material_restore_keeps_request_identity_original_due_and_legacy_compaction`
- `qf1_overlapping_stops_preserve_unresolved_court_on_restart`
- `qf1_restart_requires_the_selected_original_deadline_and_replay_seat`
- `qf1_restore_reconciles_unresolved_verdict_rows_in_both_directions`
- `qf1_same_daa_reorg_cannot_reuse_a_sibling_approval_or_extend_the_window`

`consensus/core/src/palw_state_v2/tests/mad2_conflict.rs`

- `qf1_new_input_requires_the_selected_yes_and_compatible_kernel_at_the_same_daa`

`consensus/core/src/palw_tb1/moe2_exec_close.rs`

- `identical_descriptor_and_quote_cannot_promote_local_or_held_input`

`consensus/core/src/palw_tb1/qf1_original_carrier.rs`

- `local_replay_does_not_acquire_public_winner_terms`

`consensus/core/src/palw_tb1/qf1_work_carrier.rs`

- `evaluation_and_intent_never_open_final_or_award_work`

`misaka/palw/remote/src/tb1_exposure/exec_input/evaluation.rs`

- `evaluation_authenticates_a_premature_stop_before_filing`
- `evaluation_compares_every_root_count_and_ticket_before_approval`
- `evaluation_excludes_executor_producer_and_alternate_seats`
- `evaluation_only_files_a_refuted_relation_on_its_own_receipt`

`misaka/palw/remote/src/tb1_exposure/qf1.rs`

- `qf1_all_bytes_keep_high_low_digit_and_segment_positions`

## 統合後の別担当による検証

- ①の統合版を固定し、型検査、対象回帰、必要な候補ビルドをまとめて行う。非報酬評価のremote入口は既存の `private-tb1-tir` 構成で確認する。[全46項目](../devnet/verification-46.md)のA01〜A13、B01〜B15、C01〜C07、D01〜D11を毎会期の計画・実施・結果台帳にすべて含める。候補、契約と発効点、対象、測定手順、証跡先、結果、未実施理由、再開条件を各行に残す。別会期を合算しない。
- A03〜A05・A12〜A13、B01・B06・B09〜B13では非報酬評価と同一モデルの正規有償契約を別Claimで観測する。採択前後、BFT全席停止、重複停止と一部解除、同一DAAの兄弟枝、未決のままの再起動、複数GCとPruned IBD、Archival再生で原受付点・期限・資料と承認を比較。欠落・別枝・応答遅延で成功しないこと、元の選出1席と独立役務を確認する。
- C01〜C07、D08・D10・D11では評価による受賞、予約、資本、POSITION、報酬UTXOと新たな支出権の増分がゼロであることを確認。有償側は全6有償モデル、並列Job、6交代・第7世代を含め、初回Final、自然受賞、拘束・成熟、決済、再投資、無人後続Jobを個別判定する。他の全行も維持する。
- 公開実値は未設定。独立監査、実artifactとtokenizerの照合、機材別の正確性・費用・有用性測定、実動合格、公開判断は未実施。これらを追加モデルの投票要件にしない。公開発効・配備・保留解除は今回の対象外。

## GPT API利用記録

全担当が個別の合成入力でGPT-6.3 Astraの `review`、推論強度highを使用。プレビューと送信SHA256を照合、4件とも完了。推論は出力の内数。API回答は実行せず、独立監査の証跡には数えない。

| 担当 | SHA256 | 入力 | 出力 | うち推論 | 判断 |
|---|---|---:|---:|---:|---|
| 主担当 | `1fd4e7cae4fc65205c44754b9c318dd1869bce645df40b290bc052c4d4609c1f` | 190 | 3848 | 383 | 判定区分、選択点・原期限の再確認と支出権の分離を採用 |
| 資格 | `a64840cf5cabfa98fe81f0f62a6c5e5278e6765a7bb5a7436410e2801b439d44` | 172 | 2381 | 186 | 受付時点と履歴を区別。混在batchの部分救済は一括予約契約に反するため不採用 |
| 報酬 | `83f24b292c140b8aa77f42e283b60c0e757c20594aff98546b384327ad76d94c` | 162 | 2457 | 289 | 元登録を照合しmarker単独の認可を避ける |
| 復元 | `368686299f1c92b38ce4bc7ed7e3dff624ec0a5c483e507cdfef4be7e3b90905` | 180 | 1119 | 144 | 同一DAAの別枝、停止後の責任、旧行からの昇格防止を採用 |
| 合計 | 4件 | 704 | 9805 | 1002 | 合計10,509トークン |
