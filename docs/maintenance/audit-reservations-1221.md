# 有限MinerのPANEL支払予約

基点は `5db4437932a36e114a27a4bfa0f807548e160a26`。対象は通常の有限Minerと、明示した予算で後続Jobを許可する同じCLIの経路。[RFC-0015の独立Job](../rfc/0015-dag-blocks-and-settlement.md#job-pipeline) と [RFC-0019の署名済み操作の復旧](../rfc/0019-clients-rpc-and-diagnostics.md#signed-action-recovery) を適用する。

## 確認した不整合

`miner_series::run` は全Jobの手数料とSupplier応答用UTXOを突き合わせる。外部PANEL署名者の一覧は支払承認ファイルをパスで指定し、従来のシリーズ記録は一覧の内容までを保存していた。事前検査の後で参照先の内容が変わると、登録やPANEL支払いが別Job用のUTXOを読み込めた。再起動時に二つの承認ファイルの内容を交換すると、現在の入力集合だけでは重複を検出できない。旧版での二重支払いの実発生は未確認。

## 修正と復旧

- CLIはJob番号と署名者順に元の手数料承認ファイル全体のdigestを固定する。PANEL担保も全Jobの支払入力から除外する。外部PANEL署名者がいる場合、通常実行は既存の排他制御下で署名前に `.miner-series-panel-funding.json` を保存する。見積もりと権限検査は記録を作成しない。
- 旧版の支払Intentと保存済み登録の入力を照合する。登録にはclose、program、登録に含むPANEL支払い、外部PANEL支払いを含める。途中で残ったIntentは従来どおり署名の再実行を許可しない。既存のv1権限・署名journal・原期限を維持する。
- 事前検査、容量の再評価、登録直前、支払いの組み立てと選択先変更による再試行で同じ承認内容を確認する。書式のみの変更も従来の支払Intentと同様に不一致になる。記録を保全し、元の承認ファイルと照合する。
- remote側では `JobTemplateV2::check_finite` のOriginal・review用入力と担保の重複検査を確認した。今回の修正はCLIの同一シリーズ内に限る。別outboxや別ホスト間の排他、公開台帳での受理・決済は未実証。

## 検証

変更したRust 6ファイルを固定ツールチェーンのrustfmtで構文確認した。差分の空白検査も実施。主担当による型検査・回帰実行は未了。対象は `misaka-cli` の `misaka` バイナリで、`paid_submission::miner_series::panel_funding::tests` の4件と既存の `paid_submission::miner_series`、`paid_submission::follow_on`、`paid_submission::panel_directions`。追加回帰は選択先変更後の入力・上限差し替え、別JobのPANEL担保の支出、再起動時の承認交換、旧版の部分記録を扱う。
