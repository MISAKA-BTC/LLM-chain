# T13 並列Jobの資源予約と中断復旧　Codex② → ①

2026-12-28。専用ブランチ `codex/t13-job-resources`、分岐点 `2a807b6ce07ae5b63d5a720c57385b107a60e4ce`、実装末尾 `a994f0354089afbee4318db47a108c8a0075868e`。終端はこの文書を含む同ブランチのHEADで、実装末尾以降は文書のみ。基準 `codex/t13-integrated` に取り込まれた `6c62364109` の常駐支払予約・加入と復旧を使用する。初回加入や既統合コミットの再適用は不要。

[担当仕様](t13-job-resources-goal.md)・[分担表](../../PLANS.md)・[前回の支払移行](t13-resident-recovery-handoff.md)を参照。原則と現行RFC/ADR 0006・0011・0012・0014〜0016・0018〜0020、受付時の契約を維持。Job受付、署名数、独立回、G14、原期限、受賞、成熟、支出資格、公開発効条件は変更していない。今回の範囲は実装・回帰作成と静的確認まで。Mainnetの運転可否は未判定。

## 統合単位と観測経路

- `d7444ed3ce` で担当と衝突箇所を記録。既存の入力排他と個別の合意検査には、同一の親で最後の空きを同時に見た未受理Job同士の調停が欠けていた。
- `386d6c816f` と `6e07f2b299` で [通常Job](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs.rs) の選択、試行順、[署名と再送](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs/signing.rs)を整備。モデル別の署名済みテンプレートと担当holderを維持する。全6モデルを運転するには採択と有効化を満たす6組の権限、資本、役務が必要。単一の許可を別モデルに流用しない。
- `223710310b` と `48e46d088b` で [入力台帳](../../wallet/input-reservations/src/jobs.rs)、支払引渡しと旧版移行を接続。既存のwallet・常駐支払と同じ入力キー、加入先、シャードを使う。共有時の支払確定点は引き続き既存のrename。
- `0b0124be58` で [共有資源](../../consensus/core/src/palw_state_v2/fast_jobs/resources.rs) と [合意受付](../../consensus/core/src/palw_state_v2/fast_jobs.rs) の計算を共通化。選択済みの契約は選択台帳が持つ。未受理分は原本と同じID・本文を重複排除し、候補を最後に加算。対象の親・実候補のblue/DAAで再計算する。各ノードの `project_offer` と `bind` は選択枝、契約、当該ブロックの先行処理だけで再判定する。ローカル予約や `native_capacity_review_v1` の表示JSONを合意に渡さない。
- `ca1840abea` で [Job見積](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/job_preflight.rs) → [原子的な予約](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/job_resources.rs) → [通常支払と送信](../../kaspad/src/palw_tb1_holder/successor_exchange/funding.rs) → [支払復元](../../kaspad/src/palw_tb1_holder/fee_scope/debits/recovery.rs) を接続。通常送信と再接続の両方で原本、支払元、選択枝を再照合する。
- `a994f03540` で統合先の初回EXEC変更（`f254363fce`）と両立するよう、単一Jobと一括予約で予算の読取行と受付検査を共有。仮マージ結果で初回枠と通常枠、モデル別の `first_lead::Plan::model_key`、`reserve_exec_candidate` と `reserve_quoted_exec` が共存することを確認した。

実装差分は `git diff --name-status 2a807b6ce0..a994f03540` で特定できる。consensus/core 10、kaspad 22、wallet/input-reservations 10 のRustファイルとPLANS.md。上記差分をまとめて統合する。①の通信・選出・EXEC・市場、③のクライアント、④の配布設定への変更はない。統合先 `d195676808` とは PLANS.md、consensus/core/src/palw_bond_budget_v1/fast_job.rs、consensus/core/src/palw_state_v2/fast_jobs.rs、kaspad/src/palw_tb1_holder.rs、wallet/input-reservations/src/shared.rs が重なる。実装末尾との `git merge-tree --write-tree` は競合なし。統合時に最新先端で再確認し、接続時の通知と共有台帳の読取専用入口も保つ。

## 予約と復元の照合表

| 場面・通常入口 | 競合、取得・解放根拠 | 保存先と復元後の観測 | 回帰関数 |
|---|---|---|---|
| B04・B05　A/Bが同一入力、Cは独立。`funded_fast_job` → `supply_once` → `acquire` | payer writer、Job台帳、入力シャードの順。Original、Review、実carrierの入力と有限予算を同時検査。未確定ならdropで全て戻し、確定済みの他者を残す | 予約ホームまたは加入先の `.job-resources-v1/events`、`head`、外側の `.job-resources-data-v1` と `.job-resources-confirmed-v1`。再開後はA/B片方とCだけが確定し、費用は実支払への移行時に二重加算しない | `one_owner_wins_but_an_independent_job_and_other_genesis_continue`、`drop_before_commit_restores_all_inputs_and_only_committed_jobs_resume`、`held_carrier_converts_once_and_independent_action_uses_remaining_fee` |
| B04　複数ホスト、旧Job、TB1の専用入力。`job_payer_scope`、`Debits::connect`、`reserve_legacy` | 未加入で複数workerに委任したpayerは開始保留。加入済みは同じ共有台帳のmemberとactionを照合。旧支払・継続入力を維持し、旧Jobの未使用入力だけを確保 | `resident-shared-inputs-v1-*`、`tb1-source-v1-*`、`resident-prepared-v1-*`、元の予約・確定印。再開時に同じgroup、支払先、原本だけを認める | `ambiguous_unjoined_payer_does_not_block_an_independent_authority`、`standalone_jobs_move_with_payer_records_and_review_transfers_once`、`legacy_import_reserves_only_free_fees_and_never_transfers_an_old_payment`、`standalone_source_reopens_the_original_tuple_on_both_sides_of_publication` |
| B04　支払可能、担保・計算・保管・収録枠の一つが不足。`check_fast_job_resources_v1`、`fast_job_shared_capacity_hold` | 採掘資本、報酬・責任上限、検証役務の担保、旧lease、保護中の後継KEY、TB1・SCHEDULE、未決Court、Review行、資料、独立回を照合。支払carrierの計算・一時・保管Massと、役務の検証・I/O・通信を各上限で検査 | 既存の選択状態と未受理原本から毎回計算。不足時はholdの種別とJobをログで確認し、次の選択状態で再見積。原本と既存役務の残量を前後照合 | `parallel_fast_jobs_cannot_lend_the_same_first_exec_carving_twice`、`carrier_and_cumulative_retention_do_not_borrow_other_axes`、`batch_reserves_both_protected_rows_for_every_pending_job`、`pending_round_uses_the_original_occupancy_and_independent_cut` |
| B05　複数モデル、係争、失敗、Final待ち。`fundable_once`、`complete_pending`、`read_signed` | 現在の対象回で新規・未署名・署名済みを交代。候補の一部が保留でも独立した次の試行に順番を渡す。元の署名権限と全体上限は共通の制約 | `resident-job-turns-{template}.cursor` v3 は順序だけを復元。v2も読取り。モデルごとに開始、受理子、署名回数、先行Jobの未決状態を記録 | `six_independent_paid_holders_continue_across_partial_failure_and_recovery`、`hard_retained_fault_or_lost_submit_cannot_monopolize_a_returning_window`、`version_two_cursor_preserves_next_unsigned_probe` |
| B08　予約確定前後の停止。`Attempt::commit`、`JobSource::open`、`resume_committed` | 原本の雛形を先に同期。親・root・取込epoch・公開世代・候補blue/DAA・設定を再読してから1イベントで確定。確定後は同一権限の消費とintentだけを補完 | `resident-job-{template}.preparing`、`resident-job-resources-v1-{template}-{ordinal}`、worker action、`.intent`。台帳の未公開末尾は無効。確認記録と公開済みheadの不整合は停止 | `head_publication_before_confirmation_is_durable_but_a_stale_head_is_rejected`、`unpublished_tail_is_ignored_and_a_lost_or_replaced_log_never_reopens`、`standalone_pin_before_local_append_resumes_only_its_exact_image` |
| B08　署名直後、応答消失、再接続。`sign_retained`、`reserve_funded_send`、`announce_on_connect` | 同じ試行の署名開始を一度に限定。未着手と確認できる時だけ開始。開始済みで原本不明なら保留。完全な既存原本は選択枝、原期限、支払、送信予算を再確認して同一bytesのみ再送可能 | `resident-job-{template}-{ordinal}` の `.unsigned-v1`、`.signing-v1`、`.seal-v1`、`.signed`、支払原本 `resident-job-funded-*.borsh` と送信journal。旧intent単独、欠落や破損、送信結果不明を未着手に戻さない | `no_second_attempt_after_any_interrupted_signature_or_missing_original`、`identical_signing_turn_has_only_one_winner`、`reconnect_can_only_resolve_the_original_input_in_its_frozen_cycle` |
| B08・C03〜C05　再編、同一先端復帰、Pruned IBD、決済撤回。`live`、`select_income_once`、`check_job_source_at_send` | 取込中は開始・送信を保留。安定後に原契約、担保と選択済みUTXOを再読。最小契約で直接使う収入は決済済みで成熟した適格BFT役務分に限定。撤回時は依存する試行だけを保留し、元と異なる支払へ差替えない | `resident-job-income-v1-*`、`autonomous-income-*`、`autonomous-change-*`、`autonomous-reinvested-*` と選択台帳の配分・決済ブロック。MinerのPOSITION、未成熟報酬、表示値を原資に加えない | `same_parent_reimport_and_clock_change_invalidate_final_check`、`six_models_reproject_after_restore_and_same_parent_return`、`selected_review_and_parallel_proposals_use_one_shared_limit_after_reorg`、`payment_only_reorg_disables_just_the_held_income_until_exact_restoration` |

### 運用上の境界

- 各Jobの資源記録はGenesis、worker、テンプレート・ordinal、offer全文、元契約・期限、選択状態、設定ID、見積と世代を結ぶ。選択枝で既受理なら同じIDを一度だけ数える。枝から外れたら元の条件で再評価する。確定済みの支払・署名試行は追記履歴に残す。期間経過や表示消失による一括返却、手動削除、再署名はしない。合意上の役務・担保の解放は元契約の状態遷移に従う。
- FastJobを含むブロックでは対象のlifecycle取引は1件。別ブロックの瞬間Massは合算せず、継続する負担は累積する。元のleaseで確保した役務を再課金しない。各ノードの合意が最終的な順序を決める。将来の空き、収録、自然受賞を保証しない。
- 排他は同じローカル予約ホーム、または加入済みで同一の共有領域を参照する範囲に限る。異なる未加入ホームは権限・原資を分離する。外部への秘密鍵複製や全確認記録を含むボリューム全体の巻戻しは検出できない。共有先には署名前の公開予定offer、入力と費用の情報が入る。支払署名原本や収入証跡本体はholder側に保つ。共有先は信頼する参加者に限り、排他、同一inode、hard link、rename、fsyncが全ホストに反映することを実機で確認する。
- 予約所有者のディレクトリ同一性を確認するため、原本だけを別パスにコピーして再開できない。Job単位の障害と、共通の署名権限・台帳の破損や選択状態未確定による関係者全体の保留を分ける。旧版原本の移行時は各holderの起動復元を済ませてから新規供給を比較する。台帳の長期増大、履歴再読、排他競合の遅延は未実測。

## 検証担当が同じ会期で確認すること

静的確認は差分の空白検査、変更Rust 42ファイルの `rustfmt --edition 2024 --config skip_children=true --emit stdout` による構文読取り、通常呼出・復元・公開条件の目視照合まで。追加の `#[test]` は34件、全件未実行。型検査、ビルド、実DB、署名、資金操作、配備、公開発効、pushは行っていない。独立監査も別判定。統合後の固定版で `misaka-input-reservations`、`kaspa-consensus-core`、`kaspad` の対象feature、回帰と既存支払・加入・互換経路を一緒に確認する。

1. 新規・再開・短時間・自動運転とも[全46項目](../devnet/verification-46.md)に従い、A01〜A13、B01〜B15、C01〜C07、D01〜D11を各会期の計画・試験・結果に含める。開始前に46行を作り、ソース完全ID、差分、バイナリSHA256、OS、feature、設定、Genesis、契約・発効境界、DB世代、時計、担当と証跡先を固定する。証跡はcheckout外の会期別・項目別に保存し、未実施や部分実施、失敗、前提不足に理由と再開条件を残す。
2. B04では同じ選択状態の2worker・別ホストでA/B同一入力、C独立を同時開始。釣銭・既存支払・TB1・Courtを重ね、担保、計算、資料、収録、通信の各残量を境界値と1単位不足で比較。支払可能で他軸不足の試行に新たな署名・確定行が残らないこと、確定点の前後で異常終了して再起動後の費用・入力を照合する。加入済み共有・分離済み・曖昧な支出権を区別する。
3. B05では全6有償モデルを独立した適格holderで並行開始。係争・署名障害・容量不足の対象、各Jobの推論開始間隔、受理子、原期限、先行Final・成熟・決済前の後続受理を記録する。独立Jobの開始を初回Finalまで待たせない。6交代と第7世代、BFT全席停止と復帰、旧役務の原期限も追う。
4. B08では予約途中、署名開始・原本保存の前後、応答消失、署名者切替、既受理、支払だけ残る枝、決済撤回、同じ先端への復帰、Pruned IBDを含める。原本digest、試行回数、入力、根拠となる配分・支払、未決義務、選択親・root・取込世代を再開前後で突合。4台の選択履歴が揃った時点で台帳差分と拒否理由を比較する。
5. C03〜C05では初回Final、自然受賞、報酬要求、拘束、成熟、UTXO決済、再投資、次Jobの無人受理を個別判定。MOE3内部購入・POSITION・手数料・burn・未払を最小単位で合わせる。受賞だけの段階、撤回後、低活動時は独立原資の進行と比較する。
6. D04では同一機材の市場8項目とPALW同時負荷で、予約待ちと資料・検証量、4台の再編・同期後の一致を採取する。D11では3網共通経路を同じ入力・契約で比較し、設定、時計倍率、発効境界の違いを記録する。試験終了・中断時も全行の重複、欠落、証跡digestを点検する。別会期や介入ありの実績を無人合格に合算しない。全体完成と公開網での再現は別判定。

## GPT API 利用記録

各担当が公開可能な合成例を確認し、共通予算・台帳のAgent Graphでプレビューと送信ハッシュを照合。GPT-6.3 Astraの実装案は `implement`、推論強度はxhigh。レビューは別会話の `review`、推論強度はhigh。全8件が完了。出力は推論を含む。回答を自動実行せず、各担当が上記の実装と回帰に反映した。外部の独立監査には算入しない。

| 担当・工程 | 入力ハッシュ | 入力 | 出力（うち推論） | USD | 判断 |
|---|---|---:|---:|---:|---|
| 主・implement | `a566d054a85802dd8dfc356be10d172c614831aaf3bd4b6c0c79cf0f612e60d2` | 120 | 16024（11090） | 0.641920 | 所有者・ordinal・元入力・世代の固定とintent分離を採用。送信中のロック保持は不採用 |
| 主・review | `ed8c9f95149731e6c8094b6ef514240bb4bd1f00a1d4642a97623cef6e0fe429` | 141 | 3389（788） | 0.136688 | 競合する支払入口の追跡と同一排他内での最終照合 |
| 合意・implement | `6aa1c7019037f5ca8b50c20d1a56ced72ddeeee58c1766ef6a48d9a72c7a34ab` | 118 | 9199（5420） | 0.368904 | IDと本文を照合、検査用コピーで資源別に加算、候補を最後に評価 |
| 合意・review | `61e4ae0644e9552b346a4faaead8bb5747fe482ea2ebaa2dd1ab8746699282c3` | 139 | 885（137） | 0.036512 | 同一親復帰、上限、失敗後の再評価 |
| 並行運転・implement | `b0b120e7bda5c3be1f44a3c7aee68d1c6ee3436e97bbc5ce9864f41a5960e710` | 118 | 12157（8820） | 0.487224 | 署名者を維持し権限別の試行順を保存 |
| 並行運転・review | `0e2aca73829b3473f24b77153219e7a0c532216b38072c9386bead228733507b` | 164 | 6139（400） | 0.246872 | 旧版の不明試行を保留し、再起動をまたいで順番を維持 |
| 台帳・implement | `1d10cbae6ec3998b9c97d2108373e14ae044311c5d01f64c9af0af7cb09c0760` | 115 | 17559（11295） | 0.703280 | 入力を同一イベントで確定、固定inodeで排他。毎回の台帳全体の書換えは不採用 |
| 台帳・review | `5019486931db5ef08d17691cc9a483175955ce0e6cb8703f9944e4e68f037f74` | 183 | 2377（254） | 0.096544 | 完全一致の再開、確定点の独立確認、支払先固定 |
| 合計 | 8件、追加の再送なし | 1098 | 67729（38204） | 2.717944 | 使用量は担当間で重複計上なし |
