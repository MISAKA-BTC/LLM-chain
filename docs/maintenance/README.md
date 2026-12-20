# 文書索引の更新と検査

公開ノードの参加手順は[起動ガイド](../getting-started/run-node.md)、設計と採択理由は[RFC](../rfc/README.md)・[ADR](../adr/README.md)を参照してください。

## 文書を置く場所

参加者向けの起動・接続手順は `getting-started/`、採択した設計と判断理由は `rfc/` と `adr/` で更新します。ツールの使い方は担当コンポーネントに置きます。観測結果は日時・commit・profileを付けて試験記録に残します。同じ内容の引き継ぎを個別に作らず、開発目標は [GOALS.md](../../GOALS.md)、進捗は [PLANS.md](../../PLANS.md) の該当箇所を更新してください。

## Markdownを追加・移動したとき

[リポジトリ全体の一覧](markdown-inventory.md)にパスと用途を1行ずつ記載し、分類別・ディレクトリ別の件数を更新します。次のコマンドをリポジトリのルートで実行します。新規ファイルと移動は先にGitのindexに追加してください。

```bash
python3 docs/maintenance/generate_indexes.py
python3 docs/maintenance/test_doc_tools.py
python3 docs/maintenance/check_design_docs.py
python3 docs/maintenance/check_docs.py --strict --check-inventory
```

生成コマンドはRFC・ADRの索引と決定一覧を更新します。最後の検査は、Gitで追跡する全Markdownと用途一覧を照合し、未掲載・重複・誤った参照先を検出します。`--strict` は `docs/` 内を指すローカルリンクと見出しを、既知の欠落も含めて検査します。[検査結果](full-docs-validation.json)

## 過去の資料を参照するとき

配布サイズ削減で取り除かれた証跡には、元のファイルを保持するGitコミットへの固定リンクを使います。試験・引き継ぎ記録内には、当時の作業機にある絶対パスやチェックアウト外の相対パスもあります。これらのパスはチェックアウト単体では解決できません。全件の棚卸しは[Markdown一覧](markdown-inventory.md)、現行の検査件数は[検査結果](full-docs-validation.json)に記録します。

設計草案と旧Testnetの手順を参照する必要がある場合は、[整理直前の版](https://github.com/MISAKA-BTC/LLM-chain/tree/a5fb79108b24b8a671dcbebde2dbcb6e98e70c3f)を使用してください。

## 過去の文書差替え

旧RFCとADRを統合した際は、ZIPの上書き展開だけでは旧ファイルが残るため、作業ブランチで[削除一覧](removal-manifest.json)と照合しました。

## 削除した文書への参照

ここへ移したリンクの旧対象は、今回削除した文書履歴、改訂コピー、旧RFCの補足添付です。このページはその内容・証拠を代替しません。旧仕様は[RFC対応表](../rfc/MAPPING.md)と[ADR対応表](../adr/MAPPING.md)から現行の担当RFCへ進んでください。内容の配置先は[責務対応](content-responsibility-map.json)で確認できます。削除対象は[一覧](removal-manifest.json)にpathとサイズだけを記録し、本文は保存しません。

旧実測の説明から削除資料へ進んだ場合、その旧実測の再現に必要な資料がこの配布物で全て揃うとは主張しません。実行ログと生データの保持はRFC本文の保存とは分けています。

## 検査範囲

Markdownのローカル参照、RFC/ADR各20本の番号と相互参照、主要policy、提案状態を静的に確認します。外部URL、リポジトリ本体のコード、実台帳、BFTの実投票、費用下界、合意安全性、公開有効化はこの検査では確認しません。

## pre への適用時の参照比較

初回適用時の `pre`（`f839ef0dc0307b58ed6cc280e631b1e1d34f733c`）と同一の解析器で比較しました。当初の811件のうち761件は `pre` で既に欠落しており、残る50件は公開準備記録からS3・pruned IBD・TB1・FOW1の証跡への参照でした。Git履歴の45ファイルと、そのうち1件が参照する2ファイルを元の内容で収録しました。既存の欠落は参照元・参照先・見出し・件数が適用前と一致する場合だけ許容します。反映直前の `pre`（`d28cd043db55bd95dd4343b19700b5859fbf4685`）でも同じ比較を行い、新規欠落が0件であることを確認しました。当時許容した参照元・参照先・件数は[基準表](known-link-issues.json)に残しています。

マニフェストの元版にない改訂スナップショット356件は、適用前のGitオブジェクトに照合し、マニフェストに追加して削除しました。過去の証跡への参照には、必要に応じて適用前コミットの固定リンクを使います。
