# 市場・署名検証・MAD2・決済の独立処理監査

基準は `d8958f7423`。対象は専用ブランチ `codex/mainnet-parallelism` の通常入口と、各契約が有効な場合の処理。採択済みの[独立処理の規則](../rfc/0001-principles-and-governance.md#bounded-parallelism)と[負荷・進行・再現性の受入条件](../rfc/0020-devnet-release-and-migration.md#parallel-acceptance)を適用する。[測定計画](../../PLANS.md)の入力・時間・許容差を使用する。以下はソース監査と回帰試験の準備段階。性能、実台帳、公開有効化の合格記録ではない。

## 通常入口と保護する順序

| 対象 | 確認した待ちと修正 | 保持条件・復元 |
|---|---|---|
| 市場 | [検証入口](../../consensus/src/pipeline/virtual_processor/processor/palw_validate/model_market.rs)の旧オブジェクト認証と、[MOE3 の発効済みプロファイル用処理](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue.rs)を区別した。後者の `advance` と `snapshot` は同じ市場への注文ごとに空の板を作っていた。各市場の最初の注文でのみ板を復元する。更新を始める前の走査では直近の連続市場の時計を1件だけ再利用する。 | 注文ごとの検証、取消優先、期限、予約、価格時間順位、同一原資の更新順、全体上限を維持。板と時計の再利用範囲は呼出中だけ。再編や再読込をまたがない。隔離v6の上場時計で未採択の乱数を補わない。 |
| 署名 | [UTXO入力検証](../../consensus/src/processes/transaction_validator/tx_validation_in_utxo_context.rs)の `check_scripts_par_iter` は複数の不正入力で最初に完了した失敗を返せた。既存Rayonプールで `find_map_first` を使い、先行入力の成否を確認してから最小入力番号のエラーを返す。 | スクリプト方針、各入力の検証、共有署名キャッシュ、確認済みUTXO、実効順を維持。入力数分の結果配列や新規ワーカーを増設しない。 |
| MAD2 | [Heartbeat](../../kaspad/src/palw_heartbeat_miner.rs)と[署名済みパケットの読込](../../kaspad/src/palw_heartbeat_miner/local_mad2.rs)で最大64 MiBのファイル読出し・JSON復号・digest計算が非同期実行スレッドを占有していた。既存のブロッキング実行基盤に移し、サービスごとに読込1件に制限。キャンセル後も実際の処理が終わるまで枠を返さない。大きなパケットの本体再照合はローカル公開順の取得前に済ませる。 | 親、取込世代、原期限、署名原本、初回登録予約を維持。`Publication::current` は送信記録の前後で原本digestと選択枝を再照合する。未成立案件の予約取引とその子孫だけを除く既存の代替経路を維持。ローカル設定は1パスのままで、複数案件の自動選択はこの変更に含まない。 |
| 成熟・決済 | [選択枝の決済評価](../../consensus/src/pipeline/virtual_processor/native_settlement.rs)は親からの状態root、反証、効果の連鎖を確認する。個別の成熟では[候補抽出](../../consensus/core/src/palw_state_v2/moe3_award/maturity_progress.rs)が親の保管行を巡回し、[決済処理](../../consensus/core/src/palw_state_v2/moe3_award/maturity.rs)は保留判定の前に対象Claimをカーソルに書く。通常の保留は次ブロックの別Claimを妨げないため処理順は変更しなかった。 | 成熟の原契約、未決Court、発行上限、二重決済防止、UTXO差分、親のカーソルを維持。破損や履歴欠落で枝全体の検証を継続できない場合は安全停止を維持。 |

## 回帰と未達項目

| 対象 | 集約実行時のテスト名 | 実機で残る確認 |
|---|---|---|
| 市場 | `native_last_round_partial_fifo_restart_and_boundary_reorg` | 1市場の集中注文中に別市場とPALWを投入し、約定・取消・予約・返金・再編後のrootを逐次版と照合。市場別の新規並列執行は導入していない。 |
| 署名 | `parallel_scripts_report_the_same_first_error_with_multiple_failures` | 1・2・4スレッドで異種の失敗を逆順に配置し逐次版と比較。正規署名の集中負荷、キャッシュ状態と完了順を変えた再現性は別途測る。 |
| MAD2 | `canceled_packet_watch_does_not_detach_its_io_budget`、`single_vote_packet_requires_exact_signed_carrier_and_open_deadline`、`opposing_decisions_hold_only_the_signed_generation_inside_its_deadline` | 未成立決議と別案件を同時投入。投票原本、親交代、ファイル置換、再起動後の同一権限と通常Heartbeatの進行を確認。 |
| 決済 | `maturity_claim_cursor_wraps_and_does_not_require_pending_status`、`restored_deferred_credit_requires_the_exact_maturity_and_original_owners` | 保留債務と独立した支払を4台で追跡。元の成熟境界の前後で報酬・支払済み印・UTXOと再編後の復元を照合。 |

上記の個別試験だけでは、4台の再起動・再編・Pruned IBD、通常時と混雑時の負荷非増加、原期限逸失ゼロ、PALW処理量とp95・p99遅延の非劣化は判定できない。
