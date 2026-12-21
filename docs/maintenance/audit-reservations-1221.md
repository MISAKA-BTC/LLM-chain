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

## 固定Jobと追加テンプレートの原資（基点 `f4fe45b0c0`）

前回の `a8a9dae842` 以後も、CLIの `miner_series::run` はシリーズ内の支払入力・Supplier応答用入力と担保を照合し、実行前に同一outboxの予約を確認する。`follow_on::recovery_decision` では特定の未成熟報酬を追跡する場合にも、元の認証・Court・選択枝の走査条件が揃えば独立原資と役務容量の再検査に進む。成熟を認定する処理と後続Jobを許可する処理は分かれている。CLIは変更していない。

remoteの `minimal_producer` では、固定Job同士および固定Jobと追加テンプレートの間で、Supplierの応答用UTXOが重なり得た。手数料選択の除外一覧は重複をまとめ、選択状態の `qf1_supplier_input_reserved` ではまだ受理されていない別Jobの予約を検出できない。また追加テンプレートのJSONを移動すると、すでに固定した原資が除外一覧から消えていた。

- `poll_inner` が保存済み結果を照合した後、新規の計算予約・署名に進む前に `template::check_new_sources` で選択JobのOriginal手数料、review手数料、応答用入力を他のJobの応答用入力・担保と照合する。応答用入力同士の重複や別Jobの担保の消費を拒否する。同じ担保を指定するだけでは拒否せず、担保の実際の余力や責任期間は元の状態検査に従う。新しい全体ロック、前件のFinal・入金待ち、原期限の延長は追加していない。
- 追加Jobには検証済みの同じテンプレートを使い、固定Jobと手数料候補の照合では既存の `minimal-original-template-authority-*` から同じ権限の予約を復元する。未選択の設定値は支出候補の除外だけに使用する。署名権限・保存形式は変えていない。固定Jobの照合では最大8 MiBの公開JSONまたは最大16 MiBの既存Borsh記録を読む。実メモリ・実行時間は未計測。
- `misaka-palw-remote` の `tb1_exposure::minimal_producer::template::tests` に `conflicting_fixed_jobs_do_not_consume_the_next_jobs_response_stock` と `retained_extension_and_fixed_jobs_protect_each_others_stock_across_restart` を追加。競合しない3件目、共通担保、異なる手数料用途、追加Jobから固定Jobへの競合、JSON移動後の再読と手数料選択からの除外を検査する。

変更したRust 2ファイルのrustfmt構文読込みと差分の空白検査を実施。型検査・Rust回帰は未実行。統合時は上記2件、既存の `minimal_producer` の中断・復旧と `paid_submission::follow_on` を確認する。同じ権限のローカル原資が対象。別ホストや別権限間の排他、未成熟報酬を伴う実台帳での並行受理・決済は未実証。
