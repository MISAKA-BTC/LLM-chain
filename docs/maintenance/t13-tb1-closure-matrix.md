# RFC-0006　独立回・委員会交代・自律復旧の通常経路

①の統合79・80。起点は `codex/t13-integrated` の `8b22eee2546959ab57eea52c2268e6e17d299a8d`。表中の「基点」はこの版、「79」は初版差分、「80」は `460dfa9ac0ac5d8d507f1114b703262286ad877e` からの差分（コミット番号は親台帳で記録）。[完了条件](t13-rfc-closure.md)／[RFC-0006](../rfc/0006-tb1-randomness-and-release.md)／[ADR-0006](../adr/0006-threshold-randomness-and-custody.md)に従う。

対象はT13新規Genesisの常駐Holder。ここで分解した18件は実装確認14件、接続待ち4件。RFC全体の分母は未確定。実装確認は静的な呼出し・回帰定義の照合のみ。対象版が未発効なら公開運転の可否を含まない。

## 通常経路と判定

入口は[HolderService](../../kaspad/src/palw_tb1_holder.rs) の起動ループ → [Exchange::poll と tick](../../kaspad/src/palw_tb1_holder/successor_exchange.rs)。独立回は [fast_cycle](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle.rs)、交代は [handover_votes](../../kaspad/src/palw_tb1_holder/successor_exchange/handover_votes.rs)、有償搬送は [funding](../../kaspad/src/palw_tb1_holder/successor_exchange/funding.rs) → `publish_funded` に戻る。下表の相対モジュール名はこの3経路を指す。選択受理と手元の送達は別に観測する。

| 要件ID・根拠節・版 | 採択状態・対象網・受付境界 | 入力・権限・時計・上限 | 通常入口→消費先 | 保存・undo・再開 | 外部観測と拒否理由 | 回帰名と期待値 | 実装commit・判定・残件 |
|---|---|---|---|---|---|---|---|
| 0006/5.1/通信分離 | 設計採択、共通役務 | 種別別の有限受信・期限 | ingress::Listener → tick → 個別受信 | 未完対話を失効、完全な受信票は検査待ち | 通信時間と照合待ちを分離 | dialogue_deadlines_run_across_all_lanes_without_consuming_signed_pushes で対話だけ失効 | 基点・実装確認 |
| 0006/6.1/独立PANEL | 常駐版、凍結後 | EXECの元JobとPANELの元Claim・原期限 | poll_round → DutyWindow::read → poll_publication | 元凍結と台帳が不一致なら再照合 | WouldBlock、兄弟回は継続 | candidate_reaches_original_between_writes_without_expiring_sibling で対象だけ停止 | 基点・実装確認 |
| 0006/7/公開証書 | 短窓契約限定 | 元ラウンド・署名者・閾値 | publication::short_quorum → queue_publication | 保存済みの組を検査し別署名へ置換禁止 | 別枝・鍵差異は不成立 | retained_short_quorum_rejects_branch_key_or_signature_changes_without_reassembly で組替えなし | 基点・実装確認 |
| 0006/9.2/選択辺 | 新版のみ、旧固定Blue契約は維持 | 受理点・次の選択親子・Blue・DAA | edge_review::selected → exchange_windows → ROLE搬送 | 選択された接頭部だけ復元 | 飛越で辺を加算しない | blue_jumps_never_buy_edges_and_equal_daa_counts_twice で1子1辺 | 基点・接続待ち。④の初回・後継版と境界を同一設定で照合 |
| 0006/9.3/移行中の停止 | 共通、交代票・公開処理 | 選択親、取込epoch、IBD移行、候補世代、排他期限 | tick → ballot_current → handover_votes::current | 同期移行時に対話破棄、原本を保持 | WouldBlock、送信なし | stable_import_does_not_authorize_a_handover_frame_during_transitional_ibd で安定表示中にも遮断 | 79・実装確認 |
| 0006/9.3/再接続 | 共通、再告知・支払前 | 合意実体と選択点・署名済み取引 | Pending::bind → announce_on_connect と publish_funded | 実体交代で通知・対話を破棄、永続台帳から再選択 | 同一番号の別DBへ再送しない | an_identical_tip_import_and_generation_do_not_keep_notices_on_a_replaced_instance で新DBの通知だけ再開 | 79・実装確認 |
| 0006/9.4.1/交代署名予約 | 前任認証契約 | 親権限、原本、署名前の現用条件 | prepare_handover_vote → local_vote → successor_vote_intent | 予約だけ残れば不確定停止。原本読取後と署名前に再確認 | 署名保留、原本差異は拒否 | view_change_during_vote_read_or_intent_never_creates_a_new_signature と uncertain_or_inconsistent_ballot_stays_blocked_without_replacement で再署名なし | 79・実装確認 |
| 0006/9.4.1/交代原本保護 | 同上、署名後 | 元席の署名と固定文面 | local_vote → verify_vote → retain_once → poll | 署名直後の移行でも原本保存、再開時は検証済み原本のみ | 再検査まで票は非公開 | transition_after_signing_preserves_the_only_original_before_relay_and_resumes_without_resigning で重複署名なし | 79・実装確認 |
| 0006/9.4.2/候補交代 | 段階認証契約、全候補 | 世代範囲・当選席・担保・鍵 | duty_keys::selected_intent → funded_duty_key | 元の世代別intentと原本を照合 | 不足・異なる前任を拒否 | six_successor_intents_restore_without_reopening_the_signed_scope で範囲を延長しない | 基点・接続待ち。④の選出条件と通常設定の全対象席を照合 |
| 0006/9.4.3/交代票中継 | 前任有効中 | 前任3/4、3秒で3接続まで、各席1秒間隔 | handover_votes::poll → fanout → collect_quorum | 組立と公開原本は同一、交代で予算を戻さない | 非公開組立は支払対象外 | rolling_budget_expires_one_start_at_a_time_even_after_seat_change で席変更にも上限維持 | 基点・実装確認 |
| 0006/9.5/認証済みの起動 | 新版、通常開始・再提示 | 旧席認証と後継4席、選択親、原期限 | funded_role_with → incoming_epoch_start → palw_tb1_epoch_start_payload | 保存証明と選択済み4席の登録を再照合 | 不足時は開始不可 | all_four_lots_required_and_reader_failure_propagates で欠落を拒否 | 基点・接続待ち。独立した複数保管先からの起動資料復元と事前枠を照合 |
| 0006/9.5/起動原本の搬送 | 共通ROLEの起動取引、初送・再告知 | 選択親、取込epoch、公開世代、候補Blue・DAA、元の署名済み本文 | incoming_epoch_start → publish_funded／announce_on_connect → StartDispatch::read → reserve_funded_send | 元の送信台帳に試行を残す。同期前後の候補変更で送信停止 | 原本差異と不適格通知を除外。一時的な読取待ちは保留 | an_epoch_start_is_rechecked_after_the_send_journal_sync と a_changed_publication_during_start_replay_never_authorizes_a_send で世代差・時計差・読取失敗を拒否 | 80・実装確認 |
| 0006/9.6/期限後復旧 | 新版の事前認証窓のみ | 通常・復旧の共有消費キー、排他的DAA範囲 | palw_tb1_epoch_start_payload → restart::ledger::admission → CommonHandover | 受理・消費・元の段階別予約をcheck_startとvalidate_snapshotで照合 | 既開始、権限不足、期間外、履歴不整合を拒否 | restart_certificate_snapshot_and_one_shot_delta_on_either_branch で破損拒否と両枝の再生 | 80基点・接続待ち。②の実DB復元入口と④の発効版を照合 |
| 0006/9.6/共有消費の再照合 | 新版の通常・復旧で同一原本 | 正規本文、未消費、4席の原資、残容量、発効窓 | StartDispatch::reopen → 同一台帳の起動判定 → submission_guard → mempool | 消費済み通知を再投入しない。巻戻し先で同じ本文のみ再評価 | 不一致・空白期間は送達不可、合意交代時の挿入を拒否 | reannouncement_needs_the_same_selected_opening_after_recovery_or_rollback と queued_start_cannot_cross_a_consensus_replacement_or_candidate_change で再判定 | 80・実装確認 |
| 0006/常駐役務/先行準備 | 採択済み構造、常駐版 | 有限委任・承諾と独立Job資金 | Worker::poll → turns::sources → LeaseSource::poll と supply | 既存義務を先に予約し別の委任準備を並行 | 接続待ちでも独立Jobに順番あり | waiting_for_successor_peers_cannot_prevent_job_intake で受付を阻害しない | 基点・実装確認 |
| 0006/常駐役務/受付境界 | V3発効予定時、旧委任含む | 実候補のBlue・DAA・公開世代 | leases::intake_clock → context.recheck → reserve_exchange | 消費済み試行を保持し巻戻し先で再判定 | 発効後の旧委任を拒否 | legacy_lease_uses_the_child_at_a_scheduled_resident_fence_and_reopens_on_rollback で親スコア代用なし | 基点・実装確認 |
| 0006/常駐役務/最初の適格回 | 新規Job、既受理分は元契約 | 共同Ready、受付窓、選択済み担当 | jobs::next_draft → supply_once → fundable_job → check_job_send | 署名済み試行の対象変更禁止 | 別担当の新規受付を保留 | signed_unaccepted_resident_trial_waits_through_handover_and_reopens_only_on_exact_rollback で元枝だけ復帰 | 基点・実装確認 |
| 0006/常駐役務/部分復旧 | 常駐版、選択状態再読時 | ラウンド・担当・独立送信予算 | dispatch::reconcile_selection → next_dispatch | outboxを再読、未検証の行を消費しない | 履歴待ちは別行を妨げず破損時停止 | history_wait_does_not_cancel_a_ready_sibling_but_stale_views_and_bad_records_abort で誤送なし | 基点・実装確認 |

## 範囲と再開条件

- [起動判定](../../consensus/src/consensus/mod.rs)、[復旧期間と消費](../../consensus/core/src/palw_tb1/common_role/handover/restart/ledger.rs)、[一回限りの署名予約](../../misaka/palw/remote/src/tb1_exposure/successor_dealer/inbox/common/release.rs)の境界を保持。[起動取引](../../kaspad/src/palw_tb1_holder/successor_exchange/epoch_start.rs)の再検査は同じ選択枝で `Statement::certified_opening`、`Handover::open`、`admission`、`all_seats_backed`、`Allocation::check` を再利用する。検査は段階予約の取得ではない。[継続支払](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/reservation_limits.rs)の対象なら `check_role_send` で元の予約と署名済み原本も照合する。
- [受理](../../consensus/core/src/palw_state_v2/qf1_terminal_court.rs)では開始と共有キー消費・段階予約を同時記録する。[状態差分](../../consensus/core/src/palw_state_v2.rs)の作成、取消前・再適用後に[復旧履歴](../../consensus/core/src/palw_state_v2/qf1_terminal_court/restart_receipts.rs)の `check_start`、保存状態に `validate_snapshot` がある。旧割当の原予約と現世代の索引を参照する入口まで静的に追跡した。②のDB読込・Pruned IBDで欠損を未開始にしない経路と④の発効設定を同じ対象版で照合するまで接続待ち。
- T12からの移行、隔離専用版2、提案段階の選出・例外復旧、委任V4の認証点Bから発効点Hまでの先行権限は本表の採択済み件数から除外。鍵先行保存はJob開始権にならない。署名条件、経済値、公開設定は変更なし。
- 合意切替の確認は巡回・予約・送信の境界で行う。ディスク書込み、署名、外部通信を通じた排他は行わない。署名予約だけが残った場合は元資料との照合を要求し、新たな署名を許可しない。公開済みの通信は取り消さない。
- ①の未整理分に§1〜4の用途・鍵・規範値、§6.2、§8、§10〜13、GC2とROLE索引、初回準備、計画停止、通信鍵の補完がある。②の保存と④の受付版の台帳を照合後、同じIDで分解・更新する。
- 型検査・ビルド・実行・独立監査は未実施。隔離会期は[全46項目](../devnet/verification-46.md)を維持。交代票の各境界、同一親・同世代の合意入替、復旧窓、6交代と第7世代を、選択履歴・署名済み原本・送達記録の対応で判定する。
