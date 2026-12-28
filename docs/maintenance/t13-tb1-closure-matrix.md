# RFC-0006　独立回・委員会交代・自律復旧の通常経路

①の統合79〜84。起点は `codex/t13-integrated` の `8b22eee2546959ab57eea52c2268e6e17d299a8d`。表中の「基点」はこの版、「79」は初版差分、「80」は `460dfa9ac0ac5d8d507f1114b703262286ad877e`、「81」は `5332e14bb749e89d35da58247b517c469b693295`、「82」は `43c1d5ccf559ab4a20ba7c449f36bf83a3daef56` からの差分（コミット番号は親台帳で記録）。[完了条件](t13-rfc-closure.md)／[RFC-0006](../rfc/0006-tb1-randomness-and-release.md)／[ADR-0006](../adr/0006-threshold-randomness-and-custody.md)に従う。

対象はT13新規Genesisの常駐Holder。ここで分解した20件は実装確認20件。RFC全体の分母は未確定。実装確認は静的な呼出し・回帰定義の照合のみ。対象版が未発効なら公開運転の可否を含まない。

## 通常経路と判定

入口は[HolderService](../../kaspad/src/palw_tb1_holder.rs) の起動ループ → [Exchange::poll と tick](../../kaspad/src/palw_tb1_holder/successor_exchange.rs)。独立回は [fast_cycle](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle.rs)、交代は [handover_votes](../../kaspad/src/palw_tb1_holder/successor_exchange/handover_votes.rs)、有償搬送は [funding](../../kaspad/src/palw_tb1_holder/successor_exchange/funding.rs) → `publish_funded` に戻る。下表の相対モジュール名はこの3経路を指す。選択受理と手元の送達は別に観測する。

| 要件ID・根拠節・版 | 採択状態・対象網・受付境界 | 入力・権限・時計・上限 | 通常入口→消費先 | 保存・undo・再開 | 外部観測と拒否理由 | 回帰名と期待値 | 実装commit・判定・残件 |
|---|---|---|---|---|---|---|---|
| 0006/5.1/通信分離 | 設計採択、共通役務 | 種別別の有限受信・期限 | ingress::Listener → tick → 個別受信 | 未完対話を失効、完全な受信票は検査待ち | 通信時間と照合待ちを分離 | dialogue_deadlines_run_across_all_lanes_without_consuming_signed_pushes で対話だけ失効 | 基点・実装確認 |
| 0006/6.1/独立PANEL | 常駐版、凍結後 | EXECの元JobとPANELの元Claim・原期限 | poll_round → DutyWindow::read → poll_publication | 元凍結と台帳が不一致なら再照合 | WouldBlock、兄弟回は継続 | candidate_reaches_original_between_writes_without_expiring_sibling で対象だけ停止 | 基点・実装確認 |
| 0006/7/公開証書 | 短窓契約限定 | 元ラウンド・署名者・閾値 | publication::short_quorum → queue_publication | 保存済みの組を検査し別署名へ置換禁止 | 別枝・鍵差異は不成立 | retained_short_quorum_rejects_branch_key_or_signature_changes_without_reassembly で組替えなし | 基点・実装確認 |
| 0006/9.2/選択辺 | 新版のみ、旧固定Blue契約は維持 | 受理点・次の選択親子・Blue・DAA | edge_review::live → checked_schedule → exchange_windows → ROLE搬送 | 選択された接頭部だけ復元 | 飛越で辺を加算しない | blue_jumps_never_buy_edges_and_equal_daa_counts_twice で1子1辺 | 82・実装確認。初回・後継の相違と選択親の再読を下記に記録 |
| 0006/9.3/移行中の停止 | 共通、交代票・公開処理 | 選択親、取込epoch、IBD移行、候補世代、排他期限 | tick → ballot_current → handover_votes::current | 同期移行時に対話破棄、原本を保持 | WouldBlock、送信なし | stable_import_does_not_authorize_a_handover_frame_during_transitional_ibd で安定表示中にも遮断 | 79・実装確認 |
| 0006/9.3/再接続 | 共通、再告知・支払前 | 合意実体と選択点・署名済み取引 | Pending::bind → announce_on_connect と publish_funded | 実体交代で通知・対話を破棄、永続台帳から再選択 | 同一番号の別DBへ再送しない | an_identical_tip_import_and_generation_do_not_keep_notices_on_a_replaced_instance で新DBの通知だけ再開 | 79・実装確認 |
| 0006/9.4.1/交代署名予約 | 前任認証契約 | 親権限、原本、署名前の現用条件 | prepare_handover_vote → local_vote → successor_vote_intent | 予約だけ残れば不確定停止。原本読取後と署名前に再確認 | 署名保留、原本差異は拒否 | view_change_during_vote_read_or_intent_never_creates_a_new_signature と uncertain_or_inconsistent_ballot_stays_blocked_without_replacement で再署名なし | 79・実装確認 |
| 0006/9.4.1/交代原本保護 | 同上、署名後 | 元席の署名と固定文面 | local_vote → verify_vote → retain_once → poll | 署名直後の移行でも原本保存、再開時は検証済み原本のみ | 再検査まで票は非公開 | transition_after_signing_preserves_the_only_original_before_relay_and_resumes_without_resigning で重複署名なし | 79・実装確認 |
| 0006/9.4.2/候補交代 | 段階認証契約、全候補 | 世代範囲・当選席・担保・鍵 | funded_enrollment → Plan::packet、選出後にselected_intent → funded_duty_key | 元の世代別intentと原本を照合 | 不足・異なる前任を拒否 | six_successor_intents_restore_without_reopening_the_signed_scope で範囲を延長しない | 83・実装確認。有限委任の選出前診断と登録後の再確認は下記。実配置の応答は未測定 |
| 0006/9.4.3/交代票中継 | 前任有効中 | 前任3/4、3秒で3接続まで、各席1秒間隔 | handover_votes::poll → fanout → collect_quorum | 組立と公開原本は同一、交代で予算を戻さない | 非公開組立は支払対象外 | rolling_budget_expires_one_start_at_a_time_even_after_seat_change で席変更にも上限維持 | 基点・実装確認 |
| 0006/9.5/認証済みの起動 | 新版、通常開始・再提示 | 旧席認証と後継4席、選択親、原期限 | funded_role_with → incoming_epoch_start → palw_tb1_epoch_start_payload | 保存証明と選択済み4席の登録を再照合 | 不足時は開始不可 | all_four_lots_required_and_reader_failure_propagates で欠落を拒否 | 84・実装確認。前任の運転中に preview_start、実候補で start_fits。回帰と範囲は統合84を参照 |
| 0006/9.5/独立保管 | 事前認証窓付きROLE・保管先設定時 | 選択済み前任証明、4席、再開記録、世代、2保管先 | certified_successor → start_original → Stores::poll → incoming_epoch_start後に再取得 | 2か所の同期保存と読戻しを個別判定。開始時は現台帳と一致する1部で復元 | 不一致、世代範囲外、差し替え、全欠落で復旧保留 | incomplete_copy_is_not_prepared_but_one_exact_replica_can_restore と a_write_completion_is_not_a_fresh_recovery_read で保存と再取得を区別 | 81・実装確認。実際の障害領域の独立性は運転担当が確認 |
| 0006/9.5/起動搬送の事前予約 | 事前認証窓付きROLE・常駐支払 | 後継の元認可、指定席、専用原資、累計額、件数、署名後の搬送量 | funded_role_with → prepare_start → prepare_role_packet(Hold) → policy.reserve | 同じ役務アクション・原本・入力で再開。送信時に元予約を再照合 | 別席、別目的、費用超過、入力競合は保留。予約時の署名と送信なし | only_exact_start_carriers_can_enter_the_unsigned_role_hold と a_future_start_and_its_dispatch_keep_the_same_finite_payer_scope、既存 ordinary_role_publication_reopens_only_its_original_fee_reservation | 81・実装確認。選択済みの予約と起動取引の同時収容は統合84を参照 |
| 0006/9.5/起動原本の搬送 | 共通ROLEの起動取引、初送・再告知 | 選択親、取込epoch、公開世代、候補Blue・DAA、元の署名済み本文 | incoming_epoch_start → publish_funded／announce_on_connect → StartDispatch::read → reserve_funded_send | 元の送信台帳に試行を残す。同期前後の候補変更で送信停止 | 原本差異と不適格通知を除外。一時的な読取待ちは保留 | an_epoch_start_is_rechecked_after_the_send_journal_sync と a_changed_publication_during_start_replay_never_authorizes_a_send で世代差・時計差・読取失敗を拒否 | 80・実装確認 |
| 0006/9.6/期限後復旧 | 新版の事前認証窓のみ | 通常・復旧の共有消費キー、排他的DAA範囲 | palw_tb1_epoch_start_payload → restart::ledger::admission → CommonHandover | 受理・消費・元の段階別予約をcheck_startとvalidate_snapshotで照合 | 既開始、権限不足、期間外、履歴不整合を拒否 | restart_certificate_snapshot_and_one_shot_delta_on_either_branch で破損拒否と両枝の再生 | 82・実装確認。④の元契約選択と②の保存・復元を同版で静的照合 |
| 0006/9.6/共有消費の再照合 | 新版の通常・復旧で同一原本 | 正規本文、未消費、4席の原資、残容量、発効窓 | StartDispatch::reopen → 同一台帳の起動判定 → submission_guard → mempool | 消費済み通知を再投入しない。巻戻し先で同じ本文のみ再評価 | 不一致・空白期間は送達不可、合意交代時の挿入を拒否 | reannouncement_needs_the_same_selected_opening_after_recovery_or_rollback と queued_start_cannot_cross_a_consensus_replacement_or_candidate_change で再判定 | 80・実装確認 |
| 0006/常駐役務/先行準備 | 採択済み構造、常駐版 | 有限委任・承諾と独立Job資金 | Worker::poll → turns::sources → LeaseSource::poll と supply | 既存義務を先に予約し別の委任準備を並行 | 接続待ちでも独立Jobに順番あり | waiting_for_successor_peers_cannot_prevent_job_intake で受付を阻害しない | 基点・実装確認 |
| 0006/常駐役務/受付境界 | V3発効予定時、旧委任含む | 実候補のBlue・DAA・公開世代 | leases::intake_clock → context.recheck → reserve_exchange | 消費済み試行を保持し巻戻し先で再判定 | 発効後の旧委任を拒否 | legacy_lease_uses_the_child_at_a_scheduled_resident_fence_and_reopens_on_rollback で親スコア代用なし | 基点・実装確認 |
| 0006/常駐役務/最初の適格回 | 新規Job、既受理分は元契約 | 共同Ready、受付窓、選択済み担当 | jobs::next_draft → supply_once → fundable_job → check_job_send | 署名済み試行の対象変更禁止 | 別担当の新規受付を保留 | signed_unaccepted_resident_trial_waits_through_handover_and_reopens_only_on_exact_rollback で元枝だけ復帰 | 基点・実装確認 |
| 0006/常駐役務/部分復旧 | 常駐版、選択状態再読時 | ラウンド・担当・独立送信予算 | dispatch::reconcile_selection → next_dispatch | outboxを再読、未検証の行を消費しない | 履歴待ちは別行を妨げず破損時停止 | history_wait_does_not_cancel_a_ready_sibling_but_stale_views_and_bad_records_abort で誤送なし | 基点・実装確認 |

## 統合81　前任稼働中の準備と復旧

- [常駐ROLE](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/role.rs)は、前任のROLE公開期間内に[認証済みの選択結果](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/startup.rs)を開く。前任3席の証明、後継4席の拘束、担保・資源、未消費の共有キーを再照合する。対象外の旧版に復旧期限を追加しない。
- [事前予約](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/role/start.rs)は常駐支払の承認範囲で通常の起動と同じ入力・手数料・搬送量を元の支払台帳に記録し、署名前で止める。開始時は実候補で検査し直す。再編による別計画への付替え、放棄された予約の自動解放は行わない。既存の個別指定支払は委任先を変更しない。この処理は将来ブロックの優先収録や合意上の段階予約を確定しない。
- [独立保管](../../kaspad/src/palw_tb1_holder/successor_exchange/epoch_start/replicas.rs)を利用するHolderは、初回設定時にルートへ `tb1-start-stores-v1.json` を置く。必須項目は `version`（1）、`genesis`、`first_generation`（後継世代の下限）、`generations`（1〜256）、`sites`（2要素）。各要素は `directory`（既設・正規化した絶対パス）、`device` と `inode`（対象ホストでの整数）。各保管先は別デバイスに置き、相互にもHolderルートにも入れ子にしない。同一物理装置や同一障害領域でないことは運転時に別途確認する。稼働時に設定原本のハッシュを固定し、固定済み設定の欠落・変更は起動時に拒否する。未設定の既存Holderは選択台帳による従来経路を維持し、独立保管済みに数えない。
- 保管対象は公開済みの認証記録・共有キー・起動本文だけ。1保管先ごとに同時1件、世代あたり最大4原本、各20 KiBまで。これらはローカル保管の上限。別枝の原本は上書きしない。保管先の読書きは個別に進める。ログの `durable public start replica` は保管先ごとの同期、`verified restored TB1 start` は選択台帳と同一の読戻しを示す。保管の設定時は復元対象の起動に元の支払予約も要求する。保管先だけから選択履歴や署名権を補えない。各保管先の喪失・同時喪失、再編、原本差異、原資競合を同一会期で測定する。
- 保管先の追加回帰は `archive_reopens_only_matching_original_and_never_replaces_another_branch`、`archive_refuses_substitution_oversize_and_changed_mount`、`two_paths_on_the_same_device_are_not_independent_stores`、`restart_cannot_drop_or_change_a_pinned_replica_policy`。全8件は定義のみ。

## 範囲と再開条件

- [起動判定](../../consensus/src/consensus/mod.rs)、[復旧期間と消費](../../consensus/core/src/palw_tb1/common_role/handover/restart/ledger.rs)、[一回限りの署名予約](../../misaka/palw/remote/src/tb1_exposure/successor_dealer/inbox/common/release.rs)の境界を保持。[起動取引](../../kaspad/src/palw_tb1_holder/successor_exchange/epoch_start.rs)の再検査は同じ選択枝で `Statement::certified_opening`、`Handover::open`、`admission`、`all_seats_backed`、`Allocation::check` を再利用する。検査は段階予約の取得ではない。[継続支払](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/reservation_limits.rs)の対象なら `check_role_send` で元の予約と署名済み原本も照合する。
- [受理](../../consensus/core/src/palw_state_v2/qf1_terminal_court.rs)では開始と共有キー消費・段階予約を同時記録する。[状態差分](../../consensus/core/src/palw_state_v2.rs)の作成、取消前・再適用後に[復旧履歴](../../consensus/core/src/palw_state_v2/qf1_terminal_court/restart_receipts.rs)の `check_start`、保存状態に `validate_snapshot` がある。旧割当の原予約と現世代の索引を参照する入口まで静的に追跡した。統合82で②の欠損時の拒否と④の発効版を同じ対象版で照合。実DB・Pruned IBDの実証は別判定。
- T12からの移行、隔離専用版2、提案段階の選出・例外復旧、委任V4の認証点Bから発効点Hまでの先行権限は本表の採択済み件数から除外。鍵先行保存はJob開始権にならない。署名条件、経済値、公開設定は変更なし。
- 合意切替の確認は巡回・予約・送信の境界で行う。ディスク書込み、署名、外部通信を通じた排他は行わない。署名予約だけが残った場合は元資料との照合を要求し、新たな署名を許可しない。公開済みの通信は取り消さない。
- ①の未整理分に§1〜4の用途・鍵・規範値、§6.2、§8、§10〜13、GC2とROLE索引、初回準備、計画停止、通信鍵の補完がある。②の保存と④の受付版の台帳を照合後、同じIDで分解・更新する。
- 型検査・ビルド・実行・独立監査は未実施。隔離会期は[全46項目](../devnet/verification-46.md)を維持。交代票の各境界、同一親・同世代の合意入替、復旧窓、6交代と第7世代を、選択履歴・署名済み原本・送達記録の対応で判定する。

## 統合81　選択履歴と役務の再照合

`a5c6436831` で[現任の選択履歴](../../consensus/core/src/palw_tb1/common_role/handover/generation/edge_contract/anchor/holder.rs)を[役務ノード](../../kaspad/src/palw_tb1_holder/successor_exchange/edge_review.rs)から参照する。初回と後継に対応する受理済み原本を確認し、期限切れ復旧の過去の選択辺は別に読む。公開用KEY02・KEY06は設定版だけで許可しない。全席の準備と将来枠の確保は別途照合を続ける。回帰は `selected_edge_separates_reviewed_public_grants_from_isolated_and_legacy_duties` と `staged_public_version_alone_cannot_supply_the_selected_authority`。公開承認は変更していない。

## 統合82　選出前の応募と復元の接続

- §9.2　[現任の判定](../../consensus/core/src/palw_tb1/common_role/handover/generation/edge_contract/anchor/holder.rs)を[常駐交換](../../kaspad/src/palw_tb1_holder/successor_exchange.rs)、[役務搬送](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/role.rs)、[当選席の署名判断](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys.rs)から照合。初回は復旧原本と鍵4席の起点、後継は受理済み引継ぎと予約を使う。現任中は `live`、満了後の後継開始は前任の履歴を `selected` で読む。回帰は `initial_key_activation_never_substitutes_for_an_accepted_handover`、`same_tip_reimport_or_publication_change_invalidates_either_epoch` と `actual_edges_not_blue_deltas_trigger_readers`。
- §9.4.2　[同意](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/enrollment.rs)で実候補Blue・DAA、仮想DAAと承認の排他的終端を照合。選択・仮想両方で担保の金額、スクリプト、受理DAA、coinbase区分が一致することを求める。[支払い](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/role/enrollment.rs)の応募と当選後の登録用入力を、初回の経路診断を省く原本復旧時にも再照合する。運用署名前、所有者への受渡し前、受理原本の保存前に再確認し、ローカルと分離保管の切替を拒否する。旧応募に登録予算を加えない。回帰定義は `enrollment_never_substitutes_a_virtual_deadline_or_another_candidate`、`enrollment_requires_the_same_collateral_coin_on_both_views`。統合82では未選出を含む候補の `standby_key_quote` は隔離用継続委任に限定。公開用の有限委任は統合83で追補。
- §9.5・9.6　[②の復元経路](t13-recovery-closure-rows-02-07.md)と[④の適用条件](t13-contract-closure-role.md)を `43c1d5ccf5` で突合。元の世代決定と規則IDから `restart::ledger::policy` が選ぶ署名済みの窓を、起動・再送の両方が `palw_tb1_epoch_start_payload` で参照。[復元](../../consensus/core/src/palw_kernel_route_v1.rs)と `PalwStateCarriageV2::into_state_v3` が `check_moe3_snapshot → check_winner_stock_snapshot → validate_snapshot` を通り、過去の予約と一回消費の整合を確認する。期限後の消費を検査する行と、全ノードの将来収録枠を確保する行を分ける。後者の当時の未完箇所は統合84で採択済みの搬送予算と実収録を区分。型検査、試験実行、実機・配備は行っていない。

## 統合83　有限委任の選出前診断

基点 `41125a0d82`。§9.4.2の[常駐処理](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/role.rs)で、承認した新規GenesisのV5・V6と就任意思規則を持つ候補も、現任席の有無にかかわらず[当選鍵用の支払見積もり](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/role/standby.rs)を行う。元の隔離V4の継続委任は従来の判定を保つ。

- [委任の読取り](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/enrollment.rs)は、元の初回割当からの相対世代、4者の承認、担保、期限、作業鍵、保管方式、保存済み申請と現在の選択枝の一致を検査する。凍結後は[同じ担当者、担保、4鍵の有効な申請](../../consensus/core/src/palw_tb1/common_role/intent.rs)だけが見積もり対象。撤回済み行、別の鍵、期限後の新規応募、当選後の再応募を許可しない。
- 交代先の通信設定、資料受付、署名前の実候補、公開世代、選択親、取込世代、専用KEY入力と支払予算を照合する。予算と署名済み上限の判定は実払いと共有する。JOIN本体の独立入力と二件の合算は[通常の応募](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/role/enrollment.rs)で確認する。
- 期初、ROLE公開境界、有限委任では同じ段階でも5秒以上の間隔で再照会する。記録するのは診断時点と結果。支払い予約・原本・署名を作らず、見積もりにより選出結果を変更しない。失敗しても現任の処理は継続する。分離保管の所有者の即応性、遠隔到達性、将来の収録、実機容量は個別に実証する。
- 回帰定義は `standby_requires_the_same_bond_all_four_keys_and_an_active_intent`、`standby_input_uses_exact_relative_generation_and_never_wraps`、`finite_standby_uses_the_original_key_envelope`。型検査と実行は別担当。

## 統合84　認証済み起動の事前照合

基点 `22484895e3`。[RFC-0006 §9.5・9.6](../rfc/0006-tb1-randomness-and-release.md)の前任運転中の搬送予算は、上記の常駐支払予約と、選択親で既知の収録負荷の照合を組み合わせる。通常と復旧で同じ後継・消費キー・支払枠を使う。

- [任期開始前](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/startup.rs)に4席の裏付けと原証明を確認し、[Allocation::preview_start](../../consensus/core/src/palw_tb1/stage_capacity/start_carrier.rs)で現任の公開期限、後継の開始可能期間、最初の交換までのBlue余裕を確認する。通常期間と復旧期間の最大負荷を別々に計算し、間の空白は使わない。選択済みの段階予約に後継を一度加え、既存のCourt負担と支払付き起動取引の計算・一時Massと搬送バイトを照合する。不足時は新規の支払予約に進まない。
- [初送・再告知](../../consensus/src/consensus/mod.rs)では、元証明の許可と現候補の段階割当を再取得し、`start_fits` でその候補に起動取引が収まるか再照合する。旧契約の受付条件、合意台帳への書込みと消費時点は維持する。個別のUTXOに依存する保管Massと実際の送信は支払処理・通常受付で別途検査する。
- この検査は、選択親の時点で判明している超過の防止に限る。将来の全ノードに優先収録を義務付けたり、未受理の開始取引から予約行を生成したりしない。親変更、競合、収録到達、期限内の再開は次回の全46項目の会期で実証する。
- 回帰定義は `certified_start_excludes_the_gap_preserves_old_owners_and_requires_blue_lead`、`one_start_keeps_prior_mass_and_whole_wire_bytes_with_no_second_charge` と [既存予約との重なり](../../consensus/core/src/palw_tb1/stage_capacity.rs)の `start_projection_charges_each_generation_once_and_keeps_pending_stock`。型検査、実行、公開可否は別判定。
