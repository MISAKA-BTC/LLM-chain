# T13　隔離復旧で原本から支払を再生する手順

対象は [RFC-0001の隔離専用31件](t13-recovery-closure-0001.md)。`229a3513a9`・`522ec34ef8`・`7621e4f745`・`6414beb597` の静的な到達点。T13の新規Genesisから同じ網内の権利を扱う。T12の履歴、DB、資産を取り込まない。通常の取引受付と公開の発効表は変更していない。

## 供給元から観測まで

1. ①は独立して認証した隔離履歴を [Selection](../../consensus/src/consensus/isolated_owner/archive.rs) に保持する。選択世代、tip、native root、DAAを固定し、同じtipに戻っても世代を進める。旧枝の原本は該当する最終操作を取り消すまで保持する。各時点の登録同意、原署名、鍵の独立性と健全性、決議、支払元、期限、予約、実際の受理順、静穏区間、元UTXO、bond・DAG・選択順の供給が必要。独立認証の成立は呼出元が保証する。
2. [Consensus](../../consensus/src/consensus/isolated_owner.rs) の `open_private_owner` は `private-integration-config`、Devnet、T12以外、native PQの固定設定と専用DBの単独ハンドルを要求する。明示した `Request::Enroll` に限り事前登録する。基準点の選択所属、native root、全UTXOのcommitment、登録原資と支出可能な内訳を照合する。欠落時に空の登録を作らない。
3. 各ページでヘッダーの親、DAA、状態の連続性を確認する。受理ordinalの署名込みhashは一度だけ現れ、本文中の実位置と別に照合する。委員会、本人の処理、後継鍵による支出の順を守る。本文件数とUTXO走査量は静穏区間を含む一回の履歴再生全体で制限する。
4. [walk_owner_funds](../../consensus/src/pipeline/virtual_processor/processor/isolated_owner_walk.rs) は当時の親UTXOを再構成し、方式の変更境界では親と受理時のそれぞれで計算する。元の順序、時計、拘束、料金と受理commitmentを確認する。通常の拒否と同じ走査中の直接入力の取得が共に必要。元の親ヘッダーや必要なmergeset本文がない場合、またはmanifestの順序付き再計算が必要な場合は保留する。
5. [Writer](../../consensus/src/model/stores/isolated_recovery_v2/adapter/writer.rs) は一回に一つの同期書込を行う。`Host::synchronize` は保存済みの最終操作が旧枝のみにあればその位置まで戻し、共有部分から再開する。`Stored` は次の再読が必要な状態。`Waiting` は原期限を保つ。`Ready` が所有者と支払件数、先頭・末尾、費用を返す。選択ガードの下で書込時に通常側の世代と取込epochを再照合し、書込中は切替を抑止する。
6. ③が通知用ディレクトリを指定した場合は [Snapshot](../../consensus/src/model/stores/isolated_recovery_v2/notice.rs) を一時ファイルへ書き、再照合後に置換する。Unixでは親ディレクトリも同期する。通知失敗後は保存済みの先頭から再読する。通知は金銭処理の確定根拠にならない。

## 統合で確認する境界

[専用起動](../../kaspad/src/private_integration.rs)の `create_private_integration_core_with_isolated_owner` は、起動検査済みのactiveを最初の一度だけ取得する。[選択世代の生成と保管](../../consensus/src/consensus/isolated_owner/producer.rs)は、独立に認証された順序と署名済み本文を照合し、復旧効果と分離した専用DBに同期保存する。再開時には独立認証済みの署名込みhash列で原本を再読できる。通常起動やstagingで専用入力を補わない。

①の独立した選択結果と資格健全性・決議を認証した `Launch` の供給、③の登録・backup・通知再読・事前資金準備、4台の同一記録照合が残る。外部の認証済み履歴が必要な28件と、端末等の追加条件がある3件は接続待ち。実行時には元のDBと専用DBを分離し、登録直後、委員会終了直後、取消・失効、後継支払直後の再起動と再編を比較する。同一T13内でのArchival・Pruned復元は両方とも未実測。

追加回帰は `private_page_never_commits_after_import_or_tip_return`、`registration_requires_the_whole_set_and_the_original_funding_entry`、`private_order_is_not_body_order_and_another_witness_is_not_the_original`、`retired_owner_does_not_undo_a_shared_operation_or_a_stale_generation`、`direct_owner_handoff_cannot_reopen_committee_or_skip_owner_history`、`whole_replay_capacity_is_not_refilled_by_a_quiet_page`。すべて未実行。
