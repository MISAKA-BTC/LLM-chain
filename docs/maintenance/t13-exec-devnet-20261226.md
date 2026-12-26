# T13の設計用に測定した隔離Devnetのブロック到着

2026-12-26 JST。**この構成では1秒1本に未達。新しいT13案の性能は未測定。** [設計案](../rfc/proposals/RFC-T13-Exec-Market-1s.ja.md)と[公開版の従来挙動](t13-exec-market-pace-20261226.md)を区別する。

## 実測

既存の有償隔離Devnet（devnet-1、continuity18/isolated-316-a814）をlocalhostから読取り専用で観測した。実行版は `a8144cc6ac33ce8b4f04fd805e6e1dee8fe7077c`、private-node SHA256 `be56094355f2f74a99326100c4354f683a48d9ff1c2415f3e477c8bdf55d8d3f` を開始記録と照合。レーン受付は有効。起動ログ上、8台中1台が生成鍵を持ち、7台が受信側。4台観測にも生成側を含めた。2回は同じ8台の異なる時間帯であり、観測台数の効果を比べる試験ではない。

| 実時間の計測窓（各120秒） | 観測台数 | 全台共通の異なるブロック | Heartbeat | EXEC | 到着本数/秒 | 受信ゼロの秒数 | 最大空白 | virtual DAA差 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 15:52:51.398–15:54:51.398 | 4 | 51 | 51 | 0 | 0.425 | 69 | 4.362秒 | +25 |
| 15:54:56.325–15:56:56.325 | 8 | 42 | 42 | 0 | 0.350 | 78 | 12.091秒 | +21 |

- 各回とも全観測台の開始時と終了時のsinkがそれぞれ一致。全台の受信hash集合も一致。各hashの最初と最後のコールバックの最大差は48.674 ms、59.763 ms。単一ホストの通知観測値であり、WAN伝播時間ではない。
- 各台41回の状態標本で現在・次roundのpermitおよびexecutionsTotalはいずれも0。acceptedTotal・refusedTotalの増分も0。標本間の全イベントや不成立原因は断定できない。適格な割当を使い切った際の性能、注文負荷時の約定・取消・残高反映、独立拠点間の伝播は未測定。
- 最初と最後の受信ヘッダー時刻差は9,359.997秒と7,319.880秒。内部時計は加速している。実時間は共通の単調時計で測った。公開網のDAAの進み方に換算できず、[RFC-0020の合格実績](../rfc/0020-devnet-release-and-migration.md#palw-exec-tx-market-acceptance)に数えない。
- 初回の試行は通知の入れ子を正しく読めず中断した。未完の記録は除外し、実際の `params.BlockAdded.block` を読めるよう修正後、上の2回を最初から計測した。公開網の操作、ノードの再起動、注文投入、鍵・設定・DBの変更は行っていない。

## 再現方法

Node.js 25.8.2とPython標準ライブラリで実行。ポートは当該隔離会期の例。別の稼働中DevnetではローカルJSON RPCポートを合わせ、別ファイルへ保存する。

~~~sh
node scripts/ops/t13_exec_watch.mjs 120 42802 42812 42902 42912 > live4.jsonl &&
python3 -B scripts/ops/t13_exec_pace.py live4.jsonl
node scripts/ops/t13_exec_watch.mjs 120 42802 42812 42822 42832 42902 42912 42922 42932 > live8.jsonl &&
python3 -B scripts/ops/t13_exec_pace.py live8.jsonl
python3 -B -m unittest discover -s scripts/ops -p 'test_t13_exec_*.py'
python3 -B scripts/ops/t13_exec_capacity.py
~~~

[収集](../../scripts/ops/t13_exec_watch.mjs)は全接続で購読応答と開始標本を得た後に開始する。[集計](../../scripts/ops/t13_exec_pace.py)は開始から終了直前までを1秒ごとに区切り、同一ポート・hashの初回通知を数える。共通到着は全台に窓内で届いたhashの最遅受信時点。最大空白は窓端を含む最長時間の全台最大値。1秒ごとの到着判定はalgo 10の通知だけを検査し、間隔の完全一致、EXEC_TXの種別、選択枝採用や市場処理を保証しない。algo 8と10の根拠は[定数](../../consensus/core/src/pow_layer0.rs)。同一取引の重複回数は受理回数とは別。

## 供給の試算

[上限計算](../../scripts/ops/t13_exec_capacity.py)は仮想の1,200秒を空の状態から開始する。通常PALWが599・1,199番の2枠だけを使い、各最大8件を取り込むと仮定。公開済み権利は使用可能になってから1,200秒有効と仮定し、短い期限を優先して完全に割り当てられる楽観上限を求めた。実際のSCHEDULE、失効、CPU、Mass、取込み期限などで下がり得る。正規割当の変更には使用しない。

| 予算が使用可能になる秒 | 100枠/仕事 | 600枠/仕事 | 1,200枠/仕事 | 窓内取込み上限（各設定） |
| --- | ---: | ---: | ---: | ---: |
| 0、600 | 200 | 1,198 | 1,198 | 16 |
| 0、900 | 200 | 899 | 1,198 | 16 |
| 0のみ | 100 | 600 | 1,198 | 16 |

## 証跡

T13 worktreeの `../evidence/execdevnet01/` に `live2.jsonl`（4台）、`live8.jsonl`、`analysis2.json`、`analysis8.json`、`report.log`、`build.log`、`role-details.log`、`capacity.log` と除外記録を保存した。基準ソースは `a4a37b893d5ad32fe903585383361b9271d4fe21`。GPT APIの設計・実装案・検査・測定評価は同所と `../evidence/exectemplate01/` の `api/usage.json` を照合。5件完了、入力947、出力56,093（うち推論25,450）、計57,040トークン、推定2.251296米ドル。直接親に基づく重複抑制案は、単一SecurityParentの隔離契約では過去のEXECを参照できないため採用しなかった。API回答は独立監査に数えない。
