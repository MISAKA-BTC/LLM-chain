# T13 同一Genesisでの復旧履歴と同期後の権限判定

2026-12-28　Codex②　[担当仕様](t13-codex2-recovery-history-goal.md)・[前回の資産保全](t13-asset-recovery-handoff.md)・[Pruned復元48](t13-gc2-recovery-48.md)・[追補49](t13-gc2-pruned-recovery.md#recovery49)

## 統合位置と判定

- 専用 `codex/t13-recovery-history`、分岐元 `cc1e46c730d1526ba7461875a89c3b5b31314c02`。統合基準 `7f4ecb9d43bb16ed07e933a3a62054105abaad2e` と② `a3e6413d8f`、③ `32c9bff7c5`、④ `62be74fcbe` の包含を確認。新規Genesisのみ。T12資産・原本・checkpoint・DB・IBD移行、目録とT12実値待ちは対象外。既存網、互換読取、過去の証跡は維持する。
- 隔離の回帰 `da9469d843`、計画 `49815f2de2`、費用・資格 `19dd1f972b`、原本 `0a9ba30321`、通常口座 `2d879b94ba`、ノード接続 `b74881380f`、未決支払回帰 `323e35fc84`、実装・回帰末尾 **`ad65c5fa6937d289c3490282a7425ad0cf10b215`**。統合には本書を含む専用ブランチ末尾を使用する。
- [原則](../PRINCIPLES.md)、[RFC-0001 §§10.5・11.5.1・11.6・11.8](../rfc/0001-principles-and-governance.md) と [ADR-0001](../adr/0001-principles-and-authority.md)、[RFC-0018](../rfc/0018-storage-pruning-and-ibd.md) と [ADR-0018](../adr/0018-bounded-storage-pruning-and-ibd.md)、[RFC-0020](../rfc/0020-devnet-release-and-migration.md) に従う。公開設定・発効境界・既存の受付条件を変えない。
- 静的確認のみ。Rust 30ファイルで `rustfmt --edition 2024 --config skip_children=true --emit stdout` の構文読取、基点からの `git diff --check`、入口と消費先の照合が完了。統合76の後に④の起動検査が入り、`ctl.rs` で競合を検出。②の照合をCourt再確認の直前に移動した。統合 `bc338d062c9df523e4ef6e1c7f4b39d28042b6df` と実装末尾の `git merge-tree --write-tree` は競合なし。仮ツリー `f35ab652acf670fbca4f58a87d96617c83baf44f` で、Falcon検査 → Court再確認 → ④の `commit_staging_checked` の順序と構文を確認。相手の作業中差分は対象外。型検査、ビルド、試験、DB・ノード操作、鍵・署名・資金操作、実マージ、push、配備は実施していない。

## 通常口座と保存先

| 段階 | 呼出先・原本 | 復元時の照合と停止条件 |
|---|---|---|
| 新規受付 | `consensus/services.rs` の `with_fresh_falcon` と同じ条件で `falcon_history_profile_v1` を選択。既存の `utxo_validation` が承認済みの有入力lifecycleを搬送し、`apply_palw_transition_v7_inner` が `pq_authority_change` を受理順に適用 | Genesis・有効DAA・profileに従う。発効前のPQ差分を拒否。旧直接復旧の適用除外は既存validatorの契約を維持。発効時に親の台帳がまだない場合は同じ差分中の初回ヘッダ作成が必要 |
| 認可・停止 | `PQ/account/v1/`、`PQ/evm/falcon512/v2/`、`PQ/emergency-freeze/mldsa87/v1`。受理ブロックごとの `LastPoint` と `KernelRouteRow`、前後の値、元の選択親、停止決議と境界 | `check_adoption`・`check_registry_delta` が両方向で連続性を検査。`check_falcon_history` は元のowner・管理鍵・登録鍵・世代・期限・停止時点を一時台帳に再適用。同じブロックの複数ownerと中間の鍵交換も照合。成立せず手数料だけ払った命令も順番に読む |
| 原本照合 | [accepted_reads](../../consensus/src/pipeline/virtual_processor/processor/accepted_reads.rs) と [Falcon履歴](../../consensus/src/pipeline/virtual_processor/processor/palw_historical_state_v1/falcon.rs)。ヘッダ、親、DAA・blue score、受理グループ、元bodyの収録位置・ID・署名を含むpayload | IDのrootはソートされるため、GC2の実効順又は従来のマージ順、bodyの取引位置を別に検査。EXECは復元済みの親を使い履歴照会の再入を避ける。差分が空でも搬送を確認。欠損は空台帳として扱わない |
| 選択枝の再編・再開 | `calculate_utxo_state_relatively_inner_v1` → `checked_repair_path_v1`・`checked_retained_step_v1`。物理tipと公表sinkのずれ、逆適用と再適用、剪定前の `capture_pruning_point_palw_state_while_v1` | `historical_fold_v1` が子の差分root、GC2の親commitment、原本と効果を検査。成功後に該当UTXO差分・bondを進める。ローカル欠損・容量不足から候補の無効を推定しない |
| 再起動・Archival | `validate_maturity_cold_start_v1` → `check_falcon_suffix_v1`。履歴照会は `palw_historical_load_detached_v1`、`replay_archived_state_v1` と既存の分割再生 | 完全一致のtipも最後の発効前状態、採択bootstrap、又は剪定点まで保持範囲を逆照合。状態を経路長分保持しない。元のブロックごとに検査するため所要時間・ピーク資源は実測待ち |
| Pruned取込・昇格 | `request_pruning_point_palw_state` → `import_pruning_point_palw_snapshot` → `validate_maturity_import_utxos_v1`。通常stagingの `Ctl::try_make_active` → `validate_falcon_staging_v1` | 元の子のcommitment・採択点・UTXO検査後、完了epochと点を固定。キャッシュを共有せず永続tip・再配布snapshotを順に復元し、同じ点と内部root、口座、資産を照合。昇格後のsuffixは通常受理で処理。固定世代の復元は別途 `Generation::verify_inventory`、起動時照合、`verify_recovery_v1` の順で確認する |
| 資産と権限 | `check_pq_restored_state`、`check_restored_market_v1`、`selected_holdings_v1`、`SelectedAccounts::read`、`evm_binding` | 同じ選択点でEVM残高・nonce・鍵digest、POSITIONと予約、未決Claim、返金、立証者報酬、vesting、支払キューを照合。鍵交代で元の受取人と金額を動かさない。nonceが同じでも別の鍵で署名した支出は再利用しない |

初回口座の過去のEVM・UTXO空き判定には、元の通常受付が作った認証済み挿入差分を使い、親のPOSITIONと未決精算を再照合する。過去の空きを現残高から推測しない。剪定境界より前の全取引や、欠落した登録が当時成立できたかを単独のsnapshotだけで再判定する機能はない。元の差分・状態root、その時点の独立した資料が必要。

## 取得、保留、再開

1. 既存のPruned転送と通常のbody同期を使用。固定世代では [pages](../../consensus/src/model/stores/gc2_bootstrap/recovery/pages.rs) の `restore_with` が採択済みページをローカル又は設定済みHTTPSミラーから取得する。既存のページ長、行数、順序、SHA256、帯域、予約上限を維持。同期書込済みの実データを再走査して最初の不足ページから続ける。
2. `verify_from` の検証済み位置は開いているDB、書込世代、順序を含むページ記述、link版、profile・差分契約、body形式に固定。依存行と書込世代の確認後にだけ進む。途中の書換えは世代変更として破棄。別DBや再open時は保存済みの実体を再照合する。ローカルの比較値は通信仕様に含めない。
3. 起動中の再生は同一tip・root・import世代・剪定点・公表世代・書込世代でのみ、最後に検証した状態をメモリに保持する。待機中の状態は公開しない。再起動時は永続anchorから再開。ページ不足は元のミラー、容量待ちは予約可能時、世代変更は再捕捉後、破損は正しい固定世代の再取得・照合後に再開する。完成済みDBの任意の行を未認証のpeer応答で上書きしない。

## 独立復旧は隔離V2の契約内に限定

| 判定 | 原本・入口 | 選択後の観測 |
|---|---|---|
| 登録・意思 | [登録](../../consensus/src/model/stores/isolated_recovery_v2/registration.rs) の `register_owner`、元のgrant・terms・二重承認と独立取消。新規保存版 `PQ02IDX1` はGenesis・owner・世代・同意IDを保持 | 旧 `PQ02RAW1` と外部原本版は元の契約のまま。1DBで1登録、1支払者、1ブロックで対象操作1件。複数ownerは契約単位で分離し、他ownerの行を拒否する |
| 停止・資格 | [履歴](../../consensus/src/model/stores/isolated_recovery_v2/history.rs) の `replay_committee` が停止と有効化の各票の元ブロック・選択親・署名済み取引・有償差分を再照合 | 決議、復旧資格、取消資格、スポンサー、後継方針を別々に確認。決議だけで申請を許可しない |
| 申請・待機・解決 | `accept_isolated_owner_window`、`Ledger::apply`、[復元行](../../consensus/core/src/pq_accounts/native/recovery_fee/transport_v2/replay.rs)。申請ID、収録位置、元の受理DAA・最短実行DAA・最終DAA、解決位置、署名、ownerの次nonceと支払者nonce | [OwnerRead](../../consensus/core/src/pq_accounts/native/recovery_fee/transport_v2/owner/read.rs) で時刻と現資格を別に返す。初回受理から待機し、期限当日を含み翌DAAで失効。取消・確定・失効と申請自体の撤回を区別。同じ高さの別枝に待機起点を継承しない |
| 会計・支出 | `Journal::resume_owner` → `reconcile_spends` → `accept_isolated_successor_spend`。署名込みのhash、検査済みID、選択位置、旧権利、後継世代・鍵、全入力・全出力・費用を照合。元の差分・UTXO・履歴・正逆索引を同じbatchで更新 | `recovery_fees` は所有者操作分。委員支払と後継送金は別集計。`successor_payments_at` が初回・最新・件数・送金手数料を返す。支出のみ撤回した場合は確定を残す。現在の資格喪失で過去の支払を消さない。native支出からFalcon登録を推定しない |

**原本が欠けた場合**　`isolated/PQ02/` 内の `accepted/`、`tip`、`funds/`、`spend/`、`original/<accepting>` と `tx/<txid>` を照合する。正逆索引は署名を含む原本と出所に結合。孤立・重複・衝突・費用やUTXO不一致があれば補完を禁止する。先の行の欠落で後の破損を隠さない。

隔離ホストが選択視点・単一writerを保持し、元契約で全原本を再認証する。`resume_owner` が全件照合後に返した欠落専用の保留だけを [repair_originals](../../consensus/src/model/stores/isolated_recovery_v2/repair.rs) に渡す。DBのopen寿命、書込世代、tip、登録範囲、欠落状態と予約量を再確認し、最初の1件の不足コピーだけをbatchで返す。適用又は破棄後に再度 `resume_owner` を通す。再起動後も保存済みコピーから進捗を判定する。補完時に申請・支払・UTXO差分を再実行しない。秘密鍵・未送信署名・競合防止journalを同期又は巻き戻しの対象に含めない。

## 回帰コード索引

本差分で新設した20件。すべて定義・呼出関係のみ確認した。

| 入口 | 回帰名 |
|---|---|
| `pq_accounts/history.rs` | `two_owners_and_multiple_writes_per_block_roundtrip_and_reject_mixed_images`、`key_exchange_preserves_the_original_payee_and_unqueued_award_on_each_branch`、`freeze_parent_and_boundary_are_rechecked_on_forward_and_reverse_edges`、`only_authenticated_initial_header_at_activation_can_open_a_missing_route`、`fresh_launch_rejects_unknown_or_malformed_rows_and_inactive_carriers` |
| `palw_historical_state_v1/falcon.rs` | `staging_rejects_a_different_branch_even_with_the_same_inner_root`、`accepted_history_needs_parent_and_every_id_across_group_boundaries`、`cold_replay_resumes_only_verified_edges_and_drops_mixed_generation`、`reorg_wait_is_a_local_context_fault_and_invalid_history_stays_distinct` |
| `gc2_bootstrap/recovery/pages.rs` | `verified_history_prefix_binds_the_skipped_pages_and_body_contract`、`history_page_changed_during_decode_never_advances_the_cursor` |
| 隔離登録・索引 | `indexed_registration_requires_a_complete_scope_and_exact_proof_length`、`absent_copy_never_overrides_a_conflicting_peer`、`reverse_index_binds_consent_generation_branch_and_signed_bytes`、`original_contract_determines_which_copies_may_be_repaired` |
| 隔離資格・費用・後継 | `resolved_projection_rechecks_nonce_generation_and_original_window`、`retained_paid_vote_cannot_restore_an_unspent_counter`、`spend_checkpoint_requires_exact_verified_id_inputs_outputs_and_fee`、`suffix_totals_keep_first_and_latest_and_drop_only_the_detached_spend`、`successor_summary_rejects_owner_or_generation_changes_and_overflow` |

既存の `devnet_dual_authorization_to_falcon_carriage_and_rollback` と `paid_owner_window_after_both_seven_seat_decisions` を拡張した。統合後は `missing_second_page_resumes_from_another_mirror_after_reopen`、`detached_replay_retries_exact_split_and_failed_fold_once_without_publishing_prefix`、`archived_fork_replays_only_the_two_suffixes_in_contract_order`、`shutdown_between_retained_deltas_keeps_db_atomic_and_reopens_from_committed_tip` も併走対象とする。

## 残件と実証の再開条件

- **仕様**　公開の独立復旧受付・公開費・確定後のFalcon再登録権限・復旧専用の配布仕様は未採択。隔離V2を公開受付や通常のGC2配布に加えていない。採択後に受付版と発効境界、保存上限、検証予算、署名者・費用負担、後継登録・撤回規則を確定する。
- **接続**　隔離V2のホストは既存の認証済み委員・所有者・支出履歴と選択視点を供給する必要がある。ホスト側の原本自体が失われた場合は保留。公開ノードからの呼出しやネットワーク越しのV2取得は未接続。①は `evm_binding` と同じ選択点でのpool・市場再評価、③は `OwnerRead` の時刻と資格の分離及び `SuccessorReceipt` の履歴表示、④は同一Genesis・profileと発効境界の照合を統合時に確認する。
- **実証**　①の統合版で型検査と対象回帰をまとめ、実行版・feature・commit・ハッシュを固定する。通常受理直後、異常終了・再起動、同高別枝、逆適用・再適用、Archival再生、Pruned昇格・後続同期ごとに、同じブロックのroot、原本位置、権限、未決義務、残高、nonce、費用、出力を比較する。復元時間・メモリ・容量・上限、再取得と切替原子性は未計測。独立監査、公開再現、QF1保留解除・公開発効・VPS配備は別判定。
- **次の隔離会期**　開始前に[全46項目](../devnet/verification-46.md) A01〜A13、B01〜B15、C01〜C07、D01〜D11の実装入口・契約・版・計測・証跡を定める。B08は署名直後停止、応答消失、支払だけ残る枝と二重送信防止。D03はPOSITION・資産予約と未決精算の再編前後。D07は発効と停止の両側、鍵交換・同一nonce、復旧の待機・取消・失効・確定と初回支出、長期同期・料金上限。D10は通常クライアントの再接続、同じ選択位置と残高・受付表示。未達は理由と再開条件を記録し、別会期の成功を合算しない。今回の静的確認に会期実績はない。

## GPT API利用記録

共通Agent Graph、GPT-6.3 Astra。全8件が公開可能な合成入力のみでpreviewと送信時のSHA256一致、完了。各担当の実装案とレビューは別会話。推論は出力の内数。回答の自動実行と独立監査の代替は行っていない。

| 担当・工程 | SHA256 | 入力 | 出力 | 推論 | 推定USD | 採否 |
|---|---|---:|---:|---:|---:|---|
| 主担当 implement xhigh | `8261fec2cf60cdd06680257bf9ad8360a61f8d9e6e1b3e99e17788252ffee285` | 117 | 17695 | 10772 | 0.708736 | 検証済み境界までの再開を採用。独自の保存層は追加せず既存カーソルを利用 |
| 主担当 review high | `225ef1d95adcb671df6bf6549c14df85469291aa0e3bbae01fdea36025f5265a` | 177 | 7068 | 266 | 0.284136 | 開いているDBの同一性、順序、世代変更、UTXO適用前の検査を採用 |
| 口座 implement xhigh | `c06beddd341b8ea2dcb5afc65ca84ab4ff35cc8142e1d2f9cb571b9638b99385` | 105 | 8330 | 5037 | 0.334040 | 対象行だけを一時再生。台帳複製を回避 |
| 口座 review high | `8f928b17934a91aed9b023ecd9a4861f9a2dc207c315a5c2fff2ba708774c051` | 116 | 4972 | 268 | 0.199808 | 別枝・欠落・順序・同世代別鍵を採用 |
| 隔離保全 implement xhigh | `a9bcdb4ebf3f1c04018b2a31fac5575d088f67fc84068b2540f2519e4bdd7d2f` | 221 | 19619 | 14477 | 0.786528 | 認証済みコピーと単一writerを採用。既存batchを使用 |
| 隔離保全 review high | `875903f9d50197c0851245d48bfbb19005d3292844341a404014aaa773f5ccf5` | 273 | 1573 | 390 | 0.065104 | 後続破損の優先判定と片側欠落、容量上限を採用 |
| 隔離判定 implement xhigh | `c37dd7c39c185049546cecee5d4d768bb9c5b1d5de8900d7d3fe82672397714a` | 143 | 15171 | 10954 | 0.607984 | nonce・費用分離を採用。単一送金限定案を除外 |
| 隔離判定 review high | `19e788d78191038c1bafa3839baaca73254d84949e8beb891185d01662c90013` | 178 | 1758 | 201 | 0.071744 | 検査済みIDと全入出力、過去の支払と現資格の分離を採用 |
| 計 | 8件 | 1330 | 76186 | 42365 | 3.058080 | 重複計上なし |
