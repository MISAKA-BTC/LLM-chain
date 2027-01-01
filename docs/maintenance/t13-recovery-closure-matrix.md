# T13　資産・Court・資料・保存の要件台帳と全20 RFCの復元

[統合85の仕様決定](t13-spec-decisions-85.md)により25件を実装残へ移した。下記の基点と既存の実装確認は引継ぎ時点の記録。

[①への引継ぎ](t13-recovery-closure-handoff.md) ／ [要件別の未解消事項と対象外](t13-recovery-closure-open.md) ／ [原則](../PRINCIPLES.md) ／ [採択RFC](../rfc/README.md) ／ [対応ADR](../adr/README.md)

対象は新規Genesisからの同一T13。基点 `8b22eee2546959ab57eea52c2268e6e17d299a8d`、専用枝 `codex/t13-recovery-closure`。①の指示書は `5332e14bb7` と統合81の `37f6e9dfac`、採択版 `27100e304e`、判定 `984af4148e` で照合した。T12資産・履歴・DB・同期の引継ぎは範囲外。既存網の経路と同一網で受理済みの旧契約は保持する。

## 2026-12-29　通常経路と再開の変更点

実装 `bcc3238c5c`、統合先 `916ab62167` を静的に照合した。①・③の2ファイルは[引継ぎ](t13-recovery-closure-handoff.md)に元版と競合解消の条件を記載した。担当5本の要件780行はIDごとに重複なし。未解消78件と対象外94件を[残件表](t13-recovery-closure-open.md)に対応付けた。下表は横断20行の追補で件数には加えない。

| RFC | 受理・保存 | 再編・再起動・同一T13のIBDで次に確認する操作 |
|---|---|---|
| [0001](t13-recovery-closure-0001.md) | `bcc3238c5c` は選択親と各搬送元を合算。`dd7f485a83` で他ホストの停止通知と復帰候補の選択履歴を再検査。`6414beb597` は隔離専用起動で受理列と署名込みの本文を照合し、原本と効果を別DBに保存 | 認証済み選択結果・独立資格・決議を外部から供給し、取消・失効と後継支出を比較 |
| [0009](t13-recovery-closure-0009.md) | `10ac78106a`・`c2c9ff3942`・`5466e12263` は不成功、供給と費目別の差分を順に照合。`b6acb3d528`・`37dfda1b7c` で分割受付の残工程と供給負荷を再生。親と候補の9軸を照合 | 同じ選択更新中の再利用を拒否。初回公開・全額拘束・解放原本の供給が残る |
| [0010](t13-recovery-closure-0010-terminal.md) | `d6d2122c74`・`c3a87a0b0e` でCaseの各中間入力と継続出力を再構成。`9e691a16b6` で取消・失効又はCaseの不成功と元の返金を照合。`770abe2b6c` は元出力・順序・残る資本と契約行の更新を検査。`334c3ce65e`・`1aeac7d9f1` でAとJの受付実量と保管実量を別計算し、加入時の費用・予約資本を再照合 | 全口にまたがる重複、未提供・未決の相違、元単価を確認。終了記録の生成と一回支出が残る |
| [0010・0018](t13-recovery-closure-0018.md) | `7e995eab3b`・`83712ccc06`・`2b78bfdfef`・`a433ae4ca4` でGC再開と原資料のディスク別集計を照合。`14655d2081`・`ec0625a63f` で送信前保持と元台帳を公開・読戻しに接続。`6ab7b9246f`・`062ed1b709` で常駐・独立拠点のJob別の使用量を再読 | 再送前の時計と往復総量、失敗と未観測を区別。全ホストの実測を要する |
| [0009・0012](t13-recovery-closure-0009.md) | `acef930879` で登録・Original・応答同意を再照合。`efcd7e1420` はGC2CRT03の供給者同意と2入力・実釣銭・本人実費を照合 | 原契約と応答履歴を再読し第三者の実費を分離。初回公開・申立全額・返還は別途原本が必要 |
| [0010](t13-recovery-closure-0010.md) | `110ef9c715`・`22557f1b8d` はJの原資と退任席、`70bb502247`・`dbbe04285a` はCaseの予約・支払先出力を再生 | 受理順・実入力と残高を照合。未払と未提供の重複控除を防ぐ。新規Jの署名原本と全口の終了確定は残る |
| [0001](t13-recovery-closure-0001.md) | `4e19a9bf17` は署名DとF003内数を申請・保存・再読で照合。`bbee995e32` は選択EVM列を再検査 | 外側の確定前に全体失敗を適用し、gas・nonceと書込みを照合。承認表は空、旧形式との共存と全経路集計を要する |
| [0001・0009](t13-recovery-closure-0001.md) | `fad0452e81`・`dfa73c54a9` で同一保全先の署名前確認と停止中の復帰資料を照合 | 全原因・独立固定・所有者・元の保全印を再確認。別ホスト、全履歴照合、解除の適用は未接続 |
| [0009・0012](t13-recovery-closure-0009.md) | `1ecb6895b6` は署名した分割条件との一致を要求 | 旧分割と混在させず、放棄と返還差分を原資別に再計算。実際の拘束・支払・返還の原本を要する |
| [0010・0018](t13-recovery-closure-0010.md) | `8e99e4ff9a`・`0bc3f71b58`・`659a836e2e` で共通計画に常駐枠を対応付ける | 再開時に同じ転送を再計上しない。役務、選択child、元Claimと4 rootを照合。支払確認と現場の独立性は別途検査 |
| [0001](t13-recovery-closure-0001.md) | `2032fb09e2`・`ee7aba2d3d`・`d25e607eef` で無活動時、起動・署名前に独立配布と保全印を照合 | 同一物理所有者で観測を継続し、保留中は次の署名を許さない。外部プロセスと破綻後の復帰は別確認 |
| [0009](t13-recovery-closure-0009.md)・[0012](t13-recovery-closure-0012.md) | `db8c28ea8b`・`16bd49dba1`・`fc42d9c6a8`・`86a1a3e983` で初回要求、実供給、役割別回収・出力、立証不能位置を保全 | lock境界の応答を先に反映。未回答座標だけを区別し、別の責任や未回収分を保持。実支払と解放の一括確定は残る |
| [0010](t13-recovery-closure-0010-terminal.md) | `d7f1b40e54`・`d2373946fd`・`5657820b1b` で口を横断する支払順、Use、退任・加入を確認。`e2856f4a99`・`7efb0e1213` でCase支払の採用明細、差分と前回出力位置を照合 | `0afc7ec0d4`・`8ce58c1cb4`・`a1909fbfb8`・`d031a709ab`・`b0d78f9a85` で当初の応答、支払元と受取人、原受理順を再照合。復元後の同額の別明細への付替えを拒否 |
| [0012](t13-recovery-closure-0012.md) | `d9265b8462`・`d195564951` でAの予算を再読し、最小DAAの予約を選択順で照合 | Aの直後に受理した常駐JobのPは役務・資料・占有を照合。後続窓と保持期限後の初回性は追加原本が必要 |
| [0018](t13-recovery-closure-0018.md) | `1a01215fa2`・`060c011c8a`・`ad21c6e04b` で実送信と読取中の保持を連動。`28c12fe6d8`・`9d7035689a` で取得元と予約範囲をモデル別に照合 | 消費済みの転送枠を継続し、最後の読取終了後に限り解放。全拠点と市場の物理ピークは実測待ち |

①の初代Job再照合 `09a8ed59f1` は同会期の支払元・選択取引・分割を読む。StudioとGatewayの全入口での共用見積や、全経路の最初のPの観測をこの結果だけで合格にしない。T12からの移行・目録・実値待ちは含まない。

## 統合87時点の判定（[第282回再集計](#coverage282)を参照）

| 現行台帳 | 採択 | 実装確認 | 実装残 | 接続待ち | 仕様決定待ち | 対象外 |
|:---|---:|---:|---:|---:|---:|---:|
| [RFC 0001](t13-recovery-closure-0001.md) | 174 | 132 | 3 | 39 | 0 | 40 |
| [RFC 0009](t13-recovery-closure-0009.md) | 128 | 113 | 14 | 1 | 0 | 3 |
| [RFC 0010](t13-recovery-closure-0010.md) | 201 | 186 | 8 | 7 | 0 | 43 |
| [RFC 0012](t13-recovery-closure-0012.md) | 103 | 100 | 1 | 2 | 0 | 3 |
| [RFC 0018](t13-recovery-closure-0018.md) | 80 | 77 | 1 | 2 | 0 | 5 |
| **統合87集計** | 686 | 608 | 27 | 51 | 0 | 94 |

①の統合87と照合後、[隔離復旧](t13-recovery-isolated-host.md)、[選択された事件と未決資金](t13-recovery-closure-0009.md)、[閉鎖・精算](t13-recovery-closure-0010-terminal.md)、[拠点別の配送](t13-recovery-closure-0010.md)の差分を追加した。供給元・実支出・全通常入口の接続が残るため判定数は据え置いた。

以下は①の統合86で記録した集計。0001の10件を接続待ちから実装確認に変更した結果を上表に反映した。旧集計は合算しない。

## 主担当の採択要件

表の各RFCから規範節・版別の全行を参照できる。採択欄は右の4判定の合計。対象外と横断確認を加算しない。確認は記載の実装と回帰定義の静的照合で、型検査、試験実行、実測、独立監査、公開承認を含まない。別枝の先端だけで確認した箇所は、①の統合候補で同じ入力を再確認する。

| 要件台帳 | 採択 | 実装確認 | 実装残 | 接続待ち | 仕様決定待ち | 対象外 |
|---|---:|---:|---:|---:|---:|---:|
| [0001](t13-recovery-closure-0001.md) | 174 | 122 | 3 | 49 | 0 | 40 |
| [0009](t13-recovery-closure-0009.md) | 128 | 113 | 14 | 1 | 0 | 3 |
| [0010](t13-recovery-closure-0010.md) | 201 | 186 | 8 | 7 | 0 | 43 |
| [0012](t13-recovery-closure-0012.md) | 103 | 100 | 1 | 2 | 0 | 3 |
| [0018](t13-recovery-closure-0018.md) | 80 | 77 | 1 | 2 | 0 | 5 |
| **計** | 686 | 598 | 27 | 61 | 0 | 94 |

## 保存から再開までの共通照合

[同一網の復元順序](t13-recovery-history-handoff.md)と[独立した復元世代](t13-gc2-pruned-recovery.md)に従う。以下を横断表の各行に適用する。

1. 受理した原本、受理ブロック、元の枝と順序、版、DAA・Blue・合意時計、状態rootと対応する差分を保存する。上限超過・欠落は受理済み空集合として記録しない。
2. 再起動とArchivalは `validate_maturity_cold_start_v1`、`palw_historical_load_detached_v1`、`replay_archived_state_v1` で保存済みの最後の点を検査。共通祖先より後の旧枝を逆順に戻し、新枝を祖先の次から順に適用する。同じ高さ・同一tipへの戻りでも旧publicationと取込epochを再利用しない。
3. Prunedは `import_pruning_point_palw_snapshot` → `validate_maturity_import_utxos_v1` → `Ctl::try_make_active` で元契約、点、root、UTXO、履歴、完了印を照合。途中のstagingは現用へ昇格させず、再取得又は同じ世代の確定済み位置から再開。取込完了点を再適用しない。
4. 現用世代の切替後に残高、権限、未決債務、期限、受賞・支払、次の役務と同じ取引の再受付可否を比較する。署名済み原本・曝露記録・対立防止journalは枝の巻戻しから独立して保護する。欠損、破損、容量不足、旧版しか読めない場合の再開は同一原本の再取得、保全世代への復帰、必要容量の再確保の順で原因別に行う。

## 全20行の復元

[0002〜0007補足](t13-recovery-closure-rows-02-07.md) ／ [0013〜0017補足](t13-recovery-closure-rows-13-17.md)。各行は同じ主担当要件の復元側を指す。

| 要件ID・根拠節・版 | 採択状態・対象網・受付境界 | 入力・権限・時計・上限 | 通常入口→消費先 | 保存・undo・再開 | 外部観測と拒否理由 | 回帰名と期待値 | 実装commit・判定・残件 |
|---|---|---|---|---|---|---|---|
| 0001/9.4・10.5・11/権限と債務の復元 | 新Genesisの承認カード又は有償隔離。旧契約は専用reader | 選択親・発効DAA・owner・鍵世代・nonce・元受取人 | services::with_fresh_falcon → fresh_falcon_profile → wallet::reader_launch、checked_pq_admission → decode_selected_candidate | check_falcon_suffix_v1 → selected_holdings_v1。失効前後の注文・vesting・返金を原枝で戻し、隔離はreplay_isolated_owner。隔離ホストの通常拒否を確認し、再開位置と実入力の検査後に専用writerで一括更新 | 世代一致でも別鍵・停止・別枝は不許可。履歴不足は保留 | `first_launch_restore_follows_installed_rules_and_preserves_t12_boundary` 未承認拒否、`falcon_cutover_preserves_sender_and_nonce_and_replays_once` 同ブロックの順序 | ②3655edf40f・2b047442e7・172c2ecbdf・0e0bdee4ef・②4b31ddd968・9190f7b388・4d4d957360・d763855246、④1a7d318a32 接続待ち。隔離の過去原本と外部保管者 |
| 0002/共通実行/復元 | 採択・元のTIR/decoder、旧Claimは元の実行版 | 登録class・不変artifact・inventory・plan・EOS・位置と資料byte枠。機器名で契約を変更しない | [poll_selected_original](../../misaka/palw/remote/src/tb1_exposure/minimal_producer.rs) → preparation::check_selected → [execution::run](../../misaka/palw/remote/src/tb1_exposure/minimal_producer/execution.rs) → DecoderSpec・DecoderWork、原本保存 | 計算前に選択Job・tip・取込世代を再判定。Prepared::reopenで重みと仕様を再検査。位置別trace・tileと入力を容量内で保持、再作成時は既存bytesを比較。署名済み原本は巻戻さない | 別枝・取込入替えでキャッシュ再使用不可。正規四Root、資料不一致、容量待ちを区別 | `fork_import_or_changed_authority_must_reopen`、`missing_source_only_defers_the_job_that_requested_it`。古い準備結果を捨て独立Jobを継続 | `①57846b33b7` 実装確認。原本・署名は保存し、選択枝と仕様が同じ場合だけPreparedを再使用。KVの途中再開を要件の代替にしない。cold/warmの出力と時間は検証待ち |
| 0003/§6/Jobと原資 | 採択・登録時のtokenizer・JobOfferの版、独立回はv2 | 確定prompt・decode・source anchor・委任・担当鍵・元署名・feeと報酬枠。受理DAAと選択時計 | resolve_initial_tb1_recovery → [fast_jobs::verify_admission](../../consensus/core/src/palw_state_v2/fast_jobs.rs) → bind → execution::verify。登録はpalw_acceptのpalw_v2_apply_one_tokenizer_registration_owned_v1、実行時はverify_registered_frame | AcceptedJobOfferV1に受付・reward_reservation・fee・状態を保存。check_cycle_intake_historyで当時の受付版、check_selected_rounds_v1で原本・順序・時刻を再照合。入力予約は[支払側](../../wallet/input-reservations/src/jobs/store.rs)で再読 | fast_cycle_offerと元資金・EXEC slotを参照。変更された署名・別nonceへの作替え、無関係な証明による継続を拒否 | `restored_original_parent_reads_the_exact_exec_slot_without_a_live_tip`、`restored_resident_exec_terminal_releases_once_and_reorg_recovers_the_original_hold`。元枠のみ解放・撤回 | `①57846b33b7` 実装確認。受理済みJobの原登録・元入力・釣銭の権限を再読。未成熟の次Partを資金済みとみなさない |
| 0004/§§4–5・失効/一回消費 | 採択・元登録のFOW1、既存責任・元予約の終端 | EXEC close・slot・四Root・target・WorkKey・claim・期限・予約。失効を同時受賞より先に処理 | [execution::bind](../../consensus/core/src/palw_state_v2/fast_jobs/execution.rs) → qf1_terminal_court → [moe3_award::apply](../../consensus/core/src/palw_state_v2/moe3_award.rs) | 受付の所有・credit・当選・受賞を分離。原使用権、消費slot・attempt・work、期限索引と予約を順逆再生し、check_winner_stock_snapshotで復元。旧prefixの署名と責任に新契約を適用しない | moe3_award_owns_consumption・moe3_terminal_awardで正規受賞に対応する一回だけを認定。期限切れ、再送や異なる原資での再消費は不可 | `terminal_award_reauthenticates_contract_specific_consumption`、`new_due_namespace_covers_creation_shortening_positive_consumption_and_snapshot_refusal`。消費先と期限行不一致を拒否 | `①57846b33b7` 実装確認。旧attemptとGC2の消費原本を区別し、選択された受賞だけを資金読取側に渡す。再投資の成立は検証待ち |
| 0005/QF1-10/資格復元 | 採択・元QF1評価と有償契約を分離。REVIEW_HOLDは変更しない | 元のOriginal・Readout・Trace・担当席・反証期限・資料要求。元契約で有償適格を判定 | qf1_terminal_court → [restore::check_delta](../../consensus/core/src/palw_state_v2/qf1_terminal_court/restore.rs) → check_moe3_snapshot → check_winner_stock_snapshot → restore::validate_snapshot | 元担当、原期限、未解決の事件、受賞在庫を両端とsnapshotで照合。復元後も裁定・提出を元の順序で処理 | qf1_original_verification、qf1_panel_approval_checked、qf1_court_outcome。評価承認単独、資料欠落、停止だけで報酬確定しない | `qf1_restart_requires_the_selected_original_deadline_and_replay_seat`、`evaluation_approval_is_not_a_paid_final_and_damage_does_not_reopen_signing`。席・期限改変を拒否、評価から有償へ移らない | `8b22eee254` 実装確認。④の評価契約と①の有償開始が独立なこと、③表示は統合時の確認対象 |
| 0006/独立回・V4/委任と曝露 | 採択・元V1/V2、常駐と証明済み後継。Bで準備、発効Hで新規Job | 委任・世代・席・鍵・元担保と責任・Blue/DAA・合意時計・VSS・Ready・凍結・公開・証明・先行予約 | resolve_initial_tb1_recovery → [check_cycle_intake_history](../../consensus/core/src/palw_state_v2/fast_cycle/intake_restore.rs) → certified::check_retained → [check_selected_rounds_v1](../../consensus/src/pipeline/virtual_processor/processor/round_restore.rs) | 閉鎖済み委任も元受付版を照合。独立準備はJobなしを許可し、受理済Job・各回の原位置を選択履歴、残存body、単調時計で再検証。枝の撤回でも公開履歴を戻さない | fast_cycle_leases・fast_vss_activeと原packet。署名材料欠落は保留、異なる役務世代と同一Blueの別枝は拒否。再抽選なし | `round_restore_rejects_sibling_and_skipped_blue_but_allows_several_same_block_cuts`、`restore_checks_the_receipt_cut_and_preserves_older_liabilities`、`original_tb1_release_survives_restart_and_lost_signature_stops_local_signing` | `①57846b33b7` 実装確認。元任期・開始位置・各回の公開原本を再確認。失った署名の代用や再使用を拒否。複数保管先の実動は検証待ち |
| 0007/§§1–9/MAD2と初期認可 | 採択・Mainnet初回は追加・停止のみ。§10〜15更新は将来候補、§16交代を新規権限に含めない | Genesis原本、事前roster・用途別YES・定足数・期限・artifact・kernel・停止・一意市場 | [common_admission::record_decision](../../consensus/core/src/palw_state_v2/common_admission.rs) → apply_registration・finish_listings、apply_safety。起動時はcheck_gc2_configured_state → check_mad2_first | 決定、認可、停止、元市場と初回枠を台帳から再構成。mad2_first::replayで発効前後の差分、check_genesis_market_historyで初期市場を照合。相反署名防止は巻戻さない | effective_admission_receipt_at_cut と model_mining_authorized_at_cut。YES前採掘・停止上書き・市場重複を認めず、役務と資金不足を別判定 | `autonomous_genesis_market_without_committee_survives_reorg_and_snapshot`、`first_enrollment_exact_boundary_cold_replay_undo_and_wrong_history`、`first_exec_restores_the_first_market_rank_across_conflict_reapproval_and_stop` | `8b22eee254` 実装確認。④の採択版、①の初回Job、③の登録操作は統合時の照合対象 |
| 0008/G14/再実行と選出原本 | 元Claimの標準・GC2・P2・最小、旧契約別 | 親、採掘者以外の選出席、交代期限、入力・出力・読出し | draw_pinned_panel → qf1_panel_approval_checked → qf1_original_verification_at | 認証署名・元席・期限を再取得。枝撤回で承認とFinalを戻す | 資料不足を不正票や完全一致にしない。受理位置を表示 | `qf1_restart_requires_the_selected_original_deadline_and_replay_seat` 期限不変、`g14_anchor_replay_requires_the_atomic_selected_final_in_both_directions` 両向き一致 | 8b22eee254・④ebb6583633 実装確認。役務実測別 |
| 0009/GC2/裁定の復元 | 原事件と後発事由を分離。原期限を過ぎた新件を追加しない | Original、事件、正規決定、立証者と回収対象 | fold_terminal_court → gc2_fault_receipt::prepare → worker_forfeiture | 全認証OriginalとP2の回収履歴を再確認。原決定より早い失権や異なる決定は拒否 | 不可読時は当該事件を保留し既存拘束継続 | `worker_forfeiture_rebinds_the_first_court_case_and_never_predates_its_decision`・`gc2_fault_journal_and_restore_keep_the_complete_first_cause` 最初の事由維持・`maximum_split_prefix_reopens_only_on_its_paid_branch`・`split_compaction_undo_reopens_exact_stream_and_both_fee_sources` | ②e9931582cb・2d8a591374・193cf549af・6b9a2bbd4a・88f1c741e6・②e0cf853c0d・ced68ddb32、④0792ada3bd 実装確認。§15の新規契約と安全停止は個票参照 |
| 0010/9.7・12/供給原本と資金 | 元の役務同意、既存op12。独立の新支出権なし | 供給座標、opening、支払receipt、元A/P、R・R2と残責任 | prepare_worker_payment_v2 → check_poster_relay_v2 → commit_authorized_assignment_spend_v2、check_probe → record_probe | UTXOと原資別onceを同一差分で戻す。未使用・消尽後もcharge・原本を保護 | 未獲得分と余剰の返金後も未清算を区別し、原本不足で全額解放しない | `assignment_return_walk_separates_original_legs_and_rejects_overlap_or_missing_ordinals`・`only_original_close_can_return_unused_success_leg_at_cutoff`・`fixed_metadata_requires_the_original_split_and_first_selected_check_point`・`assignment_utxo_debit_requires_matching_rooted_settlement`・`restore_last_debit_requires_the_previous_coin_and_one_combined_refund_output` | ②e90d8cad52・7d8b1880d1・df6887b5d9・f8c8ed4fe8・1906bee39d・4e4a30d975・be7b04bf79・f6e081b36b・②0d72997dc6・956bbba85f・f3796da3a5・3d4499ed5b 実装残。9.7.2終端と同じ義務 |
| 0011/認証・成熟/適用済みcredit | 標準G14と旧契約、GC2/P2と最小を受付時に区別 | 承認、供給開始、6時間、後発事件、実回収 | qf1_court_outcome_at → gc2_maturity_pending → gc2_settlement | 選択位置と確定済み位置を分け、原本と後続正Workを再計算。未決と失権は支払を止める | latest・safe・settledを個別に読み、未知の枝をsafeにしない | `gc2_sync_never_reports_a_faulted_or_unopened_prefix_as_safe`・`gc2_maturity_reopens_original_funding_and_two_independent_selected_confirmations` | ②e0cf853c0d・④0792ada3bd 実装確認。未発効の値は別 |
| 0012/5・GC2/回収と返金 | 個別Courtは元の49対51又は40対60。BMR1と分離 | 事件、分割lot、受取人、原資、実回収額、端数 | claim_split → individual_share → slash_bond → write_consumed_offence → check_restored_reporter_payments_v1 | 既払いと未決を境界で分割、再編で元の残額と支払キューを再生 | 反復提出で再没収不可、検証bondを保護 | `selected_failure_restores_all_sources_or_none_and_undo_requires_the_same_branch`・`court_recovery_binds_individual_lots_and_rounds_across_sources`・`restored_tranches_must_cover_only_post_fence_progress_and_exact_queue`・`selected_registration_distinguishes_order_and_exact_tip_even_when_daa_is_unchanged` | ②3bc83e2204・5830791756・a801e14285・②f464f4beea・e0cf853c0d 実装確認。原資の共通見積と§12.1の新規契約は個票参照 |
| 0013/§10/復元 | 3網・最小GC2の受付時版。MWA1は提案のみ | 元CCU・Job固有の原資と自然target世代・合意時計・lease | palw_state_v2.rs→natural_target::advance→fast_jobs/execution.rs::verify_retained_fast_job_economics | live window・同block snapshot・winner差分をcheck_delta、再開はcanonical_ccu・fast_jobs・natural_targetのvalidate_state | natural_target_statusで容量保留と欠損を区別。新世代で旧Jobを再値付けしない | `target_frames_are_charged_to_real_lease_and_replay_undo_preserve_state` 往復一致、`native_clock_delta_must_cover_live_window_and_its_same_block_snapshot` 同位置不一致拒否 | 8b22eee254 実装確認。④の適用境界、C01/C04実測別 |
| 0014/EXEC/復元 | 3網・元EXEC版と発効済mask | 親集合・DAA・import世代・slot・保護枠・署名期限 | kaspad/src/palw_round_producer.rs→realtime::matches_plan、palw_heartbeat_miner.rs→ordinary::current、history::retain → check_acceptance_ring → check_debits | exec_carrier/restore.rs::check_snapshotで受理ringとschedule checkpoint照合、exec_carrier::tx_budget::validate_state、枝変更時は許可再確認。同一anchorの計画と通常受付で位置・取引を共有せず、元holdを消す同じ差分で枠を消費 | 同じ親に戻っても旧テンプレートを廃棄。起床と自然受理を分離 | `cold_qualification_binds_the_original_seal_after_ring_rotation` 元seal維持、`stale_unsigned_template_is_discarded_even_when_the_selected_parent_returns` 古い世代拒否、`retained_plan_and_packets_cannot_share_a_position_or_an_accepted_transaction`・`imported_exec_precedes_control_and_preserves_the_actual_lane` | ②4d7a2180a1・①0d85abaf0e 8b22eee254 実装確認。①の毎秒受理、同時負荷は実測別 |
| 0015/受賞と決済/復元 | 3網・受賞元の旧債務と新GC2契約別 | 元Claim・winner permit・確定位置・残額・凍結受取先 | palw_state_v2.rs→moe3_award::apply→advance_deferred_maturity_with_gc2→maturity.rs | LockedAward・IssuedFunding・maturity receipt・外部支払をcheck_maturity_snapshot、validate_winner_permits、external_payout::check_selected_snapshotで照合。支出とMuHashを同枝に戻す。元Finalに対する残債とqueue、実認証と進行中見込を分離 | 未成熟・確認不足・支払済を区別。元UTXOを再発行しない | `restored_deferred_credit_requires_the_exact_maturity_and_original_owners` 別権利者拒否、`mature_service_releases_once_while_legacy_expiry_keeps_market_and_fee` 旧費用保全、`selected_reward_reopens_only_for_the_original_final_across_undo_and_import`・①`projected_jobs_never_enter_selected_quantity_and_reorg_reopens_both_gaps` | ②84ccdeb991・①0d85abaf0e 8b22eee254 実装確認。①の再投資・次Jobの無人連続は実測別 |
| 0016/§11とMDC-24/復元 | 3網・元市場/発行表別、公開値を有効化しない | POSITION atoms・owner nonce・FIFO・未払返金・15分×40・元MDC時計 | palw_state_v2.rs→mdc::history::begin→batch::advance→venue::fold_orders→retry_market | check_refund_snapshot→batch::check_snapshot、check_position_supply、mdc::history::validate_stateで残高・注文・債務・元cutを一致させ、再編で予約も戻す。40回目から部分約定、絶対期限と経過期限の等号と同時失効を原本差分から往復。返金・残高・root一致 | listing_status・pending_payout・moe3_wallet_atoms。履歴欠落時の空板化と先行返金を拒否 | `native_last_round_partial_fifo_restart_and_boundary_reorg` 優先順維持、`mdc24_ibd_carriage_preserves_credit_and_rejects_unapproved_opening` 不正cut拒否 | ②dc0a7a2163・①0d85abaf0e 8b22eee254 実装確認。①の実市場と負荷D01〜D06別 |
| 0017/BMR1/復元 | 3網・停止と復帰、恒久廃止、個別Courtの原契約を分離 | 承認世代・署名済quorum・期限・実LPと対象lot・未確定receipt。検証bond保護 | palw_state_v2.rs→common_admission::apply_safety、ordered_prefix.rs→apply_review/apply_retirement | retired-model・retired-rootと市場削除を同時undo。check_winner_stock_snapshot→retired_index::validate_snapshot、bmr1::qf1::validate_recoveries | bmr1_retirement・retired_artifact・model_mining_authorized_at_cut。片側欠落、額overflow、期限外、廃止後のlive pool拒否 | `retirement_snapshot_requires_both_indexes_exact_deadline_and_no_live_pool` 正逆両側、`temporary_mining_pause_requires_the_same_live_approval_and_a_reversible_hold` 可逆停止を分離 | 3f73ae7df2 実装確認。④の発効判断と①の同一枝実測別 |
| 0018/共有/保存切替 | 受付時契約とPruned・Archival、旧形式の読取り | import epoch、確定枝、DB sequence、全Claim、読者、予約 | import_pruning_point_palw_snapshot → validate_maturity_import_utxos_v1 → try_make_active、with_material_gc_cut → retire | 未完stagingは昇格不可。削除直前に全保持者再照合。未完意図から許可を復活させない | 同じtipでも世代違い拒否。解放は最後の参照と実空き増分で制限 | `staging_publication_requires_explicit_durable_completion_of_the_same_import`・`equal_height_and_tip_cannot_reuse_import_or_branch_approvals`・`t13_market_one_binds_every_axis_and_protects_the_full_checkpoint_suffix`・`selected_review_debits_only_its_own_turn_and_rechecks_four_roots` | ②24db5a1fdf・8dcedc8763・85e5adf133・5d8a8a9474・f6e081b36b・②5a44b957cf・0bbe7eb7af・d069bfa37c 実装確認。ホスト横断は0010のD参照 |
| 0019/照会/再開時の外部表示 | selectedの同一公開世代、取込中は再読 | 現用instance、tip・DAA、owner・nonce・残高 | pq_evm_pool_view → checked_pq_admission、selected_holdings_v1 → wallet::quote_call | 同高再編又は再取込で古い未署名見積を破棄。元の支出と曝露は維持 | 不明とゼロ残を区別。履歴欠落を取消済みにしない | `selected_falcon_quote_binds_nonce_balance_and_authority`・`pq_nonce_precedes_verification_on_rpc_relay_and_publication_change` | ②9190f7b388・③dcab64a1d5 接続待ち。端末別の保管と再開を③が統合確認 |
| 0020/起動/履歴適用境界 | 承認済み新Genesis又は隔離manifestと、同一網の過去版 | network、Genesis、profile、適用点、開始原本 | validated_runtime_params → mainnet::checked → check_pq_restored_state → validate_maturity_cold_start_v1 | 同一網の前任を検査。起動前の未完取込は保留。別Genesisの台帳は継承しない | 未承認T13・別名のT12・発効前権限を拒否 | ④`unapproved_release_never_uses_default_testnet_funding_or_model_terms`・`missing_stability_after_import_cannot_be_upgraded_to_true` | ②4b31ddd968・④1a7d318a32 実装確認。公開値・起動承認は別 |

## 2026-12-29　新規Genesisの後続差分

復元専用枝 `9ac33ef82b` をfinish92の `1bc5e78a98` に反映した。RFC-0001の認可・独立復旧、0009・0012の資料と実費、0010・0018の交代・原予約・支出履歴の差分と未解消条件は[元ID別台帳](t13-implementation-finish92.md)と[①の回帰と期待値](t13-implementation-finish92-handoff.md)の138〜145を参照。R01・R03・R05・R06系の19行は継続。上記の旧版の実績に合算しない。

続く146では復元専用枝 `5cd3b350a7` の表示順をfinish92の `778df5ac7a` で共有し、`313bc90c7e` までとStudio `a104de3` を照合した。0001・0009・0010・0012・0018の交代済み資金、原資別の履歴、認可枠、停止原本について[①向けの回帰・未接続箇所](t13-implementation-finish92-handoff.md#handoff146)を参照。全口の書込・個別保管履行・全認可・独立承認後の切替は未完。復元専用枝単体に後続変更は含まれない。

147では復元専用枝 `161f8b2a61` の初回超過時点の判定をfinish92 `9770a85aa2` へ反映し、`fd1b770f9b` までとStudio `ba834ef` を照合した。0001・0009・0010・0012・0018の未決、入金と役務別の支出前後、停止原本の保存再開、認可量について[①向けの対象回帰と残件](t13-implementation-finish92-handoff.md#handoff147)を参照。全原資の一括確定、個別保管履行、選択履歴の認可再検査、全writer復帰は継続。復元専用枝単体にfinish92の後続変更は含まれない。


148では復元専用枝の初回期限の原資復元 `612b286109` をfinish92 `a0fb4ac2b0` に反映し、`90cf85b633` までとStudio `227874c` を照合した。0001の認可・停止、0009・0012の期限と会計、0010の役務区間・全口復元、0018の拘束継続への影響は[引継ぎ148](t13-implementation-finish92-handoff.md#handoff148)を参照。全20件の対応表を維持し、全口の書込、保管の履行、同期確定前の中断と復帰後の次世代更新、認可再読の未完を残す。全履歴とPrunedの同値は①で未検証。

149の復元専用枝 `7f317fb46c`・`d4012cc921` の預託判定をfinish92に反映し、LLMarket `dd1e1ef8e2` とStudio `e937aea` で照合。0001の停止と認可、0009・0012の期限別会計、0010の実支出、0018の保持と発行者保全について[①向けの回帰と残件](t13-implementation-finish92-handoff.md#handoff149)を参照。復元専用枝だけでは後続の統合分を含まない。

第150回の復元専用枝 `88ea42f6f8` から `b3c650caf7` までの元残高照合と受取権の復元を、実装枝LLMarket `b9f7bd1897`、Studio `e5afc66` と突合。0001の認可、0009・0012のCourt精算、0010の役務と原口、0018の履歴保全を[①向けの回帰と残件](t13-implementation-finish92-handoff.md#handoff150)に記録。復元専用枝の差分は実装枝に含まれる。

第151回は復元専用枝 `ea43da3780`、`680e15f33c` の原資・消込検査を実装枝LLMarket `e422f698c6`、Studio `3e35365` と照合。0001の原本再読、0009・0012の不成功精算、0010の支払区間、0018の復旧履歴を[①への回帰と未接続範囲](t13-implementation-finish92-handoff.md#handoff151)に記録。復元専用枝の差分は実装枝に含まれる。

第152回は復元専用枝 `3fa1b073ff`、`9d38bd3d61`、`8f374190ff`、`22df72f9bb` の債権識別と裁定先照合を実装枝LLMarket `43765bcf5a`、Studio `015731d` と突合。0001の有償認可、0009・0012の保管留保と裁定、0010の全口の復元、0018の停止中の履歴照合を[①への回帰と未接続範囲](t13-implementation-finish92-handoff.md#handoff152)に記録。復元専用枝の変更は実装枝に含まれる。

第153回の復元専用枝 `6295b8be42`・`808f774a06` と実装枝 LLMarket `51720228ca`・Studio `dd4edd6` を突合。0009・0012の混合原資の実残高、0010の受理差分保持、0001の認可量と0018の独立復帰審査を[①への回帰と未接続範囲](t13-implementation-finish92-handoff.md#handoff153)に記録。復元専用枝を実装枝に仮マージした結果は実装枝のtreeと一致。

第154回の復元専用枝 `8d0bceadb4` と実装枝 LLMarket `c339c3fea5`・Studio `84973df`。0009・0012の個別回収から立証者報酬の実出力・期限後まで、0010の終端原本とIBD、0001の全認可列、0018の停止中の保全を[①への回帰と未接続範囲](t13-implementation-finish92-handoff.md#handoff154)に記録。専用枝間の宣言競合を解消。復元専用枝と実装枝の仮マージ結果は実装枝のtreeと一致。

第155回の復元専用枝 `b99729614e` と実装枝 LLMarket `ce9b31cbdb`・Studio `84973df`。0001・0018の発行版と停止原本、認可予約、0009・0012のCourt支出、外部履行の原資、0010の閉鎖明細を[統合引継ぎ](t13-implementation-finish92-handoff.md#handoff155)に記録。新版の閉鎖原本の初回生成と製品からの自動呼出は未接続。仮マージでは復元専用枝を実装枝に合わせても実装枝のtreeと一致。

第156回の復元専用枝 `6281688691` と実装枝 LLMarket `7614e3b4aa`・Studio `bc896e5`。0009・0012の資料手数料の実入力、0010の初回履歴、0001のCase認可、0018の復帰直前の既払確認と再開条件は[統合引継ぎ](t13-implementation-finish92-handoff.md#handoff156)を参照。新版の閉鎖原本、保管履行の認証原本、全額支出までの接続は継続。

第157回の復元専用枝 `6281688691` と実装枝 LLMarket `26e44087d7`・Studio `bc896e5`。0009・0012の専用出力の一回消費、0010の原目録、0001の票数と認可、0018の配布衝突再試行と再開条件は[統合引継ぎ](t13-implementation-finish92-handoff.md#handoff157)を参照。新版の閉鎖原本、保管履行の認証原本、全額支出までの接続は継続。

第158回の復元専用枝 `6281688691` と実装枝 LLMarket `291f59e792`・Studio `95cad5f`。0009・0012の通常手数料、0010の閉鎖と個別Fullの最大量、0001の保存審査の認可、0018の復帰条件は[統合引継ぎ](t13-implementation-finish92-handoff.md#handoff158)を参照。新版の署名原本、個別保管履行、全額支出と複合操作の認可は継続。

第159回の復元専用枝 `55391811f5` と実装枝 LLMarket `a7b9bfd7f7`・Studio `3ab0b9d`。0009・0012の不成功時の専用入金、0010のop12、0001のFinal認可、0018の復帰時の原本取得は[統合引継ぎ](t13-implementation-finish92-handoff.md#handoff159)を参照。混合原資の実精算、個別履行、全額支出と認可上限の照合を継続。

第160回の復元専用枝 `9a7836a2a2` と実装枝 LLMarket `99f104164d`・Studio `85cf2c8`。[統合引継ぎ](t13-implementation-finish92-handoff.md#handoff160)で混合原資の初回専用入金、交代前の受取人、Final準備からGC2信用、通知保存の中断復旧を照合。個別保管実績・全原資の決済、MOE3準備全体、停止解除の独立審査は未完。

第161回の復元専用枝 `84193b6da2` と実装枝 LLMarket `ed32a225f9`・Studio `85cf2c8`。[統合引継ぎ](t13-implementation-finish92-handoff.md#handoff161)で供給者の期限、交代目録、受賞準備、起動・同期時の書込再開を照合。個別保管実績・全口精算、成熟の認可量、停止解除は未完。

第162回の実装枝 LLMarket `3c861e0831`、復元専用枝 `84193b6da2`、Studio `85cf2c8`。[統合引継ぎ](t13-implementation-finish92-handoff.md#handoff162)で分割反証の初回回収、交代後の残高、成熟時の認可上限、独立復旧の既払を照合。全口精算・保管役務、最大作業量の見積、全writerの再開は未完。

第163回 LLMarket `24cf4ecbba`、復元専用枝 `84193b6da2`、Studio `1f4e610`。[統合引継ぎ](t13-implementation-finish92-handoff.md#handoff163)に条件付きUTXOの既存受付・支払・復元と回帰を記載。新版Open・交代署名と全口支払、履行原本による留保の解放、全認可と全writerは未完。

第164回 LLMarket `630116b3a9`、Studio `28ab79e`。[実装入口・回帰と判定](t13-implementation-finish92-handoff.md#handoff164)。既存の所有者別市場台帳とnative署名を使用。支払原本を再照合し、取込中や照合不足で残高を増やさない。通常市場にEVM操作は不要。D07と既存契約は維持。

第165回 LLMarket `a1131f3cb2`。[Courtの支払と保管留保](t13-implementation-finish92-handoff.md#handoff165)に原資別の検査と残件を追記。

第166回 LLMarket `bf77736578 6a1e02d39e 885064acd5 dddff1f24c 805f0f5d41`、Studio `1013f81`。[採掘POSITIONの直接付与](t13-implementation-finish92-handoff.md#handoff166)で0001・0015・0016・0019・0020の追加条件と旧契約を区別。

第167回 LLMarket `585d235911 b4a564f73f 200a8c53fd a03412955d c7edb73bd5 31dc1c2b28 3fcdf0f9e5`。[原資と選択点の照合、世代別未了数、認可と復旧、直接付与後の売買](t13-implementation-finish92-handoff.md#handoff167)。0001・0009・0010・0012・0016・0018・0020に対応。19行の要修正判定を維持。

第168回 LLMarket `5c45d0c73d 44cac30e9c 566a7660ac b124b89887 a290dcc6c8 b3b09cb65e ee50e8d05a ff634b97d5`、Studio `51e6fdc fbdfcbe`。[A・C・Jの共通復元、提供者別の留保、認可上限、支払停止、売却後の直接付与照合](t13-implementation-finish92-handoff.md#handoff168)。0001・0009・0010・0012・0016・0018・0020に対応。19行の要修正判定を維持。

第169回 LLMarket `eced34900f d03b8511ea fb1308b777 e9ff87ba04 65954c1871`、Studio `59a809a`。[精算原本逆照合、Court支払・保管照会、G14計上、復旧許可とWallet配分](t13-implementation-finish92-handoff.md#handoff169)。0001・0009・0010・0012・0016・0018・0020に対応。19行の要修正判定を維持。

第170回 LLMarket `a2bde2f1e6 fd80b4c598 44cb948785 106808e543 451f87c018 b0aaab5bf5`、Studio `59a809a` 維持。[共通出力検査、C役務枠、Court保管原資、認可・復旧、Wallet残高](t13-implementation-finish92-handoff.md#handoff170)。0001・0009・0010・0012・0016・0018・0020に対応。19行の要修正判定を維持。

第171回 LLMarket `1badf4f491 a9fabcd7c7 cf5648729c 9a1d6ebd72 1116f48394 69d8709a0f f8df532319 1d1a8f0efd`、Studio `59a809a` 維持。[交代時の原本、Case使用量、旧保管者、認可・復旧、Wallet宛先](t13-implementation-finish92-handoff.md#handoff171)。0001・0009・0010・0012・0016・0018・0020に対応。19行の要修正判定を維持。

第172回 LLMarket `1f75b92a3c 4cf55694b4 c18dcef6af 98868d84e9 f52a67f8dc dae55c41db`、Studio `59a809a` 維持。[署名済み提出履歴、未決応答予約、返金、EXEC上限、独立復旧](t13-implementation-finish92-handoff.md#handoff172)。0001・0009・0010・0012・0018・0020に対応。19行の要修正判定を維持。

第173回 LLMarket `18781c37d3 8afdd56d95 bcd113cf0c 5ad021b9a9`、Studio `e99ccd4`。[C口の原料金・実拘束と余剰、資料料の釣銭、EXEC候補、復旧承認の共通区間](t13-implementation-finish92-handoff.md#handoff173)。0001・0009・0010・0012・0018・0020に対応。19行の要修正判定を維持。

第174回 LLMarket `988720dc27 e92d3331f1 5b7ec026fb 42c34eaf59 e6f0e45294`、Studio `e99ccd4`。[Wallet遅延購入、Court検査量、資料保持、GC2実効順序、復旧の保全記録](t13-implementation-finish92-handoff.md#handoff174)。0001・0009・0010・0012・0016・0018・0020に対応。19行の要修正判定を維持。

第175回 LLMarket `4a90b145a9 31b035e0fd 9ebc83e2be 932f0a4f81 5ee3b694a8 e84bb2a585`、Studio `e99ccd4`。[WalletとCourtのFinal、C口支払と資料の留保、認可と復旧](t13-implementation-finish92-handoff.md#handoff175)。0001・0009・0010・0012・0016・0018・0020に対応。19行の要修正判定を維持。

第176回 LLMarket `b5fd97d09d b8fc51d70c e9ff408cd2 e01ac3e765 cf8f74c761 d7c0165629 c9d22554ad`、Studio `e99ccd4`。[拘束出力と候補、資料期限と復旧](t13-implementation-finish92-handoff.md#handoff176)。0001・0009・0010・0012・0018・0020に対応。19行の要修正判定を維持。

第177回 LLMarket `edcd5219dd 47d1ca9cbf 2293e34e4c 1b3db294e8 c6849e50a8 769867bae0 1f38ea9425`、Studio `e99ccd4`。[支払位置・Court不成功履歴・認可量・発行元と成熟時の残高検査](t13-implementation-finish92-handoff.md#handoff177)。0001・0009・0010・0012・0016・0018・0020に対応。19行の要修正判定を維持。

第178回 LLMarket `dba3e3241c 82aebe1aa2 e1d5175355 bf2034a33d 63a0c9d61e`、Studio `e99ccd4`。[原契約の返金期限、資料対価の位置、認可量と復旧履歴](t13-implementation-finish92-handoff.md#handoff178)。0001・0009・0010・0012・0016・0018・0020に対応。要修正19行の判定を維持。

第179回 LLMarket `6b00fa347c ec14545529 2384dd1bbb 9272dd1034 2c78f6fbaa`、Studio `e99ccd4`。[先代の原予約、保管料の留保、SCHEDULEの見積、署名停止とWalletへの付与](t13-implementation-finish92-handoff.md#handoff179)。0001・0009・0010・0012・0016・0018・0020。要修正19行を継続。

第180回 LLMarket `bfc8f04ff4 7431dd35ec b0a04c3788 fa035f911d dfce1c21e8 379555656d`、Studio `5760f2d`。[A・C・Jの元出力、Courtの加算と払出し、認可引当て、署名停止と残高再読](t13-implementation-finish92-handoff.md#handoff180)。0001・0009・0010・0012・0016・0018・0020。要修正19行を継続。

第181回 LLMarket `cbc39c0215 9cb8ed4249 0497a1afcc 790639affa af8790a505`、Studio `5760f2d`。[A・C・Jの拘束原本、Courtの署名済み配分、認可合算、送信停止と売り予約中の直接付与](t13-implementation-finish92-handoff.md#handoff181)。0001・0009・0010・0012・0016・0018・0020。要修正19行を継続。

第182回 LLMarket `e7749b42b9 fef882411b 002f2e5a8e a8e4af20fb b2b8e6f792`、Studio `5760f2d`。[支出位置とR2、返金履歴、認可の事前検査、P2払出しと直接付与時の予約復元](t13-implementation-finish92-handoff.md#handoff182)。0001・0009・0010・0012・0016・0018・0020。要修正19行を継続。

第183回 LLMarket `28b55ceeb8 4c42afded5 e7feffc890 a4791e23b4 90343f3f4e 57118afcef`、Studio `5760f2d`。[登録と実原資の再生、配送原本、SCHEDULEと隔離P2の復帰](t13-implementation-finish92-handoff.md#handoff183)。0001・0009・0010・0012・0018。要修正19行を継続。

第184回 LLMarket `bafe14242b 879ad5f6ec 1dde2edefe 8da65d8fdd 241809cf01`、Studio `5760f2d`。[署名の集約、交代と終了、解放後の支払原本、SCHEDULEの初回と復旧writer](t13-implementation-finish92-handoff.md#handoff184)。0001・0009・0010・0012・0018。要修正19行を継続。

第185回 LLMarket `2ab7a56b2d ef433f15b2 ecfed8e311 2fc4c50514 c0cfc35023`、Studio `5760f2d`。[支払前のP、資料解放の再試行、TFO2の実検証数と復旧後の初回発行](t13-implementation-finish92-handoff.md#handoff185)。0001・0009・0010・0012・0018。要修正19行を継続。

第186回 LLMarket `b1561a7dd3 bbd86108ff dc8bcff5f0 55bcfc03bb 595d5e845d`、Studio `690996f`。[C口の全要求、解放後の留保、TFO2、復旧後の選択履歴とWallet購入待ち](t13-implementation-finish92-handoff.md#handoff186)。0001・0009・0010・0012・0018。要修正19行を継続。

第187回 LLMarket `de65ed8707 b0261b68df 6f976a2bf5 2f9b5f582c 553f183a9a`、Studio `9bd839f`。[J交代、C口の数量、GC2履歴下限、TFO2、復旧審査とWallet購入](t13-implementation-finish92-handoff.md#handoff187)。0001・0009・0010・0012・0018。要修正19行を継続。

第188回 LLMarket `8a3abd13c0 e395fdcc8c 17b14682c6 fae497468c c7cbe966b8`、Studio `0a3d95b`。[A口の留保、継続原資、放棄と返金、VSS、復旧とWallet補填](t13-implementation-finish92-handoff.md#handoff188)。0001・0009・0010・0012・0018。99行は実装確認78、要修正18、検証のみ1、外部待ち2。R07の範囲は放棄記録と未使用額の同時返還。

第189回 LLMarket `6e78b0760e 2cd93db66b c1e30207ae d0de6e2372 da7cadf7ec de63b706d6 8c86093d87 c983120619 e9a2e1d5d3`、Studio `0a3d95b`。[A・J返金、役務交代、要求期限、認可、隔離Archival、Wallet付与順](t13-implementation-finish92-handoff.md#handoff189)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。R03・R04は承認表の空欄と容量不足時の発効保留を含む静的判断。

第190回 LLMarket `47d9ed14b0 a7ad5f414c 6c235057c4 6972e79566 83d2e0cd15 a6bd8920fb 093e2bf62c`、Studio `0a3d95b`。[J口履歴、全口の終了枠、資料費、隔離復旧、Wallet付与時刻](t13-implementation-finish92-handoff.md#handoff190)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第191回 LLMarket `eea706fb61 2439d9284c 240dabf3ae 9a6ec3e54d 6eb491cde7 85db5a0cf0`、Studio `0a3d95b`。[交代の原資・供給観測・終了原本・隔離復旧・Wallet付与の途中復元](t13-implementation-finish92-handoff.md#handoff191)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第192回 LLMarket `7d56114a78 08caba6a7e 82ca7c9e36 c817f07ff8`、Studio `0a3d95b`。[Open受付の全差分・保管料控除・供給者の2口・独立復旧の固定世代](t13-implementation-finish92-handoff.md#handoff192)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第193回 LLMarket `75041ad2d8 9e50560693 2d748c7c7b 98bf8c9306`、Studio `0a3d95b`。[J口のR2・Case支払・供給者の提供点照合・独立復旧候補](t13-implementation-finish92-handoff.md#handoff193)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第194回 LLMarket `1b8a37b939 e6eafb2923 cb4ae0f1c6 feffb2ebcf c9add75a2a`、Studio `0a3d95b`。[J口の支出と未結合候補・供給開始原本・復帰後の支払履歴](t13-implementation-finish92-handoff.md#handoff194)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第195回 LLMarket `7676c68345 762a7c3136 25505514fd f9f1ff7790`、Studio `0a3d95b`。[A・Jの既払と重複本文、明細外の返金、選択確定前の発行許可撤回](t13-implementation-finish92-handoff.md#handoff195)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第196回 LLMarket `1b99faf572 0653f66ca7 aaf9cfe0a9 962d2314f1`、Studio `0a3d95b`。[全額支払差分の復元、保管不成立、返金と送信中の発行停止](t13-implementation-finish92-handoff.md#handoff196)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第197回 LLMarket `1798c6ada7 8c6ada2d20 7fc26fed55 60e437e98b`、Studio `0a3d95b`。[受領票の順序、保管確認、提供者の登録と未払履歴](t13-implementation-finish92-handoff.md#handoff197)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第198回 LLMarket `8d03436cd9 02ab10a795 87ae16f422 d0036e25e3 c209e4e823`、Studio `0a3d95b`。[手数料入力、保管確認点、Jの部分支払、継続供給と復旧時の保護点](t13-implementation-finish92-handoff.md#handoff198)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第199回 LLMarket `e5264514b5 e9e8345e3e 31961e1e12`、Studio `0a3d95b`。[Open原本、交代枠、同期切替と退役再開](t13-implementation-finish92-handoff.md#handoff199)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第200回 LLMarket `490deb16a5 0a6ac8b57b 69f517d801 4033886c12`、Studio `0a3d95b`。[J支払の復元、個別担保回収と世代別の既払照合](t13-implementation-finish92-handoff.md#handoff200)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第201回 LLMarket `287924a0ca 81a42e228f 2812de807d fcb3976c2b 0f33e52f00 c93eabc257`、Studio `0a3d95b`。[CaseとJの支払履歴、復元上限、分割申立てと復旧許可](t13-implementation-finish92-handoff.md#handoff201)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第202回 LLMarket `ef609c3ab1 bf48beee4d 34e1e1f337 3e7bd04e23 a21c074294 1b0ed32003`、Studio `0a3d95b`。[Caseの署名再照合、資料要求と応答の認可上限、立証者の事前登録と復旧](t13-implementation-finish92-handoff.md#handoff202)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第203回 LLMarket `94bb55a8fb 151c235ec5 722ddb29d3`、Studio `0a3d95b`。[A・C精算の原本共有と手数料入力、GC2支払履歴、復旧審査の排他](t13-implementation-finish92-handoff.md#handoff203)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第204回 LLMarket `654ab2764c 1226d6571b 2a7ec2733e`、Studio `0a3d95b`。[Court投票・成熟・解除の認可計算、GC2失敗時の担保履歴、後継発行元の保全](t13-implementation-finish92-handoff.md#handoff204)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第205回 LLMarket `40c0617319 473462b55a d097d6ac8d`、Studio `0a3d95b`。[未消費返金とA・C後継登録、無配当の裁定と担保回収、選択履歴の一時保留](t13-implementation-finish92-handoff.md#handoff205)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第206回 LLMarket `35b0fc6690 9f0d2af668`、Studio `0a3d95b`。[署名付き取消の後継原資、許可中の撤回とnative市場の確認範囲](t13-implementation-finish92-handoff.md#handoff206)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第207回 LLMarket `38759e2848 d84daf284c 46e663bc03 ff2ff65f61 a90020b02b 34c7a6a262`、Studio `0a3d95b`。[A・C・Jの拘束照合、保管解除後の履歴、再認証と発行者の復元](t13-implementation-finish92-handoff.md#handoff207)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第208回 LLMarket `5763632421 6897429e45 9f158b89e4 d01f8c9f53`、Studio `0a3d95b`。[Fullの元予約、Publishなしの復元、原本認証と履歴再試行](t13-implementation-finish92-handoff.md#handoff208)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第209回 LLMarket `d44300a2cc 48ed67f786 d5a40ebe78 eac58f8099 5054b3755a`、Studio `0a3d95b`。[R2支出の原資別復元、J初回登録、資料要求順と停止中の移設](t13-implementation-finish92-handoff.md#handoff209)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第210回 LLMarket `c39496a707 4b09598f23 16e5969955 f88e11526c`、Studio `0a3d95b`。[未使用Aの返金根拠、J役務料、資料回答期限と停止中の既払原本](t13-implementation-finish92-handoff.md#handoff210)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第211回 LLMarket `b5fc09eac6 3feff006bd cb3414c4a9 59458b77f1 bcebd8b2e6`、Studio `0a3d95b`。[Jの継続署名、資料費と契約原資、復帰起点、初代Jobの復元](t13-implementation-finish92-handoff.md#handoff211)。0001・0006・0009・0010・0012・0015・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第212回 LLMarket `5fadb2c768 407b2cb259 b579ba1e7f`、Studio `0a3d95b`。[交代前の試行と継続提出、応答枠の既払照合、復旧時の未払予約](t13-implementation-finish92-handoff.md#handoff212)。0001・0009・0010・0012・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第213回 LLMarket `67cf8bbd5f da7e884819 e2f9c39f21 8adf76cce2`、Studio `0a3d95b`。[再試行と資料要求の順序、立証者留保、復旧起点の内部ルート](t13-implementation-finish92-handoff.md#handoff213)。0001・0009・0010・0012・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第214回 LLMarket `900abca7d6 ecd9d46f08 bb1442c7d9 68958ffdb7`、Studio `0a3d95b`。[C口返金と履歴件数、立証者の実支払、復旧区間の署名対象](t13-implementation-finish92-handoff.md#handoff214)。0001・0009・0010・0012・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第215回 LLMarket `0b0330e262 4a2014195b 531375e10e 8e76ebb6bf`、Studio `867deae`。[C口の内訳、保管原本、復帰後の既払記録とEVM非搭載時の起動条件](t13-implementation-finish92-handoff.md#handoff215)。0001・0009・0010・0012・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第216回 LLMarket `768821a6bb fed2eb0dba d8a0823966 6751900662`、Studio `867deae`。[J口の一括保存と役務料、旧報奨と再開後の支払](t13-implementation-finish92-handoff.md#handoff216)。0001・0009・0010・0012・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第217回 LLMarket `e9baf5ffde 5fdf0b0400 d546608825 1d440eb561 7d233694de 65b951554a`、Studio `867deae`。[役務料と分割支払、失敗時の原本、復旧時の受理位置とTB1初代履歴](t13-implementation-finish92-handoff.md#handoff217)。0001・0006・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第218回 LLMarket `a0e74bed35 7f248657a6 c326d62f1b bd392b1abb 807c4d5662`、Studio `867deae`。[EVM未発効時の同期と市場復元、受領票の実検査量、供給原資と復旧時の支払履歴](t13-implementation-finish92-handoff.md#handoff218)。0001・0009・0010・0012・0016・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第219回 LLMarket `c0726d2bb0 ccc45e7531 37198f4cf4 82a0b7a98a bd91bcf10d`、Studio `867deae`。[受付票の同時保存と復元、保存下限後の供給取引、独立承認間の支払照合](t13-implementation-finish92-handoff.md#handoff219)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第220回 LLMarket `2248c4e535 99f8e0cf0b 569ec63efd c22b5b5c1c`、Studio `867deae`。[原資別の拘束・予約、受付票の連続性と保管料留保](t13-implementation-finish92-handoff.md#handoff220)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第221回 LLMarket `760f1aeeb1 189c1ff2e7 18183cbec0`、Studio `867deae`。[A・Jの役務原本とGC2支払の受取先](t13-implementation-finish92-handoff.md#handoff221)。0009・0010・0012・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第222回 LLMarket `4d4e990474 4161fced3f 54d83dbf22`、Studio `867deae`。[受付票の復元、Aの通算と供給担当の継続](t13-implementation-finish92-handoff.md#handoff222)。0009・0010・0012・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第223回 LLMarket `d118f78a90 621a3731b4 188b0febfb 689d809170`、Studio `867deae`。[受付票の上限、供給枠と独立した停止理由](t13-implementation-finish92-handoff.md#handoff223)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第224回 LLMarket `ad8065ef14 f4ca4bea4f f71a335a96`、Studio `867deae`。[選択履歴の取引位置、供給の原期限と停止原本の再取得](t13-implementation-finish92-handoff.md#handoff224)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第225回 LLMarket `2527c2ff49 5f3c8a5005 6815988db3 f9bf68f735 0b7deb6194`、Studio `867deae`。[Caseの原資、応答料の残枠と再編時の未払予約](t13-implementation-finish92-handoff.md#handoff225)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第226回 LLMarket `4400d228cb fe8303dcd6 1e7ef1c64c 594cfe96bd`、Studio `867deae`。[初期C・後継登録、保管解放後の応答料と書出後の支払位置](t13-implementation-finish92-handoff.md#handoff226)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第227回 LLMarket `17fe242087 1c7de53d08 ba9fe5fadd dbdbd02477`、Studio `867deae`。[拘束原資の原本復元、G14以降の提供費と復帰後の決済](t13-implementation-finish92-handoff.md#handoff227)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第228回 LLMarket `0a33203c29 26af0b974e b757232f58`、Studio `867deae`。[登録料金原本の同期、公開後の実入金と復帰前の通知照合](t13-implementation-finish92-handoff.md#handoff228)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第229回 LLMarket `8ba19d8b4e f634e1e053 94a6860ee3`、Studio `867deae`。[選択履歴の同期、公開履歴の下限と再編後の障害原本保存](t13-implementation-finish92-handoff.md#handoff229)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第230回 LLMarket `91d88bd670 bf1110a829 aa828b33ce 167340bde8 55eeb71374`、Studio `867deae`。[C口の実取引、公開時の原資と復帰時刻](t13-implementation-finish92-handoff.md#handoff230)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第231回 LLMarket `a8ec7ecb6a a4bb99c003 72407e6fd2 0178f38d8c 72d111634c`、Studio `867deae`。[請求と初回応答、下限前の公開、再受理後の支払と隔離PQの発効条件](t13-implementation-finish92-handoff.md#handoff231)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第232回 LLMarket `0074368dda bfc7fc7790 8fe62a893d`、Studio `867deae`。[旧Joinの全体、下限前の両公開、再受理時の未払予約](t13-implementation-finish92-handoff.md#handoff232)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第233回 LLMarket `206c93d460 6046d60102 61fed32004`、Studio `867deae`。[現在Rの署名期限、既入金後の支払、再停止時の保護点](t13-implementation-finish92-handoff.md#handoff233)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第234回 LLMarket `e5aa80890b 5cf727b1c2 951a9a4016`、Studio `867deae`。[部分支払の受領書、下限後の給付、独立承認の原期限](t13-implementation-finish92-handoff.md#handoff234)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第235回 LLMarket `cbe0c88dc5 5dcbba660e 6df1c8b716 ecc883a72e f899a274f9`、Studio `867deae`。[取消と検査明細、下限上の給付、停止中の原本再取得](t13-implementation-finish92-handoff.md#handoff235)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第236回 LLMarket `995866da29 bb13c663d7 3987b14902 4a9444d4fc`、Studio `867deae`。[Caseの使用量とP確定履歴、退役済みFirst、支払再予約](t13-implementation-finish92-handoff.md#handoff236)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第237回 LLMarket `536f6331eb 48922c9e04 aa01499fbf 842da8b974 0ded7e6bb0`、Studio `867deae`。[交代前の提出量と署名、Firstの実入力、不成功時の役務残高、停止中の未払予約](t13-implementation-finish92-handoff.md#handoff237)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第238回 LLMarket `de79040780 fdfb713538 6377e5f96e 313014a051`、Studio `867deae`。[資料要求の署名、部分支払、保存下限後の裁定と再編時の既払](t13-implementation-finish92-handoff.md#handoff238)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第239回 LLMarket `4f2608002d 98955e43c6 e337f979b2 b3f29f8785 cb960f67c6 7bc2b77068`、Studio `867deae`。[C口の取引IDと原見積、P登録鍵、J初回、First署名と復旧世代](t13-implementation-finish92-handoff.md#handoff239)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第240回 LLMarket `7687c734db 68f1efa01c f1d013e826 d2e8973858`、Studio `867deae`。[選択Cの実費と独立再計算、旧裁定の一括払、復旧原本の読取条件](t13-implementation-finish92-handoff.md#handoff240)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第241回 LLMarket `7ccd254c3f 0ee4e85380 364528ffdc 351302e9d6 e83442e349`、Studio `867deae`。[Case受付順と未払候補、回収時の拘束、復旧時の再計算結果](t13-implementation-finish92-handoff.md#handoff241)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第242回 LLMarket `d7a9f897bb beaa04dc78 ceb8ecc0ad 8f20893f4b ac1f48c09c 867c1dd688`、Studio `867deae`。[未払の自動選択とR2の再開、Firstの発効順、再編前の払出列](t13-implementation-finish92-handoff.md#handoff242)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第243回 LLMarket `a93270beed ece9654969 8e16716d25 e6136f52af`、Studio `867deae`。[C口の精算原本取得、P2席の担保解放と共有親の払出列](t13-implementation-finish92-handoff.md#handoff243)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第244回 LLMarket `616d16d045 b813dd82a4 57717f5672 3832b86da0 7dfbec8a54 79d99c886e`、Studio `867deae`。[C口の外部手数料、P2解放履歴と保存中断時の原本復旧](t13-implementation-finish92-handoff.md#handoff244)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第245回 LLMarket `edd2519ddb 779d80fc85 3959f41c83 9dfd81bfb4 34c663458c`、Studio `867deae`。[C口登録と部分払い、旧First原資の保護と通知復元](t13-implementation-finish92-handoff.md#handoff245)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第246回 LLMarket `adbb8436c6 32a78d337c b928a52d58 6da7bbb87e`、Studio `867deae`。[C口の複数単位精算、別Claimの原資保護と旧版通知の再取得](t13-implementation-finish92-handoff.md#handoff246)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第247回 LLMarket `f187070318 03e73cda29 5d7a1c8a59 2a5b1e1144`、Studio `867deae`。[交代前後の提出上限、供給者担保と連続復旧の共通履歴](t13-implementation-finish92-handoff.md#handoff247)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第248回 LLMarket `47e3823447 68a7094147 6a21c7b0f1 8bc8461a38 fb68a88f4e`、Studio `867deae`。[資料ごとの支払、保存下限後の精算と旧世代の復旧設定](t13-implementation-finish92-handoff.md#handoff248)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第249回 LLMarket `1439f788be e37d954fc3 b3b8c2bc22`、Studio `867deae`。[既払時の継続出力、裁定前の費用、復旧時の親列とEVM非搭載時の起動条件](t13-implementation-finish92-handoff.md#handoff249)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第250回 LLMarket `ca0342839d 34e070b001 22347b25fb 9f8846d8d8 f0e51577d7`、Studio `867deae`。[未使用A口の返金見積と実入力、GC2の保存下限後の実費、初回復旧時の時計](t13-implementation-finish92-handoff.md#handoff250)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第251回 LLMarket `89b43e36c8 a62eb73b30 8d13a20175 dc0aa134c0`、Studio `867deae`。[未署名返金案と選択履歴、GC2下限の支出、停止中の配布競合](t13-implementation-finish92-handoff.md#handoff251)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第252回 LLMarket `5640b60fc7 52fcf7bae4 c8983e1d6a c52b11a28b d3112c4683`、Studio `867deae`。[A口後継登録と支払履歴、J口請求上限、GC2保持原本、復旧直後の支払列](t13-implementation-finish92-handoff.md#handoff252)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第253回 LLMarket `b480d65ac7 6a1c6a57c0 25febfc7a9 8765db62cf`、Studio `867deae`。[A口の返金履歴、交代後の両行、GC2の実入力、復旧時のV1未決拘束](t13-implementation-finish92-handoff.md#handoff253)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第254回 LLMarket `3fe054d496 35d0be8393 34f8d88bc5`、Studio `867deae`。[A/J受理票の復元、保存下限前の資料費、復旧時の共通親](t13-implementation-finish92-handoff.md#handoff254)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第255回 LLMarket `009647610e e02cb4a9ef a5301c2bdd 5d5c489409`、Studio `867deae`。[返金の元決定と登録入力、解除後の応答枠、再受理した未決依頼](t13-implementation-finish92-handoff.md#handoff255)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第256回 LLMarket `bf915c8234 d4475a965b 96fd20f4ea d609110db2`、Studio `867deae`。[Caseの原本と交代順、資料費の実入力と釣銭、復旧時の審査対象](t13-implementation-finish92-handoff.md#handoff256)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第257回 LLMarket `08defe02ef e0a04f1f3d bbb558d592 fa30d768c3`、Studio `867deae`。[閉鎖原本と役務交代、C口登録料、Claim間の釣銭](t13-implementation-finish92-handoff.md#handoff257)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第258回 LLMarket `6bb77709fa 4e2212a545 0c0cb71ba8 b6da940470`、Studio `867deae`。[交代直後の原資と役務、既払A、未使用の釣銭と再受理V1](t13-implementation-finish92-handoff.md#handoff258)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第259回 LLMarket `7becef8183 6dac54b330 ec0069c945 d199e0d892`、Studio `867deae`。[支払原本と提供者、他Claimの釣銭、復旧時の原本](t13-implementation-finish92-handoff.md#handoff259)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第260回 LLMarket `c5366fbd30 4fb0ef8219 56710b3fa2 f15294ef4d`、Studio `867deae`。[通常経路と復元時の支払順、未消費の釣銭、保存再試行](t13-implementation-finish92-handoff.md#handoff260)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第261回 LLMarket `bf2b415c16 fb8cde11e4 d77c912078`、Studio `867deae`。[資料解放・釣銭の生成時点と過去のC口精算](t13-implementation-finish92-handoff.md#handoff261)。0001・0009・0010・0012・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第262回 LLMarket `de94fbe271 b978459c69 0e695933b7 b4c442c235 e8bd19644a`、Studio `867deae`。[原資別の役務料・既払Cの開示・給付留保と停止原因](t13-implementation-finish92-handoff.md#handoff262)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第263回 LLMarket `a568e90409 9f01f6fac8 898554f6ec d60624a8ec b270a5bf2f`、Studio `867deae`。[役務観測・釣銭の原本・未発行枠・既払履歴と再停止](t13-implementation-finish92-handoff.md#handoff263)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第264回 LLMarket `6d6520de81 50a104366b 869851d8c6 f408edf794 b3cbe99da8`、Studio `867deae`。[採択親、Aの返金、Court不成功と合意処理終了時の権限](t13-implementation-finish92-handoff.md#handoff264)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第265回 LLMarket `0ca290cbdc 84a9922d0b b1ec4fe69a 68b3a7caa8 9e06bb16ca`、Studio `867deae`。[市場の受領UTXO、原資の一意性、Aの実費、立証者報酬と通知原本](t13-implementation-finish92-handoff.md#handoff265)。0001・0009・0010・0012・0016・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第266回 LLMarket `2e990fe554 fef4f18efd 6d92220bcc 2cb909c6b5`、Studio `867deae`。[市場とCourtの入金、資料費、立証者報酬の帰属、J口と独立復旧の原本](t13-implementation-finish92-handoff.md#handoff266)。0001・0009・0010・0012・0016・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第267回 LLMarket `5c9ec60bb5 59012a8ef8 2839caa81c 5b76b22c62 842d21871b e446b8d8f6`、Studio `867deae`。[精算出力の受理順、JのFull明細、立証者留保と旧復旧記録の支払](t13-implementation-finish92-handoff.md#handoff267)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第268回 LLMarket `3d9a91d609 a3655d31d2 9792337f1b 21338a1ab2`、Studio `867deae`。[AとJのOpen原本、保管契約と復旧時の既払](t13-implementation-finish92-handoff.md#handoff268)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第269回 LLMarket `ece270b13b ade456252f 15610335c9 dc87886f12`、Studio `867deae`。[未発行枠、交代前の原本、Jの支払と復旧時の入力](t13-implementation-finish92-handoff.md#handoff269)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第270回 LLMarket `73966044c6 2ef6e10410 c6f485dcb5 b9169dc76d`、Studio `867deae`。[native市場の範囲と初期署名、保管量、復旧時計](t13-implementation-finish92-handoff.md#handoff270)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第271回 LLMarket `99b11e48dc 799e648928 96bf7c04aa 8077cb2f5e 6945e7de13`、Studio `867deae`。[途中のR2、期限後の納入、復旧時の署名原本](t13-implementation-finish92-handoff.md#handoff271)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第272回 LLMarket `c39c4d4fc0 9d2a931d1b 96647b6c2a 0fb3001567`、Studio `867deae`。[交代元の保管量と途中支出、供給枠、復旧予約](t13-implementation-finish92-handoff.md#handoff272)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第273回 LLMarket `533dc4ceac 2483a68337 13360c922f fd9878321f`、Studio `867deae`。[交代後の予約と既払、直接納入、復旧原本の重複区間](t13-implementation-finish92-handoff.md#handoff273)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第274回 LLMarket `ac51d072bf f157c2852d 9e64fe33ba 4e6f7463e9`、Studio `867deae`。[試行記録の控除、Cの支払直後、直接納入の保存下限、復旧時のDAA](t13-implementation-finish92-handoff.md#handoff274)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第275回 LLMarket `50ba16cbad edab6b476b 6ede394a82 73748d884a a7b085f916 f43c70f8c7`、Studio `867deae`。[交代前の提出量と原期限、同時支出、差替、復旧時の留保](t13-implementation-finish92-handoff.md#handoff275)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第276回 LLMarket `6b8921454c a95dc1b440 3667fbe4b1 1b3731874a 3b3db18b64`、Studio `867deae`。[投票と支払順、手数料原資、保存下限の差替、旧契約の留保](t13-implementation-finish92-handoff.md#handoff276)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第277回 LLMarket `bab79b8432 9549838585 c72f5894d6 1e1783cebc 0df6fe665f 9f66ab62c3`、Studio `867deae`。[Pの登録・解除、登録取引の全入力、直接納入の支払、分岐後の未払予約](t13-implementation-finish92-handoff.md#handoff277)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第278回 LLMarket `bec13c86cd c2add254c4 99d661105a 09b50a0644`、Studio `867deae`。[P撤回、同時登録と釣銭、差替費用、復旧予約の原資](t13-implementation-finish92-handoff.md#handoff278)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第279回 LLMarket `cd12dfa493 bca63f907f 076649ec55 236ac3a0b6 0aa08c7a8c`、Studio `867deae`。[退任者のJ支出、同時受付の搬送原本、差替費用の再利用防止、署名時点の釣銭](t13-implementation-finish92-handoff.md#handoff279)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第280回 LLMarket `43f4da43cb 8790581de3 d982f328bd b34a99c174`、Studio `867deae`。[A口の各支払前後、容量不足申告の両費用、原本再取得と停止中の読取審査](t13-implementation-finish92-handoff.md#handoff280)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第281回 LLMarket実装末尾 `65ec919fdf`、Studio `867deae`。[有償native PQの履歴・占有状態、A口の実支払とJ口の順序、GC2解決時の両費用、復帰後の元予約照合](t13-implementation-finish92-handoff.md#handoff281)。RFC-0001・0009・0010・0012・0015・0016・0018・0020。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部待ち2。EVM非搭載の有償PQ起動、交代の新契約と全額精算、全期間履行、独立配布・承認は未完。

第282回 LLMarket実装末尾 `5cd07d6493`、Studio `867deae`。[Court交代時の実提出量、共通通し番号と一回消費、GC2の保存点、復旧審査の停止原因](t13-implementation-finish92-handoff.md#handoff282)。RFC-0001・0009・0010・0012・0018・0019。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部待ち2。全口閉鎖、個別保管の全期間履行・失権と独立承認後の復帰は未完。

<a id="coverage282"></a>
### 第282回の台帳再集計

`python3 -B scripts/drills/t13_closure_coverage.py` で元の5表の要件IDと行番号、[現在の99行](t13-implementation-finish92.md)の元行・親・試験IDを確認。R01〜R78の78件は該当する元行の判定だけを置き換えた。統合87の集計後、既に元表で実装確認に変わったR03・R04・R07も各1件として数えた。未変更の行は元の判定を継承。後続の追加条件は該当する親課題で追跡し、採択母数に加算しない。実行結果や新たな独立監査を示す値ではない。

| RFC | 採択 | 実装確認 | 要修正 | 検証のみ | 承認・外部入力待ち | 対象外 | 実装確認以外の採択ID |
|---|---:|---:|---:|---:|---:|---:|---|
| 0001 | 174 | 170 | 2 | 1 | 1 | 40 | R05・R30・R63・R66 |
| 0009 | 128 | 122 | 5 | 0 | 1 | 3 | R09・R10・R13・R14・R17・R19 |
| 0010 | 201 | 193 | 8 | 0 | 0 | 43 | R01・R02・R20〜R25 |
| 0012 | 103 | 102 | 1 | 0 | 0 | 3 | R26 |
| 0018 | 80 | 80 | 0 | 0 | 0 | 5 | なし |
| 計 | 686 | 667 | 16 | 1 | 2 | 94 | 19件 |

全20行の復元表は元判定で実装確認17、接続待ち2（0001の隔離原本・外部保管、0019の端末別保管と復帰）、実装残1（0010の終了と全額精算）。99行のR05系・R01系と重なる。Pruned・Archivalの同一候補での一致は①で確認する。

第283回 LLMarket実装末尾 `49ddc0012f`、Studio `867deaeae5`。[個人別予算の再読、A口の支払、資料解放、復旧時の支払順](t13-implementation-finish92-handoff.md#handoff283)。RFC-0001・0009・0010・0012・0018・0019。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。全口精算、保管者別の全期間履行・失権、独立承認後の復帰は未完。 [第282回集計](#coverage282)と同じ母数で再照合。5表の採択686件のうち実装確認667。全20行の復元表は実装確認17、接続待ち2、実装残1。再編・再起動・両IBDの実動判定は①が行う。

第284回 LLMarket実装末尾 `88b8dcb5ad`、Studio `867deaeae5`。[初回構成と共通R30・R05の回帰](t13-implementation-finish92-handoff.md#handoff284)。RFC-0001・0009・0010・0012・0018・0019。[99行](t13-implementation-finish92.md)の実装確認80、要修正16、検証のみ1、承認・外部入力待ち2を保持。最小GC2で両追加契約の発効予定と継承債務がなければ14行を条件付きで分離し、85行中80行が静的確認済み。 [第282回集計](#coverage282)と同じ5表の採択686件中667件が実装確認。全20行の復元表は実装確認17、接続待ち2、実装残1。実動判定は①。

第285回 LLMarket実装末尾 `f7bebdf065`、Studio `867deaeae5`。[選択UTXOと独立復帰の再照合](t13-implementation-finish92-handoff.md#handoff285)。RFC-0001・0009・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。 [第282回の母集団](#coverage282)の採択686件中667件を実装確認。全20行の復元表は実装確認17、接続待ち2、実装残1。

第286回 LLMarket実装末尾 `1ce79e82ec`、Studio `867deaeae5`。[最小GC2の回収・解放と復帰時の停止原因](t13-implementation-finish92-handoff.md#handoff286)。RFC-0001・0009・0010・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。 [第282回の母集団](#coverage282)の採択686件中667件を実装確認。全20行の復元表は実装確認17、接続待ち2、実装残1。

第287回 LLMarket実装末尾 `edd047f276`、Studio `867deaeae5`。[供給者の実支払・原資選択、未発行枠の返却と独立復帰](t13-implementation-finish92-handoff.md#handoff287)。RFC-0001・0009・0010・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。 [第282回の母集団](#coverage282)の採択686件中667件を実装確認。全20行の復元表は実装確認17、接続待ち2、実装残1。

第288回 LLMarket実装末尾 `c7c8d2f18e`、Studio `867deaeae5`。[供給者の支払条件、受理後の拘束と独立復旧時の停止](t13-implementation-finish92-handoff.md#handoff288)。RFC-0001・0009・0010・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。 [第282回の母集団](#coverage282)の採択686件中667件を実装確認。全20行の復元表は実装確認17、接続待ち2、実装残1。

第289回 LLMarket実装末尾 `bebe02a190`、Studio `867deaeae5`。[供給者の候補入力・役務費・発行枠の履歴と独立停止の保全](t13-implementation-finish92-handoff.md#handoff289)。RFC-0001・0009・0010・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。 [第282回の母集団](#coverage282)の採択686件中667件を実装確認。全20行の復元表は実装確認17、接続待ち2、実装残1。

第290回 LLMarket実装末尾 `f98137d646`、Studio `867deaeae5`。[原本の再取得、最小GC2の回収・支払と独立復旧の履歴照合](t13-implementation-finish92-handoff.md#handoff290)。RFC-0001・0009・0010・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。 [第282回の母集団](#coverage282)の採択686件中667件を実装確認。全20行の復元表は実装確認17、接続待ち2、実装残1。

第291回 LLMarket実装末尾 `6c78f319a0`、Studio `867deaeae5`。[最小GC2の受理原本と立証者支払の復元、独立復旧の最終同期](t13-implementation-finish92-handoff.md#handoff291)。RFC-0001・0009・0010・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。 [第282回の母集団](#coverage282)の採択686件中667件を実装確認。全20行の復元表は実装確認17、接続待ち2、実装残1。

第292回 LLMarket実装末尾 `88c39bfbeb`、Studio `867deaeae5`。[過去の部分受理、供給者支払、補填と返金、独立承認原本の分割読取](t13-implementation-finish92-handoff.md#handoff292)。RFC-0001・0009・0010・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。 [第282回の母集団](#coverage282)の採択686件中667件を実装確認。全20行の復元表は実装確認17、接続待ち2、実装残1。

第293回 LLMarket実装末尾 `7e20536b74`、Studio `867deaeae5`。[初回申告と担保回収、取込世代の再検査、復旧時の支払履歴](t13-implementation-finish92-handoff.md#handoff293)。RFC-0001・0009・0010・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。 [第282回の母集団](#coverage282)の採択686件中667件を実装確認。全20行の復元表は実装確認17、接続待ち2、実装残1。

第294回 LLMarket実装末尾 `4e59a0f453`、Studio `867deaeae5`。[最小GC2の釣銭、部分受理の全入力、独立復旧後の通常更新](t13-implementation-finish92-handoff.md#handoff294)。RFC-0001・0009・0010・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。 [第282回の母集団](#coverage282)の採択686件中667件を実装確認。全20行の復元表は実装確認17、接続待ち2、実装残1。

第295回 LLMarket実装末尾 `e476072dfb`、Studio `867deaeae5`。[最小GC2の差分欠落、停止中の再試行、既払の時点](t13-implementation-finish92-handoff.md#handoff295)。RFC-0001・0009・0010・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。 [第282回の母集団](#coverage282)の採択686件中667件を実装確認。全20行の復元表は実装確認17、接続待ち2、実装残1。

第296回 LLMarket実装末尾 `5cb740a0ed`、Studio `867deaeae5`。[取込時の供給者支払復元と復旧原本の原資照合](t13-implementation-finish92-handoff.md#handoff296)。RFC-0001・0009・0010・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。 [第282回の母集団](#coverage282)の採択686件中667件を実装確認。全20行の復元表は実装確認17、接続待ち2、実装残1。

第297回 LLMarket実装末尾 `15f28d838c`、Studio `b5d33419d0`。[Courtの再評価と独立復旧後の接続](t13-implementation-finish92-handoff.md#handoff297)。RFC-0001・0009・0010・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。 [第282回の母集団](#coverage282)の採択686件中667件を実装確認。全20行の復元表は実装確認17、接続待ち2、実装残1。

第298回 LLMarket実装末尾 `7ca6c92165`、Studio `b5d33419d0`。[欠落した支払履歴の再読と中間出力の照合](t13-implementation-finish92-handoff.md#handoff298)。RFC-0001・0009・0010・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。 [第282回の母集団](#coverage282)の採択686件中667件を実装確認。全20行の復元表は実装確認17、接続待ち2、実装残1。

第299回 LLMarket実装末尾 `fec9068014`、Studio `b5d33419d0`。[再編の差分復元と復旧前後の観測](t13-implementation-finish92-handoff.md#handoff299)。RFC-0001・0009・0010・0012・0015・0016・0018・0019。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。 [第282回の母集団](#coverage282)の採択686件中667件を実装確認。全20行の復元表は実装確認17、接続待ち2、実装残1。

第300回　[初回対象の別集計](t13-implementation-finish92-mainnet.md)と[①への引継ぎ](t13-implementation-finish92-handoff.md#handoff300)。両追加契約が適用外なら85行中、実装確認80、要修正0、検証のみ2（R30・R66）、承認・外部入力待ち3（R05・R19・R63）。99行・全契約の採択686件・復元20行の原判定を維持。配布版固有処理の実装と承認後の復帰実証は未了。
